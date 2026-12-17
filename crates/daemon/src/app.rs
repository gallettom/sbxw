//! The daemon's state in one value, no globals: everything a request touches
//! hangs off `App`, built from a `Paths` and a `Config` and shared by `Arc`.
//! Services are `impl App` blocks in `svc/`, one file per concern; a test
//! builds an `App` on a temp dir with a fake `sbx`.

use crate::bus::{Bus, Event};
use crate::hostsys::HostSys;
use crate::sessions::Sessions;
use crate::store::{Paths, Store};
use sbxw_core::agents::AgentBook;
use sbxw_core::codemap::RunBook;
use sbxw_core::config::Config;
use sbxw_core::plans::{Plan, PlanBook};
use sbxw_core::relay::RelayBook;
use sbxw_core::usage::Usage;
use sbxw_core::{SandboxName, SandboxRef};
use sbxw_sbx::Sbx;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The daemon's clock, Unix milliseconds, strictly increasing within the
/// process: two calls never return the same value (the wall clock, or the
/// last value plus one when the wall clock has not moved on). So nothing the
/// daemon records (a plan log entry, a board entry, a relay step) shares a
/// millisecond with anything else it records, and the team's timeline,
/// sorted by time, reads in recording order across its sources. It runs
/// ahead of the wall clock only during a burst of more than one call per
/// millisecond, by at most the burst's excess calls, and meets the wall clock
/// again that many milliseconds after it. After a restart it starts from the
/// wall clock again; only a wall clock that went backwards could then stamp
/// a record before one written just before the restart.
pub fn now_ms() -> u64 {
    #[cfg(test)]
    if let Some(t) = test_clock::pinned() {
        return t;
    }
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let prev = LAST
        .try_update(std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed, |last| Some(next_ms(wall, last)))
        .unwrap_or_default();
    next_ms(wall, prev)
}

/// The clock's one rule: the wall clock, unless it has not passed the last value.
fn next_ms(wall: u64, last: u64) -> u64 {
    wall.max(last + 1)
}

/// Tests only: freezes the wall clock [`now_ms`] reads on the calling
/// thread, so a test records events in one millisecond. The clock's rule
/// still applies (it returns `at`, `at + 1`, ...), counted on this thread
/// alone; other threads, so other tests, keep the real clock.
#[cfg(test)]
pub mod test_clock {
    use std::cell::Cell;

    thread_local! {
        /// The frozen wall clock and the last value returned.
        static PIN: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
    }

    pub(super) fn pinned() -> Option<u64> {
        PIN.with(|p| {
            let (wall, last) = p.get()?;
            let t = super::next_ms(wall, last);
            p.set(Some((wall, t)));
            Some(t)
        })
    }

    /// Freezes this thread's wall clock at `at` until the guard drops.
    #[must_use]
    pub fn pin(at: u64) -> Pin {
        PIN.with(|p| p.set(Some((at, 0))));
        Pin(())
    }

    pub struct Pin(());

    impl Drop for Pin {
        fn drop(&mut self) {
            PIN.with(|p| p.set(None));
        }
    }
}

pub struct Versions {
    pub sbxw: String,
    pub sbx: Option<String>,
}

pub struct App {
    pub store: Store,
    pub sbx: Sbx,
    pub bus: Bus,
    pub sessions: Arc<Sessions>,
    pub hosts: HostSys,
    /// The daemon's startup config; also the defaults for sandboxes without
    /// their own.
    pub cfg: Config,
    pub versions: Versions,
    pub use_api_key: bool,
    /// What every UI request must carry (see `http::token`): new at each start.
    pub ui_token: String,
    /// The sandbox the page opens on (`sbxw web <name>`).
    pub initial_sandbox: Mutex<String>,

