//! End-to-end verification of short-circuiting inline `if cond then a [elif ...]* else b end`,
//! `&&`, and `||` across ALL 3 UltraLang execution runtimes:
//!   1. Host Cranelift JIT (`UltraJit::get_native_io`)
//!   2. Host Cranelift `--aot` (`build_aot_executable`)
//!   3. Zero-`cc` self-hosted `ultrac` (`env -i PATH=""`, `#[cfg(unix)]`)
//!
//! Covers:
//!   - Zero-div guard safety (`if d != 0 then 100 / d else -1 end` with and without parens)
//!   - Side-effect counter & `std/dst` `dst_range` RNG parity (untaken branches NEVER execute)
//!   - Short-circuit `&&` and `||` + logical booleanization (`2 && 1 == 1`, `0 || 5 == 1`)
//!   - Nested inline `if` (parenthesized and unparenthesized), `elif` ladders, `while` loops,
//!     `set` statements, guarded `st.field` / `arr[i]` reads, and `bytes` + `struct` returns.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::process::Command;

use ultra_check::{CheckedModule, check_module};
use ultra_ir::{IoDef, IoExpr, IoStmt, Module, parse_module};
use ultra_jit::aot::build_aot_executable;
use ultra_jit::{IoHostVtable, NativeEffectfulIoFn, NativeIoFn, UltraJit};

#[derive(Clone, Copy)]
enum CompiledIoEntry {
    Pure(NativeIoFn),
    Effectful(NativeEffectfulIoFn),
}

