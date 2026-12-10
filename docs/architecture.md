# Architecture

[← Back to README](../README.md)

- [Crates](#crates)
- [Tests](#tests)
- [The sbx version floor](#the-sbx-version-floor)
- [Unconfirmed against sbx docs](#unconfirmed-against-sbx-docs)

## Crates

A Cargo workspace of four crates, with dependencies pointing one way:

```
crates/core    sbxw-core    the rules: typed names and session keys, sbxw.toml,
                            the relay / plan / code-map state machines, the hook
                            state of agent sessions, every message typed into an
                            agent, the parsers for what sbx prints. No processes,
                            no sockets — most tests live here.
crates/sbx     sbxw-sbx     the only door to `sbx`: one method per command, a
                            pure argv builder and parser each, run through a
                            Runner trait (tokio::process, or a scripted fake).
crates/daemon  sbxw-daemon  one App value holding every service (no globals):
                            the store (one record per sandbox), one event bus,
                            PTY sessions, the bring-up pipeline, and the two
                            HTTP listeners (UI, agent).
crates/cli     sbxw         the binary; a client of the daemon.
assets/                     the web UI (served as-is), kits, in-sandbox scripts,
                            the browser extension.
macos/                      the Dynamic Island app (Swift).
```

State on the host lives under `~/.sbxw/`: `run/` (daemon pid and log),
`state/` (sandbox records, plans, threads, favourites, generated kits),
`kits/` (the bundled kits, written out), `cache/` (the kit cache) and
`browser-extension/`.

Each bring-up is timed, step by step and `sbx` call by `sbx` call, and the
last 50 timelines are kept in `state/timings.json`: see
[Where the time goes](web-ui.md#where-the-time-goes).

## Tests

```bash
cargo test --workspace   # unit tests
scripts/e2e.sh           # the built binary end to end, against scripts/fake-sbx, in a throwaway HOME
scripts/ui-smoke.sh      # the real web UI from that setup, in headless Chromium
```

`ui-smoke.sh` needs Playwright (`PLAYWRIGHT_MODULE` can point at an install) and
loads xterm from jsDelivr, or from `XTERM_VENDOR` offline.

## The sbx version floor

sbxw requires **sbx 0.51.0+** and has no fallbacks. It used to support 0.37 and
up behind runtime checks, but each check was a branch plus a fallback at every
call site, and every fallback was a code path nobody ran.

**0.39 is what makes this safe:** an unknown command or flag is now an error.
Before, it printed help and exited 0, so a probe that "worked" proved nothing.

What sbxw assumes, unconditionally:

| Feature | Used for |
| --- | --- |
| `create`/`run` `-e KEY=VALUE`, `--env-file` | `[env]` and `env_files` |
| `sbx env create --name`, `--env-arg` | `sbxw env run` |
| The 0.42/0.43 environment-file format | `sbxenv.yaml`, `${{ env.* }}`, file-relative paths, `skills:` |
| `create --skills=off\|readonly\|readwrite` | `skills` |
| `sbx prune --filter until=…` | `sbxw prune` |
| `policy rm network --id … --force` (0.45) | ✕ on a rule in the network panel |
| `run -d --name NAME` (0.47) | `keep_running` |
| `create --pull=always\|missing\|never` | `pull` |
| Kit spec v3 only (0.51: `claude` is the v3 workload `docker.io/sbx/claude`) | every bundled and generated kit; local v1/v2 kits refused |
| `secret set` (global, no `--sandbox`) | the Anthropic API key (`--use-api-key`), stored once for every sandbox |
| `SANDBOX_NAME` | in-sandbox hooks naming their own sandbox |
| `create --kit` repeated | every kit applied at creation |
| `--format json` on `ls`, `ports`, `rm` (0.48) | sandbox state, live ports, per-target removal |
| `kit add` with startup commands (0.48) | kits added to an existing sandbox |
| `policy log --format json` (0.48) | blocked hosts in the network panel |
| `mcp ls --format json`, `mcp add\|rm\|inspect\|auth`, `mcp load\|unload --sandbox` (0.48) | the MCP dialog |
| `git-identity@1`, `ssh-agent@1` kit capabilities (0.48) | `sbxw:git-identity`, `sbxw:ssh-agent` |
| `template save`, `create --template` | `sbxw template save`, `template` |
| `policy refresh` (0.49) | **Re-read policy now** |
| `kit add` of v3 image content and hooks (0.51) | the bundled kits on an existing sandbox |
| `sbx --version` without the daemon (0.51) | the version check |
| `settings get clipboard.textCopy` (0.51) | `sbxw doctor` |
| `settings get claude.remoteControl` (0.53; unknown to an older sbx, which keeps the `/login` path) | the Remote button, `--remote-control`, `sbxw doctor` |
| `settings get claude.chrome`, `run --name N -- --chrome` (0.53) | `chrome`, **Claude in Chrome** in the create dialog, `sbxw doctor` |
| `df [--verbose]` (0.53) | `sbxw df`, **Disk usage** in the Templates dialog |
| `api@1` grant `ports.publish`, `approval: none` (0.53) | `sbxw:dev-ports` |
| Environment files: the last entry for a port wins (0.53) | `sbxw env run`'s port check |
| `inspect --format json` (`kits`, `created_version`) (0.51) | kits already applied, skipped on a bring-up |
| claude.ai sign-in kept on the host (0.51 `claude` workload) | no token injected; `/login` once |
| `diagnose --format json` | `sbxw doctor` |
| `create --mount HOST:TARGET` (0.50) | `kit_mounts`, **Kit folders** in the create dialog |
| `mounts:` in environment files (0.50) | `sbxw env export` / `env run` |
| `volume@1` storage kept across `rm` (0.50) | `volumes` |
| `policy … network --method/--path/--query` (0.50) | **Only some HTTP requests** in the network panel |
| `sbx exec` exit status 125 (0.50) | "could not run" told apart from the command's own failure |

0.50 also changed what sbx provisions: subscription-OAuth Claude sandboxes
get no API-key helper. A sandbox created earlier may still carry an
`apiKeyHelper`, which outranks `/login`; the Remote Control button detects it
and says to recreate the sandbox. sbxw's own host calls follow 0.50's
hardening: host `git` reads pin off every program a repo's config can name
(`core.fsmonitor`, filters, hooks…), and host helpers (`osascript`, `sudo`,
`caffeinate`, `curl`…) are run from system directories, never looked up on
`PATH`.

Tested range: 0.51 to 0.54 on the person's machines; 0.55 from its release
notes only (0.55.0 and 0.55.2), where sbxw reads both the shapes it knew and
the ones 0.55 may print. What 0.55 changed for sbxw:

- `sbx port ls` also lists the mappings a stopped sandbox keeps, as inactive:
  `PortMapping::active` (`crates/core/src/ports.rs`), read from any of the
  markers 0.55 may use; the side panel asks only running sandboxes, and the
  ports route carries `active`.
- A daemon restart on 0.55.0 or 0.55.1 can remove sandboxes:
  `sbxw_sbx::version_warning` is said at every CLI command, in `sbxw doctor`,
  and as `sbx_warning` in `/api/health` and `/api/state`. Never acted on.
- `sbx version` carries a build ID: the version is read from a line saying
  "version", before any "build".
- Approvals and port listings are read as a bare array or an object holding
  it (`crates/core/src/table.rs#json_rows`).
- Removal already passes `--force`, which 0.55 needs for a running sandbox.
- Every new sandbox raised an approval for `_http._tcp.gateway.docker.internal`
  (port 443): apt's DNS SRV lookup of the proxy host. The base kit turns
  apt's SRV lookups off (`/etc/apt/apt.conf.d/99sbxw-no-srv`) before any apt
  call, rather than allowing a name that is never a real server.

Why each step of the floor moved:

- **0.51:** `claude` resolves to the published kit `docker.io/sbx/claude:latest`,
  a kit spec v3 workload on Docker Hardened Images (Debian 13), and v1/v2 kits
  no longer compose with it. Every kit sbxw ships became v3 (files as image
  content under `files/`, `lifecycle@1` hooks, `network-policy@1`), and the
  image has no Node.js, so sbxw's own `sbxw:base` kit installs it on every
  sandbox. The image also sets its own `statusLine` (`sbx-claude-hook`), which
  sbxw's usage status line now replaces and chains to. Sandboxes made by an
  older sbx keep running but take no kit until recreated.

- **0.43:** environment files changed shape in 0.42 and 0.43 (file renamed to
  `sbxenv.yaml`, no `${VAR}` expansion, no implicit workspace mount, paths
  relative to the declaring file, `--name` on every `sbx env` subcommand). No
  single file can straddle that. 0.42 also refuses sandbox names over 63
  characters or ending in a hyphen; sbxw checks this itself, in the CLI and the
  web UI.
- **0.47:** 0.45 made every removal ask for confirmation, and `policy rm network`
  only gained `--force` then. 0.47's `sbx run -d` is what `keep_running` uses.
- **0.50:** the security fixes (host Git, trusted helpers, MCP OAuth
  redirects, `sbx cp` symlinks) are reason enough not to run older, and
  `--mount`, `volume@1` retention, `--query` and exit 125 are used directly.
  The table fallbacks for `ls` and `ports` went with it. Note `sbx exec`
  *starts* a stopped sandbox: sbxw asks `is_running` first wherever waking
  one would be a side effect.
- **0.48:** every human-readable table changed (state marks, a creation-time
  column in `sbx ls`), so what sbxw parses it reads as `--format json`: `ls`
  (a bare array), `ports` (`host_ip`, `host_port`, `sandbox_port`,
  `protocol`) and `rm` (one result per target, failures included, so a partial
  removal forgets exactly what went). A piped answer no longer confirms a
  prompt; `secret set` refused for want of a confirmation is retried with
  `--force`. `kit add` accepts kits with startup commands.

Other behaviour sbxw follows: if `sbx ls --format json` fails or is not JSON,
the state is "could not tell", never "none"; a sandbox whose guest stopped responding is not treated as
running; sandboxes made with `sbx create` stop by themselves once idle (0.43).

MCP OAuth client secrets are stored as `mcp:<server>:client_secret` since 0.43.
One stored under the old `mcp:<server>.client_secret` name has to be set again;
sbxw stores no MCP secrets itself.

## Unconfirmed against sbx docs

Things sbxw relies on that the published reference doesn't pin down. Verify
locally if something looks off.

- **The exact column layout of `sbx ls`**, and the status field name in its
  JSON (`status`, else `state`), used to detect existence and state.
- **`sbx create --template TAG`.** The reference documents `sbx run -t TAG`;
  sbxw assumes `create` takes the same flag.
- **The shape of `sbx diagnose --format json`.** `sbxw doctor` summarises any
  object that names a check and gives it a status; if it finds none, it
  prints the document.
- **The fields of `sbx mcp ls --format json`** beyond `name` and `type`.
- **`sbx mcp auth NAME`.** sbxw assumes it opens the host's browser itself
  and returns once the sign-in is done, with no terminal needed.

Confirmed on a real 0.49.2: `sbx template save` refuses `--description` (and
`--capture-mode`) without `--cloud`, so sbxw never passes it.
- **Whether `sbx create` accepts `DIR:ro`** extra workspaces like `sbx run`
  (documented for `run`, assumed for `create`).
- **The grammar of an environment file's `args:` block.** sbxw reads
  `NAME: value`, `NAME: {default: value}` and a list of `{name, default}`.
  Anything else stays in the text for sbx to resolve. A `kits:` entry written as
  a mapping (with per-kit `args`) is passed through untouched.
- **Whether `sbx ports` lists a default publish as `tcp4` or `tcp`.** sbxw
  treats both as the default on an IPv4 address, where they mean the same.

Confirmed against the 0.39 reference and a real 0.47.0 `--help`:
`create -p/--publish`, `skills import`, `setup ssh`, `policy ls` / `policy log`,
and `create --skills=MODE` (0.43+).
