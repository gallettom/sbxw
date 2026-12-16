//! The shell scripts sbxw runs inside a sandbox for threads and code maps.
//!
//! Every variable part — workspace, thread name, prompt, model, sandbox name,
//! port — is a **positional argument** (`$1`…), never spliced into script
//! text: names arrive from HTTP paths and WebSocket queries, a lens brief is a
//! sentence a human typed, and nothing downstream would notice if one of them
//! became a command.

use sbxw_core::{Effort, ModelId, SandboxName, ThreadName};

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// `sbx exec` refuses an empty argv element ("cmd element N is empty"), and a
/// thread's workspace, prompt or model is often empty. So the thread scripts'
/// positional values go in behind a `=` (`pos`), and this, first in each
/// script, takes it off again: `$1`… are the values as given, empty included.
macro_rules! unwrap_args {
    () => {
        r#"
        for a do set -- "$@" "${a#=}"; shift; done"#
    };
}

/// One positional value of a thread script, wrapped for `unwrap_args!`.
fn pos(value: &str) -> String {
    format!("={value}")
}

/// `node - =<request>`: the ticket sync script, piped on stdin, with its one
/// argument (the request as JSON) in the `=value` form, since sbx refuses an
/// empty argument. The script strips the `=`.
pub fn tracker_args(request: &str) -> Vec<String> {
    vec!["node".into(), "-".into(), pos(request)]
}

/// Shell function `sbxw_effort <level> <thread>`: prints `<level>` back when
/// this sandbox's `claude` takes `--effort` (its `--help` lists it), else
/// says on stderr, in the pane, that the thread starts on Claude Code's
/// default effort, and prints nothing. An older Claude Code refuses an
/// unknown option and exits, which would leave a pane that died at once.
/// Claude Code itself takes a level it does not know with a warning, on its
/// default effort, so a level is never a reason not to start.
macro_rules! effort_fn {
    () => {
        r#"
        sbxw_effort() {
            [ -n "$1" ] || return 0
            if claude --help 2>/dev/null | grep -q -e '--effort'; then
                printf '%s' "$1"
            else
                printf '\033[33m[sbxw] this Claude Code has no --effort option (update Claude Code in the sandbox): %s starts on its default effort, not %s.\033[0m\r\n' "$2" "$1" >&2
            fi
        }"#
    };
}

/// Shell function `sbxw_conv_model <transcript> <model> <served> <thread>`:
/// prints the model a conversation is resumed on. A conversation keeps the
/// model it last ran on: the model of the last assistant entry of its
/// transcript (its tail, the main conversation's only), which a `/model`
/// typed in the session changes and a new default in sbxw.toml must not. A
/// switch in the middle of a conversation restarts its prompt cache, and
/// most models cannot read another's thinking. `<model>`, what sbxw would
/// start the thread on, is printed instead when the transcript names no
/// model, or when `<served>` (the ids the API serves, space-separated; empty:
/// not known) lacks the conversation's: a retired model would leave a pane
/// that dies at once. Either change is said on stderr, in the pane.
macro_rules! conv_model_fn {
    () => {
        r#"
        sbxw_conv_model() {
            m=$(node -e '
                const fs = require("fs");
                try {
                    const fd = fs.openSync(process.argv[1], "r");
                    const size = fs.fstatSync(fd).size, len = Math.min(size, 4 << 20);
                    const buf = Buffer.alloc(len);
                    fs.readSync(fd, buf, 0, len, size - len);
                    const lines = buf.toString("utf8").split("\n");
                    for (let i = lines.length - 1; i >= 0; i--) {
                        if (!lines[i].includes("assistant")) continue;
                        let e;
                        try { e = JSON.parse(lines[i]); } catch (x) { continue; }
                        if (!e || e.type !== "assistant" || e.isSidechain || e.isApiErrorMessage) continue;
                        const id = e.message && e.message.model;
                        if (typeof id === "string" && /^[a-z0-9][a-z0-9.-]{0,63}$/.test(id)) { console.log(id); break; }
                    }
                } catch (x) {}
            ' "$1" 2>/dev/null)
            if [ -z "$m" ] || [ "$m" = "$2" ]; then
                printf '%s' "$2"
                return 0
            fi
            if [ -n "$3" ]; then
                case " $3 " in
                    *" $m "*) ;;
                    *)
                        printf '\033[33m[sbxw] the conversation of thread %s ran on %s, which is no longer served: it resumes on %s.\033[0m\r\n' "$4" "$m" "${2:-the default model}" >&2
                        printf '%s' "$2"
                        return 0
                        ;;
                esac
            fi
            printf '\033[2m[sbxw] thread %s keeps the model of its conversation, %s (not %s)\033[0m\r\n' "$4" "$m" "${2:-the default model}" >&2
            printf '%s' "$m"
        }"#
    };
}

/// Shell function `sbxw_no_repo`: why the current directory cannot hold a
/// thread, and the repos under it (a workspace is often a folder of repos; the
/// fix is to pick one, `repo=` on the thread's socket). One line, no colour:
/// each script frames it its own way.
macro_rules! no_repo_fn {
    () => {
        r#"
        sbxw_no_repo() {
            found=$(find . -maxdepth 3 -name .git -not -path '*/.sbxw-worktrees/*' -not -path '*/node_modules/*' 2>/dev/null \
                | sed -e 's|^\./||' -e 's|/\.git$||' | sort | tr '\n' ' ')
            if [ -n "$found" ]; then
                printf '%s is not a git repository - pick a repo for this thread. Repos under it: %s' "$PWD" "${found% }"
            else
                printf '%s is not a git repository, and none was found under it: a thread needs one for its worktree.' "$PWD"
            fi
        }"#
    };
}

