use super::*;
use crate::plans::{TestsChoice, ThreadState};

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

fn proposed(b: &mut PlanBook, names: &[&str]) -> Plan {
    let (p, warning) = b
        .propose_noted("p-1".into(), "sb", "the summary", "## Why\nthree areas", names.iter().map(|n| t(n)).collect(), Variant::Split, "why", Some("lead"), 1)
        .unwrap();
    assert_eq!(warning, None);
    p
}

fn remark(target: Target, kind: RemarkKind, text: &str) -> RemarkDraft {
    RemarkDraft { target, kind, quote: String::new(), range: None, text: text.into() }
}

fn comment(b: &mut PlanBook, target: Target) -> String {
    b.draft_remark("p-1", remark(target, RemarkKind::Comment, "say more"), 2).unwrap().1
}

fn done(ids: &[&str]) -> Vec<OutcomeIn> {
    ids.iter().map(|r| OutcomeIn { remark: r.to_string(), outcome: Outcome::Done, answer: String::new() }).collect()
}

fn revision(names: &[&str], outcomes: Vec<OutcomeIn>) -> Revision {
    Revision {
        summary: "the summary, v2".into(),
        note_md: "## Why\nthree areas".into(),
        threads: names.iter().map(|n| t(n)).collect(),
        variant: Variant::Split,
        justification: "why".into(),
        outcomes,
        ..Revision::default()
    }
}

#[test]
fn a_round_of_remarks_asks_for_changes_and_holds_the_plan() {
    let mut b = PlanBook::new();
    let p = proposed(&mut b, &["api"]);
    assert_eq!(b.ask_for_changes(&p.id, 2).unwrap_err(), "no remark to send: write one, or approve or refuse the plan");
    let r1 = comment(&mut b, Target::Goal("api".into()));
    // Drafts stay on the plan, as written, until sent.
    let p = b.get("p-1").unwrap();
    assert_eq!((p.state, p.drafts().count(), p.remark(&r1).unwrap().draft), (PlanState::Pending, 1, true));
    let (p, round) = b.ask_for_changes("p-1", 3).unwrap();
    assert_eq!((p.state, round.n, round.version, round.remarks.clone()), (PlanState::ChangesAsked, 1, 1, vec![r1.clone()]));
    assert_eq!((p.drafts().count(), p.remark(&r1).unwrap().round), (0, Some(1)));
    assert_eq!(p.unanswered().len(), 1);
    // Still the sandbox's one pending plan: no other proposal, the lead's
    // requests find it, it starts nothing and is not approved until v2...
    let e = b.propose("p-2".into(), "sb", "s", vec![t("x")], Variant::Split, "why", None, 4).unwrap_err();
    assert!(e.contains("p-1") && e.contains("revise_plan"), "{e}");
    assert_eq!(b.plan_for_request("sb", None).as_deref(), Some("p-1"));
    let e = b.approve("p-1", vec![t("api")], None, None, 4).unwrap_err();
    assert!(e.contains("next version"), "{e}");
    assert!(b.draft_remark("p-1", remark(Target::Summary, RemarkKind::Unclear, ""), 4).is_err(), "no remark while v2 is awaited");
    assert_eq!(crate::team::team_state(b.get("p-1").unwrap()), "proposed");
    // ...a lead moved to another session is still named on it...
    assert_eq!(b.set_lead_name("sb", "lead-2", 4).len(), 1);
    // ...and the person can still refuse it.
    let mut other = PlanBook::load(b.list());
    assert_eq!(other.refuse("p-1", Some("no".into()), 5).unwrap().state, PlanState::Refused);
    // Lead mode ending refuses it, as a pending one.
    let ended = b.end_lead("sb", 5);
    assert_eq!((ended.len(), ended[0].state), (1, PlanState::Refused));
}

