//! Lead mode as a state the daemon can vouch for (reliability audit, D3 to
//! D5): a sandbox's lead is `waiting` (the person pressed Team, the agent is
//! not idle yet), `activating` (`/lead` was typed, the session has not
//! confirmed), or `leading` (the session called `lead_ack`). Off is absent.
//!
//! `leading` is what [`App::leading`] lists: a bound lead with no pending
//! step. Waiting and activating live in `App::lead_pending`, in memory only:
//! a lead goes to disk (`LeadRecord`) once it is confirmed, so a restarted
//! daemon never brings back a lead nobody confirmed.
//!
//! Every change of state sends `Event::Lead`, every fall back to off
//! `Event::LeadEnd`: a client reads `/api/lead-states` on either.

use crate::app::{now_ms, App};
use crate::bus::Event;
use crate::store::LeadRecord;
use sbxw_core::messages;
use sbxw_core::session::{SessionKey, SessionKind};
use sbxw_core::SandboxRef;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// How long a Team click waits for an idle agent before it falls back to off.
pub const LEAD_WAIT_MAX_MS: u64 = 10 * 60 * 1000;
/// How long the session has, once `/lead` is typed (a turn starts at
/// once), to call `lead_ack`. A conversation the lead followed has its own
/// clock ([`AckClock`]).
pub const LEAD_ACK_MAX_MS: u64 = 90 * 1000;
/// After a turn of a followed conversation ends with no `lead_ack`, how
/// long before the lead falls back to off: the ack's request and the turn's
/// `Stop` hook may cross.
pub const LEAD_ACK_GRACE_MS: u64 = 15 * 1000;
/// How long the reason of a fall back to off stays in `/api/lead-states`.
pub const LEAD_REASON_KEEP_MS: u64 = 2 * 60 * 1000;
/// How often waits and deadlines are looked at ([`App::lead_tick`]).
pub const TICK: Duration = Duration::from_secs(2);

/// What `lead_ack` answers a session sbxw did not make lead (a `/lead`
/// typed by hand, a cancelled or expired request). Fixed text.
pub const ACK_REFUSED: &str = "Refused: sbxw has no Team request for this sandbox, so lead mode \
     is off and this session is not the lead. Do not lead: propose no plan and follow no thread. \
     Tell the person that a /lead typed by hand does not turn lead mode on: to make this session \
     the lead, they press Team in sbxw.";

/// `lead_ack` while the Team click still waits for an idle agent.
pub const ACK_WAITING: &str = "Not yet: the person pressed Team, and sbxw types /lead itself as \
     soon as this session is idle. Do not lead yet: finish your turn.";

/// What a lead tool answers a main session of a leading sandbox that is not
/// the lead's process (an old copy of the lead's conversation, still
/// running with no terminal). Fixed text.
pub const NOT_THE_LEAD: &str = "Refused: another session of this sandbox leads now: do not lead. \
     Propose no plan, review no thread and answer no thread's message. Tell the person this \
     session no longer leads and can be ended.";

/// `team_note` from a main session that is not the lead's. Fixed text.
pub const NOTE_NOT_THE_LEAD: &str = "Refused: this note was not sent. Another session of this \
     sandbox leads now, so this session cannot write to the team as its lead. Do not lead; tell \
     the person this session no longer leads and can be ended.";

/// The variable each attach of a main terminal is started with (a fresh
/// random value each time): the hook reports it back, so the daemon knows
/// which agent process is its terminal's.
pub const ATTACH_ENV: &str = "SBXW_ATTACH";

/// `lead_ack` from a thread's session.
pub const ACK_THREAD: &str = "Refused: a thread cannot be the lead. Only the sandbox's main \
     session leads; carry on with your thread's goal.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LeadPhase {
    Waiting,
    Activating,
    Leading,
    /// Only with a reason, a short while after a fall back to off.
    Off,
}

/// What an activating lead's clock waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckClock {
    /// `until_ms` runs: `/lead` was just typed (a turn starts at once), or
    /// a followed conversation's turn ended with no ack (the grace).
    Deadline,
    /// A conversation the lead followed (`/clear`, a compaction at the
    /// prompt) is idle: the context it got starts no turn, so it cannot
    /// answer before the person types. No deadline until its next turn.
    NextTurn,
    /// That conversation's turn runs: it can call `lead_ack`. No deadline
    /// until the turn ends (`Stop`), then [`LEAD_ACK_GRACE_MS`].
    ThisTurn,
}

/// A lead asked for and not confirmed yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    /// [`LeadPhase::Waiting`] or [`LeadPhase::Activating`].
    pub phase: LeadPhase,
    pub since_ms: u64,
    /// Past it, the lead falls back to off, while `clock` is `Deadline`.
    pub until_ms: u64,
    pub clock: AckClock,
    /// A conversation the lead followed, not a Team click.
    pub followed: bool,
}

/// One sandbox in `/api/lead-states`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeadState {
    pub state: LeadPhase,
    pub since_ms: u64,
    /// The last failure message, "" when none.
    pub reason: String,
    /// The lead's session name, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Main sessions of the sandbox that are not the lead's process: old
    /// copies, with no terminal. Each can be ended by the person.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<OtherSession>,
}

/// A main session of a leading sandbox that does not lead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OtherSession {
    /// `<pid>:<start>`: what `End session` names.
    pub proc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub session_id: String,
    /// When this daemon first heard of it.
    pub since_ms: u64,
    /// When it last sent a hook event.
    pub event_ms: u64,
    /// Whether sbxw's terminal shows it (never, for a session the person
    /// can end).
    pub terminal: bool,
}