    pub(crate) agents: Mutex<AgentBook>,
    /// Each session's conversation (see `svc::history`): in memory only.
    pub(crate) history: Mutex<sbxw_core::history::HistoryBook>,
    pub(crate) relay: Mutex<RelayBook>,
    /// Parked `wait`s per request: an approval with none is typed into the
    /// asking session instead, or it is never read (see `svc::relay`).
    pub(crate) relay_waiters: Mutex<HashMap<String, crate::svc::relay::Parked>>,
    /// Tests only: each relay outcome `tell_asker` typed in, by request id.
    #[cfg(test)]
    pub(crate) relay_told: Mutex<Vec<String>>,
    pub(crate) plans: Mutex<PlanBook>,
    /// The person's diff reviews of plans, as in `state/reviews/<sandbox>.json`
    /// (see `svc::review`). Locked alone: never while `plans` is held.
    pub(crate) reviews: Mutex<sbxw_core::diff_review::ReviewBook>,
    /// Keyed by the ref's text form, as the plans that own boards name it.
    pub(crate) boards: Mutex<HashMap<String, sbxw_core::board::Board>>,
    pub(crate) codemap: Mutex<RunBook>,
    pub(crate) usage: Mutex<Usage>,
    /// What Codex sandboxes report of their own usage (see `svc::usage`).
    pub(crate) codex: Mutex<sbxw_core::codex_usage::Book>,
    /// The last good live model list; `None` until one is read.
    pub(crate) models_live: Mutex<Option<Vec<sbxw_core::models::LiveModel>>>,
    /// Sandboxes whose main session was made lead, and *which* session (its
    /// address): a restarted agent never read `/lead`. Only the terminals
    /// this daemon holds; see `lead_recs` for what survives a restart.
    pub(crate) leads: Mutex<HashMap<SandboxRef, usize>>,
    /// Every lead the person turned on and did not end, as kept in the
    /// sandbox records: the agent session it was turned on in, which binds it
    /// again after a daemon restart (see `svc::plans`). Locked after `leads`.
    pub(crate) lead_recs: Mutex<HashMap<SandboxRef, crate::store::LeadRecord>>,
    /// Leads asked for and not confirmed yet: `waiting` for an idle agent,
    /// or `activating` until the session calls `lead_ack` (see `svc::lead`).
    /// Locked after `lead_recs`.
    pub(crate) lead_pending: Mutex<HashMap<SandboxRef, crate::svc::lead::Pending>>,
    /// Why each recent lead fell back to off, and when: shown a short while
    /// in `/api/lead-states` (see `svc::lead`).
    pub(crate) lead_failed: Mutex<HashMap<SandboxRef, (String, u64)>>,
    /// Each sandbox's last attach of its main terminal: the `SBXW_ATTACH`
    /// value it was started with, and when. The process whose hook reports
    /// it is the terminal's (see `svc::lead`).
    pub(crate) attaches: Mutex<HashMap<SandboxRef, (String, u64)>>,
    /// Old copies of a sandbox's main session already told the lead moved
    /// (their `<pid>:<start>`), and those the person was told of: once each.
    pub(crate) lead_told: Mutex<HashSet<(SandboxRef, String)>>,
    /// Sandboxes whose lead moved to another process and whose threads are
    /// to be told its name, once it is known.
    pub(crate) lead_threads_due: Mutex<HashSet<SandboxRef>>,
    pub(crate) hook_log: Mutex<VecDeque<serde_json::Value>>,
    pub(crate) stale_hooks: Mutex<HashSet<String>>,
    /// The running sandboxes looked at for the program that reports their
    /// sessions (`svc::agents`, `follow_tick`): for one whose agent has such
    /// a program (Codex), when its start was last asked (ms); `None` for any
    /// other. An entry goes when its sandbox stops.
    pub(crate) follow: Mutex<HashMap<SandboxRef, Option<u64>>>,
    /// An approved plan's briefing, for a thread whose session has not
    /// started yet — handed to `open_session`, never typed into a boot.
    pub(crate) briefings: Mutex<HashMap<(SandboxRef, String), String>>,
    /// Kits `sbx kit add` left waiting for a person's approval, per sandbox,
    /// in the order they came: what a `kit-add` pane runs, first one first.
    pub(crate) kit_approvals: Mutex<HashMap<SandboxRef, Vec<String>>>,
    /// Automatic templates the daemon is building in the background, or
    /// failed to build, as `<host>/<tag>`: one build at a time per template,
    /// and a failed one is tried again only after a delay that grows.
    pub(crate) template_builds: Mutex<HashMap<String, crate::provision::BuildState>>,
    /// The pre-warm of sbx's assembled image for the automatic templates:
    /// its queue per host, what failed, the creations from a template.
    pub(crate) warming: Mutex<crate::provision::Warming>,
    /// The daemon's scratch sandboxes while they live (a template's builder,
    /// the kit cache's filler): nobody's to work in, so the sandbox list
    /// leaves them out. One a stopped daemon left behind is not here, and
    /// shows, so it can be removed.
    pub(crate) scratches: Mutex<HashSet<SandboxRef>>,
    /// The ticket sync's own sandbox (svc/tracker_sandbox.rs).
    pub(crate) sync_box: Mutex<crate::svc::tracker_sandbox::SyncBox>,
    /// The ticket sync with trackers (svc/tracker_sync.rs).
    pub(crate) tracker: crate::svc::tracker_sync::Engine,
    /// The daemon config's `kits`, read once at start and changed only by
    /// the Kits dialog's own write: the file usually sits in a workspace an
    /// agent can write, and a kit planted there must not reach the next
    /// sandbox the web UI creates.
    pub(crate) daemon_kits: Mutex<Vec<String>>,
    /// The daemon config's `[emphasis]`, read at start and replaced when
    /// Jarvis changes it (svc/emphasis.rs).
    pub(crate) emphasis: Mutex<sbxw_core::emphasis::EmphasisSettings>,
    /// `caffeinate`, the battery and who is on Remote Control.
    pub(crate) awake: Mutex<crate::svc::awake::Awake>,
    /// Remote hosts acted on so far, each with its link (see `remotes`).
    /// Not `hosts`: that is the `/etc/hosts` block.
    pub(crate) remotes: Mutex<HashMap<sbxw_core::names::HostName, Arc<crate::remotes::Remote>>>,
    /// The `ssh` remote hosts are reached with; tests put scripts/fake-ssh here.
    pub ssh_program: Mutex<std::path::PathBuf>,
    /// The virtual Mac: its lease, the approvals in flight, what sbxw is
    /// doing to it (see `svc::mac`).
    pub(crate) mac: Mutex<crate::svc::mac::MacRuntime>,
    /// The terminal-mac program, when a test names one.
    pub mac_program_override: Mutex<Option<std::path::PathBuf>>,
    /// How long a booted VM has to report `running`; tests shorten it.
    pub mac_boot_wait: Mutex<Duration>,
    /// Where the guest reaches the host, when a test names it.
    pub mac_guest_ip_override: Mutex<Option<String>>,
    /// The hosts allowed from each sandbox's Browser panel since its browser
    /// was opened, with the rules that made (see `svc::browser`).
    pub(crate) browser_grants: Mutex<HashMap<SandboxRef, Vec<crate::svc::browser::Grant>>>,
    /// Sandboxes whose agent said it is using its browser, and has not said
    /// it stopped: each shows a tab on its terminal.
    pub(crate) browsing: Mutex<HashSet<SandboxRef>>,
    /// Held across one panel allow (two listings around an `sbx policy
    /// allow`): see `svc::browser`.
    pub(crate) browser_allowing: tokio::sync::Mutex<()>,
    /// The agent `sbx ls` last named for each sandbox, as sbx spells it:
    /// what says which agent a sandbox made outside sbxw runs (see
    /// `App::kind_of`). Filled by each listing and each bring-up.
    pub(crate) sbx_agents: Mutex<HashMap<SandboxRef, String>>,
    /// Each sandbox's last Remote Control probe (see `svc::remote`).
    pub(crate) remote_probes: Mutex<HashMap<SandboxRef, crate::svc::remote::ProbeSlot>>,
    /// The voice models' install job and the loaded recogniser (see `svc::voice`).
    pub(crate) voice: Mutex<crate::svc::voice::VoiceRuntime>,
    /// Jarvis's proposals (see `svc::jarvis`).
    pub(crate) jarvis: Mutex<sbxw_core::jarvis::Book>,
    /// What each sandbox last said about its CPU and memory (see `svc::stats`).
    pub(crate) stats: Mutex<sbxw_core::stats::StatsBook>,
    /// The daemon's own CPU, from its last readings.
    pub(crate) own_cpu: Mutex<sbxw_core::stats::OwnCpu>,
    /// How the daemon reads its CPU time; tests put a script here.
    pub cpu_probe: Mutex<crate::svc::stats::CpuProbe>,
    /// The canvases on disk, read once (see `svc::canvas`).
    pub(crate) canvas: Mutex<crate::svc::canvas::Book>,
    /// The tickets on disk, per sandbox, read on first use (see `svc::tickets`).
    pub(crate) tickets: Mutex<crate::svc::tickets::Store>,
    /// What git showed of plans' done threads, per plan id, with when (see
    /// `App::plans_ext_refresh`); the board reads it without waiting on git.
    pub(crate) plan_ext: Mutex<std::collections::HashMap<String, (std::time::Instant, std::collections::HashMap<String, sbxw_core::plans::Ext>)>>,
    /// Remote access: state, devices, pairing, the remote listener and the
    /// tailnet sidecar (see `svc::remote_access`).
    pub(crate) remote_access: Mutex<crate::svc::remote_access::RemoteRuntime>,
    /// The test queue's jobs and stored results, as in `state/tests.json`
    /// (see `svc::testq`).
    pub(crate) tests: Mutex<sbxw_core::testq::Book>,
    /// Sandboxes whose test worker runs: one at a time each. Locked after
    /// `tests`.
    pub(crate) tests_workers: Mutex<HashSet<String>>,
    /// Under `test_queue = "per_machine"`: which sandbox's job holds the
    /// machine, and whose workers wait for it (see `svc::testq`). Locked
    /// after `tests`, nothing locked under it.
    pub(crate) tests_machine: Mutex<crate::svc::testq::MachineUse>,
    /// Told when the machine is let go, or a waiter left.
    pub(crate) tests_machine_free: tokio::sync::Notify,
    /// Bumped at every change of `tests`: what a waiting request watches.
    pub(crate) tests_tick: tokio::sync::watch::Sender<u64>,
    /// Every agent session's inbox, as in `state/inbox.json` (see `svc::inbox`).
    pub(crate) inbox: Mutex<sbxw_core::inbox::Book>,
    /// Per recipient: its hook's version, its last event, its last nudge.
    pub(crate) inbox_seen: Mutex<HashMap<(String, sbxw_core::inbox::To), crate::svc::inbox::Seen>>,
    /// Wakes the inbox loop when a message is filed.
    pub(crate) inbox_wake: tokio::sync::Notify,
    /// Whether the inbox loop runs.
    pub(crate) inbox_running: std::sync::atomic::AtomicBool,
    /// The last bring-ups' timelines, as in `state/timings.json` (see
    /// `svc::timings`).
    pub(crate) timings: Mutex<crate::svc::timings::Book>,
    /// The model accounts' Keychain and their one change at a time (see
    /// `svc::accounts`). The records are on disk, read at each request.
    pub(crate) accounts: crate::svc::accounts::Runtime,
}

