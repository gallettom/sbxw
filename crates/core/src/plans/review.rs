//! Plan review: the plan's versions, the lead's plan note, the person's
//! remarks sent in rounds, the lead's outcome for each, and the approval
//! note.
//!
//! ```text
//! propose ─▶ pending v1 ─┬─ approve (note, drafts dropped) ─▶ approved
//!                        ├─ refuse ─▶ refused
//!                        └─ ask_for_changes (a round) ─▶ changes_asked
//! changes_asked ─┬─ revise (an outcome for every remark of the round) ─▶ pending v2
//!                └─ refuse ─▶ refused
//! ```
//!
//! The plan's top-level fields (summary, threads, variant, justification,
//! proposed tests) and [`PlanReview::note_md`] are always the current
//! version; [`PlanReview::versions`] holds the earlier ones, frozen when the
//! next arrived. The id never changes. What changed between two versions is
//! computed ([`Plan::diff`]), never stored.
//!
//! Remark texts, quotes, answers and notes are the person's or an agent's
//! words: data. They are length-checked and their targets checked against
//! the version, nothing more; nothing here reads meaning into them.

use super::{brief, clip, justified, validate, Plan, PlanBook, PlanState, PlanThread, Variant, MAX_BRIEF, MAX_TEXT};
use crate::names::is_valid_thread_name;
use crate::team::{self, EventKind};
use crate::testq::PlanTests;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;

/// The switch of decision Q4: `false` for this release (a plan without a
/// note is proposed, with [`PLAN_NOTE_WARNING`] passed on); the next one
/// flips it and the same words refuse the plan.
pub const PLAN_NOTE_REQUIRED: bool = false;
/// What a proposal without a plan note is told.
pub const PLAN_NOTE_WARNING: &str = "add a plan note: why this split, what is out of scope, the risks, the merge order";
/// The person's note to the lead at approval, in characters.
pub const MAX_APPROVAL_NOTE: usize = 2000;
/// Remarks drafted on one version, the global comment included.
pub const MAX_REMARKS: usize = 200;

/// A plan's review, flattened into [`Plan`]: every field defaults, so a
/// plan stored before reviews is version 1 with no note and no remark.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(default)]
pub struct PlanReview {
    /// The current version's plan note, Markdown: why this split, what is
    /// out of scope, the risks, the merge order. Empty: none given.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note_md: String,
    /// When the current version arrived; 0 for version 1 (the plan's
    /// `created_ms`).
    #[serde(skip_serializing_if = "is_zero")]
    pub version_ms: u64,
    /// The current version's renamed threads: new name to the name it had
    /// in the version before (the lead's `was:`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub renamed: BTreeMap<String, String>,
    /// Earlier versions, oldest first; the current one is the plan itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<PlanVersion>,
    /// Every remark, drafts and sent, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remarks: Vec<Remark>,
    /// The rounds sent, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rounds: Vec<Round>,
    /// The person's note to the lead with the approval.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_note: Option<String>,
    /// The last remark number given, so a dropped draft's id is never
    /// given again.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub last_remark: u32,
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// One version of a plan as the lead proposed it.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct PlanVersion {
    /// 1, 2, …
    pub n: u32,
    pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note_md: String,
    #[serde(default)]
    pub variant: Variant,
    #[serde(default)]
    pub justification: String,
    pub threads: Vec<PlanThread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_tests: Option<PlanTests>,
    /// Threads renamed from the version before: new name to old.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub renamed: BTreeMap<String, String>,
    pub proposed_ms: u64,
}

/// What a remark is about: an element of the version, or the whole plan.
/// Written as `summary`, `note`, `variant`, `tests`, `thread:<name>`,
/// `thread:<name>:goal`, `thread:<name>:scope` or `global`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Target {
    Summary,
    Note,
    Variant,
    Tests,
    Thread(String),
    Goal(String),
    Scope(String),
    Global,
}

