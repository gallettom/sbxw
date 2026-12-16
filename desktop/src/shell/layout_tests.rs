//! The pages, the pager and moving panes, in the app and in Rune's runtime:
//! nothing a move does reopens a terminal or sends more than one size.

use super::*;
use crate::client::{TermEvent, TermInput, TerminalConn};
use std::sync::mpsc;

/// The app in Rune's runtime with live terminals on one page, one per name,
/// whose input we read. Each terminal's event sender is kept alive (its
/// socket stays open).
pub(super) struct Rig {
    pub rt: rune::Runtime<App>,
    pub inputs: Vec<(Uid, mpsc::Receiver<TermInput>)>,
    pub events: Vec<mpsc::Sender<TermEvent>>,
    pub clock: f64,
}

impl Rig {
    pub fn new(names: &[&str], w: f32, h: f32) -> Rig {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/two-panes.json");
        let mut a = App::new(Args { fixture: Some(fixture.into()), ..Args::default() });
        let opt: Vec<Option<&str>> = names.iter().map(|n| Some(*n)).collect();
        super::tests::set_panes(&mut a, &opt);
        let (mut inputs, mut events) = (vec![], vec![]);
        for i in 0..names.len() {
            let (ev_tx, ev_rx) = mpsc::channel();
            let (in_tx, in_rx) = mpsc::channel();
            let mut t = TerminalState::new(TerminalConn { events: ev_rx, input: in_tx });
            t.id = (i + 1).to_string();
            a.panes[i].term = Some(t);
            inputs.push((a.panes[i].uid, in_rx));
            events.push(ev_tx);
        }
        let mut rt = rune::Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
        rt.on_key = Some(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| s.on_key(ev, tx));
        let mut r = Rig { rt, inputs, events, clock: 0.0 };
        r.settle();
        r.take();
        r
    }

    /// Frames for about a second of the app's clock (resizes are debounced).
    pub fn settle(&mut self) {
        for _ in 0..40 {
            self.clock += 0.03;
            self.rt.frame(0.03);
        }
    }

    /// The sizes each terminal sent since the last call, by pane id.
    pub fn take(&mut self) -> HashMap<Uid, Vec<(u16, u16)>> {
        let mut out = HashMap::new();
        for (u, rx) in &self.inputs {
            let v: Vec<(u16, u16)> = rx.try_iter().filter_map(|i| if let TermInput::Resize { cols, rows } = i { Some((cols, rows)) } else { None }).collect();
            out.insert(*u, v);
        }
        out
    }

    /// Each terminal's identity (its generation, which a new terminal changes).
    pub fn generations(&self) -> HashMap<Uid, String> {
        self.rt.state.panes.iter().filter_map(|p| p.term.as_ref().map(|t| (p.uid, t.fit_key().rsplit_once("-g").unwrap().1.to_string()))).collect()
    }

    pub fn names(&self) -> Vec<Vec<String>> {
        let s = &self.rt.state;
        s.pages.list.iter().map(|p| p.tile.order().iter().map(|u| s.pane_by_uid(*u).and_then(|p| p.sandbox.clone()).unwrap_or_default()).collect()).collect()
    }

    pub fn op(&mut self, op: PageOp) {
        self.rt.update(|s, _| {
            s.run_intent("test", Intent::Pages(op));
            s.push_data();
        });
        self.settle();
    }

    /// After a rearrangement: every terminal is the one it was (same
    /// generation, input still open), and each sent at most one size.
    pub fn check_kept(&mut self, before: &HashMap<Uid, String>, what: &str) {
        assert_eq!(&self.generations(), before, "{what}: a terminal was recreated");
        for (u, sizes) in self.take() {
            assert!(sizes.len() <= 1, "{what}: pane {u} sent {} sizes: {sizes:?}", sizes.len());
        }
        for p in &self.rt.state.panes {
            if let Some(t) = &p.term {
                assert!(!t.status.starts_with("closed"), "{what}: {} closed", p.uid);
            }
        }
    }
}

