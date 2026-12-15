//! Batch CI: ONE CI branch and ONE Merge click for the done threads of
//! several approved split plans of one sandbox.
//!
//! A plan's own CI ([`super::ci`]) costs one battery per plan, and one
//! rebuild of each when main moves. A batch merges the done threads of one
//! or more plans, in the lead's order, at most [`MAX_BATCH_BRANCHES`]
//! branches, into one branch (`sbxw/ci-<batch id>`), runs their one shared
//! test command once on its tip, and the person's one click fast-forwards
//! main to that tested tip: every member plan becomes Merged to main at the
//! same commit, or none does. States, mirrored on each member plan's merge
//! (as a [`MergeState`], with `batch` set and no `ci` of its own):
//!
//! ```text
//! propose_batch ─▶ building ─┬─ conflict / error ─▶ failed
//!                            └▶ testing ─┬─ passed ─▶ passed ("Merged to CI")
//!                                        └─ failed ─▶ failed (attempts, failing tests, rerun alone, attribution)
//! passed ── main moved, a member's branch moved, a member closed/reopened ─▶ stale ── its turn ─▶ building
//! passed ── the click ─▶ merging ─┬─ fast-forward ─▶ merged (every member Merged to main)
//!                                 └─ refused ─▶ passed (the reason kept)
//! failed ── propose_batch again (a plan or thread left out) ─▶ replaced (the new batch starts fresh)
//! ```
//!
//! Where it lives: in the [`PlanBook`], beside the plans, so a transition
//! changes the batch and all its members under one lock (all or nothing);
//! on disk in a file of its own per sandbox ([`PlanBook::batches_of`],
//! [`parse_batches`]): a batch is no one plan's, and the plans' files keep
//! their shape. A plan in no batch is exactly as before.

use super::ci::{ci_branch, ci_worktree, Built, Ci, CiFailKind, CiFailure, CiStep, CiTests, MergeStatus, MERGED_TO_CI, MERGED_TO_MAIN};
use super::{clip, Merge, MergeResult, MergeState, Plan, PlanBook, PlanState, ThreadState, Variant};
use crate::team::{self, EventKind};
use crate::testq::{Outcome, PlanTests};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

/// Branches a batch merges, at most.
pub const MAX_BATCH_BRANCHES: usize = 5;
/// Changed files kept per merge step; past this the list says `more`.
pub const MAX_STEP_FILES: usize = 500;
/// Failing tests kept per failure.
pub const MAX_FAILED_TESTS: usize = 50;
/// Files kept per failing test.
pub const MAX_TEST_FILES: usize = 20;

/// A batch id: 128 bits, `b-` and hex, never a plan id (`p-`). The batch's
/// branch and worktree are [`ci_branch`] and [`ci_worktree`] of it, so the
/// CI scripts build a batch as they build a plan.
pub fn batch_id() -> String {
    format!("b-{}", crate::ids::random_hex(16))
}

/// One thread of a batch's merge order, with its plan.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq, Hash)]
pub struct BatchThread {
    pub plan: String,
    pub thread: String,
}

impl BatchThread {
    pub fn new(plan: &str, thread: &str) -> Self {
        BatchThread { plan: plan.into(), thread: thread.into() }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BatchState {
    /// The batch's CI branch is being built from main.
    Building,
    /// Built: the shared test command runs once on its tip.
    Testing,
    /// "Merged to CI": the click fast-forwards main to the tested tip.
    Passed,
    /// Was passed; main, a member's branch or a member plan changed since:
    /// waits its turn to be rebuilt, the whole batch.
    Stale,
    /// A conflict, an error, or the tests failed: nothing reached main.
    Failed,
    Merging,
    /// Every member is Merged to main at the tested tip.
    Merged,
    /// The person abandoned it, or every member plan was closed.
    Abandoned,
    /// A failed batch the lead proposed again (`replaced_by`): its plans
    /// are free, the new batch keeps nothing of its run.
    Replaced,
}

impl BatchState {
    /// What a member plan's merge says while in this batch.
    pub fn merge_state(self) -> MergeState {
        match self {
            BatchState::Building => MergeState::CiBuilding,
            BatchState::Testing => MergeState::CiTesting,
            BatchState::Passed => MergeState::MergedCi,
            BatchState::Stale => MergeState::CiStale,
            BatchState::Failed | BatchState::Replaced => MergeState::CiFailed,
            BatchState::Merging => MergeState::Merging,
            BatchState::Merged => MergeState::Merged,
            BatchState::Abandoned => MergeState::Abandoned,
        }
    }

    /// Holds its plans: none of them may be in another batch or have a CI
    /// run of its own.
    pub fn is_open(self) -> bool {
        !matches!(self, BatchState::Merged | BatchState::Abandoned | BatchState::Replaced)
    }

    fn word(self) -> &'static str {
        match self {
            BatchState::Building => "building",
            BatchState::Testing => "testing",
            BatchState::Passed => "Merged to CI",
            BatchState::Stale => "waiting to be rebuilt",
            BatchState::Failed => "failed",
            BatchState::Merging => "merging",
            BatchState::Merged => "Merged to main",
            BatchState::Abandoned => "abandoned",
            BatchState::Replaced => "replaced",
        }
    }
}

/// The files a thread's merge step changed in the batch's branch (what
/// `git diff --name-only <before>..<step commit>` names): what a failure
/// is attributed by.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq, Default)]
pub struct StepFiles {
    pub thread: String,
    pub files: Vec<String>,
    /// The step changed more files than are kept ([`MAX_STEP_FILES`]):
    /// the list is not the whole of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

/// A failing test as the test command reported it, with the result of
/// running it again alone (`None`: not rerun).
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq, Default)]
pub struct FailedTestIn {
    pub name: String,
    /// The files it concerns (its own file, the files of its failure).
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub alone: Option<Outcome>,
}

