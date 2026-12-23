#!/bin/sh
# Compare code generated from the same input with only scalar reuse disabled.
# Run from a Git checkout with absolute paths to a verified strict ultrac,
# a fresh scratch directory and a macOS native confinement profile.
set -eu
: "${CHECKED:?set CHECKED}" "${SB:?set SB}" "${WORK:?set WORK}"
rev=fae780d276b7781432cd256642ff6083d83ff330
mkdir "$WORK"
mkdir "$WORK/control" "$WORK/source"
git archive "$rev" examples/ultrac lib bench/effects/workloads | tar xf - -C "$WORK/source"
git archive "$rev" examples/ultrac lib | tar xf - -C "$WORK/control"
ir="$WORK/control/lib/compiler/ir.ultra"
test "$(grep -c 'if same_inputs &&' "$ir")" -eq 1
sed 's/if same_inputs \&\&/if 0 \&\& same_inputs \&\&/' "$ir" > "$ir.new"
mv "$ir.new" "$ir"
build_native() {
  ULTRA_LIB_PATH="$2/lib" sandbox-exec -f "$SB" "$1" build --native "$3" --lib-dir "$2/lib" -o "$WORK/$4"
}
build_native "$CHECKED" "$WORK/control" "$WORK/control/examples/ultrac" no-reuse
src="$WORK/source"
wt="$src/bench/effects/workloads/weight.ultra"
build_native "$CHECKED" "$src" "$src/examples/ultrac" normal-host
build_native "$WORK/no-reuse" "$src" "$src/examples/ultrac" control-host
cmp "$WORK/normal-host" "$WORK/control-host"
build_native "$CHECKED" "$src" "$wt" pure
build_native "$WORK/no-reuse" "$src" "$wt" disabled
if cmp -s "$WORK/pure" "$WORK/disabled"; then exit 1; fi

# The read contract permits reads using an otherwise identical scalar body.
sed 's/@effects(pure)/@effects(read)/' "$wt" > "$WORK/read.ultra"
sed 's/b = weight i seed/b = a/' "$wt" > "$WORK/single.ultra"
build_native "$CHECKED" "$src" "$WORK/read.ultra" read
build_native "$CHECKED" "$src" "$WORK/single.ultra" single

# Eight orders balance positions and reversal. Two complete cycles warm up.
printf 'round\tposition\tcase\ttotal\tloop_ns\n'
round=-16
while [ "$round" -lt 32 ]; do
  case $(((round + 16) % 8)) in
    0) order='pure disabled read single' ;;
    1) order='single read disabled pure' ;;
    2) order='disabled read single pure' ;;
    3) order='pure single read disabled' ;;
    4) order='read single pure disabled' ;;
    5) order='disabled pure single read' ;;
    6) order='single pure disabled read' ;;
    7) order='read disabled pure single' ;;
  esac
  position=0
  for variant in $order; do
    line=$(sandbox-exec -f "$SB" "$WORK/$variant" K)
    set -- $line
    test "$#" -eq 2 && test "$1" = 393096162304 && test "$2" -gt 0 || exit 1
    printf '%s\t%s\t%s\t%s\t%s\n' "$round" "$position" "$variant" "$1" "$2"
    position=$((position + 1))
  done
  round=$((round + 1))
done
