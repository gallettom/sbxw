//! Templates: the web UI's Templates dialog (`assets/js/templates.js`). The
//! saved templates (`GET /api/templates`, `sbx template ls` with sbxw's own
//! records), disk usage (`GET /api/disk-usage`, `sbx df`), save a sandbox as a
//! template, remove one. Volumes (`GET /api/volumes`, `sbx volume ls`, sbx
//! 0.56): the local volumes each sandbox name holds; those of a name whose
//! sandbox is gone can be removed (`POST /api/volumes/rm`).
//!
//! Saving is direct, as in the web UI (the daemon takes the sandbox's secrets
//! out first; it can take minutes). Removing asks first in the web UI, so here
//! it is of risk Approval: the core's dialog names the tag the daemon listed,
//! and says what happens to sandboxes made from it. Removing a name's volumes
//! is of risk Approval too: the dialog names the sandbox and every volume, as
//! the daemon listed them (never as a screen sent them), and says the data
//! cannot be recovered. Refused while the sandbox exists.

use super::*;
use crate::intent::{Arg, Risk, Spec};
use serde_json::json;

pub const FEATURE: Feature = Feature {
    name: "templates",
    data: &[
        Data { key: "templates", path: "/api/templates", on: &[], every: 0, lazy: true },
        Data { key: "disk_usage", path: "/api/disk-usage", on: &[], every: 0, lazy: true },
        Data { key: "volumes", path: "/api/volumes", on: &[], every: 0, lazy: true },
    ],
    screens: &[ScreenDecl { name: "templates", src: include_str!("../../screens/templates.luau"), slot: Slot::Modal { width: 560.0, light_dismiss: false } }],
    intents: INTENTS,
    act,
    on_answer: Some(on_answer),
    extras: Some(extras),
    standin: Some(standin),
    ..Feature::EMPTY
};

/// Its direct entry: the rail's configure zone, after Kits (the palette lists
/// it from the same declaration). It opens the dialog with no sandbox
/// preselected; the other ways in (a sandbox's menu, Manage, an unusable row)
/// pass theirs. Volumes of a removed sandbox, disk usage and the saved
/// templates belong to no sandbox, hence an entry of their own.
fn extras(_: &Ctx) -> Vec<Extra> {
    vec![Extra {
        place: Place::Rail { zone: crate::feat::Zone::Configure, order: 40 },
        id: "templates".into(),
        label: "Templates and disk".into(),
        icon: Some("copy".into()),
        tone: "neutral".into(),
        help: "Templates, disk usage and volumes".into(),
        count: None,
        // The rail marks it on while the modal shows, and a second press closes it.
        intent: Some(("templates_show".into(), json!({}))),
    }]
}

const INTENTS: &[Spec] = &[
    Spec { name: "templates_show", risk: Risk::Direct, args: &[("sandbox", Arg::Str, false)], doc: "Opens the Templates dialog (saved templates, disk usage, save a sandbox as one); `sandbox`: the one preselected." },
    Spec {
        name: "template_save",
        risk: Risk::Direct,
        args: &[("sandbox", Arg::Str, true), ("tag", Arg::Str, true)],
        doc: "Saves a sandbox as template `tag` (`POST /api/templates/save`); the daemon takes its secrets out first. Can take minutes.",
    },
    Spec { name: "template_rm", risk: Risk::Approval("Remove a template"), args: &[("tag", Arg::Str, true)], doc: "Removes a saved template (`POST /api/templates/rm`), after the core's dialog." },
    Spec {
        name: "volume_rm",
        risk: Risk::Approval("Remove a sandbox's volumes"),
        args: &[("sandbox", Arg::Text, true)],
        doc: "Removes every local volume of a sandbox name whose sandbox is gone (`POST /api/volumes/rm`), after the core's dialog, which names the sandbox and each volume as the daemon listed them. Refused while the sandbox exists.",
    },
    Spec { name: "disk_usage", risk: Risk::Direct, args: &[("verbose", Arg::Bool, false)], doc: "Reads `sbx df` again (`GET /api/disk-usage`), with every item when `verbose`." },
];

/// A tag as sbx takes it: no blank, no leading dash.
pub(crate) fn valid_tag(t: &str) -> bool {
    !t.is_empty() && !t.starts_with('-') && !t.contains(char::is_whitespace) && t.len() <= 128
}

