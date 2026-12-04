//! A sandbox's Folders dialog (`assets/js/folders.js`): what it mounts
//! (`GET /api/sandboxes/:name/folders`), and a host folder added to it,
//! read-only or read-write (`POST .../folders/add`, `sbx mount`, sbx 0.54),
//! or removed again (`POST .../folders/rm`, `sbx umount`). The daemon checks
//! a folder as the create dialog's are; its refusal, or sbx's, is shown in
//! the dialog as it comes.
//!
//! This is the person granting a sandbox a host folder: adding and removing
//! are [`Risk::Press`], run only from the person's own press on this
//! feature's screen. No other screen, the palette, a notice, a feature's
//! chain or Jarvis reaches them.

use super::*;
use crate::intent::{Arg, Risk, Spec};
use serde_json::json;

pub const FEATURE: Feature = Feature {
    name: "folders",
    screens: &[ScreenDecl { name: "folders", src: include_str!("../../screens/folders.luau"), slot: Slot::Modal { width: 600.0, light_dismiss: false } }],
    intents: INTENTS,
    act,
    on_answer: Some(on_answer),
    standin: Some(standin),
    ..Feature::EMPTY
};

const INTENTS: &[Spec] = &[
    Spec { name: "folders_show", risk: Risk::Direct, args: &[("sandbox", Arg::Str, true)], doc: "Opens a sandbox's Folders dialog and reads what it mounts: its workspace, the folders it was created with, the ones added since." },
    Spec { name: "folders_pick", risk: Risk::Direct, args: &[("sandbox", Arg::Str, true)], doc: "Opens the system's folder picker (a sandbox on this machine); the folder chosen fills the dialog's host path. Nothing is mounted." },
    Spec {
        name: "folders_add",
        risk: Risk::Press,
        args: &[("sandbox", Arg::Str, true), ("path", Arg::Str, true), ("target", Arg::Text, false), ("readonly", Arg::Bool, false)],
        doc: "Mounts host folder `path` in the running sandbox (`sbx mount`), at `target` inside (none: the same path), read-only unless `readonly` is false: only from the person's own press on the Folders dialog (the core refuses any other origin). The daemon checks it as the create dialog's folders first.",
    },
    Spec {
        name: "folders_remove",
        risk: Risk::Press,
        args: &[("sandbox", Arg::Str, true), ("path", Arg::Str, true), ("target", Arg::Text, false)],
        doc: "Unmounts a folder the Folders dialog added (`sbx umount`, the sandbox running or stopped), `path` and `target` as listed: only from the person's own press on the Folders dialog.",
    },
];

/// How long the system's folder picker may stay open (the create dialog's).
const PICK_SECS: u64 = 600;

fn url(sb: &str, tail: &str) -> String {
    format!("/api/sandboxes/{}/folders{tail}", crate::client::enc(sb))
}

fn act(cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    let sb = a.req("sandbox");
    cx.sandbox(sb).ok_or_else(|| format!("no sandbox named {sb} in the list"))?;
    let shown = || cx.get("folders").clone();
    Ok(match a.name {
        "folders_show" => vec![
            Action::Set { key: "folders".into(), value: json!({ "sandbox": sb, "loading": true }) },
            Action::OpenModal { screen: "folders".into(), arg: J::String(sb.into()) },
            Action::Call(Call::get(url(sb, ""), format!("read the folders of {sb}")).tag("list")),
        ],
        "folders_pick" => vec![Action::Call(Call::post("/api/fs/pick", json!({}), "open the folder picker").timeout(PICK_SECS).tag(&format!("pick:{sb}")))],
        "folders_add" => {
            let mut body = json!({ "path": a.req("path").trim(), "readonly": a.b("readonly") != Some(false) });
            if let Some(t) = a.s("target").map(str::trim).filter(|t| !t.is_empty()) {
                body["target"] = J::String(t.into());
            }
            let mut cur = shown();
            cur["busy"] = J::Bool(true);
            vec![Action::Set { key: "folders".into(), value: cur }, Action::Call(Call::post(url(sb, "/add"), body, format!("add a folder to {sb}")).tag("add").quiet())]
        }
        "folders_remove" => {
            let mut body = json!({ "path": a.req("path") });
            if let Some(t) = a.s("target").filter(|t| !t.is_empty()) {
                body["target"] = J::String(t.into());
            }
            vec![Action::Call(Call::post(url(sb, "/rm"), body, format!("remove a folder from {sb}")).tag("rm").quiet())]
        }
        other => return Err(format!("{other}: not a folders intent")),
    })
}

