// sbxw Codex follower: tells the sbxw daemon what the Codex sessions of this
// sandbox are doing, so sbxw shows them as it shows a Claude Code session.
//
// Codex has no hook sbxw can rely on, but it writes each session to a file
// (`${CODEX_HOME:-~/.codex}/sessions/YYYY/MM/DD/rollout-*.jsonl`, JSON lines
// `{timestamp, ordinal, type, payload}`). This program follows those files
// and posts two kinds of request to the daemon, with the sandbox's token:
//
//   1. the session's state (`POST /api/agent/report`): found, a turn started,
//      a turn ended, the session ended;
//   2. its conversation (`POST /api/hook/history`), in the body the status
//      hook posts for a Claude Code transcript (assets/status-hook.js, between
//      BEGIN history and END history), so the daemon's log takes it unchanged.
//
// Read only: it opens rollout files under the sessions folder and nothing
// else of Codex's (never auth.json, never config.toml), writes nothing under
// ~/.codex, changes no setting, prints nothing. Its only file is its lock.
// What it reads is the person's and the agent's text: sent as data in a
// request body, never interpreted, never used in a path or a command.
//
// One process per sandbox, started by the daemon:
//
//   node ~/.sbxw/codex-follow.js
//
// It runs until it is killed, exits 0 whatever happens, and never waits on
// the daemon (short timeouts, a back-off to 30 s while it does not answer).
// Memory is bounded: per followed session, offsets and a few short fields
// (ids, the model, a title cut to 400 characters), never the conversation.
//
// Environment (all optional):
//   CODEX_HOME               Codex's own variable: the sessions folder is
//                            `$CODEX_HOME/sessions`, else `~/.codex/sessions`
//   SBXW_CODEX_FOLLOW_DEBUG  "1": counts only, never text, on stderr
//   SBXW_CODEX_FOLLOW_HOST   the daemon's host (tests; host.docker.internal)
//   SBXW_CODEX_FOLLOW_LOCK   the lock file (tests; /tmp/sbxw-codex-follow.pid)
//   SBXW_CODEX_FOLLOW_PROC   the process table's folder (tests; /proc)
//
// Shapes are those of one short session of Codex CLI 0.177.4 (see
// .sbxw-artifacts/reports/codex-checks-answers.md). Any line or item that is
// not one of them is skipped and counted, never guessed.
const http = require("http");
const fs = require("fs");
const os = require("os");
const path = require("path");

// The daemon's agent port: the daemon puts it in place of this placeholder
// when it installs the file, as it does for the status hook. A string, so
// the file also loads as it is (the tests); the placeholder appears once.
const PORT = "__PORT__";

// ---------------------------------------------------------------------------
// The two requests: routes and bodies, in one place.
// ---------------------------------------------------------------------------
const ROUTES = { report: "/api/agent/report", history: "/api/hook/history" };
const AGENT = "codex";

// 1. State. `ev` is `{event, at_ms, reply?}`; the rest is what the session's
// rollout said last (null: not known, which the daemon reads as "no news").
// `reply` only on a turn_end. Answers: 200; 400 and 413 (refused as it is:
// dropped); 401 (no token yet: tried again, backing off); 403 (this is not a
// Codex sandbox: the follower stops for good).
function reportBody(sess, ev) {
  const body = {
    agent: AGENT,
    session_id: sess.sid,
    event: ev.event,
    cwd: sess.cwd,
    model: sess.model,
    effort: sess.effort,
    title: sess.title,
    at_ms: ev.at_ms,
  };
  if (ev.event === "turn_end") body.reply = typeof ev.reply === "string" ? ev.reply : null;
  return body;
}

// 2. Conversation: the status hook's body (`syncHistory` there), without the
// fields a rollout has nothing for (`prior_session`, the titles: a Codex
// session's title goes by the report). Answers: 200 {next}; 409 {next}
// (start again from `next`; 0: from the tail, with `reset`).
function historyBody(sid, piece) {
  return { session_id: sid, from: piece.from, to: piece.to, reset: !!piece.reset, items: piece.items };
}

// ---------------------------------------------------------------------------
// Bounds. The first block is the status hook's, value for value.
// ---------------------------------------------------------------------------
const READ_MAX = 256 * 1024; // new rollout bytes read per history post
const BACKFILL_MAX = 2 * 1024 * 1024; // a first read starts this far from the end
const SCAN_MAX = 8 * 1024 * 1024; // an oversized line is skipped up to this
const POST_ITEMS = 380; // under the daemon's 400
const POST_BYTES = 400 * 1024; // under the daemon's 512 KB
const TEXT_MAX = 16 * 1024;
const HEAD_MAX = 2000;
const COMMAND_MAX = 1000;
const TITLE_MAX = 400; // the daemon cuts a title to 120 characters; this is only a bound
const SYNC_ROUNDS = 12; // history posts per session and scan

