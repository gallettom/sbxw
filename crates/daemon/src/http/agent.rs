//! The agent listener: what a sandbox may call, and nothing else.
//!
//! Every handler takes [`Agent`]: the sandbox proven by its token. A `from` in
//! a body (older relay tools still send one) is ignored; identity is never a
//! caller-filled field.

use super::error::{ok, ok_with, ApiError, ApiResult};
use super::guard::Agent;
use crate::app::App;
use crate::svc::lead::Caller;
use crate::svc::relay::wait_bound;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use sbxw_core::agents::{CostReport, ModelReport};
use sbxw_core::plans::{BatchThread, DistillItem, PlanThread, ThreadState, Variant};
use sbxw_core::relay::{agent_view, agent_view_part, RelayKind};
use sbxw_core::usage::Reading;
use sbxw_core::{SandboxRef, ThreadName};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type S = State<Arc<App>>;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/hook", post(hook))
        .route("/api/hook/inbox_ack", post(inbox_ack))
        .route(
            "/api/hook/history",
            post(hook_history).layer(axum::extract::DefaultBodyLimit::max(sbxw_core::history::limits::POST_MAX_BYTES)),
        )
        .route("/api/agent/report", post(agent_report).layer(axum::extract::DefaultBodyLimit::max(REPORT_MAX_BYTES)))
        .route("/api/usage", post(usage))
        .route("/api/relay/ask", post(ask))
        .route("/api/relay/shot", post(shot))
        .route("/api/relay/questions", post(questions))
        .route("/api/relay/open", post(open))
        .route("/api/relay/wait", post(wait))
        .route("/api/relay/ack", post(ack))
        .route("/api/relay/reply", post(reply))
        .route("/api/relay/show", post(show))
        .route("/api/plans/propose", post(propose))
        .route("/api/plans/wait", post(plan_wait))
        .route("/api/plans/status", post(plan_status))
        .route("/api/plans/remarks", post(plan_remarks))
        .route("/api/plans/revise", post(plan_revise))
        .route("/api/plans/propose_merge", post(propose_merge))
        .route("/api/plans/review_read", post(review_read))
        .route("/api/plans/review_answer", post(review_answer))
        .route("/api/plans/propose_batch", post(propose_batch))
        .route("/api/plans/report", post(report))
        .route("/api/plans/mark_done", post(mark_done))
        .route("/api/lead/ack", post(lead_ack))
        .route("/api/tests/run", post(tests_run))
        .route("/api/tests/check", post(tests_check))
        .route("/api/tests/list", post(tests_list))
        .route("/api/sandboxes/:name/codemap/done", post(codemap_done))
        .merge(super::board::agent_routes())
        .merge(super::jarvis::agent_routes())
        .merge(super::mac::agent_routes())
        .merge(super::browser::agent_routes())
        .merge(super::canvas::agent_routes())
        .merge(super::tickets::agent_routes())
}

