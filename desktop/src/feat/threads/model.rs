//! What the threads feature reads out of the daemon's answers: the sessions
//! of a sandbox and where each stands, a plan's draft, the session ceiling
//! said in plain words, a merge's rows. Pure functions over JSON, so the
//! screens, the extras and the core's dialogs say the same thing.

use serde_json::{json, Value as J};

/// The daemon's rule for a thread name (`THREAD_NAME` in panes.js):
/// lower-case letters, digits and inner hyphens, 1 to 40 characters.
pub fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
}

/// The longest thread name.
pub const NAME_MAX: usize = 40;

/// A lower-case letter folded to ASCII, for the letters with a diacritic or a
/// stroke of Latin-1 and Latin Extended-A. The web client folds the same way
/// (`normalizeName` in util.js: Unicode decomposition plus a short table); both
/// are tested on `tests/js/name-cases.json`. A letter not listed here (Greek,
/// Cyrillic, CJK...) is treated as any other character: a hyphen.
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ţ' | 'ť' | 'ŧ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        _ => return None,
    })
}

/// A name as the dialogs make it from what was typed or pasted. `typing`
/// false: the whole rule. Lower case, accents folded, every run of other
/// characters one hyphen, hyphen runs one, no leading hyphen, cut to 40, no
/// trailing hyphen. `typing` true: the same, but a trailing hyphen stands (the
/// next letter is on its way). Empty stays empty. The web client has the same
/// rule (`normalizeName` in util.js); the daemon's own check stays the last word.
pub fn clean_name(raw: &str, typing: bool) -> String {
    let mut out = String::new();
    for c in raw.chars().flat_map(char::to_lowercase) {
        // Combining marks (an accent typed as a separate character) vanish.
        if ('\u{300}'..='\u{36f}').contains(&c) {
            continue;
        }
        let folded;
        let piece: &str = if c.is_ascii_lowercase() || c.is_ascii_digit() {
            folded = c.to_string();
            &folded
        } else {
            fold(c).unwrap_or("-")
        };
        for p in piece.chars() {
            if p == '-' && (out.is_empty() || out.ends_with('-')) {
                continue;
            }
            out.push(p);
        }
    }
    out.truncate(NAME_MAX);
    if !typing {
        out.truncate(out.trim_end_matches('-').len());
    }
    out
}

/// The whole rule, for a name about to be used.
pub fn normalize_name(raw: &str) -> String {
    clean_name(raw, false)
}

/// One session of a sandbox, as the sidebar, the panel and the pane bars
/// show it.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// `None`: the main session.
    pub thread: Option<String>,
    /// `same` (main checkout), `own` (its worktree), `team` (a shared plan's).
    pub kind: String,
    /// Its session runs (the daemon's `open`, or a hook report).
    pub running: bool,
    /// `starting`, `working`, `wants`, `done`, `failed`, `idle`, `stopped`.
    pub state: &'static str,
    /// Its plan's report, when a plan holds it.
    pub summary: String,
    pub repo: Option<String>,
    pub model: Option<String>,
    /// The reasoning effort its plan gave it (`claude --effort`).
    pub effort: Option<String>,
}

impl Session {
    pub fn label(&self) -> String {
        match &self.thread {
            None => "main".into(),
            Some(t) if self.kind == "same" => t.clone(),
            Some(t) => t.clone(),
        }
    }
    /// The word said beside it (nothing when plainly idle).
    pub fn word(&self) -> &'static str {
        match self.state {
            "starting" => "starting",
            "working" => "working",
            "wants" => "wants you",
            "done" => "done",
            "failed" => "failed",
            "stopped" => "stopped",
            _ => "",
        }
    }
    pub fn tone(&self) -> &'static str {
        match self.state {
            "working" | "starting" => "green",
            "wants" => "amber",
            "failed" => "red",
            "done" => "blue",
            _ => "muted",
        }
    }
    pub fn to_json(&self) -> J {
        json!({
            "thread": self.thread, "kind": self.kind, "running": self.running, "state": self.state,
            "word": self.word(), "tone": self.tone(), "label": self.label(), "summary": self.summary,
            "repo": self.repo, "model": self.model, "effort": self.effort,
        })
    }
}

/// The thread a session report belongs to: the name sbxw gave it, else the
/// worktree its cwd is in (main.js, `threadOfSession`).
pub fn thread_of(info: &J) -> Option<String> {
    if let Some(t) = info["thread"].as_str().filter(|t| !t.is_empty()) {
        return Some(t.to_string());
    }
    let cwd = info["cwd"].as_str()?;
    let rest = cwd.split("/.sbxw-worktrees/").nth(1)?;
    let name = rest.split('/').next()?;
    (!name.is_empty() && !name.starts_with("team-")).then(|| name.to_string())
}

/// The latest hook report of that session (`GET /api/sessions`).
fn live_state(data: &J, sandbox: &str, thread: Option<&str>) -> Option<String> {
    data["sessions"]
        .as_array()?
        .iter()
        .filter(|i| i["sandbox"] == sandbox && thread_of(i).as_deref() == thread && i["state"] != "exited")
        .max_by_key(|i| i["ts"].as_u64().unwrap_or(0))
        .and_then(|i| i["state"].as_str().map(str::to_string))
}

/// The latest approved plan of `sandbox` that holds `thread`: its row.
pub fn plan_thread<'a>(data: &'a J, sandbox: &str, thread: &str) -> Option<&'a J> {
    data["plans"]
        .as_array()?
        .iter()
        .filter(|p| p["sandbox"] == sandbox && p["state"] == "approved")
        .filter_map(|p| p["threads"].as_array()?.iter().find(|t| t["name"] == thread).map(|t| (p["created_ms"].as_u64().unwrap_or(0), t)))
        .max_by_key(|(c, _)| *c)
        .map(|(_, t)| t)
}

fn running_sandbox(data: &J, sandbox: &str) -> bool {
    data["sandboxes"].as_array().is_some_and(|a| a.iter().any(|s| s["name"] == sandbox && s["status"] == "running"))
}

/// Every session of `sandbox`: the main one first, then the sessions in the
/// main checkout, then the threads on worktrees, each kind by name (the web
/// UI's `sandboxSessions`).
pub fn sessions(data: &J, sandbox: &str) -> Vec<Session> {
    let view = &data["threads"][sandbox];
    let mut names: Vec<(String, J)> = view["threads"].as_array().map(|a| a.iter().filter_map(|t| Some((t["name"].as_str()?.to_string(), t.clone()))).collect()).unwrap_or_default();
    // A thread whose hooks reported, not listed yet (the list is read 300 ms later).
    for i in data["sessions"].as_array().into_iter().flatten().filter(|i| i["sandbox"] == sandbox && i["state"] != "exited") {
        if let Some(t) = thread_of(i) {
            if !names.iter().any(|(n, _)| *n == t) {
                names.push((t, json!({ "open": true })));
            }
        }
    }
    let up = running_sandbox(data, sandbox);
    let mut out = vec![];
    let main_state = if !up {
        "stopped"
    } else {
        match live_state(data, sandbox, None).as_deref() {
            Some("working") => "working",
            Some("attention") => "wants",
            _ => "idle",
        }
    };
    out.push(Session { thread: None, kind: "same".into(), running: up, state: main_state, summary: String::new(), repo: None, model: None, effort: None });
    let mut rest: Vec<Session> = names
        .into_iter()
        .map(|(name, t)| {
            let live = live_state(data, sandbox, Some(&name));
            let running = up && (t["open"] == true || live.is_some());
            let plan = plan_thread(data, sandbox, &name);
            let state = if !running {
                match plan.and_then(|p| p["state"].as_str()) {
                    Some("done") => "done",
                    Some("failed") => "failed",
                    _ => "stopped",
                }
            } else {
                match (plan.and_then(|p| p["state"].as_str()), live.as_deref()) {
                    (_, Some("attention")) => "wants",
                    (Some("blocked"), _) => "wants",
                    (Some("starting"), _) => "starting",
                    (Some("done"), _) => "done",
                    (Some("failed"), _) => "failed",
                    (_, Some("working")) | (Some("working"), _) => "working",
                    _ => "idle",
                }
            };
            Session {
                kind: t["worktree"].as_str().unwrap_or("own").to_string(),
                running,
                state,
                summary: plan.and_then(|p| p["summary"].as_str()).unwrap_or("").to_string(),
                repo: t["repo"].as_str().map(str::to_string),
                model: t["model"].as_str().map(str::to_string),
                effort: t["effort"].as_str().map(str::to_string),
                thread: Some(name),
            }
        })
        .collect();
    rest.sort_by(|a, b| (a.kind != "same", &a.thread).cmp(&(b.kind != "same", &b.thread)));
    out.extend(rest);
    out
}

