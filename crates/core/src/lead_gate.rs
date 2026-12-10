//! What the lead's own session may not do to the project, as the hook route
//! refuses it (the daemon's `lead_gate`). `/lead` says it in words: the lead
//! reads anything and changes nothing, and merging is the person's click.
//! These are the same rules as functions, so a lead that forgets them is
//! stopped before the tool runs.
//!
//! Two kinds of call are refused: an edit tool on a file of the workspace
//! (`.sbxw-artifacts/` aside, where reports go), and a `git` command that
//! commits, merges, rebases, pushes, or deletes a branch or a worktree.
//! A file written by a shell command (`sed -i`, `>`), a command inside
//! `bash -c "..."` or `$(...)`: not seen here.

use std::path::{Component, Path, PathBuf};

/// The tools that write a file by its path.
pub const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

/// Where the lead may still write inside the workspace.
const ARTIFACTS: &str = ".sbxw-artifacts";

/// Whether `file` (absolute, or relative to `cwd`) is a file of `workspace`
/// the lead must not write: inside it, and not under its `.sbxw-artifacts/`.
/// Compared as written, `.` and `..` resolved, no symbolic link followed.
pub fn edits_project(file: &str, cwd: Option<&str>, workspace: &str) -> bool {
    let (file, workspace) = (file.trim(), workspace.trim());
    if file.is_empty() || workspace.is_empty() {
        return false;
    }
    let path = match (Path::new(file).is_absolute(), cwd) {
        (true, _) => PathBuf::from(file),
        (false, Some(cwd)) => Path::new(cwd).join(file),
        (false, None) => return false,
    };
    let (path, root) = (normal(&path), normal(Path::new(workspace)));
    match path.strip_prefix(&root) {
        Ok(rest) => rest.components().next().is_some_and(|c| c.as_os_str() != ARTIFACTS),
        Err(_) => false,
    }
}

/// `p` with `.` dropped and `..` taken, by its text alone.
fn normal(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// What a shell command does that the lead must not, in words for the
/// refusal ("commit", "delete a branch"), or `None`. Looks at each segment
/// of a chain whose command is `git`.
pub fn git_refusal(command: &str) -> Option<&'static str> {
    crate::testq::segments(command).iter().find_map(|seg| git_segment(seg))
}

fn git_segment(seg: &str) -> Option<&'static str> {
    let mut words = seg.split_whitespace().peekable();
    while words.peek().is_some_and(|w| matches!(*w, "sudo" | "command" | "exec" | "time")) {
        words.next();
    }
    let first = words.next()?;
    if Path::new(first).file_name().and_then(|n| n.to_str()) != Some("git") {
        return None;
    }
    // git's own options, before the subcommand; these take a value.
    let sub = loop {
        let w = words.next()?;
        if matches!(w, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--exec-path" | "--config-env") {
            words.next();
        } else if !w.starts_with('-') {
            break w;
        }
    };
    let rest: Vec<&str> = words.collect();
    let short = |flags: &[char]| rest.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.chars().any(|c| flags.contains(&c)));
    match sub {
        "commit" => Some("commit"),
        "merge" | "pull" => Some("merge"),
        "rebase" => Some("rebase"),
        "cherry-pick" | "revert" | "am" => Some("commit"),
        "push" => Some("push"),
        "branch" if rest.contains(&"--delete") || short(&['d', 'D']) => Some("delete a branch"),
        "worktree" if matches!(rest.first(), Some(&"remove") | Some(&"prune")) => Some("delete a worktree"),
        _ => None,
    }
}

/// The refusal a lead reads: what it tried, and what to do instead.
pub fn reason(what: &str) -> String {
    format!(
        "sbxw: you lead this sandbox, and the lead does not {what}. Read anything, change nothing: \
         have the thread that owns the work do it (SendMessage to its name), or tell the person. \
         Merging is the person's click in the plan dialog, after your propose_merge. \
         If the person wants you to do it yourself, they end lead mode first (Team in sbxw)."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lead_edits_nothing_in_the_workspace_but_its_artifacts() {
        let ws = "/w/app";
        for (file, cwd) in [("/w/app/src/a.rs", None), ("src/a.rs", Some("/w/app")), ("../app/README.md", Some("/w/app")), ("/w/app/.sbxw-worktrees/api/x.rs", None), ("/w/app/./docs/../CLAUDE.md", None)] {
            assert!(edits_project(file, cwd, ws), "{file:?} from {cwd:?}");
        }
        for (file, cwd) in [
            ("/w/app/.sbxw-artifacts/report.md", None),
            (".sbxw-artifacts/review/a.md", Some("/w/app")),
            ("/tmp/scratch/note.md", None),
            ("/home/agent/.claude/projects/x/memory/a.md", None),
            ("/w/app-old/src/a.rs", None),
            ("src/a.rs", None),
            ("", Some("/w/app")),
            ("/w/app", None),
        ] {
            assert!(!edits_project(file, cwd, ws), "{file:?} from {cwd:?}");
        }
        assert!(!edits_project("/w/app/src/a.rs", None, ""), "no workspace known: nothing refused");
    }

    #[test]
    fn the_lead_runs_no_git_command_that_commits_merges_pushes_or_deletes() {
        for (cmd, what) in [
            ("git commit -m 'x y'", "commit"),
            ("cd /w/app && git -C sub commit -qm x", "commit"),
            ("git add a; GIT_EDITOR=true git merge sbxw/api 2>&1 | tail -5", "merge"),
            ("/usr/bin/git pull --rebase", "merge"),
            ("git rebase main", "rebase"),
            ("git -c user.name=x cherry-pick abc", "commit"),
            ("sudo git push origin main", "push"),
            ("git branch -D sbxw/api", "delete a branch"),
            ("git branch --delete sbxw/api", "delete a branch"),
            ("git branch -fd old", "delete a branch"),
            ("git worktree remove .sbxw-worktrees/api", "delete a worktree"),
        ] {
            assert_eq!(git_refusal(cmd), Some(what), "{cmd:?}");
        }
        for cmd in [
            "git log --oneline main..sbxw/api",
            "git diff main...sbxw/api",
            "git status --short && git branch -a",
            "git worktree list",
            "git merge-tree --write-tree main sbxw/api",
            "git show HEAD:commit.txt",
            "echo git commit",
            "scripts/lead-review.sh api --scope crates",
            "git branch --list 'd*'",
            "",
        ] {
            assert_eq!(git_refusal(cmd), None, "{cmd:?}");
        }
        assert!(reason("push").contains("does not push") && reason("push").contains("end lead mode"));
    }
}
