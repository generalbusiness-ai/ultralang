use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn ultra_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_ultra"))
}

fn unique_tmp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "ultra_modgraph_{label}_{}_{}_{}",
        std::process::id(),
        nanos,
        n
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

struct DirGuard(PathBuf);
impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(base: &Path, rel: &str, content: &str) -> PathBuf {
    let full = base.join(rel);
    if let Some(p) = full.parent() {
        fs::create_dir_all(p).expect("create parent dirs");
    }
    fs::write(&full, content).expect("write test file");
    full
}

fn run_ultra(args: &[&str]) -> std::process::Output {
    Command::new(ultra_bin())
        .args(args)
        .output()
        .expect("spawn ultra")
}

#[test]
fn std_net_http_unqualified_and_aliased_jit_and_aot() {
    let tmp = unique_tmp_dir("std_http_alias");
    let _guard = DirGuard(tmp.clone());

    let f = write_file(
        &tmp,
        "client.ultra",
        r#"use web/http as h
use web/http/errors as e
use web

io probe_req (msg:h.HttpMsg)
  raw = "GET /hello?x=42 HTTP/1.1\r\nHost: example.com\r\n\r\n"
  return h.http_parse_req raw 47 msg
end

test aliased_http_parse_chunked_and_url
  msg:h.HttpMsg = h.http_msg_new
  n = probe_req msg
  assert_eq n 47
  assert_eq msg.version_minor 1
  assert_eq (e.HTTP_ERR_BAD_REQ) -1
  assert_eq (e.HTTP_OK) 1
  assert_eq (e.HTTP_MAX_HEADERS) 128

  out = bytes_new 64
  wire = "5\r\nHello\r\n0\r\n\r\n"
  assert_eq (h.http_decode_chunked wire 15 out) 15
  assert (str_eq (bytes_ptr out) (bytes_len out) "Hello")

  qval = bytes_new 32
  assert_eq (h.url_query_get "a=1&x=hello+world" 17 "x" 1 qval) 1
  assert (str_eq (bytes_ptr qval) (bytes_len qval) "hello world")

  # Unqualified access also works via `use web` (deduplicated with `web/http`)
  bad = "GET / HTTP/1.1\nHost: a\r\n\r\n"
  assert_eq (http_parse_req bad 26 msg) (e.HTTP_ERR_BAD_REQ)
end
"#,
    );

    let f_str = f.to_str().unwrap();
    let chk = run_ultra(&["check", f_str]);
    assert!(
        chk.status.success(),
        "check failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );

    let jit = run_ultra(&["test", f_str]);
    assert!(
        jit.status.success(),
        "jit test failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    let aot = run_ultra(&["test", f_str, "--aot"]);
    assert!(
        aot.status.success(),
        "aot test failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // Verify private helper in `web/http` cannot be called via alias
    let bad_alias = write_file(
        &tmp,
        "bad_alias.ultra",
        r#"use web/http as h
io main ()
  x = h._hex_val 'a'
  exit x
end
"#,
    );
    let bad_out = run_ultra(&["check", bad_alias.to_str().unwrap()]);
    assert!(!bad_out.status.success(), "must reject private alias call");
    let bad_err = String::from_utf8_lossy(&bad_out.stderr);
    assert!(
        bad_err.contains("does not export `_hex_val`"),
        "expected crisp alias export error, got: {bad_err}"
    );

    // Verify `use std` / `use web` load cleanly and compose with zero collisions
    let std_root = write_file(
        &tmp,
        "std_root.ultra",
        r#"use std
use web

test std_root_reexports
  assert_eq (abs_i64 -7) 7
  msg:HttpMsg = http_msg_new
  assert_eq (http_parse_req "GET / HTTP/1.0\r\n\r\n" 18 msg) 18
end
"#,
    );
    let root_test = run_ultra(&["test", std_root.to_str().unwrap()]);
    assert!(
        root_test.status.success(),
        "`use std` test failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&root_test.stdout),
        String::from_utf8_lossy(&root_test.stderr)
    );
}

#[test]
fn local_nested_library_private_collision_freedom_test_and_aot_build() {
    let tmp = unique_tmp_dir("local_nested");
    let _guard = DirGuard(tmp.clone());

    write_file(
        &tmp,
        "shared.ultra",
        r#"const _SEED = [100]

io _offset ()
  return const_get _SEED 0
end

io shared_tag (x)
  return x + (_offset)
end
"#,
    );

    write_file(
        &tmp,
        "mylib/a.ultra",
        r#"const _MAX = [10]

struct _Box
  v:i64
end

fn _calc (x:i64) -> i64
  x + 3
end

io _helper (x)
  b = alloc _Box
  b.v = (_calc x) + (const_get _MAX 0)
  return b.v
end

io run_a (x)
  return _helper x
end
"#,
    );

    // Identical private names (`_MAX`, `_Box`, `_calc`, `_helper`) with DIFFERENT values!
    write_file(
        &tmp,
        "mylib/b.ultra",
        r#"const _MAX = [200]

struct _Box
  v:i64
  extra:i64
end

fn _calc (x:i64) -> i64
  x * 5
end

io _helper (x)
  b = alloc _Box
  b.v = _calc x
  b.extra = const_get _MAX 0
  return b.v + b.extra
end

io run_b (x)
  return _helper x
end
"#,
    );

    write_file(
        &tmp,
        "mylib/lib.ultra",
        r#"use ./a
use ./b
use ../shared

io combine (x)
  return (run_a x) + (run_b x) + (shared_tag x)
end

test mylib_zero_collision_and_parent_import
  # a: (4 + 3) + 10 = 17
  assert_eq (run_a 4) 17
  # b: (4 * 5) + 200 = 220
  assert_eq (run_b 4) 220
  # shared: 4 + 100 = 104
  assert_eq (shared_tag 4) 104
  # combine: 17 + 220 + 104 = 341
  assert_eq (combine 4) 341
end
"#,
    );

    write_file(
        &tmp,
        "app/main.ultra",
        r#"use ../mylib as ml

io main ()
  res = ml.combine 4
  out = bytes_new 16
  bytes_push_i64 out res
  bytes_push_u8 out '\n'
  io_write 1 (bytes_ptr out) (bytes_len out)
  exit 0
end
"#,
    );

    let mylib_dir = tmp.join("mylib");
    let app_dir = tmp.join("app");

    // 1. `ultra check mylib` works on a library directory with `lib.ultra` (no `main.ultra`)
    let chk_lib = run_ultra(&["check", mylib_dir.to_str().unwrap()]);
    assert!(
        chk_lib.status.success(),
        "check mylib/ failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&chk_lib.stdout),
        String::from_utf8_lossy(&chk_lib.stderr)
    );

    // 2. `ultra test mylib` (JIT & AOT)
    let test_jit = run_ultra(&["test", mylib_dir.to_str().unwrap()]);
    assert!(
        test_jit.status.success(),
        "test mylib/ JIT failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&test_jit.stdout),
        String::from_utf8_lossy(&test_jit.stderr)
    );

    let test_aot = run_ultra(&["test", mylib_dir.to_str().unwrap(), "--aot"]);
    assert!(
        test_aot.status.success(),
        "test mylib/ AOT failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&test_aot.stdout),
        String::from_utf8_lossy(&test_aot.stderr)
    );

    // 3. `ultra build app -o exe` (native standalone binary) & execute!
    let out_exe = tmp.join("app_exe");
    let build = run_ultra(&[
        "build",
        app_dir.to_str().unwrap(),
        "-o",
        out_exe.to_str().unwrap(),
    ]);
    assert!(
        build.status.success(),
        "build app/ failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&out_exe).output().expect("run built app_exe");
    assert!(
        run.status.success(),
        "app_exe failed: stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "341");

    // 4. External caller MUST NOT be able to call `_helper` (neither unqualified nor aliased)
    let bad_unqual = write_file(
        &tmp,
        "bad_unqual.ultra",
        r#"use ./mylib/a
io main ()
  exit (_helper 1)
end
"#,
    );
    let res_u = run_ultra(&["check", bad_unqual.to_str().unwrap()]);
    assert!(
        !res_u.status.success(),
        "external unqualified call to `_helper` must be rejected"
    );

    let bad_qual = write_file(
        &tmp,
        "bad_qual.ultra",
        r#"use ./mylib/a as a
io main ()
  exit (a._helper 1)
end
"#,
    );
    let res_q = run_ultra(&["check", bad_qual.to_str().unwrap()]);
    assert!(
        !res_q.status.success(),
        "external aliased call to `a._helper` must be rejected"
    );
    assert!(
        String::from_utf8_lossy(&res_q.stderr).contains("does not export `_helper`"),
        "expected alias export error, got: {}",
        String::from_utf8_lossy(&res_q.stderr)
    );
}

#[test]
fn explicit_export_whitelist_enforcement() {
    let tmp = unique_tmp_dir("export_whitelist");
    let _guard = DirGuard(tmp.clone());

    write_file(
        &tmp,
        "secret_math.ultra",
        r#"export pub_compute

fn internal_scale (x:i64) -> i64
  x * 10
end

io internal_add (a, b)
  return a + b
end

io pub_compute (x)
  s = internal_scale x
  return internal_add s 7
end

test internal_tests_still_call_private_helpers
  assert_eq (internal_add 2 3) 5
  assert_eq (pub_compute 4) 47
end
"#,
    );

    // Valid caller using exported symbol both aliased and unqualified
    let ok_caller = write_file(
        &tmp,
        "ok_caller.ultra",
        r#"use ./secret_math as sm

test ok_export
  assert_eq (sm.pub_compute 5) 57
  assert_eq (pub_compute 6) 67
end
"#,
    );
    let ok_self = run_ultra(&["test", tmp.join("secret_math.ultra").to_str().unwrap()]);
    assert!(
        ok_self.status.success(),
        "secret_math self test failed:\n{}",
        String::from_utf8_lossy(&ok_self.stderr)
    );
    let ok_run = run_ultra(&["test", ok_caller.to_str().unwrap()]);
    assert!(
        ok_run.status.success(),
        "ok_caller test failed:\n{}",
        String::from_utf8_lossy(&ok_run.stderr)
    );

    // Rejected: aliased call to non-exported `internal_add`
    let bad_alias = write_file(
        &tmp,
        "bad_export_alias.ultra",
        r#"use ./secret_math as sm
io main ()
  exit (sm.internal_add 1 2)
end
"#,
    );
    let r1 = run_ultra(&["check", bad_alias.to_str().unwrap()]);
    assert!(!r1.status.success(), "must reject non-exported aliased call");
    assert!(
        String::from_utf8_lossy(&r1.stderr).contains("does not export `internal_add`"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&r1.stderr)
    );

    // Rejected: unqualified call to non-exported `internal_add` (mangled!)
    let bad_unqual = write_file(
        &tmp,
        "bad_export_unqual.ultra",
        r#"use ./secret_math
io main ()
  exit (internal_add 1 2)
end
"#,
    );
    let r2 = run_ultra(&["check", bad_unqual.to_str().unwrap()]);
    assert!(
        !r2.status.success(),
        "must reject non-exported unqualified call"
    );

    // Rejected: `export` naming a non-existent symbol
    let bad_missing = write_file(
        &tmp,
        "bad_missing_export.ultra",
        r#"export does_not_exist
io real_fn ()
  return 1
end
"#,
    );
    let r3 = run_ultra(&["check", bad_missing.to_str().unwrap()]);
    assert!(!r3.status.success(), "must reject export of missing symbol");
    assert!(
        String::from_utf8_lossy(&r3.stderr).contains("cannot export `does_not_exist`"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&r3.stderr)
    );
}

#[test]
fn diamond_import_deduplication_jit_and_aot() {
    let tmp = unique_tmp_dir("diamond");
    let _guard = DirGuard(tmp.clone());

    write_file(
        &tmp,
        "base.ultra",
        r#"const BASE_TABLE = [11, 22, 33]

struct BaseRec
  x:i64
end

fn base_double (n:i64) -> i64
  n * 2
end

io base_val (idx)
  r = alloc BaseRec
  r.x = const_get BASE_TABLE idx
  return base_double r.x
end
"#,
    );

    write_file(
        &tmp,
        "left.ultra",
        r#"use ./base

io left_val ()
  return base_val 0
end
"#,
    );

    write_file(
        &tmp,
        "right.ultra",
        r#"use ./base as b

io right_val ()
  return b.base_val 2
end
"#,
    );

    let top = write_file(
        &tmp,
        "top.ultra",
        r#"use ./left
use ./right as r
use ./base as b

test diamond_loads_base_once
  # left: 11 * 2 = 22, right: 33 * 2 = 66, base[1]: 22 * 2 = 44
  assert_eq (left_val) 22
  assert_eq (r.right_val) 66
  assert_eq (b.base_val 1) 44
end
"#,
    );

    let t_jit = run_ultra(&["test", top.to_str().unwrap()]);
    assert!(
        t_jit.status.success(),
        "diamond JIT failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&t_jit.stdout),
        String::from_utf8_lossy(&t_jit.stderr)
    );

    let t_aot = run_ultra(&["test", top.to_str().unwrap(), "--aot"]);
    assert!(
        t_aot.status.success(),
        "diamond AOT failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&t_aot.stdout),
        String::from_utf8_lossy(&t_aot.stderr)
    );
}

#[test]
fn cycle_detection_and_ambiguity_diagnostics() {
    let tmp = unique_tmp_dir("cycles_and_ambig");
    let _guard = DirGuard(tmp.clone());

    // 2-node cycle: a -> b -> a
    let a = write_file(
        &tmp,
        "cyc2/a.ultra",
        r#"use ./b
io fa ()
  return 1
end
"#,
    );
    write_file(
        &tmp,
        "cyc2/b.ultra",
        r#"use ./a
io fb ()
  return 2
end
"#,
    );
    let r2 = run_ultra(&["check", a.to_str().unwrap()]);
    assert!(!r2.status.success(), "must reject 2-node cycle");
    let e2 = String::from_utf8_lossy(&r2.stderr);
    assert!(
        e2.contains("import cycle detected:") && e2.contains("a.ultra -> b.ultra -> a.ultra"),
        "expected exact 2-node cycle chain, got: {e2}"
    );

    // 3-node cycle entered from outside: entry -> x -> y -> z -> x
    let entry = write_file(
        &tmp,
        "cyc3/entry.ultra",
        r#"use ./x
io main ()
  exit 0
end
"#,
    );
    write_file(&tmp, "cyc3/x.ultra", "use ./y\nio fx ()\n  return 1\nend\n");
    write_file(&tmp, "cyc3/y.ultra", "use ./z\nio fy ()\n  return 2\nend\n");
    write_file(&tmp, "cyc3/z.ultra", "use ./x\nio fz ()\n  return 3\nend\n");
    let r3 = run_ultra(&["check", entry.to_str().unwrap()]);
    assert!(!r3.status.success(), "must reject 3-node cycle");
    let e3 = String::from_utf8_lossy(&r3.stderr);
    assert!(
        e3.contains("import cycle detected:")
            && e3.contains("x.ultra -> y.ultra -> z.ultra -> x.ultra"),
        "expected exact 3-node cycle chain, got: {e3}"
    );

    // Ambiguity: both `foo.ultra` and `foo/lib.ultra` exist
    let amb = write_file(
        &tmp,
        "ambig/app.ultra",
        r#"use ./foo
io main ()
  exit 0
end
"#,
    );
    write_file(&tmp, "ambig/foo.ultra", "io f ()\n  return 1\nend\n");
    write_file(&tmp, "ambig/foo/lib.ultra", "io f ()\n  return 2\nend\n");
    let r_amb = run_ultra(&["check", amb.to_str().unwrap()]);
    assert!(!r_amb.status.success(), "must reject ambiguous module");
    let e_amb = String::from_utf8_lossy(&r_amb.stderr);
    assert!(
        e_amb.contains("ambiguous module `./foo`"),
        "expected ambiguous module error, got: {e_amb}"
    );
}

#[test]
fn external_zero_registration_lib_discovery_ultra_and_ultrac_native_s3() {
    let tmp = unique_tmp_dir("ext_zero_reg_lib");
    let _guard = DirGuard(tmp.clone());

    // Create a brand-new unregistered external library `<tmp>/lib/custommath/{lib,ops}.ultra`
    // with zero manifest files and zero compiler registration!
    write_file(
        &tmp,
        "lib/custommath/ops.ultra",
        r#"const _BIAS = [5]

io _offset ()
  return const_get _BIAS 0
end

io ops_double (x)
  return x * 2 + (_offset)
end
"#,
    );

    write_file(
        &tmp,
        "lib/custommath/lib.ultra",
        r#"use ./ops

io cm_quad (x)
  return (ops_double x) + (ops_double x)
end
"#,
    );

    // App lives in nested `<tmp>/src/app.ultra`, importing `custommath` (umbrella) and
    // `custommath/ops as co` (diamond-deduplicated aliased submodule) + `std/math`!
    let app = write_file(
        &tmp,
        "src/app.ultra",
        r#"use custommath
use custommath/ops as co
use std/math

io compute (x)
  # ops_double(7) = 19, cm_quad(7) = 38, abs_i64(-3) = 3 -> 60
  return (cm_quad x) + (co.ops_double x) + (abs_i64 -3)
end

test custommath_zero_reg
  assert_eq (co.ops_double 7) 19
  assert_eq (cm_quad 7) 38
  assert_eq (compute 7) 60
end

io main ()
  res = compute 7
  out = bytes_new 16
  bytes_push_i64 out res
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#,
    );
    let app_str = app.to_str().unwrap();

    // 1. Prove Rust `ultra` discovers `<tmp>/lib/custommath` automatically (check, test JIT, test AOT, build+run)
    let chk = run_ultra(&["check", app_str]);
    assert!(
        chk.status.success(),
        "ultra check failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );

    for args in [vec!["test", app_str], vec!["test", "--aot", app_str]] {
        let out = run_ultra(&args);
        assert!(
            out.status.success(),
            "ultra {args:?} failed:\nstdout:{}\nstderr:{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let ultra_exe = tmp.join("app_ultra");
    let bld = run_ultra(&["build", app_str, "-o", ultra_exe.to_str().unwrap()]);
    assert!(
        bld.status.success(),
        "ultra build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let run_out = Command::new(&ultra_exe).output().expect("run ultra_exe");
    assert!(run_out.status.success());
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "60");

    // Also prove `ULTRA_LIB_PATH` resolves `custommath` from a completely unrelated directory!
    let external_dir = unique_tmp_dir("ext_env_lib_caller");
    let _ext_guard = DirGuard(external_dir.clone());
    let env_app = write_file(
        &external_dir,
        "caller.ultra",
        r#"use custommath
use custommath/ops as co

test env_lib_path_custommath
  assert_eq ((cm_quad 4) + (co.ops_double 4)) 39
end
"#,
    );
    let env_out = Command::new(ultra_bin())
        .env("ULTRA_LIB_PATH", tmp.join("lib"))
        .args(["test", env_app.to_str().unwrap()])
        .output()
        .expect("run ultra with ULTRA_LIB_PATH");
    assert!(
        env_out.status.success(),
        "ULTRA_LIB_PATH test failed:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&env_out.stdout),
        String::from_utf8_lossy(&env_out.stderr)
    );

    // 2. Prove zero-`cc` self-hosted `ultrac_native_s3` (built S1->S2->S3 with PATH="") resolves
    //    `use custommath` and `use custommath/ops as co` automatically with ZERO compiler edits!
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64")
    ))]
    {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repo root");
        let ultrac_dir = repo_root.join("examples/ultrac");
        let s1 = tmp.join("ultrac_s1");
        let s2 = tmp.join("ultrac_s2");
        let s3 = tmp.join("ultrac_s3");

        let p1 = Command::new(ultra_bin())
            .current_dir(&repo_root)
            .args([
                "build",
                ultrac_dir.to_str().unwrap(),
                "-o",
                s1.to_str().unwrap(),
            ])
            .output()
            .expect("build ultrac S1");
        assert!(
            p1.status.success(),
            "build ultrac S1 failed: {}",
            String::from_utf8_lossy(&p1.stderr)
        );

        let p2 = Command::new(&s1)
            .current_dir(&repo_root)
            .args([
                "build",
                "--native",
                ultrac_dir.to_str().unwrap(),
                "-o",
                s2.to_str().unwrap(),
            ])
            .output()
            .expect("build ultrac S2");
        assert!(
            p2.status.success(),
            "build ultrac S2 failed: {}",
            String::from_utf8_lossy(&p2.stderr)
        );

        let p3 = Command::new(&s2)
            .current_dir(&repo_root)
            .env_clear()
            .env("PATH", "")
            .args([
                "build",
                "--native",
                ultrac_dir.to_str().unwrap(),
                "-o",
                s3.to_str().unwrap(),
            ])
            .output()
            .expect("build ultrac S3");
        assert!(
            p3.status.success(),
            "build ultrac S3 failed: {}",
            String::from_utf8_lossy(&p3.stderr)
        );
        assert_eq!(
            fs::read(&s2).unwrap(),
            fs::read(&s3).unwrap(),
            "ultrac S2 != S3"
        );

        // Zero-`cc` `ultrac_native_s3`: check, test --native, and build --native on `<tmp>/src/app.ultra`
        // with NO `--lib-dir` flag and `env -i PATH=""` (auto-discovers `<tmp>/lib/custommath` + `<repo>/lib/std`)!
        let uc_chk = Command::new(&s3)
            .current_dir(&repo_root)
            .env_clear()
            .env("PATH", "")
            .args(["check", app_str])
            .output()
            .expect("ultrac_s3 check");
        assert!(
            uc_chk.status.success(),
            "ultrac_s3 check failed: {}",
            String::from_utf8_lossy(&uc_chk.stderr)
        );

        let uc_tst = Command::new(&s3)
            .current_dir(&repo_root)
            .env_clear()
            .env("PATH", "")
            .args(["test", "--native", app_str])
            .output()
            .expect("ultrac_s3 test --native");
        let uc_tst_out = String::from_utf8_lossy(&uc_tst.stdout);
        assert!(
            uc_tst.status.success()
                && uc_tst_out.contains("PASS custommath_zero_reg")
                && !uc_tst_out.contains("FAIL "),
            "ultrac_s3 test --native failed:\nstdout:{uc_tst_out}\nstderr:{}",
            String::from_utf8_lossy(&uc_tst.stderr)
        );

        let uc_exe = tmp.join("app_ultrac_s3");
        let uc_bld = Command::new(&s3)
            .current_dir(&repo_root)
            .env_clear()
            .env("PATH", "")
            .args(["build", "--native", app_str, "-o", uc_exe.to_str().unwrap()])
            .output()
            .expect("ultrac_s3 build --native");
        assert!(
            uc_bld.status.success(),
            "ultrac_s3 build --native failed: {}",
            String::from_utf8_lossy(&uc_bld.stderr)
        );
        let uc_run = Command::new(&uc_exe)
            .env_clear()
            .env("PATH", "")
            .output()
            .expect("run app_ultrac_s3");
        assert!(uc_run.status.success());
        assert_eq!(String::from_utf8_lossy(&uc_run.stdout).trim(), "60");

        // Also prove `ULTRA_LIB_PATH` in zero-`cc` `ultrac_native_s3` from unrelated `external_dir`!
        let uc_env = Command::new(&s3)
            .current_dir(&external_dir)
            .env_clear()
            .env("PATH", "")
            .env("ULTRA_LIB_PATH", tmp.join("lib"))
            .args(["test", "--native", env_app.to_str().unwrap()])
            .output()
            .expect("ultrac_s3 ULTRA_LIB_PATH test");
        assert!(
            uc_env.status.success()
                && String::from_utf8_lossy(&uc_env.stdout).contains("1/1 tests passed"),
            "ultrac_s3 ULTRA_LIB_PATH test failed:\nstdout:{}\nstderr:{}",
            String::from_utf8_lossy(&uc_env.stdout),
            String::from_utf8_lossy(&uc_env.stderr)
        );
    }
}
