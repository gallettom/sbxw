//! Threads, plans and the lead, at parity with the web UI's thread parts of
//! `panes.js` (sessions, New thread, Close thread, the pane's ⋯ Remote
//! control), `plans.js` (Team mode, the plan dialog, the merge), `board.js`
//! and `worktrees.js`.
//!
//! * **Sessions.** Every Claude session of a sandbox (the main one, sessions
//!   in the main checkout, threads on worktrees) with where it stands, from
//!   `GET /api/sessions` (hook reports), `GET /api/sandboxes/:name/threads`
//!   and the plans. Shown as rows under the sandbox in the sidebar, in the
//!   Threads panel, and on pane bars (extras).
//! * **Plans.** A plan the lead proposes opens the `plans` dialog. The
//!   person's edits (remove a thread, edit its text, repo, model, the
//!   variant) are kept HERE, in `data.threads_ui.drafts`, changed one intent
//!   at a time: the core's approval dialog lists the draft as this file
//!   built it, never text a screen made up.
//! * **Approval.** Approving a plan, merging, closing a thread with its
//!   worktree, and switching a sandbox's login for Remote Control are intents
//!   of risk `Approval`: each answers one `Confirm` or `Prepare` built from
//!   the daemon's data. A screen cannot approve or merge by itself.
//! * **The ceiling.** `max_agent_sessions` is said in plain words before the
//!   daemon refuses (the approval's `Prepare` reads the sandbox's sessions),
//!   and again if it refuses anyway: how many are open, which, how many
//!   places are free, how to free one ([`model::ceiling_text`]).

pub mod model;
pub mod standin;
#[cfg(test)]
mod tests;

use crate::feat::{Action, Asked, Call, Confirm, Ctx, Data, Extra, Feature, Place, Prepare, ScreenDecl, Slot, MODAL_FILL};
use crate::intent::{Arg, Risk, Spec};
use model::{Budget, Session};
use serde_json::{json, Map, Value as J};

pub const FEATURE: Feature = Feature {
    name: "threads",
    data: DATA,
    events: &["thread-closed"],
    on_event: Some(on_event),
    screens: &[
        ScreenDecl { name: "threads", src: include_str!("../../../screens/threads.luau"), slot: Slot::Panel { title: "Threads", icon: "threads", width: 360.0 } },
        ScreenDecl { name: "plans", src: include_str!("../../../screens/plans.luau"), slot: Slot::Modal { width: 760.0, light_dismiss: false } },
        // The review of a plan waiting for the person (or for the lead's next
        // version): the plan as one document beside the remarks, filling the window.
        ScreenDecl { name: "plan-review", src: include_str!("../../../screens/plan-review.luau"), slot: Slot::Modal { width: MODAL_FILL, light_dismiss: false } },
        ScreenDecl { name: "threads-new", src: include_str!("../../../screens/threads-new.luau"), slot: Slot::Modal { width: 520.0, light_dismiss: false } },
    ],
    intents: INTENTS,
    act,
    on_answer: Some(on_answer),
    on_data: Some(on_data),
    extras: Some(extras),
    standin: Some(standin::answer),
    ..Feature::EMPTY
};

/// The data key the feature keeps its own state under (set, never read from a route).
pub const UI: &str = "threads_ui";

const DATA: &[Data] = &[
    // Hook reports: working, waiting for the person, idle.
    Data { key: "sessions", path: "/api/sessions", on: &["session"], every: 0, lazy: false },
    // `{ok, threads: [{name, open, repo, model, worktree}], open, max}`, per running sandbox.
    Data { key: "threads", path: "/api/sandboxes/{sandbox}/threads", on: &["session", "plan", "lead-end"], every: 15, lazy: false },
    // Every plan, as the daemon keeps them (`sbxw_core::plans::Plan`).
    Data { key: "plans", path: "/api/plans", on: &["plan", "lead-end"], every: 0, lazy: false },
    // Sandboxes whose main session really leads.
    Data { key: "leads", path: "/api/leads", on: &["lead", "lead-end", "session"], every: 0, lazy: false },
    // Each sandbox's lead state: `{ "<sandbox>": { state: waiting | activating | leading, since_ms, reason } }`
    // (absent: off; `reason`: why the last attempt fell back to off). Read
    // again on every lead change and on `session` (a lead the daemon dropped
    // with its terminal never stays on screen), and at every connection.
    Data { key: "lead_states", path: "/api/lead-states", on: &["lead", "lead-end", "session"], every: 0, lazy: false },
    // `{ok, default, models: [{id, label}]}`.
    Data::new("models", "/api/models"),
    // A shared plan's board, per running sandbox: `{sandbox, plan, claims, entries}`.
    Data { key: "board", path: "/api/sandboxes/{sandbox}/board", on: &["board", "plan"], every: 0, lazy: false },
    // A sandbox's open batches, per running sandbox: `{batches: [Batch + status,
    // plans, tests counts, jobs]}`. Every batch change also changes its member
    // plans, so a `plan` event reads them again.
    Data { key: "batches", path: "/api/sandboxes/{sandbox}/batches", on: &["plan"], every: 0, lazy: false },
];

const KINDS: &[&str] = &["thread", "session"];
const TABS: &[&str] = &["sessions", "worktrees", "board"];
const FIELDS: &[&str] = &["name", "goal", "scope", "repo", "model", "effort"];
const VARIANTS: &[&str] = &["split", "shared"];
const REMARK_KINDS: &[&str] = model::REMARK_KINDS;

use crate::intent::direct as d;
const fn a(name: &'static str, asks: &'static str, args: &'static [(&'static str, Arg, bool)], doc: &'static str) -> Spec {
    Spec { name, risk: Risk::Approval(asks), args, doc }
}

pub const INTENTS: &[Spec] = &[
    d("threads_show", &[("sandbox", Arg::Str, false), ("tab", Arg::OneOf(TABS), false)], "Opens the Threads panel on a sandbox (none: the selected one), on a tab (`sessions`, `worktrees`, `board`)."),
    d("thread_new", &[("sandbox", Arg::Str, true), ("kind", Arg::OneOf(KINDS), false)], "Opens the New thread dialog (`kind = session`: a session in the main checkout, no worktree)."),
    d(
        "thread_open",
        &[("sandbox", Arg::Str, true), ("name", Arg::Str, true), ("repo", Arg::Str, false), ("model", Arg::Str, false), ("checkout", Arg::Bool, false), ("pane", Arg::Pane, false), ("normalize", Arg::Bool, false)],
        "Opens a thread's session in a pane (spare by default), creating it the first time: `repo` (`=` then its path; `=` alone is the workspace), `model`, `checkout` (in the main checkout) apply to a new one only. `normalize` (the New thread dialog only) turns the name into lower case and hyphens first; without it the name must already be valid.",
    ),
    d("thread_name", &[("name", Arg::Str, true)], "The New thread dialog's field changed: keeps what the name becomes as it is typed and in full (`data.threads_ui.draft`), for the field and for the line saying what will be created."),
    d("thread_bash", &[("sandbox", Arg::Str, true), ("thread", Arg::Str, false)], "Opens a shell in a thread's worktree (none: the sandbox's own Bash)."),
    d("session_interrupt", &[("sandbox", Arg::Str, true), ("thread", Arg::Str, false)], "Sends Escape to a Claude session (the main one without `thread`): Claude Code stops what it is doing."),
    d("remote_control", &[("sandbox", Arg::Str, true), ("thread", Arg::Str, false)], "Turns Remote Control on for a session, after reading how Claude is signed in there (a setup token needs `remote_login`)."),
    a("remote_login", "Switch a sandbox to a claude.ai login", &[("sandbox", Arg::Str, true), ("thread", Arg::Str, false)], "Stops injecting the setup token into that sandbox for good and types /login in the session, for Remote Control."),
    d("worktrees_load", &[("sandbox", Arg::Str, true)], "Reads the sandbox's worktrees again (`data.worktrees`)."),
    d("lead_start", &[("sandbox", Arg::Str, true)], "Team mode: makes the sandbox's main session lead (it plans threads and follows them)."),
    d("lead_end", &[("sandbox", Arg::Str, true)], "Ends Team mode, after the core's dialog says what that leaves behind (threads run on, a waiting plan is refused)."),
    d("lead_cancel", &[("sandbox", Arg::Str, true)], "Cancels a lead mode not yet on: waiting for the agent to be idle, or starting (the session has not confirmed it leads)."),
    d(
        "plan_review",
        &[("id", Arg::Str, true)],
        "Opens the plan dialog: the review (`plan-review`, filling the window) while it waits for the person or for the lead's next version, its threads' state once approved, the merge once proposed.",
    ),
    d(
        "plan_review_version",
        &[("id", Arg::Str, true), ("version", Arg::Int(1, 9999), true)],
        "The review shows that version of the plan (none past the current one); an earlier one reads its changes from the version before it.",
    ),
    d(
        "plan_review_fold",
        &[("id", Arg::Str, true), ("version", Arg::Int(1, 9999), true), ("thread", Arg::Str, false), ("open", Arg::Bool, true), ("reveal", Arg::Str, false)],
        "Folds or unfolds a thread's card in the review of that version (`thread`; none: every card of it, Expand all and Collapse all). The person's, kept while the app runs (`data.threads_ui.review_open`), never sent to the daemon. `reveal` (a card's key, `pt-...`) scrolls that card into view once drawn.",
    ),
    d(
        "plan_remark",
        &[
            ("id", Arg::Str, false),
            ("kind", Arg::OneOf(REMARK_KINDS), true),
            ("key", Arg::Str, false),
            ("target", Arg::Str, false),
            ("from", Arg::Int(0, 16_000_000), false),
            ("to", Arg::Int(0, 16_000_000), false),
            ("quote", Arg::Text, false),
            ("text", Arg::Text, false),
        ],
        "A remark on the plan's current version (`id`; none: the plan the review dialog shows), drafted at once by the daemon: on a passage (`key` of the text drawn, `from`, `to`, `quote` as the selection gave them) or on a whole element (`target`: `summary`, `note`, `variant`, `tests`, `thread:<name>`, `thread:<name>:goal`, `thread:<name>:scope`). `comment` and `replace` without `text` open the field for the person's words first.",
    ),
    d("plan_remark_save", &[("id", Arg::Str, true), ("text", Arg::Text, true)], "Drafts the remark whose field is open, with these words."),
    d("plan_remark_cancel", &[("id", Arg::Str, true)], "Closes the open remark's field; nothing is drafted."),
    d("plan_remark_edit", &[("id", Arg::Str, true), ("remark", Arg::Str, true), ("text", Arg::Text, true)], "Changes the words of a remark not sent yet."),
    d("plan_remark_drop", &[("id", Arg::Str, true), ("remark", Arg::Str, true)], "Deletes a remark not sent yet."),
    d("plan_comment", &[("id", Arg::Str, true), ("text", Arg::Text, true)], "Drafts the general comment on the plan's current version (empty: deletes it)."),
    d(
        "plan_ask_changes",
        &[("id", Arg::Str, true), ("comment", Arg::Text, false)],
        "Ask for changes: sends every remark not sent, and the general comment (`comment`: its words as the field holds them, saved first), to the lead in one round. Nothing starts; the plan waits for the lead's next version.",
    ),
    d("plans_reload", &[], "Reads the plans again."),
    d(
        "plan_edit",
        &[("id", Arg::Str, true), ("index", Arg::Int(1, 64), true), ("field", Arg::OneOf(FIELDS), true), ("value", Arg::Str, false)],
        "Edits one thread of a waiting plan's draft (`index` from 1): `name`, `goal`, `scope`, `repo` (`=` then its path, none: the default), `model` (none: the default), `effort` (one of `/api/models`' `efforts`; none: the default).",
    ),
    d("plan_remove", &[("id", Arg::Str, true), ("index", Arg::Int(1, 64), true)], "Removes a thread from the draft."),
    d("plan_add", &[("id", Arg::Str, true)], "Adds an empty thread to the draft."),
    d("plan_variant", &[("id", Arg::Str, true), ("variant", Arg::OneOf(VARIANTS), true)], "Split (a worktree and a branch per thread) or shared (one worktree, files claimed on a board)."),
    d("plan_no_tests", &[("id", Arg::Str, true), ("on", Arg::Bool, true)], "Whether the plan is approved without the test command the lead proposed (on: no tests, no test queue)."),
    d("plan_reset", &[("id", Arg::Str, true)], "Puts the draft back as the lead proposed it."),
    d("plan_refuse", &[("id", Arg::Str, true), ("note", Arg::Str, false)], "Refuses a waiting plan; the lead is told, with the note."),
    d("merge_close_set", &[("id", Arg::Str, true), ("on", Arg::Bool, true)], "Whether the merge closes each thread (session, worktree, branch) once all merged (`id`: a plan's, or a batch's for its one Merge)."),
    a(
        "plan_approve",
        "Approve a plan and start its threads",
        &[("id", Arg::Str, true), ("note", Arg::Text, false), ("comment", Arg::Text, false)],
        "Opens the core's dialog with the draft as it stands and the sessions it starts; Approve there starts the threads. `note`: the person's note to the lead, sent with the approval (2000 characters at most). Remarks not sent are dropped: the dialog says how many (counting the general comment's field) and asks to tick that first; `comment` is the general comment's field as typed, counted when it is not the one saved.",
    ),
    a("plan_merge", "Merge a plan's threads", &[("id", Arg::Str, true)], "Opens the core's dialog with the lead's merge order and note; Merge there merges each thread in order, stopping at the first failure."),
    a("plan_merge_abandon", "Abandon a plan's proposed merge", &[("id", Arg::Str, true)], "Opens the core's dialog; Abandon merge there withdraws the merge proposed (or failed): nothing is merged, closed or deleted, and the lead is told. Refused while merging, or while a CI branch is being built, and for a plan in a batch (the batch's Abandon is its)."),
    a(
        "batch_merge",
        "Merge a batch of plans to main",
        &[("id", Arg::Str, true)],
        "Opens the core's dialog for a batch (`data.batches`) the daemon says can merge: Merge batch there fast-forwards the base to the batch's tested tip, every plan of it at once, all or nothing (`POST /api/batches/:id/merge`, with `close_threads` as `merge_close_set` left it for the batch's id). Refused with the daemon's `why_not` while it cannot.",
    ),
    a("batch_abandon", "Abandon a batch", &[("id", Arg::Str, true)], "Opens the core's dialog; Abandon batch there gives the batch up (`POST /api/batches/:id/abandon`): nothing is merged, closed or deleted, and the lead is told for each plan. The daemon refuses it while the batch builds or merges."),
    a(
        "session_end_copy",
        "End an old copy of a sandbox's main session",
        &[("sandbox", Arg::Str, true), ("proc", Arg::Str, true)],
        "Opens the core's dialog for a main session of a leading sandbox that is not the lead's and has no terminal (`data.lead_states.<sandbox>.others`): End session there has the daemon stop that one process (TERM, never a forced kill).",
    ),
    a("thread_close", "Close a thread with its worktree", &[("sandbox", Arg::Str, true), ("thread", Arg::Str, true)], "Reads what closing would lose (uncommitted files, commits), then the core's dialog; Close there stops the session and removes its worktree."),
];

