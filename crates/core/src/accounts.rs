//! Model accounts (T-37, increment I2a): the accounts a person keeps in
//! Setup, in an order they set. Nothing here chooses an account for a
//! sandbox yet; that is increment I2b.
//!
//! Closed lists, in the style of [`crate::Effort`]: providers (whose models:
//! Anthropic, OpenAI, Google Gemini), the kinds of account each provider has,
//! the platform each kind goes through (which names the mark the screens
//! draw), and where an account's secret lives. Adding a provider is one
//! [`Provider`] variant and its [`Kind`] variants, nothing else.
//!
//! **Parameters.** A kind may carry parameters that are not secret, each a
//! closed shape ([`BaseUrl`], [`Region`], [`Project`]): exactly its own
//! ([`Kind::params`], held by [`Account::check`]).
//!
//! **Never a value.** An [`Account`] names where its secret is (the macOS
//! Keychain item sbxw made, a reference the person typed, or for Vertex
//! nothing: gcloud on the Mac) and never holds the secret or an sbx
//! placeholder. A secret the person types is a [`Secret`] (an [`ApiKey`], a
//! [`BedrockKey`] or a [`GatewayToken`]): none has `Serialize`, their `Debug`
//! prints nothing of them, and no error built here quotes one.
//!
//! **The implicit account.** sbx's global claude.ai sign-in is always listed
//! first, with the id [`GLOBAL_ID`]. It is not stored, and cannot be edited
//! or removed.
//!
//! The shapes are tested on a table shared with the web page and the
//! desktop app: `tests/js/account-cases.json`.

use serde::{Deserialize, Serialize};
use std::fmt;

/// The implicit first account: sbx's own claude.ai sign-in.
pub const GLOBAL_ID: &str = "claude-ai";
/// How the global account is named on screen.
pub const GLOBAL_LABEL: &str = "claude.ai sign-in";
/// The service name of the Keychain items sbxw makes, one per account (the
/// item's account attribute is the account's id).
pub const KEYCHAIN_SERVICE: &str = "sbxw-account";
/// The longest label, in characters.
pub const LABEL_MAX: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountError(pub String);

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AccountError {}

fn err(s: impl Into<String>) -> AccountError {
    AccountError(s.into())
}

// ---------------------------------------------------------------------------
// Providers, platforms and kinds

/// Whose models an account serves. One variant per provider; its kinds say
/// how they are reached.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Anthropic,
    Openai,
    /// Google's Gemini models, through the Gemini API (Google AI Studio).
    Google,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Anthropic, Provider::Openai, Provider::Google];

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::Openai => "openai",
            Provider::Google => "google",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Anthropic => "Anthropic",
            Provider::Openai => "OpenAI",
            Provider::Google => "Google Gemini",
        }
    }

    /// This provider's kinds, in the order the add form lists them.
    pub fn kinds(self) -> impl Iterator<Item = Kind> {
        Kind::ALL.into_iter().filter(move |k| k.provider() == self)
    }
}

/// The platform an account goes through, which names the mark drawn beside
/// it: not whose models they are ([`Provider`]). Claude's models reached
/// through Amazon Bedrock show AWS's mark.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    /// claude.ai: the subscription sign-in.
    Claude,
    /// The Anthropic API (Console keys).
    Anthropic,
    Aws,
    GoogleCloud,
    /// A gateway the person runs or chose: sbxw's own glyph, no brand.
    Gateway,
    Openai,
    GoogleGemini,
}

impl Platform {
    pub const ALL: [Platform; 7] = [Platform::Claude, Platform::Anthropic, Platform::Aws, Platform::GoogleCloud, Platform::Gateway, Platform::Openai, Platform::GoogleGemini];

    /// The mark's id, as the UIs name their drawings.
    pub fn mark(self) -> &'static str {
        match self {
            Platform::Claude => "claude",
            Platform::Anthropic => "anthropic",
            Platform::Aws => "aws",
            Platform::GoogleCloud => "google-cloud",
            Platform::Gateway => "gateway",
            Platform::Openai => "openai",
            Platform::GoogleGemini => "google-gemini",
        }
    }

    /// The name written next to the mark (a mark never stands alone).
    pub fn label(self) -> &'static str {
        match self {
            Platform::Claude => "Claude",
            Platform::Anthropic => "Anthropic",
            Platform::Aws => "Amazon Web Services",
            Platform::GoogleCloud => "Google Cloud",
            Platform::Gateway => "Gateway",
            Platform::Openai => "OpenAI",
            Platform::GoogleGemini => "Google Gemini",
        }
    }
}

/// A kind of account. `ClaudeAi` is the implicit global sign-in; the others
/// are what a person may add, when [`Kind::addable`] says so.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// sbx's global claude.ai sign-in: the implicit first account.
    ClaudeAi,
    /// An Anthropic API key, for one sandbox at a time (sbx 0.54 injects a
    /// key set with `secret set --sandbox`).
    ApiKey,
    /// Claude on Amazon Bedrock: a region and a Bedrock API key.
    Bedrock,
    /// Claude on Google Vertex AI: a project and a region; no secret here.
    Vertex,
    /// Another Anthropic-compatible endpoint: a base URL and a token.
    Gateway,
    /// A second claude.ai subscription for one sandbox.
    SecondClaudeAi,
    /// An OpenAI API key.
    OpenaiApiKey,
    /// A Gemini API key (Google AI Studio).
    GeminiApiKey,
}

/// A parameter of an account that is not secret: what a kind needs besides
/// its label and its secret.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Param {
    BaseUrl,
    Region,
    Project,
}

impl Param {
    pub fn as_str(self) -> &'static str {
        match self {
            Param::BaseUrl => "base_url",
            Param::Region => "region",
            Param::Project => "project",
        }
    }
}

