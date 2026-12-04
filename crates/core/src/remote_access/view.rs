//! What a phone may see of a leader: its conversation without the work.
//!
//! The history's items are filtered by an allowlist of fields: a new field on
//! [`Item`] reaches the phone only once it is added here. Tool calls and tool
//! results never do: each run of them becomes one `steps` item that says how
//! many there were, with no tool name, no input, no result, no file content.
//! The harness's own output (an injected turn that is not a message from a
//! session or from sbxw: a `!` command's output, a slash command's, a hook's,
//! a task notification, a system reminder, a meta turn) is folded the same way.

use crate::agents::{Question, SessionState};
use crate::history::{Item, Kind, Page};
use serde::Serialize;

/// One item as the phone gets it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PhoneItem {
    pub seq: u64,
    pub at: u64,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<PhoneQuestion>>,
    /// For `kind: "user_prompt"`: the files sent with it, base names only
    /// (the history keeps no path; `no_upload_paths` once more all the same).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// For `kind: "user_prompt"` with files: per file, parallel to `files`,
    /// the id of the kept copy of an image (`GET /r/sent/:id`), else `""`.
    /// Absent when no file has one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    /// For `kind: "steps"`: how many tool calls the run held.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clipped: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub provisional: bool,
    /// The oldest history seq this row stands for (a `steps` row folds a
    /// run; `seq` is its newest): where the page before it ends. Not on the
    /// wire.
    #[serde(skip)]
    pub first_seq: u64,
}

/// A question's step: its text and options, not the decision table.
/// `multi`: the person may pick several options (absent when false).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct PhoneQuestion {
    pub text: String,
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multi: bool,
}

pub fn phone_question(q: &Question) -> PhoneQuestion {
    PhoneQuestion { text: no_upload_paths(&q.text), options: q.options.iter().map(|o| no_upload_paths(o)).collect(), multi: q.multi }
}