// ---------------------------------------------------------------------------
// State kept in `data.threads_ui`

fn ui(ctx: &Ctx) -> J {
    match ctx.get(UI) {
        J::Object(o) => J::Object(o.clone()),
        _ => json!({}),
    }
}

fn set_ui(v: J) -> Action {
    Action::Set { key: UI.into(), value: v }
}

fn obj<'a>(v: &'a mut J, k: &str) -> &'a mut Map<String, J> {
    if !v[k].is_object() {
        v[k] = json!({});
    }
    v[k].as_object_mut().unwrap()
}

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o += &format!("%{b:02X}");
        }
    }
    o
}

fn sb_path(sandbox: &str) -> String {
    format!("/api/sandboxes/{}", enc(sandbox))
}

/// `"sandbox\nthread"` (thread empty for the main session): the key of a session in `threads_ui`.
fn skey(sandbox: &str, thread: Option<&str>) -> String {
    format!("{sandbox}\n{}", thread.unwrap_or(""))
}

fn who(sandbox: &str, thread: Option<&str>) -> String {
    match thread {
        Some(t) => format!("{t} of {sandbox}"),
        None => format!("the main session of {sandbox}"),
    }
}

/// Where a pane bar extra for one session shows.
fn on_session(sandbox: &str, thread: Option<&str>) -> Place {
    Place::Session { sandbox: sandbox.to_string(), thread: thread.map(str::to_string) }
}

/// The rows under a sandbox in the sidebar.
fn on_rows(sandbox: &str) -> Place {
    Place::SandboxRow(sandbox.to_string())
}

// ---------------------------------------------------------------------------
// Intents

fn act(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    match q.name {
        "threads_show" => {
            let sb = q.s("sandbox").map(str::to_string).or_else(|| ctx.data["app"]["selected"].as_str().map(str::to_string));
            let mut u = ui(ctx);
            if let Some(s) = &sb {
                u["sandbox"] = json!(s);
            }
            if let Some(t) = q.s("tab") {
                u["tab"] = json!(t);
            }
            // One `Set` of the panel's state: a second one built from the
            // state before this intent would drop the tab just chosen.
            let fetch = match (&sb, q.s("tab")) {
                (Some(s), Some("worktrees")) => load_worktrees(&mut u, s),
                _ => vec![],
            };
            let mut out = vec![set_ui(u), Action::OpenPanel("threads".into())];
            out.extend(fetch);
            if let Some(s) = sb {
                out.insert(0, Action::Intent { name: "select".into(), args: json!({ "sandbox": s }) });
            }
            Ok(out)
        }
        "thread_new" => {
            let sb = q.req("sandbox");
            if ctx.sandbox(sb).is_none() {
                return Err(format!("no sandbox {sb}"));
            }
            let kind = q.s("kind").unwrap_or("thread");
            let used: Vec<String> = model::sessions(ctx.data, sb).into_iter().filter_map(|s| s.thread).collect();
            let prefix = if kind == "session" { "s" } else { "t" };
            let n = (1..).find(|n| !used.contains(&format!("{prefix}{n}"))).unwrap_or(1);
            let mut u = ui(ctx);
            u["new"] = json!({ "sandbox": sb, "kind": kind, "suggest": format!("{prefix}{n}") });
            u["repos_for"] = json!(sb);
            u["draft"] = J::Null;
            Ok(vec![
                set_ui(u),
                Action::Set { key: "thread_repos".into(), value: J::Null },
                Action::Fetch { key: "thread_repos".into(), path: format!("{}/repos", sb_path(sb)) },
                Action::OpenModal { screen: "threads-new".into(), arg: json!(sb) },
            ])
        }
        "thread_open" => thread_open(ctx, q),
        "thread_name" => {
            let raw = q.req("name");
            let mut u = ui(ctx);
            u["draft"] = json!({ "raw": raw, "typing": model::clean_name(raw, true), "full": model::normalize_name(raw) });
            Ok(vec![set_ui(u)])
        }
        "thread_bash" => {
            let mut args = json!({ "sandbox": q.req("sandbox"), "mode": "bash", "pane": "spare" });
            if let Some(t) = q.s("thread") {
                args["thread"] = json!(t);
            }
            Ok(vec![Action::Intent { name: "open_terminal".into(), args }])
        }
        "session_interrupt" => {
            let (sb, t) = (q.req("sandbox"), q.s("thread"));
            let mode = t.map(|t| format!("thread:{t}")).unwrap_or_else(|| "claude".into());
            Ok(vec![Action::Call(Call::post("/api/input", json!({ "sandbox": sb, "mode": mode, "data": "\u{1b}" }), format!("interrupt {}", who(sb, t))).tag("interrupt").quiet())])
        }
        "remote_control" => {
            let (sb, t) = (q.req("sandbox"), q.s("thread"));
            let path = match t {
                Some(t) => format!("{}/remote-control?thread={}", sb_path(sb), enc(t)),
                None => format!("{}/remote-control", sb_path(sb)),
            };
            Ok(vec![Action::Call(Call::get(path, format!("read Remote Control of {}", who(sb, t))).tag(&format!("rc-look:{}", skey(sb, t))))])
        }
        "remote_login" => {
            let (sb, t) = (q.req("sandbox"), q.s("thread"));
            Ok(vec![Confirm::new(
                format!("Switch {sb} to a claude.ai login?"),
                Call::post(format!("{}/remote-control/login", sb_path(sb)), json!({ "thread": t }), format!("switch {sb} to a claude.ai login")).tag(&format!("rc-login:{}", skey(sb, t))),
            )
            .line(format!("{sb} is signed in with a setup token (CLAUDE_CODE_OAUTH_TOKEN), which Remote Control refuses."))
            .line("sbxw stops injecting the token into this sandbox for good, and types /login in the session for you to finish.")
            .line("Then choose Remote control again.")
            .labels("Switch to a login", "Cancel")
            .into_action()])
        }
        "worktrees_load" => {
            let mut u = ui(ctx);
            let mut out = load_worktrees(&mut u, q.req("sandbox"));
            out.insert(0, set_ui(u));
            Ok(out)
        }
        "lead_start" => {
            let sb = q.req("sandbox");
            Ok(vec![Action::Call(Call::post(format!("{}/lead", sb_path(sb)), json!({}), format!("Team mode for {sb}")).then(&["leads", "lead_states"]).tag(&format!("lead:{sb}")))])
        }
        "lead_cancel" => {
            let sb = q.req("sandbox");
            Ok(vec![Action::Call(Call::post(format!("{}/lead/cancel", sb_path(sb)), json!({}), format!("cancel Team mode for {sb}")).then(&["leads", "lead_states"]).tag(&format!("lead-cancel:{sb}")))])
        }
        "lead_end" => {
            let sb = q.req("sandbox");
            let mut running = 0;
            for p in ctx.get("plans").as_array().into_iter().flatten().filter(|p| p["sandbox"] == sb && p["closed"] != true && p["state"] == "approved") {
                running += p["threads"].as_array().into_iter().flatten().filter(|t| t["state"] != "done" && t["state"] != "failed").count();
            }
            let mut c = Confirm::new(format!("End Team mode for {sb}?"), Call::post(format!("{}/lead/end", sb_path(sb)), json!({}), format!("end Team mode for {sb}")).then(&["leads", "lead_states", "plans"]))
                .line(format!("The main session of {sb} stops leading and goes back to being an ordinary session."));
            if running > 0 {
                c = c.line(format!(
                    "{running} thread{} still at work. {} running (close {} with Close thread), but {} no longer reach the main session.",
                    if running == 1 { " is" } else { "s are" },
                    if running == 1 { "It keeps" } else { "They keep" },
                    if running == 1 { "it" } else { "them" },
                    if running == 1 { "its reports" } else { "their reports" },
                ));
            }
            if model::pending_plan(ctx.data, sb).is_some() {
                c = c.line("The plan waiting for your approval will be refused.");
            }
            if model::changes_asked_plan(ctx.data, sb).is_some() {
                c = c.line("The plan waiting for the lead's next version will be refused.");
            }
            Ok(vec![c.labels("End Team mode", "Cancel").into_action()])
        }
        "session_end_copy" => {
            let sb = q.req("sandbox");
            let proc = q.req("proc");
            let copy = model::old_copies(ctx.data, sb).into_iter().find(|o| o["proc"] == proc).ok_or_else(|| format!("{sb} has no old session {proc} to end"))?;
            let name = copy["name"].as_str().filter(|n| !n.is_empty()).map(|n| format!("\"{n}\"")).unwrap_or_else(|| "with no name".into());
            let since = crate::feat::board::model::clock(copy["since_ms"].as_u64().unwrap_or(0));
            let last = crate::feat::board::model::clock(copy["event_ms"].as_u64().unwrap_or(0));
            let mut c = Confirm::new(
                format!("End the old session {name} of {sb}?"),
                Call::post(format!("{}/sessions/end", sb_path(sb)), json!({ "proc": proc }), format!("end the old session of {sb}")).then(&["lead_states"]).tag(&format!("copy-end:{sb}")),
            )
            .line(format!("Session {name} (process {proc}) runs a copy of {sb}'s main conversation with no terminal: sbxw has known it since {since} UTC, it last spoke at {last} UTC."))
            .line("It does not lead: the session in sbxw's terminal does, and this one was told so.")
            .line("Nothing else is lost: only that copy's unsaved turn, if one is under way.")
            .line("sbxw sends it a stop signal (TERM) and waits 5 seconds. It is never killed by force: if it still runs then, you are told.")
            .labels("End session", "Cancel");
            c.danger = true;
            Ok(vec![c.into_action()])
        }
        "plan_review" => {
            let id = q.req("id");
            let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
            let mut u = ui(ctx);
            if p["state"] == "pending" && !u["drafts"][id].is_object() {
                obj(&mut u, "drafts").insert(id.into(), model::draft_of(p));
            }
            let sb = p["sandbox"].as_str().unwrap_or("");
            u["repos_for"] = json!(sb);
            let mut out = vec![
                set_ui(u),
                Action::Refresh("plans"),
                Action::Set { key: "thread_repos".into(), value: J::Null },
                Action::Fetch { key: "thread_repos".into(), path: format!("{}/repos", sb_path(sb)) },
            ];
            out.extend(open_dialog(p));
            Ok(out)
        }
        "plan_review_version" | "plan_review_fold" | "plan_remark" | "plan_remark_save" | "plan_remark_cancel" | "plan_remark_edit" | "plan_remark_drop" | "plan_comment" | "plan_ask_changes" => review_act(ctx, q),
        "plans_reload" => Ok(vec![Action::Refresh("plans"), Action::Refresh("board")]),
        "plan_edit" | "plan_remove" | "plan_add" | "plan_variant" | "plan_no_tests" | "plan_reset" => edit_draft(ctx, q),
        "plan_refuse" => {
            let id = q.req("id");
            let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
            let mut body = json!({});
            if let Some(n) = q.s("note") {
                body["note"] = json!(n);
            }
            Ok(vec![Action::Call(
                Call::post(format!("/api/plans/{}/refuse", enc(id)), body, format!("refuse the plan of {}", p["sandbox"].as_str().unwrap_or("?"))).then(&["plans"]).tag(&format!("refuse:{id}")),
            )])
        }
        "merge_close_set" => {
            let mut u = ui(ctx);
            obj(&mut u, "merge_close").insert(q.req("id").into(), json!(q.b("on").unwrap_or(true)));
            Ok(vec![set_ui(u)])
        }
        "plan_approve" => plan_approve(ctx, q),
        "plan_merge" => plan_merge(ctx, q),
        "plan_merge_abandon" => plan_merge_abandon(ctx, q),
        "batch_merge" => batch_merge(ctx, q),
        "batch_abandon" => batch_abandon(ctx, q),
        "thread_close" => {
            let (sb, t) = (q.req("sandbox"), q.req("thread"));
            if !model::valid_name(t) {
                return Err(format!("{t}: not a thread name"));
            }
            Ok(vec![Action::Prepare(Box::new(Prepare {
                title: format!("Reading what closing {t} would lose"),
                call: Call::get(format!("{}/threads/{}", sb_path(sb), enc(t)), format!("read thread {t} of {sb}")).timeout(30),
                asked: q.clone(),
                build: close_build,
            }))])
        }
        other => Err(format!("{other}: not a threads intent")),
    }
}

