//! Model accounts (T-37, increment I2a): listed, added, edited, reordered
//! and removed from Setup. Nothing here changes how a sandbox is created or
//! which credential it uses; that is increment I2b.
//!
//! **The secret.** An account's secret (an API key, a Bedrock API key, a
//! gateway's token) lives in one of two places, per account:
//!
//! - the macOS login Keychain, as a generic password sbxw writes with the
//!   system's own `/usr/bin/security` (service [`KEYCHAIN_SERVICE`], account
//!   the account's id). The value reaches `security` on stdin only: its
//!   interactive mode (`security -i`) reads the whole command from stdin,
//!   so the key is never in any process's argv (`ps`);
//! - a reference the person typed (1Password `op://`, an AWS Secrets
//!   Manager ARN), stored as text for `sbx secret set --ref` later.
//!
//! A Google Vertex AI account keeps no secret here: when a sandbox uses it
//! (a later increment), the token comes from gcloud on the person's Mac.
//!
//! The secret never reaches a file sbxw writes, a log line, an error, an HTTP
//! answer or argv. The list says only whether a Keychain item is there,
//! asked without reading its value. [`Keychain::read`] reads it back for
//! the daemon's own use (I2b hands it to `sbx secret set --sandbox` on
//! stdin); no route calls it.
//!
//! The routes are the person's own clicks in Setup: the UI router only. No
//! agent, relay, Jarvis or phone route lists or changes an account.

use crate::app::App;
use anyhow::{anyhow, bail, Context, Result};
use sbxw_core::accounts::{self, Account, AccountId, BaseUrl, Kind, Param, Project, Reference, Region, Secret, SecretAt, KEYCHAIN_SERVICE};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// What `security` answers when the item is not there
/// (`errSecItemNotFound`).
const NOT_FOUND: i32 = 44;
/// A locked Keychain asks the person in a dialog: time to answer it.
const SECURITY_WAIT: Duration = Duration::from_secs(90);
/// The longest command line handed to `security -i`, in bytes, its line end
/// included. NOT VERIFIED on a real Mac: `security -i` is believed to read
/// each line into a buffer of about 1024 bytes, so a longer line would be
/// cut, storing a truncated secret and running the rest as a second command
/// (whose error could quote a piece of the secret). A longer secret is
/// refused before `security` runs; a reference holds it instead.
pub const SECURITY_LINE_MAX: usize = 1000;
/// The refusal of a secret whose line passes [`SECURITY_LINE_MAX`]: it names
/// no part of the value.
pub const TOO_LONG_WORDS: &str = "This secret is too long for the macOS Keychain tool: keep it by reference instead.";
/// What a store that did not keep the secret says, whatever `security`
/// printed: its stderr could hold a piece of the value.
pub const NOT_KEPT_WORDS: &str = "the Keychain did not keep the secret";

/// Where the Keychain is reached: macOS's own `security`, or nothing on a
/// host that has none. Tests put a fake here.
#[derive(Clone, Debug)]
pub struct Keychain {
    bin: Option<PathBuf>,
}

impl Keychain {
    pub fn system() -> Self {
        Keychain { bin: sbxw_core::sysbin::security() }
    }

    /// A fake `security` (tests), or none.
    pub fn at(bin: Option<PathBuf>) -> Self {
        Keychain { bin }
    }

    pub fn available(&self) -> bool {
        self.bin.is_some()
    }

    fn bin(&self) -> Result<&PathBuf> {
        self.bin.as_ref().ok_or_else(|| anyhow!(sbxw_core::sysbin::NO_KEYCHAIN))
    }

