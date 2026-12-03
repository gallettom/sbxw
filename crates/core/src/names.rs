//! Names that reach shell commands, file names, hostnames and git refs.
//!
//! Each is a newtype validated once, where it enters sbxw (CLI argument, HTTP
//! path, WebSocket query, lead's plan). Downstream code takes the type, so no
//! `&str` is re-checked.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

/// sbx's limit, a DNS label's: the name becomes `<name>.sbx` and `/etc/hosts`
/// aliases.
pub const MAX_SANDBOX_NAME_LEN: usize = 63;

/// Shared by the CLI and web UI so both phrase the rule identically.
pub const INVALID_SANDBOX_NAME: &str =
    "name must be 1–63 letters, digits and hyphens, and must not end with a hyphen";

/// A thread name becomes a directory and a branch (`sbxw/<name>`) and is shown
/// in a pane bar.
pub const MAX_THREAD_NAME_LEN: usize = 40;

pub const INVALID_THREAD_NAME: &str =
    "a thread name is 1–40 lower-case letters, digits and inner hyphens";

/// sbx's rule, narrowed to what is unambiguous everywhere a name travels:
/// letters, digits, hyphens; at most 63; no trailing hyphen. No period at all
/// (sbx forbids a trailing one) and no underscore, so `__host__` names the
/// monitor pane without colliding with a sandbox.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct SandboxName(String);

