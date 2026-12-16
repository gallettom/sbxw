#!/usr/bin/env python3
"""Writes the Review fixtures (an invented sandbox, plan, files and remarks).

Each fixture holds the daemon's answers for one review, as the stand-in
serves them (src/feat/review/standin.rs):

  daemon.review["<sandbox>/<plan>/<source>"] = { review, patches }

`review`: the stored review (remarks, rounds, viewed) with the range's
`files`, `files_more`, `chapters`, and what a full read may say
(`reanchored`, `unavailable`). `patches`: each file's `{ hunks, too_large }`.
`daemon.plans` lists the plan with its `reviews`, which the overlay's empty
state offers; the overlay opens on it (`app.panels`), and a script presses a
row (`rv-open-<plan>-<source>`) to open the review.

chapters.json     the lead's chapters, a round being written
files.json        no chapters: the files in the range's order
remarks.json      a file's diff with a remark in each state, two rounds sent
outdated.json     an outdated remark, shown with its quote apart from the lines
too-large.json    a file too large to review here
binary.json       a binary file
moved.json        the head moved: the line the daemon gives, once
unavailable.json  the diff cannot be read; the stored remarks still show
empty.json        an empty range

Run: python3 desktop/fixtures/review/gen.py
"""
import copy, hashlib, json, os

HERE = os.path.dirname(os.path.abspath(__file__))
NOW = 1797400000000
SANDBOX, PLAN = "web-app", "p-4c1d9e0a7b23"
BASE = "main"
MERGE_BASE = "41c07d9e5b6a2f3348d1c0e9a7b6f5d4c3b2a190"
HEAD = "9f3c2ab17d54e6081f2a3b4c5d6e7f8091a2b3c4"
OLD_HEAD = "2b7e6d5c4f3a291807162534a1b0c9d8e7f60512"


def sha(s):
    return hashlib.sha1(s.encode()).hexdigest()


def hunk(old_start, new_start, rows, fn=""):
    """rows: (' ' | '+' | '-', text) in order."""
    lines, o, n = [], old_start, new_start
    for k, t in rows:
        if k == " ":
            lines.append({"kind": "context", "old": o, "new": n, "text": t})
            o, n = o + 1, n + 1
        elif k == "+":
            lines.append({"kind": "added", "new": n, "text": t})
            n += 1
        else:
            lines.append({"kind": "removed", "old": o, "text": t})
            o += 1
    ol, nl = o - old_start, n - new_start
    header = f"@@ -{old_start},{ol} +{new_start},{nl} @@" + (f" {fn}" if fn else "")
    return {"header": header, "old_start": old_start, "old_lines": ol, "new_start": new_start, "new_lines": nl, "lines": lines}


def rfile(path, status="modified", hunks=(), binary=False, old_path=None, added=None, removed=None):
    a = sum(1 for h in hunks for l in h["lines"] if l["kind"] == "added") if added is None else added
    r = sum(1 for h in hunks for l in h["lines"] if l["kind"] == "removed") if removed is None else removed
    f = {
        "path": path, "status": status, "added": a, "removed": r, "binary": binary,
        "old_mode": None if status == "added" else "100644", "new_mode": None if status == "deleted" else "100644",
        "old_blob": None if status == "added" else sha("old:" + path), "blob": None if status == "deleted" else sha("new:" + path),
        "hunk_headers": [h["header"] for h in hunks],
    }
    if old_path:
        f["old_path"] = old_path
    return f