    /// Run `security` with `args`, `stdin` written then closed. Its output is
    /// returned to the caller only; nothing of it is logged here.
    async fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<std::process::Output> {
        use tokio::io::AsyncWriteExt;
        let mut cmd = tokio::process::Command::new(self.bin()?);
        cmd.args(args)
            .stdin(if stdin.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() })
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().context("could not run the Keychain's security tool")?;
        if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(bytes).await.context("could not hand the command to security")?;
            pipe.shutdown().await.ok();
        }
        tokio::time::timeout(SECURITY_WAIT, child.wait_with_output())
            .await
            .map_err(|_| anyhow!("the Keychain did not answer in {} s (is a Keychain dialog waiting on screen?)", SECURITY_WAIT.as_secs()))?
            .context("security stopped unexpectedly")
    }

    /// Whether `key`'s command line for `security -i` stays within
    /// [`SECURITY_LINE_MAX`]. The callers refuse before [`Keychain::store`]
    /// with [`TOO_LONG_WORDS`]; `store` checks it again.
    pub fn fits(id: &AccountId, key: &Secret) -> bool {
        store_line(id, key).len() <= SECURITY_LINE_MAX
    }

    /// Store `key` as the account's item, replacing one already there. The
    /// key goes on stdin, inside the command `security -i` reads: never in
    /// argv. Its alphabet is closed ([`Secret::parse`]), so the line stays
    /// one word per argument with no quoting. No error of this function
    /// holds anything `security` printed.
    pub async fn store(&self, id: &AccountId, key: &Secret) -> Result<()> {
        let line = store_line(id, key);
        if line.len() > SECURITY_LINE_MAX {
            bail!(TOO_LONG_WORDS);
        }
        // The item before, to tell a replacement that failed (the old item
        // kept, left as it is) from a wrong item (removed below).
        let before = self.read_raw(id).await.ok().flatten();
        let out = self.run(&["-i"], Some(line.as_bytes())).await?;
        drop(line);
        drop(out);
        // `security -i` may exit 0 after a command failed, and an item
        // already there (a key being replaced) would still be found: the
        // item holding THIS key afterwards is the only answer.
        match self.read_raw(id).await {
            Ok(Some(kept)) if kept == key.expose() => Ok(()),
            Ok(kept) => {
                // A cut or otherwise wrong item is not left behind.
                if kept.is_some() && kept != before {
                    let _ = self.remove(id).await;
                }
                bail!(NOT_KEPT_WORDS)
            }
            Err(e) => Err(e.context("the secret was handed to the Keychain, but reading the item back failed")),
        }
    }

    /// Whether the account's item is there, asked without its value
    /// (`find-generic-password` with neither `-w` nor `-g`).
    pub async fn present(&self, id: &AccountId) -> Result<bool> {
        let out = self.run(&["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", id.as_str()], None).await?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(NOT_FOUND) => Ok(false),
            _ => bail!("the Keychain could not be asked: {}", String::from_utf8_lossy(&out.stderr).trim()),
        }
    }

    /// The account's secret, of the shape its `kind` keeps, for the daemon's
    /// own use (increment I2b hands it to `sbx secret set --sandbox` on
    /// stdin). `None` when there is no item. No route calls this: there is no
    /// way to read a secret back from sbxw.
    pub async fn read(&self, id: &AccountId, kind: Kind) -> Result<Option<Secret>> {
        let Some(raw) = self.read_raw(id).await? else { return Ok(None) };
        // Never the value in the error: it did not pass the secret's shape.
        Secret::parse(kind, &raw).map(Some).map_err(|_| anyhow!("the Keychain item of {id} does not hold a {}", kind.secret_text().map_or("secret", |t| t.label)))
    }

    /// The item's text as `security` prints it, without its line end.
    async fn read_raw(&self, id: &AccountId) -> Result<Option<String>> {
        let out = self.run(&["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", id.as_str(), "-w"], None).await?;
        match out.status.code() {
            Some(0) => {
                let raw = String::from_utf8(out.stdout).map_err(|_| anyhow!("the Keychain item of {id} is not text"))?;
                Ok(Some(raw.trim_end_matches('\n').to_string()))
            }
            Some(NOT_FOUND) => Ok(None),
            // Not its stderr: a store reads back through here, and nothing
            // `security` printed goes into a store's error.
            code => bail!("the Keychain could not be read (security exited with {})", code.map_or("a signal".to_string(), |c| c.to_string())),
        }
    }

    /// Delete the account's item; one already gone is fine.
    pub async fn remove(&self, id: &AccountId) -> Result<()> {
        let out = self.run(&["delete-generic-password", "-s", KEYCHAIN_SERVICE, "-a", id.as_str()], None).await?;
        match out.status.code() {
            Some(0) | Some(NOT_FOUND) => Ok(()),
            _ => bail!("the Keychain item could not be removed: {}", String::from_utf8_lossy(&out.stderr).trim()),
        }
    }
}