/// Where the main session of `sandbox` stands as lead, as the daemon says:
/// `leading` (it took the role), `waiting` (the agent is busy: lead mode
/// starts once it is idle), `activating` (`/lead` typed, the session has not
/// confirmed yet) or `off`. From `GET /api/lead-states` (`data.lead_states`:
/// `{ "<sandbox>": { state, since_ms, reason } }`, a sandbox absent is off);
/// before it is read (or from a daemon without the route), `GET /api/leads`
/// (`data.leads`, the sandboxes that really lead).
pub fn lead_state(data: &J, sandbox: &str) -> &'static str {
    if let Some(states) = data["lead_states"].as_object() {
        return match states.get(sandbox).and_then(|s| s["state"].as_str()) {
            Some("leading") => "leading",
            Some("waiting") => "waiting",
            Some("activating") => "activating",
            _ => "off",
        };
    }
    if data["leads"].as_array().is_some_and(|l| l.iter().any(|n| n == sandbox)) {
        "leading"
    } else {
        "off"
    }
}

/// The main sessions of a lead state (`/api/lead-states`, one sandbox's)
/// that are not the lead's and have no terminal: old copies of its
/// conversation, the ones the person can end.
pub fn copies_of(state: &J) -> Vec<J> {
    if !matches!(state["state"].as_str(), Some("waiting" | "activating" | "leading")) {
        return vec![];
    }
    state["others"].as_array().into_iter().flatten().filter(|o| o["terminal"] != true && o["proc"].as_str().is_some_and(|p| !p.is_empty())).cloned().collect()
}

/// [`copies_of`] `sandbox`'s state in `data.lead_states`.
pub fn old_copies(data: &J, sandbox: &str) -> Vec<J> {
    copies_of(&data["lead_states"][sandbox])
}

/// The main session of `sandbox` really leads: "Team on" in the pane bar,
/// the Threads panel and the Leads only filter (`App::leaders`). A plan
/// under way is not enough ([`team_state`] calls that "unled").
pub fn leading(data: &J, sandbox: &str) -> bool {
    lead_state(data, sandbox) == "leading"
}

/// A plan of `sandbox` waits for the person, or has a thread still at work.
pub fn plan_under_way(data: &J, sandbox: &str) -> bool {
    data["plans"].as_array().into_iter().flatten().any(|p| {
        p["sandbox"] == sandbox
            && p["closed"] != true
            && (p["state"] == "pending" || p["state"] == "changes_asked" || (p["state"] == "approved" && p["threads"].as_array().is_some_and(|t| t.iter().any(|t| t["state"] != "done" && t["state"] != "failed"))))
    })
}

/// What the team controls draw for `sandbox`: [`lead_state`], or `unled`
/// when it is off while a plan is under way (the plan has no lead: "Resume
/// lead" gives it one).
pub fn team_state(data: &J, sandbox: &str) -> &'static str {
    match lead_state(data, sandbox) {
        "off" if plan_under_way(data, sandbox) => "unled",
        s => s,
    }
}

pub fn plan<'a>(data: &'a J, id: &str) -> Option<&'a J> {
    data["plans"].as_array()?.iter().find(|p| p["id"] == id)
}

/// The plan of `sandbox` waiting for the person.
pub fn pending_plan<'a>(data: &'a J, sandbox: &str) -> Option<&'a J> {
    data["plans"].as_array()?.iter().filter(|p| p["sandbox"] == sandbox && p["state"] == "pending" && p["closed"] != true).max_by_key(|p| p["created_ms"].as_u64().unwrap_or(0))
}

/// The plan of `sandbox` whose merge waits, runs, or failed (and can be retried);
/// a CI merge waits for the click once Merged to CI (`merged_ci`). A batch's
/// member never: its merge is the batch's one Merge ([`batch_of`]).
pub fn merge_plan<'a>(data: &'a J, sandbox: &str) -> Option<&'a J> {
    data["plans"]
        .as_array()?
        .iter()
        .filter(|p| p["sandbox"] == sandbox && p["closed"] != true && batch_of(p).is_none() && ["proposed", "merging", "failed", "merged_ci"].contains(&p["merge"]["state"].as_str().unwrap_or("")))
        .max_by_key(|p| p["created_ms"].as_u64().unwrap_or(0))
}

// ---------------------------------------------------------------------------
// The draft of a plan under review

/// A pending plan's draft as the review starts: its threads as proposed,
/// each with the index it had (`from`), and its variant.
pub fn draft_of(plan: &J) -> J {
    let threads: Vec<J> = plan["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, t)| {
            let mut d = json!({ "name": t["name"], "goal": t["goal"], "scope": t["scope"].as_str().unwrap_or(""), "from": i });
            if let Some(r) = t["repo"].as_str() {
                d["repo"] = json!(r);
            }
            if let Some(m) = t["model"].as_str() {
                d["model"] = json!(m);
            }
            if let Some(e) = t["effort"].as_str() {
                d["effort"] = json!(e);
            }
            d
        })
        .collect();
    json!({ "threads": threads, "variant": plan["variant"].as_str().unwrap_or("split") })
}

/// What the approval sends: `{threads, variant}`, `repo`, `model` and `effort` only
/// where the thread has one (as plans.js `rowThread`), and `clear_tests`
/// when the person approves without the proposed test command.
pub fn approve_body(draft: &J) -> J {
    let threads: Vec<J> = draft["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let mut o = json!({ "name": t["name"].as_str().unwrap_or("").trim(), "goal": t["goal"].as_str().unwrap_or("").trim(), "scope": t["scope"].as_str().unwrap_or("").trim() });
            if let Some(r) = t["repo"].as_str() {
                o["repo"] = json!(r);
            }
            if let Some(m) = t["model"].as_str().filter(|m| !m.is_empty()) {
                o["model"] = json!(m);
            }
            if let Some(e) = t["effort"].as_str().filter(|e| !e.is_empty()) {
                o["effort"] = json!(e);
            }
            o
        })
        .collect();
    let mut body = json!({ "threads": threads, "variant": draft["variant"].as_str().unwrap_or("split") });
    // The proposed test command is never sent: only that the person cleared it.
    if draft["no_tests"] == true {
        body["clear_tests"] = json!(true);
    }
    body
}

/// The approval dialog's line on the test command the lead proposed: what
/// approving does with it. `None` when none was proposed.
pub fn tests_line(plan: &J, draft: &J) -> Option<String> {
    let t = &plan["proposed_tests"];
    let cmd = t["command"].as_str().filter(|c| !c.is_empty())?;
    let limit = t["timeout_minutes"].as_u64().unwrap_or(60);
    Some(if draft["no_tests"] == true {
        format!("Tests: none. You approve without the proposed command `{cmd}`, so this plan has no test queue.")
    } else {
        format!("Tests: `{cmd}` (time limit {limit} min), approved with the plan; sbxw runs it on the threads' commits.")
    })
}

