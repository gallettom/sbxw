//! Sandboxes as the UI and the CLI act on them: listing, removal with its
//! cleanup, duplicate, chats, threads, ports, policy, the env file export.

use crate::app::App;
use crate::git;
use crate::host::Host;
use crate::provision::{BringUp, Consent};
use anyhow::{anyhow, bail, Context, Result};
use sbxw_core::agent_kind::{self, AgentKind, Feature};
use sbxw_core::config::Config;
use sbxw_core::envexport;
use sbxw_core::envfile;
use sbxw_core::hosts::HostAlias;
use sbxw_core::names;
use sbxw_core::policy::{BlockedHost, PolicyView};
use sbxw_core::templates;
use sbxw_core::ports::WantedPort;
use sbxw_core::progress::Sink;
use sbxw_core::session::{SessionKey, SessionKind};
use sbxw_core::{SandboxName, SandboxRef};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How long a listing waits for a remote host's link that is still making
/// its first connection; after one failure it does not wait at all.
const LIST_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Serialize, Debug, Clone)]
pub struct SandboxItem {
    pub name: String,
    pub agent: String,
    /// The agent's name on screen: `Claude Code`, `Codex`, or for an agent
    /// sbxw does not run, `agent` as it is.
    pub agent_label: String,
    /// The features this sandbox's agent does not have, each with the
    /// sentence a refusal would give ([`lacking`]): what a screen leaves
    /// out. Empty for Claude Code.
    pub unsupported: Vec<Lacking>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// A genuine chat sandbox (its own throwaway workspace): grouped apart.
    pub chat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// Held up with nobody attached (`keep_running`, `sbx run -d`).
    pub detached: bool,
    /// Where new processes start in the sandbox, as `sbx ls` says it (sbx
    /// 0.57, `effective_working_dir`): cleaned and bounded by
    /// [`sbxw_sbx::parse_ls_json`]. Absent when sbx names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    /// Created for Remote Control: its agent logs in to claude.ai itself.
    pub remote_control: bool,
    /// Requests sbx waits for a person to decide for this sandbox (`sbx policy
    /// approval`): hosts no rule allows, a kit's host port.
    pub approvals: usize,
    /// Kits `sbx kit add` left waiting for the person's approval: a ✓ in the
    /// sidebar opens a pane where they answer sbx's prompt.
    pub kits_waiting: usize,
    /// Made by an sbx older than 0.51: it keeps running, but takes no kit
    /// until it is recreated (`sbx inspect` records no creator version).
    pub old_sbx: bool,
    /// The kits its configuration names that sbxw's record does not hold as
    /// applied, as the configuration names them ([`App::kits_pending`]): a
    /// recreation applies them. From the record alone, no sbx call. Absent
    /// when there is none, and for a sandbox on a remote host.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kits_pending: Vec<String>,
    /// sbx lists it as unusable (0.57): its status text holds that word,
    /// and nothing else is read as such. sbxw never starts it, opens a
    /// session in it or brings it up; it can be removed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unusable: bool,
    /// The advice that goes with `unusable`, one sentence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unusable_why: Option<&'static str>,
    /// On a remote host that cannot be reached since then (unix seconds):
    /// `status` is the last one seen, and actions are refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreachable_since: Option<u64>,
    /// The model the main agent session runs (an id): what the session
    /// reported, else what sbxw starts it with. Absent when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// That model's display name, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    /// What its agent sessions have cost so far, in US dollars: the sum of
    /// Claude Code's own estimates (see `SessionInfo::cost_usd`), counting
    /// every session since the daemon saw it running, ended ones included,
    /// until it stops. Absent when none reported one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// A Codex sandbox only: `tokens`, `cost_usd` (sbxw's estimate from the
    /// person's prices, `cost_usd` above being absent then), `cost_by` and
    /// `unpriced`. A Claude Code row has none of them.
    #[serde(flatten)]
    pub codex: Option<sbxw_core::codex_usage::RowCost>,
}

#[derive(Serialize)]
pub struct ThreadsView {
    pub threads: Vec<serde_json::Value>,
    pub open: usize,
    pub max: usize,
}

#[derive(Serialize)]
pub struct PolicyPanel {
    pub ok: bool,
    pub policies: PolicyView,
    pub rules: PolicyView,
    pub log: PolicyView,
    /// Hosts refused recently, one row each, from `policy log --format json`;
    /// empty when this sbx gave a table instead.
    pub blocked: Vec<BlockedHost>,
    pub configured_allow: Vec<String>,
    pub configured_deny: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub struct RenderedEnvFile {
    pub yaml: String,
    pub dest: PathBuf,
    pub dir: PathBuf,
}

/// What the create dialog asks for beyond a name and a folder.
#[derive(Default)]
pub struct CreateForm {
    /// Other repos mounted beside the workspace, as `(path, readonly)`.
    pub mounts: Vec<(String, bool)>,
    pub ports: Vec<WantedPort>,
    pub template: templates::Choice,
    pub remote_control: bool,
    /// Start the agent with `--chrome` (Claude in Chrome).
    pub chrome: bool,
    /// Host folders for kit-declared host mounts, over `kit_mounts`.
    pub kit_mounts: std::collections::BTreeMap<String, String>,
    /// The host-access grant lines the person has just approved.
    pub approved: Vec<String>,
    /// Folders kept out of the sandbox or read-only, chosen in the dialog.
    pub carve: Vec<sbxw_core::config::Carve>,
    /// The agent the person picked in the dialog. `None` (a request without
    /// the field): the daemon config's `agent`, once its grant is approved.
    pub agent: Option<AgentKind>,
}

/// A feature an agent does not have, with the core's sentence for it.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Lacking {
    pub feature: Feature,
    pub reason: String,
}

/// The features an agent of `kind` lacks, in the core's order, every word
/// from the core's lists (`Feature::ALL`, `agent_kind::refusal`). `None` is
/// an agent sbxw does not run: it lacks every one. The tooling batch is not
/// a control of any screen, so it is not listed. The one builder of
/// `unsupported`, for the create dialog's agents and for a sandbox's row.
pub fn lacking(kind: Option<AgentKind>) -> Vec<Lacking> {
    Feature::ALL
        .into_iter()
        .filter(|f| *f != Feature::ClaudeTooling)
        .filter_map(|feature| agent_kind::refusal(kind, feature).map(|reason| Lacking { feature, reason }))
        .collect()
}

/// The agents a sandbox can be created with, for the create dialog: each
/// with its name and the features it lacks ([`lacking`]), in the order of
/// `AgentKind::ALL`.
pub fn agents_offered() -> serde_json::Value {
    let rows: Vec<serde_json::Value> =
        AgentKind::ALL.into_iter().map(|kind| serde_json::json!({ "id": kind, "label": kind.label(), "unsupported": lacking(Some(kind)) })).collect();
    serde_json::Value::Array(rows)
}

/// A row's `agent_label` and `unsupported`, for a sandbox whose record is
/// `rec` and whose `sbx ls` row names `sbx_agent`: the kind is
/// [`crate::provision::existing_kind`]'s, so a row is right before any
/// listing was noted. An agent sbxw does not run keeps sbx's word as its
/// label and lacks every feature.
fn agent_row(rec: &crate::store::SandboxRecord, sbx_agent: &str) -> (String, Vec<Lacking>) {
    let kind = crate::provision::existing_kind(rec, sbx_agent);
    (kind.map_or_else(|| sbx_agent.to_string(), |k| k.label().to_string()), lacking(kind))
}

/// The create dialog's carves and mounts as the planner sees them, for the
/// preview and for creation.
pub fn carve_extras(cfg: &Config, mounts: &[(String, bool)]) -> Vec<sbxw_core::config::Workspace> {
    cfg.workspaces
        .iter()
        .filter_map(|w| sbxw_core::config::parse_workspace(w).ok())
        .chain(mounts.iter().map(|(p, ro)| sbxw_core::config::Workspace { path: p.clone(), target: None, readonly: *ro }))
        .collect()
}

impl App {
    /// Which agent a sandbox runs: what sbxw recorded at its creation, else
    /// what `sbx ls` last named for it (one made outside sbxw, or by an sbxw
    /// from before the record had the field), else Claude Code, which is
    /// what every sandbox sbxw made before then runs. `None` for an agent
    /// sbxw does not run: it has no feature of sbxw's beyond its terminal,
    /// and is never taken for Claude Code. Asks sbx nothing.
    pub fn kind_of(&self, sb: &SandboxRef) -> Option<AgentKind> {
        let rec = self.store.get(sb);
        if !rec.agent.is_default() {
            return Some(rec.agent);
        }
        match self.sbx_agents.lock().unwrap().get(sb) {
            Some(named) => AgentKind::from_sbx(named),
            None => Some(AgentKind::Claude),
        }
    }

    /// Why `sb` does not get `feature`, as the sentence to show, or `None`
    /// when its agent has it.
    pub fn unsupported(&self, sb: &SandboxRef, feature: Feature) -> Option<String> {
        agent_kind::refusal(self.kind_of(sb), feature)
    }

    /// Remember the agent each listed sandbox runs, as sbx names it.
    fn note_agents(&self, items: &[SandboxItem]) {
        let mut seen = self.sbx_agents.lock().unwrap();
        for item in items.iter().filter(|i| i.unreachable_since.is_none()) {
            if let Ok(sb) = SandboxRef::parse(&item.name) {
                seen.insert(sb, item.agent.clone());
            }
        }
    }

    /// The kits `rec`'s configuration names that the record does not hold
    /// as applied: the configuration is the one of the last bring-up (the
    /// file is not read again), and the record is what sbxw applied at
    /// creation or by `kit add`. Asks sbx nothing, so a kit applied outside
    /// sbxw counts as pending until a bring-up sees it in `sbx inspect`.
    /// Empty for a record without a configuration.
    pub fn kits_pending(&self, rec: &crate::store::SandboxRecord) -> Vec<String> {
        let Some(cfg) = &rec.config_snapshot else { return Vec::new() };
        sbxw_core::kits::pending_kits(&cfg.kits, &crate::bundled::references(&self.store.paths, &cfg.kits), &rec.kits)
    }

    pub async fn sandboxes(&self) -> Vec<SandboxItem> {
        let items = self.list_sandboxes().await;
        self.note_agents(&items);
        items
    }

