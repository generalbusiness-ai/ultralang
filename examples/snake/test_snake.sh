#!/bin/sh
# Headless smoke test for examples/snake logic (Agent A).
# Run from the repository root: sh examples/snake/test_snake.sh ./target/release/ultra
set -eu
ultra=$(command -v "${1:-ultra}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp examples/snake/schema.ultra "$tmp/schema.ultra"
cp examples/snake/logic.ultra "$tmp/logic.ultra"
cat > "$tmp/main.ultra" <<'ULTRA'
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

io head_x ()
  hi = reg_get head_idx
  x = tbl_get body hi x
  x

io head_y ()
  hi = reg_get head_idx
  y = tbl_get body hi y
  y

io main ()
  ok = 1
  keys = buf_alloc 128
  for_range i 0 128
    buf_set_u8 keys i 0
  end

  # 1. init_snake: 3 segments centered on row 10, cols 12..14.
  io_call init_snake
  sl = reg_get snake_len
  if ne sl 3
    set ok 0
  end
  hi = reg_get head_idx
  if ne hi 2
    set ok 0
  end
  ti = reg_get tail_idx
  if ne ti 0
    set ok 0
  end
  x0 = tbl_get body 0 x
  y0 = tbl_get body 0 y
  x1 = tbl_get body 1 x
  y1 = tbl_get body 1 y
  x2 = tbl_get body 2 x
  y2 = tbl_get body 2 y
  if ne x0 12
    set ok 0
  end
  if ne y0 10
    set ok 0
  end
  if ne x1 13
    set ok 0
  end
  if ne y1 10
    set ok 0
  end
  if ne x2 14
    set ok 0
  end
  if ne y2 10
    set ok 0
  end
  sc = reg_get score
  if ne sc 0
    set ok 0
  end
  cb = reg_get combo
  if ne cb 1
    set ok 0
  end
  go = reg_get game_over
  if ne go 0
    set ok 0
  end
  fx = reg_get food_x
  fy = reg_get food_y
  if gt fx 29
    set ok 0
  end
  if gt fy 19
    set ok 0
  end

  # 2. movement: initial rightward step advances head and tail ring indices.
  io_call update_snake keys
  hx = io_call head_x
  hy = io_call head_y
  if ne hx 15
    set ok 0
  end
  if ne hy 10
    set ok 0
  end
  ti = reg_get tail_idx
  if ne ti 1
    set ok 0
  end
  h0 = tbl_has body 0
  if h0
    set ok 0
  end

  # 3. eating food: score and snake_len increase, sfx 1, sparks spawned.
  step SET_FOOD 16 10
  buf_set_u8 keys 44 1
  i = 0
  sl = reg_get snake_len
  while and (lt i 30) (eq sl 3)
    io_call update_snake keys
    set i add i 1
    set sl reg_get snake_len
  end
  if ne sl 4
    set ok 0
  end
  sc = reg_get score
  if le sc 0
    set ok 0
  end
  hs = reg_get high_score
  if lt hs sc
    set ok 0
  end
  cb = reg_get combo
  if lt cb 1
    set ok 0
  end
  sfx = reg_get sfx_req
  if ne sfx 1
    set ok 0
  end
  sparks = tbl_count sparks
  if le sparks 0
    set ok 0
  end
  hx = io_call head_x
  if ne hx 16
    set ok 0
  end
  nfx = reg_get food_x
  nfy = reg_get food_y
  if gt nfx 29
    set ok 0
  end
  if gt nfy 19
    set ok 0
  end
  same_food = and (eq nfx hx) (eq nfy 10)
  if same_food
    set ok 0
  end
  buf_set_u8 keys 44 0

  # 4. golden bonus apple: sfx 2, score awarded, bonus cleared.
  io_call init_snake
  step SET_FOOD 0 0
  step SPAWN_BONUS 15 10 300
  io_call update_snake keys
  sfx = reg_get sfx_req
  if ne sfx 2
    set ok 0
  end
  ba = reg_get bonus_active
  if ne ba 0
    set ok 0
  end
  sc = reg_get score
  if le sc 0
    set ok 0
  end

  # 5. wall death when wrap_mode == 0.
  io_call init_snake
  step SET_FOOD 0 0
  step SET_DIR 1
  buf_set_u8 keys 44 1
  i = 0
  go = reg_get game_over
  while and (lt i 40) (eq go 0)
    io_call update_snake keys
    set i add i 1
    set go reg_get game_over
  end
  if ne go 1
    set ok 0
  end
  sfx = reg_get sfx_req
  if ne sfx 4
    set ok 0
  end
  buf_set_u8 keys 44 0

  # 6. M toggles wrap mode; snake wraps from x=29 to x=0 without dying.
  io_call init_snake
  step SET_FOOD 0 0
  buf_set_u8 keys 16 1
  io_call update_snake keys
  buf_set_u8 keys 16 0
  wm = reg_get wrap_mode
  if ne wm 1
    set ok 0
  end
  step SET_DIR 1
  buf_set_u8 keys 44 1
  i = 0
  hx = io_call head_x
  go = reg_get game_over
  while and (lt i 40) (eq go 0)
    set hx io_call head_x
    done = and (eq go 0) (lt hx 14)
    if done
      set i 40
    else
      io_call update_snake keys
      set i add i 1
      set go reg_get game_over
    end
  end
  if ne go 0
    set ok 0
  end
  hx = io_call head_x
  if ne hx 0
    set ok 0
  end
  buf_set_u8 keys 44 0

  # 7. R restarts after game over.
  io_call init_snake
  step SET_FOOD 0 0
  step SET_DIR 1
  buf_set_u8 keys 44 1
  i = 0
  go = reg_get game_over
  while and (lt i 40) (eq go 0)
    io_call update_snake keys
    set i add i 1
    set go reg_get game_over
  end
  if ne go 1
    set ok 0
  end
  buf_set_u8 keys 44 0
  buf_set_u8 keys 21 1
  io_call update_snake keys
  buf_set_u8 keys 21 0
  go = reg_get game_over
  if ne go 0
    set ok 0
  end
  sl = reg_get snake_len
  if ne sl 3
    set ok 0
  end
  sc = reg_get score
  if ne sc 0
    set ok 0
  end
  cb = reg_get combo
  if ne cb 1
    set ok 0
  end
  hx = io_call head_x
  if ne hx 14
    set ok 0
  end

  if ok
    puts "snake logic smoke passed"
  end
  ok
ULTRA
"$ultra" run "$tmp" | grep -Fx 'snake logic smoke passed'
