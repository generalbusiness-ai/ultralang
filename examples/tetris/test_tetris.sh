#!/bin/sh
# Headless smoke test for examples/tetris logic (Agent A).
# Run from the repository root: sh examples/tetris/test_tetris.sh ./target/release/ultra
set -eu
ultra=$(command -v "${1:-ultra}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp examples/tetris/schema.ultra "$tmp/schema.ultra"
cp examples/tetris/logic.ultra "$tmp/logic.ultra"
cat > "$tmp/main.ultra" <<'ULTRA'
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

io main ()
  ok = 1

  # I piece, rotation 0: (-1,0) (0,0) (1,0) (2,0)
  ix0 = call piece_dx 0 0 0
  ix1 = call piece_dx 0 0 1
  ix2 = call piece_dx 0 0 2
  ix3 = call piece_dx 0 0 3
  iy0 = call piece_dy 0 0 0
  iy3 = call piece_dy 0 0 3
  if ne ix0 -1
    set ok 0
  end
  if ne ix1 0
    set ok 0
  end
  if ne ix2 1
    set ok 0
  end
  if ne ix3 2
    set ok 0
  end
  if ne iy0 0
    set ok 0
  end
  if ne iy3 0
    set ok 0
  end

  # O piece, rotation 2: (0,0) (1,0) (0,1) (1,1)
  ox0 = call piece_dx 1 2 0
  oy0 = call piece_dy 1 2 0
  ox1 = call piece_dx 1 2 1
  oy1 = call piece_dy 1 2 1
  ox2 = call piece_dx 1 2 2
  oy2 = call piece_dy 1 2 2
  ox3 = call piece_dx 1 2 3
  oy3 = call piece_dy 1 2 3
  if ne ox0 0
    set ok 0
  end
  if ne oy0 0
    set ok 0
  end
  if ne ox1 1
    set ok 0
  end
  if ne oy1 0
    set ok 0
  end
  if ne ox2 0
    set ok 0
  end
  if ne oy2 1
    set ok 0
  end
  if ne ox3 1
    set ok 0
  end
  if ne oy3 1
    set ok 0
  end

  # T piece, rotation 1: (0,0) (0,1) (1,1) (0,2)
  tx0 = call piece_dx 2 1 0
  ty0 = call piece_dy 2 1 0
  tx2 = call piece_dx 2 1 2
  ty2 = call piece_dy 2 1 2
  tx3 = call piece_dx 2 1 3
  ty3 = call piece_dy 2 1 3
  if ne tx0 0
    set ok 0
  end
  if ne ty0 0
    set ok 0
  end
  if ne tx2 1
    set ok 0
  end
  if ne ty2 1
    set ok 0
  end
  if ne tx3 0
    set ok 0
  end
  if ne ty3 2
    set ok 0
  end

  # Every kind/rotation has four distinct cells within -1..2.
  for_range k 0 7
    for_range r 0 4
      for_range i 0 4
        dx = call piece_dx k r i
        dy = call piece_dy k r i
        if lt dx -1
          set ok 0
        end
        if gt dx 2
          set ok 0
        end
        if lt dy -1
          set ok 0
        end
        if gt dy 2
          set ok 0
        end
        for_range j 0 4
          diff = ne i j
          if diff
            dxj = call piece_dx k r j
            dyj = call piece_dy k r j
            sx = eq dx dxj
            sy = eq dy dyj
            dup = and sx sy
            if dup
              set ok 0
            end
          end
        end
      end
    end
  end

  # Piece locking via transaction: O piece at x=4 y=5 -> ids 54,55,64,65.
  step SET_PIECE 1 0 4 5
  locked = step LOCK_PIECE
  if eq locked 0
    set ok 0
  end
  h54 = tbl_has board 54
  h55 = tbl_has board 55
  h64 = tbl_has board 64
  h65 = tbl_has board 65
  if eq h54 0
    set ok 0
  end
  if eq h55 0
    set ok 0
  end
  if eq h64 0
    set ok 0
  end
  if eq h65 0
    set ok 0
  end
  col54 = tbl_get board 54 0
  if ne col54 2
    set ok 0
  end
  cnt = tbl_count board
  if ne cnt 4
    set ok 0
  end

  # Full-row clear: fill row 18, put one marker in row 17, shift down.
  io_call clear_board
  for_range c 0 10
    id = add 180 c
    step SET_CELL id 3
  end
  step SET_CELL 170 5
  cleared = io_call clear_lines
  if ne cleared 1
    set ok 0
  end
  h180 = tbl_has board 180
  if eq h180 0
    set ok 0
  end
  col180 = tbl_get board 180 0
  if ne col180 5
    set ok 0
  end
  h181 = tbl_has board 181
  if h181
    set ok 0
  end
  h170 = tbl_has board 170
  if h170
    set ok 0
  end
  cnt2 = tbl_count board
  if ne cnt2 1
    set ok 0
  end

  # Hard drop via update_tetris with a zeroed SDL-like key buffer.
  io_call clear_board
  step RESTART
  keys = buf_alloc 128
  for_range kk 0 128
    buf_set_u8 keys kk 0
  end
  buf_set_u8 keys 44 1
  io_call update_tetris keys
  cnt3 = tbl_count board
  if ne cnt3 4
    set ok 0
  end
  h193 = tbl_has board 193
  h196 = tbl_has board 196
  if eq h193 0
    set ok 0
  end
  if eq h196 0
    set ok 0
  end

  if ok
    puts "tetris logic smoke passed"
  end
  ok
ULTRA
"$ultra" run "$tmp" | grep -Fx 'tetris logic smoke passed'
