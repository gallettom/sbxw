//! Sessions (the feature `monitor`; the name code, tests and the state
//! file use): every agent session of every sandbox in one view, who needs
//! the person first, the selected one's conversation as the terminal shows
//! it (its prompts, steps and replies, then the question it waits on), and
//! a composer to answer it. A base view of the pane area, the top bar's
//! GUI (SESSIONS.md and MONITOR.md in the artifacts have the design).
//!
//! * **Data.** The hook reports of `GET /api/sessions` (`data.sessions`,
//!   the threads feature's key) to start from when the view opens, then
//!   each `session` event, which changes one card ([`model::Model::upsert`]).
//!   The selected session's conversation is read from the daemon's history
//!   ([`conv`]): only that session, only while the view is drawn; the
//!   `history` nudge reads its newest page again; another selected or the
//!   view left deletes its subscription.
//! * **Answering.** An option press is the relay's `agent_pick` (the
//!   Requests panel's path, the same picks), only for a session the daemon
//!   can answer. Words alone are `monitor_say`, of risk Press: the core
//!   runs it only from the person's own Send press or Enter in the composer
//!   (never a feature's chain, an input's per-keystroke action, a notice, a
//!   shortcut, the palette), then they are masked and typed in at once
//!   (`POST /api/chat/push`), with no dialog (the person's decision). Words
//!   with files are `monitor_send`, of risk Approval like `follow_send`:
//!   masked, then the core's dialog shows the words, each file and the
//!   session, and only Send there uploads them and types the words in.
//! * **The gate.** Nothing is sent while anything sits over the panes and
//!   the overlay (`data.app.covered`: the core's dialog, a modal, Jarvis's
//!   proposal, the palette) or while a Jarvis proposal waits: checked here,
//!   whatever the screen draws.
//! * **Read only.** A session whose sandbox row lists `session_input` in
//!   `unsupported` (a Codex session of an older daemon) takes no typed words
//!   from sbxw: no composer and no option button are drawn, and
//!   [`reachable`] and `monitor_pick` refuse whatever asks
//!   ([`model::read_only`]).
//! * **Words only.** A session whose row lists `session_files` (a Codex
//!   session) takes the person's words and no file: Attach is not drawn, and
//!   `monitor_attach`, a dropped file, a pasted picture and a send with files
//!   are refused with the row's sentence ([`no_files`]). A session that
//!   reports its turns has no question: `monitor_pick` refuses it. A row
//!   that lists `session_commands` has no skills to complete from: no list,
//!   no word of one, `monitor_commands` refused ([`model::no_commands`]).
//! * **Agent text is data.** Prompts, replies, steps, questions and options
//!   are drawn as text; an option's act is its index, never its words; a
//!   conversation row's only act is its own fold, by its id.
//! * **Pictures sent.** The person's own prompts that name a picture sbxw
//!   uploaded show it small ([`pics`]): only those paths, only in their
//!   prompts, read once each through the Files view's route, forgotten with
//!   the session.

pub mod attach;
pub mod cmds;
pub mod conv;
pub mod model;
pub mod pics;
#[cfg(test)]
mod tests;

use super::{core_call, Action, Asked, Call, Confirm, Ctx, Feature, Incoming, Prepare, ScreenDecl, Shortcut, Slot};
use attach::{Att, Job, Payload, Waiting};
use crate::intent::{Arg, Risk, Spec};
use model::{Group, Model};
use serde_json::{json, Map, Value as J};

pub const SCREEN: &str = "monitor";
/// `data.monitor`: what the screen draws.
pub const KEY: &str = "monitor";
/// The dialog of a sent picture opened large ([`pics::Pics::zoom_open`]).
pub const PICTURE: &str = "monitor-picture";
/// `data.monitor_picture`: what that dialog draws.
pub const PICTURE_UI: &str = "monitor_picture";
/// That dialog's source: the screen it shares with the Kanban, told it is
/// the Monitor's.
/// `data.monitor_side`: what the Sandboxes sidebar draws of Sessions while
/// it is their list ([`model::Model::side`]).
pub const SIDE: &str = "monitor_side";
/// The least width of the pane area, in points, for the conversation alone
/// beside the sidebar (GUI with the sidebar shown): under it, Sessions keeps
/// its own list (`screens/monitor.luau` `ALONE_MIN`, the same number).
pub const ALONE_MIN: f64 = 440.0;
pub const PICTURE_SRC: &str = concat!("local FEAT = \"monitor\"\n", include_str!("../../../screens/picture.luau"));

/// `escape` only reaches it while `monitor_ui.popup` is true (the core's
/// popup rule); the Monitor sets none yet, so it does nothing. The picture
/// dialog's Escape is the core's own (a modal closes first, telling no
/// feature): its picture is forgotten at the feature's next call ([`lapse`]).
const KEYS: &[&str] = &["up", "down", "enter", "type", "escape"];

pub const FEATURE: Feature = Feature {
    name: "monitor",
    events: &["session", "history"],
    screens: &[
        ScreenDecl { name: SCREEN, src: include_str!("../../../screens/monitor.luau"), slot: Slot::Base { title: "Sessions", icon: "inbox", open: "monitor_open" } },
        ScreenDecl { name: PICTURE, src: PICTURE_SRC, slot: Slot::Modal { width: 1080.0, light_dismiss: false } },
    ],
    shortcuts: &[Shortcut { key: 'i', intent: "monitor_toggle", args: "{}", help: "Switch between GUI and TUI" }],
    intents: INTENTS,
    act,
    on_event: Some(on_event),
    on_answer: Some(on_answer),
    on_files: Some(on_files),
    on_dismiss: Some(on_dismiss),
    on_bytes: Some(on_bytes),
    standin: Some(standin),
    ..Feature::EMPTY
};

use crate::intent::direct as d;

pub const INTENTS: &[Spec] = &[
    d("monitor_open", &[], "Makes Sessions the base view of the pane area (instead of the terminals): every session, who needs you first, read again from the daemon's list. An overlay over it closes."),
    d("monitor_toggle", &[], "Switches the pane area between the Terminals and Sessions."),
    d("monitor_select", &[("key", Arg::Str, false), ("sandbox", Arg::Str, false)], "Shows that session (a row's `key`) in the middle; with `sandbox` instead, that sandbox's most urgent session (the sidebar's row in GUI mode). View state only."),
    d("monitor_refresh", &[], "Draws Sessions again from what the app knows (the core runs it when Leads only changes). View state only."),
    d("monitor_expand", &[("key", Arg::Str, true), ("id", Arg::Str, true)], "Unfolds or folds again one row of the shown session's conversation (a group of steps, a step's result, a long message). View state only."),
    d("monitor_earlier", &[("key", Arg::Str, true)], "Shows earlier parts of the shown session's conversation (reads the older page when needed)."),
    d("monitor_retry", &[("key", Arg::Str, true)], "Reads the shown session's conversation again after a failed read."),
    d("monitor_key", &[("key", Arg::OneOf(KEYS), true), ("text", Arg::Text, false)], "The view's keys while none of its rows has the keyboard: Up and Down move the selection, Enter puts the keyboard on the list, N goes to the next session that needs you (rows: Up and Down move along them, Enter shows one)."),
    d("monitor_next", &[], "Selects the next session that needs you (round)."),
    d("monitor_more", &[], "Shows the next sessions of a long list."),
    d("monitor_terminal", &[("key", Arg::Str, true)], "Opens that session's terminal (the pane that shows it, else a spare one); the view closes."),
    d("monitor_commits", &[("key", Arg::Str, true)], "The Commits view on that session's sandbox, on its thread's branch."),
    d("monitor_files", &[("key", Arg::Str, true)], "The file explorer on that session's sandbox, at its thread's worktree."),
    d("monitor_worktrees", &[("key", Arg::Str, true)], "The Worktrees view, filtered to that session's thread (or sandbox)."),
    d(
        "monitor_pick",
        &[("key", Arg::Str, true), ("step", Arg::Int(1, 16), true), ("option", Arg::Int(1, 32), true)],
        "Picks option `option` of question `step` the session waits on: the relay's `agent_pick` (the Requests panel's path). Refused while anything covers the view or a Jarvis proposal waits.",
    ),
    d("monitor_attach", &[("key", Arg::Str, true)], "The system's file dialog, to attach a file to what you write to that session (the one shown). The file waits as a chip under the box until Send; files dropped on Sessions or a picture pasted there are attached the same way. Refused while the composer is, and for a session whose sandbox takes no files (its row's `session_files`)."),
    d("monitor_commands", &[("key", Arg::Str, true)], "Reads the skills and slash commands of that session's sandbox for the composer's completion list (once per sandbox; a stopped sandbox is not started). View state only: nothing is sent. Refused for a sandbox whose agent has none (its row's `session_commands`)."),
    d("monitor_picture", &[("key", Arg::Str, true)], "Opens a picture the person sent, large, in a dialog over the window: `key` is the key of its preview under their prompt in the session shown (the path is the one Sessions found in that prompt). Read again from the sandbox; refused while anything covers the view or a Jarvis proposal waits."),
    d("monitor_picture_close", &[], "Closes the picture dialog; the large picture is forgotten."),
    d("monitor_attach_remove", &[("key", Arg::Str, true), ("id", Arg::Int(1, 1_000_000_000), true)], "Removes attached file `id` from that session's waiting files."),
    Spec {
        name: "monitor_say",
        risk: Risk::Press,
        args: &[("key", Arg::Str, true), ("text", Arg::Str, true)],
        doc: "Words alone for the session shown, sent at once: only from the person's own Send press or Enter in its composer (the core refuses any other origin). Masked, then typed into the session as one message. Refused with files attached (Send's dialog takes those), while the session waits on a menu, while anything covers the view or a Jarvis proposal waits.",
    },
    Spec {
        name: "monitor_send",
        risk: Risk::Approval("Send words to a sandbox's agent"),
        args: &[("key", Arg::Str, true), ("text", Arg::Str, false)],
        doc: "Words for that session's agent, with the files attached to it: masked, then ONE core dialog shows the words in full, each file (local path, size), the total and the session; Send there uploads the files one after the other, then types the words followed by the files' paths in the sandbox into the session as one message. A failed upload sends nothing. Refused while the session waits on a menu, while anything covers the view or a Jarvis proposal waits.",
    },
];

