#!/usr/bin/env bash
# The one place that knows this repository's test commands.
#
#   scripts/run-suite.sh crates|js|desktop|all
#   scripts/run-suite.sh crates|js|desktop FILTER...
#
#   crates   CARGO_PROFILE_DEV_DEBUG=0 cargo test -p sbxw-core -p sbxw-daemon
#            -p sbxw-sbx -p sbxw
#   js       node --test --test-reporter=spec tests/js/*.test.mjs (node 22.10 or
#            later: an older node's output cannot be counted, or sends no
#            summary per file, a failure); a
#            file that reported fewer tests than it ran fails the suite
#   desktop  (in desktop/) CARGO_PROFILE_DEV_DEBUG=0 cargo test -j4 --no-fail-fast
#            (--no-fail-fast: without it a failing lib test makes cargo skip
#            desktop/tests/*, which once hid failures)
#   all      the three, one after the other, none skipped because another failed
#
# FILTER (not with all): only the matching tests of that suite. For crates
# and desktop, cargo's test name filters (a test runs when its full name,
# `shell::resize_tests::...`, contains one of them); for js, test file names
# (`markdown` runs tests/js/*markdown*.test.mjs). A filtered run says so in
# its header and its summary line (`..., filtered by <filters>`), so it is
# never mistaken for a full one, and fails when no test matched. A thread
# runs only filtered suites; the whole battery runs on the plan's CI branch.
#
# Why these settings (measured 2026-12-07, 10 cores, 11 GB; details in
# desktop/docs/testing.md, "Running them"):
# - no debug info: the crates suite took 103 to 107 s with it (build 61 to
#   64 s, 2.0 GB of target), 88 to 91 s without (build 47 s, 0.83 GB). A
#   panic still names its file and line; only a backtrace loses its lines.
# - desktop -j4: the app's build peaks at 1.25 GB at -j4 (74 s), 0.80 GB at
#   -j1 (124 s), 2.0 GB at -j8 (82 s, under 4 GB left free beside another
#   build). -j4 is the fastest that leaves over 4 GB free while a thread
#   builds beside it. Nothing recorded why it was -j1 before.
# - desktop/Cargo.toml builds the dependencies at opt-level 3 (the lib tests
#   315 s to about 85 s) and has no test harness on the binaries nor
#   doc-tests (all empty). The desktop suite went from 457 s (build 115 s,
#   tests 342 s) to 135 s (build 39 s, tests 96 s).
#
# SBXW_TEST_TARGET: the cargo target directory (crates and desktop keep a
# subdirectory each: two packages of one name must not share one). Unset, a
# git-ignored directory under this checkout (target/run-suite). Set (the test
# queue's runs), cargo builds without incremental data unless
# CARGO_INCREMENTAL says otherwise: every run there is a new commit, and the
# data cost 2.7 GB for the crates alone and grew with every commit, for
# 30 s saved on a run after a one-line change (measured 2026-12-02).
#
# The js suite is bounded: one test at most 60 s (--test-timeout), and the
# whole suite at most RUN_SUITE_JS_LIMIT seconds (default 300; it normally
# takes under 10 s): a suite over it is stopped and fails, and the next suite
# runs. A file whose failed test left a server open waits for it, up to that
# limit (a full disk once did that for 20 minutes). Not --test-force-exit:
# it ends a file's process while its last results are still on their way
# to the runner, and the file passed with fewer tests (seen 2026-12-04).
#
# Every file must report all its tests: scripts/js-ledger.mjs, a second
# reporter, counts what each file reported against the file's own summary,
# and the suite fails, naming the file and how many tests are missing, when
# one was cut short.
#
# Each suite runs with its own temp dir (TMPDIR), removed after it. A suite
# that left an `sbxw-*` entry there fails, with the names: a test removes
# the temp folders it makes (tests/js/temp.mjs; in Rust tempfile, or
# desktop/src/test_support.rs's TempPath).
#
# The heavy-job lock: one heavy job at a time in a sandbox (a test battery
# of the queue, or a run of this script), so tests that depend on timing do
# not fail falsely beside another build. A run takes $HOME/.sbxw/tests/
# queue.lock, the test queue's own lock, for its whole length, and writes
# who it is beside it (queue.lock.holder). It never waits for its own
# parent: not when SBXW_HEAVY_LOCK_HELD names that lock (the queue's script
# sets it for the command it runs), nor when the lock's file is open in
# this process, inherited from the queue's script (of any version, which
# keeps it open on fd 9): it locks that same open file, at once when the
# parent holds it. Under the queue (SBXW_TEST_SUITE set) it never gives up
# with 75, which the queue would read as a failed test and retry: it runs
# without the lock, as the queue's script does after its own 15 minutes,
# and says so. A run that finds the lock
# taken says so on stderr, with who holds it, then again every minute
# (RUN_SUITE_LOCK_EVERY seconds), and gives up after RUN_SUITE_LOCK_WAIT
# seconds (default 1800) with exit code 75, which is neither a test failure
# (1) nor a usage error (2): nothing ran. RUN_SUITE_NO_LOCK=1 runs without
# the lock, for a person who knows nothing else runs; so does a machine with
# no flock (macOS), and says so. A bare `cargo build` or `cargo test` takes
# no lock and is seen by nobody.
#
# SBXW_TEST_FAILURES (set by the test queue): a file to which a run writes
# one JSON object per failing test, {"suite", "name", "files"} (files:
# repository-relative, may be empty), by scripts/test-failures.mjs: for
# crates and desktop each test cargo reported as FAILED, with the file its
# panic line names; for js each failing test, with its test file.
# Quarantined tests are never listed. Unset, nothing is written and the
# output is the same. Each line says "runs_alone": true when this script
# can run that test alone (below).
#
# SBXW_TEST_ONLY (set by the test queue, after a batch's battery failed): a
# file of such lines. The run then runs only those tests of the suites
# asked, each alone, one process each, no retry: crates and desktop as
# above with `-- --exact <name>`; js with node's --test-name-pattern (the
# name, every regex character escaped) on the test's own file, which must
# be one of tests/js. It writes one line per test to SBXW_TEST_ALONE,
# {"suite", "name", "outcome"}: passed or failed only when exactly that
# one test ran; timed_out at its bound (RUN_SUITE_ALONE_LIMIT seconds,
# default 300); else not_run (another suite, a name it cannot pass, a
# name two tests share, a js subtest, a build that failed). The whole
# rerun ends within SBXW_TEST_ALONE_LIMIT seconds when set: a test it has
# no time left for is not_run. Exits 0 when every test asked passed alone.
#
# tests/quarantine.txt lists tests to skip in this blocking run (see there for
# the format). They are printed as skipped; a bad line stops the run before
# anything starts. Exits non-zero when any suite fails; ends with one summary
# line per suite: `suite <name>: PASS|FAIL (<n> passed, <n> failed, <n>
# quarantined) <s>s` (a filtered run: `... quarantined, filtered by <filters>)
# <s>s`).
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
target="${SBXW_TEST_TARGET:-$root/target/run-suite}"

