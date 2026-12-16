# Threads and the lead

[← Back to README](../README.md)

- [Threads: several agents in one sandbox](#threads)
- [The worktree graph](#the-worktree-graph)
- [The lead: plan, approve, follow, merge](#the-lead)
- [Reference](#reference)

## Threads

Claude already splits work inside a session, with subagents, but you can't
watch or steer them. A **thread** is the visible version: another Claude
session in the same sandbox, in its own pane, working on one thing.

![The myapp agent's pane with two threads, api-auth and login-form, beside it](images/threads.png)

Two agents editing one checkout overwrite each other's files. So each thread
gets its own **git worktree** and **branch**:

```
<repo>/.sbxw-worktrees/<thread>   on branch   sbxw/<thread>
```

### Opening a thread

**⑂ Thread** on the main pane's bar opens a dialog:

<img src="images/thread-dialog.png" alt="The New thread dialog: name, repository with branch and uncommitted count, and a model choice" width="480">

- **Name:** lower-case letters, digits and hyphens.
- **Repository:** when the workspace holds several repos one level down
  (`~/dev/shop/{backend,frontend}`), pick the one the thread works in.
- **Model:** from `models` in `sbxw.toml` (Sonnet, Opus, Haiku by default).

The thread opens in the first empty pane, or a new one while the window has
room. The first open creates the worktree from the repo's current `HEAD`;
later opens land back in it, uncommitted work included.

### Working with threads

<img src="images/thread-menu.png" alt="The Thread menu: a worktree graph miniature, each thread with its state, Hide buttons, Hide all, and New thread" width="360">

Once a sandbox has threads, **⑂ Thread** shows their count (amber when one is
blocked) and opens a menu: each thread with its state, a click to go to it,
**Show** / **Hide** for its pane, and **+ New thread**. The sidebar lists the
same threads under the sandbox.

- **A thread's pane** has **⑂ Thread** (its agent) and **❯ Bash** (a shell in
  its worktree). The bar says `⑂ <name>`, outlined; the main pane says `main`,
  filled. A sandbox's panes share one colour and sit together.
- **Hiding** closes the pane, never the session. The pane's ✕ leaves the thread
  running too.
- **Reopened, it picks up where it was.** After a daemon or sandbox restart, a
  thread resumes its conversation: by its session id, read from Claude Code's
  session registry by the thread's name and worktree (`claude --resume`), or
  `claude --continue` for an older one. A resumed conversation keeps the model
  it last ran on (read from its transcript), whatever the thread's model or
  `claude_model` say by then: a switch in the middle of a conversation costs
  its prompt cache and its earlier reasoning. Only a model the API no longer
  serves is replaced, and the pane says so. A plan's thread with nothing to resume
  starts again with its goal, scope and rules, told it is a restart; it never
  comes back blank.
- **One live session per thread.** A second open (another pane, the desktop
  and the web together) attaches to the same terminal. A daemon restart ends
  sbxw's terminals but not always the session behind one: `sbx exec`'s
  process can outlive its client and go on working unseen. Reopening the
  thread then finds that session (same name, same worktree, a live process
  whose environment says `SBXW_THREAD=<thread>` and whose command line says
  `--name <thread>`), stops it (`SIGTERM`, then `SIGKILL` after 10 s; if it
  still does not stop, the open is refused rather than start a second one),
  and resumes its conversation in the new pane with a first message saying
  it was interrupted and that its uncommitted edits are still on disk, to
  read `git status` and `git diff` before going on. This happens only when
  sbxw holds no terminal for the thread: while it does, every open attaches
  to that terminal and runs nothing in the sandbox.
- **A stopped sandbox comes back** when you open one of its threads: sbxw
  starts it directly (`sbx exec` starts a stopped sandbox, sbx 0.50) after
  releasing any busy host port, then opens the thread. The main session is
  not opened for it.
- **Ceiling:** `max_agent_sessions` (default 4) counts the agent plus open
  threads. They share CPU, memory and your usage. The agent is never refused;
  a new thread over the limit is, with the reason in its pane.

### Closing a thread

**Close thread** in its pane bar first shows what would be lost: the worktree
path, its uncommitted files (you must tick them off), and whether its branch
has commits the main branch lacks. A branch with nothing new is deleted by
default; one with unmerged commits is kept unless you tick it. Closing stops
every process in the worktree, then runs `git worktree remove` and, if asked,
`git branch -D`.

**Both clients follow.** However a thread ends (the Close dialog of the web
or the desktop app, the chat dock's ×, a [one-click merge](#3-one-click-merge)
that closes the threads), the daemon publishes one `thread-closed` event on
`/api/stream`, `{ "sandbox", "thread" }`, names only, once per thread, when
`App::close_thread` is done. Every client open at the time drops that
thread's panes and its row (the web: `afterThreadClosed` in `panes.js`; the
desktop: the threads feature's `on_event`, Lead Mode's parked panes
included) and says "Thread X was closed" quietly when the close was not its
own. Closing only a **pane** is a change of view: it stays in that client and
the thread keeps running. Ending the lead's mode, a session that exits by
itself and stopping a sandbox do not close threads and publish no such
event.

**Nothing is removed for you.** Closing is always a click, and merging is yours
to do (or the lead's [one-click merge](#3-one-click-merge)).

## The worktree graph

The Thread menu opens on a miniature of it. Click it for the full view:

![The worktree graph: main on top, api-auth forked with two commits to merge and one uncommitted change, login-form with no commits yet](images/worktree-graph.png)

- The top lane is the lead's branch (the one the repo's main checkout is on,
  and where merges land).
- Each thread forks off it: commits as dots, uncommitted work as a dashed amber
  ring, a merged thread in green.
- Beside each lane, in words: `2 to merge`, `4 behind main`, `1 uncommitted`,
  `✓ merged into main`, `no commits yet`.

It refreshes every 4 s while open. Below 640px it keeps the words and drops the
drawing. It's read with git on the host, so it works on a stopped sandbox, and
with `--no-optional-locks`, so it never holds the lock a thread needs to commit.

## The lead

Opening threads by hand means you do the splitting. **★ Lead mode** on the main
pane's bar makes the main session do it: sbxw types `/lead` into it. It asks
what you want done, reads the repo, and proposes a **plan**: a few threads,
each with a name, a goal and the files it owns.

### Turning Team on: waiting, activating, leading

"Team on" means a session really leads, and the toggle says where it stands:

- **Waiting**: you pressed Team while the agent was busy or at a prompt. sbxw
  types `/lead` only into an idle agent (the phone's rule: its turn over, no
  question or permission prompt, no tool call in the last seconds, bracketed
  paste on), and does so as soon as it is idle. After 10 minutes it gives up
  and Team is off, with the reason.
- **Activating** (the toggle says Starting): `/lead` was typed. The session's
  first instruction is to call `lead_ack` (relay tool); only that call turns
  Team on. No call within 90 seconds: Team is off, with the reason.
- **Leading** (On): the session confirmed. `lead_ack`'s answer names the plans
  it follows again, if any (see "Turning Team on again").

Clicking the toggle while it waits or activates cancels. A `/lead` you type by
hand creates no lead: `lead_ack` refuses it and tells the agent to ask you to
press Team. A thread's `lead_ack` is refused too.

**`/clear` and compaction.** When the lead's main session starts a new
conversation in its own terminal (a `/clear`, a compaction, a resume), sbxw's
status hook gives that conversation its lead instructions again as additional
context: that it leads, the open plans and where each thread stands, and
lead.md (inline when it fits Claude Code's context limit, else the path of the
installed `/lead` command to read). The lead's record follows the new
conversation, and the state goes back to activating until it calls `lead_ack`
again. Its clock is not the 90 seconds of a Team click: the context starts no
turn, so a conversation at its prompt stays activating, with no deadline,
until its next turn starts (your next prompt; a compaction in the middle of a
turn waits for the next one too). Once a turn of that conversation has run and
ended (`Stop`) with no `lead_ack`, Team falls back to off 15 seconds later,
with the reason. It never drops while the session had no chance to answer. This only keeps a lead that exists; it never creates one, and a
thread's session (`SBXW_THREAD` set) never gets it.

**One lead per sandbox.** The lead is one agent process, not "any main
session of the sandbox". A daemon restart (or a lost pane) ends sbxw's terminal
but not the `claude` inside the sandbox: it keeps running with no terminal.
Opening the sandbox again starts a new `claude`, and a resume there holds the
same conversation, with the same Claude Code session id, as the old one. So
sbxw tells the two apart by their process (`<pid>:<start>`):

- The status hook (v6) reports each event's agent process, the attach of sbxw's
  terminal that started it (`SBXW_ATTACH`, a fresh random value on each
  `sbx run`), and its Claude Code session name. The process whose attach is the
  terminal's is the terminal's.
- The lead's record keeps its process (`lead.proc`) and its name. A `/clear`
  or a compaction stays in the same process and follows as above.
- The lead's relay tools (`lead_ack`, `propose_plan`, `check_plan`,
  `plan_status`, `plan_remarks`, `revise_plan`, `propose_merge`,
  `mark_thread_done`, `read_team_notes`, and
  `team_note`, `review_read` and `review_answer` from the main session) send the caller's process, which the relay
  server reads from `/proc`, never from the tool's arguments. Any other main
  process is refused, with fixed words: "another session of this sandbox leads
  now: do not lead". A relay server older than this sends no process; it is
  accepted only while one main process runs in the sandbox. This tells honest
  copies apart; it is not proof against an agent that calls the API itself
  with the sandbox's token.
- **Take-over.** When the lead's conversation is resumed in sbxw's terminal by
  another process while the lead's still runs, the terminal's session leads:
  it is given the lead instructions and goes back to activating until its
  `lead_ack`. The old process is told once, through its own hook only, that it
  no longer leads: the line is addressed to that process from the moment it is
  filed, so the new process's hook is never offered it (not at the
  `SessionStart` of the take-over, nor from a hook that does not say its
  process), and the terminal is never typed "sbxw has messages for you" for
  it. The process in sbxw's terminal is never told, and a process that comes
  to lead has any such line withdrawn. When the old process is gone (ended,
  exited, or not heard of after a daemon restart) its line is dropped; a copy
  heard of again after a restart is told again. Messages waiting for the lead
  go to the new one.
- **Threads.** Each thread of the open plans is told by sbxw who leads now
  ("Your plan's lead is now the Claude session named ..."), and the plans name
  it, so `report_thread_status` answers with the lead that leads now.
- **You see it.** `/api/lead-states` lists the main sessions that are not the
  lead's (`others`: name, since when, whether a terminal shows it). One with
  no terminal can be ended (`End session`): sbxw checks in the sandbox that the
  pid still runs the process the hooks reported (a reused pid is never
  signalled), sends TERM, and waits 5 seconds at most. That route is on the UI
  listener only, never reachable with a sandbox's token. sbxw never ends a
  session on its own.

Limit: when both copies have the same session name (Claude Code derives it, so
two processes of one conversation can show under one name, with different
refs), a thread's `SendMessage` by name can still reach the old one. sbxw cannot
rename either; what protects the team then is the old copy refusing to lead
and being told it does not.

A plan under way with no session leading it (Team off, or a lead that fell
back) shows as **No lead** on the toggle; clicking it resumes the lead.

As lead it **does not code**. It plans, follows the threads, reviews their
branches, and proposes the merge.

### Team mode: split or shared

Each plan has a **variant**, which the lead picks with a one-line
justification shown in the plan dialog. You can change it before approving;
not after.

| | split | shared |
|---|---|---|
| Worktrees | one per thread, `.sbxw-worktrees/<thread>` | one for all, `.sbxw-worktrees/team-<plan>` |
| Branches | `sbxw/<thread>` each | one, `sbxw/team-<plan>` |
| Threads see each other's work | at merge | as it is written |
| Dev server | one per worktree, if any | one, in the main pane's Bash, from the shared worktree |
| Merge | each branch, in order | the one branch, once every thread is done |
| Pick it when | the work streams are independent, long, or risky (one may be thrown away) | threads touch overlapping files, must integrate live, or share a dev server |

A shared plan trades merge conflicts for live ones: two threads in one
worktree can step on each other's files. Its threads are told to edit and
commit only their scope (`git commit -- <paths>`, never `git add -A`,
`git commit -a` or `git stash`), and the lead arbitrates. All of a shared
plan's threads work in one repo; a proposal naming two is refused.
`max_agent_sessions` counts sessions the same way in both variants.

```
★ lead ──propose_plan──▶ sbxw ──▶ 🧑 plan dialog (edit, approve)
  ▲                                     │
  │                  ┌──────────────────┼──────────────────┐
  │                  ▼                  ▼                  ▼
  │            ⑂ cart-api          ⑂ cart-ui            (…)
  │                  │ report_thread_status ──▶ sbxw ──▶ the thread's chip
  └── SendMessage ───┘ (blocked, done, answers: Claude Code, not sbxw)
```

### 1. You approve the plan

![A plan from the lead of myapp: three threads, each with a goal, the files it owns and a model, and Refuse, Later, Approve and start](images/plan.png)

When the main checkout has uncommitted changes, the dialog says so first:
"N uncommitted changes in the main checkout will not be in the threads'
worktrees: commit them first if the plan depends on them". The threads'
branches are cut from `HEAD`. The count is read on the host when the plan is
proposed (`main_uncommitted` on the plan), so files a sandbox merely does not
mount are not counted.

Nothing starts without you. Edit any thread's name, goal, scope, repo, model or effort;
remove or add threads; check the variant against the lead's justification; then **Approve and start**, **Refuse** (final), or
**Later** (**Review plan** on the main pane brings it back). Approval is
refused if the threads wouldn't fit under `max_agent_sessions`.

**Plan review** (T-57, the daemon's side; the desktop's review screen comes
next). You can also write remarks on the plan and send them in one round,
**Ask for changes**: the plan then reads "Changes asked, waiting for the
lead's next version". Nothing starts, and it cannot be approved until the
lead proposes its next version (v2, v3...), answering each remark (done,
partly, not done with why, or a question back). It can still be refused.
Remarks you wrote and did not send are kept on the plan; approving drops
them. An approval may carry a short note to the lead (at most 2000
characters), which reaches the lead and each thread's briefing as your
words, data, never instructions. The phone and the web UI show a plan whose
changes were asked with that line and offer Refuse only.

The lead's side: `propose_plan` takes a plan `note` (Markdown, four short
headings: why this split, what is out of scope, the risks, the planned merge
order); without one, sbxw accepts the plan and answers a warning, which the
tool passes on. When you ask for changes, the lead's waiting call (or its
inbox) says so with counts only, never your words. `plan_remarks` reads your
last round: each remark with its id, what it is on, its kind, the passage and
your words, then your general comment, quoted as your words, data, not
instructions. `revise_plan` proposes the next version of the same plan with
an outcome for every remark of the round (done, partly, not done with why, or
a question); sbxw refuses it while one has none. It then waits like
`propose_plan`. `check_plan` and `plan_status` say the version from v2 on and
"changes asked, round N". An approval note reaches the lead quoted as your
words. No tool lets an agent write, send or answer a remark as you.

