use std::path::{Path, PathBuf};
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
        "ultra_oracle_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

/// Promotes all inline `test ... end` blocks of `module` into callable `io` routines
/// and appends an `io main ()` that runs them sequentially (optionally filtered by name prefix).
fn promote_tests_to_main(mut module: Module, filter: Option<&str>) -> (Module, Vec<String>) {
    let tests = std::mem::take(&mut module.tests);
    let mut main_body = Vec::new();
    let mut ran_names = Vec::new();

    for mut t in tests {
        if let Some(pat) = filter
            && !t.name.contains(pat)
        {
            continue;
        }
        let orig_name = t.name.clone();
        let fn_name = format!("__oracle_test_{orig_name}");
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

fn build_example_cli(root: &Path, name: &str, out_dir: &Path) -> PathBuf {
    let src_dir = root.join("examples").join(name);
    let (module, _) = ultra_ir::load_module_path(&src_dir)
        .unwrap_or_else(|e| panic!("load examples/{name}: {e}"));
    assert!(
        module.externs.is_empty(),
        "examples/{name} must remain ext:0"
    );
    let checked = ultra_check::check_module(module)
        .unwrap_or_else(|e| panic!("check examples/{name}: {e}"));
    let exe = out_dir.join(name);
    build_aot_executable(&checked, &[], &exe)
        .unwrap_or_else(|e| panic!("build AOT examples/{name}: {e}"));
    exe
}

fn build_oracle_runner(root: &Path, app: &str, out_dir: &Path) -> PathBuf {
    let oracle_path = root
        .join("examples")
        .join(app)
        .join("tests")
        .join("oracle.ultra");
    let (module, _) = ultra_ir::load_module_path(&oracle_path)
        .unwrap_or_else(|e| panic!("load {}: {e}", oracle_path.display()));
    assert!(
        module.externs.is_empty(),
        "{} must remain ext:0",
        oracle_path.display()
    );
    let filter = format!("{app}_randomized");
    let (runnable, names) = promote_tests_to_main(module, Some(&filter));
    assert_eq!(
        names.len(),
        1,
        "expected exactly 1 randomized oracle test in {} (found {:?})",
        oracle_path.display(),
        names
    );
    let checked = ultra_check::check_module(runnable)
        .unwrap_or_else(|e| panic!("check {}: {e}", oracle_path.display()));
    let exe = out_dir.join(format!("oracle_{app}"));
    build_aot_executable(&checked, &[], &exe)
        .unwrap_or_else(|e| panic!("build AOT oracle_{app}: {e}"));
    exe
}

fn parse_oracle_summary(stdout: &str, expected_tag: &str) -> (i64, i64, String) {
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("ORACLE_PASS ") {
            let mut tag = "";
            let mut seed: Option<i64> = None;
            let mut trials: Option<i64> = None;
            let mut digest: Option<String> = None;
            for tok in rest.split_whitespace() {
                if let Some(v) = tok.strip_prefix("tag=") {
                    tag = v;
                } else if let Some(v) = tok.strip_prefix("seed=") {
                    seed = v.parse::<i64>().ok();
                } else if let Some(v) = tok.strip_prefix("trials=") {
                    trials = v.parse::<i64>().ok();
                } else if let Some(v) = tok.strip_prefix("digest=") {
                    digest = Some(v.to_string());
                }
            }
            if tag == expected_tag
                && let (Some(s), Some(t), Some(d)) = (seed, trials, digest)
            {
                return (s, t, d);
            }
        }
    }
    panic!("missing ORACLE_PASS summary for tag={expected_tag} in stdout:\n{stdout}");
}

#[test]
fn std_oracle_pure_ext0_and_inline_tests_jit_and_aot() {
    let root = repo_root();
    let std_oracle_path = root.join("std").join("oracle.ultra");

    // 1. Verify std/oracle.ultra is 100% pure UltraLang (`ext:0`), has >= 6 inline tests,
    //    and passes full static checking.
    let (module, _) = ultra_ir::load_module_path(&std_oracle_path).expect("load std/oracle.ultra");
    assert!(
        module.externs.is_empty(),
        "std/oracle.ultra must remain 100% pure UltraLang (ext:0)"
    );
    let inline_test_count = module.tests.len();
    assert!(
        inline_test_count >= 6,
        "std/oracle.ultra must have >= 6 inline tests (found {inline_test_count})"
    );

    let (runnable, test_names) = promote_tests_to_main(module, None);
    let checked = ultra_check::check_module(runnable).expect("check std/oracle.ultra");

    // 2. Verify Cranelift JIT compiles all promoted inline tests cleanly.
    let mut jit = UltraJit::new().expect("init UltraJit");
    let stats = jit
        .compile_module(&checked)
        .expect("JIT compile std/oracle.ultra");
    assert!(
        stats.newly_compiled_native > 0,
        "expected Cranelift JIT to compile std/oracle.ultra natively"
    );

    // 3. Build standalone Cranelift AOT test runner and execute all inline tests.
    let work_dir = unique_tmp("std_oracle");
    std::fs::create_dir_all(&work_dir).expect("create temp dir");
    let exe_path = work_dir.join("std_oracle_tests");
    build_aot_executable(&checked, &[], &exe_path).expect("build AOT std/oracle tests");

    let out = Command::new(&exe_path)
        .output()
        .expect("run AOT std/oracle tests");
    assert!(
        out.status.success(),
        "std/oracle.ultra AOT inline tests failed!\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // 4. If host `ultra` binary is present, also verify `ultra test std/oracle.ultra` (JIT).
    let host_ultra = root.join("target").join("release").join("ultra");
    if host_ultra.exists() {
        let jit_out = Command::new(&host_ultra)
            .args(["test", &std_oracle_path.to_string_lossy()])
            .output()
            .expect("run host ultra test std/oracle.ultra");
        assert!(
            jit_out.status.success(),
            "host `ultra test std/oracle.ultra` (JIT) failed!\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&jit_out.stdout),
            String::from_utf8_lossy(&jit_out.stderr)
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
    println!(
        "std_oracle_e2e: PASS ext=0 inline_tests={} ({:?}) jit+aot=OK",
        test_names.len(),
        test_names
    );
}

fn find_jq_binary() -> Option<PathBuf> {
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let cand = dir.join("jq");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for fallback in ["/opt/homebrew/bin/jq", "/usr/local/bin/jq", "/usr/bin/jq"] {
        let p = PathBuf::from(fallback);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[test]
fn oracle_dst_e2e_all_eleven_clis_randomized_and_seed_replay_determinism() {
    let root = repo_root();
    let work_dir = unique_tmp("eleven_clis");
    std::fs::create_dir_all(&work_dir).expect("create temp dir");

    let jq_bin = find_jq_binary();

    // On macOS, verify ALL 10 BSD CLIs byte-for-byte against Apple `/usr/bin/*`
    // (`grep`, `sed`, `wc`, `sort`, `diff`, `shasum`, `gzip`, `awk`, `find`, `tar`),
    // plus `ultrajq` as the 11th CLI whenever system `jq` is available on PATH.
    // On Linux, GNU coreutils/sed/diff/tar/awk differ from BSD formatting/POSIX extensions,
    // so verify GNU-compatible `ultragrep` plus `ultrajq` (when `jq` is installed).
    #[cfg(target_os = "macos")]
    let mut apps: Vec<(&str, i64)> = vec![
        ("ultragrep", 1000),
        ("ultrawc", 2000),
        ("ultrasort", 3000),
        ("ultradiff", 4000),
        ("ultrased", 5000),
        ("ultrashasum", 6000),
        ("ultragzip", 7000),
        ("ultraawk", 8000),
        ("ultrafind", 9000),
        ("ultratar", 10000),
    ];
    #[cfg(not(target_os = "macos"))]
    let mut apps: Vec<(&str, i64)> = vec![("ultragrep", 1000)];

    if jq_bin.is_some() {
        apps.push(("ultrajq", 11000));
    } else {
        println!("  SKIP ultrajq     | system `jq` not found on PATH");
    }

    let trials_per_cli = 20_i64;
    let expected_total_trials = (apps.len() as i64) * trials_per_cli;

    let mut total_trials = 0_i64;
    for &(app, default_seed) in &apps {
        let cli_bin = build_example_cli(&root, app, &work_dir);
        let oracle_bin = build_oracle_runner(&root, app, &work_dir);

        // 1. Run 20 deterministic randomized differential trials per CLI (= 220 fast CI trials!).
        let mut cmd1 = Command::new(&oracle_bin);
        cmd1.env("ULTRA_ORACLE_BIN", &cli_bin)
            .env("ULTRA_DST_SEED", default_seed.to_string())
            .env("ULTRA_DST_SEEDS", trials_per_cli.to_string())
            .env("ULTRA_ORACLE_VERBOSE", "1");
        if app == "ultrajq"
            && let Some(ref jq_path) = jq_bin
        {
            cmd1.env("ULTRA_JQ_REF", jq_path);
        }
        let run1 = cmd1
            .output()
            .unwrap_or_else(|e| panic!("run oracle_{app}: {e}"));
        assert!(
            run1.status.success(),
            "oracle_{app} ({trials_per_cli} randomized trials) FAILED!\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&run1.stdout),
            String::from_utf8_lossy(&run1.stderr)
        );
        let stdout1 = String::from_utf8_lossy(&run1.stdout);
        let stderr1 = String::from_utf8_lossy(&run1.stderr);
        assert!(
            stdout1.contains("ORACLE_PASS "),
            "oracle_{app} exited 0 without ORACLE_PASS!\nstdout:\n{stdout1}\nstderr:\n{stderr1}"
        );
        let (seed1, trials1, digest1) = parse_oracle_summary(&stdout1, app);
        assert_eq!(seed1, default_seed);
        assert_eq!(trials1, trials_per_cli);
        total_trials += trials1;

        // 2. Verify strict seed-replay determinism: identical seed => identical trial count & digest!
        let mut cmd_a = Command::new(&oracle_bin);
        cmd_a
            .env("ULTRA_ORACLE_BIN", &cli_bin)
            .env("ULTRA_DST_SEED", "777")
            .env("ULTRA_DST_SEEDS", "5")
            .env("ULTRA_ORACLE_VERBOSE", "1");
        if app == "ultrajq"
            && let Some(ref jq_path) = jq_bin
        {
            cmd_a.env("ULTRA_JQ_REF", jq_path);
        }
        let replay_a = cmd_a
            .output()
            .unwrap_or_else(|e| panic!("replay A oracle_{app}: {e}"));
        assert!(
            replay_a.status.success(),
            "replay A oracle_{app} failed:\n{}",
            String::from_utf8_lossy(&replay_a.stderr)
        );
        let mut cmd_b = Command::new(&oracle_bin);
        cmd_b
            .env("ULTRA_ORACLE_BIN", &cli_bin)
            .env("ULTRA_DST_SEED", "777")
            .env("ULTRA_DST_SEEDS", "5")
            .env("ULTRA_ORACLE_VERBOSE", "1");
        if app == "ultrajq"
            && let Some(ref jq_path) = jq_bin
        {
            cmd_b.env("ULTRA_JQ_REF", jq_path);
        }
        let replay_b = cmd_b
            .output()
            .unwrap_or_else(|e| panic!("replay B oracle_{app}: {e}"));
        assert!(
            replay_b.status.success(),
            "replay B oracle_{app} failed:\n{}",
            String::from_utf8_lossy(&replay_b.stderr)
        );

        let (sa, ta, da) = parse_oracle_summary(&String::from_utf8_lossy(&replay_a.stdout), app);
        let (sb, tb, db) = parse_oracle_summary(&String::from_utf8_lossy(&replay_b.stdout), app);
        assert_eq!(sa, 777);
        assert_eq!(sb, 777);
        assert_eq!(ta, 5);
        assert_eq!(tb, 5);
        assert_eq!(
            da, db,
            "seed-replay digest mismatch for {app} at seed=777: {da} != {db}"
        );

        println!(
            "  PASS {app:<11} | {trials_per_cli}/{trials_per_cli} randomized trials (seed={seed1} digest={digest1}) | replay@777={da} (bit-for-bit identical)"
        );
    }

    let _ = std::fs::remove_dir_all(&work_dir);
    assert_eq!(total_trials, expected_total_trials);
    println!(
        "oracle_dst_e2e: ALL {n}/{n} CLIs PASSED ({total_trials}/{expected_total_trials} randomized trials + {n}/{n} seed-replay determinism)",
        n = apps.len()
    );
}