    async fn list_sandboxes(&self) -> Vec<SandboxItem> {
        // Two independent `sbx` calls: run side by side, not one after the other.
        let (listed, pending) = tokio::join!(self.sbx.ls(), self.sbx.approvals());
        // Which sbx made each sandbox sbxw knows, asked of `sbx inspect` once
        // and recorded: it never changes.
        let unknown: Vec<SandboxRef> = listed
            .iter()
            .filter_map(|s| SandboxName::parse(&s.name).ok())
            .map(SandboxRef::from)
            .filter(|n| self.store.exists(n) && self.store.get(n).created_by_sbx.is_none())
            .collect();
        let asked = futures_util::future::join_all(unknown.iter().map(|n| self.sbx.inspect(&n.name))).await;
        for (n, r) in unknown.iter().zip(asked) {
            if let Ok(i) = r {
                let v = i.created_version.unwrap_or_default();
                let _ = self.store.update(n, |rec| rec.created_by_sbx = Some(v));
            }
        }
        let waiting = self.kit_approvals.lock().unwrap().clone();
        let pending = pending.unwrap_or_default();
        let infos = self.session_infos();
        // The daemon's scratch sandboxes (a template's builder, the cache's
        // filler) are nobody's to open, stop or remove while they live.
        let scratches = self.scratches.lock().unwrap().clone();
        // The ticket sync's sandbox is the daemon's too, and runs no agent.
        let scratch = |name: &str| SandboxRef::parse(name).is_ok_and(|r| scratches.contains(&r) || crate::svc::tracker_sandbox::is_sync_name(&r));
        let pending_for = |name: &str| pending.iter().filter(|a| a.sandbox == name).count();
        let waiting_for = |name: &str| SandboxRef::parse(name).ok().and_then(|r| waiting.get(&r).map(Vec::len)).unwrap_or(0);
        let mut items = listed
            .into_iter()
            .filter(|s| !scratch(&s.name))
            .map(|s| {
                // sbx lists this machine's sandboxes; one whose name sbxw would
                // refuse has no record to look up.
                let rec = SandboxName::parse(&s.name).map(|n| self.store.get(&n)).unwrap_or_default();
                let chat = SandboxName::parse(&s.name).is_ok_and(|n| self.store.chat_workspace(&n).is_some());
                (s, rec, chat)
            })
            .map(|(s, rec, chat)| {
                let (agent_label, unsupported) = agent_row(&rec, &s.agent);
                let unusable = s.is_unusable();
                SandboxItem {
                    kits_pending: self.kits_pending(&rec),
                    unusable,
                    unusable_why: unusable.then_some(sbxw_sbx::UNUSABLE_WHY),
                    approvals: pending_for(&s.name),
                    kits_waiting: waiting_for(&s.name),
                    chat,
                    old_sbx: rec.created_by_sbx.as_deref() == Some(""),
                    remote_control: rec.remote_control,
                    workspace: rec.workspace.map(|w| w.to_string_lossy().into_owned()),
                    name: s.name,
                    agent: s.agent,
                    agent_label,
                    unsupported,
                    status: s.status,
                    created_at: s.created_at,
                    detached: s.detached,
                    working_dir: s.working_dir,
                    unreachable_since: None,
                    model: None,
                    model_name: None,
                    cost_usd: None,
                    codex: None,
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
            .chain(self.remote_sandboxes().await.into_iter().filter(|i| !scratch(&i.name)))
            .map(|mut item| {
                let (model, model_name) = self.main_model(&item.name, &item.agent, &infos);
                item.model = model;
                item.model_name = model_name;
                item.cost_usd = self.sandbox_cost(&item.name);
                item
            })
            .collect::<Vec<_>>();
        self.codex_rows(&mut items);
        items
    }

    /// Every registered remote host's sandboxes, named by ref. A host that
    /// answers is asked (and what it says remembered); one that does not is
    /// listed from those records, marked unreachable.
    pub(crate) async fn remote_sandboxes(&self) -> Vec<SandboxItem> {
        let hosts = crate::remotes::load_hosts(&self.store.paths).unwrap_or_default();
        let mut out = Vec::new();
        for name in hosts.hosts.values().map(|h| h.name.clone()) {
            let Ok(r) = self.remote(&name).await else { continue };
            let known: Vec<SandboxRef> = self.store.names().into_iter().filter(|n| n.host == name).collect();
            let up = r.link.settle(LIST_WAIT).await == crate::host::link::LinkState::Up;
            // Not `Sbx::ls`, which reads a host that stopped answering as
            // "no sandboxes": that is unreachable, not empty.
            let listed = match (up, r.sbx().await) {
                (true, Ok(sbx)) => list_strict(&sbx).await.ok(),
                _ => None,
            };
            match (listed, r.down_since()) {
                (Some(list), _) => {
                    for s in list {
                        let Ok(n) = SandboxName::parse(&s.name) else { continue };
                        let sb = SandboxRef::new(name.clone(), n);
                        let rec = self.store.get(&sb);
                        if known.contains(&sb) && rec.last_status.as_deref() != Some(s.status.as_str()) {
                            let st = s.status.clone();
                            let _ = self.store.update(&sb, |r| r.last_status = Some(st));
                        }
                        let (agent_label, unsupported) = agent_row(&rec, &s.agent);
                        let unusable = s.is_unusable();
                        out.push(SandboxItem {
                            kits_pending: vec![],
                            unusable,
                            unusable_why: unusable.then_some(sbxw_sbx::UNUSABLE_WHY),
                            name: sb.to_string(),
                            agent: s.agent,
                            agent_label,
                            unsupported,
                            status: s.status,
                            workspace: rec.workspace.map(|w| w.to_string_lossy().into_owned()),
                            chat: false,
                            created_at: s.created_at,
                            detached: s.detached,
                            working_dir: s.working_dir,
                            remote_control: rec.remote_control,
                            old_sbx: rec.created_by_sbx.as_deref() == Some(""),
                            kits_waiting: self.kit_approvals.lock().unwrap().get(&sb).map(Vec::len).unwrap_or(0),
                            approvals: 0,
                            unreachable_since: None,
                            model: None,
                            model_name: None,
                            cost_usd: None,
                            codex: None,
                        });
                    }
                }
                (None, since) => {
                    let since = since.unwrap_or_else(|| crate::now_ms() / 1000);
                    for sb in known {
                        let rec = self.store.get(&sb);
                        // Not asked: what sbxw recorded it was created with.
                        let (agent_label, unsupported) = agent_row(&rec, rec.agent.sbx_agent());
                        out.push(SandboxItem {
                            kits_pending: vec![],
                            unusable: false,
                            unusable_why: None,
                            name: sb.to_string(),
                            agent: rec.agent.sbx_agent().into(),
                            agent_label,
                            unsupported,
                            status: rec.last_status.clone().unwrap_or_else(|| "unknown".into()),
                            workspace: rec.workspace.map(|w| w.to_string_lossy().into_owned()),
                            chat: false,
                            created_at: None,
                            detached: false,
                            working_dir: None,
                            remote_control: rec.remote_control,
                            old_sbx: rec.created_by_sbx.as_deref() == Some(""),
                            kits_waiting: 0,
                            approvals: 0,
                            unreachable_since: Some(since),
                            model: None,
                            model_name: None,
                            cost_usd: None,
                            codex: None,
                        });
                    }
                }
            }
        }
        out
    }

    /// Remove sandboxes and everything sbxw keeps about them: sessions, record,
    /// kit and, for a chat, its throwaway workspace. Only what sbx reports
    /// removed is forgotten; the rest is the error. Each host's are removed by
    /// that host's sbx.
    pub async fn remove(&self, names: &[SandboxRef]) -> Result<()> {
        let mut by_host: BTreeMap<sbxw_core::names::HostName, Vec<SandboxRef>> = BTreeMap::new();
        for n in names {
            by_host.entry(n.host.clone()).or_default().push(n.clone());
        }
        let mut failed: Vec<String> = Vec::new();
        let mut chats: Vec<PathBuf> = Vec::new();
        // A bring-up's kit-startup watch ends first: no look at a sandbox
        // being removed (`svc::timings`).
        for n in names {
            self.timing_stop_watch(n);
        }
        for refs in by_host.values() {
            let sbx = self.sbx_for(&refs[0]).await?;
            let bare: Vec<SandboxName> = refs.iter().map(|r| r.name.clone()).collect();
            let results = sbx.rm(&bare).await?;
            let gone: Vec<&SandboxRef> = refs.iter().filter(|n| results.iter().any(|r| r.removed && r.name == n.name.as_str())).collect();
            chats.extend(gone.iter().filter_map(|n| self.store.chat_workspace(*n)));
            for n in &gone {
                if crate::svc::jarvis_sandbox::is_jarvis_name(n) {
                    crate::svc::jarvis_sandbox::forget(&self.store.paths);
                }
                self.sessions.drop_sandbox(&n.to_string());
                self.lead_gone(n);
                self.history_forget(n);
                self.browser_forget(n);
                self.codex.lock().unwrap().forget(&n.to_string());
                self.store.forget(*n);
                // A sandbox made again under this name may run another agent.
                self.sbx_agents.lock().unwrap().remove(*n);
            }
            self.forget_remote(&gone);
            failed.extend(
                results
                    .iter()
                    .filter(|r| !r.removed)
                    .map(|r| format!("'{}': {}", r.name, r.error.as_deref().unwrap_or("not removed"))),
            );
        }
        for dir in chats {
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("could not remove chat workspace {}: {e}", dir.display());
                }
            }
        }
        if !failed.is_empty() {
            bail!("sbx could not remove {}", failed.join("; "));
        }
        Ok(())
    }

    /// A bring-up from the browser: the daemon's config, the dialog's ports,
    /// and the other repos it mounts beside the workspace as `(path, readonly)`.
    pub async fn create(self: &Arc<Self>, name: SandboxRef, path: &str, form: CreateForm, sink: Option<Sink>) -> Result<Vec<String>> {
        let CreateForm { mounts, ports: extra, template, remote_control, chrome, kit_mounts, approved, carve, agent } = form;
        // Before "already exists", which would send the person to remove it.
        if let Some(why) = crate::svc::jarvis_sandbox::reserved(&name) {
            bail!("{why}");
        }
        let path = PathBuf::from(path.trim());
        // The folders are the sandbox's host's, checked there.
        let host = self.host_for(&name).await?;
        if !matches!(host.fs.stat(&path).await?, Some(m) if m.kind == crate::host::Kind::Dir) {
            bail!("path is not a directory");
        }
        // `provision` reuses a sandbox that exists, as `sbxw up` should — but
        // this dialog's folders and modes would then be dropped in silence.
        if self.sbx_for(&name).await?.exists(&name.name).await {
            bail!("a sandbox named '{name}' already exists — pick another name, or remove it first");
        }
        let (ro, rw) = extra_mounts(&host, &path, mounts).await?;
        tracing::info!(
            "web UI: provisioning sandbox '{name}' at {} ({} read-only and {} writable repos beside it, {} extra ports)",
            path.display(),
            ro.len(),
            rw.len(),
            extra.len()
        );
        let mut cfg = self.daemon_config();
        // The agent picked in the dialog is the person's own choice and
        // stands in for the file's, which is then not asked about. Without a
        // pick the file's `agent` stays, and is a grant like the others.
        if agent.is_some() {
            cfg.agent = AgentKind::default();
        }
        // The file's grants, before the folders the person picked in the
        // dialog join them: those need no second yes.
        self.check_consent(&cfg, None, &approved)?;
        cfg.kit_mounts.extend(kit_mounts.into_iter().filter(|(_, host)| !host.trim().is_empty()));
        cfg.validate()?;
        let mut req = self.bring_up_request(name, path, cfg, extra, false, Consent::Checked(approved));
        req.ro = ro;
        req.rw = rw;
        req.template = template;
        req.remote_control = remote_control;
        req.chrome = chrome;
        req.carve = carve;
        req.agent = agent;
        self.provision(req, sink).await
    }

    /// The host mounts the daemon config's kits declare (`host-mount@1`), each
    /// with the host directory `kit_mounts` already gives it: what the create
    /// dialog offers a folder for. A kit that is not a local directory is not
    /// read, so its targets are not offered (a path typed in still works).
    pub fn declared_host_mounts(&self) -> Vec<serde_json::Value> {
        let cfg = self.daemon_config();
        let refs = crate::bundled::resolve(&self.store.paths, &cfg.kits).unwrap_or_default();
        let mut out = Vec::new();
        for (kit, dir) in cfg.kits.iter().zip(refs) {
            let Ok(spec) = std::fs::read_to_string(PathBuf::from(&dir).join("spec.yaml")) else { continue };
            for target in sbxw_core::kits::host_mount_targets(&spec) {
                let host = self.cfg.kit_mounts.get(&target).cloned().unwrap_or_default();
                out.push(serde_json::json!({ "kit": kit, "target": target, "host": host }));
            }
        }
        out
    }

    /// The automatic template as the create dialog sees it: `auto` off, or
    /// fresh, stale or missing for the daemon config's kits.
    pub fn template_status(&self) -> serde_json::Value {
        if self.cfg.template_mode() != templates::Mode::Auto {
            return serde_json::json!({ "auto": false });
        }
        let (sbx, sbxw) = self.template_versions();
        // As the bring-up applies them, sbxw's base kit first.
        let kits = sbxw_core::kits::with_base(&self.daemon_config().kits);
        let content = crate::bundled::fingerprint(&self.store.paths, &kits).unwrap_or_default();
        let now = templates::Current { sbx: &sbx, sbxw, content: &content };
        let state = templates::check(&self.store.templates(), &kits, &now);
        serde_json::json!({ "auto": true, "current": { "sbx": sbx, "sbxw": sbxw }, "template": state })
    }

    /// What the create dialog reads when it opens: [`App::template_status`],
    /// and `agents`, the agents it offers ([`agents_offered`]).
    pub fn create_defaults(&self) -> serde_json::Value {
        let mut out = self.template_status();
        if let Some(obj) = out.as_object_mut() {
            obj.insert("agents".into(), agents_offered());
        }
        out
    }

    /// Every saved template, each marked with what sbxw makes of it: the one
    /// `template` in sbxw.toml names, and the automatic ones it keeps.
    pub async fn templates(&self) -> Result<serde_json::Value> {
        let list = self.sbx.template_ls().await?;
        let records = self.store.templates();
        let configured = match self.cfg.template_mode() {
            templates::Mode::Tag(t) => Some(t),
            _ => None,
        };
        let rows: Vec<serde_json::Value> = list
            .into_iter()
            .map(|t| {
                let auto = records.iter().find(|r| r.tag == t.tag);
                serde_json::json!({
                    "tag": t.tag,
                    "size": t.size,
                    "created": t.created,
                    "configured": configured.as_deref() == Some(t.tag.as_str()),
                    "auto": auto.map(|r| serde_json::json!({ "kits": r.kits, "sbx": r.sbx, "sbxw": r.sbxw, "created_at": r.created_at })),
                })
            })
            .collect();
        Ok(serde_json::json!({ "templates": rows, "configured": configured }))
    }

    /// Snapshot a sandbox as template `tag`, its secrets taken out first
    /// (see [`App::snapshot`]). A stopped sandbox is started for it.
    pub async fn save_template(&self, name: &SandboxRef, tag: &str) -> Result<Vec<String>> {
        let tag = tag.trim();
        if tag.is_empty() || tag.starts_with('-') || tag.contains(char::is_whitespace) {
            bail!("'{tag}' is not a template tag");
        }
        let sbx = self.sbx_for(name).await?;
        let Some(row) = sbx.lookup(&name.name).await else {
            bail!("no sandbox named '{name}'");
        };
        // The one place that decides a save of an unusable sandbox: it would
        // have to be started to take its secrets out, and it never is.
        if row.is_unusable() {
            bail!("{}", sbxw_sbx::unusable_save_refusal(name.name.as_str(), tag));
        }
        // Only from Claude Code: a template must never carry a sign-in, and
        // where another agent keeps its one is not verified.
        if let Some(why) = crate::provision::template_refusal(crate::provision::existing_kind(&self.store.get(name), &row.agent), &row.agent) {
            bail!("{why}");
        }
        let mut warnings = Vec::new();
        if !row.is_running() {
            sbx.run_detached(&name.name).await.context("starting the sandbox to take its secrets out")?;
            if !sbx.wait_until_running(&name.name, std::time::Duration::from_secs(60)).await {
                bail!("'{name}' did not come up — nothing was saved");
            }
            warnings.push(format!("'{name}' was started to take its secrets out before the snapshot"));
        }
        tracing::info!("web UI: saving '{name}' as template {tag}");
        let (saved, more) = self.snapshot(name, tag, self.cfg.keep_running).await;
        warnings.extend(more);
        saved?;
        Ok(warnings)
    }

    /// Remove a template, and sbxw's record of it if it was an automatic one:
    /// the next bring-up with those kits then finds none and says so.
    pub async fn remove_template(&self, tag: &str) -> Result<()> {
        tracing::info!("web UI: removing template {tag}");
        self.sbx.template_rm(tag).await?;
        let mut records = self.store.templates();
        let before = records.len();
        records.retain(|r| r.tag != tag);
        if records.len() != before {
            self.store.set_templates(&records).context("forgetting the automatic template")?;
        }
        Ok(())
    }

    /// What a bring-up asked from inside the daemon carries: its credentials
    /// come from the daemon's own environment.
    pub fn bring_up_request(&self, name: SandboxRef, workspace: PathBuf, config: Config, extra_ports: Vec<WantedPort>, chat: bool, consent: Consent) -> BringUp {
        BringUp {
            name,
            workspace,
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config,
            extra_ports,
            chat,
            api_key: self
                .use_api_key
                .then(|| std::env::var("ANTHROPIC_API_KEY").ok())
                .flatten(),
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent,
            agent: None,
            // The daemon's own, not asked for this sandbox.
            standing_api_key: true,
        }
    }

    /// A chat's empty workspace is a folder on this machine: chats run here.
    pub fn prepare_chat_workspace(&self, name: &SandboxRef) -> Result<PathBuf> {
        if !name.is_local() {
            bail!("'{name}': chat sandboxes run on this machine only");
        }
        let dir = self.store.paths.chat_workspace(&name.name);
        std::fs::create_dir_all(&dir).with_context(|| format!("could not create chat workspace {}", dir.display()))?;
        Ok(dir)
    }

    /// A chat on the daemon's config, whose grants are checked like any
    /// file's, counting the lines in `approved`.
    pub async fn create_chat(self: &Arc<Self>, name: SandboxRef, approved: Vec<String>) -> Result<Vec<String>> {
        let ws = self.prepare_chat_workspace(&name)?;
        tracing::info!("provisioning chat sandbox '{name}' at {}", ws.display());
        let req = self.bring_up_request(name, ws, self.daemon_config(), vec![], true, Consent::Check(approved));
        self.provision(req, None).await
    }

    /// A new sandbox on the same host workspace (both see each other's edits).
    pub async fn duplicate(self: &Arc<Self>, source: &SandboxRef, new: SandboxRef) -> Result<Vec<String>> {
        let ws = self
            .store
            .workspace(source)
            .ok_or_else(|| anyhow!("no known workspace for '{source}' — it may predate this sbxw version"))?;
        if let Some(why) = crate::svc::jarvis_sandbox::reserved(&new) {
            bail!("{why}");
        }
        if new.host != source.host {
            bail!("'{new}' would be on another host than '{source}', whose workspace it shares");
        }
        if self.sbx_for(&new).await?.exists(&new.name).await {
            bail!("a sandbox named '{new}' already exists");
        }
        // The source's kind, never a file read again.
        let Some(kind) = self.kind_of(source) else {
            bail!("'{source}' runs an agent sbxw does not run ({}): it cannot be duplicated", AgentKind::words());
        };
        let cfg = self.config_for(source).await;
        tracing::info!("duplicating '{source}' as '{new}' (workspace {}, agent {kind})", ws.display());
        // The source's recorded config, approved when it was brought up.
        let mut req = self.bring_up_request(new, ws, cfg, vec![], false, Consent::Checked(vec![]));
        req.agent = Some(kind);
        req.carve = self.store.get(source).carve.map(|c| c.extra).unwrap_or_default();
        self.provision(req, None).await
    }

    /// Where a sandbox's carve helpers live on its host: the stub that is its
    /// primary folder when the workspace is split, and the empty folder laid
    /// over a soft carve. Not created here.
    pub async fn carve_dirs(&self, name: &SandboxRef) -> Result<(PathBuf, PathBuf)> {
        let base = if name.is_local() {
            self.store.paths.carve()
        } else {
            self.ready_remote(name).await?.root().await?.join("carve")
        };
        Ok((base.join(name.name.to_string()).join("stub"), base.join("empty")))
    }

    /// Remove a sandbox and create it again from what sbxw recorded: workspace,
    /// config and kits, mounts, agent, Remote Control and Chrome choices. For
    /// one an older sbx made, which takes no kit until then, and for kits sbx
    /// no longer adds to an existing sandbox. Anything outside the workspace
    /// mount is lost; the caller asked the person first, and sbxw never
    /// starts one on its own. A chat is refused: its workspace goes with it.
    ///
    /// With `snapshot`, a template of that tag is saved first
    /// ([`Self::save_template`]), after every refusal of the recreation and
    /// before anything is removed; a save that fails ends it there. The
    /// template is kept for the person: nothing is restored from it. Volumes
    /// stay with the name (`svc::volumes`).
    pub async fn recreate(self: &Arc<Self>, name: &SandboxRef, snapshot: Option<&str>) -> Result<Vec<String>> {
        let rec = self.store.get(name);
        if rec.chat {
            bail!("'{name}' is a chat: removing it deletes its workspace — start a new chat instead");
        }
        let ws = rec.workspace.clone().ok_or_else(|| anyhow!("sbxw doesn't know which workspace '{name}' was created on — remove it and create it again by hand"))?;
        // The recorded kind, read before the removal forgets it; never a
        // file read again. Refused before anything is removed.
        let Some(kind) = self.kind_of(name) else {
            bail!("'{name}' runs an agent sbxw does not run ({}): it cannot be recreated by sbxw", AgentKind::words());
        };
        self.sbx_for(name).await?.check_agent(kind).await?;
        let cfg = self.config_for(name).await;
        let mut saved = Vec::new();
        if let Some(tag) = snapshot {
            saved = self.save_template(name, tag).await.map_err(|e| anyhow!("Nothing was removed: the snapshot '{}' could not be saved: {e:#}", tag.trim()))?;
        }
        tracing::info!("recreating '{name}' on {} (agent {kind})", ws.display());
        self.remove(std::slice::from_ref(name)).await?;
        let mut req = self.bring_up_request(name.clone(), ws, cfg, vec![], false, Consent::Checked(vec![]));
        req.agent = Some(kind);
        // The creation's folders come back with it; the ones added since are
        // added again once it runs, so the dialog can still remove them.
        let (added, created): (Vec<_>, Vec<_>) = rec.mounts.into_iter().partition(|m| m.added);
        for m in &created {
            let p = m.path.to_string_lossy().into_owned();
            if m.readonly { req.ro.push(p) } else { req.rw.push(p) }
        }
        req.remote_control = rec.remote_control;
        req.chrome = rec.chrome;
        req.carve = rec.carve.map(|c| c.extra).unwrap_or_default();
        saved.extend(self.provision(req, None).await?);
        saved.extend(self.add_folders_again(name, &added).await);
        Ok(saved)
    }

    /// The island's composer and the chat dock: type into a chat agent,
    /// creating the sandbox first only when the daemon picked the name.
    /// `session` is the dock's "New chat": another conversation in
    /// `ephemeral-chat` (a `chat-N` thread), the sandbox made only if missing.
    pub async fn chat_push(self: &Arc<Self>, text: &str, name: Option<SandboxRef>, fresh: bool, session: bool, thread: Option<names::ThreadName>) -> Result<(SandboxRef, bool, Option<String>), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty message".into());
        }
        let (name, thread) = if session {
            let name = SandboxRef::local(SandboxName::parse(names::EPHEMERAL_CHAT).expect("valid"));
            if !self.sessions.is_live(&SessionKey::agent(&name)) && !self.sbx.exists(&name.name).await {
                // No chat sandbox yet: its own agent is the first conversation.
                self.create_chat(name.clone(), vec![]).await.map_err(|e| format!("{e:#}"))?;
                self.push_as_person(&name, SessionKind::Agent, text).await?;
                return Ok((name, true, None));
            }
            let mut taken: Vec<String> = self.store.get(&name).threads.into_keys().collect();
            taken.extend(self.sessions.open_threads(&name.to_string()));
            (Some(name), Some(names::next_chat_session(taken.iter().map(String::as_str))))
        } else {
            (name, thread)
        };
        let (name, may_create) = match name {
            Some(n) => (n, false),
            None if fresh => {
                let taken: Vec<String> = self.sbx.ls().await.into_iter().map(|s| s.name).collect();
                (names::next_ephemeral_chat(taken.iter().map(String::as_str)).into(), true)
            }
            None => (SandboxRef::local(SandboxName::parse(names::EPHEMERAL_CHAT).expect("valid")), true),
        };
        // An agent that takes the person's words and no line of sbxw's
        // (Codex): one door, below. Its kind is read from sbxw's record and
        // the last `sbx ls`: sbx is asked nothing.
        let words_only = self.kind_of(&name).filter(|k| !k.takes_sbxw_lines());
        if let Some(thread) = thread {
            if may_create {
                return Err("a thread is named together with its sandbox".into());
            }
            if let Some(why) = words_only.and_then(|_| self.unsupported(&name, Feature::Threads)) {
                return Err(why);
            }
            // A chat's conversations are opened from here; any other thread
            // is opened in sbxw, where its repo and model are chosen.
            if let Some(ws) = self.store.chat_workspace(&name) {
                git::init_chat_repo(&Host::local(), &ws).await?;
            } else if !self.sessions.is_live(&SessionKey::thread(&name, &thread)) {
                return Err(format!("thread '{thread}' of '{name}' is not running — open it in sbxw first"));
            }
            self.push_as_person(&name, SessionKind::Thread(thread.clone()), text).await?;
            return Ok((name, false, Some(thread.to_string())));
        }
        // The block the composer puts under a message for its files: not
        // typed into an agent whose messages take none.
        if let Some(why) = words_only.and_then(|k| k.refusal(Feature::SessionFiles)) {
            if text.lines().any(|l| l.trim() == sbxw_core::uploads::ATTACH_HEADER) {
                return Err(why);
            }
        }
        self.agents
            .lock()
            .unwrap()
            .can_type_into(&name.to_string())
            .map_err(|e| format!("'{name}': {e}"))?;
        // The door: a named sandbox, its main agent pane, already running.
        // Nothing is created, started or opened for it; a name the daemon
        // picked (`fresh`, none) is a create path, refused.
        if let Some(kind) = words_only {
            if may_create {
                return Err(kind.sbxw_lines_refusal().unwrap_or_default().to_string());
            }
            if let Some(why) = kind.refusal(Feature::SessionInput) {
                return Err(why);
            }
            self.type_person_words(&name, text).await?;
            return Ok((name, false, None));
        }
        // A live session is proof enough that the sandbox exists.
        let exists = self.sessions.is_live(&SessionKey::agent(&name))
            || self.sbx_for(&name).await.map_err(|e| format!("{e:#}"))?.exists(&name.name).await;
        if !exists {
            if !may_create {
                return Err(format!("no sandbox named '{name}' — it may have been removed"));
            }
            self.create_chat(name.clone(), vec![]).await.map_err(|e| format!("{e:#}"))?;
        }
        self.push_as_person(&name, SessionKind::Agent, text).await?;
        Ok((name, !exists, None))
    }

    /// The thread worktrees `sandbox` shows: every one under its workspace
    /// ([`git::thread_worktrees`], read from the disk, so shared by every
    /// sandbox on that folder), or none when its agent has no threads. A
    /// worktree found there belongs to another sandbox on the same
    /// workspace: no row, no graph, no shortcut for it. What may be deleted
    /// is not asked here.
    pub async fn shown_thread_worktrees(&self, sandbox: &SandboxRef) -> Vec<(String, String)> {
        if self.unsupported(sandbox, Feature::Threads).is_some() {
            return vec![];
        }
        let rec = self.store.get(sandbox);
        let recorded: BTreeMap<String, String> = rec.threads.iter().map(|(k, v)| (k.clone(), v.repo.clone())).collect();
        match (&rec.workspace, self.host_for(sandbox).await) {
            (Some(ws), Ok(host)) => git::thread_worktrees(&host, ws, &recorded).await,
            _ => vec![],
        }
    }

    pub async fn threads(&self, sandbox: &SandboxRef) -> ThreadsView {
        // An agent without threads has none to list, whatever the workspace
        // it shares with another sandbox holds: its main session only.
        if self.unsupported(sandbox, Feature::Threads).is_some() {
            return ThreadsView {
                threads: vec![],
                open: self.sessions.agents_open(&sandbox.to_string()),
                max: self.config_for(sandbox).await.max_sessions(),
            };
        }
        let rec = self.store.get(sandbox);
        let recorded: BTreeMap<String, String> = rec.threads.iter().map(|(k, v)| (k.clone(), v.repo.clone())).collect();
        let found = self.shown_thread_worktrees(sandbox).await;
        // A shared plan's worktree is not a thread; its threads have no
        // worktree of their own, so they are listed from the plan.
        let (teams, team_threads) = {
            let book = self.plans.lock().unwrap();
            let plans = book.of(&sandbox.to_string());
            let teams: std::collections::HashSet<String> = plans.iter().map(|p| p.team_name()).collect();
            let members: Vec<String> = plans
                .iter()
                .flat_map(|p| p.threads.iter().map(|t| t.name.clone()))
                .filter(|t| book.team_of(&sandbox.to_string(), t).is_some())
                .collect();
            (teams, members)
        };
        let mut threads: BTreeMap<String, (bool, String)> =
            found.into_iter().filter(|(t, _)| !teams.contains(t)).map(|(t, r)| (t, (false, r))).collect();
        let team_members: std::collections::HashSet<String> = team_threads.iter().cloned().collect();
        for t in team_threads {
            let repo = recorded.get(&t).cloned().unwrap_or_default();
            threads.entry(t).or_insert((false, repo));
        }
        // Sessions in the main checkout have no worktree to be found by: they
        // are listed from their record, running or not, until closed.
        for (t, r) in rec.threads.iter().filter(|(_, r)| r.same_worktree) {
            threads.entry(t.clone()).or_insert((false, r.repo.clone()));
        }
        for t in self.sessions.open_threads(&sandbox.to_string()) {
            let repo = recorded.get(&t).cloned().unwrap_or_default();
            threads.entry(t).or_insert((false, repo)).0 = true;
        }
        ThreadsView {
            threads: threads
                .into_iter()
                .map(|(name, (open, repo))| {
                    let model = rec.threads.get(&name).and_then(|r| r.model.clone());
                    let effort = rec.threads.get(&name).and_then(|r| r.effort.clone());
                    // Where it works: the main checkout (`same`), a shared
                    // plan's one worktree (`team`), or a worktree of its own.
                    let worktree = if rec.threads.get(&name).is_some_and(|r| r.same_worktree) {
                        "same"
                    } else if team_members.contains(&name) {
                        "team"
                    } else {
                        "own"
                    };
                    serde_json::json!({ "name": name, "open": open, "repo": repo, "model": model, "effort": effort, "worktree": worktree })
                })
                .collect(),
            open: self.sessions.agents_open(&sandbox.to_string()),
            max: self.config_for(sandbox).await.max_sessions(),
        }
    }

    pub async fn worktree_graph(&self, sandbox: &SandboxRef) -> Result<(PathBuf, Vec<git::RepoBranches>), String> {
        let ws = self.store.workspace(sandbox).ok_or_else(|| format!("sbxw has no workspace recorded for '{sandbox}'"))?;
        let host = self.host_for(sandbox).await.map_err(|e| format!("{e:#}"))?;
        let threads = self.shown_thread_worktrees(sandbox).await;
        Ok((ws.clone(), git::graph(&host, &ws, &threads).await))
    }

    pub async fn policy_panel(&self, sandbox: &SandboxRef) -> PolicyPanel {
        let cfg = self.config_for(sandbox).await;
        let sbx = match self.sbx_for(sandbox).await {
            Ok(s) => s,
            Err(e) => {
                let none = || PolicyView { error: Some(format!("{e:#}")), ..Default::default() };
                return PolicyPanel {
                    ok: false,
                    policies: none(),
                    rules: none(),
                    log: none(),
                    blocked: vec![],
                    configured_allow: cfg.network_allow,
                    configured_deny: cfg.network_deny,
                    error: Some(format!("{e:#}")),
                };
            }
        };
        let (policies, rules, log) = tokio::join!(
            sbx.policy_ls(&sandbox.name, false),
            sbx.policy_ls(&sandbox.name, true),
            sbx.policy_log(&sandbox.name)
        );
        let (log, egress) = log;
        let ok = policies.error.is_none() || rules.error.is_none() || log.error.is_none();
        let error = (!ok).then(|| policies.error.clone()).flatten();
        PolicyPanel {
            ok,
            policies,
            rules,
            log,
            blocked: egress.map(|e| e.blocked_hosts()).unwrap_or_default(),
            configured_allow: cfg.network_allow,
            configured_deny: cfg.network_deny,
            error,
        }
    }

    /// Publish one mapping from the ports dialog; an alias goes through the
    /// same parking rule as a bring-up's. With no host port, sbx 0.54 picks
    /// one on 127.0.0.1 ([`Sbx::port_publish`](sbxw_sbx::Sbx::port_publish));
    /// another host IP without a host port is refused before anything runs;
    /// an older sbx gets today's default, the sandbox port, and the answer
    /// says so.
    pub async fn publish_port(self: &Arc<Self>, name: &SandboxRef, sandbox_port: u16, host_port: Option<u16>, host_ip: Option<String>, alias: Option<String>) -> Result<Published> {
        let ip = host_ip.map(|i| i.trim().to_string()).filter(|i| !i.is_empty()).unwrap_or_else(|| sbxw_sbx::AUTO_PORT_IP.into());
        // sbx assigns a host port only on 127.0.0.1: refused before anything runs.
        if host_port.is_none() && ip != sbxw_sbx::AUTO_PORT_IP {
            bail!("{}", sbxw_sbx::AUTO_PORT_LOOPBACK_ONLY);
        }
        let alias = alias.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
        if let Some(a) = &alias {
            if !sbxw_core::hosts::is_hostname(a) {
                bail!("'{a}' is not a hostname");
            }
        }
        let sbx = self.sbx_for(name).await?;
        // Before 0.54 there is no automatic port: today's default, said.
        let (host_port, note) = match host_port {
            None if !sbx.has_port_command().await => (Some(sandbox_port), Some(AUTO_PORT_NEEDS_054.to_string())),
            hp => (hp, None),
        };
        let assigned = host_port.is_none();
        if !name.is_local() {
            // On the host's loopback, reached here through the link.
            let m = sbx.port_publish(&name.name, "127.0.0.1", host_port, sandbox_port).await?;
            let forwarded_port = self.forward_port(name, &m.spec()).await;
            let hosts_warning = alias.map(|_| format!("'{name}' is on another host: its port is reached as {}.{}.localhost, not by an alias", name.name, name.host));
            return Ok(Published { sandbox_port, host_ip: m.host_ip, host_port: m.host_port, assigned, note, forwarded_port, hosts_warning });
        }
        let app = self.clone();
        let ip2 = ip.clone();
        tokio::task::spawn_blocking(move || app.hosts.ensure_loopback(&[HostAlias::new("", ip2)]))
            .await?
            .context("failed to create the loopback alias — run: sudo ifconfig lo0 alias <ip> up")?;
        let m = sbx.port_publish(&name.name, &ip, host_port, sandbox_port).await?;
        let mut out = Published { sandbox_port, host_ip: m.host_ip, host_port: m.host_port, assigned, note, forwarded_port: None, hosts_warning: None };
        let Some(alias) = alias else { return Ok(out) };
        let app = self.clone();
        let w = tokio::task::spawn_blocking(move || app.hosts.apply(&app.store, &[HostAlias::new(alias, ip)])).await?;
        out.hosts_warning = w.into_iter().next();
        Ok(out)
    }

    /// Which rule lets `sandbox` reach `target` (`host` or `host:port`,
    /// checked first): `sbx policy check network` (0.54). Before 0.54,
    /// `supported: false` and a note, never an error. `rule_id` is the rule
    /// again when the sandbox's `policy ls --wide` lists it as a rule id, the
    /// one `policy rm` takes.
    pub async fn policy_check(&self, sandbox: &SandboxRef, target: &str) -> Result<PolicyCheckAnswer, CheckRefused> {
        let target = check_target(target).map_err(CheckRefused::Bad)?;
        let sbx = self.sbx_for(sandbox).await.map_err(CheckRefused::Failed)?;
        if !sbx.known_version().await.is_some_and(|v| v >= sbxw_sbx::POLICY_CHECK_SINCE) {
            return Ok(PolicyCheckAnswer { supported: false, target, note: Some(POLICY_CHECK_NEEDS_054.into()), ..Default::default() });
        }
        let c = sbx.policy_check(Some(&sandbox.name), &target).await.map_err(CheckRefused::Failed)?;
        let rule_id = match &c.rule {
            Some(rule) => {
                let rules = sbx.policy_ls(&sandbox.name, true).await;
                rule_ids(&rules).into_iter().find(|id| id == rule)
            }
            None => None,
        };
        Ok(PolicyCheckAnswer { supported: true, target, allowed: c.allowed, rule: c.rule, rule_id, raw: c.raw, note: None })
    }

    /// Must `sbx setup ssh` run again (sbx 0.54 asks once after the
    /// upgrade)? Only where `~/.ssh/config` has the `*.sbx` block: a person
    /// who never set SSH up is not reminded of it.
    pub async fn ssh_status(&self) -> SshStatus {
        let sbx = self.sbx.known_version().await.map(|(a, b, c)| format!("{a}.{b}.{c}")).or_else(|| self.versions.sbx.clone());
        // `~/.sbxw`'s parent: the home directory (a test's own directory under test).
        let configured = ssh_configured(self.store.paths.root.parent());
        let refreshed_at = self.store.ssh_refreshed_at();
        let due = sbx.as_deref().is_some_and(|now| sbxw_sbx::ssh_refresh_due(refreshed_at.as_deref(), now));
        SshStatus { configured, refresh_due: configured && due, sbx, refreshed_at }
    }

    /// `sbx setup ssh` on the person's click, and the sbx version it ran
    /// with recorded, which ends the reminder.
    pub async fn ssh_setup(&self) -> Result<SshStatus> {
        tracing::info!("web UI: running `sbx setup ssh`");
        self.sbx.setup_ssh().await?;
        if let Some(v) = self.sbx.known_version().await.map(|(a, b, c)| format!("{a}.{b}.{c}")).or_else(|| self.versions.sbx.clone()) {
            self.store.set_ssh_refreshed_at(&v)?;
        }
        Ok(self.ssh_status().await)
    }

    /// A sandbox's MCP mode and connected servers, from `sbx inspect` (sbx
    /// 0.54, local sandboxes). Whatever sbx does not say is `unknown`.
    pub async fn sandbox_mcp(&self, sandbox: &SandboxRef) -> Result<SandboxMcp> {
        if !sandbox.is_local() {
            return Ok(SandboxMcp::unsupported(MCP_LOCAL_ONLY));
        }
        let i = self.sbx.inspect(&sandbox.name).await?;
        Ok(match i.mcp {
            Some(m) => SandboxMcp { supported: true, mode: m.mode, servers: m.servers, note: None },
            None => SandboxMcp::unsupported(MCP_NEEDS_054),
        })
    }

    /// The env file for an existing sandbox — the ports it *has*, the aliases
    /// its config gives them.
    pub async fn render_env_file(&self, name: &SandboxRef, dir: Option<&Path>) -> Result<RenderedEnvFile> {
        let ws = self.store.workspace(name).ok_or_else(|| {
            anyhow!("sbxw doesn't know which workspace '{name}' was created on — bring it up once with sbxw")
        })?;
        let mut cfg = self.config_for(name).await;
        // sbx knows no `sbxw:` kit: the file names the written-out directory,
        // sbxw's base kit first, as the bring-up applies it.
        cfg.kits = crate::bundled::resolve(&self.store.paths, &sbxw_core::kits::with_base(&cfg.kits))?;
        // The folders beside the workspace, the create dialog's and the
        // Folders dialog's, are the file's additional workspaces too.
        cfg.workspaces.extend(self.store.get(name).mounts.iter().map(|m| m.folder().spec()));
        let live = self.sbx_for(name).await?.ports(&name.name).await;
        let ports: Vec<envfile::Port> = if live.is_empty() {
            envexport::ports_from_config(&cfg)
        } else {
            live.iter().map(envfile::Port::from).collect()
        };
        let dir = envexport::export_dir_for(&ws, dir);
        let file = envexport::env_file_for(&name.to_string(), &cfg, &ws, ports, &dir);
        Ok(RenderedEnvFile {
            yaml: file.render(&format!("sbxw {}", self.versions.sbxw)),
            dest: dir.join(envfile::FILE_NAME),
            dir,
        })
    }
}