/// Answered with what the hook should print: on a thread's Bash call that
/// is its plan's whole test command, a deny; on a call of the lead's own
/// session that would change the project, a deny; otherwise what sbxw holds for
/// the session as context (svc::inbox: its inbox on PostToolUse,
/// UserPromptSubmit, SessionStart and, as the reason to go on, Stop; the
/// lead's instructions on a new conversation; a low-battery note for a
/// Remote Control session's prompt). The inbox part (`sbxw_inbox`) is not
/// printed: it tells the hook what to acknowledge. Empty otherwise: a hook
/// printing nothing changes nothing.
async fn hook(State(app): S, Agent(me): Agent, Json(body): Json<Value>) -> Json<Value> {
    use crate::svc::session_context::CONTEXT_MAX_CHARS;
    // A thread about to run its plan's whole test command is sent to the
    // queue (svc::testq). The hook prints this answer; a daemon that does
    // not answer within the hook's limit lets the command run.
    // The lead's own session changes nothing in the project (svc::lead).
    let refused = app.tests_gate(&me, &body).or_else(|| app.lead_gate(&me, &body));
    let event = body["hook_event_name"].as_str().unwrap_or("").to_string();
    let ev = body.clone();
    app.ingest_hook(&me, body);
    app.inbox_hook_seen(&me, &ev);
    if let Some(reason) = refused {
        return Json(json!({
            "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason }
        }));
    }
    let mut pieces = vec![];
    // A new conversation is given what sbxw holds for it (svc::session_context).
    if event == "SessionStart" {
        pieces.extend(app.session_start_context(&me, &ev));
    }
    if event == "UserPromptSubmit" {
        pieces.extend(app.battery_notice(&me));
    }
    // What is left of the context the harness keeps whole, for the inbox.
    let used: usize = pieces.iter().map(|p: &String| p.chars().count() + 2).sum();
    let inbox = app.inbox_offer(&me, &ev, CONTEXT_MAX_CHARS.saturating_sub(used));
    Json(crate::svc::inbox::hook_answer(&event, pieces, inbox))
}

#[derive(Deserialize)]
struct InboxAckBody {
    session_id: String,
    #[serde(default)]
    ids: Vec<String>,
}

/// The status hook printed these inbox messages for its session: they
/// leave the inbox. Only messages of the token's sandbox last offered to
/// that session; anything else is left as it was.
async fn inbox_ack(State(app): S, Agent(me): Agent, Json(b): Json<InboxAckBody>) -> Json<Value> {
    let ids: Vec<String> = b.ids.into_iter().take(sbxw_core::inbox::MAX_PER_RECIPIENT).collect();
    let n = app.inbox_ack(&me, b.session_id.trim(), &ids);
    Json(json!({ "ok": true, "acked": n }))
}

/// The status hook's summarised transcript tail, for its own session (the
/// sandbox is the token's). 200 `{next}`: accepted up to that byte offset;
/// 409 `{next}`: out of step, start again from there (0: from the tail, with
/// `reset`); 413: too large (also past the body limit).
async fn hook_history(State(app): S, Agent(me): Agent, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
    use crate::svc::history::PostError;
    use sbxw_core::history::Posted;
    match app.history_post(&me, &body) {
        Ok(Posted::Accepted { next, .. }) => (StatusCode::OK, Json(json!({ "ok": true, "next": next }))),
        Ok(Posted::OutOfStep { next }) => (StatusCode::CONFLICT, Json(json!({ "ok": false, "next": next }))),
        Err(PostError::TooLarge) => (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({ "ok": false, "error": "too many items" }))),
        Err(PostError::NoSession) => (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "no session_id" }))),
    }
}

/// The largest report body: a reply is cut to 4000 characters once read.
const REPORT_MAX_BYTES: usize = 256 * 1024;

/// What a session of an agent without hooks reports of itself (Codex: the
/// follow program sbxw installs). A closed shape: `{agent, session_id,
/// event, cwd, model, effort, title, reply, at_ms}`, unknown keys ignored,
/// an unknown agent or event refused (400), and a sandbox whose agent is
/// not the reporting kind refused (403): Claude Code's sessions are told by
/// its hooks alone. It answers `{ok: true}` and carries no decision: no
/// deny, no inbox, no context, which is why it is not `/api/hook`. `at_ms`
/// is accepted and not used: the daemon stamps arrival, as for hooks.
async fn agent_report(State(app): S, Agent(me): Agent, Json(body): Json<Value>) -> ApiResult {
    use sbxw_core::agent_kind::AgentKind;
    use sbxw_core::agents::{Report, ReportEvent};
    let text = |k: &str| body.get(k).and_then(Value::as_str);
    let kind = AgentKind::parse(text("agent").unwrap_or("")).map_err(|e| ApiError::bad(e.to_string()))?;
    if !kind.reports_by_program() {
        return Err(ApiError::bad(format!("{} reports through its hooks, not here", kind.label())));
    }
    let event = text("event").and_then(ReportEvent::parse).ok_or_else(|| ApiError::bad(format!("event: expected one of {}", ReportEvent::ALL.map(ReportEvent::as_str).join(", "))))?;
    let session_id = text("session_id").map(str::trim).unwrap_or("");
    if session_id.is_empty() || session_id.len() > 128 {
        return Err(ApiError::bad("no session_id"));
    }
    if app.kind_of(&me) != Some(kind) {
        return Err(ApiError::forbidden(format!("'{me}' is not a {} sandbox", kind.label())));
    }
    let report = Report { session_id, event, cwd: text("cwd"), model: text("model"), effort: text("effort"), title: text("title"), reply: text("reply") };
    app.ingest_report(&me, kind, &report);
    Ok(ok())
}

