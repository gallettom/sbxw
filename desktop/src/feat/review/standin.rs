//! The stand-in daemon's review routes, for fixtures and tests.
//!
//! A fixture holds the daemon's answers: `daemon.review["<sandbox>/<plan>/
//! <source>"] = { review, patches }`. `review` is the stored review with the
//! range's `files`, `files_more`, `chapters`, and what a full read may say
//! (`reanchored`, said once; `unavailable`); `patches` is each file's
//! `{ hunks, too_large }` by path. The routes compute what the daemon
//! computes (counts, lines, progress, each file's viewed mark), change the
//! fixture's copy on a write, and refuse in the daemon's words.

use super::model;
use crate::feat::{match_path, query, Standin};
use serde_json::{json, Value as J};

const P: &str = "/api/sandboxes/{name}/plans/{id}/review/{source}";

fn no(code: u16, words: impl Into<String>) -> Option<(u16, J)> {
    Some((code, json!({ "ok": false, "error": words.into() })))
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// What every answer carries (the daemon's `review_json` without files).
fn light(r: &J) -> J {
    let remarks: Vec<&J> = r["remarks"].as_array().into_iter().flatten().collect();
    let sent: Vec<&&J> = remarks.iter().filter(|x| x["draft"] != true).collect();
    let answered = sent.iter().filter(|x| x["outcome"].is_object()).count();
    let unanswered = sent.len() - answered;
    let last = r["rounds"].as_array().into_iter().flatten().filter_map(|x| x["n"].as_u64()).max();
    let round_line = last.map(|n| {
        let of: Vec<&&&J> = sent.iter().filter(|x| x["round"] == n).collect();
        let done = of.iter().filter(|x| x["outcome"].is_object()).count();
        format!("Round {n} sent: {done} of {} remark{} answered", of.len(), plural(of.len()))
    });
    json!({
        "plan": r["plan"], "sandbox": r["sandbox"], "source": r["source"], "label": r["label"],
        "base": r["base"], "merge_base": r["merge_base"], "head": r["head"],
        "created_ms": r["created_ms"], "updated_ms": r["updated_ms"],
        "counts": {
            "drafts": remarks.len() - sent.len(), "sent": sent.len(), "answered": answered, "unanswered": unanswered,
            "outdated": remarks.iter().filter(|x| x["outdated"] == true).count(),
        },
        "round_line": round_line,
        "unanswered_line": (unanswered > 0).then(|| format!("{unanswered} remark{} sent, not answered yet", plural(unanswered))),
        "merge_label": (unanswered > 0).then_some("Merge anyway"),
        "remarks": r["remarks"].as_array().cloned().unwrap_or_default(),
        "rounds": r["rounds"].as_array().cloned().unwrap_or_default(),
        "viewed": if r["viewed"].is_object() { r["viewed"].clone() } else { json!({}) },
        "reanchored": J::Null, "unavailable": J::Null,
    })
}

fn progress(r: &J) -> J {
    let files: Vec<&J> = r["files"].as_array().into_iter().flatten().collect();
    let viewed = files.iter().filter(|f| model::file_viewed(r, f)).count();
    json!({ "viewed": viewed, "total": files.len(), "line": format!("{viewed} of {} file{} viewed", files.len(), plural(files.len())) })
}

/// A full read: [`light`], and the range unless the review is unavailable.
fn full(r: &J) -> J {
    let mut v = light(r);
    v["reanchored"] = r["reanchored"].clone();
    v["unavailable"] = r["unavailable"].clone();
    if r["unavailable"].is_string() {
        return v;
    }
    let files: Vec<J> = r["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let mut f = f.clone();
            f["viewed"] = model::file_viewed(r, &f).into();
            f
        })
        .collect();
    v["files"] = files.into();
    v["files_more"] = r["files_more"].as_u64().unwrap_or(0).into();
    v["progress"] = progress(r);
    v["chapters"] = r["chapters"].as_array().cloned().unwrap_or_default().into();
    v
}

/// The head a write was drawn on is the review's, else the daemon's 409.
fn head_is(r: &J, body: &J) -> Result<(), (u16, J)> {
    let head = r["head"].as_str().unwrap_or("");
    if body["head"].as_str() == Some(head) {
        return Ok(());
    }
    Err((409, json!({ "ok": false, "error": format!("the diff moved to {} since this was drawn: read it again", short(head)) })))
}

