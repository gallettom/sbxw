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
//!   ([`AgentKind::secret_service`]), and the words for what sbx's list
//!   shows of it ([`AgentKind::sign_in_words`], [`SignIn`]);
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

    /// The command a person runs on the machine that runs sbx to sign this
    /// agent in for every sandbox, or `None` when sbxw names none. Codex:
    /// sbx's own command, read in its help with sbx 0.55.0 ("Start OpenAI
    /// OAuth flow and store global OAuth tokens"). Claude Code: none, its
    /// sign-in paths are documented elsewhere. sbxw only shows the command:
    /// it never runs it.
    pub fn sign_in_command(self) -> Option<&'static str> {
        match self {
            AgentKind::Claude => None,
            AgentKind::Codex => Some("sbx secret set openai --oauth"),
        }
    }

    /// The sentence of this agent's row for what sbx's list of secrets
    /// shows, with the command to show beside it, if any. Only what the list
    /// says: an entry of the agent's service for every sandbox, none, or a
    /// list that could not be read. Never "an OAuth sign-in": sbx's type word
    /// is the same for a key. The command is given only where there is no
    /// entry and the kind has one.
    pub fn sign_in_words(self, state: SignIn) -> (String, Option<&'static str>) {
        let provider = self.provider().label();
        match (state, self.sign_in_command()) {
            (SignIn::Present, _) => (format!("sbx holds an {provider} entry for every sandbox"), None),
            (SignIn::Absent, Some(command)) => ("Not signed in for every sandbox: run this command in a terminal on this Mac".to_string(), Some(command)),
            (SignIn::Absent, None) => (format!("sbx lists no {provider} entry that covers every sandbox"), None),
            (SignIn::Unknown, _) => (format!("sbx's list of secrets could not be read: whether it holds an {provider} entry for every sandbox is not known"), None),
        }
    }

    /// What to say when a sandbox `name` was just created with this agent
    /// while sbx lists no entry of its service for every sandbox, or `None`
    /// when the kind names no command. `host` is the remote host whose sbx
    /// created it, `None` for this machine. That a sandbox created before
    /// the sign-in must be recreated is not verified, so it is said as an
    /// "if".
    pub fn logged_out_warning(self, name: &str, host: Option<&str>) -> Option<String> {
        let command = self.sign_in_command()?;
        let place = match host {
            Some(h) => format!("on host '{h}'"),
            None => "on this Mac".to_string(),
        };
        Some(format!(
            "'{name}' starts logged out: sbx holds no {} entry for every sandbox. Run `{command}` in a terminal {place}; \
             if a sandbox created before signing in stays logged out, recreate it",
            self.provider().label()
        ))
    }

    /// Whether this kind's sessions are told to sbxw by a program sbxw
    /// installs and keeps running in the sandbox, which follows the agent's
    /// session files and reports its turns (Codex). Claude Code's are told
    /// by its own hooks, which report everything.
    pub fn reports_by_program(self) -> bool {
        match self {
            AgentKind::Claude => false,
            AgentKind::Codex => true,
        }
    }

    /// Whether a sandbox of this kind has `feature`. Claude Code has every
    /// one. Codex has one: the person's own words typed from a composer
    /// (`session_input`); no other was built or checked for it. Each kind
    /// names every feature, so a new one is decided for both.
    pub fn supports(self, feature: Feature) -> bool {
        match self {
            AgentKind::Claude => match feature {
                Feature::RemoteControl | Feature::Chrome | Feature::Threads | Feature::Lead | Feature::ApiKey | Feature::ClaudeTooling | Feature::Template | Feature::SessionInput | Feature::SessionFiles | Feature::SessionCommands => true,
            },
            AgentKind::Codex => match feature {
                Feature::SessionInput => true,
                Feature::RemoteControl | Feature::Chrome | Feature::Threads | Feature::Lead | Feature::ApiKey | Feature::ClaudeTooling | Feature::Template | Feature::SessionFiles | Feature::SessionCommands => false,
            },
        }
    }

    /// Whether sbxw types lines of its own into this kind's agent pane: the
    /// fixed line that says messages wait (team notes, relay and canvas
    /// notices), a command (`/lead`, Remote Control's, a skill, `/model`),
    /// a canvas prompt, an answer's keystrokes. Claude Code: yes. Codex: no,
    /// none was checked against its terminal; only the person's own words
    /// are typed there ([`Feature::SessionInput`]). Not a feature word: no
    /// screen lists it.
    pub fn takes_sbxw_lines(self) -> bool {
        match self {
            AgentKind::Claude => true,
            AgentKind::Codex => false,
        }
    }

    /// The sentence for a line of sbxw's own refused by
    /// [`Self::takes_sbxw_lines`], or `None` when the kind takes them.
    pub fn sbxw_lines_refusal(self) -> Option<&'static str> {
        match self {
            AgentKind::Claude => None,
            AgentKind::Codex => Some("sbxw types into a Codex session only the words you send from a composer, once its terminal runs"),
        }
    }

    /// Whether this kind's sessions tell sbxw a question to answer. Claude
    /// Code's hooks do. Codex's program reports turns only.
    pub fn reports_questions(self) -> bool {
        match self {
            AgentKind::Claude => true,
            AgentKind::Codex => false,
        }
    }

    /// The sentence for an answer refused by [`Self::reports_questions`],
    /// or `None` when the kind reports its questions.
    pub fn no_question_refusal(self) -> Option<&'static str> {
        match self {
            AgentKind::Claude => None,
            AgentKind::Codex => Some("A Codex session reports no question to answer"),
        }
    }

    /// Whether the phone (remote access) types into this kind's sessions.
    /// Codex: no, it stays read only there.
    pub fn takes_phone_input(self) -> bool {
        match self {
            AgentKind::Claude => true,
            AgentKind::Codex => false,
        }
    }

    /// The sentence for a phone's message refused by
    /// [`Self::takes_phone_input`], or `None` when the kind takes it.
    pub fn phone_input_refusal(self) -> Option<&'static str> {
        match self {
            AgentKind::Claude => None,
            AgentKind::Codex => Some("Typing into a Codex session from the phone is not built yet"),
        }
    }
}

