//! Hook events in, session state out; answering a prompt; raw input.

use crate::app::{now_ms, App};
use crate::bus::Event;
use crate::typing;
use sbxw_core::agents::{self, answer_keystrokes, CostReport, StepShape, HookEvent, ModelReport, OriginEvidence, SessionInfo, SessionOrigin};
use sbxw_core::session::{SessionKey, SessionKind};
use sbxw_core::{SandboxName, SandboxRef};
use std::sync::Arc;

const HOOK_LOG_MAX: usize = 100;

#[derive(Debug)]
pub enum AnswerError {
    NoSession,
    Ambiguous(String),
    NoIndices,
    /// Typed, but the session still shows the same question after
    /// [`ANSWER_TAKEN_WITHIN`]: Claude Code did not take the answer.
    NotTaken,
}

/// How long the answer path waits, after typing, for a hook to say the
/// question left (`PostToolUse` of `AskUserQuestion`, or anything that clears
/// the prompt). Claude Code fires it right after the last Return.
pub const ANSWER_TAKEN_WITHIN: std::time::Duration = if cfg!(test) { std::time::Duration::from_millis(1500) } else { std::time::Duration::from_secs(5) };

/// How often a running Codex sandbox is asked again to start the program
/// that reports its sessions (`App::follow_tick`): the program ends for good
/// on an error of its own, and nothing else would bring it back before the
/// sandbox's next run. One `sbx exec` each time, which starts nothing when
/// the program runs.
pub const FOLLOW_EVERY_MS: u64 = 5 * 60 * 1000;

impl App {
    /// One hook event from `sandbox` (its identity, from its token).
    pub fn ingest_hook(&self, sandbox: &SandboxRef, mut body: serde_json::Value) {
        if let Some(obj) = body.as_object_mut() {
            obj.insert("received_ms".into(), now_ms().into());
            obj.insert("sandbox".into(), sandbox.to_string().into());
        }
        {
            let mut log = self.hook_log.lock().unwrap();
            if log.len() >= HOOK_LOG_MAX {
                log.pop_front();
            }
            // The logged copy says an attach was there, never which: it backs
            // the proof of the terminal (agents::terminal_proof).
            let mut logged = body.clone();
            if let Some(a) = logged.get_mut("sbxw_attach") {
                *a = true.into();
            }
            log.push_back(logged);
        }
        let ev = HookEvent::new(&body);
        tracing::debug!("hook: sandbox={sandbox} event={} tool={}", ev.event(), ev.tool());
        if ev.event().is_empty() || ev.is_background() {
            return;
        }
        let hook_version = ev.hook_version();
        if hook_version < 2 && self.stale_hooks.lock().unwrap().insert(sandbox.to_string()) {
            tracing::warn!(
                "sandbox '{sandbox}' runs a status hook too old to report where its session came \
                 from; falling back to the workspace path. Run `sbxw up {sandbox}` to reinstall it."
            );
        }
        let workspace = self.store.workspace(sandbox);
        let origin = agents::classify_origin(&OriginEvidence {
            hook_version,
            ssh_env: &ev.strings("ssh_env"),
            ancestry: &ev.strings("ancestry"),
            cwd: ev.cwd(),
            workspace: workspace.as_ref().and_then(|p| p.to_str()),
            thread: ev.thread(),
        });
        // A lead's or thread's `SendMessage` to its team: on the team's timeline.
        self.direct_message_noted(sandbox, &body);
        // Which agent process each session runs in: whether it can read a team note.
        self.note_reader_seen(sandbox, ev.thread(), ev.agent_proc());
        let has_pty = self.sessions.is_live(&SessionKey::agent(sandbox));
        // A turn ended on an API error is read against the account's latest
        // usage reading: evidence of a usage limit, and its reset. Read
        // before the book is locked: one lock at a time.
        let usage = (ev.event() == "StopFailure").then(|| self.usage());
        let infos = {
            let mut book = self.agents.lock().unwrap();
            if let Some(u) = usage {
                book.set_usage(u);
            }
            book.apply(&sandbox.to_string(), &ev, origin, has_pty, now_ms())
        };
        // A bring-up's timeline notes its main session's first start and
        // first idle prompt (`svc::timings`); measured only.
        if ev.thread().is_none() {
            let idle = infos.iter().any(|i| i.thread.is_none() && i.state == agents::SessionState::Idle);
            self.timing_agent_event(sandbox, ev.event(), idle);
        }
        for info in infos {
            self.send(Event::Session(info));
        }
        self.history_event(sandbox, &body);
        // The ack clock of a lead's followed conversation follows its turns.
        if ev.thread().is_none() {
            if let Some(sid) = body["session_id"].as_str() {
                self.lead_turn_event(sandbox, sid, ev.event());
            }
        }
        // A leader from before a daemon restart is found again by its session.
        self.rebind_lead(sandbox);
        // One lead: the lead's name as its hook says it, and old copies of
        // its conversation told they do not lead (svc::lead).
        if ev.thread().is_none() && !ev.harness_background() && !ev.subagent() {
            self.lead_hook_seen(sandbox, ev.agent_proc(), ev.agent_session_name().as_deref());
        }
    }

