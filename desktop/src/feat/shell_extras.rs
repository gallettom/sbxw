//! What the web UI's main.js, lifecycle.js and help.js do that no other
//! area has: a sandbox's lifecycle actions (remove, recreate, duplicate,
//! close its terminals), the usage gauge in the header, the versions, the
//! help dialog and the keyboard shortcuts.
//!
//! Removing and recreating a sandbox destroy what is inside it: both are of
//! risk Approval, confirmed in the core's dialog with the sandbox's name and
//! its workspace from the daemon's list. Duplicating and closing terminals
//! are direct, as in the web UI.
//!
//! Recreate with kits (sbx 0.57: a kit can no longer be added to a sandbox
//! that exists). A row with `kits_pending` gets "Recreate with kits…": a
//! dialog screen (`recreate-kits`) with the kits, what is lost and "Save a
//! template first"; its button only raises `sandbox_recreate_kits`, of risk
//! Approval, so the core's dialog still asks. Refused for a chat, for a row
//! without a pending kit and for an unusable one.

use super::*;
use crate::intent::{Arg, Risk, Spec};
use serde_json::json;

pub const FEATURE: Feature = Feature {
    name: "shell",
    data: &[
        Data { key: "usage", path: "/api/usage", on: &[], every: 30, lazy: false },
        Data { key: "daemon_state", path: "/api/state", on: &[], every: 0, lazy: false },
    ],
    screens: &[
        ScreenDecl { name: "help", src: include_str!("../../screens/help.luau"), slot: Slot::Modal { width: 620.0, light_dismiss: true } },
        ScreenDecl { name: "recreate-kits", src: include_str!("../../screens/recreate-kits.luau"), slot: Slot::Modal { width: 520.0, light_dismiss: false } },
        ScreenDecl { name: "sandbox-actions", src: include_str!("../../screens/sandbox-actions.luau"), slot: Slot::Modal { width: 460.0, light_dismiss: false } },
    ],
    intents: INTENTS,
    // Help from anywhere, as the menu bar's Help > Help and shortcuts on macOS.
    // The theme's switch, as the status bar's.
    shortcuts: &[
        Shortcut { key: 'h', intent: "show_help", args: "{}", help: "Help and shortcuts" },
        Shortcut { key: 't', intent: "set_theme", args: r#"{"theme":"toggle"}"#, help: "Switch to the next theme (Dark, Graphite)" },
    ],
    act,
    on_answer: Some(on_answer),
    extras: Some(extras),
    standin: Some(standin),
    ..Feature::EMPTY
};

const INTENTS: &[Spec] = &[
    Spec {
        name: "sandbox_remove",
        risk: Risk::Approval("Remove a sandbox"),
        args: &[("sandbox", Arg::Str, true)],
        doc: "Removes a sandbox for good (`sbx rm`), after the core's dialog; its terminals close.",
    },
    Spec {
        name: "sandbox_recreate",
        risk: Risk::Approval("Recreate a sandbox"),
        args: &[("sandbox", Arg::Str, true)],
        doc: "Removes a sandbox an older sbx made and creates it again with this sbx (its workspace is kept), after the core's dialog.",
    },
    Spec {
        name: "sandbox_recreate_kits_show",
        risk: Risk::Direct,
        args: &[("sandbox", Arg::Str, true)],
        doc: "Opens the Recreate with kits dialog for a sandbox whose row lists `kits_pending` (`data.recreate_kits`: `sandbox`, `kits`, `lost`, `can_save`). Refused for a chat, a row without a pending kit and an unusable one.",
    },
    Spec {
        name: "sandbox_recreate_kits",
        risk: Risk::Approval("Recreate a sandbox with its kits"),
        args: &[("sandbox", Arg::Str, true), ("snapshot", Arg::Text, false)],
        doc: "Recreates a sandbox so the kits its row lists as pending are in it (`POST .../recreate`, body `{snapshot}` when `snapshot` is a template tag to save first), after the core's dialog, which names the sandbox, the kits, the tag and what is lost. Refused for a chat, a row without a pending kit and an unusable one; a Codex sandbox's `snapshot` is dropped.",
    },
    Spec { name: "sandbox_duplicate", risk: Risk::Direct, args: &[("sandbox", Arg::Str, true), ("new_name", Arg::Str, true)], doc: "Creates a new sandbox on the same workspace (`POST .../duplicate`)." },
    Spec { name: "sandbox_detach", risk: Risk::Direct, args: &[("sandbox", Arg::Str, true)], doc: "Closes every terminal sbxw holds on the sandbox (`sbxw down`); the sandbox keeps running." },
    Spec { name: "show_help", risk: Risk::Direct, args: &[], doc: "Opens the help dialog: why the list may be empty, the keyboard shortcuts, the versions." },
    Spec {
        name: "screen_restore",
        risk: Risk::Approval("Restore a built-in screen"),
        args: &[("screen", Arg::Str, true)],
        doc: "Deletes a screen's override file (`~/.sbxw/desktop/screens/<name>.luau`) after the core's dialog, which names the file: the built-in screen comes back.",
    },
];

/// A valid sandbox name, as the web UI checks it.
pub fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty() && b.len() <= 63 && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') && b[0] != b'-' && b[b.len() - 1] != b'-'
}

