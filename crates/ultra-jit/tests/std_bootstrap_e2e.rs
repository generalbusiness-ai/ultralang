use std::fmt::Write as _;
use std::process::Command;
use ultra_jit::aot::build_aot_executable;

#[test]
fn std_blake3_bit_for_bit_parity() {
    let pid = std::process::id();
    let lens = [
        0usize, 1, 3, 63, 64, 65, 128, 1023, 1024, 1025, 2048, 2049, 4096, 10000,
    ];
    let ir_ver = ultra_ir::IR_VERSION.to_le_bytes();
    let mut src = String::from(
        "use crypto/blake3\n\
         io main ()\n\
           out = bytes_new 1024\n\
           he = blake3_hex 0 0\n\
           bytes_push out (bytes_ptr he) (bytes_len he)\n\
           bytes_push_u8 out 10\n\
           buf = bytes_new 10016\n",
    );
    // Prefix matches ContentHash::hash_bytes("mod", &data[..n]): [IR_VERSION LE (2B), "mod", 0].
    let _ = writeln!(src, "  bytes_push_u8 buf {}", ir_ver[0]);
    let _ = writeln!(src, "  bytes_push_u8 buf {}", ir_ver[1]);
    src.push_str("  bytes_push buf \"mod\"\n");
    src.push_str("  bytes_push_u8 buf 0\n");
    src.push_str("  for i in 0..10000\n");
    src.push_str("    bytes_push_u8 buf (((i * 251) + 17) & 255)\n");
    src.push_str("  end\n");
    src.push_str("  p = bytes_ptr buf\n");
    for &n in &lens {
        let total = 6 + n;
        let _ = writeln!(src, "  h = blake3_hex p {total}");
        src.push_str("  bytes_push out (bytes_ptr h) (bytes_len h)\n");
        src.push_str("  bytes_push_u8 out 10\n");
    }
    src.push_str("  io_write 1 (bytes_ptr out) (bytes_len out)\n  0\n");

    let module = ultra_ir::parse_module(&src).expect("parse std/blake3 test");
    let checked = ultra_check::check_module(module).expect("check std/blake3 test");
    let tmp = std::env::temp_dir().join(format!("ultra_std_blake3_{pid}"));
    build_aot_executable(&checked, &[], &tmp).expect("build std/blake3 AOT");
    let output = Command::new(&tmp).output().expect("run std/blake3 AOT");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        output.status.success(),
        "std/blake3 failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let data: Vec<u8> = (0..10000usize)
        .map(|i| ((i * 251 + 17) & 255) as u8)
        .collect();
    let got = String::from_utf8(output.stdout).expect("utf8 stdout");
    let lines: Vec<&str> = got.lines().collect();
    assert_eq!(lines.len(), lens.len() + 1);
    assert_eq!(
        lines[0],
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        "std/blake3 empty-input official test vector mismatch"
    );
    for (&n, &got_hex) in lens.iter().zip(lines[1..].iter()) {
        let exp_hex = ultra_ir::ContentHash::hash_bytes("mod", &data[..n]).full_hex();
        assert_eq!(got_hex, exp_hex, "std/blake3 mismatch at payload length {n}");
    }
}

#[test]
fn std_arm64_encodings_exact() {
    let pid = std::process::id();
    let src = r#"
use binfmt/arm64

io main ()
  code = bytes_new 128
  arm64_prologue code 16
  arm64_add code 0 0 1
  arm64_sub code 0 0 2
  arm64_mul code 0 0 3
  arm64_cmp code 0 1
  arm64_cset code 0 11
  arm64_mov_imm64 code 9 42
  arm64_mov_imm64 code 10 -1
  arm64_cbz code 0 8
  arm64_b code -4
  arm64_mrs_cntvct code 0
  arm64_mrs_cntfrq code 1
  arm64_epilogue code 16
  io_write 1 (bytes_ptr code) (bytes_len code)
  0
end
"#;
    let module = ultra_ir::parse_module(src).expect("parse std/arm64 test");
    let checked = ultra_check::check_module(module).expect("check std/arm64 test");
    let tmp = std::env::temp_dir().join(format!("ultra_std_arm64_{pid}"));
    build_aot_executable(&checked, &[], &tmp).expect("build std/arm64 AOT");
    let output = Command::new(&tmp).output().expect("run std/arm64 AOT");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        output.status.success(),
        "std/arm64 failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let expected: &[u32] = &[
        0xA9BF_7BFD, // stp x29, x30, [sp, #-16]!
        0x9100_03FD, // mov x29, sp (add x29, sp, #0)
        0xD100_43FF, // sub sp, sp, #16
        0x8B01_0000, // add x0, x0, x1
        0xCB02_0000, // sub x0, x0, x2
        0x9B03_7C00, // mul x0, x0, x3
        0xEB01_001F, // cmp x0, x1
        0x9A9F_A7E0, // cset x0, lt (csinc x0, xzr, xzr, ge=10)
        0xD280_0549, // movz x9, #42
        0x9280_000A, // movn x10, #0 (-1)
        0xB400_0040, // cbz x0, #+8
        0x17FF_FFFF, // b #-4
        0xD53B_E040, // mrs x0, cntvct_el0
        0xD53B_E001, // mrs x1, cntfrq_el0
        0x9100_43FF, // add sp, sp, #16
        0xA8C1_7BFD, // ldp x29, x30, [sp], #16
        0xD65F_03C0, // ret
    ];
    assert_eq!(output.stdout.len(), expected.len() * 4);
    for (i, &exp) in expected.iter().enumerate() {
        let got = u32::from_le_bytes(output.stdout[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!(
            got, exp,
            "ARM64 insn {i} mismatch: got 0x{got:08X} vs exp 0x{exp:08X}"
        );
    }
}

#[test]
fn std_ultra_self_hosted_compiler_vm_swap_arm64_and_aot_build() {
    let pid = std::process::id();
    let child_exe = std::env::temp_dir().join(format!("ultra_std_self_built_child_{pid}"));
    let child_exe_s = child_exe.to_str().expect("utf8 tmp path");

    let src = format!(
        r#"
use compiler

io main ()
  fail = 0
  u:UltraEnv = ultra_new

  # 1. Compile multi-function module with state/reg, recursion, loops, bitwise compound ops, inline if.
  s1 = bytes_new 1024
  bytes_push s1 "state Counter\nreg cnt 0..10000 5\n\nfn fib (n:i64) -> i64\n  if n <= 1\n    return n\n  end\n  return (fib (n - 1)) + (fib (n - 2))\nend\n\nio gcd (a, b)\n  while b != 0\n    t = a % b\n    a = b\n    b = t\n  end\n  return a\nend\n\nio bitops (x)\n  x |= 15\n  x &= 255\n  x ^= 5\n  x <<= 2\n  x >>= 1\n  return x\nend\n\nio sum_even (n)\n  s = 0\n  for i in 0..n\n    if (i & 1) != 0\n      continue\n    end\n    if i > 10\n      break\n    end\n    s += i\n  end\n  return s\nend\n\nio inc ()\n  cnt += 1\n  return cnt\nend\n"
  if (ultra_compile u (bytes_ptr s1) (bytes_len s1)) != 1; fail = 1; end
  if (ultra_epoch u) != 1; fail = 2; end
  if (ultra_fn_count u) != 5; fail = 3; end

  # 2. Execute compiled functions in-process in the pure-Ultra VM!
  if (ultra_call1 u "fib" 3 15) != 610; fail = 4; end
  if (ultra_call2 u "gcd" 3 1071 462) != 21; fail = 5; end
  if (ultra_call1 u "bitops" 6 16) != (((((16 | 15) & 255) ^ 5) << 2) >> 1); fail = 6; end
  if (ultra_call1 u "sum_even" 8 100) != 30; fail = 7; end
  if (ultra_call0 u "inc" 3) != 6; fail = 8; end
  if (ultra_call0 u "inc" 3) != 7; fail = 9; end

  # 3. Live hot-swap: change `inc()` to `+10` while PRESERVING live `cnt == 7`!
  s2 = bytes_new 256
  bytes_push s2 "state Counter\nreg cnt 0..10000 5\nio inc ()\n  cnt += 10\n  return cnt\nend\n"
  if (ultra_swap u (bytes_ptr s2) (bytes_len s2)) != 1; fail = 10; end
  if (ultra_epoch u) != 2; fail = 11; end
  if (ultra_call0 u "inc" 3) != 17; fail = 12; end

  # 4. Reject broken swaps (static div-by-zero, undefined var) without touching live epoch!
  bad1 = bytes_new 128
  bytes_push bad1 "io bad (x)\n  return x / 0\nend\n"
  if (ultra_swap u (bytes_ptr bad1) (bytes_len bad1)) != 0; fail = 13; end
  if (ultra_err_len u) == 0; fail = 14; end
  bad2 = bytes_new 128
  bytes_push bad2 "io bad ()\n  return nope\nend\n"
  if (ultra_swap u (bytes_ptr bad2) (bytes_len bad2)) != 0; fail = 15; end
  if (ultra_epoch u) != 2; fail = 16; end

  # 5. Live rollback: revert `inc()` back to `+1` while STILL preserving `cnt == 17`!
  if (ultra_rollback u) != 1; fail = 17; end
  if (ultra_call0 u "inc" 3) != 18; fail = 18; end

  # 6. Verify canonical BLAKE3 hash identity (desugared `x += 1` == `x = x + 1` via std/blake3).
  ua:UltraEnv = ultra_new
  ub:UltraEnv = ultra_new
  sa = bytes_new 128
  bytes_push sa "io f (x)\n  x += 1\n  return x\nend\n"
  sb = bytes_new 128
  bytes_push sb "io f (x)\n  x = x + 1\n  return x\nend\n"
  if (ultra_compile ua (bytes_ptr sa) (bytes_len sa)) != 1; fail = 19; end
  if (ultra_compile ub (bytes_ptr sb) (bytes_len sb)) != 1; fail = 20; end
  ha:bytes = ultra_hash ua
  hb:bytes = ultra_hash ub
  if (bytes_len ha) != 64; fail = 21; end
  if (mem_eq (bytes_ptr ha) (bytes_ptr hb) 64) != 1; fail = 22; end

  # 7. Verify direct ARM64 machine-code emission via std/arm64 (valid STP prologue & RET epilogue).
  mc:bytes = ultra_emit_arm64 u 1
  mcl = bytes_len mc
  if mcl < 16 || (mcl & 3) != 0; fail = 23; end
  mp = bytes_ptr mc
  first_w = (ptr_read_u8 mp 0) | ((ptr_read_u8 mp 1) << 8) | ((ptr_read_u8 mp 2) << 16) | ((ptr_read_u8 mp 3) << 24)
  last_w = (ptr_read_u8 mp (mcl - 4)) | ((ptr_read_u8 mp (mcl - 3)) << 8) | ((ptr_read_u8 mp (mcl - 2)) << 16) | ((ptr_read_u8 mp (mcl - 1)) << 24)
  if first_w != 0xA9BF7BFD; fail = 24; end
  if last_w != 0xD65F03C0; fail = 25; end

  # 8. Self-hosted native AOT build: compile a new UltraLang program into a real Mach-O binary!
  uc:UltraEnv = ultra_new
  sc = bytes_new 512
  bytes_push sc "fn fact (n:i64) -> i64\n  if n <= 1\n    return 1\n  end\n  return n * (fact (n - 1))\nend\nio main ()\n  print_i64 (fact 10)\n  return 0\nend\n"
  if (ultra_compile uc (bytes_ptr sc) (bytes_len sc)) != 1; fail = 26; end
  ep = bytes_new 256
  bytes_push ep "{child_exe_s}"
  if (ultra_build_exe uc (bytes_ptr ep) (bytes_len ep)) != 1; fail = 27; end

  exit fail
end
"#
    );

    let module = ultra_ir::parse_module(&src).expect("parse std/ultra test");
    let checked = ultra_check::check_module(module).expect("check std/ultra test");
    let tmp = std::env::temp_dir().join(format!("ultra_std_ultra_{pid}"));
    build_aot_executable(&checked, &[], &tmp).expect("build std/ultra AOT");
    let output = Command::new(&tmp).output().expect("run std/ultra AOT");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        output.status.success(),
        "std/ultra self-hosted compiler test failed with exit {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );

    // Execute the native binary that was compiled BY `std/ultra` inside the running UltraLang process!
    let child_out = Command::new(&child_exe)
        .output()
        .expect("run native binary compiled by std/ultra");
    let _ = std::fs::remove_file(&child_exe);
    assert!(
        child_out.status.success(),
        "self-compiled child binary failed: {}",
        String::from_utf8_lossy(&child_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&child_out.stdout), "3628800\n");
}

/// Runs the compiled `std/ultra.ultra` compiler (as a real standalone UltraLang program!)
/// to compile `target_src` into a standalone native executable at `out_exe`.
fn self_compile_with_std_ultra(target_src: &str, tag: &str) -> std::path::PathBuf {
    let pid = std::process::id();
    let driver_exe = std::env::temp_dir().join(format!("ultra_stage2_driver_{tag}_{pid}"));
    let src_file = std::env::temp_dir().join(format!("ultra_stage2_src_{tag}_{pid}.ultra"));
    let out_exe = std::env::temp_dir().join(format!("ultra_stage2_out_{tag}_{pid}"));

    std::fs::write(&src_file, target_src).expect("write stage2 target source");

    let driver_src = r#"
use compiler

io main ()
  argc = arg_count
  if argc < 2
    io_write 2 "usage: driver <src.ultra> <out_exe>\n"
    exit 2
  end
  src = file_read (arg_ptr 0) (arg_len 0)
  if src == 0 || (bytes_len src) == 0
    io_write 2 "failed to read source file\n"
    exit 3
  end
  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr src) (bytes_len src)) != 1
    io_write 2 "ultra_compile error: "
    io_write 2 (ultra_err_ptr u) (ultra_err_len u)
    io_write 2 "\n"
    exit 4
  end
  if (ultra_build_exe u (arg_ptr 1) (arg_len 1)) != 1
    io_write 2 "ultra_build_exe failed\n"
    exit 5
  end
  return 0
end
"#;

    let module = ultra_ir::parse_module(driver_src).expect("parse stage2 driver");
    let checked = ultra_check::check_module(module).expect("check stage2 driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build stage2 driver AOT");

    let run = Command::new(&driver_exe)
        .arg(&src_file)
        .arg(&out_exe)
        .output()
        .expect("run stage2 driver");
    let _ = std::fs::remove_file(&driver_exe);
    let _ = std::fs::remove_file(&src_file);
    assert!(
        run.status.success(),
        "std/ultra failed to compile `{tag}` (exit {:?}):\nstderr: {}\nstdout: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run.stdout),
    );
    out_exe
}

#[test]
fn stage2_self_compiled_std_blake3_exact_test_vectors() {
    let blake3_src = include_str!("../../../lib/crypto/blake3.ultra");
    let ir_ver = ultra_ir::IR_VERSION.to_le_bytes();
    let lens = [0usize, 1025, 5000];

    let mut full_src = String::with_capacity(blake3_src.len() + 2048);
    full_src.push_str(blake3_src);
    full_src.push_str("\nuse crypto/blake3\n\nio main ()\n");
    full_src.push_str("  out = bytes_new 1024\n");
    // 1. Official empty-input test vector: ""
    full_src.push_str("  h0 = blake3_hex 0 0\n");
    full_src.push_str("  bytes_push out (bytes_ptr h0) (bytes_len h0)\n");
    full_src.push_str("  bytes_push_u8 out 10\n");
    // 2. Official "abc" test vector via blake3_bytes_hex
    full_src.push_str("  abc = bytes_new 8\n");
    full_src.push_str("  bytes_push abc \"abc\"\n");
    full_src.push_str("  h1 = blake3_bytes_hex abc\n");
    full_src.push_str("  bytes_push out (bytes_ptr h1) (bytes_len h1)\n");
    full_src.push_str("  bytes_push_u8 out 10\n");
    // 3. ContentHash-framed payloads: 0B, 1025B (multi-chunk), 5000B (Merkle tree)
    full_src.push_str("  buf = bytes_new 5016\n");
    let _ = writeln!(full_src, "  bytes_push_u8 buf {}", ir_ver[0]);
    let _ = writeln!(full_src, "  bytes_push_u8 buf {}", ir_ver[1]);
    full_src.push_str("  bytes_push buf \"mod\"\n");
    full_src.push_str("  bytes_push_u8 buf 0\n");
    full_src.push_str("  for i in 0..5000\n");
    full_src.push_str("    bytes_push_u8 buf (((i * 251) + 17) & 255)\n");
    full_src.push_str("  end\n");
    full_src.push_str("  p = bytes_ptr buf\n");
    for &n in &lens {
        let total = 6 + n;
        let _ = writeln!(full_src, "  hn = blake3_hex p {total}");
        full_src.push_str("  bytes_push out (bytes_ptr hn) (bytes_len hn)\n");
        full_src.push_str("  bytes_push_u8 out 10\n");
    }
    full_src.push_str("  io_write 1 (bytes_ptr out) (bytes_len out)\n");
    full_src.push_str("  return 0\nend\n");

    let child_exe = self_compile_with_std_ultra(&full_src, "blake3");
    let child_out = Command::new(&child_exe)
        .output()
        .expect("run self-compiled std/blake3 native binary");
    let _ = std::fs::remove_file(&child_exe);
    assert!(
        child_out.status.success(),
        "self-compiled std/blake3 binary failed: {}",
        String::from_utf8_lossy(&child_out.stderr)
    );

    let got = String::from_utf8(child_out.stdout).expect("utf8 stdout");
    let lines: Vec<&str> = got.lines().collect();
    assert_eq!(lines.len(), 2 + lens.len(), "unexpected output:\n{got}");
    assert_eq!(
        lines[0],
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        "self-compiled std/blake3 empty vector mismatch"
    );
    assert_eq!(
        lines[1],
        "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
        "self-compiled std/blake3 'abc' vector mismatch"
    );
    let data: Vec<u8> = (0..5000usize)
        .map(|i| ((i * 251 + 17) & 255) as u8)
        .collect();
    for (&n, &got_hex) in lens.iter().zip(lines[2..].iter()) {
        let exp_hex = ultra_ir::ContentHash::hash_bytes("mod", &data[..n]).full_hex();
        assert_eq!(
            got_hex, exp_hex,
            "self-compiled std/blake3 mismatch at payload length {n}"
        );
    }
}

#[test]
fn stage2_self_compiled_std_arm64_exact_machine_code() {
    let pid = std::process::id();
    let arm64_src = include_str!("../../../lib/binfmt/arm64.ultra");
    let harness = r#"
io main ()
  code = bytes_new 256
  arm64_prologue code 16
  arm64_add code 0 0 1
  arm64_sub code 0 0 2
  arm64_mul code 0 0 3
  arm64_sdiv code 0 0 4
  arm64_msub code 0 0 4 5
  arm64_cmp code 0 1
  arm64_cset code 0 11
  arm64_csel code 0 1 2 12
  arm64_mov_imm64 code 9 42
  arm64_mov_imm64 code 10 -1
  arm64_mov_imm64 code 11 0x123456789ABC
  patch_at = bytes_len code
  arm64_cbz code 0 0
  arm64_b code -4
  arm64_patch_u32 code patch_at (0xB4000000 | (((8 >> 2) & 0x7FFFF) << 5) | 0)
  arm64_epilogue code 16
  io_write 1 (bytes_ptr code) (bytes_len code)
  return 0
end
"#;

    // 1. Reference output from host Cranelift AOT
    let host_src = format!("use binfmt/arm64\n{harness}");
    let host_mod = ultra_ir::parse_module(&host_src).expect("parse host arm64 harness");
    let host_chk = ultra_check::check_module(host_mod).expect("check host arm64 harness");
    let host_exe = std::env::temp_dir().join(format!("ultra_host_arm64_ref_{pid}"));
    build_aot_executable(&host_chk, &[], &host_exe).expect("build host arm64 AOT");
    let host_out = Command::new(&host_exe)
        .output()
        .expect("run host arm64 AOT");
    let _ = std::fs::remove_file(&host_exe);
    assert!(host_out.status.success());

    // 2. Self-compiled output from `std/ultra.ultra` compiling the real `std/arm64.ultra`!
    let self_src = format!("{arm64_src}\n{harness}");
    let self_exe = self_compile_with_std_ultra(&self_src, "arm64");
    let self_out = Command::new(&self_exe)
        .output()
        .expect("run self-compiled std/arm64 native binary");
    let _ = std::fs::remove_file(&self_exe);
    assert!(
        self_out.status.success(),
        "self-compiled std/arm64 binary failed: {}",
        String::from_utf8_lossy(&self_out.stderr)
    );

    // Bit-for-bit identical AArch64 machine code!
    assert!(!host_out.stdout.is_empty());
    assert_eq!(host_out.stdout.len() % 4, 0);
    assert_eq!(
        self_out.stdout, host_out.stdout,
        "self-compiled std/arm64 machine code diverged from host Cranelift AOT"
    );
}

#[test]
fn stage2_self_compiled_structs_bytes_vec_map_const_os() {
    let pid = std::process::id();
    let tmp_txt = std::env::temp_dir().join(format!("ultra_stage2_rw_{pid}.txt"));
    let tmp_txt_s = tmp_txt.to_str().expect("utf8 path");

    let prog_src = format!(
        r#"
use std/nonexistent_ignored

const WEIGHTS = [10, 20, -5, 0x20, 'A']

struct Counter
  total: i64
  tag: i64
  buf: i64
end

test ignored_top_level_test
  x = 1
  if x == 1
    assert_eq x 1
  end
end

io bump (c:Counter, delta)
  c.total += delta
  return c.total
end

io sum_vec (v:vec)
  s = 0
  n = vec_len v
  for i in 0..n
    s += v[i]
  end
  return s
end

io mutate_bytes (b:bytes)
  b[0] = 'U'
  bytes_set b 1 'L'
  return (b[0] << 8) | (bytes_get b 1)
end

io main ()
  # Const arrays
  assert_eq (const_len WEIGHTS) 5
  assert_eq (const_get WEIGHTS 0) 10
  assert_eq (const_get WEIGHTS 2) -5
  assert_eq (const_get WEIGHTS 3) 32
  assert_eq (const_get WEIGHTS 4) 65

  # Structs: alloc & new, field reads/writes/compound assigns
  c = alloc Counter
  c.total = 100
  c.tag = 7
  c.buf = bytes_new 32
  assert_eq (bump c 23) 123
  assert_eq c.total 123

  c2 = new Counter
  c2.total = 5
  c2.total += 10
  assert_eq c2.total 15

  # Bytes + indexed sugar + escapes
  b = bytes_new 32
  bytes_push b "xx_ok\n"
  hdr = mutate_bytes b
  assert_eq hdr (('U' << 8) | 'L')
  assert_eq (bytes_len b) 6
  assert_eq (mem_find_u8 (bytes_ptr b) (bytes_len b) '_') 2
  assert (str_eq (bytes_ptr b) (bytes_len b) "UL_ok\n")

  # Vec + indexed sugar + sort
  v = vec_new 8
  vec_push v 30
  vec_push v 10
  vec_push v 20
  v[1] = 15
  v[1] += 5
  assert_eq (vec_get v 1) 20
  assert_eq (sum_vec v) 70
  vec_sort v
  assert_eq v[0] 20
  assert_eq v[2] 30
  vec_clear v
  assert_eq (vec_len v) 0

  # Map (i64 & slice values)
  m = map_new
  map_set_i64 m "alpha" 41
  assert_eq (map_add_i64 m "alpha" 1) 42
  assert_eq (map_get_i64 m "alpha" -1) 42
  assert_eq (map_has m "alpha") 1
  assert_eq (map_del m "alpha") 1
  assert_eq (map_has m "alpha") 0
  map_set m "greeting" "hello"
  gp = map_get_ptr m "greeting"
  gl = map_get_len m "greeting"
  assert_eq gl 5
  assert (str_eq gp gl "hello")
  map_clear m
  assert_eq (map_has m "greeting") 0

  # Buf & Ptr reads/writes + mem_set/mem_cmp/parse_i64
  raw = buf_alloc 64
  mem_set raw 0x5A 8
  assert_eq (buf_get_u8 raw 3) 0x5A
  buf_set_u8 raw 0 0x12
  buf_set_i32 raw 4 0x12345678
  buf_set_i64 raw 8 0x1122334455667788
  assert_eq (buf_get_u8 raw 0) 0x12
  assert_eq (buf_get_u32 raw 4) 0x12345678
  assert_eq (buf_get_i64 raw 8) 0x1122334455667788
  ptr_write_i32 raw 16 -42
  ptr_write_i64 raw 24 9876543210
  assert_eq (ptr_read_i32 raw 16) -42
  assert_eq (ptr_read_i64 raw 24) 9876543210
  assert_eq (mem_cmp "abc" 3 "abd" 3) -1
  assert_eq (parse_i64 "-1337" 5) -1337

  # File I/O + for_lines + CLI args
  assert_eq (file_write "{tmp_txt_s}" "10\n20\n30\n") 0
  rb = file_read "{tmp_txt_s}"
  l_sum = 0
  for_lines lp ll in (bytes_ptr rb) (bytes_len rb)
    l_sum += parse_i64 lp ll
  end
  assert_eq l_sum 60
  path_remove "{tmp_txt_s}"

  # Emit structured summary including CLI arg 0
  out = bytes_new 128
  bytes_push out "ok:"
  bytes_push_i64 out c.total
  bytes_push out ":"
  bytes_push_i64 out l_sum
  bytes_push out ":"
  bytes_push_i64 out arg_count
  if arg_count >= 1
    bytes_push out ":"
    bytes_push out (arg_ptr 0) (arg_len 0)
  end
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#
    );

    let self_exe = self_compile_with_std_ultra(&prog_src, "features");
    let run = Command::new(&self_exe)
        .arg("bootstrap-b1")
        .output()
        .expect("run self-compiled stage2 features binary");
    let _ = std::fs::remove_file(&self_exe);
    let _ = std::fs::remove_file(&tmp_txt);
    assert!(
        run.status.success(),
        "self-compiled stage2 features binary failed (exit {:?}): {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "ok:123:60:1:bootstrap-b1\n"
    );
}

#[test]
fn stage2_to_stage3_true_self_hosting_fixed_point() {
    let pid = std::process::id();
    let blake3_src = include_str!("../../../lib/crypto/blake3.ultra");
    let arm64_src = include_str!("../../../lib/binfmt/arm64.ultra");
    let macho_src = include_str!("../../../lib/binfmt/macho.ultra");
    let elf_src = include_str!("../../../lib/binfmt/elf.ultra");
    let x86_64_src = include_str!("../../../lib/binfmt/x86_64.ultra");
    let pe_src = include_str!("../../../lib/binfmt/pe.ultra");
    let wasm_src = include_str!("../../../lib/binfmt/wasm.ultra");
    let pull_src = include_str!("../../../lib/std/pull.ultra");
    let compiler_ir_src = include_str!("../../../lib/compiler/ir.ultra");
    let compiler_c99_src = include_str!("../../../lib/compiler/c99.ultra");
    let compiler_arm64_src = include_str!("../../../lib/compiler/arm64.ultra");
    let compiler_x86_64_src = include_str!("../../../lib/compiler/x86_64.ultra");
    let compiler_wasm_src = include_str!("../../../lib/compiler/wasm.ultra");

    // Self-contained compiler CLI entry point:
    //   <compiler> <src.ultra> <out_exe> [out_c] [out_hash]
    let cli_main = r#"
io main ()
  argc = arg_count
  if argc < 2
    io_write 2 "usage: ultra_self <src> <out_exe> [out_c] [out_hash]\n"
    exit 2
  end
  src = file_read (arg_ptr 0) (arg_len 0)
  if src == 0 || (bytes_len src) == 0
    io_write 2 "failed to read source\n"
    exit 3
  end
  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr src) (bytes_len src)) != 1
    io_write 2 "compile error: "
    io_write 2 (ultra_err_ptr u) (ultra_err_len u)
    io_write 2 "\n"
    exit 4
  end
  if argc >= 3
    csrc = ultra_emit_c u
    if (file_write (arg_ptr 2) (arg_len 2) (bytes_ptr csrc) (bytes_len csrc)) < 0
      exit 6
    end
  end
  if argc >= 4
    hh = ultra_hash u
    if (file_write (arg_ptr 3) (arg_len 3) (bytes_ptr hh) (bytes_len hh)) < 0
      exit 7
    end
  end
  if (ultra_build_exe u (arg_ptr 1) (arg_len 1)) != 1
    io_write 2 "build exe failed\n"
    exit 5
  end
  return 0
end
"#;

    let mut compiler_src = String::with_capacity(
        blake3_src.len()
            + arm64_src.len()
            + macho_src.len()
            + elf_src.len()
            + x86_64_src.len()
            + pe_src.len()
            + wasm_src.len()
            + pull_src.len()
            + compiler_ir_src.len()
            + compiler_c99_src.len()
            + compiler_arm64_src.len()
            + compiler_x86_64_src.len()
            + compiler_wasm_src.len()
            + cli_main.len()
            + 64,
    );
    compiler_src.push_str(blake3_src);
    compiler_src.push('\n');
    compiler_src.push_str(arm64_src);
    compiler_src.push('\n');
    compiler_src.push_str(macho_src);
    compiler_src.push('\n');
    compiler_src.push_str(elf_src);
    compiler_src.push('\n');
    compiler_src.push_str(x86_64_src);
    compiler_src.push('\n');
    compiler_src.push_str(pe_src);
    compiler_src.push('\n');
    compiler_src.push_str(wasm_src);
    compiler_src.push('\n');
    compiler_src.push_str(pull_src);
    compiler_src.push('\n');
    compiler_src.push_str(compiler_ir_src);
    compiler_src.push('\n');
    compiler_src.push_str(compiler_c99_src);
    compiler_src.push('\n');
    compiler_src.push_str(compiler_arm64_src);
    compiler_src.push('\n');
    compiler_src.push_str(compiler_x86_64_src);
    compiler_src.push('\n');
    compiler_src.push_str(compiler_wasm_src);
    compiler_src.push('\n');
    compiler_src.push_str(cli_main);

    let tmp = std::env::temp_dir();
    let src_path = tmp.join(format!("ultra_fp_src_{pid}.ultra"));
    let stage1_exe = tmp.join(format!("ultra_fp_stage1_{pid}"));
    let stage2_exe = tmp.join(format!("ultra_fp_stage2_{pid}"));
    let stage3_exe = tmp.join(format!("ultra_fp_stage3_{pid}"));
    let stage2_c = tmp.join(format!("ultra_fp_stage2_emit_{pid}.c"));
    let stage3_c = tmp.join(format!("ultra_fp_stage3_emit_{pid}.c"));
    let stage2_h = tmp.join(format!("ultra_fp_stage2_{pid}.hash"));
    let stage3_h = tmp.join(format!("ultra_fp_stage3_{pid}.hash"));

    std::fs::write(&src_path, &compiler_src).expect("write self-host source");

    // Stage 1: build compiler via host Rust/Cranelift AOT.
    let stage1_src = format!("use compiler\n{cli_main}");
    let m1 = ultra_ir::parse_module(&stage1_src).expect("parse stage1");
    let c1 = ultra_check::check_module(m1).expect("check stage1");
    build_aot_executable(&c1, &[], &stage1_exe).expect("build stage1 AOT");

    // Stage 1 -> Stage 2: Stage 1 compiles `blake3 + arm64 + ultra + main` into native Stage 2!
    let r2 = Command::new(&stage1_exe)
        .args([&src_path, &stage2_exe, &stage2_c, &stage2_h])
        .output()
        .expect("run stage1 -> stage2");
    assert!(
        r2.status.success(),
        "stage1 -> stage2 failed (exit {:?}): {}",
        r2.status.code(),
        String::from_utf8_lossy(&r2.stderr)
    );

    // Stage 2 -> Stage 3: Pure self-compiled Stage 2 compiles the exact same compiler source into Stage 3!
    let r3 = Command::new(&stage2_exe)
        .args([&src_path, &stage3_exe, &stage3_c, &stage3_h])
        .output()
        .expect("run stage2 -> stage3");
    assert!(
        r3.status.success(),
        "stage2 -> stage3 failed (exit {:?}): {}",
        r3.status.code(),
        String::from_utf8_lossy(&r3.stderr)
    );

    // Fixed-point parity: emitted C99 AND canonical BLAKE3 IR hash are bit-for-bit identical!
    let c2_bytes = std::fs::read(&stage2_c).expect("read stage2.c");
    let c3_bytes = std::fs::read(&stage3_c).expect("read stage3.c");
    let h2 = std::fs::read_to_string(&stage2_h).expect("read stage2.hash");
    let h3 = std::fs::read_to_string(&stage3_h).expect("read stage3.hash");
    assert_eq!(h2.len(), 64);
    assert_eq!(h2, h3, "Stage 2 vs Stage 3 canonical BLAKE3 hash mismatch!");
    assert_eq!(
        c2_bytes, c3_bytes,
        "Stage 2 vs Stage 3 emitted C99 fixed-point mismatch!"
    );

    // Bonus proof: Stage 3 (two generations removed from Rust/Cranelift!) compiles std/blake3 and passes official test vectors!
    let b3_prog = tmp.join(format!("ultra_fp_s3_b3_{pid}.ultra"));
    let b3_exe = tmp.join(format!("ultra_fp_s3_b3_{pid}"));
    let b3_src = format!(
        "{blake3_src}\nio main ()\n  h = blake3_hex 0 0\n  io_write 1 (bytes_ptr h) (bytes_len h)\n  return 0\nend\n"
    );
    std::fs::write(&b3_prog, &b3_src).expect("write stage3 blake3 test");
    let r_b3 = Command::new(&stage3_exe)
        .args([&b3_prog, &b3_exe])
        .output()
        .expect("stage3 compile blake3");
    assert!(
        r_b3.status.success(),
        "stage3 compiling std/blake3 failed: {}",
        String::from_utf8_lossy(&r_b3.stderr)
    );
    let b3_out = Command::new(&b3_exe)
        .output()
        .expect("run stage3-built blake3");
    assert!(b3_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&b3_out.stdout),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );

    for p in [
        &src_path,
        &stage1_exe,
        &stage2_exe,
        &stage3_exe,
        &stage2_c,
        &stage3_c,
        &stage2_h,
        &stage3_h,
        &b3_prog,
        &b3_exe,
    ] {
        let _ = std::fs::remove_file(p);
    }
}

