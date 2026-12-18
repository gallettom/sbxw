//! Bringing a sandbox up: one pipeline for every way in — `sbxw up`, the
//! create and chat dialogs, Duplicate, the island's ephemeral chat.
//!
//! Steps are announced before the first one runs (a slow image pull must not
//! look wedged), each reported as it starts; `sbx`'s output streams underneath
//! as detail lines. The sink is an argument, not a thread-local: the caller
//! decides where it goes (every browser tab, the terminal that typed
//! `sbxw up`, or nowhere).
//!
//! What must hold, in order, and why:
//! 1. creation carries every kit (`--kit`, credentials first) and the ports
//!    (`-p`): creation is the only moment kits apply whole. A busy host port
//!    409s the create, so it is retried without them;
//! 2. the in-sandbox tooling (token, trust, hooks, statusLine, relay) is one
//!    `sbx exec`, merged and idempotent;
//! 3. the egress policy goes in before any `kit add`, whose startup commands
//!    need it; sbxw's own rule is the **agent** port, never the UI port;
//! 4. host aliases are best effort (the daemon cannot answer sudo) and parked;
//! 5. ports are re-published once the sandbox runs, by a task the daemon owns.

use crate::app::App;
use crate::{bundled, cache};
use crate::bus::{Event, ProvisionEvent};
use crate::store::MountRecord;
use anyhow::{anyhow, bail, Context, Result};
use sbxw_core::agent_kind::{self, AgentKind, Feature};
use sbxw_core::artifacts;
use sbxw_core::config::Config;
use sbxw_core::kits;
use sbxw_core::ports::{self, WantedPort};
use sbxw_core::progress::{self, Progress, Sink, Step};
use sbxw_core::remote;
use sbxw_core::templates;
use sbxw_core::tooling::{self, Tooling};
use sbxw_core::SandboxRef;
use sbxw_sbx::CreateOpts;
use crate::carving;
use crate::host::Host;
use crate::remotes::Remote;
use crate::svc::timings::{self, step};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct BringUp {
    pub name: SandboxRef,
    pub workspace: PathBuf,
    pub ro: Vec<String>,
    /// Extra directories mounted writable beside the workspace.
    pub rw: Vec<String>,
    /// Carves the person chose in the create dialog, over the config's own
    /// (`sbxw.toml`'s `[[carve]]`): absolute host paths, no consent needed.
    pub carve: Vec<sbxw_core::config::Carve>,
    /// The project config, remembered for the sandbox so later attaches use the
    /// same `env`.
    pub config: Config,
    pub extra_ports: Vec<WantedPort>,
    pub chat: bool,
    /// Store `ANTHROPIC_API_KEY` as the global `anthropic` secret.
    pub api_key: Option<String>,
    /// What to do about an automatic template (`template = "auto"`).
    pub template: templates::Choice,
    /// Create it for Remote Control: no credentials from sbxw, a claude.ai
    /// login inside instead (`sbxw_core::remote`). Only a new sandbox takes
    /// it; a recorded one keeps its choice.
    pub remote_control: bool,
    /// Start its agent with `--chrome` from now on (Claude in Chrome).
    pub chrome: bool,
    /// Clone this into `workspace` first, on the sandbox's host, when
    /// `workspace` does not exist yet (`sbxw up --git <url>`).
    pub git: Option<String>,
    /// Whether the config's host-access grants are checked here.
    pub consent: Consent,
    /// The agent to create it with, when it is not the config's: the
    /// person's own pick (the create dialog's control, `sbxw up --agent`),
    /// or the recorded kind of the sandbox a Duplicate or a Recreate starts
    /// from. `None`: the config's `agent`, which is read only once its grant
    /// is approved. Only a new sandbox takes it: an existing one keeps the
    /// agent it was created with.
    pub agent: Option<AgentKind>,
    /// `api_key` is the daemon's standing one (it was started with
    /// `--use-api-key`), not asked for this sandbox: left out, with a line,
    /// for an agent that takes none, where one asked for is refused.
    pub standing_api_key: bool,
}

/// Refuse what `req` asks for itself that a sandbox of `kind` does not have,
/// each with its sentence (`agent_kind::refusal`): Remote Control, Claude in
/// Chrome, an API key. `kind` is `None` for an agent sbxw does not run.
fn refuse_unsupported(kind: Option<AgentKind>, req: &BringUp) -> Result<()> {
    let key = !req.standing_api_key && req.api_key.as_deref().is_some_and(|k| !k.trim().is_empty());
    for (asked, feature) in [(req.remote_control, Feature::RemoteControl), (req.chrome, Feature::Chrome), (key, Feature::ApiKey)] {
        if let (true, Some(why)) = (asked, agent_kind::refusal(kind, feature)) {
            bail!("{why}");
        }
    }
    Ok(())
}

/// The agent of a sandbox that exists: what sbxw recorded when it is not the
/// default, else what its `sbx ls` row says. `None` for an agent sbxw does
/// not run: never Claude Code for want of a better answer.
pub fn existing_kind(rec: &crate::store::SandboxRecord, sbx_agent: &str) -> Option<AgentKind> {
    match rec.agent.is_default() {
        false => Some(rec.agent),
        true => AgentKind::from_sbx(sbx_agent),
    }
}

/// Why no template is taken from a sandbox of `kind` (`sbx_agent` is what
/// its `sbx ls` row names), or `None` for Claude Code. A template must never
/// carry a sign-in, and where another agent keeps its one is not verified:
/// the files a snapshot takes out first (`templates::SECRETS`) are sure for
/// Claude Code only.
pub fn template_refusal(kind: Option<AgentKind>, sbx_agent: &str) -> Option<String> {
    match kind {
        Some(AgentKind::Claude) => None,
        Some(other) => Some(format!(
            "a template cannot be taken from a {} sandbox yet: where {0} keeps its sign-in is not verified, so it could not be kept out of the template",
            other.label()
        )),
        None => Some(format!("a template cannot be taken from a sandbox that runs {sbx_agent:?}, an agent sbxw does not run")),
    }
}

/// Refuse a creation with `kind` on an sbx that was not checked with it,
/// before any work is done for it. A sandbox that exists is reused whatever
/// this sbx is, so it is let through: the bring-up says what it runs.
async fn check_agent_or_reuse(sbx: &sbxw_sbx::Sbx, name: &sbxw_core::SandboxName, kind: AgentKind) -> Result<()> {
    match sbx.check_agent(kind).await {
        Err(e) if !sbx.exists(name).await => Err(e),
        _ => Ok(()),
    }
}

/// How a bring-up's config was reached, which decides whether its
/// host-access grants (`sbxw_core::consent`) are checked against what the
/// person approved for that file. Either way, the lines carried are the ones
/// the person has just said yes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consent {
    /// Read from its file for this bring-up (`sbxw up`, a chat): checked here.
    Check(Vec<String>),
    /// Checked by the caller already (the create dialog checks the daemon's
    /// config before adding the folders the person picked), or the recorded
    /// config of an earlier bring-up (Duplicate, Recreate). A remote host's
    /// `sbxw.toml`, which the bring-up reads itself, is still checked.
    Checked(Vec<String>),
}

/// Kit startup: the timeout before an automatic template is given up on, the
/// poll interval, and how long the guest is left to start the commands.
const STARTUP_TIMEOUT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(20 * 60) };
const STARTUP_POLL: Duration = if cfg!(test) { Duration::from_millis(10) } else { Duration::from_secs(2) };
const STARTUP_SETTLE: Duration = if cfg!(test) { Duration::ZERO } else { Duration::from_secs(15) };
/// How long a template's builder sandbox is given to start.
/// How long a quiet process list stands in for an end marker that never
/// came (a kit written before the markers, a guest whose `/proc` hides the
/// boot id): the old judgement, held for longer.
const MARKER_GRACE: Duration = if cfg!(test) { Duration::ZERO } else { Duration::from_secs(60) };
/// A mirrored kit no sandbox uses is kept this long after its last use.
const MIRROR_UNUSED_FOR: Duration = Duration::from_secs(7 * 86_400);
const BUILDER_BOOT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(60) };
/// A background template build that failed is tried again, at the first
/// creation that wants it, after this; doubled at each failure in a row, up
/// to [`BUILD_RETRY_MAX`]. Long in tests: "not at once" is what they check.
const BUILD_RETRY: Duration = Duration::from_secs(10 * 60);
const BUILD_RETRY_MAX: Duration = Duration::from_secs(12 * 3600);

/// One automatic template's background build, by `<host>/<tag>`.
#[derive(Debug, Default)]
pub(crate) struct BuildState {
    running: bool,
    /// Failures in a row.
    failures: u32,
    /// Not started again before this.
    retry_at: Option<std::time::Instant>,
}

/// What [`App::build_template_later`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuildStatus {
    Started,
    Running,
    /// The last build failed: none is started before this much longer.
    Waiting(Duration),
}

/// The wait after `failures` failed builds in a row.
fn retry_delay(failures: u32) -> Duration {
    BUILD_RETRY.saturating_mul(1u32 << failures.saturating_sub(1).min(10)).min(BUILD_RETRY_MAX)
}

/// The pre-warm of sbx's assembled image (template plus kits), which sbx
/// makes at the first creation with a template and a kit list and caches:
/// about 11 s that the daemon pays in the background instead of the next
/// person's creation. See [`App::warm_later`].
#[derive(Default)]
pub(crate) struct Warming {
    /// Templates waiting to be warmed, per host; a host with an entry has
    /// its one worker running.
    queues: std::collections::HashMap<sbxw_core::names::HostName, std::collections::VecDeque<Warm>>,
    /// `<host>/<tag>#<warm key>` that failed: never tried again in a loop,
    /// only once the kits or sbx change, or the daemon restarts.
    failed: std::collections::HashSet<String>,
    /// Creations from a template running now, by `<host>/<tag>`: such a
    /// creation warms it itself, so no scratch one runs beside it.
    creating: std::collections::HashMap<String, usize>,
}

/// One template to warm.
struct Warm {
    host: sbxw_core::names::HostName,
    tag: String,
    /// As the project names them, base kit first (the template's identity).
    kits: Vec<String>,
    /// As directories on this machine: what is fingerprinted.
    resolved: Vec<String>,
    /// As `sbx` on the host names them: what a creation passes.
    on_host: Vec<String>,
    cfg: Config,
}

/// A person's creation from automatic template `key` (`<host>/<tag>`), for
/// as long as it runs.
struct CreatingFrom {
    app: Arc<App>,
    key: String,
}

impl Drop for CreatingFrom {
    fn drop(&mut self) {
        let mut w = self.app.warming.lock().unwrap();
        if let Some(n) = w.creating.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                w.creating.remove(&self.key);
            }
        }
    }
}

/// A sandbox of the daemon's own, on an empty workspace, that nobody works
/// in: a template's builder, the kit cache's filler.
struct Scratch {
    sb: SandboxRef,
    sbx: sbxw_sbx::Sbx,
    host: Host,
    workspace: PathBuf,
}

/// What the daemon needs to fill the kit cache in a sandbox of its own.
struct CacheFill {
    host: sbxw_core::names::HostName,
    /// The cache, on the sandbox's host.
    dir: String,
    /// The kits that fill it (sbxw's base kit and the caching ones), as
    /// directories on this machine and as `sbx` on the host names them.
    resolved: Vec<String>,
    on_host: Vec<String>,
    cfg: Config,
}

/// What the daemon needs to build an automatic template on its own, once the
/// bring-up that found it missing or out of date is over.
struct TemplateBuild {
    /// The sandbox just created with these kits, when it runs: its startup
    /// installs are waited for first, so the build copies from the kit cache
    /// it filled instead of downloading beside it.
    after: Option<SandboxRef>,
    host: sbxw_core::names::HostName,
    /// The kit list as the project wrote it, base kit first: the template's
    /// identity.
    kits: Vec<String>,
    /// The same kits as directories on this machine: what is fingerprinted
    /// and read for startup commands.
    resolved: Vec<String>,
    /// The same kits as `sbx` on the sandbox's host names them.
    on_host: Vec<String>,
    cfg: Config,
}

/// Each resolved kit's `spec.yaml`, else its reference: what a template's
/// content is judged on.
fn spec_texts(resolved: &[String]) -> Vec<String> {
    resolved.iter().map(|k| kits::content_text(k)).collect()
}

/// The steps this bring-up takes, announced first; the conditional ones match
/// the body's conditions.
pub fn plan(existed: bool, cfg: &Config, template: bool) -> Vec<Step> {
    let mut steps = vec![
        Step::new(progress::WORKSPACE, "Preparing the workspace"),
        Step::new(
            progress::CREATE,
            if existed { "Reusing the existing sandbox" } else { "Creating the sandbox" },
        ),
        Step::new(progress::BOOT, "Waiting for the sandbox to start"),
        Step::new(progress::TOOLING, "Installing the agent tooling"),
    ];
    if !cfg.network_allow.is_empty() || !cfg.network_deny.is_empty() {
        steps.push(Step::new(progress::POLICY, "Applying the network policy"));
    }
    // Past sbxw's base kit, which only creation applies.
    if existed && cfg.kits.len() > 1 {
        steps.push(Step::new(progress::KITS, "Applying kits"));
    }
    steps.push(Step::new(progress::PORTS, "Publishing ports and host aliases"));
    if template {
        steps.push(Step::new(progress::TEMPLATE, "Saving the automatic template"));
    }
    steps
}

/// Why the kits' startups are waited for: before a snapshot (it must not
/// catch an install midway), or only to measure when they end.
#[derive(Clone, Copy)]
enum Watch {
    Snapshot,
    Measure,
}

/// Said once in a run that adds a kit to an existing sandbox, on sbx 0.56 or
/// newer ([`sbxw_sbx::KIT_ADD_DEPRECATED_SINCE`]). The kit is applied as
/// before; what a later sbx will answer is not known, so nothing is said of it.
const KIT_ADD_RETIRING: &str = "sbx is retiring `sbx kit add` (deprecated since 0.56): a kit will have to be given when the sandbox is created, in sbxw.toml's `kits`";

/// Said after the volumes line at creation. sbxw removes no volume itself.
const VOLUMES_OUTLIVE: &str = "since sbx 0.56 volumes outlive `sbx rm`: `sbx volume ls` lists them, `sbx volume rm` removes them";

struct Run<'a> {
    sink: &'a Sink,
    warnings: Vec<String>,
}

impl Run<'_> {
    fn step(&self, id: &str) {
        (self.sink)(Progress::Started { id: id.to_string() });
    }
    fn info(&self, msg: impl AsRef<str>) {
        tracing::info!("{}", msg.as_ref());
        if let Some(p) = progress::detail(msg.as_ref()) {
            (self.sink)(p);
        }
    }
    fn warn(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        tracing::warn!("{msg}");
        (self.sink)(Progress::Warning { text: msg.clone() });
        self.warnings.push(msg);
    }
}

impl App {
    /// Run a bring-up with its progress on the bus (every tab sees it) and in
    /// `extra` (the caller's own view, e.g. the CLI's stream), closing with
    /// `Done` whichever way it went.
    pub async fn provision(self: &Arc<Self>, req: BringUp, extra: Option<Sink>) -> Result<Vec<String>> {
        // The daemon's own sandboxes are made by the daemon alone: one under
        // Jarvis's name would be taken for Jarvis.
        if let Some(why) = crate::svc::jarvis_sandbox::reserved(&req.name) {
            bail!("{why}");
        }
        self.provision_owned(req, extra).await
    }

    /// [`App::provision`] for a sandbox the daemon owns, whose name is
    /// reserved: only the daemon's own services call it.
    pub(crate) async fn provision_owned(self: &Arc<Self>, req: BringUp, extra: Option<Sink>) -> Result<Vec<String>> {
        let bus = self.bus.clone();
        let name = req.name.clone();
        let sink: Sink = Arc::new(move |p: Progress| {
            if let Some(f) = &extra {
                f(p.clone());
            }
            bus.send(Event::Provision(ProvisionEvent { sandbox: name.clone(), progress: p }));
        });
        // Timed, measuring only: every step and every `sbx` call of this
        // task (`svc::timings`).
        let sb = req.name.clone();
        let clock = timings::Clock::new(&sb);
        let out = clock.recorder().scope(self.bring_up(req, &sink, &clock)).await;
        let t = clock.finish(out.is_err());
        let summary = t.summary.clone();
        let id = self.timing_finished(&clock, t);
        if let (Ok(_), Some(resolved)) = (&out, clock.take_watch()) {
            match clock.kind().as_str() {
                // It starts with its agent: watched from there (`svc::open`).
                "stopped" => self.timing_watch_later(id, resolved),
                _ => self.watch_kit_startups(sb, resolved, id, clock.start(), false),
            }
        }
        sink(Progress::Done {
            error: out.as_ref().err().map(|e| format!("{e:#}")),
            summary: Some(summary),
        });
        out
    }

    /// Refuse `cfg` while it grants host access the person has not approved
    /// for its file, counting the lines in `approved_now`, which are then
    /// recorded. `key` names the file when it is not `cfg.source` (a remote
    /// host's). The refusal is a [`NeedsApproval`](sbxw_core::consent::NeedsApproval).
    pub fn check_consent(&self, cfg: &Config, key: Option<String>, approved_now: &[String]) -> Result<()> {
        let all = sbxw_core::consent::grants(cfg);
        let key = key.unwrap_or_else(|| match &cfg.source {
            Some(p) => crate::store::grant_key(p),
            None => "(built-in defaults)".into(),
        });
        if all.is_empty() && !self.store.all_approved_grants().contains_key(&key) {
            return Ok(());
        }
        self.store.check_grants(&key, &all, &all, approved_now)
    }

    async fn bring_up(self: &Arc<Self>, mut req: BringUp, sink: &Sink, clock: &timings::Clock) -> Result<Vec<String>> {
        // A remote host: its link first. The -R tunnel the hooks call home
        // through must be up before they are installed.
        let on_host: Option<Arc<Remote>> = match req.name.is_local() {
            true => None,
            false => Some(clock.time(step::REMOTE_LINK, self.ready_remote(&req.name)).await?),
        };
        let host = self.host_for(&req.name).await?;
        let sbx = self.sbx_for(&req.name).await?;
        clock.set(|t| {
            t.sbx_version = match on_host.is_none() {
                true => self.versions.sbx.clone(),
                false => sbx.seen_version().map(|(a, b, c)| format!("{a}.{b}.{c}")),
            }
        });
        // The person's own pick is known from the start: an sbx that was not
        // checked with it refuses here, before the clone, the kits, the
        // cache and the template.
        let pick = req.agent;
        if let Some(kind) = pick {
            check_agent_or_reuse(&sbx, &req.name.name, kind).await?;
        }
        if let Some(url) = &req.git {
            clock.time(step::GIT_CLONE, clone_if_missing(&host, url, &req.workspace)).await?;
        }
        if on_host.is_some() {
            // sbxw.toml is the project's, so it is on the host, beside the code.
            req.config = clock.time(step::REMOTE_CONFIG, remote_config(&host, &req.workspace)).await?;
        }
        let prepare = clock.begin(step::PREPARE);
        // A file's `agent` is a grant. A pick stands in for it, so the file's
        // is not asked about: an explicit Claude Code over a file that says
        // Codex asks nothing, and a picked Codex is not the person's own
        // click to approve again.
        if pick.is_some() {
            req.config.agent = AgentKind::default();
        }
        match (&on_host, &req.consent) {
            (Some(_), Consent::Check(ok) | Consent::Checked(ok)) => {
                let key = format!("{}:{}", req.name.host, req.workspace.join("sbxw.toml").display());
                self.check_consent(&req.config, Some(key), ok)?;
            }
            (None, Consent::Check(ok)) => self.check_consent(&req.config, None, ok)?,
            (None, Consent::Checked(_)) => {}
        }
        // Only now is the file's agent read: its grant is approved.
        let wanted_agent = match pick {
            Some(kind) => kind,
            None => {
                check_agent_or_reuse(&sbx, &req.name.name, req.config.agent).await?;
                req.config.agent
            }
        };
        // What the request asks for itself and this agent does not have is
        // refused before anything is recorded, created or started.
        refuse_unsupported(Some(wanted_agent), &req)?;
        // The config a new sandbox is created and later attached with names
        // its agent, wherever the kind came from.
        req.config.agent = wanted_agent;
        // What later attaches run with, as the project wrote it (no base kit,
        // no resolved paths): the file is not read again before the next `up`.
        let mut snapshot = Box::new(req.config.clone());
        // sbxw's own kit (Node.js) first, on every sandbox: everything sbxw
        // runs inside one needs it, and sbx 0.51's image has none.
        req.config.kits = kits::with_base(&req.config.kits);
        // Secrets (the OAuth token, the API key, the kept skills) go only to a
        // host trusted with them.
        let trusted = on_host.as_ref().is_none_or(|r| r.cfg.trust_secrets);
        let name = &req.name;
        let n = &name.name;
        let mut wants_cache = req.config.cache && cache::wanted_by(&req.config.kits);
        // `sbxw:<name>` kits become the stable directories they are written to.
        let cfg = &Config {
            kits: bundled::resolve(&self.store.paths, &req.config.kits)?,
            ..req.config.clone()
        };
        let mut run = Run { sink, warnings: vec![] };
        let workspace = req.workspace.to_string_lossy().into_owned();
        if !is_dir_on(&host, &req.workspace).await? {
            bail!("{workspace} is not a directory{}", on_host.as_ref().map(|r| format!(" on host '{}'", r.cfg.name)).unwrap_or_default());
        }
        self.validate_kits(&req.config.kits)?;
        clock.end(prepare);

        // Read once: nothing below changes it before the update that follows.
        let before = self.store.get(name);
        // Asked first: it decides two of the announced steps. Beside it, the
        // template list a creation from the automatic template checks: both
        // are independent questions to sbx, and asking them side by side
        // decides nothing differently.
        let prefetch = self.auto_template_to_check(&req, cfg, &before);
        let (initial, listed) = clock
            .time(step::SBX_LS, async {
                tokio::join!(sbx.lookup(n), async {
                    match prefetch {
                        true => Some(sbx.template_ls().await),
                        false => None,
                    }
                })
            })
            .await;
        let existed = initial.is_some();
        // A sandbox sbx lists as unusable (0.57) is never brought up: nothing
        // is recorded, applied or started for it.
        if initial.as_ref().is_some_and(|i| i.is_unusable()) {
            bail!("{}", sbxw_sbx::unusable_refusal(&req.name.to_string()));
        }
        // An existing sandbox keeps its creation workspace: sbx cannot move its
        // mount. Recording another directory would point the Project panel, env
        // and config at the wrong project, so refuse it before anything changes.
        if existed {
            if let Some(recorded) = before.workspace.clone() {
                let canon = async |p: &Path| host.fs.canonicalize(p).await.unwrap_or_else(|_| p.to_path_buf());
                if canon(&recorded).await != canon(&req.workspace).await {
                    bail!(
                        "'{name}' was created on {}, not {workspace} — run `sbxw up {name}` from {0}, or pass it: `sbxw up {name} {0}`. A sandbox cannot change workspace; for another one, use another name",
                        recorded.display()
                    );
                }
            }
        }
        // The agent is fixed when a sandbox is created: one that exists keeps
        // its own, whatever the file or the request names now.
        let agent: Option<AgentKind> = match &initial {
            Some(row) => {
                self.sbx_agents.lock().unwrap().insert(name.clone(), row.agent.clone());
                existing_kind(&before, &row.agent)
            }
            None => Some(wanted_agent),
        };
        if agent != Some(wanted_agent) {
            refuse_unsupported(agent, &req)?;
            snapshot.agent = agent.unwrap_or_default();
        }
        let has = |feature: Feature| agent.is_some_and(|k| k.supports(feature));
        let stopped = initial.as_ref().is_some_and(|i| i.is_stopped());
        let mut running = Some(initial.as_ref().is_some_and(|i| i.is_running()));
        let kind = match (existed, stopped, running) {
            (false, _, _) => "new",
            (true, true, _) => "stopped",
            (true, false, Some(true)) => "running",
            (true, false, _) => "existing",
        };
        clock.set(|t| {
            t.kind = kind.into();
            t.kits = cfg.kits.len();
        });
        let (template, rebuild, background) = clock.time(step::TEMPLATE_CHECK, self.template_for(&req, cfg, existed, wanted_agent, listed, &mut run)).await;
        clock.set(|t| t.template.clone_from(&template));
        // A creation from the automatic template: no scratch warm of it runs
        // meanwhile, and its create warms sbx's image (noted below).
        let from_auto = template.as_ref().filter(|_| req.config.template_mode() == templates::Mode::Auto).map(|tag| {
            let key = format!("{}/{tag}", name.host);
            *self.warming.lock().unwrap().creating.entry(key.clone()).or_default() += 1;
            CreatingFrom { app: self.clone(), key }
        });
        // A template holds the kits' installs, so its kits would never fill the
        // cache this sandbox claimed.
        wants_cache &= template.is_none();
        sink(Progress::Plan { steps: plan(existed, cfg, rebuild) });

        // ── Workspace ────────────────────────────────────────────────────
        run.step(progress::WORKSPACE);
        // Said once per bring-up, and nothing else changes: no switch, no
        // removal.
        match (&initial, agent) {
            (Some(_), Some(runs)) if runs != wanted_agent && (pick.is_some() || !wanted_agent.is_default()) => run.warn(format!(
                "'{name}' runs {}, not {}: the agent is fixed when a sandbox is created, so it is reused as it is. \
                 For {1}, create a sandbox under another name",
                runs.label(),
                wanted_agent.label()
            )),
            (Some(row), None) => run.warn(format!(
                "'{name}' runs {:?}, an agent sbxw does not run ({}): it is reused as it is, with its terminal and none of sbxw's agent tooling",
                row.agent,
                AgentKind::words()
            )),
            _ => {}
        }
        // The credentials kit would come back on every container swap, so
        // only creation can leave it out.
        let recorded_remote = before.remote_control;
        if existed && req.remote_control && !recorded_remote {
            run.warn(format!(
                "'{name}' was created without Remote Control — press Remote in its pane to switch it to a claude.ai login"
            ));
        }
        // sbx 0.53 keeps Remote Control's credentials on the host, behind its
        // `claude.remoteControl` setting: a sandbox signed in the usual way
        // takes /remote-control, and none is created without credentials any
        // more. An older sbx does not know the setting.
        let native_remote = match !existed && req.remote_control {
            true => clock.time(step::SETTING_REMOTE, sbx.setting_bool(remote::SETTING, remote::SINCE)).await?,
            false => None,
        };
        let record = clock.begin(step::RECORD);
        let remote = recorded_remote || (!existed && req.remote_control && native_remote.is_none());
        // The file's `chrome` is for a Claude Code sandbox: with another
        // agent it is left out, and said (the request's own is refused above).
        let wants_chrome = cfg.chrome || req.chrome || before.chrome;
        let chrome = wants_chrome && has(Feature::Chrome);
        if let (true, Some(why)) = (wants_chrome, agent_kind::refusal(agent, Feature::Chrome)) {
            run.warn(format!("{why}: '{name}' starts without --chrome"));
        }
        self.store
            .update(name, |r| {
                r.agent = agent.unwrap_or_default();
                r.remote_control = remote;
                r.chrome |= req.chrome;
                r.workspace = Some(req.workspace.clone());
                r.config.clone_from(&cfg.source);
                r.config_snapshot = Some(snapshot);
                r.chat = req.chat;
                // Reused, the sandbox keeps the mounts it was created with.
                if !existed {
                    let mount = |p: &String, readonly| MountRecord { path: p.into(), readonly, target: None, added: false };
                    r.mounts = req.ro.iter().map(|p| mount(p, true)).chain(req.rw.iter().map(|p| mount(p, false))).collect();
                }
            })
            .context("recording the sandbox")?;
        // Its own sbxw.toml may switch the status pills for it: the UIs
        // read the switch again.
        self.emphasis_changed();
        let token = self.store.token(name)?;
        let artifacts_dir = req.workspace.join(artifacts::ARTIFACTS_DIR);
        if !matches!(host.fs.stat(&artifacts_dir).await, Ok(Some(_))) {
            if host.fs.create_dir_all(&artifacts_dir).await.is_ok() {
                let _ = host.fs.write_atomic(&artifacts_dir.join("README.md"), artifacts::README.as_bytes(), 0o644).await;
            } else {
                run.warn(format!("could not create {}", artifacts_dir.display()));
            }
        }
        let wanted = cfg.wanted_ports(&req.extra_ports);
        // Forwarded from the host's 127.0.0.1 over the link: one address per
        // app means nothing there.
        let specs = ports::publish_specs(&wanted, cfg.ip_per_app && on_host.is_none());
        let mut own_allow: Vec<String> = Vec::new();
        if remote {
            run.info("Remote Control: no credentials injected — log in with /login in the agent's pane");
            own_allow.extend(remote::LOGIN_HOSTS.iter().map(|h| h.to_string()));
        }
        match native_remote {
            Some(true) => {
                run.info("Remote Control: sbx keeps its credentials on the host — press Remote in the agent's pane");
                self.watch_remote(name);
            }
            Some(false) => {
                run.warn(remote::setting_advice());
                self.watch_remote(name);
            }
            None => {}
        }
        clock.end(record);
        if chrome {
            match clock.time(step::SETTING_CHROME, sbx.setting_bool(sbxw_core::chrome::SETTING, sbxw_core::chrome::SINCE)).await {
                Ok(Some(true)) => run.info("Claude in Chrome: the agent starts with --chrome"),
                Ok(Some(false)) => run.warn(sbxw_core::chrome::setting_advice()),
                Ok(None) => run.warn(sbxw_core::chrome::NEEDS_SBX),
                Err(e) => run.warn(format!("Claude in Chrome: could not read sbx's `{}` setting: {e:#}", sbxw_core::chrome::SETTING)),
            }
            if req.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()) {
                run.warn(sbxw_core::chrome::NEEDS_SUBSCRIPTION);
            }
        }

