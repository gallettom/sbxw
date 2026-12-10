//! Ticket sync with a fake sbx and a fake script answering as the contract
//! says: import, update, removal, `closed upstream`; agents never see
//! Backlog, the phone shows it read-only; write-backs for every column, merged outside sbxw included; the
//! queue across a failure and a restart; auto-close; status and one Board
//! warning; a disconnect discards the queue; the sync sandbox's life; nothing of a ticket's text logged.

use super::*;
use crate::testing::{app_in_with, ls, sbx_answer};
use sbxw_core::plans::{Ext, MergeResult, PlanThread, ThreadState, Variant};
use sbxw_sbx::runner::Output;
use std::sync::Mutex as M;

const SANDBOX: &str = "web";
const NAME: &str = crate::svc::tracker_sandbox::NAME;

/// What the fake tracker and the fake sbx hold.
#[derive(Default)]
struct World {
    issues: M<Vec<Value>>,
    /// The script's requests, in order.
    requests: M<Vec<Value>>,
    /// An op that fails, and with which kind.
    fail: M<Option<(String, String)>>,
    /// The `reason` a failing fetch gives with it.
    reason: M<Option<String>>,
    /// Links whose fetch fails, with the kind and the reason.
    refuse: M<Vec<(String, String, String)>>,
    created: M<bool>,
    running: M<bool>,
    no_server: M<bool>,
    /// Every sbx call (argv).
    calls: M<Vec<Vec<String>>>,
    /// The issue's comments, as the `comments` op lists them; `post` adds.
    comments: M<Vec<Value>>,
    /// The server offers no tool to update a comment (the official one).
    no_update: M<bool>,
    /// `fail` holds for this issue only.
    fail_key: M<Option<String>>,
    /// The `detail` a failing op gives with it (which call failed).
    fail_detail: M<Option<Value>>,
}

impl World {
    fn issue(&self, n: u64, title: &str, labels: &[&str]) {
        let mut g = self.issues.lock().unwrap();
        g.retain(|i| i["number"] != n);
        g.push(json!({ "key": format!("acme/web#{n}"), "number": n, "title": title, "body": format!("Body of {title}"), "labels": labels, "state": "open",
            "url": format!("https://github.com/acme/web/issues/{n}"), "updated_at": "2026-11-26T10:00:00Z", "attachments": [] }));
    }
    fn ops(&self, op: &str) -> Vec<Value> {
        self.requests.lock().unwrap().iter().filter(|r| r["op"] == op).cloned().collect()
    }
    fn called(&self, first: &str) -> usize {
        self.calls.lock().unwrap().iter().filter(|c| c.first().map(String::as_str) == Some(first)).count()
    }
}

fn answer(w: Arc<World>) -> impl Fn(&[String]) -> Output + Send + Sync + 'static {
    move |a: &[String]| {
        w.calls.lock().unwrap().push(a.to_vec());
        let first = a.first().map(String::as_str);
        match first {
            Some("mcp") if a.get(1).map(String::as_str) == Some("ls") => {
                if *w.no_server.lock().unwrap() {
                    Output::ok("[]")
                } else {
                    Output::ok(r#"[{"name":"github","type":"remote"}]"#)
                }
            }
            Some("ls") => {
                if *w.created.lock().unwrap() {
                    ls(&[(NAME, if *w.running.lock().unwrap() { "running" } else { "stopped" })])
                } else {
                    ls(&[])
                }
            }
            Some("create") => {
                *w.created.lock().unwrap() = true;
                Output::ok("")
            }
            Some("run") => {
                *w.running.lock().unwrap() = true;
                Output::ok("")
            }
            Some("stop") => {
                *w.running.lock().unwrap() = false;
                Output::ok("")
            }
            Some("exec") if a.iter().any(|x| x == "node") => {
                let req: Value = serde_json::from_str(a.last().unwrap().strip_prefix('=').expect("the =value form")).unwrap();
                w.requests.lock().unwrap().push(req.clone());
                let op = req["op"].as_str().unwrap_or("").to_string();
                if let Some((f, kind)) = w.fail.lock().unwrap().clone() {
                    let only = w.fail_key.lock().unwrap().clone();
                    if f == op && only.is_none_or(|k| req["key"] == k.as_str()) {
                        let reason = w.reason.lock().unwrap().clone();
                        let detail = w.fail_detail.lock().unwrap().clone();
                        return Output::ok(&format!("SBXW-TRACKER {}\n", json!({ "ok": false, "error": { "kind": kind, "message": "nope", "reason": reason, "detail": detail } })));
                    }
                }
                if op == "comment" && req["comment_id"].is_string() && *w.no_update.lock().unwrap() {
                    return Output::ok(&format!("SBXW-TRACKER {}\n", json!({ "ok": false, "error": { "kind": "no_write_tool", "message": "no update tool" } })));
                }
                let body = match op.as_str() {
                    "probe" => json!({ "ok": true, "tools": ["issue_read"], "identity": "someone", "via": "direct", "ops": { "list": "list_issues" } }),
                    "list" => json!({ "ok": true, "issues": w.issues.lock().unwrap().clone(), "next_page": null }),
                    "comment" => json!({ "ok": true, "comment_id": req["comment_id"].as_str().unwrap_or("c-77") }),
                    "post" => {
                        let mut g = w.comments.lock().unwrap();
                        let id = format!("{}", 500 + g.len());
                        g.push(json!({ "id": id, "author": "the-person", "created_at": "2026-11-27T10:00:00Z", "body": req["body"] }));
                        json!({ "ok": true, "comment_id": id })
                    }
                    "comments" => json!({ "ok": true, "comments": w.comments.lock().unwrap().clone() }),
                    // One entry per link, in order: refused ones with their reason.
                    "fetch" => {
                        let refuse = w.refuse.lock().unwrap().clone();
                        let files: Vec<Value> = req["urls"].as_array().unwrap().iter().map(|u| match refuse.iter().find(|(r, _, _)| u == r.as_str()) {
                            Some((_, kind, reason)) => json!({ "error": { "kind": kind, "message": "nope", "reason": reason } }),
                            None => json!({ "path": "/tmp/sbxw-tracker/x1/shot.png", "name": "shot.png", "bytes": 72 }),
                        }).collect();
                        json!({ "ok": true, "files": files })
                    }
                    _ => json!({ "ok": true }),
                };
                Output::ok(&format!("some noise\nSBXW-TRACKER {body}\n"))
            }
            Some("exec") if a.iter().any(|x| x == "head") => Output { code: Some(0), stdout: PNG_1PX.to_vec(), stderr: vec![] },
            _ => sbx_answer(a),
        }
    }
}

/// A whole 1x1 PNG, as a fetched picture: the desktop decodes it.
const PNG_1PX: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn setup() -> (tempfile::TempDir, Arc<App>, Arc<World>) {
    let d = tempfile::tempdir().unwrap();
    let w = Arc::new(World::default());
    let (app, _) = app_in_with(d.path(), answer(w.clone()));
    (d, app, w)
}

fn sb() -> SandboxRef {
    SandboxRef::parse(SANDBOX).unwrap()
}

fn set(app: &App, auto_close: bool) {
    app.tracker_source_set(&sb(), SourceDraft { repo: Some("acme/web".into()), auto_close: Some(auto_close), ..Default::default() }).unwrap();
}

/// The source with "Agents may ask questions on the issue" on or off.
fn set_ask(app: &App, auto_close: bool, ask: bool) {
    app.tracker_source_set(&sb(), SourceDraft { repo: Some("acme/web".into()), auto_close: Some(auto_close), ask_on_issue: Some(ask), ..Default::default() }).unwrap();
}

/// The lead opens a round about ticket `n`; returns the request.
fn lead_asks(app: &Arc<App>, n: u32) -> sbxw_core::relay::RelayRequest {
    let q = [("Browsers".to_string(), "Which browsers?".to_string())];
    app.relay_open_about(&sb(), None, sbxw_core::relay::RelayKind::Ask, "❓ **Q1 - Browsers** : Which browsers?\n\n➡️ Chrome and Safari", Some(&format!("k-{n}-{}", now_ms())), Some(&tickets::num(n)), &q).unwrap()
}

fn col(app: &App, n: u32) -> Option<Column> {
    app.tickets_board(Some(&sb()), true).columns.iter().find(|c| c.cards.iter().any(|x| x.n == Some(n))).map(|c| c.id)
}

fn by_key(app: &App, key: &str) -> Option<tickets::Ticket> {
    app.tickets_with(SANDBOX, |b| b.by_key(key).cloned())
}

async fn refresh(app: &Arc<App>) {
    app.tracker_refresh(&sb()).unwrap();
    app.tracker_tick().await;
}

fn th(name: &str, ticket: Option<u32>) -> PlanThread {
    PlanThread { name: name.into(), goal: format!("Build {name}."), scope: String::new(), repo: None, model: None, effort: None, state: ThreadState::Starting, summary: String::new(), updated_ms: 0, set_by: None, ticket }
}

