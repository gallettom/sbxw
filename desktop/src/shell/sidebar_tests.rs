//! The Sandboxes list's order and its session blocks (sandboxes.luau, "The
//! order"): active sandboxes first in three tiers, at both levels; the order
//! holds under the pointer and while a menu is open; the tree a sandbox with
//! several sessions hangs them from, in its colour. Fixture: fixtures/shell/order.json
//! (invented names; the state file is memory only in tests).

use super::*;
use crate::luau::Node;
use crate::screen::ScreenState;
use std::rc::Rc;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/order.json");

fn app() -> App {
    App::new(Args { fixture: Some(FIXTURE.into()), ..Args::default() })
}

fn key(n: &Node) -> Option<String> {
    crate::screen::key_of(n)
}

fn find<'a>(n: &'a Node, k: &str) -> Option<&'a Node> {
    if key(n).as_deref() == Some(k) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, k))
}

/// Every key starting with `prefix`, in the tree's order.
fn keys(n: &Node, prefix: &str, out: &mut Vec<String>) {
    if let Some(k) = key(n).filter(|k| k.starts_with(prefix)) {
        out.push(k);
    }
    for c in &n.children {
        keys(c, prefix, out);
    }
}

/// The sandboxes' names in the order the list draws their rows.
fn rows(n: &Node) -> Vec<String> {
    let mut v = vec![];
    keys(n, "row-", &mut v);
    v.into_iter().map(|k| k[4..].to_string()).collect()
}

/// The list's top-level entries: group blocks and ungrouped sandboxes.
fn tops(n: &Node) -> Vec<String> {
    let list = find_list(n).expect("the list");
    let mut out = vec![];
    for b in &list.children {
        let k = key(b).unwrap_or_default();
        if k.starts_with("block-ungrouped") {
            // An ungrouped sandbox: its row (the tree's lead, then its stack).
            out.extend(b.children.iter().filter_map(key).map(|k| k.replace("sb-row-", "sb-")));
        } else {
            out.push(k);
        }
    }
    out
}

fn find_list(n: &Node) -> Option<&Node> {
    if n.group.is_some() {
        return Some(n);
    }
    n.children.iter().find_map(find_list)
}

/// The list drawn alone from `d`, a screen of its own (its VM keeps the
/// tiers it applied between draws).
struct List {
    s: ScreenState,
}

