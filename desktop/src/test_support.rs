//! Helpers shared by the lib's window tests (compiled for tests only).
//!
//! The fixture daemon answers on threads of its own: a fixed count of frames
//! is not a wait, since a loaded machine answers after it and the test then
//! checks the drawing from before the answer. [`settle`] frames the window
//! until the link has nothing under way and the app has drawn a few frames
//! since, with a deadline that only stops a hang.

use crate::shell::App;
use rune::Runtime;
use std::time::{Duration, Instant};

/// How long a wait may take before the test says it hung. Generous: it only
/// stops a hang, a loaded machine (a CI battery beside threads' builds) must
/// never reach it.
pub const DEADLINE: Duration = Duration::from_secs(240);

/// How many answers may start a wait's quiet frames again before the test
/// says the window never settles: a count, not a time, so a loaded machine
/// cannot stretch it. With the deadline, a wait draws at most
/// `(RESTARTS + 1) * pace.quiet` frames. Measured: at most 2 in a wait of
/// `text_and_very_long_files_scroll_and_stay_inside_the_budgets` beside 24
/// busy cores (2026-12-11).
pub const RESTARTS: usize = 50;

/// How the frames of a wait run.
#[derive(Clone, Copy)]
pub struct Pace {
    /// Seconds of each frame.
    pub dt: f64,
    /// Seconds added to the clock passed to `App::poll` at each frame (0:
    /// the clock stays where it is).
    pub tick: f64,
    /// Frames in a row the link must stay quiet before the wait ends: the
    /// drawing follows what the last answer brought.
    pub quiet: usize,
    /// Whether `App::poll` runs before the frame (true) or after it.
    pub poll_first: bool,
}

impl Pace {
    /// The usual pace: 50 ms frames, the clock unmoved, 12 quiet frames.
    pub const STD: Pace = Pace { dt: 0.05, tick: 0.0, quiet: 12, poll_first: false };
}

/// What the fixture's link still has under way, or None when it is quiet.
pub fn pending(a: &App) -> Option<String> {
    if a.link_quiet() {
        return None;
    }
    let calls = a.link.as_ref().map(|l| l.pending.load(std::sync::atomic::Ordering::SeqCst));
    Some(match calls {
        None => "no link was started".to_string(),
        Some(0) => format!("the first list is not in (connection {:?})", a.connection.state),
        Some(n) => format!("{n} call(s) of the fixture daemon unanswered (connection {:?})", a.connection.state),
    })
}

/// [`settle_with`] at [`Pace::STD`].
pub fn settle(rt: &mut Runtime<App>) {
    let mut clock = 0.0;
    settle_with(rt, &mut clock, Pace::STD);
}

