#!/bin/sh
# Headless smoke test for examples/breakout physics (Agent A).
# Run from the repository root: sh examples/breakout/test_breakout.sh ./target/release/ultra
set -eu
ultra=$(command -v "${1:-ultra}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp examples/breakout/schema.ultra "$tmp/schema.ultra"
cp examples/breakout/physics.ultra "$tmp/physics.ultra"
cat > "$tmp/main.ultra" <<'ULTRA'
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

io main ()
  ok = 1
  keys = buf_alloc 128
  for_range i 0 128
    buf_set_u8 keys i 0
  end

  # 1. init_breakout: level 1 layout, 50 bricks, top rows hp 3/2, ball served.
  io_call init_breakout
  m = reg_get mode
  if ne m 0
    set ok 0
  end
  sc = reg_get score
  if ne sc 0
    set ok 0
  end
  lv = reg_get lives
  if ne lv 3
    set ok 0
  end
  lvl = reg_get level
  if ne lvl 1
    set ok 0
  end
  bc = tbl_count bricks
  if ne bc 50
    set ok 0
  end
  hp0 = tbl_get bricks 0 2
  if ne hp0 3
    set ok 0
  end
  hp10 = tbl_get bricks 10 2
  if ne hp10 2
    set ok 0
  end
  hp20 = tbl_get bricks 20 2
  if ne hp20 1
    set ok 0
  end
  hasb = tbl_has balls 0
  if eq hasb 0
    set ok 0
  end
  bx16 = tbl_get balls 0 0
  if ne bx16 5120
    set ok 0
  end
  by16 = tbl_get balls 0 1
  if ne by16 6976
    set ok 0
  end

  # 2. Launch with Space: mode becomes playing and ball gets upward velocity.
  buf_set_u8 keys 44 1
  io_call update_breakout keys
  buf_set_u8 keys 44 0
  m = reg_get mode
  if ne m 1
    set ok 0
  end
  vy = tbl_get balls 0 3
  if ge vy 0
    set ok 0
  end
  ynow = tbl_get balls 0 1
  if ge ynow 6976
    set ok 0
  end

  # 3. Wall bounce: ball near left wall moving left reflects with vx > 0.
  step BX_PUT_BALL 0 40 4000 -64 0
  io_call update_breakout keys
  xw = tbl_get balls 0 0
  if ne xw 32
    set ok 0
  end
  vxw = tbl_get balls 0 2
  if le vxw 0
    set ok 0
  end

  # 4. Brick bounce + damage: hit bottom of brick 0 (col 0, row 0, hp 3).
  step BX_PUT_BALL 0 768 1376 0 -32
  io_call update_breakout keys
  hp1 = tbl_get bricks 0 2
  if ne hp1 2
    set ok 0
  end
  sc1 = reg_get score
  if le sc1 0
    set ok 0
  end
  vyb = tbl_get balls 0 3
  if le vyb 0
    set ok 0
  end
  sfx = reg_get sfx_req
  if ne sfx 2
    set ok 0
  end
  spc = tbl_count sparks
  if le spc 0
    set ok 0
  end

  # 5. Destroy a brick (hp 1): brick disappears, score rises, sparks spawned.
  step BX_PUT_BRICK 0 0 0 1 5
  step BX_PUT_BALL 0 768 1376 0 -32
  io_call update_breakout keys
  gone = tbl_has bricks 0
  if gone
    set ok 0
  end
  sc2 = reg_get score
  if le sc2 sc1
    set ok 0
  end

  # 6. Clear all bricks -> advance to level 2 with a fresh 60-brick layout.
  for_tbl bricks id
    step BX_DEL_BRICK id
  end
  io_call update_breakout keys
  lvl2 = reg_get level
  if ne lvl2 2
    set ok 0
  end
  bc2 = tbl_count bricks
  if ne bc2 60
    set ok 0
  end
  m2 = reg_get mode
  if ne m2 0
    set ok 0
  end
  sfx5 = reg_get sfx_req
  if ne sfx5 5
    set ok 0
  end

  # 7. Clear all bricks on level 5 -> victory (mode 3), REQ_SFX 5.
  step BX_SET_LEVEL 5
  step BX_SET_MODE 1
  for_tbl bricks id
    step BX_DEL_BRICK id
  end
  io_call update_breakout keys
  m3 = reg_get mode
  if ne m3 3
    set ok 0
  end
  sfx5b = reg_get sfx_req
  if ne sfx5b 5
    set ok 0
  end

  # 8. R restarts from victory: level 1, 50 bricks, score 0, lives 3, served.
  buf_set_u8 keys 21 1
  io_call update_breakout keys
  buf_set_u8 keys 21 0
  m4 = reg_get mode
  if ne m4 0
    set ok 0
  end
  lvl3 = reg_get level
  if ne lvl3 1
    set ok 0
  end
  sc3 = reg_get score
  if ne sc3 0
    set ok 0
  end
  lv3 = reg_get lives
  if ne lv3 3
    set ok 0
  end
  bc3 = tbl_count bricks
  if ne bc3 50
    set ok 0
  end

  # 9. Losing the last ball costs a life (REQ_SFX 4) and re-serves.
  step BX_SET_MODE 1
  for_tbl balls id
    step BX_DEL_BALL id
  end
  io_call update_breakout keys
  lv4 = reg_get lives
  if ne lv4 2
    set ok 0
  end
  m5 = reg_get mode
  if ne m5 0
    set ok 0
  end
  sfx4 = reg_get sfx_req
  if ne sfx4 4
    set ok 0
  end
  hasb2 = tbl_has balls 0
  if eq hasb2 0
    set ok 0
  end

  # 10. Multiball powerup adds 2 balls and triggers REQ_SFX 3.
  step BX_SET_MODE 1
  step BX_SPAWN_POW 320 430 2
  io_call update_breakout keys
  bcnt = tbl_count balls
  if ne bcnt 3
    set ok 0
  end
  sfx3 = reg_get sfx_req
  if ne sfx3 3
    set ok 0
  end

  # 11. Wide paddle timer ticks down and shrinks back to 92.
  step BX_WIDE_PADDLE
  pw0 = reg_get paddle_w
  if ne pw0 136
    set ok 0
  end
  i = 0
  while lt i 600
    step BX_TICK
    set i add i 1
  end
  pw1 = reg_get paddle_w
  if ne pw1 92
    set ok 0
  end
  wt = reg_get wide_timer
  if ne wt 0
    set ok 0
  end

  if ok
    puts "breakout physics smoke passed"
  end
  ok
ULTRA
"$ultra" run "$tmp" | grep -Fx 'breakout physics smoke passed'
