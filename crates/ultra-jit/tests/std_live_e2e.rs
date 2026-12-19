use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const LIVE_STD_SRC: &str = include_str!("../../../lib/std/live.ultra");

fn unique_tmp(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_live_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

#[test]
fn std_live_multi_epoch_lifecycle_and_cross_process_checkpoint_e2e() {
    // 0. Verify standalone `std/live.ultra` parses as 100% pure UltraLang (`ext:0`)
    //    with >= 8 native inline unit tests and passes full static checking.
    let live_mod = ultra_ir::parse_module(LIVE_STD_SRC).expect("parse std/live.ultra");
    assert!(
        live_mod.externs.is_empty(),
        "std/live.ultra must remain 100% pure UltraLang (ext:0)"
    );
    assert!(
        live_mod.tests.len() >= 8,
        "std/live.ultra must contain >= 8 inline tests (found {})",
        live_mod.tests.len()
    );
    ultra_check::check_module(live_mod).expect("check std/live.ultra");

    let work_dir = unique_tmp("lifecycle");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let ckpt_path = work_dir.join("live_state.uliv");
    let json_pre_path = work_dir.join("pre_restart.json");
    let json_post_path = work_dir.join("post_restart.json");
    let proc1_exe = work_dir.join("live_proc1_writer");
    let proc2_exe = work_dir.join("live_proc2_restorer");

    let p_ckpt = ckpt_path.to_str().expect("utf8 path");
    let p_jpre = json_pre_path.to_str().expect("utf8 path");
    let p_jpost = json_post_path.to_str().expect("utf8 path");

    // Process 1 (pure UltraLang, ext:0):
    //   - Boots epoch 0 with bounded registers (including negative bounds)
    //   - Mutates live state and verifies atomic out-of-range write rejection
    //   - Hot-swaps 0 -> 1 widening bounds & adding a new register while preserving state
    //   - Verifies failed swaps (dropped reg, out-of-range narrowed reg, invariant violation)
    //     leave state/epoch/history/hash 100% untouched
    //   - Swaps 1 -> 2, rolls back 2 -> 1 -> 0, confirms epoch-0 rollback returns 0
    //   - Re-upgrades 0 -> 1 -> 2, writes JSON inspection & BLAKE3-verified ULIV checkpoint to disk
    let proc1_src = format!(
        r#"{LIVE_STD_SRC}

io __e2e_fail (code)
  out = bytes_new 32
  bytes_push out "FAIL:" 5
  bytes_push_i64 out code
  bytes_push out "\n" 1
  io_write 2 (bytes_ptr out) (bytes_len out)
  return code

io main ()
  # --- Epoch 0: boot & bounded state mutations ---
  h = live_new "service_v0_source" 17
  if (live_epoch h) != 0 || (live_history_len h) != 0
    return (__e2e_fail 1)
  end
  r_msgs = live_add_reg h "msgs" 4 0 100 0
  r_conns = live_add_reg h "conns" 5 0 16 1
  r_temp = live_add_reg h "temp" 4 -50 50 0
  if r_msgs != 0 || r_conns != 1 || r_temp != 2
    return (__e2e_fail 2)
  end

  if (live_set h r_msgs 42) != 1 || (live_set h r_conns 7) != 1 || (live_set h r_temp -15) != 1
    return (__e2e_fail 3)
  end
  # Out-of-range writes MUST reject atomically!
  if (live_set h r_msgs 101) != 0 || (live_set h r_temp -51) != 0
    return (__e2e_fail 4)
  end
  if (live_get h r_msgs) != 42 || (live_get h r_temp) != -15
    return (__e2e_fail 5)
  end

  # --- Epoch 0 -> 1: widen `msgs` [0..1000] & add `retries` [0..10]=3 ---
  s1 = live_schema_new
  live_schema_add_reg s1 "msgs" 4 0 1000 0
  live_schema_add_reg s1 "conns" 5 0 16 0
  live_schema_add_reg s1 "temp" 4 -50 50 0
  live_schema_add_reg s1 "retries" 7 0 10 3
  if (live_check_compat h s1) != 1
    return (__e2e_fail 6)
  end
  if (live_swap h s1 "service_v1_source" 17 1) != 1
    return (__e2e_fail 7)
  end
  if (live_epoch h) != 1 || (live_history_len h) != 1 || (live_reg_count h) != 4
    return (__e2e_fail 8)
  end
  if (live_get_by_name h "msgs" 4) != 42 || (live_get_by_name h "conns" 5) != 7 || (live_get_by_name h "temp" 4) != -15 || (live_get_by_name h "retries" 7) != 3
    return (__e2e_fail 9)
  end
  if (live_set_by_name h "msgs" 4 250) != 1
    return (__e2e_fail 10)
  end

  # --- Failed swaps MUST leave state, epoch, history & hash 100% untouched ---
  # (a) Dropped register (`conns` omitted)
  s_drop = live_schema_new
  live_schema_add_reg s_drop "msgs" 4 0 1000 0
  live_schema_add_reg s_drop "temp" 4 -50 50 0
  live_schema_add_reg s_drop "retries" 7 0 10 3
  if (live_swap h s_drop "service_bad_drop" 16 1) != 0
    return (__e2e_fail 11)
  end

  # (b) Narrowed bound excludes live value (`msgs=250` outside `[0..100]`)
  s_nar = live_schema_new
  live_schema_add_reg s_nar "msgs" 4 0 100 0
  live_schema_add_reg s_nar "conns" 5 0 16 0
  live_schema_add_reg s_nar "temp" 4 -50 50 0
  live_schema_add_reg s_nar "retries" 7 0 10 3
  if (live_swap h s_nar "service_bad_nar" 15 1) != 0
    return (__e2e_fail 12)
  end

  # (c) Compatible schema, but invariant check fails (`inv_holds = 0`)
  s2 = live_schema_new
  live_schema_add_reg s2 "msgs" 4 0 2000 0
  live_schema_add_reg s2 "conns" 5 0 32 0
  live_schema_add_reg s2 "temp" 4 -50 50 0
  live_schema_add_reg s2 "retries" 7 0 10 3
  live_schema_add_reg s2 "canary" 6 0 1 1
  if (live_check_compat h s2) != 1
    return (__e2e_fail 13)
  end
  if (live_swap h s2 "service_bad_inv" 15 0) != 0
    return (__e2e_fail 14)
  end

  # Verify zero side effects from all 3 rejected swaps!
  if (live_epoch h) != 1 || (live_history_len h) != 1 || (live_reg_count h) != 4
    return (__e2e_fail 15)
  end
  if (live_get_by_name h "msgs" 4) != 250 || (live_find_reg h "canary" 6) != -1
    return (__e2e_fail 16)
  end
  hex1 = bytes_new 64
  live_hash_hex h hex1
  ref1 = blake3_hex "service_v1_source" 17
  if (mem_eq (bytes_ptr hex1) (bytes_ptr ref1) 64) != 1
    return (__e2e_fail 17)
  end

  # --- Epoch 1 -> 2, then full rollback chain 2 -> 1 -> 0 ---
  if (live_swap h s2 "service_v2_source" 17 1) != 1
    return (__e2e_fail 18)
  end
  if (live_set_by_name h "msgs" 4 900) != 1 || (live_set_by_name h "retries" 7 8) != 1
    return (__e2e_fail 19)
  end
  if (live_rollback h) != 1 || (live_epoch h) != 1 || (live_get_by_name h "msgs" 4) != 250 || (live_find_reg h "canary" 6) != -1
    return (__e2e_fail 20)
  end
  if (live_rollback h) != 1 || (live_epoch h) != 0 || (live_reg_count h) != 3 || (live_get_by_name h "msgs" 4) != 42 || (live_get_by_name h "temp" 4) != -15
    return (__e2e_fail 21)
  end
  if (live_rollback h) != 0
    return (__e2e_fail 22)
  end

  # --- Re-upgrade 0 -> 1 -> 2 and persist BLAKE3-verified checkpoint + JSON ---
  if (live_swap h s1 "service_v1_source" 17 1) != 1
    return (__e2e_fail 23)
  end
  if (live_set_by_name h "msgs" 4 314) != 1
    return (__e2e_fail 24)
  end
  if (live_swap h s2 "service_v2_source" 17 1) != 1
    return (__e2e_fail 25)
  end
  if (live_set_by_name h "msgs" 4 777) != 1 || (live_set_by_name h "retries" 7 5) != 1
    return (__e2e_fail 26)
  end

  jpre = bytes_new 512
  jlen = live_inspect_json h jpre
  if jlen <= 0
    return (__e2e_fail 27)
  end
  if (file_write "{p_jpre}" {p_jpre_len} (bytes_ptr jpre) jlen) != 0
    return (__e2e_fail 28)
  end

  ckpt = bytes_new 2048
  clen = live_checkpoint_encode h ckpt
  if clen < 100
    return (__e2e_fail 29)
  end
  if (file_write "{p_ckpt}" {p_ckpt_len} (bytes_ptr ckpt) clen) != 0
    return (__e2e_fail 30)
  end

  io_write 1 "PROC1_OK\n" 9
  return 0
"#,
        p_jpre_len = p_jpre.len(),
        p_ckpt_len = p_ckpt.len(),
    );

    let p1_mod = ultra_ir::parse_module(&proc1_src).expect("parse proc1");
    assert!(p1_mod.externs.is_empty(), "proc1 must have ext:0");
    let p1_checked = ultra_check::check_module(p1_mod).expect("check proc1");
    build_aot_executable(&p1_checked, &[], &proc1_exe).expect("build proc1 AOT");

    let run1 = Command::new(&proc1_exe).output().expect("run proc1");
    assert!(
        run1.status.success() && run1.stdout == b"PROC1_OK\n",
        "proc1 failed (exit={:?}): stdout={:?} stderr={}",
        run1.status.code(),
        String::from_utf8_lossy(&run1.stdout),
        String::from_utf8_lossy(&run1.stderr)
    );

    // Process 2 (completely fresh OS process simulating zero-`cc` binary restart / `execve`):
    //   - Reads `live_state.uliv` from disk
    //   - Restores exact `LiveHost` via `live_checkpoint_decode`
    //   - Verifies JSON parity, bounds enforcement, and full cross-process rollback (2 -> 1 -> 0)
    //   - Proves 1-bit tamper rejection at header, version, length, active body, history body,
    //     and trailing 32-byte BLAKE3 digest + truncation + trailing garbage rejection!
    let proc2_src = format!(
        r#"{LIVE_STD_SRC}

io __e2e_fail (code)
  out = bytes_new 32
  bytes_push out "FAIL2:" 6
  bytes_push_i64 out code
  bytes_push out "\n" 1
  io_write 2 (bytes_ptr out) (bytes_len out)
  return code

io main ()
  raw = file_read "{p_ckpt}" {p_ckpt_len}
  if raw == 0 || (bytes_len raw) < 100
    return (__e2e_fail 1)
  end
  clen = bytes_len raw
  # Copy mmap'd file into writable buffer for in-place bit-flip tamper tests.
  buf = bytes_new (clen + 8)
  bytes_push buf raw
  bp = bytes_ptr buf

  # 1. Restore exact LiveHost from disk checkpoint
  h = live_checkpoint_decode bp clen
  if h == 0
    return (__e2e_fail 2)
  end
  if (live_epoch h) != 2 || (live_history_len h) != 2 || (live_reg_count h) != 5
    return (__e2e_fail 3)
  end
  if (live_get_by_name h "msgs" 4) != 777 || (live_get_by_name h "conns" 5) != 7 || (live_get_by_name h "temp" 4) != -15 || (live_get_by_name h "retries" 7) != 5 || (live_get_by_name h "canary" 6) != 1
    return (__e2e_fail 4)
  end

  # Emit post-restart JSON for exact byte-for-byte comparison with Process 1
  jpost = bytes_new 512
  jlen = live_inspect_json h jpost
  if jlen <= 0 || (file_write "{p_jpost}" {p_jpost_len} (bytes_ptr jpost) jlen) != 0
    return (__e2e_fail 5)
  end

  # 2. Verify bounds preserved across process restart
  if (live_set_by_name h "msgs" 4 2001) != 0 || (live_set_by_name h "temp" 4 -51) != 0 || (live_set_by_name h "canary" 6 2) != 0
    return (__e2e_fail 6)
  end

  # 3. Verify multi-epoch rollback across process restart boundary (2 -> 1 -> 0)
  if (live_rollback h) != 1 || (live_epoch h) != 1 || (live_history_len h) != 1 || (live_reg_count h) != 4
    return (__e2e_fail 7)
  end
  if (live_get_by_name h "msgs" 4) != 314 || (live_get_by_name h "retries" 7) != 3 || (live_find_reg h "canary" 6) != -1
    return (__e2e_fail 8)
  end
  hx = bytes_new 64
  live_hash_hex h hx
  r1 = blake3_hex "service_v1_source" 17
  if (mem_eq (bytes_ptr hx) (bytes_ptr r1) 64) != 1
    return (__e2e_fail 9)
  end

  if (live_rollback h) != 1 || (live_epoch h) != 0 || (live_history_len h) != 0 || (live_reg_count h) != 3
    return (__e2e_fail 10)
  end
  if (live_get_by_name h "msgs" 4) != 42 || (live_get_by_name h "conns" 5) != 7 || (live_get_by_name h "temp" 4) != -15
    return (__e2e_fail 11)
  end
  live_hash_hex h hx
  r0 = blake3_hex "service_v0_source" 17
  if (mem_eq (bytes_ptr hx) (bytes_ptr r0) 64) != 1
    return (__e2e_fail 12)
  end
  if (live_rollback h) != 0
    return (__e2e_fail 13)
  end

  # 4. Exhaustive 1-bit tamper rejection across magic, version, length, active body,
  #    history snapshot body, and trailing 32-byte BLAKE3 digest!
  # Magic byte 0
  ptr_write_u8 bp 0 ((ptr_read_u8 bp 0) ^ 0x01)
  if (live_checkpoint_decode bp clen) != 0
    return (__e2e_fail 14)
  end
  ptr_write_u8 bp 0 ((ptr_read_u8 bp 0) ^ 0x01)

  # Version byte 4
  ptr_write_u8 bp 4 ((ptr_read_u8 bp 4) ^ 0x02)
  if (live_checkpoint_decode bp clen) != 0
    return (__e2e_fail 15)
  end
  ptr_write_u8 bp 4 ((ptr_read_u8 bp 4) ^ 0x02)

  # Total length byte 8
  ptr_write_u8 bp 8 ((ptr_read_u8 bp 8) ^ 0x04)
  if (live_checkpoint_decode bp clen) != 0
    return (__e2e_fail 16)
  end
  ptr_write_u8 bp 8 ((ptr_read_u8 bp 8) ^ 0x04)

  # Active epoch body byte (offset 32)
  ptr_write_u8 bp 32 ((ptr_read_u8 bp 32) ^ 0x08)
  if (live_checkpoint_decode bp clen) != 0
    return (__e2e_fail 17)
  end
  ptr_write_u8 bp 32 ((ptr_read_u8 bp 32) ^ 0x08)

  # History snapshot body byte (3/4 into payload)
  hpos = (clen * 3) >> 2
  ptr_write_u8 bp hpos ((ptr_read_u8 bp hpos) ^ 0x10)
  if (live_checkpoint_decode bp clen) != 0
    return (__e2e_fail 18)
  end
  ptr_write_u8 bp hpos ((ptr_read_u8 bp hpos) ^ 0x10)

  # First byte of trailing 32-byte BLAKE3 digest
  ptr_write_u8 bp (clen - 32) ((ptr_read_u8 bp (clen - 32)) ^ 0x20)
  if (live_checkpoint_decode bp clen) != 0
    return (__e2e_fail 19)
  end
  ptr_write_u8 bp (clen - 32) ((ptr_read_u8 bp (clen - 32)) ^ 0x20)

  # Last byte of trailing 32-byte BLAKE3 digest
  ptr_write_u8 bp (clen - 1) ((ptr_read_u8 bp (clen - 1)) ^ 0x80)
  if (live_checkpoint_decode bp clen) != 0
    return (__e2e_fail 20)
  end
  ptr_write_u8 bp (clen - 1) ((ptr_read_u8 bp (clen - 1)) ^ 0x80)

  # Truncation & trailing-byte rejection
  if (live_checkpoint_decode bp (clen - 1)) != 0 || (live_checkpoint_decode bp (clen >> 1)) != 0 || (live_checkpoint_decode bp 48) != 0
    return (__e2e_fail 21)
  end
  bytes_push_u8 buf 0
  if (live_checkpoint_decode (bytes_ptr buf) (clen + 1)) != 0
    return (__e2e_fail 22)
  end

  # Restored exact buffer decodes cleanly again!
  h_ok = live_checkpoint_decode (bytes_ptr buf) clen
  if h_ok == 0 || (live_epoch h_ok) != 2
    return (__e2e_fail 23)
  end

  io_write 1 "PROC2_OK\n" 9
  return 0
"#,
        p_ckpt_len = p_ckpt.len(),
        p_jpost_len = p_jpost.len(),
    );

    let p2_mod = ultra_ir::parse_module(&proc2_src).expect("parse proc2");
    assert!(p2_mod.externs.is_empty(), "proc2 must have ext:0");
    let p2_checked = ultra_check::check_module(p2_mod).expect("check proc2");
    build_aot_executable(&p2_checked, &[], &proc2_exe).expect("build proc2 AOT");

    let run2 = Command::new(&proc2_exe).output().expect("run proc2");
    assert!(
        run2.status.success() && run2.stdout == b"PROC2_OK\n",
        "proc2 failed (exit={:?}): stdout={:?} stderr={}",
        run2.status.code(),
        String::from_utf8_lossy(&run2.stdout),
        String::from_utf8_lossy(&run2.stderr)
    );

    let j_pre = std::fs::read_to_string(&json_pre_path).expect("read pre_restart.json");
    let j_post = std::fs::read_to_string(&json_post_path).expect("read post_restart.json");
    let ckpt_bytes = std::fs::read(&ckpt_path).expect("read live_state.uliv");
    assert_eq!(&ckpt_bytes[0..4], b"ULIV");
    assert_eq!(
        j_pre, j_post,
        "pre- and post-restart live_inspect_json must match byte-for-byte"
    );
    assert!(
        j_pre.contains("\"epoch\":2")
            && j_pre.contains("\"history\":2")
            && j_pre.contains("\"msgs\":777")
            && j_pre.contains("\"temp\":-15")
            && j_pre.contains("\"canary\":1"),
        "unexpected inspect json: {j_pre}"
    );
    eprintln!(
        "[std/live lifecycle e2e] ckpt={}B json={}",
        ckpt_bytes.len(),
        j_pre
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn std_live_coexists_with_std_checker_and_std_pull_zero_collisions() {
    let work_dir = unique_tmp("coexist");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let driver_exe = work_dir.join("pillars_coexist_driver");

    // Combine ALL self-hosted pillars (`std/checker` + `std/pull` + `std/live`, sharing `std/blake3`)
    // in one pure-UltraLang (`ext:0`) program!
    //   1. `std/checker` exhaustively verifies v1 spec -> `inv_holds = checker_ok ch` (1)
    //   2. `std/checker` rejects buggy v2 spec -> `inv_holds = checker_ok ch_bad` (0)
    //   3. `std/live` gates live hot-swap on `std/checker`'s verdict, commits v1, rejects v2!
    //   4. `std/pull` packs v1 spec into a verified `UPUL` capsule & extracts it byte-for-byte!
    let driver_src = format!(
        r#"use std/checker
use std/pull
{LIVE_STD_SRC}

io main ()
  # 1. Verified v1 spec (passes exhaustive model checking)
  spec_v1 = bytes_new 512
  bytes_push spec_v1 "state Counter\n"
  bytes_push spec_v1 "reg count 0..5 0\n"
  bytes_push spec_v1 "reg armed 0..1 1\n"
  bytes_push spec_v1 "inv bounded reg_bound count <= 5\n"
  bytes_push spec_v1 "tx INC ()\n"
  bytes_push spec_v1 "guard count < 5\n"
  bytes_push spec_v1 "count = count + 1\n"

  ch1 = checker_parse (bytes_ptr spec_v1) (bytes_len spec_v1)
  if (checker_run ch1 256) != 1 || (checker_ok ch1) != 1
    return 1
  end

  # 2. Broken v2 spec (fails invariant `never_two`)
  spec_bad = bytes_new 512
  bytes_push spec_bad "state Counter\n"
  bytes_push spec_bad "reg count 0..5 0\n"
  bytes_push spec_bad "reg armed 0..1 1\n"
  bytes_push spec_bad "inv never_two expr count != 2\n"
  bytes_push spec_bad "tx INC ()\n"
  bytes_push spec_bad "guard count < 5\n"
  bytes_push spec_bad "count = count + 1\n"

  ch_bad = checker_parse (bytes_ptr spec_bad) (bytes_len spec_bad)
  if (checker_run ch_bad 256) != 0 || (checker_ok ch_bad) != 0
    return 2
  end

  # 3. `std/live` gates hot-swap on `std/checker` verdict!
  h = live_new "v0_counter" 10
  live_add_reg h "count" 5 0 3 0
  if (live_set_by_name h "count" 5 2) != 1
    return 3
  end

  s1 = live_schema_new
  live_schema_add_reg s1 "count" 5 0 5 0
  live_schema_add_reg s1 "armed" 5 0 1 1

  # Swap gated by verified `checker_ok ch1` (= 1) succeeds and preserves count=2!
  if (live_swap h s1 (bytes_ptr spec_v1) (bytes_len spec_v1) (checker_ok ch1)) != 1
    return 4
  end
  if (live_epoch h) != 1 || (live_get_by_name h "count" 5) != 2 || (live_get_by_name h "armed" 5) != 1
    return 5
  end

  # Swap gated by failed `checker_ok ch_bad` (= 0) atomically rejects!
  if (live_swap h s1 (bytes_ptr spec_bad) (bytes_len spec_bad) (checker_ok ch_bad)) != 0
    return 6
  end
  if (live_epoch h) != 1 || (live_get_by_name h "count" 5) != 2
    return 7
  end

  # 4. `std/pull` packs & extracts canonical v1 source, and BLAKE3 hex matches `std/live`!
  cap = bytes_new 1024
  clen = pull_pack_capsule (bytes_ptr spec_v1) (bytes_len spec_v1) cap
  if clen != (60 + (bytes_len spec_v1))
    return 8
  end
  rec = bytes_new 512
  if (pull_extract_capsule (bytes_ptr cap) clen rec) != 1
    return 9
  end
  if (bytes_len rec) != (bytes_len spec_v1) || (mem_eq (bytes_ptr rec) (bytes_ptr spec_v1) (bytes_len spec_v1)) != 1
    return 10
  end

  pull_hex = bytes_new 64
  live_hex = bytes_new 64
  if (pull_capsule_hash_hex (bytes_ptr cap) clen pull_hex) != 1
    return 11
  end
  if (live_hash_hex h live_hex) != 64
    return 12
  end
  if (mem_eq (bytes_ptr pull_hex) (bytes_ptr live_hex) 64) != 1
    return 13
  end

  io_write 1 "COEXIST_OK\n" 11
  return 0
"#
    );

    let driver_mod = ultra_ir::parse_module(&driver_src).expect("parse checker+pull+live driver");
    assert!(
        driver_mod.externs.is_empty(),
        "combined std/checker + std/pull + std/live program must have ext:0"
    );
    let driver_checked =
        ultra_check::check_module(driver_mod).expect("check checker+pull+live driver");
    build_aot_executable(&driver_checked, &[], &driver_exe).expect("build coexist driver AOT");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run coexist driver");
    assert!(
        run.status.success() && run.stdout == b"COEXIST_OK\n",
        "coexist driver failed (exit={:?}): stdout={:?} stderr={}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    eprintln!(
        "[std/live coexist e2e] std/checker + std/pull + std/live + std/blake3 ext:0 COEXIST_OK!"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