/// What a form shows for one field of a kind: its label, a placeholder and
/// a one-line note saying what to put there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FieldText {
    pub label: &'static str,
    pub placeholder: &'static str,
    pub note: &'static str,
}

/// Which closed shape a kind's secret has.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    /// An API key ([`ApiKey`]): Anthropic's, OpenAI's, Gemini's.
    ApiKey,
    /// A Bedrock API key ([`BedrockKey`]).
    BedrockKey,
    /// A gateway's bearer token ([`GatewayToken`]).
    GatewayToken,
}

/// Said wherever a Vertex account's secret would be.
pub const GCLOUD_WORDS: &str = "No secret stored: the token will come from gcloud on this Mac.";

impl Kind {
    pub const ALL: [Kind; 8] = [Kind::ClaudeAi, Kind::ApiKey, Kind::Bedrock, Kind::Vertex, Kind::Gateway, Kind::SecondClaudeAi, Kind::OpenaiApiKey, Kind::GeminiApiKey];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ClaudeAi => "claude_ai",
            Kind::ApiKey => "api_key",
            Kind::Bedrock => "bedrock",
            Kind::Vertex => "vertex",
            Kind::Gateway => "gateway",
            Kind::SecondClaudeAi => "second_claude_ai",
            Kind::OpenaiApiKey => "openai_api_key",
            Kind::GeminiApiKey => "gemini_api_key",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let raw = raw.trim();
        Self::ALL.into_iter().find(|k| k.as_str() == raw).ok_or_else(|| err("not a kind of account"))
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::ClaudeAi => "claude.ai sign-in",
            Kind::ApiKey | Kind::OpenaiApiKey | Kind::GeminiApiKey => "API key",
            Kind::Bedrock => "Amazon Bedrock",
            Kind::Vertex => "Google Vertex AI",
            Kind::Gateway => "Anthropic-compatible gateway",
            Kind::SecondClaudeAi => "Second claude.ai subscription",
        }
    }

    /// The label in a list of every kind: an API key with its provider
    /// ("OpenAI: API key"), the one thing telling the three apart; any
    /// other kind its own label ("Amazon Bedrock").
    pub fn full_label(self) -> String {
        match self {
            Kind::ApiKey | Kind::OpenaiApiKey | Kind::GeminiApiKey => format!("{}: {}", self.provider().label(), self.label()),
            _ => self.label().to_string(),
        }
    }

    pub fn provider(self) -> Provider {
        match self {
            Kind::ClaudeAi | Kind::ApiKey | Kind::Bedrock | Kind::Vertex | Kind::Gateway | Kind::SecondClaudeAi => Provider::Anthropic,
            Kind::OpenaiApiKey => Provider::Openai,
            Kind::GeminiApiKey => Provider::Google,
        }
    }

    pub fn platform(self) -> Platform {
        match self {
            Kind::ClaudeAi | Kind::SecondClaudeAi => Platform::Claude,
            Kind::ApiKey => Platform::Anthropic,
            Kind::Bedrock => Platform::Aws,
            Kind::Vertex => Platform::GoogleCloud,
            Kind::Gateway => Platform::Gateway,
            Kind::OpenaiApiKey => Platform::Openai,
            Kind::GeminiApiKey => Platform::GoogleGemini,
        }
    }

    /// Whether a person may add one now, or the one-line reason it is
    /// greyed out.
    pub fn addable(self) -> Result<(), &'static str> {
        match self {
            Kind::ApiKey | Kind::Bedrock | Kind::Vertex | Kind::Gateway | Kind::OpenaiApiKey | Kind::GeminiApiKey => Ok(()),
            Kind::ClaudeAi => Err("sbx's own sign-in is always the first account; there is only one."),
            Kind::SecondClaudeAi => Err("Not possible with sbx 0.54: its proxy uses the one claude.ai sign-in for every sandbox."),
        }
    }

    /// Billed per request: such an account is not proposed unless the person
    /// says so.
    pub fn pay_per_use(self) -> bool {
        !matches!(self, Kind::ClaudeAi | Kind::SecondClaudeAi)
    }

    /// The parameters this kind carries, in the order a form shows them.
    pub fn params(self) -> &'static [Param] {
        match self {
            Kind::Gateway => &[Param::BaseUrl],
            Kind::Bedrock => &[Param::Region],
            Kind::Vertex => &[Param::Project, Param::Region],
            _ => &[],
        }
    }

    /// What a form says for one of this kind's parameters.
    pub fn param_text(self, p: Param) -> FieldText {
        match (self, p) {
            (_, Param::BaseUrl) => FieldText {
                label: "Base URL",
                placeholder: "https://gateway.example.com",
                note: "The gateway's address: https, a host, an optional port and path. http://host.docker.internal:PORT reaches a gateway on this Mac.",
            },
            (Kind::Vertex, Param::Region) => FieldText {
                label: "Region",
                placeholder: "global",
                note: "global, or the Google Cloud region that serves the models, as europe-west1 or us-east5.",
            },
            (_, Param::Region) => FieldText {
                label: "AWS region",
                placeholder: "eu-west-1",
                note: "The AWS region where Bedrock serves the models, as eu-west-1 or us-gov-west-1.",
            },
            (_, Param::Project) => FieldText {
                label: "Project ID",
                placeholder: "example-project",
                note: "The Google Cloud project's ID (not its name or number): 6 to 30 lower-case letters, digits and dashes.",
            },
        }
    }

    /// The kind of secret it keeps; `None`: no secret (Vertex: gcloud on
    /// the Mac; the global sign-in: sbx's own).
    pub fn secret(self) -> Option<SecretKind> {
        match self {
            Kind::ApiKey | Kind::OpenaiApiKey | Kind::GeminiApiKey => Some(SecretKind::ApiKey),
            Kind::Bedrock => Some(SecretKind::BedrockKey),
            Kind::Gateway => Some(SecretKind::GatewayToken),
            Kind::ClaudeAi | Kind::Vertex | Kind::SecondClaudeAi => None,
        }
    }

    /// What is said instead of a secret, for a kind that keeps none and may
    /// be added (Vertex).
    pub fn no_secret(self) -> Option<&'static str> {
        (self == Kind::Vertex).then_some(GCLOUD_WORDS)
    }

    /// What a form says of the secret: its label and a one-line note.
    pub fn secret_text(self) -> Option<FieldText> {
        let (label, note) = match self {
            Kind::ApiKey => ("API key", "An Anthropic Console API key."),
            Kind::OpenaiApiKey => ("API key", "An OpenAI API key, from the OpenAI platform's API keys page."),
            Kind::GeminiApiKey => ("API key", "A Gemini API key, from Google AI Studio."),
            Kind::Bedrock => ("Bedrock API key", "A Bedrock API key (the token AWS_BEARER_TOKEN_BEDROCK holds), never AWS access keys."),
            Kind::Gateway => ("Gateway token", "The token the gateway takes as a bearer token (ANTHROPIC_AUTH_TOKEN)."),
            _ => return None,
        };
        Some(FieldText { label, placeholder: "Paste it: it goes to the macOS Keychain", note })
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Identifiers, labels, keys and references

/// A stored account's id: `a-` and 12 lower-case hex digits, made by sbxw.
/// It names the account's Keychain item, so it is a closed shape.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(transparent)]
pub struct AccountId(String);

impl AccountId {
    pub fn new() -> Self {
        AccountId(format!("a-{}", crate::ids::random_hex(6)))
    }

    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let hex = raw.strip_prefix("a-").unwrap_or("");
        if hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            Ok(AccountId(raw.to_string()))
        } else if raw == GLOBAL_ID {
            Err(err("the claude.ai sign-in is sbx's own: it cannot be edited or removed here"))
        } else {
            Err(err("no account has this id"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for AccountId {
    fn default() -> Self {
        Self::new()
    }
}

impl<'de> Deserialize<'de> for AccountId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        AccountId::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

const LABEL_MARKS: &str = " -_.,'()&+@#/:";

/// A label as stored: trimmed, 1 to [`LABEL_MAX`] letters, digits, spaces and
/// a few marks. No quotes, angle brackets, backslash or control character.
pub fn label(raw: &str) -> Result<String, AccountError> {
    let t = raw.trim();
    let n = t.chars().count();
    if n == 0 || n > LABEL_MAX || !t.chars().all(|c| c.is_alphanumeric() || LABEL_MARKS.contains(c)) {
        return Err(err(format!("a label is 1 to {LABEL_MAX} letters, digits, spaces and - _ . , ' ( ) & + @ # / :")));
    }
    Ok(t.to_string())
}

/// An API key as the person typed it, on its way to the Keychain. Never
/// stored by sbxw, never serialized, never printed (`Debug` says only that
/// it is a key). The alphabet is closed (letters, digits, `- _ . + / = ~`,
/// the first a letter or a digit): it goes into a line `security -i` reads,
/// where it must stay one word and never read as an option.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    pub const MIN: usize = 8;
    pub const MAX: usize = 512;

    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let t = raw.trim();
        // A first character that is not a letter or digit could be read as
        // an option (`-w -x`) in the line `security -i` reads.
        let ok = (Self::MIN..=Self::MAX).contains(&t.len())
            && t.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
            && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+/=~".contains(&b));
        if !ok {
            // The words never quote what was typed.
            return Err(err(format!("an API key is {} to {} letters, digits and - _ . + / = ~, starting with a letter or a digit (paste it again)", Self::MIN, Self::MAX)));
        }
        Ok(ApiKey(t.to_string()))
    }

    /// The value, for the one place that hands it on (stdin of `security`,
    /// later of `sbx secret set`).
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// `text` with every copy of the key replaced by `…`: for a tool's own
    /// words before they reach an error.
    pub fn scrub(&self, text: &str) -> String {
        text.replace(&self.0, "…")
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(…)")
    }
}

/// What an AWS access key id looks like (`AKIA` or `ASIA` and 16 upper-case
/// letters or digits), anywhere in `t` as a word of its own.
fn has_access_key_id(t: &str) -> bool {
    let b = t.as_bytes();
    (0..b.len().saturating_sub(19)).any(|i| {
        let w = &b[i..i + 20];
        let edge = |j: Option<&u8>| j.is_none_or(|c| !c.is_ascii_alphanumeric());
        (w.starts_with(b"AKIA") || w.starts_with(b"ASIA"))
            && w[4..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && edge(i.checked_sub(1).and_then(|j| b.get(j)))
            && edge(b.get(i + 20))
    })
}

/// The words for an AWS access key typed where a Bedrock API key goes.
pub const ACCESS_KEY_WORDS: &str = "An AWS access key would have to enter the sandbox, where the agent could read it. Use a Bedrock API key.";

/// A Bedrock API key (what Claude Code reads from `AWS_BEARER_TOKEN_BEDROCK`)
/// as typed, on its way to the Keychain: kept and printed as an [`ApiKey`]
/// is. Its format is not checked by prefix (short-term keys are long
/// signed tokens): base64 and base64url characters, the first a letter or
/// a digit, 16 to 4096 of them. Never AWS access keys: a value holding an
/// access key id is refused with [`ACCESS_KEY_WORDS`].
#[derive(Clone, PartialEq, Eq)]
pub struct BedrockKey(String);

impl BedrockKey {
    pub const MIN: usize = 16;
    pub const MAX: usize = 4096;

    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let t = raw.trim();
        if has_access_key_id(t) {
            return Err(err(ACCESS_KEY_WORDS));
        }
        let ok = (Self::MIN..=Self::MAX).contains(&t.len())
            && t.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
            && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=-_".contains(&b));
        if !ok {
            return Err(err(format!("a Bedrock API key is {} to {} letters, digits and + / = - _, starting with a letter or a digit (paste it again)", Self::MIN, Self::MAX)));
        }
        Ok(BedrockKey(t.to_string()))
    }
}

impl fmt::Debug for BedrockKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BedrockKey(…)")
    }
}

