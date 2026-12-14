//! The Board: the team filter and its preselection, the conversation's
//! sides and kinds, commits folded, notes pinned, a commit opened with its
//! diff, filters and search, agent text that makes no control, one event
//! appended without the rest drawn again, and nothing outside the overlay.

use super::*;
use crate::test_support::{intent, settle};
use crate::intent::Risk;
use crate::shell::{view, App, Args};
use rune::Runtime;

fn fx() -> J {
    serde_json::from_str(include_str!("../../../fixtures/board/basic.json")).unwrap()
}

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/board/basic.json");

fn data() -> J {
    let f = fx();
    let mut d = f["daemon"].clone();
    d["app"] = json!({ "groups": { "web-app": "#e06c75", "docs": "#61afef" }, "overlay": { "screen": "board", "w": 1000 } });
    // The screenshot web-page asked for still waits in the Requests panel.
    d["relay"] = json!({ "requests": [{ "id": "r-13", "from": "web-app", "from_thread": "web-page", "kind": "screenshot", "state": "pending" }] });
    d
}

use crate::test_support::asked_checked as asked;

fn ui(out: &[Action]) -> J {
    out.iter().rev().find_map(|a| match a {
        Action::Set { key, value } if key == UI => Some(value.clone()),
        _ => None,
    }).unwrap_or(J::Null)
}

/// Runs the actions as the core would: each call answered by the stand-in
/// (the fixture), its answer handed back. The last view.
fn drive(st: &mut State, d: &mut J, mut out: Vec<Action>) -> (J, Vec<String>) {
    let mut last = ui(&out);
    let mut paths = vec![];
    while let Some(i) = out.iter().position(|a| matches!(a, Action::Call(_))) {
        let Action::Call(c) = out.remove(i) else { unreachable!() };
        paths.push(c.path.clone());
        let r = crate::feat::answer_from(d, "GET", &c.path, &J::Null, &mut |_, _| {});
        let more = st.on_answer(&Ctx { data: d }, &c, Ok(r));
        let v = ui(&more);
        if !v.is_null() {
            last = v;
        }
        out.extend(more);
    }
    (last, paths)
}

fn show(st: &mut State, d: &mut J, args: J) -> J {
    let out = st.act(&Ctx { data: d }, &asked("board_show", args)).unwrap();
    assert!(out.iter().any(|a| matches!(a, Action::OpenPanel(s) if s == SCREEN)));
    drive(st, d, out).0
}

fn run(st: &mut State, d: &mut J, name: &'static str, args: J) -> (J, Vec<String>) {
    let out = st.act(&Ctx { data: d }, &asked(name, args)).unwrap();
    drive(st, d, out)
}

#[test]
fn opened_from_a_sandbox_it_shows_that_sandbox_s_team_and_the_picker_lists_every_team() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "sandbox": "web-app" }));
    assert_eq!(v["team"], "p-run");
    let ids: Vec<&str> = v["teams"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["p-new", "p-long", "p-run", "p-old"], "proposed, then running (the most recent first), then merged");
    assert_eq!(v["teams"][2]["color"], "#e06c75", "the sandbox's colour");
    assert_eq!(v["teams"][2]["state"], "running");
    assert_eq!(v["teams"].as_array().unwrap().iter().map(|t| t["live"].as_bool().unwrap()).collect::<Vec<_>>(), [true, true, true, false]);
    // A merged team's sandbox: its latest plan.
    let v = show(&mut st, &mut d, json!({ "sandbox": "docs" }));
    assert_eq!(v["team"], "p-old");
    assert_eq!(v["side"]["state"], "merged");
    // Every team: each row says whose it is.
    let (v, paths) = run(&mut st, &mut d, "board_team", json!({ "id": "all" }));
    assert!(v["all"].as_bool().unwrap());
    assert_eq!(paths.len(), 4, "one read per team: {paths:?}");
    assert!(v["side"].is_null());
    let teams: BTreeSet<&str> = v["rows"].as_array().unwrap().iter().filter_map(|r| r["team"].as_str()).collect();
    assert_eq!(teams.len(), 4);
    // Each row names its team by its threads, the summary in the tooltip: never a cut sentence.
    let r = v["rows"].as_array().unwrap().iter().find(|r| r["team"] == "p-run").unwrap();
    assert_eq!(r["team_label"], "api-routes + web-page + docs-update");
    assert_eq!(r["team_help"], "Orders v2: the API routes, the web page that uses them, and their docs");
    // The rail's entry and a row's: both open it.
    let ex = extras(&Ctx { data: &d });
    assert!(ex.iter().any(|e| matches!(e.place, Place::Rail { zone: Zone::Activity, .. }) && e.icon.as_deref() == Some("board")));
    assert!(ex.iter().any(|e| e.place == Place::Sandbox("web-app".into()) && e.intent.as_ref().unwrap().1["sandbox"] == "web-app"));
}

#[test]
fn the_conversation_puts_each_act_on_its_side_with_its_kind() {
    let mut d = data();
    // The person's note to the lead with their approval (the daemon's `data.note`).
    let note = "Go ahead [[Done]] <b>now</b> [see](https://evil.example)";
    for e in d["board_timelines"]["p-run"]["events"].as_array_mut().unwrap() {
        if e["kind"] == "plan_approved" {
            e["data"]["note"] = json!(note);
        }
    }
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    let rows = v["rows"].as_array().unwrap();
    let find = |kind: &str| rows.iter().find(|r| r["kind"] == kind).unwrap_or_else(|| panic!("no {kind}")).clone();
    let plan = find("plan_proposed");
    assert_eq!((plan["type"].as_str(), plan["side"].as_str(), plan["is_lead"].as_bool()), (Some("card"), Some("left"), Some(true)));
    assert_eq!(plan["threads"].as_array().unwrap().len(), 3);
    let approved = find("plan_approved");
    assert_eq!(approved["side"], "right");
    assert_eq!(approved["approval_note"], note, "the note with the approval");
    assert!(find("plan_proposed")["approval_note"].is_null(), "on the approval only");
    // Drawn under it as plain text: no pill, no link, no Markdown.
    let tree = board_host().render(&json!({ "board_ui": v, "app": { "overlay": { "screen": "board", "w": 1000, "h": 816 } } })).unwrap();
    let id = approved["id"].as_str().unwrap();
    let n = crate::test_support::find_by_key_of(&tree, &format!("board-note-{id}")).expect("the note drawn");
    assert_eq!((n.kind, n.text.as_str(), n.on.is_none(), n.style.pills.is_none()), (crate::luau::Kind::Text, note, true, true));
    assert_eq!(crate::test_support::find_by_key_of(&tree, &format!("board-note-label-{id}")).unwrap().text, "Note to the lead");
    let failed = find("thread_failed");
    assert_eq!((failed["type"].as_str(), failed["side"].as_str()), (Some("system"), Some("center")));
    let warn = find("board_warning");
    assert_eq!((warn["type"].as_str(), warn["label"].as_str(), warn["tone"].as_str()), (Some("note"), Some("Warning"), Some("amber")));
    assert_eq!(find("board_decision")["tone"], "green");
    let dm = find("direct_message");
    assert_eq!((dm["type"].as_str(), dm["label"].as_str(), dm["side"].as_str(), dm["is_lead"].as_bool()), (Some("message"), Some("direct message"), Some("left"), Some(true)));
    let note = find("team_note");
    assert_eq!((note["type"].as_str(), note["label"].as_str(), note["tone"].as_str(), note["note_via"].as_str()), (Some("note"), Some("Info"), Some("blue"), Some("team note")));
    let answer = find("user_answer");
    assert_eq!(answer["side"], "right");
    assert_eq!(answer["questions"][1]["answer"], "50, people scroll anyway.");
    let status = find("thread_status");
    assert_eq!(status["type"], "status");
    assert!(status["state"]["word"].is_string());
    // The screenshot still waits: a link to the Requests panel, not an answer here.
    let shot = find("screenshot_asked");
    assert_eq!(shot["link"]["what"], "requests");
    // Days: oldest first, a separator before the first message.
    assert_eq!(rows[0]["type"], "day");
    // Commits: api-routes' four in one row, folded; web-page's two; docs-update's one, open.
    let groups: Vec<(String, u64, bool)> = rows.iter().filter(|r| r["type"] == "commits").map(|r| (r["who"].as_str().unwrap().into(), r["count"].as_u64().unwrap(), r["open"].as_bool().unwrap())).collect();
    assert_eq!(groups, [("api-routes".into(), 4, false), ("web-page".into(), 2, false), ("docs-update".into(), 1, true)]);
    let key = rows.iter().find(|r| r["type"] == "commits").unwrap()["key"].as_str().unwrap().to_string();
    let (v, _) = run(&mut st, &mut d, "board_expand", json!({ "id": key }));
    assert!(v["rows"].as_array().unwrap().iter().any(|r| r["key"] == key.as_str() && r["open"] == true));
}

#[test]
fn notes_stand_pinned_and_a_commit_opens_with_its_diff() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    // Counted in the summary, marked in the flow, never listed a second time.
    let c = &v["side"]["counts"];
    assert_eq!((c["decisions"].as_u64(), c["warnings"].as_u64(), c["waiting"].as_u64()), (Some(2), Some(1), Some(1)), "{c}");
    assert!(v["side"]["notes"].is_null());
    let standing: Vec<String> = rows_of(&v).iter().filter(|r| r["standing"] == true).filter_map(|r| r["id"].as_str().map(str::to_string)).collect();
    assert_eq!(standing, ["b7", "b8", "l26"], "the standing ones marked where they are");
    let per = v["side"]["commits"].as_array().unwrap();
    let api = per.iter().find(|p| p["thread"] == "api-routes").unwrap();
    assert_eq!(api["totals"]["commits"], 4);
    assert_eq!(v["side"]["lanes"]["labels"].as_array().unwrap().len(), 4, "main and three lanes");
    let hash = api["commits"][0]["hash"].as_str().unwrap().to_string();
    let (v, paths) = run(&mut st, &mut d, "board_commit", json!({ "hash": hash }));
    assert_eq!(paths, [format!("/api/sandboxes/web-app/commits/{hash}")], "the Commits view's route, on the team's sandbox");
    let open = v["side"]["commits"].as_array().unwrap().iter().flat_map(|p| p["commits"].as_array().unwrap().clone()).find(|c| c["open"] == true).unwrap();
    let file = open["detail"]["files"][0]["path"].as_str().unwrap().to_string();
    let (v, _) = run(&mut st, &mut d, "board_file", json!({ "path": file }));
    let open = v["side"]["commits"].as_array().unwrap().iter().flat_map(|p| p["commits"].as_array().unwrap().clone()).find(|c| c["open"] == true).unwrap();
    let groups = open["detail"]["files"][0]["groups"].as_array().unwrap();
    assert!(groups.iter().any(|g| g["kind"] == "add") && groups.iter().any(|g| g["kind"] == "del"), "{groups:?}");
    // Only the team's commits and the open commit's files.
    assert!(st.act(&Ctx { data: &d }, &asked("board_commit", json!({ "hash": "0123456789abcdef0123456789abcdef01234567" }))).is_err());
    assert!(st.act(&Ctx { data: &d }, &asked("board_file", json!({ "path": "/etc/passwd" }))).is_err());
}

#[test]
fn filters_and_search_ask_the_daemon_and_the_rows_follow() {
    let mut d = data();
    let mut st = State::default();
    show(&mut st, &mut d, json!({ "team": "p-run" }));
    let (v, paths) = run(&mut st, &mut d, "board_filter", json!({ "group": "notes" }));
    assert!(paths[0].contains("group=notes"), "{paths:?}");
    let kinds: BTreeSet<&str> = v["rows"].as_array().unwrap().iter().filter(|r| r["type"] != "day").filter_map(|r| r["kind"].as_str()).collect();
    assert_eq!(kinds, ["board_decision", "board_warning", "team_note"].into_iter().collect());
    let (v, paths) = run(&mut st, &mut d, "board_filter", json!({ "group": "all", "thread": "web-page" }));
    assert!(paths[0].contains("thread=web-page") && paths[0].contains("group=conversation"), "{paths:?}");
    assert!(v["rows"].as_array().unwrap().iter().filter(|r| r["type"] != "day").all(|r| r["who"] == "web-page" || r["to"] == "web-page" || r["kind"] == "thread_status"));
    let (v, paths) = run(&mut st, &mut d, "board_filter", json!({ "thread": "", "text": "cents" }));
    assert!(paths[0].contains("q=cents"));
    assert_eq!(v["rows"].as_array().unwrap().iter().filter(|r| r["type"] != "day").count(), 4, "the warning, the two reports and the commit that mention it");
    assert!(st.act(&Ctx { data: &d }, &asked("board_filter", json!({ "thread": "not-a-thread" }))).is_err());
}

#[test]
fn links_go_where_one_acts_and_never_act_here() {
    let mut d = data();
    let mut st = State::default();
    show(&mut st, &mut d, json!({ "team": "p-run" }));
    let go = |st: &mut State, what: &str, thread: Option<&str>| -> Vec<(String, J)> {
        let mut args = json!({ "what": what });
        if let Some(t) = thread {
            args["thread"] = t.into();
        }
        st.act(&Ctx { data: &d }, &asked("board_open", args)).unwrap().into_iter().filter_map(|a| match a {
            Action::Intent { name, args } => Some((name, args)),
            _ => None,
        }).collect()
    };
    assert_eq!(go(&mut st, "terminal", Some("web-page")), [("open_terminal".to_string(), json!({ "sandbox": "web-app", "thread": "web-page", "pane": "spare" }))]);
    assert_eq!(go(&mut st, "plan", None)[0].0, "plan_review");
    assert_eq!(go(&mut st, "requests", None)[0].0, "relay_open");
    assert_eq!(go(&mut st, "commits", Some("api-routes"))[0].1["branch"], "sbxw/api-routes");
    // Every intent of the Board is Direct and asks nothing of the daemon but reads.
    for s in INTENTS {
        assert!(matches!(s.risk, Risk::Direct), "{}", s.name);
    }
}

#[test]
fn a_live_event_reads_the_newest_page_and_appends() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    let before = v["total"].as_u64().unwrap();
    // The daemon's timeline grows by one note.
    let ev = json!({ "id": "l999", "at": 1_795_100_000_000u64, "kind": "board_handoff", "group": "notes", "from": "api-routes", "to": "web-page", "text": "The totals helper is in api/src/money.rs.", "data": { "files": [] } });
    d["board_timelines"]["p-run"]["events"].as_array_mut().unwrap().insert(0, ev);
    let out = st.on_event(&Ctx { data: &d }, "team", &json!({ "plan": "p-run" }));
    let (v, paths) = drive(&mut st, &mut d, out);
    assert_eq!(paths.len(), 1);
    // The note, and a day separator before it (another day).
    assert!(v["total"].as_u64().unwrap() >= before + 1);
    assert_eq!(v["rows"].as_array().unwrap().last().unwrap()["id"], "l999", "newest at the bottom");
    // Another team's event: the list only. Closed: nothing at all.
    assert!(st.on_event(&Ctx { data: &d }, "team", &json!({ "plan": "p-old" })).iter().all(|a| matches!(a, Action::Call(c) if c.path == "/api/teams")));
    d["app"]["overlay"] = J::Null;
    assert!(st.on_event(&Ctx { data: &d }, "team", &json!({ "plan": "p-run" })).is_empty());
}