fn addressee(plans: &J, plan: &str, to: &J) -> Result<String, String> {
    let to = to.as_str().unwrap_or("lead");
    match to.strip_prefix("thread:") {
        _ if to == "lead" => Ok(to.into()),
        Some(t) => {
            let threads = plans.as_array().into_iter().flatten().find(|p| p["id"] == plan).and_then(|p| p["threads"].as_array());
            if threads.is_some_and(|ts| ts.iter().any(|x| x["name"] == t)) {
                Ok(to.into())
            } else {
                Err(format!("{t} is not a thread of plan {plan}"))
            }
        }
        None => Err(format!("{to:?} is not lead or thread:<name>")),
    }
}

/// A draft as the core checks it, then stored: its id.
fn draft(r: &mut J, body: &J, to: String) -> Result<String, String> {
    let kind = body["kind"].as_str().unwrap_or("");
    let text = body["text"].as_str().unwrap_or("").trim();
    if !matches!(kind, "comment" | "unclear" | "split" | "file" | "hunk" | "global") {
        return Err(format!("{kind:?} is not a kind of remark"));
    }
    if matches!(kind, "comment" | "file" | "hunk" | "global") && text.is_empty() {
        return Err("a remark of that kind needs words".into());
    }
    let file = body["file"].as_str().unwrap_or("");
    if kind != "global" && !r["files"].as_array().into_iter().flatten().any(|f| f["path"] == file) {
        return Err(format!("{file} is not in the range"));
    }
    let on_lines = matches!(kind, "comment" | "unclear" | "split");
    if on_lines {
        let (Some(from), Some(to)) = (body["lines"][0].as_u64(), body["lines"][1].as_u64()) else { return Err("a remark on lines names its lines".into()) };
        if from < 1 || from > to {
            return Err("a remark's lines go from 1 up, first to last".into());
        }
        let quoted = body["quote"].as_str().unwrap_or("").split('\n').count() as u64;
        if quoted != to - from + 1 {
            return Err(format!("the quote has {quoted} line{} for {} line{} of the file", plural(quoted as usize), to - from + 1, plural((to - from + 1) as usize)));
        }
    }
    let head = r["head"].clone();
    if !r["remarks"].is_array() {
        r["remarks"] = json!([]);
    }
    let list = r["remarks"].as_array_mut().unwrap();
    // A second general comment to the same addressee replaces the first's words.
    if kind == "global" {
        if let Some(g) = list.iter_mut().find(|x| x["draft"] == true && x["kind"] == "global" && x["to"] == to.as_str()) {
            g["text"] = text.into();
            return Ok(g["id"].as_str().unwrap_or("").to_string());
        }
    }
    let id = format!("r{}", list.iter().map(model::number).max().unwrap_or(0) + 1);
    let mut x = json!({ "id": id, "kind": kind, "text": text, "to": to, "head": head, "at": head, "created_ms": crate::feat::now_ms(), "draft": true });
    if kind != "global" {
        x["file"] = file.into();
    }
    if on_lines {
        x["side"] = body["side"].as_str().unwrap_or("new").into();
        x["lines"] = body["lines"].clone();
        x["quote"] = body["quote"].clone();
    }
    if on_lines || kind == "hunk" {
        x["hunk"] = body["hunk"].clone();
    }
    list.push(x);
    Ok(id)
}

