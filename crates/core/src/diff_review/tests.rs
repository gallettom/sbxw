//! New module, new tests: the diff review's rules, one test per rule.

use super::*;

const H1: &str = "1111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222";

/// A hunk from lines written as a patch writes them (` `, `+`, `-`), the
/// sides counted from `old` and `new`.
fn hunk(old: u32, new: u32, lines: &[&str]) -> Hunk {
    let (mut o, mut n) = (old, new);
    let mut out = vec![];
    for l in lines {
        let (k, text) = l.split_at(1);
        let (kind, lo, ln) = match k {
            "+" => (LineKind::Added, None, Some(n)),
            "-" => (LineKind::Removed, Some(o), None),
            _ => (LineKind::Context, Some(o), Some(n)),
        };
        o += lo.is_some() as u32;
        n += ln.is_some() as u32;
        out.push(DiffLine { kind, old: lo, new: ln, text: text.into(), no_newline: false });
    }
    let ol = out.iter().filter(|l| l.old.is_some()).count() as u32;
    let nl = out.iter().filter(|l| l.new.is_some()).count() as u32;
    Hunk { header: format!("@@ -{old},{ol} +{new},{nl} @@ fn f()"), old_start: old, old_lines: ol, new_start: new, new_lines: nl, lines: out }
}

fn review() -> DiffReview {
    DiffReview::new("p-1", "sb", Source::Ci, "b", "mb", H1, 1)
}

fn on_lines(kind: DiffRemarkKind, file: &str, from: u32, quote: &str, hunk: &str, text: &str, to: Addressee) -> DiffRemarkDraft {
    let n = quote.split('\n').count() as u32;
    DiffRemarkDraft {
        kind,
        file: file.into(),
        side: Side::New,
        lines: Some(LineRange { from, to: from + n - 1 }),
        quote: quote.into(),
        hunk: hunk.into(),
        text: text.into(),
        to,
        head: H1.into(),
    }
}

fn global(text: &str, to: Addressee) -> DiffRemarkDraft {
    DiffRemarkDraft { kind: DiffRemarkKind::Global, file: String::new(), side: Side::New, lines: None, quote: String::new(), hunk: String::new(), text: text.into(), to, head: H1.into() }
}

fn api() -> Addressee {
    Addressee::Thread("api".into())
}

const HDR: &str = "@@ -1,3 +1,4 @@";

#[test]
fn a_source_keeps_unknown_kinds_verbatim_and_a_review_is_one_per_plan_and_source() {
    for s in ["ci", "thread:api", "pull:12", "batch:b-1"] {
        let src: Source = s.parse().unwrap();
        assert_eq!(src.to_string(), s);
        assert_eq!(serde_json::to_string(&src).unwrap(), format!("\"{s}\""));
    }
    assert_eq!("pull:12".parse::<Source>().unwrap(), Source::Other("pull:12".into()), "a later kind, kept as written");
    for bad in ["", "thread:", "thread:Bad", "ci:x", "PULL:1", "pull:", "pull:a b", "nothing"] {
        assert!(bad.parse::<Source>().is_err(), "{bad:?}");
    }
    assert_eq!(Source::Ci.label(H1), "the CI branch at 1111111");
    assert_eq!(Source::Thread("api".into()).label(H2), "sbxw/api at 2222222");
    // One per plan and source; open never moves an existing review's head.
    let mut book = ReviewBook::new();
    book.open("p-1", "sb", Source::Ci, "b", "mb", H1, 1).unwrap().draft(global("hi", Addressee::Lead), 2).unwrap();
    let again = book.open("p-1", "sb", Source::Ci, "b", "mb", H2, 3).unwrap();
    assert_eq!((again.head.as_str(), again.remarks.len()), (H1, 1));
    book.open("p-1", "sb", Source::Thread("api".into()), "b", "mb", H2, 3).unwrap();
    assert_eq!(book.of_plan("p-1").len(), 2);
    for i in 0..MAX_REVIEWS_PER_PLAN - 2 {
        book.open("p-1", "sb", Source::Other(format!("pull:{i}")), "b", "mb", H1, 4).unwrap();
    }
    let e = book.open("p-1", "sb", Source::Other("pull:99".into()), "b", "mb", H1, 4).unwrap_err();
    assert!(e.contains(&MAX_REVIEWS_PER_PLAN.to_string()), "{e}");
    // A new head keeps the review and its remarks.
    let r = book.get_mut("p-1", &Source::Ci).unwrap();
    r.set_head("b2", "mb2", H2, &BTreeMap::new(), 5);
    assert_eq!((r.base.as_str(), r.merge_base.as_str(), r.head.as_str(), r.remarks.len()), ("b2", "mb2", H2, 1));
    assert_eq!(book.retain_plans(|p| p != "p-1"), vec!["sb".to_string()]);
    assert!(book.of_plan("p-1").is_empty());
}