/// What the person changed against the proposal, one line each.
pub fn draft_changes(plan: &J, draft: &J) -> Vec<String> {
    let mut out = vec![];
    let proposed = plan["threads"].as_array().cloned().unwrap_or_default();
    let kept: Vec<&J> = draft["threads"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    for (i, p) in proposed.iter().enumerate() {
        if !kept.iter().any(|t| t["from"] == i) {
            out.push(format!("Removed: {}", p["name"].as_str().unwrap_or("?")));
        }
    }
    for t in &kept {
        let name = t["name"].as_str().unwrap_or("?");
        match t["from"].as_u64().and_then(|i| proposed.get(i as usize)) {
            None => out.push(format!("Added: {name}")),
            Some(p) => {
                let mut what = vec![];
                if p["name"] != t["name"] {
                    what.push(format!("renamed from {}", p["name"].as_str().unwrap_or("?")));
                }
                if p["goal"].as_str().unwrap_or("").trim() != t["goal"].as_str().unwrap_or("").trim() {
                    what.push("goal edited".to_string());
                }
                if p["scope"].as_str().unwrap_or("").trim() != t["scope"].as_str().unwrap_or("").trim() {
                    what.push("scope edited".to_string());
                }
                if p["repo"] != t["repo"] {
                    what.push(format!("repository {}", repo_label(t["repo"].as_str())));
                }
                if p["model"].as_str().unwrap_or("") != t["model"].as_str().unwrap_or("") {
                    what.push(format!("model {}", t["model"].as_str().filter(|m| !m.is_empty()).unwrap_or("default")));
                }
                if p["effort"].as_str().unwrap_or("") != t["effort"].as_str().unwrap_or("") {
                    what.push(format!("effort {}", t["effort"].as_str().filter(|e| !e.is_empty()).unwrap_or("default")));
                }
                if !what.is_empty() {
                    out.push(format!("{name}: {}", what.join(", ")));
                }
            }
        }
    }
    if plan["variant"].as_str().unwrap_or("split") != draft["variant"].as_str().unwrap_or("split") {
        out.push(format!("Variant: {} instead of {}", draft["variant"].as_str().unwrap_or("split"), plan["variant"].as_str().unwrap_or("split")));
    }
    if draft["no_tests"] == true && plan["proposed_tests"]["command"].is_string() {
        out.push("Tests: approved without the proposed command".to_string());
    }
    out
}

pub fn repo_label(repo: Option<&str>) -> String {
    match repo {
        None => "default".into(),
        Some("") => "the workspace".into(),
        Some(r) => r.to_string(),
    }
}

/// A goal's opening sentence (plans.js `splitGoal`).
pub fn first_sentence(goal: &str) -> String {
    let g = goal.trim();
    let b: Vec<char> = g.chars().collect();
    for i in 0..b.len() {
        if matches!(b[i], '.' | '!' | '?') && b.get(i + 1).is_some_and(|c| c.is_whitespace()) {
            if let Some(n) = b[i + 1..].iter().find(|c| !c.is_whitespace()) {
                if n.is_uppercase() || matches!(n, '(' | '"' | '\'' | '`') {
                    return b[..=i].iter().collect();
                }
            }
        }
    }
    g.to_string()
}

// ---------------------------------------------------------------------------
// The session ceiling, said in plain words

/// How many sessions a sandbox has open, which, and its ceiling: from
/// `GET /api/sandboxes/:name/threads` (`{open, max, threads}`).
pub struct Budget {
    pub open: u64,
    pub max: u64,
    /// The open sessions by name (`main` first).
    pub names: Vec<String>,
}

impl Budget {
    pub fn of(view: &J) -> Option<Budget> {
        let (open, max) = (view["open"].as_u64()?, view["max"].as_u64()?);
        let threads: Vec<String> = view["threads"].as_array().into_iter().flatten().filter(|t| t["open"] == true).filter_map(|t| t["name"].as_str().map(str::to_string)).collect();
        let mut names = vec![];
        // `open` counts the main agent and the threads: what is left is the main one.
        if open > threads.len() as u64 {
            names.push("main".to_string());
        }
        names.extend(threads);
        Some(Budget { open, max, names })
    }
    pub fn free(&self) -> u64 {
        self.max.saturating_sub(self.open)
    }
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Why `new` more sessions do not fit, and how to make room: how many are
/// open, which, how many places are free, what to do.
pub fn ceiling_text(sandbox: &str, b: &Budget, new: u64) -> String {
    let which = if b.names.is_empty() { String::new() } else { format!(" ({})", b.names.join(", ")) };
    let free = b.free();
    let over = (b.open + new).saturating_sub(b.max);
    format!(
        "Not started: this plan needs {} and {sandbox} allows {} at once (max_agent_sessions = {}). {} open now{which}, so {} free. \
         To make room: remove {} from the plan, or close a thread you no longer need (Threads panel, Close), \
         or raise max_agent_sessions in sbxw.toml.",
        plural(new, "new Claude session", "new Claude sessions"),
        b.max,
        b.max,
        plural(b.open, "session is", "sessions are"),
        if free == 1 { "1 place is".to_string() } else { format!("{free} places are") },
        plural(over, "thread", "threads"),
    )
}

/// The daemon's refusal (`svc/plans.rs`, `plan_approve`): `"{new} new
/// thread(s) and {open} session(s) already open is more than
/// max_agent_sessions = {max}. ..."`, as `(new, open, max)`.
pub fn parse_ceiling(msg: &str) -> Option<(u64, u64, u64)> {
    if !msg.contains("max_agent_sessions") {
        return None;
    }
    let num = |s: &str| s.trim().split_whitespace().next()?.parse::<u64>().ok();
    let new = num(msg)?;
    let open = num(msg.split(" and ").nth(1)?)?;
    let max = num(msg.split("max_agent_sessions =").nth(1)?.trim_end_matches(|c: char| !c.is_ascii_digit()))?;
    Some((new, open, max))
}

/// The refusal said in full, with the session names when the sandbox's list is known.
pub fn explain_refusal(data: &J, sandbox: &str, msg: &str) -> String {
    match parse_ceiling(msg) {
        Some((new, open, max)) => {
            let mut b = Budget::of(&data["threads"][sandbox]).unwrap_or(Budget { open, max, names: vec![] });
            // The daemon's numbers are the ones it refused with.
            b.open = open;
            b.max = max;
            if b.names.len() as u64 != open {
                b.names.clear();
            }
            ceiling_text(sandbox, &b, new)
        }
        None => format!("The daemon refused the plan: {msg}"),
    }
}

/// Sessions approving `draft` would start: its threads whose session is not already running.
pub fn new_sessions(data: &J, sandbox: &str, draft: &J) -> u64 {
    let open: Vec<&str> = data["threads"][sandbox]["threads"].as_array().into_iter().flatten().filter(|t| t["open"] == true).filter_map(|t| t["name"].as_str()).collect();
    draft["threads"].as_array().into_iter().flatten().filter(|t| !open.contains(&t["name"].as_str().unwrap_or(""))).count() as u64
}

// ---------------------------------------------------------------------------
// Merge

/// One row per thread in merge order: `{name, state, text}`, state `ok`,
/// `failed`, `pending`, `skipped` or `` (not run yet); and the outcome line
/// (an abandoned merge says so).
pub fn merge_rows(plan: &J) -> (Vec<J>, String) {
    let m = &plan["merge"];
    let mut order: Vec<String> = m["order"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
    if order.is_empty() {
        order = plan["threads"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(str::to_string)).collect();
    }
    let results: Vec<&J> = m["results"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let st = m["state"].as_str().unwrap_or("");
    let shared = plan["variant"] == "shared";
    let rows = order
        .iter()
        .map(|n| {
            // A shared plan's one result is named after its worktree.
            let r = results.iter().find(|r| r["thread"] == n.as_str() || (shared && r["thread"].as_str().is_some_and(|t| t.starts_with("team-"))));
            let (state, text) = match r {
                Some(r) if r["ok"] == true => ("ok", r["commit"].as_str().map(|c| c.chars().take(7).collect()).unwrap_or_else(|| "merged".to_string())),
                Some(r) => ("failed", r["error"].as_str().unwrap_or("failed").to_string()),
                None if st == "merging" => ("pending", "pending".to_string()),
                None if st == "failed" || st == "merged" || st == "abandoned" => ("skipped", "not merged".to_string()),
                None => ("", String::new()),
            };
            json!({ "name": n, "state": state, "text": text })
        })
        .collect();
    let outcome = match st {
        "merged" => {
            let mut s = match m["base"].as_str() {
                Some(b) => format!("Merged into {b}."),
                None => "Merged.".to_string(),
            };
            for r in results.iter().filter(|r| r["ok"] == true) {
                if let (Some(t), Some(n)) = (r["thread"].as_str(), r["note"].as_str().filter(|n| !n.is_empty())) {
                    s += &format!(" {t}: {n}.");
                }
            }
            s
        }
        "failed" => {
            let bad = results.iter().find(|r| r["ok"] != true);
            let done: Vec<&str> = results.iter().filter(|r| r["ok"] == true).filter_map(|r| r["thread"].as_str()).collect();
            let rest: Vec<&String> = order.iter().filter(|n| !done.contains(&n.as_str()) && bad.is_none_or(|b| b["thread"] != n.as_str())).collect();
            let mut s = match bad {
                Some(b) => format!("Stopped at {}: {}.", b["thread"].as_str().unwrap_or("?"), b["error"].as_str().unwrap_or("no reason given")),
                None => "The merge failed.".to_string(),
            };
            if !rest.is_empty() {
                s += &format!(" Not merged: {}.", rest.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
            }
            s
        }
        // The person gave it up: what merged before that stays merged.
        "abandoned" => {
            let done: Vec<&str> = results.iter().filter(|r| r["ok"] == true).filter_map(|r| r["thread"].as_str()).collect();
            if done.is_empty() {
                "You abandoned this merge: nothing was merged. The lead may propose it again.".to_string()
            } else {
                format!("You abandoned this merge. Merged before that: {}. The rest was not merged; the lead may propose it again.", done.join(", "))
            }
        }
        _ => String::new(),
    };
    (rows, outcome)
}

// ---------------------------------------------------------------------------
// The merge's status, as the daemon words it (`merge_status`, crates/core/src/plans/ci.rs)

fn short(c: &str) -> String {
    c.chars().take(7).collect()
}

/// A badge tone for a merge state: the only thing read from the state
/// itself, the words are the daemon's.
fn merge_tone(state: &str) -> &'static str {
    match state {
        "merged" | "merged_ci" | "proposed" => "green",
        "failed" | "ci_failed" => "red",
        "ci_stale" => "amber",
        "merging" | "ci_building" | "ci_testing" => "blue",
        _ => "neutral",
    }
}

/// A test outcome in words (`Outcome::word`, crates/core/src/testq.rs).
fn outcome_word(o: &str) -> &str {
    match o {
        "passed" => "passed",
        "failed" => "failed",
        "timed_out" => "timed out",
        "error" => "could not run",
        o => o,
    }
}

fn duration(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s} s"),
        _ => format!("{} min {} s", s / 60, s % 60),
    }
}

/// The lines of a test tail the dialog shows (the daemon bounds it too).
pub const TAIL_LINES: usize = 30;

fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.trim_end().lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// The states a merge is still to be done in: what the pane banner shows.
pub const MERGE_LIVE: [&str; 8] = ["proposed", "merging", "failed", "ci_building", "ci_testing", "merged_ci", "ci_stale", "ci_failed"];

/// The states the daemon lets the person abandon (`PlanBook::abandon_merge`).
pub fn abandonable(state: &str) -> bool {
    matches!(state, "proposed" | "failed" | "ci_testing" | "merged_ci" | "ci_stale" | "ci_failed")
}

/// What a screen draws of a plan's merge: the daemon's `merge_status` as it
/// is (`word`, `detail`, `can_merge`, `why_not`, `ci`, `no_ci_because`), its
/// state's tone, the Merge button's label, and the CI run's facts in rows
/// (`merge.ci`). `None`: no merge, or a daemon that sends no `merge_status`
/// (the dialog then draws the per-thread view alone).
///
/// A batch's member also carries `batch` (its id), `batch_state` and
/// `batch_plans` as the daemon sends them, and is never abandonable on its
/// own: the batch's one Merge and Abandon are its (`batch_view`).
pub fn merge_view(plan: &J) -> Option<J> {
    let m = &plan["merge"];
    let st = &plan["merge_status"];
    let mut v = status_view(m["state"].as_str()?, st, &m["ci"], m["base"].as_str())?;
    if let Some(b) = batch_of(plan) {
        v["batch"] = json!(b);
        v["batch_state"] = st["batch_state"].clone();
        v["batch_plans"] = st["batch_plans"].clone();
        v["abandonable"] = json!(false);
        v.as_object_mut().unwrap().remove("ff");
    }
    Some(v)
}

/// [`merge_view`] of a merge in `state`, worded by `st` (a `merge_status`),
/// its CI run `ci` (or null) and its base (`merge.base`).
fn status_view(state: &str, st: &J, ci: &J, merge_base: Option<&str>) -> Option<J> {
    let word = st["word"].as_str()?;
    let can = st["can_merge"] == true;
    let is_ci = st["ci"] == true && ci.is_object();
    let label = match state {
        "merging" => "Merging…",
        "failed" => "Retry merge",
        _ if is_ci => "Merge to main",
        _ => "Merge all",
    };
    let mut v = json!({
        "state": state, "word": word, "detail": st["detail"].as_str().unwrap_or(""), "can_merge": can,
        "why_not": st["why_not"].as_str().filter(|w| !w.is_empty()), "ci": is_ci,
        "no_ci_because": st["no_ci_because"].as_str().filter(|w| !w.is_empty()),
        "tone": merge_tone(state), "button": label, "abandonable": abandonable(state),
    });
    if !is_ci {
        return Some(v);
    }
    let branch = ci["branch"].as_str().unwrap_or("");
    let base_branch = ci["base_branch"].as_str().or(merge_base).unwrap_or("main");
    let mut facts = vec![json!({ "k": "branch", "label": "CI branch", "text": branch, "mono": true })];
    if let Some(b) = ci["base"].as_str() {
        facts.push(json!({ "k": "base", "label": "Built on", "text": format!("{base_branch} at {}", short(b)), "mono": true }));
    }
    if let Some(t) = ci["tip"].as_str() {
        facts.push(json!({ "k": "tip", "label": "Tip", "text": short(t), "mono": true }));
    }
    let builds = ci["builds"].as_u64().unwrap_or(1);
    let mut b = if builds == 1 { "1 build".to_string() } else { format!("{builds} builds") };
    if let Some(r) = ci["rebuilt_because"].as_str().filter(|r| !r.is_empty()) {
        b += &format!(", rebuilt because {r}");
    }
    facts.push(json!({ "k": "builds", "label": "Builds", "text": b, "mono": false }));
    if let Some(r) = ci["stale_because"].as_str().filter(|r| !r.is_empty()) {
        facts.push(json!({ "k": "stale", "label": "Waits because", "text": r, "mono": false }));
    }
    let mut threads: Vec<J> = ci["merged"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let t = s["thread"].as_str().unwrap_or("?");
            json!({ "name": t, "text": format!("merged at {}", short(s["commit"].as_str().unwrap_or(""))), "tone": "green", "mark": "✓" })
        })
        .collect();
    threads.extend(ci["skipped"].as_array().into_iter().flatten().map(|k| json!({ "name": k["thread"].as_str().unwrap_or("?"), "text": format!("nothing to merge: {}", k["why"].as_str().unwrap_or("")), "tone": "text-muted", "mark": "–" })));
    v["threads"] = J::Array(threads);
    let failed = state == "ci_failed";
    let t = &ci["tests"];
    if t.is_object() {
        let attempts: Vec<&J> = t["attempts"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
        let mut line = format!("Tests {} on {}", outcome_word(t["outcome"].as_str().unwrap_or("")), short(t["commit"].as_str().unwrap_or("")));
        if t["reused"] == true {
            line += ", a stored result for the same tree";
        }
        line += &format!(", {}", if attempts.len() == 1 { "1 attempt".to_string() } else { format!("{} attempts", attempts.len()) });
        v["tests"] = json!(line);
        v["tests_tone"] = json!(if t["outcome"] == "passed" { "green" } else { "red" });
        let rows: Vec<J> = attempts
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let o = a["outcome"].as_str().unwrap_or("");
                let tail = last_lines(a["tail"].as_str().filter(|_| failed || o != "passed").unwrap_or(""), TAIL_LINES);
                json!({ "line": format!("Attempt {}: {}, {}", i + 1, outcome_word(o), duration(a["duration_ms"].as_u64().unwrap_or(0))), "tail": tail, "tone": if o == "passed" { "green" } else { "red" } })
            })
            .collect();
        v["attempts"] = J::Array(rows);
    } else if let Some(j) = ci["job"].as_str().filter(|_| state == "ci_testing") {
        v["tests"] = json!(format!("Test job {j} queued or running"));
        v["tests_tone"] = json!("blue");
    }
    let f = &ci["failure"];
    if failed && f.is_object() {
        let kind = f["kind"].as_str().unwrap_or("");
        let files: Vec<&str> = f["files"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
        let line = match kind {
            "conflict" => format!("sbxw/{} conflicts while {branch} was built", f["thread"].as_str().unwrap_or("?")),
            "tests" => format!("The tests {} on {branch}", f["text"].as_str().unwrap_or("failed")),
            _ => format!("{branch} could not be built: {}", f["text"].as_str().unwrap_or("")),
        };
        v["failure"] = json!({ "kind": kind, "line": line, "thread": f["thread"], "files": files, "text": f["text"].as_str().unwrap_or("") });
    }
    if let Some(c) = ci["click_refused"].as_str().filter(|c| !c.is_empty()) {
        v["click_refused"] = json!(format!("The last Merge was refused: {c}"));
    }
    if state == "merged_ci" {
        if let Some(tip) = ci["tip"].as_str() {
            v["ff"] = json!(format!("Merge fast-forwards {base_branch} to {}, the tip of {branch} the tests passed on. Nothing is merged again.", short(tip)));
        }
    }
    v["facts"] = J::Array(facts);
    Some(v)
}

/// The pane banner's one line on a plan's merge: `{plan, state, word,
/// detail, can_merge, tone, button}`. The daemon's words when it sends
/// `merge_status`; from an older daemon, the words the banner had.
pub fn merge_line(plan: &J) -> Option<J> {
    let state = plan["merge"]["state"].as_str()?;
    if !MERGE_LIVE.contains(&state) {
        return None;
    }
    let (word, detail, can, button) = match merge_view(plan) {
        Some(v) => {
            let b = if state == "failed" { "Retry merge" } else { "Merge…" };
            (v["word"].as_str().unwrap_or("").to_string(), v["detail"].as_str().unwrap_or("").to_string(), v["can_merge"] == true, b)
        }
        None => match state {
            "merging" => ("Merging".into(), "Merging the threads…".into(), false, "Merge…"),
            "failed" => ("Merge failed".into(), "The merge stopped".into(), true, "Retry merge"),
            "proposed" => ("Merge proposed".into(), "The lead proposes merging its threads".into(), true, "Merge…"),
            _ => return None,
        },
    };
    Some(json!({ "plan": plan["id"], "state": state, "word": word, "detail": detail, "can_merge": can, "tone": merge_tone(state), "button": button }))
}

/// The plan of `sandbox` whose merge the pane banner shows: the latest one
/// not closed with a merge still to be done, CI states included.
pub fn live_merge_plan<'a>(data: &'a J, sandbox: &str) -> Option<&'a J> {
    data["plans"]
        .as_array()?
        .iter()
        .filter(|p| p["sandbox"] == sandbox && p["closed"] != true && batch_of(p).is_none() && MERGE_LIVE.contains(&p["merge"]["state"].as_str().unwrap_or("")))
        .max_by_key(|p| p["created_ms"].as_u64().unwrap_or(0))
}