/// A failing test of a batch, attributed or not.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct FailedTest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Run again alone: passed (possibly flaky, said so, never hidden),
    /// failed (a real failure), or could not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alone: Option<Outcome>,
    /// The one thread whose merge step changed the files it concerns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributed: Option<BatchThread>,
    /// Why it is not attributed, when it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

impl FailedTest {
    /// Its rerun alone, in words.
    pub fn alone_words(&self) -> &'static str {
        match self.alone {
            Some(Outcome::Passed) => "passed alone: possibly flaky",
            Some(Outcome::Failed) => "failed alone: a real failure",
            Some(Outcome::TimedOut) => "timed out alone",
            Some(Outcome::Error) => "could not be run alone",
            None => "not run alone",
        }
    }
}

/// A batch: its order, its shared test command, its one CI run.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Batch {
    pub id: String,
    pub sandbox: String,
    /// The merge order, across plans.
    pub order: Vec<BatchThread>,
    #[serde(default)]
    pub note: String,
    /// The one approved test command and time limit its plans share.
    pub tests: PlanTests,
    pub state: BatchState,
    /// Its branch, build and tests, as a plan's CI run.
    pub ci: Ci,
    /// The files each merge step of the current build changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StepFiles>,
    /// The current failure's failing tests, when the command reported them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_tests: Vec<FailedTest>,
    /// The lead flagged its plan risky: it is the batch's only plan.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub risky: bool,
    /// The failed batches this one was proposed in place of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// A member plan changed while the batch was built or tested: when it
    /// passes, it is stale with this reason, and rebuilt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_pending: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abandoned_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_ms: Option<u64>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

impl Batch {
    /// Its plans, in the order they first come in the merge order.
    pub fn plans(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for t in &self.order {
            if !out.contains(&t.plan) {
                out.push(t.plan.clone());
            }
        }
        out
    }

    /// Plan `plan`'s threads in the batch, in order.
    pub fn threads_of(&self, plan: &str) -> Vec<String> {
        self.order.iter().filter(|t| t.plan == plan).map(|t| t.thread.clone()).collect()
    }

    /// The plan thread `thread` is merged for.
    pub fn plan_of(&self, thread: &str) -> Option<&str> {
        self.order.iter().find(|t| t.thread == thread).map(|t| t.plan.as_str())
    }

    fn entry(&self, thread: &str) -> BatchThread {
        BatchThread::new(self.plan_of(thread).unwrap_or("?"), thread)
    }
}

/// Batches as read back from their file, entry by entry: one that does not
/// parse is left out (and named in the second list) rather than costing
/// the others. `None` when the text is not a JSON list.
pub fn parse_batches(text: &str) -> Option<(Vec<Batch>, Vec<String>)> {
    let list: Vec<serde_json::Value> = serde_json::from_str(text).ok()?;
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for v in list {
        let id = v.get("id").and_then(|i| i.as_str()).unwrap_or("(no id)").chars().take(64).collect::<String>();
        match serde_json::from_value::<Batch>(v) {
            Ok(b) => ok.push(b),
            Err(e) => bad.push(format!("{id}: {e}")),
        }
    }
    Some((ok, bad))
}

/// What attributes a failure concerning `files` to a thread: the one
/// thread whose merge step changed any of them. Never a guess: none, two,
/// or a step whose list is incomplete leave it unattributed, saying why.
pub fn attribute(files: &[String], steps: &[StepFiles]) -> Result<String, String> {
    if files.is_empty() {
        return Err("the test command named no file for it".into());
    }
    let hit: Vec<&StepFiles> = steps.iter().filter(|s| s.files.iter().any(|f| files.contains(f))).collect();
    let unknown: Vec<&StepFiles> = steps.iter().filter(|s| s.more && !hit.iter().any(|h| h.thread == s.thread)).collect();
    let names = |v: &[&StepFiles]| v.iter().map(|s| format!("sbxw/{}", s.thread)).collect::<Vec<_>>().join(" and ");
    match hit.as_slice() {
        [one] if unknown.is_empty() => Ok(one.thread.clone()),
        [_] => Err(format!("{} changed more files than sbxw keeps, so it may have changed them too", names(&unknown))),
        [] if unknown.is_empty() => Err(format!("no thread of the batch changed {}", files.join(", "))),
        [] => Err(format!("no thread's kept list names {}, and {} changed more files than sbxw keeps", files.join(", "), names(&unknown))),
        many => Err(format!("{} all changed {}", names(many), files.join(", "))),
    }
}

/// The daemon's check that CI applies to a plan's threads (they work in
/// the workspace's repository, the one the test queue tests).
pub type CiApplies = dyn Fn(&Plan, &[String]) -> Result<(), String>;

/// A plan's own CI run a batch proposal replaced: the daemon takes its job
/// back and removes its branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedCi {
    pub plan: String,
    pub branch: String,
    pub job: Option<String>,
}

/// What [`PlanBook::propose_batch`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchProposed {
    pub batch: Batch,
    /// The member plans, their merge now the batch's.
    pub plans: Vec<Plan>,
    pub dropped: Vec<DroppedCi>,
    /// The failed batches it replaces (their branches to remove).
    pub replaced: Vec<Batch>,
}

/// A batch after a transition, and its member plans as they now are.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchChange {
    pub batch: Batch,
    pub plans: Vec<Plan>,
}

/// The next rebuild of a sandbox, plans' own CI runs and batches together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rebuild {
    Plan(String),
    Batch(String),
}

fn short(c: &str) -> &str {
    &c[..c.len().min(7)]
}