/// What the status line POSTs: the account's usage windows and, from a
/// script that knows them, the reporting session and the model it runs.
#[derive(Deserialize)]
struct UsageBody {
    #[serde(flatten)]
    reading: Reading,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    model_name: Option<String>,
    /// The session's `cost` object, flattened: dollars, wall-clock time and
    /// lines changed so far (see `SessionInfo::cost_usd`).
    #[serde(default)]
    cost_usd: Option<f64>,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    lines_added: Option<u64>,
    #[serde(default)]
    lines_removed: Option<u64>,
    /// The sandbox's own counters, raw: the first line of its `/proc/stat`,
    /// its core count, its `/proc/meminfo` `MemTotal` and `MemAvailable`
    /// lines (see `sbxw_core::stats`).
    #[serde(default)]
    proc_stat_cpu: Option<String>,
    #[serde(default)]
    cpu_cores: Option<u32>,
    #[serde(default)]
    proc_meminfo: Option<String>,
}

/// A raw counter line is short: anything past 512 bytes is not one.
fn clip512(s: Option<&str>) -> Option<&str> {
    s.map(|s| s.get(..s.len().min(512)).unwrap_or(""))
}

async fn usage(State(app): S, Agent(me): Agent, Json(b): Json<UsageBody>) -> StatusCode {
    let model = ModelReport::new(b.model.as_deref(), b.model_name.as_deref());
    let cost = CostReport::new(b.cost_usd, b.duration_ms, b.lines_added, b.lines_removed);
    app.report_session(&me, b.session_id.as_deref().unwrap_or(""), model, cost);
    app.report_sandbox_stats(&me, clip512(b.proc_stat_cpu.as_deref()), b.cpu_cores, clip512(b.proc_meminfo.as_deref()));
    app.report_usage(b.reading);
    StatusCode::OK
}

fn thread_of(raw: Option<String>) -> Result<Option<ThreadName>, ApiError> {
    Ok(raw.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).map(|t| ThreadName::parse(&t)).transpose()?)
}

#[derive(Deserialize)]
struct AskBody {
    #[serde(default)]
    thread: Option<String>,
    question: String,
    #[serde(default)]
    timeout: Option<u64>,
}

/// The request routes of a relay client from before `open` and `wait`
/// were two steps: open, park, answer once. Kept for a sandbox whose relay
/// files `sbxw up` has not refreshed; its caller has the outcome once it is
/// returned (it cannot acknowledge).
async fn open_and_park(app: Arc<App>, me: SandboxRef, b: AskBody, kind: RelayKind) -> ApiResult {
    let thread = thread_of(b.thread)?;
    let req = app.relay_open(&me, thread.as_ref(), kind, &b.question)?;
    let got = app.relay_wait_as(&req.id, &me, Some(thread.as_ref()), false, wait_bound(b.timeout)).await?;
    Ok(Json(agent_view(&got)))
}

async fn ask(State(app): S, Agent(me): Agent, Json(b): Json<AskBody>) -> ApiResult {
    open_and_park(app, me, b, RelayKind::Question).await
}