#[tokio::test]
async fn issues_are_imported_with_their_attachments_updated_removed_and_closed_upstream_marked_and_never_edited_in_sbxw() {
    let (_d, app, w) = setup();
    w.issue(1, "Fix login", &["sbxw", "bug"]);
    w.issue(2, "Add export", &["sbxw"]);
    w.issue(3, "Not for sbxw", &["other"]);
    set(&app, false);
    app.tracker_tick().await;
    let a = by_key(&app, "acme/web#1").expect("imported");
    let b = by_key(&app, "acme/web#2").expect("imported");
    assert!(by_key(&app, "acme/web#3").is_none(), "an issue without the filter label is not imported");
    assert_eq!((a.title.as_str(), col(&app, a.n)), ("Fix login", Some(Column::Backlog)));
    assert_eq!(a.origin.as_ref().unwrap().labels, ["sbxw", "bug"]);
    let list = &w.ops("list")[0];
    assert_eq!((list["repo"].as_str(), list["label"].as_str()), (Some("acme/web"), Some("sbxw")));
    let v = app.tracker_source_view(&sb()).await;
    assert_eq!((v["configured"].as_bool(), v["status"]["state"].as_str(), v["status"]["via"].as_str()), (Some(true), Some("ok"), Some("direct")));
    assert!(v["status"]["last_ok_ms"].is_u64());

    // Updated from the tracker while in Backlog.
    w.issue(1, "Fix the login page", &["sbxw", "bug", "ui"]);
    refresh(&app).await;
    assert_eq!(by_key(&app, "acme/web#1").unwrap().title, "Fix the login page");
    assert!(w.ops("comment").is_empty(), "nothing is written back for Backlog");

    // Backlog does not count as Planned. The phone shows it, read-only:
    // each card with its issue, and no write permission.
    assert_eq!(app.tickets_planned_count(SANDBOX), 0);
    let phone = crate::http::remote_kanban::board_view(&app, &sb());
    let backlog = &phone["columns"][0];
    assert_eq!((backlog["id"].as_str(), backlog["count"].as_u64()), (Some("backlog"), Some(2)), "{phone}");
    let o = &backlog["cards"][0]["origin"];
    assert_eq!(o["tracker"], "github");
    assert!(o["key"].as_str().unwrap().starts_with("acme/web#"), "{o}");
    assert!(o["url"].as_str().unwrap().starts_with("https://github.com/acme/web/issues/"), "{o}");
    assert!(["can", "can_plan", "can_unplan"].iter().all(|k| backlog["cards"][0].get(k).is_none()), "read-only on the phone");
    assert!(phone["summary"].as_str().unwrap().contains("2 backlog"), "{phone}");

    // B is planned; then both issues leave: A (Backlog) goes, B is marked.
    app.ticket_plan(&sb(), b.n).unwrap();
    assert_eq!(app.tickets_planned_count(SANDBOX), 1);
    w.issues.lock().unwrap().clear();
    refresh(&app).await;
    assert!(by_key(&app, "acme/web#1").is_none(), "a Backlog ticket whose issue went is removed");
    let b2 = by_key(&app, "acme/web#2").unwrap();
    assert!(b2.closed_upstream());
    assert_eq!(col(&app, b.n), Some(Column::Planned), "work is never stopped");
    let card = app.tickets_board(Some(&sb()), true).columns[1].cards.iter().find(|c| c.n == Some(b.n)).cloned().unwrap();
    assert!(card.marks.iter().any(|m| m.id == "closed-upstream"));
    // Back with its label: the mark goes, and it is not imported twice.
    w.issue(2, "Add export", &["sbxw"]);
    refresh(&app).await;
    assert!(!by_key(&app, "acme/web#2").unwrap().closed_upstream());
    assert_eq!(app.tickets_with(SANDBOX, |b| b.tickets.len()), 1);
    // Closed upstream, label still on: the same mark.
    w.issues.lock().unwrap()[0]["state"] = json!("closed");
    refresh(&app).await;
    assert!(by_key(&app, "acme/web#2").unwrap().closed_upstream(), "a closed issue marks it as an unlabelled one does");
    assert_eq!(col(&app, b.n), Some(Column::Planned));

    // An attachment is imported, and the fetched file removed from the sync
    // sandbox (was an_attachment_is_imported_and_one_that_fails_never_fails_the_import).
    w.issue(5, "With a shot", &["sbxw"]);
    w.issues.lock().unwrap().last_mut().unwrap()["attachments"] = json!([{ "name": "shot.png", "url": "https://github.com/user-attachments/assets/1" }]);
    refresh(&app).await;
    let t = by_key(&app, "acme/web#5").unwrap();
    assert_eq!(t.files.len(), 1, "the attachment is a file of the ticket");
    assert_eq!(t.origin.as_ref().unwrap().fetched.len(), 1);
    assert!(w.calls.lock().unwrap().iter().any(|c| c.iter().any(|x| x == "rm")), "the fetched file is removed from the sync sandbox");
    // One that fails never fails the import.
    w.issue(6, "Private shot", &["sbxw"]);
    w.issues.lock().unwrap().last_mut().unwrap()["attachments"] = json!([{ "name": "p.png", "url": "https://github.com/user-attachments/assets/2" }]);
    *w.fail.lock().unwrap() = Some(("fetch".into(), "network".into()));
    refresh(&app).await;
    *w.fail.lock().unwrap() = None;
    let t = by_key(&app, "acme/web#6").expect("imported anyway");
    assert!(t.files.is_empty(), "no file of a failed download");
    assert_eq!(t.origin.as_ref().unwrap().not_fetched[0].url, "https://github.com/user-attachments/assets/2");
    assert_eq!(app.tracker_source_view(&sb()).await["status"]["state"], "ok", "a download never fails the source");
    assert_eq!(t.origin.as_ref().unwrap().not_fetched[0].why, tracker::FetchWhy::Failed);
    assert!(t.history.iter().any(|h| h.text.contains("could not be reached") && h.text.ends_with("Its link is kept")), "why, in plain words, on the ticket");
    let view = app.ticket_view(&sb(), t.n).unwrap();
    assert_eq!(view["origin"]["not_fetched"][0]["why"], "failed", "{view}");
    assert!(view["origin"]["not_fetched"][0]["line"].as_str().unwrap().contains("tries again"));

    // Later syncs (was pictures_after_the_import_are_fetched_later): a
    // picture added to an issue after its import is fetched; a failure that
    // may pass is tried again an hour later, not at each sync; a private one
    // never, until its link changes.
    let fetches = || w.ops("fetch").len();
    let n5 = by_key(&app, "acme/web#5").unwrap().n;
    w.issues.lock().unwrap().iter_mut().find(|i| i["number"] == 5).unwrap()["attachments"] =
        json!([{ "name": "shot.png", "url": "https://github.com/user-attachments/assets/1" }, { "name": "later.png", "url": "https://github.com/user-attachments/assets/3" }]);
    let k = fetches();
    refresh(&app).await;
    let t5 = by_key(&app, "acme/web#5").unwrap();
    assert_eq!((t5.files.len(), fetches() - k), (2, 1), "the new picture only is fetched");
    let k = fetches();
    refresh(&app).await;
    assert_eq!(fetches(), k, "a fetched one, and a failure of a minute ago, are not fetched again");
    let hour_ago = |key: &str| app.tickets_with(SANDBOX, |b| b.tickets.iter_mut().filter(|t| t.origin.as_ref().is_some_and(|o| o.key == key)).for_each(|t| t.origin.as_mut().unwrap().not_fetched.iter_mut().for_each(|x| x.at_ms = 0)));
    hour_ago("acme/web#6");
    refresh(&app).await;
    let t = by_key(&app, "acme/web#6").unwrap();
    assert_eq!((t.files.len(), t.origin.as_ref().unwrap().not_fetched.len()), (1, 0), "tried again an hour later, fetched, its refusal forgotten");
    // A private repository (was: a private one never tried again). The
    // request carries the issue's key, so the script may ask the API for
    // the signed links: one request for an issue's links, a picture fetched
    // the second way, its stored link without a query.
    w.issue(7, "Private repo", &["sbxw"]);
    w.issues.lock().unwrap().last_mut().unwrap()["attachments"] = json!([
        { "name": "p.png", "url": "https://private-user-images.githubusercontent.com/1/2.png?jwt=SIGNEDTOKEN" },
        { "name": "doc.pdf", "url": "https://github.com/user-attachments/files/9/doc.pdf" },
        { "name": "q.png", "url": "https://github.com/user-attachments/assets/71" },
    ]);
    *w.refuse.lock().unwrap() = vec![
        ("https://github.com/user-attachments/files/9/doc.pdf".into(), "unsupported".into(), "private_file".into()),
        ("https://github.com/user-attachments/assets/71".into(), "unsupported".into(), "no_access".into()),
    ];
    let k = fetches();
    refresh(&app).await;
    let reqs = w.ops("fetch");
    assert_eq!(reqs.len() - k, 1, "one request for the issue's three links");
    assert_eq!((reqs[k]["key"].as_str(), reqs[k]["urls"].as_array().unwrap().len()), (Some("acme/web#7"), 3));
    let t7 = by_key(&app, "acme/web#7").unwrap();
    let o7 = t7.origin.as_ref().unwrap();
    assert_eq!((t7.files.len(), o7.fetched.as_slice()), (1, &["https://private-user-images.githubusercontent.com/1/2.png".to_string()][..]), "fetched, its link kept without the query");
    assert_eq!(o7.not_fetched.iter().map(|x| x.why).collect::<Vec<_>>(), [tracker::FetchWhy::PrivateFile, tracker::FetchWhy::NoAccess]);
    assert!(t7.history.iter().any(|h| h.text.contains("not a picture: open it on the issue")), "the second way's failures in their own plain words");
    assert!(t7.history.iter().any(|h| h.text.contains("API did not show the issue")));
    assert!(!std::fs::read_to_string(app.tickets_dir(SANDBOX).unwrap().join("tickets.json")).unwrap().contains("SIGNEDTOKEN"), "no signed token stored");
    // The file that is not a picture waits for good; a refusing API is asked again an hour later.
    hour_ago("acme/web#7");
    w.refuse.lock().unwrap().clear();
    let k = fetches();
    refresh(&app).await;
    assert_eq!(w.ops("fetch")[k..].iter().map(|r| r["urls"].clone()).collect::<Vec<_>>(), [json!(["https://github.com/user-attachments/assets/71"])], "no_access tried again, private_file not");
    let o7 = by_key(&app, "acme/web#7").unwrap().origin.unwrap();
    assert_eq!(o7.not_fetched.iter().map(|x| x.why).collect::<Vec<_>>(), [tracker::FetchWhy::PrivateFile]);
    assert_eq!(by_key(&app, "acme/web#7").unwrap().history.iter().filter(|h| h.text.contains("not a picture")).count(), 1, "said once");
    // A `private` kept from before the second way is tried once more at the
    // next sync, without waiting the hour; a `private` answered now (never
    // with a key) is no link, not tried again.
    app.tickets_with(SANDBOX, |b| {
        let o = b.tickets.iter_mut().find(|t| t.origin.as_ref().is_some_and(|o| o.key == "acme/web#7")).unwrap().origin.as_mut().unwrap();
        o.not_fetched.push(tickets::NotFetched { name: "old.png".into(), url: "https://github.com/user-attachments/assets/72".into(), why: tracker::FetchWhy::Private, at_ms: now_ms() });
    });
    w.issues.lock().unwrap().last_mut().unwrap()["attachments"].as_array_mut().unwrap().push(json!({ "name": "old.png", "url": "https://github.com/user-attachments/assets/72" }));
    *w.refuse.lock().unwrap() = vec![("https://github.com/user-attachments/assets/72".into(), "unsupported".into(), "private".into())];
    let k = fetches();
    refresh(&app).await;
    assert_eq!(fetches() - k, 1, "the old private one tried at once");
    let o7 = by_key(&app, "acme/web#7").unwrap().origin.unwrap();
    assert_eq!(o7.not_fetched.iter().map(|x| x.why).collect::<Vec<_>>(), [tracker::FetchWhy::PrivateFile, tracker::FetchWhy::NoLink], "its outcome replaces it");
    hour_ago("acme/web#7");
    let k = fetches();
    refresh(&app).await;
    assert_eq!(fetches(), k, "tried once, not at every sync");
    w.refuse.lock().unwrap().clear();
    *w.fail.lock().unwrap() = Some(("fetch".into(), "unsupported".into()));
    // Something not in the list is no reason: `failed`, tried again.
    *w.reason.lock().unwrap() = Some("../evil".into());
    w.issues.lock().unwrap().last_mut().unwrap()["attachments"] = json!([{ "name": "q.png", "url": "https://github.com/user-attachments/assets/8" }]);
    refresh(&app).await;
    assert_eq!(by_key(&app, "acme/web#7").unwrap().origin.unwrap().not_fetched.iter().find(|x| x.url.ends_with("/assets/8")).unwrap().why, tracker::FetchWhy::Failed);
    *w.fail.lock().unwrap() = None;
    *w.reason.lock().unwrap() = None;
    // A ticket a thread works on is not changed under it.
    w.issues.lock().unwrap().iter_mut().find(|i| i["number"] == 5).unwrap()["attachments"].as_array_mut().unwrap().push(json!({ "name": "x.png", "url": "https://github.com/user-attachments/assets/4" }));
    app.tickets_with(SANDBOX, |b| b.tickets.iter_mut().find(|t| t.n == n5).unwrap().link = Some(tickets::Link { plan: "p-9".into(), thread: "t".into() }));
    let k = fetches();
    refresh(&app).await;
    assert_eq!(fetches(), k, "no download for a ticket in work");
    app.tickets_with(SANDBOX, |b| b.tickets.iter_mut().find(|t| t.n == n5).unwrap().link = None);
    // At most ten downloads a sync over the whole source, oldest ticket first.
    let many: Vec<Value> = (10..10 + tracker::MAX_ATTACHMENTS).map(|i| json!({ "name": format!("{i}.png"), "url": format!("https://github.com/user-attachments/assets/{i}") })).collect();
    w.issue(8, "Many shots", &["sbxw"]);
    w.issues.lock().unwrap().last_mut().unwrap()["attachments"] = json!(many);
    let k = fetches();
    refresh(&app).await;
    let order: Vec<String> = w.ops("fetch")[k..].iter().flat_map(|r| r["urls"].as_array().unwrap().iter().map(|u| u.as_str().unwrap().to_string()).collect::<Vec<_>>()).collect();
    assert_eq!(order.len(), tracker::MAX_FETCHES);
    assert_eq!(order[0], "https://github.com/user-attachments/assets/4", "the oldest ticket's first");
    assert_eq!(by_key(&app, "acme/web#8").unwrap().files.len(), tracker::MAX_ATTACHMENTS - 1, "the older ticket's waiting one took a turn");
    refresh(&app).await;
    assert_eq!(by_key(&app, "acme/web#8").unwrap().files.len(), tracker::MAX_ATTACHMENTS, "the rest at the next sync");

    // An imported ticket is not edited in sbxw, and a deleted one is not
    // imported again (was an_imported_ticket_is_not_edited_in_sbxw).
    let n = by_key(&app, "acme/web#6").unwrap().n;
    let d = tickets::Draft { title: Some("changed".into()), ..Default::default() };
    assert!(app.ticket_edit(&sb(), n, d, None).unwrap_err().contains("follows its issue"));
    assert!(app.ticket_attach(&sb(), n, "x.txt", b"words").is_err(), "no file added to an imported ticket");
    app.ticket_delete(&sb(), n).unwrap();
    refresh(&app).await;
    assert!(by_key(&app, "acme/web#6").is_none(), "a deleted ticket is not imported again");
}

