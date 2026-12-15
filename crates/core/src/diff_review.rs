//! Diff review before Merge: the person reads the diff of a plan's work
//! (the CI tip, or a done thread's branch), writes remarks on lines, hunks
//! and files, sends them in rounds to the lead or to one thread, and the
//! agents answer each remark with an outcome. Not the PLAN review
//! ([`crate::plans::PlanReview`], remarks on a proposed plan).
//!
//! ```text
//! draft ─▶ (edit, readdress, drop) ─▶ send(to) ─▶ round N ─▶ answer ─▶ answered
//!                                                   │
//!                         lead passes a remark ─────┘─▶ the thread answers it
//! set_head (the CI rebuilt) ─▶ every remark re-anchored, or Outdated
//! ```
//!
//! Pure: no git, no file, no log. The daemon reads git (the files of the
//! range, one file's patch as [`Hunk`]s) and feeds it here. Nothing here
//! changes a plan or a merge: sending a round is not an approval, and Merge
//! stays the person's one click, never disabled by remarks.
//!
//! The person's words, the quoted lines and the agents' answers are data:
//! length-checked, never interpreted, never logged in full (a remark's
//! `Debug` prints lengths only). A draft is the person's alone until sent:
//! nothing an agent reads ([`DiffReview::visible_to`], [`DiffReview::answer`])
//! includes one, nor says that one exists.

use crate::names::is_valid_thread_name;
use crate::plans::{brief, Outcome, MAX_REMARKS, MAX_TEXT};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;

pub use crate::diff::{DiffLine, Hunk, LineKind, RangeFile};

/// Remarks in one review, drafts and sent, the general comments included.
pub const MAX_REVIEW_REMARKS: usize = 500;
/// Drafts at once in one review: slice 1's limit per version.
pub const MAX_DRAFTS: usize = MAX_REMARKS;
/// The lines a remark quotes: how many, and their characters in all.
pub const MAX_QUOTE_LINES: usize = 100;
pub const MAX_QUOTE_CHARS: usize = 4000;
/// A hunk header (`@@ -10,6 +10,9 @@ fn x`), in characters.
pub const MAX_HUNK_HEADER: usize = 300;
/// A file's path, in bytes.
pub const MAX_PATH: usize = 1024;
/// Rounds sent in one review.
pub const MAX_ROUNDS: usize = 50;
/// Files marked viewed in one review.
pub const MAX_VIEWED: usize = 1000;
/// Reviews of one plan (one per source).
pub const MAX_REVIEWS_PER_PLAN: usize = 16;
/// Lines of one file's patch re-anchoring looks at: the per-file cap of
/// [`crate::diff::parse_patch`], past which the daemon shows "too large
/// to review here".
const MAX_PATCH_LINES: usize = crate::diff::LINES_MAX as usize;
/// Chapters on one merge, their title and sentence in characters, and
/// their parts in all.
pub const MAX_CHAPTERS: usize = 20;
pub const MAX_CHAPTER_TITLE: usize = 120;
pub const MAX_CHAPTER_SENTENCE: usize = 400;
pub const MAX_CHAPTER_PARTS: usize = 300;
/// The last chapter: what no chapter names.
pub const NOT_IN_A_CHAPTER: &str = "Not in a chapter";

// ─── What is reviewed ────────────────────────────────────────────────────

/// What a review reads, written `ci`, `thread:<name>`, or any other
/// `<kind>:<arg>` a later sbxw adds (`pull:12`, `batch:b-1`): an unknown
/// kind is kept verbatim, so a review a newer sbxw wrote loads and is
/// written back unchanged. `Ci` is the tip that merges the plan, wherever
/// it lives: never a branch name, which the daemon resolves.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Source {
    Ci,
    Thread(String),
    /// A kind this build does not know, as written.
    Other(String),
}

impl Source {
    /// "the CI branch at 3f2a9c1", "sbxw/api at 3f2a9c1".
    pub fn label(&self, head: &str) -> String {
        let at = short(head);
        match self {
            Source::Ci => format!("the CI branch at {at}"),
            Source::Thread(n) => format!("sbxw/{n} at {at}"),
            Source::Other(s) => format!("{s} at {at}"),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Ci => f.write_str("ci"),
            Source::Thread(n) => write!(f, "thread:{n}"),
            Source::Other(s) => f.write_str(s),
        }
    }
}

impl std::str::FromStr for Source {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("{:?} is not a review source: ci, thread:<name>, or <kind>:<id>", clip_chars(s, 80));
        if s == "ci" {
            return Ok(Source::Ci);
        }
        let (kind, arg) = s.split_once(':').ok_or_else(bad)?;
        match kind {
            "thread" if is_valid_thread_name(arg) => Ok(Source::Thread(arg.to_string())),
            "thread" | "ci" => Err(bad()),
            _ => {
                let kind_ok = (1..=16).contains(&kind.len()) && kind.bytes().all(|c| c.is_ascii_lowercase());
                let arg_ok = (1..=128).contains(&arg.len()) && arg.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-/".contains(&c));
                if kind_ok && arg_ok {
                    Ok(Source::Other(s.to_string()))
                } else {
                    Err(bad())
                }
            }
        }
    }
}

impl TryFrom<String> for Source {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl From<Source> for String {
    fn from(s: Source) -> String {
        s.to_string()
    }
}

/// Whom a remark or a round is for, and who reads or answers: `lead` or
/// `thread:<name>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Addressee {
    Lead,
    Thread(String),
}

impl fmt::Display for Addressee {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Addressee::Lead => f.write_str("lead"),
            Addressee::Thread(n) => write!(f, "thread:{n}"),
        }
    }
}

impl std::str::FromStr for Addressee {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.strip_prefix("thread:") {
            _ if s == "lead" => Ok(Addressee::Lead),
            Some(n) if is_valid_thread_name(n) => Ok(Addressee::Thread(n.to_string())),
            _ => Err(format!("{:?} is not lead or thread:<name>", clip_chars(s, 80))),
        }
    }
}

