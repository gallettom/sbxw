//! Ticket sync with an external tracker (plan A: GitHub issues): the source
//! a person sets per sandbox, its status, the requests the sync script
//! takes and the answers it gives, the issues as data, and the fixed texts
//! sbxw writes back.
//!
//! The daemon holds no token and has no HTTPS client. Every call to a
//! tracker is made by one script ([`SCRIPT`]), with no agent, run with
//! `node` in the daemon's own sync sandbox, through sbx's MCP gateway where
//! the tracker's MCP server is loaded. This module is pure: it builds the
//! requests, reads the answers (as data), and writes the texts.
//!
//! What goes to the tracker is decided here and nowhere else:
//!
//! * fixed text: one comment starting with `[sbxw]` (kept up to date; where
//!   the server cannot edit it, a second one when the ticket is merged) and
//!   one `sbxw:` label per column (and the two clarification states of a
//!   Backlog ticket),
//!   written from the column, a branch name and a commit hash only;
//! * and, only with the source's "Agents may ask questions on the issue"
//!   ticked, two texts the person reads, edits and sends themselves each
//!   time: the lead's question about a Planned ticket ([`QUESTION_HEAD`]) and
//!   the summary of the work once merged ([`SUMMARY_HEAD`]). Each is a new
//!   comment under a fixed first line, masked for personal data by the
//!   daemon, and never sent without the person's click.
//!
//! Nothing an agent writes reaches the tracker by any other way, and nothing
//! at all once a plan is approved.
//!
//! Tracker-neutral but for [`Tracker`]: GitLab and Jira come later through
//! the same requests.

use crate::tickets::{self, Column, Mark};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The sync script, piped to `node -` in the sync sandbox on each run.
pub const SCRIPT: &str = include_str!("../../../assets/tracker-sync.js");

/// The marker the script's answer line starts with (its last line).
pub const ANSWER: &str = "SBXW-TRACKER ";

/// The filter label an issue carries to be imported, by default.
pub const DEFAULT_LABEL: &str = "sbxw";
/// What every state label sbxw writes starts with; the script removes the
/// others of that prefix when it sets one.
pub const LABEL_PREFIX: &str = "sbxw:";
/// What every comment sbxw writes starts with.
pub const COMMENT_PREFIX: &str = "[sbxw]";
/// What a comment of sbxw's, fixed or published by the person, starts with:
/// any other is someone's answer.
pub const OWN_PREFIX: &str = "[sbxw";
/// The label of a Backlog ticket whose question waits on the issue.
pub const LABEL_CLARIFY: &str = "sbxw:needs-clarification";
/// The label of a Backlog ticket whose question was answered on the issue.
pub const LABEL_WAITING: &str = "sbxw:waiting-for-plan";
/// The first line of a question the person publishes; `{sandbox}` is the
/// sandbox's name.
pub const QUESTION_HEAD: &str = "[sbxw agent] Question from the lead of {sandbox}:";
/// The first line of a summary the person publishes.
pub const SUMMARY_HEAD: &str = "[sbxw agent] Summary of the work:";
/// Characters of a text the person publishes, its first line included.
pub const MAX_PUBLISH: usize = 8000;
/// Characters of one issue comment kept.
pub const MAX_COMMENT: usize = 4000;
/// Characters of a comment's author.
pub const MAX_AUTHOR: usize = 40;
/// Comments kept of one round of questions.
pub const MAX_COMMENTS: usize = 30;
/// Tickets whose issue comments one sync reads at most.
pub const MAX_COMMENT_READS: usize = 20;

/// How often a source is polled.
pub const POLL_MS: u64 = 5 * 60 * 1000;
/// Pages of issues one sync reads at most (the script's pages).
pub const MAX_PAGES: u32 = 20;
/// An attachment, at most.
pub const MAX_ATTACHMENT: u64 = 8 << 20;
/// Attachments one issue brings at most.
pub const MAX_ATTACHMENTS: usize = 10;
/// Labels kept of one issue.
pub const MAX_LABELS: usize = 20;
/// Characters of one label.
pub const MAX_LABEL: usize = 50;
/// Characters of a repository (`owner/repo`).
pub const MAX_REPO: usize = 140;
/// Characters of a link.
pub const MAX_URL: usize = 400;
/// Write-backs one sandbox queues at most; past it the oldest of a ticket
/// that has a newer one go first (a newer one says all the older did).
pub const MAX_QUEUE: usize = 2000;
/// A write the tracker refused, or one the MCP server has no tool for, is
/// not retried with backoff: it waits this long after the failed try (the
/// time is kept in the queue on disk, so a restart does not shorten it),
/// or until the person presses Refresh or saves the source.
pub const WAIT_FOR_PERSON_MS: u64 = 24 * 3600 * 1000;
/// When sbxw's one comment on an issue cannot be edited (the MCP server
/// has no tool for it), the comment stays as first written and the label
/// carries the state; with this on (the person's choice), a second comment
/// is posted once, when the ticket reaches Merged, with the commit. A
/// server that can edit keeps the one comment, edited.
pub const NEW_COMMENT_AT_MERGE: bool = true;

/// The trackers sbxw knows. The only tracker-specific value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Tracker {
    #[default]
    Github,
}