usage() {
  echo "usage: scripts/run-suite.sh crates|js|desktop|all, or crates|js|desktop FILTER..." >&2
  exit 2
}
[ $# -ge 1 ] || usage
case "$1" in
  crates | js | desktop) suites=("$1") ;;
  all) [ $# -eq 1 ] || { echo "run-suite: all takes no filter (it is the whole battery)" >&2; usage; }; suites=(crates js desktop) ;;
  *) usage ;;
esac
shift
filters=("$@")
for f in ${filters[@]+"${filters[@]}"}; do
  case "$f" in
    "" | -*) echo "run-suite: a filter is a test name or file name part, not \"$f\"" >&2; usage ;;
  esac
done

# The heavy-job lock (see the header). Who holds it: the holder file's text,
# when the process it names still runs. A holder writes it just after it
# takes the lock, so a run that finds the lock taken in between would read
# the last holder's (gone) or none: with `patient`, it reads again for up
# to 2 s before saying it does not know (a queue script of an older daemon
# never writes it).
lock="${HOME:-/tmp}/.sbxw/tests/queue.lock"
lock_holder() {
  local pid rest tries=1
  [ "${1:-}" = patient ] && tries=20
  while :; do
    if [ -s "$lock.holder" ] && read -r pid rest < "$lock.holder" && [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
      echo "$rest (pid $pid)"
      return
    fi
    tries=$((tries - 1))
    [ "$tries" -gt 0 ] || break
    sleep 0.1
  done
  echo "a job that did not say who it is"
}
take_lock() {
  local wait="${RUN_SUITE_LOCK_WAIT:-1800}" every="${RUN_SUITE_LOCK_EVERY:-60}" start=$SECONDS step left next fd="" f real queue=""
  if [ -n "${RUN_SUITE_NO_LOCK:-}" ]; then
    echo "run-suite: RUN_SUITE_NO_LOCK is set: running without the heavy-job lock" >&2
    return 0
  fi
  # The queue's command, under its lock: waiting would wait for ourselves.
  [ "${SBXW_HEAVY_LOCK_HELD:-}" = "$lock" ] && return 0
  if ! command -v flock >/dev/null; then
    echo "run-suite: no flock on this machine: running without the heavy-job lock" >&2
    return 0
  fi
  # Under the test queue (its script of every version exports it).
  [ -n "${SBXW_TEST_SUITE:-}" ] && queue=1
  # The lock's file open in this process: inherited from the queue's script,
  # which keeps it open on fd 9 for its command (a script of any version,
  # with or without SBXW_HEAVY_LOCK_HELD). A flock on that same open file
  # succeeds at once when the parent holds it.
  real="$(readlink -f "$lock" 2>/dev/null || echo "$lock")"
  if [ -d "/proc/$$/fd" ]; then
    for f in /proc/$$/fd/*; do
      if [ "$(readlink "$f" 2>/dev/null)" = "$real" ]; then fd="${f##*/}"; break; fi
    done
  fi
  if [ -n "$fd" ]; then
    if flock -n "$fd"; then
      export SBXW_HEAVY_LOCK_HELD="$lock"
      return 0
    fi
    # The queue's script waited for it (15 minutes) and ran without it.
    if [ -n "$queue" ]; then
      echo "run-suite: the heavy-job lock is held by $(lock_holder patient) and the test queue already waited for it: running without it" >&2
      return 0
    fi
  else
    if ! mkdir -p "$(dirname "$lock")" 2>/dev/null || ! exec 8>>"$lock"; then
      echo "run-suite: cannot open $lock: running without the heavy-job lock" >&2
      return 0
    fi
    fd=8
  fi
  if ! flock -n "$fd"; then
    echo "run-suite: waiting for the heavy-job lock, held by $(lock_holder patient); giving up after ${wait} s" >&2
    next=$every
    while :; do
      left=$((wait - (SECONDS - start)))
      if [ "$left" -le 0 ]; then
        # A queue job that ended here would be read as a failed test and
        # retried: under the queue, run as its script does after its wait.
        if [ -n "$queue" ]; then
          echo "run-suite: waited ${wait} s for the heavy-job lock, held by $(lock_holder): running without it, as the test queue does" >&2
          return 0
        fi
        echo "run-suite: gave up after ${wait} s waiting for the heavy-job lock ($lock), held by $(lock_holder): nothing ran. Run again later; RUN_SUITE_NO_LOCK=1 runs without it" >&2
        exit 75
      fi
      step=$((next - (SECONDS - start)))
      [ "$step" -gt "$left" ] && step=$left
      [ "$step" -lt 1 ] && step=1
      flock -w "$step" "$fd" && break
      if [ $((SECONDS - start)) -ge "$next" ] && [ $((SECONDS - start)) -lt "$wait" ]; then
        echo "run-suite: still waiting for the heavy-job lock after $((SECONDS - start)) s, held by $(lock_holder)" >&2
        next=$((next + every))
      fi
    done
    echo "run-suite: got the heavy-job lock after $((SECONDS - start)) s" >&2
  fi
  printf '%s run-suite.sh %s in %s%s, since %s\n' "$$" "$*" "$root" "${SBXW_THREAD:+ (thread $SBXW_THREAD)}" "$(date '+%H:%M:%S')" > "$lock.holder" 2>/dev/null
  # A run-suite.sh started by this one's commands does not wait for it.
  export SBXW_HEAVY_LOCK_HELD="$lock"
}
take_lock "${suites[@]}" ${filters[@]+"${filters[@]}"}

