//! The bring-ups' popover over the status bar (key `status-jobs-pop`):
//! what the "New sandboxes" panel used to list, opened by a press on the
//! bar's bring-up entry. Each sandbox being created: its name and how it
//! stands, the plan's steps (the running one with what sbx prints under
//! it), the failure and its reason, the warnings, and the two actions that
//! existed (Retry, Dismiss: create's own intents). Nothing else is
//! pressable. Escape and a press outside close it, and it closes by itself
//! when nothing is left to show. Bounded: a long list scrolls inside.

use super::{App, Pop, POP_W, TEXT};
use crate::theme::{Appear, Float, Lift};
use crate::feat::{create, Asked};
use crate::intent::Intent;
use crate::screen;
use crate::theme::{self, c};
use rune::{el, row, text, Cursor, El};
use serde_json::Value as J;

/// The sandboxes being created (the popover's lines): create's list.
pub fn listed() -> Vec<J> {
    create::jobs_view()
}

impl App {
    /// Opens the popover when there is something to list (the bar's press,
    /// the palette, the old `open_panel create-jobs`); else says so.
    pub(in crate::shell) fn statusbar_open_jobs(&mut self) {
        if listed().is_empty() {
            self.status.pop = None;
            return self.notify("Nothing is being created.", false);
        }
        self.status.pop = Some(Pop::Jobs);
        self.bar_menu = None;
        for s in &mut self.screens {
            s.close_menus();
        }
    }

    /// Another feature's intent from a card (an allow, the Kits panel),
    /// checked as from a screen; the popover closes for its dialog.
    fn statusbar_job_ask(&mut self, name: &'static str, args: J) {
        self.status.pop = None;
        let args = args.as_object().cloned().unwrap_or_default();
        self.run_intent("statusbar", Intent::Feature(Asked { name, args }));
        self.push_data();
    }

    fn statusbar_job_intent(&mut self, name: &'static str, sandbox: &str) {
        let args = serde_json::json!({ "sandbox": sandbox }).as_object().cloned().unwrap_or_default();
        self.run_intent("statusbar", Intent::Feature(Asked { name, args }));
        if listed().is_empty() {
            self.status.pop = None;
        }
        self.push_data();
    }
}

fn tone_of(state: &str) -> (&'static str, &'static str) {
    match state {
        "failed" => ("close", "red"),
        "asking" => ("warning", "amber"),
        "ready" => ("check", "green"),
        _ => ("reload", "blue"),
    }
}

fn small(t: &str, color: &str) -> El {
    text(t.to_string()).font(screen::body(TEXT, 400.0)).color(c(color))
}

/// A small action button (Retry, Dismiss): its key, label, colour by meaning.
fn action(key: String, label: &str, icon: Option<&str>, tone: &str, press: impl Fn(&mut App) + 'static) -> El {
    let (fg, tint) = screen::action_tone(tone);
    let (fg, tint) = (theme::hex(fg), theme::hex(tint));
    let mut b = row()
        .key(key)
        .role("button")
        .label(label.to_string())
        .h(24.0)
        .px(8.0)
        .gap(crate::theme::spacing::INLINE)
        .items_center()
        .radius(theme::radius("xs").unwrap())
        .hover(tint)
        .focus_ring(crate::theme::focus::W, crate::theme::focus::OUT, c("focus"))
        .cursor(Cursor::Pointer)
        .on_press(press);
    if let Some(i) = icon {
        b = b.child(rune::icon(crate::icons::get(i).unwrap(), theme::icon::SMALL).color(fg));
    }
    b.child(text(label.to_string()).font(screen::body(TEXT, 500.0)).color(fg))
}

