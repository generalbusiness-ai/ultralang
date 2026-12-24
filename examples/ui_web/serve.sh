#!/usr/bin/env sh
# Build examples/ui_web/main.ultra to WebAssembly and serve locally.
set -eu
DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$DIR/../.." && pwd)
ULTRAC="${ULTRAC_BIN:-ultrac}"
PORT="${PORT:-8080}"

"$ULTRAC" build --target wasm "$DIR/main.ultra" --lib-dir "$ROOT/lib" -o "$DIR/ui_web.wasm"
echo "Built $DIR/ui_web.wasm ($(wc -c < "$DIR/ui_web.wasm" | tr -d ' ') bytes)"
echo "Serving at http://127.0.0.1:$PORT/ (Canvas 2D) or http://127.0.0.1:$PORT/?renderer=webgl2"
exec python3 -m http.server "$PORT" --directory "$DIR"