/// What a recreation keeps and loses: the daemon thread's paragraph, said in
/// the Recreate with kits dialog and in the core's confirmation. One place.
pub const RECREATE_LOSES: &str = "Recreating removes the sandbox and creates it again under the same name from what sbxw recorded: its workspace, its configuration and kits, the folders mounted beside the workspace, its agent, and the Remote Control and Chrome choices. The workspace folder is on your machine and is not touched. Everything else inside the sandbox is lost: installed packages, files outside the workspace and the mounted folders, the agent's conversations and its sign-in, running processes. Volumes stay with the name and are attached again. A snapshot, if you ask for one, is a template kept for you: nothing is restored from it.";

/// What `kits_pending` is, in one line.
pub const KITS_PENDING_ARE: &str = "Kits your configuration names that are not in this sandbox, as of its last bring-up.";

/// The row's pending kits when it may be recreated with them: not a chat,
/// not unusable, at least one kit, every name showable as text on one line.
fn pending_kits<'a>(cx: &'a Ctx, name: &str) -> Result<(&'a J, Vec<&'a str>), String> {
    let sb = cx.sandbox(name).ok_or_else(|| format!("no sandbox named {name} in the list"))?;
    if sb["chat"] == true {
        return Err(format!("{name} is a chat sandbox: it has no kits to recreate with"));
    }
    if sb["unusable"] == true {
        return Err(format!("{name} is unusable: save it as a template or remove it"));
    }
    let kits: Vec<&str> = sb["kits_pending"].as_array().map(|l| l.iter().filter_map(J::as_str).collect()).unwrap_or_default();
    if kits.is_empty() {
        return Err(format!("{name} has no pending kit: nothing to recreate it for"));
    }
    if kits.iter().any(|k| k.is_empty() || k.len() > 256 || k.chars().any(char::is_control)) {
        return Err(format!("a pending kit of {name} has a name sbxw will not show in a confirmation"));
    }
    Ok((sb, kits))
}

/// Whether sbx can save this sandbox as a template: not a Codex one.
fn can_save(sb: &J) -> bool {
    !sb["agent"].as_str().unwrap_or("").to_ascii_lowercase().contains("codex")
}