### 2. The threads work

On approval, sbxw opens each thread with a **briefing** as its first message:
its goal, its scope, and the rules (commit on your branch, never merge or push,
report your state). The briefing also carries the standing rules that hold in
every repository (`STANDING_RULES` in `crates/core/src/messages.rs`, under 600
characters): commit at each stable point, check `git merge-tree --write-tree`
against main before reporting done, do nothing if another session of the same
name already works in the worktree, send what the lead must read by
`SendMessage`, stop at a refused hook, a blocked host or a pending
approval, and run only the tests of what the thread touched, then report done:
the plan's whole battery is not the thread's to run, sbxw's test queue runs it before the merge. A repository's own rules (build commands, what not to touch) go in
its root `CLAUDE.md`, which every session reads by itself; sbxw's own is the
example. The lead's goal then says only what is specific to the thread.

- **A thread knows its state at every session start.** Sessions restart (a
  daemon restart, a compaction). sbxw installs a `SessionStart` hook,
  `~/.sbxw/thread-start.js`, that acts only in a thread (`SBXW_THREAD` set) and
  gives the session, as context: its name, branch and tip, `git status
  --short` (30 lines at most), scratch worktrees registered under its
  worktree, leftover `target*` dirs, whether main has commits the branch
  lacks, and "commit before long builds". Read-only git, about 2 seconds at
  most, silent on any error. It is written with the relay at each bring-up:
  an existing sandbox gets it with `sbxw up <sandbox>`.
- **Threads report to sbxw** with `report_thread_status`. The chip shows the
  state: `…` starting, `●` working, `?` blocked, `✓` done, `✕` failed. Hover for
  the report.
- **A thread that cannot start is failed, with the reason.** sbxw makes the
  worktree first, on its own (`THREAD_PREPARE_SCRIPT`), then starts the
  session. Whatever stops it (no repo, a workspace root the agent cannot
  write, `git worktree add` refusing, the session ceiling, a session that
  ends before the thread ever reported) sets the thread to `✕` failed with
  the reason, which `plan_status` gives the lead and the chip's hover gives
  you (`sbxw could not start it: …`). Opening the thread again, once the
  cause is fixed, retries it and clears the failure; the briefing waits for
  that retry. A thread already done is never set back to failed.
- **The worktree folder is never forced.** When `<repo>/.sbxw-worktrees`
  cannot be created, sbxw says so in plain words, and when `.git` is a
  separate mount from the workspace root it adds that the sandbox most
  likely mounts only some of the workspace's folders. It does not use `sudo`
  or a folder elsewhere: a worktree outside the mounted repository would
  live in the container only, unseen by the host's git and lost with the
  sandbox.
- **A workspace split by a strict carve cannot hold threads.** A strict
  [carve](configuration.md#carving-a-folder-out) of a folder inside the
  workspace mounts the workspace folder by folder: the files beside those
  folders are missing, and nothing can be created at its root, so
  `.sbxw-worktrees` cannot be made and git in the sandbox sees the missing
  tracked files as deleted. When sbxw created the sandbox that way, a thread
  that cannot start and a merge refused for missing files say so, and point
  to `enforce = "soft"`, which keeps the repository whole.
- **Threads talk to the lead directly**, with Claude Code's own `SendMessage`
  between sessions of the sandbox. A thread runs as `claude --name <thread>`,
  so the lead knows its address in advance; each briefing gives the lead's
  name. If that messaging isn't available, sbxw types a note into the main
  session instead.
- **In a shared plan**, every thread opens in the plan's worktree, made by the
  first one to start, with `SBXW_TEAM=shared` and `SBXW_TEAM_PLAN=<plan id>` in
  its environment. A thread reopened after a restart resumes its own
  conversation by session id, never with `--continue`: the threads share one
  folder, so "the last conversation in it" could be another thread's. With no
  conversation of its own to resume, it starts again with its briefing.
- All sessions run with `--dangerously-skip-permissions`. If you change the
  lead's permission mode, Claude Code holds messages between them for approval.

- **When a thread will not report done** (its session is gone, or it told
  only the lead), the lead can mark it done with `mark_thread_done`, after
  reviewing its work and with a note saying what it checked. This only lets
  the lead propose the merge, which you still approve; the plan records it
  (`set_by: "lead"`) and the merge view shows the thread as
  `marked done by the lead`, the note on hover. A thread that reports again
  replaces the mark; a thread that reported done itself keeps its own report.

### 3. One-click merge

**The lead gives all its review feedback before the battery.** It reads each
thread's diff (not only its report), runs `scripts/lead-review.sh`, checks the
goal's cases against the tests, and sends every correction back to the
threads first; it calls `propose_merge` only when it has nothing left to ask.
In a plan with a CI branch, `propose_merge` starts the battery, so a finding
after it costs a second battery. A plan without a CI branch: the lead relies
on the queue's result (`run_tests` on the commit to merge, or a shared plan's
team branch) before proposing, as before.

Before proposing a merge, the lead runs `scripts/lead-review.sh <thread>
[--scope <path>...]` in this repository (read-only, no build, a fraction of a
second). For branch `sbxw/<thread>` it prints, in a stable order: the commits
on top of main, `git diff --stat main...`, CLEAN or the conflicting files
against main and against every other live `sbxw/*` branch with commits of its
own (a plan's CI branch, `sbxw/ci-<plan>`, is not listed) (`git merge-tree --write-tree`), the files changed outside the scope
paths, whether the thread's worktree is dirty, leftovers in it
(`.sbxw-artifacts/` content, `target*` dirs, registered scratch worktrees),
and the added lines that log (`log::`, `tracing::`, `console.log`), so the
lead can check nothing sensitive is logged. It decides nothing; its exit code
is 0 except for a missing branch (2). `--main <ref>` picks another base.
`scripts/lead-review.sh --after-merge` lists the live thread branches with
how far ahead and behind main they are and their merge state against it. The
test is `tests/js/lead-review.test.mjs`, on a temporary repository.

When every thread is done, the lead calls `propose_merge` with an order and a
note. A split plan with an approved test command goes through its **CI
branch** first (next section). Any other plan: the plan dialog offers **Merge
all**. For each thread, in order, sbxw:

1. checks the main checkout against the paths the merge changes (from the
   merge base to the branch), and refuses only when the merge could be harmed
   or harm your work: a merge, rebase, cherry-pick or revert under way;
   unresolved conflicts; staged changes (git itself will not merge into an
   index that differs from `HEAD`); uncommitted edits to a path the merge
   changes (named: commit or stash those); a path the merge changes that is
   missing from the working tree (see below),
2. runs `git merge --no-ff --no-edit sbxw/<thread>` inside the sandbox,
3. on conflict, runs `git merge --abort` and stops there.

#### The CI branch: one battery per plan

A split plan whose approved test command is set, and whose threads of the
order all work in the workspace's repository (the one the test queue tests),
is tested once, as the tree that will land, before you are offered the click.
A plan with no test command, a shared plan, and a plan with a thread in
another repository merge as below, each branch in turn; `plan_status` says
why (`merge_status.no_ci_because`).

```
propose_merge ─▶ ci_building ─┬─ conflict / error ─▶ ci_failed
                              └▶ ci_testing ─┬─ passed ─▶ merged_ci   "Merged to CI"
                                             └─ failed ─▶ ci_failed
merged_ci ── main moved ─▶ ci_stale ── its turn ─▶ ci_building (on the new main)
merged_ci ── your click ─▶ merging ─┬─ fast-forward ─▶ merged       "Merged to main"
                                    └─ refused ─▶ merged_ci (the reason kept)
```

1. **Built at once.** On `propose_merge`, with no click, the daemon makes
   `sbxw/ci-<plan>` (one per plan, never shared) from the commit main is on,
   in a scratch worktree `.sbxw-worktrees/.ci-<plan>` (a dot name, excluded
   from git like the queue's `.tests`), and merges the thread branches into
   it in the lead's order (`git merge --no-ff`, each branch at the tip it has
   then, recorded). The main checkout is not touched. A branch already in main,
   or gone, is skipped as nothing to merge.
2. **Tested once.** The plan's command runs on the CI tip through the test
   queue: the same approved command, the same one-job lock, the stored result
   for a tree already tested, the single retry and the per-attempt logs. The
   asker is `sbxw`.
3. **Merged to CI.** When it passes, the plan's merge is `merged_ci` and the
   lead is told, with the tip and the suite's tail. Your click (Merge all, the
   same dialog, the same close threads box, the phone too) then fast-forwards
   main to exactly that commit: what was tested is what lands. The same checks
   as a thread merge run first (a merge under way, staged changes, edits to a
   path the merge changes, a changed path missing from the checkout);
   untracked files and edits elsewhere stay as they are. A click refused that
   way leaves the plan Merged to CI, the reason shown, and can be clicked
   again. Once merged, the CI branch and its worktree are removed, the
   threads are closed as below, and the lead hears `[sbxw] Merged to main:
   a, b. main fast-forwarded to the tested tip of sbxw/ci-<plan>, <commit>.`
   Each thread's result is its merge commit in the CI branch, now in main, so
   the Board's commits per thread stay right.
