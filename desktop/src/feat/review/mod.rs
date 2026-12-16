//! Review: the diff of a plan's work, read one file at a time before Merge.
//! An overlay over the pane area; the person writes remarks on lines, hunks
//! and files, sends them as a round to the lead or to one thread, sees each
//! remark's outcome, and marks files viewed.
//!
//! Data: the daemon's review routes, under
//! `/api/sandboxes/:name/plans/:id/review/:source` (`source`: `ci`, or
//! `thread:<name>`): the review itself, one file's diff, a draft written,
//! edited, dropped, a round sent, a file marked viewed. The screen calls none
//! of them: it returns intents, and the calls are made here.
//!
//! Nothing here approves or merges: sending a round tells an agent what the
//! person thinks, and changes nothing else. `review_send` still shows the
//! core's confirmation, listing every remark it sends.
//!
//! Everything shown is data: the person's words, the quoted lines, paths,
//! hunk headers, chapter titles and the agents' answers are drawn as text,
//! never interpreted (no Markdown, no pills, no links made from them).
//!
//! Opened with no review (the palette, a restored overlay), the screen
//! lists the reviews the plans already hold (`data.plans[].reviews`), each
//! row pressing `review_open`.

pub mod model;
mod standin;

use super::{Action, Asked, Call, Confirm, Ctx, Feature, ScreenDecl, Slot};
use crate::client::enc;
use crate::feat::threads::model::{plan as plan_of, remarks_word, valid_name, REMARK_MAX};
use crate::intent::{direct as d, Arg, Spec};
use model::Anchor;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};

pub const SCREEN: &str = "review";
/// `data.review_ui`: what the screen draws.
pub const UI: &str = "review_ui";
/// Files a page of the left column.
pub const FILES_PAGE: usize = 120;
/// Lines of the open file a page draws.
pub const LINES_PAGE: usize = 600;
/// Lines one text holds at most (a longer run is cut in two texts).
pub const GROUP_LINES: usize = 200;
/// Groups of lines drawn at most, whatever the pages: a render holds 5000
/// elements, and a group is three of them.
pub const GROUPS_MAX: usize = 800;
/// Remarks of sent rounds a page of the remarks column.
pub const CARDS_PAGE: usize = 30;
/// The field a remark is written in (the keyboard goes there).
pub const FIELD: &str = "rv-compose";

const KINDS: &[&str] = &["comment", "unclear", "split", "hunk", "file"];
const MORE: &[&str] = &["files", "lines", "rounds"];
const PLACES: &[&str] = &["file", "round"];
const OFF_MAX: i64 = 1 << 26;

pub const FEATURE: Feature = Feature {
    name: "review",
    events: &["plan"],
    screens: &[ScreenDecl { name: SCREEN, src: include_str!("../../../screens/review.luau"), slot: Slot::Overlay { title: "Review", icon: "eye" } }],
    intents: INTENTS,
    act,
    on_event: Some(on_event),
    on_answer: Some(on_answer),
    standin: Some(standin::standin),
    ..Feature::EMPTY
};

pub const INTENTS: &[Spec] = &[
    d(
        "review_open",
        &[("sandbox", Arg::Str, true), ("plan", Arg::Str, true), ("source", Arg::Str, true)],
        "Opens the Review overlay on the diff of a plan's work: `sandbox` (its name), `plan` (its id), `source` (`ci`, the plan's CI branch, or `thread:<name>`, one thread's branch). Reads the review; nothing is approved or merged from there.",
    ),
    d("review_reload", &[], "Reads the open review and its open file again."),
    d("review_file", &[("path", Arg::Str, true)], "Opens one file of the review (`path`: as the left column lists it): its diff takes the centre. One file is open at a time."),
    d("review_filter", &[("text", Arg::Text, false)], "Filters the left column's files by a part of their path; give it on every edit."),
    d("review_more", &[("what", Arg::OneOf(MORE), true)], "Shows more: `files` of the left column, `lines` of the open file, `rounds` (remarks of the sent rounds)."),
    d(
        "review_remark",
        &[("kind", Arg::OneOf(KINDS), true), ("key", Arg::Str, false), ("from", Arg::Int(0, OFF_MAX), false), ("end_key", Arg::Str, false), ("to", Arg::Int(0, OFF_MAX), false), ("hunk", Arg::Int(0, 100_000), false)],
        "Starts a remark on the open file: `comment`, `unclear` or `split` on the lines selected (`key` and `from`: the first text touched and where; `end_key` and `to`: the last one and where it ends), `hunk` on a hunk (`hunk`: its index), `file` on the file. Opens the field; nothing is saved yet.",
    ),
    d("review_remark_edit", &[("remark", Arg::Str, true), ("at", Arg::OneOf(PLACES), false)], "Opens a draft's words in the field (`remark`: its id; `at`: where its card was pressed, `file` or `round`)."),
    d("review_remark_save", &[("text", Arg::Text, false)], "Saves the remark being written, or the draft being edited, with these words: a draft of the round, not sent."),
    d("review_remark_cancel", &[], "Closes the field; nothing is saved."),
    d("review_remark_drop", &[("remark", Arg::Str, true)], "Drops a draft (`remark`: its id). A sent remark cannot be dropped."),
    d("review_comment", &[("text", Arg::Text, false)], "Saves the round's general comment (empty: drops it)."),
    d("review_to", &[("to", Arg::Str, true)], "Whom the round being written is for: `lead`, or `thread:<name>`, one thread of the plan. Its drafts are readdressed, one at a time."),
    d(
        "review_send",
        &[("comment", Arg::Text, false)],
        "Send round: opens the core's confirmation listing every remark of the round, then sends them to its addressee (`comment`: the general comment's field as typed, saved first). Sending is not an approval and changes nothing else.",
    ),
    d("review_viewed", &[("path", Arg::Str, true), ("on", Arg::Bool, true)], "Marks a file viewed, or not. The daemon decides when a mark no longer holds (the file changed)."),
];

