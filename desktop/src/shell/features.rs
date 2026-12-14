//! The core side of features (`src/feat/`): reading their data, running
//! their intents and actions, the generic confirmation dialog, and the
//! slots their screens show in (a modal, docked panels, extras on others'
//! slots).

use super::App;
use crate::theme::{Appear, Lift, Press};
use crate::approval::{self, ConfirmAnswers};
use crate::client::LinkEvent;
use crate::feat::{self, Action, Asked, Call, Confirm, Ctx, Extra, Feature, Place, Slot};
use crate::intent::{Intent, Risk};
use crate::theme::{c, layout, radius};
use rune::{col, el, row, text, Cursor, El, TextEdit};
use serde_json::{json, Map, Value as J};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The confirmation showing.
pub struct Dialog {
    pub feature: &'static str,
    /// The screen (or `feature:<name>`) whose intent asked.
    pub from: String,
    pub title: String,
    pub confirm: Option<Confirm>,
    /// Waiting for the call a `Prepare` makes (its id).
    pub preparing: Option<u64>,
    pub prepare: Option<Box<feat::Prepare>>,
    /// The confirmed call is running (its id).
    pub running: Option<u64>,
    pub error: Option<String>,
    pub acked: bool,
    /// Its "do not ask again" box ticked ([`Confirm::dont_ask`]).
    pub dont_ask: bool,
    /// One secure edit per `confirm.secrets`.
    pub secrets: Vec<TextEdit>,
    /// The tag its feature hears if it closes unsent (`on_dismiss`).
    pub tag: String,
}

impl Dialog {
    /// What the confirmation draws, in a window `window` points wide and high
    /// with its top at `top` (the main window's, or the canvas window's:
    /// `crate::windows`). One description for every window that draws it.
    pub fn state(&self, window: (f32, f32), top: f32) -> approval::ConfirmState<'_> {
        let w = 520.0f32.min(window.0 - 32.0);
        let side = ((window.0 - w) / 2.0).max(16.0);
        approval::ConfirmState {
            confirm: self.confirm.as_ref(),
            title: &self.title,
            loading: self.preparing.is_some() && self.error.is_none(),
            error: self.error.as_deref(),
            busy: self.running.is_some(),
            acked: self.acked,
            dont_ask: self.dont_ask,
            secrets: &self.secrets,
            left: side,
            top,
            right: side,
            max_h: window.1 - top - 24.0,
        }
    }

    pub fn toggle_ack(&mut self) {
        self.acked = !self.acked;
    }

    pub fn toggle_dont_ask(&mut self) {
        self.dont_ask = !self.dont_ask;
    }

    /// Which confirmation this is, for an answer given in another window
    /// (`crate::windows`): it answers this one, never one that replaced it.
    pub fn identity(&self) -> String {
        format!("{}\u{1f}{}\u{1f}{}\u{1f}{}", self.feature, self.from, self.tag, self.title)
    }
}

/// Features' state in the app.
#[derive(Default)]
pub struct Feats {
    /// Data read for features, by key (over the fixture's keys).
    pub data: Map<String, J>,
    /// Why a key's last read failed (the daemon's words), until the next
    /// read works: `data.app.errors[key]`. The key keeps its last good value.
    pub errors: Map<String, J>,
    /// The modal screen showing and its argument.
    pub modal: Option<(String, J)>,
    /// Open panels, in the order opened; `panel` the one shown.
    pub panels: Vec<String>,
    pub panel: Option<String>,
    /// Open panels shown side by side, each in its own column, instead of as tabs.
    pub split: bool,
    /// The overlay view shown over the pane area, one at a time
    /// (`feat::Slot::Overlay`), and its argument.
    pub overlay: Option<(String, J)>,
    /// The base view of the pane area when it is not the terminals
    /// (`feat::Slot::Base`: the Monitor). Drawn through `overlay` when no
    /// overlay is over it; an overlay closed comes back to it.
    pub base: Option<String>,
    /// The base came back from the last run: its `open` intent runs once the
    /// first lists are in.
    pub base_restore: bool,
    pub dialog: Option<Dialog>,
    /// Data keys to read again at that time (bursts of events merged).
    due: HashMap<String, Instant>,
    /// Data keys read every N seconds: next time.
    every: HashMap<String, Instant>,
    /// An intent offered on the notice showing.
    pub notice_then: Option<(String, J)>,
    /// Extras on pane bars, from the last data.
    pub pane_extras: Vec<Extra>,
    next_id: u64,
    /// The running sandboxes per-sandbox data was last read for.
    running: Vec<String>,
    /// Answers of the core's own operations ([`feat::Method::Core`]), handed on after the dialog marks the call running.
    core_done: Vec<LinkEvent>,
    /// Native requests a feature made, run at the next poll (they need Rune's `Tx`).
    pub asks: Vec<(&'static str, Ask)>,
    /// The one drop allowed to upload without its dialog, while that drop's
    /// actions run ([`DropGrant`]).
    drop_grant: Option<DropGrant>,
}

/// A feature's request that needs the window: a file dialog, a clipboard read.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    PickFiles { title: String, extensions: Vec<String> },
    ReadClipboard,
    /// `copy_text`: onto the clipboard.
    Copy(String),
    /// Move Rune's keyboard focus to that element key.
    Focus(String),
    /// Scroll the nearest viewport so that element key shows.
    ScrollIntoView(String),
    /// A surface's paste chord off macOS: the clipboard's text to that surface.
    PasteText(String),
    /// A download to a place the person picks: the save dialog, then the
    /// download runs as call `id` (answered to the feature's `on_answer`).
    SaveAs { id: u64, call: Call },
}

/// The whole rule for an intent of risk Approval: its feature may answer only
/// ONE `Confirm` or ONE `Prepare` (the core draws that dialog and runs the
/// call on the person's click). Anything else is refused, nothing runs.
pub fn admit(risk: Risk, name: &str, actions: Vec<Action>) -> Result<Vec<Action>, String> {
    match risk {
        // Press: its origin was checked before the feature ran (`feature_intent`).
        Risk::Direct | Risk::Press => Ok(actions),
        Risk::Approval(_) => match actions.as_slice() {
            [Action::Confirm(_)] | [Action::Prepare(_)] => Ok(actions),
            _ => Err(format!("{name} needs the person's approval, but its feature answered without the core's dialog: refused")),
        },
    }
}

impl App {
    fn feat_ctx_data(&self) -> J {
        crate::perf::add(crate::perf::C::FeatCtx, 1);
        self.screen_data()
    }