async fn shot(State(app): S, Agent(me): Agent, Json(b): Json<AskBody>) -> ApiResult {
    open_and_park(app, me, b, RelayKind::Screenshot).await
}

/// Questions for the person (a /grill-me round), answered in the relay dialog.
async fn questions(State(app): S, Agent(me): Agent, Json(b): Json<AskBody>) -> ApiResult {
    open_and_park(app, me, b, RelayKind::Ask).await
}

#[derive(Deserialize)]
struct OpenBody {
    kind: RelayKind,
    #[serde(default)]
    thread: Option<String>,
    question: String,
    /// Made by the relay server for one tool call: an open retried with it
    /// answers the same request.
    #[serde(default)]
    client_key: Option<String>,
    /// `ask_user_questions`' ticket ("T-14"), checked by the daemon.
    #[serde(default)]
    ticket: Option<serde_json::Value>,
    /// Its questions (title, question), for the text offered to publish.
    #[serde(default)]
    questions: Vec<QuestionBody>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct QuestionBody {
    title: String,
    question: String,
}

/// Open a request and answer its id at once; `wait` parks on it. A Mac
/// request is opened by its own route, never here.
async fn open(State(app): S, Agent(me): Agent, Json(b): Json<OpenBody>) -> ApiResult {
    if b.kind == RelayKind::Mac {
        return Err(ApiError::bad("a virtual Mac request is opened with the mac tools"));
    }
    let thread = thread_of(b.thread)?;
    let ticket = match &b.ticket {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        Some(_) => Some("?".to_string()),
    };
    let questions: Vec<(String, String)> = b.questions.into_iter().take(12).map(|q| (q.title, q.question)).collect();
    let req = app.relay_open_about(&me, thread.as_ref(), b.kind, &b.question, b.client_key.as_deref(), ticket.as_deref(), &questions)?;
    Ok(Json(agent_view(&req)))
}

#[derive(Deserialize)]
struct WaitBody {
    id: String,
    #[serde(default)]
    timeout: Option<u64>,
    /// The asking session (empty: the sandbox's agent). Absent, from a
    /// client that predates it: the sandbox is checked alone.
    #[serde(default)]
    thread: Option<String>,
    /// The client acknowledges a final outcome with `ack` once it wrote it.
    #[serde(default)]
    ack: bool,
    /// Which part of a long answer (1-based).
    #[serde(default)]
    part: Option<usize>,
}

async fn wait(State(app): S, Agent(me): Agent, Json(b): Json<WaitBody>) -> ApiResult {
    let thread = b.thread.map(|t| thread_of(Some(t))).transpose()?;
    let got = app.relay_wait_as(b.id.trim(), &me, thread.as_ref().map(|t| t.as_ref()), b.ack, wait_bound(b.timeout)).await?;
    Ok(Json(agent_view_part(&got, b.part.unwrap_or(1))))
}

#[derive(Deserialize)]
struct AckBody {
    id: String,
    #[serde(default)]
    thread: Option<String>,
}

/// The relay server wrote the tool result with the outcome of `id`: it is
/// delivered, and nothing is handed on for it.
async fn ack(State(app): S, Agent(me): Agent, Json(b): Json<AckBody>) -> ApiResult {
    let thread = b.thread.map(|t| thread_of(Some(t))).transpose()?;
    let first = app.relay_ack(b.id.trim(), &me, thread.as_ref().map(|t| t.as_ref()))?;
    Ok(ok_with(json!({ "delivered": first })))
}

#[derive(Deserialize)]
struct ShowBody {
    id: String,
}

/// The routed-to sandbox fetches the question it was told about: only a
/// one-line notice is typed into its terminal.
async fn show(State(app): S, Agent(me): Agent, Json(b): Json<ShowBody>) -> ApiResult {
    let text = app.relay_show(&b.id, &me)?;
    Ok(ok_with(json!({ "text": text })))
}

#[derive(Deserialize)]
struct ReplyBody {
    id: String,
    answer: String,
}

async fn reply(State(app): S, Agent(me): Agent, Json(b): Json<ReplyBody>) -> ApiResult {
    app.relay_reply(&b.id, &me, &b.answer)?;
    Ok(ok())
}

#[derive(Deserialize)]
struct ProposeBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    #[serde(default)]
    summary: String,
    /// The plan note (Markdown): why this split, what is out of scope, the
    /// risks, the merge order. Optional for this release, with a warning.
    #[serde(default)]
    note: String,
    threads: Vec<PlanThread>,
    #[serde(default)]
    variant: Variant,
    #[serde(default)]
    justification: String,
    #[serde(default)]
    lead: Option<String>,
    /// The project's test command, proposed with the plan; run by the test
    /// queue only once the person approves the plan (see `svc::testq`).
    #[serde(default)]
    test_command: Option<String>,
    #[serde(default)]
    test_timeout_minutes: Option<u32>,
    #[serde(default)]
    timeout: Option<u64>,
}