/// Frames the window, each followed (or preceded) by the app's per-frame
/// work as main.rs runs it (`App::poll`), until the fixture's link has been
/// quiet for `pace.quiet` frames in a row; while a call is under way it
/// polls without drawing. Panics with what was still pending when one wait
/// for the link lasts [`DEADLINE`].
///
/// Only answers that changed the window start the quiet frames again. The
/// features read some data again on timers of real time (`feats_poll`,
/// every few seconds: approvals, threads, usage); on a loaded machine where
/// a frame took over a second, one of those reads came within every 12
/// frames, and a wait that counted any call as noise never ended
/// (`text_and_very_long_files_scroll_and_stay_inside_the_budgets` reached
/// the deadline with hundreds of answers of under a millisecond each). An
/// answer that changes nothing needs no frame drawn after it.
pub fn settle_with(rt: &mut Runtime<App>, clock: &mut f64, pace: Pace) {
    let start = Instant::now();
    let (mut waited, mut frames) = (Duration::ZERO, 0);
    let mut quiet = 0;
    let mut restarts = 0;
    // What the last answers that changed the window changed, for the panic.
    let mut changed: Vec<String> = vec![];
    loop {
        // The link's answers come on threads of its own: wait for them
        // without drawing (a frame drawn meanwhile only costs time), taking
        // what arrives as the window's loop does. The deadline counts one
        // wait: a call that is never answered, not the frames drawn between
        // answers.
        let end = Instant::now() + DEADLINE;
        let mut brought = false;
        let before = pending(&rt.state).map(|_| rt.state.feats.data.clone());
        while let Some(what) = pending(&rt.state) {
            assert!(Instant::now() < end, "the window waited {DEADLINE:?} for its link: {what}");
            std::thread::sleep(Duration::from_millis(5));
            waited += Duration::from_millis(5);
            let c = *clock;
            rt.update(|s, tx| brought |= s.poll(c, tx));
        }
        if brought {
            quiet = 0;
            restarts += 1;
            let data = &rt.state.feats.data;
            let keys: Vec<&str> = data.iter().filter(|(k, v)| before.as_ref().and_then(|b| b.get(*k)) != Some(*v)).map(|(k, _)| k.as_str()).collect();
            changed.push(if keys.is_empty() { "no feature's data (the list, a pane, the app's own state)".into() } else { keys.join(", ") });
            if changed.len() > 5 {
                changed.remove(0);
            }
            assert!(restarts <= RESTARTS, "the window kept changing: {RESTARTS} answers in a row started its quiet frames again; the last ones changed: {}", changed.join(" | "));
        }
        if quiet >= pace.quiet {
            break;
        }
        *clock += pace.tick;
        let c = *clock;
        if pace.poll_first {
            rt.update(|s, tx| {
                s.poll(c, tx);
            });
            rt.frame(pace.dt);
        } else {
            rt.frame(pace.dt);
            rt.update(|s, tx| {
                s.poll(c, tx);
            });
        }
        frames += 1;
        quiet += 1;
    }
    if std::env::var_os("SBXW_TEST_WAITLOG").is_some() {
        let test = std::thread::current().name().unwrap_or("?").to_string();
        eprintln!("WAITLOG {test} {} {frames} {restarts} {} {} {}", pace.quiet, waited.as_millis(), start.elapsed().as_millis(), changed.join(" | "));
    }
}

/// Loads `path` as the screen `name`, recorded in the app's store as an
/// override it already knows. The app marks an override file older than its
/// own binary as made for an older version (shell.rs, `check_overrides`):
/// stale, with a notice over the window. The binary's time is the host's (the
/// worktree is mounted) and a temp file's the guest's; after a pause of the
/// VM the guest's clock lags the host's (72 s seen on 2026-12-12), and a
/// test's fresh screen, written just after a build, read as stale. That check
/// is not these tests' subject.
pub fn load_screen(rt: &mut Runtime<App>, name: &str, path: &std::path::Path) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    rt.update(|s, _| {
        let builtin = crate::shell::store::hash(crate::screen::builtin(name).unwrap_or(""));
        s.store.set_in("overrides", name, serde_json::json!({ "builtin": builtin, "override": crate::shell::store::hash(&text) }));
        s.screens.iter_mut().find(|x| x.name == name).unwrap_or_else(|| panic!("no screen {name}")).load_file(path.to_path_buf());
    });
}

/// Changes the sandbox list the app holds (`f`), and makes the fixture
/// daemon answer the same list. The link reads the list again every 15 s of
/// real time (client.rs, `REFRESH_EVERY`): a list changed in the app alone
/// came back as the fixture's on a loaded machine, a sandbox it does not
/// list had its panes emptied (shell.rs, "A sandbox gone from the list"),
/// and the test checked a window it had not built. Use it in every test
/// whose waits run `App::poll` (it takes the link's news).
pub fn set_sandboxes(a: &mut App, f: impl FnOnce(&mut Vec<crate::client::Sandbox>)) {
    f(&mut a.sandboxes);
    if let Some(fx) = a.fixture_daemon() {
        fx.set_sandboxes(a.sandboxes.clone());
    }
}

/// At least `n` frames at the usual pace, the last `n` of them with the
/// fixture's link quiet: a step that waits for a press's answer, not for a
/// count of frames a loaded machine may not reach.
pub fn frames(rt: &mut Runtime<App>, n: usize) {
    let mut clock = 0.0;
    settle_with(rt, &mut clock, Pace { quiet: n, ..Pace::STD });
}