/// Notes in the panel's state `u` (set by the caller, once) which sandbox the
/// worktrees are read for, and reads them.
fn load_worktrees(u: &mut J, sb: &str) -> Vec<Action> {
    u["worktrees_for"] = json!(sb);
    vec![Action::Set { key: "worktrees".into(), value: J::Null }, Action::Fetch { key: "worktrees".into(), path: format!("{}/worktrees", sb_path(sb)) }]
}

/// The pane already showing that session, from 1.
fn pane_of(ctx: &Ctx, sandbox: &str, thread: Option<&str>) -> Option<u64> {
    ctx.data["app"]["panes"].as_array()?.iter().find(|p| p["sandbox"] == sandbox && p["thread"].as_str() == thread && p["mode"] == "agent").and_then(|p| p["index"].as_u64())
}

fn thread_open(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    let sb = q.req("sandbox");
    // Only the dialog asks for `normalize`: a name from anywhere else (a chip,
    // a script, a plan) keeps the strict check.
    let fixed;
    let name = if q.b("normalize").unwrap_or(false) {
        fixed = model::normalize_name(q.req("name"));
        if fixed.is_empty() {
            return Err("Give it a name: letters or digits.".into());
        }
        fixed.as_str()
    } else {
        q.req("name").trim()
    };
    if !model::valid_name(name) {
        return Err(format!("\"{name}\": lower-case letters, digits and inner hyphens only, 40 at most"));
    }
    if ctx.sandbox(sb).is_none() {
        return Err(format!("no sandbox {sb}"));
    }
    let checkout = q.b("checkout").unwrap_or(false);
    let known = model::sessions(ctx.data, sb).into_iter().find(|s| s.thread.as_deref() == Some(name));
    if let Some(k) = &known {
        // A name is one session: taken by the other kind, refused here
        // rather than by the daemon after the pane opened.
        if q.args.contains_key("checkout") && (k.kind == "same") != checkout {
            return Err(if checkout { format!("{name} is a thread with a worktree of its own") } else { format!("{name} is a session on the main checkout") });
        }
        if let Some(p) = pane_of(ctx, sb, Some(name)) {
            return Ok(vec![Action::CloseModal, Action::notice(format!("{name} is already in pane {p}"))]);
        }
    }
    // A session not running yet takes a place under the ceiling.
    if known.as_ref().is_none_or(|k| !k.running) {
        if let Some(b) = Budget::of(&ctx.data["threads"][sb]) {
            if b.free() == 0 {
                let which = if b.names.is_empty() { String::new() } else { format!(" ({})", b.names.join(", ")) };
                return Err(format!(
                    "{name} cannot start: {sb} has {} of its {} Claude sessions open{which}, no place is free. Close a thread you no longer need, or raise max_agent_sessions in sbxw.toml.",
                    b.open, b.max
                ));
            }
        }
    }
    let mut args = json!({ "sandbox": sb, "thread": name, "pane": q.args.get("pane").cloned().unwrap_or(json!("spare")) });
    if known.is_none() {
        if checkout {
            args["checkout"] = json!(true);
        } else if let Some(r) = q.s("repo") {
            let r = r.strip_prefix('=').ok_or("repo: `=` then its path")?;
            args["repo"] = json!(r);
        }
        if let Some(m) = q.s("model") {
            if ctx.get("models")["default"].as_str() != Some(m) {
                args["model"] = json!(m);
            }
        }
    }
    let mut u = ui(ctx);
    u["new"] = J::Null;
    u["draft"] = J::Null;
    Ok(vec![set_ui(u), Action::CloseModal, Action::Intent { name: "open_terminal".into(), args }, Action::Refresh("threads")])
}

fn edit_draft(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    let id = q.req("id");
    let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
    if p["state"] != "pending" {
        return Err(format!("the plan of {} is no longer waiting", p["sandbox"].as_str().unwrap_or("?")));
    }
    let mut u = ui(ctx);
    let drafts = obj(&mut u, "drafts");
    let draft = drafts.entry(id.to_string()).or_insert_with(|| model::draft_of(p));
    if q.name == "plan_reset" {
        *draft = model::draft_of(p);
        return Ok(vec![set_ui(u)]);
    }
    if q.name == "plan_variant" {
        draft["variant"] = json!(q.req("variant"));
        return Ok(vec![set_ui(u)]);
    }
    if q.name == "plan_no_tests" {
        draft["no_tests"] = json!(q.b("on").unwrap_or(false));
        return Ok(vec![set_ui(u)]);
    }
    let list = draft["threads"].as_array_mut().ok_or("draft without threads")?;
    if q.name == "plan_add" {
        if list.len() >= 64 {
            return Err("64 threads at most".into());
        }
        list.push(json!({ "name": "", "goal": "", "scope": "" }));
        return Ok(vec![set_ui(u)]);
    }
    let i = q.i("index").unwrap_or(1) as usize - 1;
    if i >= list.len() {
        return Err(format!("no thread {} in the draft", i + 1));
    }
    if q.name == "plan_remove" {
        list.remove(i);
        return Ok(vec![set_ui(u)]);
    }
    let t = &mut list[i];
    let v = q.s("value");
    match q.req("field") {
        "repo" => match v {
            None => {
                t.as_object_mut().unwrap().remove("repo");
            }
            Some(r) => t["repo"] = json!(r.strip_prefix('=').ok_or("repo: `=` then its path")?),
        },
        "model" => match v {
            None => {
                t.as_object_mut().unwrap().remove("model");
            }
            Some(m) => t["model"] = json!(m),
        },
        "effort" => match v {
            None => {
                t.as_object_mut().unwrap().remove("effort");
            }
            // One of the daemon's levels; the daemon checks it again.
            Some(e) if ctx.get("models")["efforts"].as_array().is_some_and(|l| l.iter().any(|x| x == e)) => t["effort"] = json!(e),
            Some(e) => return Err(format!("effort: {e:?} is not one of the levels")),
        },
        f => t[f] = json!(v.unwrap_or("")),
    }
    Ok(vec![set_ui(u)])
}

/// The dialog a plan opens in: the review while the person reviews it
/// (read first, so it shows the drafts and rounds the daemon keeps), the
/// plan dialog otherwise.
fn open_dialog(p: &J) -> Vec<Action> {
    let id = p["id"].as_str().unwrap_or("");
    if model::in_review(p) {
        vec![review_fetch(id), Action::OpenModal { screen: "plan-review".into(), arg: json!(id) }]
    } else {
        vec![Action::OpenModal { screen: "plans".into(), arg: json!(id) }]
    }
}

fn review_fetch(id: &str) -> Action {
    Action::Fetch { key: REVIEW.into(), path: format!("/api/plans/{}/review", enc(id)) }
}

/// The review the core holds (`data.plan_review`, `GET /api/plans/:id/review`).
pub const REVIEW: &str = "plan_review";

/// A remark's call to the daemon: its answer carries the review again.
fn remark_call(id: &str, path: &str, body: J, what: &str, tag: &str) -> Action {
    Action::Call(Call::post(format!("/api/plans/{}{path}", enc(id)), body, what.to_string()).tag(tag).quiet())
}

/// The review's own intents: the version shown, remarks drafted, edited,
/// dropped, the general comment, Ask for changes. Every one checks the plan
/// is the person's to review; the daemon checks it again and its refusal is
/// shown in the dialog as it comes.
fn review_act(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    // A selection's menu hands its screen no argument: the plan is the one
    // its dialog shows.
    let modal = &ctx.data["app"]["modal"];
    let shown = (modal["screen"] == "plan-review").then(|| modal["arg"].as_str()).flatten();
    let id = q.s("id").or(shown).ok_or("No plan review is open.")?;
    let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
    let sb = p["sandbox"].as_str().unwrap_or("?");
    let mut u = ui(ctx);
    if q.name == "plan_review_version" {
        let cur = model::version_n(p);
        let v = q.i("version").unwrap_or(1) as u64;
        if v > cur {
            return Err(format!("the plan of {sb} has no version {v}"));
        }
        let mut out = vec![];
        if v == cur {
            obj(&mut u, "review_version").remove(id);
        } else {
            obj(&mut u, "review_version").insert(id.into(), json!(v));
            if v > 1 {
                out.push(Action::Set { key: "plan_diff".into(), value: J::Null });
                out.push(Action::Fetch { key: "plan_diff".into(), path: format!("/api/plans/{}/diff?from={}&to={v}", enc(id), v - 1) });
            }
        }
        out.insert(0, set_ui(u));
        return Ok(out);
    }
    if q.name == "plan_review_fold" {
        let v = q.i("version").unwrap_or(1) as u64;
        if v > model::version_n(p) {
            return Err(format!("the plan of {sb} has no version {v}"));
        }
        let open = q.b("open").unwrap_or(false);
        let folds = obj(&mut u, "review_open");
        if !folds.get(id).is_some_and(J::is_object) {
            folds.insert(id.into(), json!({}));
        }
        let mine = folds.get_mut(id).and_then(J::as_object_mut).unwrap();
        match q.s("thread") {
            Some(t) => {
                mine.insert(format!("{v}:{t}"), json!(open));
            }
            None => {
                // Expand all, Collapse all: every card of that version, the
                // person's choices on single cards of it replaced.
                let pre = format!("{v}:");
                mine.retain(|k, _| !k.starts_with(&pre));
                mine.insert(format!("{v}:*"), json!(open));
            }
        }
        let mut out = vec![set_ui(u)];
        if let Some(k) = q.s("reveal") {
            if !k.starts_with("pt-") {
                return Err(format!("{k}: not a thread's card"));
            }
            out.push(Action::ScrollIntoView(k.into()));
        }
        return Ok(out);
    }
    if q.name == "plan_remark_cancel" {
        obj(&mut u, "remark_new").remove(id);
        return Ok(vec![set_ui(u)]);
    }
    if p["state"] == "changes_asked" {
        return Err(format!("the plan of {sb} waits for the lead's next version: you asked for changes"));
    }
    if p["state"] != "pending" || p["closed"] == true {
        return Err(format!("the plan of {sb} is no longer waiting"));
    }
    let words = |t: &str| -> Result<String, String> {
        let t = t.trim().to_string();
        if t.chars().count() > model::REMARK_MAX {
            return Err(format!("{} characters: a remark holds {} at most", t.chars().count(), model::REMARK_MAX));
        }
        Ok(t)
    };
    match q.name {
        "plan_remark" => {
            let kind = q.req("kind");
            let mut body = json!({ "kind": kind });
            let mut key = String::new();
            match (q.s("key"), q.s("target")) {
                (Some(k), None) => {
                    let (f, diff) = model::text_field(k).ok_or_else(|| "Select words of the plan itself to remark on them.".to_string())?;
                    body["target"] = json!(model::field_target(p, f).ok_or_else(|| format!("{k}: not a text of this version"))?);
                    let quote = q.s("quote").unwrap_or("");
                    let range = match (q.i("from"), q.i("to")) {
                        (Some(a), Some(b)) if b > a => Some((a as usize, b as usize)),
                        _ => None,
                    };
                    if diff {
                        // Drawn with its changes: the passage as the version holds it.
                        let rv = model::review(ctx.data, id).ok_or("The review is still being read: try again in a moment.")?;
                        let w = model::field_words(&rv["diff"], p, f).ok_or_else(|| format!("{k}: no change to map"))?;
                        let (a, b) = range.ok_or("Select words within one text to remark on a change.")?;
                        let (nf, nt, quote) = model::new_range(&w, a, b).ok_or("These words were removed in this version: select words it holds.")?;
                        body["quote"] = json!(quote);
                        // A Markdown field drawn with its changes shows its
                        // source: the quote is kept, the range would not paint.
                        if !f.markdown() {
                            body["range"] = json!({ "start": nf, "end": nt });
                        }
                    } else {
                        if quote.is_empty() {
                            return Err("Select the words to remark on first.".into());
                        }
                        body["quote"] = json!(quote);
                        if let Some((a, b)) = range {
                            // A plain text's range is checked against the text drawn;
                            // a Markdown block's is the block's own.
                            let ok = f.markdown() || model::field_text(p, f).is_some_and(|t| t.get(a..b) == Some(quote));
                            if ok {
                                body["range"] = json!({ "start": a, "end": b });
                                key = k.to_string();
                            }
                        }
                    }
                }
                (None, Some(t)) => {
                    if !model::valid_target(p, t) {
                        return Err(format!("{t}: not an element of this plan"));
                    }
                    body["target"] = json!(t);
                }
                _ => return Err("plan_remark: a passage (`key`) or an element (`target`), one of them".into()),
            }
            // A remark on a thread unfolds its card, so it is seen with it.
            if let Some(name) = body["target"].as_str().and_then(|t| t.strip_prefix("thread:")) {
                let name = name.split(':').next().unwrap_or(name);
                let v = model::version_n(p);
                let folds = obj(&mut u, "review_open");
                if !folds.get(id).is_some_and(J::is_object) {
                    folds.insert(id.into(), json!({}));
                }
                folds.get_mut(id).and_then(J::as_object_mut).unwrap().insert(format!("{v}:{name}"), json!(true));
            }
            let text = words(q.s("text").unwrap_or(""))?;
            if matches!(kind, "comment" | "replace") && text.is_empty() {
                // The person's words first: the field opens, under the menu's choice.
                let mut open = body.clone();
                open["key"] = json!(key);
                open["label"] = json!(model::target_label(open["target"].as_str().unwrap_or("")));
                obj(&mut u, "remark_new").insert(id.into(), open);
                return Ok(vec![set_ui(u), Action::Focus("rv-new-text".into())]);
            }
            if !text.is_empty() {
                body["text"] = json!(text);
            }
            Ok(vec![set_ui(u), remark_call(id, "/remarks", body, &format!("remark on the plan of {sb}"), &format!("remark:{id}\n{key}"))])
        }
        "plan_remark_save" => {
            let open = u["remark_new"][id].clone();
            if !open.is_object() {
                return Err("No remark is being written.".into());
            }
            let text = words(q.s("text").unwrap_or(""))?;
            if text.is_empty() {
                return Err("Write your words first, or Cancel.".into());
            }
            let key = open["key"].as_str().unwrap_or("").to_string();
            let mut body = json!({ "target": open["target"], "kind": open["kind"], "text": text });
            for k in ["quote", "range"] {
                if !open[k].is_null() {
                    body[k] = open[k].clone();
                }
            }
            Ok(vec![remark_call(id, "/remarks", body, &format!("remark on the plan of {sb}"), &format!("remark:{id}\n{key}"))])
        }
        "plan_remark_edit" => {
            let rid = q.req("remark");
            Ok(vec![remark_call(id, &format!("/remarks/{}", enc(rid)), json!({ "text": words(q.req("text"))? }), &format!("edit remark {rid}"), &format!("remark-edit:{id}"))])
        }
        "plan_remark_drop" => {
            let rid = q.req("remark");
            obj(&mut u, "mark_keys").get_mut(id).and_then(|m| m.as_object_mut()).map(|m| m.remove(rid));
            Ok(vec![set_ui(u), remark_call(id, &format!("/remarks/{}/drop", enc(rid)), json!({}), &format!("delete remark {rid}"), &format!("remark-drop:{id}"))])
        }
        "plan_comment" => {
            let text = words(q.s("text").unwrap_or(""))?;
            let global = model::drafts(ctx.data, p).into_iter().find(|r| r["kind"] == "global");
            match (text.is_empty(), global) {
                (true, Some(g)) => {
                    let rid = g["id"].as_str().unwrap_or("");
                    Ok(vec![remark_call(id, &format!("/remarks/{}/drop", enc(rid)), json!({}), "delete the general comment", &format!("comment:{id}"))])
                }
                (true, None) => Ok(vec![]),
                (false, _) => Ok(vec![remark_call(id, "/remarks", json!({ "target": "global", "kind": "global", "text": text }), "save the general comment", &format!("comment:{id}"))]),
            }
        }
        "plan_ask_changes" => {
            let comment = words(q.s("comment").unwrap_or(""))?;
            let drafts = model::drafts(ctx.data, p);
            let saved = drafts.iter().find(|r| r["kind"] == "global").and_then(|r| r["text"].as_str()).unwrap_or("").to_string();
            let fresh = !comment.is_empty() && comment != saved;
            if drafts.is_empty() && !fresh {
                return Err("No remark to send: write one, or approve or refuse the plan.".into());
            }
            obj(&mut u, "remark_new").remove(id);
            let ask = remark_call(id, "/ask_changes", json!({}), &format!("ask for changes to the plan of {sb}"), &format!("ask:{id}"));
            if fresh {
                // The general comment as the field holds it, saved first; the
                // round is asked for once the daemon has it.
                let save = remark_call(id, "/remarks", json!({ "target": "global", "kind": "global", "text": comment }), "save the general comment", &format!("ask-comment:{id}"));
                return Ok(vec![set_ui(u), save]);
            }
            Ok(vec![set_ui(u), ask])
        }
        other => Err(format!("{other}: not a review intent")),
    }
}