#[tokio::test]
async fn agents_never_see_read_or_plan_a_backlog_ticket() {
    let (_d, app, w) = setup();
    w.issue(5, "Secret backlog idea", &["sbxw"]);
    set(&app, false);
    app.tracker_tick().await;
    let n = by_key(&app, "acme/web#5").unwrap().n;
    assert!(!app.tickets_agent_list(&sb()).contains("Secret backlog idea"));
    let e = app.tickets_agent_read(&sb(), &tickets::num(n)).await.unwrap_err();
    assert!(e.contains("has no ticket"), "reads as no ticket at all: {e}");
    let now = now_ms();
    let p = app.plans.lock().unwrap().propose("p-1".into(), SANDBOX, "s", vec![th("idea", Some(n))], Variant::Split, "why", None, now).unwrap();
    assert_eq!(app.ticket_link_notes(&p).len(), 1);
    app.tickets_follow(&p);
    let p = app.plans.lock().unwrap().approve("p-1", vec![th("idea", None)], None, None, now + 1).unwrap();
    app.tickets_follow(&p);
    assert!(by_key(&app, "acme/web#5").unwrap().link.is_none(), "a plan never takes a Backlog ticket");
    assert_eq!(col(&app, n), Some(Column::Backlog));
    // Once the person plans it, the agent sees it.
    app.ticket_plan(&sb(), n).unwrap();
    assert!(app.tickets_agent_list(&sb()).contains("Secret backlog idea"));
    assert!(app.tickets_agent_read(&sb(), &tickets::num(n)).await.unwrap().contains("From GitHub issue acme/web#5"));
    app.tracker_tick().await;
    // Moved back to Backlog by the person: hidden again. Backlog has no state
    // label, so nothing new is written: the issue keeps sbxw:planned (a known
    // limit), and planning it again writes nothing new either.
    let writes = || (w.ops("label").len(), w.ops("comment").len());
    let before = writes();
    assert_eq!(w.ops("label").last().unwrap()["add"], "sbxw:planned");
    app.ticket_unplan(&sb(), n).unwrap();
    assert_eq!(col(&app, n), Some(Column::Backlog));
    assert!(!app.tickets_agent_list(&sb()).contains("Secret backlog idea"));
    assert!(app.tickets_agent_read(&sb(), &tickets::num(n)).await.is_err());
    app.tracker_tick().await;
    assert_eq!(writes(), before, "nothing written for Backlog");
    app.ticket_plan(&sb(), n).unwrap();
    app.tracker_tick().await;
    assert_eq!(writes(), before, "planned again: the issue already says so");
    assert!(app.tickets_agent_list(&sb()).contains("Secret backlog idea"));

    // The lead asks about it. A thread may not: its round is an ordinary one, saying why.
    let thread = sbxw_core::ThreadName::parse("idea").unwrap();
    let r = app.relay_open_about(&sb(), Some(&thread), sbxw_core::relay::RelayKind::Ask, "Q?", None, Some("T-1"), &[]).unwrap();
    assert!(r.ticket.is_none() && r.ticket_note.as_deref().unwrap().contains("only the lead asks about a ticket"));
    let r = app.relay_open_about(&sb(), None, sbxw_core::relay::RelayKind::Ask, "Q?", None, Some("T-99"), &[]).unwrap();
    assert!(r.ticket_note.as_deref().unwrap().contains("no ticket T-99"));
    // The checkbox off: offered no, with why; publishing is refused.
    let r = lead_asks(&app, n);
    let ta = r.ticket.clone().unwrap();
    assert!(!ta.offered && ta.why_not.as_deref().unwrap().contains("Agents may ask questions on the issue"));
    assert_eq!(ta.draft, "1. Browsers\nWhich browsers?", "the questions only, no recommendation");
    assert!(app.relay_publish(&r.id, &ta.draft).is_err());
    // Ticked: the open round says so at once.
    set_ask(&app, false, true);
    assert!(app.relay_list().iter().find(|x| x.id == r.id).unwrap().ticket.as_ref().unwrap().offered);
    app.relay_publish(&r.id, "Which browsers?").unwrap();
    let settled = app.relay_list().into_iter().find(|x| x.id == r.id).unwrap();
    assert_eq!(settled.state, sbxw_core::relay::RelayState::Approved);
    assert!(settled.answer.as_deref().unwrap().contains("Ticket T-1 is back in Backlog"), "{:?}", settled.answer);
    assert!(settled.ticket.as_ref().unwrap().published);
    assert!(app.relay_publish(&r.id, "again").is_err(), "a settled round publishes nothing more");
    assert_eq!(col(&app, n), Some(Column::Backlog));
    assert!(!app.tickets_agent_list(&sb()).contains("Secret backlog idea"), "back in Backlog: hidden again");
    assert!(app.tickets_agent_read(&sb(), &tickets::num(n)).await.is_err());
    app.tracker_tick().await;
    let posts = w.ops("post");
    assert_eq!(posts.len(), 1, "posted once, as a new comment");
    assert_eq!(posts[0]["body"], "[sbxw agent] Question from the lead of web:\n\nWhich browsers?");
    assert!(posts[0].get("comment_id").is_none());
    assert_eq!(w.ops("label").last().unwrap()["add"], "sbxw:needs-clarification");
    assert_eq!(w.ops("comment").last().unwrap()["body"], "[sbxw] waiting for clarification on this issue");
    assert_eq!(w.ops("comment").last().unwrap()["comment_id"], "c-77", "sbxw's status comment edited, never the question");
    // A sync: only sbxw's own comments so far (and a person quoting sbxw): no answer.
    w.comments.lock().unwrap().push(json!({ "id": "600", "author": "carol", "body": "[sbxw] quoted by a person: ignored on purpose" }));
    refresh(&app).await;
    assert_eq!(by_key(&app, "acme/web#5").unwrap().clarify_mark(), Some(tickets::Mark::NeedsClarification));
    // Someone answers.
    w.comments.lock().unwrap().push(json!({ "id": "601", "author": "alice", "created_at": "2026-11-27T11:00:00Z", "body": "Chrome only" }));
    refresh(&app).await;
    assert_eq!(by_key(&app, "acme/web#5").unwrap().clarify_mark(), Some(tickets::Mark::WaitingForPlan));
    app.tracker_tick().await;
    assert_eq!(w.ops("label").last().unwrap()["add"], "sbxw:waiting-for-plan");
    assert!(!app.tickets_agent_list(&sb()).contains("Secret backlog idea"));
    // Planned again: the usual label, and the lead reads the question and the answer.
    app.ticket_plan(&sb(), n).unwrap();
    app.tracker_tick().await;
    assert_eq!(w.ops("label").last().unwrap()["add"], "sbxw:planned");
    let read = app.tickets_agent_read(&sb(), &tickets::num(n)).await.unwrap();
    assert!(read.contains("> Which browsers?") && read.contains("Comment by alice") && read.contains("> Chrome only"), "{read}");
    assert!(!read.contains("quoted by a person"));
    assert_eq!(w.ops("post").len(), 1, "still once");
    let polls = w.ops("comments").len();
    refresh(&app).await;
    assert_eq!(w.ops("comments").len(), polls, "no comment read once it is planned");
}