impl TryFrom<String> for Addressee {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl From<Addressee> for String {
    fn from(a: Addressee) -> String {
        a.to_string()
    }
}

// ─── Remarks ─────────────────────────────────────────────────────────────

/// The side of the diff a remark's lines are on: `new` (at head) or `old`
/// (the merge base of base and head).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    New,
    Old,
}

/// Lines `from` to `to`, 1-based, inclusive; written `[from, to]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "[u32; 2]", into = "[u32; 2]")]
pub struct LineRange {
    pub from: u32,
    pub to: u32,
}

impl From<[u32; 2]> for LineRange {
    fn from([from, to]: [u32; 2]) -> Self {
        LineRange { from, to }
    }
}

impl From<LineRange> for [u32; 2] {
    fn from(r: LineRange) -> Self {
        [r.from, r.to]
    }
}

/// The gesture that made a remark, and what it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffRemarkKind {
    /// The person's words on lines; `text` required.
    Comment,
    /// "unclear" on lines; words optional.
    Unclear,
    /// "split this" on lines; words optional.
    Split,
    /// On a whole file, from its header; `text` required.
    File,
    /// On a hunk, from its `+`; `text` required.
    Hunk,
    /// The general comment of a round; `text` required, no file.
    Global,
}

impl DiffRemarkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DiffRemarkKind::Comment => "comment",
            DiffRemarkKind::Unclear => "unclear",
            DiffRemarkKind::Split => "split",
            DiffRemarkKind::File => "file",
            DiffRemarkKind::Hunk => "hunk",
            DiffRemarkKind::Global => "global",
        }
    }

    fn needs_text(self) -> bool {
        matches!(self, DiffRemarkKind::Comment | DiffRemarkKind::File | DiffRemarkKind::Hunk | DiffRemarkKind::Global)
    }

    /// On selected lines (with a range and their quote).
    pub fn on_lines(self) -> bool {
        matches!(self, DiffRemarkKind::Comment | DiffRemarkKind::Unclear | DiffRemarkKind::Split)
    }
}

/// An agent's answer to a remark: slice 1's outcomes, who gave it, when.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffOutcome {
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub answer: String,
    pub by: Addressee,
    pub at_ms: u64,
}

/// One of the person's remarks on the diff.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffRemark {
    /// `r1`, `r2`, … unique in the review, never reused.
    pub id: String,
    pub kind: DiffRemarkKind,
    /// The file, as at head (as at the merge base for a deleted one);
    /// empty for the general comment.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(default)]
    pub side: Side,
    /// Where its lines are now: as written, then as re-anchored on each
    /// new head; the last place found while [`DiffRemark::outdated`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<LineRange>,
    /// The text of those lines as written, joined by `\n`, exact: what
    /// re-anchoring looks for. A hunk remark may quote the hunk's lines.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    /// The header of the hunk its lines are in (now).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hunk: String,
    /// The person's words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    pub to: Addressee,
    /// The head it was written on.
    pub head: String,
    /// The head its place ([`DiffRemark::lines`], [`DiffRemark::hunk`]) was
    /// found on.
    pub at: String,
    /// Its lines (hunk, file) were not found on the review's head: it keeps
    /// its quote and its last place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outdated: bool,
    pub created_ms: u64,
    /// Written, not sent: the person's alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    /// The thread the lead passed it to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passed_to: Option<String>,
    /// The latest answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<DiffOutcome>,
}

/// Lengths only: the person's words and the quoted lines never reach a log.
impl fmt::Debug for DiffRemark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiffRemark")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("file_bytes", &self.file.len())
            .field("side", &self.side)
            .field("lines", &self.lines)
            .field("quote_chars", &self.quote.chars().count())
            .field("text_chars", &self.text.chars().count())
            .field("to", &self.to)
            .field("head", &short(&self.head))
            .field("at", &short(&self.at))
            .field("outdated", &self.outdated)
            .field("draft", &self.draft)
            .field("round", &self.round)
            .field("passed_to", &self.passed_to)
            .field("outcome", &self.outcome.as_ref().map(|o| o.outcome))
            .finish()
    }
}

impl DiffRemark {
    /// Answered: it has an outcome (passed alone is not answered).
    pub fn answered(&self) -> bool {
        self.outcome.is_some()
    }

    /// Whether `reader` may read it: sent, and for a thread addressed or
    /// passed to it. The lead reads every sent remark.
    pub fn visible_to(&self, reader: &Addressee) -> bool {
        !self.draft
            && match reader {
                Addressee::Lead => true,
                Addressee::Thread(t) => self.to == *reader || self.passed_to.as_deref() == Some(t),
            }
    }
}

/// The remarks sent together, to one addressee.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffRound {
    /// 1, 2, … in the review, whoever they went to.
    pub n: u32,
    pub to: Addressee,
    pub sent_ms: u64,
    /// The head its remarks were sent on.
    pub head: String,
    /// Its remarks' ids, in the order written.
    pub remarks: Vec<String>,
}

/// A remark as the person's screen sends it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffRemarkDraft {
    pub kind: DiffRemarkKind,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub side: Side,
    #[serde(default)]
    pub lines: Option<LineRange>,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub hunk: String,
    #[serde(default)]
    pub text: String,
    pub to: Addressee,
    /// The head the screen drew: refused when the review moved since.
    pub head: String,
}

/// One answer as `review_answer` gives it: an outcome, a pass to a thread
/// (the lead only), or both.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerIn {
    pub remark: String,
    #[serde(default)]
    pub outcome: Option<Outcome>,
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub passed_to: Option<String>,
}

