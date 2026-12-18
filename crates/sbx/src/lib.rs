//! The only door to the `sbx` CLI. sbxw never calls `docker sandbox`.
//!
//! Written for sbx 0.51 and newer, with no fallbacks for older releases: an
//! unrecognised command or flag is an *error*, so success means the command
//! really ran. A newer release's form is gated on the version read once
//! ([`Sbx::known_version`]), and the older form stays where the newer one is
//! not documented to the flag (0.54's `sbx port`). Parsed output
//! is `--format json`, except `policy ls` and `template ls` (tables).
//!
//! ```text
//! sbx --version                              (the client's; starts no daemon)
//! sbx settings get KEY
//! sbx create AGENT PATH --name N [PATH:ro]… [--kit K]… [-p SPEC]…
//!            [--skills=off|readonly|readwrite] [--pull=always|missing|never]
//!            [--mount HOST:TARGET]…           (only a target a kit declares)
//!            [--env-file F]… [-e K=V]…        (creation: the only moment kits apply whole;
//!                                              -p is all-or-nothing; AGENT is claude, or
//!                                              codex on 0.55.0 and newer, the oldest checked)
//! sbx run --name N [--env-file F]… [-e K=V]… [-- FLAG…]  (attach; -e applies to the agent session;
//!                                              flags after -- follow the workload's own, 0.53)
//! sbx run -d --name N                         (keep running with nobody attached)
//! sbx ls --format json                        (a bare array)
//! sbx exec [-i|-it] N -- cmd…                 (starts a stopped sandbox first; no --detach since 0.53; 125 = not run)
//! sbx port ls N [--format json] · sbx port publish|unpublish N SPEC   (0.54; a bare SP = sbx picks a host port on 127.0.0.1)
//! sbx ports N --format json · sbx ports N --publish|--unpublish SPEC   (before 0.54, and the fallback)
//! sbx policy allow|deny network [--sandbox N] [--method M,…] [--path GLOB] [--query K=V]… RESOURCES
//! sbx policy ls [N] [--wide] · sbx policy log [N]   (N positional here)
//! sbx policy rm network --id RULE_ID [--sandbox N] --force
//! sbx policy check network [--sandbox N] TARGET   (0.54; argument shape unverified)
//! sbx secret set [--sandbox N] SERVICE [--force]  (value on stdin)
//! sbx kit add N REF                           (recreates the container; startup commands too)
//! sbx env create PATH… --name N [--env-arg K=V]…   (shows a plan and asks)
//! sbx prune [--dry-run] [--filter until=D] --force
//! sbx rm --force --format json N…            (one result per target)
//! sbx stop N
//! sbx policy log [N] --format json · sbx policy refresh
//! sbx mcp ls --format json · sbx mcp load|unload SERVER --sandbox N
//! sbx mcp add NAME --url=U [--header=H]… [--client-id=ID] --skip-auth | --command=C [--args=A,B] [--dir=D]
//!                                             (a client's secret: `secret set mcp:NAME:client_secret` first)
//! sbx mcp rm NAME · sbx mcp inspect NAME · sbx mcp auth NAME   (OAuth; opens the host's browser)
//! sbx template save N TAG                    (--description is cloud-only: refused locally)
//! sbx template ls · sbx template rm TAG · create --template TAG
//! sbx diagnose --format json · sbx skills import · sbx setup ssh
//! sbx df [--verbose]                         (0.53; a table, read by people)
//! ```
//!
//! Facts the methods below are built on:
//! * every removal asks for confirmation since 0.45, and a prompt with no
//!   terminal is a refusal (even a piped `y`) — sbxw passes `--force` and
//!   does its own asking;
//! * a sandbox made with `sbx create` stops by itself once idle;
//! * a sandbox whose guest stopped responding is not running;
//! * `policy allow|deny` refused with "managed by your organization" is a
//!   governed host, not a broken one.

pub mod host;
pub mod runner;
pub mod scripts;
pub mod ssh;
pub mod timing;

use anyhow::{anyhow, bail, Result};
use runner::{Invocation, Output, Runner};
use sbxw_core::agent_kind::AgentKind;
use sbxw_core::mcp::{parse_mcp_ls, McpServer, McpSpec};
use sbxw_core::policy::{EgressLog, HttpMatch, PolicyView};
use sbxw_core::ports::PortMapping;
use sbxw_core::table;
use sbxw_core::tooling::{Tooling, ToolingOutcome};
use sbxw_core::{SandboxName, ThreadName};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

pub use scripts::ThreadStatus;

/// Oldest sbx sbxw works against, and the one it is written for.
pub const MIN_VERSION: (u32, u32, u32) = (0, 51, 0);
pub const SKIP_VERSION_CHECK_ENV: &str = "SBXW_SKIP_SBX_VERSION_CHECK";

/// The release with `sbx port ls|publish|unpublish` and an automatic host
/// port; `sbx ports` stays, deprecated.
pub const PORT_SINCE: (u32, u32, u32) = (0, 54, 0);

/// The release with `sbx mount` and `sbx umount`: a host folder added to a
/// sandbox that exists, or taken back.
pub const MOUNT_SINCE: (u32, u32, u32) = (0, 54, 0);

/// The oldest sbx verified to have the `codex` agent (`sbx create codex`).
/// An older release may have it too: only 0.55.0 was checked, so this is the
/// oldest sbx sbxw creates a Codex sandbox with, not the release that added
/// the agent. A creation with Claude Code is not gated by it
/// ([`agent_since`]).
pub const CODEX_SINCE: (u32, u32, u32) = (0, 55, 0);

/// The release that deprecates `sbx kit add`: "In the future, you will only
/// be able to add kits when creating sandboxes" (its release notes). The
/// command still works; sbxw keeps using it and says it is going away.
pub const KIT_ADD_DEPRECATED_SINCE: (u32, u32, u32) = (0, 56, 0);

/// Longest working directory kept from `sbx ls`, in characters.
pub const WORKING_DIR_LIMIT: usize = 1024;

/// The advice for a sandbox sbx lists as unusable (0.57: a local sandbox
/// whose network is missing when sbx's daemon starts "remains listed as
/// unusable"), as a row carries it.
pub const UNUSABLE_WHY: &str = "sbx lists this sandbox as unusable, so sbxw does not start it: save a template of it first if you need what it holds (`sbx template save`), then remove it.";

/// The refusal of anything that would start, open or bring up a sandbox sbx
/// lists as unusable.
pub fn unusable_refusal(name: &str) -> String {
    format!("sbx lists '{name}' as unusable: sbxw does not start it, type into it or bring it up. Save a template of it first if you need what it holds, then remove it.")
}

/// The refusal of a template save of a sandbox sbx lists as unusable, asked
/// on its own or before a recreation. sbxw takes a sandbox's secrets out of
/// a template by running commands in it, which needs it started; an
/// unusable one is never started. The person decided (2026-12-18) that
/// sbxw then saves nothing: the command is theirs to run.
pub fn unusable_save_refusal(name: &str, tag: &str) -> String {
    format!(
        "sbxw does not save a template of '{name}': sbx lists it as unusable, and sbxw cannot start it to take its secrets out first. \
         To keep what it holds, run `sbx template save {name} {tag}` yourself, then remove it. \
         That template holds the sandbox's sbxw token and its agent's sign-in: keep it to yourself."
    )
}

/// `sbx volume ls -q --sandbox NAME` (0.56): the names of the local volumes
/// that belong to a sandbox name, one per line. The only form read: the
/// table and the JSON were never seen.
pub fn volume_ls_args(sandbox: &SandboxName) -> Vec<String> {
    vec!["volume".into(), "ls".into(), "-q".into(), "--sandbox".into(), sandbox.to_string()]
}

/// `sbx volume rm -f NAME...` (0.56): `-f` because sbxw answers no prompt;
/// the person confirmed on a screen. The data cannot be recovered.
pub fn volume_rm_args(names: &[String]) -> Vec<String> {
    let mut a: Vec<String> = vec!["volume".into(), "rm".into(), "-f".into()];
    a.extend(names.iter().cloned());
    a
}

/// `sbx exec`'s status when it could not run the command (no such sandbox).
/// A stopped sandbox is not that: `exec` starts it first, so callers that must
/// not wake one check `is_running` first.
pub const EXEC_NOT_RUN: i32 = 125;

/// Longest tail of a failing command's stderr folded into the error: sbx's
/// policy denials carry a multi-line explanation and an org support message.
const STDERR_TAIL_LIMIT: usize = 2000;

/// Longest run of what follows `--` (an inner command, a script, a prompt)
/// shown in [`display_command`], in characters.
const INNER_SHOWN_LIMIT: usize = 80;

/// Longest command line [`display_command`] renders, in characters.
const COMMAND_SHOWN_LIMIT: usize = 600;

/// `sbx`'s argv as a person reads it in an error: every argument, in order,
/// quoted so the line can be pasted into a shell, with nothing shown that
/// must not be. What the arguments sbxw builds can carry:
///
/// * `-e K=V`, `--env K=V`, `--env-arg K=V` (`create`, `run`, `env create`):
///   a value can be a token. The name stays, the value is `…`
///   (`-e TOKEN=…`). `--env NAME` with no `=` (`secret set-custom`) names a
///   variable and stays whole.
/// * whatever follows `--` (`exec`, `run`): an inner command, a script or a
///   prompt, kept to [`INNER_SHOWN_LIMIT`] characters, then `…`.
/// * `--header=Name: value` or `--header 'Name: value'` (`mcp add`): meant to hold `${key}` templates
///   whose values are in sbx's secret store, shown whole; but nothing makes a
///   person write a template, so a value with no `${` is shown as `Name: …`.
/// * `secret set|set-custom`: the value goes on stdin, never argv; the
///   service (`mcp:<server>:<key>`), `--host`, and `--command` (the host
///   command sbx runs to read the secret) are fine to show.
/// * paths, names, URLs, client ids, policy resources and `--query K=V`
///   matches: fine to show.
///
/// The whole line is bounded to [`COMMAND_SHOWN_LIMIT`] characters, `…` at
/// the cut. A control or invisible formatting character is written out
/// (`$'a\nb'`), never emitted.
pub fn display_command(args: &[String]) -> String {
    let mut words: Vec<String> = Vec::with_capacity(args.len());
    let mut inner: Option<Vec<String>> = None;
    // The flag whose value is the next argument.
    let mut value_of: Option<&str> = None;
    for a in args {
        if let Some(inner) = inner.as_mut() {
            inner.push(shell_word(a));
            continue;
        }
        if let Some(flag) = value_of.take() {
            let masked = if flag == "--header" { mask_header(a) } else { mask_assignment(a) };
            words.push(shell_word(&masked));
            continue;
        }
        if a == "--" {
            words.push("--".into());
            inner = Some(Vec::new());
            continue;
        }
        if let flag @ ("-e" | "--env" | "--env-arg" | "--header") = a.as_str() {
            value_of = Some(flag);
            words.push(a.clone());
            continue;
        }
        let shown = match a.split_once('=') {
            Some((flag @ ("-e" | "--env" | "--env-arg"), v)) => format!("{flag}={}", shell_word(&mask_assignment(v))),
            Some(("--header", h)) => format!("--header={}", shell_word(&mask_header(h))),
            Some((flag, v)) if flag.starts_with("--") && flag.len() > 2 && is_plain(flag) => format!("{flag}={}", shell_word(v)),
            _ => shell_word(a),
        };
        words.push(shown);
    }
    if let Some(inner) = inner.filter(|i| !i.is_empty()) {
        words.push(cut(&inner.join(" "), INNER_SHOWN_LIMIT));
    }
    cut(&words.join(" "), COMMAND_SHOWN_LIMIT)
}

/// `K=V` as `K=…`; a bare `K` (no value given here) as it is.
fn mask_assignment(a: &str) -> String {
    match a.split_once('=') {
        Some((k, _)) => format!("{k}=…"),
        None => a.to_string(),
    }
}

/// `Name: value`, the value shown only when it is a `${key}` template.
fn mask_header(h: &str) -> String {
    match h.split_once(':') {
        Some((_, v)) if v.contains("${") => h.to_string(),
        Some((name, _)) => format!("{name}: …"),
        None => "…".into(),
    }
}

/// At most `limit` characters of `s`, `…` in place of the rest.
fn cut(s: &str, limit: usize) -> String {
    match s.char_indices().nth(limit) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// Characters a shell takes literally in a bare word (and `…`, sbxw's own
/// mark of a hidden value).
fn is_plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('~') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-…".contains(c))
}

/// Characters never emitted as they are: controls, and the invisible ones
/// that reorder or hide text (bidi overrides, zero-width marks).
fn is_hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// One argument as a shell word: bare when plain, else in single quotes
/// (`'it'\''s'`), else, with a hidden character in it, `$'…'` with escapes.
fn shell_word(s: &str) -> String {
    if is_plain(s) {
        return s.to_string();
    }
    if !s.chars().any(is_hidden) {
        return format!("'{}'", s.replace('\'', r"'\''"));
    }
    let mut out = String::from("$'");
    for c in s.chars() {
        match c {
            '\n' => out.push_str(r"\n"),
            '\t' => out.push_str(r"\t"),
            '\r' => out.push_str(r"\r"),
            '\\' => out.push_str(r"\\"),
            '\'' => out.push_str(r"\'"),
            c if is_hidden(c) && (c as u32) < 0x80 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if is_hidden(c) => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// A failed invocation as an error with the tail of sbx's stderr: sbx prints
/// context first, the reason last. The command is shown whole, as
/// [`display_command`] renders it. Code that decides from the failure reads
/// [`sbx_said`], never this text: the argv carries names a person chose.
pub fn command_error(args: &[String], out: &Output) -> anyhow::Error {
    anyhow::Error::new(CommandFailed::new(args, out))
}

/// What [`command_error`] holds: the command as shown, and sbx's own words.
struct CommandFailed {
    shown: String,
    /// `exited with exit status N` (or `a signal`), then the tail of stderr.
    said: String,
}

impl CommandFailed {
    fn new(args: &[String], out: &Output) -> Self {
        let status = out.code.map_or_else(|| "a signal".to_string(), |c| format!("exit status {c}"));
        let msg = String::from_utf8_lossy(&out.stderr);
        let msg = msg.trim();
        let said = if msg.is_empty() {
            format!("exited with {status}")
        } else {
            let tail = match msg.char_indices().nth_back(STDERR_TAIL_LIMIT) {
                Some((i, _)) => format!("…{}", &msg[i..]),
                None => msg.to_string(),
            };
            format!("exited with {status}:\n{tail}")
        };
        Self { shown: display_command(args), said }
    }
}

impl std::fmt::Display for CommandFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`sbx {}` {}", self.shown, self.said)
    }
}

impl std::fmt::Debug for CommandFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for CommandFailed {}

/// sbx's own words in a failure, for code that matches them (a confirmation
/// asked for, a governed policy, a kit that needs a terminal): the status and
/// the tail of stderr of the [`command_error`] or [`SbxFailure`] inside `e`,
/// without the command line, whose names (a sandbox called `confirm`, a
/// template `stop-me`) would otherwise match too. An error sbx did not make
/// is its whole text.
pub fn sbx_said(e: &anyhow::Error) -> String {
    e.chain()
        .find_map(|c| {
            c.downcast_ref::<CommandFailed>()
                .map(|f| f.said.clone())
                .or_else(|| c.downcast_ref::<SbxFailure>().map(|f| f.said.clone()))
        })
        .unwrap_or_else(|| format!("{e:#}"))
}

/// A failed `sbx create` or `sbx kit add`, kept whole for whoever can do
/// more than show it: `message` is what [`command_error`] says (sbx's own
/// words, its tail), `denied` the hosts sbx said it refused while installing
/// a kit (sbx 0.54 reports them), each a bare host name fit for an allow
/// rule. Reached through `anyhow::Error::downcast_ref`, context or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SbxFailure {
    pub message: String,
    pub denied: Vec<String>,
    /// What [`sbx_said`] reads: the message without the command line.
    #[serde(skip)]
    said: String,
}

impl std::fmt::Display for SbxFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SbxFailure {}

impl SbxFailure {
    pub fn new(args: &[String], out: &Output) -> Self {
        let said = format!("{}\n{}", out.stdout_str(), String::from_utf8_lossy(&out.stderr));
        let failed = CommandFailed::new(args, out);
        Self { message: failed.to_string(), denied: denied_hosts(&said), said: failed.said }
    }
}

/// The hosts named on lines that say a connection was denied or blocked:
/// `host`, `host:port` or a URL's host, each checked as a host name
/// ([`sbxw_core::policy::clean_host`]), deduplicated in order. The wording is
/// sbx's and not documented: a line it phrases otherwise names nothing.
pub fn denied_hosts(said: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in said.lines() {
        let lower = line.to_ascii_lowercase();
        if !["denied", "blocked", "not allowed", "refused"].iter().any(|w| lower.contains(w)) {
            continue;
        }
        for word in line.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '"' | '\'' | '`' | '<' | '>' | '[' | ']')) {
            let word = word.split_once("://").map_or(word, |(_, rest)| rest);
            let word = word.split('/').next().unwrap_or("").trim_end_matches([':', '.']);
            if !word.contains('.') || word.starts_with('-') {
                continue;
            }
            if let Ok(h) = sbxw_core::policy::clean_host(&sbxw_core::policy::allow_resource(word)) {
                // clean_host refuses an address or a version; a file is not a host either.
                let last = h.rsplit('.').next().unwrap_or("");
                if ["json", "yaml", "yml", "log", "sh", "go"].contains(&last) {
                    continue;
                }
                if !out.contains(&h) {
                    out.push(h);
                }
            }
        }
    }
    out
}

/// One row of `sbx ls`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SandboxInfo {
    pub name: String,
    pub agent: String,
    pub status: String,
    /// RFC 3339.
    pub created_at: Option<String>,
    /// Running with nobody attached (`sbx run -d`).
    pub detached: bool,
    /// Where new processes start in the sandbox (`effective_working_dir`,
    /// sbx 0.57, a local sandbox's JSON row when sbx knows it). Absent from
    /// an older sbx. Cleaned as [`parse_ls_json`] says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
}

impl SandboxInfo {
    /// Up *and answering*: a hung guest reported as running ("not
    /// responding") is not.
    pub fn is_running(&self) -> bool {
        let s = self.status.to_ascii_lowercase();
        self.state() == "running" && !s.contains("unresponsive") && !s.contains("not responding")
    }
    pub fn is_stopped(&self) -> bool {
        self.state() == "stopped"
    }
    /// sbx's own word for a sandbox it cannot run (0.57). Only the word,
    /// case ignored: the row's real shape was never seen, and nothing else
    /// is read as unusable.
    pub fn is_unusable(&self) -> bool {
        self.status.to_ascii_lowercase().contains("unusable")
    }
    /// The first word of the status, past any state mark (`● running`).
    fn state(&self) -> String {
        self.status
            .split_whitespace()
            .find(|w| w.chars().any(char::is_alphanumeric))
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}

/// `sbx ls --format json`: a bare array of snake_case rows; `None` when
/// `raw` is not that. `effective_working_dir` (0.57) is kept when the row has
/// it as a string: without control or invisible characters, trimmed, cut at
/// [`WORKING_DIR_LIMIT`] characters, and absent when nothing is left.
pub fn parse_ls_json(raw: &str) -> Option<Vec<SandboxInfo>> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(raw.trim()).ok()?;
    let text = |v: &serde_json::Value, keys: &[&str]| {
        keys.iter().find_map(|k| v.get(*k).and_then(|x| x.as_str())).unwrap_or("").to_string()
    };
    Some(
        rows.iter()
            .filter_map(|v| {
                let name = text(v, &["name", "sandbox"]);
                if name.is_empty() {
                    return None;
                }
                let mut status = text(v, &["status", "state"]);
                // A hung guest may be a flag beside a "running" status.
                let hung = ["not_responding", "unresponsive"].iter().any(|k| v.get(*k).and_then(|x| x.as_bool()) == Some(true))
                    || v.get("responsive").and_then(|x| x.as_bool()) == Some(false);
                if hung && !status.to_ascii_lowercase().contains("respon") {
                    status.push_str(" (not responding)");
                }
                Some(SandboxInfo {
                    name,
                    agent: text(v, &["agent"]),
                    status: if status.is_empty() { "unknown".into() } else { status },
                    created_at: Some(text(v, &["created_at"])).filter(|c| !c.is_empty()),
                    detached: v.get("detached").and_then(|x| x.as_bool()).unwrap_or(false),
                    working_dir: v.get("effective_working_dir").and_then(|x| x.as_str()).and_then(clean_working_dir),
                })
            })
            .collect(),
    )
}

/// A working directory as sbx gave it, safe to show: see [`parse_ls_json`].
fn clean_working_dir(raw: &str) -> Option<String> {
    let kept: String = raw.chars().filter(|c| !c.is_control() && !sbxw_core::invisible::is_invisible(*c)).collect();
    let cut: String = kept.trim().chars().take(WORKING_DIR_LIMIT).collect();
    Some(cut).filter(|c| !c.is_empty())
}

/// One saved template, as `sbx template ls` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TemplateInfo {
    /// What `create --template` and `template rm` take.
    pub tag: String,
    pub size: Option<String>,
    pub created: Option<String>,
}

/// `sbx template ls` as JSON (bare array, or under `templates`) or by headers: a
/// tag column (`TAG`, `NAME`, `TEMPLATE`, `REFERENCE`), or `REPOSITORY` + `TAG`
/// joined as docker does. Not sbx's format to rely on: every shape is read,
/// anything else lists nothing.
pub fn parse_template_ls(raw: &str) -> Vec<TemplateInfo> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
        let rows: &[serde_json::Value] = v.as_array().or_else(|| v.get("templates").and_then(|t| t.as_array())).map_or(&[], Vec::as_slice);
        let text = |v: &serde_json::Value, keys: &[&str]| keys.iter().find_map(|k| v.get(*k).and_then(|x| x.as_str())).filter(|s| !s.is_empty()).map(String::from);
        return rows
            .iter()
            .filter_map(|v| {
                let tag = match (text(v, &["repository", "repo"]), text(v, &["tag"])) {
                    (Some(r), Some(t)) if !t.contains(':') => format!("{r}:{t}"),
                    _ => text(v, &["tag", "name", "template", "reference", "ref"])?,
                };
                Some(TemplateInfo { tag, size: text(v, &["size"]), created: text(v, &["created_at", "created"]) })
            })
            .collect();
    }
    let t = table::parse(raw);
    let col = |names: &[&str]| t.columns.iter().position(|h| names.iter().any(|n| h.eq_ignore_ascii_case(n)));
    let (repo, tag) = (col(&["REPOSITORY"]), col(&["TAG", "NAME", "TEMPLATE", "REFERENCE"]));
    let (size, created) = (col(&["SIZE"]), col(&["CREATED", "CREATED AT"]));
    let Some(tag) = tag.or(repo) else {
        return Vec::new();
    };
    let cell = |row: &[String], i: Option<usize>| i.and_then(|i| row.get(i)).filter(|c| !c.is_empty()).cloned();
    t.rows
        .iter()
        .filter_map(|row| {
            let t = cell(row, Some(tag))?;
            let tag = match cell(row, repo) {
                Some(r) if Some(tag) != repo && !t.contains(':') => format!("{r}:{t}"),
                _ => t,
            };
            Some(TemplateInfo { tag, size: cell(row, size), created: cell(row, created) })
        })
        .collect()
}