    pub(super) fn feature_of(name: &str) -> Option<&'static Feature> {
        feat::FEATURES.iter().copied().find(|f| f.name == name)
    }

    /// Slots and features' intents.
    pub(super) fn run_feature_intent(&mut self, from: &str, intent: Intent) {
        match intent {
            Intent::OpenModal { screen, arg } => self.open_modal(&screen, arg.map(J::String).unwrap_or(J::Null)),
            Intent::CloseModal => self.feats.modal = None,
            Intent::OpenPanel { screen } => self.open_panel(&screen),
            Intent::ClosePanel { screen } => {
                let s = screen.or_else(|| self.feats.panel.clone());
                if let Some(s) = s {
                    self.close_panel(&s);
                }
            }
            Intent::Feature(a) => self.feature_intent(from, a),
            other => self.notify(format!("{from}: {} is not a feature intent", other.name()), true),
        }
    }

    fn feature_intent(&mut self, from: &str, a: Asked) {
        let Some((f, spec)) = feat::intent(a.name) else {
            return self.notify(format!("{from}: unknown intent {}", a.name), true);
        };
        // A press-only intent: from the person's own press on its feature's
        // own screen, else refused here, before any of the feature's code runs.
        if spec.risk == Risk::Press && !(self.pressed(from) && f.screens.iter().any(|s| s.name == from)) {
            return self.notify(format!("{}: {} runs only from your own press on its screen: refused", f.name, a.name), true);
        }
        let data = self.feat_ctx_data();
        let answer = (f.act)(&Ctx { data: &data }, &a).and_then(|acts| admit(spec.risk, a.name, acts));
        match answer {
            Ok(acts) => self.feature_actions(f, from, acts),
            Err(e) => self.notify(format!("{}: {e}", f.name), true),
        }
    }

    /// Runs what a feature asked.
    pub(super) fn feature_actions(&mut self, f: &'static Feature, from: &str, acts: Vec<Action>) {
        for a in acts {
            match a {
                Action::Call(call) => {
                    self.feature_call(f, call, false);
                }
                Action::Confirm(c) => self.open_dialog(f, from, Some(*c), None),
                Action::Prepare(p) => self.open_dialog(f, from, None, Some(p)),
                Action::Refresh(key) => self.refresh_key(key),
                Action::Fetch { key, path } => {
                    if let (Some(d), Some(l)) = (self.daemon.clone(), &self.link) {
                        l.fetch(d, key, vec![(None, path)]);
                    }
                }
                Action::Set { key, value } => {
                    self.feats.data.insert(key, value);
                }
                Action::OpenModal { screen, arg } => self.open_modal(&screen, arg),
                Action::CloseModal => self.feats.modal = None,
                Action::OpenPanel(s) => self.open_panel(&s),
                Action::ClosePanel(s) => self.close_panel(&s),
                Action::Notice { text, error, then } => {
                    self.notify(text, error);
                    self.feats.notice_then = then;
                }
                Action::OpenLink(url) => self.run_intent(from, Intent::OpenLink { url }),
                // Both only from the person's own press on one of the
                // feature's screens: never from its data, events or answers
                // (`feature:<name>`), nor while typing.
                Action::PickFiles { .. } | Action::ReadClipboard if !self.pressed(from) => {
                    self.notify(format!("{}: opening a file or reading the clipboard runs only from your own press: refused", f.name), true);
                }
                // A file written to the person's machine, a file manager opened: from a press too.
                Action::Download(_) | Action::Reveal(_) if !self.pressed(from) => {
                    self.notify(format!("{}: a download or showing a file runs only from your own press: refused", f.name), true);
                }
                Action::PickFiles { title, extensions, multiple } => {
                    if multiple {
                        self.notify(format!("{}: the file dialog picks one file at a time; drop several files on the panel to hand them in at once", f.name), false);
                    }
                    self.feats.asks.push((f.name, Ask::PickFiles { title, extensions }));
                }
                Action::ReadClipboard => self.feats.asks.push((f.name, Ask::ReadClipboard)),
                Action::Image { key, bytes } => {
                    if bytes.is_empty() {
                        crate::picture::forget(&key);
                    } else {
                        match crate::picture::prepare(&bytes, crate::picture::Limits::default(), Some(2048), crate::picture::Encode::Pixels) {
                            Ok(p) => crate::picture::show(&key, &p),
                            Err(e) => self.notify(format!("{}: {e}", f.name), true),
                        }
                    }
                }
                Action::Remember { key, value } => {
                    let mut mine = self.store.get("features")[f.name].as_object().cloned().unwrap_or_default();
                    if value.is_null() {
                        mine.remove(&key);
                    } else {
                        mine.insert(key, value);
                    }
                    self.store.set_in("features", f.name, if mine.is_empty() { J::Null } else { J::Object(mine) });
                }
                Action::OpenSocket { id, path, opts } => self.open_socket(f, id, path, opts),
                Action::CloseSocket(id) => crate::socket::close(&id),
                Action::Focus(key) => self.feats.asks.push((f.name, Ask::Focus(key))),
                Action::ScrollIntoView(key) => self.feats.asks.push((f.name, Ask::ScrollIntoView(key))),
                Action::Download(d) => {
                    if d.direct() {
                        let call = d.call(format!("download {}", crate::safe::file_name(&d.name)));
                        self.core_call(f, call, true);
                    } else {
                        self.notify(format!("{}: a download you choose the place of, or that opens, runs only from the app's own dialog: refused", f.name), true);
                    }
                }
                Action::ForgetFiles(p) => crate::files::forget(&p),
                Action::UploadsAskAgain => self.uploads_ask_again(),
                Action::Reveal(p) => {
                    if let Err(e) = crate::files::reveal(&p) {
                        self.notify(format!("{}: {e}", f.name), true);
                    }
                }
                Action::Intent { name, args } => match crate::intent::parse(&json!({ "kind": "intent", "name": name, "args": args })) {
                    Ok(list) => crate::screen::Host::intents(self, &format!("feature:{}", f.name), list),
                    Err(e) => self.notify(format!("{}: {e}", f.name), true),
                },
            }
        }
    }

    /// One of the core's own operations, behind its dialog: `(status, body)` as a daemon would answer.
    fn core_op(&mut self, path: &str) -> Result<(u16, J), String> {
        if let Some(name) = path.strip_prefix("core:screen-restore/") {
            let Some(sc) = self.screens.iter().find(|s| s.name == name) else { return Ok((404, json!({ "error": format!("no screen named {name}") }))) };
            let p = sc.override_file().to_path_buf();
            return match std::fs::remove_file(&p) {
                Ok(()) => {
                    log::info!("removed the override {}", p.display());
                    self.store.set_in("overrides", name, J::Null);
                    Ok((200, json!({ "ok": true, "removed": p })))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((200, json!({ "ok": true }))),
                Err(e) => Ok((500, json!({ "error": format!("could not remove {}: {e}", p.display()) }))),
            };
        }
        Err(format!("no core operation {path}"))
    }

    /// Whether an intent from `from` comes from the person's own press: a
    /// screen (not while an input's per-keystroke action runs), a pane bar,
    /// a notice or a shortcut; never a feature's own chain (`feature:<name>`).
    pub(super) fn pressed(&self, from: &str) -> bool {
        !from.starts_with("feature:") && !self.screens.iter().any(|s| s.name == from && s.ui.editing)
    }

    /// What the person handed a feature: its `on_files` runs (no `on_files`: said so).
    pub(super) fn feature_incoming(&mut self, name: &str, inc: feat::Incoming) {
        let Some(f) = Self::feature_of(name) else { return };
        let Some(on) = f.on_files else {
            return self.notify(format!("{name} takes no files"), true);
        };
        log::info!("{name}: {}", match &inc {
            feat::Incoming::Files(p) => format!("{} file(s) handed in", p.len()),
            feat::Incoming::Png(b) => format!("a picture of {} bytes handed in", b.len()),
        });
        if let feat::Incoming::Files(p) = &inc {
            crate::files::hand_in(p);
        }
        let data = self.feat_ctx_data();
        let acts = on(&Ctx { data: &data }, inc);
        self.feature_actions(f, &format!("feature:{name}"), acts);
        self.push_data();
    }

    /// A file path read from pane `i`'s terminal text and clicked with the
    /// modifier: asks the Files screen to open on it in that pane's sandbox
    /// and nothing else (terminal/filelink.rs holds the rule and its bounds).
    /// Never while something covers the panes; the path is a value, not logged.
    pub(super) fn pane_file_open(&mut self, i: usize, path: String) {
        if self.panes_covered() {
            return;
        }
        let Some(p) = self.panes.get(i) else { return };
        // Refused, but never in silence: the underline promised a click.
        let Some(sandbox) = p.sandbox.clone() else {
            return self.notify("Not opened in Files: this pane has no sandbox", true);
        };
        let mut args = Map::new();
        args.insert("sandbox".into(), J::String(sandbox));
        args.insert("path".into(), J::String(path));
        if let Some(t) = &p.thread {
            args.insert("thread".into(), J::String(t.clone()));
        }
        self.feature_intent("pane-link", Asked { name: "files_open_path", args });
    }

    /// Files dropped on pane `i`: handed in, to the first feature that takes pane drops.
    pub(super) fn pane_drop(&mut self, i: usize, paths: &[std::path::PathBuf]) {
        let Some(p) = self.panes.get(i) else { return };
        let Some(sandbox) = p.sandbox.clone() else { return };
        let thread = p.thread.clone();
        let Some((f, on)) = feat::FEATURES.iter().find_map(|f| f.on_pane_drop.map(|on| (*f, on))) else {
            return self.notify("Nothing here takes files dropped on a terminal", false);
        };
        crate::files::hand_in(paths);
        let data = self.feat_ctx_data();
        let skip_dialog = self.drops_skip_dialog();
        // Only for the actions of this very drop, and only these paths.
        self.feats.drop_grant = skip_dialog.then(|| DropGrant::of_drop(paths, &sandbox));
        let acts = on(&Ctx { data: &data }, &feat::PaneDrop { paths: paths.to_vec(), skip_dialog, sandbox, thread, picture: None });
        self.feature_actions(f, &format!("feature:{}", f.name), acts);
        self.feats.drop_grant = None;
        self.push_data();
    }

    /// Files dragged over pane `i` (`over`), or off it: the one pane marked.
    pub(super) fn pane_drop_hover(&mut self, i: usize, over: bool) {
        let now = if over { Some(i) } else if self.rects.pane_drop == Some(i) { None } else { self.rects.pane_drop };
        if self.rects.pane_drop != now {
            self.rects.pane_drop = now;
            self.push_data();
        }
    }

    /// Why files dropped on pane `i` would not be taken, said while they
    /// are dragged over it (the drop itself says the same): something over
    /// the panes, no sandbox, a sandbox not running.
    pub(crate) fn pane_drop_refusal(&self, i: usize) -> Option<String> {
        if self.panes_covered() {
            return Some("Close what is open first: nothing would be dropped".into());
        }
        let Some(sb) = self.panes.get(i).and_then(|p| p.sandbox.as_deref()) else {
            return Some("This pane shows no sandbox: nothing would be dropped".into());
        };
        let status = self.sandboxes.iter().find(|s| s.name == sb).map(|s| s.status.as_str());
        match status {
            Some("running") | None => None,
            Some(_) => Some(format!("{sb} is not running: start it first, then drop")),
        }
    }

    /// Files dragged over a docked panel or the modal (`name`), or off it.
    pub(super) fn panel_drop_hover(&mut self, name: &str, over: bool) {
        let now = if over { Some(name.to_string()) } else if self.rects.panel_drop.as_deref() == Some(name) { None } else { self.rects.panel_drop.clone() };
        if self.rects.panel_drop != now {
            self.rects.panel_drop = now;
            self.push_data();
        }
    }

    /// A picture pasted into pane `i` with no text beside it: checked with
    /// the core's picture limits ([`crate::picture::check`]: 32 MB, 16384 px
    /// a side, 40 megapixels, PNG, JPEG or WebP, not animated), then to the
    /// feature that takes pane drops, as a drop of that one picture, which
    /// uploads it at once with no dialog (the person asked for that: a paste
    /// is their own gesture) and types its path, never submitted. The paste
    /// reached here only through the keyboard's gate (the focused pane that
    /// may take keys); never while something covers the panes (a dialog, a
    /// modal, Jarvis's proposal). No `DropGrant`: the picture's bytes go in
    /// the call, no handed-in path is involved.
    pub(crate) fn pane_paste_image(&mut self, i: usize, png: &[u8]) {
        if self.panes_covered() {
            return self.notify("Close what is open first: nothing was pasted", false);
        }
        let Some(p) = self.panes.get(i) else { return };
        let Some(sandbox) = p.sandbox.clone() else {
            return self.notify("This pane shows no sandbox: the picture was not pasted", false);
        };
        let thread = p.thread.clone();
        let why = match crate::picture::check(png, crate::picture::Limits::default()) {
            Err(e) => Some(e),
            Ok(_) if crate::picture::sniff(png) != Some(image::ImageFormat::Png) => Some("not a PNG picture".into()),
            Ok(_) => None,
        };
        if let Some(e) = why {
            return self.notify(format!("The picture was not pasted: {e}"), true);
        }
        let Some((f, on)) = feat::FEATURES.iter().find_map(|f| f.on_pane_drop.map(|on| (*f, on))) else {
            return self.notify("Nothing here takes pictures pasted into a terminal", false);
        };
        log::info!("pane {}: a picture of {} bytes pasted", i + 1, png.len());
        let data = self.feat_ctx_data();
        let acts = on(&Ctx { data: &data }, &feat::PaneDrop { paths: vec![], skip_dialog: false, sandbox, thread, picture: Some(png.to_vec()) });
        self.feature_actions(f, &format!("feature:{}", f.name), acts);
        self.push_data();
    }

    /// A feature's global shortcut, if `ev` is one (see [`feat::Shortcut`]): runs its intent.
    pub(super) fn shortcut(&mut self, ev: &rune::KeyEvent, tx: &rune::Tx) -> bool {
        let m = ev.mods;
        let mac = cfg!(target_os = "macos");
        if !m.alt || m.shift || (mac && !m.ctrl) || (!mac && m.ctrl) || (mac && m.logo) {
            return false;
        }
        // The key's place first (Option changes what a key types on macOS), else what it typed.
        let typed = match (tx.physical_key(), &ev.key) {
            (Some(code), _) => format!("{code:?}").strip_prefix("Key").and_then(|k| k.chars().next()).map(|c| c.to_ascii_lowercase()),
            (None, rune::Key::Text(t)) => t.chars().next().map(|c| c.to_ascii_lowercase()),
            (None, rune::Key::Command(c)) => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        let Some(k) = typed else { return false };
        let Some(sc) = feat::FEATURES.iter().flat_map(|f| f.shortcuts.iter()).find(|s| s.key == k) else { return false };
        let args: J = serde_json::from_str(sc.args).unwrap_or(json!({}));
        self.press_extra("shortcut", sc.intent, &args);
        true
    }

    /// The feature whose panel is shown, if it takes files.
    /// The feature whose overlay (first) or panel is shown, if it takes files.
    /// Not a view shown in its own window (`crate::windows`): its window takes them.
    pub(super) fn files_target(&self) -> Option<&'static str> {
        let shown = self.feats.overlay.as_ref().map(|o| o.0.as_str()).or(self.feats.panel.as_deref()).filter(|n| !crate::windows::shows_screen(n))?;
        let (f, _) = feat::screen(shown)?;
        f.on_files.map(|_| f.name)
    }

    /// Files dropped on the overlay: to its feature when it takes files
    /// (never to a terminal under it).
    pub(super) fn overlay_drop(&mut self, files: &[std::path::PathBuf]) {
        if let Some(f) = self.feats.overlay.as_ref().filter(|(m, _)| !crate::windows::shows_screen(m)).and_then(|(m, _)| feat::screen(m)).filter(|(f, _)| f.on_files.is_some()).map(|(f, _)| f.name) {
            self.feature_incoming(f, feat::Incoming::Files(files.to_vec()));
            self.push_data();
        }
    }

    /// Runs the window requests features made (file dialog, clipboard read).
    pub(super) fn run_asks(&mut self, tx: &mut rune::Tx) {
        for (name, ask) in std::mem::take(&mut self.feats.asks) {
            match ask {
                Ask::PickFiles { title, extensions } => {
                    let mut o = rune::FileDialogOptions { title, ..Default::default() };
                    if !extensions.is_empty() {
                        let ex: Vec<&str> = extensions.iter().map(String::as_str).collect();
                        o = o.filter("Files", &ex);
                    }
                    tx.open_file(o, move |s: &mut App, r, _tx| match r {
                        Ok(Some(p)) => s.feature_incoming(name, feat::Incoming::Files(vec![p])),
                        Ok(None) => {}
                        Err(e) => {
                            log::info!("{name}: file dialog: {e}");
                            s.notify("Drop the file on this panel, or paste an image.", false);
                            s.push_data();
                        }
                    });
                }
                Ask::Copy(text) => {
                    // What was copied is what the notice shows: its size and
                    // its first characters, controls made visible (as OSC 52's).
                    let line = format!("Copied {} to the clipboard: {}", approval::size_label(text.len()), approval::osc_preview(&text));
                    tx.copy(text);
                    self.notify(line, false);
                }
                Ask::Focus(key) => tx.focus(key, true),
                Ask::ScrollIntoView(key) => tx.scroll_into_view(key),
                Ask::SaveAs { id, call } => {
                    let suggested = crate::safe::file_name(call.body["name"].as_str().unwrap_or(""));
                    let o = rune::FileDialogOptions { title: format!("Save {suggested}"), file_name: Some(suggested), directory: crate::files::downloads_dir().ok(), ..Default::default() };
                    tx.save_file(o, move |s: &mut App, r, _tx| match r {
                        Ok(Some(p)) => {
                            let dir = p.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
                            let n = p.file_name().and_then(|n| n.to_str()).map(str::to_string);
                            s.start_download(name, id, call, dir, n);
                        }
                        Ok(None) => s.feats_link(LinkEvent::Answer { id, feature: name, call, result: Ok((499, json!({ "cancelled": true, "error": "cancelled" }))) }).then_some(()).unwrap_or(()),
                        Err(e) => {
                            log::info!("{name}: save dialog: {e}");
                            s.notify("No save dialog here: the file goes to your Downloads folder instead.", false);
                            match crate::files::downloads_dir() {
                                Ok(d) => s.start_download(name, id, call, d, None),
                                Err(e) => s.notify(e, true),
                            }
                            s.push_data();
                        }
                    });
                }
                Ask::PasteText(id) => tx.read_clipboard(move |s: &mut App, c: &rune::ClipboardContent, _tx| {
                    s.surface_paste(&id, c.text());
                    s.push_data();
                }),
                Ask::ReadClipboard => tx.read_clipboard(move |s: &mut App, c: &rune::ClipboardContent, _tx| match c.image() {
                    Some(img) => s.feature_incoming(name, feat::Incoming::Png(img.png().to_vec())),
                    None => {
                        s.notify("The clipboard holds no picture", false);
                        s.push_data();
                    }
                }),
            }
        }
    }

    /// Opens a feature's socket ([`crate::socket`]): its events to its
    /// `on_socket` on the socket's thread, the actions back here.
    fn open_socket(&mut self, f: &'static Feature, id: String, path: String, opts: crate::socket::Opts) {
        let Some(on) = f.on_socket else {
            return self.notify(format!("{}: opens a socket but has no on_socket", f.name), true);
        };
        if !path.starts_with("/ws/") {
            return self.notify(format!("{}: {path} is not a /ws/ route", f.name), true);
        }
        let name = f.name;
        let sid = id.clone();
        crate::socket::open(self.current.clone(), &id, &path, opts, Box::new(move |ev| crate::socket::post(name, on(&sid, ev))));
    }

    /// Runs what features' socket threads asked, and surface focus and size changes.
    pub(super) fn surfaces_poll(&mut self, tx: &mut rune::Tx) -> bool {
        let mut changed = false;
        for (name, acts) in crate::socket::take_actions() {
            if let Some(f) = Self::feature_of(name) {
                self.feature_actions(f, &format!("feature:{name}"), acts);
                changed = true;
            }
        }
        let mut evs = crate::surface::focus_changed(tx.focused());
        let (sizes, next) = crate::surface::due_resizes(Instant::now());
        evs.extend(sizes);
        if let Some(n) = next {
            tx.wake_after(n.saturating_duration_since(Instant::now()));
        }
        for ev in evs {
            self.feats_surface(ev);
            changed = true;
        }
        changed
    }

    /// A surface event to the feature that owns the surface.
    pub(super) fn feats_surface(&mut self, ev: crate::surface::SurfaceEvent) {
        let Some(f) = feat::surface_owner(ev.surface()) else { return };
        let Some(on) = f.on_surface else { return };
        let acts = on(&ev);
        if !acts.is_empty() {
            self.feature_actions(f, &format!("feature:{}", f.name), acts);
            self.push_data();
        }
    }

    /// The person pasted on a surface: its text to the feature, and a
    /// notice saying how much left for it.
    pub(super) fn surface_paste(&mut self, id: &str, text: &str) {
        if text.is_empty() {
            return self.notify("The clipboard holds no text", false);
        }
        let owner = feat::surface_owner(id).map(|f| f.name).unwrap_or("the surface");
        self.notify(format!("Pasted {} into {owner}: {}", approval::size_label(text.len()), approval::osc_preview(text)), false);
        self.feats_surface(crate::surface::SurfaceEvent::Paste { surface: id.to_string(), text: text.to_string() });
    }

    /// The app's keys on a surface (down or up): true when the app takes it
    /// (it then never reaches the picture).
    pub(super) fn surface_key_app(&mut self, ev: &rune::KeyEvent, down: bool, tx: &mut rune::Tx) -> bool {
        let Some(id) = crate::surface::focused() else { return false };
        let ptt = self.wiring.reserved;
        if !down {
            return crate::surface::reserved(ev, ptt, false);
        }
        if crate::surface::is_release(ev) {
            tx.blur();
            return true;
        }
        if ev.key == rune::Key::Function(6) {
            self.feats_surface(crate::surface::SurfaceEvent::F6 { surface: id });
            return true;
        }
        if crate::surface::is_paste(ev) {
            self.feats.asks.push(("surface", Ask::PasteText(id)));
            return true;
        }
        if self.shortcut(ev, tx) {
            self.push_data();
            return true;
        }
        crate::surface::reserved(ev, ptt, false)
    }

    fn next_id(&mut self) -> u64 {
        self.feats.next_id += 1;
        self.feats.next_id
    }

    /// Sends a call; returns its id (0: not connected, said in a notice).
    /// `confirmed`: sent by the person's Confirm on the core's dialog; only
    /// then may the body carry the feature's `core_only` fields.
    fn feature_call(&mut self, f: &'static Feature, call: Call, confirmed: bool) -> u64 {
        if let Err(e) = core_only_check(f, &call, confirmed) {
            self.notify(format!("{}: {e}", f.name), true);
            return 0;
        }
        if call.method == feat::Method::Core && call.path.starts_with("core:") && !call.path.starts_with("core:screen-restore/") {
            return self.core_call(f, call, confirmed);
        }
        if call.method == feat::Method::Core {
            if !confirmed {
                self.notify(format!("{}: {} runs only from the app's own dialog: refused", f.name, call.what), true);
                return 0;
            }
            let id = self.next_id();
            let result = self.core_op(&call.path);
            // Answered once the dialog marks it running (`confirm_click`).
            self.feats.core_done.push(LinkEvent::Answer { id, feature: f.name, call, result });
            return id;
        }
        let (Some(d), Some(_)) = (self.daemon.clone(), &self.link) else {
            self.notify(format!("{}: not connected: {}", call.what, self.connection.text), true);
            return 0;
        };
        let id = self.next_id();
        log::info!("{}: {:?} {} ({})", f.name, call.method, call.path, call.what);
        self.link.as_ref().unwrap().call(d, id, f.name, call);
        id
    }

    /// The core's file operations (`src/files.rs`), off the UI thread; the
    /// rule of each (direct or only from the core's dialog) is checked here.
    fn core_call(&mut self, f: &'static Feature, call: Call, confirmed: bool) -> u64 {
        let op = call.path.strip_prefix("core:").unwrap_or("").to_string();
        let b = call.body.clone();
        let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
        let direct = match op.as_str() {
            "inspect" | "reveal" => true,
            "download" => s("to") == "downloads" && s("after") != "open",
            "open" | "upload" | "uploads" => false,
            _ => {
                self.notify(format!("{}: no core operation {}", f.name, call.path), true);
                return 0;
            }
        };
        if !direct && !confirmed && !(op == "uploads" && self.drop_without_dialog(f, &b)) {
            self.notify(format!("{}: {} runs only from the app's own dialog: refused", f.name, call.what), true);
            return 0;
        }
        // The box of the dialog that confirmed it, ticked (a `warn` file opens only then).
        let acked = confirmed && self.feats.dialog.as_ref().is_some_and(|d| d.acked && d.confirm.as_ref().is_some_and(|c| c.ack.is_some()));
        if self.link.is_none() {
            self.notify(format!("{}: not connected", call.what), true);
            return 0;
        }
        let id = self.next_id();
        let link = self.link.as_ref().unwrap();
        let daemon = self.daemon.clone();
        let need = |d: Option<std::sync::Arc<dyn crate::client::Daemon>>| d.ok_or_else(|| "not connected to the daemon".to_string());
        log::info!("{}: core {op} ({})", f.name, call.what);
        match op.as_str() {
            "inspect" => {
                let p = std::path::PathBuf::from(s("path"));
                link.core(id, f.name, call, move || crate::files::inspect(&p).map(|v| (200, v)));
            }
            "reveal" => {
                let p = std::path::PathBuf::from(s("path"));
                link.core(id, f.name, call, move || crate::files::reveal(&p));
            }
            "open" => {
                let p = std::path::PathBuf::from(s("path"));
                link.core(id, f.name, call, move || crate::files::open(&p, acked));
            }
            "upload" => {
                let (route, file, ct, tag) = (s("route"), std::path::PathBuf::from(s("file")), s("content_type"), s("tag"));
                let ct = if ct.is_empty() { "application/octet-stream".to_string() } else { ct };
                let w = self.wake_slot.lock().unwrap().clone();
                let wake: Option<crate::client::Wake> = w.map(|w| std::sync::Arc::new(move || w()) as crate::client::Wake);
                link.core(id, f.name, call, move || crate::files::upload(need(daemon)?.as_ref(), &route, &file, &ct, &tag, wake));
            }
            "uploads" => self.run_uploads(id, f, call),
            _ if s("to") == "ask" => self.feats.asks.push((f.name, Ask::SaveAs { id, call })),
            _ => {
                let dir = match crate::files::downloads_dir() {
                    Ok(d) => d,
                    Err(e) => {
                        self.notify(format!("{}: {e}", f.name), true);
                        return 0;
                    }
                };
                self.start_download(f.name, id, call, dir, None);
            }
        }
        id
    }

    /// Runs a download into `dir` (under `name`, else the call's), then what comes after.
    fn start_download(&mut self, feature: &'static str, id: u64, call: Call, dir: std::path::PathBuf, name: Option<String>) {
        let Some(link) = &self.link else { return };
        let daemon = self.daemon.clone();
        let b = call.body.clone();
        let (get, after) = (b["get"].as_str().unwrap_or("").to_string(), b["after"].as_str().unwrap_or("nothing").to_string());
        let name = name.unwrap_or_else(|| b["name"].as_str().unwrap_or("").to_string());
        link.core(id, feature, call, move || {
            let d = daemon.ok_or_else(|| "not connected to the daemon".to_string())?;
            let (code, v) = crate::files::download(d.as_ref(), &get, &dir, &name)?;
            if (200..300).contains(&code) {
                let p = std::path::PathBuf::from(v["saved"].as_str().unwrap_or(""));
                let then = match after.as_str() {
                    "reveal" => crate::files::reveal(&p).map(|_| ()),
                    // Behind the core's dialog (core_call's rule); a `warn` file needs its box, which a download dialog has.
                    "open" => crate::files::open(&p, true).map(|_| ()),
                    _ => Ok(()),
                };
                if let Err(e) = then {
                    let mut v = v.clone();
                    v["after_error"] = J::String(e);
                    return Ok((code, v));
                }
            }
            Ok((code, v))
        });
    }

    pub(super) fn open_modal(&mut self, screen: &str, arg: J) {
        match feat::screen(screen) {
            Some((_, s)) if matches!(s.slot, Slot::Modal { .. }) => {
                self.feats.modal = Some((screen.to_string(), arg));
                self.render_shown();
            }
            _ => self.notify(format!("open_modal: no dialog screen named {screen}"), true),
        }
    }

    fn open_panel(&mut self, screen: &str) {
        // The bring-ups' panel is gone: its name opens the status bar's popover.
        if screen == "create-jobs" {
            return self.statusbar_open_jobs();
        }
        match feat::screen(screen) {
            // An overlay over the pane area: one at a time.
            // A base view: it becomes the base, and whatever overlay was over the pane area closes.
            Some((_, s)) if matches!(s.slot, Slot::Base { .. }) => {
                if let Some((old, _)) = self.feats.overlay.take() {
                    if old != screen && self.feats.base.as_deref() != Some(old.as_str()) {
                        self.feats.data.remove(&format!("{old}_view"));
                    }
                }
                self.set_base(Some(screen));
                self.feats.overlay = Some((screen.to_string(), J::Null));
                self.bar_menu = None;
                self.pager_menu = None;
                self.rail_menu = false;
            }
            Some((_, s)) if matches!(s.slot, Slot::Overlay { .. }) => {
                if let Some((old, _)) = self.feats.overlay.take() {
                    // The base under it keeps its view state.
                    if old != screen && self.feats.base.as_deref() != Some(old.as_str()) {
                        self.feats.data.remove(&format!("{old}_view"));
                    }
                }
                self.feats.overlay = Some((screen.to_string(), J::Null));
                self.bar_menu = None;
                self.pager_menu = None;
                self.rail_menu = false;
            }
            Some((_, s)) if matches!(s.slot, Slot::Panel { .. }) => {
                if !self.feats.panels.iter().any(|p| p == screen) {
                    self.feats.panels.push(screen.to_string());
                }
                self.feats.panel = Some(screen.to_string());
            }
            _ => return self.notify(format!("open_panel: no panel screen named {screen}"), true),
        }
        // Shown now: drawn from data it may not have rendered yet.
        self.render_shown();
    }

    fn close_panel(&mut self, screen: &str) {
        // The base view: back to the terminals.
        if self.feats.base.as_deref() == Some(screen) {
            self.leave_base();
            return;
        }
        if self.feats.overlay.as_ref().is_some_and(|o| o.0 == screen) {
            self.close_overlay();
            return;
        }
        self.feats.data.remove(&format!("{screen}_view"));
        // What it held is freed: handed back to the system (off the UI thread).
        crate::mem::trim_soon();
        self.feats.panels.retain(|p| p != screen);
        if self.feats.panel.as_deref() == Some(screen) {
            self.feats.panel = self.feats.panels.last().cloned();
        }
    }

    /// Closes the overlay over the pane area, if one shows; the focused
    /// pane's terminal gets the keyboard back.
    /// The base view (`Slot::Base`) is never closed here: an overlay over it
    /// closes back to it, and false when the base itself is what shows.
    pub(super) fn close_overlay(&mut self) -> bool {
        let Some((name, _)) = self.feats.overlay.take() else { return false };
        if self.feats.base.as_deref() == Some(name.as_str()) {
            self.feats.overlay = Some((name, J::Null));
            return false;
        }
        // Its view state (`<screen>_view`: the sandbox it was opened for) goes with it, as a panel's.
        self.feats.data.remove(&format!("{name}_view"));
        crate::mem::trim_soon();
        if let Some(b) = self.feats.base.clone() {
            // Back to the base under it, drawn from its data as it is now.
            self.feats.overlay = Some((b, J::Null));
            self.render_shown();
            return true;
        }
        self.feats.asks.push(("core", Ask::Focus(format!("grid-{}", self.focused + 1))));
        true
    }

    /// The pane area's base view changes (`None`: the terminals), kept for the next run.
    fn set_base(&mut self, base: Option<&str>) {
        self.feats.base = base.map(str::to_string);
        self.feats.base_restore = false;
        self.store.set(BASE_KEY, base.map_or(J::Null, |b| J::String(b.into())));
    }

    /// Back to the terminals: the base view (and an overlay over it, if it
    /// is what shows) goes; the pages and their sizes are as they were; the
    /// pane that had the keyboard gets it back.
    pub(super) fn leave_base(&mut self) {
        let Some(b) = self.feats.base.clone() else { return };
        self.set_base(None);
        if self.feats.overlay.as_ref().is_some_and(|o| o.0 == b) {
            self.feats.overlay = None;
        }
        crate::mem::trim_soon();
        self.feats.asks.push(("core", Ask::Focus(format!("grid-{}", self.focused + 1))));
    }

    /// Switches the pane area to that base view by its `open` intent (the
    /// feature reads its data first), or back to the terminals (`None`).
    pub(super) fn switch_base(&mut self, from: &str, to: Option<&str>) {
        match to {
            None => {
                self.leave_base();
                self.render_shown();
            }
            Some(screen) => match feat::screen(screen).map(|(_, d)| d.slot) {
                Some(Slot::Base { open, .. }) => self.press_extra(from, open, &json!({})),
                _ => self.notify(format!("{screen} is not a base view"), true),
            },
        }
    }

    /// The base view of the last run (the Monitor), from the state file: the
    /// pane area shows it at once, its data read once the first lists are in.
    pub(crate) fn kept_base(&mut self) {
        let kept = self.store.get(BASE_KEY).as_str().map(str::to_string);
        if let Some(b) = kept.filter(|b| feat::screen(b).is_some_and(|(_, s)| matches!(s.slot, Slot::Base { .. }))) {
            self.feats.base = Some(b.clone());
            self.feats.overlay = Some((b, J::Null));
            self.feats.base_restore = true;
        }
    }

    /// The base view kept from the last run, once its data can be read:
    /// its `open` intent, as the switch would.
    pub(super) fn restore_base(&mut self) {
        if !self.feats.base_restore {
            return;
        }
        self.feats.base_restore = false;
        if let Some(b) = self.feats.base.clone() {
            self.switch_base("restore", Some(&b));
        }
    }

    /// The sandbox the overlay over the pane area is scoped to, as its
    /// screen last drew its scope picker (scope.rs), with the overlay's
    /// title: `{sandbox, title}`, or null (no overlay, not scoped, All).
    /// `data.app.overlay.scope`: the sidebar marks that sandbox's row.
    pub(super) fn overlay_scope(&self) -> J {
        let Some((name, _)) = self.feats.overlay.as_ref() else { return J::Null };
        let title = match feat::screen(name).map(|(_, d)| d.slot) {
            Some(Slot::Overlay { title, .. }) | Some(Slot::Base { title, .. }) => title,
            _ => return J::Null,
        };
        let scoped = self.screens.iter().find(|x| &x.name == name).and_then(|x| x.last_good.as_ref()).and_then(crate::scope::in_slot);
        match scoped {
            Some((_, v)) if !v.is_empty() => json!({ "sandbox": v, "title": title }),
            _ => J::Null,
        }
    }

    /// The overlay view over the pane area: the core's header (icon, title,
    /// ×) and the screen under it, on the app's floor, covering the pager
    /// and the panes (absolute: nothing under it moves or resizes). A press
    /// anywhere on it stays on it; files dropped on it go to its feature.
    pub(super) fn overlay_view(&self, screen: El, slot: Option<El>) -> Option<El> {
        let (name, _) = self.feats.overlay.as_ref()?;
        let (_, decl) = feat::screen(name)?;
        let (title, icon, base) = match decl.slot {
            Slot::Overlay { title, icon } => (title, icon, false),
            Slot::Base { title, icon, .. } => (title, icon, true),
            _ => return None,
        };
        let n1 = name.clone();
        // The title row sits in the middle of the title band: as much room
        // over it (under the strip, which is not the band's) as under it.
        let mut head = row().key(format!("overlay-head-{name}")).w_full().h(layout::CONTROL_H).mb(HEAD_AFTER).gap(crate::theme::spacing::SM).items_center();
        if let Some(i) = crate::icons::get(icon) {
            head = head.child(rune::icon(i, crate::theme::icon::MEDIUM).color(c("text-bright")));
        }
        // The title, then what the screen puts beside it (its sandbox picker:
        // `screen::TITLE_SLOT`), then the room, then the way out.
        // Whole when a slot follows it (the slot shrinks first); else it may truncate.
        let t = text(title).font(crate::screen::body(crate::theme::font_size::TITLE, 600.0)).color(c("text-bright"));
        head = head.child(if slot.is_some() { t } else { t.truncate().min_w(0.0) });
        // A scope picker in the slot (scope.rs): the title reads as a phrase,
        // "Files in [web-app]", and the overlay's frame takes its colour.
        let scope = self.screens.iter().find(|x| &x.name == name).and_then(|x| x.last_good.as_ref()).and_then(crate::scope::in_slot).filter(|_| slot.is_some());
        let frame = crate::scope::frame(scope.as_ref().and_then(|(_, v)| self.group_colors().get(v).copied()));
        if let Some(e) = slot {
            if scope.is_some() && self.rects.overlay.is_none_or(|r| r[2] >= crate::scope::PHRASE_MIN) {
                let muted = frame.wash.map_or(c("text-muted"), |w| crate::theme::hex(crate::theme::muted_on(w)));
                head = head.child(text("in").font(crate::screen::body(crate::theme::font_size::TITLE, 400.0)).color(muted));
            }
            // The slot gives way first when the row is short (its name clips).
            head = head.child(el().w(crate::theme::spacing::XS)).child(if scope.is_some() { e.shrink() } else { e });
        }
        head = head.child(el().grow(1.0).min_w(0.0));
        // A base view has no head row at all (below); it is not closed: the top bar's GUI | TUI leaves it.
        if !base {
            head = head
            // The hint only where there is room for it (the cross's tooltip says it too).
            .children(self.rects.overlay.is_none_or(|r| r[2] >= OVERLAY_HINT_MIN).then(|| text("Esc closes").font(crate::screen::body(crate::theme::font_size::CAPTION, 400.0)).color(c("text-muted"))))
            .child(
                el().key("overlay-close")
                    .role("button")
                    .label(format!("Close {title}"))
                    .help(format!("Close {title} (Esc); the terminals are still there"))
                    .w(layout::CONTROL_H)
                    .h(layout::CONTROL_H)
                    .items_center()
                    .justify_center()
                    .radius(radius("sm").unwrap())
                    .hover(c("elevated"))
                    .pressable()
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut App| {
                        s.close_panel(&n1);
                        s.push_data();
                    })
                    .child(rune::icon(crate::icons::get("close").unwrap(), crate::theme::icon::MEDIUM).color(c("text-muted"))),
            );
        }
        // The frame's wash under the title band, its strip along the top edge.
        let band = frame.wash.map(|w| el().key(format!("overlay-wash-{name}")).pin(Some(0.0), Some(0.0), Some(0.0), None).h(crate::scope::BAND_H).fill(crate::theme::hex(w)));
        let strip = frame.strip.map(|g| el().key(format!("overlay-strip-{name}")).pin(Some(0.0), Some(0.0), Some(0.0), None).h(crate::scope::STRIP_H).fill(crate::theme::hex(g)));
        // A tile over the pane area: no border, except the scope's colour as
        // a state edge when it is scoped to a sandbox of a group. It lands at
        // once inside its ground (below), which fades for it: the overlay
        // fades in and out once, as before the ground.
        let scoped = frame.strip.is_some();
        let tile = col()
            .transition(crate::theme::still())
            .children(band)
            .children(strip)
            .key(format!("overlay-{name}"))
            .role("dialog")
            .label(title)
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .padding(crate::theme::spacing::MD)
            // A base view has no head row: its columns start at the panel padding.
            .pt(if base { crate::theme::spacing::MD } else { crate::scope::HEAD_TOP })
            .gap(crate::theme::spacing::SM)
            .fill(c("bg"));
        let tile = if scoped { tile.border(crate::theme::stroke::HAIRLINE, crate::theme::hex(frame.edge)) } else { tile.lift(crate::theme::elevation::CARD) };
        // The window's floor under the tile, to the pane area's edges: its
        // rounded corners show the floor, as every tile's do, and nothing of
        // the pager under it (the current page's tab outline peeked out at
        // the top left). No handler and no focus of its own: a press finds
        // the tile (hit-testing goes by box), keys and focus are as before.
        // One key for every overlay: when one replaces another the ground
        // stays (it fades only at the first open and the last close) and
        // the tile swaps on it at once, so no frame shows the panes through
        // two half-faded grounds (the Dashboard's Conversation to Kanban).
        let ground = super::calm(el()).key("overlay-ground").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(c("floor"));
        let tile = tile
            .radius(radius("md").unwrap())
            .clip_rounded(radius("md").unwrap())
            .focus_group()
            .on_press(|_s: &mut App| {})
            .on_layout(|s: &mut App, r: [f32; 4]| {
                if s.rects.overlay.is_none_or(|o| (o[2] - r[2]).abs() > 1.0 || (o[3] - r[3]).abs() > 1.0) {
                    s.rects.overlay = Some(r);
                    s.push_data();
                }
            })
            .on_drop_files(|s: &mut App, files: &[std::path::PathBuf], _tx| {
                s.rects.overlay_drop = false;
                s.overlay_drop(files)
            })
            // Files dragged over it: its screen shows where they would go (the explorer's drop zone).
            .on_drop_hover(|s: &mut App, over: bool, _tx| {
                if s.rects.overlay_drop != over {
                    s.rects.overlay_drop = over;
                    s.push_data();
                }
            })
            .children((!base).then_some(head))
            .child(col().key(format!("overlay-body-{name}")).grow(1.0).w_full().min_h(0.0).child(screen));
        Some(ground.child(tile))
    }

    fn open_dialog(&mut self, f: &'static Feature, from: &str, confirm: Option<Confirm>, prepare: Option<Box<feat::Prepare>>) {
        let title = confirm.as_ref().map(|c| c.title.clone()).or_else(|| prepare.as_ref().map(|p| p.title.clone())).unwrap_or_default();
        let secrets = confirm.as_ref().map(secret_edits).unwrap_or_default();
        let tag = confirm.as_ref().map(|c| c.call.tag.clone()).or_else(|| prepare.as_ref().map(|p| p.call.tag.clone())).unwrap_or_default();
        let mut d = Dialog { feature: f.name, from: from.to_string(), title, confirm, preparing: None, prepare: None, running: None, error: None, acked: false, dont_ask: false, secrets, tag };
        if let Some(p) = prepare {
            let id = self.feature_call(f, p.call.clone().quiet(), false);
            d.preparing = Some(id);
            if id == 0 {
                d.error = Some(format!("Not connected: {}", self.connection.text));
            }
            d.prepare = Some(p);
        }
        // A newer one replaces the one showing (the person answers one at a time).
        self.dismiss_dialog();
        self.feats.dialog = Some(d);
    }

    /// A confirmed call whose progress shows elsewhere
    /// ([`Confirm::own_progress`]): its dialog closes now, sent or not. Sent,
    /// the feature hears it (`on_sent`); not sent, its `on_answer` gets the
    /// words the dialog would have shown, as an error.
    fn sent_on(&mut self, f: &'static Feature, call: Call, id: u64) {
        let Some(d) = self.feats.dialog.take() else { return };
        let data = self.feat_ctx_data();
        let ctx = Ctx { data: &data };
        let acts = match (id, d.error) {
            (0, why) => {
                let why = why.unwrap_or_else(|| format!("Not connected: {}", self.connection.text));
                match f.on_answer {
                    Some(on) => on(&ctx, &call, Err(why)),
                    None => {
                        self.notify(format!("{}: {why}", call.what), true);
                        vec![]
                    }
                }
            }
            _ => f.on_sent.map(|on| on(&ctx, &call.tag)).unwrap_or_default(),
        };
        self.feature_actions(f, &format!("feature:{}", f.name), acts);
    }

    /// Closes the core's dialog; if its call never went out, its feature
    /// hears it (`on_dismiss`, with the call's tag).
    pub(super) fn dismiss_dialog(&mut self) -> bool {
        let Some(d) = self.feats.dialog.take() else { return false };
        if d.running.is_none() {
            let tag = d.tag.clone();
            if let Some((f, on)) = Self::feature_of(d.feature).and_then(|f| f.on_dismiss.map(|on| (f, on))) {
                let data = self.feat_ctx_data();
                let acts = on(&Ctx { data: &data }, &tag);
                self.feature_actions(f, &format!("feature:{}", f.name), acts);
            }
        }
        true
    }

    // ---- data ----

    /// Reads a declared data key now (per sandbox: for every running sandbox).
    pub(super) fn refresh_key(&mut self, key: &str) {
        let Some(d) = feat::FEATURES.iter().flat_map(|f| f.data.iter()).find(|d| d.key == key) else {
            return log::warn!("refresh: no data key {key}");
        };
        let (Some(daemon), Some(l)) = (self.daemon.clone(), &self.link) else { return };
        let paths = if d.per_sandbox() {
            self.sandboxes.iter().filter(|s| s.status == "running").map(|s| (Some(s.name.clone()), d.path.replace("{sandbox}", &crate::client::enc(&s.name)))).collect::<Vec<_>>()
        } else {
            vec![(None, d.path.to_string())]
        };
        if paths.is_empty() {
            self.feats.data.insert(key.to_string(), json!({}));
            return;
        }
        l.fetch(daemon, key.to_string(), paths);
    }

    /// At (re)connection: every non-lazy key.
    pub(super) fn feats_connected(&mut self) {
        let now = Instant::now();
        for d in feat::FEATURES.iter().flat_map(|f| f.data.iter()) {
            if !d.lazy {
                self.feats.due.insert(d.key.to_string(), now);
            }
            if d.every > 0 {
                self.feats.every.insert(d.key.to_string(), now + Duration::from_secs(d.every));
            }
        }
    }

    /// The list changed: per-sandbox keys follow the running set.
    pub(super) fn feats_sandboxes(&mut self) {
        let running: Vec<String> = self.sandboxes.iter().filter(|s| s.status == "running").map(|s| s.name.clone()).collect();
        if running != self.feats.running {
            self.feats.running = running;
            let now = Instant::now();
            for d in feat::FEATURES.iter().flat_map(|f| f.data.iter()) {
                if d.per_sandbox() && !d.lazy {
                    self.feats.due.insert(d.key.to_string(), now);
                }
            }
        }
    }

    /// A stream event: data keys read again 300 ms later; features told.
    pub(super) fn feats_bus(&mut self, name: &str, raw: &str) -> bool {
        crate::perf::add(crate::perf::C::Events, 1);
        crate::perf::keyed("event", || name.to_string());
        let soon = Instant::now() + Duration::from_millis(300);
        for d in feat::FEATURES.iter().flat_map(|f| f.data.iter()) {
            if d.on.contains(&name) {
                self.feats.due.entry(d.key.to_string()).or_insert(soon);
            }
        }
        let mut changed = false;
        let body: J = serde_json::from_str(raw).unwrap_or(J::String(raw.to_string()));
        for f in feat::FEATURES {
            if let (true, Some(on)) = (f.events.contains(&name), f.on_event) {
                let data = self.feat_ctx_data();
                let acts = on(&Ctx { data: &data }, name, &body);
                if !acts.is_empty() {
                    changed = true;
                    self.feature_actions(f, &format!("feature:{}", f.name), acts);
                }
            }
        }
        changed
    }

    /// Due reads; returns when to wake next.
    /// Tests: the features' periodic reads held off for an hour. Their
    /// timers are of real time; a window test runs on Rune's virtual clock,
    /// where each poll sets them at "now on that clock plus the real time
    /// left", so on a loaded machine they land at any moment of it.
    #[cfg(test)]
    pub(crate) fn feats_hold_reads(&mut self) {
        let later = Instant::now() + Duration::from_secs(3600);
        for t in self.feats.every.values_mut() {
            *t = later;
        }
    }

    pub(super) fn feats_poll(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let due: Vec<String> = self.feats.due.iter().filter(|(_, t)| **t <= now).map(|(k, _)| k.clone()).collect();
        for k in &due {
            self.feats.due.remove(k);
        }
        let mut every = vec![];
        for (k, t) in self.feats.every.iter_mut() {
            if *t <= now {
                every.push(k.clone());
                let secs = feat::FEATURES.iter().flat_map(|f| f.data.iter()).find(|d| d.key == k).map_or(60, |d| d.every);
                *t = now + Duration::from_secs(secs);
            }
        }
        if self.daemon.is_some() {
            for k in due.iter().chain(every.iter()) {
                self.refresh_key(k);
            }
        }
        self.feats.due.values().chain(self.feats.every.values()).min().copied()
    }

    /// What the link answered for features.
    pub(super) fn feats_link(&mut self, ev: LinkEvent) -> bool {
        match ev {
            LinkEvent::DataPer { key, results } => {
                // Per sandbox: a failed read keeps that sandbox's last good
                // value, and its reason goes in `errors[key][sandbox]`.
                let old = self.feats.data.get(&key).cloned().unwrap_or(J::Null);
                let mut v = Map::new();
                let mut errs = Map::new();
                for (sb, r) in results {
                    match r {
                        Ok(x) => {
                            v.insert(sb, x);
                        }
                        Err(e) => {
                            log::warn!("{key} ({sb}): {e}");
                            if let Some(x) = old.get(&sb) {
                                v.insert(sb.clone(), x.clone());
                            }
                            errs.insert(sb, J::String(e));
                        }
                    }
                }
                let errs = (!errs.is_empty()).then_some(J::Object(errs));
                let errors_changed = self.feats.errors.get(&key) != errs.as_ref();
                match errs {
                    Some(e) => self.feats.errors.insert(key.clone(), e),
                    None => self.feats.errors.remove(&key),
                };
                let v = J::Object(v);
                if v == old {
                    return errors_changed;
                }
                self.feats.data.insert(key.clone(), v.clone());
                self.feats_data_changed(&key, &old, &v);
            }
            LinkEvent::Data { key, result } => match result {
                Ok(v) => {
                    let had_error = self.feats.errors.remove(&key).is_some();
                    if self.feats.data.get(&key) == Some(&v) && !had_error {
                        return false;
                    }
                    let old = self.feats.data.insert(key.clone(), v.clone()).unwrap_or(J::Null);
                    if old != v {
                        self.feats_data_changed(&key, &old, &v);
                    }
                }
                Err(e) => {
                    log::warn!("{key}: {e}");
                    if self.feats.errors.get(&key).and_then(J::as_str) == Some(e.as_str()) {
                        return false;
                    }
                    self.feats.errors.insert(key, J::String(e));
                }
            },
            LinkEvent::Bytes { id: _, feature, call, result } => {
                let Some(f) = Self::feature_of(feature) else { return false };
                for k in &call.then {
                    self.refresh_key(k);
                }
                let Some(on) = f.on_bytes else {
                    self.notify(format!("{feature}: a raw read answered but it has no on_bytes"), true);
                    return true;
                };
                let data = self.feat_ctx_data();
                let acts = on(&Ctx { data: &data }, &call, result);
                self.feature_actions(f, &format!("feature:{feature}"), acts);
            }
            LinkEvent::Answer { id, feature, call, result } => {
                let Some(f) = Self::feature_of(feature) else { return false };
                for k in &call.then {
                    self.refresh_key(k);
                }
                // A prepared dialog's read.
                if self.feats.dialog.as_ref().is_some_and(|d| d.preparing == Some(id)) {
                    let data = self.feat_ctx_data();
                    let d = self.feats.dialog.as_mut().unwrap();
                    d.preparing = None;
                    let p = d.prepare.take().expect("prepare");
                    let built = match result {
                        Ok((code, v)) if (200..300).contains(&code) => (p.build)(&Ctx { data: &data }, &p.asked, &v),
                        Ok((code, v)) => Err(format!("The daemon answered {code}: {}", v["error"].as_str().unwrap_or("no reason given"))),
                        Err(e) => Err(e),
                    };
                    match built {
                        Ok(c) => {
                            d.secrets = secret_edits(&c);
                            d.title = c.title.clone();
                            d.tag = c.call.tag.clone();
                            d.confirm = Some(c);
                        }
                        Err(e) => d.error = Some(e),
                    }
                    return true;
                }
                let from_dialog = self.feats.dialog.as_ref().is_some_and(|d| d.running == Some(id));
                if let Some(on) = f.on_answer {
                    if from_dialog {
                        self.feats.dialog = None;
                    }
                    let data = self.feat_ctx_data();
                    let acts = on(&Ctx { data: &data }, &call, result);
                    self.feature_actions(f, &format!("feature:{}", f.name), acts);
                    return true;
                }
                match result {
                    Ok((code, v)) if (200..300).contains(&code) => {
                        if from_dialog {
                            self.feats.dialog = None;
                        }
                        if let Some(k) = &call.store {
                            self.feats.data.insert(k.clone(), v);
                        }
                        if call.notify {
                            self.notify(format!("{}: done", call.what), false);
                        }
                    }
                    Ok((code, v)) => {
                        let why = v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {code}"));
                        self.fail(from_dialog, &call.what, why);
                    }
                    Err(e) => self.fail(from_dialog, &call.what, e),
                }
            }
            _ => return false,
        }
        true
    }

    /// Tells the feature that declared `key` (its `on_data`).
    pub(super) fn feats_data_changed(&mut self, key: &str, old: &J, new: &J) {
        for f in feat::FEATURES {
            if let (true, Some(on)) = (f.data.iter().any(|d| d.key == key), f.on_data) {
                let data = self.feat_ctx_data();
                let acts = on(&Ctx { data: &data }, key, old, new);
                self.feature_actions(f, &format!("feature:{}", f.name), acts);
            }
        }
    }

    fn fail(&mut self, from_dialog: bool, what: &str, why: String) {
        if from_dialog {
            if let Some(d) = self.feats.dialog.as_mut() {
                d.running = None;
                d.error = Some(why);
                return;
            }
        }
        self.notify(format!("{what}: {why}"), true);
    }

    // ---- what screens see ----

    /// `data.app.modal`, `data.app.panels`, `data.app.extras`, from `data`.
    pub(super) fn feats_app(&self, data: &J) -> (J, J, J, Vec<Extra>) {
        let modal = match &self.feats.modal {
            Some((s, a)) => json!({ "screen": s, "arg": a }),
            None => J::Null,
        };
        let panels = json!({ "open": self.feats.panels, "shown": self.feats.panel, "split": self.feats.split });
        let mut topbar = vec![];
        let mut sandboxes = Map::new();
        let mut panes = vec![];
        let mut rows = Map::new();
        for f in feat::FEATURES {
            let Some(x) = f.extras else { continue };
            for e in x(&Ctx { data }) {
                match &e.place {
                    Place::Topbar => topbar.push(e.to_json()),
                    Place::Sandbox(n) => sandboxes.entry(n.clone()).or_insert_with(|| J::Array(vec![])).as_array_mut().unwrap().push(e.to_json()),
                    Place::SandboxRow(n) => rows.entry(n.clone()).or_insert_with(|| J::Array(vec![])).as_array_mut().unwrap().push(e.to_json()),
                    // Pane bars' and the rail's entries, both drawn by the core.
                    Place::Pane(_) | Place::Session { .. } | Place::Rail { .. } | Place::RailStatus(_) => panes.push(e),
                }
            }
        }
        let _ = &self.feats.errors;
        (modal, panels, json!({ "topbar": topbar, "sandboxes": sandboxes, "rows": rows }), panes)
    }

    /// A press on an extra the core draws (pane bars) or on a notice's offer.
    /// Help, from the menu bar (main.rs): the same intent the top bar's
    /// button ran (`show_help`), so the same dialog.
    pub fn show_help(&mut self) {
        self.press_extra("menu", "show_help", &json!({}));
        self.push_data();
    }

    /// Runs what the other windows asked (`crate::windows`), in order, by
    /// the paths the main window's own overlay uses. The person's input from
    /// another window is refused while a gate is up ([`crate::windows::gate_of`]:
    /// checked again before each message, since one may raise it); a
    /// confirmation it raised belongs to that window, and only an answer
    /// from that window, for that very confirmation, runs here.
    pub fn windows_drain(&mut self) -> bool {
        use crate::windows::{self as w, ToPrimary, Win};
        let msgs = w::with(|h| h.take_for_primary());
        if msgs.is_empty() {
            return false;
        }
        for (from, m) in msgs {
            let input = m.is_input();
            // A page window's own page is the app's page while its message runs (pagewin.rs).
            let page = match from {
                Win::Page(n) if self.windowed.iter().any(|x| x.id == n) => Some(n),
                _ => None,
            };
            match m {
                ToPrimary::Answer { confirm, dialog } => {
                    let ours = self.feats.dialog.as_ref().is_some_and(|d| d.identity() == dialog) && w::with(|h| h.dialog_owner()) == Some(from);
                    if !ours {
                        log::info!("windows: an answer from the {from} window to a confirmation that is not its own: ignored");
                        continue;
                    }
                    let answer = move |a: &mut App| {
                        if confirm {
                            ConfirmAnswers::confirm_click(a);
                        } else {
                            ConfirmAnswers::cancel_click(a);
                        }
                    };
                    match page {
                        Some(n) => {
                            self.in_window(n, answer);
                            self.save_layout();
                        }
                        None => answer(self),
                    }
                }
                ToPrimary::CopyAnswer { copy } => {
                    if self.copy_offer.is_none() || w::with(|h| h.copy_owner()) != Some(from) {
                        log::info!("windows: an answer from the {from} window to a copy offer that is not its own: ignored");
                        continue;
                    }
                    if copy {
                        // Copied with the next poll's `Tx` (App::poll).
                        self.copy_accept = true;
                    } else {
                        self.copy_offer = None;
                    }
                }
                ToPrimary::Closed => match from {
                    Win::Page(n) => {
                        self.move_page_back(n);
                    }
                    _ => self.press_extra("windows", "canvas_window", &json!({ "to": "main" })),
                },
                ToPrimary::Resized => self.push_data(),
                ToPrimary::Changed => {}
                _ if input && w::gate_of(self).is_some() => {
                    w::with(|h| h.refused += 1);
                    log::info!("windows: input from the {from} window refused: a gate is up");
                }
                m => {
                    let before = self.feats.dialog.as_ref().map(Dialog::identity);
                    let copy_before = self.copy_offer.as_ref().map(w::copy_id);
                    match m {
                        ToPrimary::Run { f, .. } => match (from, page) {
                            (Win::Page(_), Some(n)) => {
                                self.in_window(n, |a| (f.0)(a));
                                self.save_layout();
                            }
                            (Win::Page(n), None) => log::info!("windows: page window {n} is gone: its action is dropped"),
                            _ => (f.0)(self),
                        },
                        ToPrimary::Intents { screen, intents, editing } => {
                            if screen != w::CANVAS_SCREEN || from != w::CANVAS {
                                continue;
                            }
                            if let Some(sc) = self.screens.iter_mut().find(|s| s.name == screen) {
                                sc.ui.editing = editing;
                            }
                            crate::screen::Host::intents(self, &screen, intents);
                            if let Some(sc) = self.screens.iter_mut().find(|s| s.name == screen) {
                                sc.ui.editing = false;
                            }
                        }
                        ToPrimary::Surface(ev) => self.feats_surface(ev),
                        ToPrimary::Key(args) => {
                            self.press_extra("keys", "canvas_key", &args);
                            self.push_data();
                        }
                        ToPrimary::Files(p) => {
                            self.feature_incoming("canvas", feat::Incoming::Files(p));
                            self.push_data();
                        }
                        ToPrimary::Png(b) => {
                            self.feature_incoming("canvas", feat::Incoming::Png(b));
                            self.push_data();
                        }
                        ToPrimary::Answer { .. } | ToPrimary::CopyAnswer { .. } | ToPrimary::Closed | ToPrimary::Resized | ToPrimary::Changed => {}
                    }
                    // A confirmation (or a copy offer) this input raised is shown, and answered, in its window.
                    if let Some(id) = self.feats.dialog.as_ref().map(Dialog::identity).filter(|id| Some(id) != before.as_ref()) {
                        w::with(|h| h.dialog_raised(id, from));
                    }
                    if let Some(id) = self.copy_offer.as_ref().map(w::copy_id).filter(|id| Some(id) != copy_before.as_ref()) {
                        w::with(|h| h.copy_raised(id, from));
                    }
                }
            }
        }
        true
    }

    pub(super) fn press_extra(&mut self, from: &str, name: &str, args: &J) {
        match crate::intent::parse(&json!({ "kind": "intent", "name": name, "args": args })) {
            Ok(list) => crate::screen::Host::intents(self, from, list),
            Err(e) => self.notify(format!("{from}: {e}"), true),
        }
    }

    /// The selection chord ([`crate::screen::selection_menu_chord`]): opens
    /// the menu of a selection in a `selection_menu` box of the screen on top.
    /// Never while a terminal's grid has the keyboard (the chord stays its),
    /// nor under the core's dialog, Jarvis's proposal or the palette; under a
    /// modal, only the modal's own screen. False: the key goes on untouched.
    pub(super) fn selection_menu_key(&mut self, tx: &mut rune::Tx) -> bool {
        if tx.focused().is_some_and(|k| k.starts_with("grid")) || self.feats.dialog.is_some() || self.jarvis.shown.is_some() || self.palette.is_some() || crate::windows::dialog_elsewhere() {
            return false;
        }
        let modal = self.feats.modal.as_ref().map(|(n, _)| n.clone());
        // The menu opens modal with its first item autofocused, as a select's
        // list does: the arrows move along it, Enter picks the item they show.
        if !self.screens.iter_mut().filter(|sc| modal.as_ref().is_none_or(|m| *m == sc.name)).any(|sc| sc.open_selection_menu()) {
            return false;
        }
        self.push_data();
        true
    }

    // ---- drawing ----

    /// The confirmation, centred over the window.
    pub(super) fn confirm_view(&self) -> Option<El> {
        let d = self.feats.dialog.as_ref()?;
        let top = layout::GUTTER * 2.0 + layout::TOP_BAR_H + 24.0;
        Some(approval::confirm_view::<App>(&d.state(self.window, top)))
    }

    /// The modal screen over a dimmed window.
    /// `lists`: the screen's open lists ([`crate::screen::view_parts`]).
    /// `fits`: the screen's height is its content's ([`crate::screen::sized_by_content`]).
    /// `width` [`feat::MODAL_FILL`]: the card fills the window (less
    /// [`FILL_MARGIN`] each side, the top bar and a 24 pt foot), never
    /// narrower than [`FILL_MIN_W`] where the window has the room, whatever
    /// its content.
    pub(super) fn modal_view(&self, screen: El, lists: Vec<El>, width: f32, light_dismiss: bool, fits: bool) -> El {
        let fill = width == feat::MODAL_FILL;
        let top = layout::GUTTER * 2.0 + layout::TOP_BAR_H + 16.0;
        let (w, max) = if fill {
            ((self.window.0 - 2.0 * FILL_MARGIN).max(FILL_MIN_W).min(self.window.0 - 32.0), (self.window.1 - top - 24.0).max(160.0))
        } else {
            (width.min(self.window.0 - 32.0), (self.window.1 - top - 24.0).clamp(160.0, 720.0))
        };
        let fits = fits && !fill;
        let side = ((self.window.0 - w) / 2.0).max(16.0);
        let card = col()
            .key("modal")
            .role("dialog")
            .pin(Some(side), Some(top), Some(side), None);
        // A screen sized by its content: the card is as tall as it, up to
        // `max`, then it scrolls inside. A screen with its own scroll area
        // or grown parts: a fixed height it fills and scrolls in. (Its own
        // close button; Escape and a press outside close it too.)
        let (card, body) = if fits {
            // The screen is full height of what holds it: inside a box as
            // tall as its content it keeps its own height, so a screen
            // taller than `max` scrolls instead of being cut at the foot.
            (card.max_h(max), col().key("modal-body").w_full().max_h(max - 2.0 * crate::theme::spacing::XL).scroll(rune::ScrollSpec { stick_bottom: false }).child(col().w_full().child(screen)))
        } else {
            (card.h(max), col().w_full().min_h(0.0).grow(1.0).child(screen))
        };
        // A dialog: the one inset of every screen it holds (the screens
        // draw no outer padding of their own), a dialog's corners, no border
        // (the overlay's soft shadow and edge), and it comes and goes as a
        // dialog does (at once under reduced motion).
        let card = card
            .padding(crate::theme::spacing::XL)
            .gap(crate::theme::spacing::MD)
            .radius(crate::theme::corner::DIALOG)
            .fill(c("surface"))
            .lift(crate::theme::elevation::OVERLAY)
            .appear_dialog()
            // A press inside stays inside (it does not reach the scrim).
            .on_press(|_s: &mut App| {})
            // A press on its plain content (selectable text) leaves the
            // focused field focused: Rune would blur it, the modal hand the
            // focus back to a field, and that focus change clear the text
            // selection the same press started (no drag could select in a
            // dialog with a field). Controls still take focus on a press.
            .preserve_focus_on_press(true)
            .on_drop_files(|s: &mut App, files: &[std::path::PathBuf], _tx| {
                s.rects.panel_drop = None;
                if let Some(f) = s.feats.modal.as_ref().and_then(|(m, _)| feat::screen(m)).filter(|(f, _)| f.on_files.is_some()).map(|(f, _)| f.name) {
                    s.feature_incoming(f, feat::Incoming::Files(files.to_vec()));
                }
            })
            .on_drop_hover(|s: &mut App, over: bool, _tx| s.panel_drop_hover("modal", over))
            .child(body)
            .children((self.rects.panel_drop.as_deref() == Some("modal")).then(|| {
                let takes = self.feats.modal.as_ref().and_then(|(m, _)| feat::screen(m)).is_some_and(|(f, _)| f.on_files.is_some());
                let label = if takes { "Drop to add the files here" } else { "This dialog takes no files" };
                super::drop_mark("modal-drop", label, !takes, crate::theme::corner::DIALOG)
            }));
        let scrim = super::scrim_with("modal-scrim", card, |s: &mut App| {
            // An open list takes the first Escape (and the first outside press): it closes, the dialog stays.
            if let Some(name) = s.feats.modal.as_ref().map(|(n, _)| n.clone()) {
                if crate::screen::Host::screen(s, &name).close_menus() {
                    return;
                }
            }
            s.feats.modal = None;
            s.push_data();
        }, light_dismiss);
        // The screen's open select and menu lists: beside the card, over it
        // (the card clips what it holds), fitted against the window.
        lists.into_iter().fold(scrim, |scrim, l| scrim.child(l))
    }

    /// The docked feature panel: tabs when more than one is open, the screen below.
    /// A docked panel: tabs of every open panel, or (side by side) only
    /// `only`'s; the switch between the two when more than one is open.
    pub(super) fn feat_panel_view(&self, screen: El, width: f32, only: Option<&str>) -> El {
        // One header for every docked panel, drawn here: the icon and the
        // title at the left (tabs when several share the panel), the close
        // cross always at the panel's top right corner, at the panel's own
        // 12 pt inset, whatever the title's length (a long one truncates
        // first). It stays put when the screen below scrolls.
        let names: Vec<&String> = self.feats.panels.iter().filter(|n| only.is_none_or(|o| o == n.as_str())).collect();
        let shown_name = only.map(str::to_string).or_else(|| self.feats.panel.clone()).or_else(|| names.first().map(|n| n.to_string()));
        let mut tabs = row().key(match only {
            Some(n) => format!("panel-tabs-{n}"),
            None => "panel-tabs".into(),
        }).w_full().h(layout::CONTROL_H).gap(crate::theme::spacing::XS).items_center();
        // The key the drop hover marks this panel by (`App::panel_drop_hover`).
        let drop_key = match only {
            Some(n) => format!("panel-{n}"),
            None => "panel".to_string(),
        };
        let hover_key = drop_key.clone();
        let mut close_title = String::new();
        for name in &names {
            let Some((_, decl)) = feat::screen(name) else { continue };
            let Slot::Panel { title, icon, .. } = decl.slot else { continue };
            let shown = shown_name.as_deref() == Some(name.as_str());
            if shown {
                close_title = title.to_string();
            }
            let n1 = name.to_string();
            let mut tab = row()
                .key(format!("panel-tab-{name}"))
                .role("tab")
                .label(title)
                .gap(crate::theme::spacing::SM)
                .h(layout::CONTROL_H)
                .min_w(0.0)
                .items_center()
                .radius(radius("sm").unwrap());
            if names.len() > 1 {
                // Tabs: the shown one on a quiet fill, the others plain.
                tab = tab.px(crate::theme::spacing::SM).fill(c(if shown { "elevated" } else { "bg" })).hover(c("hover-subtle")).pressable().cursor(Cursor::Pointer).on_press(move |s: &mut App| {
                    s.feats.panel = Some(n1.clone());
                    s.push_data();
                });
            } else {
                // One panel: a plain title, no chip, its icon on the body's
                // left edge (the panel's own inset, no more).
                tab = tab.grow(1.0);
            }
            if let Some(i) = crate::icons::get(icon) {
                tab = tab.child(rune::icon(i, crate::theme::icon::MEDIUM).color(c(if shown { "text-bright" } else { "text-muted" })));
            }
            tab = tab.child(text(title).key(format!("panel-title-{name}")).font(crate::screen::body(crate::theme::font_size::TITLE, 600.0)).color(c(if shown { "text-bright" } else { "text-muted" })).truncate().min_w(0.0));
            tabs = tabs.child(tab);
        }
        if names.len() > 1 {
            tabs = tabs.child(el().grow(1.0));
        }
        if self.feats.panels.len() > 1 && only.is_none_or(|o| self.feats.panels.first().map(String::as_str) == Some(o)) {
            let split = self.feats.split;
            tabs = tabs.child(
                el().key("panel-split")
                    .role("button")
                    .label(if split { "Show panels as tabs" } else { "Show panels side by side" })
                    .help(if split { "Show panels as tabs" } else { "Show panels side by side" })
                    .w(layout::CONTROL_H)
                    .h(layout::CONTROL_H)
                    .items_center()
                    .justify_center()
                    .radius(radius("sm").unwrap())
                    .hover(c("elevated"))
                    .pressable()
                    .cursor(Cursor::Pointer)
                    .on_press(|s: &mut App| {
                        s.feats.split = !s.feats.split;
                        s.push_data();
                    })
                    .child(rune::icon(crate::icons::get(if split { "single" } else { "columns" }).unwrap(), crate::theme::icon::MEDIUM).color(c("text-muted"))),
            );
        }
        if let Some(name) = shown_name {
            let n2 = name.clone();
            tabs = tabs.child(
                el().key(format!("panel-close-{name}"))
                    .role("button")
                    .label(format!("Close {close_title}"))
                    .help(format!("Close {close_title}"))
                    .w(layout::CONTROL_H)
                    .h(layout::CONTROL_H)
                    .items_center()
                    .justify_center()
                    .radius(radius("sm").unwrap())
                    .hover(c("elevated"))
                    .pressable()
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut App| {
                        s.close_panel(&n2);
                        s.push_data();
                    })
                    .child(rune::icon(crate::icons::get("close").unwrap(), crate::theme::icon::MEDIUM).color(c("text-muted"))),
            );
        }
        super::calm(col())
            .key(match only {
                Some(n) => format!("feature-panel-{n}"),
                None => "feature-panel".into(),
            })
            .role("complementary")
            .w(self.panel_width(width))
            .h_full()
            .min_h(0.0)
            .padding(crate::theme::spacing::MD)
            .gap(crate::theme::spacing::MD)
            .fill(c("bg"))
            .radius(radius("md").unwrap())
            .lift(crate::theme::elevation::CARD)
            // Files dropped on the shown panel go to its feature (if it takes them).
            .on_drop_files(|s: &mut App, files: &[std::path::PathBuf], _tx| {
                s.rects.panel_drop = None;
                if let Some(f) = s.files_target() {
                    s.feature_incoming(f, feat::Incoming::Files(files.to_vec()));
                }
            })
            .on_drop_hover(move |s: &mut App, over: bool, _tx| s.panel_drop_hover(&hover_key, over))
            .child(tabs)
            .child(col().w_full().grow(1.0).min_h(0.0).child(screen))
            .children((self.rects.panel_drop.as_deref() == Some(drop_key.as_str())).then(|| {
                let refused = self.files_target().is_none();
                let label = if refused { format!("{close_title} takes no files") } else { format!("Drop to add to {close_title}") };
                super::drop_mark(&format!("{drop_key}-drop"), &label, refused, radius("md").unwrap())
            }))
    }

    /// A docked panel's width: what it asks for, narrowed so the panes keep
    /// at least 280 pt (never under 260: a panel narrower than that is not
    /// usable; the window's minimum then squeezes the panes, not the panel).
    pub(super) fn panel_width(&self, asked: f32) -> f32 {
        let shown = if self.feats.split && self.feats.panels.len() > 1 { self.feats.panels.len() } else { 1 } as f32;
        let side = if self.sidebar_shown() { self.sidebar_w() + layout::GUTTER } else { 0.0 };
        let jarvis = if self.jarvis.open { self.jarvis.width + layout::GUTTER } else { 0.0 };
        let room = self.window.0 - side - jarvis - layout::GUTTER * 2.0 - 280.0 - layout::GUTTER * shown;
        if self.window.0 <= 0.0 {
            return asked;
        }
        asked.min(room / shown).max(260.0)
    }

    /// Feature buttons and badges on the bar of pane `i`.
    /// The extras of a pane bar showing that session (`Pane(sandbox)`, and
    /// `Session` of that thread), as the bar lays them out (bar.rs).
    pub(super) fn pane_items(&self, sandbox: &str, thread: Option<&str>) -> Vec<super::bar::Item> {
        self.feats
            .pane_extras
            .iter()
            .filter(|e| match &e.place {
                Place::Pane(s) => s == sandbox,
                Place::Session { sandbox: s, thread: t } => s == sandbox && t.as_deref() == thread,
                _ => false,
            })
            .map(super::bar::Item::from_extra)
            .collect()
    }
}

