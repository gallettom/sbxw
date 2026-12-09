//! Tickets on the host's disk (the person's data), per sandbox:
//! `state/tickets/<sandbox>/tickets.json` and its files under
//! `state/tickets/<sandbox>/files/`, each under a name generated here. The
//! rules and the board are in `sbxw_core::tickets`; this file keeps the
//! books, follows the plans, serves the board and hands a ticket to an agent.
//!
//! * A path is only ever built from a parsed sandbox name and a checked,
//!   generated file name the book lists ([`tickets::valid_file`]). Nothing a
//!   person or an agent sends is joined to a directory.
//! * Writes are atomic (a private temporary file and a rename), the folders
//!   0700, the files 0600.
//! * The log gets numbers, counts and sizes, never a title, a description
//!   or a file name.
//! * An agent reaches only its own sandbox's tickets (the token's sandbox,
//!   never a body field) and only reads them. Nothing here writes a ticket
//!   for an agent.
//! * The column of a card is decided in one place, `tickets::column_of`,
//!   from the plans as they are and, for a plan already pruned, from what the
//!   ticket recorded last.

use crate::app::{now_ms, App};
use crate::bus::Event;
use sbxw_core::plans::Plan;
use sbxw_core::team;
use sbxw_core::tickets::{self, Book, Column, Draft, Move, Ticket, TicketFile};
use sbxw_core::SandboxRef;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;

/// The books, each read from disk the first time its sandbox is asked for.
#[derive(Default)]
pub struct Store {
    listed: bool,
    books: HashMap<String, Book>,
}

/// What the `tickets` event says: which sandbox's board changed.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct TicketsNudge {
    pub sandbox: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    /// `created`, `edited`, `file`, `moved`, `deleted`, `followed`, `sent`,
    /// `planned`, `unplanned`, `source` (a tracker source changed), `synced`.
    pub what: &'static str,
}

/// How "Send to the lead" went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Sent {
    /// Typed now.
    Typed,
    /// Held: the lead waits on a question; typed once it is idle or at work.
    Held,
}

impl App {
    pub(crate) fn tickets_root(&self) -> PathBuf {
        self.store.paths.state().join("tickets")
    }

    /// A parsed sandbox's folder (its text form: `web`, `host~web`).
    pub(crate) fn tickets_dir(&self, sb: &str) -> Option<PathBuf> {
        let r = SandboxRef::parse(sb).ok()?;
        let name = r.to_string();
        (name == sb && !name.contains(['/', '\\']) && !name.starts_with('.')).then(|| self.tickets_root().join(name))
    }

    fn tickets_load(&self, sb: &str) -> Book {
        let Some(dir) = self.tickets_dir(sb) else { return Book::new(sb) };
        match std::fs::read_to_string(dir.join("tickets.json")) {
            Ok(t) => match serde_json::from_str::<Book>(&t) {
                Ok(mut b) if b.sandbox == sb => {
                    b.version = tickets::VERSION;
                    b.next = b.next.max(b.tickets.iter().map(|t| t.n).max().unwrap_or(0) + 1);
                    b
                }
                Ok(_) => {
                    tracing::warn!("tickets of {sb}: the book names another sandbox; started empty");
                    Book::new(sb)
                }
                Err(e) => {
                    // Where it broke only: serde's words can quote a title.
                    tracing::warn!("tickets of {sb}: unreadable at line {} column {}; set aside, started empty", e.line(), e.column());
                    let _ = std::fs::rename(dir.join("tickets.json"), dir.join(format!("tickets.unreadable-{}.json", now_ms())));
                    Book::new(sb)
                }
            },
            Err(_) => Book::new(sb),
        }
    }