/// What sbx's list of secrets shows for an agent's service
/// ([`AgentKind::secret_service`]): a closed list, sent to a screen as its
/// word.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SignIn {
    /// A global entry of the service: it applies to every sandbox.
    Present,
    /// The list was read and has none. An entry scoped to one sandbox is
    /// not one.
    Absent,
    /// The list could not be read.
    Unknown,
}

impl SignIn {
    /// From "is there a global entry", `None` when no list was read.
    pub fn from_listed(global: Option<bool>) -> Self {
        match global {
            Some(true) => SignIn::Present,
            Some(false) => SignIn::Absent,
            None => SignIn::Unknown,
        }
    }

    /// The state's word, for a listing sent to a screen.
    pub fn as_str(self) -> &'static str {
        match self {
            SignIn::Present => "present",
            SignIn::Absent => "absent",
            SignIn::Unknown => "unknown",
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
                Feature::RemoteControl | Feature::Chrome | Feature::Threads | Feature::Lead | Feature::ApiKey | Feature::ClaudeTooling | Feature::Template | Feature::SessionInput | Feature::SessionFiles | Feature::SessionCommands => "Not available with Claude Code",
            },
            AgentKind::Codex => match feature {
                Feature::RemoteControl => "Remote Control is a Claude Code feature",
                Feature::Chrome => "Claude in Chrome is a Claude Code feature",
                Feature::Threads => "Threads of a Codex sandbox are not built yet",
                Feature::Lead => "Team mode of a Codex sandbox is not built yet",
                Feature::ApiKey => "An API key given at creation is Anthropic's, for Claude Code: a Codex sandbox takes none",
                Feature::ClaudeTooling => "Claude Code's settings, hooks and status line are not written into a Codex sandbox",
                Feature::Template => "A template is a snapshot of a Claude Code sandbox: a Codex sandbox starts from sbx's image",
                // Codex has it: said only if `supports` changes.
                Feature::SessionInput => "Not available with Codex",
                Feature::SessionFiles => "Attaching files to a Codex message from sbxw is not built yet",
                Feature::SessionCommands => "sbxw's skills and commands are not installed for Codex",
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
    /// The person's own words typed into a running session from a composer
    /// (the Sessions view, the chat dock): text only. Not the lines sbxw
    /// types itself ([`AgentKind::takes_sbxw_lines`]), not an answer to a
    /// question, not the phone. The terminal pane is not it: a person types
    /// there whatever the agent.
    SessionInput,
    /// Files attached to a message typed from a composer: uploaded into the
    /// sandbox, then named in the message by a fixed block
    /// ([`crate::uploads::ATTACH_HEADER`]).
    SessionFiles,
    /// Skills and slash commands offered in a composer's message (its "/"
    /// list): sbxw installs none for an agent that lacks it.
    SessionCommands,
}

impl Feature {
    /// Every feature, in the order above.
    pub const ALL: [Feature; 10] = [
        Feature::RemoteControl,
        Feature::Chrome,
        Feature::Threads,
        Feature::Lead,
        Feature::ApiKey,
        Feature::ClaudeTooling,
        Feature::Template,
        Feature::SessionInput,
        Feature::SessionFiles,
        Feature::SessionCommands,
    ];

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
            Feature::SessionInput => "session_input",
            Feature::SessionFiles => "session_files",
            Feature::SessionCommands => "session_commands",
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
            Feature::SessionInput => "Typing into a session",
            Feature::SessionFiles => "Attaching files to a message",
            Feature::SessionCommands => "Skills and commands in a message",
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
                // Whose sessions a program of sbxw's reports: Codex's only.
                assert_eq!(AgentKind::ALL.map(AgentKind::reports_by_program), [false, true]);
            }),
            ("each_kind_says_what_sbx_s_list_shows_for_its_sign_in", &|| {
                // The Codex plan, S2. The words are fixed: two screens draw them.
                assert_eq!((AgentKind::Claude.sign_in_command(), AgentKind::Codex.sign_in_command()), (None, Some("sbx secret set openai --oauth")));
                assert_eq!([Some(true), Some(false), None].map(SignIn::from_listed).map(SignIn::as_str), ["present", "absent", "unknown"]);
                let unread = |p: &str| format!("sbx's list of secrets could not be read: whether it holds an {p} entry for every sandbox is not known");
                let table = [
                    (AgentKind::Claude, SignIn::Present, "sbx holds an Anthropic entry for every sandbox".to_string(), None),
                    (AgentKind::Claude, SignIn::Absent, "sbx lists no Anthropic entry that covers every sandbox".to_string(), None),
                    (AgentKind::Claude, SignIn::Unknown, unread("Anthropic"), None),
                    (AgentKind::Codex, SignIn::Present, "sbx holds an OpenAI entry for every sandbox".to_string(), None),
                    (AgentKind::Codex, SignIn::Absent, "Not signed in for every sandbox: run this command in a terminal on this Mac".to_string(), Some("sbx secret set openai --oauth")),
                    (AgentKind::Codex, SignIn::Unknown, unread("OpenAI"), None),
                ];
                for (kind, state, line, command) in table {
                    let (said, cmd) = kind.sign_in_words(state);
                    assert_eq!((said.as_str(), cmd), (line.as_str(), command), "{kind} {state:?}");
                    assert!(!said.contains('\n') && !said.ends_with('.') && !said.contains('\u{2014}'), "one sentence, no full stop: {said}");
                    // The type word does not say what the entry is: never
                    // called an OAuth sign-in, and never "signed in".
                    assert!(!said.to_lowercase().contains("oauth") && !said.contains("Signed in"), "{said}");
                }
                // A sandbox created while there is no entry: said for the
                // kind that names a command, on the machine whose sbx it is.
                assert_eq!(AgentKind::Claude.logged_out_warning("cl", None), None, "Claude Code names no command: nothing said");
                assert_eq!(
                    AgentKind::Codex.logged_out_warning("cx", None).as_deref(),
                    Some(
                        "'cx' starts logged out: sbx holds no OpenAI entry for every sandbox. Run `sbx secret set openai --oauth` in a terminal on this Mac; \
                         if a sandbox created before signing in stays logged out, recreate it"
                    )
                );
                let remote = AgentKind::Codex.logged_out_warning("cx", Some("box")).unwrap();
                assert!(remote.contains("in a terminal on host 'box';") && !remote.contains("this Mac"), "{remote}");
            }),
            ("claude_code_has_every_feature_and_codex_the_person_s_words_only", &|| {
                assert_eq!(Feature::ALL.map(Feature::as_str), ["remote_control", "chrome", "threads", "lead", "api_key", "claude_tooling", "template", "session_input", "session_files", "session_commands"]);
                for f in Feature::ALL {
                    assert!(AgentKind::Claude.supports(f), "Claude Code has {f}");
                    assert_eq!(AgentKind::Codex.supports(f), f == Feature::SessionInput, "Codex: {f}");
                    assert_eq!(serde_json::to_string(&f).unwrap(), format!("\"{f}\""), "written as its word");
                }
                assert_eq!((Feature::SessionInput.label(), Feature::SessionFiles.label(), Feature::SessionCommands.label()), ("Typing into a session", "Attaching files to a message", "Skills and commands in a message"));
                // What stays closed for Codex whatever `session_input` says:
                // sbxw's own lines, an answer, the phone. Each with its
                // sentence, kept here; Claude Code has none to say.
                assert_eq!(AgentKind::ALL.map(AgentKind::takes_sbxw_lines), [true, false]);
                assert_eq!(AgentKind::ALL.map(AgentKind::reports_questions), [true, false]);
                assert_eq!(AgentKind::ALL.map(AgentKind::takes_phone_input), [true, false]);
                assert_eq!(
                    AgentKind::ALL.map(|k| (k.sbxw_lines_refusal(), k.no_question_refusal(), k.phone_input_refusal())),
                    [
                        (None, None, None),
                        (
                            Some("sbxw types into a Codex session only the words you send from a composer, once its terminal runs"),
                            Some("A Codex session reports no question to answer"),
                            Some("Typing into a Codex session from the phone is not built yet"),
                        ),
                    ]
                );
            }),
            ("a_feature_a_kind_lacks_is_refused_in_one_sentence_kept_here", &|| {
                let codex = [
                    (Feature::RemoteControl, Some("Remote Control is a Claude Code feature")),
                    (Feature::Chrome, Some("Claude in Chrome is a Claude Code feature")),
                    (Feature::Threads, Some("Threads of a Codex sandbox are not built yet")),
                    (Feature::Lead, Some("Team mode of a Codex sandbox is not built yet")),
                    (Feature::ApiKey, Some("An API key given at creation is Anthropic's, for Claude Code: a Codex sandbox takes none")),
                    (Feature::ClaudeTooling, Some("Claude Code's settings, hooks and status line are not written into a Codex sandbox")),
                    (Feature::Template, Some("A template is a snapshot of a Claude Code sandbox: a Codex sandbox starts from sbx's image")),
                    (Feature::SessionInput, None),
                    (Feature::SessionFiles, Some("Attaching files to a Codex message from sbxw is not built yet")),
                    (Feature::SessionCommands, Some("sbxw's skills and commands are not installed for Codex")),
                ];
                assert_eq!(codex.map(|row| row.0), Feature::ALL, "a sentence per feature");
                for (f, said) in codex {
                    assert_eq!(AgentKind::Claude.refusal(f), None, "Claude Code has {f}: nothing to say");
                    assert_eq!(AgentKind::Codex.refusal(f).as_deref(), said, "{f}");
                    assert_eq!(refusal(Some(AgentKind::Codex), f).as_deref(), said, "{f}: the same from the free function");
                    let said = said.unwrap_or("");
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
