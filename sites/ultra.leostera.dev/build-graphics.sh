#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
repo="$(cd ../.. && pwd)"
export ULTRA_LIB_PATH="${ULTRA_LIB_DIR:-$repo/lib}"
uc="${ULTRAC_BIN:-ultrac}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
output="${GRAPHICS_WASM_DIR:-wasm/examples}"
mkdir -p "$output"

build_example() {
  local slug=$1 w=$2 h=$3 init=$4 run=$5
  shift 5
  local sources=() i after="" input=""
  if [[ "$slug" == snake ]]; then input="web_turn_apply keys"; fi
  if [[ "$slug" == doomlike ]]; then input="web_preview_keys keys (animated*(reg_get web_remaining))"; fi
  if [[ "$slug" == synth_seq ]]; then after=web_playhead; fi
  for i; do sources+=("$repo/examples/$slug/$i.ultra"); done
  {
    awk -v slug="$slug" -f src/graphics/browser.awk "${sources[@]}"
    cat <<EOF
reg web_color 0..4294967295 0
reg web_frames 0..2147483647 0
reg web_save 0..2147483647 0
EOF
    sed -e "s/WEB_W/$w/g" -e "s/WEB_H/$h/g" src/graphics/framebuffer.ultra src/graphics/phosphor.ultra
    cat src/graphics/controls.ultra src/graphics/audio.ultra
    if [[ -f "src/graphics/$slug.ultra" ]]; then cat "src/graphics/$slug.ultra"; fi
    if [[ "$slug" == galaga || "$slug" == asteroids ]]; then cat src/graphics/space.ultra; fi
    cat "src/graphics/hud/$slug.ultra"
    cat <<EOF
io web_start () # @effects(read,write,alloc,state,trap)
  web_tables
  web_init_audio
  $init
  art_init
  return buf_alloc 1280
io web_frame (ren, raw, animated) # @effects(read,write,alloc,state,trap)
  keys = raw + 512
  mem_copy keys raw 288
  web_filter keys
  $input
  reg_set web_frames ((reg_get web_frames) + 1)
  rect = keys + 256
  mxy = keys + 272
  $run
  art_step
  samples = web_mix
  $after
  web_after_frame animated
  return samples
io web_present (src, dst, reduced) # @effects(read,write,alloc,state,trap)
  reg_set fx_reduced reduced
  art_draw src dst
  return dst
EOF
  } | sed 's/[[:blank:]]*$//' > "$work/$slug.ultra"
  if ! "$uc" build --native --target wasm "$work/$slug.ultra" --lib-dir "$ULTRA_LIB_PATH" -o "$work/$slug.wasm"; then
    echo "Failed to compile $slug" >&2
    exit 1
  fi
  mkdir -p "${GRAPHICS_SOURCE_DIR:-examples}/$slug"
  cp "$work/$slug.ultra" "${GRAPHICS_SOURCE_DIR:-examples}/$slug/browser.ultra"
  cp "$work/$slug.wasm" "$output/$slug.wasm"
}
build_example snake 640 480 init_snake 'frame ren keys rect' schema logic render main
build_example tetris 480 640 '' 'frame ren keys rect' schema logic render main
build_example asteroids 640 480 init_asteroids 'frame ren keys rect' schema physics render main
build_example galaga 640 480 '' 'frame ren keys rect' schema gameplay render audio main
build_example life_studio 640 528 init_life 'frame ren keys rect mxy' schema sim ui main
build_example synth_seq 720 420 init_synth 'frame ren keys rect mxy' schema dsp ui main
build_example doomlike 640 360 '' 'update keys (keys+300)' schema world game ray render
