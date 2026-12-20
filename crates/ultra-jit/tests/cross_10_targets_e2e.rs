//! End-to-end tests for UltraLang v0.82 10-target zero-`cc` cross-compilation (`RFD0008`).
//!
//! Verifies:
//! 1. Cross-platform `lib/binfmt` & `lib/compiler` static parsing/checking (`ext:0`).
//! 2. Self-hosted Stage-2 == Stage-3 bit-for-bit fixed point under `PATH=""` AND
//!    `ultrac build --native --target all` emitting all 10/10 valid binary containers
//!    (Mach-O ARM64, Mach-O x86-64, Fat Mach-O `0xCAFEBABE`, ELF64 ARM64/x86-64/RISC-V 64,
//!    PE32+ x86-64/ARM64, WASM 1.0, WASI Preview 1) plus BLAKE3 `UPUL` source recovery.

use std::path::PathBuf;

#[test]
fn v082_binfmt_and_compiler_packages_check_ext0() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for rel in [
        "lib/binfmt/lib.ultra",
        "lib/binfmt/riscv64.ultra",
        "lib/binfmt/fat_macho.ultra",
        "lib/compiler/lib.ultra",
        "lib/compiler/riscv64.ultra",
        "lib/compiler/macos_x86_64.ultra",
        "lib/compiler/win_arm64.ultra",
    ] {
        let p = repo.join(rel);
        let src = std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", p.display()));
        let module = ultra_ir::parse_module_from_path(&src, &p)
            .unwrap_or_else(|e| panic!("parse failed for {rel}: {e}"));
        assert!(module.externs.is_empty(), "{rel} must remain ext:0");
        let checked = ultra_check::check_module(module)
            .unwrap_or_else(|e| panic!("check failed for {rel}: {e}"));
        let proof = ultra_check::model_check(&checked, ultra_check::ModelCheckConfig::default())
            .unwrap_or_else(|e| panic!("model-check failed for {rel}: {e:?}"));
        assert!(proof.exhaustive, "{rel} model check must be exhaustive");
    }
}

