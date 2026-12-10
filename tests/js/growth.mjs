// How the cost of a function grows with its input, measured without a
// wall-clock bound (desktop/docs/testing.md, "Waiting on real time").
//
// A guard against a quadratic or runaway algorithm used to say "this input
// renders in under 1500 ms", which fails on a loaded machine with no code at
// fault. It now compares the cost of an input made at size n with the cost of
// the same input made at 10 n, measured in the same process a moment apart,
// per character of input (a staircase of n lines of up to n characters is n²
// characters long: linear work on it still costs the same per character).
// Linear work costs about as much per character at both sizes, n log n about
// 1.3 times more, quadratic about 10 times more. The cost is CPU time, which
// a loaded machine does not lengthen, and the smallest of several measures
// drops the ones a GC landed on.
//
//   const r = growth((src) => render(src), (n) => '*'.repeat(n), 2000);
//   r.ratio        // cost per character at 20,000 / at 2,000
//   r.ok           // r.ratio < GROWTH_LIMIT
//   r.say          // "x 1.1 per character (0.21 ms at 2000 to 2.35 ms at 20000)",
//                  // each measure taken when one was over the limit
//   r.large        // the large input, for the caller's other checks
//
// Used by: chat-file-links, markdown, remote-core, status-hook-history.

// Measured on every case of the four files (2026-11-30): 0.6 to 1.3 for the
// linear ones, 9 to 10 for the quadratic ones. A quadratic term too small to
// dominate at the large size (a cursor that restarts at 0 in markdown.js's
// closingRun) gives about 3. The limit sits between, with room for noise.
export const GROWTH_LIMIT = 2.5;

// The cost of one call, in ms of CPU time (process.cpuUsage), not of wall
// time: on a loaded machine the process waits for a core, and that wait is
// not counted. Each measure is a batch of calls lasting about as long as the
// other size's batch, at least BATCH_MS, so neither escapes the scheduler's
// interruptions more than the other.
const BATCH_MS = 8;
const cpu = () => { const u = process.cpuUsage(); return (u.user + u.system) / 1000; };

function cost(fn, input, times) {
  const t0 = cpu();
  for (let i = 0; i < times; i++) fn(input);
  return (cpu() - t0) / times;
}

// The smallest of up to 9 measures of each size, fewer for a slow case: about
// 100 ms of CPU per case at most, and never fewer than 3.
const CASE_MS = 100;

// A case over the limit is measured again, up to ATTEMPTS times in all, and
// fails only when every measure is over it. A loaded machine's noise only
// ever raises the ratio (a run beside 30 busy cores once gave x 3.2 for a
// linear case, 2026-12-10), and it does so at random; a quadratic pass gives
// about 10 every time, so it still fails.
const ATTEMPTS = 3;

export function growth(fn, make, n) {
  const small = make(n);
  const large = make(10 * n);
  let r;
  const said = [];
  for (let i = 0; i < ATTEMPTS; i++) {
    r = measure(fn, small, large);
    said.push(r.say);
    if (r.ok) break;
  }
  return { ...r, say: said.join('; then '), large };
}

function measure(fn, small, large) {
  // Warm up both, so the first measure is not the one that compiles the code.
  fn(small);
  fn(large);
  const once = (x) => Math.max(cost(fn, x, 1), 1e-3);
  const batch = Math.max(BATCH_MS, once(large));
  const ts = Math.min(10000, Math.ceil(batch / once(small)));
  const tl = Math.min(10000, Math.ceil(batch / once(large)));
  const reps = Math.max(3, Math.min(9, Math.ceil(CASE_MS / (2 * batch))));
  let a = Infinity;
  let b = Infinity;
  for (let i = 0; i < reps; i++) {
    a = Math.min(a, cost(fn, small, ts));
    b = Math.min(b, cost(fn, large, tl));
  }
  const ratio = (b / Math.max(a, 1e-6)) / (large.length / small.length);
  return {
    ratio,
    ok: ratio < GROWTH_LIMIT,
    say: `x ${ratio.toFixed(1)} per character (${a.toFixed(2)} ms at ${small.length} to ${b.toFixed(2)} ms at ${large.length})`,
  };
}