crate::feat::relay::per_thread!(STATE, Model);

/// The Sessions conversations in memory (the memory report,
/// shell/memory.rs): their items and built rows sized by `size`, how many
/// logs and how many items.
pub fn conv_mem(size: &dyn Fn(&serde_json::Value) -> u64) -> (u64, usize, usize) {
    let m = STATE().lock().unwrap_or_else(|e| e.into_inner());
    let logs = &m.conv.logs;
    let bytes = logs.values().map(|h| h.items.values().map(size).sum::<u64>() + h.built.as_ref().map_or(0, |b| size(&b.2))).sum();
    (bytes, logs.len(), logs.values().map(|h| h.items.len()).sum())
}

use crate::feat::now_ms as wall_ms;

/// `data.monitor` as the model stands.
pub fn view_action(m: &mut Model, cx: &Ctx) -> Action {
    let now = model::now_for(m, wall_ms());
    let mut v = m.view(now, &cx.data["app"]["panes"]);
    // The shown session's conversation, as far as it was read.
    if let Some(k) = v["detail"]["key"].as_str().map(str::to_string) {
        v["detail"]["conv"] = conv_view(m, &k, now);
    }
    // The shown session's attached files, as chips, and whether a send of them runs.
    if let Some(k) = v["detail"]["key"].as_str().map(str::to_string) {
        let sending = m.jobs.values().any(|j| j.key == k && j.sent);
        let files = m.att.get(&k).map(Vec::as_slice).unwrap_or(&[]);
        v["detail"]["files"] = attach::chips(files, &cx.data["app"]["uploads"], sending);
        v["detail"]["sending"] = sending.into();
        v["detail"]["attach_max"] = (files.len() >= attach::MAX).into();
        let sb = m.cards.get(&k).and_then(|c| c.info["sandbox"].as_str()).unwrap_or("").to_string();
        // An agent with no skills and commands of sbxw's (its row says so):
        // no list, and the composer does not speak of one.
        let no_commands = model::no_commands(cx.sandbox(&sb));
        v["detail"]["commands"] = if no_commands { J::Null } else { cmds::view(m.cmds.as_ref(), &sb) };
        if no_commands {
            v["detail"]["compose"]["no_commands"] = true.into();
        }
        // A sandbox whose agent takes no typed words from sbxw (its row's
        // `unsupported` lists `session_input`, or its report says so): read only. No composer and no
        // option to press are drawn, one quiet line says why.
        if let Some(why) = m.cards.get(&k).and_then(|c| model::read_only(cx.sandbox(&sb), &c.info)) {
            let target = v["detail"]["compose"]["target"].clone();
            v["detail"]["compose"] = json!({ "can": false, "read_only": true, "why": format!("Read only. {why}."), "target": target });
            v["detail"]["commands"] = J::Null;
            if v["detail"]["question"].is_object() {
                v["detail"]["question"]["answerable"] = false.into();
            }
        } else if let Some(why) = m.cards.get(&k).and_then(|c| model::no_files(cx.sandbox(&sb), &c.info)) {
            // Words only (its row's `session_files`): Attach is not drawn.
            v["detail"]["compose"]["no_files"] = why.into();
        }
    }
    // The sidebar's part (it is the list in GUI mode), handed over only when it changed.
    let side = m.side(now);
    if side != m.side_last {
        m.side_last = side.clone();
        m.side_due = Some(side);
    }
    Action::Set { key: KEY.into(), value: v }
}

/// The sidebar's part of the view, when a view built since changed it.
fn side_due(m: &mut Model) -> Option<Action> {
    m.side_due.take().map(|value| Action::Set { key: SIDE.into(), value })
}

/// GUI with the sidebar shown and room for the conversation beside it: the
/// sidebar is the list of sessions and Sessions draws no list of its own.
pub fn alone(cx: &Ctx) -> bool {
    let app = &cx.data["app"];
    app["sidebar"]["shown"] == true && app["overlay"]["w"].as_f64().unwrap_or(1000.0) >= ALONE_MIN
}

/// Where the keyboard goes for the session shown: its row in Sessions'
/// list, or, while the sidebar is the list ([`alone`]), the sidebar's line
/// that stands for it (its session line, else its sandbox's row).
fn focus_of(m: &Model, cx: &Ctx) -> Option<Action> {
    let k = m.selected()?;
    if !alone(cx) {
        return Some(Action::Focus(format!("monitor-row-{k}")));
    }
    let c = m.cards.get(&k)?;
    let sb = c.info["sandbox"].as_str().unwrap_or("");
    let side = m.side(0);
    let id = side["shown"]["id"].as_str().unwrap_or("");
    let rows = cx.data["app"]["extras"]["rows"][sb].as_array().cloned().unwrap_or_default();
    Some(Action::Focus(if rows.iter().any(|r| r["id"] == id) {
        format!("extra-row-{sb}-{id}")
    } else if id == k {
        format!("side-line-{k}")
    } else {
        format!("row-{sb}")
    }))
}

/// Drawn, or the base view under an overlay: its view is kept current
/// (a `Set` renders only screens that are drawn).
fn shown(cx: &Ctx) -> bool {
    cx.data["app"]["overlay"]["screen"] == SCREEN || cx.data["app"]["base"] == SCREEN
}

/// Why nothing may be sent now, or `None`: something over the panes and the
/// overlay (`data.app.covered`), or a Jarvis proposal waiting for the person.
pub fn held(cx: &Ctx) -> Option<String> {
    if cx.data["app"]["covered"] != false {
        return Some("Not sent: something is open over Sessions (a dialog, or a view such as Files). Close it first.".into());
    }
    if cx.data["jarvis"]["pending"].as_array().is_some_and(|p| !p.is_empty()) {
        return Some("Not sent: a Jarvis proposal waits for you. Approve or refuse it first.".into());
    }
    None
}

fn on_event(cx: &Ctx, name: &str, info: &J) -> Vec<Action> {
    guarded(cx, || {
        let mut out = on_event_in(cx, name, info);
        if name == "session" {
            out.extend(settle(&mut STATE().lock().unwrap(), cx));
        }
        out
    })
}

/// Is the picture dialog the modal shown?
fn picture_shown(cx: &Ctx) -> bool {
    cx.data["app"]["modal"]["screen"] == PICTURE
}

/// The picture dialog was closed by the core (Escape): its large picture
/// is forgotten now.
fn lapse(m: &mut Model, cx: &Ctx) -> Vec<Action> {
    if m.pics.zoom.is_none() || picture_shown(cx) {
        return vec![];
    }
    let mut out = m.pics.zoom_close();
    out.push(Action::Set { key: PICTURE_UI.into(), value: J::Null });
    out
}

/// The large picture went (another session, the view left): its dialog
/// closes with it.
fn zoom_end(m: &Model, cx: &Ctx, had: bool) -> Vec<Action> {
    if !had || m.pics.zoom.is_some() {
        return vec![];
    }
    let mut out = vec![Action::Set { key: PICTURE_UI.into(), value: J::Null }];
    if picture_shown(cx) {
        out.push(Action::CloseModal);
    }
    out
}