pub const AUTO_PORT_NEEDS_054: &str = "automatic host port needs sbx 0.54: published on the sandbox port";
pub const POLICY_CHECK_NEEDS_054: &str = "needs sbx 0.54: `sbx policy check` is new there";
pub const MCP_NEEDS_054: &str = "needs sbx 0.54";
pub const MCP_LOCAL_ONLY: &str = "only shown for sandboxes on this Mac";

/// `GET /api/ssh`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SshStatus {
    /// `~/.ssh/config` has a `*.sbx` block (`sbx setup ssh`'s).
    pub configured: bool,
    pub refresh_due: bool,
    /// The running sbx's version.
    pub sbx: Option<String>,
    /// The sbx version sbxw last ran `sbx setup ssh` with.
    pub refreshed_at: Option<String>,
}

/// Is a `*.sbx` host block in `<home>/.ssh/config`?
pub fn ssh_configured(home: Option<&Path>) -> bool {
    home.and_then(|h| std::fs::read_to_string(h.join(".ssh/config")).ok()).is_some_and(|s| s.contains(".sbx"))
}

/// What publishing one port did (`POST .../ports/publish`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Published {
    pub sandbox_port: u16,
    pub host_ip: String,
    pub host_port: u16,
    /// sbx picked `host_port` (0.54, none asked for).
    pub assigned: bool,
    /// Why no automatic port was given, on an older sbx.
    pub note: Option<String>,
    /// A remote sandbox's: the local end of the forward to its host port.
    pub forwarded_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts_warning: Option<String>,
}