async fn propose(State(app): S, Agent(me): Agent, Json(b): Json<ProposeBody>) -> ApiResult {
    app.require_leading_from(&me, None, Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    let tests = sbxw_core::testq::PlanTests::proposed(b.test_command.as_deref(), b.test_timeout_minutes)?;
    let (plan, warning) = app.plan_propose_noted(&me, &b.summary, &b.note, b.threads, b.variant, &b.justification, b.lead.as_deref(), tests).await?;
    let plan = app.plan_wait(&plan.id, &me, wait_bound(b.timeout)).await?;
    Ok(ok_with(with_warning(app.plan_agent_answer(&plan), warning)))
}

/// An answer with the plan note's warning, when there is one.
fn with_warning(mut v: Value, warning: Option<&str>) -> Value {
    if let Some(w) = warning {
        v["warning"] = w.into();
    }
    v
}

#[derive(Deserialize)]
struct ReviseBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    id: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    note: String,
    threads: Vec<PlanThread>,
    #[serde(default)]
    variant: Variant,
    #[serde(default)]
    justification: String,
    /// Renamed threads: new name to the name it had in the version before.
    #[serde(default)]
    renamed: std::collections::BTreeMap<String, String>,
    /// As at a proposal: the next version's test command, none when absent.
    #[serde(default)]
    test_command: Option<String>,
    #[serde(default)]
    test_timeout_minutes: Option<u32>,
    /// One for every remark of the last round.
    #[serde(default)]
    outcomes: Vec<sbxw_core::plans::OutcomeIn>,
    #[serde(default)]
    timeout: Option<u64>,
}