/// The review open: `(sandbox, plan, source)`.
#[derive(Debug, Clone, PartialEq)]
struct At {
    sandbox: String,
    plan: String,
    source: String,
}

impl At {
    fn path(&self) -> String {
        format!("/api/sandboxes/{}/plans/{}/review/{}", enc(&self.sandbox), enc(&self.plan), enc(&self.source))
    }
}

/// What the remark being written is on.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    Lines(Anchor),
    Hunk { index: usize, header: String },
    File,
    /// A draft's words, edited where its card was pressed.
    Edit { id: String, at: String },
}

#[derive(Debug, Clone, PartialEq)]
struct Compose {
    /// Names the words typed, which the screen keeps: the same while the
    /// person picks other lines for the remark they are writing, a new one
    /// after a save.
    seq: u64,
    kind: String,
    file: String,
    target: Target,
    /// The diff moved since the lines were picked: the words stay, the
    /// lines are to be selected again.
    stale: bool,
}

/// Drafts going to another addressee, one call at a time.
#[derive(Debug, Clone, PartialEq)]
struct Move {
    to: String,
    left: Vec<String>,
    moved: Vec<String>,
}

#[derive(Debug, Default)]
pub struct State {
    at: Option<At>,
    /// A review generation: answers of an older one are dropped.
    gen: u64,
    /// The last full read, with every later answer laid over it.
    review: J,
    loading: bool,
    /// A quiet read is in flight.
    reading: bool,
    /// The last refusal, as the daemon worded it.
    error: Option<String>,
    /// The moved head's line, kept until the next open or reload.
    notice: Option<String>,
    filter: String,
    file_pages: usize,
    open: Option<String>,
    /// The file route's answer for the open file.
    patch: J,
    patch_loading: bool,
    patch_error: Option<String>,
    line_pages: usize,
    round_pages: usize,
    compose: Option<Compose>,
    seq: u64,
    /// Whom the round being written is for.
    to: String,
    moving: Option<Move>,
    /// A save or a send is in flight.
    busy: bool,
}

crate::feat::relay::per_thread!(STATE, State);

fn act(cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
    STATE().lock().unwrap().act(cx, a)
}
fn on_answer(cx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
    STATE().lock().unwrap().on_answer(cx, call, r)
}
fn on_event(cx: &Ctx, name: &str, data: &J) -> Vec<Action> {
    STATE().lock().unwrap().on_event(cx, name, data)
}