/// A call's body may hold a feature's `core_only` fields only when the
/// person confirmed it on the core's dialog.
pub fn core_only_check(f: &Feature, call: &Call, confirmed: bool) -> Result<(), String> {
    if confirmed {
        return Ok(());
    }
    match f.core_only.iter().find(|k| call.body.get(**k).is_some()) {
        Some(k) => Err(format!("{}: '{k}' is set only by your Confirm on the app's own dialog: refused", call.what)),
        None => Ok(()),
    }
}

fn secret_edits(c: &Confirm) -> Vec<TextEdit> {
    c.secrets.iter().map(|_| TextEdit::new("").secure()).collect()
}

impl ConfirmAnswers for App {
    fn confirm_click(&mut self) {
        let Some(d) = self.feats.dialog.as_ref() else { return };
        let st = approval::ConfirmState { confirm: d.confirm.as_ref(), title: "", loading: false, error: None, busy: d.running.is_some(), acked: d.acked, dont_ask: d.dont_ask, secrets: &d.secrets, left: 0.0, top: 0.0, right: 0.0, max_h: 0.0 };
        if !st.can_confirm() {
            return;
        }
        let Some(f) = Self::feature_of(d.feature) else { return };
        let confirm = d.confirm.clone().expect("loaded");
        let mut call = confirm.call.clone();
        // The secrets go into the body here, once; the edits are wiped below.
        for (i, s) in confirm.secrets.iter().enumerate() {
            let v = d.secrets[i].text.clone();
            if v.is_empty() && s.optional {
                continue;
            }
            if let Err(e) = feat::put_at(&mut call.body, &s.field, J::String(v)) {
                if let Some(d) = self.feats.dialog.as_mut() {
                    d.error = Some(e);
                }
                return;
            }
        }
        for g in &confirm.grants {
            if let Err(e) = feat::put_at(&mut call.body, &g.field, g.value()) {
                if let Some(d) = self.feats.dialog.as_mut() {
                    d.error = Some(e);
                }
                return;
            }
        }
        log::info!("{}: confirmed '{}' ({:?} {})", f.name, confirm.title, call.method, call.path);
        let dont_ask = d.dont_ask;
        self.record_dont_ask(f, &confirm, &call, dont_ask);
        let sent = call.clone();
        let id = self.feature_call(f, call, true);
        if let Some(d) = self.feats.dialog.as_mut() {
            for e in &mut d.secrets {
                e.replace_text(String::new());
            }
            if id == 0 {
                d.error = d.error.take().or_else(|| Some(format!("Not connected: {}", self.connection.text)));
            } else {
                d.running = Some(id);
                d.error = None;
            }
        }
        if confirm.own_progress {
            self.sent_on(f, sent, id);
        }
        for ev in std::mem::take(&mut self.feats.core_done) {
            self.feats_link(ev);
        }
        self.push_data();
    }

