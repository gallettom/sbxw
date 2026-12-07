#!/usr/bin/env bash
# Install the pinned agent skills, and what they run on.
# Idempotent: every step checks before it acts, and a failed step is
# reported and skipped rather than failing the container start.
# No dollar-brace anywhere: kit `content` fields reject it.
set -uo pipefail
info() { echo "  [agent-skills] $*"; }

# ── Startup marker ───────────────────────────────────────────────────
# Left when this script ends, however it ends, with the boot it ran in:
# how sbxw knows the install is over before it saves a template (a process
# list cannot tell "not started yet" from "finished"). Removed first, so a
# marker from an earlier start is never read as this one's.
SBXW_DONE="$HOME/.sbxw/startup/$(echo "$0" | tr / _).done"
mkdir -p "$HOME/.sbxw/startup" && rm -f "$SBXW_DONE"
trap 'cat /proc/sys/kernel/random/boot_id > "$SBXW_DONE" 2>/dev/null' EXIT

BASE=/home/agent/.sbxw/agent-skills
BIN=/home/agent/.local/bin
# A Playwright build from before the kit took Chromium from apt, if any.
PW_BROWSERS=/home/agent/.cache/ms-playwright
ENV_FILE=/etc/sandbox-persistent.sh
mkdir -p "$BASE" "$BIN"

# ── The sbxw host cache ──────────────────────────────────────────────
# sbxw mounts ~/.sbxw/cache into the sandboxes it creates and
# names it in SBXW_CACHE: what was downloaded once (apt packages and
# lists, Chromium among them, the skill tarballs) is copied from there instead of fetched again.
# Only the sandbox sbxw's daemon fills it from (its own, which nobody
# works in) sees it writable, with SBXW_CACHE_FILL=1. printenv, not the
# variable: set -u, and no dollar-brace defaults in kit content.
CACHE=""; FILL=""
SBXW_CACHE="$(printenv SBXW_CACHE)"
if [ -n "$SBXW_CACHE" ] && [ -d "$SBXW_CACHE" ]; then
  CACHE="$SBXW_CACHE/$(dpkg --print-architecture 2>/dev/null)-$(. /etc/os-release 2>/dev/null; echo "$VERSION_CODENAME")"
  if [ "$(printenv SBXW_CACHE_FILL)" = 1 ]; then
    FILL=1; mkdir -p "$CACHE/apt/partial" "$CACHE/apt-lists" "$CACHE/tarballs"
  fi
  [ -d "$CACHE" ] || CACHE=""
fi

# ── Pins. Move one to update: the next container start fetches it. ───
ARCHIFY_REPO=tt-a1i/archify
ARCHIFY_REV=73aaa0696e8f72c232ea710e6fa94fd953f3e773   # v3.0.1
BRAG_REPO=latent-spaces/brag
BRAG_REV=7079945d391573edebe48fdc0a23b39c4b4e8726      # v0.4.0
ADHD_REPO=ayghri/i-have-adhd
ADHD_REV=1ecea1993b7fce257ffbd686c070948b5e07eda6      # main, 2026-10-11
POCOCK_REPO=mattpocock/skills
POCOCK_REV=49dd158d1076134a641b33efb035946536778336    # main, 2026-10-09
ANTHROPIC_REPO=anthropics/skills
ANTHROPIC_REV=dbd4588f9e1033efb41dad4bef2f7947c8993d44 # main, 2026-10-09
# modern-web-guidance is pinned by npm version and the tarball's sha512:
# its CLI (search, retrieve) ships only on npm, not in the git repository.
MWG_VERSION=1.0.0
MWG_SHA512=bda7c86700bc012e908ccdb2ca87e565b9dcee7dff4d538c2db10c45d3d3c1c172d1ff7f4eaf2ce6b250f1422a46dd8a3e5f62c6b6afc9a311e274c6b94adc9a

