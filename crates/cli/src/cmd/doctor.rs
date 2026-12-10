//! `sbxw doctor`: sbxw's own checks, then what `sbx diagnose` reports.
//!
//! sbxw's checks are the ones only it can make (its config, its daemon, the
//! kits it hands to `sbx create`). sbx's own state (processes, global network
//! policy, ZFS sync) is from `sbx diagnose`'s JSON, summarised without
//! pinning its shape.

use super::{check_sbx, load_config, runtime};
use crate::client::Daemon;
use anyhow::{bail, Result};
use sbxw_core::kits;
use sbxw_core::templates;
use sbxw_daemon::store::{Paths, Store};
use sbxw_sbx::Sbx;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, PartialEq)]
enum Level {
    Ok,
    Warn,
    Fail,
}

struct Report {
    fails: usize,
}

impl Report {
    fn line(&mut self, level: Level, what: &str, detail: &str) {
        let mark = match level {
            Level::Ok => "✓",
            Level::Warn => "!",
            Level::Fail => {
                self.fails += 1;
                "✗"
            }
        };
        if detail.is_empty() {
            println!("  {mark} {what}");
        } else {
            println!("  {mark} {what} — {detail}");
        }
    }
}

pub fn run(config: &Path, json: bool) -> Result<()> {
    let rt = runtime();
    let sbx = Sbx::process();
    if json {
        // Raw document for a bug report: sbx's own words.
        println!("{}", rt.block_on(sbx.diagnose())?.trim_end());
        return Ok(());
    }
    let mut r = Report { fails: 0 };

    println!("sbxw");
    let sbx_version = match check_sbx(&rt) {
        Ok(Some(v)) => {
            match sbxw_sbx::version_warning(&v) {
                Some(w) => r.line(Level::Warn, "sbx", &format!("version {v}: {w}")),
                None => r.line(Level::Ok, "sbx", &format!("version {v}")),
            }
            v
        }
        Ok(None) => {
            r.line(Level::Warn, "sbx", "version unreadable");
            "unknown".into()
        }
        Err(e) => {
            r.line(Level::Fail, "sbx", &format!("{e:#}"));
            "unknown".into()
        }
    };
    let cfg = match load_config(config) {
        Ok(c) => {
            let shown = if config.exists() { config.display().to_string() } else { "defaults (no sbxw.toml here)".into() };
            r.line(Level::Ok, "config", &shown);
            c
        }
        Err(e) => {
            r.line(Level::Fail, "config", &format!("{e:#}"));
            Default::default()
        }
    };
    // sbx 0.50 warns on macOS/Windows, where it otherwise uses the system
    // trust store: a replaced store breaks HTTPS (proxy, kit pulls, sign-in)
    // like a network fault.
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        for var in ["SSL_CERT_FILE", "SSL_CERT_DIR"] {
            if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
                r.line(
                    Level::Warn,
                    var,
                    &format!("set to {} — it replaces the system trust store and can make sbx's HTTPS checks fail", v.to_string_lossy()),
                );
            }
        }
    }
    match Daemon::new(&cfg.web_addr).health() {
        Some(_) => r.line(Level::Ok, "daemon", &format!("answering on {}", cfg.web_addr)),
        None => r.line(Level::Warn, "daemon", &format!("not running on {} — `sbxw up` starts it", cfg.web_addr)),
    }
    // As bring-up applies them: sbxw's base kit first.
    let applied = kits::with_base(&cfg.kits);
    match cfg.template_mode() {
        templates::Mode::Off => {}
        templates::Mode::Tag(t) => r.line(Level::Ok, "template", &format!("new sandboxes start from {t}")),
        templates::Mode::Auto => {
            let store = Store::open(Paths::from_home());
            let content = sbxw_daemon::bundled::fingerprint(&store.paths, &applied).unwrap_or_default();
            let now = templates::Current { sbx: &sbx_version, sbxw: env!("CARGO_PKG_VERSION"), content: &content };
            match templates::check(&store.templates(), &applied, &now) {
                templates::Freshness::Fresh { record } => r.line(Level::Ok, "template (auto)", &record.tag),
                templates::Freshness::Stale { record, changed } => r.line(
                    Level::Warn,
                    "template (auto)",
                    &format!("{} is out of date ({}) — `sbxw up <name> --rebuild-template`", record.tag, changed.join(", ")),
                ),
                // The default since the automatic template is: a project's
                // first creation builds one in the background, nothing to fix.
                templates::Freshness::Missing => r.line(
                    Level::Ok,
                    "template (auto)",
                    "none yet for these kits: the first creation builds one in the background (`template = \"\"` in sbxw.toml turns it off)",
                ),
            }
        }
    }
    for kit in &cfg.kits {
        if kits::bundled_name(kit).is_some() {
            continue;
        }
        let path = Path::new(kit);
        if !path.exists() {
            let remote = kit.contains("://") || kit.contains(':') || kit.starts_with("git@");
            if remote {
                r.line(Level::Ok, &format!("kit {kit}"), "remote — resolved by sbx at creation");
            } else {
                r.line(Level::Fail, &format!("kit {kit}"), "no such file or directory");
            }
            continue;
        }
        match (kits::incompatible_spec(path), kits::spec_version(path)) {
            (Some(why), _) => r.line(Level::Fail, &format!("kit {kit}"), &why),
            (None, Some(3)) => r.line(Level::Ok, &format!("kit {kit}"), "v3 — built and checked by sbx at creation"),
            (None, _) => r.line(Level::Warn, &format!("kit {kit}"), "no spec.yaml to read — sbx resolves it at creation"),
        }
    }
    // sbx 0.51: terminal copies reach the host clipboard (OSC 52, read by the
    // web UI panes) only with this setting on.
    match rt.block_on(sbx.setting_get("clipboard.textCopy")) {
        Ok(v) if v.trim() == "true" => r.line(Level::Ok, "clipboard.textCopy", "on — copying from a sandbox's terminal reaches your clipboard"),
        Ok(_) => r.line(
            Level::Warn,
            "clipboard.textCopy",
            "off — text an agent copies in a sandbox does not reach your clipboard: `sbx settings set clipboard.textCopy true`",
        ),
        Err(e) => r.line(Level::Warn, "clipboard.textCopy", &format!("could not read it: {e:#}")),
    }
    // sbx 0.55 reads the kit policy only from its settings (the
    // DOCKER_SANDBOXES_KIT_* variables are ignored): every sbxw kit is a
    // local, unsigned directory, so either setting below refuses them all.
    // Unset is fine (local allowed, signatures optional); an older sbx
    // refuses the read: nothing to report.
    for (key, bad, why) in [
        ("kit.allowLocalKits", "false", "sbx refuses local kits, and every sbxw kit is one: `sbx settings set kit.allowLocalKits true`"),
        ("kit.requireSignature", "true", "sbx requires signed kits, and sbxw's own are not signed: creating a sandbox will fail"),
    ] {
        if let Ok(v) = rt.block_on(sbx.setting_get(key)) {
            if v.trim() == bad {
                r.line(Level::Warn, key, &format!("{bad} — {why}"));
            }
        }
    }
    // sbx 0.53: two Claude features are off until their setting is on. An
    // older sbx knows neither key and refuses the read: nothing to report.
    for (key, on, off) in [
        (
            "claude.remoteControl",
            "on — a sandbox's Claude session can be driven from claude.ai/code",
            "off — Remote Control from a sandbox is refused: `sbx settings set claude.remoteControl true`",
        ),
        (
            "claude.chrome",
            "on — a sandboxed Claude Code started with --chrome can use Claude in Chrome",
            "off — Claude in Chrome is not reachable from sandboxes (`sbx settings set claude.chrome true` to allow it)",
        ),
    ] {
        match rt.block_on(sbx.setting_get(key)) {
            Ok(v) if v.trim() == "true" => r.line(Level::Ok, key, on),
            Ok(_) => r.line(Level::Ok, key, off),
            Err(_) => {}
        }
    }

    println!("\nsbx diagnose");
    match rt.block_on(sbx.diagnose()) {
        Ok(raw) => match serde_json::from_str::<Value>(raw.trim()) {
            Ok(v) => {
                let checks = summarise(&v);
                if checks.is_empty() {
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or(raw));
                }
                for (level, what, detail) in checks {
                    r.line(level, &what, &detail);
                }
            }
            Err(_) => println!("{}", raw.trim_end()),
        },
        Err(e) => r.line(Level::Fail, "sbx diagnose", &format!("{e:#}")),
    }
    println!("\n`sbxw doctor --json` prints sbx's full report.");
    if r.fails > 0 {
        bail!("{} check(s) failed", r.fails);
    }
    Ok(())
}