    fn cancel_click(&mut self) {
        self.dismiss_dialog();
        self.push_data();
    }

    fn toggle_confirm_ack(&mut self) {
        if let Some(d) = self.feats.dialog.as_mut() {
            d.toggle_ack();
        }
    }

    fn toggle_confirm_dont_ask(&mut self) {
        if let Some(d) = self.feats.dialog.as_mut() {
            d.toggle_dont_ask();
        }
    }

    fn secret_edit(&mut self, i: usize) -> &mut TextEdit {
        let d = self.feats.dialog.as_mut().expect("dialog open");
        &mut d.secrets[i]
    }
}

// ---- Files dropped on a pane: one dialog for the whole drop, or none ----
//
// The person may choose "Do not ask again for files I drop" in the core's
// upload dialog (only that box sets it: no intent, no screen, no Remember).
// Then a later drop on a terminal pane may upload without the dialog, and
// only when all of these hold: the batch comes from that drop's own actions
// (the grant below, which only `pane_drop` makes and which is gone once the
// drop's actions ran), every file is one of that drop's paths, the target is
// the pane's sandbox, and the files feature's guardrails (re-run here, fail
// closed) find nothing. Anything else needs the dialog, as before.

/// The one drop allowed to upload without its dialog. Its fields are private
/// to this module and [`DropGrant::of_drop`] is called by `pane_drop` alone:
/// a feature or a screen cannot make one.
pub(super) struct DropGrant {
    paths: Vec<std::path::PathBuf>,
    sandbox: String,
}

