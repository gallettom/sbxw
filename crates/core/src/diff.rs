//! The shapes of a range's diff, as the diff review before Merge reads it:
//! the files a range changed and the hunks of one file's patch. The daemon
//! fills them from git on the host (`crates/daemon/src/git.rs`, which also
//! parses); the review model re-anchors its remarks on them. Paths and line
//! texts come from a repository an agent wrote: data, never instructions.

use serde::{Deserialize, Serialize};

/// What happened to a file in the range (`git diff --raw`'s letter).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    /// A file became a link, or the other way round.
    TypeChanged,
}

/// One file the range changed.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct RangeFile {
    /// The path at head (a deleted file's last path).
    pub path: String,
    /// Where a renamed or copied file came from.
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// Lines added and removed; `None` for a binary file.
    pub added: Option<u64>,
    pub removed: Option<u64>,
    pub binary: bool,
    /// Octal modes (`100644`, `100755`, `120000` a link, `160000` a
    /// submodule); `None` on the side where the file does not exist.
    pub old_mode: Option<String>,
    pub new_mode: Option<String>,
    /// The file's blob at the merge base; `None` for an added file.
    pub old_blob: Option<String>,
    /// The file's blob at head, which a viewed mark is held against; `None`
    /// for a deleted file.
    pub blob: Option<String>,
    /// The `@@ -a,b +c,d @@ ...` lines of the file's patch, as one file's
    /// patch gives them, for a chapter that names a hunk. `None` when they
    /// were not read (binary, over a cap, or past the range's budget): place
    /// the file whole. `Some(vec![])` when the patch has no hunk (a mode
    /// change, a pure rename, an empty file).
    #[serde(default)]
    pub hunk_headers: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

/// One line of a hunk. Numbers are 1-based: `old` at the merge base (`None`
/// for an added line), `new` at head (`None` for a removed line).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    /// The line without its `+`, `-` or space, and without its newline.
    pub text: String,
    /// git said "\ No newline at end of file" after this line.
    pub no_newline: bool,
}

/// One hunk: its `@@ -a,b +c,d @@ ...` line and the lines it counts.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub header: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

/// One file's patch in a review: past either, it is "too large to review
/// here", never a cut patch.
pub const PATCH_MAX: usize = 256 * 1024;
pub const LINES_MAX: u64 = 6000;

/// Why a patch is not shown: its bytes and lines.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TooLarge {
    pub bytes: u64,
    pub lines: u64,
}

/// `@@ -a[,b] +c[,d] @@ ...` → `(a, b, c, d)`; a count left out is 1.
pub fn parse_hunk_header(l: &str) -> Option<(u32, u32, u32, u32)> {
    let (ranges, _) = l.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let side = |s: &str| -> Option<(u32, u32)> {
        match s.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    };
    let ((a, b), (c, d)) = (side(old)?, side(new)?);
    Some((a, b, c, d))
}

/// One file's unified patch (git's text: `diff --git`, mode and rename lines,
/// `---`/`+++`, then hunks) as hunks, within [`PATCH_MAX`] bytes and
/// [`LINES_MAX`] hunk lines; past either, its size instead. Each hunk takes
/// exactly the lines its header counts, so a removed `--x` or an added `++y`
/// is never read as a header; an empty line in a hunk is a context line
/// (git's `diff.suppressBlankEmpty`); "\ No newline at end of file" marks the
/// line before it.
pub fn parse_patch(patch: &str) -> Result<Vec<Hunk>, TooLarge> {
    if patch.len() > PATCH_MAX {
        return Err(TooLarge { bytes: patch.len() as u64, lines: patch.matches('\n').count() as u64 });
    }
    let hunks = parse_hunks(patch);
    let lines: u64 = hunks.iter().map(|h| h.lines.len() as u64).sum();
    if lines > LINES_MAX {
        return Err(TooLarge { bytes: patch.len() as u64, lines });
    }
    Ok(hunks)
}

