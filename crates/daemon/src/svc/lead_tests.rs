//! Lead states: the Team click waits for an idle agent, `/lead` is
//! confirmed by the session's `lead_ack`, the lead follows its terminal's new
//! conversation, and every fall back to off says so.

use super::{LeadPhase, ACK_REFUSED, ACK_THREAD, ACK_WAITING, LEAD_ACK_MAX_MS};
use crate::app::{now_ms, App};
use crate::bus::Event;
use crate::pty::PtySession;
use crate::store::{LeadRecord, LEAD_UNBOUND_MAX_MS};
use crate::testing::{app, app_in};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sbxw_core::session::SessionKey;
use sbxw_core::SandboxRef;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

/// A main terminal whose fake agent reads what is typed into `typed`, with
/// bracketed paste on, as Claude Code at its prompt.
async fn main_pty(app: &Arc<App>, sb: &SandboxRef, typed: &Path) -> Arc<PtySession> {
    let script = format!("printf '\\033[?2004h'; stty raw -echo 2>/dev/null; exec cat >> '{}'", typed.display());
    let (s, _) = app
        .sessions
        .get_or_open(&SessionKey::agent(sb), 0, || async move { Ok(crate::pty::Spawn { program: "sh".into(), args: vec!["-c".into(), script], env: vec![] }) })
        .await
        .unwrap();
    for _ in 0..1000 {
        if sbxw_core::terminal::bracketed_paste_enabled(&s.replay()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s
}

fn hook(app: &App, sb: &SandboxRef, body: Value) {
    app.ingest_hook(sb, body);
}

fn ev(sid: &str, event: &str) -> Value {
    json!({"hook_event_name": event, "session_id": sid, "hook_version": 2})
}

/// A hook v6 event of agent process `proc` named `name`, started by the
/// attach `attach` when given.
fn pev(sid: &str, event: &str, proc: &str, attach: Option<&str>, name: &str) -> Value {
    let mut v = json!({"hook_event_name": event, "session_id": sid, "hook_version": 6, "ancestry": ["node", "claude"], "agent_proc": proc, "agent_session_name": name});
    if let Some(a) = attach {
        v["sbxw_attach"] = json!(a);
    }
    v
}

/// The same event from a hook that does not say its agent process.
fn no_proc(mut v: Value) -> Value {
    v.as_object_mut().unwrap().remove("agent_proc");
    v
}

/// How many "you no longer lead" lines wait for agent process `proc` of `sb`.
fn told_to(app: &App, sb: &str, proc: &str) -> usize {
    let inbox = app.inbox.lock().unwrap();
    inbox.pending(sb, &sbxw_core::inbox::To::Main).iter().filter(|m| m.text == sbxw_core::messages::LEAD_MOVED_OLD && m.proc.as_deref() == Some(proc)).count()
}

/// The same event with Claude Code's `source`.
fn from(mut v: Value, source: &str) -> Value {
    v["source"] = json!(source);
    v
}

/// Waits, 5 s at most, until `sb`'s main terminal is gone.
async fn gone(app: &App, sb: &SandboxRef) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while app.sessions.is_live(&SessionKey::agent(sb)) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!app.sessions.is_live(&SessionKey::agent(sb)), "the terminal went");
}

/// A sandbox with a token and a main terminal whose session `s1` is idle.
async fn ready(app: &Arc<App>, dir: &Path, name: &str) -> SandboxRef {
    let sb = SandboxRef::parse(name).unwrap();
    app.store.update(&sb, |r| r.token = Some(format!("tok-{name}"))).unwrap();
    main_pty(app, &sb, &dir.join(format!("{name}.typed"))).await;
    hook(app, &sb, ev("s1", "SessionStart"));
    sb
}

fn state(app: &App, name: &str) -> Option<LeadPhase> {
    app.lead_states().get(name).map(|s| s.state)
}

fn typed(dir: &Path, name: &str) -> String {
    String::from_utf8_lossy(&std::fs::read(dir.join(format!("{name}.typed"))).unwrap_or_default()).into_owned()
}

