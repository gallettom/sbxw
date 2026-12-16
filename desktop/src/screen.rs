//! A screen: a Luau file drawn by the core with Rune elements, reloaded
//! when its file changes. A reload keeps the screen's state (it lives in the
//! VM); a file that fails to load or render keeps the last good view and
//! shows the error above it.
//!
//! **Where a screen comes from.** Built-in screens are compiled into the
//! binary ([`BUILTIN`]). A file with the same name in the override folder
//! (`~/.sbxw/desktop/screens/<name>.luau`, or `$SBXW_DESKTOP_SCREENS`) wins
//! and is hot reloaded; deleting it brings the built-in back. A watcher
//! thread stats the file every 150 ms (no file I/O on the UI thread during
//! frames, as Rune asks) and sends new sources to [`ScreenState::poll`].
//!
//! **What a screen may do.** Draw the frozen element set (`luau.rs`,
//! `docs/screens.md`) and return intents from its actions. The core holds
//! the parts of elements Luau must not drive itself (an input's text while
//! typed, a split's ratio, which menu is open) in [`Ui`].

use crate::intent::{self, Intent};
use crate::luau::{Align, Item, Justify, Kind, Limits, LuauHost, Mark, Node, SelectionMenu, Size, Style};
use crate::theme::{self, c, hex, Appear, Float, Lift, Press};
use rune::{col, el, row, text, text_input, Cursor, El, ScrollSpec, Side, TextEdit, TextStyle};
use serde_json::Value as J;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Screens compiled into the binary: `(name, source)`.
pub const BUILTIN: &[(&str, &str)] = &[
    ("sandboxes", include_str!("../screens/sandboxes.luau")),
    ("topbar", include_str!("../screens/topbar.luau")),
    ("jarvis", include_str!("../screens/jarvis.luau")),
];

pub fn builtin(name: &str) -> Option<&'static str> {
    all_builtin().find(|(n, _)| *n == name).map(|(_, s)| s)
}

/// The core's screens, then every feature's (`src/feat/`).
pub fn all_builtin() -> impl Iterator<Item = (&'static str, &'static str)> {
    BUILTIN.iter().copied().chain(crate::feat::screens())
}

/// The override folder: `$SBXW_DESKTOP_SCREENS`, else `~/.sbxw/desktop/screens`.
pub fn override_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SBXW_DESKTOP_SCREENS").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join(".sbxw").join("desktop").join("screens")
}

/// What the screen is running now.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Builtin,
    File(PathBuf),
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Source::Builtin => write!(f, "built-in"),
            Source::File(p) => write!(f, "{}", p.display()),
        }
    }
}

/// What the screen's app needs from it: its screens, and running intents.
pub trait Host: Sized + 'static {
    fn screen(&mut self, name: &str) -> &mut ScreenState;
    /// A screen's action returned these (already checked against the closed list).
    fn intents(&mut self, screen: &str, intents: Vec<Intent>);
    /// An event on a feature's picture surface (`surface{ id }`): to its owner.
    fn surface_event(&mut self, ev: crate::surface::SurfaceEvent, tx: &mut rune::Tx) {
        let _ = (ev, tx);
    }
    /// Whether a key on a surface is the app's (see [`crate::surface::view`]).
    fn surface_key(&mut self, ev: &rune::KeyEvent, down: bool, tx: &mut rune::Tx) -> bool {
        crate::surface::reserved(ev, &[], false) && { let _ = (down, tx); true }
    }
}

/// Hover zones (`hover_zone`): which one the pointer rests in, with intent
/// delays so a pointer sweeping a list opens nothing. A zone becomes active
/// [`ZONE_OPEN`] after the pointer MOVED inside it (an element that slides
/// under a still pointer, because something above it opened, does not
/// count), and stops [`ZONE_CLOSE`] after it left every element of the zone
/// (moving between two of them is no leave). One zone is active at a time.
#[derive(Default, Debug)]
pub struct Zones {
    /// Per zone, its elements the pointer is over.
    inside: HashMap<String, std::collections::HashSet<String>>,
    pub active: Option<String>,
    /// What becomes active (none: nothing), and when.
    pending: Option<(Option<String>, Instant)>,
}

pub const ZONE_OPEN: Duration = Duration::from_millis(180);
pub const ZONE_CLOSE: Duration = Duration::from_millis(280);

#[cfg(test)]
thread_local! {
    /// A test thread's hover-zone clock: frozen at its first read, moved
    /// only by [`advance_zone_clock`].
    static ZONE_CLOCK: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The clock the hover zones read (their open and close delays): the real
/// one; in tests, a clock of the test's own that stands still until the
/// test moves it, so a test waits out ZONE_OPEN and ZONE_CLOSE without
/// sleeping and a loaded machine cannot run a delay out early.
pub fn zone_now() -> Instant {
    #[cfg(test)]
    return ZONE_CLOCK.with(|c| *c.get().get_or_insert_with(|| {
        let t = Instant::now();
        c.set(Some(t));
        t
    }));
    #[cfg(not(test))]
    Instant::now()
}

/// Moves this thread's hover-zone clock forward by `d` (tests).
#[cfg(test)]
pub fn advance_zone_clock(d: Duration) {
    let t = zone_now() + d;
    ZONE_CLOCK.with(|c| c.set(Some(t)));
}

impl Zones {
    fn over(&self, zone: &str) -> bool {
        self.inside.get(zone).is_some_and(|s| !s.is_empty())
    }

    /// The pointer entered or left element `el` of `zone` (a layout shift
    /// included).
    pub fn hover(&mut self, zone: &str, el: &str, inside: bool, now: Instant) {
        let set = self.inside.entry(zone.to_string()).or_default();
        if inside {
            set.insert(el.to_string());
        } else {
            set.remove(el);
        }
        if self.over(zone) {
            if self.active.as_deref() == Some(zone) && matches!(self.pending, Some((None, _))) {
                self.pending = None;
            }
            return;
        }
        match &self.pending {
            // Left before it opened.
            Some((Some(z), _)) if z == zone => self.pending = self.active.is_some().then_some((None, now + ZONE_CLOSE)),
            _ if self.active.as_deref() == Some(zone) && self.pending.is_none() => self.pending = Some((None, now + ZONE_CLOSE)),
            _ => {}
        }
    }

    /// The pointer moved inside `zone`.
    pub fn moved(&mut self, zone: &str, now: Instant) {
        if self.active.as_deref() == Some(zone) {
            if matches!(self.pending, Some((None, _))) {
                self.pending = None;
            }
            return;
        }
        if !matches!(&self.pending, Some((Some(z), _)) if z == zone) {
            self.pending = Some((Some(zone.to_string()), now + ZONE_OPEN));
        }
    }

    /// Applies what is due; whether the active zone changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        match self.pending.clone() {
            Some((to, at)) if at <= now => {
                self.pending = None;
                let changed = self.active != to;
                self.active = to;
                changed
            }
            _ => false,
        }
    }

    /// When [`Zones::tick`] has something to do.
    pub fn due(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| p.1)
    }
}

/// The core-held part of elements.
#[derive(Default)]
pub struct Ui {
    /// `input` id: the edit Rune drives, and the last `value` the screen gave.
    pub edits: HashMap<String, (TextEdit, Option<String>)>,
    /// `split` id: ratio of the first child, and the container's length along the split.
    pub splits: HashMap<String, (f32, f32)>,
    /// The `menu` or `select` whose list is open.
    pub open: Option<String>,
    /// An input's per-keystroke `on` action is running: what it returns
    /// was not asked for by the person (no Enter, no press). Intents that
    /// act on what the person typed refuse to answer a proposal then.
    pub editing: bool,
    pub zones: Zones,
    /// A drag from one of this screen's `drag` elements, while the press
    /// that started it is held ("Dragging" below).
    pub drag: Option<Dragging>,
    /// The drop targets drawn (`drop`), by element key, where layout put them.
    pub drops: HashMap<String, DropAt>,
    /// The scroll viewports that hold drop targets, by key, where they are:
    /// a target scrolled out of its viewport takes no drop.
    pub clips: HashMap<String, [f32; 4]>,
    /// The keys of the scroll viewports that hold a drop target.
    pub drop_scrolls: std::collections::HashSet<String>,
    /// The element whose drag just ended over itself: the press Rune sends
    /// after the release is the drag's end, not a press.
    pub swallow: Option<String>,
    /// A selection inside a box with `selection_menu`, and whether its menu
    /// is open ("Selection menu" below).
    pub selection: Option<Selected>,
    /// The selection's line boxes while its menu is open, as the view that
    /// draws this screen read them from Rune ([`read_selection`]).
    pub sel_rects: std::cell::RefCell<Vec<[f32; 4]>>,
}

impl Ui {
    /// The text the person typed in input `id`, when it is theirs: the
    /// screen did not set it through `value`. `None` otherwise.
    pub fn typed(&self, id: &str) -> Option<String> {
        let (edit, given) = self.edits.get(id)?;
        (given.as_deref() != Some(edit.text.as_str())).then(|| edit.text.clone())
    }

    /// Empties input `id` (the core took its text).
    pub fn clear(&mut self, id: &str) {
        if let Some((edit, _)) = self.edits.get_mut(id) {
            edit.replace_text(String::new());
        }
    }
}

// ---------------------------------------------------------------------------
// Dragging (`drag`, `drop`, `on_drop`; docs/screens.md, "Dragging")
//
// A `row` or `column` with `drag` can be dragged by the pointer, carrying its
// string. The press stays a press until the pointer travels
// `theme::drag::THRESHOLD`; then the drag starts, a copy of the element (its
// ghost: opaque, lifted, below and right of the pointer) follows it, and the screen renders again with
// `data.app.drag` (`{ drag, over, at }`) so it can mark the targets that take
// it and an insertion place. The targets (`drop`) report where layout put
// them (`Ui::drops`); the innermost one under the pointer, inside its scroll
// viewport, is the one `over`. A release over one calls its `on_drop` with
// the target's name and `{ drag, at }`; anywhere else, Escape, or a gate
// closed (`data.app.covered_top`: a dialog, a modal, Jarvis's proposal, the
// palette) does nothing. Everything a drop does is the screen's intent, run
// through the same checks as a press's. Nothing animates: the ghost goes the
// frame the drag ends, under reduced motion as always.

/// A drag under way.
#[derive(Debug, Clone, PartialEq)]
pub struct Dragging {
    /// The dragged element's key and what it carries.
    pub key: String,
    pub payload: String,
    /// The press's point and the pointer's, in window points.
    pub start: [f32; 2],
    pub at: [f32; 2],
    /// The element's size (the ghost's).
    pub size: [f32; 2],
    /// Past the threshold: a drag, no longer a press.
    pub active: bool,
    /// The target under the pointer: its name and `before` or `after` (the
    /// half of it the pointer is in).
    pub over: Option<(String, &'static str)>,
}

/// A drop target as laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct DropAt {
    pub name: String,
    pub on_drop: String,
    pub rect: [f32; 4],
    /// How many drop targets hold it: the deepest under the pointer wins.
    pub depth: u32,
    /// The key of the scroll viewport it sits in, if any.
    pub clip: Option<String>,
}

fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

/// The target under `p`: the deepest one whose rect holds `p`, inside its
/// scroll viewport when it has one (one whose viewport was not laid out yet
/// counts), the smaller on a tie; with the half of it `p` is in.
pub fn drop_at(drops: &HashMap<String, DropAt>, clips: &HashMap<String, [f32; 4]>, p: [f32; 2]) -> Option<(String, String, &'static str)> {
    let shown = |d: &DropAt| d.clip.as_ref().and_then(|k| clips.get(k)).is_none_or(|c| inside(*c, p));
    let area = |d: &DropAt| d.rect[2] * d.rect[3];
    let best = drops.values().filter(|d| inside(d.rect, p) && shown(d)).max_by(|a, b| a.depth.cmp(&b.depth).then_with(|| area(b).total_cmp(&area(a))).then_with(|| b.name.cmp(&a.name)))?;
    let at = if p[1] < best.rect[1] + best.rect[3] / 2.0 { "before" } else { "after" };
    Some((best.name.clone(), best.on_drop.clone(), at))
}

/// A drop target's element key: its own, else `drop-<name>`.
pub(crate) fn drop_key(n: &Node) -> Option<String> {
    let name = n.drop.as_ref()?;
    Some(key_of(n).unwrap_or_else(|| format!("drop-{name}")))
}

/// Whether a drag may start or drop now: refused where a press on the
/// screen is (something over the view on top).
fn drag_gated(sc: &ScreenState) -> bool {
    sc.data["app"]["covered_top"] == true
}

/// One step of a drag of element `me` of `screen` (Rune's `on_drag`).
fn drag_step<S: Host>(s: &mut S, screen: &str, me: &str, payload: &str, d: &rune::Drag) {
    let p = d.window_point();
    match d.phase {
        rune::Phase::Down => {
            let sc = s.screen(screen);
            sc.ui.swallow = None;
            sc.ui.drag = Some(Dragging { key: me.to_string(), payload: payload.to_string(), start: p, at: p, size: [d.w, d.h], active: false, over: None });
        }
        rune::Phase::Move => {
            let sc = s.screen(screen);
            let gated = drag_gated(sc);
            let Some(dr) = sc.ui.drag.as_mut() else { return };
            dr.at = p;
            let mut changed = false;
            if !dr.active {
                if gated || (p[0] - dr.start[0]).hypot(p[1] - dr.start[1]) < theme::drag::THRESHOLD {
                    return;
                }
                dr.active = true;
                changed = true;
            }
            let over = drop_at(&sc.ui.drops, &sc.ui.clips, p).map(|(n, _, at)| (n, at));
            let dr = sc.ui.drag.as_mut().expect("drag held");
            if dr.over != over {
                dr.over = over;
                changed = true;
            }
            // The screen draws its marks from `data.app.drag`: only when
            // they change, not on every move (the ghost is the core's).
            if changed {
                sc.redraw();
            }
        }
        rune::Phase::Up => {
            let sc = s.screen(screen);
            let Some(dr) = sc.ui.drag.take() else { return };
            if !dr.active {
                // A press: its `on` runs as Rune sends it.
                return;
            }
            // Released over itself, Rune sends the press too: it is not one.
            if d.x >= 0.0 && d.y >= 0.0 && d.x < d.w && d.y < d.h {
                sc.ui.swallow = Some(me.to_string());
            }
            let gated = drag_gated(sc);
            let target = drop_at(&sc.ui.drops, &sc.ui.clips, p);
            sc.redraw();
            if d.cancelled() || gated {
                return;
            }
            if let Some((name, on_drop, at)) = target {
                let value = serde_json::json!({ "drag": dr.payload, "at": at });
                fire(s, screen, &on_drop, &J::String(name), &value);
            }
        }
    }
}

/// `data.app.drag` while a drag of this screen is under way.
fn drag_data(dr: &Dragging) -> J {
    serde_json::json!({ "drag": dr.payload, "over": dr.over.as_ref().map(|o| o.0.clone()), "at": dr.over.as_ref().map(|o| o.1) })
}

/// The node whose element key ([`key_of`], or a drag's own) is `k`.
fn find_keyed<'a>(n: &'a Node, k: &str) -> Option<&'a Node> {
    let mine = key_of(n).or_else(|| n.drag.as_ref().map(|p| format!("drag-{p}")));
    if mine.as_deref() == Some(k) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find_keyed(c, k))
}

/// The ghost: a copy of the dragged element, inert (its keys renamed, no
/// drag or drop of its own, hidden from screen readers), opaque, lifted as
/// a menu, below and right of the pointer (`theme::drag::OFFSET`): never
/// the faded look a screen gives the element where it was while it is
/// dragged (its `opacity`), nor a pinned child's place.
fn ghost_of(n: &Node) -> Node {
    fn inert(n: &mut Node) {
        n.key = key_of(n).map(|k| format!("drag-ghost-{k}"));
        n.drag = None;
        n.drop = None;
        n.on_drop = None;
        n.hover_zone = None;
        n.group = None;
        for k in &mut n.children {
            inert(k);
        }
    }
    let mut g = n.clone();
    inert(&mut g);
    g.style.opacity = None;
    g.style.pin = None;
    g
}

// ---------------------------------------------------------------------------
// Selection menu and marks (`selection_menu`, `marks`; docs/screens.md,
// "Selection menu and marks")
//
// A `row` or `column` with `selection_group = true`, a `key` and
// `selection_menu = { items, on }` hears the selection inside it (Rune's
// `on_selection_change`, attached only to such a box: every other screen
// selects and copies as before). While a drag makes the selection, nothing
// shows; when the press releases (or code, Cmd+A, a double-click's release
// made it), the core draws a menu under the selection's last line, as it
// draws every menu (`menu_surface`, `menu_row`, a scrim under it), with
// `keeps_text_selection` so a press on it leaves the selection alone. An
// item's press calls `on(state, item, { item, texts })`, `texts` one entry
// per text of the box the selection touches: its own `key` (nil for a text
// without one), the bytes `from..to` of its content as drawn, and `quote`,
// those bytes. Nothing outside the box is ever handed over. Escape or a
// press elsewhere closes the menu; the selection chord
// ([`selection_menu_chord`]) opens it from the keyboard, its first item
// focused.
//
// `marks = { { key, from, to, quote, tone } }` paints passages of the box's
// texts with a paint-only `TextHighlight` in the tone's tint, only while the
// text keyed `key` still holds `quote` at `from..to` (Rune's mark rule, so a
// text that changed lights up nothing). A Markdown block's key is
// `<markdown key>-b<N>` (list items `-i<n>`, table cells `-r<n>-c<i>`).

/// A selection inside a `selection_menu` box.
#[derive(Debug, Clone, PartialEq)]
pub struct Selected {
    /// The box's key.
    pub group: String,
    pub texts: Vec<SelText>,
    /// A press is still making it.
    pub dragging: bool,
    /// Its menu shows.
    pub open: bool,
    /// The chord opened it: its first item takes the keyboard.
    pub by_key: bool,
}

/// One text a selection touches, as the screen's action receives it.
#[derive(Debug, Clone, PartialEq)]
pub struct SelText {
    pub key: Option<String>,
    pub from: usize,
    pub to: usize,
    pub quote: String,
}

/// The character of the chord that opens a selection's menu from the
/// keyboard: Cmd+Shift+R on macOS, Ctrl+Shift+R elsewhere. Free of every app
/// chord, feature shortcut and terminal shortcut (Cmd/Ctrl+Shift+M, first
/// proposed, moves the page to its own window).
pub const SELECTION_MENU_KEY: char = 'r';

/// The chord's keycaps on this platform.
pub fn selection_menu_keys() -> Vec<String> {
    let k = SELECTION_MENU_KEY.to_ascii_uppercase().to_string();
    if cfg!(target_os = "macos") { vec!["⌘".into(), "⇧".into(), k] } else { vec!["Ctrl".into(), "Shift".into(), k] }
}

/// Whether `ev` is the selection menu's chord ([`SELECTION_MENU_KEY`]).
pub fn selection_menu_chord(ev: &rune::KeyEvent) -> bool {
    let m = ev.mods;
    let is = |c: char| c.eq_ignore_ascii_case(&SELECTION_MENU_KEY);
    let key = match &ev.key {
        rune::Key::Command(c) => is(*c),
        rune::Key::Text(t) => t.chars().count() == 1 && t.chars().all(is),
        _ => false,
    };
    key && m.shift && !m.alt && if cfg!(target_os = "macos") { m.logo && !m.ctrl } else { m.ctrl && !m.logo }
}

/// The texts of `sel` inside the box keyed `group` that hold some of it.
fn selection_texts(sel: &rune::TextSelection, group: &str) -> Vec<SelText> {
    sel.texts()
        .iter()
        .filter(|t| t.is_selected() && t.path().split('/').any(|seg| seg == group))
        .map(|t| {
            let r = t.range();
            SelText { key: t.key().map(str::to_string), from: r.start, to: r.end, quote: t.mark().text().to_string() }
        })
        .collect()
}

/// The selection changed inside the `selection_menu` box `group` of `screen`.
fn selection_heard<S: Host>(s: &mut S, screen: &str, group: &str, ch: &rune::SelectionChange) {
    let ui = &mut s.screen(screen).ui;
    let texts = ch.selection().map(|t| selection_texts(t, group)).unwrap_or_default();
    let prev = ui.selection.take().filter(|x| x.group == group);
    if texts.is_empty() {
        return;
    }
    let dragging = ch.dragging();
    // Open on the release, or when code made it; a selection the person
    // closed the menu of stays closed until it changes or is made again.
    let open = !dragging && prev.as_ref().is_none_or(|p| p.dragging || p.open || p.texts != texts);
    ui.selection = Some(Selected { group: group.to_string(), texts, dragging, open, by_key: false });
}

/// What an item's action receives: `{ item, texts = { { key, from, to, quote } } }`.
pub fn selection_value(sel: &Selected, item: &str) -> J {
    let texts: Vec<J> = sel
        .texts
        .iter()
        .map(|t| {
            let mut o = serde_json::json!({ "from": t.from, "to": t.to, "quote": t.quote });
            if let Some(k) = &t.key {
                o["key"] = J::String(k.clone());
            }
            o
        })
        .collect();
    serde_json::json!({ "item": item, "texts": texts })
}

/// The view that draws `sc` reads the selection's line boxes while its menu
/// is open (and only then: reading them re-runs the view as they move).
/// Call it before building the screen's view, in every window that draws one.
pub fn read_selection<S>(sc: &ScreenState, cx: &rune::Cx<S>) {
    let open = sc.ui.selection.as_ref().is_some_and(|x| x.open);
    let rects = if open { cx.selection_rects() } else { Vec::new() };
    *sc.ui.sel_rects.borrow_mut() = rects;
}

impl ScreenState {
    /// The selection chord: opens the menu of a selection inside one of this
    /// screen's `selection_menu` boxes, its first item autofocused. False when
    /// it holds none (the key goes on untouched).
    pub fn open_selection_menu(&mut self) -> bool {
        let Some(sel) = self.ui.selection.as_mut().filter(|x| !x.dragging) else { return false };
        // Only while its box is still drawn, with an item to pick.
        let menu = self.last_good.as_ref().and_then(|n| find_keyed(n, &sel.group)).and_then(|n| n.selection_menu.as_ref());
        if !menu.is_some_and(|m| m.items.iter().any(|i| !i.divider && !i.disabled)) {
            return false;
        }
        sel.open = true;
        sel.by_key = true;
        true
    }
}

/// A screen's memory ([`ScreenState::mem`]).
pub struct ScreenMem {
    pub lua: u64,
    pub data: Rc<J>,
    /// Heap bytes of its last element tree (counting on; else 0).
    pub tree: u64,
    pub nodes: usize,
}

fn count_nodes(n: &Node) -> usize {
    1 + n.children.iter().map(count_nodes).sum::<usize>()
}