impl Target {
    /// The thread it names, if any.
    pub fn thread(&self) -> Option<&str> {
        match self {
            Target::Thread(n) | Target::Goal(n) | Target::Scope(n) => Some(n),
            _ => None,
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Summary => f.write_str("summary"),
            Target::Note => f.write_str("note"),
            Target::Variant => f.write_str("variant"),
            Target::Tests => f.write_str("tests"),
            Target::Thread(n) => write!(f, "thread:{n}"),
            Target::Goal(n) => write!(f, "thread:{n}:goal"),
            Target::Scope(n) => write!(f, "thread:{n}:scope"),
            Target::Global => f.write_str("global"),
        }
    }
}

impl std::str::FromStr for Target {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("{s:?} is not a remark target: summary, note, variant, tests, thread:<name>, thread:<name>:goal, thread:<name>:scope or global");
        Ok(match s {
            "summary" => Target::Summary,
            "note" => Target::Note,
            "variant" => Target::Variant,
            "tests" => Target::Tests,
            "global" => Target::Global,
            _ => {
                let rest = s.strip_prefix("thread:").ok_or_else(bad)?;
                let (name, part) = match rest.split_once(':') {
                    Some((n, p)) => (n, Some(p)),
                    None => (rest, None),
                };
                if !is_valid_thread_name(name) {
                    return Err(bad());
                }
                let name = name.to_string();
                match part {
                    None => Target::Thread(name),
                    Some("goal") => Target::Goal(name),
                    Some("scope") => Target::Scope(name),
                    Some(_) => return Err(bad()),
                }
            }
        })
    }
}

impl TryFrom<String> for Target {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl From<Target> for String {
    fn from(t: Target) -> String {
        t.to_string()
    }
}

/// The gesture that made a remark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemarkKind {
    /// The person's words on the target; `text` required.
    Comment,
    /// Take the quoted passage or the element out.
    Remove,
    /// Replace it with `text`; `text` required.
    Replace,
    Unclear,
    /// Make it more than one thread or step.
    Split,
    /// The comment on the whole plan, target `global`; `text` required.
    Global,
}

impl RemarkKind {
    fn needs_text(self) -> bool {
        matches!(self, RemarkKind::Comment | RemarkKind::Replace | RemarkKind::Global)
    }
}

/// A byte range of the text as drawn (not of its Markdown source), kept
/// only to paint the mark on the version it was made on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByteRange {
    pub start: u32,
    pub end: u32,
}

/// One of the person's remarks on one version.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Remark {
    /// `r1`, `r2`, … unique in the plan, never reused.
    pub id: String,
    /// The version it was made on.
    pub version: u32,
    pub target: Target,
    pub kind: RemarkKind,
    /// The passage selected, as drawn; empty for an element's remark.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<ByteRange>,
    /// The person's words (Comment, Replace with, global).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    pub created_ms: u64,
    /// Written, not sent yet: kept on the plan so a closed dialog or a
    /// restart loses nothing; dropped at approval or refusal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// The round that sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    /// The lead's answer, given with the next version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<RemarkOutcome>,
}

/// What the lead did with a remark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Partly,
    /// Not done; the answer says why.
    NotDone,
    /// A question back; the answer asks it.
    Question,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Done => "done",
            Outcome::Partly => "partly",
            Outcome::NotDone => "not_done",
            Outcome::Question => "question",
        }
    }

    fn needs_answer(self) -> bool {
        matches!(self, Outcome::NotDone | Outcome::Question)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct RemarkOutcome {
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub answer: String,
    /// The version that answers it.
    pub version: u32,
}

/// The remarks sent together: what moves a pending plan to
/// [`PlanState::ChangesAsked`].
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Round {
    /// 1, 2, …
    pub n: u32,
    /// The version its remarks are on.
    pub version: u32,
    pub sent_ms: u64,
    /// Its remarks' ids, in the order written.
    pub remarks: Vec<String>,
}

/// A remark as the person's dialog sends it.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct RemarkDraft {
    pub target: Target,
    pub kind: RemarkKind,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub range: Option<ByteRange>,
    #[serde(default)]
    pub text: String,
}

/// The lead's outcome for one remark, given with the next version.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct OutcomeIn {
    pub remark: String,
    pub outcome: Outcome,
    #[serde(default)]
    pub answer: String,
}