/// `f`, between [`lapse`] and [`zoom_end`].
fn guarded(cx: &Ctx, f: impl FnOnce() -> Vec<Action>) -> Vec<Action> {
    let (mut out, had) = {
        let mut m = STATE().lock().unwrap();
        (lapse(&mut m, cx), m.pics.zoom.is_some())
    };
    out.extend(f());
    let mut m = STATE().lock().unwrap();
    out.extend(zoom_end(&m, cx, had));
    out.extend(side_due(&mut m));
    out
}

fn on_event_in(cx: &Ctx, name: &str, info: &J) -> Vec<Action> {
    let mut m = STATE().lock().unwrap();
    if name == "history" {
        // A nudge (no text): only the session followed is read, never another.
        let id = (info["sandbox"].as_str().unwrap_or("").to_string(), info["session_id"].as_str().unwrap_or("").to_string());
        if !shown(cx) {
            return leave(&mut m);
        }
        if m.conv.sub.as_ref() == Some(&id) {
            return read_new(&mut m, &id).into_iter().collect();
        }
        return vec![];
    }
    if name != "session" {
        return vec![];
    }
    m.sync_leads(&cx.data["app"]);
    if !shown(cx) {
        m.upsert(info);
        return leave(&mut m);
    }
    // Only what changed is built again; the view is handed over only while it shows.
    let changed = m.upsert(info);
    let mut out = follow(&mut m, cx, true);
    // The session followed reported: its subscription renewed if the last read is old
    // (an idle session's lapses; its next report comes before anything new).
    let id = (info["sandbox"].as_str().unwrap_or("").to_string(), info["session_id"].as_str().unwrap_or("").to_string());
    if m.conv.sub.as_ref() == Some(&id) && out.is_empty() && m.conv.get(&id).is_some_and(|h| wall_ms().saturating_sub(h.read_ms) > conv::RENEW_MS) {
        out.extend(read_new(&mut m, &id));
    }
    if changed {
        out.insert(0, view_action(&mut m, cx));
    }
    out
}

/// The selected card's session: `(sandbox, session_id)`, when its report names one.
fn sid_of(m: &Model) -> Option<conv::Sid> {
    let k = m.selected()?;
    let i = &m.cards.get(&k)?.info;
    Some((i["sandbox"].as_str()?.to_string(), i["session_id"].as_str().filter(|s| !s.is_empty())?.to_string()))
}

fn hist_path(id: &conv::Sid) -> String {
    format!("/api/sessions/{}/{}/history", crate::client::enc(&id.0), crate::client::enc(&id.1))
}

fn tag_of(kind: &str, id: &conv::Sid) -> String {
    format!("hist:{kind}:{}\t{}", id.0, id.1)
}

/// The newest page of that log (a read renews its subscription); a read
/// under way is asked again once it answers.
fn read_new(m: &mut Model, id: &conv::Sid) -> Option<Action> {
    let h = m.conv.touch(id);
    if h.loading {
        h.again = true;
        return None;
    }
    h.loading = true;
    h.read_ms = wall_ms();
    Some(Action::Call(Call::get(format!("{}?limit={}", hist_path(id), conv::PAGE), "read the conversation").tag(&tag_of("new", id))))
}

/// The page before what is read.
fn read_old(m: &mut Model, id: &conv::Sid) -> Option<Action> {
    let h = m.conv.touch(id);
    let before = h.next_before?;
    if h.older_loading {
        return None;
    }
    h.older_loading = true;
    h.read_ms = wall_ms();
    Some(Action::Call(Call::get(format!("{}?before={before}&limit={}", hist_path(id), conv::PAGE), "read the earlier conversation").tag(&tag_of("old", id))))
}

/// The subscription of the session followed, deleted (the only DELETE
/// Sessions sends: its path from the card's sandbox and session id).
fn unsubscribe(id: &conv::Sid) -> Action {
    Action::Call(Call::delete(format!("{}/subscription", hist_path(id)), "stop following the conversation").tag("hist:del"))
}

/// The view is left: no session is followed any more.
fn leave(m: &mut Model) -> Vec<Action> {
    m.conv.sub.take().map(|id| unsubscribe(&id)).into_iter().collect()
}

/// Follows the selected session while the view shows (`shown`): another
/// selected, the last one's subscription is deleted and the new one read.
fn follow(m: &mut Model, cx: &Ctx, shown_now: bool) -> Vec<Action> {
    let _ = cx;
    let target = if shown_now { sid_of(m) } else { None };
    if m.conv.sub == target {
        return vec![];
    }
    let mut out = leave(m);
    if let Some(t) = target {
        let h = m.conv.touch(&t);
        h.window = conv::WINDOW;
        out.extend(read_new(m, &t));
        m.conv.sub = Some(t);
    }
    out
}

/// `detail.conv`: the shown session's conversation as the screen draws it.
fn conv_view(m: &mut Model, key: &str, now: u64) -> J {
    let Some(c) = m.cards.get(key) else { return J::Null };
    let sb = c.info["sandbox"].as_str().unwrap_or("").to_string();
    let Some(sid) = c.info["session_id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else { return J::Null };
    let continues = c.info["continues"].as_str().is_some_and(|x| !x.is_empty());
    let id = (sb.clone(), sid);
    let Some(h) = m.conv.logs.get_mut(&id) else { return json!({ "state": "loading" }) };
    if !h.loaded {
        return json!({ "state": if h.error.is_some() { "error" } else { "loading" }, "error": h.error });
    }
    let state = if h.partial.is_some() { "partial" } else if h.missing { "missing" } else { "ready" };
    let mut v = h.rows(now / 1000);
    let at_start = h.next_before.is_none() && v["hidden"] == 0;
    v["state"] = state.into();
    v["key"] = key.into();
    v["earlier"] = (v["hidden"].as_u64().unwrap_or(0) > 0 || h.next_before.is_some()).into();
    v["older_loading"] = h.older_loading.into();
    v["truncated"] = (h.truncated && at_start).into();
    v["continues"] = (continues && at_start).into();
    v["error"] = h.error.clone().map_or(J::Null, J::String);
    let bg = model::is_background(&c.info);
    v["partial"] = h.partial.as_deref().map_or(J::Null, |p| conv::partial_line(p, &sb, bg).into());
    v["rev"] = h.rev.into();
    // The person's prompts with the pictures they sent, as far as read.
    m.pics.annotate(&id, &mut v["rows"]);
    v
}

/// The previews follow the session followed and its drawn rows
/// ([`pics::Pics::sync`]); the view handed over again when what it draws
/// changed.
fn settle(m: &mut Model, cx: &Ctx) -> Vec<Action> {
    let sub = if shown(cx) { m.conv.sub.clone() } else { None };
    let rows = match &sub {
        Some(id) => m.conv.logs.get_mut(id).filter(|h| h.loaded).and_then(|h| h.rows(wall_ms() / 1000)["rows"].as_array().cloned()).unwrap_or_default(),
        None => vec![],
    };
    let (mut out, changed) = m.pics.sync(sub.as_ref(), &rows);
    if changed && shown(cx) {
        out.push(view_action(m, cx));
    }
    out
}

/// A picture read answered: for a preview (`pic:<n>`) or opened large (`zoom:<n>`).
fn on_bytes(cx: &Ctx, call: &Call, r: Result<(u16, Vec<u8>, String), String>) -> Vec<Action> {
    guarded(cx, || on_bytes_in(cx, call, r))
}

fn on_bytes_in(cx: &Ctx, call: &Call, r: Result<(u16, Vec<u8>, String), String>) -> Vec<Action> {
    if let Some(n) = call.tag.strip_prefix("zoom:").and_then(|n| n.parse::<u64>().ok()) {
        let mut m = STATE().lock().unwrap();
        let Some(mut out) = m.pics.zoom_got(n, r) else { return vec![] };
        out.push(Action::Set { key: PICTURE_UI.into(), value: m.pics.zoom_view() });
        return out;
    }
    let Some(n) = call.tag.strip_prefix("pic:").and_then(|n| n.parse::<u64>().ok()) else { return vec![] };
    let mut m = STATE().lock().unwrap();
    let Some(mut out) = m.pics.got(n, r) else { return vec![] };
    if shown(cx) {
        out.push(view_action(&mut m, cx));
    }
    out
}

fn on_answer(cx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
    guarded(cx, || on_answer_in(cx, call, r))
}

fn on_answer_in(cx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
    let ok = matches!(&r, Ok((c, b)) if (200..300).contains(c) && b["ok"] != false);
    let why = match &r {
        Ok((c, b)) => b["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {c}")),
        Err(e) => e.clone(),
    };
    let mut m = STATE().lock().unwrap();
    if call.tag == "hist:del" {
        return vec![];
    }
    if let Some(rest) = call.tag.strip_prefix("hist:") {
        let mut out = history_answer(&mut m, cx, rest, r);
        out.extend(settle(&mut m, cx));
        return out;
    }
    if let Some(sb) = call.tag.strip_prefix("cmds:") {
        let Some(c) = m.cmds.as_mut().filter(|c| c.sandbox == sb) else { return vec![] };
        c.state = match r {
            Ok((c, b)) if (200..300).contains(&c) && b["commands"].is_array() => cmds::State::Ready(cmds::parse(&b)),
            _ => cmds::State::None,
        };
        return if shown(cx) { vec![view_action(&mut m, cx)] } else { vec![] };
    }
    if let Some(n) = call.tag.strip_prefix("attach:").and_then(|n| n.parse::<u64>().ok()) {
        return uploaded(&mut m, cx, n, r);
    }
    if let Some(n) = call.tag.strip_prefix("say:").and_then(|n| n.parse::<u64>().ok()) {
        return said(&mut m, cx, n, r);
    }
    if let Some(key) = call.tag.strip_prefix("send:") {
        // A direct send's words have arrived or failed: no longer on their way.
        m.saying.retain(|_, (k, _)| k != key);
        if ok {
            // The draft has left: the screen empties it, and its files went with it.
            *m.sent.entry(key.to_string()).or_insert(0) += 1;
            let gone = m.att.remove(key).unwrap_or_default();
            let mut out = vec![Action::notice(format!("{}: sent", call.what)), view_action(&mut m, cx)];
            out.extend(forget(&gone));
            out.extend(attach::unshow(&gone));
            return out;
        }
        let kept = if m.att.get(key).is_some_and(|v| !v.is_empty()) { " Your words and files are still in the box; the files already uploaded go with the next Send." } else { " Your words are still in the box." };
        // The daemon's own sentence (a refusal: "Open <name>'s terminal first ..."), as it comes, as text.
        return vec![Action::error(format!("{}: {}.{kept}", call.what, why.trim().trim_end_matches('.'))), view_action(&mut m, cx)];
    }
    vec![if ok { Action::notice(format!("{}: done", call.what)) } else { Action::error(format!("{}: {why}", call.what)) }]
}