        // ── Create, or reuse ─────────────────────────────────────────────
        run.step(progress::CREATE);
        let create_prepare = clock.begin(step::CREATE_PREPARE);
        let mut created_with_kits = false;
        // The project's kits as `sbx` on the sandbox's host names them:
        // mirrored there for a remote host, as they are here.
        let (kits_here, mut mirrored) = self.kits_on(on_host.as_deref(), &cfg.kits, &run).await?;
        if existed {
            clock.end(create_prepare);
            run.info(format!("sandbox '{name}' already exists — reusing it"));
            // Mounts too: a changed set of carves is a recreate, never applied.
            let had = self.store.get(name).carve.map(|c| c.file).unwrap_or_default();
            let now = sbxw_core::consent::carve_lines(cfg);
            if sorted(&had) != sorted(&now) {
                run.warn(format!(
                    "carves apply when a sandbox is created — '{name}' is unchanged. \
                     `sbxw rm {name}` then `sbxw up {name}` creates it with them."
                ));
            }
            // Block storage exists only at creation: a changed list is a recreate,
            // never applied.
            if !cfg.volumes.is_empty() {
                let wanted = kits::volumes_kit_spec(&cfg.volumes);
                let had = std::fs::read_to_string(self.store.paths.volumes_kit(name).join("spec.yaml")).ok();
                let created_with = self.store.get(name).kits.iter().any(|k| std::path::Path::new(k) == self.store.paths.volumes_kit(name));
                if !created_with || had.as_deref() != Some(wanted.as_str()) {
                    run.warn(format!(
                        "volumes ({}) apply when a sandbox is created — '{name}' is unchanged. \
                         `sbxw rm {name}` then `sbxw up {name}` creates it with them.",
                        cfg.volumes.join(", ")
                    ));
                }
            }
        } else {
            run.info(format!("creating sandbox '{name}' on workspace {workspace}"));
            let mut kit_refs: Vec<String> = Vec::new();
            // sbxw's own kits, written here; mirrored together below.
            for k in &cfg.kits {
                if kits::needs_allowlist(k) {
                    run.warn(format!(
                        "kit '{k}' is a Git URL or non-Docker-Hub registry — allow it with \
                         `sbx settings set kit.allowedSources <prefix>`"
                    ));
                }
            }
            kit_refs.extend(kits_here.iter().cloned());
            let mut own: Vec<String> = Vec::new();
            // Kept skills go to every new sandbox, whatever its `kits` say: they
            // are the person's, not the project's.
            let jarvis = crate::svc::jarvis_sandbox::is_jarvis_name(name);
            match self.my_skills_kit() {
                // Jarvis gets sbxw's kits and nothing of the person's.
                Ok(Some(_)) if jarvis => {}
                Ok(Some(_)) if !trusted => run.info(format!("your kept skills stay here: host '{}' is not trusted with secrets", name.host)),
                Ok(Some(dir)) => own.push(dir.to_string_lossy().into_owned()),
                Ok(None) => {}
                Err(e) => run.warn(format!("your kept skills are left out: {e:#}")),
            }
            if !cfg.volumes.is_empty() {
                let dir = self.store.write_volumes_kit(name, &cfg.volumes)?;
                run.info(format!("persistent volumes: {} (kept if the sandbox is removed)", cfg.volumes.join(", ")));
                run.info(VOLUMES_OUTLIVE);
                own.push(dir.to_string_lossy().into_owned());
            }
            let (own_here, sent) = self.kits_on(on_host.as_deref(), &own, &run).await?;
            mirrored |= sent;
            kit_refs.extend(own_here);
            // Carves: mounts are fixed now, so the plan is made now.
            let all_carves: Vec<sbxw_core::config::Carve> = cfg.carve.iter().chain(req.carve.iter()).cloned().collect();
            let mut primary = workspace.clone();
            let mut workspaces = cfg.workspaces.clone();
            let (mut ro_mounts, mut rw_mounts) = (req.ro.clone(), req.rw.clone());
            let mut carve_record = None;
            if !all_carves.is_empty() {
                let (stub, mask) = self.carve_dirs(name).await?;
                let extras: Vec<sbxw_core::config::Workspace> = cfg
                    .workspaces
                    .iter()
                    .filter_map(|w| sbxw_core::config::parse_workspace(w).ok())
                    .chain(req.ro.iter().map(|p| sbxw_core::config::Workspace { path: p.clone(), target: None, readonly: true }))
                    .chain(req.rw.iter().map(|p| sbxw_core::config::Workspace { path: p.clone(), target: None, readonly: false }))
                    .collect();
                let plan = carving::plan_on(&host, &req.workspace, &extras, &all_carves, &stub, &mask, &cfg.workdir).await?;
                carving::make_helpers(&host, &stub, &mask).await?;
                for w in &plan.warnings {
                    run.warn(w.clone());
                }
                run.info(format!(
                    "{} carve{}: {} mounts{}, {} entries not visible",
                    all_carves.len(),
                    if all_carves.len() == 1 { "" } else { "s" },
                    1 + plan.mounts.len(),
                    if plan.stub { " (the workspace is split)" } else { "" },
                    plan.unshared.len()
                ));
                primary = plan.primary_spec();
                workspaces = plan.specs();
                (ro_mounts, rw_mounts) = (vec![], vec![]);
                let split = match plan.stub {
                    true => Some(canon_string(&host, &req.workspace).await),
                    false => None,
                };
                carve_record = Some(crate::store::CarveRecord { file: sbxw_core::consent::carve_lines(cfg), extra: req.carve.clone(), split });
            }
            let mut env = if remote { remote::without_auth_env(cfg.env_pairs()) } else { cfg.env_pairs() };
            if wants_cache {
                // Read-only, always: a sandbox someone works in never writes
                // what the others will run. See `cache`.
                let (dir, filling) = self.cache_for(name, cfg, &req.config.kits, &cfg.kits, &kits_here).await?;
                if filling {
                    run.info("the shared kit cache is being filled in the background — this sandbox installs from the network, the next ones from the cache");
                }
                env.push(format!("SBXW_CACHE={dir}"));
                ro_mounts.push(dir);
            }
            let opts = CreateOpts {
                // The checked kind: the person's pick, else the file's once
                // its grant was approved, else Claude Code.
                agent: wanted_agent,
                workspace: primary,
                ro_mounts,
                kits: kit_refs,
                publish: specs.clone(),
                kit_mounts: cfg.kit_mount_specs(),
                skills: cfg.skills_mode().map(String::from),
                pull: cfg.pull_policy().map(String::from),
                env,
                env_files: cfg.env_files.clone(),
                rw_mounts,
                template,
                workspaces,
                cpus: (cfg.cpus > 0).then_some(cfg.cpus),
                memory: Some(cfg.memory.clone()).filter(|m| !m.is_empty()),
            };
            let applied = opts.kits.clone();
            let since = utc_rfc3339(unix_now());
            clock.end(create_prepare);
            let creating = clock.begin(step::SBX_CREATE);
            let inside = Arc::new(std::sync::Mutex::new(timings::Inside::default()));
            let created = self.create_with_port_fallback(name, &opts, sink, &inside, &mut run).await;
            let inside = std::mem::take(&mut *inside.lock().unwrap());
            if !inside.is_empty() {
                clock.set(|t| t.create = Some(inside));
            }
            let from = opts.template.as_deref().map_or_else(|| "no template".to_string(), |t| format!("template {t}"));
            let attempts = clock.recorder().count_since("create", 0);
            let detail = format!("{from}, {} kits passed{}", opts.kits.len(), if attempts > 1 { format!(", {attempts} attempts") } else { String::new() });
            // A failed create stays open: the timeline names it as the step
            // the bring-up stopped in.
            match created.is_ok() {
                true => clock.end_with(creating, Some(detail)),
                false => clock.set(|t| t.steps[creating].detail = Some(detail)),
            }
            if let Err(e) = created {
                self.report_denied(&run, name, progress::CREATE, None, &e, &since).await;
                return Err(e);
            }
            created_with_kits = true;
            // A new sandbox of an agent whose sign-in is a command the person
            // runs (Codex): said once when sbx lists no entry of its service
            // for every sandbox. Read only for such an agent, so a Claude
            // Code creation asks sbx nothing more; a list that cannot be
            // read says nothing and fails nothing.
            if wanted_agent.sign_in_command().is_some() {
                let listed = sbx.secrets().await.ok().and_then(|l| l.has_global(wanted_agent.secret_service()));
                let state = sbxw_core::agent_kind::SignIn::from_listed(listed);
                tracing::info!("'{n}': {} entry for every sandbox: {}", wanted_agent.secret_service(), state.as_str());
                if listed == Some(false) {
                    let host = on_host.as_ref().map(|r| r.cfg.name.to_string());
                    if let Some(w) = wanted_agent.logged_out_warning(n, host.as_deref()) {
                        run.warn(w);
                    }
                }
            }
            // sbx assembled (or found) its image of the template and exactly
            // these kits: the next creation finds it cached.
            if let Some(f) = &from_auto {
                if opts.kits == kits_here {
                    self.set_warmed(&f.key, &self.warm_key(&cfg.kits));
                }
            }
            // A kit that changed was just mirrored to its host under a new
            // directory: the moment the ones it replaces may have become
            // nobody's. After the create, so this sandbox counts as a user.
            if let (true, Some(r)) = (mirrored, &on_host) {
                self.prune_mirrors_later(r.clone());
            }
            // Created by this sbxw: its kits are known, and on this machine
            // the sbx that made it too (a remote host's is asked of it).
            let made_by = name.is_local().then(|| self.versions.sbx.clone().map(|v| format!("v{}", v.trim_start_matches('v')))).flatten();
            let _ = self.store.update(name, |r| {
                r.kits = applied;
                r.created_by_sbx = made_by;
                r.carve = carve_record;
            });
        }

        if cfg.keep_running {
            let up = match running {
                Some(r) => r,
                None => sbx.is_running(n).await,
            };
            if !existed || !up {
                match clock.time(step::RUN_DETACHED, sbx.run_detached(n)).await {
                    Ok(()) => {
                        running = None;
                        run.info(format!("'{name}' kept running until `sbxw stop {name}`"));
                    }
                    Err(e) => run.warn(format!("keep_running: could not hold '{name}' up: {e:#}")),
                }
            }
        }

        // ── Boot ─────────────────────────────────────────────────────────
        run.step(progress::BOOT);
        let boot = clock.begin(step::BOOT);
        let polls_from = clock.now_ms();
        let (up, boot_detail) = match running {
            Some(true) => (true, "already running".to_string()),
            Some(false) if stopped => (false, "stopped: it starts at the attach".to_string()),
            _ => {
                let up = sbx.wait_until_running(n, Duration::from_secs(30)).await;
                let polls = clock.recorder().count_since("ls", polls_from);
                (up, format!("{polls} sbx ls poll(s){}", if up { "" } else { ", not running after 30 s" }))
            }
        };
        clock.end_with(boot, Some(boot_detail));

        // ── Tooling and policy ───────────────────────────────────────────
        // Independent (one a guest script, one a host-side rule), so they run
        // side by side and report in order. The daemon's agent port, whatever
        // the project file says (the hooks must reach the listener); on a remote
        // host, the far end of the link's -R tunnel.
        let agent_port = self.agent_port_for(name).await?;
        // The proxy sees host.docker.internal as localhost:<port>.
        own_allow.push(format!("localhost:{agent_port}"));
        let allow = [own_allow.as_slice(), cfg.network_allow.as_slice()].concat().join(",");
        // Jarvis: its role and its proposal tools, and no /lead (one session,
        // no threads).
        let jarvis = crate::svc::jarvis_sandbox::is_jarvis_name(name);
        let claude_tooling = has(Feature::ClaudeTooling);
        let follows = agent.is_some_and(AgentKind::reports_by_program);
        let batch = match claude_tooling {
            true => {
                let batch = Tooling::new()
                    .agent_token(&token)
                    .trust_workspace(&workspace)
                    .artifact_hook()
                    .status_hooks(&agent_port)
                    .usage_statusline(&agent_port)
                    .relay(&agent_port);
                // The status-label guidance (or its removal) for a project's agent;
                // Jarvis's answers are read aloud, where a label would be noise.
                let batch = match jarvis {
                    true => crate::svc::jarvis_sandbox::with_jarvis_tooling(batch, &agent_port),
                    false => batch.lead_command().emphasis(self.emphasis_guidance(name).as_deref()),
                };
                // The firecrawl MCP server and its guidance follow the kit: taken out
                // again at the next bring-up once the kit is off the list.
                batch.firecrawl(!jarvis && kits::uses_firecrawl(&cfg.kits))
            }
            // Another agent: the token only. Everything else of the batch is
            // written into Claude Code's own files (its settings, its hooks,
            // its status line, its trust entry, its commands), and sbxw
            // writes nothing into another agent's. One whose sessions a
            // program of sbxw's reports (Codex) gets that program too: a
            // file of sbxw's own, beside the token.
            false if follows => Tooling::new().agent_token(&token).codex_follow(&agent_port),
            false => Tooling::new().agent_token(&token),
        };
        if up {
            run.step(progress::TOOLING);
        }
        let (tooled, allowed) = tokio::join!(
            async {
                match up {
                    true => Some(clock.time(step::TOOLING, sbx.tooling(n, &batch)).await),
                    false => None,
                }
            },
            clock.time(step::POLICY_ALLOW, sbx.policy("allow", Some(n), &allow))
        );
        if let (true, Some(tooled)) = (jarvis, &tooled) {
            // The session open that follows a bring-up need not write it again.
            let setup = crate::svc::jarvis_sandbox::Setup::from_outcome(tooled, true, false);
            crate::svc::jarvis_sandbox::record_setup(&self.store.paths, setup);
        }
        if let Some(tooled) = tooled {
            match tooled {
                Ok(outcome) => {
                    for (piece, e) in &outcome.failed {
                        run.warn(format!("{}: {e}", tooling::consequence(piece)));
                    }
                    // The program that reports a Codex sandbox's sessions,
                    // just written: started unless it runs already.
                    if follows && outcome.error(tooling::piece::CODEX_FOLLOW).is_none() {
                        self.follow_after_tooling(name).await;
                    }
                }
                Err(e) if kits::node_missing(&format!("{e:#}")) => run.warn(format!(
                    "'{name}' has no Node.js, which sbxw's tooling (token, trust, hooks, statusLine, relay) runs on. \
                     sbxw's base kit installs it at creation: recreate the sandbox (`sbxw rm {name}` then `sbxw up {name}`), \
                     after saving anything outside the workspace.\n{e:#}"
                )),
                Err(e) if !claude_tooling => run.warn(format!("could not install sbxw's agent token: {e:#}")),
                Err(e) => run.warn(format!(
                    "could not install the agent tooling (token, trust, hooks, statusLine, relay): {e:#}"
                )),
            }
        } else if stopped {
            run.info(format!(
                "sandbox '{name}' is stopped; its tooling is refreshed on the next bring-up while it runs"
            ));
        } else {
            run.warn(format!("sandbox '{name}' did not come up in time; skipping the agent tooling"));
        }

        if !cfg.network_allow.is_empty() || !cfg.network_deny.is_empty() {
            run.step(progress::POLICY);
        }
        match allowed {
            Ok(()) => {}
            Err(e) if kits::policy_is_governed(&sbxw_sbx::sbx_said(&e)) => {
                run.warn(format!("network allowlist not applied — your organization manages this policy:\n{e:#}"))
            }
            Err(e) if cfg.network_allow.is_empty() => run.warn(format!("could not allow {allow} egress: {e:#}")),
            Err(e) => return Err(e).context("failed to apply the network allowlist"),
        }
        if !cfg.network_deny.is_empty() {
            match clock.time(step::POLICY_DENY, sbx.policy("deny", Some(n), &cfg.network_deny.join(","))).await {
                Ok(()) => {}
                Err(e) if kits::policy_is_governed(&sbxw_sbx::sbx_said(&e)) => {
                    run.warn(format!("network denylist not applied — your organization manages this policy:\n{e:#}"))
                }
                Err(e) => return Err(e).context("failed to apply the network denylist"),
            }
        }

        // ── Kits, for a sandbox that already existed ─────────────────────
        // The first kit is sbxw's base kit, applied at creation only.
        if !created_with_kits && cfg.kits.len() > 1 {
            run.step(progress::KITS);
            let kits_add = clock.begin(step::KITS_ADD);
            let record = self.store.get(name);
            let recorded = record.kits;
            // A kit sbx refused to add to an existing sandbox is not offered
            // to it again while neither the kit nor sbx changed: the answer
            // would be the same, after sbx has resolved the whole composition.
            let sbx_version = self.template_versions().0;
            let refusal = |kit: &str| format!("{}@{sbx_version} {kit}", templates::fingerprint(&[kits::content_text(kit)]));
            let mut refused: Vec<String> = Vec::new();
            // Kits waiting for the person's approval, remembered the same way:
            // sbx's prompt needs a terminal, so asking it again without one
            // only costs the composition. The pane behind ✓ answers it.
            let mut awaiting: Vec<String> = Vec::new();
            let mut asked = false;
            // sbx 0.56 deprecates `kit add`. The version is the one already
            // read (the daemon's at its start, a remote host's when its sbx
            // was first asked): no call is made for it, and an unknown one
            // says nothing.
            let sbx_at = match on_host.is_none() {
                true => self.versions.sbx.as_deref().and_then(sbxw_sbx::parse_version),
                false => sbx.seen_version(),
            };
            let retiring = sbx_at.is_some_and(|v| v >= sbxw_sbx::KIT_ADD_DEPRECATED_SINCE);
            let pending: Vec<&String> = kits_here.iter().skip(1).filter(|k| !recorded.contains(k)).collect();
            // `sbx inspect` only when sbxw's own record does not settle it.
            let present = match pending.is_empty() {
                true => Vec::new(),
                false => sbx.inspect_kits(n).await.unwrap_or_default(),
            };
            for (kit, wanted) in kits_here.iter().zip(&req.config.kits) {
                // sbxw's base kit is creation-time only: a sandbox made before it
                // has its image's Node.js, and one lacking it is told so by the
                // tooling step.
                if kits::bundled_name(wanted) == Some(kits::BASE) {
                    continue;
                }
                if kits::already_applied(kit, &present, &recorded) {
                    run.info(format!("kit '{kit}' already applied — skipping"));
                    if !recorded.contains(kit) {
                        let k = kit.clone();
                        let _ = self.store.update(name, |r| r.kits.push(k));
                    }
                    continue;
                }
                if record.kits_refused.contains(&refusal(kit)) {
                    refused.push(refusal(kit));
                    run.warn(format!(
                        "kit '{kit}' still waits for '{name}' to be recreated: sbx refused to add it to an existing \
                         sandbox, and neither the kit nor sbx changed since. `sbxw rm {name}` then `sbxw up {name}` \
                         picks it up; anything outside the workspace mount is lost in the process."
                    ));
                    continue;
                }
                if record.kits_awaiting.contains(&refusal(kit)) {
                    awaiting.push(refusal(kit));
                    self.wait_for_kit_approval(name, kit);
                    run.warn(format!(
                        "{} (sbx was not asked again: neither the kit nor sbx changed since it asked)",
                        approval_warning(name, n, kit)
                    ));
                    continue;
                }
                // Once per run, before the first `kit add`.
                if retiring && !asked {
                    run.info(KIT_ADD_RETIRING);
                }
                run.info(format!("applying kit {kit} (this recreates the container; state is kept)"));
                let since = utc_rfc3339(unix_now());
                asked = true;
                let added = self.sbx_for(name).await?.kit_add(n, kit).await;
                if let Err(e) = &added {
                    self.report_denied(&run, name, progress::KITS, Some(kit), e, &since).await;
                }
                match added {
                    Ok(()) => {
                        let k = kit.clone();
                        let _ = self.store.update(name, |r| r.kits.push(k));
                    }
                    // sbx asks a person to approve the network rules the kit
                    // adds, and has no flag to: hand them the command.
                    Err(e) if kits::add_needs_approval(&sbxw_sbx::sbx_said(&e)) => {
                        awaiting.push(refusal(kit));
                        self.wait_for_kit_approval(name, kit);
                        run.warn(format!("{}\n{e:#}", approval_warning(name, n, kit)))
                    }
                    Err(e) if kits::add_needs_recreate(&sbxw_sbx::sbx_said(&e)) => {
                        refused.push(refusal(kit));
                        run.warn(format!(
                            "`sbx kit add` cannot apply kit '{kit}' to an existing sandbox — '{name}' is \
                             unchanged. Recreate it to pick the kit up: `sbxw rm {name}` then `sbxw up {name}`. \
                             Anything outside the workspace mount is lost in the process.\n{e:#}"
                        ))
                    }
                    Err(e) => run.warn(format!("kit '{kit}' failed to apply: {e:#}")),
                }
            }
            // Only the refusals that still stand: a kit dropped from `kits`,
            // edited, or met by another sbx is forgotten.
            if refused != record.kits_refused || awaiting != record.kits_awaiting {
                let _ = self.store.update(name, |r| {
                    r.kits_refused = refused;
                    r.kits_awaiting = awaiting;
                });
            }
            clock.end(kits_add);
            // The summary must not claim a `kit add` none ran.
            if !asked {
                clock.set(|t| {
                    if let Some(s) = t.steps.get_mut(kits_add) {
                        s.name = step::KITS_CHECK.into();
                    }
                });
            }
        }

