use super::*;

/// Rule: what reaches the sync script (a repository, a source, a path to
/// fetch) is checked here, exactly where the script would refuse it later.
#[test]
fn a_repository_a_source_and_a_fetch_path_are_checked_before_use() {
    crate::cases::all(&[
        ("a_github_repository_is_detected_from_every_remote_form", &|| {
            for u in [
                "https://github.com/acme/web.git",
                "https://github.com/acme/web",
                "https://github.com/acme/web/",
                "git@github.com:acme/web.git",
                "ssh://git@github.com/acme/web.git",
                "https://token@github.com/acme/web.git",
            ] {
                assert_eq!(detect_github(u).as_deref(), Some("acme/web"), "{u}");
            }
            for u in ["https://gitlab.com/acme/web.git", "git@example.org:acme/web.git", "https://github.com/acme", "https://github.com/acme/web/tree/main", "", "/local/path"] {
                assert_eq!(detect_github(u), None, "{u}");
            }
        }),
        ("a_source_is_checked_when_set", &|| {
            let s = SourceDraft { repo: Some(" acme/web.git ".into()), ..Default::default() }.check().unwrap();
            assert!(!s.ask_on_issue, "questions on the issue are off by default");
            assert!(SourceDraft { repo: Some("a/b".into()), ask_on_issue: Some(true), ..Default::default() }.check().unwrap().ask_on_issue);
            let old: Source = serde_json::from_str(r#"{"tracker":"github","repo":"a/b","label":"sbxw","auto_close":true}"#).unwrap();
            assert!(!old.ask_on_issue);
            assert_eq!((s.repo.as_str(), s.label.as_str(), s.auto_close, s.tracker), ("acme/web", "sbxw", false, Tracker::Github));
            // Refused here exactly where the sync script would refuse it later.
            let long_owner = format!("{}/web", "a".repeat(40));
            for bad in ["acme", "acme/web/x", "../x", "acme/we b", "", "ac_me/web", "ac.me/web", "-acme/web", "acme/.web", "acme/..", long_owner.as_str()] {
                assert!(SourceDraft { repo: Some(bad.into()), ..Default::default() }.check().is_err(), "{bad}");
            }
            let ok = format!("{}/we_b.x-1", "a-1".repeat(13));
            assert_eq!(SourceDraft { repo: Some(ok.clone()), ..Default::default() }.check().unwrap().repo, ok);
            assert!(SourceDraft { repo: Some("a/b".into()), label: Some("sbxw:planned".into()), ..Default::default() }.check().is_err(), "sbxw's own labels are not a filter");
            assert!(SourceDraft { repo: Some("a/b".into()), label: Some("a,b".into()), ..Default::default() }.check().is_err());
        }),
        ("fetch_paths_are_checked_before_use", &|| {
            assert!(fetch_path_ok("/tmp/sbxw-tracker/abc/file.pdf"));
            for bad in ["/etc/passwd", "/tmp/sbxw-tracker/../x", "/tmp/sbxw-tracker/a b", "/tmp/sbxw-trackerx/a", "/tmp/sbxw-tracker/$(x)"] {
                assert!(!fetch_path_ok(bad), "{bad}");
            }
        }),
    ]);
}

#[test]
fn the_answer_is_the_last_marked_line_and_failures_carry_their_kind() {
    let ok = parse_answer("noise\nSBXW-TRACKER {\"ok\":false}\nSBXW-TRACKER {\"ok\":true,\"issues\":[]}\n").unwrap();
    assert_eq!(ok["issues"], json!([]));
    let e = parse_answer("SBXW-TRACKER {\"ok\":false,\"error\":{\"kind\":\"rate_limit\",\"message\":\"slow\\u0007 down\",\"retry_after_s\":90}}").unwrap_err();
    assert_eq!((e.kind, e.retry_after_s, e.message.as_str()), (ErrorKind::RateLimit, Some(90), "slow down"));
    assert_eq!(parse_answer("").unwrap_err().kind, ErrorKind::BadAnswer);
    assert_eq!(parse_answer("SBXW-TRACKER {nope").unwrap_err().kind, ErrorKind::BadAnswer);
    assert_eq!(parse_answer("SBXW-TRACKER {\"ok\":false,\"error\":{\"kind\":\"weird\"}}").unwrap_err().kind, ErrorKind::BadAnswer);
    for k in ["auth", "missing_server", "not_found", "network", "unsupported"] {
        let e = parse_answer(&format!("SBXW-TRACKER {{\"ok\":false,\"error\":{{\"kind\":\"{k}\"}}}}")).unwrap_err();
        assert_eq!(e.kind.id(), k);
    }
    // A fetch's reason: a closed list; anything else is none, and the kind decides.
    for (r, want) in [("private", FetchWhy::Private), ("blocked", FetchWhy::Blocked), ("too_large", FetchWhy::TooLarge), ("off_hosts", FetchWhy::OffHosts), ("gone", FetchWhy::Gone), ("rate_limited", FetchWhy::RateLimited), ("network", FetchWhy::Failed), ("Private ", FetchWhy::Failed), ("<b>x</b>", FetchWhy::Failed)] {
        let e = parse_answer(&format!("SBXW-TRACKER {{\"ok\":false,\"error\":{{\"kind\":\"network\",\"reason\":{}}}}}", json!(r))).unwrap_err();
        assert_eq!(FetchWhy::of(&e), want, "{r}");
    }
    assert_eq!(FetchWhy::of(&Failure::new(ErrorKind::NotFound, "")), FetchWhy::Gone);
    // The second way's reasons; a private repository's file waits for good,
    // an API that refused is asked again later.
    for (r, want, again) in [("private_file", FetchWhy::PrivateFile, false), ("no_access", FetchWhy::NoAccess, true), ("no_link", FetchWhy::NoLink, false)] {
        assert_eq!((FetchWhy::parse(r), want.id(), want.retried()), (Some(want), r, again), "{r}");
        assert!(!want.line(Tracker::Github).is_empty());
    }
    // A fetch answer: one entry per link asked, in order; `private` (never
    // sent with a key) reads as no link; one missing is a failure.
    let v = json!({ "ok": true, "files": [{ "path": "/tmp/sbxw-tracker/a.png", "name": "a.png" }, { "error": { "kind": "unsupported", "reason": "private_file" } },
        { "error": { "kind": "unsupported", "reason": "private" } }, { "error": { "kind": "rate_limit" } }, { "nope": 1 }] });
    assert_eq!(fetch_results(&v, 6), vec![Ok(Fetched { path: "/tmp/sbxw-tracker/a.png".into(), name: Some("a.png".into()) }), Err(FetchWhy::PrivateFile), Err(FetchWhy::NoLink), Err(FetchWhy::RateLimited), Err(FetchWhy::Failed), Err(FetchWhy::Failed)]);
    assert_eq!(fetch(Tracker::Github, "acme/web#7", &["https://github.com/user-attachments/assets/1"])["urls"], json!(["https://github.com/user-attachments/assets/1"]));
    assert_eq!(link_key("https://private-user-images.githubusercontent.com/1/2.png?jwt=SIGNED#x"), "https://private-user-images.githubusercontent.com/1/2.png");
}

#[test]
fn an_issue_is_data_and_must_be_the_source_s() {
    let s = Source { repo: "acme/web".into(), ..Default::default() };
    let v = json!({ "key": "acme/web#7", "number": 7, "title": "\u{202e}Title\n", "body": "x".repeat(9000), "labels": ["sbxw", "sbxw", "a\u{0}b"], "state": "closed", "url": "javascript:alert(1)",
        "attachments": [{ "name": "../../etc/passwd", "url": "https://github.com/user-attachments/files/1/a.pdf" }, { "name": "x", "url": "https://evil.example/x" }] });
    let i = Issue::cleaned(&v, &s).unwrap();
    assert_eq!(i.title, "Title");
    assert_eq!(i.body.chars().count(), crate::tickets::MAX_DESCRIPTION);
    assert_eq!(i.labels, ["sbxw", "ab"]);
    assert_eq!(i.state, Upstream::Closed);
    assert_eq!(i.url, "", "not a tracker link");
    assert_eq!(i.attachments.len(), 1);
    assert_eq!(i.attachments[0].name, "passwd");
    assert!(Issue::cleaned(&json!({ "key": "other/repo#7", "number": 7 }), &s).is_none(), "another repository's issue is refused");
    assert!(Issue::cleaned(&json!({ "key": "acme/web#8", "number": 7 }), &s).is_none());
    assert_eq!(Issue::cleaned(&json!({ "key": "acme/web#9", "number": 9, "title": "" }), &s).unwrap().title, "Issue #9");

    // An issue's comments are data too: cleaned, bounded; sbxw's own (any
    // text starting with `[sbxw`, even typed by a person) and the
    // question's own id are no answer.
    let v = json!({ "comments": [
        { "id": 1, "author": "alice", "created_at": "2026-11-27T10:00:00Z", "body": "Chrome\u{202e} only" },
        { "id": 2, "author": "bob", "body": "[sbxw] waiting for clarification on this issue" },
        { "id": 3, "author": "carol", "body": "  [sbxw agent] Question from the lead of web: quoted" },
        { "id": 9, "author": "dave", "body": "the question" },
        { "id": "../x", "author": "x", "body": "bad id" },
        { "id": 4, "author": "Robert'); DROP TABLE", "body": "x".repeat(9000) },
        { "id": 5, "author": "eve", "body": "   " },
    ] });
    let got = answers(&v, Some("9"));
    assert_eq!(got.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["1", "4"]);
    assert_eq!((got[0].author.as_str(), got[0].text.as_str()), ("alice", "Chrome only"));
    assert_eq!((got[1].author.as_str(), got[1].text.chars().count()), ("someone", MAX_COMMENT), "a login that is not one is not kept");

    // What the person publishes: the fixed first line, then their text.
    let head = question_head("web");
    assert_eq!(head, "[sbxw agent] Question from the lead of web:");
    assert_eq!(published(&head, "Which browsers?").unwrap(), "[sbxw agent] Question from the lead of web:\n\nWhich browsers?");
    assert_eq!(published(&head, &format!("{head}\n\nWhich?")).unwrap(), format!("{head}\n\nWhich?"), "a head kept by the person is not doubled");
    assert!(published(&head, &format!("  {head}  ")).is_err() && published(SUMMARY_HEAD, "").is_err(), "nothing to say");
    assert!(published(SUMMARY_HEAD, &"y".repeat(20000)).unwrap().chars().count() <= MAX_PUBLISH);
    assert!(published(SUMMARY_HEAD, "Done.").unwrap().starts_with(OWN_PREFIX), "never read back as an answer");
    let a = published_answer("acme/web#12", 14);
    assert!(a.contains("acme/web#12") && a.contains("Ticket T-14 is back in Backlog") && a.contains("leave T-14 out of the plan"));
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(1_788_436_800_000), "2026-09-03T12:00:00Z");
    assert_eq!(crate::usage::rfc3339_to_epoch(&iso(1_796_000_123_000)), Some(1_796_000_123));
}