/// A page of a conversation answered: merged; a nudge that came meanwhile
/// reads the newest page again. A log evicted meanwhile is not brought back.
fn history_answer(m: &mut Model, cx: &Ctx, rest: &str, r: Result<(u16, J), String>) -> Vec<Action> {
    let Some((kind, id)) = rest.split_once(':') else { return vec![] };
    let Some((sb, sid)) = id.split_once('\t') else { return vec![] };
    let id = (sb.to_string(), sid.to_string());
    let newest = kind == "new";
    let Some(h) = m.conv.logs.get_mut(&id) else { return vec![] };
    if newest {
        h.loading = false;
    } else {
        h.older_loading = false;
    }
    match r {
        Ok((c, b)) if (200..300).contains(&c) && b["page"].is_object() => h.merge(&b["page"], newest),
        Ok((404, _)) if newest => h.none(),
        Ok((c, b)) => h.fail(b["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {c}"))),
        Err(e) => h.fail(e),
    }
    let again = std::mem::take(&mut h.again) && newest;
    let mut out = vec![];
    if again && m.conv.sub.as_ref() == Some(&id) {
        out.extend(read_new(m, &id));
    }
    if shown(cx) && m.conv.sub.as_ref() == Some(&id) {
        out.insert(0, view_action(m, cx));
    }
    out
}

fn act(cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    let (lapsed, had) = {
        let mut m = STATE().lock().unwrap();
        (lapse(&mut m, cx), m.pics.zoom.is_some())
    };
    let mut out = lapsed;
    out.extend(act_on(cx, a)?);
    let mut m = STATE().lock().unwrap();
    match a.name {
        // Leaving the view: no session followed.
        "monitor_toggle" if cx.data["app"]["base"] == SCREEN => out.extend(leave(&mut m)),
        "monitor_terminal" => out.extend(leave(&mut m)),
        "monitor_open" | "monitor_toggle" => out.extend(follow(&mut m, cx, true)),
        n if n.starts_with("monitor_") => out.extend(follow(&mut m, cx, shown(cx))),
        _ => {}
    }
    // Leaving the view or another session: the previews follow.
    let leaving = matches!(a.name, "monitor_terminal") || (a.name == "monitor_toggle" && cx.data["app"]["base"] == SCREEN);
    if leaving {
        out.extend(m.pics.clear());
    } else {
        out.extend(settle(&mut m, cx));
    }
    out.extend(zoom_end(&m, cx, had));
    out.extend(side_due(&mut m));
    Ok(out)
}