async fn typed_soon(dir: &Path, name: &str, what: &str) -> bool {
    for _ in 0..1000 {
        if typed(dir, name).contains(what) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

/// Every event of the bus since `rx` subscribed, as (name, sandbox).
fn events(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        match ev {
            Event::Lead(s) => out.push(("lead", s.to_string())),
            Event::LeadEnd(s) => out.push(("lead-end", s.to_string())),
            _ => {}
        }
    }
    out
}

fn ends(rx: &mut tokio::sync::broadcast::Receiver<Event>, name: &str) -> usize {
    events(rx).iter().filter(|(e, s)| *e == "lead-end" && s == name).count()
}

async fn agent_post(app: &Arc<App>, sb: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let token = app.store.token(SandboxRef::parse(sb).unwrap()).unwrap();
    let req = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = crate::http::agent_router(app.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_click_at_an_idle_agent_types_lead_and_leads_only_once_confirmed() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "la").await;
    let mut rx = app.bus.subscribe();
    app.lead_request(&sb).await.unwrap();
    assert!(typed_soon(d.path(), "la", "/lead").await, "typed at once: {}", typed(d.path(), "la"));
    assert_eq!(state(&app, "la"), Some(LeadPhase::Activating));
    assert!(app.leading().is_empty(), "/api/leads lists only a confirmed lead");
    assert_eq!(app.store.get(&sb).lead, None, "not on disk before the ack");
    assert_eq!(events(&mut rx), vec![("lead", "la".to_string())]);
    // Pressed again while activating: nothing more.
    app.lead_request(&sb).await.unwrap();
    // The ack, through the agent route.
    let (st, v) = agent_post(&app, "la", "/api/lead/ack", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(state(&app, "la"), Some(LeadPhase::Leading));
    assert_eq!(app.leading(), vec!["la".to_string()]);
    assert_eq!(app.store.get(&sb).lead.and_then(|r| r.session_id).as_deref(), Some("s1"));
    assert_eq!(events(&mut rx), vec![("lead", "la".to_string())]);
    assert_eq!(typed(d.path(), "la").matches("/lead").count(), 1, "typed once");
    // The snapshot's shape.
    let v = serde_json::to_value(app.lead_states()).unwrap();
    assert_eq!(v["la"]["state"], "leading");
    assert!(v["la"]["since_ms"].as_u64().unwrap() > 0);
    assert_eq!(v["la"]["reason"], "");
}

#[tokio::test]
async fn a_click_while_busy_waits_then_types_at_idle() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lb").await;
    hook(&app, &sb, ev("s1", "UserPromptSubmit"));
    let mut rx = app.bus.subscribe();
    app.lead_request(&sb).await.unwrap();
    assert_eq!(state(&app, "lb"), Some(LeadPhase::Waiting));
    assert_eq!(events(&mut rx), vec![("lead", "lb".to_string())]);
    app.lead_tick().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!typed(d.path(), "lb").contains("/lead"), "nothing typed into a busy agent");
    assert_eq!(state(&app, "lb"), Some(LeadPhase::Waiting));
    // A hand-typed `/lead` meanwhile is not confirmed.
    assert_eq!(app.lead_ack(&sb, None).unwrap_err(), ACK_WAITING);
    // The turn ends: the next tick types it.
    hook(&app, &sb, ev("s1", "Stop"));
    app.lead_tick().await;
    assert!(typed_soon(d.path(), "lb", "/lead").await, "typed at idle");
    assert_eq!(state(&app, "lb"), Some(LeadPhase::Activating));
    app.lead_ack(&sb, None).unwrap();
    assert_eq!(app.leading(), vec!["lb".to_string()]);
}

#[tokio::test]
async fn a_waiting_or_activating_lead_can_be_cancelled() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lc").await;
    hook(&app, &sb, ev("s1", "UserPromptSubmit"));
    app.lead_request(&sb).await.unwrap();
    let mut rx = app.bus.subscribe();
    app.lead_cancel(&sb).unwrap();
    assert_eq!(state(&app, "lc"), None, "off is absent");
    assert_eq!(ends(&mut rx, "lc"), 1);
    hook(&app, &sb, ev("s1", "Stop"));
    app.lead_tick().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!typed(d.path(), "lc").contains("/lead"), "a cancelled wait types nothing");
    assert!(app.lead_cancel(&sb).is_err(), "nothing to cancel");
    // Activating, cancelled: a later ack is refused.
    app.lead_request(&sb).await.unwrap();
    assert_eq!(state(&app, "lc"), Some(LeadPhase::Activating));
    app.lead_cancel(&sb).unwrap();
    assert_eq!(app.lead_ack(&sb, None).unwrap_err(), ACK_REFUSED);
    assert!(app.leading().is_empty());
}

#[tokio::test]
async fn a_wait_past_its_limit_falls_back_to_off_with_a_reason() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "ld").await;
    hook(&app, &sb, ev("s1", "UserPromptSubmit"));
    app.lead_request(&sb).await.unwrap();
    app.lead_pending.lock().unwrap().get_mut(&sb).unwrap().until_ms = now_ms() - 1;
    let mut rx = app.bus.subscribe();
    app.lead_tick().await;
    assert_eq!(ends(&mut rx, "ld"), 1);
    let s = app.lead_states().get("ld").cloned().expect("off, with its reason");
    assert_eq!(s.state, LeadPhase::Off);
    assert!(s.reason.contains("not idle within 10 minutes"), "{}", s.reason);
}