pub struct AppBuilder {
    pub paths: Paths,
    pub cfg: Config,
    pub sbx: Sbx,
    pub hosts: HostSys,
    pub use_api_key: bool,
    pub sbx_version: Option<String>,
}

impl AppBuilder {
    pub fn build(self) -> Arc<App> {
        let store = Store::open(self.paths);
        let plans = load_plans(&store.paths.plans());
        let lead_recs = crate::svc::plans::load_leads(&store);
        let mut plan_book = PlanBook::load(plans);
        plan_book.load_logs(load_team_logs(&store.paths.plans().join("team")));
        // Always, a file or not: a member plan whose batch did not come back
        // is set back (abandoned, said on its log), never left waiting.
        let set_back = plan_book.load_batches(load_batches(&crate::svc::plans::batches_dir(&store.paths)), now_ms());
        let reviews = sbxw_core::diff_review::ReviewBook::load(crate::svc::review::load_reviews(&crate::svc::review::reviews_dir(&store.paths)));
        let daemon_kits = Mutex::new(self.cfg.kits.clone());
        let emphasis = Mutex::new(self.cfg.emphasis.clone());
        let remote_access = Mutex::new(crate::svc::remote_access::RemoteRuntime::load(&store.paths.root));
        let tests = crate::svc::testq::load(&store.paths.state().join("tests.json"));
        // Kept across restarts (see `svc::relay`): no request lost, no id reused.
        let relay_book = crate::svc::relay::load(&store.paths.state().join("relay.json"));
        let inbox = crate::svc::inbox::load(&store.paths.state().join("inbox.json"));
        let jarvis = sbxw_core::jarvis::Book::load(crate::svc::jarvis::load(&store.paths.state().join("jarvis.json")));
        let timings = crate::svc::timings::load(&store.paths.state().join("timings.json"));
        let app = Arc::new(App {
            store,
            sbx: self.sbx,
            bus: Bus::new(),
            sessions: Sessions::new(),
            hosts: self.hosts,
            cfg: self.cfg,
            versions: Versions {
                sbxw: env!("CARGO_PKG_VERSION").into(),
                sbx: self.sbx_version,
            },
            use_api_key: self.use_api_key,
            ui_token: crate::http::token::mint(),
            initial_sandbox: Mutex::new(String::new()),
            agents: Mutex::new(AgentBook::new()),
            history: Mutex::new(sbxw_core::history::HistoryBook::new()),
            relay: Mutex::new(relay_book),
            relay_waiters: Mutex::new(HashMap::new()),
            #[cfg(test)]
            relay_told: Mutex::new(Vec::new()),
            plans: Mutex::new(plan_book),
            reviews: Mutex::new(reviews),
            boards: Mutex::new(HashMap::new()),
            codemap: Mutex::new(RunBook::new()),
            usage: Mutex::new(Usage::default()),
            codex: Mutex::new(Default::default()),
            models_live: Mutex::new(None),
            leads: Mutex::new(HashMap::new()),
            lead_recs: Mutex::new(lead_recs),
            lead_pending: Mutex::new(HashMap::new()),
            lead_failed: Mutex::new(HashMap::new()),
            attaches: Mutex::new(HashMap::new()),
            lead_told: Mutex::new(HashSet::new()),
            lead_threads_due: Mutex::new(HashSet::new()),
            hook_log: Mutex::new(VecDeque::new()),
            stale_hooks: Mutex::new(HashSet::new()),
            follow: Mutex::new(HashMap::new()),
            briefings: Mutex::new(HashMap::new()),
            kit_approvals: Mutex::new(HashMap::new()),
            template_builds: Mutex::new(HashMap::new()),
            warming: Mutex::new(Default::default()),
            scratches: Mutex::new(HashSet::new()),
            sync_box: Mutex::new(Default::default()),
            tracker: Default::default(),
            daemon_kits,
            emphasis,
            awake: Mutex::new(Default::default()),
            remotes: Mutex::new(HashMap::new()),
            ssh_program: Mutex::new("ssh".into()),
            mac: Mutex::new(Default::default()),
            mac_program_override: Mutex::new(None),
            mac_boot_wait: Mutex::new(crate::svc::mac::BOOT_WAIT),
            mac_guest_ip_override: Mutex::new(None),
            sbx_agents: Mutex::new(HashMap::new()),
            remote_probes: Mutex::new(HashMap::new()),
            browser_grants: Mutex::new(HashMap::new()),
            browsing: Mutex::new(HashSet::new()),
            browser_allowing: tokio::sync::Mutex::new(()),
            voice: Mutex::new(Default::default()),
            jarvis: Mutex::new(jarvis),
            stats: Mutex::new(Default::default()),
            own_cpu: Mutex::new(Default::default()),
            cpu_probe: Mutex::new(crate::svc::stats::CpuProbe::Os),
            canvas: Mutex::new(Default::default()),
            tickets: Mutex::new(Default::default()),
            plan_ext: Mutex::new(Default::default()),
            remote_access,
            tests: Mutex::new(tests),
            tests_workers: Mutex::new(HashSet::new()),
            tests_machine: Mutex::new(Default::default()),
            tests_machine_free: tokio::sync::Notify::new(),
            tests_tick: tokio::sync::watch::channel(0).0,
            inbox: Mutex::new(inbox),
            inbox_seen: Mutex::new(HashMap::new()),
            inbox_wake: tokio::sync::Notify::new(),
            inbox_running: std::sync::atomic::AtomicBool::new(false),
            timings: Mutex::new(timings),
            accounts: crate::svc::accounts::Runtime::new(),
        });
        let mut sandboxes: Vec<String> = set_back.into_iter().map(|p| p.sandbox).collect();
        sandboxes.sort();
        sandboxes.dedup();
        for sb in sandboxes {
            app.persist_plans(&sb);
        }
        app
    }
}