fn act_on(cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    let mut m = STATE().lock().unwrap();
    // The rail's Team leads (the core's state) filters the list.
    m.sync_leads(&cx.data["app"]);
    match a.name {
        "monitor_refresh" => Ok(if shown(cx) { vec![view_action(&mut m, cx)] } else { vec![] }),
        "monitor_expand" | "monitor_earlier" | "monitor_retry" => {
            let k = a.req("key");
            if m.selected().as_deref() != Some(k) {
                return Err("That session is not the one shown".into());
            }
            let Some(id) = sid_of(&m) else { return Ok(vec![]) };
            let mut out = vec![];
            match a.name {
                "monitor_expand" => m.conv.touch(&id).toggle(a.req("id")),
                "monitor_earlier" => {
                    let h = m.conv.touch(&id);
                    let hidden = h.rows(wall_ms() / 1000)["hidden"].as_u64().unwrap_or(0);
                    h.window += conv::WINDOW;
                    h.rev += 1;
                    // Nothing more drawn here: the page before.
                    if hidden == 0 {
                        out.extend(read_old(&mut m, &id));
                    }
                }
                _ => {
                    if m.conv.sub.as_ref() == Some(&id) {
                        out.extend(read_new(&mut m, &id));
                    }
                }
            }
            out.insert(0, view_action(&mut m, cx));
            Ok(out)
        }
        "monitor_open" => {
            m.seed(cx.get("sessions"));
            // The sidebar's part handed over again, whatever was handed before.
            m.side_last = J::Null;
            // The sidebar's sandbox, its most urgent session, when nothing was picked yet.
            if m.sel.is_none() {
                if let Some(sb) = cx.data["app"]["selected"].as_str() {
                    m.sel = m.first_of(sb);
                }
            }
            let mut out = vec![view_action(&mut m, cx), Action::OpenPanel(SCREEN.into())];
            // The keyboard to the list, on the session shown: Up, Down and
            // Enter from there (the sidebar's line of it, while the sidebar is the list).
            out.extend(focus_of(&m, cx));
            Ok(out)
        }
        // The Monitor is the base: back to the terminals; else it becomes the base.
        "monitor_toggle" if cx.data["app"]["base"] == SCREEN => Ok(vec![Action::ClosePanel(SCREEN.into())]),
        "monitor_toggle" => {
            drop(m);
            act(cx, &Asked { name: "monitor_open", args: Map::new() })
        }
        "monitor_select" => {
            let k = match (a.s("key"), a.s("sandbox")) {
                (Some(k), _) => k.to_string(),
                // A sandbox's row in the sidebar: its most urgent session, as the view opens on it.
                (None, Some(sb)) => match m.first_of(sb) {
                    Some(k) => k,
                    None if m.leads.is_some() && m.cards.values().any(|c| c.info["sandbox"] == sb) => {
                        return Ok(vec![Action::notice(format!("Leads only is on and {sb} leads no team: turn Leads only off in the top bar to show its sessions"))]);
                    }
                    None => return Ok(vec![Action::notice(format!("{sb} has no session to show"))]),
                },
                (None, None) => return Err("monitor_select: a key or a sandbox".into()),
            };
            if !m.order().iter().any(|o| *o == k) {
                return Err(format!("{k} is not a session Sessions lists"));
            }
            m.sel = Some(k);
            Ok(vec![view_action(&mut m, cx)])
        }
        "monitor_more" => {
            m.pages = m.pages.max(1) + 1;
            Ok(vec![view_action(&mut m, cx)])
        }
        "monitor_next" => {
            if !m.next_needing() {
                return Ok(vec![Action::notice("No session needs you")]);
            }
            let v = view_action(&mut m, cx);
            // From the sidebar's "Needs you": the keyboard on the line of the one shown.
            Ok([Some(v), focus_of(&m, cx).filter(|_| alone(cx))].into_iter().flatten().collect())
        }
        "monitor_key" => match a.req("key") {
            // The sidebar is the list: the keyboard goes to its line of the
            // session shown, and its Up, Down and Enter take it from there.
            "up" | "down" | "enter" if alone(cx) => Ok(focus_of(&m, cx).into_iter().collect()),
            "up" | "down" => {
                m.step(if a.req("key") == "up" { -1 } else { 1 });
                // The keyboard follows the selection (its row's focus ring).
                let focus = m.selected().map(|k| Action::Focus(format!("monitor-row-{k}")));
                Ok([Some(view_action(&mut m, cx)), focus].into_iter().flatten().collect())
            }
            // Nothing of the view has the keyboard: Enter gives it to the list, on the session shown.
            "enter" => Ok(m.selected().map(|k| Action::Focus(format!("monitor-row-{k}"))).into_iter().collect()),
            _ => match a.s("text") {
                Some("n") | Some("N") => {
                    if !m.next_needing() {
                        return Ok(vec![Action::notice("No session needs you")]);
                    }
                    let v = view_action(&mut m, cx);
                    Ok([Some(v), focus_of(&m, cx)].into_iter().flatten().collect())
                }
                _ => Ok(vec![]),
            },
        },
        "monitor_terminal" | "monitor_commits" | "monitor_files" | "monitor_worktrees" => links(&m, cx, a.name, a.req("key")),
        "monitor_pick" => {
            if let Some(why) = held(cx) {
                return Err(why);
            }
            let k = a.req("key");
            let c = m.cards.get(k).ok_or_else(|| format!("{k} is not a session Sessions lists"))?;
            let (sb, thread) = (c.info["sandbox"].as_str().unwrap_or(""), model::thread_of(&c.info));
            // Read only (the row's `session_input`): no pick is handed on.
            if let Some(why) = model::read_only(cx.sandbox(sb), &c.info) {
                return Err(format!("Not answered: {} can only be answered in its terminal. {why}.", model::who(sb, thread)));
            }
            // It reports its turns: it has no question, whatever its row or its report says.
            if model::turns(&c.info) {
                return Err(format!("Not answered: {} reports its turns only and has no question to answer.", model::who(sb, thread)));
            }
            // The daemon's list as it stands, not the card: still waiting, still answerable.
            let live = cx.get("sessions").as_array().and_then(|l| l.iter().find(|i| i["sandbox"] == sb && model::thread_of(i) == thread && i["state"] == "attention").cloned());
            let live = live.ok_or_else(|| format!("{} is not waiting on a question any more", model::who(sb, thread)))?;
            if live["answerable"] != true {
                return Err(format!("{} can only be answered in its terminal", model::who(sb, thread)));
            }
            let mut args = json!({ "sandbox": sb, "step": a.i("step").unwrap_or(1), "option": a.i("option").unwrap_or(1) });
            if let Some(t) = thread {
                args["thread"] = t.into();
            }
            // The Requests panel's own path: the same picks, the same checks, `/api/answer`.
            Ok(vec![Action::Intent { name: "agent_pick".into(), args }])
        }
        "monitor_picture" => {
            if let Some(why) = held(cx) {
                return Err(why.replacen("Not sent", "Not opened", 1));
            }
            if !shown(cx) {
                return Err("Not opened: Sessions is not shown".into());
            }
            let mut out = m.pics.zoom_open(a.req("key")).ok_or("That picture is not shown any more")?;
            out.push(Action::Set { key: PICTURE_UI.into(), value: m.pics.zoom_view() });
            out.push(Action::OpenModal { screen: PICTURE.into(), arg: J::Null });
            Ok(out)
        }
        // Forgotten here; the dialog closes with it (`zoom_end`).
        "monitor_picture_close" if m.pics.zoom.is_some() => Ok(m.pics.zoom_close()),
        "monitor_picture_close" => Ok([Action::Set { key: PICTURE_UI.into(), value: J::Null }].into_iter().chain(picture_shown(cx).then_some(Action::CloseModal)).collect()),
        "monitor_send" => send(&mut m, cx, a),
        "monitor_say" => say(&mut m, cx, a),
        "monitor_commands" => {
            let k = a.req("key");
            let sb = m.cards.get(k).and_then(|c| c.info["sandbox"].as_str()).filter(|s| !s.is_empty()).map(str::to_string).ok_or_else(|| format!("{k} is not a session Sessions lists"))?;
            // An agent with no skills and commands of sbxw's: nothing to read.
            if model::no_commands(cx.sandbox(&sb)) {
                return Err(format!("{sb}'s agent has no skills or commands to list"));
            }
            // Held for that sandbox already (read, under way or failed): nothing.
            if m.cmds.as_ref().is_some_and(|c| c.sandbox == sb) {
                return Ok(vec![]);
            }
            m.cmds = Some(cmds::Cmds { sandbox: sb.clone(), state: cmds::State::Loading });
            Ok(vec![view_action(&mut m, cx), Action::Call(Call::get(cmds::path(&sb), "read the skills and commands").timeout(15).tag(&cmds::tag(&sb)))])
        }
        "monitor_attach" => {
            let k = a.req("key");
            if let Some(why) = held(cx) {
                return Err(why.replacen("Not sent", "Nothing attached", 1));
            }
            reachable(&m, cx, k).map_err(|e| e.replacen("Not sent", "Nothing attached", 1))?;
            if let Some(why) = no_files(&m, cx, k) {
                return Err(why);
            }
            if m.selected().as_deref() != Some(k) {
                return Err("Nothing attached: that session is not the one shown".into());
            }
            if m.att.get(k).is_some_and(|v| v.len() >= attach::MAX) {
                return Err(format!("{} files at a time at most: send or remove one first", attach::MAX));
            }
            m.pick_for = Some(k.to_string());
            let c = m.cards.get(k).map(|c| model::who(c.info["sandbox"].as_str().unwrap_or(""), model::thread_of(&c.info))).unwrap_or_default();
            Ok(vec![Action::PickFiles { title: format!("Attach a file for {c}"), extensions: vec![], multiple: false }])
        }
        "monitor_attach_remove" => {
            let (k, id) = (a.req("key"), a.i("id").unwrap_or(0) as u64);
            if m.jobs.values().any(|j| j.key == k && j.sent) {
                return Err("A send of these files is under way: wait for it to end".into());
            }
            let list = m.att.get_mut(k).ok_or("no file is attached there")?;
            let i = list.iter().position(|x| x.id == id).ok_or("that file is not attached any more")?;
            let gone = list.remove(i);
            let mut out = vec![view_action(&mut m, cx)];
            out.extend(forget(std::slice::from_ref(&gone)));
            out.extend(attach::unshow(std::slice::from_ref(&gone)));
            Ok(out)
        }
        other => Err(format!("{other}: not a Sessions intent")),
    }
}

/// Why that card cannot take typed words now, or its target.
fn reachable(m: &Model, cx: &Ctx, key: &str) -> Result<(String, Option<String>), String> {
    let c = m.cards.get(key).ok_or_else(|| format!("Not sent: {key} is not a session Sessions lists any more."))?;
    let sb = c.info["sandbox"].as_str().unwrap_or("").to_string();
    let thread = model::thread_of(&c.info).map(str::to_string);
    let to = model::who(&sb, thread.as_deref());
    // Read only (the row's `session_input`): nothing is typed, whatever asks.
    if let Some(why) = model::read_only(cx.sandbox(&sb), &c.info) {
        return Err(format!("Not sent to {to}. {why}."));
    }
    match Group::of_report(&c.info) {
        Group::You => return Err(format!("Not sent: {to} waits on a question or a permission; answer that first.")),
        Group::Ended => return Err(format!("Not sent: {to} has ended.")),
        _ => {}
    }
    if let Some(why) = model::unreachable_line(&c.info) {
        return Err(format!("Not sent to {to}: {why}."));
    }
    if cx.sandbox(&sb).is_some_and(|x| x["status"] != "running") {
        return Err(format!("Not sent: {sb} is not running."));
    }
    Ok((sb, thread))
}

/// Why no file is attached for that card, or `None`: its sandbox's row
/// lists `session_files` ([`model::no_files`]). The one gate of Attach, a
/// drop, a paste and a send with files.
fn no_files(m: &Model, cx: &Ctx, key: &str) -> Option<String> {
    let c = m.cards.get(key)?;
    let sb = c.info["sandbox"].as_str().unwrap_or("");
    let why = model::no_files(cx.sandbox(sb), &c.info)?;
    Some(format!("Nothing attached: {} takes your words only. {why}.", model::who(sb, model::thread_of(&c.info))))
}

