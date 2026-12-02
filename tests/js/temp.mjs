// Temp folders a test file makes, removed when the file's process ends.
//
//   import { tempDir } from './temp.mjs';
//   const home = tempDir('sbxw-ask-test-');   // <tmpdir>/sbxw-ask-test-XXXXXX
//
// node --test runs each test file in its own process, and the removal is
// that process's 'exit' handler: it runs when the file's tests are over,
// passed or failed, and when run-suite.sh's --test-force-exit ends a file
// that a failed test left with an open server. Not for a folder a later
// process must still read. A file killed outright (SIGKILL) leaves its
// folders: run-suite.sh gives each suite its own temp dir and removes it,
// and fails the suite when an `sbxw-*` entry was left there.
//
// Used by every tests/js file that makes a temp folder.
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const made = new Set();
let hooked = false;

function removeAll() {
  for (const dir of made) {
    try {
      rmSync(dir, { recursive: true, force: true });
    } catch {
      // A folder that cannot go stays; the suite's check names it.
    }
  }
  made.clear();
}

/** A new folder `<tmpdir>/<prefix>XXXXXX`, removed when this process exits. */
export function tempDir(prefix) {
  if (!hooked) {
    hooked = true;
    process.once('exit', removeAll);
  }
  const dir = mkdtempSync(join(tmpdir(), prefix));
  made.add(dir);
  return dir;
}