impl Tracker {
    pub fn id(self) -> &'static str {
        match self {
            Tracker::Github => "github",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Tracker::Github => "GitHub",
        }
    }
    /// The name of the MCP server the person registers in Setup, MCP, and
    /// which the sync sandbox loads.
    pub fn mcp_server(self) -> &'static str {
        match self {
            Tracker::Github => "github",
        }
    }
    /// What the sync sandbox may reach besides the gateway: where the
    /// issues' attachments are served: the script's own download hosts.
    /// Unverified against a real sbx.
    pub fn hosts(self) -> &'static [&'static str] {
        match self {
            Tracker::Github => &["github.com", "api.github.com", "objects.githubusercontent.com", "private-user-images.githubusercontent.com", "user-images.githubusercontent.com", "raw.githubusercontent.com"],
        }
    }
    /// An issue's key: `owner/repo#12`.
    pub fn key(self, repo: &str, number: u64) -> String {
        match self {
            Tracker::Github => format!("{repo}#{number}"),
        }
    }
    /// Whether `url` is a link of this tracker (an issue's, an attachment's).
    pub fn url_ok(self, url: &str) -> bool {
        if url.len() > MAX_URL || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return false;
        }
        let Some(rest) = url.strip_prefix("https://") else { return false };
        let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
        match self {
            Tracker::Github => host == "github.com" || host.ends_with(".githubusercontent.com"),
        }
    }
    /// A repository as the person types it, checked: `owner/repo`.
    pub fn parse_repo(self, s: &str) -> Result<String, String> {
        let s = s.trim().trim_end_matches(".git").trim_matches('/');
        // The sync script's own rules, so a source it would refuse is refused
        // here, when it is set: an owner of 1 to 39 letters, digits and dashes
        // starting with a letter or digit; a name of 1 to 100 letters, digits,
        // dots, dashes and underscores, not starting with a dot.
        let ok_owner = |p: &str| !p.is_empty() && p.len() <= 39 && !p.starts_with('-') && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let ok_name = |p: &str| !p.is_empty() && p.len() <= 100 && !p.starts_with('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        match self {
            Tracker::Github => match s.split_once('/') {
                Some((o, r)) if ok_owner(o) && ok_name(r) && s.len() <= MAX_REPO => Ok(format!("{o}/{r}")),
                _ => Err("a GitHub repository is owner/name, for example acme/web".into()),
            },
        }
    }
}

/// The GitHub repository `origin` points at, from `git remote get-url
/// origin`: `https://github.com/o/r(.git)`, `git@github.com:o/r(.git)`,
/// `ssh://git@github.com/o/r(.git)`. Only pre-fills the source.
pub fn detect_github(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("https://github.com/")
        .or_else(|| u.strip_prefix("http://github.com/"))
        .or_else(|| u.strip_prefix("git@github.com:"))
        .or_else(|| u.strip_prefix("ssh://git@github.com/"))
        .or_else(|| u.strip_prefix("ssh://git@github.com:22/"))
        .or_else(|| u.strip_prefix("git://github.com/"))
        .or_else(|| {
            // https://user@github.com/o/r
            let r = u.strip_prefix("https://")?;
            let (cred, path) = r.split_once('@')?;
            (!cred.contains('/')).then_some(())?;
            path.strip_prefix("github.com/")
        })?;
    let parts: Vec<&str> = rest.trim_end_matches('/').splitn(3, '/').collect();
    if parts.len() != 2 {
        return None;
    }
    Tracker::Github.parse_repo(&format!("{}/{}", parts[0], parts[1])).ok()
}

/// A source as the person sets it for one sandbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub tracker: Tracker,
    pub repo: String,
    pub label: String,
    pub auto_close: bool,
    /// "Agents may ask questions on the issue": the person may publish the
    /// lead's question on a Planned ticket's issue, and a summary once it is
    /// merged. Off by default.
    pub ask_on_issue: bool,
}

impl Default for Source {
    fn default() -> Self {
        Source { tracker: Tracker::Github, repo: String::new(), label: DEFAULT_LABEL.into(), auto_close: false, ask_on_issue: false }
    }
}

/// What `POST /api/tickets/:sandbox/source` takes.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SourceDraft {
    pub tracker: Option<Tracker>,
    pub repo: Option<String>,
    pub label: Option<String>,
    pub auto_close: Option<bool>,
    pub ask_on_issue: Option<bool>,
}