#[cfg(unix)]
fn read_u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[cfg(unix)]
fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[cfg(unix)]
fn read_u32_be(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[cfg(unix)]
fn assert_all_10_containers(prefix: &std::path::Path) {
    let p = |suffix: &str| -> Vec<u8> {
        let path = PathBuf::from(format!("{}{suffix}", prefix.display()));
        let data = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("missing target artifact {}: {e}", path.display()));
        assert!(
            data.len() >= 128,
            "artifact {} unexpectedly tiny ({} B)",
            path.display(),
            data.len()
        );
        data
    };

    // 1. macos-arm64: Mach-O 64 (`0xFEEDFACF` LE), CPU_TYPE_ARM64 (`0x0100000C`), embedded codesig
    let mac_arm64 = p("-macos-arm64");
    assert_eq!(read_u32_le(&mac_arm64, 0), 0xFEED_FACF);
    assert_eq!(read_u32_le(&mac_arm64, 4), 0x0100_000C);
    assert!(
        mac_arm64.windows(4).any(|w| w == [0xFA, 0xDE, 0x0C, 0xC0]),
        "macos-arm64 missing embedded LC_CODE_SIGNATURE"
    );

    // 2. macos-x86_64: Mach-O 64 (`0xFEEDFACF` LE), CPU_TYPE_X86_64 (`0x01000007`), embedded codesig
    let mac_x64 = p("-macos-x86_64");
    assert_eq!(read_u32_le(&mac_x64, 0), 0xFEED_FACF);
    assert_eq!(read_u32_le(&mac_x64, 4), 0x0100_0007);
    assert!(
        mac_x64.windows(4).any(|w| w == [0xFA, 0xDE, 0x0C, 0xC0]),
        "macos-x86_64 missing embedded LC_CODE_SIGNATURE"
    );

    // 3. macos-universal: Apple Fat Mach-O (`0xCAFEBABE` BE), 2 slices (x86_64 + arm64)
    let mac_uni = p("-macos-universal");
    assert_eq!(read_u32_be(&mac_uni, 0), 0xCAFE_BABE);
    assert_eq!(read_u32_be(&mac_uni, 4), 2);
    let x64_cpu = read_u32_be(&mac_uni, 8);
    let x64_off = read_u32_be(&mac_uni, 16) as usize;
    let x64_sz = read_u32_be(&mac_uni, 20) as usize;
    let arm_cpu = read_u32_be(&mac_uni, 28);
    let arm_off = read_u32_be(&mac_uni, 36) as usize;
    let arm_sz = read_u32_be(&mac_uni, 40) as usize;
    assert_eq!(x64_cpu, 0x0100_0007);
    assert_eq!(arm_cpu, 0x0100_000C);
    assert_eq!(x64_off % 16384, 0);
    assert_eq!(arm_off % 16384, 0);
    assert_eq!(&mac_uni[x64_off..x64_off + x64_sz], &mac_x64[..]);
    assert_eq!(&mac_uni[arm_off..arm_off + arm_sz], &mac_arm64[..]);

    // 4. linux-arm64: Static ELF64 (`EM_AARCH64 = 183`)
    let lin_arm64 = p("-linux-arm64");
    assert_eq!(&lin_arm64[0..4], b"\x7fELF");
    assert_eq!(lin_arm64[4], 2);
    assert_eq!(lin_arm64[5], 1);
    assert_eq!(read_u16_le(&lin_arm64, 16), 2);
    assert_eq!(read_u16_le(&lin_arm64, 18), 183);

    // 5. linux-x86_64: Static ELF64 (`EM_X86_64 = 62`)
    let lin_x64 = p("-linux-x86_64");
    assert_eq!(&lin_x64[0..4], b"\x7fELF");
    assert_eq!(lin_x64[4], 2);
    assert_eq!(lin_x64[5], 1);
    assert_eq!(read_u16_le(&lin_x64, 16), 2);
    assert_eq!(read_u16_le(&lin_x64, 18), 62);

    // 6. linux-riscv64: Static ELF64 (`EM_RISCV = 243`, `EF_RISCV_FLOAT_ABI_DOUBLE = 4`)
    let lin_rv64 = p("-linux-riscv64");
    assert_eq!(&lin_rv64[0..4], b"\x7fELF");
    assert_eq!(lin_rv64[4], 2);
    assert_eq!(lin_rv64[5], 1);
    assert_eq!(read_u16_le(&lin_rv64, 16), 2);
    assert_eq!(read_u16_le(&lin_rv64, 18), 243);
    assert_eq!(read_u32_le(&lin_rv64, 48), 4);

    // 7. windows-x86_64: PE32+ (`IMAGE_FILE_MACHINE_AMD64 = 0x8664`, magic `0x020B`)
    let win_x64 = p("-windows-x86_64.exe");
    assert_eq!(&win_x64[0..2], b"MZ");
    let pe_off_x64 = read_u32_le(&win_x64, 0x3C) as usize;
    assert_eq!(&win_x64[pe_off_x64..pe_off_x64 + 4], b"PE\0\0");
    assert_eq!(read_u16_le(&win_x64, pe_off_x64 + 4), 0x8664);
    assert_eq!(read_u16_le(&win_x64, pe_off_x64 + 24), 0x020B);

    // 8. windows-arm64: PE32+ (`IMAGE_FILE_MACHINE_ARM64 = 0xAA64`, magic `0x020B`)
    let win_arm64 = p("-windows-arm64.exe");
    assert_eq!(&win_arm64[0..2], b"MZ");
    let pe_off_a64 = read_u32_le(&win_arm64, 0x3C) as usize;
    assert_eq!(&win_arm64[pe_off_a64..pe_off_a64 + 4], b"PE\0\0");
    assert_eq!(read_u16_le(&win_arm64, pe_off_a64 + 4), 0xAA64);
    assert_eq!(read_u16_le(&win_arm64, pe_off_a64 + 24), 0x020B);

    // 9. wasm: WebAssembly 1.0 (`\0asm\x01\x00\x00\x00`)
    let wasm = p(".wasm");
    assert_eq!(&wasm[0..8], b"\0asm\x01\x00\x00\x00");

    // 10. wasi: WebAssembly 1.0 (`\0asm\x01\x00\x00\x00`) importing `wasi_snapshot_preview1`
    let wasi = p(".wasi.wasm");
    assert_eq!(&wasi[0..8], b"\0asm\x01\x00\x00\x00");
    assert!(
        wasi.windows(22).any(|w| w == b"wasi_snapshot_preview1"),
        "wasi.wasm missing wasi_snapshot_preview1 import"
    );
}