/// Every sandbox's batches (`batches/<sandbox>.json`, a list), read with
/// [`sbxw_core::plans::parse_batches`]. A file that is not a list is
/// skipped whole; within one, a batch this build cannot read is skipped
/// alone, named by its id and the kind of error only (never its content):
/// its sandbox's other batches load.
pub(crate) fn load_batches(dir: &Path) -> Vec<sbxw_core::plans::Batch> {
    let mut out = Vec::new();
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("plans: skipping the batches of {}: {:?} error", p.display(), e.kind());
                continue;
            }
        };
        let Some((ok, bad)) = sbxw_core::plans::parse_batches(&text) else {
            tracing::warn!("plans: skipping the batches of {}: not a list of batches", p.display());
            continue;
        };
        for b in bad {
            // `<id>: <serde error>`: the id only, if it is one; an entry read
            // from a JSON value fails on its data, never its syntax.
            let id = b.split(": ").next().filter(|i| !i.is_empty() && i.len() <= 64 && i.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')).unwrap_or("(no valid id)");
            tracing::warn!("plans: skipping batch {id} of {}: this sbxw cannot read it (data error)", p.display());
        }
        out.extend(ok);
    }
    out
}

/// Plans written by this daemon or an older one (same file format). A file
/// that cannot be read costs its chips, never a thread.
/// Every sandbox's plans (`plans/<sandbox>.json`, a list). A file that is
/// not a list is skipped whole; within one, a plan this build cannot read
/// (written by a newer sbxw, a state it does not know) is skipped alone,
/// named by its id and the kind of error only: never its content, which a
/// parse error can quote. Its sandbox's other plans load.
fn load_plans(dir: &Path) -> Vec<Plan> {
    let mut out = Vec::new();
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let list = match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<Vec<serde_json::Value>>(&t).map_err(|e| e.to_string())) {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!("plans: skipping {}: {e}", p.display());
                continue;
            }
        };
        for v in list {
            let id = v.get("id").and_then(serde_json::Value::as_str).filter(|i| !i.is_empty() && i.len() <= 64 && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).unwrap_or("(no valid id)").to_string();
            match serde_json::from_value::<Plan>(v) {
                Ok(plan) => out.push(plan),
                Err(e) => tracing::warn!("plans: skipping plan {id} of {}: this sbxw cannot read it ({:?} error)", p.display(), e.classify()),
            }
        }
    }
    out
}

