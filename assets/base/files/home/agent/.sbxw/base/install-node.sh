#!/bin/sh
# Node.js for sbxw's own tooling: the relay MCP server, the session hooks, the
# status line and the bundled kits' .mjs scripts all run on `node`, and sbx
# 0.51's Claude Code image (Docker Hardened Images, Debian 13) ships none.
#
# Runs once per sandbox, as root, before the agent starts (a lifecycle install
# hook). Never fails the create: sbxw reports a missing node itself, naming
# what does not work without it.
set -u
export DEBIAN_FRONTEND=noninteractive

have() { command -v "$1" >/dev/null 2>&1; }
# Also kept in the sandbox: sbx does not show an install hook's output, so
# "what did the Node.js install do?" has no other answer.
LOG=/var/log/sbxw-base.log
say() { printf 'sbxw-base: %s\n' "$*" >&2; printf '%s\n' "$*" >> "$LOG" 2>/dev/null; }

# apt looks up a DNS SRV record for each host it connects to
# (Acquire::EnableSrvRecords, on by default). Behind sbx's proxy that host is
# the proxy's, so every apt call asks for _http._tcp.gateway.docker.internal,
# and sbx 0.55 turns that name into a network approval the person has to
# answer. The name is never a real server: stop the lookup rather than allow
# it. Written before any apt call of this hook and of the other kits' startup
# scripts (which run after it), and before the early exit below, so a sandbox
# made from a template has it too. Harmless on any sbx; rewritten only when
# it differs.
APT_NO_SRV=/etc/apt/apt.conf.d/99sbxw-no-srv
APT_NO_SRV_TEXT='// Written by sbxw (base kit): no SRV lookup of the sandbox proxy host.
Acquire::EnableSrvRecords "false";'
if [ "$(cat "$APT_NO_SRV" 2>/dev/null)" != "$APT_NO_SRV_TEXT" ]; then
  if printf '%s\n' "$APT_NO_SRV_TEXT" > "$APT_NO_SRV" 2>/dev/null; then
    say "apt SRV lookups off ($APT_NO_SRV)"
  else
    say "could not write $APT_NO_SRV; apt may raise a network approval for the proxy's SRV name"
  fi
fi

if have node && have npm; then
  say "node $(node --version) already installed"
  exit 0
fi

# Not from sbxw's kit cache: an install hook runs without the sandbox's
# environment (no SBXW_CACHE, checked against sbx 0.53), so it cannot find
# it. A sandbox created from a template already has Node.js and stops above.
apt-get update -qq >/dev/null 2>&1 || say "apt-get update failed; trying the package lists the image has"

# The image's DHI repository carries versioned toolchains (nodejs-24); a
# plain Debian image has trixie's nodejs. Whichever is there first.
for pkg in nodejs-24 nodejs; do
  if apt-get install -y -qq --no-install-recommends "$pkg" >/dev/null 2>&1; then
    say "installed $pkg"
    # A versioned package may keep its binaries out of PATH.
    if ! have node; then
      bin=$(dpkg -L "$pkg" 2>/dev/null | grep -E '/bin/node$' | head -n 1)
      if [ -n "$bin" ]; then
        dir=$(dirname "$bin")
        for tool in node npm npx corepack; do
          [ -x "$dir/$tool" ] && ln -sf "$dir/$tool" "/usr/local/bin/$tool"
        done
      fi
    fi
    break
  fi
done

# npm/npx: the agent-skills kit's skills run tools with npx (hyperframes).
have npm || apt-get install -y -qq --no-install-recommends npm >/dev/null 2>&1 || true

if have node; then
  say "node $(node --version), npm $(npm --version 2>/dev/null || echo missing)"
else
  say "could not install Node.js — sbxw's hooks, relay and status line will not run in this sandbox"
fi
exit 0