impl DropGrant {
    fn of_drop(paths: &[std::path::PathBuf], sandbox: &str) -> DropGrant {
        DropGrant { paths: paths.to_vec(), sandbox: sandbox.to_string() }
    }
}

/// The store's key for uploads, and its one entry.
/// The overlay's header says "Esc closes" from this width (points).
const OVERLAY_HINT_MIN: f32 = 560.0;
/// A filling modal's margin on each side of the window ([`feat::MODAL_FILL`]).
pub(super) const FILL_MARGIN: f32 = 48.0;
/// A filling modal's least width, where the window has it.
pub(super) const FILL_MIN_W: f32 = 560.0;
/// Between the title band and the screen under it (the column's gap adds 8).
const HEAD_AFTER: f32 = crate::scope::BAND_PAD - 4.0;
const UPLOADS_KEY: &str = "uploads";
const SKIP_DROP_DIALOG: &str = "skip_drop_dialog";
/// The store's key for the pane area's base view (`"monitor"`; absent: the terminals).
pub(super) const BASE_KEY: &str = "base_view";

impl App {
    /// The person chose not to be asked about files they drop.
    pub(super) fn drops_skip_dialog(&self) -> bool {
        self.store.get(UPLOADS_KEY)[SKIP_DROP_DIALOG] == true
    }