#[test]
fn stage3_all_13_std_modules_and_46_inline_tests() {
    let pid = std::process::id();
    let tmp = std::env::temp_dir();

    // Combine all 10 stdlib modules with inline `test` blocks (46 tests total, including `math` and `glob`!).
    let std_sources = [
        include_str!("../../../lib/std/str.ultra"),
        include_str!("../../../lib/std/math.ultra"),
        include_str!("../../../lib/std/glob.ultra"),
        include_str!("../../../lib/std/bytes.ultra"),
        include_str!("../../../lib/std/fmt.ultra"),
        include_str!("../../../lib/std/sort.ultra"),
        include_str!("../../../lib/std/parse.ultra"),
        include_str!("../../../lib/std/utf8.ultra"),
        include_str!("../../../lib/encoding/base64.ultra"),
        include_str!("../../../lib/std/csv.ultra"),
    ];
    let mut combined = String::new();
    for s in std_sources {
        combined.push_str(s);
        combined.push('\n');
    }

    let std_src_path = tmp.join(format!("ultra_std_46_src_{pid}.ultra"));
    let std_test_exe = tmp.join(format!("ultra_std_46_runner_{pid}"));
    let fail_src_path = tmp.join(format!("ultra_std_fail_src_{pid}.ultra"));
    let fail_test_exe = tmp.join(format!("ultra_std_fail_runner_{pid}"));
    let driver_exe = tmp.join(format!("ultra_test_driver_{pid}"));

    std::fs::write(&std_src_path, &combined).expect("write combined stdlib");
    std::fs::write(
        &fail_src_path,
        "test bad_eq\n  assert_eq 2 3\nend\ntest good_all\n  assert (1 < 2)\n  assert_eq 9 9\n  assert_ne 4 5\nend\n",
    )
    .expect("write failing test source");

    let driver_src = r#"
use compiler

io main ()
  argc = arg_count
  if argc < 2
    exit 2
  end
  src = file_read (arg_ptr 0) (arg_len 0)
  if src == 0 || (bytes_len src) == 0
    exit 3
  end
  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr src) (bytes_len src)) != 1
    io_write 2 (ultra_err_ptr u) (ultra_err_len u)
    io_write 2 "\n"
    exit 4
  end
  if (ultra_build_test_exe u (arg_ptr 1) (arg_len 1)) != 1
    exit 5
  end
  return 0
end
"#;

    let module = ultra_ir::parse_module(driver_src).expect("parse test runner driver");
    let checked = ultra_check::check_module(module).expect("check test runner driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build test runner driver");

    // Build & run all 46/46 inline stdlib tests via `std/ultra`'s `ultra_build_test_exe`!
    let build_ok = Command::new(&driver_exe)
        .args([&std_src_path, &std_test_exe])
        .output()
        .expect("compile 46 stdlib tests");
    assert!(
        build_ok.status.success(),
        "failed to compile 46 stdlib tests (exit {:?}): {}",
        build_ok.status.code(),
        String::from_utf8_lossy(&build_ok.stderr)
    );
    let run_ok = Command::new(&std_test_exe)
        .output()
        .expect("run 46 stdlib tests");
    let out_ok = String::from_utf8_lossy(&run_ok.stdout);
    assert!(
        run_ok.status.success(),
        "46 stdlib tests failed:\nstdout:\n{out_ok}\nstderr:\n{}",
        String::from_utf8_lossy(&run_ok.stderr)
    );
    assert!(
        out_ok.contains("49/49 tests passed"),
        "expected 49/49 tests passed, got:\n{out_ok}"
    );
    assert_eq!(
        out_ok.lines().filter(|l| l.starts_with("  PASS ")).count(),
        49
    );

    // Negative test: failing `assert_eq` must exit 1, report FAIL/PASS, and print 1/2 tests passed.
    let build_fail = Command::new(&driver_exe)
        .args([&fail_src_path, &fail_test_exe])
        .output()
        .expect("compile failing test");
    assert!(build_fail.status.success());
    let run_fail = Command::new(&fail_test_exe)
        .output()
        .expect("run failing test");
    assert_eq!(run_fail.status.code(), Some(1));
    let fout = String::from_utf8_lossy(&run_fail.stdout);
    let ferr = String::from_utf8_lossy(&run_fail.stderr);
    assert!(fout.contains("  FAIL bad_eq"), "got stdout:\n{fout}");
    assert!(fout.contains("  PASS good_all"), "got stdout:\n{fout}");
    assert!(fout.contains("1/2 tests passed"), "got stdout:\n{fout}");
    assert!(
        ferr.contains("assert_eq failed") && ferr.contains("got 2 != expected 3"),
        "got stderr:\n{ferr}"
    );

    for p in [
        &std_src_path,
        &std_test_exe,
        &fail_src_path,
        &fail_test_exe,
        &driver_exe,
    ] {
        let _ = std::fs::remove_file(p);
    }
}

#[test]
fn stage2_native_schema_skip_match_and_flagship_builtins() {
    let pid = std::process::id();
    let tmp_f = std::env::temp_dir().join(format!("ultra_s2_builtins_{pid}.txt"));
    let tmp_f_s = tmp_f.to_str().expect("utf8 path");

    let prog_src = format!(
        r#"
state AppState
reg ops 0..1000 0
inv ops_nonneg reg_bound ops >= 0
enum Mode (FAST, SLOW)
table Records (id: i64, val: i64)
rel Links (src: i64, dst: i64)

tx INC_OPS ()
guard ops < 1000
ops += 1

struct Point (x, y)

const ALPHA_LUT = [
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
  1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0,
  0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
  1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
]

io classify (ch) -> i64
  res = 0
  match ch
    'a' => res = 10; INC_OPS
    'b' => res = 20
    _ => res = 99
  end
  res

io main ()
  p = alloc Point
  p.x = io_call classify 'a'
  p.y = classify 'b'
  assert_eq (p.x + p.y) 30
  assert_eq (classify 'z') 99

  # File size / path_stat / dir_list / env_get
  assert_eq (file_write "{tmp_f_s}" "hello world\n") 0
  assert_eq (path_stat "{tmp_f_s}") 12
  assert_eq (file_size "{tmp_f_s}") 12
  assert_eq (path_stat "/") -2
  assert_ne (dir_list "/") 0
  assert_ne (env_get "PATH") 0
  path_remove "{tmp_f_s}"

  # String/bytes/memory/SIMD builtins + clock_ns + fmt_i64 + io_write_err
  assert_eq (mem_cmp_ci "UlTrA" 5 "ultra" 5) 0
  assert_eq (str_len "abcdef") 6
  assert (clock_ns > 0)
  b1 = bytes_new 16
  bytes_push_slice b1 "ab"
  b2 = bytes_new 16
  bytes_push b2 "cd"
  bytes_append b1 b2
  assert (str_eq (bytes_ptr b1) (bytes_len b1) "abcd")

  buf = array u8 32
  dn = fmt_i64 -12345 buf 32
  assert_eq dn 6
  assert (str_eq buf dn "-12345")

  assert_eq (mem_count_u8 "a\nb\nc\n" 6 10) 3
  r = mem_count_runs "  foo  bar baz " 15 ALPHA_LUT 0
  assert_eq (r >> 1) 3
  assert_eq (mem_find_class "123xyz" 6 ALPHA_LUT) 3

  io_write_err "stderr_ok"
  io_write 1 "flagship_ok\n"
  return 0
end
"#
    );

    let self_exe = self_compile_with_std_ultra(&prog_src, "flagship_builtins");
    let run = Command::new(&self_exe)
        .output()
        .expect("run self-compiled flagship builtins binary");
    let _ = std::fs::remove_file(&self_exe);
    let _ = std::fs::remove_file(&tmp_f);
    assert!(
        run.status.success(),
        "flagship builtins test failed (exit {:?}): {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "flagship_ok\n");
    assert_eq!(String::from_utf8_lossy(&run.stderr), "stderr_ok");
}

/// Runs the compiled `std/ultra.ultra` compiler using its TRUE ZERO-`cc`, ZERO-`ld`,
/// ZERO-`codesign` native ARM64 Mach-O backend (`ultra_build_native_arm64`).
/// Returns `(out_exe_path, in_process_compile_ns)`.
fn self_compile_native_arm64(target_src: &str, tag: &str) -> (std::path::PathBuf, u64) {
    let pid = std::process::id();
    let driver_exe = std::env::temp_dir().join(format!("ultra_native_driver_{tag}_{pid}"));
    let src_file = std::env::temp_dir().join(format!("ultra_native_src_{tag}_{pid}.ultra"));
    let out_exe = std::env::temp_dir().join(format!("ultra_native_out_{tag}_{pid}"));

    std::fs::write(&src_file, target_src).expect("write native target source");

    let driver_src = r#"
use compiler

io main ()
  argc = arg_count
  if argc < 2
    io_write 2 "usage: driver <src.ultra> <out_exe>\n"
    exit 2
  end
  src = file_read (arg_ptr 0) (arg_len 0)
  if src == 0 || (bytes_len src) == 0
    io_write 2 "failed to read source file\n"
    exit 3
  end
  t0 = clock_ns
  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr src) (bytes_len src)) != 1
    io_write 2 "ultra_compile error: "
    io_write 2 (ultra_err_ptr u) (ultra_err_len u)
    io_write 2 "\n"
    exit 4
  end
  exe = ultra_emit_native_arm64 u
  t1 = clock_ns
  if (bytes_len exe) <= 0
    io_write 2 "ultra_emit_native_arm64 failed\n"
    exit 5
  end
  if (ultra_build_native_arm64 u (arg_ptr 1) (arg_len 1)) != 1
    io_write 2 "ultra_build_native_arm64 failed\n"
    exit 6
  end
  rep = bytes_new 32
  bytes_push_i64 rep (t1 - t0)
  bytes_push_u8 rep 10
  io_write 1 (bytes_ptr rep) (bytes_len rep)
  return 0
end
"#;

    let module = ultra_ir::parse_module(driver_src).expect("parse native arm64 driver");
    let checked = ultra_check::check_module(module).expect("check native arm64 driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build native arm64 driver AOT");

    let run = Command::new(&driver_exe)
        .arg(&src_file)
        .arg(&out_exe)
        .output()
        .expect("run native arm64 driver");
    let _ = std::fs::remove_file(&driver_exe);
    let _ = std::fs::remove_file(&src_file);
    assert!(
        run.status.success(),
        "ultra_build_native_arm64 failed for `{tag}` (exit {:?}):\nstderr: {}\nstdout: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run.stdout),
    );
    let ns: u64 = String::from_utf8_lossy(&run.stdout)
        .trim()
        .parse()
        .expect("parse compile ns");
    (out_exe, ns)
}

#[test]
fn stage2_zero_cc_native_arm64_multi_fn_structs_bytes_vec_and_syscalls() {
    let prog_src = r#"
state NativeState
reg acc 0..100000 10

const PRIMES = [2, 3, 5, 7, 11, 13]

struct Node
  a: i64
  b: i64
end

fn fib (n:i64) -> i64
  if n <= 1
    return n
  end
  return (fib (n - 1)) + (fib (n - 2))
end

# Forward-call + >8 AAPCS64 stack arguments (10 params!)
io call_forward ()
  return sum10 1 2 3 4 5 6 7 8 9 10
end

io sum10 (x0, x1, x2, x3, x4, x5, x6, x7, x8, x9)
  return x0 + x1 + x2 + x3 + x4 + x5 + x6 + x7 + x8 + x9
end

io classify (v)
  r = 0
  match v
    1 => r = 100
    2 => r = 200
    _ => r = 300
  end
  return r
end

io bump_acc (d)
  acc += d
  return acc
end

io main ()
  # Multi-function recursion, forward call, 10-arg stack call, match, state/reg
  assert_eq (fib 20) 6765
  assert_eq (call_forward) 55
  assert_eq (classify 2) 200
  assert_eq (classify 9) 300
  assert_eq (bump_acc 32) 42

  # Arithmetic, bitwise, shifts, min/max/abs/neg/not, div/mod
  assert_eq ((100 / 7) * 7 + (100 % 7)) 100
  assert_eq (min 9 3) 3
  assert_eq (max -5 7) 7
  assert_eq (abs -99) 99
  assert_eq (((0xF0 & 0x3C) | 0x01) ^ 0x10) 0x21
  assert_eq ((1 << 10) >> 3) 128

  # Loops with break & continue
  s = 0
  for i in 0..20
    if (i & 1) != 0
      continue
    end
    if i > 10
      break
    end
    s += i
  end
  assert_eq s 30

  # Const array & bare pointer
  assert_eq (const_len PRIMES) 6
  assert_eq (const_get PRIMES 4) 11
  assert_eq (const_get PRIMES 99) 0
  assert_eq (ptr_read_i64 PRIMES 40) 13

  # Structs + buf_alloc + ptr_read/write
  nd = alloc Node
  nd.a = 19
  nd.b = 23
  assert_eq (nd.a + nd.b) 42

  raw = buf_alloc 64
  mem_set raw 0x5A 8
  assert_eq (buf_get_u8 raw 5) 0x5A
  buf_set_i32 raw 8 0x12345678
  buf_set_i64 raw 16 0x1122334455667788
  assert_eq (buf_get_u32 raw 8) 0x12345678
  assert_eq (buf_get_i64 raw 16) 0x1122334455667788
  ptr_write_i32 raw 24 -77
  assert_eq (ptr_read_i32 raw 24) -77

  # Vec with auto-growth & sort
  v = vec_new 4
  for k in 0..20
    vec_push v (20 - k)
  end
  assert_eq (vec_len v) 20
  vec_sort v
  assert_eq v[0] 1
  assert_eq v[19] 20

  # Bytes with auto-growth, bytes_push_i64, mem_eq, str_eq, parse_i64
  out = bytes_new 16
  bytes_push out "fib(20)="
  bytes_push_i64 out (fib 20)
  bytes_push out "|neg="
  bytes_push_i64 out -42
  bytes_push out "|arg="
  if arg_count >= 1
    bytes_push out (arg_ptr 0) (arg_len 0)
  end
  bytes_push_u8 out 10
  assert_eq (parse_i64 "  -1337" 7) -1337
  assert (str_eq (bytes_ptr out) (bytes_len out) "fib(20)=6765|neg=-42|arg=zero-cc\n")
  io_write_err "err_ok"
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#;

    let (exe, compile_ns) = self_compile_native_arm64(prog_src, "multi_fn");
    let sz = std::fs::metadata(&exe).expect("stat native exe").len();
    assert!(
        sz < 40_960,
        "native ARM64 binary (with embedded UPUL capsule) should be compact (< 40 KB), got {sz} B"
    );
    assert!(
        compile_ns < 20_000_000,
        "in-process native ARM64 compile took {compile_ns} ns"
    );

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let cs = Command::new("codesign")
            .args(["-v", exe.to_str().unwrap()])
            .output()
            .expect("run codesign -v");
        assert!(
            cs.status.success(),
            "codesign -v failed on zero-cc binary: {}",
            String::from_utf8_lossy(&cs.stderr)
        );

        let run = Command::new(&exe)
            .arg("zero-cc")
            .output()
            .expect("run zero-cc multi_fn binary");
        assert!(
            run.status.success(),
            "zero-cc multi_fn failed (exit {:?}): stderr={}",
            run.status.code(),
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            "fib(20)=6765|neg=-42|arg=zero-cc\n"
        );
        assert_eq!(String::from_utf8_lossy(&run.stderr), "err_ok");
    }

    let _ = std::fs::remove_file(&exe);
}

#[test]
fn stage2_zero_cc_native_arm64_std_blake3_bit_for_bit_parity() {
    let blake3_src = include_str!("../../../lib/crypto/blake3.ultra");
    let ir_ver = ultra_ir::IR_VERSION.to_le_bytes();
    let lens = [0usize, 64, 1024, 1025, 5000];

    let mut full_src = String::with_capacity(blake3_src.len() + 2048);
    full_src.push_str(blake3_src);
    full_src.push_str("\nio main ()\n");
    full_src.push_str("  out = bytes_new 1024\n");
    full_src.push_str("  h0 = blake3_hex 0 0\n");
    full_src.push_str("  bytes_push out (bytes_ptr h0) (bytes_len h0)\n");
    full_src.push_str("  bytes_push_u8 out 10\n");
    full_src.push_str("  abc = bytes_new 8\n");
    full_src.push_str("  bytes_push abc \"abc\"\n");
    full_src.push_str("  h1 = blake3_bytes_hex abc\n");
    full_src.push_str("  bytes_push out (bytes_ptr h1) (bytes_len h1)\n");
    full_src.push_str("  bytes_push_u8 out 10\n");
    full_src.push_str("  buf = bytes_new 5016\n");
    let _ = writeln!(full_src, "  bytes_push_u8 buf {}", ir_ver[0]);
    let _ = writeln!(full_src, "  bytes_push_u8 buf {}", ir_ver[1]);
    full_src.push_str("  bytes_push buf \"mod\"\n");
    full_src.push_str("  bytes_push_u8 buf 0\n");
    full_src.push_str("  for i in 0..5000\n");
    full_src.push_str("    bytes_push_u8 buf (((i * 251) + 17) & 255)\n");
    full_src.push_str("  end\n");
    full_src.push_str("  p = bytes_ptr buf\n");
    for &n in &lens {
        let total = 6 + n;
        let _ = writeln!(full_src, "  hn = blake3_hex p {total}");
        full_src.push_str("  bytes_push out (bytes_ptr hn) (bytes_len hn)\n");
        full_src.push_str("  bytes_push_u8 out 10\n");
    }
    full_src.push_str("  io_write 1 (bytes_ptr out) (bytes_len out)\n");
    full_src.push_str("  return 0\nend\n");

    let (exe, compile_ns) = self_compile_native_arm64(&full_src, "blake3");
    let sz = std::fs::metadata(&exe).expect("stat native blake3 exe").len();
    assert!(
        sz <= 40_000,
        "native ARM64 std/blake3 binary should be <= 40 KB (~16-33 KB), got {sz} B"
    );
    assert!(
        compile_ns < 20_000_000,
        "in-process native ARM64 std/blake3 compile took {compile_ns} ns"
    );

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let cs = Command::new("codesign")
            .args(["-v", exe.to_str().unwrap()])
            .output()
            .expect("run codesign -v on blake3");
        assert!(
            cs.status.success(),
            "codesign -v failed on zero-cc std/blake3 binary: {}",
            String::from_utf8_lossy(&cs.stderr)
        );

        let run = Command::new(&exe)
            .output()
            .expect("run zero-cc std/blake3 binary");
        assert!(
            run.status.success(),
            "zero-cc std/blake3 failed (exit {:?}): {}",
            run.status.code(),
            String::from_utf8_lossy(&run.stderr)
        );

        let got = String::from_utf8(run.stdout).expect("utf8 stdout");
        let lines: Vec<&str> = got.lines().collect();
        assert_eq!(lines.len(), 2 + lens.len(), "unexpected output:\n{got}");
        assert_eq!(
            lines[0],
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            "zero-cc std/blake3 empty vector mismatch"
        );
        assert_eq!(
            lines[1],
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
            "zero-cc std/blake3 'abc' vector mismatch"
        );
        let data: Vec<u8> = (0..5000usize)
            .map(|i| ((i * 251 + 17) & 255) as u8)
            .collect();
        for (&n, &got_hex) in lens.iter().zip(lines[2..].iter()) {
            let exp_hex = ultra_ir::ContentHash::hash_bytes("mod", &data[..n]).full_hex();
            assert_eq!(
                got_hex, exp_hex,
                "zero-cc std/blake3 mismatch at payload length {n}"
            );
        }
    }

    let _ = std::fs::remove_file(&exe);
}