    /// Runs `f` on the sandboxes' books (loaded on first use, following the
    /// plans kept then, so a change while the daemon was down is caught up).
    pub(crate) fn tickets_with<R>(&self, sb: &str, f: impl FnOnce(&mut Book) -> R) -> R {
        let fresh = !self.tickets.lock().unwrap().books.contains_key(sb);
        if fresh {
            let mut b = self.tickets_load(sb);
            let plans = self.plans.lock().unwrap().of(sb);
            let now = now_ms();
            let mut changed = false;
            let busy = |l: &tickets::Link| tickets::busy_in(&plans, l);
            for p in &plans {
                changed |= b.follow(p, now, &busy);
                changed |= b.record_threads(p, now);
            }
            if changed {
                let _ = self.tickets_save(&b);
            }
            self.tickets.lock().unwrap().books.entry(sb.to_string()).or_insert(b);
        }
        let mut g = self.tickets.lock().unwrap();
        f(g.books.get_mut(sb).expect("loaded above"))
    }

    /// Every sandbox that has a book on disk or in memory.
    pub(crate) fn tickets_sandboxes(&self) -> Vec<String> {
        let listed = self.tickets.lock().unwrap().listed;
        if !listed {
            let names: Vec<String> = std::fs::read_dir(self.tickets_root())
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| self.tickets_dir(n).is_some())
                .collect();
            for n in names {
                self.tickets_with(&n, |_| ());
            }
            self.tickets.lock().unwrap().listed = true;
        }
        let mut v: Vec<String> = self.tickets.lock().unwrap().books.keys().cloned().collect();
        v.sort();
        v
    }

    pub(crate) fn tickets_save(&self, b: &Book) -> Result<(), String> {
        let dir = self.tickets_dir(&b.sandbox).ok_or("bad sandbox name")?;
        let body = serde_json::to_vec_pretty(b).map_err(|e| e.to_string())?;
        crate::store::write_atomic(&dir.join("tickets.json"), &body).map_err(|e| format!("could not save the tickets: {e:#}"))
    }

    pub(crate) fn tickets_changed(&self, sb: &str, n: Option<u32>, what: &'static str) {
        self.send(Event::Tickets(TicketsNudge { sandbox: sb.to_string(), n, what }));
    }

    /// Changes `sb`'s book with `f` and saves it; `Err` leaves it as it was.
    pub(crate) fn tickets_update<R>(&self, sb: &str, n: Option<u32>, what: &'static str, f: impl FnOnce(&mut Book) -> Result<R, String>) -> Result<R, String> {
        let r = self.tickets_with(sb, |b| {
            let mut next = b.clone();
            let r = f(&mut next)?;
            self.tickets_save(&next)?;
            *b = next;
            Ok::<_, String>(r)
        })?;
        self.tickets_changed(sb, n, what);
        Ok(r)
    }

    pub(crate) fn plans_of(&self, sb: Option<&str>) -> Vec<Plan> {
        let mut out = {
            let p = self.plans.lock().unwrap();
            match sb {
                Some(s) => p.of(s),
                None => p.list(),
            }
        };
        // What git showed of done threads (see `plans_ext_refresh`).
        let ext = self.plan_ext.lock().unwrap();
        for p in &mut out {
            if let Some((_, e)) = ext.get(&p.id) {
                p.ext = e.clone();
            }
        }
        out
    }

    /// How many tickets of `sb` sit in Planned now (a count, for the phone).
    pub(crate) fn tickets_planned_count(&self, sb: &str) -> usize {
        let plans = self.plans_of(Some(sb));
        let by: HashMap<&str, &Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        self.tickets_with(sb, |b| b.tickets.iter().filter(|t| tickets::ticket_column(t, &by).0 == Column::Planned).count())
    }

    /// The column a ticket is in now.
    pub(crate) fn ticket_column(&self, sb: &str, t: &Ticket) -> Column {
        let plans = self.plans_of(Some(sb));
        let by: HashMap<&str, &Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        tickets::ticket_column(t, &by).0
    }

    // ── The board ────────────────────────────────────────────────────────

    /// The board of one sandbox, or of every sandbox (`None`).
    pub fn tickets_board(&self, sb: Option<&SandboxRef>, older: bool) -> tickets::Board {
        let names: Vec<String> = match sb {
            Some(s) => vec![s.to_string()],
            None => {
                let mut v = self.tickets_sandboxes();
                for p in self.plans_of(None) {
                    if !v.contains(&p.sandbox) {
                        v.push(p.sandbox.clone());
                    }
                }
                v
            }
        };
        let books: Vec<Book> = names.iter().map(|n| self.tickets_with(n, |b| b.clone())).collect();
        let plans: Vec<Plan> = self.plans_of(None).into_iter().filter(|p| names.contains(&p.sandbox)).collect();
        let refs: Vec<&Book> = books.iter().collect();
        tickets::board(&sb.map_or("all".to_string(), |s| s.to_string()), &refs, &plans, now_ms(), older)
    }

    pub fn ticket_view(&self, sb: &SandboxRef, n: u32) -> Option<Value> {
        let s = sb.to_string();
        let t = self.tickets_with(&s, |b| b.get(n).cloned())?;
        let plans = self.plans_of(Some(&s));
        let log = t.link.as_ref().map(|l| self.plans.lock().unwrap().log_of(&l.plan));
        Some(tickets::ticket_view(&s, &t, &plans, log.as_ref(), now_ms()))
    }

    // ── The person's acts ────────────────────────────────────────────────

    pub fn ticket_create(&self, sb: &SandboxRef, d: Draft) -> Result<Value, String> {
        let s = sb.to_string();
        let n = self.tickets_update(&s, None, "created", |b| b.create(d, now_ms()).map(|t| t.n))?;
        tracing::info!("tickets: {} created in {s}", tickets::num(n));
        self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into())
    }

    /// Title, description, priority; `validated` on a merged ticket.
    pub fn ticket_edit(&self, sb: &SandboxRef, n: u32, d: Draft, validated: Option<bool>) -> Result<Value, String> {
        let s = sb.to_string();
        let column = self.tickets_with(&s, |b| b.get(n).cloned()).map(|t| self.ticket_column(&s, &t)).ok_or_else(|| format!("no ticket {}", tickets::num(n)))?;
        let source = self.tickets_with(&s, |b| b.get(n).map(|t| t.source));
        let texts = d.title.is_some() || d.description.is_some() || d.priority.is_some();
        if texts && source == Some(tickets::Source::Thread) {
            return Err("a card recorded from a thread is not edited: only its validation changes".into());
        }
        let imported = self.tickets_with(&s, |b| b.get(n).is_some_and(|t| t.origin.is_some()));
        if imported && (d.title.is_some() || d.description.is_some()) {
            return Err("an imported ticket follows its issue: edit it in the tracker".into());
        }
        self.tickets_update(&s, Some(n), "edited", |b| {
            if texts {
                b.edit(n, d, now_ms())?;
            }
            if let Some(v) = validated {
                b.validate(n, v, column, now_ms())?;
            }
            Ok(())
        })?;
        tracing::info!("tickets: {} edited in {s}", tickets::num(n));
        self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into())
    }

    /// The person attaches a file (bytes the app read from a file they handed in).
    pub fn ticket_attach(&self, sb: &SandboxRef, n: u32, name: &str, bytes: &[u8]) -> Result<Value, String> {
        if self.tickets_with(&sb.to_string(), |b| b.get(n).is_some_and(|t| t.origin.is_some())) {
            return Err("an imported ticket follows its issue: attach the file there".into());
        }
        self.ticket_attach_checked(sb, n, name, bytes)
    }

    /// [`App::ticket_attach`]'s checks and storage, for the person's file
    /// and for an issue's attachment the sync fetched.
    pub(crate) fn ticket_attach_checked(&self, sb: &SandboxRef, n: u32, name: &str, bytes: &[u8]) -> Result<Value, String> {
        let s = sb.to_string();
        let kind = tickets::sniff(bytes)?;
        let size = bytes.len() as u64;
        self.tickets_with(&s, |b| b.room(n, size))?;
        let file = tickets::new_file(kind);
        let dir = self.tickets_dir(&s).ok_or("bad sandbox name")?.join("files");
        crate::store::write_atomic(&dir.join(&file), bytes).map_err(|e| format!("could not store the file: {e:#}"))?;
        let f = TicketFile { id: tickets::new_file_id(), file: file.clone(), name: tickets::shown_name(name), bytes: size, kind, added_ms: now_ms() };
        match self.tickets_update(&s, Some(n), "file", |b| b.add_file(n, f, now_ms()).map(|_| ())) {
            Ok(()) => {
                tracing::info!("tickets: a file attached to {} in {s} ({} KB, {:?})", tickets::num(n), size / 1024, kind);
                self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into())
            }
            Err(e) => {
                let _ = std::fs::remove_file(dir.join(&file));
                Err(e)
            }
        }
    }

    /// A file's bytes, type and shown name, by an id the book lists.
    pub fn ticket_file(&self, sb: &SandboxRef, n: u32, id: &str) -> Result<(Vec<u8>, &'static str, String), String> {
        let s = sb.to_string();
        if !tickets::valid_file_id(id) {
            return Err("no such file".into());
        }
        let f = self.tickets_with(&s, |b| b.get(n).and_then(|t| t.file(id)).cloned()).ok_or("no such file")?;
        if !tickets::valid_file(&f.file) {
            return Err("no such file".into());
        }
        let path = self.tickets_dir(&s).ok_or("no such file")?.join("files").join(&f.file);
        let bytes = std::fs::read(path).map_err(|_| "the file is missing on disk".to_string())?;
        Ok((bytes, f.kind.mime(), f.name))
    }

    pub fn ticket_remove_file(&self, sb: &SandboxRef, n: u32, id: &str) -> Result<Value, String> {
        let s = sb.to_string();
        if self.tickets_with(&s, |b| b.get(n).is_some_and(|t| t.origin.is_some())) {
            return Err("an imported ticket follows its issue: remove the file there".into());
        }
        let file = self.tickets_update(&s, Some(n), "file", |b| b.remove_file(n, id, now_ms()))?;
        if tickets::valid_file(&file) {
            if let Some(d) = self.tickets_dir(&s) {
                let _ = std::fs::remove_file(d.join("files").join(&file));
            }
        }
        tracing::info!("tickets: a file removed from {} in {s}", tickets::num(n));
        self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into())
    }

    pub fn ticket_move(&self, sb: &SandboxRef, n: u32, m: Move) -> Result<(), String> {
        let s = sb.to_string();
        let plans = self.plans_of(Some(&s));
        let by: HashMap<&str, &Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        let live = |t: &Ticket| tickets::ticket_column(t, &by).0;
        self.tickets_update(&s, Some(n), "moved", |b| b.move_ticket(n, m, &live))
    }

    /// The person moves a Backlog ticket to Planned: from then agents see
    /// it and a plan may take it. Only the UI's route calls this.
    pub fn ticket_plan(&self, sb: &SandboxRef, n: u32) -> Result<Value, String> {
        let s = sb.to_string();
        self.tickets_update(&s, Some(n), "planned", |b| b.plan(n, now_ms()).map(|_| ()))?;
        tracing::info!("tickets: {} moved from Backlog to Planned in {s}", tickets::num(n));
        self.tracker_column_check(&s);
        self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into())
    }

    /// The person moves an imported Planned ticket back to Backlog (no link,
    /// no thread, not proposed: `tickets::unplan_refusal`): from then no
    /// agent sees it and no plan takes it. Only the UI's route calls this.
    /// The tracker is checked as for a plan; Backlog has no state label, so
    /// nothing new is written and the issue keeps its last label and comment.
    pub fn ticket_unplan(&self, sb: &SandboxRef, n: u32) -> Result<Value, String> {
        let s = sb.to_string();
        let plans = self.plans_of(Some(&s));
        let by: HashMap<&str, &Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        self.tickets_update(&s, Some(n), "unplanned", |b| b.unplan(n, &by, now_ms()).map(|_| ()))?;
        tracing::info!("tickets: {} moved from Planned back to Backlog in {s}", tickets::num(n));
        self.tracker_column_check(&s);
        self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into())
    }

    /// Removes files of tickets that left the book.
    pub(crate) fn tickets_remove_files(&self, sb: &str, gone: &[Ticket]) {
        if let Some(d) = self.tickets_dir(sb) {
            for f in gone.iter().flat_map(|t| &t.files).filter(|f| tickets::valid_file(&f.file)) {
                let _ = std::fs::remove_file(d.join("files").join(&f.file));
            }
        }
    }

    /// Deletes a ticket and its files; returns how many files and their size.
    /// Refused while its thread is at work.
    pub fn ticket_delete(&self, sb: &SandboxRef, n: u32) -> Result<(usize, u64), String> {
        let s = sb.to_string();
        let plans = self.plans_of(Some(&s));
        let by: HashMap<&str, &Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        let t = self.tickets_with(&s, |b| b.get(n).cloned()).ok_or_else(|| format!("no ticket {}", tickets::num(n)))?;
        let (col, marks, _) = tickets::ticket_column(&t, &by);
        let working = t.link.is_some() && matches!(col, Column::Progress | Column::Test | Column::Ready) && !marks.contains(&tickets::Mark::TeamEnded);
        if working {
            return Err("its thread is at work: delete it once merged, or once its plan is refused".into());
        }
        let gone = self.tickets_update(&s, Some(n), "deleted", |b| b.delete(n))?;
        if let Some(d) = self.tickets_dir(&s) {
            for f in gone.files.iter().filter(|f| tickets::valid_file(&f.file)) {
                let _ = std::fs::remove_file(d.join("files").join(&f.file));
            }
        }
        tracing::info!("tickets: {} deleted in {s} ({} files, {} KB)", tickets::num(n), gone.files.len(), gone.bytes() / 1024);
        Ok((gone.files.len(), gone.bytes()))
    }

    /// "Send to the lead": ONE fixed line, written here from the number
    /// alone, into the sandbox's main session, under a team note's delivery
    /// rule (typed when idle or working, held while it waits on a question
    /// or a prompt, refused when no session is open). The ticket's words
    /// are never typed. The app asks the person first (its Confirm).
    pub fn ticket_send(self: &Arc<Self>, sb: &SandboxRef, n: u32) -> Result<Sent, String> {
        let s = sb.to_string();
        let t = self.tickets_with(&s, |b| b.get(n).cloned()).ok_or_else(|| format!("no ticket {}", tickets::num(n)))?;
        if t.source != tickets::Source::Person {
            return Err("a card recorded from a thread is not sent".into());
        }
        if t.link.is_some() {
            return Err("already in a plan".into());
        }
        let line = tickets::send_line(n);
        let who = vec![team::LEAD.to_string()];
        let d = self.note_targets(sb, &who, |k| self.sessions.is_live(k)).into_iter().next().map(|(_, d)| d).unwrap_or(team::Delivery::Drop);
        let sent = match d {
            team::Delivery::Drop => return Err(format!("no session of {s}'s agent is open: open its terminal first")),
            // Through the lead's inbox (svc::inbox): printed by its hook at
            // its next tool call or prompt, never typed into a busy terminal.
            d => {
                self.deliver(sb, &sbxw_core::session::SessionKind::Agent, sbxw_core::inbox::Kind::Notice, "sbxw tickets", &line, Some(&format!("ticket:{n}")))?;
                if d == team::Delivery::Type { Sent::Typed } else { Sent::Held }
            }
        };
        let _ = self.tickets_update(&s, Some(n), "sent", |b| {
            if let Some(t) = b.tickets.iter_mut().find(|t| t.n == n) {
                t.history.push(tickets::Step { at: now_ms(), kind: "sent".into(), text: "Sent to the lead".into() });
            }
            Ok(())
        });
        tracing::info!("tickets: {} sent to the lead of {s} ({sent:?})", tickets::num(n));
        Ok(sent)
    }

    // ── Questions and summaries on a ticket's issue ──────────────────────

    /// Whether the person may publish on ticket `t`'s issue, and why not:
    /// its sandbox's source is on, on the issue's repository, with "Agents
    /// may ask questions on the issue" ticked.
    pub(crate) fn ticket_issue_offer(&self, sb: &str, t: &Ticket) -> (bool, Option<String>) {
        let Some(o) = &t.origin else { return (false, Some("This ticket has no tracker issue: answer the questions here.".into())) };
        let src = self.tracker_with(sb, |x| x.source.clone());
        match src {
            Some(s) if s.tracker == o.tracker && o.key.starts_with(&format!("{}#", s.repo)) => {
                if s.ask_on_issue {
                    (true, None)
                } else {
                    (false, Some(format!("\"Agents may ask questions on the issue\" is off in this sandbox's {} source: tick it in the Kanban's source dialog to publish on {}.", o.tracker.title(), o.key)))
                }
            }
            _ => (false, Some(format!("Ticket sync with {} is off for this sandbox: its issue {} cannot be written.", o.tracker.title(), o.key))),
        }
    }

    /// The ticket a round of questions names (`ask_user_questions`'s
    /// `ticket`), checked: asked by the sandbox's lead (not a thread), about
    /// one of its Planned tickets no thread works on. `Err`: why it is
    /// ignored, for the asker.
    pub(crate) fn ticket_ask(&self, me: &SandboxRef, thread: Option<&sbxw_core::ThreadName>, raw: &str, questions: &[(String, String)]) -> Result<sbxw_core::relay::TicketAsk, String> {
        let s = me.to_string();
        let n = tickets::parse_num(raw).ok_or_else(|| format!("\"{}\" is not a ticket number (T-14)", tickets::clip(&tickets::clean(raw, 40, false), 20)))?;
        let id = tickets::num(n);
        if let Some(t) = thread {
            return Err(format!("only the lead asks about a ticket, and this round comes from thread {t}"));
        }
        let t = self.tickets_with(&s, |b| b.get(n).cloned()).filter(|t| t.source == tickets::Source::Person && !t.in_backlog()).ok_or_else(|| format!("this sandbox has no ticket {id}"))?;
        if t.link.is_some() || self.ticket_column(&s, &t) != Column::Planned {
            return Err(format!("{id} is not a Planned ticket no thread works on: a ticket is asked about only before its plan"));
        }
        let (offered, why_not) = self.ticket_issue_offer(&s, &t);
        let o = t.origin.as_ref();
        Ok(sbxw_core::relay::TicketAsk {
            sandbox: s.clone(),
            n,
            num: id,
            key: o.map(|o| o.key.clone()).unwrap_or_default(),
            url: o.map(|o| o.url.clone()).unwrap_or_default(),
            offered,
            why_not,
            draft: sbxw_core::relay::ticket_draft(questions),
            head: sbxw_core::tracker::question_head(&s),
            published: false,
        })
    }

    /// A text the person publishes on an issue, masked for personal data
    /// here (a masking that fails sends nothing) under its fixed first line.
    pub(crate) fn issue_text(&self, head: &str, text: &str) -> Result<String, String> {
        let masked = self.anonymise(text).map_err(|e| format!("the personal-data masking failed, so nothing was sent: {e}"))?;
        sbxw_core::tracker::published(head, &masked.text)
    }

    /// The person answers the summary offer of merged ticket `n`: publish
    /// `text` (masked, under the fixed first line) on its issue, or `None`:
    /// "Not now", remembered. Only the UI's route calls this.
    pub fn ticket_summary(&self, sb: &SandboxRef, n: u32, text: Option<&str>) -> Result<Value, String> {
        let s = sb.to_string();
        let t = self.tickets_with(&s, |b| b.get(n).cloned()).ok_or_else(|| format!("no ticket {}", tickets::num(n)))?;
        let waiting = t.origin.as_ref().and_then(|o| o.summary.as_ref()).is_some_and(|x| x.state == tickets::OfferState::Offered);
        if !waiting {
            return Err(format!("{} has no summary offer waiting", tickets::num(n)));
        }
        let Some(text) = text else {
            self.tickets_update(&s, Some(n), "edited", |b| b.settle_summary(n, false, now_ms()).map(|_| ()))?;
            tracing::info!("tickets: no summary for {} in {s} (Not now)", tickets::num(n));
            return self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into());
        };
        if self.ticket_column(&s, &t) != Column::Merged {
            return Err(format!("{} is not merged", tickets::num(n)));
        }
        let (offered, why) = self.ticket_issue_offer(&s, &t);
        if !offered {
            return Err(why.unwrap_or_default());
        }
        let body = self.issue_text(sbxw_core::tracker::SUMMARY_HEAD, text)?;
        let key = t.origin.as_ref().map(|o| o.key.clone()).unwrap_or_default();
        let before = t.clone();
        self.tickets_update(&s, Some(n), "edited", |b| b.settle_summary(n, true, now_ms()).map(|_| ()))?;
        if let Err(e) = self.tracker_queue_post(&s, n, &key, sbxw_core::tracker::WriteKind::Summary, "", &body) {
            self.ticket_restore(&s, before);
            return Err(e);
        }
        tracing::info!("tickets: a summary of {} in {s} queued for its issue", tickets::num(n));
        self.ticket_view(sb, n).ok_or_else(|| "the ticket went".into())
    }

    /// Puts ticket `t` back as it was (a step that followed failed).
    pub(crate) fn ticket_restore(&self, sb: &str, t: Ticket) {
        let n = t.n;
        let r = self.tickets_update(sb, Some(n), "edited", |b| {
            if let Some(x) = b.tickets.iter_mut().find(|x| x.n == n) {
                *x = t;
            }
            Ok(())
        });
        if let Err(e) = r {
            tracing::warn!("tickets of {sb}: {} could not be put back: {e}", tickets::num(n));
        }
    }

    // ── The plans ────────────────────────────────────────────────────────

    /// Follows every plan change: links, columns, refusals, merged threads.
    pub fn start_tickets_listener(self: &Arc<Self>) {
        let app = self.clone();
        let mut rx = self.bus.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(Event::Plan(p)) => app.tickets_follow(&p),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    pub(crate) fn tickets_follow(&self, p: &Plan) {
        let fresh = !self.tickets.lock().unwrap().books.contains_key(&p.sandbox);
        let has_file = self.tickets_dir(&p.sandbox).is_some_and(|d| d.join("tickets.json").exists());
        let names_ticket = p.threads.iter().any(|t| t.ticket.is_some());
        let merged = p.merge.as_ref().is_some_and(|m| m.results.iter().any(|r| r.ok) || m.state == sbxw_core::plans::MergeState::Merged);
        if fresh && !has_file && !names_ticket && !merged {
            // Nothing to follow: no book is made for a sandbox that has none.
            self.tickets_changed(&p.sandbox, None, "followed");
            return;
        }
        let now = now_ms();
        let plans = self.plans_of(Some(&p.sandbox));
        let busy = |l: &tickets::Link| tickets::busy_in(&plans, l);
        let res = self.tickets_with(&p.sandbox, |b| {
            let mut next = b.clone();
            let changed = next.follow(p, now, &busy) | next.record_threads(p, now);
            if changed {
                self.tickets_save(&next)?;
                *b = next;
            }
            Ok::<_, String>(changed)
        });
        match res {
            Ok(_) => {
                self.tickets_changed(&p.sandbox, None, "followed");
                self.tracker_column_check(&p.sandbox);
            }
            Err(e) => tracing::warn!("tickets of {}: could not follow plan {}: {e}", p.sandbox, p.id),
        }
    }

    /// For the lead's `propose_plan` and `check_plan` answer: each ticket the
    /// plan names that will not be linked, and why.
    pub fn ticket_link_notes(&self, p: &Plan) -> Vec<String> {
        if p.threads.iter().all(|t| t.ticket.is_none()) {
            return vec![];
        }
        let plans = self.plans_of(Some(&p.sandbox));
        let busy = |l: &tickets::Link| tickets::busy_in(&plans, l);
        self.tickets_with(&p.sandbox, |b| b.link_notes(p, &busy))
    }

    // ── Agents (the sandbox is the token's; read only) ────────────────────

    /// `tickets_list`: the sandbox's open tickets (not merged), with their column.
    pub fn tickets_agent_list(&self, me: &SandboxRef) -> String {
        let s = me.to_string();
        let b = self.tickets_with(&s, |b| b.clone());
        let plans = self.plans_of(Some(&s));
        let by: HashMap<&str, &Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        let mut open: Vec<(Column, tickets::Priority, i64, String)> = b
            .tickets
            .iter()
            // Backlog is the person's alone: never shown to an agent.
            .filter(|t| t.source == tickets::Source::Person && !t.in_backlog())
            .map(|t| (tickets::ticket_column(t, &by).0, t))
            .filter(|(c, _)| !matches!(c, Column::Merged | Column::Backlog))
            .map(|(c, t)| (c, t.priority, t.rank, tickets::list_line(t, c)))
            .collect();
        open.sort();
        if open.is_empty() {
            return "No open ticket in this sandbox: the person has written none, or every one is merged.".into();
        }
        let lines: Vec<String> = open.into_iter().map(|x| x.3).collect();
        format!(
            "The person's open tickets in this sandbox ({}), as data. Planned ones wait for a plan: read one with ticket_read, and link a thread to it with `ticket` in propose_plan.\n\n{}",
            lines.len(),
            lines.join("\n")
        )
    }

    /// `ticket_read`: the ticket, its files copied into the sandbox now
    /// (under `/tmp/sbxw-uploads/<ms>/`), as data.
    pub async fn tickets_agent_read(&self, me: &SandboxRef, id: &str) -> Result<String, String> {
        let s = me.to_string();
        let n = tickets::parse_num(id).ok_or("id is a ticket number of this sandbox (T-12); tickets_list shows them")?;
        // A Backlog ticket reads as one that does not exist.
        let t = self.tickets_with(&s, |b| b.get(n).cloned()).filter(|t| t.source == tickets::Source::Person && !t.in_backlog()).ok_or_else(|| format!("this sandbox has no ticket {}; tickets_list shows them", tickets::num(n)))?;
        let mut paths = vec![];
        if !t.files.is_empty() {
            let at = now_ms();
            let sbx = self.sbx_for(me).await.map_err(|e| format!("{e:#}"));
            for f in &t.files {
                let r = match (&sbx, self.ticket_file(me, n, &f.id)) {
                    (Ok(sbx), Ok((bytes, _, _))) => {
                        let dest = format!("/tmp/sbxw-uploads/{at}/{}-{}", tickets::num(n), tickets::safe_name(&f.name));
                        sbx.write_file(&me.name, &dest, &bytes, false).await.map(|_| dest).map_err(|e| format!("{e:#}"))
                    }
                    (Err(e), _) => Err(e.clone()),
                    (_, Err(e)) => Err(e),
                };
                paths.push((f.id.clone(), r));
            }
        }
        let copied = paths.iter().filter(|(_, r)| r.is_ok()).count();
        tracing::info!("tickets: {} read by the agent of {s} ({copied} of {} files copied)", tickets::num(n), t.files.len());
        Ok(tickets::read_text(&t, &paths))
    }
}

#[cfg(test)]
mod tests;
