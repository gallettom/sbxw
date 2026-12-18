//! Everything sbxw keeps on the host, in one place.
//!
//! The old layout grew a file per concern (`<name>.workspace`,
//! `<name>.model-migrated`, `threads/<name>.json`, `pending-hosts`, …) and two
//! teardown paths that enumerated them by hand, one forgetting `env/<name>/`.
//! Here a sandbox is **one record**, `state/sandboxes/<name>.json`, and
//! forgetting it is one call.
//!
//! Every write goes to a temporary file renamed over the target, so a crash
//! leaves the previous version; files are `0600` in `0700` directories, since a
//! record holds the sandbox's agent token.
//!
//! A record missing from the new layout is rebuilt from the old files on first
//! read, so sandboxes created by an older sbxw keep their workspace, threads
//! and model migration.
//!
//! Keyed by `SandboxRef`. Local files stay where they always were; a remote
//! host's go under `state/hosts/<host>/`, with the same layout inside
//! (`sandboxes/<name>.json`, `kits/<name>-volumes/`, …).

use anyhow::{Context, Result};
use sbxw_core::hosts::HostAlias;
use sbxw_core::{HostName, SandboxName, SandboxRef};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Where everything lives. Built once, passed down; tests point it at a temp dir.
#[derive(Clone, Debug)]
pub struct Paths {
    /// `~/.sbxw`
    pub root: PathBuf,
    /// Where chat sandboxes get their empty workspace. `/tmp`, not the OS temp
    /// dir: on macOS that is `/var/folders/…`, which Docker Desktop does not
    /// share by default.
    pub chat_root: PathBuf,
}

impl Paths {
    pub fn from_home() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        Self {
            root: home.join(".sbxw"),
            chat_root: PathBuf::from("/tmp/sbxw-chat"),
        }
    }

    pub fn under(dir: &Path) -> Self {
        Self {
            root: dir.join(".sbxw"),
            chat_root: dir.join("chat"),
        }
    }

    pub fn state(&self) -> PathBuf {
        self.root.join("state")
    }
    /// The daemon's own files: pid, log.
    pub fn run(&self) -> PathBuf {
        self.root.join("run")
    }
    pub fn daemon_pid(&self) -> PathBuf {
        self.run().join("daemon.pid")
    }
    pub fn daemon_log(&self) -> PathBuf {
        self.run().join("daemon.log")
    }
    /// Where a host's sandboxes are filed: `state/` itself for this machine
    /// (the layout every older sbxw wrote), `state/hosts/<host>/` for another.
    pub fn host_state(&self, host: &HostName) -> PathBuf {
        if host.is_local() {
            self.state()
        } else {
            self.state().join("hosts").join(host.as_str())
        }
    }
    fn hosts(&self) -> PathBuf {
        self.state().join("hosts")
    }
    fn sandboxes(&self, host: &HostName) -> PathBuf {
        self.host_state(host).join("sandboxes")
    }
    /// Helper folders for carves, on a sandbox's host: `carve/empty` (laid
    /// read-only over a soft carve) and `carve/<sandbox>/stub` (the primary
    /// folder of a sandbox whose workspace is split). Never in a workspace.
    pub fn carve(&self) -> PathBuf {
        self.root.join("carve")
    }
    pub fn plans(&self) -> PathBuf {
        self.state().join("plans")
    }
    /// `state/kits/<name>-volumes/`: **not** removed with the sandbox. sbx
    /// keeps volume storage after `rm` and reattaches it to the same name
    /// created with the same kit, so the kit has to be there, unchanged.
    pub fn volumes_kit(&self, sb: impl Into<SandboxRef>) -> PathBuf {
        let sb = sb.into();
        self.host_state(&sb.host).join("kits").join(format!("{}-volumes", sb.name))
    }
    /// Where the bundled kits are written out: stable, because sbx keeps a
    /// kit's path and re-resolves it on every container swap.
    pub fn kits(&self) -> PathBuf {
        self.root.join("kits")
    }
    /// Downloads the bundled kits share between sandboxes (read-only in them).
    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }
    /// The voice concierge's models, one folder each (see `svc::voice`).
    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }
    /// The names to hide in what is dictated (see `sbxw_core::anonymise`):
    /// the person's own file, read each time, absent until they write it.
    pub fn anonymise(&self) -> PathBuf {
        self.root.join("anonymise.toml")
    }
    /// The person's prices per model, for the estimated cost of a Codex
    /// sandbox (see `sbxw_core::codex_usage`): their own file, read each
    /// time, absent until they write it. Never in a workspace.
    pub fn prices(&self) -> PathBuf {
        self.root.join("prices.toml")
    }
    /// The skills the person kept from a sandbox, one folder each: data on
    /// the host, installed in new sandboxes by the kit below.
    pub fn my_skills(&self) -> PathBuf {
        self.root.join("skills")
    }
    /// `state/kits/sbxw-my-skills/`: one kit for every sandbox, rewritten when
    /// a skill is kept or dropped. sbx re-reads it on a container swap, so an
    /// older sandbox picks up the new list then too.
    pub fn my_skills_kit(&self) -> PathBuf {
        self.state().join("kits").join(sbxw_core::my_skills::KIT_NAME)
    }
    /// Documents `sbxw env run` derives for one sandbox.
    pub fn env_dir(&self, sb: impl Into<SandboxRef>) -> PathBuf {
        let sb = sb.into();
        self.host_state(&sb.host).join("env").join(sb.name.as_str())
    }
    /// A chat sandbox's empty workspace. Chats are made on this machine.
    pub fn chat_workspace(&self, name: &SandboxName) -> PathBuf {
        self.chat_root.join(name.as_str())
    }
    fn templates(&self) -> PathBuf {
        self.state().join("templates.json")
    }

    /// A host's automatic templates: an image lives on the host that built
    /// it, so each host keeps its own list. For this machine it is
    /// [`Paths::templates`] itself, so local storage is unchanged.
    fn templates_of(&self, host: &HostName) -> PathBuf {
        self.host_state(host).join("templates.json")
    }
    /// The model accounts of Setup (T-37). Never a secret's value.
    pub fn accounts(&self) -> PathBuf {
        self.state().join("accounts.json")
    }
    fn favourites(&self) -> PathBuf {
        self.state().join("favourites.json")
    }
    fn ssh_refreshed(&self) -> PathBuf {
        self.state().join("ssh-refreshed.json")
    }
    fn pairings(&self) -> PathBuf {
        self.state().join("embed-pairings.json")
    }
    fn pending_hosts(&self) -> PathBuf {
        self.state().join("pending-hosts")
    }
    /// The host-access grants a person approved, per config file (see
    /// `sbxw_core::consent`). Under the state directory, never in a
    /// workspace: the agent must not be able to approve for the person.
    pub fn approved_grants(&self) -> PathBuf {
        self.state().join("approved-grants.json")
    }
}

