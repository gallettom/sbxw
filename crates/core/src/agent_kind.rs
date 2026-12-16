//! Which agent a sandbox runs: Claude Code, or OpenAI's Codex CLI.
//!
//! One closed list, in the style of the account kinds ([`crate::accounts`])
//! and of [`crate::Effort`]. What differs between the agents is answered
//! here, as a function of the kind, so that no screen, route or command line
//! compares the word `claude` with a string of its own:
//!
//! * the agent named to `sbx create`, which `sbx ls` gives back
//!   ([`AgentKind::sbx_agent`], [`AgentKind::from_sbx`]);
//! * the name a person reads ([`AgentKind::label`]);
//! * whose models it runs ([`AgentKind::provider`]);
//! * which of sbx's secret services holds its sign-in
//!   ([`AgentKind::secret_service`]);
//! * which of sbxw's features it has ([`AgentKind::supports`], [`Feature`]).
//!
//! Adding an agent is one variant and its answers: every `match` here names
//! each kind, so the compiler asks for them.
//!
//! **Two words that are equal today.** [`AgentKind::as_str`] is sbxw's own
//! word: the `agent` key of `sbxw.toml`, the `agent` field of a create
//! request, and what sbxw stores. [`AgentKind::sbx_agent`] is sbx's. Both are
//! `claude` and `codex`; they are kept apart so that sbx renaming an agent
//! would not change what sbxw has written.
//!
//! **Never guessed.** A word outside the list is refused when it comes from a
//! person or a request ([`AgentKind::parse`], and serde through it), in a
//! sentence that names the words. From sbx it is no kind at all
//! ([`AgentKind::from_sbx`] is `None`): sbx 0.55.0 names eight more agents
//! (`copilot`, `shell`, ...) a sandbox can be made with outside sbxw.
//!
//! **No model here.** Which models an agent runs is configuration.

use crate::accounts::Provider;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The agent of a sandbox. Claude Code is the default, and what every
/// sandbox made before this list existed runs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum AgentKind {
    /// Anthropic's Claude Code.
    #[default]
    Claude,
    /// OpenAI's Codex CLI.
    Codex,
}

impl AgentKind {
    /// Every kind, the default first.
    pub const ALL: [AgentKind; 2] = [AgentKind::Claude, AgentKind::Codex];

    /// sbxw's word for it: `agent` in `sbxw.toml` and in a create request,
    /// and what sbxw stores. Lower case.
    pub fn as_str(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
        }
    }

    /// One of [`AgentKind::ALL`], spelled exactly as `as_str` spells it. Any
    /// other text, a different case or a space included, is refused: the
    /// error is the sentence to show.
    pub fn parse(raw: &str) -> Result<Self, UnknownAgent> {
        Self::ALL.into_iter().find(|k| k.as_str() == raw).ok_or_else(|| UnknownAgent::new(raw))
    }

    /// The words as a person reads them: `claude, codex`.
    pub fn words() -> String {
        Self::ALL.map(AgentKind::as_str).join(", ")
    }

    /// Claude Code: what a file or a record that names no agent means, so
    /// neither writes the key for it (`skip_serializing_if`).
    pub fn is_default(&self) -> bool {
        *self == AgentKind::default()
    }

    /// The agent as sbx names it: the first argument of `sbx create`, and
    /// the `agent` of a row of `sbx ls`.
    pub fn sbx_agent(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
        }
    }

    /// The kind of a sandbox whose `sbx ls` row says `agent`, exactly as sbx
    /// spells it. `None` for an agent sbxw does not run (`copilot`, `shell`)
    /// and for an empty answer: never the default, never the nearest word.
    pub fn from_sbx(agent: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.sbx_agent() == agent)
    }

    /// The agent's name on screen.
    pub fn label(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude Code",
            AgentKind::Codex => "Codex",
        }
    }

    /// Whose models it runs.
    pub fn provider(self) -> Provider {
        match self {
            AgentKind::Claude => Provider::Anthropic,
            AgentKind::Codex => Provider::Openai,
        }
    }

    /// The service of `sbx secret` that holds its sign-in (`sbx secret set
    /// <service>`): sbx keeps it on the host and its proxy puts it into the
    /// agent's requests.
    pub fn secret_service(self) -> &'static str {
        match self {
            AgentKind::Claude => "anthropic",
            AgentKind::Codex => "openai",
        }
    }

    /// Whether a sandbox of this kind has `feature`. Claude Code has every
    /// one. Codex has none for now: none was built or checked for it. Each
    /// kind names every feature, so a new one is decided for both.
    pub fn supports(self, feature: Feature) -> bool {
        match self {
            AgentKind::Claude => match feature {
                Feature::RemoteControl | Feature::Chrome | Feature::Threads | Feature::Lead | Feature::ApiKey | Feature::ClaudeTooling | Feature::Template => true,
            },
            AgentKind::Codex => match feature {
                Feature::RemoteControl | Feature::Chrome | Feature::Threads | Feature::Lead | Feature::ApiKey | Feature::ClaudeTooling | Feature::Template => false,
            },
        }
    }
}