// This program's own.
const TOOL_NAME = "Bash"; // a CommandExecution's name: the daemon's summary then reads "$ <command>"
const SCAN_MS = 1000; // one scan of the followed rollouts
const DISCOVER_EVERY = 5; // the sessions folder is walked every this many scans
const STATE_READ = 1024 * 1024; // one read of the state pass
const STATE_SCAN_BYTES = 4 * 1024 * 1024; // state bytes read per session and scan
const FOLLOW_MAX = 64; // rollouts followed at once
const QUEUE_MAX = 8; // state events waiting for the daemon, per session
const PROBE_MS = 15000; // a caught-up session still posts an empty piece this often
const POST_TIMEOUT_MS = 1500;
const BACKOFF_MAX_MS = 30000;
const START_MARGIN_MS = 60000; // the follow rule's fallback, see `followSince`
const LOCK_PATH = "/tmp/sbxw-codex-follow.pid";

// ---------------------------------------------------------------------------
// A rollout line as history items.
// ---------------------------------------------------------------------------

// Copied from assets/status-hook.js (`clipText`).
function clipText(s, n) {
  s = typeof s === "string" ? s : "";
  return s.length > n ? s.slice(0, n) : s;
}

// Copied from assets/status-hook.js (`validSession`).
function validSession(sid) {
  return typeof sid === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(sid);
}

// A time as milliseconds since the epoch, or 0: an ISO string, or a number
// (seconds when it is too small to be milliseconds: `started_at` is "a
// number" in the checks, its unit was not read).
function toMs(v) {
  if (typeof v === "number" && Number.isFinite(v) && v > 0) return Math.round(v < 1e11 ? v * 1000 : v);
  if (typeof v === "string") return Date.parse(v) || 0;
  return 0;
}

// The texts of a message item's content: `{type: "text" | "Text", text}`
// parts. Any other part is left out.
function textParts(content) {
  const out = [];
  for (const b of Array.isArray(content) ? content : []) {
    if (b && typeof b === "object" && typeof b.type === "string" && b.type.toLowerCase() === "text" && typeof b.text === "string") out.push(b.text);
  }
  return out;
}

// A command's argv as one line. `["bash", "-lc", "<script>"]` (a shell given
// one script) shows the script; anything else its words, space-joined.
function commandLine(command) {
  if (typeof command === "string") return command;
  const argv = (Array.isArray(command) ? command : []).filter((a) => typeof a === "string");
  if (argv.length === 3 && /^(?:.*\/)?(?:ba|z|da)?sh$/.test(argv[0]) && /^-l?c$/.test(argv[1])) return argv[2];
  return argv.join(" ");
}

const KNOWN_ITEMS = new Set(["UserMessage", "AgentMessage", "CommandExecution"]);

// The `item` of an `item_completed` line, or null for any other line.
function completedItem(o) {
  if (!o || typeof o !== "object" || o.type !== "event_msg") return null;
  const p = o.payload;
  if (!p || typeof p !== "object" || p.type !== "item_completed") return null;
  return p.item && typeof p.item === "object" ? p.item : null;
}

// One rollout line as the items the status hook posts for the equivalent
// transcript entry (`entryItems` there): a UserMessage is the person's
// prompt, an AgentMessage an assistant text, a CommandExecution a tool call
// and its result. Any other line or item: none.
function rolloutItems(o) {
  const out = [];
  const item = completedItem(o);
  if (!item) return out;
  const p = o.payload;
  const at = toMs(o.timestamp) || toMs(p.completed_at_ms);
  if (item.type === "UserMessage") {
    for (const t of textParts(item.content)) out.push({ t: "user", text: clipText(t, TEXT_MAX), meta: false, at });
  } else if (item.type === "AgentMessage") {
    for (const t of textParts(item.content)) out.push({ t: "assistant", text: clipText(t, TEXT_MAX), at });
  } else if (item.type === "CommandExecution") {
    const id = clipText(item.id, 80);
    const text = typeof item.aggregated_output === "string" ? item.aggregated_output : "";
    out.push({ t: "tool_use", id, name: TOOL_NAME, input: { command: clipText(commandLine(item.command), COMMAND_MAX) }, at: toMs(p.started_at_ms) || at });
    out.push({ t: "tool_result", id, is_error: typeof item.exit_code === "number" && item.exit_code !== 0, size: text.length, head: clipText(text, HEAD_MAX), at: toMs(p.completed_at_ms) || at });
  }
  return out;
}

// What a line too long to read whole says about itself, from its head: a
// command whose output is huge is a call and a result with no head. (The
// status hook's `oversizedItems`, for a rollout.)
function oversizedItems(head) {
  if (!/"item_completed"/.test(head) || !/"CommandExecution"/.test(head)) return [];
  return [
    { t: "tool_use", id: "", name: TOOL_NAME, input: {}, at: 0 },
    { t: "tool_result", id: "", is_error: false, size: 0, head: "", oversized: true },
  ];
}

// A rollout opened for reading, never through a link: `{fd, stat}`. Throws
// when it is not a plain file.
function openRollout(p) {
  const fd = fs.openSync(p, fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW || 0));
  let stat;
  try {
    stat = fs.fstatSync(fd);
    if (!stat.isFile()) throw new Error("not a file");
  } catch (e) {
    try {
      fs.closeSync(fd);
    } catch (_) {}
    throw e;
  }
  return { fd, stat };
}