/// The key a config file's approvals are filed under: its canonical absolute
/// path, so `./sbxw.toml` and the same file named another way share one.
pub fn grant_key(path: &Path) -> String {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().into_owned()
}

/// The refusal [`Store::check_grants`] returns, if `e` is one.
pub fn needs_approval(e: &anyhow::Error) -> Option<&sbxw_core::consent::NeedsApproval> {
    e.chain().find_map(|c| c.downcast_ref())
}

/// Which repo a thread works in, the model it was first opened on, and the
/// reasoning effort its plan gave it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadRecord {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// `claude --effort`, as the approved plan said; absent: the default.
    /// Read back through `Effort::parse`, so a hand-edited value never
    /// reaches the command line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// A session in the main checkout, beside the main agent, rather than in
    /// a worktree of its own: no worktree, no branch, the same files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_worktree: bool,
}

/// A directory mounted beside the workspace, at the same path inside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountRecord {
    pub path: PathBuf,
    pub readonly: bool,
    /// Where it is inside the sandbox when that is not `path` (a folder
    /// added with a path of its own there). `sbx umount` needs it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Added to the existing sandbox (`sbx mount`, its Folders dialog)
    /// rather than at creation: what that dialog may remove.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
}

impl MountRecord {
    /// The folder as the mount grammars spell it (`sbx create`, `sbx mount`,
    /// `sbx umount`, the consent line).
    pub fn folder(&self) -> sbxw_core::config::Workspace {
        sbxw_core::config::Workspace { path: self.path.to_string_lossy().into_owned(), target: self.target.clone(), readonly: self.readonly }
    }

    /// Where it is inside the sandbox.
    pub fn inside(&self) -> PathBuf {
        self.target.as_ref().map(PathBuf::from).unwrap_or_else(|| self.path.clone())
    }
}

/// The carves a sandbox was created with: mounts are fixed at creation, so a
/// change to them is a recreate.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CarveRecord {
    /// `sbxw.toml`'s carves as `consent::carve_lines` writes them.
    pub file: Vec<String>,
    /// The create dialog's carves, kept for a recreate.
    pub extra: Vec<sbxw_core::config::Carve>,
    /// The main workspace's real path when it was split (the primary mount is
    /// then a stub, and the agent starts in an absolute folder).
    pub split: Option<String>,
}

impl SandboxRecord {
    /// What `sbx run --workdir` is given: the config's `workdir`, made absolute
    /// when the main workspace is split (a relative one would be read against
    /// the stub).
    pub fn attach_workdir(&self, cfg_workdir: &str) -> String {
        match self.carve.as_ref().and_then(|c| c.split.as_deref()) {
            Some(main) => sbxw_core::carve::absolute_workdir(main, cfg_workdir),
            None => cfg_workdir.to_string(),
        }
    }
}

/// Everything sbxw knows about one sandbox.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SandboxRecord {
    /// The host directory it was created on.
    #[serde(default)]
    pub workspace: Option<PathBuf>,
    /// The `sbxw.toml` it was brought up with — its `env`, model and policy.
    #[serde(default)]
    pub config: Option<PathBuf>,
    /// That config as it was parsed at the last bring-up: what every later
    /// attach, thread and panel runs with. The file itself is the agent's to
    /// edit, so it is never read again until a person runs `sbxw up`. `None`
    /// for a record older than this field: the daemon's config stands in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_snapshot: Option<Box<sbxw_core::config::Config>>,
    /// A throwaway chat sandbox: its workspace is deleted with it.
    #[serde(default)]
    pub chat: bool,
    /// The agent it was created with, fixed for its life. Claude Code is
    /// not written: a record from before this field reads as Claude Code and
    /// is written back as it was. A record alone does not say what a sandbox
    /// made outside sbxw runs: see `App::kind_of`.
    #[serde(default, skip_serializing_if = "sbxw_core::agent_kind::AgentKind::is_default")]
    pub agent: sbxw_core::agent_kind::AgentKind,
    /// The agent token installed in it.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub threads: BTreeMap<String, ThreadRecord>,
    /// The repos mounted beside the workspace at creation, the only moment
    /// sbx applies them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<MountRecord>,
    /// The carves it was created with; `None` for one made without any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carve: Option<CarveRecord>,
    /// Kit references sbxw applied — at creation or by `kit add` — so a
    /// bring-up never re-applies one (each `kit add` recreates the container).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kits: Vec<String>,
    /// Kits sbx refused to add to this existing sandbox (they need a
    /// recreate), each as `<content fingerprint>@<sbx version> <reference>`:
    /// not tried again until the kit or sbx changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kits_refused: Vec<String>,
    /// Kits sbx would add only once the person approves the permissions they
    /// ask for, in the same form as `kits_refused`: not handed to `sbx kit add`
    /// again (the answer needs a terminal) until the kit or sbx changes, or
    /// the kit shows in the sandbox because the person approved it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kits_awaiting: Vec<String>,
    /// The sbx that created it, as `sbx inspect` says (`v0.51.0`); `""` when
    /// inspect said nothing, i.e. an sbx older than 0.51 made it. Asked once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_sbx: Option<String>,
    /// Created for Remote Control: sbxw never signs its agent in — no OAuth
    /// kit, no auth variables — so it logs in to claude.ai itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote_control: bool,
    /// Its agent starts with `--chrome` (Claude in Chrome), asked for in the
    /// create dialog or by `sbxw up --chrome`; `chrome` in sbxw.toml does the
    /// same without this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chrome: bool,
    /// A remote sandbox's status the last time its host answered: what it
    /// is listed with while the host is unreachable. Never set for this
    /// machine's sandboxes, so their records are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    /// Its main session was put in lead mode by the person (Team on), and
    /// which conversation: how a leader is found again after a daemon
    /// restart (see `svc::plans`). `None` in a record older than this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<LeadRecord>,
}

