//! The stand-in daemon's thread, plan and lead routes (`src/bin/standin.rs`
//! and fixture daemons): answers from the fixture's `daemon` object, changed
//! as `crates/daemon/src/svc/plans.rs` would change it, with the daemon's
//! own refusals word for word (the session ceiling, claims at a shared
//! merge, uncommitted files at a close).
//!
//! Fixture keys, each one route's answer: `sessions`, `threads` (by
//! sandbox), `plans`, `leads`, `models`, `board` (by sandbox), plus:
//! * `repos_of` / `worktrees_of`: sandbox → `GET .../repos` / `.../worktrees`;
//! * `thread_status_of`: sandbox → thread → `GET .../threads/:t`'s `status`
//!   (default: a clean worktree with its branch);
//! * `remote_of`: `"sandbox/thread"` → `{login, active}` (default `full`, off);
//! * `standin_lead_plan`: a plan (`summary`, `threads`, `variant`,
//!   `justification`) the lead proposes, pending, when Team mode is turned on;
//! * `standin_plan_steps`: true: each `GET /api/plans` moves an approved
//!   plan one step (its threads starting, working, done with a report), then
//!   the lead proposes the merge (`standin_merge_note`); one step per
//!   `standin_plan_step_ms` at most (default 1200, 0 in tests);
//! * `standin_merge_fail`: the thread whose merge stops at a conflict, once
//!   (the retry after it merges);
//! * `standin_close_refuse`: threads a merge cannot close (their worktree is busy).
//! * `standin_ci_fail`: a CI plan's run fails, once: `"conflict"` (its last
//!   thread conflicts while the CI branch is built) or `"tests"` (the
//!   battery fails twice on the tip).
//!
//! A CI plan (split, with `approved_tests`) is merged as the daemon merges it
//! (`crates/core/src/plans/ci.rs`): the proposal is `ci_building`, the next
//! steps `ci_testing`, then `merged_ci` or `ci_failed`; a click in `merged_ci`
//! fast-forwards to `merged`, a click in any other CI state is refused with
//! `why_not`. Every plan the stand-in changes carries `merge_status` as the
//! daemon adds it ([`merge_status`], ported word for word).
//!
//! Batches (`crates/core/src/plans/batch.rs`, the daemon's
//! `svc/plans_batch.rs`): the fixture key `batches` (sandbox → `{ok,
//! batches}`) is `GET /api/sandboxes/:name/batches` as the daemon answers it
//! (open batches only, each with `status`, `plans`, `tests` counts, `jobs`).
//! `standin_plan_steps` also steps an open batch: building, testing, then
//! passed or failed; `standin_batch_fail` makes one run fail, once:
//! `"tests"` (two attempts, two failing tests named, one of them passing
//! alone and attributed, the other failing alone and not) or `"conflict"`
//! (its last thread conflicts). `POST /api/batches/:id/merge` merges every
//! member at once in `passed` (`standin_batch_refuse`: the click refused
//! once with that reason, the batch stays passed with `click_refused`), else
//! is refused with the status's `why_not`; `POST /api/batches/:id/abandon`
//! as the core's `abandon_batch`. A batch over (merged, abandoned) leaves
//! the list, as the daemon's view lists open ones only. Every change sets
//! the batch's `status` ([`batch_status`]) and each member's
//! `merge_status` ([`member_status`]), ported word for word, and publishes
//! the members as `plan` events (the daemon writes a batch with its plans).
//!
//! Abandon merge (`/api/plans/{id}/merge/abandon`) answers as the daemon:
//! a merge proposed or failed becomes abandoned; anything else is refused.
//!
//! The plan review (T-57, `.sbxw-artifacts/reports/t57-daemon-contract.md`):
//! `GET /api/plans/{id}/review` built from the plan's review fields as the
//! daemon's `review_json`; remarks drafted, edited, dropped and sent as a
//! round (`changes_asked`), an approval's `note`, with the core's refusals
//! word for word. The diff between two versions is the fixture's
//! (`standin_diffs`: plan id → `"<from>-<to>"` → the daemon's `VersionDiff`
//! with its `line`): the stand-in does not compute one.

use crate::feat::{match_path, Standin};
use serde_json::{json, Value as J};

fn ok(v: J) -> Option<(u16, J)> {
    let mut b = json!({ "ok": true });
    if let (Some(o), J::Object(x)) = (b.as_object_mut(), v) {
        o.extend(x);
    }
    Some((200, b))
}

fn refuse(code: u16, msg: impl Into<String>) -> Option<(u16, J)> {
    Some((code, json!({ "ok": false, "error": msg.into() })))
}

use crate::feat::now_ms;

fn view<'a>(data: &'a mut J, sb: &str) -> &'a mut J {
    if !data["threads"].is_object() {
        data["threads"] = json!({});
    }
    let v = &mut data["threads"][sb];
    if !v.is_object() {
        *v = json!({ "ok": true, "threads": [], "open": 1, "max": 5 });
    }
    if !v["threads"].is_array() {
        v["threads"] = json!([]);
    }
    v
}

fn plans(data: &mut J) -> &mut Vec<J> {
    if !data["plans"].is_array() {
        data["plans"] = json!([]);
    }
    data["plans"].as_array_mut().unwrap()
}

fn plan_index(data: &J, id: &str) -> Option<usize> {
    data["plans"].as_array()?.iter().position(|p| p["id"] == id)
}

/// Starts a thread's session, as `launch_thread` does: listed open, counted.
fn launch(data: &mut J, sb: &str, name: &str, kind: &str, model: Option<&str>, effort: Option<&str>, repo: Option<&str>) {
    let v = view(data, sb);
    let list = v["threads"].as_array_mut().unwrap();
    match list.iter_mut().find(|t| t["name"] == name) {
        Some(t) if t["open"] == true => return,
        Some(t) => t["open"] = json!(true),
        None => list.push(json!({ "name": name, "open": true, "repo": repo.unwrap_or(""), "model": model, "effort": effort, "worktree": kind })),
    }
    v["open"] = json!(v["open"].as_u64().unwrap_or(1) + 1);
}

fn forget(data: &mut J, sb: &str, name: &str) {
    let v = view(data, sb);
    let list = v["threads"].as_array_mut().unwrap();
    if let Some(i) = list.iter().position(|t| t["name"] == name) {
        let t = list.remove(i);
        if t["open"] == true {
            v["open"] = json!(v["open"].as_u64().unwrap_or(1).saturating_sub(1).max(1));
        }
    }
    if let Some(s) = data["sessions"].as_array_mut() {
        s.retain(|i| !(i["sandbox"] == sb && i["thread"] == name));
    }
}

