#!/bin/sh
# Run from the repository root with the path to an Ultra CLI.
set -eu
ultra=$(command -v "${1:-ultra}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp examples/doomlike/*.ultra "$tmp"
cat > "$tmp/main.ultra" <<'ULTRA'
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32
io main ()
  east = io_call ray 640 640 256 0 0
  kind = and east 15
  monster = eq kind 2
  clear = io_call ray 640 640 256 0 1
  kind = and clear 15
  wall = eq kind 1
  south = io_call ray 640 640 0 256 7
  kind = and south 15
  vertical = eq kind 1
  west = io_call ray 640 640 -256 0 7
  distance = shr west 12
  boundary = eq distance 384
  ok = and monster wall
  ok = and ok vertical
  ok = and ok boundary
  if ok
    puts "ray smoke passed"
  end
ULTRA
"$ultra" run "$tmp" | grep -Fx 'ray smoke passed'