/// A team of 8 threads and 500 events, built here (no file).
fn big(d: &mut J) {
    let threads: Vec<J> = (1..=8).map(|i| json!({ "name": format!("t{i}"), "state": "working" })).collect();
    let mut events = vec![];
    for i in 0..500u64 {
        let t = format!("t{}", i % 8 + 1);
        let at = 1_795_000_000_000u64 + i * 60_000;
        let e = match i % 5 {
            0 => json!({ "id": format!("l{i}"), "at": at, "kind": "thread_status", "group": "status", "from": t, "to": "lead", "text": format!("Step {i} of the work, going well."), "data": { "thread": t, "state": "working" } }),
            1 => json!({ "id": format!("b{i}"), "at": at, "kind": "board_warning", "group": "notes", "from": t, "text": format!("Note {i}: check the shared helper before you change it."), "data": { "files": [] } }),
            _ => json!({ "id": format!("c{i:040}"), "at": at, "kind": "commit", "group": "commits", "from": t, "text": format!("commit {i}"), "data": { "hash": format!("{i:040}"), "short": format!("{i:07}"), "added": 3, "removed": 1, "files": 1, "thread": t } }),
        };
        events.push(e);
    }
    events.reverse();
    let team = json!({ "id": "p-big", "sandbox": "web-app", "summary": "Eight threads at once", "state": "running", "variant": "split", "threads": threads });
    d["board_teams"].as_array_mut().unwrap().insert(0, team.clone());
    d["board_timelines"]["p-big"] = json!({ "team": team, "events": events, "standing": [], "commits": { "available": true, "list": [], "totals": [] } });
}

#[test]
fn a_big_team_draws_a_page_of_rows_and_shows_earlier_on_demand() {
    let mut d = data();
    big(&mut d);
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-big" }));
    assert!(v["rows"].as_array().unwrap().len() <= model::ROWS_PAGE);
    assert_eq!(v["older"], true);
    let (v, paths) = run(&mut st, &mut d, "board_more", json!({}));
    assert!(v["rows"].as_array().unwrap().len() > model::ROWS_PAGE);
    let _ = paths;
}

// ── In the whole window ───────────────────────────────────────────────────

fn window(w: f32, h: f32) -> Runtime<App> {
    // The Board's state is one per thread (per_thread!): a test that builds
    // several windows on its thread starts each from nothing, else what one
    // window toggled (the summary's details) is carried into the next.
    *super::STATE().lock().unwrap() = super::State::default();
    let a = App::new(Args { fixture: Some(FIXTURE.into()), ..Args::default() });
    let mut rt = Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
    settle(&mut rt);
    rt
}


fn open(rt: &mut Runtime<App>, args: J) {
    intent(rt, "board_show", args);
}

fn keys(n: &crate::luau::Node, out: &mut Vec<String>) {
    if let Some(k) = crate::screen::key_of(n) {
        out.push(k);
    }
    n.children.iter().for_each(|c| keys(c, out));
}

/// The summary's pieces: inside the summary, side by side or wrapped, never
/// over each other. What breaks the rule, by case.
fn summary_pieces(rt: &Runtime<App>, tag: &str) -> Vec<String> {
    let mut bad = vec![];
    let Some((sm, _)) = rt.presented("board-summary") else { return vec![format!("{tag}: no summary")] };
    let piece = |k: &str| ["board-chip-", "board-count-", "board-summary-details", "board-links", "board-detail-"].iter().any(|p| k.starts_with(p)) && !k.starts_with("board-detail-thread-");
    let parts: Vec<(String, [f32; 4])> = rt.elements().into_iter().filter_map(|e| e.key.clone().filter(|k| piece(k)).map(|k| (k, e.rect))).collect();
    if parts.len() < 6 {
        bad.push(format!("{tag}: {} summary pieces", parts.len()));
    }
    for (i, (ka, a)) in parts.iter().enumerate() {
        if a[0] < sm[0] - 0.5 || a[0] + a[2] > sm[0] + sm[2] + 0.5 || a[1] < sm[1] - 0.5 || a[1] + a[3] > sm[1] + sm[3] + 0.5 {
            bad.push(format!("{tag}: {ka} {a:?} outside the summary {sm:?}"));
        }
        for (kb, b) in &parts[i + 1..] {
            let x = a[0] < b[0] + b[2] - 0.5 && b[0] < a[0] + a[2] - 0.5;
            let y = a[1] < b[1] + b[3] - 0.5 && b[1] < a[1] + a[3] - 0.5;
            if x && y {
                bad.push(format!("{tag}: {ka} {a:?} over {kb} {b:?}"));
            }
        }
    }
    bad
}

/// Every element drawn inside a bubble or a test pill (`board-test-<id>`)
/// stays inside it (and its widest unbreakable run fits the box it was
/// given), and nothing of the Board leaves the overlay. The elements checked
/// in bubbles and pills, and what breaks the rule, by case.
fn bubbles(rt: &Runtime<App>, tag: &str) -> (usize, Vec<String>) {
    let (mut inside, mut bad) = (0, vec![]);
    let Some((p, _)) = rt.presented("overlay-board") else { return (0, vec![format!("{tag}: no overlay")]) };
    let els = rt.elements();
    for e in els.iter() {
        let r = e.rect;
        if r[2] <= 0.0 || r[3] <= 0.0 || e.visible[2] <= 0.0 || e.visible[3] <= 0.0 {
            continue;
        }
        // Its bubble or test pill, if it is in one.
        let mut up = e.parent;
        let mut bubble = None;
        while let Some(j) = up {
            if els[j].key.as_deref().is_some_and(|k| k.starts_with("board-bubble-") || (k.starts_with("board-test-") && !k.starts_with("board-test-label-"))) {
                bubble = Some(j);
                break;
            }
            up = els[j].parent;
        }
        let in_overlay = e.path.contains("overlay") || bubble.is_some() || e.key.as_deref().is_some_and(|k| k.starts_with("board-"));
        if let Some(b) = bubble {
            // A text's box is laid out to its parent; its ink is not. Its
            // widest unbreakable run, in the face it is drawn in (mono
            // when Rune resolved another face than Inter: a path, an id),
            // must fit the box it was given (8 pt of slack: a chip's word
            // is measured here at 13 pt, drawn at 12).
            if let Some(t) = e.text.as_deref().filter(|_| e.role == "text") {
                let mono = e.text_style.as_ref().and_then(|s| s.family.as_deref()).is_some_and(|f| f != crate::theme::UI_FAMILY);
                let st = crate::screen::body(13.0, 400.0);
                let run = rune::text::content_widths(t, &[], if mono { st.mono() } else { st }).0;
                if run > r[2] + 8.0 {
                    bad.push(format!("{tag}: a run of {run} pt in a text {} wide ({:?})", r[2], t.chars().take(30).collect::<String>()));
                }
            }
            inside += 1;
            let br = els[b].rect;
            if r[0] < br[0] - 0.5 || r[0] + r[2] > br[0] + br[2] + 0.5 {
                bad.push(format!("{tag}: {:?} {:?} ({:?}) at {r:?} leaves {:?} at {br:?}", e.key, e.role, e.text.as_deref().map(|t| t.chars().take(30).collect::<String>()), els[b].key));
            }
        }
        if in_overlay && (r[1] + r[3] > p[1] && r[1] < p[1] + p[3]) && (r[0] < p[0] - 0.5 || r[0] + r[2] > p[0] + p[2] + 0.5) {
            bad.push(format!("{tag}: {:?} at {r:?} leaves the overlay {p:?}", e.key));
        }
    }
    (inside, bad)
}

/// A press in the middle of what `key` names, without the settle (the caller
/// settles once the press and what it changed are both in).
fn press_at(rt: &mut Runtime<App>, key: &str, tag: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{tag}: {key} is not drawn"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

/// Rule: nothing of the Board is drawn outside its overlay, at any width,
/// on any filter, with the details open, on the team at work and on the team
/// with long unbroken words (each text inside its bubble, a test row's
/// inside its pill); the summary's
/// pieces never overlap; the numbers and the test rows sit inside the
/// summary. One window per width (`window` resets the Board's state), every
/// case a step in it, every failure collected with its case.
#[test]
fn the_board_stays_inside_its_overlay_at_every_width_filter_and_team() {
    let long = format!("{} {} {}", "y".repeat(200), "src/".repeat(30) + "file.rs", "0123456789abcdef".repeat(5));
    let mut bad = vec![];
    let (mut checked, mut inside) = (0, 0);
    for (w, h) in [(2000.0, 1000.0), (1284.0, 816.0), (760.0, 600.0), (500.0, 600.0), (420.0, 700.0)] {
        let mut rt = window(w, h);
        // A narrow window is used with the sidebar hidden (at 500 pt it
        // would leave the pane area 224 pt).
        if w < 700.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        open(&mut rt, json!({ "team": "p-run" }));
        // The test rows, at the conversation's end as the team opens: each
        // text inside its pill.
        let (n, b) = bubbles(&rt, &format!("p-run opened at {w}"));
        inside += n;
        bad.extend(b);
        // The numbers and the test rows, as the team opens.
        if w == 1284.0 || w == 760.0 {
            for k in ["board-number-time", "board-number-tests", "board-number-asked"] {
                match rt.presented(k) {
                    Some((r, _)) if r[0] >= 0.0 && r[0] + r[2] <= w => {}
                    r => bad.push(format!("numbers at {w}: {k} not inside the window ({:?})", r.map(|r| r.0))),
                }
            }
            let (s, _) = rt.presented("board-summary").unwrap_or_else(|| panic!("numbers at {w}: no summary"));
            let (n, _) = rt.presented("board-summary-numbers").unwrap_or_else(|| panic!("numbers at {w}: no numbers line"));
            if n[1] + n[3] > s[1] + s[3] + 0.5 {
                bad.push(format!("numbers at {w}: the numbers {n:?} leave the summary {s:?}"));
            }
            let pills = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("board-test-l") && !k.starts_with("board-test-label-"))).count();
            if pills != 5 {
                bad.push(format!("numbers at {w}: {pills} test rows drawn, five expected"));
            }
        }
        // Each filter, and the details, by a press as a person does it (a
        // screen's intent runs through App::intents, which pushes the data
        // to the screens; the drawing would wait otherwise).
        for tab in ["all", "details", "commits"] {
            let tag = format!("{tab} at {w}");
            let key = if tab == "details" { "board-summary-details".to_string() } else { format!("board-group-{tab}") };
            press_at(&mut rt, &key, &tag);
            settle(&mut rt);
            if tab == "details" && rt.find("board-detail-web-page").is_none() {
                bad.push(format!("{tag}: the details are not open"));
            }
            // The press took effect, in the data and in the drawing: the
            // filter is the one asked (the details case keeps "all"), and the
            // conversation is drawn unless the Commits filter replaces it.
            let want = if tab == "details" { "all" } else { tab };
            let group = rt.state.feats.data.get(UI).and_then(|v| v["group"].as_str().map(str::to_string));
            if group.as_deref() != Some(want) {
                bad.push(format!("{tag}: the filter is {group:?}, not {want}"));
            }
            if rt.find("board-rows").is_some() != (want != "commits") {
                bad.push(format!("{tag}: the conversation is drawn unless the Commits filter shows"));
            }
            let (n, b) = outside_overlay(&rt, &tag);
            checked += n;
            bad.extend(b);
            bad.extend(summary_pieces(&rt, &tag));
            if tab == "details" {
                // Shut again: the Commits case starts with them closed.
                press_at(&mut rt, "board-summary-details", &tag);
                settle(&mut rt);
                assert!(rt.find("board-detail-web-page").is_none(), "{tag}: the details shut on a second press");
            }
        }
        // Long unbroken words, in a note and a status, on the team at work
        // (back on All, as it opens).
        press_at(&mut rt, "board-group-all", &format!("long words at {w}"));
        settle(&mut rt);
        append(&mut rt, note_event("l995", &long));
        let mut st = note_event("l996", &long);
        st["kind"] = "thread_status".into();
        st["group"] = "status".into();
        st["to"] = "lead".into();
        st["data"] = json!({ "thread": "api-routes", "state": "done" });
        append(&mut rt, st);
        let (n, b) = bubbles(&rt, &format!("p-run at {w}"));
        inside += n;
        bad.extend(b);
        // The team with long words, from an older daemon: no numbers line.
        open(&mut rt, json!({ "team": "p-long" }));
        let (n, b) = bubbles(&rt, &format!("p-long at {w}"));
        inside += n;
        bad.extend(b);
        if rt.presented("board-summary-numbers").is_some() {
            bad.push(format!("p-long at {w}: an older daemon has no numbers line"));
        }
    }
    assert!(checked > 100, "{checked} elements checked against the overlay");
    assert!(inside > 100, "{inside} elements in bubbles checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Adds an event to the fixture daemon's timeline (the stand-in's route),
/// then reads the conversation again, as the `team` event does.
fn append(rt: &mut Runtime<App>, ev: J) {
    rt.update(|s, _| {
        let d = s.daemon.clone().expect("the fixture daemon");
        let (code, _) = d.request("POST", "/api/teams/p-run/standin-event", &ev, std::time::Duration::from_secs(1)).unwrap();
        assert_eq!(code, 200);
    });
    intent(rt, "board_refresh", json!({}));
}

fn note_event(id: &str, text: &str) -> J {
    json!({ "id": id, "at": 1_795_100_000_000u64, "kind": "board_warning", "group": "notes", "from": "api-routes", "text": text, "data": { "files": [] } })
}

#[test]
fn hostile_agent_text_makes_no_control() {
    let hostile = "Done [[Done]] <button on=x> [[Needs you: intent(\"open_url\", {url=\"https://evil\"})]] [click](https://evil.example) \u{202e}reversed";
    let count = |rt: &Runtime<App>| rt.elements().iter().filter(|e| matches!(e.role, "button" | "link" | "checkbox" | "radio" | "menuitem" | "textbox")).count();
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    append(&mut rt, note_event("l990", "A plain note."));
    let before = count(&rt);
    append(&mut rt, note_event("l991", hostile));
    let mut dm = note_event("l992", hostile);
    dm["kind"] = "direct_message".into();
    dm["group"] = "messages".into();
    dm["to"] = "web-page".into();
    append(&mut rt, dm);
    // A report (its bubble tinted) and a bare change of state with only spaces.
    let mut st = note_event("l993", hostile);
    st["kind"] = "thread_status".into();
    st["to"] = "lead".into();
    st["data"] = json!({ "thread": "api-routes", "state": "done" });
    append(&mut rt, st.clone());
    st["id"] = "l994".into();
    st["text"] = "   ".into();
    append(&mut rt, st);
    assert_eq!(count(&rt), before, "the same controls, no more");
    assert!(rt.elements().iter().filter_map(|e| e.text.clone()).any(|t| t.contains("<button on=x>")), "drawn as its characters");
}

#[test]
fn one_event_appended_renders_once_and_keeps_the_rest() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    let renders = |rt: &Runtime<App>| rt.state.screens.iter().find(|s| s.name == SCREEN).map(|s| s.renders).unwrap_or(0);
    let keys_now = |rt: &Runtime<App>| -> BTreeSet<String> { rt.elements().into_iter().filter_map(|e| e.key).filter(|k| k.starts_with("board-msg-")).collect() };
    // The work counted, not the wall time it took: a 3 s bound failed at 4 to 5 s
    // beside other test runs.
    let others = |rt: &Runtime<App>| -> u64 { rt.state.screens.iter().filter(|s| s.name != SCREEN).map(|s| s.renders).sum() };
    let (r0, k0, o0) = (renders(&rt), keys_now(&rt), others(&rt));
    append(&mut rt, note_event("l999", "The helper is in api/src/money.rs."));
    let (r1, k1, o1) = (renders(&rt), keys_now(&rt), others(&rt));
    // The refresh's two answers (the list, the page): two renders at most.
    assert!(r1 - r0 <= 3, "{} renders for one event", r1 - r0);
    assert!(k0.is_subset(&k1) && k1.contains("board-msg-l999"), "the rows already there stay, the new one is added");
    assert_eq!(o1, o0, "an event of the board renders no other screen");
}