pub fn answer(st: &mut Standin, method: &str, path: &str, body: &J) -> Option<(u16, J)> {
    let p = path.split('?').next().unwrap_or(path);
    let cap = |pat: &str| match_path(pat, p).map(|c| c.into_iter().map(|(_, v)| v).collect::<Vec<_>>());
    match method {
        // The stand-in's /ws opened a thread's session (`src/bin/standin.rs`):
        // recorded as the daemon does on its first open, with its repo,
        // model and kind.
        "OPEN" => {
            let q = |k: &str| crate::feat::query(path, k);
            let (Some(sb), Some(t)) = (q("sandbox"), q("thread")) else { return Some((400, J::Null)) };
            let kind = if q("checkout").as_deref() == Some("1") { "same" } else { "own" };
            launch(st.data, &sb, &t, kind, q("model").as_deref(), None, q("repo").as_deref());
            if !st.data["sessions"].is_array() {
                st.data["sessions"] = json!([]);
            }
            let info = json!({ "sandbox": sb, "mode": "claude", "state": "idle", "agent": "claude", "started_ms": now_ms(), "thread": t, "origin": "tty", "answerable": false, "ts": now_ms() });
            st.data["sessions"].as_array_mut().unwrap().push(info.clone());
            (st.publish)("session", info);
            Some((200, J::Null))
        }
        "GET" => {
            if p == "/api/plans" && st.data["standin_plan_steps"] == true {
                step_plans(st);
                return Some((200, st.data["plans"].clone()));
            }
            if let Some(c) = cap("/api/plans/{id}/review") {
                return match review_json(st.data, &c[0]) {
                    Some(r) => ok(json!({ "review": r })),
                    None => refuse(404, format!("no plan '{}'", c[0])),
                };
            }
            if let Some(c) = cap("/api/plans/{id}/diff") {
                let q = |k: &str| crate::feat::query(path, k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                let (from, to) = (q("from"), q("to"));
                if from >= to {
                    return refuse(400, format!("compare an older version to a newer one, not v{from} to v{to}"));
                }
                let d = &st.data["standin_diffs"][&c[0]][format!("{from}-{to}")];
                return if d.is_object() { ok(json!({ "diff": d })) } else { refuse(400, format!("plan {} has no version {to}", c[0])) };
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/repos") {
                let v = st.data["repos_of"][&c[0]].clone();
                return Some((200, if v.is_object() { v } else { json!({ "ok": true, "workspace": "/work", "repos": [{ "path": "", "branch": "main", "dirty": 0, "ahead": 0, "behind": 0, "detached": false }] }) }));
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/worktrees") {
                let v = st.data["worktrees_of"][&c[0]].clone();
                return Some(if v.is_object() { (if v["ok"] == false { 404 } else { 200 }, v) } else { (200, json!({ "ok": true, "workspace": "/work", "repos": [] })) });
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/remote-control") {
                let t = crate::feat::query(path, "thread").unwrap_or_default();
                let v = &st.data["remote_of"][format!("{}/{t}", c[0])];
                return ok(json!({ "login": v["login"].as_str().unwrap_or("full"), "active": v["active"] == true, "advice": null }));
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/threads/{thread}") {
                let (sb, t) = (&c[0], &c[1]);
                let kind = st.data["threads"][sb]["threads"].as_array().and_then(|a| a.iter().find(|x| x["name"] == t.as_str())).map(|x| x["worktree"].as_str().unwrap_or("own").to_string());
                let Some(kind) = kind else { return refuse(404, format!("no thread '{t}' of '{sb}'")) };
                if kind == "same" {
                    return ok(json!({ "status": { "worktree": "/work", "branch": "", "base": "", "has_branch": false, "dirty": 0, "ahead": 0, "same_worktree": true } }));
                }
                if kind == "team" {
                    let plan = st.data["plans"].as_array().and_then(|a| a.iter().find(|p| p["sandbox"] == sb.as_str() && p["threads"].as_array().is_some_and(|x| x.iter().any(|x| x["name"] == t.as_str())))).cloned().unwrap_or(J::Null);
                    let last = plan["threads"].as_array().is_some_and(|a| a.len() == 1);
                    return ok(json!({ "status": { "worktree": format!("/work/.sbxw-worktrees/team-{}", plan["id"].as_str().unwrap_or("")), "branch": "", "base": "", "has_branch": false, "dirty": 0, "ahead": 0, "team": plan["id"], "last": last } }));
                }
                let s = st.data["thread_status_of"][sb][t].clone();
                let mut d = json!({ "worktree": format!("/work/.sbxw-worktrees/{t}"), "branch": format!("sbxw/{t}"), "base": "main", "has_branch": true, "dirty": 0, "ahead": 0 });
                if let J::Object(o) = s {
                    d.as_object_mut().unwrap().extend(o);
                }
                return ok(json!({ "status": d }));
            }
            // A per-sandbox answer holding `{ok: false, error}` is served as the
            // daemon serves a failure, so the core files it under `data.app.errors`.
            for (pat, key) in [("/api/sandboxes/{sandbox}/threads", "threads"), ("/api/sandboxes/{sandbox}/board", "board")] {
                if let Some(c) = cap(pat) {
                    let v = &st.data[key][&c[0]];
                    if v["ok"] == false {
                        return Some((503, v.clone()));
                    }
                }
            }
            None
        }
        "POST" => {
            if let Some(c) = cap("/api/plans/{id}/approve") {
                return approve(st, &c[0], body);
            }
            if let Some(c) = cap("/api/plans/{id}/remarks") {
                return draft_remark(st, &c[0], body);
            }
            if let Some(c) = cap("/api/plans/{id}/remarks/{rid}") {
                return edit_remark(st, &c[0], &c[1], Some(body["text"].as_str().unwrap_or("")));
            }
            if let Some(c) = cap("/api/plans/{id}/remarks/{rid}/drop") {
                return edit_remark(st, &c[0], &c[1], None);
            }
            if let Some(c) = cap("/api/plans/{id}/ask_changes") {
                return ask_changes(st, &c[0]);
            }
            if let Some(c) = cap("/api/plans/{id}/refuse") {
                let i = plan_index(st.data, &c[0])?;
                let p = &mut plans(st.data)[i];
                if p["state"] != "pending" && p["state"] != "changes_asked" {
                    return refuse(400, format!("plan {} is {}, not pending", c[0], p["state"].as_str().unwrap_or("?")));
                }
                p["state"] = json!("refused");
                drop_drafts(p);
                if let Some(n) = body["note"].as_str() {
                    p["note"] = json!(n);
                }
                p["updated_ms"] = json!(now_ms());
                let p = p.clone();
                (st.publish)("plan", p.clone());
                return ok(json!({ "plan": p }));
            }
            if let Some(c) = cap("/api/batches/{id}/merge") {
                return batch_merge(st, &c[0], body["close_threads"].as_bool().unwrap_or(true));
            }
            if let Some(c) = cap("/api/batches/{id}/abandon") {
                return batch_abandon(st, &c[0]);
            }
            if let Some(c) = cap("/api/plans/{id}/merge/abandon") {
                return abandon(st, &c[0]);
            }
            if let Some(c) = cap("/api/plans/{id}/merge") {
                return merge(st, &c[0], body["close_threads"] == true);
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/threads/{thread}/close") {
                let (sb, t) = (c[0].clone(), c[1].clone());
                if !st.data["threads"][&sb]["threads"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == t.as_str())) {
                    return refuse(404, format!("no thread '{t}' of '{sb}'"));
                }
                let dirty = st.data["thread_status_of"][&sb][&t]["dirty"].as_u64().unwrap_or(0);
                if dirty > 0 && body["discard"] != true {
                    // The daemon's words (`sbxw-thread-end`, crates/sbx/src/scripts.rs).
                    return refuse(500, format!("/work/.sbxw-worktrees/{t} has {dirty} uncommitted file(s)"));
                }
                forget(st.data, &sb, &t);
                (st.publish)("session", json!({ "sandbox": sb, "thread": t, "state": "exited", "mode": "claude" }));
                return ok(json!({}));
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/lead") {
                let sb = c[0].clone();
                if !st.data["leads"].is_array() {
                    st.data["leads"] = json!([]);
                }
                let state = st.data["standin_lead_state"].as_str().unwrap_or("leading").to_string();
                let leads = st.data["leads"].as_array_mut().unwrap();
                // `standin_lead_state`: the state the lead stays in
                // (`waiting`, `activating`), to see the pill's in-between
                // states; none: it leads at once, as a confirmed lead.
                if state == "leading" && !leads.iter().any(|l| l == sb.as_str()) {
                    leads.push(json!(sb));
                }
                set_lead_state(st.data, &sb, Some(&state));
                (st.publish)("lead", json!(sb));
                if let J::Object(proto) = st.data["standin_lead_plan"].clone() {
                    let n = plans(st.data).len() + 1;
                    let mut p = json!({ "id": format!("p-standin-{n}"), "sandbox": sb, "summary": "", "threads": [], "state": "pending", "variant": "split", "justification": "", "lead": format!("lead of {sb}"), "created_ms": now_ms(), "updated_ms": now_ms() });
                    p.as_object_mut().unwrap().extend(proto);
                    plans(st.data).push(p.clone());
                    // The lead takes a moment to read the work and propose.
                    st.publish_after(900, "plan", p);
                }
                return ok(json!({}));
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/lead/cancel") {
                let sb = c[0].clone();
                if !matches!(st.data["lead_states"][&sb]["state"].as_str(), Some("waiting" | "activating")) {
                    return refuse(409, format!("{sb} is not waiting to lead"));
                }
                set_lead_state(st.data, &sb, None);
                (st.publish)("lead-end", json!(sb));
                return ok(json!({}));
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/lead/end") {
                let sb = c[0].clone();
                if let Some(l) = st.data["leads"].as_array_mut() {
                    l.retain(|x| x != sb.as_str());
                }
                set_lead_state(st.data, &sb, None);
                let mut ended = vec![];
                for p in plans(st.data).iter_mut().filter(|p| p["sandbox"] == sb.as_str() && p["closed"] != true) {
                    if p["state"] == "pending" {
                        p["state"] = json!("refused");
                    }
                    p["closed"] = json!(true);
                    ended.push(p.clone());
                }
                for p in ended {
                    (st.publish)("plan", p);
                }
                (st.publish)("lead-end", json!(sb));
                return ok(json!({}));
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/remote-control") {
                let k = format!("{}/{}", c[0], body["thread"].as_str().unwrap_or(""));
                if !st.data["remote_of"].is_object() {
                    st.data["remote_of"] = json!({});
                }
                let v = &mut st.data["remote_of"][&k];
                if v["login"].as_str().is_some_and(|l| l != "full") {
                    return refuse(409, "Remote Control needs a claude.ai login (/login) in the session");
                }
                *v = json!({ "login": "full", "active": true });
                return ok(json!({}));
            }
            if let Some(c) = cap("/api/sandboxes/{sandbox}/remote-control/login") {
                let k = format!("{}/{}", c[0], body["thread"].as_str().unwrap_or(""));
                if !st.data["remote_of"].is_object() {
                    st.data["remote_of"] = json!({});
                }
                st.data["remote_of"][&k] = json!({ "login": "full", "active": false });
                return ok(json!({}));
            }
            if p == "/api/input" {
                if !st.data["standin_inputs"].is_array() {
                    st.data["standin_inputs"] = json!([]);
                }
                st.data["standin_inputs"].as_array_mut().unwrap().push(body.clone());
                return Some((200, J::Null));
            }
            None
        }
        _ => None,
    }
}

