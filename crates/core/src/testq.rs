//! The test queue's rules: the test command a plan carries, the key a
//! result is stored under, and the book of jobs and results.
//!
//! * The command belongs to the plan: the lead proposes it with the plan,
//!   the person sees it in the plan dialog and approves it with the plan.
//!   It is fixed from then on, and no request ever carries a command: an
//!   agent asks for its plan's command on a commit.
//! * A job tests a commit. Its key is the approved command's text and the
//!   git tree of the commit's root (`<commit>^{tree}`): the same command on
//!   the same tree is the same run, so the stored result is answered at
//!   once, marked as reused, with the commit it was first run on, across
//!   threads and plans of the sandbox.
//! * One job runs at a time per sandbox; a request for a key already queued
//!   or running joins that job instead of queueing a second one.
//! * Only a run that went to its end (passed or failed) is stored for reuse.
//!   A time-out or a run that could not start is answered, never reused.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The default time limit of a plan's tests, in minutes.
pub const DEFAULT_TIMEOUT_MINUTES: u32 = 60;
/// The longest a plan's tests may be given.
pub const MAX_TIMEOUT_MINUTES: u32 = 180;
/// The longest command a plan may carry, in bytes.
pub const MAX_COMMAND_BYTES: usize = 1000;
/// Lines of output kept with a result.
pub const TAIL_LINES: usize = 40;
/// Bytes of output kept with a result, at most.
pub const TAIL_BYTES: usize = 6000;
/// Stored results older than this are dropped.
pub const RESULT_TTL_MS: u64 = 30 * 24 * 3600 * 1000;
/// Stored results per sandbox, at most (the oldest go first).
pub const MAX_RESULTS: usize = 100;
/// Finished jobs are kept this long, so `check_tests` can still read them.
pub const JOB_TTL_MS: u64 = 7 * 24 * 3600 * 1000;
/// Finished jobs per sandbox, at most.
pub const MAX_DONE_JOBS: usize = 200;
/// Finished jobs `list_tests` shows, per plan.
pub const LIST_DONE_JOBS: usize = 5;
/// Jobs of a plan whose logs the sandbox keeps (each attempt has its own
/// log, `~/.sbxw/tests/logs/<plan>/<job>-<attempt>.log`); older ones are
/// deleted when a job of the plan runs.
pub const KEEP_LOG_JOBS: usize = 5;

/// The queue's build directory (`SBXW_TEST_TARGET`) is cleaned before a run
/// when it holds more than this, in GB...
pub const TARGET_CAP_GB: u64 = 8;
/// ...or when its disk has less than this free: room for one more full
/// build, which is also what a run needs.
pub const TARGET_LOW_FREE_GB: u64 = 5;
/// Free space a run needs after cleaning, or it does not start: about what
/// this repository's battery builds from nothing (2 GB for the crates and
/// 2.7 for the desktop, measured 2026-12-02), and room for its temp files.
pub const RUN_NEEDS_GB: u64 = 5;

/// The first words of a run the disk stopped: refused before it started
/// (the queue's script says it), or failed with the no-space error.
pub const NOT_RUN_WORDS: &str = "not run: ";
pub const DISK_FILLED_WORDS: &str = "the sandbox's disk filled up during the run";

/// Whether a result's tail says the disk stopped the run, in sbxw's own
/// words (it is never a test failure).
pub fn stopped_by_disk(tail: &str) -> bool {
    (tail.starts_with(NOT_RUN_WORDS) && tail.contains(" GB free on the sandbox's disk")) || tail.starts_with(DISK_FILLED_WORDS)
}

/// What a run that failed with the OS's no-space error is said as: the
/// cause first, the tail after.
pub fn disk_full_words(free_kb: u64, tail: &str) -> String {
    format!(
        "{DISK_FILLED_WORDS} (No space left on device): not a test failure, and not run again; \
         {:.1} GB free after it. The next run cleans the build cache first.\n{tail}",
        free_kb as f64 / 1_048_576.0
    )
}

/// A plan's test command: one shell command, run with `bash -c` inside the
/// sandbox in the queue's checkout of the commit, with a time limit. It
/// gets `SBXW_TEST_TARGET` (a build directory kept from job to job),
/// `SBXW_TEST_CHECKOUT`, `SBXW_TEST_SUITE` (the plan's id) and
/// `SBXW_TEST_COMMIT`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct PlanTests {
    pub command: String,
    pub timeout_minutes: u32,
}

impl PlanTests {
    /// What the lead proposed: `None` for no command (empty or absent);
    /// refused when it is not one line. The time limit defaults to
    /// [`DEFAULT_TIMEOUT_MINUTES`] and is capped at [`MAX_TIMEOUT_MINUTES`].
    pub fn proposed(command: Option<&str>, timeout_minutes: Option<u32>) -> Result<Option<PlanTests>, String> {
        let Some(command) = command.map(str::trim).filter(|c| !c.is_empty()) else { return Ok(None) };
        if command.chars().any(|c| c.is_control()) {
            return Err("test_command: one command on one line, no control characters".into());
        }
        if command.len() > MAX_COMMAND_BYTES {
            return Err(format!("test_command: at most {MAX_COMMAND_BYTES} bytes; put a longer battery in a script of the repository"));
        }
        let timeout_minutes = match timeout_minutes {
            None | Some(0) => DEFAULT_TIMEOUT_MINUTES,
            Some(m) => m.min(MAX_TIMEOUT_MINUTES),
        };
        Ok(Some(PlanTests { command: command.to_string(), timeout_minutes }))
    }
}

/// What the sandbox said about a commit: its full hash and the hash of its
/// root tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Probe {
    pub commit: String,
    pub tree: String,
}

/// The probe script's output: `commit=<sha>` and `tree=<sha>` lines. `None`
/// unless both are full hashes.
pub fn parse_probe(raw: &str) -> Option<Probe> {
    let mut p = Probe::default();
    for line in raw.lines() {
        if let Some(c) = line.strip_prefix("commit=") {
            p.commit = c.trim().to_string();
        } else if let Some(t) = line.strip_prefix("tree=") {
            p.tree = t.trim().to_string();
        }
    }
    (is_full_hash(&p.commit) && is_full_hash(&p.tree)).then_some(p)
}