/// The status of a member plan's merge, for [`super::merge_status`]: the
/// click is the batch's, never the plan's.
pub(super) fn member_status(m: &Merge, batch: &str) -> MergeStatus {
    let branch = ci_branch(batch);
    let (word, detail): (&'static str, String) = match m.state {
        MergeState::CiBuilding => ("Building the batch's CI branch", format!("In batch {batch}: merging its threads into {branch}")),
        MergeState::CiTesting => ("Testing the batch's CI branch", format!("In batch {batch}: the tests run on {branch}")),
        MergeState::MergedCi => (MERGED_TO_CI, format!("In batch {batch}: tests passed on {branch}; the batch's Merge takes this plan with the others")),
        MergeState::CiStale => ("Batch rebuild waits", format!("In batch {batch}: {branch} waits to be rebuilt")),
        MergeState::CiFailed => ("CI failed", format!("Batch {batch} failed: nothing reached main")),
        MergeState::Merging => ("Merging", format!("Batch {batch} is merging")),
        MergeState::Merged => (MERGED_TO_MAIN, format!("Merged to main with batch {batch}, at the tested tip of {branch}")),
        MergeState::Abandoned => ("Merge abandoned", format!("Batch {batch} was abandoned: nothing was merged")),
        MergeState::Proposed | MergeState::Failed => ("Merge proposed", format!("In batch {batch}")),
    };
    let why_not = (!matches!(m.state, MergeState::Merged | MergeState::Abandoned)).then(|| format!("the Merge of batch {batch} merges this plan with the others in it, all or nothing"));
    MergeStatus { word, detail, can_merge: false, why_not, ci: true, batch: Some(batch.to_string()) }
}

/// The status of a batch, in words a screen and the lead read as they are.
pub fn batch_status(b: &Batch) -> MergeStatus {
    let branch = &b.ci.branch;
    let base = b.ci.base_branch.clone().unwrap_or_else(|| "main".into());
    let tip = b.ci.tip.as_deref().map(short).unwrap_or("?");
    let plans = b.plans().join(", ");
    let s = |word, detail: String, can_merge, why_not: Option<String>| MergeStatus { word, detail, can_merge, why_not, ci: true, batch: Some(b.id.clone()) };
    let one_at_a_time = "One rebuild runs at a time, the oldest first, so this one waits its turn";
    match b.state {
        BatchState::Building => s("Building the batch's CI branch", format!("Merging the threads of {plans} into {branch}"), false, Some(match b.ci.rebuilt_because.as_deref() {
            Some(r) => format!("{r}: sbxw rebuilds {branch} on {base} and tests it again; Merge comes back when it passes"),
            None => format!("sbxw is building {branch} from {base}; the tests run next, then Merge is offered"),
        })),
        BatchState::Testing => s("Testing the batch's CI branch", format!("The plans' tests run on {branch} at {tip}"), false, Some("Merge is offered when they pass".into())),
        BatchState::Passed => {
            let mut detail = match b.ci.click_refused.as_deref() {
                Some(e) => format!("Tests passed on {branch} at {tip}. The last Merge was refused: {e}"),
                None => format!("Tests passed on {branch} at {tip}: Merge fast-forwards {base} to exactly that commit, for {plans} at once"),
            };
            if let Some(n) = super::skipped_line(&b.ci) {
                detail.push_str(&format!(". {n}"));
            }
            s(MERGED_TO_CI, detail, true, None)
        }
        BatchState::Stale => {
            let why = b.ci.stale_because.clone().unwrap_or_else(|| format!("{base} moved since {branch} was built"));
            s("Batch rebuild waits", format!("{MERGED_TO_CI} on what has changed since"), false, Some(format!("{why}: sbxw rebuilds {branch} and tests it again before Merge is offered. {one_at_a_time}")))
        }
        BatchState::Failed => {
            let detail = match b.ci.failure.as_ref() {
                Some(f) if f.kind == CiFailKind::Conflict => format!("sbxw/{} conflicts in {}: nothing reached {base}, no tests ran", f.thread.as_deref().unwrap_or("?"), if f.files.is_empty() { "?".into() } else { f.files.join(", ") }),
                Some(f) if f.kind == CiFailKind::Tests => format!("The tests {} on {branch}: nothing reached {base}", f.text),
                Some(f) => format!("{branch} could not be built: {}", f.text),
                None => format!("{branch} failed: nothing reached {base}"),
            };
            s("CI failed", detail, false, Some("the lead proposes the batch again, with the failing plan or thread left out or fixed".into()))
        }
        BatchState::Merging => s("Merging", format!("Merging into {base}"), false, Some("the merge is running".into())),
        BatchState::Merged => s(MERGED_TO_MAIN, format!("{base} is now the tested tip of {branch}, for {plans}"), false, None),
        BatchState::Abandoned => s("Merge abandoned", "The batch was abandoned: nothing was merged".into(), false, None),
        BatchState::Replaced => s("Replaced", format!("Proposed again as batch {}", b.replaced_by.as_deref().unwrap_or("?")), false, None),
    }
}

impl PlanBook {
    /// Batches read back from disk. A member plan whose merge names a batch
    /// that did not come back (its file lost or unreadable, a downgrade and
    /// back) and is not over is set back to abandoned, said on its log: the
    /// lead proposes it again; it is never left waiting on nothing.
    /// Returns the plans set back.
    pub fn load_batches(&mut self, batches: impl IntoIterator<Item = Batch>, now: u64) -> Vec<Plan> {
        for b in batches {
            if b.state.is_open() || b.plans().iter().any(|p| self.plans.contains_key(p)) {
                self.batches.insert(b.id.clone(), b);
            }
        }
        let orphans: Vec<(String, String)> = self
            .plans
            .values()
            .filter_map(|p| {
                let m = p.merge.as_ref()?;
                let id = m.batch.as_deref()?;
                let over = matches!(m.state, MergeState::Merged | MergeState::Abandoned);
                (!over && !self.batches.contains_key(id)).then(|| (p.id.clone(), id.to_string()))
            })
            .collect();
        let mut out = Vec::new();
        for (pid, bid) in orphans {
            let Ok(p) = self.mutate(&pid, now, |p| {
                let m = p.merge.as_mut().expect("merge");
                m.state = MergeState::Abandoned;
                m.abandoned_ms = Some(now);
                Ok(())
            }) else {
                continue;
            };
            let text = format!("batch {bid} was not found when sbxw started: nothing of it reached main; the lead proposes the merge again");
            self.note(&pid, now, EventKind::MergeAbandoned, team::SBXW, Some(team::LEAD), Some(&text), json!({ "batch": bid }));
            out.push(p);
        }
        out
    }