/// Who calls a lead tool, as its relay server says: its agent process
/// (`<pid>:<start>`, read from /proc, never from the tool's arguments) and
/// its session name. Both absent from a relay server older than this.
#[derive(Debug, Clone, Copy, Default)]
pub struct Caller<'a> {
    pub proc: Option<&'a str>,
    pub name: Option<&'a str>,
}

impl<'a> Caller<'a> {
    /// From a body's `agent_proc` and `session_name`: a proc that is not
    /// `<digits>:<digits>` counts as absent.
    pub fn new(proc: Option<&'a str>, name: Option<&'a str>) -> Self {
        Caller { proc: proc.map(str::trim).filter(|p| valid_proc(p)), name: name.map(str::trim).filter(|n| !n.is_empty()) }
    }
}

/// `<pid>:<start>`, digits only.
pub fn valid_proc(p: &str) -> bool {
    let Some((pid, start)) = p.split_once(':') else { return false };
    p.len() <= 40 && !pid.is_empty() && !start.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && start.bytes().all(|b| b.is_ascii_digit())
}

impl App {
    /// Every sandbox whose lead is not off, and those that fell back to off
    /// in the last [`LEAD_REASON_KEEP_MS`] (state `off`, with the reason).
    pub fn lead_states(&self) -> BTreeMap<String, LeadState> {
        let leading = self.leading();
        let now = now_ms();
        let mut out = BTreeMap::new();
        {
            let mut failed = self.lead_failed.lock().unwrap();
            failed.retain(|_, (_, at)| now.saturating_sub(*at) <= LEAD_REASON_KEEP_MS);
            for (sb, (reason, at)) in failed.iter() {
                out.insert(sb.to_string(), LeadState { state: LeadPhase::Off, since_ms: *at, reason: reason.clone(), name: None, others: vec![] });
            }
        }
        let reason_of = |out: &BTreeMap<String, LeadState>, sb: &str| out.get(sb).map(|s| s.reason.clone()).unwrap_or_default();
        let recs = self.lead_recs.lock().unwrap().clone();
        for name in leading {
            let since_ms = SandboxRef::parse(&name).ok().and_then(|sb| recs.get(&sb).map(|r| r.since_ms)).unwrap_or(now);
            let reason = reason_of(&out, &name);
            out.insert(name, LeadState { state: LeadPhase::Leading, since_ms, reason, name: None, others: vec![] });
        }
        for (sb, p) in self.lead_pending.lock().unwrap().iter() {
            let name = sb.to_string();
            let reason = reason_of(&out, &name);
            out.insert(name, LeadState { state: p.phase, since_ms: p.since_ms, reason, name: None, others: vec![] });
        }
        for (name, st) in out.iter_mut().filter(|(_, st)| st.state != LeadPhase::Off) {
            let Ok(sb) = SandboxRef::parse(name) else { continue };
            st.name = recs.get(&sb).and_then(|r| r.name.clone());
            st.others = self.lead_others(&sb);
        }
        out
    }

    /// The pending step of `sandbox`'s lead, if any.
    pub fn lead_pending_of(&self, sandbox: &SandboxRef) -> Option<Pending> {
        self.lead_pending.lock().unwrap().get(sandbox).copied()
    }

    /// The desktop's Team click (`POST /api/sandboxes/:name/lead`): `/lead`
    /// is typed only into an idle agent, by the phone's rule
    /// (`remote_can_type`); otherwise the lead waits, and [`App::lead_tick`]
    /// types it once the agent is idle, for [`LEAD_WAIT_MAX_MS`] at most.
    /// Idempotent: a lead already asked for, activating or leading is left.
    pub async fn lead_request(self: &Arc<Self>, sandbox: &SandboxRef) -> Result<(), String> {
        // Team mode needs an agent that has it: refused before anything is
        // installed, opened or typed.
        if let Some(why) = self.unsupported(sandbox, sbxw_core::agent_kind::Feature::Lead) {
            return Err(why);
        }
        if self.lead_pending_of(sandbox).is_some() || self.leading().contains(&sandbox.to_string()) {
            return Ok(());
        }
        self.lead_install(sandbox).await?;
        // No terminal yet (the pane is still connecting, the sandbox was
        // stopped): opened here, and its agent is waited for like a busy one.
        if !self.sessions.is_live(&SessionKey::agent(sandbox)) {
            self.open_session(&SessionKey::agent(sandbox)).await.map_err(|e| format!("{e:#}"))?;
        }
        if self.remote_can_type(sandbox).is_ok() {
            return self.lead_type(sandbox, false).await;
        }
        let now = now_ms();
        {
            let mut pending = self.lead_pending.lock().unwrap();
            if pending.contains_key(sandbox) {
                return Ok(());
            }
            pending.insert(sandbox.clone(), Pending { phase: LeadPhase::Waiting, since_ms: now, until_ms: now + LEAD_WAIT_MAX_MS, clock: AckClock::Deadline, followed: false });
        }
        self.lead_failed.lock().unwrap().remove(sandbox);
        tracing::info!("plans: '{sandbox}' waits for an idle agent before /lead is typed");
        self.send(Event::Lead(sandbox.into()));
        Ok(())
    }

    /// `POST /api/sandboxes/:name/lead/cancel`: a lead `waiting` or
    /// `activating` goes back to off. Nothing is typed; a `lead_ack` that
    /// comes later is refused.
    pub fn lead_cancel(&self, sandbox: &SandboxRef) -> Result<(), String> {
        if self.lead_pending.lock().unwrap().remove(sandbox).is_none() {
            return Err(format!("'{sandbox}' has no lead waiting or activating"));
        }
        self.forget_lead(sandbox);
        self.lead_failed.lock().unwrap().remove(sandbox);
        tracing::info!("plans: the person cancelled the lead of '{sandbox}' before it was confirmed");
        self.send(Event::LeadEnd(sandbox.into()));
        Ok(())
    }