/// Does `sbx secret ls` list a *global* secret for `service`? By the rows
/// [`parse_secret_ls`] can read: a `service` one, `(global)` scope, so a
/// sandbox-scoped one does not count. Without those headers: a whole-word
/// match on any line.
pub fn has_global_secret(raw: &str, service: &str) -> bool {
    let list = parse_secret_ls(raw);
    if list.read {
        return list.rows.iter().any(|r| r.name == service && r.scope == "global" && r.kind == "service");
    }
    raw.lines().any(|l| l.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')).any(|w| w == service))
}

/// One entry of `sbx secret ls`: never a value, only where it applies
/// (`global` or a sandbox), what kind it is (`service`, `custom`, ...) and how
/// sbx names it. A custom secret also has its hosts, its variable and the
/// placeholder sbx removes it by (`sbx secret rm --placeholder`, 0.54): the
/// placeholder is what the sandbox sees, not the value.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct SecretRow {
    pub scope: String,
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// `sbx secret ls` as read: the entries, and how many lines or entries could
/// not be read (never turned into a row: a person would see invented names).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct SecretList {
    pub rows: Vec<SecretRow>,
    pub unreadable: usize,
    /// Whether a table with `SCOPE` and `NAME` (or `SERVICE`) was found.
    #[serde(skip)]
    pub read: bool,
}

impl SecretList {
    /// Whether the list has a *global* entry of the service `service`: the
    /// name sbx lists, never a value. `None` when no list was read (no table
    /// sbxw knows in sbx's answer), so "none" is not said of a list nobody
    /// could read. An entry scoped to one sandbox does not count, and the
    /// type word is `service` for a key and for an OAuth sign-in alike
    /// (seen with sbx 0.55.0), so it says nothing of which one it is.
    pub fn has_global(&self, service: &str) -> Option<bool> {
        self.read.then(|| self.rows.iter().any(|r| r.name == service && r.scope == "global" && r.kind == "service"))
    }
}

/// `sbx secret ls` as a table (0.51: `SCOPE TYPE NAME SECRET`; 0.54 adds a
/// custom table, `SCOPE TARGETS ENV PLACEHOLDER SECRET`), the fallback
/// for an sbx without `--format json`. Each header line starts a new table,
/// so a second section is cut at its own columns, not the first one's. A line
/// is a row only under a header with `SCOPE` and `NAME` (or `SERVICE`), with
/// both cells filled and no value spilling across a column edge; any other
/// line with text past the first column is counted in `unreadable`. A title
/// on its own is skipped. The `SECRET` column, masked but still part of a
/// value, is never read.
pub fn parse_secret_ls(raw: &str) -> SecretList {
    let mut out = SecretList::default();
    // The current header's columns: scope, name, type, and every column start.
    let mut cols: Option<(Option<usize>, Option<usize>, Option<usize>, Vec<usize>)> = None;
    // The current header when it is the custom table's: scope, targets, env,
    // placeholder, every column start, and where `SECRET` starts.
    #[allow(clippy::type_complexity)]
    let mut custom: Option<(usize, usize, usize, usize, Vec<usize>, Option<usize>)> = None;
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let spans = table::header_spans(line);
        if spans.len() >= 2 {
            let at = |names: &[&str]| spans.iter().position(|(h, _)| names.iter().any(|n| h.eq_ignore_ascii_case(n)));
            let starts: Vec<usize> = spans.iter().map(|(_, s)| *s).collect();
            custom = match (at(&["SCOPE"]), at(&["TARGETS"]), at(&["ENV"]), at(&["PLACEHOLDER"])) {
                // 0.54's custom table: `SCOPE TARGETS ENV PLACEHOLDER SECRET`,
                // cut before `SECRET` so no part of it is ever read.
                (Some(sc), Some(t), Some(e), Some(p)) => {
                    let cut = at(&["SECRET"]).map(|i| starts[i]);
                    Some((sc, t, e, p, starts.clone(), cut))
                }
                _ => None,
            };
            cols = Some((at(&["SCOPE"]), at(&["NAME", "SERVICE"]), at(&["TYPE"]), starts));
            if at(&["SCOPE"]).is_some() && (at(&["NAME", "SERVICE"]).is_some() || custom.is_some()) {
                out.read = true;
            }
            continue;
        }
        // One cell only: a section's title or a note, never an entry.
        if spans.len() == 1 || !line.trim().contains("  ") {
            continue;
        }
        if let Some((sc, t, e, p, starts, cut)) = &custom {
            let line: String = match cut {
                Some(c) => line.chars().take(*c).collect(),
                None => line.to_string(),
            };
            let cells = table::slice_at(&line, starts);
            let chars: Vec<char> = line.chars().collect();
            let spilled = starts.iter().skip(1).any(|&s| s < chars.len() && s > 0 && chars[s] != ' ' && chars[s - 1] != ' ');
            let ok = !spilled && [*sc, *t, *e, *p].iter().all(|&i| !cells[i].is_empty());
            if ok {
                out.rows.push(SecretRow {
                    scope: cells[*sc].trim_matches(|c| c == '(' || c == ')').to_string(),
                    kind: "custom".into(),
                    name: cells[*e].clone(),
                    hosts: cells[*t].split([',', ' ']).filter(|h| !h.is_empty()).map(String::from).collect(),
                    env: Some(cells[*e].clone()),
                    placeholder: Some(cells[*p].clone()),
                });
            } else {
                out.unreadable += 1;
            }
            continue;
        }
        let row = match &cols {
            Some((Some(scope), Some(name), kind, starts)) => {
                let cells = table::slice_at(line, starts);
                let chars: Vec<char> = line.chars().collect();
                // A cell that runs into the next column (`gitlab.exa|mple.com`)
                // means this line is not laid out on this header.
                let spilled = starts.iter().skip(1).any(|&s| s < chars.len() && s > 0 && chars[s] != ' ' && chars[s - 1] != ' ');
                let (sc, nm) = (cells[*scope].clone(), cells[*name].clone());
                (!spilled && !sc.is_empty() && !nm.is_empty()).then(|| SecretRow {
                    scope: sc.trim_matches(|c| c == '(' || c == ')').to_string(),
                    kind: kind.map(|k| cells[k].clone()).filter(|k| !k.is_empty()).unwrap_or_else(|| "service".into()),
                    name: nm,
                    ..SecretRow::default()
                })
            }
            _ => None,
        };
        match row {
            Some(r) => out.rows.push(r),
            None => out.unreadable += 1,
        }
    }
    out
}

/// `sbx secret ls --format json` (0.54), as the person's sbx printed it:
/// `{secrets: [{scope, type, name, secret}], custom_secrets: [{scope,
/// targets, env, placeholder, secret}], shadowed_services, env_only_count}`.
/// `None` when `raw` is not a JSON object. `secret` is never read. An entry
/// missing a field sbxw needs is counted in `unreadable`, never shown; keys
/// sbxw does not know (`shadowed_services`, whose entries were never seen) and
/// unknown fields are ignored. A scope is `global` or, unverified, a
/// sandbox's name.
pub fn parse_secret_json(raw: &str) -> Option<SecretList> {
    let v: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let obj = v.as_object()?;
    let mut out = SecretList { read: true, ..SecretList::default() };
    let str_of = |x: &serde_json::Value, k: &str| x.get(k).and_then(|s| s.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let scope_of = |x: &serde_json::Value| str_of(x, "scope").map(|s| s.trim_matches(|c| c == '(' || c == ')').to_string());
    match obj.get("secrets") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Array(items)) => {
            for x in items {
                let row = (|| Some(SecretRow { scope: scope_of(x)?, kind: str_of(x, "type").unwrap_or_else(|| "service".into()), name: str_of(x, "name")?, ..SecretRow::default() }))();
                match row {
                    Some(r) => out.rows.push(r),
                    None => out.unreadable += 1,
                }
            }
        }
        Some(_) => out.unreadable += 1,
    }
    match obj.get("custom_secrets") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Array(items)) => {
            for x in items {
                let row = (|| {
                    let targets: Vec<String> = x.get("targets")?.as_array()?.iter().filter_map(|t| t.as_str()).map(String::from).collect();
                    let env = str_of(x, "env")?;
                    Some(SecretRow {
                        scope: scope_of(x)?,
                        kind: "custom".into(),
                        name: env.clone(),
                        hosts: targets,
                        env: Some(env),
                        placeholder: Some(str_of(x, "placeholder")?),
                    })
                })();
                match row {
                    Some(r) => out.rows.push(r),
                    None => out.unreadable += 1,
                }
            }
        }
        Some(_) => out.unreadable += 1,
    }
    Some(out)
}

/// What `sbx rm` did with one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RmResult {
    pub name: String,
    /// `removed` or `removing`: sbxw may forget it.
    pub removed: bool,
    pub error: Option<String>,
}

/// `sbx rm --format json`: one result per target, missing and failed
/// ones included. `None` when `raw` is not that.
pub fn parse_rm_json(raw: &str) -> Option<Vec<RmResult>> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(raw.trim()).ok()?;
    Some(
        rows.iter()
            .filter_map(|v| {
                let name = v.get("name")?.as_str()?.to_string();
                let action = v.get("action").and_then(|a| a.as_str()).unwrap_or("").to_ascii_lowercase();
                let error = v.get("error").and_then(|e| e.as_str()).filter(|e| !e.is_empty()).map(String::from);
                Some(RmResult {
                    name,
                    removed: matches!(action.as_str(), "removed" | "removing") && error.is_none(),
                    error,
                })
            })
            .collect(),
    )
}

/// sbx 0.55 substitutes no custom secret shorter than this (in characters),
/// a dynamic source's value included; built-in provider keys are exempt.
pub const CUSTOM_SECRET_MIN_LEN: usize = 8;
pub const CUSTOM_SECRET_MIN_LEN_SINCE: (u32, u32, u32) = (0, 55, 0);

/// The release whose `secret set-custom` takes `--header` (0.55 by its
/// release notes; the help text was seen on 0.56 and 0.57 only).
pub const CUSTOM_SECRET_HEADER_SINCE: (u32, u32, u32) = (0, 55, 0);

/// Where sbx puts a custom secret that names no header: its setting
/// `secret.custom.defaultHeaders`, as the help of `secret set-custom` lists
/// it (0.56 and 0.57). A constant: sbxw does not read the setting.
pub const CUSTOM_SECRET_DEFAULT_HEADERS: [&str; 7] = ["Authorization", "X-Api-Key", "Api-Key", "X-Auth-Token", "Private-Token", "X-Goog-Api-Key", "DD-API-KEY"];

/// The most header names one custom secret is given here, and a name's
/// longest length.
pub const CUSTOM_SECRET_MAX_HEADERS: usize = 8;
pub const HEADER_NAME_MAX: usize = 64;

/// The header names of a custom secret (`set-custom --header`), trimmed, or
/// the sentence that refuses them: each is letters, digits, `-` and `_`
/// starting with a letter (so never a flag), 64 characters at most, 8 names
/// at most, none twice whatever its case. An empty list is fine here: the
/// caller says whether one is needed.
pub fn header_names(raw: &[String]) -> Result<Vec<String>, String> {
    if raw.len() > CUSTOM_SECRET_MAX_HEADERS {
        return Err(format!("name {CUSTOM_SECRET_MAX_HEADERS} headers at most"));
    }
    let mut names: Vec<String> = Vec::with_capacity(raw.len());
    for name in raw.iter().map(|n| n.trim()) {
        if name.chars().count() > HEADER_NAME_MAX {
            return Err(format!("a header name is {HEADER_NAME_MAX} characters at most"));
        }
        let token = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !token {
            return Err(format!("{name:?} is not a header name: letters, digits, - and _, starting with a letter"));
        }
        if names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            return Err(format!("the header {name} is named twice"));
        }
        names.push(name.to_string());
    }
    Ok(names)
}

/// sbx's setting for credentials in plain-HTTP requests: `none` (the
/// default, HTTPS only), `localhost` or `all`.
pub const PLAINTEXT_HTTP_SETTING: &str = "secret.allowPlaintextHTTP";

/// The first release seen to have [`PLAINTEXT_HTTP_SETTING`]: the person's
/// 0.56.0 printed `none` for it, and 0.57.0 the same. Whether 0.55 has it is
/// not known. It decides nothing: whether the key is there is what
/// `settings get` answers, and this only words the sentence for an older sbx
/// that refused it.
pub const PLAINTEXT_HTTP_SINCE: (u32, u32, u32) = (0, 56, 0);

/// What [`Sbx::plaintext_http`] read. `value` is one of the three words sbx
/// documents, `None` for anything else, which is then in `raw` (bounded,
/// no control character). `supported` false: `why` says so in a sentence.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PlaintextHttp {
    pub supported: bool,
    pub why: Option<String>,
    pub value: Option<&'static str>,
    pub raw: String,
}

/// Text sbx printed, as data to show: no control or invisible character,
/// one line, `limit` characters at most.
pub fn sbx_text(s: &str, limit: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !is_hidden(*c)).collect();
    cut(&flat, limit)
}

/// What `set-custom` printed, fit to show: nothing from a table on (sbx's
/// `secret rm` repeats its table, whose `SECRET` column holds part of a
/// value) and no line with a mask in it.
fn without_secret_table(out: &str) -> String {
    out.lines()
        .take_while(|l| !l.split_whitespace().any(|w| w == "SECRET"))
        .filter(|l| !l.contains("**"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The first release whose daemon restart cannot remove sandboxes: 0.55.0
/// and 0.55.1 could, when legacy network allocations collided with saved
/// subnets (fixed in 0.55.2, per its release notes).
pub const RESTART_SAFE_SINCE: (u32, u32, u32) = (0, 55, 2);

/// What sbxw must say about this sbx every time it reads its version: on
/// 0.55.0 and 0.55.1, move to 0.55.2 before anything restarts sbx's daemon.
/// Said, never acted on: sbxw neither upgrades sbx nor restarts its daemon.
pub fn version_warning(raw: &str) -> Option<&'static str> {
    let v = parse_version(raw)?;
    ((0, 55, 0) <= v && v < RESTART_SAFE_SINCE).then_some(
        "this sbx (0.55.0 or 0.55.1) can remove existing sandboxes when its daemon restarts (legacy network \
         allocations colliding with saved subnets). Upgrade sbx to 0.55.2 or newer before restarting its daemon, \
         your machine, or sbx itself; until then do not run `sbx daemon restart`.",
    )
}

/// What to tell the person once, on the first run after sbx moved from
/// `before` to `now`: the upgrade's costs that sbxw cannot hide. On 0.55.0
/// or 0.55.1 the [`version_warning`] comes first, since a later note may
/// advise a daemon restart.
pub fn upgrade_notes(before: &str, now: &str) -> Vec<&'static str> {
    let (Some(before), Some(now_v)) = (parse_version(before), parse_version(now)) else {
        return Vec::new();
    };
    let mut notes: Vec<&'static str> = version_warning(now).into_iter().collect();
    let now = now_v;
    if before < (0, 51, 0) && now >= (0, 51, 0) {
        notes.push(
            "sbx 0.51 runs Claude Code from the published kit docker.io/sbx/claude (Debian 13), and v1/v2 kits no \
             longer combine with it: sbxw's kits are v3 now, and your own local kits must be too. Sandboxes created \
             earlier keep running but cannot take kits until recreated — save any work outside the workspace, then \
             `sbxw rm <name>` and `sbxw up <name>`.",
        );
        notes.push(
            "Automatic templates were made by the older sbx and are now out of date: the next create asks before \
             rebuilding (`sbxw up <name> --rebuild-template`).",
        );
        notes.push(
            "Copying text from a sandbox's terminal to your clipboard now needs `sbx settings set clipboard.textCopy \
             true` (sbxw doctor shows whether it is on).",
        );
    }
    if before < (0, 53, 0) && now >= (0, 53, 0) {
        notes.push(
            "sbx 0.53 matches HTTP rule paths and query parameters without regard to case: an allow for /Admin/** now \
             also covers /admin/**. Review the rules made with \"Only some HTTP requests\" in the network panel that \
             told requests apart by case.",
        );
        notes.push(
            "sbx 0.53 runs a secret's host command from a temporary directory and skips relative PATH entries: your \
             own `--command` and `--ref` secrets need tools in absolute PATH directories, and asdf or mise versions \
             set globally. The GitHub secret sbxw sets up already names `gh` by its absolute path.",
        );
        notes.push(
            "sbx 0.53 puts Claude Code Remote Control behind a setting: if a Remote Control sandbox no longer \
             connects, run `sbx settings set claude.remoteControl true` (`sbxw doctor` shows it). sbx also closes \
             outbound connections stalled for about 30 seconds now; `sbx settings set \
             egress.stalledConnectionTimeoutSeconds 0` turns that off.",
        );
    }
    if before < (0, 54, 0) && now >= (0, 54, 0) {
        notes.push(
            "sbx 0.54 checks kit permissions with stronger digests: a sandbox may ask again to confirm a kit's \
             permissions it already had. Answer sbx's prompt in the sandbox's terminal.",
        );
        notes.push(
            "sbx 0.54 refuses to start a sandbox whose saved mount now resolves to a different directory (a \
             moved folder, a changed symlink). sbxw shows sbx's message. A folder added in sbxw is fixed from \
             the sandbox's menu, Folders: Remove it (a stopped sandbox takes that too), start the sandbox, then \
             add the folder again. For another mount, `sbx umount` it, then mount it again (or `sbxw rm <name>` \
             and `sbxw up <name>`).",
        );
        notes.push(
            "If HTTPS from sandboxes stalls behind a firewall or a TLS-inspecting proxy since sbx 0.54, it may drop \
             post-quantum key exchange: `sbx settings set tls.postQuantumKeyExchange false`, then `sbx daemon restart` \
             (on sbx 0.55.2 or newer, never 0.55.0 or 0.55.1).",
        );
    }
    if before < (0, 55, 0) && now >= (0, 55, 0) {
        notes.push(
            "sbx 0.55 refuses a client and a daemon of different builds: if every sbx command now asks for a \
             restart, run `sbx daemon restart` once, on sbx 0.55.2 or newer (0.55.0 and 0.55.1 can remove \
             sandboxes when the daemon restarts). sbxw never restarts it.",
        );
        notes.push(
            "sbx 0.55 puts a custom secret only into Authorization, X-Api-Key and the other auth headers it lists \
             (`secret.custom.defaultHeaders`), only over HTTPS, and only when the value has at least 8 characters. \
             A secret sent in another header needs `sbx secret set-custom --placeholder P --header NAME`; a \
             shorter one must be replaced.",
        );
        notes.push(
            "sbx 0.55 reads its settings only from `sbx settings`: DOCKER_SANDBOXES_KIT_*, _SSH_*, \
             _MODEL_PROVIDERS and _CLIPBOARD_IMAGE_PASTE are ignored now (the proxy variables still work). If you \
             set one, use `sbx settings set` (kit.allowLocalKits must stay true: every sbxw kit is local).",
        );
        notes.push(
            "sbx 0.55 refuses a workspace or mount that overlaps its own configuration, state, kits or credentials \
             (a home folder as workspace can), and a port mapping that overlaps another on the same host port \
             (0.0.0.0:7070 against 127.0.0.1:7070). sbxw shows sbx's message; ports sbxw writes are on 127.0.0.x.",
        );
    }
    if before < (0, 56, 0) && now >= (0, 56, 0) {
        notes.push(
            "sbx 0.56 deprecates `sbx kit add`: a future sbx will take a kit only when a sandbox is created. Name \
             your kits in `kits` of sbxw.toml before `sbxw up` creates the sandbox. sbxw still adds a kit to an \
             existing sandbox while sbx allows it; after that, a kit added later will mean `sbxw rm <name>` then \
             `sbxw up <name>`.",
        );
        notes.push(
            "Since sbx 0.56 a kit's volumes (`volumes` in sbxw.toml) belong to the sandbox name and survive `sbx rm` \
             (so `sbxw rm` too): list them with `sbx volume ls` and remove them with `sbx volume rm`. sbxw removes \
             no volume itself.",
        );
        notes.push(
            "sbx 0.56 refuses, with a 403 that names `sbx secret set-custom --header`, a request that carries a \
             custom secret's placeholder only in headers the secret is not bound to. sbx also warns, when its daemon \
             starts and in `sbx secret ls`, about custom secrets stored before 0.55 that name no header.",
        );
    }
    if before < (0, 57, 0) && now >= (0, 57, 0) {
        // First of its block: until it is done, sbx commands can fail.
        notes.push(
            "sbx 0.57 retires SBX_NO_TELEMETRY. If you relied on it to disable usage analytics, save the setting \
             and restart sbx's daemon: `sbx settings set telemetry.disabled true`, then `sbx daemon restart` (only \
             0.55.0 and 0.55.1 could remove sandboxes on a restart). Until the opt-out is saved, sbx commands can \
             fail, and sbxw with them. sbxw never restarts the daemon.",
        );
        notes.push(
            "sbx 0.57 rejects a new mount that overlaps its credentials bindings directory, read-only mounts and \
             mounts of a parent directory included: mounting all of `~/.config` can overlap `~/.config/sbx`. sbxw \
             shows sbx's message; mount the folders you need rather than their parent.",
        );
        notes.push(
            "sbx 0.57 deprecates kit formats v1 and v2. sbxw's kits are v3 and sbxw already refuses a local v1 or v2 \
             kit: write your own kits as v3.",
        );
    }
    notes
}

/// The release whose `sbx setup ssh` writes a configuration crafted host or
/// user names cannot run commands through (with older OpenSSH clients); a
/// configuration written before it stays unsafe until setup runs again.
pub const SSH_CONFIG_SINCE: (u32, u32, u32) = (0, 54, 0);

/// Must `sbx setup ssh` run again? When sbx is `now` 0.54 or newer and the
/// configuration was last written (`refreshed_at`, the sbx version sbxw ran
/// setup with; `None` when sbxw never did) by an older one or nobody knows.
/// Whether SSH is set up at all is the caller's to know.
pub fn ssh_refresh_due(refreshed_at: Option<&str>, now: &str) -> bool {
    parse_version(now).is_some_and(|v| v >= SSH_CONFIG_SINCE) && refreshed_at.and_then(parse_version).is_none_or(|v| v < SSH_CONFIG_SINCE)
}

/// The sbx version in `raw`, however it is framed: the first `MAJOR.MINOR[.PATCH]`
/// on a line that says "version", read before any "build" on it (0.55 adds a
/// build ID, whose shape is unverified), else the first one anywhere. A digit
/// run inside a longer token ("sha256") or a four-digit year is not one.
pub fn parse_version(raw: &str) -> Option<(u32, u32, u32)> {
    raw.lines()
        .filter_map(|line| {
            let lower = line.to_ascii_lowercase();
            let at = lower.find("version")?;
            let end = lower[at..].find("build").map_or(line.len(), |b| at + b);
            first_version(&line[at..end])
        })
        .next()
        .or_else(|| first_version(raw))
}

fn first_version(raw: &str) -> Option<(u32, u32, u32)> {
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        if i > 0 && chars[i - 1].is_ascii_alphanumeric() && !matches!(chars[i - 1], 'v' | 'V') {
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            continue;
        }
        let start = i;
        let mut nums: Vec<u32> = Vec::new();
        loop {
            let from = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if from == i {
                break;
            }
            match chars[from..i].iter().collect::<String>().parse::<u32>() {
                Ok(n) => nums.push(n),
                Err(_) => break,
            }
            if nums.len() == 3 || i >= chars.len() || chars[i] != '.' {
                break;
            }
            i += 1;
        }
        if nums.len() >= 2 && nums[0] < 1000 {
            return Some((nums[0], nums[1], *nums.get(2).unwrap_or(&0)));
        }
        if i == start {
            i += 1;
        }
    }
    None
}

/// The oldest sbx sbxw creates a sandbox of `agent` with. `None`: any sbx
/// sbxw works against ([`MIN_VERSION`]), which is Claude Code's case.
pub fn agent_since(agent: AgentKind) -> Option<(u32, u32, u32)> {
    match agent {
        AgentKind::Claude => None,
        AgentKind::Codex => Some(CODEX_SINCE),
    }
}