/// The answer goes in `data.folders`: `{sandbox, loading, busy, folders,
/// running, local, cannot_add, error, picked: {seq, path}, done}`. `done`
/// counts the folders added, so the screen empties its fields after one;
/// `picked` is the folder the system's picker gave, for its host path.
fn on_answer(cx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
    let mut cur = cx.get("folders").clone();
    let shown = cur["sandbox"].as_str().unwrap_or("").to_string();
    let error = |c: u16, b: &J| J::String(b["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {c}")));
    if let Some(sb) = call.tag.strip_prefix("pick:") {
        // Picked for a dialog that moved on: dropped. Cancelled: nothing said.
        if sb != shown {
            return vec![];
        }
        match r {
            Ok((c, b)) if (200..300).contains(&c) && b["ok"] == true && b["path"].is_string() => {
                cur["picked"] = json!({ "seq": cur["picked"]["seq"].as_u64().unwrap_or(0) + 1, "path": b["path"] });
            }
            Ok((_, b)) if b["cancelled"] == true => return vec![],
            Ok((c, b)) => cur["error"] = error(c, &b),
            Err(e) => cur["error"] = J::String(e),
        }
        return vec![Action::Set { key: "folders".into(), value: cur }];
    }
    let base = call.path.trim_end_matches("/add").trim_end_matches("/rm");
    let sb = match_path("/api/sandboxes/{sandbox}/folders", base).and_then(|c| c.into_iter().next()).map(|c| c.1).unwrap_or_default();
    // A slow answer for a sandbox the dialog no longer shows is dropped.
    if sb != shown {
        return vec![];
    }
    cur["loading"] = J::Bool(false);
    cur["busy"] = J::Bool(false);
    let mut out = vec![];
    match r {
        Ok((c, b)) if (200..300).contains(&c) && b["ok"] != false => {
            for k in ["folders", "running", "local", "cannot_add"] {
                cur[k] = b[k].clone();
            }
            cur["error"] = J::Null;
            match call.tag.as_str() {
                "add" => {
                    cur["done"] = json!(cur["done"].as_u64().unwrap_or(0) + 1);
                    out.push(Action::notice(format!("Folder added to {sb}")));
                }
                "rm" => out.push(Action::notice(format!("Folder removed from {sb}"))),
                _ => {}
            }
        }
        Ok((c, b)) => cur["error"] = error(c, &b),
        Err(e) => cur["error"] = J::String(e),
    }
    out.insert(0, Action::Set { key: "folders".into(), value: cur });
    out
}