    /// The relay's `lead_ack`, from `sandbox`'s token: its main session says
    /// it took the lead. Turns `activating` into `leading`; anything else is
    /// refused with a fixed text (the agent's words are never read). The
    /// answer, on success, is what the session is told: the open plans it
    /// follows again, when Team came back on over plans its end had closed.
    pub fn lead_ack(self: &Arc<Self>, sandbox: &SandboxRef, thread: Option<&str>) -> Result<String, String> {
        self.lead_ack_from(sandbox, thread, Caller::default())
    }

    /// [`App::lead_ack`] from `caller`: only the lead's process is
    /// confirmed; another main session is refused with [`NOT_THE_LEAD`].
    pub fn lead_ack_from(self: &Arc<Self>, sandbox: &SandboxRef, thread: Option<&str>, caller: Caller<'_>) -> Result<String, String> {
        if thread.is_some_and(|t| !t.trim().is_empty()) {
            return Err(ACK_THREAD.into());
        }
        let phase = self.lead_pending_of(sandbox).map(|p| p.phase);
        match phase {
            Some(LeadPhase::Activating) => self.lead_caller_check(sandbox, caller)?,
            Some(_) => return Err(ACK_WAITING.into()),
            None if self.leading().contains(&sandbox.to_string()) => {
                self.lead_caller_check(sandbox, caller)?;
                self.lead_name_seen(sandbox, caller.name);
                return Ok("Confirmed: you already lead this sandbox.".into());
            }
            None => {
                tracing::info!("plans: '{sandbox}' called lead_ack with no lead requested: refused");
                return Err(ACK_REFUSED.into());
            }
        }
        // Still the terminal `/lead` was typed into?
        if !self.leads.lock().unwrap().contains_key(sandbox) {
            self.lead_fail(sandbox, "The agent's terminal closed before the session confirmed the lead.");
            return Err(ACK_REFUSED.into());
        }
        let now = now_ms();
        let rec = {
            let mut recs = self.lead_recs.lock().unwrap();
            let Some(r) = recs.get_mut(sandbox) else {
                drop(recs);
                self.lead_fail(sandbox, "The lead's record was lost before it was confirmed.");
                return Err(ACK_REFUSED.into());
            };
            r.since_ms = now;
            r.bound_ms = now;
            r.clone()
        };
        self.lead_pending.lock().unwrap().remove(sandbox);
        self.lead_failed.lock().unwrap().remove(sandbox);
        self.save_lead(sandbox, Some(rec));
        tracing::info!("plans: '{sandbox}' confirmed it leads");
        self.send(Event::Lead(sandbox.into()));
        self.lead_name_seen(sandbox, caller.name);
        // Plans its last end closed are this sandbox's lead's again.
        let back = self.plans.lock().unwrap().resume_lead(&sandbox.to_string(), now);
        let text = messages::lead_resumed(&back);
        if !back.is_empty() {
            tracing::info!("plans: '{sandbox}' leads again, {} open plan(s) given back", back.len());
        }
        for p in back {
            self.plan_changed(p);
        }
        Ok(match text {
            Some(t) => format!("Confirmed: you lead this sandbox.\n\n{t}"),
            None => "Confirmed: you lead this sandbox.".into(),
        })
    }

    /// Install `/lead` and refresh the relay server (a sandbox from before
    /// plans lacks its tools).
    pub(crate) async fn lead_install(&self, sandbox: &SandboxRef) -> Result<(), String> {
        use sbxw_core::tooling::Tooling;
        // `/lead` is a Claude Code command, written into its own files.
        if let Some(why) = self.unsupported(sandbox, sbxw_core::agent_kind::Feature::Lead) {
            return Err(why);
        }
        let token = self.store.token(sandbox).map_err(|e| format!("{e:#}"))?;
        let batch = Tooling::new()
            .agent_token(&token)
            .relay(&self.agent_port_for(sandbox).await.map_err(|e| format!("{e:#}"))?)
            .lead_command();
        let outcome = self.sbx_of(sandbox).await?.tooling(&sandbox.name, &batch).await.map_err(|e| format!("{e:#}"))?;
        if let Some((piece, e)) = outcome.failed.first() {
            return Err(format!("{piece}: {e}"));
        }
        Ok(())
    }

    /// Type `/lead` into the main terminal now, and wait for `lead_ack`
    /// ([`LEAD_ACK_MAX_MS`]). `from_waiting`: only if the lead still waits
    /// (a cancel in between wins).
    pub(crate) async fn lead_type(self: &Arc<Self>, sandbox: &SandboxRef, from_waiting: bool) -> Result<(), String> {
        let Some(s) = self.sessions.live(&SessionKey::agent(sandbox)) else {
            return Err(format!("'{sandbox}' has no agent terminal open: open it, then press Team"));
        };
        let now = now_ms();
        {
            let mut leads = self.leads.lock().unwrap();
            let mut recs = self.lead_recs.lock().unwrap();
            let mut pending = self.lead_pending.lock().unwrap();
            match pending.get(sandbox).map(|p| p.phase) {
                Some(LeadPhase::Waiting) if from_waiting => {}
                None if !from_waiting && !leads.contains_key(sandbox) => {}
                // Cancelled, already typed, or already leading.
                _ => return Ok(()),
            }
            // The conversation the person turned the team on in. Unknown when
            // the agent has not reported yet: filled by the first `leading()`
            // while this very terminal is still the main one.
            let session_id = self.main_session_id(sandbox);
            // The terminal's process, when the hooks said which: the one
            // `/lead` is typed into.
            let proc = self.terminal_proc(sandbox);
            let name = proc.as_deref().and_then(|p| self.proc_name(sandbox, p));
            leads.insert(sandbox.clone(), Arc::as_ptr(&s) as usize);
            recs.insert(sandbox.clone(), LeadRecord { since_ms: now, session_id, bound_ms: now, proc, name });
            pending.insert(sandbox.clone(), Pending { phase: LeadPhase::Activating, since_ms: now, until_ms: now + LEAD_ACK_MAX_MS, clock: AckClock::Deadline, followed: false });
        }
        self.lead_failed.lock().unwrap().remove(sandbox);
        if let Err(e) = self.push_text(sandbox, SessionKind::Agent, messages::LEAD_COMMAND).await {
            self.lead_fail(sandbox, &format!("sbxw could not type /lead: {e}"));
            return Err(e);
        }
        tracing::info!("plans: /lead typed into '{sandbox}', waiting for its lead_ack");
        self.send(Event::Lead(sandbox.into()));
        Ok(())
    }