impl SourceDraft {
    pub fn check(self) -> Result<Source, String> {
        let tracker = self.tracker.unwrap_or_default();
        let repo = tracker.parse_repo(self.repo.as_deref().unwrap_or(""))?;
        let label = self.label.as_deref().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(DEFAULT_LABEL).to_string();
        if label.chars().count() > MAX_LABEL || label.chars().any(|c| c.is_control() || matches!(c, ',' | '"')) {
            return Err(format!("a filter label is at most {MAX_LABEL} characters, with no comma or quote"));
        }
        if label.starts_with(LABEL_PREFIX) {
            return Err(format!("labels starting with {LABEL_PREFIX} are sbxw's own: pick another filter label"));
        }
        Ok(Source { tracker, repo, label, auto_close: self.auto_close.unwrap_or(false), ask_on_issue: self.ask_on_issue.unwrap_or(false) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SyncState {
    #[default]
    Off,
    Ok,
    Syncing,
    Failed,
}

/// Why a run failed. The first six are the script's; the rest the daemon's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Auth,
    MissingServer,
    RateLimit,
    NotFound,
    Network,
    Unsupported,
    /// The run took longer than its bound.
    Timeout,
    /// No answer line, or one that does not parse.
    BadAnswer,
    /// The sync sandbox could not be created, started or reached.
    Sandbox,
    /// A write the tracker refused while reads work (GitHub's 403): the
    /// account or token cannot write issues. Waits for the person.
    Refused,
    /// The MCP server lists no tool for a write (an issues toolset that is
    /// read-only). Waits for the person.
    NoWriteTool,
}

impl ErrorKind {
    fn parse(s: &str) -> ErrorKind {
        match s {
            "auth" => ErrorKind::Auth,
            "missing_server" => ErrorKind::MissingServer,
            "rate_limit" => ErrorKind::RateLimit,
            "not_found" => ErrorKind::NotFound,
            "network" => ErrorKind::Network,
            "unsupported" => ErrorKind::Unsupported,
            "refused" => ErrorKind::Refused,
            "no_write_tool" => ErrorKind::NoWriteTool,
            _ => ErrorKind::BadAnswer,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            ErrorKind::Auth => "auth",
            ErrorKind::MissingServer => "missing_server",
            ErrorKind::RateLimit => "rate_limit",
            ErrorKind::NotFound => "not_found",
            ErrorKind::Network => "network",
            ErrorKind::Unsupported => "unsupported",
            ErrorKind::Timeout => "timeout",
            ErrorKind::BadAnswer => "bad_answer",
            ErrorKind::Sandbox => "sandbox",
            ErrorKind::Refused => "refused",
            ErrorKind::NoWriteTool => "no_write_tool",
        }
    }
    /// Not tried again with backoff: only after [`WAIT_FOR_PERSON_MS`], or
    /// on the person's Refresh or Save.
    pub fn waits_for_person(self) -> bool {
        matches!(self, ErrorKind::Refused | ErrorKind::NoWriteTool)
    }
    /// Says nothing of one issue but of the tracker, the server or the
    /// sandbox: the other write-backs wait as long (no call per issue).
    pub fn of_every_write(self) -> bool {
        !matches!(self, ErrorKind::NotFound | ErrorKind::Unsupported)
    }
    /// What the person can do, one sentence. `until`: the rate limit's end
    /// as people read it.
    pub fn hint(self, t: Tracker, until: Option<&str>) -> String {
        let s = t.mcp_server();
        let name = t.title();
        match self {
            ErrorKind::Auth => format!("Sign in to {name} again in Setup, MCP (server '{s}')."),
            ErrorKind::MissingServer => format!("Add the {name} MCP server in Setup, MCP, named '{s}', and sign in to it."),
            ErrorKind::RateLimit => match until {
                Some(u) => format!("{name} limits the requests: sbxw tries again after {u}."),
                None => format!("{name} limits the requests: sbxw tries again later."),
            },
            ErrorKind::NotFound => format!("{name} does not show this repository to your account: check its name, and that your sign-in can read it."),
            ErrorKind::Network => format!("{name} could not be reached: sbxw tries again at the next sync."),
            ErrorKind::Unsupported => format!("The {name} MCP server lacks a tool sbxw needs: update it in Setup, MCP."),
            ErrorKind::Timeout => "The sync took too long: sbxw tries again at the next sync.".into(),
            ErrorKind::BadAnswer => "The sync script gave no answer sbxw can read: update sbxw, or tell its maintainers.".into(),
            ErrorKind::Sandbox => "sbxw's sync sandbox (sbxw-sync) could not run: check sbx, then press Refresh.".into(),
            ErrorKind::Refused => format!("{name} refused the write: the account or token the {name} MCP server uses cannot write issues. Give it write access to issues in Setup, MCP (server '{s}'), then press Refresh."),
            ErrorKind::NoWriteTool => format!("The {name} MCP server offers no tool to write to an issue: its issues toolset may be read-only. Turn its issues write tools on in Setup, MCP (server '{s}'), then press Refresh."),
        }
    }
    /// The Board warning posted once per failure kind.
    pub fn warning(self, t: Tracker, repo: &str) -> String {
        format!("Ticket sync with {} ({repo}) failed: {}", t.title(), self.hint(t, None))
    }
}

/// Where a source stands.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub state: SyncState,
    pub last_ok_ms: Option<u64>,
    pub error: Option<ErrorKind>,
    pub hint: Option<String>,
    /// A rate limit's end: nothing is asked before it.
    pub retry_at_ms: Option<u64>,
    /// The failure kinds already posted on the Board since the last success.
    pub warned: Vec<ErrorKind>,
    /// The kinds of failed writes already posted on the Board, until no
    /// write-back fails. Kept apart from the reads': a sync that reads
    /// does not say the writes work, nor the reverse.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub write_warned: Vec<ErrorKind>,
    /// What the last probe said: how the script reaches the tools
    /// (`direct`, `mcp-exec`), and each operation's tool. Data, shown only.
    pub via: Option<String>,
    pub ops: std::collections::BTreeMap<String, String>,
    pub probed_ms: Option<u64>,
}

impl Status {
    /// Keeps what a probe answer says, cleaned and bounded.
    pub fn set_probe(&mut self, v: &Value, now: u64) {
        self.via = v.get("via").and_then(Value::as_str).map(|s| tickets::clean(s, 40, false)).filter(|s| !s.is_empty());
        self.ops = v
            .get("ops")
            .and_then(Value::as_object)
            .map(|m| m.iter().take(20).map(|(k, v)| (tickets::clean(k, 40, false), tickets::clean(v.as_str().unwrap_or(""), 80, false))).collect())
            .unwrap_or_default();
        self.probed_ms = Some(now);
    }
}

/// A run that failed, as data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: ErrorKind,
    /// For the log only, cleaned and short; never a ticket's words.
    pub message: String,
    pub retry_after_s: Option<u64>,
    /// Why a `fetch` failed, when the script says (a closed list).
    pub reason: Option<FetchWhy>,
    /// Which call of the operation failed, when the script says.
    pub detail: Option<CallFailed>,
}

impl Failure {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Failure {
        Failure { kind, message: tickets::clean(&message.into(), 300, false), retry_after_s: None, reason: None, detail: None }
    }
}

/// The sub-steps of a write-back step, as the script names them, and in
/// plain words.
pub const SUB_STEPS: &[(&str, &str)] = &[
    ("read-labels", "reading the issue's labels"),
    ("set-labels", "setting the issue's labels"),
    ("create-label", "creating the label"),
    ("create-comment", "posting a comment"),
    ("edit-comment", "editing sbxw's comment"),
    ("read-comments", "reading the issue's comments"),
    ("close-issue", "closing the issue"),
];

/// The tracker's own error sentences sbxw may show, GitHub's fixed ones
/// (and the gateway's refusal): the script's `SAID`. Anything else the
/// tracker says is never kept.
pub const SAID: &[&str] = &[
    "Resource not accessible by personal access token",
    "Resource not accessible by integration",
    "Must have admin rights to Repository",
    "Repository was archived so is read-only",
    "Issues are disabled for this repo",
    "Label does not exist",
    "Validation Failed",
    "Bad credentials",
    "Requires authentication",
    "API rate limit exceeded",
    "Not Found",
    "Forbidden",
    "Refused by the MCP gateway",
];

/// Which call of a write-back step failed, as fixed, safe facts only: the
/// sub-step and the sentence from closed lists, a tool's name, a status.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CallFailed {
    pub sub: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub said: String,
}