// ---------------------------------------------------------------------------
// Batches: the done threads of several plans in one CI branch, tested once,
// merged to main by one click, all or nothing (`GET /api/sandboxes/:name/batches`)

/// The batch a plan's merge is in: `merge.batch`, or the `batch` of the
/// status the daemon worded for it. None: a plan merged on its own.
pub fn batch_of(plan: &J) -> Option<&str> {
    plan["merge"]["batch"].as_str().or(plan["merge_status"]["batch"].as_str()).filter(|b| !b.is_empty())
}

/// The open batches of `sandbox`, as the daemon lists them.
pub fn batches<'a>(data: &'a J, sandbox: &str) -> Vec<&'a J> {
    data["batches"][sandbox]["batches"].as_array().map(|a| a.iter().filter(|b| b["id"].is_string()).collect()).unwrap_or_default()
}

/// An open batch by id, with its sandbox.
pub fn batch<'a>(data: &'a J, id: &str) -> Option<(&'a str, &'a J)> {
    data["batches"].as_object()?.iter().find_map(|(sb, v)| v["batches"].as_array()?.iter().find(|b| b["id"] == id).map(|b| (sb.as_str(), b)))
}

/// The merge state a batch's state reads as (`BatchState::merge_state`):
/// what picks the CI view's rows and tone.
fn batch_merge_state(state: &str) -> &'static str {
    match state {
        "building" => "ci_building",
        "testing" => "ci_testing",
        "passed" => "merged_ci",
        "stale" => "ci_stale",
        "failed" | "replaced" => "ci_failed",
        "merging" => "merging",
        "merged" => "merged",
        _ => "abandoned",
    }
}