#[test]
fn a_draft_must_fit_its_kind_and_the_head_the_screen_drew() {
    let mut r = review();
    let ok = on_lines(DiffRemarkKind::Comment, "src/a.rs", 2, "b\nc", HDR, "Why?", Addressee::Lead);
    let id = r.draft(ok.clone(), 2).unwrap();
    let x = r.remark(&id).unwrap();
    assert_eq!((x.id.as_str(), x.head.as_str(), x.at.as_str(), x.draft), ("r1", H1, H1, true));
    let bad = |d: DiffRemarkDraft| review().draft(d, 2).unwrap_err();
    assert!(bad(DiffRemarkDraft { head: H2.into(), ..ok.clone() }).contains("read it again"), "an older drawing");
    assert!(bad(DiffRemarkDraft { text: String::new(), ..ok.clone() }).contains("needs words"));
    assert!(bad(DiffRemarkDraft { lines: None, ..ok.clone() }).contains("on lines"));
    assert!(bad(DiffRemarkDraft { lines: Some(LineRange { from: 2, to: 4 }), ..ok.clone() }).contains("one line each"), "3 lines, 2 quoted");
    assert!(bad(DiffRemarkDraft { lines: Some(LineRange { from: 0, to: 1 }), ..ok.clone() }).contains("not a range"));
    assert!(bad(DiffRemarkDraft { hunk: String::new(), ..ok.clone() }).contains("header"));
    assert!(bad(DiffRemarkDraft { hunk: "-1 +1".into(), ..ok.clone() }).contains("not a hunk header"));
    assert!(bad(DiffRemarkDraft { file: "../x".into(), ..ok.clone() }).contains("not a path"));
    assert!(bad(DiffRemarkDraft { file: String::new(), ..ok.clone() }).contains("general comment"));
    assert!(bad(DiffRemarkDraft { kind: DiffRemarkKind::File, ..ok.clone() }).contains("not on lines"));
    // Unclear and split need no words; a file and a hunk remark do.
    review().draft(DiffRemarkDraft { kind: DiffRemarkKind::Unclear, text: String::new(), ..ok.clone() }, 2).unwrap();
    let file = DiffRemarkDraft { kind: DiffRemarkKind::File, lines: None, quote: String::new(), hunk: String::new(), ..ok.clone() };
    review().draft(file.clone(), 2).unwrap();
    assert!(bad(DiffRemarkDraft { text: String::new(), ..file.clone() }).contains("needs words"));
    let h = DiffRemarkDraft { kind: DiffRemarkKind::Hunk, lines: None, quote: String::new(), ..ok.clone() };
    review().draft(h.clone(), 2).unwrap();
    assert!(bad(DiffRemarkDraft { hunk: String::new(), ..h }).contains("header"));
    // One general comment per addressee: a second replaces its words.
    let g = r.draft(global("first", Addressee::Lead), 3).unwrap();
    assert_eq!(r.draft(global("second", Addressee::Lead), 4).unwrap(), g);
    assert_eq!(r.remark(&g).unwrap().text, "second");
    assert_ne!(r.draft(global("to api", api()), 4).unwrap(), g);
    assert!(r.readdress_draft(&g, api(), 5).unwrap_err().contains("already written"));
    // Edit, readdress, drop; a dropped id is never given again.
    r.edit_draft(&id, "  Why this?  ", 5).unwrap();
    assert_eq!(r.remark(&id).unwrap().text, "Why this?");
    assert!(r.edit_draft(&id, "", 5).unwrap_err().contains("needs words"));
    r.readdress_draft(&id, api(), 5).unwrap();
    assert_eq!(r.remark(&id).unwrap().to, api());
    r.drop_draft(&id, 6).unwrap();
    assert!(r.remark(&id).is_none());
    assert_eq!(r.draft(ok, 7).unwrap(), "r4");
    assert!(r.drop_draft("r99", 7).is_err());
}

