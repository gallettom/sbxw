//! A watch on the UI thread for a freeze no headless run shows. Off by
//! default: `SBXW_DESKTOP_HANG=1` turns it on (a report after 3 s without
//! an answer), `SBXW_DESKTOP_HANG=<seconds>` sets that limit (2 to 60).
//!
//! Why: the person's freeze of 2026-12-09 (a page window holding a terminal
//! put in full screen on macOS, then the whole app stopped answering) does
//! not reproduce headless, and the app's log simply stops. This says where
//! the UI thread was when it stopped, and takes a sample of it.
//!
//! * The app notes its steps as it takes them ([`note`]): each window's
//!   turn in and out (Rune runs a window's events, frames and wakes inside
//!   its turn, so a note "turn in" with no "turn out" after it names the
//!   window the thread is stuck in), the windows' views, a page window's
//!   size, focus and visibility, the main window's visibility, a full screen
//!   asked. Off, a note is one load of a cached flag and formats nothing.
//! * On, a thread wakes the main window whenever the UI thread has noted
//!   nothing for a second, and waits for its next note. None within the
//!   limit: it logs `hang:` lines (how long since the last note, then the
//!   last notes, oldest first, each with how long ago), and on macOS samples
//!   the app for 3 s with `/usr/bin/sample` into a file of the temporary
//!   folder whose path it logs. One report per stall; `hang: the UI thread
//!   answered again after N s` if it comes back.
//!
//! What to run on the Mac: `desktop/docs/testing.md`, "A freeze on the Mac".

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 0: not read yet; 1: off; 2: on.
static STATE: AtomicU8 = AtomicU8::new(0);
/// Notes taken since the start: the watch sees the UI thread move by it.
static NOTES: AtomicU64 = AtomicU64::new(0);
/// The last notes.
static LAST: Mutex<Ring> = Mutex::new(Ring::new());
/// The watch runs (one per process).
static STARTED: AtomicBool = AtomicBool::new(false);

/// How many notes a report shows: about a second of a window drawing at 60 Hz.
const KEEP: usize = 64;
/// How long the UI thread may note nothing before the watch wakes the main
/// window (an idle app notes nothing: only a wake left unanswered is a stall).
const QUIET: Duration = Duration::from_secs(1);
/// How often the watch looks.
const TICK: Duration = Duration::from_millis(250);

/// The limit a value of `SBXW_DESKTOP_HANG` sets: `1`, `on`, `true` or `yes`
/// 3 s, a number of seconds from 2 to 60 that; anything else is off.
pub fn limit_from(v: Option<&str>) -> Option<Duration> {
    match v?.trim() {
        "1" | "on" | "true" | "yes" => Some(Duration::from_secs(3)),
        s => s.parse::<u64>().ok().filter(|n| (2..=60).contains(n)).map(Duration::from_secs),
    }
}

fn limit() -> Option<Duration> {
    limit_from(std::env::var("SBXW_DESKTOP_HANG").ok().as_deref())
}

/// Whether the watch is on (read once).
#[inline]
pub fn on() -> bool {
    match STATE.load(Relaxed) {
        0 => {
            let s = if limit().is_some() { 2 } else { 1 };
            match STATE.compare_exchange(0, s, Relaxed, Relaxed) {
                Ok(_) => s == 2,
                Err(now) => now == 2,
            }
        }
        s => s == 2,
    }
}

/// The UI thread takes a step that `what` says ("page-1: turn in"). Off,
/// `what` is never called.
#[inline]
pub fn note(what: impl FnOnce() -> String) {
    if on() {
        keep(Instant::now(), what());
    }
}

fn keep(at: Instant, what: String) {
    NOTES.fetch_add(1, Relaxed);
    LAST.lock().unwrap_or_else(|e| e.into_inner()).push(at, what);
}

/// The last [`KEEP`] notes, oldest first, with when they were taken.
#[derive(Debug, Default)]
pub struct Ring(VecDeque<(Instant, String)>);

impl Ring {
    pub const fn new() -> Ring {
        Ring(VecDeque::new())
    }

    pub fn push(&mut self, at: Instant, what: String) {
        if self.0.len() >= KEEP {
            self.0.pop_front();
        }
        self.0.push_back((at, what));
    }

    /// The report's lines at `now`: how long since the last note
    /// (`quiet`), then the notes, each with how long ago.
    pub fn report(&self, quiet: Duration, now: Instant) -> Vec<String> {
        let mut lines = vec![format!("hang: the UI thread has not answered for {:.1} s; its last steps, oldest first:", quiet.as_secs_f64())];
        lines.extend(self.0.iter().map(|(at, what)| format!("hang:   -{} ms {what}", now.saturating_duration_since(*at).as_millis())));
        lines
    }
}

/// What the watch does on a look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// Wake the main window: the UI thread has noted nothing for [`QUIET`].
    Wake,
    /// Still no note, the limit after the wake: report, with how long since the last note.
    Report(Duration),
    /// A note again after a report: the thread was silent this long.
    Back(Duration),
}

/// The watch's view of the UI thread: the notes it last saw and when they
/// moved, when it woke the main window, whether it reported this stall.
#[derive(Debug)]
pub struct Watch {
    limit: Duration,
    seen: u64,
    moved: Instant,
    woke: Option<Instant>,
    reported: bool,
}

impl Watch {
    pub fn new(limit: Duration, now: Instant) -> Watch {
        Watch { limit, seen: 0, moved: now, woke: None, reported: false }
    }