#[tokio::test]
async fn no_ack_in_time_falls_back_to_off_with_a_reason() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "le").await;
    app.lead_request(&sb).await.unwrap();
    assert_eq!(state(&app, "le"), Some(LeadPhase::Activating));
    let until = app.lead_pending_of(&sb).unwrap().until_ms;
    assert!(until <= now_ms() + LEAD_ACK_MAX_MS);
    app.lead_pending.lock().unwrap().get_mut(&sb).unwrap().until_ms = now_ms() - 1;
    let mut rx = app.bus.subscribe();
    app.lead_tick().await;
    assert_eq!(ends(&mut rx, "le"), 1);
    let s = app.lead_states().get("le").cloned().unwrap();
    assert_eq!(s.state, LeadPhase::Off);
    assert!(s.reason.contains("did not confirm"), "{}", s.reason);
    assert!(app.leading().is_empty());
    assert_eq!(app.store.get(&sb).lead, None);
    assert_eq!(app.lead_ack(&sb, None).unwrap_err(), ACK_REFUSED, "a late ack is refused");
    // Pressed again: the reason goes.
    app.lead_request(&sb).await.unwrap();
    assert_eq!(app.lead_states()["le"].reason, "");
}

#[tokio::test]
async fn a_hand_typed_lead_is_refused_by_lead_ack() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lf").await;
    let (st, v) = agent_post(&app, "lf", "/api/lead/ack", json!({})).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(v.to_string().contains("press Team in sbxw"), "{v}");
    assert!(app.leading().is_empty(), "no lead created");
    assert_eq!(state(&app, "lf"), None);
    assert_eq!(app.store.get(&sb).lead, None);
    // A thread's ack, even while the main session activates, is refused.
    app.lead_request(&sb).await.unwrap();
    let (st, v) = agent_post(&app, "lf", "/api/lead/ack", json!({ "thread": "api" })).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert!(v.to_string().contains(ACK_THREAD), "{v}");
    assert_eq!(state(&app, "lf"), Some(LeadPhase::Activating));
}

#[tokio::test]
async fn a_clear_in_the_bound_terminal_gives_the_lead_back_until_the_ack() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lg").await;
    app.lead_request(&sb).await.unwrap();
    app.lead_ack(&sb, None).unwrap();
    // A plan whose changes were asked: still the open plan, its line says so.
    let th = sbxw_core::plans::PlanThread { name: "api".into(), goal: "g".into(), scope: String::new(), repo: None, model: None, effort: None, state: sbxw_core::plans::ThreadState::Starting, summary: String::new(), updated_ms: 0, set_by: None, ticket: None };
    let p = app.plan_propose(&sb, "s", vec![th], sbxw_core::plans::Variant::Split, "one", None).await.unwrap();
    let draft = sbxw_core::plans::RemarkDraft { target: "global".parse().unwrap(), kind: sbxw_core::plans::RemarkKind::Global, quote: String::new(), range: None, text: "smaller".into() };
    app.plan_draft_remark(&p.id, draft).unwrap();
    app.plan_ask_changes(&p.id).unwrap();
    let mut rx = app.bus.subscribe();
    // `/clear`: a new conversation in the same terminal, the same process.
    hook(&app, &sb, ev("s1", "SessionEnd"));
    let start = from(pev("s2", "SessionStart", "100:1", None, "main-a"), "clear");
    hook(&app, &sb, start.clone());
    let ctx = app.session_start_context(&sb, &start).expect("the new conversation is told");
    assert!(ctx.contains("lead_ack"), "{ctx}");
    assert!(ctx.contains("lead instructions"), "{ctx}");
    assert!(ctx.contains(&format!("- plan {} (v1, changes asked, round 1, split): api starting", p.id)), "{ctx}");
    assert!(!ctx.contains("smaller"), "never the remark's words");
    assert_eq!(state(&app, "lg"), Some(LeadPhase::Activating));
    assert!(app.leading().is_empty(), "not leading until it confirms");
    assert_eq!(events(&mut rx), vec![("lead", "lg".to_string())]);
    app.lead_ack(&sb, None).unwrap();
    assert_eq!(app.leading(), vec!["lg".to_string()]);
    assert_eq!(app.store.get(&sb).lead.and_then(|r| r.session_id).as_deref(), Some("s2"), "the record follows");
    // Through the hook route, a compaction (same session id) does the same.
    let (st, v) = agent_post(&app, "lg", "/api/hook", from(pev("s2", "SessionStart", "100:1", None, "main-a"), "compact")).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "SessionStart");
    assert!(v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("lead_ack"), "{v}");
    assert_eq!(state(&app, "lg"), Some(LeadPhase::Activating));
    assert_eq!(app.lead_recs.lock().unwrap().get(&sb).and_then(|r| r.proc.clone()).as_deref(), Some("100:1"), "the lead is that process");
    // A resume of the same conversation by the same process, with no
    // compaction, says nothing.
    app.lead_ack(&sb, None).unwrap();
    let again = from(pev("s2", "SessionStart", "100:1", None, "main-a"), "resume");
    assert_eq!(app.session_start_context(&sb, &again), None);
    // Changed by plan one-lead: the same conversation resumed by ANOTHER
    // process, the one a new attach of the terminal started, is no longer
    // silent: it is a take-over (a_resumed_copy_takes_the_lead_...).
    let n = app.note_attach(&sb);
    let other = from(pev("s2", "SessionStart", "200:2", Some(&n), "main-b"), "resume");
    hook(&app, &sb, other.clone());
    assert!(app.session_start_context(&sb, &other).is_some_and(|c| c.contains("lead_ack")));
    assert_eq!(app.lead_recs.lock().unwrap().get(&sb).and_then(|r| r.proc.clone()).as_deref(), Some("200:2"));
}

