//! Ticket sync with a tracker (plan A: GitHub issues), per sandbox:
//! issues carrying the source's filter label become tickets in Backlog, and
//! each column change of an imported ticket is written back to its issue as
//! one fixed comment and one `sbxw:` label (`sbxw_core::tracker`).
//!
//! * The source is the person's, set per sandbox from the UI and kept beside
//!   the ticket book (`state/tickets/<sandbox>/tracker.json`), never in
//!   `sbxw.toml`. Nothing is on by default; the repository git shows only
//!   pre-fills the dialog.
//! * Every tracker call is the sync script, run in the daemon's sync
//!   sandbox (`svc::tracker_sandbox`), bounded in time; its answers are data.
//! * A source is polled every [`POLL_MS`] and on a refresh. Write-backs are
//!   queued on disk the moment a column changes (the board's live column,
//!   so a merge outside sbxw counts too), sent at once, retried with backoff,
//!   never dropped while the source is on, in order; turning the source off
//!   discards them.
//! * A failure is never silent: the source's status says what and what to
//!   do, and the Board gets one warning per kind until a success.
//! * The log gets numbers, keys and kinds, never a title, a body, a label or
//!   a file name.

use crate::app::{now_ms, App};
use sbxw_core::tickets::{self, Column};
use sbxw_core::tracker::{self, ErrorKind, Failure, Issue, Source, SourceDraft, Status, Sync as SyncFile, SyncState, WriteBack, WriteKind, POLL_MS};
use sbxw_core::SandboxRef;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often the engine looks at its sources and queues (a refresh or a
/// column change wakes it at once).
pub const TICK: Duration = Duration::from_secs(30);
const PROBE_BOUND: Duration = Duration::from_secs(60);
const LIST_BOUND: Duration = Duration::from_secs(120);
const WRITE_BOUND: Duration = Duration::from_secs(60);
/// One ticket's downloads in one request: past the script's own limit (300 s).
const FETCH_BOUND: Duration = Duration::from_secs(320);
/// A probe is asked again after this.
const PROBE_EVERY_MS: u64 = 24 * 3600 * 1000;

/// The engine's state: each sandbox's sync, loaded on first use.
#[derive(Default)]
pub struct Engine {
    syncs: Mutex<HashMap<String, SyncFile>>,
    listed: Mutex<bool>,
    refresh: Mutex<HashSet<String>>,
    wake: tokio::sync::Notify,
    /// One pass at a time.
    run: tokio::sync::Mutex<()>,
}

impl App {
    fn tracker_file(&self, sb: &str) -> Option<std::path::PathBuf> {
        self.tickets_dir(sb).map(|d| d.join("tracker.json"))
    }

    fn tracker_load(&self, sb: &str) -> SyncFile {
        let Some(f) = self.tracker_file(sb) else { return SyncFile::default() };
        match std::fs::read_to_string(&f) {
            Ok(t) => {
                let mut x: SyncFile = serde_json::from_str(&t).unwrap_or_else(|e| {
                    tracing::warn!("tracker sync of {sb}: unreadable at line {} column {}; set aside", e.line(), e.column());
                    let _ = std::fs::rename(&f, f.with_file_name(format!("tracker.unreadable-{}.json", now_ms())));
                    SyncFile::default()
                });
                // An older daemon queued every column change and sent them in
                // one line: each issue's are read back as its latest.
                let gone = x.collapse();
                if gone > 0 {
                    tracing::info!("tracker sync of {sb}: {gone} older queued column change(s) folded into their issue's latest");
                }
                x
            }
            Err(_) => SyncFile::default(),
        }
    }

    /// Runs `f` on `sb`'s sync (loaded on first use).
    pub(crate) fn tracker_with<R>(&self, sb: &str, f: impl FnOnce(&mut SyncFile) -> R) -> R {
        let fresh = !self.tracker.syncs.lock().unwrap().contains_key(sb);
        if fresh {
            let s = self.tracker_load(sb);
            self.tracker.syncs.lock().unwrap().entry(sb.to_string()).or_insert(s);
        }
        let mut g = self.tracker.syncs.lock().unwrap();
        f(g.get_mut(sb).expect("loaded above"))
    }

    /// Changes `sb`'s sync with `f` and saves it; nothing changes in memory
    /// when the save fails.
    fn tracker_update<R>(&self, sb: &str, f: impl FnOnce(&mut SyncFile) -> R) -> Result<R, String> {
        let file = self.tracker_file(sb).ok_or("bad sandbox name")?;
        self.tracker_with(sb, |s| {
            let mut next = s.clone();
            let r = f(&mut next);
            let body = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
            crate::store::write_atomic(&file, &body).map_err(|e| format!("could not save the tracker source: {e:#}"))?;
            *s = next;
            Ok(r)
        })
    }

    /// Every sandbox with a sync file, read once from disk.
    fn tracker_names(&self) -> Vec<String> {
        let mut listed = self.tracker.listed.lock().unwrap();
        if !*listed {
            let names: Vec<String> = std::fs::read_dir(self.tickets_root())
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| self.tickets_dir(n).is_some_and(|d| d.join("tracker.json").is_file()))
                .collect();
            drop(listed);
            for n in names {
                self.tracker_with(&n, |_| ());
            }
            listed = self.tracker.listed.lock().unwrap();
            *listed = true;
        }
        drop(listed);
        let mut v: Vec<String> = self.tracker.syncs.lock().unwrap().keys().cloned().collect();
        v.sort();
        v
    }

    fn tracker_sources(&self) -> Vec<(String, Source)> {
        self.tracker_names().into_iter().filter_map(|n| self.tracker_with(&n, |s| s.source.clone()).map(|s| (n, s))).collect()
    }

    fn tracker_wake(&self) {
        self.tracker.wake.notify_one();
    }

    // ── The person's acts ────────────────────────────────────────────────

    /// What `GET /api/tickets/:sandbox/source` answers.
    pub async fn tracker_source_view(&self, sb: &SandboxRef) -> Value {
        let s = sb.to_string();
        let sync = self.tracker_with(&s, |x| x.clone());
        let detected = self.tracker_detect(sb).await.map(|repo| json!({ "tracker": tracker::Tracker::Github, "repo": repo }));
        let src = sync.source.clone();
        let st = &sync.status;
        let state = if src.is_none() { SyncState::Off } else { st.state };
        json!({
            "configured": src.is_some(),
            "tracker": src.as_ref().map(|x| x.tracker).unwrap_or_default(),
            "repo": src.as_ref().map(|x| x.repo.clone()).unwrap_or_default(),
            "label": src.as_ref().map(|x| x.label.clone()).unwrap_or_else(|| tracker::DEFAULT_LABEL.to_string()),
            "auto_close": src.as_ref().is_some_and(|x| x.auto_close),
            "ask_on_issue": src.as_ref().is_some_and(|x| x.ask_on_issue),
            "detected": detected,
            "status": {
                "state": state,
                "last_ok_ms": st.last_ok_ms,
                "error": if src.is_some() { st.error } else { None },
                "hint": if src.is_some() { st.hint.clone() } else { None },
                "retry_at_ms": st.retry_at_ms,
                "pending": sync.queue.len(),
                "via": st.via,
                "ops": st.ops,
                "write": src.as_ref().and_then(|s| sync.write_status(s.tracker)).map(|w| json!({
                    "n": w.n, "num": tickets::num(w.n), "step": w.step, "kind": w.kind, "detail": w.detail, "line": w.line, "short": w.short, "retry_at_ms": w.retry_at_ms, "failing": w.failing,
                })),
            },
        })
    }

    /// The GitHub repository the sandbox's checkout points at, to pre-fill.
    async fn tracker_detect(&self, sb: &SandboxRef) -> Option<String> {
        let ws = self.store.workspace(sb.clone())?;
        let host = self.host_for(sb).await.ok()?;
        let url = crate::git::origin_url(&host, &ws).await?;
        tracker::detect_github(&url)
    }

    /// The person sets (or changes) the source; a sync follows at once.
    pub fn tracker_source_set(&self, sb: &SandboxRef, d: SourceDraft) -> Result<(), String> {
        let s = sb.to_string();
        let src = d.check()?;
        let dropped = self.tracker_update(&s, |x| {
            // The checkbox turned off: what the person published and is not
            // sent yet stays here (nothing more goes to the tracker).
            let before = x.queue.len();
            if !src.ask_on_issue {
                x.queue.retain(|w| w.kind == WriteKind::State);
            }
            let dropped = before - x.queue.len();
            let same = x.source.as_ref().is_some_and(|o| o.tracker == src.tracker && o.repo == src.repo && o.label == src.label);
            // Another repository: what was queued for the old one is
            // discarded, as on a disconnect.
            if x.source.as_ref().is_some_and(|o| o.tracker != src.tracker || o.repo != src.repo) {
                x.queue.clear();
            }
            x.source = Some(src.clone());
            // Saving the source is the person's act: what waits for one is tried now.
            retry_now(x);
            if !same {
                x.status = Status { state: SyncState::Syncing, last_ok_ms: x.status.last_ok_ms, ..Default::default() };
                x.last_poll_ms = 0;
            }
            dropped
        })?;
        tracing::info!("tracker sync of {s}: source set ({}, auto-close {}, questions on the issue {}){}", src.tracker.id(), src.auto_close, src.ask_on_issue, if dropped > 0 { format!(", {dropped} published text(s) not sent discarded") } else { String::new() });
        self.relay_tickets_refresh(&s);
        self.tracker.refresh.lock().unwrap().insert(s.clone());
        self.tickets_changed(&s, None, "source");
        self.tracker_wake();
        Ok(())
    }

    /// The person turns the source off: imported Backlog tickets go, the
    /// others keep their origin, and the write-backs still queued are
    /// discarded (a source set again later replays none of them).
    pub fn tracker_source_remove(&self, sb: &SandboxRef) -> Result<(), String> {
        let s = sb.to_string();
        let dropped = self.tracker_update(&s, |x| {
            x.source = None;
            x.status = Status::default();
            std::mem::take(&mut x.queue).len()
        })?;
        let gone = self.tickets_with(&s, |b| {
            let mut next = b.clone();
            let gone = next.drop_backlog();
            if !gone.is_empty() {
                self.tickets_save(&next)?;
                *b = next;
            }
            Ok::<_, String>(gone)
        })?;
        self.tickets_remove_files(&s, &gone);
        self.relay_tickets_refresh(&s);
        tracing::info!("tracker sync of {s}: source removed, {} Backlog ticket(s) dropped, {dropped} queued write-back(s) discarded", gone.len());
        self.tickets_changed(&s, None, "source");
        self.tracker_wake();
        Ok(())
    }

    pub fn tracker_refresh(&self, sb: &SandboxRef) -> Result<(), String> {
        let s = sb.to_string();
        if self.tracker_with(&s, |x| x.source.is_none()) {
            return Err("no tracker source is set for this sandbox".into());
        }
        // Refresh is the person's act: a write that waits (refused, no
        // tool, or in its backoff) is tried at once.
        let _ = self.tracker_update(&s, retry_now);
        self.tracker.refresh.lock().unwrap().insert(s);
        self.tracker_wake();
        Ok(())
    }

    /// Queues a text the person published (a question, a summary) for
    /// issue `key`: saved before this returns, sent and retried like every
    /// write-back, never dropped while the source is on.
    pub(crate) fn tracker_queue_post(&self, sb: &str, n: u32, key: &str, kind: WriteKind, ref_id: &str, body: &str) -> Result<(), String> {
        if self.tracker_with(sb, |x| x.source.is_none()) {
            return Err("ticket sync is off for this sandbox".into());
        }
        let now = now_ms();
        self.tracker_update(sb, |x| x.push(WriteBack { n, key: key.into(), kind, ref_id: ref_id.into(), comment: body.into(), queued_ms: now, next_ms: now, ..Default::default() }))?;
        tracing::info!("tracker sync of {sb}: a {kind:?} for {} queued", tickets::num(n));
        self.tracker_wake();
        Ok(())
    }

    // ── Column changes ───────────────────────────────────────────────────

    /// Queues a write-back for each imported ticket past Backlog whose live
    /// column differs from the one last queued. The queue is saved before
    /// the book, so a crash between them repeats a write-back, never loses one.
    pub(crate) fn tracker_column_check(&self, sb: &str) {
        let Some(src) = self.tracker_with(sb, |x| x.source.clone()) else { return };
        let plans = self.plans_of(Some(sb));
        let by: HashMap<&str, &sbxw_core::plans::Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        let book = self.tickets_with(sb, |b| b.clone());
        let queued: HashSet<String> = self.tracker_with(sb, |x| x.queue.iter().filter(|w| w.kind == WriteKind::State).map(|w| w.key.clone()).collect());
        let now = now_ms();
        let mut items = vec![];
        let mut moved: Vec<(u32, Column, Option<tickets::Mark>)> = vec![];
        let mut offers: Vec<(u32, String)> = vec![];
        for t in &book.tickets {
            let Some(o) = &t.origin else { continue };
            // A Backlog ticket is written back only while its question waits
            // on the issue, and only with the checkbox on.
            let mark = t.clarify_mark().filter(|_| src.ask_on_issue);
            if o.planned_ms.is_none() && mark.is_none() {
                continue;
            }
            let (col, marks, _) = tickets::ticket_column(t, &by);
            let writes = tracker::state_label_of(col, &marks).is_some();
            // Queued already, and either written or still on its way: nothing
            // to do. Queued once and discarded since (the source off, another
            // repository), never written: queued again, as it is now.
            // Only an issue of the source's repository is written again; one
            // of a repository set before keeps what it had.
            let written = o.written == Some(col) && o.written_mark == mark;
            let ours = o.tracker == src.tracker && o.key.starts_with(&format!("{}#", src.repo));
            if o.reported == Some(col) && o.reported_mark == mark && (written || queued.contains(&o.key) || !writes || !ours) {
                continue;
            }
            moved.push((t.n, col, mark));
            // Merged to main for real: the summary is offered, once.
            let mine = o.key.starts_with(&format!("{}#", src.repo));
            if src.ask_on_issue && mine && o.summary.is_none() && tracker::closes(col, &marks) && o.reported != Some(Column::Merged) {
                let report = t.link.as_ref().and_then(|l| by.get(l.plan.as_str()).and_then(|p| p.threads.iter().find(|x| x.name == l.thread)).map(|x| x.summary.clone())).unwrap_or_default();
                offers.push((t.n, report));
            }
            let thread = t.link.as_ref().map(|l| l.thread.as_str());
            let commit = t.link.as_ref().and_then(|l| by.get(l.plan.as_str()).and_then(|p| p.merged_results().filter(|r| r.thread == l.thread).find_map(|r| r.commit.clone())));
            let (Some(label), Some(comment)) = (tracker::state_label_of(col, &marks), tracker::comment_text(col, &marks, thread, commit.as_deref())) else { continue };
            items.push(WriteBack {
                n: t.n,
                key: o.key.clone(),
                column: col,
                label: label.into(),
                comment,
                close: src.auto_close && tracker::closes(col, &marks),
                mark,
                queued_ms: now,
                next_ms: now,
                ..Default::default()
            });
        }
        if moved.is_empty() {
            return;
        }
        let queued = items.len();
        if let Err(e) = self.tracker_update(sb, |x| {
            for w in items {
                x.push(w);
            }
        }) {
            tracing::warn!("tracker sync of {sb}: write-backs not queued, tried again at the next change: {e}");
            return;
        }
        let saved = self.tickets_with(sb, |b| {
            let mut next = b.clone();
            for (n, col, mark) in &moved {
                if let Some(o) = next.tickets.iter_mut().find(|t| t.n == *n).and_then(|t| t.origin.as_mut()) {
                    o.reported = Some(*col);
                    o.reported_mark = *mark;
                }
            }
            for (n, text) in &offers {
                next.offer_summary(*n, text, now);
            }
            self.tickets_save(&next)?;
            *b = next;
            Ok::<_, String>(())
        });
        if let Err(e) = saved {
            tracing::warn!("tracker sync of {sb}: {e}");
        }
        tracing::info!("tracker sync of {sb}: {queued} write-back(s) queued{}", if offers.is_empty() { String::new() } else { format!(", {} summary offer(s) made", offers.len()) });
        if !offers.is_empty() {
            self.tickets_changed(sb, None, "synced");
        }
        self.tracker_wake();
    }

    // ── The engine ───────────────────────────────────────────────────────

    pub fn start_tracker_sync(self: &Arc<Self>) {
        let app = self.clone();
        tokio::spawn(async move {
            loop {
                app.tracker_tick().await;
                tokio::select! {
                    _ = tokio::time::sleep(TICK) => {}
                    _ = app.tracker.wake.notified() => {}
                }
            }
        });
    }

    /// One pass: the sync sandbox up or down, column changes caught up,
    /// each due source polled, each due queue sent.
    pub(crate) async fn tracker_tick(self: &Arc<Self>) {
        let _one = self.tracker.run.lock().await;
        let on = self.tracker_sources();
        if on.is_empty() {
            self.sync_sandbox_down().await;
            return;
        }
        let names: Vec<String> = on.iter().map(|(n, _)| n.clone()).collect();
        // What git shows of done threads (merged outside sbxw, branch gone).
        self.plans_ext_refresh(Some(&names)).await;
        for n in &names {
            self.tracker_column_check(n);
        }
        for (sb, src) in on {
            let now = now_ms();
            let sync = self.tracker_with(&sb, |x| x.clone());
            let refresh = self.tracker.refresh.lock().unwrap().remove(&sb);
            if sync.status.retry_at_ms.is_some_and(|t| t > now) {
                continue;
            }
            let poll = refresh || now >= sync.last_poll_ms + POLL_MS;
            let write = (0..sync.queue.len()).any(|i| sync.sendable(i, now));
            if !poll && !write {
                continue;
            }
            let n = match self.sync_sandbox_up(src.tracker).await {
                Ok(n) => n,
                Err(f) => {
                    let _ = self.tracker_update(&sb, |x| {
                        if poll {
                            x.last_poll_ms = now;
                        }
                        // Not a write's failure: the due ones wait a backoff.
                        if write {
                            let wait = now + tracker::backoff_ms(0).max(f.retry_after_s.unwrap_or(0) * 1000);
                            for w in x.queue.iter_mut().filter(|w| w.next_ms <= now) {
                                w.next_ms = wait;
                            }
                        }
                    });
                    self.tracker_failed(&sb, &src, &f);
                    continue;
                }
            };
            if poll {
                self.tracker_poll(&sb, &src, &n, refresh).await;
            }
            self.tracker_drain(&sb, &src, &n).await;
        }
    }

    /// Reads the open labelled issues and brings the Backlog in line.
    async fn tracker_poll(&self, sb: &str, src: &Source, n: &sbxw_core::SandboxName, refresh: bool) {
        let _ = self.tracker_update(sb, |x| x.status.state = SyncState::Syncing);
        self.tickets_changed(sb, None, "source");
        let now = now_ms();
        let probe_due = refresh || self.tracker_with(sb, |x| x.status.probed_ms.is_none_or(|t| now >= t + PROBE_EVERY_MS));
        if probe_due {
            match self.sync_script(n, &tracker::probe(src.tracker), PROBE_BOUND).await {
                Ok(v) => {
                    let _ = self.tracker_update(sb, |x| x.status.set_probe(&v, now));
                }
                Err(f) => return self.tracker_poll_failed(sb, src, &f),
            }
        }
        let mut issues: Vec<Issue> = vec![];
        let mut page = Value::Null;
        let mut complete = false;
        for _ in 0..tracker::MAX_PAGES {
            match self.sync_script(n, &tracker::list(src, page.clone()), LIST_BOUND).await {
                Ok(v) => {
                    let got = v.get("issues").and_then(Value::as_array).cloned().unwrap_or_default();
                    issues.extend(got.iter().filter_map(|i| Issue::cleaned(i, src)).filter(|i| i.state == tracker::Upstream::Open && i.has_label(&src.label)));
                    page = v.get("next_page").cloned().unwrap_or(Value::Null);
                    if page.is_null() {
                        complete = true;
                        break;
                    }
                }
                Err(f) => return self.tracker_poll_failed(sb, src, &f),
            }
        }
        let (imported, removed, changed, due) = match self.tracker_apply(sb, src, &issues, complete) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("tracker sync of {sb}: {e}");
                return self.tracker_poll_failed(sb, src, &Failure::new(ErrorKind::BadAnswer, "the tickets could not be saved"));
            }
        };
        if let Ok(r) = SandboxRef::parse(sb) {
            // One request per ticket: its issue's due links together, so the
            // script asks the tracker's API at most once per issue.
            for group in due.chunk_by(|x, y| x.0 == y.0) {
                let atts: Vec<&tracker::Attachment> = group.iter().map(|(_, a)| a).collect();
                self.tracker_fetch(&r, src, n, group[0].0, &atts).await;
            }
        }
        let now = now_ms();
        let _ = self.tracker_update(sb, |x| {
            x.last_poll_ms = now;
            x.status.state = SyncState::Ok;
            x.status.last_ok_ms = Some(now);
            x.status.error = None;
            x.status.hint = None;
            x.status.retry_at_ms = None;
            x.status.warned.clear();
        });
        tracing::info!(
            "tracker sync of {sb}: {} issue(s) listed{}, {} imported, {removed} removed or marked",
            issues.len(),
            if complete { "" } else { " (more pages than read: none removed)" },
            imported
        );
        let answered = self.tracker_read_answers(sb, src, n).await;
        if changed || imported > 0 || answered {
            self.tracker_column_check(sb);
        }
        self.tickets_changed(sb, None, "synced");
    }

    /// The comments on the issues of tickets whose question waits there
    /// (posted, with the checkbox on), at most [`tracker::MAX_COMMENT_READS`]
    /// per sync. Returns whether a ticket changed.
    async fn tracker_read_answers(&self, sb: &str, src: &Source, n: &sbxw_core::SandboxName) -> bool {
        if !src.ask_on_issue {
            return false;
        }
        let ours = format!("{}#", src.repo);
        let due: Vec<(u32, String, u64, Option<String>)> = self.tickets_with(sb, |b| {
            b.tickets
                .iter()
                .filter_map(|t| {
                    let r = t.open_round()?;
                    let o = t.origin.as_ref()?;
                    (r.posted_ms.is_some() && o.key.starts_with(&ours)).then(|| (t.n, o.key.clone(), r.asked_ms, r.comment_id.clone()))
                })
                .take(tracker::MAX_COMMENT_READS)
                .collect()
        });
        let mut changed = false;
        for (tn, key, since, skip) in due {
            match self.sync_script(n, &tracker::comments(src.tracker, &key, since.saturating_sub(60_000)), LIST_BOUND).await {
                Ok(v) => {
                    let got = tracker::answers(&v, skip.as_deref());
                    if got.is_empty() {
                        continue;
                    }
                    let r = self.tickets_with(sb, |b| {
                        let mut next = b.clone();
                        if !next.round_answers(tn, got, now_ms()) {
                            return Ok(false);
                        }
                        self.tickets_save(&next)?;
                        *b = next;
                        Ok::<_, String>(true)
                    });
                    match r {
                        Ok(c) => {
                            if c {
                                tracing::info!("tracker sync of {sb}: answers on the issue of {}", tickets::num(tn));
                            }
                            changed |= c;
                        }
                        Err(e) => tracing::warn!("tracker sync of {sb}: {e}"),
                    }
                }
                Err(f) => {
                    self.tracker_failed(sb, src, &f);
                    break;
                }
            }
        }
        changed
    }

    /// The listed issues into the book: new ones imported into Backlog,
    /// known ones updated, and (from a complete listing only) the ones no
    /// longer listed dropped from Backlog or marked `closed upstream`.
    /// Returns how many were imported, removed or marked, whether the book
    /// changed, and the attachments to download now (see [`fetches_due`]).
    #[allow(clippy::type_complexity)]
    fn tracker_apply(&self, sb: &str, src: &Source, issues: &[Issue], complete: bool) -> Result<(usize, usize, bool, Vec<(u32, tracker::Attachment)>), String> {
        let plans = self.plans_of(Some(sb));
        let by: HashMap<&str, &sbxw_core::plans::Plan> = plans.iter().map(|p| (p.id.as_str(), p)).collect();
        let now = now_ms();
        let seen: HashSet<&str> = issues.iter().map(|i| i.key.as_str()).collect();
        let ours = format!("{}#", src.repo);
        let (r, gone) = self.tickets_with(sb, |b| {
            let mut next = b.clone();
            let mut imported = 0;
            let mut gone = vec![];
            let mut marked = 0;
            let mut changed = false;
            for i in issues {
                if next.skipped.contains(&i.key) {
                    continue;
                }
                match next.by_key(&i.key).map(|t| (t.n, tickets::ticket_column(t, &by).0)) {
                    Some((tn, col)) => changed |= next.refresh_from(tn, i, col, now),
                    None => match next.import(src.tracker, i, now) {
                        Ok(_) => {
                            imported += 1;
                            changed = true;
                        }
                        Err(e) => {
                            tracing::warn!("tracker sync of {sb}: issue {} not imported: {e}", i.key);
                            break;
                        }
                    },
                }
            }
            if complete {
                let stale: Vec<(u32, bool)> = next
                    .tickets
                    .iter()
                    .filter_map(|t| {
                        let o = t.origin.as_ref()?;
                        let mine = o.tracker == src.tracker && o.key.starts_with(&ours);
                        (!seen.contains(o.key.as_str()) && (mine || t.in_backlog())).then_some((t.n, t.closed_upstream()))
                    })
                    .collect();
                for (tn, was) in stale {
                    match next.drop_upstream(tn, false, now) {
                        Some(t) => {
                            gone.push(t);
                            changed = true;
                        }
                        None if !was && next.get(tn).is_some_and(|t| t.closed_upstream()) => {
                            marked += 1;
                            changed = true;
                        }
                        None => {}
                    }
                }
            }
            if changed {
                if let Err(e) = self.tickets_save(&next) {
                    return (Err(e), vec![]);
                }
                *b = next;
            }
            let removed = gone.len() + marked;
            let due = fetches_due(b, src, issues, &by, now);
            (Ok((imported, removed, changed, due)), gone)
        });
        self.tickets_remove_files(sb, &gone);
        r
    }

    /// The due attachments of one imported ticket's issue: fetched by the
    /// script in one request (a private repository's pictures through the
    /// signed links its API gives, asked once), each read out of the sync
    /// sandbox and attached through the person's checks. One that fails is
    /// kept on the ticket with its link and why (a closed list, never the
    /// script's words); the sync goes on.
    async fn tracker_fetch(&self, sb: &SandboxRef, src: &Source, n: &sbxw_core::SandboxName, tn: u32, atts: &[&tracker::Attachment]) {
        use tracker::FetchWhy;
        let s = sb.to_string();
        let key = self.tickets_with(&s, |b| b.tickets.iter().find(|t| t.n == tn).and_then(|t| t.origin.as_ref()).map(|o| o.key.clone()));
        let results: Vec<Result<tracker::Fetched, FetchWhy>> = match key {
            _ if self.tickets_with(&s, |b| b.room(tn, 0)).is_err() => atts.iter().map(|_| Err(FetchWhy::Full)).collect(),
            None => atts.iter().map(|_| Err(FetchWhy::Failed)).collect(),
            Some(key) => {
                let urls: Vec<&str> = atts.iter().map(|a| a.url.as_str()).collect();
                match self.sync_script(n, &tracker::fetch(src.tracker, &key, &urls), FETCH_BOUND).await {
                    Ok(v) => tracker::fetch_results(&v, atts.len()),
                    Err(f) => atts.iter().map(|_| Err(FetchWhy::of(&f).fresh())).collect(),
                }
            }
        };
        for (a, got) in atts.iter().zip(results) {
            let why = match got {
                Ok(f) => self.tracker_attach_fetched(sb, n, tn, a, &f).await.err(),
                Err(w) => Some(w),
            };
            let _ = self.tickets_with(&s, |b| {
                let mut next = b.clone();
                if !next.fetch_outcome(tn, a, why, now_ms()) {
                    return Ok(());
                }
                self.tickets_save(&next)?;
                *b = next;
                Ok::<_, String>(())
            });
            if let Some(w) = why {
                // The reason's id only: never a name or a link.
                tracing::info!("tracker sync of {s}: an attachment of {} not fetched ({})", tickets::num(tn), w.id());
            }
        }
    }

    /// A file the script fetched for attachment `a`: read out of the sync
    /// sandbox (removed there), checked, attached.
    async fn tracker_attach_fetched(&self, sb: &SandboxRef, n: &sbxw_core::SandboxName, tn: u32, a: &tracker::Attachment, f: &tracker::Fetched) -> Result<(), tracker::FetchWhy> {
        use tracker::FetchWhy;
        let s = sb.to_string();
        // The issue's own name for it when it has an extension ("settings.png"), else the download's.
        let named = a.name.rsplit_once('.').is_some_and(|(b, e)| !b.is_empty() && (1..=8).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()));
        let name = if named { a.name.clone() } else { f.name.as_deref().map(tickets::shown_name).unwrap_or_else(|| a.name.clone()) };
        let bytes = self.sync_read_out(n, &f.path, tracker::MAX_ATTACHMENT).await.map_err(|e| if e.starts_with("over ") { FetchWhy::TooLarge } else { FetchWhy::Failed })?;
        tickets::sniff(&bytes).map_err(|_| FetchWhy::Refused)?;
        self.tickets_with(&s, |b| b.room(tn, bytes.len() as u64)).map_err(|_| if bytes.len() as u64 > tickets::MAX_FILE_BYTES { FetchWhy::TooLarge } else { FetchWhy::Full })?;
        self.ticket_attach_checked(sb, tn, &name, &bytes).map(|_| ()).map_err(|_| FetchWhy::Failed)
    }

    /// Sends the due write-backs: in order for each issue, an issue whose
    /// write fails holding only its own. A failure that says nothing of one
    /// issue (the account, the server, the network) makes all wait as long.
    async fn tracker_drain(&self, sb: &str, src: &Source, n: &sbxw_core::SandboxName) {
        let mut sent = 0;
        let mut tried: HashSet<(String, WriteKind, u64)> = HashSet::new();
        loop {
            let now = now_ms();
            let Some(w) = self.tracker_with(sb, |x| (0..x.queue.len()).find(|&i| x.sendable(i, now) && !tried.contains(&(x.queue[i].key.clone(), x.queue[i].kind, x.queue[i].queued_ms))).map(|i| x.queue[i].clone())) else { break };
            tried.insert((w.key.clone(), w.kind, w.queued_ms));
            let same = |h: &WriteBack| h.n == w.n && h.key == w.key && h.kind == w.kind && h.queued_ms == w.queued_ms;
            match self.tracker_send(sb, src, n, &w).await {
                Ok(()) => {
                    let _ = self.tracker_update(sb, |x| {
                        x.queue.retain(|h| !same(h));
                        if x.queue.iter().all(|h| h.error.is_none()) {
                            x.status.write_warned.clear();
                        }
                    });
                    self.tracker_written(sb, &w, None);
                    sent += 1;
                }
                Err((step, f)) => {
                    let _ = self.tracker_update(sb, |x| {
                        let Some(i) = x.queue.iter().position(same) else { return };
                        let h = &mut x.queue[i];
                        h.attempts += 1;
                        h.error = Some(f.kind);
                        h.error_step = step.to_string();
                        h.error_detail = f.detail.clone();
                        h.next_ms = if f.kind.waits_for_person() {
                            now + tracker::WAIT_FOR_PERSON_MS
                        } else {
                            now + tracker::backoff_ms(h.attempts - 1).max(f.retry_after_s.unwrap_or(0) * 1000)
                        };
                        let until = h.next_ms;
                        if f.kind.of_every_write() {
                            for o in x.queue.iter_mut() {
                                o.next_ms = o.next_ms.max(until);
                            }
                        }
                    });
                    // The number, the step, the kind and the call's fixed
                    // facts: never the tracker's other words.
                    match &f.detail {
                        Some(d) => tracing::warn!("tracker sync of {sb}: write-back for {} failed at {step}/{} ({})", tickets::num(w.n), d.log(), f.kind.id()),
                        None => tracing::warn!("tracker sync of {sb}: write-back for {} failed at {step} ({})", tickets::num(w.n), f.kind.id()),
                    }
                    self.tracker_written(sb, &w, Some((step, f.kind, f.detail.clone())));
                    self.tracker_write_failed(sb, src, w.n, step, f.kind, f.detail.as_ref());
                    if f.kind.of_every_write() {
                        break;
                    }
                }
            }
        }
        if sent > 0 {
            tracing::info!("tracker sync of {sb}: {sent} write-back(s) sent");
            self.tickets_changed(sb, None, "synced");
        }
    }

    /// What one write-back did to its ticket: the column written for good,
    /// or the step that failed (shown in its panel until a write succeeds).
    fn tracker_written(&self, sb: &str, w: &WriteBack, failed: Option<(&str, ErrorKind, Option<tracker::CallFailed>)>) {
        let now = now_ms();
        let r = self.tickets_with(sb, |b| {
            let mut next = b.clone();
            let Some(o) = next.tickets.iter_mut().filter_map(|t| t.origin.as_mut()).find(|o| o.key == w.key) else { return Ok(()) };
            let before = o.clone();
            match &failed {
                Some((step, kind, detail)) => o.write_error = Some(tickets::WriteError { step: (*step).into(), kind: Some(*kind), detail: detail.clone(), at_ms: now }),
                None => {
                    o.write_error = None;
                    if w.kind == WriteKind::State {
                        o.written = Some(w.column);
                        o.written_mark = w.mark;
                    }
                }
            }
            if *o == before {
                return Ok(());
            }
            self.tickets_save(&next)?;
            *b = next;
            Ok::<_, String>(())
        });
        match r {
            Ok(()) => self.tickets_changed(sb, Some(w.n), "synced"),
            Err(e) => tracing::warn!("tracker sync of {sb}: {e}"),
        }
    }

    /// A failed write in the source's status (kept apart from the reads'),
    /// one Board warning per kind until no write-back fails.
    fn tracker_write_failed(&self, sb: &str, src: &Source, n: u32, step: &str, kind: ErrorKind, detail: Option<&tracker::CallFailed>) {
        let warn = self
            .tracker_update(sb, |x| {
                let first = !x.status.write_warned.contains(&kind);
                if first {
                    x.status.write_warned.push(kind);
                }
                first
            })
            .unwrap_or(true);
        if warn {
            let text = format!("Ticket sync with {} ({}): a write to the issue of {} failed. {}", src.tracker.title(), src.repo, tickets::num(n), tracker::write_line(src.tracker, step, kind, detail));
            if let Err(e) = self.board_note(sb, None, "sbxw", sbxw_core::board::Kind::Warning, &text, None, &[]) {
                tracing::warn!("tracker sync of {sb}: could not post the warning on its board: {e}");
            }
        }
        self.tickets_changed(sb, None, "source");
    }

    /// sbxw's comment on issue `key` written now (made, with its id, or
    /// edited), as its panel says.
    fn tracker_comment_written(&self, sb: &str, key: &str, made: Option<String>) {
        let now = now_ms();
        let _ = self.tickets_with(sb, |b| {
            let mut next = b.clone();
            let Some(o) = next.tickets.iter_mut().filter_map(|t| t.origin.as_mut()).find(|o| o.key == key) else { return Ok(()) };
            if let Some(id) = made {
                o.comment_id = Some(id);
            }
            o.comment_written_ms = Some(now);
            self.tickets_save(&next)?;
            *b = next;
            Ok::<_, String>(())
        });
    }

    /// Whether the ticket of issue `key` has its comment kept as first
    /// written (and the comment posted at Merged, with the switch on).
    fn tracker_comment_kept(&self, sb: &str, key: &str, merged_id: Option<String>) {
        let _ = self.tickets_with(sb, |b| {
            let mut next = b.clone();
            let Some(o) = next.tickets.iter_mut().filter_map(|t| t.origin.as_mut()).find(|o| o.key == key) else { return Ok(()) };
            if o.comment_kept && merged_id.is_none() {
                return Ok(());
            }
            o.comment_kept = true;
            if merged_id.is_some() {
                o.merged_comment_id = merged_id;
            }
            self.tickets_save(&next)?;
            *b = next;
            Ok::<_, String>(())
        });
    }

    /// sbxw's comment already on issue `key` with exactly `body`, made since
    /// `since_ms`: a try whose answer was lost is found, never made twice.
    /// `Some(None)`: found without an id.
    async fn tracker_find_comment(&self, src: &Source, n: &sbxw_core::SandboxName, key: &str, since_ms: u64, body: &str) -> Option<Option<String>> {
        let v = self.sync_script(n, &tracker::comments(src.tracker, key, since_ms.saturating_sub(60_000)), LIST_BOUND).await.ok()?;
        let want = tickets::clean(body, tracker::MAX_PUBLISH, true);
        v.get("comments").and_then(Value::as_array).and_then(|a| {
            a.iter().find(|c| tickets::clean(c.get("body").and_then(Value::as_str).unwrap_or(""), tracker::MAX_PUBLISH, true) == want).map(|c| c.get("id").and_then(tracker::comment_id))
        })
    }

    /// sbxw's comment on the issue cannot be edited (the server has no tool
    /// for it, or did not say its id): it stays as first written, the label
    /// carries the state, and with [`tracker::NEW_COMMENT_AT_MERGE`] a
    /// second comment is posted once, when the ticket reaches Merged (its
    /// id kept, so never a third).
    async fn tracker_cannot_edit(&self, sb: &str, src: &Source, n: &sbxw_core::SandboxName, w: &WriteBack) -> Result<(), (&'static str, Failure)> {
        let posted = self.tickets_with(sb, |b| b.by_key(&w.key).and_then(|t| t.origin.as_ref()).map(|o| o.merged_comment_id.is_some())).unwrap_or(false);
        if !(tracker::NEW_COMMENT_AT_MERGE && w.column == Column::Merged && !posted) {
            self.tracker_comment_kept(sb, &w.key, None);
            return Ok(());
        }
        // A try whose answer was lost: found, never posted twice.
        let found = if w.attempts > 0 { self.tracker_find_comment(src, n, &w.key, w.queued_ms, &w.comment).await } else { None };
        let id = match found {
            Some(id) => id,
            None => self.sync_script(n, &tracker::post(src.tracker, &w.key, &w.comment), WRITE_BOUND).await.map_err(|f| ("post", f))?.get("comment_id").and_then(tracker::comment_id),
        };
        self.tracker_comment_kept(sb, &w.key, Some(id.unwrap_or_default()));
        Ok(())
    }

    /// One write-back's steps, each recorded once done. `Err`: the step
    /// that failed, and why.
    async fn tracker_send(&self, sb: &str, src: &Source, n: &sbxw_core::SandboxName, w: &WriteBack) -> Result<(), (&'static str, Failure)> {
        let t = src.tracker;
        let done = |step: &str| w.done.iter().any(|d| d == step);
        let mark = |step: &'static str| {
            let _ = self.tracker_update(sb, |x| {
                if let Some(h) = x.queue.iter_mut().find(|h| h.n == w.n && h.key == w.key && h.kind == w.kind && h.queued_ms == w.queued_ms) {
                    h.done.push(step.into());
                }
            });
        };
        if w.kind != WriteKind::State {
            if done("post") {
                return Ok(());
            }
            // A retry looks first: the last try may have posted it and lost
            // the answer. A tool that cannot list leaves it to post again.
            let found = if w.attempts > 0 { self.tracker_find_comment(src, n, &w.key, w.queued_ms, &w.comment).await } else { None };
            let id = match found {
                Some(id) => {
                    tracing::info!("tracker sync of {sb}: the {:?} for {} was already on its issue", w.kind, tickets::num(w.n));
                    id
                }
                None => self.sync_script(n, &tracker::post(t, &w.key, &w.comment), WRITE_BOUND).await.map_err(|f| ("post", f))?.get("comment_id").and_then(tracker::comment_id),
            };
            mark("post");
            if w.kind == WriteKind::Question {
                let _ = self.tickets_with(sb, |b| {
                    let mut next = b.clone();
                    if next.round_posted(&w.key, &w.ref_id, id, now_ms()) {
                        self.tickets_save(&next)?;
                        *b = next;
                    }
                    Ok::<_, String>(())
                });
            }
            return Ok(());
        }
        if !done("comment") && !w.comment.is_empty() {
            // `Some("")`: made, but the server did not say its id.
            let id = self
                .tickets_with(sb, |b| b.by_key(&w.key).and_then(|t| t.origin.as_ref()).and_then(|o| o.comment_id.clone()))
                .or_else(|| self.tracker_with(sb, |x| x.comments.get(&w.key).cloned()));
            match id.as_deref() {
                // Made, but the server did not say its id: it cannot be edited.
                Some("") => self.tracker_cannot_edit(sb, src, n, w).await?,
                Some(id) => match self.sync_script(n, &tracker::comment(t, &w.key, Some(id), &w.comment), WRITE_BOUND).await {
                    Ok(_) => self.tracker_comment_written(sb, &w.key, None),
                    Err(f) if f.kind == ErrorKind::NoWriteTool => self.tracker_cannot_edit(sb, src, n, w).await?,
                    Err(f) => return Err(("comment", f)),
                },
                None => {
                    // One comment, made once: a retry looks for the one a
                    // lost answer may have made before making it.
                    let found = if w.attempts > 0 { self.tracker_find_comment(src, n, &w.key, w.queued_ms, &w.comment).await } else { None };
                    let id = match found {
                        Some(id) => id,
                        None => self.sync_script(n, &tracker::comment(t, &w.key, None, &w.comment), WRITE_BOUND).await.map_err(|f| ("comment", f))?.get("comment_id").and_then(tracker::comment_id),
                    };
                    let id = id.unwrap_or_default();
                    let _ = self.tracker_update(sb, |x| x.comments.insert(w.key.clone(), id.clone()));
                    self.tracker_comment_written(sb, &w.key, Some(id));
                }
            }
            mark("comment");
        }
        if !done("label") {
            self.sync_script(n, &tracker::label(t, &w.key, &w.label), WRITE_BOUND).await.map_err(|f| ("label", f))?;
            mark("label");
        }
        if w.close && !done("close") {
            self.sync_script(n, &tracker::close(t, &w.key), WRITE_BOUND).await.map_err(|f| ("close", f))?;
            mark("close");
        }
        Ok(())
    }

    fn tracker_poll_failed(&self, sb: &str, src: &Source, f: &Failure) {
        let now = now_ms();
        let _ = self.tracker_update(sb, |x| x.last_poll_ms = now);
        self.tracker_failed(sb, src, f);
    }

    /// A failure in the source's status, with what to do; one Board warning
    /// per kind until the next success.
    fn tracker_failed(&self, sb: &str, src: &Source, f: &Failure) {
        let now = now_ms();
        let until = f.retry_after_s.map(|s| now + s * 1000);
        let when = f.retry_after_s.map(|s| format!("{} minute(s)", s.div_ceil(60).max(1)));
        let hint = f.kind.hint(src.tracker, when.as_deref());
        let warn = self
            .tracker_update(sb, |x| {
                x.status.state = SyncState::Failed;
                x.status.error = Some(f.kind);
                x.status.hint = Some(hint.clone());
                x.status.retry_at_ms = until;
                let first = !x.status.warned.contains(&f.kind);
                if first {
                    x.status.warned.push(f.kind);
                }
                first
            })
            .unwrap_or(true);
        // The kind only: the message may quote what the tracker said.
        tracing::warn!("tracker sync of {sb}: failed ({})", f.kind.id());
        if warn {
            if let Err(e) = self.board_note(sb, None, "sbxw", sbxw_core::board::Kind::Warning, &f.kind.warning(src.tracker, &src.repo), None, &[]) {
                tracing::warn!("tracker sync of {sb}: could not post the warning on its board: {e}");
            }
        }
        self.tickets_changed(sb, None, "source");
    }
}