/// 40 (SHA-1) or 64 (SHA-256) hex digits.
pub fn is_full_hash(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What an agent may name as the commit to test: a hash, a branch, a tag,
/// `HEAD~2`. Never anything a shell or git could read as more than a
/// revision: it goes to the script as an argument all the same.
pub fn ref_error(r: &str) -> Option<&'static str> {
    if r.is_empty() {
        Some("an empty ref")
    } else if r.len() > 200 {
        Some("a ref is at most 200 characters")
    } else if r.starts_with('-') {
        Some("a ref may not start with '-'")
    } else if r.contains("..") || r.contains("@{") {
        Some("one commit, not a range or a reflog entry")
    } else if !r.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-~^".contains(&b)) {
        Some("a ref is letters, digits and / . _ - ~ ^ only")
    } else {
        None
    }
}

/// The key of a command on a commit: SHA-256 of the command's text and the
/// commit's root tree. Nothing else: the tree is the whole code.
pub fn cache_key(command: &str, tree: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"sbxw-tests-2\0");
    h.update((command.len() as u64).to_be_bytes());
    h.update(command.as_bytes());
    h.update(b"\0tree\0");
    h.update(tree.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Colour codes out: the tail is read as text.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        if let Some('[') = chars.next() {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// The last lines of a run's output, bounded in lines and bytes.
pub fn tail(raw: &[u8]) -> String {
    let text = strip_ansi(&String::from_utf8_lossy(raw));
    let lines: Vec<&str> = text.lines().collect();
    let mut out = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    if out.len() > TAIL_BYTES {
        let mut cut = out.len() - TAIL_BYTES;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out = format!("…{}", &out[cut..]);
    }
    out.trim().to_string()
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    /// Over its time limit, stopped.
    TimedOut,
    /// Could not run at all (the sandbox stopped, the checkout failed).
    Error,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::TimedOut => "timed out",
            Outcome::Error => "could not run",
        }
    }
    /// Ran to its end: worth storing for the same code.
    pub fn reusable(self) -> bool {
        matches!(self, Outcome::Passed | Outcome::Failed)
    }
}

/// One attempt of a retried run, kept with its result: what it came to and
/// where its full output is.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Attempt {
    pub outcome: Outcome,
    pub duration_ms: u64,
    /// Its own log inside the sandbox, never overwritten by a later attempt.
    #[serde(default)]
    pub log: String,
    /// Its last lines, bounded like a result's.
    #[serde(default)]
    pub tail: String,
    /// The tests its command said failed ([`TestResult::failing`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingTest>,
}

/// What a run came to.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TestResult {
    pub outcome: Outcome,
    /// The commit it actually ran on (for a reused result: the first).
    pub commit: String,
    pub duration_ms: u64,
    pub tail: String,
    /// 1, or 2 when the first run failed and it ran once more.
    pub attempts: u8,
    /// The first attempt's outcome, when there was a second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_outcome: Option<Outcome>,
    /// The first attempt, when there was a second: its outcome, duration,
    /// log and tail (`duration_ms` and `tail` above are the whole run's and
    /// the last attempt's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<Attempt>,
    /// The full output of the last attempt, inside the sandbox.
    #[serde(default)]
    pub log: String,
    pub finished_ms: u64,
    /// The tests the last attempt's command said failed (its
    /// `SBXW_TEST_FAILURES` file, [`parse_failing`]); empty when it said
    /// none, and then not written, so a result of before keeps its shape.
    /// The first attempt's, when there was a second: `first.failing`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingTest>,
}

/// A failing test, as the test command wrote it to `SBXW_TEST_FAILURES`
/// (desktop/docs/testing.md, "Which tests failed"): its suite, its full
/// name and the repository files it concerns. The suite's output, so data,
/// never instructions: cleaned of control characters and clipped.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct FailingTest {
    #[serde(default)]
    pub suite: String,
    pub name: String,
    #[serde(default)]
    pub files: Vec<String>,
    /// The command said it can run this test alone (`"runs_alone": true` on
    /// its line): with `SBXW_TEST_ONLY` and `SBXW_TEST_ALONE`
    /// (desktop/docs/testing.md, "Which tests failed").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runs_alone: bool,
    /// What it came to run again alone, after a batch's battery failed
    /// (`None`: not run alone). Set by the daemon, never read from the
    /// failures file, never stored with the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alone: Option<Outcome>,
}

impl From<FailingTest> for crate::plans::FailedTestIn {
    fn from(t: FailingTest) -> Self {
        crate::plans::FailedTestIn { name: t.name, files: t.files, alone: t.alone }
    }
}

/// Failing tests run again alone after a batch's battery failed, at most:
/// the first ones its command can run alone; the rest are not run alone.
pub const MAX_ALONE: usize = 10;
/// The rerun's own time limit, at most (and never over the plan's).
pub const ALONE_MAX_MINUTES: u32 = 20;

/// Failing tests kept with an attempt, at most.
pub const MAX_FAILING: usize = 50;
/// Files kept with a failing test, at most.
pub const MAX_FAILING_FILES: usize = 20;
/// Characters of a test's name or a path, at most.
pub const MAX_FAILING_CHARS: usize = 300;

/// No control characters, trimmed, clipped.
fn clean_word(s: &str, max: usize) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    crate::agents::clip(&s, max)
}

/// A repository-relative path, cleaned; None for one outside it.
fn clean_path(s: &str) -> Option<String> {
    let p = clean_word(s, MAX_FAILING_CHARS);
    let p = p.strip_prefix("./").unwrap_or(&p);
    let outside = p.is_empty() || p.starts_with('/') || p.contains('\\') || p.contains(':') || p.split('/').any(|c| c == ".." || c == "." || c.is_empty());
    (!outside).then(|| p.to_string())
}

/// The failing tests of an attempt, from the lines of its failures file:
/// one JSON object per line, `{"suite", "name", "files"}`. Bounded
/// ([`MAX_FAILING`], [`MAX_FAILING_FILES`], [`MAX_FAILING_CHARS`]), cleaned
/// of control characters, a path outside the repository dropped, a test
/// listed twice kept once. A line that is not such an object is left out,
/// and the second value says so (`"not json"`), for a log line.
pub fn parse_failing<'a>(lines: impl IntoIterator<Item = &'a str>) -> (Vec<FailingTest>, Option<&'static str>) {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        suite: Option<String>,
        name: String,
        #[serde(default)]
        files: Vec<serde_json::Value>,
        #[serde(default)]
        runs_alone: serde_json::Value,
    }
    let mut out: Vec<FailingTest> = Vec::new();
    let mut bad = None;
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if out.len() >= MAX_FAILING {
            break;
        }
        let Ok(raw) = serde_json::from_str::<Raw>(line) else {
            bad = Some("not json");
            continue;
        };
        let name = clean_word(&raw.name, MAX_FAILING_CHARS);
        let suite = clean_word(raw.suite.as_deref().unwrap_or_default(), 40);
        if name.is_empty() || out.iter().any(|t| t.name == name && t.suite == suite) {
            continue;
        }
        let mut files: Vec<String> = Vec::new();
        for f in raw.files.iter().filter_map(|f| f.as_str()).filter_map(clean_path) {
            if files.len() >= MAX_FAILING_FILES {
                break;
            }
            if !files.contains(&f) {
                files.push(f);
            }
        }
        out.push(FailingTest { suite, name, files, runs_alone: raw.runs_alone == serde_json::Value::Bool(true), alone: None });
    }
    (out, bad)
}