/// A sandbox's lead, as it is kept on disk.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LeadRecord {
    /// When the person turned the team on.
    pub since_ms: u64,
    /// The agent session (Claude Code's `session_id`) that was the main
    /// session then: the only one a restarted daemon makes lead again.
    /// `None` until the daemon has seen it; a lead without it is not
    /// restored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The last time a live terminal of the daemon was bound to it: a lead
    /// left unbound for [`LEAD_UNBOUND_MAX_MS`] after that is dropped.
    pub bound_ms: u64,
    /// The agent process that leads (`<pid>:<start>`, as the hooks and the
    /// relay server report it): a conversation resumed in a second process
    /// keeps its `session_id`, so the session alone cannot tell the lead
    /// from a copy of it. `None` until known (a record from before this
    /// field, a hook that does not say).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proc: Option<String>,
    /// That process's Claude Code session name, when known: its threads'
    /// `SendMessage` address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// How long a lead stays on disk with no terminal bound to it.
pub const LEAD_UNBOUND_MAX_MS: u64 = 7 * 24 * 3600 * 1000;

#[derive(Debug)]
pub struct Store {
    pub paths: Paths,
    lock: Mutex<()>,
    tokens: Mutex<HashMap<String, SandboxRef>>,
}

fn restrict(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

/// Write `bytes` to `path` through a private temporary file and a rename.
/// The temporary file is the writer's own (pid and a random part): two
/// threads writing one file at once never share it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("a file needs a directory")?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    restrict(dir, 0o700);
    let tmp = dir.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id(),
        sbxw_core::ids::random_hex(4)
    ));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    restrict(&tmp, 0o600);
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

impl Store {
    pub fn open(paths: Paths) -> Self {
        let store = Self {
            paths,
            lock: Mutex::new(()),
            tokens: Mutex::new(HashMap::new()),
        };
        store.index_tokens();
        store
    }

    fn record_path(&self, sb: &SandboxRef) -> PathBuf {
        self.paths.sandboxes(&sb.host).join(format!("{}.json", sb.name))
    }

