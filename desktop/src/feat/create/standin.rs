//! The stand-in daemon's create routes (`src/bin/standin.rs`): a small
//! folder tree, favourites, the carve preview, and bring-ups that report
//! their steps on the stream as the daemon does, so a whole creation runs
//! with no sbx.
//!
//! Fixture keys (all optional), in the fixture's `daemon` object:
//! * `fs_tree`: `{folder: [sub-folder names]}` (default: a small tree under `/home/you`);
//! * keys in their route's shape: `favourites` (`GET /api/fs/favourites`),
//!   `kit_mounts` (`GET /api/kit-mounts`), `template_status` (with its
//!   `agents`, the create dialog's Agent control; a created sandbox is
//!   listed with the `agent` its request named); `remote_hosts`
//!   is desktop-setup's Data (`GET /api/remote-hosts`, `{ok, hosts}`), served
//!   by the core, not here;
//! * `create_consent`: `{config, grants}`: a create is refused with 409
//!   until those exact lines come back as `approved`;
//! * `create_fail`: `{name: reason}`: that bring-up fails once at its kits
//!   step, then works on Retry;
//! * `create_denied`: `{name: {hosts, step, kit}}`: at its kits step sbx
//!   denies each of `hosts` that no allow rule of the stand-in's network
//!   policy (`policy[name]`, or a rule for every sandbox) lets through: a
//!   `denied` event (sbx 0.54), then for `step` `create` the bring-up fails
//!   (the sandbox does not exist: the allow is every sandbox's), for `kits`
//!   it ends ready with a warning (the sandbox exists). A create of a name
//!   listed here adopts the existing sandbox, as the daemon does;
//! * `create_step_ms`: how long each step takes (default 350).

use super::super::Standin;
use serde_json::{json, Value as J};
use std::time::Duration;

/// Each step of a stand-in bring-up takes this long.
pub const STEP: Duration = Duration::from_millis(350);
pub const HOME: &str = "/home/you";

fn default_tree() -> J {
    json!({
        "/home/you": ["dev", "notes"],
        "/home/you/dev": ["docs", "shop"],
        "/home/you/dev/shop": ["backend", "frontend", "secrets"],
        "/home/you/dev/shop/backend": ["src"],
        "/home/you/dev/shop/frontend": ["src"],
        "/home/you/dev/docs": [],
        "/home/you/notes": [],
    })
}

fn query(path: &str) -> (&str, Vec<(String, String)>) {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let kv = q
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let (k, v) = s.split_once('=').unwrap_or((s, ""));
            (k.to_string(), decode(v))
        })
        .collect();
    (p, kv)
}

fn decode(s: &str) -> String {
    crate::pct::decode(s, true)
}

/// `{ok, favourites: [{path, name, missing}]}`, `missing` checked against the tree.
fn favourites(d: &J) -> J {
    let tree = d.get("fs_tree").cloned().unwrap_or_else(default_tree);
    let list: Vec<J> = d["favourites"]["favourites"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|f| f["path"].as_str())
        .map(|p| json!({ "path": p, "name": p.rsplit('/').next().unwrap_or(p), "missing": tree.get(p).is_none() }))
        .collect();
    json!({ "ok": true, "favourites": list })
}

/// The create routes; `None` for any other.
pub fn route(s: &mut Standin, method: &str, path: &str, body: &J) -> Option<(u16, J)> {
    let (p, q) = query(path);
    let arg = |k: &str| q.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    Some(match (method, p) {
        ("GET", "/api/fs") => {
            let tree = s.data.get("fs_tree").cloned().unwrap_or_else(default_tree);
            let dir = arg("path").unwrap_or_else(|| HOME.into());
            let dir = dir.trim_end_matches('/').to_string();
            let Some(kids) = tree.get(&dir).and_then(J::as_array) else { return Some((200, json!({ "path": dir, "parent": parent(&dir), "entries": [] }))) };
            let entries: Vec<J> = kids.iter().filter_map(J::as_str).map(|k| json!({ "name": k, "path": format!("{dir}/{k}") })).collect();
            (200, json!({ "path": dir, "parent": parent(&dir), "entries": entries }))
        }
        ("POST", "/api/fs/pick") => (200, json!({ "ok": true, "path": format!("{HOME}/dev/docs") })),
        ("GET", "/api/fs/favourites") => (200, favourites(s.data)),
        ("POST", "/api/fs/favourites") => {
            let path = body["path"].as_str().unwrap_or("").to_string();
            let tree = s.data.get("fs_tree").cloned().unwrap_or_else(default_tree);
            if body["favourite"] == true && tree.get(&path).is_none() {
                return Some((400, json!({ "ok": false, "error": format!("'{path}' is not a folder") })));
            }
            let mut list: Vec<J> = s.data["favourites"]["favourites"].as_array().cloned().unwrap_or_default();
            list.retain(|x| x["path"] != path.as_str());
            if body["favourite"] == true {
                list.push(json!({ "path": path }));
            }
            s.data["favourites"] = json!({ "ok": true, "favourites": list });
            (200, favourites(s.data))
        }
        ("GET", "/api/kit-mounts") => (200, s.data.get("kit_mounts").cloned().unwrap_or(json!({ "mounts": [] }))),
        ("GET", "/api/template/status") => (200, s.data.get("template_status").cloned().unwrap_or(json!({ "auto": false }))),
        ("POST", "/api/carve/preview") => (200, preview(s.data, body)),
        ("POST", "/api/sandboxes/create") => bring_up(s, body, false),
        ("POST", "/api/sandboxes/chat") => bring_up(s, body, true),
        _ => return None,
    })
}