/// `GET .../policy/check`'s answer. Every string is sbx's: text, not markup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PolicyCheckAnswer {
    pub supported: bool,
    pub target: String,
    pub allowed: Option<bool>,
    pub rule: Option<String>,
    pub rule_id: Option<String>,
    pub raw: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Why a policy check, or a folder added or removed, did not happen: the
/// request is refused (the caller's to fix, in its words), or sbx or the
/// host failed it (sbx's own message).
#[derive(Debug)]
pub enum CheckRefused {
    Bad(String),
    Failed(anyhow::Error),
}

impl std::fmt::Display for CheckRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bad(why) => f.write_str(why),
            Self::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

/// `host` or `host:port` (1..65535), the host checked as a host name:
/// nothing else reaches a command line. Normalised (lower case).
pub fn check_target(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("not a target: give a host, or host:port".into());
    }
    let (host, port) = match raw.rsplit_once(':') {
        Some((h, p)) => match p.parse::<u16>() {
            Ok(p) if p != 0 => (h, Some(p)),
            _ => return Err(format!("not a target: '{raw}' has no valid port")),
        },
        None => (raw, None),
    };
    let host = sbxw_core::policy::clean_host(host).map_err(|e| format!("not a target: {e}"))?;
    Ok(port.map_or(host.clone(), |p| format!("{host}:{p}")))
}

/// The rule ids a `policy ls --wide` listing shows.
fn rule_ids(v: &PolicyView) -> Vec<String> {
    let Some(i) = v.roles.iter().position(|r| *r == "rule_id") else { return vec![] };
    v.rows.iter().filter_map(|r| r.get(i)).map(|id| id.trim().to_string()).filter(|id| !id.is_empty() && id != "-").collect()
}

/// `GET /api/sandboxes/:name/mcp`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SandboxMcp {
    pub supported: bool,
    /// `static`, `dynamic` or `unknown`.
    pub mode: String,
    pub servers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl SandboxMcp {
    fn unsupported(note: &str) -> Self {
        Self { supported: false, mode: "unknown".into(), servers: vec![], note: Some(note.into()) }
    }
}

/// `sbx ls`, failing when the host cannot be asked instead of answering
/// with an empty list.
pub async fn list_strict(sbx: &sbxw_sbx::Sbx) -> Result<Vec<sbxw_sbx::SandboxInfo>> {
    let args: Vec<String> = ["ls", "--format", "json"].map(String::from).into();
    let out = sbx.raw(sbxw_sbx::runner::Invocation::new(args.clone())).await?;
    if !out.success() {
        return Err(sbxw_sbx::command_error(&args, &out));
    }
    Ok(sbxw_sbx::parse_ls_json(&out.stdout_str()).unwrap_or_default())
}

/// The repos to mount beside `workspace`, split `(read-only, writable)`, each
/// checked by [`check_folder`] against the workspace and the ones before it.
async fn extra_mounts(host: &Host, workspace: &std::path::Path, mounts: Vec<(String, bool)>) -> Result<(Vec<String>, Vec<String>)> {
    let workspace = host.fs.canonicalize(workspace).await.with_context(|| format!("workspace path does not exist: {}", workspace.display()))?;
    let mut seen = vec![workspace];
    let (mut ro, mut rw) = (vec![], vec![]);
    for (path, readonly) in mounts {
        let dir = check_folder(host, path.trim(), &seen).await.map_err(anyhow::Error::msg)?;
        let s = dir.to_string_lossy().into_owned();
        seen.push(dir);
        if readonly {
            ro.push(s);
        } else {
            rw.push(s);
        }
    }
    Ok((ro, rw))
}