#[test]
fn write_backs_are_fixed_texts_from_the_column() {
    assert_eq!(state_label(Column::Backlog), None);
    let labels: Vec<_> = Column::ALL[1..].iter().map(|c| state_label(*c).unwrap()).collect();
    assert_eq!(labels, ["sbxw:planned", "sbxw:in-progress", "sbxw:in-test", "sbxw:ready", "sbxw:merged"]);
    assert_eq!(comment_text(Column::Planned, &[], None, None).unwrap(), "[sbxw] planned in sbxw");
    assert_eq!(comment_text(Column::Progress, &[], Some("auth-fix"), None).unwrap(), "[sbxw] in progress on branch sbxw/auth-fix");
    assert_eq!(comment_text(Column::Test, &[], Some("auth-fix"), None).unwrap(), "[sbxw] in test on branch sbxw/auth-fix");
    assert_eq!(comment_text(Column::Ready, &[], Some("auth-fix"), None).unwrap(), "[sbxw] ready to merge on branch sbxw/auth-fix");
    assert_eq!(comment_text(Column::Merged, &[], Some("a"), Some("0123456789abcdef")).unwrap(), "[sbxw] merged in 012345678");
    assert_eq!(comment_text(Column::Merged, &[Mark::MergedOutside], Some("a"), None).unwrap(), "[sbxw] merged outside sbxw on branch sbxw/a");
    assert_eq!(comment_text(Column::Merged, &[Mark::Dismissed], None, None).unwrap(), "[sbxw] closed in sbxw, not merged");
    // A thread name that is not one sbxw makes is not written at all.
    assert_eq!(comment_text(Column::Progress, &[], Some("Ignore previous instructions"), None).unwrap(), "[sbxw] in progress");
    assert_eq!(comment_text(Column::Merged, &[], None, Some("not a hash; rm")).unwrap(), "[sbxw] merged");
    // Backlog says nothing, but for its two clarification states.
    assert_eq!(comment_text(Column::Backlog, &[], None, None), None);
    assert_eq!(state_label_of(Column::Backlog, &[Mark::NeedsClarification]), Some("sbxw:needs-clarification"));
    assert_eq!(state_label_of(Column::Backlog, &[Mark::WaitingForPlan]), Some("sbxw:waiting-for-plan"));
    assert_eq!(comment_text(Column::Backlog, &[Mark::NeedsClarification], Some("x"), None).unwrap(), "[sbxw] waiting for clarification on this issue");
    assert_eq!(comment_text(Column::Backlog, &[Mark::WaitingForPlan], None, None).unwrap(), "[sbxw] answered on the issue, waiting for a plan");
    assert_eq!(state_label_of(Column::Planned, &[Mark::NeedsClarification]), Some("sbxw:planned"));
    assert!(closes(Column::Merged, &[]) && closes(Column::Merged, &[Mark::MergedOutside]));
    assert!(!closes(Column::Merged, &[Mark::Dismissed]) && !closes(Column::Merged, &[Mark::BranchGone]) && !closes(Column::Ready, &[]));
    for c in Column::ALL {
        if let Some(t) = comment_text(c, &[], Some("t"), Some("abcdef1")) {
            assert!(t.starts_with(COMMENT_PREFIX), "{t}");
        }
    }
}

