//! Model accounts (T-37, increment I2a): the accounts a person keeps in
//! Setup, in an order they set. Nothing here chooses an account for a
//! sandbox yet; that is increment I2b.
//!
//! Closed lists, in the style of [`crate::Effort`]: a provider (only
//! Anthropic today), the kinds of account each provider has, and where an
//! account's secret lives. Adding a provider is one [`Provider`] variant and
//! its [`Kind`] variants, nothing else.
//!
//! **Never a value.** An [`Account`] names where its secret is (the macOS
//! Keychain item sbxw made, or a reference the person typed) and never holds
//! the secret or an sbx placeholder. A key the person types is an
//! [`ApiKey`]: it has no `Serialize`, its `Debug` prints nothing of it, and
//! no error built here quotes it.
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
// Providers and kinds

/// Who serves the model. One variant per provider; its kinds say how.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Anthropic,
}

impl Provider {
    pub const ALL: [Provider; 1] = [Provider::Anthropic];

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Anthropic => "Anthropic",
        }
    }

    /// This provider's kinds, in the order the add form lists them.
    pub fn kinds(self) -> impl Iterator<Item = Kind> {
        Kind::ALL.into_iter().filter(move |k| k.provider() == self)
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
    Bedrock,
    Vertex,
    /// Another Anthropic-compatible endpoint.
    Gateway,
    /// A second claude.ai subscription for one sandbox.
    SecondClaudeAi,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::ClaudeAi, Kind::ApiKey, Kind::Bedrock, Kind::Vertex, Kind::Gateway, Kind::SecondClaudeAi];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ClaudeAi => "claude_ai",
            Kind::ApiKey => "api_key",
            Kind::Bedrock => "bedrock",
            Kind::Vertex => "vertex",
            Kind::Gateway => "gateway",
            Kind::SecondClaudeAi => "second_claude_ai",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, AccountError> {
        let raw = raw.trim();
        Self::ALL.into_iter().find(|k| k.as_str() == raw).ok_or_else(|| err("not a kind of account"))
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::ClaudeAi => "claude.ai sign-in",
            Kind::ApiKey => "API key",
            Kind::Bedrock => "Amazon Bedrock",
            Kind::Vertex => "Google Vertex AI",
            Kind::Gateway => "Anthropic-compatible gateway",
            Kind::SecondClaudeAi => "Second claude.ai subscription",
        }
    }

    pub fn provider(self) -> Provider {
        match self {
            Kind::ClaudeAi | Kind::ApiKey | Kind::Bedrock | Kind::Vertex | Kind::Gateway | Kind::SecondClaudeAi => Provider::Anthropic,
        }
    }

    /// Whether a person may add one now, or the one-line reason it is
    /// greyed out.
    pub fn addable(self) -> Result<(), &'static str> {
        match self {
            Kind::ApiKey => Ok(()),
            Kind::ClaudeAi => Err("sbx's own sign-in is always the first account; there is only one."),
            Kind::Bedrock => Err("Comes in a later version of sbxw."),
            Kind::Vertex => Err("Comes in a later version of sbxw."),
            Kind::Gateway => Err("Comes in a later version of sbxw."),
            Kind::SecondClaudeAi => Err("Not possible with sbx 0.54: its proxy uses the one claude.ai sign-in for every sandbox."),
        }
    }

    /// Billed per request: such an account is not proposed unless the person
    /// says so.
    pub fn pay_per_use(self) -> bool {
        !matches!(self, Kind::ClaudeAi | Kind::SecondClaudeAi)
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
    let region_ok = {
        let r: Vec<&str> = region.split('-').collect();
        r.len() >= 3
            && r[0].len() == 2
            && r[..r.len() - 1].iter().all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()))
            && r[r.len() - 1].bytes().all(|b| b.is_ascii_digit())
            && !r[r.len() - 1].is_empty()
    };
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
}

impl Account {
    /// A record read back (or about to be written) holds together: its kind
    /// is its provider's and may be added, its label has the label's shape.
    pub fn check(&self) -> Result<(), AccountError> {
        if self.kind.provider() != self.provider {
            return Err(err(format!("{} is not a kind of {} account", self.kind.label(), self.provider.label())));
        }
        self.kind.addable().map_err(|why| err(format!("{}: {why}", self.kind.label())))?;
        label(&self.label)?;
        Ok(())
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

        // The closed lists: every kind has a provider, a label and a word
        // that reads back; only API keys can be added today, the others say why.
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.as_str()).unwrap(), k);
            assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
            assert!(Provider::ALL.contains(&k.provider()));
        }
        assert!(Kind::parse("openai").is_err());
        let addable: Vec<Kind> = Kind::ALL.into_iter().filter(|k| k.addable().is_ok()).collect();
        assert_eq!(addable, vec![Kind::ApiKey]);
        assert!(Kind::SecondClaudeAi.addable().unwrap_err().contains("sbx 0.54"));
        assert_eq!(Provider::Anthropic.kinds().count(), Kind::ALL.len());
        assert!(!default_may_propose(Kind::ApiKey), "an API key is billed per use: off by default");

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