fn parse_hunks(patch: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = vec![];
    let (mut old_left, mut new_left, mut old_no, mut new_no) = (0u32, 0u32, 0u32, 0u32);
    for l in patch.split('\n') {
        if l.starts_with('\\') {
            if let Some(last) = hunks.last_mut().and_then(|h| h.lines.last_mut()) {
                last.no_newline = true;
            }
            continue;
        }
        if old_left == 0 && new_left == 0 {
            if let Some((a, b, c, d)) = parse_hunk_header(l) {
                hunks.push(Hunk { header: l.to_string(), old_start: a, old_lines: b, new_start: c, new_lines: d, lines: vec![] });
                (old_left, new_left, old_no, new_no) = (b, d, a, c);
            }
            continue;
        }
        let Some(h) = hunks.last_mut() else { continue };
        let text = l.get(1..).unwrap_or("").to_string();
        let line = match l.as_bytes().first() {
            None | Some(b' ') if old_left > 0 && new_left > 0 => {
                (old_left, new_left) = (old_left - 1, new_left - 1);
                (old_no, new_no) = (old_no + 1, new_no + 1);
                DiffLine { kind: LineKind::Context, old: Some(old_no - 1), new: Some(new_no - 1), text, no_newline: false }
            }
            Some(b'-') if old_left > 0 => {
                old_left -= 1;
                old_no += 1;
                DiffLine { kind: LineKind::Removed, old: Some(old_no - 1), new: None, text, no_newline: false }
            }
            Some(b'+') if new_left > 0 => {
                new_left -= 1;
                new_no += 1;
                DiffLine { kind: LineKind::Added, old: None, new: Some(new_no - 1), text, no_newline: false }
            }
            // Not what the header counted: the hunk ends here.
            _ => {
                (old_left, new_left) = (0, 0);
                continue;
            }
        };
        h.lines.push(line);
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shapes_serialise_as_the_review_reads_them() {
        let h = Hunk {
            header: "@@ -1 +1,2 @@".into(),
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 2,
            lines: vec![DiffLine { kind: LineKind::Added, old: None, new: Some(2), text: "x".into(), no_newline: true }],
        };
        let j = serde_json::to_value(&h).unwrap();
        assert_eq!(j["lines"][0]["kind"], "added");
        assert_eq!(j["lines"][0]["old"], serde_json::Value::Null);
        assert_eq!(serde_json::from_value::<Hunk>(j).unwrap(), h);
        assert_eq!(serde_json::to_value(FileStatus::TypeChanged).unwrap(), "type_changed");
    }

    /// Line numbers on both sides; a removed `--x` and an added `++y` stay
    /// lines; an empty line is context; "\ No newline" marks its line; a
    /// count left out is 1; the caps answer a size, not a cut patch.
    #[test]
    fn a_patch_parses_into_numbered_hunks() {
        let p = "diff --git a/f b/f\nold mode 100644\nnew mode 100755\nindex 1..2\n--- a/f\n+++ b/f\n\
                 @@ -1,4 +1,4 @@ fn top\n a\n---x\n+++y\n\n c\n\
                 @@ -10 +10,2 @@\n-z\n\\ No newline at end of file\n+z\n+w\n\\ No newline at end of file\n";
        let h = parse_patch(p).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].header.as_str(), h[0].old_start, h[0].old_lines, h[0].new_start, h[0].new_lines), ("@@ -1,4 +1,4 @@ fn top", 1, 4, 1, 4));
        let l: Vec<(LineKind, Option<u32>, Option<u32>, &str)> = h[0].lines.iter().map(|l| (l.kind, l.old, l.new, l.text.as_str())).collect();
        assert_eq!(
            l,
            [
                (LineKind::Context, Some(1), Some(1), "a"),
                (LineKind::Removed, Some(2), None, "--x"),
                (LineKind::Added, None, Some(2), "++y"),
                (LineKind::Context, Some(3), Some(3), ""),
                (LineKind::Context, Some(4), Some(4), "c"),
            ]
        );
        assert_eq!((h[1].old_lines, h[1].new_lines), (1, 2));
        let b = &h[1].lines;
        assert_eq!((b[0].kind, b[0].old, b[0].no_newline), (LineKind::Removed, Some(10), true));
        assert_eq!((b[1].new, b[1].no_newline, b[2].new, b[2].no_newline), (Some(10), false, Some(11), true));
        assert_eq!(parse_hunk_header("@@ -0,0 +1 @@"), Some((0, 0, 1, 1)));
        assert_eq!(parse_hunk_header("@@ -x +1 @@"), None);
        // A mode change only, or a pure rename: no hunk.
        assert!(parse_patch("diff --git a/f b/f\nold mode 100644\nnew mode 100755\n").unwrap().is_empty());
        // Over the caps: the size, no hunk.
        let many: String = (0..LINES_MAX + 1).map(|i| format!("+{i}\n")).collect();
        let t = parse_patch(&format!("@@ -0,0 +1,{} @@\n{many}", LINES_MAX + 1)).unwrap_err();
        assert_eq!(t.lines, LINES_MAX + 1);
        let wide = format!("@@ -0,0 +1 @@\n+{}\n", "x".repeat(PATCH_MAX));
        assert!(parse_patch(&wide).unwrap_err().bytes > PATCH_MAX as u64);
    }
}