pub struct ScreenState {
    pub name: String,
    /// The source that loaded last (its file name, its text) and the theme's
    /// generation it was loaded under: Luau resolves a `theme.color.x` read
    /// once, when the chunk loads, so a theme switch loads it again (its
    /// state kept) before it renders.
    loaded: Option<(String, String)>,
    theme_gen: u64,
    /// The screen's Luau VM: made when the screen is first drawn
    /// ([`Self::lazy`]), or at once ([`Self::new`]).
    host: Option<LuauHost>,
    /// A lazy screen's source, loaded when it is first drawn.
    pending: Option<(Source, Result<String, String>)>,
    pub source: Source,
    override_path: PathBuf,
    /// What the core hands the screen, as JSON (see `docs/screens.md`, "Data").
    data: Rc<J>,
    pub last_good: Option<Node>,
    pub error: Option<String>,
    pub loads: u32,
    pub ui: Ui,
    /// The override file's mtime when the screen was first read: the watcher
    /// starts from it, so an edit made before the watcher runs is not missed.
    seen: Option<SystemTime>,
    sources: Option<mpsc::Receiver<(Source, Result<String, String>)>>,
    /// The running override's hash (`shell/store.rs`, `hash`); `None` on the built-in.
    pub override_hash: Option<String>,
    /// Set by the core when this override was made for an older built-in:
    /// a marker is drawn over the screen, its press asks to restore.
    pub stale: bool,
    /// `loads` when the core last checked the override (shell.rs).
    pub checked: u32,
    /// Renders run (counted for SBXW_DESKTOP_PERF).
    pub renders: u64,
    /// The data changed since the last render (the screen was not drawn).
    stale_view: bool,
    /// What of the data the last render read (`None`: not known, so any change counts).
    reads: Option<crate::luau::Reads>,
    /// [`render_epoch`] at the last render.
    epoch: u64,
}

