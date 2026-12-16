//! What Codex CLI reports of its own usage: the plan's limits and each
//! conversation's token counters, read from the rollout files it keeps in
//! its sandbox, and an estimated cost from the person's own price table.
//!
//! Codex writes one file per conversation, JSON lines. A `token_count` line
//! carries the counters (cumulative for that conversation) and the account's
//! rate limits; a `turn_context` line carries the model. The daemon asks a
//! sandbox for the last of each ([`read_script`]) and gives what comes back
//! to [`parse_read`]. That output is untrusted: numbers, one clipped model
//! word and the limits are kept, everything else is dropped, and a field
//! that is missing or odd is "not reported", never zero.
//!
//! Assumed, not verified: `rate_limits.secondary` has the shape of
//! `primary`; `cached_input_tokens` is a part of `input_tokens`; reasoning
//! tokens are a part of the output tokens. sbxw ships no price.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The newest conversations a read asks for.
pub const MAX_CONVERSATIONS: usize = 50;
/// The most a read prints, and the most of it that is parsed.
pub const MAX_OUTPUT: usize = 256 * 1024;
/// A `token_count` line is a few hundred bytes of numbers: a longer one is
/// not one.
const MAX_LINE: usize = 16 * 1024;
const MODEL_MAX: usize = 80;
/// Printed before each conversation's lines.
const SEPARATOR: &str = "==";
/// The name, in `unpriced`, of conversations whose model was not found.
pub const UNKNOWN_MODEL: &str = "unknown";

/// The read-only command (`sh -c`) run in a Codex sandbox: for each of the
/// newest rollouts (by path, which is by date), a separator, `m <word>`
/// (the model of the last `turn_context` line, cut out by `sed`: that line
/// is never printed) and the last `token_count` line. No other line of a
/// rollout is printed: those hold the conversation. sh, grep, tail and sed
/// only: the image may have nothing else.
pub fn read_script() -> String {
    format!(
        r#"d="${{CODEX_HOME:-$HOME/.codex}}/sessions"
[ -d "$d" ] || d=/home/agent/.codex/sessions
set -- "$d"/*/*/*/rollout-*.jsonl
[ -e "$1" ] || exit 0
n=$#
[ "$n" -gt {MAX_CONVERSATIONS} ] && shift $((n - {MAX_CONVERSATIONS}))
for f in "$@"; do
  echo "{SEPARATOR}"
  grep '"type" *: *"turn_context"' "$f" | tail -n 1 | sed -n 's|.*"model" *: *"\([A-Za-z0-9._:/-]\{{1,{MODEL_MAX}\}}\)".*|m \1|p'
  grep '"type" *: *"token_count"' "$f" | tail -n 1
done | tail -c {MAX_OUTPUT}
"#
    )
}

/// A conversation's counters, or a sandbox's sums. `None`: not reported.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Tokens {
    pub input: Option<u64>,
    pub cached_input: Option<u64>,
    pub output: Option<u64>,
    pub reasoning_output: Option<u64>,
}

impl Tokens {
    fn any(&self) -> bool {
        [self.input, self.cached_input, self.output, self.reasoning_output].iter().any(Option::is_some)
    }

    fn add(&mut self, o: &Tokens) {
        let sum = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
        };
        self.input = sum(self.input, o.input);
        self.cached_input = sum(self.cached_input, o.cached_input);
        self.output = sum(self.output, o.output);
        self.reasoning_output = sum(self.reasoning_output, o.reasoning_output);
    }
}

/// One window of the plan's limits.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Window {
    pub minutes: u64,
    pub label: String,
    pub pct: f64,
    /// Unix seconds; `None` when the line did not say.
    pub resets_at: Option<i64>,
}

/// The word for a window of `minutes`.
pub fn window_label(minutes: u64) -> String {
    match minutes {
        300 => "5-hour".into(),
        10080 => "Weekly".into(),
        m if m % 1440 == 0 => format!("{}-day", m / 1440),
        m if m % 60 == 0 => format!("{}-hour", m / 60),
        m => format!("{m}-minute"),
    }
}