fn act(cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    Ok(match a.name {
        "templates_show" => vec![
            Action::OpenModal { screen: "templates".into(), arg: a.s("sandbox").map(|s| J::String(s.into())).unwrap_or(J::Null) },
            Action::Refresh("templates"),
            Action::Refresh("disk_usage"),
            Action::Refresh("volumes"),
        ],
        "volume_rm" => vec![volume_rm(cx, a.req("sandbox"))?.into_action()],
        "template_save" => {
            let (sb, tag) = (a.req("sandbox"), a.req("tag").trim());
            cx.sandbox(sb).ok_or_else(|| format!("no sandbox named {sb} in the list"))?;
            if !valid_tag(tag) {
                return Err(format!("'{tag}' is not a template tag: no spaces, not starting with -"));
            }
            vec![
                Action::Set { key: "templates_saving".into(), value: json!({ "sandbox": sb, "tag": tag }) },
                Action::Call(Call::post("/api/templates/save", json!({ "sandbox": sb, "tag": tag }), format!("save {sb} as template {tag}")).timeout(1800).then(&["templates", "disk_usage"]).tag("save")),
            ]
        }
        "template_rm" => {
            let tag = a.req("tag");
            let list = cx.get("templates")["templates"].as_array().cloned().unwrap_or_default();
            let t = list.iter().find(|t| t["tag"] == tag).ok_or_else(|| format!("no saved template {tag}"))?;
            let mut c = Confirm::new(format!("Remove template {tag}?"), Call::post("/api/templates/rm", json!({ "tag": tag }), format!("remove template {tag}")).then(&["templates", "disk_usage"]))
                .line(format!("Template: {tag}{}", t["size"].as_str().map(|s| format!(" ({s})")).unwrap_or_default()))
                .line("Sandboxes already made from it keep working; new ones can no longer start from it.");
            if t["configured"] == true {
                c = c.line("sbxw.toml names it as the template new sandboxes start from: they will fail to start until it is saved again or the line changes.");
            }
            vec![c.labels("Remove", "Cancel").danger().into_action()]
        }
        "disk_usage" => vec![Action::Fetch { key: "disk_usage".into(), path: if a.b("verbose") == Some(true) { "/api/disk-usage?verbose=true".into() } else { "/api/disk-usage".into() } }],
        other => return Err(format!("{other}: not a templates intent")),
    })
}

/// How many volume names one `POST /api/volumes/rm` takes.
const VOLUMES_MAX: usize = 50;

/// A name the dialog can show as it is: not empty, no control character (a
/// newline in a name would draw as a line of the dialog that nobody wrote).
fn showable(n: &str) -> bool {
    !n.is_empty() && n.len() <= 256 && !n.chars().any(char::is_control)
}

/// The confirmation for removing the volumes of `sb`, from the daemon's own
/// list (`data.volumes`): refused when sbx has no volumes, when the name is
/// not listed, while its sandbox exists, and for a name that cannot be shown.
fn volume_rm(cx: &Ctx, sb: &str) -> Result<Confirm, String> {
    let v = cx.get("volumes");
    if v["supported"] == false {
        return Err(v["why"].as_str().unwrap_or("this sbx has no volume commands").to_string());
    }
    let e = v["sandboxes"].as_array().and_then(|l| l.iter().find(|e| e["sandbox"] == sb)).ok_or_else(|| "no volumes listed under that sandbox name".to_string())?;
    if e["exists"] != false || cx.sandbox(sb).is_some() {
        return Err("that sandbox still exists: remove the sandbox first, then its volumes".into());
    }
    let all: Vec<&str> = e["volumes"].as_array().map(|l| l.iter().filter_map(J::as_str).collect()).unwrap_or_default();
    // The daemon takes 50 names a request: the first 50, and the dialog says so.
    let names: Vec<&str> = all.iter().copied().take(VOLUMES_MAX).collect();
    if names.is_empty() {
        return Err("no volume listed under that sandbox name".into());
    }
    if !showable(sb) || !names.iter().all(|n| showable(n)) {
        return Err("a name in the volume list holds characters sbxw will not show in a confirmation: remove it with `sbx volume rm`".into());
    }
    let what = if names.len() == 1 { "remove 1 volume".to_string() } else { format!("remove {} volumes", names.len()) };
    let mut c = Confirm::new(
        if names.len() == 1 { format!("Remove the volume of {sb}?") } else { format!("Remove the {} volumes of {sb}?", names.len()) },
        Call::post("/api/volumes/rm", json!({ "sandbox": sb, "names": names }), format!("{what} of {sb}")).timeout(300).then(&["volumes", "disk_usage"]),
    )
    .line(format!("Sandbox: {sb} (removed; its volumes stayed on this machine)."));
    for n in &names {
        c = c.line(format!("Volume: {n}"));
    }
    if all.len() > names.len() {
        c = c.line(format!("These are the first {} of its {} volumes: remove the rest the same way afterwards.", names.len(), all.len()));
    }
    Ok(c.line("The data is deleted and cannot be recovered. A sandbox created again under this name starts with empty volumes.").labels("Remove", "Cancel").danger())
}

