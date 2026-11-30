// sbxw relay — the one way an agent in a sandbox can ask for something it
// cannot get to from where it is, with a human deciding every hop.
//
// Two things are asked for. Information held in *another sandbox's* workspace,
// which a person routes to an agent there and releases the answer of; and a
// *screenshot* of what is on that person's own screen, which nobody but them
// can supply.
//
// Nothing here talks to another sandbox. It talks to the sbxw daemon on the
// host, which shows the request in the browser UI and waits for a person to
// route it, then to release the answer. A sandbox therefore cannot pick its
// correspondent, cannot see who answered unless the human sends it, and cannot
// receive a word — or a pixel — that was not approved. The network policy alone
// would not buy that, since it only decides *whether* a host is reachable, not
// what may cross.
//
// Five verbs, all through `http://host.docker.internal:__PORT__`:
//
//   node relay.js ask "question…" [--timeout 90]
//   node relay.js shot "what you need to see…" [--timeout 90]   (one or more images back)
//   node relay.js wait <id> [--timeout 90] [--part N]
//   node relay.js show <id>        (read a question a human routed to you)
//   node relay.js reply <id> "answer…" | --stdin
//
// `ask`, `shot` and `wait` return as soon as the request settles, and otherwise
// after `--timeout` seconds with the request still open — a bounded call rather
// than an agent's tool blocking for as long as a human takes to look. The id it
// prints is how the same request is picked up again later with `wait`.
//
// Opening and waiting are two calls (`/api/relay/open`, then `/api/relay/wait`):
// the id is known before the long wait, so a wait that fails still names the
// request, and the open carries a key made for this one call, so a retried
// open is the same request, not a second one. Once the outcome is written out,
// `/api/relay/ack` tells sbxw it arrived; one never acknowledged is handed to
// the asking session another way.
//
// A released screenshot arrives as base64 in the JSON — one image or several,
// since a person answering "how does it look?" often has a before and an after
// — and each is written to a file here, in the sandbox, by `saveShots` below.
// That is the only route an image takes: the daemon never writes into a
// sandbox, so nothing exists on this filesystem that a human did not approve on
// its way past.
//
// Also the transport for the MCP server next door (`relay-mcp.js`), which
// `require`s this file for `request`/`collect` — everything below runs only
// when this file is the program being executed.
const http = require("http");
const os = require("os");
const fs = require("fs");
const path = require("path");

const PORT = __PORT__;
const HOST = "host.docker.internal";

// The sandbox's agent token, installed by sbxw at ~/.sbxw/token. The daemon
// derives which sandbox is calling from it — a call cannot speak for another
// sandbox by naming it. Read per call, so a token refreshed by `sbxw up` is
// picked up without restarting anything.
function agentToken() {
  try {
    return require("fs").readFileSync(require("path").join(require("os").homedir(), ".sbxw", "token"), "utf8").trim();
  } catch (_) {
    return "";
  }
}

/// Default seconds a single `ask`/`wait` call blocks before reporting back that
/// the request is still open. Short enough to sit inside an agent's tool
/// timeout, long enough that a human who is already looking usually settles it
/// within the first call.
const DEFAULT_TIMEOUT = 90;

/// Hard ceiling, so a `--timeout` typo cannot wedge a tool call for an hour.
const MAX_TIMEOUT = 600;

/// Lower ceiling for a screenshot. A question is out with another agent that
/// may be thinking for minutes; a screenshot is one person deciding whether to
/// press a key. Past a few minutes they are not at the keyboard, and an agent
/// holding a call open for them is an agent doing nothing.
const SHOT_MAX_TIMEOUT = 300;

/// Where released screenshots are written. Under `~/.sbxw` with the rest of what
/// sbxw installs in a sandbox, so an agent that finds one knows where it came
/// from, and so nothing lands in the workspace the human is working in.
///
/// One file per image, numbered from 1 in the order they were attached —
/// `r-7-1.png`, `r-7-2.png` — even when there is only one. A single rule beats
/// a special case: an agent reading a path can tell which of the set it is
/// looking at, and nothing has to know in advance how many there were.
const SHOT_DIR = path.join(os.homedir(), ".sbxw", "shots");