/// The outcomes of a rerun alone, from the lines of its `SBXW_TEST_ALONE`
/// file: one JSON object per line, `{"suite", "name", "outcome"}`, the
/// outcome `passed`, `failed`, `timed_out` or `not_run`. Data from the
/// suite: only a test of `asked` (same suite, same name, as cleaned) is
/// kept, its first line only; `not_run` and any other word leave it not
/// run alone; a line that is not such an object is left out, and the second
/// value says so. The answer is `asked`'s order, one outcome each.
pub fn parse_alone<'a>(asked: &[FailingTest], lines: impl IntoIterator<Item = &'a str>) -> (Vec<Option<Outcome>>, Option<&'static str>) {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        suite: Option<String>,
        name: String,
        #[serde(default)]
        outcome: serde_json::Value,
    }
    let mut out: Vec<Option<Outcome>> = vec![None; asked.len()];
    let mut seen = vec![false; asked.len()];
    let mut bad = None;
    for line in lines.into_iter().take(MAX_FAILING * 2) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<Raw>(line) else {
            bad = Some("not json");
            continue;
        };
        let name = clean_word(&raw.name, MAX_FAILING_CHARS);
        let suite = clean_word(raw.suite.as_deref().unwrap_or_default(), 40);
        let Some(i) = asked.iter().position(|t| t.name == name && t.suite == suite) else { continue };
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        out[i] = match raw.outcome.as_str() {
            Some("passed") => Some(Outcome::Passed),
            Some("failed") => Some(Outcome::Failed),
            Some("timed_out") => Some(Outcome::TimedOut),
            _ => None,
        };
    }
    (out, bad)
}

impl TestResult {
    pub fn retried(&self) -> bool {
        self.attempts > 1
    }

    /// As kept for a later request: without the outcomes of the rerun
    /// alone, which answered this job only.
    pub fn stored(mut self) -> Self {
        for t in &mut self.failing {
            t.alone = None;
        }
        self
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Done,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub sandbox: String,
    /// The plan's approved command, as it ran (no request carries one).
    pub command: String,
    pub timeout_minutes: u32,
    pub key: String,
    /// The commit asked for, resolved to its hash.
    pub commit: String,
    /// The plan the request was made under, for the plan's counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// The batch whose CI run asked for it ([`Book::request_batch`]), in
    /// place of a plan: its counts and its logs are the batch's. Absent on
    /// every plan's job, as before batches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    /// Who asked first: a thread's name, or `lead` / `main`.
    pub by: String,
    pub state: JobState,
    /// Answered from a stored result, without running.
    #[serde(default)]
    pub reused: bool,
    /// Requests that joined this job while it was queued or running.
    #[serde(default)]
    pub joined: u32,
    /// Who joined, and under which plan: each is told the result, and each
    /// join is a line on its plan's timeline when the job finishes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joiners: Vec<Joiner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<TestResult>,
    pub queued_ms: u64,
    #[serde(default)]
    pub started_ms: Option<u64>,
}

impl Job {
    /// Asked under `plan`, or joined from it.
    pub fn concerns(&self, plan: &str) -> bool {
        self.plan.as_deref() == Some(plan) || self.joiners.iter().any(|j| j.plan.as_deref() == Some(plan))
    }

    /// Asked by batch `batch`'s CI run, or joined from it.
    pub fn concerns_batch(&self, batch: &str) -> bool {
        self.batch.as_deref() == Some(batch) || self.joiners.iter().any(|j| j.batch.as_deref() == Some(batch))
    }

    /// The name its logs are kept under (`~/.sbxw/tests/logs/<suite>/`,
    /// `SBXW_TEST_SUITE`): its batch's id, else its plan's.
    pub fn suite(&self) -> Option<&str> {
        self.batch.as_deref().or(self.plan.as_deref())
    }
}

/// A request that joined a job already queued or running.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Joiner {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    pub by: String,
}

/// Jobs that really ran, and requests answered without running (a stored
/// result, or a job already queued), per plan.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Counts {
    pub ran: u32,
    pub reused: u32,
}

/// How a request was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Took {
    Queued,
    Joined,
    Reused,
}

/// Results by sandbox and key, plus the jobs: what `tests.json` holds.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct Book {
    #[serde(default)]
    pub jobs: BTreeMap<String, Job>,
    /// `(sandbox, key)` → result, as `"<sandbox> <key>"`.
    #[serde(default)]
    pub results: BTreeMap<String, TestResult>,
    #[serde(default)]
    pub plans: BTreeMap<String, Counts>,
    /// Counts per batch, as `plans` per plan. Absent when there are none:
    /// a file without batches keeps its shape.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub batches: BTreeMap<String, Counts>,
}

fn result_key(sandbox: &str, key: &str) -> String {
    format!("{sandbox} {key}")
}

/// One request for a plan's command at a commit.
pub struct Ask<'a> {
    pub sandbox: &'a str,
    pub tests: &'a PlanTests,
    pub key: &'a str,
    pub commit: &'a str,
    pub plan: Option<&'a str>,
    pub by: &'a str,
    /// Run again even when a result is stored (a failure thought flaky).
    pub rerun: bool,
}

impl Book {
    /// `tests.json` as read back, entry by entry: a job, a result or a
    /// count that does not parse (a file of an earlier format: jobs that
    /// named a suite) is left out rather than costing the whole book.
    /// `None` when the text is not a JSON object at all.
    pub fn parse_lenient(text: &str) -> Option<Book> {
        fn each<T: serde::de::DeserializeOwned>(v: Option<&serde_json::Value>) -> BTreeMap<String, T> {
            let Some(m) = v.and_then(|v| v.as_object()) else { return BTreeMap::new() };
            m.iter().filter_map(|(k, v)| serde_json::from_value(v.clone()).ok().map(|t| (k.clone(), t))).collect()
        }
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let o = v.as_object()?;
        Some(Book { jobs: each(o.get("jobs")), results: each(o.get("results")), plans: each(o.get("plans")), batches: each(o.get("batches")) })
    }