impl List {
    fn new(d: &J) -> List {
        let s = ScreenState::new("sandboxes", &std::env::temp_dir().join("sbxw-no-overrides"), d.clone());
        assert!(s.error.is_none(), "{:?}", s.error);
        List { s }
    }
    /// A push of `d`: the core's tiers computed again from it (screen_data's
    /// `app.tiers`), as each push does.
    fn draw(&mut self, d: &J) -> Node {
        let mut d = d.clone();
        d["app"]["tiers"] = crate::scope::tiers_json(&d);
        d["app"]["stops"] = crate::scope::stops_json(&d, now_ms());
        self.s.set_data_shown(Rc::new(d), true);
        assert!(self.s.error.is_none(), "{:?}", self.s.error);
        self.s.last_good.clone().unwrap()
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

/// Every text under `n`, with its tooltip.
fn texts(n: &Node, out: &mut Vec<(String, Option<String>)>) {
    if !n.text.is_empty() {
        out.push((n.text.clone(), n.help.clone()));
    }
    for c in &n.children {
        texts(c, out);
    }
}

fn status(d: &mut J, name: &str, st: &str) {
    for sb in d["sandboxes"].as_array_mut().unwrap() {
        if sb["name"] == name {
            sb["status"] = st.into();
        }
    }
}

fn set_state(d: &mut J, name: &str, st: &str) {
    for s in d["sessions"].as_array_mut().unwrap() {
        if s["sandbox"] == name {
            s["state"] = st.into();
        }
    }
}

fn add_session(d: &mut J, name: &str) {
    d["sessions"].as_array_mut().unwrap().push(serde_json::json!({ "sandbox": name, "mode": "claude", "state": "idle", "agent": "claude" }));
}

fn end_sessions(d: &mut J, name: &str) {
    d["sessions"].as_array_mut().unwrap().retain(|s| s["sandbox"] != name);
}

/// ember's session ends (it falls to tier 2, after cobalt) or opens again,
/// in the app's own data (the fixture's `sessions`, refreshed only on events).
fn ember_session(s: &mut App, open: bool) {
    let edit = |a: &mut Vec<J>| {
        a.retain(|x| x["sandbox"] != "ember");
        if open {
            a.push(serde_json::json!({ "sandbox": "ember", "mode": "claude", "state": "working", "agent": "claude" }));
        }
    };
    if let Some(J::Array(a)) = s.feats.data.get_mut("sessions") {
        edit(a);
    }
    if let Some(a) = s.raw["sessions"].as_array_mut() {
        edit(a);
    }
    s.push_data();
}

const ORDER: &[&str] = &[
    // Tier 1: the atlas group (atlas-web works in it), then ember, fjord, ivy.
    "atlas-web", "atlas-api", "atlas-ops", "ember", "fjord", "ivy",
    // Tier 2: cobalt runs with no session.
    "cobalt",
    // Tier 3: the Chats, harbor, then the stopped ungrouped ones by name.
    "chat-ideas", "chat-notes", "harbor-a", "harbor-b", "aurora", "birch", "delta", "granite",
];

#[test]
fn active_sandboxes_come_first_at_both_levels() {
    let a = app();
    let d = a.screen_data();
    let mut l = List::new(&d);
    let n = l.draw(&d);
    assert_eq!(rows(&n), ORDER, "the three tiers");
    // Groups and ungrouped sandboxes in one order; a group ranks by its best member.
    assert_eq!(
        tops(&n),
        ["block-atlas", "sb-ember", "sb-fjord", "sb-ivy", "sb-cobalt", "block-Chats", "block-harbor", "sb-aurora", "sb-birch", "sb-delta", "sb-granite"]
    );
    // Ungrouped sandboxes between groups sit in plain blocks of their own.
    let mut blocks = vec![];
    keys(&n, "block-ungrouped", &mut blocks);
    assert_eq!(blocks, ["block-ungrouped", "block-ungrouped-2"]);
}

#[test]
fn a_state_flicker_reorders_nothing_and_slow_facts_do() {
    let a = app();
    let mut d = a.screen_data();
    let mut l = List::new(&d);
    assert_eq!(rows(&l.draw(&d)), ORDER);
    // Working, idle, wants you: no move.
    for st in ["idle", "attention", "working", "idle"] {
        set_state(&mut d, "ivy", st);
        set_state(&mut d, "atlas-web", st);
        assert_eq!(rows(&l.draw(&d)), ORDER, "{st}");
    }
    // A turn ended on a usage limit: no move either; the row says it in place
    // of "running", the reset in the model's place, the reason in the tooltip.
    // Another API error says "API error"; the next turn clears it.
    let row_texts = |n: &Node| {
        let mut t = vec![];
        texts(find(n, "row-ivy").expect("ivy's row"), &mut t);
        t
    };
    let ivy = |d: &mut J, stopped: J| {
        for s in d["sessions"].as_array_mut().unwrap().iter_mut().filter(|s| s["sandbox"] == "ivy") {
            s["stopped"] = stopped.clone();
        }
    };
    ivy(&mut d, serde_json::json!({ "kind": "usage_limit", "label": "Stopped: usage limit", "error": "rate_limit",
        "resets_ms": now_ms() + 125 * 60_000, "detail": "You've hit your 5-hour limit <b>x</b>", "since_ms": 1 }));
    let n = l.draw(&d);
    assert_eq!(rows(&n), ORDER, "a stop moves nothing");
    let t = row_texts(&n);
    let word = t.iter().find(|(w, _)| w == "usage limit").unwrap_or_else(|| panic!("the stop's word: {t:?}"));
    assert_eq!(word.1.as_deref(), Some("Stopped: usage limit, resets in 2 h 05 (rate_limit)\nYou've hit your 5-hour limit <b>x</b>"), "the tooltip, the reason as text");
    assert!(t.iter().any(|(w, _)| w == "in 2 h 05"), "the reset in the model's place: {t:?}");
    ivy(&mut d, serde_json::json!({ "kind": "api_error", "label": "Stopped: API error", "error": "server_error", "since_ms": 1 }));
    let t = row_texts(&l.draw(&d));
    assert!(t.iter().any(|(w, h)| w == "API error" && h.as_deref() == Some("Stopped: API error (server_error)")), "{t:?}");
    ivy(&mut d, J::Null);
    let t = row_texts(&l.draw(&d));
    assert!(t.iter().any(|(w, _)| w == "running") && !t.iter().any(|(w, _)| w == "API error"), "cleared: {t:?}");
    // A stop: ember goes to the stopped ones.
    status(&mut d, "ember", "stopping…");
    let r = rows(&l.draw(&d));
    assert_eq!(&r[12..15], ["delta", "ember", "granite"], "{r:?}");
    // A start: aurora up, no session yet: beside cobalt.
    status(&mut d, "aurora", "running");
    let r = rows(&l.draw(&d));
    assert_eq!(&r[5..7], ["aurora", "cobalt"], "{r:?}");
    // A session opens on cobalt: tier 1, after ivy.
    add_session(&mut d, "cobalt");
    let r = rows(&l.draw(&d));
    // (atlas, ember, then cobalt by its place in the daemon list, before fjord)
    assert!(r.iter().position(|x| x == "cobalt") < r.iter().position(|x| x == "fjord"), "{r:?}");
    assert!(r.iter().position(|x| x == "cobalt") > r.iter().position(|x| x == "atlas-ops"), "{r:?}");
    // Its session ends: back to tier 2.
    end_sessions(&mut d, "cobalt");
    let r = rows(&l.draw(&d));
    assert!(r.iter().position(|x| x == "cobalt") > r.iter().position(|x| x == "ivy"), "{r:?}");
    // A session busy on its own background work counts whatever its word.
    end_sessions(&mut d, "ivy");
    d["sessions"].as_array_mut().unwrap().push(serde_json::json!({ "sandbox": "ivy", "state": "done", "background": true }));
    let r = rows(&l.draw(&d));
    assert!(r.iter().position(|x| x == "ivy") < r.iter().position(|x| x == "cobalt"), "background counts: {r:?}");
    // The atlas group's only active member stops: the group goes down with it.
    status(&mut d, "atlas-web", "stopped");
    let n = l.draw(&d);
    let t = tops(&n);
    assert!(t.iter().position(|x| x == "block-atlas") > t.iter().position(|x| x == "sb-cobalt"), "{t:?}");
}

#[test]
fn the_order_holds_under_the_pointer_and_an_open_menu() {
    let a = app();
    let mut d = a.screen_data();
    let mut l = List::new(&d);
    assert_eq!(rows(&l.draw(&d)), ORDER);
    // Resting on a row (or a group's header): a stop does not move anything.
    for zone in ["sb:fjord", "group:atlas"] {
        d["app"]["hover_zone"] = zone.into();
        status(&mut d, "ember", "stopped");
        assert_eq!(rows(&l.draw(&d)), ORDER, "held under {zone}");
        status(&mut d, "ember", "running");
    }
    status(&mut d, "ember", "stopped");
    // Left: the move lands.
    d["app"]["hover_zone"] = J::Null;
    let r = rows(&l.draw(&d));
    assert_ne!(r, ORDER);
    assert!(r.iter().position(|x| x == "ember") > r.iter().position(|x| x == "cobalt"), "{r:?}");
    // A menu open: held, then applied when it shuts.
    d["app"]["sidebar_menu"] = true.into();
    let held = rows(&l.draw(&d));
    status(&mut d, "ember", "running");
    assert_eq!(rows(&l.draw(&d)), held, "held while a menu is open");
    d["app"]["sidebar_menu"] = false.into();
    assert_eq!(rows(&l.draw(&d)), ORDER, "applied when it shuts");
    // A new sandbox takes its place at once, even under the pointer.
    d["app"]["hover_zone"] = "sb:fjord".into();
    d["sandboxes"].as_array_mut().unwrap().push(serde_json::json!({ "name": "alder", "agent": "claude", "status": "stopped" }));
    let r = rows(&l.draw(&d));
    assert_eq!(r.last().map(String::as_str), Some("alder"), "the daemon's order: {r:?}");
    assert!(r.iter().any(|x| x == "alder"));
}

/// The tree's colours under `n`: the lines' fills (as wide or as high as
/// a line) and the rounded ends' strokes.
fn tree_colors(n: &Node, out: &mut Vec<u32>) {
    let line = Some(crate::luau::Size::Pt(crate::theme::tree::LINE));
    if let Some(f) = n.style.fill.filter(|_| n.style.w == line || n.style.h == line) {
        out.push(f);
    }
    if let Some(p) = &n.paint {
        out.extend(p.strokes.iter().map(|s| s.2));
    }
    for c in &n.children {
        tree_colors(c, out);
    }
}

#[test]
fn several_sessions_hang_from_a_line_in_their_colour_and_one_takes_none() {
    let mut a = app();
    // The first push learns which sandboxes take a colour of their own.
    a.push_data();
    let mut d = a.screen_data();
    let groups = d["app"]["groups"].clone();
    let look = d["app"]["group_look"].clone();
    let hex = |s: &J| u32::from_str_radix(s.as_str().unwrap().trim_start_matches('#'), 16).unwrap();
    let mut l = List::new(&d);
    // Every sandbox's sessions open (the person's press on each disclosure).
    for k in ["ivy", "fjord", "atlas-web"] {
        l.s.act("toggle_sessions", &serde_json::json!({ "name": k, "open": false }), &J::Null);
    }
    let n = l.draw(&d);
    let fill = |n: &Node, k: &str| find(n, k).unwrap_or_else(|| panic!("{k}")).style.fill;
    let name = |n: &Node, k: &str| find(n, &format!("name-{k}")).unwrap_or_else(|| panic!("{k}")).style.color;
    let tree = |n: &Node, k: &str| {
        let mut v = vec![];
        tree_colors(find(n, &format!("sb-{k}")).unwrap_or_else(|| panic!("{k}")), &mut v);
        v.sort();
        v.dedup();
        v
    };
    // No ground of its own for any sandbox: the sidebar's, tied by the tree.
    for k in ["sb-ivy", "sb-fjord", "sb-ember", "sb-cobalt", "sb-aurora", "sb-atlas-web", "sb-atlas-api"] {
        assert_eq!(fill(&n, k), None, "{k}");
    }
    // Ungrouped, its own workspace's colour (its terminal header's hue): its
    // sessions hang from a line in it, its name in that colour's label.
    let ivy = hex(&groups["ivy"]);
    assert_eq!(tree(&n, "ivy"), [ivy], "ivy's line, colour {ivy:06x}");
    assert_eq!(name(&n, "ivy"), Some(hex(&look[groups["ivy"].as_str().unwrap()]["label"])));
    // Ungrouped with no workspace: a hue of its own, distinct from every group's.
    let own = &groups["fjord"];
    assert_eq!(tree(&n, "fjord"), [hex(own)]);
    assert_eq!(name(&n, "fjord"), Some(hex(&look[own.as_str().unwrap()]["label"])));
    let hue = |c: u32| {
        let (r, g, b) = (((c >> 16) & 255) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let dd = mx - mn;
        if dd == 0.0 { 0.0 } else if mx == r { 60.0 * (((g - b) / dd).rem_euclid(6.0)) } else if mx == g { 60.0 * ((b - r) / dd + 2.0) } else { 60.0 * ((r - g) / dd + 4.0) }
    };
    for (n, c) in groups.as_object().unwrap().iter().filter(|(n, _)| *n != "fjord") {
        let dist = (hue(hex(own)) - hue(hex(c))).rem_euclid(360.0);
        assert!(dist.min(360.0 - dist) >= 39.0, "fjord's hue near {n}'s: {own} {c}");
    }
    // Only a sandbox with sessions to tie takes a hue (cobalt, aurora: none).
    for k in ["cobalt", "aurora", "birch", "delta", "granite"] {
        assert!(groups[k].is_null(), "{k} has no colour");
    }
    // One session (ember), none (cobalt), stopped (aurora): no line, the
    // name in the plain bright text.
    let bright = crate::theme::color_value("text-bright");
    for k in ["ember", "cobalt", "aurora"] {
        assert!(tree(&n, k).is_empty(), "{k}");
        assert_eq!(name(&n, k), bright, "{k}");
    }
    // In a group: its sessions hang from a line in the group's colour, as
    // its sandboxes do from the group's.
    assert_eq!(tree(&n, "atlas-web"), [hex(&groups["atlas-web"])]);
    let mut g = vec![];
    tree_colors(find(&n, "block-atlas").unwrap(), &mut g);
    assert!(!g.is_empty() && g.iter().all(|c| *c == hex(&groups["atlas-web"])), "the group's line: {g:?}");
    // In a group, the tree's lead column before the sandbox's stack (the
    // group's line hangs in it); out of a group no tree column, nothing to
    // hang from: only the focus ring's room (`tree::INSET`).
    let lead = Some(crate::luau::Size::Pt(crate::theme::tree::LEAD));
    for k in ["sb-row-atlas-api", "sb-row-atlas-web"] {
        let r = find(&n, k).unwrap_or_else(|| panic!("{k}"));
        assert_eq!(r.children.first().and_then(|c| c.style.w), lead, "{k}");
    }
    for k in ["ivy", "ember"] {
        let r = find(&n, &format!("sb-row-{k}")).unwrap_or_else(|| panic!("{k}"));
        assert_eq!(r.children.len(), 2, "{k}: the ring's room, then the stack");
        assert_eq!(r.children[0].style.w, Some(crate::luau::Size::Pt(crate::theme::tree::INSET)), "{k}: no lead column, the ring's room");
        assert_eq!(key(&r.children[1]).as_deref(), Some(format!("sb-{k}").as_str()), "{k}: the stack");
    }
    // Down to one session: the name's colour goes (the core drops the hue
    // too: a_sandboxs_own_colour_is_the_same_everywhere_and_goes_with_its_block).
    let rows_of = d["app"]["extras"]["rows"]["ivy"].as_array().unwrap()[..1].to_vec();
    d["app"]["extras"]["rows"]["ivy"] = J::Array(rows_of);
    let n = l.draw(&d);
    assert_eq!(name(&n, "ivy"), bright);
}

/// The list in the window: the order holds while the pointer rests on a row
/// and lands after it leaves; the keyboard stays on the sandbox that moved;
/// a menu open holds it too (the core tells the list).
#[test]
fn in_the_window_the_order_waits_for_the_pointer_and_the_focus_follows() {
    use super::tests::tap;
    let mut rt = rune::Runtime::new(app(), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    let settle = |rt: &mut rune::Runtime<App>| {
        crate::test_support::rest(rt, 1.0 / 60.0, 40);
    };
    settle(&mut rt);
    let y = |rt: &rune::Runtime<App>, k: &str| rt.presented(k).map(|(r, _)| r[1]).unwrap_or(-1.0);
    let ember0 = y(&rt, "row-ember");
    assert!(ember0 < y(&rt, "row-aurora"), "ember first");
    // The keyboard on ember's row, ember selected.
    rt.update(|s, tx| {
        s.selected = Some("ember".into());
        tx.focus("row-ember".to_string(), true);
        s.push_data();
    });
    settle(&mut rt);
    // The pointer rests on fjord's row.
    let (r, _) = rt.presented("row-fjord").unwrap();
    let (x, yy) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, yy);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + 3.0, yy);
    crate::screen::advance_zone_clock(crate::screen::ZONE_OPEN + std::time::Duration::from_millis(40));
    settle(&mut rt);
    let fjord0 = y(&rt, "row-fjord");
    // ember stops: nothing moves under the pointer.
    rt.update(|s, _| ember_session(s, false));
    settle(&mut rt);
    assert!((y(&rt, "row-fjord") - fjord0).abs() < 0.5, "held under the pointer");
    assert!((y(&rt, "row-ember") - ember0).abs() < 0.5, "ember stays while hovered");
    // The pointer leaves for the panes: the move lands after the close delay.
    let (p, _) = rt.presented("panes").unwrap();
    rt.pointer_move(p[0] + p[2] / 2.0, p[1] + p[3] / 2.0);
    settle(&mut rt);
    crate::screen::advance_zone_clock(crate::screen::ZONE_CLOSE + std::time::Duration::from_millis(40));
    settle(&mut rt);
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    assert!(y(&rt, "row-ember") > y(&rt, "row-cobalt"), "ember went down after cobalt");
    // The keyboard and the selection stayed on ember.
    let focused = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let f2 = focused.clone();
    rt.update(move |_, tx| *f2.borrow_mut() = tx.focused().map(str::to_string));
    assert_eq!(focused.borrow().as_deref(), Some("row-ember"));
    let side = rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap();
    assert!(find(side.last_good.as_ref().unwrap(), "row-ember").unwrap().selected);
    // A menu open (a row's ⋯): the core tells the list, which holds its order.
    rt.update(|s, tx| {
        s.screens.iter_mut().find(|s| s.name == "sandboxes").unwrap().ui.open = Some("extra-sandbox-ember".into());
        s.poll(0.0, tx);
    });
    assert_eq!(rt.state.screen_data()["app"]["sidebar_menu"], true);
    let before = y(&rt, "row-ember");
    rt.update(|s, _| ember_session(s, true));
    settle(&mut rt);
    assert!((y(&rt, "row-ember") - before).abs() < 0.5, "held while the menu is open");
    tap(&mut rt, "extra-sandbox-ember-scrim");
    settle(&mut rt);
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    assert!(y(&rt, "row-ember") < y(&rt, "row-cobalt"), "lands when the menu shuts");
}

/// The list at the sidebar's narrowest (200 pt) and its default width, with
/// 15 sandboxes: rows never overlap, stay inside the sidebar and scroll in
/// it; the status dots keep their size; hidden and shown again, filtered,
/// and under Leads only, the same. Session lines (fixtures/threads/basic.json:
/// titles long and short, the person's last input, neither): every line
/// keeps at least the head of its title or name, never "…" alone or two
/// letters (its "+" or × and then its state word give way first), inside
/// the sidebar; at the default width a title shows about 28 characters.
#[test]
fn the_list_fits_at_200_pt_and_at_the_default_width() {
    use super::tests::tap;
    for w in [200.0_f32, crate::theme::layout::SIDEBAR_W] {
        let mut a = app();
        a.sidebar_live = Some(w);
        let mut rt = rune::Runtime::new(a, view, (1284.0, 816.0), rune::Env::new(true, 1.0));
        crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
        audit(&rt, w, ORDER.len(), "shown");
        // Hidden and shown again.
        rt.update(|s, _| s.set_sidebar(false));
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.presented("sidebar").is_none(), "hidden");
        rt.update(|s, _| s.set_sidebar(true));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        audit(&rt, w, ORDER.len(), "shown again");
        // Leads only on: the list is the same.
        rt.update(|s, tx| {
            s.intents("test", crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": "team_leads", "args": { "show": "show" } })).unwrap());
            s.poll(0.0, tx);
        });
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        audit(&rt, w, ORDER.len(), "Leads only");
        // The name filter: only atlas's rows, in order.
        tap(&mut rt, "filter");
        for ch in "atlas".chars() {
            rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: rune::Mods::default() });
            rt.frame(1.0 / 60.0);
        }
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        audit(&rt, w, 3, "filtered");
        let side = rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap();
        assert_eq!(rows(side.last_good.as_ref().unwrap()), ["atlas-web", "atlas-api", "atlas-ops"]);
    }
    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/threads/basic.json");
    let mono = |t: &str| rune::text::measure(t, &[], crate::screen::body(crate::theme::font_size::BODY, 400.0).mono(), None).0;
    for w in [200.0_f32, crate::theme::layout::SIDEBAR_W] {
        let mut a = App::new(Args { fixture: Some(fx.into()), ..Args::default() });
        a.sidebar_live = Some(w);
        let mut rt = rune::Runtime::new(a, view, (1284.0, 816.0), rune::Env::new(true, 1.0));
        crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
        let (list, _) = rt.presented("sidebar").expect("the sidebar drawn");
        let side = rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap();
        let n = side.last_good.clone().unwrap();
        let mut lines = vec![];
        keys(&n, "line-text-web-app-", &mut lines);
        assert_eq!(lines.len(), 5, "{w}: {lines:?}");
        for k in &lines {
            let t = find(&n, k).unwrap();
            let (r, _) = rt.presented(k).unwrap_or_else(|| panic!("{k} drawn at {w}"));
            let whole = if t.style.mono { mono(&t.text) } else { crate::shell::bar::measure(&t.text, crate::theme::font_size::BODY, 400.0) };
            assert!(r[2] >= whole.min(44.0) - 1.0, "{w}: {k} shows {} pt of {:?} ({whole} pt whole)", r[2], t.text);
            assert!(r[0] >= list[0] && r[0] + r[2] <= list[0] + list[2] + 0.5, "{w}: {k} {r:?} inside the sidebar {list:?}");
        }
        if w >= crate::theme::layout::SIDEBAR_W {
            let (r, _) = rt.presented("line-text-web-app-main").unwrap();
            let head: String = find(&n, "line-text-web-app-main").unwrap().text.chars().take(28).collect();
            assert!(r[2] >= crate::shell::bar::measure(&head, crate::theme::font_size::BODY, 400.0) - 1.0, "{w}: about 28 characters of the title, {} pt", r[2]);
        }
    }
}