/// The batch states the daemon lets the person abandon (`abandon_batch`):
/// not while it builds or merges, not once over.
pub fn batch_abandonable(state: &str) -> bool {
    matches!(state, "testing" | "passed" | "stale" | "failed")
}

/// The most of a suite's or the lead's text drawn in one place (the daemon
/// clips the note and the summaries; a test's name is clipped here as the
/// lead's line clips it).
pub const BATCH_NOTE_MAX: usize = 2000;
pub const TEST_NAME_MAX: usize = 300;
/// The failing tests drawn per attempt, and the files per test.
pub const FAILING_SHOWN: usize = 20;
pub const FILES_SHOWN: usize = 8;

/// `s` cut to `n` characters, an ellipsis when cut: plain text, never parsed.
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut o: String = s.chars().take(n.saturating_sub(1)).collect();
    o.push('…');
    o
}

/// A failing test's rerun alone (`FailedTest::alone_words`, the core's
/// words) and its tone: passed alone is possibly flaky, said, never hidden.
fn alone_words(alone: &J) -> (&'static str, &'static str) {
    match alone.as_str() {
        Some("passed") => ("passed alone: possibly flaky", "amber"),
        Some("failed") => ("failed alone: a real failure", "red"),
        Some("timed_out") => ("timed out alone", "red"),
        Some("error") => ("could not be run alone", "text-muted"),
        _ => ("not run alone", "text-muted"),
    }
}