/// The account's limits as one line gave them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limits {
    /// Primary then secondary; a window not reported is left out.
    pub windows: Vec<Window>,
    /// The line's timestamp, unix seconds.
    pub at: Option<i64>,
}

/// What one `token_count` line carries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TokenCount {
    pub at: Option<i64>,
    pub tokens: Tokens,
    /// The windows, when the line reports at least one.
    pub windows: Vec<Window>,
}

/// A whole number, as an integer or as a float with no fraction.
fn whole(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0 && f.fract() == 0.0 && *f < 9e15).map(|f| f as u64))
}

fn timestamp(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => crate::usage::rfc3339_to_epoch(s),
        // Seconds, or milliseconds when too large to be seconds.
        n => whole(n).map(|n| if n > 100_000_000_000 { n / 1000 } else { n }).and_then(|n| i64::try_from(n).ok()),
    }
    .filter(|t| *t > 0)
}

fn window(v: Option<&Value>) -> Option<Window> {
    let w = v?.as_object()?;
    let minutes = w.get("window_minutes").and_then(whole).filter(|m| *m > 0)?;
    let pct = w.get("used_percent").and_then(Value::as_f64).filter(|p| p.is_finite() && *p >= 0.0)?;
    let resets_at = w.get("resets_at").and_then(timestamp);
    Some(Window { minutes, label: window_label(minutes), pct, resets_at })
}

/// One `token_count` line. `None` for anything that is not one. Total: no
/// input makes it panic, and a field it cannot read is not reported.
pub fn parse_token_count(line: &str) -> Option<TokenCount> {
    let line = line.trim();
    if line.len() > MAX_LINE {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let payload = v.get("payload")?;
    if v.get("type").and_then(Value::as_str) != Some("event_msg") || payload.get("type").and_then(Value::as_str) != Some("token_count") {
        return None;
    }
    let total = payload.get("info").and_then(|i| i.get("total_token_usage"));
    let count = |k: &str| total.and_then(|t| t.get(k)).and_then(Value::as_u64);
    let limits = payload.get("rate_limits");
    Some(TokenCount {
        at: v.get("timestamp").and_then(timestamp),
        tokens: Tokens {
            input: count("input_tokens"),
            cached_input: count("cached_input_tokens"),
            output: count("output_tokens"),
            reasoning_output: count("reasoning_output_tokens"),
        },
        windows: ["primary", "secondary"].into_iter().filter_map(|k| window(limits.and_then(|l| l.get(k)))).collect(),
    })
}

/// A model's name as text: short, of the characters a model id is made of.
/// Anything else is no name.
pub fn model_word(s: &str) -> Option<String> {
    let s = s.trim();
    let ok = !s.is_empty() && s.len() <= MODEL_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b));
    ok.then(|| s.to_string())
}

/// One conversation of a sandbox: its counters and its last model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conversation {
    pub model: Option<String>,
    pub tokens: Tokens,
}

/// What one read of a sandbox gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub conversations: Vec<Conversation>,
    /// The newest limits among its lines.
    pub limits: Option<Limits>,
}

/// The output of [`read_script`], as untrusted text. Only its last
/// [`MAX_OUTPUT`] bytes are looked at, and nothing before the first
/// separator (a cut may have left half a conversation there).
pub fn parse_read(out: &str) -> Read {
    let mut start = out.len().saturating_sub(MAX_OUTPUT);
    while !out.is_char_boundary(start) {
        start += 1;
    }
    let mut read = Read::default();
    let mut open: Option<Conversation> = None;
    let mut counted = false;
    let close = |open: &mut Option<Conversation>, counted: &mut bool, read: &mut Read| {
        if let Some(c) = open.take().filter(|_| *counted) {
            read.conversations.push(c);
        }
        *counted = false;
    };
    for line in out[start..].lines() {
        let line = line.trim_end_matches('\r');
        if line == SEPARATOR {
            close(&mut open, &mut counted, &mut read);
            open = Some(Conversation::default());
            continue;
        }
        let Some(conv) = open.as_mut() else { continue };
        if let Some(word) = line.strip_prefix("m ") {
            conv.model = model_word(word);
        } else if let Some(tc) = parse_token_count(line) {
            conv.tokens = tc.tokens;
            counted = tc.tokens.any();
            if !tc.windows.is_empty() && read.limits.as_ref().is_none_or(|l| tc.at.unwrap_or(0) >= l.at.unwrap_or(0)) {
                read.limits = Some(Limits { windows: tc.windows, at: tc.at });
            }
        }
    }
    close(&mut open, &mut counted, &mut read);
    let extra = read.conversations.len().saturating_sub(MAX_CONVERSATIONS);
    read.conversations.drain(..extra);
    read
}