#[test]
fn drafts_are_the_person_s_alone_until_sent() {
    let mut r = review();
    let sent = r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, "x", HDR, "sent words", Addressee::Lead), 2).unwrap();
    r.send(&Addressee::Lead, 3).unwrap();
    let draft = r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, "x", HDR, "secret draft", Addressee::Lead), 4).unwrap();
    for reader in [Addressee::Lead, api()] {
        assert!(r.visible_to(&reader).iter().all(|x| !x.draft));
        assert!(r.open_for(&reader).1.iter().all(|x| x.id != draft));
    }
    assert_eq!(r.visible_to(&Addressee::Lead).len(), 1);
    // A draft is refused as a remark that does not exist, word for word.
    let answer = |id: &str| AnswerIn { remark: id.into(), outcome: Some(Outcome::Done), answer: String::new(), passed_to: None };
    let on_draft = r.clone().answer(&Addressee::Lead, vec![answer(&draft)], &[], 5).unwrap_err();
    let on_none = r.clone().answer(&Addressee::Lead, vec![answer("r9")], &[], 5).unwrap_err();
    assert_eq!(on_draft.replace(&draft, "ID"), on_none.replace("r9", "ID"));
    let words = crate::messages::review_remarks(&r, &Addressee::Lead).unwrap();
    assert!(words.contains("sent words") && !words.contains("secret draft"), "{words}");
    assert!(r.remark(&sent).is_some());
    // The remark's Debug never holds the person's words or the quote.
    let dbg = format!("{:?}", r.remark(&draft).unwrap());
    assert!(!dbg.contains("secret") && dbg.contains("text_chars: 12"), "{dbg}");
    // Nor do the two inputs': the draft the screen sends, the agent's answer.
    let input = on_lines(DiffRemarkKind::Comment, "src/secret_path.rs", 1, "secret line", HDR, "secret words", Addressee::Lead);
    let dbg = format!("{input:?}");
    assert!(!dbg.contains("secret") && dbg.contains("text_chars: 12") && dbg.contains("quote_chars: 11") && dbg.contains("head: \"1111111\""), "{dbg}");
    let a = AnswerIn { remark: "r1".into(), outcome: Some(Outcome::NotDone), answer: "secret reason".into(), passed_to: Some("api".into()) };
    let dbg = format!("{a:?}");
    assert!(!dbg.contains("secret") && dbg.contains("answer_chars: 13") && dbg.contains("remark: \"r1\"") && dbg.contains("NotDone") && dbg.contains("\"api\""), "{dbg}");
}

