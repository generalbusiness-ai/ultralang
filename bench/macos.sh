#!/bin/bash
# Run from the repository root after the normal native bootstrap.
set -euo pipefail
work=${BENCH_WORK:?set BENCH_WORK to an external scratch directory}
[[ "$(uname -sm)" == "Darwin arm64" && -d "$work" && "$work" == /* && "$work" != / ]]
work=$(cd "$work" && pwd -P)
case "$work/" in "$(pwd -P)/"*) echo 'Output must be outside the source tree' >&2; exit 2;; esac
mkdir -p "$work/tmp" "$work/cache"
oracle=/dev/null
other=/dev/null
if [[ "$1" == "$work/run" && "${2:-}" == runtime || "$1" == "${JQ:-}" || "$1" == "${BJQ:-}" ]]; then
  oracle=${JQ:-/dev/null}
  other=${BJQ:-/dev/null}
fi
exec /usr/bin/env -i PATH='' ULTRA_LIB_PATH="$PWD/lib" ULTRA_ULTRAC="$ULTRA_ULTRAC" \
  TMPDIR="$work/tmp" XDG_CACHE_HOME="$work/cache" /usr/bin/sandbox-exec \
  -D "ROOT=$(pwd -P)" -D "WORK=$work" -D "CLI=$ULTRA" -D "S3=$ULTRA_ULTRAC" \
  -D "JQ=$oracle" -D "BJQ=$other" -f bench/macos.sb "$@"
