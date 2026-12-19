use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::Instant;
use ultra_check::{ModelCheckConfig, check_module, model_check};
use ultra_jit::{IoHostVtable, NativeEffectfulIoFn, NativeIoFn, UltraJit};

const CHECKER_STD_SRC: &str = include_str!("../../../lib/std/checker.ultra");

const REAL_SCHEMAS: &[(&str, &str, usize)] = &[
    (
        "examples/ultrac/schema.ultra",
        include_str!("../../../examples/ultrac/schema.ultra"),
        36,
    ),
    (
        "examples/ultratar/schema.ultra",
        include_str!("../../../examples/ultratar/schema.ultra"),
        37,
    ),
    (
        "examples/ultrawc/schema.ultra",
        include_str!("../../../examples/ultrawc/schema.ultra"),
        0,
    ),
    (
        "examples/ultradiff/schema.ultra",
        include_str!("../../../examples/ultradiff/schema.ultra"),
        9,
    ),
    (
        "examples/ultrasort/schema.ultra",
        include_str!("../../../examples/ultrasort/schema.ultra"),
        0,
    ),
    (
        "examples/ultrased/schema.ultra",
        include_str!("../../../examples/ultrased/schema.ultra"),
        5,
    ),
    (
        "examples/ultragrep/schema.ultra",
        include_str!("../../../examples/ultragrep/schema.ultra"),
        9,
    ),
    (
        "examples/ultrashasum/schema.ultra",
        include_str!("../../../examples/ultrashasum/schema.ultra"),
        25,
    ),
    (
        "examples/ultragzip/schema.ultra",
        include_str!("../../../examples/ultragzip/schema.ultra"),
        31,
    ),
    (
        "examples/ultrafind/schema.ultra",
        include_str!("../../../examples/ultrafind/schema.ultra"),
        5,
    ),
    (
        "examples/ultraawk/schema.ultra",
        include_str!("../../../examples/ultraawk/schema.ultra"),
        17,
    ),
];

/// Thin pure-UltraLang harness wrapper appended to `std/checker.ultra` so Rust tests can
/// read back `bytes` outputs (`violated_inv`, `trace`, `summary`, `err`) cleanly via `mem_copy`.
const HARNESS_WRAPPERS: &str = r#"
io __e2e_copy_bytes (src:bytes, dst_ptr, dst_cap)
  n = bytes_len src
  if n > dst_cap
    n = dst_cap
  end
  if n > 0
    mem_copy dst_ptr (bytes_ptr src) n
  end
  return n

io __e2e_get_viol (ch:UltraChecker, dst_ptr, dst_cap)
  b = bytes_new 128
  checker_violated_inv ch b
  return __e2e_copy_bytes b dst_ptr dst_cap

io __e2e_get_trace (ch:UltraChecker, dst_ptr, dst_cap)
  b = bytes_new 256
  checker_trace ch b
  return __e2e_copy_bytes b dst_ptr dst_cap

io __e2e_get_summary (ch:UltraChecker, dst_ptr, dst_cap)
  b = bytes_new 256
  checker_summary ch b
  return __e2e_copy_bytes b dst_ptr dst_cap
"#;

#[derive(Clone, Copy)]
enum CompiledIoEntry {
    Pure(NativeIoFn),
    Effectful(NativeEffectfulIoFn),
}

struct JitDispatchCtx {
    ios: Vec<CompiledIoEntry>,
    bufs: Vec<Box<[u8]>>,
}