#[test]
fn re_anchoring_finds_moved_lines_and_outdates_changed_or_gone_ones() {
    let old = vec![hunk(10, 10, &[" a", "-b", "+B", " c", " d"])];
    let mut r = DiffReview::new("p-1", "sb", Source::Ci, "b", "mb", H1, 1);
    let hdr = &old[0].header;
    let moved = r.draft(on_lines(DiffRemarkKind::Comment, "f.rs", 11, "B\nc", hdr, "w", Addressee::Lead), 2).unwrap();
    let changed = r.draft(on_lines(DiffRemarkKind::Comment, "f.rs", 13, "d", hdr, "w", Addressee::Lead), 2).unwrap();
    let old_side = r.draft(DiffRemarkDraft { side: Side::Old, ..on_lines(DiffRemarkKind::Split, "f.rs", 11, "b", hdr, "", Addressee::Lead) }, 2).unwrap();
    let gone = r.draft(on_lines(DiffRemarkKind::Unclear, "g.rs", 1, "x", hdr, "", Addressee::Lead), 2).unwrap();
    let file = r.draft(DiffRemarkDraft { kind: DiffRemarkKind::File, lines: None, quote: String::new(), hunk: String::new(), ..on_lines(DiffRemarkKind::Comment, "f.rs", 1, "x", hdr, "file words", Addressee::Lead) }, 2).unwrap();
    let hunk_r = r.draft(DiffRemarkDraft { kind: DiffRemarkKind::Hunk, lines: None, quote: "B".into(), ..on_lines(DiffRemarkKind::Comment, "f.rs", 1, "x", hdr, "hunk words", Addressee::Lead) }, 2).unwrap();
    let g = r.draft(global("all", Addressee::Lead), 2).unwrap();
    assert_eq!(r.files_to_reanchor(), vec!["f.rs".to_string(), "g.rs".to_string()]);
    // The CI rebuilt: three lines inserted above, `d` changed, g.rs gone.
    let new = vec![hunk(10, 13, &[" a", "-b", "+B", " c", "-d", "+D"])];
    let patches = BTreeMap::from([("f.rs".to_string(), Some(new.clone())), ("g.rs".to_string(), None)]);
    let done = r.set_head("b", "mb", H2, &patches, 3);
    assert_eq!(done, Reanchored { placed: 4, outdated: 2, newly_outdated: 2 });
    let at = |id: &str| r.remark(id).unwrap().clone();
    assert_eq!((at(&moved).lines, at(&moved).at.as_str(), at(&moved).outdated), (Some(LineRange { from: 14, to: 15 }), H2, false));
    assert_eq!(at(&moved).hunk, new[0].header, "its hunk now");
    assert_eq!((at(&changed).outdated, at(&changed).lines, at(&changed).quote.as_str(), at(&changed).at.as_str()), (true, Some(LineRange { from: 13, to: 13 }), "d", H1), "keeps its quote and last place");
    assert_eq!((at(&old_side).outdated, at(&old_side).lines), (false, Some(LineRange { from: 11, to: 11 })), "the old side, by old numbers");
    assert!(at(&gone).outdated, "its file left the range");
    assert!(!at(&file).outdated && !at(&hunk_r).outdated && !at(&g).outdated);
    assert_eq!(at(&hunk_r).hunk, new[0].header, "found by its quote, the header moved");
    assert_eq!(r.counts().outdated, 2);
    // Again on the same head: nothing more is newly outdated; deterministic.
    let again = r.clone().set_head("b", "mb", H2, &patches, 4);
    assert_eq!(again, Reanchored { placed: 4, outdated: 2, newly_outdated: 0 });
    // The file gone from the map entirely: every remark on it outdated,
    // the general comment never.
    let none = r.clone().set_head("b", "mb", H1, &BTreeMap::new(), 5);
    assert_eq!(none, Reanchored { placed: 0, outdated: 6, newly_outdated: 4 });
}

#[test]
fn re_anchoring_reads_the_hunks_git_s_parser_gives() {
    let patch = "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -10,3 +10,3 @@ fn f()\n a\n-b\n+B\n c\n";
    let h = crate::diff::parse_patch(patch).unwrap();
    assert_eq!(h, vec![hunk(10, 10, &[" a", "-b", "+B", " c"])], "the test helper builds what git's parser does");
    assert_eq!(find_lines(&h, Side::New, "B\nc", None), Some((LineRange { from: 11, to: 12 }, "@@ -10,3 +10,3 @@ fn f()".into())));
}

#[test]
fn duplicated_lines_go_to_the_run_nearest_their_last_place() {
    let h = vec![hunk(1, 1, &[" }", " x", " }", " y", " }"]), hunk(40, 40, &[" }", "+z"])];
    assert_eq!(find_lines(&h, Side::New, "}", Some(3)), Some((LineRange { from: 3, to: 3 }, h[0].header.clone())));
    assert_eq!(find_lines(&h, Side::New, "}", Some(38)), Some((LineRange { from: 40, to: 40 }, h[1].header.clone())));
    assert_eq!(find_lines(&h, Side::New, "}", Some(2)), Some((LineRange { from: 1, to: 1 }, h[0].header.clone())), "a tie: the first");
    assert_eq!(find_lines(&h, Side::New, "}", None).unwrap().0.from, 1);
    assert_eq!(find_lines(&h, Side::New, "x\n}\ny", None).unwrap().0, LineRange { from: 2, to: 4 });
    assert_eq!(find_lines(&h, Side::New, "y\n}\n}", None), None, "a run never crosses hunks");
    assert_eq!(find_lines(&h, Side::Old, "z", None), None, "an added line is not on the old side");
    assert_eq!(find_lines(&h, Side::New, "", None), None);
    // Bounded: past MAX_PATCH_LINES lines the patch is not looked at.
    let mut long: Vec<String> = vec![" a".into(); MAX_PATCH_LINES];
    long.push(" needle".into());
    let refs: Vec<&str> = long.iter().map(String::as_str).collect();
    assert_eq!(find_lines(&[hunk(1, 1, &refs)], Side::New, "needle", None), None);
    assert_eq!(header_core("@@ -1,3 +1,4 @@ fn f()"), "@@ -1,3 +1,4 @@");
}

