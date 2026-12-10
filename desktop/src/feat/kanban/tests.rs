//! The Kanban: five columns and their counts as the daemon decided them, the
//! ticket panel, the form (paths only from the core, the guardrails), delete
//! through one Confirm, "Send to the lead" as one Confirm and one fixed line
//! (refused under a dialog or a Jarvis proposal, held for a session asked
//! something), moves only inside Planned, a card dragged where its button
//! moves it and nowhere else, hostile text that makes no control, nothing
//! outside the overlay at any width, the render budget.

use super::*;
use crate::shell::{view, App, Args};
use crate::test_support::{asked_checked as asked, find_by_key, intent, press, row, settle};
use rune::Runtime;

const BASIC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/basic.json");
const BIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/big.json");

fn fx(path: &str) -> J {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn data_of(path: &str, w: f64) -> J {
    let mut d = fx(path)["daemon"].clone();
    d["app"] = json!({ "groups": { "web-app": "#e06c75", "docs": "#61afef" }, "overlay": { "screen": "kanban", "w": w, "h": 760 }, "selected": "web-app", "covered_top": false });
    d["jarvis"] = json!({ "pending": [] });
    d
}

fn data() -> J {
    data_of(BASIC, 1260.0)
}

fn last_set(out: &[Action], key: &str) -> J {
    out.iter().rev().find_map(|a| match a {
        Action::Set { key: k, value } if k == key => Some(value.clone()),
        _ => None,
    }).unwrap_or(J::Null)
}

/// Answers every call from the fixture's stand-in, as the core would.
fn drive(st: &mut State, d: &mut J, mut out: Vec<Action>) -> (J, Vec<Action>) {
    let mut last = last_set(&out, UI);
    let mut all = vec![];
    while let Some(i) = out.iter().position(|a| matches!(a, Action::Call(_))) {
        let Action::Call(c) = out.remove(i) else { unreachable!() };
        if c.raw.is_some() {
            // A raw read (a picture) is the test's to answer (`on_bytes`).
            all.push(Action::Call(c));
            continue;
        }
        let method = if c.method == crate::feat::Method::Post { "POST" } else { "GET" };
        let r = crate::feat::answer_from(d, method, &c.path, &c.body, &mut |_, _| {});
        let more = st.on_answer(&Ctx { data: d }, &c, Ok(r));
        let v = last_set(&more, UI);
        if !v.is_null() {
            last = v;
        }
        out.extend(more);
    }
    all.extend(out);
    (last, all)
}

fn run(st: &mut State, d: &mut J, name: &'static str, args: J) -> (J, Vec<Action>) {
    let out = st.act(&Ctx { data: d }, &asked(name, args)).unwrap();
    drive(st, d, out)
}

fn show(st: &mut State, d: &mut J, sb: &str) -> J {
    let out = st.act(&Ctx { data: d }, &asked("kanban_show", json!({ "sandbox": sb }))).unwrap();
    assert!(out.iter().any(|a| matches!(a, Action::OpenPanel(s) if s == SCREEN)));
    drive(st, d, out).0
}

fn col<'a>(v: &'a J, id: &str) -> &'a J {
    v["columns"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()
}

fn card_id(v: &J, num: &str) -> String {
    v["columns"].as_array().unwrap().iter().flat_map(|c| c["cards"].as_array().unwrap()).find(|c| c["num"] == num).unwrap_or_else(|| panic!("no card {num}"))["id"].as_str().unwrap().to_string()
}

fn column_of(v: &J, num: &str) -> String {
    v["columns"].as_array().unwrap().iter().find(|c| c["cards"].as_array().unwrap().iter().any(|x| x["num"] == num)).map(|c| c["id"].as_str().unwrap().to_string()).unwrap_or_default()
}

#[test]
fn five_columns_with_their_counts_and_each_card_where_the_daemon_put_it() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let ids: Vec<&str> = v["columns"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["planned", "progress", "test", "ready", "merged"]);
    assert_eq!(v["columns"].as_array().unwrap().iter().map(|c| c["count"].as_u64().unwrap()).collect::<Vec<_>>(), [4, 3, 1, 2, 3]);
    assert_eq!(column_of(&v, "T-1"), "planned", "a P1 with files, first");
    assert_eq!(col(&v, "planned")["cards"][0]["num"], "T-1");
    assert_eq!(column_of(&v, "T-5"), "progress");
    assert_eq!(column_of(&v, "T-6"), "test");
    assert_eq!(column_of(&v, "T-7"), "ready");
    assert_eq!(column_of(&v, "T-9"), "merged");
    // The blocked thread is marked; the failed thread with no ticket is a red card labelled "thread".
    let blocked = col(&v, "progress")["cards"].as_array().unwrap().iter().find(|c| c["num"] == "T-5").unwrap().clone();
    assert_eq!(blocked["marks"].as_array().unwrap().iter().map(|m| m["label"].as_str().unwrap()).collect::<Vec<_>>(), ["P1", "blocked", "2 files"]);
    let failed = col(&v, "progress")["cards"].as_array().unwrap().iter().find(|c| c["thread"] == "api-routes").unwrap().clone();
    assert_eq!((failed["num"].as_str(), failed["border"].as_str(), failed["thread_card"].as_bool()), (Some("thread"), Some("red-border"), Some(true)));
    let validated = col(&v, "merged")["cards"].as_array().unwrap().iter().find(|c| c["num"] == "T-9").unwrap().clone();
    assert!(validated["marks"].as_array().unwrap().iter().any(|m| m["label"] == "✓ validated"));
    // All sandboxes: each card with its sandbox's colour mark.
    let (v, _) = run(&mut st, &mut d, "kanban_scope", json!({ "sandbox": "" }));
    assert_eq!(v["scope"], "");
    assert_eq!(col(&v, "planned")["count"], 5);
    assert!(col(&v, "planned")["cards"].as_array().unwrap().iter().any(|c| c["team_color"] == "#61afef" && c["sandbox_label"] == "docs"));
}

#[test]
fn a_card_opens_its_ticket_as_a_panel_and_escape_closes_it_back_to_the_card() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let id = card_id(&v, "T-5");
    let (v, out) = run(&mut st, &mut d, "kanban_open", json!({ "id": id }));
    let t = &v["ticket"];
    assert_eq!((t["num"].as_str(), t["column_label"].as_str(), t["thread"]["name"].as_str()), (Some("T-5"), Some("In progress"), Some("members-page")));
    assert!(t["description"].as_str().unwrap().contains("3,000 members"));
    assert_eq!(t["files"].as_array().unwrap().len(), 2);
    assert_eq!(t["send_why"], "Already in a plan", "disabled, with its reason");
    assert!(!t["deletable"].as_bool().unwrap(), "its thread works");
    assert!(v["popup"].as_bool().unwrap());
    // Its picture is fetched for the preview (raw bytes, decoded by the core).
    let _ = out;
    let (v, out) = run(&mut st, &mut d, "kanban_key", json!({ "key": "escape" }));
    assert!(v["ticket"].is_null());
    assert!(out.iter().any(|a| matches!(a, Action::Focus(k) if *k == id)), "the keyboard back on its card");
    // A thread with no ticket: its card, no Send, no form.
    let tid = col(&v, "progress")["cards"].as_array().unwrap().iter().find(|c| c["thread"] == "api-routes").unwrap()["id"].as_str().unwrap().to_string();
    let (v, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": tid }));
    assert!(v["ticket"]["thread_card"].as_bool().unwrap());
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_edit", json!({}))).is_err());
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_send", json!({}))).is_err());
}

#[test]
fn the_arrows_move_between_cards_and_columns_and_n_opens_the_form() {
    let mut d = data();
    let mut st = State::default();
    show(&mut st, &mut d, "web-app");
    let (v, _) = run(&mut st, &mut d, "kanban_key", json!({ "key": "down" }));
    let first = col(&v, "planned")["cards"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(st.focus.as_deref(), Some(first.as_str()));
    run(&mut st, &mut d, "kanban_key", json!({ "key": "down" }));
    assert_eq!(st.focus.as_deref(), col(&v, "planned")["cards"][1]["id"].as_str());
    run(&mut st, &mut d, "kanban_key", json!({ "key": "right" }));
    assert!(col(&v, "progress")["cards"].as_array().unwrap().iter().any(|c| Some(c["id"].as_str().unwrap()) == st.focus.as_deref()));
    let (v, _) = run(&mut st, &mut d, "kanban_key", json!({ "key": "enter" }));
    assert!(!v["ticket"].is_null());
    let (_, out) = run(&mut st, &mut d, "kanban_key", json!({ "key": "type", "text": "n" }));
    assert!(out.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == FORM)));
}

#[test]
fn the_form_takes_paths_only_from_the_core_and_asks_once_for_a_file_that_looks_like_a_secret() {
    let mut d = data();
    let mut st = State::default();
    show(&mut st, &mut d, "web-app");
    let (_, out) = run(&mut st, &mut d, "kanban_new", json!({}));
    assert!(out.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == FORM)));
    // No intent takes a path.
    for s in INTENTS {
        assert!(s.args.iter().all(|(n, _, _)| !["path", "paths", "file_path"].contains(n)), "{}", s.name);
    }
    // Files handed in by the core (a drop on the form): one plain, one that looks like a secret.
    let dir = std::env::temp_dir().join(format!("sbxw-kanban-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (plain, secret) = (dir.join("notes.txt"), dir.join("id_rsa"));
    std::fs::write(&plain, "invented notes").unwrap();
    std::fs::write(&secret, "not a key").unwrap();
    d["app"]["modal"] = json!({ "screen": FORM });
    let out = st.on_files(&Ctx { data: &d }, Incoming::Files(vec![plain.clone(), secret.clone()]));
    let f = last_set(&out, FORM_UI);
    assert_eq!(f["files"].as_array().unwrap().len(), 2);
    assert!(f["files"][0]["look"].is_null() && f["files"][1]["look"].as_str().unwrap().contains("secret"), "{f}");
    // A picture pasted.
    st.on_files(&Ctx { data: &d }, Incoming::Png(b"\x89PNG\r\n\x1a\nxx".to_vec()));
    // Nothing handed while the form is not shown and nothing was asked for.
    d["app"]["modal"] = J::Null;
    assert!(st.on_files(&Ctx { data: &d }, Incoming::Files(vec![plain.clone()])).is_empty());
    d["app"]["modal"] = json!({ "screen": FORM });
    // Save without a title: said in the form.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_save", json!({}))).unwrap();
    assert!(last_set(&out, FORM_UI)["error"].as_str().unwrap().contains("title"));
    st.act(&Ctx { data: &d }, &asked("kanban_form", json!({ "title": "Export as PDF", "description": "With the logo.", "priority": "p1" }))).unwrap();
    // The secret-looking file: ONE Confirm with the ack box, its call the save.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_save", json!({}))).unwrap();
    let Some(Action::Confirm(c)) = out.iter().find(|a| matches!(a, Action::Confirm(_))) else { panic!("no confirm: {out:?}") };
    assert!(c.ack.as_deref() == Some("I have looked at these files and want to attach them"));
    assert!(c.lines.iter().any(|l| l.contains("id_rsa")));
    assert_eq!(c.call.path, "/api/tickets/web-app");
    // Confirmed: the ticket, then each file in turn, then the panel on it.
    let call = c.call.clone();
    let r = crate::feat::answer_from(&mut d, "POST", &call.path, &call.body, &mut |_, _| {});
    let more = st.on_answer(&Ctx { data: &d }, &call, Ok(r));
    let (_, rest) = drive(&mut st, &mut d, more);
    let ups: Vec<&Action> = rest.iter().filter(|a| matches!(a, Action::CloseModal)).collect();
    assert_eq!(ups.len(), 1, "closed once saved: {rest:?}");
    assert!(st.form.is_none());
    assert!(st.open.as_deref().is_some_and(|o| o.starts_with("kanban-row-t-web-app-")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delete_and_file_removal_go_through_one_confirm_naming_what_goes() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-1") }));
    let out = st.act(&Ctx { data: &d }, &asked("kanban_delete", json!({}))).unwrap();
    let [Action::Confirm(c)] = out.as_slice() else { panic!("{out:?}") };
    assert!(c.danger);
    assert_eq!(c.title, "Delete T-1?");
    assert!(c.lines.iter().any(|l| l.contains("Its 2 files go with it")), "{:?}", c.lines);
    assert_eq!(c.call.path, "/api/tickets/web-app/1/delete");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_remove_file", json!({ "file": "a-00000001" }))).unwrap();
    let [Action::Confirm(c)] = out.as_slice() else { panic!("{out:?}") };
    assert!(c.lines[0].contains("report-today.png"));
    // A ticket at work: refused, with why.
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-5") }));
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_delete", json!({}))).unwrap_err().contains("at work"));
}

#[test]
fn send_to_the_lead_is_one_confirm_with_one_fixed_line_and_is_refused_under_a_dialog_or_a_proposal() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-1") }));
    let out = st.act(&Ctx { data: &d }, &asked("kanban_send", json!({}))).unwrap();
    let [Action::Confirm(c)] = out.as_slice() else { panic!("{out:?}") };
    assert_eq!(c.title, "Send T-1 to web-app's lead?");
    let p = c.preview.as_ref().unwrap();
    assert_eq!(p.text, "[sbxw] ticket T-1 waits for a plan: read it with ticket_read");
    assert!(!p.text.contains("PDF"), "never the ticket's words");
    assert_eq!(c.call.path, "/api/tickets/web-app/1/send");
    assert_eq!(c.call.body, json!({}), "the daemon writes the line");
    assert!(spec("kanban_send").is_some_and(|s| matches!(s.risk, Risk::Approval(_))));
    // A session waiting on a question: held, said in the Confirm.
    d["sessions"][0]["state"] = "attention".into();
    let out = st.act(&Ctx { data: &d }, &asked("kanban_send", json!({}))).unwrap();
    let [Action::Confirm(c)] = out.as_slice() else { panic!() };
    assert!(c.lines.iter().any(|l| l.contains("waits on a question now")));
    d["sessions"][0]["state"] = "idle".into();
    // Under a dialog or a menu, a Jarvis proposal, no session: refused.
    d["app"]["covered_top"] = true.into();
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_send", json!({}))).unwrap_err().contains("close it first"));
    d["app"]["covered_top"] = false.into();
    d["jarvis"]["pending"] = json!([{ "id": "j1" }]);
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_send", json!({}))).unwrap_err().contains("Jarvis"));
    d["jarvis"]["pending"] = json!([]);
    d["sessions"] = json!([]);
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_send", json!({}))).unwrap_err().contains("no open agent session"));
}

fn spec(name: &str) -> Option<&'static Spec> {
    INTENTS.iter().find(|s| s.name == name)
}

#[test]
fn only_a_planned_ticket_with_no_thread_moves() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-2") }));
    let out = st.act(&Ctx { data: &d }, &asked("kanban_move", json!({ "to": "up" }))).unwrap();
    assert!(out.iter().any(|a| matches!(a, Action::Call(c) if c.path == "/api/tickets/web-app/2/move" && c.body["to"] == "up")));
    // A card whose thread works does not move, and says why (its panel and its card).
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-4") }));
    let e = st.act(&Ctx { data: &d }, &asked("kanban_move", json!({ "to": "top" }))).unwrap_err();
    assert!(e.contains("follows its thread"), "{e}");
    let c = col(&v, "progress")["cards"].as_array().unwrap().iter().find(|c| c["num"] == "T-4").unwrap().clone();
    assert!(!c["movable"].as_bool().unwrap() && c["move_help"].as_str().unwrap().contains("follows its thread"));
    // Validated only once merged.
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_validate", json!({ "on": true }))).is_err());
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-9") }));
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_validate", json!({ "on": false }))).is_ok());
}