thread_local! {
    static EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Bumped when something every render reads besides `data` changes (the
/// theme's palette, which screens read as `theme`): the skip on unchanged
/// reads (`set_data_shown`) then renders every shown screen again.
pub fn invalidate_renders() {
    EPOCH.with(|e| e.set(e.get() + 1));
}

fn render_epoch() -> u64 {
    EPOCH.with(|e| e.get())
}

impl ScreenState {
    /// Loads screen `name`: the override file if there is one, else the built-in.
    pub fn new(name: &str, dir: &Path, data: J) -> Self {
        Self::make(name, dir, data, false)
    }

    /// [`Self::new`], but a built-in screen's VM is made and its chunk
    /// loaded only when it is first drawn ([`Self::render_if_stale`]): a
    /// screen never opened costs no VM (about 0.8 MB each: MEMORY.md). An
    /// override file present at start loads at once, as before, so a broken
    /// or stale one is reported at start.
    pub fn lazy(name: &str, dir: &Path, data: J) -> Self {
        Self::make(name, dir, data, true)
    }

    fn make(name: &str, dir: &Path, data: J, lazy: bool) -> Self {
        let override_path = dir.join(format!("{name}.luau"));
        let mut v = Self {
            name: name.to_string(),
            loaded: None,
            theme_gen: theme::generation(),
            host: None,
            pending: None,
            source: Source::Builtin,
            override_path,
            data: Rc::new(data),
            last_good: None,
            error: None,
            loads: 0,
            ui: Ui::default(),
            seen: None,
            sources: None,
            override_hash: None,
            stale: false,
            checked: 0,
            renders: 0,
            stale_view: false,
            reads: None,
            epoch: render_epoch(),
        };
        v.seen = std::fs::metadata(&v.override_path).and_then(|m| m.modified()).ok();
        let (src, text) = read_source(name, &v.override_path);
        if lazy && matches!(src, Source::Builtin) && text.is_ok() {
            v.pending = Some((src, text));
            v.stale_view = true;
        } else {
            v.load(src, text);
        }
        v
    }

    /// The VM, made now if it was not yet (a lazy screen's first use).
    fn host(&mut self) -> &mut LuauHost {
        self.host.get_or_insert_with(|| LuauHost::new(Limits::default()).expect("Luau VM"))
    }

    /// Whether the screen's VM exists (a lazy screen not drawn yet: false).
    pub fn has_vm(&self) -> bool {
        self.host.is_some()
    }

    /// Starts the watcher thread; `wake` asks the UI to call [`Self::poll`].
    pub fn watch(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let (tx, rx) = mpsc::channel();
        self.sources = Some(rx);
        let (name, path, mut seen) = (self.name.clone(), self.override_path.clone(), self.seen);
        std::thread::Builder::new()
            .name(format!("watch-{name}"))
            .spawn(move || {
                let mtime = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
                loop {
                    std::thread::sleep(Duration::from_millis(150));
                    crate::perf::add(crate::perf::C::WatcherWakes, 1);
                    let m = mtime(&path);
                    if m != seen {
                        seen = m;
                        if tx.send(read_source(&name, &path)).is_err() {
                            break;
                        }
                        wake();
                    }
                }
            })
            .expect("watcher thread");
    }

    /// Loads what the watcher sent. True when the view changed.
    pub fn poll(&mut self) -> bool {
        let mut latest = None;
        if let Some(rx) = &self.sources {
            while let Ok(src) = rx.try_recv() {
                latest = Some(src);
            }
        }
        match latest {
            Some((src, text)) => {
                self.load(src, text);
                true
            }
            None => false,
        }
    }

    /// Loads `path` as this screen now (headless script marks `screen:<name>=<path>`).
    pub fn load_file(&mut self, path: PathBuf) {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        self.load(Source::File(path), text);
    }

    fn load(&mut self, source: Source, src: Result<String, String>) {
        let file = match &source {
            Source::Builtin => format!("{}.luau", self.name),
            Source::File(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        let hash = match (&source, &src) {
            (Source::File(_), Ok(t)) => Some(crate::shell::store::hash(t)),
            _ => None,
        };
        let text = src.as_ref().ok().cloned();
        // A newer source replaces one still waiting.
        self.pending = None;
        let t = crate::perf::start();
        let made = self.host.is_none();
        let loaded = src.map_err(|e| format!("{file}: {e}")).and_then(|src| self.host().load(&file, &src));
        crate::perf::done(t, || format!("load {}{}", self.name, if made { " (its Luau VM made)" } else { "" }));
        self.loads += 1;
        match loaded {
            Ok(()) => {
                log::info!("screen {} loaded from {source} (load #{})", self.name, self.loads);
                self.loaded = text.map(|t| (file.clone(), t));
                self.theme_gen = theme::generation();
                self.override_hash = hash;
                self.source = source;
                self.error = None;
                self.redraw();
            }
            Err(e) => {
                log::warn!("screen {}: {e}", self.name);
                self.error = Some(e);
            }
        }
    }

    pub fn data(&self) -> &J {
        &self.data
    }

    /// Where this screen's override is read from (it may not exist).
    pub fn override_file(&self) -> &Path {
        &self.override_path
    }

    /// What this screen holds (MEMORY.md): its Luau VM's bytes, the data it
    /// points at (shared with every screen: the caller counts it once), and
    /// its last element tree.
    pub fn mem(&self) -> ScreenMem {
        let tree = self.last_good.as_ref().map_or(0, |n| crate::mem::heap_of(|| n.clone()).unwrap_or(0));
        ScreenMem { lua: self.host.as_ref().map_or(0, |h| h.used_memory() as u64), data: self.data.clone(), tree, nodes: self.last_good.as_ref().map_or(0, count_nodes) }
    }

    /// A full collection of this screen's Luau VM (MEMORY.md).
    pub fn collect(&self) {
        if let Some(h) = &self.host {
            h.collect();
        }
    }

    pub fn set_data(&mut self, data: J) {
        self.set_data_shown(Rc::new(data), true);
    }

    /// The core's new data. A screen on screen renders now; one that is not
    /// drawn (a closed panel, overlay or modal) keeps the data and renders
    /// when it is next shown ([`Self::render_if_stale`]): every input used to
    /// re-render all 25 screens, each converting the whole data to Lua.
    /// The data is shared by every screen (one copy per push).
    pub fn set_data_shown(&mut self, data: Rc<J>, shown: bool) {
        // Something outside the data that renders read changed (the theme):
        // every screen renders again, when shown.
        let epoch = render_epoch();
        if self.epoch != epoch {
            self.epoch = epoch;
            self.stale_view = true;
        }
        if self.pending.is_some() {
            // Never drawn: it renders from the latest data when first shown.
            self.data = data;
        } else if !Rc::ptr_eq(&data, &self.data) {
            // Only what the last render read decides: a change elsewhere in
            // the data (another feature's view, a sandbox's CPU) leaves
            // this screen's view as it is. Not known (no render yet, or it
            // failed): any change counts.
            let changed = match &self.reads {
                Some(r) => r.changed(&self.data, &data),
                None => *data != *self.data,
            };
            if changed {
                self.stale_view = true;
            }
            self.data = data;
        }
        if shown {
            self.render_if_stale();
        }
    }

    /// Renders if the data changed since the last render. True when it did.
    pub fn render_if_stale(&mut self) -> bool {
        if !self.stale_view {
            return false;
        }
        self.redraw();
        true
    }

    /// Hover zones: what became due. Whether the screen drew again (the
    /// active zone changed; it reads it in `data.app.hover_zone`).
    pub fn tick_zones(&mut self, now: Instant) -> bool {
        if self.ui.zones.tick(now) {
            self.redraw();
            return true;
        }
        false
    }

    fn redraw(&mut self) {
        // A lazy screen's first draw: loading renders it.
        if let Some((src, text)) = self.pending.take() {
            self.load(src, text);
            return;
        }
        self.stale_view = false;
        // The theme changed since the chunk loaded: load it again first.
        if self.theme_gen != theme::generation() {
            self.theme_gen = theme::generation();
            self.host().sync_theme();
            if let Some((file, text)) = self.loaded.clone() {
                if let Err(e) = self.host().load(&file, &text) {
                    log::warn!("screen {}: {e}", self.name);
                }
            }
        }
        let drag = self.ui.drag.as_ref().filter(|d| d.active);
        let data = if self.ui.zones.active.is_some() || drag.is_some() {
            let mut d = (*self.data).clone();
            if let Some(z) = &self.ui.zones.active {
                d["app"]["hover_zone"] = J::String(z.clone());
            }
            if let Some(dr) = drag {
                d["app"]["drag"] = drag_data(dr);
            }
            Rc::new(d)
        } else {
            self.data.clone()
        };
        self.renders += 1;
        crate::perf::add(crate::perf::C::Renders, 1);
        crate::perf::keyed("render", || self.name.clone());
        let counted = crate::perf::count_start();
        let t = crate::perf::start();
        let out = self.host.get_or_insert_with(|| LuauHost::new(Limits::default()).expect("Luau VM")).render_shared(&data);
        crate::perf::done(t, || format!("render {}", self.name));
        crate::perf::add_us(crate::perf::C::RenderUs, counted);
        match out {
            Ok((n, reads)) => {
                self.reads = Some(reads);
                sync_ui(&mut self.ui, &n);
                sync_drops(&mut self.ui, &n);
                self.last_good = Some(n);
                self.error = None;
            }
            Err(e) => {
                self.reads = None;
                self.error = Some(format!("render: {e}"));
            }
        }
    }

    /// Runs an action; returns the intents it asked for, checked. On any
    /// error (in the action, or an intent not in the closed list) the error
    /// is shown and nothing is returned.
    pub fn act(&mut self, action: &str, arg: &J, value: &J) -> Option<Vec<Intent>> {
        let r = self.act_deferred(action, arg, value);
        self.render_if_stale();
        r
    }

    /// [`Self::act`], leaving the render to the caller when the action asked
    /// for intents: their handling hands the screen new data and renders it
    /// once (`fire`), rather than once here and again with the data.
    pub fn act_deferred(&mut self, action: &str, arg: &J, value: &J) -> Option<Vec<Intent>> {
        if let Some((src, text)) = self.pending.take() {
            self.load(src, text);
        }
        let out = self.host().act(action, arg, value).and_then(|v| intent::parse(&v).map_err(|e| format!("intent refused, nothing done: {e}")));
        match out {
            Ok(i) => {
                // The action may have changed the screen's own state.
                self.stale_view = true;
                if i.is_empty() {
                    self.redraw();
                }
                Some(i)
            }
            Err(e) => {
                log::warn!("screen {}: {e}", self.name);
                self.redraw();
                self.error = Some(e);
                None
            }
        }
    }

    /// Closes an open menu (Escape). True when one was open.
    pub fn close_menus(&mut self) -> bool {
        let sel = self.ui.selection.as_mut().is_some_and(|x| std::mem::replace(&mut x.open, false));
        self.ui.open.take().is_some() | sel
    }
}

fn read_source(name: &str, path: &Path) -> (Source, Result<String, String>) {
    match std::fs::read_to_string(path) {
        Ok(s) => (Source::File(path.to_path_buf()), Ok(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match builtin(name) {
            Some(s) => (Source::Builtin, Ok(s.to_string())),
            None => (Source::Builtin, Err(format!("no built-in screen '{name}' and no {}", path.display()))),
        },
        Err(e) => (Source::File(path.to_path_buf()), Err(e.to_string())),
    }
}

/// Keeps the core-held parts in step with what the screen rendered.
fn sync_ui(ui: &mut Ui, n: &Node) {
    match n.kind {
        Kind::Input | Kind::Textarea => {
            let id = n.id.clone().unwrap_or_default();
            let want = n.value.as_str().map(str::to_string);
            let e = ui.edits.entry(id).or_insert_with(|| (TextEdit::new(want.clone().unwrap_or_default()), want.clone()));
            // The screen changed the value itself (cleared it after a submit, say): follow it.
            if want != e.1 {
                if let Some(w) = &want {
                    if *w != e.0.text {
                        e.0.replace_text(w.clone());
                    }
                }
                e.1 = want;
            }
        }
        Kind::Split => {
            let id = n.id.clone().unwrap_or_default();
            let r = n.value.as_f64().unwrap_or(0.5) as f32;
            ui.splits.entry(id).or_insert((r, 0.0));
        }
        _ => {}
    }
    for k in &n.children {
        sync_ui(ui, k);
    }
}

/// Forgets the drop targets (and their viewports) the new tree no longer
/// draws, and notes which scroll viewports hold one ([`Build`] then follows
/// where they are).
fn sync_drops(ui: &mut Ui, n: &Node) {
    fn walk(n: &Node, scroll: Option<&str>, keys: &mut std::collections::HashSet<String>, scrolls: &mut std::collections::HashSet<String>) {
        let mine = if n.kind == Kind::Scroll { key_of(n) } else { None };
        let scroll = mine.as_deref().or(scroll);
        if let Some(k) = drop_key(n) {
            keys.insert(k);
            if let Some(sc) = scroll {
                scrolls.insert(sc.to_string());
            }
        }
        for c in &n.children {
            walk(c, scroll, keys, scrolls);
        }
    }
    let (mut keys, mut scrolls) = Default::default();
    walk(n, None, &mut keys, &mut scrolls);
    ui.drops.retain(|k, _| keys.contains(k));
    ui.clips.retain(|k, _| scrolls.contains(k));
    ui.drop_scrolls = scrolls;
}

// ---------------------------------------------------------------------------
// Drawing

// ---------------------------------------------------------------------------
// Menus: one look for every list that drops from a button (a screen's menu
// and select, the pane bars' overflow, the layout picker, the row's ⋯).

/// A menu's padding all round, its rows' height and padding, the icon's
/// column and the gap after it, the widest it grows.
pub const MENU_PAD: f32 = 6.0;
pub const MENU_ROW_H: f32 = 28.0;
pub const MENU_ROW_PX: f32 = 8.0;
pub const MENU_ICON: f32 = theme::icon::MEDIUM;
pub const MENU_ICON_GAP: f32 = 12.0;
pub const MENU_MIN_W: f32 = 160.0;
pub const MENU_MAX_W: f32 = 320.0;

/// One row of a menu as the shared look draws it.
pub struct MenuRow<'a> {
    pub key: String,
    pub label: &'a str,
    pub icon: Option<&'a str>,
    /// `red` is destructive: its icon and label in red. Any other tone colours the icon.
    pub tone: Option<&'a str>,
    pub help: Option<&'a str>,
    pub keys: &'a [String],
    pub count: Option<u64>,
    pub chosen: bool,
    pub disabled: bool,
}

/// How wide a text is drawn in the app's face at `style` (points).
pub fn text_w(t: &str, style: TextStyle) -> f32 {
    rune::text::measure(t, &[], style, None).0
}

/// A menu row's label as drawn (a chosen row's is semibold).
fn label_w(r: &MenuRow) -> f32 {
    text_w(r.label, body(theme::font_size::BODY, if r.chosen { 600.0 } else { 400.0 }))
}

/// The width a menu needs for its longest row (label, keycaps, count,
/// check), between [`MENU_MIN_W`] and [`MENU_MAX_W`], measured in the face
/// it is drawn in. A row longer than that truncates, and its tooltip has
/// the whole label.
pub fn menu_width(rows: &[MenuRow]) -> f32 {
    let caption = body(theme::font_size::CAPTION, 500.0);
    let w = rows.iter().map(|r| {
        let keys: f32 = r.keys.iter().map(|k| (text_w(k, caption) + 2.0 * theme::spacing::XS).max(18.0) + 4.0).sum::<f32>() + if r.keys.is_empty() { 0.0 } else { 12.0 };
        let count = r.count.map_or(0.0, |c| text_w(&c.to_string(), caption) + 2.0 * theme::spacing::CHIP_X + 8.0);
        MENU_ROW_PX * 2.0 + MENU_ICON + MENU_ICON_GAP + label_w(r) + keys + count + if r.chosen { 20.0 } else { 0.0 }
    }).fold(0.0, f32::max);
    (w + MENU_PAD * 2.0 + 2.0).ceil().clamp(MENU_MIN_W, MENU_MAX_W)
}

/// The list's surface, anchored under (or beside) `anchor`, `w` wide; it
/// fades in over 0.1 s (at once under reduced motion).
/// A select's or a menu's list is never taller than this (nor the window's
/// room beside its trigger); its rows scroll inside.
pub const MENU_MAX_H: f32 = 420.0;

static SPIN_RING: rune::Icon = rune::Icon { name: "busy-ring", view: 16.0, body: r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="2" fill="none"/>"# };
/// A third of the ring from 12 o'clock, round caps.
static SPIN_ARC: rune::Icon = rune::Icon { name: "busy-arc", view: 16.0, body: r#"<path d="M8 2A6 6 0 0 1 13.258 10.89" stroke="currentColor" stroke-width="2" stroke-linecap="round" fill="none"/>"# };

/// The busy indicator of a button whose action runs: a faint ring with a
/// third of it turning once every 0.9 s, in the label's colour. Rune owns the
/// loop: it asks for frames only while this element is on screen, and under
/// reduced motion the arc rests at 12 o'clock (a static mark).
pub fn busy_spinner(size: f32, ink: rune::Color) -> El {
    el().size(size, size).a11y_hidden()
        .child(rune::icon(&SPIN_RING, size).absolute(0.0, 0.0).color(ink).opacity(0.25))
        .child(rune::icon(&SPIN_ARC, size).absolute(0.0, 0.0).color(ink).looping(rune::LoopSpec::rotation(theme::motion::SPIN as f64)))
}

pub fn menu_surface(key: String, anchor: String, align: rune::Align, w: f32) -> El {
    // A float: the translucent popover ground over a blur, no border, a
    // soft shadow and its hairline; it grows from its trigger's side.
    let grow_from = rune::Vec2 {
        x: match align {
            rune::Align::Start => 0.0,
            rune::Align::End => 1.0,
            _ => 0.5,
        },
        y: 0.0,
    };
    col()
        .key(key)
        .role("menu")
        .focus_group()
        .anchored(anchor, Side::Bottom, align, 4.0)
        .w(w)
        .padding(MENU_PAD)
        .gap(0.0)
        .float()
        .radius(theme::corner::MENU)
        .lift(theme::elevation::OVERLAY)
        .appear(grow_from)
}

/// Menus and the palette: a fade in over `APPEAR_IN`, out over `APPEAR_OUT`
/// (theme::appear adds the scale; this is the fade alone, for what must not
/// change size as it comes).
pub fn quick_fade() -> rune::Transition {
    rune::Transition::opacity().springs(rune::SpringPair::new(rune::Spring::new(theme::motion::APPEAR_IN, 0.0), rune::Spring::new(theme::motion::APPEAR_OUT, 0.0)))
}

/// A line between two groups of a menu's rows.
pub fn menu_divider() -> El {
    el().w_full().py(4.0).child(el().w_full().h(1.0).fill(c("elevated")))
}

/// One row: the icon in one aligned column (an empty slot when it has none),
/// 12 pt to the label, keycaps or a count at the right end; a red row is
/// destructive. It is a menu item for screen readers, highlighted on hover
/// and keyboard focus (with the focus ring), and its tooltip is its help,
/// else its whole label (in case it truncates).
pub fn menu_row(r: &MenuRow) -> El {
    let danger = r.tone == Some("red");
    let icon_c = match r.tone {
        Some(t) if t != "neutral" => hex(action_tone(t).0),
        _ => c("text-muted"),
    };
    let label_c = if danger { c("red-text") } else { c("text-bright") };
    // Its corner follows the menu's: the menu's less its padding.
    let mut row_ = row().key(r.key.clone()).w_full().h(MENU_ROW_H).px(MENU_ROW_PX).gap(0.0).items_center().radius(theme::corner::MENU - MENU_PAD).role("menuitem").label(r.label.to_string()).focusable(!r.disabled);
    let slot = el().w(MENU_ICON).h(MENU_ICON).items_center().justify_center();
    row_ = row_.child(match r.icon.and_then(crate::icons::get) {
        Some(i) => slot.child(rune::icon(i, MENU_ICON).color(icon_c)),
        None => slot,
    });
    row_ = row_.child(el().w(MENU_ICON_GAP));
    row_ = row_.child(text(r.label.to_string()).font(body(crate::theme::font_size::BODY, if r.chosen { 600.0 } else { 400.0 })).color(label_c).truncate().min_w(0.0).grow(1.0));
    if let Some(n) = r.count {
        row_ = row_.child(el().w(8.0)).child(el().px(theme::spacing::CHIP_X).py(theme::spacing::CHIP_Y).radius(theme::corner::CHIP).fill(c("elevated")).child(text(n.to_string()).font(body(crate::theme::font_size::CAPTION, 500.0).features(theme::TABULAR)).color(c("text"))));
    }
    if !r.keys.is_empty() {
        let mut caps = row().gap(4.0).items_center().pl(12.0);
        for k in r.keys {
            // A keycap: a quiet chip, no frame.
            caps = caps.child(el().h(18.0).min_w(18.0).px(theme::spacing::XS).items_center().justify_center().radius(theme::corner::BOX).fill(c("bg")).child(text(k.clone()).font(body(crate::theme::font_size::CAPTION, 500.0)).color(c("text-muted"))));
        }
        row_ = row_.child(caps);
    }
    if r.chosen {
        row_ = row_.child(el().w(8.0)).child(rune::icon(crate::icons::get("check").unwrap(), 12.0).color(c("accent")));
    }
    // Its help, else its whole label when the label may be cut.
    let cut = label_w(r) > MENU_MAX_W - MENU_PAD * 2.0 - MENU_ROW_PX * 2.0 - MENU_ICON - MENU_ICON_GAP - 24.0;
    if let Some(h) = r.help.map(str::to_string).or_else(|| cut.then(|| r.label.to_string())) {
        row_ = row_.help(h);
    }
    if r.disabled {
        return row_.opacity(theme::DISABLED_OPACITY).disabled(true);
    }
    row_.hover(c(if danger { "red-tint" } else { "elevated" })).focus_highlight(c(if danger { "red-tint" } else { "elevated" })).press(theme::press()).focus_ring(theme::focus::W, theme::focus::IN, c("focus")).cursor(Cursor::Pointer)
}

/// What sits under an open menu: nothing to see, the whole window, so a
/// press anywhere outside the menu closes it and does nothing else (as a
/// native menu does): it never reaches a terminal, a button or a row.
pub fn menu_scrim<S: 'static>(key: String, close: impl Fn(&mut S) + 'static) -> El {
    // Invisible, so it comes and goes at once: without a transition Rune
    // would fade it on its settle springs, asking for frames for most of a
    // second after every menu opens while nothing shows.
    el().key(key).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).transition(theme::still()).on_press(close)
}

/// An action's colour by meaning (docs/screens.md, "Colour by meaning"):
/// its icon or label colour and the tint under it on hover and focus.
/// Neutral is the plain text colour on the quiet hover.
pub fn action_tone(name: &str) -> (u32, u32) {
    let v = |n| theme::color_value(n).unwrap();
    match name {
        "green" => (v("green"), v("green-tint")),
        "red" => (v("red"), v("red-tint")),
        "amber" => (v("amber"), v("amber-tint")),
        "blue" => (v("blue"), v("blue-tint")),
        "purple" => (v("purple"), v("purple-tint")),
        _ => (v("text"), v("border")),
    }
}

/// The app's one motion curve for things that open and shut (a sandbox's
/// sessions, a group, a menu's fade): 0.18 s, no bounce, settling like an
/// ease-out. Only a press or a key starts it (Rune plays nothing for data
/// that arrives); never a loop.
pub const FOLD: rune::Spring = rune::Spring::new(theme::motion::SHORT, 0.0);

thread_local! {
    static REDUCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The system asks for reduced motion (`Cx::is_reduced_motion`, set by the
/// shell's view each frame): folds land at once, menus show without a fade.
pub fn set_reduced_motion(on: bool) {
    REDUCED.with(|r| r.set(on));
}
pub fn reduced_motion() -> bool {
    REDUCED.with(|r| r.get())
}

/// A state dot (`dot{ tone, shape, pulse }`): the tone's colour, and a
/// shape that says the state without it. `solid` an 8 pt disc; `ring` the
/// same hollow; `target` a 12 pt ring around a 6 pt disc (what must catch
/// the eye); `broken` a ring with a quarter cut away (an error). Strokes are
/// `stroke::FOCUSED`. `pulse`: its opacity eases from whole to
/// `theme::pulse::LOW` and back every `theme::pulse::PERIOD`, Rune's own
/// loop on this element alone (a paint, no view or layout): it starts whole,
/// rests whole under reduced motion, and sleeps while the window or the dot
/// is out of sight. Decoration for assistive technology: what it means is
/// in its row's words.
pub fn status_dot(tone_name: &str, shape: &str, pulse: bool) -> El {
    let (fg, _) = tone(tone_name);
    let ink = hex(fg);
    let w = theme::stroke::FOCUSED;
    let ring = |cx: f32, r: f32, from: f32, to: f32| -> Vec<[f32; 2]> {
        (0..=24).map(|i| {
            let a = from + (to - from) * i as f32 / 24.0;
            [cx + r * a.cos(), cx + r * a.sin()]
        }).collect()
    };
    let tau = std::f32::consts::TAU;
    let e = match shape {
        "ring" => el().w(theme::dot::SIZE).h(theme::dot::SIZE).shape(rune::Shape::new().stroke_with(ring(theme::dot::SIZE / 2.0, (theme::dot::SIZE - w) / 2.0, 0.0, tau), true, w, rune::LineCap::Round, ink)),
        "target" => {
            let c = theme::dot::TARGET / 2.0;
            el().w(theme::dot::TARGET).h(theme::dot::TARGET).shape(rune::Shape::new()
                .stroke_with(ring(c, (theme::dot::TARGET - w) / 2.0, 0.0, tau), true, w, rune::LineCap::Round, ink)
                .fill(ring(c, theme::dot::TARGET / 4.0, 0.0, tau), ink))
        }
        // From 12 o'clock clockwise to 9: the quarter from 9 to 12 is cut.
        "broken" => el().w(theme::dot::SIZE).h(theme::dot::SIZE).shape(rune::Shape::new().stroke_with(ring(theme::dot::SIZE / 2.0, (theme::dot::SIZE - w) / 2.0, -tau / 4.0, tau / 2.0), false, w, rune::LineCap::Round, ink)),
        _ => el().w(theme::dot::SIZE).h(theme::dot::SIZE).radius(theme::corner::PILL).fill(ink),
    };
    let e = e.a11y_hidden();
    if pulse { e.looping(rune::LoopSpec::cycle(pulse_cycle())) } else { e }
}

/// The pulse as Rune's wall-clock cycle: an eased curve from whole down to
/// `theme::pulse::LOW` and back (a cosine in eight steps, drawn linearly
/// between them), every dot in phase with the others, and while only
/// cycles move the window wakes `theme::pulse::FPS` times a second instead
/// of every display frame. Reduced motion holds it whole (`still`).
pub fn pulse_cycle() -> rune::Cycle {
    static STOPS: std::sync::OnceLock<Vec<(f32, f32)>> = std::sync::OnceLock::new();
    let stops = STOPS.get_or_init(|| {
        (0..=8).map(|i| {
            let x = i as f32 / 8.0;
            (x, theme::pulse::LOW + (1.0 - theme::pulse::LOW) * (0.5 + 0.5 * (std::f32::consts::TAU * x).cos()))
        }).collect()
    });
    rune::Cycle { period: theme::pulse::PERIOD, phase: 0.0, stops, still: 1.0, fps: theme::pulse::FPS }
}

pub fn tone(name: &str) -> (u32, u32) {
    // (foreground, tint)
    let v = |n| theme::color_value(n).unwrap();
    match name {
        "blue" => (v("blue"), v("blue-tint")),
        "green" => (v("green"), v("green-tint")),
        "amber" => (v("amber"), v("amber-tint")),
        "red" => (v("red"), v("red-tint")),
        "purple" => (v("purple"), v("purple-tint")),
        _ => (v("text-muted"), v("elevated")),
    }
}

/// The app's text: `size` on the type scale, `weight` 400, 500 or 600
/// (700 is drawn 600), the theme's line height.
pub fn body(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight.min(600.0)).lh((size * theme::LINE_HEIGHT).round()).tracking(theme::tracking(size))
}

/// The panel for screen `name`, drawn from its last good view, with its
/// open menus inside it (a screen drawn alone).
pub fn view<S: Host>(s: &ScreenState) -> El {
    let (mut panel, overlays) = view_parts::<S>(s);
    for o in overlays {
        panel = panel.child(o);
    }
    panel
}

/// The panel, and its open menus apart: the shell puts those last in the
/// window so they paint over every other tile.
pub fn view_parts<S: Host>(s: &ScreenState) -> (El, Vec<El>) {
    let (panel, overlays, _) = build_view::<S>(s, false);
    (panel, overlays)
}

/// [`view_parts`], with the screen's [`TITLE_SLOT`] row apart (the overlay's
/// header draws it after its title).
pub fn view_slot<S: Host>(s: &ScreenState) -> (El, Vec<El>, Option<El>) {
    build_view::<S>(s, true)
}

/// The screen's view; with `slot`, its [`TITLE_SLOT`] row apart (else in place).
fn build_view<S: Host>(s: &ScreenState, slot: bool) -> (El, Vec<El>, Option<El>) {
    crate::perf::add(crate::perf::C::PanelBuilds, 1);
    let name: Rc<str> = s.name.as_str().into();
    let mut b = Build { name: name.clone(), ui: &s.ui, data: &s.data, overlays: vec![], slot: None, take_slot: slot, nav: HashMap::new(), press: 0, framed: 0, line: None, drop_depth: 0, clip: None, marks: None };
    // The top bar is one line: what the core adds goes beside it, not under it.
    let mut panel = if s.name == "topbar" { row().items_center() } else { col() }.key(format!("screen-{}", s.name)).w_full().h_full().min_h(0.0).gap(8.0);
    // One selection per screen, as a web page: a drag crosses from one of its
    // selectable texts into the next, Cmd+A after a click selects this screen
    // only (a group inside, such as a conversation, stays its own).
    panel = panel.selection_group(true);
    if let Some(e) = &s.error {
        panel = panel.child(
            el().key(format!("screen-error-{}", s.name)).w_full().padding(12.0).radius(theme::radius("sm").unwrap()).fill(c("red-tint")).border(1.0, c("red")).child(
                text(format!("Screen error, showing the last good view:\n{e}")).font(body(crate::theme::font_size::CAPTION, 400.0)).color(c("text-bright")).wrap().w_full().selectable(true),
            ),
        );
    }
    if s.stale {
        panel = panel.child(stale_marker::<S>(&s.name));
    }
    if let Some(n) = &s.last_good {
        panel = panel.child(b.node::<S>(n));
    }
    let missing = s.undrawn_extras();
    if !missing.is_empty() {
        panel = panel.child(fallback_extras::<S>(&s.name, &missing));
    }
    // A drag under way: its ghost at the pointer, over everything else.
    if let (Some(dr), Some(n)) = (s.ui.drag.as_ref().filter(|d| d.active), s.last_good.as_ref()) {
        if let Some(src) = find_keyed(n, &dr.key) {
            let mut g = ghost_of(src);
            g.style.w = Some(Size::Pt(dr.size[0]));
            g.style.lift = Some(theme::elevation::OVERLAY);
            let built = b.node::<S>(&g);
            b.overlays.push(
                el().key("screen-ghost")
                    .pin(Some(dr.at[0] + theme::drag::OFFSET), Some(dr.at[1] + theme::drag::OFFSET), None, None)
                    .w(dr.size[0])
                    .cursor(Cursor::Grabbing)
                    .a11y_hidden()
                    .transition(theme::still())
                    .child(built),
            );
        }
    }
    (panel, b.overlays, b.slot)
}

/// The press of a core-drawn element: an intent, checked as any.
fn press_intent<S: Host>(s: &mut S, screen: &str, name: &str, args: &J) {
    match intent::parse(&serde_json::json!({ "kind": "intent", "name": name, "args": args })) {
        Ok(list) => s.intents(screen, list),
        Err(e) => log::warn!("{screen}: {e}"),
    }
}

/// The persistent marker on an override made for an older built-in: its
/// press opens the core's dialog to restore the built-in (`screen_restore`).
fn stale_marker<S: Host>(name: &str) -> El {
    let screen: Rc<str> = name.into();
    let line = if name == "topbar" { "Old copy".to_string() } else { format!("Your {name} screen is a customised copy made for an older version. Restore…") };
    row()
        .key(format!("screen-stale-{name}"))
        .gap(theme::spacing::INLINE)
        .px(theme::spacing::CHIP_X)
        .py(theme::spacing::XXS)
        .items_center()
        .radius(theme::radius("xs").unwrap())
        .fill(c("amber-tint"))
        .border(1.0, c("amber"))
        .role("button")
        .cursor(Cursor::Pointer)
        .help(format!("Your {name} screen is a customised copy made for an older version; new features may be missing, and colours it writes as #rrggbb do not follow the theme. Ask Jarvis to update it, or restore the built-in."))
        .child(rune::icon(crate::icons::get("warning").unwrap(), 12.0).color(c("amber")))
        .w_full()
        .child(text(line).font(body(crate::theme::font_size::CAPTION, 500.0)).color(c("text-bright")).wrap().grow(1.0).min_w(0.0))
        .on_press(move |s: &mut S| press_intent(s, &screen, "screen_restore", &serde_json::json!({ "screen": &*screen })))
}

/// Extras this screen did not draw, drawn by the core under it (an old
/// override cannot hide a feature): `(group, extra)`.
fn fallback_extras<S: Host>(name: &str, missing: &[(String, J)]) -> El {
    let screen: Rc<str> = name.into();
    let mut strip = row().key(format!("screen-extras-{name}")).gap(4.0).flex_wrap().items_center().w_full();
    let mut group = None;
    for (g, e) in missing {
        if group.as_deref() != Some(g.as_str()) && !g.is_empty() {
            strip = strip.child(text(format!("{g}:")).font(body(crate::theme::font_size::CAPTION, 500.0)).color(c("text-muted")));
        }
        group = Some(g.clone());
        let (fg, tint) = tone(e["tone"].as_str().unwrap_or(""));
        let mut label = e["label"].as_str().unwrap_or("").to_string();
        if let Some(n) = e["count"].as_u64() {
            label = if label.is_empty() { n.to_string() } else { format!("{label} {n}") };
        }
        let mut b = row()
            .key(format!("screen-extras-{name}-{g}-{}", e["id"].as_str().unwrap_or("")))
            .gap(theme::spacing::XS)
            .px(theme::spacing::CHIP_X)
            .py(theme::spacing::CHIP_Y)
            .items_center()
            .radius(theme::radius("xs").unwrap())
            .fill(hex(tint))
            .border(1.0, hex(fg));
        if let Some(h) = e["help"].as_str().filter(|h| !h.is_empty()) {
            b = b.help(h.to_string());
        }
        if let Some(i) = e["icon"].as_str().and_then(crate::icons::get) {
            b = b.child(rune::icon(i, 12.0).color(hex(fg)));
        }
        if !label.is_empty() {
            b = b.child(text(label).font(body(crate::theme::font_size::CAPTION, 500.0)).color(hex(fg)));
        }
        if let (Some(n), args) = (e["intent"]["name"].as_str().map(str::to_string), e["intent"]["args"].clone()) {
            let screen = screen.clone();
            b = b.role("button").cursor(Cursor::Pointer).on_press(move |s: &mut S| press_intent(s, &screen, &n, &args));
        }
        strip = strip.child(b);
    }
    strip
}

impl ScreenState {
    /// The extras of this screen's place (`data.app.extras`) its last view
    /// did not draw (no element with the extra's key): `(group, extra)`.
    /// Only the top bar and the sandbox list host extras; a sandbox's are
    /// looked for only when its row is drawn (a filter hides rows).
    pub fn undrawn_extras(&self) -> Vec<(String, J)> {
        let Some(tree) = &self.last_good else { return vec![] };
        let mut keys = std::collections::HashSet::new();
        let mut texts = std::collections::HashSet::new();
        fn walk<'a>(n: &'a Node, keys: &mut std::collections::HashSet<&'a str>, texts: &mut std::collections::HashSet<&'a str>) {
            if let Some(k) = &n.key {
                keys.insert(k.as_str());
            }
            texts.insert(n.text.as_str());
            for c in &n.children {
                walk(c, keys, texts);
            }
        }
        walk(tree, &mut keys, &mut texts);
        // A menu's items count as drawn (`<id>-<item>`): the top bar puts the
        // extras that do not fit into one (topbar.luau, "extra-topbar").
        let mut items = std::collections::HashSet::new();
        fn menus(n: &Node, items: &mut std::collections::HashSet<String>) {
            if let Some(id) = &n.id {
                for it in &n.items {
                    items.insert(format!("{id}-{}", it.id));
                }
            }
            for c in &n.children {
                menus(c, items);
            }
        }
        menus(tree, &mut items);
        keys.extend(items.iter().map(String::as_str));
        let x = &self.data["app"]["extras"];
        let mut out = vec![];
        match self.name.as_str() {
            "topbar" => {
                for e in x["topbar"].as_array().into_iter().flatten() {
                    // Drawn elsewhere by the core's own rule: New in the
                    // sidebar's header, Requests/Network/Setup in the left rail.
                    if e["in_sidebar"] == true || e["in_rail"] == true {
                        continue;
                    }
                    if !keys.contains(format!("extra-topbar-{}", e["id"].as_str().unwrap_or("")).as_str()) {
                        out.push((String::new(), e.clone()));
                    }
                }
            }
            "sandboxes" => {
                for sb in self.data["sandboxes"].as_array().into_iter().flatten() {
                    let n = sb["name"].as_str().unwrap_or("");
                    if !keys.contains(format!("row-{n}").as_str()) && !texts.contains(n) {
                        continue;
                    }
                    // A sessions disclosure (`sessions-<name>`) accounts for the
                    // rows it holds, open or shut.
                    let folded = keys.contains(format!("sessions-{n}").as_str());
                    for (place, prefix) in [("sandboxes", "extra-sandbox"), ("rows", "extra-row")] {
                        if folded && place == "rows" {
                            continue;
                        }
                        for e in x[place][n].as_array().into_iter().flatten() {
                            if !keys.contains(format!("{prefix}-{n}-{}", e["id"].as_str().unwrap_or("")).as_str()) {
                                out.push((n.to_string(), e.clone()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        out
    }
}

/// The key of a row an overlay's screen hands to the core's header: drawn
/// right after the overlay's title (a sandbox picker beside "Files"), not
/// where it sits in the screen's tree.
pub const TITLE_SLOT: &str = "title-slot";

struct Build<'a> {
    name: Rc<str>,
    ui: &'a Ui,
    /// What the core handed the screen: a scope picker reads its sandboxes here.
    data: &'a J,
    overlays: Vec<El>,
    /// The [`TITLE_SLOT`] row, built apart when `take_slot` (an overlay).
    slot: Option<El>,
    take_slot: bool,
    /// Filled by a `group = "list"` container for its items (the pressable
    /// rows inside it, at any depth, not inside another item): the keys of
    /// the items before and after each (Up and Down move there).
    nav: HashMap<String, (Option<String>, Option<String>)>,
    /// Pressable boxes (`on`) around the node being built: their texts are
    /// not selectable unless the screen says so (a click presses the box).
    press: u32,
    /// `frame` boxes around the node being built: a field inside one draws
    /// bare (the frame is its ground, edge and ring).
    framed: u32,
    /// The line the node being built is on, when it is on one ([`line_in`]),
    /// and whether that line holds text in the UI face ([`line_has_ui`]):
    /// a monospace text on such a line draws on the UI face's baseline.
    line: Option<bool>,
    /// Drop targets around the node being built ([`DropAt::depth`]).
    drop_depth: u32,
    /// The key of the scroll viewport around the node being built.
    clip: Option<String>,
    /// The `marks` of the nearest box around the node being built that has
    /// some, with that box's key (each painted mark is keyed `<box>-mark-<n>`).
    marks: Option<(Rc<str>, Rc<[Mark]>)>,
}

/// The items of a list group, in reading order: rows and columns with `on`,
/// at any depth (a group's rows may sit inside blocks), not inside another.
fn list_items(n: &Node, out: &mut Vec<String>) {
    for k in &n.children {
        if matches!(k.kind, Kind::Row | Kind::Column) && k.on.is_some() {
            if let Some(key) = key_of(k) {
                out.push(key);
            }
        } else {
            list_items(k, out);
        }
    }
}

fn arg_key(v: &J) -> String {
    match v {
        J::String(s) => s.clone(),
        J::Number(n) => n.to_string(),
        J::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// The highlights of a box's `marks` (those `which` names) on a text
/// showing `content`: each where the content still holds its quote at its
/// bytes, keyed `<box>-mark-<n>` (`n` its place in the box's list).
fn marked((group, marks): &(Rc<str>, Rc<[Mark]>), content: &str, which: impl Fn(&Mark) -> bool) -> Vec<rune::TextHighlight> {
    marks
        .iter()
        .enumerate()
        .filter(|(_, m)| which(m) && content.get(m.from..m.to) == Some(m.quote.as_str()))
        .map(|(i, m)| rune::TextHighlight::new(m.from..m.to, hex(tone(&m.tone).1)).radius(theme::corner::MARK).key(format!("{group}-mark-{i}")))
        .collect()
}

/// The element's Rune key: its `key`, else `<on>-<arg>` for anything that
/// reacts, else none.
pub(crate) fn key_of(n: &Node) -> Option<String> {
    n.key.clone().or_else(|| match n.kind {
        Kind::Input | Kind::Textarea | Kind::Menu | Kind::Select | Kind::Split => n.id.clone(),
        _ => n.on.as_ref().map(|on| {
            let a = arg_key(&n.arg);
            if a.is_empty() {
                on.clone()
            } else {
                format!("{on}-{a}")
            }
        }),
    })
}

fn fire<S: Host>(s: &mut S, screen: &str, action: &str, arg: &J, value: &J) {
    let t = crate::perf::start();
    let asked = s.screen(screen).act_deferred(action, arg, value);
    crate::perf::done(t, || format!("act {screen}.{action} (the screen's action)"));
    if let Some(intents) = asked {
        if !intents.is_empty() {
            let t = crate::perf::start();
            let names: Vec<&'static str> = if t.is_some() { intents.iter().map(|i| i.name()).collect() } else { vec![] };
            s.intents(screen, intents);
            crate::perf::done(t, || format!("intents {screen} {names:?} (handling, then push_data)"));
        }
    }
    // Drawn once, with the intents' data when there were any.
    s.screen(screen).render_if_stale();
}

/// The ground and edge of an `input` or `textarea`: a chat input
/// (`tone = "compose"`) on its own raised ground, the rest plain. Disabled,
/// a chat input keeps the panel's ground under a quiet edge, so it reads as
/// closed rather than as a place to write. A plain field lightens under the
/// pointer. The same look frames a `frame` box ([`frame_ground`]); a field
/// inside one draws bare.
fn field_ground(e: El, n: &Node) -> El {
    ground_of(e, n.tone.as_deref() == Some("compose"), n.disabled)
}

fn ground_of(e: El, compose: bool, disabled: bool) -> El {
    match (compose, disabled) {
        (true, false) => e.fill(c("compose")).border(theme::stroke::HAIRLINE, c("compose-edge")),
        (true, true) => e.fill(c("bg")).border(theme::stroke::HAIRLINE, c("border")).opacity(theme::DISABLED_OPACITY),
        (false, false) => e.fill(c("bg")).border(theme::stroke::HAIRLINE, c("control-border")).hover(c("hover-subtle")).focus_within_flat(),
        (false, true) => e.fill(c("bg")).border(theme::stroke::HAIRLINE, c("control-border")),
    }
}

/// A `frame` box: the field's ground around the field and what sits beside
/// it, its corner the composer's (a chat input) or a control's, the focus
/// ring on the frame while anything inside has the keyboard. Closed when
/// the field inside is (a disabled compose field).
fn frame_ground(e: El, n: &Node) -> El {
    let compose = n.frame.as_deref() == Some("compose");
    let field = find_field(n);
    let disabled = field.is_some_and(|f| f.disabled);
    let radius = if compose { theme::corner::COMPOSER } else { theme::corner::CONTROL };
    ground_of(e, compose, disabled).radius(radius).focus_within_ring(theme::focus::W, theme::focus::OUT, c("focus"))
}

/// The first field (`input` or `textarea`) inside `n`.
fn find_field(n: &Node) -> Option<&Node> {
    n.children.iter().find_map(|k| if matches!(k.kind, Kind::Input | Kind::Textarea) { Some(k) } else { find_field(k) })
}

/// Whether node `n` is a chat input: where dictation may write.
pub fn is_compose(n: &Node) -> bool {
    matches!(n.kind, Kind::Input | Kind::Textarea) && n.tone.as_deref() == Some("compose")
}

/// The chat input of tree `n` whose key is `key`, or with `key` `None` the
/// first one drawn (the Sessions composer when F9 finds nothing focused).
pub fn find_compose<'a>(n: &'a Node, key: Option<&str>) -> Option<&'a Node> {
    if is_compose(n) && key.is_none_or(|k| key_of(n).as_deref() == Some(k)) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find_compose(c, key))
}

/// Dictated words, already masked by the daemon, put into screen
/// `screen`'s chat input `key` at its caret (at its end with `at_end`), a
/// space apart from what is there, then its `on` action fired as if typed:
/// the words become the screen's draft, nothing is sent. Refused when the
/// input is gone, is not a chat input, is disabled, or its `arg` is no
/// longer `arg` (the Sessions composer moved to another session).
pub fn type_into<S: Host>(s: &mut S, screen: &str, key: &str, arg: &J, words: &str, at_end: bool) -> Result<usize, &'static str> {
    let st = s.screen(screen);
    let n = st.last_good.as_ref().and_then(|t| find_compose(t, Some(key))).ok_or("the field is gone")?;
    if n.disabled {
        return Err("the field takes no words now");
    }
    if &n.arg != arg {
        return Err("the session changed while you spoke");
    }
    let (id, on, value) = (n.id.clone().unwrap_or_default(), n.on.clone(), n.value.as_str().unwrap_or("").to_string());
    let edit = &mut st.ui.edits.entry(id.clone()).or_insert_with(|| (TextEdit::new(value.clone()), Some(value))).0;
    if at_end {
        edit.set_caret(edit.text.len());
    }
    let caret = edit.range().0;
    let before = edit.text[..caret].chars().next_back();
    let words = words.trim();
    let gap = if before.is_some_and(|c| !c.is_whitespace()) { " " } else { "" };
    edit.insert(&format!("{gap}{words}"));
    let text = edit.text.clone();
    if let Some(on) = on {
        let arg = arg.clone();
        s.screen(screen).ui.editing = true;
        fire(s, screen, &on, &arg, &J::String(text));
        s.screen(screen).ui.editing = false;
    }
    Ok(words.chars().count())
}

fn apply(mut e: El, st: &Style, help: &Option<String>) -> El {
    match st.w {
        Some(Size::Pt(w)) => e = e.w(w),
        Some(Size::Full) => e = e.w_full(),
        None => {}
    }
    match st.h {
        Some(Size::Pt(h)) => e = e.h(h),
        Some(Size::Full) => e = e.h_full(),
        None => {}
    }
    if let Some(v) = st.min_w {
        e = e.min_w(v);
    }
    if let Some(v) = st.max_w {
        e = e.max_w(v);
    }
    if let Some(v) = st.min_h {
        e = e.min_h(v);
    }
    if let Some(v) = st.max_h {
        e = e.max_h(v);
    }
    if let Some(g) = st.grow {
        e = e.grow(g).min_w(st.min_w.unwrap_or(0.0));
    }
    if let Some(p) = st.pad {
        e = e.padding(p);
    }
    if let Some(p) = st.px {
        e = e.px(p);
    }
    if let Some(p) = st.py {
        e = e.py(p);
    }
    if let Some(f) = st.fill {
        e = e.fill(hex(f));
    }
    if let Some(b) = st.border {
        e = e.border(1.0, hex(b));
    }
    if let Some(r) = st.radius {
        e = e.radius(r);
    }
    if let Some(o) = st.opacity {
        e = e.opacity(o);
    }
    if let Some([l, t, r, b]) = st.pin {
        e = e.pin(l, t, r, b);
    }
    if let Some(l) = st.lift {
        e = theme::lift(e, l);
    }
    if let Some(h) = help {
        e = e.help(h.clone());
    }
    e
}

/// A `paint` prop as Rune's vector shape (`rune::Shape`, crates/rune/src/shape.rs at the
/// pinned rev): each stroke a round-capped polyline, each dot a filled 20-gon, or a ring.
pub fn paint_shape(p: &crate::luau::Paint) -> rune::Shape {
    let mut sh = rune::Shape::new();
    for (pts, w, c) in &p.strokes {
        sh = sh.stroke(pts.clone(), *w, hex(*c));
    }
    for ([x, y], r, c, hollow) in &p.dots {
        let ring: Vec<[f32; 2]> = (0..20).map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 20.0;
            [x + r * a.cos(), y + r * a.sin()]
        }).collect();
        sh = if *hollow { sh.stroke_with(ring, true, 1.5, rune::LineCap::Round, hex(*c)) } else { sh.fill(ring, hex(*c)) };
    }
    sh
}

/// The line `n` and its children are on, given the line around it: a row
/// starts one, or is part of the one it is on; a column of one child (a
/// slot, a chip's state word) stays on its line; a column of more is a
/// block of lines, and a list, a scroll or a split a block of its own.
/// `Some(true)`: the line holds text in the UI face ([`line_has_ui`]).
fn line_in(n: &Node, outer: Option<bool>) -> Option<bool> {
    match n.kind {
        Kind::Row => Some(outer.unwrap_or_else(|| line_has_ui(n))),
        Kind::Column if n.children.len() == 1 => outer,
        Kind::Text => outer,
        _ => None,
    }
}

/// Whether a row's line holds text in the UI face, beside which a
/// monospace text takes the UI face's baseline: a text, a badge, a
/// button's, a box's or a menu's label, a field, not in monospace, on the
/// row or on the rows and one-child columns inside it. A pinned child
/// floats over the line, not on it. Icons and dots are not text: beside
/// them alone, a monospace text keeps its own baseline, where it sits on
/// their middle.
fn line_has_ui(n: &Node) -> bool {
    n.children.iter().filter(|c| c.style.pin.is_none()).any(|c| match c.kind {
        Kind::Row => line_has_ui(c),
        Kind::Column => c.children.len() == 1 && line_has_ui(c),
        Kind::Text | Kind::Badge | Kind::Button | Kind::Checkbox | Kind::Menu => !c.style.mono && !c.text.trim().is_empty(),
        Kind::Select | Kind::Input | Kind::Textarea | Kind::Markdown => !c.style.mono,
        _ => false,
    })
}

/// The least width a field keeps beside other things on its row (points).
pub const INPUT_MIN: f32 = 160.0;

/// A field (an input or a select) whose screen set no width of its own.
/// A scope picker is not a field: it is as wide as its sandbox's name.
fn free_input(n: &Node) -> bool {
    matches!(n.kind, Kind::Input | Kind::Select) && n.style.w.is_none() && n.style.grow.is_none() && n.style.min_w.is_none() && crate::scope::spec(&n.scope).is_none() && !crate::switch::is_switch(n)
}

/// A row holding a control (a button, a checkbox, a field, a menu) whose
/// parts may wrap onto a second line rather than run out of their box when
/// they do not fit side by side: a text that truncates must also grow (it then
/// takes what is left and never forces the wrap itself). Not in the
/// [`chrome`], whose rows have their own fit.
fn wrapping_row(screen: &str, n: &Node) -> bool {
    n.kind == Kind::Row
        && !chrome(screen)
        && n.children.len() > 1
        && n.children.iter().any(|c| matches!(c.kind, Kind::Button | Kind::Checkbox | Kind::Menu | Kind::Select | Kind::Input))
        && n.children.iter().all(|c| !(c.kind == Kind::Text && c.style.truncate && c.style.grow.is_none()))
}

/// Whether a screen's height is its content's: no scroll area, split or
/// box grown downwards that would need a height given to it (a modal then
/// fits it). A box grown inside a row takes width, not height: two cards
/// sharing a row do not make their dialog as tall as the window.
pub fn sized_by_content(n: &Node) -> bool {
    fn fits(n: &Node, in_row: bool) -> bool {
        !matches!(n.kind, Kind::Scroll | Kind::Split)
            && (in_row || n.style.grow.is_none())
            && n.children.iter().all(|c| fits(c, n.kind == Kind::Row))
    }
    fits(n, false)
}

/// The window's chrome: the top bar and the sidebar, drawn by the screens
/// `topbar` and `sandboxes`. Their rows have their own fit (`bar.rs`,
/// compact rows: no [`wrapping_row`]) and their text is not selectable by
/// default (labels beside controls, nothing to copy); `selectable = true`
/// still opts a text in.
pub fn chrome(screen: &str) -> bool {
    matches!(screen, "topbar" | "sandboxes")
}

fn boxed(e: El, st: &Style) -> El {
    let mut e = e;
    if let Some(g) = st.gap {
        e = e.gap(g);
    }
    // The selectable texts inside: one selection, across them.
    if st.selection_group {
        e = e.selection_group(true);
    }
    e = match st.align {
        Some(Align::Start) => e.items_start(),
        Some(Align::Center) => e.items_center(),
        Some(Align::End) => e.items_end(),
        Some(Align::Stretch) => e.items_stretch(),
        None => e,
    };
    match st.justify {
        Some(Justify::Start) => e.justify_start(),
        Some(Justify::Center) => e.justify_center(),
        Some(Justify::End) => e.justify_end(),
        Some(Justify::Between) => e.justify_between(),
        None => e,
    }
}

impl Build<'_> {
    /// Whether a `text` or `markdown` with no `selectable` of its own can be
    /// selected: yes, but not inside a pressable box (a click presses it, as
    /// today) and not in the [`chrome`].
    fn selectable_default(&self) -> bool {
        self.press == 0 && !chrome(&self.name)
    }

    fn node<S: Host>(&mut self, n: &Node) -> El {
        let st = &n.style;
        let key = key_of(n);
        let name = self.name.clone();
        let outer = self.line;
        self.line = line_in(n, outer);
        let e = match n.kind {
            Kind::Text => {
                // `pills`: markers drawn as keyword pills; still one text element.
                let vocab = st.pills.as_deref().filter(|_| n.text.contains("[[")).and_then(crate::emphasis::for_screen);
                let pills = vocab.is_some();
                let style = text_style(st, 13.0, 400.0);
                let mut t = match vocab {
                    Some(v) => {
                        let (mut content, mut spans) = (String::new(), vec![]);
                        crate::emphasis::rich_into(&n.text, &v, &crate::emphasis::screen_palette(), &mut content, &mut spans);
                        // Capsules: the radius half the span background's height (views2).
                        rune::rich(content, spans).span_radius(crate::emphasis::span_radius(st.size.unwrap_or(13.0).max(12.0)))
                    }
                    None => text(n.text.clone()),
                }
                .font(style)
                .color(hex(st.color.unwrap_or(theme::color_value("text").unwrap())));
                // One line of monospace text on a line that holds UI text
                // (Build::line) draws on the UI face's baseline
                // (theme::on_ui_baseline): one baseline per line. Its box
                // keeps its height, so nothing moves in layout. Beside an
                // icon or a dot alone it keeps its own, where its letters
                // sit on their middle (the shift would put them 1.25 pt
                // under it). Not with pills (their capsules follow the
                // line box), with padding or a least or most height of its
                // own (the box would change), or over more than one line.
                if st.mono && self.line == Some(true) && !pills && !st.wrap && !n.text.contains('\n') && st.pad.is_none() && st.py.is_none() && st.min_h.is_none() && st.max_h.is_none() {
                    if let Some((on_ui, h)) = theme::on_ui_baseline(style) {
                        t = t.font(on_ui).h(h);
                    }
                }
                if st.wrap {
                    t = t.wrap();
                }
                // A text that truncates also gives way when its row is short
                // (it shrinks before its siblings are pushed out).
                if st.truncate {
                    t = t.truncate().shrink();
                }
                // Read-only text the person may select and copy.
                if st.selectable.unwrap_or_else(|| self.selectable_default()) {
                    t = t.selectable(true);
                }
                // The box's marks on this text, while it holds their quotes.
                if let (Some(marks), Some(k)) = (&self.marks, &key) {
                    let (marks, k) = (marks.clone(), k.clone());
                    t = t.highlight_texts(move |content| marked(&marks, content, |m| m.key == k));
                }
                t
            }
            Kind::Row | Kind::Column => {
                let nav = if n.on.is_some() { key.as_ref().and_then(|k| self.nav.get(k).cloned()) } else { None };
                let folds = n.folds && n.kind == Kind::Column && !reduced_motion();
                let mut b = boxed(if n.kind == Kind::Row { row().items_center() } else { col() }, st);
                // A list group: each pressable item learns its neighbours' keys.
                if n.group.is_some() {
                    let mut items = vec![];
                    list_items(n, &mut items);
                    for (i, k) in items.iter().enumerate() {
                        let prev = i.checked_sub(1).map(|j| items[j].clone());
                        self.nav.insert(k.clone(), (prev, items.get(i + 1).cloned()));
                    }
                }
                // A field and its button on one row: the field takes the room
                // the others leave (never pushing them out of the row) down to
                // `INPUT_MIN`; under that the row wraps, the button under it.
                let field_row = n.kind == Kind::Row && n.children.iter().any(free_input);
                // `wrap = true` on a row: its children go onto more lines (a line of chips).
                if field_row || wrapping_row(&self.name, n) || (n.kind == Kind::Row && st.wrap) {
                    b = b.flex_wrap();
                }
                let pressable = n.on.is_some();
                self.press += pressable as u32;
                let framed = n.frame.is_some();
                self.framed += framed as u32;
                let depth = self.drop_depth;
                self.drop_depth += n.drop.is_some() as u32;
                let outer_marks = if n.marks.is_empty() { None } else { self.marks.replace((key.as_deref().unwrap_or("marks").into(), n.marks.clone().into())) };
                for k in n.children.iter() {
                    if self.take_slot && k.key.as_deref() == Some(TITLE_SLOT) && self.slot.is_none() {
                        self.slot = Some(self.node::<S>(k));
                        continue;
                    }
                    let child = self.node::<S>(k);
                    let child = if field_row && free_input(k) { child.grow(1.0).min_w(INPUT_MIN) } else { child };
                    // A folding column: each child glides to its new height.
                    let child = if folds { child.fold_glide(FOLD) } else { child };
                    b = b.child(child);
                }
                self.press -= pressable as u32;
                self.framed -= framed as u32;
                self.drop_depth = depth;
                if !n.marks.is_empty() {
                    self.marks = outer_marks;
                }
                if let (Some(menu), Some(group)) = (&n.selection_menu, &key) {
                    let (name, g) = (self.name.clone(), group.clone());
                    b = b.on_selection_change(move |s: &mut S, ch: &rune::SelectionChange, _tx: &mut rune::Tx| selection_heard(s, &name, &g, ch));
                    if let Some(sel) = self.ui.selection.as_ref().filter(|x| x.open && &x.group == group) {
                        self.selection_menu::<S>(menu, sel);
                    }
                }
                if framed {
                    b = frame_ground(b, n);
                }
                if folds {
                    b = b.growth(rune::GrowthSpec { spring: FOLD, ..Default::default() });
                }
                // `drag`: its element key (its own, else `drag-<payload>`).
                let drag_me = n.drag.as_ref().map(|p| key.clone().unwrap_or_else(|| format!("drag-{p}")));
                if let Some(on) = &n.on {
                    let (on, arg) = (on.clone(), n.arg.clone());
                    let me = drag_me.clone();
                    b = b.role("button").cursor(Cursor::Pointer).hover(hex(st.hover.unwrap_or(theme::color_value("surface").unwrap()))).press(theme::press()).on_press(move |s: &mut S| {
                        // The release that ended a drag over the element is no press.
                        if let Some(k) = &me {
                            let ui = &mut s.screen(&name).ui;
                            if ui.swallow.as_deref() == Some(k.as_str()) {
                                ui.swallow = None;
                                return;
                            }
                        }
                        fire(s, &name, &on, &arg, &J::Null)
                    });
                    if n.keep_focus {
                        b = b.preserve_focus_on_press(true);
                    }
                    if let Some(h) = &n.help {
                        b = b.label(h.clone());
                    }
                    if n.selected {
                        // Screen readers hear it as the current item.
                        b = b.focus_selected(true).label(format!("{} (selected)", n.help.clone().unwrap_or_default()));
                    }
                    if n.on_space.is_some() || nav.is_some() || n.on_left.is_some() || n.on_right.is_some() {
                        let (name, arg, sp) = (self.name.clone(), n.arg.clone(), n.on_space.clone());
                        let (lf, rt) = (n.on_left.clone(), n.on_right.clone());
                        let (prev, next) = nav.unwrap_or((None, None));
                        let me = key.clone();
                        b = b.on_key(move |s: &mut S, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
                            let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo || ev.mods.shift);
                            if !plain {
                                return false;
                            }
                            // Only when the row itself has the keyboard, not a button inside it.
                            if tx.focused() != me.as_deref() {
                                return false;
                            }
                            match &ev.key {
                                rune::Key::Text(t) if t == " " => {
                                    if let Some(sp) = &sp {
                                        fire(s, &name, sp, &arg, &J::Null);
                                        return true;
                                    }
                                    false
                                }
                                rune::Key::Left | rune::Key::Right => {
                                    let act = if ev.key == rune::Key::Left { &lf } else { &rt };
                                    match act {
                                        Some(a) => {
                                            fire(s, &name, a, &arg, &J::Null);
                                            true
                                        }
                                        None => false,
                                    }
                                }
                                rune::Key::Up | rune::Key::Down => {
                                    let to = if ev.key == rune::Key::Up { &prev } else { &next };
                                    if let Some(k) = to {
                                        tx.focus(k.clone(), true);
                                    }
                                    true
                                }
                                _ => false,
                            }
                        });
                    }
                } else if let Some(h) = st.hover {
                    b = b.hover(hex(h));
                }
                if let (Some(me), Some(payload)) = (drag_me, n.drag.clone()) {
                    if key.is_none() {
                        b = b.key(me.clone());
                    }
                    let held = self.ui.drag.as_ref().is_some_and(|d| d.active && d.key == me);
                    let nm = self.name.clone();
                    b = b.cursor(if held { Cursor::Grabbing } else { Cursor::Grab }).on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| drag_step(s, &nm, &me, &payload, d));
                }
                if let Some(dk) = drop_key(n) {
                    if key.is_none() {
                        b = b.key(dk.clone());
                    }
                    let (nm, name, on_drop, clip) = (self.name.clone(), n.drop.clone().unwrap_or_default(), n.on_drop.clone().unwrap_or_default(), self.clip.clone());
                    // Where it is, for the drag's hit test: a live read, no view.
                    b = b.on_layout_tx(move |s: &mut S, r: [f32; 4], tx: &mut rune::Tx| {
                        s.screen(&nm).ui.drops.insert(dk.clone(), DropAt { name: name.clone(), on_drop: on_drop.clone(), rect: r, depth, clip: clip.clone() });
                        tx.live_only();
                    });
                }
                if let Some(p) = &n.paint {
                    b = b.shape(paint_shape(p));
                }
                if n.hover_group {
                    b = b.hover_group();
                }
                if let Some(z) = n.hover_zone.clone() {
                    // The pointer over this element and moving in it, for the zone (`Zones`).
                    let el_key = key.clone().unwrap_or_else(|| format!("{z}#{}", n.children.len()));
                    let (nm, nm2, z2) = (self.name.clone(), self.name.clone(), z.clone());
                    b = b
                        .on_hover_change(move |s: &mut S, inside: bool, tx: &mut rune::Tx| {
                            s.screen(&nm).ui.zones.hover(&z, &el_key, inside, zone_now());
                            tx.wake_after(ZONE_CLOSE + Duration::from_millis(10));
                        })
                        .on_pointer_move_local(move |s: &mut S, _p: rune::PointerEvent, tx: &mut rune::Tx| {
                            s.screen(&nm2).ui.zones.moved(&z2, zone_now());
                            tx.wake_after(ZONE_OPEN + Duration::from_millis(10));
                        });
                }
                if n.clip {
                    b = b.clip_rounded(st.radius.unwrap_or(0.0));
                }
                if n.group.is_some() {
                    // Up and Down are the items' own (above), so Rune's roving stays out.
                    b = b.role("list");
                }
                b
            }
            Kind::List => {
                let mut l = theme::lift(col().w_full().fill(c("surface")).radius(theme::corner::CARD), theme::elevation::CARD);
                for (i, k) in n.children.iter().enumerate() {
                    if i > 0 {
                        l = l.child(el().w_full().h(1.0).fill(c("elevated")));
                    }
                    l = l.child(el().w_full().px(12.0).py(st.gap.unwrap_or(8.0)).child(self.node::<S>(k)));
                }
                l
            }
            Kind::Scroll => {
                let mut content = col().w_full().gap(st.gap.unwrap_or(0.0));
                let outer_clip = self.clip.clone();
                if key.is_some() {
                    self.clip = key.clone();
                }
                for k in &n.children {
                    content = content.child(self.node::<S>(k));
                }
                self.clip = outer_clip;
                let mut base = col().scroll(ScrollSpec { stick_bottom: n.stick_bottom }).w_full().min_h(0.0);
                if let Some(f) = n.fade.filter(|f| *f > 0.0) {
                    base = base.scroll_edge_fade(f);
                }
                // It holds drop targets: where it is, so one scrolled out takes no drop.
                if let Some(k) = key.clone().filter(|k| self.ui.drop_scrolls.contains(k)) {
                    let nm = self.name.clone();
                    base = base.on_layout_tx(move |s: &mut S, r: [f32; 4], tx: &mut rune::Tx| {
                        s.screen(&nm).ui.clips.insert(k.clone(), r);
                        tx.live_only();
                    });
                }
                let base = if st.h.is_none() && st.grow.is_none() { base.grow(1.0) } else { base };
                base.child(content)
            }
            Kind::Button => self.button::<S>(n, key.clone()),
            Kind::Input => {
                let id = n.id.clone().unwrap_or_default();
                let edit = self.ui.edits.get(&id).map(|e| e.0.clone()).unwrap_or_else(|| TextEdit::new(""));
                let (id2, id3) = (id.clone(), id.clone());
                let mut t = text_input(&edit, text_style(st, theme::font_size::BODY, 400.0))
                    .single_line()
                    .key(key.clone().unwrap_or_default())
                    .color(c("text-bright"))
                    .placeholder(n.placeholder.clone().unwrap_or_default(), c("text-muted"))
                    .w_full()
                    .on_edit(move |s: &mut S| &mut s.screen(&name).ui.edits.get_mut(&id2).expect("input synced").0);
                if n.secure {
                    t = t.secure();
                }
                if let Some(on) = n.on.clone() {
                    let (name, arg) = (self.name.clone(), n.arg.clone());
                    t = t.on_input_change(move |s: &mut S, _| {
                        let v = s.screen(&name).ui.edits.get(&id).map(|e| e.0.text.clone()).unwrap_or_default();
                        s.screen(&name).ui.editing = true;
                        fire(s, &name, &on, &arg, &J::String(v));
                        s.screen(&name).ui.editing = false;
                    });
                }
                if let Some(on) = n.on_submit.clone() {
                    let (name, arg) = (self.name.clone(), n.arg.clone());
                    t = t.on_submit(move |s: &mut S, _| {
                        let v = s.screen(&name).ui.edits.get(&id3).map(|e| e.0.text.clone()).unwrap_or_default();
                        fire(s, &name, &on, &arg, &J::String(v));
                    });
                }
                if n.disabled {
                    t = t.read_only(true);
                }
                // At least 28 pt (32 large); inside a frame, bare.
                let h = if n.large { theme::layout::LARGE_H } else { theme::layout::CONTROL_H };
                let shell = el().w_full().h(h).items_center();
                if self.framed > 0 {
                    shell.child(t)
                } else {
                    field_ground(shell.px(if n.large { theme::spacing::MD } else { theme::spacing::SM }), n).radius(theme::corner::CONTROL).focus_within_ring(theme::focus::W, theme::focus::OUT, c("focus")).child(t)
                }
            }
            Kind::Icon => {
                let i = crate::icons::get(&n.text).expect("checked icon");
                rune::icon(i, st.size.unwrap_or(theme::icon::MEDIUM)).color(hex(st.color.unwrap_or(theme::color_value("text").unwrap())))
            }
            Kind::Badge if n.pill => {
                // A count alone in a round bubble: the tone's colour filled,
                // the number in the page's dark (a mark and its label at once).
                let (fg, _) = tone(n.variant.as_deref().unwrap_or("blue"));
                // 16 pt high, 12 pt figures (the caption, tabular), a
                // pill for two digits rather than a stretched circle.
                el().h(16.0).min_w(16.0).px(theme::spacing::XS).items_center().justify_center().radius(theme::corner::PILL).fill(hex(fg)).child(text(n.text.clone()).font(TextStyle::new(crate::theme::font_size::CAPTION, 600.0).lh(16.0).features(theme::TABULAR)).color(c("bg")))
            }
            Kind::Badge => {
                let (fg, tint) = tone(n.variant.as_deref().unwrap_or("neutral"));
                // A quiet label: the tone's tint, its colour as text, no frame.
                el().px(theme::spacing::CHIP_X).py(theme::spacing::CHIP_Y).radius(theme::corner::CHIP).fill(hex(tint)).child(text(n.text.clone()).font(body(crate::theme::font_size::CAPTION, 500.0)).color(hex(fg)))
            }
            Kind::Dot => status_dot(n.variant.as_deref().unwrap_or("neutral"), n.dot_shape.as_deref().unwrap_or("solid"), n.pulse),
            Kind::Split => self.split::<S>(n),
            Kind::Spacer => {
                if st.w.is_none() && st.h.is_none() && st.grow.is_none() {
                    el().grow(1.0)
                } else {
                    el()
                }
            }
            Kind::Divider => {
                let col_ = hex(st.color.unwrap_or(theme::color_value("elevated").unwrap()));
                if n.vertical {
                    el().w(1.0).h_full().fill(col_)
                } else {
                    el().h(1.0).w_full().fill(col_)
                }
            }
            Kind::Select if crate::scope::spec(&n.scope).is_some() => self.scope::<S>(n, key.clone()),
            Kind::Select if crate::switch::is_switch(n) => {
                // A two-position switch (switch.rs): its action gets the other item's id.
                let (name, on, arg) = (self.name.clone(), n.on.clone().unwrap_or_default(), n.arg.clone());
                let k = key.clone().unwrap_or_else(|| n.id.clone().unwrap_or_default());
                crate::switch::view::<S>(n, k, Rc::new(move |s: &mut S, v: &str| fire(s, &name, &on, &arg, &J::String(v.to_string()))))
            }
            Kind::Menu | Kind::Select => self.menu::<S>(n, key.clone()),
            Kind::Checkbox => {
                let on = n.value.as_bool().unwrap_or(false);
                let mut b = el().w(16.0).h(16.0).radius(theme::corner::BOX).border(theme::stroke::HAIRLINE, c(if on { "blue" } else { "control-border" })).items_center().justify_center();
                if on {
                    b = b.fill(c("blue")).child(rune::icon(crate::icons::get("check").unwrap(), 12.0).color(c("bg")));
                } else if !n.disabled {
                    // Under the pointer the empty box lightens.
                    b = b.hover(c("hover-subtle"));
                }
                let mut r = row().gap(8.0).min_h(theme::layout::DENSE_H).items_center().child(b).child(text(n.text.clone()).font(body(crate::theme::font_size::BODY, 400.0)).color(c("text"))).role("checkbox").label(n.text.clone()).checked(on);
                if !n.disabled {
                    if let Some(act) = n.on.clone() {
                        let arg = n.arg.clone();
                        r = r.cursor(Cursor::Pointer).on_press(move |s: &mut S| fire(s, &name, &act, &arg, &J::Bool(!on)));
                    }
                } else {
                    r = r.opacity(theme::DISABLED_OPACITY);
                }
                r
            }
            Kind::Markdown => {
                let pills = st.pills.as_deref().and_then(crate::emphasis::for_screen);
                let look = crate::markdown::Look { color: st.color.unwrap_or(theme::color_value("text").unwrap()), size: st.size.unwrap_or(13.0), pills };
                let on_link: Option<Rc<dyn Fn(&mut S, &str, &mut rune::Tx)>> = n.on.clone().map(|on| {
                    let (name, arg) = (name.clone(), n.arg.clone());
                    Rc::new(move |s: &mut S, url: &str, _tx: &mut rune::Tx| fire(s, &name, &on, &arg, &J::String(url.to_string()))) as Rc<dyn Fn(&mut S, &str, &mut rune::Tx)>
                });
                let k = key.clone().unwrap_or_else(|| "md".into());
                let md = if st.selectable.unwrap_or_else(|| self.selectable_default()) {
                    crate::markdown::view_selectable::<S>(&n.text, &look, &k, on_link)
                } else {
                    crate::markdown::view::<S>(&n.text, &look, &k, on_link)
                };
                // Its blocks' marks (keyed `<key>-b<N>...`): a block's text
                // is matched by what it holds at the mark's bytes.
                match &self.marks {
                    Some(marks) if marks.1.iter().any(|m| m.key.starts_with(&format!("{k}-"))) => {
                        let (marks, prefix) = (marks.clone(), format!("{k}-"));
                        md.highlight_texts(move |content| marked(&marks, content, |m| m.key.starts_with(&prefix)))
                    }
                    _ => md,
                }
            }
            Kind::Textarea => {
                let id = n.id.clone().unwrap_or_default();
                let edit = self.ui.edits.get(&id).map(|e| e.0.clone()).unwrap_or_else(|| TextEdit::new(""));
                let (id2, id3) = (id.clone(), id.clone());
                // Lines that are read in a run: the reading line height.
                let size = st.size.unwrap_or(theme::font_size::BODY).max(theme::font_size::CAPTION);
                let line = (size * theme::LINE_HEIGHT_READ).round();
                let mut t = text_input(&edit, body(size, 400.0).lh(line))
                    .key(key.clone().unwrap_or_default())
                    .color(c("text-bright"))
                    .placeholder(n.placeholder.clone().unwrap_or_default(), c("text-muted"))
                    .w_full()
                    .on_edit(move |s: &mut S| &mut s.screen(&name).ui.edits.get_mut(&id2).expect("textarea synced").0);
                if let Some(on) = n.on.clone() {
                    let (name, arg, id) = (self.name.clone(), n.arg.clone(), id.clone());
                    t = t.on_input_change(move |s: &mut S, _| {
                        let v = s.screen(&name).ui.edits.get(&id).map(|e| e.0.text.clone()).unwrap_or_default();
                        s.screen(&name).ui.editing = true;
                        fire(s, &name, &on, &arg, &J::String(v));
                        s.screen(&name).ui.editing = false;
                    });
                }
                // Rune submits on a plain Return in a paragraph: here that is a new
                // line, and only Cmd (Ctrl elsewhere) + Return submits. With
                // `enter = "send"` (the Sessions composer) a plain Return submits
                // too. Either way Shift+Return is the editor's new line (it never
                // submits), a held Return submits once, and a Return that confirms
                // an input method's composition never reaches here (Rune keeps it).
                let (name2, arg, on_submit, enter_sends, disabled) = (self.name.clone(), n.arg.clone(), n.on_submit.clone(), n.enter_sends, n.disabled);
                t = t.on_submit(move |s: &mut S, tx: &mut rune::Tx| {
                    if disabled && enter_sends {
                        // A closed composer: Return sends nothing and writes nothing.
                    } else if tx.mods().cmd || enter_sends {
                        if let Some(on) = &on_submit {
                            let v = s.screen(&name2).ui.edits.get(&id3).map(|e| e.0.text.clone()).unwrap_or_default();
                            fire(s, &name2, on, &arg, &J::String(v));
                        }
                    } else if let Some(e) = s.screen(&name2).ui.edits.get_mut(&id3) {
                        let _ = e.0.paste("\n");
                    }
                });
                // A completion list under the screen's control: its keys, before the editor's.
                if let Some(on) = n.on_list_key.clone().filter(|_| !n.disabled) {
                    let (name, arg) = (self.name.clone(), n.arg.clone());
                    t = t.on_input_key(move |s: &mut S, ev: &rune::KeyEvent, _tx: &mut rune::Tx| {
                        if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo || ev.mods.shift {
                            return false;
                        }
                        let k = match ev.key {
                            rune::Key::Up => "up",
                            rune::Key::Down => "down",
                            rune::Key::Tab => "tab",
                            rune::Key::Enter => "enter",
                            rune::Key::Escape => "escape",
                            _ => return false,
                        };
                        fire(s, &name, &on, &arg, &J::String(k.into()));
                        true
                    });
                }
                if n.disabled {
                    t = t.read_only(true);
                }
                let lines = col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(t);
                if self.framed > 0 {
                    // Inside a frame, bare: the frame pads it.
                    col().w_full().h(n.rows as f32 * line).child(lines)
                } else {
                    let pad = theme::spacing::SM;
                    field_ground(col().w_full().h(n.rows as f32 * line + 2.0 * pad).px(theme::spacing::MD).py(pad), n).radius(theme::corner::CONTROL).focus_within_ring(theme::focus::W, theme::focus::OUT, c("focus")).child(lines)
                }
            }
            Kind::Image => match crate::picture::shown(key.as_deref().unwrap_or("")) {
                Some((px, (w, h))) => {
                    let (mw, mh) = (st.max_w.unwrap_or(w as f32), st.max_h.unwrap_or(h as f32));
                    let scale = (mw / w as f32).min(mh / h as f32).min(1.0);
                    let e = el().w((w as f32 * scale).max(1.0)).h((h as f32 * scale).max(1.0)).radius(theme::radius("xs").unwrap());
                    e.pixels_fit(&px, if n.fill_image { rune::SurfaceFit::Fill } else { rune::SurfaceFit::Fit })
                }
                None => el().px(8.0).py(4.0).radius(theme::radius("xs").unwrap()).fill(c("elevated")).child(text("picture not loaded").font(body(crate::theme::font_size::CAPTION, 400.0)).color(c("text-muted"))),
            },
            Kind::Surface if crate::feat::surface_owner(n.id.as_deref().unwrap_or("")).is_none() => {
                el().grow(1.0).w_full().padding(8.0).fill(c("elevated")).child(text(format!("no feature owns a surface '{}'", n.id.as_deref().unwrap_or(""))).font(body(crate::theme::font_size::CAPTION, 400.0)).color(c("text-muted")))
            }
            // A canvas no feature owns draws nothing and hears nothing.
            Kind::Canvas if crate::feat::surface_owner(n.id.as_deref().unwrap_or("")).is_none() => el(),
            Kind::Canvas => crate::surface_canvas::view::<S>(n.id.as_deref().unwrap_or(""), 2.0, |s: &mut S, id: &str, ev, tx| s.surface_event(crate::surface::SurfaceEvent::Canvas { surface: id.to_string(), ev }, tx)),
            Kind::Surface => crate::surface::view::<S>(n.id.as_deref().unwrap_or(""), |s: &mut S, ev, tx| s.surface_event(ev, tx), |s: &mut S, ev, down, tx| s.surface_key(ev, down, tx)),
            Kind::Progress => {
                let v = n.value.as_f64().unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                let (fg, _) = tone(n.variant.as_deref().unwrap_or("blue"));
                el().w_full().h(4.0).radius(theme::corner::PILL).fill(c("elevated")).child(el().w_frac(v).h_full().radius(theme::corner::PILL).fill(hex(fg)))
            }
        };
        self.line = outer;
        // Shown only while the nearest hover group is hovered or focused
        // (`reveal`), or only while it is not (`conceal`). Rune hit-tests at
        // the hovered level: a revealed node takes a press before it is
        // drawn, a concealed one none once it gives way.
        let e = if n.reveal {
            e.group_opacity(0.0, 1.0)
        } else if n.conceal {
            e.group_opacity(1.0, 0.0)
        } else {
            e
        };
        let e = match (&key, n.kind) {
            // Inputs and menus key their inner part.
            (Some(k), k2) if !matches!(k2, Kind::Input | Kind::Textarea | Kind::Menu | Kind::Select | Kind::Button | Kind::Markdown) => e.key(k.clone()),
            _ => e,
        };
        // Buttons and menus set their own tooltip, with the shortcut's keycaps.
        let help = if matches!(n.kind, Kind::Button | Kind::Menu | Kind::Select) { &None } else { &n.help };
        let mut e = apply(e, st, help);
        for (what, keys) in &n.shortcuts {
            e = e.help_row(what.clone()).help_keys(keys.clone());
        }
        e
    }

    /// The open menu of selection `sel` ("Selection menu"): under the
    /// selection's last line (the boxes [`read_selection`] read), drawn and
    /// dismissed as every menu is; a press on it keeps the selection.
    fn selection_menu<S: Host>(&mut self, menu: &SelectionMenu, sel: &Selected) {
        let Some([x, y, w, h]) = self.ui.sel_rects.borrow().last().copied() else { return };
        let group = sel.group.clone();
        let list = format!("{group}-selmenu");
        let anchor = format!("{list}-at");
        // What the menu hangs from: the last line's box, nothing to see or press.
        self.overlays.push(el().key(anchor.clone()).pin(Some(x), Some(y), None, None).w(w.max(1.0)).h(h.max(1.0)).a11y_hidden().transition(theme::still()));
        // A press outside closes it, and only that (the selection clears as
        // a press elsewhere clears it).
        let (name, g) = (self.name.clone(), group.clone());
        self.overlays.push(menu_scrim(format!("{list}-scrim"), move |s: &mut S| {
            if let Some(x) = s.screen(&name).ui.selection.as_mut().filter(|x| x.group == g) {
                x.open = false;
            }
        }));
        fn row_of<'a>(list: &str, it: &'a Item) -> MenuRow<'a> {
            MenuRow { key: format!("{list}-{}", it.id), label: &it.label, icon: it.icon.as_deref(), tone: it.tone.as_deref(), help: it.help.as_deref(), keys: &it.keys, count: None, chosen: false, disabled: it.disabled }
        }
        let rows: Vec<MenuRow> = menu.items.iter().filter(|i| !i.divider).map(|it| row_of(&list, it)).collect();
        let first = menu.items.iter().find(|i| !i.divider && !i.disabled).map(|i| i.id.clone());
        let mut items = col().key(format!("{list}-items")).w_full().shrink().min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false });
        for it in &menu.items {
            if it.divider {
                items = items.child(menu_divider());
                continue;
            }
            let mut r = menu_row(&row_of(&list, it));
            if !it.disabled {
                let (name, g, on, id) = (self.name.clone(), group.clone(), menu.on.clone(), it.id.clone());
                r = r.on_press(move |s: &mut S| {
                    let ui = &mut s.screen(&name).ui;
                    let Some(sel) = ui.selection.as_mut().filter(|x| x.group == g && x.open) else { return };
                    sel.open = false;
                    let value = selection_value(sel, &id);
                    fire(s, &name, &on, &J::String(id.clone()), &value);
                });
                if sel.by_key && first.as_deref() == Some(it.id.as_str()) {
                    r = r.autofocus();
                }
            }
            items = items.child(r);
        }
        // Modal, as a select's list: the keyboard goes into it (its first
        // item when the chord opened it), Escape or a press outside closes it
        // and only it. A menu's modal keeps the selection while it has the
        // keyboard (Rune, as a context menu over a selection).
        let (name, g) = (self.name.clone(), group.clone());
        self.overlays.push(
            menu_surface(list, anchor.clone(), rune::Align::End, menu_width(&rows))
                .anchored_fit(anchor, Side::Bottom, rune::Align::End, 4.0)
                .max_h(MENU_MAX_H)
                .keeps_text_selection()
                .label("Selection")
                .modal(true, move |s: &mut S| {
                    if let Some(x) = s.screen(&name).ui.selection.as_mut().filter(|x| x.group == g) {
                        x.open = false;
                    }
                })
                .child(items),
        );
    }

    fn button<S: Host>(&mut self, n: &Node, key: Option<String>) -> El {
        if n.compact {
            return self.compact_button::<S>(n, key);
        }
        let variant = n.variant.as_deref().unwrap_or("neutral");
        // No border: a button is its face's lightness. Hovered a step
        // lighter, pressed a step darker (theme::press) and a little smaller.
        let (fill, fg, hover) = match variant {
            "primary" => ("primary", "on-primary", "primary-hover"),
            "danger" => ("elevated", "red", "red-tint"),
            "ghost" => ("", "text-muted", "elevated"),
            _ => ("elevated", "text", "active-bg"),
        };
        // A tone (colour by meaning) colours the icon and the label, and
        // tints the button under the pointer and the keyboard focus.
        let toned = n.tone.as_deref().filter(|t| *t != "neutral" && variant != "primary").map(action_tone);
        let fg = n.style.color.map(hex).or(toned.map(|t| hex(t.0))).unwrap_or_else(|| c(fg));
        // At least 28 pt square (24 dense, 32 large), the icon centred; a
        // label pads 12 (8 dense, 16 large). An icon alone on the primary
        // face is round (the composer's Send).
        let (h, size, icon, px) = if n.dense {
            (theme::layout::DENSE_H, theme::font_size::CAPTION, theme::icon::MEDIUM, theme::spacing::SM)
        } else if n.large {
            (theme::layout::LARGE_H, theme::font_size::BODY, theme::icon::MEDIUM, theme::spacing::LG)
        } else {
            (theme::layout::CONTROL_H, theme::font_size::BODY, theme::icon::MEDIUM, theme::spacing::MD)
        };
        let only_icon = n.text.is_empty();
        let name = n.label.clone().unwrap_or_else(|| if only_icon { n.help.clone().unwrap_or_else(|| n.icon.clone().unwrap_or_default()) } else { n.text.clone() });
        let radius = if only_icon && variant == "primary" {
            theme::corner::PILL
        } else if n.dense {
            theme::corner::CHIP
        } else {
            theme::corner::CONTROL
        };
        let mut b = row().gap(theme::spacing::INLINE).items_center().justify_center().h(h).min_w(h).px(if only_icon { 0.0 } else { px }).radius(radius).role("button").label(name);
        if !fill.is_empty() {
            b = b.fill(c(fill));
        }
        if let Some(k) = key {
            b = b.key(k);
        }
        if n.busy && !n.disabled {
            // The spinner takes the icon's slot, or leads the label.
            b = b.child(busy_spinner(icon, fg));
        } else if let Some(i) = n.icon.as_deref().and_then(crate::icons::get) {
            b = b.child(rune::icon(i, icon).color(fg));
        }
        if !only_icon {
            b = b.child(text(n.text.clone()).font(text_style(&n.style, size, 500.0)).color(fg).truncate().min_w(0.0));
        }
        if let Some(h) = &n.help {
            // The tooltip names the action and its shortcut (apply() sets the help itself).
            b = b.help(h.clone()).help_keys(n.keys.clone());
        }
        if n.disabled {
            return b.opacity(theme::DISABLED_OPACITY).disabled(true);
        }
        if n.busy {
            // Working: its own colours, no press, no hover, no pointer; the
            // tree says busy (not disabled, which assistive tech reads as dimmed).
            return b.busy(true);
        }
        if n.skip_tab {
            b = b.tab_index(-1);
        }
        if let Some((_, tint)) = toned {
            b = b.focus_highlight(hex(tint));
        }
        let (name, on, arg) = (self.name.clone(), n.on.clone().unwrap_or_default(), n.arg.clone());
        let hover = n.style.hover.map(hex).or(toned.map(|t| hex(t.1))).unwrap_or_else(|| c(hover));
        b.hover(hover).pressable().cursor(Cursor::Pointer).on_press(move |s: &mut S| fire(s, &name, &on, &arg, &J::Null))
    }

    /// A button one text line tall: a 20 pt framed square (or a label
    /// padded 6), inside a 24 pt target with no fill of its own. Its tone
    /// colours the icon and tints the target on hover.
    fn compact_button<S: Host>(&mut self, n: &Node, key: Option<String>) -> El {
        let tone = n.tone.as_deref().unwrap_or("neutral");
        let (fg, tint) = action_tone(tone);
        let only_icon = n.text.is_empty();
        let name = if only_icon { n.help.clone().unwrap_or_else(|| n.icon.clone().unwrap_or_default()) } else { n.text.clone() };
        let mut face = row().gap(4.0).items_center().justify_center().h(20.0).min_w(20.0).px(if only_icon { 0.0 } else { 6.0 }).radius(theme::corner::CHIP).fill(c("elevated"));
        if n.busy && !n.disabled {
            face = face.child(busy_spinner(12.0, hex(fg)));
        } else if let Some(i) = n.icon.as_deref().and_then(crate::icons::get) {
            face = face.child(rune::icon(i, 12.0).color(hex(fg)));
        }
        if !only_icon {
            face = face.child(text(n.text.clone()).font(body(crate::theme::font_size::CAPTION, 500.0)).color(hex(fg)));
        }
        let mut b = row().items_center().justify_center().h(theme::layout::DENSE_H).min_w(theme::layout::DENSE_H).radius(theme::corner::CHIP).role("button").label(name).child(face);
        if let Some(k) = key {
            b = b.key(k);
        }
        if let Some(h) = &n.help {
            b = b.help(h.clone()).help_keys(n.keys.clone());
        }
        if n.disabled {
            return b.opacity(theme::DISABLED_OPACITY).disabled(true);
        }
        if n.busy {
            return b.busy(true);
        }
        if n.skip_tab {
            b = b.tab_index(-1);
        }
        let (name, on, arg) = (self.name.clone(), n.on.clone().unwrap_or_default(), n.arg.clone());
        b.hover(hex(tint)).pressable().cursor(Cursor::Pointer).on_press(move |s: &mut S| fire(s, &name, &on, &arg, &J::Null))
    }

    fn menu<S: Host>(&mut self, n: &Node, key: Option<String>) -> El {
        let id = n.id.clone().unwrap_or_default();
        let key = key.unwrap_or_else(|| id.clone());
        let open = self.ui.open.as_deref() == Some(id.as_str());
        let label = match n.kind {
            Kind::Select => n.items.iter().find(|i| Some(i.id.as_str()) == n.value.as_str()).map(|i| i.label.clone()).or_else(|| n.placeholder.clone()).unwrap_or_default(),
            _ => n.text.clone(),
        };
        let (h, size) = if n.dense {
            (theme::layout::DENSE_H, theme::font_size::CAPTION)
        } else if n.large {
            (theme::layout::LARGE_H, theme::font_size::BODY)
        } else {
            (theme::layout::CONTROL_H, theme::font_size::BODY)
        };
        let name = if label.is_empty() { n.help.clone().unwrap_or_else(|| id.clone()) } else { label.clone() };
        let radius = if n.dense { theme::corner::CHIP } else { theme::corner::CONTROL };
        let mut t = row().key(key.clone()).gap(theme::spacing::INLINE).items_center().justify_center().px(if n.large { theme::spacing::MD } else { theme::spacing::SM }).h(h).min_w(h).radius(radius).role(if n.kind == Kind::Select { "combobox" } else { "button" }).label(name).expanded(open);
        // A select is a field (its edge, 3:1); a menu is a button that
        // drops a list (a neutral face, no edge); open, either shows it.
        t = match (n.kind, n.variant.as_deref()) {
            (Kind::Menu, Some("ghost")) if open => t.fill(c("elevated")).hover(c("elevated")),
            (Kind::Menu, Some("ghost")) => t.hover(c("elevated")),
            (Kind::Menu, _) => t.fill(c(if open { "active-bg" } else { "elevated" })).hover(c("active-bg")),
            _ => t.fill(c("bg")).border(theme::stroke::HAIRLINE, c(if open { "focus" } else { "control-border" })).hover(c("hover-subtle")),
        };
        if let Some(h) = &n.help {
            t = t.help(h.clone()).help_keys(n.keys.clone());
        }
        if let Some(i) = n.icon.as_deref().and_then(crate::icons::get) {
            t = t.child(rune::icon(i, theme::icon::MEDIUM).color(c("text")));
        }
        if !label.is_empty() {
            t = t.child(text(label.clone()).font(body(size, 400.0)).color(c("text-bright")).truncate().min_w(0.0));
        }
        // A ghost menu that shows only its icon (an "actions" menu) needs no chevron.
        if !(n.variant.as_deref() == Some("ghost") && n.kind == Kind::Menu && label.is_empty()) {
            t = t.child(rune::icon(crate::icons::get("chevron-down").unwrap(), 12.0).color(c("text-muted")));
        }
        if n.disabled {
            return t.opacity(theme::DISABLED_OPACITY).disabled(true);
        }
        if n.skip_tab {
            t = t.tab_index(-1);
        }
        let (name, id2) = (self.name.clone(), id.clone());
        t = t.pressable().cursor(Cursor::Pointer).on_press(move |s: &mut S| {
            let ui = &mut s.screen(&name).ui;
            ui.open = if ui.open.as_deref() == Some(id2.as_str()) { None } else { Some(id2.clone()) };
        });
        if open {
            let rows: Vec<MenuRow> = n.items.iter().filter(|i| !i.divider).map(|it| self.menu_row_of(n, &id, it)).collect();
            // Bounded by the window (`anchored_fit`, MENU_MAX_H): a long list
            // scrolls inside, the chosen row in view on open.
            // At least as wide as its field when the screen gave the field a width.
            let field_w = match n.style.w {
                Some(crate::luau::Size::Pt(w)) if n.kind == Kind::Select => w,
                _ => 0.0,
            };
            let list = menu_surface(format!("{id}-list"), key.clone(), rune::Align::Start, menu_width(&rows).max(field_w))
                .anchored_fit(key.clone(), Side::Bottom, rune::Align::Start, 4.0)
                .max_h(MENU_MAX_H)
                .focus_return(key.clone());
            let mut items = col().key(format!("{id}-items")).w_full().shrink().min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).scroll_edge_fade(12.0).scroll_margin(12.0);
            if let Some(v) = n.value.as_str().filter(|v| n.kind == Kind::Select && n.items.iter().any(|i| i.id == *v)) {
                let k = format!("{id}-{v}");
                items = items.on_layout_tx(move |_s: &mut S, _r: [f32; 4], tx: &mut rune::Tx| tx.scroll_into_view(k.clone()));
            }
            // A select's keyboard starts on its chosen row, else its first.
            let start = n.value.as_str().and_then(|v| n.items.iter().find(|i| i.id == v && !i.divider && !i.disabled)).or_else(|| n.items.iter().find(|i| !i.divider && !i.disabled)).map(|i| i.id.clone());
            for it in &n.items {
                items = items.child(if it.divider {
                    menu_divider()
                } else {
                    let row = self.item::<S>(n, &id, it);
                    if n.kind == Kind::Select && start.as_deref() == Some(it.id.as_str()) { row.autofocus() } else { row }
                });
            }
            let mut list = list.child(items);
            // A select's list is modal like the sandbox picker's: the keyboard
            // goes into it when it opens, Escape or a press outside closes it
            // and only it, and focus returns to the field.
            if n.kind == Kind::Select {
                let (name, id4) = (self.name.clone(), id.clone());
                list = list.modal(true, move |s: &mut S| {
                    let ui = &mut s.screen(&name).ui;
                    if ui.open.as_deref() == Some(id4.as_str()) {
                        ui.open = None;
                    }
                });
            }
            // A press outside closes the menu, and only that (light dismiss).
            let (name, id3) = (self.name.clone(), id.clone());
            self.overlays.push(menu_scrim(format!("{id}-scrim"), move |s: &mut S| {
                let ui = &mut s.screen(&name).ui;
                if ui.open.as_deref() == Some(id3.as_str()) {
                    ui.open = None;
                }
            }));
            self.overlays.push(list);
        }
        t
    }

    /// A `select` with a `scope` the core knows: the scope picker (scope.rs),
    /// drawn from the core's sandbox data; its list is the select's (`ui.open`).
    fn scope<S: Host>(&mut self, n: &Node, key: Option<String>) -> El {
        use crate::scope;
        let sp = scope::spec(&n.scope).expect("checked");
        let id = n.id.clone().unwrap_or_default();
        let key = key.unwrap_or_else(|| id.clone());
        let open = self.ui.open.as_deref() == Some(id.as_str());
        let value = n.value.as_str().unwrap_or("").to_string();
        let choices = scope::offered(self.data, &n.items, &sp, &value);
        // Open, the list keeps the order it opened with (rows never move
        // under the pointer); closed, the next open orders afresh.
        let held = format!("{}/{id}", self.name);
        let choices = if open { scope::hold(&held, choices) } else { scope::release(&held); choices };
        let has_all = scope::offers_all(&sp, &n.items);
        let all_label = n.items.iter().find(|i| i.id.is_empty()).map(|i| i.label.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| "All sandboxes".into());
        let empty_label = if has_all { all_label.clone() } else { n.placeholder.clone().unwrap_or_else(|| "Pick a sandbox".into()) };
        let current = choices.iter().find(|c| c.id == value);
        let (name, id2) = (self.name.clone(), id.clone());
        let fid = format!("{id}-filter");
        let held2 = held.clone();
        let cap = scope::capsule::<S>(&key, &value, current, (&empty_label, has_all), open, n.disabled, move |s: &mut S| {
            let ui = &mut s.screen(&name).ui;
            ui.open = if ui.open.as_deref() == Some(id2.as_str()) { None } else { Some(id2.clone()) };
            scope::release(&held2);
            // A list opens with an empty filter.
            ui.edits.remove(&format!("{id2}-filter"));
        });
        let cap = if n.skip_tab { cap.tab_index(-1) } else { cap };
        if open {
            let (n1, n2, n3, id3) = (self.name.clone(), self.name.clone(), self.name.clone(), id.clone());
            let (on, arg) = (n.on.clone().unwrap_or_default(), n.arg.clone());
            let filter = (choices.iter().filter(|c| !c.all()).count() > scope::FILTER_FROM).then(|| self.ui.edits.get(&fid).map(|e| e.0.clone()).unwrap_or_else(|| TextEdit::new("")));
            let fid2 = fid.clone();
            let cx = scope::ListCtx::<S> {
                key: key.clone(),
                value: value.clone(),
                all_label: all_label.clone(),
                window_w: self.data["app"]["window"]["w"].as_f64().filter(|w| *w > 0.0).unwrap_or(1284.0) as f32,
                filter,
                spec: sp.clone(),
                edit: Rc::new(move |s: &mut S| &mut s.screen(&n1).ui.edits.entry(fid2.clone()).or_insert_with(|| (TextEdit::new(""), None)).0),
                pick: Rc::new(move |s: &mut S, v: &str| {
                    s.screen(&n2).ui.open = None;
                    fire(s, &n2, &on, &arg, &J::String(v.to_string()));
                }),
                close: Rc::new(move |s: &mut S| {
                    let ui = &mut s.screen(&n3).ui;
                    if ui.open.as_deref() == Some(id3.as_str()) {
                        ui.open = None;
                    }
                }),
            };
            // Modal (scope.rs): a press outside closes it and reaches nothing else.
            self.overlays.push(scope::list::<S>(cx, &choices));
        }
        let clear = sp.clear.clone().map(|a| {
            let (name, arg) = (self.name.clone(), n.arg.clone());
            Box::new(move |s: &mut S| fire(s, &name, &a, &arg, &J::Null)) as Box<dyn Fn(&mut S)>
        });
        match scope::narrow_chip::<S>(&key, &sp, clear) {
            Some(chip) => row().gap(8.0).items_center().shrink().child(cap).child(chip),
            None => cap,
        }
    }

    fn menu_row_of<'a>(&self, n: &Node, id: &str, it: &'a Item) -> MenuRow<'a> {
        MenuRow {
            key: format!("{id}-{}", it.id),
            label: &it.label,
            icon: it.icon.as_deref(),
            tone: it.tone.as_deref(),
            help: it.help.as_deref(),
            keys: &it.keys,
            count: None,
            chosen: n.kind == Kind::Select && n.value.as_str() == Some(it.id.as_str()),
            disabled: it.disabled,
        }
    }

    fn item<S: Host>(&self, n: &Node, id: &str, it: &Item) -> El {
        let r = menu_row(&self.menu_row_of(n, id, it));
        if it.disabled {
            return r;
        }
        let (name, on, arg, value) = (self.name.clone(), n.on.clone().unwrap_or_default(), n.arg.clone(), J::String(it.id.clone()));
        r.on_press(move |s: &mut S| {
            s.screen(&name).ui.open = None;
            fire(s, &name, &on, &arg, &value);
        })
    }

    fn split<S: Host>(&mut self, n: &Node) -> El {
        let id = n.id.clone().unwrap_or_default();
        let (ratio, len) = self.ui.splits.get(&id).copied().unwrap_or((0.5, 0.0));
        let (lo, hi) = split_range(len, n.split_min);
        // A ratio stored before the least sizes (or in a larger window) shows inside the range.
        let ratio = ratio.clamp(lo, hi);
        let a = self.node::<S>(&n.children[0]);
        let b = self.node::<S>(&n.children[1]);
        let screen = self.name.clone();
        split_view::<S, _>(n.vertical, ratio, n.split_min, a, b, &id, move |s: &mut S, id: &str| s.screen(&screen).ui.splits.entry(id.to_string()).or_insert((0.5, 0.0)))
    }
}

