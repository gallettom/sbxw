use super::*;
use crate::plans::{CiSkip, PlanThread, TestsChoice, ThreadState, Variant};
use crate::testq::Attempt;

fn t(name: &str) -> PlanThread {
    PlanThread {
        name: name.into(),
        goal: format!("do {name}"),
        scope: String::new(),
        repo: None,
        model: None,
        effort: None,
        state: ThreadState::Starting,
        summary: String::new(),
        updated_ms: 0,
        set_by: None,
        ticket: None,
    }
}

/// An approved split plan `id` of sandbox "sb" with `names` done and the
/// test command `cmd` (5 min).
fn plan(b: &mut PlanBook, id: &str, names: &[&str], cmd: Option<(&str, u32)>) {
    let threads: Vec<PlanThread> = names.iter().map(|n| t(n)).collect();
    b.propose(id.into(), "sb", &format!("summary {id}"), threads.clone(), Variant::Split, "why", Some("lead"), 1).unwrap();
    b.note_proposed_tests(id, cmd.map(|(c, m)| PlanTests::proposed(Some(c), Some(m)).unwrap().unwrap()));
    b.approve_with(id, threads, None, None, TestsChoice::Approve, 2).unwrap();
    for n in names {
        b.set_thread("sb", n, ThreadState::Done, "ok", false, 3).unwrap();
    }
}

fn std_plan(b: &mut PlanBook, id: &str, names: &[&str]) {
    plan(b, id, names, Some(("make test", 5)));
}

fn ok(_: &Plan, _: &[String]) -> Result<(), String> {
    Ok(())
}

fn order(v: &[(&str, &str)]) -> Vec<BatchThread> {
    v.iter().map(|(p, t)| BatchThread::new(p, t)).collect()
}

fn propose(b: &mut PlanBook, id: &str, v: &[(&str, &str)], now: u64) -> Result<BatchProposed, String> {
    b.propose_batch(id.into(), "sb", order(v), "n", &[], &ok, now)
}

fn built(threads: &[&str], tip: &str) -> Built {
    Built {
        base_branch: "main".into(),
        base: "base1".into(),
        tip: tip.into(),
        merged: threads.iter().enumerate().map(|(i, t)| CiStep { thread: t.to_string(), tip: format!("{t}1"), commit: format!("m{i}") }).collect(),
        skipped: vec![],
    }
}

fn steps(v: &[(&str, &[&str])]) -> Vec<StepFiles> {
    v.iter().map(|(t, f)| StepFiles { thread: t.to_string(), files: f.iter().map(|s| s.to_string()).collect(), more: false }).collect()
}

fn tests(outcome: Outcome) -> CiTests {
    let a = |o| Attempt { outcome: o, duration_ms: 1000, log: format!("/l/{o:?}.log"), tail: format!("tail {o:?}"), failing: vec![] };
    let attempts = if outcome == Outcome::Passed { vec![a(outcome)] } else { vec![a(Outcome::Failed), a(outcome)] };
    CiTests { job: "j1".into(), outcome, reused: false, commit: "tip1".into(), attempts }
}

fn mstate(b: &PlanBook, id: &str) -> MergeState {
    b.get(id).unwrap().merge.as_ref().unwrap().state
}

/// Two plans in batch "b-1", built, tested and passed.
fn passed_batch(b: &mut PlanBook) {
    std_plan(b, "p1", &["a", "b"]);
    std_plan(b, "p2", &["c"]);
    propose(b, "b-1", &[("p1", "a"), ("p2", "c"), ("p1", "b")], 4).unwrap();
    b.batch_built("b-1", 1, built(&["a", "c", "b"], "tip1"), steps(&[("a", &["a.rs"]), ("c", &["c.rs"]), ("b", &["b.rs"])]), 5).unwrap();
    b.batch_job("b-1", 1, "j1", 6).unwrap();
    b.batch_tested("b-1", 1, tests(Outcome::Passed), vec![], 7).unwrap();
}