/// File extension per image type sbxw passes on. An agent reads the path this
/// produces, and a picture named `.png` that is a JPEG is a small trap to leave
/// lying around.
const SHOT_EXT = { "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp" };

function usage(msg) {
  if (msg) process.stderr.write("sbxw relay: " + msg + "\n");
  process.stderr.write(
    "usage:\n" +
      "  node relay.js ask <question> [--timeout <seconds>]\n" +
      "  node relay.js shot <what you need to see> [--timeout <seconds>]\n" +
      "  node relay.js wait <request-id> [--timeout <seconds>] [--part <n>]\n" +
      "  node relay.js show <request-id>\n" +
      "  node relay.js reply <request-id> (<answer> | --stdin)\n",
  );
  process.exit(1);
}

/// Pull `--timeout <n>` out of `args`, leaving the positional arguments behind.
function takeTimeout(args, max = MAX_TIMEOUT) {
  const i = args.indexOf("--timeout");
  if (i < 0) return Math.min(DEFAULT_TIMEOUT, max);
  const raw = parseInt(args[i + 1], 10);
  args.splice(i, 2);
  if (!Number.isFinite(raw) || raw <= 0) usage("--timeout wants a positive number of seconds");
  return Math.min(raw, max);
}

/// Pull `--part <n>` out of `args`: which part of a long answer to read.
function takePart(args) {
  const i = args.indexOf("--part");
  if (i < 0) return undefined;
  const raw = parseInt(args[i + 1], 10);
  args.splice(i, 2);
  if (!Number.isFinite(raw) || raw <= 0) usage("--part wants a positive number");
  return raw;
}

/// POST `body` to the daemon. `signal` (an AbortSignal) abandons the call:
/// the promise rejects with `aborted` set. A refusal by the daemon rejects
/// with `refused` set, so a caller can tell it from not reaching sbxw.
function request(path, body, timeoutMs, signal) {
  return new Promise((resolve, reject) => {
    if (signal && signal.aborted) {
      const e = new Error("cancelled");
      e.aborted = true;
      reject(e);
      return;
    }
    const payload = Buffer.from(JSON.stringify(body));
    const req = http.request(
      {
        host: HOST,
        port: PORT,
        path,
        method: "POST",
        headers: { "content-type": "application/json", "content-length": payload.length, authorization: "Bearer " + agentToken() },
        // The socket must outlive the *server's* long poll, which is bounded by
        // the `timeout` in the body. Anything tighter would abort a call that
        // was about to answer.
        timeout: timeoutMs,
      },
      (res) => {
        let raw = "";
        res.setEncoding("utf8");
        res.on("data", (c) => (raw += c));
        res.on("end", () => {
          let parsed;
          try {
            parsed = JSON.parse(raw);
          } catch (_) {
            reject(new Error(`unreadable reply from sbxw (HTTP ${res.statusCode}): ${raw.slice(0, 200)}`));
            return;
          }
          if (parsed && parsed.ok === false) {
            const e = new Error(parsed.error || `sbxw refused the call (HTTP ${res.statusCode})`);
            e.refused = true;
            reject(e);
            return;
          }
          resolve(parsed);
        });
      },
    );
    let aborted = false;
    const onAbort = () => {
      aborted = true;
      req.destroy();
    };
    if (signal) signal.addEventListener("abort", onAbort, { once: true });
    req.on("close", () => {
      if (signal) signal.removeEventListener("abort", onAbort);
    });
    req.on("error", (e) => {
      if (aborted) {
        const c = new Error("cancelled");
        c.aborted = true;
        reject(c);
        return;
      }
      reject(
        new Error(
          `cannot reach the sbxw daemon at ${HOST}:${PORT} (${e && e.message}). ` +
            "It runs on the host as `sbxw web`; this sandbox is allowed to reach it by network policy.",
        ),
      );
    });
    req.on("timeout", () => {
      req.destroy();
      reject(new Error("the sbxw daemon did not answer in time"));
    });
    req.write(payload);
    req.end();
  });
}

