use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const PULL_STD_SRC: &str = include_str!("../../../lib/std/pull.ultra");
const BLAKE3_STD_SRC: &str = include_str!("../../../lib/crypto/blake3.ultra");

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)
        .expect("stat emitted binary")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).expect("chmod +x emitted binary");
}

fn unique_tmp(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_pull_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

#[test]
fn std_pull_zero_cc_macho_embedded_and_trailer_e2e() {
    // 0. Verify standalone `std/pull.ultra` parses as 100% pure UltraLang (`ext:0`)
    //    with >= 6 native inline unit tests and passes full static checking.
    let pull_mod = ultra_ir::parse_module(PULL_STD_SRC).expect("parse std/pull.ultra");
    assert!(
        pull_mod.externs.is_empty(),
        "std/pull.ultra must remain 100% pure UltraLang (ext:0)"
    );
    assert!(
        pull_mod.tests.len() >= 6,
        "std/pull.ultra must contain >= 6 inline tests (found {})",
        pull_mod.tests.len()
    );
    ultra_check::check_module(pull_mod).expect("check std/pull.ultra");

    let work_dir = unique_tmp("macho");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let src_in_path = work_dir.join("blake3.ultra");
    let macho_emb_path = work_dir.join("hello_embedded.macho");
    let macho_tr_path = work_dir.join("hello_trailer.macho");
    let out_emb_src_path = work_dir.join("extracted_embedded.ultra");
    let out_tr_src_path = work_dir.join("extracted_trailer.ultra");
    let out_emb_hex_path = work_dir.join("extracted_embedded.hex");
    let out_tr_hex_path = work_dir.join("extracted_trailer.hex");
    let out_ref_hex_path = work_dir.join("ref_blake3.hex");
    let driver_exe = work_dir.join("pull_macho_driver");

    std::fs::write(&src_in_path, BLAKE3_STD_SRC.as_bytes()).expect("write std/blake3.ultra");

    let p_src = src_in_path.to_str().expect("utf8 path");
    let p_emb = macho_emb_path.to_str().expect("utf8 path");
    let p_tr = macho_tr_path.to_str().expect("utf8 path");
    let p_emb_src = out_emb_src_path.to_str().expect("utf8 path");
    let p_tr_src = out_tr_src_path.to_str().expect("utf8 path");
    let p_emb_hex = out_emb_hex_path.to_str().expect("utf8 path");
    let p_tr_hex = out_tr_hex_path.to_str().expect("utf8 path");
    let p_ref_hex = out_ref_hex_path.to_str().expect("utf8 path");

    // Pure-UltraLang driver combining `std/macho` + `std/pull` (ext:0, ZERO cc/ld/codesign):
    //   - Reads real `std/blake3.ultra` (~6 KB, 6 BLAKE3 chunks).
    //   - Builds a zero-`cc` signed ARM64 Mach-O executable with the UPUL capsule embedded
    //     directly inside `__TEXT/__const` (`data_buf`), covered by inline SHA-256 signature.
    //   - Also builds a zero-`cc` Mach-O executable with the UPUL capsule appended as a trailer.
    //   - Extracts & verifies both with `std/pull.ultra` (`pull_extract_capsule` +
    //     `pull_capsule_hash_hex`) and writes recovered sources + BLAKE3 hex digests.
    let driver_src = format!(
        r#"use binfmt/macho
{PULL_STD_SRC}

io main ()
  src = file_read "{p_src}" {p_src_len}
  if src == 0 || (bytes_len src) <= 0
    return 1
  end

  ref_hex = blake3_bytes_hex src
  if (file_write "{p_ref_hex}" {p_ref_hex_len} (bytes_ptr ref_hex) (bytes_len ref_hex)) != 0
    return 2
  end

  # Pack UPUL capsule for real `std/blake3.ultra`
  cap = bytes_new 8192
  cap_len = pull_pack_capsule (bytes_ptr src) (bytes_len src) cap
  if cap_len != (60 + (bytes_len src))
    return 3
  end

  # Assemble ARM64 machine code: write("hello from zero-cc pull macho\n", 30); exit(42)
  code = bytes_new 64
  adr_off = arm64_emit_write_stdout code 0 30
  arm64_emit_exit code 42
  arm64_patch_adr code adr_off (bytes_len code)

  # Mode A: Embed UPUL capsule inside Mach-O `__TEXT/__const` (`data_buf`)
  data_emb = bytes_new 8192
  bytes_push data_emb "hello from zero-cc pull macho\n" 30
  bytes_push data_emb cap

  exe_emb = bytes_new 40000
  sz_emb = macho_build_arm64_exe code data_emb exe_emb
  if sz_emb <= 0
    return 4
  end
  if (file_write "{p_emb}" {p_emb_len} (bytes_ptr exe_emb) sz_emb) != 0
    return 5
  end

  # Extract from Mach-O `__TEXT/__const` (exercises linear scan + BLAKE3 verification)
  rec_emb = bytes_new 8192
  if (pull_extract_capsule (bytes_ptr exe_emb) sz_emb rec_emb) != 1
    return 6
  end
  hex_emb = bytes_new 64
  if (pull_capsule_hash_hex (bytes_ptr exe_emb) sz_emb hex_emb) != 1
    return 7
  end
  if (file_write "{p_emb_src}" {p_emb_src_len} (bytes_ptr rec_emb) (bytes_len rec_emb)) != 0
    return 8
  end
  if (file_write "{p_emb_hex}" {p_emb_hex_len} (bytes_ptr hex_emb) (bytes_len hex_emb)) != 0
    return 9
  end

  # Mode B: Append UPUL capsule as O(1) trailer onto a zero-`cc` Mach-O binary
  data_plain = bytes_new 64
  bytes_push data_plain "hello from zero-cc pull macho\n" 30
  exe_plain = bytes_new 24000
  sz_plain = macho_build_arm64_exe code data_plain exe_plain
  if sz_plain <= 0
    return 10
  end

  exe_tr = bytes_new 32000
  sz_tr = pull_append_capsule (bytes_ptr exe_plain) sz_plain (bytes_ptr src) (bytes_len src) exe_tr
  if sz_tr != (sz_plain + cap_len)
    return 11
  end
  if (file_write "{p_tr}" {p_tr_len} (bytes_ptr exe_tr) sz_tr) != 0
    return 12
  end

  # Extract from O(1) UPUL trailer
  rec_tr = bytes_new 8192
  if (pull_extract_capsule (bytes_ptr exe_tr) sz_tr rec_tr) != 1
    return 13
  end
  hex_tr = bytes_new 64
  if (pull_capsule_hash_hex (bytes_ptr exe_tr) sz_tr hex_tr) != 1
    return 14
  end
  if (file_write "{p_tr_src}" {p_tr_src_len} (bytes_ptr rec_tr) (bytes_len rec_tr)) != 0
    return 15
  end
  if (file_write "{p_tr_hex}" {p_tr_hex_len} (bytes_ptr hex_tr) (bytes_len hex_tr)) != 0
    return 16
  end

  io_write 1 "OK\n" 3
  return 0
"#,
        p_src_len = p_src.len(),
        p_ref_hex_len = p_ref_hex.len(),
        p_emb_len = p_emb.len(),
        p_emb_src_len = p_emb_src.len(),
        p_emb_hex_len = p_emb_hex.len(),
        p_tr_len = p_tr.len(),
        p_tr_src_len = p_tr_src.len(),
        p_tr_hex_len = p_tr_hex.len(),
    );

    let driver_mod = ultra_ir::parse_module(&driver_src).expect("parse pull+macho driver");
    assert!(
        driver_mod.externs.is_empty(),
        "combined std/macho + std/pull driver must have ext:0"
    );
    let driver_checked = ultra_check::check_module(driver_mod).expect("check pull+macho driver");
    build_aot_executable(&driver_checked, &[], &driver_exe).expect("build pull+macho driver");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run pull+macho driver");
    assert!(
        run.status.success() && run.stdout == b"OK\n",
        "pull+macho driver failed (exit={:?}): stdout={:?} stderr={}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    // 1. Verify 100% byte-for-byte source equality & BLAKE3 hex parity for BOTH modes!
    let rec_emb = std::fs::read(&out_emb_src_path).expect("read embedded extracted source");
    let rec_tr = std::fs::read(&out_tr_src_path).expect("read trailer extracted source");
    let hex_emb = std::fs::read_to_string(&out_emb_hex_path).expect("read embedded hex");
    let hex_tr = std::fs::read_to_string(&out_tr_hex_path).expect("read trailer hex");
    let ref_hex = std::fs::read_to_string(&out_ref_hex_path).expect("read ref hex");

    assert_eq!(
        rec_emb.as_slice(),
        BLAKE3_STD_SRC.as_bytes(),
        "__TEXT/__const embedded UPUL extraction must recover std/blake3.ultra byte-for-byte"
    );
    assert_eq!(
        rec_tr.as_slice(),
        BLAKE3_STD_SRC.as_bytes(),
        "UPUL trailer extraction must recover std/blake3.ultra byte-for-byte"
    );
    assert_eq!(hex_emb.len(), 64);
    assert_eq!(hex_emb, ref_hex, "embedded UPUL BLAKE3 hex mismatch");
    assert_eq!(hex_tr, ref_hex, "trailer UPUL BLAKE3 hex mismatch");

    let emb_bin = std::fs::read(&macho_emb_path).expect("read embedded Mach-O");
    let tr_bin = std::fs::read(&macho_tr_path).expect("read trailer Mach-O");
    assert_eq!(&emb_bin[0..4], &0xfeed_facfu32.to_le_bytes());
    assert_eq!(&tr_bin[0..4], &0xfeed_facfu32.to_le_bytes());
    eprintln!(
        "[std/pull macho e2e] embedded={}B trailer={}B src={}B blake3={}",
        emb_bin.len(),
        tr_bin.len(),
        BLAKE3_STD_SRC.len(),
        ref_hex
    );

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        make_executable(&macho_emb_path);
        make_executable(&macho_tr_path);

        // 2. Embedded `__TEXT/__const` Mach-O MUST pass `codesign -v` AND execute natively!
        let cs = Command::new("codesign")
            .args(["-v", "--verbose=4"])
            .arg(&macho_emb_path)
            .output()
            .expect("invoke codesign -v on embedded Mach-O");
        assert!(
            cs.status.success(),
            "codesign -v failed on UPUL-embedded Mach-O: stdout={} stderr={}",
            String::from_utf8_lossy(&cs.stdout),
            String::from_utf8_lossy(&cs.stderr)
        );

        let exec = Command::new(&macho_emb_path)
            .output()
            .expect("execute UPUL-embedded zero-cc Mach-O");
        assert_eq!(
            exec.status.code(),
            Some(42),
            "UPUL-embedded Mach-O exit code mismatch"
        );
        assert_eq!(
            String::from_utf8_lossy(&exec.stdout),
            "hello from zero-cc pull macho\n"
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn std_pull_host_aot_executable_ultr_extraction_e2e() {
    let work_dir = unique_tmp("host_ultr");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let target_exe = work_dir.join("target_aot_app");
    let driver_exe = work_dir.join("host_ultr_extractor");
    let extracted_ultr_path = work_dir.join("extracted.ultr");

    // Non-trivial UltraLang target module (state + inv + tx + fn + io main)
    let target_src = r#"state Ledger
reg total 0..1000 0

inv total_bounded reg_bound total >= 0

fn double_add (a:i64, b:i64) -> i64
  s = add a b
  mul s 2

tx credit (amt:1..100)
  guard total + amt <= 1000
  total = total + amt

io main ()
  x = double_add 10 11
  out = bytes_new 16
  bytes_push_i64 out x
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
"#;

    let target_mod = ultra_ir::parse_module(target_src).expect("parse target module");
    let target_checked = ultra_check::check_module(target_mod).expect("check target module");
    let orig_module = &target_checked.module;
    let orig_hash = orig_module.content_hash();
    let orig_fmt = ultra_ir::format_module(orig_module);
    let packed_ultr = ultra_ir::binary::pack_module(orig_module).expect("pack target ULTR");

    // Compile a REAL host AOT executable with embedded `ULTRA_EMBED_V1!!` + packed `ULTR`!
    let exe_size = build_aot_executable(&target_checked, &packed_ultr, &target_exe)
        .expect("build real host AOT executable");
    assert!(exe_size > packed_ultr.len());

    // Confirm the target AOT executable actually runs and prints double_add(10, 11) = 42.
    let target_run = Command::new(&target_exe)
        .output()
        .expect("execute real host AOT target");
    assert!(
        target_run.status.success() && target_run.stdout == b"42\n",
        "host AOT target must print 42 (got stdout={:?}, stderr={})",
        String::from_utf8_lossy(&target_run.stdout),
        String::from_utf8_lossy(&target_run.stderr)
    );

    // Now run pure-UltraLang `std/pull.ultra` (`pull_extract_host_ultr`) on the real compiled binary!
    let p_target = target_exe.to_str().expect("utf8 path");
    let p_out = extracted_ultr_path.to_str().expect("utf8 path");
    let extractor_src = format!(
        r#"{PULL_STD_SRC}

io main ()
  exe = file_read "{p_target}" {p_target_len}
  if exe == 0 || (bytes_len exe) <= 0
    return 1
  end
  off = pull_scan_ultr_magic (bytes_ptr exe) (bytes_len exe)
  if off < 0
    return 2
  end
  ir = bytes_new 8192
  ok = pull_extract_host_ultr (bytes_ptr exe) (bytes_len exe) ir
  if ok != 1 || (bytes_len ir) <= 0
    return 3
  end
  if (file_write "{p_out}" {p_out_len} (bytes_ptr ir) (bytes_len ir)) != 0
    return 4
  end
  io_write 1 "OK\n" 3
  return 0
"#,
        p_target_len = p_target.len(),
        p_out_len = p_out.len(),
    );

    let ext_mod = ultra_ir::parse_module(&extractor_src).expect("parse host extractor");
    assert!(ext_mod.externs.is_empty(), "extractor must have ext:0");
    let ext_checked = ultra_check::check_module(ext_mod).expect("check host extractor");
    build_aot_executable(&ext_checked, &[], &driver_exe).expect("build host extractor AOT");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run pure-UltraLang host ULTR extractor");
    assert!(
        run.status.success() && run.stdout == b"OK\n",
        "host ULTR extractor failed (exit={:?}): stdout={:?} stderr={}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let extracted_ultr = std::fs::read(&extracted_ultr_path).expect("read extracted ULTR bytes");
    assert_eq!(
        extracted_ultr, packed_ultr,
        "pure-UltraLang pull_extract_host_ultr must match host packed ULTR byte-for-byte"
    );

    // Decode with Rust `ultra_ir::binary::unpack_module` and assert exact canonical IR & BLAKE3 parity!
    let decoded_mod =
        ultra_ir::binary::unpack_module(&extracted_ultr).expect("unpack extracted ULTR");
    assert_eq!(
        &decoded_mod, orig_module,
        "decoded IR module must equal original module"
    );
    assert_eq!(
        decoded_mod.content_hash().full_hex(),
        orig_hash.full_hex(),
        "canonical BLAKE3 content hash must match bit-for-bit"
    );
    assert_eq!(
        ultra_ir::format_module(&decoded_mod),
        orig_fmt,
        "canonical formatted .ultra source must match bit-for-bit"
    );

    eprintln!(
        "[std/pull host ULTR e2e] exe={}B extracted_ultr={}B content_hash={}",
        exe_size,
        extracted_ultr.len(),
        decoded_mod.content_hash().full_hex()
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn std_pull_single_bit_tamper_rejection_e2e() {
    let work_dir = unique_tmp("tamper");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let target_exe = work_dir.join("target_aot");
    let driver_exe = work_dir.join("tamper_driver");

    let target_src = "fn inc (x:i64) -> i64\nadd x 1\n\nio main ()\n  return (inc 41)\n";
    let target_mod = ultra_ir::parse_module(target_src).expect("parse target");
    let target_checked = ultra_check::check_module(target_mod).expect("check target");
    let packed_ultr = ultra_ir::binary::pack_module(&target_checked.module).expect("pack ULTR");
    build_aot_executable(&target_checked, &packed_ultr, &target_exe).expect("build target AOT");

    let p_target = target_exe.to_str().expect("utf8 path");

    // Pure-UltraLang driver proving 1-bit tamper rejection across BOTH:
    //   1. `UPUL` capsules (payload first/mid/last byte + digest first/mid/last byte + trailer)
    //      embedded inside a real zero-`cc` Mach-O binary AND appended as a trailer.
    //   2. Host `ultra build` AOT `ULTR` blobs (payload byte + digest byte), plus clean
    //      recovery once the flipped bit is restored.
    let driver_src = format!(
        r#"use binfmt/macho
{PULL_STD_SRC}

io fail (code)
  msg = bytes_new 32
  bytes_push msg "ERR:" 4
  bytes_push_i64 msg code
  bytes_push_u8 msg 10
  io_write 1 (bytes_ptr msg) (bytes_len msg)
  return code

io main ()
  src = bytes_new 256
  bytes_push src "fn triple (x:i64) -> i64\nmul x 3\n\nio main ()\n  return (triple 14)\n"
  slen = bytes_len src

  # --- Part A: UPUL capsule inside a real zero-cc Mach-O `__TEXT/__const` ---
  cap = bytes_new 256
  cap_len = pull_pack_capsule (bytes_ptr src) slen cap
  if cap_len != (60 + slen)
    return (fail 1)
  end

  code = bytes_new 32
  arm64_emit_exit code 0
  exe = bytes_new 20000
  exe_sz = macho_build_arm64_exe code cap exe
  if exe_sz <= 0
    return (fail 2)
  end

  # Capsule starts at `text_off (1024) + code_len`
  cap_off = 1024 + (bytes_len code)
  out_src = bytes_new 128
  out_hex = bytes_new 64

  # Baseline untampered embedded Mach-O succeeds
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 1
    return (fail 3)
  end

  # Flip 1 bit in payload: first byte, middle byte, last byte
  exe[cap_off + 48] = exe[cap_off + 48] ^ 1
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 0
    return (fail 4)
  end
  if (pull_capsule_hash_hex (bytes_ptr exe) exe_sz out_hex) != 0
    return (fail 5)
  end
  exe[cap_off + 48] = exe[cap_off + 48] ^ 1

  mid = slen >> 1
  exe[cap_off + 48 + mid] = exe[cap_off + 48 + mid] ^ 0x10
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 0
    return (fail 6)
  end
  exe[cap_off + 48 + mid] = exe[cap_off + 48 + mid] ^ 0x10

  last = slen - 1
  exe[cap_off + 48 + last] = exe[cap_off + 48 + last] ^ 0x80
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 0
    return (fail 7)
  end
  exe[cap_off + 48 + last] = exe[cap_off + 48 + last] ^ 0x80

  # Flip 1 bit in stored 32-byte BLAKE3 digest: byte 0, byte 15, byte 31
  exe[cap_off + 16] = exe[cap_off + 16] ^ 1
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 0
    return (fail 8)
  end
  if (pull_capsule_hash_hex (bytes_ptr exe) exe_sz out_hex) != 0
    return (fail 9)
  end
  exe[cap_off + 16] = exe[cap_off + 16] ^ 1

  exe[cap_off + 16 + 15] = exe[cap_off + 16 + 15] ^ 0x08
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 0
    return (fail 10)
  end
  exe[cap_off + 16 + 15] = exe[cap_off + 16 + 15] ^ 0x08

  exe[cap_off + 16 + 31] = exe[cap_off + 16 + 31] ^ 0x40
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 0
    return (fail 11)
  end
  exe[cap_off + 16 + 31] = exe[cap_off + 16 + 31] ^ 0x40

  # Restored embedded capsule passes cleanly again!
  if (pull_extract_capsule (bytes_ptr exe) exe_sz out_src) != 1
    return (fail 12)
  end

  # --- Part B: UPUL trailer 1-bit tamper rejection (payload & digest) ---
  tr_exe = bytes_new 24000
  tr_sz = pull_append_capsule (bytes_ptr code) (bytes_len code) (bytes_ptr src) slen tr_exe
  tr_cap_off = bytes_len code
  if tr_sz != (tr_cap_off + cap_len)
    return (fail 13)
  end
  tr_exe[tr_cap_off + 48 + 4] = tr_exe[tr_cap_off + 48 + 4] ^ 2
  if (pull_extract_capsule (bytes_ptr tr_exe) tr_sz out_src) != 0
    return (fail 14)
  end
  tr_exe[tr_cap_off + 48 + 4] = tr_exe[tr_cap_off + 48 + 4] ^ 2
  tr_exe[tr_cap_off + 16 + 7] = tr_exe[tr_cap_off + 16 + 7] ^ 4
  if (pull_extract_capsule (bytes_ptr tr_exe) tr_sz out_src) != 0
    return (fail 15)
  end
  tr_exe[tr_cap_off + 16 + 7] = tr_exe[tr_cap_off + 16 + 7] ^ 4
  if (pull_extract_capsule (bytes_ptr tr_exe) tr_sz out_src) != 1
    return (fail 16)
  end

  # --- Part C: Host `ultra build` AOT `ULTR` payload & digest 1-bit tamper ---
  # Copy mmap'd `file_read` buffer into a writable `bytes` buffer before flipping bits.
  host_raw = file_read "{p_target}" {p_target_len}
  if host_raw == 0 || (bytes_len host_raw) <= 0
    return (fail 17)
  end
  hsz = bytes_len host_raw
  host_bin = bytes_new hsz
  bytes_push host_bin host_raw
  uoff = pull_scan_ultr_magic (bytes_ptr host_bin) hsz
  if uoff < 0
    return (fail 18)
  end

  ir_out = bytes_new 4096
  # Flip 1 bit in host ULTR payload (uoff + 42 + 2)
  host_bin[uoff + 44] = host_bin[uoff + 44] ^ 1
  if (pull_extract_host_ultr (bytes_ptr host_bin) hsz ir_out) != 0
    return (fail 19)
  end
  host_bin[uoff + 44] = host_bin[uoff + 44] ^ 1

  # Flip 1 bit in host ULTR stored 32-byte BLAKE3 digest (uoff + 6 + 17)
  host_bin[uoff + 23] = host_bin[uoff + 23] ^ 0x20
  if (pull_extract_host_ultr (bytes_ptr host_bin) hsz ir_out) != 0
    return (fail 20)
  end
  host_bin[uoff + 23] = host_bin[uoff + 23] ^ 0x20

  # Restored host AOT binary extracts cleanly again!
  if (pull_extract_host_ultr (bytes_ptr host_bin) hsz ir_out) != 1
    return (fail 21)
  end

  io_write 1 "OK\n" 3
  return 0
"#,
        p_target_len = p_target.len(),
    );

    let driver_mod = ultra_ir::parse_module(&driver_src).expect("parse tamper driver");
    assert!(driver_mod.externs.is_empty(), "tamper driver must have ext:0");
    let driver_checked = ultra_check::check_module(driver_mod).expect("check tamper driver");
    build_aot_executable(&driver_checked, &[], &driver_exe).expect("build tamper driver");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run tamper rejection driver");
    assert!(
        run.status.success() && run.stdout == b"OK\n",
        "tamper rejection driver failed (exit={:?}): stdout={:?} stderr={}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