/// Why a sandbox whose agent is `kind` does not get `feature`, as the one
/// sentence a person reads, or `None` when it has it. `kind` is `None` for an
/// agent sbxw does not run ([`AgentKind::from_sbx`]): it has none of them.
///
/// The words of every refusal are here, beside [`AgentKind::supports`]: a
/// route, a screen or a command line asks, and never writes its own.
pub fn refusal(kind: Option<AgentKind>, feature: Feature) -> Option<String> {
    match kind {
        Some(k) if k.supports(feature) => None,
        Some(k) => Some(k.without(feature).to_string()),
        None => Some(format!("{} needs an agent sbxw runs ({})", feature.label(), AgentKind::words())),
    }
}

impl AgentKind {
    /// [`refusal`] for this kind.
    pub fn refusal(self, feature: Feature) -> Option<String> {
        refusal(Some(self), feature)
    }

    /// The sentence for a feature this kind lacks. Each kind names every
    /// feature, so a new one gets its words for both.
    fn without(self, feature: Feature) -> &'static str {
        match self {
            // Claude Code has every feature: said only if `supports` changes.
            AgentKind::Claude => match feature {
                Feature::RemoteControl | Feature::Chrome | Feature::Threads | Feature::Lead | Feature::ApiKey | Feature::ClaudeTooling | Feature::Template => "Not available with Claude Code",
            },
            AgentKind::Codex => match feature {
                Feature::RemoteControl => "Remote Control is a Claude Code feature",
                Feature::Chrome => "Claude in Chrome is a Claude Code feature",
                Feature::Threads => "Threads of a Codex sandbox are not built yet",
                Feature::Lead => "Team mode of a Codex sandbox is not built yet",
                Feature::ApiKey => "An API key given at creation is Anthropic's, for Claude Code: a Codex sandbox takes none",
                Feature::ClaudeTooling => "Claude Code's settings, hooks and status line are not written into a Codex sandbox",
                Feature::Template => "A template is a snapshot of a Claude Code sandbox: a Codex sandbox starts from sbx's image",
            },
        }
    }
}

impl fmt::Display for AgentKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for AgentKind {
    type Err = UnknownAgent;

    fn from_str(raw: &str) -> Result<Self, UnknownAgent> {
        AgentKind::parse(raw)
    }
}

impl Serialize for AgentKind {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// Through [`AgentKind::parse`]: a config or a request with another word is
/// refused with its sentence.
impl<'de> Deserialize<'de> for AgentKind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        AgentKind::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// How much of a refused word [`UnknownAgent`] quotes, in characters: it may
/// come from a request.
const SHOWN_MAX: usize = 40;

/// A word that is no agent of the list, as the sentence to show: the word,
/// quoted and cut to 40 characters, then the words sbxw takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownAgent(String);

impl UnknownAgent {
    fn new(raw: &str) -> Self {
        let mut shown: String = raw.chars().take(SHOWN_MAX).collect();
        if raw.chars().nth(SHOWN_MAX).is_some() {
            shown.push('…');
        }
        // `{:?}` quotes it and escapes a control character.
        Self(format!("{shown:?} is not an agent sbxw runs: expected one of {}", AgentKind::words()))
    }
}

impl fmt::Display for UnknownAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UnknownAgent {}

/// What sbxw offers around an agent and not every agent has. A closed list:
/// a screen or a route asks [`AgentKind::supports`], and never compares the
/// kind itself.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Feature {
    /// Remote Control: the session driven from claude.ai/code or the Claude
    /// app ([`crate::remote`]).
    RemoteControl,
    /// Claude in Chrome: the agent working with tabs of the host's browser
    /// ([`crate::chrome`]).
    Chrome,
    /// Threads: more sessions of the agent in the sandbox, each in its own
    /// git worktree.
    Threads,
    /// Leading a team: the session that splits a piece of work into a plan's
    /// threads (`/lead`).
    Lead,
    /// An API key given at creation, which sbxw stores as the secret of the
    /// agent's sign-in service.
    ApiKey,
    /// The tooling batch that writes Claude Code's own files: its settings,
    /// its hooks and its status line ([`crate::tooling`]).
    ClaudeTooling,
    /// A starting template: the snapshot of a sandbox a new one is created
    /// from, and its rebuild ([`crate::templates`]).
    Template,
}