fn audit(rt: &rune::Runtime<App>, w: f32, count: usize, what: &str) {
    let side = rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap();
    let names = rows(side.last_good.as_ref().unwrap());
    assert_eq!(names.len(), count, "{what}: {names:?}");
    let (list, _) = rt.presented("sidebar").expect("the sidebar drawn");
    let mut seen: Vec<[f32; 4]> = vec![];
    // No status dot before a name (the state word says it); every name
    // starts at the same distance from its row's edge.
    let mut name_x: Option<f32> = None;
    for n in &names {
        let Some((r, _)) = rt.presented(&format!("row-{n}")) else { continue };
        assert!(r[0] >= list[0] - 0.5 && r[0] + r[2] <= list[0] + list[2] + 0.5, "{what} at {w}: row-{n} {r:?} out of the sidebar {list:?}");
        for o in &seen {
            assert!(r[1] >= o[1] + o[3] - 0.5 || r[1] + r[3] <= o[1] + 0.5, "{what} at {w}: row-{n} {r:?} overlaps {o:?}");
        }
        seen.push(r);
        assert!(rt.presented(&format!("dot-{n}")).is_none(), "{what} at {w}: a status dot before {n}");
        if let Some((t, _)) = rt.presented(&format!("name-{n}")) {
            let dx = t[0] - r[0];
            let first = *name_x.get_or_insert(dx);
            assert!((dx - first).abs() < 0.5, "{what} at {w}: {n}'s name starts {dx} pt in, the first row's {first}");
        }
    }
    // Fifteen rows are taller than the window: the list scrolls inside the sidebar.
    if count == ORDER.len() {
        assert!(seen.len() < count || seen.iter().any(|r| r[1] + r[3] > list[1] + list[3]), "{what}: the list is taller than the sidebar");
    }
}