/// A gateway's bearer token as typed, on its way to the Keychain: an
/// [`ApiKey`]'s alphabet (a JWT's dots, dashes and underscores included),
/// but up to 4096 characters, as a JWT can be longer than a key.
#[derive(Clone, PartialEq, Eq)]
pub struct GatewayToken(String);

impl GatewayToken {
    pub const MIN: usize = 8;
    pub const MAX: usize = 4096;

    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let t = raw.trim();
        let ok = (Self::MIN..=Self::MAX).contains(&t.len())
            && t.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
            && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+/=~".contains(&b));
        if !ok {
            return Err(err(format!("a gateway token is {} to {} letters, digits and - _ . + / = ~, starting with a letter or a digit (paste it again)", Self::MIN, Self::MAX)));
        }
        Ok(GatewayToken(t.to_string()))
    }
}

impl fmt::Debug for GatewayToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GatewayToken(…)")
    }
}

/// An account's secret as typed, of the shape its kind keeps
/// ([`Kind::secret`]). Never serialized, never printed; every alphabet is
/// closed and starts with a letter or a digit, so it stays one word, never
/// an option, in the line `security -i` reads.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Secret {
    ApiKey(ApiKey),
    Bedrock(BedrockKey),
    Gateway(GatewayToken),
}