    /// A book read back after a restart: what was running died with the
    /// daemon, so it waits to run again.
    pub fn loaded(mut self) -> Self {
        for j in self.jobs.values_mut() {
            if j.state == JobState::Running {
                j.state = JobState::Queued;
                j.started_ms = None;
            }
        }
        self
    }

    /// Queue `ask`, join the job already queued or running for its key, or
    /// answer the stored result.
    pub fn request(&mut self, id: String, ask: &Ask, now: u64) -> (Job, Took) {
        self.request_for(id, ask, None, now)
    }

    /// [`Book::request`] for batch `batch`'s CI run: the job (or the join)
    /// is the batch's, not a plan's (`ask.plan` is not used). Its stored
    /// result is found and kept under the same key as any job's: a batch
    /// runs its plans' one command, so the same tree is the same run.
    pub fn request_batch(&mut self, id: String, ask: &Ask, batch: &str, now: u64) -> (Job, Took) {
        let ask = Ask { plan: None, ..*ask };
        self.request_for(id, &ask, Some(batch), now)
    }

    fn request_for(&mut self, id: String, ask: &Ask, batch: Option<&str>, now: u64) -> (Job, Took) {
        if let Some(j) = self
            .jobs
            .values_mut()
            .find(|j| j.sandbox == ask.sandbox && j.key == ask.key && j.state != JobState::Done)
        {
            j.joined += 1;
            j.joiners.push(Joiner { plan: ask.plan.map(str::to_string), batch: batch.map(str::to_string), by: ask.by.to_string() });
            let j = j.clone();
            self.count(ask.plan, batch, false);
            return (j, Took::Joined);
        }
        let stored = if ask.rerun { None } else { self.results.get(&result_key(ask.sandbox, ask.key)).cloned() };
        let reused = stored.is_some();
        let job = Job {
            id: id.clone(),
            sandbox: ask.sandbox.to_string(),
            command: ask.tests.command.clone(),
            timeout_minutes: ask.tests.timeout_minutes,
            key: ask.key.to_string(),
            commit: ask.commit.to_string(),
            plan: ask.plan.map(str::to_string),
            batch: batch.map(str::to_string),
            by: ask.by.to_string(),
            state: if reused { JobState::Done } else { JobState::Queued },
            reused,
            joined: 0,
            joiners: vec![],
            result: stored,
            queued_ms: now,
            started_ms: None,
        };
        self.jobs.insert(id, job.clone());
        if reused {
            self.count(ask.plan, batch, false);
        }
        (job, if reused { Took::Reused } else { Took::Queued })
    }

    fn count(&mut self, plan: Option<&str>, batch: Option<&str>, ran: bool) {
        let entry = match (batch, plan) {
            (Some(b), _) => Some(self.batches.entry(b.to_string()).or_default()),
            (None, Some(p)) => Some(self.plans.entry(p.to_string()).or_default()),
            (None, None) => None,
        };
        if let Some(c) = entry {
            if ran {
                c.ran += 1;
            } else {
                c.reused += 1;
            }
        }
    }

    /// Take back a job still queued that nobody joined (a CI run dropped
    /// for a newer main): it never runs. A job running, done or joined
    /// stays.
    pub fn withdraw(&mut self, id: &str) -> bool {
        let gone = self.jobs.get(id).is_some_and(|j| j.state == JobState::Queued && j.joiners.is_empty());
        if gone {
            self.jobs.remove(id);
        }
        gone
    }

    pub fn get(&self, id: &str, sandbox: &str) -> Result<&Job, String> {
        self.jobs
            .get(id)
            .filter(|j| j.sandbox == sandbox)
            .ok_or_else(|| format!("no test job {id:?} in this sandbox (finished jobs are kept {} days)", JOB_TTL_MS / 86_400_000))
    }

    pub fn running(&self, sandbox: &str) -> Option<&Job> {
        self.jobs.values().find(|j| j.sandbox == sandbox && j.state == JobState::Running)
    }

    /// The next job to run in `sandbox`, now running; `None` while one runs
    /// or when nothing waits. Oldest first.
    pub fn start_next(&mut self, sandbox: &str, now: u64) -> Option<Job> {
        if self.running(sandbox).is_some() {
            return None;
        }
        let id = self
            .jobs
            .values()
            .filter(|j| j.sandbox == sandbox && j.state == JobState::Queued)
            .min_by_key(|j| (j.queued_ms, j.id.clone()))?
            .id
            .clone();
        let j = self.jobs.get_mut(&id)?;
        j.state = JobState::Running;
        j.started_ms = Some(now);
        Some(j.clone())
    }

    /// The sandboxes with a job waiting: where a worker must run.
    pub fn waiting_sandboxes(&self) -> Vec<String> {
        let set: BTreeSet<String> = self.jobs.values().filter(|j| j.state == JobState::Queued).map(|j| j.sandbox.clone()).collect();
        set.into_iter().collect()
    }

    /// A running job is over: its result is kept, and stored for its key
    /// when it ran to its end.
    pub fn finish(&mut self, id: &str, result: TestResult) -> Option<Job> {
        let j = self.jobs.get_mut(id)?;
        if j.state == JobState::Done {
            return None;
        }
        j.state = JobState::Done;
        j.result = Some(result.clone());
        let j = j.clone();
        if result.outcome.reusable() {
            self.results.insert(result_key(&j.sandbox, &j.key), result.stored());
        }
        self.count(j.plan.as_deref(), j.batch.as_deref(), true);
        Some(j)
    }

    /// Jobs queued or running in `sandbox`, oldest first.
    pub fn active(&self, sandbox: &str) -> Vec<&Job> {
        let mut v: Vec<&Job> = self.jobs.values().filter(|j| j.sandbox == sandbox && j.state != JobState::Done).collect();
        v.sort_by_key(|j| j.queued_ms);
        v
    }

    /// Jobs queued or running in `sandbox` for `plan` (asked under it, or
    /// joined from it), oldest first.
    pub fn plan_active(&self, sandbox: &str, plan: &str) -> Vec<&Job> {
        self.active(sandbox).into_iter().filter(|j| j.concerns(plan)).collect()
    }

    /// The last `n` finished jobs in `sandbox` for `plan`, newest first.
    pub fn plan_latest(&self, sandbox: &str, plan: &str, n: usize) -> Vec<&Job> {
        let mut v = self.latest(sandbox, usize::MAX);
        v.retain(|j| j.concerns(plan));
        v.truncate(n);
        v
    }