    /// One report from `sandbox` (its identity, from its token), a sandbox
    /// of `kind`: folded into the session record the hooks feed
    /// ([`agents::AgentBook::apply_report`]). The title and the reply are
    /// conversation text: masked with the person's anonymise rules on the way
    /// in (else the built-in shapes), never kept raw (not in the hook log
    /// either) and never logged: counts at most.
    pub fn ingest_report(&self, sandbox: &SandboxRef, kind: sbxw_core::agent_kind::AgentKind, report: &agents::Report<'_>) {
        tracing::debug!(
            "report: sandbox={sandbox} agent={kind} event={} title={} reply={} chars",
            report.event.as_str(),
            report.title.map_or(0, str::len),
            report.reply.map_or(0, str::len)
        );
        // Started where sbxw attaches its agent: the terminal's, as far as
        // a working directory says. Anything else is not known, never a
        // client's: a report carries no evidence of one.
        let workspace = self.store.workspace(sandbox);
        let at_workspace = match (report.cwd, workspace.as_ref().and_then(|p| p.to_str())) {
            (Some(c), Some(w)) => !c.is_empty() && !w.is_empty() && c.trim_end_matches('/') == w.trim_end_matches('/'),
            _ => false,
        };
        let origin = if at_workspace { SessionOrigin::Tty } else { SessionOrigin::Unknown };
        let rules = self.anonymise_rules().unwrap_or_default();
        let has_pty = self.sessions.is_live(&SessionKey::agent(sandbox));
        let infos = self.agents.lock().unwrap().apply_report(&sandbox.to_string(), kind, report, origin, &rules, has_pty, now_ms());
        for info in infos {
            self.send(Event::Session(info));
        }
    }

    /// Why sbxw types no line of its own into `sandbox`'s agent sessions
    /// (the fixed inbox line, a command, a canvas prompt), as the sentence
    /// to show, or `None` when it may: the sandbox's agent is one sbxw runs
    /// and takes none (`AgentKind::takes_sbxw_lines`: Codex). It does not
    /// follow `session_input`: the person's own words have their one door
    /// (`App::chat_push`, `App::type_person_words`). An agent sbxw does not
    /// run is typed into as before: nothing is known of it.
    pub fn sbxw_lines_refusal(&self, sandbox: &SandboxRef) -> Option<String> {
        self.kind_of(sandbox).and_then(|k| k.sbxw_lines_refusal()).map(str::to_string)
    }