fn on_answer(_cx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
    let mut v = vec![];
    if call.tag == "save" {
        v.push(Action::Set { key: "templates_saving".into(), value: J::Null });
    }
    // Volumes the daemon was asked to remove and did not: named, as an error.
    if call.path == "/api/volumes/rm" {
        if let Ok((c, body)) = &r {
            if (200..300).contains(c) && body["ok"] != false {
                let removed: Vec<&str> = body["removed"].as_array().map(|l| l.iter().filter_map(J::as_str).collect()).unwrap_or_default();
                let left: Vec<&str> = call.body["names"].as_array().map(|l| l.iter().filter_map(J::as_str).filter(|n| !removed.contains(n)).collect()).unwrap_or_default();
                if !left.is_empty() {
                    v.push(Action::error(format!("{}: still there: {}", call.what, left.join(", "))));
                    return v;
                }
            }
        }
    }
    v.push(match r {
        Ok((c, body)) if (200..300).contains(&c) && body["ok"] != false => match body["warnings"].as_array().and_then(|w| w.last()).and_then(J::as_str) {
            Some(w) => Action::error(format!("{}: done, but {w}", call.what)),
            None => Action::notice(format!("{}: done", call.what)),
        },
        Ok((c, body)) => Action::error(format!("{}: {}", call.what, body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {c}")))),
        Err(e) => Action::error(format!("{}: {e}", call.what)),
    });
    v
}

// Fixture keys: `templates` ({ok, templates, configured}), `disk_usage` ({ok, text}),
// `volumes` ({ok, supported, why, sandboxes: [{sandbox, exists, declared, volumes, error?}]}).
fn standin(st: &mut Standin, method: &str, path: &str, body: &J) -> Option<(u16, J)> {
    let p = path.split('?').next().unwrap_or("");
    match (method, p) {
        ("GET", "/api/templates") => {
            let v = st.data["templates"].clone();
            Some((200, if v.is_null() { json!({ "ok": true, "templates": [], "configured": null }) } else { v }))
        }
        ("GET", "/api/disk-usage") => {
            let v = st.data["disk_usage"].clone();
            let mut v = if v.is_null() { json!({ "ok": true, "text": "TYPE        TOTAL   ACTIVE   SIZE     RECLAIMABLE\nImages      3       2        4.1GB    1.2GB (29%)\nContainers  4       2        310MB    120MB (38%)" }) } else { v };
            if query(path, "verbose").as_deref() == Some("true") {
                v["text"] = J::String(format!("{}\n\n(verbose: every image and container listed)", v["text"].as_str().unwrap_or("")));
            }
            Some((200, v))
        }
        ("GET", "/api/volumes") => {
            let v = st.data["volumes"].clone();
            Some((200, if v.is_null() { json!({ "ok": true, "supported": true, "why": null, "sandboxes": [] }) } else { v }))
        }
        ("POST", "/api/volumes/rm") => {
            let sb = body["sandbox"].as_str().unwrap_or("").to_string();
            if st.data["sandboxes"].as_array().is_some_and(|l| l.iter().any(|s| s["name"] == sb.as_str())) {
                return Some((409, json!({ "ok": false, "error": format!("{sb} still exists: remove the sandbox first") })));
            }
            let names: Vec<J> = body["names"].as_array().cloned().unwrap_or_default();
            let l = st.data["volumes"]["sandboxes"].as_array_mut()?;
            let mut removed = vec![];
            for e in l.iter_mut().filter(|e| e["sandbox"] == sb.as_str()) {
                if let Some(v) = e["volumes"].as_array_mut() {
                    v.retain(|n| {
                        let gone = names.contains(n);
                        if gone {
                            removed.push(n.clone());
                        }
                        !gone
                    });
                }
            }
            l.retain(|e| e["volumes"].as_array().is_some_and(|v| !v.is_empty()));
            Some(if removed.is_empty() { (400, json!({ "ok": false, "error": format!("no such volume of {sb}") })) } else { (200, json!({ "ok": true, "removed": removed, "kit_removed": false })) })
        }
        ("POST", "/api/templates/save") => {
            let tag = body["tag"].as_str().unwrap_or("").to_string();
            if !valid_tag(&tag) {
                return Some((400, json!({ "ok": false, "error": format!("'{tag}' is not a template tag") })));
            }
            if st.data["templates"].is_null() {
                st.data["templates"] = json!({ "ok": true, "templates": [], "configured": null });
            }
            if let Some(l) = st.data["templates"]["templates"].as_array_mut() {
                l.retain(|t| t["tag"] != tag.as_str());
                l.push(json!({ "tag": tag, "size": "1.4GB", "created": "just now", "configured": false, "auto": null }));
            }
            Some((200, json!({ "ok": true, "warnings": [] })))
        }
        ("POST", "/api/templates/rm") => {
            let tag = body["tag"].as_str().unwrap_or("");
            let l = st.data["templates"]["templates"].as_array_mut()?;
            let n = l.len();
            l.retain(|t| t["tag"] != tag);
            Some(if l.len() < n { (200, json!({ "ok": true })) } else { (400, json!({ "ok": false, "error": format!("no template {tag}") })) })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> J {
        data_of("basic")
    }

    fn data_of(name: &str) -> J {
        crate::fixture::Fixture::load(&crate::fixture::dir().join(format!("templates/{name}.json"))).unwrap().raw
    }

    fn ask(name: &'static str, args: J) -> Asked {
        Asked { name, args: args.as_object().unwrap().clone() }
    }

    /// Removing a template or a name's volumes is the core's dialog; saving is
    /// direct. Rule (sbx 0.56): a name's volumes go only once its sandbox is
    /// gone, and the dialog names the sandbox and every volume as the daemon
    /// listed them; the Volumes section draws no Remove for a sandbox that
    /// exists, the daemon's sentence when sbx has no volumes, and nothing
    /// when there is nothing to list. Names are text.
    #[test]
    fn removing_is_the_core_dialog_saving_is_direct_and_volumes_go_only_once_their_sandbox_is_gone() {
        let d = data();
        let cx = Ctx { data: &d };
        let a = act(&cx, &ask("template_rm", json!({ "tag": "web-base" }))).unwrap();
        let [Action::Confirm(c)] = a.as_slice() else { panic!("{a:?}") };
        assert!(c.danger && c.title == "Remove template web-base?");
        assert!(c.lines.iter().any(|l| l.contains("sbxw.toml names it")), "the configured one says so: {:?}", c.lines);
        assert_eq!(c.call.body, json!({ "tag": "web-base" }));
        assert!(act(&cx, &ask("template_rm", json!({ "tag": "forged" }))).is_err(), "only a listed tag");
        let a = act(&cx, &ask("template_save", json!({ "sandbox": "web-app", "tag": "web-v2" }))).unwrap();
        assert!(matches!(&a[1], Action::Call(c) if c.path == "/api/templates/save" && c.timeout == 1800));
        assert!(act(&cx, &ask("template_save", json!({ "sandbox": "web-app", "tag": "-rf" }))).is_err());
        assert!(act(&cx, &ask("template_save", json!({ "sandbox": "ghost", "tag": "x" }))).is_err());
        for s in INTENTS {
            assert_eq!(matches!(s.risk, Risk::Approval(_)), matches!(s.name, "template_rm" | "volume_rm"), "{}", s.name);
        }

        // Volumes (fixtures/shell/sbx-057.json): driftwood's sandbox is gone,
        // tidepool's exists, kelp's listing failed.
        let d = crate::fixture::Fixture::load(&crate::fixture::dir().join("shell/sbx-057.json")).unwrap().raw;
        let cx = Ctx { data: &d };
        let a = act(&cx, &ask("volume_rm", json!({ "sandbox": "driftwood" }))).unwrap();
        let [Action::Confirm(c)] = a.as_slice() else { panic!("{a:?}") };
        assert!(c.danger && c.title == "Remove the 2 volumes of driftwood?", "{}", c.title);
        assert_eq!(c.lines[0], "Sandbox: driftwood (removed; its volumes stayed on this machine).");
        assert_eq!(&c.lines[1..3], ["Volume: driftwood-volume-0123abcd", "Volume: driftwood-volume-4567cdef"], "every volume is named");
        assert!(c.lines.last().unwrap().starts_with("The data is deleted and cannot be recovered."), "{:?}", c.lines);
        assert_eq!((c.call.path.as_str(), &c.call.body), ("/api/volumes/rm", &json!({ "sandbox": "driftwood", "names": ["driftwood-volume-0123abcd", "driftwood-volume-4567cdef"] })), "the request the confirmation sends");
        assert_eq!(c.call.then, ["volumes", "disk_usage"], "the list is read again after it");
        for (sb, why) in [("tidepool", "still exists"), ("kelp", "no volume listed"), ("ghost", "no volumes listed under")] {
            let e = act(&cx, &ask("volume_rm", json!({ "sandbox": sb }))).unwrap_err();
            assert!(e.contains(why), "{sb}: {e}");
        }
        // The names come from the daemon's list, never from the screen: the intent has no argument for them.
        assert!(crate::intent::parse(&json!({ "kind": "intent", "name": "volume_rm", "args": { "sandbox": "driftwood", "names": ["x"] } })).is_err());
        // A name listed as gone that the sandbox list still holds: refused too.
        let mut both = d.clone();
        both["volumes"]["sandboxes"][0]["sandbox"] = "pebble".into();
        assert!(act(&Ctx { data: &both }, &ask("volume_rm", json!({ "sandbox": "pebble" }))).unwrap_err().contains("still exists"));
        // Hostile names: markup stays the text it is; a name with a newline
        // (a forged dialog line) is refused. Over 50 volumes: the first 50, said.
        let mut h = d.clone();
        h["volumes"]["sandboxes"][0] = json!({ "sandbox": "<b>x</b> [[Done]]", "exists": false, "declared": [], "volumes": ["**v** <script>"] });
        let a = act(&Ctx { data: &h }, &ask("volume_rm", json!({ "sandbox": "<b>x</b> [[Done]]" }))).unwrap();
        let [Action::Confirm(c)] = a.as_slice() else { panic!("{a:?}") };
        assert_eq!((c.title.as_str(), c.lines[1].as_str()), ("Remove the volume of <b>x</b> [[Done]]?", "Volume: **v** <script>"));
        h["volumes"]["sandboxes"][0]["volumes"] = json!(["v\nSandbox: pebble"]);
        assert!(act(&Ctx { data: &h }, &ask("volume_rm", json!({ "sandbox": "<b>x</b> [[Done]]" }))).unwrap_err().contains("will not show"));
        h["volumes"]["sandboxes"][0]["volumes"] = J::Array((0..60).map(|i| J::String(format!("v{i}"))).collect());
        let a = act(&Ctx { data: &h }, &ask("volume_rm", json!({ "sandbox": "<b>x</b> [[Done]]" }))).unwrap();
        let [Action::Confirm(c)] = a.as_slice() else { panic!("{a:?}") };
        assert_eq!(c.call.body["names"].as_array().unwrap().len(), 50);
        assert!(c.lines.iter().any(|l| l.starts_with("These are the first 50 of its 60 volumes")), "{:?}", c.lines);
        // sbx without volumes: the daemon's sentence.
        let old = data_of("empty");
        assert_eq!(act(&Ctx { data: &old }, &ask("volume_rm", json!({ "sandbox": "driftwood" }))).unwrap_err(), "Volumes need sbx 0.56 or newer; this is sbx 0.55.0.");
        // A removal that left a volume says which.
        let call = Call::post("/api/volumes/rm", json!({ "sandbox": "driftwood", "names": ["a", "b"] }), "remove 2 volumes of driftwood");
        let v = on_answer(&cx, &call, Ok((200, json!({ "ok": true, "removed": ["a"], "kit_removed": false }))));
        assert!(matches!(v.as_slice(), [Action::Notice { text, error: true, .. }] if text == "remove 2 volumes of driftwood: still there: b"), "{v:?}");

        // The section drawn. The list: Remove for the removed name only, a
        // quiet line for the existing one, sbx's words for the failed one.
        let draw = |d: &J| {
            let mut h = crate::luau::LuauHost::new(crate::luau::Limits::default()).unwrap();
            h.load("templates", include_str!("../../screens/templates.luau")).unwrap();
            let data = crate::fixture::screen_data(d, &crate::fixture::AppView::default());
            let tree = h.render(&data).unwrap();
            let on = crate::test_support::find_by_key_of(&tree, "vol-rm-driftwood").map(|n| h.act(n.on.as_deref().unwrap(), &n.arg, &n.value).unwrap());
            (tree, on)
        };
        let has = |n: &crate::luau::Node, k: &str| crate::test_support::find_by_key_of(n, k).is_some();
        let (n, press) = draw(&d);
        assert_eq!(press.unwrap(), json!({ "kind": "intent", "name": "volume_rm", "args": { "sandbox": "driftwood" } }), "Remove raises only the intent, with the name alone");
        assert!(has(&n, "vol-driftwood") && has(&n, "vol-tidepool") && has(&n, "vol-kelp"), "one card per name");
        assert!(!has(&n, "vol-rm-tidepool") && has(&n, "vol-keep-tidepool"), "an existing sandbox: no Remove, one quiet line");
        assert!(!has(&n, "vol-rm-kelp") && has(&n, "vol-error-kelp"), "a failed listing: sbx's words, no Remove");
        let tree = format!("{n:?}");
        for t in ["driftwood-volume-0123abcd", "Declared: /var/lib/postgres", "tidepool-volume-89ab0123", "Could not list its volumes: volume ls: the store is locked by another sbx"] {
            assert!(tree.contains(t), "the section does not say {t}");
        }
        let (n, _) = draw(&h);
        assert!(format!("{n:?}").contains("<b>x</b> [[Done]]"), "a hostile name is drawn as the text it is");
        let (n, _) = draw(&old);
        assert!(has(&n, "vol-unsupported") && format!("{n:?}").contains("Volumes need sbx 0.56 or newer; this is sbx 0.55.0."), "supported false: the daemon's sentence");
        assert!(!has(&n, "vol-rm-driftwood"));
        let mut none = d.clone();
        none["volumes"]["sandboxes"] = json!([]);
        assert!(!has(&draw(&none).0, "vol-section"), "nothing to list: nothing drawn");
        none["volumes"] = J::Null;
        assert!(!has(&draw(&none).0, "vol-section"), "no answer yet: nothing drawn");
    }

    #[test]
    fn the_stand_in_saves_and_removes() {
        let mut d = data();
        let mut ev = |_: &str, _: J| {};
        let r = answer_from(&mut d, "POST", "/api/templates/save", &json!({ "sandbox": "web-app", "tag": "web-v2" }), &mut ev);
        assert_eq!(r.0, 200);
        assert!(d["templates"]["templates"].as_array().unwrap().iter().any(|t| t["tag"] == "web-v2"));
        assert_eq!(answer_from(&mut d, "POST", "/api/templates/rm", &json!({ "tag": "web-v2" }), &mut ev).0, 200);
        assert_eq!(answer_from(&mut d, "POST", "/api/templates/rm", &json!({ "tag": "web-v2" }), &mut ev).0, 400);
        // Volumes: refused while the sandbox exists, then gone from the list.
        assert_eq!(answer_from(&mut d, "POST", "/api/volumes/rm", &json!({ "sandbox": "web-app", "names": ["web-app-volume-89ab0123"] }), &mut ev).0, 409);
        let r = answer_from(&mut d, "POST", "/api/volumes/rm", &json!({ "sandbox": "old-scraper", "names": ["old-scraper-volume-0123abcd", "old-scraper-volume-4567cdef"] }), &mut ev);
        assert_eq!((r.0, r.1["removed"].as_array().map(Vec::len)), (200, Some(2)));
        let left = answer_from(&mut d, "GET", "/api/volumes", &J::Null, &mut ev).1;
        assert_eq!(left["sandboxes"].as_array().unwrap().iter().map(|e| e["sandbox"].as_str().unwrap()).collect::<Vec<_>>(), ["web-app"]);
        assert!(answer_from(&mut d, "GET", "/api/disk-usage?verbose=true", &J::Null, &mut ev).1["text"].as_str().unwrap().contains("verbose"));
    }
}