    /// The hosts that have a directory of records: this machine, then every
    /// `state/hosts/<host>/` whose name is a valid host.
    fn hosts(&self) -> Vec<HostName> {
        let mut out = vec![HostName::local()];
        let mut remote: Vec<HostName> = std::fs::read_dir(self.paths.hosts())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| HostName::parse(e.file_name().to_str()?).ok())
            .filter(|h| !h.is_local())
            .collect();
        remote.sort();
        out.extend(remote);
        out
    }

    /// The refs with a record on `host`, by file name.
    fn records_of(&self, host: &HostName) -> Vec<SandboxRef> {
        std::fs::read_dir(self.paths.sandboxes(host))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension()? != "json" {
                    return None;
                }
                let name = SandboxName::parse(p.file_stem()?.to_str()?).ok()?;
                Some(SandboxRef::new(host.clone(), name))
            })
            .collect()
    }

    fn index_tokens(&self) {
        let mut idx = HashMap::new();
        for host in self.hosts() {
            for sb in self.records_of(&host) {
                let rec: SandboxRecord = read_json(&self.record_path(&sb));
                if let Some(t) = rec.token {
                    idx.insert(t, sb);
                }
            }
        }
        *self.tokens.lock().unwrap() = idx;
    }

    /// The record, rebuilt from the old layout when there is no new one.
    pub fn get(&self, sb: impl Into<SandboxRef>) -> SandboxRecord {
        let sb = sb.into();
        let path = self.record_path(&sb);
        if path.exists() {
            return read_json(&path);
        }
        if sb.is_local() {
            return self.legacy(&sb.name);
        }
        SandboxRecord::default()
    }

    pub fn exists(&self, sb: impl Into<SandboxRef>) -> bool {
        let sb = sb.into();
        self.record_path(&sb).exists()
            || (sb.is_local() && self.paths.state().join(format!("{}.workspace", sb.name)).exists())
    }

    /// Change a record and write it back.
    pub fn update<T>(&self, sb: impl Into<SandboxRef>, f: impl FnOnce(&mut SandboxRecord) -> T) -> Result<T> {
        let sb = sb.into();
        let _guard = self.lock.lock().unwrap();
        let mut rec = self.get(&sb);
        let before_token = rec.token.clone();
        let out = f(&mut rec);
        write_atomic(&self.record_path(&sb), &serde_json::to_vec_pretty(&rec)?)?;
        if rec.token != before_token {
            let mut idx = self.tokens.lock().unwrap();
            if let Some(old) = before_token {
                idx.remove(&old);
            }
            if let Some(new) = &rec.token {
                idx.insert(new.clone(), sb);
            }
        }
        Ok(out)
    }

    /// The sandbox a presented agent token belongs to.
    ///
    /// The index is a cache of the records on disk, which another process may
    /// have changed (the CLI mints a token under `--no-web`, `sbxw rm` forgets
    /// one): a hit is confirmed against the record, and a miss or a mismatch
    /// re-reads the records once.
    pub fn sandbox_for_token(&self, token: &str) -> Option<SandboxRef> {
        let lookup = |s: &Self| {
            let idx = s.tokens.lock().unwrap();
            idx.iter()
                .find(|(t, _)| sbxw_core::ids::same_secret(t, token))
                .map(|(_, name)| name.clone())
        };
        let confirmed = |sb: &SandboxRef| {
            self.get(sb).token.is_some_and(|t| sbxw_core::ids::same_secret(&t, token))
        };
        match lookup(self) {
            Some(n) if confirmed(&n) => Some(n),
            _ => {
                self.index_tokens();
                lookup(self).filter(|n| confirmed(n))
            }
        }
    }

    /// This sandbox's token, minted on first use.
    pub fn token(&self, sb: impl Into<SandboxRef>) -> Result<String> {
        let sb = sb.into();
        if let Some(t) = self.get(&sb).token {
            return Ok(t);
        }
        self.update(&sb, |r| r.token.get_or_insert_with(sbxw_core::ids::agent_token).clone())
    }

    pub fn workspace(&self, sb: impl Into<SandboxRef>) -> Option<PathBuf> {
        self.get(sb).workspace
    }

    /// The chat workspace this sandbox owns — its own directory under the chat
    /// root, named after it. A duplicate of a chat sandbox points at the
    /// source's directory and is not a chat any more. Only a local sandbox
    /// has one.
    pub fn chat_workspace(&self, sb: impl Into<SandboxRef>) -> Option<PathBuf> {
        let sb = sb.into();
        if !sb.is_local() {
            return None;
        }
        self.workspace(&sb)
            .filter(|w| w.starts_with(&self.paths.chat_root))
            .filter(|w| w.file_name().is_some_and(|n| n == sb.name.as_str()))
    }

    /// Everything kept about a sandbox, gone. Best effort: the sandbox is
    /// already removed when this runs.
    pub fn forget(&self, sb: impl Into<SandboxRef>) {
        let sb = sb.into();
        let _guard = self.lock.lock().unwrap();
        if let Some(t) = self.get(&sb).token {
            self.tokens.lock().unwrap().remove(&t);
        }
        let _ = std::fs::remove_dir_all(self.paths.env_dir(&sb));
        let _ = std::fs::remove_file(self.record_path(&sb));
        if sb.is_local() {
            let s = self.paths.state();
            let name = &sb.name;
            for file in [
                s.join(format!("{name}.workspace")),
                s.join(format!("{name}.model-migrated")),
                s.join("threads").join(format!("{name}.json")),
            ] {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    /// Every sandbox that has a record, local ones first, each host sorted.
    pub fn names(&self) -> Vec<SandboxRef> {
        let mut out = Vec::new();
        for host in self.hosts() {
            let mut refs = self.records_of(&host);
            refs.sort();
            out.extend(refs);
        }
        out
    }

    /// A record rebuilt from the files an older sbxw wrote (local only: no
    /// older sbxw knew another host).
    fn legacy(&self, name: &SandboxName) -> SandboxRecord {
        let s = self.paths.state();
        let workspace = std::fs::read_to_string(s.join(format!("{name}.workspace")))
            .ok()
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
            .map(PathBuf::from);
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Old {
            Repo(String),
            Full(ThreadRecord),
        }
        let threads: BTreeMap<String, Old> = read_json(&s.join("threads").join(format!("{name}.json")));
        let chat = workspace
            .as_ref()
            .is_some_and(|w| w.starts_with(&self.paths.chat_root) && w.file_name().is_some_and(|n| n == name.as_str()));
        SandboxRecord {
            workspace,
            config: None,
            config_snapshot: None,
            chat,
            token: None,
            agent: Default::default(),
            mounts: vec![],
            threads: threads
                .into_iter()
                .map(|(k, v)| {
                    let rec = match v {
                        Old::Repo(repo) => ThreadRecord { repo, ..Default::default() },
                        Old::Full(r) => r,
                    };
                    (k, rec)
                })
                .collect(),
            kits: vec![],
            kits_refused: vec![],
            kits_awaiting: vec![],
            carve: None,
            remote_control: false,
            chrome: false,
            created_by_sbx: None,
            last_status: None,
            lead: None,
        }
    }

    /// The automatic templates (`template = "auto"`), one per kit list.
    pub fn templates(&self) -> Vec<sbxw_core::templates::Record> {
        read_json(&self.paths.templates())
    }

    pub fn set_templates(&self, list: &[sbxw_core::templates::Record]) -> Result<()> {
        write_atomic(&self.paths.templates(), &serde_json::to_vec_pretty(list)?)
    }

    /// [`Store::templates`] of one host; `local` is the same list.
    pub fn templates_of(&self, host: &HostName) -> Vec<sbxw_core::templates::Record> {
        read_json(&self.paths.templates_of(host))
    }

    pub fn set_templates_of(&self, host: &HostName, list: &[sbxw_core::templates::Record]) -> Result<()> {
        write_atomic(&self.paths.templates_of(host), &serde_json::to_vec_pretty(list)?)
    }

    /// The stored model accounts, in the person's order. The global
    /// claude.ai sign-in is not among them. A file that does not read is an
    /// error, not an empty list: writing over it would lose the records and
    /// leave their Keychain items behind.
    pub fn accounts(&self) -> Result<Vec<sbxw_core::accounts::Account>> {
        let path = self.paths.accounts();
        let raw = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let mut list: Vec<sbxw_core::accounts::Account> =
            serde_json::from_str(&raw).with_context(|| format!("{} does not read as a list of accounts; fix or move it", path.display()))?;
        sbxw_core::accounts::sort(&mut list);
        Ok(list)
    }

    /// Change the accounts under the store's lock: renumbered (0, 1, 2… in
    /// their order) and written atomically, only when `f` succeeds.
    pub fn update_accounts<R>(&self, f: impl FnOnce(&mut Vec<sbxw_core::accounts::Account>) -> Result<R>) -> Result<R> {
        let _guard = self.lock.lock().unwrap();
        let mut list = self.accounts()?;
        let r = f(&mut list)?;
        sbxw_core::accounts::renumber(&mut list);
        write_atomic(&self.paths.accounts(), &serde_json::to_vec_pretty(&list)?)?;
        Ok(r)
    }

    pub fn favourites(&self) -> Vec<String> {
        read_json(&self.paths.favourites())
    }

    pub fn set_favourites(&self, list: &[String]) -> Result<()> {
        write_atomic(&self.paths.favourites(), &serde_json::to_vec_pretty(list)?)
    }

    /// The sbx version `sbx setup ssh` last ran with through sbxw; `None`
    /// when it never did. See `sbxw_sbx::ssh_refresh_due`.
    pub fn ssh_refreshed_at(&self) -> Option<String> {
        read_json(&self.paths.ssh_refreshed())
    }

    pub fn set_ssh_refreshed_at(&self, sbx_version: &str) -> Result<()> {
        write_atomic(&self.paths.ssh_refreshed(), &serde_json::to_vec(&Some(sbx_version))?)
    }

    pub fn pairings(&self) -> BTreeMap<String, String> {
        read_json(&self.paths.pairings())
    }

    pub fn set_pairings(&self, p: &BTreeMap<String, String>) -> Result<()> {
        write_atomic(&self.paths.pairings(), &serde_json::to_vec_pretty(p)?)
    }

    /// Aliases a daemon could not write, parked for `sbxw hosts sync`. Same
    /// `<ip>\t<hostname>` lines as the hosts block, readable by eye.
    pub fn pending_hosts(&self) -> Vec<HostAlias> {
        std::fs::read_to_string(self.paths.pending_hosts())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut p = l.split_whitespace();
                Some(HostAlias::new(p.nth(1)?, l.split_whitespace().next()?))
            })
            .collect()
    }

    pub fn park_hosts(&self, aliases: &[HostAlias]) -> Result<()> {
        let mut all = self.pending_hosts();
        for a in aliases.iter().filter(|a| !a.hostname.is_empty()) {
            if !all.contains(a) {
                all.push(a.clone());
            }
        }
        let body: String = all.iter().map(|a| format!("{}\t{}\n", a.ip, a.hostname)).collect();
        write_atomic(&self.paths.pending_hosts(), body.as_bytes())
    }

    pub fn clear_pending_hosts(&self) {
        let _ = std::fs::remove_file(self.paths.pending_hosts());
    }

    /// Write the volumes kit for `name`, rewritten only when its list changed
    /// (a rewrite is another kit to sbx, whose storage it would not find).
    pub fn write_volumes_kit(&self, sb: impl Into<SandboxRef>, paths: &[String]) -> Result<PathBuf> {
        let dir = self.paths.volumes_kit(sb);
        let spec = sbxw_core::kits::volumes_kit_spec(paths);
        let file = dir.join("spec.yaml");
        if std::fs::read_to_string(&file).ok().as_deref() != Some(spec.as_str()) {
            write_atomic(&file, spec.as_bytes())?;
        }
        Ok(dir)
    }

    /// The local sandbox names sbxw wrote a volumes kit for, sorted: the
    /// folder outlives the sandbox, so a removed one is still named here.
    pub fn volumes_kit_names(&self) -> Vec<SandboxName> {
        let dir = self.paths.host_state(&HostName::local()).join("kits");
        let mut out: Vec<SandboxName> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("spec.yaml").is_file())
            .filter_map(|e| SandboxName::parse(e.file_name().to_str()?.strip_suffix("-volumes")?).ok())
            .collect();
        out.sort();
        out
    }

    /// The paths sbxw's volumes kit for `sb` declares; empty when it wrote none.
    pub fn volumes_kit_paths(&self, sb: impl Into<SandboxRef>) -> Vec<String> {
        std::fs::read_to_string(self.paths.volumes_kit(sb).join("spec.yaml")).map(|s| sbxw_core::kits::volumes_kit_paths(&s)).unwrap_or_default()
    }

    /// Delete the volumes kit of `sb`: only once sbx lists no volume for the
    /// name and no sandbox has it (`svc::volumes`). True when one was there.
    pub fn remove_volumes_kit(&self, sb: impl Into<SandboxRef>) -> bool {
        let dir = self.paths.volumes_kit(sb);
        dir.is_dir() && std::fs::remove_dir_all(dir).is_ok()
    }

    /// Every config file's approved grant lines.
    pub fn all_approved_grants(&self) -> BTreeMap<String, Vec<String>> {
        read_json(&self.paths.approved_grants())
    }

    /// Whether the person approved every line of `checked` for the config
    /// filed under `key`, counting `approved_now` (the lines they just said
    /// yes to). If so, the approvals are recorded: the new lines are added and
    /// any line no longer in `all` (the file's whole grant list) is dropped, so
    /// a grant removed and later put back is asked about again. If not, the
    /// error is a [`NeedsApproval`](sbxw_core::consent::NeedsApproval) with the
    /// lines still to approve.
    pub fn check_grants(&self, key: &str, all: &[String], checked: &[String], approved_now: &[String]) -> Result<()> {
        use sbxw_core::consent::{new_grants, restored, NeedsApproval, CARVE_PREFIX};
        let _guard = self.lock.lock().unwrap();
        let mut book = self.all_approved_grants();
        let before = book.get(key).cloned().unwrap_or_default();
        // A carve dropped or weakened in the file is checked against the whole
        // list even by a partial check: it hands access back.
        let mut new = new_grants(checked, &before);
        let gave_back = restored(all, &before);
        new.extend(gave_back.iter().cloned());
        let missing = new_grants(&new, approved_now);
        if !missing.is_empty() {
            return Err(NeedsApproval { config: key.to_string(), grants: new }.into());
        }
        // The carves now in the file are recorded as they are (adding or
        // strengthening one asks nothing); the restored lines are not kept.
        let carves = all.iter().filter(|g| g.starts_with(CARVE_PREFIX)).cloned();
        let mut after: Vec<String> = before
            .iter()
            .filter(|g| all.contains(g))
            .cloned()
            .chain(new.into_iter().filter(|g| !gave_back.contains(g)))
            .chain(carves)
            .collect();
        after.sort();
        after.dedup();
        if after == before {
            return Ok(());
        }
        if after.is_empty() {
            book.remove(key);
        } else {
            book.insert(key.to_string(), after);
        }
        write_atomic(&self.paths.approved_grants(), &serde_json::to_vec_pretty(&book)?)
    }

    /// Forget what was approved for `key`: its next bring-up asks again.
    /// Whether there was anything to forget.
    pub fn revoke_grants(&self, key: &str) -> Result<bool> {
        let _guard = self.lock.lock().unwrap();
        let mut book = self.all_approved_grants();
        if book.remove(key).is_none() {
            return Ok(false);
        }
        write_atomic(&self.paths.approved_grants(), &serde_json::to_vec_pretty(&book)?)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ssh_refresh_is_remembered_by_sbx_version() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::open(Paths::under(d.path()));
        assert_eq!(store.ssh_refreshed_at(), None);
        store.set_ssh_refreshed_at("0.54.0").unwrap();
        assert_eq!(store.ssh_refreshed_at().as_deref(), Some("0.54.0"));
    }

    /// Two writers of one file at once each land whole: neither renames the
    /// other's half-written temporary file, nor fails on it gone.
    #[test]
    fn concurrent_atomic_writes_of_one_file_each_land_whole() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("state").join("plans.json");
        let writers: Vec<_> = (0..8)
            .map(|w| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for i in 0..200 {
                        let body = serde_json::to_vec(&serde_json::json!({ "w": w, "i": i, "pad": "x".repeat(4096 * (w + 1)) })).unwrap();
                        write_atomic(&path, &body).unwrap();
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let w = v["w"].as_u64().unwrap() as usize;
        assert_eq!(v["pad"].as_str().unwrap().len(), 4096 * (w + 1), "a whole write");
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 1, "no temporary file left behind: {left:?}");
    }

    fn r(raw: &str) -> SandboxRef {
        SandboxRef::parse(raw).unwrap()
    }

    fn store() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(Paths::under(d.path()));
        (d, s)
    }

    fn v(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn a_new_grant_is_refused_then_approved_once() {
        let (d, s) = store();
        let key = "/p/sbxw.toml";
        let mount = v(&["mount (read-write): /data"]);
        let e = s.check_grants(key, &mount, &mount, &[]).unwrap_err();
        assert_eq!(needs_approval(&e).unwrap().grants, mount);
        // Approving another line than the one shown approves nothing.
        let e = s.check_grants(key, &mount, &mount, &v(&["mount (read-write): /other"])).unwrap_err();
        assert_eq!(needs_approval(&e).unwrap().grants, mount);
        assert!(s.all_approved_grants().is_empty());
        s.check_grants(key, &mount, &mount, &mount).unwrap();
        s.check_grants(key, &mount, &mount, &[]).unwrap();
        // A second grant asks for that one only; dropping one asks nothing.
        let two = v(&["mount (read-write): /data", "network: x.com"]);
        let e = s.check_grants(key, &two, &two, &[]).unwrap_err();
        assert_eq!(needs_approval(&e).unwrap().grants, v(&["network: x.com"]));
        s.check_grants(key, &[], &[], &[]).unwrap();
        // …and the dropped one is forgotten, so putting it back asks again.
        assert!(s.check_grants(key, &mount, &mount, &[]).is_err());
        // The file is private, under the state directory.
        let f = s.paths.approved_grants();
        assert!(f.starts_with(d.path().join(".sbxw/state")));
        s.check_grants(key, &mount, &mount, &mount).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(s.all_approved_grants()[key], mount);
    }

    #[test]
    fn dropping_a_carve_asks_but_adding_one_does_not() {
        let (_d, s) = store();
        let key = "/p/sbxw.toml";
        let carve = v(&["carve: /p/x (none, strict)"]);
        s.check_grants(key, &carve, &carve, &[]).unwrap();
        assert_eq!(s.all_approved_grants()[key], carve, "recorded without a question");
        let e = s.check_grants(key, &[], &[], &[]).unwrap_err();
        let shown = needs_approval(&e).unwrap().grants.clone();
        assert_eq!(shown, v(&["access restored: /p/x (was: no access, strict)"]));
        // Approving a different line approves nothing; the right one does.
        assert!(s.check_grants(key, &[], &[], &v(&["x"])).is_err());
        s.check_grants(key, &[], &[], &shown).unwrap();
        assert!(!s.all_approved_grants().contains_key(key), "the restored line is not kept");
        s.check_grants(key, &[], &[], &[]).unwrap();
    }

    #[test]
    fn a_partial_check_keeps_the_other_lines_and_revoke_forgets() {
        let (_d, s) = store();
        let key = "/p/sbxw.toml";
        let all = v(&["listener: web_addr = 0.0.0.0:7681", "network: x.com"]);
        s.check_grants(key, &all, &all, &all).unwrap();
        // The CLI checks only the daemon's keys, against the whole list.
        s.check_grants(key, &all, &all[..1], &[]).unwrap();
        assert_eq!(s.all_approved_grants()[key], all);
        assert!(s.revoke_grants(key).unwrap());
        assert!(!s.revoke_grants(key).unwrap());
        assert!(s.check_grants(key, &all, &all, &[]).is_err());
    }

    #[test]
    fn a_grant_key_is_the_canonical_path() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("sbxw.toml"), "").unwrap();
        let canon = std::fs::canonicalize(d.path().join("sbxw.toml")).unwrap();
        assert_eq!(grant_key(&d.path().join("./sbxw.toml")), canon.to_string_lossy());
    }

    #[test]
    fn a_record_round_trips_and_indexes_its_token() {
        let (_d, s) = store();
        s.update(r("myapp"), |r| r.workspace = Some("/w".into())).unwrap();
        let t = s.token(r("myapp")).unwrap();
        assert_eq!(s.token(r("myapp")).unwrap(), t, "minted once");
        assert_eq!(s.sandbox_for_token(&t).unwrap(), r("myapp"));
        assert!(s.sandbox_for_token("sbxw_nope").is_none());
        let reopened = Store::open(s.paths.clone());
        assert_eq!(reopened.sandbox_for_token(&t).unwrap(), r("myapp"));
        // A record an sbxw before `kits_awaiting` wrote remembers no kit
        // waiting for approval, and keeps what it had.
        std::fs::write(s.record_path(&r("old")), r#"{"workspace":"/w/old","kits_refused":["abc@v0.53.0 /k"]}"#).unwrap();
        let old = s.get(r("old"));
        assert_eq!(old.kits_refused, ["abc@v0.53.0 /k"], "an old record keeps its refusals");
        assert!(old.kits_awaiting.is_empty(), "an old record reads as nothing awaiting approval");
        // The agent: a record from before the field reads as Claude Code and
        // is written back without it, byte for byte; Codex is written and
        // read back.
        use sbxw_core::agent_kind::AgentKind;
        assert_eq!(old.agent, AgentKind::Claude, "an old record is Claude Code's");
        s.update(r("old"), |_| {}).unwrap();
        let before = std::fs::read_to_string(s.record_path(&r("old"))).unwrap();
        assert!(!before.contains("agent"), "Claude Code is not written: {before}");
        s.update(r("old"), |r| r.agent = AgentKind::Claude).unwrap();
        assert_eq!(std::fs::read_to_string(s.record_path(&r("old"))).unwrap(), before, "written back unchanged");
        s.update(r("cx"), |r| r.agent = AgentKind::Codex).unwrap();
        let written = std::fs::read_to_string(s.record_path(&r("cx"))).unwrap();
        assert!(written.contains(r#""agent": "codex""#) || written.contains(r#""agent":"codex""#), "{written}");
        assert_eq!(Store::open(s.paths.clone()).get(r("cx")).agent, AgentKind::Codex, "and read back");
        std::fs::write(s.record_path(&r("odd")), r#"{"workspace":"/w","agent":"gemini"}"#).unwrap();
        assert_eq!(s.get(r("odd")).agent, AgentKind::Claude, "a record that does not read is an empty one, as any other");
    }

    #[test]
    fn a_token_another_process_minted_or_forgot_is_seen() {
        let (_d, daemon) = store();
        let cli = Store::open(daemon.paths.clone());
        let t = cli.token(r("myapp")).unwrap();
        assert_eq!(daemon.sandbox_for_token(&t).unwrap(), r("myapp"), "minted elsewhere");
        cli.forget(r("myapp"));
        assert!(daemon.sandbox_for_token(&t).is_none(), "forgotten elsewhere");
    }

    #[test]
    fn forgetting_removes_every_trace() {
        let (_d, s) = store();
        let t = s.token(r("myapp")).unwrap();
        std::fs::create_dir_all(s.paths.env_dir(r("myapp"))).unwrap();
        s.write_volumes_kit(r("myapp"), &["/home/agent/.npm".into()]).unwrap();
        s.forget(r("myapp"));
        assert!(!s.exists(r("myapp")));
        assert!(!s.paths.env_dir(r("myapp")).exists());
        assert!(s.sandbox_for_token(&t).is_none());
        assert!(s.paths.volumes_kit(r("myapp")).join("spec.yaml").exists(), "sbx reattaches the volumes to the same kit");
        // The kits sbxw wrote are listed by name, the removed sandbox's included, a remote host's never.
        s.write_volumes_kit(r("api"), &["/data".into(), "/home/agent/.npm".into()]).unwrap();
        s.write_volumes_kit(r("box~far"), &["/data".into()]).unwrap();
        let names: Vec<String> = s.volumes_kit_names().iter().map(|n| n.to_string()).collect();
        assert_eq!(names, ["api", "myapp"]);
        assert_eq!(s.volumes_kit_paths(r("api")), ["/data", "/home/agent/.npm"]);
        assert!(s.volumes_kit_paths(r("none")).is_empty());
        assert!(s.remove_volumes_kit(r("api")) && !s.remove_volumes_kit(r("api")));
        assert_eq!(s.volumes_kit_names().len(), 1);
    }

    #[test]
    fn an_old_layout_is_read_back() {
        let (_d, s) = store();
        let st = s.paths.state();
        std::fs::create_dir_all(st.join("threads")).unwrap();
        std::fs::write(st.join("myapp.workspace"), "/w/myapp\n").unwrap();
        std::fs::write(
            st.join("threads/myapp.json"),
            r#"{"api":"backend","ui":{"repo":"","model":"claude-opus-5-5"}}"#,
        )
        .unwrap();
        let r = s.get(r("myapp"));
        assert_eq!(r.workspace.as_deref(), Some(Path::new("/w/myapp")));
        assert_eq!(r.threads["api"].repo, "backend");
        assert_eq!(r.threads["ui"].model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(r.threads["ui"].effort, None, "a record from before efforts has none");
    }

    #[test]
    fn files_are_private() {
        let (_d, s) = store();
        s.token(r("myapp")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = s.record_path(&r("myapp"));
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
            let d = f.parent().unwrap();
            assert_eq!(std::fs::metadata(d).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }

    #[test]
    fn chat_workspaces_are_their_own_directory() {
        let (_d, s) = store();
        let own = s.paths.chat_workspace(&r("chat-1").name);
        s.update(r("chat-1"), |r| r.workspace = Some(own.clone())).unwrap();
        s.update(r("dup"), |r| r.workspace = Some(own.clone())).unwrap();
        assert_eq!(s.chat_workspace(r("chat-1")), Some(own));
        assert_eq!(s.chat_workspace(r("dup")), None);
    }

    #[test]
    fn a_remote_sandbox_is_filed_under_its_host() {
        let (_d, s) = store();
        let local = r("myapp");
        let remote = r("buildbox~myapp");
        s.update(&local, |r| r.workspace = Some("/w/local".into())).unwrap();
        s.update(&remote, |r| r.workspace = Some("/w/remote".into())).unwrap();
        let st = s.paths.state();
        assert!(st.join("sandboxes/myapp.json").exists(), "local layout unchanged");
        assert!(st.join("hosts/buildbox/sandboxes/myapp.json").exists());
        assert_eq!(s.workspace(&local).as_deref(), Some(Path::new("/w/local")));
        assert_eq!(s.workspace(&remote).as_deref(), Some(Path::new("/w/remote")), "same name, separate record");
        assert_eq!(s.names(), vec![local.clone(), remote.clone()], "local first, then each host");

        let t = s.token(&remote).unwrap();
        assert_eq!(s.sandbox_for_token(&t), Some(remote.clone()));
        let reopened = Store::open(s.paths.clone());
        assert_eq!(reopened.sandbox_for_token(&t), Some(remote.clone()), "indexed from the host's directory");

        std::fs::create_dir_all(s.paths.env_dir(&remote)).unwrap();
        assert!(st.join("hosts/buildbox/env/myapp").exists());

        s.forget(&remote);
        assert!(!s.exists(&remote));
        assert!(!st.join("hosts/buildbox/env/myapp").exists());
        assert!(s.sandbox_for_token(&t).is_none());
        assert!(s.exists(&local), "forgetting the remote one leaves the local one");
        assert_eq!(s.chat_workspace(&remote), None);
    }

    #[test]
    fn templates_are_kept_per_host_and_local_is_unchanged() {
        use sbxw_core::templates::Record;
        let (d, s) = store();
        let rec = |tag: &str| Record { tag: tag.into(), sbx: "1".into(), sbxw: "1".into(), kits: vec![], created_at: 0, content: String::new(), used_at: 0 };
        let box_ = HostName::parse("buildbox").unwrap();
        s.set_templates(&[rec("local")]).unwrap();
        s.set_templates_of(&box_, &[rec("remote")]).unwrap();
        assert_eq!(s.templates()[0].tag, "local");
        assert_eq!(s.templates_of(&HostName::local())[0].tag, "local");
        assert_eq!(s.templates_of(&box_)[0].tag, "remote");
        assert!(d.path().join(".sbxw/state/templates.json").exists());
        assert!(d.path().join(".sbxw/state/hosts/buildbox/templates.json").exists());
        assert!(s.templates_of(&HostName::parse("other").unwrap()).is_empty());

        // The model accounts (T-37) live beside templates.json, in the
        // person's order, written whole and private; a file that does not
        // read is refused rather than taken as empty.
        use sbxw_core::accounts::{Account, AccountId, Kind, Provider, Reference, SecretAt};
        let acct = |label: &str, position| Account {
            id: AccountId::new(),
            label: label.into(),
            provider: Provider::Anthropic,
            kind: Kind::ApiKey,
            position,
            may_propose: false,
            added_at: 1,
            secret: SecretAt::Reference { reference: Reference::parse("op://vault/item/field").unwrap() },
            base_url: None,
            region: None,
            project: None,
        };
        assert!(s.accounts().unwrap().is_empty(), "no file: no account");
        s.update_accounts(|l| {
            l.extend([acct("second", 7), acct("first", 3)]);
            Ok(())
        })
        .unwrap();
        let file = d.path().join(".sbxw/state/accounts.json");
        let got = s.accounts().unwrap();
        assert_eq!(got.iter().map(|a| (a.label.as_str(), a.position)).collect::<Vec<_>>(), [("first", 0), ("second", 1)]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(s.update_accounts(|_| -> Result<()> { anyhow::bail!("refused") }).is_err());
        assert_eq!(s.accounts().unwrap().len(), 2, "a refused change writes nothing");
        std::fs::write(&file, "{ not json").unwrap();
        assert!(format!("{:#}", s.accounts().unwrap_err()).contains("accounts.json does not read"));
        assert!(s.update_accounts(|l| { l.clear(); Ok(()) }).is_err(), "a broken file is never written over");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[test]
    fn local_tilde_is_the_local_record() {
        let (_d, s) = store();
        s.update(r("local~myapp"), |r| r.chat = true).unwrap();
        assert!(s.paths.state().join("sandboxes/myapp.json").exists());
        assert!(s.get(r("myapp")).chat);
    }

    #[test]
    fn pending_hosts_accumulate_without_duplicates() {
        let (_d, s) = store();
        s.park_hosts(&[HostAlias::new("a.local", "127.0.0.1")]).unwrap();
        s.park_hosts(&[HostAlias::new("a.local", "127.0.0.1"), HostAlias::new("b.local", "127.0.0.2")]).unwrap();
        assert_eq!(s.pending_hosts().len(), 2);
        s.clear_pending_hosts();
        assert!(s.pending_hosts().is_empty());
    }
}