/// The hold always ends, so a pending move never stays stuck: the pointer
/// leaving the window, a menu shut by Escape or by a press outside it, and
/// the sidebar hidden (its rows gone) each release it.
#[test]
fn the_hold_ends_when_the_pointer_leaves_a_menu_shuts_or_the_sidebar_hides() {
    use super::tests::tap;
    let settle = |rt: &mut rune::Runtime<App>| {
        crate::test_support::rest(rt, 1.0 / 60.0, 40);
    };
    let rows_now = |rt: &rune::Runtime<App>| rows(rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap().last_good.as_ref().unwrap());
    let stop_ember = |rt: &mut rune::Runtime<App>, _: &str| rt.update(|s, _| ember_session(s, false));
    let ember_at = |rt: &rune::Runtime<App>| rows_now(rt).iter().position(|x| x == "ember").unwrap();
    let hover = |rt: &mut rune::Runtime<App>, k: &str| {
        let (r, _) = rt.presented(k).unwrap();
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(x + 3.0, y);
        crate::screen::advance_zone_clock(crate::screen::ZONE_OPEN + std::time::Duration::from_millis(40));
    };
    let release = || crate::screen::advance_zone_clock(crate::screen::ZONE_CLOSE + std::time::Duration::from_millis(40));
    // The row's ⋯, pressed as the person does.
    let open_menu = |rt: &mut rune::Runtime<App>| {
        tap(rt, "extra-sandbox-ember");
        assert!(rt.state.drawn("extra-sandbox-ember-list"), "the menu opened");
    };
    for case in ["pointer leaves the window", "Escape", "a press outside", "sidebar hidden"] {
        let mut rt = rune::Runtime::new(app(), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
        settle(&mut rt);
        let first = ember_at(&rt);
        match case {
            "pointer leaves the window" => hover(&mut rt, "row-fjord"),
            "sidebar hidden" => hover(&mut rt, "row-fjord"),
            _ => open_menu(&mut rt),
        }
        settle(&mut rt);
        stop_ember(&mut rt, "stopped");
        settle(&mut rt);
        assert_eq!(ember_at(&rt), first, "{case}: held");
        match case {
            "pointer leaves the window" => rt.pointer_leave(),
            "Escape" => rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() }),
            "a press outside" => tap(&mut rt, "extra-sandbox-ember-scrim"),
            _ => rt.update(|s, _| s.set_sidebar(false)),
        }
        // The leave lands on the clock as it is, then the close delay runs out.
        settle(&mut rt);
        release();
        settle(&mut rt);
        if case == "sidebar hidden" {
            rt.update(|s, _| s.set_sidebar(true));
            settle(&mut rt);
        }
        assert!(ember_at(&rt) > first, "{case}: released, ember moved down: {:?}", rows_now(&rt));
        assert_eq!(rt.state.screen_data()["app"]["sidebar_menu"], false, "{case}");
    }
}



/// One colour everywhere: a sandbox with no workspace and several sessions
/// has its hue in the list's tree, its pane header and the scope
/// capsule (all from `App::group_colors` / `app.groups`); with one session
/// left, the hue goes from all of them at once.
#[test]
fn a_sandboxs_own_colour_is_the_same_everywhere_and_goes_with_its_block() {
    let open = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/order-open.json");
    let mut a = App::new(Args { fixture: Some(open.into()), ..Args::default() });
    a.push_data();
    let d = a.screen_data();
    let c = a.group_colors()["fjord"];
    let pane = a.panes.iter().position(|p| p.sandbox.as_deref() == Some("fjord")).expect("fjord in a pane");
    assert_eq!(a.pane_group(pane), Some(c), "its pane header");
    assert_eq!(d["app"]["groups"]["fjord"], format!("#{c:06x}"), "the capsule, Sessions and the Board read app.groups");
    let mut l = List::new(&d);
    l.s.act("toggle_sessions", &serde_json::json!({ "name": "fjord", "open": false }), &J::Null);
    let n = l.draw(&d);
    let mut tree = vec![];
    tree_colors(find(&n, "sb-fjord").unwrap(), &mut tree);
    assert!(!tree.is_empty() && tree.iter().all(|t| *t == c), "its sessions' line in the tree: {tree:?}");
    // One session left: no block, no colour, anywhere.
    let mut rows = d["app"]["extras"]["rows"].clone();
    rows["fjord"] = J::Array(rows["fjord"].as_array().unwrap()[..1].to_vec());
    a.own_colors = a.own_hues(&rows);
    assert!(a.group_colors().get("fjord").is_none());
    assert_eq!(a.pane_group(pane), None);
}

/// A copy of the order fixture where `aurora` (stopped) has another name.
fn fixture_renamed(to: &str) -> String {
    let text = std::fs::read_to_string(FIXTURE).unwrap().replace("\"aurora\"", &format!("\"{to}\""));
    let path = std::env::temp_dir().join(format!("sbxw-remove-stopped-{}-{}.json", std::process::id(), to.len()));
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
}

