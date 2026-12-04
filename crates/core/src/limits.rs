//! Why an agent session stopped on an API error, and in particular on a
//! usage limit of its account: the state the sandbox shows ("Stopped: usage
//! limit, resets 14:00") instead of reading as at work or plainly idle.
//!
//! Claude Code fires its `StopFailure` hook instead of `Stop` when an API
//! error ended the turn, with `error` (one of [`ERRORS`]), maybe
//! `error_details` (the API's own message) and `last_assistant_message`
//! (the error line Claude Code printed). The status hook forwards the three,
//! cut (`assets/status-hook.js`, `stopFailureFields`).
//!
//! `rate_limit` covers both a plan's usage limit and a short burst limit, so
//! [`classify`] calls it a usage limit only on evidence: Claude Code's own
//! limit line ("You've hit your ...", [`LIMIT_PREFIXES`]), or the account's
//! usage reading ([`crate::usage`]) at 100% for a window that has not reset
//! yet. Without it the state says "rate limited", never "usage limit".
//! Every other error is an "API error".
//!
//! The values were read from Claude Code 2.1.336's own code (the binary in a
//! sandbox), not from a real limit: compare at the next real one.
//!
//! Every text in here is the agent's side's: data, cut to one line, never
//! markup and never instructions. The clients word the state from the closed
//! `kind` and `label`, and show `detail` only as escaped text.

use crate::usage::Usage;
use serde::Serialize;

/// Claude Code's `StopFailure` `error` values (2.1.336). Anything else is
/// `unknown`.
pub const ERRORS: &[&str] = &[
    "authentication_failed",
    "oauth_org_not_allowed",
    "account_on_hold",
    "verification_required",
    "billing_error",
    "rate_limit",
    "overloaded",
    "invalid_request",
    "model_not_found",
    "server_error",
    "unknown",
    "max_output_tokens",
    "cloud_credential_error",
];

/// How Claude Code's limit line starts when a plan's or an organisation's
/// usage ran out (its own list of limit messages, 2.1.336). A burst limit
/// reads "API Error: Rate limited (429) ..." instead.
pub const LIMIT_PREFIXES: &[&str] = &[
    "You've hit your",
    "You've reached your",
    "You're out of usage credits",
    "You're out of extra usage",
    "Your org is out of usage",
];

/// Longest `detail` kept, in characters.
pub const DETAIL_MAX: usize = 160;
/// Longest `resets_text` kept, in characters.
pub const RESETS_TEXT_MAX: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    /// The account's usage ran out: the evidence says so.
    UsageLimit,
    /// `rate_limit` without that evidence: most likely a short burst limit.
    RateLimit,
    /// Any other API error.
    ApiError,
    /// Claude Code said the limit reset and it goes on by itself
    /// (`quota_auto_resume_fired`).
    Resuming,
    /// Claude Code said the limit reset and waits for the person
    /// (`quota_auto_resume_stale`).
    LimitReset,
}

impl StopKind {
    /// The words every client shows, before an optional reset time.
    pub fn label(self) -> &'static str {
        match self {
            StopKind::UsageLimit => "Stopped: usage limit",
            StopKind::RateLimit => "Stopped: rate limited",
            StopKind::ApiError => "Stopped: API error",
            StopKind::Resuming => "Usage limit reset: continuing",
            StopKind::LimitReset => "Usage limit reset: press Enter to continue",
        }
    }
}

/// Why a session stopped ([`crate::agents::SessionInfo::stopped`]). A wire
/// contract with the web UI, the desktop app and the phone.
#[derive(Clone, PartialEq, Eq, Serialize, Debug)]
pub struct Stopped {
    pub kind: StopKind,
    /// [`StopKind::label`], so a client needs no table of its own.
    pub label: &'static str,
    /// The `error` Claude Code gave, from [`ERRORS`] (`unknown` otherwise).
    pub error: &'static str,
    /// When the limit resets (ms), from the usage reading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_ms: Option<u64>,
    /// When it resets, in Claude Code's own words ("2pm (Europe/Zurich)"),
    /// when its limit line says so. Shown when `resets_ms` is absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_text: Option<String>,
    /// A short reason, the agent's side's text: one line, cut.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub since_ms: u64,
}