    /// A lead not confirmed, or lost, falls back to off with `reason`, shown
    /// in `/api/lead-states` for [`LEAD_REASON_KEEP_MS`].
    pub(crate) fn lead_fail(&self, sandbox: &SandboxRef, reason: &str) {
        self.lead_pending.lock().unwrap().remove(sandbox);
        self.forget_lead(sandbox);
        self.lead_dropped(sandbox, reason);
    }

    /// Bookkeeping of a fall back to off: the reason kept, `LeadEnd` sent.
    pub(crate) fn lead_dropped(&self, sandbox: &SandboxRef, reason: &str) {
        tracing::info!("plans: lead mode of '{sandbox}' is off: {reason}");
        self.lead_failed.lock().unwrap().insert(sandbox.clone(), (reason.to_string(), now_ms()));
        self.send(Event::LeadEnd(sandbox.into()));
    }

    /// Every [`TICK`]: a waiting lead is typed once its agent is idle, or
    /// falls back to off past [`LEAD_WAIT_MAX_MS`]; an activating one falls
    /// back past its deadline; and [`App::leading`] runs, which sends
    /// `LeadEnd` for every lead it drops.
    pub async fn lead_tick(self: &Arc<Self>) {
        let now = now_ms();
        let pending: Vec<(SandboxRef, Pending)> = self.lead_pending.lock().unwrap().iter().map(|(s, p)| (s.clone(), *p)).collect();
        for (sb, p) in pending {
            match p.phase {
                LeadPhase::Waiting if now >= p.until_ms => self.lead_fail(
                    &sb,
                    "The agent was not idle within 10 minutes, so /lead was not typed. Press Team again when it is idle.",
                ),
                LeadPhase::Waiting if !self.sessions.is_live(&SessionKey::agent(&sb)) => {
                    self.lead_fail(&sb, "The agent's terminal closed before it was idle.")
                }
                LeadPhase::Waiting => {
                    if self.remote_can_type(&sb).is_ok() {
                        // On a failure, `lead_type` has fallen back to off.
                        let _ = self.lead_type(&sb, true).await;
                    }
                }
                LeadPhase::Activating if p.clock == AckClock::Deadline && now >= p.until_ms => self.lead_fail(
                    &sb,
                    if !p.followed {
                        "The session did not confirm it took the lead within 90 seconds. Press Team again."
                    } else {
                        "The lead's new conversation ended a turn without confirming it leads. Press Team again."
                    },
                ),
                _ => {}
            }
        }
        self.leading();
    }

    /// A new conversation in the lead's own terminal (`/clear`, a
    /// compaction, `/resume`): the record follows it, back to `activating`
    /// until it calls `lead_ack` again. Only ever keeps a lead that exists
    /// (`leading` or `activating`, bound to this very terminal); never
    /// creates one. `true` when the lead was moved: the session must be
    /// given its instructions again (see `svc::session_context`).
    pub(crate) fn lead_follow_conversation(&self, sandbox: &SandboxRef, session_id: &str, compacted: bool, proc: Option<&str>) -> bool {
        // The clock waits for the conversation's next turn, even after a
        // compaction in the middle of one: its `SessionStart` shows the
        // session idle, and the rest of that turn may still ack (any clock
        // takes an ack). Late, never early.
        let clock = AckClock::NextTurn;
        let Some(s) = self.sessions.live(&SessionKey::agent(sandbox)) else { return false };
        if let Some(p) = proc {
            if self.lead_take_over(sandbox, session_id, p, &s) {
                return true;
            }
            // Another process than the lead's, not the terminal's: not a
            // conversation of the lead's.
            let lead = self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.proc.clone());
            if lead.is_some_and(|l| l != p) {
                return false;
            }
        }
        // The session the terminal shows must be this one: a session started
        // over SSH, or a thread's, is not the lead's.
        if self.main_session_id(sandbox).as_deref() != Some(session_id) {
            return false;
        }
        let now = now_ms();
        {
            let leads = self.leads.lock().unwrap();
            let mut recs = self.lead_recs.lock().unwrap();
            let mut pending = self.lead_pending.lock().unwrap();
            if leads.get(sandbox) != Some(&(Arc::as_ptr(&s) as usize)) {
                return false;
            }
            let Some(rec) = recs.get_mut(sandbox) else { return false };
            if matches!(pending.get(sandbox).map(|p| p.phase), Some(LeadPhase::Waiting)) {
                return false;
            }
            let moved = rec.session_id.as_deref() != Some(session_id);
            if !moved && !compacted {
                return false;
            }
            rec.session_id = Some(session_id.to_string());
            rec.bound_ms = now;
            if let Some(p) = proc {
                rec.proc.get_or_insert_with(|| p.to_string());
            }
            pending.insert(sandbox.clone(), Pending { phase: LeadPhase::Activating, since_ms: now, until_ms: u64::MAX, clock, followed: true });
        }
        tracing::info!("plans: the lead of '{sandbox}' started a new conversation: its instructions are given again, waiting for its lead_ack");
        self.send(Event::Lead(sandbox.into()));
        true
    }
}