#[cfg(unix)]
#[test]
fn v082_ultrac_s2_s3_and_target_all_10_containers_e2e() {
    use std::process::Command;
    use ultra_jit::aot::build_aot_executable;

    let pid = std::process::id();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tmp = std::env::temp_dir().join(format!("ultrac_v082_10targets_{pid}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("mkdir tmp");

    let run_ok = |bin: &PathBuf, args: &[&str], empty_path: bool, cwd: Option<&std::path::Path>| {
        let mut cmd = Command::new(bin);
        if empty_path {
            cmd.env_clear().env("PATH", "");
        }
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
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

    let s1_exe = tmp.join("ultrac_s1");
    let nat_s2 = tmp.join("ultrac_s2");
    let nat_s3 = tmp.join("ultrac_s3");
    let uc_dir = repo.join("examples/ultrac");
    let lib_dir = repo.join("lib");
    let uc_s = uc_dir.to_str().unwrap();
    let lib_s = lib_dir.to_str().unwrap();

    // Bootstrap S1 -> S2 -> S3 and prove bit-for-bit S2 == S3 under `env -i PATH=""`
    let mut merged = String::new();
    merged.push_str(&std::fs::read_to_string(uc_dir.join("schema.ultra")).unwrap());
    merged.push('\n');
    merged.push_str(&std::fs::read_to_string(uc_dir.join("main.ultra")).unwrap());
    let module = ultra_ir::parse_module_from_path(&merged, &uc_dir.join("main.ultra"))
        .expect("parse examples/ultrac");
    let checked = ultra_check::check_module(module).expect("check examples/ultrac");
    build_aot_executable(&checked, &[], &s1_exe).expect("build ultrac S1");

    run_ok(
        &s1_exe,
        &["build", "--native", uc_s, "-o", nat_s2.to_str().unwrap(), "--lib-dir", lib_s],
        false,
        None,
    );
    run_ok(
        &nat_s2,
        &["build", "--native", uc_s, "-o", nat_s3.to_str().unwrap(), "--lib-dir", lib_s],
        true,
        None,
    );
    assert_eq!(
        std::fs::read(&nat_s2).unwrap(),
        std::fs::read(&nat_s3).unwrap(),
        "ultrac S2 != S3 fixed-point mismatch"
    );

    // 1. Emit ALL 10 targets in one command with explicit `-o <prefix>` under `env -i PATH=""`
    let app = tmp.join("demo_app.ultra");
    std::fs::write(
        &app,
        "fn fib (n:i64) -> i64\n\
           if n <= 1; return n; end\n\
           return (fib (n - 1)) + (fib (n - 2))\n\
         end\n\
         io main ()\n\
           f = fib 12\n\
           out = bytes_new 32\n\
           bytes_push out \"fib12=\"\n\
           bytes_push_i64 out f\n\
           bytes_push_u8 out 10\n\
           io_write 1 (bytes_ptr out) (bytes_len out)\n\
           return 0\n\
         end\n",
    )
    .unwrap();

    let out_prefix = tmp.join("dist/demo");
    std::fs::create_dir_all(tmp.join("dist")).unwrap();
    run_ok(
        &nat_s3,
        &[
            "build",
            "--native",
            "--target",
            "all",
            app.to_str().unwrap(),
            "-o",
            out_prefix.to_str().unwrap(),
            "--lib-dir",
            lib_s,
        ],
        true,
        None,
    );
    assert_all_10_containers(&out_prefix);

    // 2. Verify BLAKE3 `UPUL` source capsule recovery across new targets (macos-x86_64, linux-riscv64, windows-arm64)
    for suffix in ["-macos-x86_64", "-linux-riscv64", "-windows-arm64.exe"] {
        let art = PathBuf::from(format!("{}{suffix}", out_prefix.display()));
        let pulled = String::from_utf8(run_ok(
            &nat_s3,
            &["pull", art.to_str().unwrap()],
            true,
            None,
        ))
        .unwrap();
        assert!(
            pulled.contains("fib12="),
            "UPUL pull failed to recover source from {suffix}"
        );
    }

    // 3. Also verify `--target all` with default `<stem>` (no `-o`) in a clean cwd
    let stem_dir = tmp.join("default_stem");
    std::fs::create_dir_all(&stem_dir).unwrap();
    run_ok(
        &nat_s3,
        &[
            "build",
            "--native",
            "--target",
            "all",
            app.to_str().unwrap(),
            "--lib-dir",
            lib_s,
        ],
        true,
        Some(&stem_dir),
    );
    assert_all_10_containers(&stem_dir.join("demo_app"));

    let _ = std::fs::remove_dir_all(&tmp);
}