impl Secret {
    /// The secret of an account of `kind`; refused for a kind that keeps none.
    pub fn parse(kind: Kind, raw: &str) -> Result<Self, AccountError> {
        match kind.secret() {
            Some(SecretKind::ApiKey) => ApiKey::parse(raw).map(Secret::ApiKey),
            Some(SecretKind::BedrockKey) => BedrockKey::parse(raw).map(Secret::Bedrock),
            Some(SecretKind::GatewayToken) => GatewayToken::parse(raw).map(Secret::Gateway),
            None => Err(err(format!("{} keeps no secret in sbxw", kind.label()))),
        }
    }

    /// The value, for the one place that hands it on (stdin of `security`).
    pub fn expose(&self) -> &str {
        match self {
            Secret::ApiKey(k) => &k.0,
            Secret::Bedrock(k) => &k.0,
            Secret::Gateway(k) => &k.0,
        }
    }

    /// `text` with every copy of the secret replaced by `…`.
    pub fn scrub(&self, text: &str) -> String {
        text.replace(self.expose(), "…")
    }
}

// ---------------------------------------------------------------------------
// Parameters: not secret, each a closed shape (they reach Claude Code's
// settings and a network rule later)

/// The longest base URL, in characters.
pub const BASE_URL_MAX: usize = 200;
const BASE_URL_WORDS: &str = "a base URL is https://host[:port][/path] with a lower-case host (or http://host.docker.internal[:port][/path] for a gateway on this Mac): ASCII, at most 200 characters, no user, query or fragment";

/// A gateway's base URL: `https://`, a lower-case DNS host with a dot (or
/// an IPv4 address), an optional port, an optional path of letters, digits
/// and `- . _ ~ /`; no userinfo, query or fragment. The one plain-http
/// exception is `http://host.docker.internal`, a gateway on the person's Mac.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct BaseUrl(String);

impl BaseUrl {
    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let t = raw.trim();
        if t.len() <= BASE_URL_MAX && base_url_ok(t) {
            Ok(BaseUrl(t.to_string()))
        } else {
            Err(err(BASE_URL_WORDS))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The host part, for a network rule later.
    pub fn host(&self) -> &str {
        let rest = self.0.split_once("://").map_or("", |(_, r)| r);
        let hp = rest.split('/').next().unwrap_or("");
        hp.split(':').next().unwrap_or("")
    }
}

impl<'de> Deserialize<'de> for BaseUrl {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        BaseUrl::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

fn base_url_ok(t: &str) -> bool {
    let (https, rest) = match (t.strip_prefix("https://"), t.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (None, Some(r)) => (false, r),
        _ => return false,
    };
    let (hp, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = match hp.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (hp, None),
    };
    let labels: Vec<&str> = host.split('.').collect();
    let host_ok = labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && !p.starts_with('0') && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535));
    let path_ok = path.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~/".contains(&b));
    host_ok && port_ok && path_ok && (https || host == "host.docker.internal")
}

/// An AWS region: two letters, one or more words, a number (`eu-west-1`,
/// `us-gov-west-1`, `ap-southeast-2`).
fn aws_region_ok(r: &str) -> bool {
    let w: Vec<&str> = r.split('-').collect();
    r.len() <= 32
        && w.len() >= 3
        && w[0].len() == 2
        && w[..w.len() - 1].iter().all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_lowercase()))
        && !w[w.len() - 1].is_empty()
        && w[w.len() - 1].len() <= 2
        && w[w.len() - 1].bytes().all(|b| b.is_ascii_digit())
}

/// A Google Cloud region (`europe-west1`, `us-east5`), or `global`.
fn vertex_region_ok(r: &str) -> bool {
    if r == "global" {
        return true;
    }
    let Some((area, place)) = r.split_once('-') else { return false };
    let digits = place.bytes().rev().take_while(|b| b.is_ascii_digit()).count();
    let word = &place[..place.len() - digits];
    r.len() <= 32
        && area.len() >= 2
        && area.bytes().all(|b| b.is_ascii_lowercase())
        && !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_lowercase())
        && (1..=2).contains(&digits)
}