/// Words alone, from the person's press (the core checked its origin,
/// `Risk::Press`): the same checks as [`send`], then masked; the answer
/// pushes the masked words ([`said`]). Nothing here comes from data.
fn say(m: &mut Model, cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    if let Some(why) = held(cx) {
        return Err(why);
    }
    let key = a.req("key");
    let text = a.s("text").unwrap_or("").trim();
    if text.is_empty() {
        return Err("Nothing to send".into());
    }
    if m.selected().as_deref() != Some(key) {
        return Err("Not sent: that session is not the one shown.".into());
    }
    if m.att.get(key).is_some_and(|v| !v.is_empty()) {
        return Err("Not sent: files are attached; Send shows them in its dialog first.".into());
    }
    if m.jobs.values().any(|j| j.key == key && j.sent) || m.saying.values().any(|(k, _)| k == key) {
        return Err("Not sent: your last message is still on its way. Your words are still in the box.".into());
    }
    let (sb, thread) = reachable(m, cx, key)?;
    m.say_seq += 1;
    let n = m.say_seq;
    m.saying.insert(n, (key.to_string(), text.to_string()));
    let to = model::who(&sb, thread.as_deref());
    Ok(vec![Action::Call(Call::post("/api/voice/anonymise", json!({ "text": text }), format!("mask personal data before it goes to {to}")).quiet().timeout(30).tag(&format!("say:{n}")))])
}

