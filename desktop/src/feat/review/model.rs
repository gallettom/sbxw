//! The diff review's pure part: a hunk as groups of lines, a selection as
//! the side, lines and quote of a remark, where each remark shows, what
//! state it is in, the left column. No state, no call: `mod.rs` holds those.
//!
//! Everything read here is data: paths, hunk headers and line texts come
//! from a repository an agent wrote, remarks from the person, answers from
//! agents. They are copied into strings the screen draws as text.

use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};

/// Columns a tab advances to (the next multiple).
const TAB: usize = 4;
/// A card's quote, in characters (the whole quote goes to the daemon).
pub const QUOTE_SHOWN: usize = 600;
/// A path in the left column, in characters (its end is kept: the name).
pub const PATH_SHOWN: usize = 38;

/// A line as it is drawn: tabs as spaces to the next multiple of four,
/// every other control character as its picture (U+2400...), so nothing in
/// a line moves the text after it. The remark's quote never uses this: it
/// is the line as the patch gives it.
pub fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut col = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let n = TAB - col % TAB;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            c if (c as u32) < 0x20 => {
                out.push(char::from_u32(0x2400 + c as u32).unwrap_or('\u{fffd}'));
                col += 1;
            }
            '\u{7f}' => {
                out.push('\u{2421}');
                col += 1;
            }
            c => {
                out.push(c);
                col += 1;
            }
        }
    }
    out
}

/// `add`, `del` or `ctx`, as Commits names a group's kind.
pub fn kind_of(line: &J) -> &'static str {
    match line["kind"].as_str() {
        Some("added") => "add",
        Some("removed") => "del",
        _ => "ctx",
    }
}