/// A region: an AWS region for Bedrock, a Google Cloud one (or `global`)
/// for Vertex. Read back from the file it may be either; [`Account::check`]
/// holds it to its kind's.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct Region(String);

const AWS_REGION_WORDS: &str = "an AWS region is two letters, words and a number, as eu-west-1 or us-gov-west-1";
const VERTEX_REGION_WORDS: &str = "a Vertex AI region is global, or a Google Cloud region as europe-west1 or us-east5";

impl Region {
    /// A region of the shape `kind` takes (Bedrock: AWS; Vertex: Google Cloud).
    pub fn parse(kind: Kind, raw: &str) -> Result<Self, AccountError> {
        let t = raw.trim();
        match kind {
            Kind::Bedrock if aws_region_ok(t) => Ok(Region(t.to_string())),
            Kind::Bedrock => Err(err(AWS_REGION_WORDS)),
            Kind::Vertex if vertex_region_ok(t) => Ok(Region(t.to_string())),
            Kind::Vertex => Err(err(VERTEX_REGION_WORDS)),
            k => Err(err(format!("{} takes no region", k.label()))),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn fits(&self, kind: Kind) -> bool {
        match kind {
            Kind::Bedrock => aws_region_ok(&self.0),
            Kind::Vertex => vertex_region_ok(&self.0),
            _ => false,
        }
    }
}

impl<'de> Deserialize<'de> for Region {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        if aws_region_ok(&raw) || vertex_region_ok(&raw) {
            Ok(Region(raw))
        } else {
            Err(serde::de::Error::custom("not a region"))
        }
    }
}

/// A Google Cloud project id: 6 to 30 lower-case letters, digits and dashes,
/// starting with a letter, not ending with a dash.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct Project(String);

impl Project {
    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let t = raw.trim();
        let b = t.as_bytes();
        let ok = (6..=30).contains(&b.len())
            && b[0].is_ascii_lowercase()
            && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
            && b[b.len() - 1] != b'-';
        if ok {
            Ok(Project(t.to_string()))
        } else {
            Err(err("a Google Cloud project ID is 6 to 30 lower-case letters, digits and dashes, starting with a letter and not ending with a dash"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Project {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Project::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// Which closed shape a [`Reference`] has.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    /// `op://vault/item/field` or `op://vault/item/section/field`.
    OnePassword,
    /// `arn:aws:secretsmanager:region:account:secret:name`.
    AwsSecretsManager,
}

/// Where a secret lives outside sbxw, as text the person typed, to be handed
/// to `sbx secret set --ref` later. Strict shapes, since it reaches a
/// command line (as one argv word, never through a shell).
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct Reference(String);

const REF_WORDS: &str = "a 1Password reference (op://vault/item/field, op://vault/item/section/field) or an AWS Secrets Manager ARN (arn:aws:secretsmanager:region:account:secret:name)";

impl Reference {
    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let t = raw.trim();
        if t.len() <= 1024 && (op_ok(t) || arn_ok(t)) {
            Ok(Reference(t.to_string()))
        } else {
            Err(err(format!("not a reference sbxw takes: give {REF_WORDS}")))
        }
    }

    pub fn kind(&self) -> ReferenceKind {
        if self.0.starts_with("op://") {
            ReferenceKind::OnePassword
        } else {
            ReferenceKind::AwsSecretsManager
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Reference {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Reference::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// 1Password: three or four segments of letters, digits, `_ . -` and inner
/// spaces, 64 characters at most each; no query, no `.` or `..` segment.
fn op_ok(t: &str) -> bool {
    let Some(rest) = t.strip_prefix("op://") else { return false };
    let segs: Vec<&str> = rest.split('/').collect();
    (3..=4).contains(&segs.len())
        && segs.iter().all(|s| {
            !s.is_empty()
                && s.len() <= 64
                && *s != "."
                && *s != ".."
                && !s.starts_with(' ')
                && !s.ends_with(' ')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.- ".contains(&b))
        })
}

/// AWS Secrets Manager: `arn:{aws,aws-cn,aws-us-gov}:secretsmanager:`, a
/// region (`eu-west-1`), a 12-digit account, `secret:` and a name of
/// letters, digits and `/ _ + = . @ -`.
fn arn_ok(t: &str) -> bool {
    let parts: Vec<&str> = t.splitn(7, ':').collect();
    let [arn, partition, service, region, account, secret, name] = parts.as_slice() else { return false };
    let region_ok = aws_region_ok(region);
    *arn == "arn"
        && ["aws", "aws-cn", "aws-us-gov"].contains(partition)
        && *service == "secretsmanager"
        && region_ok
        && account.len() == 12
        && account.bytes().all(|b| b.is_ascii_digit())
        && *secret == "secret"
        && !name.is_empty()
        && name.len() <= 512
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_+=.@-".contains(&b))
}

// ---------------------------------------------------------------------------
// The record

/// Where an account's secret lives. Never the secret itself.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum SecretAt {
    /// The macOS login Keychain: a generic password, service
    /// [`KEYCHAIN_SERVICE`], account the account's id. sbxw wrote it.
    Keychain,
    /// A reference the person typed, for `sbx secret set --ref`.
    Reference { reference: Reference },
    /// Nothing stored (Google Vertex AI): when a sandbox uses the account,
    /// a later increment, the token comes from `gcloud` on the person's Mac.
    GcloudOnMac,
}

/// One stored account. The global sign-in is not one of these.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub label: String,
    pub provider: Provider,
    pub kind: Kind,
    /// Its place in the person's order (0 first), after the global sign-in.
    pub position: u32,
    /// Whether sbxw may propose switching to it. Stored only: nothing
    /// proposes a switch yet.
    #[serde(default)]
    pub may_propose: bool,
    /// When it was added, in seconds since the Unix epoch.
    pub added_at: u64,
    pub secret: SecretAt,
    /// A gateway's base URL. The parameters are absent from a file written
    /// before they existed, and left out of one for a kind without them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<BaseUrl>,
    /// Bedrock's AWS region, or Vertex's Google Cloud region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Region>,
    /// Vertex's Google Cloud project id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Project>,
}

impl Account {
    /// A record read back (or about to be written) holds together: its kind
    /// is its provider's and may be added, its label has the label's shape,
    /// it carries exactly its kind's parameters (each of its kind's shape)
    /// and its kind's kind of secret.
    pub fn check(&self) -> Result<(), AccountError> {
        let k = self.kind;
        if k.provider() != self.provider {
            return Err(err(format!("{} is not a kind of {} account", k.label(), self.provider.label())));
        }
        k.addable().map_err(|why| err(format!("{}: {why}", k.label())))?;
        label(&self.label)?;
        for p in [Param::BaseUrl, Param::Region, Param::Project] {
            let has = self.param(p).is_some();
            let wants = k.params().contains(&p);
            if has != wants {
                let what = k.param_text(p).label;
                return Err(err(if wants { format!("{}: give its {what}", k.label()) } else { format!("{} takes no {what}", k.label()) }));
            }
        }
        if let Some(r) = &self.region {
            if !r.fits(k) {
                return Err(err(if k == Kind::Bedrock { AWS_REGION_WORDS } else { VERTEX_REGION_WORDS }));
            }
        }
        match (&self.secret, k.secret()) {
            (SecretAt::GcloudOnMac, None) | (SecretAt::Keychain | SecretAt::Reference { .. }, Some(_)) => Ok(()),
            (_, None) => Err(err(format!("{} keeps no secret in sbxw: {GCLOUD_WORDS}", k.label()))),
            (_, Some(_)) => Err(err(format!("{}: say where its {} is kept", k.label(), k.secret_text().map_or("secret", |t| t.label)))),
        }
    }

    /// The value of one parameter, as text; `None` when the record has none.
    pub fn param(&self, p: Param) -> Option<&str> {
        match p {
            Param::BaseUrl => self.base_url.as_ref().map(BaseUrl::as_str),
            Param::Region => self.region.as_ref().map(Region::as_str),
            Param::Project => self.project.as_ref().map(Project::as_str),
        }
    }
}

/// Whether an account of this kind may be proposed, by default: not when it
/// is billed per request.
pub fn default_may_propose(kind: Kind) -> bool {
    !kind.pay_per_use()
}

// ---------------------------------------------------------------------------
// Order

/// In the person's order: by position, then by date added, then by id, so
/// two equal positions (a hand-edited file) still sort the same way.
pub fn sort(list: &mut [Account]) {
    list.sort_by(|a, b| (a.position, a.added_at, a.id.as_str()).cmp(&(b.position, b.added_at, b.id.as_str())));
}

/// Sorted, then numbered 0, 1, 2… with no gap.
pub fn renumber(list: &mut [Account]) {
    sort(list);
    for (i, a) in list.iter_mut().enumerate() {
        a.position = i as u32;
    }
}

/// The position a new account takes: last.
pub fn next_position(list: &[Account]) -> u32 {
    list.iter().map(|a| a.position + 1).max().unwrap_or(0)
}

/// Move one account to `to` (0 first; past the end means last), the others
/// keeping their order.
pub fn move_to(list: &mut Vec<Account>, id: &AccountId, to: usize) -> Result<(), AccountError> {
    renumber(list);
    let from = list.iter().position(|a| &a.id == id).ok_or_else(|| err("no account has this id"))?;
    let a = list.remove(from);
    let to = to.min(list.len());
    list.insert(to, a);
    for (i, a) in list.iter_mut().enumerate() {
        a.position = i as u32;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CASES: &str = include_str!("../../../tests/js/account-cases.json");

    fn cases(group: &str, which: &str) -> Vec<String> {
        let v: serde_json::Value = serde_json::from_str(CASES).unwrap();
        v[group][which].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
    }

    fn acct(label_: &str, position: u32, added_at: u64) -> Account {
        Account {
            id: AccountId::new(),
            label: label_.into(),
            provider: Provider::Anthropic,
            kind: Kind::ApiKey,
            position,
            may_propose: false,
            added_at,
            secret: SecretAt::Keychain,
            base_url: None,
            region: None,
            project: None,
        }
    }

    /// Rule (the person's, T-37): a reference reaches sbx's command line, so
    /// only closed shapes pass; labels, keys, kinds and ids have theirs. The
    /// table is the web page's and the desktop's too.
    #[test]
    fn the_shared_table_of_shapes_holds() {
        for r in cases("references", "ok") {
            let p = Reference::parse(&r).unwrap_or_else(|e| panic!("{r:?}: {e}"));
            assert_eq!(p.as_str(), r.trim());
            assert_eq!(p.kind(), if r.starts_with("op://") { ReferenceKind::OnePassword } else { ReferenceKind::AwsSecretsManager }, "{r}");
        }
        for r in cases("references", "refused") {
            let e = Reference::parse(&r).expect_err(&r);
            assert!(e.0.starts_with("not a reference sbxw takes"), "{r:?}: {e}");
        }
        for l in cases("labels", "ok") {
            assert_eq!(label(&l).unwrap_or_else(|e| panic!("{l:?}: {e}")), l.trim());
        }
        for l in cases("labels", "refused") {
            assert!(label(&l).is_err(), "{l:?}");
        }
        for k in cases("keys", "ok") {
            assert_eq!(ApiKey::parse(&k).unwrap().expose(), k);
        }
        for k in cases("keys", "refused") {
            let e = ApiKey::parse(&k).expect_err(&k);
            if !k.is_empty() {
                assert!(!e.0.contains(&k), "the refusal quotes the key: {e}");
            }
        }
        // A key never shows in a Debug print, and scrub hides it.
        let k = ApiKey::parse("sk-ant-api03-not-a-real-key").unwrap();
        assert_eq!(format!("{k:?}"), "ApiKey(…)");
        assert_eq!(k.scrub("security: bad sk-ant-api03-not-a-real-key here"), "security: bad … here");

        // The parameters and the other secrets, on the same table.
        let shape = |group: &str, f: &dyn Fn(&str) -> Result<String, AccountError>| {
            for v in cases(group, "ok") {
                assert_eq!(f(&v).unwrap_or_else(|e| panic!("{group}: {v:?}: {e}")), v.trim(), "{group}");
            }
            // One fixed sentence per group: a refusal never quotes the value.
            let words: std::collections::BTreeSet<String> = cases(group, "refused").iter().map(|v| f(v).expect_err(&format!("{group}: {v:?}")).0).collect();
            assert_eq!(words.len(), 1, "{group}: {words:?}");
            assert!(words.iter().all(|w| !w.contains('\n') && w.len() < 260), "{group}: one sentence: {words:?}");
        };
        shape("base_urls", &|v| BaseUrl::parse(v).map(|u| u.as_str().to_string()));
        shape("aws_regions", &|v| Region::parse(Kind::Bedrock, v).map(|r| r.as_str().to_string()));
        shape("vertex_regions", &|v| Region::parse(Kind::Vertex, v).map(|r| r.as_str().to_string()));
        shape("projects", &|v| Project::parse(v).map(|p| p.as_str().to_string()));
        shape("bedrock_keys", &|v| Secret::parse(Kind::Bedrock, v).map(|k| k.expose().to_string()));
        shape("gateway_tokens", &|v| Secret::parse(Kind::Gateway, v).map(|k| k.expose().to_string()));
        for k in cases("bedrock_keys", "access_keys") {
            assert_eq!(Secret::parse(Kind::Bedrock, &k).unwrap_err().0, ACCESS_KEY_WORDS, "{k:?}");
        }
        for k in cases("keys", "ok") {
            for kind in [Kind::ApiKey, Kind::OpenaiApiKey, Kind::GeminiApiKey] {
                assert_eq!(Secret::parse(kind, &k).unwrap().expose(), k, "{kind}");
            }
        }
        assert!(Secret::parse(Kind::Vertex, "not-a-real-key").is_err(), "Vertex keeps no secret");
        assert_eq!(BaseUrl::parse("https://gateway.example.com:8443/v1").unwrap().host(), "gateway.example.com");
        let b = Secret::parse(Kind::Bedrock, "ABSKbm90LWEtcmVhbC1rZXk=").unwrap();
        assert_eq!(format!("{b:?}"), "Bedrock(BedrockKey(…))");
        assert_eq!(format!("{:?}", Secret::parse(Kind::Gateway, "not-a-real-gateway-token").unwrap()), "Gateway(GatewayToken(…))");

        // The closed lists: every kind has a provider, a platform (its
        // mark), a label and a word that reads back; all but the claude.ai
        // ones can be added, those say why.
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.as_str()).unwrap(), k);
            assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
            assert!(Provider::ALL.contains(&k.provider()));
            assert_eq!(serde_json::to_value(k.platform()).unwrap(), k.platform().mark());
            assert_eq!(k.pay_per_use(), !default_may_propose(k), "{k}");
            // A kind keeps a secret, or says where it comes from.
            assert_eq!(k.secret().is_some(), k.secret_text().is_some(), "{k}");
            for p in k.params() {
                let t = k.param_text(*p);
                assert!(!t.label.is_empty() && !t.note.is_empty() && !t.placeholder.is_empty(), "{k} {p:?}");
            }
        }
        assert!(Kind::parse("openai").is_err());
        let addable: Vec<Kind> = Kind::ALL.into_iter().filter(|k| k.addable().is_ok()).collect();
        assert_eq!(addable, vec![Kind::ApiKey, Kind::Bedrock, Kind::Vertex, Kind::Gateway, Kind::OpenaiApiKey, Kind::GeminiApiKey]);
        assert!(Kind::SecondClaudeAi.addable().unwrap_err().contains("sbx 0.54"));
        assert_eq!(Provider::ALL.iter().map(|p| p.kinds().count()).sum::<usize>(), Kind::ALL.len());
        assert_eq!(Provider::Openai.kinds().collect::<Vec<_>>(), [Kind::OpenaiApiKey]);
        assert_eq!(Provider::Google.kinds().collect::<Vec<_>>(), [Kind::GeminiApiKey]);
        assert_eq!(Kind::OpenaiApiKey.full_label(), "OpenAI: API key");
        assert_eq!(Kind::GeminiApiKey.full_label(), "Google Gemini: API key");
        assert_eq!(Kind::ApiKey.full_label(), "Anthropic: API key");
        for (k, l) in [(Kind::Bedrock, "Amazon Bedrock"), (Kind::Vertex, "Google Vertex AI"), (Kind::Gateway, "Anthropic-compatible gateway"), (Kind::SecondClaudeAi, "Second claude.ai subscription")] {
            assert_eq!(k.full_label(), l, "no provider prefix where nothing needs telling apart");
        }
        let marks: Vec<&str> = Kind::ALL.iter().map(|k| k.platform().mark()).collect();
        assert_eq!(marks, ["claude", "anthropic", "aws", "google-cloud", "gateway", "claude", "openai", "google-gemini"]);
        for k in [Kind::ApiKey, Kind::Bedrock, Kind::Vertex, Kind::Gateway, Kind::OpenaiApiKey, Kind::GeminiApiKey] {
            assert!(!default_may_propose(k), "{k} is billed per use: off by default");
        }

        // Ids are sbxw's own shape; the global one is refused by name.
        let id = AccountId::new();
        assert_eq!(AccountId::parse(id.as_str()).unwrap(), id);
        assert!(AccountId::parse(GLOBAL_ID).unwrap_err().0.contains("cannot be edited or removed"));
        for bad in ["", "a-", "a-0123456789ab0", "a-0123456789AB", "../a-0123456789ab", "-w"] {
            assert!(AccountId::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_record_reads_back_in_the_persons_order_and_never_holds_a_value() {
        let mut a = acct("Work key", 0, 10);
        a.secret = SecretAt::Reference { reference: Reference::parse("op://vault/item/field").unwrap() };
        let json = serde_json::to_value(&a).unwrap();
        assert_eq!(json["secret"], serde_json::json!({ "at": "reference", "reference": "op://vault/item/field" }));
        assert_eq!(serde_json::from_value::<Account>(json).unwrap(), a);
        let k = serde_json::to_value(acct("x", 0, 0)).unwrap();
        assert_eq!(k["secret"], serde_json::json!({ "at": "keychain" }));
        // A bad reference in the file is refused on read, not passed on.
        let mut bad = serde_json::to_value(&a).unwrap();
        bad["secret"]["reference"] = "-rf".into();
        assert!(serde_json::from_value::<Account>(bad).is_err());
        let mut wrong = a.clone();
        wrong.kind = Kind::SecondClaudeAi;
        assert!(wrong.check().unwrap_err().0.contains("sbx 0.54"));
        assert!(a.check().is_ok());

        // A file written before the parameters existed reads back unchanged,
        // and an API key record is written as it was (no empty parameter).
        let old = r#"{"id":"a-0123456789ab","label":"Work key","provider":"anthropic","kind":"api_key","position":0,"may_propose":false,"added_at":10,"secret":{"at":"keychain"}}"#;
        let o: Account = serde_json::from_str(old).unwrap();
        assert_eq!((o.base_url.as_ref(), o.region.as_ref(), o.project.as_ref()), (None, None, None));
        assert!(o.check().is_ok());
        assert_eq!(serde_json::to_value(&o).unwrap(), serde_json::from_str::<serde_json::Value>(old).unwrap(), "written back as read");

        // Each kind carries exactly its parameters and its kind of secret.
        let mut gw = acct("Gateway", 1, 11);
        gw.kind = Kind::Gateway;
        assert_eq!(gw.check().unwrap_err().0, "Anthropic-compatible gateway: give its Base URL");
        gw.base_url = Some(BaseUrl::parse("https://gateway.example.com").unwrap());
        assert!(gw.check().is_ok());
        gw.region = Some(Region::parse(Kind::Bedrock, "eu-west-1").unwrap());
        assert!(gw.check().unwrap_err().0.contains("takes no AWS region"));
        let mut br = acct("Bedrock", 2, 12);
        br.kind = Kind::Bedrock;
        br.region = Some(Region::parse(Kind::Vertex, "europe-west1").unwrap());
        assert!(br.check().unwrap_err().0.starts_with("an AWS region is"), "a Vertex region on a Bedrock account");
        br.region = Some(Region::parse(Kind::Bedrock, "eu-west-1").unwrap());
        br.secret = SecretAt::GcloudOnMac;
        assert!(br.check().unwrap_err().0.contains("Bedrock API key"));
        br.secret = SecretAt::Reference { reference: Reference::parse("op://vault/item/field").unwrap() };
        assert!(br.check().is_ok());
        let mut vx = acct("Vertex", 3, 13);
        vx.kind = Kind::Vertex;
        vx.project = Some(Project::parse("example-project").unwrap());
        vx.region = Some(Region::parse(Kind::Vertex, "global").unwrap());
        assert!(vx.check().unwrap_err().0.contains(GCLOUD_WORDS), "Vertex in the Keychain");
        vx.secret = SecretAt::GcloudOnMac;
        assert!(vx.check().is_ok());
        let json = serde_json::to_value(&vx).unwrap();
        assert_eq!((&json["secret"], &json["project"], &json["region"]), (&serde_json::json!({ "at": "gcloud_on_mac" }), &serde_json::json!("example-project"), &serde_json::json!("global")));
        assert!(json.get("base_url").is_none());
        assert_eq!(serde_json::from_value::<Account>(json.clone()).unwrap(), vx);
        let mut bad = json;
        bad["project"] = "Not A Project".into();
        assert!(serde_json::from_value::<Account>(bad).is_err(), "a bad parameter in the file is refused on read");
        for (k, p) in [(Kind::OpenaiApiKey, Provider::Openai), (Kind::GeminiApiKey, Provider::Google)] {
            let mut o = acct("Other vendor", 4, 14);
            o.kind = k;
            assert!(o.check().unwrap_err().0.contains("is not a kind of Anthropic account"), "{k}");
            o.provider = p;
            assert!(o.check().is_ok(), "{k}");
        }

        // The order is kept and a move shifts the others.
        let mut list = vec![acct("c", 5, 1), acct("a", 1, 3), acct("b", 1, 4)];
        renumber(&mut list);
        let labels = |l: &[Account]| l.iter().map(|a| a.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&list), ["a", "b", "c"]);
        assert_eq!(list.iter().map(|a| a.position).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(next_position(&list), 3);
        let c = list[2].id.clone();
        move_to(&mut list, &c, 0).unwrap();
        assert_eq!(labels(&list), ["c", "a", "b"]);
        move_to(&mut list, &c, 99).unwrap();
        assert_eq!(labels(&list), ["a", "b", "c"]);
        assert_eq!(list.iter().map(|a| a.position).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(move_to(&mut list, &AccountId::new(), 0).is_err());
        assert_eq!(next_position(&[]), 0);
    }
}