impl CallFailed {
    /// The script's `detail`, each fact kept only when it is one of the
    /// closed lists or of its shape; none without a known sub-step.
    pub fn parse(v: &Value) -> Option<CallFailed> {
        let sub = v.get("sub").and_then(Value::as_str).and_then(|s| SUB_STEPS.iter().find(|(k, _)| *k == s))?.0;
        let tool = v.get("tool").and_then(Value::as_str).filter(|t| (1..=60).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')).unwrap_or("");
        let status = v.get("status").and_then(Value::as_u64).filter(|s| (400..=599).contains(s)).map(|s| s as u16);
        let said = v.get("said").and_then(Value::as_str).and_then(|s| SAID.iter().find(|k| **k == s)).copied().unwrap_or("");
        Some(CallFailed { sub: sub.into(), tool: tool.into(), status, said: said.into() })
    }
    fn sub_words(&self) -> &'static str {
        SUB_STEPS.iter().find(|(k, _)| *k == self.sub).map(|(_, w)| *w).unwrap_or("a call")
    }
    /// The status and the sentence, `403 Resource not accessible by ...`.
    pub fn answer(&self) -> String {
        match (self.status, self.said.as_str()) {
            (Some(s), "") => s.to_string(),
            (Some(s), w) => format!("{s} {w}"),
            (None, w) => w.to_string(),
        }
    }
    /// For the log: `read-labels via issue_read: 403 Resource ...`.
    pub fn log(&self) -> String {
        let mut out = self.sub.clone();
        if !self.tool.is_empty() {
            out.push_str(&format!(" via {}", self.tool));
        }
        let a = self.answer();
        if !a.is_empty() {
            out.push_str(&format!(": {a}"));
        }
        out
    }
    /// In plain words: `reading the issue's labels (tool issue_read)
    /// answered HTTP 403, "Resource ..."`.
    pub fn words(&self) -> String {
        let mut out = self.sub_words().to_string();
        if !self.tool.is_empty() {
            out.push_str(&format!(" (tool {})", self.tool));
        }
        match (self.status, self.said.as_str()) {
            (Some(s), "") => out.push_str(&format!(" answered HTTP {s}")),
            (Some(s), w) => out.push_str(&format!(" answered HTTP {s}, \"{w}\"")),
            (None, "") => {}
            (None, w) => out.push_str(&format!(" answered \"{w}\"")),
        }
        out
    }
}

/// Why an issue's attachment is not a file of its ticket: a closed list,
/// from the script's `reason` or the daemon's own checks, said in plain
/// words by [`FetchWhy::line`]. Nothing of the script's message is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FetchWhy {
    /// Refused without signing in: a private repository, most likely.
    /// Written only before the second way (the API's signed links) existed:
    /// one kept from then is tried again once.
    Private,
    /// A private repository's file that is not a picture: the tracker gives
    /// no signed link for it.
    PrivateFile,
    /// The tracker's API refused to show the issue to the sync sandbox.
    NoAccess,
    /// The tracker's API showed the issue with no usable signed link for
    /// it (none, off the tracker's hosts, refused in turn, or a redirect).
    NoLink,
    /// The sync sandbox's network policy does not open the host.
    Blocked,
    /// Over [`MAX_ATTACHMENT`], or over what a ticket holds per file.
    TooLarge,
    /// The download redirected off the tracker's hosts.
    OffHosts,
    /// The tracker says the file is gone.
    Gone,
    /// The ticket's own checks refused it (an archive, a program).
    Refused,
    /// The ticket holds as many files, or bytes, as it may.
    Full,
    /// The tracker limits the requests.
    RateLimited,
    /// Could not be reached, took too long, or anything else.
    #[default]
    Failed,
}

/// How long a download that may work later waits before it is tried again.
pub const FETCH_RETRY_MS: u64 = 60 * 60 * 1000;
/// Downloads one sync of a source makes at most, over all its tickets.
pub const MAX_FETCHES: usize = 10;

impl FetchWhy {
    /// The script's `reason`, or `None` for anything not in the list.
    pub fn parse(s: &str) -> Option<FetchWhy> {
        Some(match s {
            "private" => FetchWhy::Private,
            "private_file" => FetchWhy::PrivateFile,
            "no_access" => FetchWhy::NoAccess,
            "no_link" => FetchWhy::NoLink,
            "blocked" => FetchWhy::Blocked,
            "too_large" => FetchWhy::TooLarge,
            "off_hosts" => FetchWhy::OffHosts,
            "gone" => FetchWhy::Gone,
            "rate_limited" => FetchWhy::RateLimited,
            "network" => FetchWhy::Failed,
            _ => return None,
        })
    }
    /// Of a failed run: its reason, else what its kind says.
    pub fn of(f: &Failure) -> FetchWhy {
        f.reason.unwrap_or(match f.kind {
            ErrorKind::RateLimit => FetchWhy::RateLimited,
            ErrorKind::NotFound => FetchWhy::Gone,
            _ => FetchWhy::Failed,
        })
    }
    /// Whether a later sync tries it again (after [`FETCH_RETRY_MS`]); the
    /// others wait for their link to change.
    pub fn retried(self) -> bool {
        matches!(self, FetchWhy::Blocked | FetchWhy::RateLimited | FetchWhy::Failed | FetchWhy::Full | FetchWhy::NoAccess)
    }
    /// A reason as a fetch of today answers it: `private` is never sent
    /// with an issue's key (the second way answers instead), so one is read
    /// as [`FetchWhy::NoLink`] and not tried again at every sync like a kept
    /// old one.
    pub fn fresh(self) -> FetchWhy {
        if self == FetchWhy::Private { FetchWhy::NoLink } else { self }
    }
    pub fn id(self) -> &'static str {
        match self {
            FetchWhy::Private => "private",
            FetchWhy::PrivateFile => "private_file",
            FetchWhy::NoAccess => "no_access",
            FetchWhy::NoLink => "no_link",
            FetchWhy::Blocked => "blocked",
            FetchWhy::TooLarge => "too_large",
            FetchWhy::OffHosts => "off_hosts",
            FetchWhy::Gone => "gone",
            FetchWhy::Refused => "refused",
            FetchWhy::Full => "full",
            FetchWhy::RateLimited => "rate_limited",
            FetchWhy::Failed => "failed",
        }
    }
    /// The reason in plain words, for the ticket.
    pub fn line(self, t: Tracker) -> String {
        let name = t.title();
        match self {
            FetchWhy::Private => format!("{name} refused it without signing in: the repository is likely private"),
            FetchWhy::PrivateFile => format!("{name} gives no download link for a private repository's file that is not a picture: open it on the issue"),
            FetchWhy::NoAccess => format!("{name}'s API did not show the issue to sbxw's sync sandbox, so its signed link could not be asked: sbxw tries again later"),
            FetchWhy::NoLink => format!("{name}'s API gave no download link for it"),
            FetchWhy::Blocked => "the sync sandbox's network policy does not open its host".into(),
            FetchWhy::TooLarge => format!("it is over {} MB", MAX_ATTACHMENT >> 20),
            FetchWhy::OffHosts => format!("its download leads off {name}'s own hosts"),
            FetchWhy::Gone => format!("{name} says it is gone"),
            FetchWhy::Refused => "a ticket does not take this kind of file (an archive or a program)".into(),
            FetchWhy::Full => "the ticket holds as many files as it may".into(),
            FetchWhy::RateLimited => format!("{name} limits the requests: sbxw tries again later"),
            FetchWhy::Failed => format!("{name} could not be reached: sbxw tries again later"),
        }
    }
}