#[test]
fn a_round_takes_one_addressee_s_drafts_and_is_answered_when_each_has_an_outcome() {
    let mut r = review();
    let a = r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, "x", HDR, "one", Addressee::Lead), 2).unwrap();
    let b = r.draft(on_lines(DiffRemarkKind::Split, "a.rs", 1, "x", HDR, "", Addressee::Lead), 2).unwrap();
    let c = r.draft(on_lines(DiffRemarkKind::Comment, "b.rs", 1, "x", HDR, "for api", api()), 2).unwrap();
    assert!(r.send(&Addressee::Thread("web".into()), 3).unwrap_err().contains("no remark"));
    let r1 = r.send(&Addressee::Lead, 3).unwrap();
    assert_eq!((r1.n, r1.remarks.clone(), r1.head.as_str()), (1, vec![a.clone(), b.clone()], H1));
    assert!(r.remark(&c).unwrap().draft, "a draft to someone else stays");
    let r2 = r.send(&api(), 4).unwrap();
    assert_eq!((r2.n, r2.to.clone()), (2, api()));
    let threads = vec!["api".to_string(), "web".to_string()];
    let ans = |id: &str, o: Option<Outcome>, words: &str, pass: Option<&str>| AnswerIn { remark: id.into(), outcome: o, answer: words.into(), passed_to: pass.map(String::from) };
    // A thread answers only what is addressed or passed to it, and never passes.
    assert!(r.answer(&api(), vec![ans(&a, Some(Outcome::Done), "", None)], &threads, 5).unwrap_err().contains("not addressed or passed"));
    assert!(r.answer(&api(), vec![ans(&c, Some(Outcome::Done), "", Some("web"))], &threads, 5).unwrap_err().contains("only the lead"));
    r.answer(&api(), vec![ans(&c, Some(Outcome::Done), "fixed", None)], &threads, 5).unwrap();
    assert!(r.round_answered(2));
    // The lead: needs an outcome or a pass, words for not_done and question,
    // a thread of the plan; all or nothing.
    assert!(r.answer(&Addressee::Lead, vec![ans(&a, None, "", None)], &threads, 6).unwrap_err().contains("give an outcome"));
    assert!(r.answer(&Addressee::Lead, vec![ans(&a, Some(Outcome::Question), " ", None)], &threads, 6).unwrap_err().contains("needs an answer"));
    assert!(r.answer(&Addressee::Lead, vec![ans(&a, None, "", Some("db"))], &threads, 6).unwrap_err().contains("not a thread of plan p-1"));
    assert!(r.answer(&Addressee::Lead, vec![ans(&a, Some(Outcome::Done), "", None), ans(&a, Some(Outcome::Done), "", None)], &threads, 6).unwrap_err().contains("twice"));
    let before = r.clone();
    assert!(r.answer(&Addressee::Lead, vec![ans(&a, Some(Outcome::Done), "", None), ans("r9", Some(Outcome::Done), "", None)], &threads, 6).is_err());
    assert_eq!(r, before, "nothing applied");
    // Passed alone: unanswered, and now the thread's to answer.
    r.answer(&Addressee::Lead, vec![ans(&a, None, "", Some("api"))], &threads, 6).unwrap();
    assert_eq!((r.remark(&a).unwrap().passed_to.as_deref(), r.remark(&a).unwrap().answered()), (Some("api"), false));
    assert!(!r.round_answered(1));
    assert_eq!(r.counts(), ReviewCounts { drafts: 0, sent: 3, answered: 1, unanswered: 2, outdated: 0 });
    r.answer(&api(), vec![ans(&a, Some(Outcome::Partly), "half", None)], &threads, 7).unwrap();
    r.answer(&Addressee::Lead, vec![ans(&b, Some(Outcome::NotDone), "one idea", None)], &threads, 7).unwrap();
    assert!(r.round_answered(1));
    // A later answer replaces the earlier one; the lead answers any.
    r.answer(&Addressee::Lead, vec![ans(&a, Some(Outcome::Done), "", None)], &threads, 8).unwrap();
    let o = r.remark(&a).unwrap().outcome.clone().unwrap();
    assert_eq!((o.outcome, o.by, o.at_ms), (Outcome::Done, Addressee::Lead, 8));
    assert_eq!(r.counts(), ReviewCounts { drafts: 0, sent: 3, answered: 3, unanswered: 0, outdated: 0 });
    // What each reads: the thread its remarks of its last round, then
    // earlier ones to it or passed to it still unanswered.
    let ids = |v: Vec<&DiffRemark>| v.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
    let (last, mine) = r.open_for(&api());
    assert_eq!((last, ids(mine)), (Some(2), vec![c.clone()]), "a, passed to it, is answered");
    r.remarks.iter_mut().find(|x| x.id == a).unwrap().outcome = None;
    let (last, mine) = r.open_for(&api());
    assert_eq!((last, ids(mine)), (Some(2), vec![a.clone(), c.clone()]), "unanswered, from round 1");
    assert_eq!(r.open_for(&Addressee::Thread("web".into())), (None, vec![]));
    assert_eq!(ids(r.visible_to(&Addressee::Lead)), vec![a, b, c]);
}