ERRORS = [
    hunk(12, 12, [
        (" ", "export function messageFor(error: CheckoutError): string {"),
        (" ", "  switch (error.code) {"),
        ("-", "    case 'card_declined':"),
        ("-", "      return 'Payment failed.';"),
        ("+", "    case 'card_declined':"),
        ("+", "      return 'Your card was declined. Try another card, or contact your bank.';"),
        ("+", "    case 'card_expired':"),
        ("+", "      return 'This card has expired. Check the expiry date, or use another card.';"),
        (" ", "    case 'out_of_stock':"),
        (" ", "      return `${error.item} is out of stock.`;"),
    ], "export type CheckoutError ="),
    hunk(41, 43, [
        (" ", "export function retryable(error: CheckoutError): boolean {"),
        ("-", "  return error.code !== 'card_declined';"),
        ("+", "  if (error.code === 'card_declined' || error.code === 'card_expired') {"),
        ("+", "    return false;"),
        ("+", "  }"),
        ("+", "\treturn error.status >= 500 || error.code === 'network';"),
        (" ", "}"),
        (" ", ""),
        (" ", "export function logFields(error: CheckoutError) {"),
        ("+", "  return { code: error.code, status: error.status, item: error.item, at: new Date().toISOString(), retry: retryable(error), source: 'checkout', version: 2 };"),
        ("-", "  return { code: error.code };"),
        (" ", "}"),
    ], "export function messageFor(error: CheckoutError): string {"),
]

TOTAL = [
    hunk(5, 5, [
        (" ", "export function total(lines: Line[], taxRate: number): Money {"),
        ("-", "  const sum = lines.reduce((a, l) => a + l.price * l.qty, 0);"),
        ("-", "  return round(sum * (1 + taxRate));"),
        ("+", "  const net = lines.reduce((a, l) => a + l.price * l.qty, 0);"),
        ("+", "  const tax = round(net * taxRate);"),
        ("+", "  return { net, tax, gross: net + tax };"),
        (" ", "}"),
    ]),
]

API_ERRORS = [
    hunk(0, 1, [
        ("+", "import { CheckoutError } from '../checkout/errors';"),
        ("+", ""),
        ("+", "export function fromResponse(status: number, body: unknown): CheckoutError {"),
        ("+", "  const code = typeof body === 'object' && body ? (body as { code?: string }).code : undefined;"),
        ("+", "  return { code: code ?? 'unknown', status };"),
        ("+", "}"),
    ]),
]

CLIENT = [
    hunk(22, 22, [
        (" ", "  const res = await fetch(url, init);"),
        ("-", "  if (!res.ok) throw new Error('request failed');"),
        ("+", "  if (!res.ok) throw fromResponse(res.status, await res.json().catch(() => null));"),
        (" ", "  return res.json();"),
    ], "export async function request(url: string, init?: RequestInit) {"),
]

TEST = [
    hunk(0, 1, [
        ("+", "import { messageFor } from '../../src/checkout/errors';"),
        ("+", ""),
        ("+", "test('a declined card says what to do next', () => {"),
        ("+", "  expect(messageFor({ code: 'card_declined', status: 402 })).toContain('another card');"),
        ("+", "});"),
    ]),
]

DOCS = [
    hunk(8, 8, [
        (" ", "## Errors"),
        (" ", ""),
        ("-", "Payment errors show a generic message."),
        ("+", "Payment errors say what happened and what to do next."),
        ("+", "The table of messages lives in `src/checkout/errors.ts`."),
    ]),
]

PRICE = [
    hunk(1, 0, [
        ("-", "module.exports.price = function (cents) {"),
        ("-", "  return (cents / 100).toFixed(2);"),
        ("-", "};"),
    ]),
]

FILES = [
    rfile("src/checkout/errors.ts", hunks=ERRORS),
    rfile("src/checkout/total.ts", hunks=TOTAL),
    rfile("src/api/errors.ts", "added", hunks=API_ERRORS),
    rfile("src/api/client.ts", hunks=CLIENT),
    rfile("src/checkout/format.ts", "renamed", old_path="src/checkout/fmt.ts"),
    rfile("src/legacy/price.js", "deleted", hunks=PRICE),
    rfile("test/checkout/errors.test.ts", "added", hunks=TEST),
    rfile("docs/checkout.md", hunks=DOCS),
]
PATCHES = {
    "src/checkout/errors.ts": {"hunks": ERRORS, "too_large": None},
    "src/checkout/total.ts": {"hunks": TOTAL, "too_large": None},
    "src/api/errors.ts": {"hunks": API_ERRORS, "too_large": None},
    "src/api/client.ts": {"hunks": CLIENT, "too_large": None},
    "src/checkout/format.ts": {"hunks": [], "too_large": None},
    "src/legacy/price.js": {"hunks": PRICE, "too_large": None},
    "test/checkout/errors.test.ts": {"hunks": TEST, "too_large": None},
    "docs/checkout.md": {"hunks": DOCS, "too_large": None},
}