/// A link as sbxw stores it: no query and no fragment (a signed link's
/// token never kept), bounded.
pub fn link_key(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    tickets::clean(&url[..end], MAX_URL, false)
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.id(), self.message)
    }
}

/// The script's answer from its whole stdout: the last line that starts with
/// [`ANSWER`]. `{ok: true, ...}` is the answer; `{ok: false, error}` a failure.
pub fn parse_answer(stdout: &str) -> Result<Value, Failure> {
    let line = stdout.lines().rev().find_map(|l| l.trim_end().strip_prefix(ANSWER));
    let Some(line) = line else { return Err(Failure::new(ErrorKind::BadAnswer, "no answer line")) };
    let v: Value = serde_json::from_str(line).map_err(|_| Failure::new(ErrorKind::BadAnswer, "the answer line is not JSON"))?;
    match v.get("ok").and_then(Value::as_bool) {
        Some(true) => Ok(v),
        Some(false) => {
            let e = v.get("error").cloned().unwrap_or(Value::Null);
            let kind = ErrorKind::parse(e.get("kind").and_then(Value::as_str).unwrap_or(""));
            let mut f = Failure::new(kind, e.get("message").and_then(Value::as_str).unwrap_or(""));
            f.retry_after_s = e.get("retry_after_s").and_then(Value::as_u64).map(|s| s.min(24 * 3600));
            f.reason = e.get("reason").and_then(Value::as_str).and_then(FetchWhy::parse);
            f.detail = e.get("detail").and_then(CallFailed::parse);
            Err(f)
        }
        None => Err(Failure::new(ErrorKind::BadAnswer, "the answer has no ok")),
    }
}

// ── Requests ──────────────────────────────────────────────────────────────

pub fn probe(t: Tracker) -> Value {
    json!({ "op": "probe", "tracker": t })
}
pub fn list(s: &Source, page: Value) -> Value {
    json!({ "op": "list", "tracker": s.tracker, "repo": s.repo, "label": s.label, "page": page })
}
pub fn comment(t: Tracker, key: &str, comment_id: Option<&str>, body: &str) -> Value {
    json!({ "op": "comment", "tracker": t, "key": key, "comment_id": comment_id, "body": body })
}
/// A new comment, never an edit of sbxw's own: a text the person publishes.
pub fn post(t: Tracker, key: &str, body: &str) -> Value {
    json!({ "op": "post", "tracker": t, "key": key, "body": body })
}
/// The issue's comments made at or after `since_ms`.
pub fn comments(t: Tracker, key: &str, since_ms: u64) -> Value {
    json!({ "op": "comments", "tracker": t, "key": key, "since": iso(since_ms) })
}
pub fn label(t: Tracker, key: &str, add: &str) -> Value {
    json!({ "op": "label", "tracker": t, "key": key, "add": add, "remove_prefix": LABEL_PREFIX })
}
pub fn close(t: Tracker, key: &str) -> Value {
    json!({ "op": "close", "tracker": t, "key": key })
}
/// One issue's links to download, in one request (at most [`MAX_FETCHES`]):
/// the key lets the script ask the tracker's API once for a private
/// repository's signed links.
pub fn fetch(t: Tracker, key: &str, urls: &[&str]) -> Value {
    json!({ "op": "fetch", "tracker": t, "key": key, "urls": urls, "max_bytes": MAX_ATTACHMENT })
}

/// A file the script fetched: where it wrote it in the sync sandbox, and the
/// name it made from the download's path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    pub path: String,
    pub name: Option<String>,
}

/// A fetch answer's entries, one per link asked, in order; a missing or
/// malformed entry is [`FetchWhy::Failed`]; a reason is [`FetchWhy::fresh`].
pub fn fetch_results(v: &Value, asked: usize) -> Vec<Result<Fetched, FetchWhy>> {
    let files = v.get("files").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    (0..asked)
        .map(|i| {
            let Some(e) = files.get(i) else { return Err(FetchWhy::Failed) };
            if let Some(err) = e.get("error") {
                let kind = ErrorKind::parse(err.get("kind").and_then(Value::as_str).unwrap_or(""));
                let mut f = Failure::new(kind, "");
                f.reason = err.get("reason").and_then(Value::as_str).and_then(FetchWhy::parse);
                return Err(FetchWhy::of(&f).fresh());
            }
            let path = e.get("path").and_then(Value::as_str).ok_or(FetchWhy::Failed)?;
            Ok(Fetched { path: path.to_string(), name: e.get("name").and_then(Value::as_str).map(str::to_string) })
        })
        .collect()
}