    /// Why `sandbox`'s sessions have no question sbxw can answer, or `None`
    /// when they report theirs (`AgentKind::reports_questions`).
    pub fn no_question_refusal(&self, sandbox: &SandboxRef) -> Option<String> {
        self.kind_of(sandbox).and_then(|k| k.no_question_refusal()).map(str::to_string)
    }

    /// Why the phone types nothing into `sandbox`'s sessions, or `None`
    /// when it may (`AgentKind::takes_phone_input`).
    pub fn phone_input_refusal(&self, sandbox: &SandboxRef) -> Option<String> {
        self.kind_of(sandbox).and_then(|k| k.phone_input_refusal()).map(str::to_string)
    }

    /// Keep the program that reports a sandbox's sessions running, for the
    /// sandboxes `sbx ls` just listed running (`running`, as refs). Each is
    /// looked at once per run; one whose agent has such a program (Codex) is
    /// asked to start it ([`Self::follow_start`]) when it is first seen
    /// running, then again every [`FOLLOW_EVERY_MS`] while it runs, never
    /// sooner: the program does not restart itself, and the launcher starts
    /// nothing when one runs. A sandbox that stopped is forgotten, so its
    /// next run asks at once; so does a daemon restart. Claude Code
    /// sandboxes cost one record read per run and no sbx call. Never a
    /// sandbox that is not listed running: `sbx exec` would start it. An
    /// empty list is a failed `sbx ls`: nothing is done.
    pub(crate) async fn follow_tick(&self, running: &[String], now: u64) {
        if running.is_empty() {
            return;
        }
        let due: Vec<SandboxRef> = {
            let mut seen = self.follow.lock().unwrap();
            seen.retain(|sb, _| running.contains(&sb.to_string()));
            let mut due = Vec::new();
            for sb in running.iter().filter_map(|r| SandboxRef::parse(r).ok()) {
                let asked = match seen.get(&sb) {
                    Some(None) => continue,
                    Some(Some(at)) => Some(*at),
                    // The record alone: a Codex sandbox sbxw did not create
                    // has no token and no program to start.
                    None if self.store.get(&sb).agent.reports_by_program() => None,
                    None => {
                        seen.insert(sb, None);
                        continue;
                    }
                };
                if asked.is_none_or(|at| now.saturating_sub(at) >= FOLLOW_EVERY_MS) {
                    seen.insert(sb.clone(), Some(now));
                    due.push(sb);
                }
            }
            due
        };
        for sb in due {
            self.follow_start(&sb).await;
        }
    }

    /// After the tooling batch of a bring-up wrote the program into a
    /// running sandbox: start it now, whatever an earlier pass found (the
    /// file may not have been there yet).
    pub(crate) async fn follow_after_tooling(&self, sandbox: &SandboxRef) {
        self.follow.lock().unwrap().insert(sandbox.clone(), Some(now_ms()));
        self.follow_start(sandbox).await;
    }

    /// One `sbx exec` of the launcher ([`sbxw_core::tooling::codex_follow_launcher`]):
    /// it starts the program detached unless it runs already or is not
    /// installed. A failure is logged and not retried: the next run of the
    /// sandbox, or its next bring-up, asks again.
    async fn follow_start(&self, sandbox: &SandboxRef) {
        let launcher = sbxw_core::tooling::codex_follow_launcher();
        let out = match self.sbx_for(sandbox).await {
            Ok(sbx) => sbx.exec(&sandbox.name, &["sh", "-c", &launcher], None).await,
            Err(e) => Err(e),
        };
        match out {
            Ok(out) if out.success() => tracing::info!("'{sandbox}': the program that reports its sessions is {}", out.stdout_str().trim()),
            Ok(out) => tracing::warn!("'{sandbox}': could not start the program that reports its sessions: {}", String::from_utf8_lossy(&out.stderr).trim()),
            Err(e) => tracing::warn!("'{sandbox}': could not start the program that reports its sessions: {e:#}"),
        }
    }