#[test]
fn stage2_zero_cc_native_arm64_ultramap_and_raw_macos_syscalls() {
    let pid = std::process::id();
    let probe_dir = std::env::temp_dir().join(format!("ultra_nat_os_{pid}"));
    let _ = std::fs::remove_dir_all(&probe_dir);
    std::fs::create_dir_all(&probe_dir).expect("create probe dir");
    let dir_s = probe_dir.to_str().expect("utf8 dir");
    let file_s = format!("{dir_s}/hello.txt");

    let prog_src = format!(
        r#"io main ()
  # 1. Pure-ARM64 UltraMap stress: 120 keys (multiple 2x rehashes), string+i64 values, add, del+tombstones, clear
  m = map_new
  k = bytes_new 32
  for i in 0..120
    bytes_clear k
    bytes_push k "key_"
    bytes_push_i64 k i
    map_set_i64 m (bytes_ptr k) (bytes_len k) (i * 7 + 3)
  end
  assert_eq (map_len m) 120
  for i in 0..120
    bytes_clear k
    bytes_push k "key_"
    bytes_push_i64 k i
    assert_eq (map_has m (bytes_ptr k) (bytes_len k)) 1
    assert_eq (map_get_i64 m (bytes_ptr k) (bytes_len k) -1) (i * 7 + 3)
  end
  assert_eq (map_has m "missing" 7) 0
  assert_eq (map_get_i64 m "missing" 7 -99) -99
  assert_eq (map_add_i64 m "key_10" 6 100) 173
  assert_eq (map_add_i64 m "fresh" 5 42) 42
  assert_eq (map_len m) 121
  map_set m "greeting" 8 "ultralang_native" 16
  assert_eq (map_get_len m "greeting" 8) 16
  assert (mem_eq (map_get_ptr m "greeting" 8) "ultralang_native" 16)
  assert_eq (map_get_len m "key_10" 6) -1

  # Delete 40 keys (exercises tombstones + swap-with-last bucket fixup)
  for i in 0..40
    bytes_clear k
    bytes_push k "key_"
    bytes_push_i64 k (i * 2)
    assert_eq (map_del m (bytes_ptr k) (bytes_len k)) 1
  end
  assert_eq (map_del m "key_0" 5) 0
  assert_eq (map_len m) 82
  for i in 0..40
    bytes_clear k
    bytes_push k "key_"
    bytes_push_i64 k (i * 2 + 1)
    assert_eq (map_get_i64 m (bytes_ptr k) (bytes_len k) -1) ((i * 2 + 1) * 7 + 3)
  end
  map_clear m
  assert_eq (map_len m) 0
  assert_eq (map_has m "greeting" 8) 0
  map_set_i64 m "reborn" 6 777
  assert_eq (map_get_i64 m "reborn" 6 0) 777

  # 2. Pure-ARM64 raw macOS svc #0x80 OS syscalls: file_write, path_stat, file_size, file_read, dir_list, path_remove
  assert_eq (file_write 0 (-755) 0 0) 755
  assert_eq (path_stat "{dir_s}" {dir_len}) -2
  assert_eq (path_stat "{file_s}" {file_len}) -1
  assert_eq (file_write "{file_s}" {file_len} "pure_arm64_syscall\n" 19) 0
  assert_eq (path_stat "{file_s}" {file_len}) 19
  assert_eq (file_size "{file_s}" {file_len}) 19
  rd = file_read "{file_s}" {file_len}
  assert (rd != 0)
  assert (str_eq (bytes_ptr rd) (bytes_len rd) "pure_arm64_syscall\n")

  dl = dir_list "{dir_s}" {dir_len}
  assert (dl != 0)
  found_hello = 0
  found_dot = 0
  for_lines lp ll in (bytes_ptr dl) (bytes_len dl)
    if (str_eq lp ll "hello.txt") != 0
      found_hello = 1
    end
    if (str_eq lp ll ".") != 0 || (str_eq lp ll "..") != 0
      found_dot = 1
    end
  end
  assert_eq found_hello 1
  assert_eq found_dot 0

  assert_eq (path_remove "{file_s}" {file_len}) 0
  assert_eq (path_stat "{file_s}" {file_len}) -1
  io_write 1 "map_and_os_ok\n"
  return 0
end
"#,
        dir_s = dir_s,
        dir_len = dir_s.len(),
        file_s = file_s,
        file_len = file_s.len(),
    );

    let (exe, _compile_ns) = self_compile_native_arm64(&prog_src, "map_os");

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let cs = Command::new("codesign")
            .args(["-v", exe.to_str().unwrap()])
            .output()
            .expect("run codesign -v");
        assert!(
            cs.status.success(),
            "codesign -v failed: {}",
            String::from_utf8_lossy(&cs.stderr)
        );

        let run = Command::new(&exe)
            .env("PATH", "")
            .output()
            .expect("run zero-cc map_os binary");
        assert!(
            run.status.success(),
            "zero-cc map_os failed (exit {:?}): stderr={}",
            run.status.code(),
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run.stdout), "map_and_os_ok\n");
    }

    let _ = std::fs::remove_file(&exe);
    let _ = std::fs::remove_dir_all(&probe_dir);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn stage2_to_stage3_holy_grail_native_arm64_executable_fixed_point() {
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let ultrac_dir = repo_root.join("examples/ultrac");
    let std_dir = repo_root.join("lib");
    let pid = std::process::id();
    let tmp = std::env::temp_dir();

    let s1_exe = tmp.join(format!("ultrac_hg_s1_{pid}"));
    let nat_s2 = tmp.join(format!("ultrac_hg_nat_s2_{pid}"));
    let nat_s3 = tmp.join(format!("ultrac_hg_nat_s3_{pid}"));
    let b3_src = tmp.join(format!("ultrac_hg_b3_{pid}.ultra"));
    let b3_exe = tmp.join(format!("ultrac_hg_b3_exe_{pid}"));

    // Stage 1: build `ultrac_s1` from examples/ultrac/{schema,main}.ultra using host ultra-jit AOT.
    let schema_src =
        std::fs::read_to_string(ultrac_dir.join("schema.ultra")).expect("read ultrac schema.ultra");
    let main_src =
        std::fs::read_to_string(ultrac_dir.join("main.ultra")).expect("read ultrac main.ultra");
    let combined = format!("{schema_src}\n{main_src}");
    let module = ultra_ir::parse_module(&combined).expect("parse examples/ultrac");
    assert!(module.externs.is_empty(), "ultrac must have ext:0");
    let checked = ultra_check::check_module(module).expect("check examples/ultrac");
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac_s1");

    // Stage 1 -> Stage 2: `ultrac_s1 build --native examples/ultrac -o ultrac_native_s2`
    let p_s2 = Command::new(&s1_exe)
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s2.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_s1 build --native");
    assert!(
        p_s2.status.success(),
        "ultrac_s1 build --native failed: {}",
        String::from_utf8_lossy(&p_s2.stderr)
    );

    // Stage 2 -> Stage 3: `ultrac_native_s2 build --native examples/ultrac -o ultrac_native_s3`
    // Executed with empty PATH="" proving LITERAL ZERO subprocesses (no cc, ld, codesign, ls, chmod, /bin/sh)!
    let p_s3 = Command::new(&nat_s2)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s3.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_native_s2 build --native");
    assert!(
        p_s3.status.success(),
        "ultrac_native_s2 build --native failed: {}",
        String::from_utf8_lossy(&p_s3.stderr)
    );

    // THE HOLY GRAIL: BIT-FOR-BIT EXECUTABLE FIXED-POINT IDENTITY (`ultrac_native_s2 == ultrac_native_s3`)!
    let bytes_s2 = std::fs::read(&nat_s2).expect("read ultrac_native_s2");
    let bytes_s3 = std::fs::read(&nat_s3).expect("read ultrac_native_s3");
    assert!(
        bytes_s3.len() > 200_000,
        "unexpected native binary size: {}",
        bytes_s3.len()
    );
    assert_eq!(
        bytes_s2, bytes_s3,
        "HOLY GRAIL FAILURE: ultrac_native_s2 ({} B) != ultrac_native_s3 ({} B)",
        bytes_s2.len(),
        bytes_s3.len()
    );

    // Verify Apple Silicon ad-hoc code signature on `ultrac_native_s3`!
    let cs = Command::new("codesign")
        .args(["-v", "--verbose=4", nat_s3.to_str().unwrap()])
        .output()
        .expect("codesign -v ultrac_native_s3");
    assert!(
        cs.status.success(),
        "codesign -v failed on ultrac_native_s3: {}",
        String::from_utf8_lossy(&cs.stderr)
    );
    assert!(
        String::from_utf8_lossy(&cs.stderr).contains("valid on disk"),
        "expected 'valid on disk' from codesign: {}",
        String::from_utf8_lossy(&cs.stderr)
    );

    // Verify ZERO imported libc symbols (`nm -u` empty)!
    let nm = Command::new("nm")
        .args(["-u", nat_s3.to_str().unwrap()])
        .output()
        .expect("nm -u ultrac_native_s3");
    assert!(
        nm.stdout.is_empty(),
        "expected ZERO undefined/libc symbols, got: {}",
        String::from_utf8_lossy(&nm.stdout)
    );

    // Verify `ultrac_native_s3 hash examples/ultrac == ultrac_s1 hash examples/ultrac`!
    let h1 = Command::new(&s1_exe)
        .args([
            "hash",
            ultrac_dir.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_s1 hash");
    let h3 = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "hash",
            ultrac_dir.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_native_s3 hash");
    assert!(h1.status.success() && h3.status.success());
    assert_eq!(h1.stdout, h3.stdout, "ultrac_native_s3 hash != ultrac_s1 hash");

    // Verify `ultrac_native_s3 build --native` compiles `std/blake3.ultra` -> executes -> matches Rust blake3!
    let ir_ver = ultra_ir::IR_VERSION.to_le_bytes();
    let b3_prog = format!(
        r#"use crypto/blake3
io main ()
  out = bytes_new 256
  h0 = blake3_hex 0 0
  bytes_push out (bytes_ptr h0) (bytes_len h0)
  bytes_push_u8 out 10
  abc = bytes_new 8
  bytes_push abc "abc"
  h1 = blake3_bytes_hex abc
  bytes_push out (bytes_ptr h1) (bytes_len h1)
  bytes_push_u8 out 10
  buf = bytes_new 1040
  bytes_push_u8 buf {}
  bytes_push_u8 buf {}
  bytes_push buf "mod"
  bytes_push_u8 buf 0
  for i in 0..1025
    bytes_push_u8 buf (((i * 251) + 17) & 255)
  end
  h2 = blake3_hex (bytes_ptr buf) 1031
  bytes_push out (bytes_ptr h2) (bytes_len h2)
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#,
        ir_ver[0], ir_ver[1]
    );
    std::fs::write(&b3_src, &b3_prog).expect("write blake3 probe");
    let p_b3 = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            b3_src.to_str().unwrap(),
            "-o",
            b3_exe.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_native_s3 build --native blake3");
    assert!(
        p_b3.status.success(),
        "ultrac_native_s3 build --native blake3 failed: {}",
        String::from_utf8_lossy(&p_b3.stderr)
    );
    let b3_run = Command::new(&b3_exe).output().expect("execute native blake3");
    assert!(b3_run.status.success());
    let b3_lines: Vec<String> = String::from_utf8_lossy(&b3_run.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(b3_lines.len(), 3, "unexpected blake3 lines: {b3_lines:?}");
    assert_eq!(
        b3_lines[0],
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    assert_eq!(
        b3_lines[1],
        "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
    );
    let payload: Vec<u8> = (0..1025usize).map(|i| ((i * 251 + 17) & 255) as u8).collect();
    let exp_1025 = ultra_ir::ContentHash::hash_bytes("mod", &payload).full_hex();
    assert_eq!(b3_lines[2], exp_1025, "1025B blake3 vector mismatch");

    // 1. Self-hosted formal verification (`ultrac_native_s3 check`, PATH="") across ALL 36/36 examples/*/!
    let examples_dir = repo_root.join("examples");
    let mut app_dirs: Vec<std::path::PathBuf> = std::fs::read_dir(&examples_dir)
        .expect("read examples/")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("schema.ultra").is_file())
        .collect();
    app_dirs.sort();
    assert_eq!(app_dirs.len(), 36, "expected 36 examples/*/ apps");
    let mut total_states: usize = 0;
    let mut exh_true: usize = 0;
    let mut bounded_apps: Vec<String> = Vec::new();
    for app in &app_dirs {
        let app_name = app.file_name().unwrap().to_str().unwrap().to_string();
        let p_chk = Command::new(&nat_s3)
            .env("PATH", "")
            .args([
                "check",
                app.to_str().unwrap(),
                "--lib-dir",
                std_dir.to_str().unwrap(),
            ])
            .output()
            .expect("ultrac_native_s3 check app");
        let out = String::from_utf8_lossy(&p_chk.stdout);
        assert!(
            p_chk.status.success()
                && (out.contains("exhaustive:true") || out.contains("exhaustive:false")),
            "ultrac_native_s3 check failed on {}: stdout={:?} stderr={:?}",
            app.display(),
            out,
            String::from_utf8_lossy(&p_chk.stderr)
        );
        if out.contains("exhaustive:true") {
            exh_true += 1;
        } else {
            bounded_apps.push(app_name);
        }
        let st_tok = out
            .split_whitespace()
            .find_map(|w| w.strip_prefix("states:"))
            .expect("missing states:<N>");
        let st_n: usize = st_tok.parse().expect("valid state count");
        total_states += st_n;
    }
    assert_eq!(
        total_states, 28_545,
        "expected exact 28,545 reachable states across 36/36 examples/*/"
    );
    assert_eq!(exh_true, 31, "expected 31 exhaustive:true apps");
    assert_eq!(
        bounded_apps,
        vec![
            "chat_server",
            "http_server",
            "rate_limiter",
            "redis",
            "task_queue"
        ],
        "expected exact 5 honestly bounded apps"
    );

    // Deliberately buggy schema.ultra MUST exit 1 with exact violated invariant + shortest trace!
    let buggy_schema = tmp.join(format!("ultra_buggy_schema_{pid}.ultra"));
    std::fs::write(
        &buggy_schema,
        "state Buggy\nreg x 0..10 0\ninv x_lt_3 expr x < 3\ntx INC ()\nguard x < 10\nx = x + 1\n",
    )
    .expect("write buggy schema");
    let p_bug = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["check", buggy_schema.to_str().unwrap()])
        .output()
        .expect("ultrac_native_s3 check buggy");
    assert_eq!(p_bug.status.code(), Some(1), "buggy schema must exit 1");
    let bug_err = String::from_utf8_lossy(&p_bug.stderr);
    assert!(
        bug_err.contains("x_lt_3") && bug_err.contains("init -> INC -> INC -> INC"),
        "unexpected buggy schema diagnostic: {bug_err}"
    );

    // 2. Zero-`cc` native ARM64 `ultrac_native_s3 test --native std` (PATH="") + failing assert_eq!
    let p_ntest = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "test",
            "--native",
            std_dir.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_native_s3 test --native std");
    let nt_out = String::from_utf8_lossy(&p_ntest.stdout);
    assert!(
        p_ntest.status.success(),
        "ultrac_native_s3 test --native std failed: stdout={nt_out} stderr={}",
        String::from_utf8_lossy(&p_ntest.stderr)
    );
    let pass_cnt = nt_out.lines().filter(|l| l.starts_with("  PASS ")).count();
    let fail_cnt = nt_out.lines().filter(|l| l.starts_with("  FAIL ")).count();
    assert_eq!(fail_cnt, 0);
    assert!(
        pass_cnt >= 60 && nt_out.contains(&format!("{pass_cnt}/{pass_cnt} tests passed")),
        "expected >=60/60 native std tests passed, got: {nt_out}"
    );

    let fail_test_src = tmp.join(format!("ultra_native_fail_test_{pid}.ultra"));
    std::fs::write(
        &fail_test_src,
        "test should_fail\n  assert_eq 2 3\nend\ntest should_pass\n  assert_eq 7 7\nend\n",
    )
    .expect("write failing test");
    let p_nfail = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["test", "--native", fail_test_src.to_str().unwrap()])
        .output()
        .expect("ultrac_native_s3 test --native fail");
    assert_eq!(p_nfail.status.code(), Some(1));
    let nf_out = String::from_utf8_lossy(&p_nfail.stdout);
    let nf_err = String::from_utf8_lossy(&p_nfail.stderr);
    assert!(
        nf_out.contains("  FAIL should_fail")
            && nf_out.contains("  PASS should_pass")
            && nf_out.contains("1/2 tests passed"),
        "unexpected failing native test stdout: {nf_out}"
    );
    assert!(
        nf_err.contains("assert_eq failed at line 2: got 2 != expected 3"),
        "unexpected failing native test stderr: {nf_err}"
    );

    // 3. Zero-`cc` native ARM64 build of drop-in #1 `examples/ultrawc` + parity vs `/usr/bin/wc`!
    let wc_dir = examples_dir.join("ultrawc");
    let wc_exe = tmp.join(format!("ultrawc_native_e2e_{pid}"));
    let p_wc_build = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            wc_dir.to_str().unwrap(),
            "-o",
            wc_exe.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_native_s3 build --native examples/ultrawc");
    assert!(
        p_wc_build.status.success(),
        "native ultrawc build failed: {}",
        String::from_utf8_lossy(&p_wc_build.stderr)
    );
    let wc_cs = Command::new("codesign")
        .args(["-v", "--verbose=4", wc_exe.to_str().unwrap()])
        .output()
        .expect("codesign -v ultrawc");
    assert!(
        wc_cs.status.success() && String::from_utf8_lossy(&wc_cs.stderr).contains("valid on disk")
    );
    let wc_nm = Command::new("nm")
        .args(["-u", wc_exe.to_str().unwrap()])
        .output()
        .expect("nm -u ultrawc");
    assert!(
        wc_nm.stdout.is_empty(),
        "expected 0 libc symbols in ultrawc_native"
    );
    let wc_sample = tmp.join(format!("ultrawc_sample_{pid}.txt"));
    std::fs::write(&wc_sample, "héllo wörld\n日本語\nalpha beta gamma\n").expect("write wc sample");
    for (loc, flags) in [
        ("en_US.UTF-8", &["-lwmL"][..]),
        ("C", &["-lwcL"][..]),
    ] {
        let ref_wc = Command::new("/usr/bin/wc")
            .env("LC_ALL", loc)
            .args(flags)
            .arg(&wc_sample)
            .output()
            .expect("run /usr/bin/wc");
        let got_wc = Command::new(&wc_exe)
            .env("LC_ALL", loc)
            .args(flags)
            .arg(&wc_sample)
            .output()
            .expect("run ultrawc_native");
        assert_eq!(got_wc.status.code(), ref_wc.status.code());
        assert_eq!(got_wc.stdout, ref_wc.stdout, "ultrawc mismatch for {loc} {flags:?}");
        assert_eq!(got_wc.stderr, ref_wc.stderr);
    }

    // 4. Zero-`cc` Linux AArch64 ELF64 cross-compilation fixed-point (S2 == S3 BIT-FOR-BIT with PATH=""!)
    let lin_b3_s2 = tmp.join(format!("blake3_linux_s2_{pid}"));
    let lin_b3_s3 = tmp.join(format!("blake3_linux_s3_{pid}"));
    let lin_uc_s2 = tmp.join(format!("ultrac_linux_s2_{pid}"));
    let lin_uc_s3 = tmp.join(format!("ultrac_linux_s3_{pid}"));
    for (compiler, src_arg, dst_arg) in [
        (&nat_s2, b3_src.to_str().unwrap(), lin_b3_s2.to_str().unwrap()),
        (&nat_s3, b3_src.to_str().unwrap(), lin_b3_s3.to_str().unwrap()),
        (&nat_s2, ultrac_dir.to_str().unwrap(), lin_uc_s2.to_str().unwrap()),
        (&nat_s3, ultrac_dir.to_str().unwrap(), lin_uc_s3.to_str().unwrap()),
    ] {
        let p_lin = Command::new(compiler)
            .env("PATH", "")
            .args([
                "build",
                "--native",
                "--os",
                "linux",
                src_arg,
                "-o",
                dst_arg,
                "--lib-dir",
                std_dir.to_str().unwrap(),
            ])
            .output()
            .expect("linux cross-compile");
        assert!(
            p_lin.status.success(),
            "linux --os linux build failed: {}",
            String::from_utf8_lossy(&p_lin.stderr)
        );
    }
    let lb2 = std::fs::read(&lin_b3_s2).expect("read lin_b3_s2");
    let lb3 = std::fs::read(&lin_b3_s3).expect("read lin_b3_s3");
    assert_eq!(lb2, lb3, "Linux ELF64 std/blake3 S2 != S3!");
    assert_eq!(&lb3[0..4], b"\x7fELF");
    let lu2 = std::fs::read(&lin_uc_s2).expect("read lin_uc_s2");
    let lu3 = std::fs::read(&lin_uc_s3).expect("read lin_uc_s3");
    assert_eq!(lu2, lu3, "Linux ELF64 ultrac S2 != S3!");
    assert_eq!(&lu3[0..4], b"\x7fELF");
    // Validate with `file` utility AND pure-UltraLang `elf_validate_arm64`!
    let p_file = Command::new("file")
        .arg(&lin_uc_s3)
        .output()
        .expect("file ultrac_linux");
    let file_out = String::from_utf8_lossy(&p_file.stdout);
    assert!(
        file_out.contains("ELF 64-bit LSB executable")
            && file_out.contains("ARM aarch64")
            && file_out.contains("statically linked"),
        "unexpected `file` output for Linux ELF64 ultrac: {file_out}"
    );
    let elf_val_src = tmp.join(format!("elf_val_probe_{pid}.ultra"));
    std::fs::write(
        &elf_val_src,
        format!(
            "use binfmt/elf\nio main ()\n  b1 = file_read \"{}\"\n  b2 = file_read \"{}\"\n  assert_eq (elf_validate_arm64 (bytes_ptr b1) (bytes_len b1)) 1\n  assert_eq (elf_validate_arm64 (bytes_ptr b2) (bytes_len b2)) 1\n  return 0\nend\n",
            lin_b3_s3.display(),
            lin_uc_s3.display(),
        ),
    )
    .expect("write elf validator probe");
    let p_ev = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "run",
            "--native",
            elf_val_src.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run elf_validate_arm64 probe");
    assert!(
        p_ev.status.success(),
        "elf_validate_arm64 probe failed: {}",
        String::from_utf8_lossy(&p_ev.stderr)
    );

    // 5. Zero-`cc` native ARM64 drop-ins #2, #3, #4: `ultrashasum`, `ultradiff`, `ultrasort`!
    let sha_exe = tmp.join(format!("ultrashasum_native_e2e_{pid}"));
    let diff_exe = tmp.join(format!("ultradiff_native_e2e_{pid}"));
    let sort_exe = tmp.join(format!("ultrasort_native_e2e_{pid}"));
    for (app, dst) in [
        ("ultrashasum", &sha_exe),
        ("ultradiff", &diff_exe),
        ("ultrasort", &sort_exe),
    ] {
        let p_b = Command::new(&nat_s3)
            .env("PATH", "")
            .args([
                "build",
                "--native",
                examples_dir.join(app).to_str().unwrap(),
                "-o",
                dst.to_str().unwrap(),
                "--lib-dir",
                std_dir.to_str().unwrap(),
            ])
            .output()
            .expect("build native drop-in");
        assert!(
            p_b.status.success(),
            "native {app} build failed: {}",
            String::from_utf8_lossy(&p_b.stderr)
        );
        let cs = Command::new("codesign")
            .args(["-v", "--verbose=4", dst.to_str().unwrap()])
            .output()
            .expect("codesign drop-in");
        assert!(cs.status.success() && String::from_utf8_lossy(&cs.stderr).contains("valid on disk"));
        let nm = Command::new("nm")
            .args(["-u", dst.to_str().unwrap()])
            .output()
            .expect("nm -u drop-in");
        assert!(nm.stdout.is_empty(), "expected 0 libc symbols in {app}_native");
    }
    // Live differential parity vs macOS `/usr/bin/shasum`, `/usr/bin/diff`, `LC_ALL=C /usr/bin/sort`
    let ref_sha = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(&wc_sample)
        .output()
        .expect("/usr/bin/shasum");
    let got_sha = Command::new(&sha_exe)
        .args(["-a", "256"])
        .arg(&wc_sample)
        .output()
        .expect("ultrashasum_native");
    assert_eq!(got_sha.status.code(), ref_sha.status.code());
    assert_eq!(got_sha.stdout, ref_sha.stdout);

    let diff_b = tmp.join(format!("ultradiff_b_{pid}.txt"));
    std::fs::write(&diff_b, "héllo wörld\nchanged line\nalpha beta gamma\n").expect("write diff_b");
    let ref_diff = Command::new("/usr/bin/diff")
        .args(["-u", "-LA", "-LB"])
        .arg(&wc_sample)
        .arg(&diff_b)
        .output()
        .expect("/usr/bin/diff");
    let got_diff = Command::new(&diff_exe)
        .args(["-u", "-LA", "-LB"])
        .arg(&wc_sample)
        .arg(&diff_b)
        .output()
        .expect("ultradiff_native");
    assert_eq!(got_diff.status.code(), Some(1));
    assert_eq!(got_diff.status.code(), ref_diff.status.code());
    assert_eq!(got_diff.stdout, ref_diff.stdout);

    let ref_sort = Command::new("/usr/bin/sort")
        .env("LC_ALL", "C")
        .args(["-r"])
        .arg(&wc_sample)
        .output()
        .expect("/usr/bin/sort");
    let got_sort = Command::new(&sort_exe)
        .env("LC_ALL", "C")
        .args(["-r"])
        .arg(&wc_sample)
        .output()
        .expect("ultrasort_native");
    assert_eq!(got_sort.status.code(), ref_sort.status.code());
    assert_eq!(got_sort.stdout, ref_sort.stdout);

    // 6. Closed-loop self-reproducing binary quine (`ultrac_native_s3 pull` -> rebuild -> exact byte-for-byte identity!)
    let pulled_src = tmp.join(format!("pulled_ultrac_e2e_{pid}.ultra"));
    let rebuilt_exe = tmp.join(format!("rebuilt_from_pull_e2e_{pid}"));
    let pulled_lin = tmp.join(format!("pulled_linux_e2e_{pid}.ultra"));
    let tampered_exe = tmp.join(format!("tampered_ultrac_e2e_{pid}"));
    let p_pull = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "pull",
            nat_s3.to_str().unwrap(),
            "-o",
            pulled_src.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_native_s3 pull self");
    assert!(
        p_pull.status.success(),
        "ultrac_native_s3 pull self failed: {}",
        String::from_utf8_lossy(&p_pull.stderr)
    );
    let p_reb = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            pulled_src.to_str().unwrap(),
            "-o",
            rebuilt_exe.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_native_s3 rebuild from pull");
    assert!(
        p_reb.status.success(),
        "ultrac_native_s3 rebuild from pull failed: {}",
        String::from_utf8_lossy(&p_reb.stderr)
    );
    let nat_s3_bytes = std::fs::read(&nat_s3).expect("read ultrac_native_s3");
    let rebuilt_bytes = std::fs::read(&rebuilt_exe).expect("read rebuilt_from_pull");
    assert_eq!(
        rebuilt_bytes, nat_s3_bytes,
        "closed-loop quine failed: rebuilt_from_pull != ultrac_native_s3!"
    );

    // Linux ELF64 binary `pull` recovers exact identical source bytes!
    let p_pull_lin = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "pull",
            lin_uc_s3.to_str().unwrap(),
            "-o",
            pulled_lin.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac_native_s3 pull linux");
    assert!(p_pull_lin.status.success());
    assert_eq!(
        std::fs::read(&pulled_lin).expect("read pulled_lin"),
        std::fs::read(&pulled_src).expect("read pulled_src"),
        "Linux ELF64 pulled source diverged from macOS Mach-O pulled source"
    );

    // 1-bit tamper in embedded UPUL capsule MUST be rejected with exit 1!
    let mut tamp = nat_s3_bytes.clone();
    let upul_pos = tamp
        .windows(4)
        .position(|w| w == b"UPUL")
        .expect("UPUL magic in ultrac_native_s3");
    tamp[upul_pos + 60] ^= 1;
    std::fs::write(&tampered_exe, &tamp).expect("write tampered");
    let p_tamp = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["pull", tampered_exe.to_str().unwrap()])
        .output()
        .expect("pull tampered");
    assert_eq!(
        p_tamp.status.code(),
        Some(1),
        "1-bit tampered binary must exit 1"
    );

    // 7. Zero-`cc` / zero-`libc` native ARM64 drop-ins #5..#10: `ultragzip`, `ultrased`, `ultragrep`, `ultraawk`, `ultrafind`, `ultratar`!
    let gzip_exe = tmp.join(format!("ultragzip_native_e2e_{pid}"));
    let sed_exe = tmp.join(format!("ultrased_native_e2e_{pid}"));
    let grep_exe = tmp.join(format!("ultragrep_native_e2e_{pid}"));
    let awk_exe = tmp.join(format!("ultraawk_native_e2e_{pid}"));
    let find_exe = tmp.join(format!("ultrafind_native_e2e_{pid}"));
    let tar_exe = tmp.join(format!("ultratar_native_e2e_{pid}"));
    for (app, dst) in [
        ("ultragzip", &gzip_exe),
        ("ultrased", &sed_exe),
        ("ultragrep", &grep_exe),
        ("ultraawk", &awk_exe),
        ("ultrafind", &find_exe),
        ("ultratar", &tar_exe),
    ] {
        let p_b = Command::new(&nat_s3)
            .env("PATH", "")
            .args([
                "build",
                "--native",
                examples_dir.join(app).to_str().unwrap(),
                "-o",
                dst.to_str().unwrap(),
                "--lib-dir",
                std_dir.to_str().unwrap(),
            ])
            .output()
            .expect("build native drop-in");
        assert!(
            p_b.status.success(),
            "native {app} build failed: {}",
            String::from_utf8_lossy(&p_b.stderr)
        );
        let cs = Command::new("codesign")
            .args(["-v", "--verbose=4", dst.to_str().unwrap()])
            .output()
            .expect("codesign drop-in");
        assert!(cs.status.success() && String::from_utf8_lossy(&cs.stderr).contains("valid on disk"));
        let nm = Command::new("nm")
            .args(["-u", dst.to_str().unwrap()])
            .output()
            .expect("nm -u drop-in");
        assert!(nm.stdout.is_empty(), "expected 0 libc symbols in {app}_native");
    }

    // Differential smoke checks for ultragzip, ultrased, ultragrep, ultraawk!
    let gz_in = tmp.join(format!("ultragzip_e2e_{pid}.gz"));
    let p_gzc = Command::new(&gzip_exe)
        .args(["-c", wc_sample.to_str().unwrap()])
        .output()
        .expect("ultragzip -c");
    assert!(p_gzc.status.success());
    std::fs::write(&gz_in, &p_gzc.stdout).expect("write gz");
    let p_sys_gunz = Command::new("/usr/bin/gzip")
        .args(["-dc", gz_in.to_str().unwrap()])
        .output()
        .expect("/usr/bin/gzip -dc");
    assert!(p_sys_gunz.status.success());
    assert_eq!(p_sys_gunz.stdout, std::fs::read(&wc_sample).unwrap());

    let ref_sed = Command::new("/usr/bin/sed")
        .args(["-E", "s/[a-z]+/WORD/g"])
        .arg(&wc_sample)
        .output()
        .expect("/usr/bin/sed");
    let got_sed = Command::new(&sed_exe)
        .args(["-E", "s/[a-z]+/WORD/g"])
        .arg(&wc_sample)
        .output()
        .expect("ultrased_native");
    assert_eq!(got_sed.status.code(), ref_sed.status.code());
    assert_eq!(got_sed.stdout, ref_sed.stdout);

    let ref_grep = Command::new("/usr/bin/grep")
        .args(["-En", "alpha|line"])
        .arg(&wc_sample)
        .output()
        .expect("/usr/bin/grep");
    let got_grep = Command::new(&grep_exe)
        .args(["-En", "alpha|line"])
        .arg(&wc_sample)
        .output()
        .expect("ultragrep_native");
    assert_eq!(got_grep.status.code(), ref_grep.status.code());
    assert_eq!(got_grep.stdout, ref_grep.stdout);

    let ref_awk = Command::new("/usr/bin/awk")
        .args(["/alpha/ { print NR, $1, NF }"])
        .arg(&wc_sample)
        .output()
        .expect("/usr/bin/awk");
    let got_awk = Command::new(&awk_exe)
        .args(["/alpha/ { print NR, $1, NF }"])
        .arg(&wc_sample)
        .output()
        .expect("ultraawk_native");
    assert_eq!(got_awk.status.code(), ref_awk.status.code());
    assert_eq!(got_awk.stdout, ref_awk.stdout);

    for p in [
        &s1_exe,
        &nat_s2,
        &nat_s3,
        &b3_src,
        &b3_exe,
        &buggy_schema,
        &fail_test_src,
        &wc_exe,
        &wc_sample,
        &lin_b3_s2,
        &lin_b3_s3,
        &lin_uc_s2,
        &lin_uc_s3,
        &elf_val_src,
        &sha_exe,
        &diff_exe,
        &sort_exe,
        &diff_b,
        &pulled_src,
        &rebuilt_exe,
        &pulled_lin,
        &tampered_exe,
        &gzip_exe,
        &sed_exe,
        &grep_exe,
        &awk_exe,
        &find_exe,
        &tar_exe,
        &gz_in,
    ] {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn std_ultra_native_arm64_optimizer_and_linux_elf_in_process() {
    use std::process::Command;

    let harness = r#"
use compiler

io main ()
  u:UltraEnv = ultra_new
  src = bytes_new 1024
  bytes_push src "fn opt_mix (x:i64) -> i64\n"
  bytes_push src "  c = (20 + 22) * 2 - 42\n"
  bytes_push src "  y = ((x + 7) - 3) * 8\n"
  bytes_push src "  z = (y >> 2) << 1\n"
  bytes_push src "  acc = 0\n"
  bytes_push src "  for i in 0..10\n"
  bytes_push src "    if i >= 3 && i != 5\n"
  bytes_push src "      acc += i + 1\n"
  bytes_push src "    end\n"
  bytes_push src "  end\n"
  bytes_push src "  if x < -5\n"
  bytes_push src "    return -1\n"
  bytes_push src "  end\n"
  bytes_push src "  return c + z + acc\n"
  bytes_push src "end\n"
  bytes_push src "io main ()\n"
  bytes_push src "  print_i64 (opt_mix 10)\n"
  bytes_push src "  print_i64 (opt_mix (-10))\n"
  bytes_push src "  return 0\n"
  bytes_push src "end\n"
  assert_eq (ultra_compile u (bytes_ptr src) (bytes_len src)) 1

  # 1. macOS Mach-O build + verify compact optimized emission
  mac_exe = ultra_emit_native_arm64_os u 0
  assert (bytes_len mac_exe > 4096)
  assert (bytes_len mac_exe < 20000)
  out_p = arg_ptr 0
  out_l = arg_len 0
  assert_eq (ultra_build_native_arm64_os u 0 out_p out_l) 1

  # 2. Linux AArch64 ELF64 cross-compile + pure-UltraLang structural verification + determinism
  lin1 = ultra_emit_native_arm64_os u 1
  lin2 = ultra_emit_native_arm64_os u 1
  assert_eq (bytes_len lin1) (bytes_len lin2)
  assert (mem_eq (bytes_ptr lin1) (bytes_ptr lin2) (bytes_len lin1))
  assert_eq (elf_validate_arm64 (bytes_ptr lin1) (bytes_len lin1)) 1
  return 0
end
"#;
    let pid = std::process::id();
    let tmp = std::env::temp_dir();
    let mac_out = tmp.join(format!("ultra_opt_mac_{pid}"));
    let driver_exe = tmp.join(format!("ultra_opt_driver_{pid}"));
    let _ = std::fs::remove_file(&mac_out);
    let _ = std::fs::remove_file(&driver_exe);
    let module = ultra_ir::parse_module(harness).expect("parse optimizer & elf driver");
    let checked = ultra_check::check_module(module).expect("check optimizer & elf driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build optimizer & elf driver AOT");
    let p_drv = Command::new(&driver_exe)
        .arg(&mac_out)
        .output()
        .expect("run optimizer & elf driver");
    assert!(
        p_drv.status.success(),
        "optimizer & elf driver failed: {}",
        String::from_utf8_lossy(&p_drv.stderr)
    );
    let p_run = Command::new(&mac_out).output().expect("run opt_mix native exe");
    assert!(p_run.status.success());
    // opt_mix(10): c=42, y=(10+4)*8=112, z=(112>>2)<<1=56, acc=sum(4,5,7,8,9,10)=43 -> 42+56+43 = 141
    // opt_mix(-10): -1
    assert_eq!(String::from_utf8_lossy(&p_run.stdout), "141\n-1\n");
    let _ = std::fs::remove_file(&driver_exe);
    let _ = std::fs::remove_file(&mac_out);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn std_ultra_native_x86_64_cross_compile_e2e() {
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    fn find_llvm_mc() -> Option<PathBuf> {
        if let Ok(out) = Command::new("which").arg("llvm-mc").output()
            && out.status.success()
        {
            let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
            if p.is_file() {
                return Some(p);
            }
        }
        for candidate in [
            "/opt/homebrew/opt/llvm/bin/llvm-mc",
            "/usr/local/opt/llvm/bin/llvm-mc",
        ] {
            let p = PathBuf::from(candidate);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Ok(entries) = std::fs::read_dir("/opt/homebrew/Cellar/llvm") {
            let mut dirs: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
            dirs.sort();
            dirs.reverse();
            for d in dirs {
                let p = d.join("bin/llvm-mc");
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let ultrac_dir = repo_root.join("examples").join("ultrac");
    let std_dir = repo_root.join("lib");
    let pid = std::process::id();
    let tmp = std::env::temp_dir();

    let s1_exe = tmp.join(format!("ultrac_x64_e2e_s1_{pid}"));
    let nat_s2 = tmp.join(format!("ultrac_x64_e2e_s2_{pid}"));
    let nat_s3 = tmp.join(format!("ultrac_x64_e2e_s3_{pid}"));
    let fib_src = tmp.join(format!("ultrac_x64_e2e_fib_{pid}.ultra"));
    let fib_s2 = tmp.join(format!("ultrac_x64_e2e_fib_s2_{pid}"));
    let fib_s3 = tmp.join(format!("ultrac_x64_e2e_fib_s3_{pid}"));
    let b3_src = tmp.join(format!("ultrac_x64_e2e_b3_{pid}.ultra"));
    let b3_s2 = tmp.join(format!("ultrac_x64_e2e_b3_s2_{pid}"));
    let b3_s3 = tmp.join(format!("ultrac_x64_e2e_b3_s3_{pid}"));
    let b3_arm = tmp.join(format!("ultrac_x64_e2e_b3_arm_{pid}"));
    let wc_s2 = tmp.join(format!("ultrac_x64_e2e_wc_s2_{pid}"));
    let wc_s3 = tmp.join(format!("ultrac_x64_e2e_wc_s3_{pid}"));
    let uc_s2 = tmp.join(format!("ultrac_x64_e2e_uc_s2_{pid}"));
    let uc_s3 = tmp.join(format!("ultrac_x64_e2e_uc_s3_{pid}"));
    let val_src = tmp.join(format!("ultrac_x64_e2e_val_{pid}.ultra"));
    let pulled_x64 = tmp.join(format!("ultrac_x64_e2e_pulled_x64_{pid}.ultra"));
    let pulled_arm = tmp.join(format!("ultrac_x64_e2e_pulled_arm_{pid}.ultra"));
    let pulled_uc_x64 = tmp.join(format!("ultrac_x64_e2e_pulled_uc_x64_{pid}.ultra"));
    let pulled_uc_arm = tmp.join(format!("ultrac_x64_e2e_pulled_uc_arm_{pid}.ultra"));
    let tampered = tmp.join(format!("ultrac_x64_e2e_tampered_{pid}"));
    let ultrawc_dir = ultrac_dir.parent().unwrap().join("ultrawc");

    // Stage 1 -> Stage 2 -> Stage 3 native ARM64 self-hosted compiler (PATH="")
    let schema_src =
        std::fs::read_to_string(ultrac_dir.join("schema.ultra")).expect("read schema.ultra");
    let main_src =
        std::fs::read_to_string(ultrac_dir.join("main.ultra")).expect("read main.ultra");
    let combined = format!("{schema_src}\n{main_src}");
    let module = ultra_ir::parse_module(&combined).expect("parse examples/ultrac");
    let checked = ultra_check::check_module(module).expect("check examples/ultrac");
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac_s1");

    let p_s2 = Command::new(&s1_exe)
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s2.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("build nat_s2");
    assert!(
        p_s2.status.success(),
        "nat_s2 build failed: {}",
        String::from_utf8_lossy(&p_s2.stderr)
    );

    let p_s3 = Command::new(&nat_s2)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s3.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("build nat_s3");
    assert!(
        p_s3.status.success(),
        "nat_s3 build failed: {}",
        String::from_utf8_lossy(&p_s3.stderr)
    );

    // 1. Multi-function recursive `fib(20)` + `bytes_push_i64` + `io_write`
    std::fs::write(
        &fib_src,
        r#"fn fib (n:i64) -> i64
  if n <= 1
    return n
  end
  return (fib (n - 1)) + (fib (n - 2))
end
io main ()
  out = bytes_new 64
  bytes_push out "fib(20)="
  bytes_push_i64 out (fib 20)
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#,
    )
    .expect("write fib20 source");

    // 2. Full multi-chunk `std/blake3.ultra` (exercises 7-8 arg stack calls, const arrays, loops, bytes/ptr ops)
    std::fs::write(
        &b3_src,
        r#"use crypto/blake3
io main ()
  out = bytes_new 256
  h0 = blake3_hex 0 0
  bytes_push out (bytes_ptr h0) (bytes_len h0)
  bytes_push_u8 out 10
  abc = bytes_new 8
  bytes_push abc "abc"
  h1 = blake3_bytes_hex abc
  bytes_push out (bytes_ptr h1) (bytes_len h1)
  bytes_push_u8 out 10
  buf = bytes_new 1025
  for i in 0..1025
    bytes_push_u8 buf (((i * 251) + 17) & 255)
  end
  h2 = blake3_hex (bytes_ptr buf) 1025
  bytes_push out (bytes_ptr h2) (bytes_len h2)
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#,
    )
    .expect("write blake3 source");

    // Cross-compile fib(20), std/blake3, examples/ultrawc, AND examples/ultrac ITSELF using BOTH `nat_s2` AND `nat_s3` with `PATH=""`!
    for (src, o2, o3) in [
        (&fib_src, &fib_s2, &fib_s3),
        (&b3_src, &b3_s2, &b3_s3),
        (&ultrawc_dir, &wc_s2, &wc_s3),
        (&ultrac_dir, &uc_s2, &uc_s3),
    ] {
        for (compiler, out_p) in [(&nat_s2, o2), (&nat_s3, o3)] {
            let p = Command::new(compiler)
                .env("PATH", "")
                .args([
                    "build",
                    "--native",
                    "--arch",
                    "x86_64",
                    "--os",
                    "linux",
                    src.to_str().unwrap(),
                    "-o",
                    out_p.to_str().unwrap(),
                    "--lib-dir",
                    std_dir.to_str().unwrap(),
                ])
                .output()
                .expect("run x86_64 cross-compile");
            assert!(
                p.status.success(),
                "x86_64 cross-compile failed: {}",
                String::from_utf8_lossy(&p.stderr)
            );
        }
    }

    // Verify S2 == S3 BIT-FOR-BIT determinism on ALL FOUR Linux x86-64 ELF64 executables!
    let fib_b2 = std::fs::read(&fib_s2).expect("read fib_s2");
    let fib_b3 = std::fs::read(&fib_s3).expect("read fib_s3");
    let b3_b2 = std::fs::read(&b3_s2).expect("read b3_s2");
    let b3_b3 = std::fs::read(&b3_s3).expect("read b3_s3");
    let wc_b2 = std::fs::read(&wc_s2).expect("read wc_s2");
    let wc_b3 = std::fs::read(&wc_s3).expect("read wc_s3");
    let uc_b2 = std::fs::read(&uc_s2).expect("read uc_s2");
    let uc_b3 = std::fs::read(&uc_s3).expect("read uc_s3");
    assert_eq!(fib_b2, fib_b3, "x86-64 fib(20) S2 != S3");
    assert_eq!(b3_b2, b3_b3, "x86-64 std/blake3 S2 != S3");
    assert_eq!(wc_b2, wc_b3, "x86-64 examples/ultrawc S2 != S3");
    assert_eq!(uc_b2, uc_b3, "x86-64 examples/ultrac S2 != S3");

    // Verify `file` confirms static Linux x86-64 ELF64!
    for bin_p in [&fib_s3, &b3_s3, &wc_s3, &uc_s3] {
        let pf = Command::new("file")
            .arg(bin_p)
            .output()
            .expect("run file");
        assert!(pf.status.success());
        let desc = String::from_utf8_lossy(&pf.stdout);
        assert!(
            desc.contains("ELF 64-bit LSB executable")
                && desc.contains("x86-64")
                && desc.contains("statically linked"),
            "unexpected file output: {desc}"
        );
    }

    // Verify `elf_validate_x86_64 == 1` using pure-UltraLang `std/x86_64`!
    std::fs::write(
        &val_src,
        format!(
            "use binfmt/x86_64\nio main ()\n  a = file_read \"{}\"\n  b = file_read \"{}\"\n  c = file_read \"{}\"\n  d = file_read \"{}\"\n  assert_eq (elf_validate_x86_64 (bytes_ptr a) (bytes_len a)) 1\n  assert_eq (elf_validate_x86_64 (bytes_ptr b) (bytes_len b)) 1\n  assert_eq (elf_validate_x86_64 (bytes_ptr c) (bytes_len c)) 1\n  assert_eq (elf_validate_x86_64 (bytes_ptr d) (bytes_len d)) 1\n  return 0\nend\n",
            fib_s3.display(),
            b3_s3.display(),
            wc_s3.display(),
            uc_s3.display()
        ),
    )
    .expect("write validator probe");
    let p_val = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "run",
            "--native",
            val_src.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run elf_validate_x86_64 probe");
    assert!(
        p_val.status.success(),
        "elf_validate_x86_64 failed: {}",
        String::from_utf8_lossy(&p_val.stderr)
    );

    // Disassemble ENTIRE `.text` section of ALL FOUR binaries via `llvm-mc --disassemble --triple=x86_64-unknown-linux-gnu`!
    if let Some(llvm_mc) = find_llvm_mc() {
        let sha256_k0 = 0x428a_2f98u32.to_le_bytes();
        let fib_ro = fib_b3
            .windows(4)
            .position(|w| w == sha256_k0)
            .expect("find SHA256_K[0] in fib20 rodata");
        let b3_iv0 = 1779033703u64.to_le_bytes();
        let b3_ro = b3_b3
            .windows(8)
            .position(|w| w == b3_iv0)
            .expect("find BLAKE3_IV[0] in blake3 rodata");
        let wc_ro = wc_b3
            .windows(4)
            .position(|w| w == sha256_k0)
            .expect("find SHA256_K[0] in ultrawc rodata")
            - 6144;
        let uc_ro = uc_b3
            .windows(8)
            .position(|w| w == b3_iv0)
            .expect("find BLAKE3_IV[0] in ultrac rodata");
        for (label, buf, ro_off) in [
            ("fib20", &fib_b3, fib_ro),
            ("blake3", &b3_b3, b3_ro),
            ("ultrawc", &wc_b3, wc_ro),
            ("ultrac", &uc_b3, uc_ro),
        ] {
            let text = &buf[0x100..ro_off];
            assert!(!text.is_empty() && (text.len() & 15) == 0);
            let hex_in: String = text
                .iter()
                .map(|b| format!("0x{b:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
            let mut child = Command::new(&llvm_mc)
                .args(["--disassemble", "--triple=x86_64-unknown-linux-gnu"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn llvm-mc");
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(hex_in.as_bytes())
                .expect("write hex to llvm-mc");
            let out = child.wait_with_output().expect("wait llvm-mc");
            assert!(
                out.status.success() && out.stderr.is_empty(),
                "llvm-mc failed on {label} x86-64 .text: rc={:?} stderr={}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr)
            );
            let dis = String::from_utf8_lossy(&out.stdout);
            assert!(
                dis.contains("syscall") && dis.contains("callq") && dis.contains("retq"),
                "{label} disassembly missing expected x86-64 instructions"
            );
        }
    }

    // Verify cross-arch `ultrac pull`: Linux x86-64 ELF64 pull == macOS ARM64 pull BIT-FOR-BIT + 1-bit tamper rejected!
    let p_arm = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            b3_src.to_str().unwrap(),
            "-o",
            b3_arm.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("build arm64 blake3");
    assert!(p_arm.status.success());

    let p_px = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["pull", b3_s3.to_str().unwrap(), "-o", pulled_x64.to_str().unwrap()])
        .output()
        .expect("pull x86_64");
    let p_pa = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["pull", b3_arm.to_str().unwrap(), "-o", pulled_arm.to_str().unwrap()])
        .output()
        .expect("pull arm64");
    assert!(p_px.status.success() && p_pa.status.success());
    assert_eq!(
        std::fs::read(&pulled_x64).unwrap(),
        std::fs::read(&pulled_arm).unwrap(),
        "x86-64 ELF64 pulled source diverged from ARM64 Mach-O pulled source"
    );
    let p_pux = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "pull",
            uc_s3.to_str().unwrap(),
            "-o",
            pulled_uc_x64.to_str().unwrap(),
        ])
        .output()
        .expect("pull ultrac x86_64");
    let p_pua = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "pull",
            nat_s3.to_str().unwrap(),
            "-o",
            pulled_uc_arm.to_str().unwrap(),
        ])
        .output()
        .expect("pull ultrac arm64");
    assert!(p_pux.status.success() && p_pua.status.success());
    assert_eq!(
        std::fs::read(&pulled_uc_x64).unwrap(),
        std::fs::read(&pulled_uc_arm).unwrap(),
        "x86-64 ELF64 ultrac pulled source diverged from ARM64 Mach-O ultrac pulled source"
    );

    let mut tamp_bytes = b3_b3.clone();
    let upul_pos = tamp_bytes
        .windows(4)
        .position(|w| w == b"UPUL")
        .expect("UPUL capsule in x86-64 ELF64");
    tamp_bytes[upul_pos + 48] ^= 1;
    std::fs::write(&tampered, &tamp_bytes).expect("write tampered x86_64");
    let p_tamp = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["pull", tampered.to_str().unwrap()])
        .output()
        .expect("pull tampered x86_64");
    assert_eq!(
        p_tamp.status.code(),
        Some(1),
        "1-bit tampered x86-64 ELF64 must be rejected by pull"
    );

    for p in [
        &s1_exe,
        &nat_s2,
        &nat_s3,
        &fib_src,
        &fib_s2,
        &fib_s3,
        &b3_src,
        &b3_s2,
        &b3_s3,
        &b3_arm,
        &wc_s2,
        &wc_s3,
        &uc_s2,
        &uc_s3,
        &val_src,
        &pulled_x64,
        &pulled_arm,
        &pulled_uc_x64,
        &pulled_uc_arm,
        &tampered,
    ] {
        let _ = std::fs::remove_file(p);
    }
}


#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn ultrac_native_wasm_and_live_four_pillar_e2e() {
    use std::path::PathBuf;

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let ultrac_dir = repo_root.join("examples").join("ultrac");
    let std_dir = repo_root.join("lib");
    let pid = std::process::id();
    let tmp = std::env::temp_dir();

    let s1_exe = tmp.join(format!("ultrac_v060_s1_{pid}"));
    let nat_s2 = tmp.join(format!("ultrac_v060_s2_{pid}"));
    let nat_s3 = tmp.join(format!("ultrac_v060_s3_{pid}"));
    let fib_src = tmp.join(format!("ultrac_v060_fib_{pid}.ultra"));
    let fib_s2 = tmp.join(format!("ultrac_v060_fib_s2_{pid}.wasm"));
    let fib_s3 = tmp.join(format!("ultrac_v060_fib_s3_{pid}.wasm"));
    let b3_src = tmp.join(format!("ultrac_v060_b3_{pid}.ultra"));
    let b3_s2 = tmp.join(format!("ultrac_v060_b3_s2_{pid}.wasm"));
    let b3_s3 = tmp.join(format!("ultrac_v060_b3_s3_{pid}.wasm"));
    let b3_arm = tmp.join(format!("ultrac_v060_b3_arm_{pid}"));
    let pulled_wasm = tmp.join(format!("ultrac_v060_pulled_wasm_{pid}.ultra"));
    let pulled_arm = tmp.join(format!("ultrac_v060_pulled_arm_{pid}.ultra"));
    let tampered_wasm = tmp.join(format!("ultrac_v060_tampered_{pid}.wasm"));
    let live_state = tmp.join(format!("ultrac_v060_live_{pid}.uliv"));
    let live_v1 = tmp.join(format!("ultrac_v060_v1_{pid}.ultra"));
    let live_v2 = tmp.join(format!("ultrac_v060_v2_{pid}.ultra"));
    let live_buggy = tmp.join(format!("ultrac_v060_buggy_{pid}.ultra"));
    let live_narrow = tmp.join(format!("ultrac_v060_narrow_{pid}.ultra"));
    let live_tampered = tmp.join(format!("ultrac_v060_live_tamp_{pid}.uliv"));

    // Stage 1 -> Stage 2 -> Stage 3 zero-`cc` native ARM64 self-hosted compiler (PATH="")
    let schema_src =
        std::fs::read_to_string(ultrac_dir.join("schema.ultra")).expect("read schema.ultra");
    let main_src =
        std::fs::read_to_string(ultrac_dir.join("main.ultra")).expect("read main.ultra");
    let combined = format!("{schema_src}\n{main_src}");
    let module = ultra_ir::parse_module(&combined).expect("parse examples/ultrac");
    assert!(module.externs.is_empty(), "examples/ultrac must stay ext:0");
    let checked = ultra_check::check_module(module).expect("check examples/ultrac");
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac_s1");

    let p_s2 = Command::new(&s1_exe)
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s2.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("build nat_s2");
    assert!(
        p_s2.status.success(),
        "nat_s2 build failed: {}",
        String::from_utf8_lossy(&p_s2.stderr)
    );

    let p_s3 = Command::new(&nat_s2)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s3.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("build nat_s3");
    assert!(
        p_s3.status.success(),
        "nat_s3 build failed: {}",
        String::from_utf8_lossy(&p_s3.stderr)
    );
    assert_eq!(
        std::fs::read(&nat_s2).unwrap(),
        std::fs::read(&nat_s3).unwrap(),
        "nat_s2 != nat_s3"
    );

    // Proof A: fib + bytes/vec -> --native --target wasm (S2 == S3, PATH="")
    std::fs::write(
        &fib_src,
        "io fib (n)\n\
           if n <= 1\n\
             return n\n\
           end\n\
           return (fib (n - 1)) + (fib (n - 2))\n\
         io test_bv ()\n\
           b = bytes_new 8\n\
           bytes_push b \"wasm:\" 5\n\
           bytes_push_i64 b (-2026)\n\
           v = vec_new 4\n\
           for i in 0..12\n\
             vec_push v (i * i)\n\
           end\n\
           acc = 0\n\
           for i in 0..12\n\
             acc += vec_get v i\n\
           end\n\
           return acc * 100 + (bytes_len b)\n\
         io main ()\n\
           return (fib 20)\n",
    )
    .expect("write fib_src");

    for (compiler, out_p) in [(&nat_s2, &fib_s2), (&nat_s3, &fib_s3)] {
        let p = Command::new(compiler)
            .env("PATH", "")
            .args([
                "build",
                "--native",
                "--target",
                "wasm",
                fib_src.to_str().unwrap(),
                "-o",
                out_p.to_str().unwrap(),
            ])
            .output()
            .expect("compile fib wasm");
        assert!(
            p.status.success(),
            "compile fib wasm failed: {}",
            String::from_utf8_lossy(&p.stderr)
        );
    }
    let fib_b2 = std::fs::read(&fib_s2).unwrap();
    let fib_b3 = std::fs::read(&fib_s3).unwrap();
    assert_eq!(fib_b2, fib_b3, "fib.wasm S2 != S3");
    assert_eq!(&fib_b3[..8], b"\0asm\x01\0\0\0");

    // Proof B: std/blake3.wasm -> --native --target wasm (S2 == S3, PATH="")
    std::fs::write(
        &b3_src,
        "use crypto/blake3\n\
         io main ()\n\
           h = blake3_hex \"abc\" 3\n\
           return bytes_len h\n",
    )
    .expect("write b3_src");

    for (compiler, out_p) in [(&nat_s2, &b3_s2), (&nat_s3, &b3_s3)] {
        let p = Command::new(compiler)
            .env("PATH", "")
            .args([
                "build",
                "--native",
                "--target",
                "wasm",
                b3_src.to_str().unwrap(),
                "-o",
                out_p.to_str().unwrap(),
                "--lib-dir",
                std_dir.to_str().unwrap(),
            ])
            .output()
            .expect("compile blake3 wasm");
        assert!(
            p.status.success(),
            "compile blake3 wasm failed: {}",
            String::from_utf8_lossy(&p.stderr)
        );
    }
    let b3_b2 = std::fs::read(&b3_s2).unwrap();
    let b3_b3 = std::fs::read(&b3_s3).unwrap();
    assert_eq!(b3_b2, b3_b3, "blake3.wasm S2 != S3");
    assert_eq!(&b3_b3[..8], b"\0asm\x01\0\0\0");

    // Compute live Rust blake3::hash parity vector via `ultra_ir::ContentHash` (1025-byte multi-chunk!)
    let ir_ver = ultra_ir::IR_VERSION.to_le_bytes();
    let payload_1025: Vec<u8> = (0..1025usize)
        .map(|i| ((i * 251 + 17) & 255) as u8)
        .collect();
    let exp_ch_hex = ultra_ir::ContentHash::hash_bytes("mod", &payload_1025).full_hex();

    // Live execution in `bun` `WebAssembly.instantiate()`!
    let bun_script = format!(
        r#"
const fb = await Bun.file({fib_path:?}).arrayBuffer();
if (!WebAssembly.validate(fb)) throw new Error("fib.wasm failed validate");
const fe = (await WebAssembly.instantiate(fb, {{}})).instance.exports;
if (fe.fib(20n) !== 6765n) throw new Error("fib(20)=" + fe.fib(20n));
if (fe.fib(25n) !== 75025n) throw new Error("fib(25)=" + fe.fib(25n));
if (fe.main() !== 6765n) throw new Error("main=" + fe.main());
if (fe.test_bv() !== 50610n) throw new Error("test_bv=" + fe.test_bv());

const bb = await Bun.file({b3_path:?}).arrayBuffer();
if (!WebAssembly.validate(bb)) throw new Error("blake3.wasm failed validate");
const be = (await WebAssembly.instantiate(bb, {{}})).instance.exports;
const dec = new TextDecoder();
const hashBytes = (u8) => {{
  const p = be.alloc(BigInt(Math.max(1, u8.length)));
  if (u8.length > 0) new Uint8Array(be.memory.buffer).set(u8, Number(p));
  const h = be.blake3_hex(p, BigInt(u8.length));
  return dec.decode(new Uint8Array(be.memory.buffer, Number(be.bytes_ptr(h)), Number(be.bytes_len(h))));
}};
const h0 = hashBytes(new Uint8Array(0));
const h1 = hashBytes(new TextEncoder().encode("abc"));
const m1025 = new Uint8Array(1025);
for (let i = 0; i < 1025; i++) m1025[i] = ((i * 251) + 17) & 255;
const h2 = hashBytes(m1025);
const framed = new Uint8Array(6 + 1025);
framed[0] = {v0}; framed[1] = {v1};
framed[2] = 109; framed[3] = 111; framed[4] = 100; framed[5] = 0;
framed.set(m1025, 6);
const h3 = hashBytes(framed);
if (h0 !== "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262") throw new Error("h0=" + h0);
if (h1 !== "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85") throw new Error("h1=" + h1);
if (h2 !== "baf25a63fda4c436b4473e5251b1184067dbdf7093a77454b98eb524e42aee60") throw new Error("h2=" + h2);
if (h3 !== {exp_ch:?}) throw new Error("h3=" + h3 + " exp=" + {exp_ch:?});
console.log("BUN_WASM_E2E_OK");
"#,
        fib_path = fib_s3.to_str().unwrap(),
        b3_path = b3_s3.to_str().unwrap(),
        v0 = ir_ver[0],
        v1 = ir_ver[1],
        exp_ch = exp_ch_hex,
    );
    let p_bun = Command::new("bun")
        .args(["-e", &bun_script])
        .output()
        .expect("run bun WebAssembly.instantiate");
    assert!(
        p_bun.status.success(),
        "bun WASM execution failed: stdout={} stderr={}",
        String::from_utf8_lossy(&p_bun.stdout),
        String::from_utf8_lossy(&p_bun.stderr)
    );
    assert!(String::from_utf8_lossy(&p_bun.stdout).contains("BUN_WASM_E2E_OK"));

    // 4-target `ultrac pull` parity (WASM == ARM64 Mach-O) + 1-bit tamper rejection!
    let p_arm = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "build",
            "--native",
            b3_src.to_str().unwrap(),
            "-o",
            b3_arm.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("build arm64 blake3");
    assert!(p_arm.status.success());
    let p_pw = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "pull",
            b3_s3.to_str().unwrap(),
            "-o",
            pulled_wasm.to_str().unwrap(),
        ])
        .output()
        .expect("pull wasm");
    let p_pa = Command::new(&nat_s3)
        .env("PATH", "")
        .args([
            "pull",
            b3_arm.to_str().unwrap(),
            "-o",
            pulled_arm.to_str().unwrap(),
        ])
        .output()
        .expect("pull arm64");
    assert!(p_pw.status.success() && p_pa.status.success());
    assert_eq!(
        std::fs::read(&pulled_wasm).unwrap(),
        std::fs::read(&pulled_arm).unwrap(),
        "WASM pulled source diverged from ARM64 Mach-O pulled source"
    );

    let mut tamp_w = b3_b3.clone();
    let upul_pos = tamp_w
        .windows(4)
        .position(|w| w == b"UPUL")
        .expect("UPUL capsule in blake3.wasm");
    tamp_w[upul_pos + 48] ^= 1;
    std::fs::write(&tampered_wasm, &tamp_w).expect("write tampered wasm");
    let p_tw = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["pull", tampered_wasm.to_str().unwrap()])
        .output()
        .expect("pull tampered wasm");
    assert_eq!(p_tw.status.code(), Some(1));

    // Upgrade 2: Self-hosted `ultrac_native_s3 live` full lifecycle (PATH="", ZERO Rust/C/libc!)
    std::fs::write(
        &live_v1,
        "state Counter\nreg count 0..10 0\ninv ok reg_bound count <= 10\ntx INC ()\nguard count < 10\ncount = count + 1\n",
    )
    .expect("write v1");
    std::fs::write(
        &live_v2,
        "state Counter\nreg count 0..20 0\nreg bonus 0..100 7\ninv ok reg_bound count <= 20\ninv b_ok reg_bound bonus <= 100\ntx INC ()\nguard count < 20\ncount = count + 1\n",
    )
    .expect("write v2");
    std::fs::write(
        &live_buggy,
        "state Counter\nreg count 0..20 0\ninv bad reg_bound count <= 5\ntx INC ()\nguard count < 20\ncount = count + 1\n",
    )
    .expect("write buggy");
    std::fs::write(
        &live_narrow,
        "state Counter\nreg count 0..5 0\ninv ok reg_bound count <= 5\ntx INC ()\nguard count < 5\ncount = count + 1\n",
    )
    .expect("write narrow");

    let run_live = |args: &[&str]| {
        Command::new(&nat_s3)
            .env("PATH", "")
            .arg("live")
            .args(args)
            .output()
            .expect("run ultrac_native_s3 live")
    };

    let st = live_state.to_str().unwrap();
    let out_init = run_live(&["init", st, live_v1.to_str().unwrap()]);
    assert!(out_init.status.success());
    let j_init: serde_json::Value = serde_json::from_slice(&out_init.stdout).expect("json init");
    assert_eq!(j_init["epoch"], 0);
    assert_eq!(j_init["regs"]["count"], 0);

    let out_set = run_live(&["set", st, "count", "8"]);
    assert!(out_set.status.success());
    assert_eq!(run_live(&["set", st, "count", "11"]).status.code(), Some(1));

    let out_sw = run_live(&["swap", st, live_v2.to_str().unwrap()]);
    assert!(out_sw.status.success());
    let j_sw: serde_json::Value = serde_json::from_slice(&out_sw.stdout).expect("json swap");
    assert_eq!(j_sw["epoch"], 1);
    assert_eq!(j_sw["regs"]["count"], 8);
    assert_eq!(j_sw["regs"]["bonus"], 7);

    // Reject buggy invariant AND narrowing out-of-range schema atomically!
    assert_eq!(
        run_live(&["swap", st, live_buggy.to_str().unwrap()])
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        run_live(&["swap", st, live_narrow.to_str().unwrap()])
            .status
            .code(),
        Some(1)
    );
    let out_ins = run_live(&["inspect", st]);
    assert!(out_ins.status.success());
    let j_ins: serde_json::Value = serde_json::from_slice(&out_ins.stdout).expect("json inspect");
    assert_eq!(j_ins["epoch"], 1);
    assert_eq!(j_ins["regs"]["count"], 8);
    assert_eq!(j_ins["regs"]["bonus"], 7);

    // O(1) rollback restores epoch 0, original hash, and preserved live value!
    let out_rb = run_live(&["rollback", st]);
    assert!(out_rb.status.success());
    let j_rb: serde_json::Value = serde_json::from_slice(&out_rb.stdout).expect("json rollback");
    assert_eq!(j_rb["epoch"], 0);
    assert_eq!(j_rb["history"], 0);
    assert_eq!(j_rb["regs"]["count"], 8);
    assert_eq!(j_rb["hash"], j_init["hash"]);

    // 1-bit tampered ULIV checkpoint rejected!
    let mut tamp_l = std::fs::read(&live_state).unwrap();
    tamp_l[20] ^= 1;
    std::fs::write(&live_tampered, &tamp_l).expect("write tampered uliv");
    assert_eq!(
        run_live(&["inspect", live_tampered.to_str().unwrap()])
            .status
            .code(),
        Some(1)
    );

    for f in [
        &s1_exe,
        &nat_s2,
        &nat_s3,
        &fib_src,
        &fib_s2,
        &fib_s3,
        &b3_src,
        &b3_s2,
        &b3_s3,
        &b3_arm,
        &pulled_wasm,
        &pulled_arm,
        &tampered_wasm,
        &live_state,
        &live_v1,
        &live_v2,
        &live_buggy,
        &live_narrow,
        &live_tampered,
    ] {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn ultrac_v061_wasm_self_hosting_and_x64_regalloc_e2e() {
    use std::path::PathBuf;

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let ultrac_dir = repo_root.join("examples").join("ultrac");
    let std_dir = repo_root.join("lib");
    let pid = std::process::id();
    let tmp = std::env::temp_dir();

    let s1_exe = tmp.join(format!("ultrac_v061_s1_{pid}"));
    let nat_s2 = tmp.join(format!("ultrac_v061_s2_{pid}"));
    let nat_s3 = tmp.join(format!("ultrac_v061_s3_{pid}"));
    let chk_s2 = tmp.join(format!("ultrac_v061_chk_s2_{pid}.wasm"));
    let chk_s3 = tmp.join(format!("ultrac_v061_chk_s3_{pid}.wasm"));
    let jsn_s2 = tmp.join(format!("ultrac_v061_jsn_s2_{pid}.wasm"));
    let jsn_s3 = tmp.join(format!("ultrac_v061_jsn_s3_{pid}.wasm"));
    let uc_s2 = tmp.join(format!("ultrac_v061_uc_s2_{pid}.wasm"));
    let uc_s3 = tmp.join(format!("ultrac_v061_uc_s3_{pid}.wasm"));
    let pulled_chk = tmp.join(format!("ultrac_v061_pull_chk_{pid}.ultra"));
    let pulled_uc = tmp.join(format!("ultrac_v061_pull_uc_{pid}.ultra"));
    let x64_wc_s2 = tmp.join(format!("ultrac_v061_wc_x64_s2_{pid}"));
    let x64_wc_s3 = tmp.join(format!("ultrac_v061_wc_x64_s3_{pid}"));
    let x64_uc_s2 = tmp.join(format!("ultrac_v061_uc_x64_s2_{pid}"));
    let x64_uc_s3 = tmp.join(format!("ultrac_v061_uc_x64_s3_{pid}"));

    let schema_src = std::fs::read_to_string(ultrac_dir.join("schema.ultra")).unwrap();
    let main_src = std::fs::read_to_string(ultrac_dir.join("main.ultra")).unwrap();
    let module = ultra_ir::parse_module(&format!("{schema_src}\n{main_src}")).unwrap();
    let checked = ultra_check::check_module(module).unwrap();
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac_s1");

    let p_s2 = Command::new(&s1_exe)
        .args(["build", "--native", ultrac_dir.to_str().unwrap(), "-o", nat_s2.to_str().unwrap(), "--lib-dir", std_dir.to_str().unwrap()])
        .output()
        .expect("build nat_s2");
    assert!(p_s2.status.success(), "{}", String::from_utf8_lossy(&p_s2.stderr));

    let p_s3 = Command::new(&nat_s2)
        .env("PATH", "")
        .args(["build", "--native", ultrac_dir.to_str().unwrap(), "-o", nat_s3.to_str().unwrap(), "--lib-dir", std_dir.to_str().unwrap()])
        .output()
        .expect("build nat_s3");
    assert!(p_s3.status.success(), "{}", String::from_utf8_lossy(&p_s3.stderr));
    assert_eq!(std::fs::read(&nat_s2).unwrap(), std::fs::read(&nat_s3).unwrap(), "ARM64 S2 != S3");

    // 1. Build std/checker.wasm, std/json.wasm, AND std/ultra.wasm (S2 == S3, PATH="")
    for (src, o2, o3) in [
        (std_dir.join("std/checker.ultra"), &chk_s2, &chk_s3),
        (std_dir.join("std/json.ultra"), &jsn_s2, &jsn_s3),
        (std_dir.join("compiler/lib.ultra"), &uc_s2, &uc_s3),
    ] {
        for (cc, out_p) in [(&nat_s2, o2), (&nat_s3, o3)] {
            let p = Command::new(cc)
                .env("PATH", "")
                .args(["build", "--native", "--target", "wasm", src.to_str().unwrap(), "-o", out_p.to_str().unwrap(), "--lib-dir", std_dir.to_str().unwrap()])
                .output()
                .expect("build wasm");
            assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
        }
        assert_eq!(std::fs::read(o2).unwrap(), std::fs::read(o3).unwrap(), "WASM S2 != S3 for {}", src.display());
    }

    // Pull source from checker.wasm & ultrac_compiler.wasm
    for (w, o) in [(&chk_s3, &pulled_chk), (&uc_s3, &pulled_uc)] {
        let p = Command::new(&nat_s3)
            .env("PATH", "")
            .args(["pull", w.to_str().unwrap(), "-o", o.to_str().unwrap()])
            .output()
            .expect("pull wasm");
        assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
        assert!(std::fs::metadata(o).unwrap().len() > 100_000);
    }

    // Execute ALL THREE live in `bun` WebAssembly.instantiate() — including WASM-COMPILING-WASM!
    let bun_script = format!(
        r#"
const fs = require("fs");
function writeStr(ex, str) {{
  const b = new TextEncoder().encode(str);
  const h = ex.bytes_new(BigInt(b.length + 1));
  for (let i = 0; i < b.length; i++) ex.bytes_push_u8(h, BigInt(b[i]));
  return {{ h, ptr: ex.bytes_ptr(h), len: ex.bytes_len(h) }};
}}
function readBytes(ex, h) {{
  return new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();
}}
function readStr(ex, h) {{ return new TextDecoder().decode(readBytes(ex, h)); }}
const chk = (await WebAssembly.instantiate(fs.readFileSync({chk:?}))).instance.exports;
const tqSrc = fs.readdirSync({root:?} + "/examples/task_queue").filter(f => f.endsWith(".ultra")).sort().map(f => fs.readFileSync({root:?} + "/examples/task_queue/" + f, "utf8")).join("\n");
for (const [src, exp, expExh] of [[fs.readFileSync({root:?} + "/examples/ultrac/schema.ultra", "utf8"), 36n, 1n], [fs.readFileSync({root:?} + "/examples/ultratar/schema.ultra", "utf8"), 37n, 1n], [tqSrc, 12352n, 0n]]) {{
  const s = writeStr(chk, src); const ch = chk.checker_parse(s.ptr, s.len);
  if (chk.checker_run(ch, 4096n) !== 1n || chk.checker_exhaustive(ch) !== expExh || chk.checker_states(ch) !== exp) throw new Error("checker mismatch");
}}
const buggy = "state AuthBug\nreg connected 0..1 0\nreg authed 0..1 0\nreg secret_read 0..2 0\ninv no_unauth_secret expr secret_read <= 1 || authed == 1\ntx CONNECT ()\nguard connected == 0\nconnected = 1\ntx AUTH ()\nguard connected == 1 && authed == 0\nauthed = 1\ntx SKIP_AUTH_BUG ()\nguard connected == 1 && authed == 0\nsecret_read = 1\ntx ACCESS_SECRET ()\nguard connected == 1 && secret_read == 1\nsecret_read = 2\n";
{{ const s = writeStr(chk, buggy); const ch = chk.checker_parse(s.ptr, s.len);
  if (chk.checker_run(ch, 10000n) !== 0n) throw new Error("buggy passed");
  const tr = chk.bytes_new(256n); chk.checker_trace(ch, tr);
  if (readStr(chk, tr) !== "init -> CONNECT -> SKIP_AUTH_BUG -> ACCESS_SECRET") throw new Error("trace mismatch"); }}
const js = (await WebAssembly.instantiate(fs.readFileSync({jsn:?}))).instance.exports;
{{ const sv = writeStr(js, '{{"lang":"UltraLang","ver":61,"arr":[10,20,30]}}'); const si = writeStr(js, '{{"bad":[1,]}}');
  if (js.json_is_valid(sv.ptr, sv.len) !== 1n || js.json_is_valid(si.ptr, si.len) !== 0n) throw new Error("json valid");
  const doc = js.json_parse(sv.ptr, sv.len); const rt = js.json_root(doc);
  const kv = writeStr(js, "ver");
  if (js.json_as_i64(doc, js.json_get(doc, rt, kv.ptr, kv.len), -1n) !== 61n) throw new Error("json ver"); }}
const ux = (await WebAssembly.instantiate(fs.readFileSync({uc:?}))).instance.exports;
const tgt = 'io fib (n)\n  if n <= 1; return n; end\n  a = 0; b = 1\n  for i in 2..(n + 1); t = a + b; a = b; b = t; end\n  return b\nio main ()\n  return fib 20\n';
const env = ux.ultra_new(); const ss = writeStr(ux, tgt);
if (ux.ultra_compile(env, ss.ptr, ss.len) !== 1n) throw new Error("ultra_compile failed");
const synth = readBytes(ux, ux.ultra_emit_native_wasm(env));
const sx = (await WebAssembly.instantiate(synth)).instance.exports;
if (sx.fib(20n) !== 6765n || sx.fib(25n) !== 75025n) throw new Error("WASM->WASM fib failed");
console.log("V061_WASM_E2E_OK");
"#,
        chk = chk_s3.to_str().unwrap(),
        jsn = jsn_s3.to_str().unwrap(),
        uc = uc_s3.to_str().unwrap(),
        root = repo_root.to_str().unwrap(),
    );
    let p_bun = Command::new("bun").args(["-e", &bun_script]).output().expect("run bun");
    assert!(p_bun.status.success(), "bun failed: {}", String::from_utf8_lossy(&p_bun.stderr));
    assert!(String::from_utf8_lossy(&p_bun.stdout).contains("V061_WASM_E2E_OK"));

    // 2. Linux x86-64 regalloc shrinkage + S2 == S3 bit-for-bit!
    for (src, o2, o3, max_sz) in [
        (repo_root.join("examples").join("ultrawc"), &x64_wc_s2, &x64_wc_s3, 75_000usize),
        (ultrac_dir.clone(), &x64_uc_s2, &x64_uc_s3, 3_500_000usize),
    ] {
        for (cc, out_p) in [(&nat_s2, o2), (&nat_s3, o3)] {
            let p = Command::new(cc)
                .env("PATH", "")
                .args(["build", "--native", "--arch", "x86_64", "--os", "linux", src.to_str().unwrap(), "-o", out_p.to_str().unwrap(), "--lib-dir", std_dir.to_str().unwrap()])
                .output()
                .expect("build x86_64");
            assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
        }
        let b2 = std::fs::read(o2).unwrap();
        let b3 = std::fs::read(o3).unwrap();
        assert_eq!(b2, b3, "x86-64 S2 != S3");
        assert!(b3.len() < max_sz, "x86-64 regalloc size {} >= {}", b3.len(), max_sz);
    }

    for f in [
        &s1_exe, &nat_s2, &nat_s3, &chk_s2, &chk_s3, &jsn_s2, &jsn_s3, &uc_s2, &uc_s3,
        &pulled_chk, &pulled_uc, &x64_wc_s2, &x64_wc_s3, &x64_uc_s2, &x64_uc_s3,
    ] {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn ultrac_v062_wasm_in_wasm_fixed_point_and_4target_e2e() {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let ultrac_dir = repo_root.join("examples").join("ultrac");
    let std_dir = repo_root.join("lib");
    let pid = std::process::id();
    let tmp = std::env::temp_dir();

    let s1_exe = tmp.join(format!("ultrac_v062_s1_{pid}"));
    let nat_s2 = tmp.join(format!("ultrac_v062_s2_{pid}"));
    let nat_s3 = tmp.join(format!("ultrac_v062_s3_{pid}"));
    let uc_s1_w = tmp.join(format!("ultrac_v062_uc_s1_{pid}.wasm"));
    let uc_s2_w = tmp.join(format!("ultrac_v062_uc_s2_{pid}.wasm"));
    let chk_w = tmp.join(format!("ultrac_v062_chk_{pid}.wasm"));
    let merged_uc = tmp.join(format!("ultrac_v062_merged_{pid}.ultra"));
    let b3_raw = tmp.join(format!("ultrac_v062_b3_raw_{pid}.ultra"));
    let b3_tmpw = tmp.join(format!("ultrac_v062_b3_tmp_{pid}.wasm"));
    let b3_canon = tmp.join(format!("ultrac_v062_b3_canon_{pid}.ultra"));
    let ref_m = tmp.join(format!("ultrac_v062_ref_macho_{pid}"));
    let ref_ea = tmp.join(format!("ultrac_v062_ref_elf_arm64_{pid}"));
    let ref_ex = tmp.join(format!("ultrac_v062_ref_elf_x64_{pid}"));
    let ref_w = tmp.join(format!("ultrac_v062_ref_wasm_{pid}.wasm"));
    let w_m = tmp.join(format!("ultrac_v062_wasm_macho_{pid}"));
    let w_ea = tmp.join(format!("ultrac_v062_wasm_elf_arm64_{pid}"));
    let w_ex = tmp.join(format!("ultrac_v062_wasm_elf_x64_{pid}"));
    let w_w = tmp.join(format!("ultrac_v062_wasm_wasm_{pid}.wasm"));

    let schema_src = std::fs::read_to_string(ultrac_dir.join("schema.ultra")).unwrap();
    let main_src = std::fs::read_to_string(ultrac_dir.join("main.ultra")).unwrap();
    let module = ultra_ir::parse_module(&format!("{schema_src}\n{main_src}")).unwrap();
    let checked = ultra_check::check_module(module).unwrap();
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac_s1");

    let run_ok = |bin: &PathBuf, args: &[&str], empty_path: bool| {
        let mut cmd = Command::new(bin);
        if empty_path {
            cmd.env("PATH", "");
        }
        let out = cmd.args(args).output().expect("spawn");
        assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
        out
    };

    let std_s = std_dir.to_str().unwrap();
    let uc_s = ultrac_dir.to_str().unwrap();
    run_ok(&s1_exe, &["build", "--native", uc_s, "-o", nat_s2.to_str().unwrap(), "--lib-dir", std_s], false);
    run_ok(&nat_s2, &["build", "--native", uc_s, "-o", nat_s3.to_str().unwrap(), "--lib-dir", std_s], true);
    run_ok(&nat_s3, &["build", "--native", "--target", "wasm", std_dir.join("compiler/lib.ultra").to_str().unwrap(), "-o", uc_s1_w.to_str().unwrap(), "--lib-dir", std_s], true);
    run_ok(&nat_s3, &["build", "--native", "--target", "wasm", std_dir.join("std/checker.ultra").to_str().unwrap(), "-o", chk_w.to_str().unwrap(), "--lib-dir", std_s], true);
    run_ok(&nat_s3, &["pull", uc_s1_w.to_str().unwrap(), "-o", merged_uc.to_str().unwrap()], true);

    // Assert WASM codegen optimizer stays tight even with all 10 zero-cc backends in lib/compiler
    let uc_s1_bytes = std::fs::read(&uc_s1_w).unwrap();
    let chk_bytes = std::fs::read(&chk_w).unwrap();
    assert!(uc_s1_bytes.len() < 2_600_000, "ultrac_compiler.wasm={} >= 2,600,000", uc_s1_bytes.len());
    assert!(chk_bytes.len() < 265_000, "checker.wasm={} >= 265,000", chk_bytes.len());

    // Canonical BLAKE3 harness for 4-target cross-runtime parity
    let b3_src = format!(
        "{}\nio main ()\n  h0 = blake3_hex 0 0\n  io_write 1 (bytes_ptr h0) (bytes_len h0); io_write 1 \"\\n\" 1\n  h1 = blake3_hex \"abc\" 3\n  io_write 1 (bytes_ptr h1) (bytes_len h1); io_write 1 \"\\n\" 1\n  msg = bytes_new 1025\n  for i in 0..1025; bytes_push_u8 msg (((i * 251) + 17) & 255); end\n  h2 = blake3_hex (bytes_ptr msg) 1025\n  io_write 1 (bytes_ptr h2) (bytes_len h2); io_write 1 \"\\n\" 1\n  return 0\n",
        std::fs::read_to_string(std_dir.join("crypto/blake3.ultra")).unwrap()
    );
    std::fs::write(&b3_raw, b3_src).unwrap();
    run_ok(&nat_s3, &["build", "--native", "--target", "wasm", b3_raw.to_str().unwrap(), "-o", b3_tmpw.to_str().unwrap()], true);
    run_ok(&nat_s3, &["pull", b3_tmpw.to_str().unwrap(), "-o", b3_canon.to_str().unwrap()], true);
    let b3_c = b3_canon.to_str().unwrap();
    run_ok(&nat_s3, &["build", "--native", b3_c, "-o", ref_m.to_str().unwrap()], true);
    run_ok(&nat_s3, &["build", "--native", "--os", "linux", b3_c, "-o", ref_ea.to_str().unwrap()], true);
    run_ok(&nat_s3, &["build", "--native", "--arch", "x86_64", "--os", "linux", b3_c, "-o", ref_ex.to_str().unwrap()], true);
    run_ok(&nat_s3, &["build", "--native", "--target", "wasm", b3_c, "-o", ref_w.to_str().unwrap()], true);

    // Proof 1 (WASM-in-WASM S1 == S2 fixed-point) + Proof 2 (4-target emission from inside WASM)
    let bun_script = format!(
        r#"
const fs = require("fs");
const readH = (ex, h) => new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();
const putBuf = (ex, u8) => {{ const p = ex.alloc(BigInt(u8.length + 1)); new Uint8Array(ex.memory.buffer).set(u8, Number(p)); return p; }};
const ex1 = (await WebAssembly.instantiate(fs.readFileSync({s1:?}))).instance.exports;
const srcB = fs.readFileSync({merged:?});
const e1 = ex1.ultra_new();
if (ex1.ultra_compile(e1, putBuf(ex1, srcB), BigInt(srcB.length)) !== 1n) throw new Error("s1 compile failed");
const s2B = readH(ex1, ex1.ultra_emit_native_wasm(e1));
if (!WebAssembly.validate(s2B)) throw new Error("s2 invalid");
fs.writeFileSync({s2:?}, s2B);
const ex2 = (await WebAssembly.instantiate(s2B)).instance.exports;
const fibB = new TextEncoder().encode("io fib (n)\n  if n <= 1; return n; end\n  a = 0; b = 1\n  for i in 2..(n + 1); t = a + b; a = b; b = t; end\n  return b\n");
const fe = ex2.ultra_new();
if (ex2.ultra_compile(fe, putBuf(ex2, fibB), BigInt(fibB.length)) !== 1n) throw new Error("s2 fib failed");
const fx = (await WebAssembly.instantiate(readH(ex2, ex2.ultra_emit_native_wasm(fe)))).instance.exports;
if (fx.fib(20n) !== 6765n) throw new Error("fib(20) mismatch");
const b3B = fs.readFileSync({b3c:?});
const be = ex2.ultra_new();
if (ex2.ultra_compile(be, putBuf(ex2, b3B), BigInt(b3B.length)) !== 1n) throw new Error("s2 b3 failed");
fs.writeFileSync({wm:?}, readH(ex2, ex2.ultra_emit_native_arm64_os(be, 0n)));
fs.writeFileSync({wea:?}, readH(ex2, ex2.ultra_emit_native_arm64_os(be, 1n)));
fs.writeFileSync({wex:?}, readH(ex2, ex2.ultra_emit_native_x86_64(be)));
fs.writeFileSync({ww:?}, readH(ex2, ex2.ultra_emit_native_wasm(be)));
console.log("V062_WASM_FIXED_POINT_OK");
"#,
        s1 = uc_s1_w.to_str().unwrap(),
        merged = merged_uc.to_str().unwrap(),
        s2 = uc_s2_w.to_str().unwrap(),
        b3c = b3_c,
        wm = w_m.to_str().unwrap(),
        wea = w_ea.to_str().unwrap(),
        wex = w_ex.to_str().unwrap(),
        ww = w_w.to_str().unwrap(),
    );
    let p_bun = Command::new("bun").args(["-e", &bun_script]).output().expect("bun");
    assert!(p_bun.status.success(), "bun failed: {}", String::from_utf8_lossy(&p_bun.stderr));
    assert!(String::from_utf8_lossy(&p_bun.stdout).contains("V062_WASM_FIXED_POINT_OK"));

    // Assert BIT-FOR-BIT S1(ARM64) == S2(WASM) AND 4-for-4 cross-runtime bit-for-bit parity!
    assert_eq!(uc_s1_bytes, std::fs::read(&uc_s2_w).unwrap(), "WASM-in-WASM S1 != S2");
    assert_eq!(std::fs::read(&w_m).unwrap(), std::fs::read(&ref_m).unwrap(), "Mach-O ARM64 WASM != ARM64");
    assert_eq!(std::fs::read(&w_ea).unwrap(), std::fs::read(&ref_ea).unwrap(), "ELF64 ARM64 WASM != ARM64");
    assert_eq!(std::fs::read(&w_ex).unwrap(), std::fs::read(&ref_ex).unwrap(), "ELF64 x86-64 WASM != ARM64");
    assert_eq!(std::fs::read(&w_w).unwrap(), std::fs::read(&ref_w).unwrap(), "WASM WASM != ARM64");

    // Verify codesign & execute WASM-emitted Mach-O natively on Apple Silicon!
    std::fs::set_permissions(&w_m, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cs = Command::new("codesign").args(["-v", "--verbose=4", w_m.to_str().unwrap()]).output().expect("codesign");
    assert!(cs.status.success(), "codesign failed: {}", String::from_utf8_lossy(&cs.stderr));
    let nat_out = Command::new(&w_m).output().expect("exec wasm-emitted macho");
    assert!(nat_out.status.success());
    let got = String::from_utf8(nat_out.stdout).unwrap();
    let lines: Vec<&str> = got.trim().lines().collect();
    assert_eq!(
        lines,
        vec![
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
            "baf25a63fda4c436b4473e5251b1184067dbdf7093a77454b98eb524e42aee60",
        ]
    );

    for f in [
        &s1_exe, &nat_s2, &nat_s3, &uc_s1_w, &uc_s2_w, &chk_w, &merged_uc,
        &b3_raw, &b3_tmpw, &b3_canon, &ref_m, &ref_ea, &ref_ex, &ref_w,
        &w_m, &w_ea, &w_ex, &w_w,
    ] {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn ultrac_v063_wasi_cli_self_compile_and_5target_e2e() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::Stdio;

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let ultrac_dir = repo_root.join("examples").join("ultrac");
    let ultrawc_dir = repo_root.join("examples").join("ultrawc");
    let std_dir = repo_root.join("lib");
    let pid = std::process::id();
    let tmp = std::env::temp_dir();

    let s1_exe = tmp.join(format!("ultrac_v063_s1_{pid}"));
    let nat_s2 = tmp.join(format!("ultrac_v063_s2_{pid}"));
    let nat_s3 = tmp.join(format!("ultrac_v063_s3_{pid}"));
    let runner_js = tmp.join(format!("ultrac_v063_wasi_run_{pid}.js"));
    let wc_wasi_s2 = tmp.join(format!("ultrac_v063_ultrawc_s2_{pid}.wasi.wasm"));
    let wc_wasi_s3 = tmp.join(format!("ultrac_v063_ultrawc_s3_{pid}.wasi.wasm"));
    let uc_wasi_s1 = tmp.join(format!("ultrac_v063_ultrac_s1_{pid}.wasi.wasm"));
    let uc_wasi_s2 = tmp.join(format!("ultrac_v063_ultrac_s2_{pid}.wasi.wasm"));
    let wc_ref_macho = tmp.join(format!("ultrac_v063_ultrawc_ref_macho_{pid}"));
    let wc_from_wasi = tmp.join(format!("ultrac_v063_ultrawc_from_wasi_{pid}"));
    let pulled_s3 = tmp.join(format!("ultrac_v063_pulled_s3_{pid}.ultra"));
    let pulled_wasi = tmp.join(format!("ultrac_v063_pulled_wasi_{pid}.ultra"));
    let tampered_wasi = tmp.join(format!("ultrac_v063_tampered_{pid}.wasi.wasm"));
    let f1 = tmp.join(format!("ultrac_v063_sample1_{pid}.txt"));
    let f2 = tmp.join(format!("ultrac_v063_sample2_{pid}.txt"));

    std::fs::write(
        &runner_js,
        r#"const fs = require("fs");
const { WASI } = require("node:wasi");
const wasmPath = process.argv[2];
const args = [wasmPath, ...process.argv.slice(3)];
const wasi = new WASI({ version: "preview1", args, env: process.env, preopens: { ".": process.cwd(), "/": "/" }, returnOnExit: true });
const bytes = fs.readFileSync(wasmPath);
if (!WebAssembly.validate(bytes)) { console.error("WebAssembly.validate failed:", wasmPath); process.exit(2); }
(async () => {
  const { instance } = await WebAssembly.instantiate(bytes, { wasi_snapshot_preview1: wasi.wasiImport });
  const rc = wasi.start(instance);
  process.exit(typeof rc === "number" ? rc : 0);
})().catch((e) => { console.error(e); process.exit(1); });
"#,
    )
    .unwrap();

    std::fs::write(&f1, "hello world\nsecond line with UTF-8 café 🚀\nthird\n").unwrap();
    std::fs::write(&f2, "alpha beta gamma\n12345678901234567890\n").unwrap();

    let schema_src = std::fs::read_to_string(ultrac_dir.join("schema.ultra")).unwrap();
    let main_src = std::fs::read_to_string(ultrac_dir.join("main.ultra")).unwrap();
    let module = ultra_ir::parse_module(&format!("{schema_src}\n{main_src}")).unwrap();
    let checked = ultra_check::check_module(module).unwrap();
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac_s1");

    let run_ok = |bin: &PathBuf, args: &[&str], empty_path: bool| {
        let mut cmd = Command::new(bin);
        if empty_path {
            cmd.env("PATH", "");
        }
        let out = cmd.args(args).output().expect("spawn");
        assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
        out
    };

    let run_wasi = |rt: &str, wasm: &PathBuf, args: &[&str], stdin_data: Option<&[u8]>, utf8_env: bool| {
        let mut cmd = Command::new(rt);
        cmd.current_dir(repo_root);
        if rt == "node" {
            cmd.arg("--no-warnings");
        }
        cmd.arg(&runner_js).arg(wasm).args(args);
        if utf8_env {
            cmd.env("LC_ALL", "en_US.UTF-8");
        }
        if stdin_data.is_some() {
            cmd.stdin(Stdio::piped());
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn wasi runtime");
        if let Some(data) = stdin_data {
            child.stdin.as_mut().unwrap().write_all(data).unwrap();
        }
        child.wait_with_output().expect("wait wasi")
    };

    let std_s = std_dir.to_str().unwrap();
    let uc_s = ultrac_dir.to_str().unwrap();
    let wc_s = ultrawc_dir.to_str().unwrap();

    // 1. Bootstrap native S2 -> S3 (zero-cc)
    run_ok(&s1_exe, &["build", "--native", uc_s, "-o", nat_s2.to_str().unwrap(), "--lib-dir", std_s], false);
    run_ok(&nat_s2, &["build", "--native", uc_s, "-o", nat_s3.to_str().unwrap(), "--lib-dir", std_s], true);

    // 2. Build ultrawc.wasi.wasm (S2 == S3 bit-for-bit, PATH="") and ultrac_s1.wasi.wasm (PATH="")
    run_ok(&nat_s2, &["build", "--native", "--target", "wasi", wc_s, "-o", wc_wasi_s2.to_str().unwrap(), "--lib-dir", std_s], true);
    run_ok(&nat_s3, &["build", "--native", "--target", "wasi", wc_s, "-o", wc_wasi_s3.to_str().unwrap(), "--lib-dir", std_s], true);
    assert_eq!(std::fs::read(&wc_wasi_s2).unwrap(), std::fs::read(&wc_wasi_s3).unwrap(), "WASI ultrawc S2 != S3");

    run_ok(&nat_s3, &["build", "--native", "--target", "wasi", uc_s, "-o", uc_wasi_s1.to_str().unwrap(), "--lib-dir", std_s], true);
    run_ok(&nat_s3, &["build", "--native", wc_s, "-o", wc_ref_macho.to_str().unwrap(), "--lib-dir", std_s], true);

    // 3. Run ultrawc.wasi.wasm LIVE on BOTH `bun` AND `node` (`node:wasi`), matching `/usr/bin/wc` byte-for-byte!
    let f1_s = f1.to_str().unwrap();
    let f2_s = f2.to_str().unwrap();
    let wc_cases: Vec<(Vec<&str>, Option<&[u8]>)> = vec![
        (vec![f1_s], None),
        (vec!["-l", f1_s], None),
        (vec!["-w", f1_s], None),
        (vec!["-c", f1_s], None),
        (vec!["-m", f1_s], None),
        (vec!["-L", f1_s], None),
        (vec![f1_s, f2_s], None),
        (vec!["-l", "-w", "-c", "-L", f1_s, f2_s], None),
        (vec![], Some("piped stdin line 1\npiped line 2 café\n".as_bytes())),
    ];
    for rt in ["bun", "node"] {
        for (args, stdin_d) in &wc_cases {
            let mut ref_cmd = Command::new("/usr/bin/wc");
            ref_cmd.env("LC_ALL", "en_US.UTF-8").args(args);
            if stdin_d.is_some() {
                ref_cmd.stdin(Stdio::piped());
            }
            ref_cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut ref_ch = ref_cmd.spawn().expect("spawn /usr/bin/wc");
            if let Some(d) = stdin_d {
                ref_ch.stdin.as_mut().unwrap().write_all(d).unwrap();
            }
            let ref_out = ref_ch.wait_with_output().unwrap();
            let got = run_wasi(rt, &wc_wasi_s3, args, *stdin_d, true);
            assert!(got.status.success(), "{rt} ultrawc {:?} stderr: {}", args, String::from_utf8_lossy(&got.stderr));
            assert_eq!(got.stdout, ref_out.stdout, "{rt} ultrawc {:?} mismatch vs /usr/bin/wc", args);
        }
    }

    // 4. Run ultrac_s1.wasi.wasm LIVE: `check`, WASI CLI SELF-COMPILATION FIXED-POINT (S1 == S2!),
    //    WASI-to-Apple-Silicon Mach-O cross-compile, AND `pull` + 1-bit tamper rejection!
    let chk_out = run_wasi("bun", &uc_wasi_s1, &["check", "examples/ultrac/schema.ultra"], None, false);
    assert!(chk_out.status.success(), "wasi check stderr: {}", String::from_utf8_lossy(&chk_out.stderr));
    let chk_s = String::from_utf8(chk_out.stdout).unwrap();
    assert!(chk_s.contains("states:36 exhaustive:true"), "unexpected wasi check output: {chk_s}");

    let self_out = run_wasi(
        "bun",
        &uc_wasi_s1,
        &["build", "--native", "--target", "wasi", "examples/ultrac", "-o", uc_wasi_s2.to_str().unwrap(), "--lib-dir", "lib"],
        None,
        false,
    );
    assert!(self_out.status.success(), "wasi self-compile stderr: {}", String::from_utf8_lossy(&self_out.stderr));
    let uc_s1_bytes = std::fs::read(&uc_wasi_s1).unwrap();
    let uc_s2_bytes = std::fs::read(&uc_wasi_s2).unwrap();
    assert_eq!(uc_s1_bytes, uc_s2_bytes, "WASI CLI SELF-COMPILATION FIXED-POINT FAILED (S1 != S2)!");

    // 5. WASI-to-Apple-Silicon ARM64 Mach-O cross-compile -> codesign -v + native exec + BIT-FOR-BIT identical!
    let x_out = run_wasi(
        "bun",
        &uc_wasi_s2,
        &["build", "--native", "examples/ultrawc", "-o", wc_from_wasi.to_str().unwrap(), "--lib-dir", "lib"],
        None,
        false,
    );
    assert!(x_out.status.success(), "wasi->macho stderr: {}", String::from_utf8_lossy(&x_out.stderr));
    assert_eq!(
        std::fs::read(&wc_from_wasi).unwrap(),
        std::fs::read(&wc_ref_macho).unwrap(),
        "WASI->Apple Silicon Mach-O diverged from native ultrac_s3!"
    );
    std::fs::set_permissions(&wc_from_wasi, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cs = Command::new("codesign").args(["-v", "--verbose=4", wc_from_wasi.to_str().unwrap()]).output().unwrap();
    assert!(cs.status.success(), "codesign failed: {}", String::from_utf8_lossy(&cs.stderr));
    let nat_wc = Command::new(&wc_from_wasi).env("LC_ALL", "en_US.UTF-8").args([f1_s, f2_s]).output().unwrap();
    let ref_wc = Command::new("/usr/bin/wc").env("LC_ALL", "en_US.UTF-8").args([f1_s, f2_s]).output().unwrap();
    assert_eq!(nat_wc.stdout, ref_wc.stdout);

    // 6. 5-target S2 == S3 + 5-target `pull` (`macos-arm64`, `linux-arm64`, `linux-x86_64`, `wasm`, `wasi`)
    //    + WASI CLI `pull` + 1-bit tamper rejection!
    for (lbl, flags) in [
        ("macos-arm64", vec!["build", "--native"]),
        ("linux-arm64", vec!["build", "--native", "--os", "linux"]),
        ("linux-x86_64", vec!["build", "--native", "--arch", "x86_64", "--os", "linux"]),
        ("wasm", vec!["build", "--native", "--target", "wasm"]),
        ("wasi", vec!["build", "--native", "--target", "wasi"]),
    ] {
        let o2 = tmp.join(format!("ultrac_v063_5t_{lbl}_s2_{pid}"));
        let o3 = tmp.join(format!("ultrac_v063_5t_{lbl}_s3_{pid}"));
        let po = tmp.join(format!("ultrac_v063_5t_{lbl}_pull_{pid}.ultra"));
        let mut a2 = flags.clone();
        a2.extend_from_slice(&[wc_s, "-o", o2.to_str().unwrap(), "--lib-dir", std_s]);
        let mut a3 = flags;
        a3.extend_from_slice(&[wc_s, "-o", o3.to_str().unwrap(), "--lib-dir", std_s]);
        run_ok(&nat_s2, &a2, true);
        run_ok(&nat_s3, &a3, true);
        assert_eq!(std::fs::read(&o2).unwrap(), std::fs::read(&o3).unwrap(), "5-target S2 != S3 ({lbl})");
        run_ok(&nat_s3, &["pull", o3.to_str().unwrap(), "-o", po.to_str().unwrap()], true);
        assert!(!std::fs::read(&po).unwrap().is_empty(), "5-target pull empty ({lbl})");
        let _ = std::fs::remove_file(&o2);
        let _ = std::fs::remove_file(&o3);
        let _ = std::fs::remove_file(&po);
    }

    run_ok(&nat_s3, &["pull", wc_wasi_s3.to_str().unwrap(), "-o", pulled_s3.to_str().unwrap()], true);
    let pw = run_wasi("bun", &uc_wasi_s2, &["pull", wc_wasi_s3.to_str().unwrap(), "-o", pulled_wasi.to_str().unwrap()], None, false);
    assert!(pw.status.success(), "wasi pull stderr: {}", String::from_utf8_lossy(&pw.stderr));
    assert_eq!(std::fs::read(&pulled_s3).unwrap(), std::fs::read(&pulled_wasi).unwrap(), "pull mismatch");
    let mut bad = std::fs::read(&wc_wasi_s3).unwrap();
    let last = bad.len() - 1;
    bad[last] ^= 0x01;
    std::fs::write(&tampered_wasi, &bad).unwrap();
    let t_out = Command::new(&nat_s3).env("PATH", "").args(["pull", tampered_wasi.to_str().unwrap()]).output().unwrap();
    assert!(!t_out.status.success(), "1-bit tampered WASI binary must fail pull!");

    for f in [
        &s1_exe, &nat_s2, &nat_s3, &runner_js, &wc_wasi_s2, &wc_wasi_s3,
        &uc_wasi_s1, &uc_wasi_s2, &wc_ref_macho, &wc_from_wasi,
        &pulled_s3, &pulled_wasi, &tampered_wasi, &f1, &f2,
    ] {
        let _ = std::fs::remove_file(f);
    }
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn ultrac_v065_windows_pe_6target_and_dst_cli_e2e() {
    use cranelift_object::object::read::pe::{Import, PeFile64};
    use cranelift_object::object::{Architecture, LittleEndian as LE, Object, ObjectSection, pe};
    use std::collections::{HashMap, HashSet};
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::process::Stdio;

    let pid = std::process::id();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tmp = std::env::temp_dir().join(format!("ultrac_v065_e2e_{pid}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("mkdir tmp");

    let run_ok = |bin: &PathBuf, args: &[&str], empty_path: bool| -> Vec<u8> {
        let mut cmd = Command::new(bin);
        if empty_path {
            cmd.env("PATH", "");
        }
        let out = cmd.args(args).output().expect("spawn");
        assert!(
            out.status.success(),
            "cmd {:?} {:?} failed: rc={:?}\nstdout={}\nstderr={}",
            bin,
            args,
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };

    // 1. Build Stage 1 (host AOT) -> Stage 2 -> Stage 3 zero-cc native ARM64 (`PATH=""`, S2 == S3!)
    let s1_exe = tmp.join("ultrac_s1");
    let nat_s2 = tmp.join("ultrac_s2");
    let nat_s3 = tmp.join("ultrac_s3");
    let uc_dir = repo.join("examples/ultrac");
    let std_dir = repo.join("lib");
    let wc_dir = repo.join("examples/ultrawc");
    let uc_s = uc_dir.to_str().unwrap();
    let std_s = std_dir.to_str().unwrap();
    let wc_s = wc_dir.to_str().unwrap();

    let mut merged = String::new();
    merged.push_str(&std::fs::read_to_string(uc_dir.join("schema.ultra")).unwrap());
    merged.push('\n');
    merged.push_str(&std::fs::read_to_string(uc_dir.join("main.ultra")).unwrap());
    let module = ultra_ir::parse_module(&merged).expect("parse examples/ultrac");
    let checked = ultra_check::check_module(module).expect("check examples/ultrac");
    build_aot_executable(&checked, &[], &s1_exe).expect("build S1");
    run_ok(&s1_exe, &["build", "--native", uc_s, "-o", nat_s2.to_str().unwrap(), "--lib-dir", std_s], false);
    run_ok(&nat_s2, &["build", "--native", uc_s, "-o", nat_s3.to_str().unwrap(), "--lib-dir", std_s], true);
    assert_eq!(std::fs::read(&nat_s2).unwrap(), std::fs::read(&nat_s3).unwrap(), "S2 != S3");

    // 2. 6TH ZERO-CC TARGET: Windows x86-64 PE32+ `.exe` (fib20, blake3, ultrawc, ultrac.exe!)
    //    Build with S2 and S3 (PATH=""), verify S2 == S3, PeFile64::parse + import_table(), llvm-mc!
    let fib_src = tmp.join("fib20.ultra");
    std::fs::write(
        &fib_src,
        "fn fib (n:i64) -> i64\n  if n <= 1; return n; end\n  return (fib (n - 1)) + (fib (n - 2))\nend\n\
         io main ()\n  b = bytes_new 32\n  bytes_push b \"fib(20)=\"\n  bytes_push_i64 b (fib 20)\n\
         bytes_push_u8 b 10\n  io_write 1 (bytes_ptr b) (bytes_len b)\n  return 0\nend\n",
    )
    .unwrap();
    let b3_src = tmp.join("b3_pe.ultra");
    std::fs::write(
        &b3_src,
        "use crypto/blake3\nio main ()\n  h = blake3_hex \"abc\" 3\n  io_write 1 (bytes_ptr h) (bytes_len h)\n  return 0\nend\n",
    )
    .unwrap();

    let expected_k32 = [
        "ExitProcess",
        "GetStdHandle",
        "WriteFile",
        "ReadFile",
        "CreateFileA",
        "CloseHandle",
        "GetFileSizeEx",
        "GetFileAttributesA",
        "GetCommandLineA",
        "GetEnvironmentVariableA",
        "VirtualAlloc",
        "QueryPerformanceCounter",
        "QueryPerformanceFrequency",
    ];
    let llvm_mc = {
        let mut found = None;
        if let Ok(out) = Command::new("which").arg("llvm-mc").output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                found = Some(PathBuf::from(s));
            }
        }
        if found.is_none() {
            for cand in ["/opt/homebrew/opt/llvm/bin/llvm-mc", "/usr/local/opt/llvm/bin/llvm-mc"] {
                if PathBuf::from(cand).exists() {
                    found = Some(PathBuf::from(cand));
                    break;
                }
            }
        }
        found
    };

    let pe_cases: &[(&str, &str, &[&str])] = &[
        ("fib20", fib_src.to_str().unwrap(), &["build", "--native", "--target", "windows-x86_64"]),
        ("blake3", b3_src.to_str().unwrap(), &["build", "--native", "--os", "windows", "--arch", "x86_64"]),
        ("ultrawc", wc_s, &["build", "--native", "--target", "windows-x86_64"]),
        ("ultrac", uc_s, &["build", "--native", "--os", "windows", "--arch", "x86_64"]),
    ];
    let mut pe_paths: HashMap<&str, PathBuf> = HashMap::new();
    for &(label, src_arg, flags) in pe_cases {
        let o2 = tmp.join(format!("{label}_s2.exe"));
        let o3 = tmp.join(format!("{label}_s3.exe"));
        let mut a2: Vec<&str> = flags.to_vec();
        a2.extend_from_slice(&[src_arg, "-o", o2.to_str().unwrap(), "--lib-dir", std_s]);
        let mut a3: Vec<&str> = flags.to_vec();
        a3.extend_from_slice(&[src_arg, "-o", o3.to_str().unwrap(), "--lib-dir", std_s]);
        run_ok(&nat_s2, &a2, true);
        run_ok(&nat_s3, &a3, true);
        let b2 = std::fs::read(&o2).unwrap();
        let b3 = std::fs::read(&o3).unwrap();
        assert_eq!(b2, b3, "{label}.exe S2 != S3");

        // Independent Rust `object::read::pe::PeFile64::parse` + `import_table()` verification!
        let pe = PeFile64::parse(b3.as_slice()).unwrap_or_else(|e| panic!("{label}.exe PeFile64::parse: {e}"));
        assert_eq!(pe.architecture(), Architecture::X86_64);
        let nt = pe.nt_headers();
        assert_eq!(nt.signature.get(LE), pe::IMAGE_NT_SIGNATURE);
        assert_eq!(nt.file_header.machine.get(LE), pe::IMAGE_FILE_MACHINE_AMD64);
        assert_eq!(nt.optional_header.magic.get(LE), pe::IMAGE_NT_OPTIONAL_HDR64_MAGIC);
        assert_eq!(nt.optional_header.image_base.get(LE), 0x1_4000_0000);
        assert_eq!(nt.optional_header.subsystem.get(LE), pe::IMAGE_SUBSYSTEM_WINDOWS_CUI);
        let sec_names: Vec<String> = pe.sections().map(|s| s.name().unwrap().to_string()).collect();
        assert_eq!(sec_names, vec![".text", ".rdata"], "{label}.exe sections");

        let imp_tbl = pe.import_table().unwrap().expect("import table");
        let mut descs = imp_tbl.descriptors().unwrap();
        let desc = descs.next().unwrap().expect("kernel32 descriptor");
        assert!(descs.next().unwrap().is_none(), "{label}: single DLL descriptor");
        let dll = std::str::from_utf8(imp_tbl.name(desc.name.get(LE)).unwrap()).unwrap();
        assert_eq!(dll, "kernel32.dll");
        let iat_rva = desc.first_thunk.get(LE);
        let mut iat_thunks = imp_tbl.thunks(iat_rva).unwrap();
        let mut names = Vec::new();
        while let Some(th) = iat_thunks.next::<pe::ImageNtHeaders64>().unwrap() {
            let Import::Name(_, nm) = imp_tbl.import::<pe::ImageNtHeaders64>(th).unwrap() else {
                panic!("{label}: ordinal import");
            };
            names.push(std::str::from_utf8(nm).unwrap().to_string());
        }
        assert_eq!(names, expected_k32, "{label}.exe kernel32.dll imports mismatch");

        if let Some(ref mc) = llvm_mc {
            let text_hdr = pe.section_table().iter().find(|s| s.raw_name() == b".text").unwrap();
            let text_rva = u64::from(text_hdr.virtual_address.get(LE));
            let text_vsize = text_hdr.virtual_size.get(LE) as usize;
            let text_raw_off = text_hdr.pointer_to_raw_data.get(LE) as usize;
            let text = &b3[text_raw_off..text_raw_off + text_vsize];
            let valid_iat: HashSet<u64> = (0..13u64).map(|k| u64::from(iat_rva) + k * 8).collect();
            let mut hx = String::with_capacity(text.len() * 5);
            for (idx, &byte) in text.iter().enumerate() {
                if idx > 0 {
                    hx.push(' ');
                }
                let _ = write!(hx, "0x{byte:02x}");
            }
            let mut ch = Command::new(mc)
                .args(["--disassemble", "--triple=x86_64-pc-windows-msvc", "--show-encoding"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn llvm-mc");
            ch.stdin.as_mut().unwrap().write_all(hx.as_bytes()).unwrap();
            let out = ch.wait_with_output().unwrap();
            assert!(out.status.success() && out.stderr.is_empty(), "{label} llvm-mc: {}", String::from_utf8_lossy(&out.stderr));
            let mut addr = 0usize;
            let mut insn_addrs = HashSet::new();
            let mut rel_targets = Vec::new();
            let mut iat_hits = 0usize;
            for ln in String::from_utf8_lossy(&out.stdout).lines() {
                let s = ln.trim();
                let Some((_, enc)) = s.split_once("# encoding: [") else { continue };
                let nbytes = enc.split(']').next().unwrap().split(',').count();
                insn_addrs.insert(addr);
                let body = s.split('#').next().unwrap().trim();
                let mnem = body.split_whitespace().next().unwrap_or("");
                assert_ne!(mnem, "syscall", "{label}.exe has Linux syscall at {addr}");
                if mnem == "callq" && body.contains("(%rip)") {
                    let arg = body.split_whitespace().nth(1).unwrap().trim_start_matches('*');
                    let disp_s = arg.split('(').next().unwrap();
                    let disp: i64 = if let Some(h) = disp_s.strip_prefix("0x") {
                        i64::from_str_radix(h, 16).unwrap()
                    } else if let Some(h) = disp_s.strip_prefix("-0x") {
                        -i64::from_str_radix(h, 16).unwrap()
                    } else {
                        disp_s.parse().unwrap()
                    };
                    let tgt_rva = (text_rva as i64 + (addr + nbytes) as i64 + disp) as u64;
                    assert!(valid_iat.contains(&tgt_rva), "{label}.exe bad IAT RVA 0x{tgt_rva:x}");
                    iat_hits += 1;
                } else if mnem == "callq" || mnem == "jmp" || mnem.starts_with('j') {
                    let parts: Vec<&str> = body.split_whitespace().collect();
                    if parts.len() == 2 && let Ok(d) = parts[1].parse::<isize>() {
                        let tgt = ((addr + nbytes) as isize + d) as usize;
                        assert!(!(mnem == "callq" && tgt == 0), "{label}.exe call to 0");
                        rel_targets.push((addr, tgt));
                    }
                }
                addr += nbytes;
            }
            assert_eq!(addr, text.len(), "{label}.exe decoded bytes mismatch");
            for (a, t) in rel_targets {
                assert!(insn_addrs.contains(&t), "{label}.exe bad branch/call target {t} from {a}");
            }
            assert!(iat_hits >= 10, "{label}.exe expected >= 10 IAT calls, got {iat_hits}");
        }
        pe_paths.insert(label, o3);
    }

    // 3. 6-TARGET S2 == S3 + 6-TARGET `ultrac pull` + 1-bit tamper rejection!
    let mut pulled_ref: Option<Vec<u8>> = None;
    for (lbl, flags) in [
        ("macos-arm64", vec!["build", "--native"]),
        ("linux-arm64", vec!["build", "--native", "--os", "linux"]),
        ("linux-x86_64", vec!["build", "--native", "--arch", "x86_64", "--os", "linux"]),
        ("windows-x86_64", vec!["build", "--native", "--target", "windows-x86_64"]),
        ("wasm", vec!["build", "--native", "--target", "wasm"]),
        ("wasi", vec!["build", "--native", "--target", "wasi"]),
    ] {
        let o2 = tmp.join(format!("t6_{lbl}_s2"));
        let o3 = tmp.join(format!("t6_{lbl}_s3"));
        let po = tmp.join(format!("t6_{lbl}_pull.ultra"));
        let mut a2 = flags.clone();
        a2.extend_from_slice(&[wc_s, "-o", o2.to_str().unwrap(), "--lib-dir", std_s]);
        let mut a3 = flags;
        a3.extend_from_slice(&[wc_s, "-o", o3.to_str().unwrap(), "--lib-dir", std_s]);
        run_ok(&nat_s2, &a2, true);
        run_ok(&nat_s3, &a3, true);
        assert_eq!(std::fs::read(&o2).unwrap(), std::fs::read(&o3).unwrap(), "6-target S2 != S3 ({lbl})");
        run_ok(&nat_s3, &["pull", o3.to_str().unwrap(), "-o", po.to_str().unwrap()], true);
        let pbytes = std::fs::read(&po).unwrap();
        assert!(!pbytes.is_empty());
        if let Some(ref r) = pulled_ref {
            assert_eq!(&pbytes, r, "6-target pull mismatch ({lbl})");
        } else {
            pulled_ref = Some(pbytes);
        }
    }
    let mut bad_pe = std::fs::read(&pe_paths["blake3"]).unwrap();
    let upul_pos = bad_pe.windows(4).position(|w| w == b"UPUL").expect("UPUL in .exe");
    bad_pe[upul_pos + 52] ^= 0x01;
    let bad_pe_p = tmp.join("tampered.exe");
    std::fs::write(&bad_pe_p, &bad_pe).unwrap();
    let tamp_out = Command::new(&nat_s3).env("PATH", "").args(["pull", bad_pe_p.to_str().unwrap()]).output().unwrap();
    assert!(!tamp_out.status.success(), "1-bit tampered .exe must fail pull!");

    // 4. Self-hosted hierarchical `lib.ultra` + `./rel` + `../rel` + `as alias` + `_private` + `export` + cycle detection!
    let mod_root = tmp.join("mods");
    std::fs::create_dir_all(mod_root.join("pkg/math")).unwrap();
    std::fs::create_dir_all(mod_root.join("pkg/core")).unwrap();
    std::fs::write(
        mod_root.join("pkg/math/util.ultra"),
        "fn _scale (x:i64) -> i64\n  return x + 100\nend\nfn util_bias () -> i64\n  return _scale 7\nend\n",
    )
    .unwrap();
    std::fs::write(
        mod_root.join("pkg/math/lib.ultra"),
        "use ./util\nexport add_scaled\nfn _scale (x:i64) -> i64\n  return x * 10\nend\n\
         fn internal_helper (x:i64) -> i64\n  return x + 1\nend\n\
         fn add_scaled (a:i64, b:i64) -> i64\n  return (_scale a) + (internal_helper b) + (util_bias)\nend\n",
    )
    .unwrap();
    std::fs::write(
        mod_root.join("pkg/core/lib.ultra"),
        "use ../math as m\nfn core_eval (x:i64) -> i64\n  return m.add_scaled x 3\nend\n",
    )
    .unwrap();
    let app_p = mod_root.join("app.ultra");
    std::fs::write(
        &app_p,
        "use ./pkg/math as pm\nuse ./pkg/core\nuse std/math as sm\n\
         io main ()\n  r = (pm.add_scaled 4 5) + (core_eval 2) + (sm.abs_i64 (-7))\n\
         b = bytes_new 32\n  bytes_push b \"MOD=\"\n  bytes_push_i64 b r\n  bytes_push_u8 b 10\n\
         io_write 1 (bytes_ptr b) (bytes_len b)\n  return 0\nend\n",
    )
    .unwrap();
    let mod_out = run_ok(&nat_s3, &["run", "--native", app_p.to_str().unwrap(), "--lib-dir", std_s], true);
    assert_eq!(String::from_utf8(mod_out).unwrap().trim(), "MOD=291");

    std::fs::write(mod_root.join("ca.ultra"), "use ./cb\nio main ()\n  return 0\nend\n").unwrap();
    std::fs::write(mod_root.join("cb.ultra"), "use ./ca\nfn f () -> i64\n  return 1\nend\n").unwrap();
    let cyc_out = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["check", mod_root.join("ca.ultra").to_str().unwrap(), "--lib-dir", std_s])
        .output()
        .unwrap();
    assert!(!cyc_out.status.success());
    let cyc_err = String::from_utf8_lossy(&cyc_out.stderr);
    assert!(cyc_err.contains("cycle:") && cyc_err.contains("->"), "unexpected cycle stderr: {cyc_err}");

    // 5. First-class `ultrac test --native --dst [--seeds N] [--seed S]` (`PATH=""`)!
    let dst_bug = tmp.join("dst_bug.ultra");
    std::fs::write(
        &dst_bug,
        "use std/dst\n\
         io _seed () -> i64\n  eb = env_get \"ULTRA_DST_SEED\"\n  if eb != 0 && (bytes_len eb) > 0\n\
           return parse_i64 (bytes_ptr eb) (bytes_len eb)\n  end\n  return 0\nend\n\
         test dst_bug_case\n  s = _seed\n  r:DstRng = dst_rng_new s\n  assert_ne (dst_range r 0 20) 13\nend\n",
    )
    .unwrap();
    let b_out = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["test", "--native", "--dst", "--seeds", "100", dst_bug.to_str().unwrap(), "--lib-dir", std_s])
        .output()
        .unwrap();
    assert!(!b_out.status.success(), "buggy DST must fail");
    let b_err = String::from_utf8_lossy(&b_out.stderr).to_string();
    assert!(b_err.contains("FAIL dst test (seed="), "bad DST fail err: {b_err}");
    let seed_str = b_err.split("FAIL dst test (seed=").nth(1).unwrap().split(')').next().unwrap();
    let rep_out = Command::new(&nat_s3)
        .env("PATH", "")
        .args(["test", "--native", "--dst", "--seed", seed_str, dst_bug.to_str().unwrap(), "--lib-dir", std_s])
        .output()
        .unwrap();
    assert!(!rep_out.status.success());
    assert_eq!(String::from_utf8_lossy(&rep_out.stderr), b_err, "DST --seed replay diverged");

    let dst_ok = tmp.join("dst_ok.ultra");
    std::fs::write(
        &dst_ok,
        "use std/dst\n\
         io _seed () -> i64\n  eb = env_get \"ULTRA_DST_SEED\"\n  if eb != 0 && (bytes_len eb) > 0\n\
           return parse_i64 (bytes_ptr eb) (bytes_len eb)\n  end\n  return 0\nend\n\
         test dst_ok_case\n  s = _seed\n  r1:DstRng = dst_rng_new s\n  r2:DstRng = dst_rng_new s\n\
         assert_eq (dst_range r1 0 1000) (dst_range r2 0 1000)\nend\n",
    )
    .unwrap();
    let ok_stdout = run_ok(
        &nat_s3,
        &["test", "--native", "--dst", "--seeds", "100", dst_ok.to_str().unwrap(), "--lib-dir", std_s],
        true,
    );
    assert!(
        String::from_utf8_lossy(&ok_stdout).contains("DST PASS: 100/100 seeds (0..99)"),
        "unexpected DST pass stdout: {}",
        String::from_utf8_lossy(&ok_stdout)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn ultrac_v068_9subcmd_parity_and_recursive_202_std_tests_e2e() {
    use std::collections::HashSet;
    use std::path::PathBuf;

    let pid = std::process::id();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tmp = std::env::temp_dir().join(format!("ultrac_v068_e2e_{pid}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("mkdir tmp");

    let run_ok_env = |bin: &PathBuf, args: &[&str], empty_path: bool| -> Vec<u8> {
        let mut cmd = Command::new(bin);
        if empty_path {
            cmd.env("PATH", "");
        }
        let out = cmd.args(args).output().expect("spawn");
        assert!(
            out.status.success(),
            "cmd {:?} {:?} failed: rc={:?}\nstdout={}\nstderr={}",
            bin,
            args,
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let run_ok = |bin: &PathBuf, args: &[&str]| -> Vec<u8> { run_ok_env(bin, args, true) };

    // Bootstrap S1 (host AOT) -> S2 -> S3 zero-cc native ARM64 (`PATH=""`, S2 == S3!)
    let s1_exe = tmp.join("ultrac_s1");
    let nat_s2 = tmp.join("ultrac_s2");
    let nat_s3 = tmp.join("ultrac_s3");
    let uc_dir = repo.join("examples/ultrac");
    let std_dir = repo.join("lib");
    let uc_s = uc_dir.to_str().unwrap();
    let std_s = std_dir.to_str().unwrap();

    let mut merged = String::new();
    merged.push_str(&std::fs::read_to_string(uc_dir.join("schema.ultra")).unwrap());
    merged.push('\n');
    merged.push_str(&std::fs::read_to_string(uc_dir.join("main.ultra")).unwrap());
    let module = ultra_ir::parse_module(&merged).expect("parse examples/ultrac");
    assert!(module.externs.is_empty(), "examples/ultrac must remain ext:0");
    let checked = ultra_check::check_module(module).expect("check examples/ultrac");
    let proof = ultra_check::model_check(&checked, ultra_check::ModelCheckConfig::default())
        .expect("model check examples/ultrac");
    assert!(proof.exhaustive && proof.states_explored == 36);
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac S1");
    run_ok_env(&s1_exe, &["build", "--native", uc_s, "-o", nat_s2.to_str().unwrap(), "--lib-dir", std_s], false);
    run_ok(&nat_s2, &["build", "--native", uc_s, "-o", nat_s3.to_str().unwrap(), "--lib-dir", std_s]);
    assert_eq!(std::fs::read(&nat_s2).unwrap(), std::fs::read(&nat_s3).unwrap(), "ultrac S2 != S3");

    // 1. `spec`
    let spec_out = String::from_utf8(run_ok(&nat_s3, &["spec"])).unwrap();
    for tok in ["# ultralang v0.82", "lib.ultra", "_private", "as alias", "crypto", "oracle", "windows-x86_64", "windows-arm64", "linux-riscv64", "macos-universal", "--target all", "--dst", "inspect", "swap", "rollback", "pull"] {
        assert!(spec_out.contains(tok), "missing `{tok}` in `ultrac spec`");
    }

    // 2. `check`
    let chk_out = String::from_utf8(run_ok(&nat_s3, &["check", uc_s, "--lib-dir", std_s])).unwrap();
    assert!(chk_out.contains("OK hash:") && chk_out.contains("states:36") && chk_out.contains("exhaustive:true"), "bad check: {chk_out}");

    // 3. `run --native` + 5. `build --native` + 9. `pull`
    let app = tmp.join("p9.ultra");
    std::fs::write(
        &app,
        "io main ()\n  o = bytes_new 32\n  bytes_push o \"V68:\"\n  if arg_count > 0\n    bytes_push o (arg_ptr 0) (arg_len 0)\n  end\n  bytes_push_u8 o 10\n  io_write 1 (bytes_ptr o) (bytes_len o)\n  return 0\nend\n",
    )
    .unwrap();
    let run_out = String::from_utf8(run_ok(&nat_s3, &["run", "--native", app.to_str().unwrap(), "--", "ok"])).unwrap();
    assert_eq!(run_out, "V68:ok\n");

    let bin = tmp.join("p9_bin");
    run_ok(&nat_s3, &["build", "--native", app.to_str().unwrap(), "-o", bin.to_str().unwrap()]);
    assert_eq!(String::from_utf8(run_ok(&bin, &["bin"])).unwrap(), "V68:bin\n");

    let pulled = tmp.join("p9_pulled.ultra");
    run_ok(&nat_s3, &["pull", bin.to_str().unwrap(), "-o", pulled.to_str().unwrap()]);
    assert!(std::fs::read_to_string(&pulled).unwrap().contains("V68:"));

    // 4. Recursive `test --native lib` (`>= 358` unique tests) + `--dst`
    let std_out = String::from_utf8(run_ok(&nat_s3, &["test", "--native", std_s, "--lib-dir", std_s])).unwrap();
    let pass_names: Vec<&str> = std_out.lines().filter_map(|l| l.strip_prefix("  PASS ").map(str::trim)).collect();
    let fail_cnt = std_out.lines().filter(|l| l.starts_with("  FAIL ")).count();
    let uniq: HashSet<&str> = pass_names.iter().copied().collect();
    assert_eq!(fail_cnt, 0, "lib tests had failures:\n{std_out}");
    assert!(pass_names.len() >= 358, "expected >= 358 lib tests, got {}", pass_names.len());
    assert_eq!(uniq.len(), pass_names.len(), "duplicate test names detected in recursive lib scan");
    assert!(std_out.contains(&format!("{}/{} tests passed", pass_names.len(), pass_names.len())));
    for req in [
        "crypto_umbrella_empty_vectors",
        "crypto_umbrella_hmac_and_hkdf",
        "encoding_umbrella_roundtrip",
        "html_escape_xss_vectors",
        "md5_rfc1321_empty_and_short",
        "sha512_nist_vectors",
        "oracle_run_pair_match_and_mismatch",
        "http_parse_get_request_and_headers",
        "fiber_umbrella_channel_under_dst_deterministic_replay",
        "actor_umbrella_supervised_worker_crash_recovery_under_dst",
        "storage_umbrella_wal_kv_compact_and_chaos_e2e",
        "trace_umbrella_flight_recorder_and_usdt_symtab_e2e",
        "rv64_r_type_alu_and_m_ext_encodings",
        "fat_macho_header_and_big_endian_layout",
        "rv64_compile_fib_and_validate_elf64",
        "macos_x86_64_macho_headers_and_codesig",
        "win_arm64_pe32plus_container_and_iat_encoding",
    ] {
        assert!(uniq.contains(req), "missing recursive lib test `{req}`");
    }

    let dst_src = tmp.join("dst_p9.ultra");
    std::fs::write(
        &dst_src,
        "use std/dst\ntest dst_p9_det\n  eb = env_get \"ULTRA_DST_SEED\"\n  s = if eb != 0 && (bytes_len eb) > 0 then parse_i64 (bytes_ptr eb) (bytes_len eb) else 0 end\n  r1:DstRng = dst_rng_new s\n  r2:DstRng = dst_rng_new s\n  assert_eq (dst_range r1 0 1000) (dst_range r2 0 1000)\nend\n",
    )
    .unwrap();
    let dst_out = String::from_utf8(run_ok(&nat_s3, &["test", "--native", "--dst", "--seeds", "20", dst_src.to_str().unwrap(), "--lib-dir", std_s])).unwrap();
    assert!(dst_out.contains("DST PASS: 20/20 seeds (0..19)"), "bad dst: {dst_out}");

    // 6-8. Direct `inspect`, `swap`, `rollback` (`PATH=""`)
    let ckpt = tmp.join("p9.uliv");
    let v1 = tmp.join("v1.ultra");
    let v2 = tmp.join("v2.ultra");
    let v_bad = tmp.join("v_bad.ultra");
    std::fs::write(&v1, "state S\nreg c 0..10 0\ninv ok reg_bound c <= 10\ntx INC ()\nguard c < 10\nc = c + 1\n").unwrap();
    std::fs::write(&v2, "state S\nreg c 0..20 0\nreg b 0..50 7\ninv ok reg_bound c <= 20\ninv bok reg_bound b <= 50\ntx INC ()\nguard c < 20\nc = c + 1\n").unwrap();
    std::fs::write(&v_bad, "state S\nreg c 0..20 0\ninv bad reg_bound c <= 5\ntx INC ()\nguard c < 20\nc = c + 1\n").unwrap();

    run_ok(&nat_s3, &["live", "init", ckpt.to_str().unwrap(), v1.to_str().unwrap()]);
    run_ok(&nat_s3, &["live", "set", ckpt.to_str().unwrap(), "c", "8"]);
    let ins0 = String::from_utf8(run_ok(&nat_s3, &["inspect", ckpt.to_str().unwrap()])).unwrap();
    assert!(ins0.contains("\"epoch\":0") && ins0.contains("\"c\":8"), "bad inspect: {ins0}");
    let sw1 = String::from_utf8(run_ok(&nat_s3, &["swap", ckpt.to_str().unwrap(), v2.to_str().unwrap()])).unwrap();
    assert!(sw1.contains("\"epoch\":1") && sw1.contains("\"c\":8") && sw1.contains("\"b\":7"), "bad swap: {sw1}");
    let bad_rc = Command::new(&nat_s3).env("PATH", "").args(["swap", ckpt.to_str().unwrap(), v_bad.to_str().unwrap()]).output().unwrap();
    assert!(!bad_rc.status.success(), "buggy schema swap must fail");
    let ins_still = String::from_utf8(run_ok(&nat_s3, &["inspect", ckpt.to_str().unwrap()])).unwrap();
    assert!(ins_still.contains("\"epoch\":1") && ins_still.contains("\"b\":7"), "failed swap corrupted state: {ins_still}");
    let rb0 = String::from_utf8(run_ok(&nat_s3, &["rollback", ckpt.to_str().unwrap()])).unwrap();
    assert!(rb0.contains("\"epoch\":0") && rb0.contains("\"history\":0") && rb0.contains("\"c\":8"), "bad rollback: {rb0}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v069_ir_opt_inline_and_dce_e2e() {
    let src = r#"
use compiler

io main ()
  # 1. Executable module with direct + transitive const getters, pure leaves (incl. param mutation),
  #    a loop calling leaves, and dead unreachable functions!
  prog = bytes_new 1024
  bytes_push prog "io C_BASE ()\n  return 40\nend\n"
  bytes_push prog "io C_MASK ()\n  return (1 << 13) - 1\nend\n"
  bytes_push prog "io C_NEG ()\n  return -10\nend\n"
  bytes_push prog "io C_DERIVED ()\n  return (C_BASE) + 2\nend\n"
  bytes_push prog "io leaf_clamp (x, lo, hi)\n  return min (max x lo) hi\nend\n"
  bytes_push prog "io leaf_mut (x)\n  x = x + 7\n  return x * 2\nend\n"
  bytes_push prog "io leaf_id (x)\n  return x\nend\n"
  bytes_push prog "io dead_unused (a, b)\n  return a * b + 12345\nend\n"
  bytes_push prog "io main ()\n  x = 10\n  y = leaf_mut x\n  acc = 0\n  for i in 0..5\n    acc += leaf_clamp (i * 10 - 15) 0 20\n  end\n  return (C_BASE) + (C_MASK) + (C_NEG) + (C_DERIVED) + x + y + (leaf_id 3) + acc\nend\n"

  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr prog) (bytes_len prog)) != 1; return 10; end
  # All 9 functions remain in fn_count (canonical metadata preserved).
  if (ultra_fn_count u) != 9; return 11; end
  # Verify ZERO OP_CALLs remain inside `main` (all 4 const getters folded + all 3 leaves inlined!).
  main_id = map_get_i64 u.fn_map "main" 4 (-1)
  if main_id < 0; return 12; end
  cv:vec = u.code
  fpc:vec = u.fn_pc
  fepc:vec = u.fn_end_pc
  pc = fpc[main_id]
  epc = fepc[main_id]
  rem_calls = 0
  while pc < epc
    if cv[pc] == 29; rem_calls += 1; end
    pc += 4
  end
  if rem_calls != 0; return 13; end
  # Verify exact runtime result via VM:
  # C_BASE=40, C_MASK=8191, C_NEG=-10, C_DERIVED=42, x=10 (NOT corrupted by leaf_mut!),
  # y=(10+7)*2=34, leaf_id(3)=3, acc=clamp(-15)+clamp(-5)+clamp(5)+clamp(15)+clamp(25)=0+0+5+15+20=40
  # total = 40 + 8191 - 10 + 42 + 10 + 34 + 3 + 40 = 8350
  got = ultra_call0 u "main" 4
  if got != 8350; return 14; end
  # Verify Pass 2 DCE: only `main` is live (1/9 live, 8/9 dead including folded const getters,
  # inlined leaves, and `dead_unused`!).
  live:vec = ultra_opt_dce u 0
  n_live = 0
  for f in 0..9
    n_live += live[f]
  end
  if n_live != 1 || live[main_id] != 1; return 15; end

  # 2. Library module (NO `main`): Pass 2 DCE MUST keep ALL functions live!
  lib = bytes_new 256
  bytes_push lib "io K ()\n  return 99\nend\n"
  bytes_push lib "io pub_a (x)\n  return x + (K)\nend\n"
  bytes_push lib "io pub_b (x)\n  return x * 3\nend\n"
  ul:UltraEnv = ultra_new
  if (ultra_compile ul (bytes_ptr lib) (bytes_len lib)) != 1; return 20; end
  if (ultra_call1 ul "pub_a" 5 1) != 100; return 21; end
  if (ultra_call1 ul "pub_b" 5 7) != 21; return 22; end
  llive:vec = ultra_opt_dce ul 0
  if (llive[0] + llive[1] + llive[2]) != 3; return 23; end

  # 3. Test-mode DCE (`is_test = 1`): keeps test + callees, shakes dead helpers!
  tsrc = bytes_new 256
  bytes_push tsrc "io used_h (x)\n  if x <= 0; return 1; end\n  return x * (used_h (x - 1))\nend\n"
  bytes_push tsrc "io unused_h (x)\n  return x + 5\nend\n"
  bytes_push tsrc "test t_fact\n  assert_eq (used_h 5) 120\nend\n"
  ut:UltraEnv = ultra_new
  if (ultra_compile ut (bytes_ptr tsrc) (bytes_len tsrc)) != 1; return 30; end
  tlive:vec = ultra_opt_dce ut 1
  if tlive[0] != 1 || tlive[1] != 0 || tlive[2] != 1; return 31; end

  return 0
end
"#;
    let module = ultra_ir::parse_module(src).expect("parse v069 opt test");
    let checked = ultra_check::check_module(module).expect("check v069 opt test");
    let tmp = std::env::temp_dir().join(format!("ultra_v069_opt_e2e_{}", std::process::id()));
    build_aot_executable(&checked, &[], &tmp).expect("build v069 opt AOT");
    let output = Command::new(&tmp).output().expect("run v069 opt AOT");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        output.status.success(),
        "v069_ir_opt_inline_and_dce_e2e failed with code {:?} stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn v070_arm64_regalloc_x19_x27_and_temps_e2e() {
    let src = r#"
use compiler
use binfmt/elf

io main ()
  prog = bytes_new 4096
  # 1. Callee that uses 12 hot locals across a nested call to force ALL 9 callee-saved regs (x19..x27)
  bytes_push prog "io leaf_mix (a, b, c, d, e, f, g)\n"
  bytes_push prog "  v0 = a + 1\n  v1 = b + 2\n  v2 = c + 3\n  v3 = d + 4\n"
  bytes_push prog "  v4 = e + 5\n  v5 = f + 6\n  v6 = g + 7\n  v7 = a ^ b\n"
  bytes_push prog "  v8 = c ^ d\n  v9 = e ^ f\n  v10 = g ^ a\n  v11 = b ^ c\n"
  bytes_push prog "  for i in 0..8\n"
  bytes_push prog "    t0 = ((v0 >> 3) | (v0 << 5)) ^ ((v1 >> 2) | (v1 << 6))\n"
  bytes_push prog "    t1 = ((v2 >> 4) | (v2 << 4)) ^ ((v3 >> 1) | (v3 << 7))\n"
  bytes_push prog "    v0 = (v0 + v4 + t0 + i) & 0xFFFF\n"
  bytes_push prog "    v1 = (v1 + v5 + t1) & 0xFFFF\n"
  bytes_push prog "    v2 = (v2 + v6 + (v7 ^ v8)) & 0xFFFF\n"
  bytes_push prog "    v3 = (v3 + v7 + (v9 ^ v10)) & 0xFFFF\n"
  bytes_push prog "    v4 = (v4 + v8 + v11) & 0xFFFF\n"
  bytes_push prog "    v5 = (v5 + v9 + v0) & 0xFFFF\n"
  bytes_push prog "    v6 = (v6 + v10 + v1) & 0xFFFF\n"
  bytes_push prog "    v7 = (v7 + v11 + v2) & 0xFFFF\n"
  bytes_push prog "    v8 = (v8 + v0 + v3) & 0xFFFF\n"
  bytes_push prog "    v9 = (v9 + v1 + v4) & 0xFFFF\n"
  bytes_push prog "    v10 = (v10 + v2 + v5) & 0xFFFF\n"
  bytes_push prog "    v11 = (v11 + v3 + v6) & 0xFFFF\n"
  bytes_push prog "  end\n"
  bytes_push prog "  return (v0 + v1 + v2 + v3 + v4 + v5 + v6 + v7 + v8 + v9 + v10 + v11) & 0xFFFF\n"
  bytes_push prog "end\n"

  # 2. 12-argument function (exercises stack args a >= 8 + callee-saved x19..x27 + OP_CALL)
  bytes_push prog "io many_args (p0, p1, p2, p3, p4, p5, p6, p7, p8, p9, p10, p11)\n"
  bytes_push prog "  acc = 0\n"
  bytes_push prog "  for i in 0..6\n"
  bytes_push prog "    m = leaf_mix (p0 + i) (p1 + p8) (p2 + p9) (p3 + p10) (p4 + p11) (p5 + p6) (p7 + i)\n"
  bytes_push prog "    acc = (acc + m + p0 + p1 + p2 + p3 + p4 + p5 + p6 + p7 + p8 + p9 + p10 + p11) & 0xFFFFFF\n"
  bytes_push prog "  end\n"
  bytes_push prog "  return acc\n"
  bytes_push prog "end\n"

  # 3. Recursive non-leaf function with 12 live hot loop locals across recursive OP_CALLs!
  bytes_push prog "io rec_stress (n, seed)\n"
  bytes_push prog "  if n <= 0\n"
  bytes_push prog "    return leaf_mix seed (seed + 1) (seed + 2) (seed + 3) (seed + 4) (seed + 5) (seed + 6)\n"
  bytes_push prog "  end\n"
  bytes_push prog "  a0 = seed + 1\n  a1 = seed + 3\n  a2 = seed + 5\n  a3 = seed + 7\n"
  bytes_push prog "  a4 = seed + 11\n  a5 = seed + 13\n  a6 = seed + 17\n  a7 = seed + 19\n"
  bytes_push prog "  a8 = seed + 23\n  a9 = seed + 29\n  a10 = seed + 31\n  a11 = seed + 37\n"
  bytes_push prog "  tot = 0\n"
  bytes_push prog "  for k in 0..4\n"
  bytes_push prog "    sub = rec_stress (n - 1) ((seed + k + a0 + a1) & 0xFF)\n"
  bytes_push prog "    ma = many_args a0 a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11\n"
  bytes_push prog "    a0 = (a0 + sub + (a1 ^ a2)) & 0xFFFF\n"
  bytes_push prog "    a1 = (a1 + ma + (a3 ^ a4)) & 0xFFFF\n"
  bytes_push prog "    a2 = (a2 + a0 + a5) & 0xFFFF\n"
  bytes_push prog "    a3 = (a3 + a1 + a6) & 0xFFFF\n"
  bytes_push prog "    a4 = (a4 + a2 + a7) & 0xFFFF\n"
  bytes_push prog "    a5 = (a5 + a3 + a8) & 0xFFFF\n"
  bytes_push prog "    a6 = (a6 + a4 + a9) & 0xFFFF\n"
  bytes_push prog "    a7 = (a7 + a5 + a10) & 0xFFFF\n"
  bytes_push prog "    a8 = (a8 + a6 + a11) & 0xFFFF\n"
  bytes_push prog "    a9 = (a9 + a7 + a0) & 0xFFFF\n"
  bytes_push prog "    a10 = (a10 + a8 + a1) & 0xFFFF\n"
  bytes_push prog "    a11 = (a11 + a9 + a2) & 0xFFFF\n"
  bytes_push prog "    tot = (tot + a0 + a1 + a2 + a3 + a4 + a5 + a6 + a7 + a8 + a9 + a10 + a11) & 0xFFFFFF\n"
  bytes_push prog "  end\n"
  bytes_push prog "  return tot\n"
  bytes_push prog "end\n"

  bytes_push prog "io main ()\n"
  bytes_push prog "  r = rec_stress 3 42\n"
  bytes_push prog "  print_i64 r\n"
  bytes_push prog "  return 0\n"
  bytes_push prog "end\n"

  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr prog) (bytes_len prog)) != 1; return 10; end
  # Compute exact reference result via self-hosted VM
  expected = ultra_call2 u "rec_stress" 10 3 42
  if expected <= 0; return 11; end

  # Emit standalone macOS ARM64 Mach-O & Linux ARM64 static ELF64
  mac_exe:bytes = ultra_emit_native_arm64 u
  if (bytes_len mac_exe) < 4096; return 12; end
  lin_exe:bytes = ultra_emit_native_arm64_os u 1
  if (elf_validate_arm64 (bytes_ptr lin_exe) (bytes_len lin_exe)) != 1; return 13; end

  # Write and execute native macOS ARM64 binary and compare stdout bit-for-bit with VM!
  out_path = "/tmp/ultra_v070_regalloc_test_bin"
  if (ultra_write_native_exe mac_exe out_path 33) != 1; return 14; end
  out_buf = bytes_new 64
  rc = proc_exec out_path 33 out_buf
  path_remove out_path 33
  if rc != 0; return 15; end
  got = parse_i64 (bytes_ptr out_buf) (bytes_len out_buf)
  if got != expected; return 16; end
  return 0
end
"#;
    let module = ultra_ir::parse_module(src).expect("parse v070 arm64 regalloc test");
    let checked = ultra_check::check_module(module).expect("check v070 arm64 regalloc test");
    let tmp = std::env::temp_dir().join(format!("ultra_v070_regalloc_e2e_{}", std::process::id()));
    build_aot_executable(&checked, &[], &tmp).expect("build v070 arm64 regalloc AOT");
    let output = Command::new(&tmp).output().expect("run v070 arm64 regalloc AOT");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        output.status.success(),
        "v070_arm64_regalloc_x19_x27_and_temps_e2e failed with code {:?} stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn v071_x86_64_regalloc_and_imm_folding_e2e() {
    use cranelift_object::object::read::pe::PeFile64;
    use std::collections::HashSet;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::Stdio;

    let pid = std::process::id();
    let elf_out = std::env::temp_dir().join(format!("ultra_v071_x64_linux_{pid}"));
    let pe_out = std::env::temp_dir().join(format!("ultra_v071_x64_win_{pid}.exe"));
    let elf_s = elf_out.to_str().unwrap();
    let pe_s = pe_out.to_str().unwrap();

    let src = format!(
        r#"
use compiler
use binfmt/x86_64
use binfmt/pe

io main ()
  prog = bytes_new 8192
  bytes_push prog "const KTAB = [11, 22, 33, 44, 55, 66, 77, 88]\n"
  bytes_push prog "io tiny_leaf (a, b)\n  return ((a + b) ^ (a - b)) + (a + 7) + (b - 3)\nend\n"
  bytes_push prog "io leaf_shift_div (a, b, c, d, e, f)\n"
  bytes_push prog "  v0 = a + 1\n  v1 = b + 2\n  v2 = c + 3\n  v3 = d + 4\n"
  bytes_push prog "  v4 = e + 5\n  v5 = f + 6\n  v6 = a ^ b\n  v7 = c ^ d\n"
  bytes_push prog "  v8 = e ^ f\n  v9 = a + c\n  v10 = e + a\n  v11 = c + e\n"
  bytes_push prog "  mask = 0xFFFF\n  lim = 8\n"
  bytes_push prog "  for i in 0..lim\n"
  bytes_push prog "    sh = (i & 5) + 1\n    dv = (i & 3) + 2\n"
  bytes_push prog "    t0 = ((v0 << sh) ^ (v1 >> sh)) + (v2 / dv) + (v3 % dv)\n"
  bytes_push prog "    t1 = ((v4 << sh) ^ (v5 >> sh)) + (v6 / dv) + (v7 % dv)\n"
  bytes_push prog "    v0 = (v0 + v4 + t0 + i) & mask\n    v1 = (v1 + v5 + t1) & mask\n"
  bytes_push prog "    v2 = (v2 + v6 + (v8 ^ v9)) & mask\n    v3 = (v3 + v7 + (v10 ^ v11)) & mask\n"
  bytes_push prog "    v4 = (v4 + v8 + v11) & mask\n    v5 = (v5 + v9 + v0) & mask\n"
  bytes_push prog "    v6 = (v6 + v10 + v1) & mask\n    v7 = (v7 + v11 + v2) & mask\n"
  bytes_push prog "    v8 = (v8 + v0 + v3) & mask\n    v9 = (v9 + v1 + v4) & mask\n"
  bytes_push prog "    v10 = (v10 + v2 + v5) & mask\n    v11 = (v11 + v3 + v6) & mask\n"
  bytes_push prog "  end\n"
  bytes_push prog "  return (v0 + v1 + v2 + v3 + v4 + v5 + v6 + v7 + v8 + v9 + v10 + v11 + (const_get KTAB 3)) & mask\n"
  bytes_push prog "end\n"
  bytes_push prog "io arg_perm (a0, a1, a2, a3, a4, a5)\n"
  bytes_push prog "  return (a0 * 3) + (a1 * 5) + (a2 * 7) + (a3 * 11) + (a4 * 13) + (a5 * 17)\nend\n"
  bytes_push prog "io many_args (p0, p1, p2, p3, p4, p5, p6, p7, p8, p9, p10, p11)\n"
  bytes_push prog "  acc = 0\n"
  bytes_push prog "  for i in 0..5\n"
  bytes_push prog "    x0 = p0 + i + 1\n    x1 = p1 + p8 + 2\n    x2 = p2 + p9 + 3\n"
  bytes_push prog "    x3 = p3 + p10 + 4\n    x4 = p4 + p11 + 5\n    x5 = p5 + p6 + 6\n"
  bytes_push prog "    m1 = arg_perm x1 x0 x3 x2 x5 x4\n    m2 = arg_perm x5 x4 x1 x0 x3 x2\n"
  bytes_push prog "    m3 = leaf_shift_div x0 x1 x2 x3 x4 x5\n    m4 = tiny_leaf (p7 + i) (p11 - i)\n"
  bytes_push prog "    acc = (acc + m1 + m2 + m3 + m4 + p0 + p6 + p11) & 0xFFFFFF\n"
  bytes_push prog "  end\n  return acc\nend\n"
  bytes_push prog "io rec_stress (n, seed)\n"
  bytes_push prog "  if n <= 0\n    return leaf_shift_div seed (seed + 1) (seed + 2) (seed + 3) (seed + 4) (seed + 5)\n  end\n"
  bytes_push prog "  a0 = seed + 1\n  a1 = seed + 3\n  a2 = seed + 5\n  a3 = seed + 7\n"
  bytes_push prog "  a4 = seed + 11\n  a5 = seed + 13\n  a6 = seed + 17\n  a7 = seed + 19\n"
  bytes_push prog "  a8 = seed + 23\n  a9 = seed + 29\n  a10 = seed + 31\n  a11 = seed + 37\n"
  bytes_push prog "  tot = 0\n"
  bytes_push prog "  for k in 0..3\n"
  bytes_push prog "    sub = rec_stress (n - 1) ((seed + k + a0 + a1) & 0xFF)\n"
  bytes_push prog "    ma = many_args a0 a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11\n"
  bytes_push prog "    dv = k + 3\n"
  bytes_push prog "    a0 = (a0 + sub + (a1 ^ a2) + (ma / dv)) & 0xFFFF\n"
  bytes_push prog "    a1 = (a1 + ma + (a3 ^ a4) + (sub % dv)) & 0xFFFF\n"
  bytes_push prog "    a2 = (a2 + a0 + a5) & 0xFFFF\n    a3 = (a3 + a1 + a6) & 0xFFFF\n"
  bytes_push prog "    a4 = (a4 + a2 + a7) & 0xFFFF\n    a5 = (a5 + a3 + a8) & 0xFFFF\n"
  bytes_push prog "    a6 = (a6 + a4 + a9) & 0xFFFF\n    a7 = (a7 + a5 + a10) & 0xFFFF\n"
  bytes_push prog "    a8 = (a8 + a6 + a11) & 0xFFFF\n    a9 = (a9 + a7 + a0) & 0xFFFF\n"
  bytes_push prog "    a10 = (a10 + a8 + a1) & 0xFFFF\n    a11 = (a11 + a9 + a2) & 0xFFFF\n"
  bytes_push prog "    tot = (tot + a0 + a1 + a2 + a3 + a4 + a5 + a6 + a7 + a8 + a9 + a10 + a11) & 0xFFFFFF\n"
  bytes_push prog "  end\n  return tot\nend\n"
  bytes_push prog "io main ()\n  print_i64 (rec_stress 2 42)\n  return 0\nend\n"

  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr prog) (bytes_len prog)) != 1; exit 10; end
  if (ultra_call2 u "rec_stress" 10 2 42) <= 0; exit 11; end

  elf_b:bytes = ultra_emit_native_x86_64 u
  if (elf_validate_x86_64 (bytes_ptr elf_b) (bytes_len elf_b)) != 1; exit 12; end
  if (file_write "{elf_s}" {elf_len} (bytes_ptr elf_b) (bytes_len elf_b)) != 0; exit 13; end

  pe_b:bytes = ultra_emit_native_pe_x86_64 u
  if (pe_validate_x86_64 (bytes_ptr pe_b) (bytes_len pe_b)) != 1; exit 14; end
  if (file_write "{pe_s}" {pe_len} (bytes_ptr pe_b) (bytes_len pe_b)) != 0; exit 15; end
  return 0
end
"#,
        elf_s = elf_s,
        elf_len = elf_s.len(),
        pe_s = pe_s,
        pe_len = pe_s.len(),
    );

    let module = ultra_ir::parse_module(&src).expect("parse v071 x86_64 test");
    let checked = ultra_check::check_module(module).expect("check v071 x86_64 test");
    let tmp = std::env::temp_dir().join(format!("ultra_v071_x64_driver_{pid}"));
    build_aot_executable(&checked, &[], &tmp).expect("build v071 x86_64 driver");
    let output = Command::new(&tmp).output().expect("run v071 x86_64 driver");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        output.status.success(),
        "v071_x86_64 driver failed rc={:?} stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );

    let elf_bytes = std::fs::read(&elf_out).expect("read Linux ELF64");
    let pe_bytes = std::fs::read(&pe_out).expect("read Windows PE32+");
    let _ = std::fs::remove_file(&elf_out);
    let _ = std::fs::remove_file(&pe_out);

    // 1. Validate Windows PE32+ via independent `object::read::pe::PeFile64` + `import_table()`!
    let pe = PeFile64::parse(pe_bytes.as_slice()).expect("PeFile64::parse v071 .exe");
    let imports = pe.import_table().expect("PE import_table").expect("PE has imports");
    let mut descs = imports.descriptors().expect("PE descriptors");
    let d0 = descs.next().expect("descriptor").expect("kernel32 descriptor");
    let dll = std::str::from_utf8(imports.name(d0.name.get(cranelift_object::object::LittleEndian)).unwrap()).unwrap();
    assert_eq!(dll.to_ascii_lowercase(), "kernel32.dll");

    // Extract exact `.text` slices for BOTH Windows PE32+ and Linux ELF64!
    let t_vsz = u32::from_le_bytes(pe_bytes[0x190..0x194].try_into().unwrap()) as usize;
    let t_roff = u32::from_le_bytes(pe_bytes[0x19C..0x1A0].try_into().unwrap()) as usize;
    let r_roff = u32::from_le_bytes(pe_bytes[0x1C4..0x1C8].try_into().unwrap()) as usize;
    let pe_text = &pe_bytes[t_roff..t_roff + t_vsz];
    let ktab_pat = 11i64.to_le_bytes();
    let pe_ro_rel = pe_bytes[r_roff..].windows(8).position(|w| w == ktab_pat).unwrap();
    assert_eq!(pe_ro_rel, 0);
    let elf_ro = elf_bytes[0x100..].windows(8).position(|w| w == ktab_pat).unwrap() + 0x100;
    let elf_text = &elf_bytes[0x100..elf_ro];

    // 2. Disassemble ENTIRE `.text` of BOTH Linux ELF64 and Windows PE32+ via `llvm-mc` (0 errors, 0 bad targets)!
    let llvm_mc: Option<PathBuf> = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("llvm-mc"))
        .find(|p| p.is_file())
        .or_else(|| {
            std::fs::read_dir("/opt/homebrew/Cellar/llvm").ok().and_then(|rd| {
                let mut vs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path().join("bin/llvm-mc")).filter(|p| p.is_file()).collect();
                vs.sort();
                vs.pop()
            })
        });
    if let Some(mc) = llvm_mc {
        for (label, text, triple, forbid_syscall) in [
            ("linux-x86_64", elf_text, "x86_64-unknown-linux-gnu", false),
            ("windows-x86_64", pe_text, "x86_64-pc-windows-msvc", true),
        ] {
            let hx = text.iter().map(|b| format!("0x{b:02x}")).collect::<Vec<_>>().join(" ");
            let mut child = Command::new(&mc)
                .args(["--disassemble", &format!("--triple={triple}"), "--show-encoding"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn llvm-mc");
            child.stdin.as_mut().unwrap().write_all(hx.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success() && out.stderr.is_empty(), "{label} llvm-mc failed: {}", String::from_utf8_lossy(&out.stderr));
            let asm = String::from_utf8(out.stdout).unwrap();
            let mut addr = 0usize;
            let mut addrs = HashSet::new();
            let mut tgts = Vec::new();
            let (mut saw_xor_zero, mut saw_lea, mut saw_caller_reg) = (false, false, false);
            for ln in asm.lines() {
                let s = ln.trim();
                let Some((_, enc)) = s.split_once("# encoding: [") else { continue };
                let nbytes = enc.split(']').next().unwrap().split(',').count();
                addrs.insert(addr);
                let body = s.split('#').next().unwrap().trim();
                let mut parts = body.split_whitespace();
                let mnem = parts.next().unwrap_or("");
                if forbid_syscall { assert_ne!(mnem, "syscall", "{label}: syscall in PE .text"); }
                if mnem == "xorl" { saw_xor_zero = true; }
                if mnem == "leaq" { saw_lea = true; }
                if body.contains("%r8") || body.contains("%r9") || body.contains("%r10") || body.contains("%r11") { saw_caller_reg = true; }
                if (mnem == "callq" || mnem.starts_with('j'))
                    && !body.contains("(%rip)")
                    && let Some(arg) = parts.next()
                    && let Ok(rel) = arg.parse::<isize>()
                {
                    let tgt = (addr as isize + nbytes as isize + rel) as usize;
                    assert!(!(mnem == "callq" && tgt == 0), "{label}: callq to 0 at {addr}");
                    tgts.push(tgt);
                }
                addr += nbytes;
            }
            assert_eq!(addr, text.len(), "{label}: decoded bytes mismatch");
            assert!(tgts.iter().all(|t| addrs.contains(t)), "{label}: invalid branch/call target");
            assert!(saw_xor_zero && saw_lea && saw_caller_reg, "{label}: expected xorl+leaq+caller-saved regs");
        }
    }
}

#[test]
fn v072_x86_64_native_test_runner_e2e() {
    use std::collections::HashSet;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::Stdio;

    let pid = std::process::id();
    let work_dir = std::env::temp_dir().join(format!("ultra_v072_x64_test_{pid}"));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).expect("create v072 work dir");
    let math_elf = work_dir.join("std_math_test_x86_64");
    let mix_elf = work_dir.join("mix_pass_fail_x86_64");
    let math_src_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("lib/std/math.ultra");
    let math_src_s = math_src_path.to_str().unwrap();
    let math_out_s = math_elf.to_str().unwrap();
    let mix_out_s = mix_elf.to_str().unwrap();

    let driver_src = format!(
        r#"
use compiler
use binfmt/x86_64

io main ()
  # 1. Compile std/math.ultra (4 inline tests) via ultra_emit_native_x86_64_test
  msrc:bytes = file_read "{math_src_s}" {math_src_len}
  if msrc == 0; exit 10; end
  u1:UltraEnv = ultra_new
  if (ultra_compile u1 (bytes_ptr msrc) (bytes_len msrc)) != 1; exit 11; end
  if (ultra_test_count u1) != 4; exit 12; end
  elf1:bytes = ultra_emit_native_x86_64_test u1
  if (elf_validate_x86_64 (bytes_ptr elf1) (bytes_len elf1)) != 1; exit 13; end
  if (file_write "{math_out_s}" {math_out_len} (bytes_ptr elf1) (bytes_len elf1)) != 0; exit 14; end

  # 2. Compile custom multi-test pass/fail/isolation module + dead helper (DCE check)
  prog = bytes_new 2048
  bytes_push prog "fn helper_double (x:i64) -> i64\n  return x * 2\nend\n"
  bytes_push prog "fn unused_dead_fn (x:i64) -> i64\n  return x + 123456\nend\n"
  bytes_push prog "test alpha_pass\n  assert_eq (helper_double 21) 42\n  assert (1 < 2)\nend\n"
  bytes_push prog "test beta_fail\n  assert_eq (helper_double 10) 999\nend\n"
  bytes_push prog "test gamma_after_fail\n  assert_ne (helper_double 7) 0\n  assert_eq (helper_double 5) 10\nend\n"
  u2:UltraEnv = ultra_new
  if (ultra_compile u2 (bytes_ptr prog) (bytes_len prog)) != 1; exit 20; end
  if (ultra_test_count u2) != 3; exit 21; end
  elf2:bytes = ultra_emit_native_x86_64_test u2
  if (elf_validate_x86_64 (bytes_ptr elf2) (bytes_len elf2)) != 1; exit 22; end
  if (file_write "{mix_out_s}" {mix_out_len} (bytes_ptr elf2) (bytes_len elf2)) != 0; exit 23; end
  return 0
end
"#,
        math_src_s = math_src_s,
        math_src_len = math_src_s.len(),
        math_out_s = math_out_s,
        math_out_len = math_out_s.len(),
        mix_out_s = mix_out_s,
        mix_out_len = mix_out_s.len(),
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse v072 x86_64 test driver");
    let checked = ultra_check::check_module(module).expect("check v072 x86_64 test driver");
    let driver_bin = work_dir.join("driver");
    build_aot_executable(&checked, &[], &driver_bin).expect("build v072 x86_64 driver");
    let out = Command::new(&driver_bin).output().expect("run v072 x86_64 driver");
    assert!(
        out.status.success(),
        "v072_x86_64 driver failed rc={:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );

    let math_bytes = std::fs::read(&math_elf).expect("read std_math_test_x86_64");
    let mix_bytes = std::fs::read(&mix_elf).expect("read mix_pass_fail_x86_64");

    // 1. Structural ELF64 + test-runner `.rodata` verification for BOTH binaries.
    let sha256_k01: [u8; 8] = [0x98, 0x2f, 0x8a, 0x42, 0x91, 0x44, 0x37, 0x71];
    let mut texts: Vec<(&str, &[u8])> = Vec::new();
    for (label, bytes, expected_ro) in [
        (
            "std_math",
            math_bytes.as_slice(),
            &[
                "  PASS math_abs_i64\n",
                "  PASS math_clamp_i64\n",
                "  PASS math_min_i64\n",
                "  PASS math_max_i64\n",
                "/4 tests passed\n",
            ][..],
        ),
        (
            "mix_pass_fail",
            mix_bytes.as_slice(),
            &[
                "  PASS alpha_pass\n",
                "  FAIL beta_fail\n",
                "  PASS gamma_after_fail\n",
                "/3 tests passed\n",
                "assert_eq failed at line ",
            ][..],
        ),
    ] {
        assert_eq!(&bytes[0..5], b"\x7fELF\x02", "{label}: bad ELF64 magic/class");
        assert_eq!(u16::from_le_bytes([bytes[18], bytes[19]]), 62, "{label}: expected EM_X86_64 (62)");
        let ro_off = bytes[0x100..]
            .windows(8)
            .position(|w| w == sha256_k01)
            .unwrap_or_else(|| panic!("{label}: missing SHA256_K .rodata boundary"))
            + 0x100;
        let text = &bytes[0x100..ro_off];
        let rodata = &bytes[ro_off..];
        for needle in expected_ro {
            assert!(
                rodata.windows(needle.len()).any(|w| w == needle.as_bytes()),
                "{label}: missing test-runner rodata string {needle:?}"
            );
        }
        // Test binaries omit UPUL capsule.
        assert!(
            !bytes.windows(4).any(|w| w == b"UPUL"),
            "{label}: test binary unexpectedly embedded UPUL capsule"
        );
        texts.push((label, text));
    }

    // 2. Disassemble ENTIRE `.text` of BOTH test binaries via `llvm-mc` (0 errors, 0 invalid branch/call targets).
    let llvm_mc: Option<PathBuf> = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("llvm-mc"))
        .find(|p| p.is_file())
        .or_else(|| {
            ["/opt/homebrew/opt/llvm/bin/llvm-mc", "/usr/local/opt/llvm/bin/llvm-mc"]
                .into_iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
        })
        .or_else(|| {
            std::fs::read_dir("/opt/homebrew/Cellar/llvm").ok().and_then(|rd| {
                let mut vs: Vec<PathBuf> = rd
                    .filter_map(|e| e.ok())
                    .map(|e| e.path().join("bin/llvm-mc"))
                    .filter(|p| p.is_file())
                    .collect();
                vs.sort();
                vs.pop()
            })
        });
    if let Some(mc) = llvm_mc {
        for (label, text) in &texts {
            let hx = text.iter().map(|b| format!("0x{b:02x}")).collect::<Vec<_>>().join(" ");
            let mut child = Command::new(&mc)
                .args(["--disassemble", "--triple=x86_64-unknown-linux-gnu", "--show-encoding"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn llvm-mc");
            child.stdin.as_mut().unwrap().write_all(hx.as_bytes()).unwrap();
            let mc_out = child.wait_with_output().unwrap();
            assert!(
                mc_out.status.success() && mc_out.stderr.is_empty(),
                "{label} llvm-mc failed: {}",
                String::from_utf8_lossy(&mc_out.stderr)
            );
            let asm = String::from_utf8(mc_out.stdout).unwrap();
            let mut addr = 0usize;
            let mut addrs = HashSet::new();
            let mut tgts = Vec::new();
            for ln in asm.lines() {
                let s = ln.trim();
                let Some((_, enc)) = s.split_once("# encoding: [") else { continue };
                let nbytes = enc.split(']').next().unwrap().split(',').count();
                addrs.insert(addr);
                let body = s.split('#').next().unwrap().trim();
                let mut parts = body.split_whitespace();
                let mnem = parts.next().unwrap_or("");
                if (mnem == "callq" || mnem.starts_with('j'))
                    && !body.contains("(%rip)")
                    && let Some(arg) = parts.next()
                    && let Ok(rel) = arg.parse::<isize>()
                {
                    let tgt = (addr as isize + nbytes as isize + rel) as usize;
                    assert!(!(mnem == "callq" && tgt == 0), "{label}: callq to 0 at {addr}");
                    tgts.push(tgt);
                }
                addr += nbytes;
            }
            assert_eq!(addr, text.len(), "{label}: decoded bytes mismatch");
            assert!(tgts.iter().all(|t| addrs.contains(t)), "{label}: invalid branch/call target");
        }
    }

    // 3. Live execution on native Linux x86-64 OR via local Docker/OrbStack `linux/amd64` container.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&math_elf, &mix_elf] {
            let mut perms = std::fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(p, perms).unwrap();
        }
    }

    let run_x64 = |bin_name: &str| -> Option<std::process::Output> {
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            return Some(Command::new(work_dir.join(bin_name)).output().expect("exec linux x86_64 binary"));
        }
        // Only use Docker if a local `alpine:3.20` image is already cached (never pull from network).
        let has_img = Command::new("docker")
            .args(["image", "inspect", "alpine:3.20"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !has_img {
            return None;
        }
        let mount = format!("{}:/work:ro", work_dir.display());
        let out = Command::new("docker")
            .args(["run", "--rm", "--platform", "linux/amd64", "-v", &mount, "alpine:3.20", &format!("/work/{bin_name}")])
            .output()
            .ok()?;
        Some(out)
    };

    if let Some(m_out) = run_x64("std_math_test_x86_64") {
        let m_stdout = String::from_utf8_lossy(&m_out.stdout);
        let m_stderr = String::from_utf8_lossy(&m_out.stderr);
        assert!(
            m_out.status.success(),
            "std_math x86_64 live exec failed rc={:?} stdout={m_stdout} stderr={m_stderr}",
            m_out.status.code()
        );
        assert!(m_stdout.contains("  PASS math_abs_i64\n"), "stdout={m_stdout}");
        assert!(m_stdout.contains("  PASS math_clamp_i64\n"), "stdout={m_stdout}");
        assert!(m_stdout.contains("  PASS math_min_i64\n"), "stdout={m_stdout}");
        assert!(m_stdout.contains("  PASS math_max_i64\n"), "stdout={m_stdout}");
        assert!(m_stdout.contains("4/4 tests passed\n"), "stdout={m_stdout}");

        let f_out = run_x64("mix_pass_fail_x86_64").expect("run mix_pass_fail_x86_64");
        let f_stdout = String::from_utf8_lossy(&f_out.stdout);
        let f_stderr = String::from_utf8_lossy(&f_out.stderr);
        assert_eq!(f_out.status.code(), Some(1), "expected exit 1, stdout={f_stdout} stderr={f_stderr}");
        assert!(f_stdout.contains("  PASS alpha_pass\n"), "stdout={f_stdout}");
        assert!(f_stdout.contains("  FAIL beta_fail\n"), "stdout={f_stdout}");
        assert!(f_stdout.contains("  PASS gamma_after_fail\n"), "stdout={f_stdout}");
        assert!(f_stdout.contains("2/3 tests passed\n"), "stdout={f_stdout}");
        assert!(
            f_stderr.contains("    assert_eq failed at line ") && f_stderr.contains(": got 20 != expected 999"),
            "unexpected stderr={f_stderr}"
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn v073_ir_simplify_cse_and_strength_reduction_e2e() {
    use cranelift_object::object::{Architecture, LittleEndian as LE, Object, pe, read::pe::PeFile64};
    use std::collections::HashSet;
    use std::fmt::Write as _;
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::process::Stdio;

    let work_dir = std::env::temp_dir().join(format!("ultra_v073_simplify_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).unwrap();

    let arm64_out = work_dir.join("target_arm64");
    let x64_out = work_dir.join("target_linux_x64");
    let pe_out = work_dir.join("target_win64.exe");
    let wasm_out = work_dir.join("target.wasm");

    let driver_src = format!(
        r#"
use compiler

io main ()
  prog = bytes_new 2048
  bytes_push prog "io f_const ()\n"
  bytes_push prog "  a = (10 + 20 * 3 - 5) / 5\n"
  bytes_push prog "  b = 29 % 6\n"
  bytes_push prog "  c = (3 << 66) + ((-16) >> 66)\n"
  bytes_push prog "  d = (240 & 60) | (5 ^ 3)\n"
  bytes_push prog "  e = (5 == 5) + (5 != 5) * 10 + ((-3) < 2) * 2 + (3 <= 3) * 4 + (7 > 2) * 8 + (2 >= 9) * 16\n"
  bytes_push prog "  f = (-7) + (abs (-9)) + (!0) + (!5)\n"
  bytes_push prog "  z0 = 0\n  g = (10 / z0) + (10 % z0)\n"
  bytes_push prog "  return a + b + c + d + e + f + g\n"
  bytes_push prog "end\n"
  bytes_push prog "io f_div_edge (flag)\n"
  bytes_push prog "  m = (-9223372036854775807) - 1\n  n = -1\n"
  bytes_push prog "  if flag != 0\n    return m / n\n  end\n  return 77\nend\n"
  bytes_push prog "io f_alg (x)\n"
  bytes_push prog "  r = (x + 0) + (0 + x) + (x - 0) + (x * 1) + (1 * x) + (x / 1) + (x | 0) + (0 | x) + (x ^ 0) + (0 ^ x) + (x & (-1)) + ((-1) & x) + (x << 0) + (x >> 0)\n"
  bytes_push prog "  z = (x * 0) + (0 * x) + (x & 0) + (0 & x) + (x - x) + (x ^ x) + (x != x) + (x < x) + (x > x)\n"
  bytes_push prog "  o = (x == x) + (x <= x) + (x >= x)\n"
  bytes_push prog "  n = (0 - x) + (x * (-1))\n"
  bytes_push prog "  return r + z + o + n\n"
  bytes_push prog "end\n"
  bytes_push prog "io f_copy_mut (x, y)\n"
  bytes_push prog "  a = x\n  b = a\n  x = x + 100\n  c = b + a\n  d = x\n"
  bytes_push prog "  if y > 0\n    a = a + 5\n  end\n"
  bytes_push prog "  return c * 1000 + d * 10 + a\n"
  bytes_push prog "end\n"
  bytes_push prog "io f_lvn (x, y)\n"
  bytes_push prog "  t1 = x + y\n  t2 = y + x\n  t3 = (x + 7) + (7 + x)\n  t4 = (x << 3) + (x << 3)\n"
  bytes_push prog "  x = x + 1\n  t5 = x + y\n"
  bytes_push prog "  return t1 + t2 + t3 + t4 + t5\n"
  bytes_push prog "end\n"
  bytes_push prog "io f_pow2 (x)\n"
  bytes_push prog "  stride = 8\n  a = x * stride\n  b = 16 * x\n  c = x * 2\n"
  bytes_push prog "  return a + b + c + stride\n"
  bytes_push prog "end\n"
  bytes_push prog "io f_pow2_wrap ()\n"
  bytes_push prog "  big = 4611686018427387905\n  w = big * 2\n  return w - ((-9223372036854775807) - 1)\n"
  bytes_push prog "end\n"
  bytes_push prog "io f_br (x)\n"
  bytes_push prog "  acc = 0\n  if 1 == 1\n    acc = x + 10\n  else\n    acc = x + 999\n  end\n"
  bytes_push prog "  if 2 == 3\n    acc = acc + 777\n  else\n    acc = acc + 5\n  end\n"
  bytes_push prog "  return acc\n"
  bytes_push prog "end\n"
  bytes_push prog "io main ()\n"
  bytes_push prog "  r = (f_const) + (f_alg 7) + (f_alg (-4)) + (f_copy_mut 3 1) + (f_copy_mut 3 0) + (f_lvn 5 9) + (f_pow2 5) + (f_pow2 (-5)) + (f_pow2_wrap) + (f_br 4)\n"
  bytes_push prog "  print_i64 r\n  return 0\n"
  bytes_push prog "end\n"

  # 1. Verify exact optimizer counters fire across all categories
  st = array i64 8
  if (ultra_opt_simplify_stats (bytes_ptr prog) (bytes_len prog) st) != 1; exit 10; end
  if st[0] < 10; exit 11; end
  if st[1] < 15; exit 12; end
  if st[2] < 3; exit 13; end
  if st[3] < 1; exit 14; end
  if st[4] < 3; exit 15; end
  if st[5] < 2; exit 16; end
  if st[6] < 10; exit 17; end

  # 2. Compile & inspect IR invariants directly
  u:UltraEnv = ultra_new
  if (ultra_compile u (bytes_ptr prog) (bytes_len prog)) != 1; exit 20; end
  cv:vec = u.code
  fpc:vec = u.fn_pc
  fepc:vec = u.fn_end_pc

  # f_pow2 must have 0 OP_MUL (5) and >= 3 OP_SHL (17)
  fid_p2 = map_get_i64 u.fn_map "f_pow2" 6 (-1)
  if fid_p2 < 0; exit 21; end
  p2_mul = 0; p2_shl = 0
  pc = fpc[fid_p2]; epc = fepc[fid_p2]
  while pc < epc
    if cv[pc] == 5; p2_mul += 1; end
    if cv[pc] == 17; p2_shl += 1; end
    pc += 4
  end
  if p2_mul != 0 || p2_shl < 3; exit 22; end

  # f_br must have 0 OP_JZ (27) after constant branch folding + compaction
  fid_br = map_get_i64 u.fn_map "f_br" 4 (-1)
  if fid_br < 0; exit 23; end
  br_jz = 0
  pc = fpc[fid_br]; epc = fepc[fid_br]
  while pc < epc
    if cv[pc] == 27; br_jz += 1; end
    pc += 4
  end
  if br_jz != 0; exit 24; end

  # f_alg must have 0 OP_MUL (5)
  fid_alg = map_get_i64 u.fn_map "f_alg" 5 (-1)
  if fid_alg < 0; exit 25; end
  alg_mul = 0
  pc = fpc[fid_alg]; epc = fepc[fid_alg]
  while pc < epc
    if cv[pc] == 5; alg_mul += 1; end
    pc += 4
  end
  if alg_mul != 0; exit 26; end

  # 3. Verify exact VM execution of every single function
  if (ultra_call0 u "f_const" 7) != 98; exit 30; end
  if (ultra_call1 u "f_div_edge" 10 0) != 77; exit 29; end
  if (ultra_call1 u "f_alg" 5 7) != 87; exit 31; end
  if (ultra_call1 u "f_alg" 5 (-4)) != (-45); exit 32; end
  if (ultra_call2 u "f_copy_mut" 10 3 1) != 7038; exit 33; end
  if (ultra_call2 u "f_copy_mut" 10 3 0) != 7033; exit 34; end
  if (ultra_call2 u "f_lvn" 5 5 9) != 147; exit 35; end
  if (ultra_call1 u "f_pow2" 6 5) != 138; exit 36; end
  if (ultra_call1 u "f_pow2" 6 (-5)) != (-122); exit 37; end
  if (ultra_call0 u "f_pow2_wrap" 11) != 2; exit 38; end
  if (ultra_call1 u "f_br" 4 4) != 19; exit 39; end

  # 4. Emit macOS ARM64, Linux x86-64 ELF64, Windows x86-64 PE32+, and WASM 1.0!
  if (ultra_build_native_arm64 u "{arm}" {arm_len}) != 1; exit 40; end
  if (ultra_build_native_x86_64 u "{x64}" {x64_len}) != 1; exit 41; end
  if (ultra_build_native_pe_x86_64 u "{pe}" {pe_len}) != 1; exit 42; end
  if (ultra_build_native_wasm u "{wsm}" {wsm_len}) != 1; exit 43; end
  return 0
end
"#,
        arm = arm64_out.display(),
        arm_len = arm64_out.to_str().unwrap().len(),
        x64 = x64_out.display(),
        x64_len = x64_out.to_str().unwrap().len(),
        pe = pe_out.display(),
        pe_len = pe_out.to_str().unwrap().len(),
        wsm = wasm_out.display(),
        wsm_len = wasm_out.to_str().unwrap().len(),
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse v073 simplify driver");
    let checked = ultra_check::check_module(module).expect("check v073 simplify driver");
    let driver_exe = work_dir.join("driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build v073 driver AOT");
    let drv_out = Command::new(&driver_exe).output().expect("run v073 driver");
    assert!(
        drv_out.status.success(),
        "v073 driver failed rc={:?} stdout={} stderr={}",
        drv_out.status.code(),
        String::from_utf8_lossy(&drv_out.stdout),
        String::from_utf8_lossy(&drv_out.stderr),
    );

    // Expected combined sum: 98 + 87 + (-45) + 7038 + 7033 + 147 + 138 + (-122) + 2 + 19 = 14395
    let expected_sum = "14395\n";

    // A. Execute native macOS ARM64 binary directly on host!
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let out = Command::new(&arm64_out).output().expect("exec target_arm64");
        assert!(out.status.success(), "arm64 exec failed: {:?}", out.status.code());
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected_sum);
    }

    // B. Validate Linux x86-64 ELF64 + Win64 PE32+ via object & llvm-mc!
    let x64_bytes = std::fs::read(&x64_out).expect("read linux x64");
    assert_eq!(&x64_bytes[0..4], b"\x7fELF");
    let pe_bytes = std::fs::read(&pe_out).expect("read win64 pe");
    let pe = PeFile64::parse(pe_bytes.as_slice()).expect("parse win64 pe");
    assert_eq!(pe.architecture(), Architecture::X86_64);
    assert_eq!(pe.nt_headers().signature.get(LE), pe::IMAGE_NT_SIGNATURE);

    let llvm_mc: Option<PathBuf> = [
        "/opt/homebrew/opt/llvm/bin/llvm-mc",
        "/usr/local/opt/llvm/bin/llvm-mc",
        "/usr/bin/llvm-mc",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file());
    if let Some(mc) = llvm_mc {
        let text_hdr = pe.section_table().iter().find(|s| s.raw_name() == b".text").unwrap();
        let tv = text_hdr.virtual_size.get(LE) as usize;
        let to = text_hdr.pointer_to_raw_data.get(LE) as usize;
        let pe_text = &pe_bytes[to..to + tv];
        let mut hx = String::with_capacity(pe_text.len() * 5);
        for (i, &b) in pe_text.iter().enumerate() {
            if i > 0 { hx.push(' '); }
            let _ = write!(hx, "0x{b:02x}");
        }
        let mut ch = Command::new(&mc)
            .args(["--disassemble", "--triple=x86_64-pc-windows-msvc", "--show-encoding"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap();
        ch.stdin.as_mut().unwrap().write_all(hx.as_bytes()).unwrap();
        let out = ch.wait_with_output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "PE llvm-mc failed");
        let mut addr = 0usize;
        let mut addrs = HashSet::new();
        for ln in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some((_, enc)) = ln.trim().split_once("# encoding: [") {
                addrs.insert(addr);
                addr += enc.split(']').next().unwrap().split(',').count();
            }
        }
        assert_eq!(addr, pe_text.len());
    }

    // C. Execute WebAssembly 1.0 module LIVE in `bun` (if available) + verify WASM magic!
    let wasm_bytes = std::fs::read(&wasm_out).expect("read wasm");
    assert_eq!(&wasm_bytes[0..4], b"\x00asm");
    if let Ok(st) = Command::new("bun").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status()
        && st.success()
    {
        let js = format!(
            "const b=await Bun.file({:?}).arrayBuffer();const m=await WebAssembly.instantiate(b);const e=m.instance.exports;\
             const r=e.f_const()+e.f_alg(7n)+e.f_alg(-4n)+e.f_copy_mut(3n,1n)+e.f_copy_mut(3n,0n)+e.f_lvn(5n,9n)+e.f_pow2(5n)+e.f_pow2(-5n)+e.f_pow2_wrap()+e.f_br(4n);\
             console.log(r.toString());",
            wasm_out.to_str().unwrap()
        );
        let bout = Command::new("bun").args(["-e", &js]).output().expect("run bun wasm");
        assert!(bout.status.success(), "bun wasm failed: {}", String::from_utf8_lossy(&bout.stderr));
        assert_eq!(String::from_utf8_lossy(&bout.stdout), expected_sum);
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn v074_zero_cc_syscall_tcp_http_server_e2e() {
    use std::io::Write;
    use std::process::Stdio;

    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let ultrac_dir = repo_root.join("examples/ultrac");
    let std_dir = repo_root.join("lib");
    let work_dir = std::env::temp_dir().join(format!("ultra_v074_tcp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).unwrap();

    // 1. Bootstrap zero-`cc` `ultrac_native_s3` (S1 -> S2 -> S3 with PATH="" and S2 == S3!)
    let s1_exe = work_dir.join("ultrac_s1");
    let nat_s2 = work_dir.join("ultrac_nat_s2");
    let nat_s3 = work_dir.join("ultrac_nat_s3");
    let schema_src = std::fs::read_to_string(ultrac_dir.join("schema.ultra")).unwrap();
    let main_src = std::fs::read_to_string(ultrac_dir.join("main.ultra")).unwrap();
    let module = ultra_ir::parse_module(&format!("{schema_src}\n{main_src}")).unwrap();
    let checked = ultra_check::check_module(module).unwrap();
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac_s1");

    let p_s2 = Command::new(&s1_exe)
        .args([
            "build", "--native", ultrac_dir.to_str().unwrap(),
            "-o", nat_s2.to_str().unwrap(),
            "--lib-dir", std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_s1 build --native");
    assert!(p_s2.status.success(), "s1->s2 failed: {}", String::from_utf8_lossy(&p_s2.stderr));

    let p_s3 = Command::new(&nat_s2)
        .env_clear()
        .env("PATH", "")
        .args([
            "build", "--native", ultrac_dir.to_str().unwrap(),
            "-o", nat_s3.to_str().unwrap(),
            "--lib-dir", std_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_nat_s2 build --native");
    assert!(p_s3.status.success(), "s2->s3 failed: {}", String::from_utf8_lossy(&p_s3.stderr));
    assert_eq!(std::fs::read(&nat_s2).unwrap(), std::fs::read(&nat_s3).unwrap(), "S2 != S3");

    // 2. Write pure-UltraLang HTTP/1.1 server (`std/net/http` + direct-syscall TCP builtins)
    //    and pure-UltraLang TCP/HTTP client (`tcp_connect`/`tcp_write`/`tcp_read`/`tcp_close`).
    let srv_src_path = work_dir.join("http_server.ultra");
    let cli_src_path = work_dir.join("http_client.ultra");
    std::fs::write(
        &srv_src_path,
        r#"use web/http

io main ()
  if (arg_count) < 1; return 2; end
  port = parse_i64 (arg_ptr 0) (arg_len 0)
  lfd = tcp_listen port
  if lfd < 0; return 10; end
  io_write 1 "READY\n" 6

  req = bytes_new 4096
  extra = bytes_new 256
  resp = bytes_new 4096
  hv = vec_new 2
  msg:HttpMsg = http_msg_new
  running = 1

  while running != 0
    cfd = tcp_accept lfd
    if cfd < 0; break; end
    bytes_clear req
    http_msg_reset msg
    parsed = HTTP_INCOMPLETE
    while parsed == (HTTP_INCOMPLETE)
      n = tcp_read cfd req 4096
      if n <= 0; break; end
      parsed = http_parse_req (bytes_ptr req) (bytes_len req) msg
    end
    if parsed > 0
      bp = bytes_ptr req
      mp = bp + msg.method_off
      ml = msg.method_len
      pp = bp + msg.path_off
      pl = msg.path_len
      bytes_clear extra
      http_write_header extra "X-Powered-By" 12 "UltraLang-ZeroCC" 16
      http_write_header extra "Connection" 10 "close" 5
      if (http_header_get msg bp "X-Client" 8 hv) != 0
        http_write_header extra "X-Seen-Client" 13 (bp + (vec_get hv 0)) (vec_get hv 1)
      end
      if (str_eq mp ml "GET" 3) != 0 && (str_eq pp pl "/hello" 6) != 0
        http_write_resp resp 200 "OK" 2 (bytes_ptr extra) (bytes_len extra) "hello zero-cc tcp" 17
      elif (str_eq mp ml "POST" 4) != 0 && (str_eq pp pl "/echo" 5) != 0
        http_write_resp resp 200 "OK" 2 (bytes_ptr extra) (bytes_len extra) (bp + msg.body_off) msg.body_len
      elif (str_eq mp ml "GET" 3) != 0 && (str_eq pp pl "/quit" 5) != 0
        http_write_resp resp 200 "OK" 2 (bytes_ptr extra) (bytes_len extra) "bye" 3
        running = 0
      else
        http_write_resp resp 404 "Not Found" 9 (bytes_ptr extra) (bytes_len extra) "not found" 9
      end
      tcp_write cfd resp
    else
      dbg = bytes_new 128
      bytes_push dbg "SRV_ERR parsed=" 15
      bytes_push_i64 dbg parsed
      bytes_push dbg " req_len=" 9
      bytes_push_i64 dbg (bytes_len req)
      bytes_push_u8 dbg ':'
      bytes_append dbg req
      bytes_push_u8 dbg 10
      io_write 2 (bytes_ptr dbg) (bytes_len dbg)
    end
    tcp_close cfd
  end

  if (tcp_close lfd) != 0; return 11; end
  return 0
end
"#,
    )
    .unwrap();

    std::fs::write(
        &cli_src_path,
        r#"use web/http

io main ()
  if (arg_count) < 3; return 2; end
  port = parse_i64 (arg_ptr 0) (arg_len 0)
  mp = arg_ptr 1; ml = arg_len 1
  pp = arg_ptr 2; pl = arg_len 2
  bp = 0; bl = 0
  if (arg_count) >= 4
    bp = arg_ptr 3; bl = arg_len 3
  end
  fd = tcp_connect 0x7F000001 port
  if fd < 0; return 11; end
  hdrs = bytes_new 128
  http_write_header hdrs "X-Client" 8 "ultralang-tcp" 13
  http_write_header hdrs "Connection" 10 "close" 5
  req = bytes_new 1024
  if (http_write_req req mp ml pp pl "127.0.0.1" 9 (bytes_ptr hdrs) (bytes_len hdrs) bp bl) != 1
    tcp_close fd
    return 12
  end
  if (tcp_write fd req) != (bytes_len req)
    tcp_close fd
    return 13
  end
  resp = bytes_new 4096
  while 1 == 1
    n = tcp_read fd resp 4096
    if n <= 0; break; end
  end
  if (tcp_close fd) != 0; return 14; end
  msg:HttpMsg = http_msg_new
  if (http_parse_resp (bytes_ptr resp) (bytes_len resp) msg) <= 0
    io_write 2 "RESP_LEN=" 9
    dbg = bytes_new 64
    bytes_push_i64 dbg (bytes_len resp)
    bytes_push_u8 dbg ':'
    bytes_append dbg resp
    bytes_push_u8 dbg 10
    io_write 2 (bytes_ptr dbg) (bytes_len dbg)
    return 15
  end
  rp = bytes_ptr resp
  hv = vec_new 2
  out = bytes_new 256
  bytes_push_i64 out msg.status_code
  bytes_push_u8 out '|'
  if (http_header_get msg rp "X-Powered-By" 12 hv) != 0
    bytes_push out (rp + (vec_get hv 0)) (vec_get hv 1)
  end
  bytes_push_u8 out '|'
  if (http_header_get msg rp "X-Seen-Client" 13 hv) != 0
    bytes_push out (rp + (vec_get hv 0)) (vec_get hv 1)
  end
  bytes_push_u8 out '|'
  if msg.body_len > 0
    bytes_push out (rp + msg.body_off) msg.body_len
  end
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#,
    )
    .unwrap();

    // 3. Compile server & client to macOS ARM64, Linux ARM64, and Linux x86-64 using `ultrac_native_s3` (`env -i PATH=""`)!
    let srv_mac = work_dir.join("http_server_macos_arm64");
    let cli_mac = work_dir.join("http_client_macos_arm64");
    let srv_la64 = work_dir.join("http_server_linux_arm64");
    let cli_la64 = work_dir.join("http_client_linux_arm64");
    let srv_lx64 = work_dir.join("http_server_linux_x64");
    let cli_lx64 = work_dir.join("http_client_linux_x64");

    let build_target = |src: &std::path::Path, out: &std::path::Path, extra: &[&str]| {
        let mut cmd = Command::new(&nat_s3);
        cmd.env_clear().env("PATH", "").args(["build", "--native"]);
        cmd.args(extra);
        cmd.args([
            src.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--lib-dir",
            std_dir.to_str().unwrap(),
        ]);
        let res = cmd.output().expect("run ultrac_native_s3 build --native");
        assert!(
            res.status.success(),
            "zero-cc build failed for {:?}: stdout={} stderr={}",
            out.file_name().unwrap(),
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr),
        );
    };

    build_target(&srv_src_path, &srv_mac, &[]);
    build_target(&cli_src_path, &cli_mac, &[]);
    build_target(&srv_src_path, &srv_la64, &["--os", "linux"]);
    build_target(&cli_src_path, &cli_la64, &["--os", "linux"]);
    build_target(&srv_src_path, &srv_lx64, &["--arch", "x86_64", "--os", "linux"]);
    build_target(&cli_src_path, &cli_lx64, &["--arch", "x86_64", "--os", "linux"]);

    // 4. Verify `nm -u` is 100% EMPTY (ZERO libc, ZERO dynamic imports) and `codesign -v` valid!
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    for bin in [&srv_mac, &cli_mac] {
        let nm = Command::new("nm").args(["-u", bin.to_str().unwrap()]).output().expect("nm -u");
        assert!(
            nm.status.success() && nm.stdout.is_empty(),
            "expected ZERO undefined symbols in {:?}, got: {}",
            bin.file_name().unwrap(),
            String::from_utf8_lossy(&nm.stdout)
        );
        let cs = Command::new("codesign")
            .args(["-v", "--verbose=2", bin.to_str().unwrap()])
            .output()
            .expect("codesign -v");
        let cs_msg = String::from_utf8_lossy(&cs.stderr);
        assert!(
            cs.status.success() && cs_msg.contains("valid on disk"),
            "codesign -v failed on {:?}: {}",
            bin.file_name().unwrap(),
            cs_msg
        );
    }

    // 5. LIVE host TCP/HTTP/1.1 proof: zero-cc UltraLang server + zero-cc client + Rust TcpStream!
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
    ))]
    {
        use std::io::{BufRead, BufReader, Read};
        use std::net::{TcpListener, TcpStream};
        use std::time::Duration;
        let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let port_s = port.to_string();

        let mut srv = Command::new(&srv_mac)
            .env_clear()
            .arg(&port_s)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn zero-cc http_server");
        let mut ready = String::new();
        BufReader::new(srv.stdout.take().unwrap())
            .read_line(&mut ready)
            .expect("read READY line");
        assert_eq!(ready, "READY\n", "server did not emit READY");

        // 5a. Pure-UltraLang zero-cc client: GET /hello
        let c1 = Command::new(&cli_mac)
            .env_clear()
            .args([&port_s, "GET", "/hello"])
            .output()
            .expect("run zero-cc client GET /hello");
        if !c1.status.success() {
            let _ = srv.kill();
            let srv_out = srv.wait_with_output().unwrap();
            panic!(
                "client GET /hello failed rc={:?} cli_stderr={} srv_stderr={}",
                c1.status.code(),
                String::from_utf8_lossy(&c1.stderr),
                String::from_utf8_lossy(&srv_out.stderr),
            );
        }
        assert_eq!(
            String::from_utf8_lossy(&c1.stdout),
            "200|UltraLang-ZeroCC|ultralang-tcp|hello zero-cc tcp\n"
        );

        // 5b. Pure-UltraLang zero-cc client: POST /echo
        let c2 = Command::new(&cli_mac)
            .env_clear()
            .args([&port_s, "POST", "/echo", "zero-cc-syscall-tcp-payload!"])
            .output()
            .expect("run zero-cc client POST /echo");
        assert!(c2.status.success(), "client POST /echo failed rc={:?}", c2.status.code());
        assert_eq!(
            String::from_utf8_lossy(&c2.stdout),
            "200|UltraLang-ZeroCC|ultralang-tcp|zero-cc-syscall-tcp-payload!\n"
        );

        // 5c. Rust std::net::TcpStream: GET /hello, POST /echo, GET /quit
        let rust_http = |req_str: &str| -> String {
            let mut st = TcpStream::connect(("127.0.0.1", port)).expect("rust tcp connect");
            st.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            st.write_all(req_str.as_bytes()).unwrap();
            let mut resp = String::new();
            st.read_to_string(&mut resp).unwrap();
            resp
        };
        let r_hello = rust_http("GET /hello HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Client: rust-tcp\r\nConnection: close\r\n\r\n");
        assert!(r_hello.starts_with("HTTP/1.1 200 OK\r\n"), "r_hello={r_hello:?}");
        assert!(r_hello.contains("X-Powered-By: UltraLang-ZeroCC\r\n"));
        assert!(r_hello.contains("X-Seen-Client: rust-tcp\r\n"));
        assert!(r_hello.ends_with("\r\n\r\nhello zero-cc tcp"));

        let r_echo = rust_http("POST /echo HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 11\r\nConnection: close\r\n\r\nrust->ultra");
        assert!(r_echo.starts_with("HTTP/1.1 200 OK\r\n"), "r_echo={r_echo:?}");
        assert!(r_echo.ends_with("\r\n\r\nrust->ultra"));

        let r_quit = rust_http("GET /quit HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        assert!(r_quit.starts_with("HTTP/1.1 200 OK\r\n") && r_quit.ends_with("\r\n\r\nbye"));

        let srv_st = srv.wait().expect("wait http_server");
        assert!(srv_st.success(), "http_server exited non-zero: {:?}", srv_st.code());
    }

    // 6. Validate Linux ARM64 ELF64 (`elf_validate_arm64 == 1`) & Linux x86-64 ELF64 (`elf_validate_x86_64 == 1`)!
    let val_src = work_dir.join("validate_elfs.ultra");
    let val_exe = work_dir.join("validate_elfs");
    std::fs::write(
        &val_src,
        format!(
            "use binfmt/elf\nuse binfmt/x86_64\nio main ()\n  a1 = file_read \"{}\"\n  a2 = file_read \"{}\"\n  x1 = file_read \"{}\"\n  x2 = file_read \"{}\"\n  if (elf_validate_arm64 (bytes_ptr a1) (bytes_len a1)) != 1; return 1; end\n  if (elf_validate_arm64 (bytes_ptr a2) (bytes_len a2)) != 1; return 2; end\n  if (elf_validate_x86_64 (bytes_ptr x1) (bytes_len x1)) != 1; return 3; end\n  if (elf_validate_x86_64 (bytes_ptr x2) (bytes_len x2)) != 1; return 4; end\n  return 0\nend\n",
            srv_la64.display(),
            cli_la64.display(),
            srv_lx64.display(),
            cli_lx64.display(),
        ),
    )
    .unwrap();
    build_target(&val_src, &val_exe, &[]);
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let vr = Command::new(&val_exe).output().expect("run validate_elfs");
        assert!(vr.status.success(), "ELF64 validation failed rc={:?}", vr.status.code());
    }

    // 7. Disassemble Linux x86-64 `.text` via `llvm-mc` verifying 0 errors!
    let llvm_mc: Option<std::path::PathBuf> = [
        "/opt/homebrew/opt/llvm/bin/llvm-mc",
        "/usr/local/opt/llvm/bin/llvm-mc",
        "/usr/bin/llvm-mc",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .find(|p| p.is_file());
    if let Some(llvm_mc) = llvm_mc {
        let sha256_k0 = 0x428a_2f98u32.to_le_bytes();
        for (label, path) in [("srv_x64", &srv_lx64), ("cli_x64", &cli_lx64)] {
            let buf = std::fs::read(path).unwrap();
            // `std/net/http/errors.ultra` defines `const HTTP_HEX_UPPER` (16 i64s = 128 B) immediately before `SHA256_K`!
            let k_pos = buf
                .windows(4)
                .position(|w| w == sha256_k0)
                .expect("find SHA256_K[0] in x86-64 ELF64");
            let ro_off = k_pos - 128;
            let text = &buf[0x100..ro_off];
            assert!(!text.is_empty() && (text.len() & 15) == 0, "{label} text_len={}", text.len());
            let hex_in: String = text.iter().map(|b| format!("0x{b:02x}")).collect::<Vec<_>>().join(" ");
            let mut ch = Command::new(&llvm_mc)
                .args(["--disassemble", "--triple=x86_64-unknown-linux-gnu"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn llvm-mc");
            ch.stdin.as_mut().unwrap().write_all(hex_in.as_bytes()).unwrap();
            let out = ch.wait_with_output().expect("wait llvm-mc");
            assert!(
                out.status.success() && out.stderr.is_empty(),
                "llvm-mc failed on {label}: rc={:?} stderr={}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr),
            );
            let dis = String::from_utf8_lossy(&out.stdout);
            assert!(dis.contains("syscall") && dis.contains("bswapl") && dis.contains("retq"));
            eprintln!("[v074] llvm-mc verified {label} ({} B .text, 0 errors)", text.len());
        }
    }

    // 8. LIVE Linux x86-64 AND Linux ARM64 Docker proof (`alpine:3.20`, ZERO libc, ZERO sleep)!
    let mount_arg = format!("{}:/work:ro", work_dir.display());
    for (plat, srv_name, cli_name, port, tag) in [
        ("linux/amd64", "http_server_linux_x64", "http_client_linux_x64", 18974, "linux-x86_64"),
        ("linux/arm64", "http_server_linux_arm64", "http_client_linux_arm64", 18975, "linux-arm64"),
    ] {
        let probe_dk = Command::new("docker")
            .args(["run", "--rm", "--pull=never", "--platform", plat, "alpine:3.20", "true"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if let Ok(st) = probe_dk
            && st.success()
        {
            let sh_script = format!(
                "set -e; mkfifo /tmp/r; /work/{srv_name} {port} > /tmp/r & SPID=$!; read line < /tmp/r; test \"$line\" = READY; \
                 /work/{cli_name} {port} GET /hello; \
                 /work/{cli_name} {port} POST /echo 'hello-{tag}'; \
                 /work/{cli_name} {port} GET /quit; \
                 wait $SPID"
            );
            let dk = Command::new("docker")
                .args([
                    "run", "--rm", "--pull=never", "--platform", plat,
                    "-v", &mount_arg,
                    "alpine:3.20", "/bin/sh", "-c", &sh_script,
                ])
                .output()
                .expect("run docker alpine live tcp test");
            let dk_out = String::from_utf8_lossy(&dk.stdout);
            let dk_err = String::from_utf8_lossy(&dk.stderr);
            assert!(
                dk.status.success(),
                "docker {plat} live TCP/HTTP test failed: rc={:?}\nstdout={dk_out}\nstderr={dk_err}",
                dk.status.code(),
            );
            let expected = format!(
                "200|UltraLang-ZeroCC|ultralang-tcp|hello zero-cc tcp\n\
                 200|UltraLang-ZeroCC|ultralang-tcp|hello-{tag}\n\
                 200|UltraLang-ZeroCC|ultralang-tcp|bye\n"
            );
            assert_eq!(dk_out, expected, "docker {plat} HTTP/1.1 output mismatch");
            eprintln!("[v074] LIVE Docker {plat} (alpine:3.20) TCP/HTTP/1.1 round-trip PASSED!");
        } else {
            eprintln!("[v074] Docker {plat} alpine:3.20 not available on host, skipped live container run");
        }
    }
    let _ = std::fs::remove_dir_all(&work_dir);
}