/// The plans' logs (`plans/team/<sandbox>.json`: `{plan id: log}`), for
/// their timelines. A file that cannot be read is skipped: the plans
/// themselves are elsewhere, and their timelines fall back to their state.
fn load_team_logs(dir: &Path) -> Vec<(String, sbxw_core::team::TeamLog)> {
    let mut out = Vec::new();
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        match std::fs::read_to_string(&p)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<std::collections::BTreeMap<String, sbxw_core::team::TeamLog>>(&t).map_err(|e| e.to_string()))
        {
            Ok(m) => out.extend(m),
            Err(e) => tracing::warn!("team logs: skipping {}: {e}", p.display()),
        }
    }
    out
}

impl App {
    /// The config a sandbox was brought up with: the snapshot its last
    /// bring-up recorded, never a fresh read of its `sbxw.toml`. The agent
    /// can edit that file; an edit takes effect only when a person next runs
    /// `sbxw up`. A record from before snapshots, or none at all, gets the
    /// daemon's own config. Local and remote sandboxes alike.
    pub async fn config_for(&self, sb: impl Into<sbxw_core::SandboxRef>) -> Config {
        let rec = self.store.get(sb.into());
        match rec.config_snapshot {
            Some(c) => Config { source: rec.config, ..*c },
            None => self.cfg.clone(),
        }
    }