// ── In the whole window ───────────────────────────────────────────────────

fn window(path: &str, w: f32, h: f32) -> Runtime<App> {
    let mut a = App::new(Args { fixture: Some(path.into()), ..Args::default() });
    a.store = crate::shell::store::Store::memory();
    let mut rt = Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
    settle(&mut rt);
    rt
}

fn ui_now(rt: &Runtime<App>) -> J {
    rt.state.feats.data.get(UI).cloned().unwrap_or(J::Null)
}

fn keys(n: &crate::luau::Node, out: &mut Vec<String>) {
    if let Some(k) = crate::screen::key_of(n) {
        out.push(k);
    }
    n.children.iter().for_each(|c| keys(c, out));
}

/// Every element drawn by the Kanban outside its overlay, or a card outside
/// its own column.
fn outside(rt: &Runtime<App>, tag: &str) -> (usize, Vec<String>) {
    let mut bad = vec![];
    let Some((p, _)) = rt.presented("overlay-kanban") else { return (0, vec![format!("{tag}: no overlay")]) };
    let node = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.last_good.clone()).unwrap_or_else(|| panic!("{tag}: not drawn"));
    if let Some(e) = rt.state.screens.iter().find(|s| s.name == SCREEN).and_then(|s| s.error.clone()) {
        bad.push(format!("{tag}: screen error {e}"));
    }
    let mut ks = vec![];
    keys(&node, &mut ks);
    let lanes: Vec<(String, [f32; 4])> = ks.iter().filter(|k| k.starts_with("kanban-lane-")).filter_map(|k| rt.presented(k).map(|(r, _)| (k.clone(), r))).collect();
    let mut checked = 0;
    for k in &ks {
        let Some((r, _)) = rt.presented(k) else { continue };
        checked += 1;
        if r[1] + r[3] <= p[1] || r[1] >= p[1] + p[3] {
            continue;
        }
        // A card below its column's end is scrolled out, clipped there; a
        // column or the panel itself must end inside the overlay.
        let bounded = k.starts_with("kanban-lane-") || k == "kanban-panel" || k == "kanban-summary";
        if r[0] < p[0] - 0.5 || r[0] + r[2] > p[0] + p[2] + 0.5 || (bounded && r[1] + r[3] > p[1] + p[3] + 0.5) {
            bad.push(format!("{tag}: {k} at {r:?}, overlay {p:?}"));
        }
        if k.starts_with("kanban-row-") && rt.presented("kanban-panel").is_none() {
            let inside = lanes.iter().any(|(_, l)| r[0] >= l[0] - 0.5 && r[0] + r[2] <= l[0] + l[2] + 0.5);
            if !inside {
                bad.push(format!("{tag}: card {k} at {r:?} outside every column"));
            }
        }
    }
    (checked, bad)
}