/// Shell function `sbxw_worktree <root> <key> <shared>`: make sure the
/// worktree `<root>/.sbxw-worktrees/<key>` exists, on branch `sbxw/<key>`
/// (made from `HEAD` when it does not exist yet), and set `wt` to it. On a
/// failure it returns 1 with the reason in `sbxw_err`, one line.
///
/// * `.sbxw-worktrees/` goes in the repo's `info/exclude`, not `.gitignore`:
///   hiding sbxw's bookkeeping must not be a change someone has to commit.
/// * `<shared>` = 1 for a shared plan's worktree, which its threads all ask
///   for at once: one makes it, under a lock in the git dir.
/// * `.sbxw-worktrees` is made before `git worktree add`, so a root the agent
///   cannot write is said in plain words rather than as git's "could not
///   create leading directories". Nothing tries harder: not `sudo` (the
///   sandbox gives it for installing packages, not for writing the person's
///   repository), not a folder elsewhere. A workspace root the agent cannot
///   write is most often one the sandbox did not mount at all (only some of
///   its folders are), and a worktree made there or anywhere else outside the
///   mounted repository would live in the container only: the host's git
///   would not see it (the worktree graph, `git worktree prune` there) and
///   the sandbox's removal would take the thread's uncommitted work with it.
///   When `.git` sits on another filesystem than the root, the reason says
///   so: that is the mark of such a partial mount, read, not guessed.
macro_rules! worktree_fn {
    () => {
        r#"
        sbxw_worktree() {
            local root="$1" key="$2" shared="$3" wtd="$1/.sbxw-worktrees" ex out who owner note=""
            wt="$wtd/$key"; sbxw_err=""
            [ -d "$wt" ] && return 0
            if [ "$shared" = 1 ] && command -v flock >/dev/null; then
                exec 9>"$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)/sbxw-$key.lock"
                flock -w 60 9
            fi
            if [ -d "$wt" ]; then exec 9>&-; return 0; fi
            if ! mkdir -p "$wtd" 2>/dev/null || [ ! -w "$wtd" ]; then
                who=$(id -un 2>/dev/null || id -u); owner=$(stat -c %U "$root" 2>/dev/null || echo unknown)
                if [ -e "$root/.git" ] && [ "$(stat -c %d "$root" 2>/dev/null)" != "$(stat -c %d "$root/.git" 2>/dev/null)" ]; then
                    note=" $root/.git is mounted separately from $root itself, so this sandbox most likely mounts only some of the workspace's folders, not the workspace."
                fi
                sbxw_err="cannot create $wtd: $root is not writable by $who in this sandbox (owner $owner).$note A thread's worktree has to be made there: give the sandbox the whole repository, writable, then open the thread again."
                exec 9>&-; return 1
            fi
            ex=$(git -C "$root" rev-parse --git-path info/exclude)
            case "$ex" in /*) ;; *) ex="$root/$ex" ;; esac
            mkdir -p "$(dirname "$ex")"
            grep -qxF '/.sbxw-worktrees/' "$ex" 2>/dev/null || printf '/.sbxw-worktrees/\n' >> "$ex"
            if git -C "$root" show-ref --verify --quiet "refs/heads/sbxw/$key"; then
                out=$(git -C "$root" worktree add "$wt" "sbxw/$key" 2>&1)
            else
                out=$(git -C "$root" worktree add -b "sbxw/$key" "$wt" 2>&1)
            fi
            if [ $? -ne 0 ]; then
                sbxw_err="git worktree add $wt failed: $(printf '%s' "$out" | grep -v '^Preparing' | tail -n 1)"
                exec 9>&-; return 1
            fi
            exec 9>&-
            return 0
        }"#
    };
}

/// Shell function `sbxw_merge_check <root> <git-common-dir> <branch>`: may
/// `<branch>` be merged into the main checkout `<root>` as it stands? On a
/// refusal it prints the `error=` line and returns 1. Otherwise it sets
/// `absent_n` (tracked files missing from the working tree, untouched by the
/// merge) and `edits_n` (unstaged edits, untouched by the merge). The rules
/// are `THREAD_MERGE_SCRIPT`'s; the plan dialog's count of uncommitted work
/// (`CHECKOUT_STATE_SCRIPT`) classifies the same way.
macro_rules! merge_check_fn {
    () => {
        r#"
        sbxw_names() { # the first 5 of "$@", space-separated, then "and N more"
            local out="" n=0
            for p do n=$((n + 1)); [ "$n" -le 5 ] && out="$out${out:+, }$p"; done
            [ "$n" -gt 5 ] && out="$out and $((n - 5)) more"
            printf '%s' "$out"
        }
        sbxw_merge_check() {
            local root="$1" common="$2" br="$3" f p st mb
            for f in MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD rebase-merge rebase-apply; do
                if [ -e "$common/$f" ]; then
                    echo "error=the main checkout of $root is in the middle of a merge, rebase, cherry-pick or revert ($f): finish or abort it there first"
                    return 1
                fi
            done
            local -a unmerged=() staged=() edits=() absent=() hit_edits=() hit_absent=()
            while IFS= read -r -d '' p; do unmerged+=("$p"); done < <(git -C "$root" diff --name-only -z --diff-filter=U)
            if [ "${#unmerged[@]}" -gt 0 ]; then
                echo "error=the main checkout of $root has unresolved conflicts ($(sbxw_names "${unmerged[@]}")): resolve them there first"
                return 1
            fi
            local -A touched=()
            if mb=$(git -C "$root" merge-base HEAD "$br" 2>/dev/null); then
                while IFS= read -r -d '' p; do touched[$p]=1; done < <(git -C "$root" diff --name-only -z --no-renames "$mb" "$br" --)
            else
                while IFS= read -r -d '' p; do touched[$p]=1; done < <(git -C "$root" ls-tree -r -z --name-only "$br")
            fi
            while IFS= read -r -d '' p; do staged+=("$p"); done < <(git -C "$root" diff --cached --name-only -z --no-renames)
            while IFS= read -r -d '' st && IFS= read -r -d '' p; do
                if [ "$st" = D ]; then
                    if [ -n "${touched[$p]:-}" ]; then hit_absent+=("$p"); else absent+=("$p"); fi
                else
                    if [ -n "${touched[$p]:-}" ]; then hit_edits+=("$p"); else edits+=("$p"); fi
                fi
            done < <(git -C "$root" diff --name-status -z --no-renames)
            if [ "${#hit_absent[@]}" -gt 0 ]; then
                echo "error=${#hit_absent[@]} file(s) this merge changes are missing from the main checkout of $root in this sandbox ($(sbxw_names "${hit_absent[@]}")). The repository is most likely only partly mounted here: do this merge where the whole repository is present. Do not commit these as deletions: that would delete real files."
                return 1
            fi
            if [ "${#staged[@]}" -gt 0 ]; then
                echo "error=the main checkout of $root has ${#staged[@]} staged change(s) ($(sbxw_names "${staged[@]}")), and git will not merge into an index that differs from HEAD: commit or unstage those first"
                return 1
            fi
            if [ "${#hit_edits[@]}" -gt 0 ]; then
                echo "error=the main checkout of $root has uncommitted changes to ${#hit_edits[@]} file(s) this merge changes ($(sbxw_names "${hit_edits[@]}")): commit or stash those files first"
                return 1
            fi
            absent_n=${#absent[@]}
            edits_n=${#edits[@]}
            return 0
        }"#
    };
}

/// Argv for a *thread*: a second Claude session in `name`, in its own git
/// worktree `<repo>/.sbxw-worktrees/<thread>` on branch `sbxw/<thread>` — two
/// agents in one working tree overwrite each other's files and mix their
/// changes into one unreviewable diff. The worktree outlives the session
/// (reopening lands back in it, on its branch, uncommitted work included);
/// removing it is left to a person, since it can hold uncommitted work.
///
/// * The worktree is made by `sbxw_worktree` (see `worktree_fn!`), which the
///   daemon has already run once through `THREAD_PREPARE_SCRIPT`.
/// * `sbx exec`, not `sbx run`: `run` attaches *the* agent, so a second one
///   would be that same session. The permission flag is the one sbx gives the
///   agent it starts: a thread is exactly as trusted as the pane beside it.
///   `bash -lc` is a login shell, for `claude` on PATH (see `codemap_run_args`).
/// * A thread has at most one live session. `mode` says whether this is its
///   first start ([`StartMode::New`]) or a reopen ([`StartMode::Reopen`]):
///   its pane after the daemon or the sandbox restarted, which ends every
///   terminal sbxw held but not always the session behind it (`sbx exec`'s
///   process outlives its client). A session of the thread still running
///   with no pane is stopped first; a reopen then resumes that conversation,
///   or the thread's last one in the worktree (`claude --resume <id>`, read
///   from Claude Code's session registry by the thread's name and worktree;
///   `--continue` for a split thread whose conversation predates that), and
///   only failing both starts fresh with `prompt`: the plan's goal, said as
///   a restart. A thread never comes back blank when its plan has a goal.
/// * `SBXW_THREAD` names the thread to everything the session starts; the
///   relay MCP server reads it to know it serves a thread, not the main
///   session (the one that can lead). `prompt`, when given, is the session's
///   first message — an approved plan's briefing.
/// * `--name` makes the thread's name its address in Claude Code's own
///   messaging between sessions (the lead's `SendMessage` to `api-auth`; sbxw
///   is not on that path). Without it the session gets a name derived from its
///   folder (`api-auth-5e`) or from its first prompt, which a lead cannot predict.
/// * The worktree is marked trusted in `.claude.json` before `claude` starts,
///   as `Tooling::trust_workspace` does for the workspace: Claude Code does
///   not extend a folder's trust to the folders under it, so a new worktree
///   would open on the trust dialog instead of on its briefing.
/// * `claude.model`, when given, is passed as `claude --model` on a fresh
///   start; empty leaves the sandbox's default (`ANTHROPIC_DEFAULT_MODEL`)
///   in charge. A resumed conversation (`--resume`, `--continue`) keeps the
///   model it last ran on instead, read from its transcript
///   (`sbxw_conv_model`): `claude.model` only when the transcript names
///   none or `claude.served` lacks it. `claude.effort` is passed as
///   `--effort`, but only if this Claude Code lists the flag in its `--help`:
///   an older one would refuse the unknown option and the session would die
///   at once, so it starts on its default effort instead, and says so.
/// * `team`, for a thread of a shared plan (Team mode), is that plan: the
///   session opens in the plan's one worktree, `.sbxw-worktrees/team-<plan>`
///   on branch `sbxw/team-<plan>`, made under a lock by whichever thread
///   starts first (they all start at once), with `SBXW_TEAM=shared` and
///   `SBXW_TEAM_PLAN=<plan>` set. Such a thread never `--continue`s: all
///   share the cwd transcripts are filed under, so "its last conversation"
///   could be another thread's. It resumes by session id only.
/// * Workspace, thread name, prompt, model, plan, mode, effort and the served models are positional (`$1`–`$9`),
///   never script text: the thread name comes from a WebSocket query parameter.
pub fn thread_run_args(
    name: &SandboxName,
    workspace: &str,
    thread: &ThreadName,
    prompt: &str,
    claude: &ClaudeFlags,
    team: Option<&Team>,
    mode: StartMode,
) -> Vec<String> {
    const SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), worktree_fn!(), effort_fn!(), conv_model_fn!(), r#"
        [ -n "$1" ] && cd "$1" 2>/dev/null
        if ! root=$(git rev-parse --show-toplevel 2>/dev/null); then
            printf '\033[31m[sbxw] %s\033[0m\r\n' "$(sbxw_no_repo)"
            exit 1
        fi
        key="${5:-$2}"
        if ! sbxw_worktree "$root" "$key" "$([ -n "$5" ] && echo 1)"; then
            printf '\033[31m[sbxw] %s\033[0m\r\n' "$sbxw_err"
            exit 1
        fi
        printf '\033[2m[sbxw] thread %s - worktree %s, branch sbxw/%s\033[0m\r\n' "$2" "$wt" "$key"
        export SBXW_THREAD="$2"
        if [ -n "$5" ]; then
            export SBXW_TEAM=shared SBXW_TEAM_PLAN="$6"
        fi
        cd "$wt" || exit 1
        # Trusted, or the session stops on "Do you trust this folder?" before
        # its briefing: a worktree is a folder Claude Code has never seen, and
        # sitting under the trusted workspace does not count. Keyed by the cwd
        # as Node sees it, which is what Claude Code looks up. Written to a
        # copy renamed over the original, its mode kept, and only the first
        # time; an unreadable file is left alone rather than replaced.
        node -e '
            const fs = require("fs"), p = process.argv[1], w = process.cwd();
            let d, st;
            try { st = fs.statSync(p); d = JSON.parse(fs.readFileSync(p, "utf8")); } catch (e) { process.exit(0); }
            const was = (d.projects || {})[w];
            if (was && was.hasTrustDialogAccepted) process.exit(0);
            d.projects = d.projects || {};
            d.projects[w] = Object.assign({}, was, { hasTrustDialogAccepted: true });
            const t = p + ".sbxw-" + process.pid;
            fs.writeFileSync(t, JSON.stringify(d, null, 2), { mode: st.mode & 0o777 });
            fs.renameSync(t, p);
        ' "${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json" 2>/dev/null
        # At most one live session per thread. A session sbxw started earlier
        # can still be running in the sandbox with no pane: `sbx exec`'s
        # process outlives its client, so a daemon restart leaves it working
        # unseen. It is found in Claude Code's registry of sessions (this
        # thread's name, this worktree, a live pid whose environment says
        # SBXW_THREAD is this thread), stopped, and its conversation resumed
        # here, rather than a second session started beside it on the same
        # files. Otherwise, reopened: the thread's last conversation in this
        # worktree, by its id (a shared worktree holds every thread's), and
        # only failing that a fresh start with the goal sbxw passed.
        effort=$(sbxw_effort "$8" "$2")
        cfg="${CLAUDE_CONFIG_DIR:-$HOME/.claude}"
        tr="$cfg/projects/$(printf '%s' "$wt" | sed 's/[^A-Za-z0-9]/-/g')"
        set -- "$@" $(node -e '
            const fs = require("fs"), path = require("path");
            const [dir, name, cwd] = process.argv.slice(1);
            let all = [];
            try {
                all = fs.readdirSync(dir).filter((f) => /^[0-9]+\.json$/.test(f)).map((f) => {
                    try { return JSON.parse(fs.readFileSync(path.join(dir, f), "utf8")); } catch (e) { return null; }
                });
            } catch (e) {}
            const ours = all
                .filter((e) => e && e.name === name && e.cwd === cwd && Number.isInteger(e.pid))
                .filter((e) => typeof e.sessionId === "string" && /^[0-9a-f-]{8,64}$/.test(e.sessionId))
                .sort((a, b) => (b.startedAt || 0) - (a.startedAt || 0));
            // Live, and the very session sbxw started for this thread: its
            // environment says SBXW_THREAD=<thread> and its command line
            // carries --name <thread>. A pid the registry names but that is
            // now some other process fails both.
            const alive = (e) => {
                try { process.kill(e.pid, 0); } catch (x) { return false; }
                try {
                    const env = fs.readFileSync("/proc/" + e.pid + "/environ", "utf8").split("\0");
                    const argv = fs.readFileSync("/proc/" + e.pid + "/cmdline", "utf8").split("\0");
                    const named = argv.some((a, i) => a === "--name" && argv[i + 1] === name);
                    return env.includes("SBXW_THREAD=" + name) && named;
                } catch (x) { return false; }
            };
            const live = ours.find(alive);
            if (live) console.log("live " + live.pid + " " + live.sessionId);
            else if (ours[0]) console.log("last 0 " + ours[0].sessionId);
        ' "$cfg/sessions" "$2" "$wt" 2>/dev/null)
        found="${10:-}"; found_pid="${11:-}"; found_id="${12:-}"
        resume=""; resume_note=""
        if [ "$found" = live ]; then
            printf '\033[33m[sbxw] thread %s already has a session running in this sandbox (pid %s) that no pane shows (its terminal was lost, e.g. when the daemon restarted): stopping it so that one session works in this worktree.\033[0m\r\n' "$2" "$found_pid"
            kill -TERM "$found_pid" 2>/dev/null
            for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$found_pid" 2>/dev/null || break; sleep 1; done
            if kill -0 "$found_pid" 2>/dev/null; then
                kill -KILL "$found_pid" 2>/dev/null; sleep 1
            fi
            if kill -0 "$found_pid" 2>/dev/null && [ "$(cut -d' ' -f3 "/proc/$found_pid/stat" 2>/dev/null)" != Z ]; then
                printf '[31m[sbxw] the earlier session of thread %s (pid %s) did not stop: not starting a second one beside it. Stop it in the sandbox (kill -9 %s), then open the thread again.[0m
' "$2" "$found_pid" "$found_pid"
                exit 1
            fi
            if [ "$7" != new ]; then
                resume="$found_id"
                resume_note="[sbxw] Your session was stopped and resumed here by sbxw: its terminal was lost (the sbxw daemon restarted), and a second session must not work beside it. Whatever you were doing was interrupted: a command you were running was stopped, and the edits you had made are still on disk, uncommitted. Read git status and git diff in your worktree before going on, then carry on with your goal."
            fi
        elif [ "$found" = last ] && [ "$7" != new ] && [ -f "$tr/$found_id.jsonl" ]; then
            resume="$found_id"
        fi
        if [ -n "$resume" ]; then
            printf '\033[2m[sbxw] resuming its conversation (%s)\033[0m\r\n' "$resume"
            model=$(sbxw_conv_model "$tr/$resume.jsonl" "$4" "$9" "$2")
            exec claude --dangerously-skip-permissions --name "$2" ${model:+--model "$model"} ${effort:+--effort "$effort"} --resume "$resume" ${resume_note:+"$resume_note"}
        fi
        # A thread started before sbxw resumed by id: its last conversation
        # in its own worktree. Never in a shared one.
        if [ "$7" != new ] && [ -z "$5" ] && [ -z "$3" ] && ls "$tr"/*.jsonl >/dev/null 2>&1; then
            printf '\033[2m[sbxw] resuming its last conversation\033[0m\r\n'
            model=$(sbxw_conv_model "$(ls -t "$tr"/*.jsonl 2>/dev/null | head -n 1)" "$4" "$9" "$2")
            exec claude --dangerously-skip-permissions --name "$2" ${model:+--model "$model"} ${effort:+--effort "$effort"} --continue
        fi
        if [ "$7" != new ] && [ -n "$3" ]; then
            printf '\033[2m[sbxw] no conversation of thread %s to resume: starting it again with its goal\033[0m\r\n' "$2"
        fi
        exec claude --dangerously-skip-permissions --name "$2" ${4:+--model "$4"} ${effort:+--effort "$effort"} ${3:+"$3"}"#);
    let mut args = owned(&["exec", "-it", name.as_str(), "--", "bash", "-lc", SCRIPT, "sbxw-thread"]);
    let (model, effort) = claude.args();
    let (worktree, plan) = team.map_or(("", ""), |t| (t.worktree.as_str(), t.plan.as_str()));
    let served = claude.served_arg();
    args.extend([workspace, thread.as_str(), prompt, model, worktree, plan, mode.as_str(), effort, served.as_str()].map(pos));
    args
}

/// What a thread's `claude` is started with beyond its defaults: its model
/// (`--model`) and its reasoning effort (`--effort`). Typed, so only a
/// well-formed model id and one of [`Effort::ALL`] reach the command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaudeFlags {
    pub model: Option<ModelId>,
    pub effort: Option<Effort>,
    /// The models the API serves, when the daemon has that list: a resumed
    /// conversation keeps its own model unless this list lacks it
    /// (`sbxw_conv_model`). `None`: not known, the conversation's is kept.
    pub served: Option<Vec<ModelId>>,
}

impl ClaudeFlags {
    /// The two positional values, empty for "the default".
    fn args(&self) -> (&str, &'static str) {
        (self.model.as_ref().map_or("", ModelId::as_str), self.effort.map_or("", Effort::as_str))
    }

    /// [`Self::served`] as one positional value: the ids, space-separated
    /// (an id holds no space); empty for "not known".
    fn served_arg(&self) -> String {
        self.served.as_deref().unwrap_or_default().iter().map(ModelId::as_str).collect::<Vec<_>>().join(" ")
    }
}

/// How a thread's session is being started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartMode {
    /// Its first start for this plan (or a retry before it ever ran): a fresh
    /// conversation with `prompt` as its first message, whatever conversation
    /// the worktree holds from earlier.
    New,
    /// Opened again (its pane after a restart, a second open, a reopen after
    /// a failure): resume its conversation if it has one, and only failing
    /// that start fresh with `prompt`, the plan's goal said as a restart.
    Reopen,
}

impl StartMode {
    pub fn as_str(self) -> &'static str {
        match self {
            StartMode::New => "new",
            StartMode::Reopen => "reopen",
        }
    }
}

/// Make thread `$2`'s worktree (or, with `$3`, the shared plan worktree
/// `$3`) in the repo under `$1`, without starting anything: what the daemon
/// runs before a thread's session, so a failure (no repo, a root it cannot
/// write, `git worktree add` refusing) comes back as a reason it records on
/// the thread, not as a pane that printed it and died. Prints `worktree=`
/// and `ok=1`, or `error=`. The session's own script does the same again,
/// finding it made. Positional arguments, as in `thread_run_args`.
pub const THREAD_PREPARE_SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), worktree_fn!(), r#"
    [ -n "$1" ] && cd "$1" 2>/dev/null
    if ! root=$(git rev-parse --show-toplevel 2>/dev/null); then
        echo "error=$(sbxw_no_repo)"; exit 3
    fi
    if ! sbxw_worktree "$root" "${3:-$2}" "$([ -n "$3" ] && echo 1)"; then
        echo "error=$sbxw_err"; exit 4
    fi
    echo "worktree=$wt"
    echo ok=1"#);

/// Argv for `THREAD_PREPARE_SCRIPT`.
pub fn thread_prepare_args(name: &SandboxName, workspace: &str, thread: &ThreadName, team: Option<&Team>) -> Vec<String> {
    let mut args = owned(&["exec", name.as_str(), "--", "bash", "-lc", THREAD_PREPARE_SCRIPT, "sbxw-thread-prepare"]);
    let worktree = team.map_or("", |t| t.worktree.as_str());
    args.extend([workspace, thread.as_str(), worktree].map(pos));
    args
}

/// Argv for a session in the main checkout: another Claude beside the main
/// agent, in the workspace itself — no worktree, no branch. Two agents can
/// then overwrite each other's edits; the person chose that (a second
/// conversation about the same code), and the menu that offers it says so.
///
/// Like a thread, it runs through `sbx exec` under `SBXW_THREAD` and `--name`,
/// so its hooks are filed under its name, not read as the main agent's. It
/// never `--continue`s: it shares the main agent's cwd, so "its last
/// conversation" would be the main agent's. Workspace, name and model are
/// positional, as in `thread_run_args`.
pub fn same_worktree_run_args(name: &SandboxName, workspace: &str, thread: &ThreadName, claude: &ClaudeFlags) -> Vec<String> {
    const SCRIPT: &str = concat!(unwrap_args!(), effort_fn!(), r#"
        [ -n "$1" ] && cd "$1" 2>/dev/null
        printf '\033[2m[sbxw] session %s - same checkout as the main session (%s)\033[0m\r\n' "$2" "$PWD"
        export SBXW_THREAD="$2"
        effort=$(sbxw_effort "$4" "$2")
        exec claude --dangerously-skip-permissions --name "$2" ${3:+--model "$3"} ${effort:+--effort "$effort"}"#);
    let mut args = owned(&["exec", "-it", name.as_str(), "--", "bash", "-lc", SCRIPT, "sbxw-session"]);
    let (model, effort) = claude.args();
    args.extend([workspace, thread.as_str(), model, effort].map(pos));
    args
}

/// The shared plan a thread works under (Team mode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    /// Its plan's id: `SBXW_TEAM_PLAN`.
    pub plan: String,
    /// Its worktree's folder under `.sbxw-worktrees/`, and its branch after
    /// `sbxw/`: `team-<plan>`.
    pub worktree: ThreadName,
}

/// Where a thread stands, read before closing it: what closing would lose.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct ThreadStatus {
    /// Its worktree, as the sandbox sees it.
    pub worktree: String,
    /// Its branch, `sbxw/<thread>`.
    pub branch: String,
    /// The branch the main checkout is on — what "merged" is measured against.
    pub base: String,
    pub has_branch: bool,
    /// Files changed in the worktree and not committed: lost on close.
    pub dirty: u32,
    /// Commits on the thread's branch that `base` does not have: lost if the
    /// branch is deleted.
    pub ahead: u32,
}

/// One script for both questions about a thread's end — "what would closing
/// lose?" (`status`) and "close it" (`close`) — so the two can never disagree
/// about which worktree, branch and base they mean.
///
/// Closing stops every process working in the worktree (found by its cwd: the
/// thread's `claude`, its shells, a dev server it started), then removes the
/// worktree, then the branch if asked. Uncommitted work is refused unless
/// `discard` is set: the browser has asked by then, but the daemon does not
/// trust a click it did not see. Positional arguments, as in `thread_run_args`.
pub const THREAD_END_SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), r#"
    [ -n "$1" ] && cd "$1" 2>/dev/null
    if ! common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
        echo "error=$(sbxw_no_repo)"; exit 3
    fi
    root=$(dirname "$common")
    wt="$root/.sbxw-worktrees/$2"; br="sbxw/$2"
    base=$(git -C "$root" rev-parse --abbrev-ref HEAD)
    dirty=0; [ -d "$wt" ] && dirty=$(git -C "$wt" status --porcelain | wc -l | tr -d ' ')
    has_branch=0; ahead=0
    if git -C "$root" show-ref --verify --quiet "refs/heads/$br"; then
        has_branch=1; ahead=$(git -C "$root" rev-list --count "HEAD..$br")
    fi
    if [ "$3" = status ]; then
        printf 'worktree=%s\nbranch=%s\nbase=%s\nhas_branch=%s\ndirty=%s\nahead=%s\n' \
            "$wt" "$br" "$base" "$has_branch" "$dirty" "$ahead"
        exit 0
    fi
    if [ "$dirty" -gt 0 ] && [ "$4" != 1 ]; then
        echo "error=$wt has $dirty uncommitted file(s)"; exit 4
    fi
    for p in /proc/[0-9]*; do
        c=$(readlink "$p/cwd" 2>/dev/null) || continue
        pid=${p#/proc/}; [ "$pid" = $$ ] && continue
        case "$c" in "$wt"|"$wt"/*) kill "$pid" 2>/dev/null ;; esac
    done
    sleep 1
    if [ -d "$wt" ]; then
        git -C "$root" worktree remove --force "$wt" || { echo "error=could not remove $wt"; exit 5; }
    fi
    git -C "$root" worktree prune
    if [ "$5" = 1 ] && [ "$has_branch" = 1 ]; then
        git -C "$root" branch -D "$br" >/dev/null || { echo "error=could not delete $br"; exit 6; }
    fi
    echo ok=1"#);

/// Argv for a shell in thread `thread`'s worktree — what the Bash button opens
/// in a thread's pane; a shared plan's worktree for one of its threads.
/// Refuses rather than create the worktree: a shell is not how a thread is
/// started. Positional arguments, as in `thread_run_args`.
pub fn thread_bash_args(name: &SandboxName, workspace: &str, thread: &ThreadName, team: Option<&Team>) -> Vec<String> {
    const SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), r#"
        [ -n "$1" ] && cd "$1" 2>/dev/null
        if ! common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
            printf '\033[31m[sbxw] %s\033[0m\r\n' "$(sbxw_no_repo)"; exit 1
        fi
        wt="$(dirname "$common")/.sbxw-worktrees/${3:-$2}"
        if [ ! -d "$wt" ]; then
            printf '\033[31m[sbxw] thread %s has no worktree (%s) - open the thread first.\033[0m\r\n' "$2" "$wt"
            exit 1
        fi
        cd "$wt" && exec bash -l"#);
    let mut args = owned(&["exec", "-it", name.as_str(), "--", "bash", "-lc", SCRIPT, "sbxw-thread-bash"]);
    let worktree = team.map_or("", |t| t.worktree.as_str());
    args.extend([workspace, thread.as_str(), worktree].map(pos));
    args
}

/// Argv for `THREAD_END_SCRIPT`. `action` is `status` or `close`.
pub fn thread_end_args(
    name: &SandboxName,
    workspace: &str,
    thread: &ThreadName,
    action: &str,
    discard: bool,
    delete_branch: bool,
) -> Vec<String> {
    let flag = |b: bool| if b { "1" } else { "0" };
    let mut args: Vec<String> = owned(&[
        "exec",
        name.as_str(),
        "--",
        "bash",
        "-lc",
        THREAD_END_SCRIPT,
        "sbxw-thread-end",
    ]);
    args.extend([workspace, thread.as_str(), action, flag(discard), flag(delete_branch)].map(pos));
    args
}

/// Merge thread `$2`'s branch into the branch the main checkout of the repo
/// under `$1` is on — what a lead's proposed merge runs, one thread at a time
/// (the daemon's plan merge).
///
/// Refuses only what could harm the merge or the person's work, judged
/// against the paths the merge changes (`git diff --name-only` from the
/// merge base to the branch, renames as two paths):
///
/// * a merge, rebase, cherry-pick or revert under way, or unresolved
///   conflicts: the checkout is mid-operation;
/// * staged changes, anywhere: git itself refuses a merge whose index differs
///   from `HEAD` (they would be recorded in the merge commit);
/// * uncommitted edits to a path the merge changes, named: commit or stash
///   *those*;
/// * a path the merge changes that is missing from the working tree (an
///   unstaged deletion): most often a workspace only partly mounted in the
///   sandbox. The merge must then be done where the whole repository is.
///   Committing the "deletions" would delete real files, so it is never the
///   advice.
///
/// Everything else is left as it is: unstaged edits elsewhere stay in the
/// working tree, and tracked files absent from it (` D`) that the merge does
/// not touch stay absent and stay in the commit — a merge commit records the
/// index plus the merge, and the index still holds them. Their counts come
/// back as `edits=` and `absent=` so the result can say so.
///
/// Pinned (`$3`, `$4`, optional, given only by a merge approved from the
/// phone): `$3` is the full commit id the branch must point at and `$4` the
/// one the main checkout's branch must be on, checked immediately before the
/// merge; either moved is `error=changed: ...` (nothing merged), and the
/// merge then takes the commit `$3`, not whatever the branch name points at
/// a moment later. Without them (the desktop's and the web UI's merge) the
/// script is exactly what it was. A merge prints `head=` (the full id of
/// the new commit) so the next pinned merge in the same repo knows its base.
///
/// A failed merge is aborted (`git merge --abort`), so the checkout is as it
/// was, and the conflicting files are named. Prints `key=value` lines like
/// `THREAD_END_SCRIPT`: `commit=` on success, `error=` otherwise. Everything
/// variable is positional.
pub const THREAD_MERGE_SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), merge_check_fn!(), r#"
    [ -n "$1" ] && cd "$1" 2>/dev/null
    if ! common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
        echo "error=$(sbxw_no_repo)"; exit 3
    fi
    root=$(dirname "$common"); br="sbxw/$2"
    base=$(git -C "$root" rev-parse --abbrev-ref HEAD)
    if [ "$base" = HEAD ]; then
        echo "error=the main checkout of $root is on a detached HEAD"; exit 4
    fi
    if ! git -C "$root" show-ref --verify --quiet "refs/heads/$br"; then
        echo "error=there is no branch $br in $root"; exit 5
    fi
    sbxw_merge_check "$root" "$common" "$br" || exit 6
    what="$br"; how="--no-edit"
    if [ -n "$3" ]; then
        tip=$(git -C "$root" rev-parse --verify --quiet "refs/heads/$br^{commit}")
        if [ "$tip" != "$3" ]; then
            echo "error=changed: $br moved since it was approved"; exit 8
        fi
        if [ -n "$4" ] && [ "$(git -C "$root" rev-parse --verify --quiet HEAD^{commit})" != "$4" ]; then
            echo "error=changed: $base moved since the merge was approved"; exit 8
        fi
        what="$3"; how="-m"
    fi
    if [ "$how" = -m ]; then
        out=$(git -C "$root" merge --no-ff -m "Merge branch '$br'" "$what" 2>&1); merged=$?
    else
        out=$(git -C "$root" merge --no-ff --no-edit "$what" 2>&1); merged=$?
    fi
    if [ "$merged" = 0 ]; then
        echo "base=$base"
        echo "head=$(git -C "$root" rev-parse HEAD)"
        echo "commit=$(git -C "$root" rev-parse --short HEAD)"
        echo "absent=$absent_n"
        echo "edits=$edits_n"
        echo ok=1
        exit 0
    fi
    files=$(git -C "$root" diff --name-only --diff-filter=U | head -n 5 | tr '\n' ' ')
    git -C "$root" merge --abort >/dev/null 2>&1
    if [ -n "$files" ]; then
        echo "error=conflict in ${files% }"
    else
        echo "error=$(printf '%s' "$out" | tail -n 1)"
    fi
    exit 7"#);

/// Argv for `THREAD_MERGE_SCRIPT`.
pub fn thread_merge_args(name: &SandboxName, workspace: &str, thread: &ThreadName) -> Vec<String> {
    let mut args = owned(&["exec", name.as_str(), "--", "bash", "-lc", THREAD_MERGE_SCRIPT, "sbxw-thread-merge"]);
    args.extend([workspace, thread.as_str()].map(pos));
    args
}

/// Argv for `THREAD_MERGE_SCRIPT`, pinned: the branch must point at `tip`
/// and the main checkout at `base` when the merge runs, and `tip` is what is
/// merged. Only the phone's approved merge uses it.
pub fn thread_merge_pinned_args(name: &SandboxName, workspace: &str, thread: &ThreadName, tip: &str, base: &str) -> Vec<String> {
    let mut args = thread_merge_args(name, workspace, thread);
    args.extend([tip, base].map(pos));
    args
}

/// Git's identity for a merge commit sbxw makes, when the sandbox has none
/// configured: the person's own when set, else a plain sbxw one.
macro_rules! ci_identity {
    () => {
        r#"
        if ! git config user.email >/dev/null 2>&1; then
            export GIT_AUTHOR_NAME=sbxw GIT_AUTHOR_EMAIL=sbxw@localhost GIT_COMMITTER_NAME=sbxw GIT_COMMITTER_EMAIL=sbxw@localhost
        fi"#
    };
}

/// Build a split plan's CI branch, `sbxw/ci-$2`, in its scratch worktree
/// `.sbxw-worktrees/.ci-$2` of the repo under `$1` (a dot name, never a
/// thread's, excluded from git like the test queue's `.tests`): made again
/// from scratch every time, from the commit the main checkout's branch is on,
/// then `git merge --no-ff` of each thread branch `sbxw/$3…` in that order,
/// each at the tip it has now. The main checkout is never touched.
///
/// Prints `base_branch=` and `base=` (full id), then per thread
/// `merged=<thread> <tip> <merge commit>` or `skip=<thread> <why>` (its
/// branch is gone, or already in the base: nothing to merge), then `tip=`.
/// A conflict is aborted and printed as `conflict=<thread>` and `files=`
/// (five at most), exit 7; anything else that stops it is `error=`.
pub const CI_BUILD_SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), ci_identity!(), r#"
    [ -n "$1" ] && cd "$1" 2>/dev/null
    if ! common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
        echo "error=$(sbxw_no_repo)"; exit 3
    fi
    root=$(dirname "$common"); plan="$2"; shift 2
    case "$plan" in ""|*/*|*..*|.*|-*) echo "error=bad plan id $plan"; exit 3 ;; esac
    base=$(git -C "$root" rev-parse --abbrev-ref HEAD)
    if [ "$base" = HEAD ]; then
        echo "error=the main checkout of $root is on a detached HEAD"; exit 4
    fi
    basec=$(git -C "$root" rev-parse --verify --quiet "refs/heads/$base^{commit}") || { echo "error=$base has no commit"; exit 4; }
    ex=$(git -C "$root" rev-parse --git-path info/exclude)
    case "$ex" in /*) ;; *) ex="$root/$ex" ;; esac
    mkdir -p "$(dirname "$ex")"
    grep -qxF '/.sbxw-worktrees/' "$ex" 2>/dev/null || printf '/.sbxw-worktrees/\n' >> "$ex"
    wt="$root/.sbxw-worktrees/.ci-$plan"; br="sbxw/ci-$plan"
    if [ -e "$wt" ]; then
        git -C "$root" worktree remove --force "$wt" >/dev/null 2>&1 || rm -rf "$wt"
    fi
    git -C "$root" worktree prune >/dev/null 2>&1
    mkdir -p "$root/.sbxw-worktrees" || { echo "error=cannot create $root/.sbxw-worktrees"; exit 5; }
    out=$(git -C "$root" worktree add --quiet -B "$br" "$wt" "$basec" 2>&1) \
        || { echo "error=git worktree add $wt failed: $(printf '%s' "$out" | tail -n 1)"; exit 5; }
    echo "base_branch=$base"
    echo "base=$basec"
    for t do
        tb="sbxw/$t"
        tip=$(git -C "$root" rev-parse --verify --quiet "refs/heads/$tb^{commit}")
        if [ -z "$tip" ]; then echo "skip=$t $tb is gone"; continue; fi
        if git -C "$root" merge-base --is-ancestor "$tip" "$basec"; then echo "skip=$t $tb is already in $base"; continue; fi
        if ! out=$(git -C "$wt" merge --no-ff -m "Merge branch '$tb'" "$tip" 2>&1); then
            files=$(git -C "$wt" diff --name-only --diff-filter=U | head -n 5 | tr '\n' ' ')
            git -C "$wt" merge --abort >/dev/null 2>&1
            echo "conflict=$t"
            echo "files=${files% }"
            [ -z "$files" ] && echo "why=$(printf '%s' "$out" | tail -n 1)"
            exit 7
        fi
        echo "merged=$t $tip $(git -C "$wt" rev-parse HEAD)"
    done
    echo "tip=$(git -C "$wt" rev-parse HEAD)"
    echo ok=1
    exit 0"#);

/// Argv for `CI_BUILD_SCRIPT`: the plan's CI branch from the threads, in order.
pub fn ci_build_args(name: &SandboxName, workspace: &str, plan: &str, threads: &[ThreadName]) -> Vec<String> {
    let mut args = owned(&["exec", name.as_str(), "--", "bash", "-lc", CI_BUILD_SCRIPT, "sbxw-ci-build"]);
    args.extend([workspace, plan].map(pos));
    args.extend(threads.iter().map(|t| pos(t.as_str())));
    args
}

/// What `CI_BUILD_SCRIPT` said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CiBuild {
    pub base_branch: String,
    pub base: String,
    /// `(thread, its tip merged, the merge commit)`, in order.
    pub merged: Vec<(String, String, String)>,
    /// `(thread, why)`: nothing to merge.
    pub skipped: Vec<(String, String)>,
    pub tip: String,
    /// The thread that conflicted and the files, when one did.
    pub conflict: Option<(String, Vec<String>)>,
    /// Why it stopped, when it did for another reason (or git named no file).
    pub error: Option<String>,
}

impl CiBuild {
    pub fn parse(stdout: &str) -> CiBuild {
        let mut b = CiBuild::default();
        let mut conflict: Option<String> = None;
        let mut files = Vec::new();
        for line in stdout.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "base_branch" => b.base_branch = v.into(),
                "base" => b.base = v.into(),
                "tip" => b.tip = v.into(),
                "merged" => {
                    let mut it = v.splitn(3, ' ');
                    if let (Some(t), Some(tip), Some(c)) = (it.next(), it.next(), it.next()) {
                        b.merged.push((t.into(), tip.into(), c.into()));
                    }
                }
                "skip" => {
                    let (t, why) = v.split_once(' ').unwrap_or((v, ""));
                    b.skipped.push((t.into(), why.into()));
                }
                "conflict" => conflict = Some(v.into()),
                "files" => files = v.split_whitespace().map(String::from).collect(),
                "why" | "error" => b.error = Some(v.into()),
                _ => {}
            }
        }
        b.conflict = conflict.map(|t| (t, files));
        if b.conflict.is_none() && b.error.is_none() && b.tip.is_empty() {
            b.error = Some("the CI build said nothing of its tip".into());
        }
        b
    }
}

/// The person's click on a plan Merged to CI: fast-forward the branch the
/// main checkout of the repo under `$1` is on to the tested CI tip `$2`,
/// only if that branch is still `$4` at commit `$3` (else `moved=`, exit 8:
/// nothing changed, the CI branch is to be rebuilt), and after the same
/// checks as a thread merge ([`THREAD_MERGE_SCRIPT`]'s `sbxw_merge_check`,
/// against the paths from `$3` to the tip): uncommitted or untracked work the
/// merge does not touch stays as it is. Prints the same fields as a merge.
pub const CI_FF_SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), merge_check_fn!(), r#"
    [ -n "$1" ] && cd "$1" 2>/dev/null
    if ! common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
        echo "error=$(sbxw_no_repo)"; exit 3
    fi
    root=$(dirname "$common"); tip="$2"; want="$3"; wantb="$4"
    base=$(git -C "$root" rev-parse --abbrev-ref HEAD)
    if [ "$base" != "$wantb" ]; then
        echo "moved=the main checkout of $root is on $base, not $wantb"; exit 8
    fi
    now=$(git -C "$root" rev-parse --verify --quiet HEAD^{commit})
    if [ "$now" != "$want" ]; then
        echo "moved=$now"; exit 8
    fi
    git -C "$root" cat-file -e "$tip^{commit}" 2>/dev/null || { echo "error=the CI tip $tip is not in $root"; exit 5; }
    sbxw_merge_check "$root" "$common" "$tip" || exit 6
    if ! out=$(git -C "$root" merge --ff-only "$tip" 2>&1); then
        echo "error=$(printf '%s' "$out" | tail -n 1)"; exit 7
    fi
    echo "base=$base"
    echo "head=$(git -C "$root" rev-parse HEAD)"
    echo "commit=$(git -C "$root" rev-parse --short HEAD)"
    echo "absent=$absent_n"
    echo "edits=$edits_n"
    echo ok=1
    exit 0"#);

/// Argv for `CI_FF_SCRIPT`.
pub fn ci_ff_args(name: &SandboxName, workspace: &str, tip: &str, base: &str, base_branch: &str) -> Vec<String> {
    let mut args = owned(&["exec", name.as_str(), "--", "bash", "-lc", CI_FF_SCRIPT, "sbxw-ci-ff"]);
    args.extend([workspace, tip, base, base_branch].map(pos));
    args
}

/// Remove plan `$2`'s CI worktree and branch from the repo under `$1`:
/// once merged, abandoned or closed. Nothing else is touched; an absent one
/// is fine.
pub const CI_REMOVE_SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), r#"
    [ -n "$1" ] && cd "$1" 2>/dev/null
    if ! common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
        echo "error=$(sbxw_no_repo)"; exit 3
    fi
    root=$(dirname "$common"); plan="$2"
    case "$plan" in ""|*/*|*..*|.*|-*) echo "error=bad plan id $plan"; exit 3 ;; esac
    wt="$root/.sbxw-worktrees/.ci-$plan"
    if [ -e "$wt" ]; then
        git -C "$root" worktree remove --force "$wt" >/dev/null 2>&1 || rm -rf "$wt"
    fi
    git -C "$root" worktree prune >/dev/null 2>&1
    if git -C "$root" show-ref --verify --quiet "refs/heads/sbxw/ci-$plan"; then
        git -C "$root" branch -D "sbxw/ci-$plan" >/dev/null 2>&1 || { echo "error=could not delete sbxw/ci-$plan"; exit 4; }
    fi
    echo ok=1"#);

/// Argv for `CI_REMOVE_SCRIPT`.
pub fn ci_remove_args(name: &SandboxName, workspace: &str, plan: &str) -> Vec<String> {
    let mut args = owned(&["exec", name.as_str(), "--", "bash", "-lc", CI_REMOVE_SCRIPT, "sbxw-ci-remove"]);
    args.extend([workspace, plan].map(pos));
    args
}

/// What a merge that went through has to say besides its commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeOutcome {
    /// The merge commit, short.
    pub commit: String,
    /// The merge commit, full (empty from a script older than this field).
    pub head: String,
    /// Tracked files missing from the main checkout's working tree that the
    /// merge did not touch: left alone, still in the commit.
    pub absent: u32,
    /// Unstaged edits in the main checkout the merge did not touch: left as
    /// they were.
    pub edits: u32,
}