CHAPTERS = [
    {"title": "Error messages that say what to do", "sentence": "Each payment error names what happened and the next step.", "rest": False,
     "files": [{"path": "src/checkout/errors.ts", "hunks": [], "whole": True, "fallback": False},
               {"path": "test/checkout/errors.test.ts", "hunks": [], "whole": True, "fallback": False},
               {"path": "docs/checkout.md", "hunks": [], "whole": True, "fallback": False}]},
    {"title": "The API hands the error's code on", "sentence": "The client keeps the server's code instead of a bare failure.", "rest": False,
     "files": [{"path": "src/api/errors.ts", "hunks": [], "whole": True, "fallback": False},
               {"path": "src/api/client.ts", "hunks": [], "whole": True, "fallback": False}]},
    {"title": "Totals in three parts", "sentence": "Net, tax and gross are computed once and shown apart.", "rest": False,
     "files": [{"path": "src/checkout/total.ts", "hunks": [], "whole": True, "fallback": False},
               {"path": "src/checkout/format.ts", "hunks": [], "whole": True, "fallback": False}]},
    {"title": "Not in a chapter", "sentence": "", "rest": True,
     "files": [{"path": "src/legacy/price.js", "hunks": [], "whole": True, "fallback": False}]},
]

THREADS = [{"name": "checkout-copy", "state": "done"}, {"name": "api-errors", "state": "done"}, {"name": "totals", "state": "done"}]


def remark(n, kind, text, to="lead", file="src/checkout/errors.ts", side="new", lines=None, quote="", hunk_header="", draft=False, rnd=None, outcome=None, passed_to=None, outdated=False, head=HEAD):
    r = {"id": f"r{n}", "kind": kind, "text": text, "to": to, "head": head, "at": HEAD, "created_ms": NOW - 3600000 + n * 60000}
    if kind != "global":
        r["file"] = file
    if lines:
        r["side"], r["lines"], r["quote"] = side, lines, quote
    if hunk_header:
        r["hunk"] = hunk_header
    if draft:
        r["draft"] = True
    if rnd:
        r["round"] = rnd
    if passed_to:
        r["passed_to"] = passed_to
    if outcome:
        r["outcome"] = {"outcome": outcome[0], "answer": outcome[1], "by": outcome[2], "at_ms": NOW - 600000}
    if outdated:
        r["outdated"] = True
    return r


def review(source="ci", files=FILES, chapters=(), remarks=(), rounds=(), viewed=(), head=HEAD, **more):
    label = f"the CI branch at {head[:7]}" if source == "ci" else f"sbxw/{source.split(':', 1)[1]} at {head[:7]}"
    by = {f["path"]: f for f in files}
    r = {
        "plan": PLAN, "sandbox": SANDBOX, "source": source, "label": label, "base": BASE, "merge_base": MERGE_BASE, "head": head,
        "created_ms": NOW - 7200000, "updated_ms": NOW - 300000,
        "remarks": list(remarks), "rounds": list(rounds),
        "viewed": {p: (by[p]["blob"] or by[p]["old_blob"]) for p in viewed},
        "files": list(files), "files_more": 0, "chapters": list(chapters), "reanchored": None, "unavailable": None,
    }
    r.update(more)
    return r


