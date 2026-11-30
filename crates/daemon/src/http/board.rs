//! The Team-mode board: the threads' and the lead's calls on the agent
//! listener, the UI's read on the UI listener.
//!
//! A caller names itself by `thread` (its `SBXW_THREAD`); none means the lead,
//! the sandbox's main session. The token proves the sandbox, so a thread only
//! reaches its own sandbox's board.

use super::error::{ok_with, ApiError, ApiResult};
use super::guard::Agent;
use crate::app::App;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use sbxw_core::board::{Kind, LEAD};
use sbxw_core::{SandboxRef, ThreadName};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type S = State<Arc<App>>;

pub fn agent_routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/board/claim", post(claim))
        .route("/api/board/release", post(release))
        .route("/api/board/extend", post(extend))
        .route("/api/board/note", post(note))
        .route("/api/board/read", post(read))
        .route("/api/board/check", post(check))
        .route("/api/board/after", post(after))
        .route("/api/board/force_release", post(force_release))
        .route("/api/board/approve_extension", post(approve_extension))
        .route("/api/team/note", post(team_note))
        .route("/api/team/notes", post(team_notes))
        .route("/api/relay/hello", post(relay_hello).layer(axum::extract::DefaultBodyLimit::max(HELLO_MAX_BYTES)))
}

pub fn ui_routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/sandboxes/:name/board", get(board))
        .route("/api/teams", get(teams))
        .route("/api/teams/:id/timeline", get(timeline))
}

#[derive(Deserialize, Default)]
struct Body {
    /// The calling session's agent process, from its relay server.
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    files: Vec<String>,
}

/// Who is calling: a thread by its name, or the lead.
fn session(raw: &Option<String>) -> Result<String, ApiError> {
    match raw.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(LEAD.to_string()),
        Some(t) => Ok(ThreadName::parse(t)?.to_string()),
    }
}

fn lead_only(raw: &Option<String>) -> Result<(), ApiError> {
    if session(raw)? != LEAD {
        return Err(ApiError::forbidden("only the lead may do this; ask it with SendMessage"));
    }
    Ok(())
}

async fn claim(State(app): S, Agent(me): Agent, Json(b): Json<Body>) -> ApiResult {
    let who = session(&b.thread)?;
    let out = app.board_claim(&me.to_string(), b.plan.as_deref(), &who, &b.files)?;
    Ok(ok_with(json!({ "granted": out.granted, "taken": out.taken })))
}

async fn release(State(app): S, Agent(me): Agent, Json(b): Json<Body>) -> ApiResult {
    let who = session(&b.thread)?;
    let released = app.board_release(&me.to_string(), b.plan.as_deref(), &who, &b.files)?;
    Ok(ok_with(json!({ "released": released })))
}

async fn extend(State(app): S, Agent(me): Agent, Json(b): Json<Body>) -> ApiResult {
    let who = session(&b.thread)?;
    let out = app.board_extend(&me.to_string(), b.plan.as_deref(), &who, &b.files)?;
    Ok(ok_with(json!({ "extended": out.extended, "needs_lead": out.needs_lead, "not_held": out.not_held })))
}

#[derive(Deserialize)]
struct NoteBody {
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    kind: Kind,
    text: String,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    files: Vec<String>,
}

async fn note(State(app): S, Agent(me): Agent, Json(b): Json<NoteBody>) -> ApiResult {
    let who = session(&b.thread)?;
    let to = b.to.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let to = match to {
        None => None,
        Some(LEAD) => Some(LEAD.to_string()),
        Some(t) => Some(ThreadName::parse(t)?.to_string()),
    };
    let e = app.board_note(&me.to_string(), b.plan.as_deref(), &who, b.kind, &b.text, to.as_deref(), &b.files)?;
    Ok(ok_with(json!({ "entry": e })))
}

async fn read(State(app): S, Agent(me): Agent) -> Json<Value> {
    Json(app.board_view(&me.to_string()))
}

async fn check(State(app): S, Agent(me): Agent, Json(b): Json<Body>) -> ApiResult {
    let who = session(&b.thread)?;
    let taken = app.board_check(&me, b.plan.as_deref(), &who, &b.files)?;
    Ok(ok_with(json!({ "taken": taken })))
}

#[derive(Deserialize)]
struct CommitBody {
    hash: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Deserialize)]
