//! The app's own state across runs: `~/.sbxw/desktop/state.json` (or
//! `$SBXW_DESKTOP_STATE`). One JSON object, written whole on each change
//! (to a temporary file, then renamed). Headless runs, the lib's tests and an
//! app on a fixture keep it in memory only unless `$SBXW_DESKTOP_STATE` names
//! a file, so a demo or a test never touches the person's file: an
//! integration test links the lib built without `cfg(test)`, and its app,
//! always on a fixture, would otherwise write the layout it opens with.
//!
//! Keys (each owned by one part of the core; features never write here
//! directly, they ask through [`crate::feat::Action::Remember`]):
//!
//! * `overrides`: `{<screen>: {builtin, override}}`, the hash of the
//!   built-in screen that was current when the override file appeared or
//!   last changed, and the override's own hash (see `shell.rs`,
//!   `check_overrides`).
//! * `features`: `{<feature>: {<key>: value}}`, what a feature asked to
//!   keep (the remote host last used, Setup's last tab). Among them
//!   `features.canvas.ground`: `"white"`, `"dark"` or `"follow"`, the
//!   Canvas's ground from its bar (`canvas_ground`); absent, or a name no
//!   ground has: White.
//! * `uploads`: `{skip_drop_dialog: true}` once the person ticked "Do not
//!   ask again for files I drop" in the core's upload dialog; only that box
//!   sets it, Setup's "Ask before uploading dropped files" clears it
//!   (`shell/features.rs`, "Files dropped on a pane").
//! * `theme`: `"dark"` or `"graphite"`, the person's choice from the status
//!   bar's theme switch (`set_theme`); absent, or a name no theme has: Dark.
//! * `terminal_colors`: `{background, bar, text}`, each `#rrggbb` (the text
//!   also `auto`), the person's picks from the terminal colours popover
//!   (`shell/term_colors.rs`); a slot absent, or a value that is not a
//!   colour, falls back to sbxw.toml's, then the built-in. Reset removes it.
//! * `terminal_scrollback`: lines of history each terminal keeps (100 to
//!   100,000; absent: 10,000, the web UI's). Read at start; written only by
//!   the person (no control sets it yet). Its memory: MEMORY.md.

use serde_json::{Map, Value as J};
use std::path::PathBuf;

pub struct Store {
    path: Option<PathBuf>,
    v: Map<String, J>,
}

impl Store {
    /// The state file for this run (see the module's doc); `fixture`: the
    /// app runs on one.
    pub fn open(fixture: bool) -> Store {
        let path = match std::env::var_os("SBXW_DESKTOP_STATE").filter(|p| !p.is_empty()) {
            Some(p) => Some(PathBuf::from(p)),
            None if fixture || super::headless() || cfg!(test) => None,
            None => Some(crate::builtin::default_dir().with_file_name("state.json")),
        };
        Store::at(path)
    }

    /// In memory only (tests).
    pub fn memory() -> Store {
        Store { path: None, v: Map::new() }
    }

    /// The file it reads and writes; none in memory.
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    pub fn at(path: Option<PathBuf>) -> Store {
        let v = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<J>(&t).ok()).and_then(|j| j.as_object().cloned()).unwrap_or_default();
        Store { path, v }
    }

    pub fn get(&self, key: &str) -> &J {
        self.v.get(key).unwrap_or(&J::Null)
    }

    /// Sets `key` and writes the file (a failure is logged, never fatal).
    pub fn set(&mut self, key: &str, value: J) {
        if self.v.get(key) == Some(&value) {
            return;
        }
        if value.is_null() {
            self.v.remove(key);
        } else {
            self.v.insert(key.to_string(), value);
        }
        self.save();
    }

    /// `key.sub` (one level down).
    pub fn set_in(&mut self, key: &str, sub: &str, value: J) {
        let mut o = self.get(key).as_object().cloned().unwrap_or_default();
        if value.is_null() {
            o.remove(sub);
        } else {
            o.insert(sub.to_string(), value);
        }
        self.set(key, if o.is_empty() { J::Null } else { J::Object(o) });
    }

    fn save(&self) {
        let Some(p) = &self.path else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = p.with_extension("json.tmp");
        let body = serde_json::to_string_pretty(&self.v).unwrap_or_default();
        if let Err(e) = std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, p)) {
            log::warn!("could not write {}: {e}", p.display());
        }
    }
}

/// A stable 64-bit hash of a text (FNV-1a), the same across builds and
/// Rust versions (`DefaultHasher` promises neither).
pub fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_survives_a_restart_and_hashes_are_stable() {
        let p = std::env::temp_dir().join(format!("sbxw-store-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let mut s = Store::at(Some(p.clone()));
        s.set_in("features", "create", serde_json::json!({ "host": "build-box" }));
        let s2 = Store::at(Some(p.clone()));
        assert_eq!(s2.get("features")["create"]["host"], "build-box");
        let mut s2 = s2;
        s2.set_in("features", "create", J::Null);
        assert!(Store::at(Some(p.clone())).get("features").is_null());
        std::fs::remove_file(&p).ok();
        assert_eq!(hash(""), "cbf29ce484222325");
        assert_eq!(hash("a"), "af63dc4c8601ec8c");
    }
}