impl App {
    /// A hook event of `sandbox`'s session `session_id` (never a thread's):
    /// the ack clock of a followed conversation starts with its turn, and
    /// runs out [`LEAD_ACK_GRACE_MS`] after that turn ends with no ack. A
    /// session other than the lead's recorded one changes nothing.
    pub(crate) fn lead_turn_event(&self, sandbox: &SandboxRef, session_id: &str, event: &str) {
        let now = now_ms();
        let recs = self.lead_recs.lock().unwrap();
        if recs.get(sandbox).and_then(|r| r.session_id.as_deref()) != Some(session_id) {
            return;
        }
        let mut pending = self.lead_pending.lock().unwrap();
        let Some(p) = pending.get_mut(sandbox).filter(|p| p.phase == LeadPhase::Activating) else { return };
        match (p.clock, event) {
            (AckClock::NextTurn, "UserPromptSubmit") => p.clock = AckClock::ThisTurn,
            (AckClock::ThisTurn, "Stop") => {
                p.clock = AckClock::Deadline;
                p.until_ms = now + LEAD_ACK_GRACE_MS;
            }
            _ => {}
        }
    }
}

/// One lead per sandbox: the lead is one agent process (`LeadRecord::proc`),
/// not "any main session". Two processes can run the same conversation (the
/// person resumed it in a new terminal while the old one lives on with none,
/// a daemon restart ends sbxw's terminals, not the agents in them): the one
/// in sbxw's terminal leads, the other is told it does not, the threads are
/// told who leads, and the person sees the other one and can end it.
impl App {
    /// A fresh attach of `sandbox`'s main terminal: its `SBXW_ATTACH` value.
    pub(crate) fn note_attach(&self, sandbox: &SandboxRef) -> String {
        let nonce = sbxw_core::ids::random_hex(16);
        self.attaches.lock().unwrap().insert(sandbox.clone(), (nonce.clone(), now_ms()));
        // The book's proof of the terminal (agents::terminal_proof): a main
        // session that works in a thread's worktree stays the terminal's.
        self.agents.lock().unwrap().set_attach(&sandbox.to_string(), &nonce);
        nonce
    }

    /// The agent process sbxw's main terminal of `sandbox` runs, when it can
    /// be told: the one whose hook reports the terminal's attach; else (a
    /// hook or process from before the attach variable) the only main
    /// process, or the newest one first heard of since the attach and
    /// started by no other attach. `None` without a live terminal.
    pub(crate) fn terminal_proc(&self, sandbox: &SandboxRef) -> Option<String> {
        if !self.sessions.is_live(&SessionKey::agent(sandbox)) {
            return None;
        }
        let mains = self.agents.lock().unwrap().main_procs(&sandbox.to_string());
        let attach = self.attaches.lock().unwrap().get(sandbox).cloned();
        if let Some((nonce, _)) = &attach {
            if let Some(m) = mains.iter().find(|m| m.attach.as_deref() == Some(nonce.as_str())) {
                return Some(m.proc.clone());
            }
        }
        let unmarked: Vec<_> = mains.iter().filter(|m| m.attach.is_none() || attach.is_none()).collect();
        if let ([one], 1) = (unmarked.as_slice(), mains.len()) {
            return Some(one.proc.clone());
        }
        let since = attach.map(|(_, at)| at)?;
        unmarked.into_iter().filter(|m| m.started_ms >= since).max_by_key(|m| m.started_ms).map(|m| m.proc.clone())
    }

    /// The session name `proc` of `sandbox` reported, when it did.
    pub(crate) fn proc_name(&self, sandbox: &SandboxRef, proc: &str) -> Option<String> {
        self.agents.lock().unwrap().main_procs(&sandbox.to_string()).into_iter().find(|m| m.proc == proc).and_then(|m| m.name)
    }

    /// The main sessions of a leading `sandbox` that are not its lead's
    /// process, oldest first.
    pub fn lead_others(&self, sandbox: &SandboxRef) -> Vec<OtherSession> {
        let Some(lead) = self.lead_recs.lock().unwrap().get(sandbox).map(|r| r.proc.clone()) else { return vec![] };
        let terminal = self.terminal_proc(sandbox);
        self.agents
            .lock()
            .unwrap()
            .main_procs(&sandbox.to_string())
            .into_iter()
            .filter(|m| lead.as_deref() != Some(m.proc.as_str()))
            // A lead whose process is not known yet: the terminal's is it.
            .filter(|m| lead.is_some() || terminal.as_deref() != Some(m.proc.as_str()))
            .map(|m| OtherSession {
                terminal: terminal.as_deref() == Some(m.proc.as_str()),
                proc: m.proc,
                name: m.name,
                session_id: m.session_id,
                since_ms: m.started_ms,
                event_ms: m.event_ms,
            })
            .collect()
    }