fn approve(st: &mut Standin, id: &str, body: &J) -> Option<(u16, J)> {
    let Some(i) = plan_index(st.data, id) else { return refuse(400, format!("no plan '{id}'")) };
    let p = st.data["plans"][i].clone();
    if p["state"] == "changes_asked" {
        return refuse(400, format!("plan {id} waits for the lead's next version: changes were asked"));
    }
    if p["state"] != "pending" {
        return refuse(400, format!("plan {id} is {}, not pending", p["state"].as_str().unwrap_or("?")));
    }
    let note = body["note"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    if let Some(n) = &note {
        let len = n.chars().count();
        if len > 2000 {
            return refuse(400, format!("the approval note is {len} characters, over the limit of 2000: shorten it (it is the person's word to the lead, never cut)"));
        }
    }
    let sb = p["sandbox"].as_str().unwrap_or("").to_string();
    let threads: Vec<J> = body["threads"].as_array().cloned().unwrap_or_default();
    if threads.is_empty() {
        return refuse(400, "a plan needs at least one thread");
    }
    let v = view(st.data, &sb).clone();
    let open = v["open"].as_u64().unwrap_or(1);
    let max = v["max"].as_u64().unwrap_or(5).max(1);
    let new = threads.iter().filter(|t| !v["threads"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == t["name"] && x["open"] == true))).count() as u64;
    if open + new > max {
        // `svc/plans.rs`, word for word.
        return refuse(
            400,
            format!("{new} new thread(s) and {open} session(s) already open is more than max_agent_sessions = {max}. Remove threads, or raise the ceiling in sbxw.toml."),
        );
    }
    let variant = body["variant"].as_str().unwrap_or(p["variant"].as_str().unwrap_or("split")).to_string();
    let now = now_ms();
    let rows: Vec<J> = threads
        .iter()
        .map(|t| {
            let mut r = t.clone();
            r["state"] = json!("starting");
            r["summary"] = json!("");
            r["updated_ms"] = json!(now);
            r
        })
        .collect();
    {
        let pl = &mut plans(st.data)[i];
        pl["threads"] = J::Array(rows.clone());
        pl["variant"] = json!(variant);
        pl["state"] = json!("approved");
        pl["updated_ms"] = json!(now);
        drop_drafts(pl);
        if let Some(n) = &note {
            pl["approval_note"] = json!(n);
        }
        // The proposed test command is approved with the plan, unless cleared.
        if pl["proposed_tests"]["command"].is_string() && body["clear_tests"] != true {
            pl["approved_tests"] = pl["proposed_tests"].clone();
        }
        if variant == "shared" {
            pl["worktree"] = json!(format!("/work/.sbxw-worktrees/team-{id}"));
        }
    }
    for t in &rows {
        let kind = if variant == "shared" { "team" } else { "own" };
        launch(st.data, &sb, t["name"].as_str().unwrap_or(""), kind, t["model"].as_str(), t["effort"].as_str(), t["repo"].as_str());
    }
    let plan = st.data["plans"][i].clone();
    (st.publish)("plan", plan.clone());
    (st.publish)("session", json!({ "sandbox": sb, "mode": "claude", "state": "working" }));
    ok(json!({ "plan": plan }))
}

/// One step of every approved plan per read: threads starting, then
/// working, then done with a report; then the lead's merge proposal.
fn step_plans(st: &mut Standin) {
    // At most one step per `standin_plan_step_ms` (default 1200): the reads a
    // plan event itself causes do not run the whole plan at once.
    let every = st.data["standin_plan_step_ms"].as_u64().unwrap_or(1200);
    let now = now_ms();
    if now.saturating_sub(st.data["standin_last_step"].as_u64().unwrap_or(0)) < every {
        return;
    }
    st.data["standin_last_step"] = json!(now);
    let note = st.data["standin_merge_note"].as_str().unwrap_or("api first: web depends on its routes").to_string();
    let mut changed = vec![];
    for p in plans(st.data).iter_mut().filter(|p| p["state"] == "approved" && p["closed"] != true && p["merge"].is_null()) {
        let list = p["threads"].as_array_mut().unwrap();
        let next = |s: &str| match s {
            "starting" => Some("working"),
            "working" => Some("done"),
            _ => None,
        };
        let mut moved = false;
        for t in list.iter_mut() {
            if let Some(n) = next(t["state"].as_str().unwrap_or("")) {
                t["state"] = json!(n);
                if n == "done" {
                    t["summary"] = json!(format!("{} done: changes committed on sbxw/{}, tests pass", t["name"].as_str().unwrap_or(""), t["name"].as_str().unwrap_or("")));
                } else {
                    t["summary"] = json!("working on it");
                }
                moved = true;
            }
        }
        if !moved {
            let order: Vec<J> = list.iter().map(|t| t["name"].clone()).collect();
            p["merge"] = json!({ "order": order, "note": note, "state": "proposed", "base": null, "results": [] });
            if p["variant"] != "shared" && p["approved_tests"]["command"].is_string() {
                let id = p["id"].as_str().unwrap_or("").to_string();
                p["merge"]["state"] = json!("ci_building");
                p["merge"]["ci"] = json!({ "branch": format!("sbxw/ci-{id}"), "worktree": format!(".sbxw-worktrees/.ci-{id}"), "run": 1, "builds": 1 });
            }
        }
        restatus(p);
        p["updated_ms"] = json!(now_ms());
        changed.push(p.clone());
    }
    let fail = st.data["standin_ci_fail"].as_str().map(str::to_string);
    let mut failed_once = false;
    // A run proposed by this very step waits for the next one.
    let fresh: Vec<J> = changed.iter().map(|p| p["id"].clone()).collect();
    for p in plans(st.data).iter_mut().filter(|p| p["state"] == "approved" && p["closed"] != true && p["merge"]["ci"].is_object() && !fresh.contains(&p["id"])) {
        if !step_ci(p, fail.as_deref()) {
            continue;
        }
        failed_once |= p["merge"]["state"] == "ci_failed";
        restatus(p);
        p["updated_ms"] = json!(now_ms());
        changed.push(p.clone());
    }
    if failed_once {
        st.data["standin_ci_fail"] = J::Null;
    }
    for p in changed {
        (st.publish)("plan", p);
    }
    step_batches(st);
}