#[test]
fn remarks_are_checked_against_the_version() {
    let mut b = PlanBook::new();
    let p = proposed(&mut b, &["api"]);
    let mut draft = |d: RemarkDraft| b.draft_remark(&p.id, d, 2).map(|(_, id)| id);
    // A target names something the version has.
    let e = draft(remark(Target::Thread("web".into()), RemarkKind::Remove, "")).unwrap_err();
    assert_eq!(e, "version 1 of plan p-1 has no thread:web");
    assert!(draft(remark(Target::Tests, RemarkKind::Unclear, "")).unwrap_err().contains("has no tests"));
    assert!("thread:Bad".parse::<Target>().is_err() && "thread:a:owns".parse::<Target>().is_err() && "plan".parse::<Target>().is_err());
    for s in ["summary", "note", "variant", "tests", "global", "thread:api", "thread:api:goal", "thread:api:scope"] {
        assert_eq!(s.parse::<Target>().unwrap().to_string(), s);
    }
    // The global comment, and only it, targets global; words where needed.
    assert!(draft(remark(Target::Global, RemarkKind::Comment, "x")).is_err());
    assert!(draft(remark(Target::Summary, RemarkKind::Global, "x")).is_err());
    assert_eq!(draft(remark(Target::Note, RemarkKind::Replace, " ")).unwrap_err(), "a replace remark needs words");
    // Words are refused over the limit, never cut; so is a long quote.
    let e = draft(remark(Target::Summary, RemarkKind::Comment, &"é".repeat(MAX_TEXT + 1))).unwrap_err();
    assert!(e.contains(&MAX_TEXT.to_string()), "{e}");
    let long_quote = RemarkDraft { quote: "x".repeat(MAX_BRIEF + 1), ..remark(Target::Summary, RemarkKind::Remove, "") };
    assert!(draft(long_quote).is_err());
    let backwards = RemarkDraft { range: Some(ByteRange { start: 5, end: 2 }), ..remark(Target::Summary, RemarkKind::Remove, "") };
    assert!(draft(backwards).is_err());
    // One-press kinds need no words; the quote and range are kept as drawn.
    let passage = RemarkDraft { quote: " three areas ".into(), range: Some(ByteRange { start: 6, end: 19 }), ..remark(Target::Note, RemarkKind::Split, "") };
    let r1 = draft(passage).unwrap();
    // A second global comment replaces the first's words.
    let g = draft(remark(Target::Global, RemarkKind::Global, "first")).unwrap();
    assert_eq!(draft(remark(Target::Global, RemarkKind::Global, "second")).unwrap(), g);
    let p = b.get("p-1").unwrap();
    assert_eq!((p.drafts().count(), p.remark(&g).unwrap().text.as_str()), (2, "second"));
    assert_eq!((p.remark(&r1).unwrap().quote.as_str(), p.remark(&r1).unwrap().range), (" three areas ", Some(ByteRange { start: 6, end: 19 })));
    // Drafts are edited and dropped; an id is never given twice.
    assert_eq!(b.edit_draft("p-1", &g, "", 3).unwrap_err(), "a global remark needs words");
    assert_eq!(b.edit_draft("p-1", &g, "third", 3).unwrap().remark(&g).unwrap().text, "third");
    b.drop_draft("p-1", &g, 3).unwrap();
    assert!(b.drop_draft("p-1", &g, 3).is_err());
    let next = comment(&mut b, Target::Summary);
    assert_eq!((r1.as_str(), g.as_str(), next.as_str()), ("r1", "r2", "r3"));
    // A note-less version takes no remark on its note.
    let mut b = PlanBook::new();
    b.propose("p-1".into(), "sb", "s", vec![t("api")], Variant::Split, "why", None, 1).unwrap();
    assert!(b.draft_remark("p-1", remark(Target::Note, RemarkKind::Unclear, ""), 2).unwrap_err().contains("has no note"));
}

