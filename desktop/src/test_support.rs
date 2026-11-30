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
/// work as main.rs runs it (`App::poll`), until the fixture's link is quiet
/// for `pace.quiet` frames in a row. Panics with what was still pending once
/// [`DEADLINE`] passes.
pub fn settle_with(rt: &mut Runtime<App>, clock: &mut f64, pace: Pace) {
    let end = Instant::now() + DEADLINE;
    let mut quiet = 0;
    while quiet < pace.quiet {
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
        match pending(&rt.state) {
            None => quiet += 1,
            Some(what) => {
                quiet = 0;
                assert!(Instant::now() < end, "the window never settled in {DEADLINE:?}: {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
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
