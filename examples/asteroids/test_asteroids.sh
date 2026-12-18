#!/bin/sh
# Headless smoke test for examples/asteroids physics (Agent A).
# Run from the repository root: sh examples/asteroids/test_asteroids.sh ./target/release/ultra
set -eu
ultra=$(command -v "${1:-ultra}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp examples/asteroids/schema.ultra "$tmp/schema.ultra"
cp examples/asteroids/physics.ultra "$tmp/physics.ultra"
cat > "$tmp/main.ultra" <<'ULTRA'
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

io main ()
  ok = 1

  # 1. Trig lookup cardinal directions (angle 0=up, 8=right, 16=down, 24=left).
  dx0 = call dir_dx 0
  dy0 = call dir_dy 0
  dx8 = call dir_dx 8
  dy8 = call dir_dy 8
  dx16 = call dir_dx 16
  dy16 = call dir_dy 16
  dx24 = call dir_dx 24
  dy24 = call dir_dy 24
  if ne dx0 0
    set ok 0
  end
  if ne dy0 -128
    set ok 0
  end
  if ne dx8 128
    set ok 0
  end
  if ne dy8 0
    set ok 0
  end
  if ne dx16 0
    set ok 0
  end
  if ne dy16 128
    set ok 0
  end
  if ne dx24 -128
    set ok 0
  end
  if ne dy24 0
    set ok 0
  end

  # 2. init_asteroids: wave 1, 4 large rocks away from center, reset ship/score/lives.
  io_call init_asteroids
  sc = reg_get score
  lv = reg_get lives
  wv = reg_get wave
  go = reg_get game_over
  sx = reg_get ship_x16
  sy = reg_get ship_y16
  if ne sc 0
    set ok 0
  end
  if ne lv 3
    set ok 0
  end
  if ne wv 1
    set ok 0
  end
  if ne go 0
    set ok 0
  end
  if ne sx 5120
    set ok 0
  end
  if ne sy 3840
    set ok 0
  end
  rc = tbl_count rocks
  if ne rc 4
    set ok 0
  end
  for_tbl rocks id
    rsize = tbl_get rocks id 4
    if ne rsize 3
      set ok 0
    end
    rx = tbl_get rocks id 0
    ry = tbl_get rocks id 1
    ddx = abs (sub rx 5120)
    ddy = abs (sub ry 3840)
    near = and (lt ddx 1000) (lt ddy 1000)
    if near
      set ok 0
    end
  end

  keys = buf_alloc 128
  for_range i 0 128
    buf_set_u8 keys i 0
  end

  # 3. Thrust movement: point right (ang 8), hold W, ship moves right.
  step AST_SET_SHIP 5120 3840 8 0 0
  step AST_SET_INVULN 120
  buf_set_u8 keys 26 1
  io_call update_asteroids keys
  buf_set_u8 keys 26 0
  x1 = reg_get ship_x16
  vx1 = reg_get ship_vx16
  if le x1 5120
    set ok 0
  end
  if le vx1 0
    set ok 0
  end

  # 4. Screen wrap: near right edge moving right wraps to left side.
  step AST_SET_SHIP 10200 3840 8 128 0
  step AST_SET_INVULN 120
  io_call update_asteroids keys
  xw = reg_get ship_x16
  if ge xw 500
    set ok 0
  end
  if lt xw 0
    set ok 0
  end

  # 5. Bullet-rock collision: large rock splits into 2 medium, score +20, SFX 2, sparks.
  for_tbl rocks id
    step AST_DEL_ROCK id
  end
  for_tbl bullets id
    step AST_DEL_BULLET id
  end
  step AST_SET_SHIP 5120 3840 8 0 0
  step AST_SET_INVULN 120
  step AST_SPAWN_ROCK 5248 3840 0 0 3 0
  sc0 = reg_get score
  buf_set_u8 keys 44 1
  io_call update_asteroids keys
  buf_set_u8 keys 44 0
  sc1 = reg_get score
  if le sc1 sc0
    set ok 0
  end
  if ne sc1 20
    set ok 0
  end
  rc2 = tbl_count rocks
  if ne rc2 2
    set ok 0
  end
  for_tbl rocks id
    sz = tbl_get rocks id 4
    if ne sz 2
      set ok 0
    end
  end
  sfx = reg_get sfx_req
  if ne sfx 2
    set ok 0
  end
  spc = tbl_count sparks
  if le spc 0
    set ok 0
  end

  # 6. Clearing all rocks advances wave and spawns min(4 + wave, 12) large rocks.
  for_tbl rocks id
    step AST_DEL_ROCK id
  end
  io_call update_asteroids keys
  wv2 = reg_get wave
  if ne wv2 2
    set ok 0
  end
  rc3 = tbl_count rocks
  if ne rc3 6
    set ok 0
  end
  sfx5 = reg_get sfx_req
  if ne sfx5 5
    set ok 0
  end

  if ok
    puts "asteroids physics smoke passed"
  end
  ok
ULTRA
"$ultra" run "$tmp" | grep -Fx 'asteroids physics smoke passed'