/// Lengths only, as [`DiffRemark`]'s: the person's words and the quoted
/// lines never reach a log.
impl fmt::Debug for DiffRemarkDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiffRemarkDraft")
            .field("kind", &self.kind)
            .field("file_bytes", &self.file.len())
            .field("side", &self.side)
            .field("lines", &self.lines)
            .field("quote_chars", &self.quote.chars().count())
            .field("hunk_chars", &self.hunk.chars().count())
            .field("text_chars", &self.text.chars().count())
            .field("to", &self.to)
            .field("head", &short(&self.head))
            .finish()
    }
}

/// Lengths only: an agent's answer is data and never reaches a log whole.
impl fmt::Debug for AnswerIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnswerIn")
            .field("remark", &clip_chars(&self.remark, 16))
            .field("outcome", &self.outcome)
            .field("answer_chars", &self.answer.chars().count())
            .field("passed_to", &self.passed_to.as_deref().map(|t| clip_chars(t, 64)))
            .finish()
    }
}

/// The counts the screens show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReviewCounts {
    pub drafts: usize,
    pub sent: usize,
    pub answered: usize,
    /// Sent and without an outcome: the Merge confirmation's number.
    pub unanswered: usize,
    /// Drafts and sent whose lines were not found on the head.
    pub outdated: usize,
}

/// What [`DiffReview::set_head`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Reanchored {
    /// Remarks found on the new head, moved or not.
    pub placed: usize,
    /// Remarks outdated on it.
    pub outdated: usize,
    /// Of those, the ones that were placed before: "2 remarks outdated".
    pub newly_outdated: usize,
}

// ─── The review ──────────────────────────────────────────────────────────

/// One review of a plan's work from one source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffReview {
    pub plan: String,
    pub sandbox: String,
    pub source: Source,
    /// The base commit (main when the review was read).
    pub base: String,
    /// The merge base of base and head: the old side of every hunk.
    pub merge_base: String,
    /// The head commit (the CI tip, the thread's tip).
    pub head: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// Every remark, drafts and sent, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remarks: Vec<DiffRemark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounds: Vec<DiffRound>,
    /// Files marked viewed: path to its blob at head when marked.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub viewed: BTreeMap<String, String>,
    /// The last remark number given, so a dropped draft's id never returns.
    #[serde(default)]
    pub last_remark: u32,
}

impl DiffReview {
    pub fn new(plan: &str, sandbox: &str, source: Source, base: &str, merge_base: &str, head: &str, now: u64) -> Self {
        DiffReview {
            plan: plan.into(),
            sandbox: sandbox.into(),
            source,
            base: base.into(),
            merge_base: merge_base.into(),
            head: head.into(),
            created_ms: now,
            updated_ms: now,
            remarks: vec![],
            rounds: vec![],
            viewed: BTreeMap::new(),
            last_remark: 0,
        }
    }

    pub fn remark(&self, id: &str) -> Option<&DiffRemark> {
        self.remarks.iter().find(|r| r.id == id)
    }

    /// The person's drafts: for the person's screen only.
    pub fn drafts(&self) -> impl Iterator<Item = &DiffRemark> {
        self.remarks.iter().filter(|r| r.draft)
    }

    /// The sent remarks `reader` may read, oldest first. Never a draft.
    pub fn visible_to(&self, reader: &Addressee) -> Vec<&DiffRemark> {
        self.remarks.iter().filter(|r| r.visible_to(reader)).collect()
    }

    pub fn round(&self, n: u32) -> Option<&DiffRound> {
        self.rounds.iter().find(|r| r.n == n)
    }

    pub fn last_round(&self) -> Option<&DiffRound> {
        self.rounds.last()
    }

    /// Round `n`'s remarks, in its order.
    pub fn round_remarks(&self, n: u32) -> Vec<&DiffRemark> {
        self.round(n).map(|r| r.remarks.iter().filter_map(|id| self.remark(id)).collect()).unwrap_or_default()
    }

    /// Every remark of round `n` has an outcome.
    pub fn round_answered(&self, n: u32) -> bool {
        self.round(n).is_some() && self.round_remarks(n).iter().all(|r| r.answered())
    }

    /// What `reader` has to read: its visible remarks of the last round it
    /// has one in, then its earlier ones still unanswered; in round order.
    /// With the round it is in.
    pub fn open_for(&self, reader: &Addressee) -> (Option<u32>, Vec<&DiffRemark>) {
        let visible = self.visible_to(reader);
        let last = visible.iter().filter_map(|r| r.round).max();
        let mut out: Vec<&DiffRemark> = visible.into_iter().filter(|r| r.round == last || !r.answered()).collect();
        out.sort_by_key(|r| r.round);
        (last, out)
    }

    pub fn counts(&self) -> ReviewCounts {
        let mut c = ReviewCounts::default();
        for r in &self.remarks {
            if r.draft {
                c.drafts += 1;
            } else {
                c.sent += 1;
                if r.answered() {
                    c.answered += 1;
                } else {
                    c.unanswered += 1;
                }
            }
            c.outdated += r.outdated as usize;
        }
        c
    }

    fn next_remark_id(&mut self) -> String {
        let n = self.remarks.iter().filter_map(|r| r.id.strip_prefix('r')?.parse::<u32>().ok()).max().unwrap_or(0);
        self.last_remark = self.last_remark.max(n) + 1;
        format!("r{}", self.last_remark)
    }

