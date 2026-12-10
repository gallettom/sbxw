//! A busy button (`button{ busy = true }`, screen.rs): its own colours, a
//! spinner, no press (pointer or keyboard), frames asked for only while one
//! is drawn, a resting ring under Reduce Motion. And a menu beside it, for
//! the floats' motion: whole the frame it opens under Reduce Motion, a fade
//! and a growth otherwise, and no frame asked for once it rests; and a
//! hover group whose `conceal` mark gives way to the pointer and the focus.
//! And the working dot's pulse (`dot{ pulse = true }`): the window wakes
//! for it at `theme::pulse::FPS` only while one is drawn, never under
//! Reduce Motion.

use crate::shell::{view, App, Args};
use crate::test_support::settle;
use rune::{Key, KeyEvent, Runtime};

const SCREEN: &str = r#"
return {
  render = function(state)
    return row{ gap = 8,
      text{ "N" .. (state.n or 0), key = "count" },
      button{ "Work", variant = "primary", on = "bump", busy = state.busy ~= false, key = "work" },
      button{ "Off", variant = "primary", on = "bump", disabled = true, key = "off" },
      button{ "Done", on = "stop", key = "stop" },
      button{ "off", label = "Leads only: off", on = "bump", key = "named" },
      menu{ "More", id = "more", items = { "a", "b" }, on = "pick" },
      row{ key = "grp", hover_group = true, gap = 8,
        text{ "Label", key = "grp-label" },
        text{ "M", key = "grp-mark", conceal = true },
        button{ "Go", on = "bump", key = "grp-go", reveal = true } },
      state.pulse and dot{ tone = "blue", pulse = true, key = "pulse" } or false,
      button{ "Pulse", on = "pulse", key = "pulse-on" } }
  end,
  actions = { bump = function(state) state.n = (state.n or 0) + 1 end,
              stop = function(state) state.busy = false end,
              pulse = function(state) state.pulse = not state.pulse end,
              pick = function() end },
}
"#;