/// One step of a CI run, as the daemon's build and test queue: built (or a
/// conflict), then tested (passed, or failed twice). False: nothing moved.
fn step_ci(p: &mut J, fail: Option<&str>) -> bool {
    let order: Vec<String> = p["merge"]["order"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
    let mut m = p["merge"].clone();
    let moved = step_ci_merge(&mut m, &order, fail);
    p["merge"] = m;
    moved
}

fn step_ci_merge(m: &mut J, order: &[String], fail: Option<&str>) -> bool {
    let state = m["state"].as_str().unwrap_or("").to_string();
    let mut ci = m["ci"].take();
    let moved = step_ci_run(&state, &mut ci, m, order, fail);
    m["ci"] = ci;
    moved
}

fn step_ci_run(state: &str, ci: &mut J, m: &mut J, order: &[String], fail: Option<&str>) -> bool {
    let run = ci["run"].as_u64().unwrap_or(1);
    match Some(state) {
        Some("ci_building") => {
            let merged: Vec<J> = order.iter().enumerate().map(|(k, t)| json!({ "thread": t, "tip": format!("{:07x}{k}aa", 0x7ab000 + k), "commit": format!("{:07x}{k}cc", 0xc1c000 + k) })).collect();
            ci["base_branch"] = json!("main");
            m["base"] = json!("main");
            if fail == Some("conflict") && !order.is_empty() {
                let last = order.last().unwrap().clone();
                ci["merged"] = J::Array(merged[..merged.len() - 1].to_vec());
                ci["failure"] = json!({ "kind": "conflict", "thread": last, "files": ["src/routes.rs", "src/api/orders.ts"], "text": format!("sbxw/{last} conflicts in src/routes.rs, src/api/orders.ts") });
                m["state"] = json!("ci_failed");
                return true;
            }
            ci["base"] = json!(format!("ba5e{run:03}0000000000000000000000000000000"));
            ci["tip"] = json!(format!("71b{run:03}00000000000000000000000000000000"));
            ci["merged"] = J::Array(merged);
            ci["job"] = json!(format!("j-ci-{run}"));
            m["state"] = json!("ci_testing");
            true
        }
        Some("ci_testing") => {
            let tip = ci["tip"].as_str().unwrap_or("").to_string();
            let job = ci["job"].as_str().unwrap_or("j").to_string();
            if fail == Some("tests") {
                let tail = "running 412 tests\ntest feat::orders::lists_v2 ... FAILED\n\nfailures:\n    feat::orders::lists_v2\n\ntest result: FAILED. 411 passed; 1 failed";
                let a = json!({ "outcome": "failed", "duration_ms": 183000, "log": "/work/.sbxw-worktrees/.tests/log-1", "tail": tail });
                ci["tests"] = json!({ "job": job, "outcome": "failed", "reused": false, "commit": tip, "attempts": [a.clone(), a] });
                ci["failure"] = json!({ "kind": "tests", "files": [], "text": "failed" });
                m["state"] = json!("ci_failed");
            } else {
                ci["tests"] = json!({ "job": job, "outcome": "passed", "reused": false, "commit": tip, "attempts": [{ "outcome": "passed", "duration_ms": 171000, "log": "/work/.sbxw-worktrees/.tests/log-1", "tail": "test result: ok. 412 passed; 0 failed" }] });
                ci["passed_ms"] = json!(now_ms());
                m["state"] = json!("merged_ci");
            }
            true
        }
        _ => false,
    }
}

/// `merge_status` of a merge, word for word the daemon's
/// (`crates/core/src/plans/ci.rs`, `merge_status`): the stand-in's plans
/// carry it as the daemon's do.
pub fn merge_status(m: &J) -> J {
    let c = m["ci"].is_object().then_some(&m["ci"]);
    let has = c.is_some();
    let s = |word: &str, detail: String, can: bool, why: Option<String>| {
        let mut v = json!({ "word": word, "detail": detail, "can_merge": can, "ci": has });
        if let Some(w) = why {
            v["why_not"] = json!(w);
        }
        v
    };
    let short = |x: Option<&str>| x.map(|t| t.chars().take(7).collect::<String>()).unwrap_or_else(|| "?".into());
    let branch = c.and_then(|c| c["branch"].as_str()).unwrap_or("").to_string();
    let base = c.and_then(|c| c["base_branch"].as_str()).unwrap_or("main").to_string();
    let rebuilt = c.and_then(|c| c["rebuilt_because"].as_str());
    let tip = short(c.and_then(|c| c["tip"].as_str()));
    match m["state"].as_str().unwrap_or("") {
        "proposed" => s("Merge proposed", "The lead proposed the merge: it waits for your click".into(), true, None),
        "failed" => s("Merge failed", "The merge stopped: the results say why. It can be retried".into(), true, None),
        "abandoned" => s("Merge abandoned", "You abandoned this merge: nothing was merged".into(), false, None),
        "merging" => s("Merging", format!("Merging into {base}"), false, Some("the merge is running".into())),
        "merged" if has => s("Merged to main", format!("{base} is now the tested tip of {branch}"), false, None),
        "merged" => s("Merged to main", format!("Merged into {}", m["base"].as_str().unwrap_or("main")), false, None),
        "ci_building" => {
            let why = match rebuilt {
                Some(r) => format!("{r}: sbxw is rebuilding {branch} on the new {base} and will test it again; Merge comes back when it passes"),
                None => format!("sbxw is building {branch} from {base} with the threads' branches; the tests run next, then Merge is offered"),
            };
            s("Building the CI branch", format!("Merging the threads into {branch}"), false, Some(why))
        }
        "ci_testing" => {
            let why = match rebuilt {
                Some(r) => format!("{r}: the rebuilt {branch} is being tested; Merge comes back when it passes"),
                None => format!("the plan's tests run on {branch}; Merge is offered when they pass"),
            };
            s("Testing the CI branch", format!("The plan's tests run on {branch} at {tip}"), false, Some(why))
        }
        "merged_ci" => {
            let mut detail = match c.and_then(|c| c["click_refused"].as_str()) {
                Some(e) => format!("Tests passed on {branch} at {tip}. The last Merge was refused: {e}"),
                None => format!("Tests passed on {branch} at {tip}: Merge fast-forwards {base} to exactly that commit"),
            };
            let skipped: Vec<String> = c.and_then(|c| c["skipped"].as_array()).into_iter().flatten().map(|k| format!("{} ({})", k["thread"].as_str().unwrap_or(""), k["why"].as_str().unwrap_or(""))).collect();
            if !skipped.is_empty() {
                detail += &format!(". Nothing to merge for: {}", skipped.join(", "));
            }
            s("Merged to CI", detail, true, None)
        }
        "ci_stale" => match c.and_then(|c| c["stale_because"].as_str()) {
            Some(r) => s(
                "CI rebuild waits",
                "Merged to CI without the newest commits of a thread".into(),
                false,
                Some(format!("{r}: sbxw rebuilds {branch} with it and tests it again before Merge is offered. One plan rebuilds at a time, the oldest first, so this one waits its turn")),
            ),
            None => s(
                "Main moved: CI rebuild waits",
                format!("Merged to CI on an older {base}"),
                false,
                Some(format!("{base} moved since {branch} was built: sbxw rebuilds it on the new {base} and tests it again before Merge is offered. One plan rebuilds at a time, the oldest first, so this one waits its turn")),
            ),
        },
        "ci_failed" => {
            let f = c.map(|c| &c["failure"]).filter(|f| f.is_object());
            let detail = match f {
                Some(f) if f["kind"] == "conflict" => {
                    let files: Vec<&str> = f["files"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
                    format!("sbxw/{} conflicts in {}: nothing reached {base}, no tests ran", f["thread"].as_str().unwrap_or("?"), if files.is_empty() { "?".to_string() } else { files.join(", ") })
                }
                Some(f) if f["kind"] == "tests" => format!("The tests {} on {branch}: nothing reached {base}", f["text"].as_str().unwrap_or("")),
                Some(f) => format!("{branch} could not be built: {}", f["text"].as_str().unwrap_or("")),
                None => format!("{branch} failed: nothing reached {base}"),
            };
            s("CI failed", detail, false, Some("the lead has the threads fix it, then proposes the merge again, which rebuilds and retests the CI branch".into()))
        }
        _ => J::Null,
    }
}

/// The plan's `merge_status`, as the daemon's plan view adds it (a batch's
/// member: [`member_status`], with the batch's state and plans).
fn restatus(p: &mut J) {
    if p["merge"]["batch"].is_string() {
        let keep = (p["merge_status"]["batch_state"].clone(), p["merge_status"]["batch_plans"].clone());
        p["merge_status"] = member_status(&p["merge"]);
        if !keep.0.is_null() {
            p["merge_status"]["batch_state"] = keep.0;
            p["merge_status"]["batch_plans"] = keep.1;
        }
        return;
    }
    if p["merge"].is_object() {
        let st = merge_status(&p["merge"]);
        if !st.is_null() {
            p["merge_status"] = st;
        }
    }
}

/// Abandon merge, as the daemon answers it (`PlanBook::abandon_merge`):
/// a merge proposed or failed, or a CI run not being built; nothing merged,
/// closed or deleted.
fn abandon(st: &mut Standin, id: &str) -> Option<(u16, J)> {
    let Some(i) = plan_index(st.data, id) else { return refuse(400, format!("no plan '{id}'")) };
    let m = &mut plans(st.data)[i]["merge"];
    match m["state"].as_str() {
        Some("proposed") | Some("failed") => {}
        Some("ci_testing" | "merged_ci" | "ci_stale" | "ci_failed") => {}
        Some("ci_building") => return refuse(400, format!("the CI branch of plan {id} is being built: wait a moment, then abandon")),
        Some("merging") => return refuse(400, format!("plan {id} is merging: wait for the merge to end")),
        Some("merged") => return refuse(400, format!("plan {id} is already merged")),
        Some("abandoned") => return refuse(400, format!("the merge of plan {id} is already abandoned")),
        _ => return refuse(400, format!("plan {id} has no merge proposed")),
    }
    m["state"] = json!("abandoned");
    m["abandoned_ms"] = json!(now_ms());
    restatus(&mut plans(st.data)[i]);
    plans(st.data)[i]["updated_ms"] = json!(now_ms());
    let plan = st.data["plans"][i].clone();
    (st.publish)("plan", plan.clone());
    ok(json!({ "plan": plan }))
}

fn merge(st: &mut Standin, id: &str, close: bool) -> Option<(u16, J)> {
    let Some(i) = plan_index(st.data, id) else { return refuse(400, format!("no plan '{id}'")) };
    let p = st.data["plans"][i].clone();
    if p["merge"].is_null() {
        return refuse(400, format!("plan {id} has no merge proposed"));
    }
    let sb = p["sandbox"].as_str().unwrap_or("").to_string();
    if p["merge"]["ci"].is_object() {
        return merge_ci(st, i, id, &sb, close);
    }
    if p["variant"] == "shared" {
        let claims = st.data["board"][&sb]["claims"].as_array().cloned().unwrap_or_default();
        if !claims.is_empty() {
            let list: Vec<String> = claims.iter().map(|c| format!("{} ({})", c["file"].as_str().unwrap_or(""), c["owner"].as_str().unwrap_or(""))).collect();
            let n = list.len();
            return refuse(400, format!("{n} file{} still claimed: {} - release them or force_release first", if n == 1 { "" } else { "s" }, list.join(", ")));
        }
    }
    let fail = st.data["standin_merge_fail"].as_str().map(str::to_string);
    let order: Vec<String> = p["merge"]["order"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
    let mut results: Vec<J> = p["merge"]["results"].as_array().cloned().unwrap_or_default().into_iter().filter(|r| r["ok"] == true).collect();
    {
        let m = &mut plans(st.data)[i]["merge"];
        m["state"] = json!("merging");
        m["base"] = json!("main");
        m["results"] = J::Array(results.clone());
    }
    st.publish_after(200, "plan", st.data["plans"][i].clone());
    let mut failed = false;
    let targets: Vec<String> = if p["variant"] == "shared" { vec![format!("team-{id}")] } else { order.clone() };
    for (k, t) in targets.iter().enumerate() {
        if results.iter().any(|r| r["thread"] == t.as_str() && r["ok"] == true) {
            continue;
        }
        let r = if fail.as_deref() == Some(t.as_str()) {
            json!({ "thread": t, "ok": false, "error": "CONFLICT (content): Merge conflict in src/routes.rs; the merge was aborted, main is as it was" })
        } else {
            json!({ "thread": t, "ok": true, "commit": format!("{:07x}{k}", 0x5eed00 + k * 0x1111) })
        };
        let bad = r["ok"] != true;
        results.push(r);
        plans(st.data)[i]["merge"]["results"] = J::Array(results.clone());
        st.publish_after(300, "plan", st.data["plans"][i].clone());
        if bad {
            // Once: a person resolves the conflict, then a retry works.
            st.data["standin_merge_fail"] = J::Null;
            failed = true;
            break;
        }
    }
    plans(st.data)[i]["merge"]["state"] = json!(if failed { "failed" } else { "merged" });
    restatus(&mut plans(st.data)[i]);
    plans(st.data)[i]["updated_ms"] = json!(now_ms());
    if !failed {
        if close {
            let refuse_close: Vec<String> = st.data["standin_close_refuse"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
            for t in order.iter().filter(|t| !refuse_close.contains(t)) {
                forget(st.data, &sb, t);
            }
        }
    }
    let plan = st.data["plans"][i].clone();
    (st.publish)("plan", plan.clone());
    ok(json!({ "merge": plan["merge"] }))
}

/// The click on a CI plan (`plan_merge_ci`): refused with `why_not` unless
/// Merged to CI; then main fast-forwarded to the tested tip, each thread's
/// result noted as the daemon notes it, the threads closed if asked.
fn merge_ci(st: &mut Standin, i: usize, id: &str, sb: &str, close: bool) -> Option<(u16, J)> {
    let m = st.data["plans"][i]["merge"].clone();
    if m["state"] != "merged_ci" {
        let s = merge_status(&m);
        let why = s["why_not"].as_str().or(s["detail"].as_str()).unwrap_or("").to_string();
        return refuse(400, format!("plan {id} cannot be merged yet: {why}"));
    }
    let c = &m["ci"];
    let base = c["base_branch"].as_str().unwrap_or("main").to_string();
    let tip: String = c["tip"].as_str().unwrap_or("").chars().take(7).collect();
    {
        let p = &mut plans(st.data)[i];
        p["merge"]["state"] = json!("merging");
        p["merge"]["results"] = json!([]);
        restatus(p);
    }
    st.publish_after(200, "plan", st.data["plans"][i].clone());
    let order: Vec<String> = m["order"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
    let results: Vec<J> = order
        .iter()
        .map(|t| match (c["merged"].as_array().and_then(|a| a.iter().find(|s| s["thread"] == t.as_str())), c["skipped"].as_array().and_then(|a| a.iter().find(|s| s["thread"] == t.as_str()))) {
            (Some(s), _) => json!({ "thread": t, "ok": true, "commit": s["commit"].as_str().map(|x| x.chars().take(7).collect::<String>()), "note": format!("fast-forwarded {base} to the tested CI tip {tip}") }),
            (None, Some(k)) => json!({ "thread": t, "ok": true, "note": format!("nothing to merge, {}", k["why"].as_str().unwrap_or("")) }),
            _ => json!({ "thread": t, "ok": true, "note": format!("nothing to merge: not in {}", c["branch"].as_str().unwrap_or("")) }),
        })
        .collect();
    {
        let p = &mut plans(st.data)[i];
        p["merge"]["results"] = J::Array(results);
        p["merge"]["state"] = json!("merged");
        p["updated_ms"] = json!(now_ms());
        restatus(p);
    }
    if close {
        let refuse_close: Vec<String> = st.data["standin_close_refuse"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
        for t in order.iter().filter(|t| !refuse_close.contains(t)) {
            forget(st.data, sb, t);
        }
    }
    let plan = st.data["plans"][i].clone();
    (st.publish)("plan", plan.clone());
    ok(json!({ "merge": plan["merge"] }))
}

/// `data.lead_states[sb]` as the daemon keeps it: `state` with its `since_ms`, none: off (the entry goes).
fn set_lead_state(data: &mut J, sb: &str, state: Option<&str>) {
    if !data["lead_states"].is_object() {
        data["lead_states"] = json!({});
    }
    let m = data["lead_states"].as_object_mut().unwrap();
    match state {
        Some(s) => {
            m.insert(sb.into(), json!({ "state": s, "since_ms": now_ms() }));
        }
        None => {
            m.remove(sb);
        }
    }
}

// ---------------------------------------------------------------------------
// The plan review, as `crates/daemon/src/svc/plans_review.rs`

/// The current version of a plan as a version entry (`PlanVersion`).
fn current_version(p: &J) -> J {
    let mut v = json!({
        "n": crate::feat::threads::model::version_n(p),
        "summary": p["summary"], "variant": p["variant"], "justification": p["justification"],
        "threads": p["threads"],
        "proposed_ms": p["version_ms"].as_u64().filter(|m| *m > 0).unwrap_or(p["created_ms"].as_u64().unwrap_or(0)),
    });
    for k in ["note_md", "proposed_tests", "renamed"] {
        if !p[k].is_null() {
            v[k] = p[k].clone();
        }
    }
    v
}

/// `GET /api/plans/:id/review`, as the daemon's `review_json`.
pub fn review_json(data: &J, id: &str) -> Option<J> {
    let p = data["plans"].as_array()?.iter().find(|p| p["id"] == id)?;
    let n = crate::feat::threads::model::version_n(p);
    let mut versions: Vec<J> = p["versions"].as_array().cloned().unwrap_or_default();
    versions.push(current_version(p));
    let remarks: Vec<J> = p["remarks"].as_array().cloned().unwrap_or_default();
    let drafts: Vec<J> = remarks.iter().filter(|r| r["draft"] == true).cloned().collect();
    let rounds: Vec<J> = p["rounds"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let ids: Vec<&J> = r["remarks"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
            let list: Vec<J> = ids.iter().filter_map(|rid| remarks.iter().find(|x| x["id"] == **rid)).cloned().collect();
            json!({ "n": r["n"], "version": r["version"], "sent_ms": r["sent_ms"], "remarks": list })
        })
        .collect();
    let asked = p["state"] == "changes_asked";
    let unanswered: Vec<J> = if asked {
        rounds.last().and_then(|r| r["remarks"].as_array()).into_iter().flatten().filter(|r| r["outcome"].is_null()).map(|r| r["id"].clone()).collect()
    } else {
        vec![]
    };
    let diff = if n > 1 { data["standin_diffs"][id][format!("{}-{n}", n - 1)].clone() } else { J::Null };
    Some(json!({
        "id": id, "sandbox": p["sandbox"], "state": p["state"], "version": n,
        "line": if asked { json!("Changes asked, waiting for the lead's next version") } else { J::Null },
        "approvable": p["state"] == "pending",
        "note_md": p["note_md"].as_str().unwrap_or(""),
        "approval_note": p["approval_note"],
        "versions": versions, "drafts": drafts, "rounds": rounds, "unanswered": unanswered,
        "diff": if diff.is_object() { diff } else { J::Null },
    }))
}

/// The remarks written and not sent go: an approval or a refusal drops them.
fn drop_drafts(p: &mut J) {
    if let Some(a) = p["remarks"].as_array_mut() {
        a.retain(|r| r["draft"] != true);
    }
}

/// A remark may be written: the plan is pending (the core's words).
fn reviewable(st: &mut Standin, id: &str) -> Result<usize, Option<(u16, J)>> {
    let Some(i) = plan_index(st.data, id) else { return Err(refuse(400, format!("no plan '{id}'"))) };
    match st.data["plans"][i]["state"].as_str() {
        Some("pending") => Ok(i),
        Some("changes_asked") => Err(refuse(400, format!("plan {id} waits for the lead's next version: changes were asked"))),
        _ => Err(refuse(400, format!("plan {id} was already settled"))),
    }
}

fn reviewed(st: &mut Standin, i: usize, extra: J) -> Option<(u16, J)> {
    plans(st.data)[i]["updated_ms"] = json!(now_ms());
    let p = st.data["plans"][i].clone();
    (st.publish)("plan", p.clone());
    let mut out = json!({ "review": review_json(st.data, p["id"].as_str().unwrap_or("")) });
    if let (Some(o), J::Object(x)) = (out.as_object_mut(), extra) {
        o.extend(x);
    }
    ok(out)
}

fn draft_remark(st: &mut Standin, id: &str, body: &J) -> Option<(u16, J)> {
    let i = match reviewable(st, id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let p = st.data["plans"][i].clone();
    let n = crate::feat::threads::model::version_n(&p);
    let target = body["target"].as_str().unwrap_or("");
    let kind = body["kind"].as_str().unwrap_or("");
    let text = body["text"].as_str().unwrap_or("").trim().to_string();
    if (target == "global") != (kind == "global") {
        return refuse(400, "the global comment, and only it, has the target global");
    }
    if target != "global" && !crate::feat::threads::model::valid_target(&p, target) {
        return refuse(400, format!("version {n} of plan {id} has no {target}"));
    }
    if !["comment", "remove", "replace", "unclear", "split", "global"].contains(&kind) {
        return refuse(400, format!("{kind:?} is not a kind of remark"));
    }
    if matches!(kind, "comment" | "replace" | "global") && text.is_empty() {
        return refuse(400, format!("a {kind} remark needs words"));
    }
    if text.chars().count() > 4000 {
        return refuse(400, format!("the remark is {} characters, over the limit of 4000", text.chars().count()));
    }
    let pl = &mut plans(st.data)[i];
    if !pl["remarks"].is_array() {
        pl["remarks"] = json!([]);
    }
    // A second general comment on a version replaces the first's words.
    if kind == "global" {
        if let Some(g) = pl["remarks"].as_array_mut().unwrap().iter_mut().find(|r| r["draft"] == true && r["kind"] == "global" && r["version"] == n) {
            g["text"] = json!(text);
            let rid = g["id"].clone();
            return reviewed(st, i, json!({ "remark": rid }));
        }
    }
    let last = pl["last_remark"].as_u64().unwrap_or(0) + 1;
    pl["last_remark"] = json!(last);
    let rid = format!("r{last}");
    let mut r = json!({ "id": rid, "version": n, "target": target, "kind": kind, "created_ms": now_ms(), "draft": true });
    for k in ["quote", "range"] {
        if !body[k].is_null() && body[k] != "" {
            r[k] = body[k].clone();
        }
    }
    if !text.is_empty() {
        r["text"] = json!(text);
    }
    pl["remarks"].as_array_mut().unwrap().push(r);
    reviewed(st, i, json!({ "remark": rid }))
}

/// Edits a draft's words (`Some`), or drops it (`None`).
fn edit_remark(st: &mut Standin, id: &str, rid: &str, text: Option<&str>) -> Option<(u16, J)> {
    let i = match reviewable(st, id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let list = plans(st.data)[i]["remarks"].as_array_mut();
    let Some(list) = list else { return refuse(400, format!("no draft remark {rid:?} on plan {id}")) };
    let Some(at) = list.iter().position(|r| r["id"] == rid && r["draft"] == true) else { return refuse(400, format!("no draft remark {rid:?} on plan {id}")) };
    match text {
        Some(t) => list[at]["text"] = json!(t.trim()),
        None => {
            list.remove(at);
        }
    }
    reviewed(st, i, json!({}))
}

fn ask_changes(st: &mut Standin, id: &str) -> Option<(u16, J)> {
    let i = match reviewable(st, id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let pl = &mut plans(st.data)[i];
    let n = crate::feat::threads::model::version_n(pl);
    let round = pl["rounds"].as_array().map_or(0, |a| a.len()) + 1;
    let mut ids = vec![];
    for r in pl["remarks"].as_array_mut().into_iter().flatten().filter(|r| r["draft"] == true) {
        r.as_object_mut().unwrap().remove("draft");
        r["round"] = json!(round);
        ids.push(r["id"].clone());
    }
    if ids.is_empty() {
        return refuse(400, "no remark to send: write one, or approve or refuse the plan");
    }
    let r = json!({ "n": round, "version": n, "sent_ms": now_ms(), "remarks": ids });
    if !pl["rounds"].is_array() {
        pl["rounds"] = json!([]);
    }
    pl["rounds"].as_array_mut().unwrap().push(r.clone());
    pl["state"] = json!("changes_asked");
    pl["updated_ms"] = json!(now_ms());
    let p = pl.clone();
    (st.publish)("plan", p.clone());
    ok(json!({ "plan": p, "round": r }))
}

// ---------------------------------------------------------------------------
// Batches

fn short7(x: Option<&str>) -> String {
    x.map(|t| t.chars().take(7).collect::<String>()).unwrap_or_else(|| "?".into())
}

/// The plans of a batch, in their order's first appearance.
fn batch_plans(b: &J) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for o in b["order"].as_array().into_iter().flatten() {
        if let Some(p) = o["plan"].as_str() {
            if !out.iter().any(|x| x == p) {
                out.push(p.to_string());
            }
        }
    }
    out
}

/// A batch's `status`, word for word the core's (`batch_status`).
pub fn batch_status(b: &J) -> J {
    let c = &b["ci"];
    let branch = c["branch"].as_str().unwrap_or("").to_string();
    let base = c["base_branch"].as_str().unwrap_or("main").to_string();
    let tip = short7(c["tip"].as_str());
    let plans = batch_plans(b).join(", ");
    let id = b["id"].as_str().unwrap_or("");
    let s = |word: &str, detail: String, can: bool, why: Option<String>| {
        let mut v = json!({ "word": word, "detail": detail, "can_merge": can, "ci": true, "batch": id });
        if let Some(w) = why {
            v["why_not"] = json!(w);
        }
        v
    };
    let one_at_a_time = "One rebuild runs at a time, the oldest first, so this one waits its turn";
    match b["state"].as_str().unwrap_or("") {
        "building" => s(
            "Building the batch's CI branch",
            format!("Merging the threads of {plans} into {branch}"),
            false,
            Some(match c["rebuilt_because"].as_str() {
                Some(r) => format!("{r}: sbxw rebuilds {branch} on {base} and tests it again; Merge comes back when it passes"),
                None => format!("sbxw is building {branch} from {base}; the tests run next, then Merge is offered"),
            }),
        ),
        "testing" => s("Testing the batch's CI branch", format!("The plans' tests run on {branch} at {tip}"), false, Some("Merge is offered when they pass".into())),
        "passed" => {
            let mut detail = match c["click_refused"].as_str() {
                Some(e) => format!("Tests passed on {branch} at {tip}. The last Merge was refused: {e}"),
                None => format!("Tests passed on {branch} at {tip}: Merge fast-forwards {base} to exactly that commit, for {plans} at once"),
            };
            let skipped: Vec<String> = c["skipped"].as_array().into_iter().flatten().map(|k| format!("{} ({})", k["thread"].as_str().unwrap_or(""), k["why"].as_str().unwrap_or(""))).collect();
            if !skipped.is_empty() {
                detail += &format!(". Nothing to merge for: {}", skipped.join(", "));
            }
            s("Merged to CI", detail, true, None)
        }
        "stale" => {
            let why = c["stale_because"].as_str().map(str::to_string).unwrap_or_else(|| format!("{base} moved since {branch} was built"));
            s("Batch rebuild waits", "Merged to CI on what has changed since".into(), false, Some(format!("{why}: sbxw rebuilds {branch} and tests it again before Merge is offered. {one_at_a_time}")))
        }
        "failed" => {
            let f = &c["failure"];
            let files: Vec<&str> = f["files"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
            let detail = match f["kind"].as_str() {
                Some("conflict") => format!("sbxw/{} conflicts in {}: nothing reached {base}, no tests ran", f["thread"].as_str().unwrap_or("?"), if files.is_empty() { "?".into() } else { files.join(", ") }),
                Some("tests") => format!("The tests {} on {branch}: nothing reached {base}", f["text"].as_str().unwrap_or("")),
                Some(_) => format!("{branch} could not be built: {}", f["text"].as_str().unwrap_or("")),
                None => format!("{branch} failed: nothing reached {base}"),
            };
            s("CI failed", detail, false, Some("the lead proposes the batch again, with the failing plan or thread left out or fixed".into()))
        }
        "merging" => s("Merging", format!("Merging into {base}"), false, Some("the merge is running".into())),
        "merged" => s("Merged to main", format!("{base} is now the tested tip of {branch}, for {plans}"), false, None),
        "abandoned" => s("Merge abandoned", "The batch was abandoned: nothing was merged".into(), false, None),
        _ => s("Replaced", format!("Proposed again as batch {}", b["replaced_by"].as_str().unwrap_or("?")), false, None),
    }
}

/// A member plan's `merge_status`, word for word the core's (`member_status`).
pub fn member_status(m: &J) -> J {
    let batch = m["batch"].as_str().unwrap_or("");
    let branch = format!("sbxw/ci-{batch}");
    let (word, detail) = match m["state"].as_str().unwrap_or("") {
        "ci_building" => ("Building the batch's CI branch", format!("In batch {batch}: merging its threads into {branch}")),
        "ci_testing" => ("Testing the batch's CI branch", format!("In batch {batch}: the tests run on {branch}")),
        "merged_ci" => ("Merged to CI", format!("In batch {batch}: tests passed on {branch}; the batch's Merge takes this plan with the others")),
        "ci_stale" => ("Batch rebuild waits", format!("In batch {batch}: {branch} waits to be rebuilt")),
        "ci_failed" => ("CI failed", format!("Batch {batch} failed: nothing reached main")),
        "merging" => ("Merging", format!("Batch {batch} is merging")),
        "merged" => ("Merged to main", format!("Merged to main with batch {batch}, at the tested tip of {branch}")),
        "abandoned" => ("Merge abandoned", format!("Batch {batch} was abandoned: nothing was merged")),
        _ => ("Merge proposed", format!("In batch {batch}")),
    };
    let mut v = json!({ "word": word, "detail": detail, "can_merge": false, "ci": true, "batch": batch });
    if !matches!(m["state"].as_str(), Some("merged" | "abandoned")) {
        v["why_not"] = json!(format!("the Merge of batch {batch} merges this plan with the others in it, all or nothing"));
    }
    v
}

/// The member plans' merge state for a batch state (`BatchState::merge_state`).
fn member_state(state: &str) -> &'static str {
    match state {
        "building" => "ci_building",
        "testing" => "ci_testing",
        "passed" => "merged_ci",
        "stale" => "ci_stale",
        "failed" | "replaced" => "ci_failed",
        "merging" => "merging",
        "merged" => "merged",
        _ => "abandoned",
    }
}

/// Where batch `id` is: its sandbox and index in that sandbox's list.
fn batch_at(data: &J, id: &str) -> Option<(String, usize)> {
    data["batches"].as_object()?.iter().find_map(|(sb, v)| v["batches"].as_array()?.iter().position(|b| b["id"] == id).map(|i| (sb.clone(), i)))
}

/// The batch's status set again, its members moved to its state with their
/// status, each published as the daemon publishes a plan; a batch over
/// leaves the list. Returns the members as they now are.
fn batch_settle(st: &mut Standin, sb: &str, i: usize) -> Vec<J> {
    let b = &mut st.data["batches"][sb]["batches"][i];
    b["status"] = batch_status(b);
    b["updated_ms"] = json!(now_ms());
    let b = b.clone();
    let state = b["state"].as_str().unwrap_or("").to_string();
    let plans_of = batch_plans(&b);
    let mut members = vec![];
    for pid in &plans_of {
        let Some(k) = plan_index(st.data, pid) else { continue };
        let p = &mut plans(st.data)[k];
        p["merge"]["state"] = json!(member_state(&state));
        p["merge"]["batch"] = b["id"].clone();
        p["merge_status"] = member_status(&p["merge"]);
        if b["state"] != "merged" && b["state"] != "abandoned" {
            p["merge_status"]["batch_state"] = json!(state);
            p["merge_status"]["batch_plans"] = json!(plans_of);
        }
        p["updated_ms"] = json!(now_ms());
        members.push(p.clone());
    }
    if matches!(state.as_str(), "merged" | "abandoned" | "replaced") {
        st.data["batches"][sb]["batches"].as_array_mut().unwrap().remove(i);
    }
    for p in &members {
        (st.publish)("plan", p.clone());
    }
    members
}

/// One step of every open batch, as the daemon's build and test queue:
/// built (or a conflict), then tested (passed, or failed with its failing
/// tests named, rerun alone and attributed).
fn step_batches(st: &mut Standin) {
    let fail = st.data["standin_batch_fail"].as_str().map(str::to_string);
    let mut moved = vec![];
    for (sb, v) in st.data["batches"].as_object_mut().into_iter().flatten() {
        for (i, b) in v["batches"].as_array_mut().into_iter().flatten().enumerate() {
            let order: Vec<(String, String)> = b["order"].as_array().into_iter().flatten().map(|o| (o["plan"].as_str().unwrap_or("").to_string(), o["thread"].as_str().unwrap_or("").to_string())).collect();
            let run = b["ci"]["run"].as_u64().unwrap_or(1);
            match b["state"].as_str() {
                Some("building") => {
                    let ci = &mut b["ci"];
                    ci["base_branch"] = json!("main");
                    let merged: Vec<J> = order.iter().enumerate().map(|(k, (_, t))| json!({ "thread": t, "tip": format!("{:07x}{k}aa", 0x7ab000 + k), "commit": format!("{:07x}{k}cc", 0xb1c000 + k) })).collect();
                    if fail.as_deref() == Some("conflict") && !order.is_empty() {
                        let last = order.last().unwrap().1.clone();
                        ci["merged"] = J::Array(merged[..merged.len() - 1].to_vec());
                        ci["failure"] = json!({ "kind": "conflict", "thread": last, "files": ["billing/src/export.rs"], "text": format!("sbxw/{last} conflicts in billing/src/export.rs") });
                        b["state"] = json!("failed");
                    } else {
                        ci["base"] = json!(format!("ba5e{run:03}0000000000000000000000000000000"));
                        ci["tip"] = json!(format!("b7c{run:03}00000000000000000000000000000000"));
                        ci["merged"] = J::Array(merged);
                        ci["job"] = json!(format!("j-batch-{run}"));
                        b["steps"] = J::Array(order.iter().map(|(_, t)| json!({ "thread": t, "files": [format!("{t}/src/lib.rs")] })).collect());
                        b["state"] = json!("testing");
                    }
                }
                Some("testing") => {
                    let ci = &mut b["ci"];
                    let (tip, job) = (ci["tip"].as_str().unwrap_or("").to_string(), ci["job"].as_str().unwrap_or("j").to_string());
                    if fail.as_deref() == Some("tests") && order.len() >= 2 {
                        let tail = "running 412 tests\ntest billing::csv::totals ... FAILED\ntest orders::v2::lists ... FAILED\n\ntest result: FAILED. 410 passed; 2 failed";
                        let failing = json!([{ "suite": "crates", "name": "billing::csv::totals", "files": ["billing-csv/src/lib.rs"] }, { "suite": "crates", "name": "orders::v2::lists", "files": ["shared/src/clock.rs"] }]);
                        let a = json!({ "outcome": "failed", "duration_ms": 183000, "log": "/work/.sbxw-worktrees/.tests/log-1", "tail": tail, "failing": failing });
                        ci["tests"] = json!({ "job": job, "outcome": "failed", "reused": false, "commit": tip, "attempts": [a.clone(), a] });
                        ci["failure"] = json!({ "kind": "tests", "files": [], "text": "failed" });
                        let (p, t) = order.iter().find(|(_, t)| t == "billing-csv").cloned().unwrap_or_else(|| order[order.len() - 1].clone());
                        b["failed_tests"] = json!([
                            { "name": "billing::csv::totals", "files": ["billing-csv/src/lib.rs"], "alone": "failed", "attributed": { "plan": p, "thread": t } },
                            { "name": "orders::v2::lists", "files": ["shared/src/clock.rs"], "alone": "passed", "why_not": "no thread's merge step changed shared/src/clock.rs" }
                        ]);
                        b["tests"] = json!({ "ran": 1, "reused": 0 });
                        b["state"] = json!("failed");
                    } else {
                        ci["tests"] = json!({ "job": job, "outcome": "passed", "reused": false, "commit": tip, "attempts": [{ "outcome": "passed", "duration_ms": 171000, "log": "/work/.sbxw-worktrees/.tests/log-1", "tail": "test result: ok. 412 passed; 0 failed" }] });
                        b["tests"] = json!({ "ran": 1, "reused": 0 });
                        b["state"] = json!("passed");
                    }
                }
                _ => continue,
            }
            moved.push((sb.clone(), i));
        }
    }
    let failed = moved.iter().any(|(sb, i)| st.data["batches"][sb.as_str()]["batches"][*i]["state"] == "failed");
    // Settled from the last, so an index removed does not move the others.
    for (sb, i) in moved.into_iter().rev() {
        batch_settle(st, &sb, i);
    }
    if failed {
        st.data["standin_batch_fail"] = J::Null;
    }
}

/// The batch's one Merge, as the daemon's `batch_merge`: refused with its
/// status's `why_not` unless passed; then every member Merged to main at the
/// tested tip, each thread's result as the core notes it, the threads closed
/// if asked. `standin_batch_refuse`: the click refused once with that reason
/// (the batch stays passed, `click_refused` said in its status).
fn batch_merge(st: &mut Standin, id: &str, close: bool) -> Option<(u16, J)> {
    let Some((sb, i)) = batch_at(st.data, id) else { return refuse(400, format!("no batch '{id}'")) };
    let b = st.data["batches"][&sb]["batches"][i].clone();
    if b["state"] != "passed" {
        let s = batch_status(&b);
        let why = s["why_not"].as_str().or(s["detail"].as_str()).unwrap_or("").to_string();
        return refuse(400, format!("batch {id} cannot be merged yet: {why}"));
    }
    if let Some(why) = st.data["standin_batch_refuse"].as_str().map(str::to_string) {
        st.data["standin_batch_refuse"] = J::Null;
        st.data["batches"][&sb]["batches"][i]["ci"]["click_refused"] = json!(why);
        batch_settle(st, &sb, i);
        return refuse(400, why);
    }
    let c = &b["ci"];
    let base = c["base_branch"].as_str().unwrap_or("main").to_string();
    let tip = short7(c["tip"].as_str());
    let mut merges = serde_json::Map::new();
    for pid in batch_plans(&b) {
        let Some(k) = plan_index(st.data, &pid) else { continue };
        let threads: Vec<String> = b["order"].as_array().into_iter().flatten().filter(|o| o["plan"] == pid.as_str()).filter_map(|o| o["thread"].as_str().map(str::to_string)).collect();
        let results: Vec<J> = threads
            .iter()
            .map(|t| match (c["merged"].as_array().and_then(|a| a.iter().find(|s| s["thread"] == t.as_str())), c["skipped"].as_array().and_then(|a| a.iter().find(|s| s["thread"] == t.as_str()))) {
                (Some(s), _) => json!({ "thread": t, "ok": true, "commit": s["commit"], "note": format!("fast-forwarded {base} to the tested CI tip {tip}") }),
                (None, Some(k)) => json!({ "thread": t, "ok": true, "note": format!("nothing to merge, {}", k["why"].as_str().unwrap_or("")) }),
                _ => json!({ "thread": t, "ok": true, "note": format!("nothing to merge: not in {}", c["branch"].as_str().unwrap_or("")) }),
            })
            .collect();
        let p = &mut plans(st.data)[k];
        p["merge"]["results"] = J::Array(results);
        p["merge"]["base"] = json!(base);
        if close {
            let refuse_close: Vec<String> = st.data["standin_close_refuse"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
            for t in threads.iter().filter(|t| !refuse_close.contains(t)) {
                forget(st.data, &sb, t);
            }
        }
    }
    st.data["batches"][&sb]["batches"][i]["state"] = json!("merged");
    st.data["batches"][&sb]["batches"][i]["merged_ms"] = json!(now_ms());
    let after = st.data["batches"][&sb]["batches"][i].clone();
    for p in batch_settle(st, &sb, i) {
        if let Some(pid) = p["id"].as_str() {
            merges.insert(pid.to_string(), p["merge"].clone());
        }
    }
    let mut out = after;
    out["status"] = batch_status(&out);
    ok(json!({ "batch": out, "merges": merges }))
}

/// Abandon batch, as the core's `abandon_batch`: not while it builds or
/// merges, not once over; nothing merged, its members abandoned.
fn batch_abandon(st: &mut Standin, id: &str) -> Option<(u16, J)> {
    let Some((sb, i)) = batch_at(st.data, id) else { return refuse(400, format!("no batch '{id}'")) };
    match st.data["batches"][&sb]["batches"][i]["state"].as_str() {
        Some("testing" | "passed" | "stale" | "failed") => {}
        Some("building") => return refuse(400, format!("the CI branch of batch {id} is being built: wait a moment, then abandon")),
        Some("merging") => return refuse(400, format!("batch {id} is merging: wait for the merge to end")),
        s => return refuse(400, format!("batch {id} is already {}", s.unwrap_or("over"))),
    }
    st.data["batches"][&sb]["batches"][i]["state"] = json!("abandoned");
    st.data["batches"][&sb]["batches"][i]["abandoned_ms"] = json!(now_ms());
    let mut out = st.data["batches"][&sb]["batches"][i].clone();
    batch_settle(st, &sb, i);
    out["status"] = batch_status(&out);
    ok(json!({ "batch": out }))
}
