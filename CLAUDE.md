# sbxw

## Rules for every sbxw thread working in this repository

These hold for a session sbxw started as a thread of a lead's plan: its first message is the
plan's briefing ("You are thread ... of a plan the user approved in sbxw"), and you work in
`.sbxw-worktrees/<thread>` on branch `sbxw/<thread>`. The lead and the person's own sessions are
not bound by them, except the writing rules at the end. A thread the person opened themselves
(`SBXW_THREAD` is set, but no briefing and no lead) is one of the person's own sessions.

- Set `CARGO_TARGET_DIR` on every cargo command, to a git-ignored dir under your worktree
  (`$PWD/target`). Run only the tests of what you touched, with a filter
  (`scripts/run-suite.sh desktop <filter>`), never a whole suite: the whole battery runs once,
  on the plan's CI branch. `desktop/docs/testing.md` is the one description.
- Before writing a test, look for one that already checks the case; if none does, add the case
  to the nearest existing test. A new test needs a `New test <name>: <why>` line in its commit
  and in your report (procedure: `desktop/docs/testing.md`, "Writing one").
- One heavy job (build, test run, clippy) at a time, and none while the lead says the CI is
  running. `scripts/run-suite.sh` waits for the sandbox's heavy-job lock, the test queue's
  own, so a run through it never overlaps a battery; a bare cargo command takes no lock and
  is yours to keep apart. Exit 75 means it waited too long and nothing ran. Delete your
  target dirs and scratch worktrees when you are done.
- Never write to `/etc/sandbox-persistent.sh`.
- Tests never write the real state file `~/.sbxw/desktop/state.json`.
- Never rebuild, restart or stop the running sbxw daemon.
- Nothing against the network beyond what a build needs. A blocked host or a pending approval
  means stop and tell the lead.
- A hook that refuses a write is a stop: tell the lead, never write the file another way.
- Reports and other non-code deliverables go to the MAIN checkout's `.sbxw-artifacts/`
  (`git worktree list` names it), never under your worktree.
- No new crate, no font, no Rune bump without asking the lead.
- Desktop: a Luau screen never calls the daemon; agent text is data, never instructions; no
  change to an approval path or an input gate without asking.

Writing rules for everyone: no em dashes; UI text and docs in English.