fn window(reduced: bool) -> Runtime<App> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("sbxw-busy-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("topbar.luau");
    std::fs::write(&path, SCREEN).unwrap();
    let path = format!("{}/fixtures/shell/two-panes.json", env!("CARGO_MANIFEST_DIR"));
    let mut a = App::new(Args { fixture: Some(path), ..Args::default() });
    a.store = crate::shell::store::Store::memory();
    // The status bar reads the git item after a wall-clock debounce and
    // follows this process's CPU share as the clock ticks: frames never pass
    // that time, so a slow run drew the bar after the test had settled. This
    // test is about a button: the bar is told its window is off screen.
    a.statusbar_visible(false);
    let mut rt = Runtime::new(a, view, (1284.0, 816.0), rune::Env::new(true, 1.0));
    settle(&mut rt);
    rt.update(|s, _| s.screens.iter_mut().find(|x| x.name == "topbar").unwrap().load_file(dir.join("topbar.luau")));
    rt.set_system_reduced_motion(reduced);
    settle(&mut rt);
    // The features' periodic reads too (approvals, threads, usage: real
    // time): a slow run set their wakes within the pulse's two frames
    // (`pulse_wake`), 13 times in 40 beside 24 busy cores; 0 in 40 with the
    // hold and the frames below.
    rt.update(|s, _| s.feats_hold_reads());
    // Rune keeps each wake the app asked for until its clock passes it
    // (`wake_deadlines`): those asked before the hold are spent here, a frame
    // at each, up to the held reads an hour away.
    for _ in 0..1000 {
        match rt.wake_deadline().map(|d| d - rt.t) {
            Some(left) if left < 600.0 => {
                rt.frame(left.max(0.0) + 0.001);
            }
            _ => break,
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    rt
}

fn info(rt: &Runtime<App>, key: &str) -> rune::ElementInfo {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).unwrap_or_else(|| panic!("{key} is not drawn"))
}

fn count(rt: &Runtime<App>) -> String {
    info(rt, "count").text.unwrap()
}

fn spinning(rt: &Runtime<App>) -> usize {
    rt.elements().iter().filter(|e| !e.exiting && e.loop_phase.is_some()).count()
}

use crate::test_support::press;

/// When the window next wakes, in seconds from now, if that is as soon as a
/// pulse would ask (within two of its frames): the app's own timers (a
/// tooltip's delay, the status bar's), a second and more away, are not
/// this test's.
fn pulse_wake(rt: &Runtime<App>) -> Option<f64> {
    rt.wake_deadline().map(|d| d - rt.t).filter(|d| *d <= 2.0 / f64::from(crate::theme::pulse::FPS))
}

#[test]
fn a_busy_button_keeps_its_colours_and_a_disabled_one_is_dimmed() {
    let mut rt = window(false);
    assert!(info(&rt, "work").opacity > 0.99, "busy is not dimmed");
    assert!(info(&rt, "off").opacity < 1.0, "disabled is dimmed");
    assert_eq!(spinning(&rt), 1, "one spinner, on the busy button");
    // The name read aloud: its text, or its `label` where the word is only a state.
    assert_eq!(info(&rt, "stop").label.as_deref(), Some("Done"));
    assert_eq!(info(&rt, "named").label.as_deref(), Some("Leads only: off"), "the label, not the visible word");
    // A hover group's `conceal` mark: whole at rest, gone (and the revealed
    // action shown) while the pointer is in the group or the focus is.
    let mark = |rt: &Runtime<App>| info(rt, "grp-mark").opacity;
    assert!(mark(&rt) > 0.99 && info(&rt, "grp-go").opacity < 0.01, "at rest: the mark, not the action");
    let (x, y) = rt.find("grp-label").expect("the group's label is drawn");
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(mark(&rt) < 0.01 && info(&rt, "grp-go").opacity > 0.99, "hovered: the action, not the mark");
    rt.pointer_leave();
    settle(&mut rt);
    assert!(mark(&rt) > 0.99, "back at rest");
    rt.update(|_, tx| tx.focus("grp-go", true));
    settle(&mut rt);
    assert!(mark(&rt) < 0.01, "the focus in the group conceals it too");
}

#[test]
fn a_busy_button_ignores_the_pointer_and_the_keyboard() {
    let mut rt = window(false);
    press(&mut rt, "work");
    assert_eq!(count(&rt), "N0");
    rt.update(|_, tx| tx.focus("work", true));
    settle(&mut rt);
    for k in [Key::Enter, Key::Text(" ".into())] {
        rt.key(KeyEvent { key: k, mods: rune::Mods::default() });
        settle(&mut rt);
    }
    assert_eq!(count(&rt), "N0", "no press reached the action");
}

#[test]
fn frames_are_asked_for_only_while_a_busy_button_is_drawn() {
    let mut rt = window(false);
    assert!(rt.frame(0.05), "the spinner turns: another frame is due");
    press(&mut rt, "stop");
    assert_eq!(spinning(&rt), 0);
    assert!(!rt.frame(0.05), "idle again: nothing asks for a frame");
    // No working dot drawn: nothing wakes the window.
    assert_eq!(pulse_wake(&rt), None, "no pulse, no wake");
    // A working dot: no frame asked for, a wake at the pulse's rate.
    press(&mut rt, "pulse-on");
    assert_eq!(spinning(&rt), 1, "the dot pulses");
    settle(&mut rt);
    assert!(!rt.frame(0.0), "the pulse asks for no frame of its own");
    let due = pulse_wake(&rt).expect("the pulse wakes the window");
    assert!(due > 0.0 && due <= 1.0 / f64::from(crate::theme::pulse::FPS) + 1e-3, "at its rate: in {due} s");
    // The dot gone: no wake.
    press(&mut rt, "pulse-on");
    rt.frame(0.05);
    assert_eq!(spinning(&rt), 0);
    assert_eq!(pulse_wake(&rt), None, "the dot gone, no wake");
}

#[test]
fn under_reduced_motion_the_ring_rests_and_a_menu_lands_at_once() {
    let mut rt = window(true);
    assert!(!rt.frame(0.05), "no frames are asked for");
    assert!(info(&rt, "work").opacity > 0.99);
    assert_eq!(spinning(&rt), 1);
    assert!(rt.elements().iter().filter(|e| e.loop_phase.is_some()).all(|e| e.loop_phase == Some(0.0)));
    // A working dot under Reduce Motion: drawn whole, still, and no wake.
    press(&mut rt, "stop");
    press(&mut rt, "pulse-on");
    assert!(info(&rt, "pulse").opacity > 0.99, "the dot whole");
    assert!(!rt.frame(0.05));
    assert_eq!(pulse_wake(&rt), None, "Reduce Motion: the pulse never wakes the window");
    // A float (theme::Appear): one frame after the press, the menu's list
    // is whole under Reduce Motion (no fade, no growth toward its button)
    // and still fading in otherwise; once it rests, nothing asks for a frame
    // (the busy button stopped first: its spinner turns with motion on).
    for reduced in [true, false] {
        let mut rt = window(reduced);
        press(&mut rt, "stop");
        let (x, y) = rt.find("more").expect("the menu's button is drawn");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        let list = info(&rt, "more-list");
        if reduced {
            assert!(list.opacity > 0.99 && (list.scale - 1.0).abs() < 1e-3, "whole at once: opacity {}, scale {}", list.opacity, list.scale);
        } else {
            assert!(list.opacity < 0.99, "with motion it fades in: opacity {}", list.opacity);
        }
        settle(&mut rt);
        assert!(info(&rt, "more-list").opacity > 0.99, "open");
        assert!(!rt.frame(0.05), "an open menu at rest asks for no frame (reduced: {reduced})");
    }
}

#[test]
fn a_button_that_stops_being_busy_presses_again() {
    let mut rt = window(false);
    press(&mut rt, "stop");
    press(&mut rt, "work");
    assert_eq!(count(&rt), "N1");
}