#[test]
fn a_new_version_answers_every_remark_of_the_round() {
    let mut b = PlanBook::new();
    let p = proposed(&mut b, &["api", "web"]);
    let v1 = p.current_version();
    let r1 = comment(&mut b, Target::Thread("api".into()));
    let r2 = comment(&mut b, Target::Summary);
    // Only a plan whose changes were asked takes a new version.
    assert!(b.revise("p-1", "sb", revision(&["api"], vec![]), 3).unwrap_err().contains("asked for no changes"));
    b.ask_for_changes("p-1", 3).unwrap();
    assert!(b.revise("p-1", "other", revision(&["api"], done(&[&r1, &r2])), 4).is_err(), "another sandbox's lead");
    // Missing outcomes are named.
    let e = b.revise("p-1", "sb", revision(&["api"], vec![]), 4).unwrap_err();
    assert_eq!(e, "every remark of round 1 needs an outcome (done, partly, not_done or question): r1, r2 have none");
    let e = b.revise("p-1", "sb", revision(&["api"], done(&[&r1])), 4).unwrap_err();
    assert!(e.ends_with("r2 has none"), "{e}");
    // Not done and a question back need an answer; a remark once, and of the round.
    let mut not_done = done(&[&r1, &r2]);
    not_done[1].outcome = Outcome::NotDone;
    assert_eq!(b.revise("p-1", "sb", revision(&["api"], not_done.clone()), 4).unwrap_err(), "r2: not_done needs an answer (why not, or the question)");
    assert!(b.revise("p-1", "sb", revision(&["api"], done(&[&r1, &r2, &r1])), 4).unwrap_err().contains("two outcomes"));
    assert!(b.revise("p-1", "sb", revision(&["api"], done(&[&r1, &r2, "r9"])), 4).unwrap_err().contains("not a remark of round 1"));
    // A new version is checked as a proposal.
    assert!(b.revise("p-1", "sb", revision(&[], done(&[&r1, &r2])), 4).is_err());
    let e = b.revise("p-1", "sb", Revision { note_md: "x".repeat(MAX_BRIEF + 1), ..revision(&["api"], done(&[&r1, &r2])) }, 4).unwrap_err();
    assert!(e.contains("plan note"), "{e}");
    assert_eq!(b.get("p-1").unwrap().state, PlanState::ChangesAsked, "nothing changed by a refused version");
    not_done[1].answer = "the summary says it".into();
    let (p, warning) = b.revise("p-1", "sb", revision(&["api"], not_done), 5).unwrap();
    assert_eq!(warning, None);
    // v1 is frozen as it was; the plan's fields are v2's; the id stays.
    assert_eq!((p.id.as_str(), p.state, p.version_n(), p.summary.as_str()), ("p-1", PlanState::Pending, 2, "the summary, v2"));
    assert_eq!(p.version(1).unwrap(), v1);
    assert_eq!((p.version(2).unwrap().proposed_ms, p.version(3)), (5, None));
    let r2 = p.remark(&r2).unwrap().outcome.clone().unwrap();
    assert_eq!((r2.outcome, r2.answer.as_str(), r2.version), (Outcome::NotDone, "the summary says it", 2));
    assert!(p.unanswered().is_empty());
    // The person remarks on v2 and asks again: round 2 is on v2.
    let r3 = comment(&mut b, Target::Thread("api".into()));
    let (_, round) = b.ask_for_changes("p-1", 6).unwrap();
    assert_eq!((round.n, round.version, round.remarks), (2, 2, vec![r3]));
    assert!(b.log_of("p-1").entries.iter().any(|e| e.data["version"] == 2));
}

#[test]
fn the_plan_note_is_refused_when_long_and_warned_when_missing() {
    assert_eq!(plan_note("  ## Why\n "), Ok(("## Why".into(), None)));
    assert_eq!(plan_note(""), Ok((String::new(), Some(PLAN_NOTE_WARNING))), "optional for this release");
    assert_eq!(plan_note_with("", true), Err(PLAN_NOTE_WARNING.to_string()), "the next release flips one switch");
    let e = plan_note(&"é".repeat(MAX_BRIEF + 1)).unwrap_err();
    assert!(e.contains("plan note") && e.contains(&MAX_BRIEF.to_string()), "{e}");
    // A proposal without one is made, with the warning to pass on.
    let mut b = PlanBook::new();
    let (p, w) = b.propose_noted("p-1".into(), "sb", "s", " ", vec![t("a")], Variant::Split, "why", None, 1).unwrap();
    assert_eq!((p.review.note_md.as_str(), w), ("", Some(PLAN_NOTE_WARNING)));
    assert!(b.propose_noted("p-2".into(), "sb2", "s", &"x".repeat(MAX_BRIEF + 1), vec![t("a")], Variant::Split, "why", None, 1).is_err());
}