/// A host folder for a sandbox, checked the same way at creation (the create
/// dialog's repos) and later (its Folders dialog): a directory, canonical
/// (sbx mounts it at that path), no ':' or ',' (sbx's spec separators), and
/// apart from every folder in `seen`, the sandbox's other mounts: sbx shares
/// a directory once, so a folder inside the workspace, inside another
/// folder, or around one is reached through that mount with its mode, and a
/// `:ro` on it is silently writable. The canonical path.
async fn check_folder(host: &Host, shown: &str, seen: &[PathBuf]) -> Result<PathBuf, String> {
    let dir = match host.fs.canonicalize(std::path::Path::new(shown)).await {
        Ok(d) if matches!(host.fs.stat(&d).await, Ok(Some(m)) if m.kind == crate::host::Kind::Dir) => d,
        _ => return Err(format!("{shown} is not a directory")),
    };
    let s = dir.to_string_lossy();
    if s.contains(':') || s.contains(',') {
        return Err(format!("{shown}: sbx cannot mount a path containing ':' or ','"));
    }
    if let Some(other) = seen.iter().find(|o| dir.starts_with(o) || o.starts_with(&dir)) {
        if *other == dir {
            return Err(format!("{shown} is already mounted in this sandbox"));
        }
        let other = other.display();
        return Err(format!(
            "{shown} and {other} are nested: sbx mounts only the outer one, so the inner one gets its mode. \
             Pick sibling folders, or only the outer one"
        ));
    }
    Ok(dir)
}

/// The host path typed or picked in the Folders dialog: absolute, or `~/…`
/// on this machine (the daemon's home is the person's).
fn folder_host_path(raw: &str, local: bool) -> Result<PathBuf, String> {
    let p = raw.trim();
    if p.is_empty() {
        return Err("give the folder's path on the host".into());
    }
    if let (Some(rest), true) = (p.strip_prefix("~/"), local) {
        if let Some(home) = std::env::var_os("HOME") {
            return Ok(PathBuf::from(home).join(rest));
        }
    }
    if !Path::new(p).is_absolute() {
        return Err(format!("{p}: give the folder's full path, starting with /"));
    }
    Ok(PathBuf::from(p))
}

/// Where the Folders dialog mounts a folder inside the sandbox: empty is the
/// host path; else absolute (as `workspaces`'s TARGET), one line, nothing
/// sbx reads as a separator (':' and ','), no `..`. A trailing `/` is dropped.
fn folder_target(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    sbxw_core::config::check_target(t)?;
    if t.contains(':') || t.contains(',') || t.chars().any(char::is_control) {
        return Err(format!("{t}: sbx cannot mount at a path containing ':', ',' or a line break"));
    }
    let p = Path::new(t);
    if p.components().any(|c| c == std::path::Component::ParentDir) {
        return Err(format!("{t}: write the path inside the sandbox without '..'"));
    }
    Ok(Some(p.components().collect::<PathBuf>().to_string_lossy().into_owned()))
}

/// The paths inside the sandbox are checked as the host's are: a folder
/// mounted at, inside or around another one hides it or part of it; and
/// none around the agent's home, which it would hide.
fn check_inside(inside: &Path, taken: &[PathBuf]) -> Result<(), String> {
    let shown = inside.display();
    if Path::new(crate::sandbox_fs::SANDBOX_HOME).starts_with(inside) {
        return Err(format!("{shown} inside the sandbox would hide the agent's home ({}): pick another path there", crate::sandbox_fs::SANDBOX_HOME));
    }
    if let Some(other) = taken.iter().find(|o| inside.starts_with(o) || o.starts_with(inside)) {
        if other == inside {
            return Err(format!("{shown} inside the sandbox is already one of its folders: pick another path there"));
        }
        return Err(format!("{shown} and {} are nested inside the sandbox: one would hide part of the other. Pick a path beside them", other.display()));
    }
    Ok(())
}

/// One folder a sandbox mounts, as its Folders dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folder {
    /// On the sandbox's host.
    pub path: String,
    /// Where the sandbox sees it, when that is not `path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub readonly: bool,
    /// `workspace` (the main one), `created` (mounted at creation: the create
    /// dialog's, `sbxw.toml`'s `workspaces`, a kit's folder) or `added`
    /// (since, from the Folders dialog: the ones it removes).
    pub origin: &'static str,
    /// The folder in the words of the consent lines.
    pub line: String,
}

impl Folder {
    fn of(w: sbxw_core::config::Workspace, origin: &'static str) -> Self {
        let line = sbxw_core::consent::mount_line(&w);
        Self { path: w.path, target: w.target, readonly: w.readonly, origin, line }
    }
}

/// `GET /api/sandboxes/:name/folders`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folders {
    pub folders: Vec<Folder>,
    pub running: bool,
    /// On this machine: the native folder picker is offered.
    pub local: bool,
    /// Why no folder can be added now, in the person's words; absent when one can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cannot_add: Option<String>,
}

/// What a sandbox mounts, on its host and inside it, for the checks of a
/// folder added to it.
struct Mounted {
    host: Vec<PathBuf>,
    inside: Vec<PathBuf>,
}

pub const MOUNT_NEEDS_054: &str = "adding a folder to a sandbox that exists needs sbx 0.54 or newer (`sbx mount`)";

/// A sandbox's Folders dialog: what it mounts, and a folder added to it or
/// removed from it with `sbx mount` / `sbx umount` (sbx 0.54). Only from the
/// person's own UI: no agent, relay, Jarvis or phone route reaches these.
impl App {
    /// The folders `sb` mounts: its workspace, the ones it was created with
    /// (the create dialog's, `sbxw.toml`'s `workspaces`, a kit's folder), and
    /// the ones added since, which are the ones the dialog removes. A folder
    /// mounted outside sbxw (`sbx mount` by hand) is not known here.
    pub async fn folders(&self, sb: &SandboxRef) -> Result<Folders> {
        use sbxw_core::config::{parse_workspace, Workspace};
        let rec = self.store.get(sb);
        let cfg = self.config_for(sb).await;
        let mut folders = Vec::new();
        if let Some(ws) = &rec.workspace {
            folders.push(Folder::of(Workspace { path: ws.to_string_lossy().into_owned(), target: None, readonly: false }, "workspace"));
        }
        folders.extend(cfg.workspaces.iter().filter_map(|w| parse_workspace(w).ok()).map(|w| Folder::of(w, "created")));
        let kit = |(target, host): (&String, &String)| Workspace { path: host.clone(), target: Some(target.clone()), readonly: false };
        folders.extend(cfg.kit_mounts.iter().map(kit).map(|w| Folder::of(w, "created")));
        folders.extend(rec.mounts.iter().map(|m| Folder::of(m.folder(), if m.added { "added" } else { "created" })));
        let sbx = self.sbx_for(sb).await?;
        let running = sbx.is_running(&sb.name).await;
        let cannot_add = cannot_add_folder(sb, &rec, &sbx, running).await;
        Ok(Folders { folders, running, local: sb.is_local(), cannot_add })
    }

    /// Mount the host folder `path` in `sb`, at `target` inside (empty: the
    /// same path), read-only or read-write, and record it. Checked first as
    /// the create dialog's folders are ([`check_folder`]), against
    /// everything `sb` mounts, inside it too; sbx's own refusal is the error
    /// otherwise.
    pub async fn add_folder(&self, sb: &SandboxRef, path: &str, target: &str, readonly: bool) -> Result<Folders, CheckRefused> {
        let rec = self.store.get(sb);
        let sbx = self.sbx_for(sb).await.map_err(CheckRefused::Failed)?;
        let running = sbx.is_running(&sb.name).await;
        if let Some(why) = cannot_add_folder(sb, &rec, &sbx, running).await {
            return Err(CheckRefused::Bad(why));
        }
        let wanted = folder_host_path(path, sb.is_local()).map_err(CheckRefused::Bad)?;
        let target = folder_target(target).map_err(CheckRefused::Bad)?;
        let host = self.host_for(sb).await.map_err(CheckRefused::Failed)?;
        let mounted = self.mounted(sb, &host, &rec).await.map_err(CheckRefused::Failed)?;
        let dir = check_folder(&host, &wanted.to_string_lossy(), &mounted.host).await.map_err(CheckRefused::Bad)?;
        let path = dir.to_string_lossy().into_owned();
        let target = target.filter(|t| *t != path);
        let inside = target.as_ref().map(PathBuf::from).unwrap_or_else(|| dir.clone());
        check_inside(&inside, &mounted.inside).map_err(CheckRefused::Bad)?;
        let folder = sbxw_core::config::Workspace { path, target, readonly };
        sbx.mount(&sb.name, &folder).await.map_err(CheckRefused::Failed)?;
        tracing::info!("web UI: {} added to '{sb}'", sbxw_core::consent::mount_line(&folder));
        let m = crate::store::MountRecord { path: dir, readonly, target: folder.target.clone(), added: true };
        self.store
            .update(sb, |r| r.mounts.push(m))
            .with_context(|| format!("{} is mounted, but sbxw could not record it", folder.path))
            .map_err(CheckRefused::Failed)?;
        self.folders(sb).await.map_err(CheckRefused::Failed)
    }

    /// Unmount a folder added to `sb` (`path` and `target` as listed), with
    /// `sbx umount`, running or stopped, and forget it. A folder `sb` was
    /// created with is refused: sbx keeps a creation mount for good.
    pub async fn remove_folder(&self, sb: &SandboxRef, path: &str, target: Option<&str>) -> Result<Folders, CheckRefused> {
        let target = target.map(str::trim).filter(|t| !t.is_empty());
        let rec = self.store.get(sb);
        let Some(m) = rec.mounts.iter().find(|m| m.added && m.path == Path::new(path.trim()) && m.target.as_deref() == target) else {
            return Err(CheckRefused::Bad(format!(
                "{} was not added from the Folders dialog: only those are removed there. A folder the sandbox was created with stays until it is created again",
                path.trim()
            )));
        };
        let sbx = self.sbx_for(sb).await.map_err(CheckRefused::Failed)?;
        if !sbx.known_version().await.is_some_and(|v| v >= sbxw_sbx::MOUNT_SINCE) {
            return Err(CheckRefused::Bad(MOUNT_NEEDS_054.into()));
        }
        let folder = m.folder();
        sbx.umount(&sb.name, &folder).await.map_err(CheckRefused::Failed)?;
        tracing::info!("web UI: {} removed from '{sb}'", sbxw_core::consent::mount_line(&folder));
        let gone = (m.path.clone(), m.target.clone());
        self.store
            .update(sb, |r| r.mounts.retain(|x| !(x.added && (&x.path, &x.target) == (&gone.0, &gone.1))))
            .with_context(|| format!("{} is unmounted, but sbxw could not forget it", folder.path))
            .map_err(CheckRefused::Failed)?;
        self.folders(sb).await.map_err(CheckRefused::Failed)
    }

    /// Mount again, after a recreate, the folders added to the sandbox it
    /// replaced: each goes through [`Self::add_folder`]'s checks, and one
    /// that fails is a warning naming the dialog.
    async fn add_folders_again(&self, sb: &SandboxRef, added: &[crate::store::MountRecord]) -> Vec<String> {
        let mut warnings = Vec::new();
        for m in added {
            let path = m.path.to_string_lossy();
            if let Err(e) = self.add_folder(sb, &path, m.target.as_deref().unwrap_or_default(), m.readonly).await {
                warnings.push(format!("{path} was not added again: {e}. Add it from the sandbox's Folders dialog"));
            }
        }
        warnings
    }

    /// Everything `sb` mounts, canonical where it can be read, on its host
    /// and inside it: the workspace, `sbxw.toml`'s `workspaces` and kit
    /// folders, the recorded mounts, and the kit cache when the sandbox's
    /// kits use it.
    async fn mounted(&self, sb: &SandboxRef, host: &Host, rec: &crate::store::SandboxRecord) -> Result<Mounted> {
        let cfg = self.config_for(sb).await;
        let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        if let Some(ws) = &rec.workspace {
            pairs.push((ws.clone(), ws.clone()));
        }
        for w in cfg.workspaces.iter().filter_map(|w| sbxw_core::config::parse_workspace(w).ok()) {
            let inside = PathBuf::from(w.target.as_deref().unwrap_or(&w.path));
            pairs.push((PathBuf::from(&w.path), inside));
        }
        pairs.extend(cfg.kit_mounts.iter().map(|(target, host)| (PathBuf::from(host), PathBuf::from(target))));
        pairs.extend(rec.mounts.iter().map(|m| (m.path.clone(), m.inside())));
        if cfg.cache && crate::cache::wanted_by(&sbxw_core::kits::with_base(&cfg.kits)) {
            let cache = self.root_on(sb).await?.join("cache");
            pairs.push((cache.clone(), cache));
        }
        let mut out = Mounted { host: vec![], inside: vec![] };
        for (on_host, inside) in pairs {
            // A folder gone from the host since cannot be nested with a new one.
            out.host.push(host.fs.canonicalize(&on_host).await.unwrap_or(on_host));
            out.inside.push(inside);
        }
        Ok(out)
    }
}

/// Why no folder can be added to `sb` now, if none can: the checks that do
/// not depend on the folder, in the order the person can act on them.
async fn cannot_add_folder(sb: &SandboxRef, rec: &crate::store::SandboxRecord, sbx: &sbxw_sbx::Sbx, running: bool) -> Option<String> {
    if crate::svc::jarvis_sandbox::reserved(sb).is_some() {
        return Some(format!("'{sb}' is one of sbxw's own sandboxes: no folder is added to it"));
    }
    if rec.workspace.is_none() {
        return Some(format!("sbxw does not know which workspace '{sb}' was created on: bring it up once with sbxw first"));
    }
    if !sbx.known_version().await.is_some_and(|v| v >= sbxw_sbx::MOUNT_SINCE) {
        return Some(MOUNT_NEEDS_054.into());
    }
    if !running {
        return Some(format!("'{sb}' is not running: start it, then add the folder. sbx adds a folder to a running sandbox only"));
    }
    None
}

