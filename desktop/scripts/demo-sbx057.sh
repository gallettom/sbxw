#!/usr/bin/env bash
# What sbx 0.56 and 0.57 added, headless, from fixtures/shell/sbx-057.json
# (no daemon), in the whole window at 1440x900:
#   volumes        the Templates dialog scrolled to its Volumes section: a
#                  removed sandbox's volumes with Remove, an existing one's
#                  with its quiet line, one whose listing failed
#   recreate-kits  the Recreate with kits dialog, from tidepool's row menu
#   unusable-row   moss, which sbx lists as unusable: its row and its menu
#                  (Save as template, Remove)
#
#   desktop/scripts/demo-sbx057.sh [volumes|recreate-kits|unusable-row]...
#
# Out: $SBXW_SHOTS/sbx-057/desktop-<mark>.png, with the element tree beside
# each; fails when a shot lacks what it is for.
set -euo pipefail
source "$(dirname "$0")/lib.sh"
shots="$shots_root/sbx-057"; mkdir -p "$shots"
build
fx="$here/fixtures/shell/sbx-057.json"
marks=("$@"); [ ${#marks[@]} -eq 0 ] && marks=(volumes recreate-kits unusable-row)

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
    *) echo "unknown mark $m (volumes, recreate-kits, unusable-row)" >&2; exit 2 ;;
  esac
done