// The next piece of the rollout to post: `{from, to, reset, items}`, or null
// when there is nothing to read. `st` is this session's offset state as the
// daemon last answered; `limits` overrides the constants (tests).
// Copied from assets/status-hook.js (`readTail`), offsets, `reset`, `align`
// and the oversized line as there; without the titles and the prior session,
// which a rollout does not have.
function readTail(tp, st, limits) {
  const L = Object.assign({ read: READ_MAX, backfill: BACKFILL_MAX, scan: SCAN_MAX, items: POST_ITEMS, bytes: POST_BYTES }, limits || {});
  let fd;
  try {
    const opened = openRollout(tp);
    fd = opened.fd;
    const stat = opened.stat;
    let reset = !!st.reset;
    let align = !!st.align;
    let off = typeof st.off === "number" && st.off >= 0 ? st.off : null;
    // Replaced or truncated: start again from its tail.
    if (off !== null && ((st.ino && st.ino !== stat.ino) || stat.size < off)) {
      off = null;
      reset = true;
    }
    if (off === null) {
      off = Math.max(0, stat.size - L.backfill);
      align = off > 0;
      if (off > 0) reset = true;
    }
    const from = off;
    if (off >= stat.size) return { from, to: off, reset, items: [], ino: stat.ino, size: stat.size };
    const len = Math.min(stat.size - off, L.read);
    const buf = Buffer.alloc(len);
    const n = fs.readSync(fd, buf, 0, len, off);
    let start = 0;
    if (align) {
      const nl = buf.indexOf(10);
      if (nl < 0 || nl >= n) {
        // Still inside the line we landed in: skip what was read.
        return { from, to: off + n, reset, items: [], ino: stat.ino, align: true, size: stat.size };
      }
      start = nl + 1;
    }
    const last = buf.lastIndexOf(10, n - 1);
    if (last < start) {
      if (n < L.read) return null; // a line still being written
      // One line longer than a read: report it from its head, skip it.
      const items = oversizedItems(buf.slice(start, n).toString("utf8"));
      let pos = off + n;
      const chunk = Buffer.alloc(64 * 1024);
      while (pos - off < L.scan) {
        const m = fs.readSync(fd, chunk, 0, chunk.length, pos);
        if (m <= 0) return null; // not finished being written
        const nl = chunk.indexOf(10);
        if (nl >= 0 && nl < m) return { from, to: pos + nl + 1, reset, items, ino: stat.ino, size: stat.size };
        pos += m;
      }
      return { from, to: pos, reset, items, ino: stat.ino, align: true, size: Math.max(stat.size, pos + 1) };
    }
    const items = [];
    let to = off + start;
    let bytes = 0;
    let p = start;
    while (p <= last) {
      const nl = buf.indexOf(10, p);
      const line = buf.slice(p, nl).toString("utf8");
      p = nl + 1;
      let entry = null;
      try {
        entry = JSON.parse(line);
      } catch (_) {}
      const got = entry ? rolloutItems(entry) : [];
      const size = got.reduce((a, it) => a + JSON.stringify(it).length, 0);
      if (items.length > 0 && (items.length + got.length > L.items || bytes + size > L.bytes)) break; // the rest next time
      items.push(...got.slice(0, L.items));
      bytes += size;
      to = off + p;
    }
    return { from, to, reset, items, ino: stat.ino, size: stat.size };
  } catch (_) {
    return null;
  } finally {
    if (fd !== undefined) {
      try {
        fs.closeSync(fd);
      } catch (_) {}
    }
  }
}

// What to keep after the daemon answered a post: its `next`. A daemon that
// lost everything (`409 {next: 0}`) is sent the tail again, with `reset`.
// Copied from assets/status-hook.js (`stateAfter`), without the titles.
function stateAfter(status, body, piece) {
  const next = body && typeof body.next === "number" ? body.next : null;
  if (status === 200 && next !== null) return { off: next, ino: piece.ino, align: piece.align ? true : undefined };
  if (status === 409 && next === 0) return { reset: true };
  if (status === 409 && next !== null) return { off: next, ino: piece.ino };
  return null; // unchanged: tried again later
}

// ---------------------------------------------------------------------------
// A rollout line as session state.
// ---------------------------------------------------------------------------

function newSession(p, stat) {
  return {
    path: p,
    ino: stat.ino,
    size: stat.size,
    mtimeMs: stat.mtimeMs,
    // From the rollout.
    sid: null,
    cwd: null,
    model: null,
    effort: null,
    title: null,
    turn: null, // {id, at} while a turn runs
    // The state pass: how far the file was read.
    stateOff: 0,
    stateAlign: false,
    lines: 0,
    // What the daemon was told.
    announced: false,
    ended: false,
    endedMtime: 0,
    dirty: false, // the model, title, effort or cwd changed since the last event
    queue: [],
    // The history's offsets (the status hook's state file, in memory).
    hist: {},
    probeAt: 0,
  };
}

function forgetState(sess) {
  sess.sid = sess.cwd = sess.model = sess.effort = sess.title = sess.turn = null;
  sess.stateOff = 0;
  sess.stateAlign = false;
  sess.lines = 0;
}

const IGNORED_LINES = new Set(["response_item", "world_state", "token_usage_record"]);