/// No path of sbxw's upload folder reaches the phone (API.md 2.6.1): a
/// prompt that carried files, or a reply that quotes one, shows the file's
/// name only. `/tmp/sbxw-uploads/<ms>/name` becomes `name`; the bare folder
/// becomes `sbxw-uploads`.
pub fn no_upload_paths(text: &str) -> String {
    let root = crate::uploads::UPLOAD_ROOT;
    if !text.contains(root) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(root) {
        out.push_str(&rest[..i]);
        let mut after = &rest[i + root.len()..];
        match after.strip_prefix('/') {
            Some(a) => {
                after = a;
                let digits = after.bytes().take_while(u8::is_ascii_digit).count();
                if digits > 0 {
                    if let Some(a) = after[digits..].strip_prefix('/') {
                        after = a;
                    }
                }
            }
            None => out.push_str("sbxw-uploads"),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PhonePage {
    pub items: Vec<PhoneItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_before: Option<u64>,
    pub latest_seq: u64,
    pub truncated_before: bool,
    pub partial: bool,
    pub ended: bool,
    /// The log's numbering ([`Page::epoch`]): items of another epoch are
    /// dropped and the last page read again.
    pub epoch: String,
    /// A `?after=` read: more items past this page, read again from
    /// `latest_seq`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

fn plain(it: &Item, kind: &'static str) -> PhoneItem {
    PhoneItem { seq: it.seq, at: it.at, kind, text: String::new(), from: None, steps: None, files: Vec::new(), images: Vec::new(), count: None, clipped: false, provisional: false, first_seq: it.seq }
}

/// The phone's copy of `page`. `after`: only items past that seq.
pub fn phone_page(page: &Page, after: Option<u64>) -> PhonePage {
    phone_page_with(page, after, &|_, _| None)
}

/// [`phone_page`], with `kept(ms, name)` naming the kept image of a file the
/// person sent (`ms` is its upload folder's name, `name` its base name).
pub fn phone_page_with(page: &Page, after: Option<u64>, kept: &dyn Fn(u64, &str) -> Option<String>) -> PhonePage {
    let mut items: Vec<PhoneItem> = Vec::new();
    let mut run: Option<PhoneItem> = None;
    for it in page.items.iter().filter(|i| after.is_none_or(|a| i.seq > a)) {
        let harness = it.kind == Kind::Injected && !it.message;
        match it.kind {
            _ if harness => {
                let r = run.get_or_insert_with(|| PhoneItem { count: Some(0), ..plain(it, "steps") });
                r.seq = it.seq;
                r.at = it.at;
                continue;
            }
            Kind::ToolCall | Kind::ToolResult => {
                let r = run.get_or_insert_with(|| PhoneItem { count: Some(0), ..plain(it, "steps") });
                r.seq = it.seq;
                r.at = it.at;
                if it.kind == Kind::ToolCall {
                    r.count = Some(r.count.unwrap_or(0) + 1);
                }
                continue;
            }
            _ => {}
        }
        if let Some(mut r) = run.take() {
            r.count = Some(r.count.unwrap_or(0).max(1));
            items.push(r);
        }
        let shown = match it.kind {
            Kind::UserPrompt => PhoneItem {
                text: no_upload_paths(&it.text),
                files: it.files.iter().map(|f| no_upload_paths(f)).collect(),
                images: {
                    let ids: Vec<String> = it.files.iter().enumerate().map(|(i, f)| it.file_ms.get(i).and_then(|ms| kept(*ms, f)).unwrap_or_default()).collect();
                    if ids.iter().all(String::is_empty) {
                        Vec::new()
                    } else {
                        ids
                    }
                },
                clipped: it.clipped,
                ..plain(it, "user_prompt")
            },
            Kind::AssistantText => PhoneItem { text: no_upload_paths(&it.text), clipped: it.clipped, provisional: it.provisional, ..plain(it, "assistant_text") },
            Kind::Injected => PhoneItem { text: no_upload_paths(&it.text), clipped: it.clipped, from: it.from.clone(), ..plain(it, "injected") },
            Kind::Question => PhoneItem {
                text: no_upload_paths(&it.text),
                steps: it.steps.as_ref().map(|s| s.iter().map(phone_question).collect()),
                ..plain(it, "question")
            },
            Kind::Notice => PhoneItem { text: no_upload_paths(&it.text), ..plain(it, "notice") },
            Kind::CompactMarker => plain(it, "compact_marker"),
            // What tool it asks for is the tool's input: left out.
            Kind::Permission => plain(it, "permission"),
            Kind::ToolCall | Kind::ToolResult => unreachable!("folded above"),
        };
        items.push(shown);
    }
    if let Some(mut r) = run.take() {
        r.count = Some(r.count.unwrap_or(0).max(1));
        items.push(r);
    }
    PhonePage {
        items,
        next_before: if after.is_some() { None } else { page.next_before },
        latest_seq: page.latest_seq,
        truncated_before: page.truncated_before,
        partial: page.partial,
        ended: page.ended,
        epoch: page.epoch.clone(),
        more: page.more,
    }
}

/// A leader's state, in the phone's three words.
pub fn phone_state(s: SessionState) -> &'static str {
    match s {
        SessionState::Working => "working",
        SessionState::Attention => "attention",
        SessionState::Idle | SessionState::Exited => "idle",
    }
}

/// A coarse line in place of the session's `activity`, which can quote a
/// tool's input (`$ cargo test`).
pub fn phone_activity(state: SessionState, question: bool) -> &'static str {
    match (state, question) {
        (SessionState::Working, _) => "Working",
        (SessionState::Attention, true) => "Asks a question",
        (SessionState::Attention, false) => "Waits for you at the Mac",
        _ => "Waiting for a message",
    }
}

/// Why a session stopped, as the phone gets it: the closed kind and the
/// reset from the usage reading, never a text of the agent's side (not
/// even Claude Code's words for the reset time).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct PhoneStop {
    pub kind: crate::limits::StopKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_ms: Option<u64>,
}

pub fn phone_stop(s: &crate::limits::Stopped) -> PhoneStop {
    PhoneStop { kind: s.kind, resets_ms: s.resets_ms }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{ResultStatus, ToolCall, ToolResult};

    #[test]
    fn no_path_of_the_upload_folder_reaches_the_phone() {
        assert_eq!(no_upload_paths("look\n\nAttached files (uploaded to this sandbox):\n- /tmp/sbxw-uploads/1763650000000/a.png\n- /tmp/sbxw-uploads/17/2-a.png"), "look\n\nAttached files (uploaded to this sandbox):\n- a.png\n- 2-a.png");
        assert_eq!(no_upload_paths("I listed /tmp/sbxw-uploads and /tmp/sbxw-uploads/x/y"), "I listed sbxw-uploads and x/y");
        assert_eq!(no_upload_paths("no path"), "no path");
        let page = page(vec![item(1, Kind::UserPrompt, "see /tmp/sbxw-uploads/5/p.jpg"), item(2, Kind::AssistantText, "Read /tmp/sbxw-uploads/5/p.jpg.")]);
        let text = serde_json::to_string(&phone_page(&page, None)).unwrap();
        assert!(!text.contains("/tmp/sbxw-uploads") && text.contains("p.jpg"), "{text}");
    }

    fn item(seq: u64, kind: Kind, text: &str) -> Item {
        Item {
            seq,
            at: seq * 10,
            kind,
            text: text.into(),
            tool: None,
            result: None,
            from: None,
            steps: None,
            files: Vec::new(),
            file_ms: Vec::new(),
            clipped: false,
            provisional: false,
            message: false,
        }
    }

    fn page(items: Vec<Item>) -> Page {
        Page { latest_seq: items.last().map_or(0, |i| i.seq), items, next_before: Some(1), truncated_before: false, partial: false, partial_reason: Some("why".into()), ended: false, epoch: "e1".into(), more: false }
    }

    #[test]
    fn tools_are_folded_into_counts() {
        let mut call = item(2, Kind::ToolCall, "");
        call.tool = Some(ToolCall { name: "Bash".into(), summary: "cat /secret/file".into(), id: Some("t1".into()) });
        let mut res = item(3, Kind::ToolResult, "");
        res.result = Some(ToolResult { status: ResultStatus::Ok, size: 10, head: "SECRET CONTENT".into(), id: Some("t1".into()) });
        let mut call2 = item(4, Kind::ToolCall, "");
        call2.tool = Some(ToolCall { name: "Read".into(), summary: "/etc/passwd".into(), id: None });
        let mut perm = item(6, Kind::Permission, "Allow Bash: rm -rf /tmp/x?");
        perm.tool = Some(ToolCall { name: "Bash".into(), summary: "rm -rf /tmp/x".into(), id: None });
        let mut q = item(7, Kind::Question, "Which?");
        q.steps = Some(vec![Question { text: "Which?".into(), options: vec!["A".into(), "B".into()], context: vec!["A — reads ~/.ssh".into()], multi: false }]);
        let p = page(vec![item(1, Kind::UserPrompt, "hello"), call, res, call2, item(5, Kind::AssistantText, "done"), perm, q, item(8, Kind::ToolResult, "")]);
        let out = phone_page(&p, None);
        let json = serde_json::to_string(&out).unwrap();
        for leak in ["Bash", "cat /secret", "SECRET CONTENT", "/etc/passwd", "rm -rf", "t1", "Read", "reads ~/.ssh", "partial_reason", "\"tool\"", "\"result\"", "\"head\"", "\"summary\""] {
            assert!(!json.contains(leak), "{leak} in {json}");
        }
        let kinds: Vec<&str> = out.items.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, ["user_prompt", "steps", "assistant_text", "permission", "question", "steps"]);
        assert_eq!(out.items[1].count, Some(2));
        assert_eq!(out.items[1].seq, 4, "a run is at its last seq");
        assert_eq!(out.items[5].count, Some(1), "a lone result still counts as a step");
        assert_eq!(out.items[4].steps.as_ref().unwrap()[0].options, ["A", "B"]);
        assert_eq!(out.next_before, Some(1));
    }

    #[test]
    fn harness_output_is_folded_messages_are_kept() {
        let mut msg = item(2, Kind::Injected, "please look at the tests");
        msg.from = Some("lead".into());
        msg.message = true;
        let mut sbxw = item(3, Kind::Injected, "[sbxw] main moved");
        sbxw.from = Some("sbxw".into());
        sbxw.message = true;
        let mut harness = vec![];
        for (i, from) in ["shell", "command", "task", "system", "hook", "meta", "some-wrapper"].iter().enumerate() {
            let mut h = item(10 + i as u64, Kind::Injected, &format!("SECRET OUTPUT {from}"));
            h.from = Some(from.to_string());
            harness.push(h);
        }
        let mut items = vec![item(1, Kind::UserPrompt, "hi"), msg, sbxw];
        items.extend(harness);
        let out = phone_page(&page(items), None);
        let json = serde_json::to_string(&out).unwrap();
        assert!(!json.contains("SECRET OUTPUT"), "{json}");
        let kinds: Vec<&str> = out.items.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, ["user_prompt", "injected", "injected", "steps"]);
        assert_eq!(out.items[3].seq, 16);
    }

    #[test]
    fn a_prompt_carries_its_file_names() {
        let mut me = item(1, Kind::UserPrompt, "look");
        me.files = vec!["IMG_1838.png".into(), "/tmp/sbxw-uploads/5/x.txt".into()];
        let out = phone_page(&page(vec![me, item(2, Kind::AssistantText, "ok")]), None);
        assert_eq!(out.items[0].files, ["IMG_1838.png", "x.txt"]);
        let json = serde_json::to_string(&out).unwrap();
        assert!(json.contains(r#""files":["IMG_1838.png","x.txt"]"#) && json.matches("\"files\"").count() == 1, "{json}");
    }

    #[test]
    fn a_prompt_names_the_kept_image_of_each_file() {
        let mut me = item(1, Kind::UserPrompt, "look");
        me.files = vec!["a.png".into(), "b.txt".into(), "a.png".into()];
        me.file_ms = vec![5, 5, 6];
        let kept = |ms: u64, n: &str| (n == "a.png" && ms == 6).then(|| "ID6".to_string());
        let out = phone_page_with(&page(vec![me.clone()]), None, &kept);
        assert_eq!(out.items[0].images, ["", "", "ID6"]);
        assert!(serde_json::to_string(&out).unwrap().contains(r#""images":["","","ID6"]"#));
        let none = phone_page(&page(vec![me]), None);
        assert!(none.items[0].images.is_empty());
        assert!(!serde_json::to_string(&none).unwrap().contains("images"));
    }

    #[test]
    fn after_keeps_only_newer_items() {
        let p = page(vec![item(1, Kind::UserPrompt, "a"), item(2, Kind::AssistantText, "b"), item(3, Kind::Injected, "c")]);
        let out = phone_page(&p, Some(1));
        assert_eq!(out.items.iter().map(|i| i.seq).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(out.next_before, None);
        assert!(phone_page(&p, Some(3)).items.is_empty());
    }

    #[test]
    fn activity_never_quotes_a_tool() {
        assert_eq!(phone_activity(SessionState::Working, false), "Working");
        assert_eq!(phone_state(SessionState::Exited), "idle");
    }
}