impl Stopped {
    /// The same stop, now `kind` (a notice about the limit).
    pub fn became(&self, kind: StopKind) -> Stopped {
        Stopped { kind, label: kind.label(), ..self.clone() }
    }
}

/// One line, no control characters, at most `max` characters (an ellipsis
/// when cut). `None` when nothing is left.
pub fn one_line(s: &str, max: usize) -> Option<String> {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty())?;
    let clean: String = line.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let clean = clean.trim();
    if clean.is_empty() {
        return None;
    }
    Some(if clean.chars().count() <= max {
        clean.to_string()
    } else {
        let mut out: String = clean.chars().take(max).collect();
        out.push('…');
        out
    })
}

/// The reset in a limit line: "... · resets 2pm (Europe/Zurich)" or
/// "... It resets Dec 5." gives "2pm (Europe/Zurich)", "Dec 5".
fn resets_in(message: &str) -> Option<String> {
    let at = message.find("resets ")? + "resets ".len();
    let rest = &message[at..];
    let end = rest.find(" \u{b7}").or_else(|| rest.find(". ")).unwrap_or(rest.len());
    one_line(rest[..end].trim_end_matches('.'), RESETS_TEXT_MAX)
}

/// The latest reset of a usage window at 100% that is still ahead (ms).
fn full_window_reset(usage: &Usage, now_ms: u64) -> Option<u64> {
    [(usage.five_hour_pct, usage.five_hour_resets_at), (usage.seven_day_pct, usage.seven_day_resets_at)]
        .into_iter()
        .filter_map(|(pct, at)| {
            let at_ms = u64::try_from(at?).ok()?.checked_mul(1000)?;
            (pct? >= 100.0 && at_ms > now_ms).then_some(at_ms)
        })
        .max()
}