fn lines_of(hunk: &J) -> &[J] {
    hunk["lines"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Digits the widest line number of these hunks takes (3 at least).
pub fn number_width(hunks: &[J]) -> usize {
    let max = hunks.iter().flat_map(lines_of).flat_map(|l| [l["old"].as_u64(), l["new"].as_u64()]).flatten().max().unwrap_or(0);
    max.to_string().len().max(3)
}

/// What stands beside a line: its old number, its new number, its sign.
pub fn gutter(line: &J, w: usize) -> String {
    let n = |v: &J| v.as_u64().map(|n| n.to_string()).unwrap_or_default();
    let sign = match kind_of(line) {
        "add" => '+',
        "del" => '-',
        _ => ' ',
    };
    format!("{:>w$} {:>w$} {sign}", n(&line["old"]), n(&line["new"]))
}

/// A hunk as groups: one per run of lines of one kind, cut also after each
/// line of `breaks` (a remark's card, or the field being written, goes
/// there) and after a line with no newline at the end of its file. Each
/// `{kind, first, code, gutter}`: `first` the index of its first line in the
/// hunk, `code` the lines as drawn, `gutter` what stands beside each.
pub fn groups(hunk: &J, breaks: &BTreeSet<usize>, w: usize) -> Vec<J> {
    let mut out: Vec<J> = vec![];
    let mut cut = true;
    for (i, l) in lines_of(hunk).iter().enumerate() {
        let kind = kind_of(l);
        if cut || out.last().is_none_or(|g| g["kind"] != kind) {
            out.push(json!({ "kind": kind, "first": i, "code": [], "gutter": [] }));
        }
        let g = out.last_mut().unwrap();
        g["code"].as_array_mut().unwrap().push(shown(l["text"].as_str().unwrap_or("")).into());
        g["gutter"].as_array_mut().unwrap().push(gutter(l, w).into());
        cut = breaks.contains(&i);
        if l["no_newline"] == true {
            g["note"] = "No newline at the end of the file".into();
            cut = true;
        }
    }
    out
}

/// The index of a group's last line in its hunk.
pub fn last_line(group: &J) -> usize {
    group["first"].as_u64().unwrap_or(0) as usize + group["code"].as_array().map_or(1, |c| c.len().max(1)) - 1
}

/// The key of the text that draws lines of hunk `h` from line `first` on.
pub fn line_key(h: usize, first: usize) -> String {
    format!("rv-l-{h}-{first}")
}

/// A drawn text's key as `(hunk, first line)`.
pub fn parse_key(key: &str) -> Option<(usize, usize)> {
    let (h, i) = key.strip_prefix("rv-l-")?.split_once('-')?;
    Some((h.parse().ok()?, i.parse().ok()?))
}

/// The line byte `off` of a text falls on, the text being the hunk's lines
/// from `first` on as drawn, joined by new lines. `start`: the selection
/// begins there, so a byte on a line's own new line means the next line
/// (nothing of this one is selected), unless the line is empty.
fn line_at(hunk: &J, first: usize, off: usize, start: bool) -> Option<usize> {
    let lines = lines_of(hunk);
    let mut pos = 0;
    for (i, l) in lines.iter().enumerate().skip(first) {
        let len = shown(l["text"].as_str().unwrap_or("")).len();
        if off <= pos + len {
            let at_end = off == pos + len && len > 0;
            return Some(if start && at_end && i + 1 < lines.len() { i + 1 } else { i });
        }
        pos += len + 1;
    }
    None
}

/// What a selection is a remark on.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    /// The hunk's index in the file, and the indexes in it of the first and
    /// the last line remarked on (the remark shows under the last).
    pub hunk: usize,
    pub first: usize,
    pub after: usize,
    pub side: &'static str,
    pub from: u64,
    pub to: u64,
    /// The exact text of those lines, one per line.
    pub quote: String,
    pub header: String,
    /// Lines of the selection that are on the other side, left out.
    pub dropped: usize,
}

/// A selection in the open file as a remark's place. `key` and `from`: the
/// first text touched and where in it; `end_key` and `to`: the last one and
/// where it ends (excluded). The side is `new` when an added line is
/// selected (its added and context lines), else `old` when a removed line is
/// (removed and context), else `new`. Refused in words when it is not lines
/// of one hunk.
pub fn anchor(hunks: &[J], key: &str, from: usize, end_key: &str, to: usize) -> Result<Anchor, String> {
    let none = || "Select lines of the diff to remark on them.".to_string();
    let (h, first) = parse_key(key).ok_or_else(none)?;
    let (h2, first2) = parse_key(end_key).ok_or_else(none)?;
    if h != h2 {
        return Err("Select lines within one hunk: a remark is on lines of one hunk. For more, remark on the file.".into());
    }
    let hunk = hunks.get(h).ok_or_else(none)?;
    if to == 0 || (first == first2 && to <= from) {
        return Err(none());
    }
    let b = line_at(hunk, first2, to - 1, false).ok_or_else(none)?;
    let a = line_at(hunk, first, from, true).ok_or_else(none)?.min(b);
    let span = &lines_of(hunk)[a..=b];
    let has = |k: &str| span.iter().any(|l| kind_of(l) == k);
    let (side, skip, num) = if has("add") || !has("del") { ("new", "del", "new") } else { ("old", "add", "old") };
    let mine: Vec<(usize, &J)> = span.iter().enumerate().filter(|(_, l)| kind_of(l) != skip).map(|(i, l)| (a + i, l)).collect();
    let (Some((first, f)), Some((after, t))) = (mine.first(), mine.last()) else { return Err(none()) };
    let (Some(from_n), Some(to_n)) = (f[num].as_u64(), t[num].as_u64()) else { return Err(none()) };
    if to_n < from_n || to_n - from_n + 1 != mine.len() as u64 {
        return Err("These lines are not one run of the file: select fewer.".into());
    }
    let quote = mine.iter().map(|(_, l)| l["text"].as_str().unwrap_or("")).collect::<Vec<_>>().join("\n");
    Ok(Anchor { hunk: h, first: *first, after: *after, side, from: from_n, to: to_n, quote, header: hunk["header"].as_str().unwrap_or("").to_string(), dropped: span.len() - mine.len() })
}

/// "line 12", "lines 12-14", "lines 8-9, old side": the side and lines a
/// remark is really on.
pub fn lines_label(side: &str, from: u64, to: u64) -> String {
    let l = if from == to { format!("line {from}") } else { format!("lines {from}-{to}") };
    if side == "old" {
        format!("{l}, old side")
    } else {
        l
    }
}

/// `@@ -a,b +c,d @@` of a hunk header (what follows it, git's function
/// name, can change while the hunk is the same).
pub fn header_core(h: &str) -> &str {
    match h.find(" @@") {
        Some(i) if h.starts_with("@@") => &h[..i + 3],
        _ => h,
    }
}

/// Where a remark of the open file shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Under line `after` of hunk `hunk`; its lines are `first..=after`.
    Lines { hunk: usize, first: usize, after: usize },
    /// Under a hunk's header.
    Hunk(usize),
    /// Under the file's header.
    File,
    /// Apart from the lines, with its quote: outdated, or its lines are not
    /// in the hunks read.
    Apart,
}