impl MergeOutcome {
    /// From the `key=value` lines `THREAD_MERGE_SCRIPT` prints.
    pub fn from_fields(f: &std::collections::HashMap<String, String>) -> Self {
        let num = |k: &str| f.get(k).and_then(|v| v.parse().ok()).unwrap_or(0);
        MergeOutcome { commit: f.get("commit").cloned().unwrap_or_default(), head: f.get("head").cloned().unwrap_or_default(), absent: num("absent"), edits: num("edits") }
    }

    /// What the person should know about the checkout after the merge, or
    /// `None` when there is nothing to say.
    pub fn note(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.absent > 0 {
            parts.push(format!(
                "{} tracked file(s) are absent from this checkout (not mounted in the sandbox, or deleted without git rm) and were left alone: they are still in the commit",
                self.absent
            ));
        }
        if self.edits > 0 {
            parts.push(format!("{} uncommitted change(s) the merge did not touch were left as they were", self.edits));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

impl ThreadStatus {
    /// From the `key=value` lines `THREAD_END_SCRIPT status` prints.
    pub fn from_fields(f: &std::collections::HashMap<String, String>) -> Self {
        let get = |k: &str| f.get(k).map_or("", String::as_str);
        let num = |k: &str| get(k).parse().unwrap_or(0);
        ThreadStatus {
            worktree: get("worktree").into(),
            branch: get("branch").into(),
            base: get("base").into(),
            has_branch: get("has_branch") == "1",
            dirty: num("dirty"),
            ahead: num("ahead"),
        }
    }
}

/// The `key=value` lines a thread script printed, or its `error=` line.
pub fn script_fields(stdout: &str) -> Result<std::collections::HashMap<String, String>, String> {
    let fields: std::collections::HashMap<String, String> = stdout
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    match fields.get("error") {
        Some(err) => Err(err.clone()),
        None => Ok(fields),
    }
}

/// Write a memory into Claude Code's auto memory for the repo under `$1` —
/// what a shared plan's approved distillate becomes once it is merged.
///
/// Auto memory is per repository and shared by its worktrees: Claude Code
/// files it under `~/.claude/projects/<repo root, every character outside
/// [A-Za-z0-9] turned into '-'>/memory/`, keyed by the main checkout. The
/// memory goes in file `$2` (read from stdin, replaced if there), and one
/// pointer line `$3` goes in that folder's `MEMORY.md` index unless it is
/// there already. Arguments for `Sbx::exec` (after `--`), positional as in
/// `thread_run_args`.
pub fn memory_write_args(workspace: &str, file: &str, index_line: &str) -> Vec<String> {
    const SCRIPT: &str = concat!(unwrap_args!(), no_repo_fn!(), r#"
        [ -n "$1" ] && cd "$1" 2>/dev/null
        if ! common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
            echo "error=$(sbxw_no_repo)"; exit 3
        fi
        root=$(dirname "$common")
        mem="${CLAUDE_CONFIG_DIR:-$HOME/.claude}/projects/$(printf '%s' "$root" | sed 's/[^A-Za-z0-9]/-/g')/memory"
        mkdir -p "$mem" || { echo "error=could not make $mem"; exit 4; }
        cat > "$mem/$2.sbxw-$$" && mv "$mem/$2.sbxw-$$" "$mem/$2" || { echo "error=could not write $mem/$2"; exit 5; }
        grep -qF "($2)" "$mem/MEMORY.md" 2>/dev/null || printf '%s
' "$3" >> "$mem/MEMORY.md"
        echo "path=$mem/$2"
        echo ok=1"#);
    let mut args = owned(&["bash", "-lc", SCRIPT, "sbxw-memory"]);
    args.extend([workspace, file, index_line].map(pos));
    args
}

/// Argv for a background session writing one codemap document:
/// `sbx exec <name> -- bash -lc <script> sbxw-codemap <agent-port> <name> <prompt>`.
///
/// Headless (`claude -p`): nothing here is a conversation. The one thing the
/// daemon has to say — where to report finishing — travels as
/// `$SBXW_CODEMAP_DONE`, a URL on the agent port carrying the sandbox's token
/// (the kit's command POSTs to it with a bare `curl`). The token is read
/// *inside* the sandbox, so it never appears in a host process's argv.
/// `bash -lc` picks up the persistent environment, and so `claude` on PATH.
pub fn codemap_run_args(name: &SandboxName, agent_port: &str, prompt: &str) -> Vec<String> {
    const SCRIPT: &str = "export SBXW_CODEMAP_DONE=\"http://host.docker.internal:$1/api/sandboxes/$2/codemap/done?token=$(cat \"$HOME/.sbxw/token\" 2>/dev/null)\"; \
        exec claude -p \"$3\" --permission-mode bypassPermissions";
    owned(&["exec", name.as_str(), "--", "bash", "-lc", SCRIPT, "sbxw-codemap", agent_port, name.as_str(), prompt])
}

/// The test queue's probe of a commit, in the workspace's repository: the
/// commit's full hash (`commit=`) and the hash of its root tree (`tree=`),
/// which with the plan's command is the key of a result. A ref that is not
/// a commit of that repository is refused with an `error=` line and exit 4.
/// The ref is a positional argument, checked as a revision by the daemon.
pub fn tests_probe_args(name: &SandboxName, workspace: &str, git_ref: &str) -> Vec<String> {
    const SCRIPT: &str = concat!(unwrap_args!(), r#"
        ws="$1" ref="$2"
        cd "$ws" 2>/dev/null || { echo "error=the workspace $ws is not in this sandbox"; exit 3; }
        common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || { echo "error=$ws is not a git repository"; exit 3; }
        cd "$(dirname "$common")" || exit 3
        c=$(git rev-parse --verify --quiet "$ref^{commit}") || { echo "error=$ref is not a commit of the repository at $PWD"; exit 4; }
        echo "commit=$c"
        echo "tree=$(git rev-parse "$c^{tree}")"
        exit 0"#);
    let mut args = owned(&["exec", name.as_str(), "--", "bash", "-lc", SCRIPT, "sbxw-tests-probe"]);
    args.extend([workspace, git_ref].map(pos));
    args
}

/// Marks of the run script's own output (see [`tests_run_args`]).
pub const TESTS_LOG_MARK: &str = "sbxw-log=";
pub const TESTS_ERROR_MARK: &str = "sbxw-error=";
/// The run failed and its log holds the OS's no-space error; the value is
/// the free space after it, in KB.
pub const TESTS_NOSPACE_MARK: &str = "sbxw-nospace=";
/// One line of the run's failures file (`SBXW_TEST_FAILURES`), as written.
pub const TESTS_FAILED_MARK: &str = "sbxw-failed=";
/// The failures file was not passed on; the value says why (`oversized`,
/// `unreadable`).
pub const TESTS_FAILED_SKIPPED_MARK: &str = "sbxw-failed-skipped=";
/// The largest failures file passed on, in bytes.
pub const TESTS_FAILED_MAX_BYTES: u64 = 256 * 1024;
/// One line of a rerun's results file (`SBXW_TEST_ALONE`), as written
/// ([`tests_alone_args`]); bounded as the failures file is.
pub const TESTS_ALONE_MARK: &str = "sbxw-alone=";
/// The results file was not passed on; the value says why.
pub const TESTS_ALONE_SKIPPED_MARK: &str = "sbxw-alone-skipped=";

/// The bounds of the queue's build directory, in KB (see [`tests_run_args`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceBounds {
    /// Clean when the directory is bigger than this...
    pub cap_kb: u64,
    /// ...or when less than this is free on its filesystem.
    pub low_kb: u64,
    /// After cleaning, less than this free: the run does not start.
    pub need_kb: u64,
}

/// One run of a plan's test command by the test queue, inside the sandbox.
///
/// * The commit is checked out, detached, in the queue's own worktree,
///   `.sbxw-worktrees/.tests` of the workspace's repository (a dot name, so
///   never a thread's), forced and cleaned of untracked files but not of
///   ignored ones (`node_modules` stays warm). The command runs there.
/// * `SBXW_TEST_TARGET` is one build directory in the sandbox's home, kept
///   from job to job; `SBXW_TEST_CHECKOUT` is the checkout, also the cwd.
/// * The full output goes to `~/.sbxw/tests/logs/<label>/<run>.log` (the
///   label is the plan's id, also `SBXW_TEST_SUITE`; the run names the job
///   and its attempt, `<job>-<attempt>`), so no attempt overwrites another.
///   Its path is printed first (`sbxw-log=`), then its last 200 lines: only
///   a tail crosses to the host. After the run, the logs of the label's
///   `keep` newest jobs stay and older ones are deleted. A step before the
///   command that fails prints `sbxw-error=` and exits 3.
/// * `timeout` bounds the command inside the sandbox (exit 124), so it does not
///   outlive the daemon's own bound; a lock in the home keeps two runs apart
///   should a restarted daemon start one while the last still runs. It is
///   also the sandbox's heavy-job lock: `scripts/run-suite.sh` takes it for
///   a thread's run. Held, the command gets `SBXW_HEAVY_LOCK_HELD` (the
///   lock's path), so a run-suite.sh it starts does not wait for its own
///   parent, and `queue.lock.holder` says who holds it to a run that waits.
/// * The build directory is bounded before the run, under the lock (so never
///   while another run uses it; a run that could not take the lock in 15
///   minutes cleans nothing). When it is over `space.cap_kb` or its
///   filesystem has under `space.low_kb` free: every `incremental` directory
///   in it goes (cargo's, rebuilt as needed), then, still over, everything in
///   it. `find -P` and `rm -rf` follow no symlink, so nothing outside
///   it is touched; a build directory that is itself a symlink is not
///   cleaned. Then under `space.need_kb` free: the run does not start, and
///   says so (`sbxw-error=not run: ...`). The command gets
///   `CARGO_INCREMENTAL=0` unless the sandbox sets it: every run builds a
///   new commit, for which incremental data saves little and costs GBs.
///   The log's first line says the cache's size, the room left and what was
///   cleaned.
/// * `SBXW_TEST_FAILURES` names a file beside the log (`<run>.failures.jsonl`),
///   empty before the run, where a command that knows which tests failed
///   writes one JSON object per line (desktop/docs/testing.md, "Which tests
///   failed"). After the run each of its lines is printed, marked
///   `sbxw-failed=`, before `sbxw-log=`; a file over
///   [`TESTS_FAILED_MAX_BYTES`] or unreadable is not, and
///   `sbxw-failed-skipped=<why>` says so. It goes with its job's logs.
/// * A tenth argument, the failing tests to run alone, makes it a rerun
///   ([`tests_alone_args`]): no `SBXW_TEST_FAILURES`, but `SBXW_TEST_ONLY`
///   (a file of those lines, `<run>.only.jsonl`), `SBXW_TEST_ALONE` (the
///   results file, `<run>.alone.jsonl`, passed back marked `sbxw-alone=`
///   under the same bounds) and `SBXW_TEST_ALONE_LIMIT` (the seconds the
///   whole rerun has: the command stops starting tests in time).
/// * A failed run whose log holds the OS's no-space error ("No space left on
///   device", os error 28, ENOSPC) is marked `sbxw-nospace=<free KB>`.
/// * The label, the commit, the command, the run, `keep`, the bounds and the
///   limit are positional arguments: the command is the one the person
///   approved with the plan, run with `bash -c`, never text a request carried.
#[allow(clippy::too_many_arguments)]
pub fn tests_run_args(
    name: &SandboxName,
    workspace: &str,
    suite: &str,
    commit: &str,
    command: &str,
    run: &str,
    keep: usize,
    space: SpaceBounds,
    limit_secs: u64,
) -> Vec<String> {
    const SCRIPT: &str = concat!(unwrap_args!(), r#"
        ws="$1" suite="$2" commit="$3" cmd="$4" run="$5" keep="$6" space="$7" limit="$8" maxfail="$9" only="${10:-}"
        fail() { echo "sbxw-error=$1"; exit 3; }
        cd "$ws" 2>/dev/null || fail "the workspace $ws is not in this sandbox"
        common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || fail "$ws is not a git repository"
        root=$(dirname "$common")
        home="${HOME:-/tmp}/.sbxw/tests"
        case "$suite/$run" in */*/*|*..*|.*) fail "bad log name $suite/$run" ;; esac
        logs="$home/logs/$suite"
        mkdir -p "$home/target" "$logs" || fail "cannot create $home"
        log="$logs/$run.log"
        fails="$logs/$run.failures.jsonl"
        exec 9>"$home/queue.lock"
        locked=1
        if command -v flock >/dev/null; then flock -w 900 9 || locked=0; fi
        if [ "$locked" = 1 ]; then
            # scripts/run-suite.sh under this lock does not wait for it.
            export SBXW_HEAVY_LOCK_HELD="$home/queue.lock"
            printf '%s the test queue, run %s of %s at %.10s\n' "$$" "$run" "$suite" "$commit" >"$home/queue.lock.holder" 2>/dev/null
        fi
        tgt="$home/target"
        cap="${space%%:*}" need="${space##*:}" low="${space#*:}" low="${low%%:*}"
        # Unreadable sizes count as fine: a run is never refused on a guess.
        # No du -x: on a sandbox's overlayfs it counted 24 KB of a 92 KB
        # tree (2026-12-02), and the cache was never found over its bound.
        size_kb() { du -sk "$tgt" 2>/dev/null | awk '{s = $1} END {print s + 0}'; }
        free_kb() { df -Pk "$tgt" 2>/dev/null | awk 'NR == 2 && $4 ~ /^[0-9]+$/ {print $4}'; }
        gb() { awk -v k="$1" 'BEGIN {printf "%.1f", k / 1048576}'; }
        over() { f=$(free_kb); [ "$(size_kb)" -gt "$cap" ] || { [ -n "$f" ] && [ "$f" -lt "$low" ]; }; }
        cleaned="nothing"
        if over; then
            if [ "$locked" != 1 ]; then
                cleaned="nothing: another run holds the build cache"
            elif [ -L "$tgt" ]; then
                cleaned="nothing: the build cache is a symlink"
            else
                find -P "$tgt" -mindepth 1 -type d -name incremental -prune -exec rm -rf -- {} + 2>/dev/null
                cleaned="its incremental data"
                if over; then
                    find -P "$tgt" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} + 2>/dev/null
                    cleaned="all of it"
                fi
            fi
        fi
        free=$(free_kb)
        if [ -n "$free" ] && [ "$free" -lt "$need" ]; then
            case "$cleaned" in
                nothing) why="nothing in the build cache could be cleaned" ;;
                nothing:*) why="${cleaned#nothing: }, so it was not cleaned" ;;
                *) why="the build cache was cleaned ($cleaned) and it is still too little" ;;
            esac
            fail "not run: $(gb "$free") GB free on the sandbox's disk, $(gb "$need") GB needed; $why"
        fi
        ex=$(git -C "$root" rev-parse --git-path info/exclude)
        case "$ex" in /*) ;; *) ex="$root/$ex" ;; esac
        mkdir -p "$(dirname "$ex")"
        grep -qxF '/.sbxw-worktrees/' "$ex" 2>/dev/null || printf '/.sbxw-worktrees/\n' >> "$ex"
        wt="$root/.sbxw-worktrees/.tests"
        if [ -e "$wt/.git" ]; then
            out=$(git -C "$wt" checkout --quiet --detach --force "$commit" 2>&1 && git -C "$wt" clean -fdq 2>&1) \
                || fail "could not check out $commit in $wt: $(printf '%s' "$out" | tail -n 1)"
        else
            mkdir -p "$root/.sbxw-worktrees" || fail "cannot create $root/.sbxw-worktrees"
            git -C "$root" worktree prune >/dev/null 2>&1
            out=$(git -C "$root" worktree add --quiet --detach "$wt" "$commit" 2>&1) \
                || fail "git worktree add $wt failed: $(printf '%s' "$out" | tail -n 1)"
        fi
        cd "$wt" || fail "cannot enter $wt"
        export SBXW_TEST_TARGET="$tgt" SBXW_TEST_CHECKOUT="$wt" SBXW_TEST_SUITE="$suite" SBXW_TEST_COMMIT="$commit"
        export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
        mark=sbxw-failed
        # Each mode's variables only: a run nested in a battery (the queue's
        # own tests, run by the queue) must not inherit the other mode's.
        if [ -n "$only" ]; then
            # A rerun alone: the tests to run, and where their outcomes go.
            printf '%s\n' "$only" >"$logs/$run.only.jsonl"
            fails="$logs/$run.alone.jsonl" mark=sbxw-alone
            unset SBXW_TEST_FAILURES
            export SBXW_TEST_ONLY="$logs/$run.only.jsonl" SBXW_TEST_ALONE="$fails" SBXW_TEST_ALONE_LIMIT="$limit"
        else
            unset SBXW_TEST_ONLY SBXW_TEST_ALONE SBXW_TEST_ALONE_LIMIT
            export SBXW_TEST_FAILURES="$fails"
        fi
        rm -f "$fails"; : >"$fails"
        echo "sbxw: build cache $(gb "$(size_kb)") GB, $(gb "$free") GB free on its disk; cleaned before the run: $cleaned" >"$log"
        timeout --kill-after=30 "$limit" bash -c "$cmd" >>"$log" 2>&1 </dev/null
        rc=$?
        if [ "$rc" -ne 0 ] && grep -qE 'No space left on device|os error 28|ENOSPC' "$log"; then
            echo "sbxw-nospace=$(free_kb)"
        fi
        # The logs of the label's newest jobs stay (a job's attempts are
        # <job>-<n>.log), older ones go; so does the one-file log of before.
        rm -f "$home/logs/$suite.log"
        # A job's rerun alone is <job>-alone.log, with its .jsonl files.
        ls -t "$logs" 2>/dev/null | grep '\.log$' | sed -E 's/-([0-9]*|alone)\.log$//' | awk '!seen[$0]++' \
            | tail -n +"$((keep + 1))" | while IFS= read -r old; do rm -f "$logs/$old"-*.log "$logs/$old"-*.jsonl; done
        if [ -L "$fails" ] || { [ -e "$fails" ] && ! [ -r "$fails" ]; }; then
            echo "$mark-skipped=unreadable"
        elif [ -s "$fails" ]; then
            if [ "$(wc -c <"$fails")" -gt "$maxfail" ]; then
                echo "$mark-skipped=oversized"
            else
                sed -e "s/^/$mark=/" -e '$a\' "$fails"
            fi
        fi
        echo "sbxw-log=$log"
        tail -n 200 "$log"
        exit $rc"#);
    let mut args = owned(&["exec", name.as_str(), "--", "bash", "-lc", SCRIPT, "sbxw-tests-run"]);
    let (keep, limit, maxfail) = (keep.to_string(), limit_secs.to_string(), TESTS_FAILED_MAX_BYTES.to_string());
    let space = format!("{}:{}:{}", space.cap_kb, space.low_kb, space.need_kb);
    args.extend([workspace, suite, commit, command, run, keep.as_str(), space.as_str(), limit.as_str(), maxfail.as_str()].map(pos));
    args
}

/// The failing tests of job `job` run again alone by the same approved
/// command: [`tests_run_args`]'s script, as run `<job>-alone` (its log
/// beside the attempts'), named `sbxw-tests-alone`, with `only`, the
/// failures lines of the tests to run (one JSON object per line), as its
/// tenth argument. `limit_secs` bounds the whole rerun.
#[allow(clippy::too_many_arguments)]
pub fn tests_alone_args(
    name: &SandboxName,
    workspace: &str,
    suite: &str,
    commit: &str,
    command: &str,
    job: &str,
    keep: usize,
    space: SpaceBounds,
    limit_secs: u64,
    only: &str,
) -> Vec<String> {
    let mut args = tests_run_args(name, workspace, suite, commit, command, &format!("{job}-alone"), keep, space, limit_secs);
    args[6] = "sbxw-tests-alone".into();
    args.push(pos(only));
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sb() -> SandboxName {
        SandboxName::parse("myapp").unwrap()
    }
    fn th() -> ThreadName {
        ThreadName::parse("api-auth").unwrap()
    }

    #[test]
    fn a_thread_passes_everything_as_arguments_not_as_script() {
        let flags = ClaudeFlags { model: Some(ModelId::parse("claude-opus-5-5").unwrap()), effort: Some(Effort::Xhigh), ..Default::default() };
        let args = thread_run_args(&sb(), "/w s", &th(), "do it; rm -rf /", &flags, None, StartMode::New);
        let script = &args[6];
        assert!(!script.contains("rm -rf") && !script.contains("api-auth") && !script.contains("/w s"));
        assert_eq!(&args[7..], ["sbxw-thread", "=/w s", "=api-auth", "=do it; rm -rf /", "=claude-opus-5-5", "=", "=", "=new", "=xhigh", "="]);
        assert_eq!(&args[..3], ["exec", "-it", "myapp"]);
        let no_model = thread_run_args(&sb(), "", &th(), "", &ClaudeFlags::default(), None, StartMode::New);
        assert_eq!((no_model[11].as_str(), no_model[15].as_str()), ("=", "="), "no model, no effort: the defaults");
    }

    #[test]
    fn a_same_worktree_session_starts_in_the_checkout_under_its_name() {
        let flags = ClaudeFlags { model: Some(ModelId::parse("claude-opus-5-5").unwrap()), effort: Some(Effort::Low), ..Default::default() };
        let args = same_worktree_run_args(&sb(), "/w s", &th(), &flags);
        let script = &args[6];
        assert!(!script.contains("api-auth") && !script.contains("/w s"));
        assert!(!script.contains("worktree add") && !script.contains("--continue"), "no worktree, never main's conversation");
        assert!(script.contains(r#"export SBXW_THREAD="$2""#) && script.contains(r#"--name "$2""#));
        assert_eq!(&args[7..], ["sbxw-session", "=/w s", "=api-auth", "=claude-opus-5-5", "=low"]);
    }

    #[test]
    fn a_shared_plan_thread_opens_in_the_plan_worktree_with_its_env() {
        let team = Team { plan: "p-1".into(), worktree: ThreadName::parse("team-p-1").unwrap() };
        let args = thread_run_args(&sb(), "/w", &th(), "", &ClaudeFlags::default(), Some(&team), StartMode::New);
        assert_eq!(&args[12..], ["=team-p-1", "=p-1", "=new", "=", "="]);
        let script = &args[6];
        assert!(script.contains(r#"wt="$wtd/$key""#) && script.contains(r#"key="${5:-$2}""#));
        assert!(script.contains(r#"export SBXW_TEAM=shared SBXW_TEAM_PLAN="$6""#));
        let bash = thread_bash_args(&sb(), "/w", &th(), Some(&team));
        assert_eq!(&bash[7..], ["sbxw-thread-bash", "=/w", "=api-auth", "=team-p-1"]);
    }

    #[test]
    fn a_shared_plan_worktree_is_made_once_and_carries_the_env() {
        // The script itself, against a real repo: two threads land in one
        // worktree on one branch, with the team's env. `exec claude` becomes a
        // printout and `node -e` a no-op.
        let ok = |c: &mut std::process::Command| c.output().map(|o| o.status.success()).unwrap_or(false);
        if !ok(std::process::Command::new("git").arg("--version")) {
            return;
        }
        let d = std::env::temp_dir().join(format!("sbxw-team-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let r = d.join("repo");
        std::fs::create_dir(&r).unwrap();
        let git = |args: &[&str]| {
            assert!(ok(std::process::Command::new("git")
                .arg("-C")
                .arg(&r)
                .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "init.defaultBranch=main"])
                .args(args)));
        };
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let team = Team { plan: "p-1".into(), worktree: ThreadName::parse("team-p-1").unwrap() };
        for t in ["api", "web"] {
            let args = thread_run_args(&sb(), r.to_str().unwrap(), &ThreadName::parse(t).unwrap(), "go", &ClaudeFlags::default(), Some(&team), StartMode::New);
            let script = args[6].replace("exec claude", "echo claude").replace("node -e", "true");
            let out = std::process::Command::new("bash")
                .env("HOME", &d)
                .args(["-c", &script])
                .args(&args[7..])
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(text.contains("worktree") && text.contains("branch sbxw/team-p-1"), "{text}");
        }
        let wt = r.join(".sbxw-worktrees/team-p-1");
        assert!(wt.is_dir());
        assert!(!r.join(".sbxw-worktrees/api").exists(), "no worktree of its own");
        let env = std::process::Command::new("bash")
            .args(["-c", &thread_run_args(&sb(), "", &th(), "", &ClaudeFlags::default(), Some(&team), StartMode::Reopen)[6].replace("exec claude", "env #").replace("node -e", "true")])
            .args(["x", &format!("={}", r.display()), "=api-auth", "=", "=", "=team-p-1", "=p-1"])
            .env("HOME", &d)
            .output()
            .unwrap();
        let env = String::from_utf8_lossy(&env.stdout);
        assert!(env.contains("SBXW_TEAM=shared") && env.contains("SBXW_TEAM_PLAN=p-1") && env.contains("SBXW_THREAD=api-auth"), "{env}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn thread_script_arguments_arrive_unwrapped() {
        // The `=` prefix keeps `sbx exec` from refusing an empty element; the
        // script takes it off again.
        let out = std::process::Command::new("bash")
            .args(["-c", concat!(unwrap_args!(), r#"
printf '[%s]' "$@""#), "x", "=a", "=", "=b c"])
            .output();
        if let Ok(out) = out {
            assert_eq!(String::from_utf8_lossy(&out.stdout), "[a][][b c]");
        }
    }

    #[test]
    fn closing_and_merging_pass_everything_as_arguments() {
        let a = thread_end_args(&sb(), "/w", &th(), "close", true, false);
        assert_eq!(&a[7..], ["=/w", "=api-auth", "=close", "=1", "=0"]);
        let m = thread_merge_args(&sb(), "/w", &th());
        assert_eq!(&m[7..], ["=/w", "=api-auth"]);
        assert!(!THREAD_MERGE_SCRIPT.contains("api-auth"));
        let w = memory_write_args("/w", "team-p-1.md", "- [x](team-p-1.md) — y; z");
        assert_eq!(&w[4..], ["=/w", "=team-p-1.md", "=- [x](team-p-1.md) — y; z"]);
        assert!(!w[2].contains("team-p-1"));
    }

    /// A scratch git repository for the scripts' own logic, under the
    /// system's temp dir; `None` when git is not installed.
    struct Repo {
        dir: std::path::PathBuf,
        root: std::path::PathBuf,
    }

    impl Repo {
        fn new(tag: &str) -> Option<Repo> {
            let has_git = std::process::Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success());
            if !has_git {
                return None;
            }
            let dir = std::env::temp_dir().join(format!("sbxw-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let root = dir.join("repo");
            std::fs::create_dir_all(&root).unwrap();
            let r = Repo { dir, root };
            r.git(&["init", "-q"]);
            Some(r)
        }
        fn git(&self, args: &[&str]) -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&self.root)
                .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"])
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        }
        fn write(&self, path: &str, text: &str) {
            let p = self.root.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        fn rm(&self, path: &str) {
            let p = self.root.join(path);
            if p.is_dir() {
                std::fs::remove_dir_all(p).unwrap();
            } else {
                std::fs::remove_file(p).unwrap();
            }
        }
        /// main with files a, b, docs/c and src/d; branch sbxw/<t> changing `touch`.
        fn with_branch(&self, thread: &str, touch: &str) {
            for f in ["a", "b", "docs/c", "src/d"] {
                self.write(f, f);
            }
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "one"]);
            self.git(&["checkout", "-q", "-b", &format!("sbxw/{thread}")]);
            self.write(touch, "changed on the branch");
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "thread"]);
            self.git(&["checkout", "-q", "main"]);
        }
        /// Run a `key=value` script with its positional values, `=`-wrapped.
        fn run(&self, script: &str, args: &[&str]) -> (bool, String) {
            let out = std::process::Command::new("bash")
                .args(["-c", script, "x"])
                .args(args.iter().map(|a| format!("={a}")))
                .env("HOME", &self.dir)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
        }
        fn merge(&self, thread: &str) -> Result<MergeOutcome, String> {
            let (_, out) = self.run(THREAD_MERGE_SCRIPT, &[self.root.to_str().unwrap(), thread]);
            script_fields(&out).map(|f| MergeOutcome::from_fields(&f))
        }
        fn merge_pinned(&self, thread: &str, tip: &str, base: &str) -> Result<MergeOutcome, String> {
            let (_, out) = self.run(THREAD_MERGE_SCRIPT, &[self.root.to_str().unwrap(), thread, tip, base]);
            script_fields(&out).map(|f| MergeOutcome::from_fields(&f))
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_merge_leaves_files_absent_by_mount_alone_and_keeps_them_in_the_commit() {
        // The report: tracked files missing from the working tree (not
        // mounted), nothing staged; the branch touches other paths.
        let Some(r) = Repo::new("merge-absent") else { return };
        r.with_branch("api", "src/d");
        r.rm("a");
        r.rm("docs");
        assert_eq!(r.git(&["status", "--porcelain", "--untracked-files=no"]).lines().count(), 2);
        let m = r.merge("api").expect("an untouched absent file does not block");
        assert_eq!((m.absent, m.edits), (2, 0));
        assert!(m.note().unwrap().contains("2 tracked file(s) are absent"), "{:?}", m.note());
        let tree = r.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
        assert_eq!(tree.lines().collect::<Vec<_>>(), ["a", "b", "docs/c", "src/d"], "nothing recorded as deleted");
        assert_eq!(r.git(&["show", "HEAD:src/d"]), "changed on the branch");
        assert!(!r.root.join("a").exists(), "and nothing written back where it was absent");
        assert_eq!(r.git(&["rev-list", "--parents", "-n1", "HEAD"]).split_whitespace().count(), 3, "a merge commit");
    }

    /// The phone's merge (review P2): the commit approved, or nothing.
    #[test]
    fn a_pinned_merge_takes_the_approved_commit_or_nothing() {
        let Some(r) = Repo::new("merge-pinned") else { return };
        r.with_branch("api", "src/d");
        let id = |rev: &str| r.git(&["rev-parse", rev]).trim().to_string();
        let tip = id("sbxw/api");
        let base = id("HEAD");
        // The branch moves after the approval: changed, nothing merged.
        r.git(&["checkout", "-q", "sbxw/api"]);
        r.write("late", "not shown on the phone");
        r.git(&["add", "-A"]);
        r.git(&["commit", "-q", "-m", "late"]);
        r.git(&["checkout", "-q", "main"]);
        let err = r.merge_pinned("api", &tip, &base).unwrap_err();
        assert!(err.starts_with("changed:") && err.contains("sbxw/api"), "{err}");
        assert_eq!(id("HEAD"), base, "nothing merged");
        // The base moves: changed too.
        let tip = id("sbxw/api");
        r.write("b", "base moved");
        r.git(&["commit", "-q", "-am", "base moved"]);
        let err = r.merge_pinned("api", &tip, &base).unwrap_err();
        assert!(err.starts_with("changed:") && err.contains("main"), "{err}");
        // As approved: merged, the merge commit's second parent is the pinned
        // tip, its message the usual one, and `head` is the full new id.
        let base = id("HEAD");
        let m = r.merge_pinned("api", &tip, &base).unwrap();
        assert_eq!(m.head, id("HEAD"));
        assert_eq!(id("HEAD^2"), tip);
        assert_eq!(r.git(&["log", "-1", "--format=%s"]).trim(), "Merge branch 'sbxw/api'");
        assert!(r.root.join("late").exists());
        // A malformed pin is a mismatch, never a guess.
        r.with_branch("web", "docs/c");
        let base = id("HEAD");
        assert!(r.merge_pinned("web", "HEAD", &base).unwrap_err().starts_with("changed:"));
        assert!(r.merge_pinned("web", "sbxw/web", &base).unwrap_err().starts_with("changed:"), "a name is not an id");
    }

    /// The desktop's and web UI's merge: the same argv as before, by name.
    #[test]
    fn the_unpinned_merge_argv_is_unchanged() {
        let n = SandboxName::parse("myapp").unwrap();
        let t = ThreadName::parse("api").unwrap();
        let a = thread_merge_args(&n, "/w", &t);
        assert_eq!(&a[a.len() - 3..], ["sbxw-thread-merge", "=/w", "=api"]);
        let p = thread_merge_pinned_args(&n, "/w", &t, "abc", "def");
        assert_eq!(&p[..a.len()], &a[..]);
        assert_eq!(&p[a.len()..], ["=abc", "=def"]);
    }

    #[test]
    fn a_merge_touching_an_absent_file_is_refused_without_advising_a_commit() {
        let Some(r) = Repo::new("merge-absent-hit") else { return };
        r.with_branch("api", "docs/c");
        r.rm("docs");
        let head = r.git(&["rev-parse", "HEAD"]);
        let err = r.merge("api").unwrap_err();
        assert!(err.contains("missing from the main checkout") && err.contains("docs/c"), "{err}");
        assert!(err.contains("partly mounted") && err.contains("where the whole repository is present"), "{err}");
        assert!(err.contains("Do not commit these"), "{err}");
        assert!(!err.contains("commit or stash"), "{err}");
        assert_eq!(r.git(&["rev-parse", "HEAD"]), head, "nothing merged");
    }

    #[test]
    fn a_merge_is_refused_only_for_edits_to_the_paths_it_changes() {
        let Some(r) = Repo::new("merge-edits") else { return };
        r.with_branch("api", "src/d");
        r.write("b", "unfinished");
        let m = r.merge("api").expect("an edit elsewhere is left alone");
        assert_eq!((m.absent, m.edits), (0, 1));
        assert_eq!(std::fs::read_to_string(r.root.join("b")).unwrap(), "unfinished");
        assert_eq!(r.git(&["show", "HEAD:b"]), "b", "not in the merge commit");

        let Some(r) = Repo::new("merge-edits-hit") else { return };
        r.with_branch("api", "src/d");
        r.write("src/d", "mine");
        let err = r.merge("api").unwrap_err();
        assert!(err.contains("uncommitted changes to 1 file(s) this merge changes (src/d)") && err.contains("commit or stash those files"), "{err}");
    }

    #[test]
    fn a_merge_is_refused_with_staged_changes_or_mid_operation() {
        let Some(r) = Repo::new("merge-staged") else { return };
        r.with_branch("api", "src/d");
        r.write("b", "staged");
        r.git(&["add", "b"]);
        let err = r.merge("api").unwrap_err();
        assert!(err.contains("1 staged change(s) (b)") && err.contains("commit or unstage"), "{err}");

        let Some(r) = Repo::new("merge-mid") else { return };
        r.with_branch("api", "src/d");
        let head = r.git(&["rev-parse", "HEAD"]);
        std::fs::write(r.root.join(".git/MERGE_HEAD"), head).unwrap();
        let err = r.merge("api").unwrap_err();
        assert!(err.contains("in the middle of a merge") && err.contains("MERGE_HEAD"), "{err}");
    }

    /// A second thread branch from main touching `touch`.
    fn add_branch(r: &Repo, thread: &str, touch: &str, text: &str) {
        r.git(&["checkout", "-q", "-b", &format!("sbxw/{thread}"), "main"]);
        r.write(touch, text);
        r.git(&["add", "-A"]);
        r.git(&["commit", "-q", "-m", thread]);
        r.git(&["checkout", "-q", "main"]);
    }

    #[test]
    fn the_ci_branch_merges_the_threads_in_order_and_main_is_untouched() {
        let Some(r) = Repo::new("ci-build") else { return };
        r.with_branch("api", "src/d");
        add_branch(&r, "web", "docs/c", "web's");
        r.git(&["branch", "sbxw/empty", "main"]);
        let main = r.git(&["rev-parse", "main"]).trim().to_string();
        r.write("untracked", "mine");
        let (ok, out) = r.run(CI_BUILD_SCRIPT, &[r.root.to_str().unwrap(), "p-1", "api", "web", "empty", "gone"]);
        assert!(ok, "{out}");
        let b = CiBuild::parse(&out);
        assert_eq!((b.base_branch.as_str(), b.base.as_str()), ("main", main.as_str()));
        assert_eq!(b.merged.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["api", "web"]);
        assert_eq!(b.skipped.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["empty", "gone"]);
        assert_eq!((b.conflict.clone(), b.error.clone()), (None, None));
        assert_eq!(b.tip, b.merged[1].2);
        assert_eq!(r.git(&["rev-parse", "sbxw/ci-p-1"]).trim(), b.tip);
        assert_eq!(r.git(&["rev-parse", "main"]).trim(), main, "main untouched");
        let wt = r.root.join(".sbxw-worktrees/.ci-p-1");
        assert_eq!(std::fs::read_to_string(wt.join("docs/c")).unwrap(), "web's");
        // A rebuild starts from scratch; the remove leaves nothing behind.
        let (ok, out) = r.run(CI_BUILD_SCRIPT, &[r.root.to_str().unwrap(), "p-1", "web"]);
        assert!(ok, "{out}");
        assert_eq!(CiBuild::parse(&out).merged.len(), 1);
        let (ok, out) = r.run(CI_REMOVE_SCRIPT, &[r.root.to_str().unwrap(), "p-1"]);
        assert!(ok, "{out}");
        assert!(!wt.exists());
        assert!(!r.git(&["branch", "--list"]).contains("ci-p-1"));
        assert_eq!(r.git(&["status", "--porcelain"]), "?? untracked\n");
    }

    #[test]
    fn a_ci_conflict_names_the_thread_and_the_files() {
        let Some(r) = Repo::new("ci-conflict") else { return };
        r.with_branch("api", "b");
        add_branch(&r, "web", "b", "web's own b");
        let (ok, out) = r.run(CI_BUILD_SCRIPT, &[r.root.to_str().unwrap(), "p-1", "api", "web"]);
        assert!(!ok);
        let b = CiBuild::parse(&out);
        assert_eq!(b.conflict, Some(("web".to_string(), vec!["b".to_string()])), "{out}");
        assert_eq!(b.merged.len(), 1);
    }

    #[test]
    fn the_click_fast_forwards_to_the_ci_tip_keeps_other_work_and_refuses_edits_or_a_moved_main() {
        let Some(r) = Repo::new("ci-ff") else { return };
        r.with_branch("api", "src/d");
        let (_, out) = r.run(CI_BUILD_SCRIPT, &[r.root.to_str().unwrap(), "p-1", "api"]);
        let b = CiBuild::parse(&out);
        let root = r.root.to_str().unwrap();
        // An edit on a path the merge changes: refused, nothing moved.
        r.write("src/d", "my edit");
        let (ok, out) = r.run(CI_FF_SCRIPT, &[root, &b.tip, &b.base, "main"]);
        assert!(!ok && script_fields(&out).unwrap_err().contains("uncommitted changes to 1 file(s) this merge changes (src/d)"), "{out}");
        assert_eq!(r.git(&["rev-parse", "main"]).trim(), b.base);
        r.git(&["checkout", "-q", "--", "src/d"]);
        // Other work stays: an edit elsewhere, an untracked file.
        r.write("a", "edit elsewhere");
        r.write("untracked", "mine");
        let (ok, out) = r.run(CI_FF_SCRIPT, &[root, &b.tip, &b.base, "main"]);
        assert!(ok, "{out}");
        let m = MergeOutcome::from_fields(&script_fields(&out).unwrap());
        assert_eq!((m.head.as_str(), m.edits), (b.tip.as_str(), 1));
        assert_eq!(r.git(&["rev-parse", "main"]).trim(), b.tip, "exactly the tested commit");
        assert_eq!(std::fs::read_to_string(r.root.join("a")).unwrap(), "edit elsewhere");
        // Main moved since the build: nothing changes, `moved=`.
        let (ok, out) = r.run(CI_FF_SCRIPT, &[root, &b.tip, &b.base, "main"]);
        assert!(!ok && out.contains(&format!("moved={}", b.tip)), "{out}");
    }

    #[test]
    fn a_conflict_is_aborted_and_absent_files_stay_absent() {
        let Some(r) = Repo::new("merge-conflict") else { return };
        r.with_branch("api", "b");
        r.write("b", "main's own");
        r.git(&["commit", "-q", "-am", "main"]);
        r.rm("a");
        let err = r.merge("api").unwrap_err();
        assert_eq!(err, "conflict in b");
        assert!(!r.root.join(".git/MERGE_HEAD").exists(), "aborted");
        assert!(!r.root.join("a").exists());
        assert_eq!(r.git(&["status", "--porcelain"]), " D a\n");
    }

    #[test]
    fn a_root_the_agent_cannot_write_is_a_reason_not_a_git_error() {
        let Some(r) = Repo::new("prepare-ro") else { return };
        r.with_branch("other", "a");
        let uid = std::process::Command::new("id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if uid.as_deref().ok() == Some("0") {
            return; // root writes anywhere: nothing to show
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&r.root, std::fs::Permissions::from_mode(0o555)).unwrap();
        let (ok, out) = r.run(THREAD_PREPARE_SCRIPT, &[r.root.to_str().unwrap(), "api", ""]);
        std::fs::set_permissions(&r.root, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!ok);
        let err = script_fields(&out).unwrap_err();
        assert!(err.starts_with(&format!("cannot create {}/.sbxw-worktrees: {} is not writable by", r.root.display(), r.root.display())), "{err}");
        assert!(err.contains("give the sandbox the whole repository"), "{err}");
        assert!(!err.contains("leading directories"), "{err}");
        assert!(!r.git(&["branch", "--list"]).contains("sbxw/api"), "no branch left behind");

        let (ok, out) = r.run(THREAD_PREPARE_SCRIPT, &[r.root.to_str().unwrap(), "api", ""]);
        assert!(ok, "{out}");
        let f = script_fields(&out).unwrap();
        assert_eq!(f["worktree"], format!("{}/.sbxw-worktrees/api", r.root.display()));
        assert!(r.root.join(".sbxw-worktrees/api/a").exists());
        let exclude = std::fs::read_to_string(r.root.join(".git/info/exclude")).unwrap();
        assert!(exclude.lines().any(|l| l == "/.sbxw-worktrees/"), "excluded, not in .gitignore");
        assert!(r.git(&["status", "--porcelain"]).is_empty());
    }

    /// `thread_run_args`' script against a real repo, `claude` printed
    /// rather than run, with Claude Code's registry under the repo's HOME.
    fn run_thread(r: &Repo, prompt: &str, team: Option<&Team>, mode: StartMode) -> String {
        run_thread_with(r, prompt, team, mode, &ClaudeFlags::default(), None).0
    }

    /// `run_thread` with flags, and with `help` as what a fake `claude
    /// --help` prints (on PATH first) when given. Stdout and stderr.
    fn run_thread_with(r: &Repo, prompt: &str, team: Option<&Team>, mode: StartMode, flags: &ClaudeFlags, help: Option<&str>) -> (String, String) {
        let args = thread_run_args(&sb(), r.root.to_str().unwrap(), &th(), prompt, flags, team, mode);
        let script = args[6].replace("exec claude", "exec echo claude");
        let mut cmd = std::process::Command::new("bash");
        cmd.args(["-c", &script]).args(&args[7..]).env("HOME", &r.dir).env_remove("CLAUDE_CONFIG_DIR");
        if let Some(help) = help {
            let bin = r.dir.join("fake-bin");
            std::fs::create_dir_all(&bin).unwrap();
            let fake = bin.join("claude");
            std::fs::write(&fake, format!("#!/bin/sh\ncat <<'EOF'\n{help}\nEOF\n")).unwrap();
            std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            cmd.env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
        }
        let out = cmd.output().unwrap();
        (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn register(r: &Repo, pid: u32, session: &str, cwd: &str, started: u64) {
        let dir = r.dir.join(".claude/sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let entry = serde_json::json!({ "pid": pid, "sessionId": session, "cwd": cwd, "name": "api-auth", "startedAt": started });
        std::fs::write(dir.join(format!("{pid}.json")), entry.to_string()).unwrap();
    }

    fn has_node() -> bool {
        std::process::Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success())
    }

    #[test]
    fn a_reopened_thread_resumes_its_conversation_by_id_or_starts_with_its_goal() {
        let Some(r) = Repo::new("thread-reopen") else { return };
        if !has_node() {
            return;
        }
        r.with_branch("other", "a");
        let first = run_thread(&r, "the briefing", None, StartMode::New);
        assert!(first.trim_end().ends_with("claude --dangerously-skip-permissions --name api-auth the briefing"), "{first}");
        let wt = format!("{}/.sbxw-worktrees/api-auth", r.root.display());

        // Reopened with nothing to resume: the goal, said as a restart.
        let again = run_thread(&r, "restart: the briefing", None, StartMode::Reopen);
        assert!(again.contains("no conversation of thread api-auth to resume: starting it again with its goal"), "{again}");
        assert!(again.trim_end().ends_with("--name api-auth restart: the briefing"), "{again}");

        // Its last session, gone, with a transcript: resumed by id, in a
        // shared worktree too (where --continue would pick anyone's).
        let sid = "0f1e2d3c-0000-4000-8000-000000000001";
        register(&r, 999_999_999, sid, &wt, 2);
        register(&r, 999_999_998, "0f1e2d3c-0000-4000-8000-000000000000", &wt, 1);
        let projects = r.dir.join(".claude/projects").join(wt.replace(|c: char| !c.is_ascii_alphanumeric(), "-"));
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(projects.join(format!("{sid}.jsonl")), "{}\n").unwrap();
        let resumed = run_thread(&r, "restart: the briefing", None, StartMode::Reopen);
        assert!(resumed.trim_end().ends_with(&format!("--name api-auth --resume {sid}")), "{resumed}");

        // A new plan's first start never resumes an old conversation.
        let fresh = run_thread(&r, "a new briefing", None, StartMode::New);
        assert!(fresh.trim_end().ends_with("--name api-auth a new briefing"), "{fresh}");

        // Its model and effort, on a resume as on a start; an effort only
        // when this Claude Code has the option, else its default, said.
        let flags = ClaudeFlags { model: Some(ModelId::parse("claude-opus-5-5").unwrap()), effort: Some(Effort::High), ..Default::default() };
        let (out, _) = run_thread_with(&r, "restart: the briefing", None, StartMode::Reopen, &flags, Some("  --effort <level>  Effort level"));
        assert!(out.trim_end().ends_with(&format!("--name api-auth --model claude-opus-5-5 --effort high --resume {sid}")), "{out}");
        let (out, _) = run_thread_with(&r, "a new briefing", None, StartMode::New, &flags, Some("  --effort <level>  Effort level"));
        assert!(out.trim_end().ends_with("--name api-auth --model claude-opus-5-5 --effort high a new briefing"), "{out}");
        let (out, err) = run_thread_with(&r, "a new briefing", None, StartMode::New, &flags, Some("  --model <model>"));
        assert!(out.trim_end().ends_with("--name api-auth --model claude-opus-5-5 a new briefing"), "{out}");
        assert!(err.contains("no --effort option") && err.contains("api-auth starts on its default effort, not high"), "{err}");

        // A resumed conversation keeps the model it last ran on (its
        // transcript's last assistant entry of the main conversation), not
        // the thread's: no switch in the middle of a conversation.
        let line = |model: &str, extra: &str| format!(r#"{{"type":"assistant"{extra},"message":{{"model":"{model}","content":[]}}}}"#);
        let transcript = [line("claude-opus-5-5", ""), line("claude-sonnet-5-5", ""), line("claude-haiku-5-5", r#","isSidechain":true"#), line("<synthetic>", r#","isApiErrorMessage":true"#), "{}".into()].join("\n");
        std::fs::write(projects.join(format!("{sid}.jsonl")), transcript + "\n").unwrap();
        let opus = || Some(ModelId::parse("claude-opus-5-5").unwrap());
        let ids = |l: &[&str]| Some(l.iter().map(|m| ModelId::parse(m).unwrap()).collect::<Vec<_>>());
        let (out, err) = run_thread_with(&r, "restart: the briefing", None, StartMode::Reopen, &ClaudeFlags { model: opus(), ..Default::default() }, None);
        assert!(out.trim_end().ends_with(&format!("--name api-auth --model claude-sonnet-5-5 --resume {sid}")), "{out}");
        assert!(err.contains("keeps the model of its conversation, claude-sonnet-5-5 (not claude-opus-5-5)"), "{err}");
        // Served: kept. No longer served: the thread's model, said.
        let served = ClaudeFlags { model: opus(), served: ids(&["claude-opus-5-5", "claude-sonnet-5-5"]), ..Default::default() };
        let (out, _) = run_thread_with(&r, "restart: the briefing", None, StartMode::Reopen, &served, None);
        assert!(out.trim_end().ends_with(&format!("--model claude-sonnet-5-5 --resume {sid}")), "{out}");
        let retired = ClaudeFlags { model: opus(), served: ids(&["claude-opus-5-5", "claude-sonnet-5-5-x"]), ..Default::default() };
        let (out, err) = run_thread_with(&r, "restart: the briefing", None, StartMode::Reopen, &retired, None);
        assert!(out.trim_end().ends_with(&format!("--model claude-opus-5-5 --resume {sid}")), "{out}");
        assert!(err.contains("ran on claude-sonnet-5-5, which is no longer served: it resumes on claude-opus-5-5"), "{err}");
        // A fresh start is the thread's model, whatever an old transcript says.
        let (out, _) = run_thread_with(&r, "a new briefing", None, StartMode::New, &served, None);
        assert!(out.trim_end().ends_with("--name api-auth --model claude-opus-5-5 a new briefing"), "{out}");
    }

    #[test]
    fn a_session_still_running_without_a_pane_is_stopped_not_doubled() {
        let Some(r) = Repo::new("thread-orphan") else { return };
        if !has_node() {
            return;
        }
        r.with_branch("other", "a");
        run_thread(&r, "the briefing", None, StartMode::New);
        let wt = format!("{}/.sbxw-worktrees/api-auth", r.root.display());
        // The session sbxw lost its terminal to: still running, as the thread.
        // `--name api-auth` on its command line, as `claude` has it.
        let orphan = || -> u32 {
            let out = std::process::Command::new("bash")
                .args(["-c", "SBXW_THREAD=api-auth bash -c 'sleep 60; :' claude --name api-auth >/dev/null 2>&1 & echo $!"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
        };
        let gone = |pid: u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            stat.is_empty() || stat.split_whitespace().nth(2) == Some("Z")
        };
        let sid = "0f1e2d3c-0000-4000-8000-00000000000a";
        let pid = orphan();
        register(&r, pid, sid, &wt, 5);
        let out = run_thread(&r, "restart: the briefing", None, StartMode::Reopen);
        assert!(out.contains(&format!("already has a session running in this sandbox (pid {pid})")), "{out}");
        assert!(out.contains(&format!("--resume {sid} [sbxw] Your session was stopped and resumed here")), "its conversation goes on here: {out}");
        assert!(out.contains("still on disk, uncommitted") && out.contains("git status"), "{out}");
        assert!(gone(pid), "the first session was stopped");

        // The thread's name in the environment alone is not enough: not the
        // session sbxw started (no --name), so it is left alone.
        let out = std::process::Command::new("bash")
            .args(["-c", "SBXW_THREAD=api-auth bash -c 'sleep 60; :' >/dev/null 2>&1 & echo $!"])
            .output()
            .unwrap();
        let half: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        register(&r, half, "0f1e2d3c-0000-4000-8000-00000000000c", &wt, 5);
        let out = run_thread(&r, "restart: the briefing", None, StartMode::Reopen);
        assert!(!out.contains("already has a session"), "{out}");
        assert!(!gone(half));
        let _ = std::process::Command::new("kill").arg(half.to_string()).status();

        // A process that is not the thread (a recycled pid) is left alone.
        let other = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        register(&r, other.id(), "0f1e2d3c-0000-4000-8000-00000000000b", &wt, 6);
        let out = run_thread(&r, "restart: the briefing", None, StartMode::Reopen);
        assert!(!out.contains("already has a session"), "{out}");
        assert!(!gone(other.id()));
        let mut other = other;
        let _ = other.kill();
        let _ = other.wait();

        // At a new plan's first start the stray session is stopped too, and
        // the thread starts fresh with its briefing.
        let pid = orphan();
        register(&r, pid, sid, &wt, 7);
        let out = run_thread(&r, "a new briefing", None, StartMode::New);
        assert!(out.contains("already has a session running"), "{out}");
        assert!(out.trim_end().ends_with("--name api-auth a new briefing"), "{out}");
        assert!(gone(pid));
    }

    #[test]
    fn script_output_is_read_as_fields_or_an_error() {
        let f = script_fields("worktree=/w/.sbxw-worktrees/a\nbranch=sbxw/a\ndirty=2\nhas_branch=1\nahead=3\n").unwrap();
        let st = ThreadStatus::from_fields(&f);
        assert_eq!((st.dirty, st.ahead, st.has_branch), (2, 3, true));
        assert_eq!(script_fields("error=conflict in a.rs\n").unwrap_err(), "conflict in a.rs");
    }

    #[test]
    fn a_codemap_session_carries_its_url_and_prompt_as_arguments() {
        let a = codemap_run_args(&sb(), "7682", "/codemap-lens a; b");
        assert_eq!(&a[6..], ["sbxw-codemap", "7682", "myapp", "/codemap-lens a; b"]);
        assert!(!a[5].contains("codemap-lens") && !a[5].contains("myapp"));
    }

    #[test]
    fn the_test_queue_scripts_probe_a_commit_and_run_it_in_their_own_checkout() {
        let ok = |c: &mut std::process::Command| c.output().map(|o| o.status.success()).unwrap_or(false);
        if !ok(std::process::Command::new("git").arg("--version")) || !ok(std::process::Command::new("timeout").arg("--version")) {
            return;
        }
        let d = std::env::temp_dir().join(format!("sbxw-testq-script-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let r = d.join("repo");
        std::fs::create_dir_all(r.join("crates/a")).unwrap();
        std::fs::write(r.join("crates/a/x"), "1").unwrap();
        std::fs::write(r.join("README"), "r").unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&r)
                .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "init.defaultBranch=main"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        let head = git(&["rev-parse", "HEAD"]);
        let tree = git(&["rev-parse", "HEAD^{tree}"]);
        // The script's probes, faked first on its PATH: no step depends on
        // this machine's disk. `df` says what `free_kb` holds; `du` adds up
        // the files' own sizes (no block or folder sizes, which differ from
        // one filesystem to another).
        let bin = d.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let free = d.join("free_kb");
        let set_free = |kb: u64| std::fs::write(&free, kb.to_string()).unwrap();
        set_free(1 << 30);
        let fake = |name: &str, body: String| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(bin.join(name), body).unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        fake("df", format!("#!/bin/sh\necho 'Filesystem 1024-blocks Used Available Capacity Mounted'\necho \"fake 1 1 $(cat '{}') 1% /\"\n", free.display()));
        fake("du", "#!/bin/sh\nfor p do :; done\nfind \"$p\" -type f -printf '%s\\n' | awk -v p=\"$p\" '{s += $1} END {printf \"%d\\t%s\\n\", (s + 1023) / 1024, p}'\n".into());
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let run = |args: &[String]| {
            let out = std::process::Command::new("bash").env("HOME", &d).env("PATH", &path).args(["-c", &args[5]]).args(&args[6..]).output().unwrap();
            (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let ws = r.to_str().unwrap();
        let (code, out) = run(&tests_probe_args(&sb(), ws, "main"));
        assert_eq!(code, Some(0), "{out}");
        assert_eq!(out, format!("commit={head}\ntree={tree}\n"));
        let (code, out) = run(&tests_probe_args(&sb(), ws, "no-such-branch"));
        assert_eq!(code, Some(4), "{out}");
        assert!(out.contains("error=no-such-branch is not a commit"), "{out}");
        // The command sees the checkout as its cwd, the build dir and the commit.
        let cmd = "test -f crates/a/x && echo \"target=$SBXW_TEST_TARGET\" && echo \"commit=$SBXW_TEST_COMMIT\" && echo \"$1\"";
        // Bounds no test machine reaches: nothing is cleaned, nothing refused.
        let roomy = SpaceBounds { cap_kb: u64::MAX / 2, low_kb: 0, need_kb: 0 };
        let args = tests_run_args(&sb(), ws, "a", &head, cmd, "t-1-1", 5, roomy, 60);
        assert!(!args[5].contains("crates/a"), "the command is an argument");
        let (code, out) = run(&args);
        assert_eq!(code, Some(0), "{out}");
        assert!(out.contains(TESTS_LOG_MARK) && out.contains(&format!("commit={head}")) && out.contains("/.sbxw/tests/target"), "{out}");
        assert!(r.join(".sbxw-worktrees/.tests/crates/a/x").is_file());
        // The heavy-job lock: the command is told it holds it (a
        // scripts/run-suite.sh it starts does not wait for its parent), and
        // the holder file says who holds it, for a run that waits.
        let lock = d.join(".sbxw/tests/queue.lock");
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, "echo \"held=$SBXW_HEAVY_LOCK_HELD\"; cat \"$HOME/.sbxw/tests/queue.lock.holder\"", "t-1-2", 5, roomy, 60));
        assert_eq!(code, Some(0), "{out}");
        assert!(out.contains(&format!("held={}\n", lock.display())), "{out}");
        assert!(out.contains(&format!(" the test queue, run t-1-2 of a at {}\n", &head[..10])), "{out}");
        // SBXW_TEST_FAILURES: a file beside the log, empty before the run;
        // its lines come back marked, before the log's path (a last line
        // with no newline too). Over the bound, or a symlink, they do not,
        // and a mark says why. It goes with its job's logs.
        let fails = d.join(".sbxw/tests/logs/a/f-1-1.failures.jsonl");
        std::fs::write(&fails, "stale\n").unwrap();
        let write = "test ! -s \"$SBXW_TEST_FAILURES\" && printf '{\"name\":\"a\"}\\n{\"name\":\"b\"}' > \"$SBXW_TEST_FAILURES\"; exit 1";
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, write, "f-1-1", 5, roomy, 60));
        assert_eq!(code, Some(1), "{out}");
        let marked: Vec<&str> = out.lines().filter_map(|l| l.strip_prefix(TESTS_FAILED_MARK)).collect();
        assert_eq!(marked, ["{\"name\":\"a\"}", "{\"name\":\"b\"}"], "{out}");
        assert!(out.find(TESTS_FAILED_MARK) < out.find(TESTS_LOG_MARK), "{out}");
        let log = out.lines().find_map(|l| l.strip_prefix(TESTS_LOG_MARK)).unwrap_or_default();
        assert_eq!(log.replace(".log", ".failures.jsonl"), fails.to_string_lossy(), "beside its log");
        let big = format!("head -c {} /dev/zero | tr '\\0' x > \"$SBXW_TEST_FAILURES\"; exit 1", TESTS_FAILED_MAX_BYTES + 1);
        let (_, out) = run(&tests_run_args(&sb(), ws, "a", &head, &big, "f-2-1", 5, roomy, 60));
        assert!(!out.contains(TESTS_FAILED_MARK) && out.contains(&format!("{TESTS_FAILED_SKIPPED_MARK}oversized\n")), "{out}");
        let link = "rm \"$SBXW_TEST_FAILURES\"; ln -s /etc/hostname \"$SBXW_TEST_FAILURES\"; exit 1";
        let (_, out) = run(&tests_run_args(&sb(), ws, "a", &head, link, "f-3-1", 5, roomy, 60));
        assert!(!out.contains(TESTS_FAILED_MARK) && out.contains(&format!("{TESTS_FAILED_SKIPPED_MARK}unreadable\n")), "{out}");
        let (_, out) = run(&tests_run_args(&sb(), ws, "a", &head, "true", "f-4-1", 5, roomy, 60));
        assert!(!out.contains("sbxw-failed"), "nothing written, nothing said: {out}");
        // A rerun alone: the same command, the tests to run in
        // SBXW_TEST_ONLY (data, an argument, never script), the results file
        // in SBXW_TEST_ALONE passed back marked, the whole rerun's seconds in
        // SBXW_TEST_ALONE_LIMIT, and no failures file.
        let only = "{\"suite\":\"js\",\"name\":\"$(touch pwned) `x`\"}";
        let rerun = r#"echo "failures=${SBXW_TEST_FAILURES:-none} limit=$SBXW_TEST_ALONE_LIMIT"; cat "$SBXW_TEST_ONLY"; test ! -s "$SBXW_TEST_ALONE" && printf '{"name":"a","outcome":"passed"}' > "$SBXW_TEST_ALONE"; exit 1"#;
        let args = tests_alone_args(&sb(), ws, "a", &head, rerun, "f-6", 5, roomy, 600, only);
        assert_eq!((args[6].as_str(), args.len()), ("sbxw-tests-alone", 17));
        assert!(!args[5].contains("pwned"), "the tests are an argument");
        let (code, out) = run(&args);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.contains("failures=none limit=600\n") && out.contains(only), "{out}");
        assert!(!r.join(".sbxw-worktrees/.tests/pwned").exists() && !d.join("pwned").exists(), "a test name is never run");
        let marked: Vec<&str> = out.lines().filter_map(|l| l.strip_prefix(TESTS_ALONE_MARK)).collect();
        assert_eq!(marked, ["{\"name\":\"a\",\"outcome\":\"passed\"}"], "{out}");
        assert!(out.find(TESTS_ALONE_MARK) < out.find(TESTS_LOG_MARK) && !out.contains(TESTS_FAILED_MARK), "{out}");
        let alone_log = out.lines().find_map(|l| l.strip_prefix(TESTS_LOG_MARK)).unwrap_or_default().to_string();
        assert!(alone_log.ends_with("/logs/a/f-6-alone.log"), "beside the job's attempts: {alone_log}");
        let alone_files = ["f-6-alone.log", "f-6-alone.only.jsonl", "f-6-alone.alone.jsonl"].map(|f| d.join(".sbxw/tests/logs/a").join(f));
        assert!(alone_files.iter().all(|f| f.is_file()), "{alone_files:?}");
        // Nested in a battery (the queue running its own tests), the
        // caller's environment holds the other mode's variables: a rerun
        // still sees no failures file, and a normal run no rerun.
        let nested = |args: &[String]| {
            let other = [("SBXW_TEST_FAILURES", "/outer/failures"), ("SBXW_TEST_ONLY", "/outer/only"), ("SBXW_TEST_ALONE", "/outer/alone"), ("SBXW_TEST_ALONE_LIMIT", "7")];
            let out = std::process::Command::new("bash").env("HOME", &d).env("PATH", &path).envs(other).args(["-c", &args[5]]).args(&args[6..]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let out = nested(&tests_alone_args(&sb(), ws, "a", &head, rerun, "f-8", 5, roomy, 600, only));
        assert!(out.contains("failures=none limit=600\n") && out.contains(only) && out.contains(TESTS_ALONE_MARK), "{out}");
        let seen = r#"echo "only=${SBXW_TEST_ONLY:-none} alone=${SBXW_TEST_ALONE:-none} limit=${SBXW_TEST_ALONE_LIMIT:-none} failures=$SBXW_TEST_FAILURES""#;
        let out = nested(&tests_run_args(&sb(), ws, "a", &head, seen, "f-9-1", 5, roomy, 60));
        let own = d.join(".sbxw/tests/logs/a/f-9-1.failures.jsonl");
        assert!(out.contains(&format!("only=none alone=none limit=none failures={}\n", own.display())), "{out}");
        let big = format!("head -c {} /dev/zero | tr '\\0' x > \"$SBXW_TEST_ALONE\"; exit 1", TESTS_FAILED_MAX_BYTES + 1);
        let (_, out) = run(&tests_alone_args(&sb(), ws, "a", &head, &big, "f-7", 5, roomy, 60, only));
        assert!(!out.contains(TESTS_ALONE_MARK) && out.contains(&format!("{TESTS_ALONE_SKIPPED_MARK}oversized\n")), "{out}");
        let (_, _) = run(&tests_run_args(&sb(), ws, "a", &head, "true", "f-5-1", 1, roomy, 60));
        assert!(!fails.exists(), "an old job's failures file goes with its log");
        assert!(alone_files.iter().all(|f| !f.exists()), "and so do its rerun's files");
        // Again on the same checkout, failing; then over its limit.
        let (code, _) = run(&tests_run_args(&sb(), ws, "a", &head, "exit 7", "t-2-1", 5, roomy, 60));
        assert_eq!(code, Some(7));
        let (code, _) = run(&tests_run_args(&sb(), ws, "a", &head, "sleep 5", "t-3-1", 5, roomy, 1));
        assert_eq!(code, Some(124));
        let (code, out) = run(&tests_run_args(&sb(), "/nonexistent/ws", "a", &head, "true", "t-4-1", 5, roomy, 60));
        assert_eq!(code, Some(3));
        assert!(out.contains(TESTS_ERROR_MARK), "{out}");

        // The build cache, bounded. The command sees CARGO_INCREMENTAL=0, and
        // the log's first line says the cache's size and what was cleaned.
        let tgt = d.join(".sbxw/tests/target");
        let log_of = |out: &str| std::fs::read_to_string(out.lines().find_map(|l| l.strip_prefix(TESTS_LOG_MARK)).unwrap()).unwrap();
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, "echo \"inc=$CARGO_INCREMENTAL\"", "t-5-1", 5, roomy, 60));
        assert_eq!(code, Some(0), "{out}");
        assert!(out.contains("inc=0"), "the queue's runs build without incremental data: {out}");
        assert!(log_of(&out).starts_with("sbxw: build cache 0.0 GB, ") && log_of(&out).contains("cleaned before the run: nothing\n"), "{}", log_of(&out));
        // Over a cap of 40 KB (a folder takes a few KB): the incremental data
        // goes first, then the rest.
        // A symlink in it is removed, never followed: what it points to stays.
        let outside = d.join("outside");
        std::fs::create_dir_all(outside.join("incremental")).unwrap();
        std::fs::write(outside.join("keep"), "x").unwrap();
        let fill = |rel: &str, kb: usize| {
            let p = tgt.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![b'x'; kb * 1024]).unwrap();
        };
        fill("crates/debug/incremental/s-1/a", 64);
        fill("crates/debug/deps/libx.rlib", 1);
        std::os::unix::fs::symlink(&outside, tgt.join("crates/debug/link")).unwrap();
        let bounded = |cap_kb| SpaceBounds { cap_kb, low_kb: 0, need_kb: 0 };
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, "true", "t-6-1", 5, bounded(40), 60));
        assert_eq!(code, Some(0), "{out}");
        assert!(log_of(&out).contains("cleaned before the run: its incremental data\n"), "{}", log_of(&out));
        assert!(!tgt.join("crates/debug/incremental").exists() && tgt.join("crates/debug/deps/libx.rlib").exists(), "incremental data only");
        fill("crates/debug/deps/liby.rlib", 64);
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, "true", "t-7-1", 5, bounded(40), 60));
        assert_eq!(code, Some(0), "{out}");
        assert!(log_of(&out).contains("cleaned before the run: all of it\n"), "{}", log_of(&out));
        assert!(tgt.is_dir() && std::fs::read_dir(&tgt).unwrap().next().is_none(), "the cache is empty, and still there");
        assert!(outside.join("keep").is_file() && outside.join("incremental").is_dir(), "nothing outside the cache is touched");
        // Under the low mark of free space, a small cache is cleaned too:
        // and as the disk stays as full, all of it.
        fill("crates/debug/incremental/s-2/a", 8);
        set_free(10);
        let low = SpaceBounds { cap_kb: 1000, low_kb: 50, need_kb: 0 };
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, "true", "t-8-1", 5, low, 60));
        assert_eq!(code, Some(0), "{out}");
        assert!(log_of(&out).contains("cleaned before the run: all of it\n"), "{}", log_of(&out));
        // Less free than a run needs, even after cleaning: it does not start.
        set_free(2 << 20);
        let starved = SpaceBounds { cap_kb: 40, low_kb: 0, need_kb: 5 << 20 };
        fill("crates/debug/incremental/s-3/a", 64);
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, "touch ran", "t-9-1", 5, starved, 60));
        assert_eq!(code, Some(3), "{out}");
        let said = out.lines().find_map(|l| l.strip_prefix(TESTS_ERROR_MARK)).unwrap_or_default();
        assert_eq!(said, "not run: 2.0 GB free on the sandbox's disk, 5.0 GB needed; the build cache was cleaned (its incremental data) and it is still too little");
        assert!(!r.join(".sbxw-worktrees/.tests/ran").exists(), "the command did not run");
        set_free(1 << 30);
        // A run that fails with the OS's no-space error is marked, with the room left.
        let (code, out) = run(&tests_run_args(&sb(), ws, "a", &head, "echo 'error: No space left on device (os error 28)'; exit 101", "t-10-1", 5, roomy, 60));
        assert_eq!(code, Some(101));
        assert!(out.lines().any(|l| l.strip_prefix(TESTS_NOSPACE_MARK).is_some_and(|kb| kb.parse::<u64>().is_ok())), "{out}");
        let (_, out) = run(&tests_run_args(&sb(), ws, "a", &head, "echo 'No space left on device'", "t-11-1", 5, roomy, 60));
        assert!(!out.contains(TESTS_NOSPACE_MARK), "a run that passed is not marked: {out}");
        let _ = std::fs::remove_dir_all(&d);
    }

}