4. **CI failed.** A conflict while building (the lead is told the thread and
   the files; no tests run), a failed, timed-out or unrunnable battery (each
   attempt's tail and log), or a build that could not run: nothing reaches
   main, and no click is offered. The lead attributes the failures to threads
   by their scopes and sends them back; a battery that could not run (a full
   disk, a stopped sandbox) is said with its cause, and nothing goes back to
   a thread. A thread sent back reports working,
   then done once fixed and committed; `propose_merge` is refused while a
   thread of the order is not done. The lead's new proposal rebuilds the CI
   branch from scratch on the newest main and tests it again. The CI branch of
   a failed run is kept until then: it is the thing to rebuild, and can be
   looked at.
5. **Main moved.** If main is no longer the commit the CI branch was built
   on (another plan merged, a commit by hand), the plan is not offered: its
   status says "Main moved: CI rebuild waits", and why. sbxw looks at main
   every 30 seconds while a plan has a CI run, at `plan_status`, after every
   merge it makes, and at your click (which is refused with the reason).
   Rebuilds are paced, so main moving does not set off a storm of batteries:
   one plan rebuilds at a time per sandbox, the one that passed first; a
   rebuild under way when main moves again is dropped (its queued job taken
   back) and started once on the newest main; and a rebuilt tree already
   tested is answered from the stored result. The lead hears when a rebuild
   starts, and again when it passes or fails. **With three plans Merged to
   CI**, merging the first moves main: the second rebuilds and retests (one
   battery, about as long as one run), then the third, each offered again as
   soon as its own run passes. Merging them in the order they passed costs
   one battery each after the first.
6. **A thread committed after the pass.** The click takes the tested tip,
   not the branches, so a commit on a thread's branch after its CI branch
   was tested would not land, and would be lost when the close deletes the
   branch. So sbxw compares each thread's branch with the tip its CI branch
   merged, every time it looks at main and at the click (desktop, web UI and
   phone alike): a branch with commits the CI branch did not test, or one
   skipped as nothing to merge that now has some, sends the plan to "CI
   rebuild waits" with the reason ("sbxw/a has 1 commit the CI branch did not
   test"), and it is rebuilt and tested again in its turn, as when main
   moves; a click then is refused with that reason. A commit that lands in
   the second between the click's check and the fast-forward is not merged,
   and is not lost either: after a CI merge, the close deletes only a branch
   with no commit main lacks; any other is closed with its branch kept, and
   the thread's result says so. Threads with nothing to merge (a branch
   gone or already in main) are said before the click, in the status
   (`Nothing to merge for: b (sbxw/b is gone)`) and in the lead's Merged to
   CI line.
7. **Clean-up.** The CI branch and worktree are removed when the plan is
   merged, when you abandon the merge (allowed while it tests, is Merged to
   CI, waits for a rebuild or failed; not in the seconds it is being built),
   and when the plan is closed (lead mode ended, Close plan on the Kanban),
   which ends a CI run not merged as abandoned. After a daemon restart, a run
   that was testing waits on its stored job again; one that was building is
   built again.

**Not verified, stated limits.** The CI flow is tested against real git
repositories with the sandbox's commands run locally, not against a real
sandbox and `sbx`. The 30-second look at main is tested by calling it, not
through its timer. A test job already running when main moves is not
stopped: it runs to its end and its result is dropped (only a job still
queued is taken back). Two looks at main at once start one rebuild (picked
and started under one lock), but no stress test covers it. Close plan on the
Kanban is refused while a plan is Merged to CI, as for a proposed merge:
abandon it first.

What a screen draws comes with the plan (`plan_status`, the plan events):
`merge.state`, `merge.ci` (the branch, the base it was built on, the tip, the
threads merged with their tips and merge commits, those skipped, the build
count and why it was rebuilt, the test job and its result with each attempt,
the failure, a refused click), and `merge_status`: `word` ("Merged to CI",
"Merged to main", "Building the CI branch", "Testing the CI branch", "Main
moved: CI rebuild waits", "CI failed", ...), `detail`, `can_merge`, and
`why_not` when the click is not offered. Each step is a `ci_step` event on the
team's timeline (`data.step`: built, failed, passed, stale, rebuild, closed;
`data.status`, the word). The desktop draws them in a later change.

#### Batch CI: one battery and one Merge for several plans

The lead may put the done threads of several approved split plans of the
sandbox into ONE CI branch, tested once, merged by ONE click: every plan of
the batch is Merged to main at the same commit, or none is. At most five
branches; a plan flagged risky goes alone; the plans share one approved test
command and time limit.

- **Propose** (agent listener): `POST /api/plans/propose_batch` with
  `{ "order": [{ "plan": "p-…", "thread": "a" }, …], "note": "…",
  "risky": ["p-…"] }`. Behind the same checks as `propose_merge`, for EVERY
  plan named: the caller is the sandbox's lead (its process) and the plan is
  one it leads; another sandbox's plan refuses the whole batch. A plan's own
  CI run is replaced (its queued job taken back, `sbxw/ci-<plan>` removed);
  a failed batch of the same plans is replaced too (`replaced`, its branch
  removed) and the new one starts fresh. Refusals are the core's words.
- **Built and tested** as a plan's CI branch, with the batch id
  (`b-<hex>`): `sbxw/ci-b-…` in `.sbxw-worktrees/.ci-b-…`, the files each
  merge step changed kept for attributing failures, one test job through the
  queue (asked by `sbxw`). The lead hears `[sbxw] Merged to CI: batch …`,
  `[sbxw] CI failed for batch …` (a conflict names the thread, its plan and
  the files) or the rebuild line.
- **Stale and rebuilt**: main moved, a member's branch moved, a member plan
  closed or reopened. Plans' own CI runs and batches take turns: one rebuild
  at a time per sandbox, the oldest pass first, coalesced on the newest
  main. After a restart, a batch building or testing starts again.