// One line folded into the session's state; returns the turn events it is
// (`{event, at_ms, reply?}`). `counts` takes what was skipped.
function applyLine(sess, o, counts, now) {
  const events = [];
  if (!o || typeof o !== "object" || !o.payload || typeof o.payload !== "object") {
    counts.unknown_lines += 1;
    return events;
  }
  const p = o.payload;
  const set = (k, v) => {
    if (sess[k] !== v) {
      sess[k] = v;
      sess.dirty = true;
    }
  };
  const str = (v) => (typeof v === "string" && v !== "" ? v : null);
  if (o.type === "session_meta") {
    if (!sess.sid) {
      const sid = validSession(p.session_id) ? p.session_id : validSession(p.id) ? p.id : null;
      if (sid) sess.sid = sid;
      else counts.bad_session_ids += 1;
    }
    if (str(p.cwd)) set("cwd", clipText(p.cwd, 1000));
  } else if (o.type === "turn_context") {
    if (str(p.model)) set("model", clipText(p.model, 120));
    if (str(p.cwd)) set("cwd", clipText(p.cwd, 1000));
  } else if (o.type === "event_msg") {
    if (p.type === "thread_settings_applied") {
      const ts = p.thread_settings && typeof p.thread_settings === "object" ? p.thread_settings : {};
      const cm = ts.collaboration_mode && typeof ts.collaboration_mode === "object" ? ts.collaboration_mode : {};
      const s = cm.settings && typeof cm.settings === "object" ? cm.settings : {};
      const effort = str(s.reasoning_effort);
      set("effort", effort ? clipText(effort, 40) : null);
      if (!sess.model && str(ts.model)) set("model", clipText(ts.model, 120));
    } else if (p.type === "task_started") {
      const at = toMs(p.started_at) || toMs(o.timestamp) || now;
      sess.turn = { id: clipText(p.turn_id, 80), at };
      events.push({ event: "turn_start", at_ms: at });
    } else if (p.type === "task_complete") {
      sess.turn = null;
      events.push({
        event: "turn_end",
        at_ms: toMs(p.completed_at) || toMs(o.timestamp) || now,
        reply: typeof p.last_agent_message === "string" ? clipText(p.last_agent_message, TEXT_MAX) : null,
      });
    } else if (p.type === "item_completed") {
      const item = p.item && typeof p.item === "object" ? p.item : {};
      if (!KNOWN_ITEMS.has(item.type)) counts.unknown_items += 1;
      else if (item.type === "UserMessage" && sess.title === null) {
        const first = textParts(item.content).find((t) => t.trim() !== "");
        if (first !== undefined) set("title", clipText(first.trim(), TITLE_MAX));
      }
    } else if (p.type !== "token_count") {
      counts.unknown_events += 1;
    }
  } else if (!IGNORED_LINES.has(o.type)) {
    counts.unknown_lines += 1;
  }
  return events;
}

// Read what the rollout gained since the last scan, complete lines only, and
// fold it into `sess`. Returns `{events, caught}`: `caught` when the file's
// last complete line was reached; null when the file cannot be read.
function readState(sess, counts, now, limits) {
  const L = Object.assign({ stateRead: STATE_READ, stateScan: STATE_SCAN_BYTES, scan: SCAN_MAX }, limits || {});
  const events = [];
  let fd;
  try {
    const opened = openRollout(sess.path);
    fd = opened.fd;
    const stat = opened.stat;
    // Replaced or truncated: read again from the start.
    if ((sess.ino && sess.ino !== stat.ino) || stat.size < sess.stateOff) forgetState(sess);
    sess.ino = stat.ino;
    let budget = L.stateScan;
    while (budget > 0) {
      const off = sess.stateOff;
      if (off >= stat.size) return { events, caught: true };
      const len = Math.min(stat.size - off, L.stateRead);
      const buf = Buffer.alloc(len);
      const n = fs.readSync(fd, buf, 0, len, off);
      if (n <= 0) return { events, caught: true };
      budget -= n;
      let start = 0;
      if (sess.stateAlign) {
        // Inside a line too long to read: up to its end.
        const nl = buf.indexOf(10);
        if (nl < 0 || nl >= n) {
          sess.stateOff = off + n;
          continue;
        }
        start = nl + 1;
        sess.stateAlign = false;
      }
      const last = buf.lastIndexOf(10, n - 1);
      if (last < start) {
        if (n < L.stateRead) {
          sess.stateOff = off + start;
          return { events, caught: true }; // a line still being written
        }
        // One line longer than a read: skipped, counted.
        counts.oversized_lines += 1;
        sess.stateOff = off + n;
        sess.stateAlign = true;
        continue;
      }
      let p = start;
      while (p <= last) {
        const nl = buf.indexOf(10, p);
        const line = buf.slice(p, nl).toString("utf8");
        p = nl + 1;
        if (line.trim() === "") continue;
        let entry = null;
        try {
          entry = JSON.parse(line);
        } catch (_) {
          counts.bad_lines += 1;
          continue;
        }
        sess.lines += 1;
        events.push(...applyLine(sess, entry, counts, now));
      }
      sess.stateOff = off + last + 1;
    }
    return { events, caught: false };
  } catch (_) {
    return null;
  } finally {
    if (fd !== undefined) {
      try {
        fs.closeSync(fd);
      } catch (_) {}
    }
  }
}