/// What a screen draws of an open batch (`threads_view[sb].batches[id]`):
/// the daemon's `status` as it is, its CI run as a plan's CI merge reads it
/// ([`merge_view`]'s facts, tests, attempts, failure, refusal, fast-forward),
/// and the batch's own: `plans` (`[{n, id, summary, threads}]`), `threads`
/// in merge order (`[{n, plan, name, text, tone, mark}]`), `counts` (the
/// test runs), each attempt's `failing` tests (the last attempt's with
/// their rerun alone and their attribution, `[{name, files, alone,
/// alone_tone, who}]`), `note`, and `abandonable`. Every string is data:
/// the daemon's, the lead's, a suite's; clipped here, drawn as text.
/// `None` without an id or a status.
pub fn batch_view(b: &J) -> Option<J> {
    let id = b["id"].as_str()?;
    let state = b["state"].as_str()?;
    let ci = &b["ci"];
    let mut v = status_view(batch_merge_state(state), &b["status"], ci, None)?;
    v["id"] = json!(id);
    v["batch_state"] = json!(state);
    v["abandonable"] = json!(batch_abandonable(state));
    v["button"] = json!(if state == "merging" { "Merging…" } else { "Merge batch" });
    v["sandbox"] = b["sandbox"].clone();
    if let Some(n) = b["note"].as_str().filter(|n| !n.trim().is_empty()) {
        v["note"] = json!(clip(n, BATCH_NOTE_MAX));
    }
    v["plans"] = J::Array(
        b["plans"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, p)| {
                let threads: Vec<J> = p["threads"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).map(|t| json!(clip(t, 80))).collect();
                json!({ "n": i + 1, "id": clip(p["id"].as_str().unwrap_or("?"), 80), "summary": clip(p["summary"].as_str().unwrap_or(""), 300), "threads": threads })
            })
            .collect(),
    );
    // The merge order, each thread with its plan and where it stands.
    let failure = &ci["failure"];
    let conflict = (failure["kind"] == "conflict").then(|| failure["thread"].as_str()).flatten();
    let plan_n = |pid: &str| v["plans"].as_array().and_then(|a| a.iter().find(|p| p["id"] == pid)).and_then(|p| p["n"].as_u64()).unwrap_or(0);
    let rows: Vec<J> = b["order"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, o)| {
            let (t, pid) = (o["thread"].as_str().unwrap_or("?"), o["plan"].as_str().unwrap_or("?"));
            let merged = ci["merged"].as_array().and_then(|a| a.iter().find(|s| s["thread"] == t));
            let skipped = ci["skipped"].as_array().and_then(|a| a.iter().find(|s| s["thread"] == t));
            let (text, tone, mark) = match (merged, skipped) {
                (Some(s), _) => (format!("merged at {}", short(s["commit"].as_str().unwrap_or(""))), "green", "✓"),
                (None, Some(k)) => (format!("nothing to merge: {}", k["why"].as_str().unwrap_or("")), "text-muted", "–"),
                _ if conflict == Some(t) => ("conflicts: not merged".to_string(), "red", "✕"),
                _ if state == "building" => ("not merged yet".to_string(), "text-muted", "…"),
                _ => ("not merged".to_string(), "text-muted", "–"),
            };
            json!({ "n": i + 1, "name": clip(t, 80), "plan": clip(pid, 80), "plan_n": plan_n(pid), "text": clip(&text, 300), "tone": tone, "mark": mark })
        })
        .collect();
    v["threads"] = J::Array(rows);
    if let Some(f) = v["failure"].as_object_mut() {
        if let Some(t) = conflict {
            let pid = b["order"].as_array().and_then(|a| a.iter().find(|o| o["thread"] == t)).and_then(|o| o["plan"].as_str()).unwrap_or("?");
            f.insert("plan".into(), json!(pid));
        }
    }
    let t = &b["tests"];
    if t.is_object() {
        let (ran, reused) = (t["ran"].as_u64().unwrap_or(0), t["reused"].as_u64().unwrap_or(0));
        v["counts"] = json!(format!("Test runs for this batch: {ran} ran, {reused} answered from a stored result for the same tree"));
    }
    // Each attempt's failing tests: the last one's as the daemon attributed
    // them (`failed_tests`), an earlier one's as its command named them.
    let attempts: Vec<&J> = ci["tests"]["attempts"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let last = attempts.len().saturating_sub(1);
    let detailed: Vec<J> = b["failed_tests"]
        .as_array()
        .into_iter()
        .flatten()
        .take(FAILING_SHOWN)
        .map(|ft| {
            let (alone, tone) = alone_words(&ft["alone"]);
            let who = match (&ft["attributed"], ft["why_not"].as_str()) {
                (a, _) if a.is_object() => format!("attributed to {} (plan {})", a["thread"].as_str().unwrap_or("?"), a["plan"].as_str().unwrap_or("?")),
                (_, Some(w)) if !w.is_empty() => format!("not attributed: {w}"),
                _ => "not attributed".to_string(),
            };
            let files: Vec<J> = ft["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).take(FILES_SHOWN).map(|f| json!(clip(f, 200))).collect();
            json!({ "name": clip(ft["name"].as_str().unwrap_or("?"), TEST_NAME_MAX), "files": files, "alone": alone, "alone_tone": tone, "who": clip(&who, 600) })
        })
        .collect();
    if let Some(rows) = v["attempts"].as_array_mut() {
        for (i, a) in rows.iter_mut().enumerate() {
            let failing: Vec<J> = if i == last && !detailed.is_empty() {
                detailed.clone()
            } else {
                attempts.get(i).and_then(|x| x["failing"].as_array()).into_iter().flatten().take(FAILING_SHOWN).map(|f| json!({ "name": clip(f["name"].as_str().unwrap_or("?"), TEST_NAME_MAX), "files": [], "alone": "", "alone_tone": "text-muted", "who": "" })).collect()
            };
            a["failing"] = J::Array(failing);
        }
    }
    if state == "passed" {
        if let Some(ff) = v["ff"].as_str() {
            let plans: Vec<&str> = b["plans"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()).collect();
            v["ff"] = json!(format!("{ff} For {} at once: all of them or none.", plans.join(", ")));
        }
    }
    Some(v)
}

/// The Threads panel's line on a sandbox's latest open batch: `{batch,
/// plan, word, detail, can_merge, tone, button}`, `plan` the first member
/// (its dialog draws the batch).
pub fn batch_line(data: &J, sandbox: &str) -> Option<J> {
    let b = batches(data, sandbox).into_iter().max_by_key(|b| b["created_ms"].as_u64().unwrap_or(0))?;
    let v = batch_view(b)?;
    let plan = b["plans"][0]["id"].as_str().or(b["order"][0]["plan"].as_str())?;
    Some(json!({ "batch": v["id"], "plan": plan, "word": v["word"], "detail": v["detail"], "can_merge": v["can_merge"], "tone": v["tone"], "button": "Merge batch…", "plans": v["plans"].as_array().map_or(0, Vec::len) }))
}

// ---------------------------------------------------------------------------
// The person's diff review before Merge (T-57 slice 2): what `GET /api/plans`
// says of it on a plan. `reviews`, one per source (`ci`, `thread:<name>`):
// counts, `round_line` ("Round 1 sent: 2 of 5 remarks answered") and
// `unanswered_line`; and plan-wide `review_unanswered_line` ("2 remarks sent,
// not answered yet") and `merge_label` ("Merge anyway"). Counts and the
// daemon's lines only, never a remark's words. Every string is data.

/// The most of a daemon's review line drawn in one place.
pub const REVIEW_LINE_MAX: usize = 200;

/// A plan's review of `source`, as the daemon lists it.
fn review_of<'a>(plan: &'a J, source: &str) -> Option<&'a J> {
    plan["reviews"].as_array()?.iter().find(|r| r["source"] == source)
}

/// The daemon's line on the last round sent on `source`; none before any round.
fn round_line(plan: &J, source: &str) -> Option<String> {
    review_of(plan, source)?["round_line"].as_str().filter(|l| !l.trim().is_empty()).map(|l| clip(l, REVIEW_LINE_MAX))
}

/// The remarks of `plan` sent and not answered, summed over its reviews.
fn review_unanswered(plan: &J) -> u64 {
    plan["reviews"].as_array().into_iter().flatten().filter_map(|r| r["unanswered"].as_u64()).sum()
}

/// The core's words for `n` remarks waiting (`messages::review_unanswered_line`):
/// used only for a batch, whose count is summed here over its member plans.
fn unanswered_words(n: u64) -> String {
    if n == 1 {
        "1 remark sent, not answered yet".to_string()
    } else {
        format!("{n} remarks sent, not answered yet")
    }
}

/// What a Merge confirmation says of remarks sent and not answered: the
/// warning line and the confirm button's label, both the daemon's words
/// (`review_unanswered_line`, `merge_label`). `None` when no remark waits:
/// the confirmation is then exactly what it was. It never refuses a merge.
pub fn review_waiting(plan: &J) -> Option<(String, Option<String>)> {
    let line = plan["review_unanswered_line"].as_str().filter(|l| !l.trim().is_empty())?;
    Some((clip(line, REVIEW_LINE_MAX), merge_label(plan)))
}

fn merge_label(plan: &J) -> Option<String> {
    plan["merge_label"].as_str().filter(|l| !l.trim().is_empty()).map(|l| clip(l, 40))
}

/// [`review_waiting`] for a batch `b`: its member plans' remarks together.
/// One member with such remarks: its line as the daemon sent it; several:
/// the count summed over them, in the core's words. The label is a member's.
pub fn batch_review_waiting(data: &J, b: &J) -> Option<(String, Option<String>)> {
    let members: Vec<&J> = b["plans"].as_array().into_iter().flatten().filter_map(|p| plan(data, p["id"].as_str()?)).filter(|p| review_waiting(p).is_some()).collect();
    let label = members.iter().find_map(|p| merge_label(p));
    match members.as_slice() {
        [] => None,
        [one] => Some((review_waiting(one)?.0, label)),
        many => {
            let n: u64 = many.iter().map(|p| review_unanswered(p)).sum();
            // Counts the daemon did not send: each member's own line, side by side.
            let line = if n > 0 { unanswered_words(n) } else { many.iter().filter_map(|p| review_waiting(p)).map(|w| w.0).collect::<Vec<_>>().join("; ") };
            Some((clip(&line, REVIEW_LINE_MAX), label))
        }
    }
}