/// A key for one call: a retried open with it is the same request.
function clientKey() {
  try {
    return require("crypto").randomUUID();
  } catch (_) {
    return `${process.pid}-${Date.now()}-${Math.random().toString(36).slice(2)}`;
  }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/// Open a request and answer it as it stands (its id at once). Retried on a
/// failure to reach sbxw, with the same key, so a lost reply does not open a
/// second request; a refusal is final. `extra`: more fields of the open
/// (`ask_user_questions`' `ticket` and its questions), checked by sbxw.
async function openRequest(kind, question, threadName, signal, extra) {
  const body = { ...(extra || {}), kind, thread: threadName || "", question, client_key: clientKey() };
  let last;
  for (let i = 0; i < 3; i++) {
    try {
      return await request("/api/relay/open", body, 15000, signal);
    } catch (e) {
      if (e.aborted || e.refused) throw e;
      last = e;
      await sleep(400 * (i + 1));
    }
  }
  throw last;
}

/// Wait on request `id` (only the session that opened it may).
function waitRequest(id, timeout, threadName, part, signal) {
  return request("/api/relay/wait", { id, thread: threadName || "", timeout, ack: true, part }, (timeout + 10) * 1000, signal);
}

/// Tell sbxw the outcome of `id` was written out. Never fatal.
function ackRequest(id, threadName) {
  return request("/api/relay/ack", { id, thread: threadName || "" }, 10000).catch((e) => {
    process.stderr.write(`sbxw relay: could not confirm receipt of ${id}: ${(e && e.message) || e}\n`);
  });
}

const isFinal = (res) => !!res && (res.state === "approved" || res.state === "denied");

/// What a failed wait leaves the agent: the id, and how to pick it up.
function waitFailed(id, e, howToWait) {
  const again = howToWait || `run \`node ~/.sbxw/relay.js wait ${id}\``;
  return (
    `Request ${id} is open, but waiting for it failed: ${(e && e.message) || e}.\n` +
    `Do not ask again: ${again} to pick it up.\n`
  );
}

function readStdin() {
  return new Promise((resolve) => {
    let raw = "";
    process.stdin.setEncoding("utf8");
    process.stdin.on("data", (c) => (raw += c));
    process.stdin.on("end", () => resolve(raw));
  });
}

// The sandbox's own name. os.hostname() agrees today, but only because sbx
// happens to set it, so it is the last resort.
const me = process.env.SANDBOX_NAME || os.hostname();

// The thread this runs in, if any: sbxw starts a thread's session with
// SBXW_THREAD set, and everything it runs inherits it. Sent with every request
// a session opens, so the outcome is typed back into the thread that asked and
// not into the sandbox's agent beside it.
const thread = process.env.SBXW_THREAD || "";

/// Write every released screenshot to a file, and return their paths.
///
/// An image is the one thing an agent cannot be handed as text: it has to
/// become a file before anything can read it. Failing to write one is not
/// fatal — an MCP client is looking at the pictures inline either way — so this
/// answers with the paths it managed and the prose below says what happened.
function saveShots(res) {
  const images = (res && res.images) || [];
  const paths = [];
  for (let i = 0; i < images.length; i++) {
    const image = images[i];
    if (!image || !image.b64) continue;
    try {
      fs.mkdirSync(SHOT_DIR, { recursive: true });
      const file = path.join(SHOT_DIR, `${res.id}-${i + 1}.${SHOT_EXT[image.mime] || "png"}`);
      fs.writeFileSync(file, Buffer.from(image.b64, "base64"));
      paths.push(file);
    } catch (_) {
      // One unwritable file is not a reason to lose the rest.
    }
  }
  return paths;
}

/// Describe where a request stands, in the terms the *asking* agent needs: what
/// it may now use, and how to come back if nothing has been released yet.
///
/// `shotPaths` is where the images ended up, when there were any — passed in
/// rather than written here so that this function stays a description of a
/// state and `collect` stays the single place a file gets created.
function describeOutcome(res, howToWait, shotPaths) {
  const id = res.id;
  const shot = res.kind === "screenshot";
  const images = (res.images || []).length;
  const paths = shotPaths || [];
  // How to come back to an unsettled request. Differs by caller: a shell agent
  // re-runs this CLI, an MCP client calls the tool next door, and telling
  // either one to do the other's thing is how a request gets abandoned.
  const again = howToWait || `run \`node ~/.sbxw/relay.js wait ${id}\``;
  const capitalised = `${again[0].toUpperCase()}${again.slice(1)}`;
  const caption = res.answer ? `\n\nThey added: ${res.answer}\n` : "\n";
  // A long answer comes in parts: say which this is and how to read the next,
  // so nothing is lost to a cut.
  const parts = Number(res.answer_parts) || 1;
  const part = Number(res.answer_part) || 1;
  const more =
    parts > 1 && part < parts
      ? `\n[This answer is in ${parts} parts; this is part ${part}. Read the next with ` +
        (howToWait ? `${howToWait} and part ${part + 1}` : `\`node ~/.sbxw/relay.js wait ${id} --part ${part + 1}\``) +
        ".]\n"
      : "";
  switch (res.state) {
    case "approved":
      if (images) {
        // Named one by one rather than counted: the agent has to open them,
        // and a count it cannot turn into paths is a count it cannot use.
        const many = images > 1;
        return (
          `The human sent ${many ? images + " screenshots" : "a screenshot"} for request ${id}.\n` +
          (paths.length
            ? `${many ? "They are" : "It is"} saved at:\n\n` +
              paths.join("\n") +
              `\n\nRead ${many ? "those files, in that order, to see them all" : "that file to see it"}.` +
              (paths.length < images
                ? `\n\n(${images - paths.length} of them could not be written to disk here — ` +
                  "read those from the tool result.)"
                : "")
            : `${many ? "They" : "It"} could not be written to disk here, so read ` +
              `${many ? "them" : "it"} from the tool result.`) +
          caption
        );
      }
      if (shot) {
        // Asked for a picture, answered in words. Saying so plainly stops an
        // agent hunting for a file that was never sent.
        return (
          `Request ${id}: the human answered in words rather than with images:\n\n` +
          res.answer +
          "\n\nThat is what you have to go on. Do not ask to be shown it again.\n"
        );
      }
      // With no `to`, nobody was asked: the human answered it themselves, and
      // saying "sandbox null" would be worse than saying nothing.
      return (
        `Answer to request ${id}, released by the human` +
        (res.to ? ` and written by sandbox "${res.to}"` : "") +
        (parts > 1 ? ` (part ${part} of ${parts})` : "") +
        ":\n\n" +
        res.answer +
        "\n" +
        more
      );
    case "denied":
      if (shot) {
        return (
          `Request ${id}: the human declined to send screenshots${res.note ? ": " + res.note : "."}\n` +
          "Carry on without seeing it — say what you changed and what it should look like, and\n" +
          "let them correct you. Do not ask for another one.\n"
        );
      }
      return (
        `Request ${id} was declined by the human${res.note ? ": " + res.note : "."}\n` +
        "Do not re-send it. Carry on without this information, or ask the human directly.\n"
      );
    case "answered":
      return (
        `Request ${id}: sandbox "${res.to}" has answered and the human is reviewing it.\n` +
        `Nothing has been released to you yet — ${again} to pick it up.\n`
      );
    case "routed":
      return (
        `Request ${id} was sent to sandbox "${res.to}", which has not answered yet.\n` +
        `${capitalised} to keep waiting.\n`
      );
    default:
      return shot
        ? `Request ${id} is waiting for the human to attach screenshots.\n` +
            `${capitalised} to keep waiting, or carry on with what does not depend on seeing it.\n`
        : `Request ${id} is waiting for the human to route it to a sandbox.\n` +
            `${capitalised} to keep waiting.\n`;
  }
}

/// Turn a settled (or not) response into everything the agent needs from it: the
/// images on disk, if any were released, and the prose that says where they are.
///
/// The only place `saveShots` is called. Both front ends — this CLI and the MCP
/// server next door — go through here, so neither can end up describing a file
/// the other one forgot to write.
function collect(res, howToWait) {
  const shotPaths = saveShots(res);
  return { shotPaths, text: describeOutcome(res, howToWait, shotPaths) };
}

/// Wait, print what came of it, and confirm receipt once it is written.
async function waitAndPrint(id, timeout, part) {
  let res;
  try {
    res = await waitRequest(id, timeout, thread, part);
  } catch (e) {
    if (e.refused) throw e;
    process.stdout.write(waitFailed(id, e));
    process.exitCode = 1;
    return;
  }
  const text = collect(res).text;
  await new Promise((r) => process.stdout.write(text, r));
  if (isFinal(res)) await ackRequest(id, thread);
}

async function main() {
  const args = process.argv.slice(2);
  const verb = args.shift();
  if (!verb) usage();

  if (verb === "ask" || verb === "shot") {
    const timeout = takeTimeout(args, verb === "shot" ? SHOT_MAX_TIMEOUT : MAX_TIMEOUT);
    const question = args.join(" ").trim();
    if (!question) usage(verb === "shot" ? "say what you need to see" : "nothing to ask");
    const opened = await openRequest(verb === "shot" ? "screenshot" : "question", question, thread);
    await waitAndPrint(opened.id, timeout, undefined);
    return;
  }

  if (verb === "wait") {
    const timeout = takeTimeout(args);
    const part = takePart(args);
    const id = (args.shift() || "").trim();
    if (!id) usage("which request?");
    await waitAndPrint(id, timeout, part);
    return;
  }

  if (verb === "show") {
    // The question a human routed here. Only a one-line notice is typed into
    // this terminal; the question itself, framed as another agent's words,
    // is fetched here.
    const id = (args.shift() || "").trim();
    if (!id) usage("which request?");
    const res = await request("/api/relay/show", { from: me, id }, 15000);
    process.stdout.write(String(res.text || "") + "\n");
    return;
  }

  if (verb === "reply") {
    const useStdin = args.includes("--stdin");
    if (useStdin) args.splice(args.indexOf("--stdin"), 1);
    const id = (args.shift() || "").trim();
    if (!id) usage("which request?");
    const answer = (useStdin ? await readStdin() : args.join(" ")).trim();
    if (!answer) usage("nothing to reply");
    await request("/api/relay/reply", { from: me, id, answer }, 15000);
    process.stdout.write(
      `Answer filed for request ${id}. A human reviews it before the other sandbox sees it —\n` +
        "there is nothing further to do here.\n",
    );
    return;
  }

  usage(`unknown verb "${verb}"`);
}

// Only when run as a program. Required as a module — which is what the MCP
// server next door does — this file is just the three helpers below.
if (require.main === module) {
  main().catch((e) => {
    process.stderr.write("sbxw relay: " + (e && e.message ? e.message : String(e)) + "\n");
    process.exit(1);
  });
}

module.exports = {
  request,
  openRequest,
  waitRequest,
  ackRequest,
  waitFailed,
  isFinal,
  collect,
  describeOutcome,
  me,
  thread,
  DEFAULT_TIMEOUT,
  MAX_TIMEOUT,
  SHOT_MAX_TIMEOUT,
};