    /// Batch `id`.
    pub fn batch(&self, id: &str) -> Option<&Batch> {
        self.batches.get(id)
    }

    /// `sandbox`'s batches, oldest first: what is written to its file.
    pub fn batches_of(&self, sandbox: &str) -> Vec<Batch> {
        let mut out: Vec<Batch> = self.batches.values().filter(|b| b.sandbox == sandbox).cloned().collect();
        out.sort_by(|a, b| a.created_ms.cmp(&b.created_ms).then(a.id.cmp(&b.id)));
        out
    }

    /// The open batch plan `plan` is in.
    pub fn open_batch_of(&self, plan: &str) -> Option<&Batch> {
        self.batches.values().find(|b| b.state.is_open() && b.order.iter().any(|t| t.plan == plan))
    }

    /// Batches building or waiting on their tests: what the daemon picks
    /// up after a restart.
    pub fn batch_in_flight(&self) -> Vec<(String, BatchState, u32)> {
        self.batches.values().filter(|b| matches!(b.state, BatchState::Building | BatchState::Testing)).map(|b| (b.id.clone(), b.state, b.ci.run)).collect()
    }

    /// The lead proposes batch `id` of `sandbox`: the threads of `order`
    /// (each with its plan, at most [`MAX_BATCH_BRANCHES`]) merged into one
    /// CI branch and tested once with the plans' one test command. Every
    /// plan must be one CI applies to (split, an approved test command,
    /// `applies`: the daemon's check of where its threads work), all with
    /// the same command and time limit; a plan flagged `risky` goes alone.
    /// A plan's own CI run is replaced ([`BatchProposed::dropped`]), a
    /// failed batch of its plans too ([`BatchState::Replaced`]).
    #[allow(clippy::too_many_arguments)]
    pub fn propose_batch(
        &mut self,
        id: String,
        sandbox: &str,
        order: Vec<BatchThread>,
        note: &str,
        risky: &[String],
        applies: &CiApplies,
        now: u64,
    ) -> Result<BatchProposed, String> {
        if order.is_empty() {
            return Err("name the threads to merge, in order, each with its plan".into());
        }
        if order.len() > MAX_BATCH_BRANCHES {
            return Err(format!("a batch merges at most {MAX_BATCH_BRANCHES} branches; this one names {}: put the rest in a later batch", order.len()));
        }
        if self.batches.contains_key(&id) {
            return Err(format!("batch {id} exists already"));
        }
        let mut seen: HashMap<&str, &str> = HashMap::new();
        for t in &order {
            if let Some(other) = seen.insert(t.thread.as_str(), t.plan.as_str()) {
                return Err(if other == t.plan {
                    format!("thread {:?} of plan {} is named twice", t.thread, t.plan)
                } else {
                    format!("thread {:?} is named for plans {other} and {}: one branch sbxw/{} cannot be merged for two plans", t.thread, t.plan, t.thread)
                });
            }
        }
        let batch = Batch {
            id: id.clone(),
            sandbox: sandbox.to_string(),
            order,
            note: clip(note),
            tests: PlanTests { command: String::new(), timeout_minutes: 0 },
            state: BatchState::Building,
            ci: Ci { branch: ci_branch(&id), worktree: ci_worktree(&id), run: 1, builds: 1, ..Default::default() },
            steps: vec![],
            failed_tests: vec![],
            risky: false,
            replaces: vec![],
            replaced_by: None,
            stale_pending: None,
            abandoned_ms: None,
            merged_ms: None,
            created_ms: now,
            updated_ms: now,
        };
        let plan_ids = batch.plans();
        if let Some(r) = plan_ids.iter().find(|p| risky.contains(p)) {
            if plan_ids.len() > 1 {
                return Err(format!("plan {r} is flagged risky: it goes in a batch alone"));
            }
        }
        let mut tests: Option<(String, PlanTests)> = None;
        let mut replaces: Vec<String> = Vec::new();
        for pid in &plan_ids {
            let plan = self.led(pid, sandbox)?;
            let cannot = |why: String| format!("plan {pid} cannot be batched: {why}");
            if plan.state != PlanState::Approved {
                return Err(cannot("it is not approved".into()));
            }
            if plan.variant != Variant::Split {
                return Err(cannot("a shared plan merges its one branch".into()));
            }
            let Some(t) = plan.approved_tests.clone() else { return Err(cannot("it has no approved test command, so CI does not apply to it".into())) };
            match &tests {
                None => tests = Some((pid.clone(), t)),
                Some((first, ft)) if *ft != t => {
                    return Err(format!(
                        "plans {first} and {pid} cannot be batched together: a batch runs one test command with one time limit, and theirs differ \
                         ({:?}, {} min; {:?}, {} min)",
                        ft.command, ft.timeout_minutes, t.command, t.timeout_minutes
                    ))
                }
                Some(_) => {}
            }
            let names = batch.threads_of(pid);
            let merged = plan.merged_threads();
            for n in &names {
                match plan.threads.iter().find(|t| &t.name == n) {
                    None => return Err(format!("{n:?} is not a thread of plan {pid}")),
                    Some(t) if t.state != ThreadState::Done => return Err(format!("thread {n:?} of plan {pid} is not done (it is {:?}); propose the batch once it is", t.state).to_lowercase()),
                    Some(_) if merged.contains(n.as_str()) => return Err(format!("thread {n:?} of plan {pid} is already merged; leave it out")),
                    Some(_) => {}
                }
            }
            applies(plan, &names).map_err(cannot)?;
            if let Some(m) = &plan.merge {
                if m.state == MergeState::Merging {
                    return Err(format!("plan {pid} is merging: wait for the merge to end"));
                }
                if m.state == MergeState::CiBuilding && m.ci.is_some() {
                    return Err(format!("the CI branch of plan {pid} is being built: propose the batch once it is built (plan_status says when)"));
                }
            }
            if let Some(b) = self.open_batch_of(pid) {
                if b.state != BatchState::Failed {
                    return Err(format!("plan {pid} is already in batch {} ({}): a plan is in one batch at a time", b.id, b.state.word()));
                }
                if !replaces.contains(&b.id) {
                    replaces.push(b.id.clone());
                }
            }
        }
        let (_, tests) = tests.expect("one plan at least");
        let batch = Batch { tests, risky: plan_ids.iter().any(|p| risky.contains(p)), replaces: replaces.clone(), ..batch };
        let mut replaced = Vec::new();
        for r in &replaces {
            if let Some(b) = self.batches.get_mut(r) {
                b.state = BatchState::Replaced;
                b.replaced_by = Some(id.clone());
                b.updated_ms = now;
                replaced.push(b.clone());
            }
        }
        let mut plans = Vec::new();
        let mut dropped = Vec::new();
        for pid in &plan_ids {
            let threads = batch.threads_of(pid);
            let p = self.mutate(pid, now, |p| {
                if let Some(m) = p.merge.as_ref() {
                    let own_open = m.ci.is_some() && !matches!(m.state, MergeState::Merged | MergeState::Abandoned);
                    if let (true, Some(c)) = (own_open, m.ci.as_ref()) {
                        dropped.push(DroppedCi { plan: pid.clone(), branch: c.branch.clone(), job: c.job.clone() });
                    }
                }
                if let Some(m) = p.merge.take().filter(|m| m.results.iter().any(|r| r.ok)) {
                    p.earlier_merges.push(m);
                }
                p.merge = Some(Merge {
                    order: threads,
                    note: batch.note.clone(),
                    state: MergeState::CiBuilding,
                    base: None,
                    results: vec![],
                    distillate: vec![],
                    abandoned_ms: None,
                    ci: None,
                    batch: Some(id.clone()),
                    chapters: vec![],
                });
                Ok(())
            })?;
            plans.push(p);
        }
        self.batches.insert(id.clone(), batch.clone());
        for p in &plans {
            let m = p.merge.as_ref().expect("just proposed");
            let data = json!({ "order": m.order, "batch": id, "plans": plan_ids, "ci": batch.ci.branch, "replaces": replaces });
            self.note(&p.id, now, EventKind::MergeProposed, team::LEAD, Some(team::USER), Some(&m.note), data);
        }
        Ok(BatchProposed { batch, plans, dropped, replaced })
    }