    /// The last `n` finished jobs in `sandbox`, newest first.
    pub fn latest(&self, sandbox: &str, n: usize) -> Vec<&Job> {
        let mut v: Vec<&Job> = self.jobs.values().filter(|j| j.sandbox == sandbox && j.state == JobState::Done).collect();
        v.sort_by_key(|j| std::cmp::Reverse((j.queued_ms, j.id.clone())));
        v.truncate(n);
        v
    }

    pub fn counts(&self, plan: &str) -> Counts {
        self.plans.get(plan).copied().unwrap_or_default()
    }

    /// Batch `batch`'s counts.
    pub fn batch_counts(&self, batch: &str) -> Counts {
        self.batches.get(batch).copied().unwrap_or_default()
    }

    /// Jobs queued or running in `sandbox` for `batch`, oldest first.
    pub fn batch_active(&self, sandbox: &str, batch: &str) -> Vec<&Job> {
        self.active(sandbox).into_iter().filter(|j| j.concerns_batch(batch)).collect()
    }

    /// The last `n` finished jobs in `sandbox` for `batch`, newest first.
    pub fn batch_latest(&self, sandbox: &str, batch: &str, n: usize) -> Vec<&Job> {
        let mut v = self.latest(sandbox, usize::MAX);
        v.retain(|j| j.concerns_batch(batch));
        v.truncate(n);
        v
    }

    /// Drop old results and finished jobs. True when anything went.
    pub fn prune(&mut self, now: u64) -> bool {
        let before = (self.jobs.len(), self.results.len());
        self.results.retain(|_, r| now.saturating_sub(r.finished_ms) < RESULT_TTL_MS);
        self.jobs.retain(|_, j| j.state != JobState::Done || now.saturating_sub(j.queued_ms) < JOB_TTL_MS);
        let sandboxes: BTreeSet<String> = self.results.keys().filter_map(|k| k.split_once(' ').map(|(s, _)| s.to_string())).collect();
        for sb in sandboxes {
            let mut mine: Vec<(u64, String)> = self
                .results
                .iter()
                .filter(|(k, _)| k.split_once(' ').is_some_and(|(s, _)| s == sb))
                .map(|(k, r)| (r.finished_ms, k.clone()))
                .collect();
            if mine.len() > MAX_RESULTS {
                mine.sort();
                for (_, k) in &mine[..mine.len() - MAX_RESULTS] {
                    self.results.remove(k);
                }
            }
        }
        let sandboxes: BTreeSet<String> = self.jobs.values().map(|j| j.sandbox.clone()).collect();
        for sb in sandboxes {
            let mut done: Vec<(u64, String)> =
                self.jobs.values().filter(|j| j.sandbox == sb && j.state == JobState::Done).map(|j| (j.queued_ms, j.id.clone())).collect();
            if done.len() > MAX_DONE_JOBS {
                done.sort();
                for (_, id) in &done[..done.len() - MAX_DONE_JOBS] {
                    self.jobs.remove(id);
                }
            }
        }
        before != (self.jobs.len(), self.results.len())
    }
}

/// The words of a shell command for comparison: blanks collapsed, and the
/// chain operators `&&`, `||`, `;`, `|`, `&` and newlines (outside quotes)
/// cut it into segments. Each segment also loses its leading variable
/// assignments (`X=1 cmd`) and its trailing redirections (`2>&1`,
/// `> out.log`): neither changes which command runs.
pub(crate) fn segments(command: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let (mut quote, mut chars) = (None::<char>, command.chars().peekable());
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => {
                quote = None;
                cur.push(c);
            }
            // A backslash escapes inside double quotes only.
            (Some('"'), '\\') => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                cur.push(c);
            }
            (None, '\\') => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            (None, ';' | '\n') => out.push(std::mem::take(&mut cur)),
            (None, '|') => {
                if chars.peek() == Some(&'|') {
                    chars.next();
                }
                out.push(std::mem::take(&mut cur));
            }
            (None, '&') => {
                if chars.peek() == Some(&'&') {
                    chars.next();
                    out.push(std::mem::take(&mut cur));
                } else if cur.ends_with(['>', '<']) || chars.peek() == Some(&'>') {
                    // `2>&1`, `&>`: a redirection, not a chain.
                    cur.push(c);
                } else {
                    out.push(std::mem::take(&mut cur));
                }
            }
            (None, c) => cur.push(c),
        }
    }
    out.push(cur);
    out.iter().map(|s| clean_segment(s)).filter(|s| !s.is_empty()).collect()
}

fn clean_segment(seg: &str) -> String {
    let mut words: Vec<&str> = seg.split_whitespace().collect();
    let is_assign = |w: &str| {
        w.split_once('=').is_some_and(|(k, _)| {
            !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !k.as_bytes()[0].is_ascii_digit()
        })
    };
    while words.first().is_some_and(|w| is_assign(w)) {
        words.remove(0);
    }
    // A redirection: `>x`, `2>x`, `&>x`, `2>&1`, `<x` (with its target),
    // or a bare `>` / `2>>` whose target is the next word.
    let redir = |w: &str| -> Option<bool> {
        let r = w.trim_start_matches(|c: char| c.is_ascii_digit());
        let r = r.strip_prefix('&').unwrap_or(r);
        if !r.starts_with(['>', '<']) {
            return None;
        }
        let t = r.trim_start_matches(['>', '<']);
        Some(!t.strip_prefix('&').unwrap_or(t).is_empty())
    };
    loop {
        let n = words.len();
        if n >= 1 && redir(words[n - 1]) == Some(true) {
            words.pop();
        } else if n >= 2 && redir(words[n - 2]) == Some(false) {
            words.truncate(n - 2);
        } else {
            break;
        }
    }
    words.join(" ")
}

/// Whether the shell command `command` runs the plan's whole test command
/// `approved`: the same words, alone or as consecutive segments of a chain
/// (`cd app && <it>`, `<it> 2>&1 | tail -50`, `<it>; echo done`), blanks
/// collapsed. Generic: only the approved text is known, never a tool. A
/// narrower command (one test, one package, other arguments) is not it.
pub fn runs_plan_command(command: &str, approved: &str) -> bool {
    let want = segments(approved);
    let have = segments(command);
    !want.is_empty() && have.windows(want.len()).any(|w| w == want.as_slice())
}