/// Rule: pages turn and panes move without recreating, reconnecting or
/// resizing a terminal: moves of panes and pages, a hidden page (its
/// terminal running, no size sent), Ctrl+Tab turning pages even in a
/// terminal and sending it nothing. One block per rig.
#[test]
fn pages_turn_and_panes_move_without_touching_a_terminal() {
    let mut bad = vec![];
    bad.extend(crate::test_support::row("moving_panes_and_pages_never_recreates_or_reconnects_a_terminal", || {
        let mut r = Rig::new(&["a", "b", "c", "d"], 1284.0, 816.0);
        let before = r.generations();
        assert_eq!(before.len(), 4);
        let steps: Vec<(&str, PageOp)> = vec![
            ("tabs", PageOp::View(true)),
            ("page 3", PageOp::Show(2)),
            ("next page", PageOp::Step(1)),
            ("grid", PageOp::View(false)),
            ("2 per page", PageOp::Per(2)),
            ("to page 1", PageOp::ToPage { pane: Some(2), page: Some(0) }),
            ("gather", PageOp::Gather),
            ("move right", PageOp::Move { pane: Some(0), to: "right".into() }),
            ("rotate", PageOp::Rotate(Some(0))),
            ("dock down", PageOp::Move { pane: Some(0), to: "down".into() }),
            ("to a new page", PageOp::ToPage { pane: Some(0), page: None }),
            ("equalise", PageOp::Equalise),
            ("close a page", PageOp::Close(Some(1))),
        ];
        for (what, op) in steps {
            r.op(op);
            let keep: HashMap<Uid, String> = before.iter().filter(|(u, _)| r.rt.state.index_of(**u).is_some()).map(|(u, g)| (*u, g.clone())).collect();
            r.check_kept(&keep, what);
        }
        // The page closed took its panes' views (their terminals' sockets); the
        // others are the same four minus those.
        assert!(r.rt.state.panes.iter().filter(|p| p.term.is_some()).count() < 4);
    }));
    bad.extend(crate::test_support::row("a_hidden_page_keeps_its_terminal_running_and_sends_no_size", || {
        let mut r = Rig::new(&["a", "b"], 1284.0, 816.0);
        r.op(PageOp::Per(1));
        assert_eq!(r.names(), [vec!["a"], vec!["b"]]);
        let sizes = r.take();
        assert!(sizes.values().all(|v| v.len() <= 1), "{sizes:?}");
        // Page 2 shows, page 1 hidden: its terminal still takes output.
        r.op(PageOp::Show(1));
        let a = r.rt.state.panes[0].uid;
        r.rt.update(|s, _| s.panes[0].term.as_mut().unwrap().feed(b"still here"));
        r.settle();
        assert!(r.rt.state.pane_by_uid(a).unwrap().term.as_ref().unwrap().visible_text().contains("still here"));
        assert!(r.take().values().all(|v| v.len() <= 1), "b fits once to its page");
        // Back and forth: the same sizes as before, nothing sent.
        r.op(PageOp::Show(0));
        r.op(PageOp::Show(1));
        assert!(r.take().values().all(|v| v.is_empty()));
    }));
    bad.extend(crate::test_support::row("ctrl_tab_turns_pages_even_in_a_terminal_and_sends_it_nothing", || {
        let mut r = Rig::new(&["a", "b", "c"], 1284.0, 816.0);
        r.op(PageOp::Per(1));
        r.op(PageOp::Show(0));
        // The terminal's grid has the keyboard.
        let k = r.rt.state.panes[0].term.as_ref().unwrap().key("grid");
        r.rt.update(|_, tx| tx.focus(k.clone(), false));
        r.settle();
        let typed = |r: &mut Rig| -> Vec<u8> {
            r.inputs.iter().flat_map(|(_, rx)| rx.try_iter().filter_map(|i| if let TermInput::Bytes(b) = i { Some(b) } else { None }).flatten().collect::<Vec<u8>>()).collect()
        };
        let key = |r: &mut Rig, shift: bool| {
            r.rt.key(KeyEvent { key: Key::Tab, mods: rune::Mods { ctrl: true, shift, ..Default::default() } });
            r.settle();
        };
        key(&mut r, false);
        assert_eq!(r.rt.state.pages.current, 1);
        key(&mut r, false);
        assert_eq!(r.rt.state.pages.current, 2);
        key(&mut r, false);
        assert_eq!(r.rt.state.pages.current, 0, "round");
        key(&mut r, true);
        assert_eq!(r.rt.state.pages.current, 2, "back");
        assert_eq!(typed(&mut r), b"", "no Tab reached a terminal");
        // A plain Tab in the terminal is still the program's.
        let k = r.rt.state.panes[2].term.as_ref().unwrap().key("grid");
        r.rt.update(|_, tx| tx.focus(k.clone(), false));
        r.settle();
        r.rt.key(KeyEvent { key: Key::Tab, mods: rune::Mods::default() });
        r.settle();
        assert_eq!(typed(&mut r), b"\t");
        // Cmd/Ctrl+1 is the current page's first pane.
        assert_eq!(r.rt.state.focused, 2);
    }));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_pager_shows_pages_and_fits_from_720_to_1800() {
    for w in [720.0, 900.0, 1284.0, 1800.0] {
        let names: Vec<String> = (0..9).map(|i| format!("sandbox-number-{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut r = Rig::new(&refs[..4], w, 480.0f32.max(w * 0.6));
        r.rt.update(|s, _| {
            // Five more on further pages (no terminals: their names suffice).
            for n in &names[4..] {
                let id = s.fresh();
                let mut p = Pane::empty(id);
                p.sandbox = Some(n.clone());
                s.panes.push(p);
                let e: std::collections::HashSet<Uid> = std::collections::HashSet::new();
                s.pages.place(id, &|x| e.contains(&x));
            }
            s.sync_panes(None);
            s.run_intent("test", Intent::Pages(PageOp::Per(1)));
            s.run_intent("test", Intent::Pages(PageOp::Show(5)));
            s.push_data();
        });
        r.settle();
        let s = &r.rt.state;
        assert_eq!(s.pages.list.len(), 9);
        let (pr, _) = r.rt.presented("pager").unwrap();
        let (a, b) = s.pager_fit();
        assert!((a..b).contains(&5), "{w}: the current page's tab is shown ({a}..{b})");
        for k in a..b {
            let (t, _) = r.rt.presented(&format!("page-{}", k + 1)).unwrap_or_else(|| panic!("{w}: tab {} not drawn", k + 1));
            assert!(t[0] >= pr[0] - 0.5 && t[0] + t[2] <= pr[0] + pr[2] + 0.5, "{w}: tab {} {t:?} out of the pager {pr:?}", k + 1);
        }
        for key in ["page-new", "pager-to-window-now", "pager-view-tabs", "pager-view-grid", "pager-per"] {
            let (t, _) = r.rt.presented(key).unwrap_or_else(|| panic!("{w}: {key}"));
            assert!(t[0] + t[2] <= pr[0] + pr[2] + 0.5 && t[0] >= pr[0] - 0.5, "{w}: {key} {t:?} out of {pr:?}");
        }
        if b - a < 9 {
            assert!(r.rt.presented("pager-more").is_some(), "{w}: the hidden tabs have their menu");
            assert!(s.drawn("pager-more"));
        }
        // The button sits after the tabs (and "+"), before the view switch.
        let (d, _) = r.rt.presented("pager-to-window-now").unwrap();
        let (plus, _) = r.rt.presented("page-new").unwrap();
        let (sw, _) = r.rt.presented("pager-view-tabs").unwrap();
        assert!(d[0] >= plus[0] + plus[2] - 0.5 && d[0] + d[2] <= sw[0] + 0.5, "{w}: the button between + {plus:?} and the switch {sw:?}: {d:?}");
        let (t, _) = r.rt.presented(&format!("page-{}", s.pages.current + 1)).unwrap();
        assert!(t[0] + t[2] <= d[0] + 0.5, "{w}: the current tab {t:?} is not pushed under the button {d:?}");
        eprintln!("pager at {w}: tabs {a}..{b} of 9");
    }
}

#[test]
fn the_pager_menu_sets_the_count_and_tabs_show_pages() {
    let mut r = Rig::new(&["a", "b", "c", "d"], 1284.0, 816.0);
    super::tests::tap(&mut r.rt, "pager-per");
    assert!(r.rt.state.drawn("pager-per-list"));
    super::tests::tap(&mut r.rt, "pager-per-2");
    r.settle();
    assert_eq!(r.names(), [vec!["a", "b"], vec!["c", "d"]]);
    super::tests::tap(&mut r.rt, "page-2");
    assert_eq!(r.rt.state.pages.current, 1);
    super::tests::tap(&mut r.rt, "pager-view-tabs");
    r.settle();
    assert_eq!(r.rt.state.pages.list.len(), 4);
    assert_eq!(r.rt.state.panes[r.rt.state.focused].sandbox.as_deref(), Some("c"), "the focused terminal's page shows");
    super::tests::tap(&mut r.rt, "pager-view-grid");
    r.settle();
    assert_eq!(r.rt.state.pages.per, 2, "Grid goes back to the last count above one");
    assert_eq!(r.names(), [vec!["a", "b"], vec!["c", "d"]], "and to the grid's pages");
    // Raising the count moves nothing; Gather does.
    super::tests::tap(&mut r.rt, "pager-per");
    super::tests::tap(&mut r.rt, "pager-per-4");
    assert_eq!(r.rt.state.pages.list.len(), 2);
    super::tests::tap(&mut r.rt, "pager-per");
    super::tests::tap(&mut r.rt, "pager-gather");
    r.settle();
    assert_eq!(r.names(), [vec!["a", "b", "c", "d"]]);
    // "+": a new empty page, shown; closing it goes back.
    super::tests::tap(&mut r.rt, "page-new");
    assert_eq!((r.rt.state.pages.list.len(), r.rt.state.pages.current), (2, 1));
    assert!(r.rt.presented("pane-5-empty").is_some(), "the new page's empty pane");
    r.settle();
    super::tests::tap(&mut r.rt, "page-2-close");
    assert_eq!(r.rt.state.pages.list.len(), 1);
    // Closing a page closes its views, never the sessions (no stop is asked).
    super::tests::tap(&mut r.rt, "page-1-close");
    assert!(r.rt.state.panes.iter().all(|p| p.sandbox.is_none()));
    assert!(r.rt.state.sandboxes.iter().all(|s| !s.status.starts_with("stopping")));
}

#[test]
fn pages_persist_and_the_old_layout_migrates() {
    // The old fixed layout (a fixture's panes/split/open): one page, the same
    // panes in the same arrangement.
    let a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/design-4.json", env!("CARGO_MANIFEST_DIR"))), ..Args::default() });
    assert_eq!(a.pages.list.len(), 1);
    let ids = a.pages.cur().tile.order();
    assert_eq!(a.pages.cur().tile, tiling::default(&ids, false), "the old 4-pane grid");
    // Saved, then brought back: a stopped sandbox's pane is left out and its
    // page closes the gap; nothing is started for it.
    let mut a = App::new(Args { fixture: Some(format!("{}/fixtures/shell/two-panes.json", env!("CARGO_MANIFEST_DIR"))), ..Args::default() });
    let running: Vec<String> = a.sandboxes.iter().filter(|s| s.status == "running").map(|s| s.name.clone()).collect();
    let stopped: Vec<String> = a.sandboxes.iter().filter(|s| s.status == "stopped").map(|s| s.name.clone()).collect();
    assert!(running.len() >= 2 && !stopped.is_empty(), "the fixture has both: {running:?} {stopped:?}");
    let names: Vec<Option<&str>> = vec![Some(&running[0]), Some(&stopped[0]), Some(&running[1])];
    super::tests::set_panes(&mut a, &names);
    a.run_intent("test", Intent::Pages(PageOp::Per(2)));
    a.run_intent("test", Intent::Pages(PageOp::Rotate(Some(0))));
    let saved = a.store.get("layout").clone();
    assert_eq!(saved["per"], 2);
    assert_eq!(saved["pages"].as_array().unwrap().len(), 2);
    assert_eq!(saved["panes"][1]["sandbox"], stopped[0].as_str());
    let mut b = App::new(Args { fixture: Some(format!("{}/fixtures/shell/two-panes.json", env!("CARGO_MANIFEST_DIR"))), ..Args::default() });
    b.panes.iter_mut().for_each(|p| p.clear());
    b.restore = Some(saved);
    b.restore_layout();
    let got: Vec<Vec<Option<String>>> = b.pages.list.iter().map(|p| p.tile.order().iter().map(|u| b.pane_by_uid(*u).unwrap().sandbox.clone()).collect()).collect();
    assert_eq!(got, [vec![Some(running[0].clone())], vec![Some(running[1].clone())]], "the stopped sandbox's pane did not come back");
    assert_eq!(b.pages.per, 2);
    assert!(b.expect.is_empty(), "nothing is being started");
}

impl Rig {
    /// A point in the empty part of pane `n`'s bar (right of its name).
    fn bar_point(&self, n: usize) -> (f32, f32) {
        let (r, _) = self.rt.presented(&format!("pane-{n}-grip")).unwrap_or_else(|| panic!("pane {n}'s grip"));
        (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
    }

    fn rect(&self, key: &str) -> [f32; 4] {
        self.rt.presented(key).unwrap_or_else(|| panic!("{key} drawn")).0
    }

    /// Presses pane `n`'s bar and moves the pointer to `to` in steps; does not release.
    fn drag_to(&mut self, n: usize, to: (f32, f32)) {
        let (x, y) = self.bar_point(n);
        self.rt.pointer_down(x, y);
        self.rt.frame(0.016);
        for k in 1..=6 {
            let f = k as f32 / 6.0;
            self.rt.pointer_move(x + (to.0 - x) * f, y + (to.1 - y) * f);
            self.rt.frame(0.016);
        }
    }

    fn release(&mut self, at: (f32, f32)) {
        self.rt.pointer_up(at.0, at.1);
        self.rt.frame(0.016);
        self.settle();
    }

    fn zone(&self) -> Option<drag::Zone> {
        self.rt.state.drag.as_ref().and_then(|d| d.zone)
    }
}

/// Each kind of drop zone, its preview, the drop, and a cancel; nothing
/// recreated, at most one size per terminal, no key or click to a terminal.
#[test]
fn dragging_a_pane_by_its_bar_shows_zones_and_drops_once() {
    let mut r = Rig::new(&["a", "b", "c"], 1284.0, 816.0);
    let before = r.generations();
    let typed = |r: &Rig| -> usize { r.inputs.iter().map(|(_, rx)| rx.try_iter().filter(|i| matches!(i, TermInput::Bytes(_))).count()).sum() };
    let uid = |r: &Rig, name: &str| r.rt.state.panes.iter().find(|p| p.sandbox.as_deref() == Some(name)).unwrap().uid;
    // A press on the bar that does not travel only focuses its pane.
    let (x, y) = r.bar_point(2);
    r.rt.pointer_down(x, y);
    r.rt.pointer_up(x + 1.0, y);
    r.settle();
    assert_eq!(r.rt.state.panes[r.rt.state.focused].sandbox.as_deref(), Some("b"));
    assert!(r.rt.state.drag.is_none());
    // a | b over c. Drag a over b's bottom half: split, preview = b's bottom half.
    let b = r.rect("pane-2");
    let to = (b[0] + b[2] / 2.0, b[1] + b[3] * 0.9);
    r.drag_to(1, to);
    assert_eq!(r.zone(), Some(drag::Zone::Split { target: uid(&r, "b"), side: Side::Bottom }));
    let p = r.rect("drag-preview");
    assert!((p[1] - (b[1] + b[3] / 2.0)).abs() < 2.0 && (p[3] - b[3] / 2.0).abs() < 2.0, "preview {p:?} is b's bottom half of {b:?}");
    assert!(r.rt.presented("drag-ghost").is_some());
    assert_eq!(r.names(), [vec!["a", "b", "c"]], "nothing changes before the drop");
    assert!(r.take().values().all(|v| v.is_empty()), "no size while dragging");
    r.release(to);
    let t = &r.rt.state.pages.cur().tile;
    assert_eq!(t.order(), [uid(&r, "b"), uid(&r, "a"), uid(&r, "c")], "a went under b: b, a stacked, then c");
    assert!(r.rt.presented("drag-preview").is_none());
    r.check_kept(&before, "split");
    // Swap: a over c's middle.
    let n_a = r.rt.state.index_of(uid(&r, "a")).unwrap() + 1;
    let c = r.rect(&format!("pane-{}", r.rt.state.index_of(uid(&r, "c")).unwrap() + 1));
    let to = (c[0] + c[2] / 2.0, c[1] + c[3] / 2.0);
    r.drag_to(n_a, to);
    assert_eq!(r.zone(), Some(drag::Zone::Swap { target: uid(&r, "c") }));
    let p = r.rect("drag-preview");
    assert!((p[2] - c[2]).abs() < 2.0 && (p[3] - c[3]).abs() < 2.0, "swap preview is c whole");
    r.release(to);
    r.check_kept(&before, "swap");
    // Dock: c along the page's right edge.
    let area = r.rect("page-area");
    let n_c = r.rt.state.index_of(uid(&r, "c")).unwrap() + 1;
    let to = (area[0] + area[2] - 6.0, area[1] + area[3] / 2.0);
    r.drag_to(n_c, to);
    assert_eq!(r.zone(), Some(drag::Zone::Dock { side: Side::Right }));
    r.release(to);
    assert!(r.rt.state.pages.cur().tile.spans(uid(&r, "c"), Side::Right));
    r.check_kept(&before, "dock");
    // Cancel: Escape mid-drag puts nothing anywhere.
    let shape = r.rt.state.pages.cur().tile.clone();
    let b = r.rect(&format!("pane-{}", r.rt.state.index_of(uid(&r, "b")).unwrap() + 1));
    let to = (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
    let n_c = r.rt.state.index_of(uid(&r, "c")).unwrap() + 1;
    r.drag_to(n_c, to);
    assert!(r.zone().is_some());
    r.rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() });
    r.rt.frame(0.016);
    r.release(to);
    assert_eq!(r.rt.state.pages.cur().tile, shape, "Escape cancelled the drop");
    // A drop outside any zone (the sidebar) changes nothing either.
    let side = r.rect("sidebar");
    let to = (side[0] + 40.0, side[1] + 200.0);
    r.drag_to(n_c, to);
    assert_eq!(r.zone(), None);
    r.release(to);
    assert_eq!(r.rt.state.pages.cur().tile, shape);
    // The pager's "+": a new page with that pane, shown.
    let plus = r.rect("page-new");
    let to = (plus[0] + plus[2] / 2.0, plus[1] + plus[3] / 2.0);
    r.drag_to(n_c, to);
    assert_eq!(r.zone(), Some(drag::Zone::NewPage));
    r.release(to);
    assert_eq!(r.rt.state.pages.list.len(), 2);
    assert_eq!(r.rt.state.pages.current, 1);
    r.check_kept(&before, "new page");
    // Back onto page 1 by its tab.
    r.settle();
    let tab = r.rect("page-1");
    let to = (tab[0] + tab[2] / 2.0, tab[1] + tab[3] / 2.0);
    let n = r.rt.state.index_of(uid(&r, "c")).unwrap() + 1;
    r.drag_to(n, to);
    assert_eq!(r.zone(), Some(drag::Zone::Page { page: 0, full: false }));
    r.release(to);
    assert_eq!(r.rt.state.pages.list.len(), 1, "the emptied page went");
    assert_eq!(r.rt.state.pages.current, 0);
    r.check_kept(&before, "to page 1");
    assert_eq!(typed(&r), 0, "no key or click reached a terminal");
}

/// Rule: the pane menu moves, rotates and sends to a page; Gather shows
/// only when it would move something; Tabs then Grid puts the grid back.
/// One block per rig.
#[test]
fn the_pane_menu_gather_and_tabs_then_grid_move_panes_as_asked() {
    let mut bad = vec![];
    // The pane menu's moves: the keyboard way to the same places.
    bad.extend(crate::test_support::row("the_pane_menu_moves_rotates_and_sends_to_a_page", || {
        let mut r = Rig::new(&["a", "b", "c"], 1284.0, 816.0);
        let before = r.generations();
        super::tests::tap(&mut r.rt, "pane-2-more");
        assert!(r.rt.state.drawn("pane-2-rotate") && r.rt.state.drawn("pane-2-move-left"));
        // b and c are stacked on the right: rotate makes them side by side.
        super::tests::tap(&mut r.rt, "pane-2-rotate");
        r.settle();
        match r.rt.state.pages.cur().tile.at("b") {
            Some(Tile::Split { dir, .. }) => assert_eq!(*dir, tiling::Dir::Row, "landscape to portrait"),
            other => panic!("{other:?}"),
        }
        r.check_kept(&before, "rotate");
        // Move left: a and b trade places.
        let b = r.rt.state.panes.iter().position(|p| p.sandbox.as_deref() == Some("b")).unwrap() + 1;
        super::tests::tap(&mut r.rt, &format!("pane-{b}-more"));
        super::tests::tap(&mut r.rt, &format!("pane-{b}-move-left"));
        r.settle();
        assert_eq!(r.names(), [vec!["b", "a", "c"]]);
        r.check_kept(&before, "move left");
        // At the left edge, Move left is off (it spans the whole left side).
        assert!(r.rt.state.pane_moves(0).iter().any(|m| m.key == "pane-1-move-left" && m.op.is_none()));
        super::tests::tap(&mut r.rt, "pane-1-more");
        super::tests::tap(&mut r.rt, "pane-1-to-new-page");
        r.settle();
        assert_eq!(r.names(), [vec!["a", "c"], vec!["b"]]);
        r.check_kept(&before, "to a new page");
    }));
    // Raising N by hand pulls nothing back, and says it can: "Gather" shows
    // beside the number while gathering would move something.
    bad.extend(crate::test_support::row("gather_shows_when_it_would_move_something", || {
        let mut r = Rig::new(&["a", "b", "c"], 1284.0, 816.0);
        assert!(!r.rt.state.gather_would_move() && r.rt.presented("pager-gather-now").is_none());
        r.op(PageOp::Per(1));
        assert!(!r.rt.state.gather_would_move(), "tabs: nothing to gather");
        r.op(PageOp::Per(4));
        assert_eq!(r.names().len(), 3, "raising N moves nothing by itself");
        assert!(r.rt.state.gather_would_move() && r.rt.presented("pager-gather-now").is_some());
        super::tests::tap(&mut r.rt, "pager-gather-now");
        r.settle();
        assert_eq!(r.names(), [vec!["a", "b", "c"]]);
        assert!(r.rt.presented("pager-gather-now").is_none());
    }));
    // Tabs, then Grid: the grid's pages and tilings come back as they were,
    // the same terminals (no reconnect), at most one size each.
    bad.extend(crate::test_support::row("tabs_then_grid_puts_the_grid_back", || {
        let mut r = Rig::new(&["a", "b", "c", "d", "e"], 1284.0, 816.0);
        // A grid of our own: 3 per page, the first page rotated.
        r.op(PageOp::Per(3));
        r.op(PageOp::Show(0));
        r.op(PageOp::Rotate(Some(0)));
        let grid: Vec<Tile> = r.rt.state.pages.list.iter().map(|p| p.tile.clone()).collect();
        let names = r.names();
        let before = r.generations();
        r.take();
        r.op(PageOp::View(true));
        assert_eq!(r.rt.state.pages.list.len(), 5, "tabs: one per page");
        r.check_kept(&before, "to tabs");
        r.op(PageOp::Show(3));
        r.op(PageOp::View(false));
        assert_eq!(r.rt.state.pages.list.iter().map(|p| p.tile.clone()).collect::<Vec<_>>(), grid, "the same pages and tilings");
        assert_eq!(r.names(), names);
        r.check_kept(&before, "back to grid");
        // A terminal closed while in Tabs: its room closes; the rest as they were.
        r.op(PageOp::View(true));
        let b = r.rt.state.pages.list[1].tile.order()[0];
        r.rt.update(|s, _| {
            let i = s.index_of(b).unwrap();
            s.remove_pane(i);
        });
        r.settle();
        r.op(PageOp::View(false));
        assert_eq!(r.names(), [vec!["a", "c"], vec!["d", "e"]]);
    }));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn dividers_keep_the_least_size_and_double_press_equalises() {
    let mut r = Rig::new(&["a", "b"], 1284.0, 816.0);
    let h = r.rect("panes-handle");
    let (x, y) = (h[0] + h[2] / 2.0, h[1] + h[3] / 2.0);
    r.rt.pointer_down(x, y);
    r.rt.frame(0.016);
    r.rt.pointer_move(0.0, y);
    r.rt.frame(0.016);
    r.rt.pointer_up(0.0, y);
    r.settle();
    let a = r.rect("pane-1");
    assert!((a[2] - tiling::MIN_W).abs() < 2.0, "pane 1 stops at its least width: {a:?}");
    // At its least width the keys border (pane 1 has the keyboard) is
    // on the pane's edges, inside it, clear of the divider.
    // (This rig runs no poll: two, as main.rs would: the focus hand-off, then the line.)
    r.rt.update(|s, _| s.focus_pane(0));
    for _ in 0..2 {
        r.rt.update(|s, tx| {
            s.poll(0.0, tx);
        });
        r.rt.frame(0.016);
    }
    let (l, h) = (r.rect("pane-1-keys"), r.rect("panes-handle"));
    assert!(l.iter().zip(a).all(|(x, y)| (x - y).abs() < 0.5), "the pane's edges: {l:?} in {a:?}");
    assert!(l[0] + l[2] <= h[0] || l[0] >= h[0] + h[2], "clear of the divider: {l:?} {h:?}");
    assert!(r.rt.presented("pane-2-keys").is_none(), "pane 2 has no keys border");
    for (_, sizes) in r.take() {
        assert!(sizes.len() <= 2, "the divider's live fit is debounced: {sizes:?}");
    }
    // Pane 1 empty at that width: its view stays inside the pane (the title
    // and the line wrap, the buttons are their icons alone, still the least
    // target); a short pane drops the icon, then the line (shell.rs, `empty_fit`).
    r.rt.update(|s, _| {
        let uid = s.panes[0].uid;
        s.panes[0] = Pane::empty(uid);
        s.push_data();
    });
    r.settle();
    assert_eq!(empty_view(&r, "at the least width", false), ["icon", "title", "line"], "a tall pane shows it all");
    r.rt.set_viewport((1284.0, 320.0), 1.0);
    r.settle();
    assert!(!empty_view(&r, "short, at the least width", false).contains(&"icon"), "a short pane drops the icon first");
    r.rt.set_viewport((1284.0, 816.0), 1.0);
    r.settle();
    // Double press: equal again.
    let h = r.rect("panes-handle");
    let (x, y) = (h[0] + h[2] / 2.0, h[1] + h[3] / 2.0);
    for _ in 0..2 {
        r.rt.pointer_down(x, y);
        r.rt.pointer_up(x, y);
        r.rt.frame(0.05);
    }
    r.settle();
    let (a, b) = (r.rect("pane-1"), r.rect("pane-2"));
    assert!((a[2] - b[2]).abs() < 2.0, "equal: {a:?} {b:?}");
    // Half the window: the empty pane's buttons have their labels, side by side.
    assert_eq!(empty_view(&r, "at half the window", true), ["icon", "title", "line"]);
    let row: Vec<f32> = ["pane-1-new", "pane-1-palette"].iter().filter_map(|k| r.rt.presented(k)).map(|(b, _)| b[1]).collect();
    assert!(row.windows(2).all(|y| (y[0] - y[1]).abs() < 0.5), "side by side: {row:?}");
}

/// What empty pane 1 shows of its icon, title and line, checking each part
/// and its buttons inside the pane, one under the other, the buttons on the
/// least target (their icons alone when not `labelled`), and that a part
/// goes only after the ones that go before it (the icon, then the line).
fn empty_view(r: &Rig, what: &str, labelled: bool) -> Vec<&'static str> {
    let a = r.rect("pane-1");
    let inside = |b: [f32; 4]| b[0] >= a[0] - 0.5 && b[0] + b[2] <= a[0] + a[2] + 0.5 && b[1] >= a[1] - 0.5 && b[1] + b[3] <= a[1] + a[3] + 0.5;
    let shown: Vec<&'static str> = ["icon", "title", "line"].into_iter().filter(|p| r.rt.presented(&format!("pane-1-empty-{p}")).is_some()).collect();
    let boxes: Vec<(&str, [f32; 4])> = shown.iter().copied().chain(["actions"]).map(|p| (p, r.rect(&format!("pane-1-empty-{p}")))).collect();
    for (k, (p, b)) in boxes.iter().enumerate() {
        assert!(inside(*b), "{what}: the {p} {b:?} out of the pane {a:?}");
        if let Some((q, c)) = boxes.get(k + 1) {
            assert!(b[1] + b[3] <= c[1] + 0.5, "{what}: the {p} {b:?} runs into the {q} {c:?}");
        }
    }
    let has = |p: &str| shown.contains(&p);
    assert!((!has("icon") || has("line")) && (!has("line") || has("title")), "{what}: {shown:?} goes out of order");
    let mut buttons = 0;
    for key in ["pane-1-new", "pane-1-palette"] {
        let Some((b, _)) = r.rt.presented(key) else { continue };
        buttons += 1;
        assert!(inside(b) && b[2] >= layout::CONTROL_H - 0.5 && b[3] >= layout::CONTROL_H - 0.5, "{what}: {key} {b:?} in the pane {a:?}");
        assert_eq!(b[2] > layout::CONTROL_H + 0.5, labelled, "{what}: {key} {b:?}, labelled: {labelled}");
    }
    assert!(buttons >= 1, "{what}: the palette's button stays");
    shown
}

/// A session line's "+" (desktop-netfilter: `open_terminal {sandbox,
/// thread, pane = "spare"}` from the sandboxes screen) with the page full:
/// the session goes to the next page with room, else a new page, and no
/// open pane is ever replaced (the old rule replaced the least recently
/// used one when all four were full).
#[test]
fn a_spare_open_from_a_screen_never_replaces_an_open_pane() {
    let mut r = Rig::new(&["a", "b", "c", "d"], 1284.0, 816.0);
    let before = r.generations();
    let plus = |r: &mut Rig, thread: &str| {
        let t = thread.to_string();
        r.rt.update(move |s, _| {
            let i = Intent::OpenTerminal { sandbox: "web-app".into(), mode: Mode::Agent, thread: Some(t), pane: PaneTarget::Spare, start: crate::intent::ThreadStart::default() };
            crate::screen::Host::intents(s, "sandboxes", vec![i]);
        });
        r.settle();
    };
    plus(&mut r, "t1");
    assert_eq!(r.names(), [vec!["a", "b", "c", "d"], vec!["web-app"]], "page 1 full: a new page");
    assert_eq!(r.rt.state.pages.current, 1);
    r.check_kept(&before, "first +");
    // Back on page 1 (still full): the next page with room, page 2.
    r.op(PageOp::Show(0));
    plus(&mut r, "t2");
    assert_eq!(r.names(), [vec!["a", "b", "c", "d"], vec!["web-app", "web-app"]]);
    assert_eq!(r.rt.state.pages.current, 1);
    // Room on the current page: it stays there.
    r.op(PageOp::Show(0));
    r.op(PageOp::Per(6));
    plus(&mut r, "t3");
    assert_eq!(r.rt.state.pages.current, 0);
    assert_eq!(r.names()[0], ["a", "b", "c", "d", "web-app"]);
    r.check_kept(&before, "+ with room");
    assert!(r.rt.state.notice.as_ref().map_or(true, |n| !n.0.contains("least recently used")));
}

/// Design rule (the user's): every modal, at a narrow window (420 pt) and a
/// wide one (1284 pt): no keyed element of the modal's screen lies outside
/// the modal's rectangle (a field's button pushed out of its row, a row
/// wider than the card), and a screen sized by its content gets a card no
/// taller than it needs. The cases are split in three tests (they run side
/// by side, and a failure names its fixture and modal); each case is a
/// fresh app per size, drawn until its card stops moving (reduced motion:
/// no entrance to wait out), as before.
fn modal_cases(group: &str) -> Vec<(std::path::PathBuf, J)> {
    fn fixtures(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                fixtures(&p, out);
            } else if p.extension().is_some_and(|x| x == "json") {
                let v: J = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(J::Null);
                if v["app"]["modal"].is_array() {
                    out.push(p);
                }
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    // (fixture, intent opening the modal: none when the fixture opens it).
    let mut list: Vec<(std::path::PathBuf, J)> = vec![];
    match group {
        "fixtures" => {
            let mut found = vec![];
            fixtures(&root, &mut found);
            list.extend(found.into_iter().map(|p| (p, J::Null)));
            list.push((root.join("envfile/basic.json"), J::Null));
        }
        "setup" => {
            for f in ["setup/full.json", "setup/errors.json"] {
                for tab in crate::feat::setup::SECTIONS {
                    list.push((root.join(f), serde_json::json!({ "kind": "intent", "name": "open_modal", "args": { "screen": "setup", "arg": tab } })));
                }
            }
            // The Accounts form on each kind that draws other fields
            // (`acts`: the screen's own actions, run once it is open).
            for kind in ["gateway", "bedrock", "vertex", "openai_api_key", "gemini_api_key"] {
                let open = serde_json::json!({ "kind": "intent", "name": "open_modal", "args": { "screen": "setup", "arg": "secrets" } });
                list.push((root.join("setup/full.json"), serde_json::json!({ "intent": open, "acts": [["setup", "acct_kind", kind]] })));
            }
        }
        "create" => {
            for f in ["create/workspace-full.json", "create/workspace-errors.json", "create/chat.json"] {
                for d in ["chooser", "workspace", "chat"] {
                    list.push((root.join(f), serde_json::json!({ "kind": "intent", "name": "create_open", "args": { "dialog": d } })));
                }
            }
        }
        _ => unreachable!(),
    }
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list
}

/// Checks one group of [`modal_cases`]: how many elements it checked, and
/// what it found outside its card.
fn check_modal_cases(group: &str) -> (usize, Vec<String>) {
    fn keys(n: &crate::luau::Node, out: &mut Vec<String>) {
        if let Some(k) = crate::screen::key_of(n) {
            out.push(k);
        }
        n.children.iter().for_each(|c| keys(c, out));
    }
    let list = modal_cases(group);
    let mut bad = vec![];
    let mut checked = 0;
    for (path, open) in &list {
        let (open, acts) = match open.get("acts") {
            Some(acts) => (&open["intent"], acts.as_array().cloned().unwrap_or_default()),
            None => (open, vec![]),
        };
        for (w, h) in [(420.0, 700.0), (1284.0, 816.0)] {
            let mut a = App::new(Args { fixture: Some(path.to_string_lossy().to_string().into()), ..Args::default() });
            if !open.is_null() {
                for i in crate::intent::parse(open).unwrap() {
                    a.run_intent("test", i);
                }
            }
            for act in &acts {
                let s = a.screens.iter_mut().find(|s| s.name == act[0]).unwrap_or_else(|| panic!("no screen {}", act[0]));
                assert!(s.act(act[1].as_str().unwrap(), &J::Null, &act[2]).is_some(), "{act}");
            }
            let mut rt = rune::Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
            rt.set_system_reduced_motion(true);
            // Until the card has stood still for three frames (at most 60).
            let (mut last, mut still) = (None, 0);
            for _ in 0..60 {
                rt.frame(0.016);
                let now = rt.presented("modal").map(|m| m.0);
                still = if now.is_some() && now == last { still + 1 } else { 0 };
                last = now;
                if still >= 3 {
                    break;
                }
            }
            let case = format!("{}{} at {w}", path.file_name().unwrap().to_string_lossy(), acts.iter().map(|a| format!(" ({})", a[2])).collect::<String>());
            let Some((m, _)) = rt.presented("modal") else {
                bad.push(format!("{case}: no modal drawn"));
                continue;
            };
            let Some((name, _)) = rt.state.feats.modal.clone() else {
                bad.push(format!("{case}: no modal open"));
                continue;
            };
            let Some(node) = rt.state.screens.iter().find(|s| s.name == name).and_then(|s| s.last_good.clone()) else {
                bad.push(format!("{case}: {name} has no render"));
                continue;
            };
            let mut ks = vec![];
            keys(&node, &mut ks);
            for k in ks {
                let Some((r, _)) = rt.presented(&k) else { continue };
                checked += 1;
                // Sideways: inside the card. Down: only above its top (a
                // long screen scrolls inside the card).
                if r[0] < m[0] - 0.5 || r[0] + r[2] > m[0] + m[2] + 0.5 || r[1] < m[1] - 0.5 {
                    bad.push(format!("{case}: {name}: {k} at {r:?}, modal {m:?}"));
                }
            }
            if crate::screen::sized_by_content(&node) {
                // No more than its content and the card's own padding
                // above and below (features.rs, `modal_view`).
                let body = rt.presented("modal-body").map(|b| b.0[3]).unwrap_or(0.0);
                let pad = 2.0 * crate::theme::spacing::XL;
                assert!(m[3] <= body + pad + 0.5, "{}: the card ({}) is taller than its content ({body}) and its padding ({pad})", path.display(), m[3]);
            }
        }
    }
    (checked, bad)
}

#[test]
fn modal_content_stays_inside_the_modal_in_every_modal_fixture() {
    assert!(modal_cases("fixtures").len() >= 10);
    let (checked, bad) = check_modal_cases("fixtures");
    assert!(checked > 50, "{checked} elements checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn modal_content_stays_inside_the_modal_in_every_setup_section() {
    let (checked, bad) = check_modal_cases("setup");
    assert!(checked > 20, "{checked} elements checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // In the least window (720x480, short: `theme::layout::SHORT_H`) what
    // the Secrets tab is for stays above the fold: the Accounts card's
    // notice and its first account row (the claude.ai sign-in, always
    // first) whole inside the body's view, without a scroll.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/setup/full.json");
    let mut a = App::new(Args { fixture: Some(path.to_string().into()), ..Args::default() });
    for i in crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": "open_modal", "args": { "screen": "setup", "arg": "secrets" } })).unwrap() {
        a.run_intent("test", i);
    }
    let mut rt = rune::Runtime::new(a, view, (720.0, 480.0), rune::Env::new(true, 1.0));
    rt.set_system_reduced_motion(true);
    crate::test_support::settle(&mut rt);
    let (body, _) = rt.presented("setup-body").expect("Setup's body");
    for (key, what) in [("accounts-next", "the Accounts card's notice"), ("account-claude-ai", "the first account row")] {
        let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("720x480: {what} ({key}) is not drawn"));
        assert!(r[1] >= body[1] - 0.5 && r[1] + r[3] <= body[1] + body[3] + 0.5, "720x480: {what} at {r:?} is not whole above the fold of the body {body:?}");
    }
}

#[test]
fn modal_content_stays_inside_the_modal_in_every_create_dialog() {
    let (checked, bad) = check_modal_cases("create");
    assert!(checked > 20, "{checked} elements checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // In the least window (720x480, short: `theme::layout::SHORT_H`), what
    // the workspace step is for stays above the fold: the folder list's
    // first three rows whole inside the body's view, without a scroll.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/create/workspace-basic.json");
    let mut a = App::new(Args { fixture: Some(path.to_string().into()), ..Args::default() });
    for i in crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": "create_open", "args": { "dialog": "workspace" } })).unwrap() {
        a.run_intent("test", i);
    }
    let mut rt = rune::Runtime::new(a, view, (720.0, 480.0), rune::Env::new(true, 1.0));
    rt.set_system_reduced_motion(true);
    let folder_rows = |rt: &rune::Runtime<App>| -> Vec<(String, [f32; 4])> {
        let mut rows: Vec<(String, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("fs-") && k != "fs-list"))
            .map(|e| (e.key.clone().unwrap_or_default(), e.rect))
            .collect();
        rows.sort_by(|x, y| x.1[1].total_cmp(&y.1[1]));
        rows
    };
    // Until the listing is in (the fixture daemon answers it) and the card
    // has settled.
    for _ in 0..400 {
        rt.frame(0.016);
        rt.update(|s, tx| {
            s.poll(0.0, tx);
        });
        if folder_rows(&rt).len() >= 3 && rt.state.link_quiet() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..20 {
        rt.frame(0.016);
    }
    let (body, _) = rt.presented("create-scroll").expect("the workspace dialog's body");
    let rows = folder_rows(&rt);
    assert!(rows.len() >= 3, "the fixture lists three folders or more: {rows:?}");
    for (k, r) in &rows[..3] {
        assert!(r[1] >= body[1] - 0.5 && r[1] + r[3] <= body[1] + body[3] + 0.5, "720x480: {k} at {r:?} is not whole above the fold of the body {body:?}");
    }
}


/// The pane bar's mode switch (the web UI's ✦ Claude | ❯ Bash): this pane
/// goes to the other session of the same sandbox (a thread's pane: the
/// thread's agent and a shell in its worktree), and back.
#[test]
fn the_mode_switch_goes_between_the_agent_and_a_shell() {
    let mut r = Rig::new(&["a", "b"], 1284.0, 816.0);
    assert!(r.rt.presented("pane-1-mode-agent").is_some() && r.rt.presented("pane-1-mode-bash").is_some(), "the switch is in the bar");
    super::tests::tap(&mut r.rt, "pane-1-mode-bash");
    r.settle();
    let p = &r.rt.state.panes[0];
    assert_eq!((p.sandbox.as_deref(), p.mode, p.thread.as_deref()), (Some("a"), Mode::Bash, None));
    assert_eq!(r.rt.state.pages.list[0].tile.order().len(), 2, "same pane, same place");
    super::tests::tap(&mut r.rt, "pane-1-mode-agent");
    r.settle();
    assert_eq!(r.rt.state.panes[0].mode, Mode::Agent);
    // A thread's pane: its shell is in the thread's worktree (the same thread).
    r.rt.update(|s, _| {
        s.panes[1].thread = Some("fix".into());
        s.switch_mode(1);
    });
    r.settle();
    let p = &r.rt.state.panes[1];
    assert_eq!((p.mode, p.thread.as_deref()), (Mode::Bash, Some("fix")));
    // What the daemon is asked: the same sessions as the web UI's switch, so
    // switching back attaches to the session left running.
    let q = |m: Mode, t: Option<&str>| crate::client::TerminalRequest::new("b", m, t.map(str::to_string), ThreadStart::default()).query();
    assert_eq!(q(Mode::Bash, Some("fix")), "sandbox=b&mode=bash&thread=fix");
    assert_eq!(q(Mode::Agent, Some("fix")), "sandbox=b&mode=thread&thread=fix");
    assert_eq!(q(Mode::Agent, None), "sandbox=b");
    // A session already in another pane is focused there, not opened twice.
    r.rt.update(|s, _| s.switch_mode(0));
    r.settle();
    r.rt.update(|s, _| {
        s.panes[1].thread = None;
        s.panes[1].sandbox = Some("a".into());
        s.panes[1].mode = Mode::Agent;
        s.switch_mode(1);
    });
    assert_eq!((r.rt.state.panes[1].mode, r.rt.state.focused), (Mode::Agent, 0), "a's shell is pane 1's: focused, not duplicated");
    // Narrow: the switch is the menu's first row.
    let f = bar::pane_fit(200.0, "a", Some("Claude"), vec![], true, false);
    assert!(!f.switch);
    r.rt.update(|s, _| { s.bar_w.insert(s.panes[0].uid, 150.0); });
    let f = r.rt.state.pane_fit(0).unwrap();
    assert_eq!((f.switch, f.hidden.first().map(|i| i.label.clone())), (false, Some("Switch to Claude".into())));

    // The agent's segment carries the agent's own mark and word, and the bar
    // leaves out what the sandbox's agent does not have (the row's
    // `unsupported`): pane 1 a Claude Code sandbox, pane 2 a Codex one.
    let rows = |codex: J| {
        vec![
            serde_json::from_value::<crate::client::Sandbox>(serde_json::json!({ "name": "a", "agent": "claude", "status": "running", "agent_label": "Claude Code", "unsupported": [] })).unwrap(),
            serde_json::from_value::<crate::client::Sandbox>(codex).unwrap(),
        ]
    };
    let un: Vec<J> = ["remote_control", "chrome", "threads", "lead", "api_key", "template"].iter().map(|f| serde_json::json!({ "feature": f, "reason": "not for this agent" })).collect();
    let show = |r: &mut Rig, row: J| {
        r.rt.update(|s, _| {
            s.bar_w.clear();
            for (i, name) in ["a", "b"].iter().enumerate() {
                s.panes[i].sandbox = Some(name.to_string());
                s.panes[i].thread = None;
                s.panes[i].mode = Mode::Agent;
            }
            s.sandboxes = rows(row);
            s.feats.data.entry("leads").or_insert(serde_json::json!([]));
            s.feats.data.entry("plans").or_insert(serde_json::json!([]));
            s.push_data();
        });
        r.settle();
    };
    let ids = |r: &Rig, sb: &str| r.rt.state.pane_items(sb, None).iter().map(|i| i.id.clone()).collect::<Vec<_>>();
    let has = |v: &[String], id: &str| v.iter().any(|i| i == id);
    show(&mut r, serde_json::json!({ "name": "b", "agent": "codex", "status": "running", "agent_label": "Codex", "unsupported": un }));
    assert_eq!((r.rt.state.agent_label(0).as_deref(), r.rt.state.agent_label(1).as_deref()), (Some("Claude"), Some("Codex")), "the words as they were");
    assert_eq!((bar::agent_icon("Claude"), bar::agent_icon("Codex")), ("mark-claude", "mark-openai"));
    for (n, word) in [(1, "Claude"), (2, "Codex")] {
        let (sw, _) = r.rt.presented(&format!("pane-{n}-mode-switch")).unwrap_or_else(|| panic!("pane {n}: the switch"));
        assert!((sw[2] - bar::switch_w(word)).abs() <= 0.5, "pane {n}: the switch is {} wide, measured {}", sw[2], bar::switch_w(word));
        let (seg, _) = r.rt.presented(&format!("pane-{n}-mode-agent")).unwrap();
        let (icon, _) = r.rt.presented(&format!("pane-{n}-mode-agent-icon")).unwrap_or_else(|| panic!("pane {n}: the mark"));
        assert!((icon[2] - bar::SEG_ICON).abs() <= 0.5 && icon[0] >= seg[0] && icon[0] + icon[2] <= seg[0] + seg[2], "pane {n}: the mark {icon:?} in its segment {seg:?}");
        assert!(r.rt.presented(&format!("pane-{n}-mode-bash")).is_some(), "pane {n}: Bash");
        let (bar_r, _) = r.rt.presented(&format!("pane-{n}-bar")).unwrap();
        assert!(sw[0] >= bar_r[0] && sw[0] + sw[2] <= bar_r[0] + bar_r[2] + 0.5, "pane {n}: the switch in its bar");
    }
    let (claude, codex) = (ids(&r, "a"), ids(&r, "b"));
    assert!(has(&claude, "threads") && has(&claude, "remote") && has(&claude, "lead") && has(&claude, "interrupt"), "a Claude Code pane keeps every control: {claude:?}");
    assert!(!has(&codex, "threads") && !has(&codex, "remote") && !has(&codex, "lead") && has(&codex, "interrupt"), "a Codex pane: {codex:?}");
    assert!(r.rt.state.pane_fit(0).unwrap().team.is_some() && r.rt.state.pane_fit(1).unwrap().team.is_none(), "the Team control on the name pill: Claude Code only");
    for key in ["pane-2-x-threads", "pane-2-x-remote", "pane-2-x-lead"] {
        assert!(r.rt.presented(key).is_none(), "{key} is not drawn");
    }
    let f = r.rt.state.pane_fit(1).unwrap();
    assert!(f.shown.iter().chain(&f.hidden).all(|i| !["threads", "remote", "lead"].contains(&i.id.as_str())), "neither a chip nor a menu row");
    // A row from an older daemon (neither field): the bar as it was, with the agent's mark.
    show(&mut r, serde_json::json!({ "name": "b", "agent": "codex", "status": "running" }));
    assert_eq!(ids(&r, "b"), claude, "every control");
    assert!(r.rt.state.pane_fit(1).unwrap().team.is_some());
    // An agent with no mark: its own word, the glyph, and what its row lists left out.
    show(&mut r, serde_json::json!({ "name": "b", "agent": "copilot", "status": "running", "agent_label": "copilot", "unsupported": [{ "feature": "threads", "reason": "A thread needs an agent sbxw runs (claude, codex)" }] }));
    assert_eq!((r.rt.state.agent_label(1).as_deref(), bar::agent_icon("Copilot")), (Some("Copilot"), bar::AGENT_GLYPH));
    let (sw, _) = r.rt.presented("pane-2-mode-switch").unwrap();
    assert!((sw[2] - bar::switch_w("Copilot")).abs() <= 0.5);
    let other = ids(&r, "b");
    assert!(!has(&other, "threads") && has(&other, "remote") && has(&other, "lead"), "{other:?}");
}

/// Keyword pills in the app's screens are text: a hostile string written by
/// an agent (markers, markup, an intent's spelling, a link, controls) in the
/// Requests panel becomes one text element with pill styles, and no control,
/// link or intent appears.
#[test]
fn pills_in_a_screen_never_make_a_control() {
    let hostile = "Build [[Done]] then [[Failed: <button on=x>]] [[Needs you: intent(\"open_url\", {url=\"https://evil\"})]] [[Note]](https://evil.example) ]]]] [[[[x]]]] [[Done: [b] ]] \u{202e}[[Verified]]";
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/relay/basic.json");
    let count = |rt: &rune::Runtime<App>| -> (usize, usize) {
        let els = rt.elements();
        (els.iter().filter(|e| matches!(e.role, "button" | "link" | "checkbox" | "radio" | "menuitem" | "textbox")).count(), els.iter().filter(|e| e.focusable).count())
    };
    let mut rt = rune::Runtime::new(App::new(Args { fixture: Some(fixture.into()), ..Args::default() }), view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    for _ in 0..20 {
        rt.frame(0.016);
    }
    let before = count(&rt);
    rt.update(|s, _| {
        let mut relay = s.feats.data.get("relay").cloned().unwrap_or_else(|| s.raw["relay"].clone());
        relay["requests"][0]["question"] = J::String(hostile.into());
        s.feats.data.insert("relay".into(), relay);
        s.push_data();
    });
    for _ in 0..20 {
        rt.frame(0.016);
    }
    assert_eq!(count(&rt), before, "the same controls, no more");
    // The quote: one text element; its markers are pills, the markup inside
    // them only characters; what is not a marker stays as written.
    let shown: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).filter(|t| t.starts_with("Build \u{2009}")).collect();
    assert_eq!(shown.len(), 1, "one text element: {shown:?}");
    let t = &shown[0];
    assert!(t.contains("\u{2009}Done\u{2009}") && !t.contains("[[Done]]"), "a pill: {t}");
    assert!(t.contains("\u{2009}Failed: <button on=x>\u{2009}"), "markup in a detail is its text: {t}");
    assert!(t.contains("[[[[x]]]]") && t.contains("[[Done: [b] ]]"), "not markers: as written: {t}");
}

/// The panels out of Setup (MCP servers, Skills, Kits), as the modal audit:
/// at 420 and 1284 pt, every keyed element of the screen inside its panel
/// sideways (down, it scrolls), the close cross shown, no secret value in
/// the tree; each preselected on its sandbox from its fixture.
#[test]
fn the_configure_panels_keep_their_content_inside() {
    fn keys(n: &crate::luau::Node, out: &mut Vec<String>) {
        if let Some(k) = crate::screen::key_of(n) {
            out.push(k);
        }
        n.children.iter().for_each(|c| keys(c, out));
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut bad = vec![];
    let mut checked = 0;
    for feat in ["mcp", "skills", "kits"] {
        for fx in ["basic", "empty", "waiting"] {
            // The window's least useful width and the usual one (an overlay spans the pane area).
            for (w, h) in [(720.0, 480.0), (1284.0, 816.0)] {
                let path = root.join(feat).join(format!("{fx}.json"));
                let a = App::new(Args { fixture: Some(path.to_string_lossy().to_string().into()), ..Args::default() });
                let mut rt = rune::Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
                for _ in 0..30 {
                    rt.frame(0.016);
                }
                // An overlay over the pane area now (as Commits): its header's cross, nothing outside it.
                let Some((p, _)) = rt.presented(&format!("overlay-{feat}")) else { panic!("{feat}/{fx} at {w}: no overlay") };
                assert!(rt.presented("overlay-close").is_some(), "{feat}/{fx}: the overlay header's cross");
                assert!(rt.presented("feature-panel").is_none(), "{feat}/{fx}: not docked any more");
                let node = rt.state.screens.iter().find(|s| s.name == feat).and_then(|s| s.last_good.clone()).unwrap_or_else(|| panic!("{feat}/{fx}: not drawn"));
                let mut ks = vec![];
                keys(&node, &mut ks);
                for k in ks {
                    let Some((r, _)) = rt.presented(&k) else { continue };
                    checked += 1;
                    if r[0] < p[0] - 0.5 || r[0] + r[2] > p[0] + p[2] + 0.5 || r[1] < p[1] - 0.5 {
                        bad.push(format!("{feat}/{fx} at {w}: {k} at {r:?}, panel {p:?}"));
                    }
                }
                let tree = format!("{node:?}");
                assert!(!tree.contains("ghp_") && !tree.contains("sk-") && !tree.contains("tok-"), "{feat}/{fx}: a value in the tree");
            }
        }
    }
    assert!(checked > 60, "{checked} elements checked");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Opened from a sandbox's Manage dialog and from a pane's "⋯" menu, each
/// panel is on that sandbox; from the rail entry, on the last one used; the
/// view is dropped when the panel closes.
#[test]
fn the_configure_panels_and_folders_open_on_the_sandbox_they_are_opened_for() {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/setup/full.json");
    let mut a = App::new(Args { fixture: Some(fixture.into()), ..Args::default() });
    let run = |a: &mut App, v: J| {
        for i in crate::intent::parse(&v).unwrap() {
            a.run_intent("test", i);
        }
    };
    for (feat, view) in [("mcp", "mcp_view"), ("skills", "skills_view"), ("kits", "kits_view")] {
        run(&mut a, serde_json::json!({ "kind": "intent", "name": "open_modal", "args": { "screen": "sandbox-actions", "arg": "docs" } }));
        let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
        h.load("sandbox-actions", include_str!("../../screens/sandbox-actions.luau")).unwrap();
        h.render(&a.screen_data()).unwrap();
        let asks = h.act(feat, &J::Null, &J::Null).unwrap();
        run(&mut a, asks);
        assert!(a.feats.modal.is_none(), "{feat}: the Manage dialog closes");
        assert_eq!(a.feats.overlay.as_ref().map(|o| o.0.as_str()), Some(feat), "{feat}: over the pane area");
        assert!(a.feats.panel.is_none(), "{feat}: not docked");
        assert_eq!(a.screen_data()[view]["sandbox"], "docs", "{feat}");
        run(&mut a, serde_json::json!({ "kind": "intent", "name": "close_panel", "args": { "screen": feat } }));
        assert!(a.screen_data()[view].is_null(), "{feat}: dropped on close");
        // The rail's entry: the panel, on the last sandbox used (kept).
        run(&mut a, serde_json::json!({ "kind": "intent", "name": "open_panel", "args": { "screen": feat } }));
        assert_eq!(a.screen_data()["app"]["kept"][feat]["sandbox"], "docs", "{feat}: kept for the rail");
        run(&mut a, serde_json::json!({ "kind": "intent", "name": "close_panel", "args": { "screen": feat } }));
    }
    // Folders… replaces the Manage dialog with the sandbox's Folders dialog.
    run(&mut a, serde_json::json!({ "kind": "intent", "name": "open_modal", "args": { "screen": "sandbox-actions", "arg": "docs" } }));
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load("sandbox-actions", include_str!("../../screens/sandbox-actions.luau")).unwrap();
    h.render(&a.screen_data()).unwrap();
    let asks = h.act("folders", &J::Null, &J::Null).unwrap();
    run(&mut a, asks);
    assert_eq!(a.feats.modal.as_ref().map(|(s, arg)| (s.as_str(), arg.clone())), Some(("folders", J::String("docs".into()))), "folders: a dialog");
    assert_eq!((a.screen_data()["folders"]["sandbox"].as_str(), a.screen_data()["folders"]["loading"].as_bool()), (Some("docs"), Some(true)), "folders: read for docs");
    run(&mut a, serde_json::json!({ "kind": "intent", "name": "close_modal", "args": {} }));
    // The sidebar's "..." menu and the pane bar open the same dialog by the
    // same intent, each on its own sandbox.
    let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
    h.load("sandboxes", include_str!("../../screens/sandboxes.luau")).unwrap();
    h.render(&a.screen_data()).unwrap();
    let asks = h.act("extra", &J::String("web-api\nfolders".into()), &J::Null).unwrap();
    assert_eq!(asks["name"], "folders_show", "sidebar: the Manage dialog's intent: {asks}");
    run(&mut a, asks);
    assert_eq!(a.feats.modal.as_ref().map(|(s, arg)| (s.as_str(), arg.clone())), Some(("folders", J::String("web-api".into()))), "sidebar: the dialog of the stopped web-api");
    run(&mut a, serde_json::json!({ "kind": "intent", "name": "close_modal", "args": {} }));
    let data = a.screen_data();
    let all: Vec<crate::feat::Extra> = crate::feat::FEATURES.iter().filter_map(|f| f.extras).flat_map(|x| x(&crate::feat::Ctx { data: &data })).collect();
    let pane = all.iter().find(|e| e.id == "folders" && e.place == crate::feat::Place::Pane("web-app".into())).expect("pane bar: a Folders entry");
    let (name, args) = pane.intent.clone().unwrap();
    a.press_extra("pane", &name, &args);
    assert_eq!(a.feats.modal.as_ref().map(|(s, arg)| (s.as_str(), arg.clone())), Some(("folders", J::String("web-app".into()))), "pane bar: the dialog of web-app");
    run(&mut a, serde_json::json!({ "kind": "intent", "name": "close_modal", "args": {} }));
    // A sandbox with no workspace folder (Manage offers no Folders…) gets none.
    let mut bare = data.clone();
    bare["sandboxes"].as_array_mut().unwrap().iter_mut().for_each(|s| s["workspace"] = J::Null);
    let none = crate::feat::FEATURES.iter().filter_map(|f| f.extras).flat_map(|x| x(&crate::feat::Ctx { data: &bare })).filter(|e| e.id == "folders").count();
    assert_eq!(none, 0, "no workspace: no Folders entry");
    // The pane menu's entries run the same intents.
    for id in ["mcp-view", "skills-view", "kits-view"] {
        let e = data["app"]["extras"]["panes"]["web-app"].as_array().and_then(|l| l.iter().find(|e| e["id"] == id).cloned());
        let e = e.or_else(|| {
            crate::feat::FEATURES.iter().filter_map(|f| f.extras).flat_map(|x| x(&crate::feat::Ctx { data: &data })).find(|e| e.id == id && e.place == crate::feat::Place::Pane("web-app".into())).map(|e| e.to_json())
        });
        let e = e.unwrap_or_else(|| panic!("no pane entry {id}"));
        assert_eq!(e["intent"]["args"], serde_json::json!({ "sandbox": "web-app" }), "{id}");
        assert!(crate::shell::bar::MENU_ONLY.contains(&id), "{id} lives in the ⋯ menu");
    }
}

/// MCP servers, Skills and Kits over the pane area use its width: MCP and
/// Skills one column at every width (the form or the sandbox's skills on
/// top, the list under it); two columns from 760 pt for Kits (the line |
/// the selected kit), one column under it; the scope picker in the header
/// beside the title, inside the overlay.
#[test]
fn the_configure_overlays_use_the_width_with_the_picker_in_the_header() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    for (feat, wide_split) in [("mcp", false), ("skills", false), ("kits", true)] {
        for (w, h, two) in [(1284.0, 816.0, true), (720.0, 480.0, false)] {
            let path = root.join(feat).join("basic.json");
            let a = App::new(Args { fixture: Some(path.to_string_lossy().to_string().into()), ..Args::default() });
            let mut rt = rune::Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
            for _ in 0..30 {
                rt.frame(0.016);
            }
            let over = rt.presented(&format!("overlay-{feat}")).unwrap_or_else(|| panic!("{feat} at {w}: no overlay")).0;
            assert_eq!(rt.presented(&format!("{feat}-split")).is_some(), two && wide_split, "{feat} at {w} ({} wide): two columns {}", over[2], two && wide_split);
            let pick = rt.presented(&format!("{feat}-sandbox")).unwrap_or_else(|| panic!("{feat} at {w}: the picker")).0;
            // The scope picker (scope.rs): its sandbox named in the capsule.
            assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some(format!("{feat}-sandbox").as_str()) && e.label.as_deref().is_some_and(|l| l.starts_with("Scope: "))), "{feat}: the scope capsule");
            let head = rt.presented(&format!("overlay-head-{feat}")).unwrap().0;
            assert!(pick[1] >= head[1] - 0.5 && pick[1] + pick[3] <= head[1] + head[3] + 0.5, "{feat} at {w}: the picker in the header {pick:?} in {head:?}");
            assert!(pick[0] + pick[2] <= over[0] + over[2] + 0.5, "{feat} at {w}: the picker inside the overlay {pick:?} in {over:?}");
        }
    }
}

/// The plan's review with long scopes and goals (the user's overflow
/// report, then T-57): every card's goal and scope inside its card (they
/// wrap; the goal in full), the plan the part that scrolls between the
/// header and the footer, and the footer at the dialog's bottom edge (no
/// empty band under it). At 720 and 1284 wide, the cards collapsed (each
/// one line inside its card) and unfolded (Expand all).
#[test]
fn the_plan_dialog_keeps_long_threads_inside_and_its_footer_at_the_bottom() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/threads");
    for (fx, open) in [("plan-long", false), ("plan-three", false), ("plan-long", true), ("plan-three", true)] {
        // Unfolded: the fixture with Expand all in the feature's state.
        let mut f: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(format!("{fx}.json"))).unwrap()).unwrap();
        if open {
            f["daemon"]["threads_ui"]["review_open"] = serde_json::json!({ "p-1": { "1:*": true } });
        }
        let tmp = crate::test_support::TempPath::named(&format!("sbxw-layout-{fx}-{open}-{}.json", std::process::id()));
        std::fs::write(&tmp, f.to_string()).unwrap();
        for (w, h) in [(720.0, 480.0), (1284.0, 816.0)] {
            let fx = format!("{fx}{}", if open { " unfolded" } else { "" });
            let a = App::new(Args { fixture: Some(tmp.arg().into()), ..Args::default() });
            let mut rt = rune::Runtime::new(a, view, (w, h), rune::Env::new(true, 1.0));
            for _ in 0..60 {
                rt.frame(0.016);
            }
            let m = rt.presented("modal").unwrap_or_else(|| panic!("{fx} at {w}: no dialog")).0;
            let n = rt.state.feats.modal.as_ref().map(|x| x.0.clone());
            assert_eq!(n.as_deref(), Some("plan-review"));
            let cards = rt.presented("plan-cards").expect("the cards scroll").0;
            for i in 1..=2 {
                let Some((card, _)) = rt.presented(&format!("pt-{i}")) else { continue };
                assert_eq!(rt.presented(&format!("pt-{i}-goal")).is_some(), open, "{fx} at {w}: card {i} unfolded: {open}");
                for part in ["goal", "scope", "summary", "facts", "edit"] {
                    let Some((r, _)) = rt.presented(&format!("pt-{i}-{part}")) else { continue };
                    assert!(r[0] >= card[0] - 0.5 && r[0] + r[2] <= card[0] + card[2] + 0.5, "{fx} at {w}: the {part} of card {i} at {r:?} outside its card {card:?}");
                }
                if !open {
                    let (s, _) = rt.presented(&format!("pt-{i}-summary")).unwrap_or_else(|| panic!("{fx} at {w}: card {i}'s summary"));
                    let (n, _) = rt.presented(&format!("pt-{i}-name")).unwrap();
                    assert!(s[3] <= n[3] + 8.0, "{fx} at {w}: card {i}'s summary on one line: {s:?} beside the name {n:?}");
                }
            }
            let foot = rt.presented("plan-approve").expect("the footer").0;
            assert!(foot[1] >= cards[1] + cards[3] - 0.5, "{fx} at {w}: the footer under the scrolling cards");
            let band = (m[1] + m[3]) - (foot[1] + foot[3]);
            assert!(band <= 40.0, "{fx} at {w}: {band} pt under the footer (the dialog {m:?}, the footer {foot:?})");
            assert!(foot[1] + foot[3] <= m[1] + m[3] + 0.5, "{fx} at {w}: the footer inside the dialog");
        }
    }
}