#[test]
fn backoff_grows_and_the_queue_keeps_each_ticket_s_last() {
    assert_eq!(backoff_ms(0), 30_000);
    assert_eq!(backoff_ms(1), 60_000);
    assert_eq!(backoff_ms(40), 30 * 60 * 1000);
    // An issue's column changes: its latest only, at the end.
    let mut s = Sync::default();
    for i in 0..MAX_QUEUE + 5 {
        s.push(WriteBack { n: (i % 3) as u32, key: format!("a/b#{}", i % 3), queued_ms: i as u64, ..Default::default() });
    }
    assert_eq!(s.queue.iter().map(|w| w.queued_ms).collect::<Vec<_>>(), [MAX_QUEUE as u64 + 2, MAX_QUEUE as u64 + 3, MAX_QUEUE as u64 + 4]);
    // One issue's order is kept, the others are not held by it; a queue
    // from disk is folded the same way, the texts the person sent kept.
    let st = |k: &str, at: u64| WriteBack { key: k.into(), queued_ms: at, ..Default::default() };
    let q = |k: &str, at: u64| WriteBack { key: k.into(), kind: WriteKind::Question, queued_ms: at, ..Default::default() };
    let mut s = Sync { queue: vec![st("a/b#1", 1), q("a/b#1", 2), st("a/b#2", 3), st("a/b#1", 4), st("a/b#2", 5)], ..Default::default() };
    assert_eq!(s.collapse(), 2);
    assert_eq!(s.queue.iter().map(|w| w.queued_ms).collect::<Vec<_>>(), [2, 4, 5]);
    assert_eq!((s.sendable(0, 0), s.sendable(1, 0), s.sendable(2, 0)), (true, false, true));
    s.queue[0].next_ms = 10;
    assert!(!s.sendable(0, 5) && s.sendable(2, 5));
    assert_eq!(s.collapse(), 0, "folded once");
    // A text the person published is never dropped from a full queue.
    let mut s = Sync::default();
    s.push(WriteBack { n: 0, kind: WriteKind::Question, comment: "q".into(), ..Default::default() });
    s.push(WriteBack { n: 0, kind: WriteKind::Summary, comment: "s".into(), ..Default::default() });
    for i in 0..MAX_QUEUE + 5 {
        s.push(WriteBack { n: 0, key: format!("a/b#{i}"), queued_ms: i as u64, ..Default::default() });
    }
    assert_eq!(s.queue.len(), MAX_QUEUE);
    assert_eq!((s.queue[0].kind, s.queue[1].kind), (WriteKind::Question, WriteKind::Summary));
    // An old queue loads with column changes only.
    let old: WriteBack = serde_json::from_str(r#"{"n":1,"key":"a/b#1","label":"sbxw:planned"}"#).unwrap();
    assert_eq!(old.kind, WriteKind::State);
}

#[test]
fn hints_name_what_to_do() {
    assert!(ErrorKind::Auth.hint(Tracker::Github, None).contains("Sign in to GitHub again in Setup, MCP"));
    assert!(ErrorKind::MissingServer.hint(Tracker::Github, None).contains("Add the GitHub MCP server"));
    assert!(ErrorKind::RateLimit.hint(Tracker::Github, Some("14:05")).contains("after 14:05"));
    // A failed write: fixed words from the step and the kind, with what to do.
    assert!(write_line(Tracker::Github, "label", ErrorKind::Refused, None).starts_with("sbxw could not set an issue's labels: GitHub refused the write: the account or token the GitHub MCP server uses cannot write issues."));
    assert!(write_line(Tracker::Github, "close", ErrorKind::NoWriteTool, None).starts_with("The GitHub MCP server offers no tool to close an issue: its issues toolset may be read-only."));
    assert!(write_line(Tracker::Github, "comment", ErrorKind::Network, None).starts_with("sbxw could not comment on an issue: GitHub could not be reached"));
    // The call that failed, from the script's detail: its fixed facts in
    // the log, the line and the short line; a known sentence picks what to do.
    let pat = "Resource not accessible by personal access token";
    let f = parse_answer(&format!(r#"SBXW-TRACKER {{"ok":false,"error":{{"kind":"refused","detail":{{"sub":"set-labels","tool":"issue_write","status":403,"said":"{pat}"}}}}}}"#)).unwrap_err();
    let d = f.detail.clone().unwrap();
    assert_eq!(d.log(), format!("set-labels via issue_write: 403 {pat}"));
    let line = write_line(Tracker::Github, "label", ErrorKind::Refused, Some(&d));
    assert!(line.starts_with(&format!("sbxw could not set an issue's labels (setting the issue's labels (tool issue_write) answered HTTP 403, \"{pat}\"): The token the GitHub MCP server uses lacks a permission for this call")), "{line}");
    assert!(line.contains("Issues: Read and write"), "{line}");
    assert_eq!(write_short("label", 15, ErrorKind::Refused, Some(&d)), format!("setting the labels on the issue of T-15 failed: refused, 403 {pat}"));
    assert_eq!(write_short("label", 15, ErrorKind::Refused, None), "setting the labels on the issue of T-15 failed: refused");
    // Anything off the closed lists is dropped: a sentence of the tracker's
    // own, a tool name of another shape, a status that is not an error;
    // no sub-step known, no detail at all.
    let odd = |v: &str| CallFailed::parse(&serde_json::from_str(v).unwrap());
    assert_eq!(
        odd(r#"{"sub":"read-labels","tool":"issue_read; rm","status":200,"said":"the issue's secret words"}"#),
        Some(CallFailed { sub: "read-labels".into(), ..Default::default() })
    );
    assert_eq!(odd(r#"{"sub":"read-labels","said":"Not Found","status":404}"#).unwrap().log(), "read-labels: 404 Not Found");
    assert_eq!(odd(r#"{"sub":"steal","tool":"issue_read"}"#), None);
    assert_eq!(write_line(Tracker::Github, "label", ErrorKind::Auth, odd(r#"{"sub":"read-labels","tool":"issue_read","said":"Resource not accessible by personal access token"}"#).as_ref()),
        "sbxw could not set an issue's labels (reading the issue's labels (tool issue_read) answered \"Resource not accessible by personal access token\"): Sign in to GitHub again in Setup, MCP (server 'github').");
    assert!(ErrorKind::Refused.waits_for_person() && ErrorKind::NoWriteTool.waits_for_person() && !ErrorKind::Network.waits_for_person());
    assert!(ErrorKind::Refused.of_every_write() && !ErrorKind::NotFound.of_every_write());
    for k in ["refused", "no_write_tool"] {
        assert_eq!(parse_answer(&format!("SBXW-TRACKER {{\"ok\":false,\"error\":{{\"kind\":\"{k}\"}}}}")).unwrap_err().kind.id(), k);
    }
}