fn parent(dir: &str) -> J {
    match dir.rfind('/') {
        Some(0) if dir.len() > 1 => "/".into(),
        Some(i) if i > 0 => dir[..i].into(),
        _ => J::Null,
    }
}

/// Strict restrictions hide the files next to them; one outside the
/// workspace is refused, as the daemon's planner does.
fn preview(d: &J, b: &J) -> J {
    let main = b["path"].as_str().unwrap_or("");
    let mut unshared = vec![];
    for c in b["carve"].as_array().cloned().unwrap_or_default() {
        let p = c["path"].as_str().unwrap_or("");
        let ok_parent = std::iter::once(main.to_string()).chain(b["mounts"].as_array().cloned().unwrap_or_default().iter().filter(|m| m["readonly"] == false).filter_map(|m| m["path"].as_str().map(str::to_string))).any(|r| super::model::inside(p, &r));
        if !ok_parent {
            return json!({ "ok": false, "error": format!("{p} is not inside a read-write folder of this sandbox") });
        }
        if c["enforce"] == "strict" {
            let dir = &p[..p.rfind('/').unwrap_or(0)];
            unshared.push(format!("{dir}/README.md"));
        }
    }
    let _ = d;
    json!({ "ok": true, "mounts": [{ "host": main, "target": main, "readonly": false, "mask": false }], "unshared": unshared, "warnings": [], "stub": false })
}

fn bring_up(s: &mut Standin, b: &J, chat: bool) -> (u16, J) {
    let name = b["name"].as_str().unwrap_or("").to_string();
    if !super::model::valid_name(name.rsplit('~').next().unwrap_or("")) {
        return (400, json!({ "ok": false, "error": format!("'{name}' is not a valid sandbox name") }));
    }
    let adopt = s.data["create_denied"][&name].is_object();
    if !adopt && s.data["sandboxes"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == name.as_str())) {
        return (400, json!({ "ok": false, "error": format!("a sandbox named {name} already exists") }));
    }
    if !chat {
        if let Some(c) = s.data.get("create_consent").cloned() {
            if b["approved"] != c["grants"] {
                return (409, json!({ "ok": false, "error": "this sandbox's sbxw.toml asks for host access not approved yet", "consent": c }));
            }
        }
    }
    let mut steps = vec![("workspace", "Prepare the workspace"), ("create", "Create the sandbox"), ("boot", "Start it"), ("kits", "Install kits")];
    if !chat && b["ports"].as_array().is_some_and(|p| !p.is_empty()) {
        steps.push(("ports", "Publish ports"));
    }
    let ev = |kind: J| {
        let mut v = json!({ "sandbox": name });
        v.as_object_mut().unwrap().extend(kind.as_object().unwrap().clone());
        v
    };
    let ms = s.data["create_step_ms"].as_u64().unwrap_or(STEP.as_millis() as u64);
    s.publish_after(0, "provision", ev(json!({ "kind": "plan", "steps": steps.iter().map(|(i, l)| json!({ "id": i, "label": l })).collect::<Vec<_>>() })));
    let fail = s.data["create_fail"][&name].as_str().map(str::to_string);
    for (id, _) in &steps {
        s.publish_after(ms, "provision", ev(json!({ "kind": "started", "id": id })));
        if *id == "create" {
            s.publish_after(ms / 2, "provision", ev(json!({ "kind": "detail", "text": "Pulling image docker/sandbox-templates:claude-code 63%" })));
        }
        if *id == "kits" {
            let denied = s.data["create_denied"][&name].clone();
            let left = not_allowed(s.data, &name, &denied["hosts"]);
            if !left.is_empty() {
                let create = denied["step"] == "create";
                let kit = denied["kit"].as_str().unwrap_or("sbxw:agent-skills").to_string();
                let message = format!("`sbx kit add {name} {kit}` exited with status 1: network access denied for {}", left.join(", "));
                s.publish_after(ms, "provision", ev(json!({ "kind": "denied", "step": if create { "create" } else { "kits" }, "kit": if create { J::Null } else { kit.clone().into() },
                    "hosts": left, "source": "sbx", "exists": !create, "allow_scope": if create { "global" } else { "sandbox" }, "message": message })));
                if create {
                    s.publish_after(0, "provision", ev(json!({ "kind": "done", "error": message })));
                    return (502, json!({ "ok": false, "error": message }));
                }
                let warning = format!("kit {kit} not installed: {message}");
                s.publish_after(0, "provision", ev(json!({ "kind": "warning", "text": warning })));
                s.publish_after(ms, "provision", ev(json!({ "kind": "done" })));
                add_sandbox(s.data, &name, b, chat);
                return (200, json!({ "ok": true, "warnings": [warning] }));
            }
            if let Some(why) = &fail {
                s.data["create_fail"].as_object_mut().unwrap().remove(&name);
                s.publish_after(ms, "provision", ev(json!({ "kind": "done", "error": why })));
                return (502, json!({ "ok": false, "error": why }));
            }
        }
    }
    // The daemon's timing summary on its `done` (an older daemon sends none).
    s.publish_after(ms, "provision", ev(json!({ "kind": "done", "summary": "ready in 4.0 s: create 2.0 s, boot 1.0 s, kits 1.0 s" })));
    add_sandbox(s.data, &name, b, chat);
    let mut out = json!({ "ok": true, "warnings": [] });
    if chat {
        out["name"] = name.into();
    }
    (200, out)
}

