use super::model::{Group, Model};
use super::*;
use crate::luau::{LuauHost, Limits, Node};
use serde_json::json;

/// The core's rule (`shell::features::admit`): an approval answers with its dialog only.
fn admit(risk: Risk, name: &str, a: Vec<Action>) -> Result<Vec<Action>, String> {
    match (risk, a.as_slice()) {
        (Risk::Direct, _) | (Risk::Approval(_), [Action::Confirm(_)] | [Action::Prepare(_)]) => Ok(a),
        _ => Err(format!("{name}: not the core's dialog")),
    }
}

const SRC: &str = include_str!("../../../screens/monitor.luau");

fn fixture(name: &str) -> J {
    let p = format!("{}/fixtures/monitor/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// What a feature sees: the fixture's daemon data, nothing over the view, the view shown.
fn data_of(name: &str) -> J {
    let mut d = fixture(name)["daemon"].clone();
    d["app"] = json!({ "covered": false, "overlay": { "screen": "monitor", "w": 1000 }, "panes": [], "pages": { "panes": [] }, "selected": null });
    d["jarvis"] = json!({ "pending": [] });
    d
}

fn run(d: &J, name: &'static str, args: J) -> Result<Vec<Action>, String> {
    let a = Asked { name, args: args.as_object().cloned().unwrap_or_default() };
    act(&Ctx { data: d }, &a)
}

fn view(acts: &[Action]) -> J {
    acts.iter().find_map(|a| match a {
        Action::Set { key, value } if key == KEY => Some(value.clone()),
        _ => None,
    }).expect("the view")
}

/// A fresh model for this test's thread, opened on the fixture.
fn opened(d: &mut J) -> J {
    *STATE().lock().unwrap() = Model::default();
    let v = view(&run(d, "monitor_open", json!({})).unwrap());
    d["monitor"] = v.clone();
    v
}

fn keys(v: &J) -> Vec<String> {
    v["rows"].as_array().unwrap().iter().map(|r| r["key"].as_str().unwrap().to_string()).collect()
}

/// The actions without Sessions' history reads and its subscription's delete
/// (they reach the daemon's history store, never an agent).
fn no_hist(acts: Vec<Action>) -> Vec<Action> {
    acts.into_iter().filter(|a| !matches!(a, Action::Call(c) if c.tag.starts_with("hist:"))).collect()
}

/// Anything that would reach an agent: a daemon call (not a history read), a dialog, a pick.
fn sends(acts: &[Action]) -> bool {
    acts.iter().any(|a| matches!(a, Action::Call(c) if !c.tag.starts_with("hist:")) || matches!(a, Action::Confirm(_) | Action::Prepare(_)) || matches!(a, Action::Intent { name, .. } if name == "agent_pick" || name == "approve_proposal"))
}

fn host() -> LuauHost {
    let mut h = LuauHost::new(Limits::default()).unwrap();
    // The rows built so far, drawn as a last text the test reads.
    let src = SRC.replace("return screen\n", "local r = screen.render\nscreen.render = function(s, d) return column{ r(s, d), text{ \"built \" .. built, key = \"test-built\" }, text{ \"conv \" .. cbuilt, key = \"test-conv-built\" } } end\nreturn screen\n");
    h.load("monitor", &src).unwrap();
    h
}

use crate::test_support::walk;

fn find<'a>(n: &'a Node, key: &str) -> Option<&'a Node> {
    let mut all = vec![];
    walk(n, &mut all);
    all.into_iter().find(|x| x.key.as_deref() == Some(key) || x.id.as_deref() == Some(key))
}

fn built(n: &Node) -> u64 {
    find(n, "test-built").unwrap().text.trim_start_matches("built ").parse().unwrap()
}

/// Every control drawn: what it is, its key, its action.
fn controls(n: &Node) -> Vec<String> {
    let mut all = vec![];
    walk(n, &mut all);
    all.iter().filter(|x| x.on.is_some() || x.on_submit.is_some() || x.id.is_some()).map(|x| format!("{:?} {} {:?} {:?}", x.kind, x.key.clone().unwrap_or_default(), x.on, x.on_submit)).collect()
}

#[test]
fn the_order_is_who_needs_you_first() {
    let mut d = data_of("basic");
    let v = opened(&mut d);
    let groups: Vec<&str> = v["rows"].as_array().unwrap().iter().map(|r| r["group"].as_str().unwrap()).collect();
    assert_eq!(groups, ["you", "you", "working", "working", "working", "idle", "idle", "idle"]);
    // Needs you: the longest waiting first; the others: the latest report first.
    assert_eq!(
        keys(&v),
        ["shop-web::checkout-copy", "shop-web:s-shop-main", "docs-site:s-docs-main", "shop-web::tax-rules", "billing-api::retry-queue", "billing-api:s-bill-main", "data-pipeline:s-pipe-main", "chat-research:s-chat"]
    );
    assert_eq!(v["counts"], json!({ "you": 2, "working": 3, "idle": 3, "ended": 0, "total": 8 }));
    // An ended session goes last; Jarvis's sandbox is not listed.
    let mut m = STATE().lock().unwrap();
    m.upsert(&json!({ "sandbox": "billing-api", "thread": "retry-queue", "state": "exited" }));
    m.upsert(&json!({ "sandbox": "sbxw-jarvis", "mode": "claude", "state": "attention", "started_ms": 1, "session_id": "j", "ts": 9 }));
    let o = m.order();
    assert_eq!(o.last().unwrap(), "billing-api::retry-queue");
    assert_eq!(o.len(), 8);
    assert_eq!(Group::of("exited"), Group::Ended);
}

#[test]
fn an_event_changes_one_card_and_the_screen_builds_one_row_again() {
    let mut d = data_of("basic");
    let v = opened(&mut d);
    let h = host();
    let n = h.render(&d).unwrap();
    assert_eq!(built(&n), 8, "every row built the first time");
    // The same data: nothing built again.
    assert_eq!(built(&h.render(&d).unwrap()), 8);
    // A working session moves on to its next step.
    let mut info = d["sessions"].as_array().unwrap().iter().find(|i| i["session_id"] == "s-docs-main").unwrap().clone();
    info["activity"] = "Edit guides/install.md".into();
    let acts = on_event(&Ctx { data: &d }, "session", &info);
    let w = view(&acts);
    let rev = |v: &J, k: &str| v["rows"].as_array().unwrap().iter().find(|r| r["key"] == k).unwrap()["rev"].clone();
    for k in keys(&v) {
        if k == "docs-site:s-docs-main" {
            assert_ne!(rev(&v, &k), rev(&w, &k), "the card that changed has a new rev");
        } else {
            assert_eq!(rev(&v, &k), rev(&w, &k), "{k} did not change");
            let (a, b) = (v["rows"].as_array().unwrap().iter().find(|r| r["key"] == k.as_str()), w["rows"].as_array().unwrap().iter().find(|r| r["key"] == k.as_str()));
            assert_eq!(a, b, "{k}'s row is the same JSON");
        }
    }
    d["monitor"] = w;
    let n = h.render(&d).unwrap();
    assert_eq!(built(&n), 9, "one row built again, not eight");
    let row = find(&n, "monitor-row-docs-site:s-docs-main").unwrap();
    // One line a row: the activity is the row's tooltip (and the detail's "Now").
    assert_eq!(row.help.as_deref(), Some("Edit guides/install.md"));
    // The same report again changes nothing, and hands no view over.
    assert!(no_hist(on_event(&Ctx { data: &d }, "session", &info)).is_empty());
    // While the view is closed, the card changes but no view is pushed.
    d["app"]["overlay"] = J::Null;
    info["activity"] = "Edit guides/faq.md".into();
    assert!(no_hist(on_event(&Ctx { data: &d }, "session", &info)).is_empty());
    assert_eq!(STATE().lock().unwrap().cards["docs-site:s-docs-main"].info["activity"], "Edit guides/faq.md");
}

#[test]
fn each_state_says_what_it_is() {
    // No session at all.
    let mut d = data_of("empty");
    opened(&mut d);
    let h = host();
    let n = h.render(&d).unwrap();
    assert!(find(&n, "monitor-empty").is_some());
    assert!(find(&n, "monitor-load").is_none());
    // Not opened through the feature yet: a way to load it.
    d["monitor"] = J::Null;
    assert!(find(&h.render(&d).unwrap(), "monitor-load").is_some());
    // Everything idle: nothing needs you, and the composer is open.
    let mut d = data_of("idle");
    let v = opened(&mut d);
    assert_eq!(v["counts"]["you"], 0);
    let n = host().render(&d).unwrap();
    assert!(find(&n, "monitor-calm").is_some() && find(&n, "monitor-next").is_none());
    assert!(!find(&n, "monitor-compose").unwrap().disabled);
    // Many waiting, more than a page: the count, the next one, the rest paged.
    let mut d = data_of("busy");
    let v = opened(&mut d);
    assert_eq!(v["counts"]["you"], 9);
    assert_eq!(v["rows"].as_array().unwrap().len(), model::PAGE);
    assert_eq!(v["count"]["total"], 64);
    let n = host().render(&d).unwrap();
    assert_eq!(find(&n, "monitor-next").unwrap().text, "9 need you");
    assert!(find(&n, "monitor-more").is_some());
    let w = view(&run(&d, "monitor_more", json!({})).unwrap());
    assert_eq!(w["rows"].as_array().unwrap().len(), 64);
    // N goes through those who need you, round.
    let first = v["sel"].clone();
    let mut seen = vec![];
    for _ in 0..9 {
        let w = view(&run(&d, "monitor_key", json!({ "key": "type", "text": "n" })).unwrap());
        assert_eq!(w["detail"]["state"], "attention");
        seen.push(w["sel"].clone());
    }
    seen.sort_by_key(|k| k.to_string());
    seen.dedup();
    assert_eq!(seen.len(), 9, "each of the nine once");
    assert_eq!(first["sel"], J::Null);
    // A narrow overlay: the list alone.
    d["app"]["overlay"]["w"] = 600.into();
    let n = host().render(&d).unwrap();
    assert!(find(&n, "monitor-detail").is_none() && find(&n, "monitor-list").is_some());
    // The layouts by the sidebar and the width (docs/screens.md, "monitor"):
    // shown, the conversation alone from ALONE_MIN, the list under it;
    // hidden, the list beside the conversation from 760, else alone.
    for (shown, w, list, detail) in [(true, 2000, false, true), (true, 1000, false, true), (true, 440, false, true), (true, 439, true, false), (false, 1000, true, true), (false, 759, true, false)] {
        d["app"]["sidebar"] = json!({ "shown": shown, "w": 264 });
        d["app"]["overlay"]["w"] = w.into();
        let n = host().render(&d).unwrap();
        assert_eq!(find(&n, "monitor-list-col").is_some(), list, "sidebar {shown} at {w}: the list");
        assert_eq!(find(&n, "monitor-detail").is_some(), detail, "sidebar {shown} at {w}: the conversation");
        assert_eq!(find(&n, "monitor-alone").is_some(), shown && !list, "sidebar {shown} at {w}: alone");
        assert_eq!(super::alone(&Ctx { data: &d }), shown && !list, "the Rust's rule is the screen's at {w}");
    }
    d["app"]["sidebar"] = J::Null;
}

#[test]
fn the_keys_move_the_selection_and_enter_reaches_the_list() {
    let mut d = data_of("basic");
    let v = opened(&mut d);
    assert_eq!(v["sel"], "shop-web::checkout-copy");
    let w = view(&run(&d, "monitor_key", json!({ "key": "down" })).unwrap());
    assert_eq!(w["sel"], "shop-web:s-shop-main");
    let w = view(&run(&d, "monitor_key", json!({ "key": "up" })).unwrap());
    assert_eq!(w["sel"], "shop-web::checkout-copy");
    let w = view(&run(&d, "monitor_key", json!({ "key": "up" })).unwrap());
    assert_eq!(w["sel"], "shop-web::checkout-copy", "stops at the top");
    assert_eq!(run(&d, "monitor_key", json!({ "key": "enter" })).unwrap(), [Action::Focus("monitor-row-shop-web::checkout-copy".into())]);
    // The sidebar's sandbox picks its most urgent session when the view opens.
    *STATE().lock().unwrap() = Model::default();
    d["app"]["selected"] = "billing-api".into();
    let v = view(&run(&d, "monitor_open", json!({})).unwrap());
    assert_eq!(v["sel"], "billing-api::retry-queue");
    // The sidebar is the list (GUI, shown, room for the conversation): the
    // keyboard goes to the sidebar's line of the session shown, Up, Down and
    // Enter only put it there; a row's press shows its sandbox's most urgent one.
    d["app"]["sidebar"] = json!({ "shown": true, "w": 264 });
    d["app"]["extras"] = json!({ "rows": { "billing-api": [{ "id": "main" }, { "id": "retry-queue" }] } });
    let focus = |acts: &[Action]| acts.iter().find_map(|a| if let Action::Focus(f) = a { Some(f.clone()) } else { None });
    *STATE().lock().unwrap() = Model::default();
    let out = run(&d, "monitor_open", json!({})).unwrap();
    assert_eq!(focus(&out).as_deref(), Some("extra-row-billing-api-retry-queue"), "the view opens on the sidebar's line");
    for k in ["up", "down", "enter"] {
        assert_eq!(run(&d, "monitor_key", json!({ "key": k })).unwrap(), [Action::Focus("extra-row-billing-api-retry-queue".into())], "{k}");
    }
    let side = |acts: &[Action]| acts.iter().find_map(|a| if let Action::Set { key, value } = a { (key == SIDE).then(|| value.clone()) } else { None });
    let out = run(&d, "monitor_select", json!({ "sandbox": "docs-site" })).unwrap();
    assert_eq!(view(&out)["sel"], "docs-site:s-docs-main", "a row's press: its sandbox's session");
    let sd = side(&out).expect("the sidebar's part changed with it");
    assert_eq!(sd["shown"], json!({ "key": "docs-site:s-docs-main", "sandbox": "docs-site", "id": "main" }));
    assert_eq!(focus(&run(&d, "monitor_key", json!({ "key": "down" })).unwrap()).as_deref(), Some("row-docs-site"), "one session: its sandbox's row");
    assert!(side(&run(&d, "monitor_more", json!({})).unwrap()).is_none(), "handed over only when it changed");
    let n = run(&d, "monitor_select", json!({ "sandbox": "old-prototype" })).unwrap();
    assert!(matches!(n.as_slice(), [Action::Notice { text, .. }] if text == "old-prototype has no session to show"), "{n:?}");
    // N: the next that needs you, the keyboard on its line.
    let out = run(&d, "monitor_key", json!({ "key": "type", "text": "n" })).unwrap();
    assert_eq!(view(&out)["sel"], "shop-web::checkout-copy");
    assert_eq!(focus(&out).as_deref(), Some("row-shop-web"), "no line drawn for it here: its row");
    let out = run(&d, "monitor_next", json!({})).unwrap();
    assert_eq!((view(&out)["sel"].clone(), focus(&out)), (json!("shop-web:s-shop-main"), Some("row-shop-web".to_string())), "the sidebar's Needs you");
    // Leads only on, a sandbox that leads no team: said, nothing selected.
    d["app"]["leads"] = json!({ "on": true, "leaders": ["shop-web"] });
    let n = run(&d, "monitor_select", json!({ "sandbox": "docs-site" })).unwrap();
    assert!(matches!(n.as_slice(), [Action::Notice { text, .. }] if text.starts_with("Leads only is on and docs-site leads no team")), "{n:?}");
    assert!(run(&d, "monitor_select", json!({})).is_err(), "a key or a sandbox");
    d["app"]["leads"] = J::Null;
    d["app"]["sidebar"] = J::Null;
}

#[test]
fn the_links_go_through_the_intents_that_own_them() {
    let mut d = data_of("basic");
    opened(&mut d);
    let i = |n: &str, a: J| Action::Intent { name: n.into(), args: a };
    // A thread on its worktree.
    let k = json!({ "key": "shop-web::tax-rules" });
    assert_eq!(run(&d, "monitor_commits", k.clone()).unwrap(), [i("commits_show", json!({ "sandbox": "shop-web", "branch": "sbxw/tax-rules" }))]);
    assert_eq!(run(&d, "monitor_files", k.clone()).unwrap(), [i("files_open", json!({ "sandbox": "shop-web", "worktree": "tax-rules" }))]);
    assert_eq!(run(&d, "monitor_worktrees", k.clone()).unwrap(), [i("worktrees_show", json!({ "sandbox": "shop-web" })), i("worktrees_filter", json!({ "text": "tax-rules" }))]);
    assert_eq!(no_hist(run(&d, "monitor_terminal", k).unwrap()), [Action::ClosePanel("monitor".into()), i("thread_open", json!({ "sandbox": "shop-web", "name": "tax-rules" }))]);
    // The main session: the sandbox's own.
    let k = json!({ "key": "billing-api:s-bill-main" });
    assert_eq!(run(&d, "monitor_commits", k.clone()).unwrap(), [i("commits_show", json!({ "sandbox": "billing-api" }))]);
    assert_eq!(run(&d, "monitor_files", k.clone()).unwrap(), [i("files_open", json!({ "sandbox": "billing-api" }))]);
    assert_eq!(run(&d, "monitor_worktrees", k.clone()).unwrap(), [i("worktrees_show", json!({ "sandbox": "billing-api" })), i("worktrees_filter", json!({ "text": "" }))]);
    assert_eq!(no_hist(run(&d, "monitor_terminal", k.clone()).unwrap()), [Action::ClosePanel("monitor".into()), i("open_terminal", json!({ "sandbox": "billing-api", "pane": "spare" }))]);
    // Already in a pane: that pane's page and the keyboard, nothing opened again.
    d["app"]["panes"] = json!([{ "index": 1, "sandbox": "shop-web", "mode": "agent", "thread": null }, { "index": 2, "sandbox": "billing-api", "mode": "agent", "thread": null }]);
    d["app"]["pages"]["panes"] = json!([[1], [2]]);
    assert_eq!(no_hist(run(&d, "monitor_terminal", k).unwrap()), [Action::ClosePanel("monitor".into()), i("page_show", json!({ "page": 2 })), Action::Focus("grid-2".into())]);
    // Every intent they hand on exists, with these arguments.
    for (n, a) in [("commits_show", json!({ "sandbox": "x", "branch": "sbxw/t" })), ("files_open", json!({ "sandbox": "x", "worktree": "t" })), ("worktrees_filter", json!({ "text": "t" })), ("thread_open", json!({ "sandbox": "x", "name": "t" })), ("agent_pick", json!({ "sandbox": "x", "thread": "t", "step": 1, "option": 2 }))] {
        assert!(crate::intent::parse(&json!({ "kind": "intent", "name": n, "args": a })).is_ok(), "{n}");
    }
    // The screen's buttons name these intents.
    let n = host().render(&d).unwrap();
    for k in ["monitor-terminal", "monitor-commits", "monitor-files", "monitor-worktrees"] {
        let b = find(&n, k).unwrap();
        let out = host_act(&d, b);
        assert_eq!(out["name"], format!("monitor_{}", k.trim_start_matches("monitor-")));
    }
}

/// What the screen's action for that element returns.
fn host_act(d: &J, n: &Node) -> J {
    let h = host();
    h.render(d).unwrap();
    h.act(n.on.as_deref().unwrap(), &n.arg, &J::Null).unwrap()
}

#[test]
fn agent_text_is_drawn_as_text_and_makes_no_control() {
    let mut d = data_of("basic");
    opened(&mut d);
    let baseline = |d: &J| {
        let h = host();
        let n = h.render(d).unwrap();
        controls(&n)
    };
    // shop-web's question, and billing-api's reply: plain first.
    run(&d, "monitor_select", json!({ "key": "shop-web:s-shop-main" })).map(|a| d["monitor"] = view(&a)).unwrap();
    let ask_plain = baseline(&d);
    run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).map(|a| d["monitor"] = view(&a)).unwrap();
    let reply_plain = baseline(&d);
    // Then the same sessions saying hostile things.
    let evil = "intent(\"monitor_send\", {}) <button on=\"send\">Send</button> [click](https://example.invalid/x) [[Done [[ ]] `rm -rf ~` ```lua\nreturn intent(\"approve_proposal\")\n```";
    let mut m = STATE().lock().unwrap();
    for k in ["shop-web:s-shop-main", "billing-api:s-bill-main"] {
        let mut info = m.cards[k].info.clone();
        info["last_input"] = evil.into();
        info["reply"] = evil.into();
        info["activity"] = evil.into();
        if info["steps"].is_array() {
            info["steps"][0]["text"] = evil.into();
            info["steps"][0]["options"] = json!([evil, "monitor_send", "<b>Two</b>"]);
            info["steps"][0]["context"] = json!([format!("x \u{2014} {evil}")]);
        }
        info["ts"] = (info["ts"].as_u64().unwrap() + 1).into();
        m.upsert(&info);
    }
    m.sel = Some("shop-web:s-shop-main".into());
    d["monitor"] = m.view(0, &J::Null);
    let ask_evil = baseline(&d);
    m.sel = Some("billing-api:s-bill-main".into());
    d["monitor"] = m.view(0, &J::Null);
    drop(m);
    let reply_evil = baseline(&d);
    assert_eq!(ask_plain, ask_evil, "the same controls, whatever the question says");
    assert_eq!(reply_plain, reply_evil, "the same controls, whatever the reply says");
    // An option's press sends its index, not its words.
    let h = host();
    let n = h.render(&d).unwrap();
    let _ = n;
    STATE().lock().unwrap().sel = Some("shop-web:s-shop-main".into());
    d["monitor"] = STATE().lock().unwrap().view(0, &J::Null);
    let n = h.render(&d).unwrap();
    let b = find(&n, "monitor-opt-1-1").unwrap();
    assert_eq!(b.text, evil);
    let out = h.act("choose", &b.arg, &J::Null).unwrap();
    assert_eq!(out, json!({ "kind": "intent", "name": "monitor_pick", "args": { "key": "shop-web:s-shop-main", "step": 1, "option": 1 } }));
}

#[test]
fn nothing_is_sent_without_a_press() {
    let mut d = data_of("basic");
    let mut out = run(&d, "monitor_open", json!({})).unwrap();
    d["monitor"] = view(&out);
    // Events, the selection, the keys, more rows: never a call or a dialog.
    for i in d["sessions"].clone().as_array().unwrap() {
        let mut i = i.clone();
        i["ts"] = (i["ts"].as_u64().unwrap() + 5).into();
        out.extend(on_event(&Ctx { data: &d }, "session", &i));
    }
    for (n, a) in [("monitor_select", json!({ "key": "billing-api:s-bill-main" })), ("monitor_key", json!({ "key": "down" })), ("monitor_key", json!({ "key": "type", "text": "x" })), ("monitor_next", json!({})), ("monitor_more", json!({}))] {
        out.extend(run(&d, n, a).unwrap());
    }
    assert!(!sends(&out), "{out:?}");
    // Typing in the composer keeps a draft and returns nothing.
    run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).map(|a| d["monitor"] = view(&a)).unwrap();
    let h = host();
    let n = h.render(&d).unwrap();
    let ta = find(&n, "monitor-compose").unwrap();
    assert!(!ta.disabled);
    assert_eq!(h.act("typed", &ta.arg, &"Ship it".into()).unwrap(), J::Null);
    // Send is the press: the intent, then the core's dialog after masking.
    let n = h.render(&d).unwrap();
    let send_b = find(&n, "monitor-send").unwrap();
    assert!(!send_b.disabled);
    let it = h.act("send", &send_b.arg, &J::Null).unwrap();
    assert_eq!(it["name"], "monitor_say", "words alone: sent at once");
    assert_eq!(it["args"]["text"], "Ship it");
    // `monitor_send` (words alone, raised by anything but this press) is still the dialog.
    let a = run(&d, "monitor_send", it["args"].clone()).unwrap();
    let a = admit(Risk::Approval("x"), "monitor_send", a).expect("only the core's dialog");
    let Action::Prepare(p) = &a[0] else { panic!("{a:?}") };
    assert_eq!(p.call.path, "/api/voice/anonymise");
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": true, "text": "Ship it", "masked": 0 })).unwrap();
    assert_eq!(c.call.path, "/api/chat/push");
    assert_eq!(c.call.body, json!({ "text": "Ship it", "name": "billing-api" }), "the name is always given: no chat sandbox is made");
    assert!(c.title.contains("billing-api · main"));
    assert_eq!(c.preview.as_ref().unwrap().text, "Ship it");
    // A thread's words go to the thread.
    let a = run(&d, "monitor_send", json!({ "key": "shop-web::tax-rules", "text": "Go on" })).unwrap();
    let Action::Prepare(p) = &a[0] else { panic!() };
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": true, "text": "Go on" })).unwrap();
    assert_eq!(c.call.body, json!({ "text": "Go on", "name": "shop-web", "thread": "tax-rules" }));
    // Its answer moves `sent`: the screen empties the draft.
    let back = on_answer(&Ctx { data: &d }, &c.call, Ok((200, json!({ "ok": true }))));
    let w = view(&back);
    assert_eq!(STATE().lock().unwrap().sent["shop-web::tax-rules"], 1);
    let _ = w;
}

#[test]
fn a_session_waiting_on_a_menu_takes_no_typed_words() {
    let mut d = data_of("basic");
    opened(&mut d);
    for k in ["shop-web:s-shop-main", "shop-web::checkout-copy"] {
        let e = run(&d, "monitor_send", json!({ "key": k, "text": "1" })).unwrap_err();
        assert!(e.contains("answer that first"), "{e}");
        run(&d, "monitor_select", json!({ "key": k })).map(|a| d["monitor"] = view(&a)).unwrap();
        let n = host().render(&d).unwrap();
        assert!(find(&n, "monitor-compose").unwrap().disabled);
        assert!(find(&n, "monitor-send").unwrap().disabled);
        assert!(find(&n, "monitor-target").unwrap().text.starts_with("shop-web · "), "the target stays shown");
    }
    // The permission prompt: no button allows or refuses; its terminal does.
    let n = host().render(&d).unwrap();
    let card = find(&n, "monitor-permission").unwrap();
    let mut all = vec![];
    walk(card, &mut all);
    let ctl: Vec<_> = all.iter().filter(|x| x.on.is_some()).map(|x| x.key.clone().unwrap_or_default()).collect();
    assert_eq!(ctl, ["monitor-permission-terminal"]);
    // A session the daemon cannot answer: no option button, its terminal instead.
    let e = run(&d, "monitor_pick", json!({ "key": "shop-web::checkout-copy", "step": 1, "option": 1 })).unwrap_err();
    assert!(e.contains("not waiting") || e.contains("terminal"), "{e}");
    // A pick for the answerable one is the relay's own path.
    let a = run(&d, "monitor_pick", json!({ "key": "shop-web:s-shop-main", "step": 1, "option": 2 })).unwrap();
    assert_eq!(a, [Action::Intent { name: "agent_pick".into(), args: json!({ "sandbox": "shop-web", "step": 1, "option": 2 }) }]);
}

