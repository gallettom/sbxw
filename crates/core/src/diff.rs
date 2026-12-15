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
}