/// The range a split's ratio may take for a container `len` points long
/// (0 while unknown): 0.1 to 0.9, narrowed so side A keeps `min[0]` points
/// and side B `min[1]` (the handle's gutter left out). When both cannot be
/// kept, A keeps its minimum and B takes what is left.
pub fn split_range(len: f32, min: [f32; 2]) -> (f32, f32) {
    let (mut lo, mut hi) = (0.1f32, 0.9f32);
    let room = len - theme::layout::GUTTER;
    if room > 0.0 {
        lo = lo.max(min[0] / room).min(1.0);
        hi = hi.min(1.0 - min[1] / room).max(lo);
    }
    (lo, hi)
}

/// Two children side by side (`vertical`) or stacked, the first taking
/// `ratio` of the length, with a 6 pt handle between them that drags the ratio
/// (never past `min`, the least length each side keeps: see [`split_range`]).
/// `get` finds the `(ratio, length)` pair in the app's state. Used by the
/// `split` element and by the core's pane area.
pub fn split_view<S: 'static, F>(vertical: bool, ratio: f32, min: [f32; 2], a: El, b: El, id: &str, get: F) -> El
where
    F: for<'a> Fn(&'a mut S, &str) -> &'a mut (f32, f32) + 'static,
{
    let get = Rc::new(get);
    let (g1, g2) = (get.clone(), get);
    let (id1, id2): (Rc<str>, Rc<str>) = (id.into(), id.into());
    let handle_key = format!("{id}-handle");
    let handle = if vertical { el().w(theme::layout::GUTTER).h_full().cursor(Cursor::ResizeColumn) } else { el().h(theme::layout::GUTTER).w_full().cursor(Cursor::ResizeRow) };
    let handle = handle.key(handle_key).hover(c("border")).on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| {
        let r = g1(s, &id1);
        let (lo, hi) = split_range(r.1, min);
        if matches!(d.phase, rune::Phase::Down) {
            d.data = r.0.clamp(lo, hi);
        }
        let len = r.1.max(1.0);
        let moved = if vertical { d.dx } else { d.dy };
        r.0 = (d.data + moved / len).clamp(lo, hi);
    });
    // Flex basis 0, so the two take `ratio` and `1 - ratio` of what the handle leaves.
    let (first, second) = (a.grow(ratio).min_w(0.0).min_h(0.0), b.grow(1.0 - ratio).min_w(0.0).min_h(0.0));
    let (first, second) = if vertical { (first.min_w(min[0]), second.min_w(min[1])) } else { (first.min_h(min[0]), second.min_h(min[1])) };
    let base = if vertical { row() } else { col() };
    base.w_full().h_full().min_w(0.0).min_h(0.0).items_stretch().child(first).child(handle).child(second).on_layout(move |s: &mut S, r: [f32; 4]| {
        let e = g2(s, &id2);
        e.1 = if vertical { r[2] } else { r[3] };
    })
}

