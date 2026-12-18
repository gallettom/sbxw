# Testing the desktop app (for agents and people)

Everything here runs headless on Linux: Rune draws offscreen with wgpu on a
**virtual clock** (60 frames per virtual second, as fast as the CPU allows).
No display, no Xvfb, no xdotool. With no GPU, Mesa's software Vulkan driver
does it (`mesa-vulkan-drivers`; to build: `build-essential pkg-config
libxkbcommon-dev libwayland-dev libasound2-dev`). All commands are run from the repository
root; the first build takes about a minute, later ones a few seconds.

| I want to | Run |
|---|---|
| See one screen from one fixture, and its element tree | `desktop/scripts/screen.sh sandboxes basic` |
| Try a screen file I am writing | `desktop/scripts/screen.sh myscreen basic --file path/to/myscreen.luau` |
| See the whole window from a fixture (no daemon) | `desktop/scripts/shot.sh shots/x.png --fixture two-panes` |
| See the whole window with a live terminal | `desktop/scripts/shot.sh shots/x.png --type 'ls -la'` |
| Check nothing sits under macOS's window buttons | add `--chrome` to `shot.sh` (prints `0 overlapping elements` or the culprits) |
| Show live list updates | `desktop/scripts/demo-live.sh` |
| Show hot reload through the override folder | `desktop/scripts/demo-reload.sh` |
| Show a daemon restart (new token) reconnecting the list and a terminal | `desktop/scripts/demo-reconnect.sh` |
| Show another window (the web UI) taking the PTY's size, and typing taking it back | `desktop/scripts/demo-shared-size.sh` (`OTHER=200x60` for a larger one) |
| Two live terminals: scrollback, selection, focus, a dead key | `desktop/scripts/shot.sh shots/x.png --script desktop/scripts/headless/two-panes-live.json` |
| Run the tests of what I touched | `scripts/run-suite.sh desktop shell::resize_tests` (see "Running them") |
| Check every tab-like control (tabs, locations, rows, Show more) changes what is drawn | `cd desktop && cargo test --test tab_presses` (add a case for a new screen's tabs) |
| Measure the app's memory, and check its ceiling and leaks | `desktop/scripts/memory.sh` (see "Memory" below) |
| Measure the app's CPU (idle, terminal output) and memory in one run, on the Mac or headless | `desktop/scripts/measure.sh` (see "Measuring a run" below) |

Shots and logs go to the checkout's root artifacts folder
(`.sbxw-artifacts/desktop/shots/`, git-ignored), or `$SBXW_SHOTS`; never into
`desktop/`. Keep `CARGO_TARGET_DIR` on the host mount, in a git-ignored
directory of your checkout (see "Where the build goes" below).

Every demo (each writes its shots and says what they show in its header):

| Script | Shows |
|---|---|
| `demo-browser.sh` | the sandbox's browser panel |
| `demo-commits.sh`, `demo-worktrees.sh` | the Commits and Worktrees views |
| `demo-configviews.sh` | the MCP servers, Skills and Kits views out of Setup |
| `demo-create.sh` | a whole creation, chooser to running |
| `demo-explorer.sh`, `demo-files.sh` | the file explorer; the files and the code map |
| `demo-jarvis.sh`, `demo-jarvis-first-run.sh` | Jarvis end to end; the first run on a Mac, replayed |
| `demo-live.sh` | list updates made behind the app |
| `demo-mac.sh` | the virtual Mac panel |
| `demo-netfilter.sh`, `demo-network.sh` | the Network panel's filter; the network area and the core's dialog |
| `demo-pages.sh`, `demo-tiling.sh` | pages and the pager; tiling by drag and drop |
| `demo-panebar.sh`, `demo-rail.sh`, `demo-statusbar.sh` | the pane bars and top bar fit; the left rail; the status bar |
| `demo-pills.sh` | keyword pills in a terminal (each tone, a selection, the switch off live, a light theme, the scaled view) |
| `demo-reconnect.sh`, `demo-reload.sh`, `demo-shared-size.sh` | a daemon restart; hot reload; one PTY and two clients |
| `demo-relay.sh`, `demo-setup.sh`, `demo-threads.sh` | the relay; the Setup dialog; threads, plans and the lead |
| `demo-sbx057.sh` | sbx 0.56 and 0.57: the Volumes section of Templates, the Recreate with kits dialog, a row sbx lists as unusable (1440x900) |
| `demo-board.sh` | the Dashboard (the feature `board`): a team at work, a merged one, all teams, a commit's diff, a thread's commits, the narrow layout, both themes |
| `demo-dashboard.sh` | the top bar's Kanban button at rest and lit, the Dashboard's title over the conversation and the Kanban, the rail entry's tooltip; both themes, 1284x816 and 720x480 |

## `screen.sh`: one screen, one fixture

```sh
desktop/scripts/screen.sh SCREEN [FIXTURE] [--out f.png] [--tree f.json] [--script s.json] [--at T] [--size WxH] [--file my.luau]
```

- `SCREEN`: `sandboxes`, `topbar`, or a new name with `--file`.
- `FIXTURE`: a name under `desktop/fixtures/SCREEN/` (default `basic`) or a path.
- Draws the screen alone (`--solo`), 360x720 by default, at 0.5 s (or half
  a second after the script's `end` mark).
- Writes `shots/screen-SCREEN-FIXTURE.png`, `.json` (the tree) and `.log`,
  and prints the screen's load line or its error (`screen x: render: ...`).
- Your own override folder is never used: the scripts point
  `SBXW_DESKTOP_SCREENS` at an empty folder unless you set it.

## Fixtures

`desktop/fixtures/<screen>/<name>.json`:

```json
{
  "daemon": { "sandboxes": [ { "name": "docs", "agent": "codex", "status": "running" } ] },
  "app": { "selected": "docs", "panes": 2, "split": "columns", "open": ["web-app", "docs"], "focused": 2,
           "connection": { "state": "down", "text": "No sbxw daemon at 127.0.0.1:7681. Start it with `sbxw up`; retrying." } }
}
```

- `daemon`: what each route answers, by the key the screen reads. Today
  `sandboxes` (`GET /api/sandboxes`). A later screen adds its key (`threads`,
  `plans`, ...); it reaches the screen as `data.<key>` unchanged.
- `app` (all optional): the core's state at start. `open` puts sandboxes in
  panes (no terminal: a fixture has none); `connection` shows another state
  than "up".
- A fixture is also a fake daemon: pressing Stop in a fixture run changes the
  fixture's copy in memory, so scripts can press buttons.
- `cargo test` checks every fixture parses and every built-in screen renders
  against each of its fixtures without an error.

Fixtures: one folder per screen or feature under `desktop/fixtures/`
(`shell/` for whole-window states). `app` also takes `modal`, `panels`,
`jarvis_open`, `attention` (panes that want you) and `tabs` (start in the
Tabs view); see `src/fixture.rs`, `AppInit`. Data beside fixtures (a
terminal sample, shared test cases ending in `-cases.json`) is not one.

## Scripts: pressing things

Rune replays a JSON script on the virtual clock (`--script s.json`):

```json
{"events": [
  {"t": 0.3, "type": "tap", "key": "row-docs"},
  {"t": 0.6, "type": "tap", "key": "pager-per"},
  {"t": 0.8, "type": "tap", "key": "pager-per-2"},
  {"t": 1.0, "type": "type", "text": "echo hi", "every": 0.02},
  {"t": 1.4, "type": "key", "name": "Enter"},
  {"t": 1.5, "type": "scroll", "x": 180, "y": 400, "dy": -600},
  {"t": 2.0, "type": "mark", "name": "end"}
]}
```

- `tap` by **key**: the keys in `--tree` (`elements[].key`). Screens' keys are
  their `key` prop or `<on>-<arg>` (`stop-docs`, `row-docs`); menus are
  `<id>`, `<id>-list`, `<id>-<item>` (see `docs/screens.md`). The core's own:
  `top-bar`, `sidebar`, `rail` and its entries (`rail-requests`,
  `rail-network`, `rail-leads`, `jarvis-toggle`, `rail-setup`), `pager`,
  `page-N`, `pager-view-tabs`, `pager-view-grid`, `pager-per`, `pane-N`,
  `pane-N-bar`, `pane-N-more` (its menu: `pane-N-redraw`, the moves), `pane-N-close`, `pane-N-mode-agent`,
  `pane-N-mode-bash`, `terminal-N`, `grid-N`, `notice`, `modal`.
- Every key a script names must exist on the **first frame**. In a run
  against a daemon the app waits up to 1.5 s for the first list before that
  frame, so rows are there.
- `type` sends each character as typed. A `key` event with `"shift": true`
  only sets the modifier (`"a"` with shift still types `a`): name the
  character (`"A"`) instead.
- `ime` (`preedit` with `cursor`, then `commit`) is a dead key or an input method: it goes to the focused pane.
- Other events: `down`, `up`, `drag`, `double-click`, `key` with `ctrl`,
  `alt`, `cmd`, `paste`, `fling`, `resize` (`dw`, `dh`, `dur`). Rune's
  README ("Agent tooling") has the full list.
- Marks the app itself acts on:
  - `hold:<ms>`: wait that long in **real** time, taking in what arrives
    from the daemon and the screen watcher. The virtual clock does not wait
    for a stop to finish or a file to be edited; a hold does.
    `demo-reload.sh` watches the app log for `hold <ms> ms` to know when to
    edit the file.
  - `screen:<name>=<path>`: load that file as that screen now, through the
    same reload code as an edit.
  - `wait:<key>[:<ms>]` and `wait-gone:<key>[:<ms>]`: wait in real time until
    an element of that key is drawn (or gone), at most 10 s by default; prefer
    them to a fixed hold before tapping what the daemon's answer draws.
  - Any other name (`end`) is just a time: `--at mark:end+0.5`.
- Headless runs also wait (real time) for what the app started itself: a
  terminal's echo (up to 1.5 s a frame, then 100 ms of quiet), and a stop or
  other background job (up to 1.5 s).

## What to look at

- `--snap out.png --at T`: one PNG (`--size WxH`, `--scale S`).
- `--tree tree.json`: every element with key, role, label, text, rect,
  colours, hover state, plus the accessibility tree and `warnings`. The
  terminal's lines are not in it: add `--dump-text file` (the focused
  terminal's size and text, rewritten when it changes).
- `--strip strip.png --start T --frames N --every K --cols C --crop x,y,w,h`:
  frames side by side from one run (how the demos show a sequence).
- `--chrome`: paints macOS's three window buttons on the snapshot and prints
  `rune: chrome: traffic lights at [...], N overlapping elements`. The
  headless run always reserves their room, on every OS; a Linux or Windows
  window reserves none.
- The app's log (beside the PNG): `screen X loaded from ...`, `intent from X:
  ...`, `list: NAME is now STATUS`, `hold ...`, daemon connection lines.

## The stand-in daemon

`shot.sh` and the demos start `desktop/src/bin/standin.rs` on a free port
unless `SBXW_DAEMON` and `SBXW_TOKEN` name a real daemon (then
`SBXW_SANDBOX=<name>` picks the terminal's sandbox). It serves the routes the
app covers (`desktop/docs/daemon-api.md`) from
`fixtures/sandboxes/basic.json`, with a local bash for every terminal.
`--change SECS:NAME=STATUS` (on `start_daemon` in a script) changes a
sandbox behind the app's back.

Against the real daemon on a machine with sbx:

```sh
SBXW_DAEMON=127.0.0.1:7681 SBXW_TOKEN=$(cat ~/.sbxw/run/ui-token) SBXW_SANDBOX=<name> desktop/scripts/shot.sh
```

## Tests

### Running them

`scripts/run-suite.sh <suite> [filter...]` is the one place that knows the
test commands (run it from anywhere in the checkout). Do not copy the
commands below into other docs, scripts or CI: call the script.

**A thread runs only the tests of what it touched, with a filter; never a
whole suite.** The whole battery (`scripts/run-suite.sh all`) runs once, on
the plan's CI branch, through the test queue. One heavy job (a build, a test
run, clippy) at a time, and none while the lead says the CI is running: a
battery run beside threads' builds is what made tests fail with no code at
fault (2026-12-10: four of five merges had such a failure).

**The heavy-job lock.** In a sandbox, one heavy job at a time is enforced
for what goes through the script and the queue:

| Covered | How |
|---|---|
| a test queue battery (CI, `run_tests`) | the queue's run script holds `~/.sbxw/tests/queue.lock` for the run |
| `scripts/run-suite.sh`, any suite, filtered or not | takes the same lock for its whole run. Under the queue's run it does not wait for its own parent: it sees `SBXW_HEAVY_LOCK_HELD`, or, from a queue script of an older daemon, the lock's file it inherited open (fd 9), and locks that |
| two sandboxes' batteries | only with `test_queue = "per_machine"` in the daemon's `sbxw.toml`: then one job at a time on the machine, the oldest queued first. The default, `per_sandbox`, runs one per sandbox |
| a bare `cargo build`, `cargo test` or `cargo clippy` | not covered: it takes no lock and nobody sees it. Run tests through the script |

A run that finds the lock taken prints `run-suite: waiting for the heavy-job
lock, held by <who>` on stderr, again every minute, and gives up after 30
minutes (`RUN_SUITE_LOCK_WAIT`, seconds) with exit code 75: nothing ran, run
it again later (1 is a test failure, 2 a usage error). `RUN_SUITE_NO_LOCK=1`
runs without the lock, for a person who knows nothing else runs. Under the
queue (`SBXW_TEST_SUITE` set) it never exits 75, which the queue would store
as a failed test and retry: it runs without the lock and says so, as the
queue's script does after its own 15 minutes. A queue job
waiting for the machine stays `queued`, and `list_tests` says why in its
`waiting` field.

Picking a filter. For `crates` and `desktop`, a filter is part of a test's
full name, as cargo prints it (`module::path::test_name`): a test runs when
its name contains any of the filters. Take the module of the file you
changed (`desktop/src/shell/resize_tests.rs` is `shell::resize_tests`,
`crates/daemon/src/svc/plans_ci_tests.rs` is `svc::plans::ci_tests`), and
the module of each test that calls what you changed (`git grep -l` the
function). For `js`, a filter is part of a test file's name
(`markdown` runs `tests/js/*markdown*.test.mjs`). Two examples:

```sh
scripts/run-suite.sh desktop shell::resize_tests feat::board   # a change to the terminals' resize and to the Board
scripts/run-suite.sh crates svc::plans::ci_tests provision      # a change to the CI merge and to provisioning
```

A filtered run says so in its header and its summary line
(`suite desktop: PASS (12 passed, 0 failed, 0 quarantined, filtered by
shell::resize_tests) 41s`), so it is never read as a full run, and it fails
when no test matched (a typo). `all` takes no filter.

| Suite | What it runs | Notes |
|---|---|---|
| `crates` | `CARGO_PROFILE_DEV_DEBUG=0 cargo test -p sbxw-core -p sbxw-daemon -p sbxw-sbx -p sbxw` | includes the web matcher's shared cases (`the_web_matcher_passes_the_shared_cases`, needs `node`) |
| `js` | `node --test tests/js/*.test.mjs` | the web UI, the relay and hook scripts, the scripts themselves |
| `desktop` | in `desktop/`: `CARGO_PROFILE_DEV_DEBUG=0 cargo test -j4 --no-fail-fast` | the lib tests, then `desktop/tests/*` (real stand-in process, pump, memory). `--no-fail-fast`: without it one failing lib test makes cargo skip `desktop/tests/*` |
| `all` | the three, one after the other | none is skipped because another failed |

**Why these settings** (measured 2026-12-07 in the sandbox, 10 cores, 11 GB,
one other build beside most runs; times vary by about 15 % with the load):

| Setting | Before | After | Why |
|---|---|---|---|
| `[profile.dev.package."*"] opt-level = 3` in `desktop/Cargo.toml` | desktop tests 342 s (lib 315 s) | 76 to 124 s (lib 64 to 110 s) | Rune's layout and text shaping and the Luau VM ran at -O0; the app's own crate stays at opt-level 0, so its rebuild per branch is no slower. opt-level 2 was tried: tests 67 to 84 s, the same within the noise, and its cold build longer (438 s against 390 s), so 3 |
| desktop build `-j4` (was `-j1`) | app build 124 s, peak 0.80 GB | 74 s, peak 1.25 GB | `-j2` 88 s, 1.09 GB; `-j8` 82 s, 2.0 GB, and under 4 GB left free with another build beside it. `-j4` is the fastest that leaves over 4 GB free on 11 GB while a thread builds beside it. Nothing recorded why it was `-j1` |
| `test = false` on the four `[[bin]]`, `doctest = false` on the lib | app build at `-j4` 46 to 59 s (`-j1` 124 s) | 40 to 41 s (`-j1` 84 s) | the binaries hold no test and the lib's doc fences are text, json or lua: five harnesses that ran 0 tests. The binaries are still built for `desktop/tests/*` |
| `CARGO_PROFILE_DEV_DEBUG=0` for the crates | crates suite 103 to 107 s (build 61 to 64 s), target 2.0 GB | 88 to 91 s (build 47 s), 0.83 GB | as the desktop already did. A panic still names its file and line; a backtrace loses its line numbers |

Whole desktop suite: 457 s (build 115 s at `-j1`, tests 342 s) before, 135 s
(build 39 s, tests 96 s) after, 1042 tests passed in both. Expected battery:
crates about 90 s, js about 8 s, desktop about 135 s, so about 4 minutes
against 490 to 600 s. Cost: the dependencies of the desktop are rebuilt once
at opt-level 3 (about 6.5 min cold at `-j4`) and those of the crates once
without debug info (about 1 min), then they stay in the target directory
until `Cargo.lock` or the toolchain changes.

**Bounds of a run.** The js suite runs with `--test-timeout=60000` and is
stopped after `RUN_SUITE_JS_LIMIT` seconds (300; it takes under 10): a suite
over it fails and the next one runs. A file whose failed test left a server
open waits for it up to that limit (a full disk once hung the suite for 20
minutes that way). It does not run with `--test-force-exit`: that flag ends
a file's process while the file's last results are still on their way to
the runner (the child's stdout is a socket, written asynchronously), and the
file passed with fewer tests and no failure.

**No test lost.** Each test file must report every test it ran:
`scripts/js-ledger.mjs`, a second reporter, counts the results each file
sent against the file's own summary, which comes last. A file cut short
fails the suite, though node reported no failure, with a line such as
`run-suite: tests/js/x.test.mjs was cut short: 19 tests reported, 6 missing
of 25; its report ended before its summary` (the count comes from running
that file once more alone). That summary per file came in node 22.10.0: on
an older node the suite fails with one line saying so. The cargo suites need no such check: libtest
writes its results synchronously, and a test binary only exits early with
status 0 if the code under test calls `std::process::exit(0)` (only
`/api/shutdown` does, and no test reaches it).

Each suite gets its own `TMPDIR`, removed after
it; a suite that left an `sbxw-*` entry there fails with the names. A test
removes what it makes: `tempDir(prefix)` from `tests/js/temp.mjs` in JS,
`tempfile` or `test_support::TempPath` (the desktop) in Rust, never a bare
`std::env::temp_dir().join(..)` left behind. With `SBXW_TEST_TARGET` set (the
test queue), cargo builds without incremental data.

It exits non-zero on any failure and ends with one line per suite
(`suite crates: PASS (n passed, n failed, n quarantined) 41s`), so the counts
are always current: this page keeps none. Not run by it: Jarvis's MCP server
(`node scripts/test-config-mcp.mjs`, by hand) and the web UI smoke
(`scripts/ui-smoke.sh`, by hand, needs Playwright).


**Which tests failed.** Under the test queue, `SBXW_TEST_FAILURES` names a
file (docs/threads-and-lead.md, "Which tests failed"). The script writes one
JSON line per failing test there, `{"suite", "name", "files"}`, through
`scripts/test-failures.mjs`: for `crates` and `desktop`, each test cargo
reported as FAILED, with its full name and the file its panic line names
(`panicked at src/shell/layout_tests.rs:778:5`, made repository-relative;
none when the file is not in the repository); for `js`, each failing test's
name and its test file (written by the ledger reporter: a third reporter
makes node warn, which changes the output). Quarantined tests are not
listed. Unset, nothing is written and the output is the same. Any project's
test command may follow the same convention.

**Run alone.** Each of those lines says `"runs_alone": true`: the script can
run that test alone (a cargo test always; a js test when its file is known).
After a batch's battery fails, the queue may run the same command once more
with `SBXW_TEST_ONLY`, a file of such lines (docs/threads-and-lead.md, "Run
alone, for a batch"). The script then runs only those tests, each alone, one
process each, no retry: `crates` and `desktop` with the suite's own cargo
command and `-- --exact <name>`; `js` with node's `--test-name-pattern` (the
name, every regex character escaped) on the test's own file, which must be a
file of `tests/js`. Names are passed as arguments, never through a shell. It
writes one line per test to `SBXW_TEST_ALONE`, `{"suite", "name",
"outcome"}`: `passed` or `failed` only when exactly that one test ran (a name
two test binaries share, or a js subtest whose parent does not match, runs
none or two: `not_run`); `timed_out` past `RUN_SUITE_ALONE_LIMIT` seconds
(default 300); `not_run` for anything it cannot run alone. The whole rerun
ends within `SBXW_TEST_ALONE_LIMIT` seconds: a test it has no time left for
is `not_run`. A test that passes alone is possibly flaky, or fails only
beside another change: say so, never hide it.

**Quarantine.** `tests/quarantine.txt` lists tests the blocking run skips
(`suite | full test name | ticket | date`; the file explains the format). The
script prints each one it skips. A line without a ticket reference is an
error and the run does not start. It is empty: quarantine a test only with
evidence that it is flaky or broken, and fix or delete it by its ticket.

**Where the build goes.** The script uses `$SBXW_TEST_TARGET` as the cargo
target directory when set (`crates` and `desktop` keep a subdirectory each),
else `target/run-suite` under the checkout. For any other cargo command a
thread sets `CARGO_TARGET_DIR=$PWD/target`, a git-ignored directory of its own
worktree, and deletes it when done. A scratch copy of the sources (a mutation
check) gets a target dir of its own: two copies of one package in one target
dir share artifact names, and cargo then runs the other copy's binary.

**CI.** `.github/workflows/test.yml` calls the script: `crates` and `js` on
every push to main and every pull request, `desktop` on pushes to main only
(the longest build; it needs the packages named at the top of this page).

Measured 2026-11-18 in the sandbox (10 cores, 11 GB, other sessions building: load
average 4 to 9), `CARGO_PROFILE_DEV_DEBUG=0` for the desktop, the default for
the crates; tests only, the build excluded:

| Suite | Wall time (parallel) | Serial sum | Slowest |
|---|---|---|---|
| Desktop lib | 41 to 44 s (was 72 to 82 s) | about 210 s | the modal rule's three tests (60 s together), the configure panels (19 s), the gate matrix (11 s), the usage-bar fit (10 s) |
| Desktop `tests/` | 7 s | 7 s | `tests/link.rs` (real restarts) |
| Daemon | 11.6 s (was 90 s) | 40 s (was 225 s) | `no_stats_are_read_while_nobody_listens` (11.5 s: the stats ticker on the real clock) |
| Core, sbx, cli | 0.5 s, 0.1 s, 1 s | | |
| Every demo script, one after the other | about 36 min | | `demo-files`, `demo-setup.sh window`, `demo-relay`, `demo-browser` (each mark is its own run, replaying the script from the start) |

### Waiting on real time

A test that waits for something real (a read from a fixture daemon, a thread,
a child process, a file watcher) waits **for a condition, with a bound**,
never for a fixed delay. A delay long enough on a quiet machine is too short
on a loaded one: several batteries failed that way on 2026-11-30, with no
code at fault. The bound only stops a hang: make it seconds, not
milliseconds, and on timeout fail with what was last seen. The two patterns
to copy:

- `run_real_until` in `desktop/src/shell/statusbar/git_tests.rs`: frames the
  window until `done` holds or `READ_BOUND` (20 s) of real time passes, and
  returns whether it held.
- `until` in `crates/daemon/src/svc/plans_ci_tests.rs`: polls the plan's merge
  state every 25 ms, at most 800 times (20 s), then panics with the state it
  saw.

Better still, no real time at all: wait for the event or the mark (`wait:` in
scripts, a channel); move a clock the test owns (the hover zones'
`screen::advance_zone_clock`); set file times (`File::set_modified`) instead
of waiting for a second to pass; let a fake `sbx` answer what the code waits
for (`testing::sbx_answer_booting`).

### Writing one

**The policy** (the person's, 2026-11-30): before testing something, look
whether a test already does it. If none does, add the case to the closest
existing test. A new test is the exception, and its author says why no
existing test could take the case. Why: the suites grew to about 1550 Rust
tests in `crates/`, 1110 in the desktop lib and 480 JS tests, mostly one or
more new tests per piece of work, and the battery takes 5 to 10 minutes on a
quiet machine. Fewer, broader tests, each building one window or one daemon
and checking several cases, are the goal.

**1. Is the case already covered?** Search by the behaviour's words, then by
the intent, route or function it goes through. Rust tests live in
`*_tests.rs` and `tests.rs` files, in a `mod tests` at the end of a source
file and in `desktop/tests/`; JS tests in `tests/js/`. From the repository
root:

```sh
git grep -n -E "fn [a-z0-9_]*branch[a-z0-9_]*\(" -- crates desktop   # test names with a word
git grep -n -l "files_open" -- crates desktop tests                   # what calls an intent or function
git grep -n -E "^\s*test\('[^']*lead" -- tests/js                     # JS test names
CARGO_TARGET_DIR=$PWD/target cargo test -p sbxw-core -- --list 2>/dev/null | grep lead_context
CARGO_TARGET_DIR=$PWD/target/desktop CARGO_PROFILE_DEV_DEBUG=0 cargo test -j4 --manifest-path desktop/Cargo.toml --lib -- --list 2>/dev/null | grep statusbar::git
```

The two `--list` commands build the tests first (a minute or more cold).
"What they cover" below names each area's tests. Read the test you find: its
assertions, not its name, say what it covers.

**2. Add the case to the nearest test.** Nearest means, in this order: the
same feature, then the same fixture or rig (the same window, the same
in-process daemon from `app()`, the same fake `sbx`), then the same file. The
case goes in as:

- a row of its table of cases;
- a step of its sequence;
- an entry of its fixture or of a shared case file (`*-cases.json`,
  `host/exec_fs.rs`'s `both()`): never a second copy of a list that exists.

Two tests to take as the model:

- **A table:** `every_tab_like_control_changes_what_is_drawn` in
  `desktop/tests/tab_presses.rs`. Each row is `(fixture, intents that open
  the screen, keys to press)`; a new screen's tabs are one more row. The test
  collects every failing row in `bad` and reports them together, so one
  broken screen does not hide another.
- **A sequence:** `each_view_has_its_rule_and_the_focus_moves_it` in
  `desktop/src/shell/statusbar/git_tests.rs`. One window; each step moves the
  focus (`point`) or changes the data, runs the clock (`run`) and checks what
  the bar shows. A new rule for a view is three lines at the end: change the
  state, `run`, `assert_eq!`.

Give each new assertion a message naming its case, so a failure in a long
test still says which case broke. Rename the test when its name no longer
says what it covers.

**3. When a new test is legitimate.** Only when one of these holds:

- The rig cannot be shared: the case needs another process, fixture or setup,
  and putting it in the existing test would change what that test's other
  cases see (a real stand-in process rather than an in-process app, a release
  build, its own allocator, a process-wide lock held throughout).
- The case must fail on its own to be diagnosable: a failure would stop the
  existing test before cases that guard unrelated rules (a hang, a panic in
  setup). A table that collects its failures, like `tab_presses`, does not
  qualify.
- The nearest test would become too slow or too long to read: the case adds
  seconds of its own real waiting, or the test would pass about 100 lines or
  start checking a second feature.
- No test of that feature or rig exists yet.

Not reasons: it reads better apart, the nearest test is another thread's, it
was quicker to write.

**4. The justification.** One line per new test, in two places that are the
same text:

- the message of the commit that adds the test:
  `New test <name>: <why no existing test could take this case>`;
- the thread's report to the lead (its done summary), or the pull request's
  description for a person's work.

The reason names the criterion of point 3 and the nearest test considered,
for example `New test pills_alloc: needs the counting allocator in its own
binary, which tests/pills_alloc.rs is and terminal's tests are not`. It goes
in the commit, not in a comment above the test: the comment above says what
the test protects, which stays true; the justification is a review decision,
read once, and `git log -S<name>` finds it again. A case added to an existing
test needs no line.

The rest still holds for every test, new or extended:

- **It names the behaviour or the rule it protects**, in its name and in a
  line above it ("Rule (docs/security.md): ...", "Design rule (the user's):
  ..."), so the next cleanup can tell what it guards.
- Check that it fails when the rule breaks: break the code by hand in a
  scratch copy and run it. A test no sensible break can fail protects
  nothing.
- No fixed delay and no wall-clock bound on what it checks: see "Waiting on
  real time" above.
- Process-wide state (`surface::FOCUSED`, the network panel's `DISMISS`
  queue) is shared by tests running in parallel: hold a test lock, or retry a
  set-and-check, and say why.

**5. What the reviewer checks** (the lead, or a person). List every test the
branch adds (the `#[test]` or `#[tokio::test]` attribute, or a JS `test(`,
with the line after it, which is the Rust test's name), then the
justifications:

```sh
git diff -U0 main...sbxw/<name> | awk '/^\+\+\+ /{f=substr($2,3)} /^\+[[:space:]]*(#\[(tokio::)?test|test\()/{getline n; print f": "$0" "n}'
git log --format=%B main..sbxw/<name> | grep '^New test '
```

Each test of the first list has its line in the second (and in the report),
and the reason meets point 3. A test without one, or with a reason that does
not, goes back to the thread: fold it into the nearest test, or give the
line.

### What they cover

- `luau`: sandbox limits (no io/os/require, read-only globals and theme,
  memory cap, instruction budget on load, render and actions, element count),
  every prop checked, every element, prop and example of `docs/screens.md`
  present and rendering.
- `intent`: the registry parses known intents and refuses the whole batch on
  anything else; every intent documented.
- `screen`: the override file wins, reloads with state kept, a broken edit
  keeps the last good view, deleting it restores the built-in (a real
  watcher thread on real files); refused intents are shown, not run;
  built-ins render against every fixture.
- `shell::gate_tests`: the keyboard gate, layer by layer. Under the core
  dialog, a modal, an overlay, Jarvis's proposal and the palette, no key,
  chord, input-method text, paste, Ctrl/Cmd+V, wheel or press reaches a
  terminal (one predicate, `App::panes_covered`, for the window's path and
  the grid's); a menu and a focused surface keep the keyboard; the OSC 52
  card is never accepted by a key; Jarvis's scrim holds the panes and gives
  the keyboard back; the typed yes still works; a drop on a covered pane
  starts nothing; an overlay under the proposal takes no key or file for a
  terminal or an upload.
- `theme`: every colour token equals `assets/app.css`'s.
- `client`: SSE parsing, unknown sandbox fields kept, readable reasons.
- `tests/link.rs` (real stand-in process): a change behind the app reaches
  the list; a restarted daemon with a new token in the token file is found
  again; no daemon gives the one-line message.
- `tests/pump.rs`: key-to-echo through the terminal socket thread against an
  in-process echo server, idle wake-ups, close on drop; the latency budget is
  checked in a release build (`cargo test --release --test pump --
  --nocapture` prints the numbers).
- `terminal`: key bytes, mouse reports, OSC 8 and OSC 52, bracketed paste,
  reconnects. Keyword pills: the matcher, emphasis-core's shared cases
  (`fixtures/emphasis/emphasis-cases.json`, a copy of
  `crates/core/testdata/`), pills over exactly their cells, copy and
  selection unchanged, the switch, contrast; `tests/pills_alloc.rs` proves a
  frame without markers allocates nothing.
- `shell::layout_tests`: pages, tiling, Tabs then Grid, the team leads view,
  the mode switch; `modal_content_stays_inside_the_modal_in_every_*` (modal
  fixtures, Setup sections, create dialogs) checks every modal at 420 and
  1284 pt.

## Performance

`desktop/scripts/perf.sh` builds the release binary and runs one script
headless against the stand-in with realistic sizes
(`scripts/perf-fixture.py`, generated on each run: 11 sandboxes, 200
commits with their details, a 3,000-entry folder, 113 requests). It prints,
per step (open Commits, expand a commit, its diff, a filter keystroke,
Files, a folder, hovering):

- the app's own probes (`SBXW_DESKTOP_PERF=1`, also usable on a real run:
  each Luau render, the data pushed to the screens and how many rendered,
  the core's view, each daemon request, off the UI thread);
- Rune's split of each input, input to present (`RUNE_PERF=1`, through
  `scripts/perf-collector.py`, a local OTLP/JSON collector): handler, view,
  commit, layout, text, paint, apply, and the node count.

It exits 1 when an input takes over `PERF_BUDGET_MS` (160 ms: ten frames, a
regression check on a loaded machine, not a benchmark) or a data push
renders more than the screens drawn. `src/perf.rs` says what the probes
cost when off (one cached flag). Numbers and causes: the checkout's
`.sbxw-artifacts/desktop/PERF.md`.

## Measuring a run: CPU and memory

`desktop/scripts/measure.sh` says, in one run, what the app costs idle and
under terminal output, and what its memory holds. It builds the release
binary with the counters on (`SBXW_DESKTOP_PERF=counts`, `src/perf.rs`)
and asks for the memory report after each scenario (`SBXW_DESKTOP_MEM=1`,
`MEM_GC=1`). Scenarios, `MEASURE_SECS` (30) each: idle; idle with an
overlay over the panes; heavy output in a pane shown; the same on a hidden
page; headless only, a burst of 100 session events from the stand-in.

- On the Mac it runs the real app in its window against the real daemon and
  says what to do at each step (quit sbxw first; about 4 minutes). It records
  the system's footprint (`footprint`, `vmmap --summary`) after each
  scenario, since the app's own RSS misses GPU and compressed memory.
- Elsewhere (or `MEASURE_HEADLESS=1`) it scripts the same against the
  stand-in. Headless numbers (software renderer, a virtual frame clock, no
  cursor blink) show that the probes work, not what the Mac pays. A
  headless frame waits for a terminal's output to settle (up to 1.5 s), so
  the two output scenarios take about 10 minutes of wall time each and the
  whole run about an hour; `MEASURE_OUTPUT_SECS=2` shortens them.
- Out: `$SBXW_SHOTS/measure/measure.txt`, to paste back: per scenario the
  seconds, the app's CPU percent of one core, each counter per second, reads
  and renders by key, the memory report, the layout (version, pane area,
  panes, pages, columns). `measure-summary.py --parse` reads it back and
  exits 1 when a scenario lacks its numbers.
- The counters, once a second in the log (`perf: counts t=<s> cpu_ms=<ms>
  ...`): polls, views, panel builds, pushes (their time, their bytes, and
  those only a terminal asked for), full screen-data builds and those for a
  feature's handler, Luau renders (by screen), terminal rows built for shown
  and hidden panes, hidden panes' changes, socket messages, blinks (and under
  a cover), watcher wake-ups, stream events (by name), data reads (by key).
  `SBXW_DESKTOP_PERF=1` keeps them too, with a log line per event. Off, each
  probe is one cached load (`shell/perf_tests.rs` checks that nothing is
  counted). In a real run, `SBXW_DESKTOP_PERF_MARKS=<file>` takes `perf:` and
  `mem:` labels written there, as a headless script's marks.
- The table of the audits' findings and what measures each:
  `.sbxw-artifacts/desktop/PERF.md`, "Measuring the audits' findings".

## Memory

`desktop/scripts/memory.sh` (Linux or macOS, one command) builds the
release binary and runs a fixed scenario headless against the stand-in: 12
running sandboxes, 8 terminals over 3 pages each fed 30,000 lines of
agent-like output (`scripts/memory-output.py`: colours, wide characters,
redraws), every rail overlay and panel opened once, a commit's diff, the
3,000-entry folder, 4 pictures previewed; then everything closed, an idle
period, and 200 open/close cycles (an overlay, a panel, a terminal pane,
the explorer with pictures). A `mem:<label>` mark in a script logs the
report (`src/shell/memory.rs`): resident size, the heap's live bytes and
each owner (every terminal's grid, each Luau VM, element trees, data,
pictures, surfaces). `scripts/memory-summary.py` prints the table.

- `SBXW_DESKTOP_MEM=1` (set by the script) makes the binary's allocator
  count (`src/mem.rs`); off, it costs one relaxed load per allocation.
- It exits 1 over the heap ceiling (`MEM_HEAP_CEILING_MB`, 420), the RSS
  ceiling (`MEM_CEILING_MB`, 1000) or a growth over the cycles
  (`MEM_LEAK_MB`, 10).
- `SBXW_DESKTOP_TRIM=0` turns off handing freed memory back to the system,
  to compare; `MEM_GC=1` and `MEM_TRIM=1` add what a full Luau collection
  and a trim would leave.
- `tests/memory.rs` (the app's counting allocator in its own binary): a
  terminal's history stays within its width's cost, a narrowed terminal's
  rows are compacted, `terminal_scrollback` bounds the history; `cargo test
  --release --test memory -- --ignored --nocapture costs` times a scroll
  through 10,000 lines, a compaction and a full screen of pills.

Numbers and causes: the checkout's `.sbxw-artifacts/desktop/MEMORY.md`.

## A freeze on the Mac

When the app stops answering on the Mac, these steps say where its UI
thread stands. The case they were written for (2026-12-09): a page window
holding terminals put in full screen, then the whole app froze. It does not
reproduce headless, since no headless run has AppKit's full-screen Space and
its animation, the Metal layer's drawables or the windows' occlusion. Ranked
suspects and what was ruled out: the main checkout's
`.sbxw-artifacts/desktop/window-freeze.md`.

1. Start the app from a terminal with the hang watch on, keeping its log:

   ```bash
   SBXW_DESKTOP_HANG=1 ~/Applications/sbxw.app/Contents/MacOS/sbxw 2>&1 | tee ~/sbxw-desktop.log
   ```

   From source: `cd desktop && SBXW_DESKTOP_HANG=1 cargo run --release 2>&1 | tee ~/sbxw-desktop.log`.
   The log's first `hang:` line gives the app's pid.
2. Do what froze it. When the UI thread has answered nothing for 3 s
   (`SBXW_DESKTOP_HANG=<seconds>`, 2 to 60, sets another limit), the log
   gets `hang:` lines: how long, then the UI thread's last 64 steps, oldest
   first, each with how long ago. Steps: each window's turn in and out, its
   view, a page window's size, focus and visibility, the main window's
   visibility, a full screen asked, a window opened, focused or closed.
   - A `turn in` with no `turn out` after it names the window whose turn
     it is stuck in. Its `view` as the last step means it stopped after the
     view: layout, drawing or presenting (the Metal layer).
   - Then `hang: the app's sample (...): <path>`: every thread's stack over
     3 s, taken with `/usr/bin/sample`. The main thread is the UI thread.
   - `hang: the UI thread answered again after N s` if it comes back.
3. Before quitting it, three checks; note what each did:
   - CPU: Activity Monitor, or `top -l 2 -pid <pid> -stats pid,cpu`. Near
     0 % is a wait (a lock, a drawable); near 100 % is a loop.
   - Switch to the desktop Space that holds the main window (Ctrl+Left, or
     Mission Control). If the app answers again, a hidden window was most
     likely waiting to draw.
   - Leave full screen (the green button, Ctrl+Cmd+F) if the window still
     takes it.
4. Without the watch, take the stack by hand while it is frozen:
   `sample <pid> 5 -file ~/sbxw-hang.txt`. The pid:
   `pgrep -f sbxw.app/Contents/MacOS/sbxw` (not `sample sbxw`: the daemon
   has that name too).
5. Send the `hang:` lines and the sample file. The main thread's deepest
   frames say what it waits on: `-[CAMetalLayer nextDrawable]` is a
   drawable that never came back.
6. Try once more with the main window minimized first, or on another
   display. If that does not freeze, it points at the main window drawing
   while hidden.

Off (the default), a step costs one load of a cached flag and formats
nothing. On, a thread wakes the main window whenever the UI thread has been
quiet for a second: an idle app answers that wake, and only a wake left
unanswered is a stall. So the main window runs a turn about once a second.
`src/windows/stall.rs` and its test.

## Jarvis

- `scripts/screen.sh jarvis <fixture>`: the panel alone (`fixtures/jarvis/`).
- `scripts/shot.sh out.png --fixture fixtures/jarvis/proposal-high.json [--script scripts/headless/jarvis-yes-then-click.json]`: the whole window with the core's dialog.
- `scripts/demo-jarvis.sh`: end to end against the stand-in's scripted Jarvis (start, message, typed yes on low risk, yes then click on high risk, a screen change hot reloaded). Shots in `shots/jarvis/`.
- Push-to-talk: `SBXW_DESKTOP_FAKE_AUDIO=1`, stand-in `--voice "text"`, `scripts/headless/jarvis-ptt.json` (F8 `key` then `key-up`).
- See `JARVIS.md`.