// ── The polish after the first Mac test ──────────────────────────────────

#[test]
fn the_picker_names_a_team_by_its_threads_with_its_summary_state_and_age() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    let t = v["teams"].as_array().unwrap().iter().find(|t| t["id"] == "p-run").unwrap();
    assert_eq!(t["names"], "api-routes + web-page + docs-update", "thread names first");
    assert_eq!(t["summary"], "Orders v2: the API routes, the web page that uses them, and their docs", "the summary whole (the screen wraps it on two lines)");
    assert_eq!((t["state"].as_str(), t["tone"].as_str()), (Some("running"), Some("blue")));
    assert!(t["when"].as_str().unwrap().ends_with("ago") || t["when"] == "just now", "{}", t["when"]);
    assert_eq!(v["side"]["names"], "api-routes + web-page + docs-update", "the closed picker's too");
    // A team with no thread: its sandbox. Past three: "+ n more".
    assert_eq!(model::team_names(&json!({ "sandbox": "api", "threads": [] })), "api");
    assert_eq!(model::team_names(&json!({ "threads": [{ "name": "a" }, { "name": "b" }, { "name": "c" }, { "name": "d" }] })), "a + b + 2 more");
    // Closed until asked; the popup flag follows it.
    assert_eq!((v["picker"]["open"].as_bool(), v["popup"].as_bool()), (Some(false), Some(false)));
}

#[test]
fn the_picker_opens_moves_picks_and_closes_by_key_press_outside_and_reopen() {
    let mut d = data();
    let mut st = State::default();
    show(&mut st, &mut d, json!({ "team": "p-run" }));
    let (v, _) = run(&mut st, &mut d, "board_picker", json!({}));
    assert_eq!((v["popup"].as_bool(), v["picker"]["hl"].as_u64()), (Some(true), Some(3)), "open, the team shown marked (0 is All teams; p-new, p-long, p-run)");
    let (v, _) = run(&mut st, &mut d, "board_key", json!({ "key": "down" }));
    assert_eq!(v["picker"]["hl"], 4);
    let (v, _) = run(&mut st, &mut d, "board_key", json!({ "key": "down" }));
    assert_eq!(v["picker"]["hl"], 4, "stays on the last row");
    let (v, _) = run(&mut st, &mut d, "board_key", json!({ "key": "up" }));
    let (v2, _) = run(&mut st, &mut d, "board_key", json!({ "key": "up" }));
    assert_eq!((v["picker"]["hl"].as_u64(), v2["picker"]["hl"].as_u64()), (Some(3), Some(2)));
    run(&mut st, &mut d, "board_key", json!({ "key": "up" }));
    run(&mut st, &mut d, "board_key", json!({ "key": "up" }));
    let (v, _) = run(&mut st, &mut d, "board_key", json!({ "key": "up" }));
    assert_eq!(v["picker"]["hl"], 0, "stays on the first row");
    // Escape closes the list only.
    let (v, _) = run(&mut st, &mut d, "board_key", json!({ "key": "escape" }));
    assert_eq!((v["popup"].as_bool(), v["team"].as_str()), (Some(false), Some("p-run")));
    // Enter picks the marked row.
    run(&mut st, &mut d, "board_picker", json!({ "open": true }));
    run(&mut st, &mut d, "board_key", json!({ "key": "down" }));
    let (v, _) = run(&mut st, &mut d, "board_key", json!({ "key": "enter" }));
    assert_eq!((v["team"].as_str(), v["popup"].as_bool()), (Some("p-old"), Some(false)));
    // A press outside (the dismiss layer's intent), a pick with the pointer.
    run(&mut st, &mut d, "board_picker", json!({}));
    let (v, _) = run(&mut st, &mut d, "board_picker", json!({ "open": false }));
    assert_eq!(v["popup"], false);
    run(&mut st, &mut d, "board_picker", json!({}));
    let (v, _) = run(&mut st, &mut d, "board_team", json!({ "id": "p-old" }));
    assert_eq!((v["team"].as_str(), v["popup"].as_bool()), (Some("p-old"), Some(false)));
    // Closed with the overlay, it opens closed again.
    run(&mut st, &mut d, "board_picker", json!({}));
    let v = show(&mut st, &mut d, json!({}));
    assert_eq!(v["popup"], false);
    // Keys while closed do nothing; a team sbxw does not list is refused.
    assert!(st.act(&Ctx { data: &d }, &asked("board_key", json!({ "key": "enter" }))).unwrap().is_empty());
    assert!(st.act(&Ctx { data: &d }, &asked("board_team", json!({ "id": "p-nope" }))).is_err());
}

#[test]
fn many_teams_page_in_the_picker() {
    let mut d = data();
    for i in 0..45 {
        d["board_teams"].as_array_mut().unwrap().push(json!({ "id": format!("p-x{i}"), "sandbox": "api", "summary": format!("Team {i}"), "state": "done", "threads": [{ "name": format!("t{i}") }] }));
    }
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    assert_eq!(v["teams"].as_array().unwrap().len(), PICKER_PAGE);
    assert_eq!(v["picker"]["more"], 49 - PICKER_PAGE);
    let (v, _) = run(&mut st, &mut d, "board_picker", json!({ "more": true }));
    assert_eq!(v["teams"].as_array().unwrap().len(), 2 * PICKER_PAGE);
}

fn rows_of(v: &J) -> Vec<J> {
    v["rows"].as_array().unwrap().clone()
}

#[test]
fn the_author_line_names_once_and_groups_one_author_s_messages() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    let rows = rows_of(&v);
    // The lead named otherwise: its name and the role once.
    let dms: Vec<&J> = rows.iter().filter(|r| r["kind"] == "direct_message" && r["is_lead"] == true && r["to"] == "web-page").collect();
    assert_eq!(dms.len(), 2);
    assert_eq!((dms[0]["who"].as_str(), dms[0]["role"].as_str(), dms[0]["to"].as_str()), (Some("orders-planner"), Some("lead"), Some("web-page")));
    // Two messages in a row, same author, same addressee, a minute apart: one author line.
    assert!(dms[0]["cont"].is_null() && dms[1]["cont"] == true, "{:?}", dms.iter().map(|r| &r["cont"]).collect::<Vec<_>>());
    // The reply goes to the lead by its name; the team note to the whole team.
    let reply = rows.iter().find(|r| r["kind"] == "direct_message" && r["who"] == "web-page").unwrap();
    assert_eq!((reply["to"].as_str(), reply["cont"].is_null()), (Some("orders-planner"), true));
    let to_team = rows.iter().find(|r| r["kind"] == "team_note" && r["to"] == "the team").unwrap();
    assert_eq!(to_team["label"], "Decision");
    // No "lead lead": a lead without a name is "lead" with no role chip; one named "... lead" neither.
    assert_eq!(model::author("lead", None), ("lead".into(), "purple", None));
    assert_eq!(model::author("lead", Some("Orders lead")).2, None);
    assert_eq!(model::author("lead", Some("  ")).0, "lead");
    let v = show(&mut st, &mut d, json!({ "team": "p-old" }));
    for r in rows_of(&v).iter().filter(|r| r["is_lead"] == true) {
        assert_eq!((r["who"].as_str(), r["role"].is_null()), (Some("lead"), true));
    }
    // Not grouped: another addressee, another side, more than five minutes, a day apart.
    let ev = |id: &str, at: u64, from: &str, to: &str| json!({ "id": id, "at": at, "kind": "direct_message", "from": from, "to": to, "text": "x", "data": {} });
    let o = model::Opts::default();
    let t = 1_795_000_000_000u64;
    let r = model::rows(&[ev("a", t, "t1", "lead"), ev("b", t + 60_000, "t1", "lead"), ev("c", t + 120_000, "t1", "t2"), ev("d", t + 900_000, "t1", "t2")], &o);
    let cont: Vec<bool> = r.iter().filter(|x| x["type"] != "day").map(|x| x["cont"] == true).collect();
    assert_eq!(cont, [false, true, false, false]);
}

#[test]
fn a_report_is_tinted_by_its_state_and_a_bare_change_of_state_is_one_line() {
    let ev = |id: &str, min: u64, from: &str, state: &str, text: Option<&str>| json!({ "id": id, "at": 1_795_000_000_000u64 + min * 60_000, "kind": "thread_status", "from": from, "to": "lead", "text": text, "data": { "thread": from, "state": state } });
    let o = model::Opts::default();
    let r = model::rows(
        &[
            ev("a", 0, "t1", "done", Some("All in.")),
            ev("b", 1, "t1", "blocked", Some("Waiting on a key.")),
            ev("c", 2, "t1", "failed", Some("The build broke.")),
            ev("d", 3, "t1", "working", Some("Going on.")),
            ev("e", 4, "t2", "working", None),
            ev("f", 5, "t2", "blocked", Some("   ")),
            ev("g", 6, "t2", "working", Some("")),
            ev("h", 7, "t1", "starting", None),
        ],
        &o,
    );
    let r: Vec<&J> = r.iter().filter(|x| x["type"] != "day").collect();
    let tints: Vec<&str> = r[..4].iter().map(|x| x["tint"].as_str().unwrap()).collect();
    assert_eq!(tints, ["green", "amber", "red", ""]);
    assert!(r[..4].iter().all(|x| x["type"] == "status" && x["state"]["word"].is_string()), "the state chip stays");
    // t2's three bare changes: one line, the last state, a count and the trail.
    assert_eq!((r[4]["type"].as_str(), r[4]["count"].as_u64(), r[4]["state"]["word"].as_str()), (Some("transition"), Some(3), Some("working")));
    assert_eq!(r[4]["trail"], "working → blocked → working");
    assert_eq!((r[5]["type"].as_str(), r[5]["count"].as_u64()), (Some("transition"), Some(1)), "another agent's: its own line");
    assert_eq!(r.len(), 6);
}

#[test]
fn drawn_the_author_line_sits_above_its_bubble_and_a_bare_change_has_none() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).unwrap();
    let mut ks = vec![];
    keys(&node, &mut ks);
    let ks: BTreeSet<String> = ks.into_iter().collect();
    let mut st = State::default();
    let mut d = data();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    let (mut seen, mut avatars) = (0, 0);
    for r in rows_of(&v) {
        let id = r["id"].as_str().unwrap_or("");
        match r["type"].as_str().unwrap_or("") {
            "transition" => {
                assert!(!ks.contains(&format!("board-bubble-{id}")), "a bare change of state draws no bubble");
                assert!(ks.contains(&format!("board-msg-{id}")));
            }
            "status" | "note" | "message" | "question" | "card" | "merge" => {
                assert!(ks.contains(&format!("board-bubble-{id}")), "{id}");
                let author = ks.contains(&format!("board-author-{id}"));
                assert_eq!(author, r["cont"].is_null(), "{id}: an author line unless it follows the same author's");
                if let (true, Some((a, _)), Some((b, _))) = (author, rt.presented(&format!("board-author-{id}")), rt.presented(&format!("board-bubble-{id}"))) {
                    assert!(a[1] + a[3] <= b[1] + 0.5, "{id}: the author line above the bubble");
                    seen += 1;
                }
                // Wide, a group on the left starts with its author's avatar,
                // the author line beside it and the bubble under the name;
                // the person's (on the right) and a group's next messages
                // have none.
                let left = r["side"] != "right";
                assert_eq!(ks.contains(&format!("board-avatar-{id}")), author && left, "{id}: an avatar where a group starts on the left only");
                if let (true, Some((p, _)), Some((a, _)), Some((b, _))) = (author && left, rt.presented(&format!("board-avatar-{id}")), rt.presented(&format!("board-author-{id}")), rt.presented(&format!("board-bubble-{id}"))) {
                    assert!(p[0] + p[2] <= a[0] + 0.5 && (b[0] - a[0]).abs() <= 0.5 && (p[1] - a[1]).abs() <= 0.5, "{id}: the avatar {p:?} beside the author line {a:?}, the bubble {b:?} under the name");
                    avatars += 1;
                }
            }
            _ => {}
        }
    }
    assert!(seen >= 3 && avatars >= 2, "{seen} author lines and {avatars} avatars measured");
    // The avatar's letters: the first letter or digit of the name's first
    // two words; a word of one, other scripts as written, no emoji.
    let letters = |rt: &Runtime<App>, id: &str| {
        let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).unwrap();
        let av = crate::test_support::find_by_key(&node, &format!("board-avatar-{id}")).unwrap_or_else(|| panic!("{id}: an avatar"));
        av.children.first().map(|t| t.text.clone()).unwrap_or_default()
    };
    let lead = rows_of(&v).into_iter().find(|r| r["is_lead"] == true && r["cont"].is_null() && r["side"] != "right").unwrap();
    assert_eq!(letters(&rt, lead["id"].as_str().unwrap()), "OP", "orders-planner");
    for (i, (from, want)) in [("frontend", "F"), ("дизайн-система", "дс"), ("🚀-launch", "L"), ("api2-v3_x", "AV")].iter().enumerate() {
        let id = format!("l97{i}");
        let mut e = note_event(&id, "A note.");
        e["from"] = (*from).into();
        e["at"] = (1_795_100_000_000u64 + 1_000_000 * (i as u64 + 1)).into();
        append(&mut rt, e);
        assert_eq!(letters(&rt, &id), *want, "{from}");
    }
    // Narrow (under 760 pt): the author line's dot, no avatar.
    let mut narrow = window(720.0, 480.0);
    open(&mut narrow, json!({ "team": "p-run" }));
    assert!(!narrow.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("board-avatar-"))), "no avatar under 760 pt");
    // Bubbles hug their content: a short one is narrower than the column.
    let short = rows_of(&v).into_iter().find(|r| r["kind"] == "direct_message" && r["who"] == "web-page").unwrap();
    let (b, _) = rt.presented(&format!("board-bubble-{}", short["id"].as_str().unwrap())).unwrap_or(([0.0; 4], 0.0));
    let (c, _) = rt.presented("board-convo").unwrap();
    assert!(b[2] > 0.0 && b[2] < c[2] * 0.8, "{b:?} in {c:?}");
}