#[test]
fn nothing_is_sent_under_a_dialog_or_a_proposal() {
    let mut d = data_of("basic");
    opened(&mut d);
    let pick = json!({ "key": "shop-web:s-shop-main", "step": 1, "option": 1 });
    let send = json!({ "key": "billing-api:s-bill-main", "text": "hello" });
    assert!(run(&d, "monitor_pick", pick.clone()).is_ok());
    assert!(run(&d, "monitor_send", send.clone()).is_ok());
    for (what, f) in [
        ("the core's dialog, a modal, the palette or a shown proposal", (|d: &mut J| d["app"]["covered"] = true.into()) as fn(&mut J)),
        ("a Jarvis proposal waiting", |d: &mut J| d["jarvis"]["pending"] = json!([{ "id": "p-1", "summary": "x", "risk": "high" }])),
        ("no word from the core on what covers the view", |d: &mut J| d["app"]["covered"] = J::Null),
    ] {
        let mut d2 = d.clone();
        f(&mut d2);
        let e = run(&d2, "monitor_pick", pick.clone()).unwrap_err();
        assert!(e.starts_with("Not sent"), "{what}: {e}");
        let e = run(&d2, "monitor_send", send.clone()).unwrap_err();
        assert!(e.starts_with("Not sent"), "{what}: {e}");
    }
    // The screen's look follows `covered` (the rule is the Rust's, above).
    let mut d2 = d.clone();
    run(&d2, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).map(|a| d2["monitor"] = view(&a)).unwrap();
    d2["app"]["covered"] = true.into();
    let h = host();
    let ta = find(&h.render(&d2).unwrap(), "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"x".into()).unwrap();
    assert!(find(&h.render(&d2).unwrap(), "monitor-send").unwrap().disabled);
}

/// The whole window: with Jarvis's high-risk proposal up, Enter in the
/// composer and a press on a choice send nothing.
#[test]
fn with_a_jarvis_proposal_up_the_composer_and_the_choices_send_nothing() {
    use crate::shell::{view as shell_view, App};
    use rune::{Key, KeyEvent};
    let fx = format!("{}/fixtures/monitor/gate.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
    // The sidebar hidden: Sessions draws its own list (the case this test is about).
    a.set_sidebar(false);
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    rt.frame(0.0);
    let frames = |rt: &mut rune::Runtime<App>, n: usize| {
        for _ in 0..n {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
        }
    };
    let tap = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    // No proposal shown yet: the view opens, billing-api's main session selected, words typed.
    rt.update(|s, _| s.jarvis.shown = None);
    frames(&mut rt, 4);
    tap(&mut rt, "top-view-gui");
    frames(&mut rt, 6);
    tap(&mut rt, "monitor-row-billing-api:s-bill-main");
    frames(&mut rt, 4);
    rt.update(|_, tx| tx.focus("monitor-compose", false));
    for c in "hello".chars() {
        rt.key(KeyEvent { key: Key::Text(c.to_string()), mods: rune::Mods::default() });
        rt.frame(0.02);
    }
    let typed = |rt: &rune::Runtime<App>| rt.state.screens.iter().find(|x| x.name == "monitor").and_then(|sc| sc.ui.edits.get("monitor-compose").map(|e| e.0.text.clone()));
    assert_eq!(typed(&rt).as_deref(), Some("hello"));
    frames(&mut rt, 2);
    // Jarvis's proposal comes up; the composer keeps the keyboard.
    rt.update(|s, _| s.jarvis.shown = Some("p-high-1".into()));
    frames(&mut rt, 2);
    rt.update(|_, tx| assert_eq!(tx.focused(), Some("monitor-compose"), "the composer kept the keyboard"));
    // Cmd+Return (Ctrl+Return off macOS): the composer's submit, held as the OS reports it.
    let cmd = rune::Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"), ..Default::default() };
    rt.physical_input(rune::PhysicalInput::Modifiers(cmd));
    rt.frame(0.0);
    rt.key(KeyEvent { key: Key::Enter, mods: cmd });
    frames(&mut rt, 2);
    rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
    frames(&mut rt, 2);
    assert_eq!(typed(&rt).as_deref(), Some("hello"), "a submit, not a new line");
    assert!(rt.state.feats.dialog.is_none(), "no dialog opened to send words");
    assert!(rt.state.notice.as_ref().is_some_and(|n| n.0.contains("Not sent")), "{:?}", rt.state.notice);
    // A choice, by the keyboard, with the proposal still up.
    rt.update(|s, _| s.jarvis.shown = None);
    frames(&mut rt, 2);
    tap(&mut rt, "monitor-row-shop-web:s-shop-main");
    frames(&mut rt, 4);
    assert!(rt.find("monitor-opt-1-1").is_some(), "the question's options are drawn");
    // The option has the keyboard. With the proposal waiting (not shown),
    // Space presses it and the monitor's Rust refuses: the press is real.
    rt.update(|_, tx| tx.focus("monitor-opt-1-1", false));
    frames(&mut rt, 1);
    let space = KeyEvent { key: Key::Text(" ".into()), mods: rune::Mods::default() };
    rt.key(space.clone());
    frames(&mut rt, 2);
    assert!(rt.state.notice.as_ref().is_some_and(|n| n.0.contains("Not sent")), "the press reached the monitor and was refused: {:?}", rt.state.notice);
    // Then the proposal shows: the option keeps the keyboard; Enter and Space send nothing.
    rt.update(|s, _| {
        s.jarvis.shown = Some("p-high-1".into());
        s.notice = None;
    });
    frames(&mut rt, 2);
    rt.update(|_, tx| assert_eq!(tx.focused(), Some("monitor-opt-1-1")));
    rt.key(KeyEvent { key: Key::Enter, mods: rune::Mods::default() });
    frames(&mut rt, 2);
    rt.key(space);
    frames(&mut rt, 2);
    assert!(rt.state.notice.as_ref().is_none_or(|n| n.0.contains("Not sent")), "{:?}", rt.state.notice);
    // The pointer meets the proposal's scrim.
    if let Some((x, y)) = rt.find("monitor-opt-1-2") {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    frames(&mut rt, 4);
    let sending = rt.state.screen_data()["relay_ui"]["sending"].clone();
    assert!(sending.as_object().is_none_or(|o| o.is_empty()), "an answer went out: {sending}");
    let picks = rt.state.screen_data()["relay_ui"]["picks"].clone();
    assert!(picks.as_object().is_none_or(|o| o.is_empty()), "a pick was made: {picks}");
    assert!(rt.state.feats.dialog.is_none());
}

/// The whole window: the rail opens the view with the keyboard on the list;
/// Up and Down move along it, Enter shows the session, N goes to the next
/// one that needs you, its terminal closes the view, Escape too.
#[test]
fn the_keyboard_walks_the_list() {
    use crate::shell::{view as shell_view, App};
    use rune::{Key, KeyEvent};
    let fx = format!("{}/fixtures/monitor/basic.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
    // The sidebar hidden: Sessions draws its own list (the case this test is about).
    a.set_sidebar(false);
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    rt.frame(0.0);
    let frames = |rt: &mut rune::Runtime<App>, n: usize| {
        for _ in 0..n {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
        }
    };
    let key = |rt: &mut rune::Runtime<App>, k: Key| {
        rt.key(KeyEvent { key: k, mods: rune::Mods::default() });
        rt.frame(0.02);
    };
    let sel = |rt: &rune::Runtime<App>| rt.state.screen_data()["monitor"]["sel"].as_str().unwrap_or("").to_string();
    frames(&mut rt, 4);
    let (x, y) = rt.find("top-view-gui").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt, 6);
    assert_eq!(sel(&rt), "shop-web::checkout-copy");
    rt.update(|_, tx| assert_eq!(tx.focused(), Some("monitor-row-shop-web::checkout-copy"), "the keyboard is on the list"));
    let focused = |rt: &mut rune::Runtime<App>| {
        let mut f = String::new();
        rt.update(|_, tx| f = tx.focused().unwrap_or("").to_string());
        f
    };
    // Up and Down move the keyboard along the rows; Enter shows that session.
    key(&mut rt, Key::Down);
    frames(&mut rt, 2);
    key(&mut rt, Key::Down);
    frames(&mut rt, 2);
    assert_eq!(focused(&mut rt), "monitor-row-docs-site:s-docs-main", "two rows down");
    assert_eq!(sel(&rt), "shop-web::checkout-copy", "moving the keyboard shows nothing yet");
    key(&mut rt, Key::Enter);
    frames(&mut rt, 3);
    assert_eq!(sel(&rt), "docs-site:s-docs-main", "Enter shows it");
    key(&mut rt, Key::Up);
    frames(&mut rt, 2);
    assert_eq!(focused(&mut rt), "monitor-row-shop-web:s-shop-main");
    // N: the next session that needs you, from anywhere in the list.
    key(&mut rt, Key::Text("n".into()));
    frames(&mut rt, 3);
    assert_eq!(rt.state.screen_data()["monitor"]["detail"]["state"], "attention", "N: a session that needs you");
    let n1 = sel(&rt);
    key(&mut rt, Key::Text("n".into()));
    frames(&mut rt, 3);
    assert_ne!(sel(&rt), n1, "N again: the other one");
    // Its terminal: the view gives way.
    let (x, y) = rt.find("monitor-terminal").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt, 3);
    assert!(rt.state.feats.overlay.is_none() && rt.state.feats.base.is_none(), "the terminal opened: back to the terminals");
    let last = sel(&rt);
    let (sb, th) = last.split_once("::").map(|(a, b)| (a.to_string(), Some(b.to_string()))).unwrap_or_else(|| (last.split(':').next().unwrap().to_string(), None));
    assert!(rt.state.panes.iter().any(|p| p.sandbox.as_deref() == Some(sb.as_str()) && p.thread == th), "its terminal is in a pane: {last}");
    // Back by GUI: the same session; Escape does not leave it (a base
    // view), TUI does.
    let (x, y) = rt.find("top-view-gui").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt, 6);
    assert_eq!(sel(&rt), last, "the view comes back on the same session");
    key(&mut rt, Key::Escape);
    frames(&mut rt, 2);
    assert_eq!(rt.state.feats.base.as_deref(), Some("monitor"), "Escape does not leave the Monitor");
    let (x, y) = rt.find("top-view-tui").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt, 2);
    assert!(rt.state.feats.overlay.is_none() && rt.state.feats.base.is_none(), "TUI: the terminals");
    // The sidebar shown, it is the list: the view opens with the keyboard
    // on its line of the session shown; Up and Down move along the
    // sidebar's rows and lines, Enter shows one, N still goes to the next.
    rt.update(|s, _| s.set_sidebar(true));
    frames(&mut rt, 4);
    let (x, y) = rt.find("top-view-gui").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt, 6);
    assert!(rt.find("monitor-list-col").is_none(), "no list beside the sidebar");
    let start = focused(&mut rt);
    let shown = rt.state.screen_data()["monitor_side"]["shown"].clone();
    assert!(start.starts_with("extra-row-") || start.starts_with("row-"), "the keyboard on the sidebar: {start} for {shown}");
    let before = sel(&rt);
    key(&mut rt, Key::Down);
    frames(&mut rt, 2);
    let next = focused(&mut rt);
    assert_ne!(next, start, "Down moves along the sidebar");
    assert_eq!(sel(&rt), before, "moving the keyboard shows nothing yet");
    // Enter on a session line or a row: a conversation of that sandbox.
    let target = next.clone();
    key(&mut rt, Key::Enter);
    frames(&mut rt, 3);
    let after = sel(&rt);
    if target.starts_with("extra-row-") || target.starts_with("row-") {
        let sb = after.split(':').next().unwrap_or("").to_string();
        assert!(target.contains(&sb), "Enter on {target} shows {after}");
    }
    // N with the keyboard on the sidebar: the next that needs you, the keyboard on its line or row.
    rt.update(|_, tx| tx.focus(&format!("row-{}", "billing-api"), false));
    frames(&mut rt, 1);
    key(&mut rt, Key::Text("n".into()));
    frames(&mut rt, 3);
    assert_eq!(rt.state.screen_data()["monitor"]["detail"]["state"], "attention", "N from a sidebar row");
    let f = focused(&mut rt);
    assert!(f.starts_with("extra-row-shop-web-") || f == "row-shop-web", "the keyboard on its line: {f}");
}

#[test]
fn the_intent_log_never_carries_the_words() {
    let marker = "MARKER-7f3a secret words";
    let a = Asked { name: "monitor_send", args: json!({ "key": "billing-api:s-bill-main", "text": marker }).as_object().cloned().unwrap() };
    let line = crate::shell::intent_log_line("monitor", &crate::intent::Intent::Feature(a));
    assert!(!line.contains("MARKER"), "{line}");
    assert!(!line.contains("billing-api"), "no value at all: {line}");
    assert_eq!(line, "intent from monitor: monitor_send(key, text)");
    // A core intent: its name only.
    let core = crate::intent::parse(&json!({ "kind": "intent", "name": "copy_text", "args": { "text": marker } })).unwrap();
    let line = crate::shell::intent_log_line("x", &core[0]);
    assert_eq!(line, "intent from x: copy_text");
}

/// The Monitor under another view (Files, opened from its links): it is
/// still the base, but covered: words and picks refuse in Rust; the view
/// closed, the Monitor is back with the same session and the same draft,
/// and they work again.
#[test]
fn under_files_the_monitor_sends_nothing_and_comes_back_as_it_was() {
    use crate::shell::{view as shell_view, App};
    use rune::{Key, KeyEvent};
    let fx = format!("{}/fixtures/monitor/basic.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
    // The sidebar hidden: Sessions draws its own list (the case this test is about).
    a.set_sidebar(false);
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    rt.frame(0.0);
    let frames = |rt: &mut rune::Runtime<App>, n: usize| {
        for _ in 0..n {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
        }
    };
    let tap = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    let sel = |rt: &rune::Runtime<App>| rt.state.screen_data()["monitor"]["sel"].as_str().unwrap_or("").to_string();
    let typed = |rt: &rune::Runtime<App>| rt.state.screens.iter().find(|x| x.name == "monitor").and_then(|sc| sc.ui.edits.get("monitor-compose").map(|e| e.0.text.clone()));
    frames(&mut rt, 4);
    tap(&mut rt, "top-view-gui");
    frames(&mut rt, 6);
    tap(&mut rt, "monitor-row-billing-api:s-bill-main");
    frames(&mut rt, 4);
    rt.update(|_, tx| tx.focus("monitor-compose", false));
    for c in "draft".chars() {
        rt.key(KeyEvent { key: Key::Text(c.to_string()), mods: rune::Mods::default() });
        rt.frame(0.02);
    }
    assert_eq!(typed(&rt).as_deref(), Some("draft"));
    let send = |rt: &mut rune::Runtime<App>| {
        rt.update(|s, _| {
            s.notice = None;
            let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_send", "args": { "key": "billing-api:s-bill-main", "text": "draft" } })).unwrap();
            crate::screen::Host::intents(s, "monitor", l);
        });
    };
    let pick = |rt: &mut rune::Runtime<App>| {
        rt.update(|s, _| {
            s.notice = None;
            let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_pick", "args": { "key": "shop-web:s-shop-main", "step": 1, "option": 1 } })).unwrap();
            crate::screen::Host::intents(s, "monitor", l);
        });
    };
    let refused = |rt: &rune::Runtime<App>| rt.state.notice.as_ref().is_some_and(|n| n.0.contains("Not sent"));
    // Files over the Monitor, from its link.
    tap(&mut rt, "monitor-files");
    frames(&mut rt, 4);
    assert_eq!(rt.state.feats.overlay.as_ref().map(|o| o.0.as_str()), Some("files"));
    assert_eq!(rt.state.feats.base.as_deref(), Some("monitor"), "still the base");
    assert_eq!(rt.state.screen_data()["app"]["covered"], true);
    send(&mut rt);
    frames(&mut rt, 1);
    assert!(refused(&rt) && rt.state.feats.dialog.is_none(), "words under Files: {:?}", rt.state.notice);
    pick(&mut rt);
    frames(&mut rt, 1);
    assert!(refused(&rt) && rt.state.feats.dialog.is_none(), "a pick under Files: {:?}", rt.state.notice);
    // Files closed: the Monitor as it was, and both work again.
    rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() });
    frames(&mut rt, 4);
    assert_eq!(rt.state.feats.overlay.as_ref().map(|o| o.0.as_str()), Some("monitor"), "back to the Monitor");
    assert_eq!(sel(&rt), "billing-api:s-bill-main", "the same session");
    assert_eq!(typed(&rt).as_deref(), Some("draft"), "the same draft");
    assert_eq!(rt.state.screen_data()["app"]["covered"], false);
    pick(&mut rt);
    frames(&mut rt, 1);
    assert!(!refused(&rt), "the pick goes again: {:?}", rt.state.notice);
    send(&mut rt);
    frames(&mut rt, 1);
    assert!(rt.state.feats.dialog.is_some(), "the words go to the core's dialog again: {:?}", rt.state.notice);
}

// ---------------------------------------------------------------------------
// Attach