#[test]
fn a_batch_of_two_plans_is_built_tested_and_merged_by_one_click_for_all() {
    let mut b = PlanBook::new();
    std_plan(&mut b, "p1", &["a", "b"]);
    std_plan(&mut b, "p2", &["c"]);
    let id = batch_id();
    assert!(id.starts_with("b-") && id.len() == 34 && id != batch_id());
    let r = propose(&mut b, "b-1", &[("p1", "a"), ("p2", "c"), ("p1", "b")], 4).unwrap();
    let bt = &r.batch;
    assert_eq!((bt.state, bt.ci.branch.as_str(), bt.ci.worktree.as_str(), bt.ci.run), (BatchState::Building, "sbxw/ci-b-1", ".sbxw-worktrees/.ci-b-1", 1));
    assert_eq!((bt.plans(), bt.threads_of("p1"), bt.tests.command.as_str()), (vec!["p1".to_string(), "p2".into()], vec!["a".to_string(), "b".into()], "make test"));
    // Each member's merge mirrors the batch, has no CI of its own, and
    // offers no click of its own: a view can tell it is a member.
    for p in &r.plans {
        let m = p.merge.as_ref().unwrap();
        assert_eq!((m.state, m.ci.is_none(), m.batch.as_deref()), (MergeState::CiBuilding, true, Some("b-1")));
        let st = crate::plans::merge_status(m);
        assert_eq!((st.can_merge, st.batch.as_deref(), st.ci), (false, Some("b-1"), true), "{st:?}");
    }
    assert_eq!(b.get("p1").unwrap().merge.as_ref().unwrap().order, ["a", "b"]);
    assert_eq!(b.open_batch_of("p2").unwrap().id, "b-1");
    // A member has no merge of its own.
    assert!(b.propose_merge_with("p1", "sb", vec!["a".into()], "n", vec![], true, 5).unwrap_err().contains("is in batch b-1"));
    assert!(b.abandon_merge("p1", 5).unwrap_err().contains("abandon the batch"));
    assert!(b.batch_start_merge("b-1", 5).unwrap_err().contains("cannot be merged yet"));
    // Old runs' answers are dropped; built, then tested.
    assert!(b.batch_built("b-1", 9, built(&["a"], "x"), vec![], 5).is_err());
    let c = b.batch_built("b-1", 1, built(&["a", "c", "b"], "tip1"), steps(&[("a", &["a.rs"])]), 5).unwrap();
    assert_eq!((c.batch.state, c.plans.len()), (BatchState::Testing, 2));
    assert_eq!(mstate(&b, "p2"), MergeState::CiTesting);
    b.batch_job("b-1", 1, "j1", 6).unwrap();
    let c = b.batch_tested("b-1", 1, tests(Outcome::Passed), vec![], 7).unwrap();
    assert_eq!((c.batch.state, mstate(&b, "p1"), mstate(&b, "p2")), (BatchState::Passed, MergeState::MergedCi, MergeState::MergedCi));
    let st = batch_status(&c.batch);
    assert_eq!((st.word, st.can_merge), (MERGED_TO_CI, true));
    let st = crate::plans::merge_status(b.get("p1").unwrap().merge.as_ref().unwrap());
    assert!(!st.can_merge && st.word == MERGED_TO_CI && st.batch.is_some(), "a member Merged to CI offers no click of its own: {st:?}");
    assert!(b.start_merge("p1", None, None, 8).unwrap_err().contains("batch's Merge"));
    let line = crate::messages::batch_passed_line(&c.batch).unwrap();
    assert!(line.contains("batch b-1 of plans p1 (a, b), p2 (c)") && line.contains("or none is") && line.contains("> tail Passed"), "{line}");
    // The click: refused once, then all at once.
    b.batch_start_merge("b-1", 8).unwrap();
    assert_eq!(mstate(&b, "p2"), MergeState::Merging);
    let c = b.batch_click_refused("b-1", "uncommitted edits to a.rs", 9).unwrap();
    assert_eq!((c.batch.state, mstate(&b, "p1")), (BatchState::Passed, MergeState::MergedCi));
    assert!(batch_status(&c.batch).detail.contains("uncommitted edits to a.rs"));
    b.batch_start_merge("b-1", 10).unwrap();
    let c = b.batch_merged("b-1", "fast-forwarded main to tip1", 11).unwrap();
    assert_eq!(c.batch.state, BatchState::Merged);
    for id in ["p1", "p2"] {
        let p = b.get(id).unwrap();
        let m = p.merge.as_ref().unwrap();
        assert_eq!(m.state, MergeState::Merged, "{id}");
        assert_eq!(m.results.len(), m.order.len());
        assert!(m.results.iter().all(|r| r.ok && r.commit.is_some()));
        assert_eq!(crate::plans::merge_status(m).word, MERGED_TO_MAIN);
    }
    assert_eq!(b.get("p1").unwrap().merged_threads().len(), 2);
    assert!(b.open_batch_of("p1").is_none(), "a merged batch holds no plan");
}