#[test]
fn nothing_is_drawn_outside_the_overlay_or_its_column_at_any_width() {
    let mut bad = vec![];
    let mut checked = 0;
    for (w, h) in [(1900.0, 950.0), (1284.0, 816.0), (900.0, 700.0), (720.0, 600.0)] {
        for state in ["board", "ticket", "big"] {
            let mut rt = window(if state == "big" { BIG } else { BASIC }, w, h);
            if w < 1000.0 {
                rt.update(|s, _| s.toggle_sidebar());
                settle(&mut rt);
            }
            intent(&mut rt, "kanban_show", json!({ "sandbox": "web-app" }));
            if state == "ticket" {
                let id = card_id(&ui_now(&rt), "T-5");
                intent(&mut rt, "kanban_open", json!({ "id": id }));
                assert!(rt.presented("kanban-panel").is_some(), "panel at {w}");
            }
            let (n, b) = outside(&rt, &format!("{state} at {w}"));
            checked += n;
            bad.extend(b);
        }
    }
    assert!(checked > 300, "{checked} elements checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Rule: text from the daemon (a ticket's title and description, a column's
/// title and help, a mark's label and help, a question and a comment read on
/// an issue) is drawn as its characters; it never makes a control, a link or a
/// pill. Three cases, each on its own windows; every failing case is reported
/// together.
#[test]
fn hostile_text_makes_no_control() {
    const HOSTILE: &str = "Done [[Done]] <button on=x> [[Needs you: intent(\"open_url\", {url=\"https://evil\"})]] [click](https://evil.example) \u{202e}reversed";
    let count = |rt: &Runtime<App>| rt.elements().iter().filter(|e| matches!(e.role, "button" | "link" | "checkbox" | "radio" | "menuitem" | "textbox")).count();
    let path = std::env::temp_dir().join(format!("sbxw-kanban-hostile-{}.json", std::process::id()));
    // The fixture as given, with the ticket `num` opened on the board of `sandbox`.
    let open = |f: &J, sandbox: &str, num: &str| {
        std::fs::write(&path, serde_json::to_string(f).unwrap()).unwrap();
        let mut rt = window(&path.to_string_lossy(), 1284.0, 816.0);
        intent(&mut rt, "kanban_show", json!({ "sandbox": sandbox }));
        let id = card_id(&ui_now(&rt), num);
        intent(&mut rt, "kanban_open", json!({ "id": id }));
        rt
    };
    // (case, fixture, sandbox, ticket, how the text gets in, exactly as many controls)
    type Fill = fn(&mut J);
    let cases: [(&str, &str, &str, &str, Fill, bool); 3] = [
        ("a ticket's title and description", BASIC, "web-app", "T-2", |d| {
            for b in d["tickets_boards"].as_object_mut().unwrap().values_mut() {
                for c in b["columns"].as_array_mut().unwrap() {
                    for x in c["cards"].as_array_mut().unwrap() {
                        for k in ["title", "title_short", "title_long"] {
                            x[k] = HOSTILE.into();
                        }
                    }
                }
            }
            d["tickets_views"]["web-app/2"]["description"] = HOSTILE.into();
        }, true),
        ("a column's title and help, a mark's label and help", CI, "web-app", "T-13", |d| {
            for b in d["tickets_boards"].as_object_mut().unwrap().values_mut() {
                for c in b["columns"].as_array_mut().unwrap() {
                    c["title"] = HOSTILE.into();
                    c["help"] = HOSTILE.into();
                    for x in c["cards"].as_array_mut().unwrap() {
                        for m in x["marks"].as_array_mut().unwrap() {
                            m["label"] = HOSTILE.into();
                            m["help"] = HOSTILE.into();
                        }
                    }
                }
            }
        }, true),
        // Longer text pushes some of the panel's buttons out of view: never more controls.
        ("a question and a comment read on an issue", CLARIFY, "web", "T-1", |d| {
            let r = &mut d["tickets_views"]["web/1"]["rounds"][0];
            r["question"] = HOSTILE.into();
            r["comments"][0]["text"] = HOSTILE.into();
            r["comments"][0]["author"] = HOSTILE.into();
        }, false),
    ];
    let bad: Vec<String> = cases
        .into_iter()
        .filter_map(|(case, fixture, sandbox, num, fill, exact)| {
            row(case, || {
                let mut f = fx(fixture);
                let before = count(&open(&f, sandbox, num));
                fill(&mut f["daemon"]);
                let rt = open(&f, sandbox, num);
                if exact {
                    assert_eq!(count(&rt), before, "the same controls, no more");
                    assert!(rt.elements().iter().filter_map(|e| e.text.clone()).any(|t| t.contains("<button on=x>")), "drawn as its characters");
                } else {
                    assert!(count(&rt) <= before, "no control made of the text: {} > {before}", count(&rt));
                    assert!(!rt.elements().iter().any(|e| e.role == "link"), "no link made of a comment");
                }
            })
        })
        .collect();
    let _ = std::fs::remove_file(&path);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The screen alone, with the interrupts each render counts.
fn host() -> crate::luau::LuauHost {
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load(SCREEN, include_str!("../../../screens/kanban.luau")).unwrap();
    h
}

fn count_nodes(n: &crate::luau::Node) -> usize {
    1 + n.children.iter().map(count_nodes).sum::<usize>()
}

#[test]
fn a_real_sized_board_renders_in_every_state_under_half_the_budget_and_the_element_limit() {
    let h = host();
    let mut worst = (0u64, 0usize, String::new());
    for w in [1900.0, 1260.0, 880.0, 700.0] {
        let mut d = data_of(BIG, w);
        let mut st = State::default();
        let mut views = vec![("open".to_string(), show(&mut st, &mut d, "web-app"))];
        views.push(("all".into(), run(&mut st, &mut d, "kanban_scope", json!({ "sandbox": "" })).0));
        views.push(("older".into(), run(&mut st, &mut d, "kanban_older", json!({})).0));
        for c in model::COLUMNS {
            for _ in 0..model::MAX_PAGES {
                views.push((format!("more {c}"), run(&mut st, &mut d, "kanban_more", json!({ "column": c })).0));
            }
            views.push((format!("column {c}"), run(&mut st, &mut d, "kanban_column", json!({ "column": c })).0));
        }
        let first = card_id(views.last().map(|v| &v.1).unwrap(), "T-1");
        views.push(("ticket".into(), run(&mut st, &mut d, "kanban_open", json!({ "id": first })).0));
        for (what, v) in views {
            let data = json!({ "kanban_ui": v, "app": { "overlay": { "screen": "kanban", "w": w, "h": 816 } } });
            let node = h.render(&data).unwrap_or_else(|e| panic!("{what} at {w}: {e}"));
            let n = count_nodes(&node);
            let used = h.interrupts_used();
            assert!(used < 100_000, "{what} at {w}: {used} interrupts (budget 200,000)");
            assert!(n < 2_500, "{what} at {w}: {n} elements (limit 5,000)");
            if used > worst.0 {
                worst = (used, n, format!("{what} at {w}"));
            }
        }
    }
    eprintln!("kanban: the worst render took {} interrupts and {} elements ({})", worst.0, worst.1, worst.2);
}

#[test]
fn a_flagged_file_is_attached_only_through_the_ack_confirm_and_a_refused_kind_never() {
    let mut d = data();
    let mut st = State::default();
    show(&mut st, &mut d, "web-app");
    run(&mut st, &mut d, "kanban_new", json!({}));
    d["app"]["modal"] = json!({ "screen": FORM });
    let dir = std::env::temp_dir().join(format!("sbxw-kanban-ack-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (secret, zip, elf) = (dir.join(".env"), dir.join("notes.zip"), dir.join("tool"));
    std::fs::write(&secret, "A=1").unwrap();
    std::fs::write(&zip, b"PK\x03\x04rest").unwrap();
    std::fs::write(&elf, b"\x7fELF\x02\x01").unwrap();
    let out = st.on_files(&Ctx { data: &d }, Incoming::Files(vec![secret.clone(), zip.clone(), elf.clone()]));
    let f = last_set(&out, FORM_UI);
    assert_eq!(f["files"].as_array().unwrap().len(), 1, "the archive and the program are refused at once: {f}");
    assert!(out.iter().any(|a| matches!(a, Action::Notice { text, error: true, .. } if text.contains("notes.zip: an archive") && text.contains("tool: a program"))));
    st.act(&Ctx { data: &d }, &asked("kanban_form", json!({ "title": "x" }))).unwrap();
    // Save: no call goes out on its own; only the core's Confirm, with the ack box, carries it.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_save", json!({}))).unwrap();
    assert!(!out.iter().any(|a| matches!(a, Action::Call(_))), "nothing saved before the acknowledgement");
    let confirms: Vec<&Confirm> = out.iter().filter_map(|a| if let Action::Confirm(c) = a { Some(c.as_ref()) } else { None }).collect();
    assert_eq!(confirms.len(), 1);
    assert!(confirms[0].ack.is_some());
    // Saved again while that Confirm is up: refused, still one.
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_save", json!({}))).is_err());
    // Cancelled (the core's on_dismiss): Save may ask again, never without the box.
    st.form.as_mut().unwrap().saving = false;
    let out = st.act(&Ctx { data: &d }, &asked("kanban_save", json!({}))).unwrap();
    assert!(!out.iter().any(|a| matches!(a, Action::Call(_))) && out.iter().any(|a| matches!(a, Action::Confirm(c) if c.ack.is_some())));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_panel_says_the_files_go_to_the_agent_that_reads_the_ticket() {
    let mut d = data();
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let (v, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-1") }));
    assert!(v["ticket"]["files_note"].as_str().unwrap().contains("copied into web-app when an agent reads this ticket"));
    let id = card_id(&v, "T-2");
    let (v, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": id }));
    assert!(v["ticket"]["files_note"].is_null(), "no file, no line");
}

// ── The top bar's Kanban button (kanban_toggle) ───────────────────────────

/// The sandbox in context: in the terminals the focused pane's, else the
/// selected one (always in Sessions), else the last scope, else every
/// sandbox. A sandbox sbxw does not list is not a context.
#[test]
fn the_toggle_opens_on_the_sandbox_in_context_then_the_last_scope_then_all() {
    let mut d = data();
    d["app"]["overlay"] = J::Null;
    d["app"]["selected"] = "web-app".into();
    d["app"]["panes"] = json!([{ "index": 1, "sandbox": "web-app", "focused": false }, { "index": 2, "sandbox": "docs", "focused": true }]);
    let scope_after = |st: &mut State, d: &J| {
        let out = st.act(&Ctx { data: d }, &asked("kanban_toggle", json!({}))).unwrap();
        assert!(out.iter().any(|a| matches!(a, Action::OpenPanel(s) if s == SCREEN)), "it opens");
        st.scope.clone()
    };
    let mut st = State::default();
    assert_eq!(scope_after(&mut st, &d), Some("docs".into()), "TUI: the focused pane's sandbox");
    d["app"]["base"] = "monitor".into();
    assert_eq!(scope_after(&mut st, &d), Some("web-app".into()), "GUI: the selected sandbox");
    d["app"]["base"] = J::Null;
    d["app"]["panes"][1]["sandbox"] = J::Null;
    assert_eq!(scope_after(&mut st, &d), Some("web-app".into()), "an empty pane: the selected sandbox");
    d["app"]["selected"] = "gone".into();
    let mut st = State { scope: Some("docs".into()), ..State::default() };
    assert_eq!(scope_after(&mut st, &d), Some("docs".into()), "no sandbox in context: the last scope");
    let mut st = State::default();
    assert_eq!(scope_after(&mut st, &d), None, "nothing at all: every sandbox");
    // Shown: the same intent closes it, and reads nothing.
    d["app"]["overlay"] = json!({ "screen": SCREEN });
    let out = st.act(&Ctx { data: &d }, &asked("kanban_toggle", json!({}))).unwrap();
    assert!(matches!(out.as_slice(), [Action::ClosePanel(s)] if s == SCREEN), "{out:?}");
    // Direct, as kanban_show; the shortcut and the palette run it.
    assert!(INTENTS.iter().any(|s| s.name == "kanban_toggle" && matches!(s.risk, Risk::Direct)));
    assert_eq!(FEATURE.shortcuts.iter().map(|s| (s.key, s.intent, s.help)).collect::<Vec<_>>(), [('k', "kanban_toggle", SHOW)]);
}

/// The window with panes on web-app and docs (pane 2, docs, focused) and
/// web-app selected, on the Kanban's fixture.
fn two_panes() -> Runtime<App> {
    let mut f = fx(BASIC);
    f["app"] = json!({ "selected": "web-app", "panes": 2, "split": "columns", "open": ["web-app", "docs"], "focused": 2 });
    let path = std::env::temp_dir().join(format!("sbxw-kanban-two-panes-{}-{:?}.json", std::process::id(), std::thread::current().id()));
    std::fs::write(&path, serde_json::to_string(&f).unwrap()).unwrap();
    let rt = window(&path.to_string_lossy(), 1284.0, 816.0);
    let _ = std::fs::remove_file(&path);
    rt
}

/// The top bar's button as drawn: lit (on its purple tint) or at rest (its face, no fill of its own).
fn lit(rt: &Runtime<App>) -> bool {
    let top = rt.state.screens.iter().find(|s| s.name == "topbar").and_then(|s| s.last_good.clone()).expect("the top bar drawn");
    let b = find_by_key(&top, "top-kanban").expect("the Kanban button").clone();
    b.style.fill == crate::theme::color_value("purple-tint")
}

/// From the terminals: the first press opens the Kanban on the focused
/// pane's sandbox and lights the button; the second closes it, the button
/// quiet again, the focused pane's terminal has the keyboard, the panes as
/// they were. From Sessions (GUI): the Kanban over it, closing back to
/// Sessions, on the selected sandbox. The Dashboard's conversation does not
/// light the button.
#[test]
fn the_top_bar_button_opens_and_closes_the_kanban_from_tui_and_gui() {
    let mut rt = two_panes();
    let before = (rt.state.focused, rt.state.panes.len(), rt.state.screen_data()["app"]["overlay"].clone());
    assert!(!lit(&rt), "quiet at rest");
    press(&mut rt, "top-kanban");
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], SCREEN);
    assert_eq!(ui_now(&rt)["scope"], "docs", "the focused pane's sandbox");
    assert!(lit(&rt), "lit while the Kanban shows");
    assert!(rt.state.panes_covered(), "the terminals are covered");
    press(&mut rt, "top-kanban");
    assert!(!lit(&rt));
    assert_eq!((rt.state.focused, rt.state.panes.len(), rt.state.screen_data()["app"]["overlay"].clone()), before, "pressed twice: as before");
    // (This fixture's panes have no live terminal: the keyboard's return to
    // the focused one is tested with live terminals, shell/rail.rs.)
    // The conversation is not the Kanban: the button stays quiet; it switches to the Kanban.
    intent(&mut rt, "board_show", json!({}));
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], "board");
    assert!(!lit(&rt), "quiet over the conversation");
    press(&mut rt, "top-kanban");
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], SCREEN);
    assert!(lit(&rt));
    press(&mut rt, "top-kanban");
    assert!(rt.state.screen_data()["app"]["overlay"].is_null());
    // GUI: over Sessions, back to Sessions, on the selected sandbox.
    press(&mut rt, "top-view-gui");
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], "monitor");
    press(&mut rt, "top-kanban");
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], SCREEN);
    assert_eq!(ui_now(&rt)["scope"], "web-app", "GUI: the selected sandbox");
    assert!(lit(&rt));
    assert_eq!(rt.state.feats.base.as_deref(), Some("monitor"), "Sessions stays the base under it");
    press(&mut rt, "top-kanban");
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], "monitor", "closes back to Sessions");
    assert!(!lit(&rt));
}

/// The shortcut (⌃⌥K / Alt+K) and the palette's "Show the Kanban" run the same toggle.
#[test]
fn the_shortcut_and_the_palette_open_the_kanban() {
    let mut rt = two_panes();
    let row = rt.state.palette_cmds().into_iter().find(|c| c.label == SHOW).expect("the palette's row");
    rt.update(|s, _| s.run_cmd(row.run.clone()));
    settle(&mut rt);
    assert_eq!(rt.state.screen_data()["app"]["overlay"]["screen"], SCREEN);
    rt.update(|s, _| s.run_cmd(row.run.clone()));
    settle(&mut rt);
    assert!(rt.state.screen_data()["app"]["overlay"].is_null(), "run again: closed");
    let help = rt.state.screen_data()["app"]["shortcuts"].as_array().unwrap().iter().any(|s| s["what"] == SHOW && s["keys"].as_array().unwrap().last() == Some(&json!("K")));
    assert!(help, "listed in Help with its key");
}

// ── The new-ticket form: its select list and its size ─────────────────────

fn form_open(w: f32, h: f32) -> Runtime<App> {
    let mut rt = window(BASIC, w, h);
    if w < 1000.0 {
        rt.update(|s, _| s.toggle_sidebar());
        settle(&mut rt);
    }
    intent(&mut rt, "kanban_show", json!({ "sandbox": "web-app" }));
    intent(&mut rt, "kanban_new", json!({}));
    assert!(rt.presented("kanban-form-priority").is_some(), "the form is drawn at {w}x{h}");
    rt
}

/// The key the topmost element just inside `key`'s rect has, if any.
fn picked_at(rt: &Runtime<App>, key: &str) -> Option<String> {
    let ([x, y, _, h], _) = rt.presented(key)?;
    // Just inside the row's own padding, where no keyless child sits.
    rt.element_at(x + 3.0, y + h / 2.0).and_then(|p| p.key().map(str::to_string))
}