    /// The lead gate, for the hook route: a tool call of `sandbox`'s lead
    /// that would change the project is refused, with the reason to print
    /// (`sbxw_core::lead_gate` has the rules: an edit tool on a file of the
    /// workspace outside `.sbxw-artifacts/`, a git command that commits,
    /// merges, rebases, pushes, or deletes a branch or a worktree). `None`,
    /// the call passes: any other event or tool, a thread, a sandbox with
    /// no lead, and a session that is not known to be the lead's process
    /// (the event or the record does not say which): never a guess.
    pub fn lead_gate(&self, sandbox: &SandboxRef, event: &serde_json::Value) -> Option<String> {
        use sbxw_core::lead_gate;
        let ev = sbxw_core::agents::HookEvent::new(event);
        if ev.event() != "PreToolUse" || ev.thread().is_some() || ev.is_background() {
            return None;
        }
        let proc = ev.agent_proc()?;
        let lead = self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.proc.clone())?;
        if lead != proc {
            return None;
        }
        let input = &event["tool_input"];
        let what = if lead_gate::EDIT_TOOLS.contains(&ev.tool()) {
            let file = input["file_path"].as_str().or_else(|| input["notebook_path"].as_str())?;
            let workspace = self.store.workspace(sandbox)?;
            lead_gate::edits_project(file, ev.cwd(), workspace.to_str()?).then_some("edit the project's files")?
        } else if ev.tool() == "Bash" {
            lead_gate::git_refusal(input["command"].as_str()?)?
        } else {
            return None;
        };
        tracing::info!("lead: '{sandbox}': the lead's session tried to {what}: refused");
        Some(lead_gate::reason(what))
    }

    /// May `caller` act as `sandbox`'s lead? Only its lead's process. A lead
    /// whose process is not known yet takes the caller's, when the caller is
    /// the terminal's or the only main process. A caller that does not say
    /// its process (an older relay server) is taken only while one main
    /// process runs in the sandbox. `Err` is [`NOT_THE_LEAD`].
    pub(crate) fn lead_caller_check(&self, sandbox: &SandboxRef, caller: Caller<'_>) -> Result<(), String> {
        let mains = self.agents.lock().unwrap().main_procs(&sandbox.to_string());
        let lead = self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.proc.clone());
        let refuse = || {
            tracing::info!("plans: '{sandbox}': a main session that is not the lead's called a lead tool: refused");
            Err(NOT_THE_LEAD.to_string())
        };
        match caller.proc {
            None if mains.len() > 1 => refuse(),
            None => Ok(()),
            // A process the hooks never reported as a main session of this
            // sandbox (when they reported any).
            Some(c) if !mains.is_empty() && !mains.iter().any(|m| m.proc == c) => refuse(),
            Some(c) => match lead {
                Some(l) if l == c => Ok(()),
                Some(_) => refuse(),
                None if mains.len() <= 1 || self.terminal_proc(sandbox).as_deref() == Some(c) => {
                    self.lead_set_proc(sandbox, c);
                    Ok(())
                }
                None => refuse(),
            },
        }
    }

    /// `team_note` from `sandbox`'s main session (no thread): refused with
    /// [`NOTE_NOT_THE_LEAD`] when the sandbox has a lead and the caller is
    /// not its process. A sandbox with no lead is left to the team's rules.
    pub fn lead_note_check(&self, sandbox: &SandboxRef, caller: Caller<'_>) -> Result<(), String> {
        if !self.lead_recs.lock().unwrap().contains_key(sandbox) {
            return Ok(());
        }
        self.lead_caller_check(sandbox, caller).map_err(|_| NOTE_NOT_THE_LEAD.to_string())
    }

    /// The lead's process is known now, for a record that had none: its
    /// name is taken, and the other copies of its conversation are told.
    pub(crate) fn lead_set_proc(&self, sandbox: &SandboxRef, proc: &str) {
        let rec = {
            let mut recs = self.lead_recs.lock().unwrap();
            let Some(r) = recs.get_mut(sandbox).filter(|r| r.proc.is_none()) else { return };
            r.proc = Some(proc.to_string());
            r.name = self.proc_name(sandbox, proc).or(r.name.take());
            r.clone()
        };
        tracing::info!("plans: the lead of '{sandbox}' is agent process {proc}");
        self.save_lead(sandbox, Some(rec));
        self.lead_notice_withdraw(sandbox, proc);
        self.lead_copies_seen(sandbox);
        self.send(Event::Lead(sandbox.into()));
    }

    /// Take-over: the lead's conversation resumed in `sandbox`'s terminal,
    /// by the terminal's process `proc`, while its lead is another process. The
    /// lead moves to it, back to `activating` (it is given lead.md and the
    /// open plans, and confirms with `lead_ack`); the old process is told it
    /// no longer leads; the threads, who leads now. Nothing is ended. `true`
    /// when it moved.
    fn lead_take_over(&self, sandbox: &SandboxRef, session_id: &str, proc: &str, s: &Arc<crate::pty::PtySession>) -> bool {
        if self.terminal_proc(sandbox).as_deref() != Some(proc) {
            return false;
        }
        let now = now_ms();
        let name = self.proc_name(sandbox, proc);
        let old = {
            let mut leads = self.leads.lock().unwrap();
            let mut recs = self.lead_recs.lock().unwrap();
            let mut pending = self.lead_pending.lock().unwrap();
            let Some(rec) = recs.get_mut(sandbox) else { return false };
            let Some(old) = rec.proc.clone().filter(|l| l != proc) else { return false };
            // The lead's own conversation, resumed: a new conversation in the
            // terminal is not a leader (it never had the person's Team click).
            if rec.session_id.as_deref() != Some(session_id) {
                return false;
            }
            if matches!(pending.get(sandbox).map(|p| p.phase), Some(LeadPhase::Waiting)) {
                return false;
            }
            leads.insert(sandbox.clone(), Arc::as_ptr(s) as usize);
            rec.proc = Some(proc.to_string());
            rec.session_id = Some(session_id.to_string());
            rec.name = name.clone();
            rec.bound_ms = now;
            pending.insert(sandbox.clone(), Pending { phase: LeadPhase::Activating, since_ms: now, until_ms: u64::MAX, clock: AckClock::NextTurn, followed: true });
            old
        };
        tracing::info!("plans: the lead of '{sandbox}' moves from agent process {old} to {proc}, the one in sbxw's terminal");
        self.lead_moved(sandbox, &old, proc);
        self.send(Event::Lead(sandbox.into()));
        true
    }

    /// The lead of `sandbox` moved from process `old` to `new`: `old` is told
    /// once, the main inbox's waiting messages go to `new`, the threads are
    /// told who leads (now, or once its name is known).
    pub(crate) fn lead_moved(&self, sandbox: &SandboxRef, old: &str, new: &str) {
        self.lead_notice_withdraw(sandbox, new);
        self.lead_tell_old(sandbox, old);
        let n = self.inbox.lock().unwrap().readdress_main(&sandbox.to_string(), Some(old), new, OLD_KEY_PREFIX);
        if n > 0 {
            self.persist_inbox();
        }
        self.lead_threads_due.lock().unwrap().insert(sandbox.clone());
        let name = self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.name.clone());
        self.lead_name_seen(sandbox, name.as_deref());
    }

    /// Process `old` of `sandbox` is told, once, that it does not lead: the
    /// line is filed addressed to `old` in the same step, so no other
    /// process's hook (the lead's, which shares the conversation and its
    /// session id) is ever offered it. Never the lead's own process.
    fn lead_tell_old(&self, sandbox: &SandboxRef, old: &str) {
        if self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.proc.as_deref().map(str::to_string)).as_deref() == Some(old) {
            return;
        }
        if !self.lead_told.lock().unwrap().insert((sandbox.clone(), old.to_string())) {
            return;
        }
        let key = old_key(old);
        if let Err(e) = self.deliver_to_proc(sandbox, sbxw_core::inbox::Kind::Notice, "sbxw", messages::LEAD_MOVED_OLD, Some(&key), old) {
            tracing::warn!("plans: could not tell agent process {old} of '{sandbox}' it no longer leads: {e}");
        }
    }

    /// Process `proc` of `sandbox` leads now: a "you no longer lead" line
    /// still waiting for it is withdrawn, and it may be told again if it
    /// ever stops leading.
    fn lead_notice_withdraw(&self, sandbox: &SandboxRef, proc: &str) {
        self.lead_told.lock().unwrap().remove(&(sandbox.clone(), proc.to_string()));
        let (sb, key) = (sandbox.to_string(), old_key(proc));
        let n = self.inbox.lock().unwrap().remove_where(|m| m.sandbox == sb && m.key.as_deref() == Some(key.as_str()));
        if n > 0 {
            tracing::info!("plans: agent process {proc} of '{sandbox}' leads now: the line telling it it does not is withdrawn");
            self.persist_inbox();
        }
    }

    /// The "you no longer lead" lines of `sandbox` whose process the hooks
    /// no longer report (ended with End session, exited, or not heard of
    /// since a daemon restart), or that leads now, are dropped: never
    /// handed to another process. A process heard of again after a restart
    /// is told again by [`Self::lead_copies_seen`].
    pub(crate) fn lead_notices_sweep(&self, sandbox: &SandboxRef) {
        let sb = sandbox.to_string();
        let lead = self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.proc.clone());
        let live: Vec<String> = self.agents.lock().unwrap().main_procs(&sb).into_iter().map(|m| m.proc).collect();
        let gone: Vec<(String, String)> = {
            let mut inbox = self.inbox.lock().unwrap();
            let gone: Vec<(String, String)> = inbox
                .all()
                .iter()
                .filter(|m| m.sandbox == sb && m.to == sbxw_core::inbox::To::Main)
                .filter_map(|m| Some((m, m.key.as_deref()?.strip_prefix(OLD_KEY_PREFIX)?)))
                .filter(|(m, p)| m.proc.as_deref() != Some(*p) || lead.as_deref() == Some(*p) || !live.iter().any(|l| l == p))
                .map(|(m, p)| (m.id.clone(), p.to_string()))
                .collect();
            inbox.remove_where(|m| gone.iter().any(|(id, _)| *id == m.id));
            gone
        };
        if gone.is_empty() {
            return;
        }
        let mut told = self.lead_told.lock().unwrap();
        for (_, p) in &gone {
            told.remove(&(sandbox.clone(), p.clone()));
            tracing::info!("plans: agent process {p} of '{sandbox}' is gone or leads: its \"no longer lead\" line is dropped");
        }
        drop(told);
        self.persist_inbox();
    }

    /// Every main process of `sandbox` that is not its lead's and runs its
    /// lead's conversation (a copy left with no terminal) is told, once,
    /// that it does not lead. After any hook event of the sandbox.
    ///
    /// Never the process of sbxw's terminal: that one is not a copy left
    /// with no terminal but the one that takes the lead over, and its hook
    /// event is filed (and reaches here) before its `SessionStart` answer
    /// moves the lead to it. Told then, it was offered the line in the very
    /// answer that made it lead.
    pub(crate) fn lead_copies_seen(&self, sandbox: &SandboxRef) {
        self.lead_notices_sweep(sandbox);
        let Some((Some(lead), sid)) = self.lead_recs.lock().unwrap().get(sandbox).map(|r| (r.proc.clone(), r.session_id.clone())) else { return };
        let terminal = self.terminal_proc(sandbox);
        let copies: Vec<String> = self
            .agents
            .lock()
            .unwrap()
            .main_procs(&sandbox.to_string())
            .into_iter()
            .filter(|m| m.proc != lead && sid.as_deref() == Some(m.session_id.as_str()) && terminal.as_deref() != Some(m.proc.as_str()))
            .map(|m| m.proc)
            .collect();
        let mut changed = false;
        for c in copies {
            if !self.lead_told.lock().unwrap().contains(&(sandbox.clone(), c.clone())) {
                tracing::info!("plans: '{sandbox}' runs a copy of its lead's conversation in agent process {c}, with no terminal: it is told it does not lead");
                self.lead_tell_old(sandbox, &c);
                changed = true;
            }
        }
        if changed {
            self.send(Event::Lead(sandbox.into()));
        }
    }

    /// The lead of `sandbox` goes by `name` (its relay server or its hook
    /// said so): the record keeps it, the open plans name it, and their
    /// threads are told when it changed, or when the lead moved since they
    /// were last told.
    pub(crate) fn lead_name_seen(&self, sandbox: &SandboxRef, name: Option<&str>) {
        let Some(name) = sbxw_core::plans::lead_address(name) else { return };
        let rec = {
            let mut recs = self.lead_recs.lock().unwrap();
            let Some(r) = recs.get_mut(sandbox) else { return };
            let changed = r.name.as_deref() != Some(name.as_str());
            r.name = Some(name.clone());
            changed.then(|| r.clone())
        };
        if let Some(rec) = rec {
            self.save_lead(sandbox, Some(rec));
        }
        let changed = self.plans.lock().unwrap().set_lead_name(&sandbox.to_string(), &name, now_ms());
        let due = self.lead_threads_due.lock().unwrap().remove(sandbox);
        let mut plans: Vec<sbxw_core::plans::Plan> = Vec::new();
        for p in changed {
            plans.push(self.plan_changed(p));
        }
        if due {
            let me = sandbox.to_string();
            for p in self.plans.lock().unwrap().of(&me) {
                if !plans.iter().any(|q| q.id == p.id) && !p.closed && p.state == sbxw_core::plans::PlanState::Approved {
                    plans.push(p);
                }
            }
        }
        let Some(line) = messages::lead_moved_thread(&name) else { return };
        for p in plans.iter().filter(|p| p.state == sbxw_core::plans::PlanState::Approved) {
            for t in &p.threads {
                let Ok(thread) = sbxw_core::ThreadName::parse(&t.name) else { continue };
                self.deliver_or_log(sandbox, &SessionKind::Thread(thread), sbxw_core::inbox::Kind::Notice, "sbxw", &line, Some("lead-moved"));
            }
            if !p.threads.is_empty() {
                tracing::info!("plans: the threads of {} are told their lead is now '{name}'", p.id);
            }
        }
    }

    /// A hook event of `sandbox`'s agent process `proc` (a main session's):
    /// the lead's name as its hook reports it, and old copies told.
    pub(crate) fn lead_hook_seen(&self, sandbox: &SandboxRef, proc: Option<&str>, name: Option<&str>) {
        if !self.lead_recs.lock().unwrap().contains_key(sandbox) {
            return;
        }
        let lead = self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.proc.clone());
        if let (Some(p), Some(l)) = (proc, lead.as_deref()) {
            if p == l {
                self.lead_name_seen(sandbox, name);
            }
        }
        self.lead_copies_seen(sandbox);
    }
}