#[test]
fn only_plans_ci_applies_to_with_one_command_and_limit_are_batched_and_the_refusal_says_why() {
    let mut b = PlanBook::new();
    std_plan(&mut b, "p1", &["a", "b"]);
    std_plan(&mut b, "p2", &["c", "d"]);
    plan(&mut b, "p3", &["e"], Some(("make check", 5)));
    plan(&mut b, "p4", &["f"], Some(("make test", 30)));
    plan(&mut b, "p5", &["g"], None);
    let threads = vec![t("h")];
    b.propose("p6".into(), "sb", "s", threads.clone(), Variant::Shared, "why", Some("lead"), 1).unwrap();
    b.note_proposed_tests("p6", PlanTests::proposed(Some("make test"), Some(5)).unwrap());
    b.approve_with("p6", threads, None, None, TestsChoice::Approve, 2).unwrap();
    b.set_thread("sb", "h", ThreadState::Done, "ok", false, 3).unwrap();
    let e = |b: &mut PlanBook, v: &[(&str, &str)]| propose(b, "b-x", v, 4).unwrap_err();
    let six = [("p1", "a"), ("p1", "b"), ("p2", "c"), ("p2", "d"), ("p3", "e"), ("p4", "f")];
    assert!(e(&mut b, &six).contains("at most 5 branches"));
    assert!(e(&mut b, &[]).contains("name the threads"));
    let w = e(&mut b, &[("p1", "a"), ("p3", "e")]);
    assert!(w.contains("plans p1 and p3 cannot be batched together") && w.contains("\"make check\""), "{w}");
    assert!(e(&mut b, &[("p1", "a"), ("p4", "f")]).contains("30 min"), "the time limit differs");
    assert!(e(&mut b, &[("p5", "g")]).contains("no approved test command"));
    assert!(e(&mut b, &[("p6", "h")]).contains("shared plan"));
    assert!(e(&mut b, &[("p1", "a"), ("p1", "a")]).contains("named twice"));
    assert!(e(&mut b, &[("p1", "a"), ("p2", "a")]).contains("named for plans p1 and p2"));
    assert!(e(&mut b, &[("p1", "zz")]).contains("not a thread of plan p1"));
    assert!(e(&mut b, &[("nope", "a")]).contains("no plan 'nope'"));
    // The daemon's own check (threads outside the workspace's repository).
    let repo = |p: &Plan, _: &[String]| if p.id == "p2" { Err("thread \"c\" works in other, not in the workspace's repository".to_string()) } else { Ok(()) };
    let w = b.propose_batch("b-x".into(), "sb", order(&[("p1", "a"), ("p2", "c")]), "n", &[], &repo, 4).unwrap_err();
    assert!(w.starts_with("plan p2 cannot be batched: thread \"c\" works in other"), "{w}");
    // Risky: alone, or not at all.
    let risky = vec!["p2".to_string()];
    let w = b.propose_batch("b-x".into(), "sb", order(&[("p1", "a"), ("p2", "c")]), "n", &risky, &ok, 4).unwrap_err();
    assert!(w.contains("plan p2 is flagged risky: it goes in a batch alone"), "{w}");
    // A thread not done.
    b.set_thread("sb", "d", ThreadState::Working, "more", false, 4).unwrap();
    assert!(e(&mut b, &[("p2", "d")]).contains("\"d\" of plan p2 is not done"));
    let r = b.propose_batch("b-r".into(), "sb", order(&[("p2", "c")]), "n", &risky, &ok, 5).unwrap();
    assert!(r.batch.risky);
    // In one open batch at a time.
    let w = propose(&mut b, "b-y", &[("p1", "a"), ("p2", "c")], 6).unwrap_err();
    assert!(w.contains("plan p2 is already in batch b-r"), "{w}");
    assert!(b.batch("b-y").is_none() && b.get("p1").unwrap().merge.is_none(), "a refusal changes nothing");
}