/// How the plan reaches main: sbxw's merge, a merge outside sbxw (git
/// shows it), or the person's Merge through the plan's CI branch.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Sbxw,
    Outside,
    Ci,
}

/// Drives one planned imported ticket through every column; returns the
/// write-backs sent, as (comment, label) pairs, and whether a close went.
async fn through_the_columns(auto_close: bool, way: Way) -> (Vec<(String, String)>, usize) {
    through_with(auto_close, way, false).await
}

/// [`through_the_columns`], with a server that cannot edit a comment or not.
async fn through_with(auto_close: bool, way: Way, no_update: bool) -> (Vec<(String, String)>, usize) {
    let (_d, app, w) = setup();
    *w.no_update.lock().unwrap() = no_update;
    w.issue(9, "Paginate", &["sbxw"]);
    set_ask(&app, auto_close, true);
    app.tracker_tick().await;
    let n = by_key(&app, "acme/web#9").unwrap().n;
    app.ticket_plan(&sb(), n).unwrap();
    app.tracker_tick().await;
    let now = now_ms();
    let p = app.plans.lock().unwrap().propose("p-1".into(), SANDBOX, "s", vec![th("pages", Some(n))], Variant::Split, "why", None, now).unwrap();
    app.tickets_follow(&p);
    let p = app.plans.lock().unwrap().approve("p-1", vec![th("pages", None)], None, None, now + 1).unwrap();
    app.tickets_follow(&p);
    app.tracker_tick().await;
    let p = app.plans.lock().unwrap().set_thread(SANDBOX, "pages", ThreadState::Done, "Pages of 50, with a cursor.", false, now_ms()).unwrap();
    app.tickets_follow(&p);
    app.tracker_tick().await;
    match way {
        Way::Outside => {
            // Git shows the branch in its base: no plan event says so.
            let ext: HashMap<String, Ext> = [("pages".to_string(), Ext::Outside)].into_iter().collect();
            app.plan_ext.lock().unwrap().insert("p-1".into(), (std::time::Instant::now(), ext));
            app.tracker_tick().await;
        }
        Way::Sbxw => {
            let p = app.plans.lock().unwrap().propose_merge("p-1", SANDBOX, vec!["pages".into()], "", vec![], now_ms()).unwrap();
            app.tickets_follow(&p);
            app.tracker_tick().await;
            let p = {
                let mut g = app.plans.lock().unwrap();
                g.start_merge("p-1", None, None, now_ms()).unwrap();
                g.merge_result("p-1", MergeResult { thread: "pages".into(), ok: true, commit: Some("0123456789abcdef0123".into()), error: None, note: None }, now_ms()).unwrap();
                g.finish_merge("p-1", now_ms()).unwrap()
            };
            app.tickets_follow(&p);
            app.tracker_tick().await;
        }
        Way::Ci => {
            // Through the CI branch, as `plan_merge_ci` does it: built,
            // tested, then the person's Merge fast-forwards main (a short
            // commit in the result), each step a plan event.
            use sbxw_core::plans::{Built, CiStep, CiTests};
            let p = app.plans.lock().unwrap().propose_merge_with("p-1", SANDBOX, vec!["pages".into()], "", vec![], true, now_ms()).unwrap();
            app.tickets_follow(&p);
            app.tracker_tick().await;
            let step = CiStep { thread: "pages".into(), tip: "1111111".into(), commit: "0123456789abcdef0123".into() };
            let built = Built { base_branch: "main".into(), base: "2222222".into(), tip: "3333333".into(), merged: vec![step], skipped: vec![] };
            let p = app.plans.lock().unwrap().ci_built("p-1", 1, built, now_ms()).unwrap();
            app.tickets_follow(&p);
            let tests = CiTests { job: "j".into(), outcome: sbxw_core::testq::Outcome::Passed, reused: false, commit: "3333333".into(), attempts: vec![] };
            let p = app.plans.lock().unwrap().ci_tested("p-1", 1, tests, now_ms()).unwrap();
            app.tickets_follow(&p);
            app.tracker_tick().await;
            let p = {
                let mut g = app.plans.lock().unwrap();
                g.start_merge("p-1", Some("main".into()), None, now_ms()).unwrap();
                g.merge_result("p-1", MergeResult { thread: "pages".into(), ok: true, commit: Some("0123456".into()), error: None, note: Some("fast-forwarded".into()) }, now_ms()).unwrap();
                g.finish_merge("p-1", now_ms()).unwrap()
            };
            app.tickets_follow(&p);
            app.tracker_tick().await;
        }
    }
    assert_eq!(col(&app, n), Some(Column::Merged));
    let comments: Vec<String> = w.ops("comment").iter().map(|r| r["body"].as_str().unwrap().to_string()).collect();
    let labels: Vec<String> = w.ops("label").iter().map(|r| r["add"].as_str().unwrap().to_string()).collect();
    for r in w.ops("label") {
        assert_eq!(r["remove_prefix"], "sbxw:");
    }
    // One comment, kept up to date: the first creates it, the rest update it.
    let ids: Vec<Value> = w.ops("comment").iter().map(|r| r["comment_id"].clone()).collect();
    assert_eq!(ids[0], Value::Null);
    assert!(ids[1..].iter().all(|i| i == "c-77"), "{ids:?}");
    assert_eq!(by_key(&app, "acme/web#9").unwrap().origin.unwrap().comment_id.as_deref(), Some("c-77"));
    assert!(app.tracker_with(SANDBOX, |x| x.queue.is_empty()));
    // A server that cannot edit a comment: the first comment made once,
    // a second posted once at Merged with the commit (the person's choice,
    // `NEW_COMMENT_AT_MERGE`), every label written; the panel says the
    // label carries the state in between.
    let kept = &app.ticket_view(&sb(), n).unwrap()["origin"]["write"];
    let merged_posts = || w.ops("post").into_iter().filter(|p| p["body"].as_str().unwrap().starts_with("[sbxw] ")).collect::<Vec<_>>();
    if no_update {
        assert_eq!(ids.iter().filter(|i| i.is_null()).count(), 1, "made once, never a second one");
        assert_eq!(merged_posts().iter().map(|p| p["body"].as_str().unwrap()).collect::<Vec<_>>(), ["[sbxw] merged in 0123456"]);
        assert_eq!(by_key(&app, "acme/web#9").unwrap().origin.unwrap().merged_comment_id.as_deref(), Some("500"));
        assert_eq!(kept["failed"], false);
        assert!(kept["line"].as_str().unwrap().contains("stays as first written"), "{kept}");
        assert!(app.tracker_source_view(&sb()).await["status"]["write"].is_null(), "not a failure");
    } else {
        assert!(kept.is_null(), "{kept}");
        assert!(merged_posts().is_empty(), "a comment the server edits: one, edited");
    }
    let sbxw_posts = merged_posts().len();
    let agent_posts = || w.ops("post").into_iter().filter(|p| p["body"].as_str().unwrap().starts_with("[sbxw agent]")).collect::<Vec<_>>();
    // Merged to main: the summary is offered once, whatever auto-close says,
    // with the thread's report; nothing is sent before the person's click.
    let v = app.ticket_view(&sb(), n).unwrap();
    assert_eq!((v["summary"]["offered"].as_bool(), v["summary"]["text"].as_str()), (Some(true), Some("Pages of 50, with a cursor.")), "{}", v["summary"]);
    assert!(agent_posts().is_empty());
    if way == Way::Outside {
        app.ticket_summary(&sb(), n, None).unwrap();
        assert_eq!(app.ticket_view(&sb(), n).unwrap()["summary"]["state"], "declined");
    } else {
        app.ticket_summary(&sb(), n, Some("Pages of 50.")).unwrap();
        app.tracker_tick().await;
        assert_eq!(agent_posts().len(), 1);
        assert_eq!(agent_posts()[0]["body"], "[sbxw agent] Summary of the work:\n\nPages of 50.");
    }
    assert!(app.ticket_summary(&sb(), n, Some("again")).is_err(), "once");
    refresh(&app).await;
    assert_eq!(agent_posts().len(), usize::from(way != Way::Outside), "never offered nor sent again");
    assert_eq!(merged_posts().len(), sbxw_posts, "the merged comment never posted again");
    (comments.into_iter().zip(labels).collect(), w.ops("close").len())
}