    /// The person drafts a remark. Its fields must fit its kind: lines,
    /// quote (one line of text per line of the range) and hunk for a
    /// comment, unclear or split; a file and a hunk header for a hunk; a
    /// file for a file; nothing but words for the general comment. A second
    /// general comment to the same addressee replaces the first's words.
    /// Refused when the screen drew an older head. Returns the id.
    pub fn draft(&mut self, d: DiffRemarkDraft, now: u64) -> Result<String, String> {
        if d.head != self.head {
            return Err(format!("the diff moved to {} since this was drawn: read it again", short(&self.head)));
        }
        let text = remark_words(&d.text)?;
        if d.kind.needs_text() && text.is_empty() {
            return Err(format!("a {} remark needs words", d.kind.as_str()));
        }
        let global = d.kind == DiffRemarkKind::Global;
        if global != d.file.is_empty() {
            return Err("the general comment, and only it, is on no file".into());
        }
        if !global {
            check_path(&d.file)?;
        }
        check_quote(&d.quote)?;
        check_hunk_header(&d.hunk, d.kind == DiffRemarkKind::Hunk || d.kind.on_lines())?;
        match (d.kind.on_lines(), d.lines) {
            (true, None) => return Err(format!("a {} remark is on lines: give them", d.kind.as_str())),
            (true, Some(l)) => {
                if l.from == 0 || l.from > l.to {
                    return Err(format!("lines {}-{} are not a range (from 1, from <= to)", l.from, l.to));
                }
                let n = d.quote.split('\n').count() as u64;
                if d.quote.is_empty() || n != u64::from(l.to - l.from) + 1 {
                    return Err(format!("lines {}-{} need their text quoted, one line each", l.from, l.to));
                }
            }
            (false, Some(_)) => return Err(format!("a {} remark is not on lines", d.kind.as_str())),
            (false, None) => {}
        }
        if global {
            if let Some(g) = self.remarks.iter_mut().find(|r| r.draft && r.kind == DiffRemarkKind::Global && r.to == d.to) {
                g.text = text;
                g.created_ms = now;
                self.updated_ms = now;
                return Ok(g.id.clone());
            }
        }
        if self.drafts().count() >= MAX_DRAFTS {
            return Err(format!("a review holds at most {MAX_DRAFTS} remarks not sent: send some first"));
        }
        if self.remarks.len() >= MAX_REVIEW_REMARKS {
            return Err(format!("a review takes at most {MAX_REVIEW_REMARKS} remarks"));
        }
        let id = self.next_remark_id();
        self.remarks.push(DiffRemark {
            id: id.clone(),
            kind: d.kind,
            file: d.file,
            side: d.side,
            lines: d.lines,
            quote: d.quote,
            hunk: d.hunk,
            text,
            to: d.to,
            head: self.head.clone(),
            at: self.head.clone(),
            outdated: false,
            created_ms: now,
            draft: true,
            round: None,
            passed_to: None,
            outcome: None,
        });
        self.updated_ms = now;
        Ok(id)
    }

    fn draft_mut(&mut self, id: &str) -> Result<&mut DiffRemark, String> {
        self.remarks.iter_mut().find(|r| r.id == id && r.draft).ok_or_else(|| format!("no remark {:?} not sent yet", clip_chars(id, 16)))
    }

    /// The person changes a draft's words.
    pub fn edit_draft(&mut self, id: &str, text: &str, now: u64) -> Result<(), String> {
        let text = remark_words(text)?;
        let r = self.draft_mut(id)?;
        if r.kind.needs_text() && text.is_empty() {
            return Err(format!("a {} remark needs words", r.kind.as_str()));
        }
        r.text = text;
        self.updated_ms = now;
        Ok(())
    }

    /// The person sends a draft to someone else. A general comment cannot
    /// go where one waits already.
    pub fn readdress_draft(&mut self, id: &str, to: Addressee, now: u64) -> Result<(), String> {
        let r = self.draft_mut(id)?;
        let global = r.kind == DiffRemarkKind::Global;
        if global && self.remarks.iter().any(|o| o.draft && o.kind == DiffRemarkKind::Global && o.to == to && o.id != id) {
            return Err(format!("a general comment to {to} is already written: edit that one"));
        }
        self.draft_mut(id)?.to = to;
        self.updated_ms = now;
        Ok(())
    }

    /// The person deletes a draft.
    pub fn drop_draft(&mut self, id: &str, now: u64) -> Result<(), String> {
        self.draft_mut(id)?;
        self.remarks.retain(|r| !(r.id == id && r.draft));
        self.updated_ms = now;
        Ok(())
    }

    /// **Send round**: every draft to `to` becomes round N, sent now on the
    /// review's head. Needs one. Changes no plan and no merge.
    pub fn send(&mut self, to: &Addressee, now: u64) -> Result<DiffRound, String> {
        let ids: Vec<String> = self.drafts().filter(|r| &r.to == to).map(|r| r.id.clone()).collect();
        if ids.is_empty() {
            return Err(format!("no remark to {to} to send"));
        }
        if self.rounds.len() >= MAX_ROUNDS {
            return Err(format!("a review takes at most {MAX_ROUNDS} rounds"));
        }
        let n = self.rounds.last().map_or(0, |r| r.n) + 1;
        for r in self.remarks.iter_mut().filter(|r| ids.contains(&r.id)) {
            r.draft = false;
            r.round = Some(n);
        }
        let round = DiffRound { n, to: to.clone(), sent_ms: now, head: self.head.clone(), remarks: ids };
        self.rounds.push(round.clone());
        self.updated_ms = now;
        Ok(round)
    }