#[test]
fn a_plans_own_ci_run_is_replaced_by_the_batch_and_one_being_built_waits() {
    let mut b = PlanBook::new();
    std_plan(&mut b, "p1", &["a"]);
    std_plan(&mut b, "p2", &["c"]);
    b.propose_merge_with("p1", "sb", vec!["a".into()], "n", vec![], true, 4).unwrap();
    assert!(propose(&mut b, "b-1", &[("p1", "a"), ("p2", "c")], 5).unwrap_err().contains("CI branch of plan p1 is being built"));
    b.ci_built("p1", 1, built(&["a"], "t"), 5).unwrap();
    b.ci_job("p1", 1, "own-job", 6).unwrap();
    let r = propose(&mut b, "b-1", &[("p1", "a"), ("p2", "c")], 7).unwrap();
    assert_eq!(r.dropped, vec![DroppedCi { plan: "p1".into(), branch: "sbxw/ci-p1".into(), job: Some("own-job".into()) }]);
    assert!(b.get("p1").unwrap().ci().is_none(), "no CI run of its own");
    assert!(b.ci_tested("p1", 1, tests(Outcome::Passed), 8).is_err(), "its old run's answer is dropped");
    assert!(b.ci_in_flight().is_empty(), "the daemon resumes no plan run for a member");
}