/// Why an sbx of `version` (`None`: it could not be read) is not asked to
/// create a sandbox of `agent`, as the sentence to show; `None` when it may
/// be. An unreadable version is refused like an older one, as for an
/// automatic host port: sbxw names no agent to an sbx it cannot tell has it.
pub fn agent_refusal(agent: AgentKind, version: Option<(u32, u32, u32)>) -> Option<String> {
    let (a, b, c) = agent_since(agent)?;
    let found = match version {
        Some(v) if v >= (a, b, c) => return None,
        Some((x, y, z)) => format!("this is sbx {x}.{y}.{z}"),
        None => "the version of this sbx could not be read".to_string(),
    };
    Some(format!("a {} sandbox needs sbx {a}.{b}.{c} or newer (the oldest release checked with it): {found}", agent.label()))
}

/// Everything `create` needs beyond the name.
#[derive(Clone, Default, Debug)]
pub struct CreateOpts {
    /// The agent the sandbox runs, `sbx create`'s first argument: Claude
    /// Code unless said. Codex needs [`CODEX_SINCE`] ([`Sbx::check_agent`]).
    pub agent: AgentKind,
    pub workspace: String,
    pub ro_mounts: Vec<String>,
    /// Extra directories mounted writable (the sandbox that fills the kit cache).
    pub rw_mounts: Vec<String>,
    /// Every kit, credentials kit first: creation applies them whole.
    pub kits: Vec<String>,
    /// `-p` specs: all-or-nothing, a busy host port 409s the whole create.
    pub publish: Vec<String>,
    /// `HOST:TARGET` for kit-declared host mounts (`--mount`, 0.50).
    pub kit_mounts: Vec<String>,
    pub skills: Option<String>,
    pub pull: Option<String>,
    pub env: Vec<String>,
    pub env_files: Vec<String>,
    /// A saved template (`sbx template save`): a local snapshot needs no
    /// registry round-trip, so creation skips the image pull.
    pub template: Option<String>,
    /// `PATH[:TARGET][:ro]` workspaces beside the main one (0.51 targets).
    pub workspaces: Vec<String>,
    /// `--cpus` and `--memory`; `None` is sbx's default.
    pub cpus: Option<u32>,
    pub memory: Option<String>,
}

pub fn create_args(name: &SandboxName, o: &CreateOpts) -> Vec<String> {
    let mut a: Vec<String> = vec!["create".into(), o.agent.sbx_agent().into(), o.workspace.clone(), "--name".into(), name.to_string()];
    if let Some(t) = &o.template {
        a.extend(["--template".into(), t.clone()]);
    }
    a.extend(o.rw_mounts.iter().cloned());
    a.extend(o.ro_mounts.iter().map(|m| format!("{m}:ro")));
    a.extend(o.workspaces.iter().cloned());
    if let Some(c) = o.cpus {
        a.extend(["--cpus".into(), c.to_string()]);
    }
    if let Some(m) = &o.memory {
        a.extend(["--memory".into(), m.clone()]);
    }
    for k in &o.kits {
        a.extend(["--kit".into(), k.clone()]);
    }
    for p in &o.publish {
        a.extend(["-p".into(), p.clone()]);
    }
    for m in &o.kit_mounts {
        a.extend(["--mount".into(), m.clone()]);
    }
    if let Some(m) = &o.skills {
        a.push(format!("--skills={m}"));
    }
    if let Some(p) = &o.pull {
        a.push(format!("--pull={p}"));
    }
    // Files first, then -e (sbx gives -e precedence over files whatever the
    // order), so a log line reads the way the rule does.
    for f in &o.env_files {
        a.extend(["--env-file".into(), f.clone()]);
    }
    for e in &o.env {
        a.extend(["-e".into(), e.clone()]);
    }
    a
}

/// Re-attach the agent. The env flags apply to the agent session: how an
/// edited `env` reaches a sandbox that already exists. `agent_flags` go to
/// the agent itself, after `--`: sbx 0.53 adds them after the workload's own
/// when the first begins with `-`, which is all sbxw ever passes (`--chrome`).
pub fn attach_args(name: &SandboxName, env: &[String], env_files: &[String], workdir: &str, agent_flags: &[&str]) -> Vec<String> {
    let mut a = vec!["run".to_string(), "--name".into(), name.to_string()];
    // This session only, re-attach included (0.51).
    if !workdir.is_empty() {
        a.extend(["--workdir".into(), workdir.to_string()]);
    }
    for f in env_files {
        a.extend(["--env-file".into(), f.clone()]);
    }
    for e in env {
        a.extend(["-e".into(), e.clone()]);
    }
    if !agent_flags.is_empty() {
        a.push("--".into());
        a.extend(agent_flags.iter().map(|f| f.to_string()));
    }
    a
}

/// `sbx exec -i <name> -- <args>`: a long-lived command whose stdin and
/// stdout stay open (the Browser panel's bridge). `-i` without `-t`, as
/// [`Sbx::exec`]: a PTY would rewrite the bytes.
pub fn exec_stream_args(name: &SandboxName, args: &[&str]) -> Vec<String> {
    let mut a = vec!["exec".to_string(), "-i".into(), name.to_string(), "--".into()];
    a.extend(args.iter().map(|x| x.to_string()));
    a
}

/// Ends one agent process in a sandbox, as the person asked (the End session
/// of an old copy of the main session): `$1` the pid, `$2` the start time the
/// hooks reported for it (field 22 of its stat). Refused when the pid now runs
/// another process (start time changed: a reused pid is never signalled).
/// Sends TERM only, then waits 5 s at most for it to go. Exit codes: 0 ended,
/// 3 not that process (gone, or another one), 4 still running, 5 the signal
/// failed.
pub const END_PROC_SCRIPT: &str = r#"pid=$1; want=$2
case "$pid$want" in *[!0-9]*|"") exit 3;; esac
start_of() { s=$(cat /proc/$pid/stat 2>/dev/null) || return 1; r=${s##*) }; set -- $r; [ "$1" = Z ] && return 1; echo "${20}"; }
[ "$(start_of)" = "$want" ] || exit 3
kill -TERM "$pid" 2>/dev/null || exit 5
i=0
while [ $i -lt 50 ]; do
  [ "$(start_of)" = "$want" ] || exit 0
  sleep 0.1
  i=$((i+1))
done
exit 4"#;

/// The arguments of [`Sbx::exec`] that run [`END_PROC_SCRIPT`] for process
/// `pid` started at `start`: both digits only, else `None`.
pub fn end_proc_args(pid: &str, start: &str) -> Option<Vec<String>> {
    let digits = |s: &str| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit());
    (digits(pid) && digits(start)).then(|| ["sh", "-c", END_PROC_SCRIPT, "sh", pid, start].iter().map(|s| s.to_string()).collect())
}

pub fn bash_args(name: &SandboxName) -> Vec<String> {
    vec!["exec".into(), "-it".into(), name.to_string(), "--".into(), "bash".into()]
}

pub fn shell_args(name: &SandboxName, shell: &str) -> Vec<String> {
    vec!["exec".into(), "-it".into(), name.to_string(), "--".into(), shell.into()]
}

pub fn env_create_args(paths: &[String], name: &SandboxName, env_args: &[String]) -> Vec<String> {
    let mut a = vec!["env".to_string(), "create".into()];
    a.extend(paths.iter().cloned());
    a.extend(["--name".into(), name.to_string()]);
    for e in env_args {
        a.extend(["--env-arg".into(), e.clone()]);
    }
    a
}

pub fn policy_rule_args(decision: &str, sandbox: Option<&SandboxName>, resources: &str, http: &HttpMatch) -> Vec<String> {
    let mut a = vec!["policy".to_string(), decision.into(), "network".into()];
    if let Some(n) = sandbox {
        a.extend(["--sandbox".into(), n.to_string()]);
    }
    a.extend(http.args());
    a.push(resources.into());
    a
}

pub fn policy_rm_args(rule: &str, sandbox: Option<&SandboxName>) -> Vec<String> {
    let mut a: Vec<String> = ["policy", "rm", "network", "--id", rule].map(String::from).to_vec();
    if let Some(n) = sandbox {
        a.extend(["--sandbox".into(), n.to_string()]);
    }
    a.push("--force".into());
    a
}

/// The scope of `sbx secret set`: global says nothing, a sandbox is
/// `--sandbox N` (the positional and `-g` spellings print deprecation warnings).
pub fn secret_args(service: &str, sandbox: Option<&SandboxName>) -> Vec<String> {
    let mut a = vec!["secret".to_string(), "set".into()];
    if let Some(n) = sandbox {
        a.extend(["--sandbox".into(), n.to_string()]);
    }
    a.push(service.into());
    a
}

/// `sbx secret set --sandbox N SERVICE --ref REF`: a secret sbx reads from
/// 1Password or AWS Secrets Manager itself, for one sandbox. For an account
/// whose key is a reference (T-37, increment I2b will call it).
///
/// UNVERIFIED: sbx 0.54's help lists `--ref` and `--sandbox`, but nobody has
/// run them together yet. Check on the host before relying on it:
/// `sbx secret set --sandbox <name> anthropic --ref op://vault/item/field`.
/// The reference is one argv word, never through a shell, and only one of
/// the closed shapes `Reference::parse` takes.
pub fn secret_ref_args(service: &str, sandbox: &SandboxName, reference: &sbxw_core::accounts::Reference) -> Vec<String> {
    let mut a = secret_args(service, Some(sandbox));
    a.extend(["--ref".into(), reference.as_str().into()]);
    a
}

/// Snapshot a sandbox into a local template. No `--description`: sbx 0.49
/// takes it only with `--cloud` and refuses a local save that carries it.
pub fn template_save_args(name: &SandboxName, tag: &str) -> Vec<String> {
    vec!["template".to_string(), "save".into(), name.to_string(), tag.into()]
}

/// `sbx mount SANDBOX MOUNT_SPEC` (0.54): a host folder bind-mounted into a
/// running sandbox, restored after a stop and start. `--no-input` (global):
/// sbxw answers no prompt, so a mount that wanted one fails with sbx's own
/// words. Never `--force`, and never `--workdir`, whose prompt `--force` skips.
pub fn mount_args(name: &SandboxName, folder: &sbxw_core::config::Workspace) -> Vec<String> {
    vec!["mount".into(), name.to_string(), folder.mount_spec(), "--no-input".into()]
}

/// `sbx umount SANDBOX MOUNT_SPEC` (0.54): the host path and target the
/// folder was mounted with, no mode. sbx takes it on a stopped sandbox (the
/// saved mount goes) and for a host folder that no longer exists.
pub fn umount_args(name: &SandboxName, folder: &sbxw_core::config::Workspace) -> Vec<String> {
    vec!["umount".into(), name.to_string(), folder.umount_spec(), "--no-input".into()]
}

pub fn prune_args(until: Option<&str>, dry_run: bool) -> Vec<String> {
    let mut a = vec!["prune".to_string(), if dry_run { "--dry-run" } else { "--force" }.into()];
    if let Some(u) = until {
        a.extend(["--filter".into(), format!("until={u}")]);
    }
    a
}

/// Did sbx refuse the command line itself (an older sbx without the
/// command, or a form it does not take), rather than the work?
pub fn is_usage_error(err: &str) -> bool {
    let e = err.to_lowercase();
    ["unknown command", "unknown flag", "unknown shorthand", "usage:", "invalid argument", "accepts ", "invalid port", "invalid spec", "invalid publish"]
        .iter()
        .any(|p| e.contains(p))
}

/// A publish spec `[[HOST_IP:]HOST_PORT:]SANDBOX_PORT[/PROTO]` as sbxw writes
/// them: digits, dots, colons and a protocol, never a flag.
fn check_port_spec(spec: &str) -> Result<()> {
    let (ports, proto) = spec.split_once('/').unwrap_or((spec, "tcp"));
    let ok = !ports.is_empty()
        && !ports.starts_with(':')
        && ports.split(':').count() <= 3
        && ports.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ':')
        && matches!(proto, "tcp" | "udp" | "tcp4" | "tcp6" | "udp4" | "udp6");
    if !ok {
        bail!("not a port spec: {spec:?}");
    }
    Ok(())
}

/// The spec sent to sbx 0.54's `port unpublish`: `127.0.0.1:HP:SP` with no
/// protocol or `/tcp4` becomes `HP:SP` (the form seen to work on 0.54, the
/// same binding by its grammar); anything else is left as it is.
pub fn unpublish_spec_054(spec: &str) -> String {
    let (ports, proto) = spec.split_once('/').map_or((spec, None), |(p, x)| (p, Some(x)));
    match ports.strip_prefix("127.0.0.1:") {
        Some(rest) if rest.split(':').count() == 2 && matches!(proto, None | Some("tcp4")) => rest.to_string(),
        _ => spec.to_string(),
    }
}

/// The host port sbx says it assigned to `sandbox_port` on `host_ip`, from
/// its answer to `port publish`: see [`assigned_mapping`].
pub fn assigned_host_port(said: &str, host_ip: &str, sandbox_port: u16) -> Option<u16> {
    assigned_mapping(said, host_ip, sandbox_port).map(|m| m.host_port)
}

/// The mapping sbx says it published for `sandbox_port` on `host_ip`. sbx
/// 0.54's `port publish --format json` prints rows as `port ls` does, with an
/// `action` (`[{"action":"published","host_ip":"127.0.0.1","host_port":49152,
/// "sandbox_port":3000,"protocol":"tcp4"}]`); read tolerantly: the whole
/// answer or any line of it as a row or rows, rows under any key of an
/// object, else an `IP:PORT` address in its text. `None` when none of that.
pub fn assigned_mapping(said: &str, host_ip: &str, sandbox_port: u16) -> Option<PortMapping> {
    let mine = |rows: Vec<PortMapping>| rows.into_iter().find(|m| m.sandbox_port == sandbox_port && (m.host_ip == host_ip || m.host_ip == "0.0.0.0"));
    let from_json = |text: &str| -> Option<PortMapping> {
        let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
        let mut tries = vec![v.clone()];
        if let Some(o) = v.as_object() {
            tries.push(serde_json::Value::Array(vec![v.clone()]));
            tries.extend(o.values().filter(|x| x.is_array() || x.is_object()).cloned());
        }
        tries.into_iter().find_map(|t| {
            let t = if t.is_object() { serde_json::Value::Array(vec![t]) } else { t };
            mine(sbxw_core::ports::parse_ports_json(&t.to_string())?)
        })
    };
    let fill = |mut m: PortMapping| {
        // A row without `host_ip` reads as 0.0.0.0: sbx bound the loopback it was asked for.
        m.host_ip = host_ip.to_string();
        m
    };
    if let Some(m) = from_json(said) {
        return Some(fill(m));
    }
    for line in said.lines().map(str::trim).filter(|l| l.starts_with('{') || l.starts_with('[')) {
        if let Some(m) = from_json(line) {
            return Some(fill(m));
        }
    }
    let prefix = format!("{host_ip}:");
    said.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '"' | '\'' | '/'))
        .filter_map(|w| w.trim_start_matches("http://").strip_prefix(prefix.as_str()))
        .filter_map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u16>().ok())
        .find(|p| *p != 0)
        .map(|host_port| PortMapping { sandbox_port, proto: AUTO_PORT_PROTO.into(), host_ip: host_ip.to_string(), host_port, active: true })
}

/// The protocol of a spec without one, on sbx 0.54: `tcp4` (127.0.0.1 only).
pub const AUTO_PORT_PROTO: &str = "tcp4";

/// The only host IP sbx assigns a host port on: a bare `SANDBOX_PORT` spec
/// binds loopback, and the grammar has no `HOST_IP::SANDBOX_PORT`.
pub const AUTO_PORT_IP: &str = "127.0.0.1";

/// Why an automatic host port on another address is refused.
pub const AUTO_PORT_LOOPBACK_ONLY: &str = "sbx picks a host port only on the loopback address 127.0.0.1: name the host port";

/// What `sbx policy check network` (0.54) said of one target: `allowed`
/// and the `rule` that decided, when its answer says so, and `raw`, its
/// answer as printed, always.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PolicyCheck {
    pub allowed: Option<bool>,
    pub rule: Option<String>,
    pub raw: String,
}

/// The release that added `sbx policy check network`.
pub const POLICY_CHECK_SINCE: (u32, u32, u32) = (0, 54, 0);

/// [`PolicyCheck`] out of `raw`: a JSON object (`allowed` or `decision`,
/// `rule`/`rule_id`/`rule_name`/`id`, or a nested `rule.name|id`), else
/// text: `allow`/`deny` words and the word after `rule`. Not documented.
pub fn parse_policy_check(raw: &str) -> PolicyCheck {
    let mut c = PolicyCheck { raw: raw.trim().to_string(), ..Default::default() };
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
        let text = |v: &serde_json::Value, keys: &[&str]| keys.iter().find_map(|k| v.get(*k).and_then(|x| x.as_str())).map(String::from);
        c.allowed = v.get("allowed").and_then(|a| a.as_bool()).or_else(|| {
            let d = text(&v, &["decision", "action", "result"])?.to_ascii_lowercase();
            d.starts_with("allow").then_some(true).or(d.starts_with("den").then_some(false).or(d.starts_with("block").then_some(false)))
        });
        c.rule = text(&v, &["rule_name", "rule", "rule_id", "id"]).or_else(|| v.get("rule").and_then(|r| text(r, &["name", "id"])));
        return c;
    }
    let lower = raw.to_ascii_lowercase();
    c.allowed = if lower.contains("denied") || lower.contains("blocked") || lower.contains("not allowed") {
        Some(false)
    } else if lower.contains("allowed") {
        Some(true)
    } else {
        None
    };
    let words: Vec<&str> = raw.split_whitespace().collect();
    c.rule = words
        .windows(2)
        .find(|w| w[0].trim_matches(|ch: char| matches!(ch, ':' | '(' | ',')).eq_ignore_ascii_case("rule"))
        .map(|w| w[1].trim_matches(|ch: char| matches!(ch, '"' | '\'' | '`' | ',' | '.' | '(' | ')')).to_string())
        .filter(|r| !r.is_empty());
    c
}

/// Did sbx refuse because it wanted a yes it could not ask for?
pub fn wants_confirmation(err: &str) -> bool {
    let e = err.to_lowercase();
    e.contains("--force") || e.contains("confirm") || e.contains("not a terminal") || e.contains("non-interactive")
}

#[derive(Clone)]
pub struct Sbx {
    runner: Arc<dyn Runner>,
    timeouts: Timeouts,
    /// The version once read (see [`Sbx::known_version`]), shared by clones.
    version_seen: Arc<std::sync::Mutex<Option<(u32, u32, u32)>>>,
}

/// How long an `sbx` call may take before it is stopped, so a wedged sbx
/// cannot hold its caller (a reconcile tick, a request handler) for ever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    /// Every command not named below: a list, a lookup, a policy or secret
    /// change. sbx answers these in seconds.
    pub ordinary: Duration,
    /// Commands that are slow but end on their own: `stop` and `rm` (a VM
    /// shutting down), `run` (`run -d` boots one), `template` (saving an
    /// image), `prune` and `diagnose` (walk every image or log).
    pub long: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self { ordinary: Duration::from_secs(60), long: Duration::from_secs(15 * 60) }
    }
}

impl Timeouts {
    /// The bound for one argv; `None` for commands whose length is not sbx's
    /// but the work's: `create` (pulls the image, streams progress), `exec`
    /// (runs whatever it was given; callers that know a bound set their own,
    /// as the code map run does), `mcp auth` (waits on the person's sign-in
    /// in a browser).
    pub fn for_args(&self, args: &[String]) -> Option<Duration> {
        let a: Vec<&str> = args.iter().take(2).map(String::as_str).collect();
        match a.as_slice() {
            ["create", ..] | ["exec", ..] | ["mcp", "auth"] => None,
            ["stop" | "rm" | "run" | "template" | "prune" | "diagnose", ..] => Some(self.long),
            _ => Some(self.ordinary),
        }
    }
}

/// What a timed-out call is called in its error: the subcommand, never an
/// argument (a name, a command, a value).
fn command_class(args: &[String]) -> String {
    let first = args.first().map(String::as_str).unwrap_or("");
    match (first, args.get(1)) {
        ("policy" | "mcp" | "template" | "secret" | "setting", Some(sub)) if sub.chars().all(|c| c.is_ascii_lowercase() || c == '-') => format!("{first} {sub}"),
        // `port`'s second word is its verb; `ports`'s is a sandbox name.
        ("port", Some(sub)) if matches!(sub.as_str(), "ls" | "publish" | "unpublish") => format!("port {sub}"),
        _ => first.to_string(),
    }
}

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

impl Sbx {
    pub fn new(runner: Arc<dyn Runner>) -> Self {
        Self { runner, timeouts: Timeouts::default(), version_seen: Arc::default() }
    }

    /// The same client with other bounds (tests shorten them).
    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    /// Every call goes through here: bounded by its class, the child killed
    /// when the bound passes (the runner's future is dropped, and both local
    /// runners spawn with `kill_on_drop`).
    ///
    /// Each call's wall time is noted by subcommand ([`timing`]): in the
    /// bring-up it belongs to, else in the debug log.
    async fn run(&self, inv: Invocation) -> Result<Output> {
        let class = command_class(&inv.args);
        let started = std::time::Instant::now();
        let out = match self.timeouts.for_args(&inv.args) {
            None => self.runner.run(inv).await,
            Some(bound) => match tokio::time::timeout(bound, self.runner.run(inv)).await {
                Ok(out) => out,
                Err(_) => {
                    tracing::warn!("`sbx {class}` did not finish within {} s; stopped", bound.as_secs());
                    Err(anyhow!("`sbx {class}` did not finish within {} s and was stopped", bound.as_secs()))
                }
            },
        };
        timing::note(&class, started, out.as_ref().is_ok_and(Output::success));
        out
    }

    pub fn process() -> Self {
        Self::new(Arc::new(runner::Process::default()))
    }

    /// Run; fail with sbx's own words.
    async fn checked(&self, inv: Invocation) -> Result<Output> {
        let args = inv.args.clone();
        let out = self.run(inv).await?;
        if !out.success() {
            return Err(command_error(&args, &out));
        }
        Ok(out)
    }

    /// Some commands write to stderr off a TTY, so an empty stdout falls back
    /// to stderr.
    async fn capture(&self, args: Vec<String>) -> Result<String> {
        let out = self.checked(Invocation::new(args)).await?;
        if !out.stdout.is_empty() {
            return Ok(out.stdout_str());
        }
        Ok(String::from_utf8_lossy(&out.stderr).into_owned())
    }

    pub async fn raw(&self, inv: Invocation) -> Result<Output> {
        self.run(inv).await
    }

    /// `sbx --version`, parsed: the client's version, which starts no daemon (0.51).
    pub async fn version(&self) -> Result<Option<(u32, u32, u32)>> {
        Ok(parse_version(&self.capture(s(&["--version"])).await?))
    }

    /// Refuse an sbx older than the floor. An unreadable version is a warning,
    /// never a refusal: sbxw does not get to veto on output format.
    pub async fn check_version(&self, skip: bool) -> Result<Option<String>> {
        let v = self.version().await.map_err(|e| {
            anyhow!("`sbx --version` failed — install the standalone sbx binary and put it on PATH ({e:#})")
        })?;
        let shown = v.map(|(a, b, c)| format!("{a}.{b}.{c}"));
        if let Some(found) = v {
            if found < MIN_VERSION && !skip {
                let (a, b, c) = found;
                let (x, y, z) = MIN_VERSION;
                bail!(
                    "this sbx is {a}.{b}.{c}, but sbxw needs {x}.{y}.{z} or newer. Upgrade sbx, or \
                     set {SKIP_VERSION_CHECK_ENV}=1 to run anyway — expect failures rather than \
                     degraded behaviour: sbxw carries no fallbacks for older releases."
                );
            }
        } else {
            tracing::warn!("could not read a version out of `sbx version` — continuing");
        }
        Ok(shown)
    }