/// The lead's next version of a plan whose changes were asked.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Revision {
    pub summary: String,
    pub note_md: String,
    pub threads: Vec<PlanThread>,
    pub variant: Variant,
    pub justification: String,
    pub proposed_tests: Option<PlanTests>,
    /// Renamed threads: new name to the name in the current version.
    pub renamed: BTreeMap<String, String>,
    /// One for every remark of the last round.
    pub outcomes: Vec<OutcomeIn>,
}

/// The plan note checked: trimmed, refused over [`MAX_BRIEF`] characters
/// (never cut). An empty note is refused with [`PLAN_NOTE_WARNING`] once
/// [`PLAN_NOTE_REQUIRED`] is on; until then it is accepted with those words
/// as a warning to pass on.
pub fn plan_note(note: &str) -> Result<(String, Option<&'static str>), String> {
    plan_note_with(note, PLAN_NOTE_REQUIRED)
}

fn plan_note_with(note: &str, required: bool) -> Result<(String, Option<&'static str>), String> {
    let note = brief(note, MAX_BRIEF, "the plan note")?;
    match (note.is_empty(), required) {
        (false, _) => Ok((note, None)),
        (true, false) => Ok((note, Some(PLAN_NOTE_WARNING))),
        (true, true) => Err(PLAN_NOTE_WARNING.to_string()),
    }
}

impl Plan {
    /// The current version's number: 1 until the lead revises.
    pub fn version_n(&self) -> u32 {
        self.review.versions.len() as u32 + 1
    }

    /// The current version, as a frozen one would read.
    pub fn current_version(&self) -> PlanVersion {
        PlanVersion {
            n: self.version_n(),
            summary: self.summary.clone(),
            note_md: self.review.note_md.clone(),
            variant: self.variant,
            justification: self.justification.clone(),
            threads: self.threads.clone(),
            proposed_tests: self.proposed_tests.clone(),
            renamed: self.review.renamed.clone(),
            proposed_ms: if self.review.version_ms == 0 { self.created_ms } else { self.review.version_ms },
        }
    }

    /// Version `n`, earlier or current.
    pub fn version(&self, n: u32) -> Option<PlanVersion> {
        if n == self.version_n() {
            return Some(self.current_version());
        }
        self.review.versions.iter().find(|v| v.n == n).cloned()
    }

    /// The remarks written and not sent.
    pub fn drafts(&self) -> impl Iterator<Item = &Remark> {
        self.review.remarks.iter().filter(|r| r.draft)
    }

    pub fn remark(&self, id: &str) -> Option<&Remark> {
        self.review.remarks.iter().find(|r| r.id == id)
    }

    pub fn last_round(&self) -> Option<&Round> {
        self.review.rounds.last()
    }

    /// Round `n`'s remarks, in its order.
    pub fn round_remarks(&self, n: u32) -> Vec<&Remark> {
        let Some(round) = self.review.rounds.iter().find(|r| r.n == n) else { return vec![] };
        round.remarks.iter().filter_map(|id| self.remark(id)).collect()
    }

    /// The last round's remarks still without an outcome: what the lead's
    /// next version must answer.
    pub fn unanswered(&self) -> Vec<&Remark> {
        match self.last_round() {
            Some(r) => self.round_remarks(r.n).into_iter().filter(|r| r.outcome.is_none()).collect(),
            None => vec![],
        }
    }

    fn next_remark_id(&mut self) -> String {
        let n = self.review.remarks.iter().filter_map(|r| r.id.strip_prefix('r')?.parse::<u32>().ok()).max().unwrap_or(0);
        self.review.last_remark = self.review.last_remark.max(n) + 1;
        format!("r{}", self.review.last_remark)
    }

    /// Whether the current version has what `target` names.
    fn has_target(&self, target: &Target) -> bool {
        match target {
            Target::Summary | Target::Variant | Target::Global => true,
            Target::Note => !self.review.note_md.is_empty(),
            Target::Tests => self.proposed_tests.is_some(),
            Target::Thread(n) | Target::Goal(n) | Target::Scope(n) => self.threads.iter().any(|t| &t.name == n),
        }
    }
}

/// A remark's words checked: trimmed, refused over [`MAX_TEXT`].
fn remark_text(text: &str) -> Result<String, String> {
    brief(text, MAX_TEXT, "the remark").map_err(|e| e.replace(" (or put the detail in a file in the repo and point to it)", ""))
}