    /// A look at `now`, the UI thread having taken `notes` notes in all.
    pub fn look(&mut self, now: Instant, notes: u64) -> Act {
        if notes != self.seen {
            self.seen = notes;
            let was = std::mem::replace(&mut self.moved, now);
            self.woke = None;
            return if std::mem::take(&mut self.reported) { Act::Back(now.saturating_duration_since(was)) } else { Act::Nothing };
        }
        if self.reported {
            return Act::Nothing;
        }
        match self.woke {
            None if now.saturating_duration_since(self.moved) >= QUIET => {
                self.woke = Some(now);
                Act::Wake
            }
            Some(at) if now.saturating_duration_since(at) >= self.limit => {
                self.reported = true;
                Act::Report(now.saturating_duration_since(self.moved))
            }
            _ => Act::Nothing,
        }
    }
}

/// Starts the watch when it is on, once, with the main window's waker
/// (its setup). A wake from another thread is what the waker is for.
pub fn start(wake: rune::Waker) {
    let Some(limit) = limit() else { return };
    if STARTED.swap(true, Relaxed) {
        return;
    }
    let started = std::thread::Builder::new().name("sbxw hang watch".into()).spawn(move || {
        log::info!("hang: watching the UI thread (pid {}): a report after {} s without an answer", std::process::id(), limit.as_secs());
        let mut watch = Watch::new(limit, Instant::now());
        loop {
            std::thread::sleep(TICK);
            match watch.look(Instant::now(), NOTES.load(Relaxed)) {
                Act::Nothing => {}
                Act::Wake => wake(),
                Act::Report(quiet) => report(quiet),
                Act::Back(silent) => log::warn!("hang: the UI thread answered again after {:.1} s", silent.as_secs_f64()),
            }
        }
    });
    if let Err(e) = started {
        log::warn!("hang: no watch: {e}");
    }
}

fn report(quiet: Duration) {
    let lines = LAST.lock().unwrap_or_else(|e| e.into_inner()).report(quiet, Instant::now());
    for l in lines {
        log::error!("{l}");
    }
    sample();
}

/// The UI thread's stack while it is stuck: macOS's `sample`, 3 s.
#[cfg(target_os = "macos")]
fn sample() {
    let pid = std::process::id();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let path = std::env::temp_dir().join(format!("sbxw-hang-{pid}-{at}.txt"));
    let run = std::process::Command::new("/usr/bin/sample")
        .args([pid.to_string(), "3".into(), "-file".into()])
        .arg(&path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match run {
        Ok(s) if s.success() => log::error!("hang: the app's sample (3 s, the UI thread is the main thread): {}", path.display()),
        Ok(s) => log::error!("hang: sample ended with {s}: run `sample {pid} 5` in a terminal now"),
        Err(e) => log::error!("hang: no sample ({e}): run `sample {pid} 5` in a terminal now"),
    }
}

#[cfg(not(target_os = "macos"))]
fn sample() {
    log::error!("hang: for the UI thread's stack, run `gdb -p {} -batch -ex 'thread 1' -ex bt` now", std::process::id());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rule (the watch's): an idle UI thread is woken, not reported; one
    /// that leaves the wake unanswered past the limit is reported once, and
    /// heard when it comes back; a busy one is never woken. Off, a note
    /// formats nothing; on, the report holds the last notes, oldest first,
    /// at most `KEEP`. The variable's values each mean what the docs say.
    #[test]
    fn the_hang_watch_reports_a_silent_ui_thread_once_and_costs_nothing_off() {
        let s = Duration::from_secs_f64;
        let t0 = Instant::now();
        let mut w = Watch::new(s(3.0), t0);
        let looks = [(0.5, 0), (1.0, 0), (2.0, 0), (3.9, 0), (4.0, 0), (9.0, 0), (9.5, 1), (10.0, 1), (10.5, 1), (10.6, 2), (11.0, 2), (11.6, 2)];
        let acts: Vec<Act> = looks.iter().map(|&(at, n)| w.look(t0 + s(at), n)).collect();
        assert_eq!(
            acts,
            [
                Act::Nothing,
                Act::Wake,
                Act::Nothing,
                Act::Nothing,
                Act::Report(s(4.0)),
                Act::Nothing,
                Act::Back(s(9.5)),
                Act::Nothing,
                Act::Wake,
                Act::Nothing,
                Act::Nothing,
                Act::Wake,
            ],
            "quiet a second: woken; the limit after the wake: one report; a note: back; answered: no report"
        );
        // A busy thread (a note at every look) is never woken.
        let mut busy = Watch::new(s(3.0), t0);
        assert!((1..40u64).all(|n| busy.look(t0 + s(n as f64 * 0.25), n) == Act::Nothing), "a busy UI thread is left alone");
        for (v, want) in [(None, None), (Some("0"), None), (Some("1"), Some(3)), (Some("on"), Some(3)), (Some(" 5 "), Some(5)), (Some("2"), Some(2)), (Some("61"), None), (Some("soon"), None)] {
            assert_eq!(limit_from(v).map(|d| d.as_secs()), want, "SBXW_DESKTOP_HANG={v:?}");
        }
        if limit().is_none() {
            assert!(!on());
            note(|| panic!("a note formatted while the watch is off"));
        }
        let mut ring = Ring::new();
        for n in 0..KEEP + 6 {
            ring.push(t0, format!("step {n}"));
        }
        let lines = ring.report(s(4.0), t0 + s(0.25));
        assert_eq!(lines.len(), KEEP + 1, "the first line and the last {KEEP} notes");
        assert!(lines[0].contains("not answered for 4.0 s"), "{}", lines[0]);
        assert_eq!(lines[1], "hang:   -250 ms step 6", "oldest first, the first ones gone");
        assert_eq!(lines[KEEP], format!("hang:   -250 ms step {}", KEEP + 5));
    }
}