#[test]
fn a_failure_names_the_conflict_or_the_attempts_failing_tests_rerun_alone_and_attribution() {
    let mut b = PlanBook::new();
    std_plan(&mut b, "p1", &["a", "b"]);
    std_plan(&mut b, "p2", &["c"]);
    propose(&mut b, "b-1", &[("p1", "a"), ("p2", "c")], 4).unwrap();
    b.batch_partial("b-1", 1, built(&["a"], "x").merged, 5).unwrap();
    let f = CiFailure { kind: CiFailKind::Conflict, thread: Some("c".into()), files: vec!["x.rs".into()], text: "sbxw/c conflicts in x.rs".into() };
    let c = b.batch_failed("b-1", 1, f, 5).unwrap();
    assert_eq!((c.batch.state, mstate(&b, "p1"), mstate(&b, "p2")), (BatchState::Failed, MergeState::CiFailed, MergeState::CiFailed));
    let line = crate::messages::batch_failed_line(&c.batch).unwrap();
    assert!(line.contains("sbxw/c (plan p2) conflicts in x.rs") && line.contains("after merging a") && line.contains("No tests ran"), "{line}");
    // Proposed again with the same threads: the tests fail.
    let r = propose(&mut b, "b-2", &[("p1", "a"), ("p1", "b"), ("p2", "c")], 6).unwrap();
    assert_eq!(r.replaced[0].id, "b-1");
    let mut st = steps(&[("a", &["src/a.rs", "shared.rs"]), ("b", &["src/b.rs", "shared.rs"]), ("c", &["src/c.rs"])]);
    st.push(StepFiles { thread: "z".into(), files: vec![], more: false });
    b.batch_built("b-2", 1, built(&["a", "b", "c"], "tip2"), st, 7).unwrap();
    let failed = vec![
        FailedTestIn { name: "c::works".into(), files: vec!["src/c.rs".into()], alone: Some(Outcome::Failed) },
        FailedTestIn { name: "a::flaky".into(), files: vec!["src/a.rs".into()], alone: Some(Outcome::Passed) },
        FailedTestIn { name: "both".into(), files: vec!["shared.rs".into()], alone: None },
        FailedTestIn { name: "outside".into(), files: vec!["README.md".into()], alone: Some(Outcome::Failed) },
        FailedTestIn { name: "nameless".into(), files: vec![], alone: None },
    ];
    let c = b.batch_tested("b-2", 1, tests(Outcome::Failed), failed, 8).unwrap();
    let ft = &c.batch.failed_tests;
    assert_eq!(ft[0].attributed, Some(BatchThread::new("p2", "c")));
    assert_eq!((ft[1].attributed.as_ref().map(|a| a.thread.as_str()), ft[1].alone_words()), (Some("a"), "passed alone: possibly flaky"));
    assert!(ft[2].attributed.is_none() && ft[2].why_not.as_deref().unwrap().contains("sbxw/a and sbxw/b all changed shared.rs"), "{:?}", ft[2]);
    assert!(ft[3].why_not.as_deref().unwrap().contains("no thread of the batch changed README.md"));
    assert!(ft[4].why_not.as_deref().unwrap().contains("named no file"));
    let line = crate::messages::batch_failed_line(&c.batch).unwrap();
    for want in [
        "=== Attempt 1 of 2 ===",
        "=== Attempt 2 of 2 ===",
        "/l/Failed.log",
        "> tail Failed",
        "- c::works: failed alone: a real failure; attributed to sbxw/c (plan p2): its merge step changed src/c.rs",
        "- a::flaky: passed alone: possibly flaky; attributed to sbxw/a (plan p1)",
        "- both: not run alone; not attributed: sbxw/a and sbxw/b all changed shared.rs",
        "- outside: failed alone: a real failure; not attributed: no thread of the batch changed README.md",
        "never hide it",
    ] {
        assert!(line.contains(want), "{want}: {line}");
    }
    // A step whose list is incomplete leaves the failure unattributed.
    let more = vec![StepFiles { thread: "a".into(), files: vec!["x".into()], more: false }, StepFiles { thread: "b".into(), files: vec![], more: true }];
    assert!(attribute(&["x".into()], &more).unwrap_err().contains("sbxw/b changed more files than sbxw keeps"));
    assert!(attribute(&["y".into()], &more).is_err());
    let long = StepFiles { thread: "a".into(), files: (0..MAX_STEP_FILES + 3).map(|i| format!("f{i}")).collect(), more: false };
    let r = propose(&mut b, "b-3", &[("p1", "a")], 9).unwrap();
    let c = b.batch_built(&r.batch.id, 1, built(&["a"], "t3"), vec![long], 10).unwrap();
    assert_eq!((c.batch.steps[0].files.len(), c.batch.steps[0].more), (MAX_STEP_FILES, true), "kept up to the cap, and said");
    // The test command named no test: nothing attributed, the lead told so.
    let c = b.batch_tested("b-3", 1, tests(Outcome::Failed), vec![], 11).unwrap();
    assert!(crate::messages::batch_failed_line(&c.batch).unwrap().contains("named no failing test"));
}

#[test]
fn proposed_again_after_a_failure_without_the_failing_plan_the_batch_starts_fresh() {
    let mut b = PlanBook::new();
    std_plan(&mut b, "p1", &["a"]);
    std_plan(&mut b, "p2", &["c"]);
    std_plan(&mut b, "p3", &["e"]);
    propose(&mut b, "b-1", &[("p1", "a"), ("p2", "c"), ("p3", "e")], 4).unwrap();
    b.batch_built("b-1", 1, built(&["a", "c", "e"], "tip1"), steps(&[("c", &["c.rs"])]), 5).unwrap();
    b.batch_job("b-1", 1, "j1", 6).unwrap();
    let failed = vec![FailedTestIn { name: "c::t".into(), files: vec!["c.rs".into()], alone: Some(Outcome::Failed) }];
    b.batch_tested("b-1", 1, tests(Outcome::Failed), failed, 7).unwrap();
    // A plan left out of the failed batch stays where the failure left it.
    let r = propose(&mut b, "b-2", &[("p1", "a"), ("p3", "e")], 8).unwrap();
    let old = b.batch("b-1").unwrap();
    assert_eq!((old.state, old.replaced_by.as_deref()), (BatchState::Replaced, Some("b-2")));
    assert_eq!(r.batch.replaces, ["b-1"]);
    let n = &r.batch;
    assert_eq!((n.ci.run, n.ci.builds, n.ci.tip.is_none(), n.ci.job.is_none(), n.ci.tests.is_none(), n.ci.failure.is_none()), (1, 1, true, true, true, true), "keeps nothing of the failed run");
    assert!(n.steps.is_empty() && n.failed_tests.is_empty());
    assert_eq!(mstate(&b, "p1"), MergeState::CiBuilding);
    assert_eq!((mstate(&b, "p2"), b.open_batch_of("p2").is_none()), (MergeState::CiFailed, true), "left out: free, its failure on record");
    // The plan left out may be proposed alone, in a batch or on its own.
    b.propose_merge_with("p2", "sb", vec!["c".into()], "n", vec![], true, 9).unwrap();
    assert!(b.get("p2").unwrap().ci().is_some());
}