impl PlanBook {
    /// The person drafts a remark on the current version of pending plan
    /// `id`. Its target must name something the version has; Comment,
    /// Replace and the global comment need words, at most [`MAX_TEXT`]
    /// characters; the quote at most [`MAX_BRIEF`]. A second global
    /// comment on a version replaces the first's words. Returns the plan
    /// and the remark's id.
    pub fn draft_remark(&mut self, id: &str, draft: RemarkDraft, now: u64) -> Result<(Plan, String), String> {
        let text = remark_text(&draft.text)?;
        if (draft.kind == RemarkKind::Global) != (draft.target == Target::Global) {
            return Err("the global comment, and only it, has the target global".into());
        }
        if draft.kind.needs_text() && text.is_empty() {
            return Err(format!("a {:?} remark needs words", draft.kind).to_lowercase());
        }
        let n = draft.quote.chars().count();
        if n > MAX_BRIEF {
            return Err(format!("the quote is {n} characters, over the limit of {MAX_BRIEF}"));
        }
        if draft.range.is_some_and(|r| r.start > r.end) {
            return Err("the range ends before it starts".into());
        }
        let mut rid = String::new();
        let plan = self.mutate_pending(id, now, |p| {
            if !p.has_target(&draft.target) {
                return Err(format!("version {} of plan {id} has no {}", p.version_n(), draft.target));
            }
            let v = p.version_n();
            if draft.kind == RemarkKind::Global {
                if let Some(g) = p.review.remarks.iter_mut().find(|r| r.draft && r.version == v && r.kind == RemarkKind::Global) {
                    g.text = text;
                    rid = g.id.clone();
                    return Ok(());
                }
            }
            if p.drafts().filter(|r| r.version == v).count() >= MAX_REMARKS {
                return Err(format!("a version takes at most {MAX_REMARKS} remarks"));
            }
            rid = p.next_remark_id();
            p.review.remarks.push(Remark {
                id: rid.clone(),
                version: v,
                target: draft.target,
                kind: draft.kind,
                quote: draft.quote,
                range: draft.range,
                text,
                created_ms: now,
                draft: true,
                round: None,
                outcome: None,
            });
            Ok(())
        })?;
        Ok((plan, rid))
    }

    /// The person changes the words of a draft remark of pending plan `id`.
    pub fn edit_draft(&mut self, id: &str, remark: &str, text: &str, now: u64) -> Result<Plan, String> {
        let text = remark_text(text)?;
        self.mutate_pending(id, now, |p| {
            let r = p.review.remarks.iter_mut().find(|r| r.id == remark && r.draft).ok_or_else(|| format!("no draft remark {remark:?} on plan {id}"))?;
            if r.kind.needs_text() && text.is_empty() {
                return Err(format!("a {:?} remark needs words", r.kind).to_lowercase());
            }
            r.text = text;
            Ok(())
        })
    }

    /// The person deletes a draft remark of pending plan `id`.
    pub fn drop_draft(&mut self, id: &str, remark: &str, now: u64) -> Result<Plan, String> {
        self.mutate_pending(id, now, |p| {
            let i = p.review.remarks.iter().position(|r| r.id == remark && r.draft).ok_or_else(|| format!("no draft remark {remark:?} on plan {id}"))?;
            p.review.remarks.remove(i);
            Ok(())
        })
    }

    /// The person's **Ask for changes**: every draft of pending plan `id`
    /// is sent as one round, and the plan waits for the lead's next
    /// version ([`PlanState::ChangesAsked`]). Needs at least one remark.
    pub fn ask_for_changes(&mut self, id: &str, now: u64) -> Result<(Plan, Round), String> {
        let mut sent = None;
        let plan = self.mutate_pending(id, now, |p| {
            let v = p.version_n();
            let ids: Vec<String> = p.drafts().map(|r| r.id.clone()).collect();
            if ids.is_empty() {
                return Err("no remark to send: write one, or approve or refuse the plan".into());
            }
            let n = p.review.rounds.len() as u32 + 1;
            for r in p.review.remarks.iter_mut().filter(|r| r.draft) {
                r.draft = false;
                r.round = Some(n);
                r.version = v;
            }
            let round = Round { n, version: v, sent_ms: now, remarks: ids };
            p.review.rounds.push(round.clone());
            p.state = PlanState::ChangesAsked;
            sent = Some(round);
            Ok(())
        })?;
        Ok((plan, sent.expect("set when the plan changed")))
    }

