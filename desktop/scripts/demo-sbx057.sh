#!/usr/bin/env bash
# What sbx 0.56 and 0.57 added, headless, from fixtures/shell/sbx-057.json
# (no daemon), in the whole window at 1440x900:
#   volumes        the Templates dialog scrolled to its Volumes section: a
#                  removed sandbox's volumes with Remove, an existing one's
#                  with its quiet line, one whose listing failed
#   recreate-kits  the Recreate with kits dialog, from tidepool's row menu
#   unusable-row   moss, which sbx lists as unusable: its row and its menu
#                  (Save as template, Remove)
# and, from fixtures/setup/full.json, in Setup's "Secrets and sign-in" tab:
#   secret-headers  the "Other services" card: the Headers field of the add
#                   form with a name typed, and "Set headers…" opened on a
#                   stored secret
#   plaintext-http  the "Credentials over plain HTTP" card, and the core's
#                   dialog asked toward localhost
#
#   desktop/scripts/demo-sbx057.sh [volumes|recreate-kits|unusable-row|secret-headers|plaintext-http]...
#
# Out: $SBXW_SHOTS/sbx-057/desktop-<mark>.png, with the element tree beside
# each; fails when a shot lacks what it is for.
set -euo pipefail
source "$(dirname "$0")/lib.sh"
shots="$shots_root/sbx-057"; mkdir -p "$shots"
build
fx="$here/fixtures/shell/sbx-057.json"
setup_fx="$here/fixtures/setup/full.json"
marks=("$@"); [ ${#marks[@]} -eq 0 ] && marks=(volumes recreate-kits unusable-row secret-headers plaintext-http)

snap() { # <mark> <key that must be drawn> <script json>
  local name="desktop-$1" must="$2"
  printf '%s\n' "$3" >"$shots/$name.script.json"
  SHOT_SIZE=1440x900 run_app "$shots/$name.log" --fixture "$fx" --snap "$shots/$name.png" --tree "$shots/$name.tree.json" \
    --script "$shots/$name.script.json" --at "mark:end+0.4"
  grep -q "\"$must\"" "$shots/$name.tree.json" || { echo "FAIL: $name: $must is not drawn" >&2; exit 1; }
  echo "$shots/$name.png"
}

for m in "${marks[@]}"; do
  case "$m" in
    volumes)
      # moss's menu opens the Templates dialog; the wheel brings Volumes up.
      snap volumes vol-rm-driftwood '{"events": [
        {"t": 0.2, "type": "mark", "name": "wait:extra-sandbox-moss"}, {"t": 0.3, "type": "tap", "key": "extra-sandbox-moss"},
        {"t": 0.5, "type": "mark", "name": "wait:extra-sandbox-moss-save-template"}, {"t": 0.6, "type": "tap", "key": "extra-sandbox-moss-save-template"},
        {"t": 0.8, "type": "mark", "name": "wait:tpl-save"},
        {"t": 1.0, "type": "scroll", "x": 720, "y": 500, "dy": -900},
        {"t": 1.4, "type": "mark", "name": "end"}]}' ;;
    recreate-kits)
      snap recreate-kits rk-confirm '{"events": [
        {"t": 0.2, "type": "mark", "name": "wait:extra-sandbox-tidepool"}, {"t": 0.3, "type": "tap", "key": "extra-sandbox-tidepool"},
        {"t": 0.5, "type": "mark", "name": "wait:extra-sandbox-tidepool-recreate-kits"}, {"t": 0.6, "type": "tap", "key": "extra-sandbox-tidepool-recreate-kits"},
        {"t": 0.8, "type": "mark", "name": "wait:rk-confirm"},
        {"t": 1.1, "type": "mark", "name": "end"}]}' ;;
    unusable-row)
      snap unusable-row extra-sandbox-moss-save-template '{"events": [
        {"t": 0.2, "type": "mark", "name": "wait:extra-sandbox-moss"}, {"t": 0.3, "type": "tap", "key": "extra-sandbox-moss"},
        {"t": 0.5, "type": "mark", "name": "wait:extra-sandbox-moss-save-template"},
        {"t": 0.9, "type": "mark", "name": "end"}]}' ;;
    secret-headers)
      # Settings, the wheel down to "Other services", a header typed in the
      # add form, then "Set headers…" on the stored secret and two names.
      fx="$setup_fx" snap secret-headers secret-headers-set '{"events": [
        {"t": 0.2, "type": "mark", "name": "wait:rail-setup"}, {"t": 0.3, "type": "tap", "key": "rail-setup"},
        {"t": 0.5, "type": "mark", "name": "wait:secret-add"},
        {"t": 0.7, "type": "scroll", "x": 720, "y": 500, "dy": -'"${HEADERS_SCROLL:-1780}"'},
        {"t": 1.0, "type": "tap", "key": "secret-headers"}, {"t": 1.1, "type": "type", "every": 0.01, "text": "X-Example-Token"},
        {"t": 1.5, "type": "tap", "key": "secret-headers-open-OPENAI_KEY"},
        {"t": 1.7, "type": "mark", "name": "wait:secret-headers-new"}, {"t": 1.8, "type": "tap", "key": "secret-headers-new"},
        {"t": 1.9, "type": "type", "every": 0.01, "text": "X-Example-Token, Authorization"},
        {"t": 2.6, "type": "mark", "name": "end"}]}' ;;
    plaintext-http)
      # The card under it, and the dialog its "Allow localhost…" raises.
      fx="$setup_fx" snap plaintext-http cf-confirm '{"events": [
        {"t": 0.2, "type": "mark", "name": "wait:rail-setup"}, {"t": 0.3, "type": "tap", "key": "rail-setup"},
        {"t": 0.5, "type": "mark", "name": "wait:plain-http-localhost"},
        {"t": 0.7, "type": "scroll", "x": 720, "y": 500, "dy": -'"${PLAIN_SCROLL:-2100}"'},
        {"t": 1.0, "type": "tap", "key": "plain-http-localhost"},
        {"t": 1.2, "type": "mark", "name": "wait:cf-confirm"},
        {"t": 1.6, "type": "mark", "name": "end"}]}' ;;
    *) echo "unknown mark $m (volumes, recreate-kits, unusable-row, secret-headers, plaintext-http)" >&2; exit 2 ;;
  esac
done