log="$(mktemp)"
tmp_root="${TMPDIR:-/tmp}"
tmp_root="${tmp_root%/}"
suite_tmp=""
trap 'rm -f "$log"; [ -z "$suite_tmp" ] || rm -rf "$suite_tmp"' EXIT

if [ -n "${SBXW_TEST_TARGET:-}" ]; then
  export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
fi
js_limit="${RUN_SUITE_JS_LIMIT:-300}"

# Quarantined test names of a suite, one per line; a bad list ends the run.
quarantined() {
  node "$here/quarantine.mjs" "$1"
}

# Sum the counts a runner printed: "<passed> <failed>".
count() {
  case "$1" in
    js) awk '/^ℹ pass [0-9]+/ {p += $3} /^ℹ fail [0-9]+/ {f += $3} END {print p + 0, f + 0}' "$log" ;;
    *) awk '/^test result:/ {for (i = 1; i <= NF; i++) { if ($i == "passed;") p += $(i - 1); if ($i == "failed;") f += $(i - 1) }} END {print p + 0, f + 0}' "$log" ;;
  esac
}

# A suite's cargo test, with the arguments given (`-- <filters>`); prefixed
# by `bound` (timeout and its arguments) when that array is set.
bound=()
cargo_test() {
  local suite="$1"
  shift
  if [ "$suite" = crates ]; then
    (cd "$root" && CARGO_TARGET_DIR="$target/crates" CARGO_PROFILE_DEV_DEBUG=0 ${bound[@]+"${bound[@]}"} cargo test -p sbxw-core -p sbxw-daemon -p sbxw-sbx -p sbxw "$@")
  else
    (cd "$root/desktop" && CARGO_TARGET_DIR="$target/desktop" CARGO_PROFILE_DEV_DEBUG=0 ${bound[@]+"${bound[@]}"} cargo test -j4 --no-fail-fast "$@")
  fi
}

