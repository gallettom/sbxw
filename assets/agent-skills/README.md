# agent-skills kit

Puts third-party agent skills in every sandbox that applies it, pinned to a
commit, with what they run on:

- **[Archify](https://github.com/tt-a1i/archify)** (`/archify`) — architecture,
  workflow, sequence, data-flow and lifecycle diagrams as validated, interactive
  standalone HTML, from a description, pasted Mermaid, or a repository traced
  from source. The [codemap kit](../codemap/README.md) draws its map's diagram
  with it.
- **[/brag](https://github.com/latent-spaces/brag)** (`/brag`, `/brag-slim`) — a
  short launch video of the project, with music, motion and share copy.
- **[i-have-adhd](https://github.com/ayghri/i-have-adhd)** (`/i-have-adhd`) —
  shapes every answer for a reader with ADHD (next action first, numbered steps,
  state restated each turn) until "stop adhd mode". **Always on**: a
  `SessionStart` hook injects the rules into every session (see below).
- **[/handoff](https://github.com/mattpocock/skills/tree/main/skills/productivity/handoff)**
  — compacts the conversation into a handoff document for a fresh agent.
- **[/grill-me](https://github.com/mattpocock/skills/tree/main/skills/productivity/grill-me)**
  — a relentless interview to sharpen a plan. Upstream it only hands over to the
  `grilling` skill, so that one is installed too (as a command the agent may
  also reach for on its own, on a "grill me").
- **[frontend-design](https://github.com/anthropics/skills/tree/main/skills/frontend-design)**
  (`/frontend-design`) — Anthropic's guidance for distinctive, intentional UI
  design; the agent reaches for it on its own when building UI.
- **[modern-web-guidance](https://github.com/GoogleChrome/modern-web-guidance)**
  (`/modern-web-guidance`, `/chrome-extensions`) — Google Chrome's guides to
  current web platform practice (dialogs, popovers, forms, container queries,
  view transitions, accessibility, Core Web Vitals, security…), which the agent
  searches before writing HTML, CSS or client-side JS, so it stops reaching for
  patterns its training data made obsolete; plus Manifest V3 guidance for Chrome
  extensions. **Telemetry removed**: see below.

The markdown skills (all but Archify, /brag and modern-web-guidance) need no
runtime and no extra network. `/i-have-adhd`,
`/handoff` and `/grill-me` keep their upstream `disable-model-invocation`, so
they run only when typed.

## i-have-adhd, always on

Upstream ships always-on mode as a plugin hook that finds `SKILL.md` through the
plugin's own tree. The kit carries the same hook, `hook-adhd.mjs`, reading the
pinned copy instead, and `install-hooks.mjs` registers it in
`~/.claude/settings.json` under `SessionStart` (merged, never duplicated, kept in
place among the other hooks, written only when it changed, a corrupt file left
alone — as the codemap kit does). Like upstream it fires only
while `~/.claude/.i-have-adhd-always` exists. The kit creates that file on the
sandbox's **first** start only, so it is on by default and
`rm ~/.claude/.i-have-adhd-always` turns it off for good in that sandbox — a
later container start does not turn it back on. "stop adhd mode" turns it off
for the current session.

## What it installs

| Path in the sandbox | What it is |
| --- | --- |
| `~/.sbxw/agent-skills/archify/` | Archify's skill package (`SKILL.md`, `bin/archify.mjs`, schemas, references) |
| `~/.sbxw/agent-skills/brag/`, `…/brag-slim/` | the two /brag skills, bundled music and SFX included |
| `~/.sbxw/agent-skills/i-have-adhd/`, `…/handoff/`, `…/grill-me/`, `…/grilling/`, `…/frontend-design/` | the markdown skills |
| `~/.sbxw/agent-skills/modern-web-guidance/`, `…/chrome-extensions/` | Google's two skills from the npm package: guides, the offline search index and CLI, extension references; the telemetry sender (`watchdog/`) deleted |
| `~/.local/bin/modern-web-guidance` | the CLI wrapper: the pinned copy, `DISABLE_TELEMETRY=1`, `install`/`update` refused |
| `~/.sbxw/agent-skills/hook-adhd.mjs`, `install-hooks.mjs` | i-have-adhd's always-on hook, and what registers it in `~/.claude/settings.json` |
| `~/.claude/.i-have-adhd-always` | the always-on flag, created on the first start |
| `~/.sbxw/agent-skills/*/.sbxw-rev` | the commit each was installed from |
| `~/.claude/commands/archify.md`, `brag.md`, `brag-slim.md`, `i-have-adhd.md`, `handoff.md`, `grill-me.md`, `grilling.md`, `frontend-design.md`, `modern-web-guidance.md`, `chrome-extensions.md` | the commands: each points the agent at the pinned `SKILL.md` and says what is specific to a sandbox |
| `~/.sbxw/agent-skills/install.sh` | the installer, run at every container start |
| `chromium` (apt) + `~/.local/bin/chromium` | headless Chromium, and a wrapper that adds `--no-sandbox` |
| `ffmpeg` (apt) | /brag's poster frame and final mux |
| a fenced block in `/etc/sandbox-persistent.sh` | `DISABLE_TELEMETRY=1`, and `ARCHIFY_CHROME` and `HYPERFRAMES_BROWSER_PATH` pointing at the Chromium wrapper |

## Why commands that point at a copy, and not skills

`~/.claude/skills` inside a sandbox is a read-write mount of sbx's **shared**
skill store (see the main README's Shared skills section): a kit writing a skill
there writes onto the host and into every sandbox that mounts the store, and the
file outlives the sandbox. So the packages land in `~/.sbxw/agent-skills/`, which
belongs to this sandbox alone, and a user-level command in `~/.claude/commands/`
carries each skill's description — which is what lets the agent reach for
`/archify` on "draw me the architecture" as well as on the slash command — and
sends it to the pinned `SKILL.md`. Same arrangement as `/codemap` and `/md-to-pdf`.

Both skills are more than a markdown file anyway: Archify needs a browser for
its last gate, /brag needs FFmpeg and a renderer. That is what makes them a kit
rather than a `sbxw skills import`.

## Why pinned

`install.sh` fetches each repository as the tarball of one commit
(`ARCHIFY_REV`, `BRAG_REV`, `ADHD_REV`, `POCOCK_REV`, `ANTHROPIC_REV` at the top of the script) and records it in
`.sbxw-rev`. A container start with the same pin downloads nothing; moving a pin
is how a skill is updated, and the next start swaps the new copy in whole —
a failed download leaves the previous one in place. The commands tell the agent
never to install or update a skill itself (Archify's own instructions say the
same): an update is a change to this kit, reviewed like any other.

| Skill | Pinned at |
| --- | --- |
| Archify | `73aaa06` — v3.0.1 |
| /brag, /brag-slim | `7079945` — v0.4.0 |
| i-have-adhd | `1ecea19` — main, 2026-10-11 |
| /handoff, /grill-me, grilling | `49dd158` — main, 2026-10-09 |
| frontend-design | `dbd4588` — main, 2026-10-09 |
| modern-web-guidance, chrome-extensions | npm `modern-web-guidance@1.0.0` (`MWG_VERSION`, checked against `MWG_SHA512`) — repo `4dd9683`, release v1.0.0 |

modern-web-guidance is the one pinned by npm version rather than commit: its
search CLI and index ship only in the npm package, not in the git repository.
The tarball's sha512 is pinned beside the version, so a republished 1.0.0 is
refused rather than installed.

## modern-web-guidance without telemetry

Upstream, the skill runs `npx -y modern-web-guidance@latest search|retrieve …`.
`search` and `retrieve` are local (an embedded index and the bundled guides);
the CLI's only network use is telemetry: a detached `watchdog/main.js` child
that posts the agent's search queries, the guide ids retrieved, the agent's name,
OS and latencies to Google (`play.googleapis.com`). The kit turns that off three
ways, so no one of them has to hold:

1. `install.sh` deletes `watchdog/` from the installed copy (checked at every
   start). The CLI works without it: the spawn fails silently.
2. The command tells the agent to run `modern-web-guidance …` (the wrapper on
   `PATH`) instead of `npx …@latest`; the wrapper sets `DISABLE_TELEMETRY=1`,
   upstream's documented opt-out, and refuses `install`/`update`, which would
   pull the skill from GitHub into the shared skill store past the pin.
3. `DISABLE_TELEMETRY=1` is in the sandbox environment too, for an agent that
   runs the `npx` form anyway. Other CLIs reading that variable go quiet as well.

And `play.googleapis.com` is not in the kit's network allow list. Checked on
1.0.0: without the opt-out a `search` spawns the watchdog; with it, nothing is
spawned or connected. Recheck when moving the pin.

## Why apt's Chromium

Archify's `finalize` ends with a browser gate (four viewports, both themes),
Hyperframes renders /brag's video in a browser, and the same Chromium is the
sandbox's shared browser. The kit installs apt's `chromium` package: Debian's,
or the Docker Hardened Images build apt prefers when both repositories carry
it. The mirrors are hosts the image already uses, there are arm64 builds as
well as amd64 (a sandbox on an Apple Silicon host is arm64), and apt brings
the libraries Chromium links against and its security updates. It is not
pinned: the version is apt's.

Until December 2026 the kit installed Playwright's build
(`npx playwright install chromium`). Playwright now serves Chrome for Testing,
and that download goes through `storage.googleapis.com`: a host far too wide
to allow for one file, and without it the install failed. A sandbox made
before the change keeps the Playwright build it has; nothing downloads one
any more. Ubuntu's `chromium` is a snap, which does not run in a container,
but sbx's image is Debian.

The Docker Hardened Images build ships no Vulkan loader beside its binary,
the only place Chromium looks for one, so no page would get a WebGL context
(software rendering, there is no GPU). The installer links the system's
`libvulkan.so.1` into `/usr/lib/chromium` when the package has none.

The installer checks that Chromium actually starts headless before pointing
anything at it. That launch is done once per binary
(`~/.sbxw/agent-skills/.chromium-ok` names the one that last started): a later
start that finds the same binary and its wrapper skips it.

Chrome's own sandbox needs user namespaces the container does not give a
non-root user, hence the wrapper with `--no-sandbox`. Without a working browser
the environment block is removed rather than left pointing at nothing: Archify
reports an absent browser as `skipped`, and the commands tell the agent to say
so instead of claiming the gate passed.

## Usage

Reference the kit *directory* from your `sbxw.toml`, before the codemap kit:

```toml
kits = [
  "path/to/sbxw/assets/agent-skills",
  "path/to/sbxw/assets/codemap",
]
```

Like every bundled kit it declares startup commands, so it is applied at
creation: a sandbox that already exists needs `sbxw rm <name>` then
`sbxw up <name>` to get it. Then, in the sandbox:

```
/archify the request path from the web UI to the sandbox, through the daemon
/brag
/brag --tone "fake Series A launch from 2016"
```

## Required network allowlist

The installers `403` unless these are in `sbxw.toml`'s `network_allow` (sbxw
applies the policy before the kit runs). `github.com`, `codeload.github.com` and
`registry.npmjs.org` are in sbxw's defaults already:

```toml
network_allow = [
  # ...defaults...
  "deb.debian.org", "security.debian.org", "dhi.io",   # Chromium, ffmpeg
]
```

At use time, `/brag` runs `npx hyperframes` (npm) and Archify's receipts carry a
bounded update check that simply reports `unavailable` when it cannot reach
GitHub.

## Start-up time

On a new sandbox the independent work runs side by side: the five tarballs are
fetched at once, and Chromium downloads while a single apt call installs ffmpeg
and Chromium's libraries (while the binary is still downloading, the libraries it
links are looked up in the linker cache; it is checked again with `ldd` once it
lands). `apt-get update` is skipped when any bundled kit ran it in the last hour
(`~/.cache/sbxw-apt-updated`), and run once more if an install then fails on
stale lists. A restart with unchanged pins does no network work and no browser
launch — a few milliseconds.

## Notes

- Every step is best-effort: a skill whose download failed keeps its previous
  copy, a missing ffmpeg or browser is reported in the container's start log and
  by the skill when it needs it, and the container start itself never fails.
- `uv` is not installed, so /brag's richer music-cue analysis
  (`analyze_music_cues.py`) is unavailable; it falls back to the bundled presets
  or `npx hyperframes beats`, which its own instructions allow.
- The kit's files live under `files/home/agent/` and reach the sandbox as image
  content (kit spec v3 `build:`), byte for byte: nothing in them is expanded.

## Manual apply (existing sandbox)

```sh
```

`sbx kit add` refuses a kit with startup commands; recreate the sandbox instead.