    /// The model a session's status line reports. Broadcast only when it
    /// changes (the person switched with `/model`, or the first report).
    pub fn report_session_model(&self, sandbox: &SandboxRef, session_id: &str, model: ModelReport) {
        self.report_session(sandbox, session_id, Some(model), None);
    }

    /// What a session's status line reports, model and cost (either absent
    /// from an older script). A new model is broadcast at once; a change of
    /// cost alone at most every `COST_EVENT_MS` per session (see
    /// [`agents::AgentBook::report`]), the rest by [`Self::flush_session_costs`].
    pub fn report_session(&self, sandbox: &SandboxRef, session_id: &str, model: Option<ModelReport>, cost: Option<CostReport>) {
        let has_pty = self.sessions.is_live(&SessionKey::agent(sandbox));
        let infos = self.agents.lock().unwrap().report(&sandbox.to_string(), session_id, model, cost, has_pty, now_ms());
        for info in infos {
            self.send(Event::Session(info));
        }
    }

    /// Send the cost changes held back for 30 s: the last cent of a session
    /// that went quiet. On the background tick, which also shows idle a
    /// session left waiting on background work past its bound
    /// ([`agents::BACKGROUND_MAX_MS`]: a missed wake-up never leaves it at
    /// work for ever).
    pub fn flush_session_costs(&self) {
        let sessions = self.sessions.clone();
        let live = |sb: &str| SandboxName::parse(sb).map(|n| sessions.is_live(&SessionKey::agent(&n))).unwrap_or(false);
        let mut infos = self.agents.lock().unwrap().expire_background(live, now_ms());
        infos.extend(self.agents.lock().unwrap().flush_costs(live, now_ms()));
        for info in infos {
            self.send(Event::Session(info));
        }
    }

    /// What a sandbox's sessions have cost (see `AgentBook::sandbox_cost`).
    pub fn sandbox_cost(&self, sandbox: &str) -> Option<f64> {
        self.agents.lock().unwrap().sandbox_cost(sandbox)
    }

    /// What sbxw started a session with, for one that has not reported its
    /// model yet: the model its thread was opened on, else the sandbox's
    /// `claude_model`, else the daemon's, else the first of the models list.
    /// Only for Claude: sbxw starts no other agent on a model it chose.
    pub fn fill_model(&self, info: &mut SessionInfo) {
        if let Some(sb) = needs_model(info) {
            self.fill_model_from(info, &self.store.get(sb));
        }
    }

    /// [`Self::fill_model`] for a session that needs it, from its sandbox's
    /// record `rec`.
    fn fill_model_from(&self, info: &mut SessionInfo, rec: &crate::store::SandboxRecord) {
        let thread = info.thread.as_ref().and_then(|t| rec.threads.get(t)).and_then(|r| r.model.clone());
        let (id, name) = self.configured_model(rec.config_snapshot.as_deref(), thread);
        info.model = id;
        if info.model_name.is_none() {
            info.model_name = name;
        }
    }

    /// The model a sandbox's main agent runs: what its session reported, else
    /// what sbxw starts it with. `(id, display name)`; both absent for an agent
    /// other than Claude that reported nothing.
    pub fn main_model(&self, sandbox: &str, agent: &str, infos: &[SessionInfo]) -> (Option<String>, Option<String>) {
        // The thread-less session that is not a client's: the tty's first.
        let main = infos
            .iter()
            .filter(|i| i.sandbox == sandbox && i.thread.is_none() && i.origin != SessionOrigin::Remote && i.kind.is_none() && i.model.is_some())
            .min_by_key(|i| (i.origin != SessionOrigin::Tty, i.started_ms));
        if let Some(i) = main {
            return (i.model.clone(), i.model_name.clone());
        }
        if !runs_configured_model(agent) {
            return (None, None);
        }
        let snapshot = SandboxRef::parse(sandbox).ok().and_then(|sb| self.store.get(sb).config_snapshot);
        self.configured_model(snapshot.as_deref(), None)
    }