run_one() {
  local suite="$1" out name
  names=()
  out="$(quarantined "$suite")" || return 2
  while IFS= read -r name; do
    [ -n "$name" ] && names+=("$name")
  done <<< "$out"

  if [ "${#filters[@]}" -gt 0 ]; then
    echo "== suite $suite, filtered by ${filters[*]} =="
  else
    echo "== suite $suite =="
  fi
  for name in ${names[@]+"${names[@]}"}; do echo "quarantined, skipped: $name"; done

  case "$suite" in
    crates | desktop)
      local skip=()
      for name in ${names[@]+"${names[@]}"}; do skip+=(--skip "$name"); done
      cargo_test "$suite" -- ${filters[@]+"${filters[@]}"} ${skip[@]+"${skip[@]}"} 2>&1 | tee "$log"
      local status=$?
      # Which tests failed, for the test queue (see the header).
      if [ -n "${SBXW_TEST_FAILURES:-}" ] && [ "$status" -ne 0 ]; then
        local base="$root"
        [ "$suite" = desktop ] && base="$root/desktop"
        node "$here/test-failures.mjs" cargo "$suite" "$base" "$log" ${names[@]+"${names[@]}"} >> "$SBXW_TEST_FAILURES" 2>/dev/null
      fi
      return "$status"
      ;;
    js)
      local flags=() pattern files=() f
      if [ "${#filters[@]}" -gt 0 ]; then
        for f in "$root"/tests/js/*.test.mjs; do
          for pattern in "${filters[@]}"; do
            case "$(basename "$f")" in *"$pattern"*) files+=("tests/js/$(basename "$f")"); break ;; esac
          done
        done
        if [ "${#files[@]}" -eq 0 ]; then
          echo "run-suite: no test file of tests/js matches ${filters[*]}" | tee "$log" >&2
          return 1
        fi
      else
        files=(tests/js/*.test.mjs)
      fi
      if [ "${#names[@]}" -gt 0 ]; then
        # --test-skip-pattern needs node 22.1 or later.
        node -e 'const [a, b] = process.versions.node.split(".").map(Number); process.exit(a > 22 || (a === 22 && b >= 1) ? 0 : 1)' \
          || { echo "run-suite: skipping quarantined js tests needs node 22.1 or later" >&2; return 2; }
        while IFS= read -r pattern; do
          [ -n "$pattern" ] && flags+=("--test-skip-pattern=$pattern")
        done < <(node "$here/quarantine.mjs" js --patterns)
      fi
      # The spec reporter, named: node before 23 picks TAP when its output is
      # not a terminal (it is piped to tee here), and count reads spec's lines.
      # --test first: an old node is recognised by it (see the counts below).
      # The ledger also writes which tests failed to SBXW_TEST_FAILURES,
      # when it is set (see the header).
      local bound=() ledger="$TMPDIR/js-ledger"
      command -v timeout >/dev/null && bound=(timeout --kill-after=10 "$js_limit")
      (cd "$root" && ${bound[@]+"${bound[@]}"} node --test --test-timeout=60000 \
        --test-reporter=spec --test-reporter-destination=stdout \
        --test-reporter="$here/js-ledger.mjs" --test-reporter-destination="$ledger" \
        ${flags[@]+"${flags[@]}"} "${files[@]}") 2>&1 | tee "$log"
      local status=$?
      if [ "$status" -eq 124 ] || [ "$status" -eq 137 ]; then
        echo "run-suite: the js suite was still running after ${js_limit} s (it normally takes under 10 s): stopped, a failure" | tee -a "$log" >&2
        return 1
      fi
      if ! grep -q '^ℹ pass [0-9]' "$log"; then
        echo "run-suite: node $(node --version) printed no test counts this script can read (the spec reporter's 'ℹ pass <n>' line); run the js suite on node 22.10 or later" >&2
        return 2
      fi
      # A file cut short is a failure, though node said nothing.
      (cd "$root" && node "$here/js-ledger.mjs" check "$ledger" "${files[@]}") 2>&1 | tee -a "$log" >&2
      [ "${PIPESTATUS[0]}" -eq 0 ] || [ "$status" -ne 0 ] || status=1
      return "$status"
      ;;
  esac
}

# SBXW_TEST_ONLY (the test queue's rerun, see the header): each test named
# there, of the suites asked, run alone, one process each, no retry; one
# result line each to SBXW_TEST_ALONE.
run_alone() {
  local results="${SBXW_TEST_ALONE:-/dev/null}" each="${RUN_SUITE_ALONE_LIMIT:-300}" whole="${SBXW_TEST_ALONE_LIMIT:-}"
  local start=$SECONDS suite name file pattern left status events line passed=0 failed=0 other=0
  echo "== the failing tests, each run alone (SBXW_TEST_ONLY) =="
  suite_tmp="$(mktemp -d "$tmp_root/run-suite-tmp.XXXXXX")" || { echo "run-suite: cannot make a temp dir in $tmp_root" >&2; return 2; }
  events="$suite_tmp/alone-events"
  while IFS= read -r -d '' suite && IFS= read -r -d '' name && IFS= read -r -d '' file && IFS= read -r -d '' pattern; do
    bound=()
    # A test it cannot run alone: `only` says why in place of a pattern.
    if [ "${pattern#!}" != "$pattern" ]; then
      line="$(node "$here/test-failures.mjs" notrun "$suite" "$name" "${pattern#!}")"
      printf '%s\n' "$line" >> "$results"
      other=$((other + 1))
      continue
    fi
    if command -v timeout >/dev/null; then
      left=$each
      # The whole rerun ends in its limit: 20 s kept for what follows.
      if [ -n "$whole" ]; then
        left=$((whole - (SECONDS - start) - 20))
        [ "$left" -gt "$each" ] && left=$each
      fi
      if [ "$left" -lt 5 ]; then
        line="$(node "$here/test-failures.mjs" notrun "$suite" "$name" "the rerun's ${whole} s were used up before it")"
        printf '%s\n' "$line" >> "$results"
        other=$((other + 1))
        continue
      fi
      bound=(timeout --kill-after=10 "$left")
    fi
    echo "-- $suite, alone: $name"
    : > "$events"
    case "$suite" in
      crates | desktop) TMPDIR="$suite_tmp" cargo_test "$suite" -- --exact "$name" < /dev/null > "$log" 2>&1 ;;
      js)
        (cd "$root" && TMPDIR="$suite_tmp" SBXW_TEST_ALONE_EVENTS="$events" ${bound[@]+"${bound[@]}"} node --test --test-timeout=60000 \
          --test-reporter=spec --test-reporter-destination=stdout \
          --test-reporter="$here/js-ledger.mjs" --test-reporter-destination=/dev/null \
          --test-name-pattern="$pattern" -- "$file") < /dev/null > "$log" 2>&1
        ;;
    esac
    status=$?
    cat "$log"
    line="$(node "$here/test-failures.mjs" verdict "$suite" "$name" "$status" "$log" "$events")"
    printf '%s\n' "$line" >> "$results"
    case "$line" in
      *'"outcome":"passed"'*) passed=$((passed + 1)) ;;
      *'"outcome":"failed"'*) failed=$((failed + 1)) ;;
      *) other=$((other + 1)) ;;
    esac
  done < <(node "$here/test-failures.mjs" only "$SBXW_TEST_ONLY" "${suites[@]}")
  bound=()
  echo
  echo "alone: $passed passed, $failed failed, $other not run or timed out $((SECONDS - start))s"
  [ "$failed" -eq 0 ] && [ "$other" -eq 0 ] && [ "$passed" -gt 0 ]
}

if [ -n "${SBXW_TEST_ONLY:-}" ]; then
  run_alone
  exit $?
fi

overall=0
summary=()
names=()
for suite in "${suites[@]}"; do
  start=$SECONDS
  suite_tmp="$(mktemp -d "$tmp_root/run-suite-tmp.XXXXXX")" || { echo "run-suite: cannot make a temp dir in $tmp_root" >&2; exit 2; }
  TMPDIR="$suite_tmp" run_one "$suite"
  status=$?
  left="$(cd "$suite_tmp" && ls -d sbxw-* 2>/dev/null)"
  if [ -n "$left" ]; then
    echo "run-suite: the $suite suite left $(printf '%s\n' "$left" | wc -l | tr -d ' ') temp entries (a test that does not remove its temp folder): $(printf '%s\n' "$left" | head -n 10 | tr '\n' ' ')" >&2
    [ "$status" -eq 0 ] && status=1
  fi
  rm -rf "$suite_tmp"
  suite_tmp=""
  read -r passed failed < <(count "$suite")
  filtered=""
  if [ "${#filters[@]}" -gt 0 ]; then
    filtered=", filtered by ${filters[*]}"
    # A filter that matched nothing is a typo, not a pass.
    if [ "$status" -eq 0 ] && [ "$((passed + failed))" -eq 0 ]; then
      echo "run-suite: no $suite test matched ${filters[*]}" >&2
      status=1
    fi
  fi
  [ "$status" -ne 0 ] && overall=1
  if [ "$status" -eq 0 ]; then verdict=PASS; else verdict=FAIL; fi
  summary+=("suite $suite: $verdict ($passed passed, $failed failed, ${#names[@]} quarantined$filtered) $((SECONDS - start))s")
done

echo
printf '%s\n' "${summary[@]}"
# For whoever watches the queue's disk: the build directory's size and the
# room left on its filesystem.
if [ -d "$target" ]; then
  echo "build dir $target: $(du -sh "$target" 2>/dev/null | cut -f1), $(df -Ph "$target" 2>/dev/null | awk 'NR == 2 {print $4}') free on its disk"
fi
exit "$overall"