    /// Every member plan's merge set to what the batch is, as of `now`.
    fn mirror(&mut self, b: &Batch, now: u64) -> Vec<Plan> {
        let mut out = Vec::new();
        for pid in b.plans() {
            let Some(p) = self.plans.get_mut(&pid) else { continue };
            let Some(m) = p.merge.as_mut().filter(|m| m.batch.as_deref() == Some(b.id.as_str())) else { continue };
            m.state = b.state.merge_state();
            if b.state == BatchState::Abandoned {
                m.abandoned_ms = b.abandoned_ms;
            }
            if let Some(base) = &b.ci.base_branch {
                m.base = Some(base.clone());
            }
            p.updated_ms = now;
            out.push(p.clone());
        }
        out
    }

    fn batch_mutate<F>(&mut self, id: &str, now: u64, f: F) -> Result<BatchChange, String>
    where
        F: FnOnce(&mut Batch) -> Result<(), String>,
    {
        let b = self.batches.get_mut(id).ok_or_else(|| format!("no batch '{id}'"))?;
        f(b)?;
        b.updated_ms = now;
        let b = b.clone();
        let plans = self.mirror(&b, now);
        Ok(BatchChange { batch: b, plans })
    }

    /// Run `run` of batch `id`, in one of `want`, changed by `f`.
    fn batch_step<F>(&mut self, id: &str, run: u32, want: &[BatchState], now: u64, f: F) -> Result<BatchChange, String>
    where
        F: FnOnce(&mut Batch) -> Result<(), String>,
    {
        self.batch_mutate(id, now, |b| {
            if b.ci.run != run {
                return Err(format!("the CI run {run} of batch {id} is no longer the current one"));
            }
            if !want.contains(&b.state) {
                return Err(format!("batch {id} is {}", b.state.word()));
            }
            f(b)
        })
    }

    fn batch_note(&mut self, b: &Batch, now: u64, step: &str, text: &str, mut data: serde_json::Value) {
        data["step"] = step.into();
        data["batch"] = b.id.clone().into();
        data["state"] = json!(b.state);
        data["status"] = batch_status(b).word.into();
        for pid in b.plans() {
            self.note(&pid, now, EventKind::CiStep, team::SBXW, None, Some(text), data.clone());
        }
    }