/// Unix milliseconds as `2026-11-27T10:00:00Z` (Hinnant's `civil_from_days`).
pub fn iso(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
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

/// Where the script writes a fetched file: a path under it, checked before
/// it is read out or removed.
pub const FETCH_DIR: &str = "/tmp/sbxw-tracker/";

/// A comment id as the script gives it (a number or a string), checked.
pub fn comment_id(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=' | ':'))).then_some(s)
}

pub fn fetch_path_ok(p: &str) -> bool {
    p.starts_with(FETCH_DIR) && p.len() < 300 && !p.contains("..") && p[FETCH_DIR.len()..].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
}

// ── Issues, as data ───────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Upstream {
    #[default]
    Open,
    Closed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attachment {
    pub name: String,
    pub url: String,
}

/// One issue as the script lists it, cleaned by [`Issue::cleaned`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Issue {
    pub key: String,
    pub number: u64,
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    pub state: Upstream,
    pub url: String,
    pub updated_at: String,
    pub attachments: Vec<Attachment>,
}

impl Issue {
    /// The issue as sbxw keeps it, or `None` when it is not one of `s`'s
    /// (its key must be the source's repository and its number). Texts are
    /// cleaned and clipped by the ticket limits; links are the tracker's or
    /// dropped.
    pub fn cleaned(v: &Value, s: &Source) -> Option<Issue> {
        let raw: Issue = serde_json::from_value(v.clone()).ok()?;
        if raw.number == 0 || raw.key != s.tracker.key(&s.repo, raw.number) {
            return None;
        }
        let title = tickets::clean(&raw.title, tickets::MAX_TITLE, false);
        let mut labels: Vec<String> = raw.labels.iter().map(|l| tickets::clean(l, MAX_LABEL, false)).filter(|l| !l.is_empty()).collect();
        labels.dedup();
        labels.truncate(MAX_LABELS);
        let attachments = raw
            .attachments
            .iter()
            .filter(|a| s.tracker.url_ok(&a.url))
            .take(MAX_ATTACHMENTS)
            .map(|a| Attachment { name: tickets::shown_name(&a.name), url: a.url.clone() })
            .collect();
        Some(Issue {
            key: raw.key,
            number: raw.number,
            title: if title.is_empty() { format!("Issue #{}", raw.number) } else { title },
            body: tickets::clean(&raw.body, tickets::MAX_DESCRIPTION, true),
            labels,
            state: raw.state,
            url: if s.tracker.url_ok(&raw.url) { raw.url } else { String::new() },
            updated_at: tickets::clean(&raw.updated_at, 40, false),
            attachments,
        })
    }

    pub fn has_label(&self, l: &str) -> bool {
        self.labels.iter().any(|x| x.eq_ignore_ascii_case(l))
    }
}

/// One comment of an issue, as sbxw keeps it: data from the tracker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IssueComment {
    pub id: String,
    pub author: String,
    /// When it was made, as the tracker said it.
    pub at: String,
    pub text: String,
}

impl IssueComment {
    /// A comment as the script lists it, cleaned and bounded; `None` when it
    /// has no id or no text.
    pub fn cleaned(v: &Value) -> Option<IssueComment> {
        let id = comment_id(v.get("id")?)?;
        // A login as trackers make them; anything else is "someone".
        let author = v.get("author").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let author = if author.len() <= MAX_AUTHOR && author.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '[' | ']')) { author } else { String::new() };
        let at = tickets::clean(v.get("created_at").and_then(Value::as_str).unwrap_or(""), 40, false);
        let text = tickets::clean(v.get("body").and_then(Value::as_str).unwrap_or(""), MAX_COMMENT, true);
        (!text.is_empty()).then(|| IssueComment { id, author: if author.is_empty() { "someone".into() } else { author }, at, text })
    }

    /// sbxw's own: its fixed comment, or a text the person published.
    pub fn is_own(&self) -> bool {
        self.text.trim_start().starts_with(OWN_PREFIX)
    }
}

/// The comments of a `comments` answer that are someone's answer: cleaned,
/// not sbxw's own, not `skip` (the question's own id), in the order given.
pub fn answers(v: &Value, skip: Option<&str>) -> Vec<IssueComment> {
    v.get("comments")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(IssueComment::cleaned).filter(|c| !c.is_own() && Some(c.id.as_str()) != skip).collect())
        .unwrap_or_default()
}

/// What the person publishes on an issue: `head` as its first line, then
/// their text (a copy of the head they left at its start is not doubled),
/// cleaned and bounded. Refused when nothing is left to say.
pub fn published(head: &str, text: &str) -> Result<String, String> {
    let t = tickets::clean(text, MAX_PUBLISH, true);
    let t = t.strip_prefix(head).unwrap_or(&t).trim();
    if t.is_empty() {
        return Err("nothing to publish: write the text first".into());
    }
    let body = format!("{head}\n\n{t}");
    Ok(tickets::clean(&body, MAX_PUBLISH, true))
}

/// What the lead's round answers when the person published it on the
/// issue: fixed words, from the issue's key and the ticket's number only.
pub fn published_answer(key: &str, n: u32) -> String {
    let t = tickets::num(n);
    format!(
        "[sbxw] The person did not answer this round here: they published your questions as a comment on issue {key}. \
         Ticket {t} is back in Backlog, waiting for clarification there: leave {t} out of the plan. \
         The person moves it to Planned again once it is answered; ticket_read then shows your questions and the comments received."
    )
}

/// The first line of the lead's question for sandbox `sandbox`.
pub fn question_head(sandbox: &str) -> String {
    QUESTION_HEAD.replace("{sandbox}", &tickets::clean(sandbox, 80, false))
}

// ── Write-backs ───────────────────────────────────────────────────────────

/// The state label for a column; Backlog has none (nothing to say yet),
/// but for a ticket waiting on a question asked on its issue (see
/// [`state_label_of`]).
pub fn state_label(c: Column) -> Option<&'static str> {
    state_label_of(c, &[])
}

