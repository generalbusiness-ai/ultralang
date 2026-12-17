#!/bin/sh
set -eu
DIR="$(cd "$(dirname "$0")" && pwd)"
OUT="$DIR/../galaga.ultra"
TMP="$(mktemp /tmp/galaga_cand.XXXXXX.ultra)"
cat "$DIR/00_schema.ultra" "$DIR/10_gameplay.ultra" "$DIR/20_render.ultra" "$DIR/30_audio.ultra" "$DIR/99_main.ultra" > "$TMP"
/tmp/ultra-bin/ultra check "$TMP"
mv "$TMP" "$OUT"
echo "ASSEMBLED & HOT-SWAPPED -> $OUT"