        if let Some(key) = req.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty() && !remote) {
            if let Some(why) = agent_kind::refusal(agent, Feature::ApiKey) {
                // The daemon's standing key (one asked for was refused above).
                run.info(format!("{why}: the daemon's ANTHROPIC_API_KEY is not stored for '{name}'"));
            } else if trusted {
                run.info("storing ANTHROPIC_API_KEY as the global `anthropic` secret");
                clock.time(step::SECRET, sbx.secret_set("anthropic", key, None)).await.context("failed to store the anthropic secret")?;
            } else {
                run.warn(format!("ANTHROPIC_API_KEY is not sent to host '{}' (trust_secrets = false)", name.host));
            }
        }

        // ── Aliases and ports ────────────────────────────────────────────
        run.step(progress::PORTS);
        // A remote sandbox's ports are reached through the link, on a local
        // port told when it is forwarded, as `<name>.<host>.localhost`: the
        // /etc/hosts aliases name this machine's sandboxes only.
        if on_host.is_none() {
            let aliases = cfg.wanted_aliases(&req.extra_ports);
            let app = self.clone();
            let warnings = clock
                .time(step::ALIASES, tokio::task::spawn_blocking(move || app.hosts.apply(&app.store, &aliases)))
                .await
                .unwrap_or_default();
            for w in warnings {
                run.warn(w);
            }
            for p in wanted.iter().filter(|p| !p.alias.is_empty()) {
                run.info(format!("alias ready: http://{}:{} (sandbox :{})", p.alias, p.host_port, p.sandbox_port));
            }
        }
        self.republish_ports(name.clone(), specs, up);

        // ── Automatic template ───────────────────────────────────────────
        // Last, and before anyone attaches: the snapshot holds the kits'
        // installs and no one's work. A failure costs the template, never the
        // sandbox.
        if rebuild {
            run.step(progress::TEMPLATE);
            let saving = clock.begin(step::TEMPLATE_SAVE);
            if !up {
                run.warn(format!("'{name}' is not running — the automatic template was not saved"));
            } else if let Err(e) = self.save_auto_template(name, &req.config.kits, &cfg.kits, cfg.keep_running, &mut run).await {
                run.warn(format!("the automatic template was not saved: {e:#}"));
            }
            clock.end(saving);
        }
        // Measured only: the kits' startup commands of a sandbox this
        // bring-up created and found running are watched after `Done`, in
        // the background; a stopped one's from its attach (`svc::open`),
        // which starts it. A rebuild has waited for them already.
        if (!existed && up && !rebuild) || stopped {
            clock.watch_after(cfg.kits.clone());
        }
        drop(from_auto);
        if let Some(why) = background {
            let status = self.build_template_later(TemplateBuild {
                after: up.then(|| name.clone()),
                host: name.host.clone(),
                kits: req.config.kits.clone(),
                resolved: cfg.kits.clone(),
                on_host: kits_here,
                cfg: cfg.clone(),
            });
            let then = match status {
                BuildStatus::Started | BuildStatus::Running => "one is being built in the background".to_string(),
                BuildStatus::Waiting(d) => format!("the last build failed, tried again at a creation after {}", timings::human(d.as_millis() as u64)),
            };
            clock.set(|t| t.no_template = Some(format!("{why}; {then}")));
        }
        Ok(run.warnings)
    }

    /// The template `sbx create` starts from, and whether this bring-up saves
    /// a new automatic one. Only a sandbox being created is concerned.
    /// The third value, when a template is built in the background, says
    /// why this creation goes without one (for the bring-up's summary).
    /// `listed`: sbx's template list, when it was asked beside `sbx ls`.
    ///
    /// A template is a snapshot of a Claude Code sandbox: sbxw saves one from
    /// no other agent (`App::save_template` refuses, and the builder of an
    /// automatic one is Claude Code's). So a template is per agent by being
    /// Claude Code's alone: a sandbox created with another agent starts from
    /// sbx's image, and neither uses, rebuilds nor asks for one.
    async fn template_for(&self, req: &BringUp, cfg: &Config, existed: bool, agent: AgentKind, listed: Option<Result<Vec<sbxw_sbx::TemplateInfo>>>, run: &mut Run<'_>) -> (Option<String>, bool, Option<String>) {
        if !existed && !agent.supports(Feature::Template) {
            match (req.config.template_mode(), req.template) {
                (templates::Mode::Off, _) => {}
                (templates::Mode::Tag(t), _) => run.warn(format!(
                    "template {t} is not used: a template is a snapshot of a Claude Code sandbox, and '{}' is created with {} from sbx's image",
                    req.name,
                    agent.label()
                )),
                (templates::Mode::Auto, templates::Choice::Rebuild) => run.warn(format!(
                    "the automatic template is not rebuilt from '{}': a template is a snapshot of a Claude Code sandbox, and this one runs {}",
                    req.name,
                    agent.label()
                )),
                (templates::Mode::Auto, _) => run.info(format!("no template for {}: creating from sbx's image", agent.label())),
            }
            return (None, false, None);
        }
        if existed {
            if req.template == templates::Choice::Rebuild {
                run.warn(format!(
                    "'{}' already exists — a template is only rebuilt from a sandbox being created, \
                     before anyone has worked in it. Pick a new name to rebuild it",
                    req.name
                ));
            }
            return (None, false, None);
        }
        match req.config.template_mode() {
            templates::Mode::Off => (None, false, None),
            templates::Mode::Tag(t) => {
                run.info(format!("creating from template {t}"));
                (Some(t), false, None)
            }
            templates::Mode::Auto => {
                let (sbx, sbxw) = self.template_versions();
                let content = templates::fingerprint(&spec_texts(&cfg.kits));
                let now = templates::Current { sbx: &sbx, sbxw, content: &content };
                let mut fresh = templates::check(&self.store.templates_of(&req.name.host), &req.config.kits, &now);
                use templates::{Choice, Freshness};
                // Asked of sbx only for a template this bring-up would use.
                let used = match (&fresh, req.template) {
                    (Freshness::Fresh { record }, Choice::Default | Choice::Keep) | (Freshness::Stale { record, .. }, Choice::Keep) => Some(record.tag.clone()),
                    _ => None,
                };
                if let Some(tag) = used {
                    let present = match listed {
                        Some(list) => template_listed(list, &tag),
                        None => self.template_present(&req.name, &tag).await,
                    };
                    if !present {
                        self.forget_template(&req.name, &tag, run);
                        fresh = Freshness::Missing;
                    }
                }
                match (fresh, req.template) {
                    (_, Choice::Skip) => (None, false, None),
                    (_, Choice::Rebuild) => (None, true, None),
                    (Freshness::Fresh { record }, _) => {
                        self.template_used(&req.name, &record.tag);
                        run.info(format!("creating from the automatic template {} (sbx {}, sbxw {})", record.tag, record.sbx, record.sbxw));
                        (Some(record.tag), false, None)
                    }
                    (Freshness::Stale { record, .. }, Choice::Keep) => {
                        self.template_used(&req.name, &record.tag);
                        run.info(format!("creating from the out-of-date automatic template {}, as asked", record.tag));
                        (Some(record.tag), false, None)
                    }
                    // Nobody waits for a template: this sandbox is created
                    // from sbx's image and opens as soon as it is up, and the
                    // daemon builds the template beside it, from a sandbox of
                    // its own that nobody works in.
                    (Freshness::Stale { changed, .. }, Choice::Default) => {
                        run.info(format!(
                            "the automatic template is out of date ({}) — creating from sbx's image; \
                             a new one is built in the background for the next sandboxes",
                            changed.join(", ")
                        ));
                        (None, false, Some(format!("the template was out of date ({})", changed.join(", "))))
                    }
                    (Freshness::Missing, _) => {
                        run.info(
                            "no automatic template for these kits yet — creating from sbx's image; \
                             one is built in the background for the next sandboxes",
                        );
                        (None, false, Some("none existed yet for these kits".to_string()))
                    }
                }
            }
        }
    }

    /// Note that a sandbox is being created from the automatic template
    /// `tag`: one nobody uses for a month is removed when another is saved.
    fn template_used(&self, sb: &SandboxRef, tag: &str) {
        let mut records = self.store.templates_of(&sb.host);
        if let Some(r) = records.iter_mut().find(|r| r.tag == tag) {
            r.used_at = unix_now();
            let _ = self.store.set_templates_of(&sb.host, &records);
        }
    }

    /// Whether sbx still has template `tag`. A record outlives a template
    /// removed by `sbx template rm` or a Docker prune, and `create --template`
    /// with a missing tag goes to a registry and fails (403), which no retry
    /// mends. A listing sbx refuses proves nothing, so it counts as present.
    async fn template_present(&self, sb: &SandboxRef, tag: &str) -> bool {
        let Ok(sbx) = self.sbx_for(sb).await else { return true };
        template_listed(sbx.template_ls().await, tag)
    }

    /// Whether a creation of `req` would ask sbx for its automatic
    /// template's presence, as far as can be told before `sbx ls`: auto,
    /// a fresh record (or one kept as asked), and no sign the sandbox exists
    /// (a record of sbxw's with kits is one: it was created and not
    /// removed). Wrong either way costs nothing but the call:
    /// [`App::template_for`] asks itself when nothing was fetched.
    fn auto_template_to_check(&self, req: &BringUp, cfg: &Config, before: &crate::store::SandboxRecord) -> bool {
        use templates::{Choice, Freshness};
        // Only Claude Code is created from a template (`template_for`).
        if req.config.template_mode() != templates::Mode::Auto || !before.kits.is_empty() || !req.config.agent.supports(Feature::Template) {
            return false;
        }
        let (sbx, sbxw) = self.template_versions();
        let content = templates::fingerprint(&spec_texts(&cfg.kits));
        let now = templates::Current { sbx: &sbx, sbxw, content: &content };
        matches!(
            (templates::check(&self.store.templates_of(&req.name.host), &req.config.kits, &now), req.template),
            (Freshness::Fresh { .. }, Choice::Default | Choice::Keep) | (Freshness::Stale { .. }, Choice::Keep)
        )
    }

    /// Drop the record of an automatic template sbx no longer has, so this
    /// bring-up and the create dialog both see it as missing.
    fn forget_template(&self, sb: &SandboxRef, tag: &str, run: &mut Run<'_>) {
        let mut records = self.store.templates_of(&sb.host);
        records.retain(|r| r.tag != tag);
        match self.store.set_templates_of(&sb.host, &records) {
            Ok(()) => run.warn(format!("the automatic template {tag} is no longer in sbx (removed outside sbxw?) — its record is dropped")),
            Err(e) => run.warn(format!("the automatic template {tag} is no longer in sbx, and its record could not be dropped: {e:#}")),
        }
    }

    /// Build an automatic template in the background, in a sandbox of the
    /// daemon's own: nobody waits for it, and a failure costs the template,
    /// never a sandbox. One build per template at a time. One that failed is
    /// started again by the first creation that wants it after
    /// [`retry_delay`], which doubles at each failure in a row: a kit whose
    /// install never ends costs a builder now and then, not one per new
    /// sandbox. Each failure is logged once, when it happens. Once saved,
    /// sbx's image of it and its kits is warmed ([`App::warm_later`]).
    fn build_template_later(self: &Arc<Self>, build: TemplateBuild) -> BuildStatus {
        let (sbx, sbxw) = self.template_versions();
        let tag = templates::auto_tag(&build.kits, sbxw, &sbx);
        let key = format!("{}/{tag}", build.host);
        {
            let mut builds = self.template_builds.lock().unwrap();
            let st = builds.entry(key.clone()).or_default();
            if st.running {
                return BuildStatus::Running;
            }
            let now = std::time::Instant::now();
            if let Some(at) = st.retry_at.filter(|at| *at > now) {
                return BuildStatus::Waiting(at - now);
            }
            st.running = true;
        }
        let app = self.clone();
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            match app.build_template(&build).await {
                Ok(()) => {
                    app.template_builds.lock().unwrap().remove(&key);
                    tracing::info!("the automatic template {key} was built in {}", timings::human(started.elapsed().as_millis() as u64));
                    app.warm_later(Warm { host: build.host, tag, kits: build.kits, resolved: build.resolved, on_host: build.on_host, cfg: build.cfg });
                }
                Err(e) => {
                    let (n, wait) = {
                        let mut builds = app.template_builds.lock().unwrap();
                        let st = builds.entry(key.clone()).or_default();
                        st.running = false;
                        st.failures += 1;
                        let wait = retry_delay(st.failures);
                        st.retry_at = Some(std::time::Instant::now() + wait);
                        (st.failures, wait)
                    };
                    tracing::warn!(
                        "the automatic template {key} was not built ({n} failure(s) in a row; tried again at the first creation after {}): {e:#}",
                        timings::human(wait.as_millis() as u64)
                    );
                }
            }
        });
        BuildStatus::Started
    }

    /// Create a sandbox with `build`'s kits on an empty workspace, wait for
    /// their installs, save it as the template, remove it. It gets no
    /// tooling, no token, no project environment, no port and none of the
    /// person's own kits: what a template holds is the kits' installs, and
    /// everything else is put in again at each bring-up.
    async fn build_template(self: &Arc<Self>, build: &TemplateBuild) -> Result<()> {
        let sink: Sink = Arc::new(|_| {});
        let mut run = Run { sink: &sink, warnings: vec![] };
        let name = sbxw_core::names::SandboxName::parse(&templates::builder_name(&build.kits)).map_err(|e| anyhow!("{e}"))?;
        let builder = SandboxRef::new(build.host.clone(), name);
        if let Some(first) = &build.after {
            // Best effort: a sandbox stopped or removed meanwhile is not waited for.
            let (commands, marked) = self.startup_commands(&build.resolved);
            let _ = self.wait_for_startups(first, &commands, &marked, &run).await;
        }
        let cfg = &build.cfg;
        let (mut env, mut ro_mounts) = (vec![], vec![]);
        if cfg.cache && cache::wanted_by(&build.kits) {
            let (dir, _) = self.cache_for(&builder, cfg, &build.kits, &build.resolved, &build.on_host).await?;
            env.push(format!("SBXW_CACHE={dir}"));
            ro_mounts.push(dir);
        }
        tracing::info!("building the automatic template for {} in '{builder}'", build.kits.join(", "));
        let scratch = self.scratch_up(builder, "template-build", build.on_host.clone(), cfg, env, ro_mounts, vec![], None, true).await?;
        let built = self.save_auto_template(&scratch.sb, &build.kits, &build.resolved, false, &mut run).await;
        self.scratch_down(&scratch).await;
        built
    }

    /// What the warm of an automatic template with these kits (as
    /// directories here) depends on: the kits' files and the sbx version.
    fn warm_key(&self, resolved: &[String]) -> String {
        templates::warm_key(&templates::fingerprint(&spec_texts(resolved)), &self.template_versions().0)
    }

    fn warm_file(&self) -> PathBuf {
        self.store.paths.state().join("template-warm.json")
    }

    /// What was last warmed, by `<host>/<tag>`: its [`App::warm_key`].
    /// Lenient: a file that does not read is no warm at all.
    fn warmed(&self) -> std::collections::BTreeMap<String, String> {
        std::fs::read(self.warm_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Note that sbx holds its image of template `key` with the kits of
    /// warm key `warm`. Only the templates sbxw still records are kept.
    fn set_warmed(&self, key: &str, warm: &str) {
        let _w = self.warming.lock().unwrap();
        let mut all = self.warmed();
        all.insert(key.to_string(), warm.to_string());
        all.retain(|k, _| k.split_once('/').is_some_and(|(h, tag)| self.templates_of_host(h).iter().any(|r| r.tag == tag)));
        let bytes = serde_json::to_vec_pretty(&all).unwrap_or_default();
        if let Err(e) = crate::store::write_atomic(&self.warm_file(), &bytes) {
            tracing::warn!("could not record the warmed template {key}: {e:#}");
        }
    }

    fn templates_of_host(&self, host: &str) -> Vec<templates::Record> {
        match sbxw_core::names::HostName::parse(host) {
            Ok(h) => self.store.templates_of(&h),
            Err(_) => vec![],
        }
    }

    /// Warm sbx's assembled image of `w`'s template and kits in the
    /// background: create a scratch sandbox from it with the same kit list,
    /// then remove it, so the next creation finds the image cached. One at a
    /// time per host, in a queue; skipped when already warmed for these kits
    /// and this sbx, while a person's creation from it runs (that creation
    /// warms it), or when it failed for these kits and this sbx before
    /// (never in a loop).
    fn warm_later(self: &Arc<Self>, w: Warm) {
        let key = format!("{}/{}", w.host, w.tag);
        let warm = self.warm_key(&w.resolved);
        if self.warmed().get(&key) == Some(&warm) {
            return;
        }
        let host = w.host.clone();
        {
            let mut st = self.warming.lock().unwrap();
            if st.failed.contains(&format!("{key}#{warm}")) {
                return;
            }
            if let Some(q) = st.queues.get_mut(&host) {
                if !q.iter().any(|x| x.tag == w.tag) {
                    q.push_back(w);
                }
                return;
            }
            st.queues.insert(host.clone(), std::collections::VecDeque::from([w]));
        }
        let app = self.clone();
        tokio::spawn(async move {
            loop {
                let next = {
                    let mut st = app.warming.lock().unwrap();
                    match st.queues.get_mut(&host).and_then(|q| q.pop_front()) {
                        Some(w) => w,
                        None => {
                            st.queues.remove(&host);
                            return;
                        }
                    }
                };
                app.warm_one(next).await;
            }
        });
    }

    async fn warm_one(&self, w: Warm) {
        let key = format!("{}/{}", w.host, w.tag);
        let warm = self.warm_key(&w.resolved);
        if self.warmed().get(&key) == Some(&warm) {
            return;
        }
        // Still sbxw's template for these kits: one replaced meanwhile is not.
        if !self.store.templates_of(&w.host).iter().any(|r| r.tag == w.tag && r.kits == w.kits) {
            return;
        }
        {
            let mut st = self.warming.lock().unwrap();
            if st.creating.contains_key(&key) {
                tracing::info!("sbx's kit image for {key} is not warmed by the daemon: a creation from it runs and warms it");
                return;
            }
            st.failed.insert(format!("{key}#{warm}"));
        }
        let name = match sbxw_core::names::SandboxName::parse(&templates::warmer_name(&w.kits)) {
            Ok(n) => n,
            Err(e) => return tracing::warn!("sbx's kit image for {key} was not warmed: {e}"),
        };
        let sb = SandboxRef::new(w.host.clone(), name);
        tracing::info!("warming sbx's kit image for {key} in '{sb}' ({} kits)", w.on_host.len());
        let started = std::time::Instant::now();
        match self.scratch_up(sb, "template-warm", w.on_host.clone(), &w.cfg, vec![], vec![], vec![], Some(w.tag.clone()), false).await {
            Ok(scratch) => {
                let created = started.elapsed().as_millis() as u64;
                self.scratch_down(&scratch).await;
                self.warming.lock().unwrap().failed.remove(&format!("{key}#{warm}"));
                self.set_warmed(&key, &warm);
                tracing::info!(
                    "warmed sbx's kit image for {key}: created in {}, removed after {}",
                    timings::human(created),
                    timings::human(started.elapsed().as_millis() as u64)
                );
            }
            Err(e) => tracing::warn!(
                "sbx's kit image for {key} was not warmed ({e:#}); not tried again for these kits and this sbx until the daemon restarts"
            ),
        }
    }

    /// At the daemon's start, after an sbxw update for instance: warm each
    /// automatic template of this machine that is fresh and was not warmed
    /// for its kits' files and this sbx. With the daemon's config (sizing,
    /// kit mounts): the project's is not known here.
    pub(crate) fn warm_templates_at_start(self: &Arc<Self>) {
        let local = sbxw_core::names::HostName::local();
        let records = self.store.templates_of(&local);
        let (sbx, sbxw) = self.template_versions();
        for r in &records {
            let Ok(resolved) = bundled::resolve(&self.store.paths, &r.kits) else { continue };
            let content = templates::fingerprint(&spec_texts(&resolved));
            let now = templates::Current { sbx: &sbx, sbxw, content: &content };
            if !matches!(templates::check(&records, &r.kits, &now), templates::Freshness::Fresh { record } if record.tag == r.tag) {
                continue;
            }
            let cfg = Config { kits: resolved.clone(), ..self.cfg.clone() };
            self.warm_later(Warm { host: local.clone(), tag: r.tag.clone(), kits: r.kits.clone(), on_host: resolved.clone(), resolved, cfg });
        }
    }

    /// The kit cache as a sandbox with `kits` mounts it, which is read-only
    /// whoever asks, and whether it is being filled. When a kit of the list
    /// has not filled it, or its fill expired, the daemon fills it in a
    /// sandbox of its own ([`App::fill_cache`]) while the sandbox being
    /// created installs from the network. `kits`, `resolved` and `on_host`
    /// are the same kits: as the project names them, as directories here,
    /// and as `sbx` on the sandbox's host names them.
    async fn cache_for(self: &Arc<Self>, sb: &SandboxRef, cfg: &Config, kits: &[String], resolved: &[String], on_host: &[String]) -> Result<(String, bool)> {
        let host = self.host_for(sb).await?;
        let root = self.root_on(sb).await?;
        let (dir, mount) = cache::claim_on(&*host.fs, &root, cfg.cache_ttl(), kits).await?;
        let dir = dir.to_string_lossy().into_owned();
        if mount == cache::Mount::Fill {
            let fills: Vec<usize> = kits.iter().enumerate().filter(|(_, k)| cache::fills(k)).map(|(i, _)| i).collect();
            let pick = |from: &[String]| fills.iter().filter_map(|i| from.get(*i).cloned()).collect::<Vec<_>>();
            let fill = CacheFill { host: sb.host.clone(), dir: dir.clone(), resolved: pick(resolved), on_host: pick(on_host), cfg: cfg.clone() };
            let app = self.clone();
            tokio::spawn(async move {
                match app.fill_cache(&fill).await {
                    Ok(()) => tracing::info!("the kit cache on host '{}' is filled", fill.host),
                    // The claim's lock stands for half an hour: the next
                    // sandbox created after that starts another fill.
                    Err(e) => tracing::warn!("the kit cache on host '{}' was not filled: {e:#}", fill.host),
                }
            });
        }
        Ok((dir, mount == cache::Mount::Fill))
    }

    /// Fill the kit cache from a sandbox of the daemon's own: created with
    /// the caching kits and the cache writable, left to run their startup
    /// installs (which download into it and mark it), then removed. Nobody
    /// works in it and it has no workspace to read, so nothing a person or
    /// an agent does can reach what every later sandbox copies and runs.
    async fn fill_cache(self: &Arc<Self>, fill: &CacheFill) -> Result<()> {
        let sink: Sink = Arc::new(|_| {});
        let run = Run { sink: &sink, warnings: vec![] };
        let name = sbxw_core::names::SandboxName::parse(cache::FILLER).map_err(|e| anyhow!("{e}"))?;
        let filler = SandboxRef::new(fill.host.clone(), name);
        let env = vec![format!("SBXW_CACHE={}", fill.dir), "SBXW_CACHE_FILL=1".to_string()];
        tracing::info!("filling the kit cache on host '{}' in '{filler}'", fill.host);
        let scratch = self.scratch_up(filler, "cache-fill", fill.on_host.clone(), &fill.cfg, env, vec![], vec![fill.dir.clone()], None, true).await?;
        let (commands, marked) = self.startup_commands(&fill.resolved);
        let filled = self.wait_for_startups(&scratch.sb, &commands, &marked, &run).await;
        self.scratch_down(&scratch).await;
        filled
    }

    /// `~/.sbxw` on `sb`'s host.
    pub(crate) async fn root_on(&self, sb: &SandboxRef) -> Result<PathBuf> {
        match sb.is_local() {
            true => Ok(self.store.paths.root.clone()),
            false => self.ready_remote(sb).await?.root().await,
        }
    }

    /// Create `sb` with `kits` on an empty workspace under `~/.sbxw/<folder>/`
    /// and hold it up, with the project's sizing and egress and nothing else
    /// of the project: no tooling, token, environment, port or mount beyond
    /// the ones given. Removed again if it does not come up.
    /// `template`: created from it instead of sbx's image. `hold`: started
    /// and held up, with the project's egress; without, only created (what
    /// a warm needs: sbx assembles the image at the create).
    #[allow(clippy::too_many_arguments)]
    async fn scratch_up(&self, sb: SandboxRef, folder: &str, kits: Vec<String>, cfg: &Config, env: Vec<String>, ro_mounts: Vec<String>, rw_mounts: Vec<String>, template: Option<String>, hold: bool) -> Result<Scratch> {
        let sbx = self.sbx_for(&sb).await?;
        let host = self.host_for(&sb).await?;
        let n = &sb.name;
        // One left by a daemon that stopped midway.
        if sbx.exists(n).await {
            sbx.rm(std::slice::from_ref(n)).await?;
        }
        let workspace = self.root_on(&sb).await?.join(folder).join(n.as_str());
        host.fs.create_dir_all(&workspace).await.with_context(|| format!("creating {}", workspace.display()))?;
        let opts = CreateOpts {
            // The daemon's own sandboxes (a template's builder, its warmer,
            // the kit cache's filler) are Claude Code, whatever the project's
            // agent: a template is Claude Code's, and the cache holds the
            // kits' downloads, which no agent decides.
            agent: AgentKind::Claude,
            workspace: workspace.to_string_lossy().into_owned(),
            ro_mounts,
            kits,
            publish: vec![],
            kit_mounts: cfg.kit_mount_specs(),
            skills: cfg.skills_mode().map(String::from),
            pull: cfg.pull_policy().map(String::from),
            env,
            env_files: vec![],
            rw_mounts,
            template,
            workspaces: vec![],
            cpus: (cfg.cpus > 0).then_some(cfg.cpus),
            memory: Some(cfg.memory.clone()).filter(|m| !m.is_empty()),
        };
        // Out of the sandbox list from before it exists until it is removed.
        self.scratches.lock().unwrap().insert(sb.clone());
        if let Err(e) = sbx.create(n, &opts, None).await {
            self.scratches.lock().unwrap().remove(&sb);
            return Err(e).with_context(|| format!("creating '{sb}'"));
        }
        let scratch = Scratch { sb, sbx, host, workspace };
        if !hold {
            return Ok(scratch);
        }
        let up = async {
            let (sbx, n) = (&scratch.sbx, &scratch.sb.name);
            // Held up with nobody attached: the kits' startup runs in a
            // running sandbox only.
            sbx.run_detached(n).await?;
            if !sbx.wait_until_running(n, BUILDER_BOOT).await {
                bail!("'{}' did not start", scratch.sb);
            }
            // The project's egress, as its own sandboxes get it: a kit's
            // install may count on it. Best effort, as an organization may
            // manage the policy.
            if !cfg.network_allow.is_empty() {
                if let Err(e) = sbx.policy("allow", Some(n), &cfg.network_allow.join(",")).await {
                    tracing::warn!("'{}': the network allowlist was not applied: {e:#}", scratch.sb);
                }
            }
            if !cfg.network_deny.is_empty() {
                if let Err(e) = sbx.policy("deny", Some(n), &cfg.network_deny.join(",")).await {
                    tracing::warn!("'{}': the network denylist was not applied: {e:#}", scratch.sb);
                }
            }
            Ok(())
        }
        .await;
        match up {
            Ok(()) => Ok(scratch),
            Err(e) => {
                self.scratch_down(&scratch).await;
                Err(e)
            }
        }
    }

    /// Remove a scratch sandbox and its workspace: it is nobody's to keep.
    async fn scratch_down(&self, scratch: &Scratch) {
        let n = &scratch.sb.name;
        if let Err(e) = scratch.sbx.rm(std::slice::from_ref(n)).await {
            tracing::warn!("could not remove '{}' ({e:#}) — `sbx rm {n}` it by hand", scratch.sb);
        }
        let _ = scratch.host.fs.remove(&scratch.workspace).await;
        // Last: one that could not be removed shows again, to be removed by hand.
        self.scratches.lock().unwrap().remove(&scratch.sb);
    }

    /// Put `kit` in the list the sidebar's ✓ offers for `name`, for the pane
    /// that answers sbx's prompt.
    fn wait_for_kit_approval(&self, name: &SandboxRef, kit: &str) {
        let mut waiting = self.kit_approvals.lock().unwrap();
        let list = waiting.entry(name.clone()).or_default();
        if !list.iter().any(|k| k == kit) {
            list.push(kit.to_string());
        }
    }

    /// The sbx and sbxw versions a template is recorded against.
    pub fn template_versions(&self) -> (String, &'static str) {
        (self.versions.sbx.clone().unwrap_or_else(|| "unknown".into()), env!("CARGO_PKG_VERSION"))
    }

    /// Snapshot the sandbox just brought up as this kit list's automatic
    /// template, then remove the one it replaces.
    async fn save_auto_template(&self, name: &SandboxRef, kits: &[String], resolved: &[String], keep_running: bool, run: &mut Run<'_>) -> Result<()> {
        let (commands, marked) = self.startup_commands(resolved);
        let unseen: Vec<&String> = resolved.iter().filter(|k| !std::path::Path::new(k.as_str()).join("spec.yaml").is_file()).collect();
        if !unseen.is_empty() {
            run.warn(format!(
                "kits without a local spec are not waited for: {} — if their startup installs \
                 something, the template may not hold it",
                unseen.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        self.wait_for_startups(name, &commands, &marked, run).await?;

        let (sbx, sbxw) = self.template_versions();
        let tag = templates::auto_tag(kits, sbxw, &sbx);
        run.info(format!("saving '{name}' as {tag}"));
        let (saved, warnings) = self.snapshot(name, &tag, keep_running).await;
        warnings.into_iter().for_each(|w| run.warn(w));
        saved?;

        let record = templates::Record {
            tag: tag.clone(),
            sbx,
            sbxw: sbxw.to_string(),
            kits: kits.to_vec(),
            created_at: unix_now(),
            content: templates::fingerprint(&spec_texts(resolved)),
            used_at: unix_now(),
        };
        let mut records = self.store.templates_of(&name.host);
        let old = templates::replace(&mut records, record);
        self.store.set_templates_of(&name.host, &records).context("recording the automatic template")?;
        run.info(format!("new sandboxes with these kits now start from {tag}"));
        if let Some(old) = old.filter(|o| o.tag != tag) {
            match self.sbx_for(name).await?.template_rm(&old.tag).await {
                Ok(()) => run.info(format!("removed the previous template {}", old.tag)),
                Err(e) => run.warn(format!("could not remove the previous template {} ({e:#}) — `sbx template rm` it by hand", old.tag)),
            }
        }
        // The templates of kit lists no sandbox was created with for a month:
        // each is a whole sandbox image, and a missing one is rebuilt in the
        // background the day it is wanted again.
        let (unused, changed) = templates::take_unused(&mut records, unix_now(), &tag);
        if changed {
            self.store.set_templates_of(&name.host, &records).context("recording the automatic templates")?;
        }
        for gone in unused {
            match self.sbx_for(name).await?.template_rm(&gone.tag).await {
                Ok(()) => run.info(format!("removed the template {}, unused for a month", gone.tag)),
                Err(e) => run.warn(format!("could not remove the unused template {} ({e:#}) — `sbx template rm` it by hand", gone.tag)),
            }
        }
        Ok(())
    }

    /// Save a running sandbox as template `tag` without its secrets: taken out,
    /// snapshot taken, put back whatever happened. A save that stopped the
    /// sandbox restarts it, unless `keep_running` is off. Warnings concern
    /// putting things back.
    pub async fn snapshot(&self, sb: &SandboxRef, tag: &str, keep_running: bool) -> (Result<()>, Vec<String>) {
        let mut warnings = Vec::new();
        let sbx = match self.sbx_for(sb).await {
            Ok(s) => s,
            Err(e) => return (Err(e), warnings),
        };
        let name = &sb.name;
        let mut kept: Vec<(&str, Vec<u8>)> = Vec::new();
        for path in templates::SECRETS {
            match sbx.exec(name, &["cat", path], None).await {
                Ok(out) if out.success() => kept.push((path, out.stdout)),
                Ok(_) => {}
                Err(e) => return (Err(e), warnings),
            }
        }
        let scrub: Vec<&str> = ["rm", "-f"].into_iter().chain(templates::SECRETS).collect();
        match sbx.exec(name, &scrub, None).await {
            Ok(out) if out.success() => {}
            Ok(out) => return (Err(anyhow!("could not take the sandbox's secrets out: {}", String::from_utf8_lossy(&out.stderr).trim())), warnings),
            Err(e) => return (Err(e), warnings),
        }

        let saved = sbx.template_save(name, tag).await;

        let stopped = matches!(saved, Ok(true)) || !sbx.is_running(name).await;
        if stopped {
            let back = sbx.run_detached(name).await.is_ok() && sbx.wait_until_running(name, Duration::from_secs(60)).await;
            if !back {
                warnings.push(format!("'{name}' did not come back after the snapshot — its token returns on `sbxw up {name}`"));
                return (saved.map(drop), warnings);
            }
        }
        for (path, data) in &kept {
            if let Err(e) = sbx.write_file(name, path, data, true).await {
                // Only the token is reinstalled by a bring-up: a sign-in file is the agent's own.
                let then = match *path == templates::SECRETS[0] {
                    true => format!("`sbxw up {name}` reinstalls it"),
                    false => "sign in again in the sandbox".to_string(),
                };
                warnings.push(format!("could not put {path} back after the snapshot ({e:#}) — {then}"));
            }
        }
        if stopped && !keep_running {
            // `run -d` holds it up with nobody attached; give it back its idle stop.
            let _ = sbx.stop(name).await;
        }
        (saved.map(drop), warnings)
    }

    /// The startup commands of the kits at `resolved` (local directories),
    /// and those of them that leave an end marker: the bundled kits', whose
    /// scripts this build wrote.
    pub(crate) fn startup_commands(&self, resolved: &[String]) -> (Vec<String>, Vec<String>) {
        let bundled = self.store.paths.kits();
        let (mut all, mut marked) = (Vec::new(), Vec::new());
        for kit in resolved {
            let Ok(spec) = std::fs::read_to_string(Path::new(kit).join("spec.yaml")) else { continue };
            let commands = templates::startup_commands(&spec);
            if Path::new(kit).starts_with(&bundled) {
                marked.extend(commands.iter().filter(|c| templates::marker_of(c).is_some()).cloned());
            }
            all.extend(commands);
        }
        (all, marked)
    }

    /// Until the kits' startup commands are over in the guest: they start in
    /// the background after `sbx create` returns, and a snapshot taken
    /// mid-install is broken.
    ///
    /// A command in `marked` is over when its end marker for this boot is
    /// there, which is exact: it cannot be mistaken for one that has not
    /// started yet. The others are judged on the process list, as none of
    /// them running, twice in a row, once they have had time to start. That
    /// judgement also stands in for a marker that never comes, after
    /// `MARKER_GRACE` of quiet.
    async fn wait_for_startups(&self, sb: &SandboxRef, commands: &[String], marked: &[String], run: &Run<'_>) -> Result<()> {
        self.startups_over(sb, commands, marked, run, Watch::Snapshot).await
    }

    /// [`Self::wait_for_startups`] for a measurement only (`svc::timings`):
    /// rarer looks, nothing said while it waits, and its own bound.
    pub(crate) async fn watch_startups(&self, sb: &SandboxRef, commands: &[String], marked: &[String], sink: &Sink) -> Result<()> {
        let run = Run { sink, warnings: vec![] };
        self.startups_over(sb, commands, marked, &run, Watch::Measure).await
    }

    async fn startups_over(&self, sb: &SandboxRef, commands: &[String], marked: &[String], run: &Run<'_>, watch: Watch) -> Result<()> {
        if commands.is_empty() {
            return Ok(());
        }
        let sbx = self.sbx_for(sb).await?;
        let name = &sb.name;
        let (poll, timeout, announce) = match watch {
            Watch::Snapshot => (STARTUP_POLL, STARTUP_TIMEOUT, true),
            Watch::Measure => (timings::WATCH_POLL, timings::WATCH_FOR, false),
        };
        if announce {
            run.info("waiting for the kits' startup installs to finish before the snapshot");
        }
        let started = tokio::time::Instant::now();
        let deadline = started + timeout;
        let mut quiet = 0;
        let mut quiet_since: Option<tokio::time::Instant> = None;
        let mut seen = false;
        let mut shown = String::new();
        loop {
            // A measurement never starts a sandbox: `sbx exec` would start a
            // stopped one, so it runs only on one `sbx ls` (which cannot
            // start it) has just seen running, and the watch ends quietly
            // otherwise. A stop landing between the two calls is the window
            // left; the daemon's own stop and remove cancel the watch first.
            if matches!(watch, Watch::Measure) && !sbx.is_running(name).await {
                return Err(anyhow::Error::new(timings::NotRunning));
            }
            let out = sbx.exec(name, &["sh", "-c", templates::PROCESS_LIST], None).await?;
            if !out.success() {
                bail!("could not list the sandbox's processes: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            let ps = out.stdout_str();
            let busy = templates::still_running(&ps, commands);
            let finished = templates::finished(&ps, marked);
            let unmarked = marked.iter().filter(|c| !finished.contains(&c.as_str())).count();
            if marked.len() == commands.len() && unmarked == 0 {
                // Every command says so itself.
                return Ok(());
            }
            // Nothing running proves nothing until the commands have had time
            // to start: seen one, or a guest up for longer than that.
            let settled = seen
                || templates::uptime(&ps).is_some_and(|u| u >= STARTUP_SETTLE.as_secs_f64())
                || started.elapsed() >= STARTUP_SETTLE;
            if busy.is_empty() && settled {
                quiet += 1;
                let since = *quiet_since.get_or_insert_with(tokio::time::Instant::now);
                // Twice in a row: one command ending as the next begins is not done.
                if quiet >= 2 && unmarked == 0 {
                    return Ok(());
                }
                if quiet >= 2 && since.elapsed() >= MARKER_GRACE {
                    run.info(format!("{unmarked} startup command(s) left no end marker; judged on the process list"));
                    return Ok(());
                }
            } else if !busy.is_empty() {
                seen = true;
                quiet = 0;
                quiet_since = None;
                let now = format!("still installing: {}", busy.join(", "));
                if now != shown && announce {
                    run.info(&now);
                }
                shown = now;
            }
            if tokio::time::Instant::now() >= deadline {
                bail!("kit startup still running after {} min: {}", timeout.as_secs() / 60, busy.join(", "));
            }
            tokio::time::sleep(poll).await;
        }
    }

    /// `sbx create` with the port mappings, retried without them when the
    /// all-or-nothing `-p` loses the sandbox over one busy host port.
    /// `inside` collects what sbx's output says of the create's parts
    /// (`timings::Inside`): read leniently, never a reason to fail.
    async fn create_with_port_fallback(&self, sb: &SandboxRef, opts: &CreateOpts, sink: &Sink, inside: &Arc<std::sync::Mutex<timings::Inside>>, run: &mut Run<'_>) -> Result<()> {
        let sbx = self.sbx_for(sb).await?;
        let name = &sb.name;
        let s = sink.clone();
        let parts = inside.clone();
        let lines: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |l: &str| {
            parts.lock().unwrap().read_line(l);
            if let Some(p) = progress::detail(l) {
                s(p);
            }
        });
        // A host port already taken on this machine fails the whole create,
        // after sbx has built the kits and prepared the image: asked of the
        // OS first, that create is not attempted at all. A remote host's
        // ports cannot be probed from here, so it keeps the retry below.
        let busy = if sb.is_local() && !cfg!(test) { busy_host_ports(&opts.publish) } else { vec![] };
        if !busy.is_empty() {
            run.warn(format!(
                "host port already in use: {} — '{name}' is created without its port mappings; each is then \
                 published on its own once it runs, so a busy port costs that port, not the sandbox",
                busy.join(", ")
            ));
            let bare = CreateOpts { publish: vec![], ..opts.clone() };
            return sbx.create(name, &bare, Some(lines)).await;
        }
        let first = match sbx.create(name, opts, Some(lines.clone())).await {
            Ok(()) => return Ok(()),
            Err(e) if opts.publish.is_empty() => return Err(e),
            // An image sbx cannot find is not a port problem: without ports it
            // would fail the same way, under a message blaming the ports.
            Err(e) if format!("{e:#}").contains("pull failed") => {
                let from = opts.template.as_deref().map_or_else(|| "sbx's image".to_string(), |t| format!("template {t}"));
                return Err(e.context(format!("sbx could not find {from} to create '{name}' from")));
            }
            Err(e) => e,
        };
        if sbx.exists(name).await {
            run.warn(format!(
                "'{name}' was created but its ports could not be published at creation ({first:#}); \
                 they are retried one by one once it runs"
            ));
            return Ok(());
        }
        // On this machine no program listened on those ports (asked above):
        // sbx 0.55 also refuses a mapping that overlaps another sandbox's,
        // a stopped one's included, which no probe of the OS can see.
        let overlap = if sb.is_local() {
            " No program listens on those host ports here: another sandbox may keep a mapping on one \
             (sbx 0.55 refuses overlapping mappings, a stopped sandbox's included; `sbx port ls <sandbox>` shows them)."
        } else {
            ""
        };
        run.warn(format!(
            "creating '{name}' with its port mappings failed ({first:#}) — retrying without them; each \
             port is then published on its own, so a busy host port costs that port, not the sandbox.{overlap}"
        ));
        let bare = CreateOpts { publish: vec![], ..opts.clone() };
        sbx
            .create(name, &bare, Some(lines))
            .await
            .map_err(|e| anyhow!("{e:#}\n(create with port mappings had failed with: {first:#})"))
    }

    /// Check the person's own local kits before anything is created. Since sbx
    /// 0.51 `claude` is a kit spec v3 workload and a v1/v2 kit does not compose
    /// with it: refuse here, naming the kit, instead of after an image pull.
    /// (`sbx kit validate` reads only v1/v2, so it cannot check this.) Bundled
    /// kits ship v3; remote references are sbx's to resolve.
    fn validate_kits(&self, kits: &[String]) -> Result<()> {
        let broken: Vec<String> = kits
            .iter()
            .filter(|k| kits::bundled_name(k).is_none())
            .filter_map(|k| kits::incompatible_spec(std::path::Path::new(k.as_str())).map(|why| format!("{k}: {why}")))
            .collect();
        if !broken.is_empty() {
            bail!("kit check failed — nothing was created or changed:\n{}", broken.join("\n"));
        }
        Ok(())
    }

    /// Wait for `running`, then (re)publish every mapping: they do not survive
    /// a stop. A busy host port costs that port, reported, never the rest. A
    /// task of the daemon, so it outlives the request.
    fn republish_ports(self: &Arc<Self>, name: SandboxRef, specs: Vec<String>, up: bool) {
        if specs.is_empty() {
            return;
        }
        let app = self.clone();
        tokio::spawn(async move {
            let sbx = match app.sbx_for(&name).await {
                Ok(s) => s,
                Err(e) => return tracing::warn!("ports of '{name}' not published: {e:#}"),
            };
            if !up && !sbx.wait_until_running(&name.name, Duration::from_secs(60)).await {
                tracing::info!("'{name}' is not running; its ports are published on its next start");
                return;
            }
            for spec in &specs {
                match sbx.publish(&name.name, spec).await {
                    Ok(()) => {
                        tracing::info!("published {spec} for '{name}'");
                        app.forward_port(&name, spec).await;
                    }
                    Err(e) => tracing::warn!(
                        "could not publish {spec} for '{name}': {e:#}\nif that host port is taken (by a \
                         program, or since sbx 0.55 by another sandbox's mapping, kept while it is stopped: \
                         `sbx port ls <sandbox>`), free it (or change host_port) and run `sbxw ports {name}`"
                    ),
                }
            }
        });
    }
}

impl App {
    /// The kits `refs` as `sbx` on `on_host` names them: unchanged here,
    /// mirrored for a remote host (once per content), refusing a kit that
    /// carries secrets to a host not trusted with them.
    async fn kits_on(&self, on_host: Option<&Remote>, refs: &[String], run: &Run<'_>) -> Result<(Vec<String>, bool)> {
        let Some(r) = on_host else { return Ok((refs.to_vec(), false)) };
        if refs.is_empty() {
            return Ok((vec![], false));
        }
        let root = r.root().await?;
        let m = crate::host::kits::mirror_via(&*r.host.fs, Some(&*r.host.exec), &self.store.paths.root, &root, refs, r.cfg.trust_secrets)
            .await
            .with_context(|| format!("copying kits to host '{}'", r.cfg.name))?;
        for c in &m.copied {
            run.info(format!("kit copied to host '{}': {c}", r.cfg.name));
        }
        Ok((m.refs, !m.copied.is_empty()))
    }

    /// Remove, in the background, the kits mirrored to `r`'s host that none
    /// of its sandboxes uses any more (see [`crate::host::kits::prune`]).
    /// What is in use is asked of the host's own sbx, sandbox by sandbox, so
    /// one made by another daemon counts too; a sandbox that cannot be
    /// asked, or names no kit at all, ends the attempt with nothing removed.
    fn prune_mirrors_later(self: &Arc<Self>, r: Arc<Remote>) {
        tokio::spawn(async move {
            let pruned: Result<Vec<String>> = async {
                let sbx = r.sbx().await?;
                let mut in_use = Vec::new();
                for sb in crate::svc::sandboxes::list_strict(&sbx).await? {
                    let name = sbxw_core::names::SandboxName::parse(&sb.name).map_err(|e| anyhow!("{}: {e}", sb.name))?;
                    let kits = sbx.inspect(&name).await?.kits;
                    if kits.is_empty() {
                        bail!("sbx names no kit for '{name}'");
                    }
                    in_use.extend(kits);
                }
                crate::host::kits::prune(&*r.host.fs, &r.root().await?, &in_use, MIRROR_UNUSED_FOR).await
            }
            .await;
            match pruned {
                Ok(removed) if removed.is_empty() => {}
                Ok(removed) => tracing::info!("host '{}': removed {} unused mirrored kit(s): {}", r.cfg.name, removed.len(), removed.join(", ")),
                Err(e) => tracing::info!("host '{}': mirrored kits left as they are: {e:#}", r.cfg.name),
            }
        });
    }

    /// After a failed `sbx create` or `sbx kit add`: the hosts sbx refused,
    /// as a [`Progress::Denied`], when there are any. sbx's own list (0.54,
    /// through [`sbxw_sbx::SbxFailure`]) first, else what the sandbox's
    /// policy log blocked since `since`. Says nothing when neither names one.
    async fn report_denied(&self, run: &Run<'_>, sb: &SandboxRef, step: &str, kit: Option<&String>, e: &anyhow::Error, since: &str) {
        let Ok(sbx) = self.sbx_for(sb).await else { return };
        let failure = e.chain().find_map(|c| c.downcast_ref::<sbxw_sbx::SbxFailure>());
        let message = failure.map_or_else(|| format!("{e:#}"), |f| f.message.clone());
        let exists = sbx.exists(&sb.name).await;
        let (hosts, source) = match failure.map(|f| f.denied.clone()).filter(|d| !d.is_empty()) {
            Some(d) => (d, "sbx"),
            None if exists => {
                let mut hosts: Vec<String> = Vec::new();
                for b in sbx.blocked_since(&sb.name, since).await {
                    if !b.resource.is_empty() && !hosts.contains(&b.resource) {
                        hosts.push(b.resource);
                    }
                }
                (hosts, "policy_log")
            }
            None => (Vec::new(), "policy_log"),
        };
        if let Some(p) = denied_event(step, kit.cloned(), hosts, source, exists, message) {
            tracing::warn!("'{sb}': sbx refused hosts during {step}");
            (run.sink)(p);
        }
    }

    /// For a remote sandbox, forward the host port of a just-published
    /// `ip:host_port:sandbox_port` here, through its host's link.
    /// The local end of the forward, `None` for a local sandbox or when it failed.
    pub(crate) async fn forward_port(&self, sb: &SandboxRef, spec: &str) -> Option<u16> {
        if sb.is_local() {
            return None;
        }
        let port = spec.split(':').rev().nth(1).and_then(|p| p.parse::<u16>().ok())?;
        let r = self.remote(&sb.host).await.ok()?;
        match r.link.forward(port).await {
            Ok(local) => {
                tracing::info!("'{sb}': port {port} on host '{}' → http://{}.{}.localhost:{local}", sb.host, sb.name, sb.host);
                Some(local)
            }
            Err(e) => {
                tracing::warn!("'{sb}': could not forward port {port}: {e:#}");
                None
            }
        }
    }
}

/// The `IP:HOST:SANDBOX` mappings whose host address something on this
/// machine already listens on. Only "address in use" counts: an address this
/// machine does not have yet (a loopback alias added later in the bring-up)
/// or a port this process may not bind says nothing about sbx's chances.
/// Whether sbx's template list holds `tag`. A listing sbx refused proves
/// nothing, so it counts as present.
fn template_listed(list: Result<Vec<sbxw_sbx::TemplateInfo>>, tag: &str) -> bool {
    match list {
        Ok(list) => list.iter().any(|t| t.tag == tag || t.tag.ends_with(&format!("/{tag}"))),
        Err(_) => true,
    }
}

fn busy_host_ports(specs: &[String]) -> Vec<String> {
    specs
        .iter()
        .filter(|spec| {
            let mut parts = spec.rsplitn(3, ':').skip(1);
            let port = parts.next().and_then(|p| p.parse::<u16>().ok());
            let ip = parts.next().and_then(|ip| ip.parse::<std::net::IpAddr>().ok());
            match (ip, port) {
                (Some(ip), Some(port)) => {
                    matches!(std::net::TcpListener::bind((ip, port)), Err(e) if e.kind() == std::io::ErrorKind::AddrInUse)
                }
                _ => false,
            }
        })
        .cloned()
        .collect()
}

/// The [`Progress::Denied`] for these hosts; `None` when there are none.
fn denied_event(step: &str, kit: Option<String>, hosts: Vec<String>, source: &str, exists: bool, message: String) -> Option<Progress> {
    let allow_scope = if exists { "sandbox" } else { "global" };
    (!hosts.is_empty()).then(|| Progress::Denied { step: step.into(), kit, hosts, source: source.into(), exists, allow_scope: allow_scope.into(), message })
}

/// `secs` since the epoch as RFC 3339 UTC (`2026-11-23T09:05:00Z`), the
/// form sbx writes `last_seen` in, for a string comparison against it.
fn utc_rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn sorted(v: &[String]) -> Vec<String> {
    let mut v = v.to_vec();
    v.sort();
    v
}

/// What a kit waiting for the person's approval tells them, whether sbx
/// was asked this time or not.
fn approval_warning(name: &SandboxRef, n: &str, kit: &str) -> String {
    format!(
        "kit '{kit}' asks for network access '{name}' was not granted, and sbx wants you to approve it: \
         press ✓ on '{name}' in the sidebar to answer in a pane, or run `sbx kit add {n} {kit}` in a terminal."
    )
}

async fn canon_string(host: &Host, p: &Path) -> String {
    host.fs.canonicalize(p).await.unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().into_owned()
}

/// Whether `p` is a directory on `host`.
async fn is_dir_on(host: &Host, p: &std::path::Path) -> Result<bool> {
    Ok(matches!(host.fs.stat(p).await?, Some(m) if m.kind == crate::host::Kind::Dir))
}

/// `git clone <url> <dir>` on `host`, when `dir` is not there yet.
async fn clone_if_missing(host: &Host, url: &str, dir: &std::path::Path) -> Result<()> {
    if host.fs.lstat(dir).await?.is_some() {
        return Ok(());
    }
    if url.starts_with('-') {
        bail!("'{url}' is not a git URL");
    }
    let d = dir.to_string_lossy().into_owned();
    let out = host
        .exec
        .exec(sbxw_sbx::host::HostCmd::new("git", vec!["clone".into(), "--".into(), url.into(), d.clone()]))
        .await?;
    if !out.success() {
        bail!("git clone {url} {d} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// A remote workspace's `sbxw.toml`, read on its host; the defaults when it
/// has none. Relative paths are the host's, against the workspace. Its
/// `source` stays unset: the file is not on this machine to re-read.
async fn remote_config(host: &Host, workspace: &std::path::Path) -> Result<Config> {
    Ok(read_remote_config(host, workspace).await?.unwrap_or_default())
}

/// As [`remote_config`], but `None` when the workspace has no `sbxw.toml`.
pub(crate) async fn read_remote_config(host: &Host, workspace: &std::path::Path) -> Result<Option<Config>> {
    let p = workspace.join("sbxw.toml");
    if host.fs.stat(&p).await?.is_none() {
        return Ok(None);
    }
    let raw = host.fs.read(&p, 1 << 20).await?;
    let mut cfg = Config::parse(&String::from_utf8_lossy(&raw)).with_context(|| format!("{} on host '{}'", p.display(), host.name))?;
    let rel = |v: String| if v.starts_with("./") || v.starts_with("../") { workspace.join(v).to_string_lossy().into_owned() } else { v };
    cfg.kits = std::mem::take(&mut cfg.kits).into_iter().map(rel).collect();
    cfg.env_files = std::mem::take(&mut cfg.env_files)
        .into_iter()
        .map(|f| if std::path::Path::new(&f).is_absolute() { f } else { workspace.join(f).to_string_lossy().into_owned() })
        .collect();
    Ok(Some(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{app_with, sbx_answer};
    use sbxw_sbx::runner::Output;

    fn with_port() -> Config {
        Config {
            ports: vec![sbxw_core::config::PortMap { alias: "myapp.local".into(), sandbox_port: 4200, host_port: 4200 }],
            ..Config::default()
        }
    }

    #[test]
    fn the_announced_plan_matches_the_steps_taken() {
        let ids = |existed, cfg: &Config| plan(existed, cfg, false).into_iter().map(|s| s.id).collect::<Vec<_>>();
        let bare = Config { network_allow: vec![], network_deny: vec![], kits: vec![], ..Config::default() };
        assert_eq!(ids(false, &bare), ["workspace", "create", "boot", "tooling", "ports"]);
        // As the bring-up sees them: sbxw's base kit first.
        let base_only = Config { kits: vec!["base".into()], ..bare.clone() };
        assert!(!ids(true, &base_only).contains(&"kits".to_string()), "the base kit is creation-only");
        let kits = Config { kits: vec!["base".into(), "k".into()], ..bare };
        assert!(!ids(false, &kits).contains(&"kits".to_string()));
        assert!(ids(true, &kits).contains(&"kits".to_string()));
        assert!(ids(false, &Config::default()).contains(&"policy".to_string()));
    }

    fn auto_request(dir: &std::path::Path, kits: Vec<String>, template: templates::Choice) -> BringUp {
        let ws = dir.join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        BringUp {
            name: SandboxRef::parse("myapp").unwrap(),
            workspace: ws,
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config { kits, template: "auto".into(), network_allow: vec![], network_deny: vec![], ..Config::default() },
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template,
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        }
    }

    /// An sbx whose sandboxes exist and run once created (and are gone once
    /// removed), whose kit install is seen running `busy` times, and whose
    /// secrets read back as "secret".
    fn auto_sbx(busy: usize) -> impl Fn(&[String]) -> Output + Send + Sync + 'static {
        let created = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let polls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        move |a: &[String]| {
            let joined = a.join(" ");
            match a.first().map(String::as_str) {
                Some("ls") => {
                    let rows: Vec<(String, &str)> = created.lock().unwrap().iter().map(|n| (n.clone(), "running")).collect();
                    crate::testing::ls(&rows.iter().map(|(n, s)| (n.as_str(), *s)).collect::<Vec<_>>())
                }
                Some("create") => {
                    created.lock().unwrap().push(a[4].clone());
                    Output::ok("")
                }
                Some("rm") => {
                    created.lock().unwrap().retain(|n| !a.contains(n));
                    Output::ok("")
                }
                Some("exec") if joined.contains("/proc/") => {
                    if polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < busy {
                        Output::ok("/sbin/init \nbash /k/install.sh \n")
                    } else {
                        Output::ok("/sbin/init \n")
                    }
                }
                Some("exec") if joined.contains(" cat ") => Output::ok("secret"),
                Some("template") if joined.starts_with("template ls") => Output::ok(r#"[{"tag":"sbxw-auto:fresh"}]"#),
                _ => sbx_answer(a),
            }
        }
    }

    /// Until `done`, or 20 s (only to stop a hang: a loaded machine does not
    /// reach it).
    async fn eventually(done: impl Fn() -> bool) -> bool {
        for _ in 0..2000 {
            if done() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        done()
    }

    fn kit_with_startup(dir: &std::path::Path) -> String {
        let kit = dir.join("kit");
        std::fs::create_dir_all(&kit).unwrap();
        std::fs::write(
            kit.join("spec.yaml"),
            "# syntax=docker/sandbox-kit:3\nschemaVersion: \"3\"\nkind: mixin\ncapabilities:\n  - type: com.docker.sandbox/lifecycle@1\n    config:\n      startup:\n        - command: [\"bash\", \"/k/install.sh\"]\n",
        )
        .unwrap();
        kit.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn a_rebuild_waits_for_the_installs_snapshots_without_secrets_and_drops_the_old_template() {
        let (dir, app, fake) = app_with(auto_sbx(3));
        let kits = vec![kit_with_startup(dir.path())];
        let old = templates::Record { tag: "sbxw-auto:old".into(), sbx: "0.47.0".into(), sbxw: "2.1.2".into(), kits: kits::with_base(&kits), created_at: 1, content: String::new(), used_at: 0 };
        app.store.set_templates(&[old]).unwrap();

        let w = app.provision(auto_request(dir.path(), kits.clone(), templates::Choice::Rebuild), None).await.unwrap();
        assert!(w.is_empty(), "{w:?}");
        let log = fake.log();
        let at = |p: &str| log.iter().position(|c| c.starts_with(p)).unwrap_or_else(|| panic!("no `{p}` in {log:?}"));
        assert!(!log[at("create")].contains("--template"), "rebuilt from sbx's image");
        assert_eq!(log.iter().filter(|c| c.contains("/proc/")).count(), 5, "three busy polls, then two quiet ones");
        assert!(at("exec myapp -- rm -f /home/agent/.sbxw/token") < at("template save myapp sbxw-auto:"), "secrets out before the save");
        assert!(at("template save") < at("exec -i myapp -- sh -c"), "and back after it");
        assert!(at("template save") < at("template rm sbxw-auto:old"), "the old one goes once the new one exists");
        let records = app.store.templates();
        assert_eq!(records.len(), 1);
        assert_eq!((records[0].sbxw.as_str(), records[0].sbx.as_str()), (env!("CARGO_PKG_VERSION"), "0.51.0"));
        assert!(log.iter().any(|c| c == &format!("template save myapp {}", records[0].tag)));
    }

    #[tokio::test]
    async fn a_fresh_template_is_used_and_a_stale_one_is_rebuilt_in_the_background() {
        let (dir, app, fake) = app_with(auto_sbx(0));
        let kits = vec!["sbxw:codemap".to_string()];
        let applied = kits::with_base(&kits);
        let fresh = templates::Record { tag: "sbxw-auto:fresh".into(), sbx: "0.51.0".into(), sbxw: env!("CARGO_PKG_VERSION").into(), kits: applied.clone(), created_at: 1, content: crate::bundled::fingerprint(&app.store.paths, &applied).unwrap(), used_at: 0 };
        app.store.set_templates(std::slice::from_ref(&fresh)).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let sink: Sink = Arc::new(move |p| s2.lock().unwrap().push(serde_json::to_string(&p).unwrap()));
        app.provision(auto_request(dir.path(), kits.clone(), templates::Choice::Default), Some(sink)).await.unwrap();
        assert!(fake.log().iter().any(|c| c.starts_with("create") && c.contains("--template sbxw-auto:fresh")));
        assert!(seen.lock().unwrap().iter().any(|l| l.contains("creating from the automatic template sbxw-auto:fresh")), "the card says so");
        assert!(!fake.log().iter().any(|c| c.starts_with("template save")), "a fresh template is left alone");

        let (dir, app, fake) = app_with(auto_sbx(0));
        app.store.set_templates(&[templates::Record { tag: "sbxw-auto:old".into(), sbx: "0.47.0".into(), ..fresh }]).unwrap();
        let w = app.provision(auto_request(dir.path(), kits, templates::Choice::Default), None).await.unwrap();
        assert!(w.is_empty(), "nobody is warned or made to wait: {w:?}");
        let builder = templates::builder_name(&applied);
        assert!(eventually(|| app.store.templates().iter().any(|r| r.sbx == "0.51.0")).await, "{:?}", fake.log());
        assert!(eventually(|| fake.log().iter().any(|c| c.starts_with("rm") && c.contains(&builder))).await, "the builder is removed");
        let log = fake.log();
        let at = |p: &str| log.iter().position(|c| c.starts_with(p)).unwrap_or_else(|| panic!("no `{p}` in {log:?}"));
        assert!(!log[at("create claude")].contains("--template"), "the person's sandbox comes from sbx's image");
        let made = at(&format!("create claude {}", app.store.paths.root.join("template-build").join(&builder).display()));
        assert!(log[made].contains(&format!("--name {builder}")) && !log[made].contains("myapp"), "{}", log[made]);
        assert!(log.iter().any(|c| c == &format!("run -d --name {builder}")), "held up so its kits install");
        assert!(at(&format!("template save {builder} sbxw-auto:")) < at("template rm sbxw-auto:old"), "the old one goes once the new one exists");
        assert!(!log.iter().any(|c| c.starts_with("template save myapp")), "never from the sandbox someone works in");
        assert_eq!(app.store.templates().len(), 1);
        // The build's task forgets it once build_template returns, after the
        // builder's `rm` above: waited for, as the log is.
        assert!(eventually(|| app.template_builds.lock().unwrap().is_empty()).await, "built: the next stale one may build again");
    }

    #[tokio::test]
    async fn saving_a_template_removes_the_ones_unused_for_a_month() {
        let (dir, app, fake) = app_with(auto_sbx(0));
        let rec = |tag: &str, kit: &str, used_at: u64| templates::Record { tag: tag.into(), sbx: "0.51.0".into(), sbxw: "1".into(), kits: vec![kit.into()], created_at: 1, content: "c".into(), used_at };
        app.store.set_templates(&[rec("sbxw-auto:lately", "a", unix_now() - 86_400), rec("sbxw-auto:forgotten", "b", unix_now() - 40 * 86_400), rec("sbxw-auto:before", "c", 0)]).unwrap();
        let w = app.provision(auto_request(dir.path(), vec!["sbxw:codemap".into()], templates::Choice::Rebuild), None).await.unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert!(fake.log().iter().any(|c| c == "template rm sbxw-auto:forgotten"), "{:?}", fake.log());
        let kept: Vec<String> = app.store.templates().into_iter().map(|r| r.tag).collect();
        assert_eq!(kept.len(), 3, "{kept:?}");
        assert!(kept.contains(&"sbxw-auto:lately".to_string()) && kept.contains(&"sbxw-auto:before".to_string()), "{kept:?}");
        assert!(!fake.log().iter().any(|c| c == "template rm sbxw-auto:before"), "a record with no last use starts its clock");
    }

    #[tokio::test]
    async fn the_snapshot_wait_still_looks_without_asking_whether_it_runs() {
        // Only the measurement checks `sbx ls` first; the wait before a
        // snapshot is as it was: it looks, whatever `ls` would say.
        let (_dir, app, fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "stopped")]),
            Some("exec") => Output::ok("/sbin/init \n"),
            _ => sbx_answer(a),
        });
        let sink: Sink = Arc::new(|_| {});
        let run = Run { sink: &sink, warnings: vec![] };
        let sb = SandboxRef::parse("myapp").unwrap();
        app.wait_for_startups(&sb, &["bash /k/install.sh".to_string()], &[], &run).await.unwrap();
        let log = fake.log();
        assert!(log.iter().filter(|c| c.contains("/proc/")).count() >= 2, "{log:?}");
        assert!(!log.iter().any(|c| c.starts_with("ls")), "{log:?}");
        // The measurement asks first, and does not look at a stopped one.
        let err = app.watch_startups(&sb, &["bash /k/install.sh".to_string()], &[], &sink).await.unwrap_err();
        assert!(err.downcast_ref::<timings::NotRunning>().is_some(), "{err:#}");
        let after = fake.log();
        assert_eq!(after.iter().filter(|c| c.contains("/proc/")).count(), log.iter().filter(|c| c.contains("/proc/")).count());
    }

    #[tokio::test]
    async fn end_markers_of_this_boot_end_the_wait_at_the_first_look() {
        let listing = "5.0\n/sbin/init \n#sbxw-markers\nboot-1\n\
            _home_agent_.sbxw_codemap_install-memory.mjs.done boot-1\n\
            _home_agent_.sbxw_codemap_install-hooks.mjs.done boot-1\n";
        let inner = auto_sbx(0);
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("exec") if a.join(" ").contains("/proc/") => Output::ok(listing),
            _ => inner(a),
        });
        let w = app.provision(auto_request(dir.path(), vec!["sbxw:codemap".into()], templates::Choice::Rebuild), None).await.unwrap();
        assert!(w.is_empty(), "{w:?}");
        let log = fake.log();
        assert_eq!(log.iter().filter(|c| c.contains("/proc/")).count(), 1, "no second look, no settling: {log:?}");
        assert!(log.iter().any(|c| c.starts_with("template save myapp sbxw-auto:")));
    }

    #[tokio::test]
    async fn a_background_build_that_fails_is_retried_later_not_at_once() {
        // The builder never shows as running; the sandboxes people create do.
        let made = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => {
                let made = made.lock().unwrap();
                crate::testing::ls(&made.iter().map(|n| (n.as_str(), "running")).collect::<Vec<_>>())
            }
            Some("create") => {
                if !a[4].starts_with("sbxw-tpl-") {
                    made.lock().unwrap().push(a[4].clone());
                }
                Output::ok("")
            }
            _ => sbx_answer(a),
        });
        let kits = vec!["sbxw:codemap".to_string()];
        let builder = templates::builder_name(&kits::with_base(&kits));
        let builds = || fake.log().iter().filter(|c| c.starts_with("create") && c.contains(&builder)).count();
        let removed = || fake.log().iter().filter(|c| c.starts_with("rm") && c.contains(&builder)).count();
        let up = async |name: &str| {
            let mut req = auto_request(dir.path(), kits.clone(), templates::Choice::Default);
            req.name = SandboxRef::parse(name).unwrap();
            app.provision(req, None).await.unwrap();
        };
        up("one").await;
        assert!(eventually(|| removed() == 1).await, "a failed builder is removed too");
        assert!(eventually(|| app.template_builds.lock().unwrap().values().all(|b| !b.running)).await);
        up("two").await;
        assert_eq!(builds(), 1, "not at once: {:?}", fake.log());
        let t = app.timelines().remove(0);
        assert!(t.summary.contains("No template: none existed yet for these kits; the last build failed, tried again at a creation after"), "{}", t.summary);
        {
            let mut b = app.template_builds.lock().unwrap();
            let st = b.values_mut().next().unwrap();
            assert_eq!(st.failures, 1);
            // The delay is over.
            st.retry_at = Some(std::time::Instant::now() - Duration::from_secs(1));
        }
        up("three").await;
        assert!(eventually(|| removed() == 2).await, "{:?}", fake.log());
        assert_eq!(builds(), 2, "tried again once its delay was over");
        assert!(eventually(|| app.template_builds.lock().unwrap().values().all(|b| b.failures == 2 && !b.running)).await);
        assert!(app.store.templates().is_empty());
        assert_eq!(retry_delay(1), BUILD_RETRY);
        assert_eq!(retry_delay(2), BUILD_RETRY * 2, "it grows");
        assert_eq!(retry_delay(40), BUILD_RETRY_MAX, "up to a bound");
    }

    #[tokio::test]
    async fn a_config_that_never_sets_template_uses_the_automatic_one_and_an_empty_one_does_not() {
        let kits = vec!["sbxw:codemap".to_string()];
        let applied = kits::with_base(&kits);
        for (raw, auto) in [(None, true), (Some(""), false)] {
            let (dir, app, fake) = app_with(auto_sbx(0));
            let content = crate::bundled::fingerprint(&app.store.paths, &applied).unwrap();
            let fresh = templates::Record { tag: "sbxw-auto:fresh".into(), sbx: "0.51.0".into(), sbxw: env!("CARGO_PKG_VERSION").into(), kits: applied.clone(), created_at: 1, content, used_at: 0 };
            app.store.set_templates(&[fresh]).unwrap();
            let mut req = auto_request(dir.path(), kits.clone(), templates::Choice::Default);
            // As `Config::load` reads a file without the key, or with it empty.
            let toml = match raw {
                None => "kits = [\"sbxw:codemap\"]\nnetwork_allow = []\n".to_string(),
                Some(v) => format!("kits = [\"sbxw:codemap\"]\nnetwork_allow = []\ntemplate = \"{v}\"\n"),
            };
            req.config = Config::parse(&toml).unwrap();
            app.provision(req, None).await.unwrap();
            let log = fake.log();
            let create = log.iter().find(|c| c.starts_with("create claude")).unwrap();
            assert_eq!(create.contains("--template sbxw-auto:fresh"), auto, "{raw:?}: {create}");
            assert_eq!(log.iter().any(|c| c.starts_with("template ls")), auto, "{raw:?}: {log:?}");
        }
    }

    /// An sbx like [`auto_sbx`] whose creations from a template print what
    /// sbx 0.54 prints, and that notes whether a warm sandbox was hidden
    /// from the list when it was created (`app` filled in once built).
    fn warm_sbx(app: Arc<std::sync::Mutex<Option<Arc<App>>>>, hidden: Arc<std::sync::Mutex<Vec<bool>>>, fail_warm: bool) -> impl Fn(&[String]) -> Output + Send + Sync + 'static {
        let inner = auto_sbx(0);
        move |a: &[String]| {
            if a.first().map(String::as_str) == Some("create") && a[4].starts_with("sbxw-warm-") {
                let app = app.lock().unwrap().clone().unwrap();
                hidden.lock().unwrap().push(app.scratches.lock().unwrap().iter().any(|s| s.name.as_str() == a[4]));
                if fail_warm {
                    return Output::fail(1, "no room");
                }
                inner(a);
                return Output::ok("assembled kit image ready\n");
            }
            inner(a)
        }
    }

    fn fresh_record(app: &App, kits: &[String]) -> templates::Record {
        let content = crate::bundled::fingerprint(&app.store.paths, kits).unwrap();
        let (sbx, sbxw) = app.template_versions();
        templates::Record { tag: templates::auto_tag(kits, sbxw, &sbx), sbx, sbxw: sbxw.into(), kits: kits.to_vec(), created_at: 1, content, used_at: 0 }
    }

    #[tokio::test]
    async fn the_kit_image_is_warmed_after_a_save_hidden_and_once() {
        let slot = Arc::new(std::sync::Mutex::new(None));
        let hidden = Arc::new(std::sync::Mutex::new(vec![]));
        let (dir, app, fake) = app_with(warm_sbx(slot.clone(), hidden.clone(), false));
        *slot.lock().unwrap() = Some(app.clone());
        let kits = vec!["sbxw:codemap".to_string()];
        let applied = kits::with_base(&kits);
        let warmer = templates::warmer_name(&applied);
        // No template yet: the creation goes without, the builder saves one,
        // then the daemon warms sbx's image of it.
        app.provision(auto_request(dir.path(), kits.clone(), templates::Choice::Default), None).await.unwrap();
        let t = app.timelines().remove(0);
        assert!(t.summary.ends_with("No template: none existed yet for these kits; one is being built in the background"), "{}", t.summary);
        assert!(eventually(|| fake.log().iter().any(|c| c.starts_with("rm") && c.contains(&warmer))).await, "{:?}", fake.log());
        let tag = app.store.templates()[0].tag.clone();
        let log = fake.log();
        let warm: Vec<&String> = log.iter().filter(|c| c.starts_with("create") && c.contains(&warmer)).collect();
        assert_eq!(warm.len(), 1, "{log:?}");
        assert!(warm[0].contains(&format!("--template {tag}")) && warm[0].contains("--kit"), "{}", warm[0]);
        assert!(!log.iter().any(|c| c.starts_with("run -d") && c.contains(&warmer)), "created, never started");
        assert_eq!(*hidden.lock().unwrap(), [true], "out of the sandbox list while it lives");
        assert!(eventually(|| app.scratches.lock().unwrap().is_empty()).await);
        let key = format!("local/{tag}");
        assert_eq!(app.warmed().get(&key), Some(&app.warm_key(&bundled::resolve(&app.store.paths, &applied).unwrap())));

        // Already warmed for these kits and this sbx: the start does nothing.
        app.warm_templates_at_start();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("create") && c.contains(&warmer)).count(), 1);

        // The kits' files changed since (as after an sbxw update): warmed
        // again at the start, once however often it is asked.
        let mut all = app.warmed();
        all.insert(key.clone(), "0000@0.51.0".into());
        std::fs::write(app.warm_file(), serde_json::to_vec(&all).unwrap()).unwrap();
        app.warm_templates_at_start();
        app.warm_templates_at_start();
        assert!(eventually(|| fake.log().iter().filter(|c| c.starts_with("rm") && c.contains(&warmer)).count() == 2).await, "{:?}", fake.log());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("create") && c.contains(&warmer)).count(), 2, "{:?}", fake.log());
    }

    #[tokio::test]
    async fn no_warm_runs_beside_a_creation_from_the_template_and_a_failed_one_is_not_repeated() {
        let slot = Arc::new(std::sync::Mutex::new(None));
        let hidden = Arc::new(std::sync::Mutex::new(vec![]));
        let (_dir, app, fake) = app_with(warm_sbx(slot.clone(), hidden.clone(), true));
        *slot.lock().unwrap() = Some(app.clone());
        let applied = kits::with_base(&["sbxw:codemap".to_string()]);
        let rec = fresh_record(&app, &applied);
        app.store.set_templates(std::slice::from_ref(&rec)).unwrap();
        let warmer = templates::warmer_name(&applied);
        let warms = || fake.log().iter().filter(|c| c.starts_with("create") && c.contains(&warmer)).count();
        let key = format!("local/{}", rec.tag);

        app.warming.lock().unwrap().creating.insert(key.clone(), 1);
        app.warm_templates_at_start();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(warms(), 0, "a person's creation from it warms it");

        app.warming.lock().unwrap().creating.clear();
        app.warm_templates_at_start();
        assert!(eventually(|| warms() == 1).await);
        assert!(eventually(|| app.warming.lock().unwrap().queues.is_empty()).await);
        app.warm_templates_at_start();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(warms(), 1, "a failure is not tried again for the same kits and sbx");
        assert!(app.warmed().get(&key).is_none());
    }

    #[tokio::test]
    async fn a_creation_from_the_template_counts_as_its_warm() {
        let (dir, app, fake) = app_with(auto_sbx(0));
        let kits = vec!["sbxw:codemap".to_string()];
        let applied = kits::with_base(&kits);
        let mut rec = fresh_record(&app, &applied);
        rec.tag = "sbxw-auto:fresh".into();
        app.store.set_templates(std::slice::from_ref(&rec)).unwrap();
        app.provision(auto_request(dir.path(), kits, templates::Choice::Default), None).await.unwrap();
        assert!(fake.log().iter().any(|c| c.starts_with("create") && c.contains("--template sbxw-auto:fresh")));
        assert!(app.warmed().contains_key("local/sbxw-auto:fresh"));
        assert!(app.warming.lock().unwrap().creating.is_empty(), "no longer counted once over");
        // Asked beside `sbx ls`, before it: one listing, not two.
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("template ls")).count(), 1, "{:?}", fake.log());
        app.warm_templates_at_start();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!fake.log().iter().any(|c| c.contains("sbxw-warm-")), "{:?}", fake.log());
    }

    #[tokio::test]
    async fn a_kit_that_needs_a_recreate_is_refused_once_not_at_every_bring_up() {
        let (dir, app, fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "running")]),
            Some("kit") => Output::fail(1, "kit declares credentials: recreate the sandbox to apply it"),
            _ => sbx_answer(a),
        });
        let ws = dir.path().join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let kit = dir.path().join("kit");
        std::fs::create_dir_all(&kit).unwrap();
        let spec = "# syntax=docker/sandbox-kit:3\nschemaVersion: \"3\"\nkind: mixin\n";
        std::fs::write(kit.join("spec.yaml"), spec).unwrap();
        let myapp = SandboxRef::parse("myapp").unwrap();
        app.store.update(&myapp, |r| r.workspace = Some(ws.clone())).unwrap();
        let req = || {
            let mut r = auto_request(dir.path(), vec![kit.to_string_lossy().into_owned()], Default::default());
            r.config.template = String::new();
            r
        };
        let adds = || fake.log().iter().filter(|c| c.starts_with("kit add")).count();
        // This sbx (0.51 in tests) is older than 0.56: `kit add` is not said to be going away.
        let (sink, details) = details_sink();
        let w = app.provision(req(), Some(sink)).await.unwrap();
        assert!(w.iter().any(|w| w.contains("cannot apply kit")), "{w:?}");
        assert_eq!(adds(), 1);
        assert!(details().iter().any(|d| d.starts_with("applying kit")) && !details().contains(&KIT_ADD_RETIRING.to_string()), "{:?}", details());
        // The row names the kit as pending, from the record this bring-up left.
        let pending = |items: Vec<crate::svc::sandboxes::SandboxItem>| items.into_iter().find(|i| i.name == "myapp").unwrap().kits_pending;
        assert_eq!(pending(app.sandboxes().await), [kit.to_string_lossy().into_owned()]);
        let w = app.provision(req(), None).await.unwrap();
        assert!(w.iter().any(|w| w.contains("still waits for 'myapp' to be recreated")), "still said: {w:?}");
        assert_eq!(adds(), 1, "sbx is not asked the same question again");
        // An edited kit is another question.
        std::fs::write(kit.join("spec.yaml"), format!("{spec}description: changed\n")).unwrap();
        app.provision(req(), None).await.unwrap();
        assert_eq!(adds(), 2);
        assert_eq!(app.store.get(&myapp).kits_refused.len(), 1, "one refusal per kit, the current one");
    }

    /// A sink that keeps the run's info lines, as a screen is sent them.
    fn details_sink() -> (Sink, impl Fn() -> Vec<String>) {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let sink: Sink = Arc::new(move |p| {
            if let Progress::Detail { text } = p {
                s2.lock().unwrap().push(text);
            }
        });
        (sink, move || seen.lock().unwrap().clone())
    }

    /// sbx 0.56 deprecates `sbx kit add`: on 0.56 and newer a run that adds
    /// kits to an existing sandbox says so once, as an info line, and adds
    /// them as before; a run that adds none says nothing.
    #[tokio::test]
    async fn kit_add_is_said_to_be_going_away_once_on_sbx_0_56_and_newer() {
        for (version, said) in [("0.55.2", 0), ("0.56.0", 1), ("sbx version v0.57.1", 1)] {
            let dir = tempfile::tempdir().unwrap();
            let fake = sbxw_sbx::runner::Fake::new(|a: &[String]| match a.first().map(String::as_str) {
                Some("ls") => crate::testing::ls(&[("myapp", "running")]),
                Some("inspect") => Output::ok(r#"{"name":"myapp","kits":[],"created_version":"v0.51.0"}"#),
                _ => sbx_answer(a),
            });
            let app = crate::app::AppBuilder {
                paths: crate::store::Paths::under(dir.path()),
                cfg: Config::default(),
                sbx: sbxw_sbx::Sbx::new(fake.clone()),
                hosts: crate::hostsys::for_tests(&dir.path().join("hosts")),
                use_api_key: true,
                sbx_version: Some(version.into()),
            }
            .build();
            let mut req = kit_bring_up(dir.path(), &app);
            req.config.kits.push("sbxw:codemap".into());
            let (sink, details) = details_sink();
            app.provision(req, Some(sink)).await.unwrap();
            let adds = fake.log().iter().filter(|c| c.starts_with("kit add myapp")).count();
            assert_eq!(adds, 2, "{version}: both kits are still added: {:?}", fake.log());
            let lines = details();
            assert_eq!(lines.iter().filter(|d| **d == KIT_ADD_RETIRING).count(), said, "{version}: {lines:?}");
            if said == 1 {
                let at = |f: &dyn Fn(&String) -> bool| lines.iter().position(f).unwrap();
                assert!(at(&|d| d == KIT_ADD_RETIRING) < at(&|d| d.starts_with("applying kit")), "{version}: said before the first add: {lines:?}");
            }
            // Both kits are recorded now: the next run adds none and says nothing.
            let (sink, details) = details_sink();
            app.provision(kit_bring_up(dir.path(), &app), Some(sink)).await.unwrap();
            assert!(!details().contains(&KIT_ADD_RETIRING.to_string()), "{version}: no `kit add`, nothing said: {:?}", details());
        }
        assert!(KIT_ADD_RETIRING.chars().count() <= 160 && VOLUMES_OUTLIVE.chars().count() <= 160, "a detail line is cut at 160");
    }

    #[test]
    fn a_host_port_someone_listens_on_is_found_before_the_create() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = format!("127.0.0.1:{}:4200", held.local_addr().unwrap().port());
        let free = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("127.0.0.1:{}:8000", l.local_addr().unwrap().port())
        };
        // An address this machine does not have is not "in use".
        let elsewhere = "203.0.113.7:4300:4300".to_string();
        assert_eq!(busy_host_ports(&[taken.clone(), free, elsewhere, "nonsense".into()]), [taken]);
    }

    #[tokio::test]
    async fn a_template_gone_from_sbx_is_forgotten_not_pulled() {
        let (dir, app, fake) = app_with(auto_sbx(0));
        let kits = vec!["sbxw:codemap".to_string()];
        let applied = kits::with_base(&kits);
        let content = crate::bundled::fingerprint(&app.store.paths, &applied).unwrap();
        let gone = templates::Record { tag: "sbxw-auto:gone".into(), sbx: "0.51.0".into(), sbxw: env!("CARGO_PKG_VERSION").into(), kits: applied, created_at: 1, content, used_at: 0 };
        app.store.set_templates(&[gone]).unwrap();
        let w = app.provision(auto_request(dir.path(), kits, templates::Choice::Default), None).await.unwrap();
        assert!(w.iter().any(|w| w.contains("sbxw-auto:gone is no longer in sbx")), "{w:?}");
        assert!(fake.log().iter().any(|c| c.starts_with("create") && !c.contains("--template")), "created from sbx's image");
        assert!(app.store.templates().is_empty(), "the record is dropped");
    }

    #[tokio::test]
    async fn an_existing_sandbox_brought_up_from_another_directory_is_refused_and_keeps_its_record() {
        let (dir, app, fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "running")]),
            _ => sbx_answer(a),
        });
        let (own, other) = (dir.path().join("test"), dir.path().join("sbxw"));
        for d in [&own, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        let myapp = SandboxRef::parse("myapp").unwrap();
        app.store.update(&myapp, |r| r.workspace = Some(own.clone())).unwrap();
        let req = |ws: &std::path::Path| BringUp {
            name: myapp.clone(),
            workspace: ws.to_path_buf(),
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config { kits: vec![], ..Config::default() },
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        };
        let e = format!("{:#}", app.provision(req(&other), None).await.unwrap_err());
        assert!(e.contains("was created on") && e.contains(&own.display().to_string()), "{e}");
        assert_eq!(app.store.workspace(&myapp), Some(own.clone()), "the record is left as it was");
        assert!(fake.log().iter().all(|c| !c.starts_with("kit add") && !c.starts_with("create")), "{:?}", fake.log());
        // From its own directory, written another way, it goes ahead.
        let same = own.join("..").join("test");
        let ok = app.provision(req(&same), None).await;
        assert!(ok.as_ref().err().is_none_or(|e| !format!("{e:#}").contains("was created on")), "{ok:?}");
    }

    /// `sbxw up` with a file that mounts a host folder: refused with the line,
    /// accepted with exactly that line, then not asked again. A different
    /// line approves nothing; removing the mount asks nothing.
    #[tokio::test]
    async fn a_new_mount_needs_the_persons_yes_once() {
        let (dir, app, fake) = app_with(crate::testing::sbx_answer_booting());
        let ws = dir.path().join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let file = ws.join("sbxw.toml");
        let write = |body: &str| std::fs::write(&file, body).unwrap();
        let req = |approved: Vec<String>| BringUp {
            name: SandboxRef::parse("myapp").unwrap(),
            workspace: ws.clone(),
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config::load(&file, &ws).unwrap(),
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Check(approved),
            agent: None,
            standing_api_key: false,
        };
        write("workspaces = [\"/Users/me/data\"]\n");
        let line = "mount (read-write): /Users/me/data".to_string();
        let e = app.provision(req(vec![]), None).await.unwrap_err();
        let n = crate::store::needs_approval(&e).unwrap();
        assert_eq!((n.config.as_str(), n.grants.clone()), (crate::store::grant_key(&file).as_str(), vec![line.clone()]));
        assert!(!fake.log().iter().any(|c| c.starts_with("create")), "nothing ran before the yes");
        let e = app.provision(req(vec!["mount (read-write): /Users/me/other".into()]), None).await.unwrap_err();
        assert!(crate::store::needs_approval(&e).is_some());
        app.provision(req(vec![line.clone()]), None).await.unwrap();
        app.provision(req(vec![]), None).await.unwrap();
        // An edit after the yes is a new line, asked about.
        write("workspaces = [\"/Users/me/data\", \"/Users/me/.ssh\"]\n");
        let e = app.provision(req(vec![]), None).await.unwrap_err();
        assert_eq!(crate::store::needs_approval(&e).unwrap().grants, ["mount (read-write): /Users/me/.ssh"]);
        write("");
        app.provision(req(vec![]), None).await.unwrap();
        assert!(!app.store.paths.approved_grants().starts_with(&ws), "approvals live outside the workspace");
        // Another agent named by the file is a grant too, and the file's
        // agent is not read before it: sbx is not asked a thing.
        write("agent = \"codex\"\n");
        let line = "agent: Codex (this project's code and prompts go to OpenAI)".to_string();
        let asked = fake.log().len();
        let e = app.provision(req(vec![]), None).await.unwrap_err();
        assert_eq!(crate::store::needs_approval(&e).unwrap().grants, [line.clone()]);
        // (The daemon's own template build may still run beside this test:
        // only what names this sandbox, or reads sbx's version, counts.)
        assert!(fake.log()[asked..].iter().all(|c| !c.contains("myapp") && c != "--version"), "refused before sbx is asked about it: {:?}", &fake.log()[asked..]);
        // The person's own pick stands in for the file's agent: an explicit
        // Claude Code over a file that says Codex asks nothing.
        let w = app.provision(BringUp { agent: Some(AgentKind::Claude), ..req(vec![]) }, None).await.unwrap();
        assert!(w.iter().all(|w| !w.contains("the agent is fixed")), "it runs what was picked: {w:?}");
        // With the grant the file's agent is used: this sandbox exists and
        // runs Claude Code, so it is reused as it is, and said.
        let w = app.provision(req(vec![line]), None).await.unwrap();
        assert!(w.iter().any(|w| w.contains("'myapp' runs Claude Code, not Codex: the agent is fixed when a sandbox is created, so it is reused as it is")), "{w:?}");
        assert!(fake.log().iter().all(|c| !(c.starts_with("rm") && c.ends_with(" myapp"))), "never removed");
        assert_eq!(app.store.get(SandboxRef::parse("myapp").unwrap()).agent, AgentKind::Claude, "never switched");
    }

    /// A strict carve of the workspace: sbx gets a stub as its workspace and
    /// the other folders by name, the agent starts in the real folder, a
    /// changed file is a recreate, and dropping the carve asks first.
    #[tokio::test]
    async fn a_strict_carve_splits_the_workspace() {
        let made = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = made.clone();
        let _ = &made;
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("create") => {
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
                sbx_answer(a)
            }
            Some("ls") if seen.load(std::sync::atomic::Ordering::SeqCst) => crate::testing::ls(&[("myapp", "running")]),
            Some("inspect") => Output::ok(r#"{"name":"myapp","kits":[],"created_version":"v0.51.0"}"#),
            _ => sbx_answer(a),
        });
        let ws = std::fs::canonicalize(dir.path()).unwrap().join("myapp");
        for d in ["a", "secret"] {
            std::fs::create_dir_all(ws.join(d)).unwrap();
        }
        std::fs::write(ws.join("README"), "x").unwrap();
        let file = ws.join("sbxw.toml");
        let write = |body: &str| std::fs::write(&file, body).unwrap();
        let req = |approved: Vec<String>| BringUp {
            name: SandboxRef::parse("myapp").unwrap(),
            workspace: ws.clone(),
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config::load(&file, &ws).unwrap(),
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Check(approved),
            agent: None,
            standing_api_key: false,
        };
        write("workdir = \"web\"\n[[carve]]\npath = \"secret\"\naccess = \"none\"\n");
        let warnings = app.provision(req(vec![]), None).await.unwrap();
        assert!(warnings.iter().any(|w| w.contains("2 files")), "{warnings:?}");
        let create = fake.log().into_iter().find(|c| c.starts_with("create")).expect("created");
        let stub = app.store.paths.carve().join("myapp").join("stub");
        assert!(create.starts_with(&format!("create claude {} ", stub.display())), "{create}");
        assert!(create.contains(&ws.join("a").display().to_string()), "{create}");
        assert!(!create.contains("secret"), "the carved folder never reaches sbx: {create}");
        assert!(stub.is_dir());
        let rec = app.store.get(SandboxRef::parse("myapp").unwrap());
        assert_eq!(rec.attach_workdir("web"), format!("{}/web", ws.display()));
        // Changing the file's carves does not change the sandbox, and says so.
        write("workdir = \"web\"\n[[carve]]\npath = \"secret\"\naccess = \"none\"\n[[carve]]\npath = \"a\"\naccess = \"ro\"\n");
        let w = app.provision(req(vec![]), None).await.unwrap();
        assert!(w.iter().any(|w| w.contains("carves apply when a sandbox is created")), "{w:?}");
        // Dropping the carve gives access back: the person is asked.
        write("workdir = \"web\"\n");
        let e = app.provision(req(vec![]), None).await.unwrap_err();
        let lines = crate::store::needs_approval(&e).unwrap().grants.clone();
        assert_eq!(lines, [format!("access restored: {}/a (was: read-only, strict)", ws.display()), format!("access restored: {}/secret (was: no access, strict)", ws.display())]);
        app.provision(req(lines), None).await.unwrap();
    }

    #[tokio::test]
    async fn a_kit_waiting_for_approval_is_asked_once_and_left_to_the_pane() {
        // What `sbx inspect` lists, changed as the person approves a kit.
        let listed: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let seen = listed.clone();
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "running")]),
            Some("kit") => Output::fail(1, "warning: this change requests permissions beyond what this sandbox was granted\n  + network.runtime.allow: dl.k8s.io\n\n  error: stdin is not a terminal; run this command in a terminal to answer the prompt"),
            Some("inspect") => Output::ok(&serde_json::json!({"name": "myapp", "kits": *seen.lock().unwrap(), "created_version": "v0.51.0"}).to_string()),
            _ => sbx_answer(a),
        });
        let ws = dir.path().join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let local = dir.path().join("kit");
        std::fs::create_dir_all(&local).unwrap();
        let spec = "# syntax=docker/sandbox-kit:3\nschemaVersion: \"3\"\nkind: mixin\n";
        std::fs::write(local.join("spec.yaml"), spec).unwrap();
        let local = local.to_string_lossy().into_owned();
        let myapp = SandboxRef::parse("myapp").unwrap();
        app.store.update(&myapp, |r| r.workspace = Some(ws.clone())).unwrap();
        let req = || BringUp {
            name: myapp.clone(),
            workspace: ws.clone(),
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config { kits: vec!["sbxw:k8s-tools".into(), local.clone()], network_allow: vec![], network_deny: vec![], ..Config::default() },
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        };
        let adds = || fake.log().iter().filter(|c| c.starts_with("kit add myapp")).cloned().collect::<Vec<_>>();
        let waiting = || app.kit_approvals.lock().unwrap().get(&myapp).cloned().unwrap_or_default();
        let kits_step = || app.timelines()[0].steps.iter().map(|s| s.name.clone()).find(|n| n.starts_with("kits_")).unwrap();
        let hints = |w: &[String]| w.iter().filter(|w| w.contains("press ✓ on 'myapp'")).count();

        // First bring-up: sbx is asked for each kit, both are remembered.
        let w = app.provision(req(), None).await.unwrap();
        assert_eq!(hints(&w), 2, "first: {w:?}");
        assert!(w.iter().any(|w| w.contains("stdin is not a terminal")), "first: sbx's words are shown: {w:?}");
        assert_eq!(adds().len(), 2, "first: one `kit add` per kit");
        let first = waiting();
        assert_eq!(first.len(), 2, "first: both offered to the pane");
        assert!(first[0].ends_with("/kits/k8s-tools"), "{first:?}");
        assert_eq!(app.sandboxes().await.iter().find(|s| s.name == "myapp").unwrap().kits_waiting, 2);
        assert_eq!(app.store.get(&myapp).kits_awaiting.len(), 2, "first: remembered in the record");
        assert_eq!(kits_step(), step::KITS_ADD, "first: a `kit add` ran");

        // Second bring-up, as after a daemon restart (the pane's list is in
        // memory): no `kit add`, the same hint, the pane offered again.
        app.kit_approvals.lock().unwrap().clear();
        let w = app.provision(req(), None).await.unwrap();
        assert_eq!(adds().len(), 2, "second: sbx is not asked again: {:?}", fake.log());
        assert_eq!(hints(&w), 2, "second: the same hint: {w:?}");
        assert!(!w.iter().any(|w| w.contains("stdin is not a terminal")), "second: no sbx output, none was asked: {w:?}");
        assert_eq!(waiting(), first, "second: the pane is offered the same kits");
        assert_eq!(kits_step(), step::KITS_CHECK, "second: the timing line names no kits add");

        // An edited kit is another question; the other one is not asked.
        std::fs::write(dir.path().join("kit/spec.yaml"), format!("{spec}description: changed\n")).unwrap();
        app.provision(req(), None).await.unwrap();
        let a = adds();
        assert_eq!(a.len(), 3, "edited kit: asked again, alone: {a:?}");
        assert!(a[2].contains(&local), "edited kit: {a:?}");
        assert_eq!(app.store.get(&myapp).kits_awaiting.len(), 2, "edited kit: one entry per kit, the current one");

        // Another sbx is another question for every kit.
        app.store
            .update(&myapp, |r| r.kits_awaiting.iter_mut().for_each(|e| *e = e.replacen('@', "@v0.0.1-older ", 1)))
            .unwrap();
        app.provision(req(), None).await.unwrap();
        assert_eq!(adds().len(), 5, "another sbx: both asked again");

        // The person approved the local kit in the pane: sbx lists it, it is
        // recorded as applied and no longer remembered as waiting.
        listed.lock().unwrap().push(local.clone());
        let w = app.provision(req(), None).await.unwrap();
        assert_eq!(adds().len(), 5, "approved: nothing asked, the other still waits: {:?}", fake.log());
        assert_eq!(hints(&w), 1, "approved: one kit still waits: {w:?}");
        let rec = app.store.get(&myapp);
        assert!(rec.kits.contains(&local), "approved: recorded as applied: {:?}", rec.kits);
        assert_eq!(rec.kits_awaiting.len(), 1, "approved: forgotten as waiting");
        assert!(!rec.kits_awaiting[0].ends_with(&local), "{:?}", rec.kits_awaiting);

        // A kit dropped from the config is forgotten.
        let mut r = req();
        r.config.kits.truncate(0);
        r.config.kits.push(local.clone());
        app.provision(r, None).await.unwrap();
        assert!(app.store.get(&myapp).kits_awaiting.is_empty(), "dropped kit: forgotten");
    }

    fn kit_bring_up(dir: &std::path::Path, app: &Arc<App>) -> BringUp {
        let ws = dir.join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let myapp = SandboxRef::parse("myapp").unwrap();
        app.store.update(&myapp, |r| r.workspace = Some(ws.clone())).unwrap();
        BringUp {
            name: myapp,
            workspace: ws,
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config { kits: vec!["sbxw:k8s-tools".into()], network_allow: vec![], network_deny: vec![], ..Config::default() },
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        }
    }

    fn denied_events(seen: &std::sync::Mutex<Vec<Progress>>) -> Vec<Progress> {
        seen.lock().unwrap().iter().filter(|p| matches!(p, Progress::Denied { .. })).cloned().collect()
    }

    #[tokio::test]
    async fn a_kit_install_sbx_refused_hosts_for_says_which_before_the_warning() {
        let (dir, app, _fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "running")]),
            Some("kit") => Output::fail(1, "installing kit\nnetwork: connection to registry.npmjs.org:443 denied by policy\nerror: kit install failed"),
            Some("inspect") => Output::ok(r#"{"name":"myapp","kits":[],"created_version":"v0.51.0"}"#),
            _ => sbx_answer(a),
        });
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Progress>::new()));
        let s2 = seen.clone();
        let sink: Sink = Arc::new(move |p| s2.lock().unwrap().push(p));
        let w = app.provision(kit_bring_up(dir.path(), &app), Some(sink)).await.unwrap();
        assert!(w.iter().any(|w| w.contains("failed to apply")), "{w:?}");
        let denied = denied_events(&seen);
        assert_eq!(denied.len(), 1, "{denied:?}");
        let Progress::Denied { step, kit, hosts, source, exists, allow_scope, message } = &denied[0] else { unreachable!() };
        assert_eq!((step.as_str(), source.as_str(), *exists, allow_scope.as_str()), ("kits", "sbx", true, "sandbox"));
        assert_eq!(hosts, &["registry.npmjs.org".to_string()]);
        assert!(kit.as_deref().is_some_and(|k| k.ends_with("k8s-tools")), "{kit:?}");
        assert!(message.contains("kit install failed"), "{message}");
        // Before the warning that reports the same failure.
        let all = seen.lock().unwrap().clone();
        let at = |f: &dyn Fn(&Progress) -> bool| all.iter().position(f).unwrap();
        assert!(at(&|p| matches!(p, Progress::Denied { .. })) < at(&|p| matches!(p, Progress::Warning { text } if text.contains("failed to apply"))));
    }

    #[tokio::test]
    async fn a_kit_failure_naming_no_host_falls_back_to_the_policy_log_or_says_nothing() {
        // The log's row is "now" or later: blocked during the step.
        let (dir, app, _fake) = app_with(|a: &[String]| match (a.first().map(String::as_str), a.get(1).map(String::as_str)) {
            (Some("ls"), _) => crate::testing::ls(&[("myapp", "running")]),
            (Some("kit"), _) => Output::fail(1, "error: kit install failed"),
            (Some("inspect"), _) => Output::ok(r#"{"name":"myapp","kits":[],"created_version":"v0.51.0"}"#),
            (Some("policy"), Some("log")) => Output::ok(r#"{"allowed":[],"blocked":[
                {"host":"old.example.com:443","rule":"default-deny-all","reason":"no matching allow rule","count":1,"last_seen":"2001-01-01T00:00:00Z"},
                {"host":"dl.k8s.io:443","rule":"default-deny-all","reason":"no matching allow rule","count":2,"last_seen":"2999-01-01T00:00:00Z"}]}"#),
            _ => sbx_answer(a),
        });
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Progress>::new()));
        let s2 = seen.clone();
        let sink: Sink = Arc::new(move |p| s2.lock().unwrap().push(p));
        app.provision(kit_bring_up(dir.path(), &app), Some(sink)).await.unwrap();
        let denied = denied_events(&seen);
        let [Progress::Denied { hosts, source, .. }] = denied.as_slice() else { panic!("{denied:?}") };
        assert_eq!(source, "policy_log");
        assert_eq!(hosts, &["dl.k8s.io".to_string()], "only what was blocked since the step began");
        let (dir, app, _fake) = app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("ls") => crate::testing::ls(&[("myapp", "running")]),
            Some("kit") => Output::fail(1, "error: kit install failed"),
            _ => sbx_answer(a),
        });
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Progress>::new()));
        let s2 = seen.clone();
        let sink: Sink = Arc::new(move |p| s2.lock().unwrap().push(p));
        app.provision(kit_bring_up(dir.path(), &app), Some(sink)).await.unwrap();
        assert!(denied_events(&seen).is_empty());
    }

    #[test]
    fn utc_rfc3339_is_the_form_sbx_writes_last_seen_in() {
        assert_eq!(utc_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_rfc3339(1_795_424_700), "2026-11-23T09:05:00Z");
        assert_eq!(utc_rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert!(denied_event("kits", None, vec![], "sbx", true, String::new()).is_none());
        // A sandbox that is not there cannot scope a rule: the allow is every sandbox's, and says so.
        let Some(Progress::Denied { allow_scope, .. }) = denied_event("create", None, vec!["a.example.com".into()], "sbx", false, String::new()) else { panic!() };
        assert_eq!(allow_scope, "global");
    }

    #[tokio::test]
    async fn a_v2_local_kit_stops_the_bring_up_before_create() {
        let (dir, app, fake) = app_with(sbx_answer);
        let ws = dir.path().join("myapp");
        let (good, old) = (dir.path().join("good"), dir.path().join("old"));
        for d in [&ws, &good, &old] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(good.join("spec.yaml"), "# syntax=docker/sandbox-kit:3\nschemaVersion: \"3\"\nkind: mixin\n").unwrap();
        std::fs::write(old.join("spec.yaml"), "schemaVersion: \"2\"\nkind: mixin\nname: old\n").unwrap();
        let kits = vec![good.to_string_lossy().into_owned(), old.to_string_lossy().into_owned(), "sbxw:codemap".into(), "docker.io/o/k:1".into()];
        let req = BringUp {
            name: SandboxRef::parse("myapp").unwrap(),
            workspace: ws,
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config { kits, ..Config::default() },
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        };
        let e = format!("{:#}", app.provision(req, None).await.unwrap_err());
        assert!(e.contains(&format!("{}: kit spec v2", old.display())), "{e}");
        assert!(!e.contains(&good.display().to_string()), "the v3 kit is not named: {e}");
        assert!(fake.log().iter().all(|c| !c.starts_with("create") && !c.starts_with("kit")), "nothing created: {:?}", fake.log());
    }

    #[tokio::test]
    async fn a_fresh_bring_up_creates_with_kits_ports_and_the_agent_port_rule() {
        let created = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c = created.clone();
        let (dir, app, fake) = app_with(move |a: &[String]| {
            let joined = a.join(" ");
            match a.first().map(String::as_str) {
                Some("ls") if c.load(std::sync::atomic::Ordering::SeqCst) => {
                    crate::testing::ls(&[("myapp", "running")])
                }
                Some("ls") => crate::testing::ls(&[]),
                Some("create") => {
                    c.store(true, std::sync::atomic::Ordering::SeqCst);
                    Output::ok("pulling image\n")
                }
                Some("exec") if joined.contains("node -") => Output::ok("SBXW-TOOLING []\n"),
                _ => sbx_answer(a),
            }
        });
        let ws = dir.path().join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let cfg = Config { kits: vec!["/kits/codemap".into()], ..with_port() };
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let sink: Sink = Arc::new(move |p| s2.lock().unwrap().push(serde_json::to_string(&p).unwrap()));
        let warnings = app
            .provision(
                BringUp {
                    name: SandboxRef::parse("myapp").unwrap(),
                    workspace: ws.clone(),
                    ro: vec![],
                    rw: vec![],
                    carve: vec![],
                    config: cfg,
                    extra_ports: vec![],
                    chat: false,
                    api_key: None,
                    template: Default::default(),
                    remote_control: false,
                    chrome: false,
                    git: None,
                    consent: Consent::Checked(vec![]),
                    agent: None,
                    standing_api_key: false,
                },
                Some(sink),
            )
            .await
            .unwrap();
        assert!(warnings.iter().all(|w| !w.contains("tooling")), "{warnings:?}");
        let log = fake.log();
        let create = log.iter().find(|c| c.starts_with("create")).unwrap();
        assert!(create.contains("--kit /kits/codemap") && !create.contains("-oauth"), "sbx signs Claude in itself: {create}");
        // Claude Code, named to sbx as before there was a choice.
        assert!(create.starts_with(&format!("create claude {} --name myapp ", ws.display())), "{create}");
        // `4200:4200`, with or without a host IP in front.
        assert!(create.contains("4200:4200 ") || create.ends_with("4200:4200"), "{create}");
        assert!(create.contains("-e ANTHROPIC_DEFAULT_MODEL=claude-sonnet-5-5"));
        let allow = log.iter().find(|c| c.starts_with("policy allow")).unwrap();
        assert!(allow.contains("localhost:7682") && !allow.contains("localhost:7681"), "{allow}");
        assert!(ws.join(".sbxw-artifacts/README.md").exists());
        let rec = app.store.get(sbxw_core::SandboxRef::parse("myapp").unwrap());
        assert!(rec.token.is_some() && rec.workspace.as_deref() == Some(ws.as_path()));
        // What later attaches run with, as the bring-up was given it.
        let snap = rec.config_snapshot.as_deref().expect("a snapshot of the config");
        assert_eq!(snap.kits, vec!["/kits/codemap".to_string()]);
        assert_eq!(snap.ports, with_port().ports);
        let events = seen.lock().unwrap().join("\n");
        assert!(events.contains("\"kind\":\"plan\"") && events.contains("pulling image") && events.contains("\"kind\":\"done\""));
        // The token went into the sandbox on stdin, never on a command line.
        let token = rec.token.unwrap();
        assert!(log.iter().all(|c| !c.contains(&token)));
        assert!(fake.stdins.lock().unwrap().iter().any(|s| String::from_utf8_lossy(s).contains(&token)));
        // The tooling of a Claude Code sandbox is the batch it always was,
        // byte for byte: the chain below is the one the bring-up ran before
        // a sandbox could run another agent.
        let name = SandboxRef::parse("myapp").unwrap();
        let port = app.agent_port_for(&name).await.unwrap();
        let as_before = Tooling::new()
            .agent_token(&token)
            .trust_workspace(&ws.to_string_lossy())
            .artifact_hook()
            .status_hooks(&port)
            .usage_statusline(&port)
            .relay(&port)
            .lead_command()
            .emphasis(app.emphasis_guidance(&name).as_deref())
            .firecrawl(false)
            .script();
        let scripts: Vec<String> = fake.stdins.lock().unwrap().iter().map(|s| String::from_utf8_lossy(s).into_owned()).filter(|s| s.contains(&token)).collect();
        assert_eq!(scripts, [as_before], "one tooling batch, unchanged");
        // And its record names no agent, as a record from before the field.
        let written = serde_json::to_string(&app.store.get(&name)).unwrap();
        assert!(!written.contains("\"agent\""), "{written}");
        assert_eq!((rec.agent, snap.agent), (AgentKind::Claude, AgentKind::Claude));
        // Jarvis's role and tools are Jarvis's alone.
        let stdins = fake.stdins.lock().unwrap();
        assert!(stdins.iter().all(|s| {
            let s = String::from_utf8_lossy(s);
            !s.contains(sbxw_core::tooling::JARVIS_DOC_BEGIN) && !s.contains(sbxw_core::tooling::CONFIG_MCP_NAME)
        }));
        assert_eq!(crate::svc::jarvis_sandbox::setup(&app.store.paths), Default::default(), "nothing recorded for Jarvis");
    }

    /// A bring-up as the create dialog or a Recreate sends it (its grants
    /// checked by the caller), on `ws`, with `agent` as the person's pick.
    fn agent_request(ws: &std::path::Path, name: &str, config: Config, agent: Option<AgentKind>) -> BringUp {
        BringUp {
            name: SandboxRef::parse(name).unwrap(),
            workspace: ws.to_path_buf(),
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config,
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent,
            standing_api_key: false,
        }
    }

    /// Rule (the Codex plan, S1): a sandbox is created with the agent the
    /// person picked, else the file's once its grant is approved, else
    /// Claude Code. For Codex: refused before any step on an sbx that was
    /// not checked with it; `sbx create codex`, otherwise the command of a
    /// Claude Code sandbox; the token and nothing of Claude Code's tooling;
    /// no template; each Claude-only thing asked for refused with its
    /// sentence before anything is created; the kind recorded, and used by
    /// Recreate and Duplicate; a sandbox that exists never switched.
    #[tokio::test]
    async fn a_codex_sandbox_is_created_with_its_agent_the_token_only_and_no_claude_only_feature() {
        let codex = || Some(AgentKind::Codex);
        let sb = |n: &str| SandboxRef::parse(n).unwrap();
        let quiet = |log: &[String]| log.iter().all(|c| ["create", "exec", "policy", "template", "kit", "secret", "settings", "run"].iter().all(|w| !c.starts_with(w)));
        let secret_reads = |log: &[String]| log.iter().filter(|c| c.starts_with("secret ls --format json")).count();

        // An sbx older than the one checked with Codex, or whose version
        // cannot be read: refused before any step, picked or from the file.
        for (version, said) in [(Some("0.54.9"), "this is sbx 0.54.9"), (None, "the version of this sbx could not be read")] {
            let (dir, app, fake) = app_with(crate::testing::agent_sbx(version, &[]));
            let ws = dir.path().join("w");
            std::fs::create_dir_all(&ws).unwrap();
            let from_file = Config { agent: AgentKind::Codex, ..Config::default() };
            for req in [agent_request(&ws, "cx", Config::default(), codex()), agent_request(&ws, "cx", from_file, None)] {
                let e = format!("{:#}", app.provision(req, None).await.unwrap_err());
                assert!(e.starts_with("a Codex sandbox needs sbx 0.55.0 or newer") && e.ends_with(said), "{e}");
            }
            assert!(quiet(&fake.log()), "{version:?}: nothing ran: {:?}", fake.log());
            assert!(!app.store.exists(sb("cx")) && !ws.join(".sbxw-artifacts").exists(), "{version:?}: nothing recorded or written");
            // Claude Code is not gated: created on the same sbx.
            app.provision(agent_request(&ws, "cl", Config::default(), None), None).await.unwrap();
            assert!(fake.log().iter().any(|c| c.starts_with("create claude ")), "{:?}", fake.log());
        }

        let (dir, app, fake) = app_with(crate::testing::agent_sbx(Some("0.55.0"), &[("theirs", "copilot")]));
        let ws = dir.path().join("w");
        std::fs::create_dir_all(&ws).unwrap();
        // No automatic template unless a case asks: none is built beside the test.
        let cfg = || Config { kits: vec!["/kits/codemap".into()], template: String::new(), ..with_port() };
        let creates = |name: &str| fake.log().into_iter().filter(|c| c.starts_with("create") && c.contains(&format!(" --name {name} "))).collect::<Vec<_>>();

        // What the request asks for itself and Codex does not have: refused
        // with the core's sentence, before anything is created or recorded.
        for (req, said) in [
            (BringUp { remote_control: true, ..agent_request(&ws, "cx", cfg(), codex()) }, "Remote Control is a Claude Code feature"),
            (BringUp { chrome: true, ..agent_request(&ws, "cx", cfg(), codex()) }, "Claude in Chrome is a Claude Code feature"),
            (BringUp { api_key: Some("sk-key".into()), ..agent_request(&ws, "cx", cfg(), codex()) }, "An API key given at creation is Anthropic's, for Claude Code: a Codex sandbox takes none"),
        ] {
            assert_eq!(format!("{:#}", app.provision(req, None).await.unwrap_err()), said);
        }
        assert!(quiet(&fake.log()) && !app.store.exists(sb("cx")), "{:?}", fake.log());

        // Created. The file's `chrome` and the daemon's standing API key are
        // Claude Code's: left out, each with its line, never refused.
        let req = BringUp { api_key: Some("sk-key".into()), standing_api_key: true, ..agent_request(&ws, "cx", Config { chrome: true, ..cfg() }, codex()) };
        let warnings = app.provision(req, None).await.unwrap();
        assert!(warnings.iter().any(|w| w == "Claude in Chrome is a Claude Code feature: 'cx' starts without --chrome"), "{warnings:?}");
        assert!(warnings.iter().all(|w| !w.contains("tooling") && !w.contains("token")), "{warnings:?}");
        let log = fake.log();
        // No secret is set: sbx's list of them is read, once, for the
        // sign-in warning below. The fake's list cannot be read: nothing said.
        assert!(log.iter().all(|c| (!c.starts_with("secret") || c.starts_with("secret ls")) && !c.starts_with("settings") && !c.starts_with("template")), "{log:?}");
        assert!(warnings.iter().all(|w| !w.contains("logged out")), "{warnings:?}");
        let rec = app.store.get(sb("cx"));
        assert_eq!((rec.agent, rec.chrome, rec.remote_control), (AgentKind::Codex, false, false));
        assert_eq!(rec.config_snapshot.as_deref().map(|c| c.agent), Some(AgentKind::Codex), "later attaches run with Codex's environment");
        // The tooling: the token and the program that reports its sessions
        // (the Codex plan, S3), two files of sbxw's own. No piece of Claude
        // Code's settings, hooks, status line, trust entry or commands, and
        // none that writes a file of Codex's.
        let token = rec.token.clone().unwrap();
        let port = app.agent_port_for(&sb("cx")).await.unwrap();
        let codex_batch = Tooling::new().agent_token(&token).codex_follow(&port);
        assert_eq!(codex_batch.names(), [tooling::piece::TOKEN, tooling::piece::CODEX_FOLLOW]);
        let scripts: Vec<String> = fake.stdins.lock().unwrap().iter().map(|s| String::from_utf8_lossy(s).into_owned()).collect();
        assert_eq!(scripts, [codex_batch.script()], "the token, the program and nothing else");
        // Then the program is started: one launcher call, after the batch.
        let launches = |log: &[String], name: &str| log.iter().filter(|c| c.starts_with(&format!("exec {name} -- sh -c ")) && c.contains(tooling::CODEX_FOLLOW_COMMAND)).count();
        let at = |w: &str| log.iter().position(|c| c.starts_with(w)).unwrap_or_else(|| panic!("{w}: {log:?}"));
        assert!(launches(&log, "cx") == 1 && at("exec -i cx -- node -") < at("exec cx -- sh -c "), "{log:?}");

        // The same command as a Claude Code sandbox of the same request,
        // but for the agent's word and Claude Code's model variable.
        app.provision(agent_request(&ws, "cl", cfg(), None), None).await.unwrap();
        let (cx, cl) = (creates("cx"), creates("cl"));
        assert_eq!((cx.len(), cl.len()), (1, 1), "{:?}", fake.log());
        assert!(cx[0].starts_with(&format!("create codex {} --name cx ", ws.display())), "{}", cx[0]);
        assert!(cl[0].contains(" -e ANTHROPIC_DEFAULT_MODEL=claude-sonnet-5-5") && !cx[0].contains("ANTHROPIC"), "{}\n{}", cl[0], cx[0]);
        let as_codex = cl[0].replacen("create claude ", "create codex ", 1).replacen(" --name cl ", " --name cx ", 1).replacen(" -e ANTHROPIC_DEFAULT_MODEL=claude-sonnet-5-5", "", 1);
        assert_eq!(cx[0], as_codex, "nothing else differs");
        assert!(app.store.get(sb("cl")).agent.is_default());

        assert!(creates("cl").len() == 1 && secret_reads(&fake.log()) == 1, "a Claude Code creation reads no list: {:?}", fake.log());

        // The Codex plan, S2: a Codex sandbox created while sbx lists no
        // OpenAI entry for every sandbox is created all the same, and says
        // once what to run. With the entry, or with a list that fails,
        // nothing is said. The list is read once per creation, after it.
        let listing = |secrets: Option<&'static str>| {
            let inner = crate::testing::agent_sbx(Some("0.55.0"), &[]);
            app_with(move |a: &[String]| match (a.iter().map(String::as_str).collect::<Vec<_>>().as_slice(), secrets) {
                (["secret", "ls", "--format", "json"], Some(json)) => Output::ok(json),
                (["secret", "ls", ..], None) => Output::fail(1, "daemon not running"),
                _ => inner(a),
            })
        };
        const WARNING: &str = "'cx' starts logged out: sbx holds no OpenAI entry for every sandbox. Run `sbx secret set openai --oauth` in a terminal on this Mac; \
                               if a sandbox created before signing in stays logged out, recreate it";
        for (secrets, warned) in [
            (Some(r#"{ "secrets": [ { "scope": "global", "type": "service", "name": "anthropic", "secret": "*****" } ] }"#), true),
            (Some(r#"{ "secrets": [ { "scope": "other", "type": "service", "name": "openai", "secret": "*****" } ] }"#), true),
            (Some(r#"{ "secrets": [ { "scope": "global", "type": "service", "name": "openai", "secret": "*****" } ] }"#), false),
            (None, false),
        ] {
            let (dir, app, fake) = listing(secrets);
            let ws = dir.path().join("w");
            std::fs::create_dir_all(&ws).unwrap();
            let cfg = || Config { template: String::new(), ..Config::default() };
            let w = app.provision(agent_request(&ws, "cx", cfg(), codex()), None).await.unwrap();
            assert_eq!(w.iter().filter(|w| w.contains("logged out")).collect::<Vec<_>>(), if warned { vec![WARNING] } else { vec![] }, "{secrets:?}");
            let log = fake.log();
            let at = |word: &str| log.iter().position(|c| c.starts_with(word));
            assert!(secret_reads(&log) == 1 && at("create codex") < at("secret ls"), "created, then read once: {log:?}");
            assert!(app.store.exists(sb("cx")), "{secrets:?}: never refused");
            // Reused: it exists, so nothing is read and nothing is said.
            let w = app.provision(agent_request(&ws, "cx", cfg(), codex()), None).await.unwrap();
            assert!(w.iter().all(|w| !w.contains("logged out")) && secret_reads(&fake.log()) == 1, "{w:?} {:?}", fake.log());
            // Claude Code on the same sbx: no read, no word of it.
            let w = app.provision(agent_request(&ws, "cl", cfg(), None), None).await.unwrap();
            assert!(w.iter().all(|w| !w.contains("logged out")) && secret_reads(&fake.log()) == 1, "{w:?} {:?}", fake.log());
        }

        // A sandbox that exists keeps its agent: reused as it is and said in
        // one sentence, whichever way the request or the file now points;
        // never switched, never removed. A request that names none says nothing.
        let w = app.provision(agent_request(&ws, "cx", cfg(), Some(AgentKind::Claude)), None).await.unwrap();
        assert!(w.iter().any(|w| w.starts_with("'cx' runs Codex, not Claude Code: the agent is fixed when a sandbox is created, so it is reused as it is.")), "{w:?}");
        let w = app.provision(agent_request(&ws, "cl", Config { agent: AgentKind::Codex, ..cfg() }, None), None).await.unwrap();
        assert!(w.iter().any(|w| w.starts_with("'cl' runs Claude Code, not Codex: the agent is fixed when a sandbox is created, so it is reused as it is.")), "{w:?}");
        let w = app.provision(agent_request(&ws, "cx", cfg(), None), None).await.unwrap();
        assert!(w.iter().all(|w| !w.contains("the agent is fixed")), "{w:?}");
        assert_eq!((creates("cx").len(), creates("cl").len()), (1, 1));
        assert!(fake.log().iter().all(|c| !c.starts_with("rm")), "{:?}", fake.log());
        assert_eq!((app.store.get(sb("cx")).agent, app.store.get(sb("cl")).agent), (AgentKind::Codex, AgentKind::Claude));
        assert_eq!(app.store.get(sb("cl")).config_snapshot.as_deref().map(|c| c.agent), Some(AgentKind::Claude), "its attaches stay Claude Code's");
        // Each reuse of the Codex sandbox wrote the token and the program
        // again and no more, and asked for its start once more (the
        // launcher starts nothing twice). The Claude Code sandbox: never.
        let last = String::from_utf8_lossy(fake.stdins.lock().unwrap().last().unwrap()).into_owned();
        assert_eq!(last, codex_batch.script());
        assert_eq!((launches(&fake.log(), "cx"), launches(&fake.log(), "cl")), (3, 0), "{:?}", fake.log());
        let claude_scripts = fake.stdins.lock().unwrap().iter().filter(|s| String::from_utf8_lossy(s).contains("codex-follow")).count();
        assert_eq!(claude_scripts, 3, "the program is in the Codex batches only");
        // The pass over running sandboxes (every 15 s): a running Codex
        // sandbox is asked when first seen running, then again every five
        // minutes and never sooner; a Claude Code one never; one that is
        // not listed running never (`sbx exec` would start it).
        let running = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let every = crate::svc::agents::FOLLOW_EVERY_MS;
        let t0 = crate::app::now_ms();
        app.follow_tick(&running(&["cx", "cl"]), t0).await;
        assert_eq!(launches(&fake.log(), "cx"), 3, "its bring-up asked a moment ago");
        app.follow.lock().unwrap().clear(); // a daemon restart
        for dt in [0, 15_000, every - 1] {
            app.follow_tick(&running(&["cx", "cl"]), t0 + dt).await;
        }
        assert_eq!((launches(&fake.log(), "cx"), launches(&fake.log(), "cl")), (4, 0), "once, however many passes within the interval");
        app.follow_tick(&[], t0 + every).await; // a failed `sbx ls`: nothing done, nothing forgotten
        assert_eq!(launches(&fake.log(), "cx"), 4);
        app.follow_tick(&running(&["cx", "cl"]), t0 + every).await;
        assert_eq!(launches(&fake.log(), "cx"), 5, "asked again after the interval: the program does not restart itself");
        app.follow_tick(&running(&["cx", "cl"]), t0 + every + 15_000).await;
        assert_eq!(launches(&fake.log(), "cx"), 5, "and not before the next one");
        app.follow_tick(&running(&["cl"]), t0 + 3 * every).await; // it stopped
        assert_eq!(launches(&fake.log(), "cx"), 5, "never a sandbox that is not running");
        app.follow_tick(&running(&["cx", "cl"]), t0 + 3 * every + 1).await; // and runs again
        assert_eq!((launches(&fake.log(), "cx"), launches(&fake.log(), "cl")), (6, 0), "asked at once at its next run");
        // The composer (`POST /api/chat/push`) to this sandbox: the one door
        // for the person's own words. Its terminal is not open: refused,
        // nothing typed, nothing started, sbx asked nothing at all.
        let cx = sbxw_core::SandboxRef::parse("cx").unwrap();
        let cx_key = sbxw_core::session::SessionKey::agent(&cx);
        let before = fake.log().len();
        let closed = "Open cx's terminal first: sbxw types into a Codex session only once it runs";
        assert_eq!(app.chat_push("hello", Some(cx.clone()), false, false, None).await, Err(closed.to_string()));
        assert!(!app.sessions.is_live(&cx_key), "no session was opened for it");
        // Its terminal runs (a fake pane that records every byte it reads):
        // the text, then Return as its own keystroke. Still no sbx call.
        let got = dir.path().join("typed");
        let pane = crate::pty::Spawn {
            program: "sh".into(),
            args: vec!["-c".into(), format!("stty raw -echo; printf 'codex> '; timeout --foreground 20 dd bs=1 of={} 2>/dev/null", got.display())],
            env: vec![],
        };
        let (pty, _) = app.sessions.get_or_open(&cx_key, 0, || async { Ok(pane) }).await.unwrap();
        for _ in 0..100 {
            if pty.replay().ends_with(b"codex> ") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(app.chat_push("  hello codex\nsecond line ", Some(cx.clone()), false, false, None).await, Ok((cx.clone(), false, None)));
        let mut typed = Vec::new();
        for _ in 0..100 {
            typed = std::fs::read(&got).unwrap_or_default();
            if typed.ends_with(b"\r") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(String::from_utf8_lossy(&typed), "hello codex\nsecond line\r", "the person's words, then Return");
        // Everything else through that route stays refused, pane live or
        // not: a thread, a message carrying the composer's block of attached
        // files (the `session_files` sentence; the same words without the
        // block's line go through, checked above), and nothing more is typed.
        let api = sbxw_core::ThreadName::parse("api").unwrap();
        assert_eq!(app.chat_push("hello", Some(cx.clone()), false, false, Some(api)).await, Err("Threads of a Codex sandbox are not built yet".to_string()));
        let with_files = sbxw_core::uploads::with_attachments("read this", &["/tmp/sbxw-uploads/1/notes.txt".to_string()]);
        assert_eq!(app.chat_push(&with_files, Some(cx.clone()), false, false, None).await, Err("Attaching files to a Codex message from sbxw is not built yet".to_string()));
        // sbxw's own lines and a slash command (`push_as_person` is what a
        // skill and `/model` are typed with) never reach the live pane.
        let lines = "sbxw types into a Codex session only the words you send from a composer, once its terminal runs";
        assert_eq!(app.push_text(&cx, sbxw_core::session::SessionKind::Agent, "[sbxw] a note waits").await, Err(lines.to_string()));
        assert_eq!(app.push_as_person(&cx, sbxw_core::session::SessionKind::Agent, "/model gpt-5.2").await, Err(lines.to_string()));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(std::fs::read(&got).unwrap_or_default(), typed, "nothing more reached the pane");
        // (`port publish` is the bring-ups' own background task above,
        // which may land here: the only sbx call there may be.)
        let quiet = |fake: &sbxw_sbx::runner::Fake| fake.log()[before..].iter().all(|l| l.starts_with("port publish"));
        assert!(quiet(&fake), "no sbx call for any of it, no `ls`, `run`, `create` or `exec`: {:?}", &fake.log()[before..]);
        pty.kill();
        // A pane that ended is not typed into, and is not started again.
        for _ in 0..100 {
            if !app.sessions.is_live(&cx_key) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(app.chat_push("hello", Some(cx.clone()), false, false, None).await, Err(closed.to_string()));
        assert!(quiet(&fake), "{:?}", &fake.log()[before..]);
        // A Claude-only thing asked of the existing Codex sandbox is refused
        // the same, though the request did not name Codex.
        let e = app.provision(BringUp { chrome: true, ..agent_request(&ws, "cx", cfg(), None) }, None).await.unwrap_err();
        assert_eq!(format!("{e:#}"), "Claude in Chrome is a Claude Code feature");

        // A template is Claude Code's: with a fresh automatic one for these
        // kits, a Codex sandbox starts from sbx's image, the record is left
        // alone, and a rebuild asked for is said to be skipped.
        let kits = kits::with_base(&cfg().kits);
        app.store.set_templates(&[fresh_record(&app, &kits)]).unwrap();
        let auto = || Config { template: "auto".into(), ..cfg() };
        let w = app.provision(BringUp { template: templates::Choice::Rebuild, ..agent_request(&ws, "cx-auto", auto(), codex()) }, None).await.unwrap();
        assert!(w.iter().any(|w| w.starts_with("the automatic template is not rebuilt from 'cx-auto'")), "{w:?}");
        let w = app.provision(agent_request(&ws, "cx-tag", Config { template: "mine:1".into(), ..cfg() }, codex()), None).await.unwrap();
        assert!(w.iter().any(|w| w.starts_with("template mine:1 is not used: a template is a snapshot of a Claude Code sandbox")), "{w:?}");
        for name in ["cx-auto", "cx-tag"] {
            let made = creates(name);
            assert!(made.len() == 1 && made[0].starts_with("create codex ") && !made[0].contains("--template"), "{made:?}");
        }
        assert!(fake.log().iter().all(|c| !c.starts_with("template")), "sbx's templates are not asked about: {:?}", fake.log());
        assert_eq!(app.store.templates().len(), 1, "Claude Code's template is kept");

        // Recreate and Duplicate use the recorded kind, not a file read
        // again: the record's config names no agent here.
        app.store.update(sb("cx"), |r| r.config_snapshot = Some(Box::new(cfg()))).unwrap();
        app.recreate(&sb("cx"), None).await.unwrap();
        assert!(fake.log().iter().any(|c| c.starts_with("rm") && c.ends_with(" cx")), "{:?}", fake.log());
        let again = creates("cx");
        assert!(again.len() == 2 && again[1].starts_with("create codex "), "{again:?}");
        assert_eq!(app.store.get(sb("cx")).agent, AgentKind::Codex);
        app.duplicate(&sb("cx"), sb("cx-2")).await.unwrap();
        assert!(creates("cx-2")[0].starts_with("create codex "), "{:?}", creates("cx-2"));
        assert_eq!(app.store.get(sb("cx-2")).agent, AgentKind::Codex);

        // The consent order on a file read for this bring-up: the file's
        // Codex without its grant is refused with the line and creates
        // nothing; with it, Codex is created; a pick asks nothing.
        let file = ws.join("sbxw.toml");
        std::fs::write(&file, "agent = \"codex\"\n").unwrap();
        let line = "agent: Codex (this project's code and prompts go to OpenAI)".to_string();
        let read = |name: &str, approved: Vec<String>, agent: Option<AgentKind>| BringUp { consent: Consent::Check(approved), ..agent_request(&ws, name, Config::load(&file, &ws).unwrap(), agent) };
        let e = app.provision(read("fx", vec![], None), None).await.unwrap_err();
        assert_eq!(crate::store::needs_approval(&e).unwrap().grants, [line.clone()]);
        assert!(creates("fx").is_empty() && !app.store.exists(sb("fx")));
        app.provision(read("fx", vec![line], None), None).await.unwrap();
        assert!(creates("fx")[0].starts_with("create codex "));
        std::fs::write(&file, "").unwrap();
        app.provision(read("px", vec![], codex()), None).await.unwrap();
        assert!(creates("px")[0].starts_with("create codex "), "a picked Codex is not a grant to approve");

        // An agent sbxw does not run: reused with its terminal, said, given
        // the token only, and never taken for Claude Code.
        let w = app.provision(agent_request(&ws, "theirs", cfg(), None), None).await.unwrap();
        assert!(w.iter().any(|w| w.starts_with("'theirs' runs \"copilot\", an agent sbxw does not run (claude, codex)")), "{w:?}");
        let theirs = app.store.get(sb("theirs")).token.unwrap();
        let last = String::from_utf8_lossy(fake.stdins.lock().unwrap().last().unwrap()).into_owned();
        assert_eq!(last, Tooling::new().agent_token(&theirs).script());
        let e = app.provision(BringUp { remote_control: true, ..agent_request(&ws, "theirs", cfg(), None) }, None).await.unwrap_err();
        assert_eq!(format!("{e:#}"), "Remote Control needs an agent sbxw runs (claude, codex)");
        assert!(creates("theirs").is_empty());
    }

    #[tokio::test]
    async fn a_remote_control_sandbox_is_given_no_credentials_and_keeps_the_choice() {
        let created = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c = created.clone();
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("ls") if c.load(std::sync::atomic::Ordering::SeqCst) => {
                crate::testing::ls(&[("myapp", "running")])
            }
            Some("ls") => crate::testing::ls(&[]),
            Some("create") => {
                c.store(true, std::sync::atomic::Ordering::SeqCst);
                Output::ok("")
            }
            Some("exec") if a.join(" ").contains("node -") => Output::ok("SBXW-TOOLING []\n"),
            _ => sbx_answer(a),
        });
        let ws = dir.path().join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let mut cfg = Config::default();
        cfg.env.insert("CLAUDE_CODE_OAUTH_TOKEN".into(), "from-config".into());
        let req = BringUp {
            name: SandboxRef::parse("myapp").unwrap(),
            workspace: ws,
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: cfg,
            extra_ports: vec![],
            chat: false,
            api_key: Some("sk-key".into()),
            template: Default::default(),
            remote_control: true,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        };
        app.provision(req.clone(), None).await.unwrap();
        let log = fake.log();
        let create = log.iter().find(|c| c.starts_with("create")).unwrap();
        assert!(!create.contains("-oauth") && !create.contains("from-config"), "{create}");
        assert!(log.iter().all(|c| !c.starts_with("secret set")), "{log:?}");
        assert!(log.iter().all(|c| !c.contains(".credentials.json")), "{log:?}");
        let allow = log.iter().find(|c| c.starts_with("policy allow")).unwrap();
        assert!(allow.contains("claude.ai") && allow.contains("platform.claude.com"), "{allow}");
        assert!(app.store.get(sbxw_core::SandboxRef::parse("myapp").unwrap()).remote_control);

        // Brought up again without asking, it still gets no token.
        app.provision(BringUp { remote_control: false, ..req }, None).await.unwrap();
        assert!(fake.log().iter().all(|c| !c.contains(".credentials.json") && !c.contains("kit add")));
        assert!(app.store.get(sbxw_core::SandboxRef::parse("myapp").unwrap()).remote_control);
    }

    /// sbx 0.53 keeps Remote Control's credentials on the host: the sandbox
    /// is created like any other, and Chrome is said once, with what to run.
    #[tokio::test]
    async fn with_sbx_0_53_a_remote_control_sandbox_keeps_its_sign_in_and_chrome_is_recorded() {
        let created = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c = created.clone();
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("ls") if c.load(std::sync::atomic::Ordering::SeqCst) => crate::testing::ls(&[("myapp", "running")]),
            Some("ls") => crate::testing::ls(&[]),
            Some("create") => {
                c.store(true, std::sync::atomic::Ordering::SeqCst);
                Output::ok("")
            }
            Some("settings") if a.last().map(String::as_str) == Some("claude.remoteControl") => Output::ok("true\n"),
            Some("settings") if a.last().map(String::as_str) == Some("claude.chrome") => Output::ok("false\n"),
            Some("exec") if a.join(" ").contains("node -") => Output::ok("SBXW-TOOLING []\n"),
            _ => sbx_answer(a),
        });
        let ws = dir.path().join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let req = BringUp {
            name: SandboxRef::parse("myapp").unwrap(),
            workspace: ws,
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config::default(),
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: true,
            chrome: true,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        };
        let warnings = app.provision(req, None).await.unwrap();
        let rec = app.store.get(sbxw_core::SandboxRef::parse("myapp").unwrap());
        assert!(!rec.remote_control, "not a sandbox without credentials");
        assert!(rec.chrome, "asked for once, kept");
        let log = fake.log();
        assert!(log.iter().all(|c| !(c.starts_with("policy allow") && c.contains("platform.claude.com"))), "no /login inside: {log:?}");
        assert!(warnings.iter().any(|w| w.contains("sbx settings set claude.chrome true")), "{warnings:?}");
        assert!(warnings.iter().all(|w| !w.contains("claude.remoteControl")), "it is on: {warnings:?}");
    }

    #[tokio::test]
    async fn a_busy_port_costs_the_port_not_the_sandbox() {
        let made = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let m = made.clone();
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("create") if a.contains(&"-p".to_string()) => Output::fail(1, "409 port 4200 is already allocated"),
            Some("create") => {
                m.store(true, std::sync::atomic::Ordering::SeqCst);
                Output::ok("")
            }
            Some("ls") if m.load(std::sync::atomic::Ordering::SeqCst) => {
                crate::testing::ls(&[("w", "running")])
            }
            Some("ls") => crate::testing::ls(&[]),
            _ => sbx_answer(a),
        });
        let ws = dir.path().join("w");
        std::fs::create_dir_all(&ws).unwrap();
        let w = app
            .provision(
                BringUp {
                    name: SandboxRef::parse("w").unwrap(),
                    workspace: ws,
                    ro: vec![],
                    rw: vec![],
                    carve: vec![],
                    config: with_port(),
                    extra_ports: vec![],
                    chat: false,
                    api_key: None,
                            template: Default::default(),
                    remote_control: false,
                    chrome: false,
                    git: None,
                    consent: Consent::Checked(vec![]),
                    agent: None,
                    standing_api_key: false,
                },
                None,
            )
            .await
            .unwrap();
        assert!(w.iter().any(|w| w.contains("retrying without them")));
        assert!(w.iter().any(|w| w.contains("another sandbox may keep a mapping")), "a local create names sbx 0.55's overlap: {w:?}");
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("create claude") && c.contains("--name w ")).count(), 2);
    }

    #[tokio::test]
    async fn the_daemon_fills_the_cache_from_its_own_sandbox_and_everyone_reads_it() {
        let made = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let m = made.clone();
        let (dir, app, fake) = app_with(move |a: &[String]| match a.first().map(String::as_str) {
            Some("create") => {
                let i = a.iter().position(|x| x == "--name").unwrap();
                m.lock().unwrap().push(a[i + 1].clone());
                Output::ok("")
            }
            Some("ls") => {
                let names = m.lock().unwrap().clone();
                crate::testing::ls(&names.iter().map(|n| (n.as_str(), "running")).collect::<Vec<_>>())
            }
            _ => sbx_answer(a),
        });
        let up = |name: &str| {
            let ws = dir.path().join(name);
            std::fs::create_dir_all(&ws).unwrap();
            BringUp {
                name: SandboxRef::parse(name).unwrap(),
                workspace: ws,
                ro: vec![],
                rw: vec![],
                carve: vec![],
                config: Config::default(),
                extra_ports: vec![],
                chat: false,
                api_key: None,
                    template: Default::default(),
                remote_control: false,
                chrome: false,
                git: None,
                consent: Consent::Checked(vec![]),
                agent: None,
                standing_api_key: false,
            }
        };
        app.provision(up("a"), None).await.unwrap();
        app.provision(up("b"), None).await.unwrap();
        let paths = &app.store.paths;
        let cache = paths.cache().to_string_lossy().into_owned();
        let log = fake.log();
        let create = |n: &str| log.iter().find(|c| c.starts_with("create") && c.contains(&format!("--name {n} "))).unwrap().clone();
        let (a, b) = (create("a"), create("b"));
        for (name, made) in [("a", &a), ("b", &b)] {
            assert!(made.contains(&format!("{cache}:ro")) && made.contains(&format!("-e SBXW_CACHE={cache}")) && !made.contains("FILL"), "{name} only reads: {made}");
            assert!(!made.contains(&format!(" {cache} ")), "never writable where someone works: {made}");
        }
        // One filler, the daemon's own: the cache writable, the kits that fill
        // it and sbxw's base kit, an empty workspace, and gone when done.
        assert!(eventually(|| fake.log().iter().any(|c| c.starts_with("rm") && c.contains(cache::FILLER))).await, "{:?}", fake.log());
        let log = fake.log();
        let fills: Vec<&String> = log.iter().filter(|c| c.starts_with("create") && c.contains(&format!("--name {} ", cache::FILLER))).collect();
        assert_eq!(fills.len(), 1, "the second sandbox finds a fill under way: {log:?}");
        let f = fills[0];
        assert!(f.contains(&format!(" {cache} ")) && f.contains("SBXW_CACHE_FILL=1") && !f.contains(&format!("{cache}:ro")), "the filler writes: {f}");
        assert!(f.starts_with(&format!("create claude {}", paths.root.join("cache-fill").join(cache::FILLER).display())), "{f}");
        for k in ["base", "agent-skills", "md-to-pdf-tools"] {
            assert!(f.contains(&format!("--kit {}", paths.kits().join(k).display())), "{k}: {f}");
        }
        for k in ["codemap", "retro"] {
            assert!(!f.contains(&format!("--kit {}", paths.kits().join(k).display())), "{k} fills nothing: {f}");
        }
        assert!(log.iter().any(|c| c == &format!("run -d --name {}", cache::FILLER)), "held up so its kits install");
        for k in ["codemap", "agent-skills", "md-to-pdf-tools", "retro"] {
            assert!(b.contains(&format!("--kit {}", paths.kits().join(k).display())), "{k}");
        }
        assert!(!b.contains("sbxw:"));
    }

    #[tokio::test]
    async fn volumes_are_a_kit_given_at_creation() {
        let (dir, app, fake) = app_with(crate::testing::sbx_answer_booting());
        let ws = dir.path().join("myapp");
        std::fs::create_dir_all(&ws).unwrap();
        let req = BringUp {
            name: SandboxRef::parse("myapp").unwrap(),
            workspace: ws,
            ro: vec![],
            rw: vec![],
            carve: vec![],
            config: Config { kits: vec![], volumes: vec!["/home/agent/.npm".into()], ..Config::default() },
            extra_ports: vec![],
            chat: false,
            api_key: None,
            template: Default::default(),
            remote_control: false,
            chrome: false,
            git: None,
            consent: Consent::Checked(vec![]),
            agent: None,
            standing_api_key: false,
        };
        let (sink, details) = details_sink();
        app.provision(req, Some(sink)).await.unwrap();
        // Said at creation: the volumes stay, and since sbx 0.56 how to list and remove them.
        let lines = details();
        assert!(lines.iter().any(|d| d.contains("/home/agent/.npm") && d.contains("kept if the sandbox is removed")), "{lines:?}");
        assert!(lines.iter().any(|d| d.contains("`sbx volume ls`") && d.contains("`sbx volume rm`")), "{lines:?}");
        assert!(fake.log().iter().all(|c| !c.starts_with("volume")), "sbxw runs no `sbx volume` command: {:?}", fake.log());
        let kit = app.store.paths.volumes_kit(sbxw_core::SandboxRef::parse("myapp").unwrap());
        let log = fake.log();
        let create = log.iter().find(|c| c.starts_with("create")).unwrap();
        assert!(create.contains(&format!("--kit {}", kit.display())), "{create}");
        assert!(std::fs::read_to_string(kit.join("spec.yaml")).unwrap().contains("path: '/home/agent/.npm'"));
    }

    #[tokio::test]
    async fn a_kit_folder_picked_in_the_dialog_is_a_mount_at_creation() {
        use crate::svc::sandboxes::CreateForm;
        let (dir, app, fake) = app_with(crate::testing::sbx_answer_booting());
        let ws = dir.path().join("ws");
        let kit = dir.path().join("hist-kit");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&kit).unwrap();
        std::fs::write(
            kit.join("spec.yaml"),
            "schemaVersion: \"3\"\nkind: mixin\ncapabilities:\n  - type: com.docker.sandbox/host-mount@1\n    config: {path: /home/agent/history}\n",
        )
        .unwrap();
        let mut app = Arc::try_unwrap(app).ok().unwrap();
        app.cfg.kits = vec![kit.to_string_lossy().into_owned()];
        // The daemon's kits as read at start (see `App::daemon_kits`).
        *app.daemon_kits.get_mut().unwrap() = app.cfg.kits.clone();
        let app = Arc::new(app);
        let offered = app.declared_host_mounts();
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0]["target"], "/home/agent/history");

        // The daemon config's local kit is a grant, asked about once; the
        // folder picked in the dialog is the person's own choice, not asked.
        let picked = || [("/home/agent/history".to_string(), "/h/hist".to_string())].into();
        let form = CreateForm { kit_mounts: picked(), ..Default::default() };
        let e = app.create(SandboxRef::parse("km").unwrap(), &ws.to_string_lossy(), form, None).await.unwrap_err();
        let asked = crate::store::needs_approval(&e).unwrap().grants.clone();
        assert_eq!(asked, [format!("local kit: {}", kit.display())]);
        let form = CreateForm { kit_mounts: picked(), approved: asked, ..Default::default() };
        app.create(SandboxRef::parse("km").unwrap(), &ws.to_string_lossy(), form, None).await.unwrap();
        let log = fake.log();
        let create = log.iter().find(|c| c.starts_with("create")).unwrap();
        assert!(create.contains("--mount /h/hist:/home/agent/history"), "{create}");
    }

    #[tokio::test]
    async fn the_dialogs_other_repos_are_mounted_beside_the_workspace() {
        use crate::svc::sandboxes::CreateForm;
        let (dir, app, fake) = app_with(crate::testing::sbx_answer_booting());
        let [ws, docs, lib] = ["ws", "docs", "lib"].map(|n| {
            let p = dir.path().join(n);
            std::fs::create_dir_all(&p).unwrap();
            p.canonicalize().unwrap().to_string_lossy().into_owned()
        });
        let name = SandboxRef::parse("multi").unwrap();
        let mounts = vec![(docs.clone(), true), (lib.clone(), false)];
        app.create(name.clone(), &ws, CreateForm { mounts, ..Default::default() }, None).await.unwrap();
        let log = fake.log();
        let create = log.iter().find(|c| c.starts_with("create")).unwrap();
        assert!(create.starts_with(&format!("create claude {ws} --name multi {lib} ")), "{create}");
        assert!(create.contains(&format!(" {docs}:ro")), "{create}");
        let mounts = app.store.get(sbxw_core::SandboxRef::parse("multi").unwrap()).mounts;
        assert_eq!(mounts.iter().map(|m| (m.path.to_string_lossy().into_owned(), m.readonly)).collect::<Vec<_>>(), [(docs.clone(), true), (lib.clone(), false)]);
        // Each refusal below under a name of its own: "multi" exists now.
        let twice = vec![(ws.clone(), false)];
        let e = app.create(SandboxRef::parse("multi-2").unwrap(), &ws, CreateForm { mounts: twice, ..Default::default() }, None).await.unwrap_err();
        assert!(e.to_string().contains("already mounted"), "{e}");
        // A repo inside the workspace is reached through the workspace's own
        // mount, writable: its `:ro` would be a lie, so it is refused.
        let inner = format!("{ws}/frontend");
        std::fs::create_dir_all(&inner).unwrap();
        let e = app.create(SandboxRef::parse("multi-3").unwrap(), &ws, CreateForm { mounts: vec![(inner, true)], ..Default::default() }, None).await.unwrap_err();
        assert!(e.to_string().contains("nested"), "{e}");
        let outer = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
        let e = app.create(SandboxRef::parse("multi-4").unwrap(), &ws, CreateForm { mounts: vec![(outer, true)], ..Default::default() }, None).await.unwrap_err();
        assert!(e.to_string().contains("nested"), "{e}");
    }
}