#[test]
fn the_done_blocked_and_failed_tints_are_drawn_in_both_themes_with_readable_text() {
    use crate::theme::{color_in, contrast, Mode};
    for m in Mode::ALL {
        for (fill, border) in [("green-tint", "green"), ("amber-tint", "amber"), ("red-tint", "red-border")] {
            let (f, t) = (color_in(m, fill).unwrap(), color_in(m, "text").unwrap());
            assert!(contrast(t, f) >= 4.5, "{m:?}: text on {fill} {}", contrast(t, f));
            assert!(color_in(m, border).is_some());
        }
    }
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    let els = rt.elements();
    let green = crate::theme::hex(crate::theme::color_value("green-tint").unwrap());
    let near = |a: f32, b: f32| (a - b).abs() < 0.002;
    let done = els.iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("board-bubble-"))).filter(|e| near(e.fill.r, green.r) && near(e.fill.g, green.g) && near(e.fill.b, green.b)).count();
    assert!(done >= 2, "the done reports (and the decision) on the green tint: {done}");
}

fn tap(rt: &mut Runtime<App>, key: &str) {
    let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("{key} not drawn"));
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn shown_team(rt: &Runtime<App>) -> String {
    rt.state.feats.data.get(UI).and_then(|v| v["team"].as_str().map(str::to_string)).unwrap_or_default()
}

#[test]
fn drawn_the_picker_list_is_as_wide_as_its_button_or_more_and_fits_the_overlay() {
    for (w, h) in [(1284.0, 816.0), (720.0, 480.0)] {
        let mut rt = window(w, h);
        open(&mut rt, json!({ "team": "p-run" }));
        tap(&mut rt, "board-row-picker");
        let (o, _) = rt.presented("overlay-board").unwrap();
        let (b, _) = rt.presented("board-row-picker").unwrap();
        let (m, _) = rt.presented("board-picker").unwrap_or_else(|| panic!("the list is not open at {w}"));
        assert!(m[2] + 0.5 >= b[2], "at {w}: the list {m:?} narrower than its button {b:?}");
        assert!(m[2] <= 560.5 && m[0] >= o[0] - 0.5 && m[0] + m[2] <= o[0] + o[2] + 0.5, "at {w}: {m:?} in {o:?}");
        if w < 1000.0 {
            assert!(m[2] >= o[2] - 64.0, "at {w}: the list takes the room there is ({m:?} in {o:?})");
        } else {
            assert!(m[2] >= 540.0, "at {w}: wide enough for two lines of summary ({m:?})");
        }
        // Each row: the thread names first, the summary under them.
        let els = rt.elements();
        let row = els.iter().position(|e| e.key.as_deref() == Some("board-row-team-p-run")).unwrap();
        let texts: Vec<(String, f32)> = els.iter().filter(|e| e.text.is_some() && {
            let mut up = e.parent;
            let mut found = false;
            while let Some(j) = up {
                if j == row { found = true; break; }
                up = els[j].parent;
            }
            found
        }).map(|e| (e.text.clone().unwrap(), e.rect[1])).collect();
        assert_eq!(texts[0].0, "api-routes + web-page + docs-update", "{texts:?}");
        let summary = texts.iter().find(|t| t.0.starts_with("Orders v2")).unwrap();
        assert!(summary.1 > texts[0].1, "the summary under the names");
        // A pick closes it and shows that team.
        tap(&mut rt, "board-row-team-p-old");
        assert!(rt.presented("board-picker").is_none());
        assert_eq!(shown_team(&rt), "p-old");
        // A press outside closes it and does nothing else.
        tap(&mut rt, "board-row-picker");
        assert!(rt.presented("board-picker").is_some());
        let (d, _) = rt.presented("board-picker-dismiss").unwrap();
        rt.pointer_down(d[0] + d[2] - 20.0, d[1] + d[3] - 20.0);
        rt.pointer_up(d[0] + d[2] - 20.0, d[1] + d[3] - 20.0);
        settle(&mut rt);
        assert!(rt.presented("board-picker").is_none(), "light dismiss at {w}");
        assert_eq!(shown_team(&rt), "p-old");
    }
}

#[test]
fn the_picker_answers_up_down_and_enter() {
    use rune::{Key, KeyEvent, Mods};
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    tap(&mut rt, "board-row-picker");
    let focused = rt.elements().iter().find(|e| e.focused).and_then(|e| e.key.clone());
    assert_eq!(focused.as_deref(), Some("board-row-team-p-run"), "the keyboard on the team shown");
    for k in [Key::Down, Key::Down, Key::Up, Key::Down, Key::Enter] {
        rt.key(KeyEvent { key: k, mods: Mods::default() });
        settle(&mut rt);
    }
    assert!(rt.presented("board-picker").is_none(), "Enter picks and closes");
    assert_eq!(shown_team(&rt), "p-old", "All teams, p-new, p-long, p-run, p-old: down from p-run stops at p-old");
}

#[test]
fn escape_closes_the_picker_list_first_and_the_board_on_the_second_press() {
    use rune::{Key, KeyEvent, Mods};
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    tap(&mut rt, "board-row-picker");
    assert!(rt.presented("board-picker").is_some(), "the list is open");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    assert!(rt.presented("board-picker").is_none(), "Escape closes the list");
    assert!(rt.presented("overlay-board").is_some(), "the Board stays");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    assert!(rt.presented("overlay-board").is_none(), "a second Escape closes the Board");
}

/// The widest of the conversation's bubbles, drawn, follows the column.
#[test]
fn bubbles_are_as_wide_as_the_column_allows_and_never_leave_it() {
    let prose = "The route handlers are split from the validation layer, so each endpoint reads its input once and returns a typed error the page can show. ".repeat(12);
    for (w, h, team) in [(2000.0, 1000.0, "all"), (2000.0, 1000.0, "p-run"), (1284.0, 816.0, "p-run"), (760.0, 600.0, "p-run"), (420.0, 700.0, "p-run")] {
        let mut rt = window(w, h);
        if w < 700.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        open(&mut rt, json!({ "team": team }));
        append(&mut rt, note_event("l990", &prose));
        let (p, _) = rt.presented("overlay-board").unwrap();
        let (c, _) = rt.presented("board-convo").unwrap();
        let conv = model::conv_w(p[2]);
        let max = model::bubble_max(conv, p[2]);
        let widest = rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("board-bubble-"))).map(|e| e.rect[2]).fold(0.0, f32::max);
        assert!((widest - max).abs() <= 1.0, "{team} at {w}: widest bubble {widest}, rule {max} (overlay {}, column {})", p[2], c[2]);
        assert!(widest <= c[2] + 0.5, "{team} at {w}: a bubble of {widest} in a column of {}", c[2]);
        if p[2] >= 760.0 {
            assert!(max >= model::BUBBLE_MIN.min(conv - 24.0) && max <= model::BUBBLE_CAP);
        } else {
            assert!(max <= model::BUBBLE_MIN);
        }
    }
}

// ── The fold holds the page (A6) ─────────────────────────────────────────

/// Where the pressed bubble and every row above it are drawn, in the window.
fn rows_at(rt: &Runtime<App>, id: &str) -> (Option<[f32; 4]>, Vec<(String, f32)>) {
    let b = rt.presented(&format!("board-bubble-{id}")).map(|(r, _)| r);
    let (c, _) = rt.presented("board-convo").unwrap();
    let above: Vec<(String, f32)> = rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key.clone().map(|k| (k, e.rect)))
        .filter(|(k, _)| k.starts_with("board-msg-") || k.starts_with("board-author-"))
        .filter(|(_, r)| b.is_some_and(|b| r[1] + r[3] <= b[1] + 0.5) && r[1] + r[3] > c[1] && r[1] < c[1] + c[3])
        .map(|(k, r)| (k, r[1]))
        .collect();
    (b, above)
}

/// Presses `key` and checks the fold rule: the bubble's top edge and every
/// row above it stay where they were (within 1 pt) on every frame, its
/// width is the same. Returns what moved.
/// Scrolls with the wheel until `key` is wholly in the conversation's view,
/// as a person reaches a control before pressing it.
fn reach(rt: &mut Runtime<App>, key: &str) {
    let (c, _) = rt.presented("board-convo").unwrap();
    for _ in 0..80 {
        let Some((r, _)) = rt.presented(key) else { return };
        let dy = if r[1] < c[1] { 30.0 } else if r[1] + r[3] > c[1] + c[3] { -30.0 } else { return };
        rt.wheel(c[0] + c[2] / 2.0, c[1] + c[3] / 2.0, dy);
        settle(rt);
    }
}

fn press_holds(rt: &mut Runtime<App>, key: &str, id: &str, folding: bool) -> Vec<String> {
    reach(rt, key);
    let (b0, above0) = rows_at(rt, id);
    let b0 = b0.unwrap_or_else(|| panic!("{id} not drawn"));
    let (c, _) = rt.presented("board-convo").unwrap();
    if folding && b0[1] < c[1] - 0.5 {
        // Its top above the view: folding brings it back into the view
        // (Action::ScrollIntoView) instead of holding it out of sight.
        tap(rt, key);
        let (b, _) = rt.presented(&format!("board-bubble-{id}")).unwrap();
        return if b[1] >= c[1] - 0.5 && b[1] < c[1] + c[3] { vec![] } else { vec![format!("{key}: folded from above the view, its top {b:?} is not in {c:?}")] };
    }
    let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("{key} not drawn"));
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    // Folded at the very end of the conversation: nothing under the view
    // fills what the fold removes, so the view's offset is clamped and the
    // rows come down together by that much (the control stays under the
    // pointer). Anywhere else the bubble's top holds.
    let at_end = folding && rt.presented("board-rows").is_some_and(|(rows, _)| (rows[1] + rows[3] - (c[1] + c[3])).abs() < 1.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let mut bad = vec![];
    for f in 0..24 {
        rt.frame(0.025);
        rt.update(|s, tx| {
            s.poll(0.0, tx);
        });
        let (b, above) = rows_at(rt, id);
        let Some(b) = b else { bad.push(format!("frame {f}: the bubble is gone")); continue };
        if at_end {
            // One rigid shift: the bubble and every row above move by the same amount, its top stays in view.
            let d = b[1] - b0[1];
            if d < -1.0 || b[1] < c[1] - 0.5 {
                bad.push(format!("frame {f}: {key} at the end: the top went {} -> {} (view {c:?})", b0[1], b[1]));
            }
            for (k, y0) in &above0 {
                if let Some((_, y1)) = above.iter().find(|(k1, _)| k1 == k) {
                    if (y1 - y0 - d).abs() > 1.0 {
                        bad.push(format!("frame {f}: {key} at the end: {k} moved {} while the bubble moved {d}", y1 - y0));
                    }
                }
            }
            continue;
        }
        if (b[1] - b0[1]).abs() > 1.0 {
            bad.push(format!("frame {f}: {key}: the bubble's top moved {} -> {}", b0[1], b[1]));
        }
        if (b[2] - b0[2]).abs() > 1.0 {
            bad.push(format!("frame {f}: {key}: the bubble's width changed {} -> {}", b0[2], b[2]));
        }
        for (k, y0) in &above0 {
            if let Some((_, y1)) = above.iter().find(|(k1, _)| k1 == k) {
                if (y1 - y0).abs() > 1.0 {
                    bad.push(format!("frame {f}: {key}: {k} above moved {y0} -> {y1}"));
                }
            }
        }
    }
    bad.dedup();
    bad
}

fn long_note(id: &str, at: u64) -> J {
    let text = "The handler reads its input once, checks it against the schema, and returns a typed error the page can show without parsing a message. ".repeat(14);
    let mut e = note_event(id, &text);
    e["at"] = at.into();
    e
}

#[test]
fn show_more_and_show_less_keep_the_bubble_and_the_rows_above_in_place() {
    for (w, h) in [(1284.0, 816.0), (720.0, 480.0)] {
        let mut rt = window(w, h);
        if w < 760.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        open(&mut rt, json!({ "team": "p-run" }));
        append(&mut rt, long_note("l980", 1_795_100_000_000));
        // At the end of a conversation longer than the window (the view
        // follows its end): the newest bubble folded.
        let mut bad = press_holds(&mut rt, "board-fold-l980", "l980", false);
        settle(&mut rt);
        bad.extend(press_holds(&mut rt, "board-fold-l980", "l980", true));
        settle(&mut rt);
        // In the middle: rows after it, the view scrolled so it shows.
        for i in 0..6 {
            append(&mut rt, note_event(&format!("l98{}", i + 1), "A short note after the long one."));
        }
        let (c, _) = rt.presented("board-convo").unwrap();
        for _ in 0..40 {
            let Some((b, _)) = rt.presented("board-fold-l980") else { break };
            if b[1] > c[1] + c[3] * 0.35 {
                break;
            }
            rt.wheel(c[0] + c[2] / 2.0, c[1] + c[3] / 2.0, 40.0);
            settle(&mut rt);
        }
        for _ in 0..40 {
            let Some((b, _)) = rt.presented("board-fold-l980") else { break };
            if b[1] < c[1] + c[3] * 0.7 {
                break;
            }
            rt.wheel(c[0] + c[2] / 2.0, c[1] + c[3] / 2.0, -40.0);
            settle(&mut rt);
        }
        bad.extend(press_holds(&mut rt, "board-fold-l980", "l980", false));
        settle(&mut rt);
        // Show less: the bubble's top is in view after. An open bubble whose
        // top is above the view comes back into it (Action::ScrollIntoView); one in
        // view holds.
        bad.extend(press_holds(&mut rt, "board-fold-l980", "l980", true));
        settle(&mut rt);
        let (b, _) = rt.presented("board-bubble-l980").unwrap();
        assert!(b[1] >= c[1] - 0.5 && b[1] < c[1] + c[3], "at {w}: after Show less the bubble's top is in view: {b:?} in {c:?}");
        assert!(bad.is_empty(), "at {w}:\n{}", bad.join("\n"));
    }
}