extern "C" fn stub_reg_get(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn stub_tbl_has(_: *mut c_void, _: usize, _: i64) -> i64 {
    0
}
extern "C" fn stub_tbl_get(_: *mut c_void, _: usize, _: i64, _: usize) -> i64 {
    0
}
extern "C" fn stub_tbl_count(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn stub_rel_count(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn stub_step_tx(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
extern "C" fn stub_ext_call(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
#[allow(unsafe_code)]
extern "C" fn host_io_call(
    ctx: *mut c_void,
    io_idx: usize,
    args_ptr: *const i64,
    _argc: usize,
) -> i64 {
    // SAFETY: `ctx` points to a valid `JitDispatchCtx`; copy entry before recursing so no
    // reference to `JitDispatchCtx` overlaps a nested `host_buf_alloc` mutable borrow.
    let entry = unsafe { (&*ctx.cast::<JitDispatchCtx>()).ios[io_idx] };
    match entry {
        CompiledIoEntry::Pure(f) => f(args_ptr),
        CompiledIoEntry::Effectful(f) => f(ctx, &TEST_VTABLE, args_ptr),
    }
}
extern "C" fn stub_fn_call(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
#[allow(unsafe_code)]
extern "C" fn host_buf_alloc(ctx: *mut c_void, size: usize) -> i64 {
    // SAFETY: `ctx` points to a valid `JitDispatchCtx` for the duration of `CompiledChecker::call`.
    let dispatch = unsafe { &mut *(ctx as *mut JitDispatchCtx) };
    let mut buf = vec![0u8; size.max(8)].into_boxed_slice();
    let ptr = buf.as_mut_ptr() as i64;
    dispatch.bufs.push(buf);
    ptr
}
#[allow(unsafe_code)]
extern "C" fn host_buf_op(_: *mut c_void, kind: u32, buf_ptr: i64, off: i64, val: i64) -> i64 {
    if buf_ptr == 0 || off < 0 {
        return 0;
    }
    let p = (buf_ptr as usize + off as usize) as *mut u8;
    // SAFETY: `buf_ptr` was allocated by `host_buf_alloc` with sufficient space for the struct field.
    unsafe {
        match kind {
            0 => {
                p.cast::<i32>().write_unaligned(val as i32);
                0
            }
            1 => {
                p.cast::<i64>().write_unaligned(val);
                0
            }
            2 => {
                p.write(val as u8);
                0
            }
            3 => i64::from(p.cast::<u32>().read_unaligned()),
            4 => p.cast::<i64>().read_unaligned(),
            5 => i64::from(p.read()),
            _ => 0,
        }
    }
}
extern "C" fn stub_arg_op(_: *mut c_void, _: u32, _: i64) -> i64 {
    0
}
extern "C" fn stub_hotswap_poll(_: *mut c_void) -> i64 {
    0
}
extern "C" fn stub_for_tbl_begin(_: *mut c_void, _: usize, _: *mut i64) -> *const i64 {
    std::ptr::null()
}
extern "C" fn stub_for_tbl_end(_: *mut c_void) {}

static TEST_VTABLE: IoHostVtable = IoHostVtable {
    reg_get: stub_reg_get,
    tbl_has: stub_tbl_has,
    tbl_get: stub_tbl_get,
    tbl_count: stub_tbl_count,
    rel_count: stub_rel_count,
    step_tx: stub_step_tx,
    ext_call: stub_ext_call,
    io_call: host_io_call,
    fn_call: stub_fn_call,
    buf_alloc: host_buf_alloc,
    buf_op: host_buf_op,
    arg_op: stub_arg_op,
    hotswap_poll: stub_hotswap_poll,
    for_tbl_begin: stub_for_tbl_begin,
    for_tbl_end: stub_for_tbl_end,
};

struct CompiledChecker {
    _jit: UltraJit,
    ctx: Box<JitDispatchCtx>,
    by_name: HashMap<String, usize>,
}

#[derive(Debug)]
struct UltraCheckOutcome {
    ok: i64,
    states: usize,
    exhaustive: bool,
    txs: usize,
    invs: usize,
    violated_inv: String,
    trace: String,
    summary: String,
    elapsed_us: u64,
}

impl CompiledChecker {
    fn compile() -> Self {
        // Verify std/checker.ultra itself is 100% pure UltraLang (ext:0).
        let std_mod = ultra_ir::parse_module(CHECKER_STD_SRC).expect("parse std/checker.ultra");
        assert!(
            std_mod.externs.is_empty(),
            "std/checker.ultra must have ext:0 (zero C externs)"
        );

        let full_src = format!("{CHECKER_STD_SRC}\n{HARNESS_WRAPPERS}");
        let module = ultra_ir::parse_module(&full_src).expect("parse checker harness module");
        assert!(module.externs.is_empty());
        let checked = check_module(module).expect("typecheck checker harness module");
        let hash = checked.module.content_hash();

        let mut jit = UltraJit::new().expect("create UltraJit");
        jit.compile_module(&checked)
            .expect("JIT-compile std/checker.ultra");

        let mut ios = Vec::with_capacity(checked.module.ios.len());
        let mut by_name = HashMap::with_capacity(checked.module.ios.len());
        for (idx, io_def) in checked.module.ios.iter().enumerate() {
            let entry = if let Some(f) = jit.get_native_io(hash, &io_def.name) {
                CompiledIoEntry::Pure(f)
            } else if let Some(f) = jit.get_native_effectful_io(hash, &io_def.name) {
                CompiledIoEntry::Effectful(f)
            } else {
                panic!("missing JIT-compiled io `{}`", io_def.name);
            };
            ios.push(entry);
            by_name.insert(io_def.name.clone(), idx);
        }

        Self {
            _jit: jit,
            ctx: Box::new(JitDispatchCtx {
                ios,
                bufs: Vec::new(),
            }),
            by_name,
        }
    }

    fn call(&mut self, name: &str, args: &[i64]) -> i64 {
        let idx = self.by_name[name];
        let entry = self.ctx.ios[idx];
        let ctx_ptr = (&mut *self.ctx as *mut JitDispatchCtx).cast::<c_void>();
        match entry {
            CompiledIoEntry::Pure(f) => f(args.as_ptr()),
            CompiledIoEntry::Effectful(f) => f(ctx_ptr, &TEST_VTABLE, args.as_ptr()),
        }
    }

    fn read_str(&mut self, fn_name: &str, ch: i64) -> String {
        let mut buf = vec![0u8; 512];
        let n = self
            .call(fn_name, &[ch, buf.as_mut_ptr() as i64, buf.len() as i64])
            .max(0) as usize;
        String::from_utf8(buf[..n].to_vec()).expect("valid utf8 output from std/checker")
    }

    fn check_spec(&mut self, src: &str, max_states: usize) -> UltraCheckOutcome {
        let t0 = Instant::now();
        let ch = self.call("checker_parse", &[src.as_ptr() as i64, src.len() as i64]);
        let _run_res = self.call("checker_run", &[ch, max_states as i64]);
        let ok = self.call("checker_ok", &[ch]);
        let states = self.call("checker_states", &[ch]) as usize;
        let exhaustive = self.call("checker_exhaustive", &[ch]) != 0;
        let txs = self.call("checker_tx_count", &[ch]) as usize;
        let invs = self.call("checker_inv_count", &[ch]) as usize;
        let elapsed_us = t0.elapsed().as_micros() as u64;

        let violated_inv = self.read_str("__e2e_get_viol", ch);
        let trace = self.read_str("__e2e_get_trace", ch);
        let summary = self.read_str("__e2e_get_summary", ch);

        UltraCheckOutcome {
            ok,
            states,
            exhaustive,
            txs,
            invs,
            violated_inv,
            trace,
            summary,
            elapsed_us,
        }
    }
}

#[test]
fn std_checker_exact_parity_on_real_example_schemas() {
    let mut checker = CompiledChecker::compile();
    let cfg = ModelCheckConfig::default();

    for &(path, src, expected_states) in REAL_SCHEMAS {
        // 1. Rust `ultra-check` reference result
        let rust_t0 = Instant::now();
        let rust_mod = ultra_ir::parse_module(src)
            .unwrap_or_else(|e| panic!("Rust parse failed on {path}: {e}"));
        let rust_checked = check_module(rust_mod)
            .unwrap_or_else(|e| panic!("Rust check failed on {path}: {e}"));
        let rust_proof = model_check(&rust_checked, cfg)
            .unwrap_or_else(|e| panic!("Rust model_check failed on {path}: {e:?}"));
        let rust_us = rust_t0.elapsed().as_micros() as u64;

        // 2. Pure-UltraLang `std/checker.ultra` JIT result
        let ultra_res = checker.check_spec(src, cfg.max_states);

        eprintln!(
            "{:<34} | rust={:>3} ({:>4}us) | ultra={:>3} ({:>4}us) | {}",
            path,
            rust_proof.states_explored,
            rust_us,
            ultra_res.states,
            ultra_res.elapsed_us,
            ultra_res.summary
        );

        assert_eq!(
            rust_proof.states_explored, expected_states,
            "unexpected Rust reference state count on {path}"
        );
        assert_eq!(
            ultra_res.ok, 1,
            "std/checker.ultra failed on valid schema {path}: {}",
            ultra_res.summary
        );
        assert_eq!(
            ultra_res.states, rust_proof.states_explored,
            "STATE COUNT MISMATCH on {path}: std/checker={} vs rust={}",
            ultra_res.states, rust_proof.states_explored
        );
        assert_eq!(
            ultra_res.exhaustive, rust_proof.exhaustive,
            "EXHAUSTIVE MISMATCH on {path}: std/checker={} vs rust={}",
            ultra_res.exhaustive, rust_proof.exhaustive
        );
        assert!(
            ultra_res.exhaustive,
            "expected exhaustive:true on {path}, got {}",
            ultra_res.summary
        );
        assert_eq!(
            ultra_res.summary,
            format!("OK states:{expected_states} exhaustive:true")
        );
    }
}

#[test]
fn std_checker_counterexample_and_bounded_cap_parity() {
    let mut checker = CompiledChecker::compile();
    let cfg = ModelCheckConfig::default();

    // Case 1: Deliberately buggy multi-step protocol (phase can reach 3 without auth!)
    let buggy_protocol = r#"
state BuggyAuth
reg phase 0..3 0
reg authed 0..1 0

inv secret_requires_auth expr phase != 3 || authed == 1

tx CONNECT ()
guard phase == 0
phase = 1

tx AUTH ()
guard phase == 1
authed = 1
phase = 2

tx SKIP_AUTH_BUG ()
guard phase == 1
phase = 2

tx ACCESS_SECRET ()
guard phase == 2
phase = 3
"#;

    let rust_checked =
        check_module(ultra_ir::parse_module(buggy_protocol).expect("parse buggy")).expect("check");
    let rust_fail = model_check(&rust_checked, cfg).expect_err("Rust must catch buggy protocol");
    let ultra_fail = checker.check_spec(buggy_protocol, cfg.max_states);

    assert_eq!(rust_fail.invariant, "secret_requires_auth");
    assert_eq!(ultra_fail.ok, 0);
    assert_eq!(ultra_fail.violated_inv, rust_fail.invariant);
    assert_eq!(
        ultra_fail.trace,
        "init -> CONNECT -> SKIP_AUTH_BUG -> ACCESS_SECRET"
    );
    let rust_trace_names: Vec<&str> = rust_fail.trace.iter().map(|s| s.tx.as_str()).collect();
    assert_eq!(
        rust_trace_names,
        vec!["CONNECT", "SKIP_AUTH_BUG", "ACCESS_SECRET"]
    );
    assert!(ultra_fail.summary.starts_with(
        "FAIL inv:secret_requires_auth states:"
    ));

    // Case 2: Parameterized tx counterexample (`START(m:1..3)` where mode 2 violates invariant)
    let buggy_param = r#"
state BuggyMode
reg phase 0..2 0
reg mode 0..3 0

inv no_mode_two_done expr phase != 2 || mode != 2

tx START (m:1..3)
guard phase == 0
mode = m
phase = 1

tx FINISH ()
guard phase == 1
phase = 2
"#;

    let rust_checked2 =
        check_module(ultra_ir::parse_module(buggy_param).expect("parse buggy2")).expect("check2");
    let rust_fail2 = model_check(&rust_checked2, cfg).expect_err("Rust must catch param bug");
    let ultra_fail2 = checker.check_spec(buggy_param, cfg.max_states);

    assert_eq!(rust_fail2.invariant, "no_mode_two_done");
    assert_eq!(ultra_fail2.ok, 0);
    assert_eq!(ultra_fail2.violated_inv, rust_fail2.invariant);
    assert_eq!(ultra_fail2.trace, "init -> START(2) -> FINISH");
    assert_eq!(rust_fail2.trace.len(), 2);
    assert_eq!(rust_fail2.trace[0].tx, "START");
    assert_eq!(rust_fail2.trace[0].args, vec![2]);
    assert_eq!(rust_fail2.trace[1].tx, "FINISH");

    // Case 3: `reg_range_safety` out-of-range write parity
    let buggy_range = r#"
state RangeOverflow
reg x 0..2 0

inv x_ok expr x <= 2

tx INC ()
x = x + 1
"#;
    let rust_checked3 =
        check_module(ultra_ir::parse_module(buggy_range).expect("parse buggy3")).expect("check3");
    let rust_fail3 = model_check(&rust_checked3, cfg).expect_err("Rust must catch range overflow");
    let ultra_fail3 = checker.check_spec(buggy_range, cfg.max_states);

    assert_eq!(rust_fail3.invariant, "reg_range_safety");
    assert_eq!(ultra_fail3.ok, 0);
    assert_eq!(ultra_fail3.violated_inv, "reg_range_safety");
    assert_eq!(ultra_fail3.trace, "init -> INC -> INC -> INC");
    assert_eq!(rust_fail3.trace.len(), 3);

    // Case 4: Bounded `max_states` cap parity (`exhaustive:false`)
    let big_counter = r#"
state Counter100
reg c 0..100 0

inv c_ok expr c <= 100

tx STEP ()
guard c < 100
c = c + 1
"#;
    let cap_cfg = ModelCheckConfig {
        max_states: 5,
        ..ModelCheckConfig::default()
    };
    let rust_checked4 =
        check_module(ultra_ir::parse_module(big_counter).expect("parse counter")).expect("check4");
    let rust_proof4 = model_check(&rust_checked4, cap_cfg).expect("Rust bounded ok");
    let ultra_res4 = checker.check_spec(big_counter, 5);

    assert_eq!(ultra_res4.ok, 1);
    assert_eq!(ultra_res4.states, rust_proof4.states_explored);
    assert_eq!(ultra_res4.states, 5);
    assert!(!rust_proof4.exhaustive);
    assert!(!ultra_res4.exhaustive);
    assert_eq!(ultra_res4.summary, "OK states:5 exhaustive:false");
}

fn examples_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("examples")
}

fn concat_example_dir(dir: &Path) -> String {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("ultra"))
        .collect();
    files.sort();
    let mut merged = String::new();
    for f in files {
        let src = std::fs::read_to_string(&f)
            .unwrap_or_else(|e| panic!("read {}: {e}", f.display()));
        merged.push_str(&src);
        merged.push('\n');
    }
    merged
}

#[test]
fn std_checker_full_34_corpus_parity_with_rust_ultra_check() {
    let mut checker = CompiledChecker::compile();
    let cfg = ModelCheckConfig::default();

    let root = examples_root();
    let mut app_dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("read_dir {}: {e}", root.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("schema.ultra").is_file())
        .collect();
    app_dirs.sort();

    assert_eq!(
        app_dirs.len(),
        34,
        "expected all 34 examples/*/ apps with schema.ultra, found {}",
        app_dirs.len()
    );

    let mut total_states = 0usize;
    let mut total_rust_us = 0u64;
    let mut total_ultra_us = 0u64;
    let mut total_schema_states = 0usize;
    let mut exhaustive_true_count = 0usize;
    let mut bounded_false_apps: Vec<String> = Vec::new();

    eprintln!(
        "\n{:<16} | {:>3} {:>4} | {:>6} ({:>6}us) | {:>6} ({:>6}us) | status",
        "example", "txs", "invs", "rust", "rust_t", "ultra", "ultr_t"
    );
    eprintln!("{}", "-".repeat(86));

    for dir in &app_dirs {
        let app_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf8 app dir name");

        // 1. Full multi-file directory check (matches `ultra check examples/<app>`)
        let (rust_mod, _) = ultra_ir::load_module_path(dir)
            .unwrap_or_else(|e| panic!("Rust load_module_path failed on {app_name}: {e}"));
        let rust_checked = check_module(rust_mod)
            .unwrap_or_else(|e| panic!("Rust check_module failed on {app_name}: {e}"));
        let rust_t0 = Instant::now();
        let rust_proof = model_check(&rust_checked, cfg)
            .unwrap_or_else(|e| panic!("Rust model_check failed on {app_name}: {e:?}"));
        let rust_us = rust_t0.elapsed().as_micros() as u64;

        let merged_src = concat_example_dir(dir);
        let ultra_res = checker.check_spec(&merged_src, cfg.max_states);

        eprintln!(
            "{:<16} | {:>3} {:>4} | {:>6} ({:>6}us) | {:>6} ({:>6}us) | {}",
            app_name,
            rust_checked.module.txs.len(),
            rust_checked.module.invs.len(),
            rust_proof.states_explored,
            rust_us,
            ultra_res.states,
            ultra_res.elapsed_us,
            ultra_res.summary
        );

        assert_eq!(
            ultra_res.ok, 1,
            "std/checker.ultra failed on full project `{app_name}`: {}",
            ultra_res.summary
        );
        assert_eq!(
            ultra_res.txs,
            rust_checked.module.txs.len(),
            "TX COUNT MISMATCH on `{app_name}`: ultra={} vs rust={}",
            ultra_res.txs,
            rust_checked.module.txs.len()
        );
        assert_eq!(
            ultra_res.invs,
            rust_checked.module.invs.len(),
            "INV COUNT MISMATCH on `{app_name}`: ultra={} vs rust={}",
            ultra_res.invs,
            rust_checked.module.invs.len()
        );
        assert_eq!(
            ultra_res.states, rust_proof.states_explored,
            "STATE COUNT MISMATCH on `{app_name}`: std/checker={} vs rust={}",
            ultra_res.states, rust_proof.states_explored
        );
        assert_eq!(
            ultra_res.exhaustive, rust_proof.exhaustive,
            "EXHAUSTIVE MISMATCH on `{app_name}`: std/checker={} vs rust={}",
            ultra_res.exhaustive, rust_proof.exhaustive
        );
        if ultra_res.exhaustive {
            exhaustive_true_count += 1;
        } else {
            bounded_false_apps.push(app_name.to_string());
        }

        total_states += ultra_res.states;
        total_rust_us += rust_us;
        total_ultra_us += ultra_res.elapsed_us;

        // 2. Standalone `schema.ultra` check parity
        let schema_path = dir.join("schema.ultra");
        let schema_src = std::fs::read_to_string(&schema_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", schema_path.display()));
        let sch_mod = ultra_ir::parse_module(&schema_src)
            .unwrap_or_else(|e| panic!("Rust parse failed on {app_name}/schema.ultra: {e}"));
        let sch_checked = check_module(sch_mod)
            .unwrap_or_else(|e| panic!("Rust check failed on {app_name}/schema.ultra: {e}"));
        let sch_proof = model_check(&sch_checked, cfg)
            .unwrap_or_else(|e| panic!("Rust model_check failed on {app_name}/schema.ultra: {e:?}"));
        let sch_ultra = checker.check_spec(&schema_src, cfg.max_states);

        assert_eq!(
            sch_ultra.ok, 1,
            "std/checker.ultra failed on `{app_name}/schema.ultra`: {}",
            sch_ultra.summary
        );
        assert_eq!(
            sch_ultra.states, sch_proof.states_explored,
            "SCHEMA STATE MISMATCH on `{app_name}/schema.ultra`: ultra={} vs rust={}",
            sch_ultra.states, sch_proof.states_explored
        );
        assert_eq!(
            sch_ultra.exhaustive, sch_proof.exhaustive,
            "SCHEMA EXHAUSTIVE MISMATCH on `{app_name}/schema.ultra`: ultra={} vs rust={}",
            sch_ultra.exhaustive, sch_proof.exhaustive
        );
        total_schema_states += sch_ultra.states;
    }

    assert_eq!(
        exhaustive_true_count, 29,
        "expected 29 exhaustively proven apps (and 5 honestly bounded), got {exhaustive_true_count} (bounded={bounded_false_apps:?})"
    );
    assert_eq!(
        bounded_false_apps,
        vec![
            "chat_server",
            "http_server",
            "rate_limiter",
            "redis",
            "task_queue",
        ],
        "expected exact 5 honestly bounded apps"
    );

    eprintln!("{}", "-".repeat(86));
    eprintln!(
        "TOTAL (34/34)    |          | {:>6} ({:>6}us) | {:>6} ({:>6}us) | schema_only_states={}",
        total_states, total_rust_us, total_states, total_ultra_us, total_schema_states
    );
}

#[test]
fn std_checker_table_rel_counterexample_parity() {
    let mut checker = CompiledChecker::compile();
    let cfg = ModelCheckConfig::default();

    // Case 1: Orphan relation (`no_dangling` violation when DROP omits `rel_del_where`)
    let buggy_orphan = r#"
state BuggyIrc
tbl clients cap 16 (reg_done)
tbl channels cap 16 (active)
rel members cap 64 arity 2

inv no_ghost_member no_dangling members 0 clients
inv no_ghost_chan no_dangling members 1 channels

tx CONNECT (cid:1..2)
  has = tbl_has clients cid
  nhas = not has
  guard nhas
  tbl_put clients cid 1

tx MKCHAN (chid:1..2)
  has = tbl_has channels chid
  nhas = not has
  guard nhas
  tbl_put channels chid 1

tx JOIN (cid:1..2, chid:1..2)
  hc = tbl_has clients cid
  guard hc
  hch = tbl_has channels chid
  guard hch
  rel_add members cid chid

tx DROP_BUG (cid:1..2)
  tbl_del clients cid
"#;
    let r1 = check_module(ultra_ir::parse_module(buggy_orphan).expect("parse orphan")).expect("chk");
    let r1_err = model_check(&r1, cfg).expect_err("Rust must catch no_dangling");
    let u1 = checker.check_spec(buggy_orphan, cfg.max_states);

    assert_eq!(r1_err.invariant, "no_ghost_member");
    assert_eq!(u1.ok, 0);
    assert_eq!(u1.violated_inv, r1_err.invariant);
    assert_eq!(
        u1.trace,
        "init -> CONNECT(1) -> MKCHAN(1) -> JOIN(1,1) -> DROP_BUG(1)"
    );
    let r1_names: Vec<&str> = r1_err.trace.iter().map(|s| s.tx.as_str()).collect();
    assert_eq!(r1_names, vec!["CONNECT", "MKCHAN", "JOIN", "DROP_BUG"]);

    // Case 2: `col_implies_no_rel` violation (unregistered client allowed to join!)
    let buggy_col_rel = r#"
state BuggyAuthJoin
tbl clients cap 16 (reg_done)
rel members cap 64 arity 2

inv no_ghost no_dangling members 0 clients
inv unreg_no_channels col_implies_no_rel clients reg_done 0 members 0

tx CONNECT (cid:1..2)
  has = tbl_has clients cid
  nhas = not has
  guard nhas
  tbl_put clients cid 0

tx JOIN_UNAUTH_BUG (cid:1..2, chid:1..2)
  hc = tbl_has clients cid
  guard hc
  rel_add members cid chid
"#;
    let r2 =
        check_module(ultra_ir::parse_module(buggy_col_rel).expect("parse col_rel")).expect("chk2");
    let r2_err = model_check(&r2, cfg).expect_err("Rust must catch col_implies_no_rel");
    let u2 = checker.check_spec(buggy_col_rel, cfg.max_states);

    assert_eq!(r2_err.invariant, "unreg_no_channels");
    assert_eq!(u2.ok, 0);
    assert_eq!(u2.violated_inv, r2_err.invariant);
    assert_eq!(u2.trace, "init -> CONNECT(1) -> JOIN_UNAUTH_BUG(1,1)");
    let r2_names: Vec<&str> = r2_err.trace.iter().map(|s| s.tx.as_str()).collect();
    assert_eq!(r2_names, vec!["CONNECT", "JOIN_UNAUTH_BUG"]);

    // Case 3: `count_eq` desync (tbl_put without updating item_count register!)
    let buggy_count_eq = r#"
state BuggyCountSync
reg item_count 0..16 0
tbl items cap 16 (val)

inv item_sync count_eq tbl items item_count

tx PUT_FORGOT_COUNT (id:0..3, v:0..1)
  tbl_put items id v
"#;
    let r3 = check_module(ultra_ir::parse_module(buggy_count_eq).expect("parse count_eq"))
        .expect("chk3");
    let r3_err = model_check(&r3, cfg).expect_err("Rust must catch count_eq desync");
    let u3 = checker.check_spec(buggy_count_eq, cfg.max_states);

    assert_eq!(r3_err.invariant, "item_sync");
    assert_eq!(u3.ok, 0);
    assert_eq!(u3.violated_inv, r3_err.invariant);
    assert_eq!(u3.trace, "init -> PUT_FORGOT_COUNT(0,0)");
    assert_eq!(r3_err.trace.len(), 1);
    assert_eq!(r3_err.trace[0].tx, "PUT_FORGOT_COUNT");
    assert_eq!(r3_err.trace[0].args, vec![0, 0]);
}

#[test]
fn std_checker_soundness_audit_parity_with_rust() {
    let mut checker = CompiledChecker::compile();
    let cfg = ModelCheckConfig::default();

    // 1. param-domain: catches violation at x=2, and reports exhaustive:false on wide 0..100 & high-arity >256
    let param_bug = "state ParamDomain\nreg r 0..2 0\ninv not_two expr r != 2\ntx SET (x:0..2)\n  r = x\nend\n";
    let r1 = check_module(ultra_ir::parse_module(param_bug).expect("parse")).expect("chk");
    let r1_err = model_check(&r1, cfg).expect_err("rust catches param-domain");
    let u1 = checker.check_spec(param_bug, cfg.max_states);
    assert_eq!(u1.ok, 0);
    assert_eq!(u1.violated_inv, r1_err.invariant);
    assert_eq!(u1.trace, "init -> SET(2)");

    let param_wide = "state WideParam\nreg r 0..100 0\ninv not_99 expr r != 99\ntx SET (x:0..100)\n  r = x\nend\n";
    let r1w = check_module(ultra_ir::parse_module(param_wide).expect("parse")).expect("chk");
    let r1w_ok = model_check(&r1w, cfg).expect("rust bounded ok");
    let u1w = checker.check_spec(param_wide, cfg.max_states);
    assert_eq!(u1w.ok, 1);
    assert!(!r1w_ok.exhaustive && !u1w.exhaustive);
    assert_eq!(u1w.states, r1w_ok.states_explored);

    let high_arity = "state HighArity\nreg r 0..100 0\ninv sum_ok expr r != 16\ntx SET4 (a:0..4, b:0..4, c:0..4, d:0..4)\n  r = a + b + c + d\nend\n";
    let r1h = check_module(ultra_ir::parse_module(high_arity).expect("parse")).expect("chk");
    let r1h_ok = model_check(&r1h, cfg).expect("rust high arity bounded ok");
    let u1h = checker.check_spec(high_arity, cfg.max_states);
    assert_eq!(u1h.ok, 1);
    assert!(!r1h_ok.exhaustive && !u1h.exhaustive);
    assert_eq!(u1h.states, r1h_ok.states_explored);

    // 2. cap-domain: catches cap 3 queue violation, and reports exhaustive:false on shrunk cap 20
    let cap_bug = "state CapDomain\nqueue q cap 3\ninv at_most_two count_bound queue q <= 2\ntx PUSH ()\n  q_push q 1\nend\n";
    let r2 = check_module(ultra_ir::parse_module(cap_bug).expect("parse")).expect("chk");
    let r2_err = model_check(&r2, cfg).expect_err("rust catches cap-domain");
    let u2 = checker.check_spec(cap_bug, cfg.max_states);
    assert_eq!(u2.ok, 0);
    assert_eq!(u2.violated_inv, r2_err.invariant);
    assert_eq!(u2.trace, "init -> PUSH -> PUSH -> PUSH");

    let cap_shrunk = "state ShrunkQ\nqueue q cap 20\ninv under_15 count_bound queue q <= 15\ntx PUSH ()\n  q_push q 1\nend\n";
    let r2s = check_module(ultra_ir::parse_module(cap_shrunk).expect("parse")).expect("chk");
    let r2s_ok = model_check(&r2s, cfg).expect("rust shrunk bounded ok");
    let u2s = checker.check_spec(cap_shrunk, cfg.max_states);
    assert_eq!(u2s.ok, 1);
    assert!(!r2s_ok.exhaustive && !u2s.exhaustive);
    assert_eq!(u2s.states, r2s_ok.states_explored);

    // 3. array-fn-model: faithful pure array fn eval (`fill`/`sum` and `iota`/`map`/`fold`/`len`/`at`)
    //    AND oversized array fn (> 65536) reports `exhaustive:false`!
    let arr_bug = "state ArrayFnModel\nreg r 0..10 0\nfn three () -> i64\n  a = fill 3 1\n  sum a\nend\ninv not_three expr r != 3\ntx SET ()\n  x = call three\n  r = x\nend\n";
    let r3 = check_module(ultra_ir::parse_module(arr_bug).expect("parse")).expect("chk");
    let r3_err = model_check(&r3, cfg).expect_err("rust catches array-fn-model");
    let u3 = checker.check_spec(arr_bug, cfg.max_states);
    assert_eq!(u3.ok, 0);
    assert_eq!(u3.violated_inv, r3_err.invariant);
    assert_eq!(u3.trace, "init -> SET");

    let rich_arr = "state RichArr\nreg r 0..20 0\nfn dbl (x:i64) -> i64\n  mul x 2\nend\nfn add2 (a:i64, b:i64) -> i64\n  add a b\nend\nfn compute () -> i64\n  v = iota 4\n  d = map dbl v\n  s = fold add2 0 d\n  n = len d\n  e = at d 2 0\n  t = sub s n\n  sub t e\nend\ninv not_four expr r != 4\ntx RUN ()\n  x = call compute\n  r = x\nend\n";
    let r3r = check_module(ultra_ir::parse_module(rich_arr).expect("parse")).expect("chk");
    let r3r_err = model_check(&r3r, cfg).expect_err("rust catches rich_arr");
    let u3r = checker.check_spec(rich_arr, cfg.max_states);
    assert_eq!(u3r.ok, 0);
    assert_eq!(u3r.violated_inv, r3r_err.invariant);

    let oversized = "state OversizedFn\nreg r 0..10 0\nfn huge () -> i64\n  a = fill 100000 1\n  s = sum a\n  min s 10\nend\ninv not_ten expr r != 10\ntx SET ()\n  x = call huge\n  r = x\nend\n";
    let r3o = check_module(ultra_ir::parse_module(oversized).expect("parse")).expect("chk");
    let r3o_ok = model_check(&r3o, cfg).expect("rust oversized incomplete ok");
    let u3o = checker.check_spec(oversized, cfg.max_states);
    assert_eq!(u3o.ok, 1);
    assert!(!r3o_ok.exhaustive && !u3o.exhaustive);
    assert_eq!(u3o.states, r3o_ok.states_explored);
}