# fetch REPO REV TARGET... — each TARGET is "subdir:dest". One tarball
# per repository, unpacked once, and a dest is swapped in whole, so a
# failed download leaves the previous install untouched.
fetch() {
  repo="$1"; rev="$2"; shift 2
  stale=""
  for t in "$@"; do
    IFS=: read -r sub name <<< "$t"
    have=""; read -r have 2>/dev/null < "$BASE/$name/.sbxw-rev"
    [ "$have" = "$rev" ] || stale=1
  done
  if [ -z "$stale" ]; then info "$repo already at $rev"; return 0; fi
  tmp="$(mktemp -d)"
  tarball="$CACHE/tarballs/$(echo "$repo" | tr / _)-$rev.tar.gz"
  if [ -n "$CACHE" ] && [ -f "$tarball" ]; then
    tar -xzf "$tarball" -C "$tmp" || { info "the cached $repo@$rev is unreadable"; rm -rf "$tmp"; return 1; }
  elif [ -n "$FILL" ]; then
    if ! { curl -fsSL "https://codeload.github.com/$repo/tar.gz/$rev" -o "$tarball.part" && mv "$tarball.part" "$tarball" && tar -xzf "$tarball" -C "$tmp"; }; then
      info "could not download $repo@$rev"; rm -rf "$tmp" "$tarball.part"; return 1
    fi
  elif ! curl -fsSL "https://codeload.github.com/$repo/tar.gz/$rev" | tar -xz -C "$tmp"; then
    info "could not download $repo@$rev — keeping what is installed (is codeload.github.com allowed?)"
    rm -rf "$tmp"; return 1
  fi
  top="$(find "$tmp" -mindepth 1 -maxdepth 1 -type d | head -1)"
  for t in "$@"; do
    IFS=: read -r sub name <<< "$t"
    dest="$BASE/$name"
    if [ ! -f "$top/$sub/SKILL.md" ]; then
      info "$repo@$rev has no $sub/SKILL.md — skipped"; continue
    fi
    rm -rf "$dest.new" && cp -a "$top/$sub" "$dest.new" \
      && echo "$rev" > "$dest.new/.sbxw-rev" \
      && rm -rf "$dest" && mv "$dest.new" "$dest" \
      && info "$name -> $dest ($rev)"
  done
  rm -rf "$tmp"
}

# fetch_mwg — GoogleChrome/modern-web-guidance from npm: its two skills,
# modern-web-guidance (with the offline search CLI and its guides) and
# chrome-extensions. Telemetry is removed, not just switched off: the
# CLI's only network use is a `watchdog/` child process that posts usage
# (queries, guide ids, agent name) to play.googleapis.com, so that
# directory is deleted from the copy; the CLI runs fine without it (it
# also gets DISABLE_TELEMETRY=1 from its wrapper and the environment).
fetch_mwg() {
  rm -rf "$BASE/modern-web-guidance/watchdog"
  have=""; read -r have 2>/dev/null < "$BASE/modern-web-guidance/.sbxw-rev"
  have2=""; read -r have2 2>/dev/null < "$BASE/chrome-extensions/.sbxw-rev"
  if [ "$have" = "$MWG_VERSION" ] && [ "$have2" = "$MWG_VERSION" ]; then
    info "modern-web-guidance already at $MWG_VERSION"; return 0
  fi
  tmp="$(mktemp -d)"; tgz="$tmp/mwg.tgz"
  cached="$CACHE/tarballs/modern-web-guidance-$MWG_VERSION.tgz"
  if [ -n "$CACHE" ] && [ -f "$cached" ]; then
    cp "$cached" "$tgz"
  elif ! curl -fsSL "https://registry.npmjs.org/modern-web-guidance/-/modern-web-guidance-$MWG_VERSION.tgz" -o "$tgz"; then
    info "could not download modern-web-guidance@$MWG_VERSION — keeping what is installed (is registry.npmjs.org allowed?)"
    rm -rf "$tmp"; return 1
  fi
  if [ "$(sha512sum "$tgz" | cut -d' ' -f1)" != "$MWG_SHA512" ]; then
    info "modern-web-guidance@$MWG_VERSION does not match its pinned sha512 — not installed"
    rm -rf "$tmp"; return 1
  fi
  [ -n "$FILL" ] && [ ! -f "$cached" ] && cp "$tgz" "$cached.part" && mv "$cached.part" "$cached"
  tar -xzf "$tgz" -C "$tmp" || { info "modern-web-guidance@$MWG_VERSION is unreadable"; rm -rf "$tmp"; return 1; }
  rm -rf "$tmp/package/skills/modern-web-guidance/watchdog"
  for name in modern-web-guidance chrome-extensions; do
    src="$tmp/package/skills/$name"; dest="$BASE/$name"
    if [ ! -f "$src/SKILL.md" ]; then info "modern-web-guidance@$MWG_VERSION has no $name/SKILL.md — skipped"; continue; fi
    rm -rf "$dest.new" && cp -a "$src" "$dest.new" \
      && echo "$MWG_VERSION" > "$dest.new/.sbxw-rev" \
      && rm -rf "$dest" && mv "$dest.new" "$dest" \
      && info "$name -> $dest ($MWG_VERSION, telemetry removed)"
  done
  rm -rf "$tmp"
}

# The six sources are independent: fetched side by side, and
# waited for at the end. Each writes only its own dests.
fetch "$ARCHIFY_REPO" "$ARCHIFY_REV" archify:archify &
fetch "$BRAG_REPO" "$BRAG_REV" skills/brag:brag skills/brag-slim:brag-slim &
fetch "$ADHD_REPO" "$ADHD_REV" skills/i-have-adhd:i-have-adhd &
fetch "$POCOCK_REPO" "$POCOCK_REV" skills/productivity/handoff:handoff \
  skills/productivity/grill-me:grill-me skills/productivity/grilling:grilling &