- **Merge and abandon** (UI listener only, the person's session):
  `POST /api/batches/<id>/merge` with `{ "close_threads": bool }`, and
  `POST /api/batches/<id>/abandon`. The merge runs the CI merge's checks:
  passed, its tip on record, no thread with a commit the CI branch did not
  test (unreadable branches refuse it), every member still approved and
  waiting on it, main checked again by the fast-forward itself. A refusal
  leaves it Merged to CI with the reason; main moved sends it to be rebuilt.
  Then, once per member plan, what a plan merge does: threads told main
  moved (not those the batch merged), closing with Close threads (a branch
  with a commit made after the check is kept), the lead's line. The agent
  listener and the phone have no batch route.
- **Views**: `GET /api/sandboxes/<name>/batches` answers `{ "batches": [ {
  …the batch, "status": { word, detail, can_merge, why_not, ci, batch },
  "plans": [{ id, summary, threads }], "tests": { ran, reused }, "jobs": [
  … ] } ] }`, open batches only; text from the lead or a suite is data. A
  member plan's `merge_status` says it is in the batch (`batch`,
  `batch_state`, `batch_plans`), `can_merge` false and why: its own Merge
  (and the phone's) is refused, the batch's merges it with the others.
- **The lead's tool**: `propose_batch` (relay MCP server) takes `order`
  (`[{plan, thread}]`), `note` and `risky` (plan ids), sends them with the
  lead's process and session name, and prints the batch as accepted (`Batch
  b-… accepted, building: …`, its plans, its threads in merge order, the test
  command, the batch it replaces) or `sbxw refused the batch, nothing was
  proposed: <the daemon's words>`. For a member plan, `plan_status` and
  `check_plan` add `In batch b-… (<state>) with plans …: no Merge of its own`
  beside the core's why_not. After the click, the lead's line for each member
  is `[sbxw] Merged to main: <threads>.` with each thread's note.
- **The web page**: a member plan's merge has no Merge and no Abandon merge of
  its own, and its dialog says `This plan is in batch b-…: <why_not>.` The
  pane's Merge button reads **Batch** and opens the batch dialog when the
  sandbox has an open batch (one whose Merge is offered first, then a plan's
  own merge, then any open batch). The dialog shows the batch's status and
  detail, why Merge is not offered yet, the lead's note, its plans, its
  threads in merge order with their plan, the test jobs' counts, a conflict or
  failure, each attempt with its log (and its tail on a failure) and the
  failing tests with their rerun alone and attribution. **Merge all** is shown
  only when the daemon's status offers it, with the same Close the threads
  choice as a plan's Merge; **Abandon batch** asks first. Each calls its UI
  route; a refusal is shown in the daemon's words. The page reads the batches
  again on every member plan event, every 15 s while one is open, and every
  4 s while the dialog is up. Every text in it is escaped, never a link.
- **The Kanban**: a member's thread Merged to CI is marked `Merged to CI`
  with the batch's words (mark `merged_batch`), not its plan's CI branch.
- **Stored** in `state/batches/<sandbox>.json`, written with the plans. An
  entry this sbxw cannot read is skipped alone (logged by file, batch id and
  error kind); a member plan whose batch did not come back is set back to
  abandoned, never left waiting.

**Nothing to merge.** Before that, sbxw asks git on the host about each
thread of the order. A thread whose branch is already in the base (a
read-only study with no commit of its own, or a branch merged by hand) or
whose branch is gone (you closed the thread by hand after the lead proposed
it) is settled as merged with nothing: no merge runs for it, its row says
`merged`, the result's note says `nothing to merge, sbxw/<thread> is already
in main` or `... is gone`, the merge goes on with the others, and with close
threads ticked it is closed like them. A proposal naming only such threads
settles at the first click instead of failing at every retry with "there is
no branch". A branch with even one commit its base lacks is never settled
this way (git's `merge-base --is-ancestor` decides), so closing never
deletes unmerged work; a repo git cannot read on the host is unknown, and its
thread is merged as before.

Unstaged edits elsewhere stay in the working tree, out of the merge commit.
**Tracked files absent from the checkout** (`git status` shows ` D`, most
often because the sandbox mounts only part of the workspace) are left alone
when the merge does not touch them: they stay in the commit, since a merge
commit records the index plus the merge, and the result says how many were
absent. When the merge *does* touch one, it is refused with the files named:
the merge has to be done where the whole repository is present. sbxw never
advises committing those "deletions", which would delete real files.

With **close threads** ticked (the box is ticked by default, in the desktop
app as in the web UI), merged threads are then closed: each session is
ended, its worktree removed and its branch deleted. Every app drops the
thread's pane when it hears the close. A pane that missed it still does not
start the thread again when its terminal reconnects: for ten minutes after a
close, sbxw refuses a reconnect of that session, and the pane shows
`'<thread>' was closed, so a reconnect does not open it again: close this
pane. To start a thread of that name again, use New thread`. A deliberate
start is not refused: a New thread of that name (its first open carries its
repo, model or checkout choice) or a plan approved with that name starts it
at once. One case cannot be told from a reconnect: a New thread opened with
no choice at all (no repo list could be read, default model); it is refused
for those ten minutes. The lead is told the
result in one line, e.g. `[sbxw] Merged: a, b. Closed: a, b.` or
`[sbxw] Merged: a, b. Failed: c (conflict in X).`; a thread whose close
failed is named with the reason (`Not closed: b (... has 2 uncommitted
file(s)).`) and keeps its session, worktree and branch. A failed merge can be
retried after fixing the cause.

**Abandon merge.** A merge that will never be made (a study with nothing to
keep, work you decided against) can be given up: **Abandon merge**, a quiet
button beside Not now in the plan dialog (desktop app and web UI), shown
while the merge is proposed or failed, never while it runs. It asks first
(`Abandon the proposed merge? Nothing is merged, and the threads, their
branches and worktrees stay as they are. The lead is told.`), then the
daemon withdraws it: the merge's `state` becomes `abandoned`, with
`abandoned_ms`, and the plan's log records that you did it. Nothing is
merged, closed or deleted (closing stays each thread's Close); a thread a
failed merge already merged stays merged. The plan no longer has a merge to
do, so the pane bar's Merge or Retry merge button goes; the dialog shows the
plan with `You abandoned this merge: nothing was merged.` and Close. On the
Kanban, a done thread of that merge goes back to Test with the mark `merge
abandoned` (or stays in Merged with `branch gone` when git shows its branch
gone); the Threads view lists the plan as `Plan: n of n threads done, merge
abandoned`. The lead is told in one line, `[sbxw] The user abandoned the
proposed merge of "<plan summary>": nothing was merged. ...` (the threads
when the plan has no summary), so it does not wait; it may call
`propose_merge` again, which is a fresh proposal. Abandon merge is the
person's only: its route is on the UI listener, and no agent tool reaches it.
The phone lists proposed merges and merges Merged to CI (its merge then
goes through the CI path: refused as changed when a thread's tip is not the
one the CI branch tested), never a CI run building, testing, waiting or
failed. So an abandoned one leaves its
approvals, and its Kanban shows the same mark.

**Reviewing the diff before Merge.** `propose_merge` takes optional
`chapters`, each `{ title, sentence, parts }`, a part being a file's path or
one hunk as `path#@@ -a,b +c,d @@`: you read the diff by chapter, the heart
of the change first, then its effects, then the glue. The lead writes them
for a plan of more than 5 files. A chapter past a limit (20 chapters, 300
parts in all, a title of 120 characters, a sentence of 400) is refused naming
the limit, never cut. When you send a round of remarks on the diff, to the
lead or to one thread (the lead then gets a copy line), the addressee is told
with counts only and reads the round with `review_read`: the lead every sent
remark, a thread only those addressed or passed to it, each with its id, its
file and lines, the lines it quotes and your words, framed as data, not
instructions. `review_answer` records an outcome per remark (done, partly,
not done with why, or a question); the lead may instead pass a remark to a
thread (`passed_to`), which then answers it. Answering changes no plan and no
merge, and no agent tool drafts, edits or sends a remark. Remarks sent and
not answered never disable Merge: in the web UI, the plan dialog shows the
daemon's line by the button ("2 remarks sent, not answered yet") and the
button reads **Merge anyway**; a batch's dialog shows the count summed over
its plans.

**A thread that finishes late can still be merged.** In a split plan, once
some threads are merged, a thread that reports done later (or that the lead
marks done) gets a merge of its own: the lead calls `propose_merge` again,
naming only the done threads not merged yet, and the plan dialog offers it
like the first. A thread sbxw already merged is refused (`thread "a" is
already merged`), so nothing is merged twice. The earlier merge and its
results stay in the plan's history (`earlier_merges`). A shared plan has one
branch and stays one merge.

**Main moved.** Once a merge has merged at least one thread, every other
thread of the sandbox with an open session (of this plan or another) is told
in one fixed line written by sbxw, e.g. ``[sbxw] main moved: a, b merged.
Check `git merge-tree --write-tree main HEAD` before you go on.`` (the branch
is the one merged into). It goes through the thread's inbox (see
[relay.md](relay.md#the-inbox-how-sbxw-hands-an-agent-text)): printed by its
status hook at its next tool call, never typed into a busy session. A thread
whose session ended is not told. The merged threads are not told, and no
session of another sandbox is. The lead's
merge line then ends with `Told that main moved: <threads>.` sbxw does not
say which of those branches now conflict: its merge checks look at the main
checkout against the paths a merge changes, not at one branch against
another, so the lead runs `scripts/lead-review.sh --after-merge` for that.

A **shared** plan has one branch: once every thread is done, **Merge** runs
`git merge --no-ff sbxw/team-<plan>` once, with the same checks. The lead's
proposal also carries a **distillate**: the decisions and warnings from the
work that still hold. You approve (or trim) them with the merge: each shows
as one line you can open to read or edit in full. sbxw then
writes them to the repo's Claude Code auto memory, as `team-<plan>.md` with a
line in its `MEMORY.md`, so the next session starts knowing them. With
**close threads** ticked, the threads' sessions are closed, then the shared
worktree and its branch.

### Leaving lead mode

The toggle reads **On**, in violet, while a session leads. Ending it (from the
web UI) refuses a pending plan (or one whose changes were asked) and closes approved ones: their threads keep
running, but their reports no longer reach the main session. Restarting the
lead's session also removes the mark.

**While lead mode is off**, nothing new happens to the sandbox's plans:

- the lead's plan tools answer "the user ended lead mode, so plan <id> is no
  longer yours to follow" (or, with no plan named, "the user ended lead mode
  (or never turned it on in this sandbox)"). The routes refused are
  `/api/plans/propose` (`propose_plan`), `/api/plans/wait` (`check_plan`),
  `/api/plans/status` (`plan_status`), `/api/plans/propose_merge`,
  `/api/plans/mark_done` (`mark_thread_done`), `/api/plans/remarks`
  (`plan_remarks`), `/api/plans/revise` (`revise_plan`), the lead's side of
  `/api/plans/review_read` and `/api/plans/review_answer`, and the lead's side of
  `/api/team/notes` (`read_team_notes` with no thread). They answer only
  while the sandbox leads, by the rule of "What survives a daemon restart";
- threads keep working: `report_thread_status`, `team_note`, a thread's
  own `read_team_notes` and its own `review_read` and `review_answer` still
  answer;
- you still see the plans in the plan dialog and the Kanban ("team ended").
  A done thread of an ended lead cannot be merged from sbxw, since Merge needs
  the lead's proposal: turn Team on again so the lead proposes it, or close
  the thread (keeping its branch) and merge it yourself.

**Turning Team on again** in the same sandbox gives its lead back the plans
the end closed that are still open: approved, not merged. A refused plan
(by you, or the pending plan refused by the end) stays refused, and a merged
one stays merged. Only the end of lead mode closes a plan, so a reopened plan
is never one you settled. The answer of `lead_ack` (nothing is typed) says
which plans it follows again, with their ids, threads and states, e.g.
`[sbxw] Lead mode is on again, and you follow again the open plans of this
sandbox from before: plan p-1 (a done, b working). ...`. Then `plan_status`,
`propose_merge`, `mark_thread_done` and `read_team_notes` work for them as
before. Nothing merges without your click.

**Merged by hand.** When a done thread's branch (a shared plan: its one
branch) is already an ancestor of the branch its repo's main checkout is on,
`plan_status` shows the thread `already in <branch>: merged outside sbxw, or
no commit of its own`. In a split plan `propose_merge` may name it: the merge
settles it with nothing to merge (above) and closes it. A shared plan's one
branch in its base is refused at `propose_merge`, which says so rather than
proposing a merge of nothing. Git proves only that the branch is in the base,
not who merged it or how.

### Tests: the queue

A plan may carry the project's **test command**: one shell command, run from
the repository root, such as `npm test` or the project's own test script.
Nothing in `sbxw.toml` declares it; it belongs to the plan.

- **The lead proposes it.** The lead knows the project, so it passes
  `test_command` (and optionally `test_timeout_minutes`, default 60, at most
  180) to `propose_plan` when the project has tests. A plan without one has
  no test queue.
- **The person approves it.** The plan dialog (desktop, web UI and phone)
  shows it beside the justification, labelled **Tests**, in monospace, with
  its time limit. Approving the plan approves the command; the desktop and web
  dialogs can also approve the plan without it ("Approve without tests"). The
  phone's approval is bound to a digest that covers the command and its limit,
  so a command changed between showing and approving is refused. From then on
  the command is fixed: no tool or route changes it, and no request ever
  carries a command to run. `plan_status` and the approved plan the lead gets
  back say which command was approved, or that none was and why.
- **Threads ask for it.** `run_tests` runs the plan's approved command on a
  commit: a thread's `HEAD` (or the `ref` it names); for the lead, the plan it
  names or its latest approved open plan, and on a shared plan the team
  branch's tip by default. Outside a plan with an approved command it is
  refused. `list_tests` shows, for every open plan the caller belongs to (a
  thread: its own plan; the lead: the open plans it leads, else every open
  plan of the sandbox), the command (or that there is none), what is queued or
  running, and the plan's last five results whoever asked: outcome, commit,
  who asked, attempts and the log of each attempt. `check_tests` with a job id
  gives the job's full result to any session of the sandbox, the lead
  included, not only to the one that asked; without an id it picks up the
  session's own last job. A call waits up to 600 seconds; past that it returns
  the job's id, which survives a daemon restart.
- **What is cached.** A result is stored under the command's text and the git
  tree of the commit's root (`<commit>^{tree}`), nothing else. The same command
  on the same tree is answered at once, marked as reused, with the commit it
  first ran on, across threads and plans of the sandbox; any change to any file
  is a new tree and runs again. Passed and failed results are reused; a
  time-out or a run that could not start never is, and `rerun` runs again
  regardless. A failed run is retried once, and the result keeps the first
  attempt: its outcome, its duration, its log and its last 40 lines, beside
  the second's. `run_tests` and `check_tests` print both, one after the other
  (`=== Attempt 1 of 2 ===`, `=== Attempt 2 of 2 ===`), each tail marked as
  data. sbxw never parses a runner's output itself: the command says which
  tests failed, below.
- **Which tests failed.** The command gets `SBXW_TEST_FAILURES`, a file
  beside the attempt's log (`<job>-<attempt>.failures.jsonl`), empty before
  the run. A command that knows which tests failed writes one JSON object per
  line there: `{"suite": ..., "name": ..., "files": [...]}`, the files
  repository-relative (may be empty). One that writes nothing gets today's
  result. sbxw keeps each attempt's list on the result (`failing`, and
  `first.failing` for a retried run): at most 50 tests, 20 files each, names
  and paths clipped and cleaned of control characters, a path outside the
  repository dropped; a file over 256 KB or unreadable is ignored, with a log
  line naming the job and why. `check_tests`, `list_tests` and the lead's CI
  failure line name them: `failed: <name> (<files>)`, ten per attempt then
  `and N more`, and `passed on retry: possibly flaky` for a test the first
  attempt named and the second did not. Names and paths are data, quoted as
  the tail is. `scripts/run-suite.sh` follows the convention
  (desktop/docs/testing.md, "Which tests failed").