/// `revise_plan`: the lead's next version of its plan whose changes were
/// asked. Only the plan's lead (the gate, then the plan id in its sandbox);
/// the core refuses it without an outcome for every remark of the round.
/// Waits like `propose_plan`, and answers the same way.
async fn plan_revise(State(app): S, Agent(me): Agent, Json(b): Json<ReviseBody>) -> ApiResult {
    app.require_leading_from(&me, Some(&b.id), Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    app.plan_led(&b.id, &me)?;
    let tests = sbxw_core::testq::PlanTests::proposed(b.test_command.as_deref(), b.test_timeout_minutes)?;
    let rev = sbxw_core::plans::Revision {
        summary: b.summary,
        note_md: b.note,
        threads: b.threads,
        variant: b.variant,
        justification: b.justification,
        proposed_tests: tests,
        renamed: b.renamed,
        outcomes: b.outcomes,
    };
    let (plan, warning) = app.plan_revise(&b.id, &me, rev).await?;
    let plan = app.plan_wait(&plan.id, &me, wait_bound(b.timeout)).await?;
    Ok(ok_with(with_warning(app.plan_agent_answer(&plan), warning)))
}

/// `plan_remarks`: the last round of the person's remarks on the lead's
/// plan, framed as the person's words. Read-only; drafts never.
async fn plan_remarks(State(app): S, Agent(me): Agent, Json(b): Json<PlanIdBody>) -> ApiResult {
    app.require_leading_from(&me, Some(&b.id), Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    Ok(ok_with(app.plan_remarks_for_lead(&b.id, &me)?))
}

/// `run_tests`: the caller's plan's approved command on a ref (empty: a
/// shared plan's team branch, or `head`, the caller's HEAD). Never a
/// command: a field that would be one is not read.
#[derive(Deserialize)]
struct TestsRunBody {
    #[serde(default)]
    thread: Option<String>,
    #[serde(default, rename = "ref")]
    git_ref: Option<String>,
    #[serde(default)]
    head: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    rerun: bool,
    #[serde(default)]
    timeout: Option<u64>,
}

async fn tests_run(State(app): S, Agent(me): Agent, Json(b): Json<TestsRunBody>) -> ApiResult {
    let thread = thread_of(b.thread)?;
    let ask = crate::svc::testq::TestAsk {
        thread: thread.as_ref(),
        git_ref: b.git_ref.as_deref(),
        head: b.head.as_deref(),
        plan: b.plan.as_deref(),
        rerun: b.rerun,
        by: None,
    };
    let (job, took) = app.tests_request(&me, ask).await?;
    let took = match took {
        sbxw_core::testq::Took::Queued => "queued",
        sbxw_core::testq::Took::Joined => "joined",
        sbxw_core::testq::Took::Reused => "reused",
    };
    let job = app.tests_wait(&job.id, &me, wait_bound(b.timeout)).await?;
    Ok(ok_with(json!({ "job": app.tests_job_view(&job), "took": took })))
}

async fn tests_check(State(app): S, Agent(me): Agent, Json(b): Json<WaitBody>) -> ApiResult {
    let job = app.tests_wait(b.id.trim(), &me, wait_bound(b.timeout)).await?;
    Ok(ok_with(json!({ "job": app.tests_job_view(&job) })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TestsListBody {
    thread: Option<String>,
    plan: Option<String>,
    /// The caller's session name: the plans it leads are shown.
    lead: Option<String>,
}

async fn tests_list(State(app): S, Agent(me): Agent, Json(b): Json<TestsListBody>) -> ApiResult {
    let thread = thread_of(b.thread)?;
    let plan = app.tests_plan(&me, thread.as_ref(), b.plan.as_deref());
    let (active, latest) = app.tests_jobs(&me);
    let view = |v: Vec<sbxw_core::testq::Job>| v.iter().map(|j| app.tests_job_view(j)).collect::<Vec<_>>();
    let plans = app.tests_plans_of(&me, thread.as_ref(), b.plan.as_deref(), b.lead.as_deref());
    Ok(ok_with(json!({
        "plan": crate::svc::testq::plan_tests_view(plan.as_ref()),
        "active": view(active),
        "latest": view(latest),
        "plans": app.tests_list(&me, &plans),
    })))
}

#[derive(Deserialize)]
struct PlanIdBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    id: String,
    #[serde(default)]
    timeout: Option<u64>,
}

async fn plan_wait(State(app): S, Agent(me): Agent, Json(b): Json<PlanIdBody>) -> ApiResult {
    app.require_leading_from(&me, Some(&b.id), Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    app.plan_led(&b.id, &me)?;
    let plan = app.plan_wait(&b.id, &me, wait_bound(b.timeout)).await?;
    Ok(ok_with(app.plan_agent_answer(&plan)))
}

async fn plan_status(State(app): S, Agent(me): Agent, Json(b): Json<PlanIdBody>) -> ApiResult {
    app.require_leading_from(&me, Some(&b.id), Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    // Main may have moved under a CI run: looked at before answering.
    app.ci_watch(Some(&[me.to_string()])).await;
    let plan = app.plan_led(&b.id, &me)?;
    let mut v = app.plan_agent_answer(&plan);
    v["plan"] = app.plan_view_checked(&plan).await;
    if let Some(o) = v.as_object_mut() {
        // As before: plan_status answers no ticket notes.
        o.remove("ticket_notes");
    }
    Ok(ok_with(v))
}

#[derive(Deserialize)]
struct MergeProposeBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    id: String,
    /// A shared plan's may be empty: it merges every thread.
    #[serde(default)]
    order: Vec<String>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    distillate: Vec<DistillItem>,
    /// The lead's chapters for the person's diff review; none as before.
    #[serde(default)]
    chapters: Vec<sbxw_core::diff_review::Chapter>,
}

async fn propose_merge(State(app): S, Agent(me): Agent, Json(b): Json<MergeProposeBody>) -> ApiResult {
    app.require_leading_from(&me, Some(&b.id), Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    let plan = app.plan_propose_merge_chaptered(&b.id, &me, b.order, &b.note, b.distillate, b.chapters).await?;
    Ok(ok_with(json!({ "plan": app.plan_view(&plan) })))
}

#[derive(Deserialize)]
struct ReviewReadBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    /// `SBXW_THREAD` of the calling session; none: the lead.
    #[serde(default)]
    thread: Option<String>,
    id: String,
    /// `ci` or `thread:<name>`; none: every review of the plan (read), or
    /// the one with remarks for the caller (answer).
    #[serde(default)]
    source: Option<String>,
}

#[derive(Deserialize)]
struct ReviewAnswerBody {
    #[serde(flatten)]
    who: ReviewReadBody,
    outcomes: Vec<sbxw_core::diff_review::AnswerIn>,
}

/// The source named in an agent's review call, if any: `ci` or `thread:<name>`.
fn review_source_of(raw: Option<&str>) -> Result<Option<sbxw_core::diff_review::Source>, ApiError> {
    raw.map(str::trim).filter(|s| !s.is_empty()).map(|s| App::review_source(s).map_err(|e| ApiError::bad(String::from(e)))).transpose()
}

/// `review_read`: the person's sent remarks on the plan's diff for the
/// caller, framed as the person's words. The lead reads every sent remark;
/// a thread those addressed or passed to it. Drafts never.
async fn review_read(State(app): S, Agent(me): Agent, Json(b): Json<ReviewReadBody>) -> ApiResult {
    let thread = thread_of(b.thread.clone())?;
    let reader = app.review_caller(&me, b.id.trim(), thread.as_ref(), Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    let source = review_source_of(b.source.as_deref())?;
    Ok(ok_with(app.review_read_for(&me, b.id.trim(), &reader, source.as_ref())?))
}

/// `review_answer`: an outcome (or, the lead only, a pass to a thread) for
/// sent remarks, all or nothing. Never a plan's or a merge's state.
async fn review_answer(State(app): S, Agent(me): Agent, Json(b): Json<ReviewAnswerBody>) -> ApiResult {
    let w = &b.who;
    let thread = thread_of(w.thread.clone())?;
    let by = app.review_caller(&me, w.id.trim(), thread.as_ref(), Caller::new(w.agent_proc.as_deref(), w.session_name.as_deref()))?;
    let source = review_source_of(w.source.as_deref())?;
    Ok(ok_with(app.review_answer_by(&me, w.id.trim(), &by, source.as_ref(), b.outcomes)?))
}

#[derive(Deserialize)]
struct BatchProposeBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    /// The merge order across plans: each thread with its plan.
    order: Vec<BatchThread>,
    #[serde(default)]
    note: String,
    /// The plans the lead flags risky: such a plan goes in a batch alone.
    #[serde(default)]
    risky: Vec<String>,
}

/// The lead proposes one CI branch and one Merge for done threads of
/// several of its plans. Behind propose_merge's checks, for EVERY plan
/// named: the caller leads it (its process, its sandbox), and the plan is
/// one it leads. Refusals come back in the core's words.
async fn propose_batch(State(app): S, Agent(me): Agent, Json(b): Json<BatchProposeBody>) -> ApiResult {
    let caller = Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref());
    let mut plans: Vec<String> = Vec::new();
    for t in &b.order {
        let p = t.plan.trim().to_string();
        if !plans.contains(&p) {
            plans.push(p);
        }
    }
    if plans.is_empty() {
        app.require_leading_from(&me, None, caller)?;
    }
    for p in &plans {
        app.require_leading_from(&me, Some(p), caller)?;
        app.plan_led(p, &me)?;
    }
    let batch = app.batch_propose(&me, b.order, &b.note, &b.risky).await?;
    Ok(ok_with(json!({ "batch": batch, "status": sbxw_core::plans::batch_status(&batch) })))
}

#[derive(Deserialize)]
struct MarkDoneBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    id: String,
    thread: String,
    #[serde(default)]
    note: String,
}

/// The lead marks a thread it reviewed done: the plan id is its capability,
/// as for `propose_merge`.
async fn mark_done(State(app): S, Agent(me): Agent, Json(b): Json<MarkDoneBody>) -> ApiResult {
    app.require_leading_from(&me, Some(&b.id), Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref()))?;
    let plan = app.plan_mark_done(&b.id, &me, &b.thread, &b.note)?;
    Ok(ok_with(json!({ "plan": app.plan_view(&plan) })))
}

#[derive(Deserialize, Default)]
struct LeadAckBody {
    /// The calling session's agent process and name, from its relay server
    /// (svc::lead: only the lead's process may act as lead).
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    session_name: Option<String>,
    /// `SBXW_THREAD` of the calling session: a thread is refused.
    #[serde(default)]
    thread: Option<String>,
}

/// The main session says it took the lead: `activating` becomes `leading`
/// (see `svc::lead`). The sandbox is the token's; the body carries no text
/// the daemon acts on. A refusal is 409 with a fixed text for the agent.
async fn lead_ack(State(app): S, Agent(me): Agent, body: Option<Json<LeadAckBody>>) -> ApiResult {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let caller = Caller::new(b.agent_proc.as_deref(), b.session_name.as_deref());
    let text = app.lead_ack_from(&me, b.thread.as_deref(), caller).map_err(ApiError::conflict)?;
    Ok(ok_with(json!({ "text": text })))
}

#[derive(Deserialize)]
struct ReportBody {
    thread: String,
    state: ThreadState,
    #[serde(default)]
    summary: String,
}

async fn report(State(app): S, Agent(me): Agent, Json(b): Json<ReportBody>) -> ApiResult {
    let thread = ThreadName::parse(&b.thread)?;
    let lead = app.plan_report(&me, &thread, b.state, &b.summary)?;
    Ok(ok_with(json!({ "lead": lead })))
}

#[derive(Deserialize, Default)]
struct DoneBody {
    ok: Option<bool>,
    note: Option<String>,
}

/// The agent says the document is written. The path names a sandbox, and it
/// has to be the caller's own.
async fn codemap_done(State(app): S, Agent(me): Agent, Path(name): Path<String>, body: Option<Json<DoneBody>>) -> ApiResult {
    if SandboxRef::parse(&name).ok() != Some(me.clone()) {
        return Err(ApiError::forbidden(format!("'{me}' cannot report for '{name}'")));
    }
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let ok = b.ok.unwrap_or(true);
    let tracked = app.codemap_finish(&me.to_string(), ok, b.note.as_deref()).is_some();
    tracing::info!("codemap: '{me}' reports {} (run in flight: {tracked})", if ok { "it is written" } else { "it gave up" });
    Ok(ok_with(json!({ "tracked": tracked })))
}