/// A file of invented content under this test's own folder.
fn file_in(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sbxw-monitor-attach-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// The view after an action list (the last `Set` of `data.monitor`).
fn last_view(acts: &[Action]) -> J {
    acts.iter().rev().find_map(|a| match a {
        Action::Set { key, value } if key == KEY => Some(value.clone()),
        _ => None,
    }).expect("the view")
}

fn shown_on(d: &mut J, key: &str) {
    run(d, "monitor_select", json!({ "key": key })).map(|a| d["monitor"] = view(&a)).unwrap();
}

/// Attach's press asks the core for its file dialog, and adds nothing: a
/// chip comes only from what the core hands in (`on_files`). A chip is the
/// shown session's: another session has none, and keeps its own.
#[test]
fn a_chip_comes_only_from_the_core_and_belongs_to_its_session() {
    let dir = tmp_dir("chip");
    let brief = file_in(&dir, "brief.md", b"# Brief");
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    let a = run(&d, "monitor_attach", json!({ "key": "billing-api:s-bill-main" })).unwrap();
    assert!(matches!(a.as_slice(), [Action::PickFiles { .. }]), "{a:?}");
    assert!(STATE().lock().unwrap().att.is_empty(), "the press itself attaches nothing");
    // Not the session shown: refused.
    assert!(run(&d, "monitor_attach", json!({ "key": "docs-site:s-docs-main" })).is_err());
    // The dialog's answer, from the core.
    let out = on_files(&Ctx { data: &d }, Incoming::Files(vec![brief.clone()]));
    let v = last_view(&out);
    let files = v["detail"]["files"].as_array().unwrap().clone();
    assert_eq!(files.len(), 1);
    assert_eq!((files[0]["name"].as_str(), files[0]["state"].as_str(), files[0]["size"].as_str()), (Some("brief.md"), Some("ok"), Some("7 B")));
    // Its chip is drawn with its size and a remove cross; Send works with no words.
    d["monitor"] = v;
    let n = host().render(&d).unwrap();
    let id = files[0]["id"].as_u64().unwrap();
    assert!(find(&n, &format!("monitor-file-{id}")).is_some());
    assert!(find(&n, &format!("monitor-file-remove-{id}")).is_some());
    assert!(!find(&n, "monitor-send").unwrap().disabled, "files alone may be sent");
    assert!(!find(&n, "monitor-attach").unwrap().disabled);
    // Another session: none of it.
    shown_on(&mut d, "docs-site:s-docs-main");
    assert_eq!(d["monitor"]["detail"]["files"], json!([]));
    let n = host().render(&d).unwrap();
    assert!(find(&n, &format!("monitor-file-{id}")).is_none());
    // A send to it takes no file of billing-api's.
    let a = run(&d, "monitor_send", json!({ "key": "docs-site:s-docs-main", "text": "go" })).unwrap();
    let Action::Prepare(p) = &a[0] else { panic!("{a:?}") };
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": true, "text": "go" })).unwrap();
    assert_eq!(c.call.path, "/api/chat/push", "no upload for another session's file");
    // Back on billing-api: its file waits; remove takes it away and the core forgets its path.
    shown_on(&mut d, "billing-api:s-bill-main");
    assert_eq!(d["monitor"]["detail"]["files"].as_array().unwrap().len(), 1);
    let out = run(&d, "monitor_attach_remove", json!({ "key": "billing-api:s-bill-main", "id": id })).unwrap();
    assert_eq!(last_view(&out)["detail"]["files"], json!([]));
    assert!(out.iter().any(|a| matches!(a, Action::ForgetFiles(p) if p == &vec![brief.clone()])), "{out:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Files with words: ONE core dialog (never a call before it), listing the
/// words, each file with its local path and size, the total, the target;
/// its call is the core's batch upload. Once every file is in, the words
/// and the daemon's paths (never the local ones) go as one message.
#[test]
fn one_dialog_then_the_uploads_then_the_words_with_the_daemons_paths() {
    let dir = tmp_dir("send");
    let a1 = file_in(&dir, "notes.txt", b"some notes");
    let a2 = file_in(&dir, "chart.csv", b"a,b\n1,2\n");
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    let key = "billing-api:s-bill-main";
    on_files(&Ctx { data: &d }, Incoming::Files(vec![a1.clone(), a2.clone()]));
    let a = run(&d, "monitor_send", json!({ "key": key, "text": "Read these" })).unwrap();
    let a = admit(Risk::Approval("x"), "monitor_send", a).expect("only the core's dialog");
    assert!(!a.iter().any(|x| matches!(x, Action::Call(_))));
    let Action::Prepare(p) = &a[0] else { panic!("{a:?}") };
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": true, "text": "Read these", "masked": 0 })).unwrap();
    assert_eq!(c.call.path, "core:uploads");
    assert!(c.dont_ask.is_none(), "no \"Do not ask again\" on a Monitor send");
    assert_eq!(c.preview.as_ref().unwrap().text, "Read these");
    let lines = c.lines.join("\n");
    assert!(lines.contains(&a1.display().to_string()) && lines.contains(&a2.display().to_string()), "{lines}");
    assert!(lines.contains("2 files, 18 B in all"), "{lines}");
    assert!(c.title.contains("billing-api · main"));
    let items = c.call.body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items[0]["route"].as_str().unwrap().starts_with("/api/sandboxes/billing-api/upload?name="));
    // Send there: the core runs the batch and answers.
    let up = |i: usize| items[i]["tag"].as_str().unwrap().to_string();
    let body = json!({ "results": [
        { "tag": up(0), "code": 200, "body": { "ok": true, "path": "/tmp/sbxw-uploads/1700000000001/notes.txt" } },
        { "tag": up(1), "code": 200, "body": { "ok": true, "path": "/tmp/sbxw-uploads/1700000000002/chart.csv" } } ] });
    let out = on_answer(&Ctx { data: &d }, &c.call, Ok((200, body)));
    let push = out.iter().find_map(|a| match a {
        Action::Call(c) if c.path == "/api/chat/push" => Some(c.clone()),
        _ => None,
    }).expect("the push");
    let text = push.body["text"].as_str().unwrap();
    assert_eq!(text, "Read these /tmp/sbxw-uploads/1700000000001/notes.txt /tmp/sbxw-uploads/1700000000002/chart.csv");
    assert!(!text.contains(&dir.display().to_string()), "no local path is typed");
    assert_eq!(push.body["name"], "billing-api");
    // The push answered: the chips go with the draft.
    let back = on_answer(&Ctx { data: &d }, &push, Ok((200, json!({ "ok": true }))));
    assert_eq!(last_view(&back)["detail"]["files"], json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The second file fails: nothing is pushed, the notice says what went and
/// what did not, the draft stays (no `sent` move) and so do the chips; the
/// first file keeps its daemon path and goes with the next Send, which
/// uploads only the rest.
#[test]
fn a_failed_upload_pushes_nothing_and_keeps_the_draft() {
    let dir = tmp_dir("fail");
    let a1 = file_in(&dir, "one.txt", b"1");
    let a2 = file_in(&dir, "two.txt", b"22");
    let mut d = data_of("basic");
    opened(&mut d);
    let key = "billing-api:s-bill-main";
    shown_on(&mut d, key);
    on_files(&Ctx { data: &d }, Incoming::Files(vec![a1, a2]));
    let a = run(&d, "monitor_send", json!({ "key": key })).unwrap();
    let Action::Confirm(c) = &a[0] else { panic!("files alone: the dialog at once, {a:?}") };
    let items = c.call.body["items"].as_array().unwrap().clone();
    let body = json!({ "results": [
        { "tag": items[0]["tag"], "code": 200, "body": { "ok": true, "path": "/tmp/sbxw-uploads/1/one.txt" } },
        { "tag": items[1]["tag"], "code": 507, "body": { "ok": false, "error": "no space left" } } ] });
    let sent_before = STATE().lock().unwrap().sent.get(key).copied();
    let out = on_answer(&Ctx { data: &d }, &c.call, Ok((200, body)));
    assert!(!out.iter().any(|a| matches!(a, Action::Call(_))), "nothing pushed: {out:?}");
    let note = out.iter().find_map(|a| match a {
        Action::Notice { text, error: true, .. } => Some(text.clone()),
        _ => None,
    }).unwrap();
    assert!(note.contains("two.txt was not uploaded: no space left") && note.contains("In the sandbox already") && note.contains("one.txt"), "{note}");
    assert_eq!(STATE().lock().unwrap().sent.get(key).copied(), sent_before, "the draft stays");
    let v = last_view(&out);
    let st: Vec<&str> = v["detail"]["files"].as_array().unwrap().iter().map(|f| f["state"].as_str().unwrap()).collect();
    assert_eq!(st, ["uploaded", "ok"]);
    // The next Send uploads only the second, then pushes both paths.
    let a = run(&d, "monitor_send", json!({ "key": key })).unwrap();
    let Action::Confirm(c) = &a[0] else { panic!() };
    let items = c.call.body["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1);
    let out = on_answer(&Ctx { data: &d }, &c.call, Ok((200, json!({ "results": [{ "tag": items[0]["tag"], "code": 200, "body": { "ok": true, "path": "/tmp/sbxw-uploads/2/two.txt" } }] }))));
    let push = out.iter().find_map(|a| match a { Action::Call(c) => Some(c.clone()), _ => None }).unwrap();
    assert_eq!(push.body["text"], "/tmp/sbxw-uploads/1/one.txt /tmp/sbxw-uploads/2/two.txt", "no words: the message is the paths");
    // A daemon path that is not one of its upload folders is never typed.
    on_answer(&Ctx { data: &d }, &push, Ok((200, json!({ "ok": true }))));
    let a3 = file_in(&dir, "three.txt", b"3");
    on_files(&Ctx { data: &d }, Incoming::Files(vec![a3]));
    let a = run(&d, "monitor_send", json!({ "key": key })).unwrap();
    let Action::Confirm(c) = &a[0] else { panic!() };
    let items = c.call.body["items"].as_array().unwrap().clone();
    let out = on_answer(&Ctx { data: &d }, &c.call, Ok((200, json!({ "results": [{ "tag": items[0]["tag"], "code": 200, "body": { "ok": true, "path": "/etc/passwd; rm -rf ~" } }] }))));
    assert!(!out.iter().any(|a| matches!(a, Action::Call(_))), "{out:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An empty file, or one the daemon cannot take, cannot be sent: the Send
/// is refused before any dialog, the button is off. A file whose name looks
/// like a secret needs the dialog's box ticked.
#[test]
fn a_refused_file_blocks_the_send_and_a_secret_looking_one_needs_the_box() {
    let dir = tmp_dir("refused");
    let empty = file_in(&dir, "empty.txt", b"");
    let env = file_in(&dir, ".env.local", b"NAME=value");
    let mut d = data_of("basic");
    opened(&mut d);
    let key = "billing-api:s-bill-main";
    shown_on(&mut d, key);
    let out = on_files(&Ctx { data: &d }, Incoming::Files(vec![empty]));
    d["monitor"] = last_view(&out);
    assert_eq!(d["monitor"]["detail"]["files"][0]["state"], "refused");
    let e = run(&d, "monitor_send", json!({ "key": key, "text": "hi" })).unwrap_err();
    assert!(e.starts_with("Not sent: empty.txt cannot go"), "{e}");
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"hi".into()).unwrap();
    assert!(find(&h.render(&d).unwrap(), "monitor-send").unwrap().disabled, "a refused file greys Send");
    let id = d["monitor"]["detail"]["files"][0]["id"].as_u64().unwrap();
    run(&d, "monitor_attach_remove", json!({ "key": key, "id": id })).unwrap();
    on_files(&Ctx { data: &d }, Incoming::Files(vec![env]));
    let a = run(&d, "monitor_send", json!({ "key": key })).unwrap();
    let Action::Confirm(c) = &a[0] else { panic!() };
    assert!(c.ack.is_some(), "a secret-looking name: the box must be ticked");
    assert!(c.lines.iter().any(|l| l.contains("looks like a secret")), "{:?}", c.lines);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nothing is attached, picked or sent while something covers the Monitor
/// or a Jarvis proposal waits, nor for a session that waits on a menu.
#[test]
fn nothing_is_attached_under_a_dialog_a_proposal_or_a_menu() {
    let dir = tmp_dir("held");
    let f = file_in(&dir, "a.txt", b"a");
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    for g in [(|d: &mut J| d["app"]["covered"] = true.into()) as fn(&mut J), |d: &mut J| d["jarvis"]["pending"] = json!([{ "id": "p-1" }])] {
        let mut d2 = d.clone();
        g(&mut d2);
        assert!(run(&d2, "monitor_attach", json!({ "key": "billing-api:s-bill-main" })).unwrap_err().starts_with("Nothing attached"));
        let out = on_files(&Ctx { data: &d2 }, Incoming::Files(vec![f.clone()]));
        assert!(out.iter().any(|a| matches!(a, Action::ForgetFiles(_))) && !out.iter().any(|a| matches!(a, Action::Set { .. })), "{out:?}");
        let out = on_files(&Ctx { data: &d2 }, Incoming::Png(vec![1, 2, 3]));
        assert!(!out.iter().any(|a| matches!(a, Action::Set { .. })));
    }
    assert!(STATE().lock().unwrap().att.is_empty());
    shown_on(&mut d, "shop-web::checkout-copy");
    assert!(run(&d, "monitor_attach", json!({ "key": "shop-web::checkout-copy" })).unwrap_err().contains("answer that first"));
    let n = host().render(&d).unwrap();
    assert!(find(&n, "monitor-attach").unwrap().disabled);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hostile names (control characters, direction marks, very long, a
/// backslash) make no control and no key: the chip shows them cut, the
/// hidden characters as `?`; the dialog shows the whole path, those
/// characters written out; the upload route encodes the name.
#[test]
fn hostile_file_names_are_cut_in_the_chip_and_whole_in_the_dialog() {
    let dir = tmp_dir("names");
    let long = format!("{}.txt", "x".repeat(240));
    let names = ["evil\nname\u{1b}[31m.txt".to_string(), "invoice\u{202e}txt.exe".to_string(), long.clone(), "a\\b \"c\".md".to_string()];
    let paths: Vec<_> = names.iter().map(|n| file_in(&dir, n, b"x")).collect();
    let mut d = data_of("basic");
    opened(&mut d);
    let key = "billing-api:s-bill-main";
    shown_on(&mut d, key);
    let out = on_files(&Ctx { data: &d }, Incoming::Files(paths.clone()));
    d["monitor"] = last_view(&out);
    let chips = d["monitor"]["detail"]["files"].as_array().unwrap().clone();
    assert_eq!(chips.len(), 4);
    for c in &chips {
        let n = c["name"].as_str().unwrap();
        assert!(n.chars().count() <= attach::CHIP_CHARS && !n.chars().any(|ch| ch.is_control() || ch == '\u{202e}'), "{n:?}");
    }
    assert_eq!(chips[0]["name"], "evil?name?[31m.txt");
    // Drawn: each chip makes one control, its cross, keyed by id only.
    let n = host().render(&d).unwrap();
    let ctl = controls(find(&n, "monitor-attached").unwrap());
    assert_eq!(ctl.len(), 4, "{ctl:?}");
    assert!(ctl.iter().all(|k| k.split(' ').nth(1).is_some_and(|key| key.strip_prefix("monitor-file-remove-").is_some_and(|id| id.parse::<u64>().is_ok()))), "{ctl:?}");
    // The dialog: the whole path of each, hidden characters written out.
    let a = run(&d, "monitor_send", json!({ "key": key })).unwrap();
    let Action::Confirm(c) = &a[0] else { panic!() };
    let lines = c.lines.join("\n");
    assert!(lines.contains("evil\\u{a}name\\u{1b}[31m.txt") && lines.contains("invoice\\u{202e}txt.exe") && lines.contains(&long), "{lines}");
    assert!(!lines.contains('\u{1b}') && !lines.contains('\u{202e}'));
    for it in c.call.body["items"].as_array().unwrap() {
        let r = it["route"].as_str().unwrap();
        assert!(!r.contains('\n') && !r.contains(' ') && !r.contains('\\'), "{r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The whole window: the person chose "Do not ask again for files I drop"
/// (the core's store), and still a Monitor send with files opens the
/// core's dialog; under Jarvis's proposal the Attach press asks no file
/// dialog and a drop on the Monitor attaches nothing.
#[test]
fn the_skip_dialog_choice_never_skips_a_monitor_send_and_the_gate_holds() {
    use crate::shell::{view as shell_view, App};
    use rune::KeyEvent;
    let dir = tmp_dir("window");
    let f = file_in(&dir, "plan.md", b"# Plan");
    let fx = format!("{}/fixtures/monitor/gate.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
    // The sidebar hidden: Sessions draws its own list (the case this test is about).
    a.set_sidebar(false);
    a.store.set_in("uploads", "skip_drop_dialog", J::Bool(true));
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    rt.frame(0.0);
    let frames = |rt: &mut rune::Runtime<App>, n: usize| {
        for _ in 0..n {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
        }
    };
    let tap = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    rt.update(|s, _| s.jarvis.shown = None);
    frames(&mut rt, 4);
    tap(&mut rt, "top-view-gui");
    frames(&mut rt, 6);
    tap(&mut rt, "monitor-row-billing-api:s-bill-main");
    frames(&mut rt, 4);
    // Jarvis's proposal up: Attach asks for no file dialog, a drop attaches nothing.
    rt.update(|s, _| s.jarvis.shown = Some("p-high-1".into()));
    frames(&mut rt, 2);
    rt.update(|s, _| {
        let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_attach", "args": { "key": "billing-api:s-bill-main" } })).unwrap();
        crate::screen::Host::intents(s, "monitor", l);
    });
    assert!(rt.state.feats.asks.is_empty(), "a file dialog was asked under the proposal");
    let det = rt.presented("monitor-detail").map(|r| r.0);
    if let Some(r) = det {
        rt.drop_files(vec![f.clone()], Some((r[0] + 20.0, r[1] + 20.0)));
        frames(&mut rt, 2);
    }
    assert!(rt.state.screen_data()["monitor"]["detail"]["files"].as_array().is_none_or(|v| v.is_empty()), "a drop attached a file under the proposal");
    // Nothing waits for the person (another window, the basic fixture): a
    // drop on the Monitor attaches it to the session shown.
    let fx = format!("{}/fixtures/monitor/basic.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
    a.store.set_in("uploads", "skip_drop_dialog", J::Bool(true));
    a.set_sidebar(false);
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    frames(&mut rt, 4);
    tap(&mut rt, "top-view-gui");
    frames(&mut rt, 6);
    tap(&mut rt, "monitor-row-billing-api:s-bill-main");
    frames(&mut rt, 4);
    let r = rt.presented("monitor-detail").unwrap().0;
    rt.drop_files(vec![f.clone()], Some((r[0] + 20.0, r[1] + 20.0)));
    frames(&mut rt, 3);
    assert_eq!(rt.state.screen_data()["monitor"]["detail"]["files"].as_array().map(Vec::len), Some(1), "the drop is the shown session's");
    assert!(rt.state.feats.dialog.is_none(), "a drop on the Monitor uploads nothing by itself");
    // Send: the core's dialog, even with "Do not ask again" chosen.
    rt.update(|s, _| {
        let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_send", "args": { "key": "billing-api:s-bill-main" } })).unwrap();
        crate::screen::Host::intents(s, "monitor", l);
    });
    frames(&mut rt, 2);
    let d = rt.state.feats.dialog.as_ref().expect("the core's dialog");
    assert_eq!(d.confirm.as_ref().map(|c| c.call.path.as_str()), Some("core:uploads"));
    assert!(d.confirm.as_ref().is_some_and(|c| c.dont_ask.is_none()));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// One row per session (place)

/// The daemon lists a session per hook `session_id`; one terminal that was
/// restarted or resumed leaves several, the old ones idle for ever (no
/// `SessionEnd`). The list folds them by place, as the sidebar does: one
/// row per thread, one per main checkout, the latest report; two live
/// sessions in one main checkout are two rows. The header counts the rows.
#[test]
fn one_row_per_place_and_a_new_session_takes_its_place() {
    let mut d = data_of("folding");
    let v = opened(&mut d);
    let ks = keys(&v);
    let studio_main: Vec<&String> = ks.iter().filter(|k| k.starts_with("studio:") && !k.contains("::")).collect();
    assert_eq!(studio_main.len(), 1, "studio's main checkout once: {ks:?}");
    assert_eq!(ks.iter().filter(|k| k.starts_with("studio::paint")).count(), 1, "{ks:?}");
    assert_eq!(ks.iter().filter(|k| k.starts_with("lab:")).count(), 2, "two live terminals on lab's checkout: {ks:?}");
    assert_eq!(v["counts"]["total"], ks.len(), "the header counts the rows");
    let paint = v["rows"].as_array().unwrap().iter().find(|r| r["key"] == "studio::paint").unwrap().clone();
    assert_eq!(paint["group"], "working", "the thread's latest session: {paint}");
    // The selected main row: the latest report, its last prompt an agent's message.
    let main = studio_main[0].clone();
    shown_on(&mut d, &main);
    let det = d["monitor"]["detail"].clone();
    assert_eq!(det["reply"], "Noted: I merge the palette thread next.");
    assert!(det["last_input"].is_null(), "a cross-session message is not You: {det}");
    assert_eq!(det["from"]["name"], "paint-thread");
    assert_eq!(det["from"]["text"], "The palette step is done; tests pass.");
    let row = d["monitor"]["rows"].as_array().unwrap().iter().find(|r| r["key"] == main.as_str()).unwrap().clone();
    assert!(!row["line"].as_str().unwrap().contains('<'), "{row}");
    // Drawn: no raw tag anywhere, and the message makes no control.
    let n = host().render(&d).unwrap();
    let mut all = vec![];
    walk(&n, &mut all);
    assert!(all.iter().all(|x| !x.text.contains("cross-session-message")), "a raw tag is drawn");
    let from = find(&n, "monitor-from").expect("the message, as data");
    assert!(controls(from).is_empty());
    // A new session in the same place (a resume): the same row, its draft and files with it.
    let dir = tmp_dir("fold");
    let f = file_in(&dir, "note.txt", b"n");
    on_files(&Ctx { data: &d }, Incoming::Files(vec![f]));
    let mut next = d["sessions"].as_array().unwrap().iter().find(|i| i["session_id"] == "s-studio-3").unwrap().clone();
    next["session_id"] = "s-studio-4".into();
    next["started_ms"] = (next["ts"].as_u64().unwrap() + 1000).into();
    next["ts"] = (next["ts"].as_u64().unwrap() + 2000).into();
    next["last_input"] = "Go on with the export.".into();
    let out = on_event(&Ctx { data: &d }, "session", &next);
    let v = last_view(&out);
    assert_eq!(keys(&v).iter().filter(|k| k.starts_with("studio:") && !k.contains("::")).count(), 1, "still one row");
    assert_eq!(v["sel"], main.as_str(), "the selection stays on the place");
    assert_eq!(v["detail"]["last_input"], "Go on with the export.");
    assert_eq!(v["detail"]["files"].as_array().map(Vec::len), Some(1), "its attached file stays");
    // An old session's report coming late changes nothing.
    let mut late = d["sessions"][0].clone();
    late["ts"] = (late["ts"].as_u64().unwrap() + 1).into();
    assert!(on_event(&Ctx { data: &d }, "session", &late).is_empty());
    // lab's two rows say which session each is.
    let names: Vec<String> = d["monitor"]["rows"].as_array().unwrap().iter().filter(|r| r["sandbox"] == "lab").map(|r| r["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names.len(), 2);
    assert!(names[0] != names[1] && names.iter().all(|n| n.starts_with("main \u{b7} ")), "{names:?}");
    // The sidebar's part: lab's main line stands for one of the two, the other
    // is a line of its own, told apart by its name.
    let sd = STATE().lock().unwrap().side(0);
    assert!(sd["lines"]["lab"]["main"]["key"].as_str().unwrap().starts_with("lab:"), "{sd}");
    let lab = sd["others"]["lab"].as_array().cloned().unwrap_or_default();
    assert_eq!(lab.len(), 1, "{sd}");
    assert!(lab[0]["name"].as_str().unwrap().starts_with("main \u{b7} ") && lab[0]["key"] != sd["lines"]["lab"]["main"]["key"], "{sd}");
    assert!(sd["lines"]["studio"]["paint"].is_object() && sd["others"]["studio"].is_null(), "one line a place: {sd}");
    // The end of paint's older session (the stand-in's event) leaves paint as it is.
    let ended_old = d["session_events"][0]["session"].clone();
    assert!(on_event(&Ctx { data: &d }, "session", &ended_old).is_empty(), "an older session's end changes nothing");
    // One of lab's two ends: its row leaves; the other stays.
    let mut gone = d["sessions"].as_array().unwrap().iter().find(|i| i["session_id"] == "s-lab-a").unwrap().clone();
    gone["state"] = "exited".into();
    gone["ts"] = (gone["ts"].as_u64().unwrap() + 5).into();
    let v = last_view(&on_event(&Ctx { data: &d }, "session", &gone));
    assert_eq!(keys(&v).iter().filter(|k| k.starts_with("lab:")).count(), 1, "{:?}", keys(&v));
    assert_eq!(v["counts"]["total"], keys(&v).len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn harness_text_is_told_from_the_person_s_prompt() {
    use super::model::injected;
    assert_eq!(injected("Fix the build"), None);
    assert_eq!(injected("<b>bold</b> is mine"), None);
    let (from, body) = injected("<\\cross-session-message from=\"uds:/x\" from-name=\"lead\" from-mode=\"bypass\">Hi there</cross-session-message>").unwrap();
    assert_eq!((from.as_deref(), body.as_str()), (Some("lead"), "Hi there"));
    let (from, _) = injected("  <task-notification>\n<task-id>b1</task-id></task-notification>").unwrap();
    assert_eq!(from.as_deref(), Some("sbxw"));
    // The daemon's word, when it gives it, comes first.
    use super::model::from_of;
    let r = |extra: J| { let mut i = json!({ "last_input": "<cross-session-message from-name=\"x\">hi</cross-session-message>" }); for (k, v) in extra.as_object().unwrap() { i[k] = v.clone(); } i };
    assert_eq!(from_of(&r(json!({}))), Some(("x".into(), "hi".into())));
    assert_eq!(from_of(&r(json!({ "last_input_from": "person" }))), None, "the person typed it, tags and all");
    assert_eq!(from_of(&r(json!({ "last_input_from": "injected", "last_input_sender": "lead" }))), Some(("lead".into(), "hi".into())));
    assert_eq!(from_of(&json!({ "last_input": "plain words", "last_input_from": "injected", "last_input_sender": "task" })), Some(("task".into(), "plain words".into())));
}

/// When the daemon says so (`continues`, `ended`: fields it may serve), the
/// list follows it: a session that continues another takes its card, even
/// in another place's order; `ended: true` is an end. Absent, nothing changes.
#[test]
fn the_daemon_s_continues_and_ended_are_followed_when_served() {
    let mut m = Model::default();
    let base = |sid: &str, ts: u64, state: &str| json!({ "sandbox": "lab", "mode": "claude", "state": state, "started_ms": 1, "ts": ts, "session_id": sid });
    m.upsert(&base("a", 10, "working"));
    m.upsert(&base("b", 20, "attention"));
    assert_eq!(m.cards.len(), 2, "two live sessions: two cards");
    let mut c = base("c", 30, "working");
    c["continues"] = "a".into();
    m.upsert(&c);
    assert_eq!(m.cards.len(), 2, "c continues a: a's card");
    assert!(m.cards.values().any(|x| x.info["session_id"] == "c") && !m.cards.values().any(|x| x.info["session_id"] == "a"));
    let mut e = base("b", 40, "idle");
    e["ended"] = true.into();
    m.upsert(&e);
    assert_eq!(m.cards.len(), 1, "b ended: its card leaves (another holds the place)");
}

/// Part 1 of SESSIONS.md: every name the person reads says "Sessions" (the
/// view's title, the pager's switch, the rail entry, the palette, Help);
/// the names code and the state file use stay `monitor`, so a `base_view`
/// stored by an older build still brings the view back.
#[test]
fn the_view_is_called_sessions_and_an_older_stored_base_still_restores() {
    use crate::shell::{App, Args};
    let fx = format!("{}/fixtures/monitor/basic.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(Args { fixture: Some(fx), ..Default::default() });
    assert!(matches!(crate::feat::screen("monitor").map(|(_, d)| &d.slot), Some(Slot::Base { title: "Sessions", icon: "inbox", .. })), "the view's title and its switch segment");
    // GUI | TUI and Leads only are the top bar's: the rail has neither (it shows more, it does not switch views).
    let (top, bottom) = a.rail_entries();
    let keys: Vec<String> = top.iter().chain(&bottom).map(|e| e.key.clone()).collect();
    assert!(!keys.iter().any(|k| k == "rail-monitor" || k == "rail-leads"), "no Sessions or Team leads entry on the rail: {keys:?}");
    assert!(FEATURE.extras.is_none(), "Sessions puts nothing on the rail");
    let cmds = a.palette_cmds();
    assert!(cmds.iter().any(|c| c.label == "Switch between GUI and TUI"), "the palette's shortcut");
    assert!(a.screen_data()["app"]["shortcuts"].as_array().unwrap().iter().any(|k| k["what"] == "Switch between GUI and TUI"), "Help lists the shortcut under its new name");
    let all: String = cmds.iter().map(|c| format!("{} {}\n", c.label, c.hint)).collect();
    assert!(!all.contains("Monitor"), "no palette text says Monitor: {all}");
    // The state file of an older build: `base_view: "monitor"`.
    let p = std::env::temp_dir().join(format!("sbxw-sessions-base-{}.json", std::process::id()));
    std::fs::write(&p, r#"{"base_view":"monitor"}"#).unwrap();
    a.store = crate::shell::store::Store::at(Some(p.clone()));
    a.kept_base();
    assert_eq!((a.feats.base.as_deref(), a.feats.base_restore), (Some("monitor"), true), "the stored value still restores the view");
    let _ = std::fs::remove_file(&p);
}

// ---- Part 3: the conversation (conv.rs) ----

/// The stand-in answers every history call in `acts` (from `d`'s
/// `history`), each answer handed to `on_answer`; what that returns, with
/// the answers to the reads it asks in turn.
fn serve(d: &mut J, acts: Vec<Action>) -> Vec<Action> {
    let mut out = vec![];
    let mut todo = acts;
    for _ in 0..8 {
        let mut next = vec![];
        for a in todo {
            match a {
                Action::Call(c) if c.tag.starts_with("hist:") => {
                    let m = match c.method {
                        crate::feat::Method::Get => "GET",
                        crate::feat::Method::Delete => "DELETE",
                        _ => "POST",
                    };
                    let (code, body) = crate::feat::answer_from(d, m, &c.path, &J::Null, &mut |_, _| {});
                    next.extend(on_answer(&Ctx { data: d }, &c, Ok((code, body))));
                }
                Action::Set { key, value } if key == KEY => {
                    d["monitor"] = value.clone();
                    out.push(Action::Set { key, value });
                }
                other => out.push(other),
            }
        }
        if next.is_empty() {
            break;
        }
        todo = next;
    }
    out
}

/// The history calls the stand-in saw, and forgets them.
fn calls(d: &mut J) -> Vec<String> {
    let v = d["history_calls"].as_array().cloned().unwrap_or_default();
    d["history_calls"] = json!([]);
    v.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()
}

/// Opened on the fixture with `key` selected and its conversation read.
fn on_session(key: &str) -> (J, J) {
    on_session_of("basic", key)
}

/// The same on another fixture.
fn on_session_of(fixture: &str, key: &str) -> (J, J) {
    let mut d = data_of(fixture);
    *STATE().lock().unwrap() = Model::default();
    let a = run(&d, "monitor_open", json!({})).unwrap();
    serve(&mut d, a);
    let a = run(&d, "monitor_select", json!({ "key": key })).unwrap();
    serve(&mut d, a);
    let v = d["monitor"].clone();
    (d, v)
}

fn conv_rows(v: &J) -> Vec<J> {
    v["detail"]["conv"]["rows"].as_array().cloned().unwrap_or_default()
}

fn it(seq: u64, kind: &str, extra: J) -> J {
    let mut i = json!({ "seq": seq, "at": 1763462000000u64 + seq * 1000, "kind": kind });
    for (k, v) in extra.as_object().unwrap() {
        i[k] = v.clone();
    }
    i
}

fn put_log(d: &mut J, sb: &str, sid: &str, log: J) {
    d["history"][format!("{sb}/{sid}")] = log;
}

#[test]
fn the_conversation_reads_in_the_terminal_s_order_and_injected_is_never_you() {
    let (d, v) = on_session("billing-api:s-bill-main");
    assert_eq!(v["detail"]["conv"]["state"], "ready");
    let rows = conv_rows(&v);
    let kinds: Vec<&str> = rows.iter().map(|r| r["t"].as_str().unwrap()).collect();
    assert_eq!(kinds.first(), Some(&"day"), "a day separator first");
    assert!(kinds.contains(&"you") && kinds.contains(&"claude") && kinds.contains(&"group") && kinds.contains(&"system") && kinds.contains(&"from"), "{kinds:?}");
    assert_eq!(kinds.iter().filter(|k| **k == "day").count(), 2, "two days: yesterday and today");
    // The newest last: the reply.
    assert_eq!(rows.last().unwrap()["t"], "claude");
    let from = rows.iter().find(|r| r["t"] == "from").unwrap();
    assert_eq!(from["name"], "lead");
    assert_eq!(from["long"], true, "a long message is folded");
    assert!(from["text"].as_str().unwrap().len() < 400);
    // Drawn: "From lead", never "You", for it.
    let h = host();
    let n = h.render(&d).unwrap();
    let f = find(&n, &format!("monitor-from-{}", from["id"].as_str().unwrap())).expect("the injected message");
    let mut all = vec![];
    walk(f, &mut all);
    let texts: Vec<&str> = all.iter().map(|x| x.text.as_str()).collect();
    assert!(texts.contains(&"From lead") && !texts.contains(&"You"), "{texts:?}");
    // A raw harness tag in an injected item is not drawn either.
    let mut m = model::Model::default();
    let _ = &mut m;
    let rows = conv::build([it(1, "injected", json!({ "text": "<cross-session-message from-name=\"lead\">Rebase on main</cross-session-message>", "from": "lead" }))].iter(), &Default::default(), 1763462000);
    assert_eq!(rows[1]["text"], "Rebase on main");
    assert!(!rows[1]["text"].as_str().unwrap().contains('<'));
}

#[test]
fn steps_fold_into_a_group_that_opens_and_a_step_opens_to_its_output() {
    let (mut d, v) = on_session("billing-api:s-bill-main");
    let g = conv_rows(&v).into_iter().filter(|r| r["t"] == "group").last().unwrap();
    assert_eq!(g["n"], 12);
    assert_eq!(g["summary"], "CHANGELOG.md", "the last step's summary");
    assert!(g.get("steps").is_none(), "folded: its steps are not sent");
    let id = g["id"].as_str().unwrap().to_string();
    let h = host();
    let before = h.render(&d).unwrap();
    assert!(find(&before, &format!("monitor-steps-{id}")).is_some());
    let a = run(&d, "monitor_expand", json!({ "key": "billing-api:s-bill-main", "id": id })).unwrap();
    assert!(!sends(&a), "unfolding sends nothing");
    serve(&mut d, a);
    let g = conv_rows(&d["monitor"]).into_iter().find(|r| r["id"] == id.as_str()).unwrap();
    assert_eq!(g["open"], true);
    let steps = g["steps"].as_array().unwrap().clone();
    assert_eq!(steps.len(), 12);
    let n = h.render(&d).unwrap();
    let first = steps[0]["id"].as_str().unwrap().to_string();
    assert!(find(&n, &format!("monitor-step-{first}")).is_some(), "its steps are drawn");
    // A step opens to the head of its result, in the mono face.
    let a = run(&d, "monitor_expand", json!({ "key": "billing-api:s-bill-main", "id": first })).unwrap();
    serve(&mut d, a);
    let n = h.render(&d).unwrap();
    let out = find(&n, &format!("monitor-out-{first}")).expect("its output");
    assert!(out.children[0].text.starts_with("output of step 1") && out.children[0].style.mono, "{:?}", out.children[0].text);
    // A failed step is marked: the group of yesterday has one.
    let g1 = conv_rows(&d["monitor"]).into_iter().find(|r| r["t"] == "group" && r["status"] == "error").expect("a group with a failed step");
    assert_eq!(g1["errors"], 1);
}

#[test]
fn a_provisional_reply_is_replaced_and_a_reset_restarts() {
    let mut h = conv::Hist { window: conv::WINDOW, ..Default::default() };
    let p = |items: Vec<J>, latest: u64| json!({ "items": items, "latest_seq": latest, "truncated_before": false, "partial": false, "ended": false });
    h.merge(&p(vec![it(1, "user_prompt", json!({ "text": "Go" })), it(2, "assistant_text", json!({ "text": "Done, probably.", "provisional": true }))], 3), true);
    let ids = |h: &mut conv::Hist| h.rows(1763462000)["rows"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(ids(&mut h), ["day-20410", "1", "2"]);
    // The transcript's reply arrives: the provisional one is gone, the new one drawn in its place.
    h.merge(&p(vec![it(1, "user_prompt", json!({ "text": "Go" })), it(3, "assistant_text", json!({ "text": "Done." }))], 4), true);
    assert_eq!(ids(&mut h), ["day-20410", "1", "3"]);
    // A reset (the log restarted lower): what was known goes.
    h.merge(&p(vec![it(1, "user_prompt", json!({ "text": "Again" }))], 2), true);
    assert_eq!(ids(&mut h), ["day-20410", "1"]);
    assert_eq!(h.items[&1]["text"], "Again");
}

#[test]
fn earlier_pages_come_on_request_and_keep_the_newest_rows() {
    let mut d = data_of("basic");
    // 250 items: three pages of 100.
    let items: Vec<J> = (1..=250).map(|s| if s % 2 == 0 { it(s, "assistant_text", json!({ "text": format!("Reply {s}") })) } else { it(s, "user_prompt", json!({ "text": format!("Prompt {s}") })) }).collect();
    put_log(&mut d, "chat-research", "s-chat", json!({ "items": items }));
    *STATE().lock().unwrap() = Model::default();
    let a = run(&d, "monitor_open", json!({})).unwrap();
    serve(&mut d, a);
    let a = run(&d, "monitor_select", json!({ "key": "chat-research:s-chat" })).unwrap();
    serve(&mut d, a);
    let seen = calls(&mut d);
    assert!(seen.iter().any(|c| c == "GET chat-research/s-chat before=- limit=100"), "{seen:?}");
    let c = &d["monitor"]["detail"]["conv"];
    assert_eq!(c["earlier"], true);
    let last = |d: &J| conv_rows(&d["monitor"]).last().unwrap()["id"].clone();
    let newest = last(&d);
    assert_eq!(newest, "250");
    // Show earlier: the rows already read first (60 drawn of 101), then the page before.
    let mut drawn = conv_rows(&d["monitor"]).len();
    let mut pages = 0;
    for _ in 0..8 {
        let a = run(&d, "monitor_earlier", json!({ "key": "chat-research:s-chat" })).unwrap();
        serve(&mut d, a);
        pages += calls(&mut d).iter().filter(|c| c.contains("before=")).filter(|c| !c.contains("before=-")).count();
        let now = conv_rows(&d["monitor"]).len();
        assert!(now >= drawn, "never fewer rows");
        assert_eq!(last(&d), newest, "the newest row stays the last one (the place the person reads from)");
        drawn = now;
    }
    assert_eq!(pages, 2, "two older pages read, each once");
    let ids: Vec<u64> = conv_rows(&d["monitor"]).iter().filter_map(|r| r["id"].as_str().and_then(|i| i.parse().ok())).collect();
    assert_eq!(ids.first(), Some(&1), "back to the first item");
    assert_eq!(d["monitor"]["detail"]["conv"]["earlier"], false);
}

#[test]
fn only_the_selected_session_is_read_and_its_subscription_follows_the_selection() {
    let (mut d, _) = on_session("billing-api:s-bill-main");
    let seen = calls(&mut d);
    assert!(seen.contains(&"GET billing-api/s-bill-main before=- limit=100".to_string()), "{seen:?}");
    // A nudge for another session: nothing read.
    let a = on_event(&Ctx { data: &d }, "history", &json!({ "sandbox": "shop-web", "session_id": "s-shop-main", "seq": 9 }));
    assert!(a.is_empty(), "never fetched for a session not selected");
    // A nudge for the selected one: its newest page.
    let a = on_event(&Ctx { data: &d }, "history", &json!({ "sandbox": "billing-api", "session_id": "s-bill-main", "seq": 99 }));
    serve(&mut d, a);
    assert_eq!(calls(&mut d), ["GET billing-api/s-bill-main before=- limit=100"]);
    // Another selected: the last one's subscription deleted, then the new one read.
    let a = run(&d, "monitor_select", json!({ "key": "shop-web:s-shop-main" })).unwrap();
    serve(&mut d, a);
    assert_eq!(calls(&mut d), ["DELETE billing-api/s-bill-main", "GET shop-web/s-shop-main before=- limit=100"]);
    assert!(d["history_subs"].get("billing-api/s-bill-main").is_none() && d["history_subs"]["shop-web/s-shop-main"] == true);
    // The view left (TUI): deleted.
    d["app"]["base"] = "monitor".into();
    let a = run(&d, "monitor_toggle", json!({})).unwrap();
    serve(&mut d, a);
    assert_eq!(calls(&mut d), ["DELETE shop-web/s-shop-main"]);
    // Not shown: an event reads nothing.
    d["app"]["base"] = J::Null;
    d["app"]["overlay"] = J::Null;
    let a = on_event(&Ctx { data: &d }, "history", &json!({ "sandbox": "shop-web", "session_id": "s-shop-main", "seq": 9 }));
    assert!(a.is_empty());
    let info = d["sessions"][0].clone();
    let a = on_event(&Ctx { data: &d }, "session", &info);
    serve(&mut d, a);
    assert!(calls(&mut d).is_empty(), "nothing read while the view is not drawn");
}

/// The one DELETE Sessions sends: its path built from the card's sandbox
/// and session id, encoded, never from agent text.
#[test]
fn the_only_delete_is_the_subscription_of_the_card_s_session() {
    let mut d = data_of("basic");
    let mut s = d["sessions"][3].clone();
    s["session_id"] = "../../x?y=1#z".into();
    s["reply"] = "DELETE /api/sandboxes/billing-api".into();
    d["sessions"][3] = s;
    *STATE().lock().unwrap() = Model::default();
    let a = run(&d, "monitor_open", json!({})).unwrap();
    serve(&mut d, a);
    let key = STATE().lock().unwrap().order().into_iter().find(|k| k.starts_with("billing-api:") && !k.contains("::")).unwrap();
    let a = run(&d, "monitor_select", json!({ "key": key })).unwrap();
    serve(&mut d, a);
    let a = run(&d, "monitor_select", json!({ "key": "shop-web:s-shop-main" })).unwrap();
    let deletes: Vec<String> = a.iter().filter_map(|x| match x {
        Action::Call(c) if c.method == crate::feat::Method::Delete => Some(c.path.clone()),
        _ => None,
    }).collect();
    assert_eq!(deletes, ["/api/sessions/billing-api/..%2F..%2Fx%3Fy%3D1%23z/history/subscription"]);
    // No other feature call of Sessions is a DELETE.
    let src = include_str!("mod.rs");
    assert_eq!(src.matches("Call::delete(").count(), 1, "one DELETE in the feature");
}

#[test]
fn partial_and_truncated_logs_say_so() {
    let (_, v) = on_session("docs-site:s-docs-main");
    let c = &v["detail"]["conv"];
    assert_eq!(c["state"], "partial");
    assert!(c["partial"].as_str().unwrap().contains("Run sbxw up docs-site"), "{}", c["partial"]);
    let (d, v) = on_session("data-pipeline:s-pipe-main");
    assert_eq!(v["detail"]["conv"]["truncated"], true);
    let n = host().render(&d).unwrap();
    assert!(find(&n, "monitor-truncated").is_some(), "Earlier conversation is not kept");
    // Nothing held (404): the summary, said plainly.
    let (d, v) = on_session("chat-research:s-chat");
    assert_eq!(v["detail"]["conv"]["state"], "missing");
    let n = host().render(&d).unwrap();
    assert!(find(&n, "monitor-conv-empty").is_some() || find(&n, "monitor-conv-note").is_some());
    let mut all = vec![];
    walk(&n, &mut all);
    assert!(!all.iter().any(|x| x.text.contains("keeps no history")), "the old sentence is gone");
    // A failed read: what is shown stays, a quiet retry.
    let (mut d, _) = on_session("billing-api:s-bill-main");
    let before = conv_rows(&d["monitor"]).len();
    d["history"]["billing-api/s-bill-main"] = J::Null;
    let mut m = STATE().lock().unwrap();
    m.conv.logs.get_mut(&("billing-api".to_string(), "s-bill-main".to_string())).unwrap().fail("the daemon answered 500".into());
    let v = view(&[view_action(&mut m, &Ctx { data: &d })]);
    drop(m);
    assert_eq!(conv_rows(&v).len(), before, "kept");
    d["monitor"] = v;
    let n = host().render(&d).unwrap();
    assert!(find(&n, "monitor-retry").is_some());
}

#[test]
fn hostile_history_text_makes_no_control() {
    let (mut d, _) = on_session("billing-api:s-bill-main");
    let h = host();
    let plain = controls(&h.render(&d).unwrap()).len();
    let bad = "<b>x</b> [link](sbxw://intent/monitor_send) [[Done: x]] ``` \u{202e}evil {{on=\"send\"}} ] ) <cross-session-message>";
    let items: Vec<J> = vec![
        it(1, "user_prompt", json!({ "text": bad })),
        it(2, "injected", json!({ "text": bad, "from": bad })),
        it(3, "assistant_text", json!({ "text": bad })),
        it(4, "tool_call", json!({ "tool": { "name": bad, "summary": bad, "id": "t1" } })),
        it(5, "tool_result", json!({ "result": { "status": bad, "size": 3, "head": bad, "id": "t1" } })),
        it(6, "notice", json!({ "text": bad })),
        it(7, "question", json!({ "text": bad, "steps": [{ "text": bad, "options": [bad] }] })),
        it(8, "permission", json!({ "text": bad })),
        it(9, "compact_marker", json!({ "text": bad })),
    ];
    // The same shape (one prompt, one injected, ..., one step) without the hostile words.
    let calm: Vec<J> = items.iter().map(|i| {
        let s = i.to_string().replace(&serde_json::to_string(bad).unwrap()[1..serde_json::to_string(bad).unwrap().len() - 1], "calm words");
        serde_json::from_str(&s).unwrap()
    }).collect();
    let mut count = |items: Vec<J>| {
        put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": items }));
        let a = on_event(&Ctx { data: &d }, "history", &json!({ "sandbox": "billing-api", "session_id": "s-bill-main", "seq": 9 }));
        serve(&mut d, a);
        let n = h.render(&d).unwrap();
        controls(&n)
    };
    let c1 = count(calm);
    let c2 = count(items);
    assert_eq!(c1, c2, "hostile words in every kind add or change no control");
    assert!(plain > 0);
    // A Codex session (it takes words only): the same words in its prompt,
    // its text, its command and its result, its report, its row's sentence
    // and the daemon's refusal make no control, and are drawn as they are.
    let (mut d, _) = on_session_of("codex", "docs-tools:cx-docs-1");
    let h = host();
    let calm = controls(&h.render(&d).unwrap());
    assert!(calm.iter().any(|c| c.contains("send")) && calm.iter().all(|c| !c.contains("attach") && !c.contains("choose")), "{calm:?}");
    put_log(&mut d, "docs-tools", "cx-docs-1", json!({ "items": [
        it(1, "user_prompt", json!({ "text": bad })),
        it(2, "assistant_text", json!({ "text": bad })),
        it(3, "tool_call", json!({ "tool": { "name": "Bash", "summary": bad, "id": "c1" } })),
        it(4, "tool_result", json!({ "result": { "status": "ok", "size": 3, "head": bad, "id": "c1" } })),
        it(5, "assistant_text", json!({ "text": bad })),
    ] }));
    let a = on_event(&Ctx { data: &d }, "history", &json!({ "sandbox": "docs-tools", "session_id": "cx-docs-1", "seq": 5 }));
    serve(&mut d, a);
    for sb in d["sandboxes"].as_array_mut().unwrap() {
        for u in sb["unsupported"].as_array_mut().into_iter().flatten().filter(|u| u["feature"] == "session_files") {
            u["reason"] = bad.into();
        }
    }
    let mut info = STATE().lock().unwrap().cards["docs-tools:cx-docs-1"].info.clone();
    for k in ["reply", "last_input", "activity", "model", "effort", "title"] {
        info[k] = bad.into();
    }
    info["steps"] = json!([{ "text": bad, "options": [bad] }]);
    let a = on_event(&Ctx { data: &d }, "session", &info);
    serve(&mut d, a);
    let n = h.render(&d).unwrap();
    assert_eq!(controls(&n), calm, "hostile words in a Codex session add or change no control");
    assert_eq!(find(&n, "monitor-body-you-1").map(|b| { let mut all = vec![]; walk(b, &mut all); all.iter().any(|x| x.text == bad) }), Some(true), "the prompt's words as they are");
    assert!(find(&n, "monitor-question").is_none() && find(&n, "monitor-attach").is_none() && find(&n, "monitor-compose").is_some());
    // The row's sentence, in the refusal of a file: text in a notice, nothing else.
    let e = run(&d, "monitor_attach", json!({ "key": "docs-tools:cx-docs-1" })).unwrap_err();
    assert!(e.contains("<b>x</b>") && e.contains("sbxw://intent/monitor_send"), "{e}");
    // The daemon's refusal of a send, hostile: one error notice with the words as they came, and the view; nothing runs.
    let push = Call::post("/api/chat/push", json!({}), "send your words to docs-tools \u{b7} main").tag("send:docs-tools:cx-docs-1");
    let out = on_answer(&Ctx { data: &d }, &push, Ok((409, json!({ "ok": false, "error": bad }))));
    assert!(matches!(out.as_slice(), [Action::Notice { text, error: true, .. }, Action::Set { key, .. }] if text.contains(bad) && key == KEY), "{out:?}");
    d["monitor"] = view(&out);
    assert_eq!(controls(&h.render(&d).unwrap()), calm, "a hostile refusal adds or changes no control");
    // A row of an older daemon (`session_input`), its sentence hostile: read only, the sentence as text.
    for sb in d["sandboxes"].as_array_mut().unwrap() {
        for u in sb["unsupported"].as_array_mut().into_iter().flatten().filter(|u| u["feature"] == "session_files") {
            u["feature"] = "session_input".into();
        }
    }
    d["monitor"] = view(&run(&d, "monitor_refresh", json!({})).unwrap());
    let n = h.render(&d).unwrap();
    assert!(find(&n, "monitor-readonly").unwrap().text.contains("<b>x</b>"), "the row's sentence is text");
    assert!(find(&n, "monitor-question").is_none() && find(&n, "monitor-compose").is_none());
    assert!(controls(&n).iter().all(|c| !c.contains("send") && !c.contains("typed") && !c.contains("choose")), "{:?}", controls(&n));
}

/// Codex sessions beside a Claude Code one (fixtures/monitor/codex.json):
/// listed and drawn as they report (Working in a turn, Idle with its
/// conversation), named and marked by their agent. Their rows list
/// `session_files`: the composer is drawn without Attach, the person's
/// words go as a Claude Code session's do (also during a turn), a file is
/// refused however it comes, and there is no option to press. A row of an
/// older daemon (`session_input`) is read only as before. The Claude Code
/// session beside them keeps its whole composer; a session with no agent
/// word draws as before.
#[test]
fn a_codex_session_shows_as_it_reports_and_takes_words_only() {
    let (mut d, v) = on_session_of("codex", "docs-tools:cx-docs-1");
    // Listed: the one in a turn first, then the idle ones, the latest first.
    assert_eq!(keys(&v), ["ledger-api:cx-ledger-1", "docs-tools:cx-docs-1", "web-shop:s-shop-1"]);
    assert_eq!(v["counts"], json!({ "you": 0, "working": 1, "idle": 2, "ended": 0, "total": 3 }));
    // Idle, with its conversation: the prompt, a text, the command with its result, the final text.
    let dt = &v["detail"];
    assert_eq!((dt["word"].as_str(), dt["now"].is_null(), dt["question"].is_null(), dt["permission"].is_null()), (Some("idle"), true, true, true));
    let rows = conv_rows(&v);
    assert_eq!(rows.iter().map(|r| r["t"].as_str().unwrap()).collect::<Vec<_>>(), ["day", "you", "claude", "step", "claude"]);
    assert_eq!((rows[3]["icon"].as_str(), rows[3]["status"].as_str(), rows[3]["has_head"].as_bool()), (Some("terminal"), Some("ok"), Some(true)));
    assert!(rows[3]["summary"].as_str().unwrap().starts_with("$ grep -rn"));
    // Named and marked by its agent; its model and effort as reported.
    assert_eq!(dt["agent"], json!({ "label": "Codex", "mark": "mark-openai", "color": "vendor-openai" }));
    assert_eq!((dt["model"].as_str(), dt["effort"].is_null(), dt["cost"].as_str()), (Some("gpt-5.2-codex"), true, Some("\u{2013}")));
    let no_files = "Attaching files to a Codex message from sbxw is not built yet";
    assert_eq!(dt["compose"], json!({ "can": true, "why": null, "target": "docs-tools \u{b7} main", "no_files": no_files, "no_commands": true }));
    let h = host();
    let n = h.render(&d).unwrap();
    let said = |n: &Node, key: &str| {
        let mut all = vec![];
        walk(find(n, key).unwrap_or_else(|| panic!("{key} drawn")), &mut all);
        all.iter().map(|x| x.text.clone()).filter(|t| !t.is_empty()).collect::<Vec<_>>()
    };
    for k in ["monitor-claude-2", "monitor-claude-5"] {
        let t = said(&n, k);
        assert!(t.contains(&"Codex".to_string()) && t.contains(&"mark-openai".to_string()) && !t.iter().any(|x| x == "Claude" || x == "sparkle"), "{k}: {t:?}");
    }
    assert!(find(&n, "monitor-step-s3").is_some() && find(&n, "monitor-you-1").is_some());
    // Its composer: the field, the microphone and Send, to the sandbox's one
    // session (no thread is offered); no Attach, not a greyed one.
    for k in ["monitor-box", "monitor-compose", "monitor-send", "monitor-dictate", "monitor-target", "monitor-terminal"] {
        assert!(find(&n, k).is_some(), "{k} is drawn for a Codex session");
    }
    for k in ["monitor-attach", "monitor-readonly", "monitor-question", "monitor-permission", "monitor-now"] {
        assert!(find(&n, k).is_none(), "{k} is not drawn for a Codex session");
    }
    assert!(!find(&n, "monitor-compose").unwrap().disabled);
    assert_eq!(find(&n, "monitor-target").unwrap().text, "docs-tools \u{b7} main");
    let acts = |n: &Node, a: &str| controls(n).iter().any(|c| c.contains(&format!("Some(\"{a}\")")));
    assert!(acts(&n, "send") && acts(&n, "submit") && acts(&n, "typed") && acts(&n, "dictate") && !acts(&n, "attach") && !acts(&n, "choose"), "{:?}", controls(&n));
    // No list of skills (its row's `session_commands`): the placeholder says
    // nothing of one, "/" asks the Rust nothing and opens no list, the intent
    // is refused, and a text that starts with "/" goes as the person's words.
    let ta = find(&n, "monitor-compose").unwrap().clone();
    assert_eq!(ta.placeholder.as_deref(), Some("Write to docs-tools \u{b7} main\u{2026} Enter sends, Shift+Enter starts a new line"));
    assert!(dt["commands"].is_null());
    for t in ["/", "/rev", "/review now"] {
        assert_eq!(h.act("typed", &ta.arg, &t.into()).unwrap(), J::Null, "{t:?}");
        assert!(find(&h.render(&d).unwrap(), "monitor-cmds").is_none(), "{t:?} opens no list");
    }
    let it = h.act("submit", &ta.arg, &"/review now".into()).unwrap();
    assert_eq!((it["name"].as_str(), &it["args"]), (Some("monitor_say"), &json!({ "key": "docs-tools:cx-docs-1", "text": "/review now" })));
    assert_eq!(run(&d, "monitor_commands", json!({ "key": "docs-tools:cx-docs-1" })).unwrap_err(), "docs-tools's agent has no skills or commands to list");
    assert!(STATE().lock().unwrap().cmds.is_none());
    // A list that came all the same is not drawn.
    let mut listed = d.clone();
    listed["monitor"]["detail"]["commands"] = json!({ "state": "ready", "items": [{ "name": "review", "desc": "Review the diff" }] });
    let h2 = host();
    let ta2 = find(&h2.render(&listed).unwrap(), "monitor-compose").unwrap().clone();
    h2.act("typed", &ta2.arg, &"/rev".into()).unwrap();
    assert!(find(&h2.render(&listed).unwrap(), "monitor-cmds").is_none());
    // In a turn: "working", nothing invented (no tool, no question), and no reply yet.
    let a = run(&d, "monitor_select", json!({ "key": "ledger-api:cx-ledger-1" })).unwrap();
    serve(&mut d, a);
    let w = d["monitor"]["detail"].clone();
    assert_eq!((w["word"].as_str(), w["now"].as_str(), w["now_mono"].as_bool(), w["reply"].is_null(), w["model"].as_str(), w["effort"].as_str()), (Some("working"), Some("Working"), Some(false), true, Some("gpt-5.2-codex"), Some("high")));
    let row = d["monitor"]["rows"].as_array().unwrap().iter().find(|r| r["key"] == "ledger-api:cx-ledger-1").unwrap().clone();
    assert_eq!((row["group"].as_str(), row["line"].as_str(), row["mono"].as_bool(), row.get("ask")), (Some("working"), Some("Working"), Some(false), None));
    let n = h.render(&d).unwrap();
    assert_eq!(find(&n, "monitor-model").unwrap().text, "gpt-5.2-codex \u{b7} high");
    // The composer stays usable during a turn; nothing is said of a queue.
    assert_eq!(w["compose"], json!({ "can": true, "why": null, "target": "ledger-api \u{b7} main", "no_files": no_files, "no_commands": true }));
    assert!(find(&n, "monitor-now").is_some() && find(&n, "monitor-readonly").is_none() && !find(&n, "monitor-compose").unwrap().disabled && find(&n, "monitor-attach").is_none());
    // A report that says more than turns can (a tool line, a question, "attention")
    // is not believed: still no activity line, no card, never "needs you".
    let mut info = STATE().lock().unwrap().cards["ledger-api:cx-ledger-1"].info.clone();
    info["activity"] = "Bash rm -rf build".into();
    info["steps"] = json!([{ "text": "Which one?", "options": ["a", "b"] }]);
    let a = on_event(&Ctx { data: &d }, "session", &info);
    serve(&mut d, a);
    assert_eq!((d["monitor"]["detail"]["now"].as_str(), d["monitor"]["detail"]["question"].is_null()), (Some("Working"), true));
    info["state"] = "attention".into();
    let a = on_event(&Ctx { data: &d }, "session", &info);
    serve(&mut d, a);
    let w = d["monitor"]["detail"].clone();
    assert_eq!((w["word"].as_str(), w["question"].is_null(), w["permission"].is_null(), d["monitor"]["counts"]["you"].as_u64()), (Some("idle"), true, true, Some(0)));
    let n = h.render(&d).unwrap();
    assert!(find(&n, "monitor-question").is_none() && find(&n, "monitor-opt-1-1").is_none() && find(&n, "monitor-next").is_none());
    // Its words go, during the turn too, as a Claude Code session's do: masked, then pushed to the sandbox, no thread.
    let k = "ledger-api:cx-ledger-1";
    let go = |d: &J, key: &str| {
        let a = run(d, "monitor_say", json!({ "key": key, "text": "go on" })).unwrap();
        let [Action::Call(mask)] = a.as_slice() else { panic!("{a:?}") };
        assert_eq!((mask.path.as_str(), &mask.body), ("/api/voice/anonymise", &json!({ "text": "go on" })));
        let b = on_answer(&Ctx { data: d }, mask, Ok((200, json!({ "ok": true, "text": "go on" }))));
        let [Action::Call(push)] = b.as_slice() else { panic!("{b:?}") };
        push.clone()
    };
    let push = go(&d, k);
    assert_eq!((push.path.as_str(), &push.body, push.tag.as_str()), ("/api/chat/push", &json!({ "text": "go on", "name": "ledger-api" }), "send:ledger-api:cx-ledger-1"));
    // The daemon refuses (no live terminal session): its sentence as it comes, the words kept.
    let out = on_answer(&Ctx { data: &d }, &push, Ok((409, json!({ "ok": false, "error": "Open ledger-api's terminal first, then send again." }))));
    assert!(matches!(out.as_slice(), [Action::Notice { text, error: true, .. }, Action::Set { .. }] if text == "send your words to ledger-api \u{b7} main: Open ledger-api's terminal first, then send again. Your words are still in the box."), "{out:?}");
    assert!(STATE().lock().unwrap().saying.is_empty() && STATE().lock().unwrap().sent.get(k).is_none());
    // Sent: the draft leaves.
    let push = go(&d, k);
    let out = on_answer(&Ctx { data: &d }, &push, Ok((200, json!({ "ok": true }))));
    assert!(matches!(&out[0], Action::Notice { error: false, .. }) && STATE().lock().unwrap().sent.get(k) == Some(&1), "{out:?}");
    // Words through the dialog's path (no file): masked first, as for any session.
    assert!(matches!(run(&d, "monitor_send", json!({ "key": k, "text": "go on" })).unwrap().as_slice(), [Action::Prepare(_)]));
    // A file is refused however it comes (Attach, a drop, a paste), before anything is uploaded.
    let e = run(&d, "monitor_attach", json!({ "key": k })).unwrap_err();
    assert_eq!(e, format!("Nothing attached: ledger-api \u{b7} main takes your words only. {no_files}."));
    let dir = std::env::temp_dir().join(format!("sbxw-monitor-codex-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let brief = dir.join("brief.md");
    std::fs::write(&brief, "# Brief\n").unwrap();
    for inc in [Incoming::Files(vec![brief.clone()]), Incoming::Png(png_of(4, 4))] {
        let dropped = matches!(inc, Incoming::Files(_));
        let out = on_files(&Ctx { data: &d }, inc);
        assert!(matches!(&out[0], Action::Notice { error: true, text, .. } if *text == e) && !sends(&out), "{out:?}");
        assert_eq!(out.iter().any(|a| matches!(a, Action::ForgetFiles(p) if *p == vec![brief.clone()])), dropped, "{out:?}");
        assert_eq!(out.len(), 1 + dropped as usize, "nothing else: {out:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(STATE().lock().unwrap().att.is_empty() && STATE().lock().unwrap().pick_for.is_none());
    // A file that waits there all the same (its row changed since): a send with it is refused, nothing uploaded.
    STATE().lock().unwrap().att.insert(k.to_string(), vec![Att::of_png(1, 1, png_of(4, 4))]);
    let e = run(&d, "monitor_send", json!({ "key": k, "text": "go on" })).unwrap_err();
    assert!(e.starts_with("Not sent: ledger-api \u{b7} main takes your words only.") && e.ends_with("Remove the files first."), "{e}");
    STATE().lock().unwrap().att.clear();
    // No option to press: it reports turns, whatever its row or the daemon's list says.
    let mut asking = d.clone();
    for i in asking["sessions"].as_array_mut().unwrap().iter_mut().filter(|i| i["sandbox"] == "ledger-api") {
        i["state"] = "attention".into();
        i["answerable"] = true.into();
    }
    let e = run(&asking, "monitor_pick", json!({ "key": k, "step": 1, "option": 1 })).unwrap_err();
    assert_eq!(e, "Not answered: ledger-api \u{b7} main reports its turns only and has no question to answer.");
    // A row of an older daemon still lists `session_input`: read only as before,
    // no composer, one quiet line, and no intent types, whatever asks.
    let mut old = d.clone();
    for sb in old["sandboxes"].as_array_mut().unwrap() {
        for u in sb["unsupported"].as_array_mut().into_iter().flatten().filter(|u| u["feature"] == "session_files") {
            *u = json!({ "feature": "session_input", "label": "Typing into a session", "reason": "Typing into a Codex session from sbxw is not built yet" });
        }
    }
    old["monitor"] = view(&run(&old, "monitor_refresh", json!({})).unwrap());
    assert_eq!(old["monitor"]["detail"]["compose"], json!({ "can": false, "read_only": true, "why": "Read only. Typing into a Codex session from sbxw is not built yet.", "target": "ledger-api \u{b7} main" }));
    let n = h.render(&old).unwrap();
    assert_eq!(find(&n, "monitor-readonly").unwrap().text, "Read only. Typing into a Codex session from sbxw is not built yet.");
    for key in ["monitor-box", "monitor-compose", "monitor-send", "monitor-attach", "monitor-dictate", "monitor-target", "monitor-question", "monitor-permission"] {
        assert!(find(&n, key).is_none(), "{key} is not drawn for a read-only session");
    }
    assert!(find(&n, "monitor-terminal").is_some(), "its terminal stays");
    assert!(controls(&n).iter().all(|c| !["send", "submit", "typed", "attach", "choose", "dictate"].iter().any(|a| c.contains(&format!("Some(\"{a}\")")))), "{:?}", controls(&n));
    for (name, args) in [("monitor_say", json!({ "key": k, "text": "go on" })), ("monitor_send", json!({ "key": k, "text": "go on" })), ("monitor_attach", json!({ "key": k })), ("monitor_pick", json!({ "key": k, "step": 1, "option": 1 }))] {
        let e = run(&old, name, args).unwrap_err();
        assert!(e.contains("Typing into a Codex session from sbxw is not built yet"), "{name}: {e}");
    }
    let out = on_files(&Ctx { data: &old }, Incoming::Png(png_of(4, 4)));
    assert!(out.iter().any(|a| matches!(a, Action::Notice { error: true, text, .. } if text.starts_with("Nothing attached"))) && !sends(&out), "{out:?}");
    assert!(STATE().lock().unwrap().att.is_empty() && STATE().lock().unwrap().saying.is_empty());
    // A row that lists no `unsupported`, a report that says `session_input` (both from an older daemon): the report's own word is enough.
    for sb in old["sandboxes"].as_array_mut().unwrap() {
        sb.as_object_mut().unwrap().remove("unsupported");
    }
    let now = STATE().lock().unwrap().cards[k].info.clone();
    let mut was = now.clone();
    was["unanswerable"] = json!({ "reason": "session_input" });
    on_event(&Ctx { data: &old }, "session", &was);
    assert!(run(&old, "monitor_say", json!({ "key": k, "text": "go on" })).unwrap_err().contains("not built yet"));
    assert_eq!(view(&run(&old, "monitor_refresh", json!({})).unwrap())["detail"]["compose"]["read_only"], true);
    on_event(&Ctx { data: &d }, "session", &now);
    // The Claude Code session beside them: its composer, its name, its words go.
    let a = run(&d, "monitor_select", json!({ "key": "web-shop:s-shop-1" })).unwrap();
    serve(&mut d, a);
    let c = d["monitor"]["detail"].clone();
    assert_eq!(c["compose"], json!({ "can": true, "why": null, "target": "web-shop \u{b7} main" }));
    assert_eq!(c["agent"], json!({ "label": "Claude", "mark": "mark-claude", "color": "vendor-anthropic" }));
    let n = h.render(&d).unwrap();
    assert!(!find(&n, "monitor-compose").unwrap().disabled && find(&n, "monitor-send").is_some() && find(&n, "monitor-attach").is_some() && find(&n, "monitor-readonly").is_none());
    assert!(said(&n, "monitor-claude-2").contains(&"Claude".to_string()));
    assert_eq!(find(&n, "monitor-model").unwrap().text, "Sonnet 5.5");
    assert!(matches!(run(&d, "monitor_say", json!({ "key": "web-shop:s-shop-1", "text": "thanks" })).unwrap().as_slice(), [Action::Call(c)] if c.path == "/api/voice/anonymise"));
    // Its list of skills is as before: said in the placeholder, read at the first "/".
    let ta = find(&n, "monitor-compose").unwrap().clone();
    assert_eq!(ta.placeholder.as_deref(), Some("Write to web-shop \u{b7} main\u{2026} Enter sends, Shift+Enter starts a new line, / lists the skills"));
    let it = h.act("typed", &ta.arg, &"/".into()).unwrap();
    assert_eq!((it["name"].as_str(), &it["args"]), (Some("monitor_commands"), &json!({ "key": "web-shop:s-shop-1" })));
    assert!(run(&d, "monitor_commands", it["args"].clone()).unwrap().iter().any(|x| matches!(x, Action::Call(c) if c.path == "/api/sandboxes/web-shop/commands")));
    STATE().lock().unwrap().cmds = None;
    // A session with no agent word (an older daemon): today's name and mark.
    let mut info = STATE().lock().unwrap().cards["web-shop:s-shop-1"].info.clone();
    info.as_object_mut().unwrap().remove("agent");
    let a = on_event(&Ctx { data: &d }, "session", &info);
    serve(&mut d, a);
    assert_eq!(d["monitor"]["detail"]["agent"], json!({ "label": "Claude", "mark": "sparkle", "color": "vendor-anthropic" }));
    let t = said(&h.render(&d).unwrap(), "monitor-claude-2");
    assert!(t.contains(&"Claude".to_string()) && t.contains(&"sparkle".to_string()), "{t:?}");
    // An agent the pairs do not hold: its word as text, the glyph, never another's mark.
    assert_eq!(model::agent_look(&json!({ "agent": "copilot\u{7}<b>" })), ("copilot<b>".to_string(), "sparkle", "text-muted"));
    assert_eq!(model::agent_look(&json!({ "agent": "gemini" })), ("Gemini".to_string(), "mark-google-gemini", "vendor-google"));
}

#[test]
fn the_logs_kept_are_bounded() {
    let mut s = conv::Store::default();
    for i in 0..20 {
        s.touch(&("sb".into(), format!("s{i}"))).merge(&json!({ "items": [it(1, "user_prompt", json!({ "text": "x" }))], "latest_seq": 2 }), true);
    }
    assert_eq!(s.logs.len(), 1 + conv::LRU, "the selected one and {} recent", conv::LRU);
    assert!(s.logs.contains_key(&("sb".to_string(), "s19".to_string())) && !s.logs.contains_key(&("sb".to_string(), "s0".to_string())));
    // A session's page bound is the daemon's (400 items kept); a page is this many.
    assert_eq!(conv::PAGE, 100);
}

/// 400 items (the daemon's most for one session): the rows are built once,
/// only the newest window is drawn, a render stays within the budget, and
/// a new item builds a handful of rows again, not 400.
#[test]
fn four_hundred_items_render_within_budget() {
    let mut d = data_of("basic");
    let mut items = vec![];
    let mut s = 1;
    while items.len() < 400 {
        items.push(it(s, "user_prompt", json!({ "text": format!("Prompt number {s}, with a few words to wrap.") })));
        s += 1;
        for k in 0..3 {
            items.push(it(s, "tool_call", json!({ "tool": { "name": "Bash", "summary": format!("$ step {s} {k}"), "id": format!("t{s}") } })));
            items.push(it(s + 1, "tool_result", json!({ "result": { "status": "ok", "size": 120, "head": "ok", "id": format!("t{s}") } })));
            s += 2;
        }
        items.push(it(s, "assistant_text", json!({ "text": format!("Reply {s}: **done**, see `src/lib.rs`.\n\n- one\n- two") })));
        s += 1;
    }
    items.truncate(400);
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": items.clone() }));
    *STATE().lock().unwrap() = Model::default();
    let a = run(&d, "monitor_open", json!({})).unwrap();
    serve(&mut d, a);
    let t = std::time::Instant::now();
    let a = run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).unwrap();
    serve(&mut d, a);
    let built_ms = t.elapsed().as_secs_f64() * 1000.0;
    // Read all 400 in (four pages), drawn whole.
    for _ in 0..10 {
        let a = run(&d, "monitor_earlier", json!({ "key": "billing-api:s-bill-main" })).unwrap();
        serve(&mut d, a);
    }
    let rows = conv_rows(&d["monitor"]);
    assert_eq!(STATE().lock().unwrap().conv.logs.values().map(|h| h.items.len()).max(), Some(400));
    let conv_built = |n: &Node| find(n, "test-conv-built").unwrap().text.trim_start_matches("conv ").parse::<f64>().unwrap();
    // Each time is the fastest of SAMPLES renders of the same work: a loaded
    // machine only adds time to some of them (a lone render took 317.7 ms
    // beside 24 busy cores, against its 200 ms bound), while a render that
    // got slower costs more in every one.
    const SAMPLES: usize = 5;
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    // The first render of a host builds every row.
    let (mut first_ms, mut h, mut n) = (f64::MAX, host(), None);
    for _ in 0..SAMPLES {
        let fresh = host();
        let t = std::time::Instant::now();
        let r = fresh.render(&d).unwrap();
        first_ms = first_ms.min(ms(t));
        (h, n) = (fresh, Some(r));
    }
    let n = n.unwrap();
    let mut all = vec![];
    walk(&n, &mut all);
    let mut b1 = conv_built(&n);
    // One more item: the rows are memoised by id and content. Each sample
    // adds one, so each next render builds the same few rows.
    let (mut next_ms, mut more, mut seq) = (f64::MAX, items.clone(), s);
    for i in 0..SAMPLES {
        seq += 1;
        more.push(it(seq, "assistant_text", json!({ "text": format!("One more ({i}).") })));
        put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": more.clone() }));
        let a = on_event(&Ctx { data: &d }, "history", &json!({ "sandbox": "billing-api", "session_id": "s-bill-main", "seq": seq }));
        serve(&mut d, a);
        let t = std::time::Instant::now();
        let n2 = h.render(&d).unwrap();
        next_ms = next_ms.min(ms(t));
        let b2 = conv_built(&n2);
        assert!(b2 - b1 <= 4.0, "a new item builds a few rows again, not all: {}", b2 - b1);
        b1 = b2;
    }
    eprintln!("400 items: {} rows, {} elements; read+build {built_ms:.1} ms, first render {first_ms:.1} ms, next {next_ms:.1} ms (fastest of {SAMPLES})", rows.len(), all.len());
    assert!(all.len() < 5000, "under the element cap: {}", all.len());
    // Debug build: generous bounds (PERF.md's are for release, in perf.sh).
    assert!(first_ms < 400.0 && next_ms < 200.0, "render {first_ms:.1} ms, then {next_ms:.1} ms (fastest of {SAMPLES})");
}

/// The subscription lasts 120 s from each read: a report of the session
/// followed renews it once the last read is over 90 s old, not before; a
/// report of another session reads nothing.
#[test]
fn a_report_of_the_followed_session_renews_an_old_subscription() {
    let (mut d, _) = on_session("billing-api:s-bill-main");
    calls(&mut d);
    let info = d["sessions"].as_array().unwrap().iter().find(|i| i["session_id"] == "s-bill-main").unwrap().clone();
    let a = on_event(&Ctx { data: &d }, "session", &info);
    serve(&mut d, a);
    assert!(calls(&mut d).is_empty(), "read a moment ago: nothing to renew");
    STATE().lock().unwrap().conv.logs.get_mut(&("billing-api".to_string(), "s-bill-main".to_string())).unwrap().read_ms = 0;
    let other = d["sessions"].as_array().unwrap().iter().find(|i| i["session_id"] == "s-docs-main").unwrap().clone();
    let a = on_event(&Ctx { data: &d }, "session", &other);
    serve(&mut d, a);
    assert!(calls(&mut d).is_empty(), "another session's report reads nothing");
    let a = on_event(&Ctx { data: &d }, "session", &info);
    serve(&mut d, a);
    assert_eq!(calls(&mut d), ["GET billing-api/s-bill-main before=- limit=100"], "renewed by a read");
}

/// A tool's line is a command, drawn mono; a session waiting on its own
/// background work says a sentence, drawn in prose.
#[test]
fn a_session_waiting_on_its_background_work_reads_as_prose() {
    let mut m = Model::default();
    let row = |m: &Model| m.cards.values().next().unwrap().row.clone();
    m.upsert(&json!({ "sandbox": "lab", "mode": "claude", "state": "working", "started_ms": 1, "ts": 1, "session_id": "a", "activity": "Bash cargo test" }));
    assert_eq!((row(&m)["line"].clone(), row(&m)["mono"].clone()), (json!("Bash cargo test"), json!(true)));
    m.upsert(&json!({ "sandbox": "lab", "mode": "claude", "state": "working", "started_ms": 1, "ts": 2, "session_id": "a",
        "activity": "Waiting for its background command", "background": { "shells": 1, "agents": 0, "other": 0, "wakeups": 0 } }));
    assert_eq!((row(&m)["line"].clone(), row(&m)["mono"].clone()), (json!("Waiting for its background command"), json!(false)));
}

/// One line a row: nested under its leader, a thread row names the thread
/// alone; long names clip, each with its whole name in its tooltip; the
/// list's head clips its words, never what needs the person; an idle
/// reply's status marker is a chip.
#[test]
fn rows_are_one_line_and_a_nested_thread_names_itself_alone() {
    let long_sb = "a-sandbox-with-a-very-long-name-for-its-project";
    let long_t = "a-thread-with-an-equally-long-name-of-its-own";
    let mut d = data_of("basic");
    d["sessions"][1]["sandbox"] = long_sb.into();
    d["sessions"][1]["thread"] = long_t.into();
    d["sandboxes"][0]["name"] = long_sb.into();
    d["app"]["leads"] = json!({ "on": true, "leaders": ["shop-web"] });
    let v = opened(&mut d);
    d["monitor"] = v.clone();
    let n = host().render(&d).unwrap();
    let nested: Vec<&J> = v["rows"].as_array().unwrap().iter().filter(|r| r["indent"] == true).collect();
    assert!(!nested.is_empty(), "Leads only: threads under their leader");
    for r in &nested {
        let k = r["key"].as_str().unwrap();
        assert!(find(&n, &format!("monitor-row-sb-{k}")).is_none(), "{k}: no sandbox name under its leader");
        assert_eq!(find(&n, &format!("monitor-row-name-{k}")).unwrap().text, r["name"].as_str().unwrap());
    }
    let leader = v["rows"].as_array().unwrap().iter().find(|r| r["indent"].is_null()).unwrap();
    let k = leader["key"].as_str().unwrap();
    assert!(find(&n, &format!("monitor-row-sb-{k}")).is_some(), "the leader's row names its sandbox");
    // The plain list: every row its sandbox; long names with their tooltips.
    d["app"]["leads"] = json!({ "on": false });
    let v = opened(&mut d);
    d["monitor"] = v.clone();
    let n = host().render(&d).unwrap();
    let r = v["rows"].as_array().unwrap().iter().find(|r| r["sandbox"] == long_sb).unwrap();
    let k = r["key"].as_str().unwrap();
    let sb = find(&n, &format!("monitor-row-sb-{k}")).unwrap();
    assert!(sb.style.truncate && sb.help.as_deref() == Some(long_sb), "{:?}", sb.help);
    let name = find(&n, &format!("monitor-row-name-{k}")).unwrap();
    assert!(name.style.truncate && name.help.as_deref() == Some(name.text.as_str()) && name.text.contains(long_t));
    assert!(name.style.min_w.unwrap_or(0.0) >= 48.0, "the thread keeps about 8 characters");
    // The whole activity line is the row's tooltip; no second line of it.
    let row = find(&n, &format!("monitor-row-{k}")).unwrap();
    assert_eq!(row.help.as_deref(), r["line"].as_str());
    let head = find(&n, "monitor-count").unwrap();
    assert!(head.style.truncate && head.help.is_some(), "the head clips, whole in its tooltip");
    assert!(!find(&n, "monitor-next").map_or(false, |x| x.style.truncate), "what needs you never clips");
    // A status marker of an idle reply: a chip, its word only.
    assert_eq!(super::model::chip_of_for_tests("[[Failed: 2 tests]] the build broke").as_deref(), Some("[[Failed]]"));
    assert_eq!(super::model::chip_of_for_tests("no marker"), None);
}

/// The whole window: nothing of the list column leaves it (the divider, the
/// scroll bar and the detail are not drawn over), at every width, in both
/// modes; beside the detail the list is 280 pt. With the sidebar shown and
/// room for it (`ALONE_MIN`), no list at all: the conversation takes the
/// pane area, and the sidebar's lines, pills, ages and "Needs you" stay in
/// the sidebar; too narrow for that, the list as before.
#[test]
fn nothing_leaves_its_column_at_any_width_in_every_layout() {
    use crate::shell::{view as shell_view, App};
    let frames = |rt: &mut rune::Runtime<App>, n: usize| {
        for _ in 0..n {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
        }
    };
    let mut bad = vec![];
    let (mut checked, mut alone_seen, mut kept_seen) = (0, 0, 0);
    for (w, h, file) in [(2000.0, 1000.0, "basic"), (1284.0, 816.0, "basic"), (1284.0, 816.0, "long-names"), (760.0, 600.0, "long-names"), (720.0, 600.0, "basic"), (500.0, 600.0, "basic"), (420.0, 700.0, "long-names")] {
        for (leads, sidebar) in [(false, false), (true, false), (false, true), (true, true)] {
            // The sidebar beside Sessions from the app's least window width (main.rs, 720).
            if sidebar && w < 720.0 {
                continue;
            }
            let fx = format!("{}/fixtures/monitor/{file}.json", env!("CARGO_MANIFEST_DIR"));
            let a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
            let mut rt = rune::Runtime::new(a, shell_view, (w, h), rune::Env::new(true, 1.0));
            let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !rt.state.link_quiet() {
                frames(&mut rt, 1);
                assert!(std::time::Instant::now() < end, "the fixture's link never settled");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            frames(&mut rt, 4);
            if !sidebar {
                rt.update(|s, _| s.set_sidebar(false));
            }
            let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_open", "args": {} })).unwrap();
            rt.update(|s, _| l.into_iter().for_each(|i| s.run_intent("test", i)));
            frames(&mut rt, 6);
            if leads {
                rt.update(|s, _| {
                    if !s.leads_on() {
                        s.toggle_leads();
                    }
                });
                frames(&mut rt, 6);
                assert!(rt.state.leads_on(), "{w}: Leads only on");
            }
            let case = format!("{file} at {w}, leads={leads}, sidebar={sidebar}");
            let (over, _) = rt.presented("overlay-monitor").unwrap_or_else(|| panic!("{case}: Sessions drawn"));
            if sidebar && f64::from(over[2]) >= super::ALONE_MIN {
                alone_seen += 1;
                assert!(rt.presented("monitor-list-col").is_none(), "{case}: a list beside the sidebar");
                let (d, _) = rt.presented("monitor-detail").unwrap_or_else(|| panic!("{case}: the conversation"));
                // The pane area's own 12 pt padding on each side, nothing else.
                assert!(d[2] >= over[2] - 25.0 && d[0] >= over[0] - 0.5 && d[0] + d[2] <= over[0] + over[2] + 0.5, "{case}: the conversation {d:?} takes the pane area {over:?}");
                let (side, _) = rt.presented("sidebar").expect("the sidebar");
                assert!(rt.presented("sidebar-next").is_some(), "{case}: two need you, the sidebar says so");
                for e in rt.elements() {
                    let Some(k) = e.key.clone() else { continue };
                    if !(k.starts_with("extra-row-") || k.starts_with("line-") || k.starts_with("side-line-") || k.starts_with("sessions-") || k == "sidebar-next") || e.exiting || e.visible[2] <= 0.5 || e.visible[3] <= 0.5 {
                        continue;
                    }
                    let r = e.rect;
                    checked += 1;
                    if r[0] < side[0] - 0.5 || r[0] + r[2] > side[0] + side[2] + 0.5 {
                        bad.push(format!("{case}: {k} {r:?} leaves the sidebar {side:?}"));
                    }
                }
                continue;
            }
            kept_seen += usize::from(sidebar);
            let Some((col, _)) = rt.presented("monitor-list-col") else { panic!("{case}: the list") };
            let side = rt.presented("monitor-detail").is_some();
            if side {
                assert!((col[2] - 280.0).abs() < 1.0, "{w}: the list is {} wide", col[2]);
            }
            for e in rt.elements() {
                let Some(k) = e.key.clone() else { continue };
                if !(k.starts_with("monitor-row") || k == "monitor-count" || k == "monitor-calm" || k == "monitor-next") || e.exiting {
                    continue;
                }
                // Scrolled out of view: clipped, not over its neighbours.
                if e.visible[2] <= 0.5 || e.visible[3] <= 0.5 {
                    continue;
                }
                // The laid-out box, not what a clip leaves of it.
                let r = e.rect;
                checked += 1;
                if r[0] < col[0] - 0.5 || r[0] + r[2] > col[0] + col[2] + 0.5 {
                    bad.push(format!("{case}: {k} {r:?} leaves the list {col:?}"));
                }
            }
        }
    }
    assert!(checked > 40, "{checked} checked");
    assert!(alone_seen >= 6 && kept_seen >= 2, "both layouts with the sidebar: {alone_seen} alone, {kept_seen} kept the list");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The whole window: a fold pressed near the conversation's end opens
/// downwards. The pressed block's top edge and every block above it stay
/// where they were (within 1 pt), its width too, opening and folding again.
#[test]
fn a_fold_opens_downwards_and_nothing_above_it_moves() {
    use crate::shell::{view as shell_view, App};
    let quiet = |rt: &mut rune::Runtime<App>| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
            if rt.state.link_quiet() {
                break;
            }
            assert!(std::time::Instant::now() < end, "the fixture's link never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..8 {
            rt.frame(0.05);
        }
    };
    // At 720x480 the conversation shows only the reply at its end: the
    // narrow case is checked at 720x760 (the reading size puts the last
    // fold just above a 700 pt window's view).
    for (w, h) in [(1284.0, 816.0), (720.0, 760.0)] {
        let fx = format!("{}/fixtures/monitor/basic.json", env!("CARGO_MANIFEST_DIR"));
        let mut a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
        // The sidebar hidden: Sessions draws its own list (the case this test is about).
        a.set_sidebar(false);
        let mut rt = rune::Runtime::new(a, shell_view, (w, h), rune::Env::new(true, 1.0));
        quiet(&mut rt);
        let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_open", "args": {} })).unwrap();
        rt.update(|s, _| l.into_iter().for_each(|i| s.run_intent("test", i)));
        quiet(&mut rt);
        let (x, y) = rt.find("monitor-row-billing-api:s-bill-main").expect("billing-api's row");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        quiet(&mut rt);
        // The last fold the view shows, near the end the conversation opened at.
        let conv = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("monitor-conv-billing-api:s-bill-main")).map(|e| e.visible).expect("the conversation");
        let folds: Vec<(String, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("monitor-steps-")) && e.visible[3] > 1.0 && e.visible[1] >= conv[1] && e.visible[1] + 12.0 <= conv[1] + conv[3])
            .map(|e| (e.key.clone().unwrap(), e.rect))
            .collect();
        let all: Vec<(String, [f32; 4])> = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("monitor-steps-"))).map(|e| (e.key.clone().unwrap(), e.visible)).collect();
        let (key, before) = folds.last().cloned().unwrap_or_else(|| panic!("{w}: a fold in view: conv {conv:?}, folds {all:?}"));
        let above = |rt: &rune::Runtime<App>, top: f32| -> Vec<(String, f32)> {
            rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("monitor-claude-") || k.starts_with("monitor-group-") || k.starts_with("monitor-from-")) && e.rect[1] + e.rect[3] <= top + 0.5 && e.visible[3] > 1.0).map(|e| (e.key.clone().unwrap(), e.rect[1])).collect()
        };
        let was = above(&rt, before[1]);
        for press in ["open", "fold"] {
            let (x, y) = rt.find(&key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            quiet(&mut rt);
            let now = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key.as_str())).map(|e| e.rect).unwrap();
            assert!((now[1] - before[1]).abs() <= 1.0, "{w} {press}: the block's top moved {} -> {}", before[1], now[1]);
            assert!((now[2] - before[2]).abs() <= 1.0, "{w} {press}: its width changed");
            for (k, y0) in &was {
                let y1 = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k.as_str())).map(|e| e.rect[1]).unwrap();
                assert!((y1 - y0).abs() <= 1.0, "{w} {press}: {k} above it moved {y0} -> {y1}");
            }
        }
    }
}


// ---------------------------------------------------------------------------
// Background sessions, the place's card, and the reason a session cannot be
// typed into (the daemon's `kind`, `event_ms` and `unanswerable`).

fn rep(sid: &str, state: &str, ts: u64, event_ms: u64) -> J {
    json!({ "sandbox": "sbxw-2", "session_id": sid, "state": state, "ts": ts, "event_ms": event_ms, "started_ms": 1,
        "answerable": false, "unanswerable": { "reason": "no_terminal", "sessions": 1, "tty": 1, "hook_version": 3 } })
}

/// The user's case: every event re-sends the lead's busy record and a
/// background spare's idle one with the same `ts`, the spare last. The
/// spare is its own quiet row; the place's card stays the lead's.
#[test]
fn a_background_spare_never_takes_the_place_s_card() {
    let mut m = Model::default();
    for ts in [10, 20, 30] {
        m.upsert(&rep("lead", "working", ts, ts));
        let mut spare = rep("spare", "idle", ts, 5);
        spare["kind"] = "background".into();
        spare["unanswerable"]["reason"] = "background".into();
        m.upsert(&spare);
    }
    assert_eq!(m.cards.len(), 2, "{:?}", m.cards.keys().collect::<Vec<_>>());
    let lead = m.cards.iter().find(|(_, c)| c.info["session_id"] == "lead").map(|(k, _)| k.clone()).unwrap();
    let spare = m.cards.iter().find(|(_, c)| c.info["session_id"] == "spare").map(|(k, _)| k.clone()).unwrap();
    assert_eq!(m.cards[&lead].info["state"], "working");
    let d = m.detail(&spare, &json!([]));
    assert_eq!(d["word"], "background \u{b7} idle");
    assert!(d["name"].as_str().unwrap().starts_with("background \u{b7} "), "{}", d["name"]);
    assert_eq!(d["compose"]["can"], false);
    assert_eq!(d["compose"]["why"], "This is a background session of Claude Code; it has no terminal to type into.");
    // The lead is not "told apart" as one of two main sessions.
    assert_eq!(m.detail(&lead, &json!([]))["name"], "main");
    // In the sidebar the lead is its main line, the spare a line of its own.
    let sd = m.side(0);
    assert_eq!(sd["lines"]["sbxw-2"]["main"]["key"], lead.as_str());
    assert_eq!(sd["others"]["sbxw-2"][0]["key"], spare.as_str());
    assert!(sd["others"]["sbxw-2"][0]["name"].as_str().unwrap().starts_with("background \u{b7} "), "{sd}");
    // A background session in a thread's worktree never reaches the thread's terminal.
    let mut t = rep("job", "idle", 40, 40);
    t["kind"] = "background".into();
    t["thread"] = "t1".into();
    m.upsert(&t);
    let job = m.cards.iter().find(|(_, c)| c.info["session_id"] == "job").map(|(k, _)| k.clone()).unwrap();
    assert_eq!(m.detail(&job, &json!([]))["compose"]["can"], false);
}

/// Several interactive sessions in one checkout, all idle: the card shows
/// the one that reported last, whatever order the daemon sends them in;
/// a working one wins over idle ones sent after it.
#[test]
fn the_place_s_card_is_chosen_not_the_last_sent() {
    let mut m = Model::default();
    // i1 reported at 7, i2 at 9; both re-sent at ts 50, i2 first.
    m.upsert(&rep("i2", "idle", 50, 9));
    m.upsert(&rep("i1", "idle", 50, 7));
    assert_eq!(m.cards.len(), 1);
    assert_eq!(m.cards.values().next().unwrap().info["session_id"], "i2", "the latest to report");
    m.upsert(&rep("lead", "working", 60, 60));
    m.upsert(&rep("i1", "idle", 60, 7));
    m.upsert(&rep("i2", "idle", 60, 9));
    assert_eq!(m.cards.values().next().unwrap().info["session_id"], "lead", "live first");
    // The whole list, in any order, folds the same way.
    let mut s = Model::default();
    s.seed(&json!([rep("lead", "working", 60, 60), rep("i2", "idle", 60, 9), rep("i1", "idle", 60, 7)]));
    assert_eq!(s.cards.values().next().unwrap().info["session_id"], "lead");
}

/// Each reason, in one line that says what is true and what to do.
#[test]
fn the_reason_lines_say_what_is_true() {
    let line = |reason: &str, n: u64| {
        let mut i = rep("a", "idle", 1, 1);
        i["unanswerable"] = json!({ "reason": reason, "sessions": n, "tty": n, "hook_version": 3 });
        model::unreachable_line(&i).unwrap()
    };
    assert_eq!(line("several_sessions", 3), "3 Claude sessions are open in sbxw-2's main checkout; sbxw cannot tell which terminal is this one's. Close the others, or answer in its terminal");
    assert!(line("no_terminal", 1).starts_with("sbxw holds no terminal for this session (sbxw restarted since, or it was started elsewhere)"));
    assert!(line("no_terminal", 1).contains("open sbxw-2's terminal in sbxw"));
    assert_eq!(line("old_hook", 2), "This sandbox runs an older sbxw hook, so sbxw cannot tell its sessions apart: run sbxw up sbxw-2");
    assert!(line("remote", 2).contains("SSH or Claude Desktop"));
    // T-49: the only main-checkout session, not a tty one, threads beside it.
    let mut lone = rep("a", "idle", 1, 1);
    lone["unanswerable"] = json!({ "reason": "remote", "sessions": 1, "tty": 0, "hook_version": 3 });
    assert_eq!(model::unreachable_line(&lone).unwrap(), "This session came in over SSH or Claude Desktop, or started outside sbxw-2's main checkout, so it is not the one in sbxw's terminal: answer in its own window");
    // What a daemon from before T-49 said for it: named, not the generic line.
    assert_eq!(line("several_sessions", 1), "sbxw's terminal in sbxw-2 holds no session it can name (this one may work in a thread's worktree): answer in its terminal");
    // An older daemon (no reason): the line from before.
    let mut old = rep("a", "idle", 1, 1);
    old.as_object_mut().unwrap().remove("unanswerable");
    assert_eq!(model::unreachable_line(&old).unwrap(), "sbxw cannot tell which terminal is this session's: answer in its terminal");
    // Answerable, or a thread: no line.
    let mut ok = rep("a", "idle", 1, 1);
    ok["answerable"] = true.into();
    assert_eq!(model::unreachable_line(&ok), None);
    let mut t = rep("a", "idle", 1, 1);
    t["thread"] = "t1".into();
    assert_eq!(model::unreachable_line(&t), None);
    // The composer ends it with a period.
    let mut m = Model::default();
    m.upsert(&rep("a", "idle", 1, 1));
    let k = m.cards.keys().next().unwrap().clone();
    assert!(m.detail(&k, &json!([]))["compose"]["why"].as_str().unwrap().ends_with("type into from here."));
}

/// Unknown cost is a dash, never $0.00; a real 0 stays a real 0.
#[test]
fn unknown_cost_is_a_dash() {
    let mut m = Model::default();
    m.upsert(&rep("a", "idle", 1, 1));
    let k = m.cards.keys().next().unwrap().clone();
    let d = m.detail(&k, &json!([]));
    assert_eq!(d["cost"], "\u{2013}");
    assert!(d["cost_help"].as_str().unwrap().starts_with("No cost reported yet"));
    assert!(!d["strip"].as_str().unwrap().contains("min"), "no duration known: none shown");
    let mut i = rep("a", "idle", 2, 2);
    i["cost_usd"] = 0.0.into();
    m.upsert(&i);
    assert_eq!(m.detail(&k, &json!([]))["cost"], "$0.00");
}

/// The transcript line names its cause and stops promising.
#[test]
fn the_partial_line_says_which_it_is() {
    assert!(conv::partial_line("old_hook", "sbxw-2", false).contains("Run sbxw up sbxw-2"));
    assert!(conv::partial_line("catching_up", "sbxw-2", true).starts_with("A background session of Claude Code"));
    let l = conv::partial_line("catching_up", "sbxw-2", false);
    assert!(!l.contains("on its way"), "{l}");
    assert!(l.contains("next event"));
}

/// The whole window: the person's messages sit on the right (a short one in
/// a short bubble, a 2000-character one wrapped inside the panel, an unbroken
/// string too), agents on the left, at the wide width and the narrowest, and
/// nothing leaves the conversation's column: one centred reading column, 720
/// pt at most.
#[test]
fn the_person_is_on_the_right_and_agents_on_the_left() {
    use crate::shell::{view as shell_view, App};
    let mut fx = fixture("basic");
    let items = fx["daemon"]["history"]["billing-api/s-bill-main"]["items"].as_array_mut().unwrap();
    let last = items.iter().map(|i| i["seq"].as_u64().unwrap()).max().unwrap();
    let words = "word and more words to wrap ".repeat(72);
    let unbroken = "u".repeat(2000);
    for (n, (kind, text)) in [("user_prompt", "ok".to_string()), ("assistant_text", "Done, a short reply.".to_string()), ("user_prompt", words), ("user_prompt", unbroken), ("assistant_text", "Last reply.".to_string())].into_iter().enumerate() {
        items.push(it(last + 1 + n as u64, kind, json!({ "text": text })));
    }
    let path = std::env::temp_dir().join(format!("sbxw-sessions-right-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string(&fx).unwrap()).unwrap();
    let quiet = |rt: &mut rune::Runtime<App>| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
            if rt.state.link_quiet() {
                break;
            }
            assert!(std::time::Instant::now() < end, "the fixture's link never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..8 {
            rt.frame(0.05);
        }
    };
    for (w, h) in [(1284.0, 816.0), (720.0, 700.0), (420.0, 700.0)] {
        let mut a = App::new(crate::shell::Args { fixture: Some(path.to_string_lossy().into()), ..Default::default() });
        // The sidebar hidden: Sessions draws its own list (the case this test is about).
        a.set_sidebar(false);
        let mut rt = rune::Runtime::new(a, shell_view, (w, h), rune::Env::new(true, 1.0));
        quiet(&mut rt);
        let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_open", "args": {} })).unwrap();
        rt.update(|s, _| l.into_iter().for_each(|i| s.run_intent("test", i)));
        quiet(&mut rt);
        let (x, y) = rt.find("monitor-row-billing-api:s-bill-main").expect("billing-api's row");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        quiet(&mut rt);
        let els = rt.elements();
        let rect_of = |p: &str| -> Vec<(String, [f32; 4])> { els.iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with(p))).map(|e| (e.key.clone().unwrap(), e.rect)).collect() };
        let conv = els.iter().find(|e| e.key.as_deref() == Some("monitor-conv-billing-api:s-bill-main")).map(|e| e.rect).expect("the conversation");
        let you = rect_of("monitor-body-you-");
        let claude = rect_of("monitor-body-claude-");
        assert!(you.len() >= 3 && claude.len() >= 2, "{w}: {} you, {} claude bubbles laid out", you.len(), claude.len());
        let outer = |k: &str, id: &str| els.iter().find(|e| e.key.as_deref() == Some(format!("{k}{id}").as_str())).map(|e| e.rect).expect("the message's row");
        let right = conv[0] + conv[2];
        let mut by_w = you.clone();
        by_w.sort_by(|a, b| a.1[2].total_cmp(&b.1[2]));
        let (short, widest) = (&by_w[0].1, &by_w[by_w.len() - 1].1);
        assert!(short[2] < conv[2] * 0.5, "{w}: a short message is a short bubble: {short:?} in {conv:?}");
        for (k, r) in &you {
            let o = outer("monitor-you-", k.trim_start_matches("monitor-body-you-"));
            assert!((r[0] + r[2] - (o[0] + o[2])).abs() <= 0.5, "{w}: {k} hugs the right edge: {r:?} in {o:?}");
            assert!(r[2] <= o[2] * 0.8 + 4.0 && o[0] + o[2] <= right + 0.5 && o[0] >= conv[0] - 0.5, "{w}: {k} is at most 80 percent of its column: {r:?} {o:?} in {conv:?}");
        }
        assert!(widest[2] <= 720.5, "{w}: the long one stays at the cap: {widest:?}");
        for (k, r) in &claude {
            let o = outer("monitor-claude-", k.trim_start_matches("monitor-body-claude-"));
            assert!((r[0] - o[0]).abs() <= 1.0, "{w}: {k} at the left: {r:?} in {o:?}");
            // A reply is prose on the ground, as wide as the reading column.
            assert!(r[0] + r[2] <= o[0] + o[2] + 0.5, "{w}: {k} stays in its column: {r:?} in {o:?}");
        }
        // The reading column: every message's row is at most 720 pt wide
        // (exactly that on the wide window) and centred in the conversation.
        let mid = conv[0] + conv[2] / 2.0;
        for (k, _) in you.iter().chain(claude.iter()) {
            let o = match k.strip_prefix("monitor-body-you-") {
                Some(id) => outer("monitor-you-", id),
                None => outer("monitor-claude-", k.trim_start_matches("monitor-body-claude-")),
            };
            assert!(o[2] <= 720.5 && (w < 1000.0 || o[2] >= 719.5), "{w}: {k}'s column is the reading width: {o:?}");
            assert!((o[0] + o[2] / 2.0 - mid).abs() <= 2.0, "{w}: {k}'s column is centred: {o:?} in {conv:?}");
        }
        // Two sides: no person's bubble starts left of an agent's right edge shrunk gutter-wide overlap is allowed only vertically.
        for (ky, ry) in &you {
            for (kc, rc) in &claude {
                let overlap_y = ry[1] < rc[1] + rc[3] - 0.5 && rc[1] < ry[1] + ry[3] - 0.5;
                assert!(!overlap_y, "{w}: {ky} {ry:?} overlaps {kc} {rc:?}");
            }
        }
    }
    let _ = std::fs::remove_file(&path);
}

/// The real-sized case: 400 items, the person's messages 2000 characters
/// each (and Claude's), drawn whole at the narrow and the wide width: the
/// render stays within the Luau limits (an overrun is an error) and the
/// element cap.
#[test]
fn long_texts_render_within_budget_on_both_sides() {
    let mut d = data_of("basic");
    let mut items = vec![];
    let mut s = 1;
    while items.len() < 400 {
        items.push(it(s, "user_prompt", json!({ "text": format!("Prompt {s}: {}", "words to wrap ".repeat(140)) })));
        items.push(it(s + 1, "tool_call", json!({ "tool": { "name": "Bash", "summary": format!("$ step {s}"), "id": format!("t{s}") } })));
        items.push(it(s + 2, "tool_result", json!({ "result": { "status": "ok", "size": 120, "head": "ok", "id": format!("t{s}") } })));
        items.push(it(s + 3, "assistant_text", json!({ "text": format!("Reply {s}: {}", "more words ".repeat(180)) })));
        s += 4;
    }
    items.truncate(400);
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": items }));
    *STATE().lock().unwrap() = Model::default();
    let a = run(&d, "monitor_open", json!({})).unwrap();
    serve(&mut d, a);
    let a = run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).unwrap();
    serve(&mut d, a);
    for _ in 0..10 {
        let a = run(&d, "monitor_earlier", json!({ "key": "billing-api:s-bill-main" })).unwrap();
        serve(&mut d, a);
    }
    let h = host();
    for ow in [1284, 760] {
        d["app"]["overlay"]["w"] = ow.into();
        let n = h.render(&d).unwrap_or_else(|e| panic!("{ow}: {e}"));
        let mut all = vec![];
        walk(&n, &mut all);
        assert!(all.len() < 5000, "{ow}: under the element cap: {}", all.len());
        assert!(all.iter().filter(|x| x.key.as_deref().is_some_and(|k| k.starts_with("monitor-body-you-"))).count() > 20, "{ow}: the person's messages are drawn");
    }
}

#[test]
fn names_show_every_invisible_character() {
    use crate::safe::{invisible_chars, invisible_neighbours};
    for c in invisible_chars() {
        let s = format!("a{c}b");
        assert_eq!(attach::written_out(&s), format!("a\\u{{{:x}}}b", c as u32), "{c:?}");
        assert_eq!(attach::clipped(&s), "a?b", "{c:?}");
        assert_eq!(attach::clipped_text(&s, 99), "ab", "{c:?}");
    }
    for s in ["\u{2764}\u{fe0f} ok", "\u{2764}\u{fe0e} ok", "a\u{fe0f}b", "a\u{fe0e}b"] {
        assert_eq!(attach::written_out(s), s, "{s:?} kept");
        assert_eq!(attach::clipped(s), s, "{s:?} kept");
        assert_eq!(attach::clipped_text(s, 99), s, "{s:?} kept");
    }
    for c in invisible_neighbours() {
        let s = format!("a{c}b");
        assert_eq!(attach::written_out(&s), s, "{c:?} kept");
        assert_eq!(attach::clipped_text(&s, 99), s, "{c:?} kept");
    }
    // Controls keep their own rule: new lines and tabs stay in agent text.
    assert_eq!(attach::clipped_text("a\nb\tc\u{1b}", 99), "a\nb\tc");
}

// ---------------------------------------------------------------------------
// The composer's keys: Enter sends, Shift+Enter a new line; the completion list

/// The answer of `GET /api/sandboxes/billing-api/commands` the tests use:
/// sorted by name as the daemon sends them, with hostile entries.
fn commands_answer() -> J {
    json!({ "ok": true, "complete": true, "commands": [
        { "name": "archify", "description": "Draw architecture diagrams", "kind": "skill", "origin": "home" },
        { "name": "big-graph", "description": "Plot a graph", "kind": "command", "origin": "workspace" },
        { "name": "grill-me", "description": "Grill the plan", "kind": "command", "origin": "home" },
        { "name": "grilling", "description": "line one\nline two\t\u{200b}\u{202e}\u{1b}[31mred", "kind": "skill", "origin": "home" },
        { "name": "handoff", "description": "x".repeat(400), "kind": "command", "origin": "home" },
        { "name": "Evil", "description": "upper case" },
        { "name": "/slash", "description": "a slash" },
        { "name": "rtl\u{202e}x", "description": "bidi" },
        { "name": "archify", "description": "a second archify" },
        { "description": "no name" }
    ] })
}

/// `d` opened on billing-api's main session, its sandbox's commands served
/// by the stand-in (`answer`, or none: a daemon without the route).
fn with_commands(answer: Option<J>) -> J {
    let mut d = data_of("basic");
    opened(&mut d);
    run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).map(|a| d["monitor"] = view(&a)).unwrap();
    if let Some(a) = answer {
        d["commands"] = json!({ "billing-api": a });
    }
    let acts = run(&d, "monitor_commands", json!({ "key": "billing-api:s-bill-main" })).unwrap();
    d["monitor"] = view(&acts);
    assert_eq!(d["monitor"]["detail"]["commands"]["state"], "loading");
    let call = acts.iter().find_map(|a| match a {
        Action::Call(c) => Some(c.clone()),
        _ => None,
    }).expect("the read");
    assert_eq!(call.path, "/api/sandboxes/billing-api/commands");
    let (code, body) = crate::feat::answer_from(&mut d, "GET", &call.path, &J::Null, &mut |_, _| {});
    let back = on_answer(&Ctx { data: &d }, &call, Ok((code, body)));
    d["monitor"] = view(&back);
    d
}

/// The names the list draws, in order.
fn listed(n: &Node) -> Vec<String> {
    let mut all = vec![];
    walk(n, &mut all);
    all.iter().filter_map(|x| x.key.as_deref().and_then(|k| k.strip_prefix("monitor-cmd-"))).map(str::to_string).collect()
}

#[test]
fn enter_in_the_composer_is_the_send_press_and_shift_enter_is_not() {
    let mut d = data_of("basic");
    opened(&mut d);
    run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).map(|a| d["monitor"] = view(&a)).unwrap();
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    assert!(ta.enter_sends, "the composer sends on Return");
    assert_eq!(ta.on_submit.as_deref(), Some("submit"));
    assert!(ta.placeholder.as_deref().unwrap().contains("Enter sends, Shift+Enter starts a new line"));
    let send_b = find(&h.render(&d).unwrap(), "monitor-send").unwrap().clone();
    assert_eq!(send_b.keys, ["↩"], "Send's keycap is Return now");
    // Empty, or only spaces and line breaks, and no file: nothing.
    for t in ["", "   ", "\n \n"] {
        assert_eq!(h.act("submit", &ta.arg, &t.into()).unwrap(), J::Null, "{t:?}");
    }
    // Words: the Send press's intent, once.
    let it = h.act("submit", &ta.arg, &"Ship it\nnow".into()).unwrap();
    assert_eq!(it["name"], "monitor_say");
    assert_eq!(it["args"], json!({ "key": "billing-api:s-bill-main", "text": "Ship it\nnow" }));
    let mut it = it;
    it["name"] = "monitor_send".into();
    // The same checks: the Rust refuses under a dialog as for the button.
    let mut covered = d.clone();
    covered["app"]["covered"] = true.into();
    assert!(run(&covered, "monitor_send", it["args"].clone()).unwrap_err().starts_with("Not sent"));
    // It goes: the core's dialog, then the push; its answer empties the box.
    let a = admit(Risk::Approval("x"), "monitor_send", run(&d, "monitor_send", it["args"].clone()).unwrap()).unwrap();
    let Action::Prepare(p) = &a[0] else { panic!("{a:?}") };
    let c = (p.build)(&Ctx { data: &d }, &p.asked, &json!({ "ok": true, "text": "Ship it\nnow", "masked": 0 })).unwrap();
    d["monitor"] = view(&on_answer(&Ctx { data: &d }, &c.call, Ok((200, json!({ "ok": true })))));
    let n = h.render(&d).unwrap();
    assert_eq!(find(&n, "monitor-compose").unwrap().value, "", "the draft is cleared once sent");
    // A closed composer (a session on a menu): Return sends nothing.
    run(&d, "monitor_select", json!({ "key": "shop-web:s-shop-main" })).map(|a| d["monitor"] = view(&a)).unwrap();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    assert!(ta.disabled);
    assert_eq!(h.act("submit", &ta.arg, &"1".into()).unwrap(), J::Null);
}

/// Only the Sessions composer sends on Return: every other textarea of the
/// app keeps Return as a new line (Canvas, Kanban, relay answers, Jarvis...).
#[test]
fn no_other_field_sends_on_return() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("screens");
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        let src = std::fs::read_to_string(&p).unwrap();
        let n = src.matches("enter = \"send\"").count();
        let want = usize::from(p.file_name().unwrap() == "monitor.luau");
        assert_eq!(n, want, "{}", p.display());
        assert!(!src.contains("on_list_key") || p.file_name().unwrap() == "monitor.luau", "{}", p.display());
    }
    // A textarea without `enter` is a new-line field.
    let mut h = LuauHost::new(Limits::default()).unwrap();
    h.load("x", r#"return { render = function() return textarea{ id = "a", on_submit = "s" } end, actions = { s = function() end } }"#).unwrap();
    let n = h.render(&J::Null).unwrap();
    assert!(!n.enter_sends && n.on_list_key.is_none());
    h.load("x", r#"return { render = function() return textarea{ id = "a", enter = "submit" } end }"#).unwrap();
    assert!(h.render(&J::Null).is_err(), "only send or newline");
}

#[test]
fn the_list_reads_once_per_sandbox_and_only_when_needed() {
    let mut d = data_of("basic");
    opened(&mut d);
    run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).map(|a| d["monitor"] = view(&a)).unwrap();
    assert!(d["monitor"]["detail"]["commands"].is_null(), "nothing read before the composer needs it");
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    // Words, or a `/` followed by a space: no read.
    for t in ["hello", "/x y", " /x"] {
        assert_eq!(h.act("typed", &ta.arg, &t.into()).unwrap(), J::Null, "{t:?}");
    }
    // The first partial name asks the Rust.
    let it = h.act("typed", &ta.arg, &"/".into()).unwrap();
    assert_eq!(it["name"], "monitor_commands");
    assert_eq!(it["args"], json!({ "key": "billing-api:s-bill-main" }));
    let a = run(&d, "monitor_commands", it["args"].clone()).unwrap();
    assert!(a.iter().any(|x| matches!(x, Action::Call(c) if c.path == "/api/sandboxes/billing-api/commands" && c.method == crate::feat::Method::Get)));
    assert!(!sends(&a.iter().filter(|x| !matches!(x, Action::Call(c) if c.tag.starts_with("cmds:"))).cloned().collect::<Vec<_>>()));
    d["monitor"] = view(&a);
    // Asked again for that sandbox: nothing more; the screen does not ask while it has a list.
    assert!(run(&d, "monitor_commands", it["args"].clone()).unwrap().is_empty());
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    assert_eq!(h.act("typed", &ta.arg, &"/g".into()).unwrap(), J::Null);
    // A session of the same sandbox: the same list. Another sandbox: its own read.
    assert!(run(&d, "monitor_commands", json!({ "key": "billing-api::retry-queue" })).unwrap().is_empty());
    let a = run(&d, "monitor_commands", json!({ "key": "docs-site:s-docs-main" })).unwrap();
    assert!(a.iter().any(|x| matches!(x, Action::Call(c) if c.path == "/api/sandboxes/docs-site/commands")));
    // The late answer of the first sandbox is dropped (it is not the one held).
    let first = Call::get("/api/sandboxes/billing-api/commands", "x").tag("cmds:billing-api");
    assert!(on_answer(&Ctx { data: &d }, &first, Ok((200, commands_answer()))).is_empty());
}

#[test]
fn the_list_filters_starts_with_first_and_draws_the_sandbox_text_cleaned() {
    let d = with_commands(Some(commands_answer()));
    let items = d["monitor"]["detail"]["commands"]["items"].as_array().unwrap().clone();
    let names: Vec<&str> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["archify", "big-graph", "grill-me", "grilling", "handoff"], "bad names left out, a name once");
    assert_eq!(items[3]["desc"], "line one line two [31mred", "one line, no control or invisible character");
    assert_eq!(items[4]["desc"].as_str().unwrap().chars().count(), cmds::DESC_MAX + 1, "cut, with an ellipsis");
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    let at = |h: &LuauHost, t: &str| {
        let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
        h.act("typed", &ta.arg, &t.into()).unwrap();
        h.render(&d).unwrap()
    };
    assert!(find(&h.render(&d).unwrap(), "monitor-cmds").is_none(), "no list for an empty draft");
    assert_eq!(listed(&at(&h, "/")), names, "`/`: everything");
    // `/gr`: the names that start with it, then those that hold it.
    let n = at(&h, "/gr");
    assert_eq!(listed(&n), ["grill-me", "grilling", "big-graph"]);
    let ta2 = find(&n, "monitor-compose").unwrap();
    assert_eq!(ta2.on_list_key.as_deref(), Some("list_key"), "the list's keys while it shows");
    // The description is text, as cleaned.
    let row = find(&n, "monitor-cmd-grilling").unwrap();
    let mut all = vec![];
    walk(row, &mut all);
    assert!(all.iter().any(|x| x.kind == crate::luau::Kind::Text && x.text == "line one line two [31mred"));
    assert!(all.iter().all(|x| x.kind != crate::luau::Kind::Markdown), "never Markdown");
    assert!(row.keep_focus, "a press leaves the keyboard in the box");
    // Upper case typed: the same list. No match, a space, a second line: none.
    assert_eq!(listed(&at(&h, "/GR")), ["grill-me", "grilling", "big-graph"]);
    for t in ["/zzz", "/gr ", "/gr\nx", "hello /gr"] {
        let n = at(&h, t);
        assert!(find(&n, "monitor-cmds").is_none(), "{t:?}");
        assert!(find(&n, "monitor-compose").unwrap().on_list_key.is_none(), "{t:?}: Return is the box's again");
    }
    let _ = ta;
}

#[test]
fn the_keys_of_the_list_move_complete_and_close_and_send_nothing() {
    let d = with_commands(Some(commands_answer()));
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"/gr".into()).unwrap();
    let key = |h: &LuauHost, k: &str| {
        let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
        assert_eq!(ta.on_list_key.as_deref(), Some("list_key"), "{k}: the list is open");
        h.act("list_key", &ta.arg, &k.into()).unwrap()
    };
    let sel = |h: &LuauHost| {
        let n = h.render(&d).unwrap();
        let mut all = vec![];
        walk(&n, &mut all);
        all.iter().find(|x| x.selected && x.key.as_deref().is_some_and(|k| k.starts_with("monitor-cmd-"))).and_then(|x| x.key.clone())
    };
    assert_eq!(sel(&h).as_deref(), Some("monitor-cmd-grill-me"), "the first is selected");
    assert_eq!(key(&h, "down"), J::Null);
    assert_eq!(key(&h, "down"), J::Null);
    assert_eq!(key(&h, "down"), J::Null);
    assert_eq!(sel(&h).as_deref(), Some("monitor-cmd-big-graph"), "Down stops at the last");
    assert_eq!(key(&h, "up"), J::Null);
    assert_eq!(sel(&h).as_deref(), Some("monitor-cmd-grilling"));
    // Enter completes the name and a space: nothing is sent, the list closes.
    assert_eq!(key(&h, "enter"), J::Null, "Enter with the list open sends nothing");
    let n = h.render(&d).unwrap();
    assert_eq!(find(&n, "monitor-compose").unwrap().value, "/grilling ");
    assert!(find(&n, "monitor-cmds").is_none());
    // Tab does the same; Escape closes the list and keeps the draft.
    let ta = find(&n, "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"/ha".into()).unwrap();
    assert_eq!(key(&h, "tab"), J::Null);
    assert_eq!(find(&h.render(&d).unwrap(), "monitor-compose").unwrap().value, "/handoff ");
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"/ar".into()).unwrap();
    assert_eq!(key(&h, "escape"), J::Null);
    let n = h.render(&d).unwrap();
    assert!(find(&n, "monitor-cmds").is_none(), "Escape closes the list");
    assert_eq!(find(&n, "monitor-compose").unwrap().value, "/ar", "and keeps the draft");
    assert!(find(&n, "monitor-compose").unwrap().on_list_key.is_none());
    // Typing on opens it again; a click picks.
    let ta = find(&n, "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"/arc".into()).unwrap();
    let n = h.render(&d).unwrap();
    let row = find(&n, "monitor-cmd-archify").unwrap().clone();
    assert_eq!(h.act(row.on.as_deref().unwrap(), &row.arg, &J::Null).unwrap(), J::Null);
    assert_eq!(find(&h.render(&d).unwrap(), "monitor-compose").unwrap().value, "/archify ");
}

#[test]
fn a_long_list_shows_eight_rows_around_the_selection() {
    let many: Vec<J> = (0..20).map(|i| json!({ "name": format!("s{i:02}"), "description": "" })).collect();
    let d = with_commands(Some(json!({ "complete": false, "reason": "The sandbox is stopped", "commands": many })));
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"/s".into()).unwrap();
    assert_eq!(listed(&h.render(&d).unwrap()), (0..8).map(|i| format!("s{i:02}")).collect::<Vec<_>>());
    for _ in 0..12 {
        let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
        h.act("list_key", &ta.arg, &"down".into()).unwrap();
    }
    let n = h.render(&d).unwrap();
    let l = listed(&n);
    assert_eq!(l.len(), 8);
    assert!(l.contains(&"s12".to_string()), "{l:?}");
    assert!(find(&n, "monitor-cmds-hint").unwrap().text.starts_with("13 of 20"));
}

#[test]
fn a_daemon_without_the_route_shows_no_list() {
    let d = with_commands(None);
    assert_eq!(d["monitor"]["detail"]["commands"]["state"], "none");
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    assert_eq!(h.act("typed", &ta.arg, &"/gr".into()).unwrap(), J::Null, "not asked again");
    let n = h.render(&d).unwrap();
    assert!(find(&n, "monitor-cmds").is_none());
    assert!(find(&n, "monitor-compose").unwrap().on_list_key.is_none());
}

/// The whole window: Shift+Enter is a new line, Enter during a composition
/// confirms it, Enter sends (the core's dialog); with the list open Enter
/// completes, a click picks, and the keyboard never leaves the box.
#[test]
fn the_composer_keys_in_the_window() {
    use crate::shell::{view as shell_view, App};
    use rune::{Key, KeyEvent};
    let mut fx: J = serde_json::from_str(&std::fs::read_to_string(format!("{}/fixtures/monitor/basic.json", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
    fx["daemon"]["commands"] = json!({ "billing-api": commands_answer() });
    let dir = crate::test_support::TempPath::named(&format!("sbxw-composer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("composer.json");
    std::fs::write(&path, fx.to_string()).unwrap();
    let mut a = App::new(crate::shell::Args { fixture: Some(path.to_string_lossy().into_owned()), ..Default::default() });
    // The sidebar hidden: Sessions draws its own list (the case this test is about).
    a.set_sidebar(false);
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    rt.frame(0.0);
    let frames = |rt: &mut rune::Runtime<App>, n: usize| {
        for _ in 0..n {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
        }
    };
    let tap = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    let typ = |rt: &mut rune::Runtime<App>, s: &str| {
        for c in s.chars() {
            rt.key(KeyEvent { key: Key::Text(c.to_string()), mods: rune::Mods::default() });
            rt.frame(0.02);
        }
    };
    let press = |rt: &mut rune::Runtime<App>, k: Key, mods: rune::Mods| {
        rt.key(KeyEvent { key: k, mods });
        rt.frame(0.02);
    };
    let typed = |rt: &rune::Runtime<App>| rt.state.screens.iter().find(|x| x.name == "monitor").and_then(|sc| sc.ui.edits.get("monitor-compose").map(|e| e.0.text.clone())).unwrap_or_default();
    let focused = |rt: &mut rune::Runtime<App>| {
        let mut f = String::new();
        rt.update(|_, tx| f = tx.focused().unwrap_or("").to_string());
        f
    };
    let none = rune::Mods::default();
    let shift = rune::Mods { shift: true, ..Default::default() };
    frames(&mut rt, 4);
    tap(&mut rt, "top-view-gui");
    frames(&mut rt, 6);
    tap(&mut rt, "monitor-row-billing-api:s-bill-main");
    frames(&mut rt, 4);
    rt.update(|_, tx| tx.focus("monitor-compose", false));
    frames(&mut rt, 1);
    // Enter on an empty box: nothing.
    press(&mut rt, Key::Enter, none);
    frames(&mut rt, 2);
    assert!(rt.state.feats.dialog.is_none(), "an empty box sends nothing");
    assert_eq!(typed(&rt), "", "and writes no line");
    // Shift+Enter: a new line, nothing sent.
    typ(&mut rt, "hello");
    press(&mut rt, Key::Enter, shift);
    typ(&mut rt, "there");
    frames(&mut rt, 2);
    assert_eq!(typed(&rt), "hello\nthere");
    assert!(rt.state.feats.dialog.is_none(), "Shift+Enter sends nothing");
    // A composition under way: its Return confirms it, nothing is sent.
    rt.ime(rune::Ime::Preedit("ね".into(), Some((0, 3)), Vec::new()));
    rt.frame(0.02);
    press(&mut rt, Key::Enter, none);
    frames(&mut rt, 2);
    assert!(rt.state.feats.dialog.is_none(), "Enter during a composition sends nothing");
    rt.ime(rune::Ime::Commit("ね".into()));
    frames(&mut rt, 2);
    assert_eq!(typed(&rt), "hello\nthereね");
    // Enter: the Send press, once: words alone go at once (masked first), no dialog.
    let sent = || STATE().lock().unwrap().sent.get("billing-api:s-bill-main").copied().unwrap_or(0);
    let before = sent();
    press(&mut rt, Key::Enter, none);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while sent() == before && std::time::Instant::now() < end {
        frames(&mut rt, 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(sent(), before + 1, "Enter sends: {:?}", rt.state.notice);
    assert!(rt.state.feats.dialog.is_none(), "no dialog for words alone");
    frames(&mut rt, 2);
    assert!(!typed(&rt).ends_with('\n'), "no line added by the Enter that sent");
    frames(&mut rt, 2);
    // The list: `/gr` read from the stand-in, shown above the box.
    rt.update(|s, _| {
        if let Some(sc) = s.screens.iter_mut().find(|x| x.name == "monitor") {
            sc.ui.edits.get_mut("monitor-compose").unwrap().0.replace_text("");
        }
    });
    rt.update(|_, tx| tx.focus("monitor-compose", false));
    frames(&mut rt, 1);
    typ(&mut rt, "/gr");
    frames(&mut rt, 4);
    assert!(rt.find("monitor-cmd-grill-me").is_some(), "the list shows");
    assert_eq!(focused(&mut rt), "monitor-compose", "the list takes no keyboard");
    // Down, Enter: completed, not sent.
    press(&mut rt, Key::Down, none);
    press(&mut rt, Key::Enter, none);
    frames(&mut rt, 3);
    assert_eq!(typed(&rt), "/grilling ");
    assert!(rt.state.feats.dialog.is_none(), "Enter with the list open sends nothing");
    assert!(rt.find("monitor-cmds").is_none(), "the list closed");
    assert_eq!(focused(&mut rt), "monitor-compose");
    // Escape closes the list and keeps the draft (and the view).
    for _ in 0.."/grilling ".len() {
        press(&mut rt, Key::Backspace, none);
    }
    typ(&mut rt, "/ar");
    frames(&mut rt, 2);
    assert!(rt.find("monitor-cmd-archify").is_some());
    press(&mut rt, Key::Escape, none);
    frames(&mut rt, 2);
    assert!(rt.find("monitor-cmds").is_none(), "Escape closes the list");
    assert_eq!(typed(&rt), "/ar");
    assert_eq!(rt.state.feats.base.as_deref(), Some("monitor"), "the view stays");
    // Typing on opens it again; a click picks, the keyboard stays in the box.
    typ(&mut rt, "c");
    frames(&mut rt, 2);
    tap(&mut rt, "monitor-cmd-archify");
    frames(&mut rt, 3);
    assert_eq!(typed(&rt), "/archify ");
    assert_eq!(focused(&mut rt), "monitor-compose", "a click keeps the keyboard in the box");
}

// ---- Previews of the pictures the person sent (pics.rs) ----

/// A PNG of invented pixels, `w` x `h`.
fn png_of(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 120, 255]));
    let mut out = vec![];
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Puts a picture in the stand-in sandbox at `path`.
fn put_pic(d: &mut J, path: &str, bytes: &[u8]) {
    d["files_content"][path] = json!({ "$raw_hex": hex(bytes), "$type": "image/png" });
}

/// [`serve`], and the picture reads too: each answered by the stand-in (the
/// Files view's `fs/file`) through `on_bytes`, its path noted in `pic_calls`;
/// `pic_answers[path]` (`[code, text]`) answers one instead.
fn serve_all(d: &mut J, acts: Vec<Action>) -> Vec<Action> {
    let mut out = vec![];
    let mut todo = acts;
    for _ in 0..64 {
        let mut next = vec![];
        let got = serve(d, todo);
        // What the core applies at once (the dialog, its data), before any read answers.
        for a in &got {
            match a {
                Action::OpenModal { screen, arg } => {
                    d["app"]["modal"] = json!({ "screen": screen, "arg": arg });
                    d["app"]["covered"] = true.into();
                }
                Action::CloseModal => {
                    d["app"]["modal"] = J::Null;
                    d["app"]["covered"] = false.into();
                }
                Action::Set { key, value } if key == PICTURE_UI => d[PICTURE_UI] = value.clone(),
                _ => {}
            }
        }
        for a in got {
            match a {
                Action::Call(c) if c.tag.starts_with("pic:") || c.tag.starts_with("zoom:") => {
                    assert!(c.raw.is_some() && c.method == crate::feat::Method::Get, "a raw read: {c:?}");
                    let p = crate::feat::query(&c.path, "path").unwrap_or_default();
                    let log = if c.tag.starts_with("zoom:") { "zoom_calls" } else { "pic_calls" };
                    if !d[log].is_array() {
                        d[log] = json!([]);
                    }
                    d[log].as_array_mut().unwrap().push(p.clone().into());
                    let r = match d["pic_answers"][&p].as_array() {
                        Some(x) => (x[0].as_u64().unwrap() as u16, x[1].as_str().unwrap().as_bytes().to_vec(), "text/plain".into()),
                        None => {
                            let (code, body) = crate::feat::answer_from(d, "GET", &c.path, &J::Null, &mut |_, _| {});
                            let (b, ct) = if code == 200 { crate::client::raw_of(&body) } else { (body.to_string().into_bytes(), "application/json".into()) };
                            (code, b, ct)
                        }
                    };
                    next.extend(on_bytes(&Ctx { data: d }, &c, Ok(r)));
                }
                Action::Set { key, value } if key == KEY => {
                    d["monitor"] = value.clone();
                    out.push(Action::Set { key, value });
                }
                other => out.push(other),
            }
        }
        if next.is_empty() {
            break;
        }
        todo = next;
    }
    out
}

fn pic_calls(d: &mut J) -> Vec<String> {
    let v = d["pic_calls"].as_array().cloned().unwrap_or_default();
    d["pic_calls"] = json!([]);
    v.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()
}

/// The `pictures` fixture's data, the view opened on `key`, everything served.
fn pics_on(d: &mut J, key: &str) -> Vec<Action> {
    *STATE().lock().unwrap() = Model::default();
    let mut all = { let a = run(d, "monitor_open", json!({})).unwrap(); serve_all(d, a) };
    all.extend({ let a = run(d, "monitor_select", json!({ "key": key })).unwrap(); serve_all(d, a) });
    all
}

fn shown_images(acts: &[Action]) -> Vec<String> {
    acts.iter().filter_map(|a| match a {
        Action::Image { key, bytes } if !bytes.is_empty() => Some(key.clone()),
        _ => None,
    }).collect()
}

fn forgotten(acts: &[Action]) -> Vec<String> {
    acts.iter().filter_map(|a| match a {
        Action::Image { key, bytes } if bytes.is_empty() => Some(key.clone()),
        _ => None,
    }).collect()
}

/// The `image` and muted-line nodes drawn under a prompt of the person's.
fn drawn_pics(n: &Node, id: &str) -> (Vec<String>, Vec<String>) {
    let Some(row) = find(n, &format!("monitor-pics-{id}")) else { return (vec![], vec![]) };
    let mut all = vec![];
    walk(row, &mut all);
    let imgs = all.iter().filter(|x| matches!(x.kind, crate::luau::Kind::Image)).map(|x| x.key.clone().unwrap_or_default()).collect();
    let notes = all.iter().filter(|x| matches!(x.kind, crate::luau::Kind::Text)).map(|x| x.text.clone()).collect();
    (imgs, notes)
}

fn first_you(v: &J) -> J {
    conv_rows(v).into_iter().find(|r| r["t"] == "you").expect("a prompt of the person's")
}

#[test]
fn only_the_person_s_sent_pictures_in_the_two_folders_are_read() {
    use super::pics::{paths_in, picture_path};
    for ok in ["/tmp/sbxw-pastes/paste-1.png", "/tmp/sbxw-pastes/a.JPG", "/tmp/sbxw-pastes/a.jpeg", "/tmp/sbxw-pastes/a.webp", "/tmp/sbxw-pastes/a.gif", "/tmp/sbxw-uploads/7/shot.png"] {
        assert_eq!(picture_path(ok), Some(ok), "{ok}");
    }
    for no in [
        "/tmp/sbxw-pastes/../etc/x.png",
        "/tmp/sbxw-pastes/..png",
        "/tmp/sbxw-pastes/a/b.png",
        "/tmp/sbxw-pastes/.hidden.png",
        "/tmp/sbxw-pastes/.png",
        "/tmp/sbxw-pastes/a.svg",
        "/tmp/sbxw-pastes/a.png.txt",
        "/tmp/sbxw-pastes/a",
        "/tmp/sbxw-uploads/a.png",
        "/tmp/sbxw-uploads/7/../../x.png",
        "/tmp/sbxw-uploads/x7/a.png",
        "/tmp/sbxw-uploads/7/a/b.png",
        "/home/me/a.png",
        "/tmp/other/a.png",
        "tmp/sbxw-pastes/a.png",
        "/tmp/sbxw-pastes/a\u{202e}gnp.png",
        "/tmp/sbxw-pastes/a\\b.png",
    ] {
        assert_eq!(picture_path(no), None, "{no:?}");
    }
    assert_eq!(paths_in("see /tmp/sbxw-pastes/a.png and /tmp/sbxw-pastes/a.png, /tmp/sbxw-uploads/2/b.jpg\n- /tmp/sbxw-pastes/c.webp"), ["/tmp/sbxw-pastes/a.png", "/tmp/sbxw-uploads/2/b.jpg", "/tmp/sbxw-pastes/c.webp"]);
    // The person's prompt naming paths outside the two folders: nothing read.
    {
        let mut d = data_of("basic");
        let text = "see /tmp/sbxw-pastes/../../etc/a.png /tmp/elsewhere/a.png /tmp/sbxw-pastes/a.svg /tmp/sbxw-uploads/1/../a.png /home/me/b.png /tmp/sbxw-pastes/x/y.png";
        put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": [it(1, "user_prompt", json!({ "text": text }))] }));
        pics_on(&mut d, "billing-api:s-bill-main");
        assert!(pic_calls(&mut d).is_empty(), "outside the folders: nothing read");
        assert!(first_you(&d["monitor"])["pics"].is_null(), "outside the folders: no pictures on the prompt");
    }
    // An agent's reply, a step or a question holding a path: nothing read.
    let mut d = data_of("basic");
    let p = "/tmp/sbxw-pastes/paste-1.png";
    put_pic(&mut d, p, &png_of(40, 30));
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": [
        it(1, "user_prompt", json!({ "text": "hello" })),
        it(2, "assistant_text", json!({ "text": format!("Look at {p}") })),
        it(3, "tool_call", json!({ "tool": { "name": "Bash", "summary": format!("open {p}"), "id": "t1" } })),
        it(4, "tool_result", json!({ "result": { "status": "ok", "size": 10, "head": p, "id": "t1" } })),
        it(5, "injected", json!({ "text": format!("from the lead: {p}"), "from": "lead" })),
        it(6, "notice", json!({ "text": p })),
        it(7, "question", json!({ "text": p, "steps": [{ "text": p, "options": ["a"] }] })),
    ] }));
    let all = pics_on(&mut d, "billing-api:s-bill-main");
    assert!(pic_calls(&mut d).is_empty(), "agent text makes the app fetch nothing");
    assert!(shown_images(&all).is_empty(), "agent text: nothing shown");
    assert!(conv_rows(&d["monitor"]).iter().all(|r| r["pics"].is_null()), "agent text: no row has pictures");
    let n = host().render(&d).unwrap();
    let mut els = vec![];
    walk(&n, &mut els);
    assert!(!els.iter().any(|x| matches!(x.kind, crate::luau::Kind::Image)), "agent text: no image drawn");
}

/// The fixture: shop-web main's first prompt names a pasted screenshot and
/// an uploaded mock (both in the sandbox) and a paste that is gone; Claude's
/// reply quotes the paste's path.
#[test]
fn a_prompt_with_sent_pictures_reads_each_once_and_draws_them_under_its_text() {
    let mut d = data_of("pictures");
    let all = pics_on(&mut d, "shop-web:s-shop-main");
    let mut asked = pic_calls(&mut d);
    asked.sort();
    assert_eq!(asked, ["/tmp/sbxw-pastes/paste-1763461000000.png", "/tmp/sbxw-pastes/paste-1763461690000.png", "/tmp/sbxw-uploads/3/checkout-mock.png"], "each of the prompt's pictures once, nothing from the reply");
    let shown = shown_images(&all);
    assert_eq!(shown.len(), 2, "{shown:?}");
    let you = first_you(&d["monitor"]);
    let pics = you["pics"].as_array().unwrap();
    assert_eq!(pics.len(), 3);
    assert!(pics[0]["key"].is_string() && pics[1]["key"].is_string());
    assert_eq!(pics[2]["note"], super::pics::GONE, "the gone paste says so, quietly");
    // Scaled within the preview's bounds, and no error notice for the gone one.
    assert!(pics.iter().filter(|p| p["w"].is_u64()).all(|p| p["w"].as_u64().unwrap() <= super::pics::FIT as u64 && p["h"].as_u64().unwrap() <= super::pics::FIT as u64));
    assert!(!all.iter().any(|a| matches!(a, Action::Notice { .. })), "no notice");
    // Drawn: two `image`s and the muted line, under the text, no control.
    let n = host().render(&d).unwrap();
    let (imgs, notes) = drawn_pics(&n, you["id"].as_str().unwrap());
    assert_eq!(imgs.len(), 2, "{imgs:?}");
    assert_eq!(notes, [super::pics::GONE]);
    let row = find(&n, &format!("monitor-pics-{}", you["id"].as_str().unwrap())).unwrap();
    let mut els = vec![];
    walk(row, &mut els);
    let pressable: Vec<&J> = els.iter().filter(|x| x.on.is_some()).map(|x| &x.arg).collect();
    assert_eq!(pressable.len(), 2, "each ready preview opens, the muted line does not: {:?}", controls(row));
    assert!(pressable.iter().all(|a| a.as_object().is_some_and(|o| o.len() == 1 && o["key"].as_str().is_some_and(|k| k.starts_with("monitor-pic-")))), "named by its key alone: {pressable:?}");
    assert!(els.iter().filter(|x| x.on.is_some()).all(|x| x.on.as_deref() == Some("zoom") && x.help.as_deref() == Some("Show the picture")));
    // Claude's reply holding the same path: no preview drawn for it.
    let reply = conv_rows(&d["monitor"]).into_iter().find(|r| r["t"] == "claude" && r["text"].as_str().unwrap().contains("/tmp/sbxw-pastes/")).unwrap();
    assert!(reply["pics"].is_null());
    assert!(find(&n, &format!("monitor-pics-{}", reply["id"].as_str().unwrap())).is_none());
    // Redraws, a refresh, a nudge read of the history: nothing read again.
    for _ in 0..3 {
        { let a = run(&d, "monitor_refresh", json!({})).unwrap(); serve_all(&mut d, a) };
        host().render(&d).unwrap();
    }
    let nudge = on_event(&Ctx { data: &d }, "history", &json!({ "sandbox": "shop-web", "session_id": "s-shop-main", "seq": 9 }));
    let more = serve_all(&mut d, nudge);
    assert!(pic_calls(&mut d).is_empty(), "each read once");
    assert!(shown_images(&more).is_empty());
}

#[test]
fn a_picture_too_large_or_not_a_picture_says_so_in_one_muted_line() {
    let mut d = data_of("basic");
    let (big, bad, gif, ok) = ("/tmp/sbxw-pastes/big.png", "/tmp/sbxw-uploads/2/bad.jpg", "/tmp/sbxw-pastes/anim.gif", "/tmp/sbxw-pastes/ok.webp");
    // The daemon's refusal past `max` (sandbox_fs.rs), a file that is no picture.
    d["pic_answers"][big] = json!([404, "{\"error\":\"/tmp/sbxw-pastes/big.png: too large to open here (30000000 bytes)\"}"]);
    d["files_content"][bad] = json!({ "$raw_hex": hex(b"not a jpeg at all"), "$type": "image/jpeg" });
    put_pic(&mut d, ok, &png_of(10, 10));
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": [it(1, "user_prompt", json!({ "text": format!("{big} {bad} {gif} {ok}") }))] }));
    let all = pics_on(&mut d, "billing-api:s-bill-main");
    let mut asked = pic_calls(&mut d);
    asked.sort();
    assert_eq!(asked, [big, ok, bad], "a GIF is not read: it would not decode");
    let you = first_you(&d["monitor"]);
    let notes: Vec<&str> = you["pics"].as_array().unwrap().iter().filter_map(|p| p["note"].as_str()).collect();
    assert_eq!(notes, [super::pics::TOO_LARGE, super::pics::UNREADABLE, super::pics::GIF]);
    assert!(!all.iter().any(|a| matches!(a, Action::Notice { .. })), "never an error notice");
    let n = host().render(&d).unwrap();
    let (imgs, drawn) = drawn_pics(&n, you["id"].as_str().unwrap());
    assert_eq!((imgs.len(), drawn.len()), (1, 3));
    // The read's own cap is the Files view's.
    let mut d2 = data_of("basic");
    put_log(&mut d2, "billing-api", "s-bill-main", json!({ "items": [it(1, "user_prompt", json!({ "text": ok }))] }));
    let a = {
        *STATE().lock().unwrap() = Model::default();
        { let a = run(&d2, "monitor_open", json!({})).unwrap(); serve(&mut d2, a) };
        { let a = run(&d2, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).unwrap(); serve(&mut d2, a) }
    };
    let c = a.iter().find_map(|x| match x {
        Action::Call(c) if c.tag.starts_with("pic:") => Some(c.clone()),
        _ => None,
    }).expect("the read");
    assert_eq!(c.raw, Some(crate::feat::files::view::IMAGE_MAX));
    assert!(c.path.starts_with("/api/sandboxes/billing-api/fs/file?path=%2Ftmp%2Fsbxw-pastes%2Fok.webp&max="), "{}", c.path);
}

#[test]
fn another_session_or_leaving_the_view_forgets_every_preview() {
    let mut d = data_of("pictures");
    let all = pics_on(&mut d, "shop-web:s-shop-main");
    let mut keys = shown_images(&all);
    keys.sort();
    assert_eq!(keys.len(), 2);
    let out = { let a = run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).unwrap(); serve_all(&mut d, a) };
    let mut gone = forgotten(&out);
    gone.sort();
    assert_eq!(gone, keys, "both forgotten");
    assert!(STATE().lock().unwrap().pics.map.is_empty());
    // Back: read again (they were forgotten), then the view left: forgotten again.
    let out = { let a = run(&d, "monitor_select", json!({ "key": "shop-web:s-shop-main" })).unwrap(); serve_all(&mut d, a) };
    assert_eq!(shown_images(&out).len(), 2);
    assert_eq!(pic_calls(&mut d).len(), 3 + 3);
    d["app"]["base"] = SCREEN.into();
    let out = run(&d, "monitor_toggle", json!({})).unwrap();
    assert_eq!(forgotten(&out).len(), 2, "{out:?}");
    // The view closed by something else: the next event forgets them too.
    let mut d = data_of("pictures");
    pics_on(&mut d, "shop-web:s-shop-main");
    d["app"]["overlay"] = J::Null;
    let info = d["sessions"][0].clone();
    let out = on_event(&Ctx { data: &d }, "session", &info);
    assert_eq!(forgotten(&out).len(), 2);
    assert!(STATE().lock().unwrap().pics.map.is_empty());
}

#[test]
fn more_pictures_than_the_cap_keep_the_newest() {
    let mut d = data_of("basic");
    let n = super::pics::CAP + 4;
    let mut items = vec![];
    for i in 0..n as u64 {
        let p = format!("/tmp/sbxw-pastes/paste-{i}.png");
        put_pic(&mut d, &p, &png_of(8, 8));
        items.push(it(i + 1, "user_prompt", json!({ "text": format!("shot {i}: {p}") })));
    }
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": items }));
    let all = pics_on(&mut d, "billing-api:s-bill-main");
    let asked = pic_calls(&mut d);
    assert_eq!(asked.len(), super::pics::CAP);
    assert_eq!(asked[0], format!("/tmp/sbxw-pastes/paste-{}.png", n - 1), "the newest read first");
    for i in 0..4 {
        assert!(!asked.contains(&format!("/tmp/sbxw-pastes/paste-{i}.png")), "the oldest are not read");
    }
    assert_eq!(shown_images(&all).len(), super::pics::CAP);
    let rows = conv_rows(&d["monitor"]);
    let with: Vec<&J> = rows.iter().filter(|r| r["pics"].is_array()).collect();
    assert_eq!(with.len(), super::pics::CAP);
    assert!(rows.iter().filter(|r| r["t"] == "you").take(4).all(|r| r["pics"].is_null()));
    // Never more than two reads at a time.
    *STATE().lock().unwrap() = Model::default();
    { let a = run(&d, "monitor_open", json!({})).unwrap(); serve(&mut d, a) };
    let a = { let a = run(&d, "monitor_select", json!({ "key": "billing-api:s-bill-main" })).unwrap(); serve(&mut d, a) };
    assert_eq!(a.iter().filter(|x| matches!(x, Action::Call(c) if c.tag.starts_with("pic:"))).count(), super::pics::INFLIGHT);
}

#[test]
fn only_rows_in_the_drawn_window_are_read() {
    let mut d = data_of("basic");
    let mut items = vec![it(1, "user_prompt", json!({ "text": "/tmp/sbxw-pastes/old.png" }))];
    for i in 0..(conv::WINDOW as u64 + 5) {
        items.push(it(i + 2, "assistant_text", json!({ "text": format!("reply {i}") })));
    }
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": items }));
    put_pic(&mut d, "/tmp/sbxw-pastes/old.png", &png_of(8, 8));
    pics_on(&mut d, "billing-api:s-bill-main");
    assert!(pic_calls(&mut d).is_empty(), "above the window: not read");
    // Shown earlier: now it is drawn, and read.
    { let a = run(&d, "monitor_earlier", json!({ "key": "billing-api:s-bill-main" })).unwrap(); serve_all(&mut d, a) };
    assert_eq!(pic_calls(&mut d), ["/tmp/sbxw-pastes/old.png"]);
}

#[test]
fn hostile_text_around_a_path_makes_no_control() {
    let mut d = data_of("basic");
    let p = "/tmp/sbxw-pastes/p.png";
    put_pic(&mut d, p, &png_of(16, 16));
    let text = format!("<button on=\"send\">x</button> {p} ]] }} button{{ on = \"send\" }} \u{202e}{p}\u{202c} [x]({p}) `{p}`");
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": [it(1, "user_prompt", json!({ "text": text }))] }));
    pics_on(&mut d, "billing-api:s-bill-main");
    assert_eq!(pic_calls(&mut d), [p], "the plain path once; the wrapped ones are not paths");
    let n = host().render(&d).unwrap();
    let you = first_you(&d["monitor"]);
    let row = find(&n, &format!("monitor-you-{}", you["id"].as_str().unwrap())).unwrap();
    // The one preview opens its picture; nothing else is a control.
    let c: Vec<String> = controls(row).into_iter().filter(|c| !c.contains("Some(\"zoom\")")).collect();
    assert!(c.is_empty(), "{c:?}");
    let mut all = vec![];
    walk(row, &mut all);
    assert!(all.iter().any(|x| x.text.contains("<button on=\"send\">")), "drawn as its characters");
}

#[test]
fn a_pasted_picture_s_chip_shows_its_thumbnail_until_it_goes() {
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    let out = on_files(&Ctx { data: &d }, Incoming::Png(png_of(300, 200)));
    let shown = shown_images(&out);
    assert_eq!(shown.len(), 1);
    let at = |k: &str| out.iter().position(|a| matches!(a, Action::Image { key, .. } if key == k)).unwrap();
    assert!(at(&shown[0]) < out.iter().position(|a| matches!(a, Action::Set { .. })).unwrap(), "shown before the view names it");
    let v = last_view(&out);
    let chip = v["detail"]["files"][0].clone();
    assert_eq!(chip["img"], shown[0].as_str());
    d["monitor"] = v;
    let n = host().render(&d).unwrap();
    let id = chip["id"].as_u64().unwrap();
    let c = find(&n, &format!("monitor-file-{id}")).unwrap();
    let mut all = vec![];
    walk(c, &mut all);
    assert!(all.iter().any(|x| matches!(x.kind, crate::luau::Kind::Image)), "its thumbnail drawn");
    // Removed: forgotten.
    let out = run(&d, "monitor_attach_remove", json!({ "key": "billing-api:s-bill-main", "id": id })).unwrap();
    assert_eq!(forgotten(&out), [shown[0].clone()]);
    // A file attached by its path: no thumbnail (the feature reads no local path).
    let dir = tmp_dir("thumb");
    let f = file_in(&dir, "shot.png", &png_of(20, 20));
    let out = on_files(&Ctx { data: &d }, Incoming::Files(vec![f]));
    assert!(shown_images(&out).is_empty());
    assert!(last_view(&out)["detail"]["files"][0]["img"].is_null());
    let _ = std::fs::remove_dir_all(&dir);
    // Sent: forgotten with the files.
    let out = on_files(&Ctx { data: &d }, Incoming::Png(png_of(30, 20)));
    let k = shown_images(&out)[0].clone();
    let out = on_answer(&Ctx { data: &d }, &Call::post("/api/chat/push", json!({}), "send").tag("send:billing-api:s-bill-main"), Ok((200, json!({ "ok": true }))));
    assert!(forgotten(&out).contains(&k), "{out:?}");
}

/// The whole window, at three widths: each preview inside the conversation's column.
#[test]
fn previews_stay_inside_the_conversation_at_every_width() {
    use crate::shell::{view as shell_view, App};
    let fx = format!("{}/fixtures/monitor/pictures.json", env!("CARGO_MANIFEST_DIR"));
    let quiet = |rt: &mut rune::Runtime<App>| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
            if rt.state.link_quiet() {
                break;
            }
            assert!(std::time::Instant::now() < end, "the fixture's link never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..8 {
            rt.frame(0.05);
        }
    };
    for (w, h) in [(1284.0, 1400.0), (720.0, 1400.0), (420.0, 1400.0)] {
        let mut a = App::new(crate::shell::Args { fixture: Some(fx.clone()), ..Default::default() });
        // The sidebar hidden: Sessions draws its own list (the case this test is about).
        a.set_sidebar(false);
        let mut rt = rune::Runtime::new(a, shell_view, (w, h), rune::Env::new(true, 1.0));
        quiet(&mut rt);
        let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_open", "args": {} })).unwrap();
        rt.update(|s, _| l.into_iter().for_each(|i| s.run_intent("test", i)));
        quiet(&mut rt);
        let (x, y) = rt.find("monitor-row-shop-web:s-shop-main").expect("shop-web main's row");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        quiet(&mut rt);
        quiet(&mut rt);
        let els = rt.elements();
        let conv = els.iter().find(|e| e.key.as_deref() == Some("monitor-conv-shop-web:s-shop-main")).map(|e| e.rect).unwrap_or_else(|| panic!("{w}: the conversation"));
        let pics: Vec<_> = els.iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("monitor-pics-"))).collect();
        assert_eq!(pics.len(), 1, "{w}: the prompt's previews laid out");
        let r = pics[0].rect;
        assert!(r[0] >= conv[0] - 0.5 && r[0] + r[2] <= conv[0] + conv[2] + 0.5, "{w}: {r:?} inside {conv:?}");
        // Narrow, they wrap: three lines of previews at most for three pictures.
        assert!(r[3] <= 3.0 * 128.0 + 0.5 && r[3] >= 16.0, "{w}: {r:?}");
    }
}


// ---- A sent picture opened large (pics.rs `zoom_*`, picture.luau as the Monitor's) ----

const PIC_SRC: &str = super::PICTURE_SRC;

fn pic_host() -> LuauHost {
    let mut h = LuauHost::new(Limits::default()).unwrap();
    h.load(PICTURE, PIC_SRC).unwrap();
    h
}

fn zoom_calls(d: &mut J) -> Vec<String> {
    let v = d["zoom_calls"].as_array().cloned().unwrap_or_default();
    d["zoom_calls"] = json!([]);
    v.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()
}

/// A path of a big screenshot sent in a prompt of billing-api main.
const BIG: &str = "/tmp/sbxw-pastes/paste-big.png";
const OTHER: &str = "/tmp/sbxw-uploads/4/second.png";

/// billing-api main with two pictures sent, both read for their previews:
/// the data, and the two preview keys (BIG's first).
fn zoomable() -> (J, String, String) {
    let mut d = data_of("basic");
    d["app"]["modal"] = J::Null;
    put_pic(&mut d, BIG, &png_of(2400, 1500));
    put_pic(&mut d, OTHER, &png_of(500, 400));
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": [
        it(1, "user_prompt", json!({ "text": format!("look {BIG} and {OTHER}") })),
        it(2, "assistant_text", json!({ "text": format!("I see {BIG} and /tmp/sbxw-pastes/agent.png") })),
    ] }));
    put_pic(&mut d, "/tmp/sbxw-pastes/agent.png", &png_of(40, 40));
    pics_on(&mut d, "billing-api:s-bill-main");
    pic_calls(&mut d);
    let you = first_you(&d["monitor"]);
    let k = |i: usize| you["pics"][i]["key"].as_str().unwrap().to_string();
    (d.clone(), k(0), k(1))
}

fn zoom(d: &mut J, key: &str) -> Result<Vec<Action>, String> {
    let a = run(d, "monitor_picture", json!({ "key": key }))?;
    Ok(serve_all(d, a))
}

fn opens(acts: &[Action]) -> bool {
    acts.iter().any(|a| matches!(a, Action::OpenModal { screen, .. } if screen == PICTURE))
}

#[test]
fn a_press_on_a_ready_preview_opens_the_dialog_and_reads_the_file_once() {
    let (mut d, big, _) = zoomable();
    let out = zoom(&mut d, &big).unwrap();
    assert!(opens(&out), "{out:?}");
    assert_eq!(zoom_calls(&mut d), [BIG], "the file read once, again, for the dialog");
    assert!(pic_calls(&mut d).is_empty(), "no preview read again");
    // The answer: a large copy, within the Files view's bound, larger than the preview.
    let v = d[PICTURE_UI].clone();
    assert_eq!(v["state"], "ready", "{v}");
    let (w, h) = (v["w"].as_u64().unwrap(), v["h"].as_u64().unwrap());
    assert_eq!((w, h), (super::pics::ZOOM_FIT as u64, 1000), "the Files view's 1600 px");
    let zk = v["key"].as_str().unwrap().to_string();
    assert!(shown_images(&out).contains(&zk));
    assert_eq!(v["name"], "paste-big.png");
    // Drawn: the large image, its size, Close; nothing more.
    let n = pic_host().render(&d).unwrap();
    let mut els = vec![];
    walk(&n, &mut els);
    let imgs: Vec<String> = els.iter().filter(|x| matches!(x.kind, crate::luau::Kind::Image)).map(|x| x.key.clone().unwrap_or_default()).collect();
    assert_eq!(imgs, [zk.clone()]);
    assert!(els.iter().any(|x| x.text == "1600 × 1000 px"));
    assert_eq!(controls(&n).len(), 1, "Close only: {:?}", controls(&n));
    // Redraws and session reports while it shows: nothing read again, nothing forgotten.
    let more = { let a = run(&d, "monitor_refresh", json!({})).unwrap(); serve_all(&mut d, a) };
    let info = d["sessions"][1].clone();
    let ev = on_event(&Ctx { data: &d }, "session", &info);
    let more2 = serve_all(&mut d, ev);
    assert!(zoom_calls(&mut d).is_empty());
    assert!(forgotten(&more).is_empty() && forgotten(&more2).is_empty(), "{more2:?}");
    assert_eq!(STATE().lock().unwrap().pics.zoom.as_ref().map(|z| z.path.clone()).as_deref(), Some(BIG));
}

#[test]
fn while_it_loads_the_small_preview_shows_and_closing_forgets_the_large_one() {
    let (mut d, big, _) = zoomable();
    // Opened, not yet answered: the preview and one line.
    let a = run(&d, "monitor_picture", json!({ "key": big })).unwrap();
    let v = a.iter().find_map(|x| match x {
        Action::Set { key, value } if key == PICTURE_UI => Some(value.clone()),
        _ => None,
    }).unwrap();
    assert_eq!(v["state"], "loading");
    d[PICTURE_UI] = v;
    let n = pic_host().render(&d).unwrap();
    let mut els = vec![];
    walk(&n, &mut els);
    assert!(els.iter().any(|x| matches!(x.kind, crate::luau::Kind::Image) && x.key.as_deref() == Some(big.as_str())), "the small preview");
    assert!(els.iter().any(|x| x.text.starts_with("Loading")));
    serve_all(&mut d, a);
    let zk = d[PICTURE_UI]["key"].as_str().unwrap().to_string();
    // Close: forgotten, the dialog closed, its data gone; the preview stays.
    let out = { let a = run(&d, "monitor_picture_close", json!({})).unwrap(); serve_all(&mut d, a) };
    assert_eq!(forgotten(&out), [zk]);
    assert!(out.iter().any(|a| matches!(a, Action::CloseModal)));
    assert!(d[PICTURE_UI].is_null() && d["app"]["modal"].is_null());
    assert!(STATE().lock().unwrap().pics.zoom.is_none());
    assert!(STATE().lock().unwrap().pics.ready(&big).is_some(), "the preview is kept");
    // A late answer of a closed one shows nothing.
    let mut d2 = d.clone();
    let a = run(&d2, "monitor_picture", json!({ "key": big })).unwrap();
    let call = a.iter().find_map(|x| match x { Action::Call(c) if c.tag.starts_with("zoom:") => Some(c.clone()), _ => None }).unwrap();
    d2["app"]["modal"] = json!({ "screen": PICTURE });
    run(&d2, "monitor_picture_close", json!({})).unwrap();
    let late = on_bytes(&Ctx { data: &d2 }, &call, Ok((200, png_of(800, 600), "image/png".into())));
    assert!(shown_images(&late).is_empty(), "{late:?}");
}

/// Every way the picture dialog closes forgets its picture: Escape (at the
/// feature's next call), a second picture, another session, the view left,
/// the view closed by something else. Each case starts from `zoomable()`
/// (the Monitor's state reset).
#[test]
fn every_way_the_picture_closes_forgets_it() {
    // Escape.
    let (mut d, big, _) = zoomable();
    zoom(&mut d, &big).unwrap();
    let zk = d[PICTURE_UI]["key"].as_str().unwrap().to_string();
    // The core closed it (Escape): nothing told the feature; its next call forgets.
    d["app"]["modal"] = J::Null;
    d["app"]["covered"] = false.into();
    let info = d["sessions"][1].clone();
    let out = on_event(&Ctx { data: &d }, "session", &info);
    assert_eq!(forgotten(&out), [zk], "escape: forgotten at the next call");
    assert!(out.iter().any(|a| matches!(a, Action::Set { key, value } if key == PICTURE_UI && value.is_null())), "escape: the dialog's data cleared");
    assert!(!out.iter().any(|a| matches!(a, Action::CloseModal)), "escape: nothing else of the core's to close");
    assert!(STATE().lock().unwrap().pics.zoom.is_none(), "escape: no picture held");
    // A second picture.
    let (mut d, big, other) = zoomable();
    zoom(&mut d, &big).unwrap();
    let first = d[PICTURE_UI]["key"].as_str().unwrap().to_string();
    // Under its own dialog the other preview cannot be pressed: refused, nothing read.
    let e = run(&d, "monitor_picture", json!({ "key": other })).unwrap_err();
    assert!(e.starts_with("Not opened"), "second: refused under the dialog: {e}");
    // Closed by Escape, then the second opened: the first forgotten, the second read.
    d["app"]["modal"] = J::Null;
    d["app"]["covered"] = false.into();
    let out = zoom(&mut d, &other).unwrap();
    assert_eq!(forgotten(&out), [first], "second: the first forgotten");
    assert_eq!(zoom_calls(&mut d), [BIG, OTHER], "second: each read once");
    assert_eq!(d[PICTURE_UI]["name"], "second.png", "second: the second shown");
    assert_eq!((d[PICTURE_UI]["w"].as_u64(), d[PICTURE_UI]["h"].as_u64()), (Some(500), Some(400)), "second: never larger than its own pixels");
    // Both still loading at once never happens: the first's read no longer counts.
    let held = STATE().lock().unwrap().pics.zoom.as_ref().map(|z| z.path.clone());
    assert_eq!(held.as_deref(), Some(OTHER), "second: only the second held");
    // Another session.
    let (mut d, big, _) = zoomable();
    zoom(&mut d, &big).unwrap();
    let zk = d[PICTURE_UI]["key"].as_str().unwrap().to_string();
    let out = { let a = run(&d, "monitor_select", json!({ "key": "shop-web:s-shop-main" })).unwrap(); serve_all(&mut d, a) };
    assert!(forgotten(&out).contains(&zk), "another session: forgotten {out:?}");
    assert!(out.iter().any(|a| matches!(a, Action::CloseModal)), "another session: closed");
    assert!(d[PICTURE_UI].is_null() && d["app"]["modal"].is_null(), "another session: nothing left");
    // The view left: forgotten and closed too.
    let (mut d, big, _) = zoomable();
    zoom(&mut d, &big).unwrap();
    let zk = d[PICTURE_UI]["key"].as_str().unwrap().to_string();
    d["app"]["base"] = SCREEN.into();
    let out = run(&d, "monitor_toggle", json!({})).unwrap();
    assert!(forgotten(&out).contains(&zk), "view left: forgotten {out:?}");
    assert!(out.iter().any(|a| matches!(a, Action::CloseModal)), "view left: closed");
    // The view closed by something else: the next event.
    let (mut d, big, _) = zoomable();
    zoom(&mut d, &big).unwrap();
    let zk = d[PICTURE_UI]["key"].as_str().unwrap().to_string();
    d["app"]["overlay"] = J::Null;
    let info = d["sessions"][0].clone();
    let out = on_event(&Ctx { data: &d }, "session", &info);
    assert!(forgotten(&out).contains(&zk), "view closed elsewhere: forgotten {out:?}");
    assert!(STATE().lock().unwrap().pics.zoom.is_none(), "view closed elsewhere: no picture held");
}

#[test]
fn a_key_not_in_the_map_or_an_agent_s_path_opens_nothing() {
    let (d, big, _) = zoomable();
    let agent = "/tmp/sbxw-pastes/agent.png";
    for key in [agent, BIG, "monitor-pic-999", "monitor-zoom-1", "", "../x", &format!("{big} ")] {
        let r = run(&d, "monitor_picture", json!({ "key": key }));
        let out = r.as_ref().map(|v| v.clone()).unwrap_or_default();
        assert!(r.is_err(), "{key:?}: refused");
        assert!(!opens(&out) && !out.iter().any(|a| matches!(a, Action::Call(c) if c.tag.starts_with("zoom:"))), "{key:?}");
    }
    // A gone paste's muted line has no key at all; a GIF neither.
    let mut d2 = data_of("pictures");
    pics_on(&mut d2, "shop-web:s-shop-main");
    let you = first_you(&d2["monitor"]);
    assert!(you["pics"][2]["key"].is_null() && you["pics"][2]["note"].is_string());
    // Gated as every other intent: a proposal waiting.
    let mut d3 = d.clone();
    d3["jarvis"]["pending"] = json!([{ "id": 1 }]);
    assert!(run(&d3, "monitor_picture", json!({ "key": big })).is_err());
    let mut d4 = d.clone();
    d4["app"]["covered"] = true.into();
    assert!(run(&d4, "monitor_picture", json!({ "key": big })).is_err(), "the core's dialog, another modal, the palette");
    assert!(STATE().lock().unwrap().pics.zoom.is_none());
}

#[test]
fn a_failed_read_shows_its_muted_line_never_a_notice() {
    for (answer, line) in [
        (json!([404, "{\"error\":\"no such file\"}"]), super::pics::GONE),
        (json!([404, "{\"error\":\"too large to open here\"}"]), super::pics::TOO_LARGE),
        (json!([200, "not a png"]), super::pics::UNREADABLE),
    ] {
        let (mut d, big, _) = zoomable();
        d["pic_answers"][BIG] = answer;
        let out = zoom(&mut d, &big).unwrap();
        assert_eq!(d[PICTURE_UI]["state"], "note");
        assert_eq!(d[PICTURE_UI]["note"], line);
        assert!(!out.iter().any(|a| matches!(a, Action::Notice { .. })), "{out:?}");
        assert!(shown_images(&out).is_empty());
        let n = pic_host().render(&d).unwrap();
        let mut els = vec![];
        walk(&n, &mut els);
        assert!(els.iter().any(|x| x.text == line));
        assert!(!els.iter().any(|x| matches!(x.kind, crate::luau::Kind::Image)));
    }
}

#[test]
fn hostile_text_in_the_file_name_makes_no_control() {
    let mut d = data_of("basic");
    let name = format!("button{{on=\"send\"}}<b>]]{}.png", "x".repeat(150));
    let p = format!("/tmp/sbxw-pastes/{name}");
    assert!(super::pics::picture_path(&p).is_some());
    put_pic(&mut d, &p, &png_of(30, 20));
    put_log(&mut d, "billing-api", "s-bill-main", json!({ "items": [it(1, "user_prompt", json!({ "text": format!("see {p}") }))] }));
    pics_on(&mut d, "billing-api:s-bill-main");
    let key = first_you(&d["monitor"])["pics"][0]["key"].as_str().unwrap().to_string();
    zoom(&mut d, &key).unwrap();
    let shown = d[PICTURE_UI]["name"].as_str().unwrap().to_string();
    assert!(shown.chars().count() < name.chars().count() && shown.contains('\u{2026}'), "cut: {shown}");
    let n = pic_host().render(&d).unwrap();
    assert_eq!(controls(&n).len(), 1, "Close only: {:?}", controls(&n));
    let mut els = vec![];
    walk(&n, &mut els);
    assert!(els.iter().any(|x| x.text == shown), "drawn as its characters");
    // A name with control or invisible characters is no path at all (never read).
    for bad in ["a\u{7}b.png", "a\u{202e}gnp.png", "a\u{200b}.png"] {
        assert!(super::pics::picture_path(&format!("/tmp/sbxw-pastes/{bad}")).is_none(), "{bad:?}");
    }
}

/// Through the App, the `pictures` fixture with a big screenshot: a press
/// on the preview opens the dialog (no text selected), the picture fitted
/// inside the window at a wide, a narrow, a short and a tall size; Escape closes it;
/// a drag across the prompt over the previews still selects the texts.
#[test]
fn the_dialog_opens_on_a_press_stays_inside_the_window_and_escape_closes_it() {
    use crate::shell::{view as shell_view, App};
    use rune::{Key, KeyEvent};
    let mut fx = fixture("pictures");
    let p = "/tmp/sbxw-pastes/paste-1763461690000.png";
    fx["daemon"]["files_content"][p] = json!({ "$raw_hex": hex(&png_of(2400, 1500)), "$type": "image/png" });
    let path = crate::test_support::TempPath::named(&format!("sbxw-sessions-zoom-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string(&fx).unwrap()).unwrap();
    let quiet = |rt: &mut rune::Runtime<App>| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
            if rt.state.link_quiet() {
                break;
            }
            assert!(std::time::Instant::now() < end, "the fixture's link never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..8 {
            rt.frame(0.05);
        }
    };
    let tap = |rt: &mut rune::Runtime<App>, (x, y): (f32, f32)| {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    };
    let rect = |rt: &rune::Runtime<App>, k: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k) && !e.exiting).map(|e| e.rect);
    for (w, h) in [(1284.0, 816.0), (420.0, 700.0), (1284.0, 420.0), (1284.0, 1400.0)] {
        let mut a = App::new(crate::shell::Args { fixture: Some(path.to_string_lossy().into()), ..Default::default() });
        // The sidebar hidden: Sessions draws its own list (the case this test is about).
        a.set_sidebar(false);
        let mut rt = rune::Runtime::new(a, shell_view, (w, h), rune::Env::new(true, 1.0));
        rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
        rt.set_system_reduced_motion(true);
        quiet(&mut rt);
        let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_open", "args": {} })).unwrap();
        rt.update(|s, _| l.into_iter().for_each(|i| s.run_intent("test", i)));
        quiet(&mut rt);
        let (x, y) = rt.find("monitor-row-shop-web:s-shop-main").expect("shop-web main's row");
        tap(&mut rt, (x, y));
        quiet(&mut rt);
        quiet(&mut rt);
        let you = conv_rows(&rt.state.feats.data["monitor"]).into_iter().find(|r| r["t"] == "you").unwrap();
        let id = you["id"].as_str().unwrap().to_string();
        let k = format!("monitor-pic-{id}-1");
        let pr = rect(&rt, &k).unwrap_or_else(|| panic!("{w}x{h}: the preview"));
        // Scroll it into view when the window is short.
        rt.update(|_, tx| tx.scroll_into_view(k.as_str()));
        quiet(&mut rt);
        let pr = rect(&rt, &k).unwrap_or(pr);
        tap(&mut rt, (pr[0] + pr[2] / 2.0, pr[1] + pr[3] / 2.0));
        quiet(&mut rt);
        quiet(&mut rt);
        assert_eq!(rt.state.feats.modal.as_ref().map(|m| m.0.as_str()), Some(PICTURE), "{w}x{h}: the press opened it");
        assert!(rt.elements().into_iter().filter_map(|e| e.selected).all(|s| s.is_empty()), "{w}x{h}: a press selects nothing");
        let m = rect(&rt, "modal").expect("the card");
        let frame = rect(&rt, "monitor-picture-frame").unwrap();
        let foot = rect(&rt, "monitor-picture-foot").unwrap();
        let close = rt.find("monitor-picture-close").expect("Close");
        let inside = |r: [f32; 4], o: [f32; 4]| r[0] >= o[0] - 0.5 && r[1] >= o[1] - 0.5 && r[0] + r[2] <= o[0] + o[2] + 0.5 && r[1] + r[3] <= o[1] + o[3] + 0.5;
        let win = [0.0, 0.0, w, h];
        assert!(inside(m, win), "{w}x{h}: card {m:?}");
        for r in [frame, foot] {
            assert!(inside(r, m), "{w}x{h}: {r:?} inside the card {m:?}");
        }
        assert!(close.0 < w && close.1 < h && close.1 > m[1], "{w}x{h}: Close at {close:?}");
        // The picture: drawn under its key, inside the card, at most its pixels.
        let zk = rt.state.feats.data[PICTURE_UI]["key"].as_str().map(str::to_string).unwrap_or_else(|| panic!("{w}x{h}: the large copy read: {}", rt.state.feats.data[PICTURE_UI]));
        let ir = rect(&rt, &zk).unwrap_or(frame);
        assert!(inside(ir, m), "{w}x{h}: picture {ir:?} inside {m:?}");
        assert!(ir[2] <= 1600.5 && ir[3] <= 1000.5 && ir[2] > 100.0, "{w}x{h}: {ir:?}");
        // Escape closes it; the next call of the feature forgets the large copy.
        rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.feats.modal.is_none(), "{w}x{h}: Escape closed it");
        assert_eq!(rt.state.feats.overlay.as_ref().map(|o| o.0.as_str()).or(rt.state.feats.base.as_deref()), Some(SCREEN), "Sessions stays");
        let l = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_refresh", "args": {} })).unwrap();
        rt.update(|s, _| l.into_iter().for_each(|i| s.run_intent("test", i)));
        quiet(&mut rt);
        assert!(crate::picture::shown(&zk).is_none(), "{w}x{h}: forgotten");
        assert!(rt.state.feats.data[PICTURE_UI].is_null());
        // Tall enough for the whole prompt to show under the header.
        if (w, h) != (1284.0, 1400.0) {
            continue;
        }
        // A drag from the prompt's text, over the previews, into the reply: the texts selected, nothing opened.
        let body = rect(&rt, &format!("monitor-body-you-{id}")).unwrap();
        let reply = conv_rows(&rt.state.feats.data["monitor"]).into_iter().find(|r| r["t"] == "claude").unwrap();
        let cl = rect(&rt, &format!("monitor-body-claude-{}", reply["id"].as_str().unwrap())).unwrap();
        let pr = rect(&rt, &k).unwrap();
        // On the prompt's last line of text, just above its previews (its top may be scrolled away).
        // The bubble's text starts 16 pt in.
        let (x0, y0) = (body[0] + 17.0, pr[1] - 16.0);
        assert!(y0 > body[1] + 12.0, "{body:?} {pr:?}");
        rt.pointer_move(x0, y0);
        rt.pointer_down(x0, y0);
        rt.frame(1.0 / 60.0);
        for (x, y) in [(pr[0] + 10.0, pr[1] + 10.0), (pr[0] + pr[2] / 2.0, pr[1] + pr[3] / 2.0), (cl[0] + 40.0, cl[1] + 14.0), (cl[0] + cl[2] - 13.0, cl[1] + cl[3] - 14.0)] {
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(cl[0] + cl[2] - 13.0, cl[1] + cl[3] - 14.0);
        rt.frame(1.0 / 60.0);
        quiet(&mut rt);
        assert!(rt.state.feats.modal.is_none(), "a drag opens nothing");
        let sel: Vec<String> = rt.elements().into_iter().filter_map(|e| e.selected).filter(|s| !s.is_empty()).collect();
        assert!(sel.len() >= 2, "the prompt and the reply hold the selection: {sel:?}");
    }
}

// ---- Words alone, sent at once (`monitor_say`, risk Press) ----

/// The Rust of a `monitor_say` (its origin already checked by the core):
/// the masking, then one push; `None` when it was refused.
fn say_flow(d: &J, key: &str, text: &str) -> Result<(Vec<Action>, Vec<Action>, Vec<Action>), String> {
    let a = run(d, "monitor_say", json!({ "key": key, "text": text }))?;
    let mask = match a.as_slice() {
        [Action::Call(c)] => c.clone(),
        other => panic!("one call, no dialog: {other:?}"),
    };
    assert_eq!(mask.path, "/api/voice/anonymise");
    let b = on_answer(&Ctx { data: d }, &mask, Ok((200, json!({ "ok": true, "text": text.replace("Jeanne Martin", "Personne A"), "masked": 1 }))));
    let c = b.iter().find_map(|x| match x {
        Action::Call(c) => Some(c.clone()),
        _ => None,
    });
    let done = match &c {
        Some(c) => on_answer(&Ctx { data: d }, c, Ok((200, json!({ "ok": true })))),
        None => vec![],
    };
    Ok((a, b, done))
}

#[test]
fn words_alone_post_once_with_no_dialog_masked_first() {
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    let (a, b, done) = say_flow(&d, "billing-api:s-bill-main", "Ask Jeanne Martin about it").unwrap();
    assert!(!a.iter().any(|x| matches!(x, Action::Confirm(_) | Action::Prepare(_))), "no dialog");
    let pushes: Vec<&Call> = b.iter().filter_map(|x| match x {
        Action::Call(c) => Some(c),
        _ => None,
    }).collect();
    assert_eq!(pushes.len(), 1, "one push");
    assert_eq!(pushes[0].path, "/api/chat/push");
    assert_eq!(pushes[0].body, json!({ "text": "Ask Personne A about it", "name": "billing-api" }), "the dialog's own body, the masked words");
    assert!(done.iter().any(|x| matches!(x, Action::Notice { error: false, .. })));
    assert_eq!(STATE().lock().unwrap().sent["billing-api:s-bill-main"], 1, "the composer empties");
    assert!(STATE().lock().unwrap().saying.is_empty());
    // A thread's words go to the thread.
    shown_on(&mut d, "shop-web::tax-rules");
    let (_, b, _) = say_flow(&d, "shop-web::tax-rules", "Go on").unwrap();
    assert!(b.iter().any(|x| matches!(x, Action::Call(c) if c.body == json!({ "text": "Go on", "name": "shop-web", "thread": "tax-rules" }))));
}

#[test]
fn every_gate_still_refuses_words_alone() {
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    let say = |d: &J, key: &str, text: &str| run(d, "monitor_say", json!({ "key": key, "text": text }));
    // Nothing to send.
    for t in ["", "  ", "\n\t "] {
        assert!(say(&d, "billing-api:s-bill-main", t).is_err(), "{t:?}");
    }
    // Something over the view; a Jarvis proposal waiting.
    let mut covered = d.clone();
    covered["app"]["covered"] = true.into();
    assert!(say(&covered, "billing-api:s-bill-main", "x").unwrap_err().starts_with("Not sent"));
    let mut prop = d.clone();
    prop["jarvis"]["pending"] = json!([{ "id": "p1" }]);
    assert!(say(&prop, "billing-api:s-bill-main", "x").unwrap_err().contains("Jarvis"));
    // Not the session shown.
    assert!(say(&d, "docs-site:s-docs-main", "x").unwrap_err().contains("not the one shown"));
    // A session waiting on a menu (shown).
    shown_on(&mut d, "shop-web:s-shop-main");
    assert!(say(&d, "shop-web:s-shop-main", "1").unwrap_err().contains("answer that first"));
    // Files attached: the dialog's path only.
    shown_on(&mut d, "billing-api:s-bill-main");
    on_files(&Ctx { data: &d }, Incoming::Png(png_of(4, 4)));
    assert!(say(&d, "billing-api:s-bill-main", "x").unwrap_err().contains("dialog"));
    assert!(STATE().lock().unwrap().saying.is_empty(), "nothing on its way");
}

#[test]
fn a_failed_masking_or_push_keeps_the_words_and_never_shows_them() {
    let marker = "MARKER-91c words";
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    let a = run(&d, "monitor_say", json!({ "key": "billing-api:s-bill-main", "text": marker })).unwrap();
    let Action::Call(mask) = &a[0] else { panic!() };
    // A second press while the first is on its way: refused, nothing sent twice.
    assert!(run(&d, "monitor_say", json!({ "key": "billing-api:s-bill-main", "text": marker })).unwrap_err().contains("on its way"));
    let out = on_answer(&Ctx { data: &d }, mask, Ok((200, json!({ "ok": false, "error": "the model is not loaded" }))));
    let errs: Vec<String> = out.iter().filter_map(|x| match x {
        Action::Notice { text, error: true, .. } => Some(text.clone()),
        _ => None,
    }).collect();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("still in the box") && !errs[0].contains("MARKER"), "{}", errs[0]);
    assert!(!out.iter().any(|x| matches!(x, Action::Call(_))), "nothing pushed");
    assert!(STATE().lock().unwrap().sent.get("billing-api:s-bill-main").is_none(), "the box keeps the words");
    // The push fails: the words stay, said so, never shown.
    let a = run(&d, "monitor_say", json!({ "key": "billing-api:s-bill-main", "text": marker })).unwrap();
    let Action::Call(mask) = &a[0] else { panic!() };
    let b = on_answer(&Ctx { data: &d }, mask, Ok((200, json!({ "ok": true, "text": marker }))));
    let push = b.iter().find_map(|x| match x {
        Action::Call(c) => Some(c.clone()),
        _ => None,
    }).unwrap();
    assert!(!push.what.contains("MARKER"));
    let out = on_answer(&Ctx { data: &d }, &push, Ok((500, json!({ "ok": false, "error": "no such session" }))));
    let e = out.iter().find_map(|x| match x {
        Action::Notice { text, error: true, .. } => Some(text.clone()),
        _ => None,
    }).unwrap();
    assert!(e.contains("still in the box") && !e.contains("MARKER"), "{e}");
    assert!(STATE().lock().unwrap().saying.is_empty());
    // The intent log: names only.
    let a = Asked { name: "monitor_say", args: json!({ "key": "billing-api:s-bill-main", "text": marker }).as_object().cloned().unwrap() };
    assert_eq!(crate::shell::intent_log_line("monitor", &crate::intent::Intent::Feature(a)), "intent from monitor: monitor_say(key, text)");
    // A mask answer no press asked for pushes nothing.
    let stray = Call::post("/api/voice/anonymise", json!({}), "x").tag("say:999");
    assert!(on_answer(&Ctx { data: &d }, &stray, Ok((200, json!({ "ok": true, "text": "injected" })))).is_empty());
}

#[test]
fn with_a_file_the_send_press_is_still_the_dialog() {
    let mut d = data_of("basic");
    opened(&mut d);
    shown_on(&mut d, "billing-api:s-bill-main");
    let out = on_files(&Ctx { data: &d }, Incoming::Png(png_of(4, 4)));
    d["monitor"] = last_view(&out);
    let h = host();
    let ta = find(&h.render(&d).unwrap(), "monitor-compose").unwrap().clone();
    h.act("typed", &ta.arg, &"Look".into()).unwrap();
    let n = h.render(&d).unwrap();
    let b = find(&n, "monitor-send").unwrap().clone();
    assert_eq!(b.text, "Send…", "the dialog's label");
    let it = h.act("send", &b.arg, &J::Null).unwrap();
    assert_eq!(it["name"], "monitor_send");
    let it2 = h.act("submit", &ta.arg, &"Look".into()).unwrap();
    assert_eq!(it2["name"], "monitor_send", "Enter too");
    let a = admit(Risk::Approval("x"), "monitor_send", run(&d, "monitor_send", it["args"].clone()).unwrap()).expect("only the core's dialog");
    assert!(matches!(a.as_slice(), [Action::Prepare(_)]));
}

/// Through the App: the core refuses `monitor_say` from every origin but
/// the Sessions screen's own press, before any feature code runs; Enter
/// in the composer with words posts once; typing posts nothing.
#[test]
fn words_alone_go_only_from_the_person_s_press_through_the_app() {
    use crate::shell::{view as shell_view, App};
    use rune::{Key, KeyEvent};
    let fx = format!("{}/fixtures/monitor/basic.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(crate::shell::Args { fixture: Some(fx), ..Default::default() });
    // The sidebar hidden: Sessions draws its own list (the case this test is about).
    a.set_sidebar(false);
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    rt.frame(0.0);
    let settle = |rt: &mut rune::Runtime<App>| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
            if rt.state.link_quiet() {
                break;
            }
            assert!(std::time::Instant::now() < end, "the link never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..4 {
            rt.frame(0.05);
        }
    };
    let tap = |rt: &mut rune::Runtime<App>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} drawn"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    };
    let key = "billing-api:s-bill-main";
    let sent = || STATE().lock().unwrap().sent.get(key).copied().unwrap_or(0);
    settle(&mut rt);
    tap(&mut rt, "top-view-gui");
    settle(&mut rt);
    tap(&mut rt, &format!("monitor-row-{key}"));
    settle(&mut rt);
    // Refused origins: a feature's chain, a notice's follow-up, the palette
    // (and its shortcuts), another screen, the composer's per-keystroke action.
    let say = crate::intent::parse(&json!({ "kind": "intent", "name": "monitor_say", "args": { "key": key, "text": "from elsewhere" } })).unwrap();
    for from in ["feature:relay", "feature:monitor", "notice", "palette", "keys", "files", "jarvis"] {
        rt.update(|s, _| {
            s.notice = None;
            crate::screen::Host::intents(s, from, say.clone());
        });
        settle(&mut rt);
        let n = rt.state.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        assert!(n.contains("runs only from your own press"), "{from}: {n:?}");
        assert!(STATE().lock().unwrap().saying.is_empty(), "{from}: the feature's code never ran");
        assert!(rt.state.feats.dialog.is_none());
        assert_eq!(sent(), 0, "{from}");
    }
    rt.update(|s, _| {
        s.notice = None;
        s.screens.iter_mut().find(|x| x.name == "monitor").unwrap().ui.editing = true;
        crate::screen::Host::intents(s, "monitor", say.clone());
        s.screens.iter_mut().find(|x| x.name == "monitor").unwrap().ui.editing = false;
    });
    settle(&mut rt);
    assert!(rt.state.notice.as_ref().is_some_and(|n| n.0.contains("runs only from your own press")), "while an input's action runs");
    assert_eq!(sent(), 0);
    // Typing posts nothing.
    rt.update(|_, tx| tx.focus("monitor-compose", false));
    for c in "Ship it".chars() {
        rt.key(KeyEvent { key: Key::Text(c.to_string()), mods: rune::Mods::default() });
        rt.frame(0.02);
    }
    rt.key(KeyEvent { key: Key::Enter, mods: rune::Mods { shift: true, ..Default::default() } });
    rt.key(KeyEvent { key: Key::Text("2".into()), mods: rune::Mods::default() });
    settle(&mut rt);
    assert_eq!(sent(), 0, "typing sends nothing, Shift+Enter neither");
    // Enter: once, no dialog; the box empties.
    rt.key(KeyEvent { key: Key::Enter, mods: rune::Mods::default() });
    settle(&mut rt);
    settle(&mut rt);
    assert!(rt.state.feats.dialog.is_none(), "no dialog for words alone");
    assert_eq!(sent(), 1, "posted once: {:?}", rt.state.notice);
    let typed = rt.state.screens.iter().find(|x| x.name == "monitor").and_then(|sc| sc.ui.edits.get("monitor-compose").map(|e| e.0.text.clone()));
    assert_eq!(typed.as_deref().unwrap_or(""), "", "the box is empty");
}