fn text_style(st: &Style, size: f32, weight: f32) -> TextStyle {
    // Nothing a person reads is under 12 pt, whatever a screen asks.
    let size = st.size.unwrap_or(size).max(theme::font_size::CAPTION);
    let t = body(size, st.weight.unwrap_or(weight));
    let t = if st.tabular { t.features(theme::TABULAR) } else { t };
    if st.mono {
        t.mono()
    } else if st.wrap {
        // A text that wraps is a sentence or more: the prose face, with
        // the reading line height.
        theme::as_prose(t).lh((size * theme::LINE_HEIGHT_READ).round())
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_split_keeps_the_least_sizes_and_the_old_range_without_them() {
        // Without them: 0.1 to 0.9, as before, at any length (and unknown).
        for len in [0.0, 300.0, 720.0, 860.0, 1284.0] {
            assert_eq!(split_range(len, [0.0, 0.0]), (0.1, 0.9), "{len}");
        }
        // With them: each side keeps its minimum (the 8 pt handle is not shared out).
        for len in [1284.0f32, 860.0, 720.0] {
            let (lo, hi) = split_range(len, [220.0, 340.0]);
            let room = len - theme::layout::GUTTER;
            assert!(lo * room >= 220.0 - 0.01 && (1.0 - hi) * room >= 340.0 - 0.01, "{len}: {lo} {hi}");
            assert!(lo <= hi);
        }
        // Too short for both: the first keeps its minimum, the second takes the rest.
        let (lo, hi) = split_range(500.0, [220.0, 340.0]);
        assert_eq!(lo, hi);
        assert!((lo * (500.0 - theme::layout::GUTTER) - 220.0).abs() < 0.01);
        // A minimum wider than the whole: all to the first, never above 1.
        assert_eq!(split_range(300.0, [900.0, 0.0]), (1.0, 1.0));
    }

    const SCREEN: &str = r#"
return {
  init = function() return { n = 0 } end,
  render = function(state, data) return text{ "TITLE " .. (state.n or 0) } end,
  actions = { bump = function(state) state.n = (state.n or 0) + 1 end,
              go = function(state, arg) return intent("stop_sandbox", { sandbox = arg }) end,
              bad = function() return intent("rm_everything", {}) end },
}"#;

    fn title(s: &ScreenState) -> String {
        s.last_good.as_ref().map(|n| n.text.clone()).unwrap_or_default()
    }

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sbxw-screen-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait_wake(wakes: &AtomicUsize, n: usize) {
        for _ in 0..100 {
            if wakes.load(Ordering::SeqCst) >= n {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no wake");
    }

    /// The watcher sees a real override file appear, change, break and go
    /// away: it wins over the built-in, state is kept, a broken edit keeps
    /// the last good view, and deleting it restores the built-in.
    #[test]
    fn override_file_wins_reloads_and_deleting_it_restores_the_builtin() {
        let dir = tmp("ovr");
        let path = dir.join("sandboxes.luau");
        let mut s = ScreenState::new("sandboxes", &dir, crate::fixture::screen_data(&J::Null, &crate::fixture::AppView::default()));
        assert_eq!(s.source, Source::Builtin);
        assert!(s.error.is_none(), "{:?}", s.error);
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        s.watch(Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        }));

        std::fs::write(&path, SCREEN).unwrap();
        wait_wake(&wakes, 1);
        assert!(s.poll());
        assert_eq!(s.source, Source::File(path.clone()));
        s.act("bump", &J::Null, &J::Null);
        assert_eq!(title(&s), "TITLE 1");

        // Some file systems keep whole-second mtimes: wait past the second.
        // Each edit gets a time of its own (no sleep to cross a whole
        // second of the file's modification time).
        let stamp = |k: u64| std::fs::File::options().write(true).open(&path).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(2_000_000 + k)).unwrap();
        std::fs::write(&path, SCREEN.replace("TITLE", "EDITED")).unwrap();
        stamp(2);
        wait_wake(&wakes, 2);
        assert!(s.poll());
        assert_eq!(title(&s), "EDITED 1", "state kept across the reload");

        std::fs::write(&path, "return {{{").unwrap();
        stamp(3);
        wait_wake(&wakes, 3);
        assert!(s.poll());
        assert_eq!(title(&s), "EDITED 1", "last good view kept");
        assert!(s.error.as_deref().unwrap_or("").contains("sandboxes.luau"), "error shown: {:?}", s.error);

        std::fs::remove_file(&path).unwrap();
        wait_wake(&wakes, 4);
        assert!(s.poll());
        assert_eq!(s.source, Source::Builtin);
        assert!(s.error.is_none(), "{:?}", s.error);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unknown_intents_are_shown_and_not_returned() {
        let dir = tmp("int");
        std::fs::write(dir.join("x.luau"), SCREEN).unwrap();
        let mut s = ScreenState::new("x", &dir, J::Null);
        assert_eq!(s.act("go", &J::from("web"), &J::Null), Some(vec![Intent::StopSandbox { sandbox: "web".into() }]));
        assert_eq!(s.act("bad", &J::Null, &J::Null), None);
        assert!(s.error.as_deref().unwrap().contains("unknown intent 'rm_everything'"), "{:?}", s.error);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `textarea` holds its text like `input`; `image` names a picture the core holds.
    #[test]
    fn textarea_and_image_elements() {
        let dir = std::env::temp_dir().join(format!("sbxw-ta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.luau"), r#"return { render = function(state, data)
  return column{ textarea{ id = "answer", value = "a\nb", rows = 3, on_submit = "send", placeholder = "Your answer" },
                 image{ key = "shot-1", max_w = 100, max_h = 100 } }
end, actions = { send = function(_, _, v) end } }"#).unwrap();
        let mut s = ScreenState::new("x", &dir, J::Null);
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.ui.edits["answer"].0.text, "a\nb");
        // An image needs its key; an unknown fit is refused.
        std::fs::write(dir.join("x.luau"), r#"return { render = function() return image{ max_w = 10 } end }"#).unwrap();
        s.load_file(dir.join("x.luau"));
        assert!(s.error.as_deref().unwrap_or("").contains("needs a 'key'"), "{:?}", s.error);
        let mut png = vec![];
        image::DynamicImage::new_rgba8(40, 20).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let p = crate::picture::prepare(&png, crate::picture::Limits::default(), None, crate::picture::Encode::Pixels).unwrap();
        crate::picture::show("shot-1", &p);
        assert_eq!(crate::picture::shown("shot-1").map(|x| x.1), Some((40, 20)));
        crate::picture::forget("shot-1");
        assert!(crate::picture::shown("shot-1").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// One line, one baseline: a monospace text on a line that holds UI
    /// text draws on the UI face's baseline ([`theme::on_ui_baseline`]).
    /// At every size of the type scale and weight, its "H" ends where
    /// Inter's does, within 1/4 pt as the renderer draws it; its box keeps
    /// its height and its width; its descenders stay inside the box; at the
    /// device's own rounding (1 and 2 pixels a point, as Parley lays lines
    /// out), within a pixel. Which texts take it ([`line_in`]): those
    /// beside a text, a badge or a label on their line, through the rows
    /// and one-child columns inside it; not those beside icons and dots
    /// alone, in a block of lines, or under a pinned text.
    #[test]
    fn monospace_on_a_line_with_ui_text_takes_its_baseline() {
        let families = theme::families();
        let _scope = rune::text::with_families(families.0, families.1);
        let end = |text: &str, s: TextStyle| {
            let i = rune::text::ink(text, s).unwrap_or_else(|| panic!("no ink for {text}"));
            i.bounds[1] + i.bounds[3]
        };
        let mut systems: Vec<(f32, rune::text::TextSystem)> = [1.0, 2.0].into_iter().map(|k| (k, rune::text::TextSystem::new(&[], families))).collect();
        let (mut bad, mut moved, mut report) = (vec![], 0, vec![]);
        for &size in theme::font_size::ALL {
            for weight in [400.0, 600.0] {
                let ui = body(size, weight);
                let mono = ui.mono();
                let lh = ui.line_px();
                let (on_ui, h) = theme::on_ui_baseline(mono).unwrap_or((mono, lh));
                if on_ui != mono {
                    moved += 1;
                }
                let (a, b) = (end("H", ui), end("H", on_ui));
                report.push(format!("{size} pt {weight}: {:.2} pt lower", (on_ui.line_px() - lh) / 2.0));
                if (a - b).abs() > 0.25 {
                    bad.push(format!("{size} pt {weight}: Inter's H ends at {a:.2} pt, the monospace one at {b:.2}"));
                }
                if h != lh {
                    bad.push(format!("{size} pt {weight}: the box is {h} pt tall, not {lh}"));
                }
                let w = |s| rune::text::measure("api-routes", &[], s, None).0;
                if w(on_ui) != w(mono) {
                    bad.push(format!("{size} pt {weight}: {} pt wide, not {}", w(on_ui), w(mono)));
                }
                let low = end("gjpqy_", on_ui);
                if low > h + 0.01 {
                    bad.push(format!("{size} pt {weight}: the descenders end at {low:.2} pt, under the {h} pt box"));
                }
                for (k, t) in systems.iter_mut() {
                    let base = |t: &mut rune::text::TextSystem, s| t.layout_rich("H", &[], s, *k, None).get(0).map(|l| l.metrics().baseline).unwrap_or(0.0);
                    let (bi, bm) = (base(t, ui), base(t, on_ui));
                    report.push(format!("  at {k}x: Inter's baseline at {bi} px, the monospace one at {bm}"));
                    if (bi - bm).abs() > 1.0 {
                        bad.push(format!("{size} pt {weight} at {k}x: Inter's baseline at {bi} px, the monospace one at {bm}"));
                    }
                }
            }
        }
        println!("{}", report.join("\n"));
        assert!(bad.is_empty(), "monospace text is off the UI baseline:\n{}", bad.join("\n"));
        // Where the monospace face sits otherwise than Inter (Liberation
        // Mono here), the shift is drawn at every size.
        let at_body = body(theme::font_size::BODY, 400.0);
        if (end("H", at_body) - end("H", at_body.mono())).abs() >= 0.25 {
            assert_eq!(moved, theme::font_size::ALL.len() * 2, "a size the shift left out");
        }

        let dir = tmp("lines");
        std::fs::write(dir.join("x.luau"), r#"return { render = function()
  return column{
    row{ icon{ "copy", size = 12 }, text{ "beside an icon", mono = true } },
    row{ dot{ tone = "green" }, text{ "a chip's name", mono = true }, column{ w = 60, text{ "done" } } },
    row{ text{ "an author", mono = true }, badge{ "lead" }, row{ column{ w = 8, h = 8 }, text{ "a team tag", mono = true } } },
    row{ dot{ tone = "blue" }, text{ "under a pinned text", mono = true }, row{ pin = { right = 0, top = 0 }, text{ "over" } } },
    row{ icon{ "folder" }, column{ text{ "Title" }, text{ "in a block", mono = true } } },
    row{ text{ "beside an icon button", mono = true }, button{ icon = "copy", on = "x" } },
    row{ text{ "beside a labelled button", mono = true }, button{ "Allow", on = "x" } },
    text{ "on no line", mono = true },
  }
end, actions = { x = function() end } }"#).unwrap();
        let s = ScreenState::new("x", &dir, J::Null);
        assert!(s.error.is_none(), "{:?}", s.error);
        fn walk(n: &Node, outer: Option<bool>, out: &mut Vec<(String, bool)>) {
            let line = line_in(n, outer);
            if n.kind == Kind::Text && n.style.mono {
                out.push((n.text.clone(), line == Some(true)));
            }
            for c in &n.children {
                walk(c, line, out);
            }
        }
        let mut got = vec![];
        walk(s.last_good.as_ref().expect("drawn"), None, &mut got);
        let want = [
            ("beside an icon", false),
            ("a chip's name", true),
            ("an author", true),
            ("a team tag", true),
            ("under a pinned text", false),
            ("in a block", false),
            ("beside an icon button", false),
            ("beside a labelled button", true),
            ("on no line", false),
        ];
        assert_eq!(got, want.map(|(t, b)| (t.to_string(), b)).to_vec());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Session sub-rows (`Place::SandboxRow`) are drawn under their sandbox.
    #[test]
    fn the_sandbox_list_draws_session_rows() {
        let dir = std::env::temp_dir().join("sbxw-no-overrides");
        let fx = crate::fixture::Fixture::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/sandboxes/basic.json")).unwrap();
        let mut data = fx.screen_data(&crate::fixture::AppView::default());
        let name = data["sandboxes"][0]["name"].as_str().unwrap().to_string();
        data["app"]["extras"] = serde_json::json!({ "rows": { name.clone(): [
            { "id": "main", "label": "main agent", "tone": "green", "help": "working", "count": null, "icon": null, "intent": { "name": "open_terminal", "args": { "sandbox": name } } },
            { "id": "t1", "label": "t1: fix the login", "tone": "amber", "help": "", "count": 2, "icon": null, "intent": null }
        ] } });
        let s = ScreenState::new("sandboxes", &dir, data);
        assert!(s.error.is_none(), "{:?}", s.error);
        let tree = format!("{:?}", s.last_good.unwrap());
        for k in [format!("extra-row-{name}-main"), format!("extra-row-{name}-t1"), "t1: fix the login".into()] {
            assert!(tree.contains(&k), "{k} not drawn");
        }
    }

    /// A live session no pane shows gets a green "+" where the P chip would
    /// be: the line's own `open_terminal`, in a new pane. An attached one
    /// keeps its chip; a done one gets neither (user, macOS: "when sessions
    /// are working and not attached, add a plus to attach the session").
    #[test]
    fn a_live_unattached_session_line_has_a_plus_that_opens_a_new_pane() {
        use crate::test_support::find_by_key as find;
        let dir = std::env::temp_dir().join("sbxw-no-overrides");
        let fx = crate::fixture::Fixture::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/sandboxes/basic.json")).unwrap();
        let mut data = fx.screen_data(&crate::fixture::AppView::default());
        let name = data["sandboxes"][0]["name"].as_str().unwrap().to_string();
        data["app"]["selected"] = name.clone().into();
        let line = |id: &str, label: &str, tone: &str, count: J, thread: Option<&str>| {
            let mut args = serde_json::json!({ "sandbox": name, "pane": "focused" });
            if let Some(t) = thread {
                args["thread"] = t.into();
            }
            serde_json::json!({ "id": id, "label": label, "tone": tone, "help": "", "count": count, "icon": null, "intent": { "name": "open_terminal", "args": args } })
        };
        data["app"]["extras"] = serde_json::json!({ "rows": { name.clone(): [
            line("main", "✦ main · working", "green", 2.into(), None),
            line("t1", "⑂ t1 · working", "green", J::Null, Some("t1")),
            line("t2", "⑂ t2 · wants you", "amber", J::Null, Some("t2")),
            line("t3", "⑂ t3 · done", "blue", J::Null, Some("t3")),
            line("t4", "⑂ t4 · stopped", "muted", J::Null, Some("t4")),
            line("t5", "✦ t5", "muted", J::Null, Some("t5")),
        ] } });
        let mut s = ScreenState::new("sandboxes", &dir, data);
        assert!(s.error.is_none(), "{:?}", s.error);
        let n = s.last_good.clone().unwrap();
        let plus = |id: &str| find(&n, &format!("session-add-{name}-{id}")).cloned();
        for id in ["t1", "t2", "t5"] {
            let p = plus(id).unwrap_or_else(|| panic!("{id}: no +"));
            assert_eq!(p.help.as_deref(), Some(format!("Open {id} in a new pane").as_str()));
        }
        for id in ["main", "t3", "t4"] {
            assert!(plus(id).is_none(), "{id}: attached, done or stopped: no +");
        }
        let p = plus("t1").unwrap();
        let asked = s.act(p.on.as_deref().unwrap(), &p.arg, &J::Null).unwrap();
        let [crate::intent::Intent::OpenTerminal { sandbox, thread, pane, .. }] = asked.as_slice() else { panic!("{asked:?}") };
        assert_eq!((sandbox.as_str(), thread.as_deref(), pane), (name.as_str(), Some("t1"), &crate::intent::PaneTarget::Spare));
        // The line's own press still opens it in the focused pane.
        let l = find(&n, &format!("extra-row-{name}-t1")).cloned().unwrap();
        let asked = s.act(l.on.as_deref().unwrap(), &l.arg, &J::Null).unwrap();
        assert!(matches!(asked.as_slice(), [crate::intent::Intent::OpenTerminal { pane: crate::intent::PaneTarget::Focused, .. }]), "{asked:?}");
    }

    /// GUI mode (Sessions the base view): the sidebar is the list of
    /// conversations. A row's and a line's press show a conversation
    /// (`monitor_select`), the one shown is marked, a line adds its status
    /// pill and its age, the ended ones fold into "Ended (n)", the others
    /// (a background session) get a line, "Needs you N" shows only with N >
    /// 0, Leads only keeps the leaders' lines; TUI with the same data: the
    /// presses open terminals as before.
    #[test]
    fn in_gui_mode_the_sidebar_is_the_list_of_conversations() {
        use crate::intent::Intent;
        use crate::test_support::find_by_key as find;
        let dir = std::env::temp_dir().join("sbxw-no-overrides");
        let fx = crate::fixture::Fixture::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/sandboxes/basic.json")).unwrap();
        let mut data = fx.screen_data(&crate::fixture::AppView::default());
        let name = data["sandboxes"][0]["name"].as_str().unwrap().to_string();
        let line = |id: &str, label: &str, tone: &str, thread: Option<&str>| {
            let mut args = serde_json::json!({ "sandbox": name, "pane": "focused" });
            if let Some(t) = thread {
                args["thread"] = t.into();
            }
            serde_json::json!({ "id": id, "label": label, "tone": tone, "help": "", "count": null, "icon": null, "intent": { "name": "open_terminal", "args": args } })
        };
        data["app"]["extras"] = serde_json::json!({ "rows": { name.clone(): [
            line("main", "✦ main", "muted", None),
            line("t1", "⑂ t1 · working", "green", Some("t1")),
            line("t2", "⑂ t2 · wants you", "amber", Some("t2")),
            line("t3", "⑂ t3 · done", "blue", Some("t3")),
            line("t4", "⑂ t4 · stopped", "muted", Some("t4")),
            line("t5", "✦ t5", "muted", Some("t5")),
        ] } });
        let card = |key: &str, group: &str, age: &str| serde_json::json!({ "key": key, "group": group, "tone": "neutral", "word": group, "age": age });
        let mut main = card("k-main", "idle", "3 min");
        main["chip"] = "[[Passed]]".into();
        data["monitor_side"] = serde_json::json!({
            "shown": { "key": "k-t1", "sandbox": name, "id": "t1" }, "you": 1,
            "lines": { name.clone(): { "main": main, "t1": card("k-t1", "working", "now"), "t2": card("k-t2", "you", "12 min"), "t4": card("k-t4", "ended", "2 d") } },
            "others": { name.clone(): [{ "key": "k-bg", "name": "background · 1a2b", "group": "idle", "tone": "neutral", "word": "idle", "age": "1 h" }] },
        });
        data["app"]["sidebar"] = serde_json::json!({ "w": 300, "shown": true });
        let press = |s: &mut ScreenState, k: &str| {
            let n = find(s.last_good.as_ref().unwrap(), k).cloned().unwrap_or_else(|| panic!("{k} drawn"));
            s.act(n.on.as_deref().unwrap_or_else(|| panic!("{k} pressable")), &n.arg, &J::Null).unwrap_or_default()
        };
        let asked = |i: &[Intent]| i.iter().map(|x| match x {
            Intent::Feature(a) => format!("{} {}", a.name, J::Object(a.args.clone())),
            Intent::Select { sandbox } => format!("select {}", sandbox.as_deref().unwrap_or("")),
            Intent::OpenTerminal { thread, .. } => format!("open_terminal {}", thread.as_deref().unwrap_or("main")),
            o => format!("{o:?}"),
        }).collect::<Vec<_>>();
        // TUI, the same data: the presses open terminals, nothing of Sessions is drawn.
        let mut s = ScreenState::new("sandboxes", &dir, data.clone());
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(asked(&press(&mut s, &format!("extra-row-{name}-t1"))), ["open_terminal t1"]);
        assert_eq!(asked(&press(&mut s, &format!("row-{name}"))), [format!("select {name}"), "open_terminal main".into()]);
        let n = s.last_good.clone().unwrap();
        for k in ["sidebar-next".to_string(), format!("line-pill-{name}-main"), format!("sessions-ended-{name}"), "side-line-k-bg".into()] {
            assert!(find(&n, &k).is_none(), "TUI: {k} drawn");
        }
        assert!(find(&n, &format!("row-{name}")).unwrap().shortcuts.iter().any(|(w, _)| w == "Open its terminal"));
        // GUI.
        data["app"]["base"] = "monitor".into();
        let mut s = ScreenState::new("sandboxes", &dir, data.clone());
        assert!(s.error.is_none(), "{:?}", s.error);
        let n = s.last_good.clone().unwrap();
        let t1 = find(&n, &format!("extra-row-{name}-t1")).unwrap();
        assert!(t1.selected && t1.help.as_deref().unwrap_or("").starts_with("Show its conversation"), "the line shown is marked: {:?}", t1.help);
        assert!(!find(&n, &format!("row-{name}")).unwrap().selected, "its row is not: the line stands for it");
        assert!(!find(&n, &format!("extra-row-{name}-t2")).unwrap().selected);
        assert!(find(&n, &format!("row-{name}")).unwrap().shortcuts.iter().any(|(w, _)| w == "Show its conversation"));
        assert_eq!(find(&n, &format!("line-pill-{name}-main")).map(|x| x.text.clone()).as_deref(), Some("[[Passed]]"), "the status pill");
        assert_eq!(find(&n, &format!("line-age-{name}-main")).map(|x| x.text.clone()).as_deref(), Some("3 min"), "the age");
        assert!(find(&n, &format!("line-pill-{name}-t2")).is_none(), "no pill without one");
        // The ended ones: folded, one line; a press opens them.
        assert!(find(&n, &format!("extra-row-{name}-t3")).is_none() && find(&n, &format!("extra-row-{name}-t4")).is_none(), "ended: folded");
        assert_eq!(find(&n, &format!("sessions-ended-{name}")).and_then(|x| x.children.iter().find(|c| c.text.starts_with("Ended"))).map(|x| x.text.clone()).as_deref(), Some("Ended (2)"));
        assert!(press(&mut s, &format!("sessions-ended-{name}")).is_empty());
        assert!(find(s.last_good.as_ref().unwrap(), &format!("extra-row-{name}-t3")).is_some(), "open on a press");
        // The presses.
        assert!(find(s.last_good.as_ref().unwrap(), &format!("extra-row-{name}-t1")).is_some_and(|l| l.selected && l.style.fill == theme::color_value("elevated")), "the line shown is selected, on its ground");
        assert_eq!(asked(&press(&mut s, &format!("extra-row-{name}-t2"))), [format!("select {name}"), r#"monitor_select {"key":"k-t2"}"#.into()]);
        // Sessions shows t2 then (the feature's next data): the ground moves with it.
        let mut d2 = data.clone();
        d2["monitor_side"]["shown"] = serde_json::json!({ "key": "k-t2", "sandbox": name, "id": "t2" });
        s.set_data(d2);
        let n2 = s.last_good.clone().unwrap();
        assert!(find(&n2, &format!("extra-row-{name}-t2")).unwrap().selected && !find(&n2, &format!("extra-row-{name}-t1")).unwrap().selected);
        let mut d3 = data.clone();
        d3["monitor_side"]["shown"] = serde_json::json!({ "key": "k-bg", "sandbox": name, "id": "k-bg" });
        s.set_data(d3);
        assert!(find(s.last_good.as_ref().unwrap(), "side-line-k-bg").is_some_and(|l| l.selected), "another line carries it too");
        s.set_data(data.clone());
        assert_eq!(asked(&press(&mut s, &format!("row-{name}"))), [format!("select {name}"), format!(r#"monitor_select {{"sandbox":"{name}"}}"#)]);
        assert_eq!(asked(&press(&mut s, "side-line-k-bg")), [format!("select {name}"), r#"monitor_select {"key":"k-bg"}"#.into()]);
        assert_eq!(asked(&press(&mut s, &format!("extra-row-{name}-t4"))), [format!("select {name}"), r#"monitor_select {"key":"k-t4"}"#.into()], "an ended card still shows");
        // No conversation in Sessions (t3, t5): its terminal, in TUI.
        assert_eq!(asked(&press(&mut s, &format!("extra-row-{name}-t5"))), ["monitor_toggle {}".to_string(), "open_terminal t5".into()]);
        // Needs you, only while one does.
        assert_eq!(find(s.last_good.as_ref().unwrap(), "sidebar-next").map(|x| x.text.clone()).as_deref(), Some("Needs you 1"));
        assert_eq!(asked(&press(&mut s, "sidebar-next")), ["monitor_next {}"]);
        let mut d0 = data.clone();
        d0["monitor_side"]["you"] = 0.into();
        s.set_data(d0);
        assert!(find(s.last_good.as_ref().unwrap(), "sidebar-next").is_none(), "none needs you: no control");
        // Leads only: a sandbox that leads no team lists no line; a leader keeps them.
        for (leaders, lines) in [(serde_json::json!(["someone-else"]), false), (serde_json::json!([name]), true)] {
            let mut dl = data.clone();
            dl["app"]["leads"] = serde_json::json!({ "on": true, "can": true, "leaders": leaders });
            s.set_data(dl);
            let n = s.last_good.clone().unwrap();
            assert_eq!(find(&n, &format!("extra-row-{name}-t1")).is_some(), lines, "Leads only, leaders {leaders}");
            assert_eq!(find(&n, "side-line-k-bg").is_some(), lines, "Leads only, leaders {leaders}: the others too");
            assert!(find(&n, &format!("sessions-{name}")).is_some(), "the disclosure accounts for its rows either way");
        }
        // One session shown with no line: its row is marked.
        let mut d1 = data.clone();
        d1["monitor_side"]["shown"] = serde_json::json!({ "key": "k-x", "sandbox": name, "id": "nothing-drawn" });
        s.set_data(d1);
        let n = s.last_good.clone().unwrap();
        assert!(find(&n, &format!("row-{name}")).unwrap().selected, "the row of the conversation shown");
        assert_eq!(find(&n, &format!("row-{name}")).unwrap().style.fill, theme::color_value("elevated"), "and its ground");
    }

    /// The model's words take their maker's colour (user, macOS: "opus 5.5
    /// orange, chatgpt models white, gemini blue"): by id or display name in
    /// any case, else the agent's name; unknown stays muted. The tooltip
    /// keeps the full id and names the maker. The row's agent mark comes
    /// from the agent's name, else, with none named, from the model's
    /// maker; an agent the list cannot place gets none, never a wrong one.
    /// It rests where the row's buttons are and gives way to them.
    #[test]
    fn model_words_take_their_vendors_colour() {
        use crate::test_support::find_by_key as find;
        let dir = std::env::temp_dir().join("sbxw-no-overrides");
        let fx = crate::fixture::Fixture::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/sandboxes/basic.json")).unwrap();
        let mut data = fx.screen_data(&crate::fixture::AppView::default());
        let rows = [
            ("a", "claude", Some("claude-opus-5-5"), None, "vendor-anthropic"),
            ("b", "claude", None, Some("Sonnet 5.5"), "vendor-anthropic"),
            ("c", "claude", Some("CLAUDE-HAIKU-5-5"), None, "vendor-anthropic"),
            ("d", "codex", Some("gpt-5-codex"), None, "vendor-openai"),
            ("e", "codex", Some("o4-mini"), None, "vendor-openai"),
            ("f", "codex", None, Some("ChatGPT 5"), "vendor-openai"),
            ("g", "gemini", Some("gemini-3-pro"), None, "vendor-google"),
            ("h", "claude", None, None, "vendor-anthropic"),
            ("i", "codex", None, None, "vendor-openai"),
            ("j", "gemini", None, None, "vendor-google"),
            ("k", "kiro", Some("some-model-1"), None, "text-muted"),
            ("l", "", None, None, "text-muted"),
            ("m", "", Some("claude-opus-5-5"), None, "vendor-anthropic"),
            ("n", "kiro", Some("claude-sonnet-5-5"), None, "vendor-anthropic"),
        ];
        data["sandboxes"] = rows
            .iter()
            .map(|(n, agent, id, name, _)| serde_json::json!({ "name": n, "agent": agent, "status": "running", "model": id, "model_name": name }))
            .collect::<Vec<_>>()
            .into();
        data["sessions"] = serde_json::json!([]);
        let s = ScreenState::new("sandboxes", &dir, data);
        assert!(s.error.is_none(), "{:?}", s.error);
        let n = s.last_good.clone().unwrap();
        for (name, _, id, _, token) in rows {
            let m = find(&n, &format!("model-{name}")).unwrap_or_else(|| panic!("model-{name}"));
            assert_eq!(m.style.color, crate::theme::color_value(token), "{name}: {} wants {token}", m.text);
            assert_ne!(m.style.weight, Some(600.0), "{name}: never bold");
            let help = m.help.clone().unwrap_or_default();
            if let Some(id) = id {
                assert!(help.contains(id), "{name}: the full id in {help:?}");
            }
            let by = match token {
                "vendor-anthropic" => Some("by Anthropic"),
                "vendor-openai" => Some("by OpenAI"),
                "vendor-google" => Some("by Google"),
                _ => None,
            };
            assert_eq!(by.is_some_and(|b| help.contains(b)), by.is_some(), "{name}: {help:?}");
        }
        let marks = [
            ("a", Some("mark-claude")), ("b", Some("mark-claude")), ("c", Some("mark-claude")), ("h", Some("mark-claude")), ("m", Some("mark-claude")),
            ("d", Some("mark-openai")), ("e", Some("mark-openai")), ("f", Some("mark-openai")), ("i", Some("mark-openai")),
            ("g", Some("mark-google-gemini")), ("j", Some("mark-google-gemini")),
            ("k", None), ("l", None), ("n", None),
        ];
        for (name, want) in marks {
            let m = find(&n, &format!("agent-mark-{name}"));
            assert_eq!(m.and_then(|m| m.children.first()).map(|i| i.text.as_str()), want, "{name}'s mark");
            if let Some(m) = m {
                assert!(m.conceal && !m.reveal && m.help.is_none(), "{name}: at rest only, its words in the row's help");
                let row = find(&n, &format!("row-{name}")).unwrap();
                assert!(row.help.as_deref().is_some_and(|h| h.contains(", by ")), "{name}: the row's help names the agent's maker: {:?}", row.help);
            }
        }
        // With no model reported the word is the agent's: the row's
        // `agent_label` when it has one ("Codex" rather than "codex"), as
        // text; sbx's word for a row with none (an older daemon).
        let mut data = fx.screen_data(&crate::fixture::AppView::default());
        data["sandboxes"] = serde_json::json!([
            { "name": "p", "agent": "codex", "status": "running", "agent_label": "Codex" },
            { "name": "q", "agent": "codex", "status": "running" },
            { "name": "r", "agent": "claude", "status": "running", "agent_label": "Claude Code" },
            { "name": "s", "agent": "codex", "status": "running", "agent_label": "" },
            { "name": "t", "agent": "kiro", "status": "running", "agent_label": "<b>kiro</b>" },
            { "name": "u", "agent": "codex", "status": "running", "agent_label": "Codex", "model": "gpt-5-codex" },
        ]);
        data["sessions"] = serde_json::json!([]);
        let s = ScreenState::new("sandboxes", &dir, data);
        assert!(s.error.is_none(), "{:?}", s.error);
        let n = s.last_good.clone().unwrap();
        for (name, word, help) in [("p", "Codex", "Codex (model not reported)"), ("q", "codex", "codex (model not reported)"), ("r", "Claude Code", "Claude Code (model not reported)"), ("s", "codex", "codex (model not reported)"), ("t", "<b>kiro</b>", "<b>kiro</b> (model not reported)"), ("u", "", "Codex: gpt-5-codex")] {
            let m = find(&n, &format!("model-{name}")).unwrap_or_else(|| panic!("model-{name}"));
            if !word.is_empty() {
                assert_eq!(m.text, word, "{name}: the agent's word");
            }
            assert!(m.help.as_deref().is_some_and(|h| h.starts_with(help)), "{name}: {:?}", m.help);
        }
    }

    /// The vendor colours read as text where the list draws them: the
    /// sidebar, the selected and hovered row, every group tint the
    /// distinct-colour rule can give; and the terracotta is told from the
    /// `amber` of "wants you" and the `red-text` of "unreachable", Gemini's
    /// blue from the `blue` "working" beside it.
    #[test]
    fn vendor_colours_read_on_every_ground_and_differ_from_the_states() {
        use crate::theme::{color_value as cv, contrast, hsl, over, GROUP_LIGHTNESS, GROUP_TINT};
        let surface = cv("surface").unwrap();
        let mut grounds: Vec<(String, u32)> = ["surface", "elevated", "hover-subtle", "active-bg"].iter().map(|g| (g.to_string(), cv(g).unwrap())).collect();
        for &l in GROUP_LIGHTNESS {
            for h in 0..360 {
                grounds.push((format!("tint {h}/{l}"), over(hsl(h as f32, 0.55, l), GROUP_TINT, surface)));
            }
        }
        grounds.push(("chats' tint".into(), over(hsl(265.0, 0.60, 0.68), GROUP_TINT, surface)));
        for v in ["vendor-anthropic", "vendor-openai", "vendor-google"] {
            let c = cv(v).unwrap();
            let (worst, on) = grounds.iter().map(|(n, g)| (contrast(c, *g), n.as_str())).fold((99.0, ""), |a, b| if b.0 < a.0 { b } else { a });
            assert!(worst >= 4.5, "{v} on {on}: {worst:.2}");
        }
        // Hue in degrees, lightness 0..1.
        let hl = |c: u32| {
            let (r, g, b) = ((c >> 16 & 255) as f32 / 255.0, (c >> 8 & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
            let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
            let d = mx - mn;
            let h = if d == 0.0 { 0.0 } else if mx == r { 60.0 * (((g - b) / d) % 6.0) } else if mx == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
            ((h + 360.0) % 360.0, (mx + mn) / 2.0)
        };
        let (ta, _) = hl(cv("vendor-anthropic").unwrap());
        let (am, _) = hl(cv("amber").unwrap());
        let (rd, _) = hl(cv("red-text").unwrap());
        assert!(ta - rd >= 12.0 && am - ta >= 12.0, "terracotta {ta:.0} between red-text {rd:.0} and amber {am:.0}");
        let (hg, lg) = hl(cv("vendor-google").unwrap());
        let (hb, lb) = hl(cv("blue").unwrap());
        assert!(hg - hb >= 15.0, "Gemini's periwinkle told from the working blue by hue: {hg:.0} vs {hb:.0}");
        assert!(lg - lb >= 0.08, "and lighter: {lg:.2} vs {lb:.2}");
    }

    /// The status rail: each row says its state in a word and a rail shape;
    /// the name has its own line; start or stop is always there; every
    /// other action is in the row's menu, keyed as the inline extras were.
    #[test]
    fn sandbox_rows_carry_their_state_and_keep_every_action_in_their_menu() {
        let dir = std::env::temp_dir().join("sbxw-no-overrides");
        let fx = crate::fixture::Fixture::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/shell/design-1.json")).unwrap();
        let mut data = fx.screen_data(&crate::fixture::AppView::default());
        let more = |sb: &str| serde_json::json!({ "id": "more", "label": "", "icon": "more", "tone": "muted", "help": "Remove, duplicate, recreate…", "count": null, "intent": { "name": "open_modal", "args": { "screen": "sandbox-actions", "arg": sb } } });
        let net = |sb: &str| serde_json::json!({ "id": "network", "label": "", "icon": "ports", "tone": "muted", "help": "Network: policy, blocked hosts, ports", "count": null, "intent": { "name": "network_show", "args": { "sandbox": sb } } });
        let folders = |sb: &str| serde_json::json!({ "id": "folders", "label": "Folders", "icon": "folder", "tone": "muted", "help": "The host folders it mounts", "count": null, "intent": { "name": "folders_show", "args": { "sandbox": sb } } });
        let asks = serde_json::json!({ "id": "relay", "label": "?", "icon": null, "tone": "amber", "help": "waits for your answer", "count": 1, "intent": { "name": "relay_open", "args": {} } });
        data["app"]["extras"] = serde_json::json!({ "sandboxes": {
            "test-sbx": [net("test-sbx"), folders("test-sbx"), more("test-sbx")],
            "sbxw-desktop-design": [asks, more("sbxw-desktop-design")],
            "chat-release-notes": [more("chat-release-notes")],
        } });
        let s = ScreenState::new("sandboxes", &dir, data);
        assert!(s.error.is_none(), "{:?}", s.error);
        let n = s.last_good.clone().unwrap();
        let tree = format!("{n:?}");
        // State words: running, working, wants you, stopped, starting…, unreachable.
        for w in ["\"running\"", "\"working\"", "\"wants you\"", "\"stopped\"", "\"starting…\"", "\"unreachable\""] {
            assert!(tree.contains(w), "no row says {w}");
        }
        // The amber request says itself in the state word's place, pressable.
        assert!(tree.contains("asks you 1") && node_has(&n, "extra-sandbox-sbxw-desktop-design-relay"), "the amber count shows as a text badge");
        // The model in place of the agent's name, short and lower case.
        assert!(tree.contains("\"opus 5.5\"") && tree.contains("\"sonnet 5.5\"") && tree.contains("\"haiku 5.5\""), "models shown");
        for k in ["add-test-sbx", "add-chat-release-notes"] {
            assert!(node_has(&n, k), "{k} not drawn");
        }
        for k in ["row-test-sbx", "stop-test-sbx", "start-chat-release-notes", "extra-sandbox-test-sbx"] {
            assert!(node_has(&n, k), "{k} not drawn");
        }
        // The menu holds the extras under their old keys (extra-sandbox-<name>-<id>).
        let menu = find(&n, "extra-sandbox-test-sbx").unwrap();
        let ids: Vec<&str> = menu.items.iter().filter(|i| !i.divider).map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["bash", "spare", "network", "folders", "more", "stop"]);
        // Folders goes to a view, as Network does: blue, the folder icon, its label.
        assert!(menu.items.iter().any(|i| i.id == "folders" && i.label == "Folders" && i.icon.as_deref() == Some("folder") && i.tone.as_deref() == Some("blue")), "the Folders entry");
        // In groups, a line between: open, go to, manage, then stop (red).
        assert_eq!(menu.items.iter().filter(|i| i.divider).count(), 3);
        assert!(menu.items.iter().any(|i| i.id == "stop" && i.tone.as_deref() == Some("red")));
        // Every row is one item of the list: Up and Down move between them.
        let list = find_where(&n, &|x| x.group.is_some()).expect("the list group");
        // Rows sit in their group's block; every one is an item of the list.
        let mut items = vec![];
        list_items(list, &mut items);
        assert!(items.iter().filter(|k| k.starts_with("row-")).count() >= 10, "{items:?}");
        // Each group is its own block; it and the ungrouped rows on the sidebar's ground.
        // (The tint needs data.app.groups, which the shell fills: see the shots.)
        assert!(find(&n, "block-Chats").is_some(), "the Chats block");
        assert!(find(&n, "block-ungrouped").is_some_and(|b| b.style.fill.is_none()), "ungrouped rows are not");
    }

    fn node_has(n: &Node, key: &str) -> bool {
        find(n, key).is_some()
    }

    fn find<'a>(n: &'a Node, key: &str) -> Option<&'a Node> {
        find_where(n, &|x| key_of(x).as_deref() == Some(key))
    }

    fn find_where<'a>(n: &'a Node, f: &dyn Fn(&Node) -> bool) -> Option<&'a Node> {
        if f(n) {
            return Some(n);
        }
        n.children.iter().find_map(|c| find_where(c, f))
    }

    #[test]
    fn builtins_load_against_their_fixtures() {
        for (name, _) in BUILTIN {
            let dir = std::env::temp_dir().join("sbxw-no-overrides");
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(name);
            let mut n = 0;
            for f in std::fs::read_dir(&fixtures).unwrap_or_else(|_| panic!("no fixtures/{name}/")) {
                let f = f.unwrap().path();
                let fx = crate::fixture::Fixture::load(&f).unwrap();
                let s = ScreenState::new(name, &dir, fx.screen_data(&crate::fixture::AppView::default()));
                assert!(s.error.is_none(), "{name} with {}: {:?}", f.display(), s.error);
                assert!(s.last_good.is_some());
                n += 1;
            }
            assert!(n > 0, "fixtures/{name}/ is empty");
        }
    }
}

#[cfg(test)]
mod zone_tests {
    use super::*;

    /// On a virtual clock: a zone opens 180 ms after the pointer moved in
    /// it, not before; moving from one of its elements to another is no
    /// leave; leaving all of them shuts it 280 ms later.
    #[test]
    fn a_zone_opens_after_a_rest_and_shuts_after_leaving() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut z = Zones::default();
        z.hover("sb:a", "row-a", true, ms(0));
        z.moved("sb:a", ms(0));
        assert!(!z.tick(ms(170)) && z.active.is_none(), "not yet");
        assert!(z.tick(ms(180)) && z.active.as_deref() == Some("sb:a"));
        // Down from the row into its block: one zone, no leave.
        z.hover("sb:a", "row-a", false, ms(300));
        z.hover("sb:a", "sessions-block-a", true, ms(301));
        z.moved("sb:a", ms(305));
        assert!(!z.tick(ms(900)) && z.active.as_deref() == Some("sb:a"), "still open");
        // Out of the zone: shut 280 ms later.
        z.hover("sb:a", "sessions-block-a", false, ms(1000));
        assert!(!z.tick(ms(1270)));
        assert_eq!(z.due(), Some(ms(1280)));
        assert!(z.tick(ms(1280)) && z.active.is_none());
    }

    /// Sweeping the pointer down a list opens nothing; resting on one row
    /// opens that one only, and the one open before shuts.
    #[test]
    fn a_sweep_opens_nothing_and_one_zone_is_open_at_a_time() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut z = Zones::default();
        for (i, row) in ["a", "b", "c", "d"].iter().enumerate() {
            let at = i as u64 * 60;
            z.hover(&format!("sb:{row}"), "row", true, ms(at));
            z.moved(&format!("sb:{row}"), ms(at));
            assert!(!z.tick(ms(at + 50)));
            z.hover(&format!("sb:{row}"), "row", false, ms(at + 59));
        }
        assert!(!z.tick(ms(2000)) && z.active.is_none(), "a sweep opened {:?}", z.active);
        // Rest on b: b opens. Then rest on c: c opens and b is no longer open.
        z.hover("sb:b", "row", true, ms(3000));
        z.moved("sb:b", ms(3000));
        assert!(z.tick(ms(3200)) && z.active.as_deref() == Some("sb:b"));
        z.hover("sb:b", "row", false, ms(3300));
        z.hover("sb:c", "row", true, ms(3300));
        z.moved("sb:c", ms(3301));
        assert!(z.tick(ms(3500)) && z.active.as_deref() == Some("sb:c"));
    }

    /// A row that slides under a still pointer (a block above it opened)
    /// gets an enter but no move: it does not open, so blocks never open
    /// each other in a chain.
    #[test]
    fn a_layout_shift_alone_does_not_open_a_zone() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut z = Zones::default();
        z.hover("sb:a", "row", true, ms(0));
        z.moved("sb:a", ms(0));
        assert!(z.tick(ms(200)));
        // a's block opened: b's row moved down... and c's row slid under the pointer.
        z.hover("sb:a", "row", false, ms(250));
        z.hover("sb:c", "row", true, ms(250));
        assert!(z.tick(ms(600)) && z.active.is_none(), "a shut (the pointer is not over it)");
        assert!(!z.tick(ms(2000)) && z.active.is_none(), "c did not open without a move");
        z.moved("sb:c", ms(2100));
        assert!(z.tick(ms(2300)) && z.active.as_deref() == Some("sb:c"), "the next move opens it");
    }

    /// A screen with a `selection_menu` box, drawn by a host whose view reads
    /// the selection as the app's does (`read_selection`).
    mod selection {
        use super::*;
        use crate::screen::{Host, ScreenState};

        pub const SRC: &str = include_str!("../fixtures/selection/menu.luau");

        pub struct W {
            pub sc: ScreenState,
        }
        impl Host for W {
            fn screen(&mut self, _: &str) -> &mut ScreenState {
                &mut self.sc
            }
            fn intents(&mut self, _: &str, _: Vec<crate::intent::Intent>) {}
        }
        fn view(w: &W, cx: &mut rune::Cx<W>) -> rune::El {
            read_selection(&w.sc, cx);
            crate::screen::view::<W>(&w.sc)
        }

        pub fn window(tag: &str) -> (rune::Runtime<W>, crate::test_support::TempPath) {
            let dir = crate::test_support::TempPath::named(&format!("sbxw-selmenu-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("selmenu.luau"), SRC).unwrap();
            let sc = ScreenState::new("selmenu", &dir, serde_json::json!({}));
            assert!(sc.error.is_none(), "{:?}", sc.error);
            let mut rt = rune::Runtime::new(W { sc }, view, (600.0, 500.0), rune::Env::new(true, 1.0));
            rt.set_system_reduced_motion(true);
            rt.frame(0.0);
            (rt, dir)
        }

        pub fn tick(rt: &mut rune::Runtime<W>) {
            rt.frame(1.0 / 60.0);
        }

        pub fn rect(rt: &rune::Runtime<W>, k: &str) -> Option<[f32; 4]> {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k) && !e.exiting).map(|e| e.rect)
        }

        pub fn text_of(rt: &rune::Runtime<W>, k: &str) -> String {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k)).and_then(|e| e.text).unwrap_or_default()
        }

        /// Code selects bytes `r` of text `key`, as a drag would have.
        pub fn select(rt: &mut rune::Runtime<W>, key: &'static str, r: std::ops::Range<usize>) {
            rt.update(move |_, tx| tx.select_text(key, r));
            tick(rt);
            tick(rt);
        }

        pub fn press(rt: &mut rune::Runtime<W>, k: &str) {
            let (x, y) = rt.find(k).unwrap_or_else(|| panic!("{k} drawn"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            tick(rt);
            rt.pointer_up(x, y);
            tick(rt);
            tick(rt);
        }

        pub fn menu_open(rt: &rune::Runtime<W>) -> bool {
            rect(rt, "doc-selmenu").is_some()
        }
    }

    /// The selection menu (`selection_menu`): nothing while a drag makes the
    /// selection, the menu under its last line once the press releases; an
    /// item's press hands the screen the item and, per text of the box the
    /// selection touches, its key, the bytes as drawn and their quote (one
    /// entry per text across two texts, a Markdown block keyed by block),
    /// never a text outside the box; the press leaves the selection alone,
    /// and a press elsewhere closes the menu. A box without one selects and
    /// copies as before (core_selects_text_but_never_a_press_or_a_secret).
    #[test]
    fn a_selection_menu_opens_on_release_and_hands_over_what_was_selected() {
        use selection::*;
        let (mut rt, _dir) = window("menu");
        assert!(!menu_open(&rt));
        // A drag across the first text: no menu while it is under way.
        let t1 = rect(&rt, "t1").unwrap();
        let y = t1[1] + t1[3] / 2.0;
        rt.pointer_move(t1[0] + 1.0, y);
        rt.pointer_down(t1[0] + 1.0, y);
        tick(&mut rt);
        for k in 1..=6 {
            rt.pointer_move(t1[0] + 1.0 + 12.0 * k as f32, y);
            tick(&mut rt);
            assert!(!menu_open(&rt), "no menu during the drag (step {k})");
        }
        assert!(rt.state.sc.ui.selection.as_ref().is_some_and(|s| s.dragging && !s.open));
        rt.pointer_up(t1[0] + 73.0, y);
        tick(&mut rt);
        tick(&mut rt);
        let m = rect(&rt, "doc-selmenu").expect("the menu opens on the release");
        assert!(m[1] >= t1[1] + t1[3] - 2.0 && m[1] <= t1[1] + t1[3] + 12.0, "under the selection's last line: {m:?}, text {t1:?}");
        let held = rt.selected_text().expect("a selection");
        assert!(!held.is_empty() && "alpha beta gamma".starts_with(&held), "{held:?}");
        // An item's press: the item and the text's key, range and quote.
        press(&mut rt, "doc-selmenu-comment");
        let got = text_of(&rt, "got");
        assert_eq!(got, format!("comment t1:0-{}={held}", held.len()));
        assert!(!menu_open(&rt), "the menu closes on a pick");
        assert_eq!(rt.selected_text().as_deref(), Some(held.as_str()), "the press left the selection alone");

        // Exact bytes, as code selects them (never dragging: the menu opens at once).
        select(&mut rt, "t1", 6..10);
        assert!(menu_open(&rt));
        press(&mut rt, "doc-selmenu-remove");
        assert_eq!(text_of(&rt, "got"), "remove t1:6-10=beta");

        // Across two texts: one entry each, every quote the bytes of its range.
        let (a, b) = (rect(&rt, "t1").unwrap(), rect(&rt, "t2").unwrap());
        rt.pointer_move(a[0] + 30.0, a[1] + a[3] / 2.0);
        rt.pointer_down(a[0] + 30.0, a[1] + a[3] / 2.0);
        tick(&mut rt);
        for k in 1..=6 {
            let f = k as f32 / 6.0;
            rt.pointer_move(a[0] + 30.0 + (b[0] + 40.0 - a[0] - 30.0) * f, a[1] + a[3] / 2.0 + (b[1] + b[3] / 2.0 - a[1] - a[3] / 2.0) * f);
            tick(&mut rt);
        }
        assert!(!menu_open(&rt));
        rt.pointer_up(b[0] + 40.0, b[1] + b[3] / 2.0);
        tick(&mut rt);
        tick(&mut rt);
        assert!(menu_open(&rt), "open on the release of a drag across two texts");
        let sel = rt.state.sc.ui.selection.clone().expect("held");
        let keys: Vec<Option<&str>> = sel.texts.iter().map(|t| t.key.as_deref()).collect();
        assert_eq!(keys, [Some("t1"), Some("t2")]);
        for (t, content) in sel.texts.iter().zip(["alpha beta gamma", "delta epsilon zeta"]) {
            assert_eq!(content.get(t.from..t.to), Some(t.quote.as_str()), "{t:?}");
        }
        assert_eq!(sel.texts[0].to, "alpha beta gamma".len(), "the first to its end");
        assert_eq!(sel.texts[1].from, 0, "the second from its start");
        press(&mut rt, "doc-selmenu-comment");
        let got = text_of(&rt, "got");
        assert!(got.starts_with("comment t1:") && got.contains("|t2:0-"), "{got}");

        // A Markdown block: its own key, the bytes as drawn (no `**`).
        select(&mut rt, "md-b0", 5..8);
        press(&mut rt, "doc-selmenu-comment");
        assert_eq!(text_of(&rt, "got"), "comment md-b0:5-8=one");

        // A press elsewhere closes the menu (and, as any press, clears the selection).
        select(&mut rt, "t2", 0..5);
        assert!(menu_open(&rt));
        let out = rect(&rt, "out").unwrap();
        rt.pointer_move(out[0] + 2.0, out[1] + 2.0);
        rt.pointer_down(out[0] + 2.0, out[1] + 2.0);
        rt.pointer_up(out[0] + 2.0, out[1] + 2.0);
        tick(&mut rt);
        tick(&mut rt);
        assert!(!menu_open(&rt), "closed by a press outside it");
        assert_eq!(text_of(&rt, "got"), "comment md-b0:5-8=one", "the press ran nothing");
        // A text outside the box is never handed over, nor heard.
        select(&mut rt, "out", 0..7);
        assert!(!menu_open(&rt) && rt.state.sc.ui.selection.is_none());
    }

    /// `marks`: each paints (a keyed highlight on its text) while the text
    /// holds its quote at its bytes, in a text and in a Markdown block; a
    /// text that changed under a mark lights up nothing, and lights it again
    /// once it holds the quote there again.
    #[test]
    fn marks_paint_only_while_their_text_holds_the_quote() {
        use selection::*;
        let (mut rt, _dir) = window("marks");
        select(&mut rt, "t1", 6..10);
        press(&mut rt, "doc-selmenu-comment");
        select(&mut rt, "md-b1", 5..8);
        press(&mut rt, "doc-selmenu-comment");
        assert_eq!(text_of(&rt, "got"), "comment md-b1:5-8=two");
        tick(&mut rt);
        assert!(rt.find("doc-mark-0").is_some(), "the mark on t1 paints");
        assert!(rt.find("doc-mark-1").is_some(), "the mark on the Markdown block paints");
        // The first text changes: its mark goes; the other stays.
        rt.update(|w, _| w.sc.set_data(serde_json::json!({ "first": "alpha BETA gamma" })));
        tick(&mut rt);
        tick(&mut rt);
        assert_eq!(text_of(&rt, "t1"), "alpha BETA gamma");
        assert!(rt.find("doc-mark-0").is_none(), "a changed text lights up nothing");
        assert!(rt.find("doc-mark-1").is_some());
        // The same bytes elsewhere do not count: only the quote at its range.
        rt.update(|w, _| w.sc.set_data(serde_json::json!({ "first": "beta alpha gamma" })));
        tick(&mut rt);
        tick(&mut rt);
        assert!(rt.find("doc-mark-0").is_none());
        rt.update(|w, _| w.sc.set_data(serde_json::json!({ "first": "alpha beta gamma" })));
        tick(&mut rt);
        tick(&mut rt);
        assert!(rt.find("doc-mark-0").is_some(), "the quote back at its bytes paints again");
    }

    /// The props are checked: on a selection group only, the menu with a
    /// key, 1 to 12 items and its action; a mark's range is its quote's
    /// length; a tone is a tone.
    #[test]
    fn selection_menu_and_marks_are_checked() {
        let render = |src: &str| -> Result<Node, String> {
            let mut h = LuauHost::new(Limits::default()).unwrap();
            h.load("s", &format!("return {{ render = function() return {src} end }}"))?;
            h.render(&J::Null)
        };
        let ok = render(r#"column{ key = "d", selection_group = true, selection_menu = { on = "r", items = { "a", { id = "b", label = "B" } } }, marks = { { key = "t", from = 0, to = 3, quote = "abc" } } }"#).unwrap();
        assert_eq!(ok.selection_menu.as_ref().map(|m| (m.on.as_str(), m.items.len())), Some(("r", 2)));
        assert_eq!(ok.marks[0].tone, "amber", "the default tone");
        let err = |src: &str| render(src).unwrap_err();
        assert!(err(r#"column{ key = "d", selection_menu = { on = "r", items = { "a" } } }"#).contains("selection_group"));
        assert!(err(r#"column{ selection_group = true, selection_menu = { on = "r", items = { "a" } } }"#).contains("needs a 'key'"));
        assert!(err(r#"column{ key = "a/b", selection_group = true, selection_menu = { on = "r", items = { "a" } } }"#).contains("needs a 'key'"));
        assert!(err(r#"column{ key = "d", selection_group = true, selection_menu = { items = { "a" } } }"#).contains("needs 'on'"));
        assert!(err(r#"column{ key = "d", selection_group = true, selection_menu = { on = "r", items = {} } }"#).contains("1 to 12"));
        assert!(err(r#"column{ key = "d", selection_group = true, selection_menu = { on = "r", items = { "a" }, x = 1 } }"#).contains("unknown key 'x'"));
        assert!(err(r#"column{ selection_group = true, marks = { { key = "t", from = 0, to = 2, quote = "abc" } } }"#).contains("quote's length"));
        assert!(err(r#"column{ selection_group = true, marks = { { key = "t", from = 0, to = 3, quote = "abc", tone = "pink" } } }"#).contains("tone"));
        assert!(err(r#"text{ "x", marks = {} }"#).contains("unknown prop 'marks'"));
    }
}

/// Long lists (docs/screens.md, "Long lists"): the first `pages` pages of
/// `page` rows, the filter having run over all of them before, and the count
/// a screen's `more_rows` draws its "Show N more" from: `{total, shown,
/// more, label}` (`what`: "commits", "files"...). A render is capped at 5000
/// elements: a list never builds more than its pages.
pub fn paged<T>(mut rows: Vec<T>, page: usize, pages: usize, what: &str) -> (Vec<T>, serde_json::Value) {
    let total = rows.len();
    let shown = total.min(page.saturating_mul(pages.max(1)));
    rows.truncate(shown);
    let label = if shown < total { format!("{total} {what}, showing {shown}") } else { String::new() };
    (rows, serde_json::json!({ "total": total, "shown": shown, "more": page.min(total - shown), "label": label }))
}