    /// `by` answers sent remarks, all or none: an outcome (`not_done` and
    /// `question` with words), a pass to one of `plan_threads` (the lead
    /// only), or both. The lead answers any remark; a thread only those
    /// addressed or passed to it. A later answer replaces the earlier one;
    /// a pass alone leaves a remark unanswered. Returns the ids answered.
    pub fn answer(&mut self, by: &Addressee, answers: Vec<AnswerIn>, plan_threads: &[String], now: u64) -> Result<Vec<String>, String> {
        if answers.is_empty() {
            return Err("no answer given".into());
        }
        let mut seen = HashSet::new();
        let mut checked = Vec::with_capacity(answers.len());
        for a in answers {
            let id = clip_chars(&a.remark, 16);
            // A draft is refused as a remark that does not exist: an agent
            // never learns that one is written.
            let r = self.remark(&a.remark).filter(|r| !r.draft).ok_or_else(|| format!("no sent remark {id:?} in this review"))?;
            if !seen.insert(a.remark.clone()) {
                return Err(format!("{id} is answered twice"));
            }
            if !r.visible_to(by) {
                return Err(format!("{id} is not addressed or passed to {by}: the lead answers it"));
            }
            if let Some(t) = &a.passed_to {
                if *by != Addressee::Lead {
                    return Err("only the lead passes a remark to a thread".into());
                }
                if !plan_threads.iter().any(|p| p == t) {
                    return Err(format!("{:?} is not a thread of plan {}", clip_chars(t, 64), self.plan));
                }
            }
            let answer = brief(&a.answer, MAX_TEXT, &format!("the answer to {id}"))?;
            match a.outcome {
                None if a.passed_to.is_none() => return Err(format!("{id}: give an outcome (done, partly, not_done or question), or pass it to a thread")),
                Some(o) if matches!(o, Outcome::NotDone | Outcome::Question) && answer.is_empty() => {
                    return Err(format!("{id}: {} needs an answer (why not, or the question)", o.as_str()))
                }
                _ => {}
            }
            checked.push((a.remark, a.outcome, answer, a.passed_to));
        }
        let mut ids = Vec::with_capacity(checked.len());
        for (id, outcome, answer, passed_to) in checked {
            let r = self.remarks.iter_mut().find(|r| r.id == id).expect("checked above");
            if passed_to.is_some() {
                r.passed_to = passed_to;
            }
            if let Some(outcome) = outcome {
                r.outcome = Some(DiffOutcome { outcome, answer, by: by.clone(), at_ms: now });
            }
            ids.push(id);
        }
        self.updated_ms = now;
        Ok(ids)
    }

    /// The files whose remarks [`DiffReview::set_head`] re-anchors: give
    /// each one's patch.
    pub fn files_to_reanchor(&self) -> Vec<String> {
        let mut out: Vec<String> = self.remarks.iter().filter(|r| !r.file.is_empty()).map(|r| r.file.clone()).collect();
        out.sort();
        out.dedup();
        out
    }

    /// A new head (the CI rebuilt, the thread committed): the review, its
    /// remarks and rounds stay, every remark is re-anchored on it.
    /// `patches` holds each file of [`DiffReview::files_to_reanchor`] as
    /// the new range shows it: `Some(hunks)` (empty: in the range, no hunk
    /// read, as a binary or too large file), or `None` (no longer in the
    /// range). A file missing from the map counts as `None`. Viewed marks
    /// stay: a file whose blob changed reads as not viewed by itself.
    pub fn set_head(&mut self, base: &str, merge_base: &str, head: &str, patches: &BTreeMap<String, Option<Vec<Hunk>>>, now: u64) -> Reanchored {
        self.base = base.into();
        self.merge_base = merge_base.into();
        self.head = head.into();
        let mut out = Reanchored::default();
        for r in self.remarks.iter_mut() {
            if r.kind == DiffRemarkKind::Global {
                continue;
            }
            let was = r.outdated;
            let hunks = patches.get(&r.file).and_then(|p| p.as_deref());
            let place = match (r.kind, hunks) {
                (_, None) => None,
                (DiffRemarkKind::File, Some(_)) => Some((None, r.hunk.clone())),
                (DiffRemarkKind::Hunk, Some(h)) => find_hunk(h, &r.hunk, r.side, &r.quote).map(|hdr| (None, hdr)),
                (_, Some(h)) => find_lines(h, r.side, &r.quote, r.lines.map(|l| l.from)).map(|(l, hdr)| (Some(l), hdr)),
            };
            match place {
                Some((lines, hunk)) => {
                    if lines.is_some() {
                        r.lines = lines;
                    }
                    r.hunk = hunk;
                    r.at = head.into();
                    r.outdated = false;
                    out.placed += 1;
                }
                None => {
                    r.outdated = true;
                    out.outdated += 1;
                    out.newly_outdated += !was as usize;
                }
            }
        }
        self.updated_ms = now;
        out
    }

    /// The person marks `file` viewed, as its blob at head is now.
    pub fn mark_viewed(&mut self, file: &str, blob: &str, now: u64) -> Result<(), String> {
        check_path(file)?;
        if blob.is_empty() || blob.len() > 64 || !blob.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("a viewed mark needs the file's blob id".into());
        }
        if !self.viewed.contains_key(file) && self.viewed.len() >= MAX_VIEWED {
            return Err(format!("a review keeps at most {MAX_VIEWED} files viewed"));
        }
        self.viewed.insert(file.into(), blob.into());
        self.updated_ms = now;
        Ok(())
    }

    pub fn unmark_viewed(&mut self, file: &str, now: u64) {
        if self.viewed.remove(file).is_some() {
            self.updated_ms = now;
        }
    }

    /// Viewed: marked, and its blob at head is the one marked.
    pub fn is_viewed(&self, file: &str, blob_at_head: &str) -> bool {
        self.viewed.get(file).is_some_and(|b| b == blob_at_head)
    }

    /// "N of M files viewed" over the range's files: each held against its
    /// blob at head, a deleted file against its blob at the merge base.
    pub fn progress_of(&self, files: &[RangeFile]) -> (usize, usize) {
        self.progress(files.iter().map(|f| (f.path.as_str(), viewed_blob(f))))
    }

    /// "N of M files viewed": `files` are the range's, with their blob at
    /// head.
    pub fn progress<'a>(&self, files: impl IntoIterator<Item = (&'a str, &'a str)>) -> (usize, usize) {
        files.into_iter().fold((0, 0), |(n, m), (f, b)| (n + self.is_viewed(f, b) as usize, m + 1))
    }
}