    /// The batch's CI branch is built: on to the tests. `steps`: the files
    /// each thread's merge step changed.
    pub fn batch_built(&mut self, id: &str, run: u32, built: Built, steps: Vec<StepFiles>, now: u64) -> Result<BatchChange, String> {
        let c = self.batch_step(id, run, &[BatchState::Building], now, |b| {
            b.ci.base_branch = Some(built.base_branch.clone());
            b.ci.base = Some(built.base.clone());
            b.ci.tip = Some(built.tip.clone());
            b.ci.merged = built.merged.clone();
            b.ci.skipped = built.skipped.clone();
            b.steps = steps
                .into_iter()
                .map(|mut s| {
                    if s.files.len() > MAX_STEP_FILES {
                        s.files.truncate(MAX_STEP_FILES);
                        s.more = true;
                    }
                    s
                })
                .collect();
            b.state = BatchState::Testing;
            Ok(())
        })?;
        let text = format!("{} built at {} on {}", c.batch.ci.branch, short(&built.tip), short(&built.base));
        self.batch_note(&c.batch, now, "built", &text, json!({ "run": run, "tip": built.tip, "base": built.base }));
        Ok(c)
    }

    /// The threads merged before one conflicted: kept for the lead's line.
    pub fn batch_partial(&mut self, id: &str, run: u32, merged: Vec<CiStep>, now: u64) -> Result<BatchChange, String> {
        self.batch_step(id, run, &[BatchState::Building], now, |b| {
            b.ci.merged = merged;
            Ok(())
        })
    }

    /// The test job on the batch's tip.
    pub fn batch_job(&mut self, id: &str, run: u32, job: &str, now: u64) -> Result<BatchChange, String> {
        self.batch_step(id, run, &[BatchState::Testing], now, |b| {
            b.ci.job = Some(job.to_string());
            Ok(())
        })
    }

    /// The batch's branch could not be built (a conflict, an error), or its
    /// tests could not be queued: nothing reached main.
    pub fn batch_failed(&mut self, id: &str, run: u32, failure: CiFailure, now: u64) -> Result<BatchChange, String> {
        let text = failure.text.clone();
        let data = json!({ "run": run, "kind": failure.kind, "thread": failure.thread, "files": failure.files });
        let c = self.batch_step(id, run, &[BatchState::Building, BatchState::Testing], now, |b| {
            b.ci.failure = Some(failure);
            b.stale_pending = None;
            b.state = BatchState::Failed;
            Ok(())
        })?;
        self.batch_note(&c.batch, now, "failed", &text, data);
        Ok(c)
    }

    /// The tests came back on the batch's tip: passed is Merged to CI (or
    /// stale, when a member changed meanwhile), anything else failed, with
    /// the failing tests the command reported, each with its rerun alone
    /// and attributed by the merge steps' files.
    pub fn batch_tested(&mut self, id: &str, run: u32, tests: CiTests, failed: Vec<FailedTestIn>, now: u64) -> Result<BatchChange, String> {
        let passed = tests.outcome == Outcome::Passed;
        let word = tests.outcome.word();
        let data = json!({ "run": run, "job": tests.job, "outcome": tests.outcome, "reused": tests.reused, "failed_tests": failed.len() });
        let c = self.batch_step(id, run, &[BatchState::Testing], now, |b| {
            if passed {
                b.ci.passed_ms = Some(now);
                b.ci.failure = None;
                b.failed_tests.clear();
                match b.stale_pending.take() {
                    Some(why) => {
                        b.ci.main_now = b.ci.base.clone();
                        b.ci.stale_because = Some(why);
                        b.state = BatchState::Stale;
                    }
                    None => b.state = BatchState::Passed,
                }
            } else {
                b.ci.failure = Some(CiFailure { kind: CiFailKind::Tests, thread: None, files: vec![], text: word.to_string() });
                b.failed_tests = failed
                    .into_iter()
                    .take(MAX_FAILED_TESTS)
                    .map(|t| {
                        let files: Vec<String> = t.files.into_iter().take(MAX_TEST_FILES).collect();
                        let (attributed, why_not) = match attribute(&files, &b.steps) {
                            Ok(th) => (Some(b.entry(&th)), None),
                            Err(e) => (None, Some(e)),
                        };
                        FailedTest { name: t.name, files, alone: t.alone, attributed, why_not }
                    })
                    .collect();
                b.stale_pending = None;
                b.state = BatchState::Failed;
            }
            b.ci.tests = Some(tests);
            Ok(())
        })?;
        let b = &c.batch;
        let text = match b.state {
            BatchState::Passed => format!("{MERGED_TO_CI}: tests passed on {} at {}", b.ci.branch, b.ci.tip.as_deref().map(short).unwrap_or("?")),
            BatchState::Stale => format!("tests passed on {}, but {}: it waits to be rebuilt", b.ci.branch, b.ci.stale_because.as_deref().unwrap_or("?")),
            _ => format!("CI failed: the tests {word} on {}", b.ci.branch),
        };
        let b = b.clone();
        self.batch_note(&b, now, if passed { "passed" } else { "failed" }, &text, data);
        Ok(c)
    }

    /// Main is at `main_now`, or (`because`) a member's branch moved: a
    /// passed batch waits its turn to be rebuilt, the whole of it.
    pub fn batch_stale(&mut self, id: &str, main_now: &str, because: Option<&str>, now: u64) -> Result<BatchChange, String> {
        let run = self.batch(id).map(|b| b.ci.run).unwrap_or(0);
        let c = self.batch_step(id, run, &[BatchState::Passed], now, |b| {
            b.ci.main_now = Some(main_now.to_string());
            b.ci.stale_because = because.map(str::to_string);
            b.state = BatchState::Stale;
            Ok(())
        })?;
        let text = match because {
            Some(w) => format!("{w}: the batch's CI branch waits to be rebuilt"),
            None => "main moved: the batch's CI branch waits to be rebuilt".into(),
        };
        self.batch_note(&c.batch, now, "stale", &text, json!({ "run": run, "main": main_now, "because": because }));
        Ok(c)
    }

