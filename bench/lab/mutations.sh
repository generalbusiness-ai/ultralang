#!/usr/bin/env bash
set -euo pipefail
work=${1:?absolute scratch directory}
[[ "$work" == /* && -d "$work" && ! -e "$work/controls.ultra" && ! -e "$work/redis-unsafe.ultra" && ! -e "$work/unsafe.ultra" ]]
# Reproduce a close that drops sockets while reporting success.
sed '/^tx STOP_CLEAN /,/^tx STOP_ERROR / {
  s/^guard phase == 2 && active_conns == 0$/guard phase == 2/
  /^phase = 3/i\
active_conns = 0
}' examples/ultraredis/schema.ultra > "$work/redis-unsafe.ultra"
sed 's|^use UltraEngine/runtime/editor/document/controls$|use ./controls|' tests/modelcheck/studio_history_spec.ultra > "$work/unsafe.ultra"
controls=pkg/UltraEngine/runtime/editor/document/controls.ultra
sed 's/if editing || (direction/if (direction/' "$controls" > "$work/controls.ultra"
if cmp -s "$controls" "$work/controls.ultra"; then echo "Missing Studio edit lock" >&2; exit 1; fi
