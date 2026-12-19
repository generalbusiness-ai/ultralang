use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const MACHO_STD_SRC: &str = include_str!("../../../lib/binfmt/macho.ultra");

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)
        .expect("stat emitted Mach-O binary")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).expect("chmod +x emitted Mach-O binary");
}

#[test]
fn std_macho_zero_cc_arm64_hello_and_fib_e2e() {
    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    let driver_exe = tmp_dir.join(format!("ultra_macho_driver_{pid}"));
    let hello_exe = tmp_dir.join(format!("ultra_zero_cc_hello_{pid}"));
    let fib_exe = tmp_dir.join(format!("ultra_zero_cc_fib_{pid}"));

    let hello_path = hello_exe.to_str().expect("utf8 hello path");
    let fib_path = fib_exe.to_str().expect("utf8 fib path");
    let hello_path_len = hello_path.len();
    let fib_path_len = fib_path.len();

    // Pure UltraLang program (using std/arm64 + std/macho, ZERO cc/ld/codesign) that
    // synthesizes TWO standalone signed Apple Silicon ARM64 Mach-O executables:
    //   1. Writes "hello from zero-cc ultralang\n" via ARM64 `svc #0x80` and exits 42.
    //   2. Computes `fib(10) = 55` in a pure emitted ARM64 machine-code loop and exits 55.
    let driver_src = format!(
        r#"{MACHO_STD_SRC}

io emit_hello_binary (out_path, out_path_len)
  msg = bytes_new 64
  bytes_push msg "hello from zero-cc ultralang\n" 29

  code = bytes_new 64
  adr_off = arm64_emit_write_stdout code 0 29
  arm64_emit_exit code 42
  arm64_patch_adr code adr_off (bytes_len code)

  exe = bytes_new 20000
  t0 = clock_ns
  sz = macho_build_arm64_exe code msg exe
  t1 = clock_ns

  if (file_write out_path out_path_len (bytes_ptr exe) sz) != 0
    return -1
  end

  out = bytes_new 128
  bytes_push out "hello:" 6
  bytes_push_i64 out sz
  bytes_push_u8 out ':'
  bytes_push_i64 out (t1 - t0)
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return sz

io emit_fib10_binary (out_path, out_path_len)
  code = bytes_new 128
  # x0 = a = 0, x1 = b = 1, x2 = n = 10
  arm64_movz code 0 0 0
  arm64_movz code 1 1 0
  arm64_movz code 2 10 0

  # loop:
  loop_off = bytes_len code
  cbz_off = bytes_len code
  arm64_cbz code 2 0                # placeholder -> patched to done_off
  arm64_add code 3 0 1              # x3 = a + b
  arm64_mov_reg code 0 1            # a = b
  arm64_mov_reg code 1 3            # b = x3
  arm64_sub_imm code 2 2 1          # n -= 1
  arm64_b code (loop_off - (bytes_len code))

  # done: patch cbz x2, done_off and exit with x0 (fib(10) = 55)
  done_off = bytes_len code
  cbz_insn = 0xB4000000 | ((((done_off - cbz_off) >> 2) & 0x7FFFF) << 5) | 2
  arm64_patch_u32 code cbz_off cbz_insn
  arm64_emit_exit_reg code 0

  exe = bytes_new 20000
  t0 = clock_ns
  sz = macho_build_arm64_exe code 0 exe
  t1 = clock_ns

  if (file_write out_path out_path_len (bytes_ptr exe) sz) != 0
    return -1
  end

  out = bytes_new 128
  bytes_push out "fib10:" 6
  bytes_push_i64 out sz
  bytes_push_u8 out ':'
  bytes_push_i64 out (t1 - t0)
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return sz

io main ()
  s1 = emit_hello_binary "{hello_path}" {hello_path_len}
  if s1 <= 0
    return 1
  end
  s2 = emit_fib10_binary "{fib_path}" {fib_path_len}
  if s2 <= 0
    return 2
  end
  return 0
"#
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse std/macho e2e driver");
    assert!(
        module.externs.is_empty(),
        "std/macho must remain 100% pure UltraLang (ext:0)"
    );
    let checked = ultra_check::check_module(module).expect("check std/macho e2e driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build driver AOT");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run std/macho driver");
    let _ = std::fs::remove_file(&driver_exe);
    assert!(
        run.status.success(),
        "macho driver failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let report = String::from_utf8(run.stdout).expect("utf8 driver stdout");
    let lines: Vec<&str> = report.lines().collect();
    assert_eq!(lines.len(), 2, "expected 2 emission lines, got: {report}");

    let parse_metrics = |line: &str, prefix: &str| -> (usize, u64) {
        let rest = line
            .strip_prefix(prefix)
            .unwrap_or_else(|| panic!("expected prefix {prefix} in `{line}`"));
        let (sz_s, ns_s) = rest.split_once(':').expect("size:ns separator");
        (
            sz_s.parse::<usize>().expect("parse binary size"),
            ns_s.parse::<u64>().expect("parse emission ns"),
        )
    };

    let (hello_sz, hello_ns) = parse_metrics(lines[0], "hello:");
    let (fib_sz, fib_ns) = parse_metrics(lines[1], "fib10:");

    // Verify compact binary size (~16.6 KB, strictly under 32 KB) and fast emission (< 5 ms).
    assert_eq!(hello_sz, 16_626, "hello Mach-O exact expected size");
    assert_eq!(fib_sz, 16_626, "fib10 Mach-O exact expected size");
    assert!(
        hello_ns < 5_000_000,
        "hello Mach-O emission took {hello_ns}ns (>= 5ms)"
    );
    assert!(
        fib_ns < 5_000_000,
        "fib10 Mach-O emission took {fib_ns}ns (>= 5ms)"
    );

    // Verify on-disk bytes match reported sizes and start with MH_MAGIC_64 (0xfeedfacf LE).
    let hello_bytes = std::fs::read(&hello_exe).expect("read hello Mach-O");
    let fib_bytes = std::fs::read(&fib_exe).expect("read fib10 Mach-O");
    assert_eq!(hello_bytes.len(), hello_sz);
    assert_eq!(fib_bytes.len(), fib_sz);
    assert_eq!(&hello_bytes[0..4], &0xfeed_facfu32.to_le_bytes());
    assert_eq!(&fib_bytes[0..4], &0xfeed_facfu32.to_le_bytes());

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        make_executable(&hello_exe);
        make_executable(&fib_exe);

        // 1. Execute ZERO-cc, ZERO-ld, ZERO-codesign hello binary directly on Apple Silicon!
        let hello_out = Command::new(&hello_exe)
            .output()
            .expect("execute zero-cc hello Mach-O");
        assert_eq!(
            hello_out.status.code(),
            Some(42),
            "hello binary exit code mismatch (stderr: {})",
            String::from_utf8_lossy(&hello_out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&hello_out.stdout),
            "hello from zero-cc ultralang\n"
        );

        // 2. Execute ZERO-cc, ZERO-ld, ZERO-codesign fib(10) binary directly on Apple Silicon!
        let fib_out = Command::new(&fib_exe)
            .output()
            .expect("execute zero-cc fib10 Mach-O");
        assert_eq!(
            fib_out.status.code(),
            Some(55),
            "fib(10) binary exit code mismatch (stderr: {})",
            String::from_utf8_lossy(&fib_out.stderr)
        );

        // 3. Verify macOS `codesign -v --verbose=4` validates our pure-UltraLang SHA-256 signature!
        for (label, path) in [("hello", &hello_exe), ("fib10", &fib_exe)] {
            let cs = Command::new("codesign")
                .args(["-v", "--verbose=4"])
                .arg(path)
                .output()
                .expect("invoke codesign -v");
            assert!(
                cs.status.success(),
                "codesign -v failed on {label} Mach-O: stdout={} stderr={}",
                String::from_utf8_lossy(&cs.stdout),
                String::from_utf8_lossy(&cs.stderr)
            );
        }
    }

    let _ = std::fs::remove_file(&hello_exe);
    let _ = std::fs::remove_file(&fib_exe);
}