// ---- Selecting and copying the conversation's text ----

#[test]
fn the_selection_props_parse_and_the_core_selects_text_but_never_a_press_or_a_secret() {
    let mut h = LuauHost::new(Limits::default()).unwrap();
    h.load("t", "return { render = function(s, d) return column{ key = 'g', selection_group = true, text{ 'a', key = 'a', selectable = true }, markdown{ 'b', key = 'b', selectable = true }, text{ 'c', key = 'c' }, text{ 'd', key = 'd', selectable = false }, row{ key = 'r' } } end }").unwrap();
    let n = h.render(&json!({})).unwrap();
    assert!(find(&n, "g").unwrap().style.selection_group);
    assert!(find(&n, "a").unwrap().style.selectable == Some(true) && find(&n, "b").unwrap().style.selectable == Some(true));
    assert!(find(&n, "c").unwrap().style.selectable.is_none(), "unset: the core's default");
    assert_eq!(find(&n, "d").unwrap().style.selectable, Some(false), "the opt-out");
    assert!(!find(&n, "r").unwrap().style.selection_group, "off by default");
    // An input (secure or not) takes no `selectable`: the screen's error, nothing drawn.
    let mut h = LuauHost::new(Limits::default()).unwrap();
    h.load("t", "return { render = function(s, d) return input{ id = 'pw', secure = true, selectable = true } end }").unwrap();
    assert!(h.render(&json!({})).is_err());
    // Sessions: the conversation's texts are selectable, its controls and the composer are not.
    let (d, _) = on_session("billing-api:s-bill-main");
    let n = host().render(&d).unwrap();
    let mut all = vec![];
    walk(&n, &mut all);
    assert!(all.iter().any(|x| x.style.selection_group && x.children.iter().any(|c| c.key.as_deref().is_some_and(|k| k.starts_with("monitor-you-")))), "one selection across the rows");
    for x in &all {
        if x.style.selectable == Some(true) {
            assert!(matches!(x.kind, crate::luau::Kind::Text | crate::luau::Kind::Markdown), "{:?}", x.kind);
        }
    }
    let sel_in = |key: &str| {
        let mut v = vec![];
        walk(find(&n, key).unwrap_or_else(|| panic!("{key}")), &mut v);
        v.iter().any(|x| x.style.selectable == Some(true))
    };
    assert!(!sel_in("monitor-list-col"), "the session list is not");
    assert!(!sel_in("monitor-send") && !sel_in("monitor-compose"), "nor the composer");
    let you = first_you(&d["monitor"]);
    assert!(sel_in(&format!("monitor-you-{}", you["id"].as_str().unwrap())));
    core_selects_text_but_never_a_press_or_a_secret();
}