fn check_draft(draft: &J) -> Result<(), String> {
    let list = draft["threads"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return Err("Keep at least one thread, or refuse the plan.".into());
    }
    let mut seen = vec![];
    for t in &list {
        let n = t["name"].as_str().unwrap_or("").trim().to_string();
        if !model::valid_name(&n) {
            return Err(format!("\"{}\": a thread's name is lower-case letters, digits and inner hyphens only. Edit it first.", if n.is_empty() { "Unnamed thread" } else { &n }));
        }
        if t["goal"].as_str().unwrap_or("").trim().is_empty() {
            return Err(format!("{n} has no goal. Edit it first."));
        }
        if seen.contains(&n) {
            return Err(format!("{n} is in the plan twice."));
        }
        seen.push(n);
    }
    Ok(())
}

fn plan_approve(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    let id = q.req("id");
    let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
    if p["state"] == "changes_asked" && p["closed"] != true {
        return Err(format!("the plan of {} waits for the lead's next version: you asked for changes. Refuse it, or wait for that version", p["sandbox"].as_str().unwrap_or("?")));
    }
    if p["state"] != "pending" || p["closed"] == true {
        return Err(format!("the plan of {} is no longer waiting", p["sandbox"].as_str().unwrap_or("?")));
    }
    let draft = ui(ctx)["drafts"][id].clone();
    let draft = if draft.is_object() { draft } else { model::draft_of(p) };
    check_draft(&draft)?;
    approval_note(q)?;
    let sb = p["sandbox"].as_str().unwrap_or("");
    // The sessions open now are read by the core itself, then the dialog is built.
    Ok(vec![Action::Prepare(Box::new(Prepare {
        title: format!("Reading the sessions of {sb}"),
        call: Call::get(format!("{}/threads", sb_path(sb)), format!("read the sessions of {sb}")).timeout(30),
        asked: q.clone(),
        build: approve_build,
    }))])
}

/// The person's note to the lead with an approval, trimmed; `None` when
/// empty. Refused over the daemon's limit, never cut.
fn approval_note(q: &Asked) -> Result<Option<String>, String> {
    let n = q.s("note").unwrap_or("").trim().to_string();
    let len = n.chars().count();
    if len > model::NOTE_MAX {
        return Err(format!("Your note to the lead is {len} characters, over the limit of {}: shorten it.", model::NOTE_MAX));
    }
    Ok(Some(n).filter(|n| !n.is_empty()))
}

/// The approval dialog, from the plan the daemon holds, the draft this file
/// keeps, and the sessions the core just read.
fn approve_build(ctx: &Ctx, q: &Asked, view: &J) -> Result<Confirm, String> {
    let id = q.req("id");
    let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
    let sb = p["sandbox"].as_str().unwrap_or("").to_string();
    let draft = ui(ctx)["drafts"][id].clone();
    let draft = if draft.is_object() { draft } else { model::draft_of(p) };
    check_draft(&draft)?;
    let data = json!({ "threads": { &sb: view } });
    let new = model::new_sessions(&data, &sb, &draft);
    let budget = Budget::of(view);
    if let Some(b) = &budget {
        if b.open + new > b.max {
            return Err(model::ceiling_text(&sb, b, new));
        }
    }
    let shared = draft["variant"] == "shared";
    let models = ctx.get("models");
    let model_label = |m: &str| models["models"].as_array().and_then(|l| l.iter().find(|x| x["id"] == m)).and_then(|x| x["label"].as_str()).unwrap_or(m).to_string();
    let note = approval_note(q)?;
    let mut body = model::approve_body(&draft);
    if let Some(n) = &note {
        body["note"] = json!(n);
    }
    let mut c = Confirm::new(
        format!("Approve the plan of {sb}?"),
        Call::post(format!("/api/plans/{}/approve", enc(id)), body, format!("approve the plan of {sb}")).then(&["plans", "threads"]).tag(&format!("approve:{id}")),
    );
    if let Some(s) = p["summary"].as_str().filter(|s| !s.is_empty()) {
        c = c.line(s.to_string());
    }
    c = c.line(if shared { "Shared: one worktree and one branch for every thread, files claimed on a board." } else { "Split: a worktree and a branch per thread, each merged at the end." });
    if let Some(line) = model::tests_line(p, &draft) {
        c = c.line(line);
    }
    let mut list = String::new();
    for (i, t) in draft["threads"].as_array().into_iter().flatten().enumerate() {
        let m = t["model"].as_str().filter(|m| !m.is_empty()).map(model_label).unwrap_or_else(|| "default model".into());
        let effort = t["effort"].as_str().filter(|e| !e.is_empty()).map(|e| format!(", {e} effort")).unwrap_or_default();
        let repo = t["repo"].as_str().map(|r| format!(", in {}", model::repo_label(Some(r)))).unwrap_or_default();
        list += &format!("{}. {} ({m}{effort}{repo})\n   {}\n", i + 1, t["name"].as_str().unwrap_or(""), model::first_sentence(t["goal"].as_str().unwrap_or("")));
        if let Some(s) = t["scope"].as_str().filter(|s| !s.trim().is_empty()) {
            list += &format!("   Owns: {}\n", s.trim());
        }
    }
    c = c.preview(list.trim_end().to_string(), false);
    let changes = model::draft_changes(p, &draft);
    if !changes.is_empty() {
        c = c.line(format!("Your changes: {}.", changes.join("; ")));
    }
    if let Some(n) = &note {
        c = c.line(format!("Your note to the lead, sent with the approval: {n}"));
    }
    // Remarks written and not sent are dropped by the approval (the person's
    // choice, Q6): said, and ticked before Approve works.
    let drafts = model::drafts(ctx.data, p);
    let saved = drafts.iter().find(|r| r["kind"] == "global").and_then(|r| r["text"].as_str()).unwrap_or("");
    let typed = q.s("comment").map(str::trim).unwrap_or("");
    // A comment typed and not saved is one more, unless a saved one is counted already.
    let unsent = drafts.len() + usize::from(!typed.is_empty() && saved.is_empty());
    if unsent > 0 {
        let what = model::remarks_word(unsent);
        c = c.line(format!("{what} not sent will be dropped: approving sends none of them to the lead. To send them, Cancel and choose Ask for changes."));
        c = c.ack(&format!("Drop {what} not sent"));
    }
    if let Some(b) = &budget {
        let which = if b.names.is_empty() { String::new() } else { format!(" ({})", b.names.join(", ")) };
        c = c.line(format!(
            "Starts {new} new Claude session{}: {sb} has {} of {} open now{which}, {} free.",
            if new == 1 { "" } else { "s" },
            b.open,
            b.max,
            b.free()
        ));
    }
    Ok(c.labels("Approve and start", "Cancel"))
}