    /// `preferred`, else the configured default; named from the models lists.
    fn configured_model(&self, snapshot: Option<&sbxw_core::config::Config>, preferred: Option<String>) -> (Option<String>, Option<String>) {
        let nonempty = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        let id = preferred
            .and_then(|m| nonempty(&m))
            .or_else(|| snapshot.and_then(|c| nonempty(&c.claude_model)))
            .or_else(|| nonempty(&self.cfg.claude_model))
            .or_else(|| self.cfg.models.first().map(|m| m.id.clone()));
        let name = id.as_ref().and_then(|id| {
            snapshot
                .map(|c| c.models.as_slice())
                .unwrap_or_default()
                .iter()
                .chain(self.offered_models().iter())
                .find(|m| &m.id == id)
                .map(|m| m.label.clone())
        });
        (id, name)
    }

    pub fn hook_log(&self) -> Vec<serde_json::Value> {
        self.hook_log.lock().unwrap().iter().cloned().collect()
    }

    pub fn session_infos(&self) -> Vec<SessionInfo> {
        let sessions = self.sessions.clone();
        let mut infos = self.agents.lock().unwrap().snapshot(
            |sb| {
                SandboxName::parse(sb)
                    .map(|n| sessions.is_live(&SessionKey::agent(&n)))
                    .unwrap_or(false)
            },
            now_ms(),
        );
        // One record read per sandbox, not per session: a sandbox's threads
        // share its record (a read parses its whole config snapshot).
        let mut recs: std::collections::HashMap<SandboxRef, crate::store::SandboxRecord> = std::collections::HashMap::new();
        for info in &mut infos {
            if let Some(sb) = needs_model(info) {
                let rec = recs.entry(sb).or_insert_with_key(|sb| self.store.get(sb));
                self.fill_model_from(info, rec);
            }
        }
        infos
    }

