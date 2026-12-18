//! The UI listener's handlers. Thin on purpose: parse, call a service, shape
//! the answer the page already reads.

use super::error::{ok, ok_with, ApiError, ApiResult};
use crate::app::App;
use crate::host::{Host, Kind};
use crate::provision::{BringUp, Consent};
use crate::sandbox_fs;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use sbxw_core::artifacts;
use sbxw_core::config::Config;
use sbxw_core::favourites;
use sbxw_core::mcp;
use sbxw_core::plans::{DistillItem, PlanThread, Variant};
use sbxw_core::policy;
use sbxw_core::ports::WantedPort;
use sbxw_core::progress::Progress;
use sbxw_core::session::{SessionKey, SessionKind};
use sbxw_core::{names, ModelId, SandboxName, SandboxRef, ThreadName};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

type S = State<Arc<App>>;

/// A sandbox named on the wire, as a ref (`myapp`, `buildbox~myapp`). Each
/// service routes it to its host: `App::sbx_for`, `App::host_for`.
fn sandbox(raw: &str) -> Result<SandboxRef, ApiError> {
    Ok(SandboxRef::parse(raw)?)
}

fn non_blank(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        // Sessions, hooks' view, terminals.
        .route("/api/sessions", get(sessions))
        .route("/api/sessions/:sandbox/:session_id/history", get(session_history))
        .route("/api/sessions/:sandbox/:session_id/history/subscription", axum::routing::delete(session_history_unsubscribe))
        .route("/api/ptys", get(ptys))
        .route("/api/input", post(input))
        .route("/api/answer", post(answer))
        .route("/api/hook/log", get(hook_log))
        .route("/api/usage", get(usage))
        .route("/api/models", get(models))
        .route("/api/leads", get(leads))
        .route("/api/lead-states", get(lead_states))
        // Sandboxes.
        .route("/api/sandboxes", get(list))
        .route("/api/stats", get(stats))
        .route("/api/timings", get(timings))
        .route("/api/sandboxes/create", post(create))
        .route("/api/carve/preview", post(carve_preview))
        .route("/api/sandboxes/chat", post(chat))
        .route("/api/chat/push", post(chat_push))
        .route("/api/sandboxes/:name/up", post(up))
        .route("/api/sandboxes/:name/detach", post(detach))
        .route("/api/sandboxes/:name/duplicate", post(duplicate))
        .route("/api/sandboxes/:name/recreate", post(recreate))
        .route("/api/sandboxes/:name/stop", post(stop))
        .route("/api/sandboxes/:name/rm", post(rm))
        .route("/api/sandboxes/:name/ports", get(ports))
        .route("/api/sandboxes/:name/ports/publish", post(publish))
        .route("/api/sandboxes/:name/ports/unpublish", post(unpublish))
        .route("/api/sandboxes/:name/policy", get(policy_panel))
        .route("/api/sandboxes/:name/policy/check", get(policy_check))
        .route("/api/sandboxes/:name/mcp", get(sandbox_mcp))
        .route("/api/ssh", get(ssh_status))
        .route("/api/ssh/setup", post(ssh_setup))
        .route("/api/sandboxes/:name/policy/rules", post(policy_add))
        .route("/api/sandboxes/:name/policy/rules/rm", post(policy_rm))
        .route("/api/policy/refresh", post(policy_refresh))
        .route("/api/github-token", get(github_token).post(github_token_set))
        .route("/api/github-token/rm", post(github_token_rm))
        .route("/api/github-token/gh", post(github_token_gh))
        .route("/api/approvals", get(approvals_list))
        .route("/api/approvals/respond", post(approval_respond))
        .route("/api/secrets", get(secrets_list))
        .route("/api/secrets/custom", post(custom_secret_set))
        // The person's own clicks in Setup, after a confirmation there: no
        // agent, relay, Jarvis or phone route reaches either, and nothing in
        // sbxw sets the plain-HTTP setting by itself.
        .route("/api/secrets/custom/headers", post(custom_secret_headers))
        .route("/api/settings/plaintext-http", get(plaintext_http).post(plaintext_http_set))
        .route("/api/secrets/rm", post(secret_rm))
        // Model accounts (T-37): the person's own clicks in Setup. No agent,
        // relay, Jarvis or phone route lists or changes an account.
        .route("/api/accounts", get(accounts_list))
        .route("/api/accounts/add", post(account_add))
        .route("/api/accounts/:id/edit", post(account_edit))
        .route("/api/accounts/:id/rm", post(account_rm))
        .route("/api/template/status", get(template_status))
        .route("/api/kit-mounts", get(kit_mounts))
        .route("/api/templates", get(templates_list))
        .route("/api/disk-usage", get(disk_usage))
        .route("/api/volumes", get(volumes_list))
        .route("/api/volumes/rm", post(volumes_rm))
        .route("/api/templates/save", post(template_save))
        .route("/api/templates/rm", post(template_rm))
        .route("/api/kits", get(kits_panel).post(kits_set))
        .route("/api/my-skills", get(my_skills_list))
        .route("/api/my-skills/rm", post(my_skills_rm))
        .route("/api/sandboxes/:name/skills", get(sandbox_skills))
        .route("/api/sandboxes/:name/skills/keep", post(keep_skill))
        .route("/api/sandboxes/:name/commands", get(sandbox_commands))
        .route("/api/mcp", get(mcp_list).post(mcp_save))
        .route("/api/mcp/:server", get(mcp_inspect))
        .route("/api/mcp/:server/rm", post(mcp_rm))
        .route("/api/mcp/:server/auth", post(mcp_auth))
        .route("/api/sandboxes/:name/mcp/load", post(mcp_load))
        .route("/api/sandboxes/:name/mcp/unload", post(mcp_unload))
        .route("/api/sandboxes/:name/envfile", get(envfile).post(envfile))
        // The person's own click in its Folders dialog: no agent, relay or
        // phone route mounts a host folder.
        .route("/api/sandboxes/:name/folders", get(folders))
        .route("/api/sandboxes/:name/folders/add", post(folder_add))
        .route("/api/sandboxes/:name/folders/rm", post(folder_rm))
        .route(
            "/api/sandboxes/:name/paste-image",
            post(paste_image).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route(
            "/api/sandboxes/:name/upload",
            post(upload).layer(DefaultBodyLimit::max(UPLOAD_MAX)),
        )
        .route("/api/hosts", get(hosts))
        // Remote hosts (EXPERIMENTAL): `~/.sbxw/hosts.toml`. Not `/api/hosts`,
        // which is the `/etc/hosts` block.
        .route("/api/remote-hosts", get(remote_hosts))
        .route("/api/remote-hosts/key", post(remote_host_key))
        .route("/api/remote-hosts/add", post(remote_host_add))
        .route("/api/remote-hosts/reload", post(remote_hosts_reload))
        .route("/api/remote-hosts/:host/edit", post(remote_host_edit))
        .route("/api/remote-hosts/:host/rm", post(remote_host_rm))
        .route("/api/remote-hosts/:host/test", post(remote_host_test))
        .route("/api/remote-hosts/:host/clone", post(remote_host_clone))
        // Threads and lead.
        .route("/api/sandboxes/:name/threads", get(threads))
        .route("/api/sandboxes/:name/repos", get(repos))
        .route("/api/sandboxes/:name/worktrees", get(worktrees))
        // Commit history, read-only (git.rs, `commits`).
        .route("/api/sandboxes/:name/commits", get(commits))
        .route("/api/sandboxes/:name/commits/:hash", get(commit_detail))
        .route("/api/sandboxes/:name/threads/:thread", get(thread_status))
        .route("/api/sandboxes/:name/threads/:thread/close", post(thread_close))
        .route("/api/sandboxes/:name/lead", post(lead))
        .route("/api/sandboxes/:name/remote-control", get(remote_state).post(remote_control))
        .route("/api/sandboxes/:name/remote-control/login", post(remote_login))
        .route("/api/sandboxes/:name/lead/end", post(lead_end))
        .route("/api/sandboxes/:name/lead/cancel", post(lead_cancel))
        .route("/api/sandboxes/:name/sessions/end", post(session_end))
        // Plans (the browser's half).
        .route("/api/plans", get(plans))
        .route("/api/plans/:id/approve", post(plan_approve))
        .route("/api/plans/:id/refuse", post(plan_refuse))
        // Plan review: the person's remarks, never an agent's (UI listener
        // only, as approve and refuse).
        .route("/api/plans/:id/review", get(plan_review))
        .route("/api/plans/:id/diff", get(plan_diff))
        .route("/api/plans/:id/remarks", post(plan_remark_draft))
        .route("/api/plans/:id/remarks/:remark", post(plan_remark_edit))
        .route("/api/plans/:id/remarks/:remark/drop", post(plan_remark_drop))
        .route("/api/plans/:id/ask_changes", post(plan_ask_changes))
        // The person's diff review of a plan (svc::review): this listener only.
        .route("/api/sandboxes/:name/plans/:id/review/:source", get(review_open))
        .route("/api/sandboxes/:name/plans/:id/review/:source/file", get(review_file))
        .route("/api/sandboxes/:name/plans/:id/review/:source/remarks", post(review_draft))
        .route("/api/sandboxes/:name/plans/:id/review/:source/remarks/:remark", post(review_edit))
        .route("/api/sandboxes/:name/plans/:id/review/:source/remarks/:remark/drop", post(review_drop))
        .route("/api/sandboxes/:name/plans/:id/review/:source/send", post(review_send))
        .route("/api/sandboxes/:name/plans/:id/review/:source/viewed", post(review_viewed))
        .route("/api/plans/:id/dismiss", post(plan_dismiss))
        .route("/api/plans/:id/merge", post(plan_merge))
        .route("/api/plans/:id/merge/abandon", post(plan_merge_abandon))
        .route("/api/sandboxes/:name/batches", get(batches))
        .route("/api/batches/:id/merge", post(batch_merge))
        .route("/api/batches/:id/abandon", post(batch_abandon))
        // Relay (the human's half).
        .route("/api/relay", get(relay_list))
        .route("/api/relay/:id/route", post(relay_route))
        .route(
            "/api/relay/:id/approve",
            post(relay_approve).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route("/api/relay/:id/deny", post(relay_deny))
        // "Ask on the issue": the person's act; no agent route reaches it.
        .route("/api/relay/:id/publish", post(relay_publish))
        // Files.
        .route("/api/fs", get(fs_browse))
        .route("/api/fs/pick", post(fs_pick))
        .route("/api/fs/favourites", get(favourites_get).post(favourites_set))
        .route("/api/embed/resolve", get(embed_resolve))
        .route("/api/embed/pairings", get(pairings).post(pair))
        .route("/api/embed/pairings/rm", post(unpair))
        .route("/api/sandboxes/:name/artifacts", get(artifacts_list))
        .route("/api/sandboxes/:name/artifacts/download", get(artifact_download))
        .route("/api/sandboxes/:name/fs", get(sandbox_fs_list))
        .route("/api/sandboxes/:name/fs/file", get(sandbox_fs_file))
        .route("/api/sandboxes/:name/fs/folder", get(sandbox_fs_folder))
        .route("/api/sandboxes/:name/fs/folder/size", get(sandbox_fs_folder_size))
        .route("/api/sandboxes/:name/fs/recent", get(sandbox_fs_recent))
        .route("/api/sandboxes/:name/fs/delete", post(sandbox_fs_delete))
        // Code map runs.
        .route("/api/sandboxes/:name/codemap", post(codemap_start))
        .route("/api/sandboxes/:name/codemap/lens", post(codemap_lens))
        .route("/api/codemap", get(codemap_runs))
        .merge(super::board::ui_routes())
        .merge(super::jarvis::ui_routes())
        .merge(super::canvas::ui_routes())
        .merge(super::tickets::ui_routes())
        // The voice concierge.
        .route("/api/voice", get(voice_status))
        .route("/api/emphasis", get(emphasis))
        .route("/api/voice/install", post(voice_install))
        .route("/api/voice/cancel", post(voice_cancel))
        .route("/api/voice/rm", post(voice_rm))
        .route("/api/voice/speak", post(voice_speak))
        .route("/api/voice/warm", post(voice_warm))
        .route("/api/voice/anonymise", post(voice_anonymise))
        .route(
            "/api/voice/transcribe",
            post(voice_transcribe).layer(DefaultBodyLimit::max(crate::svc::voice::MAX_SAMPLES * 4 + 1024)),
        )
        // The daemon itself.
        .route("/api/health", get(health))
        .route("/api/state", get(state))
        .route("/api/initial", post(set_initial))
        .route("/api/shutdown", post(shutdown))
}

// ── Sessions ─────────────────────────────────────────────────────────────

async fn sessions(State(app): S) -> Json<Value> {
    Json(json!(app.session_infos()))
}

#[derive(Deserialize)]
struct HistoryQuery {
    before: Option<u64>,
    limit: Option<usize>,
}

/// A session's conversation, newest page first (see `docs/session-history.md`).
/// Reading it subscribes this daemon's UIs to its `history` nudges for two
/// minutes; each read renews that.
async fn session_history(State(app): S, Path((name, session_id)): Path<(String, String)>, Query(q): Query<HistoryQuery>) -> ApiResult {
    let sb = sandbox(&name)?;
    match app.history_page(&sb, &session_id, q.before, q.limit) {
        Some(page) => Ok(ok_with(json!({
            "sandbox": sb.to_string(),
            "session_id": session_id,
            "page": page,
            "limits": {
                "page_default": sbxw_core::history::limits::PAGE_DEFAULT,
                "page_max": sbxw_core::history::limits::PAGE_MAX,
                "ring": sbxw_core::history::limits::RING_MAX,
                "text": sbxw_core::history::limits::TEXT_MAX,
                "result_head": sbxw_core::history::limits::RESULT_HEAD_MAX,
                "subscription_ms": sbxw_core::history::limits::SUBSCRIPTION_MS,
            },
        }))),
        None => Err(ApiError::not_found(format!("no history for session '{session_id}' of '{sb}'"))),
    }
}

/// The UI no longer shows that session: no more nudges for it.
async fn session_history_unsubscribe(State(app): S, Path((name, session_id)): Path<(String, String)>) -> ApiResult {
    let sb = sandbox(&name)?;
    if app.history_unsubscribe(&sb, &session_id) {
        Ok(ok())
    } else {
        Err(ApiError::not_found(format!("no history for session '{session_id}' of '{sb}'")))
    }
}

async fn ptys(State(app): S) -> Json<Value> {
    let list: Vec<Value> = app
        .sessions
        .all()
        .into_iter()
        .map(|(key, s)| {
            let size = s.size();
            json!({ "key": key.to_string(), "cols": size.map(|z| z.0), "rows": size.map(|z| z.1), "alive": s.alive() })
        })
        .collect();
    Json(json!(list))
}

#[derive(Deserialize)]
struct Addressed {
    sandbox: String,
    mode: Option<String>,
}

impl Addressed {
    fn key(&self) -> Result<(SandboxRef, SessionKind), ApiError> {
        let sb = sandbox(&self.sandbox)?;
        let (mode, thread) = match self.mode.as_deref() {
            Some(m) if m.starts_with("thread:") => (Some("thread"), m.strip_prefix("thread:")),
            Some(m) if m.starts_with("thread-bash:") => (Some("bash"), m.strip_prefix("thread-bash:")),
            m => (m, None),
        };
        let kind = SessionKind::from_query(mode, thread).map_err(ApiError::bad)?;
        Ok((sb, kind))
    }
}

#[derive(Deserialize)]
struct InputBody {
    #[serde(flatten)]
    at: Addressed,
    data: String,
}

/// Raw bytes into a terminal the caller names.
async fn input(State(app): S, Json(b): Json<InputBody>) -> StatusCode {
    let Ok((sb, kind)) = b.at.key() else { return StatusCode::BAD_REQUEST };
    if app.input(&sb, kind, b.data.as_bytes()).await {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    }
}

#[derive(Deserialize)]
struct AnswerBody {
    #[serde(flatten)]
    at: Addressed,
    index: Option<u32>,
    indices: Option<Vec<u32>>,
}

async fn answer(State(app): S, Json(b): Json<AnswerBody>) -> StatusCode {
    use crate::svc::agents::AnswerError;
    let Ok((sb, kind)) = b.at.key() else { return StatusCode::BAD_REQUEST };
    let indices = match (b.indices, b.index) {
        (Some(l), _) if !l.is_empty() => l,
        (_, Some(i)) => vec![i],
        _ => vec![],
    };
    match app.answer(&sb, kind, indices.into_iter().map(|i| vec![i]).collect()).await {
        Ok(()) => StatusCode::OK,
        Err(AnswerError::NoSession) => StatusCode::NOT_FOUND,
        Err(AnswerError::NoIndices) => StatusCode::BAD_REQUEST,
        Err(AnswerError::Ambiguous(why)) => {
            tracing::warn!("refusing to answer '{sb}': {why}");
            StatusCode::CONFLICT
        }
        Err(AnswerError::NotTaken) => StatusCode::CONFLICT,
    }
}

async fn hook_log(State(app): S) -> Json<Value> {
    Json(json!(app.hook_log()))
}

async fn usage(State(app): S) -> Json<Value> {
    Json(app.usage_answer())
}

/// The models a thread may be given, and the reasoning efforts
/// (`Effort::ALL`): the plan dialogs build their selects from this.
async fn models(State(app): S) -> Json<Value> {
    let efforts: Vec<&str> = sbxw_core::Effort::ALL.map(sbxw_core::Effort::as_str).to_vec();
    ok_with(json!({ "default": app.cfg.claude_model, "models": app.offered_models(), "efforts": efforts }))
}

/// The sandboxes that lead (confirmed): a list of names, as before lead
/// states. `/api/lead-states` has waiting and activating too.
async fn leads(State(app): S) -> Json<Value> {
    Json(json!(app.leading()))
}

/// `{ "<sandbox>": { "state", "since_ms", "reason" } }`, see `svc::lead`.
async fn lead_states(State(app): S) -> Json<Value> {
    Json(json!(app.lead_states()))
}

// ── Sandboxes ────────────────────────────────────────────────────────────

/// CPU and memory, the daemon's and each sandbox's (see `svc::stats`).
async fn stats(State(app): S) -> Json<sbxw_core::stats::Stats> {
    Json(app.stats().await)
}

/// The last bring-ups' timelines, newest first (`svc::timings`). Read only.
async fn timings(State(app): S) -> Json<Value> {
    Json(json!({ "timelines": app.timelines() }))
}

async fn list(State(app): S) -> Json<Value> {
    Json(json!(app.sandboxes().await))
}

fn warnings(w: Vec<String>) -> Json<Value> {
    if w.is_empty() {
        ok()
    } else {
        ok_with(json!({ "warnings": w }))
    }
}

#[derive(Deserialize)]
struct PortEntry {
    sandbox_port: u16,
    host_port: Option<u16>,
    #[serde(default)]
    alias: Option<String>,
}

impl PortEntry {
    fn wanted(self) -> Result<WantedPort, ApiError> {
        let alias = self.alias.unwrap_or_default().trim().to_string();
        if !alias.is_empty() && !sbxw_core::hosts::is_hostname(&alias) {
            return Err(ApiError::bad(format!("'{alias}' is not a hostname")));
        }
        Ok(WantedPort {
            sandbox_port: self.sandbox_port,
            host_port: self.host_port.unwrap_or(self.sandbox_port),
            alias,
        })
    }
}

/// A repo mounted beside the workspace, read-only unless asked otherwise.
#[derive(Deserialize)]
struct MountEntry {
    path: String,
    #[serde(default = "yes")]
    readonly: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct CreateBody {
    name: String,
    path: String,
    #[serde(default)]
    ports: Vec<PortEntry>,
    #[serde(default)]
    mounts: Vec<MountEntry>,
    #[serde(default)]
    template: sbxw_core::templates::Choice,
    #[serde(default)]
    remote_control: bool,
    #[serde(default)]
    chrome: bool,
    /// Sandbox target → host folder, for the kits' declared host mounts.
    #[serde(default)]
    kit_mounts: std::collections::BTreeMap<String, String>,
    /// The host-access grant lines the person approved in the page's dialog.
    #[serde(default)]
    approved: Vec<String>,
    /// Folders kept out of the sandbox or read-only: the person's choice in
    /// the dialog, so no consent line.
    #[serde(default)]
    carve: Vec<sbxw_core::config::Carve>,
    /// The agent picked in the dialog, one of the core's words (`claude`,
    /// `codex`). Absent: the daemon config's `agent`, after its grant.
    #[serde(default)]
    agent: Option<String>,
}

/// A request's `agent` as a kind: one of the core's closed list, else
/// refused with the core's sentence. The word goes no further than this.
fn picked_agent(raw: Option<String>) -> Result<Option<sbxw_core::agent_kind::AgentKind>, ApiError> {
    raw.map(|w| sbxw_core::agent_kind::AgentKind::parse(&w).map_err(|e| ApiError::bad(e.to_string()))).transpose()
}

/// The `consent` field a refused bring-up answers with: the config file and
/// the grant lines to show, which the page sends back as `approved`.
fn consent_json(e: &anyhow::Error) -> Option<Value> {
    crate::store::needs_approval(e).map(|n| json!({ "config": n.config, "grants": n.grants }))
}

/// A bring-up's answer: its warnings, or a refusal for want of the person's
/// approval as 409 with `consent`, or the error.
fn bring_up_answer(out: anyhow::Result<Vec<String>>, extra: Value) -> Result<Response, ApiError> {
    match out {
        Ok(w) => {
            let mut body = warnings(w);
            if let (Some(obj), Value::Object(more)) = (body.0.as_object_mut(), extra) {
                obj.extend(more);
            }
            Ok(body.into_response())
        }
        Err(e) => match consent_json(&e) {
            Some(c) => Ok((StatusCode::CONFLICT, Json(json!({ "ok": false, "error": format!("{e:#}"), "consent": c }))).into_response()),
            None => Err(e.into()),
        },
    }
}

async fn create(State(app): S, Json(b): Json<CreateBody>) -> Result<Response, ApiError> {
    let name = sandbox(&b.name)?;
    let agent = picked_agent(b.agent)?;
    let form = crate::svc::sandboxes::CreateForm {
        agent,
        ports: b.ports.into_iter().map(PortEntry::wanted).collect::<Result<Vec<_>, _>>()?,
        mounts: b.mounts.into_iter().map(|m| (m.path, m.readonly)).collect(),
        template: b.template,
        remote_control: b.remote_control,
        chrome: b.chrome,
        kit_mounts: b.kit_mounts,
        approved: b.approved,
        carve: b.carve,
    };
    bring_up_answer(app.create(name, &b.path, form, None).await, json!({}))
}

async fn kit_mounts(State(app): S) -> Json<Value> {
    Json(json!({ "mounts": app.declared_host_mounts() }))
}

/// What the create dialog reads when it opens: whether it should ask about
/// the automatic template, and `agents`, the agents it offers with what
/// each lacks (`svc::sandboxes::agents_offered`, the core's lists).
async fn template_status(State(app): S) -> ApiResult {
    Ok(Json(app.create_defaults()))
}

/// The saved templates, for the sidebar's Templates dialog.
async fn templates_list(State(app): S) -> ApiResult {
    Ok(ok_with(app.templates().await?))
}

#[derive(Deserialize)]
struct DiskUsageQuery {
    #[serde(default)]
    verbose: bool,
}

/// `sbx df` as sbx prints it (0.53): this machine's images, containers and
/// managed volumes, and what is reclaimable.
async fn disk_usage(State(app): S, Query(q): Query<DiskUsageQuery>) -> ApiResult {
    Ok(ok_with(json!({ "text": app.sbx.df(q.verbose).await? })))
}

impl From<crate::svc::volumes::VolumesError> for ApiError {
    fn from(e: crate::svc::volumes::VolumesError) -> Self {
        match e {
            crate::svc::volumes::VolumesError::Refused(m) => ApiError::bad(m),
            crate::svc::volumes::VolumesError::Sbx(e) => e.into(),
        }
    }
}

/// The volumes sbx keeps under each sandbox name on this machine (sbx 0.56),
/// a removed sandbox's included: `supported`, `why` and `sandboxes`.
async fn volumes_list(State(app): S) -> ApiResult {
    Ok(ok_with(serde_json::to_value(app.volumes().await?).unwrap_or_default()))
}

#[derive(Deserialize)]
struct VolumesRmBody {
    sandbox: String,
    #[serde(default)]
    names: Vec<String>,
}

/// Remove volumes of a removed sandbox, for good. The screen confirmed with
/// the person before calling; refused while the sandbox exists.
async fn volumes_rm(State(app): S, Json(b): Json<VolumesRmBody>) -> ApiResult {
    Ok(ok_with(serde_json::to_value(app.remove_volumes(&b.sandbox, &b.names).await?).unwrap_or_default()))
}

#[derive(Deserialize)]
struct TemplateSaveBody {
    sandbox: String,
    tag: String,
}

async fn template_save(State(app): S, Json(b): Json<TemplateSaveBody>) -> ApiResult {
    let name = sandbox(&b.sandbox)?;
    let tag = policy::clean_arg(&b.tag, "tag")?;
    Ok(warnings(app.save_template(&name, &tag).await?))
}

#[derive(Deserialize)]
struct TemplateRmBody {
    tag: String,
}

async fn template_rm(State(app): S, Json(b): Json<TemplateRmBody>) -> ApiResult {
    let tag = policy::clean_arg(&b.tag, "tag")?;
    app.remove_template(&tag).await?;
    Ok(ok())
}

/// The sbxw.toml files the Kits dialog may edit, with their `kits` lines.
async fn kits_panel(State(app): S) -> ApiResult {
    Ok(ok_with(app.kits_panel()))
}

#[derive(Deserialize)]
struct KitsBody {
    path: std::path::PathBuf,
    /// `null` removes the line: the defaults apply.
    kits: Option<Vec<String>>,
}

async fn kits_set(State(app): S, Json(b): Json<KitsBody>) -> ApiResult {
    Ok(warnings(app.set_kits(&b.path, b.kits)?))
}

/// The skills kept from sandboxes, which every new sandbox gets.
async fn my_skills_list(State(app): S) -> ApiResult {
    Ok(ok_with(app.my_skills_list()))
}

#[derive(Deserialize)]
struct SkillNameBody {
    name: String,
}

async fn my_skills_rm(State(app): S, Json(b): Json<SkillNameBody>) -> ApiResult {
    app.forget_skill(&b.name)?;
    Ok(ok())
}

/// What `/` completes to in a sandbox's Claude session. Read-only, and
/// never starts a stopped sandbox (svc/commands.rs).
async fn sandbox_commands(State(app): S, Path(name): Path<String>) -> ApiResult {
    Ok(ok_with(app.sandbox_commands(&sandbox(&name)?).await?))
}

/// The skills a sandbox has that could be kept.
async fn sandbox_skills(State(app): S, Path(name): Path<String>) -> ApiResult {
    Ok(ok_with(app.sandbox_skills(&sandbox(&name)?).await?))
}

#[derive(Deserialize)]
struct KeepSkillBody {
    origin: sbxw_core::my_skills::Origin,
    name: String,
    #[serde(default)]
    replace: bool,
}

/// Keep one: on the UI listener only, since it reaches every later sandbox.
async fn keep_skill(State(app): S, Path(name): Path<String>, Json(b): Json<KeepSkillBody>) -> ApiResult {
    Ok(warnings(app.keep_skill(&sandbox(&name)?, b.origin, &b.name, b.replace).await?))
}

#[derive(Deserialize)]
struct ChatBody {
    #[serde(default)]
    name: Option<String>,
    /// As for create.
    #[serde(default)]
    approved: Vec<String>,
}

async fn chat(State(app): S, Json(b): Json<ChatBody>) -> Result<Response, ApiError> {
    let name = match non_blank(b.name) {
        Some(n) => sandbox(&n)?,
        None => names::mint_chat_name(u32::from_str_radix(&sbxw_core::ids::random_hex(4), 16).unwrap_or(0)).into(),
    };
    let out = app.create_chat(name.clone(), b.approved).await;
    bring_up_answer(out, json!({ "name": name }))
}

#[derive(Deserialize)]
struct ChatPushBody {
    text: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    fresh: bool,
    #[serde(default)]
    session: bool,
    #[serde(default)]
    thread: Option<String>,
}

#[derive(Deserialize)]
struct CarvePreviewBody {
    /// The main workspace.
    path: String,
    #[serde(default)]
    mounts: Vec<MountEntry>,
    #[serde(default)]
    carve: Vec<sbxw_core::config::Carve>,
    /// The host as the create body names it (empty is this machine).
    #[serde(default)]
    host: Option<String>,
}

/// How many unshared entries a preview lists.
const PREVIEW_UNSHARED: usize = 200;

/// What the planner would mount for a create body's folders and carves, on
/// the real directory listing. Creates nothing.
async fn carve_preview(State(app): S, Json(b): Json<CarvePreviewBody>) -> Result<Json<Value>, ApiError> {
    let fail = |e: String| Ok(Json(json!({ "ok": false, "error": e })));
    let host_name = non_blank(b.host).unwrap_or_default();
    let sref = match host_name.is_empty() {
        true => SandboxRef::local(SandboxName::parse("preview")?),
        false => match SandboxRef::parse(&format!("{host_name}{}preview", names::REF_SEP)) {
            Ok(r) => r,
            Err(e) => return fail(e.to_string()),
        },
    };
    let out: anyhow::Result<_> = async {
        let host = app.host_for(&sref).await?;
        let (stub, mask) = app.carve_dirs(&sref).await?;
        let mut cfg = app.daemon_config();
        let mounts: Vec<(String, bool)> = b.mounts.into_iter().map(|m| (m.path, m.readonly)).collect();
        let extras = crate::svc::sandboxes::carve_extras(&cfg, &mounts);
        let carves: Vec<_> = std::mem::take(&mut cfg.carve).into_iter().chain(b.carve).collect();
        crate::carving::plan_on(&host, std::path::Path::new(b.path.trim()), &extras, &carves, &stub, &mask, &cfg.workdir).await
    }
    .await;
    let plan = match out {
        Ok(p) => p,
        Err(e) => return fail(format!("{e:#}")),
    };
    let mut warnings = plan.warnings.clone();
    let more = plan.unshared.len().saturating_sub(PREVIEW_UNSHARED);
    if more > 0 {
        warnings.push(format!("{more} more entries will not be visible"));
    }
    Ok(Json(json!({
        "ok": true,
        "mounts": plan.all_mounts().map(|m| json!({ "host": m.host, "target": m.target, "readonly": m.readonly, "mask": m.mask })).collect::<Vec<_>>(),
        "unshared": plan.unshared.iter().take(PREVIEW_UNSHARED).collect::<Vec<_>>(),
        "warnings": warnings,
        "stub": plan.stub,
    })))
}

async fn chat_push(State(app): S, Json(b): Json<ChatPushBody>) -> ApiResult {
    let name = non_blank(b.name).map(|n| sandbox(&n)).transpose()?;
    let thread = non_blank(b.thread).map(|t| ThreadName::parse(&t)).transpose()?;
    let (name, created, thread) = app.chat_push(&b.text, name, b.fresh, b.session, thread).await?;
    Ok(ok_with(json!({ "name": name, "created": created, "thread": thread })))
}

/// The CLI's bring-up: the project's config, its credentials, streamed back
/// as NDJSON — every progress event, then one closing line.
#[derive(Deserialize)]
struct UpBody {
    path: PathBuf,
    #[serde(default)]
    ro: Vec<String>,
    #[serde(default)]
    rw: Vec<String>,
    #[serde(default)]
    config: Option<PathBuf>,
    #[serde(default)]
    chat: bool,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    extra_ports: Vec<WantedPort>,
    #[serde(default)]
    template: sbxw_core::templates::Choice,
    #[serde(default)]
    remote_control: bool,
    #[serde(default)]
    chrome: bool,
    /// Clone this into `path` first when it does not exist yet.
    #[serde(default)]
    git: Option<String>,
    /// The host-access grant lines the person approved at the CLI's prompt.
    #[serde(default)]
    approved: Vec<String>,
    /// `sbxw up --agent`: the person's own pick, as for create.
    #[serde(default)]
    agent: Option<String>,
}

async fn up(State(app): S, Path(name): Path<String>, Json(b): Json<UpBody>) -> Result<Response, ApiError> {
    let name = sandbox(&name)?;
    let agent = picked_agent(b.agent)?;
    let config = match &b.config {
        Some(p) => Config::load(p, std::path::Path::new("/"))?,
        None => app.daemon_config(),
    };
    let req = BringUp {
        name,
        workspace: b.path,
        ro: b.ro,
        rw: b.rw,
        carve: vec![],
        config,
        extra_ports: b.extra_ports,
        chat: b.chat,
        api_key: b.api_key,
        template: b.template,
        remote_control: b.remote_control,
        chrome: b.chrome,
        git: b.git,
        consent: Consent::Check(b.approved),
        agent,
        // The CLI's `--use-api-key`: asked for this sandbox.
        standing_api_key: false,
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let line = |v: Value| format!("{v}\n");
    let progress_tx = tx.clone();
    let sink: sbxw_core::progress::Sink = Arc::new(move |p: Progress| {
        let _ = progress_tx.send(line(json!({ "progress": p })));
    });
    tokio::spawn(async move {
        let out = app.provision(req, Some(sink)).await;
        let last = match out {
            Ok(w) => json!({ "done": true, "ok": true, "warnings": w }),
            Err(e) => json!({ "done": true, "ok": false, "error": format!("{e:#}"), "consent": consent_json(&e) }),
        };
        let _ = tx.send(line(last));
    });
    let stream = tokio_stream::wrappers::UnboundedReceiverStream::new(rx).map(Ok::<_, std::convert::Infallible>);
    Ok(([(header::CONTENT_TYPE, "application/x-ndjson")], Body::from_stream(stream)).into_response())
}

use futures_util::StreamExt;

/// Close every terminal sbxw holds for a sandbox (`sbxw down <name>`).
async fn detach(State(app): S, Path(name): Path<String>) -> ApiResult {
    app.sessions.drop_sandbox(&sandbox(&name)?.to_string());
    Ok(ok())
}

#[derive(Deserialize)]
struct DuplicateBody {
    new_name: String,
}

async fn duplicate(State(app): S, Path(name): Path<String>, Json(b): Json<DuplicateBody>) -> ApiResult {
    let (src, new) = (sandbox(&name)?, sandbox(&b.new_name)?);
    Ok(warnings(app.duplicate(&src, new).await?))
}

#[derive(Deserialize, Default)]
struct RecreateBody {
    /// A template tag: saved from the sandbox before it is removed.
    #[serde(default)]
    snapshot: Option<String>,
}

/// Remove a sandbox and create it again from sbxw's record. The body is
/// optional: with `snapshot`, a template of that tag is saved first, and
/// nothing is removed when the save fails. The answer names the tag saved.
async fn recreate(State(app): S, Path(name): Path<String>, body: axum::body::Bytes) -> ApiResult {
    let name = sandbox(&name)?;
    let snapshot = recreate_snapshot(&body)?;
    let w = app.recreate(&name, snapshot.as_deref()).await?;
    let mut fields = json!({});
    if !w.is_empty() {
        fields["warnings"] = json!(w);
    }
    if let Some(tag) = snapshot {
        fields["snapshot"] = json!(tag);
    }
    Ok(ok_with(fields))
}

/// The tag a recreation's body asks a snapshot under, checked as the
/// template save route checks one. An empty body, as every caller sent
/// before the field existed, asks for none.
fn recreate_snapshot(body: &[u8]) -> Result<Option<String>, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let b: RecreateBody = serde_json::from_slice(body).map_err(|e| ApiError::bad(format!("the body is not what a recreation takes: {e}")))?;
    match b.snapshot {
        None => Ok(None),
        Some(tag) => {
            let tag = policy::clean_arg(&tag, "snapshot")?;
            if tag.contains(char::is_whitespace) {
                return Err(ApiError::bad(format!("'{tag}' is not a template tag")));
            }
            Ok(Some(tag))
        }
    }
}

async fn stop(State(app): S, Path(name): Path<String>) -> ApiResult {
    let sb = sandbox(&name)?;
    // The bring-up's kit-startup watch ends first: its next look would start it again.
    app.timing_stop_watch(&sb);
    app.sbx_for(&sb).await?.stop(&sb.name).await?;
    // Its agent stopped with it: a later start is a new conversation.
    app.lead_gone(&sb);
    // Its Chromium stopped with it.
    app.browser_set_active(&sb, false);
    Ok(ok())
}

async fn rm(State(app): S, Path(name): Path<String>) -> ApiResult {
    app.remove(&[sandbox(&name)?]).await?;
    Ok(ok())
}

async fn ports(State(app): S, Path(name): Path<String>) -> ApiResult {
    let sb = sandbox(&name)?;
    let list: Vec<Value> = app
        .sbx_for(&sb)
        .await?
        .ports(&sb.name)
        .await
        .into_iter()
        // `active`: false for a mapping a stopped sandbox keeps (sbx 0.55).
        .map(|p| json!({ "spec": p.spec(), "sandbox_port": p.sandbox_port, "proto": p.proto, "host_ip": p.host_ip, "host_port": p.host_port, "active": p.active }))
        .collect();
    Ok(Json(json!({ "ports": list })))
}

#[derive(Deserialize)]
struct PublishBody {
    sandbox_port: u16,
    host_port: Option<u16>,
    host_ip: Option<String>,
    alias: Option<String>,
}

async fn publish(State(app): S, Path(name): Path<String>, Json(b): Json<PublishBody>) -> ApiResult {
    let p = app.publish_port(&sandbox(&name)?, b.sandbox_port, b.host_port, b.host_ip, b.alias).await?;
    Ok(ok_with(json!(p)))
}

#[derive(Deserialize)]
struct CheckQuery {
    #[serde(default)]
    target: String,
}

/// Which rule lets the sandbox reach `target` (sbx 0.54). The target is
/// checked as a host (and port) before anything reaches a command line.
async fn policy_check(State(app): S, Path(name): Path<String>, Query(q): Query<CheckQuery>) -> ApiResult {
    use crate::svc::sandboxes::CheckRefused;
    match app.policy_check(&sandbox(&name)?, &q.target).await {
        Ok(c) => Ok(ok_with(json!(c))),
        Err(CheckRefused::Bad(e)) => Err(ApiError::bad(e)),
        Err(CheckRefused::Failed(e)) => Err(e.into()),
    }
}

/// A sandbox's MCP mode and connected servers (sbx 0.54, `sbx inspect`).
async fn sandbox_mcp(State(app): S, Path(name): Path<String>) -> ApiResult {
    Ok(ok_with(json!(app.sandbox_mcp(&sandbox(&name)?).await?)))
}

async fn ssh_status(State(app): S) -> ApiResult {
    Ok(ok_with(json!(app.ssh_status().await)))
}

/// `sbx setup ssh`, on the person's click (the SSH card's reminder).
async fn ssh_setup(State(app): S) -> ApiResult {
    Ok(ok_with(json!(app.ssh_setup().await?)))
}

#[derive(Deserialize)]
struct SpecBody {
    spec: String,
}

async fn unpublish(State(app): S, Path(name): Path<String>, Json(b): Json<SpecBody>) -> ApiResult {
    let spec = policy::clean_arg(&b.spec, "spec")?;
    let sb = sandbox(&name)?;
    app.sbx_for(&sb).await?.unpublish(&sb.name, &spec).await?;
    Ok(ok())
}

async fn policy_panel(State(app): S, Path(name): Path<String>) -> ApiResult {
    Ok(Json(json!(app.policy_panel(&sandbox(&name)?).await)))
}

#[derive(Deserialize)]
struct RuleBody {
    resources: String,
    decision: Option<String>,
    global: Option<bool>,
    /// HTTP narrowing, as typed: comma-separated methods and `name=value`
    /// query pairs, a path glob.
    #[serde(default)]
    methods: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    query: String,
}

async fn policy_add(State(app): S, Path(name): Path<String>, Json(b): Json<RuleBody>) -> ApiResult {
    let sb = sandbox(&name)?;
    let resources = policy::clean_resources(&b.resources)?;
    let decision = match b.decision.as_deref().unwrap_or("allow") {
        d @ ("allow" | "deny") => d,
        other => return Err(ApiError::bad(format!("unknown decision '{other}' — use allow or deny"))),
    };
    let global = b.global.unwrap_or(false);
    let http = policy::HttpMatch::parse(&b.methods, &b.path, &b.query).map_err(ApiError::bad)?;
    tracing::info!(
        "web UI: adding {decision} network rule for {} — {resources} {}",
        if global { "ALL sandboxes".to_string() } else { format!("sandbox '{sb}'") },
        http.args().join(" ")
    );
    app.sbx_for(&sb).await?.policy_http(decision, (!global).then_some(&sb.name), &resources, &http).await?;
    Ok(ok())
}

#[derive(Deserialize)]
struct RuleRmBody {
    rule: String,
}

async fn policy_rm(State(app): S, Path(name): Path<String>, Json(b): Json<RuleRmBody>) -> ApiResult {
    let sb = sandbox(&name)?;
    let rule = policy::clean_arg(&b.rule, "rule id")?;
    tracing::info!("web UI: removing policy rule {rule} (from sandbox '{sb}' panel)");
    app.sbx_for(&sb).await?.policy_rm(&rule, Some(&sb.name)).await?;
    Ok(ok())
}

/// The GitHub token the sandbox proxy injects into git/gh traffic: sbx's
/// global `github` secret. Only whether it is set is ever read back.
async fn github_token(State(app): S) -> ApiResult {
    let gh = sbxw_core::sysbin::gh().map(|p| p.to_string_lossy().into_owned());
    Ok(ok_with(json!({ "set": app.sbx.secret_has("github").await?, "gh": gh })))
}

/// The global `github` secret as `gh auth token` on this machine, which sbx
/// runs and refreshes itself: nothing is pasted, nothing goes stale.
async fn github_token_gh(State(app): S) -> ApiResult {
    let gh = sbxw_core::sysbin::gh().ok_or_else(|| {
        ApiError::bad(format!("no GitHub CLI found in {} — install it, run `gh auth login`, then try again", sbxw_core::sysbin::GH_DIRS.join(", ")))
    })?;
    tracing::info!("web UI: storing the global `github` secret as `{} auth token`", gh.display());
    app.sbx.secret_set_command("github", &sbxw_core::sysbin::gh_token_command(&gh)).await?;
    Ok(ok())
}

#[derive(Deserialize)]
struct TokenBody {
    token: String,
}

async fn github_token_set(State(app): S, Json(b): Json<TokenBody>) -> ApiResult {
    let token = b.token.trim();
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ApiError::bad("a GitHub token is one word with no spaces — paste it again"));
    }
    tracing::info!("web UI: storing the global `github` secret");
    app.sbx.secret_set("github", token, None).await?;
    Ok(ok())
}

async fn github_token_rm(State(app): S) -> ApiResult {
    tracing::info!("web UI: removing the global `github` secret");
    app.sbx.secret_rm("github").await?;
    Ok(ok())
}

/// What sbx waits for a person to decide, on this machine.
async fn approvals_list(State(app): S) -> ApiResult {
    Ok(ok_with(json!({ "approvals": app.sbx.approvals().await? })))
}

#[derive(Deserialize)]
struct ApprovalBody {
    id: String,
    option: String,
}

/// Only an approval sbx still lists, with an option it offers: a stale page
/// (a port request lapses after 45 s) gets told so rather than sbx's error.
/// The same path as the phone's (`App::approval_answer`).
async fn approval_respond(State(app): S, Json(b): Json<ApprovalBody>) -> ApiResult {
    use crate::svc::remote_approvals::AnswerError;
    match app.approval_answer(&b.id, &b.option).await {
        Ok(a) => {
            tracing::info!("web UI: approval {} for '{}' ({}) → {}", a.id, a.sandbox, a.title, b.option);
            Ok(ok())
        }
        Err(AnswerError::Gone) => Err(ApiError::bad("this request is no longer pending — it was answered, or it lapsed")),
        Err(AnswerError::NotOffered(o)) => Err(ApiError::bad(format!("“{o}” is not one of this request's options"))),
        Err(AnswerError::Sbx(e)) => Err(e.into()),
    }
}

/// sbx's stored secrets, never a value: names and scopes, a custom one's
/// hosts, variable and placeholder, and how many of sbx's entries could not
/// be read (shown as a count, never as invented rows). `default_headers`: a
/// constant, where sbx puts a custom secret that names no header; no stored
/// secret's own headers are read. `sign_ins`: for each
/// agent sbxw runs, whether that same list has an entry of its service for
/// every sandbox, in the core's words. Always this machine's sbx.
async fn secrets_list(State(app): S) -> ApiResult {
    let list = app.sbx.secrets().await?;
    let sign_ins = sign_ins(&list);
    Ok(ok_with(json!({ "secrets": list.rows, "unreadable": list.unreadable, "sign_ins": sign_ins, "default_headers": sbxw_sbx::CUSTOM_SECRET_DEFAULT_HEADERS })))
}

/// One row per agent, in the order of `AgentKind::ALL`: names sbx lists and
/// the core's words ([`sbxw_core::agent_kind::AgentKind::sign_in_words`]),
/// never a value, a placeholder or an account. No word is typed here.
fn sign_ins(list: &sbxw_sbx::SecretList) -> Vec<Value> {
    use sbxw_core::agent_kind::{AgentKind, SignIn};
    AgentKind::ALL
        .into_iter()
        .map(|kind| {
            let service = kind.secret_service();
            let state = SignIn::from_listed(list.has_global(service));
            let (line, command) = kind.sign_in_words(state);
            json!({
                "agent": kind.as_str(),
                "label": kind.label(),
                "provider": kind.provider().label(),
                "service": service,
                "state": state.as_str(),
                "line": line,
                "command": command,
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct CustomSecretBody {
    hosts: Vec<String>,
    env: String,
    value: String,
    /// The only headers sbx puts the value in (`--header`, sbx 0.55); empty
    /// leaves sbx's defaults.
    #[serde(default)]
    headers: Vec<String>,
}

/// The header names of a custom secret as sbx will take them, or the
/// sentence that refuses them; with any name, also that this sbx has
/// `set-custom --header`. Nothing has run when this refuses.
async fn checked_headers(app: &App, raw: &[String]) -> Result<Vec<String>, ApiError> {
    let headers = sbxw_sbx::header_names(raw).map_err(ApiError::bad)?;
    if headers.is_empty() {
        return Ok(headers);
    }
    let (a, b, _) = sbxw_sbx::CUSTOM_SECRET_HEADER_SINCE;
    match app.sbx.known_version().await {
        Some(v) if v >= sbxw_sbx::CUSTOM_SECRET_HEADER_SINCE => Ok(headers),
        Some((x, y, z)) => Err(ApiError::bad(format!("naming a custom secret's headers needs sbx {a}.{b} or newer: this one is {x}.{y}.{z}"))),
        None => Err(ApiError::bad(format!("naming a custom secret's headers needs sbx {a}.{b} or newer: this sbx's version could not be read"))),
    }
}

async fn custom_secret_set(State(app): S, Json(b): Json<CustomSecretBody>) -> ApiResult {
    let hosts: Vec<String> = b.hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
    if hosts.is_empty() {
        return Err(ApiError::bad("name at least one host the secret is for (api.example.com, *.example.com)"));
    }
    if let Some(h) = hosts.iter().find(|h| h.starts_with('-') || h.chars().any(|c| c.is_whitespace() || c == '/' || c == ',')) {
        return Err(ApiError::bad(format!("{h:?} is not a host: one name or pattern per entry, no scheme or path")));
    }
    let env = b.env.trim();
    let valid = env.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && env.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(ApiError::bad("the variable name is letters, digits and _, not starting with a digit"));
    }
    if b.value.is_empty() {
        return Err(ApiError::bad("paste the secret's value"));
    }
    let headers = checked_headers(&app, &b.headers).await?;
    match headers.is_empty() {
        true => tracing::info!("web UI: storing a custom secret for {} as ${env}", hosts.join(", ")),
        false => tracing::info!("web UI: storing a custom secret for {} as ${env}, in the headers {}", hosts.join(", "), headers.join(", ")),
    }
    // sbx 0.54 refuses a second secret for a variable (no update, no
    // duplicate): say what to do, with sbx's own words after it.
    if let Err(e) = app.sbx.secret_set_custom(&hosts, env, &b.value, &headers).await {
        let words = format!("{e:#}");
        if words.contains("already exists") {
            return Err(ApiError::bad(format!("${env} already exists: remove it first to change its value or hosts. sbx: {words}")));
        }
        return Err(e.into());
    }
    // sbx 0.55 substitutes no custom secret shorter than 8 characters: stored
    // as asked, and said beside the answer (whether to refuse it is open).
    let short = b.value.chars().count() < sbxw_sbx::CUSTOM_SECRET_MIN_LEN
        && app.sbx.known_version().await.is_some_and(|v| v >= sbxw_sbx::CUSTOM_SECRET_MIN_LEN_SINCE);
    if short {
        return Ok(ok_with(json!({ "warning": format!(
            "stored, but sbx 0.55 substitutes no custom secret shorter than {} characters: ${env} will reach its hosts as the placeholder",
            sbxw_sbx::CUSTOM_SECRET_MIN_LEN
        ) })));
    }
    Ok(ok())
}

#[derive(Deserialize)]
struct CustomSecretHeadersBody {
    placeholder: String,
    #[serde(default)]
    headers: Vec<String>,
}

/// Name the headers of a stored global custom secret, and nothing else of
/// it. Like the removal, only one sbx lists right now with that placeholder.
/// `note`: what sbx printed, when it printed anything (bounded, never from
/// its table); whether the names replace the stored ones or are added is
/// sbx's to say, and is not known here.
async fn custom_secret_headers(State(app): S, Json(b): Json<CustomSecretHeadersBody>) -> ApiResult {
    let headers = checked_headers(&app, &b.headers).await?;
    if headers.is_empty() {
        return Err(ApiError::bad("name at least one header"));
    }
    let placeholder = b.placeholder.trim();
    let list = app.sbx.secrets().await?;
    let row = list
        .rows
        .iter()
        .find(|r| !placeholder.is_empty() && r.placeholder.as_deref() == Some(placeholder))
        .ok_or_else(|| ApiError::bad("sbx no longer lists this secret: it was removed, or the list is out of date"))?;
    if row.scope != "global" {
        return Err(ApiError::bad(format!("this secret belongs to the sandbox {}; set its headers there with sbx", row.scope)));
    }
    tracing::info!("web UI: setting the headers of the custom secret ${} for {}: {}", row.env.as_deref().unwrap_or("?"), row.hosts.join(", "), headers.join(", "));
    let said = app.sbx.secret_set_custom_headers(placeholder, &headers).await?;
    Ok(match said.is_empty() {
        true => ok(),
        false => ok_with(json!({ "note": said })),
    })
}

/// What `POST /api/settings/plaintext-http` always says beside its answer.
const PLAINTEXT_HTTP_NOTE: &str = "sbx applies most settings within about five seconds; some need `sbx daemon restart`, which sbxw does not run.";

/// Whether this machine's sbx puts credentials in plain-HTTP requests
/// (`secret.allowPlaintextHTTP`): read only.
async fn plaintext_http(State(app): S) -> ApiResult {
    Ok(ok_with(serde_json::to_value(app.sbx.plaintext_http().await?).map_err(anyhow::Error::from)?))
}

#[derive(Deserialize)]
struct PlaintextHttpBody {
    #[serde(default)]
    value: Value,
}

/// Set it to `none` or `localhost`, on this machine's sbx, then read it
/// back. The one place sbxw sets it: a screen calls this after the person
/// confirmed. `all` is never set from here.
async fn plaintext_http_set(State(app): S, Json(b): Json<PlaintextHttpBody>) -> ApiResult {
    let Some(value) = b.value.as_str().filter(|v| matches!(*v, "none" | "localhost")) else {
        return Err(ApiError::bad("sbxw sets this to none or localhost only"));
    };
    let before = app.sbx.plaintext_http().await?;
    if !before.supported {
        return Err(ApiError::bad(before.why.unwrap_or_else(|| "this sbx does not have the setting".into())));
    }
    tracing::info!("web UI: setting sbx's secret.allowPlaintextHTTP to {value}");
    app.sbx.plaintext_http_set(value).await?;
    // The set is done: a read back that fails must not turn it into an error.
    let after = app.sbx.plaintext_http().await.ok().filter(|p| p.supported);
    Ok(ok_with(json!({
        "value": after.as_ref().and_then(|p| p.value),
        "raw": after.map(|p| p.raw).unwrap_or_default(),
        "note": PLAINTEXT_HTTP_NOTE,
    })))
}

// ── Model accounts (T-37) ────────────────────────────────────────────────

fn account_error(e: crate::svc::accounts::AccountError) -> ApiError {
    use crate::svc::accounts::AccountError;
    match e {
        AccountError::Refused(m) => ApiError::bad(m),
        AccountError::Failed(e) => ApiError::from(e),
    }
}

/// A form read from the raw body: a field of the wrong type is refused in
/// fixed words, so serde's message (which may quote a value) never answers.
fn account_form<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|_| ApiError::bad("the account form does not read: label, kind, at, key or reference, base_url, region, project, may_propose, position"))
}

async fn accounts_list(State(app): S) -> ApiResult {
    Ok(ok_with(app.accounts_list().await?))
}

async fn account_add(State(app): S, body: Bytes) -> ApiResult {
    let f = account_form(&body)?;
    drop(body);
    let a = app.account_add(f).await.map_err(account_error)?;
    Ok(ok_with(json!({ "account": a })))
}

async fn account_edit(State(app): S, Path(id): Path<String>, body: Bytes) -> ApiResult {
    let f = account_form(&body)?;
    drop(body);
    let a = app.account_edit(&id, f).await.map_err(account_error)?;
    Ok(ok_with(json!({ "account": a })))
}

async fn account_rm(State(app): S, Path(id): Path<String>) -> ApiResult {
    app.account_remove(&id).await.map_err(account_error)?;
    Ok(ok())
}

#[derive(Deserialize)]
struct SecretRmBody {
    #[serde(default)]
    name: String,
    /// A custom secret's: sbx removes one only by its placeholder.
    #[serde(default)]
    placeholder: String,
}

/// Forget a global secret: a service by the name `sbx secret ls` gives it, a
/// custom one by its placeholder, and only one sbx lists right now.
async fn secret_rm(State(app): S, Json(b): Json<SecretRmBody>) -> ApiResult {
    let placeholder = b.placeholder.trim();
    if !placeholder.is_empty() {
        let list = app.sbx.secrets().await?;
        let row = list
            .rows
            .iter()
            .find(|r| r.placeholder.as_deref() == Some(placeholder))
            .ok_or_else(|| ApiError::bad("sbx no longer lists this secret: it was removed, or the list is out of date"))?;
        if row.scope != "global" {
            return Err(ApiError::bad(format!("this secret belongs to the sandbox {}; remove it there with sbx", row.scope)));
        }
        tracing::info!("web UI: removing the custom secret ${} for {}", row.env.as_deref().unwrap_or("?"), row.hosts.join(", "));
        app.sbx.secret_rm_custom(placeholder).await?;
        return Ok(ok());
    }
    let name = b.name.trim();
    if name.is_empty() || name.starts_with('-') || name.chars().any(|c| c.is_whitespace()) {
        return Err(ApiError::bad("not a secret name"));
    }
    tracing::info!("web UI: removing the global secret {name}");
    app.sbx.secret_rm(name).await?;
    Ok(ok())
}

async fn policy_refresh(State(app): S) -> ApiResult {
    tracing::info!("web UI: refreshing network policy");
    app.sbx.policy_refresh().await?;
    Ok(ok())
}

/// The host's registered MCP servers. They are the host's, not a sandbox's:
/// a sandbox only scopes load and unload.
async fn mcp_list(State(app): S) -> ApiResult {
    Ok(ok_with(json!({ "servers": app.sbx.mcp_ls().await? })))
}

async fn mcp_inspect(State(app): S, Path(server): Path<String>) -> ApiResult {
    let server = mcp::check_name(&server)?;
    Ok(ok_with(json!({ "text": app.sbx.mcp_inspect(&server).await? })))
}

#[derive(Deserialize)]
struct McpSaveBody {
    spec: mcp::McpSpec,
    /// The name being edited: removed once the new spec has been checked.
    replace: Option<String>,
    /// Header placeholder → value, and `client_secret` for a spec with an
    /// OAuth client id; an empty value keeps the stored secret.
    #[serde(default)]
    secrets: BTreeMap<String, String>,
}

/// Create a server, or edit one: sbx has no edit, so it is `rm` then `add`.
/// An OAuth client's secret is stored first (sbx reads it at the add, and a
/// failure to store it then removes nothing); header secrets after, as sbx
/// resolves them per request.
async fn mcp_save(State(app): S, Json(b): Json<McpSaveBody>) -> ApiResult {
    b.spec.add_args()?;
    let name = mcp::check_name(&b.spec.name)?;
    let keys = b.spec.placeholders();
    if let Some(value) = b.secrets.get(mcp::CLIENT_SECRET).filter(|v| !v.is_empty() && b.spec.takes_client_secret()) {
        tracing::info!("web UI: storing the OAuth client secret of MCP server {name}");
        app.sbx.secret_set(&mcp::secret_service(&name, mcp::CLIENT_SECRET), value, None).await?;
    }
    if let Some(old) = &b.replace {
        let old = mcp::check_name(old)?;
        tracing::info!("web UI: replacing MCP server {old} with {name}");
        app.sbx.mcp_rm(&old).await?;
    } else {
        tracing::info!("web UI: adding MCP server {name}");
    }
    app.sbx.mcp_add(&b.spec).await.map_err(|e| match &b.replace {
        Some(old) => anyhow::anyhow!("{old} was removed, but adding {name} failed: {e:#}"),
        None => e,
    })?;
    for (key, value) in b.secrets.iter().filter(|(k, v)| !v.is_empty() && keys.contains(k)) {
        app.sbx.secret_set(&mcp::secret_service(&name, key), value, None).await?;
    }
    Ok(ok())
}

async fn mcp_rm(State(app): S, Path(server): Path<String>) -> ApiResult {
    let server = mcp::check_name(&server)?;
    tracing::info!("web UI: removing MCP server {server}");
    app.sbx.mcp_rm(&server).await?;
    Ok(ok())
}

async fn mcp_auth(State(app): S, Path(server): Path<String>) -> ApiResult {
    let server = mcp::check_name(&server)?;
    tracing::info!("web UI: signing in to MCP server {server}");
    let text = app.sbx.mcp_auth(&server).await?;
    Ok(ok_with(json!({ "text": text })))
}

#[derive(Deserialize)]
struct McpServerBody {
    server: String,
}

async fn mcp_load(State(app): S, Path(name): Path<String>, Json(b): Json<McpServerBody>) -> ApiResult {
    let sb = sandbox(&name)?;
    let server = mcp::check_name(&b.server)?;
    tracing::info!("web UI: loading MCP server {server} into '{sb}'");
    app.sbx_for(&sb).await?.mcp_load(&server, &sb.name).await?;
    Ok(ok())
}

async fn mcp_unload(State(app): S, Path(name): Path<String>, Json(b): Json<McpServerBody>) -> ApiResult {
    let sb = sandbox(&name)?;
    let server = mcp::check_name(&b.server)?;
    tracing::info!("web UI: unloading MCP server {server} from '{sb}'");
    app.sbx_for(&sb).await?.mcp_unload(&server, &sb.name).await?;
    Ok(ok())
}

#[derive(Deserialize, Default)]
struct EnvFileBody {
    #[serde(alias = "root")]
    dir: Option<String>,
    save: Option<bool>,
    force: Option<bool>,
}

async fn envfile(State(app): S, Path(name): Path<String>, body: Option<Json<EnvFileBody>>) -> ApiResult {
    let sb = sandbox(&name)?;
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let dir = non_blank(b.dir).map(PathBuf::from);
    let r = app.render_env_file(&sb, dir.as_deref()).await?;
    let mut written = None;
    if b.save.unwrap_or(false) {
        // Beside the workspace, so on the sandbox's host.
        let host = app.host_for(&sb).await?;
        if host.fs.lstat(&r.dest).await?.is_some() && !b.force.unwrap_or(false) {
            return Err(ApiError::conflict(format!("{} already exists — tick overwrite to replace it", r.dest.display())));
        }
        host.fs.write_atomic(&r.dest, r.yaml.as_bytes(), 0o644).await.map_err(|e| ApiError::bad(format!("writing {}: {e:#}", r.dest.display())))?;
        tracing::info!("web UI: wrote environment file {}", r.dest.display());
        written = Some(r.dest.to_string_lossy().into_owned());
    }
    Ok(ok_with(json!({ "yaml": r.yaml, "dest": r.dest, "dir": r.dir, "written": written })))
}

/// What a sandbox mounts, for its Folders dialog.
async fn folders(State(app): S, Path(name): Path<String>) -> ApiResult {
    Ok(ok_with(json!(app.folders(&sandbox(&name)?).await?)))
}

#[derive(Deserialize)]
struct FolderBody {
    path: String,
    /// Where inside the sandbox; empty or absent: the host path.
    #[serde(default)]
    target: Option<String>,
    /// Read-only unless the person switched it off.
    #[serde(default)]
    readonly: Option<bool>,
}

fn folder_answer(r: Result<crate::svc::sandboxes::Folders, crate::svc::sandboxes::CheckRefused>) -> ApiResult {
    use crate::svc::sandboxes::CheckRefused;
    match r {
        Ok(f) => Ok(ok_with(json!(f))),
        Err(CheckRefused::Bad(e)) => Err(ApiError::bad(e)),
        Err(CheckRefused::Failed(e)) => Err(e.into()),
    }
}

/// Add a host folder to a sandbox that runs (`sbx mount`, sbx 0.54),
/// checked as the create dialog's folders are.
async fn folder_add(State(app): S, Path(name): Path<String>, Json(b): Json<FolderBody>) -> ApiResult {
    let sb = sandbox(&name)?;
    folder_answer(app.add_folder(&sb, &b.path, b.target.as_deref().unwrap_or_default(), b.readonly.unwrap_or(true)).await)
}

/// Remove a folder the Folders dialog added (`sbx umount`), the sandbox
/// running or stopped.
async fn folder_rm(State(app): S, Path(name): Path<String>, Json(b): Json<FolderBody>) -> ApiResult {
    let sb = sandbox(&name)?;
    folder_answer(app.remove_folder(&sb, &b.path, b.target.as_deref()).await)
}

async fn paste_image(State(app): S, Path(name): Path<String>, headers: HeaderMap, body: Bytes) -> ApiResult {
    let sb = sandbox(&name)?;
    if body.is_empty() {
        return Err(ApiError::bad("empty image"));
    }
    let ext = match headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim() {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        _ => "png",
    };
    let dest = format!("/tmp/sbxw-pastes/paste-{}.{ext}", crate::now_ms());
    app.sbx_for(&sb).await?.write_file(&sb.name, &dest, &body, false).await?;
    Ok(ok_with(json!({ "path": dest })))
}

/// Largest file the sidebar's upload box takes. It is held in memory on both
/// sides of `sbx exec`, like a file the explorer opens.
const UPLOAD_MAX: usize = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct UploadQuery {
    #[serde(default)]
    name: String,
}

/// A file from the sidebar's upload box, kept under its own name so the path
/// typed into the prompt after it still says what it is.
async fn upload(State(app): S, Path(name): Path<String>, Query(q): Query<UploadQuery>, body: Bytes) -> ApiResult {
    let sb = sandbox(&name)?;
    if body.is_empty() {
        return Err(ApiError::bad("empty file"));
    }
    let dest = app.write_upload(&sb, crate::now_ms(), &q.name, &body).await?;
    tracing::info!("web UI: uploaded {} bytes to '{sb}' at {dest}", body.len());
    Ok(ok_with(json!({ "path": dest })))
}

async fn hosts(State(app): S) -> Json<Value> {
    let app2 = app.clone();
    let list = tokio::task::spawn_blocking(move || app2.hosts.read_block()).await.unwrap_or_default();
    Json(json!(list))
}

// ── Remote hosts ─────────────────────────────────────────────────────────

/// A refusal of a hosts.toml change (a rule broken, a key not confirmed, a
/// host with sandboxes) is the request's fault: 400. A host that cannot be
/// reached stays 503, an unknown one 404, as everywhere else.
fn host_refusal(e: anyhow::Error) -> ApiError {
    let mapped = ApiError::from(e);
    if mapped.status == StatusCode::BAD_GATEWAY {
        ApiError::bad(mapped.message)
    } else {
        mapped
    }
}

fn host_name(raw: &str) -> Result<names::HostName, ApiError> {
    let h = names::HostName::parse(raw)?;
    if h.is_local() {
        return Err(ApiError::bad("'local' is this machine, not a remote host"));
    }
    Ok(h)
}

async fn remote_hosts(State(app): S) -> ApiResult {
    let hosts = app.remote_hosts_view()?;
    // The provision command is run on this machine, by this very binary.
    let sbxw = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "sbxw".into());
    Ok(ok_with(json!({ "hosts": hosts, "sbxw": sbxw })))
}

#[derive(Deserialize)]
struct HostBody {
    #[serde(default)]
    name: String,
    #[serde(flatten)]
    form: crate::svc::hosts::HostForm,
    /// The fingerprints the person confirmed, from `/api/remote-hosts/key`.
    fingerprints: Option<Vec<String>>,
}

async fn remote_host_key(State(app): S, Json(b): Json<HostBody>) -> ApiResult {
    let h = b.form.to_host(b.name.trim()).map_err(host_refusal)?;
    let key = app.host_key(&h).await.map_err(host_refusal)?;
    Ok(ok_with(json!(key)))
}

async fn remote_host_add(State(app): S, Json(b): Json<HostBody>) -> ApiResult {
    app.host_add(b.name.trim(), &b.form, b.fingerprints.as_deref()).await.map_err(host_refusal)?;
    Ok(ok())
}

async fn remote_host_edit(State(app): S, Path(host): Path<String>, Json(b): Json<HostBody>) -> ApiResult {
    let h = host_name(&host)?;
    app.host_edit(h.as_str(), &b.form, b.fingerprints.as_deref()).await.map_err(host_refusal)?;
    Ok(ok())
}

#[derive(Deserialize)]
struct HostRmBody {
    #[serde(default)]
    force: bool,
}

async fn remote_host_rm(State(app): S, Path(host): Path<String>, Json(b): Json<HostRmBody>) -> ApiResult {
    let h = host_name(&host)?;
    app.host_rm(h.as_str(), b.force).await.map_err(host_refusal)?;
    Ok(ok())
}

async fn remote_host_test(State(app): S, Path(host): Path<String>) -> ApiResult {
    let t = app.host_test(&host_name(&host)?).await?;
    Ok(ok_with(json!(t)))
}

/// hosts.toml edited by hand (or by `sbxw host`): pick it up without a restart.
async fn remote_hosts_reload(State(app): S) -> ApiResult {
    app.reload_remotes().map_err(host_refusal)?;
    Ok(ok())
}

#[derive(Deserialize)]
struct CloneBody {
    url: String,
}

async fn remote_host_clone(State(app): S, Path(host): Path<String>, Json(b): Json<CloneBody>) -> ApiResult {
    let path = app.host_clone(&host_name(&host)?, &b.url).await?;
    Ok(ok_with(json!({ "path": path })))
}

// ── Threads, lead ────────────────────────────────────────────────────────

async fn threads(State(app): S, Path(name): Path<String>) -> ApiResult {
    let v = app.threads(&sandbox(&name)?).await;
    Ok(ok_with(json!(v)))
}

async fn repos(State(app): S, Path(name): Path<String>) -> ApiResult {
    let sb = sandbox(&name)?;
    let ws = app
        .store
        .workspace(&sb)
        .ok_or_else(|| ApiError::not_found(format!("sbxw has no workspace recorded for '{sb}'")))?;
    let repos = crate::git::list(&app.host_for(&sb).await?, &ws).await;
    Ok(ok_with(json!({ "workspace": ws, "repos": repos })))
}

async fn worktrees(State(app): S, Path(name): Path<String>) -> ApiResult {
    let (ws, repos) = app.worktree_graph(&sandbox(&name)?).await.map_err(ApiError::not_found)?;
    Ok(ok_with(json!({ "workspace": ws, "repos": repos })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CommitsQuery {
    limit: Option<usize>,
    before: Option<String>,
    #[serde(rename = "ref")]
    branch: Option<String>,
}

/// Why the history cannot be read, as an answer (not an error): no
/// workspace recorded, a host that cannot be reached, a workspace git
/// cannot read. The workspace is mounted from the host at the same path
/// (sbxw creates no `--clone` sandbox), so what the host sees is the
/// sandbox's history; nothing is ever run inside a sandbox for it.
fn not_available(why: String) -> ApiResult {
    Ok(ok_with(json!({ "available": false, "reason": why, "commits": [], "more": false })))
}

/// `GET /api/sandboxes/:name/commits?limit=&before=&ref=`: a page of the
/// workspace's commits, every repo under it with its worktrees' branches,
/// newest first. `limit` 1 to 200 (50); `before` a hash (the page after
/// it); `ref` one branch. Authors' names only, never an email.
async fn commits(State(app): S, Path(name): Path<String>, Query(q): Query<CommitsQuery>) -> ApiResult {
    use sbxw_core::commits as hist;
    let sb = sandbox(&name)?;
    let limit = q.limit.unwrap_or(hist::PAGE_DEFAULT);
    if !(1..=hist::PAGE_MAX).contains(&limit) {
        return Err(ApiError::bad(format!("limit is 1 to {}", hist::PAGE_MAX)));
    }
    let before = non_blank(q.before);
    if let Some(b) = &before {
        hist::valid_hash(b).map_err(ApiError::bad)?;
    }
    let branch = non_blank(q.branch);
    if let Some(b) = &branch {
        hist::valid_branch(b).map_err(ApiError::bad)?;
    }
    let Some(ws) = app.store.workspace(&sb) else {
        return not_available(format!("sbxw has no workspace recorded for '{sb}'"));
    };
    let host = match app.host_for(&sb).await {
        Ok(h) => h,
        Err(e) => return not_available(format!("the host of '{sb}' cannot be reached: {e:#}")),
    };
    let ask = crate::git::CommitAsk { branch: branch.as_deref(), before: before.as_deref(), limit };
    match crate::git::commits(&host, &ws, &ask).await {
        Ok(page) => Ok(ok_with(json!({
            "available": true, "workspace": ws, "repos": page.repos, "commits": page.commits, "more": page.more,
            "limits": { "page_max": hist::PAGE_MAX, "walk_max": hist::WALK_MAX },
        }))),
        Err(why) => not_available(why),
    }
}

/// `GET /api/sandboxes/:name/commits/:hash`: one commit, its files with
/// their counts and its patch, capped (64 KiB a file, 512 KiB in all, 300
/// files; binary files named, never dumped), `truncated` when cut.
async fn commit_detail(State(app): S, Path((name, hash)): Path<(String, String)>) -> ApiResult {
    use sbxw_core::commits as hist;
    let sb = sandbox(&name)?;
    let hash = hist::valid_hash(&hash).map_err(ApiError::bad)?.to_string();
    let Some(ws) = app.store.workspace(&sb) else {
        return not_available(format!("sbxw has no workspace recorded for '{sb}'"));
    };
    let host = match app.host_for(&sb).await {
        Ok(h) => h,
        Err(e) => return not_available(format!("the host of '{sb}' cannot be reached: {e:#}")),
    };
    match crate::git::commit_detail(&host, &ws, &hash).await {
        Ok(Some(d)) => Ok(ok_with(json!({
            "available": true, "commit": d, "truncated": d.truncated,
            "limits": { "file": hist::PATCH_FILE_MAX, "total": hist::PATCH_TOTAL_MAX, "files": hist::FILES_MAX, "file_lines": hist::FILE_LINES_MAX },
        }))),
        Ok(None) => Err(ApiError::not_found(format!("no commit {hash} in the workspace of '{sb}'"))),
        Err(why) => not_available(why),
    }
}

async fn thread_status(State(app): S, Path((name, thread)): Path<(String, String)>) -> ApiResult {
    let (sb, t) = (sandbox(&name)?, ThreadName::parse(&thread)?);
    let dir = app.settle_thread_repo(&sb, &t, None).await?;
    // A session in the main checkout has no worktree or branch to lose:
    // closing it only ends the session.
    if app.is_same_worktree(&sb, &t) {
        return Ok(ok_with(json!({ "status": {
            "worktree": dir, "branch": "", "base": "", "has_branch": false, "dirty": 0, "ahead": 0,
            "same_worktree": true,
        } })));
    }
    // A shared plan's thread leaves its plan: the shared worktree is not its
    // to remove, unless it is the last thread (and the worktree holds
    // nothing — the daemon checks again when it closes).
    if let Some(team) = app.team_for(&sb, &t) {
        let last = app.plans.lock().unwrap().team_of(&sb.to_string(), t.as_str()).is_some_and(|p| p.threads.len() == 1);
        return Ok(ok_with(json!({ "status": {
            "worktree": format!("{}/.sbxw-worktrees/{}", dir.trim_end_matches('/'), team.worktree),
            "branch": "", "base": "", "has_branch": false, "dirty": 0, "ahead": 0,
            "team": team.plan, "last": last,
        } })));
    }
    let st = app.sbx_for(&sb).await?.thread_status(&sb.name, &dir, &t).await?;
    Ok(ok_with(json!({ "status": st })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CloseBody {
    discard: bool,
    delete_branch: bool,
}

async fn thread_close(State(app): S, Path((name, thread)): Path<(String, String)>, Json(b): Json<CloseBody>) -> ApiResult {
    let (sb, t) = (sandbox(&name)?, ThreadName::parse(&thread)?);
    app.close_thread(&sb, &t, b.discard, b.delete_branch).await?;
    Ok(ok())
}

/// The Team click: `/lead` is typed only into an idle agent; otherwise the
/// lead waits for one (`waiting` in `/api/lead-states`).
async fn lead(State(app): S, Path(name): Path<String>) -> ApiResult {
    app.lead_request(&sandbox(&name)?).await?;
    Ok(ok())
}

/// Cancel a lead `waiting` or `activating`: 409 when there is none.
async fn lead_cancel(State(app): S, Path(name): Path<String>) -> ApiResult {
    app.lead_cancel(&sandbox(&name)?).map_err(ApiError::conflict)?;
    Ok(ok())
}

#[derive(serde::Deserialize)]
struct SessionEndBody {
    /// `<pid>:<start>`, as `/api/lead-states` lists it in `others`.
    proc: String,
}

/// The person ends an old copy of a sandbox's main session (svc::lead,
/// `end_session`). Only here, on the UI router.
async fn session_end(State(app): S, Path(name): Path<String>, Json(b): Json<SessionEndBody>) -> ApiResult {
    let ended = app.end_session(&sandbox(&name)?, b.proc.trim()).await.map_err(ApiError::conflict)?;
    Ok(ok_with(json!({ "ended": ended })))
}

async fn lead_end(State(app): S, Path(name): Path<String>) -> ApiResult {
    app.lead_end(&sandbox(&name)?).await;
    Ok(ok())
}

/// The session to start Remote Control in: a thread's, else the main one.
#[derive(Deserialize, Default)]
struct RemoteControlBody {
    #[serde(default)]
    thread: Option<String>,
}

impl RemoteControlBody {
    fn kind(b: Option<Json<Self>>) -> Result<SessionKind, ApiError> {
        Ok(match non_blank(b.map(|Json(b)| b).unwrap_or_default().thread) {
            Some(t) => SessionKind::Thread(ThreadName::parse(&t)?),
            None => SessionKind::Agent,
        })
    }
}

/// What the button shows and decides from: how Claude is signed in, and
/// whether Remote Control is on in this pane's session.
#[derive(Deserialize)]
struct RemoteStateQuery {
    #[serde(default)]
    thread: Option<String>,
}

async fn remote_state(State(app): S, Path(name): Path<String>, Query(q): Query<RemoteStateQuery>) -> ApiResult {
    let kind = RemoteControlBody::kind(Some(Json(RemoteControlBody { thread: q.thread })))?;
    let sb = sandbox(&name)?;
    // The panes poll this. A sandbox whose agent has no Remote Control is
    // not concerned: it is answered off, with the reason, and its sandbox
    // is not asked. Starting it and the switch to a login stay refused.
    if let Some(why) = app.unsupported(&sb, sbxw_core::agent_kind::Feature::RemoteControl) {
        return Ok(ok_with(json!({ "login": null, "active": false, "advice": null, "unsupported": why })));
    }
    let state = app.remote_state(&sb, &kind).await?;
    let login = match state.login {
        sbxw_core::remote::Login::Full => "full",
        sbxw_core::remote::Login::TokenOnly => "token",
        sbxw_core::remote::Login::Missing => "missing",
        sbxw_core::remote::Login::ApiKeyHelper => "helper",
    };
    let advice = (state.login == sbxw_core::remote::Login::ApiKeyHelper).then(|| sbxw_core::remote::helper_advice(&name));
    Ok(ok_with(json!({ "login": login, "active": state.active, "advice": advice })))
}

async fn remote_control(State(app): S, Path(name): Path<String>, b: Option<Json<RemoteControlBody>>) -> ApiResult {
    app.remote_control(&sandbox(&name)?, RemoteControlBody::kind(b)?).await?;
    Ok(ok())
}

async fn remote_login(State(app): S, Path(name): Path<String>, b: Option<Json<RemoteControlBody>>) -> ApiResult {
    app.switch_to_login(&sandbox(&name)?, RemoteControlBody::kind(b)?).await?;
    Ok(ok())
}

// ── Plans ────────────────────────────────────────────────────────────────

/// Every plan, each with the `merge_status` the desktop's plan screens draw
/// ([`App::plans_listed`]).
async fn plans(State(app): S) -> Json<Value> {
    Json(json!(app.plans_listed()))
}

#[derive(Deserialize)]
struct ApproveBody {
    threads: Vec<PlanThread>,
    /// The dialog's choice; the proposal's when absent.
    #[serde(default)]
    variant: Option<Variant>,
    /// The person cleared the proposed test command in the dialog: the plan
    /// is approved without one. The command itself is never sent here.
    #[serde(default)]
    clear_tests: bool,
    /// The person's optional note to the lead, at most 2000 characters
    /// (refused when longer). Drafted remarks not sent are dropped.
    #[serde(default)]
    note: Option<String>,
}

async fn plan_approve(State(app): S, Path(id): Path<String>, Json(b): Json<ApproveBody>) -> ApiResult {
    let tests = if b.clear_tests { sbxw_core::plans::TestsChoice::Clear } else { sbxw_core::plans::TestsChoice::Approve };
    let plan = app.plan_approve_noted(&id, b.threads, b.variant, tests, b.note.as_deref()).await?;
    Ok(ok_with(json!({ "plan": plan })))
}

/// What the review screen draws of plan `id` (`svc::plans::review`).
async fn plan_review(State(app): S, Path(id): Path<String>) -> ApiResult {
    Ok(ok_with(json!({ "review": app.plan_review_view(&id).map_err(ApiError::not_found)? })))
}

#[derive(Deserialize)]
struct DiffQuery {
    from: u32,
    to: u32,
}

/// What changed between two versions of plan `id`.
async fn plan_diff(State(app): S, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<DiffQuery>) -> ApiResult {
    Ok(ok_with(json!({ "diff": app.plan_diff_view(&id, q.from, q.to)? })))
}

/// The person drafts a remark on the current version of a pending plan.
async fn plan_remark_draft(State(app): S, Path(id): Path<String>, Json(b): Json<sbxw_core::plans::RemarkDraft>) -> ApiResult {
    let (remark, review) = app.plan_draft_remark(&id, b)?;
    Ok(ok_with(json!({ "remark": remark, "review": review })))
}

#[derive(Deserialize)]
struct RemarkEditBody {
    text: String,
}

/// The person changes the words of a draft remark.
async fn plan_remark_edit(State(app): S, Path((id, remark)): Path<(String, String)>, Json(b): Json<RemarkEditBody>) -> ApiResult {
    Ok(ok_with(json!({ "review": app.plan_edit_draft(&id, &remark, &b.text)? })))
}

/// The person deletes a draft remark.
async fn plan_remark_drop(State(app): S, Path((id, remark)): Path<(String, String)>) -> ApiResult {
    Ok(ok_with(json!({ "review": app.plan_drop_draft(&id, &remark)? })))
}

/// The person's Ask for changes: every draft sent to the lead as one round.
async fn plan_ask_changes(State(app): S, Path(id): Path<String>) -> ApiResult {
    let (plan, round) = app.plan_ask_changes(&id)?;
    Ok(ok_with(json!({ "plan": plan, "round": round })))
}

// ── The person's diff review (svc::review) ──────────────────────────────

impl From<crate::svc::review::ReviewError> for ApiError {
    fn from(e: crate::svc::review::ReviewError) -> Self {
        use crate::svc::review::ReviewError as R;
        match e {
            R::Bad(m) => ApiError::bad(m),
            R::NotFound(m) => ApiError::not_found(m),
            R::Conflict(m) => ApiError::conflict(m),
            R::Git(m) => ApiError::new(StatusCode::BAD_GATEWAY, m),
        }
    }
}

/// The sandbox, plan and source of a review route; a source this sbxw does
/// not review is refused.
fn review_path(name: &str, source: &str) -> Result<(SandboxRef, sbxw_core::diff_review::Source), ApiError> {
    Ok((sandbox(name)?, App::review_source(source)?))
}

/// Open or read the review of a plan's source: the review, the range's
/// files and their viewed state, the chapters placed, the lines.
async fn review_open(State(app): S, Path((name, id, source)): Path<(String, String, String)>) -> ApiResult {
    let (sb, source) = review_path(&name, &source)?;
    Ok(ok_with(json!({ "review": app.review_open(&sb, &id, &source).await? })))
}

#[derive(Deserialize)]
struct ReviewFileQuery {
    path: String,
}

/// One file's patch at the review's head.
async fn review_file(State(app): S, Path((name, id, source)): Path<(String, String, String)>, Query(q): Query<ReviewFileQuery>) -> ApiResult {
    let (sb, source) = review_path(&name, &source)?;
    Ok(ok_with(app.review_file(&sb, &id, &source, &q.path).await?))
}

/// The person drafts a remark on the diff.
async fn review_draft(State(app): S, Path((name, id, source)): Path<(String, String, String)>, Json(b): Json<sbxw_core::diff_review::DiffRemarkDraft>) -> ApiResult {
    let (sb, source) = review_path(&name, &source)?;
    let (remark, review) = app.review_draft(&sb, &id, &source, b).await?;
    Ok(ok_with(json!({ "remark": remark, "review": review })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ReviewEditBody {
    text: Option<String>,
    to: Option<sbxw_core::diff_review::Addressee>,
}

/// The person changes a draft's words, its addressee, or both.
async fn review_edit(State(app): S, Path((name, id, source, remark)): Path<(String, String, String, String)>, Json(b): Json<ReviewEditBody>) -> ApiResult {
    let (sb, source) = review_path(&name, &source)?;
    Ok(ok_with(json!({ "review": app.review_edit(&sb, &id, &source, &remark, b.text.as_deref(), b.to)? })))
}

/// The person deletes a draft.
async fn review_drop(State(app): S, Path((name, id, source, remark)): Path<(String, String, String, String)>) -> ApiResult {
    let (sb, source) = review_path(&name, &source)?;
    Ok(ok_with(json!({ "review": app.review_drop(&sb, &id, &source, &remark)? })))
}

#[derive(Deserialize)]
struct ReviewSendBody {
    to: sbxw_core::diff_review::Addressee,
}

/// Send round: every draft to one addressee, as one round.
async fn review_send(State(app): S, Path((name, id, source)): Path<(String, String, String)>, Json(b): Json<ReviewSendBody>) -> ApiResult {
    let (sb, source) = review_path(&name, &source)?;
    let (round, review) = app.review_send(&sb, &id, &source, b.to)?;
    Ok(ok_with(json!({ "round": round, "review": review })))
}

#[derive(Deserialize)]
struct ReviewViewedBody {
    path: String,
    head: String,
    #[serde(default = "yes")]
    viewed: bool,
}

/// The person marks a file viewed, or not.
async fn review_viewed(State(app): S, Path((name, id, source)): Path<(String, String, String)>, Json(b): Json<ReviewViewedBody>) -> ApiResult {
    let (sb, source) = review_path(&name, &source)?;
    Ok(ok_with(json!({ "review": app.review_viewed(&sb, &id, &source, &b.path, &b.head, b.viewed).await? })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RefuseBody {
    note: Option<String>,
}

async fn plan_refuse(State(app): S, Path(id): Path<String>, Json(b): Json<RefuseBody>) -> ApiResult {
    let plan = app.plan_refuse(&id, b.note)?;
    Ok(ok_with(json!({ "plan": plan })))
}

/// The person closes a settled plan from the Kanban.
async fn plan_dismiss(State(app): S, Path(id): Path<String>) -> ApiResult {
    let plan = app.plan_dismiss(&id)?;
    Ok(ok_with(json!({ "plan": plan })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MergeBody {
    close_threads: bool,
    /// The distillate items the person approved; as proposed when absent.
    distillate: Option<Vec<DistillItem>>,
}

async fn plan_merge(State(app): S, Path(id): Path<String>, Json(b): Json<MergeBody>) -> ApiResult {
    let merge = app.plan_merge(&id, b.close_threads, b.distillate).await?;
    Ok(ok_with(json!({ "merge": merge })))
}

/// The person abandons the merge proposed for a plan: nothing is merged.
async fn plan_merge_abandon(State(app): S, Path(id): Path<String>) -> ApiResult {
    let plan = app.plan_abandon_merge(&id).await?;
    Ok(ok_with(json!({ "plan": plan })))
}

/// A sandbox's open batches (`App::batches_view`).
async fn batches(State(app): S, Path(name): Path<String>) -> ApiResult {
    Ok(ok_with(app.batches_view(&sandbox(&name)?)))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct BatchMergeBody {
    close_threads: bool,
}

/// The person's one Merge of a batch Merged to CI (`App::batch_merge`).
/// Only on this listener, behind `guard::ui_guard` (the person's UI token):
/// an agent's sandbox token is for the agent listener, which has no such
/// route, and the phone's routes have none either.
async fn batch_merge(State(app): S, Path(id): Path<String>, Json(b): Json<BatchMergeBody>) -> ApiResult {
    let m = app.batch_merge(&id, b.close_threads).await?;
    let merges: serde_json::Map<String, Value> = m.merges.into_iter().map(|(p, merge)| (p, serde_json::to_value(merge).unwrap_or_default())).collect();
    Ok(ok_with(json!({ "batch": m.batch, "merges": merges })))
}

/// The person abandons a batch: nothing is merged (`App::batch_abandon`).
async fn batch_abandon(State(app): S, Path(id): Path<String>) -> ApiResult {
    let batch = app.batch_abandon(&id).await?;
    Ok(ok_with(json!({ "batch": batch })))
}

// ── Relay ────────────────────────────────────────────────────────────────

async fn relay_list(State(app): S) -> Json<Value> {
    Json(json!({ "requests": app.relay_list() }))
}

#[derive(Deserialize)]
struct RouteBody {
    to: String,
}

async fn relay_route(State(app): S, Path(id): Path<String>, Json(b): Json<RouteBody>) -> ApiResult {
    app.relay_route(&id, &sandbox(&b.to)?)?;
    Ok(ok())
}

#[derive(Deserialize)]
struct RelayApproveBody {
    #[serde(default)]
    answer: Option<String>,
    #[serde(default)]
    images: Vec<String>,
}

async fn relay_approve(State(app): S, Path(id): Path<String>, Json(b): Json<RelayApproveBody>) -> ApiResult {
    app.relay_approve(&id, b.answer.as_deref(), &b.images)?;
    Ok(ok())
}

#[derive(Deserialize, Default)]
struct DenyBody {
    #[serde(default)]
    note: Option<String>,
}

async fn relay_deny(State(app): S, Path(id): Path<String>, Json(b): Json<DenyBody>) -> ApiResult {
    app.relay_deny(&id, b.note.as_deref())?;
    Ok(ok())
}

#[derive(Deserialize)]
struct RelayPublishBody {
    text: String,
}

/// The person publishes a round about a ticket on its issue instead of
/// answering it (`App::relay_publish`).
async fn relay_publish(State(app): S, Path(id): Path<String>, Json(b): Json<RelayPublishBody>) -> ApiResult {
    app.relay_publish(&id, &b.text).map_err(ApiError::conflict)?;
    Ok(ok())
}

// ── Files ────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct PathQuery {
    path: Option<String>,
    /// A remote host's folders instead of this machine's.
    #[serde(default)]
    host: Option<String>,
}

/// Host folders for the create dialog's picker: this machine's, or with
/// `host=<name>` a remote host's, through the same `HostFs`.
async fn fs_browse(State(app): S, Query(q): Query<PathQuery>) -> ApiResult {
    let host = match non_blank(q.host) {
        None => Host::local(),
        Some(h) => {
            let h = sbxw_core::names::HostName::parse(&h)?;
            if h.is_local() {
                Host::local()
            } else {
                let r = app.remote(&h).await?;
                r.ready().await?;
                r.host.clone()
            }
        }
    };
    let base = match q.path {
        Some(p) => PathBuf::from(p),
        None => host.exec.home().await.unwrap_or_else(|_| "/".into()),
    };
    let dir = host.fs.canonicalize(&base).await.unwrap_or(base);
    let mut entries: Vec<Value> = Vec::new();
    for e in host.fs.read_dir(&dir).await.unwrap_or_default() {
        if e.name.starts_with('.') {
            continue;
        }
        // A link to a folder counts as a folder.
        let path = dir.join(&e.name);
        let is_dir = match e.meta.kind {
            Kind::Dir => true,
            Kind::Symlink => host.fs.stat(&path).await.ok().flatten().is_some_and(|m| m.kind == Kind::Dir),
            _ => false,
        };
        if is_dir {
            entries.push(json!({ "name": e.name, "path": path }));
        }
    }
    entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(Json(json!({ "path": dir, "parent": dir.parent(), "entries": entries })))
}

/// The OS-native folder picker. Dismissing it is not an error, nor a path.
async fn fs_pick() -> ApiResult {
    let picked = tokio::task::spawn_blocking(pick_folder_native)
        .await
        .map_err(|e| ApiError::bad(e.to_string()))??;
    Ok(match picked {
        Some(path) => ok_with(json!({ "path": path })),
        None => Json(json!({ "ok": false, "cancelled": true })),
    })
}

fn pick_folder_native() -> anyhow::Result<Option<String>> {
    use std::process::Command;
    let read = |out: std::process::Output| {
        let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !p.is_empty()).then_some(p)
    };
    if cfg!(target_os = "macos") {
        let out = Command::new(sbxw_core::sysbin::sys_bin("osascript"))
            .args(["-e", r#"POSIX path of (choose folder with prompt "Select workspace folder")"#])
            .output()?;
        return Ok(read(out));
    }
    if let Ok(out) = Command::new(sbxw_core::sysbin::sys_bin("zenity")).args(["--file-selection", "--directory", "--title=Select workspace folder"]).output() {
        return Ok(read(out));
    }
    if let Ok(out) = Command::new(sbxw_core::sysbin::sys_bin("kdialog"))
        .arg("--getexistingdirectory")
        .arg(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
        .output()
    {
        return Ok(read(out));
    }
    anyhow::bail!("no native folder picker found — install zenity or kdialog")
}

/// Starred folders are this machine's: they feed its picker.
async fn favourites_payload(list: Vec<String>) -> Value {
    let fs = Host::local().fs;
    let mut dirs = std::collections::HashSet::new();
    for p in &list {
        if fs.stat(std::path::Path::new(p)).await.ok().flatten().is_some_and(|m| m.kind == Kind::Dir) {
            dirs.insert(p.clone());
        }
    }
    json!({ "favourites": favourites::payload(list, |p| dirs.contains(p)) })
}

async fn favourites_get(State(app): S) -> Json<Value> {
    Json(favourites_payload(app.store.favourites()).await)
}

#[derive(Deserialize)]
struct FavouriteBody {
    path: String,
    favourite: bool,
}

async fn favourites_set(State(app): S, Json(b): Json<FavouriteBody>) -> ApiResult {
    let raw = b.path.trim();
    if raw.is_empty() {
        return Err(ApiError::bad("no folder given"));
    }
    let mut list = app.store.favourites();
    let fs = Host::local().fs;
    let canonical = fs.canonicalize(std::path::Path::new(raw)).await.ok();
    if b.favourite {
        let c = canonical.ok_or_else(|| ApiError::bad(format!("cannot star '{raw}'")))?;
        if !fs.stat(&c).await.ok().flatten().is_some_and(|m| m.kind == Kind::Dir) {
            return Err(ApiError::bad(format!("'{raw}' is not a folder")));
        }
        favourites::star(&mut list, c.to_string_lossy().into_owned())?;
    } else {
        let c = canonical.map(|c| c.to_string_lossy().into_owned());
        favourites::unstar(&mut list, raw, c.as_deref());
    }
    app.store.set_favourites(&list)?;
    let mut payload = favourites_payload(list).await;
    payload["ok"] = true.into();
    Ok(Json(payload))
}

#[derive(Deserialize)]
struct UrlQuery {
    url: String,
}

/// Which sandbox serves the page in a browser tab (the side panel's question).
async fn embed_resolve(State(app): S, Query(q): Query<UrlQuery>) -> ApiResult {
    let origin = sbxw_core::embed::parse_origin(&q.url)
        .ok_or_else(|| ApiError::bad("not a web page: the side panel works on http:// and https:// tabs"))?;
    let all = app.sbx.ls().await;
    let names: Vec<String> = all.iter().map(|s| s.name.clone()).collect();
    // The panel offers only these: a stopped sandbox serves no page to test.
    let running: Vec<&str> = all.iter().filter(|s| s.is_running()).map(|s| s.name.as_str()).collect();
    // Only running sandboxes' ports: a stopped one serves nothing, and sbx
    // 0.55 lists the mappings it keeps (inactive), which would make two
    // candidates of one address.
    let reads = running.iter().filter_map(|n| SandboxName::parse(n).ok()).map(|n| {
        let app = app.clone();
        async move { app.sbx.ports(&n).await.into_iter().map(move |m| (n.to_string(), m)).collect::<Vec<_>>() }
    });
    let ports: Vec<_> = futures_util::future::join_all(reads).await.into_iter().flatten().collect();
    let aliases = app.hosts.read_block();
    let r = sbxw_core::embed::resolve(&origin, &app.store.pairings(), &aliases, &ports, &names);
    Ok(ok_with(json!({
        "host": origin.host,
        "sandbox": r.sandbox,
        "via": r.via.map(|v| v.as_str()),
        "candidates": r.candidates,
        "stale_pairing": r.stale_pairing,
        "sandboxes": names,
        "running": running,
    })))
}

fn pairings_payload(p: std::collections::BTreeMap<String, String>) -> Json<Value> {
    let rows: Vec<Value> = p.into_iter().map(|(host, sandbox)| json!({ "host": host, "sandbox": sandbox })).collect();
    ok_with(json!({ "pairings": rows }))
}

async fn pairings(State(app): S) -> Json<Value> {
    pairings_payload(app.store.pairings())
}

#[derive(Deserialize)]
struct PairBody {
    host: String,
    #[serde(default)]
    sandbox: Option<String>,
}

async fn pair(State(app): S, Json(b): Json<PairBody>) -> ApiResult {
    let sb = non_blank(b.sandbox).ok_or_else(|| ApiError::bad("no sandbox given"))?;
    let mut p = app.store.pairings();
    sbxw_core::embed::set_pairing(&mut p, &b.host, Some(&sb))?;
    app.store.set_pairings(&p)?;
    Ok(pairings_payload(p))
}

async fn unpair(State(app): S, Json(b): Json<PairBody>) -> ApiResult {
    let mut p = app.store.pairings();
    sbxw_core::embed::set_pairing(&mut p, &b.host, None)?;
    app.store.set_pairings(&p)?;
    Ok(pairings_payload(p))
}

/// `.sbxw-artifacts`, read on the host side of the mount.
async fn artifacts_list(State(app): S, Path(name): Path<String>) -> ApiResult {
    let sb = sandbox(&name)?;
    let run = app.codemap_run(&sb.to_string());
    let Some(ws) = app.store.workspace(&sb) else {
        return Ok(Json(json!({ "dir": "", "entries": [], "codemap": null, "lenses": [], "run": run })));
    };
    let dir = ws.join(artifacts::ARTIFACTS_DIR);
    let entries = walk_artifacts(&app.host_for(&sb).await?, &dir).await;
    let (entries, codemap, lenses) = artifacts::fold(entries);
    Ok(Json(json!({ "dir": dir, "entries": entries, "codemap": codemap, "lenses": lenses, "run": run })))
}

/// The deliverables under `root`: allowed extensions, no hidden file or
/// folder, links not followed. One host walk, filtered here because a walk
/// prunes by exact name and "hidden" is a prefix.
async fn walk_artifacts(host: &Host, root: &std::path::Path) -> Vec<artifacts::Entry> {
    if !host.fs.stat(root).await.ok().flatten().is_some_and(|m| m.kind == Kind::Dir) {
        return Vec::new();
    }
    let all = host.fs.walk(root, artifacts::MAX_DEPTH as usize + 1, &[]).await.unwrap_or_default();
    all.into_iter()
        .filter(|(rel, m)| m.kind == Kind::File && !rel.split('/').any(|c| c.starts_with('.')))
        .filter_map(|(rel, m)| {
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
            artifacts::has_allowed_extension(&name).then_some(artifacts::Entry { path: rel, name, size: m.len, modified: m.mtime_secs })
        })
        .collect()
}

/// One file of `.sbxw-artifacts`, canonicalised and checked to stay inside.
async fn artifact_download(State(app): S, Path(name): Path<String>, Query(q): Query<PathQuery>) -> Result<Response, ApiError> {
    let sb = sandbox(&name)?;
    let ws = app.store.workspace(&sb).ok_or_else(|| ApiError::not_found("unknown sandbox"))?;
    let host = app.host_for(&sb).await?;
    let root = host.fs.canonicalize(&ws.join(artifacts::ARTIFACTS_DIR)).await.map_err(|_| ApiError::not_found("no artifacts directory"))?;
    let file = host
        .fs
        .canonicalize(&root.join(q.path.unwrap_or_default()))
        .await
        .map_err(|_| ApiError::not_found("file not found"))?;
    if !file.starts_with(&root) || !host.fs.stat(&file).await.ok().flatten().is_some_and(|m| m.kind == Kind::File) {
        return Err(ApiError::forbidden("invalid path"));
    }
    let data = host.fs.read(&file, sandbox_fs::MAX_FILE).await.map_err(|_| ApiError::not_found("file not found"))?;
    let filename = file.file_name().map(|n| n.to_string_lossy().replace('"', "")).unwrap_or_else(|| "download".into());
    Ok((
        [
            (header::CONTENT_TYPE, artifacts::guess_mime(&filename).to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
            (header::CONTENT_SECURITY_POLICY, "sandbox".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response())
}

#[derive(Deserialize)]
struct FsQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    download: Option<String>,
    #[serde(default)]
    max: Option<u64>,
    #[serde(default)]
    head: Option<String>,
}

async fn sandbox_fs_list(State(app): S, Path(name): Path<String>, Query(q): Query<FsQuery>) -> ApiResult {
    let sb = sandbox(&name)?;
    let ws = app.store.workspace(&sb);
    let (sbx, host) = (app.sbx_for(&sb).await?, app.host_for(&sb).await?);
    let l = sandbox_fs::list(&sbx, &host, &sb.name, ws.as_deref(), &q.path).await.map_err(|e| ApiError::not_found(format!("{e:#}")))?;
    let ws_s = ws.map(|w| w.to_string_lossy().into_owned());
    let artifacts = ws_s.as_ref().map(|w| format!("{}/{}", w.trim_end_matches('/'), artifacts::ARTIFACTS_DIR));
    // Browsed inside the sandbox: a folder added at a path of its own there
    // is shown at that path.
    let mounts: Vec<Value> = app.store.get(&sb).mounts.iter().map(|m| json!({ "path": m.inside(), "readonly": m.readonly })).collect();
    // Shown, so none for an agent without threads; what may be deleted
    // (`sandbox_fs_delete`) still counts every worktree on the disk.
    let worktrees = match app.unsupported(&sb, sbxw_core::agent_kind::Feature::Threads) {
        Some(_) => vec![],
        None => thread_worktrees(&app, &sb).await,
    };
    Ok(ok_with(json!({
        "path": l.path, "parent": l.parent, "entries": l.entries, "offline": l.offline,
        "workspace": ws_s, "artifacts": artifacts, "home": sandbox_fs::SANDBOX_HOME, "mounts": mounts,
        "worktrees": worktrees,
    })))
}

/// Each thread's worktree, and its `.sbxw-artifacts` if any: until merged,
/// deliverables sit on the thread's branch under `.sbxw-worktrees/<thread>`, a
/// dot-folder nobody finds by browsing. Paths match in the sandbox and on the
/// host (the workspace is mounted at its own path).
async fn thread_worktrees(app: &App, sb: &SandboxRef) -> Vec<Value> {
    let Some(ws) = app.store.workspace(sb) else { return vec![] };
    let recorded: std::collections::BTreeMap<String, String> =
        app.store.get(sb).threads.iter().map(|(k, v)| (k.clone(), v.repo.clone())).collect();
    let Ok(host) = app.host_for(sb).await else { return vec![] };
    let mut out = Vec::new();
    for (thread, repo) in crate::git::thread_worktrees(&host, &ws, &recorded).await {
        let Some(root) = crate::git::repo_root(&host, &ws, &repo).await else { continue };
        let dir = root.join(".sbxw-worktrees").join(&thread);
        let arts = dir.join(artifacts::ARTIFACTS_DIR);
        let has = host.fs.stat(&arts).await.ok().flatten().is_some_and(|m| m.kind == Kind::Dir);
        out.push(json!({ "thread": thread, "repo": repo, "path": dir, "artifacts": has.then_some(arts) }));
    }
    out
}

/// What was written lately, wherever: the workspace, the read-write mounts,
/// home and `/tmp` — an agent's file is not always where it was asked to go.
async fn sandbox_fs_recent(State(app): S, Path(name): Path<String>) -> ApiResult {
    let sb = sandbox(&name)?;
    let ws = app.store.workspace(&sb);
    let ws_s = ws.as_ref().map(|w| w.to_string_lossy().into_owned());
    let roots = writable_roots(&app, &sb, ws_s.as_deref());
    let (sbx, host) = (app.sbx_for(&sb).await?, app.host_for(&sb).await?);
    let (files, offline) = sandbox_fs::recent(&sbx, &host, &sb.name, ws.as_deref(), &roots)
        .await
        .map_err(|e| ApiError::not_found(format!("{e:#}")))?;
    Ok(ok_with(json!({
        "files": files, "offline": offline, "roots": roots, "days": sandbox_fs::RECENT_DAYS,
        "workspace": ws_s, "home": sandbox_fs::SANDBOX_HOME,
    })))
}

/// Where an agent writes: the workspace, the read-write mounts, home and
/// `/tmp`. What Recent scans, and the only places a file may be deleted from.
fn writable_roots(app: &App, sb: &SandboxRef, ws: Option<&str>) -> Vec<String> {
    let mut roots: Vec<String> = ws.map(str::to_string).into_iter().collect();
    roots.extend(app.store.get(sb).mounts.iter().filter(|m| !m.readonly).map(|m| m.inside().to_string_lossy().into_owned()));
    roots.extend([sandbox_fs::SANDBOX_HOME.to_string(), "/tmp".to_string()]);
    roots
}

#[derive(Deserialize)]
struct DeleteBody {
    path: String,
}

/// Delete one file or folder — the stray one an agent left somewhere. Not the
/// roots themselves, nor the deliverables folder or the repository's `.git`
/// (see `sandbox_fs::refuse_delete`).
async fn sandbox_fs_delete(State(app): S, Path(name): Path<String>, Json(b): Json<DeleteBody>) -> ApiResult {
    let sb = sandbox(&name)?;
    let ws = app.store.workspace(&sb);
    let ws_s = ws.as_ref().map(|w| w.to_string_lossy().into_owned());
    let roots = writable_roots(&app, &sb, ws_s.as_deref());
    let protected: Vec<String> = ws_s
        .iter()
        .flat_map(|w| {
            let w = w.trim_end_matches('/');
            [format!("{w}/{}", artifacts::ARTIFACTS_DIR), format!("{w}/.git"), format!("{w}/.sbxw-worktrees")]
        })
        // A thread's worktree goes with the thread (Close thread), not from here.
        .chain(thread_worktrees(&app, &sb).await.iter().filter_map(|w| w["path"].as_str().map(str::to_string)))
        .collect();
    if let Some(why) = sandbox_fs::refuse_delete(&b.path, &roots, &protected) {
        return Err(ApiError::forbidden(why));
    }
    let (sbx, host) = (app.sbx_for(&sb).await?, app.host_for(&sb).await?);
    sandbox_fs::delete(&sbx, &host, &sb.name, ws.as_deref(), &b.path, &roots, &protected)
        .await
        .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    Ok(ok_with(json!({ "path": b.path })))
}

/// A file from inside the sandbox, always under `CSP: sandbox` + `nosniff`:
/// an HTML file an agent wrote must never run with the daemon's origin.
async fn sandbox_fs_file(State(app): S, Path(name): Path<String>, Query(q): Query<FsQuery>) -> Result<Response, ApiError> {
    let sb = sandbox(&name)?;
    let ws = app.store.workspace(&sb);
    let max = q.max.unwrap_or(sandbox_fs::MAX_FILE);
    let (sbx, host) = (app.sbx_for(&sb).await?, app.host_for(&sb).await?);
    let data = sandbox_fs::read(&sbx, &host, &sb.name, ws.as_deref(), &q.path, max, q.head.is_some())
        .await
        .map_err(|e| ApiError::not_found(format!("{e:#}")))?;
    let filename = q.path.rsplit('/').next().unwrap_or("download").replace(['"', '\\', '\r', '\n'], "");
    let disposition = if q.download.is_some() { format!("attachment; filename=\"{filename}\"") } else { "inline".into() };
    Ok((
        [
            (header::CONTENT_TYPE, artifacts::guess_mime(&filename).to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_SECURITY_POLICY, "sandbox".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response())
}

/// A whole folder as `<folder>.tar.gz`, packed by `tar` where `read` reads
/// (inside the sandbox, or the workspace on the host when it is stopped), under
/// the file route's headers. Sized first: past the cap (`max`, at most
/// `sandbox_fs::MAX_ARCHIVE`) the answer is 413 with the size and the cap.
/// Logged by size only, never by path.
async fn sandbox_fs_folder(State(app): S, Path(name): Path<String>, Query(q): Query<FsQuery>) -> Result<Response, ApiError> {
    let sb = sandbox(&name)?;
    let ws = app.store.workspace(&sb);
    let max = q.max.unwrap_or(sandbox_fs::MAX_ARCHIVE);
    let (sbx, host) = (app.sbx_for(&sb).await?, app.host_for(&sb).await?);
    let data = sandbox_fs::archive(&sbx, &host, &sb.name, ws.as_deref(), &q.path, max).await.map_err(|e| {
        if sandbox_fs::is_too_large(&e) {
            ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, format!("{e:#}"))
        } else {
            ApiError::not_found(format!("{e:#}"))
        }
    })?;
    tracing::info!(bytes = data.len(), "folder archive sent");
    let filename = sandbox_fs::archive_name(&q.path);
    Ok((
        [
            (header::CONTENT_TYPE, "application/gzip".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
            (header::CONTENT_SECURITY_POLICY, "sandbox".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response())
}

/// A folder's file count and bytes, counted without reading the files, with
/// the archive cap: what the explorers show before a folder download.
async fn sandbox_fs_folder_size(State(app): S, Path(name): Path<String>, Query(q): Query<FsQuery>) -> ApiResult {
    let sb = sandbox(&name)?;
    let ws = app.store.workspace(&sb);
    let (sbx, host) = (app.sbx_for(&sb).await?, app.host_for(&sb).await?);
    let size = sandbox_fs::folder_size(&sbx, &host, &sb.name, ws.as_deref(), &q.path).await.map_err(|e| ApiError::not_found(format!("{e:#}")))?;
    Ok(ok_with(json!({ "path": q.path, "files": size.files, "bytes": size.bytes, "max": sandbox_fs::MAX_ARCHIVE })))
}

// ── Code map ─────────────────────────────────────────────────────────────

async fn codemap_start(State(app): S, Path(name): Path<String>) -> ApiResult {
    let (run, dir) = app.codemap_start(&sandbox(&name)?, None).await?;
    Ok(ok_with(json!({ "run": run, "dir": dir })))
}

#[derive(Deserialize)]
struct LensBody {
    objective: String,
}

async fn codemap_lens(State(app): S, Path(name): Path<String>, Json(b): Json<LensBody>) -> ApiResult {
    let (run, dir) = app.codemap_start(&sandbox(&name)?, Some(&b.objective)).await?;
    Ok(ok_with(json!({ "run": run, "dir": dir })))
}

async fn codemap_runs(State(app): S) -> Json<Value> {
    Json(json!(app.codemap_runs()))
}

// ── The daemon ───────────────────────────────────────────────────────────

async fn health(State(app): S) -> Json<Value> {
    ok_with(json!({
        "version": app.versions.sbxw,
        "sbx": app.versions.sbx,
        // Set on sbx 0.55.0 and 0.55.1, whose daemon restart can remove
        // sandboxes: what to tell the person (sbxw does nothing about it).
        "sbx_warning": app.versions.sbx.as_deref().and_then(sbxw_sbx::version_warning),
        "pid": std::process::id(),
        "web_addr": app.cfg.web_addr,
        "agent_addr": app.cfg.agent_addr,
    }))
}

/// Everything a tab needs to draw itself, in one call. `/api/stream` carries every change from then on.
async fn state(State(app): S) -> Json<Value> {
    Json(json!({
        "sessions": app.session_infos(),
        "relay": app.relay_list(),
        "plans": app.plans_list(),
        "codemap": app.codemap_runs(),
        "leads": app.leading(),
        "lead_states": app.lead_states(),
        "usage": app.usage(),
        "models": { "default": app.cfg.claude_model, "models": app.offered_models() },
        "versions": { "sbxw": app.versions.sbxw, "sbx": app.versions.sbx, "sbx_warning": app.versions.sbx.as_deref().and_then(sbxw_sbx::version_warning) },
        "ssh_refresh_due": app.ssh_status().await.refresh_due,
        // sbxw.toml's terminal colours as the config holds them (empty when
        // unset): the desktop app's picker falls back to these, as the web
        // UI does with the values baked into its page.
        "terminal_colors": {
            "background": app.cfg.terminal_color,
            "bar": app.cfg.terminal_bar_color,
            "text": app.cfg.terminal_text_color,
        },
    }))
}

#[derive(Deserialize)]
struct InitialBody {
    sandbox: String,
}

/// The sandbox a freshly opened page shows (`sbxw web <name>`).
async fn set_initial(State(app): S, Json(b): Json<InitialBody>) -> ApiResult {
    // Any ref: the page opens on it, and a remote one's pane says what is missing.
    let sb = SandboxRef::parse(&b.sandbox)?;
    *app.initial_sandbox.lock().unwrap() = sb.to_string();
    Ok(ok())
}

/// `sbxw down`: stop every session, then exit.
async fn shutdown(State(app): S) -> Json<Value> {
    for (key, s) in app.sessions.all() {
        tracing::info!("shutting down: closing {key}");
        s.kill();
    }
    // Before exit(), which runs no destructor: the speech server is a
    // process of its own and would outlive the daemon, model in memory.
    app.voice_unload();
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        std::process::exit(0);
    });
    ok()
}

/// The thread a WebSocket asks for may choose its repo and model on first open.
pub async fn settle_ws_thread(
    app: &App,
    sb: &SandboxRef,
    kind: &SessionKind,
    repo: Option<&str>,
    model: Option<&str>,
    checkout: bool,
) -> Result<(), String> {
    if let SessionKind::Thread(t) = kind {
        // A first open carries the thread's choices (New thread); a
        // reconnect never does. Only the first may start a thread closed
        // a moment ago (`Sessions::end`).
        if checkout || repo.is_some() || model.is_some() {
            app.sessions.clear_ended(&SessionKey::new(sb.clone(), kind.clone()));
        }
        if checkout {
            app.settle_same_worktree(sb, t).await?;
        }
        if !checkout && (repo.is_some() || model.is_some()) {
            app.settle_thread_repo(sb, t, repo).await?;
        }
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            let m = ModelId::parse(m).map_err(|e| e.to_string())?;
            app.settle_thread_model(sb, t, &m, false)?;
        }
    }
    debug_assert!(*kind != SessionKind::Monitor);
    Ok(())
}

// ── Voice ────────────────────────────────────────────────────────────────

/// The status pills' contract: vocabulary, tones and each sandbox's switch
/// (svc/emphasis.rs). Also pushed as the `emphasis` event when it changes.
async fn emphasis(State(app): S) -> Json<sbxw_core::emphasis::Contract> {
    Json(app.emphasis_contract())
}

async fn voice_status(State(app): S) -> Json<Value> {
    ok_with(app.voice_status())
}

async fn voice_install(State(app): S) -> ApiResult {
    app.voice_install().map_err(ApiError::conflict)?;
    Ok(ok_with(app.voice_status()))
}

async fn voice_cancel(State(app): S) -> ApiResult {
    app.voice_cancel().map_err(ApiError::conflict)?;
    Ok(ok())
}

async fn voice_rm(State(app): S) -> ApiResult {
    app.voice_remove().map_err(ApiError::conflict)?;
    Ok(ok_with(app.voice_status()))
}

/// The body is 16 kHz mono little-endian f32 PCM — the page resamples, so
/// no audio container is parsed here.
async fn voice_transcribe(State(app): S, body: Bytes) -> ApiResult {
    let samples = crate::svc::voice::samples_of(&body)?;
    let secs = samples.len() as f32 / crate::svc::voice::SAMPLE_RATE as f32;
    let t = std::time::Instant::now();
    let text = app
        .voice_transcribe(samples)
        .await
        .map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
    // Masked before it leaves the daemon: the page, a terminal and an agent
    // only ever see this text.
    let safe = app.anonymise(text.trim()).map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
    Ok(ok_with(json!({ "text": safe.text, "masked": safe.count, "audio_s": secs, "ms": t.elapsed().as_millis() as u64 })))
}

/// A message typed or edited in the concierge, masked like dictated words:
/// the page asks just before it sends.
async fn voice_anonymise(State(app): S, Json(b): Json<VoiceSpeakBody>) -> ApiResult {
    let safe = app.anonymise(&b.text).map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
    Ok(ok_with(json!({ "text": safe.text, "masked": safe.count })))
}

#[derive(Deserialize)]
struct VoiceSpeakBody {
    text: String,
}

/// The sound as it is made: 16-bit mono PCM, its rate in `x-sample-rate`.
async fn voice_speak(State(app): S, Json(b): Json<VoiceSpeakBody>) -> ApiResult<Response> {
    crate::svc::voice::check_speech(&b.text)?;
    let speech = app.voice_speak(b.text).await.map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
    let pieces = futures_util::stream::unfold((speech, app), |(mut speech, app)| async move {
        let piece = speech.next().await?;
        app.speech_used();
        Some((Ok::<_, std::convert::Infallible>(Bytes::from(piece)), (speech, app)))
    });
    let rate = sbxw_core::voice::SPEECH_RATE.to_string();
    Ok(([(header::CONTENT_TYPE, "audio/pcm".to_string()), (header::HeaderName::from_static("x-sample-rate"), rate)], Body::from_stream(pieces)).into_response())
}

#[derive(Deserialize, Default)]
struct VoiceWarmBody {
    /// The voice too, not only the recogniser.
    #[serde(default)]
    speech: bool,
}

/// Load the models now, in the background: answers at once. No body warms
/// the recogniser alone.
async fn voice_warm(State(app): S, body: Option<Json<VoiceWarmBody>>) -> Json<Value> {
    app.voice_warm(body.map(|b| b.0.speech).unwrap_or(false));
    ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_refusal_for_consent_is_409_with_the_lines() {
        let e: anyhow::Error = sbxw_core::consent::NeedsApproval { config: "/p/sbxw.toml".into(), grants: vec!["network: x.com".into()] }.into();
        let r = bring_up_answer(Err(e.context("bringing up 'myapp'")), json!({})).unwrap();
        assert_eq!(r.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(body["ok"], false);
        assert_eq!(body["consent"], json!({ "config": "/p/sbxw.toml", "grants": ["network: x.com"] }));
        let r = bring_up_answer(Ok(vec![]), json!({ "name": "chat-1" })).unwrap();
        let body: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(body, json!({ "ok": true, "name": "chat-1" }));
        assert!(bring_up_answer(Err(anyhow::anyhow!("sbx failed")), json!({})).is_err());
    }

    #[test]
    fn a_recreation_body_is_optional_and_its_snapshot_is_a_tag() {
        let tag = |body: &str| recreate_snapshot(body.as_bytes()).map_err(|e| e.message);
        // What every caller sent before the field existed.
        for none in ["", " \n", "{}", r#"{"snapshot":null}"#, r#"{"other":1}"#] {
            assert_eq!(tag(none), Ok(None), "{none:?}");
        }
        assert_eq!(tag(r#"{"snapshot":" myapp-before:1 "}"#), Ok(Some("myapp-before:1".into())));
        assert_eq!(tag(r#"{"snapshot":""}"#), Err("snapshot is required".into()));
        assert_eq!(tag(r#"{"snapshot":"--output"}"#), Err("snapshot must not start with '-' — sbx would read it as a flag".into()));
        assert_eq!(tag(r#"{"snapshot":"a b"}"#), Err("'a b' is not a template tag".into()));
        assert!(tag("snapshot=x").unwrap_err().starts_with("the body is not what a recreation takes"));
        assert!(tag(r#"{"snapshot":7}"#).is_err());
    }

    fn mcp_body(v: Value) -> Json<McpSaveBody> {
        Json(serde_json::from_value(v).unwrap())
    }

    #[tokio::test]
    async fn mcp_an_oauth_client_secret_is_stored_before_the_add_and_never_in_argv() {
        let (_dir, app, fake) = crate::testing::app_with(crate::testing::sbx_answer);
        let spec = json!({ "name": "github", "kind": "remote", "url": "https://api.githubcopilot.com/mcp", "headers": ["Authorization: Bearer ${pat}"], "client_id": "Iv1.abc" });
        let _ = mcp_save(State(app.clone()), mcp_body(json!({ "spec": spec, "secrets": { "client_secret": "s3cr3t-value", "pat": "p4t-value" } }))).await.unwrap();
        let log = fake.log();
        let at = |p: &str| log.iter().position(|l| l.starts_with(p)).unwrap_or_else(|| panic!("{p}: {log:?}"));
        assert!(at("secret set mcp:github:client_secret") < at("mcp add github"), "{log:?}");
        assert!(at("mcp add github") < at("secret set mcp:github:pat"), "{log:?}");
        assert!(log.iter().any(|l| l.contains("--client-id=Iv1.abc")), "{log:?}");
        assert!(!log.iter().any(|l| l.contains("s3cr3t") || l.contains("p4t")), "a secret never in argv: {log:?}");
        let stdins: Vec<String> = fake.stdins.lock().unwrap().iter().map(|b| String::from_utf8_lossy(b).into_owned()).collect();
        assert!(stdins.contains(&"s3cr3t-value".to_string()), "{stdins:?}");
    }

    #[tokio::test]
    async fn mcp_an_empty_client_secret_keeps_the_stored_one_and_none_goes_without_a_client_id() {
        let (_dir, app, fake) = crate::testing::app_with(crate::testing::sbx_answer);
        let spec = json!({ "name": "github", "kind": "remote", "url": "https://x", "client_id": "abc" });
        let _ = mcp_save(State(app.clone()), mcp_body(json!({ "spec": spec, "replace": "github", "secrets": { "client_secret": "" } }))).await.unwrap();
        assert!(!fake.called("secret set"), "{:?}", fake.log());
        assert!(fake.called("mcp rm github") && fake.called("mcp add github"), "{:?}", fake.log());
        let spec = json!({ "name": "plain", "kind": "remote", "url": "https://x" });
        let _ = mcp_save(State(app.clone()), mcp_body(json!({ "spec": spec, "secrets": { "client_secret": "ignored" } }))).await.unwrap();
        assert!(!fake.called("secret set"), "no client id, no client secret: {:?}", fake.log());
        let clash = json!({ "name": "c", "kind": "remote", "url": "https://x", "headers": ["X-K: ${client_secret}"] });
        assert!(mcp_save(State(app), mcp_body(json!({ "spec": clash }))).await.is_err());
    }

    #[tokio::test]
    async fn mcp_a_literal_credential_header_is_refused_before_sbx_is_called() {
        let (_dir, app, fake) = crate::testing::app_with(crate::testing::sbx_answer);
        let spec = json!({ "name": "acme", "kind": "remote", "url": "https://x", "headers": ["Authorization: Bearer ghp_literal0123"] });
        let e = mcp_save(State(app.clone()), mcp_body(json!({ "spec": spec, "replace": "acme", "secrets": { "token": "t0k" } }))).await.unwrap_err();
        assert!(e.message.contains("Authorization carries a credential") && !e.message.contains("ghp_literal"), "{}", e.message);
        assert!(!fake.called("mcp") && !fake.called("secret set"), "nothing reaches sbx, not even the rm of an edit: {:?}", fake.log());
        let spec = json!({ "name": "acme", "kind": "remote", "url": "https://x", "headers": ["Authorization: Bearer ${token}"] });
        let _ = mcp_save(State(app), mcp_body(json!({ "spec": spec, "secrets": { "token": "t0k" } }))).await.unwrap();
        assert!(fake.called("mcp add acme") && fake.called("secret set mcp:acme:token"), "{:?}", fake.log());
    }

    /// The probe sbx 0.54 listed on the person's machine (T-15), with
    /// another placeholder, and a second custom secret scoped to a sandbox.
    const SECRETS_JSON: &str = r#"{ "secrets": [ { "scope": "global", "type": "service", "name": "github", "secret": "*****" } ],
      "shadowed_services": [], "env_only_count": 0, "custom_secrets": [
        { "scope": "global", "targets": ["probe.example.invalid"], "env": "SBXW_PROBE", "placeholder": "sbx-cs-Fx0Fx0Fx0Fx0Fx0F", "secret": "*****" },
        { "scope": "web-app", "targets": ["gitlab.example.com"], "env": "GITLAB_TOKEN", "placeholder": "sbx-cs-Gy1Gy1Gy1Gy1Gy1G", "secret": "*****" },
        { "scope": "global", "env": "BROKEN" } ] }"#;

    fn secrets_fake(a: &[String]) -> sbxw_sbx::runner::Output {
        use sbxw_sbx::runner::Output;
        match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["secret", "ls", "--format", "json"] => Output::ok(SECRETS_JSON),
            ["secret", "set-custom", ..] if a.contains(&"SBXW_PROBE".to_string()) => Output::fail(
                1,
                r#"error: custom secret env "SBXW_PROBE" already exists in scope "_" with placeholder "sbx-cs-Fx0Fx0Fx0Fx0Fx0F""#,
            ),
            _ => crate::testing::sbx_answer(a),
        }
    }

    /// T-15: one row per custom secret with its hosts, variable and
    /// placeholder, an unreadable entry counted; a second Add of a variable
    /// says what to do; Remove goes by the placeholder of a listed global one.
    #[tokio::test]
    async fn custom_secrets_are_listed_whole_refused_twice_and_removed_by_placeholder() {
        let (_dir, app, fake) = crate::testing::app_with(secrets_fake);
        let Json(list) = secrets_list(State(app.clone())).await.unwrap();
        assert_eq!(list["unreadable"], 1, "{list}");
        assert_eq!(list["secrets"][0], json!({ "scope": "global", "kind": "service", "name": "github" }));
        assert!(app.sbx.secret_has("github").await.unwrap());
        assert_eq!(
            list["secrets"][1],
            json!({ "scope": "global", "kind": "custom", "name": "SBXW_PROBE", "hosts": ["probe.example.invalid"], "env": "SBXW_PROBE", "placeholder": "sbx-cs-Fx0Fx0Fx0Fx0Fx0F" })
        );
        assert!(!list.to_string().contains("***"), "no part of a value: {list}");

        // The Codex plan, S2: `sign_ins` says, per agent sbxw runs, what that
        // same list shows for its service. One read of sbx, no other call.
        assert_eq!(fake.log().iter().filter(|c| c.starts_with("secret ls")).count(), 2, "this read and `secret_has`: {:?}", fake.log());
        let absent = json!([
            { "agent": "claude", "label": "Claude Code", "provider": "Anthropic", "service": "anthropic", "state": "absent",
              "line": "sbx lists no Anthropic entry that covers every sandbox", "command": null },
            { "agent": "codex", "label": "Codex", "provider": "OpenAI", "service": "openai", "state": "absent",
              "line": "Not signed in for every sandbox: run this command in a terminal on this Mac", "command": "sbx secret set openai --oauth" },
        ]);
        assert_eq!(list["sign_ins"], absent, "github alone is listed");
        assert_eq!(list.as_object().unwrap().keys().collect::<Vec<_>>(), ["default_headers", "ok", "secrets", "sign_ins", "unreadable"], "nothing else is added");
        // Where sbx puts a custom secret that names no header: a constant, and no header per secret.
        assert_eq!(list["default_headers"], json!(["Authorization", "X-Api-Key", "Api-Key", "X-Auth-Token", "Private-Token", "X-Goog-Api-Key", "DD-API-KEY"]));
        assert!(list["secrets"].as_array().unwrap().iter().all(|r| r.get("headers").is_none()), "{list}");
        // The list as sbx 0.55.0 printed it after the host sign-in, with
        // made-up masks, a placeholder and a field sbxw does not know.
        let signed = |rows: &'static str| {
            crate::testing::app_with(move |a: &[String]| match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                ["secret", "ls", "--format", "json"] => sbxw_sbx::runner::Output::ok(rows),
                ["secret", "ls"] => sbxw_sbx::runner::Output::ok(""),
                _ => crate::testing::sbx_answer(a),
            })
        };
        let states = |list: &Value| list["sign_ins"].as_array().unwrap().iter().map(|r| r["state"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let (_d, both, _f) = signed(
            r#"{ "secrets": [ { "scope": "global", "type": "service", "name": "anthropic", "secret": "sk-ant-MASKED", "account": "person@example.invalid" },
                 { "scope": "global", "type": "service", "name": "openai", "secret": "eyJ-MASKED" } ],
               "custom_secrets": [ { "scope": "global", "targets": ["x.example.invalid"], "env": "X", "placeholder": "sbx-cs-PLACEHOLDER", "secret": "*****" } ] }"#,
        );
        let Json(list) = secrets_list(State(both)).await.unwrap();
        assert_eq!(states(&list), ["present", "present"]);
        assert_eq!(list["sign_ins"][1]["line"], "sbx holds an OpenAI entry for every sandbox");
        assert_eq!(list["sign_ins"][1]["command"], Value::Null, "nothing to run once it is there");
        assert_eq!(list["sign_ins"][0]["line"], "sbx holds an Anthropic entry for every sandbox");
        let said = list["sign_ins"].to_string();
        for never in ["MASKED", "PLACEHOLDER", "person@", "sbx-cs", "oauth", "***"] {
            assert!(!said.contains(never), "only names and the core's words, never {never}: {said}");
        }
        // An entry scoped to one sandbox is not every sandbox's.
        let (_d, scoped, _f) = signed(r#"{ "secrets": [ { "scope": "myapp", "type": "service", "name": "openai", "secret": "*****" } ] }"#);
        let Json(list) = secrets_list(State(scoped)).await.unwrap();
        assert_eq!(states(&list), ["absent", "absent"]);
        assert_eq!(list["sign_ins"][1]["command"], "sbx secret set openai --oauth");
        // No list sbxw can read (an older sbx's output it does not know):
        // not known, and no command, since it may well be there.
        let (_d, unread, _f) = signed("no such format\n");
        let Json(list) = secrets_list(State(unread)).await.unwrap();
        assert_eq!(states(&list), ["unknown", "unknown"]);
        assert_eq!(list["secrets"], json!([]));
        assert_eq!(list["sign_ins"][1]["line"], "sbx's list of secrets could not be read: whether it holds an OpenAI entry for every sandbox is not known");
        assert!(list["sign_ins"].as_array().unwrap().iter().all(|r| r["command"].is_null()), "{list}");
        // sbx failing is the route's error as before: no answer to put rows in.
        let (_d, failing, _f) = crate::testing::app_with(|a: &[String]| match a.first().map(String::as_str) {
            Some("secret") => sbxw_sbx::runner::Output::fail(1, "daemon not running"),
            _ => crate::testing::sbx_answer(a),
        });
        assert!(secrets_list(State(failing)).await.is_err());

        let body = |hosts: &[&str], env: &str| Json(serde_json::from_value::<CustomSecretBody>(json!({ "hosts": hosts, "env": env, "value": "dummy" })).unwrap());
        let e = custom_secret_set(State(app.clone()), body(&["probe.example.invalid"], "SBXW_PROBE")).await.unwrap_err();
        assert!(e.message.starts_with("$SBXW_PROBE already exists: remove it first") && e.message.contains("already exists in scope"), "{}", e.message);
        assert!(!e.message.contains("dummy"));
        let Json(stored) = custom_secret_set(State(app.clone()), body(&["api.example.com"], "OTHER_KEY")).await.unwrap();
        assert_eq!(stored, json!({ "ok": true }), "sbx 0.51 (the fake's) substitutes a short value: nothing to say");

        let rm = |p: &str| Json(serde_json::from_value::<SecretRmBody>(json!({ "placeholder": p })).unwrap());
        let _ = secret_rm(State(app.clone()), rm("sbx-cs-Fx0Fx0Fx0Fx0Fx0F")).await.unwrap();
        assert!(fake.called("secret rm --placeholder sbx-cs-Fx0Fx0Fx0Fx0Fx0F --force"), "{:?}", fake.log());
        let e = secret_rm(State(app.clone()), rm("sbx-cs-Gy1Gy1Gy1Gy1Gy1G")).await.unwrap_err();
        assert!(e.message.contains("belongs to the sandbox web-app"), "{}", e.message);
        let e = secret_rm(State(app), rm("sbx-cs-unknown")).await.unwrap_err();
        assert!(e.message.contains("no longer lists"), "{}", e.message);
        assert_eq!(fake.log().iter().filter(|l| l.starts_with("secret rm")).count(), 1, "only the listed global one: {:?}", fake.log());

        // sbx 0.55 substitutes no value under 8 characters: still stored, said beside the answer.
        let (_dir, app, fake) = crate::testing::app_with(|a| match a.first().map(String::as_str) {
            Some("--version") => sbxw_sbx::runner::Output::ok("sbx version 0.55.2\n"),
            _ => secrets_fake(a),
        });
        let Json(stored) = custom_secret_set(State(app.clone()), body(&["api.example.com"], "OTHER_KEY")).await.unwrap();
        assert!(stored["warning"].as_str().is_some_and(|w| w.contains("shorter than 8") && !w.contains("dummy")), "{stored}");
        assert!(fake.called("secret set-custom"), "stored all the same: {:?}", fake.log());
        let long = Json(serde_json::from_value::<CustomSecretBody>(json!({ "hosts": ["api.example.com"], "env": "OTHER_KEY", "value": "dummy-long" })).unwrap());
        assert_eq!(custom_secret_set(State(app.clone()), long).await.unwrap().0, json!({ "ok": true }));

        // Headers (sbx 0.55): each name a `--header` word in the order given;
        // none, as before. `VALUE` must be in no answer, error or argv.
        const VALUE: &str = "dummy-value-0123";
        let with = |headers: Value| Json(serde_json::from_value::<CustomSecretBody>(json!({ "hosts": ["api.example.com"], "env": "OTHER_KEY", "value": VALUE, "headers": headers })).unwrap());
        let ran = fake.log().len();
        assert_eq!(custom_secret_set(State(app.clone()), with(json!(["X-Probe-Key", " Private-Token "]))).await.unwrap().0, json!({ "ok": true }));
        assert_eq!(fake.log().last().unwrap(), "secret set-custom --host api.example.com --env OTHER_KEY --header X-Probe-Key --header Private-Token --value-stdin");
        assert_eq!(custom_secret_set(State(app.clone()), with(json!([]))).await.unwrap().0, json!({ "ok": true }));
        assert_eq!(fake.log().last().unwrap(), "secret set-custom --host api.example.com --env OTHER_KEY --value-stdin");
        // A bad name, too many, one twice: a sentence, and nothing runs, on either route.
        let set_headers = |p: &str, headers: Value| Json(serde_json::from_value::<CustomSecretHeadersBody>(json!({ "placeholder": p, "headers": headers })).unwrap());
        const LISTED: &str = "sbx-cs-Fx0Fx0Fx0Fx0Fx0F";
        let ran = fake.log().len() - ran;
        assert_eq!(ran, 2, "{:?}", fake.log());
        let ran = fake.log().len();
        for (bad, sentence) in [
            (json!(["X Key"]), r#""X Key" is not a header name: letters, digits, - and _, starting with a letter"#),
            (json!(["-X"]), r#""-X" is not a header name: letters, digits, - and _, starting with a letter"#),
            (json!(["X-Key", ""]), r#""" is not a header name: letters, digits, - and _, starting with a letter"#),
            (json!(["X-Key: v"]), r#""X-Key: v" is not a header name: letters, digits, - and _, starting with a letter"#),
            (json!(["X".repeat(65)]), "a header name is 64 characters at most"),
            (json!(["A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "A9"]), "name 8 headers at most"),
            (json!(["X-Key", "x-KEY"]), "the header x-KEY is named twice"),
        ] {
            assert_eq!(custom_secret_set(State(app.clone()), with(bad.clone())).await.unwrap_err().message, sentence);
            assert_eq!(custom_secret_headers(State(app.clone()), set_headers(LISTED, bad)).await.unwrap_err().message, sentence);
        }
        assert_eq!(custom_secret_headers(State(app.clone()), set_headers(LISTED, json!([]))).await.unwrap_err().message, "name at least one header");
        let no_headers = Json(serde_json::from_value::<CustomSecretHeadersBody>(json!({ "placeholder": LISTED })).unwrap());
        assert_eq!(custom_secret_headers(State(app.clone()), no_headers).await.unwrap_err().message, "name at least one header");
        assert_eq!(fake.log().len(), ran, "a refused header runs nothing: {:?}", fake.log());

        // The headers of a stored one: the list is read again, then exactly
        // the placeholder and the names; only a global entry still listed.
        let done = custom_secret_headers(State(app.clone()), set_headers(LISTED, json!(["X-Probe-Key", "Authorization"]))).await.unwrap().0;
        assert_eq!(done, json!({ "ok": true }), "sbx printed nothing: no note");
        assert_eq!(fake.log()[ran..], ["secret ls --format json", "secret set-custom --placeholder sbx-cs-Fx0Fx0Fx0Fx0Fx0F --header X-Probe-Key --header Authorization"]);
        let e = custom_secret_headers(State(app.clone()), set_headers("sbx-cs-Gy1Gy1Gy1Gy1Gy1G", json!(["X-Key"]))).await.unwrap_err();
        assert_eq!(e.message, "this secret belongs to the sandbox web-app; set its headers there with sbx");
        for gone in ["sbx-cs-unknown", "", "  "] {
            let e = custom_secret_headers(State(app.clone()), set_headers(gone, json!(["X-Key"]))).await.unwrap_err();
            assert_eq!(e.message, "sbx no longer lists this secret: it was removed, or the list is out of date");
        }
        assert_eq!(fake.log().iter().filter(|l| l.contains("--placeholder")).count(), 1, "only the listed global one: {:?}", fake.log());
        assert!(!fake.calls.lock().unwrap().iter().flatten().any(|a| a.contains(VALUE) || a.contains("dummy")), "a value is never an argument");

        // An sbx older than 0.55 (the default fake is 0.51), or one whose
        // version does not read: refused in a sentence, nothing stored.
        for (version, sentence) in [
            ("sbx version 0.54.3\n", "naming a custom secret's headers needs sbx 0.55 or newer: this one is 0.54.3"),
            ("no version here\n", "naming a custom secret's headers needs sbx 0.55 or newer: this sbx's version could not be read"),
        ] {
            let (_d, old, fake) = crate::testing::app_with(move |a| match a.first().map(String::as_str) {
                Some("--version") => sbxw_sbx::runner::Output::ok(version),
                _ => secrets_fake(a),
            });
            assert_eq!(custom_secret_set(State(old.clone()), with(json!(["X-Key"]))).await.unwrap_err().message, sentence);
            assert_eq!(custom_secret_headers(State(old.clone()), set_headers(LISTED, json!(["X-Key"]))).await.unwrap_err().message, sentence);
            assert!(!fake.called("secret"), "{:?}", fake.log());
            // Without a header the old sbx stores as it always did.
            assert_eq!(custom_secret_set(State(old), with(json!([]))).await.unwrap().0, json!({ "ok": true }));
        }

        // What sbx printed comes back as `note`: bounded, and nothing from
        // its table on (made-up words; the table is 0.54's, with a SECRET column).
        let (_d, chatty, _f) = crate::testing::app_with(|a| match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["--version"] => sbxw_sbx::runner::Output::ok("sbx version 0.57.0\n"),
            ["secret", "set-custom", "--placeholder", ..] => sbxw_sbx::runner::Output::ok(
                "Headers updated: X-Probe-Key\n\n  SCOPE      TARGETS                 ENV          PLACEHOLDER               SECRET\n  (global)   probe.example.invalid   SBXW_PROBE   sbx-cs-Fx0Fx0Fx0Fx0Fx0F   dummy*****\n",
            ),
            _ => secrets_fake(a),
        });
        let done = custom_secret_headers(State(chatty), set_headers(LISTED, json!(["X-Probe-Key"]))).await.unwrap().0;
        assert_eq!(done, json!({ "ok": true, "note": "Headers updated: X-Probe-Key" }));
    }

    /// Credentials over plain HTTP (`secret.allowPlaintextHTTP`): read as
    /// sbx prints it, set to `none` or `localhost` only, by this route alone.
    #[tokio::test]
    async fn the_plain_http_setting_is_read_as_printed_and_set_to_none_or_localhost_only() {
        use sbxw_sbx::runner::Output;
        // An sbx that keeps the setting: `get` prints it, `set` changes it.
        let keeps = |version: &'static str, start: &'static str| {
            let now = std::sync::Mutex::new(start.to_string());
            crate::testing::app_with(move |a: &[String]| match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                ["--version"] => Output::ok(version),
                ["settings", "get", "secret.allowPlaintextHTTP"] => Output::ok(&format!("{}\n", now.lock().unwrap())),
                ["settings", "set", "secret.allowPlaintextHTTP", v] => {
                    *now.lock().unwrap() = v.to_string();
                    Output::ok("")
                }
                ["settings", ..] => Output::fail(1, "unexpected settings call"),
                _ => crate::testing::sbx_answer(a),
            })
        };
        let set = |v: Value| Json(serde_json::from_value::<PlaintextHttpBody>(json!({ "value": v })).unwrap());
        for word in ["none", "localhost", "all"] {
            let (_d, app, fake) = keeps("sbx version 0.57.0\n", word);
            let Json(read) = plaintext_http(State(app)).await.unwrap();
            assert_eq!(read, json!({ "ok": true, "supported": true, "why": null, "value": word, "raw": word }));
            assert_eq!(fake.log(), ["settings get secret.allowPlaintextHTTP"], "a read sets nothing");
        }
        // A word sbxw does not know stays text: bounded, no control character.
        let (_d, app, _f) = keeps("sbx version 0.57.0\n", "loop\x1bback-only");
        let Json(read) = plaintext_http(State(app)).await.unwrap();
        assert_eq!(read, json!({ "ok": true, "supported": true, "why": null, "value": null, "raw": "loopback-only" }));

        // `all`, garbage, a wrong type, no value: one sentence, and nothing runs.
        let (_d, app, fake) = keeps("sbx version 0.57.0\n", "none");
        for bad in [json!("all"), json!("ALL"), json!("Localhost"), json!(" none"), json!(""), json!("--help"), json!(true), json!(null), json!(["none"]), json!({ "v": "none" })] {
            let e = plaintext_http_set(State(app.clone()), set(bad.clone())).await.unwrap_err();
            assert_eq!((e.status, e.message.as_str()), (StatusCode::BAD_REQUEST, "sbxw sets this to none or localhost only"), "{bad}");
        }
        let empty = Json(serde_json::from_value::<PlaintextHttpBody>(json!({})).unwrap());
        assert_eq!(plaintext_http_set(State(app.clone()), empty).await.unwrap_err().message, "sbxw sets this to none or localhost only");
        assert!(fake.log().is_empty(), "a refused value runs nothing: {:?}", fake.log());
        // The two values sbxw sets: read, set, read back, in these words.
        const NOTE: &str = "sbx applies most settings within about five seconds; some need `sbx daemon restart`, which sbxw does not run.";
        for word in ["localhost", "none"] {
            let before = fake.log().len();
            let Json(done) = plaintext_http_set(State(app.clone()), set(json!(word))).await.unwrap();
            assert_eq!(done, json!({ "ok": true, "value": word, "raw": word, "note": NOTE }));
            let get = "settings get secret.allowPlaintextHTTP".to_string();
            assert_eq!(fake.log()[before..], [get.clone(), format!("settings set secret.allowPlaintextHTTP {word}"), get]);
        }
        // From `all` (set outside sbxw) back to none is allowed.
        let (_d, app, fake) = keeps("sbx version 0.57.0\n", "all");
        let Json(done) = plaintext_http_set(State(app), set(json!("none"))).await.unwrap();
        assert_eq!((done["value"].as_str(), fake.called("settings set secret.allowPlaintextHTTP none")), (Some("none"), true));

        // An older sbx, or one that refuses the key: not supported, in a
        // sentence, and the set is refused with it before it runs.
        let refuses = |version: &'static str, said: &'static str| {
            crate::testing::app_with(move |a: &[String]| match a.first().map(String::as_str) {
                Some("--version") => Output::ok(version),
                Some("settings") => Output::fail(1, said),
                _ => crate::testing::sbx_answer(a),
            })
        };
        for (version, said, why) in [
            ("sbx version 0.55.2\n", "Error: no", "sending credentials over plain HTTP is an sbx setting since 0.56: this one is 0.55.2"),
            ("sbx version 0.57.0\n", "Error: unknown setting key", "this sbx does not know the setting secret.allowPlaintextHTTP. sbx: Error: unknown setting key"),
        ] {
            let (_d, app, fake) = refuses(version, said);
            let Json(read) = plaintext_http(State(app.clone())).await.unwrap();
            assert_eq!(read, json!({ "ok": true, "supported": false, "why": why, "value": null, "raw": "" }));
            let e = plaintext_http_set(State(app), set(json!("localhost"))).await.unwrap_err();
            assert_eq!((e.status, e.message.as_str()), (StatusCode::BAD_REQUEST, why));
            assert!(!fake.called("settings set"), "{:?}", fake.log());
        }
        // Any other failure is the usual error, never "not supported".
        let (_d, app, fake) = refuses("sbx version 0.57.0\n", "daemon not running");
        assert_eq!(plaintext_http(State(app.clone())).await.unwrap_err().status, StatusCode::BAD_GATEWAY);
        assert!(plaintext_http_set(State(app), set(json!("none"))).await.is_err() && !fake.called("settings set"));
    }

    /// Rule (the person's, T-37): an account's key is only ever in the
    /// Keychain (or named by a reference). It never appears in a list
    /// answer, the stored file, an error, or argv of the fake `security`;
    /// a bad reference is refused; the global sign-in stays; a host with no
    /// Keychain refuses storage A in a plain sentence.
    #[tokio::test]
    async fn an_account_key_lives_only_in_the_keychain_and_the_list_says_where() {
        use crate::svc::accounts::{fake::FakeSecurity, Keychain};
        const KEY: &str = "sk-ant-api03-not-a-real-key";
        let (dir, app) = crate::testing::app();
        let body = |v: Value| Bytes::from(v.to_string());
        let list = |app: Arc<App>| async move { accounts_list(State(app)).await.unwrap().0 };

        // No Keychain on this host (as on Linux): A is refused, B is offered.
        let l = list(app.clone()).await;
        assert_eq!(l["keychain"]["available"], false, "{l}");
        assert_eq!(l["accounts"][0]["id"], "claude-ai", "the global sign-in is first");
        assert_eq!(l["accounts"].as_array().unwrap().len(), 1);
        let greyed: Vec<&Value> = l["kinds"].as_array().unwrap().iter().filter(|k| k["enabled"] == false).collect();
        assert_eq!(greyed.iter().map(|k| k["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["second_claude_ai"], "{l}");
        assert!(greyed.iter().all(|k| k["reason"].as_str().is_some_and(|r| !r.is_empty())));
        let e = account_add(State(app.clone()), body(json!({ "label": "Work", "kind": "api_key", "key": KEY }))).await.unwrap_err();
        assert_eq!(e.message, sbxw_core::sysbin::NO_KEYCHAIN);

        // B: a reference, stored as text; a bad shape is refused.
        for bad in ["op://vault/item", "arn:aws:secretsmanager:eu-west-1:1:secret:x", "--ref", "op://vault/item/field;rm"] {
            let e = account_add(State(app.clone()), body(json!({ "label": "Ref", "kind": "api_key", "at": "reference", "reference": bad }))).await.unwrap_err();
            assert!(e.message.starts_with("not a reference sbxw takes"), "{bad}: {}", e.message);
        }
        // No `at`: a reference given is a reference.
        let r = account_add(State(app.clone()), body(json!({ "label": "Team", "kind": "api_key", "reference": "op://vault/item/field" }))).await.unwrap().0;
        assert_eq!(r["account"]["secret"], json!({ "at": "reference", "reference": "op://vault/item/field", "reference_kind": "one_password" }));
        assert_eq!(r["account"]["may_propose"], false, "an API key is not proposed by default");
        let e = account_add(State(app.clone()), body(json!({ "label": "x", "kind": "second_claude_ai", "at": "reference", "reference": "op://vault/item/field" }))).await.unwrap_err();
        assert!(e.message.contains("sbx 0.54"), "{}", e.message);

        // A: the fake Keychain.
        let fake = FakeSecurity::new(dir.path());
        *app.accounts.keychain.lock().unwrap() = Keychain::at(Some(fake.bin()));
        let e = account_add(State(app.clone()), body(json!({ "label": "Bad", "kind": "api_key", "key": "sk ant with spaces" }))).await.unwrap_err();
        assert!(!e.message.contains("with spaces"), "a refusal quotes the key: {}", e.message);
        let e = account_add(State(app.clone()), body(json!({ "label": "Bad", "kind": "api_key", "key": KEY, "may_propose": KEY }))).await.unwrap_err();
        assert!(!e.message.contains(KEY), "a form of the wrong type quotes the key: {}", e.message);
        let a = account_add(State(app.clone()), body(json!({ "label": "Work", "kind": "api_key", "key": KEY }))).await.unwrap().0;
        let id = a["account"]["id"].as_str().unwrap().to_string();
        assert_eq!(a["account"]["secret"], json!({ "at": "keychain" }));
        assert_eq!(a["account"]["present"], true);
        assert_eq!(a["account"]["position"], 1, "added last");
        let e = account_add(State(app.clone()), body(json!({ "label": "work", "kind": "api_key", "key": KEY }))).await.unwrap_err();
        assert!(e.message.contains("already called"), "{}", e.message);
        let l = list(app.clone()).await;
        assert_eq!(l["keychain"]["available"], true);
        assert_eq!(l["accounts"].as_array().unwrap().iter().map(|a| a["label"].as_str().unwrap()).collect::<Vec<_>>(), ["claude.ai sign-in", "Team", "Work"]);
        assert_eq!(l["accounts"][2]["present"], true);
        let kc = app.accounts.keychain.lock().unwrap().clone();
        let key = kc.read(&sbxw_core::accounts::AccountId::parse(&id).unwrap(), sbxw_core::accounts::Kind::ApiKey).await.unwrap().unwrap();
        assert_eq!(key.expose(), KEY, "the daemon can read it back for itself");

        // Edit: reorder, label, flag; a new key replaces the item.
        let e = account_edit(State(app.clone()), Path(id.clone()), body(json!({ "position": 0, "label": "Work key", "may_propose": true, "key": "sk-ant-api03-a-second-fake" }))).await.unwrap().0;
        assert_eq!((e["account"]["position"].as_u64(), e["account"]["label"].as_str(), e["account"]["may_propose"].as_bool()), (Some(0), Some("Work key"), Some(true)));
        assert_eq!(fake.items().len(), 1, "replaced, not added");
        let l = list(app.clone()).await;
        assert_eq!(l["accounts"][1]["label"], "Work key", "moved up");

        // Nothing of a key in any answer, the file, or argv.
        let file = std::fs::read_to_string(app.store.paths.accounts()).unwrap();
        for (what, text) in [("list", l.to_string()), ("accounts.json", file), ("argv", fake.argv())] {
            assert!(!text.contains("not-a-real-key") && !text.contains("a-second-fake"), "a key in {what}: {text}");
        }
        assert!(fake.stdin().contains(KEY), "the key went to security on stdin");

        // The global sign-in cannot be edited or removed.
        for e in [account_rm(State(app.clone()), Path("claude-ai".into())).await.unwrap_err(), account_edit(State(app.clone()), Path("claude-ai".into()), body(json!({ "label": "x" }))).await.unwrap_err()] {
            assert!(e.message.contains("cannot be edited or removed"), "{}", e.message);
        }

        // To a reference: the Keychain item goes. Removing the other works.
        let _ = account_edit(State(app.clone()), Path(id.clone()), body(json!({ "at": "reference", "reference": "arn:aws:secretsmanager:eu-west-1:123456789012:secret:example" }))).await.unwrap();
        assert!(fake.items().is_empty(), "the old item went with the change");
        let _ = account_edit(State(app.clone()), Path(id.clone()), body(json!({ "key": KEY }))).await.unwrap();
        assert_eq!(fake.items().len(), 1);
        let _ = account_rm(State(app.clone()), Path(id.clone())).await.unwrap();
        assert!(fake.items().is_empty(), "removing an account removes its Keychain item");
        let e = account_rm(State(app.clone()), Path(id)).await.unwrap_err();
        assert!(e.message.contains("no account has this id"), "{}", e.message);
        assert_eq!(list(app.clone()).await["accounts"].as_array().unwrap().len(), 2);

        // The other kinds (gateway, Bedrock, Vertex, OpenAI, Gemini): what
        // the form needs to draw each, from the list alone.
        let l = list(app.clone()).await;
        let kind = |k: &str| l["kinds"].as_array().unwrap().iter().find(|x| x["kind"] == k).cloned().unwrap_or_else(|| panic!("{k}: {l}"));
        let fields = |k: &str| kind(k)["fields"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(fields("gateway"), ["base_url"]);
        assert_eq!(fields("bedrock"), ["region"]);
        assert_eq!(fields("vertex"), ["project", "region"]);
        assert!(fields("api_key").is_empty() && fields("openai_api_key").is_empty() && fields("gemini_api_key").is_empty());
        for (k, secret, mark) in [("api_key", "API key", "anthropic"), ("gateway", "Gateway token", "gateway"), ("bedrock", "Bedrock API key", "aws"), ("openai_api_key", "API key", "openai"), ("gemini_api_key", "API key", "google-gemini")] {
            assert_eq!((kind(k)["secret"]["label"].as_str(), kind(k)["mark"].as_str(), kind(k)["enabled"].as_bool(), kind(k)["may_propose"].as_bool()), (Some(secret), Some(mark), Some(true), Some(false)), "{k}");
        }
        assert_eq!((kind("vertex")["secret"].clone(), kind("vertex")["no_secret"].as_str(), kind("vertex")["mark"].as_str()), (Value::Null, Some(sbxw_core::accounts::GCLOUD_WORDS), Some("google-cloud")));
        assert!(kind("second_claude_ai")["no_secret"].is_null(), "only Vertex says gcloud");
        assert_eq!((kind("openai_api_key")["full_label"].as_str(), kind("gemini_api_key")["full_label"].as_str()), (Some("OpenAI: API key"), Some("Google Gemini: API key")));
        assert!(kind("gateway")["fields"][0]["note"].as_str().unwrap().contains("host.docker.internal"));
        assert_eq!(l["accounts"][0]["mark"], "claude", "the claude.ai sign-in");

        const TOKEN: &str = "not-a-real-gateway-token";
        const BEDROCK: &str = "ABSKbm90LWEtcmVhbC1rZXk=";
        let add = |v: Value| account_add(State(app.clone()), body(v));
        let e = add(json!({ "label": "Gateway", "kind": "gateway", "key": TOKEN })).await.unwrap_err();
        assert_eq!(e.message, "Anthropic-compatible gateway: give its Base URL");
        let e = add(json!({ "label": "Gateway", "kind": "gateway", "base_url": "http://gateway.example.com", "key": TOKEN })).await.unwrap_err();
        assert!(e.message.starts_with("a base URL is https://"), "{}", e.message);
        let e = add(json!({ "label": "Gateway", "kind": "gateway", "base_url": "https://gateway.example.com", "region": "eu-west-1", "key": TOKEN })).await.unwrap_err();
        assert_eq!(e.message, "Anthropic-compatible gateway takes no AWS region");
        let gw = add(json!({ "label": "Gateway", "kind": "gateway", "base_url": "https://gateway.example.com", "key": TOKEN, "region": "" })).await.unwrap().0;
        assert_eq!((gw["account"]["base_url"].as_str(), gw["account"]["secret"]["at"].as_str(), gw["account"]["mark"].as_str()), (Some("https://gateway.example.com"), Some("keychain"), Some("gateway")));
        assert_eq!(gw["account"]["may_propose"], false, "pay per use: not proposed by default");
        let gw_id = gw["account"]["id"].as_str().unwrap().to_string();
        // A token whose line to `security -i` passes the bound: refused on
        // add and on edit before security runs, the refusal naming none of it.
        let long = format!("eyJhbGciOiJub25lIn0.{}.not-a-signature", "c".repeat(1200));
        let (stdin_before, items_before) = (fake.stdin(), fake.items());
        let e = add(json!({ "label": "Long", "kind": "gateway", "base_url": "https://gateway.example.com", "key": long })).await.unwrap_err();
        assert_eq!(e.message, crate::svc::accounts::TOO_LONG_WORDS);
        let e = account_edit(State(app.clone()), Path(gw_id.clone()), body(json!({ "key": long }))).await.unwrap_err();
        assert_eq!(e.message, crate::svc::accounts::TOO_LONG_WORDS);
        assert_eq!((fake.stdin(), fake.items()), (stdin_before, items_before), "nothing handed to security");

        // Bedrock: never AWS access keys; a Bedrock API key, or a reference.
        for bad in ["AKIAIOSFODNN7EXAMPLE", "AKIAIOSFODNN7EXAMPLE:wJalrXUtnFEMIK7MDENGbPxRfiCYEXAMPLEKEY"] {
            let e = add(json!({ "label": "Bedrock", "kind": "bedrock", "region": "eu-west-1", "key": bad })).await.unwrap_err();
            assert_eq!(e.message, sbxw_core::accounts::ACCESS_KEY_WORDS);
        }
        let e = add(json!({ "label": "Bedrock", "kind": "bedrock", "region": "europe-west1", "key": BEDROCK })).await.unwrap_err();
        assert!(e.message.starts_with("an AWS region is"), "{}", e.message);
        let br = add(json!({ "label": "Bedrock", "kind": "bedrock", "region": "eu-west-1", "key": BEDROCK })).await.unwrap().0;
        assert_eq!(br["account"]["region"], "eu-west-1");
        let br_id = br["account"]["id"].as_str().unwrap().to_string();
        let items = fake.items().len();

        // Vertex: no secret at all, nothing in the Keychain.
        let e = add(json!({ "label": "Vertex", "kind": "vertex", "project": "example-project", "region": "global", "key": TOKEN })).await.unwrap_err();
        assert!(e.message.contains("keeps no secret in sbxw") && !e.message.contains(TOKEN), "{}", e.message);
        let e = add(json!({ "label": "Vertex", "kind": "vertex", "project": "example-project", "region": "global", "at": "reference", "reference": "op://vault/item/field" })).await.unwrap_err();
        assert!(e.message.contains("gcloud on this Mac"), "{}", e.message);
        let e = add(json!({ "label": "Vertex", "kind": "vertex", "project": "Example", "region": "global" })).await.unwrap_err();
        assert!(e.message.starts_with("a Google Cloud project ID is"), "{}", e.message);
        let vx = add(json!({ "label": "Vertex", "kind": "vertex", "project": "example-project", "region": "europe-west1", "at": "gcloud" })).await.unwrap().0;
        assert_eq!(vx["account"]["secret"], json!({ "at": "gcloud", "words": sbxw_core::accounts::GCLOUD_WORDS }));
        assert_eq!((vx["account"]["project"].as_str(), vx["account"]["region"].as_str(), vx["account"]["present"].clone()), (Some("example-project"), Some("europe-west1"), Value::Null));
        assert_eq!(fake.items().len(), items, "Vertex stores nothing in the Keychain");
        let vx_id = vx["account"]["id"].as_str().unwrap().to_string();

        // Other providers: an API key each, their own kind.
        let oa = add(json!({ "label": "OpenAI", "kind": "openai_api_key", "key": "sk-proj-not-a-real-key" })).await.unwrap().0;
        assert_eq!((oa["account"]["provider"].as_str(), oa["account"]["provider_label"].as_str(), oa["account"]["mark"].as_str()), (Some("openai"), Some("OpenAI"), Some("openai")));
        let ge = add(json!({ "label": "Gemini", "kind": "gemini_api_key", "at": "reference", "reference": "op://vault/item/field" })).await.unwrap().0;
        assert_eq!((ge["account"]["provider"].as_str(), ge["account"]["mark"].as_str()), (Some("google"), Some("google-gemini")));
        let e = add(json!({ "label": "x", "kind": "openai_api_key", "key": "sk-proj-not-a-real-key", "base_url": "https://gateway.example.com" })).await.unwrap_err();
        assert_eq!(e.message, "API key takes no Base URL");

        // Edit: the parameters, checked as the kind's; the kind never changes.
        let edit = |id: &str, v: Value| account_edit(State(app.clone()), Path(id.to_string()), body(v));
        let e = edit(&gw_id, json!({ "base_url": "https://gateway.example.com:8443/v1", "key": "sk-ant-api03-replaced-token", "kind": "api_key" })).await.unwrap().0;
        assert_eq!((e["account"]["base_url"].as_str(), e["account"]["kind"].as_str()), (Some("https://gateway.example.com:8443/v1"), Some("gateway")));
        assert!(edit(&gw_id, json!({ "project": "example-project" })).await.unwrap_err().message.contains("takes no Project ID"));
        let e = edit(&br_id, json!({ "region": "us-gov-west-1", "at": "reference", "reference": "op://vault/item/field" })).await.unwrap().0;
        assert_eq!((e["account"]["region"].as_str(), e["account"]["secret"]["at"].as_str()), (Some("us-gov-west-1"), Some("reference")));
        assert_eq!(edit(&br_id, json!({ "key": "ASIAIOSFODNN7EXAMPLE" })).await.unwrap_err().message, sbxw_core::accounts::ACCESS_KEY_WORDS);
        let e = edit(&vx_id, json!({ "region": "us-east5", "project": "another-project", "label": "Vertex EU" })).await.unwrap().0;
        assert_eq!((e["account"]["region"].as_str(), e["account"]["project"].as_str()), (Some("us-east5"), Some("another-project")));
        assert!(edit(&vx_id, json!({ "region": "eu-west-1" })).await.unwrap_err().message.starts_with("a Vertex AI region is"));
        assert!(edit(&vx_id, json!({ "at": "keychain", "key": TOKEN })).await.unwrap_err().message.contains("keeps no secret"));

        // Nothing of a secret anywhere but security's stdin.
        let l = list(app.clone()).await;
        let file = std::fs::read_to_string(app.store.paths.accounts()).unwrap();
        for (what, text) in [("list", l.to_string()), ("accounts.json", file.clone()), ("argv", fake.argv())] {
            for v in [TOKEN, BEDROCK, "sk-proj-not-a-real-key", "replaced-token", "EXAMPLE"] {
                assert!(!text.contains(v), "{v} in {what}: {text}");
            }
        }
        assert!(fake.stdin().contains(TOKEN) && fake.stdin().contains(BEDROCK), "the secrets went to security on stdin");
        assert_eq!(l["accounts"].as_array().unwrap().iter().map(|a| a["mark"].as_str().unwrap()).collect::<Vec<_>>(), ["claude", "anthropic", "gateway", "aws", "google-cloud", "openai", "google-gemini"]);
        assert!(l["accounts"][2].get("region").is_none(), "a gateway row has no region: {}", l["accounts"][2]);

        // A file of the sbxw before these kinds reads back unchanged.
        let old = r#"[{"id":"a-0123456789ab","label":"Old key","provider":"anthropic","kind":"api_key","position":0,"may_propose":false,"added_at":10,"secret":{"at":"reference","reference":"op://vault/item/field"}}]"#;
        std::fs::write(app.store.paths.accounts(), old).unwrap();
        let l = list(app.clone()).await;
        assert_eq!((l["accounts"][1]["label"].as_str(), l["accounts"][1]["mark"].as_str()), (Some("Old key"), Some("anthropic")), "{l}");
        let _ = edit("a-0123456789ab", json!({ "may_propose": false })).await.unwrap();
        let back: Value = serde_json::from_str(&std::fs::read_to_string(app.store.paths.accounts()).unwrap()).unwrap();
        assert_eq!(back, serde_json::from_str::<Value>(old).unwrap(), "written back as it was");
    }

    #[tokio::test]
    async fn mcp_sbx_asking_for_a_client_id_says_to_fill_the_field() {
        let (_dir, app, _fake) = crate::testing::app_with(|a: &[String]| {
            if a.starts_with(&["mcp".to_string(), "add".to_string()]) {
                sbxw_sbx::runner::Output::fail(1, r#"error: server "github" advertises no registration endpoint (no dynamic client registration); --client-id is required to register it"#)
            } else {
                crate::testing::sbx_answer(a)
            }
        });
        let spec = json!({ "name": "github", "kind": "remote", "url": "https://api.githubcopilot.com/mcp" });
        let e = mcp_save(State(app.clone()), mcp_body(json!({ "spec": spec }))).await.unwrap_err();
        assert!(e.message.contains("needs an OAuth client ID") && e.message.contains("--client-id is required"), "{}", e.message);
        let spec = json!({ "name": "github", "kind": "remote", "url": "https://api.githubcopilot.com/mcp", "client_id": "abc" });
        let e = mcp_save(State(app), mcp_body(json!({ "spec": spec }))).await.unwrap_err();
        assert!(!e.message.contains("needs an OAuth client ID"), "{}", e.message);
    }

    #[tokio::test]
    async fn a_carve_preview_answers_with_the_plan_and_creates_nothing() {
        let (dir, app, _fake) = crate::testing::app_with(crate::testing::sbx_answer);
        let ws = std::fs::canonicalize(dir.path()).unwrap().join("p");
        std::fs::create_dir_all(ws.join("a")).unwrap();
        std::fs::create_dir_all(ws.join("secret")).unwrap();
        std::fs::write(ws.join("f"), "x").unwrap();
        let body = |carve: Value| serde_json::from_value::<CarvePreviewBody>(json!({ "path": ws, "mounts": [], "carve": carve })).unwrap();
        let Json(v) = carve_preview(State(app.clone()), Json(body(json!([{ "path": ws.join("secret"), "access": "none", "enforce": "strict" }])))).await.unwrap();
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["stub"], true);
        let hosts: Vec<&str> = v["mounts"].as_array().unwrap().iter().map(|m| m["host"].as_str().unwrap()).collect();
        assert!(hosts[0].ends_with("/stub") && hosts.contains(&ws.join("a").to_str().unwrap()) && !hosts.iter().any(|h| h.contains("secret")), "{hosts:?}");
        assert_eq!(v["unshared"], json!([ws.join("f")]));
        assert!(!app.store.paths.carve().exists(), "a preview creates nothing");
        let Json(v) = carve_preview(State(app), Json(body(json!([{ "path": "/elsewhere", "access": "ro" }])))).await.unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("/elsewhere"), "{v}");
    }
}