/// One model's prices, in US dollars per million tokens.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub input: f64,
    /// The input price when absent.
    #[serde(default)]
    pub cached_input: Option<f64>,
    pub output: f64,
}

/// The person's price table (`prices.toml`): empty until they write one.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prices {
    /// The price of every model that has no entry of its own, the one of a
    /// conversation whose model was not found included.
    #[serde(default)]
    pub default: Option<Price>,
    #[serde(default)]
    pub models: BTreeMap<String, Price>,
}

impl Prices {
    pub fn parse(text: &str) -> Result<Self, String> {
        let prices: Prices = toml::from_str(text).map_err(|e| e.message().to_string())?;
        let named = prices.models.iter().map(|(name, p)| (name.as_str(), p));
        for (name, p) in named.chain(prices.default.iter().map(|p| ("default", p))) {
            let bad = |v: f64| !v.is_finite() || v < 0.0;
            if bad(p.input) || bad(p.output) || p.cached_input.is_some_and(bad) {
                return Err(format!("the prices of '{name}' must be zero or more"));
            }
        }
        Ok(prices)
    }

    /// The price of `model` (`None`: not found in the conversation): its
    /// own entry, else the default.
    pub fn of(&self, model: Option<&str>) -> Option<&Price> {
        model.and_then(|m| self.models.get(m)).or(self.default.as_ref())
    }
}

/// What `t` costs at `p`: the input that was not cached at the input price,
/// the cached input at its own (the input price when there is none), the
/// output at the output price. `None` when the input or the output was not
/// reported. Cached input not reported: all the input at the input price.
pub fn estimate(t: &Tokens, p: &Price) -> Option<f64> {
    let (input, output) = (t.input?, t.output?);
    let cached = t.cached_input.unwrap_or(0).min(input);
    let fresh = input - cached;
    Some((fresh as f64 * p.input + cached as f64 * p.cached_input.unwrap_or(p.input) + output as f64 * p.output) / 1e6)
}

/// What a Codex sandbox's row gains.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RowCost {
    /// The sums over its conversations; `None` until read.
    pub tokens: Option<Tokens>,
    /// The estimate for the conversations whose model has a price; `None`
    /// when none has.
    pub cost_usd: Option<f64>,
    /// Who made the figure: sbxw, from the person's prices.
    pub cost_by: &'static str,
    /// The models that have tokens and no price; empty when the table has
    /// a default.
    pub unpriced: Vec<String>,
}

/// The row of a sandbox whose conversations are `conversations` (`None`:
/// not read yet).
pub fn row(conversations: Option<&[Conversation]>, prices: &Prices) -> RowCost {
    let mut tokens = Tokens::default();
    let mut cost: Option<f64> = None;
    let mut unpriced = BTreeSet::new();
    for c in conversations.unwrap_or_default() {
        tokens.add(&c.tokens);
        match prices.of(c.model.as_deref()) {
            Some(p) => {
                if let Some(usd) = estimate(&c.tokens, p) {
                    *cost.get_or_insert(0.0) += usd;
                }
            }
            None => {
                unpriced.insert(c.model.clone().unwrap_or_else(|| UNKNOWN_MODEL.into()));
            }
        }
    }
    RowCost {
        tokens: tokens.any().then_some(tokens),
        // Rounded to a millionth, as a Claude Code row's sum is.
        cost_usd: cost.map(|c| (c * 1e6).round() / 1e6),
        cost_by: "sbxw",
        unpriced: unpriced.into_iter().collect(),
    }
}