#[tokio::test]
async fn a_resumed_copy_takes_the_lead_and_the_old_one_is_refused_and_told() {
    use sbxw_core::inbox::To;
    use sbxw_core::plans::{PlanThread, ThreadState, Variant};
    let (d, app) = app();
    let sb = SandboxRef::parse("web-app").unwrap();
    app.store.update(&sb, |r| r.token = Some("tok-web-app".into())).unwrap();
    let n1 = app.note_attach(&sb);
    let first = main_pty(&app, &sb, &d.path().join("web-app.typed")).await;
    hook(&app, &sb, pev("s1", "SessionStart", "100:1", Some(&n1), "main-a"));
    app.lead_request(&sb).await.unwrap();
    let (st, v) = agent_post(&app, "web-app", "/api/lead/ack", json!({"agent_proc": "100:1", "session_name": "main-a"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(app.store.get(&sb).lead.and_then(|r| r.proc).as_deref(), Some("100:1"), "the lead is a process, on disk");
    let t = |n: &str| PlanThread { name: n.into(), goal: "g".into(), scope: String::new(), repo: None, model: None, effort: None, state: ThreadState::Starting, summary: String::new(), updated_ms: 0, set_by: None, ticket: None };
    {
        let mut b = app.plans.lock().unwrap();
        b.propose("p-lo".into(), "web-app", "s", vec![t("api")], Variant::Split, "one", Some("main-a"), 1).unwrap();
        b.approve("p-lo", vec![t("api")], None, None, 2).unwrap();
    }
    // The terminal goes (a restart, a lost pane); its agent lives on. The
    // person opens it again and resumes the conversation: a second process.
    first.kill();
    gone(&app, &sb).await;
    let n2 = app.note_attach(&sb);
    main_pty(&app, &sb, &d.path().join("web-app.typed")).await;
    let (st, v) = agent_post(&app, "web-app", "/api/hook", from(pev("s1", "SessionStart", "200:2", Some(&n2), "main-b"), "resume")).await;
    assert_eq!(st, StatusCode::OK);
    assert!(v["hookSpecificOutput"]["additionalContext"].as_str().unwrap_or("").contains("lead_ack"), "the terminal's session is given the lead: {v}");
    assert!(!v.to_string().contains("You no longer lead"), "the session that leads is never told it does not, not even at the SessionStart of its take-over: {v}");
    assert_eq!(state(&app, "web-app"), Some(LeadPhase::Activating));
    assert_eq!(told_to(&app, "web-app", "200:2"), 0, "no line is addressed to the process that leads");
    // The old copy is told, through its own hook only: never the new
    // process's, at a prompt or a start, saying its process or not (a hook
    // that does not say it is offered no message addressed to one).
    for e in [
        pev("s1", "UserPromptSubmit", "200:2", Some(&n2), "main-b"),
        from(pev("s1", "SessionStart", "200:2", Some(&n2), "main-b"), "resume"),
        no_proc(pev("s1", "UserPromptSubmit", "200:2", Some(&n2), "main-b")),
        no_proc(from(pev("s1", "SessionStart", "200:2", Some(&n2), "main-b"), "resume")),
    ] {
        let (_, v) = agent_post(&app, "web-app", "/api/hook", e.clone()).await;
        assert!(!v.to_string().contains("You no longer lead"), "{e}: {v}");
    }
    let (_, v) = agent_post(&app, "web-app", "/api/hook", pev("s1", "UserPromptSubmit", "100:1", Some(&n1), "main-a")).await;
    assert!(v.to_string().contains("You no longer lead this sandbox"), "{v}");
    // Once: printed and acknowledged, it is gone, and not filed again.
    let (_, a) = agent_post(&app, "web-app", "/api/hook/inbox_ack", json!({"session_id": "s1", "ids": v["sbxw_inbox"]["ids"].clone()})).await;
    assert_eq!(a["acked"], 1, "{a}");
    let (_, v) = agent_post(&app, "web-app", "/api/hook", pev("s1", "PostToolUse", "100:1", Some(&n1), "main-a")).await;
    assert!(!v.to_string().contains("You no longer lead"), "told once: {v}");
    assert_eq!(told_to(&app, "web-app", "100:1"), 0);
    // The terminal's confirms and leads; the old copy is refused every lead tool.
    let (st, v) = agent_post(&app, "web-app", "/api/lead/ack", json!({"agent_proc": "200:2", "session_name": "main-b"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(app.leading(), vec!["web-app".to_string()]);
    let old = json!({"agent_proc": "100:1"});
    for (path, mut body) in [
        ("/api/lead/ack", json!({})),
        ("/api/plans/status", json!({"id": "p-lo"})),
        ("/api/plans/wait", json!({"id": "p-lo", "timeout": 1})),
        ("/api/plans/mark_done", json!({"id": "p-lo", "thread": "api"})),
        ("/api/plans/propose_merge", json!({"id": "p-lo", "order": []})),
        ("/api/plans/propose_batch", json!({"order": [{"plan": "p-lo", "thread": "api"}]})),
        ("/api/plans/propose", json!({"summary": "x", "threads": [], "justification": "y"})),
        ("/api/plans/remarks", json!({"id": "p-lo"})),
        ("/api/plans/revise", json!({"id": "p-lo", "threads": [], "outcomes": []})),
        ("/api/team/notes", json!({})),
    ] {
        body["agent_proc"] = old["agent_proc"].clone();
        let (st, v) = agent_post(&app, "web-app", path, body).await;
        assert_ne!(st, StatusCode::OK, "{path}");
        assert!(v["error"].as_str().unwrap_or("").contains("another session of this sandbox leads now: do not lead"), "{path}: {v}");
    }
    // A caller that does not say its process, while two run: refused too.
    let (_, v) = agent_post(&app, "web-app", "/api/plans/status", json!({"id": "p-lo"})).await;
    assert_eq!(v["error"], super::NOT_THE_LEAD);
    // team_note as lead: the old copy is told why; the lead's goes.
    let note = |p: &str| json!({"to": "team", "kind": "info", "text": "n", "agent_proc": p});
    let (st, v) = agent_post(&app, "web-app", "/api/team/note", note("100:1")).await;
    assert_eq!((st, v["error"].as_str()), (StatusCode::CONFLICT, Some(super::NOTE_NOT_THE_LEAD)));
    let (st, v) = agent_post(&app, "web-app", "/api/team/note", note("200:2")).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    // The thread was told who leads now, by sbxw, and its report names it.
    let told: Vec<String> = app.inbox.lock().unwrap().pending("web-app", &To::Thread("api".into())).iter().map(|m| m.text.clone()).collect();
    assert!(told.iter().any(|t| t.contains("lead is now the Claude session named \"main-b\"")), "{told:?}");
    let lead = app.plan_report(&sb, &sbxw_core::ThreadName::parse("api").unwrap(), ThreadState::Working, "w").unwrap();
    assert_eq!(lead.as_deref(), Some("main-b"), "a report reaches the session that leads now");
    // The person sees the old copy, with no terminal.
    let st = app.lead_states().get("web-app").cloned().unwrap();
    assert_eq!(st.name.as_deref(), Some("main-b"));
    let others: Vec<(&str, Option<&str>, bool)> = st.others.iter().map(|o| (o.proc.as_str(), o.name.as_deref(), o.terminal)).collect();
    assert_eq!(others, vec![("100:1", Some("main-a"), false)]);
    // The desktop draws it from this very answer: GET /api/lead-states,
    // written as desktop/fixtures/threads/lead-copy.json (its clock fields
    // fixed) and checked against it. `SBXW_WRITE_LEAD_FIXTURE=1 cargo test
    // -p sbxw-daemon a_resumed_copy` rewrites it.
    use tower::ServiceExt;
    let req = Request::builder().uri("/api/lead-states").header("host", "127.0.0.1:7681").body(Body::empty()).unwrap();
    let res = crate::testing::signed_in(app.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut states: Value = serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap()).unwrap();
    let st = &mut states["web-app"];
    st["since_ms"] = json!(1);
    for (o, (since, last)) in st["others"].as_array_mut().unwrap().iter_mut().zip([(3_600_000u64, 7_200_000u64)]) {
        o["since_ms"] = json!(since);
        o["event_ms"] = json!(last);
    }
    let text = serde_json::to_string_pretty(&json!({ "daemon": { "lead_states": states } })).unwrap() + "\n";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../desktop/fixtures/threads/lead-copy.json");
    if std::env::var_os("SBXW_WRITE_LEAD_FIXTURE").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), text, "{} is not the route's answer: rewrite it with SBXW_WRITE_LEAD_FIXTURE=1", path.display());
}

#[tokio::test]
async fn ending_an_old_copy_checks_it_is_that_process_and_never_the_terminal_or_a_thread() {
    use std::sync::atomic::{AtomicI32, Ordering};
    let code = Arc::new(AtomicI32::new(0));
    let c = code.clone();
    let (d, app, fake) = crate::testing::app_with(move |a: &[String]| match a.first().map(String::as_str) {
        Some("exec") if a.iter().any(|x| x == sbxw_sbx::END_PROC_SCRIPT) => sbxw_sbx::runner::Output::fail(c.load(Ordering::SeqCst), ""),
        _ => crate::testing::sbx_answer(a),
    });
    let sb = SandboxRef::parse("le").unwrap();
    app.store.update(&sb, |r| r.token = Some("tok-le".into())).unwrap();
    let n = app.note_attach(&sb);
    main_pty(&app, &sb, &d.path().join("le.typed")).await;
    hook(&app, &sb, pev("s1", "SessionStart", "100:1", None, "old"));
    hook(&app, &sb, pev("s1", "SessionStart", "200:2", Some(&n), "term"));
    let mut thread = pev("t1", "SessionStart", "300:3", None, "api");
    thread["sbxw_thread"] = json!("api");
    hook(&app, &sb, thread);
    let ends = || fake.calls.lock().unwrap().iter().filter(|a| a.iter().any(|x| x == sbxw_sbx::END_PROC_SCRIPT)).count();
    assert!(app.end_session(&sb, "200:2").await.unwrap_err().contains("sbxw's terminal"));
    assert!(app.end_session(&sb, "300:3").await.unwrap_err().contains("thread"));
    assert!(app.end_session(&sb, "1;rm:2").await.is_err());
    assert_eq!(ends(), 0, "nothing run in the sandbox for a refusal");
    // The pid runs another process now (start time changed): refused there.
    code.store(3, Ordering::SeqCst);
    assert!(app.end_session(&sb, "100:1").await.unwrap_err().contains("nothing was ended"));
    // That process, as the hooks reported it: ended, pid and start passed.
    hook(&app, &sb, pev("s1", "PostToolUse", "100:1", None, "old"));
    code.store(0, Ordering::SeqCst);
    assert_eq!(app.end_session(&sb, "100:1").await.unwrap(), super::Ended::Ended);
    let call = fake.calls.lock().unwrap().iter().rev().find(|a| a.iter().any(|x| x == sbxw_sbx::END_PROC_SCRIPT)).cloned().unwrap();
    assert_eq!(&call[call.len() - 2..], &["100".to_string(), "1".to_string()]);
    assert!(!app.agents.lock().unwrap().main_procs("le").iter().any(|m| m.proc == "100:1"));
    // Never with a sandbox's token: the route is the UI's only.
    let (st, _) = agent_post(&app, "le", "/api/sandboxes/le/sessions/end", json!({"proc": "100:1"})).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_new_conversation_never_creates_a_lead() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lh").await;
    let start = json!({"hook_event_name": "SessionStart", "session_id": "s2", "source": "clear", "hook_version": 2});
    hook(&app, &sb, start.clone());
    assert_eq!(app.session_start_context(&sb, &start), None, "no lead, nothing given");
    assert_eq!(state(&app, "lh"), None);
    // A thread starting in a leading sandbox is given nothing either.
    app.lead_request(&sb).await.unwrap();
    app.lead_ack(&sb, None).unwrap();
    let thread = json!({"hook_event_name": "SessionStart", "session_id": "t1", "source": "startup", "sbxw_thread": "api", "hook_version": 2});
    hook(&app, &sb, thread.clone());
    assert_eq!(app.session_start_context(&sb, &thread), None);
    assert_eq!(app.leading(), vec!["lh".to_string()]);
}

#[tokio::test]
async fn a_dead_terminal_sends_lead_end() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "li").await;
    app.lead_request(&sb).await.unwrap();
    app.lead_ack(&sb, None).unwrap();
    let mut rx = app.bus.subscribe();
    app.sessions.live(&SessionKey::agent(&sb)).unwrap().kill();
    for _ in 0..1000 {
        if app.sessions.live(&SessionKey::agent(&sb)).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(app.leading().is_empty());
    assert_eq!(ends(&mut rx, "li"), 1, "the drop is told");
    assert!(app.leading().is_empty());
    assert_eq!(ends(&mut rx, "li"), 0, "once");
    assert!(app.store.get(&sb).lead.is_some(), "the record waits for its conversation");
}

#[tokio::test]
async fn an_activating_lead_whose_terminal_dies_is_off() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lj").await;
    app.lead_request(&sb).await.unwrap();
    let mut rx = app.bus.subscribe();
    app.sessions.live(&SessionKey::agent(&sb)).unwrap().kill();
    for _ in 0..1000 {
        if app.sessions.live(&SessionKey::agent(&sb)).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    app.lead_tick().await;
    assert_eq!(ends(&mut rx, "lj"), 1);
    assert_eq!(state(&app, "lj"), Some(LeadPhase::Off));
    assert_eq!(app.lead_ack(&sb, None).unwrap_err(), ACK_REFUSED);
}

#[tokio::test]
async fn every_dropped_record_sends_lead_end() {
    let (d, app) = app();
    // No session id ever recorded, expired, another conversation past the limit.
    let old = now_ms() - LEAD_UNBOUND_MAX_MS - 1000;
    let cases = [
        ("lk", LeadRecord { since_ms: 1, session_id: None, bound_ms: now_ms(), ..Default::default() }),
        ("ll", LeadRecord { since_ms: old, session_id: Some("s1".into()), bound_ms: old, ..Default::default() }),
        ("lm", LeadRecord { since_ms: old, session_id: Some("s1".into()), bound_ms: old, ..Default::default() }),
    ];
    for (name, rec) in &cases {
        let sb = SandboxRef::parse(name).unwrap();
        app.store.update(&sb, |r| r.lead = Some(rec.clone())).unwrap();
    }
    let again = app_in(d.path());
    let lm = SandboxRef::parse("lm").unwrap();
    again.store.update(&lm, |r| r.token = Some("tok-lm".into())).unwrap();
    main_pty(&again, &lm, &d.path().join("lm.typed")).await;
    let mut rx = again.bus.subscribe();
    hook(&again, &lm, ev("s2", "SessionStart"));
    assert!(again.leading().is_empty());
    for (name, _) in &cases {
        assert_eq!(again.store.get(&SandboxRef::parse(name).unwrap()).lead, None, "{name} dropped");
    }
    let got = events(&mut rx);
    for (name, _) in &cases {
        assert_eq!(got.iter().filter(|(e, s)| *e == "lead-end" && s == name).count(), 1, "{name}: {got:?}");
        assert_eq!(again.lead_states()[*name].state, LeadPhase::Off, "{name} has its reason");
    }
}

#[tokio::test]
async fn the_phone_path_still_types_only_at_idle_and_needs_the_ack() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "ln").await;
    // `App::lead` is what the phone calls once its own gate passed.
    app.lead(&sb).await.unwrap();
    assert!(typed_soon(d.path(), "ln", "/lead").await);
    assert_eq!(state(&app, "ln"), Some(LeadPhase::Activating));
    app.lead(&sb).await.unwrap();
    assert_eq!(typed(d.path(), "ln").matches("/lead").count(), 1, "idempotent");
    // Ending a waiting lead types nothing; ending an activating one says so.
    app.lead_end(&sb).await;
    assert_eq!(state(&app, "ln"), None);
}

/// After `/clear` the new conversation sits at its prompt: the context it
/// got starts no turn, so its ack clock waits for the person's next prompt.
#[tokio::test]
async fn a_clear_never_drops_the_lead_before_the_conversation_had_a_turn() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lo").await;
    app.lead_request(&sb).await.unwrap();
    app.lead_ack(&sb, None).unwrap();
    hook(&app, &sb, ev("s1", "SessionEnd"));
    let start = json!({"hook_event_name": "SessionStart", "session_id": "s2", "source": "clear", "hook_version": 2});
    hook(&app, &sb, start.clone());
    assert!(app.session_start_context(&sb, &start).is_some());
    let mut rx = app.bus.subscribe();
    // Far past every deadline, and no turn: still activating, nothing said.
    app.lead_pending.lock().unwrap().get_mut(&sb).unwrap().since_ms = now_ms() - 60 * 60 * 1000;
    app.lead_tick().await;
    assert_eq!(state(&app, "lo"), Some(LeadPhase::Activating));
    assert_eq!(ends(&mut rx, "lo"), 0, "no lead-end while it had no chance to answer");
    // The person types: the turn runs, a long one included.
    hook(&app, &sb, ev("s2", "UserPromptSubmit"));
    app.lead_tick().await;
    assert_eq!(state(&app, "lo"), Some(LeadPhase::Activating));
    assert_eq!(ends(&mut rx, "lo"), 0);
    app.lead_ack(&sb, None).unwrap();
    assert_eq!(app.leading(), vec!["lo".to_string()]);
}