    /// Member plan `plan` changed (`why`: closed, reopened): its open
    /// batch is stale and rebuilt, the whole of it; one building or testing
    /// is stale once it passes. When every member plan is closed, nobody
    /// is left to merge it: abandoned. `None`: in no batch at work.
    pub fn batch_member_changed(&mut self, plan: &str, why: &str, now: u64) -> Option<BatchChange> {
        let b = self.open_batch_of(plan)?.clone();
        let all_closed = b.plans().iter().all(|p| self.plans.get(p).is_none_or(|p| p.closed || p.dismissed));
        if all_closed && !matches!(b.state, BatchState::Building | BatchState::Merging) {
            return self.abandon_batch_by(&b.id, team::SBXW, "every plan of the batch was closed: nothing of it reached main", now).ok();
        }
        let joined = |old: Option<&str>| match old {
            Some(o) if !o.contains(why) => format!("{o}; {why}"),
            Some(o) => o.to_string(),
            None => why.to_string(),
        };
        match b.state {
            BatchState::Passed => {
                let main = b.ci.base.clone().unwrap_or_default();
                self.batch_stale(&b.id, &main, Some(why), now).ok()
            }
            BatchState::Stale => self
                .batch_mutate(&b.id, now, |b| {
                    b.ci.stale_because = Some(joined(b.ci.stale_because.as_deref()));
                    Ok(())
                })
                .ok(),
            BatchState::Building | BatchState::Testing => self
                .batch_mutate(&b.id, now, |b| {
                    b.stale_pending = Some(joined(b.stale_pending.as_deref()));
                    Ok(())
                })
                .ok(),
            _ => None,
        }
    }

    /// A rebuild of batch `id` on main at `main_now`: its turn after it was
    /// stale, or one under way when main moved again (coalesced: that run
    /// is dropped). The new run keeps nothing of the old one but its order.
    pub fn batch_rebuild(&mut self, id: &str, main_now: &str, now: u64) -> Result<(BatchChange, u32), String> {
        let run = self.batch(id).map(|b| b.ci.run).unwrap_or(0);
        let c = self.batch_step(id, run, &[BatchState::Stale, BatchState::Building, BatchState::Testing], now, |b| {
            let c = &b.ci;
            let was = c.base.as_deref().map(short).unwrap_or("?").to_string();
            let mut because = match c.stale_because.clone() {
                Some(w) if c.base.as_deref() == Some(main_now) => w,
                Some(w) => format!("{w}, and main moved from {was} to {}", short(main_now)),
                None => format!("main moved from {was} to {}", short(main_now)),
            };
            if let Some(p) = b.stale_pending.take() {
                because = format!("{because}; {p}");
            }
            b.ci = Ci {
                branch: c.branch.clone(),
                worktree: c.worktree.clone(),
                run: c.run + 1,
                builds: c.builds + 1,
                rebuilt_because: Some(because),
                base_branch: c.base_branch.clone(),
                passed_ms: c.passed_ms,
                ..Default::default()
            };
            b.steps.clear();
            b.failed_tests.clear();
            b.state = BatchState::Building;
            Ok(())
        })?;
        let new_run = c.batch.ci.run;
        let text = format!("{}: rebuilding {}", c.batch.ci.rebuilt_because.as_deref().unwrap_or(""), c.batch.ci.branch);
        let b = c.batch.clone();
        self.batch_note(&b, now, "rebuild", &text, json!({ "run": new_run, "main": main_now }));
        Ok((c, new_run))
    }

    /// A run cut short by a daemon restart: built again as the next run.
    pub fn batch_restart(&mut self, id: &str, run: u32, now: u64) -> Result<BatchChange, String> {
        self.batch_step(id, run, &[BatchState::Building, BatchState::Testing], now, |b| {
            let c = &b.ci;
            b.ci = Ci { branch: c.branch.clone(), worktree: c.worktree.clone(), run: c.run + 1, builds: c.builds, rebuilt_because: c.rebuilt_because.clone(), base_branch: c.base_branch.clone(), passed_ms: c.passed_ms, ..Default::default() };
            b.steps.clear();
            b.failed_tests.clear();
            b.state = BatchState::Building;
            Ok(())
        })
    }

    /// The person clicked the batch's Merge. All or nothing: refused unless
    /// every member plan is still approved and still waits on this batch.
    pub fn batch_start_merge(&mut self, id: &str, now: u64) -> Result<BatchChange, String> {
        let b = self.batch(id).ok_or_else(|| format!("no batch '{id}'"))?;
        if b.state != BatchState::Passed {
            let st = batch_status(b);
            return Err(format!("batch {id} cannot be merged yet: {}", st.why_not.unwrap_or(st.detail)));
        }
        for pid in b.plans() {
            let ok = self.plans.get(&pid).is_some_and(|p| {
                p.state == PlanState::Approved && p.merge.as_ref().is_some_and(|m| m.batch.as_deref() == Some(id) && m.state == MergeState::MergedCi)
            });
            if !ok {
                return Err(format!("plan {pid} no longer waits on batch {id}: nothing was merged"));
            }
        }
        let c = self.batch_mutate(id, now, |b| {
            b.ci.click_refused = None;
            b.state = BatchState::Merging;
            Ok(())
        })?;
        for p in &c.plans {
            let m = p.merge.as_ref().expect("member");
            self.note(&p.id, now, EventKind::MergeStarted, team::USER, None, None, json!({ "order": m.order, "base": m.base, "batch": id }));
        }
        Ok(c)
    }

