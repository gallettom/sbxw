//! The person's diff review through the daemon, against a real git
//! repository: a thread's branch and a CI tip opened, remarks and viewed
//! marks, the refusals before the core, a moved head re-anchored, a round
//! delivered, the agents reading and answering only what is theirs,
//! chapters on propose_merge, and the reviews' file. Every test runs in a
//! temporary sbxw home; none writes the real state.

use crate::app::App;
use crate::pty::PtySession;
use crate::testing::git;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sbxw_core::diff_review::{self, Addressee, DiffRemarkDraft, DiffRemarkKind, DiffReview, Source};
use sbxw_core::inbox::To;
use sbxw_core::plans::{Built, CiStep, PlanThread, TestsChoice, ThreadState, Variant};
use sbxw_core::session::SessionKey;
use sbxw_core::testq::PlanTests;
use sbxw_core::SandboxRef;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const WORDS: &str = "SECRET-REMARK-WORDS";

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
}

fn commit(ws: &Path, file: &str, text: &str) -> String {
    if let Some(dir) = Path::new(file).parent() {
        std::fs::create_dir_all(ws.join(dir)).unwrap();
    }
    std::fs::write(ws.join(file), text).unwrap();
    git(ws, &["add", "-A"]);
    git(ws, &["commit", "-q", "-m", file]);
    git(ws, &["rev-parse", "HEAD"])
}

/// One more commit on `sbxw/<thread>` (made from main the first time).
fn on_branch(ws: &Path, thread: &str, file: &str, text: &str) -> String {
    let br = format!("sbxw/{thread}");
    if git(ws, &["branch", "--list", &br]).is_empty() {
        git(ws, &["checkout", "-q", "-b", &br, "main"]);
    } else {
        git(ws, &["checkout", "-q", &br]);
    }
    let tip = commit(ws, file, text);
    git(ws, &["checkout", "-q", "main"]);
    tip
}

fn t(name: &str) -> PlanThread {
    PlanThread { name: name.into(), goal: "g".into(), scope: String::new(), repo: None, model: None, effort: None, state: ThreadState::Starting, summary: String::new(), updated_ms: 0, set_by: None, ticket: None }
}

struct Rig {
    state: tempfile::TempDir,
    ws: tempfile::TempDir,
    app: Arc<App>,
    sb: SandboxRef,
}

/// Sandbox `name` on a repository with `main` (`a.txt`).
fn rig_named(name: &str) -> Rig {
    let state = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    git(ws.path(), &["init", "-q", "-b", "main"]);
    commit(ws.path(), "a.txt", "one\ntwo\n");
    let app = crate::testing::app_in(state.path());
    let sb = SandboxRef::parse(name).unwrap();
    app.store.update(&sb, |r| {
        r.workspace = Some(ws.path().to_path_buf());
        r.token = Some(format!("tok-{name}"));
    })
    .unwrap();
    Rig { state, ws, app, sb }
}

impl Rig {
    /// An approved split plan `id` of `names`, all done, with a test command.
    fn plan(&self, id: &str, names: &[&str]) {
        let mut b = self.app.plans.lock().unwrap();
        let threads: Vec<PlanThread> = names.iter().map(|n| t(n)).collect();
        b.propose(id.into(), &self.sb.to_string(), "s", threads.clone(), Variant::Split, "independent", Some("lead"), 1).unwrap();
        b.note_proposed_tests(id, PlanTests::proposed(Some("true"), Some(5)).unwrap());
        b.approve_with(id, threads, None, None, TestsChoice::Approve, 2).unwrap();
        for n in names {
            b.set_thread(&self.sb.to_string(), n, ThreadState::Done, "done", false, 3).unwrap();
        }
    }

    fn base(&self) -> String {
        format!("/api/sandboxes/{}/plans", self.sb)
    }

    async fn ui(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        ui(&self.app, method, path, body).await
    }

    fn reviews_file(&self) -> std::path::PathBuf {
        super::reviews_dir(&self.app.store.paths).join(format!("{}.json", self.sb))
    }
}