/// What the daemon holds of Codex's usage: the account's limits (the newest
/// reading, whichever sandbox it came from) and each sandbox's
/// conversations as last read.
#[derive(Debug, Default)]
pub struct Book {
    limits: Option<Limits>,
    by_sandbox: HashMap<String, Vec<Conversation>>,
    /// The price table did not parse when last read: said once in the log.
    pub prices_unreadable: bool,
}

impl Book {
    /// A read of `sandbox` replaces its conversations; its limits replace
    /// the kept ones when their line is not older.
    pub fn apply(&mut self, sandbox: &str, read: Read) {
        self.by_sandbox.insert(sandbox.to_string(), read.conversations);
        if let Some(l) = read.limits {
            if self.limits.as_ref().is_none_or(|kept| l.at.unwrap_or(0) >= kept.at.unwrap_or(0)) {
                self.limits = Some(l);
            }
        }
    }

    pub fn forget(&mut self, sandbox: &str) {
        self.by_sandbox.remove(sandbox);
    }

    pub fn conversations(&self, sandbox: &str) -> Option<&[Conversation]> {
        self.by_sandbox.get(sandbox).map(Vec::as_slice)
    }

    /// The `codex` object of the usage answer.
    pub fn answer(&self) -> Value {
        let (windows, at) = self.limits.as_ref().map_or((&[][..], None), |l| (&l.windows[..], l.at));
        serde_json::json!({ "windows": windows, "read_at": at })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The line of check 21, rebuilt from the report: numbers only.
    const REAL: &str = r#"{"timestamp":"2026-12-16T09:30:00.123Z","ordinal":7,"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":12034,"cached_input_tokens":9000,"cache_write_input_tokens":0,"output_tokens":14,"reasoning_output_tokens":6,"total_tokens":12048},"last_token_usage":{"input_tokens":12034,"cached_input_tokens":9000,"cache_write_input_tokens":0,"output_tokens":14,"reasoning_output_tokens":6,"total_tokens":12048},"last_usage_includes_reasoning":true,"model_context_window":258400},"rate_limits":{"limit_id":"codex","limit_name":null,"primary":{"used_percent":15.0,"window_minutes":10080,"resets_at":1797960497},"secondary":null,"credits":{"has_credits":false,"unlimited":false,"balance":"0"},"individual_limit":null,"spend_control_reached":null,"plan_type":null,"rate_limit_reached_type":null}}}"#;

    fn line(at: &str, limits: &str, total: &str) -> String {
        format!(r#"{{"timestamp":{at},"type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{total}}},"rate_limits":{limits}}}}}"#)
    }

    #[test]
    fn a_token_count_line_gives_the_limits_and_the_counters_or_nothing() {
        let tc = parse_token_count(REAL).unwrap();
        assert_eq!(tc.windows, vec![Window { minutes: 10080, label: "Weekly".into(), pct: 15.0, resets_at: Some(1_797_960_497) }]);
        assert_eq!(tc.tokens, Tokens { input: Some(12034), cached_input: Some(9000), output: Some(14), reasoning_output: Some(6) });
        assert_eq!(tc.at, crate::usage::rfc3339_to_epoch("2026-12-16T09:30:00Z"));

        // A secondary window, assumed of the primary's shape: primary first.
        let two = line("1800000000", r#"{"primary":{"used_percent":40,"window_minutes":300,"resets_at":1800001000},"secondary":{"used_percent":7.5,"window_minutes":10080}}"#, "{}");
        let tc = parse_token_count(&two).unwrap();
        assert_eq!(tc.at, Some(1_800_000_000));
        assert_eq!(tc.windows.iter().map(|w| (w.label.as_str(), w.pct, w.resets_at)).collect::<Vec<_>>(), vec![("5-hour", 40.0, Some(1_800_001_000)), ("Weekly", 7.5, None)]);
        assert_eq!(tc.tokens, Tokens::default(), "nothing reported is not zero");

        // Null, missing and odd fields are not reported; never zero, never a panic.
        for (limits, total, windows, tokens) in [
            ("null", "null", 0, Tokens::default()),
            (r#"{"primary":null,"secondary":null}"#, r#"{"input_tokens":-4,"output_tokens":"9","cached_input_tokens":1.5,"reasoning_output_tokens":null}"#, 0, Tokens::default()),
            (r#"{"primary":{"used_percent":"15","window_minutes":10080}}"#, r#"{"input_tokens":3}"#, 0, Tokens { input: Some(3), ..Default::default() }),
            (r#"{"primary":{"used_percent":-1,"window_minutes":10080},"secondary":{"used_percent":2}}"#, "[]", 0, Tokens::default()),
            (r#"{"primary":[1,2],"secondary":{"used_percent":2,"window_minutes":0}}"#, "7", 0, Tokens::default()),
            (r#"{"primary":{"used_percent":2,"window_minutes":120.0,"resets_at":"soon"}}"#, r#"{"output_tokens":0}"#, 1, Tokens { output: Some(0), ..Default::default() }),
        ] {
            let tc = parse_token_count(&line("null", limits, total)).unwrap();
            assert_eq!((tc.windows.len(), tc.tokens, tc.at), (windows, tokens, None), "{limits} {total}");
        }

        // Not a token_count line at all.
        let huge = format!(r#"{{"type":"event_msg","payload":{{"type":"token_count","pad":"{}"}}}}"#, "x".repeat(MAX_LINE));
        for not in ["", "garbage", "{", "[]", "null", r#"{"type":"event_msg"}"#, r#"{"type":"response_item","payload":{"type":"token_count"}}"#, r#"{"type":"event_msg","payload":{"type":"agent_message"}}"#, huge.as_str()] {
            assert_eq!(parse_token_count(not), None, "{}", &not[..not.len().min(60)]);
        }

        for (minutes, label) in [(300, "5-hour"), (10080, "Weekly"), (1440, "1-day"), (43200, "30-day"), (120, "2-hour"), (90, "90-minute")] {
            assert_eq!(window_label(minutes), label);
        }
        for (word, kept) in [("example-model", true), (" org/example.model:v1 ", true), ("", false), ("two words", false), ("a\"b", false), ("é", false)] {
            assert_eq!(model_word(word).is_some(), kept, "{word}");
        }
        assert_eq!(model_word(&"m".repeat(MODEL_MAX + 1)), None);
    }

    #[test]
    fn a_read_keeps_numbers_a_model_word_and_the_newest_limits() {
        let older = line(r#""2026-12-10T00:00:00Z""#, r#"{"primary":{"used_percent":90,"window_minutes":10080}}"#, r#"{"input_tokens":100,"output_tokens":10}"#);
        let out = format!(
            "{{\"half\":\"a conversation cut by the cap\"\n==\nm example-model\n{REAL}\n==\nm not a model word\nsome line of a conversation\n{older}\n==\nm example-model\n==\n"
        );
        let read = parse_read(&out);
        assert_eq!(
            read.conversations,
            vec![
                Conversation { model: Some("example-model".into()), tokens: Tokens { input: Some(12034), cached_input: Some(9000), output: Some(14), reasoning_output: Some(6) } },
                Conversation { model: None, tokens: Tokens { input: Some(100), output: Some(10), ..Default::default() } },
            ],
            "a conversation with no counters is not one"
        );
        let limits = read.limits.unwrap();
        assert_eq!((limits.windows[0].pct, limits.at), (15.0, crate::usage::rfc3339_to_epoch("2026-12-16T09:30:00Z")), "the newest line's, wherever it stands");

        // Garbage, and more than the cap: nothing kept from before the cut, no panic.
        assert_eq!(parse_read(""), Read::default());
        assert_eq!(parse_read("\u{0}\u{1}==x\n{{{{\nm \n"), Read::default());
        let big = format!("==\n{REAL}\n{}\n==\nm example-model\n{older}\n", "é".repeat(MAX_OUTPUT));
        let read = parse_read(&big);
        assert_eq!(read.conversations.len(), 1);
        assert_eq!(read.limits.unwrap().windows[0].pct, 90.0);
        let many = format!("==\n{older}\n").repeat(MAX_CONVERSATIONS + 5);
        assert_eq!(parse_read(&many).conversations.len(), MAX_CONVERSATIONS);
    }

    #[test]
    fn the_newest_reading_wins_across_sandboxes() {
        let at = |pct: f64, at: Option<i64>| Read { conversations: vec![], limits: Some(Limits { windows: vec![Window { minutes: 300, label: window_label(300), pct, resets_at: Some(5) }], at }) };
        let mut book = Book::default();
        assert_eq!(book.answer(), serde_json::json!({ "windows": [], "read_at": null }));
        book.apply("a", at(10.0, Some(200)));
        book.apply("b", at(99.0, Some(100)));
        book.apply("c", at(98.0, None));
        book.apply("d", Read::default());
        // A window whose reset has passed is served as read: the screen says it is stale.
        assert_eq!(book.answer(), serde_json::json!({ "windows": [{ "minutes": 300, "label": "5-hour", "pct": 10.0, "resets_at": 5 }], "read_at": 200 }));
        book.apply("b", at(20.0, Some(200)));
        assert_eq!(book.answer()["windows"][0]["pct"], 20.0);
        assert_eq!(book.conversations("a"), Some(&[][..]));
        book.forget("a");
        assert_eq!(book.conversations("a"), None);
    }

    #[test]
    fn a_cost_is_estimated_from_the_persons_prices() {
        let prices = Prices::parse("[models.\"example-model\"]\ninput = 2.0\ncached_input = 0.5\noutput = 8.0\n[models.\"example-plain\"]\ninput = 1.0\noutput = 3.0\n").unwrap();
        let t = Tokens { input: Some(1_000_000), cached_input: Some(400_000), output: Some(100_000), reasoning_output: Some(60_000) };
        // 0.6 M at 2, 0.4 M at 0.5, 0.1 M at 8; reasoning is a part of the output.
        assert_eq!(estimate(&t, &prices.models["example-model"]), Some(1.2 + 0.2 + 0.8));
        // No cached price: the input price. Cached not reported: all the input.
        assert_eq!(estimate(&t, &prices.models["example-plain"]), Some(1.0 + 0.3));
        assert_eq!(estimate(&Tokens { cached_input: None, ..t }, &prices.models["example-model"]), Some(2.0 + 0.8));
        // More cached than input (the assumption would be wrong): never below zero.
        assert_eq!(estimate(&Tokens { cached_input: Some(9_000_000), ..t }, &prices.models["example-model"]), Some(0.5 + 0.8));
        assert_eq!(estimate(&Tokens { output: None, ..t }, &prices.models["example-model"]), None);

        let conv = |model: Option<&str>| Conversation { model: model.map(String::from), tokens: t };
        let none = row(None, &prices);
        assert_eq!((none.tokens, none.cost_usd, none.unpriced.len(), none.cost_by), (None, None, 0, "sbxw"));
        // No price: the tokens, no cost, the model named.
        let r = row(Some(&[conv(Some("example-other"))]), &Prices::default());
        assert_eq!((r.tokens, r.cost_usd, r.unpriced), (Some(t), None, vec!["example-other".to_string()]));
        // A price: the exact figure.
        let r = row(Some(&[conv(Some("example-model")), conv(Some("example-model"))]), &prices);
        assert_eq!((r.cost_usd, r.unpriced.len(), r.tokens.unwrap().input), (Some(4.4), 0, Some(2_000_000)));
        // Two models, one priced; and a conversation whose model was not found.
        let r = row(Some(&[conv(Some("example-model")), conv(Some("example-other")), conv(None)]), &prices);
        assert_eq!((r.cost_usd, &r.unpriced), (Some(2.2), &vec!["example-other".to_string(), "unknown".to_string()]));
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({ "tokens": { "input": 3_000_000, "cached_input": 1_200_000, "output": 300_000, "reasoning_output": 180_000 }, "cost_usd": 2.2, "cost_by": "sbxw", "unpriced": ["example-other", "unknown"] })
        );

        // A default prices every model without an entry, the unknown one too; an entry wins.
        let flat = Prices::parse("[default]\ninput = 8.0\noutput = 8.0\n").unwrap();
        let r = row(Some(&[conv(Some("example-other")), conv(None)]), &flat);
        assert_eq!((r.cost_usd, r.unpriced.len()), (Some(2.0 * 8.8), 0));
        let both = Prices::parse("[default]\ninput = 8.0\noutput = 8.0\n[models.\"example-model\"]\ninput = 2.0\ncached_input = 0.5\noutput = 8.0\n").unwrap();
        let r = row(Some(&[conv(Some("example-model")), conv(Some("example-other"))]), &both);
        assert_eq!((r.cost_usd, r.unpriced.len()), (Some(2.2 + 8.8), 0));

        assert_eq!(Prices::parse("").unwrap(), Prices::default());
        for bad in ["[models.x]\ninput = 1.0\n", "[models.x]\ninput = -1.0\noutput = 1.0\n", "[models.x]\ninput = 1.0\noutput = 1.0\nextra = 2\n", "models = 3", "[[[", "[default]\ninput = 1.0\noutput = -2.0\n"] {
            assert!(Prices::parse(bad).is_err(), "{bad}");
        }
    }

    /// The command against real files: it prints the model word and the
    /// last token_count line of each conversation, and no other line.
    #[cfg(unix)]
    #[test]
    fn the_read_prints_only_the_two_kinds_of_line() {
        let script = read_script();
        let greps: Vec<&str> = script.lines().filter(|l| l.contains("grep")).collect();
        assert_eq!(greps.len(), 2, "{script}");
        assert!(greps[0].contains("turn_context") && greps[0].contains("sed -n") && greps[1].contains("token_count"), "{script}");
        for word in script.split(|c: char| !c.is_ascii_alphanumeric() && c != '.') {
            assert!(!["cat", "auth.json", "config.toml", "jq", "python", "python3", "head", "awk", "find", "ls"].contains(&word), "{word}: {script}");
        }

        let home = tempfile::tempdir().unwrap();
        let day = home.path().join(".codex/sessions/2026/12/16");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(home.path().join(".codex/auth.json"), "SECRET-TOKEN").unwrap();
        let secret = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"SECRET words about \"type\":\"token_count\" and \"model\":\"x\""}]}}"#;
        let context = |model: &str| format!(r#"{{"type":"turn_context","payload":{{"cwd":"/SECRET/dir","model":"{model}","effort":"high","user_instructions":"SECRET"}}}}"#);
        let old = line("1", "null", r#"{"input_tokens":1,"output_tokens":1}"#);
        std::fs::write(day.join("rollout-2026-12-16T09-00-00-aaaa.jsonl"), format!("{secret}\n{}\n{old}\n{}\n{secret}\n{REAL}\n{secret}\n", context("example-old"), context("example-model"))).unwrap();
        std::fs::write(day.join("rollout-2026-12-16T10-00-00-bbbb.jsonl"), format!("{secret}\n{}\n", context("bad model"))).unwrap();
        let run = |home: &std::path::Path| {
            let out = std::process::Command::new("sh").args(["-c", &script]).env("HOME", home).env_remove("CODEX_HOME").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        };
        let out = run(home.path());
        assert_eq!(out, format!("==\nm example-model\n{REAL}\n==\n"));
        assert!(!out.contains("SECRET"));
        let read = parse_read(&out);
        assert_eq!(read.conversations.len(), 1);
        assert_eq!(read.conversations[0].model.as_deref(), Some("example-model"));

        // More conversations than the cap: the newest ones only.
        for i in 0..MAX_CONVERSATIONS + 3 {
            std::fs::write(day.join(format!("rollout-2026-12-16T11-{i:04}-cccc.jsonl")), format!("{}\n", line("1", "null", &format!(r#"{{"input_tokens":{i},"output_tokens":1}}"#)))).unwrap();
        }
        let read = parse_read(&run(home.path()));
        assert_eq!(read.conversations.len(), MAX_CONVERSATIONS);
        assert_eq!(read.conversations[0].tokens.input, Some(3));

        // No Codex files at all: nothing printed, no failure.
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(run(empty.path()), "");
    }
}