pub fn place(remark: &J, hunks: &[J]) -> Place {
    if remark["outdated"] == true {
        return Place::Apart;
    }
    match remark["kind"].as_str() {
        Some("file") => Place::File,
        Some("hunk") => {
            let core = header_core(remark["hunk"].as_str().unwrap_or(""));
            hunks.iter().position(|h| header_core(h["header"].as_str().unwrap_or("")) == core).map_or(Place::Apart, Place::Hunk)
        }
        _ => {
            let (Some(from), Some(to)) = (remark["lines"][0].as_u64(), remark["lines"][1].as_u64()) else { return Place::Apart };
            let (num, skip) = if remark["side"] == "old" { ("old", "add") } else { ("new", "del") };
            for (h, hunk) in hunks.iter().enumerate() {
                let on: Vec<usize> = lines_of(hunk).iter().enumerate().filter(|(_, l)| kind_of(l) != skip && l[num].as_u64().is_some_and(|n| (from..=to).contains(&n))).map(|(i, _)| i).collect();
                if on.len() as u64 == to - from + 1 {
                    return Place::Lines { hunk: h, first: on[0], after: on[on.len() - 1] };
                }
            }
            Place::Apart
        }
    }
}

/// Whom a remark or a round is for, as the screen says it.
pub fn who(to: &str) -> String {
    match to.strip_prefix("thread:") {
        Some(t) => t.to_string(),
        None => "the lead".into(),
    }
}

pub fn kind_label(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "comment" => ("Comment", "neutral"),
        "unclear" => ("unclear", "blue"),
        "split" => ("split", "amber"),
        "file" => ("On the file", "neutral"),
        "hunk" => ("On the hunk", "neutral"),
        "global" => ("General", "neutral"),
        _ => ("Remark", "neutral"),
    }
}

/// Slice 1's outcome words (`plan-review.luau`), by the daemon's name.
pub fn outcome_label(outcome: &str) -> (&'static str, &'static str) {
    match outcome {
        "done" => ("Done", "green"),
        "partly" => ("Partly", "amber"),
        "not_done" => ("Not done", "red"),
        "question" => ("Question back", "purple"),
        _ => ("Answered", "neutral"),
    }
}

/// A remark's state: `draft`, `sent` or `answered` (outdated is said
/// beside it: a remark of any state can be).
pub fn state_of(remark: &J) -> &'static str {
    if remark["draft"] == true {
        "draft"
    } else if remark["outcome"].is_object() {
        "answered"
    } else {
        "sent"
    }
}