fetch "$ANTHROPIC_REPO" "$ANTHROPIC_REV" skills/frontend-design:frontend-design &
fetch_mwg &

# Another kit's startup may hold apt's lock at the same moment (sbx starts
# them side by side): wait for it rather than fail on it.
APT_WAIT="-o DPkg::Lock::Timeout=120"
# apt_install ARGS... — `apt-get install` that refreshes the package
# lists only when no kit has done so in the last hour (the stamp is
# shared with the other bundled kits), and once more if the install
# fails on lists that turned out to be stale.
APT_STAMP=/home/agent/.cache/sbxw-apt-updated
apt_update() {
  if [ "$1" != force ] && [ -n "$(find "$APT_STAMP" -mmin -60 2>/dev/null)" ]; then return 0; fi
  # Lists under a week old from the cache instead of the network.
  if [ "$1" != force ] && [ -z "$FILL" ] && [ -n "$CACHE" ] && [ -n "$(find "$CACHE/apt-lists/.stamp" -mmin -10080 2>/dev/null)" ] \
      && sudo cp "$CACHE"/apt-lists/*_* /var/lib/apt/lists/ 2>/dev/null; then
    mkdir -p "$(dirname "$APT_STAMP")" && touch "$APT_STAMP"; return 0
  fi
  sudo apt-get $APT_WAIT update -qq >/dev/null 2>&1 || return 1
  mkdir -p "$(dirname "$APT_STAMP")" && touch "$APT_STAMP"
  if [ -n "$FILL" ]; then
    find /var/lib/apt/lists -maxdepth 1 -type f -name '*_*' -exec cp {} "$CACHE/apt-lists/" \; 2>/dev/null
    touch "$CACHE/apt-lists/.stamp"
  fi
}
# Packages: the filling sandbox downloads into the cache; the others
# seed apt's own archive dir from it (apt checks each file's hash
# against the lists, and downloads whatever does not match).
apt_cache_opt() {
  if [ -n "$FILL" ]; then echo "-o Dir::Cache::Archives=$CACHE/apt"; return; fi
  [ -n "$CACHE" ] && sudo cp -n "$CACHE"/apt/*.deb /var/cache/apt/archives/ 2>/dev/null
  echo ""
}
apt_install() {
  apt_update fresh || { info "apt-get update failed (are the apt mirrors in network_allow?)"; return 1; }
  opt="$(apt_cache_opt)"
  sudo DEBIAN_FRONTEND=noninteractive apt-get $APT_WAIT install $opt -y -qq --no-install-recommends "$@" >/dev/null 2>&1 && return 0
  apt_update force && sudo DEBIAN_FRONTEND=noninteractive apt-get $APT_WAIT install $opt -y -qq --no-install-recommends "$@" >/dev/null 2>&1
}

# ── Headless Chromium, for the shared browser, archify's browser gate
#    and Hyperframes ────────────────────────────────────────────────
# apt's own package: Debian's, or the Docker Hardened Images build apt
# prefers when both repositories carry it. The mirrors are hosts the image
# already uses, there are arm64 builds as well as amd64, and apt brings the
# libraries Chromium links against and its security updates.
# Not Playwright's build, as before: Playwright now serves Chrome for
# Testing, and that download goes through storage.googleapis.com, a host
# far too wide to allow for one file. A sandbox made before the change
# keeps the Playwright build it has (found after apt's, never fetched
# again); with neither, apt installs one.
find_chrome() {
  if [ -x /usr/bin/chromium ]; then echo /usr/bin/chromium; return; fi
  ls -d "$PW_BROWSERS"/chromium-*/chrome-linux*/chrome 2>/dev/null | sort -V | tail -1
}
CHROME="$(find_chrome)"

# ── Chromium and FFmpeg (for /brag's poster frame and final mux), in a
#    single apt call ────────────────────────────────────────────────
PKGS=""
if [ -n "$CHROME" ]; then
  info "chromium already installed"
else
  info "installing chromium…"
  # Two fonts with it: pages are drawn with Liberation, and emoji are boxes
  # without a colour emoji font.
  PKGS="chromium fonts-liberation fonts-noto-color-emoji"
fi
if command -v ffmpeg >/dev/null 2>&1; then
  info "ffmpeg already installed"
else
  info "installing ffmpeg…"
  PKGS="$PKGS ffmpeg"
fi
if [ -n "$PKGS" ]; then
  # $PKGS unquoted on purpose: one word per package.
  if apt_install $PKGS; then
    info "installed:$PKGS"
  else
    info "apt install failed for:$PKGS (are deb.debian.org, security.debian.org and dhi.io allowed?)"
  fi
  command -v ffmpeg >/dev/null 2>&1 || info "ffmpeg is not installed — /brag will say so when it needs it"
  CHROME="$(find_chrome)"