/// A stopped row has a Remove button; no other row has one. Likewise a
/// thread with no live session has a Close on its session line: its press
/// raises `thread_close` for that sandbox and thread (the core's Confirm
/// follows), a live thread's line and the main session's have none, and it
/// shows as the "+" does, over the line's end: nothing on the line moves. The
/// agent's mark (fixtures/sandboxes/vendors.json) rests on the last
/// button's place and gives way to the buttons: never both at once, none
/// on the selected row (its buttons show), none for an agent the list
/// cannot place; hovered, the row keeps its width and nothing on it moves.
/// A sandbox shown in a pane keeps its pane chip at rest, hovered and
/// selected, before the buttons' room. A pane's chip is drawn once: on
/// the line of the session it shows while that line is drawn, on the
/// sandbox's row when no line stands for it (one session, folded, Leads
/// only), never on both. A row sbx lists as unusable (fixtures/shell/sbx-057.json)
/// offers only "Save as template…" and Remove, says the daemon's sentence
/// as its state word's tooltip, and is never opened or started, whoever asks
/// (`App::open_with`); a row with pending kits has "Recreate with kits…".
#[test]
fn only_stopped_rows_have_a_remove_button() {
    unusable_and_pending_kit_rows();
    let a = app();
    let d = a.screen_data();
    let n = List::new(&d).draw(&d);
    let (mut stopped, mut other) = (0, 0);
    for sb in d["sandboxes"].as_array().unwrap() {
        let name = sb["name"].as_str().unwrap();
        let has = find(&n, &format!("remove-{name}")).is_some();
        if sb["status"] == "stopped" {
            assert!(has, "{name} is stopped");
            stopped += 1;
        } else {
            assert!(!has, "{name} is not stopped");
            other += 1;
        }
    }
    assert!(stopped > 0 && other > 0, "the fixture has both ({stopped}, {other})");

    // web-app's threads (fixtures/threads/basic.json): old-fix stopped on its
    // own worktree; t1, t2 and s1 (in the main checkout) live.
    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/threads/basic.json");
    let a = App::new(Args { fixture: Some(fx.into()), ..Args::default() });
    let d = a.screen_data();
    let mut l = List::new(&d);
    let n = l.draw(&d);
    let close = find(&n, "thread-close-web-app-old-fix").expect("old-fix, stopped, has a Close");
    assert_eq!(close.help.as_deref(), Some("Close this thread: stop it, remove its worktree, and its branch"), "the Threads panel's words");
    let over = find(&n, "line-act-web-app-old-fix").expect("the Close lies over the line's end");
    assert!(over.reveal && over.style.pin.is_some(), "shown as the + is (on hover, keyboard focus and the line shown), over the line's end");
    for id in ["main", "t1", "t2", "s1"] {
        assert!(find(&n, &format!("extra-row-web-app-{id}")).is_some(), "{id}'s line is drawn");
        assert!(find(&n, &format!("thread-close-web-app-{id}")).is_none(), "{id} is live or the main session: no Close");
    }
    let sent: Vec<String> = l
        .s
        .act(close.on.as_deref().unwrap(), &close.arg, &J::Null)
        .expect("its press runs")
        .iter()
        .map(|i| match i {
            crate::intent::Intent::Feature(f) => format!("{} {}", f.name, J::Object(f.args.clone())),
            o => format!("{o:?}"),
        })
        .collect();
    assert_eq!(sent, [r#"thread_close {"sandbox":"web-app","thread":"old-fix"}"#], "only the intent: the core asks first");
    // Hovered, the Close shows over the line's end: the line, its name and
    // the Close stay where they were.
    let mut rt = rune::Runtime::new(App::new(Args { fixture: Some(fx.into()), ..Args::default() }), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
    let at = |rt: &rune::Runtime<App>| ["extra-row-web-app-old-fix", "thread-close-web-app-old-fix", "extra-row-web-app-t1"].map(|k| rt.presented(k).unwrap_or_else(|| panic!("{k} drawn")).0);
    let before = at(&rt);
    let line = before[0];
    rt.pointer_move(line[0] + 40.0, line[1] + line[3] / 2.0);
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 20);
    assert_eq!(at(&rt), before, "hovering the line moves nothing on it");

    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/sandboxes/vendors.json");
    let a = App::new(Args { fixture: Some(fx.into()), ..Args::default() });
    let d = a.screen_data();
    let n = List::new(&d).draw(&d);
    let selected = d["app"]["selected"].as_str().unwrap().to_string();
    assert!(find(&n, &format!("agent-mark-{selected}")).is_none(), "the selected row shows its buttons, not its mark");
    for name in ["opus-app", "codex-cli", "gemini-web"] {
        let mark = find(&n, &format!("agent-mark-{name}")).unwrap_or_else(|| panic!("{name}'s mark"));
        assert!(mark.conceal && !mark.reveal, "{name}: the mark rests and gives way");
        for b in ["stop", "add"] {
            let button = find(&n, &format!("{b}-{name}")).unwrap_or_else(|| panic!("{b}-{name}"));
            assert!(button.reveal && !button.conceal, "{name}: its {b} shows only when the mark is gone");
        }
    }
    assert!(find(&n, "agent-mark-other-agent").is_none(), "an agent the list cannot place: no mark");
    let mut rt = rune::Runtime::new(App::new(Args { fixture: Some(fx.into()), ..Args::default() }), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
    let at = |rt: &rune::Runtime<App>| ["row-codex-cli", "agent-mark-codex-cli", "stop-codex-cli", "add-codex-cli"].map(|k| rt.presented(k).unwrap_or_else(|| panic!("{k} drawn")).0);
    let before = at(&rt);
    let (row, mark, stop) = (before[0], before[1], before[2]);
    assert!(mark[0] >= stop[0] - 0.5 && mark[0] + mark[2] <= stop[0] + stop[2] + 0.5, "the mark {mark:?} on the stop's place {stop:?}");
    rt.pointer_move(row[0] + 40.0, row[1] + row[3] / 2.0);
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 20);
    assert_eq!(at(&rt), before, "hovering the row moves nothing on it and keeps its width");

    // Two sandboxes on one workspace (fixtures/shell/agents-2.json): shop
    // runs Claude Code, shop-codex runs Codex, whose row lists `threads` in
    // `unsupported`. The daemon lists the workspace's five threads for both:
    // they show under shop alone. shop-codex's card says no thread count,
    // has no session line and no entry that opens a thread; its "+" (the
    // agent's terminal in a new pane, not a thread) stays.
    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/agents-2.json");
    let mut a = App::new(Args { fixture: Some(fx.into()), ..Args::default() });
    a.push_data();
    let d = a.screen_data();
    assert_eq!(d["threads"]["shop-codex"]["threads"].as_array().map(Vec::len), Some(5), "the data lists them for the Codex sandbox too");
    let mut l = List::new(&d);
    for k in ["shop", "shop-codex"] {
        l.s.act("toggle_sessions", &serde_json::json!({ "name": k, "open": false }), &J::Null);
    }
    let n = l.draw(&d);
    let under = |name: &str, prefix: &str| {
        let mut v = vec![];
        keys(find(&n, &format!("sb-{name}")).unwrap_or_else(|| panic!("sb-{name}")), prefix, &mut v);
        v
    };
    let said = |name: &str| {
        let mut v = vec![];
        texts(find(&n, &format!("sb-{name}")).unwrap(), &mut v);
        v.into_iter().map(|(t, _)| t).collect::<Vec<_>>().join(" | ")
    };
    assert_eq!(under("shop", "extra-row-shop-").len(), 6, "shop: main and its five threads: {:?}", under("shop", "extra-row-"));
    assert!(under("shop-codex", "extra-row-").is_empty() && under("shop-codex", "sessions-").is_empty() && under("shop-codex", "session-add-").is_empty(), "no line under the Codex sandbox: {:?}", under("shop-codex", "extra-row-"));
    assert!(!said("shop-codex").contains("thread") && !said("shop-codex").contains("sessions"), "{}", said("shop-codex"));
    assert!(d["app"]["extras"]["sandboxes"]["shop-codex"].as_array().is_none_or(|l| l.iter().all(|e| e["id"] != "threads")), "no Threads entry on its card or in its menu");
    assert!(d["app"]["extras"]["sandboxes"]["shop"].as_array().is_some_and(|l| l.iter().any(|e| e["id"] == "threads" && e["count"] == 5)), "shop's card counts its five threads");
    assert!(find(&n, "add-shop-codex").is_some_and(|b| b.help.as_deref().is_some_and(|h| h.contains("in a new pane"))), "its + opens the agent's terminal in a new pane: kept");

    // The Codex sandbox's session, as the daemon reports it (`agent`
    // "codex", `reports` "turns", working in a turn and idle otherwise): the
    // row says its state in the list's words ("working", then "running" as
    // a Claude Code row whose session is idle), its model in OpenAI's
    // colour, and carries the OpenAI mark; a state a turn cannot have
    // ("attention") never reads "wants you" on a session with no question.
    // In GUI mode its press shows its conversation, as any row's.
    let codex_row = |state: &str, gui: bool| {
        let mut d = d.clone();
        d["sessions"].as_array_mut().unwrap().push(serde_json::json!({ "sandbox": "shop-codex", "mode": "claude", "agent": "codex", "reports": "turns", "state": state,
            "model": "gpt-5.2-codex", "effort": "high", "session_id": "cx-1", "origin": "tty", "answerable": false, "unanswerable": { "reason": "session_input" }, "ts": 1763290000002u64 }));
        if gui {
            d["app"]["base"] = "monitor".into();
        }
        // Not the selected row (its buttons show there, not the mark).
        d["app"]["selected"] = "shop".into();
        // Wide enough for the model beside the pane chip (it gives way to the chip under that).
        d["app"]["sidebar"]["w"] = 360.into();
        let mut l = List::new(&d);
        let n = l.draw(&d);
        let mut v = vec![];
        texts(find(&n, "sb-shop-codex").unwrap(), &mut v);
        let row = find(&n, "row-shop-codex").unwrap().clone();
        let mark = find(&n, "agent-mark-shop-codex").map(|m| { let mut t = vec![]; texts(m, &mut t); t.into_iter().map(|(t, _)| t).collect::<Vec<_>>().join(",") });
        (v.into_iter().map(|(t, _)| t).collect::<Vec<_>>(), row, mark, l)
    };
    let (said, row, mark, _) = codex_row("working", false);
    assert!(said.contains(&"working".to_string()) && said.contains(&"gpt-5.2-codex".to_string()) && !said.contains(&"running".to_string()), "in a turn: {said:?}");
    assert_eq!(mark.as_deref(), Some("mark-openai"));
    let help = row.help.clone().unwrap_or_default();
    assert!(help.contains("shop-codex: working, gpt-5.2-codex") && help.contains("Codex, by OpenAI") && !help.contains("Claude"), "{help}");
    let (said, _, _, _) = codex_row("idle", false);
    assert!(said.contains(&"running".to_string()) && !said.contains(&"working".to_string()) && !said.contains(&"wants you".to_string()), "idle: {said:?}");
    let (said, _, _, _) = codex_row("attention", false);
    assert!(!said.contains(&"wants you".to_string()) && said.contains(&"running".to_string()), "a turn-only session never wants you: {said:?}");
    let (_, row, _, mut l) = codex_row("working", true);
    assert!(row.help.as_deref().is_some_and(|h| h.starts_with("Show its conversation. shop-codex: working")), "{:?}", row.help);
    let out = l.s.act("open", &serde_json::json!("shop-codex"), &J::Null);
    assert!(format!("{out:?}").contains("monitor_select"), "GUI: the row's press shows its conversation: {out:?}");

    // The sessions fold answers every press, per sandbox, even while its
    // sandbox is in a pane (both are: panes 1 and 2): a press shuts that
    // sandbox's block and no other, a second press puts back what was there.
    // With the Codex sandbox (no fold of its own), then with two Claude Code
    // sandboxes on the one workspace, each listed the same five threads.
    let mut rt = rune::Runtime::new(App::new(Args { fixture: Some(fx.into()), ..Args::default() }), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 40);
    let h = |rt: &rune::Runtime<App>, sb: &str| rt.presented(&format!("sessions-block-{sb}")).map(|(r, _)| r[3]).unwrap_or(-1.0);
    let press = |rt: &mut rune::Runtime<App>, sb: &str| {
        super::tests::tap(rt, &format!("sessions-{sb}"));
        crate::test_support::rest(rt, 1.0 / 60.0, 40);
    };
    assert!(rt.presented("sessions-shop-codex").is_none() && h(&rt, "shop-codex") < 0.0, "the Codex sandbox has no fold");
    let was = h(&rt, "shop");
    assert!(was > 100.0, "shop is in pane 1: open by default ({was})");
    press(&mut rt, "shop");
    assert!(h(&rt, "shop") < 1.0, "a press shuts it though it is in a pane");
    press(&mut rt, "shop");
    assert!((h(&rt, "shop") - was).abs() < 0.5, "a second press puts back what was there");
    rt.update(|s, _| {
        let i = s.sandboxes.iter().position(|x| x.name == "shop-codex").unwrap();
        s.sandboxes[i].agent = "claude".into();
        s.sandboxes[i].extra.insert("unsupported".into(), serde_json::json!([]));
        s.push_data();
    });
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 40);
    let both = (h(&rt, "shop"), h(&rt, "shop-codex"));
    assert!(both.0 > 100.0 && both.1 > 100.0, "two Claude Code sandboxes, each its six sessions: {both:?}");
    let mut lines = vec![];
    for prefix in ["extra-row-", "sessions-", "session-add-", "thread-close-", "line-"] {
        keys(rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap().last_good.as_ref().unwrap(), prefix, &mut lines);
    }
    assert!(lines.iter().filter(|k| k.starts_with("extra-row-")).count() == 12, "{lines:?}");
    let total = lines.len();
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), total, "no key is drawn twice under the two sandboxes");
    for (sb, other) in [("shop", "shop-codex"), ("shop-codex", "shop")] {
        let before = (h(&rt, sb), h(&rt, other));
        press(&mut rt, sb);
        assert!(h(&rt, sb) < 1.0 && (h(&rt, other) - before.1).abs() < 0.5, "{sb}'s press shuts {sb} alone: {} and {}", h(&rt, sb), h(&rt, other));
        press(&mut rt, sb);
        assert!((h(&rt, sb) - before.0).abs() < 0.5 && (h(&rt, other) - before.1).abs() < 0.5, "{sb}: pressed twice, as it was");
    }

    // A sandbox shown in a pane says which (fixtures/shell/two-panes.json:
    // web-app in pane 1, docs in pane 2 and selected): its "PN" chip on line
    // 2, drawn at rest, hovered and selected, at the least width and the
    // default, before the buttons' room; hovering moves it not.
    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/two-panes.json");
    for w in [200.0_f32, crate::theme::layout::SIDEBAR_W] {
        let mut a = App::new(Args { fixture: Some(fx.into()), ..Args::default() });
        a.sidebar_live = Some(w);
        let mut rt = rune::Runtime::new(a, view, (1284.0, 816.0), rune::Env::new(true, 1.0));
        crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
        assert_eq!(rt.state.screen_data()["app"]["selected"], "docs", "docs is the selected row");
        let chips = |rt: &rune::Runtime<App>| {
            let side = rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap();
            let n = side.last_good.clone().unwrap();
            [("web-app", "P1"), ("docs", "P2")].map(|(sb, p)| {
                let c = find(&n, &format!("pane-of-{sb}")).unwrap_or_else(|| panic!("{w}: {sb}, in a pane, shows its chip"));
                assert_eq!(c.text, p, "{w}: {sb}'s chip");
                assert!(!c.reveal && !c.conceal, "{w}: {sb}'s chip is drawn at rest");
                let (r, _) = rt.presented(&format!("pane-of-{sb}")).unwrap_or_else(|| panic!("{w}: {sb}'s chip drawn"));
                let (row, _) = rt.presented(&format!("row-{sb}")).unwrap();
                assert!(r[0] >= row[0] && r[0] + r[2] <= row[0] + row[2], "{w}: {sb}'s chip {r:?} inside its row {row:?}");
                if let Some((s, _)) = rt.presented(&format!("stop-{sb}")) {
                    assert!(r[0] + r[2] <= s[0] + 0.5, "{w}: {sb}'s chip {r:?} before the buttons' room {s:?}");
                }
                r
            })
        };
        let before = chips(&rt);
        let (row, _) = rt.presented("row-web-app").unwrap();
        rt.pointer_move(row[0] + 40.0, row[1] + row[3] / 2.0);
        crate::test_support::rest(&mut rt, 1.0 / 60.0, 20);
        assert_eq!(chips(&rt), before, "{w}: hovered, the chips stay where they were");
    }

    // A chip is drawn once (fixtures/sandboxes/sessions.json: shop's main
    // session in pane 1, its lines open; api in pane 2): on the line of the
    // session its pane shows while that line is drawn, on the row when no
    // line stands for it (one session, its lines folded, Leads only).
    fn chips_of(n: &Node, p: &str, at: Option<&str>, out: &mut Vec<String>) {
        let k = key(n);
        let at = match k.as_deref() {
            Some(k) if k.starts_with("row-") || k.starts_with("extra-row-") || k.starts_with("side-line-") => Some(k),
            _ => at,
        };
        if n.text == p && matches!(n.kind, crate::luau::Kind::Badge | crate::luau::Kind::Text) {
            out.push(at.unwrap_or("?").to_string());
        }
        for c in &n.children {
            chips_of(c, p, at, out);
        }
    }
    let chips = |n: &Node, p: &str| {
        let mut v = vec![];
        chips_of(n, p, None, &mut v);
        v
    };
    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/sandboxes/sessions.json");
    let a = App::new(Args { fixture: Some(fx.into()), ..Args::default() });
    let d = a.screen_data();
    let mut l = List::new(&d);
    let n = l.draw(&d);
    let p1 = chips(&n, "P1");
    assert_eq!(p1.len(), 1, "P1 once: {p1:?}");
    assert!(p1[0].starts_with("extra-row-shop-"), "on the line of the session pane 1 shows: {p1:?}");
    assert!(find(&n, "pane-of-shop").is_none(), "not on shop's row too");
    let p2 = chips(&n, "P2");
    assert_eq!(p2.len(), 1, "P2 once: {p2:?}");
    assert!(p2[0].starts_with("extra-row-api-"), "on api's line: {p2:?}");
    assert!(find(&n, "pane-of-api").is_none());
    // A layout of one pane: api's pane is off the layout, its lines fold
    // (no longer attached), and its row carries the chip, once.
    let mut d1 = d.clone();
    d1["app"]["layout"]["panes"] = 1.into();
    let n = List::new(&d1).draw(&d1);
    assert!(find(&n, "extra-row-api-main").is_none(), "api's lines folded");
    assert_eq!(chips(&n, "P2"), ["row-api"], "folded: on the row");
    assert_eq!(chips(&n, "P1").len(), 1, "shop's still once");
    // Leads only (GUI mode), shop leading no team: no line, the row carries it.
    let mut dl = d.clone();
    dl["app"]["base"] = "monitor".into();
    dl["app"]["leads"] = serde_json::json!({ "on": true, "can": true, "leaders": ["someone-else"] });
    let n = List::new(&dl).draw(&dl);
    assert_eq!(chips(&n, "P1"), ["row-shop"], "Leads only: on the row");
}