struct JitDispatchCtx {
    ios: Vec<CompiledIoEntry>,
    bufs: Vec<Box<[u128]>>,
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
    // SAFETY: `ctx` points to a live `JitDispatchCtx`; copy the entry before recursing so no
    // shared borrow overlaps a nested `host_buf_alloc` mutable borrow.
    let entry = unsafe { (&*ctx.cast::<JitDispatchCtx>()).ios[io_idx] };
    match entry {
        CompiledIoEntry::Pure(f) => f(args_ptr),
        CompiledIoEntry::Effectful(f) => f(ctx, &SC_HOST_VTABLE, args_ptr),
    }
}
extern "C" fn stub_fn_call(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
#[allow(unsafe_code)]
extern "C" fn host_buf_alloc(ctx: *mut c_void, size: usize) -> i64 {
    // SAFETY: `ctx` points to a live `JitDispatchCtx` for the duration of `JitRunner::call`.
    let dispatch = unsafe { &mut *(ctx.cast::<JitDispatchCtx>()) };
    let words16 = size.max(16).div_ceil(16);
    let mut buf = vec![0u128; words16].into_boxed_slice();
    let ptr = buf.as_mut_ptr() as i64;
    dispatch.bufs.push(buf);
    ptr
}
#[allow(unsafe_code)]
extern "C" fn host_buf_op(ctx: *mut c_void, kind: u32, buf_ptr: i64, off: i64, val: i64) -> i64 {
    if kind == 6 {
        let esz = buf_ptr.max(1) as usize;
        let count = off.max(0) as usize;
        let total_bytes = 16 + count.saturating_mul(esz).max(16);
        let words16 = total_bytes.div_ceil(16);
        // SAFETY: `ctx` points to a live `JitDispatchCtx` for the duration of `JitRunner::call`.
        let dispatch = unsafe { &mut *(ctx.cast::<JitDispatchCtx>()) };
        let mut buf = vec![0u128; words16].into_boxed_slice();
        let base_ptr = buf.as_mut_ptr().cast::<u8>();
        unsafe {
            base_ptr.cast::<i64>().write_unaligned(count as i64);
            base_ptr.add(8).cast::<i64>().write_unaligned(esz as i64);
        }
        let data_ptr = (base_ptr as usize + 16) as i64;
        dispatch.bufs.push(buf);
        return data_ptr;
    }
    if buf_ptr == 0 || off < 0 {
        return 0;
    }
    let p = (buf_ptr as usize + off as usize) as *mut u8;
    // SAFETY: `buf_ptr` was allocated via `host_buf_alloc` / `ArrAlloc` with sufficient capacity.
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

static SC_HOST_VTABLE: IoHostVtable = IoHostVtable {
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

struct JitRunner {
    _jit: UltraJit,
    ctx: Box<JitDispatchCtx>,
    by_name: HashMap<String, usize>,
}

impl JitRunner {
    fn compile(checked: &CheckedModule) -> Self {
        let hash = checked.module.content_hash();
        let mut jit = UltraJit::new().expect("init UltraJit");
        let stats = jit
            .compile_module(checked)
            .expect("Cranelift JIT compile module");
        assert!(
            stats.newly_compiled_native > 0,
            "expected Cranelift JIT native compilation"
        );
        let mut ios = Vec::with_capacity(checked.module.ios.len());
        let mut by_name = HashMap::with_capacity(checked.module.ios.len());
        for (idx, io_def) in checked.module.ios.iter().enumerate() {
            let entry = if let Some(f) = jit.get_native_io(hash, &io_def.name) {
                CompiledIoEntry::Pure(f)
            } else if let Some(f) = jit.get_native_effectful_io(hash, &io_def.name) {
                CompiledIoEntry::Effectful(f)
            } else {
                panic!("missing Cranelift JIT compiled io `{}`", io_def.name);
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

    fn call0(&mut self, name: &str) -> i64 {
        let idx = self.by_name[name];
        let entry = self.ctx.ios[idx];
        let ctx_ptr = (&mut *self.ctx as *mut JitDispatchCtx).cast::<c_void>();
        match entry {
            CompiledIoEntry::Pure(f) => f(std::ptr::null()),
            CompiledIoEntry::Effectful(f) => f(ctx_ptr, &SC_HOST_VTABLE, std::ptr::null()),
        }
    }
}

const SHORT_CIRCUIT_SUITE_SRC: &str = r#"use std/dst

struct Counter (n: i64)
struct Pair (a: i64, b: i64)

io bump_counter (c: Counter) -> i64
  c.n = c.n + 1
  return c.n
end

io make_tag_bytes (c: Counter, which: i64) -> bytes
  _b = bump_counter c
  out = bytes_new 16
  if which != 0
    bytes_push out "alpha" 5
  else
    bytes_push out "omega" 5
  end
  return out
end

io safe_div_guard (d: i64) -> i64
  r1 = if d != 0 then 100 / d else -1 end
  r2 = if d != 0 then (100 / d) else -1 end
  if r1 != r2
    return -999
  end
  return r1
end

io safe_mod_guard (d: i64) -> i64
  return if d != 0 then (100 % d) else -7 end
end

io check_div_zero_guards () -> i64
  if (safe_div_guard 0) != -1; return 1; end
  if (safe_div_guard 4) != 25; return 2; end
  if (safe_mod_guard 0) != -7; return 3; end
  if (safe_mod_guard 6) != 4; return 4; end
  d0 = 0
  d4 = 4
  if ((d0 != 0) && ((100 / d0) > 5)) != 0; return 5; end
  if ((d4 != 0) && ((100 / d4) > 5)) != 1; return 6; end
  if ((d0 == 0) || ((100 / d0) > 5)) != 1; return 7; end
  if ((d4 == 0) || ((100 / d4) > 5)) != 1; return 8; end
  return 0
end

io check_counter_and_rng_parity () -> i64
  c = alloc Counter
  c.n = 0

  # Inline if WITHOUT and WITH parens: untaken branch MUST NOT bump counter
  r1 = if 0 != 0 then bump_counter c else 42 end
  if r1 != 42 || c.n != 0; return -1; end

  r2 = if 0 != 0 then (bump_counter c) else 43 end
  if r2 != 43 || c.n != 0; return -2; end

  r3 = if 1 != 0 then 44 else (bump_counter c) end
  if r3 != 44 || c.n != 0; return -3; end

  r4 = if 1 != 0 then (bump_counter c) else 99 end
  if r4 != 1 || c.n != 1; return -4; end

  # Reassignment with inline if
  sv = 0
  sv = if 0 != 0 then (bump_counter c) else 77 end
  if sv != 77 || c.n != 1; return -5; end

  # RNG side-effect parity: inline `if cond then (dst_range rng 0 100) else 0 end`
  # MUST advance `rng` identically to an explicit statement-level `if/else` block!
  rng_inline = dst_rng_new 1234567
  rng_ref = dst_rng_new 1234567
  tr_inline = dst_trace_new 1234567
  tr_ref = dst_trace_new 1234567

  i = 0
  while i < 64
    cond = (i % 3) == 0
    v_inl = if cond then (dst_range rng_inline 0 100) else (0 - i) end
    v_ref = 0
    if cond
      v_ref = dst_range rng_ref 0 100
    else
      v_ref = 0 - i
    end
    if v_inl != v_ref
      return -6
    end
    # Also test elif ladder with RNG calls in multiple arms
    mode = i % 4
    w_inl = if mode == 0 then (dst_range rng_inline 10 20) elif mode == 2 then (dst_range rng_inline 50 90) else 7 end
    w_ref = 7
    if mode == 0
      w_ref = dst_range rng_ref 10 20
    elif mode == 2
      w_ref = dst_range rng_ref 50 90
    end
    if w_inl != w_ref
      return -7
    end
    dst_trace_push tr_inline i v_inl w_inl c.n
    dst_trace_push tr_ref i v_ref w_ref c.n
    i += 1
  end

  # Verify post-loop RNG draw matches identically
  tail_inl = dst_next_u64 rng_inline
  tail_ref = dst_next_u64 rng_ref
  if tail_inl != tail_ref
    return -8
  end
  dig_inl = dst_trace_digest tr_inline
  dig_ref = dst_trace_digest tr_ref
  if dig_inl != dig_ref
    return -9
  end
  # Mix tail draw + counter into canonical non-zero digest
  return (dig_inl ^ tail_inl ^ (c.n * 1315423911))
end

io check_short_circuit_and_or () -> i64
  c = alloc Counter
  c.n = 0

  # Short-circuit && skips RHS when LHS is 0
  ok1 = (0 != 0) && ((bump_counter c) > 0)
  if ok1 != 0 || c.n != 0; return 1; end

  # Short-circuit || skips RHS when LHS is non-zero
  ok2 = (1 != 0) || ((bump_counter c) > 0)
  if ok2 != 1 || c.n != 0; return 2; end

  # Taken RHS executes exactly once
  ok3 = (1 != 0) && ((bump_counter c) > 0)
  if ok3 != 1 || c.n != 1; return 3; end

  ok4 = (0 != 0) || ((bump_counter c) > 0)
  if ok4 != 1 || c.n != 2; return 4; end

  # Logical booleanization (NOT bitwise `&` / `|`)
  a = 2
  b = 1
  if (a && b) != 1; return 5; end
  if (2 && 4) != 1; return 6; end
  if (2 && 0) != 0; return 7; end
  if (0 || 5) != 1; return 8; end
  if (0 || 0) != 0; return 9; end
  if (if a && b then 1 else 0 end) != 1; return 10; end

  # Precedence & chained short-circuiting (`&&` binds tighter than `||`)
  c.n = 0
  ch1 = (0 != 0) && ((bump_counter c) > 0) && ((bump_counter c) > 0)
  if ch1 != 0 || c.n != 0; return 11; end

  ch2 = (1 != 0) || ((bump_counter c) > 0) && ((bump_counter c) > 0)
  if ch2 != 1 || c.n != 0; return 12; end

  # Left-to-right evaluation in `||`: LHS bumps 0->1 (==0 is false), RHS bumps 1->2 (>0 is true)
  ch3 = ((bump_counter c) == 0) || ((bump_counter c) > 0)
  if ch3 != 1 || c.n != 2; return 13; end

  # `while` loop with short-circuiting `&&`: stops calling bump_counter once i == 3
  c.n = 0
  i = 0
  while i < 3 && ((bump_counter c) > 0)
    i += 1
  end
  if i != 3 || c.n != 3; return 14; end

  # Guarded struct field & array indexing inside `&&` and inline `if`
  arr = array i64 4
  arr[0] = 10
  arr[1] = 20
  arr[2] = 77
  arr[3] = 40
  idx = 2
  hit = (idx >= 0) && (idx < 4) && (arr[idx] == 77)
  if hit != 1; return 15; end
  oob = 99
  miss = (oob >= 0) && (oob < 4) && (arr[oob] == 77)
  if miss != 0; return 16; end

  p:Pair = alloc Pair
  p.a = 55
  p.b = 88
  z:Pair = 0
  if ((z != 0) && (z.a == 55)) != 0; return 17; end
  if ((p != 0) && (p.a == 55)) != 1; return 18; end
  pv = if z != 0 then z.a else p.b end
  if pv != 88; return 19; end

  # Reassignment with short-circuit `&&` / `||`
  c.n = 0
  sv = 1
  sv = (0 != 0) && ((bump_counter c) > 0)
  if sv != 0 || c.n != 0; return 20; end

  return 0
end

io check_nested_if_bytes_and_structs () -> i64
  c = alloc Counter
  c.n = 0

  # Nested inline `if` WITH parens
  a = 10
  r1 = if a > 5 then (if a > 20 then (bump_counter c) else 7 end) else (bump_counter c) end
  if r1 != 7 || c.n != 0; return 1; end

  # Nested inline `if` WITHOUT parens
  r2 = if a > 5 then if a > 20 then (bump_counter c) else 8 end else (bump_counter c) end
  if r2 != 8 || c.n != 0; return 2; end

  # Multi-arm `elif` ladder
  x = 1
  r3 = if x == 0 then (bump_counter c) elif x == 1 then 11 elif x == 2 then (bump_counter c) else (bump_counter c) end
  if r3 != 11 || c.n != 0; return 3; end

  # Two adjacent inline `if`s in arithmetic (parenthesized and unparenthesized)
  r4 = (if 1 != 0 then 10 else (bump_counter c) end) + (if 0 != 0 then (bump_counter c) else 20 end)
  if r4 != 30 || c.n != 0; return 4; end

  r5 = if 1 != 0 then 12 else (bump_counter c) end + if 0 != 0 then (bump_counter c) else 18 end
  if r5 != 30 || c.n != 0; return 5; end

  # `bytes` return values from inline `if`: ONLY taken branch calls `make_tag_bytes`
  b_hi:bytes = if 1 != 0 then (make_tag_bytes c 1) else (make_tag_bytes c 0) end
  if c.n != 1 || (bytes_len b_hi) != 5 || (bytes_get b_hi 0) != 'a'; return 6; end

  b_lo:bytes = if 0 != 0 then (make_tag_bytes c 1) else (make_tag_bytes c 0) end
  if c.n != 2 || (bytes_len b_lo) != 5 || (bytes_get b_lo 0) != 'o'; return 7; end

  # `struct` return values from inline `if`
  p1:Pair = alloc Pair
  p1.a = 101
  p1.b = 202
  p2:Pair = alloc Pair
  p2.a = 303
  p2.b = 404
  chosen:Pair = if 0 != 0 then p1 else p2 end
  if chosen.a != 303 || chosen.b != 404; return 8; end

  return (bytes_get b_hi 0) * 1000 + (bytes_get b_lo 0) + chosen.a + c.n
end

io run_suite_digest () -> i64
  if (check_div_zero_guards) != 0; return -101; end
  rng_dig = check_counter_and_rng_parity
  if rng_dig < 0 && rng_dig > -20; return -102; end
  if (check_short_circuit_and_or) != 0; return -103; end
  nb = check_nested_if_bytes_and_structs
  if nb < 1000; return -104; end
  return (rng_dig ^ (nb * 2654435761))
end

io main () -> i64
  dig = run_suite_digest
  out = bytes_new 64
  bytes_push out "DIGEST=" 7
  bytes_push_i64 out dig
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  if dig == -101 || dig == -102 || dig == -103 || dig == -104
    return 1
  end
  return 0
end

test t_div_zero_guards
  assert_eq (check_div_zero_guards) 0
  return 0
end

test t_counter_and_rng_parity
  dig = check_counter_and_rng_parity
  assert_ne dig -1
  assert_ne dig -2
  assert_ne dig -3
  assert_ne dig -4
  assert_ne dig -5
  assert_ne dig -6
  assert_ne dig -7
  assert_ne dig -8
  assert_ne dig -9
  return 0
end

test t_short_circuit_and_or
  assert_eq (check_short_circuit_and_or) 0
  return 0
end

test t_nested_if_bytes_and_structs
  nb = check_nested_if_bytes_and_structs
  # 'a'(97)*1000 + 'o'(111) + 303 + 2 = 97416
  assert_eq nb 97416
  return 0
end
"#;

#[cfg(unix)]
fn repo_root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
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
        "ultra_short_circuit_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

fn promote_tests_to_main(mut module: Module) -> Module {
    let tests = std::mem::take(&mut module.tests);
    let mut main_body = Vec::new();
    for mut t in tests {
        let fn_name = format!("__sc_test_{}", t.name);
        t.name = fn_name.clone();
        module.ios.push(t);
        main_body.push(IoStmt::Expr(IoExpr::IoCall {
            func: fn_name,
            args: Vec::new(),
        }));
    }
    module.ios.retain(|io| io.name != "main");
    module.ios.push(IoDef {
        name: "main".to_string(),
        params: Vec::new(),
        param_structs: Vec::new(),
        param_arrays: Vec::new(),
        body: main_body,
    });
    module
}

fn parse_digest_stdout(stdout: &str) -> i64 {
    let line = stdout
        .lines()
        .find(|l| l.starts_with("DIGEST="))
        .unwrap_or_else(|| panic!("expected DIGEST=<i64> line in stdout, got:\n{stdout}"));
    line.trim_start_matches("DIGEST=")
        .trim()
        .parse::<i64>()
        .unwrap_or_else(|e| panic!("failed to parse digest from `{line}`: {e}"))
}

#[test]
fn short_circuit_if_and_or_jit_and_aot_parity() {
    let parsed = parse_module(SHORT_CIRCUIT_SUITE_SRC).expect("parse short_circuit suite");
    assert!(
        parsed.externs.is_empty(),
        "short-circuit suite must be ext:0"
    );

    // 1. Host Cranelift JIT: run all individual checks + full digest directly in-process
    //    (covers both `io_jit.rs` pure native JIT and `io_host_jit.rs` effectful native JIT).
    let checked = check_module(parsed.clone()).expect("check short_circuit suite");
    let mut jit = JitRunner::compile(&checked);

    assert_eq!(jit.call0("check_div_zero_guards"), 0, "JIT div-zero guards");
    assert_eq!(
        jit.call0("check_short_circuit_and_or"),
        0,
        "JIT short-circuit && / ||"
    );
    assert_eq!(
        jit.call0("check_nested_if_bytes_and_structs"),
        97_416,
        "JIT nested if + bytes + structs"
    );
    let jit_rng_dig = jit.call0("check_counter_and_rng_parity");
    assert!(
        !(-20..0).contains(&jit_rng_dig),
        "JIT counter & RNG parity failed with code {jit_rng_dig}"
    );
    let jit_digest = jit.call0("run_suite_digest");

    // 2. Host Cranelift `--aot`: compile and run BOTH `main` (digest) AND promoted inline tests.
    let work_dir = unique_tmp("jit_aot");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let aot_exe = work_dir.join(format!("sc_suite_aot{}", std::env::consts::EXE_SUFFIX));
    build_aot_executable(&checked, &[], &aot_exe).expect("build AOT executable");
    let aot_out = Command::new(&aot_exe).output().expect("run AOT executable");
    assert!(
        aot_out.status.success(),
        "AOT suite failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&aot_out.stdout),
        String::from_utf8_lossy(&aot_out.stderr)
    );
    let aot_stdout = String::from_utf8_lossy(&aot_out.stdout);
    let aot_digest = parse_digest_stdout(&aot_stdout);
    assert_eq!(
        jit_digest, aot_digest,
        "bit-for-bit digest mismatch between Host Cranelift JIT ({jit_digest}) and Cranelift AOT ({aot_digest})"
    );

    let tests_checked = check_module(promote_tests_to_main(parsed)).expect("check promoted tests");
    let aot_tests_exe = work_dir.join(format!("sc_tests_aot{}", std::env::consts::EXE_SUFFIX));
    build_aot_executable(&tests_checked, &[], &aot_tests_exe).expect("build AOT tests");
    let aot_t_out = Command::new(&aot_tests_exe)
        .output()
        .expect("run AOT promoted tests");
    assert!(
        aot_t_out.status.success(),
        "AOT promoted inline tests failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&aot_t_out.stdout),
        String::from_utf8_lossy(&aot_t_out.stderr)
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[cfg(unix)]
#[test]
fn short_circuit_if_and_or_three_way_zero_cc_ultrac_parity() {
    let root = repo_root();
    let ultrac_dir = root.join("examples/ultrac");
    let lib_dir = root.join("lib");
    let work_dir = unique_tmp("three_way_ultrac");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let suite_path = work_dir.join("short_circuit_suite.ultra");
    std::fs::write(&suite_path, SHORT_CIRCUIT_SUITE_SRC).expect("write suite .ultra");

    // 1. Host Cranelift JIT digest.
    let parsed = parse_module(SHORT_CIRCUIT_SUITE_SRC).expect("parse suite");
    let checked = check_module(parsed).expect("check suite");
    let mut jit = JitRunner::compile(&checked);
    let jit_digest = jit.call0("run_suite_digest");

    // 2. Host Cranelift `--aot` stdout & digest.
    let aot_exe = work_dir.join("suite_aot");
    build_aot_executable(&checked, &[], &aot_exe).expect("build AOT suite");
    let aot_out = Command::new(&aot_exe).output().expect("run AOT suite");
    assert!(
        aot_out.status.success(),
        "AOT suite failed: {}",
        String::from_utf8_lossy(&aot_out.stderr)
    );
    let aot_stdout = String::from_utf8_lossy(&aot_out.stdout).into_owned();
    let aot_digest = parse_digest_stdout(&aot_stdout);
    assert_eq!(jit_digest, aot_digest, "JIT vs AOT digest mismatch");

    // 3. Zero-`cc` self-hosted `ultrac`: bootstrap S1 -> zero-`cc` S2 (`env -i PATH=""`),
    //    run `ultrac test --native` AND `ultrac build --native` on the exact same `.ultra` file.
    let s1_exe = work_dir.join("ultrac_s1");
    let nat_s2 = work_dir.join("ultrac_nat_s2");
    let (uc_mod, _) = ultra_ir::load_module_path(&ultrac_dir).expect("load examples/ultrac");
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
        .expect("ultrac_s1 build --native");
    assert!(
        p_s2.status.success(),
        "s1->s2 failed: {}",
        String::from_utf8_lossy(&p_s2.stderr)
    );

    // 3a. `ultrac test --native` with `env -i PATH=""`
    let p_test = Command::new(&nat_s2)
        .env_clear()
        .env("PATH", "")
        .args([
            "test",
            "--native",
            suite_path.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac test --native suite");
    assert!(
        p_test.status.success(),
        "zero-cc ultrac test --native failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&p_test.stdout),
        String::from_utf8_lossy(&p_test.stderr)
    );
    let test_out = String::from_utf8_lossy(&p_test.stdout);
    for expected in [
        "PASS t_div_zero_guards",
        "PASS t_counter_and_rng_parity",
        "PASS t_short_circuit_and_or",
        "PASS t_nested_if_bytes_and_structs",
    ] {
        assert!(
            test_out.contains(expected),
            "expected `{expected}` in ultrac test output, got:\n{test_out}"
        );
    }

    // 3b. `ultrac build --native` + execute with `env -i PATH=""` and assert bit-identical stdout!
    let native_exe = work_dir.join("suite_zero_cc");
    let p_bld = Command::new(&nat_s2)
        .env_clear()
        .env("PATH", "")
        .args([
            "build",
            "--native",
            suite_path.to_str().unwrap(),
            "-o",
            native_exe.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("ultrac build --native suite");
    assert!(
        p_bld.status.success(),
        "zero-cc ultrac build --native failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&p_bld.stdout),
        String::from_utf8_lossy(&p_bld.stderr)
    );
    let p_run = Command::new(&native_exe)
        .env_clear()
        .env("PATH", "")
        .output()
        .expect("run zero-cc suite binary");
    assert!(
        p_run.status.success(),
        "zero-cc suite binary failed: {}",
        String::from_utf8_lossy(&p_run.stderr)
    );
    let zero_cc_stdout = String::from_utf8_lossy(&p_run.stdout);
    let zero_cc_digest = parse_digest_stdout(&zero_cc_stdout);

    assert_eq!(
        aot_stdout, zero_cc_stdout,
        "3-way stdout mismatch: AOT={aot_stdout:?} vs zero-cc ultrac={zero_cc_stdout:?}"
    );
    assert_eq!(
        jit_digest, zero_cc_digest,
        "3-way digest mismatch: JIT={jit_digest} vs zero-cc ultrac={zero_cc_digest}"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn short_circuit_legacy_set_stmt_jit_and_aot() {
    let src = r#"
struct Counter (n: i64)

io bump (c: Counter) -> i64
  c.n = c.n + 1
  return c.n
end

io check_set () -> i64
  c = alloc Counter
  c.n = 0
  v = 0
  set v if 0 != 0 then (bump c) else 77 end
  if v != 77 || c.n != 0; return 1; end
  set v (0 != 0) && ((bump c) > 0)
  if v != 0 || c.n != 0; return 2; end
  set v (1 != 0) || ((bump c) > 0)
  if v != 1 || c.n != 0; return 3; end
  return 0
end

io main () -> i64
  return check_set
end
"#;
    let parsed = parse_module(src).expect("parse legacy set");
    let checked = check_module(parsed).expect("check legacy set");
    let mut jit = JitRunner::compile(&checked);
    assert_eq!(jit.call0("check_set"), 0, "JIT legacy set short-circuit");

    let work_dir = unique_tmp("legacy_set");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let exe = work_dir.join(format!("legacy_set{}", std::env::consts::EXE_SUFFIX));
    build_aot_executable(&checked, &[], &exe).expect("build AOT legacy set");
    let out = Command::new(&exe).output().expect("run AOT legacy set");
    assert!(out.status.success(), "AOT legacy set failed");
    let _ = std::fs::remove_dir_all(&work_dir);
}