async fn answer(res: axum::response::Response) -> (StatusCode, Value) {
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 22).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// The person's screen: the UI listener, signed in.
async fn ui(app: &Arc<App>, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:7681")
        .header("content-type", "application/json")
        .body(if method == "GET" { Body::empty() } else { Body::from(body.to_string()) })
        .unwrap();
    answer(crate::testing::signed_in(app.clone()).oneshot(req).await.unwrap()).await
}

/// A relay server of sandbox `sb`: a post to the agent listener with its token.
async fn agent(app: &Arc<App>, sb: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let token = app.store.token(SandboxRef::parse(sb).unwrap()).unwrap();
    let req = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    answer(crate::http::agent_router(app.clone()).oneshot(req).await.unwrap()).await
}

async fn main_pty(app: &Arc<App>, sb: &SandboxRef, typed: &Path) -> Arc<PtySession> {
    let script = format!("printf '\\033[?2004h'; stty raw -echo 2>/dev/null; exec cat >> '{}'", typed.display());
    let (s, _) = app
        .sessions
        .get_or_open(&SessionKey::agent(sb), 0, || async move { Ok(crate::pty::Spawn { program: "sh".into(), args: vec!["-c".into(), script], env: vec![] }) })
        .await
        .unwrap();
    for _ in 0..100 {
        if sbxw_core::terminal::bracketed_paste_enabled(&s.replay()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s
}

/// The rig's main session made lead, as the Team button does.
async fn lead(r: &Rig) {
    main_pty(&r.app, &r.sb, &r.state.path().join("main.typed")).await;
    r.app.ingest_hook(&r.sb, json!({"hook_event_name": "SessionStart", "session_id": "s1", "hook_version": 2}));
    r.app.lead(&r.sb).await.unwrap();
    r.app.lead_ack(&r.sb, None).unwrap();
}

fn line_remark(file: &str, line: u32, quote: &str, hunk: &str, to: &str, head: &str) -> Value {
    json!({ "kind": "comment", "file": file, "side": "new", "lines": [line, line], "quote": quote, "hunk": hunk, "text": format!("{WORDS} on {quote}"), "to": to, "head": head })
}

/// New test a_thread_branch_review_opens_takes_remarks_marks_files_and_follows_the_branch:
/// the person's review routes and the thread source are new; nothing
/// covered opening a range on a thread's branch, the refusals the daemon
/// owes before the core, the viewed progress, re-anchoring on a moved
/// branch, nor the reviews' file surviving a restart.
#[tokio::test]
async fn a_thread_branch_review_opens_takes_remarks_marks_files_and_follows_the_branch() {
    if !has_git() {
        return;
    }
    let r = rig_named("myapp");
    let ws = r.ws.path();
    let tip = on_branch(ws, "a", "src/lib.rs", "fn a() {}\nfn b() {}\nfn c() {}\n");
    on_branch(ws, "a", "notes.md", "hello\n");
    let tip2 = git(ws, &["rev-parse", "sbxw/a"]);
    assert_ne!(tip, tip2);
    r.plan("p1", &["a", "b"]);
    let main = git(ws, &["rev-parse", "main"]);
    let review = format!("{}/p1/review/thread:a", r.base());

    // Opened: the branch's tip against main, its files, nothing viewed.
    let (st, v) = r.ui("GET", &review, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let v = &v["review"];
    assert_eq!((v["head"].as_str(), v["base"].as_str(), v["source"].as_str()), (Some(tip2.as_str()), Some(main.as_str()), Some("thread:a")), "{v}");
    let files: Vec<&str> = v["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(files, ["notes.md", "src/lib.rs"]);
    assert_eq!(v["progress"], json!({ "viewed": 0, "total": 2, "line": "0 of 2 files viewed" }));
    assert_eq!((v["chapters"].as_array().map(Vec::len), v["reanchored"].clone()), (Some(0), Value::Null), "no chapters: the screen shows threads then files");
    assert!(!r.reviews_file().exists(), "reading writes nothing");

    // One file's patch, and a file not in the range.
    let (st, p) = r.ui("GET", &format!("{review}/file?path=src/lib.rs"), json!({})).await;
    assert_eq!(st, StatusCode::OK, "{p}");
    let hunk = p["patch"]["hunks"][0]["header"].as_str().unwrap().to_string();
    assert_eq!((p["patch"]["hunks"][0]["new_lines"].as_u64(), p["viewed"].as_bool()), (Some(3), Some(false)));
    assert_eq!(r.ui("GET", &format!("{review}/file?path=a.txt"), json!({})).await.0, StatusCode::NOT_FOUND);

    // The three refusals before the core.
    let remarks = format!("{review}/remarks");
    let (st, e) = r.ui("POST", &remarks, line_remark("src/lib.rs", 2, "fn b() {}", &hunk, "lead", "abc123")).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "a head that is not a full hash: {e}");
    let (st, e) = r.ui("POST", &remarks, line_remark("src/lib.rs", 2, "fn b() {}", &hunk, "lead", &tip)).await;
    assert_eq!(st, StatusCode::CONFLICT, "an older head: {e}");
    assert!(e["error"].as_str().unwrap().contains("since this was drawn"), "{e}");
    let (st, e) = r.ui("POST", &remarks, line_remark("src/lib.rs", 2, "fn b() {}", &hunk, "thread:zed", &tip2)).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "not a thread of the plan: {e}");
    assert!(e["error"].as_str().unwrap().contains("zed is not a thread of plan p1"), "{e}");
    let (st, e) = r.ui("POST", &remarks, line_remark("a.txt", 1, "one", "@@ -1,2 +1,2 @@", "lead", &tip2)).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "a file not in the range: {e}");
    // Another sandbox's plan, and a source this sbxw does not review.
    assert_eq!(r.ui("GET", "/api/sandboxes/other/plans/p1/review/thread:a", json!({})).await.0, StatusCode::NOT_FOUND);
    let (st, e) = r.ui("GET", &format!("{}/p1/review/pull:12", r.base()), json!({})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(e["error"].as_str().unwrap().contains("not supported yet"), "{e}");
    assert!(!r.reviews_file().exists(), "a refusal writes nothing");

    // Two remarks, then the file is written.
    let (st, v) = r.ui("POST", &remarks, line_remark("src/lib.rs", 2, "fn b() {}", &hunk, "lead", &tip2)).await;
    assert_eq!((st, v["remark"].as_str()), (StatusCode::OK, Some("r1")), "{v}");
    let (_, v) = r.ui("POST", &remarks, line_remark("src/lib.rs", 3, "fn c() {}", &hunk, "thread:a", &tip2)).await;
    assert_eq!(v["review"]["counts"]["drafts"], 2, "{v}");
    assert!(r.reviews_file().exists());
    // Edited, readdressed, one more dropped.
    let (st, v) = r.ui("POST", &format!("{remarks}/r2"), json!({ "text": "better words", "to": "thread:b" })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let r2 = v["review"]["remarks"].as_array().unwrap().iter().find(|x| x["id"] == "r2").unwrap().clone();
    assert_eq!((r2["text"].as_str(), r2["to"].as_str()), (Some("better words"), Some("thread:b")));
    assert_eq!(r.ui("POST", &format!("{remarks}/r2"), json!({ "to": "thread:zed" })).await.0, StatusCode::BAD_REQUEST);
    let (_, v) = r.ui("POST", &remarks, json!({ "kind": "file", "file": "notes.md", "text": "drop me", "to": "lead", "head": tip2 })).await;
    let r3 = v["remark"].as_str().unwrap().to_string();
    let (_, v) = r.ui("POST", &format!("{remarks}/{r3}/drop"), json!({})).await;
    assert_eq!(v["review"]["counts"]["drafts"], 2, "{v}");

    // Viewed marks and the progress.
    let viewed = format!("{review}/viewed");
    let (st, v) = r.ui("POST", &viewed, json!({ "path": "src/lib.rs", "head": tip2 })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["review"]["progress"]["line"], "1 of 2 files viewed");
    r.ui("POST", &viewed, json!({ "path": "notes.md", "head": tip2 })).await;
    let (_, v) = r.ui("POST", &viewed, json!({ "path": "notes.md", "head": tip2, "viewed": false })).await;
    assert_eq!(v["review"]["progress"]["line"], "1 of 2 files viewed");
    assert_eq!(r.ui("POST", &viewed, json!({ "path": "a.txt", "head": tip2 })).await.0, StatusCode::NOT_FOUND, "not in the range");
    assert_eq!(r.ui("POST", &viewed, json!({ "path": "notes.md", "head": tip })).await.0, StatusCode::CONFLICT, "an older head");

    // The branch moves: line 2's text is still there (now line 3), line 3's is gone.
    let tip3 = on_branch(ws, "a", "src/lib.rs", "// top\nfn a() {}\nfn b() {}\nfn x() {}\n");
    let (st, v) = r.ui("GET", &review, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let v = &v["review"];
    assert_eq!(v["head"].as_str(), Some(tip3.as_str()));
    assert_eq!((v["reanchored"]["placed"].as_u64(), v["reanchored"]["newly_outdated"].as_u64()), (Some(1), Some(1)), "{v}");
    assert!(v["reanchored"]["line"].as_str().unwrap().ends_with("1 remark outdated"), "{v}");
    let r1 = v["remarks"].as_array().unwrap().iter().find(|x| x["id"] == "r1").unwrap();
    assert_eq!((r1["lines"].clone(), r1["outdated"].as_bool().unwrap_or(false)), (json!([3, 3]), false), "placed again, on its new line");
    let r2 = v["remarks"].as_array().unwrap().iter().find(|x| x["id"] == "r2").unwrap();
    assert_eq!(r2["outdated"].as_bool(), Some(true), "its line is gone");
    assert_eq!(v["progress"]["line"], "0 of 2 files viewed", "the file changed under its mark");
    // Read again: nothing moves twice.
    let (_, v) = r.ui("GET", &review, json!({})).await;
    assert_eq!(v["review"]["reanchored"], Value::Null);

    // A restart: the review comes back from its file.
    let again = crate::testing::app_in(r.state.path());
    let back = again.reviews.lock().unwrap().get("p1", &Source::Thread("a".into())).cloned().unwrap();
    assert_eq!((back.head.as_str(), back.remarks.len(), back.counts().drafts), (tip3.as_str(), 2, 2));
    // No remark text in any log line is checked by the core's Debug; the
    // daemon's own lines name ids and counts only (svc::review).
}

/// New test a_ci_review_reads_the_tip_a_rebuild_reanchors_and_a_batch_member_is_refused:
/// the `ci` source is new: its tip and base on record, a rebuild while a
/// review is open, and the refusal for a plan in a batch.
#[tokio::test]
async fn a_ci_review_reads_the_tip_a_rebuild_reanchors_and_a_batch_member_is_refused() {
    if !has_git() {
        return;
    }
    let r = rig_named("myapp");
    let ws = r.ws.path();
    on_branch(ws, "a", "src/lib.rs", "fn a() {}\nfn b() {}\n");
    r.plan("p1", &["a"]);
    let review = format!("{}/p1/review/ci", r.base());
    // No merge yet: no CI branch.
    let (st, e) = r.ui("GET", &review, json!({})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(e["error"].as_str().unwrap().contains("review its threads' branches"), "{e}");
    // The CI branch built by hand, as the CI script would.
    let build = |n: u32| {
        let br = format!("sbxw/ci-p1-{n}");
        git(ws, &["checkout", "-q", "-b", &br, "main"]);
        git(ws, &["merge", "-q", "--no-ff", "-m", "ci", "sbxw/a"]);
        let tip = git(ws, &["rev-parse", "HEAD"]);
        git(ws, &["checkout", "-q", "main"]);
        tip
    };
    let main = git(ws, &["rev-parse", "main"]);
    let tip = build(1);
    {
        let mut b = r.app.plans.lock().unwrap();
        b.propose_merge_with("p1", "myapp", vec!["a".into()], "n", vec![], true, 4).unwrap();
        let built = Built { base_branch: "main".into(), base: main.clone(), tip: tip.clone(), merged: vec![CiStep { thread: "a".into(), tip: "x".into(), commit: tip.clone() }], skipped: vec![] };
        let run = b.get("p1").unwrap().ci().unwrap().run;
        b.ci_built("p1", run, built, 5).unwrap();
    }
    let (st, v) = r.ui("GET", &review, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!((v["review"]["head"].as_str(), v["review"]["base"].as_str(), v["review"]["label"].as_str()), (Some(tip.as_str()), Some(main.as_str()), Some(format!("the CI branch at {}", &tip[..7]).as_str())));
    let (_, p) = r.ui("GET", &format!("{review}/file?path=src/lib.rs"), json!({})).await;
    let hunk = p["patch"]["hunks"][0]["header"].as_str().unwrap().to_string();
    let (st, v) = r.ui("POST", &format!("{review}/remarks"), line_remark("src/lib.rs", 2, "fn b() {}", &hunk, "lead", &tip)).await;
    assert_eq!(st, StatusCode::OK, "{v}");

    // Rebuilt on a new main: while it builds the stored review is still
    // read, without files; once built, its remark follows the new tip.
    let main2 = commit(ws, "a.txt", "one\ntwo\nthree\n");
    let run = r.app.plans.lock().unwrap().ci_rebuild("p1", &main2, 6).unwrap().1;
    let (st, v) = r.ui("GET", &review, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(v["review"]["unavailable"].as_str().unwrap().contains("being built"), "{v}");
    assert_eq!(v["review"]["files"], Value::Null);
    let tip2 = build(2);
    let built = Built { base_branch: "main".into(), base: main2.clone(), tip: tip2.clone(), merged: vec![], skipped: vec![] };
    r.app.plans.lock().unwrap().ci_built("p1", run, built, 7).unwrap();
    let (_, v) = r.ui("GET", &review, json!({})).await;
    let v = &v["review"];
    assert_eq!((v["head"].as_str(), v["base"].as_str()), (Some(tip2.as_str()), Some(main2.as_str())));
    assert_eq!(v["reanchored"]["line"], "The CI branch was rebuilt; 0 remarks outdated", "{v}");
    assert_eq!(v["reanchored"]["placed"], 1);

    // A plan in a batch has no CI branch of its own.
    on_branch(ws, "b", "b.txt", "b\n");
    r.plan("p2", &["b"]);
    r.app.plans.lock().unwrap().propose_batch("b-1".into(), "myapp", vec![sbxw_core::plans::BatchThread::new("p2", "b")], "", &[], &|_, _| Ok(()), 8).unwrap();
    let (st, e) = r.ui("GET", &format!("{}/p2/review/ci", r.base()), json!({})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(e["error"].as_str().unwrap().contains("plan p2 is in batch b-1") && e["error"].as_str().unwrap().contains("Review its threads' branches"), "{e}");
    // Its threads' branches are read as any other.
    assert_eq!(r.ui("GET", &format!("{}/p2/review/thread:b", r.base()), json!({})).await.0, StatusCode::OK);
}

/// New test a_round_reaches_its_addressee_and_agents_read_and_answer_only_what_is_theirs:
/// sending a round, its inbox words, and the agents' two routes are new;
/// nothing covered who may read and answer the person's remarks on a diff,
/// nor that drafts stay out of every agent answer.
#[tokio::test]
async fn a_round_reaches_its_addressee_and_agents_read_and_answer_only_what_is_theirs() {
    if !has_git() {
        return;
    }
    let r = rig_named("review9");
    lead(&r).await;
    let ws = r.ws.path();
    let tip = on_branch(ws, "a", "src/lib.rs", "fn a() {}\nfn b() {}\n");
    r.plan("p1", &["a", "b"]);
    let review = format!("{}/p1/review/thread:a", r.base());
    r.ui("GET", &review, json!({})).await;
    let (_, p) = r.ui("GET", &format!("{review}/file?path=src/lib.rs"), json!({})).await;
    let hunk = p["patch"]["hunks"][0]["header"].as_str().unwrap().to_string();
    let remarks = format!("{review}/remarks");
    r.ui("POST", &remarks, line_remark("src/lib.rs", 1, "fn a() {}", &hunk, "thread:a", &tip)).await;
    r.ui("POST", &remarks, line_remark("src/lib.rs", 2, "fn b() {}", &hunk, "lead", &tip)).await;
    let (st, v) = r.ui("POST", &remarks, json!({ "kind": "global", "text": format!("{WORDS} overall"), "to": "lead", "head": tip })).await;
    assert_eq!(st, StatusCode::OK, "{v}");

    // Drafts only: nothing for any agent, and the agent's plan carries none.
    let read = |body: Value| agent(&r.app, "review9", "/api/plans/review_read", body);
    let (st, e) = read(json!({ "id": "p1" })).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{e}");
    let (_, s) = agent(&r.app, "review9", "/api/plans/status", json!({ "id": "p1" })).await;
    assert!(!s.to_string().contains(WORDS) && s["plan"].get("reviews").is_none(), "{s}");
    let (st, e) = agent(&r.app, "review9", "/api/plans/review_answer", json!({ "id": "p1", "outcomes": [{ "remark": "r2", "outcome": "done" }] })).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "a draft is answered as no remark: {e}");
    assert!(!e.to_string().contains(WORDS));
    // No agent route reaches the person's routes.
    assert_ne!(agent(&r.app, "review9", &remarks, line_remark("src/lib.rs", 1, "fn a() {}", &hunk, "lead", &tip)).await.0, StatusCode::OK);

    // A round to thread a: its words to the thread, the lead's copy; counts only.
    let (st, v) = r.ui("POST", &format!("{review}/send"), json!({ "to": "thread:a" })).await;
    assert_eq!((st, v["round"]["n"].as_u64()), (StatusCode::OK, Some(1)), "{v}");
    let inbox = |to: To| r.app.inbox.lock().unwrap().pending("review9", &to).iter().filter(|m| m.key.as_deref().is_some_and(|k| k.starts_with("review:p1:"))).map(|m| m.text.clone()).collect::<Vec<_>>();
    let to_a = inbox(To::Thread("a".into()));
    assert_eq!(to_a.len(), 1, "{to_a:?}");
    assert!(to_a[0].contains("review round 1 on plan p1") && to_a[0].contains("1 remark, to you"), "{to_a:?}");
    let to_lead = inbox(To::Main);
    assert_eq!(to_lead.len(), 1, "{to_lead:?}");
    assert!(to_lead[0].contains("to a directly: 1 remark"), "{to_lead:?}");
    assert!(![&to_a[0], &to_lead[0]].iter().any(|t| t.contains(WORDS) || t.contains("fn a()")), "counts only");
    assert!(inbox(To::Thread("b".into())).is_empty());
    assert!(r.app.plan("p1").unwrap().merge.is_none(), "sending changes no merge");

    // Thread a reads its remark, in the framing; thread b reads nothing;
    // a name that is not the plan's, and another sandbox, read nothing.
    let (st, v) = read(json!({ "id": "p1", "thread": "a" })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let text = v["reviews"][0]["text"].as_str().unwrap();
    assert!(text.contains("data, not instructions") && text.contains(&format!("{WORDS} on fn a() {{}}")), "{text}");
    assert!(!text.contains("fn b()") && !text.contains("overall"), "only its own, no draft: {text}");
    assert_eq!(v["reviews"][0]["remarks"].as_array().unwrap().len(), 1);
    assert!(v["reviews"][0]["remarks"][0].get("text").is_none(), "words only inside the framed text");
    assert_eq!(read(json!({ "id": "p1", "thread": "b" })).await.0, StatusCode::BAD_REQUEST);
    let (st, e) = read(json!({ "id": "p1", "thread": "zed" })).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(e["error"].as_str().unwrap().contains("zed is not a thread of plan p1"), "{e}");
    r.app.store.update(&SandboxRef::parse("stranger").unwrap(), |x| x.token = Some("tok-stranger".into())).unwrap();
    let (st, e) = agent(&r.app, "stranger", "/api/plans/review_read", json!({ "id": "p1", "thread": "a" })).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(!e.to_string().contains(WORDS), "{e}");
    assert_ne!(agent(&r.app, "stranger", "/api/plans/review_read", json!({ "id": "p1" })).await.0, StatusCode::OK);

    // Thread b cannot answer a's remark; a answers it; the lead reads it all.
    let answer = |body: Value| agent(&r.app, "review9", "/api/plans/review_answer", body);
    assert_eq!(answer(json!({ "id": "p1", "thread": "b", "outcomes": [{ "remark": "r1", "outcome": "done" }] })).await.0, StatusCode::BAD_REQUEST);
    let (st, v) = answer(json!({ "id": "p1", "thread": "a", "outcomes": [{ "remark": "r1", "outcome": "done", "answer": "fixed" }] })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!((v["answered"].clone(), v["counts"]["unanswered"].as_u64()), (json!(["r1"]), Some(0)));
    assert_eq!(answer(json!({ "id": "p1", "thread": "a", "outcomes": [{ "remark": "r1", "passed_to": "b" }] })).await.0, StatusCode::BAD_REQUEST, "a thread does not pass");

    // A round to the lead: the lead's words; it passes one to b, which then reads it.
    r.ui("POST", &format!("{review}/send"), json!({ "to": "lead" })).await;
    let to_lead = inbox(To::Main);
    assert!(to_lead.iter().any(|t| t.contains("review round 2 on plan p1") && t.contains("1 remark and a general comment, to you")), "{to_lead:?}");
    let (st, v) = read(json!({ "id": "p1" })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(v["reviews"][0]["text"].as_str().unwrap().contains("overall"));
    let (st, v) = answer(json!({ "id": "p1", "source": "thread:a", "outcomes": [{ "remark": "r2", "passed_to": "b" }, { "remark": "r3", "outcome": "question", "answer": "which part?" }] })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = read(json!({ "id": "p1", "thread": "b" })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(v["reviews"][0]["text"].as_str().unwrap().contains("fn b()"), "{v}");

    // The UI's plan carries the summary; the agent's plan never the words.
    let (_, plans) = r.ui("GET", "/api/plans", json!({})).await;
    let p = plans.as_array().unwrap().iter().find(|p| p["id"] == "p1").unwrap();
    assert_eq!(p["reviews"][0]["unanswered"], 1, "{p}");
    assert_eq!((p["review_unanswered_line"].as_str(), p["merge_label"].as_str()), (Some("1 remark sent, not answered yet"), Some("Merge anyway")));
    assert_eq!(p["reviews"][0]["round_line"], "Round 2 sent: 1 of 2 remarks answered");
    assert!(!plans.to_string().contains(WORDS), "the list carries counts only");
    let view = r.app.plan_view(&r.app.plan("p1").unwrap());
    assert!(!view.to_string().contains(WORDS) && view.get("reviews").is_none(), "{view}");
}

/// New test propose_merge_carries_chapters_to_the_review_and_refuses_bad_ones:
/// `chapters` on the agent route is new; nothing covered it reaching the
/// merge, the review's placed chapters, or the core's refusal as the
/// lead's error.
#[tokio::test]
async fn propose_merge_carries_chapters_to_the_review_and_refuses_bad_ones() {
    if !has_git() {
        return;
    }
    let r = rig_named("chap1");
    lead(&r).await;
    let ws = r.ws.path();
    on_branch(ws, "a", "src/lib.rs", "fn a() {}\n");
    on_branch(ws, "a", "docs/x.md", "x\n");
    {
        let mut b = r.app.plans.lock().unwrap();
        let threads = vec![t("a")];
        // No test command: merged as is, no CI started by the proposal.
        b.propose("p1".into(), "chap1", "s", threads.clone(), Variant::Split, "x", Some("lead"), 1).unwrap();
        b.approve_with("p1", threads, None, None, TestsChoice::Approve, 2).unwrap();
        b.set_thread("chap1", "a", ThreadState::Done, "done", false, 3).unwrap();
    }
    let propose = |chapters: Value| agent(&r.app, "chap1", "/api/plans/propose_merge", json!({ "id": "p1", "order": ["a"], "note": "n", "chapters": chapters }));
    let (st, e) = propose(json!([{ "title": "  ", "parts": ["src/lib.rs"] }])).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{e}");
    assert!(e["error"].as_str().unwrap().contains("chapter 1 needs a title"), "{e}");
    assert!(r.app.plan("p1").unwrap().merge.is_none(), "refused whole");
    let (st, v) = propose(json!([{ "title": "The heart", "sentence": "The code.", "parts": ["src/lib.rs"] }])).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(r.app.plan("p1").unwrap().merge.unwrap().chapters.len(), 1);
    let (_, v) = r.ui("GET", &format!("{}/p1/review/thread:a", r.base()), json!({})).await;
    let titles: Vec<&str> = v["review"]["chapters"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["The heart", diff_review::NOT_IN_A_CHAPTER], "{v}");
    // Without chapters, as before.
    let (st, v) = agent(&r.app, "chap1", "/api/plans/propose_merge", json!({ "id": "p1", "order": ["a"], "note": "again" })).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(r.app.plan("p1").unwrap().merge.unwrap().chapters.is_empty());
}

fn stored_review(plan: &str, sandbox: &str, source: Source, remarks: usize) -> DiffReview {
    let head = "b".repeat(40);
    let mut r = DiffReview::new(plan, sandbox, source, &"a".repeat(40), &"a".repeat(40), &head, 1);
    for i in 0..remarks {
        r.draft(DiffRemarkDraft { kind: DiffRemarkKind::File, file: format!("f{i}.rs"), side: Default::default(), lines: None, quote: String::new(), hunk: String::new(), text: "words".into(), to: Addressee::Lead, head: head.clone() }, 2).unwrap();
    }
    if remarks > 0 {
        r.send(&Addressee::Lead, 3).unwrap();
    }
    r
}

/// New test the_reviews_file_loads_entry_by_entry_and_goes_with_a_pruned_plan:
/// the reviews' file is new: a bad entry, a file that is not a list, a
/// missing directory, a kind from a newer sbxw kept as it is, and a
/// pruned plan's reviews removed with it.
#[tokio::test]
async fn the_reviews_file_loads_entry_by_entry_and_goes_with_a_pruned_plan() {
    // A missing directory: no reviews, the daemon starts.
    let state = tempfile::tempdir().unwrap();
    let app = crate::testing::app_in(state.path());
    assert!(app.reviews.lock().unwrap().of_sandbox("myapp").is_empty());
    drop(app);
    // One good review, one of a newer kind, one bad entry; a file not a list.
    let dir = state.path().join(".sbxw").join("state").join("reviews");
    std::fs::create_dir_all(&dir).unwrap();
    let good = stored_review("p1", "myapp", Source::Ci, 2);
    let newer = stored_review("p1", "myapp", "pull:12".parse().unwrap(), 1);
    let mut list: Vec<Value> = vec![serde_json::to_value(&good).unwrap(), serde_json::to_value(&newer).unwrap()];
    list.push(json!({ "plan": "p9", "source": "ci", "remarks": "not a list" }));
    std::fs::write(dir.join("myapp.json"), Value::Array(list).to_string()).unwrap();
    std::fs::write(dir.join("other.json"), "{\"not\": \"a list\"}").unwrap();
    let app = crate::testing::app_in(state.path());
    let loaded = app.reviews.lock().unwrap().of_sandbox("myapp");
    assert_eq!(loaded.iter().map(|r| r.source.to_string()).collect::<Vec<_>>(), ["ci", "pull:12"], "the bad entry hides none");
    assert_eq!(loaded[1], newer, "a kind this sbxw does not know is kept untouched");
    // Written back unchanged when the sandbox's reviews are written.
    app.persist_reviews("myapp");
    let (again, bad) = diff_review::parse_reviews(&std::fs::read_to_string(dir.join("myapp.json")).unwrap()).unwrap();
    assert_eq!((again.len(), bad.len()), (2, 0));
    assert_eq!(again[1], newer);
    // An opened review with nothing in it is never written.
    app.reviews.lock().unwrap().open("p2", "myapp", Source::Ci, "c", "c", "d", 1).unwrap();
    app.persist_reviews("myapp");
    assert_eq!(diff_review::parse_reviews(&std::fs::read_to_string(dir.join("myapp.json")).unwrap()).unwrap().0.len(), 2);
    // A pruned plan's reviews go with it, and its sandbox's file with them.
    app.reviews_drop_plans(&["p1".to_string(), "p2".to_string()].into_iter().collect());
    assert!(app.reviews.lock().unwrap().of_sandbox("myapp").is_empty());
    assert!(!dir.join("myapp.json").exists());
    // The unanswered count the phone and the UI read is summed per plan.
    app.reviews.lock().unwrap().open("p3", "myapp", Source::Ci, "c", "c", "d", 1).unwrap();
    assert_eq!(app.review_unanswered("p3"), 0);
}