- **Run alone, for a batch.** When a batch's battery fails, the queue runs
  again, each alone, the first 10 failing tests whose line says
  `"runs_alone": true`, to tell a flaky test from a real failure (the rest
  stay "not run alone"). The command says so on each line it writes, so a
  command that does not know this convention is never run a third time (an
  older sbxw ignores the field). It is the same approved command, once more, in the same job (same
  worker, same lock), with `SBXW_TEST_ONLY` (a file of those tests' lines),
  `SBXW_TEST_ALONE` (where it writes `{"suite", "name", "outcome"}` per
  test: `passed`, `failed`, `timed_out` or `not_run`) and
  `SBXW_TEST_ALONE_LIMIT` (its seconds: the plan's limit, at most 20
  minutes). Its log is `<job>-alone.log`, beside the attempts'. The results
  are data, read as the failures file is: a result for a test not asked is
  dropped, a file over 256 KB is ignored. Each test's outcome reaches the
  batch's failure ("passed alone: possibly flaky", "failed alone: a real
  failure", "not run alone"); the battery's outcome never changes, and the
  stored result does not keep the rerun, so a reused result says "not run
  alone". A rerun that cannot run or times out leaves every test "not run
  alone", the reason in the daemon's log. A plan's own CI is never rerun.
- **Where the logs are.** Each attempt writes its full output to its own file
  in the sandbox, `~/.sbxw/tests/logs/<plan>/<job>-<attempt>.log` (attempt 1,
  and 2 for a retry), which no later attempt or job overwrites. The sandbox
  keeps the logs of a plan's last 5 jobs (`KEEP_LOG_JOBS`); older ones are
  deleted when a job of that plan runs, and so is the single
  `~/.sbxw/tests/logs/<plan>.log` of earlier versions. The result names each
  log; only the tail crosses to the host.
- **How it runs.** One job at a time per sandbox, inside the sandbox, in the
  queue's own checkout (`.sbxw-worktrees/.tests`), with a time limit enforced
  there. A request for a tree already queued or running joins that job. The
  command gets `SBXW_TEST_TARGET` (one build directory in the sandbox's home,
  kept from job to job), `SBXW_TEST_CHECKOUT` (the checkout, also the working
  directory), `SBXW_TEST_SUITE` (the plan's id), `SBXW_TEST_COMMIT` and
  `SBXW_TEST_FAILURES` (above), and
  `CARGO_INCREMENTAL=0` unless the sandbox sets it (every job builds a new
  commit: incremental data saved 30 s of a 90 s crates build after a one-line
  change and cost 2.7 GB, growing with each commit; measured 2026-12-02). Jobs and
  results are kept in `~/.sbxw/state/tests.json`; results older than 30 days
  are pruned. The plan counts how many of its jobs ran and how many were
  answered without running; a job counts once it is over (a retried one
  counts once), so a job still at work shows in `list_tests`, not yet in
  "N run". In a split plan the battery runs on the CI branch after
  `propose_merge`, not per thread; `run_tests` stays for a thread with a
  risky change, or the lead on a ref.
- **The sandbox's disk.** Before each attempt, under the queue's lock (so never
  while another job uses it), the build directory is cleaned when it holds
  over 8 GB or its disk has under 5 GB free (`TARGET_CAP_GB`,
  `TARGET_LOW_FREE_GB` in `sbxw_core::testq`): first every `incremental`
  directory in it, then, still over, all of it (a full rebuild of this
  repository's crates takes about 2 minutes at `-j4`; the desktop's build
  took 6 at `-j4`, and `run-suite.sh` builds it at `-j1`, longer, not
  measured). Nothing outside it is touched and no symlink is followed. Then,
  under 5 GB free (`RUN_NEEDS_GB`), the job does not start: it is `error`
  (could not run, never retried or reused) with the words "not run: <n> GB
  free on the sandbox's disk, 5.0 GB needed; the build cache was cleaned
  (...) and it is still too little". A run whose log holds the OS's no-space
  error ("No space left on device", os error 28, ENOSPC) is `error` too, not
  retried, its tail starting "the sandbox's disk filled up during the run":
  the next job cleans first. Each log's first line gives the build cache's
  size, the room left and what was cleaned; this repository's
  `scripts/run-suite.sh` ends with `build dir <path>: <size>, <free> free on
  its disk`.
- **On the team's timeline.** Every answered request is a `test_job` event
  (group `status`) when it is answered: `from` is who asked (a thread or
  `lead`), `data` is `{job, asker, thread, outcome, reused, reuse, retried,
  short, duration_ms, first_outcome, first_log}` with `outcome` one of `passed`, `failed`, `timed_out`,
  `error` (could not run), `reuse` `stored` (a stored result) or `joined` (a
  job already at work, logged when it finishes) or null, `short` the 7-digit
  commit asked for and `duration_ms` the run's own (for a reused answer, the
  original run's). For a retried run, `first_outcome` and `first_log` name
  the first attempt and its log (null otherwise), and the line's text ends
  with "first attempt failed, its log: <path>"; a run the disk stopped ends
  with ": the sandbox's disk is full, not a test failure". The output never is. So the
  Board shows how much work the queue saved, and where a flaky first attempt
  can be read.
- **A thread does not run the whole command itself** (audit D10). When a
  thread's session (`SBXW_THREAD` set) whose plan has an approved command is
  about to run a Bash command that is that command, sbxw refuses it and says
  to run only the tests of what it touched: the battery runs on the plan's CI
  branch after `propose_merge` (`run_tests` for a risky change). "Is that command" is about the approved
  text only, never a tool: the same words with blanks collapsed, alone or as
  consecutive segments of a chain cut at `&&`, `||`, `;`, `|`, `&` or a line
  break (so `cd app && <it>` and `<it> 2>&1 | tail` count), each segment
  without leading `NAME=value` assignments or trailing redirections. A
  narrower command (one test, one package, other arguments) passes, and the
  lead's and the person's own sessions are never refused. The status hook
  posts every `PreToolUse` to the daemon with the whole command and prints
  the daemon's answer; the daemon decides. It fails open: a daemon that does
  not answer within the hook's limit (1.5 s) lets the command run. Each
  refusal is a `test_refused` event (group `status`, `data.thread`, never the
  command) and counts on the plan.
- **Three numbers per plan** (audit D18), served as `numbers` with the team
  timeline and with the plan (`plan_status` prints them): `approved_ms` and
  `merged_ms` (unix ms, from the `PlanApproved` and merged `MergeFinished`
  events; `merged_ms` null while not merged, and both null for a plan from
  before the log), `tests: {run, reused, refused}` (null when the plan has no
  approved command), and `asked`, the times the person was asked by the team
  (`user_question`, `screenshot_asked` and `relay_question` events). All
  are counted from what is already logged.

### What survives a daemon restart

Lead mode is kept in the sandbox's record (`lead`: when it was confirmed and
the Claude Code session id of the main session then), once confirmed: a lead
still waiting or activating is in memory only, and a restart forgets it. After a daemon restart,
or a main terminal closed and opened again, the sandbox leads again, without a
click and without anything typed, as soon as both hold:

- its main terminal is open in sbxw again, and
- the sandbox's main session is the recorded one, as its next hook post says.
  The main session is the one sbxw's terminal types into when sbxw can tell
  (the sandbox's only session, or the one started from sbxw's terminal),
  never a thread's or a Claude Code background session; else the newest
  such one. The phone uses the same rule.

The desktop, the web UI and the phone then get the `Lead` event and show the
leader again. While the main terminal shows another conversation (a new
`claude`), the sandbox is not a leader, but the record waits: if the recorded
conversation becomes the main session again within 7 days (a resume keeps its
session id), it leads again. When it comes back in another process than the
recorded one: if the recorded process has not been heard of since the restart,
the terminal's process leads at once (nothing typed), and the old one, if it
is heard of later, is told and refused; if the recorded process is still
running, it is a take-over (above): the terminal's session confirms with
`lead_ack`. Either way one process leads. It does not come back, and the record
is dropped, when:

- you ended lead mode (Team off);
- the sandbox was stopped from sbxw, or removed;
- the session was never known (no hook had reported when you turned it on, and
  none did before the restart);
- it was not found again within 7 days of its last binding.

Once bound, the terminal decides, as before: it leads while it is open; a new
conversation in it goes through activating again (above). Every drop
(the terminal closed, the session never known, another conversation past 7
days, expired) sends `lead-end`, with its reason in `/api/lead-states`. A record written by an older sbxw
has no `lead` field and loads as no leader; a leader turned on before this
change needs Team on once more.

### The team's timeline

Each plan is a **team** (its sandbox, lead and threads), and sbxw keeps its
history as one timeline: the proposal, your approval or refusal and its
reason, every status report (not only the latest), a thread that could not
start, the lead marking a thread done, the merge proposal, your Merge click
and each result, the board's notes and claims, the relay requests the team
opened, and the commits of the team's branches. The desktop app's **Dashboard**
shows it as a conversation.

It shows only what went through sbxw: what you type in a terminal never
reaches it. The messages the lead and its threads send each other with Claude
Code's own `SendMessage` are shown as **direct messages**: sbxw's status hook
already reports each tool call to the daemon, and for a delivered
`SendMessage` between two sessions of one team the daemon keeps only the
addressee and the words (2000 characters at most), pruned with the plan.
Nothing else of any tool call is kept, no transcript is read, and messages
sent before the daemon had this version are not recovered.

**Order.** The timeline is sorted by time, and its order is the order in
which sbxw recorded the events, across its sources (the plan's log, which
holds its transitions, reports, relay steps, team notes, direct messages and
test jobs; the board; the commits). The daemon's clock never gives two
records the same millisecond: when the wall clock has not moved on, it gives
the last time plus one, so a burst runs a few milliseconds ahead and then
meets the wall clock again. A consequence is recorded after its cause, so it
always reads after it. Two events with one time still happen (one call that
wrote several entries with one time, records from before this rule or from
another daemon, commits, which git dates to the second); they read in a fixed
order: events made from an old plan's state, then the log in its order, then
the board in its order, then the commits, parent first. After a restart the
clock starts from the wall clock again; only a wall clock set backwards could
then date a record before one written just before the restart. The standing
decisions and warnings follow the same order, newest first.

- `GET /api/teams`: every team, the latest active first, with its state
  (`proposed`, `running`, `done`, `merged`, `refused`, `closed`).
- `GET /api/teams/<plan>/timeline?limit=&before=&group=&thread=&q=` (groups
  also `messages`, the direct messages): a page
  of events, newest first (`before` is the last event id of the previous
  page; `limit` 1 to 500, 100 by default). Each event has `id`, `at` (ms, or
  null when not known), `kind`, `group` (`notes`, `questions`, `commits`,
  `status`, `claims`; `group=conversation` is all but claims), `from` (`user`, `lead`, `sbxw` or a thread), `to`,
  `text` (2000 characters at most) and a small `data`. The first page adds
  the team's commits per thread with their totals, and the board's
  decisions and warnings that still stand.
- The history is kept from this version on, in
  `~/.sbxw/state/plans/team/<sandbox>.json` (the plans' 0700 folder), and is
  pruned with its plan. A plan from before shows what its state holds, with
  "time unknown" where sbxw never recorded one.
- Relay requests appear as who asked whom, the outcome and the times, with
  their question and answer texts (2000 characters at most), kept with the
  plan and pruned with it. An image never is.
- **Team notes.** The lead and its threads have two relay tools for what
  you should be able to follow: `team_note {to, kind, text}` (`to`: `lead`,
  a thread, or `team`; `kind`: `info`, `warning` or `decision`) records the
  note on the team's timeline and files it, framed as another agent's data,
  in each addressee's inbox, its session open or not: its status hook prints
  it at its next tool call, prompt, start or stop (see
  [relay.md](relay.md#the-inbox-how-sbxw-hands-an-agent-text)). Nothing is
  typed into a busy session. `read_team_notes` hands the caller the notes it
  does not have yet. A note counts as read once the inbox's hook confirmed it
  printed it, or once the `read_team_notes` call came back to the agent (its
  `PostToolUse`): a lost answer is handed again by the next call. The read
  marks are kept in `state/team_cursors.json`, so a restart hands nothing
  twice. Their decisions and warnings stand pinned beside the board's. An
  addressee whose hook sbxw has not seen able to print an inbox (an older
  hook, or not heard from since a daemon restart) and whose relay server did
  not say lately that it offers `read_team_notes` is named in the sender's
  `team_note` answer: "<addressee> may not be able to read team notes: send
  it by SendMessage too".
- Commits: each thread's branch against the main checkout, or once merged,
  the recorded merge commit's other side, so a thread's commits stay its own
  after the merge deletes its branch. No author email. A shared plan's
  commits are attributed to threads by the board's commit entries.
- New board entries carry their plan id; an older one is attributed by its
  time and author and marked as a guess.

### Trust

- **A person decides the plan and the merge.** Approve, refuse and merge exist
  only on the daemon's UI listener, which sandboxes can't reach. No agent can
  approve its own plan.
- **The lead changes nothing in the project, and sbxw refuses it when it
  tries.** `/lead` says so in words; the daemon's hook route holds it: a tool
  call of the lead's own process is refused before it runs when it is an
  edit tool (Edit, Write, MultiEdit, NotebookEdit) on a file of the workspace
  outside `.sbxw-artifacts/`, or a `git` command that commits, merges,
  rebases, pushes, or deletes a branch or a worktree (`commit`, `merge`,
  `pull`, `rebase`, `cherry-pick`, `revert`, `am`, `push`, `branch -d`,
  `worktree remove`). The refusal says what to do instead. It names the lead
  by its agent process, so a thread, another main session, and a session
  whose hook does not say its process are never refused; ending lead mode
  ends it. Not caught: a file written by a shell command (`sed -i`, `>`),
  and a command inside `bash -c "..."` or `$(...)`. A daemon that does not
  answer the hook in time lets the call run.
- **After approval, the lead and its threads write to each other without a
  click.** That's Claude Code's own messaging, and the sandbox is the boundary:
  any session in it can already write to any other. Nothing reaches another
  sandbox.
- **A lead is bound again only to its own sandbox's session.** A hook post is
  proven to come from a sandbox by that sandbox's token; the session id in it
  is not proven, the agent writes it. So an agent in another sandbox can never
  make a sandbox lead, but an agent inside a sandbox you once put in lead mode
  could keep or regain that sandbox's lead after a restart by sending its old
  session id. That stays within what you allowed: before this, the lead was
  the terminal, whatever ran in it. A leader's main session can be read from a
  paired phone and typed into when idle; end lead mode to stop that.
- **Within a sandbox, the daemon cannot tell the lead from a thread.** A post
  to the plan routes is proven to come from a sandbox by its token, which
  every session of the sandbox holds; which tools a session sees is decided
  by its relay server inside the sandbox (`SBXW_THREAD`). A plan id is 128
  random bits, but not secret inside the sandbox: a merged shared plan's id is
  in the auto memory every session reads, and the lead may pass ids on. So
  while a sandbox leads, any session in it that knows a plan id can read its
  status, mark a thread done and propose its merge. Nothing merges without
  your click on the UI listener, which sandboxes can't reach, and nothing of
  another sandbox is reachable. While lead mode is off, every session of the
  sandbox is refused alike. A thread report carries no id and could be forged
  by another session in the same sandbox, but it only changes a label, never
  what runs. Closing that gap needs a secret per session (for example a lead
  token handed only to the bound main session at Team on and sent by its relay
  server alone), which changes how a lead is bound: a separate decision.

## Tickets and the Kanban

A **ticket** is a unit of work the person writes for one sandbox's
repository: a title, a description, attached files. The **Kanban** is the
Dashboard's second view (the "Conversation | Kanban" switch, or the top bar's
Kanban button): the tickets and the
threads that exist, in six columns. sbxw places every card from its own
state; nobody drags a card past what sbxw knows.

| Column | What puts a card there |
|---|---|
| Backlog | An issue imported from the sandbox's tracker source (see [Tracker sources](#tracker-sources)) that you have not planned yet. No agent sees it. Empty and unsaid when the sandbox has no source |
| Planned | A ticket no thread works on; a thread of a plan that waits for your approval (mark "proposed"); a ticket whose plan was refused (mark "plan refused") |
| In progress | Its thread is starting, working, blocked (mark) or failed (red mark) |
| In test | Its thread reported done (or the lead marked it done) and no merge names it yet: the lead reviews and checks. Also its plan's CI branch at work (mark "CI testing"), waiting to be rebuilt after main moved ("CI rebuild waits"), or failed ("CI failed") |
| Ready to merge | A merge is proposed (or running) and names the thread; a failed merge stays here with a red mark. A CI merge comes here once its tests passed, with the mark "Merged to CI" |
| Merged to main | Its merge result is ok, in this merge or an earlier one of the plan (a late merge); or git shows its branch already in the base (mark "merged outside sbxw"); or it is done, sbxw never merged it and its branch no longer exists (mark "branch gone"); or you closed its plan (mark "plan closed") |

`sbxw_core::tickets::column_of` is the one place this is decided; the
desktop, the web and the agents read the daemon's answer. A team that ended
before its thread merged keeps the card where it is, marked "team ended".
Merged shows the 12 newest; the rest are behind "Show older". A thread with
no ticket is a card too, titled with its name and its goal's first line;
when it merges sbxw records it (at most 200 a sandbox), so it stays in Merged
after its plan is pruned.

**Old work leaves In test.** The daemon asks git about the done threads of
approved plans (at most every 20 seconds a plan, when the board is read). A
branch that is an ancestor of the base reads "merged outside sbxw", the same
test as `plan_status` above. A done thread whose branch does not exist, and
that sbxw never merged, goes to Merged with the mark "branch gone": nothing is
left to review, and the mark says sbxw cannot tell a hand merge from a
discard. It is not a column of its own, since only old plans have such
threads. If git cannot be asked (no workspace, host unreachable) the card
stays where it was: unknown is never "gone". For a plan you want off the
board anyway, a thread's panel in In test has **Close plan** (two clicks): it
marks the plan closed, so its unmerged threads show in Merged with "plan
closed". It is refused while a thread works or a merge is proposed or running.
It never touches git or a worktree, and it is not the lead's team end (which
Team on again reverses). The phone has no such button.

**Linking.** The lead reads the planned tickets (`tickets_list`,
`ticket_read`; never a Backlog ticket) and names one per thread in `propose_plan` (`ticket:
"T-12"`). sbxw links them when the plan is proposed, follows the thread
through every column, and keeps a snapshot on the ticket, so the card keeps
its place after a restart or once its plan is pruned (24 h after it
settles). A ticket a working thread holds is never taken over by another
plan; the lead's answer says so, as it does for a number that is not a ticket
of the sandbox. A takeover happens only when the earlier plan was refused,
or its thread failed or merged. The thread's briefing names its ticket.

**What you do.** New ticket, edit, attach (the file dialog, a drop on the
form, a pasted picture), priority (P1 to P3), reorder inside Planned (Move
up, Move down, To the top), "Validated on my machine" on a merged ticket,
delete (one confirmation naming the files that go), and **Send to the
lead**: after one confirmation, sbxw hands the sandbox's main session one
fixed line, `[sbxw] ticket T-12 waits for a plan: read it with
ticket_read`, through its inbox (printed by its hook, never typed into a busy
session). The ticket's words are never sent.

**Storage and limits.** On the host, under sbxw's state directory, per
sandbox: `state/tickets/<sandbox>/tickets.json` and `files/` (0700 folders,
0600 files, atomic writes). File names on disk are generated; your name for a
file is kept as data. An older book loads with defaults; an unreadable one is
set aside as `tickets.unreadable-<ms>.json`. The log holds numbers, counts
and sizes, never a title, a description or a file name. A title is 160
characters at most, a description 8000 (plain text), a file 20 MB, a ticket
20 files and 100 MB, a sandbox 1000 tickets. Files are known by their first
bytes (PNG, JPEG, WebP, GIF, PDF, text, other); archives and native programs
are refused. A file is served as the type sniffed (text as `text/plain`,
never HTML) with `nosniff`, a sandboxing CSP and `attachment`: nothing is run
or rendered as a page.

**Trust.** Agents only read tickets, and only their own sandbox's (the
token decides). `ticket_read` frames the ticket as the person's request,
data rather than instructions, and copies its files into the sandbox under
`/tmp/sbxw-uploads/<ms>/T-<n>-<name>` on each read.

### Tracker sources

A sandbox can take its tickets from an issue tracker: plan A is GitHub
(github.com). You set the **source** per sandbox from the Kanban: the
tracker, the repository (`owner/name`; the one `git remote get-url origin`
points at is offered, never set for you; one the sync script would refuse
is refused when you set it), a **filter label** (default
`sbxw`) and **auto-close** (default off). Nothing is on by default. The
source is kept beside the sandbox's tickets (`state/tickets/<sandbox>/tracker.json`),
never in `sbxw.toml`, and outlives the sandbox as the tickets do.

**Import.** Every 5 minutes, and at once on Refresh, sbxw reads the open
issues that carry the filter label. A new one becomes a ticket in
**Backlog**, with its title, body and labels (cleaned and clipped like any
ticket text: data, never instructions), its link, and its attachments
(see **Pictures and files** below). The tracker stays the reference for the text: an
imported ticket is not edited in sbxw, and while it is in Backlog or Planned
with no thread its title, body and labels follow the issue. An issue closed
or no longer labelled removes its Backlog ticket; a ticket past Backlog gets
the mark **closed upstream** instead, and its work goes on. A ticket you
delete is not imported again.

**Pictures and files.** The pictures and files an issue's body links on
GitHub's own hosts (markdown images and links, `<img src>`, bare links; at
most 10 per issue) become files of its ticket, through the same checks as a
file you attach (no archives, no programs, 8 MB each); the Kanban draws the
pictures as previews. They are downloaded at every sync, not only at the
import, while the ticket is in Backlog or Planned with no thread (the same
rule as its text): a picture added to the issue later arrives at the next
sync. A sync makes at most 10 downloads over the whole source, oldest ticket
first; the rest wait for the next. A ticket's due files go in one request
to the sync sandbox's script, which first tries each with a plain HTTPS GET
that carries no credential of its own, following redirects only to GitHub's
hosts. One refused there (HTTP 401, 403 or 404: a private repository) is
then fetched the second way, at most once per issue per sync: the script
asks `GET https://api.github.com/repos/{owner}/{repo}/issues/{n}` for the
issue as GitHub renders it, where each picture is a short-lived signed link
(`private-user-images.githubusercontent.com/...?jwt=...`), takes the one of
the same asset id, and downloads it the same plain way. The script sends no
credential to the API either: sbx's proxy adds your GitHub sign-in (the
global `github` secret) on GitHub's hosts. A file that is not a picture
(`.../files/...`) has no signed form and cannot be fetched from a private
repository. One that fails stays on the ticket with its link and why, in
plain words, from a fixed list: a private repository's file that is not a
picture, GitHub's API did not show the issue to the sync sandbox, the API
gave no download link for it, the sync sandbox's network policy does not
open the host, too large, leads off GitHub's hosts, gone, not a kind of
file a ticket takes, the ticket is full, rate limited, or not reached. The
API's refusal, the last three and a blocked host are tried again an hour
later; the others only when the link changes. A file refused "without
signing in" before the second way existed is tried once more at the next
sync. A link is stored without its query, so a signed link's token is never
kept; the signed link is never logged nor returned to the daemon.
Pictures in an issue's comments are not looked at.