#[test]
fn show_less_from_the_end_of_a_tall_bubble_brings_its_top_into_view() {
    let mut rt = window(720.0, 480.0);
    rt.update(|s, _| s.toggle_sidebar());
    settle(&mut rt);
    open(&mut rt, json!({ "team": "p-run" }));
    append(&mut rt, long_note("l980", 1_795_100_000_000));
    tap(&mut rt, "board-fold-l980");
    let (c, _) = rt.presented("board-convo").unwrap();
    // Down to its end: its Show less in view, its top above the view.
    for _ in 0..60 {
        if rt.presented("board-fold-l980").is_some_and(|(f, _)| f[1] + f[3] <= c[1] + c[3] && f[1] >= c[1]) && rt.presented("board-bubble-l980").is_some_and(|(b, _)| b[1] < c[1]) {
            break;
        }
        rt.wheel(c[0] + c[2] / 2.0, c[1] + c[3] / 2.0, -30.0);
        settle(&mut rt);
    }
    let (b, _) = rt.presented("board-bubble-l980").unwrap();
    assert!(b[1] < c[1], "the open bubble's top is above the view: {b:?} in {c:?}");
    tap(&mut rt, "board-fold-l980");
    let (b, _) = rt.presented("board-bubble-l980").unwrap();
    assert!(b[1] >= c[1] - 0.5 && b[1] < c[1] + c[3], "after Show less its top is in view: {b:?} in {c:?}");
}

#[test]
fn scrolling_to_a_key_not_drawn_does_nothing() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    settle(&mut rt);
    settle(&mut rt);
    let (c0, _) = rt.presented("board-convo").unwrap();
    let before: Vec<(Option<String>, [f32; 4])> = rt.elements().into_iter().map(|e| (e.key, e.rect)).collect();
    let focus0 = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
    // Opened then folded: a fold key with no bubble drawn asks to scroll to "board-bubble-nowhere".
    for _ in 0..2 {
        intent(&mut rt, "board_expand", json!({ "id": "nowhere" }));
    }
    let after: Vec<(Option<String>, [f32; 4])> = rt.elements().into_iter().map(|e| (e.key, e.rect)).collect();
    assert_eq!(before.len(), after.len());
    for ((ka, a), (kb, b)) in before.iter().zip(&after) {
        assert!(ka == kb && (0..4).all(|i| (a[i] - b[i]).abs() < 0.5), "nothing moved: {ka:?} {a:?} -> {kb:?} {b:?}");
    }
    assert_eq!(rt.presented("board-convo").unwrap().0, c0);
    assert_eq!(rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key), focus0, "the keyboard focus stays");
}

// ── One column: the summary (A2 to A5) ───────────────────────────────────

fn ui_now(rt: &Runtime<App>) -> J {
    rt.state.feats.data.get(UI).cloned().unwrap_or(J::Null)
}

#[test]
fn a_counter_applies_its_filter_and_shows_it_applied() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    // (The questions counter needs a request waiting in Requests: the window
    // fixture has none; its count is tested in notes_stand_pinned_...)
    assert!(rt.presented("board-count-questions").is_none(), "no counter for nothing waiting");
    for (counter, group) in [("board-count-decisions", "notes"), ("board-count-warnings", "notes"), ("board-count-commits", "commits")] {
        tap(&mut rt, counter);
        assert_eq!(ui_now(&rt)["group"], group, "{counter}");
        let el = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(counter)).unwrap();
        assert!(el.item_selected, "{counter} shows its filter applied");
        // Pressed again: every kind.
        tap(&mut rt, counter);
        assert_eq!(ui_now(&rt)["group"], "all", "{counter} again");
    }
}

#[test]
fn a_thread_chip_filters_the_conversation_and_its_links_keep_their_intents() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    tap(&mut rt, "board-thread-web-page");
    assert_eq!(ui_now(&rt)["thread"], "web-page");
    assert!(rt.elements().into_iter().find(|e| e.key.as_deref() == Some("board-thread-web-page")).unwrap().item_selected);
    tap(&mut rt, "board-thread-web-page");
    assert_eq!(ui_now(&rt)["thread"], "", "pressed again: every thread");
    tap(&mut rt, "board-thread-lead");
    assert_eq!(ui_now(&rt)["thread"], "lead");
    // The chip's links and the summary's buttons: the same intents as before.
    let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).unwrap();
    let mut ks = vec![];
    keys(&node, &mut ks);
    for k in ["board-term-web-page", "board-plan", "board-threads", "board-worktrees", "board-summary-details"] {
        assert!(ks.iter().any(|x| x == k), "{k} drawn");
    }
    let mut d = data();
    let mut st = State::default();
    show(&mut st, &mut d, json!({ "team": "p-run" }));
    let out = st.act(&Ctx { data: &d }, &asked("board_open", json!({ "what": "terminal", "thread": "web-page" }))).unwrap();
    assert!(out.iter().any(|a| matches!(a, Action::Intent { name, args } if name == "open_terminal" && args["thread"] == "web-page")));
}

#[test]
fn no_decision_or_warning_is_drawn_twice() {
    for (w, h) in [(1284.0, 816.0), (420.0, 700.0)] {
        let mut rt = window(w, h);
        if w < 700.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        open(&mut rt, json!({ "team": "p-run" }));
        tap(&mut rt, "board-group-notes");
        let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        let fx = fx();
        for n in fx["daemon"]["board_timelines"]["p-run"]["standing"].as_array().unwrap() {
            let t = n["text"].as_str().unwrap();
            let head: String = t.chars().take(30).collect();
            let n = texts.iter().filter(|x| x.contains(&head)).count();
            assert_eq!(n, 1, "at {w}: {head:?} drawn {n} times");
        }
        // Each standing one is marked where it is.
        assert!(rt.presented("board-standing-b8").is_some() && rt.presented("board-standing-b7").is_some() && rt.presented("board-standing-l26").is_some());
    }
}

#[test]
fn commits_take_the_full_width_and_a_diff_opens_in_place() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    tap(&mut rt, "board-count-commits");
    let (o, _) = rt.presented("overlay-board").unwrap();
    let (l, _) = rt.presented("board-commits").unwrap();
    assert!(l[2] >= o[2] - 40.0, "the commits use the overlay's width: {l:?} in {o:?}");
    assert!(rt.presented("board-lanes").is_some(), "the lane graph on top");
    let hash = rt.elements().into_iter().filter_map(|e| e.key).find(|k| k.starts_with("board-side-commit-")).unwrap();
    tap(&mut rt, &hash);
    let file = rt.elements().into_iter().filter_map(|e| e.key).find(|k| k.starts_with("board-file-")).expect("its files");
    let (r0, _) = rt.presented(&hash).unwrap();
    tap(&mut rt, &file);
    let diff = file.replacen("board-file-", "board-diff-", 1);
    let (d, _) = rt.presented(&diff).expect("the diff in place");
    assert!(d[2] >= o[2] - 120.0, "the diff at the width: {d:?}");
    let (r1, _) = rt.presented(&hash).unwrap();
    assert!((r1[1] - r0[1]).abs() <= 1.0, "the commit's row stays where it was: {r0:?} -> {r1:?}");
}

#[test]
fn the_other_folds_hold_the_rows_above() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    // A thread's commits (a row, not a bubble) in the conversation.
    let g = rows_of(&ui_now(&rt)).into_iter().rev().find(|r| r["type"] == "commits" && r["count"].as_u64() > Some(1)).unwrap();
    let key = format!("board-msg-{}", g["id"].as_str().unwrap());
    reach(&mut rt, &key);
    let above = |rt: &Runtime<App>, y: f32| -> Vec<(String, f32)> {
        let (c, _) = rt.presented("board-convo").unwrap();
        rt.elements().into_iter().filter_map(|e| e.key.map(|k| (k, e.rect))).filter(|(k, r)| k.starts_with("board-msg-") && r[1] + r[3] <= y + 0.5 && r[1] > c[1]).map(|(k, r)| (k, r[1])).collect()
    };
    let (r0, _) = rt.presented(&key).unwrap();
    let a0 = above(&rt, r0[1]);
    tap(&mut rt, &key);
    let (r1, _) = rt.presented(&key).unwrap();
    assert!((r1[1] - r0[1]).abs() <= 1.0, "a commit group opening holds its row: {r0:?} -> {r1:?}");
    let a1 = above(&rt, r1[1]);
    for (k, y) in &a0 {
        if let Some((_, y1)) = a1.iter().find(|(k1, _)| k1 == k) {
            assert!((y1 - y).abs() <= 1.0, "{k} above moved {y} -> {y1}");
        }
    }
    // The summary's details: the summary's top and the filters do not move up.
    let (s0, _) = rt.presented("board-summary").unwrap();
    tap(&mut rt, "board-summary-details");
    let (s1, _) = rt.presented("board-summary").unwrap();
    assert!((s1[1] - s0[1]).abs() <= 1.0 && (s1[2] - s0[2]).abs() <= 1.0, "{s0:?} -> {s1:?}");
    assert!(rt.presented("board-detail-api-routes").is_some(), "the worktree and model in place");
}

#[test]
fn a_long_text_folds_by_the_width_drawn_now() {
    // 500 characters: open at 2000 pt (5 lines), folded at 420 pt (9 lines).
    let t = "word ".repeat(100).trim_end().to_string();
    for (w, h, folded) in [(2000.0, 1000.0, false), (420.0, 700.0, true)] {
        let mut rt = window(w, h);
        if w < 700.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        open(&mut rt, json!({ "team": "p-run" }));
        append(&mut rt, note_event("l970", &t));
        assert_eq!(rt.presented("board-fold-l970").is_some(), folded, "at {w}");
    }
}

/// The window on the fixture with p-run's team given eight threads (a file
/// of its own under the system's temporary folder).
fn eight_threads(w: f32, h: f32) -> Runtime<App> {
    let mut f = fx();
    const STATES: [&str; 4] = ["working", "done", "blocked", "working"];
    let names = ["api-routes", "web-page", "docs-update", "payments-v2", "search-index", "auth-refresh", "mobile-layout", "release-notes"];
    let threads: Vec<J> = names.iter().enumerate().map(|(i, n)| json!({ "name": n, "state": STATES[i % 4], "model": "claude-sonnet-5-5" })).collect();
    f["daemon"]["board_timelines"]["p-run"]["team"]["threads"] = J::Array(threads.clone());
    for t in f["daemon"]["board_teams"].as_array_mut().unwrap() {
        if t["id"] == "p-run" {
            t["threads"] = J::Array(threads.clone());
        }
    }
    let path = std::env::temp_dir().join(format!("sbxw-board-eight-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string(&f).unwrap()).unwrap();
    let a = App::new(Args { fixture: Some(path.to_string_lossy().into_owned()), ..Args::default() });
    let mut rt = Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
    settle(&mut rt);
    let _ = std::fs::remove_file(&path);
    rt
}

#[test]
fn eight_threads_keep_the_summary_to_two_rows() {
    for (w, h, rows) in [(1284.0, 816.0, 2), (760.0, 600.0, 3)] {
        let mut rt = eight_threads(w, h);
        open(&mut rt, json!({ "team": "p-run" }));
        // (The view state outlives a window in a test thread: Details closed, every thread.)
        if rt.presented("board-summary-more").is_some() {
            tap(&mut rt, "board-summary-details");
        }
        if ui_now(&rt)["thread"] != "" {
            let k = format!("board-thread-{}", ui_now(&rt)["thread"].as_str().unwrap());
            tap(&mut rt, &k);
        }
        let (sm, _) = rt.presented("board-summary").unwrap();
        // The plan's numbers (p-run has them) are a line of their own.
        assert!(rt.presented("board-summary-numbers").is_some(), "at {w}: the plan's numbers");
        let rows = rows + 1;
        // A row of chips or counters is 24 pt and 8 pt apart; a hairline and
        // 8 pt above and below.
        let max_h = 18.0 + rows as f32 * 24.0 + (rows - 1) as f32 * 8.0 + 4.0;
        assert!(sm[3] <= max_h, "at {w}: the summary is {} tall (at most {rows} rows: {max_h})", sm[3]);
        let chips = rt.elements().into_iter().filter_map(|e| e.key).filter(|k| k.starts_with("board-chip-") && k != "board-chip-lead" && k != "board-chip-more").count();
        assert!(chips >= 2 && chips < 8, "at {w}: {chips} chips shown");
        assert!(rt.presented("board-chip-more").is_some(), "the rest behind +n");
        // +n opens Details, where every thread is listed and pressable.
        tap(&mut rt, "board-chip-more");
        tap(&mut rt, "board-detail-thread-release-notes");
        assert_eq!(ui_now(&rt)["thread"], "release-notes");
        assert!(rt.presented("board-chip-release-notes").is_some(), "a selected thread's chip is always shown");
    }
}

#[test]
fn the_picker_lists_live_teams_first_then_finished_under_a_heading_and_no_needless_tooltip() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    tap(&mut rt, "board-row-picker");
    let y = |k: &str| rt.presented(k).unwrap_or_else(|| panic!("{k}")).0[1];
    let order = ["board-row-team-all", "board-row-team-p-new", "board-row-team-p-long", "board-row-team-p-run", "board-picker-finished", "board-row-team-p-old"];
    for w in order.windows(2) {
        assert!(y(w[0]) < y(w[1]), "{} above {}", w[0], w[1]);
    }
    // A row whose summary is shown whole has no tooltip; the All teams row neither.
    let els = rt.elements();
    let help = |k: &str| els.iter().find(|e| e.key.as_deref() == Some(k)).and_then(|e| e.help.clone());
    assert_eq!(help("board-row-team-all"), None);
    assert_eq!(help("board-row-team-p-run"), None, "Orders v2's summary fits its two lines");
}

// ── The render budget: real-sized data (BOARD.md, "Render budget") ───────

/// A small deterministic generator (no crate): the same fixture every run.
struct Gen(u64);
impl Gen {
    fn n(&mut self, m: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % m.max(1)
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.n(v.len() as u64) as usize]
    }
}

const WORDS: &[&str] = &["the", "route", "page", "handler", "test", "review", "branch", "merge", "order", "table", "field", "change", "before", "after", "check", "shared", "helper", "screen", "width", "fold", "event", "thread", "lead", "commit", "status", "config", "value", "list", "filter", "search"];

/// Invented prose with numbered lists, cut at the cap (2000 characters).
fn prose(g: &mut Gen, cap: usize) -> String {
    let mut s = String::new();
    let mut item = 0;
    while s.chars().count() < cap {
        if g.n(4) == 0 {
            item += 1;
            s.push_str(&format!("\n{item}. "));
        } else if g.n(9) == 0 {
            s.push_str("\n\n");
            item = 0;
        }
        let n = 6 + g.n(14);
        let words: Vec<&str> = (0..n).map(|_| g.pick(WORDS)).collect();
        s.push_str(&words.join(" "));
        s.push_str(". ");
    }
    s.chars().take(cap).collect()
}

