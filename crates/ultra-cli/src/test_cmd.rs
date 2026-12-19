use std::env;
#[cfg(unix)]
use std::fs::{self, OpenOptions};
#[cfg(not(unix))]
use std::fs;
#[cfg(unix)]
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use ultra_check::{ModelCheckConfig, check_module, model_check};
use ultra_ir::{
    BinOp, IoArg, IoDef, IoExpr, IoStmt, Module, load_module_path, pack_module,
};
use ultra_rt::LiveRuntime;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_tmp_path(prefix: &str) -> PathBuf {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    env::temp_dir().join(format!("{prefix}_{}_{}_{}", process::id(), nanos, seq))
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn capture_stderr<T, F: FnOnce() -> T>(f: F) -> (T, String) {
    use std::os::unix::io::AsRawFd;

    unsafe extern "C" {
        fn dup(fd: i32) -> i32;
        fn dup2(oldfd: i32, newfd: i32) -> i32;
        fn close(fd: i32) -> i32;
    }

    struct FdRestore(i32);
    impl Drop for FdRestore {
        fn drop(&mut self) {
            let _ = io::stderr().flush();
            if self.0 >= 0 {
                unsafe {
                    let _ = dup2(self.0, 2);
                    let _ = close(self.0);
                }
            }
        }
    }

    let tmp_path = unique_tmp_path("ultra_test_stderr");
    let _tmp_guard = TempFileGuard(tmp_path.clone());
    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp_path)
    else {
        return (f(), String::new());
    };

    let _ = io::stderr().flush();
    let saved_fd = unsafe { dup(2) };
    if saved_fd < 0 {
        return (f(), String::new());
    }
    let _restore = FdRestore(saved_fd);
    if unsafe { dup2(file.as_raw_fd(), 2) } < 0 {
        return (f(), String::new());
    }

    let res = f();
    drop(_restore);

    let mut captured = String::new();
    let _ = file.seek(SeekFrom::Start(0));
    let _ = file.read_to_string(&mut captured);
    (res, captured)
}

#[cfg(not(unix))]
fn capture_stderr<T, F: FnOnce() -> T>(f: F) -> (T, String) {
    (f(), String::new())
}

fn format_failure_reason(code: i64, stderr: &str) -> String {
    for line in stderr.lines() {
        if let Some(rest) = line.strip_prefix("ASSERT_FAIL:") {
            if let Some((ln, reason)) = rest.split_once(':') {
                return format!("line {ln}: {reason}");
            }
            return rest.to_string();
        }
    }
    let trimmed = stderr.trim();
    if !trimmed.is_empty() {
        trimmed.lines().next().unwrap_or(trimmed).to_string()
    } else {
        format!("exited with non-zero code {code}")
    }
}

fn collect_ultra_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("read_dir `{}`: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();
    for fp in entries {
        let name = fp.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') {
            continue;
        }
        if fp.is_dir() {
            collect_ultra_files_recursive(&fp, out)?;
        } else if fp.is_file() && fp.extension().and_then(|e| e.to_str()) == Some("ultra") {
            out.push(fp);
        }
    }
    Ok(())
}

fn expand_test_targets(raw_paths: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut targets = Vec::new();
    for raw in raw_paths {
        let p = Path::new(raw);
        if p.is_dir() && !p.join("main.ultra").is_file() {
            let mut files = Vec::new();
            collect_ultra_files_recursive(p, &mut files)?;
            if files.is_empty() {
                return Err(format!("no `.ultra` files found in `{}`", p.display()));
            }
            targets.extend(files);
        } else {
            targets.push(p.to_path_buf());
        }
    }
    Ok(targets)
}

fn build_jit_test_module(base: &Module, selected: &[&IoDef]) -> Module {
    let mut m = base.clone();
    m.tests.clear();
    for (idx, t) in selected.iter().enumerate() {
        let mut entry = (*t).clone();
        entry.name = format!("__ultra_test_{idx}");
        m.ios.push(entry);
    }
    m
}