    /// Answer a pending prompt by replaying the keystrokes a person would
    /// type: `answers[n]` holds the 1-based options chosen at step `n` (one
    /// for a single-select step, one or more for a multi-select one).
    /// Refused (409) unless exactly one session of the sandbox is
    /// identifiably the one sbxw's terminal drives — an island too old to know
    /// would otherwise answer one session's question in another's terminal.
    /// Then the hooks must show the question gone within
    /// [`ANSWER_TAKEN_WITHIN`], or [`AnswerError::NotTaken`]: a caller never
    /// reports success for keys Claude Code did not take.
    pub async fn answer(self: &Arc<Self>, sandbox: &SandboxRef, kind: SessionKind, answers: Vec<Vec<u32>>) -> Result<(), AnswerError> {
        // An agent that reports no question has none to answer, and its
        // terminal gets no keystroke of sbxw's.
        if let Some(why) = self.no_question_refusal(sandbox) {
            return Err(AnswerError::Ambiguous(why));
        }
        let Some(session) = self.sessions.live(&SessionKey::new(sandbox.clone(), kind)) else {
            return Err(AnswerError::NoSession);
        };
        if answers.is_empty() || answers.iter().any(Vec::is_empty) {
            return Err(AnswerError::NoIndices);
        }
        let (key, asked) = {
            let book = self.agents.lock().unwrap();
            let key = book.answerable(&sandbox.to_string()).map_err(|e| AnswerError::Ambiguous(e.to_string()))?;
            let asked = book.prompt_of(&key);
            (key, asked)
        };
        let shapes: Vec<StepShape> = asked.iter().map(StepShape::of).collect();
        // Never the indices: they are the person's answer (the remote
        // journal's rule holds for every log line).
        tracing::debug!("answer '{sandbox}': {} step(s)", shapes.len());
        typing::keys(&session, &answer_keystrokes(&answers, &shapes)).await;
        let deadline = tokio::time::Instant::now() + ANSWER_TAKEN_WITHIN;
        loop {
            let still = !asked.is_empty() && self.agents.lock().unwrap().prompt_of(&key) == asked;
            if !still {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!("answer '{sandbox}': typed, but the question is still open");
                return Err(AnswerError::NotTaken);
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let infos = self.agents.lock().unwrap().answered(&key, true, now_ms());
        for i in infos {
            self.send(Event::Session(i));
        }
        Ok(())
    }

    /// Raw bytes into a terminal the caller names: no inference, so no guard.
    pub async fn input(&self, sandbox: &SandboxRef, kind: SessionKind, data: &[u8]) -> bool {
        match self.sessions.live(&SessionKey::new(sandbox.clone(), kind)) {
            Some(s) => {
                s.write(&[data]).await;
                true
            }
            None => false,
        }
    }
}

/// Whether sbxw starts `agent` (as sbx and a session's record name it) on
/// the configured model: `claude_model` is an Anthropic model, so only a
/// kind that runs Anthropic's. An agent sbxw does not run is none.
fn runs_configured_model(agent: &str) -> bool {
    sbxw_core::agent_kind::AgentKind::from_sbx(agent).is_some_and(|k| k.provider() == sbxw_core::accounts::Provider::Anthropic)
}

/// The sandbox whose record fills `info`'s model: a Claude session that
/// reported none (see [`App::fill_model`]).
fn needs_model(info: &SessionInfo) -> Option<SandboxRef> {
    if info.model.is_some() || !runs_configured_model(&info.agent) {
        return None;
    }
    SandboxRef::parse(&info.sandbox).ok()
}

#[cfg(test)]
mod tests {
    use crate::testing::app;
    use sbxw_core::agents::SessionState;
    use sbxw_core::SandboxRef;
    use serde_json::json;

    fn state(app: &crate::app::App, sid: &str) -> SessionState {
        let snap = app.agents.lock().unwrap().snapshot(|_| true, crate::app::now_ms());
        snap.into_iter().find(|i| i.session_id.as_deref() == Some(sid)).map(|i| i.state).expect("a session")
    }

    /// The reported case, end to end through `ingest_hook`: a thread's
    /// foreground `cargo test`, its lead's message arriving, a notice from
    /// Claude Code meanwhile. Never "wants you"; a real prompt still is.
    #[test]
    fn a_thread_at_work_is_not_shown_wanting_you() {
        let (_d, app) = app();
        let sb = SandboxRef::parse("myapp").unwrap();
        let post = |mut ev: serde_json::Value| {
            ev["session_id"] = "sid-a".into();
            ev["hook_version"] = 3.into();
            ev["sbxw_thread"] = "a".into();
            app.ingest_hook(&sb, ev);
        };
        post(json!({"hook_event_name": "SessionStart"}));
        post(json!({"hook_event_name": "UserPromptSubmit", "prompt": "fix the status"}));
        post(json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "cargo test"}}));
        post(json!({"hook_event_name": "Notification", "notification_type": "agent_completed", "message": "MCP sbxw et concierge Jarvis finished"}));
        assert_eq!(state(&app, "sid-a"), SessionState::Working);
        post(json!({"hook_event_name": "Notification", "notification_type": "a_type_from_next_year", "message": "news"}));
        assert_eq!(state(&app, "sid-a"), SessionState::Working);
        post(json!({"hook_event_name": "PostToolUse", "tool_name": "Bash"}));
        assert_eq!(state(&app, "sid-a"), SessionState::Working);
        post(json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "git push"}}));
        post(json!({"hook_event_name": "Notification", "notification_type": "permission_prompt", "message": "Claude needs your permission to use Bash"}));
        assert_eq!(state(&app, "sid-a"), SessionState::Attention, "a real prompt still summons");
        post(json!({"hook_event_name": "PostToolUse", "tool_name": "Bash"}));
        assert_eq!(state(&app, "sid-a"), SessionState::Working, "answered");
    }

    /// The user's case, end to end through `ingest_hook`: a thread ends its
    /// turn while a background shell of its own runs. Shown at work with
    /// what it waits for, never as wanting the person; a team note's line is
    /// typed to it as to any working session.
    #[test]
    fn a_thread_waiting_on_its_background_command_is_at_work() {
        let (_d, app) = app();
        let sb = SandboxRef::parse("myapp").unwrap();
        let post = |mut ev: serde_json::Value| {
            ev["session_id"] = "sid-b".into();
            ev["hook_version"] = 3.into();
            ev["sbxw_thread"] = "scope-picker".into();
            app.ingest_hook(&sb, ev);
        };
        let info = || {
            let snap = app.agents.lock().unwrap().snapshot(|_| true, crate::app::now_ms());
            snap.into_iter().find(|i| i.session_id.as_deref() == Some("sid-b")).expect("a session")
        };
        post(json!({"hook_event_name": "SessionStart"}));
        post(json!({"hook_event_name": "UserPromptSubmit", "prompt": "build the picker"}));
        post(json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "cargo test", "run_in_background": true}}));
        post(json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "cargo test", "run_in_background": true}}));
        post(json!({"hook_event_name": "Stop", "stop_hook_active": false, "last_assistant_message": "Tests run in the background.",
            "background_tasks": [{"id": "b1", "type": "shell", "status": "running", "description": "cargo test", "command": "cargo test"}],
            "session_crons": []}));
        let i = info();
        assert_eq!(i.state, SessionState::Working, "busy, not attention, not idle");
        assert_eq!(i.background.as_ref().map(|b| b.shells), Some(1));
        assert_eq!(i.activity.as_deref(), Some("Waiting for its background command"));
        let wire = serde_json::to_value(&i).unwrap();
        assert_eq!(wire["state"], "working", "a client that ignores `background` still reads it at work");
        assert_eq!(wire["background"]["shells"], 1);
        // The periodic tick does not end it before the bound.
        app.flush_session_costs();
        assert_eq!(state(&app, "sid-b"), SessionState::Working);
        // A team note's line is typed, as to a working session.
        let d = app.note_targets(&sb, &["scope-picker".to_string()], |_| true);
        assert_eq!(d, vec![("scope-picker".to_string(), sbxw_core::team::Delivery::Type)]);
        // The command ends: Claude Code wakes the session, which finishes.
        post(json!({"hook_event_name": "UserPromptSubmit", "prompt": "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n</task-notification>"}));
        assert_eq!(info().background, None);
        post(json!({"hook_event_name": "Stop", "background_tasks": [], "session_crons": []}));
        assert_eq!(state(&app, "sid-b"), SessionState::Idle);
    }

    /// The user's case on sbxw-2, end to end through `ingest_hook`: right
    /// after a daemon restart (no terminal held), the lead's busy session
    /// and four idle ones report, then a harness background spare starts.
    /// All five stay, the spare is its own background record, and each says
    /// why it cannot be typed into from here.
    #[test]
    fn a_background_spare_after_a_restart_keeps_the_terminals_sessions() {
        let (_d, app) = app();
        let sb = SandboxRef::parse("sbxw-2").unwrap();
        let term = |event: &str, sid: &str, proc: &str| {
            app.ingest_hook(&sb, json!({"hook_event_name": event, "session_id": sid, "hook_version": 3, "agent_proc": proc,
                "ancestry": ["MainThread", "claude"]}));
        };
        term("PreToolUse", "lead", "100:5");
        for (n, sid) in ["i1", "i2", "i3", "i4"].iter().enumerate() {
            term("Stop", sid, &format!("{}:6", 200 + n));
        }
        app.ingest_hook(&sb, json!({"hook_event_name": "SessionStart", "session_id": "spare", "hook_version": 3, "agent_proc": "300:7",
            "ancestry": ["MainThread", "2.1.328", "2.1.328", "claude"], "live_procs": ["300:7"]}));
        let infos = app.session_infos();
        assert_eq!(infos.len(), 6, "five terminals' sessions and the spare");
        let of = |sid: &str| infos.iter().find(|i| i.session_id.as_deref() == Some(sid)).unwrap().clone();
        assert_eq!(of("lead").state, SessionState::Working);
        assert_eq!(of("lead").unanswerable.as_deref().map(|u| u.reason), Some("no_terminal"), "the daemon restarted: it holds no terminal");
        assert_eq!(of("spare").kind, Some(sbxw_core::agents::RecordKind::Background));
        assert_eq!(of("spare").unanswerable.as_deref().map(|u| u.reason), Some("background"));
        let wire = serde_json::to_value(of("lead")).unwrap();
        assert_eq!(wire["unanswerable"]["sessions"], 5);
        assert!(wire.get("kind").is_none());
        // The sandbox's model is the terminal's session's, never the spare's.
        app.report_session_model(&sb, "spare", sbxw_core::agents::ModelReport::new(Some("claude-haiku-5-5"), Some("Haiku 5.5")).unwrap());
        let (id, _) = app.main_model("sbxw-2", "claude", &app.session_infos());
        assert_ne!(id.as_deref(), Some("claude-haiku-5-5"));
    }

    /// Sessions that reported no model, several to a sandbox: each gets its
    /// own, from its sandbox's record (its thread's model, else the
    /// snapshot's), and a sandbox's record never fills another's.
    #[test]
    fn session_infos_fill_each_sessions_model_from_its_own_record() {
        let (_d, app) = app();
        let a = SandboxRef::parse("a").unwrap();
        let b = SandboxRef::parse("b").unwrap();
        for (sb, main) in [(&a, "model-a"), (&b, "model-b")] {
            app.store
                .update(sb, |r| {
                    r.config_snapshot = Some(Box::new(sbxw_core::config::Config { claude_model: main.into(), ..Default::default() }));
                    r.threads.insert("t1".into(), crate::store::ThreadRecord { repo: ".".into(), model: Some(format!("{main}-t1")), same_worktree: false, ..Default::default() });
                    r.threads.insert("t2".into(), crate::store::ThreadRecord { repo: ".".into(), model: None, same_worktree: false, ..Default::default() });
                })
                .unwrap();
        }
        for sb in [&a, &b] {
            app.ingest_hook(sb, json!({"hook_event_name": "SessionStart", "session_id": format!("{sb}-main"), "hook_version": 2}));
            for t in ["t1", "t2"] {
                app.ingest_hook(sb, json!({"hook_event_name": "SessionStart", "session_id": format!("{sb}-{t}"), "sbxw_thread": t, "hook_version": 2}));
            }
        }
        let infos = app.session_infos();
        let model = |sid: &str| infos.iter().find(|i| i.session_id.as_deref() == Some(sid)).unwrap().model.clone();
        assert_eq!(infos.len(), 6);
        for (sb, main) in [("a", "model-a"), ("b", "model-b")] {
            assert_eq!(model(&format!("{sb}-main")).as_deref(), Some(main));
            assert_eq!(model(&format!("{sb}-t1")), Some(format!("{main}-t1")));
            assert_eq!(model(&format!("{sb}-t2")).as_deref(), Some(main), "a thread opened on no model: the sandbox's");
        }
        // A session that reported its model keeps it.
        app.report_session_model(&a, "a-t2", sbxw_core::agents::ModelReport::new(Some("claude-haiku-5-5"), Some("Haiku 5.5")).unwrap());
        let infos = app.session_infos();
        let t2 = infos.iter().find(|i| i.session_id.as_deref() == Some("a-t2")).unwrap();
        assert_eq!(t2.model.as_deref(), Some("claude-haiku-5-5"));
    }
}