#[test]
fn a_viewed_mark_holds_for_the_blob_it_was_made_on() {
    let mut r = review();
    r.mark_viewed("a.rs", "aaaa", 2).unwrap();
    r.mark_viewed("b.rs", "bbbb", 2).unwrap();
    assert!(r.is_viewed("a.rs", "aaaa") && !r.is_viewed("a.rs", "cccc"), "a different blob: not viewed");
    assert_eq!(r.progress([("a.rs", "aaaa"), ("b.rs", "b0b0"), ("c.rs", "cccc")]), (1, 3));
    // A deleted file is held against its blob at the merge base.
    r.mark_viewed("gone.rs", "dddd", 2).unwrap();
    let range = [file("a.rs", Some("aaaa"), Some("0000")), file("gone.rs", None, Some("dddd")), file("b.rs", Some("b0b0"), None)];
    assert_eq!(viewed_blob(&range[1]), "dddd");
    assert_eq!(r.progress_of(&range), (2, 3));
    r.unmark_viewed("a.rs", 3);
    assert_eq!(r.progress([("a.rs", "aaaa")]), (0, 1));
    assert!(r.mark_viewed("a.rs", "not hex", 4).is_err());
    assert!(r.mark_viewed("/etc/x", "aaaa", 4).is_err());
    for i in r.viewed.len()..MAX_VIEWED {
        r.mark_viewed(&format!("f{i}"), "aa", 5).unwrap();
    }
    assert!(r.mark_viewed("one-more", "aa", 6).unwrap_err().contains(&MAX_VIEWED.to_string()));
    r.mark_viewed("b.rs", "b0b0", 6).unwrap_or_else(|e| panic!("a file already marked is marked again at the limit: {e}"));
}

fn file(path: &str, blob: Option<&str>, old_blob: Option<&str>) -> RangeFile {
    RangeFile {
        path: path.into(),
        old_path: None,
        status: if blob.is_some() { crate::diff::FileStatus::Modified } else { crate::diff::FileStatus::Deleted },
        added: Some(1),
        removed: Some(1),
        binary: false,
        old_mode: None,
        new_mode: None,
        old_blob: old_blob.map(String::from),
        blob: blob.map(String::from),
        hunk_headers: None,
    }
}

fn ch(title: &str, parts: &[&str]) -> Chapter {
    Chapter { title: title.into(), sentence: String::new(), parts: parts.iter().map(|p| Part::from(p.to_string())).collect() }
}