    /// Every sandbox; empty when `sbx ls` fails (callers treat empty as
    /// "could not tell", never as "all gone").
    pub async fn ls(&self) -> Vec<SandboxInfo> {
        match self.capture(s(&["ls", "--format", "json"])).await {
            Ok(raw) => parse_ls_json(&raw).unwrap_or_else(|| {
                tracing::warn!("`sbx ls --format json` printed something other than JSON");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        }
    }

    pub async fn lookup(&self, name: &SandboxName) -> Option<SandboxInfo> {
        self.ls().await.into_iter().find(|i| i.name == name.as_str())
    }

    pub async fn exists(&self, name: &SandboxName) -> bool {
        self.lookup(name).await.is_some()
    }

    pub async fn is_running(&self, name: &SandboxName) -> bool {
        self.lookup(name).await.is_some_and(|i| i.is_running())
    }

    /// Poll until running, the interval doubling from 100 ms to 500 ms.
    pub async fn wait_until_running(&self, name: &SandboxName, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut pause = Duration::from_millis(100);
        loop {
            if self.is_running(name).await {
                return true;
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return false;
            }
            tokio::time::sleep(pause.min(deadline - now)).await;
            pause = (pause * 2).min(Duration::from_millis(500));
        }
    }

    /// Refuses, in words, an agent this sbx is not verified to have
    /// ([`agent_refusal`]), from its version, read once and kept. Claude
    /// Code is never refused, and no version is read for it. [`Self::create`]
    /// asks this first; a caller that prepares anything before the creation
    /// asks it before that.
    pub async fn check_agent(&self, agent: AgentKind) -> Result<()> {
        if agent_since(agent).is_none() {
            return Ok(());
        }
        match agent_refusal(agent, self.known_version().await) {
            Some(why) => bail!("{why}"),
            None => Ok(()),
        }
    }

    /// `sbx create`, its output forwarded line by line to `on_line`. An
    /// agent this sbx is not verified to have is refused before sbx is asked
    /// to create anything ([`Self::check_agent`]).
    pub async fn create(&self, name: &SandboxName, opts: &CreateOpts, on_line: Option<runner::LineSink>) -> Result<()> {
        self.check_agent(opts.agent).await?;
        let tail = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::<String>::new()));
        let t = tail.clone();
        let sink: runner::LineSink = Arc::new(move |line: &str| {
            {
                let mut t = t.lock().unwrap();
                // sbx 0.54 keeps a failed kit install's diagnostics and the
                // hosts it denied: room for them (command_error caps the text).
                if t.len() == 40 {
                    t.pop_front();
                }
                t.push_back(line.to_string());
            }
            if let Some(f) = &on_line {
                f(line);
            }
        });
        let args = create_args(name, opts);
        let started = std::time::Instant::now();
        let out = self
            .runner
            .run(Invocation {
                args: args.clone(),
                stdin: None,
                on_line: Some(sink),
            })
            .await;
        timing::note("create", started, out.as_ref().is_ok_and(Output::success));
        let out = out?;
        if !out.success() {
            let said = Vec::from(std::mem::take(&mut *tail.lock().unwrap())).join("\n");
            let out = if said.is_empty() { out } else { Output { stderr: said.into_bytes(), stdout: Vec::new(), ..out } };
            return Err(SbxFailure::new(&args, &out).into());
        }
        Ok(())
    }

    pub async fn run_detached(&self, name: &SandboxName) -> Result<()> {
        self.capture(s(&["run", "-d", "--name", name.as_str()])).await.map(drop)
    }

    pub async fn stop(&self, name: &SandboxName) -> Result<()> {
        self.checked(Invocation::new(s(&["stop", name.as_str()]))).await.map(drop)
    }

    /// Mount a host folder into a running sandbox ([`mount_args`]); a
    /// refusal is sbx's own words.
    pub async fn mount(&self, name: &SandboxName, folder: &sbxw_core::config::Workspace) -> Result<()> {
        self.checked(Invocation::new(mount_args(name, folder))).await.map(drop)
    }

    /// Undo a [`Self::mount`] ([`umount_args`]), running or stopped; a
    /// refusal is sbx's own words.
    pub async fn umount(&self, name: &SandboxName, folder: &sbxw_core::config::Workspace) -> Result<()> {
        self.checked(Invocation::new(umount_args(name, folder))).await.map(drop)
    }

    /// `--force`: sbxw's own daemon keeps a session attached, and an unforced
    /// rm refuses a sandbox in use. One result per target, so a partial
    /// failure still lets the caller forget the sandboxes that did go; an
    /// error only when sbx gave no per-target answer.
    pub async fn rm(&self, names: &[SandboxName]) -> Result<Vec<RmResult>> {
        let mut a = s(&["rm", "--force", "--format", "json"]);
        a.extend(names.iter().map(|n| n.to_string()));
        let out = self.run(Invocation::new(a.clone())).await?;
        if let Some(results) = parse_rm_json(&out.stdout_str()).filter(|r| !r.is_empty()) {
            return Ok(results);
        }
        if !out.success() {
            return Err(command_error(&a, &out));
        }
        Ok(names
            .iter()
            .map(|n| RmResult { name: n.to_string(), removed: true, error: None })
            .collect())
    }

    pub async fn prune(&self, until: Option<&str>, dry_run: bool) -> Result<String> {
        self.capture(prune_args(until, dry_run)).await
    }

    /// The live mappings, from the documented JSON rows: `port ls` on sbx
    /// 0.54, `ports` before it (and when `port ls` refuses `--format json`).
    pub async fn ports(&self, name: &SandboxName) -> Vec<PortMapping> {
        let parse = |r: String| sbxw_core::ports::parse_ports_json(&r);
        if self.has_port_command().await {
            if let Some(rows) = self.capture(s(&["port", "ls", name.as_str(), "--format", "json"])).await.ok().and_then(parse) {
                return rows;
            }
        }
        self.capture(s(&["ports", name.as_str(), "--format", "json"])).await.ok().and_then(parse).unwrap_or_default()
    }

    /// The mappings as sbx prints them for a person.
    pub async fn ports_raw(&self, name: &SandboxName) -> Result<String> {
        if self.has_port_command().await {
            match self.capture(s(&["port", "ls", name.as_str()])).await {
                Ok(out) => return Ok(out),
                Err(e) if !is_usage_error(&format!("{e:#}")) => return Err(e),
                Err(_) => {}
            }
        }
        self.capture(s(&["ports", name.as_str()])).await
    }

    /// Publish `[[HOST_IP:]HOST_PORT:]SANDBOX_PORT[/PROTOCOL]`: `port publish`
    /// on sbx 0.54, whose help gives exactly that grammar, so its refusal is
    /// the answer; `ports --publish` before 0.54 (or an unreadable version).
    pub async fn publish(&self, name: &SandboxName, spec: &str) -> Result<()> {
        check_port_spec(spec)?;
        if !self.has_port_command().await {
            return self.checked(Invocation::new(s(&["ports", name.as_str(), "--publish", spec]))).await.map(drop);
        }
        self.checked(Invocation::new(s(&["port", "publish", name.as_str(), spec]))).await.map(drop)
    }

    /// Unpublish one mapping: `port unpublish` on 0.54, `ports --unpublish`
    /// before it, or when 0.54 refuses the spec's form as usage. On 0.54 a
    /// tcp4 mapping on 127.0.0.1 is sent as `HOST_PORT:SANDBOX_PORT`, the
    /// form seen to work there (the same binding: no host IP is loopback,
    /// no protocol tcp4); any other spec as given.
    pub async fn unpublish(&self, name: &SandboxName, spec: &str) -> Result<()> {
        check_port_spec(spec)?;
        let legacy = s(&["ports", name.as_str(), "--unpublish", spec]);
        if !self.has_port_command().await {
            return self.checked(Invocation::new(legacy)).await.map(drop);
        }
        let short = unpublish_spec_054(spec);
        let Err(new) = self.checked(Invocation::new(s(&["port", "unpublish", name.as_str(), &short]))).await else {
            return Ok(());
        };
        if !is_usage_error(&format!("{new:#}")) {
            return Err(new);
        }
        self.checked(Invocation::new(legacy))
            .await
            .map(drop)
            .map_err(|old| anyhow!("{old:#}\n(`sbx ports` tried after `sbx port unpublish` refused the spec: {new:#})"))
    }

    /// Publish `sandbox_port` on loopback `host_ip`, at `host_port` or, when
    /// `None`, at a port sbx assigns (0.54: an older sbx is refused here).
    /// sbx assigns a port only on 127.0.0.1: the spec is the bare sandbox
    /// port, which 0.54 binds on 127.0.0.1 with its default protocol, tcp4;
    /// any other `host_ip` without a host port is refused before sbx runs.
    /// The mapping as published: read from sbx's JSON answer, else found by
    /// listing the ports afterwards.
    pub async fn port_publish(&self, name: &SandboxName, host_ip: &str, host_port: Option<u16>, sandbox_port: u16) -> Result<PortMapping> {
        if !sbxw_core::hosts::is_ipv4_literal(host_ip) || sandbox_port == 0 || host_port == Some(0) {
            bail!("not a port mapping: {host_ip}:{}:{sandbox_port}", host_port.map(|p| p.to_string()).unwrap_or_default());
        }
        if let Some(hp) = host_port {
            self.publish(name, &format!("{host_ip}:{hp}:{sandbox_port}")).await?;
            // No protocol in the spec: 0.54 reads it as tcp4, older sbx as tcp.
            let proto = if self.has_port_command().await { AUTO_PORT_PROTO } else { "tcp" };
            return Ok(PortMapping { sandbox_port, proto: proto.into(), host_ip: host_ip.to_string(), host_port: hp, active: true });
        }
        if host_ip != AUTO_PORT_IP {
            bail!("{AUTO_PORT_LOOPBACK_ONLY}");
        }
        if !self.has_port_command().await {
            bail!("an automatic host port needs sbx {}.{}.{} or newer: name the host port", PORT_SINCE.0, PORT_SINCE.1, PORT_SINCE.2);
        }
        let before = self.ports(name).await;
        // The bare sandbox port, as sbx's help writes it (`sbx port publish
        // my-sandbox 8080`): loopback, tcp4, an ephemeral host port. No
        // `/tcp4`: that is the default, and the form the help shows.
        let out = self.checked(Invocation::new(s(&["port", "publish", name.as_str(), &sandbox_port.to_string(), "--format", "json"]))).await?;
        let said = format!("{}\n{}", out.stdout_str(), String::from_utf8_lossy(&out.stderr));
        if let Some(m) = assigned_mapping(&said, host_ip, sandbox_port) {
            return Ok(m);
        }
        self.ports(name)
            .await
            .into_iter()
            .find(|m| m.sandbox_port == sandbox_port && m.host_ip == host_ip && !before.contains(m))
            .ok_or_else(|| anyhow!("sbx published sandbox port {sandbox_port} but did not say on which host port, and `sbx port ls` does not list a new one"))
    }

    /// Does this sbx have `sbx port` (0.54)? From its version, read once and
    /// kept; an unreadable one is an older sbx, whose `sbx ports` 0.54 keeps.
    pub async fn has_port_command(&self) -> bool {
        self.known_version().await.is_some_and(|v| v >= PORT_SINCE)
    }

    /// [`Self::version`], read once per client while it reads; an answer
    /// that is not a version is asked again next time.
    /// The version [`Self::known_version`] already read, without asking.
    pub fn seen_version(&self) -> Option<(u32, u32, u32)> {
        *self.version_seen.lock().unwrap()
    }

    pub async fn known_version(&self) -> Option<(u32, u32, u32)> {
        if let Some(v) = *self.version_seen.lock().unwrap() {
            return Some(v);
        }
        let v = self.version().await.ok().flatten()?;
        *self.version_seen.lock().unwrap() = Some(v);
        Some(v)
    }

    /// `None` writes a host-wide rule — every sandbox, present and future.
    pub async fn policy(&self, decision: &str, sandbox: Option<&SandboxName>, resources: &str) -> Result<()> {
        self.policy_http(decision, sandbox, resources, &HttpMatch::default()).await
    }

    /// A rule narrowed to some HTTP requests (`--method`, `--path`, `--query`).
    pub async fn policy_http(&self, decision: &str, sandbox: Option<&SandboxName>, resources: &str, http: &HttpMatch) -> Result<()> {
        self.checked(Invocation::new(policy_rule_args(decision, sandbox, resources, http))).await.map(drop)
    }

    /// Remove one rule by **rule** id: tried in the sandbox's policy first,
    /// then the global one (the panel lists both). A rule id is a UUID, so the
    /// second attempt cannot hit a different rule.
    pub async fn policy_rm(&self, rule: &str, sandbox: Option<&SandboxName>) -> Result<()> {
        let first = self.checked(Invocation::new(policy_rm_args(rule, sandbox))).await;
        match (first, sandbox) {
            (Ok(_), _) => Ok(()),
            (Err(scoped), Some(n)) => self
                .checked(Invocation::new(policy_rm_args(rule, None)))
                .await
                .map(drop)
                .map_err(|global| anyhow!("{scoped:#}\n\nnor in the global policy (tried after sandbox '{n}'s): {global:#}")),
            (Err(e), None) => Err(e),
        }
    }

    /// `policy ls`/`log` for a sandbox (positional), retried unscoped so the
    /// panel degrades to host-wide rules — flagged as such — not to an error.
    async fn policy_view(&self, scoped: Vec<String>, unscoped: Vec<String>, sandbox: &SandboxName) -> PolicyView {
        match self.capture(scoped).await {
            Ok(raw) => PolicyView::build(&raw, true, sandbox),
            Err(scoped_err) => match self.capture(unscoped).await {
                Ok(raw) => PolicyView::build(&raw, false, sandbox),
                Err(_) => PolicyView::failed(format!("{scoped_err:#}")),
            },
        }
    }

    pub async fn policy_ls(&self, sandbox: &SandboxName, wide: bool) -> PolicyView {
        let mut scoped = s(&["policy", "ls", sandbox.as_str()]);
        let mut unscoped = s(&["policy", "ls"]);
        if wide {
            scoped.push("--wide".into());
            unscoped.push("--wide".into());
        }
        self.policy_view(scoped, unscoped, sandbox).await
    }

    /// What the sandbox reached and was refused, from the JSON document;
    /// `None` beside a table view when sbx gave one instead.
    pub async fn policy_log(&self, sandbox: &SandboxName) -> (PolicyView, Option<EgressLog>) {
        if let Ok(raw) = self.capture(s(&["policy", "log", sandbox.as_str(), "--format", "json"])).await {
            if let Some(log) = EgressLog::parse(&raw) {
                return (log.view(), Some(log));
            }
        }
        (self.policy_view(s(&["policy", "log", sandbox.as_str()]), s(&["policy", "log"]), sandbox).await, None)
    }

