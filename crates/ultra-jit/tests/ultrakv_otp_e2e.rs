//! End-to-end verification for v0.80 flagship deliverables:
//!   1. `examples/ultrakv_otp` Spock COI formal verification (`447` states, `exhaustive:true`,
//!      `ext:0`) + `lib/storage` zero-registration discovery (`use storage`), `ext:0`,
//!      `exhaustive:true`, and all 16 inline tests via Cranelift JIT + AOT.
//!   2. (`#[cfg(unix)]`) Zero-`cc` `ultrac_native_s3` (`env -i PATH=""`, `S2 == S3`, `nm -u`
//!      empty on macOS) parity on `examples/ultrakv_otp` (`states:447 exhaustive:true`) +
//!      `lib/storage` (`16/16` native tests) + `ultrakv_otp` zero-`cc` `--dst 42` deterministic
//!      chaos replay & `--chaos 1000 24` 1,000-seed zero-loss proof.

use std::path::{Path, PathBuf};
use std::process::Command;

use ultra_check::{ModelCheckConfig, check_module, model_check};
use ultra_ir::{IoDef, IoExpr, IoStmt, Module};
use ultra_jit::UltraJit;
use ultra_jit::aot::build_aot_executable;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_v080_kv_otp_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

fn promote_tests_to_main(mut module: Module) -> (Module, Vec<String>) {
    let tests = std::mem::take(&mut module.tests);
    let mut main_body = Vec::new();
    let mut ran_names = Vec::new();

    for mut t in tests {
        let orig_name = t.name.clone();
        let fn_name = format!("__e2e_inline_test_{orig_name}");
        t.name = fn_name.clone();
        module.ios.push(t);
        main_body.push(IoStmt::Expr(IoExpr::IoCall {
            func: fn_name,
            args: Vec::new(),
        }));
        ran_names.push(orig_name);
    }

    module.ios.retain(|io| io.name != "main");
    module.ios.push(IoDef {
        name: "main".to_string(),
        params: Vec::new(),
        param_structs: Vec::new(),
        param_arrays: Vec::new(),
        body: main_body,
    });
    (module, ran_names)
}

