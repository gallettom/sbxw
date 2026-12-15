//! Batch CI against a real git repository, on the CI tests' rig
//! (`plans_ci_tests`): one CI branch and one Merge for done threads of
//! several plans, built in order, tested once, merged by one click (every
//! plan at the same commit, or none), rebuilt when main or a member moves,
//! picked up after a restart, kept in a file of its own.

use super::*;
use sbxw_core::plans::{batch_id, Batch, BatchState, BatchThread};

fn order(o: &[(&str, &str)]) -> Vec<BatchThread> {
    o.iter().map(|(p, t)| BatchThread::new(p, t)).collect()
}

impl Rig {
    /// The lead's propose_batch, past its route's lead checks.
    async fn batch(&self, o: &[(&str, &str)]) -> Batch {
        self.app.batch_propose(&self.sb, order(o), "the batch", &[]).await.unwrap()
    }

    fn bstate(&self, id: &str) -> BatchState {
        self.app.batch(id).unwrap().state
    }

    /// Wait until batch `id` is in `want`.
    async fn until_batch(&self, id: &str, want: BatchState) -> Batch {
        for _ in 0..800 {
            if self.bstate(id) == want {
                return self.app.batch(id).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("batch {id} never reached {want:?}: {:?}", self.app.batch(id));
    }

    /// Batch `id` proposed in the book and its CI branch built by the
    /// script, as a run cut short after its build: testing, no job yet.
    async fn batch_built_by_hand(&self, id: &str, o: &[(&str, &str)]) -> String {
        self.app.plans.lock().unwrap().propose_batch(id.into(), "myapp", order(o), "", &[], &|_, _| Ok(()), 4).unwrap();
        let threads: Vec<sbxw_core::ThreadName> = o.iter().map(|(_, t)| sbxw_core::ThreadName::parse(t).unwrap()).collect();
        let b = self.app.sbx_of(&self.sb).await.unwrap().ci_build(&self.sb.name, &self.ws.path().to_string_lossy(), id, &threads).await.unwrap();
        let built = sbxw_core::plans::Built {
            base_branch: b.base_branch,
            base: b.base,
            tip: b.tip.clone(),
            merged: b.merged.into_iter().map(|(thread, tip, commit)| sbxw_core::plans::CiStep { thread, tip, commit }).collect(),
            skipped: vec![],
        };
        self.app.plans.lock().unwrap().batch_built(id, 1, built, vec![], 5).unwrap();
        b.tip
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_plans_batched_are_built_in_order_tested_once_and_one_click_merges_both_at_the_same_commit() {
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's work");
    branch(r.ws.path(), "b", "b.txt", "b's work");
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    let before = r.main();
    let b = r.batch(&[("p2", "b"), ("p1", "a")]).await;
    let b = r.until_batch(&b.id, BatchState::Passed).await;
    assert_eq!(b.ci.merged.iter().map(|s| s.thread.as_str()).collect::<Vec<_>>(), ["b", "a"], "the lead's order");
    let steps: Vec<(&str, Vec<String>)> = b.steps.iter().map(|s| (s.thread.as_str(), s.files.clone())).collect();
    assert_eq!(steps, [("b", vec!["b.txt".to_string()]), ("a", vec!["a.txt".to_string()])], "the files each step changed");
    let tip = b.ci.tip.clone().unwrap();
    assert_eq!(git(r.ws.path(), &["rev-parse", &format!("sbxw/ci-{}", b.id)]), tip);
    assert_eq!(r.runs(), 1, "the battery ran once for both plans");
    assert_eq!(r.main(), before, "nothing reached main before the click");
    // Each member says it is in the batch and has no Merge of its own.
    for id in ["p1", "p2"] {
        let v = r.app.plan_view(&r.app.plan(id).unwrap());
        assert_eq!((v["merge"]["state"].as_str(), v["merge_status"]["can_merge"].as_bool(), v["merge_status"]["batch"].as_str()), (Some("merged_ci"), Some(false), Some(b.id.as_str())), "{v}");
        assert_eq!(v["merge_status"]["batch_plans"], serde_json::json!(["p2", "p1"]));
    }
    let view = r.app.batches_view(&r.sb);
    assert_eq!((view["batches"][0]["id"].as_str(), view["batches"][0]["status"]["can_merge"].as_bool()), (Some(b.id.as_str()), Some(true)), "{view}");
    assert_eq!(view["batches"][0]["plans"][0]["threads"], serde_json::json!(["b"]));
    assert_eq!(view["batches"][0]["tests"]["ran"], 1);
    assert!(r.lead_line(&format!("batch {} of plans p2 (b), p1 (a)", b.id)).await.contains(&tip[..7]), "the lead hears of the pass");
    // Kept in its own file, beside the plans' one.
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(r.app.batches_file("myapp")).unwrap()).unwrap();
    assert_eq!(saved[0]["id"].as_str(), Some(b.id.as_str()));
    // A member's own Merge is refused; the batch's one click merges both.
    let e = r.app.plan_merge("p1", false, None).await.unwrap_err();
    assert!(e.contains("cannot be merged on its own") && e.contains(&b.id), "{e}");
    let m = r.app.batch_merge(&b.id, false).await.unwrap();
    assert_eq!(m.batch.state, BatchState::Merged);
    assert_eq!(r.main(), tip, "main is exactly the tested commit");
    for id in ["p1", "p2"] {
        let merge = r.app.plan(id).unwrap().merge.unwrap();
        assert_eq!(merge.state, MergeState::Merged, "{id}");
        assert!(merge.results.iter().all(|x| x.ok && x.note.as_deref().unwrap_or("").contains("fast-forwarded main to the tested CI tip")), "{merge:?}");
    }
    assert_eq!(m.merges.len(), 2);
    assert!(!r.has_ci_branch(&b.id), "the batch's branch and worktree are removed once merged");
    // Once per plan (the core's merge_summary words a member's merge as
    // "Merged", not "Merged to main": it has no `ci` of its own).
    assert!(r.lead_line("[sbxw] Merged: b.").await.contains(&format!("fast-forwarded main to the tested CI tip {} (batch {})", &tip[..7], b.id)));
    assert!(r.lead_line("[sbxw] Merged: a.").await.contains("fast-forwarded"));
    assert!(r.app.batch_merge(&b.id, false).await.unwrap_err().contains("cannot be merged yet"), "once only");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_batch_conflict_names_the_thread_the_plan_and_the_files_and_tests_nothing() {
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    branch(r.ws.path(), "b", "a.txt", "b's own a");
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    let before = r.main();
    let b = r.batch(&[("p1", "a"), ("p2", "b")]).await;
    let b = r.until_batch(&b.id, BatchState::Failed).await;
    let f = b.ci.failure.clone().unwrap();
    assert_eq!((f.kind, f.thread.as_deref(), f.files.as_slice()), (CiFailKind::Conflict, Some("b"), ["a.txt".to_string()].as_slice()));
    assert_eq!(b.ci.merged.iter().map(|s| s.thread.as_str()).collect::<Vec<_>>(), ["a"], "what merged before the conflict is kept");
    assert_eq!(r.runs(), 0, "no battery");
    assert_eq!(r.main(), before);
    assert_eq!((r.state("p1"), r.state("p2")), (MergeState::CiFailed, MergeState::CiFailed));
    let line = r.lead_line(&format!("[sbxw] CI failed for batch {}", b.id)).await;
    assert!(line.contains("sbxw/b (plan p2) conflicts in a.txt") && line.contains("after merging a"), "{line}");
    assert!(r.app.batch_merge(&b.id, false).await.unwrap_err().contains("cannot be merged yet"));
}

/// A failed battery fails the whole batch and nothing reaches main; the
/// lead proposes it again without the failing plan: the failed batch is
/// replaced, its branch removed, and the new one starts fresh.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_battery_fails_the_batch_and_proposed_again_without_one_plan_it_starts_fresh() {
    if !has_tools() {
        return;
    }
    // The command names its failing tests in `SBXW_TEST_FAILURES`, from a
    // file b's branch carries: one changed by b, one by a, each it can run
    // alone. Run again alone (`SBXW_TEST_ONLY`), b's fails and a's passes.
    const NAMES: &str = "if [ -n \"$SBXW_TEST_ONLY\" ]; then cat alone > \"$SBXW_TEST_ALONE\"; exit 1; fi; \
                         test \"$(cat verdict)\" = pass || { test -f failures && cat failures >> \"$SBXW_TEST_FAILURES\"; exit 1; }";
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    branch(r.ws.path(), "b", "verdict", "fail");
    branch_commit(
        r.ws.path(),
        "b",
        "failures",
        "{\"suite\":\"unit\",\"name\":\"verdict_holds\",\"files\":[\"verdict\"],\"runs_alone\":true}\n{\"suite\":\"unit\",\"name\":\"a_reads\",\"files\":[\"a.txt\"],\"runs_alone\":true}\n",
    );
    branch_commit(r.ws.path(), "b", "alone", "{\"suite\":\"unit\",\"name\":\"verdict_holds\",\"outcome\":\"failed\"}\n{\"suite\":\"unit\",\"name\":\"a_reads\",\"outcome\":\"passed\"}\n");
    r.plan("p1", &["a"], Some(NAMES));
    r.plan("p2", &["b"], Some(NAMES));
    let before = r.main();
    let old = r.batch(&[("p1", "a"), ("p2", "b")]).await;
    let old = r.until_batch(&old.id, BatchState::Failed).await;
    let t = old.ci.tests.clone().unwrap();
    assert_eq!((t.outcome, t.attempts.len()), (Outcome::Failed, 2), "{t:?}");
    assert!(t.attempts.iter().all(|a| a.log.contains(&format!("/logs/{}/", old.id))), "the logs are under the batch id: {:?}", t.attempts.iter().map(|a| &a.log).collect::<Vec<_>>());
    assert_eq!(r.main(), before, "nothing reached main");
    assert_eq!((r.state("p1"), r.state("p2")), (MergeState::CiFailed, MergeState::CiFailed));
    // The failing tests the result named reach the batch, each attributed
    // by the files its thread's merge step changed.
    let named: Vec<(&str, Option<(&str, &str)>)> = old.failed_tests.iter().map(|f| (f.name.as_str(), f.attributed.as_ref().map(|a| (a.plan.as_str(), a.thread.as_str())))).collect();
    assert_eq!(named, [("verdict_holds", Some(("p2", "b"))), ("a_reads", Some(("p1", "a")))]);
    let line = r.lead_line(&format!("[sbxw] CI failed for batch {}", old.id)).await;
    assert!(line.contains("=== Attempt 1 of 2 ==="), "{line}");
    // Each with what it came to alone: a real failure, and one possibly
    // flaky; the batch failed all the same.
    assert_eq!(old.failed_tests.iter().map(|f| f.alone).collect::<Vec<_>>(), [Some(Outcome::Failed), Some(Outcome::Passed)]);
    assert_eq!(old.state, BatchState::Failed, "a test that passed alone never passes the batch");
    assert!(line.contains("- verdict_holds: failed alone: a real failure; attributed to sbxw/b (plan p2)"), "{line}");
    assert!(line.contains("- a_reads: passed alone: possibly flaky; attributed to sbxw/a (plan p1)"), "{line}");
    assert_eq!(r.fake.log().iter().filter(|c| c.contains("sbxw-tests-alone")).count(), 1, "rerun once, after the retry");
    let new = r.batch(&[("p1", "a")]).await;
    assert_eq!(r.bstate(&old.id), BatchState::Replaced);
    assert!(!r.has_ci_branch(&old.id), "the replaced batch's branch is removed");
    let new = r.until_batch(&new.id, BatchState::Passed).await;
    assert_eq!((new.ci.run, new.replaces.clone()), (1, vec![old.id.clone()]), "a fresh run");
    assert_eq!(r.runs(), 3, "two attempts for the old batch, one for the new");
    assert_eq!(r.main(), before);
}

/// Main moves after a pass: the batch is stale, rebuilt on the new main
/// and tested again before the click; main moving meanwhile refuses the
/// click (nothing moved), and the batch is rebuilt again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_moving_after_a_pass_rebuilds_and_retests_the_batch_and_a_click_on_a_moved_main_is_refused() {
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    branch(r.ws.path(), "b", "b.txt", "b's");
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    let b = r.batch(&[("p1", "a"), ("p2", "b")]).await;
    let first = r.until_batch(&b.id, BatchState::Passed).await;
    let moved = commit(r.ws.path(), "c.txt", "elsewhere");
    r.app.ci_watch(None).await;
    for _ in 0..800 {
        if r.app.batch(&b.id).unwrap().ci.run >= 2 && r.bstate(&b.id) == BatchState::Passed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let second = r.until_batch(&b.id, BatchState::Passed).await;
    assert_eq!((second.ci.base.as_deref(), second.ci.builds), (Some(moved.as_str()), 2), "rebuilt on the new main");
    assert_ne!(second.ci.tip, first.ci.tip);
    assert_eq!(r.runs(), 2, "tested again");
    assert!(r.lead_line(&b.id).await.contains("[sbxw]"));
    assert!(r.lead_lines().iter().any(|l| l.contains("main moved from")), "the lead hears of the rebuild: {:?}", r.lead_lines());
    // Main moves again; the click comes before any look at main.
    let again = commit(r.ws.path(), "d.txt", "elsewhere too");
    let e = r.app.batch_merge(&b.id, false).await.unwrap_err();
    assert!(e.contains("main moved since the batch's CI branch was built"), "{e}");
    assert_eq!(r.main(), again, "nothing moved main");
    assert_eq!(r.state("p1"), r.state("p2"), "members move together");
    for _ in 0..800 {
        if r.app.batch(&b.id).unwrap().ci.base.as_deref() == Some(again.as_str()) && r.bstate(&b.id) == BatchState::Passed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let third = r.until_batch(&b.id, BatchState::Passed).await;
    assert_eq!(third.ci.base.as_deref(), Some(again.as_str()));
    r.app.batch_merge(&b.id, false).await.unwrap();
    assert_eq!(r.main(), third.ci.tip.unwrap());
    assert_eq!((r.state("p1"), r.state("p2")), (MergeState::Merged, MergeState::Merged));
}

/// A plan's own CI run (Merged to CI) is dropped when it joins a batch:
/// its branch removed, its merge the batch's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plans_own_ci_run_is_dropped_when_it_joins_a_batch() {
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    branch(r.ws.path(), "b", "b.txt", "b's");
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    r.propose("p1", &["a"]).await;
    r.until("p1", MergeState::MergedCi).await;
    assert!(r.has_ci_branch("p1"));
    let b = r.batch(&[("p1", "a"), ("p2", "b")]).await;
    assert!(!r.has_ci_branch("p1"), "the plan's own CI branch is removed");
    let m = r.app.plan("p1").unwrap().merge.unwrap();
    assert_eq!((m.ci.is_none(), m.batch.as_deref()), (true, Some(b.id.as_str())));
    r.until_batch(&b.id, BatchState::Passed).await;
}

/// A member plan closed while the batch is tested makes it stale once it
/// passes: rebuilt, saying why. Every member closed abandons it: its job
/// taken back, its branch removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_plan_closed_makes_the_batch_stale_and_every_member_closed_abandons_it() {
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    branch(r.ws.path(), "b", "b.txt", "b's");
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    let id = batch_id();
    let tip = r.batch_built_by_hand(&id, &[("p1", "a"), ("p2", "b")]).await;
    // Its job queued and not yet run.
    let ask = sbxw_core::testq::Ask { sandbox: "myapp", tests: &PlanTests { command: COMMAND.into(), timeout_minutes: 5 }, key: "k-batch", commit: &tip, plan: None, by: "sbxw", rerun: false };
    let (job, _) = r.app.tests.lock().unwrap().request_batch("t-batch".into(), &ask, &id, 6);
    r.app.plans.lock().unwrap().batch_job(&id, 1, &job.id, 7).unwrap();
    r.app.plan_dismiss("p2").unwrap();
    for _ in 0..200 {
        if r.app.batch(&id).unwrap().stale_pending.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(r.app.batch(&id).unwrap().stale_pending.as_deref().unwrap_or("").contains("plan p2 was closed from the Kanban"));
    // The queue runs it (as after a restart): passed, but stale, so rebuilt.
    r.app.tests_resume();
    for _ in 0..800 {
        if r.app.batch(&id).unwrap().ci.builds >= 2 && r.bstate(&id) == BatchState::Passed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let b = r.until_batch(&id, BatchState::Passed).await;
    assert!(b.ci.rebuilt_because.as_deref().unwrap_or("").contains("plan p2 was closed from the Kanban"), "{:?}", b.ci.rebuilt_because);
    // Every member closed: nobody is left to merge it.
    r.app.lead_end(&r.sb).await;
    assert_eq!(r.bstate(&id), BatchState::Abandoned);
    assert_eq!((r.state("p1"), r.state("p2")), (MergeState::Abandoned, MergeState::Abandoned));
    for _ in 0..200 {
        if !r.has_ci_branch(&id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(!r.has_ci_branch(&id), "the abandoned batch's branch is removed");
}

/// After a restart: a batch left building is built again; one left testing
/// on a job the queue no longer has is built and tested again. None is
/// merged.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_picks_up_every_batch_and_merges_none() {
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    branch(r.ws.path(), "b", "b.txt", "b's");
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    let before = r.main();
    let (b1, b2) = (batch_id(), batch_id());
    r.app.plans.lock().unwrap().propose_batch(b1.clone(), "myapp", order(&[("p1", "a")]), "", &[], &|_, _| Ok(()), 4).unwrap();
    r.batch_built_by_hand(&b2, &[("p2", "b")]).await;
    r.app.plans.lock().unwrap().batch_job(&b2, 1, "t-lost", 7).unwrap();
    r.app.tests_resume();
    let x = r.until_batch(&b1, BatchState::Passed).await;
    let y = r.until_batch(&b2, BatchState::Passed).await;
    assert_eq!((x.ci.run, y.ci.run), (2, 2), "both built again");
    assert_eq!(r.runs(), 2);
    assert_eq!(r.main(), before, "nothing merged without the click");
}

/// A member's pinned merge (the phone's path) is refused before anything
/// is read or settled; the batch's merge, with Close threads, keeps a
/// branch that got a commit after the check, as a plan's CI merge does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_members_pinned_merge_is_refused_and_the_batch_merge_keeps_a_branch_with_an_untested_commit() {
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    branch(r.ws.path(), "b", "b.txt", "b's");
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    let b = r.batch(&[("p1", "a"), ("p2", "b")]).await;
    r.until_batch(&b.id, BatchState::Passed).await;
    let calls = r.fake.log().len();
    let pins: crate::svc::plans::MergePins = [("a".to_string(), ("x".to_string(), "y".to_string()))].into_iter().collect();
    let e = r.app.plan_merge_pinned("p1", false, None, Some(&pins)).await.unwrap_err();
    assert!(e.contains("cannot be merged on its own") && e.contains("all or nothing"), "{e}");
    assert_eq!(r.fake.log().len(), calls, "nothing ran");
    let m = r.app.plan("p1").unwrap().merge.unwrap();
    assert_eq!((m.state, m.results.len()), (MergeState::MergedCi, 0), "nothing settled");
    *r.late.lock().unwrap() = Some((r.ws.path().to_path_buf(), "a".into()));
    r.app.batch_merge(&b.id, true).await.unwrap();
    let late = git(r.ws.path(), &["rev-parse", "sbxw/a"]);
    assert!(git(r.ws.path(), &["log", "-1", "--format=%s", &late]).contains("late.txt"), "a's branch kept, with the late commit");
    assert!(git(r.ws.path(), &["branch", "--list", "sbxw/b"]).is_empty(), "b's branch, all merged, is deleted");
    let note = r.app.plan("p1").unwrap().merge.unwrap().results.iter().find(|x| x.thread == "a").and_then(|x| x.note.clone()).unwrap_or_default();
    assert!(note.contains("its branch sbxw/a was kept"), "{note}");
}

/// The batch routes are the person's: the agent listener has none (a
/// sandbox token reaches no batch merge or abandon), and the UI listener
/// refuses a sandbox's token as it does for a plan's merge.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_cannot_merge_or_abandon_a_batch() {
    use tower::ServiceExt;
    if !has_tools() {
        return;
    }
    let r = rig();
    branch(r.ws.path(), "a", "a.txt", "a's");
    r.plan("p1", &["a"], Some(COMMAND));
    let b = r.batch(&[("p1", "a")]).await;
    r.until_batch(&b.id, BatchState::Passed).await;
    r.app.store.update(&r.sb, |x| x.token = Some("tok-myapp".into())).unwrap();
    for path in [format!("/api/batches/{}/merge", b.id), format!("/api/batches/{}/abandon", b.id), "/api/plans/p1/merge".to_string()] {
        let req = |p: &str| axum::http::Request::builder().method("POST").uri(p).header("host", "127.0.0.1:7681").header("content-type", "application/json").header("authorization", "Bearer tok-myapp").body(axum::body::Body::from("{}")).unwrap();
        let agent = crate::http::agent_router(r.app.clone()).oneshot(req(&path)).await.unwrap();
        assert_eq!(agent.status(), axum::http::StatusCode::NOT_FOUND, "{path}: no such route for an agent");
        let ui = crate::http::ui_router(r.app.clone()).oneshot(req(&path)).await.unwrap();
        assert!(ui.status() == axum::http::StatusCode::UNAUTHORIZED || ui.status() == axum::http::StatusCode::FORBIDDEN, "{path}: a sandbox token is not the person's: {}", ui.status());
    }
    assert_eq!(r.bstate(&b.id), BatchState::Passed, "nothing merged or abandoned");
    // The person's own session: abandoned, its branch removed.
    let req = axum::http::Request::builder().method("POST").uri(format!("/api/batches/{}/abandon", b.id)).header("host", "127.0.0.1:7681").header("content-type", "application/json").body(axum::body::Body::from("{}")).unwrap();
    let res = crate::testing::signed_in(r.app.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert_eq!((r.bstate(&b.id), r.state("p1")), (BatchState::Abandoned, MergeState::Abandoned));
    assert!(!r.has_ci_branch(&b.id));
    assert!(r.lead_line("The user abandoned the proposed merge").await.contains("nothing was merged"));
}

/// The batches file: one entry this sbxw cannot read costs that batch
/// alone (its member plan set back, saved), never the others; a file gone
/// sets back every member plan, never leaving one waiting on nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreadable_batch_or_a_missing_batches_file_sets_back_only_its_member_plans() {
    if !has_tools() {
        return;
    }
    let r = rig();
    r.plan("p1", &["a"], Some(COMMAND));
    r.plan("p2", &["b"], Some(COMMAND));
    let (b1, b2) = (batch_id(), batch_id());
    {
        let mut book = r.app.plans.lock().unwrap();
        book.propose_batch(b1.clone(), "myapp", order(&[("p1", "a")]), "", &[], &|_, _| Ok(()), 4).unwrap();
        book.propose_batch(b2.clone(), "myapp", order(&[("p2", "b")]), "", &[], &|_, _| Ok(()), 5).unwrap();
    }
    r.app.persist_plans("myapp");
    let file = r.app.batches_file("myapp");
    let mut list: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 2);
    list[1]["state"] = "not a state".into();
    std::fs::write(&file, serde_json::to_vec(&list).unwrap()).unwrap();
    let plans_file = r._state.path().join(".sbxw/state/plans/myapp.json");
    assert!(plans_file.exists(), "{}", plans_file.display());

    let (again, _) = crate::testing::app_in_with(r._state.path(), sbx_answer);
    assert!(again.batch(&b1).is_some(), "the readable batch loads");
    assert!(again.batch(&b2).is_none());
    assert_eq!(again.plan("p1").unwrap().merge.unwrap().state, MergeState::CiBuilding);
    assert_eq!(again.plan("p2").unwrap().merge.unwrap().state, MergeState::Abandoned, "set back, never left waiting");
    let saved = std::fs::read_to_string(&plans_file).unwrap();
    assert!(saved.contains("abandoned"), "the set-back plan is saved");

    std::fs::remove_file(&file).unwrap();
    let (third, _) = crate::testing::app_in_with(r._state.path(), sbx_answer);
    assert!(third.batch(&b1).is_none());
    assert_eq!(third.plan("p1").unwrap().merge.unwrap().state, MergeState::Abandoned);
    drop(again);
}
