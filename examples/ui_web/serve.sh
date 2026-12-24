#!/usr/bin/env sh
# Build both `examples/ui_web/ui_web.wasm` (Todo) and `examples/ui_web/gallery.wasm`
# (25-Widget Gallery) and serve them locally.
set -eu

DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$DIR/../.." && pwd)
PORT=${PORT:-8080}
ULTRAC=${ULTRAC:-ultrac}

echo "Building $DIR/ui_web.wasm..."
"$ULTRAC" build --target wasm "$DIR/main.ultra" --lib-dir "$ROOT/lib" -o "$DIR/ui_web.wasm"

echo "Building $DIR/gallery.wasm..."
"$ULTRAC" build --target wasm "$DIR/gallery.ultra" --lib-dir "$ROOT/lib" -o "$DIR/gallery.wasm"

echo "Serving UltraLang UI Web Host:"
echo "  Todo demo:         http://127.0.0.1:${PORT}/?app=todo"
echo "  25-Widget Gallery: http://127.0.0.1:${PORT}/?app=gallery"
echo "  WebGL2 mode:       http://127.0.0.1:${PORT}/?app=gallery&renderer=webgl2"
exec python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$DIR"