fn plan_merge(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    let id = q.req("id");
    let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
    let m = &p["merge"];
    let sb = p["sandbox"].as_str().unwrap_or("");
    // A batch's member has no Merge of its own: the batch's one Merge takes
    // it with the others. The daemon's words on it, as they come.
    if let Some(b) = model::batch_of(p) {
        let why = p["merge_status"]["why_not"].as_str().or(p["merge_status"]["detail"].as_str()).unwrap_or("its merge is the batch's");
        return Err(format!("this plan of {sb} is in batch {b}: {why}"));
    }
    match m["state"].as_str() {
        Some("proposed") | Some("failed") | Some("merged_ci") => {}
        Some("merging") => return Err(format!("the threads of {sb} are being merged")),
        Some("merged") => return Err(format!("the threads of {sb} are merged already")),
        Some("ci_building" | "ci_testing" | "ci_stale" | "ci_failed") => {}
        _ => return Err(format!("the lead of {sb} has proposed no merge")),
    }
    // The daemon's word on it: while it cannot merge, its reason, as it is.
    let status = model::merge_view(p);
    if let Some(v) = status.as_ref().filter(|v| v["can_merge"] != true) {
        let why = v["why_not"].as_str().or(v["detail"].as_str()).unwrap_or("");
        return Err(format!("the merge of {sb} cannot run yet: {why}"));
    }
    // No status (an older daemon, or a list without it): a CI state is
    // refused on what the state alone says, never merged blind.
    if status.is_none() {
        let why = match m["state"].as_str().unwrap_or("") {
            "ci_building" => "sbxw is still building its CI branch; Merge is offered once the plan's tests pass on it",
            "ci_testing" => "the plan's tests are running on its CI branch; Merge is offered when they pass",
            "ci_stale" => "its CI branch waits to be rebuilt on the new main and tested again",
            "ci_failed" => "its CI branch failed to build or its tests failed; the lead has the threads fix it and proposes again",
            "merged_ci" => "sbxw sent no status for this merge, so the tested tip is not known here; read the plan again and retry",
            _ => "",
        };
        if !why.is_empty() {
            return Err(format!("the merge of {sb} cannot run yet: {why}"));
        }
    }
    let ci = status.as_ref().is_some_and(|v| v["ci"] == true) && m["state"] == "merged_ci";
    let shared = p["variant"] == "shared";
    if shared {
        let claims = ctx.get("board")[sb]["claims"].as_array().cloned().unwrap_or_default();
        if !claims.is_empty() {
            let list: Vec<String> = claims.iter().map(|c| format!("{} ({})", c["file"].as_str().unwrap_or("?"), c["owner"].as_str().unwrap_or("?"))).collect();
            return Err(format!("{} still claimed: {}. Merge waits until they are released.", if list.len() == 1 { "1 file is".to_string() } else { format!("{} files are", list.len()) }, list.join(", ")));
        }
    }
    let close = ui(ctx)["merge_close"][id].as_bool().unwrap_or(true);
    let (rows, _) = model::merge_rows(p);
    let done: Vec<&str> = m["results"].as_array().into_iter().flatten().filter(|r| r["ok"] == true).filter_map(|r| r["thread"].as_str()).collect();
    let into = match m["base"].as_str() {
        Some(b) => format!("into {b}"),
        None => "into the branch its repo's main checkout is on".to_string(),
    };
    // A shared plan sends the distillate this dialog shows, as the web UI
    // sends the one its person kept: what is merged is what was read.
    let mut body = json!({ "close_threads": close });
    if shared {
        body["distillate"] = m["distillate"].as_array().cloned().map(J::Array).unwrap_or_else(|| json!([]));
    }
    let mut c = Confirm::new(
        format!("Merge the threads of {sb}?"),
        Call::post(format!("/api/plans/{}/merge", enc(id)), body, format!("merge the threads of {sb}")).then(&["plans", "threads"]).timeout(600).tag(&format!("merge:{id}")),
    );
    let cid = &m["ci"];
    c = c.line(if ci {
        let base = cid["base_branch"].as_str().unwrap_or("main");
        format!(
            "A fast-forward: {base} moves to {}, the tip of {} the plan's tests passed on. Nothing is merged again.",
            cid["tip"].as_str().map(|t| t.chars().take(7).collect::<String>()).unwrap_or_else(|| "?".into()),
            cid["branch"].as_str().unwrap_or("the CI branch")
        )
    } else if shared {
        format!("One branch, sbxw/team-{id}, merged once {into}.")
    } else {
        format!("Each thread's branch, in this order, {into}. A failure stops the run: what follows it is not merged.")
    });
    let order: Vec<String> = if ci {
        let mut l: Vec<String> = cid["merged"].as_array().into_iter().flatten().enumerate().map(|(i, s)| format!("{}. {} (in the CI branch)", i + 1, s["thread"].as_str().unwrap_or("?"))).collect();
        l.extend(cid["skipped"].as_array().into_iter().flatten().map(|k| format!("   {}: nothing to merge, {}", k["thread"].as_str().unwrap_or("?"), k["why"].as_str().unwrap_or(""))));
        l
    } else {
        rows.iter()
            .enumerate()
            .map(|(i, r)| {
                let n = r["name"].as_str().unwrap_or("");
                format!("{}. {n}{}", i + 1, if done.contains(&n) { " (merged already, skipped)" } else { "" })
            })
            .collect()
    };
    c = c.preview(order.join("\n"), false);
    if let Some(n) = m["note"].as_str().filter(|n| !n.is_empty()) {
        c = c.line(format!("The lead's note: {n}"));
    }
    let kept: Vec<String> = m["distillate"].as_array().into_iter().flatten().map(|d| format!("{} {}", if d["kind"] == "warning" { "Warning:" } else { "Decision:" }, d["text"].as_str().unwrap_or(""))).collect();
    if !kept.is_empty() {
        c = c.line(format!("Kept in the sandbox's auto memory with the merge: {}", kept.join(" | ")));
    }
    c = c.line(if close { "Then each merged thread is closed: its session, its worktree and its branch." } else { "The threads stay open after the merge." });
    let c = c.labels(if m["state"] == "failed" { "Retry merge" } else { "Merge" }, "Cancel");
    Ok(vec![review_warned(c, model::review_waiting(p)).into_action()])
}

/// A Merge confirmation, with what the person's diff review adds to it when
/// remarks were sent and not answered (`model::review_waiting`): one more
/// line, the daemon's words, drawn as a warning, and the daemon's label on
/// the confirm button ("Merge anyway"). Added, never removed: every other
/// line, the checks before it and the call are what they were, and Merge is
/// never refused or disabled by a remark. With no such remark, `c` as it is.
fn review_warned(c: Confirm, waiting: Option<(String, Option<String>)>) -> Confirm {
    let Some((line, label)) = waiting else { return c };
    let c = c.warn_line(line);
    match label {
        Some(l) => {
            let cancel = c.cancel.clone();
            c.labels(&l, &cancel)
        }
        None => c,
    }
}

/// Abandon merge: the core's dialog, then the daemon withdraws the merge.
/// Only a merge proposed or failed; while it runs, or once merged, there is
/// nothing to abandon. Nothing is merged, closed or deleted.
fn plan_merge_abandon(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    let id = q.req("id");
    let p = model::plan(ctx.data, id).ok_or_else(|| format!("no plan {id}"))?;
    let sb = p["sandbox"].as_str().unwrap_or("");
    if let Some(b) = model::batch_of(p) {
        return Err(format!("this plan of {sb} is in batch {b}: abandon the batch, which gives up every plan in it"));
    }
    match p["merge"]["state"].as_str() {
        // As the daemon (`PlanBook::abandon_merge`): a CI run tested, waiting
        // or failed may be given up; one being built not yet.
        Some(s) if model::abandonable(s) => {}
        Some("ci_building") => return Err(format!("the CI branch of {sb} is being built: wait a moment, then abandon")),
        Some("merging") => return Err(format!("the threads of {sb} are being merged: wait for the merge to end")),
        Some("merged") => return Err(format!("the threads of {sb} are merged already")),
        Some("abandoned") => return Err(format!("the merge of {sb} is abandoned already")),
        _ => return Err(format!("the lead of {sb} has proposed no merge")),
    }
    let (rows, _) = model::merge_rows(p);
    let names: Vec<&str> = rows.iter().filter_map(|r| r["name"].as_str()).collect();
    let c = Confirm::new(
        "Abandon the proposed merge?",
        Call::post(format!("/api/plans/{}/merge/abandon", enc(id)), json!({}), format!("abandon the merge of {sb}")).then(&["plans", "threads"]).tag(&format!("abandon:{id}")),
    )
    .line("Nothing is merged, and the threads, their branches and worktrees stay as they are. The lead is told.")
    .line(format!("The merge of {sb}: {}.", names.join(", ")))
    .line("Closing a thread stays its own Close. The lead may propose the merge again.");
    Ok(vec![c.labels("Abandon merge", "Cancel").into_action()])
}

/// A batch's one Merge: the core's dialog, with what a plan's CI Merge
/// says (a fast-forward to the tested tip, the order, the lead's note,
/// whether the threads close), for every plan of the batch at once. Whether
/// it may merge is the daemon's word (`status.can_merge`, its `why_not`);
/// the daemon checks it again on the click and its refusal is shown as it
/// comes.
fn batch_merge(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    let id = q.req("id");
    let (sb, b) = model::batch(ctx.data, id).ok_or_else(|| format!("no open batch {id}: read the plans again"))?;
    let v = model::batch_view(b).ok_or_else(|| format!("sbxw sent no status for batch {id}: read the plans again"))?;
    if v["can_merge"] != true {
        let why = v["why_not"].as_str().or(v["detail"].as_str()).unwrap_or("");
        return Err(format!("the batch of {sb} cannot merge yet: {why}"));
    }
    let close = ui(ctx)["merge_close"][id].as_bool().unwrap_or(true);
    let ci = &b["ci"];
    let base = ci["base_branch"].as_str().unwrap_or("main");
    let tip: String = ci["tip"].as_str().map(|t| t.chars().take(7).collect()).unwrap_or_else(|| "?".into());
    let branch = model::clip(ci["branch"].as_str().unwrap_or("the CI branch"), 200);
    let plans: Vec<&J> = v["plans"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let mut c = Confirm::new(
        format!("Merge the batch of {sb}?"),
        Call::post(format!("/api/batches/{}/merge", enc(id)), json!({ "close_threads": close }), format!("merge the batch of {sb}"))
            .then(&["plans", "threads", "batches"])
            .timeout(600)
            .tag(&format!("batch-merge:{id}")),
    );
    c = c.line(format!(
        "A fast-forward: {base} moves to {tip}, the tip of {branch} the tests passed on, for {} at once: all of them or none. Nothing is merged again.",
        if plans.len() == 1 { "1 plan".to_string() } else { format!("{} plans", plans.len()) }
    ));
    let mut order: Vec<String> = v["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| format!("{}. {} (plan {}): {}", t["n"], t["name"].as_str().unwrap_or("?"), t["plan"].as_str().unwrap_or("?"), t["text"].as_str().unwrap_or("")))
        .collect();
    if order.is_empty() {
        order.push("(no thread listed)".into());
    }
    c = c.preview(order.join("\n"), false);
    for p in &plans {
        let s = p["summary"].as_str().filter(|s| !s.is_empty()).map(|s| format!(": {}", model::clip(s, 200))).unwrap_or_default();
        c = c.line(format!("Plan {}{s}", p["id"].as_str().unwrap_or("?")));
    }
    if let Some(n) = v["note"].as_str() {
        c = c.line(format!("The lead's note: {}", model::clip(n, 600)));
    }
    c = c.line(if close { "Then each merged thread is closed: its session, its worktree and its branch." } else { "The threads stay open after the merge." });
    Ok(vec![review_warned(c.labels("Merge batch", "Cancel"), model::batch_review_waiting(ctx.data, b)).into_action()])
}

/// Abandon batch: the core's dialog, then the daemon gives the batch up.
/// Whether it may is the daemon's: it refuses while the batch builds or
/// merges, and its refusal is shown as it comes.
fn batch_abandon(ctx: &Ctx, q: &Asked) -> Result<Vec<Action>, String> {
    let id = q.req("id");
    let (sb, b) = model::batch(ctx.data, id).ok_or_else(|| format!("no open batch {id}: read the plans again"))?;
    let plans: Vec<&str> = b["plans"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()).collect();
    let c = Confirm::new(
        "Abandon the batch?",
        Call::post(format!("/api/batches/{}/abandon", enc(id)), json!({}), format!("abandon the batch of {sb}")).then(&["plans", "threads", "batches"]).tag(&format!("batch-abandon:{id}")),
    )
    .line("Nothing is merged, and the threads, their branches and worktrees stay as they are. The lead is told, for each plan.")
    .line(format!("The batch of {sb}: plans {}.", plans.join(", ")))
    .line("Its CI branch is removed. The lead may propose the plans again, in a batch or each alone.");
    Ok(vec![c.labels("Abandon batch", "Cancel").into_action()])
}

/// The closes this app put to the person (the dialog is up or was answered),
/// by `"sandbox\nthread"`: the `thread-closed` event of such a close is not
/// news here, so it gets no notice. A mark nobody confirmed is forgotten
/// after two minutes.
static ASKED: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

fn asked_here(sb: &str, t: &str) {
    let mut v = ASKED.lock().unwrap();
    v.retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(120));
    v.push((format!("{sb}\n{t}"), std::time::Instant::now()));
}

/// Whether this app asked for that close; the mark is used up.
fn take_asked(sb: &str, t: &str) -> bool {
    let key = format!("{sb}\n{t}");
    let mut v = ASKED.lock().unwrap();
    v.retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(120));
    let n = v.len();
    v.retain(|(k, _)| *k != key);
    v.len() != n
}

/// `thread-closed` `{sandbox, thread}`: the daemon closed a thread for good,
/// whoever asked. Its panes go (every page), the lists are read again, and a
/// quiet notice says so when the close came from elsewhere. A thread this app
/// never showed is ignored; a close it asked for does the same without the
/// notice, and its own answer finds nothing left to close. A pane closed
/// alone sends nothing, so nothing here ever closes a thread.
fn on_event(ctx: &Ctx, name: &str, data: &J) -> Vec<Action> {
    if name != "thread-closed" {
        return vec![];
    }
    let (Some(sb), Some(t)) = (data["sandbox"].as_str(), data["thread"].as_str()) else { return vec![] };
    if !model::valid_name(t) {
        return vec![];
    }
    let mine = take_asked(sb, t);
    let has = |v: &J, k: &str| v[k].as_array().is_some_and(|a| a.iter().any(|x| x["sandbox"] == sb && x["thread"] == t));
    let listed = ctx.data["threads"][sb]["threads"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == t));
    if !(mine || listed || has(&ctx.data["app"], "panes") || has(&ctx.data, "sessions")) {
        return vec![];
    }
    let mut out = vec![Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": sb, "thread": t }) }, Action::Refresh("threads"), Action::Refresh("sessions")];
    if !mine {
        out.insert(0, Action::notice(format!("Thread {t} of {sb} was closed")));
    }
    out
}