    /// Whether an unconfirmed `core:uploads` may run: see the block's comment.
    /// Takes the grant, so one drop sends at most one batch.
    fn drop_without_dialog(&mut self, f: &Feature, body: &J) -> bool {
        let Some(g) = self.feats.drop_grant.take() else { return false };
        if f.name != "files" || !self.drops_skip_dialog() {
            return false;
        }
        let Some(items) = body["items"].as_array().filter(|i| !i.is_empty()) else { return false };
        let prefix = feat::files::upload_route_prefix(&g.sandbox);
        let mut files = vec![];
        for it in items {
            let file = std::path::PathBuf::from(it["file"].as_str().unwrap_or(""));
            if !g.paths.contains(&file) || !it["route"].as_str().is_some_and(|r| r.starts_with(&prefix)) {
                return false;
            }
            files.push(file);
        }
        feat::files::drops::guardrails(&files, g.paths.len()).is_empty()
    }

    /// A batch of uploads, one after the other off the UI thread; the first
    /// failure stops the rest. Answered once, with each file's result in
    /// order (`{results: [{tag, code, body} | {tag, error}]}`).
    fn run_uploads(&self, id: u64, f: &'static Feature, call: Call) {
        let Some(link) = &self.link else { return };
        let daemon = self.daemon.clone();
        let w = self.wake_slot.lock().unwrap().clone();
        let wake: Option<crate::client::Wake> = w.map(|w| std::sync::Arc::new(move || w()) as crate::client::Wake);
        let s = |v: &J, k: &str| v[k].as_str().unwrap_or("").to_string();
        let items: Vec<(String, std::path::PathBuf, String, String)> = call.body["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|it| {
                let ct = s(it, "content_type");
                (s(it, "route"), std::path::PathBuf::from(s(it, "file")), if ct.is_empty() { "application/octet-stream".into() } else { ct }, s(it, "tag"))
            })
            .collect();
        link.core(id, f.name, call, move || {
            let d = daemon.ok_or_else(|| "not connected to the daemon".to_string())?;
            let mut results = vec![];
            for (route, file, ct, tag) in items {
                match crate::files::upload(d.as_ref(), &route, &file, &ct, &tag, wake.clone()) {
                    Ok((code, body)) => {
                        let ok = (200..300).contains(&code) && body["ok"] != false;
                        results.push(json!({ "tag": tag, "code": code, "body": body }));
                        if !ok {
                            break;
                        }
                    }
                    Err(e) => {
                        results.push(json!({ "tag": tag, "error": e }));
                        break;
                    }
                }
            }
            Ok((200, json!({ "results": results })))
        });
    }

    /// The upload dialog's "do not ask again", ticked and confirmed: kept,
    /// for files dropped on a pane only.
    fn record_dont_ask(&mut self, f: &Feature, confirm: &Confirm, call: &Call, ticked: bool) {
        if ticked && confirm.dont_ask.is_some() && f.name == "files" && call.path == "core:uploads" {
            log::info!("files: the person chose not to be asked about dropped files");
            self.store.set_in(UPLOADS_KEY, SKIP_DROP_DIALOG, J::Bool(true));
        }
    }

    /// Setup's "Ask before uploading dropped files": back to the dialog.
    fn uploads_ask_again(&mut self) {
        self.store.set_in(UPLOADS_KEY, SKIP_DROP_DIALOG, J::Null);
        self.notify("Files you drop on a terminal are asked about again before they upload", false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drop on a pane: the dialog for the whole drop until the person
    /// ticks "Do not ask again" in it; then a plain drop uploads at once,
    /// and only that very drop can: an unconfirmed batch from anything else
    /// is refused, a guardrail still asks, no intent nor Remember sets the
    /// choice, and Setup's intent turns the asking back on.
    /// A file path clicked in a pane's terminal asks for the Files screen on
    /// that pane's sandbox and nothing else; a pane with no sandbox, or
    /// anything over the panes, asks for nothing.
    #[test]
    fn a_clicked_terminal_path_opens_the_panes_sandbox_in_files_only() {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/files/standin.json");
        let mut a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        a.drain(Some(Duration::from_secs(3)), true);
        if a.panes.is_empty() {
            let id = a.fresh();
            a.panes.push(super::super::Pane::empty(id));
        }
        a.feats.overlay = None;
        a.feats.base = None;
        a.feats.modal = None;
        a.feats.dialog = None;
        a.feats.panel = None;
        a.panes[0].sandbox = None;
        a.pane_file_open(0, "src/main.ts".into());
        // Covered panes (a dialog is up): nothing is asked, whatever was clicked.
        assert!(!a.panes_covered());
        assert_eq!(a.feats.panel, None, "a pane with no sandbox opens nothing");
        assert!(a.notice.as_ref().is_some_and(|n| n.0.contains("no sandbox")), "and says why");
        a.notice = None;
        a.panes[0].sandbox = Some("web-app".into());
        a.panes[0].thread = Some("checkout".into());
        a.pane_file_open(0, "src/main.ts".into());
        assert_eq!((a.feats.overlay.as_ref().map(|o| o.0.as_str()), a.notice.clone().map(|n| n.0)), (Some("files"), None));
        assert!(a.feats.dialog.is_none() && a.feats.modal.is_none(), "no dialog, no download, nothing outside the app");
        // Not a path the rule accepts: refused with a notice, the panel not even opened.
        a.feats.overlay = None;
        a.pane_file_open(0, "../../etc/passwd.md".into());
        assert!(a.feats.overlay.is_none());
        assert!(a.notice.take().is_some(), "a refusal is said");
        // With the explorer (an overlay) already over the panes, a click reaches nothing.
        a.pane_file_open(0, "src/main.ts".into());
        assert!(a.feats.overlay.is_some());
        a.feats.overlay = None;
        a.feats.modal = Some(("help".into(), serde_json::Value::Null));
        a.pane_file_open(0, "src/main.ts".into());
        assert!(a.feats.overlay.is_none(), "under a modal nothing opens");
    }

    /// A picture pasted into a pane: uploaded at once, no dialog (the
    /// person's own gesture), its path typed into the pane's session, never
    /// submitted, and a short notice says so. A picture too large, not a
    /// picture, a pane with no sandbox or a stopped one, or anything over the
    /// panes (a dialog, a modal, a proposal): refused with a line, nothing sent.
    #[test]
    fn a_picture_pasted_into_a_pane_uploads_at_once_and_types_its_path() {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/files/standin.json");
        let mut a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        a.drain(Some(Duration::from_secs(3)), true);
        if a.panes.is_empty() {
            let id = a.fresh();
            a.panes.push(super::super::Pane::empty(id));
        }
        a.panes[0].sandbox = Some("web-app".into());
        a.panes[0].thread = Some("checkout".into());
        let last = |a: &App| a.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        let png = crate::feat::canvas::model::mock_png(64, 48, 1);

        // No dialog: the upload goes, then the path is typed (or, with no
        // session to take it, said with the path to copy). Never a Return.
        a.pane_paste_image(0, &png);
        assert!(a.feats.dialog.is_none(), "a paste is not asked");
        assert!(a.feats.drop_grant.is_none(), "no grant for a paste");
        assert!(last(&a).starts_with("Pasting pasted-"), "{}", last(&a));
        a.drain(Some(Duration::from_secs(3)), true);
        let n = last(&a);
        assert!(n.starts_with("Pasted pasted-") && (n.ends_with(".png into web-app: its path is in the prompt") || n.contains("no agent session of web-app took the path")), "{n}");
        assert!(a.feats.dialog.is_none());

        // Refused, nothing sent, no dialog.
        let refused = |a: &mut App, bytes: &[u8]| {
            a.notice = None;
            a.pane_paste_image(0, bytes);
            assert!(a.feats.dialog.is_none() || a.feats.dialog.as_ref().is_some_and(|d| d.confirm.as_ref().is_none_or(|c| !c.title.starts_with("Upload"))), "no upload dialog");
            last(a)
        };
        assert!(refused(&mut a, b"not a picture at all").contains("not a PNG, JPEG or WebP picture"));
        let mut big = png.clone();
        big.resize((32 << 20) + 1, 0);
        assert!(refused(&mut a, &big).contains("more than 32 MB"));
        let wide = refused(&mut a, &crate::feat::canvas::model::mock_png(16_385, 1, 1));
        assert!(wide.contains("more than allowed") || wide.contains("could not be read"), "{wide}");
        a.panes[0].sandbox = None;
        assert!(refused(&mut a, &png).contains("shows no sandbox"));
        // A stopped sandbox: the error as text, nothing uploaded.
        a.panes[0].sandbox = Some("data-pipeline".into());
        let n = refused(&mut a, &png);
        assert!(n.contains("The picture was not pasted") && n.contains("not running"), "{n}");
        a.panes[0].sandbox = Some("web-app".into());
        // Under a modal or the core's dialog: nothing.
        a.open_modal("templates", J::Null);
        assert!(a.panes_covered());
        assert!(refused(&mut a, &png).contains("Close what is open first"));
        a.feats.modal = None;
        let f = App::feature_of("files").unwrap();
        a.open_dialog(f, "test", Some(Confirm::new("Something else?", feat::Call::post("/api/x", json!({}), "x"))), None);
        assert!(a.panes_covered());
        assert!(refused(&mut a, &png).contains("Close what is open first"));
        assert_eq!(a.feats.dialog.as_ref().and_then(|d| d.confirm.as_ref()).map(|c| c.title.as_str()), Some("Something else?"), "the dialog stays as it was");
        a.feats.dialog = None;
        // Jarvis's proposal held up: nothing.
        a.jarvis.shown = Some("p-high-1".into());
        assert!(refused(&mut a, &png).contains("Close what is open first"));
        a.jarvis.shown = None;

        // Files dragged onto the pane still go through their dialog.
        let dir = std::env::temp_dir().join(format!("sbxw-paste-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let brief = dir.join("brief.md");
        std::fs::write(&brief, b"# Brief").unwrap();
        a.pane_drop(0, std::slice::from_ref(&brief));
        let c = a.feats.dialog.as_ref().and_then(|d| d.confirm.clone()).expect("a drop is asked");
        assert_eq!(c.title, "Upload brief.md into web-app?");
        assert!(c.dont_ask.is_some(), "with its own box");
        a.feats.dialog = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropped_files_skip_their_dialog_only_from_the_drop_itself_once_chosen() {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/files/standin.json");
        let mut a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        a.drain(Some(Duration::from_secs(3)), true);
        if a.panes.is_empty() {
            let id = a.fresh();
            a.panes.push(super::super::Pane::empty(id));
        }
        a.panes[0].sandbox = Some("web-app".into());
        let f = App::feature_of("files").unwrap();
        let last = |a: &App| a.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("sbxw-drop-core-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let brief = dir.join("brief.md");
        std::fs::write(&brief, b"# Brief").unwrap();
        assert!(!a.drops_skip_dialog() && a.screen_data()["app"]["ask_dropped_uploads"] == true);

        // First drop: the dialog, its box unticked; confirmed unticked, it keeps asking.
        a.pane_drop(0, std::slice::from_ref(&brief));
        let c = a.feats.dialog.as_ref().and_then(|d| d.confirm.clone()).expect("the dialog");
        assert_eq!(c.dont_ask.as_deref(), Some("Do not ask again for files I drop"));
        assert_eq!(c.call.path, "core:uploads");
        a.confirm_click();
        a.drain(Some(Duration::from_secs(3)), true);
        assert!(!a.drops_skip_dialog(), "unticked: still asked");
        a.feats.dialog = None;
        // Ticked and confirmed: kept.
        a.pane_drop(0, std::slice::from_ref(&brief));
        assert!(a.feats.dialog.is_some());
        a.toggle_confirm_dont_ask();
        a.confirm_click();
        a.drain(Some(Duration::from_secs(3)), true);
        assert!(a.drops_skip_dialog());
        assert_eq!(a.screen_data()["app"]["ask_dropped_uploads"], false);
        a.feats.dialog = None;

        // A plain drop now: no dialog, a notice, and it is uploaded.
        a.pane_drop(0, std::slice::from_ref(&brief));
        assert!(a.feats.dialog.is_none(), "no dialog for a plain drop");
        assert!(last(&a).starts_with("Uploading brief.md to web-app"), "{}", last(&a));
        a.drain(Some(Duration::from_secs(3)), true);
        assert!(last(&a).contains("Uploaded brief.md to web-app") || last(&a).contains("typed"), "{}", last(&a));
        assert!(a.feats.drop_grant.is_none(), "the grant ends with the drop");

        // The same batch from anything but the drop: refused, chosen or not.
        crate::files::hand_in(std::slice::from_ref(&brief));
        let batch = feat::core_call("uploads", json!({ "sandbox": "web-app", "items": [{ "route": "/api/sandboxes/web-app/upload?name=brief.md", "file": brief, "tag": "upload-1" }] }), "upload", "drop-x");
        assert_eq!(a.feature_call(f, batch.clone(), false), 0);
        assert!(last(&a).contains("runs only from the app's own dialog"), "{}", last(&a));
        // ... and a screen's intent asking for one gets the dialog, as ever.
        a.run_feature_intent("files", Intent::Feature(Asked { name: "files_upload_dropped", args: Map::new() }));
        assert!(a.feats.dialog.is_none() && !last(&a).starts_with("Uploading"), "nothing waiting: nothing sent");

        // A guardrail asks all the same, and says why.
        let env = dir.join(".env");
        std::fs::write(&env, b"KEY=x").unwrap();
        a.pane_drop(0, std::slice::from_ref(&env));
        let c = a.feats.dialog.as_ref().and_then(|d| d.confirm.clone()).expect("asked");
        assert!(c.lines.iter().any(|l| l.contains("Asked even though you chose not to be asked") && l.contains(".env")), "{:?}", c.lines);
        assert!(c.dont_ask.is_none());
        a.cancel_click();

        // Nothing but the box sets it: not a Remember, not a dialog of another call.
        a.store.set_in(UPLOADS_KEY, SKIP_DROP_DIALOG, J::Null);
        a.feature_actions(f, "files", vec![Action::Remember { key: SKIP_DROP_DIALOG.into(), value: J::Bool(true) }]);
        assert!(!a.drops_skip_dialog());
        let other = Confirm::new("x", feat::core_call("upload", json!({ "route": "/api/sandboxes/web-app/upload?name=brief.md", "file": brief, "tag": "u" }), "u", "u")).dont_ask("Do not ask again for files I drop");
        a.record_dont_ask(f, &other, &other.call, true);
        assert!(!a.drops_skip_dialog(), "only a batch of dropped files");
        let net = App::feature_of("network").unwrap();
        a.record_dont_ask(net, &Confirm::new("x", batch.clone()).dont_ask("x"), &batch, true);
        assert!(!a.drops_skip_dialog(), "only the files feature's dialog");

        // Setup turns the asking back on.
        a.store.set_in(UPLOADS_KEY, SKIP_DROP_DIALOG, J::Bool(true));
        a.run_feature_intent("setup", Intent::Feature(Asked { name: "files_upload_ask_again", args: Map::new() }));
        assert!(!a.drops_skip_dialog(), "{}", last(&a));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The core's file operations keep their rule whatever a feature asks:
    /// open and upload only from the core's dialog, a download that picks
    /// its place or opens likewise; dialogs and clipboard only from a press.
    #[test]
    fn file_operations_and_dialogs_keep_the_cores_rules() {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/network/basic.json");
        let mut a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        a.drain(Some(Duration::from_secs(3)), true);
        let f = App::feature_of("network").unwrap();
        let last = |a: &App| a.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        for (op, body) in [("open", json!({ "path": "/etc/passwd" })), ("upload", json!({ "route": "/api/sandboxes/web-app/upload?name=x", "file": "/etc/passwd", "tag": "u" }))] {
            assert_eq!(a.feature_call(f, feat::core_call(op, body, op, ""), false), 0, "{op}");
            assert!(last(&a).contains("runs only from the app's own dialog"), "{op}: {}", last(&a));
        }
        let dl = |to, after| feat::Download { get: "/api/x".into(), name: "../r.md".into(), to, after, tag: "t".into() };
        a.feature_actions(f, "network", vec![Action::Download(dl(feat::Dest::Ask, feat::After::Nothing))]);
        assert!(last(&a).contains("refused"), "{}", last(&a));
        a.feature_actions(f, "network", vec![Action::Download(dl(feat::Dest::Downloads, feat::After::Open))]);
        assert!(last(&a).contains("refused"));
        assert!(dl(feat::Dest::Downloads, feat::After::Reveal).direct());
        // A save dialog, as the call of a confirmed dialog, waits for the window.
        let id = a.feature_call(f, dl(feat::Dest::Ask, feat::After::Nothing).call("save"), true);
        assert!(id > 0 && a.feats.asks.iter().any(|(_, k)| matches!(k, Ask::SaveAs { .. })));
        a.feats.asks.clear();
        // The open dialog and the clipboard: from a press only, never from the feature's own chain.
        a.feature_actions(f, "feature:network", vec![Action::PickFiles { title: "x".into(), extensions: vec![], multiple: false }, Action::ReadClipboard]);
        assert!(a.feats.asks.is_empty() && last(&a).contains("only from your own press"));
        a.feature_actions(f, "feature:network", vec![Action::Download(dl(feat::Dest::Downloads, feat::After::Nothing))]);
        assert!(last(&a).contains("only from your own press"), "{}", last(&a));
        a.feature_actions(f, "network", vec![Action::PickFiles { title: "x".into(), extensions: vec![], multiple: true }]);
        assert!(matches!(a.feats.asks.as_slice(), [(_, Ask::PickFiles { .. })]) && last(&a).contains("one file at a time"));
        // An upload of a path the person never handed in: refused by the core, even confirmed.
        let r = crate::files::upload(&crate::client::FixtureDaemon::new("t", Default::default()), "/api/sandboxes/web-app/upload", std::path::Path::new("/etc/hostname"), "text/plain", "u", None);
        assert!(r.unwrap_err().contains("not a file you handed in"));
        // A dialog keeps its call's tag for `on_dismiss`; a newer one replaces it.
        let c = |t: &str| Confirm::new("t", Call::post("/api/x", json!({}), "x").tag(t)).into_action();
        a.feature_actions(f, "network", vec![c("first")]);
        a.feature_actions(f, "network", vec![c("second")]);
        assert_eq!(a.feats.dialog.as_ref().map(|d| d.tag.as_str()), Some("second"));
        assert!(a.dismiss_dialog() && a.feats.dialog.is_none() && !a.dismiss_dialog());
    }

    #[test]
    fn an_approval_intent_only_ever_opens_the_core_dialog() {
        let call = Call::post("/api/x", json!({}), "x");
        let risk = Risk::Approval("Allow");
        // Straight to the daemon: refused.
        assert!(admit(risk, "allow", vec![Action::Call(call.clone())]).is_err());
        // A dialog plus a call beside it: refused.
        assert!(admit(risk, "allow", vec![Confirm::new("t", call.clone()).into_action(), Action::Call(call.clone())]).is_err());
        // An intent run on its behalf: refused (it could be anything).
        assert!(admit(risk, "allow", vec![Action::Intent { name: "x".into(), args: json!({}) }]).is_err());
        assert!(admit(risk, "allow", vec![]).is_err());
        assert!(admit(risk, "allow", vec![Confirm::new("t", call.clone()).into_action()]).is_ok());
        assert!(admit(Risk::Direct, "deny", vec![Action::Call(call)]).is_ok());
    }

    /// The rule end to end, through the app: an allow a screen emits opens
    /// the core's dialog and sends nothing; only Confirm there sends it.
    #[test]
    fn a_screen_emitted_allow_never_runs_without_the_core_dialog() {
        use crate::screen::Host;
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/network/basic.json");
        let mut a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        let raw = |a: &App| match &a.target {
            crate::client::Target::Fixture(f) => f.raw(),
            _ => unreachable!(),
        };
        let pending = |a: &App| raw(a)["approvals"]["approvals"].as_array().map(Vec::len).unwrap_or(0);
        a.drain(Some(Duration::from_secs(3)), true);
        assert_eq!(pending(&a), 1);
        // The screen asks to allow, three ways: the request, a blocked host, a typed rule.
        let ask = |a: &mut App, v: J| {
            let list = crate::intent::parse(&v).unwrap();
            a.intents("network", list);
            a.drain(Some(Duration::from_secs(3)), true);
        };
        ask(&mut a, json!({ "kind": "intent", "name": "approval_answer", "args": { "id": "network:abc", "option": "allow" } }));
        assert_eq!(pending(&a), 1, "nothing sent before the person's click");
        let d = a.feats.dialog.as_ref().expect("the core's dialog shows");
        assert!(d.confirm.as_ref().unwrap().lines.iter().any(|l| l == "Asks for: api.github.com:443"));
        let rules = |a: &App| raw(a)["policy"]["web-app"]["rules"]["rows"].as_array().map(Vec::len).unwrap_or(0);
        let before = rules(&a);
        a.cancel_click();
        ask(&mut a, json!({ "kind": "intent", "name": "network_allow", "args": { "sandbox": "web-app", "resources": "evil.com", "global": true } }));
        assert!(a.feats.dialog.as_ref().unwrap().confirm.as_ref().unwrap().danger);
        assert_eq!(rules(&a), before, "a global allow waits for the dialog");
        a.cancel_click();
        assert_eq!((rules(&a), pending(&a)), (before, 1), "cancel sends nothing");
        // Only the click on Confirm answers.
        ask(&mut a, json!({ "kind": "intent", "name": "approval_answer", "args": { "id": "network:abc", "option": "allow" } }));
        a.confirm_click();
        a.drain(Some(Duration::from_secs(3)), true);
        assert_eq!(pending(&a), 0);
        assert!(a.feats.dialog.is_none(), "closed once answered");
    }

    #[test]
    fn core_only_fields_go_out_only_after_a_confirm() {
        const F: Feature = Feature { name: "t", core_only: &["approved"], ..Feature::EMPTY };
        let sneaky = Call::post("/api/sandboxes/create", json!({ "name": "x", "approved": true }), "create x");
        assert!(core_only_check(&F, &sneaky, false).is_err(), "a feature (or a screen's args copied into the body) cannot send it");
        assert!(core_only_check(&F, &Call::post("/api/sandboxes/create", json!({ "name": "x" }), "create x"), false).is_ok());
        // On Confirm the core adds it itself; the feature cannot preset it.
        let c = Confirm::new("Create x?", Call::post("/api/sandboxes/create", json!({ "name": "x" }), "create x")).grant("approved");
        let mut body = c.call.body.clone();
        for g in &c.grants {
            feat::put_at(&mut body, &g.field, g.value()).unwrap();
        }
        assert_eq!(body["approved"], true);
        // Lines: what the dialog lists is exactly what is sent.
        let lines = vec!["network: allow api.github.com".to_string(), "mount: ~/data (read only)".to_string()];
        let c = Confirm::new("Create x?", Call::post("/api/sandboxes/create", json!({ "name": "x" }), "create x")).grant_lines("approved", lines.clone());
        let shown = approval::granted_lines(&c);
        assert_eq!(shown, lines);
        let mut body = c.call.body.clone();
        for g in &c.grants {
            feat::put_at(&mut body, &g.field, g.value()).unwrap();
        }
        assert_eq!(body["approved"], json!(shown));
        let preset = Confirm::new("t", sneaky.clone()).grant("approved");
        let mut b2 = preset.call.body.clone();
        assert!(feat::put_at(&mut b2, "approved", J::Bool(true)).is_err());
    }

    /// A Confirm whose call has its own progress (`Confirm::own_progress`,
    /// the create confirmation's) closes on the press, once, and the job
    /// runs from then; a call that could not go out fails the job with the
    /// dialog's words. Any other Confirm stays open, busy, until its answer.
    #[test]
    fn a_confirm_with_its_own_progress_closes_on_the_press() {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/files/standin.json");
        let mut a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        a.drain(Some(Duration::from_secs(3)), true);
        let create = |a: &mut App, name: &'static str, args: J| {
            a.run_feature_intent("create", Intent::Feature(Asked { name, args: match args { J::Object(m) => m, _ => Map::new() } }));
            a.drain(Some(Duration::from_secs(3)), true);
        };
        let ask = |a: &mut App, name: &str| {
            a.feats.dialog = None;
            create(a, "create_open", json!({ "dialog": "workspace" }));
            create(a, "create_browse", json!({ "path": "/home/you/dev/shop" }));
            create(a, "create_repo", json!({ "action": "toggle", "path": "/home/you/dev/shop/backend" }));
            create(a, "create_repo", json!({ "action": "toggle", "path": "/home/you/dev/shop/frontend" }));
            create(a, "create_set", json!({ "field": "name", "value": name }));
            create(a, "create_submit", json!({}));
        };
        let job = |a: &App, name: &str| a.feats.data[crate::feat::create::KEY]["jobs"].as_array().and_then(|j| j.iter().find(|j| j["sandbox"] == name).cloned()).unwrap_or_default();

        ask(&mut a, "shop");
        let c = a.feats.dialog.as_ref().and_then(|d| d.confirm.clone()).expect("Create shop?");
        assert!(c.title == "Create shop?" && c.own_progress, "{}", c.title);
        assert_eq!(job(&a, "shop")["state"], "asking");
        a.confirm_click();
        assert!(a.feats.dialog.is_none(), "closed on the press, before the answer");
        assert_eq!(job(&a, "shop")["state"], "running", "no gap waiting for the answer");
        a.confirm_click();
        assert!(a.feats.dialog.is_none(), "a second press finds nothing to send");

        // Not sent (no link): closed all the same, the job failed with the dialog's words.
        ask(&mut a, "docs");
        assert!(a.feats.dialog.as_ref().is_some_and(|d| d.title == "Create docs?"));
        let link = a.link.take();
        a.confirm_click();
        a.link = link;
        assert!(a.feats.dialog.is_none());
        let j = job(&a, "docs");
        assert_eq!((j["state"].as_str(), j["can_retry"].as_bool()), (Some("failed"), Some(true)), "{j}");
        assert_eq!(j["error"].as_str(), Some(format!("Not connected: {}", a.connection.text).as_str()), "{j}");

        // Any other Confirm: open and busy until its call answers.
        let f = App::feature_of("create").unwrap();
        a.feature_actions(f, "create", vec![Confirm::new("Something else?", Call::post("/api/x", json!({}), "x")).into_action()]);
        a.confirm_click();
        assert!(a.feats.dialog.as_ref().is_some_and(|d| d.running.is_some() && d.state((800.0, 600.0), 0.0).busy), "stays, busy");
    }

    /// The app with a live terminal in pane 1 and the fixture screen of the
    /// selection menu (`fixtures/selection/menu.luau`) as Help's.
    fn selection_window() -> (rune::Runtime<App>, std::sync::mpsc::Receiver<crate::client::TermInput>) {
        let fixture = format!("{}/fixtures/shell/two-panes.json", env!("CARGO_MANIFEST_DIR"));
        let mut a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        let (ev_tx, ev_rx) = std::sync::mpsc::channel();
        std::mem::forget(ev_tx);
        let (in_tx, in_rx) = std::sync::mpsc::channel();
        let mut t = crate::terminal::TerminalState::new(crate::client::TerminalConn { events: ev_rx, input: in_tx });
        t.resize(40, 5);
        t.id = "1".into();
        a.panes[0].sandbox = Some("web-app".into());
        a.panes[0].term = Some(t);
        a.focused = 0;
        let help = a.screens.iter_mut().find(|s| s.name == "help").expect("Help's screen");
        help.load_file(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/selection/menu.luau").into());
        assert!(help.error.is_none(), "{:?}", help.error);
        let mut rt = rune::Runtime::new(a, super::super::view, (1280.0, 800.0), rune::Env::new(true, 1.0));
        rt.on_key = Some(|s: &mut App, ev: &rune::KeyEvent, tx: &mut rune::Tx| s.on_key(ev, tx));
        rt.set_system_reduced_motion(true);
        rt.frame(0.0);
        (rt, in_rx)
    }

    fn frames(rt: &mut rune::Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(0.016);
        }
    }

    fn chord() -> rune::KeyEvent {
        let mac = cfg!(target_os = "macos");
        rune::KeyEvent { key: rune::Key::Command('R'), mods: rune::Mods { cmd: true, logo: mac, ctrl: !mac, shift: true, alt: false } }
    }

    fn typed(rx: &std::sync::mpsc::Receiver<crate::client::TermInput>) -> Vec<u8> {
        let mut out = vec![];
        while let Ok(i) = rx.try_recv() {
            if let crate::client::TermInput::Bytes(b) = i {
                out.extend(b);
            }
        }
        out
    }

    /// The selection menu in the app, in a modal: Escape closes the menu and
    /// leaves the modal; the selection chord (Cmd+Shift+R, Ctrl+Shift+R off
    /// the Mac) opens it with its first item focused and Enter picks it;
    /// with no selection the chord opens nothing. With a terminal's grid
    /// focused the chord reaches the terminal as it did, selection or not.
    #[test]
    fn the_selection_menu_takes_escape_and_its_chord_and_leaves_a_terminal_its_keys() {
        assert!(crate::screen::selection_menu_chord(&chord()));
        let (mut rt, input) = selection_window();
        // The terminal's answer to the chord, before any selection exists.
        let (x, y) = rt.find("grid-1").expect("the terminal");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(&mut rt, 2);
        let _ = typed(&input);
        rt.key(chord());
        frames(&mut rt, 2);
        let before = typed(&input);
        // In Help's modal: a selection opens the menu; Escape closes it only.
        rt.update(|s, _| s.open_modal("help", J::Null));
        frames(&mut rt, 3);
        rt.update(|_, tx| tx.select_text("t1", 6..10));
        frames(&mut rt, 3);
        assert!(rt.find("doc-selmenu").is_some(), "the menu over the selection");
        rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
        frames(&mut rt, 3);
        assert!(rt.find("doc-selmenu").is_none(), "Escape closes the menu");
        assert!(rt.state.feats.modal.is_some(), "and only the menu");
        assert_eq!(rt.selected_text().as_deref(), Some("beta"), "the selection stays");
        // The chord opens it again, its first item focused; the arrows move
        // along it and Enter picks the item they show.
        rt.key(chord());
        frames(&mut rt, 3);
        assert!(rt.find("doc-selmenu").is_some(), "the chord opens the menu");
        let focused = |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
        assert_eq!(focused(&rt).as_deref(), Some("doc-selmenu-comment"), "its first item has the keyboard");
        // The first arrow shows the highlight where it is, the next moves it.
        for _ in 0..2 {
            rt.key(rune::KeyEvent { key: rune::Key::Down, mods: rune::Mods::default() });
            frames(&mut rt, 2);
        }
        assert_eq!(focused(&rt).as_deref(), Some("doc-selmenu-remove"));
        assert_eq!(rt.selected_text().as_deref(), Some("beta"), "the keys in the menu leave the selection");
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
        frames(&mut rt, 3);
        let got = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("got")).and_then(|e| e.text);
        assert_eq!(got.as_deref(), Some("remove t1:6-10=beta"));
        assert!(rt.find("doc-selmenu").is_none() && rt.state.feats.modal.is_some(), "the pick closes the menu, not the modal");
        // No selection: the chord opens nothing.
        rt.update(|_, tx| tx.clear_text_selection());
        frames(&mut rt, 3);
        rt.key(chord());
        frames(&mut rt, 3);
        assert!(rt.find("doc-selmenu").is_none());
        assert!(typed(&input).is_empty(), "nothing reached the terminal under the modal");
        // The modal closed, a selection still held by Help's screen, the grid focused:
        // the chord is the terminal's, as before.
        rt.update(|s, _| s.feats.modal = None);
        frames(&mut rt, 2);
        rt.update(|s, _| {
            let help = s.screens.iter_mut().find(|x| x.name == "help").unwrap();
            help.ui.selection = Some(crate::screen::Selected { group: "doc".into(), texts: vec![], dragging: false, open: false, by_key: false });
        });
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(&mut rt, 2);
        let _ = typed(&input);
        rt.key(chord());
        frames(&mut rt, 2);
        assert_eq!(typed(&input), before, "the chord reached the terminal as before");
        assert!(rt.state.screens.iter().find(|x| x.name == "help").and_then(|x| x.ui.selection.as_ref()).is_some_and(|x| !x.open), "no menu opened");
        // A modal whose field has the keyboard (the modal gives it its
        // first field as it opens): a drag of the pointer on the box's text
        // selects it and opens the menu, the first drag. A press in the
        // field still takes the keyboard, as before.
        rt.update(|s, _| {
            let help = s.screens.iter_mut().find(|x| x.name == "help").unwrap();
            help.load_file(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/selection/menu-field.luau").into());
            assert!(help.error.is_none(), "{:?}", help.error);
            s.open_modal("help", J::Null);
        });
        frames(&mut rt, 4);
        let focused = |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
        assert_eq!(focused(&rt).as_deref(), Some("field"), "the field has the keyboard");
        let (r, _) = rt.presented("t1").expect("the box's first text");
        let (x0, y0) = (r[0] + 1.0, r[1] + r[3] / 2.0);
        rt.pointer_down(x0, y0);
        for i in 1..=8 {
            rt.pointer_move(x0 + 8.0 * i as f32, y0);
            rt.frame(0.016);
        }
        rt.pointer_up(x0 + 64.0, y0);
        frames(&mut rt, 3);
        assert!(rt.selected_text().is_some_and(|t| t.starts_with("alpha")), "the drag selected: {:?}", rt.selected_text());
        assert!(rt.find("doc-selmenu").is_some(), "and its menu opened");
        rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
        frames(&mut rt, 3);
        let (fx, fy) = rt.find("field").expect("the field");
        rt.pointer_down(fx, fy);
        rt.pointer_up(fx, fy);
        frames(&mut rt, 2);
        assert_eq!(focused(&rt).as_deref(), Some("field"), "a press in the field still focuses it");
    }

    /// `Slot::Modal { width: MODAL_FILL }`: the card fills the window less
    /// its margins, as tall as the room under the top bar (no 720 pt cap),
    /// and follows the window as it is resized; an ordinary modal keeps its
    /// width and its 720 pt cap.
    #[test]
    fn a_filling_modal_follows_the_window_and_an_ordinary_one_is_unchanged() {
        thread_local! { static WIDTH: std::cell::Cell<(f32, bool)> = const { std::cell::Cell::new((0.0, true)) }; }
        fn v(s: &App, _: &mut rune::Cx<App>) -> El {
            col().w_full().h_full().on_layout(|s: &mut App, r: [f32; 4]| s.window = (r[2], r[3])).child(s.modal_view(el().key("fill-body").w_full().h(40.0), vec![], WIDTH.with(|w| w.get().0), false, WIDTH.with(|w| w.get().1)))
        }
        let fixture = format!("{}/fixtures/shell/two-panes.json", env!("CARGO_MANIFEST_DIR"));
        let a = App::new(super::super::Args { fixture: Some(fixture.into()), ..Default::default() });
        let top = layout::GUTTER * 2.0 + layout::TOP_BAR_H + 16.0;
        WIDTH.with(|w| w.set((feat::MODAL_FILL, true)));
        let mut rt = rune::Runtime::new(a, v, (1280.0, 800.0), rune::Env::new(true, 1.0));
        rt.set_system_reduced_motion(true);
        let card = |rt: &mut rune::Runtime<App>| {
            for _ in 0..4 {
                rt.frame(0.016);
            }
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some("modal")).map(|e| e.rect).expect("the card")
        };
        for (w, h) in [(1280.0f32, 800.0f32), (1800.0, 1200.0), (900.0, 600.0)] {
            rt.set_viewport((w, h), 1.0);
            let r = card(&mut rt);
            let want = [FILL_MARGIN, top, w - 2.0 * FILL_MARGIN, h - top - 24.0];
            assert!(r.iter().zip(want).all(|(a, b)| (a - b).abs() < 1.0), "{w}x{h}: {r:?}, want {want:?}");
        }
        // A window narrower than the least width plus margins: the least
        // width (560), then the window less 16 pt each side.
        rt.set_viewport((600.0, 480.0), 1.0);
        let r = card(&mut rt);
        assert!((r[0] - 20.0).abs() < 1.0 && (r[2] - FILL_MIN_W).abs() < 1.0, "{r:?}");
        rt.set_viewport((500.0, 480.0), 1.0);
        let r = card(&mut rt);
        assert!((r[0] - 16.0).abs() < 1.0 && (r[2] - 468.0).abs() < 1.0, "{r:?}");
        // An ordinary modal: its width, centred, its height capped at 720
        // (a screen not sized by its content), or its content's.
        WIDTH.with(|w| w.set((620.0, false)));
        rt.set_viewport((1800.0, 1200.0), 1.0);
        rt.update(|_, _| {});
        let r = card(&mut rt);
        assert!((r[2] - 620.0).abs() < 1.0 && (r[0] - 590.0).abs() < 1.0 && (r[3] - 720.0).abs() < 1.0, "{r:?}");
        WIDTH.with(|w| w.set((620.0, true)));
        rt.update(|_, _| {});
        let r = card(&mut rt);
        assert!((r[2] - 620.0).abs() < 1.0 && r[3] < 200.0, "sized by its content: {r:?}");
    }
}
