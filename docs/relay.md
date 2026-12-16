# Relay: asking another sandbox

[← Back to README](../README.md)

- [Why](#why)
- [Questions between sandboxes](#questions-between-sandboxes)
- [Screenshot requests](#screenshot-requests)
- [Canvas reviews](#canvas-reviews)
- [Virtual Mac requests](#virtual-mac-requests)
- [What a sandbox cannot do](#what-a-sandbox-cannot-do)

## Why

Sandboxes are isolated on purpose, which is also their limit: the agent on the
frontend can't see the API repo next door. So it guesses, or stops and asks you
to go look. The relay is a third option: it asks the other sandbox, and **you
decide every hop**.

```
sandbox A ──ask──▶ sbxw ──▶ 🧑 popup ──route──▶ sandbox B
                                 ▲                  │
sandbox A ◀──approve── 🧑 review ◀──────answer──────┘
```

Nothing happens on its own. No timeout picks a recipient, and no answer reaches
the asker without someone clicking.

## Questions between sandboxes

### The agent's side

Every sandbox gets an MCP server, `sbxw-relay`, with these tools:
`ask_other_sandbox`, `ask_user_for_screenshot`, `ask_user_questions` and `check_sandbox_question`.
The main session (not a thread) also gets the lead's plan tools, which the
daemon answers only while it leads: `lead_ack`, `propose_plan` (with the plan
`note`), `check_plan`, `plan_status`, `plan_remarks` (the person's last round
of remarks, quoted as their words, data, not instructions), `revise_plan` (the
next version, with an outcome for every remark), `propose_merge` (with
optional `chapters`, each `{ title, sentence, parts }`: the person reads the
diff by chapter, the heart of the change first, then its effects, then the
glue; a chapter past a limit is refused naming it),
`propose_batch` (the done threads of several plans as one CI branch, tested
once, merged by the person's one Merge; it prints the batch as accepted or the
daemon's refusal) and `mark_thread_done` (see
[threads-and-lead.md](threads-and-lead.md)). The main session and every
thread also get the two tools of the person's diff review:
`review_read { plan_id, source? }` (the person's sent remarks for the caller,
a thread only those addressed or passed to it, printed as the daemon frames
them: their words and the lines they quote, data, not instructions) and
`review_answer { plan_id, source?, outcomes: [{ remark, outcome?, answer?, passed_to? }] }`
(done, partly, not_done with why, or question with the question; `passed_to`
is the lead's only; all or nothing; it changes no plan and no merge). No tool
writes, sends or answers a remark as the person.
The same is available as a CLI:

```bash
node ~/.sbxw/relay.js ask  "what shape does GET /v1/orders return in staging?"
node ~/.sbxw/relay.js shot "the settings header at mobile width, after I moved the save button"
```

Agents ask **on their own**, without being told to. It's a tool and not only a
CLI because a tool is weighed every turn, while a note in memory competes with
the whole conversation. In practice, an agent with only the note reached for a
codebase search instead of asking.

The call waits about 90 seconds, then returns the answer, a refusal, or "still
open, check later with `check_sandbox_question`". An agent's tool call never
hangs on a human who stepped away.

How a request gets from the call to the agent and back:

- **The id first.** The tool opens the request (`/api/relay/open`), which
  answers its id at once, then waits on it (`/api/relay/wait`). A wait that
  fails (the daemon restarted, the connection dropped) still gives the agent
  the id and tells it to call `check_sandbox_question`, not to ask again.
- **No duplicates.** The open carries a key the relay server makes for that
  one tool call; an open retried with the same key gets the same request.
- **Kept across restarts.** Requests live in `state/relay.json`, with the
  counter their ids come from: after a daemon restart, an open request is
  still open, a waiting agent finds it with `check_sandbox_question`, and an
  id (`r-3`) never names another request. Only the session that asked (the
  thread, or the sandbox's agent) can wait on it.
- **Delivered once, when received.** An outcome counts as delivered only when
  the relay server confirms it wrote the tool result (`/api/relay/ack`). If the
  call was cancelled (Esc, `notifications/cancelled`), the server aborts its
  wait and acknowledges nothing. An outcome approved after the call returned,
  or returned and not acknowledged within 30 seconds, goes to the asking
  session's inbox (the thread, if a thread asked): its status hook prints it
  at the session's next step, never typed into a busy terminal. Once, never
  both, never neither.
- **Whole answers.** An answer is kept up to 200,000 characters and read in
  parts of about 12,000: a result that has more says so, and
  `check_sandbox_question` with `part: 2` (or `relay.js wait <id> --part 2`)
  reads the next. A round of questions may be 32,000 characters long.
- **Nobody forgotten.** A request that has waited on you for 10 minutes with
  nothing done is reminded once. One still open after 6 hours is closed, and
  the asker is told so.

### Your side

A popup shows the question and one button per running sandbox:

<img src="images/relay.png" alt="An information request from api: the question, buttons for myapp and shop, and a box to answer it yourself" width="600">

1. **Route it:** click a sandbox. A one-line notice goes to that agent's inbox
   (printed at its next step, never typed while it works), and it fetches the question with `node ~/.sbxw/relay.js show <id>`, framed
   as untrusted data, with the id it must answer with. A sandbox brought up
   before this version has no `show` until you run `sbxw up` for it.
2. **Carry on:** the popup shrinks to a corner card while the other agent
   works. It comes back by itself when the answer lands.
3. **Review the answer:** it arrives **editable**. Trim it, cut a secret out,
   or rewrite it. Only then does the asker receive it.

Other choices:

- **Answer it yourself:** type in the box and send, no second sandbox needed.
- **Refuse:** a full stop. Nothing is released, and the agent is told not to
  ask again.
- **Later** (or Esc): parks it behind a header badge. The badge counts only what
  waits on *you*.

Routing to a sandbox whose agent can't start bounces the request back with the
reason.

## Screenshot requests

An agent can't see what it just built. The code compiles and the diff is right,
but "the code is correct" and "it looks correct" are different claims. So it can
ask to be shown:

```
sandbox A ──shot──▶ sbxw ──▶ 🧑 popup ──paste / drop / capture ×N──▶ sandbox A
```

There's no routing step: nobody else is looking at your screen.

<img src="images/screenshot-request.png" alt="A screenshot request from api: the view it wants, a drop zone, Paste from clipboard, Capture a window, Choose a file, and a box to describe it in words" width="600">

- **Add images four ways:** paste from the clipboard (⌘V works too), drop
  files, choose files, or **capture a window** through the browser's own picker.
  Clipboard and capture need the page on `localhost`, not a LAN address.
- **Several at once:** up to six images and 16 MB, numbered in the order the
  agent receives them. One interruption for a before/after or two breakpoints.
- **Preview first:** you see exactly what is sent. Images are scaled to 1600px.
- **Words work too:** describe it instead, and the agent works from the
  description.
- **Refuse** is an ordinary answer: the agent carries on, says what it changed
  and what it expects, and won't ask again for the same view.

Through MCP, the images come back **in the tool result**, so the agent actually
looks at them. They're also saved in the asking sandbox as
`~/.sbxw/shots/<request-id>-1.png`, `-2.png`… for later turns. The daemon never
writes into a sandbox: the image data travels in the approved reply and the
sandbox's own CLI writes the files.

The [browser side panel](chat.md#the-browser-side-panel) can answer a
screenshot request with a capture of the app's tab.

## Canvas reviews

A canvas is one review session of one sandbox. The agent adds screenshots
of the app it works on; you zoom and pan over them in the desktop app's
**Canvas** view, pin numbered remarks on points of a shot, place notes and
example pictures, then press **Send remarks**. The agent reads the round
with a tool and works on it. Everything stays on this computer's disk until
you delete it.

| Tool | What it does |
|---|---|
| `canvas_add_shots {canvas?, title?, shots: [{file, title, note?, width?, screen?}]}` | Reads each file inside the sandbox and posts it; returns the canvas id, how many were kept, and why any was refused. One call is one round. |
| `canvas_add_diagram {canvas?, title?, file, kind?, replace?}` | Reads a JSON file inside the sandbox (sbxw's diagram schema, or an Archify file) and posts it; the daemon imports, checks and lays it out on the canvas. Returns the diagram id (`d-…`) and the canvas id. `replace: "d-…"` sends a new version of a diagram the agent added. |
| `canvas_read {canvas?}` | The remarks of the review rounds not read yet: pins with their number, the shot's title, the position (percentages and a hint such as `top-left`) and the text; notes; each example picture's path inside the sandbox; for each diagram the person changed, the changes in plain sentences and the path of the whole diagram saved in the sandbox. Each round is handed over once. |
| `canvas_list` | The sandbox's canvases: id, title, shots, rounds, unread review rounds. |

**Asking for shots from a canvas.** **Ask the agent for screenshots** (on an
empty canvas, or when the sandbox has none) types the prompt into the chosen
session after one confirmation, with a line under it naming the canvas
(`pass canvas: "c-…" to canvas_add_shots`). The canvas then waits: it shows
**Asked web-app for screenshots 1 min ago**, its entry in the picker says
*waiting for shots*, and **Stop waiting** ends it. While it waits (6 hours at
most), any `canvas_add_shots` call that names no canvas lands there, even with
a `title`. The first shot ends the wait, and the rest of the same call follows
it. With no canvas open, a new one named "Screenshots" is made for the
request. If the prompt cannot be typed (no live session), nothing waits and
that new canvas is removed again.

An agent reaches only its own sandbox's canvases (its token says which
sandbox it is; a body field never does). It cannot delete a canvas, edit a
remark or read another sandbox's canvas.

**Layout.** Each round is a grid below the earlier ones (12 desktop shots
make 4 columns of 3 rows, 9 make 3 x 3, phones share a cell three by
three), its title under each shot. Give the same `screen` key to the same
screen in every round: it takes the same cell as before, so before and after
line up in one column; a new screen goes after the earlier ones. A shot the
person moved keeps its place. Canvases made before grids are laid out again
once, when the daemon reads them, unless the person had arranged them.
In `canvas_read`, a picture the person added is "Example N".

**Limits.** PNG, JPEG or WebP, checked by content, never by name (animated
pictures refused); 20 MB and 8192 px a side per picture; 24 shots a round;
500 MB of pictures a canvas; titles 120 characters, notes and remarks 2000.

**Diagrams.** An agent puts a workflow, a sequence, a data flow or a
lifecycle on the canvas with `canvas_add_diagram`; the person moves, renames,
connects, adds and deletes its boxes in the desktop app. The file is either
sbxw's schema (`{version: 1, kind, title, direction?, lanes?, groups?,
nodes: [{id, label, sub?, shape?, lane?}], edges: [{from, to, label?, style?,
order?}]}`, written out in `crates/core/src/diagram.rs`) or an Archify JSON
file (it has `diagram_type`), imported. Nodes without `x` and `y` are laid
out by the daemon. Each tool call is one round: the diagram sits below the
earlier rounds. When the person sends a round, every diagram they changed
since the agent last knew it goes with it; `canvas_read` gives its changes
as sentences (`Renamed node review from "In review" to "Lead review".`) and
writes the whole diagram, as sent, to
`/tmp/sbxw-canvas/<canvas id>/<diagram id>.json` inside the sandbox (the
relay server writes it, files 0600, folders 0700, names made only from ids
it checked). The agent edits that file and calls `canvas_add_diagram` with
`replace`; that is refused while the person has changes the agent has not
read, so nothing they did is lost silently. Two editors of one diagram do not
overwrite each other: a save names the revision it started from and is
refused (409) when the diagram moved past it.

The tool reads a file only when its real path (links followed) is a `.json`
file inside the workspace, the home or `/tmp`, and not inside `~/.sbxw`,
`~/.claude`, `~/.ssh`, `~/.config`, `~/.aws`, `~/.gnupg`, `~/.docker` or
`~/.kube`.

| Diagram limit | At most |
|---|---|
| a diagram's file, and one diagram as stored (laid out) | 256 KB |
| nodes, edges, lanes, groups | 200, 400, 16, 32 |
| title; node, lane, group and edge label; node `sub` | 120; 80; 160 characters |
| diagrams a canvas | 50 |
| diagrams of one canvas together (their current versions, compact JSON) | 2 MB |

Ids (`a-z 0-9 _ -`, 40 characters) are refused, never cleaned into shape;
every text goes through `canvas::clean`. A diagram's id (`d-` and 12 hex
digits) is generated by the daemon, never taken from the file.

**On disk.** `~/.sbxw/state/canvas/<id>/`: `canvas.json` and the pictures,
each under a name sbxw generates (`s-<12 hex>.png`). Nothing an agent or a
person types is used as a path. Folders 0700, files 0600, atomic writes.
The daemon's log has ids, counts and sizes, never a title, a remark, a
diagram label or a picture. Canvases are never deleted on their own, not even with their
sandbox: the Canvas view shows each one's size and the total, and deletes
one canvas or every canvas older than a date, each after one confirmation.

**Sending.** One confirmation lists the target session, every remark in
full and each example picture (local path, size, a box to tick for a file
that looks secret). On Send, sbxw copies the pictures into the sandbox
(`/tmp/sbxw-uploads/...`, as dropped files), records the round and types
one fixed line: `[sbxw canvas · c-…] review round 1 is ready: run
canvas_read to read the person's remarks`. A session started before this
version has no `canvas_read` until `sbxw up <sandbox>`.

**Where a shot comes from.** `canvas_add_shots` reads a file inside the
sandbox, so every source must leave a PNG, JPEG or WebP on the sandbox's
disk first. Each of these does:

| Source | How the agent gets a file | `width` to give |
|---|---|---|
| The sandbox's shared browser (the one the person watches in the Browser panel) | `node ~/.sbxw/browser/browser.mjs viewport mobile` (or `tablet`, `desktop`, `<w>x<h>`), `open <url>`, then `shot /tmp/shots/home.png`: Chromium's `Page.captureScreenshot`, written as a PNG at that path. With Playwright over `http://127.0.0.1:9222`, `page.screenshot({ path })` does the same. | the viewport's width (390, 820, 1280 or the `<w>` given) |
| A headless Chromium of the agent's own | The same Chromium binary (`agent-skills` kit). The kit's hook refuses a one-off launch once and points to the shared browser, which the person can watch: use the shared one. `SBXW_OWN_BROWSER=1` lets a project's own runner (a Playwright test with `screenshot: 'on'`) write its files, which can then be posted. | the test's viewport width |
| The virtual Mac | `mac_screenshot` (or `screenshot: true` on another `mac_*` call): the relay server saves the PNG it shows the agent as `.sbxw-artifacts/mac-shots/mac-<time>.png` in the workspace (else `~/.sbxw/shots/`), and says the path in its answer. The newest 40 are kept, so post them before taking many more. | none: it is the whole Mac screen, not a page, and the canvas sizes it by its pixels |

So an agent never needs a picture it can only see: the shared browser and
the Mac both leave a file, and a test runner's output is a file already.
Without the `agent-skills` kit there is no Chromium in the sandbox, and
without `sbxw:terminal-mac` no `mac_*` tool: then only files the project
makes itself can be posted.

**On the phone.** A paired phone (see [security](security.md#remote-access))
sees the canvases of every sandbox it reaches, one shot per page, adds pins
and notes on shots and sends the round: sbxw types the same fixed line. It
gets a notification when an agent posts a new round. The phone does not add
example pictures; a round with pictures added on the Mac is sent from the Mac.

## Virtual Mac requests

With the [`sbxw:terminal-mac`](../assets/terminal-mac/README.md) kit, a
sandbox may ask to **boot the virtual Mac** or to **publish a port** to it.
Each is a relay request of its own kind: never routed, a yes or a no. The
card says what will happen in sbxw's words, then quotes the agent's reason.
**Approve** runs it, and the request is settled with what came of it (the URL
to open, or the error), so the agent reads the outcome rather than "approved".

## Questions for you

`ask_user_questions` puts a set of questions to **you** (a `/grill-me`
round, or any batch of decisions that are yours) and blocks until you have
answered (10 minutes, then a request id for `check_sandbox_question`). Each
question carries a title, the question and the agent's recommendation.
`/grill-me` asks its rounds this way in sbxw.

The round opens this popup like any other request, on **one form**: who
asks (sandbox and thread), the agent's intro if it wrote one, then every
question in order with its id, its title, the question, the agent's
recommendation on its own line, and an answer field. **Use the
recommendation** fills a field with it. A question you leave empty is
skipped. **Send answers** (or Ctrl+Enter, ⌘+Enter on a Mac) releases them
all at once, one line per answered question (`Q1 : …`), which is what the
tool returns. Personal data is masked first, as the
[Jarvis](web-ui.md#jarvis) masks what it sends; if the
masking is not available or fails, nothing is sent. Tab moves from one
answer field to the next. The popup does not take the keyboard from a
terminal until you click into it.

You can also **route the round** to another sandbox, with the same buttons
as a question: its agent gets the round as untrusted text from another
agent and is asked to draft the answers in the `Q1 : …` format. Its draft
comes back to the popup, shown as it was written and filled into the form,
for you to edit, discard with **Clear the draft** and answer yourself, or send. Nothing reaches the
asker until you click **Send answers**. **Refuse** sets the round aside and
tells the agent so.

**Read aloud** (shown when Jarvis's voice is set up) reads the round
with Jarvis's voice: the intro, then each question with its
recommendation. Click again to stop. Nothing is read in full on its own;
with the voice on, a short spoken cue says a round has arrived.

### A round about a ticket: Ask on the issue

The lead, while it reads a Planned ticket no thread works on yet and before
you approve a plan, may name that ticket for the whole round
(`ask_user_questions`' `ticket`, `"T-14"`). sbxw checks it itself: the asker
is the sandbox's lead (not a thread), the ticket is one of that sandbox's,
Planned, with no thread. Otherwise the round opens as an ordinary one and
the tool's answer starts with why the ticket was ignored.

When the ticket comes from a tracker whose source has **Agents may ask
questions on the issue** ticked (see
[Tracker sources](threads-and-lead.md#questions-on-the-issue)), the round
also offers **Ask on the issue**: instead of answering, you publish the
questions as a new comment on the ticket's issue. The text offered is the
round's questions only (each title and question, numbered; never the
lead's recommendations), editable, under a fixed first line you cannot
remove: `[sbxw agent] Question from the lead of <sandbox>:`. It is masked
for personal data by the daemon before anything is queued; a masking that
fails sends nothing. When the button is not offered, the round says why (no
tracker issue, ticket sync off, the checkbox off). On Send the ticket goes
back to Backlog marked **needs clarification**, and the round is settled
with fixed words telling the lead the questions were published on the
issue, that the ticket is back in Backlog and must be left out of the plan.
The route is the UI's only (`POST /api/relay/:id/publish {text}`); no agent
route reaches it.

## The inbox: how sbxw hands an agent text

Whatever sbxw has for an agent session of its own accord (a relay answer the
agent no longer waits for, a request routed to it, a team note, a merge
result, a plan's approval, refusal or changes asked for a lead whose `propose_plan`,
`revise_plan` or `check_plan` came back pending, a
thread's briefing, a board refusal, a ticket sent to the lead) goes through
one call, `App::deliver` (crates/daemon/src/svc/inbox.rs). It is filed in the
inbox of that session's role (the sandbox's main session, or one thread;
never a session id, so the next conversation of a thread gets what the last
did not read), kept in `state/inbox.json` across restarts, and handed over:

1. **By the status hook's answer, never typed.** On `PostToolUse` (the main
   conversation's, never a subagent's), `UserPromptSubmit` and `SessionStart`
   the messages go as `additionalContext`; on `Stop`, as the reason that
   keeps the agent going (`decision: "block"`), once: a `Stop` that already
   kept it going (`stop_hook_active`) carries only messages never offered. A
   busy agent gets them at its next tool call; one ending its turn, before it
   goes idle.
2. **One fixed line, only when the session is idle at its prompt**: `[sbxw]
   sbxw has messages for you: they come with this turn, from sbxw's hook.`
   starts a turn, whose hook carries the content. The line never holds a
   message's words. It is typed under the phone's idle rule (one session,
   idle, no question or prompt open, no tool call in the last 3 s, bracketed
   paste on), at most once a minute per session, and never to a session
   whose hook is too old to print an inbox. The main session is the one
   tty session of the sandbox, Claude Code's background sessions and their
   spares never counted; of several, the one whose agent process sbxw's
   terminal runs (its attach), and none when that cannot be told.

   When the line is not typed while messages wait, the reason is one of a
   closed list (no terminal of sbxw's, no session known, several sessions,
   working, a question or permission prompt open, ended, no bracketed
   paste, an old hook). The log says it once per change:
   `inbox: not starting a turn in the main session of 'api': it is working`.
   A request routed to that sandbox carries it as `waiting` in `/api/relay`
   ("Waiting for api's agent: it is working"), shown under the request in
   the web UI and the app, until the agent's hook acknowledges the notice.
3. **A session that is not running**: the messages wait for its next start.

Each message has an id (`m-<n>`), a kind (answer, request, team note, merge
result, plan, thread report, briefing, notice) and a source in sbxw's words,
and is framed as data from that source, never the user's instructions. A
hook answer holds at most 9500 characters of context; a longer message goes
as its head, and the hook writes it whole to
`/tmp/sbxw-inbox/<session id>/<m-id>.txt` (0600), which the context names.
Messages that do not fit wait for the next event.

A message leaves the inbox only when the hook that printed it says so: after
its stdout is written, the hook posts `/api/hook/inbox_ack {session_id,
ids}` (status hook v5). Only messages of the token's sandbox last offered to
that session are removed. An ack lost on the way costs a second offer after
30 s (or at once to another conversation of the same role), never the
message. The next hook event was not used as the confirmation: an idle
session may send none for hours, and an event proves the hook ran, not that
it printed. Typing stays only for what a person typed (the phone's
messages, the Team button's `/lead`).

## Team notes and the relay server's hello

A lead and its threads leave each other team notes (`team_note`,
`read_team_notes`, see [threads-and-lead.md](threads-and-lead.md)). A note
goes to the addressee's inbox (above), whatever its relay offers. A session
whose hook is older than v5 cannot print an inbox, and reads a note only if
its relay MCP server has `read_team_notes`.

So each relay server says hello: at start and every 2 minutes it posts
`/api/relay/hello` on the agent listener with `{thread, agent_proc, tools}`,
where `agent_proc` is `<pid>:<start>` of the Claude process it serves (found
as the status hook finds it) and `tools` the tool *names* it offers. The
sandbox is the token's, never the body's; the body is capped at 16 KB and 200
names. The daemon keeps, in memory only, whether each process offers
`read_team_notes`, and, from the status hook's events, which process each
session (`lead` or a thread) runs in. An addressee is a sure reader only when
its current process said hello with the tool within 6 minutes. Any other
(an old session never says hello, and after a daemon restart nobody has
until the next hello and hook event) gets the cautious line, which tells it
to ask the sender to resend by `SendMessage`, and the sender's answer says
to send it that way too. A hello is logged as counts, never its content; a
failed hello is silent.

Why this signal: the hook version says what is on disk, not what a running
session loaded; the daemon does not record when it wrote the relay into a
sandbox; a session's own relay server is the one thing that knows its tools.

## Events for the views that tell you

Each step of a request is a `relay-note` event on `/api/stream`:
`{step, id, kind, state, from, from_thread?, to?, created_ms, at_ms}`, where
`step` is `opened`, `routed`, `unrouted`, `answered`, `settled`, `reminder`,
`expired` or `owed`. It holds names and ids only, never the question or the
answer. The reminder fires once per request, 10 minutes after its last change
while it waits on you (pending, or an answer to review); the request then
carries `reminded_ms` in `/api/relay`.

## What a sandbox cannot do

- name its own recipient;
- list or read anyone else's requests;
- see an answer you haven't released;
- reply to a question it wasn't handed;
- claim to be another sandbox. Each sandbox presents the token sbxw installed
  (`~/.sbxw/token`), and the daemon derives the sender from it. A `from` field
  in the request is ignored.

Routing, approving and refusing exist only on the UI listener, which sandboxes
can't reach. Requests live in memory (`crates/core/src/relay.rs`): a settled
one is kept 30 minutes for a late pickup, an unanswered one 6 hours. A
request opened by a thread or lead of a plan is also noted on that team's
timeline (`docs/threads-and-lead.md`): who asked whom, the outcome, the
times, the image count and the texts (2000 characters at most), kept with the
plan; never an image.

The daemon never decodes images. It checks each one is a `data:` URL of PNG,
JPEG or WebP under the size cap, and the set is at most six and 16 MB.