/// The number of a remark's id (`r3` is 3): what its badge shows, and what
/// the agents call it.
pub fn number(remark: &J) -> u64 {
    remark["id"].as_str().and_then(|i| i.strip_prefix('r')).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Where a remark is, in words: its file, then the side and lines it is on.
pub fn where_label(remark: &J) -> String {
    let file = remark["file"].as_str().unwrap_or("");
    match remark["kind"].as_str() {
        Some("global") => "the whole diff".into(),
        Some("file") => file.to_string(),
        Some("hunk") => format!("{file} · {}", header_core(remark["hunk"].as_str().unwrap_or(""))),
        _ => match (remark["lines"][0].as_u64(), remark["lines"][1].as_u64()) {
            (Some(a), Some(b)) => format!("{file} · {}", lines_label(remark["side"].as_str().unwrap_or("new"), a, b)),
            _ => file.to_string(),
        },
    }
}

/// A remark as a card: every word of it is data, drawn as text.
pub fn card(remark: &J) -> J {
    let kind = remark["kind"].as_str().unwrap_or("");
    let (label, tone) = kind_label(kind);
    let state = state_of(remark);
    let to = remark["to"].as_str().unwrap_or("lead");
    let state_label = match state {
        "draft" => "Draft".to_string(),
        _ => format!("Sent to {}, round {}", who(to), remark["round"].as_u64().unwrap_or(0)),
    };
    let outcome = match &remark["outcome"] {
        o if o.is_object() => {
            let (l, t) = outcome_label(o["outcome"].as_str().unwrap_or(""));
            let by = who(o["by"].as_str().unwrap_or("lead"));
            let by = by.strip_prefix("the ").map_or(by.clone(), |r| format!("The {r}"));
            json!({ "label": l, "tone": t, "answer": o["answer"].as_str().unwrap_or(""), "by": by })
        }
        _ => J::Null,
    };
    let quote = remark["quote"].as_str().unwrap_or("");
    let lines = match (remark["lines"][0].as_u64(), remark["lines"][1].as_u64()) {
        (Some(a), Some(b)) => lines_label(remark["side"].as_str().unwrap_or("new"), a, b).into(),
        _ => J::Null,
    };
    json!({
        "id": remark["id"], "n": number(remark), "kind": kind, "kind_label": label, "tone": tone,
        "where": where_label(remark), "lines": lines, "file": remark["file"],
        "quote": crate::feat::threads::model::clip(quote, QUOTE_SHOWN), "text": remark["text"].as_str().unwrap_or(""),
        "state": state, "state_label": state_label, "to": to, "to_label": who(to),
        "outdated": remark["outdated"] == true,
        "passed_to": remark["passed_to"], "outcome": outcome,
    })
}

/// Every remark of a round, in full, as the confirmation's preview lists
/// them before a send: numbered by id, each with its place, the lines it
/// quotes and the person's words.
pub fn preview(remarks: &[&J]) -> String {
    let mut out = String::new();
    for r in remarks {
        let (label, _) = kind_label(r["kind"].as_str().unwrap_or(""));
        out += &format!("{}. {label} · {}\n", number(r), where_label(r));
        for q in r["quote"].as_str().unwrap_or("").lines() {
            out += &format!("   > {q}\n");
        }
        for t in r["text"].as_str().unwrap_or("").lines() {
            out += &format!("   {t}\n");
        }
    }
    out.trim_end().to_string()
}

/// Whether a file's viewed mark holds: the daemon keeps the blob marked,
/// and a mark holds while the file's blob is that one (the blob at head, or
/// the merge base's for a deleted file).
pub fn file_viewed(review: &J, file: &J) -> bool {
    let blob = file["blob"].as_str().or(file["old_blob"].as_str()).unwrap_or("");
    file["path"].as_str().and_then(|p| review["viewed"][p].as_str()).is_some_and(|b| b == blob)
}

/// A LIGHT answer laid over the review held: everything it carries
/// replaces what was held; the range's files, chapters and progress, which
/// it does not carry, stay, each file's viewed mark read again. `reanchored`
/// and `unavailable` are a full read's to say: a LIGHT answer carries them
/// empty, and that never erases what the last full read said.
pub fn merge_light(held: &mut J, light: &J) {
    let Some(l) = light.as_object() else { return };
    if !held.is_object() {
        *held = json!({});
    }
    for (k, v) in l {
        if k != "reanchored" && k != "unavailable" {
            held[k.as_str()] = v.clone();
        }
    }
    let marks = held.clone();
    if let Some(files) = held["files"].as_array_mut() {
        for f in files {
            f["viewed"] = file_viewed(&marks, f).into();
        }
    }
}

/// A path cut to its end (the name counts most), at a `/` when one fits.
pub fn short_path(path: &str, max: usize) -> String {
    let n = path.chars().count();
    if n <= max {
        return path.to_string();
    }
    let tail: String = path.chars().skip(n - (max - 1)).collect();
    match tail.find('/') {
        Some(i) if i + 1 < tail.len() => format!("…{}", &tail[i..]),
        _ => format!("…{tail}"),
    }
}

fn status_label(f: &J) -> String {
    let from = f["old_path"].as_str().unwrap_or("");
    match f["status"].as_str() {
        Some("added") => "new file".into(),
        Some("deleted") => "deleted".into(),
        Some("renamed") => format!("renamed from {from}"),
        Some("copied") => format!("copied from {from}"),
        Some("type_changed") => "type changed".into(),
        _ => String::new(),
    }
}

/// A file as a row of the left column (and the head of the centre).
pub fn file_row(f: &J, open: Option<&str>, per_file: &BTreeMap<String, (usize, usize)>) -> J {
    let path = f["path"].as_str().unwrap_or("");
    let (remarks, drafts) = per_file.get(path).copied().unwrap_or((0, 0));
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    json!({
        "path": path, "label": short_path(path, PATH_SHOWN), "name": name, "dir": dir, "status": status_label(f),
        "added": f["added"], "removed": f["removed"], "binary": f["binary"] == true,
        "viewed": f["viewed"] == true, "open": open == Some(path), "remarks": remarks, "drafts": drafts,
    })
}

/// How many remarks each file holds, and how many of them are drafts.
pub fn remarks_per_file(review: &J) -> BTreeMap<String, (usize, usize)> {
    let mut m: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for r in review["remarks"].as_array().into_iter().flatten() {
        if let Some(f) = r["file"].as_str().filter(|f| !f.is_empty()) {
            let e = m.entry(f.to_string()).or_default();
            e.0 += 1;
            e.1 += usize::from(r["draft"] == true);
        }
    }
    m
}

/// The left column: the lead's chapters with their files when the review
/// has chapters, else one untitled group of the files in the range's order;
/// through the filter (a part of a path, any case). A chapter left with no
/// file is not shown. Each group `{title, sentence, rest, files}`, a file a
/// [`file_row`] with `part` (the chapter holds only some of its hunks) and
/// `fallback` (a hunk the chapter named is gone: the file stands in).
pub fn left(review: &J, filter: &str, open: Option<&str>) -> Vec<J> {
    let f = filter.trim().to_lowercase();
    let keep = |p: &str| f.is_empty() || p.to_lowercase().contains(&f);
    let per = remarks_per_file(review);
    let files: Vec<&J> = review["files"].as_array().into_iter().flatten().collect();
    let chapters = review["chapters"].as_array().filter(|c| !c.is_empty());
    let Some(chapters) = chapters else {
        let rows: Vec<J> = files.iter().filter(|x| keep(x["path"].as_str().unwrap_or(""))).map(|x| file_row(x, open, &per)).collect();
        return if rows.is_empty() { vec![] } else { vec![json!({ "title": J::Null, "sentence": "", "rest": false, "files": rows })] };
    };
    let mut out = vec![];
    for c in chapters {
        let rows: Vec<J> = c["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| keep(p["path"].as_str().unwrap_or("")))
            .filter_map(|p| {
                let file = files.iter().find(|x| x["path"] == p["path"])?;
                let mut row = file_row(file, open, &per);
                row["part"] = (p["whole"] == false).into();
                row["fallback"] = (p["fallback"] == true).into();
                Some(row)
            })
            .collect();
        if !rows.is_empty() {
            out.push(json!({ "title": c["title"], "sentence": c["sentence"].as_str().unwrap_or(""), "rest": c["rest"] == true, "files": rows }));
        }
    }
    out
}

/// The paths of the left column, in its order, each once: what Up and Down
/// walk.
pub fn order(groups: &[J]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    groups.iter().flat_map(|g| g["files"].as_array().into_iter().flatten()).filter_map(|f| f["path"].as_str()).filter(|p| seen.insert(p.to_string())).map(str::to_string).collect()
}

/// Why a file has no line to show, in words; `None` when it has hunks.
pub fn no_hunks_words(patch: &J) -> Option<String> {
    let file = &patch["file"];
    if let Some(t) = patch["too_large"].as_object() {
        let lines = t.get("lines").and_then(J::as_u64).unwrap_or(0);
        let bytes = t.get("bytes").and_then(J::as_u64).unwrap_or(0);
        return Some(format!("Too large to review here: {lines} changed lines, {}. A file is shown up to 6000 lines and 256 KB; read this one in a terminal with git diff.", crate::feat::files::view::size_label(bytes)));
    }
    if file["binary"] == true {
        return Some("Binary file: named, not shown. A remark on the file still goes to the round.".into());
    }
    if patch["hunks"].as_array().is_none_or(|h| h.is_empty()) {
        let mode = match (file["old_mode"].as_str(), file["new_mode"].as_str()) {
            (Some(a), Some(b)) if a != b => format!(" Its mode went from {a} to {b}."),
            _ => String::new(),
        };
        return Some(format!("No line changed: a mode change, a pure rename or an empty file.{mode}"));
    }
    None
}
