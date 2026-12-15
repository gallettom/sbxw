//! Batch CI, run by the daemon (see `sbxw_core::plans::Batch`): the done
//! threads of several approved split plans of one sandbox merged into ONE
//! CI branch, tested once through the test queue, rebuilt when main, a
//! member's branch or a member plan changes (one rebuild at a time across
//! plans and batches, the oldest pass first, coalesced on the newest main:
//! [`App::ci_schedule`]), and taken to main by the person's ONE click as a
//! fast-forward to exactly the tested tip: every member plan Merged to main
//! at that commit, or none. It mirrors `plans_ci` step for step, with the
//! batch id where a plan's CI has the plan id.

use super::plans_ci::{short, CI_WAIT};
use crate::app::{now_ms, App};
use crate::git;
use sbxw_core::inbox::Kind;
use sbxw_core::messages;
use sbxw_core::plans::{
    batch_id, batch_status, Batch, BatchChange, BatchState, BatchThread, Built, CiFailKind, CiFailure, CiSkip, CiStep, CiTests, FailedTestIn, Merge, Plan, StepFiles,
};
use sbxw_core::session::SessionKind;
use sbxw_core::testq::{JobState, TestResult, Took};
use sbxw_core::{SandboxRef, ThreadName};
use serde_json::{json, Value};
use std::sync::Arc;

/// The failing tests a finished job's result names, for
/// [`sbxw_core::plans::PlanBook`]'s `batch_tested`: the last attempt's list,
/// as the test command wrote it and the queue read it (bounded, cleaned),
/// each with what it came to run again alone when the queue reran it
/// (`App::tests_rerun_alone`; a reused result has none). The suite's own
/// output is never parsed here.
pub(crate) fn failed_tests_of(result: &TestResult) -> Vec<FailedTestIn> {
    result.failing.iter().cloned().map(Into::into).collect()
}

/// What the click did: the batch, and each member plan's merge.
#[derive(Debug)]
pub struct BatchMerged {
    pub batch: Batch,
    pub merges: Vec<(String, Merge)>,
}

impl App {
    pub fn batch(&self, id: &str) -> Option<Batch> {
        self.plans.lock().unwrap().batch(id).cloned()
    }