#[test]
fn versions_diff_by_thread_name_through_renames() {
    let mut b = PlanBook::new();
    proposed(&mut b, &["api", "web", "docs"]);
    let r1 = comment(&mut b, Target::Thread("web".into()));
    b.ask_for_changes("p-1", 3).unwrap();
    // v2: web renamed to front with a new goal, docs removed, cli added,
    // api's model set; the note gains words.
    let mut rev = revision(&["api", "front", "cli"], done(&[&r1]));
    rev.threads[0].model = Some("claude-opus-5-5".into());
    rev.threads[1].goal = "do the web page".into();
    rev.renamed.insert("front".into(), "web".into());
    rev.note_md = "## Why\nthree separate areas".into();
    b.revise("p-1", "sb", rev, 4).unwrap();
    let p = b.get("p-1").unwrap();
    let d = p.diff(1, 2).unwrap();
    let by = |n: &str| d.threads.iter().find(|t| t.name == n).unwrap();
    assert_eq!(by("api").change, ThreadChange::Changed);
    assert_eq!(by("api").fields, vec![FieldChange { field: "model".into(), old: None, new: Some("claude-opus-5-5".into()) }]);
    assert_eq!((by("front").change, by("front").was.as_deref()), (ThreadChange::Changed, Some("web")));
    assert_eq!(
        by("front").goal.clone().unwrap(),
        vec![
            Words { op: WordOp::Same, text: "do ".into() },
            Words { op: WordOp::Added, text: "the ".into() },
            Words { op: WordOp::Same, text: "web".into() },
            Words { op: WordOp::Added, text: " page".into() }
        ]
    );
    assert_eq!((by("cli").change, by("docs").change), (ThreadChange::Added, ThreadChange::Removed));
    assert_eq!(d.threads.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["api", "front", "cli", "docs"]);
    assert_eq!(d.note.clone().unwrap()[1], Words { op: WordOp::Added, text: "separate ".into() });
    assert!(d.summary.is_some() && d.variant.is_none() && d.tests.is_none() && d.justification.is_none());
    // summary, note, api's model, front's name and goal.
    assert_eq!(d.line(), "1 thread added, 1 removed, 5 fields changed");
    // A rename two versions back is followed through both.
    let r2 = comment(&mut b, Target::Summary);
    b.ask_for_changes("p-1", 5).unwrap();
    let mut rev = revision(&["api", "ui", "cli"], done(&[&r2]));
    rev.note_md = "## Why\nthree separate areas".into();
    rev.renamed.insert("ui".into(), "front".into());
    let (p, _) = b.revise("p-1", "sb", rev, 6).unwrap();
    let d = p.diff(1, 3).unwrap();
    assert_eq!(d.threads.iter().find(|t| t.name == "ui").unwrap().was.as_deref(), Some("web"));
    assert_eq!(p.diff(2, 3).unwrap().line(), "3 fields changed", "api's model back to none, ui's name and goal");
    assert!(p.diff(2, 2).is_err() && p.diff(1, 4).is_err());
    // A rename must name a thread of each side, once.
    let r3 = comment(&mut b, Target::Summary);
    b.ask_for_changes("p-1", 7).unwrap();
    for (new, old) in [("ui", "web"), ("nope", "api"), ("api", "api"), ("ui", "cli")] {
        let mut rev = revision(&["api", "ui", "cli"], done(&[&r3]));
        rev.renamed.insert(new.into(), old.into());
        assert!(b.revise("p-1", "sb", rev, 8).unwrap_err().starts_with("renamed:"), "{new} {old}");
    }
    // Unchanged versions say so.
    assert_eq!(VersionDiff { from: 1, to: 2, summary: None, note: None, justification: None, variant: None, tests: None, threads: vec![] }.line(), "no change");
}