// ---------------------------------------------------------------------------
// The sessions folder and the process table.
// ---------------------------------------------------------------------------

// Codex's sessions folder. Only the environment and the home directory name
// it; nothing read from a rollout ever does.
function sessionsDir(env, home) {
  const base = typeof env.CODEX_HOME === "string" && env.CODEX_HOME !== "" ? env.CODEX_HOME : path.join(home, ".codex");
  return path.join(base, "sessions");
}

// Every rollout under `dir`: `YYYY/MM/DD/rollout-*.jsonl`, real folders and
// plain files only (a link is never followed, so nothing outside the folder
// is ever opened). `[{path, ino, size, mtimeMs}]`.
function findRollouts(dir) {
  const out = [];
  const sub = (d, re) => {
    try {
      return fs.readdirSync(d, { withFileTypes: true }).filter((e) => e.isDirectory() && re.test(e.name)).map((e) => path.join(d, e.name));
    } catch (_) {
      return [];
    }
  };
  for (const y of sub(dir, /^[0-9]{4}$/)) {
    for (const m of sub(y, /^[0-9]{2}$/)) {
      for (const d of sub(m, /^[0-9]{2}$/)) {
        let names;
        try {
          names = fs.readdirSync(d, { withFileTypes: true });
        } catch (_) {
          continue;
        }
        for (const e of names) {
          if (!e.isFile() || !/^rollout-[A-Za-z0-9._-]{1,200}\.jsonl$/.test(e.name)) continue;
          const p = path.join(d, e.name);
          try {
            const st = fs.lstatSync(p);
            if (st.isFile()) out.push({ path: p, ino: st.ino, size: st.size, mtimeMs: st.mtimeMs });
          } catch (_) {}
        }
      }
    }
  }
  return out;
}

// The processes of the sandbox: `[{pid, ppid, argv}]`, or null when the
// table cannot be listed (then no session is ever said to have ended).
function readProcs(root) {
  root = root || "/proc";
  try {
    const out = [];
    for (const d of fs.readdirSync(root)) {
      if (!/^[0-9]+$/.test(d)) continue;
      try {
        const argv = fs.readFileSync(root + "/" + d + "/cmdline", "utf8").split("\0").filter((a) => a !== "");
        if (argv.length === 0) continue;
        // As the status hook reads it: the name sits between the first "("
        // and the last ")", the state and the parent's pid follow.
        const stat = fs.readFileSync(root + "/" + d + "/stat", "utf8");
        const close = stat.lastIndexOf(")");
        const ppid = close < 0 ? 0 : parseInt(stat.slice(close + 1).trim().split(/\s+/)[1], 10);
        out.push({ pid: parseInt(d, 10), ppid: Number.isFinite(ppid) ? ppid : 0, argv });
      } catch (_) {}
    }
    return out;
  } catch (_) {
    return null;
  }
}

// Options of `codex` that take a value (codex --help, 0.177.4), so the value
// is not read as the subcommand.
const VALUE_FLAGS = new Set(["-m", "--model", "-c", "--config", "-p", "--profile", "-C", "--cd", "--enable", "--disable", "-i", "--image", "-s", "--sandbox", "-a", "--ask-for-approval", "--listen", "--remote", "--remote-auth-token-env"]);
// Subcommands that are not a conversation in a terminal.
const NOT_INTERACTIVE = new Set(["exec", "e", "mcp", "mcp-server", "app-server", "remote-control", "queue", "agents", "login", "logout", "completion", "apply", "features", "cloud", "debug", "help"]);

// A build of the CLI named after its target: `codex-<arch>-<vendor>-<os>`,
// with or without an ABI (`codex-aarch64-unknown-linux-musl`,
// `codex-x86_64-apple-darwin`). Any other `codex-<words>` is a helper
// (`codex-code-mode-host`, seen beside a running Codex 0.177.4), not a session.
const TARGET_BUILD = /^codex-(?:aarch64|arm64|armv7|x86_64|i686)-[a-z0-9]+-[a-z0-9]+(?:-[a-z0-9]+)?$/;

// Whether `argv` is Codex's CLI, and where its own arguments start: the
// binary by name (`codex`, or a build named after its target), or node
// running the `codex` launcher. -1 when it is not.
function codexArgsAt(argv) {
  const base = (s) => path.basename(typeof s === "string" ? s : "");
  const a0 = base(argv[0]);
  if (a0 === "codex" || TARGET_BUILD.test(a0)) return 1;
  if ((a0 === "node" || a0 === "nodejs") && (base(argv[1]) === "codex" || base(argv[1]) === "codex.js")) return 2;
  return -1;
}