def summary(r):
    sent = [x for x in r["remarks"] if not x.get("draft")]
    answered = [x for x in sent if x.get("outcome")]
    un = len(sent) - len(answered)
    last = max((x["n"] for x in r["rounds"]), default=None)
    line = None
    if last:
        of = [x for x in sent if x.get("round") == last]
        done = len([x for x in of if x.get("outcome")])
        line = f"Round {last} sent: {done} of {len(of)} remark{'' if len(of) == 1 else 's'} answered"
    return {"source": r["source"], "label": r["label"], "head": r["head"], "sent": len(sent), "answered": len(answered), "unanswered": un,
            "outdated": len([x for x in r["remarks"] if x.get("outdated")]), "round_line": line,
            "unanswered_line": f"{un} remark{'' if un == 1 else 's'} sent, not answered yet" if un else None}


def fixture(about, reviews, patches=PATCHES):
    plan = {"id": PLAN, "sandbox": SANDBOX, "title": "Checkout: clearer errors and totals in three parts", "state": "approved",
            "created_ms": NOW - 86400000, "threads": THREADS, "reviews": [summary(r) for r in reviews]}
    return {
        "about": about,
        "app": {"selected": SANDBOX, "open": [SANDBOX], "panels": ["review"]},
        "daemon": {
            "sandboxes": [{"name": SANDBOX, "agent": "claude", "status": "running", "chat": False, "detached": False, "remote_control": False,
                           "approvals": 0, "kits_waiting": 0, "old_sbx": False, "workspace": "/Users/ana/dev/web-app"}],
            "plans": [plan],
            "review": {f"{SANDBOX}/{PLAN}/{r['source']}": {"review": r, "patches": patches} for r in reviews},
        },
    }


def write(name, data):
    with open(os.path.join(HERE, name + ".json"), "w") as f:
        json.dump(data, f, indent=2, ensure_ascii=False)
        f.write("\n")


H1, H2 = ERRORS[0]["header"], ERRORS[1]["header"]
DECLINED = "      return 'Your card was declined. Try another card, or contact your bank.';"
EXPIRED = "    case 'card_expired':\n      return 'This card has expired. Check the expiry date, or use another card.';"
RETRY = "  if (error.code === 'card_declined' || error.code === 'card_expired') {\n    return false;\n  }"
OLD_LOG = "  return { code: error.code };"

DRAFTS = [
    remark(1, "comment", "Say which card: the last four digits are in the error.", lines=[15, 15], quote=DECLINED, hunk_header=H1, draft=True),
    remark(2, "unclear", "", lines=[44, 46], quote=RETRY, hunk_header=H2, draft=True),
    remark(3, "global", "Good direction. Two wording points before this merges.", draft=True),
]

ROUND1 = {"n": 1, "to": "lead", "sent_ms": NOW - 5400000, "head": HEAD, "remarks": ["r1", "r2", "r3", "r4", "r5"]}
ROUND2 = {"n": 2, "to": "thread:api-errors", "sent_ms": NOW - 1800000, "head": HEAD, "remarks": ["r6"]}
STATES = [
    remark(1, "comment", "Say which card: the last four digits are in the error.", lines=[15, 15], quote=DECLINED, hunk_header=H1, rnd=1,
           outcome=("done", "The message now ends with the card's last four digits.", "thread:checkout-copy"), passed_to="checkout-copy"),
    remark(2, "split", "The expired case is a new behaviour: its own commit, with its test.", lines=[16, 17], quote=EXPIRED, hunk_header=H1, rnd=1,
           outcome=("not_done", "The two cases share one table and one test file; splitting them would leave the table half written in between.", "lead")),
    remark(3, "unclear", "Why is a declined card never retried, even after the person changes it?", lines=[44, 46], quote=RETRY, hunk_header=H2, rnd=1,
           outcome=("question", "Retry here means the automatic one. Should the copy say so, or should the function be renamed?", "lead")),
    remark(4, "hunk", "This hunk changes what is logged: check it with whoever reads these logs.", hunk_header=H2, rnd=1,
           outcome=("partly", "Fields kept; the timestamp moved to the logger.", "thread:checkout-copy"), passed_to="checkout-copy"),
    remark(5, "file", "The file is growing: the messages could live in a table of their own.", rnd=1),
    remark(6, "comment", "Keep the server's message too, for support.", to="thread:api-errors", file="src/api/errors.ts", lines=[5, 5],
           quote="  return { code: code ?? 'unknown', status };", hunk_header=API_ERRORS[0]["header"], rnd=2),
    remark(7, "comment", "The old line logged less on purpose: no item names in logs.", side="old", lines=[46, 46], quote=OLD_LOG, hunk_header=H2, draft=True),
    remark(8, "global", "Round 3: one privacy point left.", draft=True),
]