#[test]
fn chapters_are_bounded_and_cleaned_as_lead_text() {
    let c = clean_chapters(vec![Chapter { title: "  The\nheart \u{202e} ".into(), sentence: "First\tthis.".into(), parts: vec![Part::from("a.rs#@@ -1,3 +1,4 @@ fn f()".to_string())] }]).unwrap();
    assert_eq!((c[0].title.as_str(), c[0].sentence.as_str()), ("The heart", "First this."));
    assert_eq!(c[0].parts[0], Part { path: "a.rs".into(), hunk: Some("@@ -1,3 +1,4 @@ fn f()".into()) });
    assert_eq!(serde_json::to_value(&c[0].parts).unwrap(), serde_json::json!(["a.rs#@@ -1,3 +1,4 @@ fn f()"]));
    let err = |v: Vec<Chapter>| clean_chapters(v).unwrap_err();
    assert!(err(vec![ch("x", &["a"]); MAX_CHAPTERS + 1]).contains(&MAX_CHAPTERS.to_string()));
    assert!(err(vec![ch(&"t".repeat(MAX_CHAPTER_TITLE + 1), &["a"])]).contains(&MAX_CHAPTER_TITLE.to_string()));
    assert!(err(vec![Chapter { sentence: "s".repeat(MAX_CHAPTER_SENTENCE + 1), ..ch("t", &["a"]) }]).contains(&MAX_CHAPTER_SENTENCE.to_string()));
    let many: Vec<String> = (0..=MAX_CHAPTER_PARTS).map(|i| format!("f{i}")).collect();
    assert!(err(vec![ch("t", &many.iter().map(String::as_str).collect::<Vec<_>>())]).contains(&MAX_CHAPTER_PARTS.to_string()));
    assert!(err(vec![ch(" ", &["a"])]).contains("needs a title"));
    assert!(err(vec![ch("t", &[])]).contains("names no file"));
    assert!(err(vec![ch("t", &["../x"])]).contains("not a path"));
    assert!(err(vec![ch("t", &["a#@@ nonsense"])]).contains("not a hunk header"));
    assert!(err(vec![ch("t", &["a"]), ch("u", &["a"])]).contains("named twice"));
    assert!(err(vec![ch("t", &["a#@@ -1 +1 @@ x", "a#@@ -1 +1 @@ y"])]).contains("named twice"), "the same hunk");
}

#[test]
fn chapters_place_hunks_fall_back_to_the_file_and_leave_the_rest_last() {
    let fh = |p: &str, h: Option<&[&str]>| RangeFile { hunk_headers: h.map(|h| h.iter().map(|s| s.to_string()).collect()), ..file(p, Some("aaaa"), None) };
    let files = vec![
        fh("core.rs", Some(&["@@ -1,2 +1,3 @@ fn a", "@@ -20,2 +21,3 @@ fn b"])),
        fh("api.rs", Some(&["@@ -5,1 +5,2 @@"])),
        fh("glue.rs", Some(&["@@ -1 +1 @@"])),
        fh("img.png", Some(&[])),
        fh("big.rs", None),
        fh("left.rs", Some(&["@@ -1 +1 @@"])),
    ];
    let chapters = vec![
        ch("Heart", &["core.rs#@@ -20,2 +21,3 @@", "api.rs#@@ -9,9 +9,9 @@", "img.png"]),
        ch("Effects", &["core.rs", "big.rs#@@ -1 +1 @@"]),
        ch("Gone", &["deleted.rs"]),
        ch("Glue", &["glue.rs"]),
    ];
    let placed = place_chapters(&chapters, &files);
    let names: Vec<&str> = placed.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(names, vec!["Heart", "Effects", "Glue", NOT_IN_A_CHAPTER], "an empty chapter is dropped, the rest last");
    let heart = &placed[0].files;
    assert_eq!(heart[0], PlacedFile { path: "core.rs".into(), hunks: vec!["@@ -20,2 +21,3 @@ fn b".into()], whole: false, fallback: false }, "matched on the header's core");
    assert_eq!(heart[1], PlacedFile { path: "api.rs".into(), hunks: vec!["@@ -5,1 +5,2 @@".into()], whole: true, fallback: true }, "its hunk is gone: the file");
    assert_eq!(heart[2], PlacedFile { path: "img.png".into(), hunks: vec![], whole: true, fallback: false });
    let effects = &placed[1].files;
    assert_eq!(effects[0], PlacedFile { path: "core.rs".into(), hunks: vec!["@@ -1,2 +1,3 @@ fn a".into()], whole: false, fallback: false }, "the hunks no chapter named");
    assert_eq!(effects[1], PlacedFile { path: "big.rs".into(), hunks: vec![], whole: true, fallback: false }, "headers not known: whole");
    assert_eq!(placed[3].files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["left.rs"]);
    assert!(placed[3].rest && !placed[0].rest);
    assert!(place_chapters(&[], &files).is_empty(), "no chapters: the screen shows threads then files");
}