/// What the plan dialog draws of the person's diff review
/// (`threads_view[sb].reviews[<plan>]`), for an approved plan not merged yet:
///
/// - `main`: the one Review the diff of the merge, `{source, round_line}`:
///   `ci` when the plan's merge has a CI tip of its own (never a batch's
///   member, which has no CI branch of its own); for a shared plan, whose
///   threads commit to one branch, one thread's source (the one reviewed
///   already, else the first done);
/// - `threads`: by thread name, `{source: "thread:<name>", round_line}` for
///   each thread that offers its own: a done thread while the merge has no
///   CI tip (before a merge is proposed, a merge without CI, a batch's
///   member), and any thread a review exists of, so its remarks stay in reach;
/// - `unanswered_line`: the daemon's line on remarks sent and not answered.
///
/// The screen dispatches `review_open {sandbox, plan, source}` with the
/// `source` as it is here. `None`: nothing to offer and nothing to say.
pub fn review_view(plan: &J) -> Option<J> {
    let m = &plan["merge"];
    let state = m["state"].as_str().unwrap_or("");
    if plan["state"] != "approved" || state == "merged" {
        return None;
    }
    let entry = |source: String| json!({ "round_line": round_line(plan, &source), "source": source });
    let names: Vec<(&str, bool)> = plan["threads"].as_array().into_iter().flatten().filter_map(|t| Some((t["name"].as_str().filter(|n| valid_name(n))?, t["state"] == "done"))).collect();
    let reviewed = |t: &str| review_of(plan, &format!("thread:{t}")).is_some();
    let own_ci = batch_of(plan).is_none() && state != "abandoned" && m["ci"]["tip"].as_str().is_some_and(|t| !t.is_empty());
    let mut main = own_ci.then(|| entry("ci".into()));
    let mut threads = serde_json::Map::new();
    if plan["variant"] == "shared" {
        let one = names.iter().find(|(t, _)| reviewed(t)).or(names.iter().find(|(_, done)| *done));
        if let (None, Some((t, _))) = (&main, one) {
            main = Some(entry(format!("thread:{t}")));
        }
    } else {
        for (t, done) in &names {
            if (*done && !own_ci) || reviewed(t) {
                threads.insert(t.to_string(), entry(format!("thread:{t}")));
            }
        }
    }
    let waiting = review_waiting(plan).map(|w| w.0);
    if main.is_none() && threads.is_empty() && waiting.is_none() {
        return None;
    }
    Some(json!({ "main": main, "threads": threads, "unanswered_line": waiting }))
}

// ---------------------------------------------------------------------------
// The plan review (T-57): versions, remarks, the review screen's texts

/// The kinds of remark the person writes; `global` is the general comment's.
pub const REMARK_KINDS: &[&str] = &["comment", "remove", "replace", "unclear", "split"];

/// The most an approval note may hold, as the daemon (`approval_note`).
pub const NOTE_MAX: usize = 2000;
/// The most a remark's words may hold, as the daemon (`MAX_TEXT`).
pub const REMARK_MAX: usize = 4000;

/// A plan the person is still reviewing: waiting for them, or for the
/// lead's next version after they asked for changes.
pub fn in_review(plan: &J) -> bool {
    matches!(plan["state"].as_str(), Some("pending" | "changes_asked")) && plan["closed"] != true
}

/// The plan of `sandbox` whose changes the person asked for, waiting for
/// the lead's next version.
pub fn changes_asked_plan<'a>(data: &'a J, sandbox: &str) -> Option<&'a J> {
    data["plans"].as_array()?.iter().filter(|p| p["sandbox"] == sandbox && p["state"] == "changes_asked" && p["closed"] != true).max_by_key(|p| p["created_ms"].as_u64().unwrap_or(0))
}

/// The plan's current version: its earlier versions, plus this one.
pub fn version_n(plan: &J) -> u64 {
    plan["versions"].as_array().map_or(0, |v| v.len()) as u64 + 1
}

/// The review the core read for plan `id` (`data.plan_review`, the answer
/// of `GET /api/plans/:id/review`: `{ok, review}`), when it is that plan's.
pub fn review<'a>(data: &'a J, id: &str) -> Option<&'a J> {
    let r = &data["plan_review"]["review"];
    (r["id"] == id).then_some(r)
}

/// The remarks written and not sent: the review's, else the plan's own.
pub fn drafts(data: &J, plan: &J) -> Vec<J> {
    let id = plan["id"].as_str().unwrap_or("");
    match review(data, id) {
        Some(r) => r["drafts"].as_array().cloned().unwrap_or_default(),
        None => plan["remarks"].as_array().into_iter().flatten().filter(|r| r["draft"] == true).cloned().collect(),
    }
}

/// One field of the version the review screen draws, as its texts are
/// keyed: `rv-summary`, `rv-note` (Markdown: each block `-b<n>` after it),
/// `rv-why` (the variant's why), `plan-test-command`, `pt-<i>-name`,
/// `pt-<i>-goal`, `pt-<i>-scope` (`i` from 1, in the version's order); `-d`
/// after a key: the same field drawn with its changes (removed words kept).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    Summary,
    Note,
    Why,
    Tests,
    Name(usize),
    Goal(usize),
    Scope(usize),
}

impl Field {
    /// Whether the screen draws it as Markdown (its offsets are a block's).
    pub fn markdown(self) -> bool {
        matches!(self, Field::Summary | Field::Note)
    }
}

/// The field a drawn text's key names, and whether it was drawn with its
/// changes. `None`: not a text of the plan (a label, a remark).
pub fn text_field(key: &str) -> Option<(Field, bool)> {
    let block = |rest: &str| rest.is_empty() || rest.starts_with("-b");
    for (pre, f) in [("rv-summary", Field::Summary), ("rv-note", Field::Note)] {
        if let Some(rest) = key.strip_prefix(pre) {
            if rest == "-d" {
                return Some((f, true));
            }
            if block(rest) {
                return Some((f, false));
            }
        }
    }
    match key {
        "rv-why" => return Some((Field::Why, false)),
        "rv-why-d" => return Some((Field::Why, true)),
        "plan-test-command" => return Some((Field::Tests, false)),
        _ => {}
    }
    let rest = key.strip_prefix("pt-")?;
    let (i, part) = rest.split_once('-')?;
    let i: usize = i.parse().ok().filter(|i| *i >= 1)?;
    let (part, diff) = match part.strip_suffix("-d") {
        Some(p) => (p, true),
        None => (part, false),
    };
    let f = match part {
        "name" if !diff => Field::Name(i),
        "goal" => Field::Goal(i),
        "scope" => Field::Scope(i),
        _ => return None,
    };
    Some((f, diff))
}

/// The remark target of a field of plan `plan`'s current version.
pub fn field_target(plan: &J, f: Field) -> Option<String> {
    let name = |i: usize| plan["threads"].as_array().and_then(|a| a.get(i - 1)).and_then(|t| t["name"].as_str()).map(str::to_string);
    Some(match f {
        Field::Summary => "summary".into(),
        Field::Note => "note".into(),
        Field::Why => "variant".into(),
        Field::Tests => "tests".into(),
        Field::Name(i) => format!("thread:{}", name(i)?),
        Field::Goal(i) => format!("thread:{}:goal", name(i)?),
        Field::Scope(i) => format!("thread:{}:scope", name(i)?),
    })
}

/// The text a field holds in plan `plan`'s current version, as drawn
/// without its changes (`None` for a Markdown field: drawn per block).
pub fn field_text(plan: &J, f: Field) -> Option<String> {
    let thread = |i: usize, k: &str| plan["threads"].as_array().and_then(|a| a.get(i - 1)).map(|t| t[k].as_str().unwrap_or("").to_string());
    match f {
        Field::Summary | Field::Note => None,
        Field::Why => Some(plan["justification"].as_str().unwrap_or("").to_string()),
        Field::Tests => Some(plan["proposed_tests"]["command"].as_str().unwrap_or("").to_string()),
        Field::Name(i) => thread(i, "name"),
        Field::Goal(i) => thread(i, "goal"),
        Field::Scope(i) => thread(i, "scope"),
    }
}

/// The changes of a field from the version before, from a diff of the
/// daemon's ([`VersionDiff`]), grouped as the screen draws them
/// ([`group_changes`]); `None` when it did not change.
///
/// [`VersionDiff`]: sbxw_core's `plans::VersionDiff`, as `GET .../review` sends it.
pub fn field_words(diff: &J, plan: &J, f: Field) -> Option<Vec<J>> {
    field_runs(diff, plan, f).map(Vec::as_slice).map(group_changes)
}

fn field_runs<'a>(diff: &'a J, plan: &J, f: Field) -> Option<&'a Vec<J>> {
    let thread = |i: usize, k: &str| {
        let name = plan["threads"].as_array().and_then(|a| a.get(i - 1)).and_then(|t| t["name"].as_str())?;
        diff["threads"].as_array()?.iter().find(|t| t["name"] == name && t["change"] != "removed").and_then(|t| t[k].as_array())
    };
    match f {
        Field::Summary => diff["summary"].as_array(),
        Field::Note => diff["note"].as_array(),
        Field::Why => diff["justification"].as_array(),
        Field::Goal(i) => thread(i, "goal"),
        Field::Scope(i) => thread(i, "scope"),
        Field::Tests | Field::Name(_) => None,
    }
}

/// Whitespace as the screen's Luau reads it (`%s`).
fn blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
}

