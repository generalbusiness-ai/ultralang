use std::path::PathBuf;
use std::process::Command;
use ultra_ir::{IoDef, IoExpr, IoStmt, Module};
use ultra_jit::UltraJit;
use ultra_jit::aot::build_aot_executable;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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
        "ultra_html_e2e_{label}_{}_{}",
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
fn std_html_purity_registration_and_exhaustive_check() {
    let root = repo_root();
    let html_path = root.join("lib/web/html.ultra");
    let (module, _) = ultra_ir::load_module_path(&html_path).expect("load std/html.ultra");
    assert!(
        module.externs.is_empty(),
        "std/html.ultra must be 100% pure UltraLang (ext:0)"
    );
    assert!(
        module.tests.len() >= 6,
        "std/html.ultra expected >= 6 inline tests (found {})",
        module.tests.len()
    );
    let checked = ultra_check::check_module(module).expect("check std/html.ultra");
    let proof = ultra_check::model_check(&checked, ultra_check::ModelCheckConfig::default())
        .expect("model check std/html.ultra");
    assert!(
        proof.exhaustive,
        "std/html.ultra must verify with exhaustive:true"
    );

    // Verify `use web/html` resolves directly via embedded STD_MODULES registry.
    let caller_src = r#"use web/html

state PageTab
reg tab 0..1 0
inv valid_tab expr tab >= 0 && tab <= 1
tx SET_TAB (v:0..1)
  guard v >= 0 && v <= 1
  tab = v

io build_snippet (out:bytes) -> i64
  tag = bytes_new 8
  bytes_push tag "p" 1
  attrs = bytes_new 32
  html_attr_s attrs "class" "lead \"safe\""
  txt = bytes_new 32
  bytes_push txt "<script>x&'y'</script>" 22
  html_text_el out tag attrs txt
  return bytes_len out
"#;
    let parsed = ultra_ir::parse_module(caller_src).expect("parse `use web/html` caller");
    assert!(parsed.externs.is_empty(), "use web/html must remain ext:0");
    let checked_caller = ultra_check::check_module(parsed).expect("check `use web/html` caller");
    let caller_proof =
        ultra_check::model_check(&checked_caller, ultra_check::ModelCheckConfig::default())
            .expect("model check `use web/html` caller");
    assert!(
        caller_proof.exhaustive,
        "caller with state machine must verify with exhaustive:true"
    );
    assert_eq!(caller_proof.states_explored, 2);
}

#[test]
fn std_html_inline_tests_jit_aot_and_zero_cc_native_parity() {
    let root = repo_root();
    let html_path = root.join("lib/web/html.ultra");
    let work_dir = unique_tmp("inline_parity");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    // 1. Cranelift JIT + AOT inline test parity
    let (module, _) = ultra_ir::load_module_path(&html_path).expect("load std/html.ultra");
    let (runnable, names) = promote_tests_to_main(module);
    let checked = ultra_check::check_module(runnable).expect("check promoted std/html.ultra");
    let mut jit = UltraJit::new().expect("init UltraJit");
    let stats = jit
        .compile_module(&checked)
        .expect("JIT compile std/html.ultra");
    assert!(
        stats.newly_compiled_native > 0,
        "expected Cranelift JIT native compilation for std/html.ultra"
    );

    let tests_exe = work_dir.join("std_html_tests_aot");
    build_aot_executable(&checked, &[], &tests_exe).expect("build AOT tests exe");
    let out = Command::new(&tests_exe)
        .output()
        .expect("run AOT inline tests");
    assert!(
        out.status.success(),
        "std/html AOT inline tests ({names:?}) failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // 2. End-to-end `use web/html` document + SVG generation via AOT executable
    let driver_src = r#"use web/html

io main ()
  title = bytes_new 32
  bytes_push title "Ultra <v0.74> & HTML" 20
  head = bytes_new 64
  html_void_s head "meta" "name=\"viewport\" content=\"width=device-width\""
  body = bytes_new 256
  html_open_s body "section" "id=\"hero\""
  html_text_s body "h1" "class=\"t\"" "Proof <before> \"run\""
  html_open_s body "svg" "viewBox=\"0 0 16 16\""
  html_el_s body "circle" "cx=\"8\" cy=\"8\" r=\"6\"" ""
  html_close_s body "svg"
  html_close_s body "section"

  doc = bytes_new 512
  html_doc doc title head body
  io_write 1 (bytes_ptr doc) (bytes_len doc)
  return 0
"#;
    let driver_path = work_dir.join("driver.ultra");
    std::fs::write(&driver_path, driver_src).expect("write driver.ultra");

    let parsed_drv = ultra_ir::parse_module(driver_src).expect("parse driver");
    assert!(parsed_drv.externs.is_empty());
    let checked_drv = ultra_check::check_module(parsed_drv).expect("check driver");
    let drv_exe = work_dir.join("driver_aot");
    build_aot_executable(&checked_drv, &[], &drv_exe).expect("build driver AOT");
    let drv_out = Command::new(&drv_exe).output().expect("run driver AOT");
    assert!(drv_out.status.success(), "driver AOT failed");

    let expected = concat!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">",
        "<title>Ultra &lt;v0.74&gt; &amp; HTML</title>",
        "<meta name=\"viewport\" content=\"width=device-width\">",
        "</head><body>",
        "<section id=\"hero\"><h1 class=\"t\">Proof &lt;before&gt; &quot;run&quot;</h1>",
        "<svg viewBox=\"0 0 16 16\"><circle cx=\"8\" cy=\"8\" r=\"6\"></circle></svg>",
        "</section></body></html>"
    );
    assert_eq!(
        String::from_utf8_lossy(&drv_out.stdout),
        expected,
        "AOT rendered HTML must match exact XSS-escaped output"
    );

    // 3. If zero-cc self-hosted `ultrac` is present, verify zero-cc native test + native build parity!
    let ultrac_candidates = [
        PathBuf::from("/tmp/ultrac_native_s3"),
        root.join("target/release/ultrac"),
    ];
    if let Some(ultrac) = ultrac_candidates.into_iter().find(|p| p.exists()) {
        let std_dir = root.join("lib");
        let t_out = Command::new(&ultrac)
            .args(["test", "--native"])
            .arg(&html_path)
            .arg("--lib-dir")
            .arg(&std_dir)
            .output()
            .expect("run ultrac test --native std/html.ultra");
        assert!(
            t_out.status.success(),
            "zero-cc ultrac test --native std/html.ultra failed:\n{}\n{}",
            String::from_utf8_lossy(&t_out.stdout),
            String::from_utf8_lossy(&t_out.stderr)
        );

        let native_exe = work_dir.join("driver_zero_cc");
        let b_out = Command::new(&ultrac)
            .args(["build", "--native"])
            .arg(&driver_path)
            .arg("-o")
            .arg(&native_exe)
            .arg("--lib-dir")
            .arg(&std_dir)
            .output()
            .expect("run ultrac build --native");
        assert!(
            b_out.status.success(),
            "zero-cc ultrac build --native driver failed:\n{}\n{}",
            String::from_utf8_lossy(&b_out.stdout),
            String::from_utf8_lossy(&b_out.stderr)
        );

        let n_run = Command::new(&native_exe)
            .output()
            .expect("run zero-cc native driver");
        assert!(n_run.status.success(), "zero-cc native driver exited non-zero");
        assert_eq!(
            String::from_utf8_lossy(&n_run.stdout),
            expected,
            "zero-cc native build must match AOT HTML output byte-for-byte"
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}