#[test]
fn a_passed_batch_goes_stale_when_main_a_branch_or_a_member_plan_changes_and_is_rebuilt_whole() {
    let mut b = PlanBook::new();
    passed_batch(&mut b);
    let c = b.batch_stale("b-1", "base2", None, 8).unwrap();
    assert_eq!((c.batch.state, mstate(&b, "p1"), mstate(&b, "p2")), (BatchState::Stale, MergeState::CiStale, MergeState::CiStale));
    assert!(!batch_status(&c.batch).can_merge);
    let (c, run) = b.batch_rebuild("b-1", "base2", 9).unwrap();
    assert_eq!((run, c.batch.ci.builds, c.batch.state, c.batch.steps.is_empty()), (2, 2, BatchState::Building, true));
    let line = crate::messages::batch_rebuild_line(&c.batch).unwrap();
    assert!(line.contains("main moved from base1 to base2") && line.contains("rebuilds the whole batch"), "{line}");
    // Main moves again while it rebuilds: coalesced on the newest.
    let (_, run) = b.batch_rebuild("b-1", "base3", 10).unwrap();
    assert_eq!(run, 3);
    assert!(b.batch_built("b-1", 2, built(&["a"], "t"), vec![], 11).is_err(), "the dropped run's answer is ignored");
    // A member plan closed while it builds: stale once it passes.
    b.batch_built("b-1", 3, built(&["a", "c", "b"], "t3"), vec![], 11).unwrap();
    b.dismiss("p2", 12).unwrap();
    assert_eq!(b.batch("b-1").unwrap().stale_pending.as_deref(), Some("plan p2 was closed from the Kanban"));
    let c = b.batch_tested("b-1", 3, tests(Outcome::Passed), vec![], 13).unwrap();
    assert_eq!(c.batch.state, BatchState::Stale);
    let (c, _) = b.batch_rebuild("b-1", "base1", 14).unwrap();
    assert!(c.batch.ci.rebuilt_because.as_deref().unwrap().contains("plan p2 was closed from the Kanban"), "{:?}", c.batch.ci.rebuilt_because);
    // A member's branch moved while it is Merged to CI.
    let c = b.batch_built("b-1", 4, built(&["a", "c", "b"], "t4"), vec![], 15).unwrap();
    let base = c.batch.ci.base.clone().unwrap();
    b.batch_tested("b-1", 4, tests(Outcome::Passed), vec![], 16).unwrap();
    let c = b.batch_stale("b-1", &base, Some("sbxw/a has 1 commit the CI branch did not test"), 17).unwrap();
    assert!(batch_status(&c.batch).why_not.unwrap().starts_with("sbxw/a has 1 commit"));
    // Reopened (Team on again) and closed (lead ended) members.
    let (_, run) = b.batch_rebuild("b-1", &base, 18).unwrap();
    b.batch_built("b-1", run, built(&["a", "c", "b"], "t5"), vec![], 19).unwrap();
    b.batch_tested("b-1", run, tests(Outcome::Passed), vec![], 20).unwrap();
    let ended = b.end_lead("sb", 21);
    assert!(ended.iter().all(|p| p.merge.as_ref().is_none_or(|m| m.state == MergeState::Abandoned)), "every member closed: abandoned, nothing merged");
    assert_eq!(b.batch("b-1").unwrap().state, BatchState::Abandoned);
}