/// The app's own loop as the window runs it (`App::poll`, then a frame of
/// `dt`), until the fixture's link has been quiet for `n` frames in a row.
pub fn rest(rt: &mut Runtime<App>, dt: f64, n: usize) {
    let pace = Pace { dt, tick: 0.0, quiet: n, poll_first: true };
    settle_with(rt, &mut 0.0, pace);
}

/// The node whose `key` is `k`, depth first.
pub fn find_by_key<'a>(n: &'a crate::luau::Node, k: &str) -> Option<&'a crate::luau::Node> {
    if n.key.as_deref() == Some(k) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find_by_key(c, k))
}

/// The node whose key as the screen gives it (`screen::key_of`: its key, or
/// the one Rune derives) is `k`, depth first.
pub fn find_by_key_of<'a>(n: &'a crate::luau::Node, k: &str) -> Option<&'a crate::luau::Node> {
    if crate::screen::key_of(n).as_deref() == Some(k) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find_by_key_of(c, k))
}

/// A press in the middle of what `key` names, then [`settle`].
pub fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is not drawn"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

/// A feature intent as the core hands it to `act`.
pub fn asked(name: &'static str, args: serde_json::Value) -> crate::feat::Asked {
    crate::feat::Asked { name, args: args.as_object().cloned().unwrap_or_default() }
}

/// [`asked`], first checked as the core checks it (`intent::parse`, against
/// the feature's own row of the registry).
pub fn asked_checked(name: &'static str, args: serde_json::Value) -> crate::feat::Asked {
    crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": name, "args": args })).unwrap_or_else(|e| panic!("{name}: {e}"));
    asked(name, args)
}

/// Every node of a tree, depth first.
pub fn walk<'a>(n: &'a crate::luau::Node, out: &mut Vec<&'a crate::luau::Node>) {
    out.push(n);
    for c in &n.children {
        walk(c, out);
    }
}

/// Runs an intent as a press on a screen runs it: checked by
/// `intent::parse`, then `Host::intents` (which runs it and pushes the data
/// to the screens after it, as a real press does; `App::run_intent` alone
/// does not push, so a screen that fails to redraw would go unseen).
pub fn send_intent(rt: &mut Runtime<App>, name: &str, args: serde_json::Value) {
    let list = crate::intent::parse(&serde_json::json!({ "kind": "intent", "name": name, "args": args })).unwrap_or_else(|e| panic!("{name}: {e}"));
    rt.update(|s, _| crate::screen::Host::intents(s, "test", list));
}

/// [`send_intent`], then [`settle`].
pub fn intent(rt: &mut Runtime<App>, name: &str, args: serde_json::Value) {
    send_intent(rt, name, args);
    settle(rt);
}

/// Runs one row of a table: None when it passed, else what failed, named by
/// `case`. A table calls it for every row and reports the failures together
/// (it does not stop at the first). The failed assertion's own message is
/// kept: `row("ci-stale", ..)` gives "ci-stale: <the assert's message>".
pub fn row(case: &str, f: impl FnOnce()) -> Option<String> {
    let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).err()?;
    let what = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "a panic with no message".into());
    Some(format!("{case}: {what}"))
}

/// A file or folder a test makes under the temp dir, removed when the guard
/// goes: at the end of the test, and on a panic too. `std::env::temp_dir()`
/// is never emptied, and the window tests once left 7000 fixture files there
/// (scripts/run-suite.sh now fails a suite that leaves an `sbxw-*` entry).
pub struct TempPath(std::path::PathBuf);

impl TempPath {
    /// `<temp dir>/<name>`, not created: the test writes it.
    pub fn named(name: &str) -> TempPath {
        TempPath(std::env::temp_dir().join(name))
    }

    /// The path as the app's `--fixture` takes it.
    pub fn arg(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl std::ops::Deref for TempPath {
    type Target = std::path::PathBuf;
    fn deref(&self) -> &std::path::PathBuf {
        &self.0
    }
}

impl AsRef<std::path::Path> for TempPath {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() { std::fs::remove_dir_all(&self.0) } else { std::fs::remove_file(&self.0) };
    }
}