/// One sandbox being created (key `<p>-<name>`: `job` in the popover,
/// `corner-job` in the corner). `compact` (the corner) lists only the step
/// that runs or failed, and turns a busy ring while it runs.
fn card(j: &J, p: &str, compact: bool) -> El {
    let name = j["sandbox"].as_str().unwrap_or("").to_string();
    let state = j["state"].as_str().unwrap_or("running");
    let (icon, tone) = tone_of(state);
    let head_c = match state {
        "failed" => "red-text",
        "asking" => "amber",
        _ => "text-muted",
    };
    let mut col = rune::col()
        .key(format!("{p}-{name}"))
        .w_full()
        .gap(theme::spacing::XS)
        .padding(theme::spacing::SM)
        .radius(theme::radius("sm").unwrap())
        .border(theme::stroke::HAIRLINE, c(if state == "failed" { "red-border" } else { "border" }))
        .child(
            row()
                .w_full()
                .gap(crate::theme::spacing::INLINE)
                .items_center()
                .child(if compact && state == "running" {
                    screen::busy_spinner(theme::icon::SMALL, c(tone)).key(format!("{p}-{name}-busy"))
                } else {
                    rune::icon(crate::icons::get(icon).unwrap(), theme::icon::SMALL).color(c(tone))
                })
                .child(text(name.clone()).font(screen::body(TEXT, 600.0)).color(c("text-bright")).truncate().min_w(0.0).grow(1.0))
                .child(small(j["headline"].as_str().unwrap_or(""), head_c)),
        );
    let steps = j["steps"].as_array().cloned().unwrap_or_default();
    if state == "running" && steps.is_empty() {
        col = col.child(small("Waiting for the daemon to say what it will do...", "text-muted").wrap());
    }
    for (i, s) in steps.iter().enumerate() {
        let st = s["state"].as_str().unwrap_or("waiting");
        if compact && st != "running" && st != "failed" {
            continue;
        }
        let (mark, mc) = match st {
            "done" => ("check", "green"),
            "running" => ("reload", "blue"),
            "failed" => ("close", "red"),
            _ => ("chevron-right", "text-muted"),
        };
        col = col.child(
            row()
                .key(format!("{p}-{name}-step-{}", i + 1))
                .w_full()
                .gap(crate::theme::spacing::INLINE)
                .items_center()
                .child(rune::icon(crate::icons::get(mark).unwrap(), theme::icon::SMALL).color(c(mc)))
                .child(small(s["label"].as_str().unwrap_or(""), if st == "waiting" { "text-muted" } else { "text" }).truncate().min_w(0.0).grow(1.0)),
        );
        if let Some(d) = s["detail"].as_str() {
            // What sbx prints under the running step, its last line.
            col = col.child(text(d.to_string()).font(screen::body(crate::theme::font_size::CAPTION, 400.0).mono()).color(c("text-muted")).truncate().min_w(0.0).pl(crate::theme::icon::SMALL + crate::theme::spacing::INLINE)
.help(d.to_string()));
        }
    }
    if let Some(e) = j["error"].as_str() {
        col = col.child(small(e, if state == "asking" { "amber" } else { "red-text" }).wrap().key(format!("{p}-{name}-error")));
    }
    for w in j["warnings"].as_array().into_iter().flatten().filter_map(J::as_str) {
        col = col.child(small(w, "amber").wrap());
    }
    col = denied(col, &name, &j["denied"], p);
    let mut buttons = row().w_full().gap(4.0).items_center().child(el().grow(1.0));
    let mut any = false;
    if j["can_retry"] == true {
        let n = name.clone();
        buttons = buttons.child(action(format!("{p}-retry-{name}"), "Retry", Some("reload"), "blue", move |s: &mut App| s.statusbar_job_intent("create_retry", &n)));
        any = true;
    }
    if state != "running" {
        let n = name.clone();
        buttons = buttons.child(action(format!("{p}-dismiss-{name}"), "Dismiss", None, "neutral", move |s: &mut App| s.statusbar_job_intent("create_dismiss", &n)));
        any = true;
    }
    if any {
        col = col.child(buttons);
    }
    col
}

/// Hosts shown in a card before "and N more: open Kits".
const DENIED_SHOWN: usize = 3;

/// The hosts sbx denied a kit install (sbx 0.54; create's `denied`): the
/// first few, each with its allow (network's own intent, the core's
/// dialog), then the Kits panel for the rest. Retry is the card's own.
/// For a sandbox that does not exist the rule is every sandbox's, and the
/// button says so.
fn denied(mut col: El, name: &str, d: &J, p: &str) -> El {
    let Some(hosts) = d["hosts"].as_array().filter(|h| !h.is_empty()) else { return col };
    let global = d["allow_scope"] == "global";
    let n = hosts.len();
    col = col.child(small(&format!("sbx denied {n} host{}:", if n == 1 { "" } else { "s" }), "red-text").key(format!("{p}-{name}-denied")));
    for h in hosts.iter().take(DENIED_SHOWN) {
        let host = h["host"].as_str().unwrap_or("").to_string();
        // The host in monospace beside "allowed" or its allow's label (both
        // Inter): on Inter's baseline, one baseline per line
        // (theme::on_ui_baseline). Its box keeps its height: nothing moves.
        let mono = screen::body(TEXT, 400.0).mono();
        let mut host_t = text(host.clone()).key(format!("{p}-{name}-denied-{host}-host")).font(mono).color(c("text")).truncate().min_w(0.0).grow(1.0);
        if let Some((on_ui, line_h)) = theme::on_ui_baseline(mono) {
            host_t = host_t.font(on_ui).h(line_h);
        }
        let mut r = row()
            .key(format!("{p}-{name}-denied-{host}"))
            .w_full()
            .gap(crate::theme::spacing::INLINE)
            .items_center()
            .child(host_t);
        if h["allowed"] == true {
            r = r.child(small("allowed", "green"));
        } else {
            let (sb, hs) = (name.to_string(), host.clone());
            let label = if global { "Allow for all sandboxes" } else { "Allow for this sandbox" };
            r = r.child(action(format!("{p}-allow-{name}-{host}"), label, None, "green", move |s: &mut App| {
                s.statusbar_job_ask("network_allow", serde_json::json!({ "sandbox": sb, "resources": hs, "global": global }))
            }));
        }
        col = col.child(r);
    }
    if n > DENIED_SHOWN {
        let sb = name.to_string();
        col = col.child(
            row().w_full().items_center().child(el().grow(1.0)).child(action(format!("{p}-denied-more-{name}"), &format!("and {} more: open Kits", n - DENIED_SHOWN), None, "blue", move |s: &mut App| {
                s.statusbar_job_ask("kits_show", serde_json::json!({ "sandbox": sb }))
            })),
        );
    }
    col
}