impl SandboxName {
    pub fn parse(raw: &str) -> Result<Self, NameError> {
        let raw = raw.trim();
        if is_valid_sandbox_name(raw) {
            Ok(Self(raw.to_string()))
        } else {
            Err(NameError(INVALID_SANDBOX_NAME))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for SandboxName {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        SandboxName::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// Lower-case only: branches `Fix` and `fix` share one directory on a
/// case-insensitive Mac.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct ThreadName(String);

impl ThreadName {
    pub fn parse(raw: &str) -> Result<Self, NameError> {
        let raw = raw.trim();
        if is_valid_thread_name(raw) {
            Ok(Self(raw.to_string()))
        } else {
            Err(NameError(INVALID_THREAD_NAME))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn branch(&self) -> String {
        format!("sbxw/{}", self.0)
    }
}

impl<'de> Deserialize<'de> for ThreadName {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        ThreadName::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// A model id as `claude --model` takes it: `^[a-z0-9][a-z0-9.\-]{0,63}$`.
/// It reaches a sandbox command line, so nothing in it may read as a flag.
#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct ModelId(String);

impl ModelId {
    pub fn parse(raw: &str) -> Result<Self, NameError> {
        let raw = raw.trim();
        if is_valid_model_id(raw) {
            Ok(Self(raw.to_string()))
        } else {
            Err(NameError("not a model id"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ModelId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        ModelId::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// A reasoning effort as `claude --effort` takes it. The one list of the
/// levels sbxw offers: the plan's validation, the session's command line, the
/// dialogs (through `/api/models`) and the relay tool's schema (checked
/// against it by a test in `tooling.rs`) all read it from here. It reaches a
/// sandbox command line, so it is a closed list, never a free string.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    /// Every level, lowest first: `claude --help` in a 2.1 sandbox lists
    /// these and no other.
    pub const ALL: [Effort; 5] = [Effort::Low, Effort::Medium, Effort::High, Effort::Xhigh, Effort::Max];

    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }

    /// One of [`Effort::ALL`], spelled as `as_str` spells it (surrounding
    /// spaces aside).
    pub fn parse(raw: &str) -> Result<Self, NameError> {
        let raw = raw.trim();
        Self::ALL.into_iter().find(|e| e.as_str() == raw).ok_or(NameError("not an effort level"))
    }

    /// The levels as a person reads them: `low, medium, high, xhigh, max`.
    pub fn levels() -> String {
        Self::ALL.map(Effort::as_str).join(", ")
    }
}

impl fmt::Display for Effort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The host the daemon runs on. Reserved: no remote host may take this name.
pub const LOCAL_HOST: &str = "local";

/// Separates host from sandbox in a ref. URL-safe (RFC 3986 unreserved, kept by
/// `encodeURIComponent`) and outside the name alphabet, so a ref splits in one place.
pub const REF_SEP: char = '~';

pub const INVALID_HOST_NAME: &str =
    "a host name is 1–63 letters, digits and hyphens, and must not end with a hyphen";

/// A host sandboxes run on: the sandbox-name rule. `local` is the daemon's own machine.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct HostName(String);

impl HostName {
    pub fn parse(raw: &str) -> Result<Self, NameError> {
        let raw = raw.trim();
        if is_valid_sandbox_name(raw) {
            Ok(Self(raw.to_string()))
        } else {
            Err(NameError(INVALID_HOST_NAME))
        }
    }

    pub fn local() -> Self {
        Self(LOCAL_HOST.into())
    }

    pub fn is_local(&self) -> bool {
        self.0 == LOCAL_HOST
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for HostName {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        HostName::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// A sandbox, wherever it runs: the key sbxw files everything under.
///
/// Text form: `myapp` if local (byte-identical to the bare name, so older keys,
/// files and URLs stay valid), else `buildbox~myapp`. `local~myapp` parses as `myapp`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SandboxRef {
    pub host: HostName,
    pub name: SandboxName,
}

impl SandboxRef {
    pub fn new(host: HostName, name: SandboxName) -> Self {
        Self { host, name }
    }

    pub fn local(name: SandboxName) -> Self {
        Self { host: HostName::local(), name }
    }

    pub fn parse(raw: &str) -> Result<Self, NameError> {
        let raw = raw.trim();
        match raw.split_once(REF_SEP) {
            None => Ok(Self::local(SandboxName::parse(raw)?)),
            Some((host, name)) => {
                if name.contains(REF_SEP) {
                    return Err(NameError(INVALID_SANDBOX_NAME));
                }
                // Trimmed as a whole, not per part: `a ~b` is not a ref.
                if host != host.trim() || name != name.trim() {
                    return Err(NameError(INVALID_SANDBOX_NAME));
                }
                Ok(Self::new(HostName::parse(host)?, SandboxName::parse(name)?))
            }
        }
    }

    pub fn is_local(&self) -> bool {
        self.host.is_local()
    }
}

impl From<SandboxName> for SandboxRef {
    fn from(name: SandboxName) -> Self {
        Self::local(name)
    }
}

impl From<&SandboxRef> for SandboxRef {
    fn from(r: &SandboxRef) -> Self {
        r.clone()
    }
}

impl From<&SandboxName> for SandboxRef {
    fn from(name: &SandboxName) -> Self {
        Self::local(name.clone())
    }
}

impl fmt::Display for SandboxRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_local() {
            f.write_str(self.name.as_str())
        } else {
            write!(f, "{}{REF_SEP}{}", self.host.as_str(), self.name.as_str())
        }
    }
}

impl fmt::Debug for SandboxRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_string(), f)
    }
}

impl PartialEq<str> for SandboxRef {
    fn eq(&self, other: &str) -> bool {
        SandboxRef::parse(other).is_ok_and(|o| &o == self)
    }
}

impl PartialEq<&str> for SandboxRef {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl Serialize for SandboxRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SandboxRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        SandboxRef::parse(&raw).map_err(serde::de::Error::custom)
    }
}

impl std::str::FromStr for SandboxRef {
    type Err = NameError;
    fn from_str(s: &str) -> Result<Self, NameError> {
        Self::parse(s)
    }
}

macro_rules! string_like {
    ($($t:ty),*) => {$(
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl fmt::Debug for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(&self.0, f)
            }
        }
        impl AsRef<str> for $t {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
        impl std::ops::Deref for $t {
            type Target = str;
            fn deref(&self) -> &str {
                &self.0
            }
        }
        impl PartialEq<str> for $t {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }
        impl PartialEq<&str> for $t {
            fn eq(&self, other: &&str) -> bool {
                self.0 == *other
            }
        }
    )*};
}
string_like!(SandboxName, ThreadName, ModelId);

impl fmt::Display for HostName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl fmt::Debug for HostName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

/// Why a name was refused, in words a person can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameError(pub &'static str);

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for NameError {}

/// Starts with an ASCII letter or digit: a leading `-` would be read as an
/// option by sbx, git or ssh.
pub fn is_valid_sandbox_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.len() <= MAX_SANDBOX_NAME_LEN
        && !name.ends_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn is_valid_thread_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_THREAD_NAME_LEN
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A skill or command name: lower-case letters, digits and hyphens, 64 at most.
pub fn is_valid_command_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn is_valid_model_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'.' || *c == b'-')
}

/// Non-alphabet chars become `-`; cut to sbx's length, no leading or trailing
/// hyphen, so a derived name is always valid.
pub fn sanitize_sandbox_name(s: &str) -> SandboxName {
    let mapped: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
        .collect();
    let cleaned: String = mapped.trim_start_matches('-').chars().take(MAX_SANDBOX_NAME_LEN).collect();
    let cleaned = cleaned.trim_end_matches('-');
    SandboxName(if cleaned.is_empty() {
        "sandbox".to_string()
    } else {
        cleaned.to_string()
    })
}

/// The `clashes`th candidate when a workspace's plain name is taken by another
/// path: `<base>-copy`, `<base>-copy-1`, … The base
/// is cut so the suffix fits sbx's limit, with no hyphen where they meet.
pub fn copy_candidate(base: &SandboxName, clashes: u32) -> SandboxName {
    if clashes == 0 {
        return base.clone();
    }
    let suffix = if clashes == 1 {
        "-copy".to_string()
    } else {
        format!("-copy-{}", clashes - 1)
    };
    let keep = MAX_SANDBOX_NAME_LEN - suffix.len();
    let head = base.0[..base.0.len().min(keep)].trim_end_matches('-');
    SandboxName(format!("{head}{suffix}"))
}

/// A `chat-xxxxxx` name from 24 bits of entropy.
pub fn mint_chat_name(entropy: u32) -> SandboxName {
    SandboxName(format!("chat-{:06x}", entropy & 0xff_ffff))
}

/// Base name of the island's ephemeral chats.
pub const EPHEMERAL_CHAT: &str = "ephemeral-chat";

/// `ephemeral-chat`, else the first free `ephemeral-chat-N` from 2: by
/// availability, so a freed name is reused. `taken` is every sandbox name.
pub fn next_ephemeral_chat<'a>(taken: impl IntoIterator<Item = &'a str>) -> SandboxName {
    let taken: HashSet<&str> = taken.into_iter().collect();
    let has = |n: &str| taken.contains(n);
    if !has(EPHEMERAL_CHAT) {
        return SandboxName(EPHEMERAL_CHAT.into());
    }
    (2..)
        .map(|n| format!("{EPHEMERAL_CHAT}-{n}"))
        .find(|c| !has(c))
        .map(SandboxName)
        .unwrap_or_else(|| SandboxName(EPHEMERAL_CHAT.into()))
}

/// First free `chat-N` from 2 (the sandbox's own agent is chat 1). The chat
/// dock's "New chat" is another session in the same sandbox. `taken` holds the
/// sandbox's thread names.
pub fn next_chat_session<'a>(taken: impl IntoIterator<Item = &'a str>) -> ThreadName {
    let taken: HashSet<&str> = taken.into_iter().collect();
    let has = |n: &str| taken.contains(n);
    (2..)
        .map(|n| format!("chat-{n}"))
        .find(|c| !has(c))
        .map(ThreadName)
        .expect("an unbounded range has a free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_names_follow_sbx_rule() {
        assert!(SandboxName::parse("myapp").is_ok());
        assert!(SandboxName::parse("myapp-2").is_ok());
        assert!(SandboxName::parse(" myapp ").is_ok(), "trimmed at the door");
        assert!(SandboxName::parse("").is_err());
        assert!(SandboxName::parse("myapp-").is_err());
        assert!(SandboxName::parse("ne os").is_err());
        assert!(SandboxName::parse("ne.os").is_err());
        assert!(SandboxName::parse("__host__").is_err(), "the monitor key cannot collide");
        assert!(SandboxName::parse(&"a".repeat(63)).is_ok());
        assert!(SandboxName::parse(&"a".repeat(64)).is_err());
    }

    #[test]
    fn thread_names_are_lower_case_and_trimmed_of_hyphens() {
        assert!(ThreadName::parse("api-auth").is_ok());
        assert!(ThreadName::parse("Api").is_err());
        assert!(ThreadName::parse("-a").is_err());
        assert!(ThreadName::parse("a-").is_err());
        assert!(ThreadName::parse(&"a".repeat(41)).is_err());
        assert_eq!(ThreadName::parse("x").unwrap().branch(), "sbxw/x");
    }

    #[test]
    fn model_ids_are_checked_against_a_narrow_alphabet() {
        for ok in ["claude-sonnet-5-5", "opus", "claude-3.7"] {
            assert!(ModelId::parse(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-x", "Opus", "a b", "a;b", &"a".repeat(65)] {
            assert!(ModelId::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn effort_levels_are_a_closed_list() {
        for e in Effort::ALL {
            assert_eq!(Effort::parse(e.as_str()), Ok(e));
            assert_eq!(serde_json::to_string(&e).unwrap(), format!("\"{e}\""));
        }
        assert_eq!(Effort::parse(" high "), Ok(Effort::High));
        for bad in ["", "High", "turbo", "--model", "low high"] {
            assert!(Effort::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Effort::levels(), "low, medium, high, xhigh, max");
        // The relay tool's schema carries a copy (a JS file cannot read this
        // one): it must be the same list, in the same order.
        let relay = include_str!("../../../assets/relay-mcp.js");
        let quoted = Effort::ALL.map(|e| format!("\"{e}\"")).join(", ");
        assert!(relay.contains(&format!("enum: [{quoted}]")), "assets/relay-mcp.js: effort enum is not [{quoted}]");
    }

    #[test]
    fn a_name_can_only_be_deserialized_when_valid() {
        assert!(serde_json::from_str::<SandboxName>("\"ok\"").is_ok());
        assert!(serde_json::from_str::<SandboxName>("\"no way\"").is_err());
        assert!(serde_json::from_str::<ThreadName>("\"Bad\"").is_err());
    }

    #[test]
    fn sanitizing_always_yields_a_valid_name() {
        assert_eq!(sanitize_sandbox_name("my project!").as_str(), "my-project");
        assert_eq!(sanitize_sandbox_name("___").as_str(), "sandbox");
        let long = sanitize_sandbox_name(&"x".repeat(100));
        assert_eq!(long.len(), MAX_SANDBOX_NAME_LEN);
        assert_eq!(sanitize_sandbox_name(".dotfiles").as_str(), "dotfiles");
        assert_eq!(sanitize_sandbox_name("--rm").as_str(), "rm");
        let padded = sanitize_sandbox_name(&format!("{}{}", "-".repeat(10), "y".repeat(100)));
        assert_eq!(padded.len(), MAX_SANDBOX_NAME_LEN);
    }

    #[test]
    fn a_name_never_starts_with_a_hyphen() {
        for bad in ["-x", "--help", "-", "-1"] {
            assert!(!is_valid_sandbox_name(bad), "{bad}");
            assert!(serde_json::from_str::<SandboxName>(&format!("\"{bad}\"")).is_err(), "{bad}");
        }
        assert!(is_valid_sandbox_name("1x"));
        assert!(is_valid_sandbox_name("a-b"));
    }

    /// Rule (docs/security.md, names): a sandbox, host, ref or thread name
    /// becomes a path part, a branch and a command argument, so none may climb
    /// out of its directory, split into two parts or carry a separator,
    /// whichever door it comes in by (`parse` or a request body).
    #[test]
    fn no_name_can_climb_a_path_or_carry_a_separator() {
        let forms = [
            "../x", "..", ".", "./x", "x/..", "a/../b", "a/b", "/a", "a\\b", "..\\x", "a/", "~x", "x~", "a~b~c", "a\0b", "a\nb", "a\tb", ".hidden",
            "a.b", "%2e%2e", "a:b", "a;b", "$(x)", "`x`",
        ];
        for bad in forms {
            let quoted = serde_json::to_string(bad).unwrap();
            assert!(SandboxName::parse(bad).is_err(), "sandbox {bad:?}");
            assert!(serde_json::from_str::<SandboxName>(&quoted).is_err(), "sandbox body {bad:?}");
            assert!(HostName::parse(bad).is_err(), "host {bad:?}");
            assert!(ThreadName::parse(bad).is_err(), "thread {bad:?}");
            assert!(serde_json::from_str::<ThreadName>(&quoted).is_err(), "thread body {bad:?}");
            // A ref is `host~name`: neither half may be one of these either.
            for r in [format!("gpu~{bad}"), format!("{bad}~docs")] {
                assert!(SandboxRef::parse(&r).is_err(), "ref {r:?}");
            }
        }
        // The same alphabet still lets ordinary names through.
        assert!(SandboxRef::parse("gpu~docs").is_ok() && SandboxRef::parse("docs").is_ok());
        assert!(ThreadName::parse("fix-login").is_ok());
    }

    #[test]
    fn copies_keep_their_suffix_within_the_limit() {
        let base = sanitize_sandbox_name("myapp");
        assert_eq!(copy_candidate(&base, 0).as_str(), "myapp");
        assert_eq!(copy_candidate(&base, 1).as_str(), "myapp-copy");
        assert_eq!(copy_candidate(&base, 3).as_str(), "myapp-copy-2");
        let long = sanitize_sandbox_name(&format!("{}-{}", "a".repeat(57), "bcdef"));
        let c = copy_candidate(&long, 2);
        assert!(c.len() <= MAX_SANDBOX_NAME_LEN && c.ends_with("-copy-1"));
        assert!(is_valid_sandbox_name(&c));
    }

    #[test]
    fn ephemeral_chats_are_numbered_by_availability() {
        assert_eq!(next_ephemeral_chat(["myapp"]).as_str(), "ephemeral-chat");
        assert_eq!(
            next_ephemeral_chat(["ephemeral-chat", "ephemeral-chat-2"]).as_str(),
            "ephemeral-chat-3"
        );
        assert_eq!(
            next_ephemeral_chat(["ephemeral-chat", "ephemeral-chat-3"]).as_str(),
            "ephemeral-chat-2",
            "a freed name is reused"
        );
    }

    #[test]
    fn chat_sessions_are_numbered_by_availability() {
        assert_eq!(next_chat_session([]).as_str(), "chat-2");
        assert_eq!(next_chat_session(["chat-2", "t1"]).as_str(), "chat-3");
        assert_eq!(next_chat_session(["chat-3"]).as_str(), "chat-2", "a freed name is reused");
        assert!(is_valid_thread_name(next_chat_session(["chat-2"]).as_str()));
    }

    #[test]
    fn a_ref_parses_local_and_remote_forms() {
        let l = SandboxRef::parse("myapp").unwrap();
        assert!(l.is_local());
        assert_eq!(l.name.as_str(), "myapp");
        assert_eq!(l.to_string(), "myapp", "local is byte-identical to the bare name");
        let n = SandboxRef::parse("local~myapp").unwrap();
        assert_eq!(n, l, "local~ is normalised");
        assert_eq!(n.to_string(), "myapp");
        let r = SandboxRef::parse("buildbox~myapp").unwrap();
        assert!(!r.is_local());
        assert_eq!(r.host.as_str(), "buildbox");
        assert_eq!(r.to_string(), "buildbox~myapp");
        assert_ne!(r, l);
        assert_eq!(SandboxRef::parse(" buildbox~myapp ").unwrap(), r, "trimmed at the door");
    }

    #[test]
    fn a_ref_round_trips_through_text_and_serde() {
        for raw in ["myapp", "buildbox~myapp", "h-1~a-2"] {
            let r = SandboxRef::parse(raw).unwrap();
            assert_eq!(SandboxRef::parse(&r.to_string()).unwrap(), r);
            let json = serde_json::to_string(&r).unwrap();
            assert_eq!(json, format!("\"{raw}\""));
            assert_eq!(serde_json::from_str::<SandboxRef>(&json).unwrap(), r);
        }
        assert_eq!(serde_json::to_string(&SandboxRef::parse("local~x").unwrap()).unwrap(), "\"x\"");
    }

    #[test]
    fn bad_refs_are_refused() {
        for bad in ["", "~", "~myapp", "box~", "a~b~c", "bad host~myapp", "box~ne os", "box-~myapp", "box~myapp-", "a ~b", "a~ b", "__host__", "box~__host__"] {
            assert!(SandboxRef::parse(bad).is_err(), "{bad:?}");
        }
        assert!(SandboxRef::parse(&format!("{}~n", "h".repeat(64))).is_err());
        assert!(serde_json::from_str::<SandboxRef>("\"a~b~c\"").is_err());
    }

    #[test]
    fn a_ref_compares_with_its_text() {
        let r = SandboxRef::parse("buildbox~myapp").unwrap();
        assert!(r == "buildbox~myapp");
        assert!(SandboxRef::parse("myapp").unwrap() == "local~myapp");
        assert!(r != "myapp");
    }

    #[test]
    fn chat_names_are_valid() {
        let n = mint_chat_name(0xdead_beef);
        assert_eq!(n.as_str(), "chat-adbeef");
    }
}

/// A repo path as a thread names it, relative to the workspace: no `..`, no
/// absolute path, no empty parts; `''` is the workspace itself.
pub fn normalize_repo_path(rel: &str) -> Result<String, String> {
    use std::path::{Component, Path};
    let rel = rel.trim();
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(format!("repo {rel:?} must be relative to the workspace"));
    }
    let mut parts = Vec::new();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return Err(format!("repo {rel:?} must stay inside the workspace")),
        }
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod repo_path_tests {
    use super::normalize_repo_path as n;

    #[test]
    fn repo_paths_stay_inside_the_workspace() {
        assert_eq!(n("").unwrap(), "");
        assert_eq!(n("./backend/").unwrap(), "backend");
        assert_eq!(n("a/./b").unwrap(), "a/b");
        assert!(n("/abs").is_err());
        assert!(n("../up").is_err());
        assert!(n("a/../../b").is_err());
    }
}