impl Feature {
    /// Every feature, in the order above.
    pub const ALL: [Feature; 7] =
        [Feature::RemoteControl, Feature::Chrome, Feature::Threads, Feature::Lead, Feature::ApiKey, Feature::ClaudeTooling, Feature::Template];

    /// The feature's word, for a listing sent to a screen. Snake case.
    pub fn as_str(self) -> &'static str {
        match self {
            Feature::RemoteControl => "remote_control",
            Feature::Chrome => "chrome",
            Feature::Threads => "threads",
            Feature::Lead => "lead",
            Feature::ApiKey => "api_key",
            Feature::ClaudeTooling => "claude_tooling",
            Feature::Template => "template",
        }
    }
}

impl Feature {
    /// The feature's name in a sentence.
    pub fn label(self) -> &'static str {
        match self {
            Feature::RemoteControl => "Remote Control",
            Feature::Chrome => "Claude in Chrome",
            Feature::Threads => "A thread",
            Feature::Lead => "Team mode",
            Feature::ApiKey => "An API key given at creation",
            Feature::ClaudeTooling => "Claude Code's tooling",
            Feature::Template => "A template",
        }
    }
}

impl fmt::Display for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Feature {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rule (the Codex plan, S1): the agent is a closed list. Its words are
    /// fixed, since they are in people's `sbxw.toml`, in requests and on
    /// sbx's command line; a word outside it is refused in a sentence that
    /// names them; an agent sbx has and sbxw does not run is never taken for
    /// one of them; and what differs between the kinds is answered here.
    #[test]
    fn an_agent_is_one_of_a_closed_list_and_answers_for_itself() {
        crate::cases::all(&[
            ("the_words_are_claude_and_codex_both_ways", &|| {
                assert_eq!(AgentKind::ALL.map(AgentKind::as_str), ["claude", "codex"], "sbxw's words, as a file and a request spell them");
                assert_eq!(AgentKind::ALL.map(AgentKind::sbx_agent), ["claude", "codex"], "sbx's words, as `sbx create` takes them");
                assert_eq!(AgentKind::words(), "claude, codex");
                for k in AgentKind::ALL {
                    assert_eq!(AgentKind::parse(k.as_str()), Ok(k), "{k}");
                    assert_eq!(k.as_str().parse::<AgentKind>(), Ok(k), "{k}: FromStr");
                    assert_eq!(AgentKind::from_sbx(k.sbx_agent()), Some(k), "{k}: back from sbx ls");
                    assert_eq!(k.to_string(), k.as_str());
                    let json = serde_json::to_string(&k).unwrap();
                    assert_eq!(json, format!("\"{}\"", k.as_str()), "written as its word");
                    assert_eq!(serde_json::from_str::<AgentKind>(&json).unwrap(), k, "and read back");
                }
                assert_eq!(AgentKind::default(), AgentKind::Claude, "Claude Code unless asked");
                assert!(AgentKind::Claude.is_default() && !AgentKind::Codex.is_default());
            }),
            ("a_word_outside_the_list_is_refused_in_a_sentence_naming_the_words", &|| {
                let said = AgentKind::parse("gemini").unwrap_err().to_string();
                assert_eq!(said, "\"gemini\" is not an agent sbxw runs: expected one of claude, codex");
                for bad in ["", "Claude", "CODEX", " codex", "codex ", "claude code", "copilot", "claude,codex", "--kit"] {
                    let e = AgentKind::parse(bad).expect_err(&format!("{bad:?} is refused")).to_string();
                    assert!(e.ends_with("expected one of claude, codex"), "{bad:?}: {e}");
                }
                // serde reads through the same door: a config and a request
                // are refused with the same sentence.
                let e = serde_json::from_str::<AgentKind>("\"gemini\"").unwrap_err().to_string();
                assert!(e.contains(&said), "a request: {e}");
                let e = toml::from_str::<std::collections::BTreeMap<String, AgentKind>>("agent = \"gemini\"").unwrap_err().to_string();
                assert!(e.contains(&said), "a config: {e}");
                for not_a_word in ["1", "null", "true", "[\"codex\"]", "{\"agent\":\"codex\"}"] {
                    assert!(serde_json::from_str::<AgentKind>(not_a_word).is_err(), "{not_a_word}");
                }
                // A long value is quoted in part, a control character escaped:
                // the sentence stays one line of a sensible length.
                let e = AgentKind::parse(&"x".repeat(5000)).unwrap_err().to_string();
                assert!(e.chars().count() < 120 && e.contains('…') && e.ends_with("claude, codex"), "{e}");
                let e = AgentKind::parse("a\nb\u{1b}[31m").unwrap_err().to_string();
                assert!(!e.contains('\n') && !e.contains('\u{1b}'), "{e:?}");
            }),
            ("an_agent_sbx_has_and_sbxw_does_not_run_is_no_kind", &|| {
                // The eight other agents sbx 0.55.0 names, an empty answer,
                // and words close to ours: none is guessed.
                for other in [
                    "copilot", "cursor", "devin", "docker-agent", "droid", "kiro", "opencode", "shell",
                    "", "Claude", "CODEX", " codex", "codex\n", "claude-code", "docker.io/sbx/codex:latest",
                ] {
                    assert_eq!(AgentKind::from_sbx(other), None, "{other:?}");
                }
            }),
            ("each_kind_answers_for_itself", &|| {
                let table = [
                    (AgentKind::Claude, "Claude Code", Provider::Anthropic, "anthropic"),
                    (AgentKind::Codex, "Codex", Provider::Openai, "openai"),
                ];
                assert_eq!(table.map(|row| row.0), AgentKind::ALL, "a row per kind");
                for (kind, label, provider, service) in table {
                    assert_eq!((kind.label(), kind.provider(), kind.secret_service()), (label, provider, service), "{kind}");
                }
            }),
            ("claude_code_has_every_feature_and_codex_none_yet", &|| {
                assert_eq!(Feature::ALL.map(Feature::as_str), ["remote_control", "chrome", "threads", "lead", "api_key", "claude_tooling", "template"]);
                for f in Feature::ALL {
                    assert!(AgentKind::Claude.supports(f), "Claude Code has {f}");
                    assert!(!AgentKind::Codex.supports(f), "Codex has no {f} yet");
                    assert_eq!(serde_json::to_string(&f).unwrap(), format!("\"{f}\""), "written as its word");
                }
            }),
            ("a_feature_a_kind_lacks_is_refused_in_one_sentence_kept_here", &|| {
                let codex = [
                    (Feature::RemoteControl, "Remote Control is a Claude Code feature"),
                    (Feature::Chrome, "Claude in Chrome is a Claude Code feature"),
                    (Feature::Threads, "Threads of a Codex sandbox are not built yet"),
                    (Feature::Lead, "Team mode of a Codex sandbox is not built yet"),
                    (Feature::ApiKey, "An API key given at creation is Anthropic's, for Claude Code: a Codex sandbox takes none"),
                    (Feature::ClaudeTooling, "Claude Code's settings, hooks and status line are not written into a Codex sandbox"),
                    (Feature::Template, "A template is a snapshot of a Claude Code sandbox: a Codex sandbox starts from sbx's image"),
                ];
                assert_eq!(codex.map(|row| row.0), Feature::ALL, "a sentence per feature");
                for (f, said) in codex {
                    assert_eq!(AgentKind::Claude.refusal(f), None, "Claude Code has {f}: nothing to say");
                    assert_eq!(AgentKind::Codex.refusal(f).as_deref(), Some(said), "{f}");
                    assert_eq!(refusal(Some(AgentKind::Codex), f).as_deref(), Some(said), "{f}: the same from the free function");
                    // An agent sbxw does not run has no feature, and is never
                    // answered for as Claude Code.
                    let none = refusal(None, f).expect("refused");
                    assert!(none.starts_with(f.label()) && none.ends_with("needs an agent sbxw runs (claude, codex)"), "{f}: {none}");
                    assert!(!none.contains('\n') && !said.contains('\n') && !said.ends_with('.'), "one sentence, no full stop: {said}");
                }
            }),
        ]);
    }
}