/// A `StopFailure` as a closed state. `message` is its
/// `last_assistant_message`, `details` its `error_details`.
pub fn classify(error: &str, details: &str, message: &str, usage: &Usage, now_ms: u64) -> Stopped {
    let error = ERRORS.iter().copied().find(|e| *e == error.trim()).unwrap_or("unknown");
    let message = message.trim();
    let said = LIMIT_PREFIXES.iter().any(|p| message.starts_with(p));
    let full = full_window_reset(usage, now_ms);
    let kind = match error {
        "rate_limit" if said || full.is_some() => StopKind::UsageLimit,
        "rate_limit" => StopKind::RateLimit,
        _ => StopKind::ApiError,
    };
    let limit = kind == StopKind::UsageLimit;
    Stopped {
        kind,
        label: kind.label(),
        error,
        resets_ms: full.filter(|_| limit),
        resets_text: if limit && said { resets_in(message) } else { None },
        // Claude Code's line first: it is written for a person. The API's
        // raw message when there is no line.
        detail: one_line(message, DETAIL_MAX).or_else(|| one_line(details, DETAIL_MAX)),
        since_ms: now_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn usage(five: f64, five_at_s: i64, week: f64, week_at_s: i64) -> Usage {
        Usage {
            five_hour_pct: Some(five),
            seven_day_pct: Some(week),
            five_hour_resets_at: Some(five_at_s),
            seven_day_resets_at: Some(week_at_s),
            updated_ms: NOW - 60_000,
        }
    }

    /// Each row: (case, error, details, message, usage) and the state it
    /// must give. A usage limit only on evidence; the reset from the
    /// reading, else Claude Code's own words.
    #[test]
    fn a_stop_failure_is_a_usage_limit_only_on_evidence() {
        let now_s = (NOW / 1000) as i64;
        let none = Usage::default();
        let full_five = usage(100.0, now_s + 7200, 40.0, now_s + 86_400);
        let full_but_reset = usage(100.0, now_s - 60, 40.0, now_s + 86_400);
        let both_full = usage(100.0, now_s + 7200, 100.0, now_s + 86_400);
        let limit_line = "You've hit your 5-hour limit \u{b7} resets 2pm (Europe/Zurich)";
        let burst = "API Error: Rate limited (429) \u{b7} this may be a temporary capacity issue.";
        type Row<'a> = (&'a str, &'a str, &'a str, &'a str, &'a Usage, StopKind, Option<u64>, Option<&'a str>);
        let rows: &[Row] = &[
            ("the limit line says so", "rate_limit", "", limit_line, &none, StopKind::UsageLimit, None, Some("2pm (Europe/Zurich)")),
            ("line and reading: the reading's time", "rate_limit", "", limit_line, &full_five, StopKind::UsageLimit, Some((now_s as u64 + 7200) * 1000), Some("2pm (Europe/Zurich)")),
            ("a full window alone is evidence", "rate_limit", "", burst, &full_five, StopKind::UsageLimit, Some((now_s as u64 + 7200) * 1000), None),
            ("both full: the later reset binds", "rate_limit", "", "", &both_full, StopKind::UsageLimit, Some((now_s as u64 + 86_400) * 1000), None),
            ("a window past its reset is no evidence", "rate_limit", "", burst, &full_but_reset, StopKind::RateLimit, None, None),
            ("a burst with no evidence", "rate_limit", "429 {\"error\":{}}", burst, &none, StopKind::RateLimit, None, None),
            ("a spend limit is a usage limit", "rate_limit", "", "You've hit your monthly spend limit. /model to switch models.", &none, StopKind::UsageLimit, None, None),
            ("another error, even at 100%", "server_error", "", "API Error: 500 Internal server error", &full_five, StopKind::ApiError, None, None),
            ("the limit words on another error", "billing_error", "", limit_line, &none, StopKind::ApiError, None, None),
            ("an error outside the list", "brand_new", "", "", &none, StopKind::ApiError, None, None),
        ];
        let mut bad = vec![];
        for (case, error, details, message, u, kind, resets_ms, resets_text) in rows {
            let s = classify(error, details, message, u, NOW);
            if (s.kind, s.resets_ms, s.resets_text.as_deref()) != (*kind, *resets_ms, *resets_text) || s.label != kind.label() {
                bad.push(format!("{case}: {s:?}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));

        // The error is from the closed list; the detail is one cut line of
        // the agent's text, Claude Code's line before the API's message.
        let s = classify("brand_new", "", "", &none, NOW);
        assert_eq!((s.error, s.detail), ("unknown", None));
        let s = classify("server_error", "raw api message", "API Error: 500\nsecond line", &none, NOW);
        assert_eq!((s.error, s.detail.as_deref(), s.since_ms), ("server_error", Some("API Error: 500"), NOW));
        let s = classify("invalid_request", "the API's own words", "", &none, NOW);
        assert_eq!(s.detail.as_deref(), Some("the API's own words"), "no line: the API's message");
        let long = format!("<b>{}</b>\u{1b}[31m", "x".repeat(400));
        let d = classify("server_error", "", &long, &none, NOW).detail.unwrap();
        assert_eq!(d.chars().count(), DETAIL_MAX + 1, "cut, with an ellipsis");
        assert!(d.starts_with("<b>") && !d.contains('\u{1b}'), "kept as text, control characters out: {d}");
        let s = classify("rate_limit", "", "You've hit your weekly limit \u{b7} resets Dec 5, 9am \u{b7} /upgrade", &none, NOW);
        assert_eq!(s.resets_text.as_deref(), Some("Dec 5, 9am"));
        assert_eq!(s.became(StopKind::Resuming).label, "Usage limit reset: continuing");
    }
}