/// The core's default, drawn: a screen's texts are selectable, one
/// selection across the screen; a pressable row's text and a button are not
/// (the press works as before); `selectable = false` opts out and `true`
/// opts in inside a row; a secure field's value is never selected nor
/// copied, by a drag over the whole screen, Cmd+A or the field's own
/// selection; a masked value copies as drawn; the chrome selects nothing.
fn core_selects_text_but_never_a_press_or_a_secret() {
    use crate::screen::{Host, ScreenState};
    use rune::{Key, KeyEvent};
    const SRC: &str = r#"return { render = function(s, d) return column{ key = 'g', gap = 8, w = 400,
  text{ 'Plain words to copy', key = 'p1' },
  markdown{ 'First paragraph here\n\nSecond paragraph here', key = 'md' },
  row{ key = 'r', on = 'go', text{ 'A row label', key = 'rl' } },
  row{ key = 'r2', on = 'go', text{ 'Opted in inside', key = 'rin', selectable = true } },
  button{ 'Press me', key = 'b', on = 'go' },
  text{ 'Not this one', key = 'off', selectable = false },
  input{ id = 'pw', secure = true, value = 'sk-TOPSECRET' },
  text{ 'Token: ' .. string.rep('•', 8), key = 'mask' },
  row{ w = 120, text{ '/a/very/long/path/that/does/not/fit/in/the/row.txt', key = 'cut', truncate = true, grow = 1 } },
} end, actions = { go = function() return intent('close_modal') end } }"#;
    struct W {
        sc: ScreenState,
        pressed: usize,
    }
    impl Host for W {
        fn screen(&mut self, _: &str) -> &mut ScreenState {
            &mut self.sc
        }
        fn intents(&mut self, _: &str, l: Vec<crate::intent::Intent>) {
            self.pressed += l.len();
        }
    }
    fn view(w: &W, _: &mut rune::Cx<W>) -> rune::El {
        crate::screen::view::<W>(&w.sc)
    }
    let dir = crate::test_support::TempPath::named(&format!("sbxw-select-core-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let window = |name: &str| {
        std::fs::write(dir.join(format!("{name}.luau")), SRC).unwrap();
        let sc = ScreenState::new(name, &dir, json!({}));
        assert!(sc.error.is_none(), "{:?}", sc.error);
        let mut rt = rune::Runtime::new(W { sc, pressed: 0 }, view, (600.0, 600.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    };
    let rect = |rt: &rune::Runtime<W>, k: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k) && !e.exiting).map(|e| e.rect).unwrap_or_else(|| panic!("{k}"));
    let ibeam = |rt: &mut rune::Runtime<W>, k: &str| {
        let r = rect(rt, k);
        rt.pointer_move(r[0] + 3.0, r[1] + r[3] * 0.5);
        rt.frame(0.0);
        rt.cursor() == rune::Cursor::Text
    };
    let tap = |rt: &mut rune::Runtime<W>, (x, y): (f32, f32), n: usize| {
        for _ in 0..n {
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(1.0 / 60.0);
    };
    let drag = |rt: &mut rune::Runtime<W>, (x0, y0): (f32, f32), (x1, y1): (f32, f32)| {
        rt.pointer_move(x0, y0);
        rt.pointer_down(x0, y0);
        rt.frame(1.0 / 60.0);
        for k in 1..=8 {
            let f = k as f32 / 8.0;
            rt.pointer_move(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(x1, y1);
        rt.frame(1.0 / 60.0);
    };
    let cmd = |rt: &mut rune::Runtime<W>, c: char| {
        rt.key(KeyEvent { key: Key::Command(c), mods: rune::Mods { cmd: true, ..Default::default() } });
        rt.frame(1.0 / 60.0);
    };
    let mut rt = window("x");
    let clip = rune::clipboard::memory();
    rt.use_clipboard(&clip);
    for k in ["p1", "md-b0", "md-b1", "mask", "cut", "rin"] {
        assert!(ibeam(&mut rt, k), "{k}: selectable by default");
    }
    for k in ["rl", "b", "off"] {
        assert!(!ibeam(&mut rt, k), "{k}: not selectable");
    }
    // A press on a row's text presses the row, as before.
    let r = rect(&rt, "rl");
    tap(&mut rt, (r[0] + 3.0, r[1] + r[3] * 0.5), 1);
    assert_eq!(rt.state.pressed, 1, "the row's press");
    // One selection across the screen: from the first text into the markdown's second paragraph.
    let (a, b) = (rect(&rt, "p1"), rect(&rt, "md-b1"));
    drag(&mut rt, (a[0] + 1.0, a[1] + a[3] * 0.5), (b[0] + b[2] - 1.0, b[1] + b[3] * 0.5));
    let got = rt.selected_text().unwrap_or_default();
    assert!(got.starts_with("Plain words to copy") && got.contains("First paragraph here") && got.contains("Second paragraph"), "{got:?}");
    assert_eq!(rt.state.pressed, 1, "a drag presses nothing");
    cmd(&mut rt, 'c');
    assert_eq!(clip.text().map(|t| t.to_string()).as_deref(), Some(got.as_str()), "Cmd+C copies it");
    // The whole screen, by a drag and by Cmd+A after a click: never the secret, the mask as drawn.
    let g = rect(&rt, "g");
    drag(&mut rt, (g[0] + 1.0, g[1] + 1.0), (g[0] + g[2] - 1.0, g[1] + g[3] - 1.0));
    let all = rt.selected_text().unwrap_or_default();
    assert!(!all.contains("TOPSECRET"), "{all:?}");
    tap(&mut rt, (a[0] + 3.0, a[1] + a[3] * 0.5), 1);
    cmd(&mut rt, 'a');
    let all = rt.selected_text().unwrap_or_default();
    assert!(all.contains("Plain words") && all.contains("Token: ••••••••") && !all.contains("TOPSECRET"), "{all:?}");
    assert!(!all.contains("A row label") && !all.contains("Not this one") && !all.contains("Press me"), "{all:?}");
    cmd(&mut rt, 'c');
    let copied = clip.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(copied.contains("Token: ••••••••") && !copied.contains("TOPSECRET"), "{copied:?}");
    // A truncated text: a triple click selects it; Cmd+C copies the whole string, not the part drawn.
    let cut = rect(&rt, "cut");
    tap(&mut rt, (cut[0] + 3.0, cut[1] + cut[3] * 0.5), 3);
    cmd(&mut rt, 'c');
    let copied = clip.text().map(|t| t.to_string()).unwrap_or_default();
    assert_eq!(copied, "/a/very/long/path/that/does/not/fit/in/the/row.txt", "a cut text copies whole");
    // The secure field: its own Cmd+A and Cmd+C copy nothing of it.
    let pw = rt.elements().into_iter().find(|e| e.caret.is_some() || (e.role == "textbox" || e.role == "text_input")).map(|e| e.rect);
    let pw = pw.unwrap_or_else(|| panic!("the secure field: {:?}", rt.elements().iter().map(|e| (e.key.clone(), e.role)).collect::<Vec<_>>()));
    tap(&mut rt, (pw[0] + 5.0, pw[1] + pw[3] * 0.5), 1);
    cmd(&mut rt, 'a');
    cmd(&mut rt, 'c');
    assert!(!clip.text().map(|t| t.to_string()).unwrap_or_default().contains("TOPSECRET"), "a secure field copies nothing");
    assert!(!rt.selected_text().unwrap_or_default().contains("TOPSECRET"));
    // The chrome: nothing selectable by default.
    let mut rt = window("topbar");
    for k in ["p1", "md-b0", "mask"] {
        assert!(!ibeam(&mut rt, k), "{k}: not selectable in the chrome");
    }
    assert!(ibeam(&mut rt, "rin"), "an opt-in still is");
}

/// Through the App: a drag from the person's prompt into Claude's reply
/// selects across the two rows and Cmd+C copies the text drawn, joined by a
/// new line; with no selection Cmd+C copies nothing. A drag on a step's
/// text selects without folding; a plain click still folds.
#[test]
fn a_drag_selects_across_the_conversation_and_cmd_c_copies_it() {
    use crate::shell::{view as shell_view, App};
    use rune::{Key, KeyEvent};
    let mut fx = fixture("basic");
    fx["daemon"]["history"]["billing-api/s-bill-main"] = json!({ "items": [
        it(1, "user_prompt", json!({ "text": "Alpha words from you" })),
        it(2, "assistant_text", json!({ "text": "Beta reply from Claude" })),
        it(3, "tool_call", json!({ "tool": { "name": "Bash", "summary": "$ cargo test the whole thing", "id": "t1" } })),
        it(4, "tool_result", json!({ "result": { "status": "ok", "size": 40, "head": "Gamma output line", "id": "t1" } })),
        it(5, "assistant_text", json!({ "text": "Done." })),
    ] });
    let path = std::env::temp_dir().join(format!("sbxw-sessions-select-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string(&fx).unwrap()).unwrap();
    let mut a = App::new(crate::shell::Args { fixture: Some(path.to_string_lossy().into()), ..Default::default() });
    // The sidebar hidden: Sessions draws its own list (the case this test is about).
    a.set_sidebar(false);
    let mut rt = rune::Runtime::new(a, shell_view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
    let clip = rune::clipboard::memory();
    rt.use_clipboard(&clip);
    rt.frame(0.0);
    let settle = |rt: &mut rune::Runtime<App>| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            rt.frame(0.05);
            rt.update(|s, tx| {
                s.poll(0.0, tx);
            });
            if rt.state.link_quiet() {
                break;
            }
            assert!(std::time::Instant::now() < end, "the link never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..6 {
            rt.frame(0.05);
        }
    };
    let tap = |rt: &mut rune::Runtime<App>, (x, y): (f32, f32)| {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    };
    let drag = |rt: &mut rune::Runtime<App>, (x0, y0): (f32, f32), (x1, y1): (f32, f32)| {
        rt.pointer_move(x0, y0);
        rt.pointer_down(x0, y0);
        rt.frame(1.0 / 60.0);
        for k in 1..=6 {
            let f = k as f32 / 6.0;
            rt.pointer_move(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(x1, y1);
        rt.frame(1.0 / 60.0);
    };
    let cmd_c = |rt: &mut rune::Runtime<App>| {
        rt.key(KeyEvent { key: Key::Command('c'), mods: rune::Mods { cmd: true, ..Default::default() } });
        rt.frame(1.0 / 60.0);
    };
    let rect = |rt: &rune::Runtime<App>, k: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k) && !e.exiting).map(|e| e.rect).unwrap_or_else(|| panic!("{k}"));
    settle(&mut rt);
    let (x, y) = rt.find("top-view-gui").unwrap();
    tap(&mut rt, (x, y));
    settle(&mut rt);
    let (x, y) = rt.find("monitor-row-billing-api:s-bill-main").unwrap();
    tap(&mut rt, (x, y));
    settle(&mut rt);
    // No selection: Cmd+C copies nothing.
    cmd_c(&mut rt);
    assert!(clip.text().is_none(), "nothing selected, nothing copied");
    // From the start of the prompt's text to the end of the reply's.
    let you = rect(&rt, "monitor-body-you-1");
    let cl = rect(&rt, "monitor-body-claude-2");
    // The bubble's text starts 16 pt in; the reply is prose, its last line ends before the column's edge.
    drag(&mut rt, (you[0] + 17.0, you[1] + 20.0), (cl[0] + cl[2] - 13.0, cl[1] + cl[3] - 14.0));
    settle(&mut rt);
    let sel: Vec<String> = rt.elements().into_iter().filter_map(|e| e.selected).filter(|s| !s.is_empty()).collect();
    assert!(sel.len() >= 2, "both rows hold part of the selection: {sel:?}");
    cmd_c(&mut rt);
    let got = clip.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(got.contains("words from you") && got.contains("Beta reply"), "{got:?}");
    assert!(got.contains('\n'), "joined by a new line: {got:?}");
    assert!(!got.contains("You") && !got.contains("Claude ·"), "the texts only, not their labels: {got:?}");
    // A drag over the step's text selects it and does not fold it open.
    let step = rect(&rt, "monitor-step-s3");
    let open = |rt: &rune::Runtime<App>| rt.elements().iter().any(|e| e.key.as_deref() == Some("monitor-out-s3") && !e.exiting);
    let y = step[1] + step[3] / 2.0;
    drag(&mut rt, (step[0] + 40.0, y), (step[0] + 200.0, y));
    settle(&mut rt);
    assert!(!open(&rt), "a drag selects, it does not fold");
    assert!(rt.elements().into_iter().filter_map(|e| e.selected).any(|s| s.contains("cargo")), "the step's text is selected");
    // A plain click still folds it open.
    tap(&mut rt, (step[0] + 40.0, y));
    settle(&mut rt);
    assert!(open(&rt), "a click still folds");
    let _ = std::fs::remove_file(&path);
}