/// The command `security -i` reads to store `key`: the only place the
/// secret is written out, handed to `security` on stdin and dropped.
fn store_line(id: &AccountId, key: &Secret) -> String {
    format!("add-generic-password -U -s {KEYCHAIN_SERVICE} -a {} -w {}\n", id.as_str(), key.expose())
}

/// The accounts' share of the App: the Keychain it reaches, and one change at
/// a time (a change runs `security`, then writes the file).
pub struct Runtime {
    pub keychain: Mutex<Keychain>,
    pub(crate) changing: tokio::sync::Mutex<()>,
}

impl Runtime {
    /// The system's Keychain; in this crate's tests none, so no test run on
    /// a Mac ever touches the person's Keychain (a test sets a fake).
    pub fn new() -> Self {
        #[cfg(not(test))]
        let keychain = Keychain::system();
        #[cfg(test)]
        let keychain = Keychain::at(None);
        Runtime { keychain: Mutex::new(keychain), changing: tokio::sync::Mutex::new(()) }
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

/// A refusal (the request as asked cannot be honoured), or a failure below
/// (the Keychain, the disk). Neither ever carries a key.
#[derive(Debug)]
pub enum AccountError {
    Refused(String),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for AccountError {
    fn from(e: anyhow::Error) -> Self {
        AccountError::Failed(e)
    }
}

impl From<accounts::AccountError> for AccountError {
    fn from(e: accounts::AccountError) -> Self {
        AccountError::Refused(e.0)
    }
}

fn refused(s: impl Into<String>) -> AccountError {
    AccountError::Refused(s.into())
}

/// The add form. `key` (whichever secret the kind keeps) is never logged
/// and dropped once in the Keychain.
#[derive(Deserialize, Default)]
pub struct AddForm {
    pub label: String,
    pub kind: String,
    /// `keychain` (the default) or `reference`; `gcloud` (or nothing) for a
    /// kind that keeps no secret.
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub may_propose: Option<bool>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

/// An edit: each field given is changed, the others kept; the kind never
/// changes. A `key` replaces the Keychain item (and moves a reference
/// account to the Keychain); a `reference` replaces the reference (and
/// removes a Keychain item); a parameter is checked as the kind's.
#[derive(Deserialize, Default)]
pub struct EditForm {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub may_propose: Option<bool>,
    #[serde(default)]
    pub position: Option<usize>,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

/// Where a form puts the secret: the Keychain with this secret, or this reference.
enum Target {
    Keychain(Secret),
    Reference(Reference),
}

/// The words for a secret that is missing, by kind: "paste the Bedrock API key".
fn secret_label(kind: Kind) -> &'static str {
    match kind.secret() {
        Some(accounts::SecretKind::BedrockKey) => "Bedrock API key",
        Some(accounts::SecretKind::GatewayToken) => "gateway token",
        _ => "API key",
    }
}

fn target(kind: Kind, at: Option<&str>, key: Option<&str>, reference: Option<&str>, keychain: &Keychain) -> Result<Option<Target>, AccountError> {
    let key = key.filter(|k| !k.trim().is_empty());
    let reference = reference.filter(|r| !r.trim().is_empty());
    if kind.secret().is_none() {
        // Vertex: nothing to keep. A screen that says `gcloud` says so too.
        return match (at.map(str::trim).filter(|a| !a.is_empty()), key, reference) {
            (None | Some("gcloud"), None, None) => Ok(None),
            _ => Err(refused(format!("{} keeps no secret in sbxw: {}", kind.label(), accounts::GCLOUD_WORDS))),
        };
    }
    let at = match at.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => Some(a),
        None if key.is_some() => Some("keychain"),
        None if reference.is_some() => Some("reference"),
        None => None,
    };
    match (at, key, reference) {
        (None, ..) => Ok(None),
        (Some("keychain"), _, Some(_)) | (Some("reference"), Some(_), _) => Err(refused("give either a key for the Keychain or a reference, not both")),
        (Some("keychain"), key, None) => {
            if !keychain.available() {
                return Err(refused(sbxw_core::sysbin::NO_KEYCHAIN));
            }
            let key = key.ok_or_else(|| refused(format!("paste the {}: it is stored in the macOS Keychain", secret_label(kind))))?;
            Ok(Some(Target::Keychain(Secret::parse(kind, key)?)))
        }
        (Some("reference"), None, reference) => {
            let r = reference.ok_or_else(|| refused("type the reference: op://vault/item/field, or an AWS Secrets Manager ARN"))?;
            Ok(Some(Target::Reference(Reference::parse(r)?)))
        }
        (Some(_), ..) => Err(refused("a key is kept in the Keychain or named by a reference")),
    }
}

/// The parameters a form gives, each checked as `kind`'s; an empty field is
/// not given. A parameter the kind does not take is refused.
struct Params {
    base_url: Option<BaseUrl>,
    region: Option<Region>,
    project: Option<Project>,
}

fn params(kind: Kind, base_url: Option<&str>, region: Option<&str>, project: Option<&str>) -> Result<Params, AccountError> {
    fn given(v: Option<&str>) -> Option<&str> {
        v.map(str::trim).filter(|v| !v.is_empty())
    }
    let (b, r, p) = (given(base_url), given(region), given(project));
    for (param, v) in [(Param::BaseUrl, b), (Param::Region, r), (Param::Project, p)] {
        if v.is_some() && !kind.params().contains(&param) {
            return Err(refused(format!("{} takes no {}", kind.label(), kind.param_text(param).label)));
        }
    }
    Ok(Params { base_url: b.map(BaseUrl::parse).transpose()?, region: r.map(|r| Region::parse(kind, r)).transpose()?, project: p.map(Project::parse).transpose()? })
}

fn same_label(list: &[Account], label: &str, except: Option<&AccountId>) -> bool {
    list.iter().any(|a| Some(&a.id) != except && a.label.to_lowercase() == label.to_lowercase())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// An account as the screens see it: never a value, never a placeholder.
/// Its parameters (not secret) are given by name, each kind's alone.
fn public(a: &Account, present: Option<bool>) -> Value {
    let secret = match &a.secret {
        SecretAt::Keychain => json!({ "at": "keychain" }),
        SecretAt::Reference { reference } => json!({ "at": "reference", "reference": reference.as_str(), "reference_kind": reference.kind() }),
        SecretAt::GcloudOnMac => json!({ "at": "gcloud", "words": accounts::GCLOUD_WORDS }),
    };
    let mut v = json!({
        "id": a.id.as_str(),
        "label": a.label,
        "provider": a.provider,
        "provider_label": a.provider.label(),
        "kind": a.kind,
        "kind_label": a.kind.label(),
        "mark": a.kind.platform().mark(),
        "mark_label": a.kind.platform().label(),
        "global": false,
        "position": a.position,
        "may_propose": a.may_propose,
        "added_at": a.added_at,
        "secret": secret,
        "secret_label": a.kind.secret_text().map(|t| t.label),
        "present": present,
    });
    for p in a.kind.params() {
        v[p.as_str()] = json!(a.param(*p));
    }
    v
}

/// What the add form needs to draw a kind without knowing it: its label
/// (and with its provider), its mark, its fields with a note each, its
/// secret's label and note (none for Vertex: what is said instead).
fn kind_row(k: Kind) -> Value {
    let fields: Vec<Value> = k
        .params()
        .iter()
        .map(|p| {
            let t = k.param_text(*p);
            json!({ "name": p.as_str(), "label": t.label, "placeholder": t.placeholder, "note": t.note })
        })
        .collect();
    json!({
        "kind": k,
        "label": k.label(),
        "full_label": k.full_label(),
        "provider": k.provider(),
        "provider_label": k.provider().label(),
        "mark": k.platform().mark(),
        "mark_label": k.platform().label(),
        "enabled": k.addable().is_ok(),
        "reason": k.addable().err(),
        "may_propose": accounts::default_may_propose(k),
        "fields": fields,
        "secret": k.secret_text().map(|t| json!({ "label": t.label, "placeholder": t.placeholder, "note": t.note })),
        "no_secret": k.no_secret(),
    })
}

impl App {
    fn keychain(&self) -> Keychain {
        self.accounts.keychain.lock().unwrap().clone()
    }

    /// `GET /api/accounts`: the global sign-in first, then the stored ones in
    /// order, each saying whether its key is there; the kinds the add form
    /// offers (greyed ones with their reason); whether the Keychain is here.
    pub async fn accounts_list(&self) -> Result<Value> {
        let list = self.store.accounts()?;
        let keychain = self.keychain();
        let mut rows = vec![json!({
            "id": accounts::GLOBAL_ID,
            "label": accounts::GLOBAL_LABEL,
            "provider": accounts::Provider::Anthropic,
            "provider_label": accounts::Provider::Anthropic.label(),
            "kind": Kind::ClaudeAi,
            "kind_label": Kind::ClaudeAi.label(),
            "mark": Kind::ClaudeAi.platform().mark(),
            "mark_label": Kind::ClaudeAi.platform().label(),
            "global": true,
            "secret": { "at": "sbx" },
        })];
        for a in &list {
            let present = match a.secret {
                // Asked without reading the value; unknown when it cannot be asked.
                SecretAt::Keychain if keychain.available() => keychain.present(&a.id).await.ok(),
                _ => None,
            };
            rows.push(public(a, present));
        }
        let kinds: Vec<Value> = accounts::Provider::ALL
            .into_iter()
            .flat_map(|p| p.kinds())
            .filter(|k| *k != Kind::ClaudeAi)
            .map(kind_row)
            .collect();
        Ok(json!({
            "accounts": rows,
            "kinds": kinds,
            "keychain": { "available": keychain.available(), "reason": (!keychain.available()).then_some(sbxw_core::sysbin::NO_KEYCHAIN) },
        }))
    }

    /// Add an account. A Keychain key is written first; the record only once
    /// the item is there (and the item removed again if the record fails).
    pub async fn account_add(&self, f: AddForm) -> Result<Value, AccountError> {
        let label = accounts::label(&f.label)?;
        let kind = Kind::parse(&f.kind)?;
        kind.addable().map_err(|why| refused(format!("{}: {why}", kind.label())))?;
        let ps = params(kind, f.base_url.as_deref(), f.region.as_deref(), f.project.as_deref())?;
        if let Some(missing) = kind.params().iter().find(|p| match p {
            Param::BaseUrl => ps.base_url.is_none(),
            Param::Region => ps.region.is_none(),
            Param::Project => ps.project.is_none(),
        }) {
            return Err(refused(format!("{}: give its {}", kind.label(), kind.param_text(*missing).label)));
        }
        let keychain = self.keychain();
        // No `at`: inferred from what was given (a key: the Keychain).
        let t = target(kind, f.at.as_deref(), f.key.as_deref(), f.reference.as_deref(), &keychain)?;
        drop(f.key);
        if t.is_none() && kind.secret().is_some() {
            return Err(refused(format!("say where the {} lives: the Keychain or a reference", secret_label(kind))));
        }
        let _one = self.accounts.changing.lock().await;
        if same_label(&self.store.accounts()?, &label, None) {
            return Err(refused(format!("an account is already called {label}")));
        }
        let id = AccountId::new();
        if let Some(Target::Keychain(key)) = &t {
            if !Keychain::fits(&id, key) {
                return Err(refused(TOO_LONG_WORDS));
            }
        }
        let secret = match t {
            Some(Target::Keychain(key)) => {
                keychain.store(&id, &key).await?;
                SecretAt::Keychain
            }
            Some(Target::Reference(reference)) => SecretAt::Reference { reference },
            None => SecretAt::GcloudOnMac,
        };
        let in_keychain = secret == SecretAt::Keychain;
        let mut rec = Account {
            id: id.clone(),
            label,
            provider: kind.provider(),
            kind,
            position: 0,
            may_propose: f.may_propose.unwrap_or(accounts::default_may_propose(kind)),
            added_at: unix_now(),
            secret,
            base_url: ps.base_url,
            region: ps.region,
            project: ps.project,
        };
        if let Err(e) = rec.check() {
            if in_keychain {
                let _ = keychain.remove(&id).await;
            }
            return Err(e.into());
        }
        let saved = self.store.update_accounts(|list| {
            rec.position = accounts::next_position(list);
            list.push(rec.clone());
            Ok(())
        });
        if let Err(e) = saved {
            if in_keychain {
                let _ = keychain.remove(&id).await;
            }
            return Err(e.into());
        }
        let at = match rec.secret {
            SecretAt::Keychain => "Keychain",
            SecretAt::Reference { .. } => "reference",
            SecretAt::GcloudOnMac => "no secret",
        };
        tracing::info!("web UI: account {id} added ({kind}, {at})");
        let present = in_keychain.then_some(true);
        Ok(public(&rec, present))
    }

    /// Edit an account: label, may-be-proposed, position, its parameters,
    /// secret or reference. The kind never changes.
    pub async fn account_edit(&self, id: &str, f: EditForm) -> Result<Value, AccountError> {
        let id = AccountId::parse(id)?;
        let keychain = self.keychain();
        let label = f.label.as_deref().map(accounts::label).transpose()?;
        let _one = self.accounts.changing.lock().await;
        let list = self.store.accounts()?;
        let old = list.iter().find(|a| a.id == id).cloned().ok_or_else(|| refused("no account has this id: it was removed, or the list is out of date"))?;
        let t = target(old.kind, f.at.as_deref(), f.key.as_deref(), f.reference.as_deref(), &keychain)?;
        drop(f.key);
        let ps = params(old.kind, f.base_url.as_deref(), f.region.as_deref(), f.project.as_deref())?;
        if let Some(l) = &label {
            if same_label(&list, l, Some(&id)) {
                return Err(refused(format!("an account is already called {l}")));
            }
        }
        if let Some(Target::Keychain(key)) = &t {
            if !Keychain::fits(&id, key) {
                return Err(refused(TOO_LONG_WORDS));
            }
        }
        let new_secret = match t {
            Some(Target::Keychain(key)) => {
                keychain.store(&id, &key).await?;
                Some(SecretAt::Keychain)
            }
            Some(Target::Reference(reference)) => Some(SecretAt::Reference { reference }),
            None => None,
        };
        let saved = self.store.update_accounts(|list| {
            if let Some(p) = f.position {
                accounts::move_to(list, &id, p).map_err(|e| anyhow!(e.0))?;
            }
            let a = list.iter_mut().find(|a| a.id == id).context("the account went away meanwhile")?;
            if let Some(l) = &label {
                a.label = l.clone();
            }
            if let Some(m) = f.may_propose {
                a.may_propose = m;
            }
            if let Some(s) = &new_secret {
                a.secret = s.clone();
            }
            if let Some(b) = &ps.base_url {
                a.base_url = Some(b.clone());
            }
            if let Some(r) = &ps.region {
                a.region = Some(r.clone());
            }
            if let Some(p) = &ps.project {
                a.project = Some(p.clone());
            }
            a.check().map_err(|e| anyhow!(e.0))?;
            Ok(a.clone())
        });
        let rec = match saved {
            Ok(r) => r,
            Err(e) => {
                // A key just written for an account that was a reference
                // would be left behind: take it back.
                if new_secret == Some(SecretAt::Keychain) && old.secret != SecretAt::Keychain {
                    let _ = keychain.remove(&id).await;
                }
                return Err(e.into());
            }
        };
        // From the Keychain to a reference: the item has no account now.
        if old.secret == SecretAt::Keychain && rec.secret != SecretAt::Keychain && keychain.available() {
            keychain.remove(&id).await.context("the account now names a reference, but its old Keychain item could not be removed")?;
        }
        tracing::info!("web UI: account {id} edited");
        let present = match rec.secret {
            SecretAt::Keychain if keychain.available() => keychain.present(&id).await.ok(),
            _ => None,
        };
        Ok(public(&rec, present))
    }

    /// Remove an account and its Keychain item. The item goes first: an
    /// account whose item could not be removed stays listed, to try again.
    pub async fn account_remove(&self, id: &str) -> Result<(), AccountError> {
        let id = AccountId::parse(id)?;
        let keychain = self.keychain();
        let _one = self.accounts.changing.lock().await;
        let old = self.store.accounts()?.into_iter().find(|a| a.id == id).ok_or_else(|| refused("no account has this id: it was removed, or the list is out of date"))?;
        if old.secret == SecretAt::Keychain && keychain.available() {
            keychain.remove(&id).await?;
        }
        self.store.update_accounts(|list| {
            list.retain(|a| a.id != id);
            Ok(())
        })?;
        tracing::info!("web UI: account {id} removed");
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! A stand-in for macOS's `security`: a shell script keeping items as
    //! files, logging each argv and each stdin, as the tests read them.

    use std::path::{Path, PathBuf};

    pub const SCRIPT: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
printf '%s\n' "$*" >> "$dir/argv.log"
if [ "$1" = "-i" ]; then
  line="$(cat)"
  printf '%s\n' "$line" >> "$dir/stdin.log"
  set -- $line
fi
cmd="$1"; shift
s=""; a=""; w=""; wflag=""
while [ $# -gt 0 ]; do
  case "$1" in
    -s) s="$2"; shift 2 ;;
    -a) a="$2"; shift 2 ;;
    -w) if [ $# -ge 2 ]; then w="$2"; shift 2; else wflag=1; shift; fi ;;
    *) shift ;;
  esac
done
item="$dir/items/$s.$a"
mkdir -p "$dir/items"
case "$cmd" in
  add-generic-password)
    # As `security -i` may: the command fails, the exit status is 0.
    if [ -f "$dir/fail-add" ]; then echo "security: SecKeychainItemModifyContent: User interaction is not allowed." >&2; exit 0; fi
    # As a line cut by a short buffer might: the item keeps the start, the
    # rest is read as a command whose error quotes it.
    if [ -f "$dir/cut-add" ]; then printf '%.16s' "$w" > "$item"; echo "security: ${w#????????????????}: unknown command" >&2; exit 0; fi
    printf '%s' "$w" > "$item"; exit 0 ;;
  find-generic-password)
    [ -f "$item" ] || { echo "security: SecKeychainSearchCopyNext: The specified item could not be found in the keychain." >&2; exit 44; }
    if [ -n "$wflag" ]; then cat "$item"; echo; else echo "keychain: \"login.keychain-db\""; fi
    exit 0 ;;
  delete-generic-password)
    [ -f "$item" ] || { echo "security: SecKeychainSearchCopyNext: The specified item could not be found in the keychain." >&2; exit 44; }
    rm -f "$item"; exit 0 ;;
esac
exit 1
"#;