struct AfterBody {
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    read: Vec<String>,
    #[serde(default)]
    written: Vec<String>,
    #[serde(default)]
    commit: Option<CommitBody>,
}

async fn after(State(app): S, Agent(me): Agent, Json(b): Json<AfterBody>) -> ApiResult {
    let who = session(&b.thread)?;
    let commit = b.commit.as_ref().map(|c| (c.hash.as_str(), c.subject.as_str(), c.files.as_slice()));
    let (outside, released, news) = app.board_after(&me.to_string(), b.plan.as_deref(), &who, &b.read, &b.written, commit)?;
    Ok(ok_with(json!({ "outside": outside, "released": released, "news": news })))
}

#[derive(Deserialize)]
struct ForceBody {
    #[serde(default)]
    thread: Option<String>,
    files: Vec<String>,
    #[serde(default)]
    reason: String,
}

async fn force_release(State(app): S, Agent(me): Agent, Json(b): Json<ForceBody>) -> ApiResult {
    lead_only(&b.thread)?;
    let released = app.board_force_release(&me.to_string(), &b.files, &b.reason)?;
    Ok(ok_with(json!({ "released": released })))
}

async fn approve_extension(State(app): S, Agent(me): Agent, Json(b): Json<Body>) -> ApiResult {
    lead_only(&b.thread)?;
    let extended = app.board_approve_extension(&me.to_string(), &b.files)?;
    Ok(ok_with(json!({ "extended": extended })))
}

#[derive(Deserialize)]
struct TeamNoteBody {
    /// The calling session's agent process, from its relay server.
    #[serde(default)]
    agent_proc: Option<String>,
    #[serde(default)]
    thread: Option<String>,
    to: String,
    kind: String,
    text: String,
}

fn thread_name(raw: &Option<String>) -> Result<Option<ThreadName>, ApiError> {
    Ok(raw.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(ThreadName::parse).transpose()?)
}

/// `team_note`: a lead or thread writes to its team; recorded on the
/// timeline, the addressees told a note waits.
async fn team_note(State(app): S, Agent(me): Agent, Json(b): Json<TeamNoteBody>) -> ApiResult {
    let thread = thread_name(&b.thread)?;
    // The lead's side: only the lead's process writes as the lead.
    if thread.is_none() {
        app.lead_note_check(&me, crate::svc::lead::Caller::new(b.agent_proc.as_deref(), None)).map_err(ApiError::conflict)?;
    }
    let (note, told, unsure) = app.team_note(&me, thread.as_ref(), &b.to, &b.kind, &b.text).map_err(ApiError::bad)?;
    Ok(ok_with(json!({ "note": note, "told": told, "unsure": unsure })))
}

/// `read_team_notes`: the notes for the caller not handed yet.
async fn team_notes(State(app): S, Agent(me): Agent, Json(b): Json<Body>) -> ApiResult {
    let thread = thread_name(&b.thread)?;
    // The lead's side only: a thread reads its notes while Team is off, as
    // it goes on working.
    if thread.is_none() {
        app.require_leading_from(&me, None, crate::svc::lead::Caller::new(b.agent_proc.as_deref(), None)).map_err(ApiError::bad)?;
    }
    let notes = app.team_notes_read(&me, thread.as_ref()).map_err(ApiError::bad)?;
    Ok(ok_with(json!({ "notes": notes })))
}

async fn board(State(app): S, Path(name): Path<String>) -> ApiResult {
    let name = SandboxRef::parse(&name)?;
    Ok(Json(app.board_ui_view(&name)))
}

/// `GET /api/teams`: every plan as a team (its sandbox, state, lead and
/// threads), the latest active first. Read-only.
async fn teams(State(app): S) -> ApiResult {
    Ok(ok_with(json!({ "teams": app.teams() })))
}

#[derive(Deserialize, Default)]
struct TimelineQuery {
    #[serde(default)]
    before: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    /// `notes`, `questions`, `commits`, `status`, `claims`, `conversation`
    /// (all but claims).
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    q: Option<String>,
}

const GROUPS: &[&str] = &["notes", "questions", "commits", "status", "claims", "messages", "conversation"];