/// Each object naming a check and giving it a status, as lines. Schema-less:
/// a field sbx renames costs a line, not the command.
fn summarise(v: &Value) -> Vec<(Level, String, String)> {
    let mut out = Vec::new();
    walk(v, &mut out);
    out
}

fn walk(v: &Value, out: &mut Vec<(Level, String, String)>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| walk(i, out)),
        Value::Object(map) => {
            let text = |keys: &[&str]| keys.iter().find_map(|k| map.get(*k).and_then(Value::as_str)).map(str::to_string);
            let name = text(&["name", "check", "title", "id"]);
            let status = text(&["status", "result", "level", "severity", "state"]);
            match (name, status) {
                (Some(name), Some(status)) => {
                    let detail = text(&["message", "detail", "details", "hint", "error"]).unwrap_or_default();
                    out.push((level_of(&status), name, detail));
                }
                _ => map.values().for_each(|i| walk(i, out)),
            }
        }
        _ => {}
    }
}

fn level_of(status: &str) -> Level {
    match status.to_ascii_lowercase().as_str() {
        "ok" | "pass" | "passed" | "success" | "healthy" | "info" | "found" | "running" => Level::Ok,
        "fail" | "failed" | "error" | "critical" | "missing" => Level::Fail,
        _ => Level::Warn,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_are_found_wherever_the_report_nests_them() {
        let v: Value = serde_json::from_str(
            r#"{"version":"0.49.1","sections":[{"title":"Host","checks":[
                {"name":"mkfs.ext4","status":"ok"},
                {"name":"zfs sync","status":"warning","message":"sync=always slows image builds"}]},
               {"processes":[{"check":"sbx shim","result":"error","error":"2 shims running"}]}]}"#,
        )
        .unwrap();
        let c = summarise(&v);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].0, Level::Ok);
        assert_eq!((c[1].0 == Level::Warn, c[1].2.as_str()), (true, "sync=always slows image builds"));
        assert_eq!(c[2].0, Level::Fail);
    }

    /// sbx 0.54 gives each check a stable `id` beside its display `name`:
    /// shown once, by its name.
    #[test]
    fn a_check_with_an_id_is_shown_once_by_its_name() {
        let v: Value = serde_json::from_str(r#"{"checks":[{"id":"host.mkfs","name":"mkfs.ext4","status":"ok"},{"id":"net.policy","status":"warning"}]}"#).unwrap();
        let c = summarise(&v);
        assert_eq!(c.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["mkfs.ext4", "net.policy"], "the id when there is no name");
    }
}