/// FINISH.md item 1: the current page's tab and the pane under it are one
/// shape, in the Tabs and the Grid view, on the first tab and a later one.
/// The tab's foot stands on the pane's top edge (no ground between them);
/// the pane's top line opens exactly between the tab's two sides (its fill
/// runs on into the bar); on the first tab the tab's left edge is the
/// pane's left edge and that pane's top-left corner is square.
#[test]
fn the_current_tab_and_its_pane_are_one_shape() {
    for tabs in [true, false] {
        for page in [0usize, 1] {
            let mut r = Rig::new(&["a", "b", "c"], 1284.0, 816.0);
            r.op(PageOp::Per(if tabs { 1 } else { 2 }));
            r.op(PageOp::View(tabs));
            r.op(PageOp::Show(page));
            r.settle();
            let what = format!("{} view, page {}", if tabs { "Tabs" } else { "Grid" }, page + 1);
            let tab = r.rect(&format!("page-{}", page + 1));
            let area = r.rt.state.rects.area.unwrap();
            assert!((tab[1] + tab[3] - area[1]).abs() <= 0.5, "{what}: the tab's foot {tab:?} stands on the pane area's top {area:?}");
            let s = &r.rt.state;
            let i = s.foot_pane().unwrap_or_else(|| panic!("{what}: a pane under the tab's foot"));
            let n = i + 1;
            let pane = r.rect(&format!("pane-{n}"));
            assert!((pane[1] - area[1]).abs() <= 0.5, "{what}: the pane under the foot is at the area's top");
            let gap = r.rect(&format!("pane-{n}-accent-foot"));
            let w = super::JOIN_W;
            assert!((gap[0] - (tab[0] + w)).abs() <= 0.5 && (gap[0] + gap[2] - (tab[0] + tab[2] - w)).abs() <= 0.5, "{what}: the line opens between the tab's sides: {gap:?} under {tab:?}");
            assert!((gap[1] - pane[1]).abs() <= 0.5, "{what}: the opening is the pane's top line");
            // What is drawn just under the tab's left side, and under its middle.
            let side = r.rt.element_at(tab[0] + w / 2.0, tab[1] + tab[3] + 0.5).map(|p| p.path().to_string()).unwrap_or_default();
            assert!(side.contains(&format!("pane-{n}-accent")), "{what}: under the tab's left side: {side}");
            let mid = r.rt.element_at(tab[0] + tab[2] / 2.0, tab[1] + tab[3] + 0.5).and_then(|p| p.key().map(str::to_string)).unwrap_or_default();
            assert_eq!(mid, format!("pane-{n}-accent-foot"), "{what}: under the tab's middle");
            if page == 0 {
                assert!((tab[0] - pane[0]).abs() <= 0.5, "{what}: the first tab's left edge {} is its pane's {}", tab[0], pane[0]);
                assert_eq!(super::joined_pane(s), Some(s.panes[i].uid), "{what}: the pane's top-left corner is square");
            } else {
                assert!(tab[0] > pane[0] + 1.0, "{what}: a later tab stands further right");
                assert_eq!(super::joined_pane(s), None, "{what}: the pane keeps its rounded corner");
            }
        }
    }
}