    pub struct FakeSecurity {
        pub dir: PathBuf,
    }

    impl FakeSecurity {
        pub fn new(dir: &Path) -> Self {
            let dir = dir.join("fake-security");
            std::fs::create_dir_all(&dir).unwrap();
            let bin = dir.join("security");
            std::fs::write(&bin, SCRIPT).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            FakeSecurity { dir }
        }
        pub fn bin(&self) -> PathBuf {
            self.dir.join("security")
        }
        pub fn argv(&self) -> String {
            std::fs::read_to_string(self.dir.join("argv.log")).unwrap_or_default()
        }
        pub fn stdin(&self) -> String {
            std::fs::read_to_string(self.dir.join("stdin.log")).unwrap_or_default()
        }
        pub fn items(&self) -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(self.dir.join("items"))
                .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                .unwrap_or_default();
            v.sort();
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeSecurity;
    use super::*;

    /// Rule (T-37): the key reaches the fake `security` on stdin only; it is
    /// read back for the daemon's own use, the item replaced and deleted, and
    /// "not there" is an answer, not an error.
    #[tokio::test]
    async fn the_keychain_gets_the_key_on_stdin_and_never_in_argv() {
        let d = tempfile::tempdir().unwrap();
        let fake = FakeSecurity::new(d.path());
        let kc = Keychain::at(Some(fake.bin()));
        let id = AccountId::new();
        let key = Secret::parse(Kind::ApiKey, "sk-ant-api03-not-a-real-key").unwrap();
        assert!(!kc.present(&id).await.unwrap());
        assert!(kc.read(&id, Kind::ApiKey).await.unwrap().is_none());
        kc.store(&id, &key).await.unwrap();
        assert!(kc.present(&id).await.unwrap());
        assert_eq!(kc.read(&id, Kind::ApiKey).await.unwrap().unwrap().expose(), "sk-ant-api03-not-a-real-key");
        let other = Secret::parse(Kind::ApiKey, "sk-ant-api03-another-fake-one").unwrap();
        kc.store(&id, &other).await.unwrap();
        assert_eq!(kc.read(&id, Kind::ApiKey).await.unwrap().unwrap(), other, "a new key replaces the item");
        assert_eq!(fake.items(), [format!("{KEYCHAIN_SERVICE}.{id}")], "one item per account");
        assert!(!fake.argv().contains("not-a-real-key") && !fake.argv().contains("another-fake"), "a key in argv: {}", fake.argv());
        assert!(fake.argv().lines().any(|l| l == "-i"), "{}", fake.argv());
        assert!(fake.stdin().contains(&format!("add-generic-password -U -s {KEYCHAIN_SERVICE} -a {id} -w sk-ant-api03-not-a-real-key")), "{}", fake.stdin());
        // The presence check never asks for the value.
        assert!(fake.argv().lines().any(|l| l == format!("find-generic-password -s {KEYCHAIN_SERVICE} -a {id}")));
        // A replacement that fails while the old item stays is a failure,
        // not "stored" because an item is found.
        std::fs::write(fake.dir.join("fail-add"), "").unwrap();
        let third = Secret::parse(Kind::ApiKey, "sk-ant-api03-a-third-fake-one").unwrap();
        let e = format!("{:#}", kc.store(&id, &third).await.unwrap_err());
        assert_eq!(e, NOT_KEPT_WORDS, "a fixed sentence, nothing security printed");
        assert_eq!(kc.read(&id, Kind::ApiKey).await.unwrap().unwrap(), other, "the old key is still the item");
        std::fs::remove_file(fake.dir.join("fail-add")).unwrap();
        // A long gateway token (a JWT) and a Bedrock API key take the same
        // path, and read back only as their own kind's shape.
        let jwt = Secret::parse(Kind::Gateway, &format!("eyJhbGciOiJub25lIn0.{}.not-a-signature", "a".repeat(800))).unwrap();
        assert!(Keychain::fits(&id, &jwt));
        kc.store(&id, &jwt).await.unwrap();
        assert_eq!(kc.read(&id, Kind::Gateway).await.unwrap().unwrap(), jwt);
        let e = format!("{:#}", kc.read(&id, Kind::Bedrock).await.unwrap_err());
        assert_eq!(e, format!("the Keychain item of {id} does not hold a Bedrock API key"), "never the value");
        // A secret whose line passes the bound never reaches security: the
        // item stays the one before, and the refusal names none of it.
        let long = Secret::parse(Kind::Gateway, &format!("eyJhbGciOiJub25lIn0.{}.not-a-signature", "b".repeat(1500))).unwrap();
        assert!(!Keychain::fits(&id, &long));
        let stdin_before = fake.stdin();
        let e = format!("{:#}", kc.store(&id, &long).await.unwrap_err());
        assert_eq!(e, TOO_LONG_WORDS);
        assert_eq!(fake.stdin(), stdin_before, "nothing handed to security");
        assert_eq!(kc.read(&id, Kind::Gateway).await.unwrap().unwrap(), jwt);
        // A store whose item reads back cut, security quoting the rest on
        // stderr: a fixed sentence holding none of it, and no item left.
        std::fs::write(fake.dir.join("cut-add"), "").unwrap();
        let fresh = AccountId::new();
        let cut = Secret::parse(Kind::Bedrock, "ABSKnotarealbedrockkeyQmVkcm9ja0FQSUtleQ==").unwrap();
        let e = format!("{:#}", kc.store(&fresh, &cut).await.unwrap_err());
        assert_eq!(e, NOT_KEPT_WORDS);
        assert!(!e.contains("bedrockkey") && !e.contains("QmVkcm9ja"), "{e}");
        assert!(!kc.present(&fresh).await.unwrap(), "the cut item is removed");
        // The same over an item already there: the wrong item goes too.
        let e = format!("{:#}", kc.store(&id, &other).await.unwrap_err());
        assert_eq!(e, NOT_KEPT_WORDS);
        assert!(!kc.present(&id).await.unwrap(), "a cut replacement is not left behind");
        std::fs::remove_file(fake.dir.join("cut-add")).unwrap();
        kc.store(&id, &other).await.unwrap();
        kc.remove(&id).await.unwrap();
        assert!(fake.items().is_empty());
        kc.remove(&id).await.unwrap();
        // No `security` at all: a plain sentence, never a spawn of something on PATH.
        let none = Keychain::at(None);
        assert!(!none.available());
        assert_eq!(format!("{:#}", none.present(&id).await.unwrap_err()), sbxw_core::sysbin::NO_KEYCHAIN);
    }
}