/// The close dialog, from what the daemon says closing would lose.
fn close_build(_ctx: &Ctx, q: &Asked, v: &J) -> Result<Confirm, String> {
    let (sb, t) = (q.req("sandbox"), q.req("thread"));
    let st = &v["status"];
    if !st.is_object() {
        return Err(format!("Could not read thread {t}: {}", v["error"].as_str().unwrap_or("no status in the answer")));
    }
    asked_here(sb, t);
    let wt = st["worktree"].as_str().unwrap_or("?");
    let url = format!("{}/threads/{}/close", sb_path(sb), enc(t));
    let what = format!("close {t} of {sb}");
    if st["same_worktree"] == true {
        return Ok(Confirm::new(format!("Close session {t}?"), Call::post(url, json!({ "discard": false, "delete_branch": false }), what).then(&["threads", "sessions"]).tag(&format!("close:{sb}\n{t}")))
            .line(format!("The session stops. It works on the main checkout, which stays as it is: {wt}"))
            .labels("Close session", "Cancel")
            .danger());
    }
    if st["team"].is_string() {
        let line = if st["last"] == true {
            format!("The session stops and leaves its Team plan, which ends with it. The shared worktree is removed if it holds no change and no commit: {wt}")
        } else {
            format!("The session stops and leaves its Team plan. The shared worktree stays for the plan's other threads: {wt}")
        };
        return Ok(Confirm::new(format!("Close thread {t}?"), Call::post(url, json!({ "discard": false, "delete_branch": false }), what).then(&["threads", "sessions", "plans"]).tag(&format!("close:{sb}\n{t}")))
            .line(line)
            .labels("Close thread", "Cancel")
            .danger());
    }
    let dirty = st["dirty"].as_u64().unwrap_or(0);
    let ahead = st["ahead"].as_u64().unwrap_or(0);
    let has_branch = st["has_branch"] == true;
    let (branch, base) = (st["branch"].as_str().unwrap_or("its branch"), st["base"].as_str().unwrap_or("its base"));
    let delete_branch = has_branch && ahead == 0;
    let mut c = Confirm::new(
        format!("Close thread {t}?"),
        Call::post(url, json!({ "discard": dirty > 0, "delete_branch": delete_branch }), what).then(&["threads", "sessions"]).tag(&format!("close:{sb}\n{t}")),
    )
    .line(format!("The session stops and its worktree is removed: {wt}"));
    if dirty > 0 {
        c = c.line(format!("It has {dirty} uncommitted file{}: closing loses {}.", if dirty == 1 { "" } else { "s" }, if dirty == 1 { "it" } else { "them" }));
        c = c.ack(&format!("Discard {dirty} uncommitted file{} in it", if dirty == 1 { "" } else { "s" }));
    }
    if has_branch {
        c = c.line(if delete_branch {
            format!("Branch {branch} is deleted too (nothing in it that {base} lacks).")
        } else {
            format!("Branch {branch} is kept: its {ahead} commit{} not in {base} stay there.", if ahead == 1 { " is" } else { "s are" })
        });
    }
    Ok(c.labels("Close thread", "Cancel").danger())
}

// ---------------------------------------------------------------------------
// Answers