/// [`state_label`] with the card's marks: Backlog's two clarification states.
pub fn state_label_of(c: Column, marks: &[Mark]) -> Option<&'static str> {
    match c {
        Column::Backlog if marks.contains(&Mark::NeedsClarification) => Some(LABEL_CLARIFY),
        Column::Backlog if marks.contains(&Mark::WaitingForPlan) => Some(LABEL_WAITING),
        Column::Backlog => None,
        Column::Planned => Some("sbxw:planned"),
        Column::Progress => Some("sbxw:in-progress"),
        Column::Test => Some("sbxw:in-test"),
        Column::Ready => Some("sbxw:ready"),
        Column::Merged => Some("sbxw:merged"),
    }
}

/// A branch name as written back: `sbxw/<thread>` when the thread's name is
/// one sbxw makes (lower-case letters, digits, dashes), else nothing.
fn branch(thread: Option<&str>) -> Option<String> {
    let t = thread?;
    (!t.is_empty() && t.len() <= 64 && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')).then(|| format!("sbxw/{t}"))
}

/// A commit as written back: its first 9 hex digits, or nothing.
fn short(commit: Option<&str>) -> Option<String> {
    let c = commit?;
    (c.len() >= 7 && c.chars().all(|x| x.is_ascii_hexdigit())).then(|| c[..c.len().min(9)].to_ascii_lowercase())
}

/// The one comment sbxw keeps on an issue, for a column. Fixed English,
/// from the column, the marks, a branch name and a commit only.
pub fn comment_text(c: Column, marks: &[Mark], thread: Option<&str>, commit: Option<&str>) -> Option<String> {
    let on = branch(thread).map(|b| format!(" on branch {b}")).unwrap_or_default();
    let text = match c {
        Column::Backlog if marks.contains(&Mark::NeedsClarification) => "waiting for clarification on this issue".to_string(),
        Column::Backlog if marks.contains(&Mark::WaitingForPlan) => "answered on the issue, waiting for a plan".to_string(),
        Column::Backlog => return None,
        Column::Planned => "planned in sbxw".to_string(),
        Column::Progress if marks.contains(&Mark::Blocked) => format!("in progress{on}, waiting for an answer"),
        Column::Progress if marks.contains(&Mark::Failed) => format!("in progress{on}, the work stopped on an error"),
        Column::Progress => format!("in progress{on}"),
        Column::Test => format!("in test{on}"),
        Column::Ready => format!("ready to merge{on}"),
        Column::Merged if marks.contains(&Mark::Dismissed) => "closed in sbxw, not merged".to_string(),
        Column::Merged if marks.contains(&Mark::BranchGone) => format!("done{on}, the branch no longer exists"),
        Column::Merged if marks.contains(&Mark::MergedOutside) => format!("merged outside sbxw{on}"),
        Column::Merged => match short(commit) {
            Some(s) => format!("merged in {s}"),
            None => "merged".to_string(),
        },
    };
    Some(format!("{COMMENT_PREFIX} {text}"))
}

/// Whether a column change closes the issue, with auto-close on: a real
/// merge, by sbxw or outside it; never a dismissed plan nor a gone branch.
pub fn closes(c: Column, marks: &[Mark]) -> bool {
    c == Column::Merged && !marks.iter().any(|m| matches!(m, Mark::Dismissed | Mark::BranchGone))
}

/// What a write-back does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WriteKind {
    /// A column change: sbxw's own comment edited (or made), its label set.
    #[default]
    State,
    /// The lead's question the person published: a new comment.
    Question,
    /// The summary the person published: a new comment.
    Summary,
}

/// One write-back waiting: what to set on one issue.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WriteBack {
    pub n: u32,
    pub key: String,
    pub kind: WriteKind,
    /// For a question: the relay request it answered (its round's name).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ref_id: String,
    pub column: Column,
    pub label: String,
    pub comment: String,
    pub close: bool,
    pub queued_ms: u64,
    pub attempts: u32,
    /// Not tried before this.
    pub next_ms: u64,
    pub error: Option<ErrorKind>,
    /// The steps already done (`comment`, `label`, `close`, `post`), so a
    /// retry does not do them twice.
    pub done: Vec<String>,
    /// The step the last failure stopped at.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error_step: String,
    /// Which call of that step failed, when the script said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_detail: Option<CallFailed>,
    /// The clarification mark written with a Backlog column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
}

/// The wait before the next try after `attempts` failures: 30 s doubling to
/// 30 min.
pub fn backoff_ms(attempts: u32) -> u64 {
    (30_000u64 << attempts.min(6)).min(30 * 60 * 1000)
}

/// A write-back step as people read it: what sbxw could not do.
fn step_words(step: &str) -> &'static str {
    match step {
        "comment" => "comment on an issue",
        "label" => "set an issue's labels",
        "close" => "close an issue",
        "post" => "post a comment on an issue",
        _ => "write to an issue",
    }
}

/// A write-back step as the source's line names it.
fn step_doing(step: &str) -> &'static str {
    match step {
        "comment" => "commenting",
        "label" => "setting the labels",
        "close" => "closing",
        "post" => "posting a comment",
        _ => "writing",
    }
}

/// A failure kind in two or three words, for the source's line.
fn kind_words(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Refused => "refused",
        ErrorKind::NoWriteTool => "no tool for it",
        ErrorKind::Auth => "sign-in refused",
        ErrorKind::MissingServer => "no MCP server",
        ErrorKind::RateLimit => "rate limited",
        ErrorKind::NotFound => "not found",
        ErrorKind::Network => "no answer",
        ErrorKind::Unsupported => "arguments refused",
        ErrorKind::Timeout => "timed out",
        ErrorKind::BadAnswer => "unreadable answer",
        ErrorKind::Sandbox => "sync sandbox down",
    }
}