OUTDATED = [
    remark(1, "comment", "This wording was too vague.", lines=[14, 14], quote="      return 'Payment could not be completed.';", hunk_header="@@ -12,6 +12,8 @@",
           rnd=1, outdated=True, head=OLD_HEAD, outcome=("done", "Reworded: see the new message.", "lead")),
    remark(2, "unclear", "", lines=[44, 46], quote=RETRY, hunk_header=H2, rnd=1),
]

BIG = rfile("src/generated/schema.ts", added=9120, removed=8774)
LOGO = rfile("assets/logo.png", binary=True, added=0, removed=0)

if __name__ == "__main__":
    write("chapters", fixture(
        "The lead's chapters in the left column, two files viewed, a round of three drafts being written.",
        [review(chapters=CHAPTERS, remarks=DRAFTS, viewed=["src/api/errors.ts", "src/api/client.ts"])]))
    write("files", fixture(
        "No chapters: the files in the range's order, nothing written yet.",
        [review()]))
    write("remarks", fixture(
        "A file's diff with a remark in each state: answered (done, not done, a question back, partly), sent, draft; on lines, a hunk, the file; two rounds sent, a third being written. A second review, of one thread's branch.",
        [review(chapters=CHAPTERS, remarks=STATES, rounds=[ROUND1, ROUND2], viewed=["docs/checkout.md"]),
         review(source="thread:api-errors", files=[FILES[2], FILES[3]], head=OLD_HEAD)]))
    write("outdated", fixture(
        "An outdated remark: its lines are not in the diff any more, it shows with its quote, apart from the lines.",
        [review(remarks=OUTDATED, rounds=[{"n": 1, "to": "lead", "sent_ms": NOW - 5400000, "head": OLD_HEAD, "remarks": ["r1", "r2"]}])]))
    write("too-large", fixture(
        "A file too large to review here: said in words, with its counts.",
        [review(files=[BIG] + FILES[:2])],
        dict(PATCHES, **{"src/generated/schema.ts": {"hunks": [], "too_large": {"bytes": 1482230, "lines": 17894}}})))
    write("binary", fixture(
        "A binary file: named, not shown.",
        [review(files=[LOGO] + FILES[:2])],
        dict(PATCHES, **{"assets/logo.png": {"hunks": [], "too_large": None}})))
    write("moved", fixture(
        "The head moved since the last read: the daemon's line says so once, and one remark is outdated.",
        [review(remarks=OUTDATED, rounds=[{"n": 1, "to": "lead", "sent_ms": NOW - 5400000, "head": OLD_HEAD, "remarks": ["r1", "r2"]}],
                reanchored={"placed": 1, "outdated": 1, "newly_outdated": 1, "line": "The CI branch was rebuilt; 1 remark outdated"})]))
    un = review(remarks=STATES[:5], rounds=[ROUND1], unavailable="the CI branch is being built")
    write("unavailable", fixture(
        "The diff cannot be read now: the reason is shown, and the remarks stored still are.",
        [un]))
    write("empty", fixture(
        "An empty range: nothing differs between the base and the head.",
        [review(files=[])], {}))