/// `GET /api/teams/:id/timeline`: a page of one team's events, newest first
/// (`before`: an event id from the previous page), filtered by group,
/// thread or words. Read-only; texts capped; no author emails.
async fn timeline(State(app): S, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<TimelineQuery>) -> ApiResult {
    use sbxw_core::team;
    let blank = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let limit = q.limit.unwrap_or(team::PAGE_DEFAULT);
    if !(1..=team::PAGE_MAX).contains(&limit) {
        return Err(ApiError::bad(format!("limit is 1 to {}", team::PAGE_MAX)));
    }
    let group = blank(&q.group).filter(|g| g != "all");
    if let Some(g) = &group {
        if !GROUPS.contains(&g.as_str()) {
            return Err(ApiError::bad(format!("group is one of {}", GROUPS.join(", "))));
        }
    }
    let (thread, words, before) = (blank(&q.thread), blank(&q.q), blank(&q.before));
    if words.as_ref().is_some_and(|w| w.chars().count() > 200) || before.as_ref().is_some_and(|b| b.len() > 100) {
        return Err(ApiError::bad("search words or cursor too long"));
    }
    let filter = team::Filter { group: group.as_deref(), thread: thread.as_deref(), q: words.as_deref() };
    let v = app.team_timeline(&id, &filter, before.as_deref(), limit).await.map_err(ApiError::not_found)?;
    Ok(ok_with(v))
}

#[cfg(test)]
mod tests {
    use crate::http::agent_router;
    use crate::testing::{app, signed_in};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{json, Value};
    use tower::ServiceExt;

    async fn call(router: axum::Router, req: Request<Body>) -> (StatusCode, Value) {
        let res = router.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn a_claimed_path_is_refused_to_another_thread_and_the_ui_sees_it() {
        let (_d, app) = app();
        let token = app.store.token(sbxw_core::SandboxRef::parse("myapp").unwrap()).unwrap();
        let agent = |path: &str, body: Value| {
            Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let (s, v) = call(agent_router(app.clone()), agent("/api/board/claim", json!({"thread": "api", "plan": "p-1", "files": ["src/cart.ts"]}))).await;
        assert_eq!((s, &v["granted"]), (StatusCode::OK, &json!(["src/cart.ts"])));

        let (_, v) = call(agent_router(app.clone()), agent("/api/board/check", json!({"thread": "front", "files": ["./src/cart.ts"]}))).await;
        assert_eq!(v["taken"][0]["owner"], "api");
        let (_, v) = call(agent_router(app.clone()), agent("/api/board/check", json!({"thread": "api", "files": ["src/cart.ts"]}))).await;
        assert_eq!(v["taken"], json!([]));

        let force = json!({"thread": "front", "files": ["src/cart.ts"]});
        assert_eq!(call(agent_router(app.clone()), agent("/api/board/force_release", force)).await.0, StatusCode::FORBIDDEN);

        let get = Request::builder().uri("/api/sandboxes/myapp/board").header("host", "127.0.0.1:7681").body(Body::empty()).unwrap();
        let (s, v) = call(signed_in(app.clone()), get).await;
        assert_eq!(s, StatusCode::OK);
        assert!(v["plan"].is_null(), "the UI gets the shared plan at work in full, and p-1 is in no plan book: {v}");
        assert_eq!(v["claims"][0]["file"], "src/cart.ts");
        let kinds: Vec<_> = v["entries"].as_array().unwrap().iter().map(|e| e["kind"].clone()).collect();
        assert_eq!(kinds, [json!("claim"), json!("conflict")]);

        let (s, v) = call(agent_router(app.clone()), agent("/api/board/force_release", json!({"files": ["src/cart.ts"], "reason": "stuck"}))).await;
        assert_eq!((s, &v["released"]), (StatusCode::OK, &json!(["src/cart.ts"])));
    }
}

/// A hello is a thread name, a process key and tool names: a few KB at most.
const HELLO_MAX_BYTES: usize = 16 * 1024;

#[derive(Deserialize)]
struct HelloBody {
    #[serde(default)]
    thread: Option<String>,
    agent_proc: String,
    #[serde(default)]
    tools: Vec<String>,
}

/// `/api/relay/hello`: a session's relay server says which tools it offers.
/// The sandbox is the token's; the body cannot name another.
async fn relay_hello(State(app): S, Agent(me): Agent, Json(b): Json<HelloBody>) -> ApiResult {
    thread_name(&b.thread)?;
    if !app.relay_hello(&me, &b.agent_proc, &b.tools) {
        return Err(ApiError::bad("agent_proc is <pid>:<start>, tools at most 200 names".to_string()));
    }
    Ok(ok_with(json!({})))
}