fn build_aot_test_module(base: &Module, selected: &[&IoDef]) -> Module {
    let mut m = base.clone();
    m.tests.clear();
    m.ios.retain(|io| io.name != "main");
    for (idx, t) in selected.iter().enumerate() {
        let mut entry = (*t).clone();
        entry.name = format!("__ultra_test_{idx}");
        m.ios.push(entry);
    }

    // Synthesize `io main ()` dispatcher: reads test index from argv[1] (`arg_ptr 0` / `arg_len 0`),
    // calls `__ultra_test_<idx>`, and exits with its return code (0 = pass, 1 = fail).
    let mut body = vec![
        IoStmt::Let {
            name: "__ap".into(),
            expr: IoExpr::ArgPtr {
                index: IoArg::Lit(0),
            },
        },
        IoStmt::Let {
            name: "__al".into(),
            expr: IoExpr::ArgLen {
                index: IoArg::Lit(0),
            },
        },
        IoStmt::Let {
            name: "__idx".into(),
            expr: IoExpr::ParseI64 {
                ptr: IoArg::Var("__ap".into()),
                len: IoArg::Var("__al".into()),
            },
        },
    ];
    for idx in 0..selected.len() {
        let cond_var = format!("__is_{idx}");
        let rc_var = format!("__rc_{idx}");
        body.push(IoStmt::Let {
            name: cond_var.clone(),
            expr: IoExpr::Bin {
                op: BinOp::Eq,
                a: IoArg::Var("__idx".into()),
                b: IoArg::Lit(idx as i64),
            },
        });
        body.push(IoStmt::If {
            cond: IoArg::Var(cond_var),
            body: vec![
                IoStmt::Let {
                    name: rc_var.clone(),
                    expr: IoExpr::IoCall {
                        func: format!("__ultra_test_{idx}"),
                        args: Vec::new(),
                    },
                },
                IoStmt::Exit {
                    code: IoArg::Var(rc_var),
                },
            ],
            else_body: Vec::new(),
        });
    }
    body.push(IoStmt::Exit {
        code: IoArg::Lit(2),
    });

    m.ios.push(IoDef {
        name: "main".into(),
        params: Vec::new(),
        param_structs: Vec::new(),
        param_arrays: Vec::new(),
        body,
    });
    m
}

fn format_test_label(target: &Path, multi_target: bool, test_name: &str) -> String {
    if multi_target {
        format!("{}::{test_name}", target.display())
    } else {
        test_name.to_string()
    }
}

fn run_target_jit(
    target: &Path,
    multi_target: bool,
    base: &Module,
    selected: &[&IoDef],
    passed: &mut usize,
    failed: &mut usize,
) -> Result<(), String> {
    let test_mod = build_jit_test_module(base, selected);
    let packed = pack_module(&test_mod).map_err(|e| format!("pack test module: {e}"))?;
    let fast_mc = ModelCheckConfig {
        max_states: 0,
        ..ModelCheckConfig::default()
    };

    // Stateless modules have no `StateSnapshot` to leak across tests and `run_io` allocates a
    // fresh `BufPool` + stack per call, so one JIT boot executes all tests in microseconds.
    // Stateful modules boot a fresh `LiveRuntime` per test so `tx` mutations never leak.
    let mut shared_rt = if base.state.is_none() {
        let (rt, _) = LiveRuntime::boot_bytes_lazy(&packed, fast_mc)
            .map_err(|e| format!("boot test runtime: {e}"))?;
        Some(rt)
    } else {
        None
    };

    for (idx, t) in selected.iter().enumerate() {
        let entry = format!("__ultra_test_{idx}");
        let label = format_test_label(target, multi_target, &t.name);
        let t_start = Instant::now();

        let (run_res, stderr) = if let Some(rt) = shared_rt.as_mut() {
            capture_stderr(|| rt.run_io(&entry, &[], None))
        } else {
            let (mut rt, _) = LiveRuntime::boot_bytes_lazy(&packed, fast_mc)
                .map_err(|e| format!("boot test runtime for `{}`: {e}", t.name))?;
            capture_stderr(|| rt.run_io(&entry, &[], None))
        };

        let ms = t_start.elapsed().as_secs_f64() * 1000.0;
        match run_res {
            Ok(0) => {
                *passed += 1;
                println!("PASS {label} ({ms:.2}ms)");
            }
            Ok(code) => {
                *failed += 1;
                let reason = format_failure_reason(code, &stderr);
                println!("FAIL {label} ({ms:.2}ms): {reason}");
            }
            Err(e) => {
                *failed += 1;
                println!("FAIL {label} ({ms:.2}ms): runtime error: {e}");
            }
        }
    }
    Ok(())
}