#[tokio::test]
async fn every_column_is_written_back_and_auto_close_closes_after_the_merge() {
    let (sent, closes) = through_the_columns(true, Way::Sbxw).await;
    assert_eq!(
        sent,
        [
            ("[sbxw] planned in sbxw", "sbxw:planned"),
            ("[sbxw] in progress on branch sbxw/pages", "sbxw:in-progress"),
            ("[sbxw] in test on branch sbxw/pages", "sbxw:in-test"),
            ("[sbxw] ready to merge on branch sbxw/pages", "sbxw:ready"),
            ("[sbxw] merged in 012345678", "sbxw:merged"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
    assert_eq!(closes, 1);
    let (_, closes) = through_the_columns(false, Way::Sbxw).await;
    assert_eq!(closes, 0, "no auto-close unless the source says so");
    // The person's Merge through the CI branch: the same columns, in test
    // while the CI branch is tested, merged in the commit main got.
    let (sent, closes) = through_the_columns(true, Way::Ci).await;
    let labels: Vec<&str> = sent.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(labels, ["sbxw:planned", "sbxw:in-progress", "sbxw:in-test", "sbxw:ready", "sbxw:merged"], "{sent:?}");
    assert_eq!(sent.last().unwrap().0, "[sbxw] merged in 0123456");
    assert_eq!(closes, 1);
    // The official server, which cannot edit a comment: the same labels.
    let (sent, _) = through_with(false, Way::Ci, true).await;
    assert_eq!(sent.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(), labels);
}

#[tokio::test]
async fn a_merge_outside_sbxw_is_written_back_too() {
    let (sent, closes) = through_the_columns(true, Way::Outside).await;
    assert_eq!(sent.last().unwrap(), &("[sbxw] merged outside sbxw on branch sbxw/pages".to_string(), "sbxw:merged".to_string()));
    assert_eq!(closes, 1);
}

#[tokio::test]
async fn the_queue_survives_a_failure_and_a_restart_and_is_never_dropped() {
    let d = tempfile::tempdir().unwrap();
    let w = Arc::new(World::default());
    let (app, _) = app_in_with(d.path(), answer(w.clone()));
    w.issue(1, "A", &["sbxw"]);
    set(&app, false);
    app.tracker_tick().await;
    let n = by_key(&app, "acme/web#1").unwrap().n;
    *w.fail.lock().unwrap() = Some(("label".into(), "network".into()));
    app.ticket_plan(&sb(), n).unwrap();
    app.tracker_tick().await;
    let q = app.tracker_with(SANDBOX, |x| x.queue.clone());
    assert_eq!(q.len(), 1);
    assert_eq!((q[0].attempts, q[0].error, q[0].done.clone()), (1, Some(ErrorKind::Network), vec!["comment".to_string()]));
    assert!(q[0].next_ms > now_ms(), "retried after a backoff");
    // The write's failure has its own status: reads work, the source
    // reads ok, and says which write fails; the ticket's panel says it too.
    let v = app.tracker_source_view(&sb()).await;
    assert_eq!((v["status"]["state"].as_str(), v["status"]["error"].as_str(), v["status"]["pending"].as_u64()), (Some("ok"), None, Some(1)));
    assert_eq!((v["status"]["write"]["num"].as_str(), v["status"]["write"]["step"].as_str(), v["status"]["write"]["kind"].as_str()), (Some("T-1"), Some("label"), Some("network")));
    let panel = app.ticket_view(&sb(), n).unwrap()["origin"]["write"].clone();
    assert_eq!((panel["failed"].as_bool(), panel["step"].as_str()), (Some(true), Some("label")));
    assert!(panel["line"].as_str().unwrap().starts_with("sbxw could not set an issue's labels: "), "{panel}");
    // A poll that reads well hides nothing (it used to set ok over it).
    let _ = app.tracker_update(SANDBOX, |x| x.last_poll_ms = 0);
    app.tracker_tick().await;
    assert_eq!(app.tracker_source_view(&sb()).await["status"]["write"]["kind"], "network");
    drop(app);

    // A restart: the queue is read back, and sent once the tracker answers.
    *w.fail.lock().unwrap() = None;
    let (again, _) = app_in_with(d.path(), answer(w.clone()));
    let _ = again.tracker_update(SANDBOX, |x| x.queue[0].next_ms = 0);
    again.tracker_tick().await;
    assert!(again.tracker_with(SANDBOX, |x| x.queue.is_empty()));
    assert_eq!(w.ops("comment").len(), 1, "the comment already sent is not sent twice");
    assert_eq!(w.ops("label").len(), 2);
    assert_eq!(again.tracker_source_view(&sb()).await["status"]["state"], "ok");
    assert!(again.tracker_source_view(&sb()).await["status"]["write"].is_null(), "a success clears it");
    let t = by_key(&again, "acme/web#1").unwrap().origin.unwrap();
    assert_eq!((t.written, t.write_error), (Some(Column::Planned), None));

    // A published question whose post fails is retried; one the tracker
    // took though its answer was lost is looked up, never posted twice.
    set_ask(&again, false, true);
    w.issue(2, "B", &["sbxw"]);
    refresh(&again).await;
    let m = by_key(&again, "acme/web#2").unwrap().n;
    again.ticket_plan(&sb(), m).unwrap();
    again.tracker_tick().await;
    *w.fail.lock().unwrap() = Some(("post".into(), "network".into()));
    let r = lead_asks(&again, m);
    again.relay_publish(&r.id, "Which browsers?").unwrap();
    again.tracker_tick().await;
    let q = again.tracker_with(SANDBOX, |x| x.queue.clone());
    assert_eq!((q[0].kind, q[0].attempts), (tracker::WriteKind::Question, 1));
    // The tracker had it after all.
    w.comments.lock().unwrap().push(json!({ "id": "777", "author": "the-person", "body": q[0].comment }));
    *w.fail.lock().unwrap() = None;
    let _ = again.tracker_update(SANDBOX, |x| x.queue.iter_mut().for_each(|w| w.next_ms = 0));
    again.tracker_tick().await;
    assert!(again.tracker_with(SANDBOX, |x| x.queue.is_empty()));
    assert_eq!(w.ops("post").len(), 1, "the failed try only: found, not posted again");
    let t = by_key(&again, "acme/web#2").unwrap();
    assert_eq!(t.open_round().unwrap().comment_id.as_deref(), Some("777"));
    let file = again.tracker_file(SANDBOX).unwrap();
    drop(again);

    // An older daemon's queue on disk: every column change of an issue, a
    // summary the person sent among them. A new daemon reads it, folds each
    // issue's column changes into the latest at its place, keeps the
    // summary where it was, and sends them.
    let state = |col: Column, label: &str, at: u64| WriteBack { n: m, key: "acme/web#2".into(), column: col, label: label.into(), comment: format!("[sbxw] {label}"), queued_ms: at, ..Default::default() };
    let old = vec![
        state(Column::Progress, "sbxw:in-progress", 1),
        WriteBack { n: m, key: "acme/web#2".into(), kind: tracker::WriteKind::Summary, comment: "[sbxw agent] Summary of the work:\n\nDone.".into(), queued_ms: 2, ..Default::default() },
        state(Column::Test, "sbxw:in-test", 3),
        state(Column::Planned, "sbxw:planned", 4),
    ];
    let mut on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    on_disk["queue"] = serde_json::to_value(&old).unwrap();
    std::fs::write(&file, serde_json::to_vec(&on_disk).unwrap()).unwrap();
    let (third, _) = app_in_with(d.path(), answer(w.clone()));
    let q = third.tracker_with(SANDBOX, |x| x.queue.iter().map(|w| (w.kind, w.queued_ms)).collect::<Vec<_>>());
    assert_eq!(q, [(tracker::WriteKind::Summary, 2), (tracker::WriteKind::State, 4)]);
    let (posts, labels) = (w.ops("post").len(), w.ops("label").len());
    third.tracker_tick().await;
    assert!(third.tracker_with(SANDBOX, |x| x.queue.is_empty()));
    assert_eq!((w.ops("post").len(), w.ops("label").len()), (posts + 1, labels + 1));
    assert_eq!(w.ops("label").last().unwrap()["add"], "sbxw:planned");
}

#[tokio::test]
async fn a_failure_sets_the_status_with_a_hint_and_warns_the_board_once() {
    let (_d, app, w) = setup();
    *w.no_server.lock().unwrap() = true;
    set(&app, false);
    app.tracker_tick().await;
    let v = app.tracker_source_view(&sb()).await;
    assert_eq!((v["status"]["state"].as_str(), v["status"]["error"].as_str()), (Some("failed"), Some("missing_server")));
    assert!(v["status"]["hint"].as_str().unwrap().contains("Add the GitHub MCP server in Setup, MCP"));
    assert_eq!(w.called("create"), 0, "nothing starts before the server is there");
    refresh(&app).await;
    let warnings = || app.board_view(SANDBOX).to_string().matches("Ticket sync with GitHub").count();
    assert_eq!(warnings(), 1, "one warning per kind");
    // Another kind: a second warning; a success clears them for next time.
    *w.no_server.lock().unwrap() = false;
    *w.fail.lock().unwrap() = Some(("list".into(), "auth".into()));
    refresh(&app).await;
    assert_eq!(warnings(), 2);
    assert!(app.tracker_source_view(&sb()).await["status"]["hint"].as_str().unwrap().contains("Sign in to GitHub again"));
    *w.fail.lock().unwrap() = Some(("list".into(), "rate_limit".into()));
    refresh(&app).await;
    let v = app.tracker_source_view(&sb()).await;
    assert_eq!(v["status"]["error"], "rate_limit");
    *w.fail.lock().unwrap() = None;
    refresh(&app).await;
    assert_eq!(app.tracker_source_view(&sb()).await["status"]["state"], "ok");
    assert!(app.tracker_with(SANDBOX, |x| x.status.warned.is_empty()));

    // A write refused (a token that reads and may not write): said in plain
    // words, one Board warning, not retried before a day nor by a poll; the
    // other issues wait as long (the account is the same).
    w.issue(1, "A", &["sbxw"]);
    w.issue(2, "B", &["sbxw"]);
    refresh(&app).await;
    let (a, b) = (by_key(&app, "acme/web#1").unwrap().n, by_key(&app, "acme/web#2").unwrap().n);
    *w.fail.lock().unwrap() = Some(("comment".into(), "refused".into()));
    app.ticket_plan(&sb(), a).unwrap();
    app.ticket_plan(&sb(), b).unwrap();
    app.tracker_tick().await;
    let v = app.tracker_source_view(&sb()).await;
    assert_eq!((v["status"]["state"].as_str(), v["status"]["write"]["kind"].as_str(), v["status"]["write"]["failing"].as_u64()), (Some("ok"), Some("refused"), Some(1)));
    assert!(v["status"]["write"]["line"].as_str().unwrap().contains("GitHub refused the write: the account or token the GitHub MCP server uses cannot write issues"), "{}", v["status"]["write"]);
    assert_eq!(v["status"]["write"]["short"], format!("commenting on the issue of {} failed: refused", tickets::num(a)), "the step and the reason on the source's line");
    let day = app.tracker_with(SANDBOX, |x| x.queue.iter().map(|w| w.next_ms).min().unwrap());
    assert!(day > now_ms() + tracker::WAIT_FOR_PERSON_MS - 60_000, "a day from the failed try, for both");
    let tries = w.ops("comment").len();
    let _ = app.tracker_update(SANDBOX, |x| x.last_poll_ms = 0);
    app.tracker_tick().await;
    app.tracker_tick().await;
    assert_eq!(w.ops("comment").len(), tries, "no retry before the day, a poll included");
    let write_warnings = || app.board_view(SANDBOX).to_string().matches("a write to the issue of").count();
    assert_eq!(write_warnings(), 1);
    // No tool to comment (a read-only toolset): its own words. Refresh is
    // the person's act: tried at once.
    *w.fail.lock().unwrap() = Some(("comment".into(), "no_write_tool".into()));
    refresh(&app).await;
    assert!(w.ops("comment").len() > tries, "Refresh tries again");
    let line = app.ticket_view(&sb(), a).unwrap()["origin"]["write"]["line"].as_str().unwrap().to_string();
    assert!(line.contains("The GitHub MCP server offers no tool to comment on an issue: its issues toolset may be read-only"), "{line}");
    assert_eq!(write_warnings(), 2, "one per kind");
    // One issue's own failure holds only that issue.
    *w.fail.lock().unwrap() = Some(("comment".into(), "not_found".into()));
    *w.fail_key.lock().unwrap() = Some("acme/web#1".into());
    refresh(&app).await;
    assert_eq!(by_key(&app, "acme/web#2").unwrap().origin.unwrap().written, Some(Column::Planned), "B is not held by A");
    assert_eq!(app.tracker_with(SANDBOX, |x| x.queue.iter().map(|w| w.n).collect::<Vec<_>>()), [a]);
    // Nothing written yet: no comment recorded on the panel.
    assert!(app.ticket_view(&sb(), a).unwrap()["origin"]["comment"].is_null());
    // The comment made, the label refused, the script saying which call:
    // the step, the sub-step, the tool and GitHub's sentence, on the source's
    // line, the panel, and what to do for that sentence.
    *w.fail_key.lock().unwrap() = None;
    *w.fail.lock().unwrap() = Some(("label".into(), "refused".into()));
    *w.fail_detail.lock().unwrap() = Some(json!({ "sub": "set-labels", "tool": "issue_write", "status": 403, "said": "Resource not accessible by personal access token" }));
    refresh(&app).await;
    let v = app.tracker_source_view(&sb()).await;
    assert_eq!(v["status"]["write"]["short"], format!("setting the labels on the issue of {} failed: refused, 403 Resource not accessible by personal access token", tickets::num(a)));
    assert_eq!(v["status"]["write"]["detail"], json!({ "sub": "set-labels", "tool": "issue_write", "status": 403, "said": "Resource not accessible by personal access token" }));
    let t = app.ticket_view(&sb(), a).unwrap();
    let line = t["origin"]["write"]["line"].as_str().unwrap().to_string();
    assert!(line.starts_with("sbxw could not set an issue's labels (setting the issue's labels (tool issue_write) answered HTTP 403"), "{line}");
    assert!(line.contains("Issues: Read and write"), "{line}");
    // The comment step did write: its id and time recorded, shown.
    assert_eq!(t["origin"]["comment"]["id"], "c-77");
    assert!(t["origin"]["comment"]["at_ms"].as_u64().is_some_and(|m| m > 0), "{}", t["origin"]["comment"]);
    *w.fail_detail.lock().unwrap() = None;
    // Writing works again: the status and the panel are clear, and the
    // next failure warns again.
    *w.fail.lock().unwrap() = None;
    refresh(&app).await;
    assert!(app.tracker_source_view(&sb()).await["status"]["write"].is_null());
    assert!(app.ticket_view(&sb(), a).unwrap()["origin"]["write"].is_null());
    assert!(app.tracker_with(SANDBOX, |x| x.status.write_warned.is_empty()));
}

#[tokio::test]
async fn the_sync_sandbox_is_hidden_small_and_follows_the_sources() {
    let (_d, app, w) = setup();
    app.tracker_tick().await;
    assert_eq!(w.called("create"), 0, "nothing on by default");
    set(&app, false);
    app.tracker_tick().await;
    let create = w.calls.lock().unwrap().iter().find(|c| c[0] == "create").cloned().unwrap();
    assert!(create.windows(2).any(|p| p == ["--name", NAME]));
    assert!(create.windows(2).any(|p| p == ["--cpus", "1"]) && create.windows(2).any(|p| p == ["--memory", "1g"]));
    let kits: Vec<&String> = create.windows(2).filter(|p| p[0] == "--kit").map(|p| &p[1]).collect();
    assert_eq!(kits.len(), 1);
    assert!(kits[0].ends_with("/kits/base"), "{kits:?}");
    assert!(!create.iter().any(|x| x == "-p" || x == "--mount" || x.ends_with(":ro")), "nothing of a project: {create:?}");
    let loads = || w.calls.lock().unwrap().iter().filter(|c| c.starts_with(&["mcp".to_string(), "load".to_string()])).count();
    assert_eq!(loads(), 1);
    assert!(!app.sandboxes().await.iter().any(|s| s.name == NAME), "hidden from the list");
    assert!(app.open_session(&sbxw_core::session::SessionKey::agent(crate::svc::tracker_sandbox::sandbox())).await.is_err(), "no agent ever");
    // Off: stopped. On again: started, and the server loaded again.
    app.tracker_source_remove(&sb()).unwrap();
    app.tracker_tick().await;
    assert!(!*w.running.lock().unwrap());
    set(&app, false);
    app.tracker_tick().await;
    assert!(*w.running.lock().unwrap());
    assert_eq!(loads(), 2, "loaded again after every start");
    assert_eq!(w.called("create"), 1);
}

#[tokio::test]
async fn removing_the_source_drops_backlog_and_keeps_the_rest() {
    let (_d, app, w) = setup();
    w.issue(1, "A", &["sbxw"]);
    w.issue(2, "B", &["sbxw"]);
    set(&app, false);
    app.tracker_tick().await;
    let b = by_key(&app, "acme/web#2").unwrap().n;
    // Its write-back fails, so it waits in the queue.
    *w.fail.lock().unwrap() = Some(("comment".into(), "network".into()));
    app.ticket_plan(&sb(), b).unwrap();
    app.tracker_tick().await;
    assert_eq!(app.tracker_with(SANDBOX, |x| x.queue.len()), 1);
    app.tracker_source_remove(&sb()).unwrap();
    assert!(by_key(&app, "acme/web#1").is_none());
    assert!(by_key(&app, "acme/web#2").unwrap().origin.is_some());
    assert!(app.tracker_with(SANDBOX, |x| x.queue.is_empty()), "a disconnect discards the queued write-backs");
    let v = app.tracker_source_view(&sb()).await;
    assert_eq!((v["configured"].as_bool(), v["status"]["state"].as_str(), v["status"]["pending"].as_u64()), (Some(false), Some("off"), Some(0)));
    assert!(app.tracker_refresh(&sb()).is_err());
    // On again: the discarded write-back is not replayed, but the column B
    // has now, never written, is: once.
    *w.fail.lock().unwrap() = None;
    let before = w.ops("comment").len();
    set(&app, false);
    app.tracker_tick().await;
    assert_eq!(w.ops("comment").len(), before + 1, "its column as it is now, once");
    assert_eq!(w.ops("label").last().unwrap()["add"], "sbxw:planned");
    assert_eq!(by_key(&app, "acme/web#2").unwrap().origin.unwrap().written, Some(Column::Planned));
    app.tracker_source_remove(&sb()).unwrap();
    set(&app, false);
    app.tracker_tick().await;
    assert_eq!(w.ops("comment").len(), before + 1, "written already: nothing on a second reconnect");
    assert!(app.tracker_with(SANDBOX, |x| x.queue.is_empty()));
    // Another repository set over a queued write-back: discarded too.
    let _ = app.tracker_update(SANDBOX, |x| x.push(WriteBack { n: b, key: "acme/web#2".into(), ..Default::default() }));
    app.tracker_source_set(&sb(), SourceDraft { repo: Some("acme/other".into()), ..Default::default() }).unwrap();
    assert!(app.tracker_with(SANDBOX, |x| x.queue.is_empty()), "nothing queued for the old repository is sent");
    // A third waits for clarification on its issue, with the checkbox on.
    *w.fail.lock().unwrap() = None;
    w.issue(3, "C", &["sbxw"]);
    set_ask(&app, false, true);
    refresh(&app).await;
    let c = by_key(&app, "acme/web#3").unwrap().n;
    app.ticket_plan(&sb(), c).unwrap();
    app.tracker_tick().await;
    let r = lead_asks(&app, c);
    app.relay_publish(&r.id, "Which?").unwrap();
    app.tracker_tick().await;
    w.comments.lock().unwrap().push(json!({ "id": "700", "author": "alice", "body": "That one" }));
    refresh(&app).await;
    assert_eq!(by_key(&app, "acme/web#3").unwrap().clarify_mark(), Some(tickets::Mark::WaitingForPlan));
    // The checkbox off: nothing more is read or written for it.
    let (reads, writes) = (w.ops("comments").len(), w.requests.lock().unwrap().len());
    set_ask(&app, false, false);
    w.comments.lock().unwrap().push(json!({ "id": "701", "author": "bob", "body": "Later answer" }));
    refresh(&app).await;
    assert_eq!(w.ops("comments").len(), reads, "no comment read");
    assert!(w.requests.lock().unwrap()[writes..].iter().all(|r| matches!(r["op"].as_str(), Some("probe" | "list"))), "nothing written");
    app.tracker_source_remove(&sb()).unwrap();
    // Disconnected: it stays in Backlog, plannable, its answer kept and read once planned.
    let t = by_key(&app, "acme/web#3").unwrap();
    assert_eq!((col(&app, c), t.open_round().unwrap().comments.len()), (Some(Column::Backlog), 1));
    app.ticket_plan(&sb(), c).unwrap();
    assert!(app.tickets_agent_read(&sb(), &tickets::num(c)).await.unwrap().contains("> That one"));
}

// ── Nothing of a ticket's text in the log ─────────────────────────────────

struct Capture(Arc<M<String>>);

struct Fields<'a>(&'a mut String);

impl tracing::field::Visit for Fields<'_> {
    fn record_debug(&mut self, _f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
        self.0.push_str(&format!("{v:?}\n"));
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, e: &tracing::Event<'_>) {
        let mut s = String::new();
        e.record(&mut Fields(&mut s));
        self.0.lock().unwrap().push_str(&s);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[tokio::test(flavor = "current_thread")]
async fn nothing_of_a_ticket_s_text_is_logged() {
    let log = Arc::new(M::new(String::new()));
    let _g = tracing::subscriber::set_default(Capture(log.clone()));
    let _sites = crate::testing::log_capture_sites();
    let (_d, app, w) = setup();
    w.issue(1, "Zebra title words", &["sbxw", "Llama-label"]);
    w.issues.lock().unwrap()[0]["attachments"] = json!([{ "name": "Okapi-file.png", "url": "https://github.com/user-attachments/assets/1" }]);
    set(&app, false);
    app.tracker_tick().await;
    let n = by_key(&app, "acme/web#1").unwrap().n;
    app.ticket_plan(&sb(), n).unwrap();
    *w.fail.lock().unwrap() = Some(("comment".into(), "auth".into()));
    // Which call failed is logged, as its fixed facts: a sentence off the
    // closed list is not.
    *w.fail_detail.lock().unwrap() = Some(json!({ "sub": "create-comment", "tool": "add_issue_comment", "status": 401, "said": "Zebra says no" }));
    app.tracker_tick().await;
    let text = log.lock().unwrap().clone();
    assert!(text.contains("tracker sync of web"), "the capture works: {text}");
    assert!(text.contains("failed at comment/create-comment via add_issue_comment: 401 (auth)"), "{text}");
    for secret in ["Zebra", "Body of", "Llama", "Okapi", "nope"] {
        assert!(!text.contains(secret), "{secret} logged:\n{text}");
    }
}

/// Every number of a time (`*_ms`, `at`, `now`) set to one fixed time, and
/// a history's steps in a fixed order, so a fixture written from a live run
/// is the same at every run.
/// A ticket's files numbered in order (their ids are random): `a-00000001`...
fn fixed_file_ids(v: &mut Value, seen: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if k == "files" {
                    for f in x.as_array_mut().into_iter().flatten() {
                        if let Some(id) = f["id"].as_str().map(str::to_string) {
                            let i = seen.iter().position(|s| *s == id).unwrap_or_else(|| {
                                seen.push(id);
                                seen.len() - 1
                            });
                            f["id"] = format!("a-{:08}", i + 1).into();
                        }
                    }
                } else {
                    fixed_file_ids(x, seen);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| fixed_file_ids(x, seen)),
        _ => {}
    }
}

fn fixed_times(v: &mut Value) {
    const T: u64 = 1_795_000_000_000;
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if x.is_u64() && (k.ends_with("_ms") || k == "at" || k == "now") {
                    *x = T.into();
                } else {
                    fixed_times(x);
                }
                // Steps made in the same second, in the order of their words.
                if k == "history" {
                    if let Some(a) = x.as_array_mut() {
                        a.sort_by(|p, q| p["text"].as_str().cmp(&q["text"].as_str()));
                    }
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(fixed_times),
        _ => {}
    }
}

/// New test the_desktops_clarify_fixture_is_the_daemons_answer: it writes
/// a checked-in fixture and must fail on its own when that file is stale,
/// as the plans fixture's test does.
///
/// What the desktop's Kanban and Requests panel read of a ticket source with
/// questions on the issue, from a live run of the daemon with the fake
/// tracker: the board, the tickets' views, the source, the relay's requests,
/// written as `desktop/fixtures/kanban/clarify.json` and checked against it.
/// `SBXW_WRITE_KANBAN_FIXTURE=1 cargo test -p sbxw-daemon clarify_fixture`
/// rewrites it.
#[tokio::test]
async fn the_desktops_clarify_fixture_is_the_daemons_answer() {
    let (_d, app, w) = setup();
    // The official server: sbxw's comment cannot be edited.
    *w.no_update.lock().unwrap() = true;
    w.issue(1, "Fix the login redirect", &["sbxw"]);
    w.issue(2, "Paginate the orders list", &["sbxw"]);
    w.issue(3, "Export as CSV", &["sbxw"]);
    set_ask(&app, false, true);
    app.tracker_tick().await;
    let n1 = by_key(&app, "acme/web#1").unwrap().n;
    let n2 = by_key(&app, "acme/web#2").unwrap().n;
    let n3 = by_key(&app, "acme/web#3").unwrap().n;
    for n in [n1, n2, n3] {
        app.ticket_plan(&sb(), n).unwrap();
    }
    app.tracker_tick().await;
    // T-1: asked on its issue, answered there: waiting for a plan.
    let r = lead_asks(&app, n1);
    app.relay_publish(&r.id, "Which page should a signed-out person land on?").unwrap();
    app.tracker_tick().await;
    w.comments.lock().unwrap().push(json!({ "id": "601", "author": "alice", "created_at": "2026-11-27T11:00:00Z", "body": "The page they came from, or the dashboard." }));
    refresh(&app).await;
    // T-2: worked on and merged: the summary is offered.
    let now = now_ms();
    let p = app.plans.lock().unwrap().propose("p-1".into(), SANDBOX, "s", vec![th("pages", Some(n2))], Variant::Split, "why", None, now).unwrap();
    app.tickets_follow(&p);
    let p = app.plans.lock().unwrap().approve("p-1", vec![th("pages", None)], None, None, now + 1).unwrap();
    app.tickets_follow(&p);
    let p = app.plans.lock().unwrap().set_thread(SANDBOX, "pages", ThreadState::Done, "Orders come 50 a page, with a cursor; the list keeps its place on Back.", false, now_ms()).unwrap();
    app.tickets_follow(&p);
    let p = app.plans.lock().unwrap().propose_merge("p-1", SANDBOX, vec!["pages".into()], "", vec![], now_ms()).unwrap();
    app.tickets_follow(&p);
    let p = {
        let mut g = app.plans.lock().unwrap();
        g.start_merge("p-1", None, None, now_ms()).unwrap();
        g.merge_result("p-1", MergeResult { thread: "pages".into(), ok: true, commit: Some("0123456789abcdef0123".into()), error: None, note: None }, now_ms()).unwrap();
        g.finish_merge("p-1", now_ms()).unwrap()
    };
    app.tickets_follow(&p);
    app.tracker_tick().await;
    // T-3: a round waiting, which may be asked on its issue.
    lead_asks(&app, n3);
    // T-4, the person's own: a round about it, not offered (no issue).
    let n4 = app.ticket_create(&sb(), tickets::Draft { title: Some("Dark mode".into()), ..Default::default() }).unwrap()["n"].as_u64().unwrap() as u32;
    lead_asks(&app, n4);
    // T-5, imported with its issue's pictures: two fetched, one of a private
    // repository with no signed link from the API (kept without its token),
    // one on a host the sync sandbox's policy does not open.
    w.issue(5, "Crash on the settings page", &["sbxw"]);
    w.issues.lock().unwrap().last_mut().unwrap()["attachments"] = json!([
        { "name": "settings.png", "url": "https://github.com/user-attachments/assets/5a" },
        { "name": "trace.png", "url": "https://github.com/user-attachments/assets/5b" },
        { "name": "private.png", "url": "https://private-user-images.githubusercontent.com/7/8.png?jwt=SIGNED" },
        { "name": "blocked.png", "url": "https://github.com/user-attachments/assets/5d" },
    ]);
    *w.refuse.lock().unwrap() = vec![
        ("https://private-user-images.githubusercontent.com/7/8.png?jwt=SIGNED".into(), "unsupported".into(), "no_link".into()),
        ("https://github.com/user-attachments/assets/5d".into(), "network".into(), "blocked".into()),
    ];
    refresh(&app).await;
    let n5 = by_key(&app, "acme/web#5").unwrap().n;
    // T-6, planned, its comment made and its label refused, the script
    // saying which call (a token that cannot set labels).
    w.issue(6, "Remember the sort order", &["sbxw"]);
    refresh(&app).await;
    let n6 = by_key(&app, "acme/web#6").unwrap().n;
    *w.fail.lock().unwrap() = Some(("label".into(), "refused".into()));
    *w.fail_detail.lock().unwrap() = Some(json!({ "sub": "set-labels", "tool": "issue_write", "status": 403, "said": "Resource not accessible by personal access token" }));
    *w.fail_key.lock().unwrap() = Some("acme/web#6".into());
    app.ticket_plan(&sb(), n6).unwrap();
    app.tracker_tick().await;

    let views: serde_json::Map<String, Value> = [n1, n2, n3, n4, n5, n6].iter().map(|n| (format!("{SANDBOX}/{n}"), app.ticket_view(&sb(), *n).unwrap())).collect();
    assert_eq!(views[&format!("{SANDBOX}/{n2}")]["summary"]["offered"], true);
    assert_eq!(views[&format!("{SANDBOX}/{n1}")]["rounds"][0]["comments"][0]["author"], "alice");
    let v5 = &views[&format!("{SANDBOX}/{n5}")];
    assert_eq!((v5["files"].as_array().unwrap().len(), v5["origin"]["not_fetched"].as_array().unwrap().len()), (2, 2), "{v5}");
    assert_eq!((v5["origin"]["not_fetched"][0]["why"].as_str(), v5["origin"]["not_fetched"][1]["why"].as_str()), (Some("no_link"), Some("blocked")));
    assert!(!v5.to_string().contains("SIGNED"));
    assert!(views[&format!("{SANDBOX}/{n2}")]["origin"]["write"]["line"].as_str().unwrap().contains("stays as first written"));
    assert_eq!(views[&format!("{SANDBOX}/{n6}")]["origin"]["write"]["kind"], "refused");
    let mut fixture = json!({
        "about": "A ticket source with \"Agents may ask questions on the issue\" ticked, as the daemon answers: T-1 asked on its issue and answered there (waiting for plan), T-2 merged with its summary offered, T-3 Planned with the lead's round waiting (Ask on the issue offered), T-4 the person's own with a round that cannot be asked on an issue, T-5 imported with two pictures fetched and two not (a private repository's picture with no signed link, host not opened), T-6 planned with its comment written and its label refused (set-labels via issue_write, 403, GitHub's sentence); the server cannot edit a comment (T-2's stays as first written, a second one posted at its merge). Written by sbxw-daemon's the_desktops_clarify_fixture_is_the_daemons_answer from a run with a fake tracker; times fixed; do not edit by hand.",
        "app": { "selected": SANDBOX },
        "daemon": {
            "sandboxes": [{ "name": SANDBOX, "agent": "claude", "status": "running", "workspace": "/Users/me/web" }],
            "sessions": [],
            "tickets_boards": { SANDBOX: app.tickets_board(Some(&sb()), false) },
            "tickets_views": views,
            "tickets_files": {},
            "tickets_sources": { SANDBOX: app.tracker_source_view(&sb()).await },
            "relay": { "requests": app.relay_list() },
        },
    });
    fixed_times(&mut fixture);
    fixed_file_ids(&mut fixture, &mut vec![]);
    let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../desktop/fixtures/kanban/clarify.json");
    if std::env::var_os("SBXW_WRITE_KANBAN_FIXTURE").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(on_disk, text, "{} is not the daemon's answer: rewrite it with SBXW_WRITE_KANBAN_FIXTURE=1", path.display());
}