/// The popover's surface, anchored above the bring-up entry, its list
/// bounded by the window's height and scrolled inside.
pub fn popover(s: &App) -> El {
    let jobs = listed();
    let max_h = (s.window.1 - 120.0).clamp(120.0, 520.0);
    let mut list = rune::col().w_full().gap(8.0);
    for j in &jobs {
        list = list.child(card(j, "job", false));
    }
    let failed = jobs.iter().filter(|j| j["state"] == "failed").count();
    let title = match (jobs.len() - failed, failed) {
        (0, 1) => "1 sandbox not created".to_string(),
        (0, n) => format!("{n} sandboxes not created"),
        (1, 0) => "1 sandbox being created".to_string(),
        (n, 0) => format!("{n} sandboxes being created"),
        (n, f) => format!("{n} being created, {f} not created"),
    };
    let surface = rune::col()
        .key("status-jobs-pop")
        .role("dialog")
        .label("Sandboxes being created")
        .anchored("status-jobs".to_string(), rune::Side::Top, rune::Align::Start, theme::spacing::INLINE)
        .w(POP_W.min(s.window.0 - 2.0 * theme::spacing::SM))
        .padding(theme::spacing::MD)
        .gap(crate::theme::spacing::INLINE)
        .float()
        .radius(theme::radius("md").unwrap())
        .lift(crate::theme::elevation::OVERLAY)
        .appear(theme::ANCHOR_BOTTOM)
        .child(text(title).key("status-jobs-pop-title").font(screen::body(crate::theme::font_size::BODY, 600.0)).color(c("text-bright")))
        .child(rune::col().key("status-jobs-pop-list").w_full().max_h(max_h).scroll(rune::ScrollSpec { stick_bottom: false }).child(list));
    surface
}

/// Cards drawn in the corner before "and N more: open the status bar".
pub const CORNER_MAX: usize = 3;
/// The corner cards' width (narrower in a narrow pane area).
pub const CORNER_W: f32 = 300.0;
/// Their distance from the pane area's right and bottom edges.
pub const CORNER_INSET: f32 = 12.0;

/// The bring-ups' corner cards (key `corner-jobs`), the web UI's corner
/// stack: pinned to the bottom right of the pane area, so they sit above the
/// status bar and left of the Jarvis panel and any docked panel, and never
/// cover either. Each sandbox in create's list, the newest on top: its name,
/// the step that runs (a busy ring), or its failure with sbx's words, the
/// hosts sbx denied (network's own allow) and Retry, Dismiss; the same
/// lines and actions as the popover, compact. A bring-up that ends ready
/// leaves the list, and its card goes (the status bar says "created").
/// Only the cards take a press: the stack has no ground of its own. Not
/// drawn while the popover lists the same jobs; a dialog, a menu or the
/// popover draws above it.
pub fn corner(s: &App) -> Option<El> {
    if s.status.pop == Some(Pop::Jobs) {
        return None;
    }
    let jobs = listed();
    if jobs.is_empty() {
        return None;
    }
    let area = s.rects.area.unwrap_or([0.0, 0.0, s.window.0, s.window.1]);
    let w = CORNER_W.min(area[2] - CORNER_INSET * 2.0).max(0.0);
    let mut stack = rune::col().key("corner-jobs").role("status").label("Sandboxes being created").w(w).gap(crate::theme::spacing::INLINE).pin(None, None, Some(CORNER_INSET), Some(CORNER_INSET));
    let n = jobs.len();
    // Toasts over the pane area: a float's ground, but no blur under them,
    // as they can stay for minutes over a terminal that prints (a blur
    // there would be drawn again on every frame of its output).
    for j in jobs.iter().rev().take(CORNER_MAX) {
        stack = stack.child(card(j, "corner-job", true).fill(theme::popover()).lift(crate::theme::elevation::FLOAT).appear(theme::ANCHOR_BOTTOM));
    }
    if n > CORNER_MAX {
        stack = stack.child(
            row().w_full().items_center().child(el().grow(1.0)).child(
                action("corner-jobs-more".into(), &format!("and {} more: open the status bar", n - CORNER_MAX), None, "blue", |s: &mut App| {
                    s.statusbar_open_jobs();
                    s.push_data();
                })
                .fill(theme::popover())
                .lift(crate::theme::elevation::FLOAT),
            ),
        );
    }
    Some(stack)
}