// How many interactive Codex sessions run, from the process table: Codex
// programs whose first word after the options is not a subcommand of
// NOT_INTERACTIVE (`codex`, `codex resume`, `codex "a prompt"` count;
// `codex exec ...` does not), a launcher and the binary it started counted
// once (a Codex process whose parent is one is not counted).
function countCodex(procs) {
  const codex = new Map();
  for (const p of procs || []) {
    const at = codexArgsAt(p.argv || []);
    if (at < 0) continue;
    let word = null;
    for (let i = at; i < p.argv.length; i++) {
      const a = p.argv[i];
      if (a === "--") break;
      if (a.startsWith("-")) {
        if (VALUE_FLAGS.has(a)) i += 1;
        continue;
      }
      word = a;
      break;
    }
    codex.set(p.pid, { ppid: p.ppid, interactive: !(word !== null && NOT_INTERACTIVE.has(word)) });
  }
  let n = 0;
  for (const p of codex.values()) if (p.interactive && !codex.has(p.ppid)) n += 1;
  return n;
}

// The live sessions: the `n` most recently written of `sessions`
// (`[{path, mtimeMs}]`), as a set of paths.
function liveSet(sessions, n) {
  const sorted = sessions.slice().sort((a, b) => b.mtimeMs - a.mtimeMs || (a.path < b.path ? -1 : 1));
  return new Set(sorted.slice(0, Math.max(0, n)).map((s) => s.path));
}

// When the sandbox booted, in ms since the epoch, from the table's `uptime`;
// null when it cannot be read.
function bootMs(root, now) {
  try {
    const up = parseFloat(fs.readFileSync((root || "/proc") + "/uptime", "utf8").split(/\s+/)[0]);
    return Number.isFinite(up) && up >= 0 ? now - Math.round(up * 1000) : null;
  } catch (_) {
    return null;
  }
}

// The follow rule: a rollout is followed when it was written after the
// sandbox booted (a Codex process alive now started after the boot, so its
// rollout was written after it; older sessions are never replayed). When the
// boot time cannot be read: after this program's start, less a minute.
function followSince(root, now) {
  const boot = bootMs(root, now);
  return boot !== null ? boot : now - START_MARGIN_MS;
}

// ---------------------------------------------------------------------------
// The follower.
// ---------------------------------------------------------------------------

function newCounts() {
  return {
    scans: 0, followed: 0, live: 0, procs: 0,
    reports: 0, reports_failed: 0, reports_refused: 0, reports_dropped: 0,
    history_posts: 0, history_items: 0, history_409: 0,
    unknown_lines: 0, unknown_events: 0, unknown_items: 0, bad_lines: 0, oversized_lines: 0, bad_session_ids: 0,
  };
}