    /// The lead's next version of plan `id` (its changes were asked). It
    /// must give an outcome for every remark of the last round, or it is
    /// refused with the missing ones named; `not_done` and `question` need
    /// an answer. Threads, justification and note are checked as in a
    /// proposal; a thread may say the name it had (`renamed`). The current
    /// version is frozen, the plan becomes this version and pending again.
    /// Returns the plan and the note's warning, if any.
    pub fn revise(&mut self, id: &str, sandbox: &str, rev: Revision, now: u64) -> Result<(Plan, Option<&'static str>), String> {
        let plan = self.led(id, sandbox)?;
        match plan.state {
            PlanState::ChangesAsked => {}
            PlanState::Pending => return Err(format!("plan {id} is waiting for the person, who asked for no changes: wait for it with check_plan")),
            _ => return Err(format!("plan {id} was already settled")),
        }
        let round = plan.last_round().cloned().ok_or_else(|| format!("plan {id} has no round of remarks"))?;
        let next = plan.version_n() + 1;
        let mut answers: BTreeMap<String, RemarkOutcome> = BTreeMap::new();
        for o in rev.outcomes {
            if !round.remarks.contains(&o.remark) {
                return Err(format!("{:?} is not a remark of round {} of plan {id}", o.remark, round.n));
            }
            let answer = brief(&o.answer, MAX_TEXT, &format!("the answer to {}", o.remark))?;
            if o.outcome.needs_answer() && answer.is_empty() {
                return Err(format!("{}: {} needs an answer (why not, or the question)", o.remark, o.outcome.as_str()));
            }
            if answers.insert(o.remark.clone(), RemarkOutcome { outcome: o.outcome, answer, version: next }).is_some() {
                return Err(format!("{} has two outcomes", o.remark));
            }
        }
        let missing: Vec<&str> = round.remarks.iter().map(String::as_str).filter(|r| !answers.contains_key(*r)).collect();
        if !missing.is_empty() {
            return Err(format!(
                "every remark of round {} needs an outcome (done, partly, not_done or question): {} {} none",
                round.n,
                missing.join(", "),
                if missing.len() == 1 { "has" } else { "have" }
            ));
        }
        let mut threads = validate(rev.threads)?;
        let justification = justified(rev.variant, &rev.justification)?;
        let (note_md, warning) = plan_note(&rev.note_md)?;
        let new_names: HashSet<&str> = threads.iter().map(|t| t.name.as_str()).collect();
        let mut olds = HashSet::new();
        for (new, old) in &rev.renamed {
            if !new_names.contains(new.as_str()) {
                return Err(format!("renamed: {new:?} is not a thread of the new version"));
            }
            if !plan.threads.iter().any(|t| &t.name == old) {
                return Err(format!("renamed: {old:?} is not a thread of version {}", plan.version_n()));
            }
            if new == old || new_names.contains(old.as_str()) {
                return Err(format!("renamed: {old:?} is still a thread of the new version"));
            }
            if !olds.insert(old) {
                return Err(format!("renamed: {old:?} is named twice"));
            }
        }
        // A thread without a ticket keeps the one it had, by name or by
        // the name it was renamed from.
        for t in threads.iter_mut().filter(|t| t.ticket.is_none()) {
            let was = rev.renamed.get(&t.name).unwrap_or(&t.name);
            t.ticket = plan.threads.iter().find(|o| &o.name == was).and_then(|o| o.ticket);
        }
        let plan = self.mutate(id, now, |p| {
            let frozen = p.current_version();
            p.review.versions.push(frozen);
            p.summary = clip(&rev.summary);
            p.threads = threads;
            p.variant = rev.variant;
            p.justification = justification;
            p.proposed_tests = rev.proposed_tests;
            p.review.note_md = note_md;
            p.review.renamed = rev.renamed;
            p.review.version_ms = now;
            for r in p.review.remarks.iter_mut() {
                if let Some(a) = answers.remove(&r.id) {
                    r.outcome = Some(a);
                }
            }
            p.state = PlanState::Pending;
            Ok(())
        })?;
        let mut data = team::proposal_data(&plan);
        data["version"] = next.into();
        self.note(id, now, EventKind::PlanProposed, team::LEAD, Some(team::USER), Some(&plan.summary), data);
        Ok((plan, warning))
    }
}