    /// The sandboxes with an open batch, found through its member plans.
    pub(crate) fn batch_sandboxes(&self) -> Vec<String> {
        let b = self.plans.lock().unwrap();
        let mut out: Vec<String> = b
            .list()
            .into_iter()
            .filter_map(|p| p.merge.as_ref().and_then(|m| m.batch.clone()))
            .filter_map(|id| b.batch(&id).filter(|x| x.state.is_open()).map(|x| x.sandbox.clone()))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// A batch transition recorded: every member plan written and
    /// broadcast ([`App::plan_changed`] writes the batches with the plans).
    pub(crate) fn batch_changed(&self, c: BatchChange) -> Batch {
        if c.plans.is_empty() {
            self.persist_plans(&c.batch.sandbox);
        }
        for p in c.plans {
            self.plan_changed(p);
        }
        c.batch
    }

    /// The lead proposes a batch of `sandbox`: the threads of `order`, each
    /// with its plan, merged into one CI branch and tested once. The core
    /// checks the plans (approved, split, done threads, one test command,
    /// a risky plan alone, at most five branches) with the daemon's check of
    /// where the threads work ([`App::ci_applies`]). Then each plan's own CI
    /// run it replaces is taken back and its branch removed, the branches of
    /// the failed batches it replaces removed, and the build started.
    /// The caller checked that it leads every plan named.
    pub async fn batch_propose(self: &Arc<Self>, sandbox: &SandboxRef, order: Vec<BatchThread>, note: &str, risky: &[String]) -> Result<Batch, String> {
        let order: Vec<BatchThread> = order.into_iter().map(|t| BatchThread::new(t.plan.trim(), t.thread.trim())).collect();
        let note = messages::clip_text(note, sbxw_core::plans::MAX_TEXT);
        let app = self.clone();
        let applies = move |p: &Plan, o: &[String]| app.ci_applies(p, o);
        let r = self.plans.lock().unwrap().propose_batch(batch_id(), &sandbox.to_string(), order, &note, risky, &applies, now_ms())?;
        let id = r.batch.id.clone();
        tracing::info!("plans: '{sandbox}' proposed batch {id} of {}", r.batch.plans().join(", "));
        for p in r.plans {
            self.plan_changed(p);
        }
        for d in &r.dropped {
            if let Some(job) = d.job.as_deref() {
                if self.tests.lock().unwrap().withdraw(job) {
                    tracing::info!("tests: '{sandbox}' job {job} taken back: plan {} joined batch {id}", d.plan);
                    self.tests_changed();
                }
            }
            self.ci_remove_id(sandbox, &d.plan).await;
        }
        for b in &r.replaced {
            self.ci_remove_id(sandbox, &b.id).await;
        }
        let (app, bid, run) = (self.clone(), id.clone(), r.batch.ci.run);
        tokio::spawn(async move { app.batch_run(&bid, run).await });
        Ok(self.batch(&id).unwrap_or(r.batch))
    }

    /// Build run `run` of batch `id`'s CI branch, then test its tip; the
    /// lead hears how it went. A step for a run no longer current is
    /// dropped by the book, and this stops there.
    pub(crate) async fn batch_run(self: &Arc<Self>, id: &str, run: u32) {
        let Some(batch) = self.batch(id) else { return };
        let Ok(sandbox) = SandboxRef::parse(&batch.sandbox) else { return };
        let fail = |kind, thread: Option<String>, files: Vec<String>, text: String| CiFailure { kind, thread, files, text };
        let built = async {
            let ws = self.store.workspace(&sandbox).ok_or_else(|| format!("sbxw has no workspace recorded for '{sandbox}'"))?;
            let threads: Vec<ThreadName> = batch.order.iter().map(|t| ThreadName::parse(&t.thread).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
            self.ensure_running_for_thread(&sandbox).await.map_err(|e| format!("the sandbox could not be started: {e:#}"))?;
            self.sbx_of(&sandbox).await?.ci_build(&sandbox.name, &ws.to_string_lossy(), id, &threads).await.map_err(|e| format!("{e:#}"))
        }
        .await;
        let step = match built {
            Err(e) => Err(fail(CiFailKind::Error, None, vec![], e)),
            Ok(b) => match (b.conflict, b.error) {
                (Some((t, files)), _) => {
                    let text = format!("sbxw/{t} conflicts in {}", if files.is_empty() { "?".to_string() } else { files.join(", ") });
                    // What merged before it stays on record for the lead's line.
                    let merged = b.merged.iter().map(|(t, tip, c)| CiStep { thread: t.clone(), tip: tip.clone(), commit: c.clone() }).collect();
                    let _ = self.plans.lock().unwrap().batch_partial(id, run, merged, now_ms());
                    Err(fail(CiFailKind::Conflict, Some(t), files, text))
                }
                (None, Some(e)) => Err(fail(CiFailKind::Error, None, vec![], e)),
                (None, None) => Ok(Built {
                    base_branch: b.base_branch,
                    base: b.base,
                    tip: b.tip,
                    merged: b.merged.into_iter().map(|(thread, tip, commit)| CiStep { thread, tip, commit }).collect(),
                    skipped: b.skipped.into_iter().map(|(thread, why)| CiSkip { thread, why }).collect(),
                }),
            },
        };
        let built = match step {
            Err(f) => {
                let r = self.plans.lock().unwrap().batch_failed(id, run, f, now_ms());
                match r {
                    Ok(c) => {
                        let b = self.batch_changed(c);
                        self.batch_tell_lead(&b, messages::batch_failed_line(&b), "failed");
                        self.ci_schedule(&sandbox).await;
                    }
                    Err(_) => self.batch_dropped(id).await,
                }
                return;
            }
            Ok(b) => b,
        };
        let steps = self.batch_steps(&sandbox, &built).await;
        let tip = built.tip.clone();
        let r = self.plans.lock().unwrap().batch_built(id, run, built, steps, now_ms());
        let Ok(c) = r else {
            self.batch_dropped(id).await;
            return;
        };
        self.batch_changed(c);
        // The battery, once, through the queue: its lock, its stored result.
        let (job, took) = match self.tests_request_batch(&sandbox, id, &tip).await {
            Ok(j) => j,
            Err(e) => {
                let f = CiFailure { kind: CiFailKind::Error, thread: None, files: vec![], text: format!("the tests could not be queued: {e}") };
                let r = self.plans.lock().unwrap().batch_failed(id, run, f, now_ms());
                if let Ok(c) = r {
                    let b = self.batch_changed(c);
                    self.batch_tell_lead(&b, messages::batch_failed_line(&b), "failed");
                }
                return;
            }
        };
        let Ok(c) = self.plans.lock().unwrap().batch_job(id, run, &job.id, now_ms()) else { return };
        self.batch_changed(c);
        self.batch_await(id, run, &sandbox, &job.id, took == Took::Reused).await;
    }

    /// The files each merge step of a built batch changed, read on the
    /// host: `git diff --name-only <before>..<step commit>`, the step before
    /// it (or the base) as `<before>`. A step git cannot read is kept with
    /// no file and `more`: its list is not the whole of it, so a failure is
    /// never attributed by it.
    async fn batch_steps(&self, sandbox: &SandboxRef, built: &Built) -> Vec<StepFiles> {
        let repo = self.ci_repo_at(sandbox).await.ok();
        let mut before = built.base.clone();
        let mut out = Vec::new();
        for s in &built.merged {
            let range = format!("{before}..{}", s.commit);
            let files = match &repo {
                Some((host, root)) => git::git(host, root, &["diff", "--name-only", &range]).await,
                None => None,
            };
            out.push(match files {
                Some(f) => StepFiles { thread: s.thread.clone(), files: f.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect(), more: false },
                None => StepFiles { thread: s.thread.clone(), files: vec![], more: true },
            });
            before = s.commit.clone();
        }
        out
    }

    /// Wait on the batch's test job and record what it came to.
    async fn batch_await(self: &Arc<Self>, id: &str, run: u32, sandbox: &SandboxRef, job: &str, reused: bool) {
        let job = loop {
            match self.tests_wait(job, sandbox, CI_WAIT).await {
                Ok(j) if j.state == JobState::Done => break j,
                Ok(_) => {}
                // The job is gone from the queue: tested again, from a fresh
                // build, never left waiting.
                Err(e) => {
                    tracing::info!("plans: batch {id}: the CI test job {job} is gone ({e}): building and testing again");
                    let (app, id) = (self.clone(), id.to_string());
                    tokio::spawn(app.batch_rebuild_now(&id, run));
                    return;
                }
            }
            // A run dropped meanwhile (a newer main, abandoned) stops waiting.
            if self.batch(id).map(|b| b.ci.run) != Some(run) {
                return;
            }
        };
        let Some(result) = job.result.as_ref() else { return };
        let tests = CiTests::of(&job.id, result, reused || job.reused);
        let failed = failed_tests_of(result);
        let Ok(c) = self.plans.lock().unwrap().batch_tested(id, run, tests, failed, now_ms()) else { return };
        let b = self.batch_changed(c);
        match b.state {
            BatchState::Passed => self.batch_tell_lead(&b, messages::batch_passed_line(&b), "passed"),
            BatchState::Failed => self.batch_tell_lead(&b, messages::batch_failed_line(&b), "failed"),
            // Stale: a member changed meanwhile; the rebuild's line says so.
            _ => {}
        }
        self.ci_schedule(sandbox).await;
    }

    fn batch_tell_lead(&self, b: &Batch, line: Option<String>, step: &str) {
        let (Some(line), Ok(sandbox)) = (line, SandboxRef::parse(&b.sandbox)) else { return };
        tracing::info!("plans: batch {}: CI {step} (run {})", b.id, b.ci.run);
        self.deliver_or_log(&sandbox, &SessionKind::Agent, Kind::Merge, "sbxw", &line, Some(&format!("batch:{}:{}:{step}", b.id, b.ci.run)));
    }

    /// A step of a batch's run was refused by the book: when the batch is
    /// over (abandoned, replaced, merged), what the build left is removed.
    /// An open batch (a newer run) keeps its branch.
    async fn batch_dropped(&self, id: &str) {
        let Some(b) = self.batch(id) else { return };
        if !b.state.is_open() && b.state != BatchState::Merged {
            if let Ok(sb) = SandboxRef::parse(&b.sandbox) {
                self.ci_remove_id(&sb, id).await;
            }
        }
    }

    /// What the batch's ordered threads' branches hold that its CI branch
    /// did not test, read on the host ([`App::ci_untested`] for a batch).
    /// `Err`: the branches could not be read at all: fail closed.
    pub(crate) async fn batch_untested(&self, b: &Batch) -> Result<Option<String>, String> {
        let base = b.ci.base.as_deref().ok_or("the batch's CI branch has no base on record")?;
        let sandbox = SandboxRef::parse(&b.sandbox).map_err(|e| e.to_string())?;
        let (host, root) = self.ci_repo_at(&sandbox).await?;
        let line = |o: Option<String>| o.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let mut out = Vec::new();
        for t in b.order.iter().map(|t| &t.thread) {
            let full = format!("refs/heads/sbxw/{t}");
            let Some(tip) = line(git::git(&host, &root, &["rev-parse", "--verify", "--quiet", &full]).await) else { continue };
            let since = match b.ci.merged.iter().find(|s| &s.thread == t) {
                Some(s) if s.tip == tip => continue,
                Some(s) => {
                    if git::git(&host, &root, &["merge-base", "--is-ancestor", &s.tip, &tip]).await.is_none() {
                        out.push(format!("sbxw/{t} was rewritten since the batch's CI branch was built"));
                        continue;
                    }
                    s.tip.clone()
                }
                None => base.to_string(),
            };
            let range = format!("{since}..{tip}");
            let n: u32 = line(git::git(&host, &root, &["rev-list", "--count", &range]).await).and_then(|n| n.parse().ok()).unwrap_or(0);
            if n > 0 {
                out.push(format!("sbxw/{t} has {n} commit{} the batch's CI branch did not test", if n == 1 { "" } else { "s" }));
            }
        }
        Ok((!out.is_empty()).then(|| out.join("; ")))
    }

    /// Batch `seen`, as read before an await, marked stale on `main` only
    /// if its CI run is still the one seen ([`App::ci_stale_seen`]).
    fn batch_stale_seen(&self, seen: &Batch, main: &str, because: Option<&str>) -> Result<BatchChange, String> {
        let mut b = self.plans.lock().unwrap();
        if b.batch(&seen.id).map(|x| x.ci.run) != Some(seen.ci.run) {
            return Err(format!("batch {}: rebuilt since it was read", seen.id));
        }
        b.batch_stale(&seen.id, main, because, now_ms())
    }

    /// [`App::ci_schedule`]'s look at `sandbox`'s open batches with main
    /// at `main`: a passed batch on an older main, or whose member branch
    /// moved, waits to be rebuilt; a test on an older main is taken back
    /// and rebuilt once on the newest (coalesced).
    pub(crate) async fn batch_schedule(self: &Arc<Self>, sandbox: &SandboxRef, batches: &[Batch], main: &str) {
        for b in batches {
            let Some(base) = b.ci.base.as_deref() else { continue };
            match b.state {
                BatchState::Passed if base == main => {
                    if let Ok(Some(why)) = self.batch_untested(b).await {
                        if let Ok(c) = self.batch_stale_seen(b, main, Some(&why)) {
                            self.batch_changed(c);
                        }
                    }
                }
                BatchState::Passed => {
                    if let Ok(c) = self.batch_stale_seen(b, main, None) {
                        self.batch_changed(c);
                    }
                }
                BatchState::Testing if base != main => {
                    if let Some(job) = b.ci.job.as_deref() {
                        if self.tests.lock().unwrap().withdraw(job) {
                            tracing::info!("tests: '{sandbox}' job {job} taken back: main moved under batch {}", b.id);
                            self.tests_changed();
                        }
                    }
                    let r = self.plans.lock().unwrap().batch_rebuild(&b.id, main, now_ms());
                    if let Ok((c, run)) = r {
                        self.batch_rebuilt(c, run);
                    }
                }
                _ => {}
            }
        }
    }

    /// A rebuild recorded: the lead told, the build started.
    pub(crate) fn batch_rebuilt(self: &Arc<Self>, c: BatchChange, run: u32) {
        let b = self.batch_changed(c);
        self.batch_tell_lead(&b, messages::batch_rebuild_line(&b), &format!("rebuild-{run}"));
        let (app, id) = (self.clone(), b.id.clone());
        tokio::spawn(async move { app.batch_run(&id, run).await });
    }

    /// After a restart: the batches that were building start again; those
    /// testing wait on their job again.
    pub(crate) fn batch_resume(self: &Arc<Self>) {
        let in_flight = self.plans.lock().unwrap().batch_in_flight();
        for (id, state, run) in in_flight {
            let app = self.clone();
            tokio::spawn(async move {
                let Some(b) = app.batch(&id) else { return };
                let Ok(sb) = SandboxRef::parse(&b.sandbox) else { return };
                match (state, b.ci.job.clone()) {
                    (BatchState::Testing, Some(job)) => app.batch_await(&id, run, &sb, &job, false).await,
                    _ => app.batch_rebuild_now(&id, run).await,
                }
            });
        }
    }

    /// A run cut short (a restart, a lost job): built again from scratch.
    /// Boxed as `Send`, as [`App::ci_rebuild_now`], to end the cycle with
    /// [`App::batch_await`].
    fn batch_rebuild_now(self: &Arc<Self>, id: &str, run: u32) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'static>> {
        let (app, id) = (self.clone(), id.to_string());
        Box::pin(async move {
            let reset = app.plans.lock().unwrap().batch_restart(&id, run, now_ms());
            if let Ok(c) = reset {
                let b = app.batch_changed(c);
                app.batch_run(&id, b.ci.run).await;
            }
        })
    }

    /// Plan `id` was closed (lead mode ended, closed from the Kanban): the
    /// core already made its batch stale, or abandoned it when every member
    /// is closed. The other members are broadcast as the batch left them;
    /// an abandoned batch's job is taken back and its branch removed; a
    /// stale one waits its turn to be rebuilt.
    pub(crate) async fn batch_member_closed(self: &Arc<Self>, id: &str) {
        let Some(bid) = self.plan(id).and_then(|p| p.merge.and_then(|m| m.batch)) else { return };
        let Some(b) = self.batch(&bid) else { return };
        let Ok(sandbox) = SandboxRef::parse(&b.sandbox) else { return };
        for pid in b.plans() {
            if let Some(p) = self.plan(&pid) {
                self.plan_changed(p);
            }
        }
        match b.state {
            BatchState::Abandoned => {
                if let Some(job) = b.ci.job.as_deref() {
                    if self.tests.lock().unwrap().withdraw(job) {
                        tracing::info!("tests: job {job} taken back: every plan of batch {bid} was closed");
                        self.tests_changed();
                    }
                }
                self.ci_remove_id(&sandbox, &bid).await;
            }
            BatchState::Stale => self.ci_schedule(&sandbox).await,
            _ => {}
        }
    }

    /// The person's click on a batch Merged to CI: main fast-forwarded to
    /// the tested tip, with the same checks as a plan's CI merge
    /// ([`App::plan_merge_ci`]): passed; its tip and base on record; no
    /// ordered thread has a commit the CI branch did not test (unreadable
    /// branches refuse it); every member plan still approved and waiting on
    /// this batch (`batch_start_merge`); main checked again by the
    /// fast-forward itself just before it moves. All or nothing: every
    /// member plan is Merged to main at that commit, or none is. A refusal
    /// leaves the batch Merged to CI with the reason; main moved sends it to
    /// be rebuilt. Then, once per member plan, what a plan's merge does
    /// after it lands.
    pub async fn batch_merge(self: &Arc<Self>, id: &str, close_threads: bool) -> Result<BatchMerged, String> {
        let b = self.batch(id).ok_or_else(|| format!("no batch '{id}'"))?;
        let sandbox = SandboxRef::parse(&b.sandbox).map_err(|e| e.to_string())?;
        if b.state != BatchState::Passed {
            let st = batch_status(&b);
            return Err(format!("batch {id} cannot be merged yet: {}", st.why_not.unwrap_or(st.detail)));
        }
        let (Some(tip), Some(base), Some(base_branch)) = (b.ci.tip.clone(), b.ci.base.clone(), b.ci.base_branch.clone()) else {
            return Err(format!("the CI branch of batch {id} has no tip on record: the lead proposes the batch again"));
        };
        let untested = self.batch_untested(&b).await.map_err(|e| format!("sbxw could not read the thread branches, so Merge did not run (the batch stays Merged to CI): {e}"))?;
        if let Some(why) = untested {
            if let Ok(c) = self.batch_stale_seen(&b, &base, Some(&why)) {
                self.batch_changed(c);
            }
            self.ci_schedule(&sandbox).await;
            return Err(format!("{why}: sbxw rebuilds the batch's CI branch with it and tests it again; Merge comes back when it passes"));
        }
        let ws = self.store.workspace(&sandbox).ok_or_else(|| format!("sbxw has no workspace recorded for '{sandbox}'"))?;
        let c = self.plans.lock().unwrap().batch_start_merge(id, now_ms())?;
        self.batch_changed(c);
        tracing::info!("plans: merging batch {id} for '{sandbox}': fast-forward {base_branch} to {}", short(&tip));
        let outcome = async {
            self.ensure_running_for_thread(&sandbox).await.map_err(|e| format!("the sandbox could not be started: {e:#}"))?;
            self.sbx_of(&sandbox).await?.ci_fast_forward(&sandbox.name, &ws.to_string_lossy(), &tip, &base, &base_branch).await.map_err(|e| self.with_split_note(&sandbox, format!("{e:#}")))
        }
        .await;
        let outcome = match outcome {
            Ok(Ok(o)) => o,
            Ok(Err(now)) => {
                let why = format!("{base_branch} moved since the batch's CI branch was built (now {}): sbxw rebuilds it on the new {base_branch} and tests it again; Merge comes back when it passes", short(&now));
                let r = self.plans.lock().unwrap().batch_click_refused(id, &why, now_ms());
                if let Ok(c) = r {
                    self.batch_changed(c);
                }
                self.ci_schedule(&sandbox).await;
                return Err(why);
            }
            Err(e) => {
                let r = self.plans.lock().unwrap().batch_click_refused(id, &e, now_ms());
                if let Ok(c) = r {
                    self.batch_changed(c);
                }
                return Err(e);
            }
        };
        let extra = outcome.note().map(|n| format!("; {n}")).unwrap_or_default();
        let landed = format!("fast-forwarded {base_branch} to the tested CI tip {}{extra}", short(&tip));
        let c = self.plans.lock().unwrap().batch_merged(id, &landed, now_ms())?;
        let members = c.plans.clone();
        let batch = self.batch_changed(c);
        self.ci_remove_id(&sandbox, id).await;
        // Every thread the batch merged, whichever its plan: none of them
        // is told that main moved under it.
        let landed_threads: Vec<String> = batch.order.iter().map(|t| t.thread.clone()).collect();
        let mut merges = Vec::new();
        for p in members {
            let Some(merge) = p.merge.clone() else { continue };
            let merge = self.merge_wrap_up_with(&sandbox, &p.id, &p, merge, &[], close_threads, &landed_threads).await;
            merges.push((p.id.clone(), merge));
        }
        // Main moved: the other CI runs wait their turn.
        self.ci_schedule(&sandbox).await;
        Ok(BatchMerged { batch, merges })
    }

    /// The person abandons batch `id`: every member plan's merge with it,
    /// nothing merged. Its job is taken back, its branch removed, the lead
    /// told once per plan.
    pub async fn batch_abandon(self: &Arc<Self>, id: &str) -> Result<Batch, String> {
        let job = self.batch(id).and_then(|b| b.ci.job.clone());
        let c = self.plans.lock().unwrap().abandon_batch(id, now_ms())?;
        let members = c.plans.clone();
        let b = self.batch_changed(c);
        let sandbox = SandboxRef::parse(&b.sandbox).map_err(|e| e.to_string())?;
        if let Some(job) = job {
            if self.tests.lock().unwrap().withdraw(&job) {
                tracing::info!("tests: job {job} taken back: batch {id} was abandoned");
                self.tests_changed();
            }
        }
        self.ci_remove_id(&sandbox, id).await;
        for p in members {
            let line = super::plans::abandoned_line(&p);
            tracing::info!("plans: {} (batch {id}): {line}", p.id);
            self.deliver_or_log(&sandbox, &SessionKind::Agent, Kind::Merge, "sbxw (the person)", &line, Some(&format!("merge:{}", p.id)));
        }
        Ok(b)
    }

    /// `sandbox`'s open batches as a screen draws them: the batch, its
    /// status, its plans with their threads, the queue's counts and its
    /// latest jobs. The note and every text from the lead or a suite are
    /// data, clipped as the plan views clip them.
    pub fn batches_view(&self, sandbox: &SandboxRef) -> Value {
        let s = sandbox.to_string();
        let batches: Vec<Batch> = self.plans.lock().unwrap().batches_of(&s).into_iter().filter(|b| b.state.is_open()).collect();
        let list: Vec<Value> = batches
            .iter()
            .map(|b| {
                let mut v = serde_json::to_value(b).unwrap_or_default();
                v["note"] = messages::clip_text(&b.note, sbxw_core::plans::MAX_TEXT).into();
                v["status"] = serde_json::to_value(batch_status(b)).unwrap_or_default();
                let plans: Vec<Value> = b
                    .plans()
                    .iter()
                    .map(|pid| {
                        let title = self.plan(pid).map(|p| messages::clip_text(&p.summary, sbxw_core::plans::MAX_TEXT)).unwrap_or_default();
                        json!({ "id": pid, "summary": title, "threads": b.threads_of(pid) })
                    })
                    .collect();
                v["plans"] = plans.into();
                let c = self.tests_batch_counts(&b.id);
                v["tests"] = json!({ "ran": c.ran, "reused": c.reused });
                let jobs: Vec<Value> = self.tests.lock().unwrap().batch_latest(&s, &b.id, 5).into_iter().map(crate::svc::testq::job_view).collect();
                v["jobs"] = jobs.into();
                v
            })
            .collect();
        json!({ "batches": list })
    }
}