/// The blob a viewed mark on `f` is made and held against: at head, or at
/// the merge base for a deleted file ("" when git gave neither).
pub fn viewed_blob(f: &RangeFile) -> &str {
    f.blob.as_deref().or(f.old_blob.as_deref()).unwrap_or("")
}

// ─── Re-anchoring ────────────────────────────────────────────────────────

/// Where the quoted lines are in `hunks`, on `side`: the same run of
/// lines, exact text, consecutive in one hunk. Several runs (duplicated
/// lines): the one starting nearest `near`, the first on a tie (the first
/// without `near`). `None`: not there, or no quote. Looks at the first
/// [`MAX_PATCH_LINES`] lines of the patch, so it costs at most that many
/// times [`MAX_QUOTE_LINES`] comparisons. Returns the lines and their
/// hunk's header.
pub fn find_lines(hunks: &[Hunk], side: Side, quote: &str, near: Option<u32>) -> Option<(LineRange, String)> {
    if quote.is_empty() {
        return None;
    }
    let want: Vec<&str> = quote.split('\n').take(MAX_QUOTE_LINES + 1).collect();
    if want.len() > MAX_QUOTE_LINES {
        return None;
    }
    let mut budget = MAX_PATCH_LINES;
    let mut best: Option<(u32, LineRange, &str)> = None;
    for h in hunks {
        if budget == 0 {
            break;
        }
        let take = h.lines.len().min(budget);
        budget -= take;
        let lines: Vec<(u32, &str)> = h.lines[..take]
            .iter()
            .filter_map(|l| match side {
                Side::New => l.new.map(|n| (n, l.text.as_str())),
                Side::Old => l.old.map(|n| (n, l.text.as_str())),
            })
            .collect();
        if lines.len() < want.len() {
            continue;
        }
        for start in 0..=lines.len() - want.len() {
            let run = &lines[start..start + want.len()];
            if run.iter().zip(&want).all(|((_, t), w)| t == w) {
                let range = LineRange { from: run[0].0, to: run[want.len() - 1].0 };
                let d = near.map_or(0, |n| n.abs_diff(range.from));
                if best.as_ref().is_none_or(|(bd, _, _)| d < *bd) {
                    best = Some((d, range, &h.header));
                }
            }
        }
    }
    best.map(|(_, r, h)| (r, h.to_string()))
}

/// A hunk header's `@@ -a,b +c,d @@`, without the function name git adds.
pub fn header_core(header: &str) -> &str {
    let h = header.trim();
    match h.strip_prefix("@@").and_then(|rest| rest.find("@@")) {
        Some(i) => &h[..i + 4],
        None => h,
    }
}

/// A hunk remark's hunk on a new head: the same header (its core), else
/// the hunk holding its quoted lines, else none.
fn find_hunk(hunks: &[Hunk], header: &str, side: Side, quote: &str) -> Option<String> {
    let core = header_core(header);
    hunks
        .iter()
        .take(MAX_PATCH_LINES)
        .find(|h| header_core(&h.header) == core)
        .map(|h| h.header.clone())
        .or_else(|| find_lines(hunks, side, quote, None).map(|(_, h)| h))
}

// ─── Chapters ────────────────────────────────────────────────────────────

/// One part of a chapter: a whole file, or one of its hunks; written
/// `path` or `path#@@ -10,6 +10,9 @@`. Read leniently (a stored plan always
/// loads); checked by [`clean_chapters`] when proposed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Part {
    pub path: String,
    pub hunk: Option<String>,
}

impl From<String> for Part {
    fn from(s: String) -> Self {
        match s.find("#@@") {
            Some(i) => Part { path: s[..i].to_string(), hunk: Some(s[i + 1..].to_string()) },
            None => Part { path: s, hunk: None },
        }
    }
}

impl From<Part> for String {
    fn from(p: Part) -> String {
        match p.hunk {
            Some(h) => format!("{}#{h}", p.path),
            None => p.path,
        }
    }
}

/// A chapter of the lead's on a merge: the files and hunks of one idea.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sentence: String,
    pub parts: Vec<Part>,
}

/// One line of lead text: invisible and control characters dropped,
/// whitespace runs made one space, trimmed; refused over `max` characters.
fn lead_line(s: &str, max: usize, what: &str) -> Result<String, String> {
    let clean = crate::terminal::sanitize_typed(s);
    let one = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = one.chars().count();
    if n > max {
        return Err(format!("{what} is {n} characters, over the limit of {max}"));
    }
    Ok(one)
}