/// One piece of a word-level diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WordOp {
    Same,
    Added,
    Removed,
}

/// A run of text, whitespace kept, so the `same` and `removed` runs give
/// back the old text and the `same` and `added` runs the new.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Words {
    pub op: WordOp,
    pub text: String,
}

/// Past this many cells, the middle that differs is shown removed then
/// added, whole, rather than matched word by word.
const MAX_CELLS: usize = 4_000_000;

/// The word-level diff of `old` to `new`: words and whitespace runs
/// matched by a longest common subsequence, after their common start and
/// end. Within a change, removed comes before added.
pub fn word_diff(old: &str, new: &str) -> Vec<Words> {
    let a = tokens(old);
    let b = tokens(new);
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..].iter().rev().zip(b[pre..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut ops: Vec<(WordOp, &str)> = a[..pre].iter().map(|t| (WordOp::Same, *t)).collect();
    let (n, m) = (am.len(), bm.len());
    if n.saturating_mul(m) > MAX_CELLS {
        ops.extend(am.iter().map(|t| (WordOp::Removed, *t)));
        ops.extend(bm.iter().map(|t| (WordOp::Added, *t)));
    } else {
        // lcs[i * (m + 1) + j]: the common subsequence of am[i..] and bm[j..].
        let w = m + 1;
        let mut lcs = vec![0u32; (n + 1) * w];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i * w + j] = if am[i] == bm[j] { lcs[(i + 1) * w + j + 1] + 1 } else { lcs[(i + 1) * w + j].max(lcs[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && am[i] == bm[j] {
                ops.push((WordOp::Same, am[i]));
                i += 1;
                j += 1;
            } else if j == m || (i < n && lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
                ops.push((WordOp::Removed, am[i]));
                i += 1;
            } else {
                ops.push((WordOp::Added, bm[j]));
                j += 1;
            }
        }
    }
    ops.extend(a[a.len() - suf..].iter().map(|t| (WordOp::Same, *t)));
    let mut out: Vec<Words> = Vec::new();
    for (op, t) in ops {
        match out.last_mut() {
            Some(last) if last.op == op => last.text.push_str(t),
            _ => out.push(Words { op, text: t.to_string() }),
        }
    }
    out
}

/// `s` cut into runs of whitespace and runs of the rest.
fn tokens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut space = None;
    for (i, c) in s.char_indices() {
        let sp = c.is_whitespace();
        if space.is_some_and(|was| was != sp) {
            out.push(&s[start..i]);
            start = i;
        }
        space = Some(sp);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// What became of a thread between two versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThreadChange {
    Added,
    Removed,
    Changed,
    Same,
}

/// A field of a thread, or of the plan, that changed: old and new value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadDiff {
    /// Its name in the newer version (the older one's when removed).
    pub name: String,
    /// The name it had in the older version, when renamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    pub change: ThreadChange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<Vec<Words>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<Words>>,
    /// Repository, model, effort, ticket.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldChange>,
}

/// What changed from version `from` to version `to`. `None`: unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VersionDiff {
    pub from: u32,
    pub to: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Vec<Words>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Vec<Words>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justification: Option<Vec<Words>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<FieldChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<FieldChange>,
    /// The newer version's threads in its order, then the removed ones.
    pub threads: Vec<ThreadDiff>,
}

impl VersionDiff {
    /// Threads added, threads removed, fields changed (a renamed thread's
    /// name counts as one).
    pub fn counts(&self) -> (usize, usize, usize) {
        let added = self.threads.iter().filter(|t| t.change == ThreadChange::Added).count();
        let removed = self.threads.iter().filter(|t| t.change == ThreadChange::Removed).count();
        let plan = [self.summary.is_some(), self.note.is_some(), self.justification.is_some(), self.variant.is_some(), self.tests.is_some()].iter().filter(|b| **b).count();
        let threads: usize = self
            .threads
            .iter()
            .filter(|t| t.change == ThreadChange::Changed)
            .map(|t| t.goal.is_some() as usize + t.scope.is_some() as usize + t.was.is_some() as usize + t.fields.len())
            .sum();
        (added, removed, plan + threads)
    }