/// A refusal's words: the daemon's `error`, else its status.
fn refusal(r: &Result<(u16, J), String>) -> Option<String> {
    match r {
        Err(e) => Some(e.clone()),
        Ok((s, v)) if !(200..300).contains(s) || v["ok"] == false => Some(v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the daemon answered {s}"))),
        _ => None,
    }
}

/// `ci`, or `thread:<name>`.
pub fn valid_source(s: &str) -> bool {
    s == "ci" || s.strip_prefix("thread:").is_some_and(valid_name)
}

/// `lead`, or `thread:<name>`.
pub fn valid_to(s: &str) -> bool {
    s == "lead" || s.strip_prefix("thread:").is_some_and(valid_name)
}

fn valid_plan(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn needs_words(kind: &str) -> bool {
    matches!(kind, "comment" | "file" | "hunk" | "global")
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

impl State {
    fn remarks(&self) -> impl Iterator<Item = &J> {
        self.review["remarks"].as_array().into_iter().flatten()
    }

    fn remark(&self, id: &str) -> Option<&J> {
        self.remarks().find(|r| r["id"] == id)
    }

    fn draft(&self, id: &str) -> Result<&J, String> {
        self.remark(id).filter(|r| r["draft"] == true).ok_or_else(|| format!("{id} is not a draft of this review"))
    }

    fn head(&self) -> &str {
        self.review["head"].as_str().unwrap_or("")
    }

    fn in_range(&self, path: &str) -> bool {
        self.review["files"].as_array().into_iter().flatten().any(|f| f["path"] == path)
    }

    fn hunks(&self) -> &[J] {
        self.patch["patch"]["hunks"].as_array().map(Vec::as_slice).unwrap_or(&[])
    }

    /// The open file's diff is the review's head's.
    fn fresh(&self) -> bool {
        self.patch["patch"]["head"].as_str().is_some_and(|h| h == self.head())
    }

    /// The drafts of the round being written: its remarks, then its
    /// general comment.
    fn round_drafts(&self) -> Vec<&J> {
        let mine = |r: &&J| r["draft"] == true && r["to"] == self.to.as_str();
        let mut v: Vec<&J> = self.remarks().filter(mine).filter(|r| r["kind"] != "global").collect();
        v.extend(self.remarks().filter(mine).filter(|r| r["kind"] == "global"));
        v
    }

    fn general(&self) -> Option<&J> {
        self.remarks().find(|r| r["draft"] == true && r["kind"] == "global" && r["to"] == self.to.as_str())
    }

    fn next_round(&self) -> u64 {
        self.review["rounds"].as_array().into_iter().flatten().filter_map(|r| r["n"].as_u64()).max().unwrap_or(0) + 1
    }

    fn call(&self, at: &At, tail: &str, body: J, what: String, tag: &str) -> Action {
        Action::Call(Call::post(format!("{}{tail}", at.path()), body, what).tag(tag).quiet())
    }

    /// Reads the review: `open` (a review just opened), `reload` (asked
    /// for) or `reread` (quiet: an event, a refusal saying the diff moved).
    fn read(&mut self, at: &At, kind: &str) -> Action {
        self.reading = true;
        Action::Call(Call::get(at.path(), format!("read the review of plan {}", at.plan)).tag(&format!("{kind}:{}", self.gen)).quiet())
    }

    fn read_file(&mut self, at: &At, path: &str) -> Action {
        self.patch_loading = true;
        self.patch_error = None;
        Action::Call(Call::get(format!("{}/file?path={}", at.path(), enc(path)), format!("read the diff of {path}")).tag(&format!("file:{}:{path}", self.gen)).quiet())
    }

    fn open_file(&mut self, at: &At, path: &str) -> Action {
        self.open = Some(path.to_string());
        self.patch = J::Null;
        self.line_pages = 1;
        self.read_file(at, path)
    }

    /// The confirmation of a send: every remark of the round, listed.
    fn confirm_send(&self, at: &At) -> Result<Action, String> {
        let drafts = self.round_drafts();
        let who = model::who(&self.to);
        if drafts.is_empty() {
            return Err(format!("No remark to send to {who}: write one first."));
        }
        let n = self.next_round();
        let call = Call::post(format!("{}/send", at.path()), json!({ "to": self.to }), format!("send review round {n} to {who}")).tag(&format!("send:{}", self.gen)).quiet();
        let what = remarks_word(drafts.len());
        Ok(Confirm::new(format!("Send round {n} to {who}?"), call)
            .line(format!("{} of plan {} go{} to {who}, as written below.", cap_first(&what), at.plan, if drafts.len() == 1 { "es" } else { "" }))
            .line("Sending is not an approval: nothing is merged, held or started. Each remark gets an answer, shown here.")
            .preview(model::preview(&drafts), false)
            .labels(&format!("Send round {n}"), "Cancel")
            .into_action())
    }

    pub fn act(&mut self, cx: &Ctx, a: &Asked) -> Result<Vec<Action>, String> {
        let mut out = vec![];
        if a.name == "review_open" {
            let (sb, plan, source) = (a.req("sandbox"), a.req("plan"), a.req("source"));
            cx.sandbox(sb).ok_or_else(|| format!("{sb} is not a sandbox sbxw knows"))?;
            if !valid_plan(plan) {
                return Err("that is not a plan's id".into());
            }
            if !valid_source(source) {
                return Err("a review is of `ci` or of `thread:<name>`".into());
            }
            let at = At { sandbox: sb.into(), plan: plan.into(), source: source.into() };
            *self = State { at: Some(at.clone()), gen: self.gen + 1, seq: self.seq, loading: true, file_pages: 1, line_pages: 1, round_pages: 1, to: "lead".into(), ..State::default() };
            out.push(Action::OpenPanel(SCREEN.into()));
            out.push(self.read(&at, "open"));
            out.push(self.ui(cx));
            return Ok(out);
        }
        let at = self.at.clone().ok_or("No review is open: open one from a plan.")?;
        match a.name {
            "review_reload" => {
                self.loading = true;
                self.error = None;
                self.notice = None;
                out.push(self.read(&at, "reload"));
            }
            "review_file" => {
                let path = a.req("path");
                if !self.in_range(path) {
                    return Err(format!("{path} is not a file of this review"));
                }
                if self.open.as_deref() != Some(path) {
                    out.push(self.open_file(&at, path));
                }
            }
            "review_filter" => {
                self.filter = a.s("text").unwrap_or("").to_string();
                self.file_pages = 1;
            }
            "review_more" => match a.req("what") {
                "files" => self.file_pages += 1,
                "lines" => self.line_pages += 1,
                _ => self.round_pages += 1,
            },
            "review_remark" => {
                let kind = a.req("kind");
                let file = self.open.clone().ok_or("Open a file first.")?;
                if !self.fresh() {
                    return Err("The diff moved: it is being read again. Select the lines again once it shows.".into());
                }
                let target = match kind {
                    "file" => Target::File,
                    "hunk" => {
                        let i = a.i("hunk").ok_or("which hunk?")? as usize;
                        let h = self.hunks().get(i).ok_or("that hunk is not in the file shown")?;
                        Target::Hunk { index: i, header: h["header"].as_str().unwrap_or("").to_string() }
                    }
                    _ => {
                        let (key, end_key) = (a.s("key").unwrap_or(""), a.s("end_key").unwrap_or(""));
                        let (from, to) = (a.i("from").unwrap_or(0) as usize, a.i("to").unwrap_or(0) as usize);
                        Target::Lines(model::anchor(self.hunks(), key, from, end_key, to)?)
                    }
                };
                // The words typed so far stay with the remark being written.
                let seq = match &self.compose {
                    Some(c) if !matches!(c.target, Target::Edit { .. }) => c.seq,
                    _ => {
                        self.seq += 1;
                        self.seq
                    }
                };
                self.compose = Some(Compose { seq, kind: kind.into(), file, target, stale: false });
                out.push(Action::Focus(FIELD.into()));
            }
            "review_remark_edit" => {
                let id = a.req("remark");
                let r = self.draft(id)?;
                let (kind, file) = (r["kind"].as_str().unwrap_or("comment").to_string(), r["file"].as_str().unwrap_or("").to_string());
                self.seq += 1;
                self.compose = Some(Compose { seq: self.seq, kind, file, target: Target::Edit { id: id.into(), at: a.s("at").unwrap_or("round").into() }, stale: false });
                out.push(Action::Focus(FIELD.into()));
            }
            "review_remark_cancel" => self.compose = None,
            "review_remark_save" => {
                let c = self.compose.clone().ok_or("No remark is being written.")?;
                let text = a.s("text").unwrap_or("").trim();
                if text.chars().count() > REMARK_MAX {
                    return Err(format!("A remark holds {REMARK_MAX} characters at most: shorten it."));
                }
                if self.busy {
                    return Err("The last remark is still being saved.".into());
                }
                if needs_words(&c.kind) && text.is_empty() {
                    return Err("Write the remark first.".into());
                }
                let call = match &c.target {
                    Target::Edit { id, .. } => {
                        self.draft(id)?;
                        self.call(&at, &format!("/remarks/{}", enc(id)), json!({ "text": text }), format!("save remark {id}"), &format!("edit:{}:{id}", self.gen))
                    }
                    target => {
                        if c.stale || !self.fresh() {
                            return Err("The diff moved since this remark was started: select the lines again, your words are kept.".into());
                        }
                        let mut body = json!({ "kind": c.kind, "file": c.file, "text": text, "to": self.to, "head": self.head() });
                        match target {
                            Target::Lines(an) => {
                                body["side"] = an.side.into();
                                body["lines"] = json!([an.from, an.to]);
                                body["quote"] = an.quote.clone().into();
                                body["hunk"] = an.header.clone().into();
                            }
                            Target::Hunk { header, .. } => body["hunk"] = header.clone().into(),
                            _ => {}
                        }
                        self.call(&at, "/remarks", body, format!("save a remark on {}", c.file), &format!("draft:{}:{}", self.gen, c.seq))
                    }
                };
                self.busy = true;
                out.push(call);
            }
            "review_remark_drop" => {
                let id = a.req("remark");
                self.draft(id)?;
                out.push(self.call(&at, &format!("/remarks/{}/drop", enc(id)), json!({}), format!("drop remark {id}"), &format!("drop:{}:{id}", self.gen)));
            }
            "review_comment" => {
                let text = a.s("text").unwrap_or("").trim();
                if text.chars().count() > REMARK_MAX {
                    return Err(format!("A comment holds {REMARK_MAX} characters at most: shorten it."));
                }
                let saved = self.general().map(|g| (g["id"].as_str().unwrap_or("").to_string(), g["text"].as_str().unwrap_or("").to_string()));
                match saved {
                    Some((_, t)) if t == text => {}
                    Some((id, _)) if text.is_empty() => out.push(self.call(&at, &format!("/remarks/{}/drop", enc(&id)), json!({}), "drop the general comment".into(), &format!("drop:{}:{id}", self.gen))),
                    None if text.is_empty() => {}
                    _ => out.push(self.comment_call(&at, text, "comment")),
                }
            }
            "review_to" => {
                let to = a.req("to");
                if !valid_to(to) {
                    return Err("a round goes to `lead` or to `thread:<name>`".into());
                }
                if let Some(t) = to.strip_prefix("thread:") {
                    let threads = plan_of(cx.data, &at.plan).and_then(|p| p["threads"].as_array());
                    if threads.is_some_and(|ts| !ts.iter().any(|x| x["name"] == t)) {
                        return Err(format!("{t} is not a thread of plan {}", at.plan));
                    }
                }
                if self.moving.is_some() {
                    return Err("The round is being readdressed: wait for it.".into());
                }
                if to != self.to {
                    let ids: Vec<String> = self.round_drafts().iter().filter_map(|r| r["id"].as_str().map(str::to_string)).collect();
                    if ids.is_empty() {
                        self.to = to.into();
                    } else {
                        self.moving = Some(Move { to: to.into(), left: ids, moved: vec![] });
                        out.extend(self.move_next(&at));
                    }
                }
            }
            "review_send" => {
                if self.moving.is_some() || self.busy {
                    return Err("The round is still being saved: wait for it.".into());
                }
                let typed = a.s("comment").map(str::trim).unwrap_or("");
                if typed.chars().count() > REMARK_MAX {
                    return Err(format!("A comment holds {REMARK_MAX} characters at most: shorten it."));
                }
                let saved = self.general().and_then(|g| g["text"].as_str()).unwrap_or("");
                if !typed.is_empty() && typed != saved {
                    // The general comment as the field holds it, saved first:
                    // the confirmation lists it once the daemon has it.
                    self.busy = true;
                    out.push(self.comment_call(&at, typed, "comment-send"));
                } else {
                    out.push(self.confirm_send(&at)?);
                }
            }
            "review_viewed" => {
                let path = a.req("path");
                if !self.in_range(path) {
                    return Err(format!("{path} is not a file of this review"));
                }
                let on = a.b("on").unwrap_or(true);
                out.push(self.call(&at, "/viewed", json!({ "path": path, "head": self.head(), "viewed": on }), format!("mark {path} {}", if on { "viewed" } else { "not viewed" }), &format!("viewed:{}:{path}", self.gen)));
            }
            other => return Err(format!("{other}: not a review intent")),
        }
        out.push(self.ui(cx));
        Ok(out)
    }

    fn comment_call(&self, at: &At, text: &str, tag: &str) -> Action {
        self.call(at, "/remarks", json!({ "kind": "global", "text": text, "to": self.to, "head": self.head() }), "save the general comment".into(), &format!("{tag}:{}", self.gen))
    }

    /// The next draft of a move, readdressed; the round is the new
    /// addressee's once every one moved.
    fn move_next(&mut self, at: &At) -> Vec<Action> {
        let Some(m) = &mut self.moving else { return vec![] };
        if m.left.is_empty() {
            self.to = m.to.clone();
            self.moving = None;
            return vec![];
        }
        let (id, to) = (m.left[0].clone(), m.to.clone());
        vec![self.call(at, &format!("/remarks/{}", enc(&id)), json!({ "to": to }), format!("address remark {id} to {}", model::who(&to)), &format!("move:{}:{id}", self.gen))]
    }

    /// A plan changed: the open review is read again, quietly, while its
    /// overlay shows. The file open, the field and the words typed stay.
    pub fn on_event(&mut self, cx: &Ctx, name: &str, data: &J) -> Vec<Action> {
        let Some(at) = self.at.clone() else { return vec![] };
        let shown = cx.get("app")["overlay"]["screen"] == SCREEN;
        if name != "plan" || data["id"] != at.plan.as_str() || !shown || self.reading || self.loading {
            return vec![];
        }
        vec![self.read(&at, "reread")]
    }

    pub fn on_answer(&mut self, cx: &Ctx, call: &Call, r: Result<(u16, J), String>) -> Vec<Action> {
        let Some((kind, rest)) = call.tag.split_once(':') else { return vec![] };
        let (gen, rest) = rest.split_once(':').unwrap_or((rest, ""));
        let Some(at) = self.at.clone() else { return vec![] };
        if gen != self.gen.to_string() {
            return vec![];
        }
        let err = refusal(&r);
        // The head is not the review's any more: the review is read again.
        let moved = matches!(&r, Ok((409, _)));
        let body = r.map(|(_, b)| b).unwrap_or(J::Null);
        let mut out = vec![];
        match kind {
            "open" | "reload" | "reread" => {
                self.loading = false;
                self.reading = false;
                match err {
                    Some(e) => {
                        // A quiet read that failed says nothing over what shows.
                        if kind != "reread" || self.review.is_null() {
                            self.error = Some(e.clone());
                            out.push(Action::error(format!("{}: {e}", call.what)));
                        }
                    }
                    None => out.extend(self.took_review(&at, kind, &body["review"])),
                }
            }
            "file" => {
                if self.open.as_deref() != Some(rest) {
                    return vec![];
                }
                self.patch_loading = false;
                match err {
                    Some(e) => {
                        self.patch = J::Null;
                        self.patch_error = Some(e);
                    }
                    None => {
                        self.patch = body;
                        self.patch_error = None;
                        // Drawn from another head than the review's: the review moved.
                        if !self.fresh() && !self.reading {
                            out.push(self.read(&at, "reread"));
                        }
                    }
                }
            }
            "draft" | "edit" | "drop" | "comment" | "comment-send" | "send" | "viewed" => {
                if matches!(kind, "draft" | "edit" | "comment-send" | "send") {
                    self.busy = false;
                }
                match err {
                    Some(e) => {
                        self.error = Some(e.clone());
                        out.push(Action::error(format!("{}: {e}", call.what)));
                        if moved && !self.reading {
                            out.push(self.read(&at, "reread"));
                        }
                    }
                    None => {
                        self.error = None;
                        model::merge_light(&mut self.review, &body["review"]);
                        match kind {
                            "draft" => {
                                if self.compose.as_ref().is_some_and(|c| c.seq.to_string() == rest) {
                                    self.compose = None;
                                }
                            }
                            "edit" => {
                                if self.compose.as_ref().is_some_and(|c| matches!(&c.target, Target::Edit { id, .. } if id == rest)) {
                                    self.compose = None;
                                }
                            }
                            "drop" => {
                                if self.compose.as_ref().is_some_and(|c| matches!(&c.target, Target::Edit { id, .. } if id == rest)) {
                                    self.compose = None;
                                }
                            }
                            "comment-send" => match self.confirm_send(&at) {
                                Ok(c) => out.push(c),
                                Err(e) => out.push(Action::error(e)),
                            },
                            "send" => {
                                let n = body["round"].as_u64().unwrap_or(0);
                                out.push(Action::notice(format!("Round {n} sent to {}", model::who(&self.to))));
                            }
                            _ => {}
                        }
                    }
                }
            }
            "move" => {
                let Some(m) = &mut self.moving else { return vec![] };
                match err {
                    None => {
                        model::merge_light(&mut self.review, &body["review"]);
                        if !m.left.is_empty() {
                            let id = m.left.remove(0);
                            m.moved.push(id);
                        }
                        out.extend(self.move_next(&at));
                    }
                    Some(e) => {
                        // A round half moved is never shown as moved: it stays
                        // the old addressee's, and the overlay says which
                        // remarks stayed and which went.
                        let (stayed, went, to) = (m.left.join(", "), m.moved.join(", "), model::who(&m.to));
                        let old = model::who(&self.to);
                        let mut words = format!("{e}. Still addressed to {old}: {stayed}.");
                        if !went.is_empty() {
                            words += &format!(" Already addressed to {to}: {went} (listed apart, below the round).");
                        }
                        self.moving = None;
                        self.error = Some(words.clone());
                        out.push(Action::error(words));
                        if !self.reading {
                            out.push(self.read(&at, "reread"));
                        }
                    }
                }
            }
            _ => return vec![],
        }
        out.push(self.ui(cx));
        out
    }

    /// A full read arrived. A first open shows the first file and takes
    /// the drafts' addressee; a later read keeps the open file, the field
    /// and the words, and reads the file again when the head moved.
    fn took_review(&mut self, at: &At, kind: &str, review: &J) -> Vec<Action> {
        let mut out = vec![];
        let old_head = self.head().to_string();
        self.review = review.clone();
        if kind != "reread" {
            self.error = None;
        }
        if let Some(l) = review["reanchored"]["line"].as_str() {
            self.notice = Some(l.to_string());
        }
        if kind == "open" {
            let to = self.remarks().find(|r| r["draft"] == true).and_then(|r| r["to"].as_str()).filter(|t| valid_to(t)).map(str::to_string);
            if let Some(to) = to {
                self.to = to;
            }
        }
        if review["unavailable"].is_string() {
            return out;
        }
        let head_moved = old_head != self.head();
        if head_moved {
            if let Some(c) = &mut self.compose {
                if !matches!(c.target, Target::Edit { .. }) {
                    c.stale = true;
                }
            }
        }
        match self.open.clone() {
            Some(path) if head_moved || kind == "reload" => out.push(self.read_file(at, &path)),
            Some(_) => {}
            None if kind == "open" => {
                let first = model::order(&model::left(&self.review, "", None)).into_iter().next();
                if let Some(p) = first {
                    out.push(self.open_file(at, &p));
                }
            }
            None => {}
        }
        out
    }

    fn ui(&self, cx: &Ctx) -> Action {
        Action::Set { key: UI.into(), value: self.view(cx) }
    }

    /// What the screen draws (`data.review_ui`).
    pub fn view(&self, cx: &Ctx) -> J {
        let Some(at) = &self.at else { return json!({}) };
        let r = &self.review;
        let unavailable = r["unavailable"].as_str();
        let loaded = r.is_object();

        // The left column, paged across its groups.
        let mut groups = if unavailable.is_some() { vec![] } else { model::left(r, &self.filter, self.open.as_deref()) };
        let total: usize = groups.iter().map(|g| g["files"].as_array().map_or(0, Vec::len)).sum();
        let mut room = FILES_PAGE * self.file_pages.max(1);
        for g in groups.iter_mut() {
            if let Some(f) = g["files"].as_array_mut() {
                f.truncate(room);
                room -= f.len();
            }
        }
        groups.retain(|g| g["files"].as_array().is_some_and(|f| !f.is_empty()));
        let shown = total.min(FILES_PAGE * self.file_pages.max(1));
        let files_count = json!({ "total": total, "shown": shown, "more": FILES_PAGE.min(total - shown), "label": if shown < total { format!("{total} files, showing {shown}") } else { String::new() } });
        let all_files = r["files"].as_array().map_or(0, Vec::len);
        let files_more = r["files_more"].as_u64().unwrap_or(0);

        // The round being written, and the drafts to others, apart.
        let drafts = self.round_drafts();
        let general = self.general();
        let mut others: BTreeMap<String, Vec<J>> = BTreeMap::new();
        for x in self.remarks().filter(|x| x["draft"] == true && x["to"] != self.to.as_str()) {
            others.entry(x["to"].as_str().unwrap_or("lead").to_string()).or_default().push(model::card(x));
        }
        let n = self.next_round();
        let who = model::who(&self.to);
        let round = json!({
            "n": n, "key": format!("{n}:{}", self.to), "to": self.to, "to_label": who,
            "drafts": drafts.iter().filter(|x| x["kind"] != "global").map(|x| model::card(x)).collect::<Vec<J>>(),
            "general": general.map_or(J::Null, |g| json!({ "id": g["id"], "text": g["text"].as_str().unwrap_or("") })),
            "count": drafts.len(),
            "count_label": if drafts.is_empty() { "no remark yet".to_string() } else { format!("{}, not sent", remarks_word(drafts.len())) },
            "send_label": format!("Send round {n} to {who}"),
            "others": others.into_iter().map(|(to, cards)| json!({ "to": to, "to_label": model::who(&to), "cards": cards })).collect::<Vec<J>>(),
            "moving": self.moving.is_some(),
        });
        let mut to_items = vec![json!({ "id": "lead", "label": "The lead" })];
        for t in plan_of(cx.data, &at.plan).and_then(|p| p["threads"].as_array()).into_iter().flatten().filter_map(|t| t["name"].as_str()) {
            to_items.push(json!({ "id": format!("thread:{t}"), "label": t }));
        }
        if !to_items.iter().any(|i| i["id"] == self.to.as_str()) {
            to_items.push(json!({ "id": self.to, "label": who }));
        }

        // The sent rounds, newest first, their remarks paged.
        let now = crate::feat::files::view::now_secs();
        let mut room = CARDS_PAGE * self.round_pages.max(1);
        let (mut sent_total, mut sent_shown) = (0, 0);
        let mut rounds: Vec<J> = vec![];
        let mut list: Vec<&J> = r["rounds"].as_array().into_iter().flatten().collect();
        list.sort_by_key(|x| std::cmp::Reverse(x["n"].as_u64().unwrap_or(0)));
        for x in list {
            let of: Vec<&J> = self.remarks().filter(|m| m["draft"] != true && m["round"] == x["n"]).collect();
            let answered = of.iter().filter(|m| m["outcome"].is_object()).count();
            sent_total += of.len();
            let cards: Vec<J> = of.iter().take(room).map(|m| model::card(m)).collect();
            room -= cards.len();
            sent_shown += cards.len();
            let sent_s = x["sent_ms"].as_u64().unwrap_or(0) / 1000;
            rounds.push(json!({
                "n": x["n"], "to_label": model::who(x["to"].as_str().unwrap_or("lead")),
                "line": format!("{} · {answered} answered", remarks_word(of.len())),
                "when": if sent_s > 0 { crate::feat::files::view::ago(sent_s, now) } else { String::new() },
                "head": short(x["head"].as_str().unwrap_or("")), "cards": cards,
            }));
        }
        let rounds_count = json!({ "total": sent_total, "shown": sent_shown, "more": CARDS_PAGE.min(sent_total - sent_shown), "label": if sent_shown < sent_total { format!("{sent_total} remarks, showing {sent_shown}") } else { String::new() } });

        let compose = self.compose.as_ref().map_or(J::Null, |c| self.compose_view(c));
        let title = plan_of(cx.data, &at.plan).and_then(|p| p["title"].as_str()).unwrap_or("");
        json!({
            "at": { "sandbox": at.sandbox, "plan": at.plan, "source": at.source },
            "label": r["label"], "plan_title": title, "head": short(self.head()),
            "loading": self.loading, "loaded": loaded, "error": self.error, "notice": self.notice,
            "unavailable": unavailable,
            "empty": loaded && unavailable.is_none() && all_files == 0,
            "filter": self.filter, "groups": groups, "files_count": files_count,
            "chapters": r["chapters"].as_array().is_some_and(|c| !c.is_empty()),
            "files_more": if files_more > 0 { format!("{files_more} more file{} not listed: the range is too long to list whole.", if files_more == 1 { "" } else { "s" }) } else { String::new() },
            "progress": r["progress"],
            "file": if unavailable.is_some() { J::Null } else { self.file_view() },
            "compose": compose, "round": round, "to_items": to_items,
            "rounds": rounds, "rounds_count": rounds_count,
            "counts": r["counts"], "round_line": r["round_line"], "unanswered_line": r["unanswered_line"],
            "busy": self.busy,
        })
    }

    /// The field: what it is on (the side and lines it is really anchored
    /// on, said before the remark is saved) and what it needs.
    fn compose_view(&self, c: &Compose) -> J {
        let (label, _) = model::kind_label(&c.kind);
        let (place, lines, dropped, edit, at, initial) = match &c.target {
            Target::Lines(a) => {
                let dropped = match (a.dropped, a.side) {
                    (0, _) => String::new(),
                    (n, "new") => format!("{n} removed line{} of the selection left out: a remark is on one side.", if n == 1 { "" } else { "s" }),
                    (n, _) => format!("{n} added line{} of the selection left out: a remark is on one side.", if n == 1 { "" } else { "s" }),
                };
                (format!("{} · {}", c.file, model::lines_label(a.side, a.from, a.to)), model::lines_label(a.side, a.from, a.to), dropped, J::Null, "file", String::new())
            }
            Target::Hunk { header, .. } => (format!("{} · {}", c.file, model::header_core(header)), String::new(), String::new(), J::Null, "file", String::new()),
            Target::File => (c.file.clone(), String::new(), String::new(), J::Null, "file", String::new()),
            Target::Edit { id, at } => {
                let r = self.remark(id);
                (r.map(model::where_label).unwrap_or_default(), String::new(), String::new(), json!(id), at.as_str(), r.and_then(|r| r["text"].as_str()).unwrap_or("").to_string())
            }
        };
        json!({
            "seq": c.seq, "kind": c.kind, "kind_label": label, "file": c.file, "where": place, "lines": lines, "dropped": dropped,
            "edit": edit, "at": at, "initial": initial, "needs_words": needs_words(&c.kind), "stale": c.stale,
            "to_label": model::who(&self.to), "max": REMARK_MAX,
        })
    }

    /// The open file: its header, its hunks as groups of lines with the
    /// remarks under their lines, what is said in words when no line shows.
    fn file_view(&self) -> J {
        let Some(path) = self.open.as_deref() else { return J::Null };
        let r = &self.review;
        let patch = &self.patch["patch"];
        let listed = r["files"].as_array().into_iter().flatten().find(|f| f["path"] == path);
        let per = model::remarks_per_file(r);
        let mut v = match listed {
            Some(f) => model::file_row(f, Some(path), &per),
            None => json!({ "path": path, "label": path, "status": "", "viewed": false }),
        };
        v["loading"] = (self.patch_loading && !patch.is_object()).into();
        v["error"] = self.patch_error.clone().map_or(J::Null, J::String);
        v["stale"] = (patch.is_object() && !self.fresh()).into();
        v["listed"] = listed.is_some().into();
        if !patch.is_object() {
            return v;
        }
        let hunks = self.hunks();
        let w = model::number_width(hunks);

        // Where each remark of the file shows.
        let mut by_line: BTreeMap<(usize, usize), Vec<J>> = BTreeMap::new();
        let mut by_hunk: BTreeMap<usize, Vec<J>> = BTreeMap::new();
        let mut tones: BTreeMap<usize, Vec<(usize, usize, &str)>> = BTreeMap::new();
        let (mut on_file, mut apart) = (vec![], vec![]);
        for x in self.remarks().filter(|x| x["file"] == path) {
            let c = model::card(x);
            match model::place(x, hunks) {
                model::Place::Lines { hunk, first, after } => {
                    // A draft amber, a sent one blue, whatever its answer: a
                    // green or red mark over the diff's own green and red
                    // would read as added or removed. The card says the outcome.
                    let tone = if model::state_of(x) == "draft" { "amber" } else { "blue" };
                    tones.entry(hunk).or_default().push((first, after, tone));
                    by_line.entry((hunk, after)).or_default().push(c);
                }
                model::Place::Hunk(h) => by_hunk.entry(h).or_default().push(c),
                model::Place::File => on_file.push(c),
                model::Place::Apart => apart.push(c),
            }
        }
        // The field, when the remark being written is on this file.
        let (mut field_line, mut field_hunk, mut field_file) = (None, None, false);
        if let Some(c) = self.compose.as_ref().filter(|c| c.file == path) {
            match &c.target {
                Target::Lines(a) if !c.stale => {
                    field_line = Some((a.hunk, a.after));
                    tones.entry(a.hunk).or_default().push((a.first, a.after, "neutral"));
                }
                Target::Hunk { index, header } if !c.stale && hunks.get(*index).is_some_and(|h| h["header"] == header.as_str()) => field_hunk = Some(*index),
                Target::Edit { .. } => {}
                // On the file, or its place is gone: under the file's header.
                _ => field_file = true,
            }
        }

        let total_lines: usize = hunks.iter().map(|h| h["lines"].as_array().map_or(0, Vec::len)).sum();
        let mut room = LINES_PAGE * self.line_pages.max(1);
        let (mut drawn, mut shown_lines, mut capped) = (0usize, 0usize, false);
        let mut out = vec![];
        for (h, hunk) in hunks.iter().enumerate() {
            if room == 0 || capped {
                break;
            }
            let lines = hunk["lines"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let take = lines.len().min(room);
            let mut breaks: BTreeSet<usize> = by_line.keys().filter(|(x, _)| *x == h).map(|(_, a)| *a).collect();
            breaks.extend(field_line.filter(|(x, _)| *x == h).map(|(_, a)| a));
            breaks.extend((GROUP_LINES - 1..take).step_by(GROUP_LINES));
            let part = json!({ "lines": lines[..take] });
            let mut gs = model::groups(&part, &breaks, w);
            if drawn + gs.len() > GROUPS_MAX {
                gs.truncate(GROUPS_MAX.saturating_sub(drawn));
                capped = true;
            }
            let taken = gs.last().map_or(0, |g| model::last_line(g) + 1);
            for g in gs.iter_mut() {
                let (first, last) = (g["first"].as_u64().unwrap_or(0) as usize, model::last_line(g));
                g["key"] = model::line_key(h, first).into();
                g["cards"] = by_line.remove(&(h, last)).unwrap_or_default().into();
                g["compose"] = (field_line == Some((h, last))).into();
                if let Some(t) = tones.get(&h).filter(|t| t.iter().any(|(a, b, _)| *a <= last && first <= *b)) {
                    g["tones"] = (first..=last).map(|i| t.iter().rev().find(|(a, b, _)| (*a..=*b).contains(&i)).map_or("", |x| x.2)).collect::<Vec<&str>>().into();
                }
            }
            drawn += gs.len();
            shown_lines += taken;
            room -= take;
            out.push(json!({
                "i": h, "header": hunk["header"].as_str().unwrap_or(""), "groups": gs,
                "cards": by_hunk.remove(&h).unwrap_or_default(), "compose": field_hunk == Some(h),
            }));
        }
        let left = total_lines - shown_lines;
        v["hunks"] = out.into();
        v["lines_count"] = json!({
            "total": total_lines, "shown": shown_lines, "more": if capped { 0 } else { LINES_PAGE.min(left) },
            "label": if left > 0 { format!("{total_lines} lines, showing {shown_lines}") } else { String::new() },
        });
        v["capped"] = if capped { format!("The rest of this file is not drawn here: {left} more lines. Read it in a terminal with git diff.").into() } else { J::Null };
        v["words"] = model::no_hunks_words(patch).map_or(J::Null, J::String);
        v["cards"] = on_file.into();
        v["compose"] = field_file.into();
        v["apart"] = apart.into();
        v
    }
}

#[cfg(test)]
mod tests;