#[test]
fn a_member_reopened_makes_its_passed_batch_stale() {
    let mut b = PlanBook::new();
    passed_batch(&mut b);
    // One member closed by hand (as end_lead marks it), then reopened.
    b.plans.get_mut("p2").unwrap().closed = true;
    let back = b.resume_lead("sb", 8);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].merge.as_ref().unwrap().state, MergeState::CiStale, "the plan handed back is the one the batch changed");
    assert_eq!(b.batch("b-1").unwrap().ci.stale_because.as_deref(), Some("plan p2 was reopened (Team mode on again)"));
}

#[test]
fn rebuilds_run_one_at_a_time_oldest_first_across_plans_and_batches() {
    let mut b = PlanBook::new();
    passed_batch(&mut b); // passed at 7
    std_plan(&mut b, "p3", &["e"]);
    b.propose_merge_with("p3", "sb", vec!["e".into()], "n", vec![], true, 4).unwrap();
    b.ci_built("p3", 1, built(&["e"], "t"), 5).unwrap();
    b.ci_tested("p3", 1, tests(Outcome::Passed), 9).unwrap(); // passed at 9
    assert_eq!(b.next_rebuild("sb"), None);
    b.ci_stale("p3", "base2", 10).unwrap();
    b.batch_stale("b-1", "base2", None, 10).unwrap();
    assert_eq!(b.next_rebuild("sb"), Some(Rebuild::Batch("b-1".into())), "the batch passed first");
    assert_eq!(b.ci_next_rebuild("sb"), None, "a plan waits for the batch's turn");
    b.batch_rebuild("b-1", "base2", 11).unwrap();
    assert_eq!(b.next_rebuild("sb"), None, "one rebuild at a time");
    b.batch_built("b-1", 2, built(&["a", "c", "b"], "t2"), vec![], 12).unwrap();
    assert_eq!(b.next_rebuild("sb"), None, "still testing");
    b.batch_tested("b-1", 2, tests(Outcome::Passed), vec![], 13).unwrap();
    assert_eq!(b.next_rebuild("sb"), Some(Rebuild::Plan("p3".into())));
    assert_eq!(b.ci_next_rebuild("sb").as_deref(), Some("p3"));
    b.ci_rebuild("p3", "base2", 14).unwrap();
    b.batch_stale("b-1", "base3", None, 15).unwrap();
    assert_eq!(b.next_rebuild("sb"), None, "the plan's rebuild holds the batch too");
    assert_eq!(b.batch_in_flight(), vec![]);
}

#[test]
fn the_click_is_all_or_nothing_and_abandon_frees_every_plan() {
    let mut b = PlanBook::new();
    passed_batch(&mut b);
    // A member that no longer waits on the batch: nothing starts.
    let saved = b.plans.get("p2").unwrap().clone();
    b.plans.get_mut("p2").unwrap().merge.as_mut().unwrap().batch = Some("b-other".into());
    assert!(b.batch_start_merge("b-1", 8).unwrap_err().contains("plan p2 no longer waits on batch b-1"));
    assert_eq!((b.batch("b-1").unwrap().state, mstate(&b, "p1")), (BatchState::Passed, MergeState::MergedCi), "nothing changed");
    b.plans.insert("p2".into(), saved);
    // Abandoned by the person: every member, at once.
    let c = b.abandon_batch("b-1", 9).unwrap();
    assert_eq!(c.batch.state, BatchState::Abandoned);
    for id in ["p1", "p2"] {
        let m = b.get(id).unwrap().merge.as_ref().unwrap();
        assert_eq!((m.state, m.abandoned_ms), (MergeState::Abandoned, Some(9)));
    }
    assert!(b.abandon_batch("b-1", 10).unwrap_err().contains("already abandoned"));
    b.propose_merge_with("p1", "sb", vec!["a".into(), "b".into()], "n", vec![], true, 11).unwrap();
    // Building or merging: not abandoned.
    std_plan(&mut b, "p4", &["g"]);
    propose(&mut b, "b-4", &[("p4", "g")], 12).unwrap();
    assert!(b.abandon_batch("b-4", 13).unwrap_err().contains("being built"));
}