    pub fn send(&self, ev: Event) {
        // A session that has not said which model it runs is sent with the
        // one sbxw started it with: every `session` event, from wherever.
        let ev = match ev {
            Event::Session(mut info) => {
                self.fill_model(&mut info);
                if info.ended {
                    self.history_ended(&info);
                }
                Event::Session(info)
            }
            other => other,
        };
        self.bus.send(ev);
    }

    pub fn start_background(self: &Arc<Self>) {
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                app.prune();
            }
        });
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(15));
            // A slow sbx (up to its timeout) delays the next pass, never bursts.
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                app.reconcile_sessions().await;
                app.flush_session_costs();
            }
        });
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(crate::svc::lead::TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                app.lead_tick().await;
            }
        });
        if !self.use_api_key {
            let app = self.clone();
            tokio::spawn(async move { app.poll_usage().await });
        }
        let app = self.clone();
        tokio::spawn(async move { app.poll_codex_usage().await });
        let app = self.clone();
        tokio::spawn(async move { app.poll_models().await });
        self.start_stats_ticker();
        self.start_keep_awake();
        self.start_board_listener();
        self.start_tickets_listener();
        self.start_tracker_sync();
        self.start_mac_lifecycle();
        self.tests_resume();
        self.inbox_start();
        self.warm_templates_at_start();
    }

    fn prune(self: &Arc<Self>) {
        let now = now_ms();
        // Owed outcomes handed on, reminders, then expired requests told.
        self.relay_tick();
        let dropped = self.relay_prune(now);
        if dropped > 0 {
            tracing::info!("relay: pruned {dropped} stale request(s)");
        }
        let (touched, pruned) = {
            let mut book = self.plans.lock().unwrap();
            let before: HashSet<String> = book.list().into_iter().map(|p| p.id).collect();
            let touched = book.prune(now, sbxw_core::plans::PRUNE_AFTER_MS);
            let after: HashSet<String> = book.list().into_iter().map(|p| p.id).collect();
            (touched, before.difference(&after).cloned().collect::<HashSet<String>>())
        };
        for sb in touched {
            self.persist_plans(&sb);
        }
        // A pruned plan's reviews go with it.
        self.reviews_drop_plans(&pruned);
        self.tests_prune();
    }

    /// Hook state of sandboxes `sbx ls` no longer reports running is dropped,
    /// with an `Exited` first — a sandbox stopped out of band sends no
    /// `SessionEnd` — and so is their Remote Control, for keep-awake.
    async fn reconcile_sessions(&self) {
        let mut running: Vec<String> = self.sbx.ls().await.into_iter().filter(|s| s.is_running()).map(|s| s.name).collect();
        // Remote hosts already in use: what runs there, by ref. One that
        // cannot be asked keeps its sessions — unreachable is not stopped.
        // An empty local list is a failed `sbx ls`, never "all gone":
        // nothing is reconciled then.
        if !running.is_empty() {
            for r in self.started_remotes() {
                let host = r.cfg.name.clone();
                let listed = match r.down_since() {
                    None => match r.sbx().await {
                        Ok(sbx) => sbx.ls().await,
                        Err(_) => vec![],
                    },
                    Some(_) => vec![],
                };
                if listed.is_empty() {
                    running.extend(self.store.names().into_iter().filter(|n| n.host == host).map(|n| n.to_string()));
                } else {
                    running.extend(listed.into_iter().filter(|s| s.is_running()).filter_map(|s| {
                        SandboxName::parse(&s.name).ok().map(|n| SandboxRef::new(host.clone(), n).to_string())
                    }));
                }
            }
        }
        self.keep_remote_running(&running);
        self.stats.lock().unwrap().set_running(&running);
        // A running Codex sandbox without the program that reports its
        // sessions is asked to start it, once per run.
        self.follow_tick(&running, now_ms()).await;
        let gone = self.agents.lock().unwrap().reconcile(&running, now_ms());
        for info in gone {
            tracing::info!("reconcile: dropped stale session of '{}' (sandbox gone)", info.sandbox);
            self.send(Event::Session(info));
        }
    }

    pub fn workspace(&self, name: &SandboxRef) -> Option<std::path::PathBuf> {
        self.store.workspace(name)
    }
}