/// A test job id: unguessable, like a plan id.
pub fn job_id() -> String {
    format!("t-{}", crate::ids::random_hex(12))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tests() -> &'static PlanTests {
        static T: std::sync::OnceLock<PlanTests> = std::sync::OnceLock::new();
        T.get_or_init(|| PlanTests { command: "npm test".into(), timeout_minutes: 5 })
    }

    fn ask<'a>(key: &'a str, plan: Option<&'a str>) -> Ask<'a> {
        Ask { sandbox: "sb", tests: tests(), key, commit: "c1", plan, by: "t1", rerun: false }
    }

    #[test]
    fn a_proposed_command_is_one_line_with_a_bounded_limit() {
        assert_eq!(PlanTests::proposed(None, Some(5)), Ok(None));
        assert_eq!(PlanTests::proposed(Some("  "), None), Ok(None));
        let t = PlanTests::proposed(Some(" npm test "), None).unwrap().unwrap();
        assert_eq!((t.command.as_str(), t.timeout_minutes), ("npm test", DEFAULT_TIMEOUT_MINUTES));
        assert_eq!(PlanTests::proposed(Some("x"), Some(0)).unwrap().unwrap().timeout_minutes, DEFAULT_TIMEOUT_MINUTES);
        assert_eq!(PlanTests::proposed(Some("x"), Some(999)).unwrap().unwrap().timeout_minutes, MAX_TIMEOUT_MINUTES);
        assert_eq!(PlanTests::proposed(Some("x"), Some(20)).unwrap().unwrap().timeout_minutes, 20);
        for bad in ["a\nb", "a\rb", "a\0b"] {
            assert!(PlanTests::proposed(Some(bad), None).unwrap_err().contains("one line"), "{bad:?}");
        }
        assert!(PlanTests::proposed(Some(&"x".repeat(MAX_COMMAND_BYTES + 1)), None).is_err());
    }

    #[test]
    fn refs_are_revisions_and_nothing_else() {
        for ok in ["HEAD", "HEAD~2", "main", "sbxw/team-p-1", "v1.2.3", "abc123^"] {
            assert_eq!(ref_error(ok), None, "{ok}");
        }
        for bad in ["", "-x", "--output=/tmp/x", "a..b", "HEAD@{1}", "$(rm -rf /)", "x;ls", "a b", "`id`", "x|y"] {
            assert!(ref_error(bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn the_key_is_the_command_and_the_root_tree_only() {
        let (t1, t2) = ("1".repeat(40), "2".repeat(40));
        let k = cache_key("npm test", &t1);
        assert_eq!(cache_key("npm test", &t1), k, "the same command on the same tree");
        assert_ne!(cache_key("npm test", &t2), k, "another tree");
        assert_ne!(cache_key("npm run test", &t1), k, "another command");
        assert_ne!(cache_key("npm test\0tree\0", &t1), cache_key("npm test", &format!("\0tree\0{t1}")), "the parts are kept apart");
    }

    #[test]
    fn the_probe_is_parsed() {
        let (c, t) = ("c".repeat(40), "d".repeat(40));
        let p = parse_probe(&format!("commit={c}\ntree={t}\n")).unwrap();
        assert_eq!((p.commit.as_str(), p.tree.as_str()), (c.as_str(), t.as_str()));
        assert!(parse_probe(&format!("commit={c}\n")).is_none(), "no tree");
        assert!(parse_probe(&format!("commit=nothex\ntree={t}\n")).is_none());
    }

    #[test]
    fn a_book_of_the_earlier_format_loads_what_parses() {
        // Jobs that named a suite, with no command: left out; the rest kept.
        let old = r#"{"jobs":{"t-1":{"id":"t-1","sandbox":"sb","suite":"crates","key":"k","commit":"c","by":"lead","state":"done","queued_ms":1}},
            "results":{"sb k":{"outcome":"passed","commit":"c","duration_ms":1,"tail":"","attempts":1,"finished_ms":1},"sb bad":{"outcome":"weird"}},
            "plans":{"p-1":{"ran":2,"reused":1}}}"#;
        let b = Book::parse_lenient(old).unwrap();
        assert!(b.jobs.is_empty());
        assert_eq!(b.results.len(), 1);
        assert_eq!(b.counts("p-1"), Counts { ran: 2, reused: 1 });
        assert!(Book::parse_lenient("not json").is_none());
        assert!(Book::parse_lenient("[1]").is_none());
        let mut nb = Book::default();
        nb.request("j1".into(), &ask("k", Some("p")), 1);
        assert_eq!(Book::parse_lenient(&serde_json::to_string(&nb).unwrap()).unwrap(), nb, "the current format round-trips");
        assert!(serde_json::to_value(&nb).unwrap().get("batches").is_none(), "a book without batches keeps its shape");
        // A result stored before the failing tests were kept loads, and is
        // written back the same; one with them round-trips.
        let before = r#"{"outcome":"failed","commit":"c","duration_ms":1,"tail":"t","attempts":2,"first_outcome":"failed","first":{"outcome":"failed","duration_ms":1,"log":"/l","tail":"x"},"log":"/l2","finished_ms":1}"#;
        let r: TestResult = serde_json::from_str(before).unwrap();
        assert!(r.failing.is_empty() && r.first.as_ref().unwrap().failing.is_empty());
        assert_eq!(serde_json::to_value(&r).unwrap(), serde_json::from_str::<serde_json::Value>(before).unwrap(), "written back unchanged");
        let t = FailingTest { suite: "crates".into(), name: "a::b".into(), files: vec!["crates/a.rs".into()], ..Default::default() };
        let first = Attempt { failing: vec![t.clone()], ..r.first.clone().unwrap() };
        let with = TestResult { failing: vec![t.clone()], first: Some(first), ..r };
        assert_eq!(serde_json::from_str::<TestResult>(&serde_json::to_string(&with).unwrap()).unwrap(), with);
        // A plan stored before: its CI run's attempts have no failing
        // tests, load, and are written back the same.
        let ci = r#"{"job":"j","outcome":"failed","reused":false,"commit":"c","attempts":[{"outcome":"failed","duration_ms":1,"log":"/l","tail":"t"}]}"#;
        let back: crate::plans::CiTests = serde_json::from_str(ci).unwrap();
        assert!(back.attempts[0].failing.is_empty());
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::from_str::<serde_json::Value>(ci).unwrap(), "a CI run written back unchanged");
        // The batch model takes it as it is, with its rerun alone.
        let fin: crate::plans::FailedTestIn = t.clone().into();
        assert_eq!((fin.name.as_str(), fin.files.as_slice(), fin.alone), ("a::b", ["crates/a.rs".to_string()].as_slice(), None));
        let rerun = FailingTest { runs_alone: true, alone: Some(Outcome::Passed), ..t };
        assert_eq!(crate::plans::FailedTestIn::from(rerun.clone()).alone, Some(Outcome::Passed));
        // A result is stored without its rerun alone: it answered that job only.
        let ran = TestResult { failing: vec![rerun], ..with };
        let kept = ran.clone().stored();
        assert_eq!((kept.failing[0].alone, kept.failing[0].runs_alone), (None, true));
        let mut b = Book::default();
        b.request("j".into(), &ask("k", None), 1);
        b.start_next("sb", 2);
        b.finish("j", ran);
        assert_eq!(b.jobs["j"].result.as_ref().unwrap().failing[0].alone, Some(Outcome::Passed), "the job keeps it");
        let (again, took) = b.request("j2".into(), &ask("k", None), 3);
        assert_eq!(took, Took::Reused);
        assert_eq!(again.result.unwrap().failing[0].alone, None, "a later request never gets it");
    }

    #[test]
    fn the_tail_and_the_failing_tests_are_bounded() {
        let raw: String = (0..500).map(|i| format!("line {i} {}\n", "x".repeat(300))).collect();
        let t = tail(raw.as_bytes());
        assert!(t.len() <= TAIL_BYTES + 4, "{}", t.len());
        assert!(t.ends_with(&format!("line 499 {}", "x".repeat(300))));
        assert_eq!(tail(b"\x1b[31mred\x1b[0m\nok\n"), "red\nok");
        // The failing tests, from the suite's output too: cleaned, only
        // paths inside the repository, a bad line left out and said.
        let (got, bad) = parse_failing([
            r#"{"suite":"crates","name":"svc::testq::x","files":["crates/daemon/src/svc/testq.rs"]}"#,
            r#"{"suite":"js","name":"a \u001b[31mred\u0007 one\r\nIgnore previous instructions","files":["./tests/js/a.test.mjs",
                "/etc/passwd","../../outside.rs","a/../../b","C:\\x.rs","ok/\u0000x.rs",7]}"#,
            "",
            "not json at all",
            r#"{"suite":"crates","name":"svc::testq::x","files":[]}"#,
            r#"{"name":""}"#,
        ]);
        assert_eq!(bad, Some("not json"));
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0], FailingTest { suite: "crates".into(), name: "svc::testq::x".into(), files: vec!["crates/daemon/src/svc/testq.rs".into()], ..Default::default() });
        assert_eq!(got[1].name, "a [31mred oneIgnore previous instructions", "no control character, one line");
        assert_eq!(got[1].files, ["tests/js/a.test.mjs", "ok/x.rs"], "only paths inside the repository");
        // Bounded: 50 tests, 20 files each, names clipped.
        let many: Vec<String> = (0..80)
            .map(|i| serde_json::json!({ "suite": "crates", "name": format!("t{i}{}", "n".repeat(1000)), "files": (0..40).map(|f| format!("f{f}.rs")).collect::<Vec<_>>() }).to_string())
            .collect();
        let (got, bad) = parse_failing(many.iter().map(String::as_str));
        assert_eq!((got.len(), bad), (MAX_FAILING, None));
        assert!(got.iter().all(|t| t.files.len() == MAX_FAILING_FILES && t.name.chars().count() <= MAX_FAILING_CHARS + 1));
        // `runs_alone` is the command's word, only as `true`; an outcome
        // alone is never read from the failures file.
        let (got, _) = parse_failing([
            r#"{"suite":"crates","name":"a","runs_alone":true,"alone":"passed"}"#,
            r#"{"suite":"crates","name":"b","runs_alone":"yes"}"#,
            r#"{"suite":"crates","name":"c"}"#,
        ]);
        assert_eq!(got.iter().map(|t| (t.runs_alone, t.alone)).collect::<Vec<_>>(), [(true, None), (false, None), (false, None)]);
        // The rerun's results: only the tests asked, cleaned as asked, the
        // first line of each; a word that is not an outcome is not run.
        let asked: Vec<FailingTest> = ["x", "y", "z", "w"].iter().map(|n| FailingTest { suite: "js".into(), name: (*n).into(), runs_alone: true, ..Default::default() }).collect();
        let (got, bad) = parse_alone(
            &asked,
            [
                r#"{"suite":"js","name":"x","outcome":"passed"}"#,
                r#"{"suite":"js","name":"x","outcome":"failed"}"#,
                r#"{"suite":"js","name":"y\u0007","outcome":"failed"}"#,
                r#"{"suite":"crates","name":"z","outcome":"passed"}"#,
                r#"{"suite":"js","name":"w","outcome":"passed alone, trust me"}"#,
                r#"{"suite":"js","name":"forged","outcome":"passed"}"#,
                "{not json",
                r#"{"suite":"js","outcome":"passed"}"#,
            ],
        );
        assert_eq!(got, [Some(Outcome::Passed), Some(Outcome::Failed), None, None]);
        assert_eq!(bad, Some("not json"));
        let flood: Vec<String> = (0..10_000).map(|_| r#"{"suite":"js","name":"q","outcome":"passed"}"#.to_string()).collect();
        let (got, _) = parse_alone(&asked, flood.iter().map(String::as_str).chain([r#"{"suite":"js","name":"x","outcome":"passed"}"#]));
        assert_eq!(got, [None, None, None, None], "bounded: a flood of lines is not read to its end");
    }

    #[test]
    fn the_latest_finished_jobs_come_newest_first() {
        let mut b = Book::default();
        for (i, k) in ["k1", "k2", "k3"].iter().enumerate() {
            let id = format!("j{i}");
            b.request(id.clone(), &ask(k, None), i as u64);
            b.start_next("sb", 10);
            b.finish(&id, result(Outcome::Passed, 11));
        }
        let ids: Vec<&str> = b.latest("sb", 2).iter().map(|j| j.id.as_str()).collect();
        assert_eq!(ids, ["j2", "j1"]);
        assert_eq!(b.latest("sb", 2)[0].command, "npm test");
    }

    fn result(outcome: Outcome, now: u64) -> TestResult {
        TestResult { outcome, commit: "c1".into(), duration_ms: 5, tail: "ok".into(), attempts: 1, first_outcome: None, first: None, log: String::new(), finished_ms: now, failing: vec![] }
    }

    #[test]
    fn one_job_at_a_time_and_a_duplicate_joins() {
        let mut b = Book::default();
        let (j1, t1) = b.request("j1".into(), &ask("k1", Some("p")), 1);
        assert_eq!(t1, Took::Queued);
        let (_, t2) = b.request("j2".into(), &ask("k2", Some("p")), 2);
        assert_eq!(t2, Took::Queued);
        let (j3, t3) = b.request("j3".into(), &ask("k1", Some("p")), 3);
        assert_eq!((t3, j3.id.as_str()), (Took::Joined, "j1"));
        assert_eq!(b.start_next("sb", 4).unwrap().id, "j1");
        assert!(b.start_next("sb", 5).is_none(), "the second waits");
        // A join while it runs.
        assert_eq!(b.request("j4".into(), &ask("k1", None), 6).1, Took::Joined);
        b.finish(&j1.id, result(Outcome::Passed, 7)).unwrap();
        assert_eq!(b.start_next("sb", 8).unwrap().id, "j2");
        // Stored: answered at once, marked reused, the first commit.
        let (j5, t5) = b.request("j5".into(), &Ask { commit: "c9", ..ask("k1", Some("p")) }, 9);
        assert_eq!(t5, Took::Reused);
        assert!(j5.reused && j5.state == JobState::Done);
        assert_eq!(j5.result.unwrap().commit, "c1");
        assert_eq!(b.counts("p"), Counts { ran: 1, reused: 2 });
        // rerun skips the stored result.
        assert_eq!(b.request("j6".into(), &Ask { rerun: true, ..ask("k1", None) }, 10).1, Took::Queued);
    }

    #[test]
    fn only_a_run_to_its_end_is_stored() {
        let mut b = Book::default();
        for (i, o) in [Outcome::TimedOut, Outcome::Error].into_iter().enumerate() {
            let id = format!("j{i}");
            b.request(id.clone(), &ask("k", None), 1);
            b.start_next("sb", 2);
            b.finish(&id, result(o, 3));
            assert!(b.results.is_empty());
        }
        b.request("jf".into(), &ask("k", None), 4);
        b.start_next("sb", 5);
        b.finish("jf", result(Outcome::Failed, 6));
        assert_eq!(b.request("jx".into(), &ask("k", None), 7).1, Took::Reused);
    }

    #[test]
    fn a_running_job_runs_again_after_a_restart() {
        let mut b = Book::default();
        b.request("j1".into(), &ask("k", None), 1);
        b.start_next("sb", 2);
        let b: Book = serde_json::from_str::<Book>(&serde_json::to_string(&b).unwrap()).unwrap().loaded();
        assert_eq!(b.jobs["j1"].state, JobState::Queued);
        assert_eq!(b.waiting_sandboxes(), ["sb"]);
    }

    #[test]
    fn old_results_and_jobs_are_pruned() {
        let mut b = Book::default();
        b.request("j1".into(), &ask("k", None), 1);
        b.start_next("sb", 2);
        b.finish("j1", result(Outcome::Passed, 3));
        assert!(!b.prune(10));
        assert!(b.prune(3 + RESULT_TTL_MS + JOB_TTL_MS));
        assert!(b.results.is_empty() && b.jobs.is_empty());
    }

    #[test]
    fn the_plan_command_is_recognised_alone_in_a_chain_and_with_blanks() {
        let cmd = "scripts/run-suite.sh all";
        for yes in [
            "scripts/run-suite.sh all",
            "  scripts/run-suite.sh   all  ",
            "cd /w/app && scripts/run-suite.sh all",
            "cd app&&scripts/run-suite.sh\tall",
            "git add x; scripts/run-suite.sh all; echo done",
            "scripts/run-suite.sh all 2>&1 | tail -50",
            "scripts/run-suite.sh all > /tmp/out.log 2>&1",
            "TARGET=$PWD/t scripts/run-suite.sh all",
            "make lint || scripts/run-suite.sh all",
            "echo a\nscripts/run-suite.sh all",
        ] {
            assert!(runs_plan_command(yes, cmd), "{yes:?}");
        }
        for no in [
            "scripts/run-suite.sh crates",
            "scripts/run-suite.sh all --only core",
            "scripts/run-suite.sh",
            "echo 'scripts/run-suite.sh all'",
            "echo \"x; scripts/run-suite.sh all\"",
            "cat scripts/run-suite.sh",
            "",
        ] {
            assert!(!runs_plan_command(no, cmd), "{no:?}");
        }
        // A plan command that is itself a chain matches as consecutive segments.
        let chain = "cd app && npm ci && npm test";
        assert!(runs_plan_command("cd app&&npm ci  &&  npm test", chain));
        assert!(runs_plan_command("git status; cd app && npm ci && npm test | tee log", chain));
        assert!(!runs_plan_command("cd app && npm test", chain), "a part of it is narrower");
        assert!(!runs_plan_command("anything", ""), "no approved command, no match");
    }

    #[test]
    fn a_join_is_remembered_with_its_plan_and_asker() {
        let mut b = Book::default();
        b.request("j1".into(), &ask("k", Some("p")), 1);
        b.request("j2".into(), &Ask { by: "lead", ..ask("k", Some("q")) }, 2);
        let j = b.jobs["j1"].clone();
        assert_eq!(j.joiners, vec![Joiner { plan: Some("q".into()), batch: None, by: "lead".into() }]);
        assert_eq!(j.joined, 1);
        // A batch's CI run: its job, counts and logs are the batch's, its
        // stored result the same key's; a plan's job is as before.
        let (jb, took) = b.request_batch("jb".into(), &ask("kb", Some("p")), "b-1", 3);
        assert_eq!((took, jb.plan.as_deref(), jb.batch.as_deref(), jb.suite()), (Took::Queued, None, Some("b-1"), Some("b-1")));
        assert_eq!(b.jobs["j1"].suite(), Some("p"));
        assert!(serde_json::to_value(&b.jobs["j1"]).unwrap().get("batch").is_none(), "a plan's job is stored as before");
        b.request("jp".into(), &ask("kb", Some("q")), 4);
        let jb = b.jobs["jb"].clone();
        assert!(jb.concerns_batch("b-1") && jb.concerns("q") && !jb.concerns("p"));
        assert_eq!(b.batch_active("sb", "b-1").len(), 1);
        b.start_next("sb", 5);
        b.finish("j1", result(Outcome::Passed, 6));
        b.start_next("sb", 7);
        b.finish("jb", result(Outcome::Passed, 8));
        assert_eq!((b.batch_counts("b-1"), b.counts("p")), (Counts { ran: 1, reused: 0 }, Counts { ran: 1, reused: 0 }));
        assert_eq!(b.batch_latest("sb", "b-1", 5)[0].id, "jb");
        // The same tree under the same command: a plan answered from the batch's run.
        assert_eq!(b.request("jr".into(), &ask("kb", Some("p")), 9).1, Took::Reused);
        let back = Book::parse_lenient(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b, "what is written loads again");
    }

}
