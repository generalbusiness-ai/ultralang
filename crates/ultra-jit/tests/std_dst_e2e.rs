use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const DST_STD_SRC: &str = include_str!("../../../lib/std/dst.ultra");

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_dst_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

/// Exact Rust reference implementation of SplitMix64 + xoshiro256** to verify
/// bit-for-bit 64-bit unsigned conformance of pure-UltraLang `DstRng`.
struct RefXoshiro256ss {
    s: [u64; 4],
}

impl RefXoshiro256ss {
    fn from_seed(seed: u64) -> Self {
        let mut sm = seed;
        let mut next_sm = || {
            sm = sm.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = sm;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        let mut s = [next_sm(), next_sm(), next_sm(), next_sm()];
        if s == [0, 0, 0, 0] {
            s[0] = 1;
        }
        Self { s }
    }

    fn next_u64(&mut self) -> u64 {
        let res = self.s[1]
            .wrapping_mul(5)
            .rotate_left(7)
            .wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        res
    }
}

fn parse_kv_output(stdout: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in stdout.lines() {
        if let Some((k, v)) = line.split_once('=')
            && !k.contains(' ')
        {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

#[test]
fn std_dst_e2e_buggy_vs_fixed_wal_replay_and_shrink() {
    // 0. Verify standalone `std/dst.ultra` is 100% pure UltraLang (`ext:0`),
    //    contains >= 12 inline tests, and passes full static checking.
    let parsed = ultra_ir::parse_module(DST_STD_SRC).expect("parse std/dst.ultra");
    assert!(
        parsed.externs.is_empty(),
        "std/dst.ultra must remain 100% pure UltraLang (ext:0)"
    );
    assert!(
        parsed.tests.len() >= 12,
        "std/dst.ultra must contain >= 12 inline tests (found {})",
        parsed.tests.len()
    );
    ultra_check::check_module(parsed).expect("check std/dst.ultra");

    // 1. Build a standalone AOT DST simulation harness wrapping `std/dst.ultra`
    //    (zero edits to parser.rs, ext:0!).
    let work_dir = unique_tmp("wal_sim");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let exe_path = work_dir.join("ultra_dst_harness");

    let driver_src = format!(
        r#"{DST_STD_SRC}

# =============================================================================
# E2E WAL/KV Store DST Harness (Buggy vs Fixed + Replay + Shrink + 1,000 Seeds)
# =============================================================================

io __wal_magic ()
  return 0x554c57414c303031

io __wal_push_i64_le (b:bytes, v:i64) -> i64
  bytes_push_u8 b (v & 0xFF)
  bytes_push_u8 b ((v >> 8) & 0xFF)
  bytes_push_u8 b ((v >> 16) & 0xFF)
  bytes_push_u8 b ((v >> 24) & 0xFF)
  bytes_push_u8 b ((v >> 32) & 0xFF)
  bytes_push_u8 b ((v >> 40) & 0xFF)
  bytes_push_u8 b ((v >> 48) & 0xFF)
  bytes_push_u8 b ((v >> 56) & 0xFF)
  return 8

io __wal_read_i64_le (p:i64, off:i64) -> i64
  b0 = ptr_read_u8 p off
  b1 = ptr_read_u8 p (off + 1)
  b2 = ptr_read_u8 p (off + 2)
  b3 = ptr_read_u8 p (off + 3)
  b4 = ptr_read_u8 p (off + 4)
  b5 = ptr_read_u8 p (off + 5)
  b6 = ptr_read_u8 p (off + 6)
  b7 = ptr_read_u8 p (off + 7)
  return b0 | (b1 << 8) | (b2 << 16) | (b3 << 24) | (b4 << 32) | (b5 << 40) | (b6 << 48) | (b7 << 56)

# Encodes 40-byte WAL record: [MAGIC(8) | seq(8) | key(8) | val(8) | fnv1a_checksum(8)]
io __wal_encode_rec (out:bytes, seq:i64, key:i64, val:i64) -> i64
  bytes_clear out
  __wal_push_i64_le out (__wal_magic)
  __wal_push_i64_le out seq
  __wal_push_i64_le out key
  __wal_push_i64_le out val
  ck = dst_fnv1a_bytes (bytes_ptr out) 32
  __wal_push_i64_le out ck
  return 40

# Validates magic + 64-bit FNV-1a checksum. Writes [seq, key, val] to `out_fields`.
# Returns 1 if valid, 0 if corrupt / torn.
io __wal_decode_rec (buf:bytes, out_fields:vec) -> i64
  if (bytes_len buf) != 40
    return 0
  end
  p = bytes_ptr buf
  if (__wal_read_i64_le p 0) != (__wal_magic)
    return 0
  end
  expected_ck = dst_fnv1a_bytes p 32
  got_ck = __wal_read_i64_le p 32
  if expected_ck != got_ck
    return 0
  end
  vec_clear out_fields
  vec_push out_fields (__wal_read_i64_le p 8)
  vec_push out_fields (__wal_read_i64_le p 16)
  vec_push out_fields (__wal_read_i64_le p 24)
  return 1

io __wal_encode_msg (out:bytes, seq:i64, key:i64, val:i64) -> i64
  bytes_clear out
  __wal_push_i64_le out seq
  __wal_push_i64_le out key
  __wal_push_i64_le out val
  return 24

io __wal_print_kv_i64 (k_ptr:i64, k_len:i64, v:i64) -> i64
  out = bytes_new 64
  bytes_push out k_ptr k_len
  bytes_push_u8 out '='
  bytes_push_i64 out v
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0

io __wal_print_kv_hex (k_ptr:i64, k_len:i64, v:i64) -> i64
  out = bytes_new 64
  bytes_push out k_ptr k_len
  bytes_push out "=0x" 3
  __dst_push_hex16 out v
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0

# Recovers KV state from all durable WAL pages on `disk` and checks durability invariant:
# Every ACKed key `k` (`committed_seq[k] > 0`) MUST be recovered with `rec_seq[k] >= committed_seq[k]`
# and matching value (`expected_val_by_seq[rec_seq[k]]` if `expected_val_by_seq != 0`, else `committed_val[k]`).
# Returns 1 if invariant holds, 0 on invariant violation.
io __wal_recover_and_verify (disk:DstDisk, max_pages:i64, committed_seq:vec, committed_val:vec, expected_val_by_seq:vec, out_rec_seq:vec, out_stats:vec) -> i64
  rec_val = vec_new 8
  vec_clear out_rec_seq
  for k in 0..8
    vec_push out_rec_seq 0
    vec_push rec_val 0
  end
  page_buf = bytes_new 48
  fields = vec_new 4
  for p in 0..max_pages
    if (dst_disk_read disk p page_buf) != 0
      if (__wal_decode_rec page_buf fields) != 0
        s = vec_get fields 0
        k = vec_get fields 1
        v = vec_get fields 2
        if k >= 0 && k < 8 && s > (vec_get out_rec_seq k)
          vec_set out_rec_seq k s
          vec_set rec_val k v
        end
      else
        if out_stats != 0
          vec_set out_stats 0 ((vec_get out_stats 0) + 1)
        end
      end
    end
  end
  for k in 0..8
    cs = vec_get committed_seq k
    if cs > 0
      rs = vec_get out_rec_seq k
      if rs < cs
        return 0
      end
      rv = vec_get rec_val k
      if expected_val_by_seq != 0 && rs < (vec_len expected_val_by_seq)
        if rv != (vec_get expected_val_by_seq rs)
          return 0
        end
      else
        if rv != (vec_get committed_val k)
          return 0
        end
      end
    end
  end
  return 1

# Generates a deterministic 24-op schedule for the buggy WAL/KV store demo.
io __buggy_gen_schedule (seed:i64, op_kind:vec, op_a:vec, op_b:vec) -> i64
  vec_clear op_kind
  vec_clear op_a
  vec_clear op_b
  rng = dst_rng_new seed
  for i in 0..24
    r = dst_range rng 0 9
    if r <= 3
      # OP 1: PUT + ACK (key, val)
      vec_push op_kind 1
      vec_push op_a (dst_range rng 0 7)
      vec_push op_b (dst_range rng 100 9999)
    elif r <= 5
      # OP 2: POWER-LOSS CRASH + RECOVERY CHECK
      vec_push op_kind 2
      vec_push op_a 25
      vec_push op_b 0
    elif r <= 7
      # OP 3: NETWORK PING NOISE
      vec_push op_kind 3
      vec_push op_a 0
      vec_push op_b 1
    else
      # OP 4: CLOCK TIMER TICK NOISE
      vec_push op_kind 4
      vec_push op_a (dst_range rng 10 200)
      vec_push op_b i
    end
  end
  return 24

# Runs a buggy WAL schedule (missing `fsync` before ACK) under optional `mask`.
# Returns 1 if durability invariant VIOLATION occurred, 0 if no violation.
io __run_buggy_schedule (seed:i64, op_kind:vec, op_a:vec, op_b:vec, mask:vec, tr:DstTrace, fail_step_box:vec) -> i64
  clk = dst_clock_new
  net_rng = dst_rng_new (seed ^ 0x55aa55aa)
  net:DstNet = dst_net_new 2 0 0 0 5 5
  disk:DstDisk = dst_disk_new 32
  committed_seq = vec_new 8
  committed_val = vec_new 8
  rec_seq = vec_new 8
  for k in 0..8
    vec_push committed_seq 0
    vec_push committed_val 0
    vec_push rec_seq 0
  end
  wal_slot = 0
  msg = bytes_new 32
  rec = bytes_new 48
  meta = vec_new 8
  pay = bytes_new 32
  tout = vec_new 4
  n = vec_len op_kind
  vec_set fail_step_box 0 -1
  for i in 0..n
    if mask != 0 && (vec_get mask i) == 0
      continue
    end
    kind = vec_get op_kind i
    a = vec_get op_a i
    b = vec_get op_b i
    if kind == 1
      seq = i + 1
      __wal_encode_msg msg seq a b
      dst_net_send net net_rng clk 0 1 1 (bytes_ptr msg) 24
      if (dst_net_deliver_next net clk meta pay) != 0
        p = bytes_ptr pay
        rs = __wal_read_i64_le p 0
        rk = __wal_read_i64_le p 8
        rv = __wal_read_i64_le p 16
        __wal_encode_rec rec rs rk rv
        dst_disk_write disk wal_slot (bytes_ptr rec) 40
        wal_slot += 1
        # BUG: Missing `dst_disk_fsync disk` before sending ACK!
        dst_net_send net net_rng clk 1 0 2 (bytes_ptr pay) 24
        if (dst_net_deliver_next net clk meta pay) != 0
          vec_set committed_seq rk rs
          vec_set committed_val rk rv
        end
        if tr != 0
          dst_trace_push tr (DST_EV_WRITE) rs rk rv
        end
      end
    elif kind == 2
      crng = dst_rng_new (seed ^ ((i + 1) * 0x9e3779b97f4a7c15))
      dst_disk_crash disk crng a
      if tr != 0
        dst_trace_push tr (DST_EV_DISK_CRASH) i disk.lost_writes disk.torn_writes
      end
      ok = __wal_recover_and_verify disk 32 committed_seq committed_val 0 rec_seq 0
      if ok == 0
        if tr != 0
          dst_trace_push tr (DST_EV_FAIL) i disk.lost_writes disk.torn_writes
        end
        vec_set fail_step_box 0 i
        return 1
      end
    elif kind == 3
      bytes_clear msg
      bytes_push msg "ping" 4
      dst_net_send net net_rng clk a b 9 (bytes_ptr msg) 4
      dst_net_deliver_next net clk meta pay
      if tr != 0
        dst_trace_push tr (DST_EV_DELIVER) i a b
      end
    else
      dst_timer_schedule clk a b i
      dst_timer_pop clk tout
      if tr != 0
        dst_trace_push tr (DST_EV_TIMER) i a b
      end
    end
  end
  return 0

io __cmd_buggy () -> i64
  op_kind = vec_new 32
  op_a = vec_new 32
  op_b = vec_new 32
  fail_box = vec_new 2
  vec_push fail_box -1

  fail_seed = -1
  orig_fail_step = -1
  orig_digest = 0
  orig_trace:DstTrace = 0
  for seed in 1..101
    __buggy_gen_schedule seed op_kind op_a op_b
    tr = dst_trace_new seed
    if (__run_buggy_schedule seed op_kind op_a op_b 0 tr fail_box) != 0
      fail_seed = seed
      orig_fail_step = vec_get fail_box 0
      orig_digest = dst_trace_digest tr
      orig_trace = tr
      break
    end
  end
  if fail_seed < 0
    return 2
  end

  # Replay exact failing seed from scratch to prove bit-for-bit identical digest & step!
  r_kind = vec_new 32
  r_a = vec_new 32
  r_b = vec_new 32
  __buggy_gen_schedule fail_seed r_kind r_a r_b
  r_tr = dst_trace_new fail_seed
  r_box = vec_new 2
  vec_push r_box -1
  r_failed = __run_buggy_schedule fail_seed r_kind r_a r_b 0 r_tr r_box
  replay_fail_step = vec_get r_box 0
  replay_digest = dst_trace_digest r_tr

  # Delta-debug shrink the failing 24-op schedule down to the minimal failing op sequence!
  n_ops = vec_len op_kind
  mask = vec_new n_ops
  trial = vec_new n_ops
  dst_shrink_mask_init mask n_ops
  chunk = n_ops >> 1
  if chunk < 1
    chunk = 1
  end
  s_box = vec_new 2
  vec_push s_box -1
  shrink_trials = 0
  while chunk >= 1
    cursor = 0
    progress = 0
    while (dst_shrink_step mask trial cursor chunk) > 0
      shrink_trials += 1
      if (__run_buggy_schedule fail_seed op_kind op_a op_b trial 0 s_box) != 0
        dst_shrink_accept mask trial
        progress = 1
      else
        cursor += chunk
      end
    end
    if progress == 0
      chunk = chunk >> 1
    else
      ac = dst_shrink_active_count mask
      half = ac >> 1
      if chunk > half
        chunk = half
      end
    end
  end

  shrunk_ops = vec_new 8
  for i in 0..n_ops
    if (vec_get mask i) != 0
      vec_push shrunk_ops (vec_get op_kind i)
    end
  end

  __wal_print_kv_i64 "FAIL_SEED" 9 fail_seed
  __wal_print_kv_i64 "REPLAY_FAILED" 13 r_failed
  __wal_print_kv_i64 "ORIG_FAIL_STEP" 14 orig_fail_step
  __wal_print_kv_i64 "REPLAY_FAIL_STEP" 16 replay_fail_step
  __wal_print_kv_hex "ORIG_DIGEST" 11 orig_digest
  __wal_print_kv_hex "REPLAY_DIGEST" 13 replay_digest
  __wal_print_kv_i64 "ORIG_STEPS" 10 n_ops
  __wal_print_kv_i64 "SHRUNK_STEPS" 12 (vec_len shrunk_ops)
  __wal_print_kv_i64 "SHRINK_TRIALS" 13 shrink_trials
  if (vec_len shrunk_ops) >= 1
    __wal_print_kv_i64 "SHRUNK_OP0" 10 (vec_get shrunk_ops 0)
  end
  if (vec_len shrunk_ops) >= 2
    __wal_print_kv_i64 "SHRUNK_OP1" 10 (vec_get shrunk_ops 1)
  end

  fmt = bytes_new 512
  dst_trace_fmt orig_trace fmt
  io_write 1 (bytes_ptr fmt) (bytes_len fmt)
  return 0

# Runs one seed of the FIXED WAL/KV store (fsync before ACK + 64-bit checksum + monotonic seq)
# under heavy network faults (drop/dup/reorder/partition/crash) + power-loss torn disk crashes.
# Returns 1 if seed PASSED all invariants, 0 on any violation.
# Accumulates metrics into `totals` vec:
#   [0]=writes, [1]=fsyncs, [2]=crashes, [3]=torn_rejected,
#   [4]=sent, [5]=delivered, [6]=dropped, [7]=duped, [8]=part_dropped, [9]=last_digest
io __run_fixed_seed (seed:i64, totals:vec) -> i64
  rng = dst_rng_new seed
  clk = dst_clock_new
  net:DstNet = dst_net_new 2 15 15 25 5 50
  disk:DstDisk = dst_disk_new 64
  tr = dst_trace_new seed

  committed_seq = vec_new 8
  committed_val = vec_new 8
  server_seq = vec_new 8
  rec_seq = vec_new 8
  for k in 0..8
    vec_push committed_seq 0
    vec_push committed_val 0
    vec_push server_seq 0
    vec_push rec_seq 0
  end
  expected_val_by_seq = vec_new 64
  for s in 0..64
    vec_push expected_val_by_seq 0
  end
  torn_box = vec_new 2
  vec_push torn_box 0

  next_req_seq = 1
  wal_slot = 0
  msg = bytes_new 32
  rec = bytes_new 48
  meta = vec_new 8
  pay = bytes_new 32
  tout = vec_new 4

  for step in 0..48
    act = dst_range rng 0 99
    if act < 40 && next_req_seq < 60
      key = dst_range rng 0 7
      val = dst_range rng 1000 999999
      seq = next_req_seq
      next_req_seq += 1
      vec_set expected_val_by_seq seq val
      __wal_encode_msg msg seq key val
      enq = dst_net_send net rng clk 0 1 1 (bytes_ptr msg) 24
      dst_trace_push tr (DST_EV_SEND) seq key enq
    elif act < 70
      for d in 0..2
        if (dst_net_deliver_next net clk meta pay) == 0
          break
        end
        dst_node = vec_get meta 2
        tag = vec_get meta 3
        p = bytes_ptr pay
        rs = __wal_read_i64_le p 0
        rk = __wal_read_i64_le p 8
        rv = __wal_read_i64_le p 16
        if dst_node == 1 && tag == 1
          if rk >= 0 && rk < 8 && rs > (vec_get server_seq rk) && wal_slot < 62
            __wal_encode_rec rec rs rk rv
            dst_disk_write disk wal_slot (bytes_ptr rec) 40
            # FIXED: fsync BEFORE acknowledging write!
            dst_disk_fsync disk
            wal_slot += 1
            vec_set server_seq rk rs
            dst_net_send net rng clk 1 0 2 (bytes_ptr pay) 24
            dst_trace_push tr (DST_EV_FSYNC) rs rk rv
          end
        elif dst_node == 0 && tag == 2
          if rk >= 0 && rk < 8 && rs > (vec_get committed_seq rk)
            vec_set committed_seq rk rs
            vec_set committed_val rk rv
            dst_trace_push tr (DST_EV_DELIVER) rs rk rv
          end
        end
      end
    elif act < 78
      if (dst_chance rng 1 2) != 0
        if (dst_chance rng 1 2) != 0
          dst_net_partition net 0 1
          dst_trace_push tr (DST_EV_PARTITION) 0 1 step
        else
          dst_net_partition net 1 0
          dst_trace_push tr (DST_EV_PARTITION) 1 0 step
        end
      else
        dst_net_heal_all net
        dst_trace_push tr (DST_EV_HEAL) 0 0 step
      end
    elif act < 84
      if (dst_net_is_crashed net 1) == 0
        dst_net_crash_node net 1
        dst_trace_push tr (DST_EV_CRASH) 1 step 0
      else
        dst_net_restart_node net 1
        dst_trace_push tr (DST_EV_RESTART) 1 step 0
      end
    elif act < 96
      # Write an unflushed speculative record to scratch page 63 before sudden power loss
      # so torn writes are actively generated and must be cleanly rejected by checksum!
      __wal_encode_rec rec 999 0 0x123456
      dst_disk_write disk 63 (bytes_ptr rec) 40
      dst_disk_crash disk rng 25
      dst_trace_push tr (DST_EV_DISK_CRASH) step disk.lost_writes disk.torn_writes
      ok = __wal_recover_and_verify disk 64 committed_seq committed_val expected_val_by_seq rec_seq torn_box
      if ok == 0
        return 0
      end
      # Server resumes from recovered durable state
      for k in 0..8
        vec_set server_seq k (vec_get rec_seq k)
      end
    else
      dl = dst_range rng 1 100
      dst_timer_schedule clk dl step 0
      dst_timer_pop clk tout
      dst_trace_push tr (DST_EV_TIMER) step dl (dst_now_ns clk)
    end
  end

  # Final heal + restart + drain + crash + recovery verification
  dst_net_heal_all net
  dst_net_restart_node net 1
  while (dst_net_deliver_next net clk meta pay) != 0
    dst_node = vec_get meta 2
    tag = vec_get meta 3
    p = bytes_ptr pay
    rs = __wal_read_i64_le p 0
    rk = __wal_read_i64_le p 8
    rv = __wal_read_i64_le p 16
    if dst_node == 1 && tag == 1
      if rk >= 0 && rk < 8 && rs > (vec_get server_seq rk) && wal_slot < 62
        __wal_encode_rec rec rs rk rv
        dst_disk_write disk wal_slot (bytes_ptr rec) 40
        dst_disk_fsync disk
        wal_slot += 1
        vec_set server_seq rk rs
        dst_net_send net rng clk 1 0 2 (bytes_ptr pay) 24
      end
    elif dst_node == 0 && tag == 2
      if rk >= 0 && rk < 8 && rs > (vec_get committed_seq rk)
        vec_set committed_seq rk rs
        vec_set committed_val rk rv
      end
    end
  end
  dst_disk_crash disk rng 25
  ok_final = __wal_recover_and_verify disk 64 committed_seq committed_val expected_val_by_seq rec_seq torn_box
  if ok_final == 0
    return 0
  end

  dig = dst_trace_digest tr
  if totals != 0
    vec_set totals 0 ((vec_get totals 0) + disk.writes)
    vec_set totals 1 ((vec_get totals 1) + disk.fsyncs)
    vec_set totals 2 ((vec_get totals 2) + disk.crashes)
    vec_set totals 3 ((vec_get totals 3) + (vec_get torn_box 0))
    vec_set totals 4 ((vec_get totals 4) + net.sent)
    vec_set totals 5 ((vec_get totals 5) + net.delivered)
    vec_set totals 6 ((vec_get totals 6) + net.dropped)
    vec_set totals 7 ((vec_get totals 7) + net.duplicated)
    vec_set totals 8 ((vec_get totals 8) + net.partition_dropped)
    vec_set totals 9 dig
  end
  return 1

io __cmd_fixed (num_seeds:i64) -> i64
  totals = vec_new 10
  for i in 0..10
    vec_push totals 0
  end
  passed = 0
  failed = 0
  agg_digest = 0xcbf29ce484222325
  for seed in 1..(num_seeds + 1)
    ok = __run_fixed_seed seed totals
    if ok != 0
      passed += 1
    else
      failed += 1
    end
    agg_digest = __dst_fnv1a_i64 agg_digest (vec_get totals 9)
  end

  # Verify two independent runs of seed 777 yield bit-for-bit identical trace digest!
  t_a = vec_new 10
  t_b = vec_new 10
  for i in 0..10
    vec_push t_a 0
    vec_push t_b 0
  end
  ok_a = __run_fixed_seed 777 t_a
  ok_b = __run_fixed_seed 777 t_b
  dig_a = vec_get t_a 9
  dig_b = vec_get t_b 9

  # Verify silent 1-bit storage corruption detection across 64 seeds
  bitflip_detected = 0
  rec = bytes_new 48
  out = bytes_new 48
  fields = vec_new 4
  for s in 1..65
    brng = dst_rng_new (s * 31337)
    bdisk = dst_disk_new 4
    __wal_encode_rec rec s (s & 7) (s * 997)
    dst_disk_write bdisk 0 (bytes_ptr rec) 40
    dst_disk_fsync bdisk
    dst_disk_corrupt_bit bdisk brng 0
    dst_disk_read bdisk 0 out
    if (__wal_decode_rec out fields) == 0
      bitflip_detected += 1
    end
  end

  __wal_print_kv_i64 "FIXED_SEEDS" 11 num_seeds
  __wal_print_kv_i64 "FIXED_PASSED" 12 passed
  __wal_print_kv_i64 "FIXED_FAILED" 12 failed
  __wal_print_kv_i64 "TOTAL_WRITES" 12 (vec_get totals 0)
  __wal_print_kv_i64 "TOTAL_FSYNCS" 12 (vec_get totals 1)
  __wal_print_kv_i64 "TOTAL_CRASHES" 13 (vec_get totals 2)
  __wal_print_kv_i64 "TORN_REJECTED" 13 (vec_get totals 3)
  __wal_print_kv_i64 "PKTS_SENT" 9 (vec_get totals 4)
  __wal_print_kv_i64 "PKTS_DELIVERED" 14 (vec_get totals 5)
  __wal_print_kv_i64 "PKTS_DROPPED" 12 (vec_get totals 6)
  __wal_print_kv_i64 "PKTS_DUPED" 10 (vec_get totals 7)
  __wal_print_kv_i64 "PART_DROPPED" 12 (vec_get totals 8)
  __wal_print_kv_hex "AGG_DIGEST" 10 agg_digest
  __wal_print_kv_i64 "REPLAY777_OK_A" 14 ok_a
  __wal_print_kv_i64 "REPLAY777_OK_B" 14 ok_b
  __wal_print_kv_hex "REPLAY777_DIGEST_A" 18 dig_a
  __wal_print_kv_hex "REPLAY777_DIGEST_B" 18 dig_b
  __wal_print_kv_i64 "BITFLIP_DETECTED" 16 bitflip_detected
  return 0

io __cmd_prng () -> i64
  seeds = vec_new 4
  vec_push seeds 0
  vec_push seeds 1
  vec_push seeds 42
  vec_push seeds 0xdeadbeefcafebabe
  out = bytes_new 512
  for si in 0..4
    sd = vec_get seeds si
    r = dst_rng_new sd
    for k in 0..8
      v = dst_next_u64 r
      __dst_push_hex16 out v
      bytes_push_u8 out 10
    end
  end
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0

io main ()
  argc = arg_count
  if argc < 1
    exit 1
  end
  cmd_p = arg_ptr 0
  cmd_l = arg_len 0
  if (str_eq cmd_p cmd_l "prng") != 0
    exit (__cmd_prng)
  elif (str_eq cmd_p cmd_l "buggy") != 0
    exit (__cmd_buggy)
  elif (str_eq cmd_p cmd_l "fixed") != 0
    exit (__cmd_fixed 1000)
  end
  exit 2
"#
    );

    let driver_parsed = ultra_ir::parse_module(&driver_src).expect("parse AOT dst harness");
    assert!(
        driver_parsed.externs.is_empty(),
        "AOT dst harness must remain ext:0"
    );
    let driver_checked = ultra_check::check_module(driver_parsed).expect("check AOT dst harness");
    build_aot_executable(&driver_checked, &[], &exe_path).expect("build AOT dst harness");

    // 2. Verify bit-exact 64-bit SplitMix64 + xoshiro256** output against Rust reference!
    let prng_out = Command::new(&exe_path)
        .arg("prng")
        .output()
        .expect("run prng check");
    assert!(
        prng_out.status.success(),
        "prng check failed: {}",
        String::from_utf8_lossy(&prng_out.stderr)
    );
    let prng_lines: Vec<&str> = std::str::from_utf8(&prng_out.stdout)
        .expect("utf8 prng output")
        .lines()
        .collect();
    let test_seeds: [u64; 4] = [0, 1, 42, 0xdead_beef_cafe_babe];
    assert_eq!(prng_lines.len(), test_seeds.len() * 8);
    for (si, &seed) in test_seeds.iter().enumerate() {
        let mut r = RefXoshiro256ss::from_seed(seed);
        for k in 0..8 {
            let expected = format!("{:016x}", r.next_u64());
            let got = prng_lines[si * 8 + k];
            assert_eq!(
                got, expected,
                "xoshiro256** mismatch for seed={seed:#x} draw={k}: got {got}, expected {expected}"
            );
        }
    }

    // 3. Buggy WAL/KV Store: catch durability bug, verify bit-for-bit replay & delta-debug shrink!
    let buggy_out = Command::new(&exe_path)
        .arg("buggy")
        .output()
        .expect("run buggy WAL simulation");
    assert!(
        buggy_out.status.success(),
        "buggy WAL sim failed: {}",
        String::from_utf8_lossy(&buggy_out.stderr)
    );
    let buggy_stdout = String::from_utf8(buggy_out.stdout).expect("utf8 buggy stdout");
    println!("=== BUGGY WAL/KV DST ===\n{buggy_stdout}");
    let bkv = parse_kv_output(&buggy_stdout);

    let fail_seed: i64 = bkv["FAIL_SEED"].parse().expect("FAIL_SEED");
    let replay_failed: i64 = bkv["REPLAY_FAILED"].parse().expect("REPLAY_FAILED");
    let orig_fail_step: i64 = bkv["ORIG_FAIL_STEP"].parse().expect("ORIG_FAIL_STEP");
    let replay_fail_step: i64 = bkv["REPLAY_FAIL_STEP"].parse().expect("REPLAY_FAIL_STEP");
    let orig_digest = &bkv["ORIG_DIGEST"];
    let replay_digest = &bkv["REPLAY_DIGEST"];
    let orig_steps: i64 = bkv["ORIG_STEPS"].parse().expect("ORIG_STEPS");
    let shrunk_steps: i64 = bkv["SHRUNK_STEPS"].parse().expect("SHRUNK_STEPS");
    let shrunk_op0: i64 = bkv["SHRUNK_OP0"].parse().expect("SHRUNK_OP0");
    let shrunk_op1: i64 = bkv["SHRUNK_OP1"].parse().expect("SHRUNK_OP1");

    assert!(fail_seed >= 1, "must catch a failing seed");
    assert_eq!(replay_failed, 1, "exact seed replay must reproduce failure");
    assert_eq!(
        orig_fail_step, replay_fail_step,
        "replay must fail at identical step"
    );
    assert_eq!(
        orig_digest, replay_digest,
        "replay must produce bit-for-bit identical trace digest"
    );
    assert_eq!(orig_steps, 24);
    assert_eq!(
        shrunk_steps, 2,
        "delta-debug shrinker must minimize 24-op trace to minimal 2-op repro (WRITE+ACK -> CRASH)"
    );
    assert_eq!(shrunk_op0, 1, "first shrunk op must be WRITE+ACK (1)");
    assert_eq!(shrunk_op1, 2, "second shrunk op must be CRASH (2)");
    assert!(
        buggy_stdout.contains(&format!("seed={fail_seed} ")),
        "dst_trace_fmt must contain exact failing seed=<N>"
    );

    // 4. Fixed WAL/KV Store: 1,000 deterministic seeds under crashes + drops + dups + reorders + partitions!
    let fixed_out_1 = Command::new(&exe_path)
        .arg("fixed")
        .output()
        .expect("run fixed WAL simulation (pass 1)");
    assert!(
        fixed_out_1.status.success(),
        "fixed WAL sim failed: {}",
        String::from_utf8_lossy(&fixed_out_1.stderr)
    );
    let fixed_stdout_1 = String::from_utf8(fixed_out_1.stdout).expect("utf8 fixed stdout 1");
    println!("=== FIXED WAL/KV DST (1,000 SEEDS) ===\n{fixed_stdout_1}");
    let fkv1 = parse_kv_output(&fixed_stdout_1);

    // Run a completely independent second process invocation to prove cross-process determinism!
    let fixed_out_2 = Command::new(&exe_path)
        .arg("fixed")
        .output()
        .expect("run fixed WAL simulation (pass 2)");
    assert!(fixed_out_2.status.success());
    let fixed_stdout_2 = String::from_utf8(fixed_out_2.stdout).expect("utf8 fixed stdout 2");
    let fkv2 = parse_kv_output(&fixed_stdout_2);

    assert_eq!(fkv1["FIXED_SEEDS"], "1000");
    assert_eq!(fkv1["FIXED_PASSED"], "1000");
    assert_eq!(fkv1["FIXED_FAILED"], "0");
    assert_eq!(fkv1["REPLAY777_OK_A"], "1");
    assert_eq!(fkv1["REPLAY777_OK_B"], "1");
    assert_eq!(
        fkv1["REPLAY777_DIGEST_A"], fkv1["REPLAY777_DIGEST_B"],
        "two independent runs of seed 777 must have identical trace digest"
    );
    assert_eq!(
        fkv1["AGG_DIGEST"], fkv2["AGG_DIGEST"],
        "two independent 1,000-seed process runs must have identical aggregate digest"
    );
    assert_eq!(
        fkv1["BITFLIP_DETECTED"], "64",
        "checksum must detect 64/64 deterministic 1-bit storage corruptions"
    );

    // Verify all fault classes were genuinely exercised across the 1,000 seeds!
    let total_fsyncs: i64 = fkv1["TOTAL_FSYNCS"].parse().expect("TOTAL_FSYNCS");
    let total_crashes: i64 = fkv1["TOTAL_CRASHES"].parse().expect("TOTAL_CRASHES");
    let torn_rejected: i64 = fkv1["TORN_REJECTED"].parse().expect("TORN_REJECTED");
    let pkts_dropped: i64 = fkv1["PKTS_DROPPED"].parse().expect("PKTS_DROPPED");
    let pkts_duped: i64 = fkv1["PKTS_DUPED"].parse().expect("PKTS_DUPED");
    let part_dropped: i64 = fkv1["PART_DROPPED"].parse().expect("PART_DROPPED");
    assert!(total_fsyncs > 5000, "expected heavy fsync traffic");
    assert!(total_crashes > 5000, "expected heavy power-loss crashes");
    assert!(torn_rejected > 500, "expected torn writes caught by checksum");
    assert!(pkts_dropped > 1000, "expected network packet drops");
    assert!(pkts_duped > 1000, "expected network packet duplicates");
    assert!(part_dropped > 1000, "expected network partition drops");

    let _ = std::fs::remove_dir_all(&work_dir);
}
