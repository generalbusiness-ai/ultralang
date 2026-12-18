#!/bin/sh
# Headless smoke test for examples/life_studio simulation core (Agent A).
# Run from the repository root: sh examples/life_studio/test_life.sh ./target/release/ultra
set -eu
ultra=$(command -v "${1:-ultra}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp examples/life_studio/schema.ultra "$tmp/schema.ultra"
cp examples/life_studio/sim.ultra "$tmp/sim.ultra"
cat > "$tmp/main.ultra" <<'ULTRA'
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

io main ()
  ok = 1
  ga = c_malloc 4800
  gb = c_malloc 4800

  # 1. Blinker oscillator (period 2) in Conway (rule 0).
  io_call ca_clear_native ga
  ptr_write_u8 ga 810 1
  ptr_write_u8 ga 811 1
  ptr_write_u8 ga 812 1
  p1 = io_call ca_step_native ga gb 0
  if ne p1 3
    set ok 0
  end
  c1 = ptr_read_u8 gb 731
  c2 = ptr_read_u8 gb 811
  c3 = ptr_read_u8 gb 891
  c4 = ptr_read_u8 gb 812
  if ne c1 1
    set ok 0
  end
  if ne c2 1
    set ok 0
  end
  if ne c3 1
    set ok 0
  end
  if ne c4 0
    set ok 0
  end
  p2 = io_call ca_step_native gb ga 0
  if ne p2 3
    set ok 0
  end
  b0 = ptr_read_u8 ga 810
  b1 = ptr_read_u8 ga 811
  b2 = ptr_read_u8 ga 812
  b3 = ptr_read_u8 ga 731
  if ne b0 1
    set ok 0
  end
  if ne b1 1
    set ok 0
  end
  if ne b2 1
    set ok 0
  end
  if ne b3 0
    set ok 0
  end

  # 2. Glider translation (+1,+1) after 4 generations in Conway (rule 0).
  io_call ca_clear_native ga
  # Initial glider: (1,0),(2,1),(0,2),(1,2),(2,2)
  ptr_write_u8 ga 1 1
  ptr_write_u8 ga 82 1
  ptr_write_u8 ga 160 1
  ptr_write_u8 ga 161 1
  ptr_write_u8 ga 162 1
  q1 = io_call ca_step_native ga gb 0
  q2 = io_call ca_step_native gb ga 0
  q3 = io_call ca_step_native ga gb 0
  q4 = io_call ca_step_native gb ga 0
  if ne q4 5
    set ok 0
  end
  # Shifted glider: (2,1),(3,2),(1,3),(2,3),(3,3)
  g0 = ptr_read_u8 ga 82
  g1 = ptr_read_u8 ga 163
  g2 = ptr_read_u8 ga 241
  g3 = ptr_read_u8 ga 242
  g4 = ptr_read_u8 ga 243
  if ne g0 1
    set ok 0
  end
  if ne g1 1
    set ok 0
  end
  if ne g2 1
    set ok 0
  end
  if ne g3 1
    set ok 0
  end
  if ne g4 1
    set ok 0
  end

  # 3. Brian's Brain (rule 2) 3-state decay: 1 -> 2 -> 0.
  io_call ca_clear_native ga
  ptr_write_u8 ga 810 1
  r1 = io_call ca_step_native ga gb 2
  if ne r1 0
    set ok 0
  end
  d1 = ptr_read_u8 gb 810
  if ne d1 2
    set ok 0
  end
  r2 = io_call ca_step_native gb ga 2
  if ne r2 0
    set ok 0
  end
  d2 = ptr_read_u8 ga 810
  if ne d2 0
    set ok 0
  end

  # 4. Transactions and lifecycle wiring.
  step LIFE_INIT_BUFS ga gb
  n0 = io_call ca_seed_glider_gun ga
  if ne n0 36
    set ok 0
  end
  step LIFE_SET_POP n0
  pop = reg_get pop
  if ne pop 36
    set ok 0
  end
  step LIFE_TOGGLE_PAUSE
  pv = reg_get paused
  if ne pv 1
    set ok 0
  end
  step LIFE_SET_RULE 3
  step LIFE_SET_DIV 2
  step LIFE_SET_KEY_CD 5
  step LIFE_RESET_GEN
  gr = reg_get rule_id
  gd = reg_get step_div
  gk = reg_get key_cd
  gg = reg_get gen
  if ne gr 3
    set ok 0
  end
  if ne gd 2
    set ok 0
  end
  if ne gk 5
    set ok 0
  end
  if ne gg 0
    set ok 0
  end

  if ok
    puts "life_studio sim smoke passed"
  end
  ok
ULTRA
chk=$("$ultra" check "$tmp")
echo "$chk" | grep -Eq 'native:([4-9]|[1-9][0-9]+)'
"$ultra" run "$tmp" | grep -Fx 'life_studio sim smoke passed'
