//! Helpers shared by the integration tests (`mod common;` in each).
//!
//! The lib's own tests use `test_support` (desktop/src/test_support.rs); an
//! integration test links the lib built without `cfg(test)`, so it cannot
//! call `App::link_quiet` and reads the same thing from public fields.
#![allow(dead_code)]

use rune::Runtime;
use sbxw_desktop::shell::App;
use std::time::{Duration, Instant};

/// How long a wait may take before the test says it hung (only stops a hang).
pub const DEADLINE: Duration = Duration::from_secs(240);

/// What the fixture's link still has under way, or None when it is quiet:
/// connected, its first list in (a fixture always lists a sandbox), and no
/// call unanswered.
pub fn pending(a: &App) -> Option<String> {
    let Some(l) = &a.link else { return Some("no link was started".into()) };
    let n = l.pending.load(std::sync::atomic::Ordering::SeqCst);
    if a.connection.state == "connecting" {
        Some("the link is still connecting".into())
    } else if a.sandboxes.is_empty() {
        Some(format!("the first list is not in (connection {:?})", a.connection.state))
    } else if n > 0 {
        Some(format!("{n} call(s) of the fixture daemon unanswered"))
    } else {
        None
    }
}

/// Frames the window, each followed by the app's per-frame work as main.rs
/// runs it (`App::poll`), until the link has been quiet for `quiet` frames in
/// a row. Panics with what was pending once [`DEADLINE`] passes.
pub fn settle_n(rt: &mut Runtime<App>, quiet: usize) {
    let end = Instant::now() + DEADLINE;
    let mut q = 0;
    while q < quiet {
        rt.frame(0.05);
        rt.update(|s, tx| {
            s.poll(0.0, tx);
        });
        match pending(&rt.state) {
            None => q += 1,
            Some(what) => {
                q = 0;
                assert!(Instant::now() < end, "the window never settled in {DEADLINE:?}: {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// [`settle_n`] with 12 quiet frames.
pub fn settle(rt: &mut Runtime<App>) {
    settle_n(rt, 12);
}

/// Runs an intent as a press on a screen runs it: checked by
/// `intent::parse`, then `Host::intents` (which pushes the data to the
/// screens after it, as a real press does), then [`settle`].
pub fn intent(rt: &mut Runtime<App>, v: &serde_json::Value) {
    let list = sbxw_desktop::intent::parse(v).unwrap_or_else(|e| panic!("{v}: {e}"));
    rt.update(|s, _| sbxw_desktop::screen::Host::intents(s, "test", list));
    settle(rt);
}