fn act(cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    let enc = crate::client::enc;
    Ok(match a.name {
        "sandbox_recreate_kits_show" => {
            let name = a.req("sandbox");
            let (sb, kits) = pending_kits(cx, name)?;
            vec![
                Action::Set { key: "recreate_kits".into(), value: json!({ "sandbox": name, "kits": kits, "about": KITS_PENDING_ARE, "lost": RECREATE_LOSES, "can_save": can_save(sb) }) },
                Action::OpenModal { screen: "recreate-kits".into(), arg: J::String(name.into()) },
            ]
        }
        "sandbox_recreate_kits" => {
            let name = a.req("sandbox");
            let (sb, kits) = pending_kits(cx, name)?;
            // A Codex sandbox cannot be saved as a template: its snapshot is dropped.
            let tag = a.s("snapshot").map(str::trim).filter(|_| can_save(sb));
            if let Some(t) = tag {
                if !super::templates::valid_tag(t) {
                    return Err(if t.is_empty() { "give the template a tag, or untick \"Save a template first\"".to_string() } else { format!("'{t}' is not a template tag: no spaces, not starting with -") });
                }
            }
            let body = match tag {
                Some(t) => json!({ "snapshot": t }),
                None => json!({}),
            };
            let mut c = Confirm::new(format!("Recreate {name} with its kits?"), Call::post(format!("/api/sandboxes/{}/recreate", enc(name)), body, format!("recreate {name}")).timeout(1800).tag("recreate"))
                .line(format!("Sandbox: {name}."))
                .line(format!("{} to add: {}.", if kits.len() == 1 { "Kit" } else { "Kits" }, kits.join(", ")));
            c = match tag {
                Some(t) => c.line(format!("First saved as template {t} (its secrets are taken out first; this can take minutes).")),
                None => c.warn_line("No template is saved first."),
            };
            vec![c.line(RECREATE_LOSES).labels("Recreate", "Cancel").danger().into_action()]
        }
        "show_help" => vec![Action::OpenModal { screen: "help".into(), arg: J::Null }],
        "screen_restore" => {
            let name = a.req("screen");
            let o = &cx.get("app")["overrides"][name];
            let path = o["path"].as_str().ok_or_else(|| format!("the {name} screen has no override to remove"))?;
            let mut call = Call::post(format!("core:screen-restore/{name}"), J::Null, format!("restore the built-in {name} screen"));
            call.method = Method::Core;
            let mut c = Confirm::new(format!("Restore the built-in {name} screen?"), call).line(format!("This deletes your customised copy: {path}"));
            if o["stale"] == true {
                c = c.line(format!("It was made for an older version of the app, so features added since may be missing from your {name} screen."));
            }
            vec![c.line("Its changes are lost; Jarvis can make them again on the new built-in.").labels("Delete and restore", "Keep my copy").danger().into_action()]
        }
        "sandbox_remove" | "sandbox_recreate" => {
            let name = a.req("sandbox");
            let sb = cx.sandbox(name).ok_or_else(|| format!("no sandbox named {name} in the list"))?;
            let ws = sb["workspace"].as_str().filter(|w| !w.is_empty());
            if a.name == "sandbox_remove" {
                let mut c = Confirm::new(format!("Remove {name}?"), Call::post(format!("/api/sandboxes/{}/rm", enc(name)), json!({}), format!("remove {name}")).timeout(300).tag("rm"))
                    .line(format!("Sandbox: {name} ({}).", if sb["chat"] == true { "a chat" } else { sb["agent"].as_str().unwrap_or("agent") }))
                    .line("This is irreversible: everything inside the sandbox is lost (installed packages, files outside its workspace, its thread records). Its terminals close.");
                if let Some(w) = ws {
                    c = c.line(format!("Its workspace folder stays on this machine: {w}"));
                }
                vec![c.labels("Remove", "Cancel").danger().into_action()]
            } else {
                let mut c = Confirm::new(format!("Recreate {name} with this sbx?"), Call::post(format!("/api/sandboxes/{}/recreate", enc(name)), json!({}), format!("recreate {name}")).timeout(1800).tag("recreate"))
                    .line(format!("Sandbox: {name}."));
                c = c.line(match ws {
                    Some(w) => format!("Its workspace folder is kept: {w}"),
                    None => "It has no workspace folder: nothing of it is kept.".to_string(),
                });
                vec![c
                    .line("Everything else in the sandbox is lost: files outside the workspace, installed packages, unpushed commits in other folders, its thread records.")
                    .labels("Recreate", "Cancel")
                    .danger()
                    .into_action()]
            }
        }
        "sandbox_duplicate" => {
            let (src, new) = (a.req("sandbox"), a.req("new_name").trim());
            if !valid_name(new) {
                return Err("lowercase letters, digits and hyphens only, starting and ending with a letter or digit".into());
            }
            vec![Action::CloseModal, Action::Call(Call::post(format!("/api/sandboxes/{}/duplicate", enc(src)), json!({ "new_name": new }), format!("duplicate {src} as {new}")).timeout(1800).tag("duplicate"))]
        }
        "sandbox_detach" => vec![Action::Call(Call::post(format!("/api/sandboxes/{}/detach", enc(a.req("sandbox"))), json!({}), format!("close {}'s terminals", a.req("sandbox"))))],
        other => return Err(format!("{other}: not a shell intent")),
    })
}