fi

# ── The Vulkan loader, beside apt's Chromium ─────────────────────────
# A page's WebGL is SwiftShader (no GPU here) behind a Vulkan loader, and
# Chromium looks for that loader (libvulkan.so.1) in its own directory
# only. Debian's package ships one there; the Docker Hardened Images build
# does not, and without it no page gets a WebGL context. The system's
# loader does the job: linked in, never copied, and left alone when the
# package has its own. (The video-3d kit makes the same link.)
CHROME_DIR=/usr/lib/chromium
if [ -x "$CHROME_DIR/chromium" ] && [ ! -e "$CHROME_DIR/libvulkan.so.1" ]; then
  find_loader() { ls /usr/lib/*-linux-gnu/libvulkan.so.1 2>/dev/null | head -1; }
  LOADER="$(find_loader)"
  if [ -z "$LOADER" ] && apt_install libvulkan1; then LOADER="$(find_loader)"; fi
  if [ -n "$LOADER" ] && sudo ln -s "$LOADER" "$CHROME_DIR/libvulkan.so.1"; then
    info "vulkan loader linked beside chromium ($LOADER)"
  else
    info "no Vulkan loader for chromium: pages get no WebGL"
  fi
fi

# `--no-sandbox` is not optional here: Chrome's own sandbox needs user
# namespaces the container does not grant to a non-root user.
# A launch costs most of a second, so it is done once per binary: the
# stamp names the binary that last started, and a restart that finds
# the same one and its wrapper in place skips it.
CHROME_OK="$BASE/.chromium-ok"
have_ok=""; read -r have_ok 2>/dev/null < "$CHROME_OK"
if [ -n "$CHROME" ] && [ "$have_ok" = "$CHROME" ] && [ -x "$BIN/chromium" ]; then
  info "chromium already set up -> $BIN/chromium"
  HAVE_CHROME=1
elif [ -n "$CHROME" ] && "$CHROME" --headless=new --no-sandbox --disable-gpu --dump-dom about:blank >/dev/null 2>&1; then
  printf '#!/bin/sh\nexec "%s" --no-sandbox "$@"\n' "$CHROME" > "$BIN/chromium"
  chmod 0755 "$BIN/chromium"
  echo "$CHROME" > "$CHROME_OK"
  info "chromium -> $BIN/chromium"
  HAVE_CHROME=1
else
  [ -n "$CHROME" ] && info "chromium is installed but does not start — archify's browser gate will report skipped"
  # A Playwright build from before that no longer starts is removed, so the
  # next start installs apt's instead of finding this one for ever.
  case "$CHROME" in "$PW_BROWSERS"/*)
    rm -rf "$PW_BROWSERS"/chromium-* "$PW_BROWSERS"/chromium_headless_shell-*
    info "the old Playwright chromium is removed — the next start installs apt's" ;;
  esac
  rm -f "$BIN/chromium" "$CHROME_OK"
  HAVE_CHROME=""
fi

# ── Environment, for every later shell the agent opens ───────────────
# Rewritten between fences, so re-running replaces rather than appends.
# The browser lines are left out when there is no browser to point at:
# archify treats a set but broken ARCHIFY_CHROME as a failure, an absent
# one as "skipped". DISABLE_TELEMETRY=1 is always there, so an agent that
# runs `npx modern-web-guidance@latest` despite its command still sends
# nothing (other CLIs that read the same variable also go quiet).
BEGIN="# >>> sbxw agent-skills >>>"
END="# <<< sbxw agent-skills <<<"
if [ -f "$ENV_FILE" ]; then
  tmpenv="$(mktemp)"
  sed "/^$BEGIN\$/,/^$END\$/d" "$ENV_FILE" > "$tmpenv"
  {
    echo "$BEGIN"
    echo "export DISABLE_TELEMETRY=1"
    if [ -n "$HAVE_CHROME" ]; then
      echo "export ARCHIFY_CHROME=$BIN/chromium"
      echo "export HYPERFRAMES_BROWSER_PATH=$BIN/chromium"
    fi
    echo "$END"
  } >> "$tmpenv"
  if ! cmp -s "$tmpenv" "$ENV_FILE"; then
    { cat "$tmpenv" > "$ENV_FILE"; } 2>/dev/null || sudo tee "$ENV_FILE" < "$tmpenv" >/dev/null \
      || info "could not update $ENV_FILE"
  fi
  rm -f "$tmpenv"
fi

wait   # the skill fetches
[ -n "$FILL" ] && touch "$CACHE/.filled-agent-skills"
info "done."