/// The sbx 0.57 rows, a step of `only_stopped_rows_have_a_remove_button`.
fn unusable_and_pending_kit_rows() {
    use super::tests::tap;
    let fx = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/sbx-057.json");
    let mut a = App::new(Args { fixture: Some(fx.into()), ..Args::default() });
    a.push_data();
    let mut d = a.screen_data();
    let mut l = List::new(&d);
    let n = l.draw(&d);
    let ids = |n: &Node, sb: &str| -> Vec<String> { find(n, &format!("extra-sandbox-{sb}")).unwrap_or_else(|| panic!("{sb}'s menu")).items.iter().filter(|i| !i.divider).map(|i| i.id.clone()).collect() };
    // The unusable row: two menu entries, one button, the sentence.
    assert_eq!(ids(&n, "moss"), ["save-template", "remove"], "only the rescue and Remove");
    for k in ["start-moss", "add-moss", "stop-moss"] {
        assert!(find(&n, k).is_none(), "{k} is not drawn on an unusable row");
    }
    assert!(find(&n, "remove-moss").is_some(), "its Remove button");
    let word = find(&n, "unusable-moss").expect("its state word");
    assert_eq!((word.text.as_str(), word.help.as_deref()), ("unusable", Some("sbx lists 'moss' as unusable: its image is no longer in the local store")));
    let row = find(&n, "row-moss").unwrap();
    assert!(row.help.as_deref().is_some_and(|h| h.contains("its image is no longer in the local store")), "the row's help says it too");
    let sent = |l: &mut List, on: &str, arg: &J, value: &J| -> Vec<String> {
        l.s.act(on, arg, value)
            .unwrap_or_default()
            .iter()
            .map(|i| match i {
                crate::intent::Intent::Feature(f) => format!("{} {}", f.name, J::Object(f.args.clone())),
                crate::intent::Intent::Select { sandbox } => format!("select {sandbox:?}"),
                o => format!("{o:?}"),
            })
            .collect()
    };
    assert_eq!(sent(&mut l, row.on.as_deref().unwrap(), &row.arg, &J::Null), [r#"select Some("moss")"#], "a press selects it and opens nothing");
    let menu = find(&n, "extra-sandbox-moss").unwrap();
    let on = menu.on.as_deref().unwrap();
    assert_eq!(sent(&mut l, on, &menu.arg, &"save-template".into()), [r#"templates_show {"sandbox":"moss"}"#]);
    assert_eq!(sent(&mut l, on, &menu.arg, &"remove".into()), [r#"sandbox_remove {"sandbox":"moss"}"#]);
    for id in ["start", "spare", "bash", "stop", "more"] {
        assert!(sent(&mut l, on, &menu.arg, &id.into()).is_empty(), "{id} from its menu runs nothing");
    }
    assert!(sent(&mut l, "toggle", &"moss".into(), &J::Null).is_empty(), "Space starts nothing");
    // Pending kits: the entry on tidepool and lantern; none on a chat, on a
    // row without one, on the unusable row.
    for (sb, has) in [("tidepool", true), ("lantern", true), ("pebble", false), ("chat-quill", false), ("moss", false)] {
        assert_eq!(ids(&n, sb).iter().any(|i| i == "recreate-kits"), has, "{sb}: {:?}", ids(&n, sb));
    }
    let menu = find(&n, "extra-sandbox-tidepool").unwrap();
    assert!(menu.items.iter().any(|i| i.id == "recreate-kits" && i.label == "Recreate with kits…"));
    assert_eq!(sent(&mut l, menu.on.as_deref().unwrap(), &menu.arg, &"recreate-kits".into()), [r#"sandbox_recreate_kits_show {"sandbox":"tidepool"}"#]);
    // A hostile sentence is the text it is.
    for sb in d["sandboxes"].as_array_mut().unwrap() {
        if sb["name"] == "moss" {
            sb["unusable_why"] = "<b>why</b> [[Done]] **x**".into();
        }
    }
    let n = l.draw(&d);
    assert_eq!(find(&n, "unusable-moss").unwrap().help.as_deref(), Some("<b>why</b> [[Done]] **x**"));

    // In the window: nothing opens or starts moss, whoever asks; the notice
    // carries the daemon's sentence. The same intents open pebble.
    let mut rt = rune::Runtime::new(App::new(Args { fixture: Some(fx.into()), ..Args::default() }), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
    let shown = |rt: &rune::Runtime<App>| rt.state.panes.iter().filter_map(|p| p.sandbox.clone()).collect::<Vec<_>>();
    tap(&mut rt, "row-moss");
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 6);
    assert!(shown(&rt).is_empty(), "a press on the row opens nothing");
    for asked in [
        serde_json::json!({ "kind": "intent", "name": "open_terminal", "args": { "sandbox": "moss" } }),
        serde_json::json!({ "kind": "intent", "name": "open_terminal", "args": { "sandbox": "moss", "mode": "bash", "pane": "spare" } }),
        serde_json::json!({ "kind": "intent", "name": "start_sandbox", "args": { "sandbox": "moss" } }),
    ] {
        rt.update(|s, _| {
            s.notice = None;
            for i in crate::intent::parse(&asked).unwrap() {
                s.run_intent("test", i);
            }
        });
        assert!(shown(&rt).is_empty(), "{asked}: refused");
        let said = rt.state.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        assert_eq!(said, "moss is unusable: sbx lists 'moss' as unusable: its image is no longer in the local store. Save it as a template or remove it.", "{asked}");
    }
    rt.update(|s, _| {
        for i in crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": "open_terminal", "args": { "sandbox": "pebble" } })).unwrap() {
            s.run_intent("test", i);
        }
    });
    assert_eq!(shown(&rt), ["pebble"], "a usable sandbox opens as before");
    // The menu's entry opens the dialog; its button opens the core's
    // confirmation, and nothing runs before Confirm.
    rt.update(|s, _| {
        for i in crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": "sandbox_recreate_kits_show", "args": { "sandbox": "tidepool" } })).unwrap() {
            s.run_intent("sandboxes", i);
        }
    });
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 12);
    assert_eq!(rt.state.feats.modal.as_ref().map(|m| m.0.as_str()), Some("recreate-kits"));
    tap(&mut rt, "rk-confirm");
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 6);
    let dlg = rt.state.feats.dialog.as_ref().expect("the core's confirmation opened");
    assert_eq!(dlg.title, "Recreate tidepool with its kits?");
    assert!(dlg.running.is_none(), "nothing runs before Confirm");
}

/// One press raises the removal intent for that sandbox: the core's
/// Confirm names it, and nothing runs until Confirm is pressed.
#[test]
fn a_press_asks_for_the_confirmation_and_removes_nothing() {
    use super::tests::tap;
    let mut rt = rune::Runtime::new(app(), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
    assert!(rt.state.feats.dialog.is_none());
    tap(&mut rt, "remove-atlas-ops");
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 6);
    let d = rt.state.feats.dialog.as_ref().expect("the core's confirmation opened");
    assert_eq!(d.title, "Remove atlas-ops?");
    assert!(d.running.is_none(), "nothing runs on the first press");
    assert!(rt.state.screen_data()["sandboxes"].as_array().unwrap().iter().any(|s| s["name"] == "atlas-ops"), "atlas-ops is still listed");
    // A drag selecting its first line runs nothing; Escape still cancels with the selection present.
    rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| s.on_key(ev, tx));
    let (l, _) = rt.presented("cf-line-0").expect("its first line");
    rt.pointer_move(l[0] + 1.0, l[1] + l[3] * 0.5);
    rt.pointer_down(l[0] + 1.0, l[1] + l[3] * 0.5);
    for k in 1..=6 {
        rt.pointer_move(l[0] + 1.0 + 15.0 * k as f32, l[1] + l[3] * 0.5);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(l[0] + 91.0, l[1] + l[3] * 0.5);
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 4);
    assert!(rt.selected_text().is_some(), "the line selects");
    assert!(rt.state.feats.dialog.as_ref().is_some_and(|d| d.running.is_none()), "a drag answers nothing");
    rt.key(KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 6);
    assert!(rt.state.feats.dialog.is_none(), "Escape cancels it");
    assert!(rt.state.screen_data()["sandboxes"].as_array().unwrap().iter().any(|s| s["name"] == "atlas-ops"), "and nothing ran");
    // Again, a line selected: Tab reaches Confirm as before, and Enter there confirms.
    tap(&mut rt, "remove-atlas-ops");
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 6);
    let (l, _) = rt.presented("cf-line-0").expect("its first line");
    rt.pointer_move(l[0] + 1.0, l[1] + l[3] * 0.5);
    rt.pointer_down(l[0] + 1.0, l[1] + l[3] * 0.5);
    rt.pointer_move(l[0] + 80.0, l[1] + l[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(l[0] + 80.0, l[1] + l[3] * 0.5);
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 4);
    assert!(rt.selected_text().is_some());
    let mut walked = vec![];
    for _ in 0..8 {
        rt.key(KeyEvent { key: rune::Key::Tab, mods: rune::Mods::default() });
        rt.frame(1.0 / 60.0);
        let f = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
        walked.push(f.clone().unwrap_or_default());
        if f.as_deref() == Some("cf-confirm") {
            break;
        }
    }
    assert_eq!(walked.last().map(String::as_str), Some("cf-confirm"), "Tab walked {walked:?}");
    assert!(walked.iter().all(|k| k.starts_with("cf-") && !k.starts_with("cf-line") && k != "cf-title"), "only the dialog's controls: {walked:?}");
    rt.key(KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.feats.dialog.as_ref().is_some_and(|d| d.running.is_some()), "Enter on Confirm confirmed: the removal runs: {:?}", rt.state.feats.dialog.as_ref().map(|d| (d.running, d.error.clone())));
}

/// A 60-character name ends in an ellipsis; the buttons stay inside the
/// row and the row inside the sidebar, at the narrowest width and the default.
#[test]
fn a_long_name_never_pushes_the_remove_button_out() {
    let long = "a".repeat(60);
    let fx = fixture_renamed(&long);
    for w in [200.0_f32, crate::theme::layout::SIDEBAR_W] {
        let mut a = App::new(Args { fixture: Some(fx.clone()), ..Args::default() });
        a.sidebar_live = Some(w);
        let mut rt = rune::Runtime::new(a, view, (1284.0, 816.0), rune::Env::new(true, 1.0));
        crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
        let (list, _) = rt.presented("sidebar").expect("the sidebar drawn");
        let (row, _) = rt.presented(&format!("row-{long}")).expect("the long row drawn");
        let (rm, _) = rt.presented(&format!("remove-{long}")).unwrap_or_else(|| panic!("remove button drawn at {w}"));
        assert!(row[0] >= list[0] - 0.5 && row[0] + row[2] <= list[0] + list[2] + 0.5, "row {row:?} in sidebar {list:?} at {w}");
        assert!(rm[0] >= row[0] - 0.5 && rm[0] + rm[2] <= row[0] + row[2] + 0.5, "button {rm:?} in row {row:?} at {w}");
        assert!(rm[2] > 8.0, "the button keeps its size: {rm:?}");
    }
    let _ = std::fs::remove_file(fx);
}

/// Twenty sandboxes, stopped ones included, draw within the Luau budgets.
#[test]
fn twenty_sandboxes_draw_within_the_budgets() {
    let a = app();
    let mut d = a.screen_data();
    let mut extra = vec![];
    for i in 0..20 - d["sandboxes"].as_array().unwrap().len().min(20) {
        let mut sb = d["sandboxes"].as_array().unwrap().iter().find(|s| s["status"] == "stopped").unwrap().clone();
        sb["name"] = format!("filler-{i}").into();
        extra.push(sb);
    }
    d["sandboxes"].as_array_mut().unwrap().extend(extra);
    assert!(d["sandboxes"].as_array().unwrap().len() >= 20);
    let n = List::new(&d).draw(&d);
    let mut r = vec![];
    keys(&n, "remove-", &mut r);
    assert!(r.len() >= 10, "{}", r.len());
}

/// One recipe for every sandbox (the person's screenshot: a lone stopped
/// sandbox last in the list drew no card). A team leader (fjord, three
/// sessions), lone running sandboxes, a group of stopped ones and a lone
/// stopped one last: rows of one kind have the same x and width and their
/// names one x. Out of a group a stack starts at the list's inset (the
/// filter field's x) plus only the focus ring's room, no tree column:
/// nothing to hang from (the person's "room to take back at the left");
/// in a group it keeps the tree's lead for the group's line, no more. At
/// 264 pt and at the least width, 200.
#[test]
fn every_sandbox_has_the_same_x_and_width_and_its_name_one_x() {
    for win in [1284.0f32, 600.0] {
        every_sandbox_lines_up(win);
    }
}

fn every_sandbox_lines_up(win: f32) {
    let lead = crate::theme::tree::LEAD;
    let mut a = app();
    a.feats.data.insert("leads".into(), serde_json::json!(["fjord"]));
    let mut rt = rune::Runtime::new(a, view, (win, 2400.0), rune::Env::new(true, 1.0));
    crate::test_support::rest(&mut rt, 1.0 / 60.0, 30);
    let side = rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap();
    let n = side.last_good.clone().unwrap();
    let list = find_list(&n).expect("the list");
    // (sandbox, the block it sits in at the list's top)
    let mut cards: Vec<(String, String)> = vec![];
    for b in &list.children {
        let k = key(b).unwrap_or_default();
        let mut v = vec![];
        keys(b, "row-", &mut v);
        cards.extend(v.into_iter().map(|r| (r[4..].to_string(), k.clone())));
    }
    let names: Vec<&str> = cards.iter().map(|c| c.0.as_str()).collect();
    for want in ["fjord", "cobalt", "ember", "atlas-api"] {
        assert!(names.contains(&want), "{want} in {names:?}");
    }
    let (last, last_block) = cards.last().unwrap();
    assert!(last_block.starts_with("block-ungrouped"), "the last one is out of a group: {last_block}");
    let sbs = rt.state.screen_data()["sandboxes"].clone();
    let status = |n: &str| sbs.as_array().unwrap().iter().find(|s| s["name"] == n).map(|s| s["status"].clone()).unwrap();
    assert_eq!(status(last), "stopped", "{last} last");
    assert_eq!(status("atlas-api"), "stopped");
    let sidebar = rt.state.sidebar_w();
    assert_eq!(sidebar, if win > 1000.0 { crate::theme::layout::SIDEBAR_W } else { crate::theme::layout::SIDEBAR_MIN });
    // The list's inset: the sidebar less its padding, the filter field's
    // box (the title's row and the field above have it too).
    let (side_r, _) = rt.presented("sidebar").expect("the sidebar");
    assert!((side_r[2] - sidebar).abs() < 0.5, "{win}: the sidebar {side_r:?}");
    let pad = crate::theme::layout::SIDEBAR_PAD;
    let field = [side_r[0] + pad, side_r[1], side_r[2] - 2.0 * pad, side_r[3]];
    let mut kinds: [Option<([f32; 4], f32)>; 2] = [None, None];
    for (sb, block) in &cards {
        let grouped = !block.starts_with("block-ungrouped");
        let (r, _) = rt.presented(&format!("sb-{sb}")).unwrap_or_else(|| panic!("{sb}'s stack drawn"));
        let (t, _) = rt.presented(&format!("name-{sb}")).unwrap_or_else(|| panic!("{sb}'s name drawn"));
        // Its x and width: the list's inset, plus the lead in a group.
        let inset = if grouped { lead } else { crate::theme::tree::INSET };
        assert!((r[0] - (field[0] + inset)).abs() < 0.5 && (r[2] - (field[2] - inset)).abs() < 0.5, "{win} {sb} (grouped {grouped}): {r:?}, the field {field:?}");
        let (f, fx) = *kinds[grouped as usize].get_or_insert((r, t[0]));
        assert!((r[0] - f[0]).abs() < 0.5 && (r[2] - f[2]).abs() < 0.5, "{sb}'s stack {r:?}, the first of its kind {f:?}");
        assert!((t[0] - fx).abs() < 0.5, "{sb}'s name at {}, the first of its kind at {fx}", t[0]);
    }
    // Both kinds drawn, their names a lead apart.
    let [Some((_, out)), Some((_, inn))] = kinds else { panic!("{win}: both kinds: {cards:?}") };
    assert!((inn - out - (lead - crate::theme::tree::INSET)).abs() < 0.5, "{win}: names at {out} and {inn}");
}