    /// Which rule lets the sandbox (or, with `None`, every sandbox) reach
    /// `target` (`host` or `host:port`, checked before it reaches argv):
    /// `sbx policy check network [--sandbox N] TARGET`, the shape of `policy
    /// allow network`, on 0.54 only.
    pub async fn policy_check(&self, sandbox: Option<&SandboxName>, target: &str) -> Result<PolicyCheck> {
        let (host, port) = match target.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok_and(|p| p != 0) => (h, Some(p)),
            _ => (target, None),
        };
        let host = sbxw_core::policy::clean_host(host).map_err(|e| anyhow!("not a target: {e}"))?;
        if !self.known_version().await.is_some_and(|v| v >= POLICY_CHECK_SINCE) {
            bail!("`sbx policy check` needs sbx 0.54 or newer");
        }
        let mut a = s(&["policy", "check", "network"]);
        if let Some(n) = sandbox {
            a.extend(["--sandbox".into(), n.to_string()]);
        }
        a.push(port.map_or(host.clone(), |p| format!("{host}:{p}")));
        Ok(parse_policy_check(&self.capture(a).await?))
    }

    /// `sbx policy refresh`: re-read policy now, e.g. after an AI
    /// Governance change, instead of at the next poll. Connections stay open.
    pub async fn policy_refresh(&self) -> Result<()> {
        self.checked(Invocation::new(s(&["policy", "refresh"]))).await.map(drop)
    }

    /// The MCP servers registered on this host.
    pub async fn mcp_ls(&self) -> Result<Vec<McpServer>> {
        let raw = self.capture(s(&["mcp", "ls", "--format", "json"])).await?;
        parse_mcp_ls(&raw).ok_or_else(|| anyhow!("`sbx mcp ls --format json` gave no JSON array:\n{}", raw.trim()))
    }

    /// Register an MCP server on the host. The spec is checked here, so a
    /// bad one never reaches sbx. A pre-registered OAuth client's secret is
    /// stored before (`mcp:<name>:client_secret`, sbx reads it at the add).
    /// sbx asking for a client id gets a line saying what to do, ahead of
    /// sbx's own words.
    pub async fn mcp_add(&self, spec: &McpSpec) -> Result<()> {
        let args = spec.add_args().map_err(|e| anyhow!(e))?;
        self.checked(Invocation::new(args)).await.map(drop).map_err(|e| match sbxw_core::mcp::add_error_hint(spec, &format!("{e:#}")) {
            Some(hint) => e.context(hint),
            None => e,
        })
    }

    /// Forget a registered MCP server and its OAuth token. Removals ask for
    /// confirmation since 0.45, so a refusal for want of one is retried with
    /// `--force`, as `secret_set` does.
    pub async fn mcp_rm(&self, server: &str) -> Result<()> {
        let Err(first) = self.checked(Invocation::new(s(&["mcp", "rm", server]))).await else {
            return Ok(());
        };
        if !wants_confirmation(&sbx_said(&first)) {
            return Err(first);
        }
        self.checked(Invocation::new(s(&["mcp", "rm", server, "--force"]))).await.map(drop)
    }

    /// `sbx mcp inspect`, as text: header templates and whether their secrets
    /// are set, never their values.
    pub async fn mcp_inspect(&self, server: &str) -> Result<String> {
        self.capture(s(&["mcp", "inspect", server])).await
    }

    /// Sign in to a server that wants OAuth. The token is the host's, so every
    /// sandbox that loads the server gets it. sbx opens the host's browser and
    /// returns once the sign-in is done.
    pub async fn mcp_auth(&self, server: &str) -> Result<String> {
        self.capture(s(&["mcp", "auth", server])).await
    }

    /// Attach a registered MCP server to one running sandbox; its agent sees
    /// the tools through `tools/list_changed`, without a restart.
    pub async fn mcp_load(&self, server: &str, sandbox: &SandboxName) -> Result<()> {
        self.checked(Invocation::new(s(&["mcp", "load", server, "--sandbox", sandbox.as_str()]))).await.map(drop)
    }

    /// Detach a loaded MCP server from one sandbox without restarting its agent.
    pub async fn mcp_unload(&self, server: &str, sandbox: &SandboxName) -> Result<()> {
        self.checked(Invocation::new(s(&["mcp", "unload", server, "--sandbox", sandbox.as_str()]))).await.map(drop)
    }

    /// The raw output of `sbx volume ls -q --sandbox NAME`: stdout only, so
    /// a sentence on stderr is never read as names
    /// ([`sbxw_core::volumes::parse_names`] reads it).
    pub async fn volume_ls(&self, sandbox: &SandboxName) -> Result<String> {
        Ok(self.checked(Invocation::new(volume_ls_args(sandbox))).await?.stdout_str())
    }

    /// Remove volumes for good ([`volume_rm_args`]). Each name is one
    /// argument and never a flag; the caller checked that sbx lists them and
    /// that their sandbox is gone.
    pub async fn volume_rm(&self, names: &[String]) -> Result<()> {
        if names.is_empty() {
            bail!("no volume named");
        }
        for n in names {
            sbxw_core::volumes::check_name(n).map_err(|e| anyhow!("{e}"))?;
        }
        self.checked(Invocation::new(volume_rm_args(names))).await.map(drop)
    }

    /// Snapshot a sandbox with no terminal to answer a prompt: a save refused
    /// for want of one (sbx asking to stop the sandbox first) is retried
    /// after stopping it. True when it was stopped.
    pub async fn template_save(&self, name: &SandboxName, tag: &str) -> Result<bool> {
        let args = template_save_args(name, tag);
        let Err(first) = self.checked(Invocation::new(args.clone())).await else {
            return Ok(false);
        };
        let said = sbx_said(&first).to_lowercase();
        if !(wants_confirmation(&said) || said.contains("stop") || said.contains("running")) {
            return Err(first);
        }
        self.stop(name).await?;
        self.checked(Invocation::new(args))
            .await
            .map(|_| true)
            .map_err(|e| anyhow!("{e:#}\n(retried after stopping '{name}'; first attempt: {first:#})"))
    }

    /// The saved templates. `--format json` first; an sbx that refuses the
    /// flag is asked for its table.
    pub async fn template_ls(&self) -> Result<Vec<TemplateInfo>> {
        let raw = match self.capture(s(&["template", "ls", "--format", "json"])).await {
            Ok(raw) => raw,
            Err(_) => self.capture(s(&["template", "ls"])).await?,
        };
        Ok(parse_template_ls(&raw))
    }

    /// Remove a template; a refusal for want of a confirmation is retried
    /// with `--force`, as every sbx removal asks since 0.45.
    pub async fn template_rm(&self, tag: &str) -> Result<()> {
        let Err(first) = self.checked(Invocation::new(s(&["template", "rm", tag]))).await else {
            return Ok(());
        };
        if !wants_confirmation(&sbx_said(&first)) {
            return Err(first);
        }
        self.checked(Invocation::new(s(&["template", "rm", tag, "--force"]))).await.map(drop)
    }

    /// `sbx diagnose --format json`, unparsed: its shape is sbx's to change.
    pub async fn diagnose(&self) -> Result<String> {
        self.capture(s(&["diagnose", "--format", "json"])).await
    }

    /// A secret by stdin, never argv. Replacing one may ask to confirm, which
    /// with no terminal is a refusal: retried with `--force`, since the
    /// caller asked to store this value.
    pub async fn secret_set(&self, service: &str, value: &str, sandbox: Option<&SandboxName>) -> Result<()> {
        let inv = |args: Vec<String>| Invocation {
            args,
            stdin: Some(value.as_bytes().to_vec()),
            on_line: None,
        };
        let Err(first) = self.checked(inv(secret_args(service, sandbox))).await else {
            return Ok(());
        };
        if !wants_confirmation(&sbx_said(&first)) {
            return Err(first);
        }
        let mut forced = secret_args(service, sandbox);
        forced.push("--force".into());
        self.checked(inv(forced))
            .await
            .map(drop)
            .map_err(|e| anyhow!("{e:#}\n(retried with --force after: {first:#})"))
    }

    /// A global secret sbx resolves itself by running `command` on the host
    /// (`secret set SERVICE --command`, refreshed by sbx). sbx runs it once
    /// to check it; a stored secret it would ask to replace is replaced.
    pub async fn secret_set_command(&self, service: &str, command: &str) -> Result<()> {
        let args = s(&["secret", "set", service, "--command", command]);
        let Err(first) = self.checked(Invocation::new(args.clone())).await else {
            return Ok(());
        };
        if !wants_confirmation(&sbx_said(&first)) {
            return Err(first);
        }
        let mut forced = args;
        forced.push("--force".into());
        self.checked(Invocation::new(forced))
            .await
            .map(drop)
            .map_err(|e| anyhow!("{e:#}\n(retried with --force after: {first:#})"))
    }

    /// One sbx setting's value as `sbx settings get` prints it (`true`, a
    /// JSON list…), trimmed.
    pub async fn setting_get(&self, key: &str) -> Result<String> {
        Ok(self.capture(s(&["settings", "get", key])).await?.trim().to_string())
    }

    /// A boolean setting. `Ok(None)` only when this sbx is older than
    /// `since` (the release that added the key) and so refuses it, or when it
    /// prints something that is not a boolean. Any other failure is an
    /// error: callers decide lasting things on `None` ("an older sbx"), and
    /// a daemon that did not answer once must not be read as one.
    pub async fn setting_bool(&self, key: &str, since: (u32, u32, u32)) -> Result<Option<bool>> {
        let args = s(&["settings", "get", key]);
        let out = self.run(Invocation::new(args.clone())).await?;
        if out.success() {
            return Ok(match out.stdout_str().trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            });
        }
        match self.version().await? {
            Some(v) if v < since => Ok(None),
            _ => Err(command_error(&args, &out)),
        }
    }

    /// `sbx df` (0.53): what local images, containers and managed volumes
    /// take, and an estimate of what is reclaimable. The table as sbx prints
    /// it: the JSON's shape is not documented.
    pub async fn df(&self, verbose: bool) -> Result<String> {
        let mut a = s(&["df"]);
        if verbose {
            a.push("--verbose".into());
        }
        self.capture(a).await
    }

    /// Whether a *global* secret for `service` is stored (`sbx secret ls`,
    /// which never prints values). See [`has_global_secret`].
    pub async fn secret_has(&self, service: &str) -> Result<bool> {
        Ok(self.secrets().await?.has_global(service).unwrap_or(false))
    }

    /// What sbx waits for a person to decide, every sandbox's.
    pub async fn approvals(&self) -> Result<Vec<sbxw_core::approvals::Approval>> {
        let raw = self.capture(s(&["policy", "approval", "ls", "--format", "json"])).await?;
        sbxw_core::approvals::parse(&raw).ok_or_else(|| anyhow!("`sbx policy approval ls --format json` printed something other than JSON"))
    }

    /// Answer one with an option it offers (the caller checks it does).
    pub async fn approval_respond(&self, id: &str, option: &str) -> Result<()> {
        if id.starts_with('-') || option.starts_with('-') {
            bail!("not an approval or an option: {id} {option}");
        }
        self.checked(Invocation::new(s(&["policy", "approval", "respond", id, "--option", option]))).await.map(drop)
    }

    /// Every stored secret, without its value: `secret ls --format json`
    /// (0.54), or the table from an sbx that does not take the flag.
    pub async fn secrets(&self) -> Result<SecretList> {
        match self.capture(s(&["secret", "ls", "--format", "json"])).await {
            Ok(raw) => match parse_secret_json(&raw) {
                Some(list) => Ok(list),
                // Not the object 0.54 prints: read the table instead.
                None => Ok(parse_secret_ls(&self.capture(s(&["secret", "ls"])).await?)),
            },
            Err(e) if is_usage_error(&format!("{e:#}")) => Ok(parse_secret_ls(&self.capture(s(&["secret", "ls"])).await?)),
            Err(e) => Err(e),
        }
    }

    /// A global custom secret (`secret set-custom`, 0.51): the sandbox sees a
    /// placeholder in `env`, and the proxy puts the value in requests to `hosts`,
    /// which must be given (0.51 substitutes nothing without one). The value
    /// travels on stdin. `headers` ([`header_names`]) each become `--header`:
    /// the only headers sbx then puts the value in; none leaves sbx's defaults
    /// ([`CUSTOM_SECRET_DEFAULT_HEADERS`]). The caller checks the sbx takes
    /// the flag ([`CUSTOM_SECRET_HEADER_SINCE`]).
    pub async fn secret_set_custom(&self, hosts: &[String], env: &str, value: &str, headers: &[String]) -> Result<()> {
        if hosts.is_empty() {
            bail!("a custom secret needs at least one destination host");
        }
        let headers = header_names(headers).map_err(|e| anyhow!(e))?;
        let mut args = s(&["secret", "set-custom"]);
        for h in hosts {
            args.extend(["--host".into(), h.clone()]);
        }
        args.extend(["--env".into(), env.into()]);
        for h in headers {
            args.extend(["--header".into(), h]);
        }
        args.push("--value-stdin".into());
        self.checked(Invocation { args, stdin: Some(value.as_bytes().to_vec()), on_line: None }).await.map(drop)
    }

    /// Name the headers of a stored global custom secret: `secret set-custom
    /// --placeholder P --header NAME…` and nothing else, so its hosts, variable
    /// and value stay (sbx's help). Whether the names replace the stored ones
    /// or are added is not known. Returns what sbx printed, fit to show
    /// (bounded, no part of its table), empty when it printed nothing.
    pub async fn secret_set_custom_headers(&self, placeholder: &str, headers: &[String]) -> Result<String> {
        if placeholder.is_empty() || placeholder.starts_with('-') {
            bail!("not a placeholder: {placeholder:?}");
        }
        let headers = header_names(headers).map_err(|e| anyhow!(e))?;
        if headers.is_empty() {
            bail!("name at least one header");
        }
        let mut args = s(&["secret", "set-custom", "--placeholder", placeholder]);
        for h in headers {
            args.extend(["--header".into(), h]);
        }
        let out = self.checked(Invocation::new(args)).await?;
        let printed = if out.stdout.is_empty() { String::from_utf8_lossy(&out.stderr).into_owned() } else { out.stdout_str() };
        Ok(sbx_text(&without_secret_table(&printed), 300))
    }

    /// Whether sbx puts credentials in plain-HTTP requests
    /// ([`PLAINTEXT_HTTP_SETTING`]). Not supported, with the sentence, when
    /// the read fails on an sbx older than [`PLAINTEXT_HTTP_SINCE`] or sbx's
    /// words refuse the key; any other failure is an error, never "an older
    /// sbx".
    pub async fn plaintext_http(&self) -> Result<PlaintextHttp> {
        let args = s(&["settings", "get", PLAINTEXT_HTTP_SETTING]);
        let out = self.run(Invocation::new(args.clone())).await?;
        if out.success() {
            let printed = out.stdout_str();
            let value = ["none", "localhost", "all"].into_iter().find(|v| *v == printed.trim());
            return Ok(PlaintextHttp { supported: true, why: None, value, raw: sbx_text(&printed, 120) });
        }
        let unsupported = |why: String| Ok(PlaintextHttp { supported: false, why: Some(why), value: None, raw: String::new() });
        let (a, b, _) = PLAINTEXT_HTTP_SINCE;
        if let Some((x, y, z)) = self.version().await.ok().flatten().filter(|v| *v < PLAINTEXT_HTTP_SINCE) {
            return unsupported(format!("sending credentials over plain HTTP is an sbx setting since {a}.{b}: this one is {x}.{y}.{z}"));
        }
        // sbx's own words, without the exit status [`sbx_said`] puts first.
        let printed = if out.stderr.is_empty() { out.stdout_str() } else { String::from_utf8_lossy(&out.stderr).into_owned() };
        let said = printed.to_lowercase();
        if ["unknown", "not found", "no such", "invalid", "unsupported"].iter().any(|w| said.contains(w)) {
            return unsupported(format!("this sbx does not know the setting {PLAINTEXT_HTTP_SETTING}. sbx: {}", sbx_text(&printed, 300)));
        }
        Err(command_error(&args, &out))
    }

    /// Set [`PLAINTEXT_HTTP_SETTING`] to `none` or `localhost`, the only two
    /// values sbxw sets: `all` and anything else is refused before sbx runs.
    /// Only the person's own route calls this; sbxw never does by itself.
    pub async fn plaintext_http_set(&self, value: &str) -> Result<()> {
        if !matches!(value, "none" | "localhost") {
            bail!("sbxw sets this to none or localhost only");
        }
        self.checked(Invocation::new(s(&["settings", "set", PLAINTEXT_HTTP_SETTING, value]))).await.map(drop)
    }

    /// Forget the global secret for `service`.
    pub async fn secret_rm(&self, service: &str) -> Result<()> {
        self.checked(Invocation::new(s(&["secret", "rm", service, "--force"]))).await.map(drop)
    }

    /// Forget a global custom secret: sbx 0.54 removes one only by its
    /// placeholder (`secret rm --placeholder`), never by a name.
    pub async fn secret_rm_custom(&self, placeholder: &str) -> Result<()> {
        if placeholder.is_empty() || placeholder.starts_with('-') {
            bail!("not a placeholder: {placeholder:?}");
        }
        self.checked(Invocation::new(s(&["secret", "rm", "--placeholder", placeholder, "--force"]))).await.map(drop)
    }

    /// `sbx kit add` as a pane runs it, where a person can answer its prompt.
    pub fn kit_add_args(name: &SandboxName, kit: &str) -> Vec<String> {
        s(&["kit", "add", name.as_str(), kit])
    }

    /// A failure is an [`SbxFailure`]: sbx's words and the hosts it denied.
    pub async fn kit_add(&self, name: &SandboxName, kit: &str) -> Result<()> {
        let args = Self::kit_add_args(name, kit);
        let out = self.run(Invocation::new(args.clone())).await?;
        if !out.success() {
            return Err(SbxFailure::new(&args, &out).into());
        }
        Ok(())
    }

    /// The hosts the sandbox was refused since `since` (RFC 3339, as sbx
    /// writes `last_seen`), from `policy log --format json`: what a kit's
    /// install hit when sbx's own message names none (before 0.54). Empty
    /// when the log cannot be read.
    pub async fn blocked_since(&self, name: &SandboxName, since: &str) -> Vec<sbxw_core::policy::BlockedHost> {
        let (_, log) = self.policy_log(name).await;
        let Some(mut log) = log else { return Vec::new() };
        log.blocked.retain(|e| e.last_seen.as_str() >= since);
        log.blocked_hosts()
    }

    /// `sbx inspect --format json`, as far as sbxw reads it: an error when
    /// it fails or prints something else.
    pub async fn inspect(&self, name: &SandboxName) -> Result<sbxw_core::kits::Inspected> {
        let raw = self.capture(s(&["inspect", name.as_str(), "--format", "json"])).await?;
        sbxw_core::kits::parse_inspect(&raw).ok_or_else(|| anyhow!("`sbx inspect {name} --format json` printed something other than JSON"))
    }

    /// The kits a sandbox was composed from (paths and references); empty
    /// when sbx does not say.
    pub async fn inspect_kits(&self, name: &SandboxName) -> Result<Vec<String>> {
        Ok(self.inspect(name).await.map(|i| i.kits).unwrap_or_default())
    }

    /// Run `args` in the sandbox; the raw output whatever the status.
    pub async fn exec(&self, name: &SandboxName, args: &[&str], stdin: Option<Vec<u8>>) -> Result<Output> {
        let mut a = vec!["exec".to_string()];
        if stdin.is_some() {
            // -i without -t: a PTY would translate newlines and corrupt data.
            a.push("-i".into());
        }
        a.extend([name.to_string(), "--".into()]);
        a.extend(args.iter().map(|x| x.to_string()));
        let out = self.run(Invocation { args: a.clone(), stdin, on_line: None }).await?;
        if out.code == Some(EXEC_NOT_RUN) {
            // sbx itself refused: the command never ran, so its "failure"
            // must not be read as the command's answer.
            return Err(command_error(&a, &out).context(format!("sbx could not run the command in '{name}'")));
        }
        Ok(out)
    }

    /// Start a stopped sandbox without attaching anything: `sbx exec` starts
    /// one before running its command, and `true` does nothing else. A
    /// running sandbox costs one round trip.
    pub async fn start(&self, name: &SandboxName) -> Result<()> {
        let out = self.exec(name, &["true"], None).await?;
        if !out.success() {
            return Err(command_error(&s(&["exec", name.as_str(), "--", "true"]), &out));
        }
        Ok(())
    }

    /// Write `data` to `dest` in the sandbox; the path is `$1`, never script.
    pub async fn write_file(&self, name: &SandboxName, dest: &str, data: &[u8], private: bool) -> Result<()> {
        let script = if private {
            r#"umask 077 && mkdir -p "$(dirname "$1")" && cat > "$1" && chmod 600 "$1""#
        } else {
            r#"mkdir -p "$(dirname "$1")" && cat > "$1""#
        };
        let out = self.exec(name, &["sh", "-c", script, "sh", dest], Some(data.to_vec())).await?;
        if !out.success() {
            bail!("`sbx exec` write to {dest} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    pub async fn file_exists(&self, name: &SandboxName, path: &str) -> bool {
        self.exec(name, &["test", "-f", path], None).await.is_ok_and(|o| o.success())
    }

    /// Fetch a URL *from inside* the sandbox: its proxy authenticates the
    /// request with the account's own credentials at full scope.
    pub async fn curl(&self, name: &SandboxName, url: &str) -> Result<String> {
        let out = self.exec(name, &["curl", "-s", "--max-time", "10", url], None).await?;
        if !out.success() {
            bail!("curl in '{name}' failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(out.stdout_str())
    }

    /// `curl` with request headers, for an API behind the sandbox proxy.
    /// Only a short list of header names passes, each value printable ASCII
    /// with no line break, and `x-api-key` only as the proxy's sentinel: the
    /// proxy adds the real credential, never this command line. An error
    /// carries the exit code, never the body or stderr.
    pub async fn curl_with_headers(&self, name: &SandboxName, url: &str, headers: &[(&str, &str)]) -> Result<String> {
        let mut args: Vec<String> = ["curl", "-s", "--max-time", "10"].map(String::from).to_vec();
        for (k, v) in headers {
            check_header(k, v)?;
            args.extend(["-H".to_string(), format!("{k}: {v}")]);
        }
        args.push(url.to_string());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.exec(name, &refs, None).await?;
        if !out.success() {
            bail!("curl in '{name}' failed (exit {})", out.code.map_or("?".to_string(), |c| c.to_string()));
        }
        Ok(out.stdout_str())
    }

    /// Run a tooling batch in one `sbx exec`.
    pub async fn tooling(&self, name: &SandboxName, batch: &Tooling) -> Result<ToolingOutcome> {
        let out = self.exec(name, &["node", "-"], Some(batch.script().into_bytes())).await?;
        match batch.parse_report(&out.stdout_str()) {
            Some(outcome) if out.success() => Ok(outcome),
            _ => Err(command_error(&s(&["exec", name.as_str(), "--", "node", "-"]), &out)),
        }
    }

    async fn thread_script(&self, args: Vec<String>) -> Result<std::collections::HashMap<String, String>> {
        let out = self.run(Invocation::new(args.clone())).await?;
        let fields = scripts::script_fields(&out.stdout_str()).map_err(|e| anyhow!(e))?;
        if !out.success() {
            return Err(command_error(&args, &out));
        }
        Ok(fields)
    }

    /// Make a thread's worktree (a shared plan's, with `team`) before its
    /// session starts; where it is.
    pub async fn thread_prepare(&self, name: &SandboxName, dir: &str, thread: &ThreadName, team: Option<&scripts::Team>) -> Result<String> {
        let f = self.thread_script(scripts::thread_prepare_args(name, dir, thread, team)).await?;
        Ok(f.get("worktree").cloned().unwrap_or_default())
    }

    pub async fn thread_status(&self, name: &SandboxName, dir: &str, thread: &ThreadName) -> Result<ThreadStatus> {
        let f = self.thread_script(scripts::thread_end_args(name, dir, thread, "status", false, false)).await?;
        Ok(ThreadStatus::from_fields(&f))
    }

    pub async fn thread_close(&self, name: &SandboxName, dir: &str, thread: &ThreadName, discard: bool, delete_branch: bool) -> Result<()> {
        self.thread_script(scripts::thread_end_args(name, dir, thread, "close", discard, delete_branch)).await.map(drop)
    }

    /// Merge a thread's branch into its repo's checked-out branch: the
    /// commit, and what was left alone in the checkout.
    pub async fn thread_merge(&self, name: &SandboxName, dir: &str, thread: &ThreadName) -> Result<scripts::MergeOutcome> {
        let f = self.thread_script(scripts::thread_merge_args(name, dir, thread)).await?;
        Ok(scripts::MergeOutcome::from_fields(&f))
    }

    /// [`Self::thread_merge`] pinned to the commit ids approved (the phone's
    /// merge): the branch must still point at `tip` and the main checkout at
    /// `base`, else `changed: ...` and nothing is merged.
    pub async fn thread_merge_pinned(&self, name: &SandboxName, dir: &str, thread: &ThreadName, tip: &str, base: &str) -> Result<scripts::MergeOutcome> {
        let f = self.thread_script(scripts::thread_merge_pinned_args(name, dir, thread, tip, base)).await?;
        Ok(scripts::MergeOutcome::from_fields(&f))
    }

    /// Build plan `plan`'s CI branch from `threads`, in order
    /// ([`scripts::CI_BUILD_SCRIPT`]). A conflict comes back as data, not
    /// as an error; an `Err` is a run that did not happen.
    pub async fn ci_build(&self, name: &SandboxName, dir: &str, plan: &str, threads: &[ThreadName]) -> Result<scripts::CiBuild> {
        let args = scripts::ci_build_args(name, dir, plan, threads);
        let out = self.run(Invocation::new(args.clone())).await?;
        let text = out.stdout_str();
        if !out.success() && !text.lines().any(|l| l.starts_with("conflict=") || l.starts_with("error=")) {
            return Err(command_error(&args, &out));
        }
        Ok(scripts::CiBuild::parse(&text))
    }

    /// Fast-forward the main checkout to a tested CI tip
    /// ([`scripts::CI_FF_SCRIPT`]). `Ok(Err(now))`: main is no longer at
    /// `base` (now at `now`), nothing changed.
    pub async fn ci_fast_forward(&self, name: &SandboxName, dir: &str, tip: &str, base: &str, base_branch: &str) -> Result<std::result::Result<scripts::MergeOutcome, String>> {
        let args = scripts::ci_ff_args(name, dir, tip, base, base_branch);
        let out = self.run(Invocation::new(args.clone())).await?;
        let text = out.stdout_str();
        if let Some(now) = text.lines().find_map(|l| l.strip_prefix("moved=")) {
            return Ok(Err(now.trim().to_string()));
        }
        let fields = scripts::script_fields(&text).map_err(|e| anyhow!(e))?;
        if !out.success() {
            return Err(command_error(&args, &out));
        }
        Ok(Ok(scripts::MergeOutcome::from_fields(&fields)))
    }

    /// Remove a plan's CI worktree and branch ([`scripts::CI_REMOVE_SCRIPT`]).
    pub async fn ci_remove(&self, name: &SandboxName, dir: &str, plan: &str) -> Result<()> {
        self.thread_script(scripts::ci_remove_args(name, dir, plan)).await.map(drop)
    }

    /// `sbx setup ssh`: writes (again) the managed `Host *.sbx` block. Safe
    /// to re-run; sbx 0.54 asks for it once after the upgrade (see
    /// [`ssh_refresh_due`]).
    pub async fn setup_ssh(&self) -> Result<()> {
        self.checked(Invocation::new(s(&["setup", "ssh"]))).await.map(drop)
    }
}

/// Run `sbx args…` on this process's own terminal — for the commands that are
/// a terminal session (`sbxw bash`, `--no-web`, `sbx env create`'s question).
pub fn interactive(args: &[String]) -> Result<()> {
    let status = std::process::Command::new("sbx")
        .args(args)
        .status()
        .map_err(|e| anyhow!("failed to spawn `sbx` — is it on your PATH? ({e})"))?;
    if !status.success() {
        bail!("`sbx {}` exited with {status}", display_command(args));
    }
    Ok(())
}

/// Header names `curl_with_headers` accepts, and what each may carry.
fn check_header(k: &str, v: &str) -> Result<()> {
    let printable = |s: &str| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| (0x20..0x7f).contains(&b));
    if !printable(v) {
        bail!("header {k}: value refused");
    }
    match k {
        "anthropic-version" | "anthropic-beta" => Ok(()),
        "x-api-key" if v == "proxy-managed" => Ok(()),
        "x-api-key" => bail!("header x-api-key: only the proxy's sentinel may be sent"),
        _ => bail!("header {k}: not allowed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runner::Fake;

    /// The cases of a merged test (desktop/docs/testing.md, "Writing one"),
    /// each on its own task so a failing case does not hide the next; the
    /// test fails once, naming every case that failed with its message.
    async fn cases(cases: Vec<(&str, std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'static>>)>) {
        let n = cases.len();
        let mut bad = vec![];
        for (name, case) in cases {
            if let Err(e) = tokio::spawn(case).await {
                let p = e.try_into_panic().ok();
                let msg = p.as_ref().and_then(|p| p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())));
                bad.push(format!("{name}: {}", msg.unwrap_or_default()));
            }
        }
        assert!(bad.is_empty(), "{} of {n} cases failed:\n{}", bad.len(), bad.join("\n"));
    }

    /// [`cases`] for cases with no `.await`.
    fn cases_sync(cases: &[(&str, &dyn Fn())]) {
        let mut bad = vec![];
        for (name, case) in cases {
            if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)) {
                let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                bad.push(format!("{name}: {}", msg.unwrap_or_default()));
            }
        }
        assert!(bad.is_empty(), "{} of {} cases failed:\n{}", bad.len(), cases.len(), bad.join("\n"));
    }

    fn sb(n: &str) -> SandboxName {
        SandboxName::parse(n).unwrap()
    }

    #[test]
    fn crossing_0_50_is_announced_once_and_only_then() {
        assert_eq!(upgrade_notes("0.50.1", "0.51.0").len(), 3, "kits, templates, clipboard");
        assert!(upgrade_notes("0.51.0", "0.51.2").is_empty());
        assert_eq!(upgrade_notes("0.51.2", "0.53.0").len(), 3, "policy case, secret commands, Remote Control");
        assert_eq!(upgrade_notes("0.50.1", "0.53.0").len(), 6, "0.52 was skipped: both crossings at once");
        assert!(upgrade_notes("0.53.0", "0.53.1").is_empty());
        assert_eq!(upgrade_notes("0.53.1", "0.54.0").len(), 3, "kit permissions, saved mounts, post-quantum TLS");
        assert!(upgrade_notes("0.54.0", "0.54.1").is_empty());
        assert!(upgrade_notes("", "0.50.0").is_empty(), "a first install has nothing to upgrade from");
        assert_eq!(upgrade_notes("0.54.0", "0.55.2").len(), 4, "daemon build, custom secrets, settings, mounts and ports");
        assert!(upgrade_notes("0.55.0", "0.55.2").is_empty());
        // 0.56 and 0.57 (from Docker's release notes; sbx was not run).
        let said = |notes: &[&str], words: &[&str]| words.iter().all(|w| notes.iter().any(|n| n.contains(w)));
        let v56 = upgrade_notes("0.55.2", "0.56.0");
        assert_eq!(v56.len(), 3, "kit add, volumes, custom secret headers");
        assert!(v56[0].contains("deprecates `sbx kit add`") && v56[0].contains("sbxw.toml"), "{v56:?}");
        assert!(said(&v56, &["`sbx volume ls`", "`sbx volume rm`", "survive `sbx rm`", "403", "`sbx secret set-custom --header`"]), "{v56:?}");
        let v57 = upgrade_notes("0.56.0", "0.57.0");
        assert_eq!(v57.len(), 3, "telemetry opt-out, credentials mounts, v1 and v2 kits");
        assert!(v57[0].contains("`sbx settings set telemetry.disabled true`") && v57[0].contains("`sbx daemon restart`"), "the opt-out comes first: {v57:?}");
        assert!(v57[0].contains("sbx commands can fail") && v57[0].contains("0.55.0 and 0.55.1"), "{v57:?}");
        assert!(said(&v57, &["~/.config/sbx", "read-only", "v1 and v2"]), "{v57:?}");
        assert_eq!(upgrade_notes("0.55.2", "0.57.0"), [v56.clone(), v57.clone()].concat(), "0.56 was skipped: both blocks, in order");
        assert!(upgrade_notes("0.56.0", "0.56.3").is_empty() && upgrade_notes("0.57.0", "0.57.1").is_empty() && upgrade_notes("0.57.0", "0.56.0").is_empty());
        // An old sbx gets every block, oldest first.
        let all = upgrade_notes("0.50.1", "0.57.0");
        let blocks = [("0.50.1", "0.51.0"), ("0.51.0", "0.53.0"), ("0.53.0", "0.54.0"), ("0.54.0", "0.55.2"), ("0.55.2", "0.56.0"), ("0.56.0", "0.57.0")];
        assert_eq!(all, blocks.iter().flat_map(|(a, b)| upgrade_notes(a, b)).collect::<Vec<_>>());
        assert_eq!(all.len(), 19);
        for n in upgrade_notes("0.55.2", "0.57.0") {
            assert!(!n.contains('\u{2014}') && !n.to_lowercase().contains("cloud"), "{n}");
        }
    }

    /// 0.55.0 and 0.55.1 can remove sandboxes when their daemon restarts:
    /// said at every read, and before any note that advises a restart.
    #[test]
    fn sbx_0_55_0_and_0_55_1_are_warned_about_before_any_restart_advice() {
        for bad in ["0.55.0", "sbx version v0.55.1 (build 7f3c2a1)"] {
            assert!(version_warning(bad).is_some_and(|w| w.contains("0.55.2")), "{bad}");
        }
        for fine in ["0.54.3", "0.55.2", "0.56.0", "nothing"] {
            assert_eq!(version_warning(fine), None, "{fine}");
        }
        let notes = upgrade_notes("0.53.0", "0.55.1");
        assert!(notes[0].contains("can remove existing sandboxes"), "the warning comes first: {notes:?}");
        let advice: Vec<&&str> = notes[1..].iter().filter(|n| n.contains("then `sbx daemon restart`") || n.contains("run `sbx daemon restart`")).collect();
        assert!(!advice.is_empty() && advice.iter().all(|n| n.contains("0.55.2")), "every later restart advice names 0.55.2: {notes:?}");
        assert_eq!(upgrade_notes("0.55.0", "0.55.1"), [version_warning("0.55.1").unwrap()], "still said within 0.55");
    }

    #[test]
    fn the_ssh_configuration_is_refreshed_once_on_0_54() {
        assert!(ssh_refresh_due(None, "0.54.0"), "never refreshed by sbxw");
        assert!(ssh_refresh_due(Some("0.53.1"), "0.54.0"));
        assert!(!ssh_refresh_due(Some("0.54.0"), "0.54.2"), "done once");
        assert!(!ssh_refresh_due(None, "0.53.1"), "an older sbx writes the same thing again");
        assert!(!ssh_refresh_due(None, "dev build"));
        assert!(ssh_refresh_due(Some("garbage"), "0.55.0"));
    }

    /// What sbx prints, read: its version however framed, `ls` as a bare
    /// JSON array, `template ls` as JSON or by its headers, `rm`'s results with
    /// their failures.
    #[test]
    fn sbx_s_listings_and_version_are_read_however_it_frames_them() {
        cases_sync(&[
            ("version_is_found_however_sbx_frames_it", &|| {
                assert_eq!(parse_version("sbx version 0.47.1"), Some((0, 47, 1)));
                assert_eq!(parse_version("Version: v0.50"), Some((0, 50, 0)));
                assert_eq!(parse_version("built 2026-01-02 sha256 abc, 1.2.3-rc1"), Some((1, 2, 3)));
                assert_eq!(parse_version("nothing"), None);
                // sbx 0.55 adds a build ID (shape unverified): never read as the version.
                assert_eq!(parse_version("Build ID: 1.4.2-7f3c2a1\nVersion: v0.55.2"), Some((0, 55, 2)));
                assert_eq!(parse_version("sbx version 0.55.2, build 2026.11.30.4"), Some((0, 55, 2)));
                assert_eq!(parse_version("sbx version v0.55.2 (build 7f3c2a1)"), Some((0, 55, 2)));
                assert_eq!(parse_version("Client version: 0.55.2\nDaemon version: 0.54.1"), Some((0, 55, 2)), "the client's comes first");
            }),
            ("the_ls_json_is_a_bare_array", &|| {
                let raw = r#"[{"name":"myapp","agent":"claude","status":"running","created_at":"2026-10-20T10:00:00Z","detached":false},
                             {"name":"hung","agent":"claude","status":"running (not responding)"},
                             {"name":"flagged","agent":"claude","status":"running","responsive":false},
                             {"name":"off","agent":"claude","state":"stopped"}]"#;
                let l = parse_ls_json(raw).unwrap();
                assert_eq!(l.len(), 4);
                assert!(l[0].is_running());
                assert!(!l[1].is_running() && !l[2].is_running(), "a guest that stopped answering is not running");
                assert!(l[3].is_stopped());
                assert!(l.iter().all(|s| !s.is_unusable()), "running, hung and stopped are not unusable");
                // 0.57: only sbx's own word marks a sandbox unusable, whatever stands around it.
                let with = |status: &str| SandboxInfo { name: "n".into(), agent: "claude".into(), status: status.into(), created_at: None, detached: false, working_dir: None };
                for s in ["unusable", "Unusable (network missing)", "● UNUSABLE", "stopped, unusable"] {
                    assert!(with(s).is_unusable() && !with(s).is_running(), "{s}");
                }
                for s in ["", "unknown", "error", "failed", "degraded", "unresponsive", "not responding", "created"] {
                    assert!(!with(s).is_unusable(), "{s}");
                }
                assert!(parse_ls_json("SANDBOX  AGENT  STATUS\n").is_none(), "a table is not JSON");
                assert!(l.iter().all(|s| s.working_dir.is_none()), "an sbx older than 0.57 names no working directory");
                // 0.57: `effective_working_dir`, when the row has it as a string.
                let long = "/w/".to_string() + &"x".repeat(2 * WORKING_DIR_LIMIT);
                let raw = serde_json::json!([
                    {"name": "here", "agent": "claude", "status": "running", "effective_working_dir": "/Users/me/dev/app/packages/api"},
                    {"name": "hostile", "agent": "claude", "status": "running", "effective_working_dir": " /w/\u{1b}[31mred\u{202e}txt\n\u{200b}/x\u{7}\t "},
                    {"name": "long", "agent": "claude", "status": "running", "effective_working_dir": long},
                    {"name": "blank", "agent": "claude", "status": "running", "effective_working_dir": "\n\u{200b} "},
                    {"name": "number", "agent": "claude", "status": "running", "effective_working_dir": 7},
                    {"name": "null", "agent": "claude", "status": "stopped", "effective_working_dir": null},
                ])
                .to_string();
                let l = parse_ls_json(&raw).unwrap();
                let dir = |n: &str| l.iter().find(|s| s.name == n).unwrap().working_dir.clone();
                assert_eq!(dir("here").as_deref(), Some("/Users/me/dev/app/packages/api"));
                assert_eq!(dir("hostile").as_deref(), Some("/w/[31mredtxt/x"), "no control or invisible character is kept");
                assert_eq!(dir("long").map(|d| d.chars().count()), Some(WORKING_DIR_LIMIT));
                assert_eq!([dir("blank"), dir("number"), dir("null")], [None, None, None], "nothing shown for what is not a path");
                assert_eq!(l.len(), 6, "an odd working directory never costs the row");
                let json = serde_json::to_value(&l).unwrap();
                assert_eq!(json[0]["working_dir"], "/Users/me/dev/app/packages/api");
                assert!(json[5].get("working_dir").is_none(), "absent, not null");
            }),
            ("template_ls_is_read_as_json_or_by_its_headers", &|| {
                let json = r#"[{"tag":"me/base:1","size":"1.2GB","created_at":"2026-10-20T10:00:00Z"},{"repository":"sbxw-auto","tag":"abc-2.1.3-0.49.1"}]"#;
                let l = parse_template_ls(json);
                assert_eq!(l.iter().map(|t| t.tag.as_str()).collect::<Vec<_>>(), ["me/base:1", "sbxw-auto:abc-2.1.3-0.49.1"]);
                assert_eq!(l[0].size.as_deref(), Some("1.2GB"));
                let table = "REPOSITORY   TAG               SIZE    CREATED\nme/base      1                 1.2GB   2 days ago\n";
                let l = parse_template_ls(table);
                assert_eq!(l, [TemplateInfo { tag: "me/base:1".into(), size: Some("1.2GB".into()), created: Some("2 days ago".into()) }]);
                assert_eq!(parse_template_ls("TAG          SIZE\nme/base:1    1GB\n")[0].tag, "me/base:1");
                assert!(parse_template_ls("No templates.\n").is_empty());
                assert!(parse_template_ls("[]").is_empty());
            }),
            ("rm_results_keep_the_failures", &|| {
                let raw = r#"[{"action":"removed","resource":"sandbox","name":"a"},
                             {"action":"failed","resource":"sandbox","name":"b","error":"no such sandbox"}]"#;
                let r = parse_rm_json(raw).unwrap();
                assert!(r[0].removed);
                assert!(!r[1].removed);
                assert_eq!(r[1].error.as_deref(), Some("no such sandbox"));
            }),
        ]);
    }

    #[tokio::test]
    async fn a_partial_rm_still_names_what_went() {
        let fake = Fake::new(|_| Output {
            code: Some(1),
            stdout: br#"[{"action":"removed","name":"a"},{"action":"failed","name":"b","error":"busy"}]"#.to_vec(),
            stderr: vec![],
        });
        let r = Sbx::new(fake.clone()).rm(&[sb("a"), sb("b")]).await.unwrap();
        assert_eq!(r.iter().filter(|r| r.removed).count(), 1);
        assert_eq!(fake.log(), ["rm --force --format json a b"]);
    }

    #[test]
    fn create_argv_has_the_agent_and_every_flag_in_order() {
        let opts = CreateOpts {
            agent: AgentKind::Claude,
            workspace: "/w".into(),
            ro_mounts: vec!["/ro".into()],
            kits: vec!["/k".into()],
            publish: vec!["4200:4200".into()],
            kit_mounts: vec!["/h:/home/agent/data".into()],
            skills: Some("off".into()),
            pull: Some("missing".into()),
            env: vec!["A=1".into()],
            env_files: vec!["/e".into()],
            rw_mounts: vec!["/rw".into()],
            template: Some("me/base:1".into()),
            workspaces: vec!["/data:/workspace/data:ro".into()],
            cpus: Some(4),
            memory: Some("8g".into()),
        };
        let claude = create_args(&sb("myapp"), &opts);
        assert_eq!(
            claude.join(" "),
            "create claude /w --name myapp --template me/base:1 /rw /ro:ro /data:/workspace/data:ro --cpus 4 --memory 8g --kit /k -p 4200:4200 --mount /h:/home/agent/data --skills=off --pull=missing --env-file /e -e A=1"
        );
        // Codex: the agent's word is the one argument that differs.
        let codex = create_args(&sb("myapp"), &CreateOpts { agent: AgentKind::Codex, ..opts.clone() });
        assert_eq!(codex[1], "codex");
        assert_eq!((&codex[..1], &codex[2..]), (&claude[..1], &claude[2..]), "every other argument is Claude Code's");
        // Claude Code unless said.
        assert_eq!(create_args(&sb("n"), &CreateOpts { workspace: "/w".into(), ..Default::default() }), ["create", "claude", "/w", "--name", "n"]);
    }

    #[test]
    fn small_argvs() {
        assert_eq!(attach_args(&sb("n"), &["A=1".into()], &[], "", &[]).join(" "), "run --name n -e A=1");
        assert_eq!(attach_args(&sb("n"), &[], &[], "packages/web", &[]).join(" "), "run --name n --workdir packages/web");
        assert_eq!(attach_args(&sb("n"), &["A=1".into()], &[], "", &["--chrome"]).join(" "), "run --name n -e A=1 -- --chrome");
        let end = end_proc_args("909", "5364194").unwrap();
        assert_eq!((end[0].as_str(), &end[end.len() - 2..]), ("sh", &["909".to_string(), "5364194".to_string()][..]));
        assert!(end_proc_args("9 9", "1").is_none() && end_proc_args("1", "").is_none() && end_proc_args("-1", "2").is_none(), "digits only");
        assert_eq!(policy_rule_args("deny", Some(&sb("n")), "x.com", &HttpMatch::default()).join(" "), "policy deny network --sandbox n x.com");
        assert_eq!(policy_rm_args("r-1", None).join(" "), "policy rm network --id r-1 --force");
        assert_eq!(secret_args("anthropic", None).join(" "), "secret set anthropic");
        let r = sbxw_core::accounts::Reference::parse("op://vault/item/field").unwrap();
        assert_eq!(secret_ref_args("anthropic", &sb("n"), &r), ["secret", "set", "--sandbox", "n", "anthropic", "--ref", "op://vault/item/field"]);
        assert_eq!(template_save_args(&sb("n"), "me/base:1").join(" "), "template save n me/base:1");
        // Volumes (0.56): names only, for one sandbox name; a removal answers no prompt.
        assert_eq!(volume_ls_args(&sb("n")), ["volume", "ls", "-q", "--sandbox", "n"]);
        assert_eq!(volume_rm_args(&["sandbox-volume-01".into(), "sandbox-volume-02".into()]), ["volume", "rm", "-f", "sandbox-volume-01", "sandbox-volume-02"]);
        assert_eq!(prune_args(Some("168h"), false).join(" "), "prune --force --filter until=168h");
        assert_eq!(env_create_args(&["/d".into()], &sb("n"), &["p=1".into()]).join(" "), "env create /d --name n --env-arg p=1");
        // A folder added to a sandbox that exists (0.54): a read-only one at
        // its own path names its target, umount takes it back without the mode.
        let folder = |target: Option<&str>, readonly| sbxw_core::config::Workspace { path: "/data".into(), target: target.map(String::from), readonly };
        for (f, mount, umount) in [
            (folder(None, true), "mount n /data:/data:ro --no-input", "umount n /data:/data --no-input"),
            (folder(None, false), "mount n /data --no-input", "umount n /data --no-input"),
            (folder(Some("/workspace/data"), true), "mount n /data:/workspace/data:ro --no-input", "umount n /data:/workspace/data --no-input"),
            (folder(Some("/workspace/data"), false), "mount n /data:/workspace/data --no-input", "umount n /data:/workspace/data --no-input"),
        ] {
            assert_eq!((mount_args(&sb("n"), &f).join(" "), umount_args(&sb("n"), &f).join(" ")), (mount.to_string(), umount.to_string()), "{f:?}");
            assert!(!mount_args(&sb("n"), &f).iter().any(|a| a == "--force" || a == "--workdir"), "never --force nor --workdir");
        }
    }

    #[tokio::test]
    async fn a_failure_carries_what_sbx_said() {
        let fake = Fake::new(|_| Output::fail(1, "ERROR: Blocked by network policy: rule x"));
        let sbx = Sbx::new(fake.clone());
        let e = sbx.stop(&sb("n")).await.unwrap_err();
        assert!(format!("{e:#}").contains("Blocked by network policy"));
        // A mount or umount sbx refuses (its mount policy, a target neither
        // mounted nor saved) is sbx's message, never retried with --force.
        let fake = Fake::new(|_| Output::fail(1, "ERROR: mount policy denies /data"));
        let sbx = Sbx::new(fake.clone());
        let f = sbxw_core::config::Workspace { path: "/data".into(), target: None, readonly: true };
        assert!(format!("{:#}", sbx.mount(&sb("n"), &f).await.unwrap_err()).contains("mount policy denies /data"));
        assert!(format!("{:#}", sbx.umount(&sb("n"), &f).await.unwrap_err()).contains("mount policy denies /data"));
        assert_eq!(fake.log(), ["mount n /data:/data:ro --no-input", "umount n /data:/data --no-input"], "one call each");
    }

    #[tokio::test]
    async fn policy_rm_falls_back_to_the_global_policy() {
        let fake = Fake::new(|a| {
            if a.contains(&"--sandbox".to_string()) {
                Output::fail(1, "no such rule")
            } else {
                Output::ok("")
            }
        });
        Sbx::new(fake.clone()).policy_rm("r-1", Some(&sb("n"))).await.unwrap();
        assert_eq!(fake.log().len(), 2);
    }

    #[tokio::test]
    async fn the_policy_view_degrades_to_unscoped_and_says_so() {
        let fake = Fake::new(|a| {
            if a.len() == 3 {
                Output::fail(1, "unknown sandbox")
            } else {
                Output::ok("POLICY   SOURCE   APPLIES TO   SUMMARY\np1       local    all          1 rule\n")
            }
        });
        let v = Sbx::new(fake).policy_ls(&sb("n"), false).await;
        assert!(!v.sandbox_scoped);
        assert_eq!(v.rows.len(), 1);
    }

    #[tokio::test]
    async fn an_exec_sbx_could_not_run_is_an_error_not_an_answer() {
        let fake = Fake::new(|_| Output::fail(EXEC_NOT_RUN, "sandbox 'n' not found"));
        let err = Sbx::new(fake.clone()).exec(&sb("n"), &["test", "-f", "/x"], None).await.unwrap_err();
        assert!(format!("{err:#}").contains("not found"), "{err:#}");
        let fake = Fake::new(|_| Output::fail(1, ""));
        assert_eq!(Sbx::new(fake).exec(&sb("n"), &["test", "-f", "/x"], None).await.unwrap().code, Some(1), "the command's own failure is its answer");
    }

    #[tokio::test]
    async fn curl_with_headers_sends_only_allowed_headers() {
        let fake = Fake::new(|_| Output::ok("{}"));
        let sbx = Sbx::new(fake.clone());
        sbx.curl_with_headers(&sb("n"), "https://api.anthropic.com/v1/models", &[("anthropic-version", "2023-06-01"), ("x-api-key", "proxy-managed")]).await.unwrap();
        assert_eq!(fake.log(), ["exec n -- curl -s --max-time 10 -H anthropic-version: 2023-06-01 -H x-api-key: proxy-managed https://api.anthropic.com/v1/models"]);
        for bad in [("authorization", "Bearer x"), ("x-api-key", "sk-real"), ("anthropic-beta", "a\r\nX-Evil: 1"), ("anthropic-beta", "")] {
            assert!(sbx.curl_with_headers(&sb("n"), "https://x", &[bad]).await.is_err(), "{bad:?}");
        }
        assert_eq!(fake.log().len(), 1, "a refused header runs nothing");
        let fake = Fake::new(|_| Output::fail(7, "body or secret"));
        let err = Sbx::new(fake).curl_with_headers(&sb("n"), "https://x", &[]).await.unwrap_err();
        assert!(!format!("{err:#}").contains("secret"), "{err:#}");
    }

    /// Secrets: a value only on stdin (also when replaced with --force), a
    /// command or a custom secret's hosts as arguments; stored ones found by
    /// whole word, and only a global one counts.
    #[tokio::test]
    async fn secrets_go_on_stdin_and_are_read_back_by_scope() {
        cases(vec![
            ("secrets_travel_on_stdin", Box::pin(async {
                let fake = Fake::new(|_| Output::ok(""));
                Sbx::new(fake.clone()).secret_set("anthropic", "sk-123", None).await.unwrap();
                assert_eq!(fake.log(), ["secret set anthropic"]);
                assert_eq!(fake.stdins.lock().unwrap()[0], b"sk-123");
            })),
            ("a_stored_secret_is_found_by_whole_word", Box::pin(async {
                // An sbx without `secret ls --format json` falls back to the table.
                let table = |t: &'static str| move |a: &[String]| if a.contains(&"--format".to_string()) { Output::fail(1, "Error: unknown flag: --format") } else { Output::ok(t) };
                let fake = Fake::new(table("SERVICE   SCOPE\nanthropic global\ngithub-enterprise global\n"));
                assert!(!Sbx::new(fake).secret_has("github").await.unwrap());
                let fake = Fake::new(table("SERVICE   SCOPE\ngithub    global\n"));
                assert!(Sbx::new(fake.clone()).secret_has("github").await.unwrap());
                assert_eq!(fake.log(), ["secret ls --format json", "secret ls"]);
            })),
            ("a_command_secret_replaces_a_stored_one", Box::pin(async {
                let fake = Fake::new(|a| match a.last().map(String::as_str) {
                    Some("--force") => Output::ok(""),
                    _ => Output::fail(1, "secret exists; confirmation required (stdin is not a terminal) — use --force"),
                });
                Sbx::new(fake.clone()).secret_set_command("github", "'/opt/homebrew/bin/gh' auth token").await.unwrap();
                assert_eq!(fake.calls.lock().unwrap()[1], ["secret", "set", "github", "--command", "'/opt/homebrew/bin/gh' auth token", "--force"]);
                assert!(fake.stdins.lock().unwrap().iter().all(|s| s.is_empty()), "nothing on stdin: there is no value");
            })),
            ("a_custom_secret_names_its_hosts_and_sends_its_value_on_stdin", Box::pin(async {
                let fake = Fake::new(|_| Output::ok(""));
                let sbx = Sbx::new(fake.clone());
                sbx.secret_set_custom(&["api.example.com".into(), "*.example.io".into()], "API_KEY", "s3cret", &[]).await.unwrap();
                assert_eq!(fake.log(), ["secret set-custom --host api.example.com --host *.example.io --env API_KEY --value-stdin"]);
                assert_eq!(fake.stdins.lock().unwrap()[0], b"s3cret");
                assert!(sbx.secret_set_custom(&[], "API_KEY", "x", &[]).await.is_err(), "no host, no secret: 0.51 would substitute nothing");
                // Headers (0.55): each a `--header` word, in the order given.
                let names = |n: &[&str]| n.iter().map(|x| x.to_string()).collect::<Vec<_>>();
                sbx.secret_set_custom(&["api.example.com".into()], "API_KEY", "s3cret", &names(&["X-Probe-Key", " x_other "])).await.unwrap();
                assert_eq!(fake.log()[1], "secret set-custom --host api.example.com --env API_KEY --header X-Probe-Key --header x_other --value-stdin");
                // The headers of a stored one: the placeholder and the names, nothing else, nothing on stdin.
                assert_eq!(sbx.secret_set_custom_headers("sbx-cs-Fx0Fx0Fx0Fx0Fx0F", &names(&["X-Probe-Key", "Authorization"])).await.unwrap(), "");
                assert_eq!(fake.calls.lock().unwrap()[2], ["secret", "set-custom", "--placeholder", "sbx-cs-Fx0Fx0Fx0Fx0Fx0F", "--header", "X-Probe-Key", "--header", "Authorization"]);
                assert_eq!(fake.stdins.lock().unwrap().len(), 2, "only the two values above: this call has no stdin");
                // A name that is no header token, too many, one twice, no name, no placeholder: nothing runs.
                let nine = names(&["A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "A9"]);
                let long = "X".repeat(65);
                for (bad, why) in [
                    (names(&["-X"]), "is not a header name"), (names(&["X Key"]), "is not a header name"), (names(&["X-Key: v"]), "is not a header name"),
                    (names(&[""]), "is not a header name"), (names(&["9X"]), "is not a header name"), (names(&["X\nY"]), "is not a header name"),
                    (names(&["X-K\u{e9}y"]), "is not a header name"), (names(&[&long]), "64 characters at most"), (nine, "name 8 headers at most"),
                    (names(&["X-Key", "x-key"]), "the header x-key is named twice"),
                ] {
                    assert_eq!(header_names(&bad).err().is_some_and(|e| e.contains(why)), true, "{bad:?}");
                    assert!(sbx.secret_set_custom(&["h.example".into()], "K", "v", &bad).await.is_err(), "{bad:?}");
                    assert!(sbx.secret_set_custom_headers("sbx-cs-x", &bad).await.is_err(), "{bad:?}");
                }
                assert!(sbx.secret_set_custom_headers("sbx-cs-x", &[]).await.unwrap_err().to_string().contains("at least one header"));
                assert!(sbx.secret_set_custom_headers("--force", &names(&["X-Key"])).await.is_err() && sbx.secret_set_custom_headers("", &names(&["X-Key"])).await.is_err());
                assert_eq!(fake.log().len(), 3, "a refused name runs nothing: {:?}", fake.log());
                assert_eq!(header_names(&names(&["X".repeat(64).as_str(), "a", "B-2_c"])).unwrap().len(), 3);
                assert_eq!(header_names(&names(&CUSTOM_SECRET_DEFAULT_HEADERS)).unwrap(), CUSTOM_SECRET_DEFAULT_HEADERS, "sbx's own defaults pass the check");
                // What sbx printed is shown bounded, without controls, and never from its table on
                // (made-up words: sbx's were not seen).
                let chatty = Sbx::new(Fake::new(|_| Output::ok("Updated headers for \x1b[1msbx-cs-x\x1b[0m\nnote gho_ab****\n  SCOPE  TARGETS  ENV  PLACEHOLDER  SECRET\n  (global)  h.example  K  sbx-cs-x  tail-of-value\n")));
                assert_eq!(chatty.secret_set_custom_headers("sbx-cs-x", &names(&["X-Key"])).await.unwrap(), "Updated headers for [1msbx-cs-x[0m");
                let wordy = Sbx::new(Fake::new(|_| Output::ok(&"word ".repeat(200))));
                assert_eq!(wordy.secret_set_custom_headers("sbx-cs-x", &names(&["X-Key"])).await.unwrap().chars().count(), 301, "300 and the cut mark");
                let list = parse_secret_ls("SCOPE      TYPE      NAME        SECRET\n(global)   service   anthropic   (oauth configured)\n(global)   custom    api-example ****\n");
                assert_eq!(list.rows[1], SecretRow { scope: "global".into(), kind: "custom".into(), name: "api-example".into(), ..SecretRow::default() });
                assert_eq!(list.unreadable, 0);
            })),
            ("a_line_the_table_cannot_read_is_counted_never_a_row", Box::pin(async {
                // T-15: 0.54 prints custom secrets as a second table with its
                // own header; cut at the services' columns, its header became
                // a row (`only SCOPE`) and its host a fragment of a name
                // (`xamplecomp`). Each header now starts its own table, read
                // up to `SECRET`, and a line that spills across a column edge
                // or lacks a cell is counted, never a row. The custom table
                // below is the person's probe, as sbx 0.54 printed it, with
                // another placeholder.
                let ls = "  SCOPE      TYPE      NAME        SECRET\n\
                          \x20 (global)   service   github      gho_ab****\n\
                          \n\
                          \x20 SCOPE      TARGETS                 ENV          PLACEHOLDER               SECRET\n\
                          \x20 (global)   probe.example.invalid   SBXW_PROBE   sbx-cs-Fx0Fx0Fx0Fx0Fx0F   *****\n\
                          \x20 (global)   gitlab.example.com-and-more.example.com   GITLAB_TOKEN   sbx-cs-x   *****\n";
                let list = parse_secret_ls(ls);
                let probe = SecretRow {
                    scope: "global".into(),
                    kind: "custom".into(),
                    name: "SBXW_PROBE".into(),
                    hosts: vec!["probe.example.invalid".into()],
                    env: Some("SBXW_PROBE".into()),
                    placeholder: Some("sbx-cs-Fx0Fx0Fx0Fx0Fx0F".into()),
                };
                assert_eq!(list.rows, [SecretRow { scope: "global".into(), kind: "service".into(), name: "github".into(), ..SecretRow::default() }, probe.clone()]);
                assert_eq!(list.unreadable, 1, "the line that spills across the columns");
                assert!(has_global_secret(ls, "github") && !has_global_secret(ls, "SBXW_PROBE"));
                let spilled = "SCOPE      TYPE      NAME        SECRET\n(global)   gitlab.example.com   GITLAB_TOKEN   glp****\n";
                let list = parse_secret_ls(spilled);
                assert!(list.rows.is_empty() && list.unreadable == 1, "{list:?}");
                assert!(!format!("{:?}", parse_secret_ls(ls)).contains("**"), "the SECRET column is never read");
                // sbx 0.56 warns in `secret ls` about custom secrets that name
                // no header. Its words were never seen: a made-up line, before
                // and after the rows of each table, is no row and is not
                // counted, so the list reads as it did without it.
                let warning = "Warning: 1 custom secret names no header; run `sbx secret set-custom --header` to bind it.";
                let warned = format!("{warning}\n{}\n  {warning}\n", ls.replacen("\n\n", &format!("\n{warning}\n\n"), 1));
                assert_eq!(parse_secret_ls(&warned).rows, parse_secret_ls(ls).rows);
                assert_eq!(parse_secret_ls(&warned).unreadable, 1, "only the spilled line, as before");
                assert!(parse_secret_ls(&warned).read);
                // The same probe from `secret ls --format json`.
                // The same from `secret ls --format json`, as the person's
                // sbx 0.54 printed it (masked values in place of theirs), with
                // an entry missing its targets and one missing its name.
                let json = r#"{
                  "secrets": [
                    { "scope": "global", "type": "service", "name": "github", "secret": "*****" },
                    { "scope": "global", "type": "service", "secret": "*****" }
                  ],
                  "custom_secrets": [
                    { "scope": "global", "targets": ["probe.example.invalid"], "env": "SBXW_PROBE", "placeholder": "sbx-cs-Fx0Fx0Fx0Fx0Fx0F", "secret": "*****" },
                    { "scope": "global", "env": "NO_TARGETS", "placeholder": "sbx-cs-x", "secret": "*****" }
                  ],
                  "shadowed_services": [ { "unknown": true } ],
                  "env_only_count": 0
                }"#;
                let list = parse_secret_json(json).unwrap();
                assert_eq!(list.rows[0], SecretRow { scope: "global".into(), kind: "service".into(), name: "github".into(), ..SecretRow::default() });
                assert_eq!((&list.rows[1..], list.unreadable), (&[probe][..], 2));
                assert!(!format!("{list:?}").contains("**"));
                assert!(parse_secret_json(r#"{ "custom_secrets": [] }"#).unwrap().rows.is_empty(), "a custom-mode filter prints only this key");
                assert!(parse_secret_json("{}").unwrap().rows.is_empty() && parse_secret_json("SCOPE  TYPE").is_none());
            })),
            ("a_custom_secret_is_removed_by_its_placeholder", Box::pin(async {
                let fake = Fake::new(|_| Output::ok(""));
                let sbx = Sbx::new(fake.clone());
                sbx.secret_rm_custom("sbx-ph-0001").await.unwrap();
                assert_eq!(fake.log(), ["secret rm --placeholder sbx-ph-0001 --force"]);
                assert!(sbx.secret_rm_custom("--all").await.is_err() && sbx.secret_rm_custom("").await.is_err(), "never a flag");
                let fake = Fake::new(|_| Output::fail(1, "Error: no custom secret with placeholder sbx-ph-0002"));
                let e = format!("{:#}", Sbx::new(fake).secret_rm_custom("sbx-ph-0002").await.unwrap_err());
                assert!(e.contains("no custom secret with placeholder"), "sbx's own words: {e}");
            })),
            ("only_a_global_secret_counts", Box::pin(async {
                // What sbx 0.51 prints.
                let ls = "  SCOPE      TYPE      NAME        SECRET\n  (global)   service   anthropic   (oauth configured)\n  myapp       service   github      ghp_ab****...****yz\n";
                assert!(has_global_secret(ls, "anthropic"));
                assert!(!has_global_secret(ls, "github"), "scoped to one sandbox is not global");
                let both = format!("{ls}  (global)   service   github      gho_GC****...****qy\n");
                assert!(has_global_secret(&both, "github"));
                assert!(has_global_secret("SCOPE      SERVICE   SECRET\n(global)   github    gho_GCaw4o****\n", "github"), "the documented older layout");
                // The same question of the list as read (the Codex plan, S2):
                // yes, no, or not known when no list was read. What sbx 0.55.0
                // listed after `sbx secret set openai --oauth`: the type word
                // is `service`, as for a key.
                let json = |rows: &str| parse_secret_json(&format!(r#"{{ "secrets": [{rows}], "custom_secrets": [] }}"#)).unwrap();
                let signed_in = json(r#"{ "scope": "global", "type": "service", "name": "openai", "secret": "*****" }"#);
                assert_eq!((signed_in.has_global("openai"), signed_in.has_global("anthropic")), (Some(true), Some(false)));
                let scoped = json(r#"{ "scope": "myapp", "type": "service", "name": "openai", "secret": "*****" }"#);
                assert_eq!(scoped.has_global("openai"), Some(false), "one sandbox's entry is not every sandbox's");
                assert_eq!(json("").has_global("openai"), Some(false), "a list read, and empty");
                let custom = parse_secret_json(r#"{ "custom_secrets": [ { "scope": "global", "targets": ["api.openai.com"], "env": "openai", "placeholder": "sbx-cs-x" } ] }"#).unwrap();
                assert_eq!(custom.has_global("openai"), Some(false), "a custom secret of that name is not the service");
                assert_eq!(parse_secret_ls(ls).has_global("anthropic"), Some(true), "the table of an older sbx");
                for unread in ["", "Error: unknown command\n", "openai\n"] {
                    assert_eq!(parse_secret_ls(unread).has_global("openai"), None, "{unread:?}: no table, so not known");
                }
            })),
            ("a_replaced_secret_is_confirmed_with_force", Box::pin(async {
                let fake = Fake::new(|a| {
                    if a.contains(&"--force".to_string()) {
                        Output::ok("")
                    } else {
                        Output::fail(1, "secret exists; confirmation required (stdin is not a terminal) — use --force")
                    }
                });
                Sbx::new(fake.clone()).secret_set("anthropic", "sk-123", None).await.unwrap();
                assert_eq!(fake.log(), ["secret set anthropic", "secret set anthropic --force"]);
                assert_eq!(fake.stdins.lock().unwrap()[1], b"sk-123", "the value travels on stdin both times");
            })),
        ]).await;
    }

    #[tokio::test]
    async fn a_boolean_setting_is_unknown_to_an_older_sbx_and_df_is_passed_through() {
        let fake = Fake::new(|a| match (a[0].as_str(), a.last().map(String::as_str)) {
            ("settings", Some("claude.chrome")) => Output::ok("true\n"),
            ("settings", Some("claude.remoteControl")) => Output::ok("false\n"),
            ("settings", _) => Output::fail(1, "unknown setting"),
            ("df", _) => Output::ok("TYPE     TOTAL   ACTIVE   SIZE     RECLAIMABLE\nImages   3       1        4.2GB    1.1GB\n"),
            _ => Output::ok(""),
        });
        let sbx = Sbx::new(fake.clone());
        // The fake answers `--version` with nothing readable: not an older sbx.
        const SINCE: (u32, u32, u32) = (0, 53, 0);
        assert_eq!(sbx.setting_bool("claude.chrome", SINCE).await.unwrap(), Some(true));
        assert_eq!(sbx.setting_bool("claude.remoteControl", SINCE).await.unwrap(), Some(false));
        assert!(sbx.setting_bool("claude.nothing", SINCE).await.is_err(), "a failure is not an older sbx");
        let old = Sbx::new(Fake::new(|a| match a[0].as_str() {
            "--version" => Output::ok("sbx version 0.52.1\n"),
            _ => Output::fail(1, "unknown setting"),
        }));
        assert_eq!(old.setting_bool("claude.chrome", SINCE).await.unwrap(), None, "an sbx without the setting");
        let new = Sbx::new(Fake::new(|a| match a[0].as_str() {
            "--version" => Output::ok("sbx version 0.53.0\n"),
            _ => Output::fail(1, "daemon not running"),
        }));
        assert!(new.setting_bool("claude.chrome", SINCE).await.is_err(), "0.53 knows the key: the failure is real");
        assert!(sbx.df(true).await.unwrap().contains("RECLAIMABLE"));
        assert!(fake.called("df --verbose"), "{:?}", fake.log());

        // Credentials over plain HTTP: the three documented words, another
        // one kept as text, an older sbx, an sbx that refuses the key, a
        // real failure; and a set that takes none and localhost only.
        let reads = |printed: &'static str| Sbx::new(Fake::new(move |a| if a[0] == "settings" { Output::ok(printed) } else { Output::ok("sbx version 0.57.0\n") }));
        for word in ["none", "localhost", "all"] {
            let got = reads(Box::leak(format!("{word}\n").into_boxed_str())).plaintext_http().await.unwrap();
            assert_eq!(got, PlaintextHttp { supported: true, why: None, value: Some(word), raw: word.into() });
        }
        let odd = reads("Loopback\x07 only\n\u{202e}next\n").plaintext_http().await.unwrap();
        assert_eq!(odd, PlaintextHttp { supported: true, why: None, value: None, raw: "Loopback only next".into() });
        assert_eq!(reads(Box::leak("z".repeat(500).into_boxed_str())).plaintext_http().await.unwrap().raw.chars().count(), 121);
        let fails = |version: &'static str, said: &'static str| Fake::new(move |a| if a[0] == "--version" { Output::ok(version) } else { Output::fail(1, said) });
        let old = Sbx::new(fails("sbx version 0.55.2\n", "anything")).plaintext_http().await.unwrap();
        assert_eq!((old.supported, old.value, old.raw.as_str()), (false, None, ""));
        assert_eq!(old.why.as_deref(), Some("sending credentials over plain HTTP is an sbx setting since 0.56: this one is 0.55.2"));
        let refused = Sbx::new(fails("sbx version 0.57.0\n", "Error: unknown setting \"secret.allowPlaintextHTTP\"")).plaintext_http().await.unwrap();
        assert!(!refused.supported && refused.why.as_deref().is_some_and(|w| w.starts_with("this sbx does not know the setting secret.allowPlaintextHTTP. sbx: ") && w.contains("unknown setting")), "{refused:?}");
        assert!(Sbx::new(fails("sbx version 0.57.0\n", "daemon not running")).plaintext_http().await.is_err(), "a failure is not an older sbx");
        assert!(Sbx::new(fails("no version here\n", "daemon not running")).plaintext_http().await.is_err());
        let fake = Fake::new(|_| Output::ok(""));
        let sbx = Sbx::new(fake.clone());
        for bad in ["all", "ALL", "None", "localhost ", "", "--help", "true", "none\nall"] {
            assert_eq!(sbx.plaintext_http_set(bad).await.unwrap_err().to_string(), "sbxw sets this to none or localhost only", "{bad:?}");
        }
        assert!(fake.log().is_empty(), "a refused value runs nothing: {:?}", fake.log());
        sbx.plaintext_http_set("localhost").await.unwrap();
        sbx.plaintext_http_set("none").await.unwrap();
        assert_eq!(fake.log(), ["settings set secret.allowPlaintextHTTP localhost", "settings set secret.allowPlaintextHTTP none"]);
    }

    /// sbx's own floor refuses an older sbx whole. Codex's floor refuses only
    /// a creation with Codex, on an older sbx or one whose version cannot be
    /// read, before sbx is asked to create anything; a creation with Claude
    /// Code reads no version.
    #[tokio::test]
    async fn the_version_floors_are_enforced() {
        let old = Sbx::new(Fake::new(|_| Output::ok("sbx 0.50.1")));
        assert!(old.check_version(false).await.is_err());
        assert!(old.check_version(true).await.is_ok());
        let fake = Fake::new(|_| Output::ok("sbx version 0.51.0"));
        let new = Sbx::new(fake.clone());
        assert_eq!(new.check_version(false).await.unwrap().as_deref(), Some("0.51.0"));
        assert_eq!(fake.log(), ["--version"], "the client's version: no daemon started");

        // Codex's floor: an sbx that says `version`, or whose `--version` fails.
        let at = |version: Option<&'static str>| {
            Fake::new(move |a| match (a[0].as_str(), version) {
                ("--version", Some(v)) => Output::ok(v),
                ("--version", None) => Output::fail(1, "unknown flag: --version"),
                _ => Output::ok(""),
            })
        };
        let opts = |agent| CreateOpts { agent, workspace: "/w".into(), ..Default::default() };
        let unread = "the version of this sbx could not be read";
        for (version, found) in [
            (Some("sbx version 0.54.9"), "this is sbx 0.54.9"),
            (Some("sbx version v0.51.0"), "this is sbx 0.51.0"),
            (Some("dev build"), unread),
            (Some(""), unread),
            (None, unread),
        ] {
            let fake = at(version);
            let e = Sbx::new(fake.clone()).create(&sb("n"), &opts(AgentKind::Codex), None).await.expect_err(&format!("{version:?}: a creation with Codex is refused"));
            assert_eq!(format!("{e:#}"), format!("a Codex sandbox needs sbx 0.55.0 or newer (the oldest release checked with it): {found}"), "{version:?}");
            assert_eq!(fake.log(), ["--version"], "{version:?}: refused before sbx is asked to create anything");
        }
        for version in ["sbx version v0.55.0", "sbx version 0.55.2", "sbx version 1.0.0"] {
            let fake = at(Some(version));
            let sbx = Sbx::new(fake.clone());
            sbx.check_agent(AgentKind::Codex).await.unwrap_or_else(|e| panic!("{version}: Codex is not refused: {e:#}"));
            sbx.create(&sb("n"), &opts(AgentKind::Codex), None).await.unwrap_or_else(|e| panic!("{version}: created with Codex: {e:#}"));
            assert_eq!(fake.log(), ["--version", "create codex /w --name n"], "{version}: created, the version read once");
        }
        // Claude Code is not gated: created on any sbx, and no version is read for it.
        for version in [Some("sbx version 0.51.0"), Some("dev build"), None] {
            let fake = at(version);
            let sbx = Sbx::new(fake.clone());
            sbx.check_agent(AgentKind::Claude).await.unwrap_or_else(|e| panic!("{version:?}: Claude Code is not gated: {e:#}"));
            sbx.create(&sb("n"), &opts(AgentKind::Claude), None).await.unwrap_or_else(|e| panic!("{version:?}: created with Claude Code: {e:#}"));
            assert_eq!(fake.log(), ["create claude /w --name n"], "{version:?}");
        }
        // The rule itself, for a caller that only wants the reason.
        assert_eq!((agent_since(AgentKind::Claude), agent_since(AgentKind::Codex)), (None, Some(CODEX_SINCE)));
        assert_eq!(CODEX_SINCE, (0, 55, 0), "the one release Codex was checked on");
        assert_eq!(agent_refusal(AgentKind::Claude, None), None);
        assert_eq!(agent_refusal(AgentKind::Codex, Some((0, 55, 0))), None);
        assert!(agent_refusal(AgentKind::Codex, Some((0, 54, 99))).is_some() && agent_refusal(AgentKind::Codex, None).is_some());
    }

    #[tokio::test]
    async fn a_thread_script_error_line_wins() {
        let fake = Fake::new(|_| Output { code: Some(4), stdout: b"error=has 2 uncommitted file(s)\n".to_vec(), stderr: vec![] });
        let e = Sbx::new(fake)
            .thread_close(&sb("n"), "/w", &ThreadName::parse("a").unwrap(), false, false)
            .await
            .unwrap_err();
        assert_eq!(format!("{e}"), "has 2 uncommitted file(s)");
    }

    /// An `sbx` that never answers.
    struct Hang;

    #[async_trait::async_trait]
    impl Runner for Hang {
        async fn run(&self, _inv: Invocation) -> Result<Output> {
            std::future::pending().await
        }
    }

    fn short() -> Timeouts {
        Timeouts { ordinary: Duration::from_millis(100), long: Duration::from_millis(300) }
    }

    #[tokio::test]
    async fn a_hung_sbx_times_out_naming_the_command_not_its_arguments() {
        let sbx = Sbx::new(Arc::new(Hang)).with_timeouts(short());
        let start = tokio::time::Instant::now();
        assert!(sbx.ls().await.is_empty(), "could not tell, as for any failed ls");
        let e = format!("{:#}", sbx.secret_set_command("github", "op read op://vault/token").await.unwrap_err());
        assert!(e.contains("`sbx secret set` did not finish within"), "{e}");
        assert!(!e.contains("op read") && !e.contains("github"), "no argument in the error: {e}");
        let e = format!("{:#}", sbx.stop(&sb("myapp")).await.unwrap_err());
        assert!(e.contains("`sbx stop`") && !e.contains("myapp"), "{e}");
        // The fake never answers: each call ends by its own timeout or not at
        // all. The bound only stops a hang, wide enough for a loaded machine.
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    }

    #[test]
    fn long_commands_get_a_longer_bound_or_none() {
        let t = Timeouts::default();
        let of = |a: &[&str]| t.for_args(&s(a));
        assert_eq!(of(&["ls", "--format", "json"]), Some(t.ordinary));
        assert_eq!(of(&["policy", "ls"]), Some(t.ordinary));
        assert_eq!(of(&["secret", "set", "github"]), Some(t.ordinary));
        for long in [&["stop", "a"][..], &["rm", "--force", "a"], &["run", "-d", "--name", "a"], &["template", "save", "a", "t"], &["prune", "--force"], &["diagnose"]] {
            assert_eq!(of(long), Some(t.long), "{long:?}");
        }
        for none in [&["create", "--name", "a"][..], &["exec", "a", "--", "true"], &["mcp", "auth", "srv"]] {
            assert_eq!(of(none), None, "{none:?}");
        }
        assert!(t.ordinary == Duration::from_secs(60));
        for port in [&["port", "ls", "a"][..], &["port", "publish", "a", "127.0.0.1::3000"], &["ports", "a", "--publish", "1:1"]] {
            assert_eq!(of(port), Some(t.ordinary), "{port:?}");
        }
        assert_eq!(command_class(&s(&["port", "publish", "myapp", "1:1"])), "port publish");
        assert_eq!(command_class(&s(&["ports", "myapp", "--publish", "1:1"])), "ports", "a sandbox name is never shown");
        assert_eq!(command_class(&s(&["port", "myapp"])), "port");
    }

    /// The real runner: on a timeout the child is killed, not left behind.
    #[tokio::test]
    async fn a_timed_out_process_is_killed() {
        let dir = std::env::temp_dir().join(format!("sbxw-sbx-kill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("pid");
        let sbx = Sbx::new(Arc::new(runner::Process { bin: "sh".into() })).with_timeouts(short());
        let script = format!("echo $$ > '{}'; exec sleep 30", pidfile.display());
        let e = sbx.raw(Invocation::new(s(&["-c", &script]))).await.unwrap_err();
        assert!(format!("{e:#}").contains("did not finish within"), "{e:#}");
        let pid = std::fs::read_to_string(&pidfile).unwrap().trim().to_string();
        let mut gone = false;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let ps = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid]).output().unwrap();
            let stat = String::from_utf8_lossy(&ps.stdout).trim().to_string();
            if stat.is_empty() || stat.starts_with('Z') {
                gone = true;
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(gone, "sleep {pid} still runs");
    }

    /// `sbx exec` into a sandbox that is not there exits at once with its
    /// reason, before reading the piped input: the caller sees that reason.
    #[tokio::test]
    async fn exec_that_sbx_refuses_reports_sbx_own_words() {
        let dir = std::env::temp_dir().join(format!("sbxw-sbx-refuse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("sbx");
        std::fs::write(&bin, "#!/bin/sh\necho 'ERROR: sandbox myapp not found' >&2\nexit 125\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sbx = Sbx::new(Arc::new(runner::Process { bin: bin.display().to_string() }));
        let e = sbx.write_file(&sb("myapp"), "/tmp/x", &vec![b'x'; 1 << 20], false).await.unwrap_err();
        let _ = std::fs::remove_dir_all(&dir);
        let e = format!("{e:#}");
        assert!(e.contains("sbx could not run the command in 'myapp'") && e.contains("sandbox myapp not found"), "{e}");
    }

    /// An sbx at `version` whose `port` command is `port`: `None` answers
    /// as 0.54 would be expected to, `Some(err)` refuses every `port` call.
    fn ports_fake(version: &'static str, port: impl Fn(&[String]) -> Output + Send + Sync + 'static) -> Arc<Fake> {
        Fake::new(move |a| match a[0].as_str() {
            "--version" => Output::ok(version),
            "port" => port(a),
            "ports" if a.get(2).map(String::as_str) == Some("--format") => Output::ok(r#"[{"host_ip":"127.0.0.1","host_port":4200,"sandbox_port":4200,"protocol":"tcp"}]"#),
            _ => Output::ok(""),
        })
    }

    /// Ports, by sbx version: before 0.54 the `sbx ports` command; 0.54's
    /// `sbx port`, with only unpublish falling back; a fixed host port as one
    /// spec, with or without a host IP.
    #[tokio::test]
    async fn each_sbx_version_is_sent_its_ports_commands() {
        cases(vec![
            ("an_sbx_before_0_54_is_sent_the_ports_command", Box::pin(async {
                let fake = ports_fake("sbx version 0.53.1", |_| Output::fail(1, "unknown command \"port\""));
                let sbx = Sbx::new(fake.clone());
                sbx.publish(&sb("n"), "127.0.0.1:4200:4200").await.unwrap();
                sbx.unpublish(&sb("n"), "127.0.0.1:4200:4200").await.unwrap();
                assert_eq!(sbx.ports(&sb("n")).await.len(), 1);
                assert_eq!(fake.log(), ["--version", "ports n --publish 127.0.0.1:4200:4200", "ports n --unpublish 127.0.0.1:4200:4200", "ports n --format json"], "the version is read once");
                let e = sbx.port_publish(&sb("n"), "127.0.0.1", None, 3000).await.unwrap_err();
                assert!(format!("{e:#}").contains("needs sbx 0.54"), "{e:#}");
                assert!(!fake.log().iter().any(|c| c.contains("::")), "an older sbx is never sent an automatic spec");
                // Unreadable: the legacy command, which 0.54 keeps.
                let fake = ports_fake("dev build", |_| Output::ok(""));
                Sbx::new(fake.clone()).publish(&sb("n"), "127.0.0.1:1:1").await.unwrap();
                assert_eq!(fake.log()[1], "ports n --publish 127.0.0.1:1:1");
            })),
            ("sbx_0_54_is_sent_port_publish_and_only_unpublish_falls_back", Box::pin(async {
                let fake = ports_fake("sbx version 0.54.0", |a| match a[1].as_str() {
                    "ls" => Output::ok(r#"[{"host_ip":"127.0.0.1","host_port":8000,"sandbox_port":8000,"protocol":"tcp4"}]"#),
                    "unpublish" if a[3].contains("4200") => Output::fail(1, "Error: invalid argument \"127.0.0.1:4200:4200\"\nUsage: sbx port unpublish SANDBOX SPEC"),
                    "publish" if a[3].contains("4200") => Output::fail(1, "error: invalid port spec \"127.0.0.1:4200:4200\""),
                    "publish" => Output::fail(1, "host port 8000 is already in use"),
                    _ => Output::ok(""),
                });
                let sbx = Sbx::new(fake.clone());
                assert_eq!(sbx.ports(&sb("n")).await[0].host_port, 8000);
                sbx.unpublish(&sb("n"), "127.0.0.1:8000:8000").await.unwrap();
                sbx.unpublish(&sb("n"), "127.0.0.1:4200:4200").await.unwrap();
                assert!(sbx.publish(&sb("n"), "127.0.0.1:4200:4200").await.is_err(), "0.54 documents this grammar: its refusal is the answer");
                let busy = sbx.publish(&sb("n"), "127.0.0.1:8000:8000").await.unwrap_err();
                assert!(format!("{busy:#}").contains("already in use"));
                assert_eq!(
                    fake.log(),
                    [
                        "--version",
                        "port ls n --format json",
                        "port unpublish n 8000:8000",
                        "port unpublish n 4200:4200",
                        "ports n --unpublish 127.0.0.1:4200:4200",
                        "port publish n 127.0.0.1:4200:4200",
                        "port publish n 127.0.0.1:8000:8000",
                    ],
                    "publish never falls back to `sbx ports` on 0.54"
                );
                // `port ls` without --format json: the legacy JSON.
                let fake = ports_fake("sbx version 0.54.0", |_| Output::fail(1, "Error: unknown flag: --format"));
                assert_eq!(Sbx::new(fake.clone()).ports(&sb("n")).await[0].host_port, 4200);
                assert!(fake.called("ports n --format json"));
            })),
            ("a_fixed_host_port_is_one_spec_with_or_without_a_host_ip", Box::pin(async {
                let fake = ports_fake("sbx version 0.54.0", |_| Output::ok(""));
                let sbx = Sbx::new(fake.clone());
                let m = sbx.port_publish(&sb("n"), "127.0.0.2", Some(4200), 3000).await.unwrap();
                assert_eq!((m.host_ip.as_str(), m.host_port, m.proto.as_str()), ("127.0.0.2", 4200, "tcp4"));
                sbx.publish(&sb("n"), "4200:3000").await.unwrap();
                assert_eq!(fake.log(), ["--version", "port publish n 127.0.0.2:4200:3000", "port publish n 4200:3000"]);
                // sbx 0.53: the same specs, to `sbx ports`.
                let fake = ports_fake("sbx version 0.53.1", |_| Output::fail(1, "unknown command \"port\""));
                let sbx = Sbx::new(fake.clone());
                assert_eq!(sbx.port_publish(&sb("n"), "127.0.0.2", Some(4200), 3000).await.unwrap().proto, "tcp");
                sbx.publish(&sb("n"), "4200:3000").await.unwrap();
                assert_eq!(fake.log(), ["--version", "ports n --publish 127.0.0.2:4200:3000", "ports n --publish 4200:3000"]);
            })),
        ]).await;
    }

    /// What sbx 0.54 printed on the person's Mac, verbatim.
    const PUBLISHED_054: &str = r#"[{"action":"published","host_ip":"127.0.0.1","host_port":49152,"sandbox_port":3000,"protocol":"tcp4"}]"#;
    const LS_054: &str = r#"[{"host_ip":"127.0.0.1","host_port":49152,"sandbox_port":3000,"protocol":"tcp4"}]"#;

    /// Automatic host ports: the bare sandbox port, the port read from what
    /// sbx said in any of its shapes; another IP and a bad spec are refused
    /// before sbx runs.
    #[tokio::test]
    async fn an_automatic_host_port_is_read_from_sbx_and_a_bad_spec_never_reaches_it() {
        cases(vec![
            ("an_automatic_host_port_is_the_bare_sandbox_port_and_read_from_sbx", Box::pin(async {
                let shapes = [
                    PUBLISHED_054,
                    r#"{"host_ip":"127.0.0.1","host_port":49152,"sandbox_port":3000,"protocol":"tcp4"}"#,
                    "{\n  \"published\": [\n    {\"host_ip\": \"127.0.0.1\", \"host_port\": \"49152\", \"sandbox_port\": 3000}\n  ]\n}\n",
                    "Published 127.0.0.1:49152 -> 3000/tcp4\n",
                ];
                for said in shapes {
                    let fake = ports_fake("sbx version 0.54.0", move |a| if a[1] == "publish" { Output::ok(said) } else { Output::ok("[]") });
                    let m = Sbx::new(fake.clone()).port_publish(&sb("n"), "127.0.0.1", None, 3000).await.unwrap();
                    assert_eq!((m.host_ip.as_str(), m.host_port, m.sandbox_port), ("127.0.0.1", 49152, 3000), "{said}");
                    assert_eq!(fake.log(), ["--version", "port ls n --format json", "port publish n 3000 --format json"], "{said}");
                }
                let m = assigned_mapping(PUBLISHED_054, "127.0.0.1", 3000).unwrap();
                assert_eq!(m.proto, "tcp4");
                assert_eq!(m.spec(), "127.0.0.1:49152:3000", "the unpublish spec: no protocol, which 0.54 reads as tcp4");
                // Nothing readable said: the new row in `port ls` is the answer.
                let published = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let p = published.clone();
                let fake = ports_fake("sbx version 0.54.0", move |a| match a[1].as_str() {
                    "publish" => {
                        p.store(true, std::sync::atomic::Ordering::SeqCst);
                        Output::ok("{\"unexpected\": true}")
                    }
                    _ if p.load(std::sync::atomic::Ordering::SeqCst) => Output::ok(LS_054),
                    _ => Output::ok("[]"),
                });
                let m = Sbx::new(fake).port_publish(&sb("n"), "127.0.0.1", None, 3000).await.unwrap();
                assert_eq!((m.host_ip.as_str(), m.host_port, m.proto.as_str()), ("127.0.0.1", 49152, "tcp4"));
            })),
            ("an_automatic_host_port_on_another_ip_is_refused_before_sbx_runs", Box::pin(async {
                let fake = ports_fake("sbx version 0.54.0", |_| Output::ok(PUBLISHED_054));
                let e = Sbx::new(fake.clone()).port_publish(&sb("n"), "127.0.0.2", None, 3000).await.unwrap_err();
                assert_eq!(format!("{e:#}"), AUTO_PORT_LOOPBACK_ONLY);
                assert!(fake.log().is_empty(), "{:?}", fake.log());
            })),
            ("a_bad_port_spec_never_reaches_sbx", Box::pin(async {
                let fake = ports_fake("sbx version 0.54.0", |_| Output::ok(""));
                let sbx = Sbx::new(fake.clone());
                for bad in ["--force", "127.0.0.1:1:2:3", "a:1", "", ":1", "1/sctp", "1 2"] {
                    assert!(sbx.publish(&sb("n"), bad).await.is_err(), "{bad:?}");
                    assert!(sbx.unpublish(&sb("n"), bad).await.is_err(), "{bad:?}");
                }
                for bad in ["0.0.0.0.0", "localhost", "-1", "::1"] {
                    assert!(sbx.port_publish(&sb("n"), bad, None, 3000).await.is_err(), "{bad:?}");
                }
                assert!(sbx.port_publish(&sb("n"), "127.0.0.1", None, 0).await.is_err());
                assert!(fake.log().iter().all(|c| c == "--version"), "{:?}", fake.log());
            })),
            ("the_assigned_port_is_read_out_of_what_sbx_said", Box::pin(async {
                assert_eq!(assigned_host_port("[{\"host_port\":5,\"sandbox_port\":3000}]", "127.0.0.1", 3000), Some(5));
                assert_eq!(assigned_host_port("warning: x\nhttp://127.0.0.1:61000 → sandbox 3000", "127.0.0.1", 3000), Some(61000));
                assert_eq!(assigned_host_port("done", "127.0.0.1", 3000), None);
                assert_eq!(unpublish_spec_054("127.0.0.1:49152:3000"), "49152:3000");
                assert_eq!(unpublish_spec_054("127.0.0.1:49152:3000/tcp4"), "49152:3000");
                assert_eq!(unpublish_spec_054("127.0.0.1:49152:3000/tcp"), "127.0.0.1:49152:3000/tcp");
                assert_eq!(unpublish_spec_054("127.0.0.2:4200:3000"), "127.0.0.2:4200:3000");
                assert_eq!(unpublish_spec_054("4200:3000"), "4200:3000");
                assert_eq!(assigned_host_port("127.0.0.2:5 -> 3000", "127.0.0.1", 3000), None, "another loopback's mapping is not this one");
                assert_eq!(assigned_host_port(r#"[{"host_ip":"127.0.0.2","host_port":5,"sandbox_port":3000}]"#, "127.0.0.1", 3000), None);
                assert_eq!(assigned_host_port(r#"{"error":"x"}"#, "127.0.0.1", 3000), None, "an unknown shape is no port, not an error");
            })),
        ]).await;
    }

    #[tokio::test]
    async fn inspect_keeps_the_mcp_mode_when_sbx_gives_one() {
        let fake = Fake::new(|a| match a[1].as_str() {
            "new" => Output::ok(r#"{"name":"new","kits":[],"created_version":"v0.54.0","mcp":{"mode":"static","servers":[{"name":"github"}]}}"#),
            _ => Output::ok(r#"{"name":"old","kits":[],"created_version":"v0.53.0"}"#),
        });
        let sbx = Sbx::new(fake.clone());
        let new = sbx.inspect(&sb("new")).await.unwrap().mcp.unwrap();
        assert_eq!((new.mode.as_str(), new.servers.as_slice()), ("static", &["github".to_string()][..]));
        assert_eq!(sbx.inspect(&sb("old")).await.unwrap().mcp, None);
        assert_eq!(fake.log()[0], "inspect new --format json");
    }

    #[test]
    fn denied_hosts_are_read_off_the_lines_that_say_so() {
        let said = "installing kit sbxw:agent-skills v1.2.3\n\
                    npm ERR! request to https://registry.npmjs.org/foo failed\n\
                    Network denials during installation:\n\
                    \x20 - registry.npmjs.org:443 (blocked by network policy)\n\
                    \x20 - \"github.com\" denied, rule default-deny-all\n\
                    Blocked by network policy: domain objects.githubusercontent.com\n\
                    blocked: registry.npmjs.org again, see policy.json, sbx 0.54.0\n\
                    blocked --sandbox=x.y rm -rf\n";
        assert_eq!(denied_hosts(said), ["registry.npmjs.org", "github.com", "objects.githubusercontent.com"]);
        assert!(denied_hosts("all good: registry.npmjs.org").is_empty(), "a host on a line that denies nothing");
    }

    #[tokio::test]
    async fn a_failed_kit_install_keeps_sbx_words_and_the_denied_hosts() {
        let fake = Fake::new(|a| match a[0].as_str() {
            // Streamed: the fake hands stdout to the line sink, as sbx's progress.
            "create" => Output { code: Some(1), stdout: b"pulling 100%\nkit sbxw:codemap: startup command failed (exit 1): npm install\ndenied: registry.npmjs.org:443\n".to_vec(), stderr: vec![] },
            _ => Output::fail(1, "kit add: install failed\nblocked by network policy: pypi.org, files.pythonhosted.org\n"),
        });
        let sbx = Sbx::new(fake.clone());
        let e = sbx.create(&sb("n"), &CreateOpts { workspace: "/w".into(), ..Default::default() }, None).await.unwrap_err();
        let e = e.context("creating 'n'");
        let f = e.downcast_ref::<SbxFailure>().expect("typed through a context");
        assert_eq!(f.denied, ["registry.npmjs.org"]);
        assert!(f.message.contains("startup command failed") && format!("{e:#}").contains("denied: registry.npmjs.org:443"), "sbx's words, unchanged: {e:#}");
        let e = sbx.kit_add(&sb("n"), "sbxw:k").await.unwrap_err();
        assert_eq!(e.downcast_ref::<SbxFailure>().unwrap().denied, ["pypi.org", "files.pythonhosted.org"]);
        assert!(format!("{e:#}").starts_with("`sbx kit add n sbxw:k` exited with exit status 1:"), "{e:#}");
    }

    #[tokio::test]
    async fn blocked_hosts_since_an_install_began_come_from_the_policy_log() {
        let fake = Fake::new(|_| Output::ok(r#"{"allowed":[],"blocked":[
            {"host":"old.example.com:443","rule":"default-deny-all","reason":"no matching allow rule","count":1,"last_seen":"2026-11-01T09:00:00Z"},
            {"host":"pypi.org:443","rule":"default-deny-all","reason":"no matching allow rule","count":4,"last_seen":"2026-11-23T10:00:05Z"}]}"#));
        let b = Sbx::new(fake.clone()).blocked_since(&sb("n"), "2026-11-23T10:00:00Z").await;
        assert_eq!(b.iter().map(|b| b.resource.as_str()).collect::<Vec<_>>(), ["pypi.org"]);
        assert_eq!(fake.log(), ["policy log n --format json"]);
    }

    #[tokio::test]
    async fn policy_check_names_the_rule_on_0_54_only() {
        let fake = Fake::new(|a| match a[0].as_str() {
            "--version" => Output::ok("sbx version 0.54.0"),
            _ => Output::ok("ALLOWED pypi.org:443 by rule b-12 (allow network pypi.org, sandbox n)\n"),
        });
        let sbx = Sbx::new(fake.clone());
        let c = sbx.policy_check(Some(&sb("n")), "pypi.org:443").await.unwrap();
        assert_eq!((c.allowed, c.rule.as_deref()), (Some(true), Some("b-12")));
        assert_eq!(fake.log()[1], "policy check network --sandbox n pypi.org:443");
        for bad in ["--force", "a b", "pypi.org:x:1", "", "*.org"] {
            assert!(sbx.policy_check(None, bad).await.is_err(), "{bad:?}");
        }
        assert_eq!(fake.log().len(), 2, "a bad target never reaches sbx");
        let old = Sbx::new(Fake::new(|_| Output::ok("sbx version 0.53.1")));
        assert!(format!("{:#}", old.policy_check(None, "pypi.org").await.unwrap_err()).contains("0.54"));
    }

    #[test]
    fn a_policy_check_answer_is_read_as_json_or_text() {
        let j = parse_policy_check(r#"{"target":"x.com:443","decision":"allow","rule":{"id":"r-1","name":"balanced: x.com"}}"#);
        assert_eq!((j.allowed, j.rule.as_deref()), (Some(true), Some("balanced: x.com")));
        let j = parse_policy_check(r#"{"allowed":false,"rule_id":"default-deny-all"}"#);
        assert_eq!((j.allowed, j.rule.as_deref()), (Some(false), Some("default-deny-all")));
        let t = parse_policy_check("x.com: blocked (rule: default-deny-all)");
        assert_eq!((t.allowed, t.rule.as_deref()), (Some(false), Some("default-deny-all")));
        let t = parse_policy_check("something else");
        assert_eq!((t.allowed, t.rule, t.raw.as_str()), (None, None, "something else"), "kept as printed");
    }

    #[tokio::test]
    async fn each_call_in_a_scope_is_timed_by_subcommand_and_none_of_its_arguments() {
        let fake = Fake::new(|a| match a.first().map(String::as_str) {
            Some("ls") => Output::ok("[]"),
            Some("policy") => Output::fail(1, "nope"),
            _ => Output::ok(""),
        });
        let sbx = Sbx::new(fake);
        let rec = timing::Recorder::new(std::time::Instant::now());
        rec.scope(async {
            sbx.ls().await;
            let _ = sbx.policy("allow", Some(&sb("secretname")), "token-abc.example").await;
            sbx.secret_set("anthropic", "sk-123", None).await.unwrap();
            sbx.create(&sb("secretname"), &CreateOpts { env: vec!["API_TOKEN=xyz".into()], ..Default::default() }, None).await.unwrap();
        })
        .await;
        // Outside the scope: not kept.
        sbx.ls().await;
        let calls = rec.calls();
        let classes: Vec<(&str, bool)> = calls.iter().map(|c| (c.class.as_str(), c.ok)).collect();
        assert_eq!(classes, [("ls", true), ("policy allow", false), ("secret set", true), ("create", true)]);
        let text = serde_json::to_string(&calls).unwrap();
        for secret in ["secretname", "token-abc", "sk-123", "xyz", "anthropic"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert_eq!(rec.count_since("ls", 0), 1);
    }

    #[test]
    fn an_mcp_add_is_shown_whole_with_its_headers_quoted() {
        let a = s(&[
            "mcp", "add", "github", "--url=https://api.githubcopilot.com/mcp",
            "--header=Authorization: Bearer ${api-key}", "--header=X-Org: ${org}",
            "--client-id=Iv1.abc", "--skip-auth",
        ]);
        assert_eq!(
            display_command(&a),
            "mcp add github --url=https://api.githubcopilot.com/mcp --header='Authorization: Bearer ${api-key}' \
             --header='X-Org: ${org}' --client-id=Iv1.abc --skip-auth"
        );
    }

    #[test]
    fn a_header_that_is_not_a_template_shows_its_name_only() {
        let a = s(&["mcp", "add", "x", "--header=Authorization: Bearer ghp_literal", "--header", "X-Key: sk-1", "--header", "X-T: ${t}"]);
        let shown = display_command(&a);
        assert_eq!(shown, "mcp add x --header='Authorization: …' --header 'X-Key: …' --header 'X-T: ${t}'");
        assert!(!shown.contains("ghp_literal") && !shown.contains("sk-1"), "{shown}");
    }

    #[test]
    fn an_environment_value_is_hidden_and_the_inner_command_bounded() {
        let script = "x".repeat(200);
        let a = s(&["exec", "-e", "TOKEN=sk-123", "--env=K=v2", "--env-arg", "p=s3", "-it", "n", "--", "node", "-e", &script]);
        let shown = display_command(&a);
        assert!(shown.starts_with("exec -e TOKEN=… --env=K=… --env-arg p=… -it n -- node -e xxx"), "{shown}");
        assert!(!shown.contains("sk-123") && !shown.contains("v2") && !shown.contains("s3"), "{shown}");
        let inner = shown.split_once(" -- ").unwrap().1;
        assert_eq!(inner.chars().count(), INNER_SHOWN_LIMIT + 1, "{inner}");
        assert!(inner.ends_with('…'));
        // A name with no value (`secret set-custom --env API_KEY`) stays.
        assert_eq!(display_command(&s(&["secret", "set-custom", "--env", "API_KEY", "--value-stdin"])), "secret set-custom --env API_KEY --value-stdin");
        // `run`'s agent flags after `--` are shown, being short.
        assert_eq!(display_command(&attach_args(&sb("n"), &["A=1".into()], &[], "", &["--chrome"])), "run --name n -e A=… -- --chrome");
    }

    #[test]
    fn a_very_long_command_is_bounded_on_a_character() {
        let long: Vec<String> = (0..400).map(|i| format!("é{i}")).collect();
        let shown = display_command(&long);
        assert_eq!(shown.chars().count(), COMMAND_SHOWN_LIMIT + 1);
        assert!(shown.ends_with('…') && shown.starts_with("'é0' 'é1' 'é2'"), "{shown}");
    }

    #[test]
    fn quotes_and_control_characters_are_rendered_safely() {
        assert_eq!(display_command(&s(&["template", "save", "n", "it's"])), r"template save n 'it'\''s'");
        assert_eq!(display_command(&s(&["create", "claude", "/a b", "--name", "n", ""])), "create claude '/a b' --name n ''");
        assert_eq!(display_command(&s(&["policy", "ls", "a;rm -rf ~", "$HOME", "`x`"])), "policy ls 'a;rm -rf ~' '$HOME' '`x`'");
        let shown = display_command(&s(&["kit", "add", "n", "a\nb\x1b[31m'\u{202e}"]));
        assert_eq!(shown, r"kit add n $'a\nb\x1b[31m\'\u202e'");
        assert!(!shown.chars().any(is_hidden), "{shown:?}");
        assert_eq!(display_command(&s(&["create", "--mount", "~/x:/x"])), "create --mount '~/x:/x'");
    }

    #[test]
    fn the_error_names_the_whole_command_and_classifiers_read_sbx_alone() {
        let a = s(&["mcp", "add", "confirm", "--url=https://h/mcp", "--client-id=id", "--skip-auth", "--force"]);
        let e = command_error(&a, &Output::fail(1, "boom"));
        assert_eq!(format!("{e:#}"), "`sbx mcp add confirm --url=https://h/mcp --client-id=id --skip-auth --force` exited with exit status 1:\nboom");
        let e = e.context("adding 'confirm'");
        assert_eq!(sbx_said(&e), "exited with exit status 1:\nboom");
        assert!(!wants_confirmation(&sbx_said(&e)));
        let quiet = command_error(&s(&["ls"]), &Output { code: None, stdout: vec![], stderr: vec![] });
        assert_eq!(format!("{quiet:#}"), "`sbx ls` exited with a signal");
        assert_eq!(sbx_said(&anyhow!("not sbx's")), "not sbx's");
    }

    #[tokio::test]
    async fn a_name_that_reads_like_a_prompt_is_not_one() {
        // A sandbox `running`, a template `stop-me`, a server and a secret
        // service `confirm`: their names are in argv, not in what sbx said.
        let fake = Fake::new(|_| Output::fail(1, "disk full"));
        let sbx = Sbx::new(fake.clone());
        assert!(sbx.template_save(&sb("running"), "stop-me").await.is_err());
        assert!(sbx.template_rm("confirm-force").await.is_err());
        assert!(sbx.mcp_rm("confirm").await.is_err());
        assert!(sbx.secret_set("confirm", "v", Some(&sb("not-a-terminal"))).await.is_err());
        assert!(sbx.secret_set_command("confirm", "gh auth token --force").await.is_err());
        let log = fake.log();
        assert_eq!(log.len(), 5, "no retry, no stop: {log:?}");
        assert!(log.iter().all(|l| !l.starts_with("stop")), "{log:?}");
    }
}