fn refusal(r: &Result<(u16, J), String>) -> Option<String> {
    match r {
        Err(e) => Some(e.clone()),
        Ok((s, v)) if !(200..300).contains(s) || v["ok"] == false => Some(v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {s}"))),
        _ => None,
    }
}

// A plan's threads open no pane on their own (the person's decision for
// team mode, unlike the web UI's `openPlanPanes`): the daemon starts them,
// the sidebar, Board and Threads view list them at once, and a click on a
// row opens its pane (`open_terminal`). A thread the person starts from
// New thread still opens its pane: they asked for that one, now.

/// What the feature kept of a plan's review, once it is settled or replaced.
fn forget_review(u: &mut J, id: &str) {
    for k in ["remark_new", "mark_keys", "review_version", "review_error", "review_open"] {
        obj(u, k).remove(id);
    }
}

fn on_answer(ctx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
    let (kind, rest) = call.tag.split_once(':').unwrap_or((call.tag.as_str(), ""));
    let err = refusal(&r);
    let body = r.as_ref().map(|(_, v)| v.clone()).unwrap_or(J::Null);
    let mut u = ui(ctx);
    match kind {
        "approve" => match err {
            Some(e) => {
                let sb = model::plan(ctx.data, rest).and_then(|p| p["sandbox"].as_str()).unwrap_or("").to_string();
                let text = model::explain_refusal(ctx.data, &sb, &e);
                obj(&mut u, "plan_error").insert(rest.into(), json!(text));
                let screen = if model::plan(ctx.data, rest).is_some_and(model::in_review) { "plan-review" } else { "plans" };
                vec![set_ui(u), Action::OpenModal { screen: screen.into(), arg: json!(rest) }, Action::error(text)]
            }
            None => {
                obj(&mut u, "plan_error").remove(rest);
                obj(&mut u, "drafts").remove(rest);
                forget_review(&mut u, rest);
                let plan = &body["plan"];
                let n = plan["threads"].as_array().map(|a| a.len()).unwrap_or(0);
                vec![set_ui(u), Action::CloseModal, Action::notice(format!("Plan approved: {n} thread{} starting", if n == 1 { "" } else { "s" }))]
            }
        },
        "merge" => {
            let sb = model::plan(ctx.data, rest).and_then(|p| p["sandbox"].as_str()).unwrap_or("").to_string();
            match err {
                Some(e) => {
                    let text = format!("Merge refused: {e}");
                    obj(&mut u, "plan_error").insert(rest.into(), json!(text));
                    vec![set_ui(u), Action::error(text)]
                }
                None => {
                    obj(&mut u, "plan_error").remove(rest);
                    let m = &body["merge"];
                    let mut acts = vec![];
                    let close = u["merge_close"][rest].as_bool().unwrap_or(true);
                    let order: Vec<String> = m["order"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
                    let msg = match m["state"].as_str() {
                        Some("merged") if m["ci"].is_object() => format!("Merged to main: {} fast-forwarded to the tested tip of {}", m["ci"]["base_branch"].as_str().or(m["base"].as_str()).unwrap_or("main"), m["ci"]["branch"].as_str().unwrap_or("the CI branch")),
                        Some("merged") => format!("Merged the threads of {sb}"),
                        _ => {
                            let (_, outcome) = model::merge_rows(&json!({ "merge": m, "threads": [] }));
                            format!("Merge of {sb} stopped: {outcome}")
                        }
                    };
                    if close && m["state"] == "merged" {
                        // Which threads are still there once closed: read again now.
                        obj(&mut u, "merge_check").insert(rest.into(), json!({ "sandbox": sb, "threads": order }));
                        acts.push(Action::Call(Call::get(format!("{}/threads", sb_path(&sb)), "read the threads after the merge").tag(&format!("merge-check:{rest}"))));
                    }
                    let tone = if m["state"] == "merged" { Action::notice(msg) } else { Action::error(msg) };
                    let mut out = vec![set_ui(u), tone];
                    out.extend(acts);
                    out
                }
            }
        }
        "abandon" => {
            let sb = model::plan(ctx.data, rest).and_then(|p| p["sandbox"].as_str()).unwrap_or("").to_string();
            match err {
                Some(e) => {
                    let text = format!("Abandon merge refused: {e}");
                    obj(&mut u, "plan_error").insert(rest.into(), json!(text));
                    vec![set_ui(u), Action::error(text)]
                }
                None => {
                    for k in ["plan_error", "merge_note"] {
                        obj(&mut u, k).remove(rest);
                    }
                    vec![set_ui(u), Action::notice(format!("Abandoned the proposed merge of {sb}: nothing was merged"))]
                }
            }
        }
        // A batch's one Merge: refused in the daemon's words (the batch may
        // have changed: read again), or every plan of it merged to main.
        "batch-merge" => {
            let b = model::batch(ctx.data, rest).map(|(_, b)| b.clone()).unwrap_or_else(|| body["batch"].clone());
            let sb = b["sandbox"].as_str().or(body["batch"]["sandbox"].as_str()).unwrap_or("").to_string();
            match err {
                Some(e) => {
                    let text = format!("Merge refused: {e}");
                    obj(&mut u, "batch_error").insert(rest.into(), json!(text));
                    vec![set_ui(u), Action::error(text), Action::Refresh("batches"), Action::Refresh("plans")]
                }
                None => {
                    obj(&mut u, "batch_error").remove(rest);
                    let nb = &body["batch"];
                    let ci = if nb["ci"].is_object() { &nb["ci"] } else { &b["ci"] };
                    let plans: Vec<String> = nb["order"].as_array().or(b["order"].as_array()).into_iter().flatten().filter_map(|o| o["plan"].as_str().map(str::to_string)).fold(vec![], |mut v, p| {
                        if !v.contains(&p) {
                            v.push(p);
                        }
                        v
                    });
                    let threads: Vec<String> = nb["order"].as_array().or(b["order"].as_array()).into_iter().flatten().filter_map(|o| o["thread"].as_str().map(str::to_string)).collect();
                    let msg = if nb["state"] == "merged" || body["merges"].is_object() {
                        format!(
                            "Merged to main: {} fast-forwarded to the tested tip of {}, for plans {}",
                            ci["base_branch"].as_str().unwrap_or("main"),
                            model::clip(ci["branch"].as_str().unwrap_or("the batch's CI branch"), 200),
                            plans.join(", ")
                        )
                    } else {
                        format!("The batch of {sb} is {}", model::clip(nb["state"].as_str().unwrap_or("?"), 40))
                    };
                    let mut out = vec![];
                    if u["merge_close"][rest].as_bool().unwrap_or(true) && !threads.is_empty() {
                        obj(&mut u, "merge_check").insert(rest.into(), json!({ "sandbox": sb, "threads": threads, "plans": plans }));
                        out.push(Action::Call(Call::get(format!("{}/threads", sb_path(&sb)), "read the threads after the merge").tag(&format!("merge-check:{rest}"))));
                    }
                    out.insert(0, Action::notice(msg));
                    out.insert(0, set_ui(u));
                    out
                }
            }
        }
        "batch-abandon" => {
            let sb = model::batch(ctx.data, rest).and_then(|(_, b)| b["sandbox"].as_str()).or(body["batch"]["sandbox"].as_str()).unwrap_or("").to_string();
            match err {
                Some(e) => {
                    let text = format!("Abandon batch refused: {e}");
                    obj(&mut u, "batch_error").insert(rest.into(), json!(text));
                    vec![set_ui(u), Action::error(text), Action::Refresh("batches")]
                }
                None => {
                    obj(&mut u, "batch_error").remove(rest);
                    vec![set_ui(u), Action::notice(format!("Abandoned the batch of {sb}: nothing was merged; the lead is told"))]
                }
            }
        }
        "merge-check" => {
            let check = u["merge_check"][rest].clone();
            obj(&mut u, "merge_check").remove(rest);
            let listed: Vec<&str> = body["threads"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
            let left: Vec<String> = check["threads"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).filter(|t| listed.contains(t)).map(str::to_string).collect();
            // The panes of the threads closed go, as after a Close.
            let sb = check["sandbox"].as_str().unwrap_or("").to_string();
            let closed: Vec<Action> = check["threads"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t.as_str())
                .filter(|t| !listed.contains(t))
                .map(|t| Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": sb, "thread": t }) })
                .chain([Action::Refresh("threads"), Action::Refresh("sessions")])
                .collect();
            // A batch's check notes it on each of its plans (`plans`), whose
            // dialogs stay once the batch is over.
            let notes: Vec<String> = match check["plans"].as_array() {
                Some(a) => a.iter().filter_map(|p| p.as_str().map(str::to_string)).collect(),
                None => vec![rest.to_string()],
            };
            if left.is_empty() {
                for k in &notes {
                    obj(&mut u, "merge_note").insert(k.clone(), json!("Every merged thread was closed."));
                }
                let mut out = vec![set_ui(u)];
                out.extend(closed);
                out
            } else {
                let text = format!(
                    "Not closed: {}. {} still listed after the merge; the daemon gave the reason to the lead's session. Close {} from the Threads panel to see why.",
                    left.join(", "),
                    if left.len() == 1 { "It is" } else { "They are" },
                    if left.len() == 1 { "it" } else { "them" }
                );
                for k in &notes {
                    obj(&mut u, "merge_note").insert(k.clone(), json!(text));
                }
                let mut out = vec![set_ui(u), Action::error(text)];
                out.extend(closed);
                out
            }
        }
        "close" => {
            let (sb, t) = rest.split_once('\n').unwrap_or((rest, ""));
            take_asked(sb, t);
            match err {
                Some(e) => vec![Action::error(format!("{t} of {sb} was not closed: {e}"))],
                // Its panes go, as panes.js `afterThreadClosed` does.
                None => vec![Action::notice(format!("Closed {t} of {sb}")), Action::Intent { name: "close_panes".into(), args: json!({ "sandbox": sb, "thread": t }) }],
            }
        }
        "refuse" => match err {
            Some(e) => vec![Action::error(format!("Could not refuse the plan: {e}"))],
            None => {
                obj(&mut u, "drafts").remove(rest);
                forget_review(&mut u, rest);
                vec![set_ui(u), Action::CloseModal, Action::notice("Plan refused; the lead is told")]
            }
        },
        "remark" | "remark-edit" | "remark-drop" | "comment" | "ask-comment" => {
            let (id, key) = rest.split_once('\n').unwrap_or((rest, ""));
            if let Some(e) = err {
                obj(&mut u, "review_error").insert(id.into(), json!(e));
                return vec![set_ui(u), Action::error(format!("{}: {e}", call.what))];
            }
            obj(&mut u, "review_error").remove(id);
            if kind == "remark" {
                obj(&mut u, "remark_new").remove(id);
                if let (false, Some(rid)) = (key.is_empty(), body["remark"].as_str()) {
                    let keys = obj(&mut u, "mark_keys");
                    let m = keys.entry(id.to_string()).or_insert_with(|| json!({}));
                    m[rid] = json!(key);
                }
            }
            let mut out = vec![set_ui(u)];
            if body["review"].is_object() {
                out.push(Action::Set { key: REVIEW.into(), value: json!({ "ok": true, "review": body["review"] }) });
            }
            if kind == "ask-comment" {
                // The general comment is saved: now the round.
                let sb = model::plan(ctx.data, id).and_then(|p| p["sandbox"].as_str()).unwrap_or("?").to_string();
                out.push(remark_call(id, "/ask_changes", json!({}), &format!("ask for changes to the plan of {sb}"), &format!("ask:{id}")));
            }
            out
        }
        "ask" => match err {
            Some(e) => {
                obj(&mut u, "review_error").insert(rest.into(), json!(e));
                vec![set_ui(u), Action::error(format!("Could not ask for changes: {e}"))]
            }
            None => {
                obj(&mut u, "review_error").remove(rest);
                obj(&mut u, "remark_new").remove(rest);
                let n = body["round"]["remarks"].as_array().map_or(0, |a| a.len());
                let v = body["round"]["version"].as_u64().unwrap_or(1);
                vec![
                    set_ui(u),
                    Action::Refresh("plans"),
                    review_fetch(rest),
                    Action::notice(format!("Changes asked on v{v}: {} sent to the lead. Nothing starts; the dialog shows v{} when the lead proposes it", model::remarks_word(n), v + 1)),
                ]
            }
        },
        "rc-look" => {
            let (sb, t) = rest.split_once('\n').unwrap_or((rest, ""));
            let t = Some(t).filter(|t| !t.is_empty());
            if let Some(e) = err {
                return vec![Action::error(format!("Remote control: {e}"))];
            }
            obj(&mut u, "remote").insert(rest.into(), json!({ "login": body["login"], "active": body["active"] }));
            let tail = vec![set_ui(u)];
            let mut more = match (body["active"] == true, body["login"].as_str()) {
                (true, _) => vec![Action::notice(format!("Remote control is on for {}", who(sb, t)))],
                (_, Some("helper")) => vec![Action::error(body["advice"].as_str().map(str::to_string).unwrap_or_else(|| "Remote control: an apiKeyHelper outranks the login; recreate this sandbox on sbx 0.50+".into()))],
                (_, Some("missing")) => vec![Action::error("Remote control: not logged in to claude.ai. Run /login in the session, then choose Remote control again.")],
                (_, Some("token")) => vec![Action::Notice {
                    text: format!("Remote control: {sb} is signed in with a setup token, which Remote Control refuses. Click to switch it to a claude.ai login."),
                    error: true,
                    then: Some(("remote_login".into(), json!({ "sandbox": sb, "thread": t }))),
                }],
                _ => vec![Action::Call(
                    Call::post(format!("{}/remote-control", sb_path(sb)), json!({ "thread": t }), format!("Remote control for {}", who(sb, t))).tag(&format!("rc-start:{rest}")),
                )],
            };
            more.splice(0..0, tail);
            more
        }
        "rc-start" => match err {
            Some(e) => vec![Action::error(format!("Remote control: {e}"))],
            None => vec![Action::notice("Remote control starting: it shows on once Claude has connected")],
        },
        "rc-login" => match err {
            Some(e) => vec![Action::error(format!("Remote control: {e}"))],
            None => vec![Action::notice("Finish the login in the session, then choose Remote control again")],
        },
        "lead" => match err {
            Some(e) => vec![Action::error(format!("Team mode for {rest}: {e}"))],
            None => vec![Action::notice(format!("Team mode for {rest}: it turns on once the main session confirms it leads (after its current work, if it is busy)"))],
        },
        "copy-end" => match (err, body["ended"].as_str()) {
            (Some(e), _) => vec![Action::error(format!("The old session of {rest} was not ended: {e}"))],
            (None, Some("ended")) => vec![Action::notice(format!("The old session of {rest} ended"))],
            (None, _) => vec![Action::error(format!("The old session of {rest} was sent the stop signal and still runs 5 seconds later. sbxw did nothing more."))],
        },
        "lead-cancel" => match err {
            Some(e) => vec![Action::error(format!("Cancel Team mode for {rest}: {e}"))],
            None => vec![Action::notice(format!("Team mode for {rest} cancelled"))],
        },
        "interrupt" => match err {
            Some(e) => vec![Action::error(format!("{}: {e}", call.what))],
            None => vec![],
        },
        _ => match err {
            Some(e) => vec![Action::error(format!("{}: {e}", call.what))],
            None if call.notify => vec![Action::notice(format!("{}: done", call.what))],
            None => vec![],
        },
    }
}

/// A plan arrives: its dialog opens (if none is up); a plan approved
/// elsewhere opens its panes; a merge proposed says so.
fn on_data(ctx: &Ctx, key: &str, old: &J, new: &J) -> Vec<Action> {
    let mut out = vec![Action::Set { key: VIEW.into(), value: view(ctx) }];
    if key == "plans" {
        out.extend(plans_changed(ctx, old, new));
    }
    if key == "batches" {
        out.extend(batches_changed(old, new));
    }
    if key == "lead_states" {
        out.extend(lead_fell_back(old, new));
        out.extend(copies_appeared(old, new));
    }
    out
}

/// An old copy of a leading sandbox's main session appeared (the person
/// resumed the lead's conversation in a new terminal while the old one ran
/// on with none): said once, with what to do. Once per copy: the next reads
/// list it already.
fn copies_appeared(old: &J, new: &J) -> Vec<Action> {
    let mut out = vec![];
    for (sb, st) in new.as_object().into_iter().flatten() {
        for c in model::copies_of(st) {
            if model::copies_of(&old[sb.as_str()]).iter().any(|o| o["proc"] == c["proc"]) {
                continue;
            }
            let name = c["name"].as_str().filter(|n| !n.is_empty()).map(|n| format!("\"{n}\", ")).unwrap_or_default();
            let since = crate::feat::board::model::clock(c["since_ms"].as_u64().unwrap_or(0));
            out.push(Action::Notice {
                text: format!(
                    "Two Claude sessions run in {sb}'s main checkout. The one in sbxw's terminal leads; the other ({name}no terminal, since {since} UTC) was told to stop leading. End it with its Old copy button if you no longer need it."
                ),
                error: true,
                then: Some(("session_end_copy".into(), json!({ "sandbox": sb, "proc": c["proc"] }))),
            });
        }
    }
    out
}

/// A lead state that fell back to off with a `reason` (no confirmation in
/// time, the session gone): the reason, once, as a notice. Once only: the
/// next reads find it off already. Nothing at the first read.
fn lead_fell_back(old: &J, new: &J) -> Vec<Action> {
    let Some(was) = old.as_object() else { return vec![] };
    let on = |v: &J| matches!(v["state"].as_str(), Some("waiting" | "activating" | "leading"));
    let mut out = vec![];
    for (sb, before) in was {
        let now = &new[sb.as_str()];
        if !on(before) || on(now) {
            continue;
        }
        if let Some(r) = now["reason"].as_str().filter(|r| !r.trim().is_empty()) {
            let what = if before["state"] == "leading" { "ended" } else { "did not start" };
            out.push(Action::error(format!("Team mode for {sb} {what}: {r}")));
        }
    }
    out
}

/// `data.threads_view`: every sandbox's sessions as [`model::sessions`]
/// says, with the ceiling (`open`, `max`), whether it leads, and its plans
/// (pending, merge) by id, so screens draw what the extras say.
pub fn view(ctx: &Ctx) -> J {
    let mut v = Map::new();
    for s in ctx.get("sandboxes").as_array().into_iter().flatten() {
        let Some(sb) = s["name"].as_str() else { continue };
        let t = &ctx.data["threads"][sb];
        v.insert(
            sb.into(),
            json!({
                "sessions": model::sessions(ctx.data, sb).iter().map(Session::to_json).collect::<Vec<_>>(),
                "open": t["open"], "max": t["max"], "leading": model::leading(ctx.data, sb), "lead": model::team_state(ctx.data, sb),
                "pending": model::pending_plan(ctx.data, sb).map(|p| p["id"].clone()),
                "merge": model::merge_plan(ctx.data, sb).map(|p| p["id"].clone()),
                "merge_line": model::live_merge_plan(ctx.data, sb).and_then(model::merge_line),
                "merges": ctx.get("plans").as_array().into_iter().flatten().filter(|p| p["sandbox"] == sb).filter_map(|p| Some((p["id"].as_str()?.to_string(), model::merge_view(p)?))).collect::<Map<String, J>>(),
                "batches": model::batches(ctx.data, sb)
                    .into_iter()
                    .filter_map(|b| {
                        let mut v = model::batch_view(b)?;
                        // The members' remarks sent and not answered, together: the batch's one Merge takes them all.
                        if let Some((line, _)) = model::batch_review_waiting(ctx.data, b) {
                            v["review_unanswered_line"] = json!(line);
                        }
                        Some((b["id"].as_str()?.to_string(), v))
                    })
                    .collect::<Map<String, J>>(),
                "batch_line": model::batch_line(ctx.data, sb),
                // The person's diff review, by plan id: Review the diff, the round line, the remarks waiting.
                "reviews": ctx.get("plans").as_array().into_iter().flatten().filter(|p| p["sandbox"] == sb).filter_map(|p| Some((p["id"].as_str()?.to_string(), model::review_view(p)?))).collect::<Map<String, J>>(),
            }),
        );
    }
    J::Object(v)
}

pub const VIEW: &str = "threads_view";

/// The `lead` extra's labels, one per team state (shell/bar.rs reads the
/// in-between ones as the word the name pill shows after the name).
pub const TEAM_ON: &str = "Team on";
pub const TEAM_OFF: &str = "Team";
pub const TEAM_WAITING: &str = "waits for idle";
pub const TEAM_STARTING: &str = "starting";
pub const TEAM_UNLED: &str = "Plan without lead";

/// A batch's news, once each, in the daemon's words: a new one building is
/// news (nothing to do yet); Merged to CI (its one Merge offered) and CI
/// failed open the dialog of its first plan, which draws the batch. A
/// sandbox's first read says nothing. A member plan's own news is not said
/// (`plans_changed`): the batch's is.
fn batches_changed(old: &J, new: &J) -> Vec<Action> {
    let mut out = vec![];
    for (sb, v) in new.as_object().into_iter().flatten() {
        let before = &old[sb.as_str()];
        if !before["batches"].is_array() {
            continue;
        }
        for b in v["batches"].as_array().into_iter().flatten() {
            let (Some(id), Some(state)) = (b["id"].as_str(), b["state"].as_str()) else { continue };
            let prev = before["batches"].as_array().and_then(|a| a.iter().find(|x| x["id"] == id));
            let plans: Vec<&str> = b["plans"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()).collect();
            let first = plans.first().map(|p| json!({ "id": p }));
            match prev {
                None if state == "building" => out.push(Action::Notice {
                    text: format!("Batch CI started for {sb}: plans {} in one CI branch, tested once; its one Merge is offered when the tests pass", plans.join(", ")),
                    error: false,
                    then: None,
                }),
                Some(x) if x["state"] == state => {}
                _ => {
                    let Some(v) = model::batch_view(b) else { continue };
                    let line = format!("{} for {sb}: {}", v["word"].as_str().unwrap_or(""), v["detail"].as_str().unwrap_or(""));
                    let then = first.clone().map(|a| ("plan_review".to_string(), a));
                    match state {
                        "passed" => out.push(Action::Notice { text: line, error: false, then }),
                        "failed" => out.push(Action::Notice { text: line, error: true, then }),
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

fn plans_changed(ctx: &Ctx, old: &J, new: &J) -> Vec<Action> {
    let seed = old.is_null();
    let mut u = ui(ctx);
    let mut out = vec![];
    let mut changed = false;
    let mut modal_up = !ctx.data["app"]["modal"].is_null();
    for p in new.as_array().into_iter().flatten() {
        let Some(id) = p["id"].as_str() else { continue };
        let prev = old.as_array().and_then(|a| a.iter().find(|x| x["id"] == id));
        let sb = p["sandbox"].as_str().unwrap_or("");
        // The lead's next version of a plan whose changes were asked: the
        // person's edits were on the version before, so the draft starts
        // again from this one, and so does what the review kept of it.
        let new_version = prev.is_some_and(|x| model::version_n(x) != model::version_n(p));
        if new_version {
            obj(&mut u, "drafts").insert(id.into(), model::draft_of(p));
            forget_review(&mut u, id);
            changed = true;
        }
        if p["state"] == "pending" && p["closed"] != true && (prev.is_none() || new_version) {
            if !u["drafts"][id].is_object() {
                obj(&mut u, "drafts").insert(id.into(), model::draft_of(p));
                changed = true;
            }
            if !modal_up {
                modal_up = true;
                u["repos_for"] = json!(sb);
                changed = true;
                out.push(Action::Set { key: "thread_repos".into(), value: J::Null });
                out.push(Action::Fetch { key: "thread_repos".into(), path: format!("{}/repos", sb_path(sb)) });
                out.extend(open_dialog(p));
            } else if new_version && !(ctx.data["app"]["modal"]["screen"] == "plan-review" && ctx.data["app"]["modal"]["arg"] == id) {
                let text = format!("The lead of {sb} proposes v{} of its plan", model::version_n(p));
                out.push(Action::Notice { text, error: false, then: Some(("plan_review".into(), json!({ "id": id }))) });
            }
        }
        // The review shown (or about to be) follows the plan: read again
        // whenever the daemon's plan changed (a draft, a round, a version).
        let shown = ctx.data["app"]["modal"]["screen"] == "plan-review" && ctx.data["app"]["modal"]["arg"] == id;
        let held = model::review(ctx.data, id).is_some();
        if (held && prev != Some(p)) || (shown && !held) {
            out.push(review_fetch(id));
        }
        // A new proposal: the first, a late one after a merge, or one that
        // replaces the proposal before it (another order). The words of the
        // merge before it (its refusal, what was closed) are not this one's.
        // A CI proposal starts building at once (`ci_building`, a first build):
        // new unless the run before was already at work (a restart rebuilds it).
        let proposed = |x: &J| x["merge"]["state"] == "proposed";
        let ci_new = |x: &J| x["merge"]["state"] == "ci_building" && x["merge"]["ci"]["rebuilt_because"].is_null();
        let ci_at_work = |x: &J| matches!(x["merge"]["state"].as_str(), Some("ci_building" | "ci_testing" | "ci_stale" | "merged_ci"));
        let new_ci = ci_new(p) && prev.is_some_and(|x| !ci_at_work(x) || x["merge"]["order"] != p["merge"]["order"]);
        let new_proposal = new_ci || (proposed(p) && prev.is_some_and(|x| !proposed(x) || x["merge"]["order"] != p["merge"]["order"]));
        // A batch's member: its news is the batch's (`batches_changed`).
        let member = model::batch_of(p).is_some();
        if !seed && new_proposal && !member {
            for k in ["merge_note", "plan_error"] {
                if obj(&mut u, k).remove(id).is_some() {
                    changed = true;
                }
            }
            // A CI start is news, nothing to do yet: no follow-up, so the
            // shell draws it as information, not as an offer (`notice_kind`).
            // The invitation to merge is the `merged_ci` notice below.
            if new_ci {
                let text = format!("CI started for {sb}: sbxw builds the CI branch and runs the plan's tests; Merge is offered when they pass");
                out.push(Action::Notice { text, error: false, then: None });
            } else {
                let text = format!("The lead of {sb} proposes merging its threads");
                out.push(Action::Notice { text, error: false, then: Some(("plan_review".into(), json!({ "id": id }))) });
            }
        }
        // The CI run's two ends the person waits for: Merge offered, or failed.
        let st = |x: &J| x["merge"]["state"].as_str().unwrap_or("").to_string();
        if !seed && !member && prev.is_some_and(|x| st(x) != st(p)) {
            if let Some(v) = model::merge_view(p).filter(|v| v["ci"] == true) {
                let line = format!("{} for {sb}: {}", v["word"].as_str().unwrap_or(""), v["detail"].as_str().unwrap_or(""));
                match st(p).as_str() {
                    "merged_ci" => out.push(Action::Notice { text: line, error: false, then: Some(("plan_review".into(), json!({ "id": id }))) }),
                    "ci_failed" => out.push(Action::Notice { text: line, error: true, then: Some(("plan_review".into(), json!({ "id": id }))) }),
                    _ => {}
                }
            }
        }
    }
    if changed {
        out.insert(0, set_ui(u));
    }
    out
}

// ---------------------------------------------------------------------------
// Extras

fn extra(place: Place, id: &str, label: &str, icon: Option<&str>, tone: &str, help: &str, intent: Option<(&str, J)>) -> Extra {
    Extra { place, id: id.into(), label: label.into(), icon: icon.map(str::to_string), tone: tone.into(), help: help.into(), count: None, intent: intent.map(|(n, a)| (n.to_string(), a)) }
}

fn extras(ctx: &Ctx) -> Vec<Extra> {
    let mut out = vec![];
    let u = ui(ctx);
    let mut waiting = vec![];
    for s in ctx.get("sandboxes").as_array().into_iter().flatten() {
        let Some(sb) = s["name"].as_str() else { continue };
        let up = s["status"] == "running";
        // An agent with no threads (the row's `unsupported`) holds its main
        // session alone: no row under the sandbox, no count on its card and
        // no Threads entry, whatever threads the data lists for it (two
        // sandboxes on one workspace see the same worktrees).
        let no_threads = crate::feat::lacks(s, "threads");
        let mut list: Vec<Session> = model::sessions(ctx.data, sb);
        if no_threads {
            list.retain(|x| x.thread.is_none());
        }
        let threads = list.len().saturating_sub(1);
        // Rows under the sandbox: once there is a second session to tell apart.
        if threads > 0 {
            for x in &list {
                let id = x.thread.clone().unwrap_or_else(|| "main".into());
                let glyph = match (&x.thread, x.kind.as_str()) {
                    (None, _) => "✦",
                    (_, "same") => "✦",
                    _ => "⑂",
                };
                let word = x.word();
                let label = if word.is_empty() { format!("{glyph} {}", x.label()) } else { format!("{glyph} {} · {word}", x.label()) };
                let help = match (&x.thread, pane_of(ctx, sb, x.thread.as_deref())) {
                    (_, Some(p)) => format!("In pane {p}"),
                    (None, None) => "Show the main session".into(),
                    (Some(t), None) if x.running => format!("Show {t}"),
                    (Some(t), None) if x.kind == "same" => format!("Start {t} again: a fresh conversation in the main checkout"),
                    (Some(t), None) => format!("Start {t} again: its worktree is kept, its session had stopped"),
                };
                let mut args = json!({ "sandbox": sb, "pane": "focused" });
                if let Some(t) = &x.thread {
                    args["thread"] = json!(t);
                }
                let _ = &help;
                let mut e = extra(on_rows(sb), &id, &label, None, x.tone(), "", Some(("open_terminal", args)));
                if let Some(p) = pane_of(ctx, sb, x.thread.as_deref()) {
                    e.count = Some(p);
                }
                out.push(e);
            }
        }
        if !no_threads {
            let wants = list.iter().filter(|x| x.state == "wants").count();
            let mut e = extra(
                Place::Sandbox(sb.into()),
                "threads",
                "⑂",
                None,
                if wants > 0 { "amber" } else { "muted" },
                if wants > 0 { "A session waits for you: open the Threads panel" } else { "Threads, plans and worktrees of this sandbox" },
                Some(("threads_show", json!({ "sandbox": sb }))),
            );
            if threads > 0 {
                e.count = Some(threads as u64);
            }
            out.push(e);
        }
        if let Some(p) = model::pending_plan(ctx.data, sb) {
            let id = p["id"].as_str().unwrap_or("");
            waiting.push(id.to_string());
            out.push(extra(on_session(sb, None), "plan", "Review plan", Some("flag"), "amber", "This lead's plan waits for you", Some(("plan_review", json!({ "id": id })))));
        } else if let Some(p) = model::changes_asked_plan(ctx.data, sb) {
            // Not the person's turn: said quietly, the review one click away.
            let help = format!("You asked for changes to v{}: waiting for the lead's next version. Click to see the plan and your remarks", model::version_n(p));
            out.push(extra(on_session(sb, None), "plan", "Changes asked", Some("flag"), "blue", &help, Some(("plan_review", json!({ "id": p["id"] })))));
        }
        if let Some(p) = model::merge_plan(ctx.data, sb) {
            let label = match p["merge"]["state"].as_str() {
                Some("merging") => "Merging…",
                Some("failed") => "Retry merge",
                _ => "Merge",
            };
            // Merged to CI: the daemon's line on it (the tested tip Merge fast-forwards to).
            let help = match model::merge_view(p) {
                Some(v) if v["ci"] == true => format!("{}: {}", v["word"].as_str().unwrap_or(""), v["detail"].as_str().unwrap_or("")),
                _ => "This lead's threads are reviewed and ready to merge".to_string(),
            };
            out.push(extra(on_session(sb, None), "merge", label, Some("check"), "green", &help, Some(("plan_review", json!({ "id": p["id"] })))));
        } else if let Some(l) = model::batch_line(ctx.data, sb).filter(|l| l["can_merge"] == true) {
            // A batch Merged to CI: its one Merge, in the dialog of its first plan.
            let help = format!("{}: {}", l["word"].as_str().unwrap_or(""), l["detail"].as_str().unwrap_or(""));
            out.push(extra(on_session(sb, None), "merge", "Merge batch", Some("check"), "green", &help, Some(("plan_review", json!({ "id": l["plan"] })))));
        }
        if !up {
            continue;
        }
        // The main session's pane bar: the name pill carries the team state
        // (shell/bar.rs `take_team`): "Team on" only for a session that
        // really leads; the in-between states say what they wait for.
        let cancel = || Some(("lead_cancel", json!({ "sandbox": sb })));
        // An agent with no team mode (the row's `unsupported`): no control,
        // the name pill stays a plain name.
        let team = !crate::feat::lacks(s, "lead");
        out.extend(team.then(|| match model::team_state(ctx.data, sb) {
            "leading" => extra(on_session(sb, None), "lead", TEAM_ON, Some("people"), "purple", "Team mode: this session plans threads and follows them. Click to end it", Some(("lead_end", json!({ "sandbox": sb })))),
            "waiting" => extra(on_session(sb, None), "lead", TEAM_WAITING, Some("people"), "blue", "The agent is busy: lead mode starts when it is idle. Click to cancel", cancel()),
            "activating" => extra(on_session(sb, None), "lead", TEAM_STARTING, Some("people"), "blue", "Lead mode is starting: waiting for the session to confirm it leads. Click to cancel", cancel()),
            "unled" => extra(on_session(sb, None), "lead", TEAM_UNLED, Some("people"), "amber", "A plan is under way and no session leads it. Click to resume lead: the main session takes the open plans back", Some(("lead_start", json!({ "sandbox": sb })))),
            _ => extra(on_session(sb, None), "lead", TEAM_OFF, Some("people"), "muted", "Team mode: make this session plan the work into threads, have you approve the plan, and follow them", Some(("lead_start", json!({ "sandbox": sb })))),
        }));
        // Old copies of the lead's session, with no terminal: shown, each
        // with the dialog that ends it.
        for c in model::old_copies(ctx.data, sb) {
            let name = c["name"].as_str().filter(|n| !n.is_empty()).map(|n| format!(" \"{n}\"")).unwrap_or_default();
            out.push(extra(
                on_session(sb, None),
                "lead_copy",
                "Old copy",
                Some("flag"),
                "amber",
                &format!("Another Claude session{name} runs this conversation with no terminal. It does not lead (it was told so). Click to end it"),
                Some(("session_end_copy", json!({ "sandbox": sb, "proc": c["proc"] }))),
            ));
        }
        // Each session's own controls.
        for x in list.iter().filter(|x| x.running || x.thread.is_none()) {
            let t = x.thread.as_deref();
            let mut args = json!({ "sandbox": sb });
            if let Some(t) = t {
                args["thread"] = json!(t);
            }
            if let Some(m) = &x.model {
                let label = ctx.get("models")["models"].as_array().and_then(|l| l.iter().find(|y| y["id"] == m.as_str())).and_then(|y| y["label"].as_str()).unwrap_or(m);
                out.push(extra(on_session(sb, t), "model", label, None, "muted", &format!("This session runs {m}"), None));
            }
            if t.is_some() && !x.word().is_empty() {
                let help = if x.summary.is_empty() { format!("{}: {}", x.label(), x.word()) } else { x.summary.clone() };
                out.push(extra(on_session(sb, t), "state", x.word(), None, x.tone(), &help, None));
            }
            // Named by the row's label ("Codex"); today's words for a row with none. Text, clipped.
            let who = s["agent_label"].as_str().map(str::trim).filter(|l| !l.is_empty()).map(|l| model::clip(l, 40)).unwrap_or_else(|| "Claude Code".into());
            out.push(extra(on_session(sb, t), "interrupt", "Esc", Some("stop"), "muted", &format!("Interrupt: sends Escape, {who} stops what it is doing"), Some(("session_interrupt", args.clone()))));
            let on = u["remote"][skey(sb, t)]["active"] == true;
            // Not drawn for an agent with no Remote Control.
            out.extend((!crate::feat::lacks(s, "remote_control")).then(|| extra(
                on_session(sb, t),
                "remote",
                if on { "Remote on" } else { "Remote" },
                Some("remote"),
                if on { "green" } else { "muted" },
                if on { "Reachable from claude.ai: turn off with /remote-control in the session" } else { "Remote control: drive this session from claude.ai/code or the Claude app" },
                Some(("remote_control", args.clone())),
            )));
            if let Some(t) = t {
                let (label, help) = if x.kind == "same" { ("Close session", "Close this session: stop it; the main checkout stays as it is") } else { ("Close thread", "Close this thread: stop it, remove its worktree, and its branch") };
                out.push(extra(on_session(sb, Some(t)), "close", label, Some("close"), "red", help, Some(("thread_close", json!({ "sandbox": sb, "thread": t })))));
            }
        }
        if no_threads {
            continue;
        }
        out.push(extra(on_session(sb, None), "threads", "Threads", Some("threads"), "muted", "Every session of this sandbox; open a new thread", Some(("threads_show", json!({ "sandbox": sb })))));
    }
    if let Some(id) = waiting.first() {
        let mut e = extra(Place::Topbar, "plan", "Plan waiting", Some("flag"), "amber", "A lead's plan waits for your approval", Some(("plan_review", json!({ "id": id }))));
        if waiting.len() > 1 {
            e.count = Some(waiting.len() as u64);
        }
        out.push(e);
    }
    out
}