#[test]
fn batches_round_trip_load_entry_by_entry_and_an_orphaned_member_is_set_back() {
    let mut b = PlanBook::new();
    passed_batch(&mut b);
    std_plan(&mut b, "p3", &["e"]);
    propose(&mut b, "b-3", &[("p3", "e")], 8).unwrap();
    let file = serde_json::to_string(&b.batches_of("sb")).unwrap();
    let (back, bad) = parse_batches(&file).unwrap();
    assert!(bad.is_empty());
    assert_eq!(back, b.batches_of("sb"), "what is written loads again");
    // One unreadable batch hides no other.
    let mut list: Vec<serde_json::Value> = serde_json::from_str(&file).unwrap();
    list[1]["state"] = "weird".into();
    let (back, bad) = parse_batches(&serde_json::to_string(&list).unwrap()).unwrap();
    assert_eq!((back.len(), back[0].id.as_str()), (1, "b-1"));
    assert!(bad[0].starts_with("b-3:"), "{bad:?}");
    assert!(parse_batches("{}").is_none());
    // Loaded without b-3: its member is set back, never stuck waiting.
    let mut fresh = PlanBook::load(b.list());
    let set_back = fresh.load_batches(back, 20);
    assert_eq!(set_back.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p3"]);
    let m = fresh.get("p3").unwrap().merge.as_ref().unwrap();
    assert_eq!((m.state, m.abandoned_ms), (MergeState::Abandoned, Some(20)));
    assert!(fresh.log_of("p3").entries.iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("batch b-3 was not found"))));
    assert_eq!(mstate(&fresh, "p1"), MergeState::MergedCi, "a member of a batch that loaded is as it was");
    fresh.propose_merge_with("p3", "sb", vec!["e".into()], "n", vec![], true, 21).unwrap();
    // A plan merged with a batch that is gone stays merged.
    b.batch_start_merge("b-1", 9).unwrap();
    b.batch_merged("b-1", "ff", 10).unwrap();
    let mut fresh = PlanBook::load(b.list());
    let only_b3 = b.batches_of("sb").into_iter().filter(|x| x.id == "b-3");
    assert!(fresh.load_batches(only_b3, 20).is_empty());
    assert_eq!(mstate(&fresh, "p1"), MergeState::Merged);
    // Pruned with its plans.
    let mut b2 = PlanBook::new();
    passed_batch(&mut b2);
    b2.abandon_batch("b-1", 9).unwrap();
    for n in ["a", "b", "c"] {
        b2.set_thread("sb", n, ThreadState::Failed, "x", true, 9).unwrap();
    }
    b2.end_lead("sb", 9);
    assert_eq!(b2.prune(10 + crate::plans::PRUNE_AFTER_MS + 1, crate::plans::PRUNE_AFTER_MS), ["sb"]);
    assert!(b2.batches_of("sb").is_empty());
}

#[test]
fn a_batch_skipped_thread_is_said_and_merged_as_nothing_to_merge() {
    let mut b = PlanBook::new();
    std_plan(&mut b, "p1", &["a", "b"]);
    propose(&mut b, "b-1", &[("p1", "a"), ("p1", "b")], 4).unwrap();
    let mut bt = built(&["a"], "tip1");
    bt.skipped = vec![CiSkip { thread: "b".into(), why: "sbxw/b is gone".into() }];
    b.batch_built("b-1", 1, bt, vec![], 5).unwrap();
    let c = b.batch_tested("b-1", 1, tests(Outcome::Passed), vec![], 6).unwrap();
    assert!(batch_status(&c.batch).detail.contains("Nothing to merge for: b (sbxw/b is gone)"));
    assert!(crate::messages::batch_passed_line(&c.batch).unwrap().contains("Nothing to merge for: b (sbxw/b is gone)."));
    b.batch_start_merge("b-1", 7).unwrap();
    b.batch_merged("b-1", "ff", 8).unwrap();
    let m = b.get("p1").unwrap().merge.clone().unwrap();
    assert_eq!(m.results[1].note.as_deref(), Some("nothing to merge, sbxw/b is gone"));
    assert_eq!(m.state, MergeState::Merged);
}