/// Whether a run of a field drawn with its changes is part of the new text
/// (`same`, `added`); `removed` and `gap` runs are drawn only.
fn is_new(w: &J) -> bool {
    w["op"] == "same" || w["op"] == "added"
}

/// A field's changes (`[{op, text}]`, word by word as the daemon diffs) as
/// the screen draws them, so a changed passage reads: within a run of
/// changed words separated only by whitespace, every removed word first
/// (one `removed` run), then every added one (one `added` run, the
/// whitespace between them kept: the new text is unchanged). A `gap` run
/// (one space, drawn, not in the new text) keeps a removed run from
/// touching the added run after it, and changed text from unchanged text.
/// A word changed only in punctuation or case stays one removed and one
/// added. The screen's `grouped` (plan-review.luau) does the same; a test
/// holds them together.
pub fn group_changes(words: &[J]) -> Vec<J> {
    fn op(w: &J) -> &str {
        w["op"].as_str().unwrap_or("same")
    }
    fn text(w: &J) -> &str {
        w["text"].as_str().unwrap_or("")
    }
    let mut out: Vec<J> = vec![];
    // Adds a run, with a gap before it when the two would touch.
    let push = |out: &mut Vec<J>, op: &str, t: &str| {
        if t.is_empty() {
            return;
        }
        if let Some(last) = out.last() {
            let ends = last["text"].as_str().and_then(|s| s.chars().last()).is_some_and(|c| !blank(c));
            let starts = t.chars().next().is_some_and(|c| !blank(c));
            if ends && starts && (last["op"] != "same" || op != "same") {
                out.push(json!({ "op": "gap", "text": " " }));
            }
        }
        out.push(json!({ "op": op, "text": t }));
    };
    let mut i = 0;
    while i < words.len() {
        if op(&words[i]) == "same" {
            push(&mut out, "same", text(&words[i]));
            i += 1;
            continue;
        }
        // The changed run: up to its last changed word, across whitespace.
        let (mut j, mut end) = (i, i);
        while j < words.len() {
            if op(&words[j]) != "same" {
                j += 1;
                end = j;
            } else if text(&words[j]).chars().all(blank) {
                j += 1;
            } else {
                break;
            }
        }
        let (mut old, mut new) = (String::new(), String::new());
        for w in &words[i..end] {
            match op(w) {
                "removed" => old += text(w),
                "added" => new += text(w),
                _ => {
                    old += text(w);
                    new += text(w);
                }
            }
        }
        push(&mut out, "removed", old.trim_matches(blank));
        push(&mut out, "added", &new);
        i = end;
    }
    out
}

/// A byte range of the text drawn with its changes (every run, removed ones
/// included, one after the other) as a range of the new text (the `same`
/// and `added` runs). A bound inside a removed run moves to where that run
/// stood. `None`: the range holds removed words only.
pub fn new_range(words: &[J], from: usize, to: usize) -> Option<(usize, usize, String)> {
    // A bound of the drawn text, as the bytes of the new text before it.
    let kept_before = |x: usize| {
        let mut c = 0;
        let mut n = 0;
        for w in words {
            let len = w["text"].as_str().map_or(0, str::len);
            if is_new(w) {
                n += x.saturating_sub(c).min(len);
            }
            c += len;
        }
        n
    };
    let new_text: String = words.iter().filter(|w| is_new(w)).filter_map(|w| w["text"].as_str()).collect();
    let (nf, nt) = (kept_before(from), kept_before(to));
    (nt > nf).then(|| new_text.get(nf..nt).map(|q| (nf, nt, q.to_string()))).flatten()
}

/// How a remark's target reads: "Plan note", "api-routes · goal".
pub fn target_label(target: &str) -> String {
    match target {
        "summary" => "Summary".into(),
        "note" => "Plan note".into(),
        "variant" => "Variant".into(),
        "tests" => "Tests".into(),
        "global" => "General comment".into(),
        t => match t.strip_prefix("thread:").map(|r| r.split_once(':').unwrap_or((r, ""))) {
            Some((n, "")) => format!("thread {n}"),
            Some((n, part)) => format!("{n} · {part}"),
            None => t.to_string(),
        },
    }
}

/// Whether `target` names an element of plan `plan`'s current version.
pub fn valid_target(plan: &J, target: &str) -> bool {
    match target {
        "summary" | "note" | "variant" => true,
        "tests" => plan["proposed_tests"]["command"].as_str().is_some_and(|c| !c.is_empty()),
        t => {
            let Some(r) = t.strip_prefix("thread:") else { return false };
            let (n, part) = r.split_once(':').unwrap_or((r, ""));
            matches!(part, "" | "goal" | "scope") && plan["threads"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == n))
        }
    }
}

/// "1 remark", "3 remarks".
pub fn remarks_word(n: usize) -> String {
    plural(n as u64, "remark", "remarks")
}

#[cfg(test)]
mod tests {
    /// The table the web client's tests use too (`tests/js/name-cases.json`).
    const CASES: &str = include_str!("../../../../tests/js/name-cases.json");

    #[test]
    fn the_shared_table_of_names() {
        let t: serde_json::Value = serde_json::from_str(CASES).unwrap();
        for (key, typing) in [("full", false), ("typing", true)] {
            let rows = t[key].as_array().unwrap();
            assert!(rows.len() >= 8, "{key}");
            for r in rows {
                let (input, want) = (r[0].as_str().unwrap(), r[1].as_str().unwrap());
                assert_eq!(clean_name(input, typing), want, "{key}: {input:?}");
            }
        }
    }

    #[test]
    fn a_long_paste_is_cut_to_40_without_a_trailing_hyphen() {
        assert_eq!(normalize_name(&"a".repeat(200)).len(), 40);
        let r = normalize_name(&"word ".repeat(40));
        assert_eq!(r.len(), 39);
        assert!(valid_name(&r));
    }

    #[test]
    fn hostile_text_gives_a_valid_name_or_nothing() {
        for h in ["<script>alert(1)</script>", "\"><img src=x onerror=1>", "'; rm -rf / #", "$(reboot)", "\u{0}\u{7}\u{1b}[31m", "😀😀😀", &"x".repeat(4000), &"<b>".repeat(2000), &"é".repeat(4000), "\u{202e}evil", "e\u{301}te\u{301}"] {
            let r = normalize_name(h);
            assert!(r.is_empty() || valid_name(&r), "{h:.20}");
        }
        assert_eq!(normalize_name("e\u{301}te\u{301} 2026"), "ete-2026");
        for [input, _] in serde_json::from_str::<Vec<[String; 2]>>(&serde_json::from_str::<serde_json::Value>(CASES).unwrap()["full"].to_string()).unwrap() {
            let r = normalize_name(&input);
            assert_eq!(normalize_name(&r), r, "idempotent: {input:?}");
        }
    }

    use super::*;

    #[test]
    fn names_follow_the_daemon_rule() {
        for ok in ["t1", "a", "api-tests", "x0-9"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "-a", "a-", "A", "a_b", "a b", &"x".repeat(41)] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_ceiling_is_said_with_numbers_names_and_a_way_out() {
        let msg = "3 new thread(s) and 4 session(s) already open is more than max_agent_sessions = 5. Remove threads, or raise the ceiling in sbxw.toml.";
        assert_eq!(parse_ceiling(msg), Some((3, 4, 5)));
        let data = json!({ "threads": { "web": { "ok": true, "open": 4, "max": 5, "threads": [
            { "name": "t1", "open": true }, { "name": "t2", "open": true }, { "name": "t3", "open": true }, { "name": "old", "open": false } ] } } });
        let t = explain_refusal(&data, "web", msg);
        assert!(t.contains("4 sessions are open now (main, t1, t2, t3)"), "{t}");
        assert!(t.contains("1 place is free"), "{t}");
        assert!(t.contains("max_agent_sessions = 5"), "{t}");
        assert!(t.contains("remove 2 threads from the plan"), "{t}");
        assert!(t.contains("close a thread"), "{t}");
        assert!(explain_refusal(&json!({}), "web", "no plan 'x'").contains("no plan 'x'"));
    }

    #[test]
    fn a_goal_is_cut_at_its_first_sentence_only_before_a_capital() {
        assert_eq!(first_sentence("Fix web.rs and e.g. a file. Then test."), "Fix web.rs and e.g. a file.");
        assert_eq!(first_sentence("One line"), "One line");
    }
}
