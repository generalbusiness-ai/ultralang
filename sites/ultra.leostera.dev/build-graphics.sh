#!/usr/bin/env bash
set -euo pipefail
base="$PWD"
cd "$(dirname "$0")"
repo="$(cd ../.. && pwd)"
uc_arg=""
lib_arg=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --ultrac)  uc_arg="${2:-}"; shift 2 ;;
    --lib-dir) lib_arg="${2:-}"; shift 2 ;;
    -h|--help) echo "Usage: bash sites/ultra.leostera.dev/build-graphics.sh [--ultrac <path>] [--lib-dir <dir>]"; exit 0 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done
export ULTRA_LIB_PATH="${lib_arg:-${ULTRA_LIB_DIR:-$repo/lib}}"
uc="${uc_arg:-${ULTRAC_BIN:-ultrac}}"
# The compiler runs from a fresh directory. Resolve command-line paths
# before changing directories, preserving plain command names on PATH.
if [[ "$uc" == */* && "$uc" != /* ]]; then uc="$base/$uc"; fi
if [[ "$ULTRA_LIB_PATH" != /* ]]; then ULTRA_LIB_PATH="$base/$ULTRA_LIB_PATH"; fi
work="$(mktemp -d "${TMPDIR:-/tmp}/ultra-games.XXXXXX")"
trap 'rm -rf "$work"' EXIT
output="${GRAPHICS_WASM_DIR:-wasm/examples}"
mkdir -p "$output"

build_example() {
  local slug=$1 w=$2 h=$3 init=$4 run=$5
  shift 5
  local sources=() i after="" input="" use_live=1
  if [[ "$slug" == snake ]]; then input="web_turn_apply keys"; fi
  if [[ "$slug" == doomlike ]]; then input="web_preview_keys keys (animated*(reg_get web_remaining))"; fi
  if [[ "$slug" == synth_seq ]]; then after=web_playhead; fi
  for i; do
    if [[ ! -f "$repo/examples/$slug/$i.ultra" ]] || grep -q '^use ui/' "$repo/examples/$slug/$i.ultra"; then
      use_live=0
    fi
    sources+=("$repo/examples/$slug/$i.ultra")
  done
  # Keep the source capsule independent of the random staging directory.
  # This path also matches the command published on the example page.
  local source="sites/ultra.leostera.dev/examples/$slug/browser.ultra"
  local preserved="${GRAPHICS_SOURCE_DIR:-examples}/$slug/browser.ultra"
  if [[ ! -f "$preserved" ]]; then preserved="examples/$slug/browser.ultra"; fi
  mkdir -p "$work/${source%/*}"
  {
    if [[ "$use_live" -eq 1 ]]; then
      awk -v slug="$slug" -f src/graphics/browser.awk "${sources[@]}"
    elif [[ -f "$preserved" ]]; then
      awk '/^reg web_color /{exit} {print}' "$preserved"
    else
      echo "Missing source for $slug" >&2
      exit 1
    fi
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
fn web_start () effects(alloc,state,trap)
  web_tables
  web_init_audio
  $init
  art_init
  return buf_alloc 1280
fn web_frame (ren:ptr u32, raw:ptr u8, animated) effects(alloc,state,trap)
  keys = raw + 512
  mem_copy keys raw 288
  web_filter keys
  $input
  reg_set web_frames ((reg_get web_frames) + 1)
  rect = ptr_cast(i32, keys + 256)
  mxy = keys + 272
  $run
  art_step
  samples = web_mix
  $after
  web_after_frame animated
  return samples
fn web_present (src:ptr u32, dst:ptr u32, reduced) -> ptr u32 effects(alloc,state,trap)
  reg_set fx_reduced reduced
  art_draw src dst
  return dst
EOF
  } | sed 's/[[:blank:]]*$//' > "$work/$source"
  if ! (cd "$work" && "$uc" build --native --target wasm --deny-legacy-ptrs "$source" --lib-dir "$ULTRA_LIB_PATH" -o "$slug.wasm"); then
    echo "Failed to compile $slug" >&2
    exit 1
  fi
  mkdir -p "${GRAPHICS_SOURCE_DIR:-examples}/$slug"
  cp "$work/$source" "${GRAPHICS_SOURCE_DIR:-examples}/$slug/browser.ultra"
  cp "$work/$slug.wasm" "$output/$slug.wasm"
}
build_example snake 640 480 init_snake 'frame ren keys rect' schema logic render main
build_example asteroids 640 480 init_asteroids 'frame ren keys rect' schema physics render main
build_example galaga 640 480 '' 'frame ren keys rect' schema gameplay render audio main
build_example life_studio 640 528 init_life 'frame ren keys rect mxy' schema sim ui main
build_example synth_seq 720 420 init_synth 'frame ren keys rect mxy' schema dsp ui main
build_example doomlike 640 360 '' 'update keys (ptr_cast(i32, keys+300))' schema world game ray render