/// What `End session` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// The process took TERM and is gone.
    Ended,
    /// TERM was sent, and it still ran 5 s later. Nothing more was sent.
    StillRunning,
}

impl App {
    /// The person's `End session` on agent process `proc` of `sandbox`: only
    /// a main session that is neither the terminal's nor the lead's (an old
    /// copy with no terminal), never a thread's. In the sandbox, the pid's
    /// start time is read again and must be the one the hooks reported (a
    /// reused pid is never signalled); then TERM, and a bounded wait. UI
    /// router only: a sandbox's token never reaches it.
    pub async fn end_session(&self, sandbox: &SandboxRef, proc: &str) -> Result<Ended, String> {
        if !valid_proc(proc) {
            return Err("not an agent process".into());
        }
        let sb = sandbox.to_string();
        if self.agents.lock().unwrap().proc_thread(&sb, proc).is_some() {
            return Err("this is a thread's session: close the thread instead".into());
        }
        if !self.agents.lock().unwrap().main_procs(&sb).iter().any(|m| m.proc == proc) {
            return Err("sbxw knows no such session of this sandbox's main checkout".into());
        }
        if self.terminal_proc(sandbox).as_deref() == Some(proc) {
            return Err("this is the session in sbxw's terminal: it is not ended from here".into());
        }
        if self.lead_recs.lock().unwrap().get(sandbox).and_then(|r| r.proc.as_deref().map(str::to_string)).as_deref() == Some(proc) {
            return Err("this session leads the sandbox: end lead mode first".into());
        }
        let (pid, start) = proc.split_once(':').ok_or("not an agent process")?;
        let args = sbxw_sbx::end_proc_args(pid, start).ok_or("not an agent process")?;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.sbx_of(sandbox).await?.exec(&sandbox.name, &args, None).await.map_err(|e| format!("{e:#}"))?;
        let ended = match out.code {
            Some(0) => Ended::Ended,
            Some(4) => Ended::StillRunning,
            Some(3) => {
                // Gone, or the pid is another process now: either way not
                // the one the person saw.
                self.agents.lock().unwrap().forget_proc(&sb, proc);
                self.send(Event::Lead(sandbox.into()));
                return Err("that session is no longer running (its process is gone or is another one now): nothing was ended".into());
            }
            _ => return Err("the sandbox could not signal that session".into()),
        };
        tracing::info!("plans: the person ended agent process {proc} of '{sandbox}': {ended:?}");
        if ended == Ended::Ended {
            self.agents.lock().unwrap().forget_proc(&sb, proc);
        }
        self.send(Event::Lead(sandbox.into()));
        Ok(ended)
    }
}

/// The inbox key of the line that tells process `proc` it does not lead.
fn old_key(proc: &str) -> String {
    format!("{OLD_KEY_PREFIX}{proc}")
}

/// What every such key starts with.
const OLD_KEY_PREFIX: &str = "lead-moved:";

#[cfg(test)]
#[path = "lead_tests.rs"]
mod tests;
