# Getting started

[← Back to README](../README.md)

- [Requirements](#requirements)
- [Install](#install)
- [Your first sandbox](#your-first-sandbox)
- [Authentication](#authentication)
- [Optional extras](#optional-extras)
- [Updating](#updating)

## Requirements

- The standalone [`sbx`](https://docs.docker.com/reference/cli/sbx) CLI on your
  `PATH`, **version 0.51.0 or newer**. Check with `sbx --version`.
- `sbx login` done once.
- To build from source: a Rust toolchain.

`sbxw up`, `chat`, `web`, `env run` and `prune` run `sbx version` first. They
stop with a clear message if `sbx` is too old. sbxw has no fallbacks for older
releases ([why](architecture.md#the-sbx-version-floor)). To try an older `sbx`
anyway, for one run:

```bash
SBXW_SKIP_SBX_VERSION_CHECK=1 sbxw up myapp
```

Expect hard failures, not degraded behaviour: since sbx 0.39, an unknown flag
fails the whole command.

## Install

### Option A: install script (release binary)

```bash
curl -fsSL https://raw.githubusercontent.com/gallettom/sbxw/main/install.sh | sh
```

Options, passed to the same command:

| Option | Example |
|---|---|
| Pin a version | `… \| sh -s v2.1.2` |
| Custom directory | `SBXW_INSTALL_DIR=$HOME/.local/bin … \| sh` |
| Leave your SSH config alone | `SBXW_SETUP_SSH=0 … \| sh` ([SSH](ssh.md)) |

The script installs the binary (default `/usr/local/bin`) and writes the
[browser extension](chat.md#the-browser-side-panel) folder. On macOS it offers
the [Dynamic Island](island.md) app. The web UI and the
[bundled kits](kits-and-skills.md) are inside the binary.

It needs a published [GitHub release](https://github.com/gallettom/sbxw/releases).
If there is none yet, use Option B.

### Option B: build from source

```bash
git clone https://github.com/gallettom/sbxw.git
cd sbxw
cargo build --release
sudo install -m755 target/release/sbxw /usr/local/bin/sbxw
# or, without root:
# mkdir -p ~/.local/bin && install -m755 target/release/sbxw ~/.local/bin/sbxw
```

## Your first sandbox

From your project's root:

```bash
sbxw up myapp .        # or: sbxw up myapp /path/to/repo
```

Then run `sbxw web myapp` and open the address it prints
(`http://sbxw.localhost:7681/?t=…`; `sbxw up` prints it too). It signs this
browser in, and is needed again after each daemon start. The Claude agent is
in the pane.

What just happened: sbxw created the sandbox, installed its hooks and tools,
applied the network allowlist, wrote any `/etc/hosts` aliases (asking for
`sudo` in your terminal if needed), published ports, and handed everything to a
background daemon that serves the browser terminal. The full pipeline is in the
[CLI reference](cli.md#what-sbxw-up-does).

**No name?** `sbxw up` alone starts the daemon only. Create sandboxes from the
browser with **＋**.

**Codex instead of Claude Code.** A sandbox runs one agent, chosen when it is
created and fixed after that: Claude Code (the default) or Codex.

```bash
sbxw up myapp . --agent codex
```

In the browser, the create dialog has an **Agent** control; in `sbxw.toml`,
`agent = "codex"` ([Configuration](configuration.md#the-agent-of-a-sandbox)).
Checked with sbx 0.55.0 only; on an older sbx, sbxw refuses before it creates
anything (a sandbox that already exists is reused, not refused).

- **It starts logged out until you sign in on the host.** Run sbx's own
  command in a terminal on the Mac, `sbx secret set openai --oauth`. sbx
  stores the sign-in for every sandbox, not for one. sbxw does not run the
  command and never sees a token: it only reads the names in `sbx secret ls`.
  Setup (in the browser, the Secrets page) shows whether sbx holds an OpenAI
  entry for every sandbox, and the command when it does not. That list does
  not say whether the entry is a sign-in or an API key.
- **Created before signing in.** The sandbox is created all the same, with a
  warning that names the command. If it stays logged out after you signed
  in, recreate it. Checked with sbx 0.55.0: a Codex sandbox created after
  the host sign-in holds a 40-byte sign-in file, the size of a placeholder
  and not of tokens.
- **Prefer the host sign-in to `codex login`.** A `codex login` typed inside
  a sandbox writes its sign-in file in that sandbox (4260 bytes when checked
  with sbx 0.55.0, against 40 after the host sign-in), so treat it as holding
  the tokens themselves, readable by any process there. sbx says it stays in
  that sandbox.
- **It starts from sbx's image.** Templates are for Claude Code sandboxes,
  and no template can be saved from a Codex sandbox yet.
- **What a Codex sandbox has:** its terminal, the Bash pane, ports, the
  network panel, stop and remove. The list marks it, and its tab reads
  "Codex".
- **What it does not have yet:** the agent's state and cost in the list,
  threads, Team mode, Remote Control and Claude in Chrome. The create dialog
  leaves out the options that do not apply; `--use-api-key` and
  `claude_model` are for Claude Code.

**Dev servers** inside the sandbox must listen on `0.0.0.0`:

```bash
ng serve --host 0.0.0.0 --port 4200
symfony serve --listen-ip=0.0.0.0 --port=8000   # or php -S 0.0.0.0:8000
```

**Ports and hostnames** come from an `sbxw.toml` at the project root. Start from
[`sbxw.toml.example`](../sbxw.toml.example):

```toml
[[ports]]
alias = "myapp.local"
sandbox_port = 4200
host_port = 4200
```

Now `http://myapp.local:4200` reaches the dev server. See
[Configuration](configuration.md).

**Stopping:**

```bash
sbxw stop myapp    # stop the sandbox, state kept
sbxw rm myapp      # remove it for good
sbxw down         # stop the daemon and remove the /etc/hosts block
```

A sandbox also stops by itself once nobody is attached. Set
`keep_running = true` to keep it up for a dev server.

## Authentication

Host environment variables do **not** reach sandboxes by themselves. Pick one:

1. **API key (recommended).** `sbxw up … --use-api-key` reads
   `ANTHROPIC_API_KEY` and stores it as sbx's global `anthropic` secret
   (`sbx secret set anthropic`, value piped over stdin, never on a command
   line). The agent signs in on its own.
2. **claude.ai sign-in.** Run `/login` in the agent's pane, once. Since sbx
   0.51 the sign-in is kept on your machine by sbx, and every sandbox gets
   placeholder tokens the sandbox proxy swaps for the real ones: no token
   ever enters a sandbox. sbxw no longer injects `CLAUDE_CODE_OAUTH_TOKEN`
   (`sbxw up` says so when it is set).
3. **Remote Control.** With sbx 0.53, run `sbx settings set
   claude.remoteControl true` once: sbx then supplies Remote Control's
   credentials from your machine, and **⇄ Remote** works in any sandbox signed
   in to claude.ai (not with an API key). While the setting is off, the button
   says what to run.

   Before sbx 0.53: tick *Remote control* in the create dialog (or
   `sbxw up … --remote-control`). Remote Control refuses the setup token and an
   API key, so sbxw gives this sandbox neither — no auth variable from `env` —
   and allows the login hosts. Run `/login` in its pane once.

   Then press **⇄ Remote** in the pane bar: sbxw types `/remote-control` and Claude
   prints the claude.ai/code link. The button reads **On** while Remote Control
   is connected in that pane's session (read from Claude Code's session
   registry in the sandbox, every 15 s); it is then only an indicator — turn
   Remote Control off with `/remote-control` in the session, or from claude.ai. On a sandbox signed in with a setup
   token (one given in `env`), Remote offers to switch it: sbxw types `/login`. A global
   `anthropic` secret (`--use-api-key`) is sbx's, for every sandbox; remove it
   if the agent signs in with it instead.

   **Claude in Chrome** (sbx 0.53) is the other way round: the agent works
   with tabs of *your* browser. Install the Claude extension, sign in with the
   same subscription account, run `sbx settings set claude.chrome true`, then
   tick *Claude in Chrome* in the create dialog (or `sbxw up … --chrome`, or
   `chrome = true` in `sbxw.toml`). The agent starts with `--chrome`. Setting
   it back to `false` blocks new browser connections; end the Claude browser
   session to cut one that is open.

   **On a Mac, sbxw keeps the host awake** while Remote Control is on in at
   least one session (`caffeinate -i -s`, tied to the daemon). On battery at or
   below `keep_awake_min_battery` (5 %) it lets go, so a forgotten session never
   drains the Mac flat. Below `battery_warn_below` (20 %) the agent is told on
   your next prompt, and passes it on, since claude.ai does not show the Mac's
   battery. A closed lid on battery still sleeps whatever is held; for that,
   plug in, or see `pmset disablesleep`. `keep_awake = "always"` or `"off"`
   changes the rule.

<details>
<summary>How the OAuth token gets in</summary>

On creation, and on a stopped sandbox, the credentials file goes in through a
generated **mixin kit** (`sbx create --kit` / `sbx kit add`). On a running
sandbox it is written directly with `sbx exec`, because `sbx kit add` recreates
the container and would kill attached sessions.

That kit lives at `~/.sbxw/state/kits/<name>-oauth/` (`0600` file, `0700`
directory) for as long as the sandbox exists. `sbxw rm` deletes it. It cannot be
a temporary directory: sbx re-resolves every kit by its original path on each
container swap, so a missing kit directory breaks every later `sbx kit add`,
with an error naming the wrong kit:

```text
ERROR: re-resolve original kit 0 ("/var/folders/…/sbxw-oauth-kit-36226"):
       kit reference "…": path does not exist
```

Sandboxes created by an older sbxw may still carry such a reference. `sbxw up`
recognises this exact failure, restores the kit at the path sbx asks for, and
retries once.

</details>

For non-secret variables, use `[env]` in `sbxw.toml`
([Configuration](configuration.md#environment-variables)). To move existing
secrets into sbx, use `sbx secret import`.

## Optional extras

| Extra | How |
|---|---|
| Shell completion | `source <(sbxw completion zsh)` (bash, zsh, fish, elvish, powershell) |
| SSH and remote editors | `sbxw ssh --setup` once. See [SSH](ssh.md) |
| Chrome / Edge side panel | `sbxw extension`, then *Load unpacked*. See [Chat](chat.md#the-browser-side-panel) |
| macOS notch companion | Offered by the installer. See [Dynamic Island](island.md) |
| macOS desktop app | `sbxw-desktop-macos.zip` on the release page. See [The desktop app](#the-desktop-app) |
| Your host's skills in every sandbox | `sbxw skills import`. See [Kits and skills](kits-and-skills.md#shared-skills) |

## The desktop app

A native macOS app with the same panes, boards and approvals as the web UI. It
talks to a running sbxw daemon (`127.0.0.1:7681`, with the token in
`~/.sbxw/run/ui-token`); it does not start one, so run `sbxw` first.

From a release: the install script offers it on macOS ("Install the sbxw
desktop app?") and puts `sbxw.app` in `~/Applications`, after checking its
checksum. A release whose desktop build failed has none, and the installer says
so. By hand:

```bash
# Download sbxw-desktop-macos.zip from the release page, then:
ditto -x -k sbxw-desktop-macos.zip ~/Applications
xattr -dr com.apple.quarantine ~/Applications/sbxw.app   # ad-hoc signed, not notarized
open ~/Applications/sbxw.app
```

From source (any release, and Linux):

```bash
cd desktop && cargo run --release
```

`--daemon ADDR` and `--token-file PATH` point it at another daemon.
`desktop/packaging/build-app.sh` builds the same `sbxw.app` bundle locally.

## Updating

```bash
sbxw update            # install the latest release over this binary
sbxw update --check    # only check
```

`sbxw update` also refreshes the browser extension folder. On macOS it updates
an installed `SbxwIsland.app` when the release has a newer build, and relaunches
it if it was running. `--no-island` leaves the app alone.

It also updates an installed `sbxw.app` (the desktop app) when the release has
a newer one; a running desktop app is not restarted: quit and reopen it. When
the desktop app is not installed, `sbxw update` asks once, on a terminal:

```
The sbxw desktop app is available (v4.4.0). Install it in /Users/you/Applications? [Y/n]
```

Yes (or Enter) installs it where `install.sh` would, checked against the
release's signed checksums first. No is remembered in
`~/.sbxw/desktop-app-declined`, and you are not asked again. Without a terminal,
and with `--check`, nothing is installed; it prints
`desktop app  v4.4.0 available, not installed (sbxw update --desktop installs it)`.

- `--desktop` installs or updates the desktop app without asking, and forgets
  an earlier no.
- `--no-desktop` leaves it alone and never asks.

The island and desktop step is run by the new binary, once it is in place, so
an update always uses the new release's rules for them. Updating from sbxw
4.3.0 or older runs the old rules one last time, which never offer the desktop
app: run `sbxw update` a second time, or `sbxw update --desktop`, to get it.

The web UI shows both versions, `sbx` and `sbxw`, at the foot of the sidebar.

### Upgrading sbx

sbxw notices when sbx changes and says, once, what the upgrade costs. For sbx
0.54: it rewrites the `*.sbx` SSH block if you have one ([SSH](ssh.md)), kits
may ask again to confirm their permissions, and a sandbox whose saved mount now
resolves to another folder will not start until that mount is removed and added
again. A folder added in sbxw: in the sandbox's menu, **Folders**, then
**Remove** (a stopped sandbox takes it), start the sandbox and add the folder
again ([Folders of a sandbox](web-ui.md#folders-of-a-sandbox)). Another mount:
`sbx umount` it, then mount it again. If HTTPS from sandboxes stalls behind a firewall or a TLS-inspecting
proxy after the upgrade, turn off post-quantum key exchange:
`sbx settings set tls.postQuantumKeyExchange false`, then `sbx daemon restart`
(on sbx 0.55.2 or newer, never 0.55.0 or 0.55.1: see below).

For sbx 0.55: a client refuses a daemon of another build, so after the upgrade
sbx may ask for `sbx daemon restart`. **Do that on 0.55.2 or newer only**: the
daemon restart of 0.55.0 and 0.55.1 can remove existing sandboxes (fixed in
0.55.2). While sbx is 0.55.0 or 0.55.1, every sbxw command, `sbxw doctor`, and
the daemon's `/api/health` and `/api/state` (`sbx_warning`) say so; sbxw never
upgrades sbx or restarts its daemon. 0.55 also puts a custom secret only into
the usual auth headers (Authorization, X-Api-Key…), only over HTTPS, and only
when it has at least 8 characters (Setup → Secrets says so when you store a
shorter one); reads its settings only from `sbx settings` (the
`DOCKER_SANDBOXES_KIT_*`, `_SSH_*`, `_MODEL_PROVIDERS` and
`_CLIPBOARD_IMAGE_PASTE` variables are ignored; `kit.allowLocalKits` must stay
true, since every sbxw kit is a local one); refuses a workspace or mount that
overlaps its own state (a home folder as workspace can) and a port mapping
that overlaps another on the same host port, a stopped sandbox's included.

sbxw works with sbx 0.51 to 0.55; on 0.55, use 0.55.2 or newer.