/// Invented technical text: paths, hashes, a 200-character unbroken run, code.
fn tech(g: &mut Gen, cap: usize) -> String {
    let mut s = String::new();
    while s.chars().count() < cap {
        match g.n(5) {
            0 => s.push_str(&format!("See src/feature_area_{}/module_{}/handler_for_the_{}_route.rs:{} ", g.n(40), g.n(90), g.pick(WORDS), g.n(900))),
            1 => s.push_str(&format!("commit {:016x}{:016x}{:08x} ", g.n(u64::MAX), g.n(u64::MAX), g.n(u32::MAX as u64))),
            2 => {
                let run: String = (0..200).map(|i| (b'a' + ((i * 7 + g.n(26) as usize) % 26) as u8) as char).collect();
                s.push_str(&run);
                s.push(' ');
            }
            3 => s.push_str(&format!("\n```\nfn check_{}(x: &str) -> Result<(), String> {{ Ok(()) }}\n```\n", g.pick(WORDS))),
            _ => s.push_str(&format!("{} {} {} the {} ", g.pick(WORDS), g.pick(WORDS), g.pick(WORDS), g.pick(WORDS))),
        }
    }
    s.chars().take(cap).collect()
}

/// One team's events, newest first (as the daemon sends them): direct
/// messages both ways, notes, status reports, commit rows, texts at the cap.
fn real_events(g: &mut Gen, team: usize, threads: &[String], n: usize, t0: u64) -> Vec<J> {
    let mut out = vec![];
    for i in 0..n {
        let at = t0 + i as u64 * 47_000;
        let t = threads[i % threads.len()].clone();
        let text = |g: &mut Gen| if g.n(2) == 0 { prose(g, 2000) } else { tech(g, 2000) };
        let id = format!("e{team}-{i}");
        let e = match i % 8 {
            0 | 1 => json!({ "id": id, "at": at, "kind": "direct_message", "group": "messages", "from": "lead", "to": t, "text": text(g), "data": {} }),
            2 | 3 => json!({ "id": id, "at": at, "kind": "direct_message", "group": "messages", "from": t, "to": "lead", "text": text(g), "data": {} }),
            4 => json!({ "id": format!("b{team}-{i}"), "at": at, "kind": if g.n(2) == 0 { "board_decision" } else { "board_warning" }, "group": "notes", "from": t, "text": text(g), "data": { "files": [format!("src/area_{}/a_rather_long_file_name_for_wrapping_{}.rs", g.n(9), g.n(99))] } }),
            5 => json!({ "id": id, "at": at, "kind": "team_note", "group": "notes", "from": t, "to": "team", "text": text(g), "data": { "kind": "info" } }),
            6 => json!({ "id": id, "at": at, "kind": "thread_status", "group": "status", "from": t, "to": "lead", "text": text(g), "data": { "thread": t, "state": if g.n(3) == 0 { "blocked" } else { "working" } } }),
            _ => {
                let h = format!("{:016x}{:016x}{:08x}", g.n(u64::MAX), g.n(u64::MAX), g.n(u32::MAX as u64));
                json!({ "id": format!("c{h}"), "at": at, "kind": "commit", "group": "commits", "from": t, "text": format!("{}: {}", t, prose(g, 70)), "data": { "hash": h, "short": &h[..7], "added": g.n(200), "removed": g.n(60), "files": 1 + g.n(9), "thread": t, "merged": false } })
            }
        };
        out.push(e);
    }
    out.reverse();
    out
}

/// The person's data, shaped: 25 teams of today with 600 events between
/// them, and one team of 500 events (`p-huge`). Invented content only.
fn real(d: &mut J) {
    let mut g = Gen(7);
    let t0 = 1_795_000_000_000u64;
    let mut teams = vec![];
    let mut add = |d: &mut J, id: String, sandbox: String, threads: Vec<String>, n: usize, g: &mut Gen, k: usize| {
        let th: Vec<J> = threads.iter().map(|t| json!({ "name": t, "state": "working" })).collect();
        let team = json!({ "id": id, "sandbox": sandbox, "summary": format!("Team {k}: {}", prose(g, 90)), "state": "running", "variant": "split", "lead": format!("lead-of-{k}"), "threads": th, "last_ms": t0 + 30_000_000 + k as u64 });
        let events = real_events(g, k, &threads, n, t0 + k as u64 * 1000);
        let standing: Vec<J> = events.iter().filter(|e| e["group"] == "notes" && e["kind"] != "team_note").take(4).map(|e| json!({ "id": e["id"], "kind": if e["kind"] == "board_warning" { "warning" } else { "decision" }, "text": e["text"], "by": e["from"] })).collect();
        d["board_timelines"][id.as_str()] = json!({ "team": team, "events": events, "standing": standing, "commits": { "available": true, "list": [], "totals": [] } });
        teams.push(team);
    };
    add(d, "p-huge".into(), "web-app".into(), (1..=6).map(|i| format!("huge-thread-{i}")).collect(), 500, &mut g, 0);
    for k in 1..=25 {
        add(d, format!("p-real-{k}"), if k % 2 == 0 { "web-app".into() } else { "docs".into() }, (1..=3).map(|i| format!("t{k}-part-{i}")).collect(), 24, &mut g, k);
    }
    let list = d["board_teams"].as_array_mut().unwrap();
    for (i, t) in teams.into_iter().enumerate() {
        list.insert(i, t);
    }
}

/// The board screen alone, with the interrupts each render counts.
fn board_host() -> crate::luau::LuauHost {
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load(SCREEN, include_str!("../../../screens/board.luau")).unwrap();
    h
}

/// Renders `v` (a `board_ui`) at `w` pt wide; the interrupts it took.
fn cost(h: &crate::luau::LuauHost, v: &J, w: f32) -> Result<u64, String> {
    let d = json!({ "board_ui": v, "app": { "overlay": { "screen": "board", "w": w, "h": 816 } } });
    h.render(&d).map(|_| h.interrupts_used())
}

/// The view after each input the person makes, at overlay width `w` (the
/// model's `ow`), and the screen's cost of drawing it.
fn costs_of(team: &str, w: f32) -> Vec<(String, Result<u64, String>)> {
    let mut d = data();
    real(&mut d);
    d["app"]["overlay"]["w"] = w.into();
    let h = board_host();
    let mut st = State::default();
    let mut out = vec![];
    let v = show(&mut st, &mut d, json!({ "team": team }));
    out.push(("open".to_string(), cost(&h, &v, w)));
    for g in ["notes", "questions", "messages", "commits", "status", "all"] {
        let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "group": g }));
        out.push((format!("filter {g}"), cost(&h, &v, w)));
    }
    if team != "all" {
        let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "group": "notes" }));
        out.push(("counter decisions".to_string(), cost(&h, &v, w)));
        let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "group": "all" }));
        out.push(("counter again".to_string(), cost(&h, &v, w)));
    }
    // Show more on the newest long text drawn.
    let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "group": "all" }));
    if let Some(k) = v["rows"].as_array().unwrap().iter().rev().find_map(|r| r["fold"]["key"].as_str()) {
        let (v, _) = run(&mut st, &mut d, "board_expand", json!({ "id": k }));
        out.push(("show more".to_string(), cost(&h, &v, w)));
    }
    let (v, _) = run(&mut st, &mut d, "board_picker", json!({}));
    out.push(("picker open".to_string(), cost(&h, &v, w)));
    let (_, _) = run(&mut st, &mut d, "board_picker", json!({ "open": false }));
    let (v, _) = run(&mut st, &mut d, "board_more", json!({}));
    out.push(("show earlier".to_string(), cost(&h, &v, w)));
    let (v, _) = run(&mut st, &mut d, "board_more", json!({}));
    out.push(("show earlier twice".to_string(), cost(&h, &v, w)));
    for (i, s) in ["t", "th", "the"].iter().enumerate() {
        let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "text": s }));
        out.push((format!("search keystroke {}", i + 1), cost(&h, &v, w)));
    }
    out
}

#[test]
#[ignore = "a measure: cargo test board_render_costs -- --ignored --nocapture"]
fn board_render_costs() {
    for team in ["all", "p-huge"] {
        for w in [1284.0, 2000.0, 760.0, 420.0] {
            for (what, c) in costs_of(team, w) {
                println!("{team:7} {w:5} {what:24} {c:?}");
            }
        }
    }
}

/// The guard: on the person's sizes of data (25 teams and 600 events; one
/// team of 500; texts at the 2000-character cap, prose and paths), every
/// input renders with no screen error, and at 1284 and 2000 pt it takes under
/// half the instruction budget.
#[test]
fn real_sized_data_renders_in_every_filter_under_half_the_budget() {
    let half = crate::luau::Limits::default().interrupts / 2;
    let mut worst = 0;
    for team in ["all", "p-huge"] {
        for w in [1284.0, 2000.0, 760.0, 420.0] {
            for (what, c) in costs_of(team, w) {
                let n = c.unwrap_or_else(|e| panic!("{team} at {w} pt, {what}: {e}"));
                if w >= 1284.0 {
                    assert!(n < half, "{team} at {w} pt, {what}: {n} interrupts, over half the budget ({half})");
                }
                worst = worst.max(n);
            }
        }
    }
    println!("the worst render: {worst} interrupts");
}

/// The screen's fold (board.luau: one comparison and `head` from the
/// model's `drawing`) and the model's agree, at every width a bubble takes.
#[test]
fn the_screen_folds_and_cuts_as_the_model_does_at_every_width() {
    let mut g = Gen(11);
    let mut texts: Vec<String> = (0..12).map(|i| if i % 2 == 0 { prose(&mut g, 300 + i * 150) } else { tech(&mut g, 300 + i * 150) }).collect();
    texts.push("a\n\n".repeat(6));
    texts.push(format!("{}\n{}", "word ".repeat(40), "é".repeat(900)));
    texts.push(format!("  {}   \n\n\n", "x".repeat(1200)));
    let h = board_host();
    for w in [420.0, 560.0, 760.0, 1000.0, 1284.0, 2000.0] {
        let conv = model::conv_w(w);
        let c = model::chars_per_line(model::bubble_max(conv, w));
        for (i, t) in texts.iter().enumerate() {
            let mut ev = json!({ "id": format!("x{i}"), "at": 1_795_000_000_000u64, "kind": "direct_message", "from": "lead", "to": "t1", "text": t, "data": {} });
            model::prepare(&mut ev);
            let row = model::row(&ev, &model::Opts::default());
            let drawn = row["text"].as_str().unwrap().to_string();
            let folds = model::drawn_lines_at(&drawn, c) > model::FOLD_DRAWN;
            let want = if folds { model::head(&drawn, c) } else { drawn.clone() };
            let v = json!({ "rows": [row], "group": "all", "teams": [], "picker": {} });
            let d = json!({ "board_ui": v, "app": { "overlay": { "screen": "board", "w": w, "h": 816 } } });
            let n = h.render(&d).unwrap();
            let mut all = vec![];
            fn walk<'a>(n: &'a crate::luau::Node, out: &mut Vec<&'a crate::luau::Node>) {
                out.push(n);
                n.children.iter().for_each(|c| walk(c, out));
            }
            walk(&n, &mut all);
            let got = all.iter().find(|x| x.text == want).map(|x| x.text.clone());
            assert_eq!(got.as_deref(), Some(want.as_str()), "text {i} at {w} pt ({c} a line): the screen drew another cut");
            let more = all.iter().any(|x| x.key.as_deref() == Some(&format!("board-fold-x{i}")));
            assert_eq!(more, folds, "text {i} at {w} pt: Show more drawn {more}, the model folds {folds}");
        }
    }
}

/// Show earlier, again and again, on the 500-event team: every page renders
/// (the instructions and the elements stay within the screen's limits).
#[test]
fn show_earlier_to_the_first_event_stays_within_the_screen_s_limits() {
    let mut d = data();
    real(&mut d);
    d["app"]["overlay"]["w"] = 1284.0.into();
    let h = board_host();
    let mut st = State::default();
    let mut v = show(&mut st, &mut d, json!({ "team": "p-huge" }));
    let mut pages = 1;
    while v["older"] == true && v["capped"] != true && pages < 12 {
        v = run(&mut st, &mut d, "board_more", json!({})).0;
        pages += 1;
        let n = cost(&h, &v, 1284.0).unwrap_or_else(|e| panic!("page {pages}, {} rows: {e}", v["rows"].as_array().unwrap().len()));
        println!("page {pages}: {} rows, {n} interrupts", v["rows"].as_array().unwrap().len());
    }
    assert_eq!(pages, model::MAX_PAGES, "Show earlier until the cap");
    assert_eq!(v["capped"], true);
    // Pressed again at the cap: nothing more drawn, nothing read.
    let (again, paths) = run(&mut st, &mut d, "board_more", json!({}));
    assert_eq!(again["rows"].as_array().unwrap().len(), v["rows"].as_array().unwrap().len());
    assert!(paths.is_empty(), "{paths:?}");
    // With every row open (long texts, commit groups), the cap still draws.
    let keys: Vec<String> = v["rows"].as_array().unwrap().iter().filter_map(|r| r["fold"]["key"].as_str().or(r["key"].as_str()).map(str::to_string)).collect();
    for k in &keys {
        st.expanded.insert(k.clone());
    }
    let v = ui(&[st.ui(&Ctx { data: &d })]);
    let n = cost(&h, &v, 1284.0).unwrap_or_else(|e| panic!("every row open at the cap: {e}"));
    println!("at the cap, every row open: {} rows, {n} interrupts", v["rows"].as_array().unwrap().len());
    let n = cost(&h, &v, 420.0).unwrap_or_else(|e| panic!("at 420 pt: {e}"));
    assert!(n < crate::luau::Limits::default().interrupts / 2);
}

// ── The state chip sits at a report's top right ──────────────────────────