    /// "1 thread added, 1 removed, 3 fields changed", or "no change".
    pub fn line(&self) -> String {
        let (a, r, f) = self.counts();
        let mut parts = vec![];
        if a > 0 {
            parts.push(format!("{a} thread{} added", if a == 1 { "" } else { "s" }));
        }
        if r > 0 {
            parts.push(if a > 0 { format!("{r} removed") } else { format!("{r} thread{} removed", if r == 1 { "" } else { "s" }) });
        }
        if f > 0 {
            parts.push(format!("{f} field{} changed", if f == 1 { "" } else { "s" }));
        }
        if parts.is_empty() {
            "no change".into()
        } else {
            parts.join(", ")
        }
    }
}

/// `Some(diff)` when `old` and `new` differ.
fn words_if(old: &str, new: &str) -> Option<Vec<Words>> {
    (old != new).then(|| word_diff(old, new))
}

fn field_if(field: &str, old: Option<String>, new: Option<String>) -> Option<FieldChange> {
    (old != new).then(|| FieldChange { field: field.into(), old, new })
}

impl Plan {
    /// What changed from version `from` to version `to` (`from` < `to`):
    /// threads matched by name, through the renames of every version in
    /// between.
    pub fn diff(&self, from: u32, to: u32) -> Result<VersionDiff, String> {
        if from >= to {
            return Err(format!("compare an older version to a newer one, not v{from} to v{to}"));
        }
        let missing = |n| format!("plan {} has no version {n}", self.id);
        let old = self.version(from).ok_or_else(|| missing(from))?;
        let new = self.version(to).ok_or_else(|| missing(to))?;
        let renames: Vec<BTreeMap<String, String>> = (from + 1..=to).rev().filter_map(|k| self.version(k).map(|v| v.renamed)).collect();
        let name_in_old = |name: &str| renames.iter().fold(name.to_string(), |n, r| r.get(&n).cloned().unwrap_or(n));
        let mut matched = HashSet::new();
        let mut threads = vec![];
        for t in &new.threads {
            let was_name = name_in_old(&t.name);
            let Some(o) = old.threads.iter().find(|o| o.name == was_name) else {
                threads.push(ThreadDiff { name: t.name.clone(), was: None, change: ThreadChange::Added, goal: None, scope: None, fields: vec![] });
                continue;
            };
            matched.insert(o.name.clone());
            let was = (was_name != t.name).then_some(was_name);
            let fields: Vec<FieldChange> = [
                field_if("repo", o.repo.clone(), t.repo.clone()),
                field_if("model", o.model.clone(), t.model.clone()),
                field_if("effort", o.effort.clone(), t.effort.clone()),
                field_if("ticket", o.ticket.map(|n| format!("T-{n}")), t.ticket.map(|n| format!("T-{n}"))),
            ]
            .into_iter()
            .flatten()
            .collect();
            let goal = words_if(&o.goal, &t.goal);
            let scope = words_if(&o.scope, &t.scope);
            let change = if was.is_some() || goal.is_some() || scope.is_some() || !fields.is_empty() { ThreadChange::Changed } else { ThreadChange::Same };
            threads.push(ThreadDiff { name: t.name.clone(), was, change, goal, scope, fields });
        }
        for o in old.threads.iter().filter(|o| !matched.contains(&o.name)) {
            threads.push(ThreadDiff { name: o.name.clone(), was: None, change: ThreadChange::Removed, goal: None, scope: None, fields: vec![] });
        }
        let variant_name = |v: Variant| Some(format!("{v:?}").to_lowercase());
        Ok(VersionDiff {
            from,
            to,
            summary: words_if(&old.summary, &new.summary),
            note: words_if(&old.note_md, &new.note_md),
            justification: words_if(&old.justification, &new.justification),
            variant: field_if("variant", variant_name(old.variant), variant_name(new.variant)),
            tests: field_if("tests", old.proposed_tests.map(|t| t.command), new.proposed_tests.map(|t| t.command)),
            threads,
        })
    }
}

#[cfg(test)]
mod tests;