#[test]
fn every_limit_is_a_refusal_that_says_it() {
    let mut r = review();
    let long = |n: usize| "x".repeat(n);
    let e = r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, "x", HDR, &long(MAX_TEXT + 1), Addressee::Lead), 2).unwrap_err();
    assert!(e.contains(&MAX_TEXT.to_string()) && !e.contains("xxx"), "{e}");
    let q = vec!["x"; MAX_QUOTE_LINES + 1].join("\n");
    assert!(r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, &q, HDR, "w", Addressee::Lead), 2).unwrap_err().contains(&MAX_QUOTE_LINES.to_string()));
    assert!(r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, &long(MAX_QUOTE_CHARS + 1), HDR, "w", Addressee::Lead), 2).unwrap_err().contains(&MAX_QUOTE_CHARS.to_string()));
    let hdr = format!("@@ -1 +1 @@ {}", long(MAX_HUNK_HEADER));
    assert!(r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, "x", &hdr, "w", Addressee::Lead), 2).unwrap_err().contains(&MAX_HUNK_HEADER.to_string()));
    assert!(r.draft(on_lines(DiffRemarkKind::Comment, &long(MAX_PATH + 1), 1, "x", HDR, "w", Addressee::Lead), 2).unwrap_err().contains(&MAX_PATH.to_string()));
    let d = || on_lines(DiffRemarkKind::Unclear, "a.rs", 1, "x", HDR, "", Addressee::Lead);
    for _ in 0..MAX_DRAFTS {
        r.draft(d(), 2).unwrap();
    }
    assert!(r.draft(d(), 2).unwrap_err().contains(&MAX_DRAFTS.to_string()));
    r.send(&Addressee::Lead, 3).unwrap();
    for _ in 0..MAX_DRAFTS {
        r.draft(d(), 4).unwrap();
    }
    r.send(&Addressee::Lead, 4).unwrap();
    for _ in r.remarks.len()..MAX_REVIEW_REMARKS {
        r.draft(d(), 5).unwrap();
    }
    assert!(r.draft(d(), 5).unwrap_err().contains(&MAX_REVIEW_REMARKS.to_string()));
    let mut r = review();
    for _ in 0..MAX_ROUNDS {
        r.draft(d(), 6).unwrap();
        r.send(&Addressee::Lead, 6).unwrap();
    }
    r.draft(d(), 7).unwrap();
    assert!(r.send(&Addressee::Lead, 7).unwrap_err().contains(&MAX_ROUNDS.to_string()));
}

#[test]
fn reviews_load_entry_by_entry_and_write_back_unchanged() {
    let mut r = review();
    r.draft(on_lines(DiffRemarkKind::Comment, "a.rs", 1, "x", HDR, "w", Addressee::Lead), 2).unwrap();
    r.send(&Addressee::Lead, 3).unwrap();
    r.mark_viewed("a.rs", "abc", 4).unwrap();
    let t = DiffReview::new("p-2", "sb", "pull:7".parse().unwrap(), "b", "mb", H2, 5);
    let text = serialize_reviews(&[r.clone(), t.clone()]);
    let (ok, bad) = parse_reviews(&text).unwrap();
    assert_eq!((ok, bad), (vec![r.clone(), t.clone()], vec![]));
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v[0]["remarks"][0]["lines"], serde_json::json!([1, 1]));
    assert_eq!(v[1]["source"], "pull:7", "a later kind written back as read");
    // One entry this build cannot read: named by plan and source, the
    // others load.
    let mut list: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    list.insert(1, serde_json::json!({ "plan": "p-9", "source": "ci", "base": 3, "secret": "the person's words" }));
    let (ok, bad) = parse_reviews(&serde_json::to_string(&list).unwrap()).unwrap();
    assert_eq!(ok, vec![r, t]);
    assert_eq!(bad.len(), 1);
    assert!(bad[0].starts_with("p-9 ci: ") && !bad[0].contains("person's words"), "{}", bad[0]);
    assert!(parse_reviews("{}").is_none(), "not a list");
    assert_eq!(parse_reviews("[]").unwrap(), (vec![], vec![]), "no reviews");
}