fn run_target_aot(
    target: &Path,
    multi_target: bool,
    base: &Module,
    selected: &[&IoDef],
    passed: &mut usize,
    failed: &mut usize,
) -> Result<(), String> {
    let aot_mod = build_aot_test_module(base, selected);
    let aot_checked = check_module(aot_mod).map_err(|e| format!("aot test check: {e}"))?;
    if !ultra_jit::aot::is_aot_eligible(&aot_checked) {
        return Err(format!(
            "`{}` is not AOT-eligible (uses array fn kernels or hotswap_poll)",
            target.display()
        ));
    }
    let aot_packed =
        pack_module(&aot_checked.module).map_err(|e| format!("pack aot test module: {e}"))?;
    let exe_path = unique_tmp_path("ultra_test_aot");
    let _exe_guard = TempFileGuard(exe_path.clone());
    ultra_jit::aot::build_aot_executable(&aot_checked, &aot_packed, &exe_path)
        .map_err(|e| format!("build aot test runner: {e}"))?;

    for (idx, t) in selected.iter().enumerate() {
        let label = format_test_label(target, multi_target, &t.name);
        let t_start = Instant::now();
        let output = Command::new(&exe_path)
            .arg(idx.to_string())
            .output()
            .map_err(|e| format!("run aot test `{}`: {e}", t.name))?;
        let ms = t_start.elapsed().as_secs_f64() * 1000.0;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() {
            *passed += 1;
            println!("PASS {label} ({ms:.2}ms)");
        } else {
            *failed += 1;
            let code = i64::from(output.status.code().unwrap_or(1));
            let reason = format_failure_reason(code, &stderr);
            println!("FAIL {label} ({ms:.2}ms): {reason}");
        }
    }
    Ok(())
}

pub fn cmd_test(args: &[String]) {
    let mut filter: Option<String> = None;
    let mut aot_mode = false;
    let mut raw_paths: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "usage: ultra test <path...> [--filter <pat>] [--aot]\n\
                     \n\
                     options:\n\
                     \x20 --filter <pat>  Run only tests whose name contains <pat>\n\
                     \x20 --aot           Compile and execute tests as a native AOT binary"
                );
                return;
            }
            "--aot" => {
                aot_mode = true;
                i += 1;
            }
            "--filter" | "-f" => {
                let Some(pat) = args.get(i + 1) else {
                    eprintln!("ERR `--filter` requires a pattern argument");
                    process::exit(2);
                };
                filter = Some(pat.clone());
                i += 2;
            }
            s if s.starts_with("--filter=") => {
                filter = Some(s.trim_start_matches("--filter=").to_string());
                i += 1;
            }
            s if s.starts_with('-') => {
                eprintln!("ERR unknown option `{s}`");
                eprintln!("usage: ultra test <path...> [--filter <pat>] [--aot]");
                process::exit(2);
            }
            s => {
                raw_paths.push(s.to_string());
                i += 1;
            }
        }
    }

    if raw_paths.is_empty() {
        eprintln!("usage: ultra test <path...> [--filter <pat>] [--aot]");
        process::exit(2);
    }

    let targets = match expand_test_targets(&raw_paths) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("ERR test: {e}");
            process::exit(1);
        }
    };
    let multi_target = targets.len() > 1;
    let total_start = Instant::now();
    let mut passed = 0usize;
    let mut failed = 0usize;

    for target in &targets {
        let (module, _) = match load_module_path(target) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("ERR load `{}`: {e}", target.display());
                process::exit(1);
            }
        };
        let checked = match check_module(module) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ERR check `{}`: {e}", target.display());
                process::exit(1);
            }
        };
        if let Err(fail) = model_check(&checked, ModelCheckConfig::default()) {
            eprintln!(
                "ERR inv `{}` violated in `{}`: {}",
                fail.invariant,
                target.display(),
                fail.reason
            );
            eprintln!("state: {}", fail.failing_state);
            process::exit(1);
        }

        let selected: Vec<&IoDef> = checked
            .module
            .tests
            .iter()
            .filter(|t| filter.as_deref().is_none_or(|pat| t.name.contains(pat)))
            .collect();
        if selected.is_empty() {
            continue;
        }

        let res = if aot_mode {
            run_target_aot(
                target,
                multi_target,
                &checked.module,
                &selected,
                &mut passed,
                &mut failed,
            )
        } else {
            run_target_jit(
                target,
                multi_target,
                &checked.module,
                &selected,
                &mut passed,
                &mut failed,
            )
        };
        if let Err(e) = res {
            eprintln!("ERR test `{}`: {e}", target.display());
            process::exit(1);
        }
    }

    let mode = if aot_mode { "aot" } else { "jit" };
    let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;
    if failed == 0 {
        println!("OK tests: {passed} passed, 0 failed ({mode} | {total_ms:.1}ms)");
    } else {
        println!("FAIL tests: {passed} passed, {failed} failed ({mode} | {total_ms:.1}ms)");
        process::exit(1);
    }
}
