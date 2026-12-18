#!/bin/sh
# Headless smoke test for examples/synth_seq DSP engine (Agent A).
# Run from the repository root: sh examples/synth_seq/test_synth.sh ./target/release/ultra
set -eu
ultra=$(command -v "${1:-ultra}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp examples/synth_seq/schema.ultra "$tmp/schema.ultra"
cp examples/synth_seq/dsp.ultra "$tmp/dsp.ultra"
cat > "$tmp/main.ultra" <<'ULTRA'
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

# Render one track combination into a buffer and compute (peak, hash, min, max).
io render_check (p, n, ko, so, ho, no, pitch) -> i64
  pk = io_call synth_render_step p n ko so ho no pitch
  h = 0
  mn = 255
  mx = 0
  for_range i 0 n
    b = ptr_read_u8 p i
    h = mod (add (mul h 131) b) 1000000007
    if lt b mn
      set mn b
    end
    if gt b mx
      set mx b
    end
  end
  # Pack: peak (0..127) | min<<8 | max<<16, hash returned via separate io.
  r0 = add pk (shl mn 8)
  r1 = add r0 (shl mx 16)
  r1

io hash_buf (p, n) -> i64
  h = 0
  for_range i 0 n
    b = ptr_read_u8 p i
    h = mod (add (mul h 131) b) 1000000007
  end
  h

io all_center (p, n) -> i64
  ok = 1
  for_range i 0 n
    b = ptr_read_u8 p i
    if ne b 128
      set ok 0
    end
  end
  ok

io main ()
  ok = 1

  # init_synth allocates wave_buf and loads preset 0.
  io_call init_synth
  wb = reg_get wave_buf
  if eq wb 0
    set ok 0
  end
  if ne (reg_get preset_id) 0
    set ok 0
  end
  # Preset 0: kick at step 0 on, snare at step 4 on, synth pitch at step 1 is 2.
  k0 = tbl_get pattern 0 0
  s4 = tbl_get pattern 20 0
  n1 = tbl_get pattern 49 1
  if ne k0 1
    set ok 0
  end
  if ne s4 1
    set ok 0
  end
  if ne n1 2
    set ok 0
  end

  # load_preset switches patterns (Breakbeat kick at step 3 on).
  io_call load_preset 1
  if ne (reg_get preset_id) 1
    set ok 0
  end
  bk3 = tbl_get pattern 3 0
  if ne bk3 1
    set ok 0
  end
  # Electro Bass: synth step 2 pitch 1.
  io_call load_preset 2
  if ne (reg_get preset_id) 2
    set ok 0
  end
  ep2 = tbl_get pattern 50 1
  if ne ep2 1
    set ok 0
  end
  io_call load_preset 0

  # SEQ_TOGGLE_CELL flips on/off and restores.
  before = tbl_get pattern 0 0
  step SEQ_TOGGLE_CELL 0
  after1 = tbl_get pattern 0 0
  step SEQ_TOGGLE_CELL 0
  after2 = tbl_get pattern 0 0
  if ne before 1
    set ok 0
  end
  if ne after1 0
    set ok 0
  end
  if ne after2 1
    set ok 0
  end

  # SEQ_CYCLE_PITCH cycles 0..7.
  step SEQ_SET_CELL 5 1 7
  step SEQ_CYCLE_PITCH 5
  cp = tbl_get pattern 5 1
  if ne cp 0
    set ok 0
  end

  # SEQ_ADVANCE_STEP advances cur_step and increments tick, wrapping at 16.
  cs0 = reg_get cur_step
  tk0 = reg_get tick
  step SEQ_ADVANCE_STEP
  cs1 = reg_get cur_step
  tk1 = reg_get tick
  exp1 = mod (add cs0 1) 16
  if ne cs1 exp1
    set ok 0
  end
  if ne tk1 (add tk0 1)
    set ok 0
  end
  for_range j 0 16
    step SEQ_ADVANCE_STEP
  end
  cs2 = reg_get cur_step
  if ne cs2 cs1
    set ok 0
  end

  # Render each track alone and verify non-silent, bipolar, dynamic PCM.
  pcm = c_malloc 2048
  n = 400

  rk = io_call render_check pcm n 1 0 0 0 0
  kpk = and rk 127
  kmn = and (shr rk 8) 255
  kmx = and (shr rk 16) 255
  hk = io_call hash_buf pcm n
  if eq kpk 0
    set ok 0
  end
  if eq kmn kmx
    set ok 0
  end
  if ge kmn 128
    set ok 0
  end
  if le kmx 128
    set ok 0
  end

  rs = io_call render_check pcm n 0 1 0 0 0
  spk = and rs 127
  smn = and (shr rs 8) 255
  smx = and (shr rs 16) 255
  hs = io_call hash_buf pcm n
  if eq spk 0
    set ok 0
  end
  if eq smn smx
    set ok 0
  end
  if ge smn 128
    set ok 0
  end
  if le smx 128
    set ok 0
  end

  rh = io_call render_check pcm n 0 0 1 0 0
  hpk = and rh 127
  hmn = and (shr rh 8) 255
  hmx = and (shr rh 16) 255
  hh = io_call hash_buf pcm n
  if eq hpk 0
    set ok 0
  end
  if eq hmn hmx
    set ok 0
  end
  if ge hmn 128
    set ok 0
  end
  if le hmx 128
    set ok 0
  end

  rn = io_call render_check pcm n 0 0 0 1 3
  npk = and rn 127
  nmn = and (shr rn 8) 255
  nmx = and (shr rn 16) 255
  hn = io_call hash_buf pcm n
  if eq npk 0
    set ok 0
  end
  if eq nmn nmx
    set ok 0
  end
  if ge nmn 128
    set ok 0
  end
  if le nmx 128
    set ok 0
  end

  # All four tracks must produce distinct waveforms.
  if eq hk hs
    set ok 0
  end
  if eq hk hh
    set ok 0
  end
  if eq hk hn
    set ok 0
  end
  if eq hs hh
    set ok 0
  end
  if eq hs hn
    set ok 0
  end
  if eq hh hn
    set ok 0
  end

  # All tracks off -> exact silence (128 every byte, peak 0).
  roff = io_call render_check pcm n 0 0 0 0 0
  opk = and roff 127
  if ne opk 0
    set ok 0
  end
  silent = io_call all_center pcm n
  if ne silent 1
    set ok 0
  end

  c_free pcm
  if ok
    puts "synth_seq dsp smoke passed"
  else
    puts "synth_seq dsp smoke FAILED"
  end
  ok
ULTRA
"$ultra" run "$tmp" | grep -Fx 'synth_seq dsp smoke passed'