// `opts`: `dir` (the sessions folder), `post(route, body)` (a promise of
// `{status, json}`; status 0: no answer), and for tests `procs()` (the
// process table or null), `now()`, `since` (the follow rule's time),
// `limits`.
function createFollower(opts) {
  const now = opts.now || Date.now;
  const procs = opts.procs || (() => readProcs(opts.procRoot));
  const limits = opts.limits || {};
  const since = typeof opts.since === "number" ? opts.since : followSince(opts.procRoot, now());
  const sessions = new Map(); // path -> session
  const counts = newCounts();
  let scanNo = 0;
  let downUntil = 0;
  let backoff = 0;
  let stopped = false; // the daemon said this is not a Codex sandbox

  // One request. `{status: -1}` while backing off: nothing was sent.
  async function call(route, body) {
    if (stopped || now() < downUntil) return { status: -1, json: null };
    let res;
    try {
      res = await opts.post(route, body);
    } catch (_) {
      res = null;
    }
    const status = res && typeof res.status === "number" ? res.status : 0;
    // 403: the sandbox is not a Codex sandbox. Never asked again.
    if (status === 403) {
      stopped = true;
      return { status: -1, json: null };
    }
    // No answer, a server error, no token yet, or an older daemon without
    // the route: wait, longer each time.
    if (status === 0 || status >= 500 || status === 401 || status === 404) {
      backoff = Math.min(BACKOFF_MAX_MS, Math.max(1000, backoff * 2));
      downUntil = now() + backoff;
    } else {
      backoff = 0;
    }
    return { status, json: res ? res.json : null };
  }

  function enqueue(sess, ev) {
    sess.queue.push(ev);
    sess.dirty = false;
    if (sess.queue.length > QUEUE_MAX) {
      sess.queue.shift();
      counts.reports_dropped += 1;
    }
  }

  // What the session is now, as an event, for a daemon that does not know
  // it: the turn that runs, else `alive`.
  function standing(sess) {
    return sess.turn ? { event: "turn_start", at_ms: sess.turn.at } : { event: "alive", at_ms: now() };
  }

  async function flush(sess) {
    while (sess.queue.length > 0) {
      const ev = sess.queue[0];
      const res = await call(ROUTES.report, reportBody(sess, ev));
      if (res.status === -1) return;
      if (res.status >= 200 && res.status < 300) {
        counts.reports += 1;
        sess.queue.shift();
      } else if (res.status >= 400 && res.status < 500 && ![401, 404].includes(res.status)) {
        // Refused as it is: sending it again would change nothing.
        counts.reports_refused += 1;
        sess.queue.shift();
      } else {
        // Not delivered: it goes again, without the reply (no text is kept
        // waiting; the conversation carries the same words).
        counts.reports_failed += 1;
        if (ev.reply !== undefined) ev.reply = null;
        return;
      }
    }
  }

  // Post what the rollout has that the daemon lacks, piece after piece (the
  // status hook's `syncHistory`, awaited). A caught-up session posts an empty
  // piece every PROBE_MS, which is how a restarted daemon gets to say
  // `409 {next: 0}` and be sent the tail again.
  async function syncHistory(sess) {
    let posts = 0;
    while (posts < (limits.rounds || SYNC_ROUNDS)) {
      const piece = readTail(sess.path, sess.hist, limits);
      if (!piece) return;
      if (!(piece.to > piece.from || piece.reset) && (posts > 0 || now() < sess.probeAt)) return;
      posts += 1;
      const res = await call(ROUTES.history, historyBody(sess.sid, piece));
      if (res.status === -1) return;
      counts.history_posts += 1;
      sess.probeAt = now() + PROBE_MS;
      const next = stateAfter(res.status, res.json, piece);
      if (!next) return;
      if (res.status === 409) {
        counts.history_409 += 1;
        // The daemon restarted: it lost the session's state as well.
        if (next.reset && !sess.ended) enqueue(sess, standing(sess));
      }
      sess.hist = next;
      if (res.status === 200) {
        counts.history_items += piece.items.length;
        if (!(piece.to < piece.size)) return; // caught up
      }
    }
  }

  function discover() {
    const found = findRollouts(opts.dir).filter((f) => f.mtimeMs >= since || sessions.has(f.path));
    found.sort((a, b) => b.mtimeMs - a.mtimeMs);
    const keep = new Set(found.slice(0, FOLLOW_MAX).map((f) => f.path));
    for (const f of found) {
      if (!sessions.has(f.path) && keep.has(f.path)) sessions.set(f.path, newSession(f.path, f));
    }
    // Room is made by the ended sessions that fell out of the newest.
    for (const [p, s] of sessions) if (s.ended && s.queue.length === 0 && !keep.has(p)) sessions.delete(p);
  }

  async function scan() {
    if (stopped) return counts;
    if (scanNo % DISCOVER_EVERY === 0) discover();
    scanNo += 1;
    counts.scans += 1;
    // Where each followed rollout stands; one that is gone has ended.
    for (const [p, s] of sessions) {
      try {
        const st = fs.lstatSync(p);
        if (!st.isFile()) throw new Error("not a file");
        s.size = st.size;
        s.mtimeMs = st.mtimeMs;
      } catch (_) {
        if (s.announced && !s.ended) {
          enqueue(s, { event: "ended", at_ms: now() });
          await flush(s);
        }
        sessions.delete(p);
      }
    }
    const table = procs();
    const n = table === null ? null : countCodex(table);
    const all = [...sessions.values()];
    const live = n === null ? new Set(all.map((s) => s.path)) : liveSet(all, n);
    counts.procs = n === null ? -1 : n;
    counts.followed = all.length;
    counts.live = live.size;

    for (const sess of all.sort((a, b) => b.mtimeMs - a.mtimeMs)) {
      const isLive = live.has(sess.path);
      if (sess.ended) {
        // Written again while a Codex runs (a resumed session): back.
        if (isLive && sess.mtimeMs > sess.endedMtime) {
          sess.ended = false;
          sess.announced = false;
        } else {
          await flush(sess);
          continue;
        }
      }
      const read = readState(sess, counts, now(), limits);
      if (!read) continue;
      if (!sess.sid) {
        // No session id yet (an empty file, a first line still being
        // written, or not a rollout as we know one): nothing is said.
        if (!isLive && read.caught) {
          sess.ended = true;
          sess.endedMtime = sess.mtimeMs;
        }
        continue;
      }
      if (!sess.announced) {
        if (!isLive) {
          // Found with no Codex running it: one `ended`, no conversation.
          enqueue(sess, { event: "ended", at_ms: now() });
          sess.ended = true;
          sess.endedMtime = sess.mtimeMs;
          await flush(sess);
          continue;
        }
        if (!read.caught) continue; // a long rollout, still being read
        // Found: what it is now. What it did before is not replayed.
        enqueue(sess, standing(sess));
        sess.announced = true;
      } else {
        for (const ev of read.events) enqueue(sess, ev);
        // The model, the title, the effort or the folder changed with no
        // turn event to carry it: an `alive`, which changes no state of a
        // session the daemon knows and carries the fields.
        if (sess.dirty && sess.queue.length === 0 && isLive) enqueue(sess, { event: "alive", at_ms: now() });
      }
      await flush(sess);
      await syncHistory(sess);
      if (!isLive) {
        // No Codex runs it any more. A turn left open stays open: no
        // `turn_end` is made up.
        enqueue(sess, { event: "ended", at_ms: now() });
        sess.ended = true;
        sess.endedMtime = sess.mtimeMs;
      }
      await flush(sess);
    }
    return counts;
  }

  return { scan, counts, sessions, since, stopped: () => stopped };
}

// ---------------------------------------------------------------------------
// Running it: the daemon, the lock, the loop.
// ---------------------------------------------------------------------------

// Copied from assets/status-hook.js (`agentToken`): the sandbox's agent
// token, read per call so a refreshed one is picked up.
function agentToken() {
  try {
    return fs.readFileSync(path.join(os.homedir(), ".sbxw", "token"), "utf8").trim();
  } catch (_) {
    return "";
  }
}