#[test]
fn ultrakv_otp_spock_and_lib_storage_e2e() {
    let root = repo_root();

    // 1. Spock COI formal verification on `examples/ultrakv_otp` (447 states, exhaustive:true, ext:0).
    let app_dir = root.join("examples/ultrakv_otp");
    let (kv_mod, _) =
        ultra_ir::load_module_path(&app_dir).expect("parse examples/ultrakv_otp");
    assert!(
        kv_mod.externs.is_empty(),
        "examples/ultrakv_otp must be ext:0, found {} externs",
        kv_mod.externs.len()
    );
    let kv_checked = check_module(kv_mod).expect("typecheck examples/ultrakv_otp");
    let kv_proof =
        model_check(&kv_checked, ModelCheckConfig::default()).expect("model check ultrakv_otp");
    assert_eq!(
        kv_proof.states_explored, 447,
        "expected exact 447 COI states for examples/ultrakv_otp"
    );
    assert!(
        kv_proof.exhaustive,
        "examples/ultrakv_otp formal model must be exhaustive:true"
    );

    // 2. Zero-registration `lib/storage/{lib,wal,kv}.ultra` check (`ext:0`, `exhaustive:true`,
    //    exact 16 inline tests total) + Cranelift JIT/AOT execution + zero-registration `use storage`.
    let storage_dir = root.join("lib/storage");
    let work_dir = unique_tmp("storage_jit_aot");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let mut total_storage_tests = 0usize;
    let mut jit = UltraJit::new().expect("init UltraJit");
    for file_name in ["lib.ultra", "wal.ultra", "kv.ultra"] {
        let path = storage_dir.join(file_name);
        let (st_mod, _) = ultra_ir::load_module_path(&path)
            .unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
        assert!(
            st_mod.externs.is_empty(),
            "lib/storage/{file_name} must be ext:0, found {} externs",
            st_mod.externs.len()
        );
        total_storage_tests += st_mod.tests.len();

        let (runnable, test_names) = promote_tests_to_main(st_mod);
        let st_checked = check_module(runnable)
            .unwrap_or_else(|e| panic!("typecheck lib/storage/{file_name}: {e}"));
        let st_proof = model_check(&st_checked, ModelCheckConfig::default())
            .unwrap_or_else(|e| panic!("model check lib/storage/{file_name}: {e:?}"));
        assert!(
            st_proof.exhaustive,
            "lib/storage/{file_name} must verify with exhaustive:true"
        );

        let stats = jit
            .compile_module(&st_checked)
            .unwrap_or_else(|e| panic!("JIT compile lib/storage/{file_name}: {e}"));
        assert!(
            stats.newly_compiled_native > 0,
            "expected Cranelift JIT native compilation for lib/storage/{file_name}"
        );

        let stem = file_name.trim_end_matches(".ultra");
        let tests_exe = work_dir.join(format!(
            "lib_storage_{stem}_tests{}",
            std::env::consts::EXE_SUFFIX
        ));
        build_aot_executable(&st_checked, &[], &tests_exe)
            .unwrap_or_else(|e| panic!("build AOT lib/storage/{file_name}: {e}"));
        let out = Command::new(&tests_exe)
            .output()
            .unwrap_or_else(|e| panic!("run AOT lib/storage/{file_name}: {e}"));
        assert!(
            out.status.success(),
            "lib/storage/{file_name} AOT inline tests ({test_names:?}) failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(
        total_storage_tests, 16,
        "expected exact 16 inline tests across lib/storage/{{lib,wal,kv}}.ultra, found {total_storage_tests}"
    );

    // Zero-registration caller importing `use storage` (resolved via ancestor `./lib/`).
    let caller_src = r#"use storage

io main ()
  rep:KvChaosReport = kv_chaos_sweep 7 10
  if rep.seeds != 10 || rep.violations != 0
    return 1
  end
  out = bytes_new 32
  bytes_push out "STORAGE_OK\n" 11
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#;
    let parsed_caller = ultra_ir::parse_module(caller_src).expect("parse zero-reg `use storage`");
    assert!(parsed_caller.externs.is_empty());
    let checked_caller = check_module(parsed_caller).expect("check zero-reg `use storage`");
    let caller_exe = work_dir.join(format!("storage_caller{}", std::env::consts::EXE_SUFFIX));
    build_aot_executable(&checked_caller, &[], &caller_exe).expect("build storage caller AOT");
    let c_out = Command::new(&caller_exe)
        .output()
        .expect("run storage caller AOT");
    assert!(c_out.status.success(), "storage caller failed");
    assert_eq!(String::from_utf8_lossy(&c_out.stdout), "STORAGE_OK\n");

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[cfg(unix)]
#[test]
fn ultrakv_otp_zero_cc_dst_and_chaos_e2e() {
    let root = repo_root();
    let app_dir = root.join("examples/ultrakv_otp");
    let ultrac_dir = root.join("examples/ultrac");
    let lib_dir = root.join("lib");
    let storage_dir = lib_dir.join("storage");
    let work_dir = unique_tmp("zero_cc_chaos");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    // 1. Bootstrap zero-`cc` `ultrac_native_s3` (S1 -> S2 -> S3 with `env -i PATH=""`, S2 == S3).
    let s1_exe = work_dir.join("ultrac_s1");
    let nat_s2 = work_dir.join("ultrac_nat_s2");
    let nat_s3 = work_dir.join("ultrac_nat_s3");
    let (uc_mod, _) = ultra_ir::load_module_path(&ultrac_dir).expect("parse examples/ultrac");
    let uc_checked = check_module(uc_mod).expect("check examples/ultrac");
    build_aot_executable(&uc_checked, &[], &s1_exe).expect("build ultrac_s1");

    let p_s2 = Command::new(&s1_exe)
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s2.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_s1 build --native");
    assert!(
        p_s2.status.success(),
        "s1->s2 failed: {}",
        String::from_utf8_lossy(&p_s2.stderr)
    );

    let p_s3 = Command::new(&nat_s2)
        .env_clear()
        .env("PATH", "")
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            nat_s3.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac_nat_s2 build --native");
    assert!(
        p_s3.status.success(),
        "s2->s3 failed: {}",
        String::from_utf8_lossy(&p_s3.stderr)
    );
    assert_eq!(
        std::fs::read(&nat_s2).unwrap(),
        std::fs::read(&nat_s3).unwrap(),
        "ultrac S2 != S3 fixed-point mismatch"
    );

    // 2. Self-hosted `ultrac check` parity on `examples/ultrakv_otp` (`states:447 exhaustive:true`).
    let p_chk = Command::new(&nat_s3)
        .env_clear()
        .env("PATH", "")
        .args([
            "check",
            app_dir.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac check examples/ultrakv_otp");
    assert!(
        p_chk.status.success(),
        "ultrac check failed: {}",
        String::from_utf8_lossy(&p_chk.stderr)
    );
    let chk_out = String::from_utf8_lossy(&p_chk.stdout);
    assert!(
        chk_out.contains("states:447") && chk_out.contains("exhaustive:true"),
        "unexpected ultrac check output: {chk_out:?}"
    );

    // 3. Zero-`cc` native tests on `lib/storage` (all 16 `lib/storage` tests + imported `std/dst`).
    let p_st = Command::new(&nat_s3)
        .env_clear()
        .env("PATH", "")
        .args([
            "test",
            "--native",
            storage_dir.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac test --native lib/storage");
    assert!(
        p_st.status.success(),
        "ultrac test --native lib/storage failed: stdout={} stderr={}",
        String::from_utf8_lossy(&p_st.stdout),
        String::from_utf8_lossy(&p_st.stderr)
    );
    let st_out = String::from_utf8_lossy(&p_st.stdout);
    for req_test in [
        "PASS wal_put_del_roundtrip_and_frame_layout",
        "PASS kv_torn_write_chaos_500_seeds_shadow_equivalence",
        "PASS kv_chaos_replay_digest_bit_identical_determinism",
        "PASS storage_umbrella_wal_kv_compact_and_chaos_e2e",
        "30/30 tests passed",
    ] {
        assert!(
            st_out.contains(req_test),
            "expected `{req_test}` in lib/storage native tests output, got:\n{st_out}"
        );
    }

    // 4. Build `examples/ultrakv_otp` via zero-`cc` `ultrac_native_s3` (`env -i PATH=""`).
    let kv_bin = work_dir.join("ultrakv_otp_native");
    let p_bld = Command::new(&nat_s3)
        .env_clear()
        .env("PATH", "")
        .args([
            "build",
            "--native",
            app_dir.to_str().unwrap(),
            "-o",
            kv_bin.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac build --native examples/ultrakv_otp");
    assert!(
        p_bld.status.success(),
        "zero-cc build ultrakv_otp failed: stdout={} stderr={}",
        String::from_utf8_lossy(&p_bld.stdout),
        String::from_utf8_lossy(&p_bld.stderr)
    );

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let nm = Command::new("nm")
            .args(["-u", kv_bin.to_str().unwrap()])
            .output()
            .expect("nm -u");
        assert!(
            nm.status.success() && nm.stdout.is_empty(),
            "expected empty `nm -u` for zero-cc ultrakv_otp, got: {}",
            String::from_utf8_lossy(&nm.stdout)
        );
        let cs = Command::new("codesign")
            .args(["-v", kv_bin.to_str().unwrap()])
            .output()
            .expect("codesign -v");
        assert!(
            cs.status.success(),
            "codesign -v failed: {}",
            String::from_utf8_lossy(&cs.stderr)
        );
    }

    // 5. Deterministic `--dst 42` replay (bit-identical across runs, distinct across seeds).
    let p_dst_a = Command::new(&kv_bin)
        .env_clear()
        .env("PATH", "")
        .args(["--dst", "42"])
        .output()
        .expect("run ultrakv_otp --dst 42 (A)");
    assert!(
        p_dst_a.status.success(),
        "--dst 42 failed: {}",
        String::from_utf8_lossy(&p_dst_a.stderr)
    );
    let p_dst_b = Command::new(&kv_bin)
        .env_clear()
        .env("PATH", "")
        .args(["--dst", "42"])
        .output()
        .expect("run ultrakv_otp --dst 42 (B)");
    assert!(p_dst_b.status.success());
    let dst_a = String::from_utf8_lossy(&p_dst_a.stdout);
    let dst_b = String::from_utf8_lossy(&p_dst_b.stdout);
    assert!(
        dst_a.starts_with("OK dst seed=42 ")
            && dst_a.contains("lost=0")
            && dst_a.contains("orphaned=0"),
        "unexpected --dst 42 output: {dst_a:?}"
    );
    assert_eq!(dst_a, dst_b, "repeated --dst 42 output must be bit-identical");

    let p_dst_c = Command::new(&kv_bin)
        .env_clear()
        .env("PATH", "")
        .args(["--dst", "99"])
        .output()
        .expect("run ultrakv_otp --dst 99");
    assert!(p_dst_c.status.success());
    let dst_c = String::from_utf8_lossy(&p_dst_c.stdout);
    assert!(dst_c.starts_with("OK dst seed=99 ") && dst_c.contains("lost=0"));
    assert_ne!(dst_a, dst_c, "distinct DST seeds should produce distinct output");

    // 6. 1,000-seed `--chaos 1000 24` zero-loss deterministic chaos proof.
    let p_ch1 = Command::new(&kv_bin)
        .env_clear()
        .env("PATH", "")
        .args(["--chaos", "1000", "24"])
        .output()
        .expect("run ultrakv_otp --chaos 1000 24 (A)");
    assert!(
        p_ch1.status.success(),
        "--chaos 1000 24 failed: {}",
        String::from_utf8_lossy(&p_ch1.stderr)
    );
    let p_ch2 = Command::new(&kv_bin)
        .env_clear()
        .env("PATH", "")
        .args(["--chaos", "1000", "24"])
        .output()
        .expect("run ultrakv_otp --chaos 1000 24 (B)");
    assert!(p_ch2.status.success());
    let ch1 = String::from_utf8_lossy(&p_ch1.stdout);
    let ch2 = String::from_utf8_lossy(&p_ch2.stdout);
    assert!(
        ch1.contains("lost=0")
            && ch1.contains("orphaned=0")
            && ch1.contains("recoveries=4882")
            && ch1.contains("digest=0x"),
        "unexpected --chaos 1000 24 output: {ch1:?}"
    );
    let ch1_det = ch1
        .split(" elapsed_us=")
        .next()
        .expect("chaos deterministic prefix");
    let ch2_det = ch2
        .split(" elapsed_us=")
        .next()
        .expect("chaos deterministic prefix");
    assert_eq!(
        ch1_det, ch2_det,
        "1,000-seed --chaos sweep deterministic fields must be bit-identical across runs"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