/// What to do about a refused write, from GitHub's sentence when it is a
/// known one.
fn refused_advice(t: Tracker, d: Option<&CallFailed>) -> String {
    let name = t.title();
    let s = t.mcp_server();
    match d.map(|d| d.said.as_str()) {
        Some("Resource not accessible by personal access token") => format!(
            "The token the {name} MCP server uses lacks a permission for this call: on {name}, open the token's settings, check that its Repository access includes this repository and that its Repository permissions give Issues: Read and write, then press Refresh (the token is the secret of server '{s}' in Setup, MCP)."
        ),
        Some("Must have admin rights to Repository") => format!("Making a label needs admin rights on the repository: create the sbxw: label by hand on {name}, then press Refresh."),
        Some("Refused by the MCP gateway") => "sbx's MCP gateway refused the call: check its policy for the tool, then press Refresh.".into(),
        _ => ErrorKind::Refused.hint(t, None),
    }
}

/// A failed write in plain words, fixed text from the step, the kind and
/// the call that failed (its fixed facts only, never the tracker's other
/// words), with what to do.
pub fn write_line(t: Tracker, step: &str, kind: ErrorKind, d: Option<&CallFailed>) -> String {
    let name = t.title();
    let s = t.mcp_server();
    let at = d.map(|d| format!(" ({})", d.words())).unwrap_or_default();
    let what = step_words(step);
    match kind {
        ErrorKind::Refused => format!("sbxw could not {what}{at}: {}", refused_advice(t, d)),
        ErrorKind::NoWriteTool => format!(
            "The {name} MCP server offers no tool to {what}: its issues toolset may be read-only. Turn its issues write tools on in Setup, MCP (server '{s}'), then press Refresh."
        ),
        _ => format!("sbxw could not {what}{at}: {}", kind.hint(t, None)),
    }
}

/// A failed write on the source's line, short: the step, the ticket, the
/// reason. `setting the labels on the issue of T-15 failed: refused, 403
/// Resource not accessible by personal access token`.
pub fn write_short(step: &str, n: u32, kind: ErrorKind, d: Option<&CallFailed>) -> String {
    let mut why = kind_words(kind).to_string();
    if let Some(a) = d.map(CallFailed::answer).filter(|a| !a.is_empty()) {
        why.push_str(&format!(", {a}"));
    }
    format!("{} on the issue of {} failed: {why}", step_doing(step), tickets::num(n))
}

/// The line of a ticket whose comment on its issue cannot be edited.
/// `posted`: the second comment, at the merge, is on the issue.
pub fn comment_kept_line(t: Tracker, posted: bool) -> String {
    let merged = match (NEW_COMMENT_AT_MERGE, posted) {
        (_, true) => " A second comment was posted when the ticket was merged.",
        (true, false) => " A second comment is posted when the ticket is merged.",
        (false, false) => "",
    };
    format!("The {} MCP server cannot edit a comment: sbxw's comment on the issue stays as first written, and its sbxw: label shows the current state.{merged}", t.title())
}

/// The write that failed first in a queue, as the source's status shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WriteStatus {
    pub n: u32,
    pub step: String,
    pub kind: ErrorKind,
    pub detail: Option<CallFailed>,
    pub line: String,
    /// The source line's words: the step, the ticket, the reason.
    pub short: String,
    /// When it is tried again (by itself; Refresh tries at once).
    pub retry_at_ms: u64,
    /// Write-backs failing now.
    pub failing: usize,
}

/// One sandbox's sync: `state/tickets/<sandbox>/tracker.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sync {
    pub source: Option<Source>,
    pub status: Status,
    pub last_poll_ms: u64,
    pub queue: Vec<WriteBack>,
    /// sbxw's comment on each issue (key to id), kept here too so a ticket
    /// deleted meanwhile does not make a second comment.
    pub comments: std::collections::BTreeMap<String, String>,
}

impl Sync {
    /// Queues a write-back. A column change replaces the column changes of
    /// its issue still queued (the label and the comment say the current
    /// column only); a text the person published is never replaced, and
    /// keeps its place among its issue's write-backs. A full queue drops
    /// the oldest column change of a ticket that has a newer one queued,
    /// never a ticket's last, and never a text the person published.
    pub fn push(&mut self, w: WriteBack) {
        if w.kind == WriteKind::State {
            self.queue.retain(|x| !(x.kind == WriteKind::State && x.key == w.key));
        }
        self.queue.push(w);
        while self.queue.len() > MAX_QUEUE {
            let Some(i) = (0..self.queue.len()).find(|&i| self.queue[i].kind == WriteKind::State && self.queue[i + 1..].iter().any(|x| x.n == self.queue[i].n && x.kind == WriteKind::State)) else { break };
            self.queue.remove(i);
        }
    }

    /// A queue read from disk, as an older daemon left it: each issue's
    /// column changes collapsed into its latest, at that one's place; the
    /// texts the person published kept, in order. Returns how many went.
    pub fn collapse(&mut self) -> usize {
        let before = self.queue.len();
        let mut seen = std::collections::HashSet::new();
        let mut keep = vec![true; before];
        for (i, w) in self.queue.iter().enumerate().rev() {
            if w.kind == WriteKind::State && !seen.insert(w.key.clone()) {
                keep[i] = false;
            }
        }
        let mut k = keep.into_iter();
        self.queue.retain(|_| k.next().unwrap_or(true));
        before - self.queue.len()
    }

    /// Whether write-back `i` may be sent now: due, and none of its issue's
    /// earlier write-backs still queued (the order of one issue is kept; a
    /// failing issue does not hold the others).
    pub fn sendable(&self, i: usize, now: u64) -> bool {
        let w = &self.queue[i];
        w.next_ms <= now && !self.queue[..i].iter().any(|x| x.key == w.key)
    }

    /// The first failing write-back, as the source's status shows it.
    pub fn write_status(&self, t: Tracker) -> Option<WriteStatus> {
        let failing = self.queue.iter().filter(|w| w.error.is_some()).count();
        let w = self.queue.iter().find(|w| w.error.is_some())?;
        let kind = w.error?;
        let d = w.error_detail.as_ref();
        Some(WriteStatus {
            n: w.n,
            step: w.error_step.clone(),
            kind,
            detail: w.error_detail.clone(),
            line: write_line(t, &w.error_step, kind, d),
            short: write_short(&w.error_step, w.n, kind, d),
            retry_at_ms: w.next_ms,
            failing,
        })
    }
}

#[cfg(test)]
mod tests;