#[test]
fn a_word_diff_gives_back_both_texts() {
    for (old, new) in [("", "a b"), ("a b", ""), ("one two three", "one 2 three four"), ("same", "same"), ("a  b\nc", "a b\n c"), ("héllo wörld", "hello wörld")] {
        let d = word_diff(old, new);
        let side = |keep: WordOp| d.iter().filter(|w| w.op == WordOp::Same || w.op == keep).map(|w| w.text.as_str()).collect::<String>();
        assert_eq!((side(WordOp::Removed), side(WordOp::Added)), (old.to_string(), new.to_string()), "{old:?} {new:?}");
        assert!(d.windows(2).all(|w| w[0].op != w[1].op), "runs are merged");
    }
    // Over the cell budget the differing middle is replaced whole.
    let old: String = (0..2100).map(|i| format!("a{i} ")).collect();
    let new: String = (0..2100).map(|i| format!("b{i} ")).collect();
    let d = word_diff(&format!("x {old}y"), &format!("x {new}y"));
    assert_eq!(d.iter().map(|w| w.op).collect::<Vec<_>>(), [WordOp::Same, WordOp::Removed, WordOp::Added, WordOp::Same]);
}

#[test]
fn approval_carries_a_note_and_drops_unsent_remarks() {
    let mut b = PlanBook::new();
    proposed(&mut b, &["api"]);
    comment(&mut b, Target::Summary);
    let long = "x".repeat(MAX_APPROVAL_NOTE + 1);
    let e = b.approve_noted("p-1", vec![t("api")], None, None, TestsChoice::Approve, Some(&long), 3).unwrap_err();
    assert!(e.contains("approval note") && e.contains(&MAX_APPROVAL_NOTE.to_string()), "{e}");
    let p = b.approve_noted("p-1", vec![t("api")], None, None, TestsChoice::Approve, Some(" go "), 3).unwrap();
    assert_eq!((p.state, p.review.approval_note.as_deref(), p.review.remarks.len()), (PlanState::Approved, Some("go"), 0));
    // A blank note is none.
    let mut b = PlanBook::new();
    proposed(&mut b, &["api"]);
    assert_eq!(b.approve_noted("p-1", vec![t("api")], None, None, TestsChoice::Approve, Some("  "), 3).unwrap().review.approval_note, None);
}

#[test]
fn a_reviewed_plan_written_loads_again_and_goes_whole_when_pruned() {
    let mut b = PlanBook::new();
    proposed(&mut b, &["api"]);
    let r1 = b.draft_remark("p-1", RemarkDraft { quote: "summary".into(), range: Some(ByteRange { start: 4, end: 11 }), ..remark(Target::Summary, RemarkKind::Comment, "why?") }, 2).unwrap().1;
    b.ask_for_changes("p-1", 3).unwrap();
    b.revise("p-1", "sb", revision(&["api"], done(&[&r1])), 4).unwrap();
    comment(&mut b, Target::Goal("api".into()));
    b.ask_for_changes("p-1", 5).unwrap();
    let written = serde_json::to_string(&b.list()).unwrap();
    let v: serde_json::Value = serde_json::from_str(&written).unwrap();
    // Flat on the plan, as every reader of the file sees it.
    assert_eq!((v[0]["state"].as_str(), v[0]["versions"][0]["n"].as_u64(), v[0]["remarks"][1]["target"].as_str()), (Some("changes_asked"), Some(1), Some("thread:api:goal")));
    assert_eq!(v[0]["remarks"][0]["outcome"]["outcome"].as_str(), Some("done"));
    let back: Vec<Plan> = serde_json::from_str(&written).unwrap();
    assert_eq!(back, b.list());
    // Pruned, the plan goes with its versions and remarks.
    let mut b = PlanBook::load(back);
    b.refuse("p-1", None, 6).unwrap();
    assert_eq!(b.prune(6 + crate::plans::PRUNE_AFTER_MS + 1, crate::plans::PRUNE_AFTER_MS), vec!["sb".to_string()]);
    assert!(b.list().is_empty());
}