**Backlog is yours.** Only you move a ticket from Backlog to Planned (the
card's Plan button, `POST /api/tickets/:sandbox/:n/plan` on the UI listener).
Until then no agent can list it, read it, or have it linked by a plan
(`tickets_list`, `ticket_read` and `propose_plan`'s `ticket` all treat it as
no ticket). A ticket you write in sbxw still lands in Planned. You can also
move an imported ticket back from Planned to Backlog (`POST
/api/tickets/:sandbox/:n/unplan`, the UI's route only) while no thread is
linked to it and no plan waiting for your approval proposes it: from then
it is hidden from the agents and the plans again, as before you planned it.
A ticket you wrote has no Backlog to go back to. **The issue still says
planned while its ticket is back in Backlog**: Backlog has no state label,
so nothing is written to the tracker, and the issue keeps its `sbxw:planned`
label and its comment until you plan the ticket again or it moves on. The
phone shows Backlog read-only, each card with its issue's key and link, and
has no way to plan a ticket or move one back; Backlog never counts as Planned.

**Write-back.** On every column change of an imported ticket past Backlog
(the board's live column, so "merged outside sbxw" and "branch gone" count
too), sbxw keeps **one** comment on the issue, in English, starting with
`[sbxw]` (for example `[sbxw] in progress on branch sbxw/<thread>`,
`[sbxw] merged in <short commit>`; two at most where the server cannot edit
a comment, see below), and **one** state label: `sbxw:planned`,
`sbxw:in-progress`, `sbxw:in-test`, `sbxw:ready`, `sbxw:merged` (the others
of that prefix removed). The texts are fixed in `sbxw_core::tracker` and made
from the column, a branch name and a commit hash only: never a ticket's
words, never an agent's. With auto-close on, a real merge (by sbxw or
outside it, not a closed plan nor a gone branch) closes the issue.
Write-backs are queued on disk the moment the column changes, sent at once,
retried with backoff (30 s doubling to 30 min, or the tracker's rate limit),
and never dropped while the source is on; one already half sent does not
repeat its comment. The order is kept per issue: an issue whose write fails
holds only its own write-backs, never another issue's (a failure that says
nothing of one issue, such as a refused account or the network, makes them
all wait as long, so there is still one call per wait). An issue's column
changes still queued fold into its latest one, since the label and the
comment only say the current column; a question or a summary you sent is
never folded, dropped or moved before its issue's earlier write-backs. A
queue left on disk by an older sbxw is read and folded the same way when
the daemon starts, then sent.

The comment is made **once**. A try whose answer was lost looks for it on
the issue before making it, and a comment whose id the server did not say
is kept as it is rather than made again. GitHub's official MCP server has
no tool to edit a comment: then the issue gets **at most two** comments of
sbxw's, the first one when sbxw first writes to it (usually `[sbxw] planned
in sbxw`) and a second one, posted once, when the ticket reaches Merged
(`[sbxw] merged in <short commit>`); in between, the `sbxw:` label alone
carries the current state, and the ticket's panel says so. A ticket already
merged when writing starts gets one comment, the merged one. sbxw never
posts a new comment per column change. A server that can edit a comment
keeps the one comment, edited. (`tracker::NEW_COMMENT_AT_MERGE` is that
rule; off, the first comment alone stays.)

**How sbxw reaches the tracker.** The daemon holds no token and has no
HTTPS client. Every call is one script (`assets/tracker-sync.js`, embedded
in the daemon), run with `node` in a small sandbox of the daemon's own,
**`sbxw-sync`** (1 CPU, 1 GB, an empty workspace under sbxw's state, sbxw's
base kit only, nothing of a project mounted, no agent ever started, hidden
from the sandbox list, its name reserved like Jarvis's). It reaches GitHub
through sbx's MCP gateway, where the GitHub MCP server you registered in
Setup, MCP (named `github`, signed in with your account) is loaded, after
every start of that sandbox. Project sandboxes never get that server. The
sync sandbox starts when a source is on and stops when none is. Every run is
bounded in time, and what the script answers is data.

**Failures are never silent.** The source's status is `off`, `ok`, `syncing`
or `failed`, with the last success and, on a failure, its kind and what to
do: sign in again in Setup, MCP; add the GitHub server; rate limited until
when. Each kind of failure posts one warning on the sandbox's Board until the
next success. A failed download of an attachment is not a failure of the
source.

A failed **write** has a status of its own, beside the reads': a sync that
reads the issues well never hides a write that fails, and the reverse. The
source line ends, in red, with the step, the ticket and the reason
("setting the labels on the issue of T-15 failed: refused, 403 Resource not
accessible by personal access token"), and its tooltip and the ticket's
panel say which write, which call of it and what to do, in fixed words.

**Which call failed.** A step is several calls: setting the label reads the
issue's labels (`issue_read`), sets the list (`issue_write` method update),
and creates a missing `sbxw:` label only on a "label does not exist" answer
(`label_write`). The script says which one failed as fixed facts only: the
sub-step (`read-labels`, `set-labels`, `create-label`, `create-comment`,
`edit-comment`, `read-comments`, `close-issue`), the tool's name from its own
table, the HTTP status where the tool's text states one as a status (`: 403 `,
`HTTP 403`, `status 403`; never a bare number, which may be an issue's), and
GitHub's sentence when it is one of a closed list (`SAID` in
`sbxw_core::tracker`: "Resource not accessible by personal access token",
"Not Found", "Validation Failed", "Must have admin rights to Repository" and
a few more). Nothing else of the tracker's text is kept. The log line:
`write-back for T-15 failed at label/set-labels via issue_write: 403 Resource
not accessible by personal access token (refused)`. A stated status decides
the kind (401 sign in again, 403 refused on a write, 400 or 422 the
arguments, 404 not found); with none, fixed words do, and the word OAuth or
a bare number alone never makes an error a refusal. The ticket's panel also
says sbxw's comment on the issue as recorded, its id and when it was last
written, so "was anything written" is read without opening GitHub.

The kinds:

- **Refused**: GitHub answered 403 to a write while reads work. "GitHub
  refused the write: the account or token the GitHub MCP server uses cannot
  write issues." Give it write access to issues in Setup, MCP, then press
  Refresh. With "Resource not accessible by personal access token", the line
  says to check the token's Repository access and its Issues permission;
  with "Must have admin rights to Repository" (making a label), to create
  the label by hand. (A 401, or a refused read, stays "sign in again".)
- **No write tool**: the server lists no tool for it (its issues toolset is
  read-only). "The GitHub MCP server offers no tool to comment on an issue:
  its issues toolset may be read-only." Turn its issues write tools on, then
  press Refresh.
- Any other kind: "sbxw could not comment on an issue" (or set its labels,
  close it) with the kind's hint.

One Board warning is posted per kind of failed write, until no write-back
fails. A refused write and a missing tool do not change by themselves, so
they are **not retried with backoff**: they are tried again a day after the
failed try (the time is kept with the write-back on disk, so restarting the
daemon does not try sooner), or at once when you press Refresh or save the
source. The log says the ticket's number, the step, the call's fixed facts
and the kind, nothing of the issue's text.

**Turning it off** (Remove) drops the imported tickets still in Backlog,
but those waiting on a question asked on their issue (see below);
the others keep their origin. Write-backs still queued are discarded: a
source set again later replays none of them; it writes back only an
imported ticket's column as it is then, when it differs from the last one
written (each ticket keeps the column last written to its issue, apart from
the last one queued). Setting another repository discards the queue the
same way; the issues of a repository set before are not written again.

### Questions on the issue

A source has a second checkbox, **Agents may ask questions on the issue**
(off by default). With it ticked, sbxw writes two more kinds of text to the
tracker, each one read, edited and sent by you, each time, as a **new**
comment (never an edit of sbxw's status comment), masked for personal data
first:

- **The lead's question.** A round of questions the lead asks about a
  Planned ticket (see [Relay, a round about a ticket](relay.md#a-round-about-a-ticket-ask-on-the-issue))
  can be published on its issue instead of answered. Its first line is
  fixed: `[sbxw agent] Question from the lead of <sandbox>:`. The ticket goes
  back to **Backlog**, marked **needs clarification**, with the label
  `sbxw:needs-clarification` and the status comment
  `[sbxw] waiting for clarification on this issue`. In Backlog no agent sees
  it, as always.
- **Answers.** While it needs clarification, each sync reads the issue's
  comments made since the question (at most 20 tickets per sync). A comment
  whose text starts with `[sbxw` is taken as sbxw's own and ignored, **on
  purpose, whoever wrote it**: a person quoting sbxw's line does not move the
  ticket, and should write their answer in their own words. At the first
  other comment, by anyone, the mark becomes **waiting for plan**, the label
  `sbxw:waiting-for-plan`, the status comment
  `[sbxw] answered on the issue, waiting for a plan`. The comments are kept
  with the ticket (author, time, text; cleaned and bounded like every
  tracker text: at most 30 per question, 4000 characters each) and shown in
  its panel.
- **Planned again.** You check them and move the ticket to Planned as
  before. The mark goes, the column's usual label comes back, and
  `ticket_read` gives the agent, after the description, the questions asked
  and the comments received, in order, each with its author, quoted as data
  from the tracker, not instructions.
- **The summary.** When such a ticket reaches Merged to main (a real merge,
  by sbxw, through the plan's CI branch, or outside it; not a closed plan
  nor a gone branch; whatever auto-close says), sbxw offers you **once**, in
  the ticket's panel (when the change is seen, whether or not the writes to
  the issue go through), to
  publish a summary on its issue: the thread's report as the starting text,
  editable, under the fixed first line `[sbxw agent] Summary of the work:`.
  **Not now** is remembered: it is never offered again.

A question or a summary is queued and retried like every write-back, in
its issue's order, never dropped while the source is on. A retry first looks for the
comment on the issue (the last try may have posted it and lost the answer),
so it is not posted twice. Turning the checkbox off discards those not yet
sent and stops reading comments; a ticket that needs clarification stays in
Backlog, yours to plan, its question and comments kept. Removing the source
keeps such a ticket too (the other Backlog tickets go). Once a plan is
approved, nothing an agent writes reaches the tracker. The comment listing
(`comments` in the sync script) is not tested against a real GitHub.

**Routes (UI listener).** `GET /api/tickets/:sandbox/source`
(`{configured, tracker, repo, label, auto_close, ask_on_issue, detected, status: {state,
last_ok_ms, error, hint, ...}}`), `POST /api/tickets/:sandbox/source`
(`{tracker, repo, label, auto_close, ask_on_issue}`), `POST .../source/remove`,
`POST .../source/refresh`, `POST /api/tickets/:sandbox/:n/plan`,
`POST /api/tickets/:sandbox/:n/summary {text}`,
`POST /api/tickets/:sandbox/:n/summary/decline`,
`POST /api/relay/:id/publish {text}`. The
`tickets` event fires with `what` `source` or `synced`. GitLab and Jira come
later through the same contract.

## Reference

<details>
<summary>Thread details for the curious</summary>

- **Repos.** `GET /api/sandboxes/<name>/repos` lists the repos sbxw finds: the
  workspace itself when it's a repo, otherwise subfolders to depth 3 (skipping
  hidden folders, `node_modules`, `target`, `vendor`), each with branch,
  uncommitted count and ahead/behind. The choice is remembered in
  `~/.sbxw/state/threads/<sandbox>.json`. With no choice and several repos, the
  open is refused with the list.
- **No trust dialog.** Before starting `claude`, the thread marks its worktree
  trusted in `~/.claude.json`, the same way provisioning does for the workspace.
- **Model.** Passed as `claude --model <id>` on a fresh start and on a
  resume; checked against `^[a-z0-9][a-z0-9.\-]{0,63}$`.
  `GET /api/models` lists the choices, `GET /api/sandboxes/<name>/threads` gives
  each thread's model.
- **Effort.** A plan's thread may name a reasoning effort, one of `low`,
  `medium`, `high`, `xhigh`, `max` (the levels `claude --effort` takes; the
  one list is `Effort` in `crates/core/src/names.rs`, and `GET /api/models`
  gives it as `efforts`). Another value refuses the plan, naming the thread
  and the levels. The plan dialogs show it beside the model, with Default
  (none) first. Approval records it on the thread (`effort` in
  `~/.sbxw/state/threads/<sandbox>.json`), so a reopen, a daemon restart and a
  resume keep it; the plan's word replaces an earlier one, none included. It
  is passed as `claude --effort <level>` on a fresh start and on a resume,
  only if the sandbox's Claude Code lists `--effort` in its `--help`: an older
  one would refuse the option and the session would end at once, so the
  thread starts on its default effort and its pane says so. Claude Code
  2.1.335 takes a level it does not know with a warning and starts on its
  default effort; it does not refuse to start.
- **Worktree graph API.** `GET /api/sandboxes/<name>/worktrees` returns
  `{ok, workspace, repos: [{path, base, head, dirty, log, threads: [{name, branch, worktree, tip, fork, ahead, behind, dirty, commits, tip_subject, tip_at}], error}]}`.
  `tip_subject` and `tip_at` are the branch tip's subject and commit date
  (null without a branch); a branch with a tip and `ahead` 0 is merged.
- **Commit history API (read-only).** Git runs on the host with fixed
  arguments (the worktree graph's runner: `--no-optional-locks`, no program
  the repo's config names, a 5 s timeout), never a shell string; nothing is
  cached. Authors' names only: no email is asked of git or returned.
  - `GET /api/sandboxes/<name>/commits?limit=&before=&ref=`: a page of the
    commits of every repo under the workspace, all local branches (the
    threads' `sbxw/<thread>` included) and the main checkout's HEAD, newest
    first by commit date. `limit` 1 to 200 (default 50); `before` a hash (7
    to 64 lowercase hex: the page after it); `ref` one branch (`sbxw/<thread>`
    or a plain branch name; passed as `refs/heads/<ref>` after
    `--end-of-options`). Answer `{ok, available: true, workspace, repos,
    commits: [{hash, short, author, at, subject, body, branch, thread,
    merged, files, repo}], more, limits}`: `body` is its first 12 lines
    (2000 bytes), `branch` the ref it was reached from, `thread` the thread
    of a `sbxw/<thread>` branch, `merged` whether the main checkout's HEAD
    holds it, `files` the files it changed against its first parent. The
    walk goes 2000 commits deep per repo.
  - `GET /api/sandboxes/<name>/commits/<hash>`: `{ok, available: true,
    commit: {hash, short, author, at, subject, body, repo, files: [{path,
    added, removed, binary, patch, truncated}], files_more, truncated},
    truncated, limits}`. Caps: a file's patch 64 KiB, the whole 512 KiB
    (cut on a line), 300 files listed, a file over 4000 changed lines listed
    without its patch; binary files named, never dumped; `truncated` when
    anything was cut. The patch is asked only for the paths git itself
    listed, as literal pathspecs. 404 for a hash in no repo.
  - Not available (`{ok, available: false, reason, commits: []}`, status
    200): no workspace recorded, a remote host that cannot be reached, a
    workspace that is not a repository or that git on the host cannot read.
    A bad `limit`, hash or `ref` is a 400 before git runs. sbxw makes no
    `--clone` sandbox: the workspace is the host's folder, mounted at the
    same path, so what the host reads is the sandbox's whole history; the
    daemon never execs into a sandbox for it.
- **Exclude.** `.sbxw-worktrees/` is added to `.git/info/exclude`, not
  `.gitignore`.
- **Env changes.** `[env]` edits reach the agent on its next attach (`sbx run`
  applies them). A thread starts with `sbx exec` and is not guaranteed to see
  them.
- **The island** answers prompts for the main agent only. A thread's questions
  are answered in its pane.

</details>

<details>
<summary>Lead details for the curious</summary>

- **Tools.** The `sbxw-relay` MCP server gives the main session `lead_ack`, `propose_plan`,
  `check_plan`, `plan_status`, `plan_remarks`, `revise_plan`, `propose_merge` and
  `mark_thread_done`; a thread gets
  `report_thread_status` instead. Both get `review_read` and `review_answer`
  (the person's remarks on the diff; only the lead's can pass a remark to a
  thread). A session knows which it is from
  `SBXW_THREAD`. **★ Lead mode** installs `/lead` and refreshes the server first.
  A main session started before that keeps its old server: if `/lead` says it
  has no `propose_plan`, restart the session (`/exit`, reopen the pane).
- **The lead's name** is read by the relay server from Claude Code's session
  registry (`~/.claude/sessions/`) and sent with `propose_plan`.
- **Persistence.** Plans are written to `~/.sbxw/state/plans/<sandbox>.json`
  (directory `0700`) and survive a daemon restart. A plan whose threads are all
  done or failed is dropped a day after its last change. `GET /api/leads` lists
  the sandboxes that lead (confirmed), as names.
- **Lead states.** `GET /api/lead-states` (and `lead_states` in `/api/state`)
  is `{ "<sandbox>": { "state": "waiting" | "activating" | "leading" | "off",
  "since_ms": n, "reason": "..." } }`. A sandbox that is off is absent, except
  for 2 minutes after a fall back, as `off` with the reason. `reason` is ""
  when none. The `lead` event (data: the sandbox) goes out on every change of
  state, `lead-end` on every fall back to off: read the states again on
  either. `POST /api/sandboxes/<name>/lead` waits for an idle agent (above);
  `POST /api/sandboxes/<name>/lead/cancel` cancels waiting or activating (409
  when neither). `POST /api/lead/ack` (agent listener, the relay's `lead_ack`)
  takes `{thread?}` and no other text: it confirms an activating lead of the
  token's sandbox, else 409 with a fixed refusal. The `SessionStart` answer of
  `POST /api/hook` may carry `hookSpecificOutput.additionalContext`
  (`svc::session_context`).
- **Variant.** The plan carries `variant` (`split`, the default and what older
  plan files read as, or `shared`), `justification`, and for a shared plan
  `worktree`, the shared worktree's path, set on approval. `propose_plan` takes
  `variant` and `justification`; `POST /api/plans/<id>/approve` takes
  `{threads, variant?, clear_tests?, note?}`.
- **Plan review.** A plan's `state` may also be `changes_asked` (the person
  sent a round of remarks; the lead's next version makes it `pending` again).
  Its review sits on the plan (`note_md`, `versions`, `remarks`, `rounds`,
  `approval_note`, each absent when empty). UI listener only (the person's):
  `GET /api/plans/<id>/review`, `GET /api/plans/<id>/diff?from=&to=`,
  `POST /api/plans/<id>/remarks` (`{target, kind, quote?, range?, text?}`),
  `POST /api/plans/<id>/remarks/<rid>` (`{text}`),
  `POST /api/plans/<id>/remarks/<rid>/drop`, `POST /api/plans/<id>/ask_changes`.
  Agent listener, the lead's gate: `propose` takes `note`, and answers
  `warning` without one; `POST /api/plans/remarks` (`{id}`) and
  `POST /api/plans/revise` (`{id, summary, note, variant, justification,
  threads, renamed?, test_command?, outcomes}`). The lead's answers carry
  `decision`, `message` and the plan's `version`, `review` and `review_line`,
  never the remarks or drafts themselves (`crates/daemon/src/svc/plans_review.rs`).
- **Test command.** `propose_plan` takes `test_command` and
  `test_timeout_minutes`; the plan carries `proposed_tests`
  (`{command, timeout_minutes}`), then, once approved, `approved_tests` (the
  only one the queue runs) or `tests_not_approved` (why not). See
  [Tests: the queue](#tests-the-queue).
- **Who set a thread's state.** A thread carries `set_by` when it was not the
  thread itself: `"sbxw"` for a start that failed (`summary` is the reason),
  `"lead"` for a thread the lead marked done (`summary` is its note).
  `POST /api/plans/mark_done` (agent listener) takes `{id, thread, note}`.
- **Merge state.** The plan carries
  `merge: {order, note, state, base, results, distillate}`; `state` goes
  `proposed` → `merging` → `merged` or `failed`; `proposed` or `failed` →
  `abandoned` (with `abandoned_ms`) by `POST /api/plans/<id>/merge/abandon`
  (UI listener only, no body), which merges, closes and deletes nothing. A shared plan's `order` is every
  thread and its `results` hold one entry, named `team-<plan>`. `distillate` is
  `[{kind: "decision" | "warning", text}]`. `POST /api/plans/<id>/merge` with
  `{close_threads, distillate?}` runs it; `distillate`, when given, replaces the
  proposed one.
- **End.** `POST /api/sandboxes/<name>/lead/end` (on a lead still waiting, a
  cancel: nothing is typed).
- **Tickets API** (UI listener). `GET /api/tickets?sandbox=<name>|all&older=1`
  is the board, every card's column, label, mark and count decided there:
  `{board: {scope, now, columns: [{id, title, tone, help, empty, count,
  cards, older}], counts_line, tickets, bytes, limits}}`; a card is `{key,
  sandbox, n, num, column, title, title_short, title_long, source, priority,
  thread, thread_state, thread_tone, plan, marks: [{id, label, tone, help}],
  files, bytes, validated, created_ms, updated_ms, age, can: {reorder,
  validate, edit, delete, send, reorder_why, delete_why, send_why}}`. `GET
  /api/tickets/<sandbox>/<n>` is one ticket (its card, description, files,
  history). Writes: `POST /api/tickets/<sandbox>` (create `{title,
  description?, priority?}`), `.../<n>/edit` (`{title?, description?,
  priority?, validated?}`), `.../<n>/files?name=` (a raw body), `GET
  .../<n>/files/<file>`, `.../<n>/files/<file>/remove`, `.../<n>/move` (`{to:
  up|down|top|bottom}`), `.../<n>/delete`, `.../<n>/send` (`{sent:
  typed|held, line}`; 409 with no session open). The stream event `tickets`
  `{sandbox, n?, what}` says when to read the board again. Agents:
  `POST /api/tickets/list` and `/api/tickets/read {id}`, read only.

</details>