/// The attachments of `src`'s listed issues to download in this sync: of
/// tickets free to change (Backlog or Planned, no thread), the oldest
/// ticket first, those [`tickets::Origin::fetch_due`] says, at most
/// [`tracker::MAX_FETCHES`] over the whole source. A picture added to an
/// issue after its import is fetched this way, as an old ticket's are.
fn fetches_due(b: &tickets::Book, src: &Source, issues: &[Issue], by: &HashMap<&str, &sbxw_core::plans::Plan>, now: u64) -> Vec<(u32, tracker::Attachment)> {
    let listed: HashMap<&str, &Issue> = issues.iter().map(|i| (i.key.as_str(), i)).collect();
    let mut ts: Vec<&tickets::Ticket> = b.tickets.iter().filter(|t| t.origin.as_ref().is_some_and(|o| o.tracker == src.tracker)).collect();
    ts.sort_by_key(|t| (t.created_ms, t.n));
    let mut due = vec![];
    for t in ts {
        let Some(o) = t.origin.as_ref() else { continue };
        let Some(i) = listed.get(o.key.as_str()) else { continue };
        if t.link.is_some() || !matches!(tickets::ticket_column(t, by).0, Column::Backlog | Column::Planned) {
            continue;
        }
        let mut seen = HashSet::new();
        for a in i.attachments.iter().filter(|a| o.fetch_due(a, now) && seen.insert(tracker::link_key(&a.url))) {
            if due.len() >= tracker::MAX_FETCHES {
                return due;
            }
            due.push((t.n, a.clone()));
        }
    }
    due
}

/// The person's Refresh or Save: every write-back that waits (a backoff,
/// a refusal that waits for them, or held by another's) is due now.
fn retry_now(x: &mut SyncFile) {
    for w in x.queue.iter_mut() {
        w.next_ms = 0;
    }
}

#[cfg(test)]
mod tests;