function daemonPort() {
  const p = parseInt(PORT, 10);
  return Number.isFinite(p) && p > 0 && p < 65536 ? p : 0;
}

// POST `body` to the daemon: a promise of `{status, json}`, status 0 on any
// failure. Never rejects. (The status hook's `send`, as a promise.)
function send(host, port, route, body) {
  return new Promise((resolve) => {
    let called = false;
    const once = (status, text) => {
      if (called) return;
      called = true;
      let json = null;
      try {
        json = JSON.parse(text);
      } catch (_) {}
      resolve({ status, json });
    };
    try {
      const payload = Buffer.from(JSON.stringify(body));
      const req = http.request(
        {
          host,
          port,
          path: route,
          method: "POST",
          headers: { "content-type": "application/json", "content-length": payload.length, authorization: "Bearer " + agentToken() },
          timeout: POST_TIMEOUT_MS,
        },
        (res) => {
          let text = "";
          res.setEncoding("utf8");
          res.on("data", (c) => {
            if (text.length < 65536) text += c;
          });
          res.on("end", () => once(res.statusCode || 0, text));
          res.on("error", () => once(0, ""));
        },
      );
      req.on("error", () => once(0, ""));
      req.on("timeout", () => {
        req.destroy();
        once(0, "");
      });
      req.write(payload);
      req.end();
    } catch (_) {
      once(0, "");
    }
  });
}

// Whether `pid` is a running copy of this program, from its command line.
function followerRuns(pid, procRoot) {
  try {
    return fs.readFileSync((procRoot || "/proc") + "/" + pid + "/cmdline", "utf8").split("\0").some((a) => /codex-follow/.test(path.basename(a)));
  } catch (_) {
    return false;
  }
}

// Take the lock: a pid file, created exclusively. False when another copy
// holds it (its pid is a running follower); a stale file is replaced.
function takeLock(lockPath, procRoot, pid) {
  for (let tries = 0; tries < 2; tries++) {
    try {
      const fd = fs.openSync(lockPath, "wx", 0o600);
      fs.writeSync(fd, String(pid));
      fs.closeSync(fd);
      return true;
    } catch (e) {
      if (!e || e.code !== "EEXIST") return false;
    }
    let held = NaN;
    try {
      held = parseInt(fs.readFileSync(lockPath, "utf8").trim(), 10);
    } catch (_) {}
    if (Number.isFinite(held) && held !== pid && followerRuns(held, procRoot)) return false;
    try {
      fs.unlinkSync(lockPath);
    } catch (_) {
      return false;
    }
  }
  return false;
}

function releaseLock(lockPath, pid) {
  try {
    if (parseInt(fs.readFileSync(lockPath, "utf8").trim(), 10) === pid) fs.unlinkSync(lockPath);
  } catch (_) {}
}

function main() {
  const env = process.env;
  const quit = () => process.exit(0);
  process.on("uncaughtException", quit);
  process.on("unhandledRejection", quit);
  const lockPath = env.SBXW_CODEX_FOLLOW_LOCK || LOCK_PATH;
  const procRoot = env.SBXW_CODEX_FOLLOW_PROC || "/proc";
  const port = daemonPort();
  if (!port) return quit(); // nowhere to report to
  if (!takeLock(lockPath, procRoot, process.pid)) return quit(); // another copy runs
  process.on("exit", () => releaseLock(lockPath, process.pid));
  for (const sig of ["SIGTERM", "SIGINT", "SIGHUP"]) process.on(sig, quit);

  const host = env.SBXW_CODEX_FOLLOW_HOST || "host.docker.internal";
  const follower = createFollower({
    dir: sessionsDir(env, os.homedir()),
    procRoot,
    post: (route, body) => send(host, port, route, body),
  });
  const debug = env.SBXW_CODEX_FOLLOW_DEBUG === "1";
  let said = "";
  const loop = () => {
    follower
      .scan()
      .then((counts) => {
        if (!debug) return;
        // Counts only, and only when one changed.
        const c = Object.assign({}, counts);
        delete c.scans;
        const line = Object.keys(c).map((k) => k + "=" + c[k]).join(" ");
        if (line !== said) {
          said = line;
          process.stderr.write("codex-follow " + line + "\n");
        }
      })
      .catch(() => {})
      .then(() => (follower.stopped() ? quit() : setTimeout(loop, SCAN_MS)));
  };
  loop();
}

if (require.main === module) main();
else {
  module.exports = {
    ROUTES, reportBody, historyBody, rolloutItems, oversizedItems, commandLine, toMs, readTail, stateAfter,
    newSession, applyLine, readState, sessionsDir, findRollouts, readProcs, countCodex, liveSet, bootMs, followSince,
    createFollower, newCounts, takeLock, releaseLock, daemonPort,
    limits: { READ_MAX, BACKFILL_MAX, SCAN_MAX, POST_ITEMS, POST_BYTES, TEXT_MAX, HEAD_MAX, COMMAND_MAX, TITLE_MAX, FOLLOW_MAX, QUEUE_MAX, PROBE_MS },
  };
}