#[tokio::test]
async fn a_turn_of_the_followed_conversation_that_ends_with_no_ack_falls_back() {
    let (d, app) = app();
    let sb = ready(&app, d.path(), "lp").await;
    app.lead_request(&sb).await.unwrap();
    app.lead_ack(&sb, None).unwrap();
    let start = json!({"hook_event_name": "SessionStart", "session_id": "s2", "source": "clear", "hook_version": 2});
    hook(&app, &sb, start.clone());
    assert!(app.session_start_context(&sb, &start).is_some());
    // Another session's turn changes nothing of the lead's clock.
    hook(&app, &sb, ev("s9", "UserPromptSubmit"));
    hook(&app, &sb, ev("s9", "Stop"));
    assert_eq!(app.lead_pending_of(&sb).unwrap().clock, super::AckClock::NextTurn);
    hook(&app, &sb, ev("s2", "UserPromptSubmit"));
    hook(&app, &sb, ev("s2", "Stop"));
    let p = app.lead_pending_of(&sb).unwrap();
    assert_eq!(p.clock, super::AckClock::Deadline);
    assert!(p.until_ms <= now_ms() + super::LEAD_ACK_GRACE_MS);
    app.lead_tick().await;
    assert_eq!(state(&app, "lp"), Some(LeadPhase::Activating), "the grace runs");
    app.lead_pending.lock().unwrap().get_mut(&sb).unwrap().until_ms = now_ms() - 1;
    let mut rx = app.bus.subscribe();
    app.lead_tick().await;
    assert_eq!(ends(&mut rx, "lp"), 1);
    let s = app.lead_states()["lp"].clone();
    assert_eq!(s.state, LeadPhase::Off);
    assert!(s.reason.contains("ended a turn without confirming"), "{}", s.reason);
}