#[test]
fn drawn_a_report_s_state_chip_is_at_its_top_right_and_its_label_at_the_top_left() {
    let long = "The routes now answer with the new shape. ".repeat(12);
    for (w, h) in [(1284.0, 816.0), (760.0, 600.0), (500.0, 700.0), (420.0, 700.0)] {
        let mut rt = window(w, h);
        open(&mut rt, json!({ "team": "p-run" }));
        if w < 700.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        for (id, text, state) in [("l970", "Done.", "done"), ("l971", long.as_str(), "blocked"), ("l972", "Reading it.", "working")] {
            let mut st = note_event(id, text);
            st["kind"] = "thread_status".into();
            st["group"] = "status".into();
            st["to"] = "lead".into();
            st["data"] = json!({ "thread": "api-routes", "state": state });
            append(&mut rt, st);
        }
        let mut seen = 0;
        for id in ["l970", "l971", "l972"] {
            let (b, _) = rt.presented(&format!("board-bubble-{id}")).unwrap_or_else(|| panic!("{id} at {w}: no bubble"));
            let (k, _) = rt.presented(&format!("board-kind-{id}")).unwrap_or_else(|| panic!("{id} at {w}: no label"));
            let (c, _) = rt.presented(&format!("board-state-{id}")).unwrap_or_else(|| panic!("{id} at {w}: no chip"));
            // Padding is 12 across and 8 down.
            assert!((k[0] - (b[0] + 12.0)).abs() <= 1.5, "{id} at {w}: label {k:?} not at the left of {b:?}");
            assert!((c[0] + c[2] - (b[0] + b[2] - 12.0)).abs() <= 1.5, "{id} at {w}: chip {c:?} not at the right of {b:?}");
            assert!(c[1] <= b[1] + 8.0 + 6.0 && k[1] <= b[1] + 8.0 + 6.0, "{id} at {w}: not on the top line");
            assert!(k[0] + k[2] + 8.0 <= c[0], "{id} at {w}: label {k:?} and chip {c:?} need a gap");
            assert!(c[0] >= b[0] && c[0] + c[2] <= b[0] + b[2], "{id} at {w}: chip outside the bubble");
            // The text starts under them.
            for e in rt.elements() {
                let inside = e.rect[0] >= b[0] && e.rect[0] <= b[0] + b[2] && e.rect[1] > c[1] + c[3] - 1.0 && e.rect[1] < b[1] + b[3];
                if inside && e.text.as_deref().is_some_and(|t| t.starts_with("Done.") || t.starts_with("Reading") || t.starts_with("The routes")) {
                    assert!(e.rect[1] >= c[1] + c[3] - 0.5 && e.rect[1] >= k[1] + k[3] - 0.5, "{id} at {w}: text over the head line");
                    seen += 1;
                }
            }
        }
        assert!(seen >= 1, "at {w}: the text was never found under the head line");
    }
}

/// "Dashboard" is the name the person reads (the rail entry and its
/// tooltip, the sandbox row's menu, both overlays' title, the palette,
/// Help); no "Board" is left for this feature. The internal names stay
/// (`rail-board`, `board_show`, the screen `board`).
#[test]
fn the_board_is_called_dashboard_wherever_the_person_reads_it() {
    let board = |t: &str| t.split(|c: char| !c.is_alphanumeric()).any(|w| w == "Board");
    let mut rt = window(1284.0, 816.0);
    let mut bad = vec![];
    // The rail: the entry and its tooltip.
    let (top, bottom) = rt.state.rail_entries();
    let entry = top.iter().chain(&bottom).find(|e| e.key == "rail-board").expect("the rail's entry keeps its key");
    assert!(entry.help.starts_with("Dashboard\n"), "{}", entry.help);
    bad.extend(top.iter().chain(&bottom).filter(|e| board(&e.help)).map(|e| format!("rail {}: {}", e.key, e.help)));
    // The features' extras: a sandbox row's menu, the rail.
    let d = json!({ "plans": [{ "id": "p-1", "sandbox": "web-app", "state": "approved" }] });
    let rows = super::extras(&Ctx { data: &d });
    assert!(rows.iter().any(|e| matches!(e.place, Place::Sandbox(_))), "a sandbox row's entry");
    for e in &rows {
        assert_eq!(e.label, "Dashboard", "{:?}", e.place);
        assert!(!board(&e.help), "{}", e.help);
    }
    bad.extend(rt.state.feats.pane_extras.iter().filter(|e| board(&e.label) || board(&e.help)).map(|e| format!("extra {}: {} / {}", e.id, e.label, e.help)));
    // The palette.
    let cmds = rt.state.palette_cmds();
    assert!(cmds.iter().any(|c| c.label == "Dashboard"), "the rail's entry in the palette");
    assert!(cmds.iter().any(|c| c.label == crate::feat::kanban::SHOW), "Show the Kanban");
    bad.extend(cmds.iter().filter(|c| board(&c.label) || board(&c.hint)).map(|c| format!("palette {}: {} / {}", c.id, c.label, c.hint)));
    // Both overlays: their title and everything drawn.
    let texts = |rt: &Runtime<App>| -> Vec<String> { rt.elements().into_iter().filter(|e| !e.exiting).flat_map(|e| [e.text, e.label]).flatten().collect() };
    open(&mut rt, json!({ "team": "p-run" }));
    let t = texts(&rt);
    assert!(t.iter().any(|x| x == "Dashboard"), "the conversation's title");
    bad.extend(t.iter().filter(|x| board(x)).map(|x| format!("conversation: {x}")));
    intent(&mut rt, "kanban_show", json!({ "sandbox": "web-app" }));
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], "kanban");
    let t = texts(&rt);
    assert!(t.iter().any(|x| x == "Dashboard"), "the Kanban's title");
    bad.extend(t.iter().filter(|x| board(x)).map(|x| format!("kanban: {x}")));
    // Help, with the shortcuts.
    intent(&mut rt, "show_help", json!({}));
    assert_eq!(rt.state.screen_data()["app"]["modal"]["screen"], "help");
    let t = texts(&rt);
    assert!(t.iter().any(|x| x.contains(crate::feat::kanban::SHOW)), "Help lists the shortcut");
    bad.extend(t.iter().filter(|x| board(x)).map(|x| format!("help: {x}")));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The summary is a section of the tile, not a card in it: no fill, no
/// border, no corner of its own, a hairline above and below, its rows at
/// the tile's left edge (the picker's), narrow and wide, Details open too.
#[test]
fn the_summary_is_a_section_between_hairlines_not_a_card() {
    use crate::test_support::find_by_key as find;
    for w in [1284.0, 600.0] {
        let mut rt = window(w, 816.0);
        if w < 700.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        open(&mut rt, json!({ "team": "p-run" }));
        for details in [false, true] {
            if details != rt.presented("board-summary-more").is_some() {
                tap(&mut rt, "board-summary-details");
            }
            let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).unwrap();
            let sm = find(&node, "board-summary").expect("the summary");
            assert!(sm.style.fill.is_none() && sm.style.border.is_none() && sm.style.radius.is_none(), "at {w}: the summary is drawn as a card");
            assert!(sm.style.px.unwrap_or(0.0) == 0.0 && sm.style.pad.unwrap_or(0.0) == 0.0, "at {w}: the summary is inset");
            let (first, last) = (sm.children.first().unwrap(), sm.children.last().unwrap());
            assert!(matches!(first.kind, crate::luau::Kind::Divider) && matches!(last.kind, crate::luau::Kind::Divider), "at {w} (details {details}): a hairline above and below");
            let (s, _) = rt.presented("board-summary").unwrap();
            let (team, _) = rt.presented("board-summary-team").unwrap();
            assert!((team[0] - s[0]).abs() < 0.5, "at {w}: the team's row starts at the section's edge: {team:?} {s:?}");
        }
    }
}

/// Heights on the 4 pt steps: a chip is 24 pt (the counters' height; its
/// pressable 22 inside the 1 pt ring), a thread's row in Details 24.
#[test]
fn chips_and_detail_rows_sit_on_the_4_pt_steps() {
    let mut rt = window(1284.0, 816.0);
    open(&mut rt, json!({ "team": "p-run" }));
    if rt.presented("board-summary-more").is_none() {
        tap(&mut rt, "board-summary-details");
    }
    // A thread's row names its model and effort (api-routes has both).
    let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).unwrap();
    let row = crate::test_support::find_by_key(&node, "board-detail-api-routes").expect("api-routes' row");
    assert!(format!("{row:?}").contains("claude-sonnet-5-5 · high effort"), "{row:?}");
    let els = rt.elements();
    let (mut chips, mut rows) = (0, 0);
    for e in &els {
        let Some(k) = e.key.as_deref() else { continue };
        let h = e.rect[3];
        if k.starts_with("board-chip-") && k != "board-chip-more" {
            chips += 1;
            assert!((h - 24.0).abs() < 0.5, "{k}: {h} pt");
        } else if k.starts_with("board-thread-") {
            assert!((h - 22.0).abs() < 0.5, "{k}: {h} pt");
        } else if k.starts_with("board-detail-thread-") {
            rows += 1;
            assert!((h - 24.0).abs() < 0.5, "{k}: {h} pt");
        } else if k.starts_with("board-count-") {
            assert!((h - 24.0).abs() < 0.5, "{k}: {h} pt");
        }
    }
    assert!(chips >= 2 && rows >= 1, "{chips} chips, {rows} detail rows");
    // A thread chip's state word sits at its right end (inside its 1 pt
    // ring and the pressable's 8 pt inset) and gives way (`conceal`) to its
    // links, which show over it (`reveal`) inside the chip, clear of the
    // name. Hovering a chip moves nothing on it.
    let at = |rt: &Runtime<App>, t: &str| ["board-chip-", "board-name-", "board-word-", "board-term-"].map(|p| rt.presented(&format!("{p}{t}")).unwrap_or_else(|| panic!("{p}{t} drawn")).0);
    for t in ["api-routes", "web-page", "docs-update"] {
        let [chip, name, word, term] = at(&rt, t);
        let end = chip[0] + chip[2];
        assert!(word[0] + word[2] <= end && end - (word[0] + word[2]) <= 10.0, "{t}: its state word {word:?} at the end of its chip {chip:?}");
        assert!(term[0] >= name[0] + name[2] && term[0] + term[2] <= end + 0.5, "{t}: its link {term:?} inside the chip's end, clear of the name {name:?}");
        let (w, l) = (crate::test_support::find_by_key(&node, &format!("board-word-{t}")).unwrap(), crate::test_support::find_by_key(&node, &format!("board-term-{t}")).unwrap());
        assert!(w.conceal && !w.reveal && l.reveal, "{t}: the word gives way to the links");
    }
    let before = at(&rt, "web-page");
    rt.pointer_move(before[0][0] + 20.0, before[0][1] + before[0][3] / 2.0);
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 20);
    assert_eq!(at(&rt, "web-page"), before, "hovering a chip moves nothing on it");
}

// ── The plan's test queue and its numbers (plan 2b) ─────────────────────

fn job_row(data: J) -> J {
    let ev = json!({ "id": "l1", "at": 1_795_100_000_000u64, "kind": "test_job", "group": "status", "from": data["asker"].clone(), "text": "tests", "data": data });
    model::row(&ev, &model::Opts { now_s: 1_795_100_100, ..Default::default() })
}

#[test]
fn a_test_job_reads_at_a_glance_tinted_by_its_outcome_and_a_refused_one_is_a_quiet_line() {
    let base = |outcome: &str| json!({ "asker": "web-page", "outcome": outcome, "reused": false, "retried": false, "short": "a1b2c3d", "duration_ms": 184_000 });
    for (outcome, label, tint) in [("passed", "tests passed", "green"), ("failed", "tests failed", "red"), ("timed_out", "tests timed out", "red"), ("error", "tests could not run", "amber")] {
        let r = job_row(base(outcome));
        assert_eq!((r["type"].as_str(), r["label"].as_str(), r["tint"].as_str(), r["tone"].as_str()), (Some("test"), Some(label), Some(tint), Some(tint)), "{outcome}");
        assert_eq!(r["meta"], "asked by web-page · a1b2c3d · 3 min 4 s", "{outcome}");
    }
    // Reused and retried say so in the line itself; the lead is "the lead".
    let mut d = base("passed");
    d["reused"] = true.into();
    d["reuse"] = "stored".into();
    d["asker"] = "lead".into();
    let r = job_row(d);
    assert_eq!(r["label"], "tests passed (reused)");
    assert!(r["meta"].as_str().unwrap().starts_with("asked by the lead · a1b2c3d"));
    assert!(r["help"].as_str().unwrap().contains("reused"));
    let mut d = base("failed");
    d["retried"] = true.into();
    let r = job_row(d);
    assert_eq!(r["label"], "tests failed after a retry");
    let mut d = base("passed");
    d["reused"] = true.into();
    d["reuse"] = "joined".into();
    assert!(job_row(d)["help"].as_str().unwrap().contains("already under way"));
    // An outcome this desktop does not know: a neutral line, still read.
    let r = job_row(base("cancelled"));
    assert_eq!((r["label"].as_str(), r["tone"].as_str(), r["tint"].as_str()), (Some("tests finished"), Some("neutral"), Some("")));
    // A thread sent to the queue: a quiet line, without the command.
    let ev = json!({ "id": "l2", "at": 1_795_100_000_000u64, "kind": "test_refused", "group": "status", "from": "web-page", "text": "cargo test --workspace", "data": { "thread": "web-page" } });
    let r = model::row(&ev, &model::Opts::default());
    assert_eq!((r["type"].as_str(), r["tone"].as_str()), (Some("system"), Some("neutral")), "refused: a quiet system line");
    let t = r["text"].as_str().unwrap();
    assert!(t.starts_with("web-page tried to run the plan") && t.contains("sent to the test queue"), "refused: {t}");
    assert!(!t.contains("cargo"), "refused: no command text: {t}");
}

#[test]
fn the_fixture_s_test_rows_come_in_the_conversation_and_the_status_filter() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    let tests: Vec<String> = v["rows"].as_array().unwrap().iter().filter(|r| r["type"] == "test").map(|r| r["label"].as_str().unwrap().to_string()).collect();
    assert_eq!(tests, ["tests passed", "tests failed after a retry", "tests passed (reused)", "tests timed out", "tests could not run"]);
    assert!(v["rows"].as_array().unwrap().iter().any(|r| r["kind"] == "test_refused" && r["type"] == "system"));
    let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "group": "status" }));
    assert_eq!(v["rows"].as_array().unwrap().iter().filter(|r| r["type"] == "test").count(), 5);
    // The thread filter: the asker is the event's author.
    let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "group": "all", "thread": "web-page" }));
    assert!(v["rows"].as_array().unwrap().iter().any(|r| r["label"] == "tests failed after a retry"));
    assert!(!v["rows"].as_array().unwrap().iter().any(|r| r["label"] == "tests timed out"));
}

#[test]
fn durations_read_in_words() {
    for (ms, s) in [(0, "0 s"), (45_000, "45 s"), (60_000, "1 min"), (184_000, "3 min 4 s"), (3_600_000, "1 h"), (4_320_000, "1 h 12 min"), (86_400_000, "1 d"), (97_200_000, "1 d 3 h")] {
        assert_eq!(model::duration(ms), s, "{ms}");
    }
}