/// The lead's chapters, checked: at most [`MAX_CHAPTERS`], each with a
/// title and a part, titles and sentences cleaned as lead text and within
/// their limits, at most [`MAX_CHAPTER_PARTS`] parts in all, each a
/// relative path (with a hunk header), none twice. Refused whole, naming
/// the limit.
pub fn clean_chapters(chapters: Vec<Chapter>) -> Result<Vec<Chapter>, String> {
    if chapters.len() > MAX_CHAPTERS {
        return Err(format!("a merge has at most {MAX_CHAPTERS} chapters"));
    }
    let total: usize = chapters.iter().map(|c| c.parts.len()).sum();
    if total > MAX_CHAPTER_PARTS {
        return Err(format!("chapters name at most {MAX_CHAPTER_PARTS} files and hunks in all, not {total}"));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(chapters.len());
    for (i, c) in chapters.into_iter().enumerate() {
        let k = i + 1;
        let title = lead_line(&c.title, MAX_CHAPTER_TITLE, &format!("the title of chapter {k}"))?;
        if title.is_empty() {
            return Err(format!("chapter {k} needs a title"));
        }
        let sentence = lead_line(&c.sentence, MAX_CHAPTER_SENTENCE, &format!("the sentence of chapter {k}"))?;
        if c.parts.is_empty() {
            return Err(format!("chapter {k} names no file"));
        }
        let mut parts = Vec::with_capacity(c.parts.len());
        for p in c.parts {
            check_path(&p.path).map_err(|e| format!("chapter {k}: {e}"))?;
            let hunk = match &p.hunk {
                Some(h) => {
                    let h = h.trim();
                    check_hunk_header(h, true).map_err(|e| format!("chapter {k}: {e}"))?;
                    Some(h.to_string())
                }
                None => None,
            };
            let key = (p.path.clone(), hunk.as_deref().map(|h| header_core(h).to_string()));
            if !seen.insert(key) {
                return Err(format!("chapter {k}: {:?} is named twice", clip_chars(&String::from(Part { path: p.path, hunk }), 120)));
            }
            parts.push(Part { path: p.path, hunk });
        }
        out.push(Chapter { title, sentence, parts });
    }
    Ok(out)
}

/// A file as a chapter shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedFile {
    pub path: String,
    /// Its hunks in this chapter, in file order (none for a file without).
    pub hunks: Vec<String>,
    /// Every hunk of the file is here.
    pub whole: bool,
    /// A hunk this chapter named is gone: the file stands in for it.
    pub fallback: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedChapter {
    pub title: String,
    pub sentence: String,
    pub files: Vec<PlacedFile>,
    /// The last chapter, [`NOT_IN_A_CHAPTER`].
    pub rest: bool,
}

/// The range's files and hunks placed in the lead's chapters. Each hunk
/// goes to one chapter: first to a chapter naming it (`path#@@ …@@`,
/// matched on [`header_core`]), then to the first naming its file whole or
/// naming a hunk of it that is gone (the fallback to the file). A file
/// without hunks is one unit. What no chapter takes goes to a last
/// chapter, [`NOT_IN_A_CHAPTER`]. A file whose headers were not read
/// ([`RangeFile::hunk_headers`] `None`) is one unit, placed whole by the
/// first chapter naming it or a hunk of it. A part naming a file not in the range is
/// skipped; a chapter left empty is dropped. Files in a chapter come in the
/// order its parts name them, in the last one in the range's order. No
/// chapters: an empty list (the screen shows threads, then files).
pub fn place_chapters(chapters: &[Chapter], files: &[RangeFile]) -> Vec<PlacedChapter> {
    if chapters.is_empty() {
        return vec![];
    }
    let index: BTreeMap<&str, usize> = files.iter().enumerate().map(|(i, f)| (f.path.as_str(), i)).collect();
    // owner[file][unit]: the chapter it went to. A file without hunks has
    // one unit.
    let mut owner: Vec<Vec<Option<usize>>> = files.iter().map(|f| vec![None; f.hunk_headers.as_ref().map_or(1, |h| h.len().max(1))]).collect();
    let mut fallback: HashSet<(usize, usize)> = HashSet::new();
    let headers = |fi: usize| files[fi].hunk_headers.as_deref().unwrap_or(&[]);
    let hunk_of = |fi: usize, h: &str| headers(fi).iter().position(|x| header_core(x) == header_core(h));
    for (ci, c) in chapters.iter().enumerate() {
        for p in &c.parts {
            let (Some(&fi), Some(h)) = (index.get(p.path.as_str()), &p.hunk) else { continue };
            if let Some(hi) = hunk_of(fi, h) {
                owner[fi][hi].get_or_insert(ci);
            }
        }
    }
    for (ci, c) in chapters.iter().enumerate() {
        for p in &c.parts {
            let Some(&fi) = index.get(p.path.as_str()) else { continue };
            // Headers not known: a hunk part names its file, no fallback said.
            let known = files[fi].hunk_headers.is_some();
            let gone = known && p.hunk.as_deref().is_some_and(|h| hunk_of(fi, h).is_none());
            let unknown = !known && p.hunk.is_some();
            if p.hunk.is_none() || gone || unknown {
                if gone {
                    fallback.insert((ci, fi));
                }
                for u in owner[fi].iter_mut() {
                    u.get_or_insert(ci);
                }
            }
        }
    }
    let placed = |fi: usize, who: Option<usize>| -> Option<PlacedFile> {
        let units = &owner[fi];
        let mine: Vec<usize> = (0..units.len()).filter(|&u| units[u] == who).collect();
        if mine.is_empty() {
            return None;
        }
        let f = &files[fi];
        Some(PlacedFile {
            path: f.path.clone(),
            hunks: mine.iter().filter_map(|&u| headers(fi).get(u).cloned()).collect(),
            whole: mine.len() == units.len(),
            fallback: who.is_some_and(|ci| fallback.contains(&(ci, fi))),
        })
    };
    let mut out = Vec::new();
    for (ci, c) in chapters.iter().enumerate() {
        let mut order: Vec<usize> = Vec::new();
        for p in &c.parts {
            if let Some(&fi) = index.get(p.path.as_str()) {
                if !order.contains(&fi) {
                    order.push(fi);
                }
            }
        }
        let files: Vec<PlacedFile> = order.into_iter().filter_map(|fi| placed(fi, Some(ci))).collect();
        if !files.is_empty() {
            out.push(PlacedChapter { title: c.title.clone(), sentence: c.sentence.clone(), files, rest: false });
        }
    }
    let rest: Vec<PlacedFile> = (0..files.len()).filter_map(|fi| placed(fi, None)).collect();
    if !rest.is_empty() {
        out.push(PlacedChapter { title: NOT_IN_A_CHAPTER.into(), sentence: String::new(), files: rest, rest: true });
    }
    out
}

// ─── Storage ─────────────────────────────────────────────────────────────

/// Every review, as the daemon keeps them: one file per sandbox,
/// `reviews/<sandbox>.json`, a list (as `plans/` and `batches/`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReviewBook {
    reviews: Vec<DiffReview>,
}