/// The lead gate: the hook route refuses the lead's own process an edit of
/// the project and a git command that commits, merges, pushes or deletes;
/// every other session and call passes.
#[tokio::test]
async fn the_leads_session_is_refused_edits_and_merging_git_commands() {
    let (_d, app) = app();
    let sb = SandboxRef::parse("lg").unwrap();
    app.store
        .update(&sb, |r| {
            r.token = Some("tok-lg".into());
            r.workspace = Some("/w/app".into());
        })
        .unwrap();
    let call = |proc: Option<&str>, tool: &str, input: Value| {
        let mut v = json!({"hook_event_name": "PreToolUse", "session_id": "s1", "hook_version": 6, "cwd": "/w/app", "tool_name": tool, "tool_input": input});
        if let Some(p) = proc {
            v["agent_proc"] = json!(p);
        }
        v
    };
    let reason = |v: &Value| v["hookSpecificOutput"]["permissionDecisionReason"].as_str().map(str::to_string);
    let edit = json!({"file_path": "src/a.rs"});
    let commit = json!({"command": "git add a && git commit -m x"});
    // No lead in the sandbox: nothing is refused.
    let (_, v) = agent_post(&app, "lg", "/api/hook", call(Some("100:5"), "Edit", edit.clone())).await;
    assert_eq!(reason(&v), None, "{v}");
    let now = now_ms();
    app.lead_recs.lock().unwrap().insert(sb.clone(), LeadRecord { since_ms: now, session_id: Some("s1".into()), bound_ms: now, proc: Some("100:5".into()), ..Default::default() });
    for (tool, input, what) in [
        ("Edit", edit.clone(), "edit the project's files"),
        ("Write", json!({"file_path": "/w/app/.sbxw-worktrees/api/x.rs"}), "edit the project's files"),
        ("Bash", commit.clone(), "commit"),
        ("Bash", json!({"command": "git merge sbxw/api"}), "merge"),
        ("Bash", json!({"command": "git branch -D sbxw/api"}), "delete a branch"),
    ] {
        let (st, v) = agent_post(&app, "lg", "/api/hook", call(Some("100:5"), tool, input.clone())).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny", "{tool} {input}: {v}");
        assert!(reason(&v).unwrap().contains(&format!("does not {what}")), "{v}");
    }
    // What the lead still does: read, write a report, read-only git, its tools.
    for (tool, input) in [
        ("Read", edit.clone()),
        ("Write", json!({"file_path": ".sbxw-artifacts/review.md"})),
        ("Write", json!({"file_path": "/tmp/scratch/n.md"})),
        ("Bash", json!({"command": "git log --oneline main..sbxw/api && git diff main...sbxw/api"})),
        ("mcp__sbxw-relay__propose_merge", json!({"order": ["api"]})),
    ] {
        let (_, v) = agent_post(&app, "lg", "/api/hook", call(Some("100:5"), tool, input.clone())).await;
        assert_eq!(reason(&v), None, "{tool} {input}: {v}");
    }
    // Another main process, one that does not say which it is, and a thread: never the lead.
    let mut thread = call(Some("100:5"), "Bash", commit.clone());
    thread["sbxw_thread"] = json!("api");
    for v in [call(Some("200:7"), "Edit", edit.clone()), call(None, "Bash", commit.clone()), thread] {
        let (_, out) = agent_post(&app, "lg", "/api/hook", v.clone()).await;
        assert_eq!(reason(&out), None, "{v}: {out}");
    }
    // Lead mode ended: the same call passes.
    app.lead_recs.lock().unwrap().remove(&sb);
    let (_, v) = agent_post(&app, "lg", "/api/hook", call(Some("100:5"), "Bash", commit)).await;
    assert_eq!(reason(&v), None, "{v}");
}