// Fixture key `folders_answers`: per sandbox, the daemon's answer (`{ok,
// folders, running, local, cannot_add}`); a sandbox without one lists its
// workspace alone, running, on this machine. Adding refuses what the answer's
// `cannot_add` says, a path that is not absolute, a folder listed already
// and one nested with another, in the daemon's words; the rest is kept.
fn standin(st: &mut Standin, method: &str, path: &str, body: &J) -> Option<(u16, J)> {
    let p = path.split('?').next().unwrap_or(path);
    let (sb, tail) = ["/add", "/rm", ""].iter().find_map(|t| p.strip_suffix(t).and_then(|q| match_path("/api/sandboxes/{sandbox}/folders", q)).map(|c| (c[0].1.clone(), *t)))?;
    if st.data["folders_answers"][sb.as_str()].is_null() {
        let ws = st.data["sandboxes"].as_array()?.iter().find(|s| s["name"] == sb.as_str())?["workspace"].clone();
        let folders: Vec<J> = ws.as_str().map(|w| json!({ "path": w, "readonly": false, "origin": "workspace", "line": format!("mount (read-write): {w}") })).into_iter().collect();
        st.data["folders_answers"][sb.as_str()] = json!({ "ok": true, "folders": folders, "running": true, "local": true });
    }
    let refuse = |why: String| Some((400, json!({ "ok": false, "error": why })));
    let it = &mut st.data["folders_answers"][sb.as_str()];
    match (method, tail) {
        ("GET", "") => Some((200, it.clone())),
        ("POST", "/add") => {
            if let Some(why) = it["cannot_add"].as_str() {
                return refuse(why.to_string());
            }
            let p = body["path"].as_str().unwrap_or("").trim().trim_end_matches('/').to_string();
            if !p.starts_with('/') {
                return refuse(format!("{p}: give the folder's full path, starting with /"));
            }
            for f in it["folders"].as_array().into_iter().flatten() {
                let o = f["path"].as_str().unwrap_or("");
                if o == p {
                    return refuse(format!("{p} is already mounted in this sandbox"));
                }
                if p.starts_with(&format!("{o}/")) || o.starts_with(&format!("{p}/")) {
                    return refuse(format!("{p} and {o} are nested: sbx mounts only the outer one, so the inner one gets its mode. Pick sibling folders, or only the outer one"));
                }
            }
            let readonly = body["readonly"] != false;
            let target = body["target"].as_str().filter(|t| !t.is_empty() && *t != p);
            let mode = if readonly { "read-only" } else { "read-write" };
            let line = match target {
                Some(t) => format!("mount ({mode}): {p} at {t}"),
                None => format!("mount ({mode}): {p}"),
            };
            let mut f = json!({ "path": p, "readonly": readonly, "origin": "added", "line": line });
            if let Some(t) = target {
                f["target"] = J::String(t.into());
            }
            it["folders"].as_array_mut()?.push(f);
            Some((200, it.clone()))
        }
        ("POST", "/rm") => {
            let p = body["path"].as_str().unwrap_or("");
            let list = it["folders"].as_array_mut()?;
            match list.iter().position(|f| f["origin"] == "added" && f["path"] == p && f["target"].as_str() == body["target"].as_str()) {
                Some(i) => {
                    list.remove(i);
                    Some((200, it.clone()))
                }
                None => refuse(format!("{p} was not added from the Folders dialog: only those are removed there. A folder the sandbox was created with stays until it is created again")),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{App, Args};

    const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/folders/basic.json");

    /// The dialog's round trip on the stand-in (list, add read-only and
    /// read-write, the daemon's refusals, remove), its answers landing only
    /// for the sandbox shown, and the core's rule: adding and removing run
    /// only from the person's own press on this screen.
    #[test]
    fn folders_are_listed_added_and_removed_only_from_a_press_on_the_dialog() {
        let mut d = crate::fixture::Fixture::load(std::path::Path::new(FIXTURE)).unwrap().raw;
        let mut ev = |_: &str, _: J| {};
        let mut ask = |m: &str, p: &str, b: J| answer_from(&mut d, m, p, &b, &mut ev);
        let (c, b) = ask("GET", "/api/sandboxes/web-app/folders", J::Null);
        assert_eq!((c, b["folders"].as_array().map(Vec::len)), (200, Some(2)), "the workspace and a creation folder: {b}");
        let (c, b) = ask("POST", "/api/sandboxes/web-app/folders/add", json!({ "path": "/data", "readonly": true }));
        assert_eq!(c, 200, "{b}");
        let (_, b) = ask("POST", "/api/sandboxes/web-app/folders/add", json!({ "path": "/proj/more", "target": "/workspace/more", "readonly": false }));
        let added: Vec<_> = b["folders"].as_array().unwrap().iter().filter(|f| f["origin"] == "added").map(|f| (f["path"].clone(), f["target"].clone(), f["readonly"].clone())).collect();
        assert_eq!(added, [(json!("/data"), J::Null, json!(true)), (json!("/proj/more"), json!("/workspace/more"), json!(false))]);
        for (body, why) in [
            (json!({ "path": "/data" }), "already mounted"),
            (json!({ "path": "/proj/web/src" }), "are nested"),
            (json!({ "path": "data" }), "full path"),
        ] {
            let (c, b) = ask("POST", "/api/sandboxes/web-app/folders/add", body.clone());
            assert!(c == 400 && b["error"].as_str().is_some_and(|e| e.contains(why)), "{body}: {c} {b}");
        }
        let (c, b) = ask("POST", "/api/sandboxes/docs/folders/add", json!({ "path": "/data" }));
        assert!(c == 400 && b["error"].as_str().is_some_and(|e| e.contains("is not running")), "a stopped sandbox: {b}");
        let (c, _) = ask("POST", "/api/sandboxes/web-app/folders/rm", json!({ "path": "/proj/more", "target": "/workspace/more" }));
        assert_eq!(c, 200);
        let (c, b) = ask("POST", "/api/sandboxes/web-app/folders/rm", json!({ "path": "/proj/docs" }));
        assert!(c == 400 && b["error"].as_str().is_some_and(|e| e.contains("was not added")), "{b}");

        // What the intents ask, and where the answers go.
        d["folders"] = json!({ "sandbox": "web-app", "loading": true });
        let cx = Ctx { data: &d };
        let asked = |name: &'static str, args: J| Asked { name, args: args.as_object().cloned().unwrap_or_default() };
        let acts = act(&cx, &asked("folders_add", json!({ "sandbox": "web-app", "path": " /data ", "target": "" }))).unwrap();
        let Action::Call(add) = &acts[1] else { panic!("{acts:?}") };
        assert_eq!((add.path.as_str(), &add.body), ("/api/sandboxes/web-app/folders/add", &json!({ "path": "/data", "readonly": true })), "read-only unless switched off");
        let acts = act(&cx, &asked("folders_remove", json!({ "sandbox": "web-app", "path": "/proj/more", "target": "/workspace/more" }))).unwrap();
        let Action::Call(rm) = &acts[0] else { panic!("{acts:?}") };
        assert_eq!(rm.body, json!({ "path": "/proj/more", "target": "/workspace/more" }));
        let a = on_answer(&cx, add, Ok((200, json!({ "ok": true, "folders": [], "running": true, "local": true }))));
        assert!(matches!(&a[0], Action::Set { value, .. } if value["done"] == 1 && value["loading"] == false), "{a:?}");
        let a = on_answer(&cx, add, Ok((400, json!({ "ok": false, "error": "sbx: mount policy denies /data" }))));
        assert!(matches!(&a[0], Action::Set { value, .. } if value["error"] == "sbx: mount policy denies /data"), "sbx's words, as they come");
        let pick = Call::post("/api/fs/pick", json!({}), "pick").tag("pick:web-app");
        let a = on_answer(&cx, &pick, Ok((200, json!({ "ok": true, "path": "/proj/picked" }))));
        assert!(matches!(&a[0], Action::Set { value, .. } if value["picked"] == json!({ "seq": 1, "path": "/proj/picked" })));
        assert!(on_answer(&cx, &pick, Ok((200, json!({ "cancelled": true })))).is_empty());
        let other = Call::get("/api/sandboxes/docs/folders", "x").tag("list");
        assert!(on_answer(&cx, &other, Ok((200, json!({ "ok": true })))).is_empty(), "not the sandbox shown");

        // From anywhere but the person's press on the Folders dialog: refused
        // before the feature runs. From it: run.
        let mut app = App::new(Args { fixture: Some(FIXTURE.into()), ..Args::default() });
        let add = crate::intent::parse(&json!({ "kind": "intent", "name": "folders_add", "args": { "sandbox": "web-app", "path": "/data" } })).unwrap();
        for from in ["feature:folders", "notice", "palette", "keys", "sandbox-actions", "jarvis"] {
            app.notice = None;
            for i in add.clone() {
                app.run_intent(from, i);
            }
            let n = app.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default();
            assert!(n.contains("runs only from your own press"), "{from}: {n:?}");
            assert!(app.screen_data()["folders"]["busy"].is_null(), "{from}: the feature never ran");
        }
        app.notice = None;
        for i in add {
            app.run_intent("folders", i);
        }
        assert!(!app.notice.as_ref().is_some_and(|n| n.0.contains("runs only")), "{:?}", app.notice);
        assert_eq!(app.screen_data()["folders"]["busy"], true, "the press on its own screen runs it");
    }
}