impl ReviewBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load(reviews: impl IntoIterator<Item = DiffReview>) -> Self {
        ReviewBook { reviews: reviews.into_iter().collect() }
    }

    pub fn get(&self, plan: &str, source: &Source) -> Option<&DiffReview> {
        self.reviews.iter().find(|r| r.plan == plan && &r.source == source)
    }

    pub fn get_mut(&mut self, plan: &str, source: &Source) -> Option<&mut DiffReview> {
        self.reviews.iter_mut().find(|r| r.plan == plan && &r.source == source)
    }

    /// The review of `plan` from `source`, made on `head` when there is
    /// none. An existing one is returned as it is, its head included: when
    /// the head moved, the daemon calls [`DiffReview::set_head`].
    pub fn open(&mut self, plan: &str, sandbox: &str, source: Source, base: &str, merge_base: &str, head: &str, now: u64) -> Result<&mut DiffReview, String> {
        if let Some(i) = self.reviews.iter().position(|r| r.plan == plan && r.source == source) {
            return Ok(&mut self.reviews[i]);
        }
        if self.of_plan(plan).len() >= MAX_REVIEWS_PER_PLAN {
            return Err(format!("plan {plan} has {MAX_REVIEWS_PER_PLAN} reviews already, the limit"));
        }
        self.reviews.push(DiffReview::new(plan, sandbox, source, base, merge_base, head, now));
        Ok(self.reviews.last_mut().expect("just pushed"))
    }

    pub fn of_plan(&self, plan: &str) -> Vec<&DiffReview> {
        self.reviews.iter().filter(|r| r.plan == plan).collect()
    }

    /// What `reviews/<sandbox>.json` holds.
    pub fn of_sandbox(&self, sandbox: &str) -> Vec<DiffReview> {
        self.reviews.iter().filter(|r| r.sandbox == sandbox).cloned().collect()
    }

    /// Keeps the reviews of the plans `keep` says: the daemon drops a
    /// pruned plan's reviews with it. Returns the sandboxes changed.
    pub fn retain_plans(&mut self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        let mut changed: Vec<String> = self.reviews.iter().filter(|r| !keep(&r.plan)).map(|r| r.sandbox.clone()).collect();
        self.reviews.retain(|r| keep(&r.plan));
        changed.sort();
        changed.dedup();
        changed
    }
}

/// A sandbox's reviews file read entry by entry, as [`crate::plans::parse_batches`]:
/// `None` when it is not a list; else the reviews and, for each entry this
/// build cannot read, `<plan> <source>: <error>` with the plan and source
/// kept to safe characters (never the content). One bad review hides none
/// of the others.
pub fn parse_reviews(text: &str) -> Option<(Vec<DiffReview>, Vec<String>)> {
    let list: Vec<serde_json::Value> = serde_json::from_str(text).ok()?;
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for v in list {
        let field = |k: &str| {
            let s: String = v.get(k).and_then(|i| i.as_str()).unwrap_or("").chars().take(64).filter(|c| c.is_ascii_alphanumeric() || ":-_.".contains(*c)).collect();
            if s.is_empty() {
                "(none)".to_string()
            } else {
                s
            }
        };
        let id = format!("{} {}", field("plan"), field("source"));
        match serde_json::from_value::<DiffReview>(v) {
            Ok(r) => ok.push(r),
            Err(e) => bad.push(format!("{id}: {e}")),
        }
    }
    Some((ok, bad))
}

/// A sandbox's reviews as its file holds them.
pub fn serialize_reviews(reviews: &[DiffReview]) -> String {
    serde_json::to_string_pretty(reviews).expect("a review always serializes")
}

// ─── Checks ──────────────────────────────────────────────────────────────

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

fn clip_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The person's words: trimmed, refused over [`MAX_TEXT`].
fn remark_words(text: &str) -> Result<String, String> {
    brief(text, MAX_TEXT, "the remark").map_err(|e| e.replace(" (or put the detail in a file in the repo and point to it)", ""))
}

/// A path relative to the repository: not empty, within [`MAX_PATH`]
/// bytes, no leading `/`, no `..` part, no control character.
fn check_path(p: &str) -> Result<(), String> {
    if p.is_empty() {
        return Err("a file is needed".into());
    }
    if p.len() > MAX_PATH {
        return Err(format!("a file's path is {} bytes, over the limit of {MAX_PATH}", p.len()));
    }
    if p.starts_with('/') || p.split('/').any(|s| s == "..") || p.chars().any(char::is_control) {
        return Err(format!("{:?} is not a path in the repository", clip_chars(p, 80)));
    }
    Ok(())
}

/// Quoted lines within [`MAX_QUOTE_LINES`] and [`MAX_QUOTE_CHARS`].
fn check_quote(q: &str) -> Result<(), String> {
    let n = q.chars().count();
    if n > MAX_QUOTE_CHARS {
        return Err(format!("the quoted lines are {n} characters, over the limit of {MAX_QUOTE_CHARS}"));
    }
    let lines = q.split('\n').count();
    if lines > MAX_QUOTE_LINES {
        return Err(format!("the quote is {lines} lines, over the limit of {MAX_QUOTE_LINES}: remark on the hunk or the file"));
    }
    Ok(())
}

/// A hunk header: `@@ -… +… @@`, within [`MAX_HUNK_HEADER`]; empty only
/// when not `needed`.
fn check_hunk_header(h: &str, needed: bool) -> Result<(), String> {
    if h.is_empty() {
        return if needed { Err("the hunk's header is needed".into()) } else { Ok(()) };
    }
    let n = h.chars().count();
    if n > MAX_HUNK_HEADER {
        return Err(format!("a hunk header is {n} characters, over the limit of {MAX_HUNK_HEADER}"));
    }
    if !h.starts_with("@@ -") || !h[2..].contains("@@") || h.chars().any(char::is_control) {
        return Err(format!("{:?} is not a hunk header (@@ -a,b +c,d @@)", clip_chars(h, 80)));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