/// The masking of words sent without the dialog answered: the masked words
/// pushed to the session, as the dialog's Send does, if it still takes
/// typed words; else why, the words kept in the box.
fn said(m: &mut Model, cx: &Ctx, n: u64, r: Result<(u16, J), String>) -> Vec<Action> {
    let Some((key, _)) = m.saying.get(&n).cloned() else { return vec![] };
    let kept = " Your words are still in the box.";
    let safe = match &r {
        Ok((c, b)) if (200..300).contains(c) && b["ok"] != false => b["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string),
        _ => None,
    };
    let fail = |m: &mut Model, why: String| {
        m.saying.remove(&n);
        vec![Action::error(format!("{why}{kept}")), view_action(m, cx)]
    };
    let Some(safe) = safe else {
        let why = match &r {
            Ok((_, b)) if b["ok"] == false => format!("Not sent: the masking of personal data failed ({}).", b["error"].as_str().unwrap_or("no reason given")),
            Ok((c, _)) if !(200..300).contains(c) => format!("Not sent: the masking of personal data failed (the daemon answered {c})."),
            Ok(_) => "Not sent: the masking of personal data gave nothing back.".into(),
            Err(e) => format!("Not sent: the masking of personal data did not run ({e})."),
        };
        return fail(m, why);
    };
    // The session as it is now, not as it was at the press.
    match reachable(m, cx, &key) {
        Err(e) => fail(m, e),
        Ok((sb, thread)) => {
            let to = model::who(&sb, thread.as_deref());
            vec![Action::Call(push_call(&sb, thread.as_deref(), safe, &key, &to))]
        }
    }
}

/// Typed words and the session's attached files: checked, the words
/// masked, then the core's dialog.
fn send(m: &mut Model, cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    if let Some(why) = held(cx) {
        return Err(why);
    }
    let key = a.req("key");
    let text = a.s("text").unwrap_or("").trim();
    let files = m.att.get(key).cloned().unwrap_or_default();
    if text.is_empty() && files.is_empty() {
        return Err("Nothing to send".into());
    }
    if m.jobs.values().any(|j| j.key == key && j.sent) {
        return Err("Not sent: the files of your last Send are still uploading.".into());
    }
    // A file that cannot go stops the whole send, before anything is asked.
    if let Some((f, p)) = files.iter().find_map(|f| f.problem().map(|p| (f, p))) {
        return Err(format!("Not sent: {} cannot go: {p}. Remove it first.", attach::clipped(&f.name)));
    }
    let (sb, thread) = reachable(m, cx, key)?;
    // Files that wait for a session that takes none (its row changed since): nothing goes.
    if let Some(why) = no_files(m, cx, key).filter(|_| !files.is_empty()) {
        return Err(format!("{} Remove the files first.", why.replacen("Nothing attached", "Not sent", 1)));
    }
    let mut asked = Asked { name: "monitor_send", args: Map::new() };
    asked.args.insert("key".into(), key.into());
    asked.args.insert("text".into(), text.into());
    if text.is_empty() {
        // Files alone: nothing to mask, the dialog at once.
        return Ok(vec![Action::Confirm(Box::new(confirm(m, cx, key, "", 0)?))]);
    }
    Ok(vec![Action::Prepare(Box::new(Prepare {
        title: format!("Masking personal data before it goes to {}", model::who(&sb, thread.as_deref())),
        call: Call::post("/api/voice/anonymise", json!({ "text": text }), "mask personal data").quiet().timeout(30),
        asked,
        build,
    }))])
}

fn build(cx: &Ctx, asked: &Asked, masked: &J) -> Result<Confirm, String> {
    if masked["ok"] == false {
        return Err(format!("Not sent: the masking of personal data failed ({}).", masked["error"].as_str().unwrap_or("no reason given")));
    }
    let safe = masked["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or("Not sent: the masking of personal data gave nothing back.")?;
    let mut m = STATE().lock().unwrap();
    confirm(&mut m, cx, asked.req("key"), safe, masked["masked"].as_u64().unwrap_or(0))
}

/// The ONE dialog of a send: the words in full (`safe`, already masked),
/// each attached file (local path, size), the total, the session. Without
/// files its Send posts the words; with files it uploads them first.
fn confirm(m: &mut Model, cx: &Ctx, key: &str, safe: &str, n: u64) -> Result<Confirm, String> {
    // The session as it is now, not as it was when the person pressed Send.
    let (sb, thread) = reachable(m, cx, key)?;
    let to = model::who(&sb, thread.as_deref());
    let files = m.att.get(key).cloned().unwrap_or_default();
    if let Some(why) = no_files(m, cx, key).filter(|_| !files.is_empty()) {
        return Err(format!("{} Remove the files first.", why.replacen("Nothing attached", "Not sent", 1)));
    }
    if let Some((f, p)) = files.iter().find_map(|f| f.problem().map(|p| (f, p))) {
        return Err(format!("Not sent: {} cannot go: {p}. Remove it first.", attach::clipped(&f.name)));
    }
    let chars = safe.chars().count();
    let masked_line = (n > 0).then(|| format!("{n} piece{} of personal data masked before sending.", if n == 1 { "" } else { "s" }));
    if files.is_empty() {
        let mut c = Confirm::new(format!("Send this to {to}?"), push_call(&sb, thread.as_deref(), safe.to_string(), key, &to))
            .line(format!("To: {to}'s agent, typed into its session as one message."))
            .line(format!("{chars} character{}, shown in full below.", if chars == 1 { "" } else { "s" }));
        if let Some(l) = masked_line {
            c = c.line(l);
        }
        return Ok(c.preview(safe.to_string(), false).labels(&format!("Send to {sb}"), "Cancel"));
    }
    m.job_seq += 1;
    let job = m.job_seq;
    let tag = format!("attach:{job}");
    let todo: Vec<&Att> = files.iter().filter(|f| f.uploaded.is_none()).collect();
    let paths: Vec<&Att> = todo.iter().copied().filter(|f| matches!(f.payload, Payload::Path(_))).collect();
    let nf = files.len();
    let what = format!("upload {} file{} for {to}", todo.len(), if todo.len() == 1 { "" } else { "s" });
    let (call, waiting) = if !paths.is_empty() {
        let items: Vec<J> = paths.iter().map(|f| {
            let Payload::Path(p) = &f.payload else { unreachable!() };
            json!({ "route": format!("{}{}", crate::feat::files::upload_route_prefix(&sb), crate::client::enc(&f.name)), "file": p, "content_type": "application/octet-stream", "tag": f.tag() })
        }).collect();
        (core_call("uploads", json!({ "sandbox": sb, "items": items }), what, &tag), Some(Waiting::Batch))
    } else if let Some(f) = todo.first() {
        (png_call(&sb, f, &what, &tag), Some(Waiting::Png(f.id)))
    } else {
        // Every file is in the sandbox already (a send that stopped after its uploads): the push itself.
        (push_call(&sb, thread.as_deref(), message(safe, &files), key, &to), None)
    };
    if let Some(waiting) = waiting {
        // Until an answer comes, a Cancel of the dialog drops it (`on_dismiss`).
        m.jobs.insert(job, Job { key: key.to_string(), text: safe.to_string(), ids: files.iter().map(|f| f.id).collect(), waiting, sent: false });
    }
    let title = if chars == 0 { format!("Send {nf} file{} to {to}?", if nf == 1 { "" } else { "s" }) } else { format!("Send this and {nf} file{} to {to}?", if nf == 1 { "" } else { "s" }) };
    let mut c = Confirm::new(title, call).line(format!("To: {to}'s agent, typed into its session as one message."));
    for f in &files {
        let state = if f.uploaded.is_some() { " · already in the sandbox" } else if !f.look.is_empty() { " · look before you send" } else { "" };
        c = c.line(format!("{} · {}{state}", f.source(), crate::feat::files::view::size_label(f.size)));
    }
    let total: u64 = files.iter().map(|f| f.size).sum();
    c = c.line(format!("{nf} file{}, {} in all. Copied into {sb} first, one after the other (under /tmp/sbxw-uploads/, a picture under /tmp/sbxw-pastes/); a failure stops there and sends nothing.", if nf == 1 { "" } else { "s" }, crate::feat::files::view::size_label(total)));
    c = c.line(if chars == 0 { "The message is the files' paths in the sandbox.".to_string() } else { format!("Your words ({chars} character{}, in full below), then the files' paths in the sandbox.", if chars == 1 { "" } else { "s" }) });
    if let Some(l) = masked_line {
        c = c.line(l);
    }
    let look = attach::look_all(&files);
    for w in &look {
        c = c.line(format!("Look before you send: {w}."));
    }
    if !look.is_empty() {
        c = c.ack("I have looked at these files and want to send them");
    }
    let preview = if chars == 0 { "(no words: the files' paths only)".to_string() } else { safe.to_string() };
    Ok(c.preview(preview, false).labels(&format!("Upload and send to {sb}"), "Cancel"))
}

/// What is typed into the session: the words, then each file's path in the sandbox.
fn message(safe: &str, files: &[Att]) -> String {
    let mut parts: Vec<&str> = vec![];
    if !safe.is_empty() {
        parts.push(safe);
    }
    parts.extend(files.iter().filter_map(|f| f.uploaded.as_deref()));
    parts.join(" ")
}

fn push_call(sb: &str, thread: Option<&str>, text: String, key: &str, to: &str) -> Call {
    let mut body = json!({ "text": text, "name": sb });
    if let Some(t) = thread {
        body["thread"] = t.into();
    }
    Call::post("/api/chat/push", body, format!("send your words to {to}")).tag(&format!("send:{key}"))
}

fn png_call(sb: &str, f: &Att, what: &str, tag: &str) -> Call {
    let Payload::Png(b) = &f.payload else { unreachable!("a picture") };
    Call::post_bytes(format!("/api/sandboxes/{}/paste-image", crate::client::enc(sb)), "image/png", b.clone(), what.to_string()).tag(tag)
}

/// The core forgets these files' local paths (nothing can upload them any more).
fn forget(files: &[Att]) -> Option<Action> {
    let p: Vec<std::path::PathBuf> = files.iter().filter_map(|f| match &f.payload {
        Payload::Path(p) => Some(p.clone()),
        Payload::Png(_) => None,
    }).collect();
    (!p.is_empty()).then_some(Action::ForgetFiles(p))
}

/// An upload of send `n` answered: each file's daemon path kept; the next
/// picture, or, once every file is in, the words and the paths pushed. A
/// failure pushes nothing and says what went and what did not.
fn uploaded(m: &mut Model, cx: &Ctx, n: u64, r: Result<(u16, J), String>) -> Vec<Action> {
    let Some(job) = m.jobs.get_mut(&n).map(|j| {
        j.sent = true;
        j.clone()
    }) else {
        return vec![];
    };
    let key = job.key.clone();
    let mut failure: Option<String> = None;
    {
        let files = m.att.entry(key.clone()).or_default();
        let take = |f: &mut Att, code: u16, body: &J| -> Result<(), String> {
            if !(200..300).contains(&code) || body["ok"] == false {
                return Err(body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {code}")));
            }
            match body["path"].as_str() {
                Some(p) if crate::feat::files::typable(p) => {
                    f.uploaded = Some(p.to_string());
                    Ok(())
                }
                Some(_) => Err("uploaded, but the daemon's path is not one the app types into a prompt".into()),
                None => Err("uploaded, but the daemon gave no path".into()),
            }
        };
        match (&job.waiting, r) {
            (_, Err(e)) => failure = Some(format!("the upload did not run ({e})")),
            (Waiting::Batch, Ok((_, body))) => {
                let results = body["results"].as_array().cloned().unwrap_or_default();
                for f in files.iter_mut().filter(|f| job.ids.contains(&f.id) && f.uploaded.is_none() && matches!(f.payload, Payload::Path(_))) {
                    let Some(res) = results.iter().find(|x| x["tag"] == f.tag().as_str()) else {
                        failure.get_or_insert_with(|| format!("{} was not uploaded (a file before it failed)", attach::clipped(&f.name)));
                        break;
                    };
                    let out = match res["error"].as_str() {
                        Some(e) => Err(e.to_string()),
                        None => take(f, res["code"].as_u64().unwrap_or(0) as u16, &res["body"]),
                    };
                    if let Err(e) = out {
                        failure = Some(format!("{} was not uploaded: {e}", attach::clipped(&f.name)));
                        break;
                    }
                }
            }
            (Waiting::Png(id), Ok((code, body))) => {
                if let Some(f) = files.iter_mut().find(|f| f.id == *id) {
                    if let Err(e) = take(f, code, &body) {
                        failure = Some(format!("{} was not uploaded: {e}", attach::clipped(&f.name)));
                    }
                }
            }
        }
    }
    let files: Vec<Att> = m.att.get(&key).cloned().unwrap_or_default().into_iter().filter(|f| job.ids.contains(&f.id)).collect();
    // The core forgets an uploaded path: a file in the sandbox now keeps only its daemon path.
    let done: Vec<Att> = files.iter().filter(|f| f.uploaded.is_some()).cloned().collect();
    let mut out: Vec<Action> = forget(&done).into_iter().collect();
    if let Some(f) = failure {
        m.jobs.remove(&n);
        let names = |v: Vec<&Att>| v.iter().map(|f| attach::clipped(&f.name)).collect::<Vec<_>>().join(", ");
        let (inn, notin): (Vec<&Att>, Vec<&Att>) = files.iter().partition(|f| f.uploaded.is_some());
        let mut msg = format!("Not sent: {f}.");
        if !inn.is_empty() {
            msg.push_str(&format!(" In the sandbox already (they go with your next Send): {}.", names(inn)));
        }
        if !notin.is_empty() {
            msg.push_str(&format!(" Not uploaded: {}.", names(notin)));
        }
        msg.push_str(" Nothing was typed into the session; your words are still in the box.");
        out.push(Action::error(msg));
        out.push(view_action(m, cx));
        return out;
    }
    // The next pasted picture, one at a time.
    let (sb, thread) = match m.cards.get(&key) {
        Some(c) => (c.info["sandbox"].as_str().unwrap_or("").to_string(), model::thread_of(&c.info).map(str::to_string)),
        None => (String::new(), None),
    };
    let to = model::who(&sb, thread.as_deref());
    if let Some(f) = files.iter().find(|f| f.uploaded.is_none()) {
        let what = format!("upload a picture for {to}");
        let call = png_call(&sb, f, &what, &format!("attach:{n}"));
        if let Some(j) = m.jobs.get_mut(&n) {
            j.waiting = Waiting::Png(f.id);
        }
        out.push(Action::Call(call));
        out.push(view_action(m, cx));
        return out;
    }
    m.jobs.remove(&n);
    // Every file in: the session as it is now must still take typed words.
    match reachable(m, cx, &key) {
        Err(e) => {
            out.push(Action::error(format!("{} The files are in the sandbox and go with your next Send; your words are still in the box.", e.replacen("Not sent", "Uploaded, not sent", 1))));
        }
        Ok((sb, thread)) => {
            let to = model::who(&sb, thread.as_deref());
            out.push(Action::Call(push_call(&sb, thread.as_deref(), message(&job.text, &files), &key, &to)));
        }
    }
    out.push(view_action(m, cx));
    out
}

/// Files the person handed the Monitor: the file dialog's answer to
/// Attach, files dropped on it, a picture pasted while it shows. They wait
/// under the shown session's box; nothing is uploaded until its Send.
fn on_files(cx: &Ctx, inc: Incoming) -> Vec<Action> {
    let mut m = STATE().lock().unwrap();
    let picked = m.pick_for.take();
    let paths: Vec<std::path::PathBuf> = match &inc {
        Incoming::Files(p) => p.clone(),
        Incoming::Png(_) => vec![],
    };
    let refuse = |why: String| {
        let mut out = vec![Action::error(why)];
        if !paths.is_empty() {
            out.push(Action::ForgetFiles(paths.clone()));
        }
        out
    };
    if let Some(why) = held(cx) {
        return refuse(why.replacen("Not sent", "Nothing attached", 1));
    }
    let Some(key) = m.selected() else { return refuse("Nothing attached: no session is shown".into()) };
    if picked.as_ref().is_some_and(|p| *p != key) {
        return refuse("Nothing attached: the session shown changed while the file dialog was open".into());
    }
    if let Err(e) = reachable(&m, cx, &key) {
        return refuse(e.replacen("Not sent", "Nothing attached", 1));
    }
    if let Some(why) = no_files(&m, cx, &key) {
        return refuse(why);
    }
    if m.jobs.values().any(|j| j.key == key && j.sent) {
        return refuse("Nothing attached: a send of this session's files is under way".into());
    }
    let mut notes = vec![];
    let mut left: Vec<std::path::PathBuf> = vec![];
    let mut shows: Vec<Action> = vec![];
    match inc {
        Incoming::Files(list) => {
            for p in list {
                if m.att.get(&key).is_some_and(|v| v.len() >= attach::MAX) {
                    notes.push(format!("{} files at a time at most: the rest were left out", attach::MAX));
                    left.push(p);
                    continue;
                }
                m.att_seq += 1;
                let id = m.att_seq;
                match Att::of_path(id, p.clone()) {
                    Ok(a) => m.att.entry(key.clone()).or_default().push(a),
                    Err(e) => {
                        notes.push(format!("Not attached: {e}"));
                        left.push(p);
                    }
                }
            }
        }
        Incoming::Png(bytes) => {
            if m.att.get(&key).is_some_and(|v| v.len() >= attach::MAX) {
                notes.push(format!("{} files at a time at most", attach::MAX));
            } else {
                m.att_seq += 1;
                m.pastes += 1;
                let (id, n) = (m.att_seq, m.pastes);
                let mut a = Att::of_png(id, n, bytes);
                // Its thumbnail on the chip, from the bytes in memory; shown before the view that names it.
                shows.extend(a.show_thumb());
                m.att.entry(key.clone()).or_default().push(a);
            }
        }
    }
    notes.dedup();
    let mut out: Vec<Action> = notes.into_iter().map(Action::error).collect();
    out.extend(shows);
    if !left.is_empty() {
        out.push(Action::ForgetFiles(left));
    }
    out.push(view_action(&mut m, cx));
    out.extend(side_due(&mut m));
    out
}

/// A send's dialog closed unsent: its job goes; the files stay attached.
fn on_dismiss(_cx: &Ctx, tag: &str) -> Vec<Action> {
    if let Some(n) = tag.strip_prefix("attach:").and_then(|n| n.parse::<u64>().ok()) {
        let mut m = STATE().lock().unwrap();
        if m.jobs.get(&n).is_some_and(|j| !j.sent) {
            m.jobs.remove(&n);
        }
    }
    vec![]
}

/// The links of a card: its terminal, its commits, files and worktree, each
/// through the intent that owns it.
fn links(m: &Model, cx: &Ctx, name: &str, key: &str) -> Result<Vec<Action>, String> {
    let c = m.cards.get(key).ok_or_else(|| format!("{key} is not a session Sessions lists"))?;
    let sb = c.info["sandbox"].as_str().unwrap_or("").to_string();
    let thread = model::thread_of(&c.info).map(str::to_string);
    let worktree = c.info["cwd"].as_str().is_some_and(|p| p.contains(".sbxw-worktrees/"));
    let intent = |n: &str, args: J| Action::Intent { name: n.into(), args };
    Ok(match name {
        "monitor_terminal" => {
            let mut out = vec![Action::ClosePanel(SCREEN.into())];
            match model::pane_of(&cx.data["app"]["panes"], &sb, thread.as_deref()) {
                // Already in a pane: that pane's page, and the keyboard to it.
                Some(p) => {
                    let page = cx.data["app"]["pages"]["panes"].as_array().and_then(|l| l.iter().position(|pg| pg.as_array().is_some_and(|v| v.iter().any(|x| x.as_u64() == Some(p))))).map(|i| i + 1).unwrap_or(1);
                    out.push(intent("page_show", json!({ "page": page })));
                    out.push(Action::Focus(format!("grid-{p}")));
                }
                None => out.push(match &thread {
                    Some(t) => intent("thread_open", json!({ "sandbox": sb, "name": t })),
                    None => intent("open_terminal", json!({ "sandbox": sb, "pane": "spare" })),
                }),
            }
            out
        }
        "monitor_commits" => {
            let mut args = json!({ "sandbox": sb });
            if let (Some(t), true) = (&thread, worktree) {
                args["branch"] = format!("sbxw/{t}").into();
            }
            vec![intent("commits_show", args)]
        }
        "monitor_files" => {
            let mut args = json!({ "sandbox": sb });
            if let (Some(t), true) = (&thread, worktree) {
                args["worktree"] = t.clone().into();
            }
            vec![intent("files_open", args)]
        }
        // Scoped to the sandbox (its capsule, scope.rs); a thread's row
        // also filters to that thread, a main session clears an old filter.
        _ => vec![intent("worktrees_show", json!({ "sandbox": sb })), intent("worktrees_filter", json!({ "text": thread.unwrap_or_default() }))],
    })
}

/// The stand-in daemon's history routes, from a fixture's
/// `daemon.history` (`{"<sandbox>/<session_id>": {items, truncated_before,
/// partial, partial_reason, ended}}`), as `crates/core/src/history.rs`
/// pages them. Every read and delete is noted in `history_calls` (tests
/// and demo marks read it); a read subscribes (`history_subs`), a delete
/// ends it.
fn standin(st: &mut super::Standin, method: &str, path: &str, _body: &J) -> Option<(u16, J)> {
    let (p, query) = path.split_once('?').unwrap_or((path, ""));
    // `GET /api/sandboxes/:name/commands`: the fixture's `commands.<name>`
    // as the daemon's answer; no entry is a daemon without the route (404).
    // Each read is noted in `commands_calls`.
    if let Some(sb) = p.strip_prefix("/api/sandboxes/").and_then(|r| r.strip_suffix("/commands")).filter(|_| method == "GET") {
        let sb = pct_decode(sb);
        if !st.data["commands_calls"].is_array() {
            st.data["commands_calls"] = json!([]);
        }
        st.data["commands_calls"].as_array_mut().unwrap().push(sb.clone().into());
        let a = st.data["commands"][&sb].clone();
        return Some(if a.is_null() { (404, json!({ "ok": false, "error": "not found" })) } else { (200, a) });
    }
    let rest = p.strip_prefix("/api/sessions/")?;
    let parts: Vec<String> = rest.split('/').map(pct_decode).collect();
    let q = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).and_then(|v| v.parse::<u64>().ok());
    let (sb, sid) = match parts.as_slice() {
        [sb, sid, h] if h == "history" && method == "GET" => (sb.clone(), sid.clone()),
        [sb, sid, h, s] if h == "history" && s == "subscription" && method == "DELETE" => {
            let k = format!("{sb}/{sid}");
            note(st.data, format!("DELETE {k}"));
            if let Some(o) = st.data["history_subs"].as_object_mut() {
                o.remove(&k);
            }
            return Some((200, json!({ "ok": true })));
        }
        _ => return None,
    };
    let k = format!("{sb}/{sid}");
    note(st.data, format!("GET {k} before={} limit={}", q("before").map_or("-".into(), |b| b.to_string()), q("limit").unwrap_or(100)));
    let log = st.data["history"][&k].clone();
    if log.is_null() {
        return Some((404, json!({ "ok": false, "error": format!("no history for {k}") })));
    }
    if !st.data["history_subs"].is_object() {
        st.data["history_subs"] = json!({});
    }
    st.data["history_subs"][&k] = true.into();
    let items = log["items"].as_array().cloned().unwrap_or_default();
    let limit = q("limit").unwrap_or(100).clamp(1, 200) as usize;
    let older: Vec<&J> = items.iter().filter(|i| q("before").is_none_or(|b| i["seq"].as_u64().unwrap_or(0) < b)).collect();
    let start = older.len().saturating_sub(limit);
    let page: Vec<J> = older[start..].iter().map(|i| (*i).clone()).collect();
    let next_before = (start > 0).then(|| page.first().and_then(|i| i["seq"].as_u64())).flatten();
    let latest = items.iter().filter_map(|i| i["seq"].as_u64()).max().map_or(0, |m| m + 1);
    let mut out = json!({ "items": page, "latest_seq": latest, "truncated_before": log["truncated_before"] == true, "partial": log["partial"] == true, "ended": log["ended"] == true });
    if let Some(b) = next_before {
        out["next_before"] = b.into();
    }
    if let Some(r) = log["partial_reason"].as_str() {
        out["partial_reason"] = r.into();
    }
    Some((200, json!({ "ok": true, "sandbox": sb, "session_id": sid, "page": out, "limits": { "page_max": 200 } })))
}

fn note(data: &mut J, line: String) {
    if !data["history_calls"].is_array() {
        data["history_calls"] = json!([]);
    }
    data["history_calls"].as_array_mut().unwrap().push(line.into());
}

/// `%XX` undone (the stand-in's paths).
fn pct_decode(s: &str) -> String {
    crate::pct::decode(s, false)
}