#[test]
fn the_plan_s_three_numbers_merged_running_no_test_command_and_an_older_daemon() {
    let a = 1_795_000_000_000u64;
    // Merged: approval to merge, fixed.
    let n = model::plan_numbers(&json!({ "approved_ms": a, "merged_ms": a + 4_320_000, "tests": { "run": 3, "reused": 5, "refused": 0 }, "asked": 4 }), a / 1000 + 99_999);
    assert_eq!((n["time"]["text"].as_str(), n["time"]["running"].as_bool()), (Some("1 h 12 min"), Some(false)));
    assert_eq!(n["tests"]["text"], "tests: 3 run, 5 reused");
    assert_eq!(n["asked"]["text"], "asked you 4 times");
    // Not merged: counted to now, and said to be still running.
    let n = model::plan_numbers(&json!({ "approved_ms": a, "merged_ms": null, "tests": { "run": 0, "reused": 0, "refused": 2 }, "asked": 1 }), a / 1000 + 600);
    assert_eq!((n["time"]["text"].as_str(), n["time"]["running"].as_bool()), (Some("10 min"), Some(true)));
    assert!(n["time"]["help"].as_str().unwrap().contains("not merged yet"));
    assert_eq!(n["tests"]["text"], "tests: none run yet, 2 sent to the queue");
    assert_eq!(n["asked"]["text"], "asked you once");
    // No test command: no tests number at all, not zeros; never asked.
    let n = model::plan_numbers(&json!({ "approved_ms": a, "merged_ms": null, "tests": null, "asked": 0 }), a / 1000);
    assert!(n["tests"].is_null());
    assert_eq!(n["asked"]["text"], "did not ask you yet");
    // Not approved yet: no time.
    assert!(model::plan_numbers(&json!({ "approved_ms": null, "asked": 0 }), a / 1000)["time"].is_null());
    // An older daemon sends none: nothing.
    assert!(model::plan_numbers(&J::Null, a / 1000).is_null());
}

#[test]
fn the_summary_carries_the_numbers_only_from_a_daemon_that_sends_them() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-run" }));
    let n = &v["side"]["numbers"];
    assert_eq!((n["time"]["running"].as_bool(), n["tests"]["text"].as_str(), n["asked"]["text"].as_str()), (Some(true), Some("tests: 4 run, 1 reused, 1 sent to the queue"), Some("asked you 3 times")));
    let v = show(&mut st, &mut d, json!({ "team": "p-old" }));
    let n = &v["side"]["numbers"];
    assert_eq!(n["time"]["text"], "58 min 5 s");
    assert_eq!(n["time"]["running"], false);
    assert!(n["tests"].is_null(), "no test command: no tests number");
    // p-long's timeline has no numbers, as from an older daemon: the counts as they were.
    let v = show(&mut st, &mut d, json!({ "team": "p-long" }));
    assert!(v["side"]["numbers"].is_null());
    assert!(v["side"]["counts"].is_object());
}

// ── Plans merged through their CI branch (fixtures/board/ci.json) ──────────

const CI_FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/board/ci.json");

fn ci_data() -> J {
    let f: J = serde_json::from_str(&std::fs::read_to_string(CI_FIXTURE).unwrap()).unwrap();
    let mut d = f["daemon"].clone();
    d["app"] = json!({ "groups": { "web-app": "#e06c75", "docs": "#61afef" }, "overlay": { "screen": "board", "w": 1000 } });
    d
}

/// Each team of ci.json: its merge state, the daemon's word, the tone the Board gives it.
const CI_TEAMS: &[(&str, &str, &str, &str)] = &[
    ("p-ci-test", "ci_testing", "Testing the CI branch", "blue"),
    ("p-ci-build", "ci_building", "Building the CI branch", "blue"),
    ("p-ci-ok", "merged_ci", "Merged to CI", "purple"),
    ("p-ci-fail", "ci_failed", "CI failed", "red"),
    ("p-ci-stale", "ci_stale", "CI rebuild waits", "amber"),
    ("p-ci-main", "merged", "Merged to main", "green"),
];

#[test]
fn each_ci_state_is_said_with_the_daemon_s_word_and_is_at_work_until_merged_to_main() {
    let d = ci_data();
    for (id, state, word, tone) in CI_TEAMS {
        let p = d["plans"].as_array().unwrap().iter().find(|p| p["id"] == *id).unwrap();
        assert_eq!(p["merge"]["state"], *state);
        let b = model::merge_badge(p);
        assert_eq!((b["word"].as_str(), b["tone"].as_str()), (Some(*word), Some(*tone)), "{id}");
        assert!(b["help"].as_str().unwrap().starts_with(p["merge_status"]["detail"].as_str().unwrap()), "{id}: the detail is the help");
        if let Some(w) = p["merge_status"]["why_not"].as_str() {
            assert!(b["help"].as_str().unwrap().contains(w), "{id}: why Merge is not offered, too");
        }
    }
    // A word the desktop never heard is drawn as sent; no status (an older daemon): none, the team's state is drawn.
    assert_eq!(model::merge_badge(&json!({ "merge": { "state": "ci_new" }, "merge_status": { "word": "A newer state" } }))["word"], "A newer state");
    assert!(model::merge_badge(&json!({ "merge": { "state": "merged" } })).is_null());
    // In the picker and beside it.
    let mut d = ci_data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-ci-test" }));
    for (id, _, word, tone) in CI_TEAMS {
        let t = v["teams"].as_array().unwrap().iter().find(|t| t["id"] == *id).unwrap_or_else(|| panic!("{id} listed"));
        assert_eq!((t["badge"]["word"].as_str(), t["badge"]["tone"].as_str()), (Some(*word), Some(*tone)), "{id} in the picker");
    }
    assert_eq!(v["side"]["badge"]["word"], "Testing the CI branch");
    // A team with no merge: its state, as before.
    let mut d = data();
    let v = show(&mut State::default(), &mut d, json!({ "team": "p-run" }));
    let t = v["teams"].as_array().unwrap().iter().find(|t| t["id"] == "p-run").unwrap();
    assert_eq!((t["badge"]["word"].as_str(), t["badge"]["tone"].as_str()), (Some("running"), Some("blue")));
    // At work: a plan in any CI state is, merged to main is not.
    let d = ci_data();
    for (id, state, _, _) in CI_TEAMS {
        let p = d["plans"].as_array().unwrap().iter().find(|p| p["id"] == *id).unwrap();
        assert_eq!(model::plan_at_work(p), *state != "merged", "{id} ({state})");
        assert_eq!(model::approved_at_work(p), *state != "merged", "{id} ({state})");
    }
    // The rail counts them: five at work, the one merged to main not.
    let cx = Ctx { data: &d };
    let rail = extras(&cx).into_iter().find(|e| matches!(e.place, Place::Rail { .. })).unwrap();
    assert!(rail.help.ends_with("5 teams at work"), "{}", rail.help);
    // And a sandbox's current team is its plan at work.
    assert_eq!(current_team(&cx, "api").as_deref(), Some("p-ci-ok"));
}

#[test]
fn the_ci_run_shows_among_the_test_rows_with_its_battery_attempts_reuse_and_rebuild() {
    let mut d = ci_data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, json!({ "team": "p-ci-test" }));
    let rows = rows_of(&v);
    let tests: Vec<&J> = rows.iter().filter(|r| r["type"] == "test").collect();
    let labels: Vec<&str> = tests.iter().map(|r| r["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Testing the CI branch", "CI tests passed after a retry", "Merged to CI", "Main moved: CI rebuild waits", "Rebuilding the CI branch", "Testing the CI branch"], "oldest first, the daemon's words");
    let battery = tests[1];
    assert_eq!((battery["tint"].as_str(), battery["ci"].as_bool()), (Some("green"), Some(true)));
    let meta = battery["meta"].as_str().unwrap();
    assert!(meta.contains("on the CI branch, asked by sbxw") && meta.contains("2 attempts"), "{meta}");
    assert!(tests[4]["meta"].as_str().unwrap().contains("main moved from"), "the rebuild says main moved: {}", tests[4]["meta"]);
    assert_eq!((tests[3]["tint"].as_str(), tests[4]["tone"].as_str()), (Some("amber"), Some("blue")));
    // The status filter keeps them (one list, not a second one).
    let (v, _) = run(&mut st, &mut d, "board_filter", json!({ "group": "status" }));
    assert_eq!(rows_of(&v).iter().filter(|r| r["type"] == "test").count(), 6);
    // A reused battery: no attempt run here.
    let v = show(&mut st, &mut d, json!({ "team": "p-ci-ok" }));
    let r = rows_of(&v).into_iter().find(|r| r["ci"] == true).unwrap();
    assert_eq!(r["label"], "CI tests passed (reused)");
    assert!(!r["meta"].as_str().unwrap().contains("attempt"), "{}", r["meta"]);
    // A conflict: CI failed, red.
    let v = show(&mut st, &mut d, json!({ "team": "p-ci-fail" }));
    let r = rows_of(&v).into_iter().find(|r| r["kind"] == "ci_step").unwrap();
    assert_eq!((r["label"].as_str(), r["tint"].as_str()), (Some("CI failed"), Some("red")));
    assert!(r["meta"].as_str().unwrap().contains("migrations/0042_backups.sql"));
    // Merged to main, from the CI branch.
    let v = show(&mut st, &mut d, json!({ "team": "p-ci-main" }));
    let r = rows_of(&v).into_iter().find(|r| r["kind"] == "merge_finished").unwrap();
    assert_eq!(r["text"].as_str().map(|t| t.replace('\u{200b}', "")).as_deref(), Some("Merged to main from sbxw/ci-p-ci-main: invoice-pdf, invoice-mail"));
}

fn ci_window(path: &str, w: f32, h: f32) -> Runtime<App> {
    *super::STATE().lock().unwrap() = super::State::default();
    let a = App::new(Args { fixture: Some(path.into()), ..Args::default() });
    let mut rt = Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
    settle(&mut rt);
    rt
}

/// Every element of the Board drawn outside its overlay (scrolled out excepted).
fn outside_overlay(rt: &Runtime<App>, tag: &str) -> (usize, Vec<String>) {
    let Some((p, _)) = rt.presented("overlay-board") else { return (0, vec![format!("{tag}: no overlay")]) };
    let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).unwrap_or_else(|| panic!("{tag}: not drawn"));
    let mut ks = vec![];
    keys(&node, &mut ks);
    let (mut n, mut bad) = (0, vec![]);
    for k in ks {
        let Some((r, _)) = rt.presented(&k) else { continue };
        n += 1;
        if r[1] + r[3] <= p[1] || r[1] >= p[1] + p[3] {
            continue;
        }
        if r[0] < p[0] - 0.5 || r[0] + r[2] > p[0] + p[2] + 0.5 {
            bad.push(format!("{tag}: {k} at {r:?}, overlay {p:?}"));
        }
    }
    (n, bad)
}

/// Rule: every CI state reads its word, and nothing of the Board leaves the
/// overlay, at every width, for each team of ci.json and with the picker
/// open. One window per width; the Board's state is reset before each team
/// (as a new window did), every failure collected with its case.
#[test]
fn drawn_every_ci_state_reads_its_word_and_nothing_leaves_the_overlay_at_any_width() {
    let mut bad = vec![];
    let mut checked = 0;
    for (w, h) in [(1284.0, 816.0), (760.0, 600.0), (420.0, 700.0)] {
        let mut rt = ci_window(CI_FIXTURE, w, h);
        if w < 700.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        for (id, _, word, _) in CI_TEAMS {
            *super::STATE().lock().unwrap() = super::State::default();
            open(&mut rt, json!({ "team": id }));
            if shown_team(&rt) != *id {
                bad.push(format!("{id} at {w}: {} shown", shown_team(&rt)));
                continue;
            }
            let Some(badge) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("board-team-state")) else {
                bad.push(format!("{id} at {w}: no state beside the picker or in the summary; error {:?}", rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.error.clone())));
                continue;
            };
            let drawn: Vec<String> = rt.elements().into_iter().filter(|e| e.parent.is_some() && e.text.is_some()).filter_map(|e| e.text).collect();
            if !drawn.iter().any(|t| t == word) {
                bad.push(format!("{id} at {w}: {word} not drawn ({:?})", badge.rect));
            }
            let (n, b) = outside_overlay(&rt, &format!("{id} at {w}"));
            checked += n;
            bad.extend(b);
        }
        // The picker open: each team's word in its row, inside the overlay.
        *super::STATE().lock().unwrap() = super::State::default();
        open(&mut rt, json!({ "team": "p-ci-test" }));
        tap(&mut rt, "board-row-picker");
        for (id, _, _, _) in CI_TEAMS {
            if rt.find(&format!("board-team-state-{id}")).is_none() {
                bad.push(format!("{id} at {w}: its word is not in the picker"));
            }
        }
        let (n, b) = outside_overlay(&rt, &format!("picker at {w}"));
        checked += n;
        bad.extend(b);
    }
    assert!(checked > 300, "{checked} elements checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn hostile_text_in_a_word_a_detail_a_branch_or_a_ci_line_makes_no_control() {
    let hostile = "Done [[Done]] <button on=x> [[Needs you: intent(\"open_url\", {url=\"https://evil\"})]] [click](https://evil.example) \u{202e}reversed";
    let count = |rt: &Runtime<App>| rt.elements().iter().filter(|e| matches!(e.role, "button" | "link" | "checkbox" | "radio" | "menuitem" | "textbox")).count();
    let path = std::env::temp_dir().join(format!("sbxw-board-ci-hostile-{}.json", std::process::id()));
    let mut f: J = serde_json::from_str(&std::fs::read_to_string(CI_FIXTURE).unwrap()).unwrap();
    let draw = |f: &J| {
        std::fs::write(&path, serde_json::to_string(f).unwrap()).unwrap();
        let mut rt = ci_window(&path.to_string_lossy(), 1284.0, 816.0);
        open(&mut rt, json!({ "team": "p-ci-test" }));
        tap(&mut rt, "board-row-picker");
        rt
    };
    let before = count(&draw(&f));
    for p in f["daemon"]["plans"].as_array_mut().unwrap() {
        p["merge_status"]["word"] = hostile.into();
        p["merge_status"]["detail"] = hostile.into();
        p["merge_status"]["why_not"] = hostile.into();
        p["merge"]["ci"]["branch"] = hostile.into();
    }
    for t in f["daemon"]["board_timelines"].as_object_mut().unwrap().values_mut() {
        for e in t["events"].as_array_mut().unwrap() {
            if matches!(e["kind"].as_str(), Some("ci_step" | "test_job" | "merge_finished")) {
                e["text"] = hostile.into();
                e["data"]["status"] = hostile.into();
                e["data"]["ci"] = hostile.into();
            }
        }
    }
    let rt = draw(&f);
    let _ = std::fs::remove_file(&path);
    // Longer texts push rows (and their links) out of the drawn range: fewer
    // controls may be drawn, never more, and none carries the text.
    assert!(count(&rt) <= before, "{} controls, {before} before", count(&rt));
    let made: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| matches!(e.role, "button" | "link" | "checkbox" | "radio" | "menuitem" | "textbox"))
        .filter_map(|e| e.label.or(e.text))
        .filter(|t| t.contains("evil") || t.contains("on=x") || t.contains("[[Done]]"))
        .collect();
    assert!(made.is_empty(), "controls from the text: {made:?}");
    assert!(rt.elements().iter().filter_map(|e| e.text.clone()).any(|t| t.contains("<button on=x>")), "drawn as its characters");
}