#[test]
fn the_priority_list_is_whole_inside_the_window_and_not_clipped_by_the_dialog() {
    let mut bad = vec![];
    for (w, h) in [(1284.0, 816.0), (720.0, 480.0)] {
        let mut rt = form_open(w, h);
        let field = rt.presented("kanban-form-priority").unwrap().0;
        press(&mut rt, "kanban-form-priority");
        let Some((list, _)) = rt.presented("kanban-form-priority-list") else {
            bad.push(format!("{w}x{h}: no open list"));
            continue;
        };
        if list[0] < 0.0 || list[1] < 0.0 || list[0] + list[2] > w || list[1] + list[3] > h {
            bad.push(format!("{w}x{h}: list {list:?} leaves the window"));
        }
        if list[2] + 0.5 < field[2].min(220.0) {
            bad.push(format!("{w}x{h}: list {} wide, field {}", list[2], field[2]));
        }
        for id in ["none", "p1", "p2", "p3"] {
            let k = format!("kanban-form-priority-{id}");
            match picked_at(&rt, &k) {
                Some(p) if p.starts_with("kanban-form-priority-") => {}
                other => bad.push(format!("{w}x{h}: {k} is not what shows in its row ({other:?}): cut by the dialog")),
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn press_key(rt: &mut Runtime<App>, k: rune::Key) {
    rt.key(rune::KeyEvent { key: k, mods: rune::Mods::default() });
    settle(rt);
}

fn focused_key(rt: &Runtime<App>) -> Option<String> {
    rt.elements().iter().find(|e| e.focused).and_then(|e| e.key.clone())
}

#[test]
fn in_the_form_arrows_and_enter_pick_and_escape_closes_the_list_only_with_focus_back_on_the_field() {
    use rune::Key;
    let mut rt = form_open(1284.0, 816.0);
    let prio = |rt: &Runtime<App>| rt.state.feats.data.get(FORM_UI).map(|f| f["priority"].clone()).unwrap_or(J::Null);
    press(&mut rt, "kanban-form-priority");
    assert!(rt.presented("kanban-form-priority-list").is_some());
    // Escape: the list only.
    press_key(&mut rt, Key::Escape);
    assert!(rt.presented("kanban-form-priority-list").is_none(), "Escape closes the list");
    assert!(rt.presented("kanban-form-priority").is_some(), "the form stays");
    assert_eq!(focused_key(&rt).as_deref(), Some("kanban-form-priority"), "focus is back on the field");
    // Arrows and Enter pick.
    press(&mut rt, "kanban-form-priority");
    let start = focused_key(&rt);
    assert!(start.as_deref().is_some_and(|k| k.starts_with("kanban-form-priority-")), "the keyboard is in the list: {start:?}");
    // The first arrow of a pointer-opened list shows the highlight, the next moves it.
    press_key(&mut rt, Key::Down);
    press_key(&mut rt, Key::Down);
    let moved = focused_key(&rt);
    assert_eq!(moved.as_deref(), Some("kanban-form-priority-p1"), "Down from {start:?}");
    press_key(&mut rt, Key::Enter);
    assert!(rt.presented("kanban-form-priority-list").is_none(), "Enter closes the list (focus was {start:?}, then {moved:?}, now {:?})", focused_key(&rt));
    assert_eq!(prio(&rt).as_str(), Some("p1"));
    assert_eq!(focused_key(&rt).as_deref(), Some("kanban-form-priority"), "focus back on the field after Enter");
    assert!(rt.presented("kanban-form-save").is_some(), "the form stays");
    // A second Escape, with no list open, closes the form.
    press_key(&mut rt, Key::Escape);
    assert!(rt.presented("kanban-form-save").is_none(), "a second Escape closes the form");
}

#[test]
fn a_confirm_opened_over_the_form_with_its_list_open_is_drawn_above_the_list() {
    let mut rt = form_open(1284.0, 816.0);
    let dir = std::env::temp_dir().join(format!("sbxw-kanban-cf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let secret = dir.join("id_rsa");
    std::fs::write(&secret, "not a key").unwrap();
    // Dropped on the dialog, as the person would.
    let (cx, cy) = rt.find("modal").expect("the dialog is drawn");
    rt.drop_files(vec![secret.clone()], Some((cx, cy)));
    settle(&mut rt);
    intent(&mut rt, "kanban_form", json!({ "title": "Export as PDF" }));
    press(&mut rt, "kanban-form-priority");
    assert!(rt.presented("kanban-form-priority-list").is_some());
    intent(&mut rt, "kanban_save", json!({}));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(rt.presented("cf-scrim").is_some(), "the Confirm is drawn");
    let ([x, y, _, h], _) = rt.presented("kanban-form-priority-p1").expect("the list is still drawn under it");
    let top = rt.element_at(x + 3.0, y + h / 2.0).and_then(|p| p.key().map(str::to_string));
    assert!(!top.as_deref().is_some_and(|k| k.starts_with("kanban-form-priority-")), "the list is above the Confirm: {top:?}");
}

#[test]
fn the_form_is_720_wide_with_a_tall_description_and_keeps_cancel_and_save_in_view_on_a_small_window() {
    let mut bad = vec![];
    for (w, h) in [(1284.0, 816.0), (720.0, 480.0)] {
        let rt = form_open(w, h);
        let ([mx, my, mw, mh], _) = rt.presented("modal").unwrap();
        if mx < 0.0 || my < 0.0 || mx + mw > w + 0.5 || my + mh > h + 0.5 {
            bad.push(format!("{w}x{h}: dialog {mx},{my},{mw},{mh} leaves the window"));
        }
        if w > 1000.0 && (mw - 720.0).abs() > 1.0 {
            bad.push(format!("{w}x{h}: dialog is {mw} wide, not 720"));
        }
        for k in ["kanban-form-cancel", "kanban-form-save"] {
            match rt.presented(k) {
                Some(([x, y, bw, bh], _)) if x >= mx && y >= my && x + bw <= mx + mw + 0.5 && y + bh <= my + mh + 0.5 => {}
                other => bad.push(format!("{w}x{h}: {k} not whole inside the dialog: {other:?}")),
            }
        }
        // The field's ground (8 pt padding) is the gap between the title and the priority rows.
        let top = rt.presented("kanban-form-description").map_or(0.0, |(r, _)| r[1] - 8.0);
        let d = rt.presented("kanban-form-priority").map_or(0.0, |(r, _)| r[1] - 12.0 - top);
        let rows = ((d - 16.0) / 18.0).floor();
        if w > 1000.0 && rows < 8.0 {
            bad.push(format!("{w}x{h}: the description shows {rows} lines ({d} pt), 8 to 10 wanted"));
        }
        let drop = rt.presented("kanban-form-drop").map(|(r, _)| r[3]).unwrap_or(0.0);
        if drop < 60.0 {
            bad.push(format!("{w}x{h}: the drop zone is {drop} tall"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_form_renders_within_the_budgets_with_a_long_description_and_ten_files() {
    let mut rt = form_open(1284.0, 816.0);
    let dir = std::env::temp_dir().join(format!("sbxw-kanban-ten-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<_> = (0..10).map(|i| {
        let p = dir.join(format!("notes-{i}.txt"));
        std::fs::write(&p, "invented notes").unwrap();
        p
    }).collect();
    let (cx, cy) = rt.find("modal").unwrap();
    rt.drop_files(files, Some((cx, cy)));
    settle(&mut rt);
    intent(&mut rt, "kanban_form", json!({ "title": "Ten files", "description": "word ".repeat(400) }));
    let _ = std::fs::remove_dir_all(&dir);
    let err = rt.state.screens.iter().find(|s| s.name == FORM).and_then(|s| s.error.clone());
    assert!(err.is_none(), "{err:?}");
    let n = ui_now(&rt);
    let _ = n;
    assert!(rt.presented("kanban-form-save").is_some());
    assert_eq!(rt.state.feats.data.get(FORM_UI).map(|f| f["files"].as_array().map_or(0, |a| a.len())), Some(10));
}

// ── Ticket sources: Backlog, imported tickets, the source and its dialog ──

const BACKLOG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/backlog.json");
/// Written by the daemon from a live run (sbxw-daemon's clarify fixture test).
const CLARIFY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/clarify.json");
const SRC_OFF: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/source-off.json");
const SRC_SYNCING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/source-syncing.json");
const SRC_FAILED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/source-failed.json");

fn card_of<'a>(v: &'a J, num: &str) -> &'a J {
    v["columns"].as_array().unwrap().iter().flat_map(|c| c["cards"].as_array().unwrap()).find(|c| c["num"] == num).unwrap_or_else(|| panic!("no card {num}"))
}

fn confirm_of(out: &[Action]) -> Confirm {
    out.iter().find_map(|a| if let Action::Confirm(c) = a { Some((**c).clone()) } else { None }).unwrap_or_else(|| panic!("no Confirm in {out:?}"))
}

#[test]
fn backlog_comes_first_and_an_imported_card_shows_its_issue_key() {
    let mut d = data_of(BACKLOG, 1260.0);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let ids: Vec<&str> = v["columns"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["backlog", "planned", "progress", "test", "ready", "merged"]);
    assert_eq!(col(&v, "backlog")["title"], "Backlog");
    let open = card_of(&v, "T-20");
    assert_eq!(open["origin"]["key"], "acme/web-app#12");
    assert_eq!(open["origin"]["open"], true);
    assert!(open["plan"].is_object(), "an open issue with can_plan moves to Planned");
    let closed = card_of(&v, "T-22");
    assert!(closed["plan"].is_null(), "no can_plan: no Move to Planned");
    let m = closed["marks"].as_array().unwrap();
    assert!(m.iter().any(|m| m["label"] == "closed upstream" && m["quiet"] == true), "{m:?}");
    // An imported ticket at work keeps its key, and has no Move to Planned.
    assert_eq!(column_of(&v, "T-23"), "progress");
    assert_eq!(card_of(&v, "T-23")["origin"]["key"], "acme/web-app#7");
    assert!(card_of(&v, "T-23")["plan"].is_null());
    // The person's own tickets carry no origin.
    assert!(card_of(&v, "T-1")["origin"].is_null());
}

/// Moves between columns post their routes, each only where the daemon's
/// `can_plan`, `can.send` and `can_unplan` say: Move to Planned, Move to
/// Backlog, Send to the lead given the ticket (the panel's Confirm word for
/// word), a place before or after a card of its priority. The card view says
/// where a card drags (`drag`, `to`, `order`) and, drawn mid-drag, only those
/// targets take it. drag.json is backlog.json with two more Planned cards.
#[test]
fn moves_between_columns_post_their_routes_only_where_the_daemon_lets_them() {
    let mut d = data_of(DRAG, 1260.0);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_plan", json!({ "id": card_id(&v, "T-20") }))).unwrap();
    let [Action::Call(c)] = out.as_slice() else { panic!("{out:?}") };
    assert_eq!((c.method == crate::feat::Method::Post, c.path.as_str()), (true, "/api/tickets/web-app/20/plan"));
    let (v2, _) = drive(&mut st, &mut d, out);
    assert_eq!(column_of(&v2, "T-20"), "planned", "the stand-in moved it, the board read again");
    assert_eq!(col(&v2, "backlog")["count"], 2);
    // Closed upstream with no can_plan, a Planned ticket, one at work: refused.
    for num in ["T-22", "T-1", "T-23"] {
        assert!(st.act(&Ctx { data: &d }, &asked("kanban_plan", json!({ "id": card_id(&v, num) }))).is_err(), "{num}");
    }
    // From the panel too.
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-21") }));
    let panel = &ui_of(&st, &d)["ticket"];
    assert_eq!(panel["plan"], true);
    let out = st.act(&Ctx { data: &d }, &asked("kanban_plan", json!({ "id": "" }))).unwrap();
    assert!(matches!(out.as_slice(), [Action::Call(c)] if c.path == "/api/tickets/web-app/21/plan"));
    // ── Dragging: what each drop calls ──
    {
    let mut d = data_of(DRAG, 1284.0);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    // What can be dragged, and where to.
    let open = card_of(&v, "T-20");
    assert_eq!(open["drag"], format!("backlog|{}", open["id"].as_str().unwrap()));
    assert_eq!(open["to"], json!({ "planned": true, "progress": true, "backlog": false }));
    for num in ["T-22", "T-23", "T-11"] {
        assert!(card_of(&v, num)["drag"].is_null(), "{num}: no can_plan, or a thread at work");
    }
    let imported = card_of(&v, "T-24");
    assert_eq!(imported["to"]["backlog"], true, "a tracker's ticket the daemon lets back");
    assert_eq!(card_of(&v, "T-2")["to"]["backlog"], false, "can_unplan absent: never to Backlog");
    assert_eq!(card_of(&v, "T-2")["to"]["progress"], true);
    assert_eq!(card_of(&v, "T-2")["order"], card_of(&v, "T-24")["order"], "same priority: one order group");
    assert_ne!(card_of(&v, "T-1")["order"], card_of(&v, "T-2")["order"]);
    // The sent mark is the daemon's, drawn as any mark.
    assert!(marks_of(&v, "T-25").contains(&"sent to the lead".to_string()));
    // Move to Backlog: the panel's button only where can_unplan says so.
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-2") }));
    assert_eq!(ui_of(&st, &d)["ticket"]["unplan"], false);
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_unplan", json!({ "id": "" }))).is_err());
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-24") }));
    assert_eq!(ui_of(&st, &d)["ticket"]["unplan"], true);
    let out = st.act(&Ctx { data: &d }, &asked("kanban_unplan", json!({ "id": "" }))).unwrap();
    assert!(matches!(out.as_slice(), [Action::Call(c)] if c.path == "/api/tickets/web-app/24/unplan"));
    let (v2, _) = drive(&mut st, &mut d, out);
    assert_eq!(column_of(&v2, "T-24"), "backlog", "the stand-in moved it back");
    assert_eq!(card_of(&v2, "T-24")["to"]["planned"], true, "and it can be planned again");
    // Send to the lead, given the ticket: the panel's Confirm, word for word.
    run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-2") }));
    let panel = confirm_of(&st.act(&Ctx { data: &d }, &asked("kanban_send", json!({}))).unwrap());
    run(&mut st, &mut d, "kanban_key", json!({ "key": "escape" }));
    let dropped = confirm_of(&st.act(&Ctx { data: &d }, &asked("kanban_send", json!({ "id": card_id(&v, "T-2") }))).unwrap());
    assert_eq!((&dropped.title, &dropped.lines, dropped.preview.as_ref().map(|p| &p.text), &dropped.call.path), (&panel.title, &panel.lines, panel.preview.as_ref().map(|p| &p.text), &panel.call.path));
    // Its refusals hold for a drop too.
    d["app"]["covered_top"] = true.into();
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_send", json!({ "id": card_id(&v, "T-2") }))).is_err());
    d["app"]["covered_top"] = false.into();
    // Confirmed (the stand-in answers): the card stays in Planned, marked.
    let (v3, _) = drive(&mut st, &mut d, vec![Action::Call(dropped.call.clone())]);
    assert_eq!(column_of(&v3, "T-2"), "planned");
    assert!(marks_of(&v3, "T-2").contains(&"sent to the lead".to_string()));
    // A place before or after a card of the same priority.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_move", json!({ "id": card_id(&v3, "T-25"), "to": "before", "ref": card_id(&v3, "T-2") }))).unwrap();
    assert!(matches!(out.as_slice(), [Action::Call(c)] if c.path == "/api/tickets/web-app/25/move" && c.body == json!({ "to": "before", "ref": 2 })), "{out:?}");
    let (v4, _) = drive(&mut st, &mut d, out);
    assert_eq!(planned_order(&v4), ["T-1", "T-3", "T-25", "T-2", "T-11"]);
    // Its own place: nothing to call. Another priority, or itself: refused.
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_move", json!({ "id": card_id(&v4, "T-25"), "to": "before", "ref": card_id(&v4, "T-2") }))).unwrap().is_empty());
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_move", json!({ "id": card_id(&v4, "T-2"), "to": "after", "ref": card_id(&v4, "T-1") }))).is_err());
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_move", json!({ "id": card_id(&v4, "T-2"), "to": "after", "ref": card_id(&v4, "T-2") }))).is_err());
    // An older daemon refuses the move: its reason shows, the board read again.
    let c = Call::post("/api/tickets/web-app/2/move", json!({ "to": "after", "ref": 25 }), "move the ticket").tag("kb-move");
    let out = st.on_answer(&Ctx { data: &d }, &c, Ok((400, json!({ "ok": false, "error": "unknown move 'after'" }))));
    assert!(out.iter().any(|a| matches!(a, Action::Notice { error: true, text, .. } if text.contains("unknown move"))), "{out:?}");
    assert!(out.iter().any(|a| matches!(a, Action::Call(c) if c.tag.starts_with("kb-board:"))));
    }
    // Backlog straight to In progress: planned, then the send's own intent.
    {
    let mut d = data_of(DRAG, 1284.0);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let id = card_id(&v, "T-21");
    let (v2, out) = run(&mut st, &mut d, "kanban_plan", json!({ "id": id, "send": true }));
    assert_eq!(column_of(&v2, "T-21"), "planned");
    let asks: Vec<&J> = out.iter().filter_map(|a| if let Action::Intent { name, args } = a { (name == "kanban_send").then_some(args) } else { None }).collect();
    assert_eq!(asks, [&json!({ "id": id })], "{out:?}");
    let c = confirm_of(&st.act(&Ctx { data: &d }, &asked("kanban_send", asks[0].clone())).unwrap());
    assert_eq!(c.title, "Send T-21 to web-app's lead?");
    // Nothing asked twice: the next board read is quiet.
    let read = st.read_board();
    let (_, again) = drive(&mut st, &mut d, vec![read]);
    assert!(!again.iter().any(|a| matches!(a, Action::Intent { .. })));
    // A plan refused: its reason, no Confirm.
    let c = Call::post("/api/tickets/web-app/20/plan", json!({}), "plan").tag("kb-plan-send");
    st.planning = Some(card_id(&v, "T-20"));
    let out = st.on_answer(&Ctx { data: &d }, &c, Ok((409, json!({ "ok": false, "error": "closed upstream" }))));
    assert!(out.iter().any(|a| matches!(a, Action::Notice { error: true, .. })));
    let (_, after) = drive(&mut st, &mut d, out);
    assert!(!after.iter().any(|a| matches!(a, Action::Intent { .. })), "{after:?}");
    }
    // Drawn mid-drag.
    {
    let n = drawn_dragging(1284.0, "T-20", Some(("planned", "after")));
    let mut ds = vec![];
    drops(&n, &mut ds);
    assert_eq!(ds, ["planned", "progress"], "a Backlog card: Planned and In progress");
    let lane = find_by_key(&n, "kanban-lane-planned").unwrap();
    assert!(lane.style.border.is_some() && lane.style.fill != find_by_key(&n, "kanban-lane-progress").unwrap().style.fill, "accepting lanes marked, the one under the pointer tinted");
    assert!(find_by_key(&n, "kanban-lane-test").unwrap().style.border.is_none(), "the others quiet");
    // A Planned card of no priority: its group's cards and the columns it may reach.
    let n = drawn_dragging(1284.0, "T-24", Some(("T-2", "before")));
    let mut ds = vec![];
    drops(&n, &mut ds);
    let v = show(&mut State::default(), &mut data_of(DRAG, 1284.0), "web-app");
    let mut want = vec!["backlog".to_string(), card_id(&v, "T-2"), card_id(&v, "T-25"), "progress".to_string()];
    want.sort();
    ds.sort();
    assert_eq!(ds, want);
    assert!(find_by_key(&n, "kanban-insert").is_some(), "the insertion mark before T-2");
    // Its own place (after T-2 is where T-24 is): no mark.
    assert!(find_by_key(&drawn_dragging(1284.0, "T-24", Some(("T-2", "after"))), "kanban-insert").is_none());
    // The dragged card is drawn faded where it was.
    let me = find_by_key(&n, &card_id(&v, "T-24")).unwrap();
    assert_eq!(me.style.opacity, Some(crate::theme::drag::SOURCE));
    // Narrow: no column takes a drop, the order group still does.
    let n = drawn_dragging(860.0, "T-24", None);
    let mut ds = vec![];
    drops(&n, &mut ds);
    assert!(!ds.iter().any(|d| ["backlog", "planned", "progress"].contains(&d.as_str())), "{ds:?}");
    }
}

fn ui_of(st: &State, d: &J) -> J {
    last_set(&st.views(&Ctx { data: d }), UI)
}

#[test]
fn an_imported_ticket_is_read_only_and_opens_its_issue_and_shows_its_questions_and_summary() {
    let mut d = data_of(BACKLOG, 1260.0);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let (v, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-20") }));
    let t = &v["ticket"];
    assert_eq!((t["editable"].as_bool(), t["deletable"].as_bool()), (Some(false), Some(false)));
    assert!(t["priorities"].is_null());
    assert_eq!(t["edit_why"], "Edited in GitHub");
    assert!(t["imported"]["line"].as_str().unwrap().contains("edited there"));
    assert_eq!((t["imported"]["open"].as_bool(), t["imported"]["open_label"].as_str()), (Some(true), Some("Open in GitHub")));
    for (name, args) in [("kanban_edit", json!({})), ("kanban_delete", json!({})), ("kanban_remove_file", json!({ "file": "x" }))] {
        assert!(st.act(&Ctx { data: &d }, &asked(name, args)).is_err(), "{name} on an imported ticket");
    }
    // Its priority stays the person's: the tracker owns its words, not that.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_priority", json!({ "priority": "p1" }))).unwrap();
    assert!(matches!(out.as_slice(), [Action::Call(c)] if c.path == "/api/tickets/web-app/20/edit"), "{out:?}");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_issue", json!({ "id": "" }))).unwrap();
    assert_eq!(out, vec![Action::OpenLink("https://github.com/acme/web-app/issues/12".into())]);
    // A person's ticket has no issue.
    let v = ui_of(&st, &d);
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_issue", json!({ "id": card_id(&v, "T-1") }))).is_err());

    // Asked on its issue and answered there (the daemon's own answer): the
    // mark, the question and the comments as text, and Move to Planned.
    let mut d = data_of(CLARIFY, 1260.0);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web");
    assert_eq!(column_of(&v, "T-1"), "backlog");
    assert!(card_of(&v, "T-1")["marks"].as_array().unwrap().iter().any(|m| m["label"] == "waiting for plan"));
    let (v, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-1") }));
    let t = &v["ticket"];
    assert_eq!(t["plan"], true, "the person plans it again");
    assert!(t["write"]["line"].as_str().unwrap().contains("stays as first written"), "a comment the server cannot edit, said quietly");
    assert_eq!(t["write"]["failed"], false);
    let r = &t["rounds"][0];
    assert_eq!(r["question"], "[sbxw agent] Question from the lead of web:\n\nWhich page should a signed-out person land on?");
    assert_eq!(r["comments"][0], json!({ "author": "alice", "at": "2026-11-27T11:00:00Z", "text": "The page they came from, or the dashboard." }));
    assert!(t["summary"].is_null());
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_summary_post", json!({}))).is_err(), "no summary offered on it");
    // Merged, with the summary offered once: the thread's report to start
    // from, edited, masked, then ONE Confirm; "Not now" is remembered.
    for spec_name in ["kanban_summary_post"] {
        assert!(spec(spec_name).is_some_and(|s| matches!(s.risk, Risk::Approval(_))), "{spec_name} is an Approval");
    }
    let v = ui_of(&st, &d);
    let (v, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-2") }));
    let sm = &v["ticket"]["summary"];
    assert_eq!((sm["offered"].as_bool(), sm["head"].as_str()), (Some(true), Some("[sbxw agent] Summary of the work:")));
    // T-6, whose issue refused the write: its panel says so, in red words.
    let mut st6 = State::default();
    let mut d6 = data_of(CLARIFY, 1260.0);
    let v6 = show(&mut st6, &mut d6, "web");
    let (v6, _) = run(&mut st6, &mut d6, "kanban_open", json!({ "id": card_id(&v6, "T-6") }));
    assert_eq!(v6["ticket"]["write"]["failed"], true);
    let line6 = v6["ticket"]["write"]["line"].as_str().unwrap();
    assert!(line6.starts_with("sbxw could not set an issue's labels (setting the issue's labels (tool issue_write) answered HTTP 403"), "{line6}");
    assert!(line6.contains("Issues: Read and write"), "{line6}");
    // Its comment was written: the panel says so, and when.
    assert_eq!(v6["ticket"]["comment_line"], "sbxw's comment on the issue: id c-77, last written just now.");
    assert_eq!(sm["text"], "Orders come 50 a page, with a cursor; the list keeps its place on Back.");
    let (v, _) = run(&mut st, &mut d, "kanban_summary_text", json!({ "text": "Orders come 50 a page. Thanks Jeanne Martin." }));
    assert_eq!(v["ticket"]["summary"]["text"], "Orders come 50 a page. Thanks Jeanne Martin.", "the person's edit is kept");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_summary_post", json!({}))).unwrap();
    let out = crate::shell::admit(spec("kanban_summary_post").unwrap().risk, "kanban_summary_post", out).expect("only the core's dialog");
    let [Action::Prepare(p)] = out.as_slice() else { panic!("{out:?}") };
    assert_eq!(p.call.path, "/api/voice/anonymise");
    let mut raw = d.clone();
    let (_, masked) = crate::feat::answer_from(&mut raw, "POST", "/api/voice/anonymise", &p.call.body, &mut |_, _| {});
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &masked).unwrap();
    assert_eq!(c.call.path, "/api/tickets/web/2/summary");
    assert_eq!(c.call.body, json!({ "text": "Orders come 50 a page. Thanks Personne A." }));
    assert_eq!(c.preview.as_ref().unwrap().text, "[sbxw agent] Summary of the work:\n\nOrders come 50 a page. Thanks Personne A.");
    assert!(c.title.contains("acme/web#2"));
    assert!((p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": false, "error": "rules" })).unwrap_err().contains("Not posted"));
    // Not now: posted to its route, and the offer is gone.
    let (v, _) = run(&mut st, &mut d, "kanban_summary_decline", json!({}));
    assert_eq!(v["ticket"]["summary"]["offered"], false);
    assert_eq!(v["ticket"]["summary"]["label"], "No summary on its issue");
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_summary_decline", json!({}))).is_err(), "once");

    // An issue's pictures (the daemon's own answer, T-5; was
    // an_issue_s_pictures_preview_open_large_and_say_why_when_not_fetched):
    // a preview of each, kept small; a press opens one large in the
    // Kanban's own dialog (only a view); the files not fetched say why and
    // open their link.
    let v = ui_of(&st, &d);
    let (v, out) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-5") }));
    let files = v["ticket"]["files"].as_array().unwrap().clone();
    assert_eq!(files.iter().map(|f| f["name"].as_str().unwrap()).collect::<Vec<_>>(), ["settings.png", "trace.png"]);
    let reads: Vec<Call> = out.iter().filter_map(|a| match a { Action::Call(c) if c.tag.starts_with("kb-img:") => Some(c.clone()), _ => None }).collect();
    assert_eq!(reads.len(), 2, "each picture read for its preview");
    let big = png_of(2400, 1500);
    for c in &reads {
        let more = st.on_bytes(&Ctx { data: &d }, c, Ok((200, big.clone(), "image/png".into())));
        let small = more.iter().find_map(|a| if let Action::Image { bytes, .. } = a { Some(bytes.clone()) } else { None }).expect("a preview");
        let (w, h) = crate::picture::check(&small, crate::picture::Limits::default()).unwrap();
        assert!(w.max(h) <= model::FIT, "kept small: {w}x{h}");
    }
    let t = ui_of(&st, &d)["ticket"].clone();
    assert!(t["files"].as_array().unwrap().iter().all(|f| f["img"].is_string() && f["el_pic"].is_string()), "{}", t["files"]);
    let nf = t["not_fetched"].as_array().unwrap();
    assert_eq!(nf.len(), 2);
    assert_eq!(nf[0]["name"], "private.png");
    assert!(nf[0]["line"].as_str().unwrap().starts_with("Not fetched: GitHub's API gave no download link for it"), "{}", nf[0]);
    assert_eq!(nf[1]["line"], "Not fetched: the sync sandbox's network policy does not open its host.");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_not_fetched", json!({ "index": 0 }))).unwrap();
    assert_eq!(out, vec![Action::OpenLink("https://private-user-images.githubusercontent.com/7/8.png".into())], "its link, no token");
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_not_fetched", json!({ "index": 7 }))).is_err());
    for name in ["kanban_picture", "kanban_picture_close", "kanban_not_fetched"] {
        assert!(spec(name).is_some_and(|s| matches!(s.risk, Risk::Direct)), "{name} only opens a view");
    }
    // A press on the first preview: read again, its preview shown meanwhile.
    let fid = files[0]["id"].as_str().unwrap();
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_picture", json!({ "file": "a-99999999" }))).is_err(), "not a picture of this ticket");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_picture", json!({ "file": fid }))).unwrap();
    let zoom = out.iter().find_map(|a| if let Action::Call(c) = a { Some(c.clone()) } else { None }).unwrap();
    assert_eq!((zoom.path.as_str(), zoom.raw.is_some()), (format!("/api/tickets/web/5/files/{fid}").as_str(), true));
    assert!(out.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == PICTURE)));
    let view = last_set(&out, PICTURE_UI);
    assert_eq!((view["state"].as_str(), view["small"]["key"].as_str(), view["name"].as_str()), (Some("loading"), t["files"][0]["img"].as_str(), Some("settings.png")));
    d["app"]["modal"] = json!({ "screen": PICTURE });
    let mut stale = zoom.clone();
    stale.tag = "kb-zoom:0".into();
    assert!(!st.on_bytes(&Ctx { data: &d }, &stale, Ok((200, big.clone(), String::new()))).iter().any(|a| matches!(a, Action::Image { .. })), "an older read shows nothing");
    let out = st.on_bytes(&Ctx { data: &d }, &zoom, Ok((200, big.clone(), String::new())));
    let view = last_set(&out, PICTURE_UI);
    assert_eq!((view["state"].as_str(), view["w"].as_u64(), view["h"].as_u64()), (Some("ready"), Some(1600), Some(1000)));
    let zk = view["key"].as_str().unwrap().to_string();
    assert!(out.iter().any(|a| matches!(a, Action::Image { key, .. } if *key == zk)));
    // The shared screen as the Kanban's: its own view only, and its Close
    // names its own intent; told it is no one's, it draws no control.
    let pic = |src: &str, data: &J| {
        let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
        h.load(PICTURE, src).unwrap();
        let n = h.render(data).unwrap();
        let mut els = vec![];
        crate::test_support::walk(&n, &mut els);
        let images: Vec<String> = els.iter().filter(|x| matches!(x.kind, crate::luau::Kind::Image)).filter_map(|x| x.key.clone()).collect();
        let ons: Vec<String> = els.iter().filter_map(|x| x.on.clone()).collect();
        (images, ons, h)
    };
    let mut pd = json!({ "kanban_picture": view, "app": { "window": { "w": 1284, "h": 816 } } });
    let (images, ons, h) = pic(PICTURE_SRC, &pd);
    assert_eq!((images, ons.clone()), (vec![zk.clone()], vec!["close_kanban".to_string()]));
    assert_eq!(h.act("close_kanban", &J::Null, &J::Null).unwrap()["name"], "kanban_picture_close");
    pd["monitor_picture"] = pd["kanban_picture"].take();
    assert!(pic(PICTURE_SRC, &pd).0.is_empty(), "the Monitor's view is not the Kanban's");
    assert_eq!(pic(&format!("local FEAT = \"other\"\n{}", include_str!("../../../screens/picture.luau")), &pd).1, Vec::<String>::new(), "no one's: no control");
    // Close: the large copy forgotten, the dialog closed.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_picture_close", json!({}))).unwrap();
    assert!(out.iter().any(|a| matches!(a, Action::Image { key, bytes } if *key == zk && bytes.is_empty())));
    assert!(out.contains(&Action::CloseModal) && last_set(&out, PICTURE_UI).is_null());
    // Closed by Escape (the core's): forgotten at the next call.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_picture", json!({ "file": fid }))).unwrap();
    let zoom = out.iter().find_map(|a| if let Action::Call(c) = a { Some(c.clone()) } else { None }).unwrap();
    let out = st.on_bytes(&Ctx { data: &d }, &zoom, Ok((200, big.clone(), String::new())));
    let zk = last_set(&out, PICTURE_UI)["key"].as_str().unwrap().to_string();
    assert!(st.lapse(&Ctx { data: &d }).is_empty(), "kept while its dialog shows");
    d["app"]["modal"] = J::Null;
    // (`act` runs this before every intent of the Kanban.)
    let out = st.lapse(&Ctx { data: &d });
    assert!(out.iter().any(|a| matches!(a, Action::Image { key, bytes } if *key == zk && bytes.is_empty())), "{out:?}");
    // Refused while something covers the Kanban.
    d["app"]["covered_top"] = true.into();
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_picture", json!({ "file": fid }))).is_err());
}

fn png_of(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 120, 255]));
    let mut out = vec![];
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[test]
fn a_non_http_issue_link_is_not_offered_and_never_opens() {
    for bad in ["javascript:alert(1)", "file:///etc/passwd", "https://evil.example/a b", "sbxw://intent", ""] {
        let mut d = data_of(BACKLOG, 1260.0);
        for b in d["tickets_boards"].as_object_mut().unwrap().values_mut() {
            for c in b["columns"].as_array_mut().unwrap() {
                for x in c["cards"].as_array_mut().unwrap() {
                    if x["n"] == 20 {
                        x["origin"]["url"] = bad.into();
                    }
                }
            }
        }
        let mut st = State::default();
        let v = show(&mut st, &mut d, "web-app");
        assert_eq!(card_of(&v, "T-20")["origin"]["open"], false, "{bad}");
        assert!(!serde_json::to_string(&v).unwrap().contains(bad) || bad.is_empty(), "the url never reaches the screen: {bad}");
        let err = st.act(&Ctx { data: &d }, &asked("kanban_issue", json!({ "id": card_id(&v, "T-20") }))).unwrap_err();
        assert!(err.contains("not an http"), "{bad}: {err}");
        let (v, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-20") }));
        assert_eq!(v["ticket"]["imported"]["open"], false, "{bad}");
    }
}

#[test]
fn the_header_says_the_source_in_each_state() {
    let line = |path: &str| {
        let mut d = data_of(path, 1260.0);
        let mut st = State::default();
        show(&mut st, &mut d, "web-app")["source"].clone()
    };
    let off = line(SRC_OFF);
    assert_eq!((off["on"].as_bool(), off["text"].as_str()), (Some(false), Some("No ticket source")));
    let ok = line(BACKLOG);
    assert_eq!(ok["text"], "GitHub acme/web-app, label sbxw · synced 4 min ago");
    assert_eq!((ok["on"].as_bool(), ok["failed"].as_bool()), (Some(true), Some(false)));
    let sync = line(SRC_SYNCING);
    assert!(sync["text"].as_str().unwrap().ends_with("· syncing"));
    assert_eq!(sync["syncing"], true);
    let failed = line(SRC_FAILED);
    assert_eq!(failed["text"], "GitHub acme/web-app, label sbxw · sync failed: Sign in to GitHub again in Setup, MCP.");
    assert_eq!(failed["failed"], true);
    assert!(failed["help"].as_str().unwrap().contains("401"), "the tracker's own error in the tooltip");
    // Reads work, a write fails (the daemon's own answer): said on the
    // line in red, what to do in its tooltip.
    let mut d = data_of(CLARIFY, 1260.0);
    let mut st = State::default();
    let w = show(&mut st, &mut d, "web")["source"].clone();
    // The step and the reason on the line itself, not only "failed".
    assert!(w["text"].as_str().unwrap().ends_with("· setting the labels on the issue of T-6 failed: refused, 403 Resource not accessible by personal access token"), "{w}");
    assert_eq!((w["failed"].as_bool(), w["tone"].as_str()), (Some(true), Some("red")));
    assert!(w["help"].as_str().unwrap().contains("Repository access includes this repository"), "what to do in the tooltip: {w}");
    // Every sandbox shown: a source is one sandbox's, no line.
    let mut d = data_of(BACKLOG, 1260.0);
    let mut st = State::default();
    show(&mut st, &mut d, "web-app");
    let (v, _) = run(&mut st, &mut d, "kanban_scope", json!({ "sandbox": "" }));
    assert!(v["source"].is_null());
    // Refresh posts /source/refresh.
    let (_, _) = run(&mut st, &mut d, "kanban_scope", json!({ "sandbox": "web-app" }));
    let out = st.act(&Ctx { data: &d }, &asked("kanban_source_refresh", json!({}))).unwrap();
    assert!(matches!(out.as_slice(), [Action::Call(c)] if c.path == "/api/tickets/web-app/source/refresh" && c.method == crate::feat::Method::Post));
}

#[test]
fn save_and_disconnect_ask_first_and_post_their_route() {
    for name in ["kanban_source_save", "kanban_source_remove"] {
        assert!(spec(name).is_some_and(|s| matches!(s.risk, Risk::Approval(_))), "{name} is an Approval");
    }
    // Off: the dialog is pre-filled from the detected repository.
    let mut d = data_of(SRC_OFF, 1260.0);
    let mut st = State::default();
    show(&mut st, &mut d, "web-app");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_source_open", json!({}))).unwrap();
    assert!(out.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == SOURCE)));
    let f = last_set(&out, SOURCE_UI);
    assert_eq!((f["repo"].as_str(), f["label"].as_str(), f["auto_close"].as_bool(), f["tracker"].as_str()), (Some("acme/web-app"), Some("sbxw"), Some(false), Some("github")));
    assert!(f["repo_note"].as_str().unwrap().contains("web-app's own repository"));
    assert_eq!(f["configured"], false, "no Disconnect while off");
    assert!(f["writes"].as_str().unwrap().contains("one state label per issue"));
    assert!(f["writes"].as_str().unwrap().contains("a second one when the ticket is merged"));
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_source_remove", json!({}))).is_err());
    // A repository not owner/name: said in the dialog as it is typed (Save
    // is off, with the reason), and refused if asked anyway.
    let out = st.act(&Ctx { data: &d }, &asked("kanban_source_field", json!({ "repo": "not a repo" }))).unwrap();
    assert!(last_set(&out, SOURCE_UI)["save_why"].as_str().unwrap().contains("owner/name"));
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_source_save", json!({}))).unwrap_err().contains("owner/name"));
    assert_eq!(f["ask_on_issue"], false, "questions on the issue: off by default");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_source_field", json!({ "repo": "acme/web-app", "auto_close": true, "ask_on_issue": true }))).unwrap();
    assert!(last_set(&out, SOURCE_UI)["save_why"].is_null());
    let w = last_set(&out, SOURCE_UI)["writes"].as_str().unwrap().to_string();
    assert!(w.contains("the lead's questions") && w.contains("only when you press Send") && w.contains("[sbxw agent]"), "the dialog says the truth with the checkbox on: {w}");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_source_save", json!({}))).unwrap();
    // The core's own rule: an Approval answers with its one Confirm, or nothing runs.
    let out = crate::shell::admit(spec("kanban_source_save").unwrap().risk, "kanban_source_save", out).expect("only the core's dialog");
    let c = confirm_of(&out);
    assert_eq!(c.call.path, "/api/tickets/web-app/source");
    assert_eq!(c.call.body, json!({ "tracker": "github", "repo": "acme/web-app", "label": "sbxw", "auto_close": true, "ask_on_issue": true }));
    assert!(c.lines.iter().any(|l| l.contains("one state label per issue") && l.contains("your own account") && l.contains("only when you press Send")), "{:?}", c.lines);
    assert!(c.lines.iter().any(|l| l.contains("closes its issue")));
    // Confirmed: the dialog closes, the source and the board are read again.
    let (v, after) = drive(&mut st, &mut d, vec![Action::Call(c.call)]);
    assert!(after.iter().any(|a| matches!(a, Action::CloseModal)));
    assert!(st.source_form.is_none());
    assert_eq!(v["source"]["syncing"], true, "{:?}", v["source"]);
    // On: Disconnect asks once, in red, naming what goes.
    let mut d = data_of(BACKLOG, 1260.0);
    let mut st = State::default();
    show(&mut st, &mut d, "web-app");
    let out = st.act(&Ctx { data: &d }, &asked("kanban_source_open", json!({}))).unwrap();
    assert_eq!(last_set(&out, SOURCE_UI)["configured"], true);
    let out = st.act(&Ctx { data: &d }, &asked("kanban_source_remove", json!({}))).unwrap();
    let out = crate::shell::admit(spec("kanban_source_remove").unwrap().risk, "kanban_source_remove", out).expect("only the core's dialog");
    let c = confirm_of(&out);
    assert!(c.danger);
    assert_eq!(c.call.path, "/api/tickets/web-app/source/remove");
    assert!(c.lines.iter().any(|l| l.contains("imported tickets still in Backlog are removed")), "{:?}", c.lines);
    let (v, _) = drive(&mut st, &mut d, vec![Action::Call(c.call)]);
    assert_eq!(col(&v, "backlog")["count"], 0);
    assert_eq!(v["source"]["on"], false);
    assert_eq!(column_of(&v, "T-23"), "progress", "an imported ticket at work stays");
}

#[test]
fn an_older_daemon_leaves_the_kanban_as_it_was() {
    // basic.json: no Backlog column, a 404 on the source route.
    let mut d = data();
    let mut st = State::default();
    let out = st.act(&Ctx { data: &d }, &asked("kanban_show", json!({ "sandbox": "web-app" }))).unwrap();
    assert!(out.iter().any(|a| matches!(a, Action::Call(c) if c.path == "/api/tickets/web-app/source")));
    let (v, all) = drive(&mut st, &mut d, out);
    let ids: Vec<&str> = v["columns"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, model::LOCAL_COLUMNS);
    assert!(v["source"].is_null(), "no source line");
    assert!(!all.iter().any(|a| matches!(a, Action::Notice { error: true, .. })), "a 404 is said nowhere: {all:?}");
    assert!(v["columns"].as_array().unwrap().iter().flat_map(|c| c["cards"].as_array().unwrap()).all(|c| c["origin"].is_null() && c["plan"].is_null()));
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_source_open", json!({}))).is_err());
    assert!(st.act(&Ctx { data: &d }, &asked("kanban_source_refresh", json!({}))).is_err());
    // A tickets event from it re-reads the board only, as before.
    let ev = st.on_event(&Ctx { data: &d }, "tickets", &json!({ "sandbox": "web-app", "what": "created" }));
    assert!(!ev.iter().any(|a| matches!(a, Action::Call(c) if c.path.ends_with("/source"))));
    // From a new daemon, `source` and `synced` re-read the source too.
    let ev = st.on_event(&Ctx { data: &d }, "tickets", &json!({ "sandbox": "web-app", "what": "synced" }));
    assert!(ev.iter().any(|a| matches!(a, Action::Call(c) if c.path == "/api/tickets/web-app/source")));
}

#[test]
fn a_new_ticket_of_the_person_lands_in_planned_not_backlog() {
    let mut d = data_of(BACKLOG, 1260.0);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let before = col(&v, "planned")["count"].as_u64().unwrap();
    run(&mut st, &mut d, "kanban_new", json!({}));
    d["app"]["modal"] = json!({ "screen": FORM });
    run(&mut st, &mut d, "kanban_form", json!({ "title": "Mine, not imported" }));
    let (v, _) = run(&mut st, &mut d, "kanban_save", json!({}));
    let mine = v["columns"].as_array().unwrap().iter().flat_map(|c| c["cards"].as_array().unwrap()).find(|c| c["title"] == "Mine, not imported").expect("the new card");
    assert_eq!(column_of(&v, mine["num"].as_str().unwrap()), "planned");
    assert_eq!(col(&v, "planned")["count"].as_u64().unwrap(), before + 1);
    assert_eq!(col(&v, "backlog")["count"], 3, "Backlog unchanged");
}

#[test]
fn six_columns_fit_the_overlay_and_the_source_dialog_keeps_save_in_view() {
    let mut bad = vec![];
    for (w, h) in [(1900.0, 950.0), (1284.0, 816.0), (900.0, 700.0), (720.0, 600.0)] {
        for state in ["board", "ticket"] {
            let mut rt = window(BACKLOG, w, h);
            if w < 1000.0 {
                rt.update(|s, _| s.toggle_sidebar());
                settle(&mut rt);
            }
            intent(&mut rt, "kanban_show", json!({ "sandbox": "web-app" }));
            assert!(rt.presented("kanban-source").is_some(), "the source line at {w}");
            if state == "ticket" {
                let id = card_id(&ui_now(&rt), "T-20");
                intent(&mut rt, "kanban_open", json!({ "id": id }));
                assert!(rt.presented("kanban-issue").is_some(), "Open in GitHub at {w}");
            }
            bad.extend(outside(&rt, &format!("backlog {state} at {w}")).1);
        }
    }
    // Questions on the issue (the daemon's own answer): the rounds and the
    // summary offer in the panel, and an issue's files not fetched, whole
    // inside the overlay.
    for (w, h) in [(1900.0, 950.0), (1284.0, 816.0), (720.0, 600.0)] {
        for (num, want) in [("T-1", "kanban-rounds"), ("T-2", "kanban-summary-offer"), ("T-5", "kanban-not-fetched")] {
            let mut rt = window(CLARIFY, w, h);
            if w < 1000.0 {
                rt.update(|s, _| s.toggle_sidebar());
                settle(&mut rt);
            }
            intent(&mut rt, "kanban_show", json!({ "sandbox": "web" }));
            let id = card_id(&ui_now(&rt), num);
            intent(&mut rt, "kanban_open", json!({ "id": id }));
            if rt.presented(want).is_none() {
                bad.push(format!("{num} at {w}: {want} not drawn"));
            }
            if num == "T-5" && rt.presented("kanban-nf-0-open").is_none() {
                bad.push(format!("{num} at {w}: no Open link on a file not fetched"));
            }
            if num == "T-2" && rt.presented("kanban-summary-post").is_none() {
                bad.push(format!("{num} at {w}: no Post on the issue"));
            }
            let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
            if num == "T-1" && !texts.iter().any(|t| t == "The page they came from, or the dashboard.") {
                bad.push(format!("{num} at {w}: the comment is not drawn"));
            }
            bad.extend(outside(&rt, &format!("clarify {num} at {w}")).1);
        }
    }
    for (w, h) in [(1284.0, 816.0), (720.0, 480.0)] {
        let mut rt = window(BACKLOG, w, h);
        if w < 1000.0 {
            rt.update(|s, _| s.toggle_sidebar());
            settle(&mut rt);
        }
        intent(&mut rt, "kanban_show", json!({ "sandbox": "web-app" }));
        intent(&mut rt, "kanban_source_open", json!({}));
        let Some(([mx, my, mw, mh], _)) = rt.presented("modal") else {
            bad.push(format!("{w}x{h}: no dialog"));
            continue;
        };
        if mx < 0.0 || my < 0.0 || mx + mw > w + 0.5 || my + mh > h + 0.5 {
            bad.push(format!("{w}x{h}: dialog {mx},{my},{mw},{mh} leaves the window"));
        }
        for k in ["kanban-source-save", "kanban-source-cancel", "kanban-source-remove"] {
            match rt.presented(k) {
                Some(([x, y, bw, bh], _)) if x >= mx && y >= my && x + bw <= mx + mw + 0.5 && y + bh <= my + mh + 0.5 => {}
                other => bad.push(format!("{w}x{h}: {k} not whole inside the dialog: {other:?}")),
            }
        }
        if let Some(e) = rt.state.screens.iter().find(|s| s.name == SOURCE).and_then(|s| s.error.clone()) {
            bad.push(format!("{w}x{h}: screen error {e}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// ── Plans merged through their CI branch (fixtures/kanban/ci.json) ─────────

const CI: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/ci.json");

/// The daemon's words for the four CI marks (crates/core/src/tickets.rs).
const CI_MARKS: &[(&str, &str, &str, &str)] = &[
    ("T-6", "test", "CI testing", "sbxw is building its plan's CI branch from main with the threads' branches, or running the plan's tests on it"),
    ("T-13", "test", "CI failed", "Its plan's CI branch conflicted or failed its tests: nothing reached main, and the lead has the threads fix it"),
    ("T-14", "test", "CI rebuild waits", "Main or a thread's branch moved since its plan's CI branch passed: sbxw rebuilds it and tests it again before Merge is offered"),
    ("T-7", "ready", "Merged to CI", "Merged to CI: the tests passed on its plan's CI branch, and Merge fast-forwards main to exactly that tested commit"),
];

/// Rule: a card's mark and a column's title and help are the daemon's words,
/// never derived here. Three cases on the CI fixture, each with its own data
/// and state; every failing case is reported together.
#[test]
fn the_ci_marks_and_the_column_titles_are_the_daemon_s_never_derived_here() {
    let bad: Vec<String> = [
        row("each mark with the daemon's label and help, on the card and in its panel", || {
            let mut d = data_of(CI, 1260.0);
            let mut st = State::default();
            let v = show(&mut st, &mut d, "web-app");
            for (num, column, label, help) in CI_MARKS {
                assert_eq!(column_of(&v, num), *column, "{num}: in the daemon's column");
                let c = card_of(&v, num);
                let m = c["marks"].as_array().unwrap().iter().find(|m| m["label"] == *label).unwrap_or_else(|| panic!("{num}: no {label} mark in {}", c["marks"]));
                assert_eq!(m["help"], *help, "{num}: the daemon's help line");
                // The panel says the same mark with its help line.
                let (p, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": c["id"] }));
                let pm = p["ticket"]["marks"].as_array().unwrap().iter().find(|m| m["label"] == *label).unwrap_or_else(|| panic!("{num}: the panel has no {label}"));
                assert_eq!(pm["help"], *help, "{num}: the panel's help line");
                run(&mut st, &mut d, "kanban_key", json!({ "key": "escape" }));
            }
            // CI failed is a failure: the red edge, as a failed thread.
            assert_eq!(card_of(&v, "T-13")["border"], "red-border", "CI failed is a red edge");
            assert_eq!(card_of(&v, "T-14")["border"], "elevated", "a rebuild waiting is no failure");
        }),
        row("a label the desktop never heard of is drawn as sent; no mark sent, none drawn", || {
            let mut d = data_of(CI, 1260.0);
            for b in d["tickets_boards"].as_object_mut().unwrap().values_mut() {
                for c in b["columns"].as_array_mut().unwrap() {
                    for x in c["cards"].as_array_mut().unwrap() {
                        if x["num"] == "T-6" {
                            x["marks"] = json!([{ "id": "ci_testing", "label": "A newer word", "tone": "blue", "help": "A newer help line" }]);
                        }
                        if x["num"] == "T-14" {
                            x["marks"] = json!([]);
                        }
                    }
                }
            }
            let mut st = State::default();
            let v = show(&mut st, &mut d, "web-app");
            assert_eq!(card_of(&v, "T-6")["marks"], json!([{ "label": "A newer word", "tone": "blue", "help": "A newer help line" }]), "drawn as sent");
            assert_eq!(card_of(&v, "T-14")["marks"], json!([]), "same plan as T-6, no mark sent, none drawn");
        }),
        row("the column titles and the panel's column are the daemon's, and follow a change", || {
            let mut d = data_of(CI, 1260.0);
            let mut st = State::default();
            let v = show(&mut st, &mut d, "web-app");
            assert_eq!(col(&v, "merged")["title"], "Merged to main");
            assert_eq!(col(&v, "merged")["help"], "Merged to main: in the main checkout's branch");
            assert_eq!(col(&v, "ready")["help"], "A merge is proposed, or Merged to CI, and waits for your click");
            let (p, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-9") }));
            assert_eq!(p["ticket"]["column_label"], "Merged to main", "the panel names the column as the board does");
            // A title the daemon changes is followed, on the column and in the panel.
            for b in d["tickets_boards"].as_object_mut().unwrap().values_mut() {
                for c in b["columns"].as_array_mut().unwrap().iter_mut().filter(|c| c["id"] == "merged") {
                    c["title"] = "Shipped".into();
                }
            }
            let mut st = State::default();
            let v = show(&mut st, &mut d, "web-app");
            let (p, _) = run(&mut st, &mut d, "kanban_open", json!({ "id": card_id(&v, "T-9") }));
            assert_eq!((col(&v, "merged")["title"].as_str(), p["ticket"]["column_label"].as_str()), (Some("Shipped"), Some("Shipped")), "a changed title is followed");
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn drawn_the_ci_marks_read_on_their_cards_and_nothing_leaves_the_overlay_at_any_width() {
    let mut bad = vec![];
    let mut checked = 0;
    for (w, h) in [(1900.0, 950.0), (1284.0, 816.0), (900.0, 700.0), (720.0, 600.0)] {
        for state in ["board", "ticket"] {
            let mut rt = window(CI, w, h);
            if w < 1000.0 {
                rt.update(|s, _| s.toggle_sidebar());
                settle(&mut rt);
            }
            intent(&mut rt, "kanban_show", json!({ "sandbox": "web-app" }));
            if state == "ticket" {
                let id = card_id(&ui_now(&rt), "T-13");
                intent(&mut rt, "kanban_open", json!({ "id": id }));
                assert!(rt.presented("kanban-panel").is_some(), "panel at {w}");
            }
            let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
            let want: &[&str] = if state == "ticket" { &["CI failed", "In test"] } else { &["CI testing", "CI failed", "CI rebuild waits", "Merged to CI", "Merged to main"] };
            for word in want {
                // A narrow window draws one column at a time: the words of the others are not drawn.
                if w >= 1000.0 || state == "ticket" {
                    assert!(texts.iter().any(|t| t == word), "{state} at {w}: {word} drawn");
                }
            }
            let (n, b) = outside(&rt, &format!("ci {state} at {w}"));
            checked += n;
            bad.extend(b);
        }
    }
    assert!(checked > 200, "{checked} elements checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// ── Dragging a card: what each drop calls, and what refuses it ────────────

const DRAG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/kanban/drag.json");

fn marks_of(v: &J, num: &str) -> Vec<String> {
    card_of(v, num)["marks"].as_array().into_iter().flatten().filter_map(|m| m["label"].as_str().map(str::to_string)).collect()
}

fn planned_order(v: &J) -> Vec<String> {
    col(v, "planned")["cards"].as_array().unwrap().iter().map(|c| c["num"].as_str().unwrap().to_string()).collect()
}



/// The screen with a drag under way, at width `w`.
fn drawn_dragging(w: f64, num: &str, over: Option<(&str, &str)>) -> crate::luau::Node {
    let mut d = data_of(DRAG, w);
    let mut st = State::default();
    let v = show(&mut st, &mut d, "web-app");
    let c = card_of(&v, num);
    let mut data = json!({ "kanban_ui": v, "app": { "overlay": { "screen": "kanban", "w": w, "h": 816 } } });
    let over_name = over.map(|(o, _)| if o.starts_with("T-") { card_id(&data["kanban_ui"], o) } else { o.to_string() });
    data["app"]["drag"] = json!({ "drag": c["drag"], "over": over_name, "at": over.map(|o| o.1) });
    host().render(&data).unwrap()
}

fn drops(n: &crate::luau::Node, out: &mut Vec<String>) {
    if let Some(d) = &n.drop {
        out.push(d.clone());
    }
    n.children.iter().for_each(|c| drops(c, out));
}


// In the whole window: a pointer drag, from the press to the stand-in.

fn board(w: f32, h: f32) -> Runtime<App> {
    let mut rt = window(DRAG, w, h);
    // The sidebar hidden: at 1284 pt beside it the Kanban is 944 wide, one column at a time.
    rt.update(|s, _| s.toggle_sidebar());
    settle(&mut rt);
    intent(&mut rt, "kanban_show", json!({ "sandbox": "web-app" }));
    rt
}

fn center(rt: &Runtime<App>, key: &str) -> (f32, f32) {
    let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("{key} is not drawn"));
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

/// A press on `from`, a move in steps to `to`, then held there (`up`
/// false), or released and settled.
fn drag_to(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32), up: bool) {
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(1.0 / 60.0);
    for k in 1..=6 {
        let f = k as f32 / 6.0;
        rt.pointer_move(from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
        rt.frame(1.0 / 60.0);
    }
    if up {
        rt.pointer_up(to.0, to.1);
        settle(rt);
    }
}

fn card_key(rt: &Runtime<App>, num: &str) -> String {
    card_id(&ui_now(rt), num)
}

fn lane_spot(rt: &Runtime<App>, col: &str) -> (f32, f32) {
    let (r, _) = rt.presented(&format!("kanban-lane-{col}")).unwrap_or_else(|| panic!("lane {col} not drawn (panel {:?}, dialog {:?}, overlay {:?})", rt.presented("kanban-panel").is_some(), rt.state.feats.dialog.as_ref().map(|d| d.title.clone()), rt.state.screen_data()["app"]["overlay"]));
    (r[0] + r[2] / 2.0, r[1] + r[3] - 12.0)
}

/// A pointer drag, from the press to the stand-in's answer, for each move:
/// a press without movement still opens the card, a drag from its buttons
/// does not drag; the ghost opaque, below and right of the pointer; Planned's insertion mark;
/// the send's Confirm (Cancel calls nothing); a drag refused under a dialog,
/// on a column that does not take the card, for a card that does not drag;
/// Escape puts it back; under reduced motion the drop lands at once.
#[test]
fn dragged_by_the_pointer_each_card_lands_where_its_button_would_put_it() {
    let mut rt = board(1284.0, 816.0);
    assert!(rt.presented("kanban-lane-backlog").is_some(), "Backlog drawn at 1284");
    // A press without movement opens the card.
    let t20 = card_key(&rt, "T-20");
    let p = center(&rt, &t20);
    rt.pointer_move(p.0, p.1);
    rt.pointer_down(p.0, p.1);
    rt.pointer_move(p.0 + 2.0, p.1 + 1.0);
    rt.pointer_up(p.0 + 2.0, p.1 + 1.0);
    settle(&mut rt);
    assert!(rt.presented("kanban-panel").is_some(), "a press under the threshold is a press");
    intent(&mut rt, "kanban_key", json!({ "key": "escape" }));
    assert!(rt.presented("kanban-panel").is_none());
    // A drag that starts on the card's own buttons (its issue link, Move to
    // Planned) is the button's: no ghost, no drop, nothing moved.
    for b in ["issue", "plan"] {
        let k = format!("{t20}-{b}");
        let from = center(&rt, &k);
        let spot = lane_spot(&rt, "planned");
        drag_to(&mut rt, from, spot, false);
        assert!(rt.presented("screen-ghost").is_none(), "{k}: a button does not drag");
        rt.pointer_up(spot.0, spot.1);
        settle(&mut rt);
        assert_eq!(column_of(&ui_now(&rt), "T-20"), "backlog", "{k}: released away, nothing moved");
    }
    // Backlog to Planned; mid-drag the ghost follows the pointer.
    let to = lane_spot(&rt, "planned");
    drag_to(&mut rt, p, to, false);
    let (g, _) = rt.presented("screen-ghost").expect("the ghost while dragging");
    let off = crate::theme::drag::OFFSET;
    assert!((g[0] - to.0 - off).abs() < 1.0 && (g[1] - to.1 - off).abs() < 1.0, "below and right of the pointer: {g:?}, pointer {to:?}");
    let (_, ghost) = rt.presented(&format!("drag-ghost-{t20}")).expect("the ghost's card");
    assert!(ghost > 0.99, "the ghost opaque, not faded as the card left behind: {ghost}");
    let (_, left) = rt.presented(&t20).unwrap();
    assert!(left < 0.5, "the card where it was, faded: {left}");
    rt.pointer_up(to.0, to.1);
    settle(&mut rt);
    assert!(rt.presented("screen-ghost").is_none());
    assert_eq!(column_of(&ui_now(&rt), "T-20"), "planned");
    assert!(rt.presented("kanban-panel").is_none(), "a drag released on itself is no press");
    // Planned (a tracker's ticket) back to Backlog.
    let from = center(&rt, &card_key(&rt, "T-24"));
    let spot = lane_spot(&rt, "backlog");
    drag_to(&mut rt, from, spot, true);
    assert_eq!(column_of(&ui_now(&rt), "T-24"), "backlog");
    // Planned to In progress: the send's Confirm; Cancel calls nothing.
    let from = center(&rt, &card_key(&rt, "T-2"));
    let spot = lane_spot(&rt, "progress");
    drag_to(&mut rt, from, spot, true);
    assert_eq!(rt.state.feats.dialog.as_ref().map(|d| d.title.clone()).as_deref(), Some("Send T-2 to web-app's lead?"));
    press(&mut rt, "cf-cancel");
    assert!(!marks_of(&ui_now(&rt), "T-2").contains(&"sent to the lead".to_string()));
    // Again, confirmed: it stays in Planned with the daemon's mark.
    let from = center(&rt, &card_key(&rt, "T-2"));
    let spot = lane_spot(&rt, "progress");
    drag_to(&mut rt, from, spot, true);
    press(&mut rt, "cf-confirm");
    assert_eq!(column_of(&ui_now(&rt), "T-2"), "planned");
    assert!(marks_of(&ui_now(&rt), "T-2").contains(&"sent to the lead".to_string()));
    // Backlog to In progress: planned, then the Confirm; cancelled, it stays planned.
    let from = center(&rt, &card_key(&rt, "T-21"));
    let spot = lane_spot(&rt, "progress");
    drag_to(&mut rt, from, spot, true);
    assert_eq!(rt.state.feats.dialog.as_ref().map(|d| d.title.clone()).as_deref(), Some("Send T-21 to web-app's lead?"));
    // A dialog open: a drag refused, as a press is.
    let from = center(&rt, &card_key(&rt, "T-20"));
    let spot = lane_spot(&rt, "backlog");
    drag_to(&mut rt, from, spot, true);
    assert_eq!(column_of(&ui_now(&rt), "T-20"), "planned", "under the Confirm nothing moves");
    press(&mut rt, "cf-cancel");
    assert_eq!(column_of(&ui_now(&rt), "T-21"), "planned");
    // Reordered inside Planned: T-25 before T-2.
    let (r, _) = rt.presented(&card_key(&rt, "T-2")).unwrap();
    let from = center(&rt, &card_key(&rt, "T-25"));
    drag_to(&mut rt, from, (r[0] + r[2] / 2.0, r[1] + 4.0), false);
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    let (line, _) = rt.presented("kanban-insert").expect("the insertion mark before T-2");
    let (moved, _) = rt.presented(&card_key(&rt, "T-2")).unwrap();
    let part = crate::theme::drag::MARK + 8.0;
    assert!((moved[1] - r[1] - part).abs() < 1.0, "the cards part by the mark's slot: T-2 at {} then {}", r[1], moved[1]);
    let (g, _) = rt.presented("screen-ghost").unwrap();
    assert!(line[1] + line[3] <= g[1] && line[2] > r[2] - 1.0, "the line whole, across the column, above the ghost's body: line {line:?}, ghost {g:?}");
    rt.pointer_up(r[0] + r[2] / 2.0, r[1] + 4.0);
    settle(&mut rt);
    let order = planned_order(&ui_now(&rt));
    let at = |n: &str| order.iter().position(|o| o == n).unwrap();
    assert_eq!(at("T-25") + 1, at("T-2"), "{order:?}");
    // Refused drags, Escape, reduced motion: a fresh board.
    {
    let mut rt = board(1284.0, 816.0);
    let before = ui_now(&rt)["columns"].clone();
    // Not draggable: no can_plan, a thread at work. Released on Planned: nothing.
    for num in ["T-22", "T-11"] {
        let from = center(&rt, &card_key(&rt, num));
        let spot = lane_spot(&rt, "planned");
        drag_to(&mut rt, from, spot, false);
        assert!(rt.presented("screen-ghost").is_none(), "{num}: no drag");
        let to = lane_spot(&rt, "planned");
        rt.pointer_up(to.0, to.1);
        settle(&mut rt);
    }
    // A column that does not take it (In test): nothing called.
    let from = center(&rt, &card_key(&rt, "T-2"));
    let spot = lane_spot(&rt, "test");
    drag_to(&mut rt, from, spot, true);
    // Escape while held: released over Backlog, nothing.
    let from = center(&rt, &card_key(&rt, "T-24"));
    let spot = lane_spot(&rt, "backlog");
    drag_to(&mut rt, from, spot, false);
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("screen-ghost").is_none(), "Escape ends the drag at once");
    let to = lane_spot(&rt, "backlog");
    rt.pointer_up(to.0, to.1);
    settle(&mut rt);
    assert!(rt.presented("kanban-lane-planned").is_some(), "Escape went to the drag, not the Kanban");
    assert_eq!(ui_now(&rt)["columns"], before, "the board as it was");
    assert!(rt.state.feats.dialog.is_none() && rt.presented("kanban-panel").is_none());
    // Reduced motion: the drop lands at once, no ghost left the next frame.
    rt.set_system_reduced_motion(true);
    let from = center(&rt, &card_key(&rt, "T-20"));
    let spot = lane_spot(&rt, "planned");
    drag_to(&mut rt, from, spot, false);
    let to = lane_spot(&rt, "planned");
    rt.pointer_up(to.0, to.1);
    rt.frame(1.0 / 60.0);
    assert!(rt.presented("screen-ghost").is_none());
    settle(&mut rt);
    assert_eq!(column_of(&ui_now(&rt), "T-20"), "planned");
    }
}

