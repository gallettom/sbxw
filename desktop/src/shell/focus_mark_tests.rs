//! The focused pane and its sidebar row, marked together in one colour
//! (sandboxes.luau `lit_of`, `App::pane_focus_color`), from the one record
//! of focus (`App.focused`, `focused` on one of `data.app.panes`); and a
//! press on a row or a session line whose session is already in a pane of
//! the window focuses that pane and opens nothing (run_intent's
//! OpenTerminal). Through the App in Rune's runtime, the list pressed as a
//! person does. Fixture: fixtures/shell/order.json (invented names).

use super::*;
use crate::client::{BusEvent, TermEvent, TermInput, TerminalConn, Wake, WakeRoute};
use crate::luau::Node;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/order.json");

/// A daemon that counts the terminals asked of it, each one live.
struct Counting(Arc<AtomicUsize>);

impl Daemon for Counting {
    fn describe(&self) -> String {
        "counting".into()
    }
    fn sandboxes(&self) -> anyhow::Result<Vec<Sandbox>> {
        Ok(vec![])
    }
    fn stop_sandbox(&self, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
    fn open_terminal(&self, _: &TerminalRequest, _: Wake) -> anyhow::Result<TerminalConn> {
        self.0.fetch_add(1, SeqCst);
        let (ev_tx, events) = mpsc::channel::<TermEvent>();
        let (input, in_rx) = mpsc::channel::<TermInput>();
        std::mem::forget((ev_tx, in_rx));
        Ok(TerminalConn { events, input })
    }
    fn subscribe(&self, _: &mut dyn FnMut(BusEvent) -> bool) -> anyhow::Result<()> {
        Ok(())
    }
}

/// A pane: its sandbox, its thread, Bash or the agent.
type P<'a> = (&'a str, Option<&'a str>, Mode);

struct Rig {
    rt: rune::Runtime<App>,
    opened: Arc<AtomicUsize>,
}

/// One page of live terminals as `panes` say (`per` to a page), pane 1
/// focused, the list as wide as `sidebar`.
fn rig(panes: &[P], per: usize, sidebar: Option<f32>) -> Rig {
    let mut a = App::new(Args { fixture: Some(FIXTURE.into()), ..Args::default() });
    a.store = store::Store::memory();
    super::tests::set_panes(&mut a, &panes.iter().map(|p| Some(p.0)).collect::<Vec<_>>());
    let wake: Wake = Arc::new(|| {});
    a.waker = Some(wake.clone());
    let opened = Arc::new(AtomicUsize::new(0));
    for (i, (_, thread, mode)) in panes.iter().enumerate() {
        let (ev_tx, events) = mpsc::channel::<TermEvent>();
        let (input, in_rx) = mpsc::channel::<TermInput>();
        std::mem::forget((ev_tx, in_rx));
        let mut t = TerminalState::new(TerminalConn { events, input });
        t.id = (i + 1).to_string();
        a.panes[i].thread = thread.map(str::to_string);
        a.panes[i].mode = *mode;
        a.panes[i].term = Some(t);
        a.panes[i].wake = Some(WakeRoute::new(wake.clone()));
    }
    a.sidebar_live = sidebar;
    a.run_intent("test", Intent::Pages(PageOp::Per(per)));
    a.focused = 0;
    let rt = rune::Runtime::new(a, view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    let mut r = Rig { rt, opened: opened.clone() };
    r.settle();
    // The fixture's link came up and put its own daemon in: ours again,
    // once it has (the link comes up once).
    r.rt.update(move |s, _| s.daemon = Some(Arc::new(Counting(opened))));
    r
}

impl Rig {
    fn settle(&mut self) {
        let pace = crate::test_support::Pace { dt: 1.0 / 60.0, tick: 0.0, quiet: 30, poll_first: true };
        crate::test_support::settle_with(&mut self.rt, &mut 0.0, pace);
    }

    /// A press in the middle of what `key` names, as a person's.
    fn press(&mut self, key: &str) {
        let (r, _) = self.rt.presented(key).unwrap_or_else(|| panic!("{key} drawn"));
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.rt.frame(1.0 / 60.0);
        self.settle();
    }

    fn focus(&mut self, i: usize) {
        self.rt.update(|s, _| s.focus_pane(i));
        self.settle();
    }

    fn list(&self) -> Node {
        self.rt.state.screens.iter().find(|s| s.name == "sandboxes").unwrap().last_good.clone().expect("the list drawn")
    }

    /// What the list marks as the focused pane's, named as its marks were
    /// (`lit-row-<name>`, `lit-line-<name>-<id>`): the rows and session lines
    /// resting on the hover ground (`hover-subtle`), the only ones that do at
    /// rest (sandboxes.luau: no bar, the ground and the pane chip).
    fn lit(&self) -> Vec<String> {
        lit_in(&self.list())
    }

    /// The sandbox rows marked.
    fn lit_rows(&self) -> Vec<String> {
        self.lit().into_iter().filter(|k| k.starts_with("lit-row-")).collect()
    }

    /// The focused pane's row once a press selected it: on the selected
    /// ground (`elevated`), which says both, and no row on the hover one.
    fn pressed_row(&self) -> Option<String> {
        fn walk(n: &Node, v: &mut Vec<String>) {
            if let Some(r) = n.key.as_deref().and_then(|k| k.strip_prefix("row-")) {
                if n.selected && n.style.fill == theme::color_value("elevated") {
                    v.push(r.to_string());
                }
            }
            n.children.iter().for_each(|c| walk(c, v));
        }
        let mut v = vec![];
        walk(&self.list(), &mut v);
        assert!(v.len() <= 1 && self.lit_rows().is_empty(), "one row selected, none on the hover ground: {v:?} {:?}", self.lit_rows());
        v.pop()
    }

    fn opened(&self) -> usize {
        self.opened.load(SeqCst)
    }

    /// The panes (1-based) whose border is at full strength: typing goes there.
    fn lines(&self) -> Vec<usize> {
        (1..=self.rt.state.panes.len()).filter(|n| self.rt.presented(&format!("pane-{n}-keys")).is_some()).collect()
    }

    /// Pane `n`'s keys state: its border at full strength, on the pane's
    /// edges, over its quiet border (the last focused pane's), in the same
    /// colour; no line of its own on the bottom edge any more.
    fn line_fits(&self, n: usize) {
        let (l, _) = self.rt.presented(&format!("pane-{n}-keys")).unwrap_or_else(|| panic!("pane {n}'s keys border drawn"));
        let (p, _) = self.rt.presented(&format!("pane-{n}")).unwrap();
        let (f, _) = self.rt.presented(&format!("pane-{n}-focus")).unwrap_or_else(|| panic!("pane {n}'s border"));
        assert!(l.iter().zip(p).all(|(a, b)| (a - b).abs() < 0.5), "on the pane's edges: {l:?} {p:?}");
        assert!(f.iter().zip(p).all(|(a, b)| (a - b).abs() < 0.5), "the quiet border under it: {f:?} {p:?}");
        assert!(self.rt.presented(&format!("pane-{n}-keys-band")).is_none(), "no bottom line");
        assert!(theme::stroke::FOCUSED > theme::stroke::HAIRLINE, "full strength is heavier than the quiet border");
    }

    fn shows(&self, i: usize) -> (Option<String>, Option<String>) {
        let p = &self.rt.state.panes[i];
        (p.sandbox.clone(), p.thread.clone())
    }
}

fn keys(n: &Node, prefix: &str, out: &mut Vec<String>) {
    if let Some(k) = crate::screen::key_of(n).filter(|k| k.starts_with(prefix)) {
        out.push(k);
    }
    for c in &n.children {
        keys(c, prefix, out);
    }
}

use crate::test_support::find_by_key_of as find;

const A: Mode = Mode::Agent;

/// The rows and session lines of `list` on the hover ground, by the marks' names.
fn lit_in(list: &Node) -> Vec<String> {
    fn walk(n: &Node, ground: Option<u32>, v: &mut Vec<String>) {
        if let Some(k) = &n.key {
            if n.style.fill.is_some() && n.style.fill == ground && !n.selected {
                if let Some(r) = k.strip_prefix("row-") {
                    v.push(format!("lit-row-{r}"));
                } else if let Some(r) = k.strip_prefix("extra-row-") {
                    v.push(format!("lit-line-{r}"));
                }
            }
        }
        for c in &n.children {
            walk(c, ground, v);
        }
    }
    let mut v = vec![];
    walk(list, theme::color_value("hover-subtle"), &mut v);
    v
}

/// Rule: the focused pane's row, and only it, is marked: it rests on the
/// hover ground (the pane's colour is its border's), follows the focus, at
/// the narrowest list too, does not move the name beside it, and a hostile
/// sandbox name marks its own row alone. One block per rig.
#[test]
fn the_focused_pane_s_row_alone_is_marked_in_its_colour() {
    let mut bad = vec![];
    bad.extend(crate::test_support::row("focusing_a_pane_marks_its_row_and_only_it_in_the_pane_colour", || {
        let mut r = rig(&[("cobalt", None, A), ("ember", None, A), ("ivy", None, A)], 4, None);
        assert_eq!(r.lit(), ["lit-row-cobalt"], "pane 1 focused at the start");
        assert_eq!(find(&r.list(), "row-cobalt").unwrap().style.fill, theme::color_value("hover-subtle"));
        assert_eq!(find(&r.list(), "row-ember").unwrap().style.fill, None, "a row not focused rests on the ground");
        // cobalt has no workspace: the accent, as the pane's border.
        let accent = theme::color_value("accent").unwrap();
        assert_eq!(r.rt.state.pane_focus_color(0), accent);
        // The pane's border: on the focused pane alone, drawn over its bar
        // and its terminal (what is at its side and its foot is the border),
        // its top the top line in the same colour.
        let frames = |r: &Rig| (1..=3).filter(|n| r.rt.presented(&format!("pane-{n}-focus")).is_some()).collect::<Vec<_>>();
        let on_edge = |r: &Rig, n: usize| {
            let (p, _) = r.rt.presented(&format!("pane-{n}")).unwrap();
            [(p[0] + 0.5, p[1] + p[3] / 2.0), (p[0] + p[2] / 2.0, p[1] + p[3] - 0.5)].map(|(x, y)| r.rt.element_at(x, y).and_then(|e| e.key().map(str::to_string)).unwrap_or_default())
        };
        assert_eq!(frames(&r), [1], "pane 1's border alone");
        assert_eq!(on_edge(&r, 1), ["pane-1-focus", "pane-1-focus"], "over the bar and the terminal");
        assert_eq!(r.rt.state.pane_line(0), accent, "its top line in the border's colour");
        // It moves at once, motion on (theme::still): the frame after the
        // focus moved, pane 2's border is whole and pane 1's gone, not fading.
        r.rt.update(|s, _| s.focus_pane(1));
        r.rt.frame(1.0 / 60.0);
        let ring = |r: &Rig, n: usize| {
            let k = format!("pane-{n}-focus");
            r.rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k.as_str())).map(|e| e.opacity)
        };
        assert!(ring(&r, 2).is_some_and(|o| o > 0.99), "pane 2's border whole at once: {:?}", ring(&r, 2));
        assert_eq!(ring(&r, 1), None, "pane 1's border gone at once");
        r.settle();
        assert_eq!(r.lit(), ["lit-row-ember"], "pane 2 focused: its row, and only it");
        assert_eq!(frames(&r), [2], "the border moved to pane 2");
        assert_ne!(r.rt.state.pane_line(0), accent, "pane 1's line is the neutral one again");
        // ember's workspace gives it a group colour: the pane's border takes it.
        let c = r.rt.state.group_colors()["ember"];
        assert_eq!(r.rt.state.pane_focus_color(1), c);
        assert_eq!(find(&r.list(), "row-cobalt").unwrap().style.fill, None, "cobalt's row is back on the ground");
        // A press in pane 3 (the core's focus follows it): the mark follows too.
        r.press("pane-3");
        assert_eq!(r.rt.state.focused, 2);
        assert_eq!(r.lit(), ["lit-row-ivy", "lit-line-ivy-main"], "ivy has two sessions: its row and the main one's line");
    }));
    bad.extend(crate::test_support::row("at_the_narrowest_list_the_mark_stays_inside_its_row", || {
        let r = rig(&[("ember", None, A), ("atlas-web", Some("search"), A)], 4, Some(layout::SIDEBAR_MIN));
        let (row, _) = r.rt.presented("row-ember").expect("the row");
        let (side, _) = r.rt.presented("sidebar").expect("the sidebar");
        assert_eq!(r.lit(), ["lit-row-ember"], "marked at the narrowest list");
        assert!(row[0] >= side[0] && row[0] + row[2] <= side[0] + side[2] + 0.5, "its ground inside the list: {row:?} in {side:?}");
    }));
    bad.extend(crate::test_support::row("the_mark_beside_the_name_does_not_move_the_name", || {
        let mut r = rig(&[("cobalt", None, A), ("fjord", None, A)], 4, None);
        let x = |r: &Rig, k: &str| r.rt.presented(k).unwrap().0[0];
        let (cobalt, fjord) = (x(&r, "name-cobalt"), x(&r, "name-fjord"));
        r.focus(1);
        assert!((x(&r, "name-cobalt") - cobalt).abs() < 0.5 && (x(&r, "name-fjord") - fjord).abs() < 0.5, "the names keep their x");
    }));
    bad.extend(crate::test_support::row("a_hostile_sandbox_name_in_the_focused_pane_makes_no_control", || {
        let hostile = "x\" on=\"remove\" arg=\"cobalt\nrow-cobalt";
        let mut a = App::new(Args { fixture: Some(FIXTURE.into()), ..Args::default() });
        a.store = store::Store::memory();
        let mut sb = a.sandboxes.iter().find(|s| s.name == "cobalt").unwrap().clone();
        sb.name = hostile.into();
        a.sandboxes.push(sb);
        super::tests::set_panes(&mut a, &[Some(hostile), Some("cobalt")]);
        a.focused = 0;
        a.push_data();
        let list = a.screens.iter().find(|s| s.name == "sandboxes").unwrap().last_good.clone().unwrap();
        assert_eq!(lit_in(&list), [format!("lit-row-{hostile}")], "its own row marked, cobalt's not");
        assert_eq!(find(&list, &format!("row-{hostile}")).unwrap().on.as_deref(), Some("open"), "the row's own press, nothing the name made");
    }));
    bad.extend(crate::test_support::row("the_pane_whose_terminal_takes_the_keys_alone_shows_the_line_and_it_follows_the_keyboard", || {
        let mut r = rig(&[("cobalt", None, A), ("ember", None, A), ("fjord", None, A)], 4, None);
        let sizes = |r: &Rig| r.rt.state.panes.iter().map(|p| p.term.as_ref().unwrap().size).collect::<Vec<_>>();
        let grids = sizes(&r);
        assert_eq!(r.lines(), [1], "pane 1 has the keyboard at the start");
        r.line_fits(1);
        // Each way of moving the focus moves the line, at once.
        r.focus(1);
        assert_eq!(r.lines(), [2], "the core focused pane 2");
        r.press("name-fjord");
        assert_eq!(r.lines(), [3], "fjord's row: its pane");
        r.line_fits(3);
        r.press("pane-1");
        assert_eq!(r.lines(), [1], "a press in pane 1");
        // The pane-switch shortcut (the window's chord with a terminal focused).
        let mods = if cfg!(target_os = "macos") { rune::Mods { logo: true, ..Default::default() } } else { rune::Mods { ctrl: true, shift: true, ..Default::default() } };
        // As main.rs hands the window's keys over (its `on_key`).
        r.rt.update(|s, tx| assert!(s.on_key(&KeyEvent { key: Key::Command('2'), mods }, tx), "the chord taken"));
        r.settle();
        assert_eq!(r.lines(), [2], "the chord for pane 2");
        // The grid's rows and columns never change with the line.
        assert_eq!(sizes(&r), grids, "no terminal resized when the focus moved");
        // The keyboard elsewhere: no pane shows the line; it comes back after.
        r.press("filter");
        r.rt.update(|_, tx| assert_eq!(tx.focused(), Some("filter")));
        assert!(r.lines().is_empty(), "the list's filter field has the keyboard");
        assert_eq!(r.rt.state.focused, 1, "the last focused pane stays pane 2 (its border, its row's mark)");
        assert!(r.rt.presented("pane-2-focus").is_some(), "the keyboard elsewhere: pane 2 keeps its quiet border");
        r.press("pane-2");
        assert_eq!(r.lines(), [2]);
        r.rt.update(|s, _| s.palette_open());
        r.settle();
        assert!(r.lines().is_empty(), "the palette is open");
        r.rt.update(|s, _| s.palette = None);
        r.settle();
        r.press("pane-2");
        assert_eq!(r.lines(), [2], "the palette closed, the pane pressed");
        r.rt.update(|s, _| {
            let f = App::feature_of("network").unwrap();
            let c = crate::feat::Confirm::new("Save a secret", crate::feat::Call::post("/api/x", serde_json::json!({}), "x")).secret("Token", "value");
            s.feature_actions(f, "network", vec![c.into_action()]);
        });
        r.settle();
        assert!(r.rt.state.feats.dialog.is_some());
        assert!(r.lines().is_empty(), "a Confirm is open");
        r.rt.update(|s, _| s.feats.dialog = None);
        r.settle();
        r.rt.update(|_, tx| tx.focus("grid-2", false));
        r.settle();
        assert_eq!(r.lines(), [2], "the dialog closed and the grid has the keyboard again");
        r.rt.window_focus(false);
        r.settle();
        assert!(r.lines().is_empty(), "another window is the active one");
        r.rt.window_focus(true);
        r.settle();
        assert_eq!(r.lines(), [2], "the window is active again");
        // A closed terminal takes no keys: no line on it.
        r.rt.update(|s, _| s.panes[1].term.as_mut().unwrap().status = "closed: exit".into());
        r.settle();
        assert!(r.lines().is_empty(), "pane 2's terminal is closed");
        r.rt.update(|s, _| s.panes[1].term.as_mut().unwrap().status = "connected".into());
        r.settle();
        // A pane closed: the line goes to the pane that takes the focus.
        r.press("pane-2-close");
        let f = r.rt.state.focused;
        assert_eq!(r.lines(), [f + 1], "the pane focused after the close");
        assert!(r.rt.state.panes[f].term.is_some());
    }));
    bad.extend(crate::test_support::row("after_the_kanban_closes_the_terminal_has_the_keyboard_and_no_ring_around_it", || {
        // The Kanban over the panes, closed by Escape and by its button: the
        // grid has the keyboard back (Rune's focus, from the keyboard), the
        // pane shows its border and the keys border, and nothing of the
        // focus colour is drawn around the terminal (Rune's default ring was).
        let mut r = rig(&[("cobalt", None, A)], 4, None);
        for way in ["Escape", "the button"] {
            r.press("top-kanban");
            assert!(r.rt.state.screen_shown("kanban"), "{way}: the Kanban up");
            if way == "Escape" {
                r.rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
                r.settle();
            } else {
                r.press("top-kanban");
            }
            assert!(!r.rt.state.screen_shown("kanban"), "{way}: closed");
            let els = r.rt.elements();
            let g = els.iter().find(|e| !e.exiting && e.key.as_deref() == Some("grid-1")).expect("the grid");
            assert!(g.focused, "{way}: the terminal has the keyboard");
            assert_eq!(r.lines(), [1], "{way}: the keys border on its pane");
            assert!(r.rt.presented("pane-1-focus").is_some(), "{way}: its border");
            // Rune reports no ring through elements(): the grid opts out
            // (terminal::view, no_focus_ring), the shots show it.
            assert!(g.focus_visible, "{way}: from the keyboard, where Rune's default ring would show");
        }
    }));
    bad.extend(crate::test_support::row("the_line_is_half_the_pane_and_centred_at_another_pane_size", || {
        let mut r = rig(&[("cobalt", None, A), ("ember", None, A)], 2, None);
        r.line_fits(1);
        r.focus(1);
        assert_eq!(r.lines(), [2]);
        r.line_fits(2);
    }));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Rule: a press on a sandbox's row focuses the pane already showing its
/// session (on another page too: that page shows) and opens nothing; a
/// sandbox in no pane, or in another mode, opens in the focused pane as
/// before. One block per rig.
#[test]
fn a_row_press_focuses_the_pane_showing_its_session_and_opens_nothing() {
    let mut bad = vec![];
    bad.extend(crate::test_support::row("a_row_press_on_a_sandbox_in_pane_3_focuses_pane_3_and_opens_nothing", || {
        let mut r = rig(&[("cobalt", None, A), ("ember", None, A), ("fjord", None, A)], 4, None);
        let (n0, panes0) = (r.opened(), r.rt.state.panes.len());
        r.press("name-fjord");
        assert_eq!(r.rt.state.focused, 2, "pane 3 has the focus");
        assert_eq!(r.opened(), n0, "no terminal asked of the daemon");
        assert_eq!(r.rt.state.panes.len(), panes0, "no pane added");
        assert_eq!(r.shows(0).0.as_deref(), Some("cobalt"), "pane 1 kept what it showed");
        assert_eq!(r.pressed_row().as_deref(), Some("fjord"), "pressed: fjord's row, selected");
    }));
    bad.extend(crate::test_support::row("a_row_press_on_a_sandbox_in_no_pane_opens_it_in_the_focused_pane_as_before", || {
        let mut r = rig(&[("cobalt", None, A), ("ember", None, A)], 4, None);
        r.focus(1);
        let n0 = r.opened();
        r.press("name-ivy");
        assert_eq!(r.opened(), n0 + 1, "one terminal opened");
        assert_eq!(r.rt.state.focused, 1);
        assert_eq!(r.shows(1).0.as_deref(), Some("ivy"), "in the focused pane");
        assert_eq!(r.lit(), ["lit-line-ivy-main"], "ivy has two sessions: the main one's line");
        assert_eq!(r.pressed_row().as_deref(), Some("ivy"), "and its row, pressed: selected");
    }));
    bad.extend(crate::test_support::row("the_same_sandbox_in_another_mode_is_not_the_same_session", || {
        // fjord's shell in pane 2: a press on its row opens its agent in the
        // focused pane, as before.
        let mut r = rig(&[("cobalt", None, A), ("fjord", None, Mode::Bash)], 4, None);
        let n0 = r.opened();
        r.press("name-fjord");
        assert_eq!(r.opened(), n0 + 1);
        assert_eq!(r.rt.state.focused, 0);
        assert_eq!(r.shows(0).0.as_deref(), Some("fjord"));
    }));
    bad.extend(crate::test_support::row("a_pane_on_another_page_of_the_window_is_shown_and_focused", || {
        let mut r = rig(&[("cobalt", None, A), ("ember", None, A), ("fjord", None, A)], 2, None);
        let fjord = r.rt.state.panes.iter().find(|p| p.sandbox.as_deref() == Some("fjord")).unwrap().uid;
        let page = r.rt.state.pages.page_of(fjord).unwrap();
        assert_ne!(r.rt.state.pages.current, page, "fjord starts on the other page");
        let n0 = r.opened();
        r.press("name-fjord");
        assert_eq!(r.rt.state.pages.current, page, "its page shows");
        assert_eq!(r.rt.state.panes[r.rt.state.focused].uid, fjord, "its pane has the focus");
        assert_eq!(r.opened(), n0);
        assert_eq!(r.pressed_row().as_deref(), Some("fjord"));
    }));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Rule: a sandbox in two panes (its main session and a thread) marks its
/// row and the session line of the focused one, and a press on the row or a
/// session line focuses the pane that shows it, opening nothing. Rows on
/// one rig.
#[test]
fn a_sandbox_in_two_panes_marks_and_focuses_the_session_shown() {
    let mut r = rig(&[("atlas-web", None, A), ("atlas-web", Some("search"), A), ("cobalt", None, A)], 4, None);
    let mut bad = vec![];
    bad.extend(crate::test_support::row("a_sandbox_in_two_panes_marks_its_row_and_the_session_line_of_the_focused_one", || {
        let c = r.rt.state.group_colors()["atlas-web"];
        // The main session's pane focused: the row and the line "main" on
        // the hover ground (a session wants you: the row keeps its word).
        assert_eq!(r.lit(), ["lit-row-atlas-web", "lit-line-atlas-web-main"]);
        // The thread's pane focused: the same row, the thread's line instead.
        r.focus(1);
        assert_eq!(r.lit(), ["lit-row-atlas-web", "lit-line-atlas-web-search"]);
        assert_eq!(r.rt.state.pane_focus_color(1), c, "both panes of the group in its colour");
        // From pane 3, the row leads to the pane of its main session.
        r.focus(2);
        let n0 = r.opened();
        r.press("name-atlas-web");
        assert_eq!((r.rt.state.focused, r.opened()), (0, n0));
    }));
    bad.extend(crate::test_support::row("a_session_line_focuses_the_pane_that_shows_that_thread", || {
        r.focus(2);
        let n0 = r.opened();
        r.press("extra-row-atlas-web-search");
        assert_eq!(r.rt.state.focused, 1, "the thread's pane");
        assert_eq!(r.opened(), n0, "nothing opened");
        assert_eq!(r.shows(2).0.as_deref(), Some("cobalt"));
        // The row was pressed in the block before: selected, its ground says it.
        assert_eq!(r.lit(), ["lit-line-atlas-web-search"]);
        assert_eq!(r.pressed_row().as_deref(), Some("atlas-web"));
    }));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