pub fn standin(st: &mut Standin, method: &str, path: &str, body: &J) -> Option<(u16, J)> {
    let tails = ["", "/file", "/remarks", "/remarks/{remark}", "/remarks/{remark}/drop", "/send", "/viewed"];
    let (tail, c) = tails.iter().find_map(|t| match_path(&format!("{P}{t}"), path).map(|c| (*t, c)))?;
    let (sandbox, plan, source) = (c[0].1.clone(), c[1].1.clone(), c[2].1.clone());
    let key = format!("{sandbox}/{plan}/{source}");
    let plans = st.data["plans"].clone();
    if !st.data["review"][key.as_str()]["review"].is_object() {
        return no(404, format!("no plan {plan} in {sandbox} with a review of {source}"));
    }
    let entry = &mut st.data["review"][key.as_str()];
    match (method, tail) {
        ("GET", "") => {
            let v = full(&entry["review"]);
            // What moved is said once: the next read is of the new head.
            entry["review"]["reanchored"] = J::Null;
            Some((200, json!({ "ok": true, "review": v })))
        }
        ("GET", "/file") => {
            let p = query(path, "path").unwrap_or_default();
            let r = &entry["review"];
            if r["unavailable"].is_string() {
                return no(502, r["unavailable"].as_str().unwrap_or(""));
            }
            let Some(file) = r["files"].as_array().into_iter().flatten().find(|f| f["path"] == p.as_str()) else { return no(404, format!("{p} is not in the range")) };
            let stored = &entry["patches"][p.as_str()];
            Some((
                200,
                json!({
                    "ok": true,
                    "patch": {
                        "merge_base": r["merge_base"], "head": r["head"], "file": file,
                        "hunks": stored["hunks"].as_array().cloned().unwrap_or_default(), "too_large": stored["too_large"],
                    },
                    "viewed": model::file_viewed(r, file),
                }),
            ))
        }
        ("POST", "/remarks") => {
            let r = &mut entry["review"];
            if let Err(e) = head_is(r, body) {
                return Some(e);
            }
            let to = match addressee(&plans, &plan, &body["to"]) {
                Ok(t) => t,
                Err(e) => return no(400, e),
            };
            match draft(r, body, to) {
                Ok(id) => Some((200, json!({ "ok": true, "remark": id, "review": light(r) }))),
                Err(e) => no(400, e),
            }
        }
        ("POST", "/remarks/{remark}") | ("POST", "/remarks/{remark}/drop") => {
            let id = c[3].1.as_str();
            let r = &mut entry["review"];
            let Some(i) = r["remarks"].as_array().and_then(|l| l.iter().position(|x| x["id"] == id && x["draft"] == true)) else { return no(400, format!("no draft {id}: a sent remark is not edited or dropped")) };
            if tail.ends_with("/drop") {
                r["remarks"].as_array_mut().unwrap().remove(i);
            } else {
                if let Some(t) = body["text"].as_str() {
                    let kind = r["remarks"][i]["kind"].as_str().unwrap_or("");
                    if matches!(kind, "comment" | "file" | "hunk" | "global") && t.trim().is_empty() {
                        return no(400, "a remark of that kind needs words");
                    }
                    r["remarks"][i]["text"] = t.trim().into();
                }
                if !body["to"].is_null() {
                    match addressee(&plans, &plan, &body["to"]) {
                        Ok(t) => r["remarks"][i]["to"] = t.into(),
                        Err(e) => return no(400, e),
                    }
                }
            }
            Some((200, json!({ "ok": true, "review": light(r) })))
        }
        ("POST", "/send") => {
            let r = &mut entry["review"];
            let to = match addressee(&plans, &plan, &body["to"]) {
                Ok(t) => t,
                Err(e) => return no(400, e),
            };
            let n = r["rounds"].as_array().into_iter().flatten().filter_map(|x| x["n"].as_u64()).max().unwrap_or(0) + 1;
            let mut ids = vec![];
            for x in r["remarks"].as_array_mut().into_iter().flatten().filter(|x| x["draft"] == true && x["to"] == to.as_str()) {
                x.as_object_mut().unwrap().remove("draft");
                x["round"] = n.into();
                ids.push(x["id"].clone());
            }
            if ids.is_empty() {
                return no(400, format!("no remark to {to} to send"));
            }
            let round = json!({ "n": n, "to": to, "sent_ms": crate::feat::now_ms(), "head": r["head"], "remarks": ids });
            if !r["rounds"].is_array() {
                r["rounds"] = json!([]);
            }
            r["rounds"].as_array_mut().unwrap().push(round);
            Some((200, json!({ "ok": true, "round": n, "review": light(r) })))
        }
        ("POST", "/viewed") => {
            let r = &mut entry["review"];
            if let Err(e) = head_is(r, body) {
                return Some(e);
            }
            let p = body["path"].as_str().unwrap_or("");
            let Some(file) = r["files"].as_array().into_iter().flatten().find(|f| f["path"] == p) else { return no(404, format!("{p} is not in the range")) };
            let blob = file["blob"].as_str().or(file["old_blob"].as_str()).unwrap_or("").to_string();
            if !r["viewed"].is_object() {
                r["viewed"] = json!({});
            }
            if body["viewed"].as_bool().unwrap_or(true) {
                r["viewed"][p] = blob.into();
            } else {
                r["viewed"].as_object_mut().unwrap().remove(p);
            }
            let mut v = light(r);
            v["progress"] = progress(r);
            Some((200, json!({ "ok": true, "review": v })))
        }
        _ => no(405, "not a review route"),
    }
}