/// The new sandbox in the list (once: an adopted one is there already).
fn add_sandbox(data: &mut J, name: &str, b: &J, chat: bool) {
    let ws = if chat { format!("/tmp/sbxw-chat/{name}") } else { b["path"].as_str().unwrap_or("").to_string() };
    if let Some(a) = data["sandboxes"].as_array_mut() {
        if !a.iter().any(|x| x["name"] == name) {
            // The agent asked for (the dialog's control), else Claude Code.
            a.push(json!({ "name": name, "agent": b["agent"].as_str().unwrap_or("claude"), "status": "running", "workspace": ws, "chat": chat }));
        }
    }
}

/// The hosts no allow rule of the stand-in's policy lets `sandbox` reach:
/// its own rules (`policy[sandbox]`), or any sandbox's rule for every sandbox.
fn not_allowed(data: &J, sandbox: &str, hosts: &J) -> Vec<String> {
    let allowed = |h: &str| {
        data["policy"].as_object().into_iter().flat_map(|m| m.iter()).any(|(sb, p)| {
            p["rules"]["rows"].as_array().into_iter().flatten().any(|r| r[5] == h && r[4] == "allow" && (sb == sandbox || r[3] == "all"))
        })
    };
    hosts.as_array().into_iter().flatten().filter_map(J::as_str).filter(|h| !allowed(h)).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(data: &mut J, method: &str, path: &str, body: J) -> ((u16, J), Vec<J>) {
        let mut evs = vec![];
        let r = {
            let mut publish = |_: &str, v: J| evs.push(v);
            crate::feat::answer_from(data, method, path, &body, &mut publish)
        };
        (r, evs)
    }

    #[test]
    fn folders_and_favourites() {
        let mut d = json!({ "sandboxes": [] });
        let ((_, v), _) = run(&mut d, "GET", "/api/fs", J::Null);
        assert_eq!(v["path"], HOME);
        assert_eq!(v["entries"][0]["path"], "/home/you/dev");
        let ((_, v), _) = run(&mut d, "GET", "/api/fs?path=%2Fhome%2Fyou%2Fdev%2Fshop", J::Null);
        assert_eq!(v["entries"].as_array().unwrap().len(), 3);
        assert_eq!(v["parent"], "/home/you/dev");
        let ((s, _), _) = run(&mut d, "POST", "/api/fs/favourites", json!({ "path": "/nope", "favourite": true }));
        assert_eq!(s, 400);
        let ((_, v), _) = run(&mut d, "POST", "/api/fs/favourites", json!({ "path": "/home/you/dev", "favourite": true }));
        assert_eq!(v["favourites"][0]["name"], "dev");
    }

    #[test]
    fn a_bring_up_reports_its_steps_and_can_fail_once() {
        let mut d = json!({ "sandboxes": [], "create_fail": { "web": "sbx: no space left on device" }, "create_consent": { "config": "/w/sbxw.toml", "grants": ["mount /etc"] } });
        let ((s, v), _) = run(&mut d, "POST", "/api/sandboxes/create", json!({ "name": "web", "path": "/w", "approved": [] }));
        assert_eq!((s, v["consent"]["grants"][0].as_str()), (409, Some("mount /etc")));
        let ((s, v), evs) = run(&mut d, "POST", "/api/sandboxes/create", json!({ "name": "web", "path": "/w", "approved": ["mount /etc"] }));
        assert_eq!((s, v["error"].as_str()), (502, Some("sbx: no space left on device")));
        assert_eq!(evs.last().unwrap()["kind"], "done");
        let ((s, _), evs) = run(&mut d, "POST", "/api/sandboxes/create", json!({ "name": "web", "path": "/w", "approved": ["mount /etc"] }));
        assert_eq!(s, 200);
        assert_eq!(evs[0]["kind"], "plan");
        assert_eq!(d["sandboxes"][0]["name"], "web");
        let ((s, v), _) = run(&mut d, "POST", "/api/sandboxes/create", json!({ "name": "web", "path": "/w", "approved": ["mount /etc"] }));
        assert!(s == 400 && v["error"].as_str().unwrap().contains("already exists"));
    }
}