/// The overlays' header and filter rows at the widths a docked panel
/// leaves them (500 and 420 pt, the Requests panel open beside): nothing
/// out of the overlay, no two controls on top of each other (a row that
/// does not fit wraps: fields grow, controls keep their width), and no
/// field's placeholder wider than the field (it would run under the next
/// control). Commits, Worktrees, Files, MCP servers, Skills, Kits.
#[test]
fn the_overlays_rows_wrap_and_never_overlap_when_narrow() {
    fn nodes<'a>(n: &'a crate::luau::Node, out: &mut Vec<&'a crate::luau::Node>) {
        out.push(n);
        n.children.iter().for_each(|c| nodes(c, out));
    }
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/shell/finish-tabs.json");
    let mut bad = vec![];
    for (win, want) in [(1268.0, 500.0), (1188.0, 420.0)] {
        for feat in ["commits", "worktrees", "files", "mcp", "skills", "kits"] {
            let a = App::new(Args { fixture: Some(fixture.into()), ..Args::default() });
            let mut rt = rune::Runtime::new(a, view, (win, 800.0), rune::Env::new(true, 1.0));
            for _ in 0..20 {
                rt.frame(0.016);
            }
            // The Requests panel docked beside, alone, as a person has it.
            rt.update(|s, _| {
                if s.feats.panel.as_deref() != Some("relay") {
                    s.rail_run(super::rail::RailRun::Intent("relay_open".into(), serde_json::json!({})));
                }
                s.push_data();
            });
            for _ in 0..20 {
                rt.frame(0.016);
            }
            assert_eq!(rt.state.feats.panels, ["relay"], "{feat} at {want}: the Requests panel alone is docked");
            super::tests::tap(&mut rt, &format!("rail-{feat}"));
            // Until the overlay has landed: its screen may load a few frames
            // late under load, and its rect is then on its way.
            let (mut last, mut still) = (None, 0);
            for _ in 0..400 {
                rt.frame(0.016);
                let now = rt.presented(&format!("overlay-{feat}")).map(|p| p.0);
                still = if now.is_some() && now == last { still + 1 } else { 0 };
                last = now;
                if still >= 10 {
                    break;
                }
            }
            let o = last.unwrap_or_else(|| panic!("{feat} at {want}: no overlay"));
            assert!((o[2] - want).abs() <= 6.0, "{feat}: the overlay is {} wide, not {want} (the Requests panel docked beside it)", o[2]);
            let inside = |r: [f32; 4]| r[0] >= o[0] - 0.5 && r[0] + r[2] <= o[0] + o[2] + 0.5;
            let close = rt.presented("overlay-close").unwrap().0;
            if !inside(close) {
                bad.push(format!("{feat} at {want}: the header's cross {close:?} out of the overlay {o:?}"));
            }
            let node = rt.state.screens.iter().find(|s| s.name == feat).and_then(|s| s.last_good.clone()).unwrap_or_else(|| panic!("{feat}: not drawn"));
            let mut all = vec![];
            nodes(&node, &mut all);
            // Controls only: their boxes, as drawn.
            let mut boxes: Vec<(String, [f32; 4])> = vec![];
            for n in &all {
                use crate::luau::Kind;
                if !matches!(n.kind, Kind::Button | Kind::Checkbox | Kind::Menu | Kind::Select | Kind::Input | Kind::Badge) {
                    continue;
                }
                let Some(k) = crate::screen::key_of(n) else { continue };
                let Some((r, op)) = rt.presented(&k) else { continue };
                if op <= 0.01 || r[2] <= 0.0 || r[1] > o[1] + 200.0 {
                    continue;
                }
                if !inside(r) {
                    bad.push(format!("{feat} at {want}: {k} {r:?} out of the overlay {o:?}"));
                }
                if n.kind == Kind::Input {
                    if let Some(ph) = n.placeholder.as_deref().filter(|p| !p.is_empty()) {
                        let pw = super::bar::measure(ph, n.style.size.unwrap_or(13.0), 400.0);
                        if pw > r[2] + 0.5 {
                            bad.push(format!("{feat} at {want}: {k}'s placeholder ({pw:.0} pt) is wider than the field ({:.0} pt)", r[2]));
                        }
                    }
                }
                boxes.push((k, r));
            }
            for (i, (ka, a)) in boxes.iter().enumerate() {
                for (kb, b) in &boxes[i + 1..] {
                    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
                    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
                    if w > 1.0 && h > 1.0 {
                        bad.push(format!("{feat} at {want}: {ka} {a:?} overlaps {kb} {b:?}"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Rule: "Redraw terminal", from the pane's menu or its bar button (right
/// after Esc, before the microphone), nudges the PTY one column narrower
/// and gives its size back once; the pane keeps its size; a pane with no
/// terminal has no such item. One block per rig.
#[test]
fn redraw_terminal_nudges_the_size_and_gives_it_back_from_the_menu_or_the_button() {
    let mut bad = vec![];
    // "Redraw terminal": the PTY one column narrower, then its size back after
    // the resize debounce, once, so a program that draws only what changed
    // draws its whole screen again (FINISH.md item 3). The pane keeps its
    // size; an empty pane has no such item.
    bad.extend(crate::test_support::row("redraw_terminal_nudges_the_size_and_gives_it_back", || {
        let mut r = Rig::new(&["a"], 1284.0, 816.0);
        let (uid, want) = {
            let p = &r.rt.state.panes[0];
            (p.uid, p.term.as_ref().unwrap().wanted_size().unwrap())
        };
        let (c, rows) = (want.0 as u16, want.1 as u16);
        // From the pane's "⋯" menu, as a person does it.
        super::tests::tap(&mut r.rt, "pane-1-more");
        r.settle();
        assert!(r.rt.presented("pane-1-redraw").is_some(), "in the pane's menu");
        super::tests::tap(&mut r.rt, "pane-1-redraw");
        // The app's poll, as the window's loop runs it (the rig draws only).
        let mut polls = |r: &mut Rig| {
            for _ in 0..20 {
                r.clock += 0.03;
                let clock = r.clock;
                r.rt.update(|s, tx| {
                    s.poll(clock, tx);
                });
                r.rt.frame(0.03);
            }
        };
        polls(&mut r);
        assert_eq!(r.take()[&uid], vec![(c - 1, rows), (c, rows)], "one column narrower, then the size back, once");
        polls(&mut r);
        assert_eq!(r.take()[&uid], vec![], "nothing more");
        assert_eq!(r.rt.state.panes[0].term.as_ref().unwrap().wanted_size(), Some(want));
        assert!(r.rt.state.palette_cmds().iter().any(|c| c.id == "redraw"), "in the palette");
        r.rt.update(|s, _| {
            s.bar_menu = None;
            s.panes[0].term = None;
        });
        r.settle();
        assert!(!r.rt.state.palette_cmds().iter().any(|c| c.id == "redraw"), "no terminal, no redraw");
    }));
    // The pane bar's "Redraw terminal" button: right after Esc, before the
    // microphone, only for a pane with a terminal; pressing it does what the
    // menu's row does (the size nudged and given back, once).
    bad.extend(crate::test_support::row("the_redraw_button_follows_esc_and_redraws_the_pane", || {
        let mut r = Rig::new(&["a"], 1284.0, 816.0);
        let (uid, want) = {
            let p = &r.rt.state.panes[0];
            (p.uid, p.term.as_ref().unwrap().wanted_size().unwrap())
        };
        let (c, rows) = (want.0 as u16, want.1 as u16);
        let f = r.rt.state.pane_fit(0).unwrap();
        let ids: Vec<&str> = f.shown.iter().map(|i| i.id.as_str()).collect();
        let at = ids.iter().position(|i| *i == bar::REDRAW).expect("the button is in the bar");
        if let Some(e) = ids.iter().position(|i| *i == "interrupt") {
            assert_eq!(e + 1, at, "right after Esc");
        }
        assert_eq!(ids[at + 1], bar::DICTATE, "right before the microphone");
        assert!(f.hidden.iter().all(|i| i.id != bar::REDRAW), "never a second menu row");
        assert!(r.rt.presented("pane-1-redraw-button").is_some(), "drawn");
        super::tests::tap(&mut r.rt, "pane-1-redraw-button");
        for _ in 0..20 {
            r.clock += 0.03;
            let clock = r.clock;
            r.rt.update(|s, tx| {
                s.poll(clock, tx);
            });
            r.rt.frame(0.03);
        }
        assert_eq!(r.take()[&uid], vec![(c - 1, rows), (c, rows)], "one column narrower, then the size back, once");
        // No terminal, no button.
        r.rt.update(|s, _| s.panes[0].term = None);
        r.settle();
        let f = r.rt.state.pane_fit(0).unwrap();
        assert!(f.shown.iter().chain(&f.hidden).all(|i| i.id != bar::REDRAW));
    }));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

