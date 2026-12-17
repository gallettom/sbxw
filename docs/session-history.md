# Session history

What a session said and did, in order, for a UI that shows the conversation
as the terminal does: the person's prompts, the agent's replies, the steps
(tool calls and their results) between them, the pending question at the
end. The daemon holds it; the desktop app's Sessions view draws it.

Code: `crates/core/src/history.rs` (kinds, bounds, masking, classification),
`crates/daemon/src/svc/history.rs`, the routes in `http/ui.rs` and
`http/agent.rs`, the reader in `assets/status-hook.js` (between `BEGIN
history` and `END history`), tests in `crates/core/src/history/tests.rs`,
`http/tests.rs` and `tests/js/status-hook-history.test.mjs`.

## Where it comes from

Two sources, one log per session (sandbox, `session_id`):

- **Hook events.** Claude Code's hooks (`SessionStart`, `SessionEnd`,
  `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Notification`, `Stop`,
  and from hook v7 `StopFailure`)
  already reach the daemon. They give what is live: a question
  (`AskUserQuestion`), a permission prompt (with the tool it is about, from
  the `PreToolUse` before it), the start and end, and the final reply
  (`Stop`'s `last_assistant_message`). With a hook older than v3 they also
  give everything else the log has: prompts, tool calls and results, the
  final reply. Such a log is `partial`: no assistant text between tool
  calls, nothing from before the daemon saw the session.
- **The transcript's tail** (hook v3). Claude Code hands every hook the path
  of its session's transcript (a JSONL file in the sandbox). The hook reads
  **only that file**, and only when its name is `<session_id>.jsonl`, from
  the byte offset it reached last time, at most 256 KB per event, complete
  lines only. It posts what it found, **summarised** (see below), to `POST
  /api/hook/history`, in parallel with the event itself. It keeps its
  offset in `/tmp/sbxw-history/<session_id>.json` (offsets, and from hook v8
  a short digest of each title told, never text, mode 0600). A first read starts at most 2 MB from the end, on a
  line boundary, and says `reset`. A line longer than a read (a huge tool
  result) is reported from its head as a result with no head, then skipped.
  Unknown entry types and blocks are skipped; any error means nothing is
  posted this time, and the hook still exits 0.

The daemon checks that offsets line up: a post must start where the last
one ended (`from` = the daemon's `next`), else it answers `409 {next}` and
the hook continues from there. After a daemon restart the daemon knows
nothing (`409 {next: 0}`), and the hook backfills from the tail with
`reset`. A transcript that shrank or was replaced is read again from its
tail, with `reset`.

**One event, several posts.** At each event the hook posts piece after
piece until it has caught up, within a budget: at most 12 posts and 1 s,
whichever comes first; the rest goes at the next event. A hook that has
already caught up still posts one empty piece (`from` = `to`, no items): a
separate small request, in parallel with the event, as the post always was.
That empty piece is what lets a restarted daemon answer `409 {next: 0}`
right away; the reset and the 2 MB backfill follow in the same run (8 reads
of 256 KB). Before this, a caught-up hook posted nothing, the daemon never
said 409, and an idle session's log stayed empty after a restart until the
session wrote again, then filled one 256 KB piece per event. The hook never
waits for the daemon past the budget: a daemon that does not answer, or is
down, ends the run, nothing is kept, and the same piece goes again at the
next event. An idle session that fires no event at all still has nothing
until its next event (a restarted daemon cannot read a sandbox's files).

**A message sent while the agent works.** Claude Code queues it
(`queue-operation` `enqueue`). Taken when the turn ends (`dequeue`), it
becomes an ordinary `user` entry, read as any prompt. Taken by the agent in
the middle of its turn (`remove`, `absorbed_mid_turn`), no `user` entry is
ever written for it: only an `attachment` entry of type `queued_command`
with the words in `prompt`. The hook reads that attachment as the person's
prompt (`t: "user"`, the entry's timestamp), where it sits, so it shows
between the steps of the turn that took it. Only when it is the person's:
`origin.kind` `human` and `commandMode` `prompt`. A peer's message
(`origin.kind` `peer`, a cross-session message) and a task notification
(`task-notification`) are left out, as are the `queue-operation` entries
themselves. Each case has exactly one entry that gives the prompt, and the daemon
takes each byte range once (a post must start at its `next`) and clears the
log on a `reset`, so a re-read (a 409, a restart backfill) never doubles it. A message still waiting in the
queue does not show until it is taken.

`Stop`'s reply arrives before the transcript has it: it is kept as a
`provisional` item, removed when the transcript's next post arrives (which
carries the same text as an `assistant_text`). It is the end of its turn:
when a post brings items without the reply yet (the prompt the person sent,
the turn's steps), the provisional item is moved after them with a new seq
(seqs are never reused), so the prompt never shows after its reply.

## Items

Each item: `seq` (per session, increasing, never reused within an epoch, see
below), `at` (ms since the
epoch: the transcript's timestamp, else arrival), `kind`, and what the kind
carries. Absent fields are left out.

| `kind` | Carries | From |
|---|---|---|
| `user_prompt` | `text`: the person's words; a slash command or `!` command as typed (`/model opus`, `! ls`); `files`: base names of the files sent with it (see below) | transcript (a `user` entry, or a `queued_command` attachment taken mid-turn); `UserPromptSubmit` (old hook) |
| `assistant_text` | `text`; `provisional: true` for `Stop`'s early copy | transcript; `Stop` |
| `tool_call` | `tool {name, summary, id}` | transcript; `PreToolUse` (old hook) |
| `tool_result` | `result {status: ok\|error, size, head, id}` | transcript; `PostToolUse` (old hook) |
| `question` | `text` (first question), `steps` (every question with `options` and `context`) | `PreToolUse AskUserQuestion` |
| `permission` | `text` (Claude Code's message), `tool` (the call it is about) | `Notification` `permission_prompt` |
| `notice` | `text`: a start or end, an interruption, "An image was here (not kept)", an API error | both |
| `compact_marker` | `text`: the compaction summary, when the transcript has it | transcript (`compact_boundary`, `isCompactSummary`); `SessionStart source=compact` (old hook) |
| `injected` | `text`, `from` | transcript; `UserPromptSubmit` (old hook) |

`clipped: true` says the text was cut at its cap.

**A paste** (a phone message is typed as one) is recorded by Claude Code as
`<pasted_content id="X">` ... `</pasted_content id="X">`. A user text that is
exactly one such wrapper, with the same plain id on both tags, is unwrapped.
When it ends with sbxw's own attachment block (`uploads::with_attachments`: a
blank line, `Attached files (uploaded to this sandbox):`, then one
`- /tmp/sbxw-uploads/<ms>/<name>` line per file and nothing after), the block
is split off into `files` (base names only, masked like the text, at most 32)
and `text` keeps the person's words. Anything else (a header typed by hand, a
path elsewhere, mismatched ids, text around the wrapper) stays as it is.

**`injected`** is a user turn the harness wrote, never the person: a message
from another session (`<cross-session-message from-name=…>`: `from` is the
sender's name), a task notification (`from: task`), a system reminder
(`system`, also when folded into a prompt: it is split off), a local
command's output or the caveat before it (`command`), a `!` command's output
(`shell`), a hook's output (`hook`), a skill's or command's expansion
(`isMeta`: `meta`), or any other tag-shaped wrapper around the whole text
(`from` is the tag's name). The same classification sets `last_input_from`
on the session.

**`from: sbxw`** is a line the daemon typed itself (a team note, "main
moved", a relay or canvas notice, a thread briefing, a merge summary…). It has
no tag, so the text alone cannot say so: the daemon records every line it
types (`App::note_typed`, before typing; the composer's text, which is the
person's, is not recorded) and a user turn is `injected` from `sbxw` only
when its whole text (whitespace folded) equals a recorded line of the same
sandbox, typed within the last two hours. A prefix such as `[sbxw]` proves
nothing. Limits: the match is per sandbox, not per session (the same text
typed by the person in another session of that sandbox within two hours reads
as sbxw's); the record is in memory (after a daemon restart, older lines stay
the person's); the resume note the sbx start script passes to
`claude --resume` is not recorded. `last_input_from` and `last_input_sender`
follow the same rule.

**Tool summaries**, one line, at most 160 characters: Bash `$ <command>`
(first line, `…` when there are more); Read the path and the line range;
Edit the path and `-old +new lines`; Write the path and its line count;
Grep the pattern and path; Glob the pattern; Task/Agent the type and
description; AskUserQuestion the first question; MCP tools `MCP <server>:
<tool>` (no arguments); any other tool its name only. The hook sends only
the fields a summary needs (an edit's line counts, never its strings).

**Never stored:** thinking blocks, images and other binary content (a
`notice` says one was there), a tool result past its 2000-character head,
system prompts, subagent (sidechain) entries.

## Bounds

All in `sbxw_core::history::limits`, with tests:

| Bound | Value |
|---|---|
| Prompt, assistant text, injected text, compaction summary | 16 KB (cut on a character boundary, `clipped`) |
| Tool result head | 2000 characters |
| Tool summary | 160 characters |
| `from` | 80 characters |
| Items per session | 400 (older dropped, `truncated_before`) |
| All sessions | 64 MB; past it, whole logs go: ended ones first (longest ended), then the longest idle; the log being written last, and then only its oldest items |
| After a session ended | kept 1 hour |
| Its sandbox removed | dropped at once |
| A page | 100 by default, 200 at most |
| A hook post | 512 KB of body, 400 items (`413` past either) |
| Hook side | 256 KB read per event, 2 MB backfill, oversized lines skipped up to 8 MB, posts kept under 400 KB and 380 items |
| Subscription | 120 s after the last read |

Memory only: the daemon never writes a history to disk, and logs counts and
sizes at most (`tracing::debug!`), never a text.

## Masking

Every text field (`text`, the tool `summary`, the result `head`, `from`,
question steps) is masked **on ingest, before it is stored**, with the same
rules as dictation and the desktop Sessions view's sends (`sbxw_core::anonymise`): the
names the person listed in `anonymise.toml` become their aliases, and email
addresses, phone numbers, IBANs and key-shaped strings become `[email]`,
`[phone]`, `[iban]`, `[secret]`. A file that does not parse falls back to
the shapes alone, never to nothing.

What masking does **not** catch:

- short or plain secrets: a password like `hunter2`, a key under 24
  characters without a known prefix, an all-lowercase or all-hex token
  (a hex key looks like a commit hash and is left alone);
- secrets with characters outside letters, digits, `_` and `-` (base64
  with `+`, `/`, `=`; a URL's credentials `user:pass@`);
- a private key block (`-----BEGIN … KEY-----`): its lines are base64;
- names nobody listed, and any personal data that is not one of the shapes;
- the tool summary of an MCP call holds no arguments, but a Bash command
  may hold a secret passed inline (masked only if shaped);
- what reaches the daemon elsewhere: `GET /api/hook/log` keeps the last 100
  raw hook events, unmasked (prompt, tool input, `Stop`'s reply), on the UI
  listener; `reply` and `last_input` on sessions are not masked either.

A result head is still a file's or a command's output: masking reduces, but
does not remove, what a person did not ask to see.

## Routes and event

UI listener only, with the UI token like every other route:

```
GET /api/sessions/:sandbox/:session_id/history?before=<seq>&limit=<n>
```

The newest page first: up to `limit` items older than `before` (all when
absent), oldest first within the page. Answer (content invented):

```json
{
  "ok": true,
  "sandbox": "shop",
  "session_id": "0f9e8d7c-0000-0000-0000-000000000001",
  "page": {
    "items": [
      {"seq": 41, "at": 1763546400000, "kind": "user_prompt", "text": "Fix the basket total"},
      {"seq": 42, "at": 1763546401000, "kind": "assistant_text", "text": "Reading the basket first."},
      {"seq": 43, "at": 1763546402000, "kind": "tool_call", "tool": {"name": "Read", "summary": "Read /w/src/basket.rs (lines 10-50)", "id": "toolu_01"}},
      {"seq": 44, "at": 1763546402500, "kind": "tool_result", "result": {"status": "ok", "size": 1200, "head": "fn total() …", "id": "toolu_01"}},
      {"seq": 45, "at": 1763546403000, "kind": "injected", "text": "Please rebase on main", "from": "lead"},
      {"seq": 46, "at": 1763546404000, "kind": "question", "text": "Round half up?", "steps": [{"text": "Round half up?", "options": ["Yes", "No"]}]}
    ],
    "next_before": 41,
    "latest_seq": 46,
    "truncated_before": false,
    "partial": false,
    "ended": false
  },
  "limits": {"page_default": 100, "page_max": 200, "ring": 400, "text": 16384, "result_head": 2000, "subscription_ms": 120000}
}
```

**`epoch`** (every page): an opaque string naming the log's numbering. It
changes when the log is made again (a daemon restart, a log that expired)
and at each `reset` post (the backfill replaces the items with new seqs). A
reader holding items of another epoch drops them and reads the last page
again: their seqs are not comparable with the new ones. Random per daemon
run, then counting; no time, path or text in it.

`404` when the daemon holds nothing for that session. `partial: true` comes
with `partial_reason`: `old_hook: …` (the sandbox's hook is older than v3;
`sbxw up <sandbox>` installs it), `no_transcript: …` (a v3 hook could not
read the transcript: events only), `catching_up: …` (a v3 hook has not
posted yet, for instance right after a daemon restart).

```
DELETE /api/sessions/:sandbox/:session_id/history/subscription
```

Stops the nudges for that session.

**The nudge.** `/api/stream` carries `history` with `{"sandbox", "session_id",
"seq"}` (no text) when that session's log grew, **only while a UI is
subscribed** to it. Reading a page subscribes for 120 s, and every read
renews it: a UI that re-reads on each nudge and on each `session` event of
the session it shows stays subscribed. Chosen over a stream parameter
because the desktop keeps one `/api/stream` open for everything and changes
its selected session often: a parameter would mean reconnecting the stream.
The subscription is the daemon's (any UI reading it makes the nudge go out
on the bus), so two windows showing different sessions both get theirs.

Agent listener: `POST /api/hook/history`, the hook's post, accepted for the
sandbox the token proves (a `sandbox` field in the body is ignored), body
`{session_id, from, to, reset, items, prior_session?}`; `200 {next}`,
`409 {next}`, `413`, `400` (no session id).

## The phone's conversation

`GET /r/leaders/:sandbox/history` (the remote listener) reads the same log
for the sandbox's main session, folded for the phone: a run of tool calls,
results and harness turns is one `steps` row with a `count`. Its `limit`
counts those **rows**, not items:

- no `after`: the last `limit` rows older than `before`, and `next_before`
  for the page before (the first item the oldest row stands for, so a run of
  steps cut at the edge is not lost);
- `after=<seq>`: only the rows newer than that seq, the oldest `limit` of
  them, and `more: true` when others follow, with `latest_seq` set to the
  last row's seq to read again from. Never the end of the log in place of
  what follows `after`.

The page opens with the last 16 rows (`RC_FIRST_ROWS`: about five
exchanges) and reads 30 older ones (`RC_OLDER_ROWS`) each time the log is
scrolled to its top, keeping the row in view where it was. It reads newer
rows on each nudge with `after` its last seq; an answer with another `epoch`
drops the rows and reads the last page again. A message sent from the page
is drawn at once as a pending bubble ("Sending…", then "Sent"), placed
before anything that arrives after the Send, and replaced by the history's
own prompt when it comes. `POST /r/leaders/:sandbox/message` answers
`{ok, masked, text, after, epoch}`: `after` is the log's newest seq just
before the daemon pressed Return, `epoch` its numbering, `text` the words as
typed (masked, trimmed, without the block of attachment paths). The prompt
is the first prompt row of that epoch newer than `after` (the same words
first). After another epoch (a restart, the hook's backfill) the bubble
matches the newest prompt with its words, typed or masked, else with its
files. The page does not rely on the event stream's nudge alone: it reads
`after` itself at fixed delays after the Send (`RC_CATCH_UP_MS`, up to
60 s), and a bubble still unmatched after 60 s says "Sent, waiting for the
agent" (it is still replaced when the row comes). The event stream sends a
`history` nudge for every leader when it fell behind the daemon's events.
A refused send shows "Not sent" for 4 s and leaves the text in the
composer.

## Sessions: ended, continues, who wrote the last input

Additive fields on `SessionInfo` (`GET /api/sessions`, `session` events):

- `ended: true` and `end_reason`, only on a session's last payload:
  `session_end:<Claude Code's reason>` (`clear`, `logout`,
  `prompt_input_exit`, `other`), `replaced` (the same agent process started
  another session), `process_gone` (its process no longer runs),
  `sandbox_stopped`, `thread_closed`.
- `continues`: the session this one follows: the one the same agent process
  ran before (`/clear`, `/resume` inside the running claude), or the one its
  transcript names (a `claude --resume` in a new process, when the
  transcript's first entries carry the old `sessionId`: format-dependent).
- `last_input_from`: `person` or `injected`; `last_input_sender` for an
  injected one when known.

How records are retired: a v3 hook reports `agent_proc` (`<pid>:<start
time>` of its nearest non-shell ancestor, the claude process) on every
event, and on `SessionStart` `live_procs`: the same key for every process of
the agent's name alive in the sandbox, from `/proc`. A v4 hook lists every
Claude-like process (`claude`, and the versioned binary `2.1.328` that
Claude Code's background sessions run as) and says so with `live_scope:
"claude"`. On a `SessionStart`, the daemon retires, **in the same sandbox
only**, the records whose process is known (reported by a v3 hook) and is
either this one (`replaced`) or not in `live_procs` (`process_gone`), and
the second **only when the list covers that record's process name**: the
record's agent name is the name the list was made for, or, from a v4 hook,
any Claude-like name. A background session's start (its process named
`2.1.328`, its v3 list holding only that name) therefore never retires the
terminals' `claude` sessions; before this rule it retired all of them. A
record whose process or name is not known is never retired; when `/proc`
cannot be read there is no list and nothing is retired; no time-out. A
second live terminal on the same checkout keeps its row. Retiring a dead
`tty` record is what makes a restarted main session answerable again:
nothing becomes answerable otherwise.

Claude Code's background sessions (`CLAUDE_CODE_SESSION_KIND=bg`, forwarded
by hook v4 as `session_kind`; from a v3 hook, an agent process named like a
version) are listed with `kind: "background"`. They have no terminal: never
answerable, not counted among the main checkout's sessions, and not the
sandbox's model. Their conversation is read like any other.

## The session's title

Each `SessionInfo` (`GET /api/sessions`, `session` events) may carry `title`:
the label Claude Code shows for the session in `/resume`. A string, one line,
at most 120 characters, left out when unknown. For a UI to show; agent-made
text, never parsed, never a command, never trusted for anything. Another
agent (codex, gemini) or a shell reports none.

**Where it comes from.** The session's transcript, the file the hook already
reads (hook v8; an older hook sends none and nothing breaks, a v8 hook
against an older daemon is ignored). Claude Code writes two kinds of entry,
each repeated many times through a file, the title possibly changing:

```
{"type":"ai-title","aiTitle":"…","sessionId":"…"}          generated by Claude Code
{"type":"custom-title","customTitle":"…","sessionId":"…"}  given by the person (/rename)
```

Shape checked against Claude Code 2.1.339's own transcripts in the build
sandbox (only these three keys; the entries come back near the end of a file
after each turn, so the hook's 2 MB tail read finds them again). The rule:
**the person's title wins over the generated one; within a kind, the last
entry wins.** With neither, no title: nothing is made up (not from the first
prompt, whatever `/resume` itself may fall back to; unverified).

**How it travels.** The hook keeps, per piece it reads, the last title of
each kind (400 characters at most) and adds `ai_title` and/or `custom_title`
to the `POST /api/hook/history` body, only when its digest differs from the
one kept after the last accepted post. The daemon applies them **only when the
post is accepted** (a `409` sets nothing; the hook then does not count it
told and sends it again), so after a daemon restart (`409 {next: 0}`: the
digests are dropped) the backfill reports the titles again. A title that was
not in the tail window stays unknown until Claude Code writes it again. The
daemon owns the rule above, so it can change without reinstalling hooks. A
title that arrives before the session's first hook event is kept for it
(bounded, like an early model).

**Bounds and masking** (`sbxw_core::agents::clean_title`, `TITLE_MAX`): every
white space (line breaks, tabs, the line and paragraph separators) becomes one
space, other control characters and the invisible characters of
`invisible.rs` are removed, at most 2000 characters are looked at, the text is
masked **on ingest** with the person's anonymise rules exactly as history
texts are (names listed, `[email]`, `[phone]`, `[iban]`, `[secret]`; same gaps,
see Masking), then cut at 120 characters on a character boundary, after the
mask, so the bound holds for what is shown and a cut cannot leave an address
half masked. The cut has no ellipsis. A title that comes to nothing is ignored.

**In memory only.** Kept on the session's record with the rest of it; never
written to a file sbxw writes (the hook's state file holds a 16-hex digest per
kind, not the text), never logged (the daemon logs two lengths at most), never
in an error message. It goes when the session ends (its last payload still
carries it) or its sandbox goes. It is not in the hook events, so
`GET /api/hook/log` does not hold it, and the hook's own log line says counts
only.

## Codex

A Codex session has no hooks sbxw installs, and sbxw writes nothing in
`~/.codex`. What sbxw knows of it comes from a program of its own, the
**follow program** (`assets/codex-follow.js`, installed as
`~/.sbxw/codex-follow.js`), which follows the session files Codex writes
(its rollouts) and posts two kinds of request to the agent listener, with the
sandbox's token as the status hook does:

- **A report**, `POST /api/agent/report`: one event of one session.
- **The conversation**, `POST /api/hook/history`: the route above, with the
  same body, offsets and answers (`200 {next}`, `409 {next}`, `413`, `400`).
  Nothing in it is tied to Claude Code: a Codex session is taken as it is.

Code: `sbxw_core::agents` (`Report`, `ReportEvent`, `AgentBook::apply_report`),
`App::ingest_report` in `crates/daemon/src/svc/agents.rs`, the route in
`http/agent.rs`, the install and the launcher in `sbxw_core::tooling`
(`Tooling::codex_follow`, `codex_follow_launcher`).

### The report

```
POST /api/agent/report        (agent listener, Authorization: Bearer <token>)
{ "agent": "codex", "session_id": "...", "event": "turn_start" | "turn_end" | "alive" | "ended",
  "cwd": string|null, "model": string|null, "effort": string|null,
  "title": string|null, "reply": string|null, "at_ms": number }
```

A closed shape: unknown keys are ignored, and the body is 256 KB at most.
`200 {"ok": true}` and nothing the program acts on: the route carries no
decision (no deny, no inbox, no context for a new conversation), which is why
it is not `/api/hook`. Refusals: `400` for an agent other than `codex`, an
unknown event, a missing session id or one over 128 characters; `401` without
a known token; `403` when the token's sandbox is not a Codex sandbox (a Claude
Code sandbox's sessions are told by its hooks alone); `413` past the size.

A report folds into the same per-session record the hooks feed, so the
session is listed by `GET /api/sessions`, sent as `session` events and counted
for its sandbox's row as any other:

| Event | Effect |
|---|---|
| `turn_start` | `working`; the last reply is cleared |
| `turn_end` | `idle`, with `reply` |
| `alive` | `idle` when the session is new, no change otherwise |
| `ended` | the session's last payload (`ended`, `end_reason: "session_end"`), then gone; its history expires as any ended session's |

Any event makes a session nobody had heard of, except `ended`. `cwd`,
`model`, `effort` and `title` are taken from any event when given; `null`
means no news, never an erasure. `reply` is read at `turn_end` only. `at_ms`
is accepted and not used: the daemon stamps arrival, as it does for hooks. A
report that changes nothing a screen shows (an `alive` repeated) sends no
event.

On `SessionInfo`, for such a session: `agent` is `codex` (the session's kind
word; `claude` for a Claude Code session, as before), `reports` is `"turns"`
(absent for Claude Code, whose hooks report everything), `effort` is the
word Codex names (absent when unknown), `model` is the id reported (no
`model_name`), `title` the reported title. `origin` is `tty` when the
reported `cwd` is the sandbox's workspace, else `unknown`; never `remote`.
`mode` stays `claude`.

### What is not reported

- **No question, no steps, never "waiting for the person".** With approvals
  off, the end of a turn is when a Codex session waits. `state` is `working`
  or `idle`, never `attention`.
- **No activity** (which tool runs), no `last_input`, no background work, no
  stop on a usage limit, no cost (the sandbox row's tokens and estimate come
  from another reader, see `desktop/docs/daemon-api.md`).
- **Nothing between turns.** A session nobody has started a turn in is known
  from the program's `alive` only.

### Typed into: the person's own words only

One thing is typed into a Codex session from sbxw: the words a person sends
from a composer (the Sessions view, the chat dock). The feature word is
`session_input`, which Codex has; it means exactly that, and no longer
"anything sbxw types".

**The one door.** `POST /api/chat/push` with `{text, name}` for a Codex
sandbox types `text` into the sandbox's main agent pane and submits it, as it
does for Claude Code (sanitized, a bracketed paste when bulky and the terminal
asked for it, then Return as its own keystroke). Only when that pane's session
already runs in sbxw (its terminal was opened): otherwise `400` with "Open
<name>'s terminal first: sbxw types into a Codex session only once it runs".
Nothing is created, started or opened for it, and sbx is asked nothing. The
text is never logged and is not recorded as sbxw's. Checked by the person on a
real Codex terminal: several pasted lines then Enter are one message, and a
line submitted while a turn runs is queued by Codex and sent after it.

Refused through the same route, for a Codex sandbox:

- `thread`: "Threads of a Codex sandbox are not built yet".
- no `name` (`fresh`, `session`, the default chat): these create a sandbox.
  One that turns out to be Codex's is never typed into.
- a text that carries the composer's block of attached files, that is a line
  equal to `Attached files (uploaded to this sandbox):`: "Attaching files to a
  Codex message from sbxw is not built yet". This is the feature word
  `session_files`, which Codex lacks: it is in `unsupported` of a Codex row
  and of the agents list, so a screen draws no Attach for it. Limit: a person
  who types that exact line by hand is refused too. The upload route itself
  (`POST /api/sandboxes/:name/upload`) is the Files upload box's as well and
  stays open for a Codex sandbox.

A third feature word, `session_commands` ("Skills and commands in a
message"), is one Codex lacks ("sbxw's skills and commands are not installed
for Codex"): it is in the same lists, so a composer drops its "/" list. No
route changes with it.

**Everything sbxw types itself stays refused**, by a check that does not read
`session_input` (`AgentKind::takes_sbxw_lines`, false for Codex, not a feature
word and in no list), with "sbxw types into a Codex session only the words you
send from a composer, once its terminal runs": the inbox's fixed line (team
notes, relay and canvas notices; skipped), the `/lead` and Remote Control
commands, a slash command (a skill, `/model`), and the canvas prompt (`POST
/api/canvas/ask`, `400` before a canvas is made: it carries a line of
sbxw's).

**No question to answer.** `answerable` is always `false`, with
`unanswerable.reason: "no_question"` (a Codex session reports turns, never a
question); `POST /api/answer` is `409`, "A Codex session reports no question
to answer". A daemon from before this door said `"session_input"` there.

**The phone stays read only.** The sandbox is `read_only: "phone_input"`
there, which closes its model, skill, lead and canvas doors, and its message
is refused (`409`, "Typing into a Codex session from the phone is not built
yet") before anything is copied or typed. A file the phone uploads for a
message is still spooled on the Mac and never reaches the sandbox.

The terminal itself is untouched: a person types in the pane, raw input
(`POST /api/input`) and the Esc interrupt work as for any agent. A sandbox of
an agent sbxw does not run is typed into as before. Not checked on a real
Codex terminal: a paste without bracketed paste markers, a line starting with
`/` or `!`, and typing while Codex shows a screen that is not its prompt (a
notice, a sign-in): the door types whatever the pane shows.

### Masking and bounds

`title` and `reply` are the agent's or the person's text: masked **on
ingest** with the person's anonymise rules, as history texts are (see
Masking, and its gaps), then cut. The title is one line of at most 120
characters (`clean_title`); the reply at most 80 lines and 4000 characters,
as a Claude Code reply is cut (a Claude Code `reply` is not masked; a Codex
one is). `model` is cut at 120 characters, `effort` at 40 on one line, `cwd`
at 1024. Neither text is parsed, kept raw (a report is not in `GET
/api/hook/log`) or logged: the daemon logs two lengths at most. In memory
only, like the rest of the record.

### The conversation

Items the follow program posts are the hook's kinds (`user`, `assistant`,
`tool_use`, `tool_result`), read, masked and bounded as above. A command
Codex ran is posted as a `tool_use` named `Bash` with `input.command`, so its
summary reads `$ <command>`; any other name shows as the name alone. A user
text is classified by the same rules as Claude Code's (a text wholly wrapped
in a tag reads as `injected`). The log is not `partial`. No provisional reply
is kept from `turn_end`: the reply arrives with the program's next post.

### Installing and running the program

The tooling batch of a Codex sandbox is two pieces, both files of sbxw's own:
the agent token, and `codex-follow` (the program, with the daemon's agent
port in place of `__PORT__`, written when missing or different, mode 0644).
A Claude Code batch never carries it. An existing Codex sandbox gets it at
its next bring-up while it runs, as tooling updates reach any sandbox.

The daemon keeps it running with one `sbx exec <sandbox> -- sh -c
<launcher>`: nothing when the file is missing, nothing when a process whose
command line starts with `node /home/agent/.sbxw/codex-follow.js` exists
(read from `/proc`), else the program started in a session of its own, with
no terminal and no output. It is asked:

- after the tooling batch of a bring-up of a running Codex sandbox;
- from the pass that lists running sandboxes every 15 s
  (`App::follow_tick`): when a Codex sandbox is first seen running, then
  again every 5 minutes while it runs (`FOLLOW_EVERY_MS`), never sooner. The
  program ends for good on an error of its own and does not restart itself;
  the launcher starts nothing when one runs. A sandbox that stopped is
  forgotten and asked at once at its next run; a daemon restart asks each
  running one at once.

Never for a Claude Code sandbox (no sbx call), never for a sandbox that is
not listed running (`sbx exec` would start it). A start that fails is logged
and waits for the next ask. The program keeps a lock of its own
(`/tmp/sbxw-codex-follow.pid`), so a second copy ends at once. A sandbox on a
remote host goes through that host's sbx, and its program reaches the daemon
through the link's tunnel, as the hooks do.

### Limits

- A process started this way outliving its `sbx exec` was checked once on
  sbx 0.55.0 (a backgrounded `sleep` was still listed afterwards); two
  entries matched, so it is very likely, not proven to the pid.
- If the program dies while its sandbox keeps running, it is back within 5
  minutes; until then the sessions keep their last state. It ends for good
  on a `403` (the sandbox is not Codex's).
- After a daemon restart the sessions are unknown until the program's next
  report (its `alive`), and the history answers `409 {next: 0}` until it
  backfills.
- A Codex sandbox made outside sbxw has no token and no program: its
  sessions are not shown.
- The rollout's format is Codex's own and may change with a release; what
  the program reads of it is described with the program.