/// `CLAUDE_CODE_OAUTH_TOKEN`, or its legacy alias, when set and non-empty.
pub fn oauth_token_from_env() -> Option<String> {
    ["CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_OAUTH_TOKEN"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
}

impl App {
    /// The one writer of uploaded files into a sandbox (the web UI's upload
    /// box, the web chat's attachments, the phone's files): `bytes` under
    /// `/tmp/sbxw-uploads/<at_ms>/<name>`, `name` made safe by
    /// [`sbxw_core::uploads::upload_name`]. The path written.
    pub async fn write_upload(&self, sb: &sbxw_core::SandboxRef, at_ms: u64, name: &str, bytes: &[u8]) -> Result<String> {
        let dest = sbxw_core::uploads::dest(at_ms, &sbxw_core::uploads::upload_name(name));
        self.sbx_for(sb).await?.write_file(&sb.name, &dest, bytes, false).await?;
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{app_with, sbx_answer};
    use sbxw_core::SandboxRef;
    use sbxw_sbx::runner::Output;

    #[tokio::test]
    async fn a_scratch_sandbox_of_the_daemon_is_left_out_of_the_list_while_it_lives() {
        let (_d, app, _fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("mine", "running"), ("sbxw-tpl-65efab12", "stopped")]),
            _ => sbx_answer(a),
        });
        let names = |items: Vec<super::SandboxItem>| items.into_iter().map(|i| i.name).collect::<Vec<_>>();
        // One a stopped daemon left behind shows, so it can be removed.
        assert_eq!(names(app.sandboxes().await), ["mine", "sbxw-tpl-65efab12"]);
        app.scratches.lock().unwrap().insert(SandboxRef::parse("sbxw-tpl-65efab12").unwrap());
        assert_eq!(names(app.sandboxes().await), ["mine"]);
    }

    #[tokio::test]
    async fn which_sbx_made_a_sandbox_is_asked_once_and_an_old_one_is_marked() {
        let (_d, app, fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            // "new" as sbx 0.57 lists it, with where new processes start.
            Some("ls") => Output::ok(
                r#"[{"name":"old","agent":"claude","status":"running"},
                    {"name":"new","agent":"claude","status":"running","effective_working_dir":"/w/packages/api\u0007"},
                    {"name":"theirs","agent":"claude","status":"running"},
                    {"name":"broken","agent":"claude","status":"Unusable (network missing)"},
                    {"name":"odd","agent":"claude","status":"error"}]"#,
            ),
            Some("inspect") if a[1] == "new" => Output::ok(r#"{"name":"new","kits":[],"created_version":"v0.51.0"}"#),
            Some("inspect") => Output::ok(r#"{"name":"old","kits":["/k/codemap"]}"#),
            _ => sbx_answer(a),
        });
        for n in ["old", "new"] {
            app.store.update(SandboxRef::parse(n).unwrap(), |r| r.workspace = Some("/w".into())).unwrap();
        }
        let first = app.sandboxes().await;
        let old = |items: &[super::SandboxItem], n: &str| items.iter().find(|i| i.name == n).unwrap().old_sbx;
        assert!(old(&first, "old") && !old(&first, "new"));
        assert!(!old(&first, "theirs"), "a sandbox sbxw has no record of is not asked");
        // The row serves the working directory when sbx gives one, cleaned,
        // and has no such key otherwise.
        let row = |n: &str| serde_json::to_value(first.iter().find(|i| i.name == n).unwrap()).unwrap();
        assert_eq!(row("new")["working_dir"], "/w/packages/api");
        assert!(row("old").get("working_dir").is_none() && row("theirs").get("working_dir").is_none());
        // Unusable (sbx 0.57) is sbx's own word in the status and nothing
        // else: a status sbxw does not know is not one.
        assert_eq!(row("broken")["unusable"], true);
        assert_eq!(row("broken")["unusable_why"], sbxw_sbx::UNUSABLE_WHY);
        assert_eq!(row("broken")["status"], "Unusable (network missing)", "sbx's text is kept");
        for n in ["old", "new", "theirs", "odd"] {
            assert!(row(n).get("unusable").is_none() && row(n).get("unusable_why").is_none(), "{n}");
        }
        // The kits a recorded configuration names and the record does not
        // hold as applied; no key when there is none, no record, or no
        // recorded configuration.
        assert!(["old", "new", "theirs", "broken"].iter().all(|n| row(n).get("kits_pending").is_none()));
        let codemap = app.store.paths.kits().join("codemap").to_string_lossy().into_owned();
        app.store
            .update(SandboxRef::parse("new").unwrap(), |r| {
                r.config_snapshot = Some(Box::new(sbxw_core::config::Config { kits: vec!["sbxw:codemap".into(), "sbxw:rust".into(), "/k/mine".into()], ..Default::default() }));
                r.kits = vec![codemap];
            })
            .unwrap();
        app.store.update(SandboxRef::parse("old").unwrap(), |r| r.kits = vec!["/k/gone".into()]).unwrap();
        let second = app.sandboxes().await;
        let row = |n: &str| serde_json::to_value(second.iter().find(|i| i.name == n).unwrap()).unwrap();
        assert_eq!(row("new")["kits_pending"], serde_json::json!(["sbxw:rust", "/k/mine"]));
        assert!(row("old").get("kits_pending").is_none());
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("inspect")).count(), 2, "once each, and none for the pending kits: {:?}", fake.log());
        assert!(fake.log().iter().all(|c| c.starts_with("ls ") || c.starts_with("inspect ") || c.starts_with("policy approval ls")), "{:?}", fake.log());
    }

    /// Rule (sbx 0.57): a sandbox sbx lists as unusable is never started,
    /// opened, typed into or brought up by sbxw, and sbxw saves no template
    /// of it (it could not take its secrets out). It can be removed.
    #[tokio::test]
    async fn a_sandbox_sbx_lists_as_unusable_is_never_started_opened_brought_up_or_saved() {
        use sbxw_core::session::{SessionKey, SessionKind};
        let (d, app, fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("broken", "unusable"), ("fine", "stopped")]),
            _ => sbx_answer(a),
        });
        let sb = SandboxRef::parse("broken").unwrap();
        let ws = d.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        app.store.update(&sb, |r| r.workspace = Some(ws.clone())).unwrap();
        let before = app.store.get(&sb);
        let refusal = sbxw_sbx::unusable_refusal("broken");
        assert_eq!(refusal, "sbx lists 'broken' as unusable: sbxw does not start it, type into it or bring it up. Save a template of it first if you need what it holds, then remove it.");
        let said = |e: anyhow::Error| format!("{e:#}");

        // A bring-up: nothing recorded, applied or started.
        let req = app.bring_up_request(sb.clone(), ws.clone(), sbxw_core::config::Config::default(), vec![], false, crate::provision::Consent::Checked(vec![]));
        assert_eq!(said(app.provision(req, None).await.unwrap_err()), refusal);
        assert_eq!(app.store.get(&sb), before, "nothing recorded");
        // An open of each kind that would start it, which is also how a line is typed into it.
        let thread = sbxw_core::ThreadName::parse("api").unwrap();
        for kind in [SessionKind::Agent, SessionKind::Bash, SessionKind::KitAdd, SessionKind::Thread(thread.clone()), SessionKind::ThreadBash(thread.clone())] {
            let err = app.open_session(&SessionKey::new(sb.clone(), kind.clone())).await.err().map(said);
            assert_eq!(err.as_deref(), Some(refusal.as_str()), "{kind:?}");
        }
        assert_eq!(app.push_as_person(&sb, SessionKind::Agent, "hello").await, Err(refusal.clone()));
        // A start for a thread or a plan's CI.
        assert_eq!(said(app.ensure_running_for_thread(&sb).await.unwrap_err()), refusal);
        // A template: refused with the command to run by hand, alone or before a recreation.
        let by_hand = "sbxw does not save a template of 'broken': sbx lists it as unusable, and sbxw cannot start it to take its secrets out first. \
                       To keep what it holds, run `sbx template save broken rescue:1` yourself, then remove it. \
                       That template holds the sandbox's sbxw token and its agent's sign-in: keep it to yourself.";
        assert_eq!(said(app.save_template(&sb, "rescue:1").await.unwrap_err()), by_hand);
        assert_eq!(said(app.recreate(&sb, Some("rescue:1")).await.unwrap_err()), format!("Nothing was removed: the snapshot 'rescue:1' could not be saved: {by_hand}"));
        let log = fake.log();
        assert!(log.iter().all(|c| c.starts_with("ls ") || c.starts_with("--version")), "sbx was only asked what exists: {log:?}");

        // The same doors stay open for a stopped sandbox, and an unusable one can be removed.
        app.ensure_running_for_thread(&SandboxRef::parse("fine").unwrap()).await.unwrap();
        app.remove(std::slice::from_ref(&sb)).await.unwrap();
        assert!(fake.log().iter().any(|c| c.starts_with("rm --force") && c.ends_with(" broken")), "{:?}", fake.log());
    }

    #[tokio::test]
    async fn a_recreation_saves_its_snapshot_first_and_stops_when_the_save_fails() {
        let existing = crate::testing::agent_sbx(Some("0.51.0"), &[("myapp", "claude")]);
        let (d, app, fake) = app_with(move |a: &[String]| match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["template", "save", _, "bad:1"] => Output::fail(1, "ERROR: the image the sandbox was created from is not in the local store"),
            _ => existing(a),
        });
        let sb = SandboxRef::parse("myapp").unwrap();
        let ws = d.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        app.store.update(&sb, |r| r.workspace = Some(ws.clone())).unwrap();
        let at = |log: &[String], what: &str| log.iter().position(|c| c.contains(what)).unwrap_or_else(|| panic!("no `{what}` in {log:?}"));

        // A tag that is not one: refused, and sbx is asked nothing about a template or a removal.
        for bad in ["", " ", "-f", "a b"] {
            let e = format!("{:#}", app.recreate(&sb, Some(bad)).await.unwrap_err());
            assert!(e.starts_with("Nothing was removed: the snapshot") && e.contains("is not a template tag"), "{bad:?}: {e}");
        }
        // A save that fails: the sandbox stays.
        let e = format!("{:#}", app.recreate(&sb, Some("bad:1")).await.unwrap_err());
        assert!(e.starts_with("Nothing was removed: the snapshot 'bad:1' could not be saved: ") && e.contains("not in the local store"), "{e}");
        let log = fake.log();
        assert!(log.iter().any(|c| c.starts_with("template save myapp bad:1")), "{log:?}");
        assert!(!log.iter().any(|c| c.starts_with("rm ") || c.starts_with("create ")), "nothing removed or created: {log:?}");
        assert!(app.store.exists(&sb));

        // A save that works: secrets out, template, then the removal and the creation.
        app.recreate(&sb, Some(" good:1 ")).await.unwrap();
        let log = fake.log();
        let save = at(&log, "template save myapp good:1");
        assert!(log[..save].iter().any(|c| c.starts_with("exec myapp") && c.contains("rm -f /home/agent/.sbxw/token")), "its secrets are taken out first: {log:?}");
        assert!(save < at(&log, "rm --force") && at(&log, "rm --force") < at(&log, "create claude"), "{log:?}");
        assert_eq!(log.iter().filter(|c| c.starts_with("template save")).count(), 2, "one save per asked snapshot, none restored: {log:?}");
        assert!(!log.iter().any(|c| c.starts_with("volume ")), "a recreation touches no volume: {log:?}");

        // Without a snapshot: as before, no template.
        app.recreate(&sb, None).await.unwrap();
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("template")).count(), 2);
    }

    /// Rule (the Codex plan, S1): which agent a sandbox runs is what sbxw
    /// recorded at its creation, else what `sbx ls` names; an agent sbxw
    /// does not run is listed with its name and is no kind at all. Each
    /// Claude-only feature asks the kind: refused for Codex and for an
    /// unknown agent with the core's sentence, before the sandbox is asked
    /// anything, and allowed for Claude Code.
    #[tokio::test]
    async fn a_sandbox_s_agent_decides_what_sbxw_offers_it() {
        use sbxw_core::agent_kind::{AgentKind, Feature};
        use sbxw_core::session::SessionKind;
        let (_d, app, fake) = app_with(crate::testing::agent_sbx(Some("0.55.0"), &[("cl", "claude"), ("cx", "codex"), ("theirs", "copilot"), ("made", "claude")]));
        let sb = |n: &str| SandboxRef::parse(n).unwrap();
        // "made" was created by sbxw with Codex: the record says so, and wins.
        app.store.update(sb("made"), |r| r.agent = AgentKind::Codex).unwrap();
        assert_eq!(app.kind_of(&sb("made")), Some(AgentKind::Codex));
        assert_eq!(app.kind_of(&sb("cx")), Some(AgentKind::Claude), "not listed yet and no record: what every sandbox of an older sbxw runs");

        // Listed with the agent sbx names, an unknown one included.
        let items = app.sandboxes().await;
        let agent = |n: &str| items.iter().find(|i| i.name == n).unwrap().agent.clone();
        assert_eq!([agent("cl"), agent("cx"), agent("theirs")], ["claude", "codex", "copilot"]);
        // Each row says its agent's name and the features it lacks, in the
        // shape and words of the dialog's `agents`: what a screen draws and
        // leaves out. `cx` has no record and was never listed before: its
        // row is Codex's from the first listing.
        let row = |n: &str| serde_json::to_value(items.iter().find(|i| i.name == n).unwrap()).unwrap();
        let offered = super::agents_offered();
        let dialog = |id: &str| offered.as_array().unwrap().iter().find(|a| a["id"] == id).unwrap().clone();
        assert_eq!((&row("cl")["agent_label"], &row("cl")["unsupported"]), (&serde_json::json!("Claude Code"), &serde_json::json!([])));
        for n in ["cx", "made"] {
            assert_eq!(row(n)["agent_label"], "Codex", "{n}");
            assert_eq!(row(n)["unsupported"], dialog("codex")["unsupported"], "{n}: the dialog's list, word for word");
        }
        assert_eq!(row("made")["agent"], "claude", "`agent` stays what sbx names, whatever the record says");
        assert_eq!(row("cx")["unsupported"][2], serde_json::json!({ "feature": "threads", "reason": "Threads of a Codex sandbox are not built yet" }));
        // The person's words are typed into a Codex session (`session_input`
        // is not listed any more); files with a message are not.
        let cx_row = row("cx");
        let lacks: Vec<&str> = cx_row["unsupported"].as_array().unwrap().iter().map(|u| u["feature"].as_str().unwrap()).collect();
        assert_eq!(lacks, ["remote_control", "chrome", "threads", "lead", "api_key", "template", "session_files", "session_commands"]);
        assert_eq!(row("cx")["unsupported"][6]["reason"], "Attaching files to a Codex message from sbxw is not built yet");
        // An agent sbxw does not run: its own word, and every feature with
        // the core's sentence. The tooling batch is no screen's control.
        assert_eq!(row("theirs")["agent_label"], "copilot");
        let all: Vec<_> = Feature::ALL
            .into_iter()
            .filter(|f| *f != Feature::ClaudeTooling)
            .map(|f| serde_json::json!({ "feature": f.as_str(), "reason": format!("{} needs an agent sbxw runs (claude, codex)", f.label()) }))
            .collect();
        assert_eq!(row("theirs")["unsupported"], serde_json::Value::Array(all));
        for n in ["cl", "cx", "theirs", "made"] {
            assert!(row(n)["unsupported"].as_array().unwrap().iter().all(|u| u["feature"] != "claude_tooling"), "{n}");
        }
        // An old record, from before it had an agent: what sbx names, and
        // Claude Code when sbx was not asked (an unreachable remote host).
        let old = crate::store::SandboxRecord { workspace: Some("/w".into()), ..Default::default() };
        assert!(serde_json::to_value(&old).unwrap().get("agent").is_none(), "an old record names no agent");
        assert_eq!(super::agent_row(&old, "claude"), ("Claude Code".to_string(), vec![]));
        assert_eq!(super::agent_row(&old, old.agent.sbx_agent()), ("Claude Code".to_string(), vec![]), "not asked: the record's");
        assert_eq!(super::agent_row(&old, "codex"), ("Codex".to_string(), super::lacking(Some(AgentKind::Codex))));
        assert_eq!(super::agent_row(&old, ""), (String::new(), super::lacking(None)), "sbx named none: no label, no feature");
        let made = app.store.get(sb("made"));
        assert_eq!(super::agent_row(&made, made.agent.sbx_agent()).0, "Codex", "a Codex record on an unreachable host");

        let kinds = ["cl", "cx", "theirs", "made"].map(|n| app.kind_of(&sb(n)));
        assert_eq!(kinds, [Some(AgentKind::Claude), Some(AgentKind::Codex), None, Some(AgentKind::Codex)], "an agent sbxw does not run is never Claude Code");

        let said = |f: Feature, n: &str| app.unsupported(&sb(n), f);
        for f in Feature::ALL {
            assert_eq!(said(f, "cl"), None, "Claude Code has {f}");
            assert_eq!(said(f, "cx"), AgentKind::Codex.refusal(f), "{f}");
            assert_eq!(said(f, "theirs"), Some(format!("{} needs an agent sbxw runs (claude, codex)", f.label())), "{f}");
        }

        // Each way in, refused with the sentence and nothing asked of sbx.
        let asked = fake.log().len();
        let thread = sbxw_core::ThreadName::parse("api").unwrap();
        for (n, threads, remote, lead) in [
            ("cx", "Threads of a Codex sandbox are not built yet", "Remote Control is a Claude Code feature", "Team mode of a Codex sandbox is not built yet"),
            ("theirs", "A thread needs an agent sbxw runs (claude, codex)", "Remote Control needs an agent sbxw runs (claude, codex)", "Team mode needs an agent sbxw runs (claude, codex)"),
        ] {
            assert_eq!(app.settle_thread_repo(&sb(n), &thread, None).await, Err(threads.to_string()), "{n}");
            assert_eq!(app.settle_same_worktree(&sb(n), &thread).await, Err(threads.to_string()), "{n}");
            assert_eq!(app.remote_state(&sb(n), &SessionKind::Agent).await.map(|_| ()).map_err(|e| format!("{e:#}")), Err(remote.to_string()), "{n}");
            assert_eq!(app.remote_control(&sb(n), SessionKind::Agent).await.map_err(|e| format!("{e:#}")), Err(remote.to_string()), "{n}");
            assert_eq!(app.switch_to_login(&sb(n), SessionKind::Agent).await.map_err(|e| format!("{e:#}")), Err(remote.to_string()), "{n}");
            assert_eq!(app.lead_request(&sb(n)).await, Err(lead.to_string()), "{n}");
            assert_eq!(app.lead_install(&sb(n)).await, Err(lead.to_string()), "{n}");
            assert!(app.store.get(sb(n)).threads.is_empty() && !app.store.get(sb(n)).remote_control, "{n}: nothing recorded");
        }
        assert_eq!(fake.log().len(), asked, "{:?}", &fake.log()[asked..]);
        assert!(app.lead_states().is_empty(), "no lead waits");
        // The same doors are open for Claude Code.
        assert_eq!(app.settle_thread_repo(&sb("cl"), &thread, None).await, Ok(String::new()));
        assert_eq!(app.lead_install(&sb("cl")).await, Ok(()));
        let state = app.remote_state(&sb("cl"), &SessionKind::Agent).await.map(|_| ()).map_err(|e| format!("{e:#}"));
        assert!(!format!("{state:?}").contains("Claude Code feature"), "{state:?}");
        assert!(fake.log().iter().any(|c| c.starts_with("exec cl ")), "its sandbox was asked: {:?}", fake.log());

        // A template is taken from Claude Code only: where another agent
        // keeps its sign-in is not verified.
        let taken = |n: &'static str| {
            let app = app.clone();
            async move { app.save_template(&SandboxRef::parse(n).unwrap(), "mine:1").await.map(|_| ()).map_err(|e| format!("{e:#}")) }
        };
        let codex = "a template cannot be taken from a Codex sandbox yet: where Codex keeps its sign-in is not verified, so it could not be kept out of the template";
        assert_eq!(taken("cx").await, Err(codex.to_string()));
        assert_eq!(taken("made").await, Err(codex.to_string()), "the record's kind, whatever sbx lists");
        assert_eq!(taken("theirs").await, Err("a template cannot be taken from a sandbox that runs \"copilot\", an agent sbxw does not run".to_string()));
        assert!(fake.log().iter().all(|c| !c.starts_with("template") && !c.contains("rm -f")), "nothing taken out or saved: {:?}", fake.log());
        assert_eq!(taken("cl").await, Ok(()));
        assert!(fake.log().iter().any(|c| c.starts_with("template save cl")), "{:?}", fake.log());

        // A sandbox made again under a name may run another agent.
        app.remove(&[sb("cx")]).await.unwrap();
        assert_eq!(app.kind_of(&sb("cx")), Some(AgentKind::Claude), "what sbx said of the removed one is forgotten");

        // Two sandboxes on one workspace folder: its thread worktrees are
        // on the disk, so both would find them. The one whose agent has no
        // threads lists none, counts none and draws none; Claude Code's
        // listing is what it was.
        let ws = tempfile::tempdir().unwrap();
        for p in [".git", ".sbxw-worktrees/api", ".sbxw-worktrees/web"] {
            std::fs::create_dir_all(ws.path().join(p)).unwrap();
        }
        for n in ["cl", "made", "theirs"] {
            app.store.update(sb(n), |r| r.workspace = Some(ws.path().to_path_buf())).unwrap();
        }
        let names = |v: &super::ThreadsView| v.threads.iter().map(|t| t["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let found = [("api".to_string(), String::new()), ("web".to_string(), String::new())];
        let mine = app.threads(&sb("cl")).await;
        assert_eq!(names(&mine), ["api", "web"], "Claude Code: every worktree of its workspace, as before");
        assert_eq!(app.shown_thread_worktrees(&sb("cl")).await, found);
        let (_, repos) = app.worktree_graph(&sb("cl")).await.unwrap();
        // (The folder here is no real repository: one entry for the repo its
        // threads are in is what says the graph was asked for them.)
        assert_eq!(repos.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), [""], "and its graph has their repo");
        for n in ["made", "theirs"] {
            let none = app.threads(&sb(n)).await;
            assert!(none.threads.is_empty(), "{n}: {:?}", none.threads);
            assert_eq!((none.open, none.max), (0, mine.max), "{n}: no session open, the same limit");
            assert_eq!(app.shown_thread_worktrees(&sb(n)).await, [], "{n}");
            let (at, repos) = app.worktree_graph(&sb(n)).await.unwrap();
            assert!(at == ws.path() && repos.is_empty(), "{n}: its workspace, no thread to draw: {}", repos.len());
        }
    }

    /// Rule (the Codex plan, S1): the create dialog reads the agents it
    /// offers from `GET /api/template/status`, key `agents`: the core's
    /// list in order, each with its name and the features it lacks with
    /// their sentence. Its `agent` is the person's own pick: applied with
    /// no question, over the daemon config's, whose own `agent` is used
    /// only by a request without the field, after its grant.
    #[tokio::test]
    async fn the_dialog_reads_the_agents_and_its_pick_asks_nothing() {
        use sbxw_core::agent_kind::AgentKind;
        use sbxw_core::config::Config;
        let d = tempfile::tempdir().unwrap();
        let ws = d.path().join("w");
        std::fs::create_dir_all(&ws).unwrap();
        let cfg = Config { agent: AgentKind::Codex, template: String::new(), ..Config::default() };
        let (app, fake) = crate::testing::app_in_with_config(d.path(), cfg, crate::testing::agent_sbx(Some("0.55.0"), &[]));

        let defaults = app.create_defaults();
        assert_eq!(defaults["auto"], false, "the template's answer is still there");
        assert_eq!(
            defaults["agents"],
            serde_json::json!([
                { "id": "claude", "label": "Claude Code", "unsupported": [] },
                { "id": "codex", "label": "Codex", "unsupported": [
                    { "feature": "remote_control", "reason": "Remote Control is a Claude Code feature" },
                    { "feature": "chrome", "reason": "Claude in Chrome is a Claude Code feature" },
                    { "feature": "threads", "reason": "Threads of a Codex sandbox are not built yet" },
                    { "feature": "lead", "reason": "Team mode of a Codex sandbox is not built yet" },
                    { "feature": "api_key", "reason": "An API key given at creation is Anthropic's, for Claude Code: a Codex sandbox takes none" },
                    { "feature": "template", "reason": "A template is a snapshot of a Claude Code sandbox: a Codex sandbox starts from sbx's image" },
                    { "feature": "session_files", "reason": "Attaching files to a Codex message from sbxw is not built yet" },
                    { "feature": "session_commands", "reason": "sbxw's skills and commands are not installed for Codex" },
                ] },
            ])
        );

        let path = ws.to_string_lossy().into_owned();
        let form = |agent: Option<AgentKind>, approved: Vec<String>| super::CreateForm { agent, approved, ..Default::default() };
        let created = |name: &str| fake.log().into_iter().find(|c| c.starts_with("create") && c.contains(&format!(" --name {name} ")));
        let line = "agent: Codex (this project's code and prompts go to OpenAI)".to_string();
        // No pick: the file's Codex, which is a grant. Refused with its
        // line, nothing created.
        let e = app.create(SandboxRef::parse("asked").unwrap(), &path, form(None, vec![]), None).await.unwrap_err();
        assert_eq!(crate::store::needs_approval(&e).unwrap().grants, [line.clone()]);
        assert!(created("asked").is_none());
        // An explicit Claude Code over the file's Codex: created, no
        // question, no grant recorded.
        app.create(SandboxRef::parse("picked-cl").unwrap(), &path, form(Some(AgentKind::Claude), vec![]), None).await.unwrap();
        assert!(created("picked-cl").unwrap().starts_with("create claude "));
        assert!(app.store.all_approved_grants().values().all(|lines| !lines.contains(&line)), "{:?}", app.store.all_approved_grants());
        // A picked Codex: created, no question either.
        app.create(SandboxRef::parse("picked-cx").unwrap(), &path, form(Some(AgentKind::Codex), vec![]), None).await.unwrap();
        assert!(created("picked-cx").unwrap().starts_with("create codex "));
        assert_eq!(app.store.get(SandboxRef::parse("picked-cx").unwrap()).agent, AgentKind::Codex);
        // The daemon's standing API key (this app was built with one) is
        // Claude Code's: not stored for the Codex sandbox, and not refused.
        // sbx's list of secrets is read for the sign-in warning (`secret
        // ls`, names only); nothing is set.
        assert!(fake.log().iter().all(|c| !c.starts_with("secret") || c.starts_with("secret ls")), "{:?}", fake.log());
        // With the grant, the file's agent is used.
        app.create(SandboxRef::parse("granted").unwrap(), &path, form(None, vec![line]), None).await.unwrap();
        assert!(created("granted").unwrap().starts_with("create codex "));
    }

    #[tokio::test]
    async fn a_chat_is_never_recreated() {
        let (_d, app, fake) = app_with(sbx_answer);
        let n = SandboxRef::parse("chat-1").unwrap();
        app.store.update(&n, |r| {
            r.chat = true;
            r.workspace = Some("/w/chat-1".into());
        })
        .unwrap();
        let e = app.recreate(&n, None).await.unwrap_err();
        assert!(format!("{e:#}").contains("chat"), "{e:#}");
        assert!(fake.log().iter().all(|c| !c.starts_with("rm")), "nothing removed");
    }

    #[tokio::test]
    async fn the_policy_panel_lists_blocked_hosts_from_the_json_log() {
        let (_d, app, _fake) = app_with(|a: &[String]| {
            if a.starts_with(&["policy".into(), "log".into()]) && a.contains(&"json".to_string()) {
                return Output::ok(
                    r#"{"updated_at":"x","allowed":[],"blocked":[{"host":"registry.npmjs.org:443","rule":"default-deny-all","reason":"no matching allow rule","count":2,"last_seen":"2026-10-26T09:00:00Z"}]}"#,
                );
            }
            sbx_answer(a)
        });
        let p = app.policy_panel(&SandboxRef::parse("myapp").unwrap()).await;
        assert_eq!(p.blocked.len(), 1);
        assert_eq!(p.blocked[0].resource, "registry.npmjs.org");
        assert_eq!(p.log.rows.len(), 1, "the log view is built from the same document");
    }

    #[tokio::test]
    async fn a_partial_removal_forgets_only_what_went() {
        let (_d, app, _fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("rm") => Output {
                code: Some(1),
                stdout: br#"[{"action":"removed","name":"a"},{"action":"failed","name":"b","error":"busy"}]"#.to_vec(),
                stderr: vec![],
            },
            _ => sbx_answer(a),
        });
        let (a, b) = (SandboxRef::parse("a").unwrap(), SandboxRef::parse("b").unwrap());
        for n in [&a, &b] {
            app.store.update(n, |r| r.chat = false).unwrap();
        }
        let e = app.remove(&[a.clone(), b.clone()]).await.unwrap_err();
        assert!(format!("{e:#}").contains("'b': busy"), "{e:#}");
        assert!(!app.store.exists(sbxw_core::SandboxRef::parse("a").unwrap()) && app.store.exists(sbxw_core::SandboxRef::parse("b").unwrap()));
    }

    fn on(version: &'static str, rest: impl Fn(&[String]) -> Option<Output> + Send + Sync + 'static) -> impl Fn(&[String]) -> Output + Send + Sync + 'static {
        move |a: &[String]| match a.first().map(String::as_str) {
            Some("--version") => Output::ok(&format!("sbx version {version}\n")),
            _ => rest(a).unwrap_or_else(|| sbx_answer(a)),
        }
    }

    #[tokio::test]
    async fn a_port_with_no_host_port_is_sbx_s_pick_on_0_54_and_the_sandbox_port_before() {
        // What sbx 0.54 printed on the person's Mac, verbatim.
        let said = r#"[{"action":"published","host_ip":"127.0.0.1","host_port":49152,"sandbox_port":3000,"protocol":"tcp4"}]"#;
        let (_d, app, fake) = app_with(on("0.54.0", move |a| (a[0] == "port" && a[1] == "publish").then(|| Output::ok(said))));
        let web = SandboxRef::parse("web").unwrap();
        let p = app.publish_port(&web, 3000, None, None, None).await.unwrap();
        assert_eq!((p.host_ip.as_str(), p.host_port, p.assigned, p.note.as_deref()), ("127.0.0.1", 49152, true, None));
        assert!(fake.log().iter().any(|c| c == "port publish web 3000 --format json"), "{:?}", fake.log());
        let fixed = app.publish_port(&web, 3000, Some(8080), None, None).await.unwrap();
        assert_eq!((fixed.host_port, fixed.assigned), (8080, false));
        assert!(fake.log().iter().any(|c| c == "port publish web 127.0.0.1:8080:3000"), "{:?}", fake.log());
        let fixed = app.publish_port(&web, 3000, Some(8081), Some("127.0.0.2".into()), None).await.unwrap();
        assert_eq!((fixed.host_ip.as_str(), fixed.host_port), ("127.0.0.2", 8081));
        assert!(fake.log().iter().any(|c| c == "port publish web 127.0.0.2:8081:3000"), "{:?}", fake.log());

        // Another host IP with no host port: refused, nothing run.
        let ran = fake.log().len();
        let e = app.publish_port(&web, 3000, None, Some("127.0.0.2".into()), None).await.unwrap_err();
        assert_eq!(format!("{e:#}"), sbxw_sbx::AUTO_PORT_LOOPBACK_ONLY);
        assert_eq!(fake.log().len(), ran, "{:?}", fake.log());

        let (_d, app, fake) = app_with(on("0.53.1", |_| None));
        let p = app.publish_port(&web, 3000, None, None, None).await.unwrap();
        assert_eq!((p.host_port, p.assigned), (3000, false), "today's default");
        assert_eq!(p.note.as_deref(), Some(super::AUTO_PORT_NEEDS_054));
        assert!(!fake.log().iter().any(|c| c.contains("::")), "no automatic spec is sent before 0.54: {:?}", fake.log());
    }

    #[test]
    fn a_policy_check_target_is_a_host_and_maybe_a_port_or_nothing_runs() {
        assert_eq!(super::check_target(" GitHub.com:443 ").unwrap(), "github.com:443");
        assert_eq!(super::check_target("pypi.org").unwrap(), "pypi.org");
        for bad in ["", "-rf", "a.com:0", "a.com:99999", "a.com:x", "a.com;rm -rf /", "--sandbox=x", "a b.com", "localhost:80", "10.0.0.1"] {
            assert!(super::check_target(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_policy_check_names_the_rule_and_its_id_on_0_54_only() {
        let (_d, app, fake) = app_with(on("0.54.0", |a| match (a[0].as_str(), a.get(1).map(String::as_str)) {
            ("policy", Some("check")) => Some(Output::ok("ALLOWED pypi.org:443 by rule b-12 (allow network pypi.org)\n")),
            ("policy", Some("ls")) => Some(Output::ok("RULE ID   DECISION   RESOURCE\nb-12      allow      pypi.org\n")),
            _ => None,
        }));
        let web = SandboxRef::parse("web").unwrap();
        let c = app.policy_check(&web, "pypi.org:443").await.unwrap();
        assert!(c.supported);
        assert_eq!(c.rule.as_deref(), Some("b-12"));
        assert_eq!(c.rule_id.as_deref(), Some("b-12"), "removable through policy rm");
        assert!(c.raw.contains("ALLOWED"));
        assert!(fake.log().iter().any(|l| l == "policy check network --sandbox web pypi.org:443"), "{:?}", fake.log());
        assert!(matches!(app.policy_check(&web, "x.com; rm").await, Err(super::CheckRefused::Bad(_))));

        let (_d, app, fake) = app_with(on("0.53.0", |_| None));
        let c = app.policy_check(&web, "pypi.org").await.unwrap();
        assert!(!c.supported && c.note.is_some());
        assert!(!fake.log().iter().any(|l| l.starts_with("policy check")));
    }

    #[tokio::test]
    async fn the_mcp_mode_is_sbx_s_word_or_unknown_never_an_error() {
        let (_d, app, _f) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("inspect") if a[1] == "new" => Output::ok(r#"{"name":"new","kits":[],"mcp":{"mode":"dynamic","servers":["github",{"name":"notion"}]}}"#),
            Some("inspect") => Output::ok(r#"{"name":"old","kits":[]}"#),
            _ => sbx_answer(a),
        });
        let m = app.sandbox_mcp(&SandboxRef::parse("new").unwrap()).await.unwrap();
        assert!(m.supported);
        assert_eq!((m.mode.as_str(), m.servers.as_slice()), ("dynamic", &["github".to_string(), "notion".to_string()][..]));
        let m = app.sandbox_mcp(&SandboxRef::parse("old").unwrap()).await.unwrap();
        assert!(!m.supported);
        assert_eq!((m.mode.as_str(), m.note.as_deref()), ("unknown", Some(super::MCP_NEEDS_054)));
    }

    #[tokio::test]
    async fn the_ssh_reminder_shows_on_0_54_where_ssh_is_set_up_until_setup_runs() {
        let (d, app, fake) = app_with(on("0.54.0", |_| None));
        let s = app.ssh_status().await;
        assert!(!s.configured && !s.refresh_due, "no *.sbx block, no reminder");
        // `Paths::under(dir)`: the test's directory stands for the home.
        let home = app.store.paths.root.parent().unwrap().to_path_buf();
        assert!(home.starts_with(d.path()));
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/config"), "Host *.sbx\n  ProxyCommand sbx ssh-proxy %h\n").unwrap();
        assert!(app.ssh_status().await.refresh_due);
        let after = app.ssh_setup().await.unwrap();
        assert!(fake.log().iter().any(|l| l == "setup ssh"));
        assert_eq!((after.refresh_due, after.refreshed_at.as_deref()), (false, Some("0.54.0")));

        let (d2, old, _f) = app_with(on("0.53.0", |_| None));
        let home = old.store.paths.root.parent().unwrap().to_path_buf();
        assert!(home.starts_with(d2.path()));
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/config"), "Host *.sbx\n").unwrap();
        assert!(!old.ssh_status().await.refresh_due, "an older sbx asks for nothing");
    }

    #[tokio::test]
    async fn folders_are_added_to_a_running_sandbox_listed_exported_and_removed() {
        use super::CheckRefused;
        use std::path::PathBuf;
        // sbx 0.54, whose `sbx mount` adds a folder to a running sandbox; it
        // refuses one folder, as a mount policy would.
        let (d, app, fake) = app_with(on("0.54.0", |a| match a[0].as_str() {
            "ls" => Some(crate::testing::ls(&[("multi", "running")])),
            "mount" if a[2].contains("locked") => Some(Output { code: Some(1), stdout: vec![], stderr: b"ERROR: mount policy denies this folder\n".to_vec() }),
            _ => None,
        }));
        let [ws, docs, lib, data, more, locked] = ["ws", "docs", "lib", "data", "more", "locked"].map(|n| {
            let p = d.path().join(n);
            std::fs::create_dir_all(&p).unwrap();
            p.canonicalize().unwrap().to_string_lossy().into_owned()
        });
        // As the create dialog leaves it: the workspace, two folders beside it.
        let name = SandboxRef::parse("multi").unwrap();
        let made = |p: &str, readonly| crate::store::MountRecord { path: p.into(), readonly, target: None, added: false };
        app.store
            .update(&name, |r| {
                r.workspace = Some(PathBuf::from(&ws));
                r.mounts = vec![made(&docs, true), made(&lib, false)];
            })
            .unwrap();

        // Read-only at its own path is HOST:HOST:ro, `HOST:ro` being a mount at `ro`.
        app.add_folder(&name, &data, "", true).await.unwrap();
        let f = app.add_folder(&name, &more, "/workspace/more/", false).await.unwrap();
        let log = fake.log();
        assert!(log.contains(&format!("mount multi {data}:{data}:ro --no-input")), "{log:?}");
        assert!(log.contains(&format!("mount multi {more}:/workspace/more --no-input")), "{log:?}");
        let listed: Vec<_> = f.folders.iter().map(|x| (x.path.as_str(), x.target.as_deref(), x.readonly, x.origin)).collect();
        assert_eq!(
            listed,
            [
                (ws.as_str(), None, false, "workspace"),
                (docs.as_str(), None, true, "created"),
                (lib.as_str(), None, false, "created"),
                (data.as_str(), None, true, "added"),
                (more.as_str(), Some("/workspace/more"), false, "added"),
            ]
        );
        assert_eq!(f.folders[4].line, format!("mount (read-write): {more} at /workspace/more"));
        assert!(f.running && f.local && f.cannot_add.is_none(), "{f:?}");

        // Refused before sbx is asked, in the create dialog's words where the
        // check is its own (`check_folder`).
        let refused = |r: Result<super::Folders, CheckRefused>| match r {
            Err(CheckRefused::Bad(why)) => why,
            other => format!("not refused: {other:?}"),
        };
        let inner = format!("{ws}/frontend");
        std::fs::create_dir_all(&inner).unwrap();
        let (file, sub, around) = (format!("{ws}/README"), format!("{data}/sub"), d.path().to_string_lossy().into_owned());
        std::fs::write(&file, "x").unwrap();
        let mut bad = vec![];
        for (path, target, why) in [
            (docs.as_str(), "", "already mounted in this sandbox"),
            (inner.as_str(), "", "are nested: sbx mounts only the outer one"),
            (around.as_str(), "", "are nested"),
            (sub.as_str(), "", "is not a directory"),
            (file.as_str(), "", "is not a directory"),
            ("relative/dir", "", "give the folder's full path"),
            (locked.as_str(), "/home/agent", "would hide the agent's home"),
            (locked.as_str(), "/home", "would hide the agent's home"),
            (locked.as_str(), "/workspace/more/x", "are nested inside the sandbox"),
            (locked.as_str(), data.as_str(), "already one of its folders"),
            (locked.as_str(), "data", "TARGET must be an absolute path"),
            (locked.as_str(), "/workspace/../etc", "without '..'"),
            (locked.as_str(), "/a:b", "containing ':'"),
        ] {
            let why_not = refused(app.add_folder(&name, path, target, true).await);
            if !why_not.contains(why) {
                bad.push(format!("{path} at {target:?}: {why_not}"));
            }
        }
        std::fs::create_dir_all(&sub).unwrap();
        let why_not = refused(app.add_folder(&name, &sub, "", true).await);
        if !why_not.contains("are nested") {
            bad.push(format!("inside an added folder: {why_not}"));
        }
        assert!(bad.is_empty(), "{bad:#?}");
        // sbx's own refusal is the answer, and nothing is recorded.
        let e = app.add_folder(&name, &locked, "", false).await.unwrap_err();
        assert!(matches!(&e, CheckRefused::Failed(_)) && e.to_string().contains("mount policy denies this folder"), "{e}");
        assert_eq!(app.store.get(&name).mounts.len(), 4);
        // A sandbox that does not run is not started for it, and the dialog
        // says why before anything is typed; sbxw's own get no folder.
        let idle = SandboxRef::parse("idle").unwrap();
        app.store.update(&idle, |r| r.workspace = Some(PathBuf::from(&ws))).unwrap();
        let why = app.folders(&idle).await.unwrap().cannot_add.unwrap();
        assert!(why.contains("'idle' is not running: start it"), "{why}");
        assert_eq!(refused(app.add_folder(&idle, &locked, "", true).await), why);
        let jarvis = SandboxRef::parse(crate::svc::jarvis_sandbox::NAME).unwrap();
        assert!(refused(app.add_folder(&jarvis, &locked, "", true).await).contains("sbxw's own sandboxes"));

        // The environment file lists every folder beside the workspace.
        let env = app.render_env_file(&name, None).await.unwrap().yaml;
        for line in ["  - path: ./docs\n    readOnly: true\n", "  - path: ./lib\n", "  - path: ./data\n    readOnly: true\n", "  - path: ./more\n    target: /workspace/more\n"] {
            assert!(env.contains(line), "{line:?} in\n{env}");
        }

        // Removed with the host path and target they were mounted with; a
        // creation folder is not.
        app.remove_folder(&name, &more, Some("/workspace/more")).await.unwrap();
        let f = app.remove_folder(&name, &data, None).await.unwrap();
        let log = fake.log();
        assert!(log.contains(&format!("umount multi {more}:/workspace/more --no-input")), "{log:?}");
        assert!(log.contains(&format!("umount multi {data}:{data} --no-input")), "{log:?}");
        assert!(f.folders.iter().all(|x| x.origin != "added"), "{f:?}");
        assert!(refused(app.remove_folder(&name, &docs, None).await).contains("was not added from the Folders dialog"));
        // Stopped, it is removed too: sbx forgets the saved mount.
        app.store.update(&idle, |r| r.mounts.push(crate::store::MountRecord { path: PathBuf::from(&data), readonly: true, target: None, added: true })).unwrap();
        app.remove_folder(&idle, &data, None).await.unwrap();
        assert!(fake.log().contains(&format!("umount idle {data}:{data} --no-input")));
        assert!(app.store.get(&idle).mounts.is_empty());
        // Never --force nor --workdir: sbx's working-directory prompt is not met.
        assert!(!fake.log().iter().any(|c| c.contains("--force") || c.contains("--workdir")), "{:?}", fake.log());

        // An older sbx has no `sbx mount`: said before anything runs.
        let (_d, old, _) = app_with(on("0.53.0", |_| None));
        old.store.update(&name, |r| r.workspace = Some(PathBuf::from(&ws))).unwrap();
        assert_eq!(refused(old.add_folder(&name, &data, "", true).await), super::MOUNT_NEEDS_054);
    }
}