fn on_answer(_cx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
    let mut v = match r {
        Ok((c, body)) if (200..300).contains(&c) && body["ok"] != false => {
            // Every warning, in the daemon's order (a recreation may give several).
            let warn: Vec<&str> = body["warnings"].as_array().map(|w| w.iter().filter_map(J::as_str).collect()).unwrap_or_default();
            let kept = body["snapshot"].as_str().map(|t| format!(" (template {t} saved)")).unwrap_or_default();
            if warn.is_empty() {
                vec![Action::notice(format!("{}: done{kept}", call.what))]
            } else {
                vec![Action::error(format!("{}: done{kept}, but {}", call.what, warn.join("; ")))]
            }
        }
        Ok((c, body)) => vec![Action::error(format!("{}: {}", call.what, body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {c}"))))],
        Err(e) => vec![Action::error(format!("{}: {e}", call.what))],
    };
    if call.tag == "rm" || call.tag == "recreate" {
        v.push(Action::CloseModal);
    }
    v
}

/// When a window starts again: a number (unix seconds or milliseconds) as
/// "in 2 h 05 min", a text as it is.
fn resets(v: &J) -> Option<String> {
    if let Some(t) = v.as_str().filter(|t| !t.is_empty()) {
        return Some(format!("resets {t}"));
    }
    let n = v.as_f64()?;
    let at = if n > 1e12 { n / 1000.0 } else { n };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64();
    let mins = ((at - now) / 60.0).round().max(0.0) as u64;
    Some(match mins {
        0 => "resets now".into(),
        m if m < 60 => format!("resets in {m} min"),
        m if m < 48 * 60 => format!("resets in {} h {:02} min", m / 60, m % 60),
        m => format!("resets in {} days", m / (24 * 60)),
    })
}

/// A gauge's tooltip: whose windows they are, then each window's share and
/// when it resets (a reset that has passed reads "resets now").
fn usage_help(g: &crate::shell::bar::Gauge) -> String {
    use crate::shell::bar;
    let mut t = match g.id {
        bar::USAGE_CODEX => "Codex: the ChatGPT plan's limit as Codex reports it, for the whole account".to_string(),
        _ => format!("{}: share of the subscription windows used", g.name),
    };
    if g.windows.is_empty() {
        t.push_str(&format!("\n{}{}", bar::USAGE_NONE[..1].to_uppercase(), &bar::USAGE_NONE[1..]));
    }
    for w in &g.windows {
        let name = match (g.id, w.label.as_str()) {
            (bar::USAGE, "5h") => "5 hours",
            (bar::USAGE, "7d") => "7 days",
            (_, l) => l,
        };
        t.push_str(&format!("\n{name}: {} used", w.number()));
        if let Some(r) = resets(&w.resets_at) {
            t.push_str(&format!(", {r}"));
        }
    }
    t
}

fn extras(cx: &Ctx) -> Vec<Extra> {
    let mut v = vec![];
    // The usage gauges: Claude Code's, and Codex's when the daemon says a
    // Codex sandbox exists (`codex` an object). Plain facts, no intent.
    for g in crate::shell::bar::gauges(cx.get("usage")) {
        v.push(Extra {
            place: Place::Topbar,
            id: g.id.into(),
            label: g.label(),
            icon: Some(g.mark.into()),
            tone: if g.high() { "amber".into() } else { "muted".into() },
            help: usage_help(&g),
            count: None,
            intent: None,
        });
    }
    // Help is not in the top bar: the menu bar's Help menu has it on macOS
    // (main.rs), the shortcut below and the palette everywhere.
    for sb in cx.get("sandboxes").as_array().cloned().unwrap_or_default() {
        let name = sb["name"].as_str().unwrap_or("").to_string();
        v.push(Extra {
            place: Place::Sandbox(name.clone()),
            id: "more".into(),
            label: String::new(),
            icon: Some("more".into()),
            tone: "muted".into(),
            help: "Remove, duplicate, recreate…".into(),
            count: None,
            intent: Some(("open_modal".into(), json!({ "screen": "sandbox-actions", "arg": name }))),
        });
        // Recreate with kits, in the row's menu: only where the handler would
        // take it (a pending kit, not a chat, not unusable).
        if let Ok((_, kits)) = pending_kits(cx, &name) {
            v.push(Extra {
                place: Place::Sandbox(name.clone()),
                id: "recreate-kits".into(),
                label: "Recreate with kits…".into(),
                icon: Some("reload".into()),
                tone: "muted".into(),
                help: format!("{} not in {name} yet: {}. Recreating it adds {}", if kits.len() == 1 { "A kit is" } else { "Kits are" }, kits.join(", "), if kits.len() == 1 { "it" } else { "them" }),
                count: None,
                intent: Some(("sandbox_recreate_kits_show".into(), json!({ "sandbox": name }))),
            });
        }
        // Folders, one press from the sidebar's menu and the pane's bar: the
        // intent the Manage dialog's "Folders…" runs, on the sandboxes it
        // offers it for (one with a workspace folder). Adding and removing
        // stay the person's press inside the dialog (folders.rs).
        if sb["workspace"].as_str().is_some_and(|w| !w.is_empty()) {
            for place in [Place::Sandbox(name.clone()), Place::Pane(name.clone())] {
                v.push(Extra {
                    place,
                    id: "folders".into(),
                    label: "Folders".into(),
                    icon: Some("folder".into()),
                    tone: "muted".into(),
                    help: format!("The host folders {name} mounts: add one, read-only or read-write"),
                    count: None,
                    intent: Some(("folders_show".into(), json!({ "sandbox": name }))),
                });
            }
        }
    }
    v
}

fn standin(st: &mut Standin, method: &str, path: &str, body: &J) -> Option<(u16, J)> {
    if (method, path) == ("GET", "/api/usage") {
        let u = st.data["usage"].clone();
        return Some((200, if u.is_null() { json!({ "updated_ms": 0 }) } else { u }));
    }
    if (method, path) == ("GET", "/api/state") {
        let s = st.data["daemon_state"].clone();
        return Some((200, if s.is_null() { json!({ "versions": { "sbxw": "stand-in", "sbx": "0.54.0" } }) } else { s }));
    }
    if method != "POST" {
        return None;
    }
    let names = |d: &J| d["sandboxes"].as_array().map(|l| l.iter().filter_map(|s| s["name"].as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
    if let Some(c) = match_path("/api/sandboxes/{sandbox}/rm", path) {
        let n = c[0].1.clone();
        if !names(st.data).contains(&n) {
            return Some((404, json!({ "ok": false, "error": format!("no sandbox '{n}'") })));
        }
        if let Some(l) = st.data["sandboxes"].as_array_mut() {
            l.retain(|s| s["name"] != n.as_str());
        }
        return Some((200, json!({ "ok": true })));
    }
    if let Some(c) = match_path("/api/sandboxes/{sandbox}/duplicate", path) {
        let (src, new) = (c[0].1.clone(), body["new_name"].as_str().unwrap_or("").to_string());
        if names(st.data).contains(&new) {
            return Some((400, json!({ "ok": false, "error": format!("a sandbox named '{new}' already exists") })));
        }
        let Some(mut s) = st.data["sandboxes"].as_array().and_then(|l| l.iter().find(|s| s["name"] == src.as_str()).cloned()) else {
            return Some((404, json!({ "ok": false, "error": format!("no sandbox '{src}'") })));
        };
        s["name"] = new.into();
        s["status"] = "running".into();
        st.data["sandboxes"].as_array_mut().unwrap().push(s);
        return Some((200, json!({ "ok": true })));
    }
    if match_path("/api/sandboxes/{sandbox}/recreate", path).is_some() || match_path("/api/sandboxes/{sandbox}/detach", path).is_some() {
        return Some((200, json!({ "ok": true })));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> J {
        json!({ "sandboxes": [ { "name": "web-app", "agent": "claude", "status": "running", "workspace": "/Users/me/web" }, { "name": "chat-1", "agent": "claude", "status": "stopped", "chat": true } ],
                "usage": { "five_hour_pct": 42.4, "seven_day_pct": 81.0, "updated_ms": 1 } })
    }

    fn ask(name: &'static str, args: J) -> Asked {
        Asked { name, args: args.as_object().unwrap().clone() }
    }

    #[test]
    fn removing_and_recreating_are_the_core_dialog_with_the_lists_words() {
        let d = data();
        let cx = Ctx { data: &d };
        let a = act(&cx, &ask("sandbox_remove", json!({ "sandbox": "web-app" }))).unwrap();
        let [Action::Confirm(c)] = a.as_slice() else { panic!("{a:?}") };
        assert!(c.danger && c.lines.iter().any(|l| l.ends_with("/Users/me/web")));
        assert_eq!(c.call.path, "/api/sandboxes/web-app/rm");
        assert!(act(&cx, &ask("sandbox_remove", json!({ "sandbox": "ghost" }))).is_err());
        assert!(matches!(act(&cx, &ask("sandbox_recreate", json!({ "sandbox": "chat-1" }))).unwrap().as_slice(), [Action::Confirm(_)]));
        assert!(act(&cx, &ask("sandbox_duplicate", json!({ "sandbox": "web-app", "new_name": "Bad Name" }))).is_err());
        for s in INTENTS {
            assert_eq!(matches!(s.risk, Risk::Approval(_)), matches!(s.name, "sandbox_remove" | "sandbox_recreate" | "sandbox_recreate_kits" | "screen_restore"), "{}", s.name);
        }

        // Recreate with kits (fixtures/shell/sbx-057.json). Rule (sbx 0.57):
        // only for a row with a pending kit, never a chat or an unusable row;
        // the core's dialog names the sandbox, the kits and the tag saved
        // first, and says what is lost; the body carries `snapshot` only when
        // a template is asked for, never for a Codex sandbox.
        let d = crate::fixture::Fixture::load(&crate::fixture::dir().join("shell/sbx-057.json")).unwrap().raw;
        let cx = Ctx { data: &d };
        let confirm = |args: J| -> Confirm {
            let a = act(&cx, &ask("sandbox_recreate_kits", args)).unwrap();
            let [Action::Confirm(c)] = a.as_slice() else { panic!("{a:?}") };
            (**c).clone()
        };
        let c = confirm(json!({ "sandbox": "tidepool", "snapshot": " tidepool-before-kits " }));
        assert!(c.danger && c.title == "Recreate tidepool with its kits?" && c.confirm == "Recreate");
        assert_eq!(c.lines, ["Sandbox: tidepool.", "Kits to add: sbxw:codemap, acme/postgres.", "First saved as template tidepool-before-kits (its secrets are taken out first; this can take minutes).", RECREATE_LOSES]);
        assert_eq!((c.call.path.as_str(), &c.call.body, c.call.timeout), ("/api/sandboxes/tidepool/recreate", &json!({ "snapshot": "tidepool-before-kits" }), 1800), "with a snapshot");
        let c = confirm(json!({ "sandbox": "tidepool" }));
        assert_eq!(c.call.body, json!({}), "without a snapshot: an empty body");
        assert_eq!((c.lines[2].as_str(), c.warn.as_slice()), ("No template is saved first.", &[2usize][..]), "said as a warning");
        let c = confirm(json!({ "sandbox": "lantern", "snapshot": "lantern-v1" }));
        assert_eq!(c.call.body, json!({}), "a Codex sandbox cannot be saved as a template: the snapshot is dropped");
        assert_eq!(c.lines[1], "Kit to add: acme/redis.");
        for (args, why) in [
            (json!({ "sandbox": "pebble" }), "has no pending kit"),
            (json!({ "sandbox": "chat-quill" }), "is a chat sandbox"),
            (json!({ "sandbox": "moss" }), "is unusable"),
            (json!({ "sandbox": "ghost" }), "no sandbox named ghost"),
            (json!({ "sandbox": "tidepool", "snapshot": "-rf" }), "is not a template tag"),
            (json!({ "sandbox": "tidepool", "snapshot": "" }), "give the template a tag"),
        ] {
            for name in ["sandbox_recreate_kits", "sandbox_recreate_kits_show"] {
                if name.ends_with("_show") && args.get("snapshot").is_some() {
                    continue;
                }
                let e = act(&cx, &ask(name, args.clone())).unwrap_err();
                assert!(e.contains(why), "{name} {args}: {e}");
            }
        }
        // A hostile kit name is text in the dialog; one with a newline is refused.
        let mut h = d.clone();
        h["sandboxes"][0]["kits_pending"] = json!(["<b>kit</b> [[Done]]"]);
        let a = act(&Ctx { data: &h }, &ask("sandbox_recreate_kits", json!({ "sandbox": "tidepool" }))).unwrap();
        assert!(matches!(a.as_slice(), [Action::Confirm(c)] if c.lines[1] == "Kit to add: <b>kit</b> [[Done]]."), "{a:?}");
        h["sandboxes"][0]["kits_pending"] = json!(["kit\nSandbox: pebble."]);
        assert!(act(&Ctx { data: &h }, &ask("sandbox_recreate_kits", json!({ "sandbox": "tidepool" }))).unwrap_err().contains("will not show"));

        // The row's menu entry: where the handler takes it, nowhere else.
        let with: Vec<String> = extras(&cx).into_iter().filter(|e| e.id == "recreate-kits").map(|e| format!("{:?}", e.place)).collect();
        assert_eq!(with, [format!("{:?}", Place::Sandbox("tidepool".into())), format!("{:?}", Place::Sandbox("lantern".into()))]);

        // The dialog screen, from what the show intent sets: the kits, the
        // one line on what they are, what is lost, "Save a template first"
        // (not for Codex), and a button that only raises the intent.
        let dialog = |sb: &str, untick: bool, kits: Option<J>| {
            let mut d = d.clone();
            if let Some(k) = kits {
                d["sandboxes"][0]["kits_pending"] = k;
            }
            let a = act(&Ctx { data: &d }, &ask("sandbox_recreate_kits_show", json!({ "sandbox": sb }))).unwrap();
            let [Action::Set { key, value }, Action::OpenModal { screen, arg }] = a.as_slice() else { panic!("{a:?}") };
            assert_eq!((key.as_str(), screen.as_str(), arg), ("recreate_kits", "recreate-kits", &json!(sb)));
            let mut data = crate::fixture::screen_data(&d, &crate::fixture::AppView::default());
            data["recreate_kits"] = value.clone();
            data["app"]["modal"] = json!({ "screen": "recreate-kits", "arg": sb });
            let mut host = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
            host.load("recreate-kits", include_str!("../../screens/recreate-kits.luau")).unwrap();
            let find = crate::test_support::find_by_key_of;
            let mut tree = host.render(&data).unwrap();
            if untick {
                let b = find(&tree, "rk-save-box").expect("the checkbox");
                host.act(b.on.as_deref().unwrap(), &b.arg, &json!(false)).unwrap();
                tree = host.render(&data).unwrap();
            }
            let b = find(&tree, "rk-confirm").expect("the button");
            let asked = host.act(b.on.as_deref().unwrap(), &b.arg, &b.value).unwrap();
            (format!("{tree:?}"), find(&tree, "rk-save").is_some(), asked)
        };
        let (tree, save, asked) = dialog("tidepool", false, None);
        for t in ["sbxw:codemap", "acme/postgres", KITS_PENDING_ARE, RECREATE_LOSES, "Save a template first"] {
            assert!(tree.contains(t), "the dialog does not say {t}");
        }
        assert!(save);
        assert_eq!(asked, json!({ "kind": "intent", "name": "sandbox_recreate_kits", "args": { "sandbox": "tidepool", "snapshot": "tidepool-before-kits" } }), "ticked: the tag goes with the intent");
        let (_, _, asked) = dialog("tidepool", true, None);
        assert_eq!(asked["args"], json!({ "sandbox": "tidepool" }), "unticked: no snapshot");
        let (tree, save, asked) = dialog("lantern", false, None);
        assert!(!save && !tree.contains("Save a template first"), "Codex: no template offered");
        assert_eq!(asked["args"], json!({ "sandbox": "lantern" }));
        let (tree, _, _) = dialog("tidepool", false, Some(json!(["<b>kit</b> [[Done]]"])));
        assert!(tree.contains("<b>kit</b> [[Done]]"), "a hostile kit name is drawn as the text it is");

        // The answer: every warning and the template kept; a failed snapshot's sentence whole.
        let call = Call::post("/api/sandboxes/tidepool/recreate", json!({}), "recreate tidepool").tag("recreate");
        let v = on_answer(&cx, &call, Ok((200, json!({ "ok": true, "warnings": ["one", "two"], "snapshot": "t1" }))));
        assert!(matches!(&v[0], Action::Notice { text, error: true, .. } if text == "recreate tidepool: done (template t1 saved), but one; two"), "{v:?}");
        let v = on_answer(&cx, &call, Ok((500, json!({ "ok": false, "error": "Nothing was removed: the snapshot 't1' could not be saved: no space" }))));
        assert!(matches!(&v[0], Action::Notice { text, error: true, .. } if text == "recreate tidepool: Nothing was removed: the snapshot 't1' could not be saved: no space"), "{v:?}");
    }

    #[test]
    fn usage_shows_in_the_top_bar_and_turns_amber_high() {
        let d = data();
        let x = extras(&Ctx { data: &d });
        let u = x.iter().find(|e| e.id == "usage").unwrap();
        assert_eq!((u.label.as_str(), u.tone.as_str(), u.icon.as_deref()), ("Claude Code 5h 42% · 7d 81%", "amber", Some("mark-claude")));
        assert!(u.help.starts_with("Claude Code: share of the subscription windows used\n5 hours: 42% used") && u.help.contains("\n7 days: 81% used"), "{}", u.help);
        assert!(x.iter().all(|e| e.id != "usage-codex"), "no `codex` key: no Codex gauge");
        let d = json!({ "sandboxes": [], "usage": { "updated_ms": 0 } });
        assert!(extras(&Ctx { data: &d }).iter().all(|e| !e.id.starts_with("usage")));
        // Codex's gauge, with Claude Code's hidden: its words, its help with
        // the daemon's label as text and each reset (one long past, one unknown).
        let d = json!({ "sandboxes": [], "usage": { "updated_ms": 0, "codex": { "read_at": 1, "windows": [
            { "minutes": 300, "label": "5-hour", "pct": 12.0, "resets_at": 1000 },
            { "minutes": 10080, "label": "<i>Weekly</i>", "pct": 15.4, "resets_at": null } ] } } });
        let x = extras(&Ctx { data: &d });
        let ids: Vec<&str> = x.iter().filter(|e| e.place == Place::Topbar).map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["usage-codex"]);
        let c = &x[0];
        assert_eq!((c.label.as_str(), c.tone.as_str(), c.icon.as_deref(), c.intent.is_none()), ("Codex 5-hour 12% · <i>Weekly</i> 15%", "muted", Some("mark-openai"), true));
        assert_eq!(c.help, "Codex: the ChatGPT plan's limit as Codex reports it, for the whole account\n5-hour: 12% used, resets now\n<i>Weekly</i>: 15% used");
        // No window yet; `codex` null: no gauge.
        let d = json!({ "sandboxes": [], "usage": { "codex": { "windows": [], "read_at": null } } });
        let x = extras(&Ctx { data: &d });
        assert_eq!((x[0].label.as_str(), x[0].help.as_str()), ("Codex not reported yet", "Codex: the ChatGPT plan's limit as Codex reports it, for the whole account\nNot reported yet"));
        let d = json!({ "sandboxes": [], "usage": { "codex": null } });
        assert!(extras(&Ctx { data: &d }).is_empty());
    }
}