    /// The click was refused before anything moved: the batch is Merged to
    /// CI again, the reason kept.
    pub fn batch_click_refused(&mut self, id: &str, why: &str, now: u64) -> Result<BatchChange, String> {
        let run = self.batch(id).map(|b| b.ci.run).unwrap_or(0);
        self.batch_step(id, run, &[BatchState::Merging], now, |b| {
            b.ci.click_refused = Some(why.to_string());
            b.state = BatchState::Passed;
            Ok(())
        })
    }

    /// Main was fast-forwarded to the batch's tested tip: every member plan
    /// is Merged to main at once, each thread with its result (`landed`:
    /// what the fast-forward said).
    pub fn batch_merged(&mut self, id: &str, landed: &str, now: u64) -> Result<BatchChange, String> {
        let run = self.batch(id).map(|b| b.ci.run).unwrap_or(0);
        let c = self.batch_step(id, run, &[BatchState::Merging], now, |b| {
            b.merged_ms = Some(now);
            b.state = BatchState::Merged;
            Ok(())
        })?;
        let b = c.batch.clone();
        let mut plans = Vec::new();
        for pid in b.plans() {
            let results: Vec<MergeResult> = b
                .threads_of(&pid)
                .into_iter()
                .map(|t| {
                    let (commit, note) = match (b.ci.merged.iter().find(|s| s.thread == t), b.ci.skipped.iter().find(|s| s.thread == t)) {
                        (Some(s), _) => (Some(short(&s.commit).to_string()), format!("{landed} (batch {id})")),
                        (None, Some(k)) => (None, format!("nothing to merge, {}", k.why)),
                        (None, None) => (None, format!("nothing to merge: not in {}", b.ci.branch)),
                    };
                    MergeResult { thread: t, ok: true, commit, error: None, note: Some(note) }
                })
                .collect();
            let Ok(p) = self.mutate(&pid, now, |p| {
                if let Some(m) = p.merge.as_mut().filter(|m| m.batch.as_deref() == Some(id)) {
                    m.results = results;
                }
                Ok(())
            }) else {
                continue;
            };
            let m = p.merge.as_ref().expect("member");
            let data = json!({ "state": m.state, "order": m.order, "status": MERGED_TO_MAIN, "ci": b.ci.branch, "batch": id });
            self.note(&pid, now, EventKind::MergeFinished, team::SBXW, None, None, data);
            plans.push(p);
        }
        Ok(BatchChange { batch: b, plans })
    }

    /// The person abandons batch `id`: every member plan's merge with it.
    /// Refused while it is built or merging, and once over.
    pub fn abandon_batch(&mut self, id: &str, now: u64) -> Result<BatchChange, String> {
        self.abandon_batch_by(id, team::USER, "The user abandoned the batch: nothing was merged", now)
    }

    fn abandon_batch_by(&mut self, id: &str, by: &str, text: &str, now: u64) -> Result<BatchChange, String> {
        let c = self.batch_mutate(id, now, |b| {
            match b.state {
                BatchState::Testing | BatchState::Passed | BatchState::Stale | BatchState::Failed => {}
                BatchState::Building => return Err(format!("the CI branch of batch {id} is being built: wait a moment, then abandon")),
                BatchState::Merging => return Err(format!("batch {id} is merging: wait for the merge to end")),
                s => return Err(format!("batch {id} is already {}", s.word())),
            }
            b.state = BatchState::Abandoned;
            b.abandoned_ms = Some(now);
            Ok(())
        })?;
        for p in &c.plans {
            let order = p.merge.as_ref().map(|m| m.order.clone()).unwrap_or_default();
            self.note(&p.id, now, EventKind::MergeAbandoned, by, Some(team::LEAD), Some(text), json!({ "order": order, "batch": id }));
        }
        Ok(c)
    }

    /// The next CI rebuild of `sandbox`, plans' own runs and batches
    /// together: none while one rebuild is at work; else the stale one that
    /// passed first.
    pub fn next_rebuild(&self, sandbox: &str) -> Option<Rebuild> {
        let mine: Vec<&Plan> = self.plans.values().filter(|p| p.sandbox == sandbox && p.state == PlanState::Approved && !p.closed && !p.dismissed).collect();
        let own = |p: &Plan| p.ci().is_some();
        let plan_rebuilding = mine.iter().filter(|p| own(p)).any(|p| p.merge.as_ref().is_some_and(|m| matches!(m.state, MergeState::CiBuilding | MergeState::CiTesting)) && p.ci().is_some_and(|c| c.rebuilt_because.is_some()));
        let batches: Vec<&Batch> = self.batches.values().filter(|b| b.sandbox == sandbox).collect();
        let batch_rebuilding = batches.iter().any(|b| matches!(b.state, BatchState::Building | BatchState::Testing) && b.ci.rebuilt_because.is_some());
        if plan_rebuilding || batch_rebuilding {
            return None;
        }
        let plans = mine
            .into_iter()
            .filter(|p| own(p) && p.merge.as_ref().is_some_and(|m| m.state == MergeState::CiStale))
            .map(|p| (p.ci().and_then(|c| c.passed_ms).unwrap_or(u64::MAX), p.id.clone(), Rebuild::Plan(p.id.clone())));
        let batches = batches.into_iter().filter(|b| b.state == BatchState::Stale).map(|b| (b.ci.passed_ms.unwrap_or(u64::MAX), b.id.clone(), Rebuild::Batch(b.id.clone())));
        plans.chain(batches).min_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1))).map(|(_, _, r)| r)
    }

    /// Batches of plans no longer kept are dropped with them.
    pub(super) fn prune_batches(&mut self) -> Vec<String> {
        let plans = &self.plans;
        let mut touched = Vec::new();
        self.batches.retain(|_, b| {
            let keep = b.plans().iter().any(|p| plans.contains_key(p));
            if !keep {
                touched.push(b.sandbox.clone());
            }
            keep
        });
        touched
    }
}

#[cfg(test)]
mod tests;
