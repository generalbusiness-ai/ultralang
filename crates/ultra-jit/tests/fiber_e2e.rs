use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::process::Command;
use ultra_check::CheckedModule;
use ultra_ir::{parse_module, parse_module_from_path};
use ultra_jit::aot::build_aot_executable;
use ultra_jit::{IoHostVtable, NativeEffectfulIoFn, NativeIoFn, UltraJit};

// =============================================================================
// Shared Cranelift JIT + Cranelift AOT + `ultra_check` Verification Harness
// =============================================================================

#[derive(Clone, Copy)]
enum CompiledIoEntry {
    Pure(NativeIoFn),
    Effectful(NativeEffectfulIoFn),
}

struct JitDispatchCtx {
    ios: Vec<CompiledIoEntry>,
    /// 16-byte-aligned backing allocations for `buf_alloc` (structs & fiber frames).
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
    // SAFETY: `ctx` points to a live `JitDispatchCtx`; copy the function pointer before
    // recursing so no shared borrow overlaps a nested `host_buf_alloc` mutable borrow.
    let entry = unsafe { (&*ctx.cast::<JitDispatchCtx>()).ios[io_idx] };
    match entry {
        CompiledIoEntry::Pure(f) => f(args_ptr),
        CompiledIoEntry::Effectful(f) => f(ctx, &FIBER_HOST_VTABLE, args_ptr),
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
        // `ArrAlloc { elem_size: buf_ptr, len: off }`: 16-byte header `[len, elem_size]` + payload.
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

static FIBER_HOST_VTABLE: IoHostVtable = IoHostVtable {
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

    fn call(&mut self, name: &str, args: &[i64]) -> i64 {
        let idx = self.by_name[name];
        let entry = self.ctx.ios[idx];
        let ctx_ptr = (&mut *self.ctx as *mut JitDispatchCtx).cast::<c_void>();
        match entry {
            CompiledIoEntry::Pure(f) => f(args.as_ptr()),
            CompiledIoEntry::Effectful(f) => f(ctx_ptr, &FIBER_HOST_VTABLE, args.as_ptr()),
        }
    }
}

fn unique_tmp_dir(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "ultra_fiber_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Verifies `checked` across:
/// 1. `ext:0` purity + `ultra_check::model_check` (`exhaustive:true`),
/// 2. Cranelift JIT direct execution of `run_test`,
/// 3. Cranelift `--aot` standalone native executable running `main` -> `RESULT=<val>`.
///
/// Asserts exact `jit_val == aot_val == expected` and returns `(jit_val, states_explored)`.
fn verify_jit_aot_and_check(label: &str, checked: &CheckedModule, expected: i64) -> (i64, usize) {
    assert!(
        checked.module.externs.is_empty(),
        "[{label}] module must remain 100% pure UltraLang (ext:0)"
    );
    let proof = ultra_check::model_check(checked, ultra_check::ModelCheckConfig::default())
        .expect("ultra_check::model_check");
    assert!(
        proof.exhaustive,
        "[{label}] model check must verify with exhaustive:true"
    );

    // 1. Cranelift JIT execution
    let mut runner = JitRunner::compile(checked);
    let jit_val = runner.call("run_test", &[]);
    assert_eq!(
        jit_val, expected,
        "[{label}] Cranelift JIT result mismatch (got {jit_val}, expected {expected})"
    );

    // 2. Cranelift AOT standalone executable execution
    let work_dir = unique_tmp_dir(label);
    let exe_path = work_dir.join(format!("fiber_e2e_{label}"));
    build_aot_executable(checked, &[], &exe_path).expect("Cranelift AOT build");
    let out = Command::new(&exe_path)
        .output()
        .expect("run Cranelift AOT binary");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "[{label}] Cranelift AOT failed (status {:?}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        out.status.code()
    );
    let aot_val = stdout
        .lines()
        .find_map(|line| line.strip_prefix("RESULT="))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or_else(|| {
            panic!("[{label}] AOT stdout missing `RESULT=<i64>`:\nstdout:\n{stdout}\nstderr:\n{stderr}")
        });
    assert_eq!(
        aot_val, jit_val,
        "[{label}] Cranelift AOT ({aot_val}) != Cranelift JIT ({jit_val})"
    );
    let _ = std::fs::remove_dir_all(&work_dir);
    (jit_val, proof.states_explored)
}

// =============================================================================
// Test 1: Multi-Yield `fiber` Inside `while`/`for`/`if`/`elif`/`else` + `resume_val`
// =============================================================================

#[test]
fn fiber_e2e_loops_branches_and_resume_val_jit_and_aot() {
    let src = r#"
fiber loop_branch_fiber (mode, limit)
  acc = 0
  if mode == 0
    # while loop with continue, break, and resume_val accumulation
    i = 0
    while i < limit
      i += 1
      if i == 2
        continue
      end
      if i == 5
        break
      end
      rv = yield (i * 10)
      acc = acc + rv + i
    end
    return acc
  elif mode == 1
    # nested for-range loops with yield inside inner loop
    for r in 0..limit
      for c in 0..2
        rv = yield (r * 10 + c)
        acc = acc + rv + r + c
      end
    end
    return acc
  else
    # 0-yield fast path
    return limit * 100 + 7
  end
end

io run_test () -> i64
  # Mode 0: limit=6 -> visits i=1,3,4 (skips 2, breaks at 5), yields 10, 30, 40
  f0 = fiber_new loop_branch_fiber 0 6
  assert_eq (ptr_read_i64 f0 0) 0
  assert_eq (ptr_read_i64 f0 8) 1
  assert_eq (ptr_read_i64 f0 32) 0

  assert_eq (fiber_step f0 0) 1
  assert_eq (fiber_result f0) 10
  assert_eq (fiber_step f0 100) 1
  assert_eq (fiber_result f0) 30
  assert_eq (fiber_step f0 200) 1
  assert_eq (fiber_result f0) 40
  assert_eq (fiber_step f0 300) 0
  r0 = fiber_result f0
  # r0 = (100+1) + (200+3) + (300+4) = 608
  assert_eq r0 608
  # Re-stepping completed fiber is idempotent FIBER_DONE
  assert_eq (ptr_read_i64 f0 0) -1
  assert_eq (fiber_step f0 999) 0
  assert_eq (fiber_result f0) 608

  # Mode 1: limit=3, inner 0..2 -> 6 yields: 0, 1, 10, 11, 20, 21
  f1 = fiber_new loop_branch_fiber 1 3
  sum_y = 0
  step_n = 0
  while 1
    st = fiber_step f1 (step_n * 5)
    if st == 0
      break
    end
    assert_eq st 1
    sum_y = sum_y + (fiber_result f1)
    step_n += 1
  end
  r1 = fiber_result f1
  # sum_y = 0+1+10+11+20+21 = 63
  # step_n at each resume: 1,2,3,4,5,6 -> resume vals 5,10,15,20,25,30 (sum=105)
  # sum(r+c) = (0+0)+(0+1)+(1+0)+(1+1)+(2+0)+(2+1) = 9
  # r1 = 105 + 9 = 114
  assert_eq step_n 6
  assert_eq sum_y 63
  assert_eq r1 114

  # Mode 2 (else branch): 0 yields -> immediate DONE with 407
  f2 = fiber_new loop_branch_fiber 2 4
  assert_eq (fiber_step f2 0) 0
  r2 = fiber_result f2
  assert_eq r2 407

  return r0 * 1000000 + r1 * 1000 + r2
end

io main ()
  res = run_test
  out = bytes_new 64
  bytes_push out "RESULT=" 7
  bytes_push_i64 out res
  bytes_push_u8 out 10
  _w = io_write 1 (bytes_ptr out) (bytes_len out)
end
"#;
    let module = parse_module(src).expect("parse loop/branch fiber module");
    let checked = ultra_check::check_module(module).expect("check loop/branch fiber module");
    // 608 * 1_000_000 + 114 * 1_000 + 407 = 608_114_407
    verify_jit_aot_and_check("loops_branches_resume", &checked, 608_114_407);
}

// =============================================================================
// Test 2: `yield_wait_read`, `yield_wait_write`, `yield_sleep` + `FiberSched`
// =============================================================================

#[test]
fn fiber_e2e_wait_read_write_sleep_status_codes_jit_and_aot() {
    let src = r#"use fiber

fiber io_reactor_worker (fd, sleep_ms)
  ev_r = yield_wait_read fd
  ev_w = yield_wait_write (fd + 1)
  woke_at = yield_sleep sleep_ms
  y_val = yield (ev_r * 10 + ev_w)
  return woke_at + y_val
end

io run_test () -> i64
  sched = fsched_new 8
  fr = fiber_new io_reactor_worker 42 250
  fid = fsched_spawn sched fr
  assert_eq fid 0

  # Step 1: parks in WAIT_READ on fd=42
  cur = fsched_next_ready sched
  assert_eq cur 0
  st1 = fiber_step fr 0
  out1 = fiber_result fr
  assert_eq st1 (FIBER_WAIT_READ)
  assert_eq out1 42
  assert_eq (fiber_status fr) (FIBER_WAIT_READ)
  _h1 = fsched_handle_status sched cur st1 out1
  assert_eq (fsched_wait_read_count sched) 1
  assert_eq (fsched_ready_len sched) 0

  # Reactor delivers READ event (mask=1) on fd=42 -> wakes fiber
  assert_eq (fsched_wake_fd sched 42 (FIBER_EV_READ)) 1
  assert_eq (fsched_wait_read_count sched) 0

  # Step 2: parks in WAIT_WRITE on fd=43
  cur2 = fsched_next_ready sched
  assert_eq cur2 0
  st2 = fiber_step fr (fsched_pending_resume sched cur2)
  out2 = fiber_result fr
  assert_eq st2 (FIBER_WAIT_WRITE)
  assert_eq out2 43
  assert_eq (fiber_status fr) (FIBER_WAIT_WRITE)
  _h2 = fsched_handle_status sched cur2 st2 out2
  assert_eq (fsched_wait_write_count sched) 1

  # Reactor delivers WRITE event (mask=2) on fd=43 -> wakes fiber
  assert_eq (fsched_wake_fd sched 43 (FIBER_EV_WRITE)) 1
  assert_eq (fsched_wait_write_count sched) 0

  # Step 3: parks in WAIT_TIMER for 250 ms
  cur3 = fsched_next_ready sched
  assert_eq cur3 0
  st3 = fiber_step fr (fsched_pending_resume sched cur3)
  out3 = fiber_result fr
  assert_eq st3 (FIBER_WAIT_TIMER)
  assert_eq out3 250
  assert_eq (fiber_status fr) (FIBER_WAIT_TIMER)
  _h3 = fsched_handle_status sched cur3 st3 out3
  assert_eq (fsched_wait_timer_count sched) 1
  assert_eq (fsched_next_timer_due sched) 250

  # Virtual clock advances to 250 ms -> wakes timer fiber with resume_val=250
  assert_eq (fsched_wake_timers sched 250) 1
  assert_eq (fsched_wait_timer_count sched) 0

  # Step 4: cooperative YIELD with (ev_r * 10 + ev_w) = 1*10 + 2 = 12
  cur4 = fsched_next_ready sched
  assert_eq cur4 0
  st4 = fiber_step fr (fsched_pending_resume sched cur4)
  out4 = fiber_result fr
  assert_eq st4 (FIBER_YIELD)
  assert_eq out4 12
  _h4 = fsched_handle_status sched cur4 st4 out4

  # Deliver resume_val=88 via fsched_wake and step to DONE
  _wk = fsched_wake sched 0 88
  cur5 = fsched_next_ready sched
  assert_eq cur5 0
  st5 = fiber_step fr (fsched_pending_resume sched cur5)
  out5 = fiber_result fr
  assert_eq st5 (FIBER_DONE)
  assert_eq out5 338
  _h5 = fsched_handle_status sched cur5 st5 out5
  assert_eq (fsched_is_done sched) 1
  assert_eq (fsched_completed_count sched) 1
  return out5
end

io main ()
  res = run_test
  out = bytes_new 64
  bytes_push out "RESULT=" 7
  bytes_push_i64 out res
  bytes_push_u8 out 10
  _w = io_write 1 (bytes_ptr out) (bytes_len out)
end
"#;
    let module = parse_module(src).expect("parse reactor status fiber module");
    let checked = ultra_check::check_module(module).expect("check reactor status fiber module");
    // woke_at (250) + y_val (88) = 338
    verify_jit_aot_and_check("wait_read_write_sleep", &checked, 338);
}

// =============================================================================
// Test 3: Real `use fiber` Integration — 50 `fiber` Coroutines on `FiberSched`
//         + Cooperative Producer/Consumer over Bounded `FiberChan`
// =============================================================================

#[test]
fn fiber_e2e_50_coroutines_and_chan_on_fiber_sched_jit_and_aot() {
    let src = r#"use fiber

# 50 concurrent stackless coroutines cooperatively stepping on FiberSched.
fiber sum_worker (id, rounds, results:vec)
  acc = 0
  step = 1
  while step <= rounds
    rv = yield ((id + 1) * step)
    acc = acc + (id + 1) * step + rv
    step += 1
  end
  vec_set results id acc
  return acc
end

# Cooperative producer pushing `count` items into a tiny bounded FiberChan (cap=3).
# Pushes greedily until the channel hits capacity, then yields sentinel `999999`
# while parked by `fchan_send_or_wait` until the consumer drains an item and wakes it.
fiber chan_producer (ch:FiberChan, sched:FiberSched, fid_box:vec, count)
  i = 0
  while i < count
    my_fid = vec_get fid_box 0
    val = (i + 1) * 10
    rc = fchan_send_or_wait ch sched my_fid val
    if rc == 1
      i += 1
    elif rc == 0
      yield 999999
    else
      break
    end
  end
  _cl = fchan_close ch sched
  return i
end

# Cooperative consumer draining FiberChan greedily until empty (parking on `recv_wait_fids`)
# or closed & empty.
fiber chan_consumer (ch:FiberChan, sched:FiberSched, fid_box:vec, out_sum:vec)
  tmp = vec_new 1
  total = 0
  got = 0
  while 1
    my_fid = vec_get fid_box 0
    rc = fchan_recv_or_wait ch sched my_fid tmp
    if rc == 1
      total = total + (vec_get tmp 0)
      got += 1
    elif rc == 0
      yield 999999
    else
      break
    end
  end
  vec_set out_sum 0 total
  return got
end

io run_test () -> i64
  # Part A: Spawn 50 real `fiber` coroutines on FiberSched (4 rounds each = 250 steps).
  n = 50
  sched = fsched_new 64
  results = vec_new n
  for i in 0..n
    vec_push results 0
  end
  for i in 0..n
    fr = fiber_new sum_worker i 4 results
    fid = fsched_spawn sched fr
    assert_eq fid i
  end
  assert_eq (fsched_active_count sched) 50

  yield_total = 0
  while (fsched_is_done sched) == 0
    fid = fsched_next_ready sched
    assert (fid >= 0)
    fr = fsched_frame sched fid
    st = fiber_step fr 1
    outv = fiber_result fr
    if st == (FIBER_YIELD)
      yield_total = yield_total + outv
    end
    _h = fsched_handle_status sched fid st outv
  end

  assert_eq (fsched_completed_count sched) 50
  assert_eq (fsched_active_count sched) 0
  assert_eq (fsched_free_slots sched) 64

  # Closed-form verification:
  # Each worker i in 0..50 sums (i+1)*(1+2+3+4) + 4*1 = 10*(i+1) + 4.
  # Sum over i=0..50 of (i+1) = 50*51/2 = 1275.
  # yield_total = 10 * 1275 = 12750; acc_total = 12750 + 50*4 = 12950.
  assert_eq yield_total 12750
  acc_total = 0
  for i in 0..n
    acc_total = acc_total + (vec_get results i)
  end
  assert_eq acc_total 12950

  # Part B: Cooperative producer/consumer over bounded FiberChan (cap=3, 20 items).
  ch = fchan_new 3
  prod_fid_box = vec_new 1
  vec_push prod_fid_box -1
  cons_fid_box = vec_new 1
  vec_push cons_fid_box -1
  out_sum = vec_new 1
  vec_push out_sum 0

  pfr = fiber_new chan_producer ch sched prod_fid_box 20
  cfr = fiber_new chan_consumer ch sched cons_fid_box out_sum
  pfid = fsched_spawn sched pfr
  cfid = fsched_spawn sched cfr
  vec_set prod_fid_box 0 pfid
  vec_set cons_fid_box 0 cfid

  park_events = 0
  while (fsched_is_done sched) == 0
    fid = fsched_next_ready sched
    assert (fid >= 0)
    fr = fsched_frame sched fid
    rv = fsched_pending_resume sched fid
    st = fiber_step fr rv
    outv = fiber_result fr
    if st == (FIBER_YIELD) && outv == 999999
      park_events += 1
    else
      _h = fsched_handle_status sched fid st outv
    end
  end

  # Verify backpressure parking actually occurred (cap=3 < 20 items) and every item arrived!
  assert (park_events > 0)
  assert_eq (fchan_is_closed ch) 1
  assert_eq (fchan_is_empty ch) 1
  # Sum of 10, 20, ..., 200 = 10 * (20 * 21 / 2) = 2100.
  chan_sum = vec_get out_sum 0
  assert_eq chan_sum 2100

  return acc_total * 10000 + chan_sum
end

io main ()
  res = run_test
  out = bytes_new 64
  bytes_push out "RESULT=" 7
  bytes_push_i64 out res
  bytes_push_u8 out 10
  _w = io_write 1 (bytes_ptr out) (bytes_len out)
end
"#;
    let module = parse_module(src).expect("parse 50-fiber + chan module");
    let checked = ultra_check::check_module(module).expect("check 50-fiber + chan module");
    // 12950 * 10000 + 2100 = 129_502_100
    verify_jit_aot_and_check("50_fibers_and_chan", &checked, 129_502_100);
}

// =============================================================================
// Test 4: Real `use fiber` `FiberDst` Seed Exploration + Exact Replay Digest
// =============================================================================

#[test]
fn fiber_e2e_fiber_dst_seed_exploration_and_exact_replay_digest_jit_and_aot() {
    let src = r#"use fiber

# Worker fiber updating shared state across yield points (sensitive to interleaving).
fiber dst_worker (wid, shared:vec, iters)
  i = 0
  while i < iters
    cur = vec_get shared 0
    _r = yield (wid * 100 + i)
    vec_set shared 0 (cur + wid + 1)
    i += 1
  end
  return wid
end

# Timer fiber sleeping on virtual clock via `yield_sleep`.
fiber dst_sleeper (delay_ms, shared:vec)
  t1 = yield_sleep delay_ms
  t2 = yield_sleep delay_ms
  vec_set shared 1 (t1 + t2)
  return t2
end

# Runs one complete deterministic FiberDst scenario for `seed`, storing
# `[digest, steps, vadv, final_shared0, final_shared1]` into `out_stats` and
# copying the full fiber-ID schedule into `out_sched`.
io run_dst_seed (seed:i64, out_stats:vec, out_sched:vec) -> i64
  sched = fsched_new 16
  d = fdst_new sched seed 1000
  shared = vec_new 2
  vec_push shared 0
  vec_push shared 0

  _f0 = fsched_spawn sched (fiber_new dst_worker 1 shared 4)
  _f1 = fsched_spawn sched (fiber_new dst_worker 2 shared 4)
  _f2 = fsched_spawn sched (fiber_new dst_sleeper 15 shared)

  while (fsched_is_done sched) == 0
    fid = fdst_pick_next d
    if fid < 0
      break
    end
    fr = fsched_frame sched fid
    rv = fsched_pending_resume sched fid
    st = fiber_step fr rv
    outv = fiber_result fr
    _r = fdst_record_outcome d fid st outv
  end

  assert_eq (fsched_is_done sched) 1
  assert_eq (fsched_completed_count sched) 3
  # Sleeper slept 15ms twice: t1=15, t2=30 -> t1+t2 = 45
  assert_eq (vec_get shared 1) 45

  dig = fdst_digest d
  steps = fdst_step_count d
  vadv = fdst_virtual_advances d
  vec_clear out_stats
  vec_push out_stats dig
  vec_push out_stats steps
  vec_push out_stats vadv
  vec_push out_stats (vec_get shared 0)
  vec_push out_stats (vec_get shared 1)
  _cp = fdst_trace_copy_fids d out_sched
  return dig
end

io run_test () -> i64
  stats = vec_new 5
  sched_a = vec_new 64
  sched_b = vec_new 64
  seen_digests = vec_new 32

  # Explore 30 seeds and count distinct deterministic schedule digests & lost-update races.
  distinct = 0
  races = 0
  for s in 100..130
    dig = run_dst_seed s stats sched_a
    # Expected atomic sum without races: 4*(1+1) + 4*(2+1) = 20; interleaved reads lose updates (<20).
    if (vec_get stats 3) < 20
      races += 1
    end
    found = 0
    nd = vec_len seen_digests
    for j in 0..nd
      if (vec_get seen_digests j) == dig
        found = 1
        break
      end
    end
    if found == 0
      vec_push seen_digests dig
      distinct += 1
    end
  end

  # Must explore many distinct interleavings and catch lost-update races deterministically!
  assert (distinct >= 15)
  assert (races >= 10)

  # Exact deterministic replay verification for seed 117:
  stats_a = vec_new 5
  stats_b = vec_new 5
  dig_a = run_dst_seed 117 stats_a sched_a
  dig_b = run_dst_seed 117 stats_b sched_b
  assert_eq dig_a dig_b
  assert_eq (vec_get stats_a 1) (vec_get stats_b 1)
  assert_eq (vec_get stats_a 2) (vec_get stats_b 2)
  assert_eq (vec_get stats_a 3) (vec_get stats_b 3)
  assert_eq (vec_get stats_a 4) 45
  assert_eq (vec_len sched_a) (vec_len sched_b)
  n_tr = vec_len sched_a
  for k in 0..n_tr
    assert_eq (vec_get sched_a k) (vec_get sched_b k)
  end
  assert_eq (fdst_replay_digest 117 sched_a) (fdst_replay_digest 117 sched_b)

  # Return a stable checksum proving virtual clock + exact replay + multi-seed diversity.
  return (vec_get stats_a 4) * 1000 + (vec_get stats_a 2) * 100 + 1
end

io main ()
  res = run_test
  out = bytes_new 64
  bytes_push out "RESULT=" 7
  bytes_push_i64 out res
  bytes_push_u8 out 10
  _w = io_write 1 (bytes_ptr out) (bytes_len out)
end
"#;
    let module = parse_module(src).expect("parse FiberDst E2E module");
    let checked = ultra_check::check_module(module).expect("check FiberDst E2E module");
    // shared[1] = 45, virtual_advances = 2 (two 15ms sleeps) -> 45*1000 + 2*100 + 1 = 45201
    verify_jit_aot_and_check("fiber_dst_replay", &checked, 45_201);
}

// =============================================================================
// Test 5: Real `use actor` Integration — `fiber`-Backed Actors Doing Ping-Pong,
//         RPC `call`/`reply`, and `Supervisor` Crash Restart (+ 118 COI States!)
// =============================================================================

#[test]
fn fiber_e2e_actor_system_ping_pong_rpc_and_supervisor_restart_jit_and_aot() {
    let src = r#"use actor

# Helper copying freshly initialized fiber frame header + first 4 live slots into a
# supervisor-restarted actor frame slot (preserving RFD0006 ABI layout).
io copy_fiber_frame (dst:i64, src:i64) -> i64
  for w in 0..8
    off = w << 3
    ptr_write_i64 dst off (ptr_read_i64 src off)
  end
  return 1
end

# Real `fiber`-backed server actor handling:
#   tag 1  (PING): sends PONG (tag 2, arg0 + 10) back to sender in arg1
#   tag 10 (RPC):  computes arg0 * 7 + arg1 and replies via `asys_reply`
#   tag 99 (STOP): terminates cleanly returning handled message count
fiber server_actor (sys:ActorSystem, aid_box:vec)
  env = vec_new 5
  handled = 0
  while 1
    my_aid = vec_get aid_box 0
    rc = asys_recv sys my_aid env
    if rc == (MB_OK)
      tag = vec_get env 0
      a0 = vec_get env 1
      a1 = vec_get env 2
      reply_aid = vec_get env 3
      reply_id = vec_get env 4
      if tag == 1
        _s = asys_send sys a1 2 (a0 + 10) my_aid
        handled += 1
        yield 0
      elif tag == 10
        ans = a0 * 7 + a1
        _r = asys_reply sys reply_aid reply_id 11 ans 0
        handled += 1
        yield 0
      else
        break
      end
    elif rc == (MB_EMPTY)
      yield 999999
    else
      break
    end
  end
  return handled
end

# Real `fiber`-backed client actor doing 5 ping-pong rounds + 3 correlated RPC call/reply
# exchanges with `server_actor`, then stopping it cleanly.
fiber client_actor (sys:ActorSystem, aid_box:vec, server_aid:i64, out_box:vec)
  env = vec_new 5
  my_aid = vec_get aid_box 0

  # 5 fire-and-forget ping-pong rounds: payloads 1..=5 -> pongs 11..=15 (sum = 65)
  pong_sum = 0
  for i in 1..6
    assert_eq (asys_send sys server_aid 1 i my_aid) (MB_OK)
    while 1
      rc = asys_recv sys my_aid env
      if rc == (MB_OK)
        assert_eq (vec_get env 0) 2
        pong_sum = pong_sum + (vec_get env 1)
        break
      elif rc == (MB_EMPTY)
        yield 999999
      else
        break
      end
    end
  end

  # 3 correlated RPC `asys_call` / `asys_reply` requests:
  #   (3, 4) -> 25, (5, 6) -> 41, (10, 2) -> 72 (sum = 138)
  rpc_sum = 0
  for k in 0..3
    x = if k == 0 then 3 else (if k == 1 then 5 else 10 end) end
    y = if k == 0 then 4 else (if k == 1 then 6 else 2 end) end
    cid = asys_call sys my_aid server_aid 10 x y
    assert (cid > 0)
    while 1
      rc = asys_recv_reply sys my_aid cid env
      if rc == (MB_OK)
        assert_eq (vec_get env 0) 11
        assert_eq (vec_get env 4) cid
        rpc_sum = rpc_sum + (vec_get env 1)
        break
      elif rc == (MB_EMPTY)
        yield 999999
      else
        break
      end
    end
  end

  # Stop server actor cleanly
  assert_eq (asys_send sys server_aid 99 0 0) (MB_OK)
  vec_set out_box 0 pong_sum
  vec_set out_box 1 rpc_sum
  return pong_sum + rpc_sum
end

# Real `fiber`-backed supervised worker that crashes once (exit code -42) on generation 1,
# then succeeds cleanly with `777` after Supervisor restarts it into generation 2.
fiber flaky_worker (state_box:vec)
  attempts = vec_get state_box 0
  vec_set state_box 0 (attempts + 1)
  yield (attempts + 1)
  if attempts == 0
    return -42
  end
  vec_set state_box 1 777
  return 777
end

io run_test () -> i64
  sched = fsched_new 32
  sys = asys_new sched 32

  # --- Part A: Ping-pong + RPC call/reply between real `fiber`-backed actors ---
  srv_aid_box = vec_new 1
  vec_push srv_aid_box -1
  cli_aid_box = vec_new 1
  vec_push cli_aid_box -1
  out_box = vec_new 2
  vec_push out_box 0
  vec_push out_box 0

  srv_fr = fiber_new server_actor sys srv_aid_box
  srv_aid = asys_spawn_with_frame sys srv_fr 6 16
  vec_set srv_aid_box 0 srv_aid

  cli_fr = fiber_new client_actor sys cli_aid_box srv_aid out_box
  cli_aid = asys_spawn_with_frame sys cli_fr 6 16
  vec_set cli_aid_box 0 cli_aid

  # --- Part B: Supervised `fiber`-backed actor with crash + SUP_ONE_FOR_ONE restart ---
  sup = sup_new sys (SUP_ONE_FOR_ONE) 3 1000
  flaky_state = vec_new 2
  vec_push flaky_state 0
  vec_push flaky_state 0
  flaky_fr = fiber_new flaky_worker flaky_state
  flaky_aid = asys_spawn_with_frame sys flaky_fr 4 8
  assert_eq (sup_add_child sup flaky_aid) 0

  restarts_seen = 0
  while (fsched_is_done sched) == 0
    fid = fsched_next_ready sched
    assert (fid >= 0)
    aid = asys_aid_from_fid sys fid
    fr = fsched_frame sched fid
    rv = fsched_pending_resume sched fid
    st = fiber_step fr rv
    outv = fiber_result fr

    if st == (FIBER_YIELD) && outv == 999999
      # Actor parked on empty mailbox/reply_mb; woken automatically by asys_send/asys_reply.
      _noop = 0
    elif st == (FIBER_DONE)
      if aid == flaky_aid && outv < 0
        # Abnormal crash -> report to Supervisor!
        act = sup_on_child_exit sup flaky_aid outv
        assert_eq act (SUP_ACT_RESTARTED)
        assert_eq (asys_generation sys flaky_aid) 2
        assert_eq (sup_total_restarts sup) 1
        # Initialize restarted actor's frame with a fresh `flaky_worker` fiber state
        fresh = fiber_new flaky_worker flaky_state
        _cp = copy_fiber_frame (asys_frame sys flaky_aid) fresh
        restarts_seen += 1
      else
        _st = asys_stop sys aid
      end
    else
      _h = fsched_handle_status sched fid st outv
    end
  end

  pong_sum = vec_get out_box 0
  rpc_sum = vec_get out_box 1
  flaky_ok = vec_get flaky_state 1
  assert_eq pong_sum 65
  assert_eq rpc_sum 138
  assert_eq restarts_seen 1
  assert_eq (vec_get flaky_state 0) 2
  assert_eq flaky_ok 777
  assert_eq (asys_generation sys flaky_aid) 2
  assert_eq (sup_status sup) (SUP_STATUS_RUNNING)
  assert_eq (asys_live_count sys) 0
  assert_eq (asys_dead_letters sys) 0

  return pong_sum * 1000000 + rpc_sum * 1000 + flaky_ok
end

io main ()
  res = run_test
  out = bytes_new 64
  bytes_push out "RESULT=" 7
  bytes_push_i64 out res
  bytes_push_u8 out 10
  _w = io_write 1 (bytes_ptr out) (bytes_len out)
end
"#;
    let module = parse_module(src).expect("parse actor + supervisor fiber E2E module");
    let checked = ultra_check::check_module(module).expect("check actor + supervisor fiber module");
    // 65 * 1_000_000 + 138 * 1_000 + 777 = 65_138_777
    let (_, states_explored) =
        verify_jit_aot_and_check("actor_ping_pong_rpc_supervisor", &checked, 65_138_777);
    assert_eq!(
        states_explored, 118,
        "use actor must verify Spock-checked ActorLifecycle (118 COI states, exhaustive:true)"
    );
}

// =============================================================================
// Test 6: Multi-File Imported & Local `fiber`s Merged Across `use` Boundaries
// =============================================================================

#[test]
fn fiber_e2e_multi_file_imported_fibers_jit_and_aot() {
    let dir = unique_tmp_dir("multi_file_fibers");
    let lib_path = dir.join("math_fibers.ultra");
    let main_path = dir.join("main.ultra");

    std::fs::write(
        &lib_path,
        r#"
fiber _internal_scale (x)
  r = yield (x * 2)
  return x * 2 + r
end

fiber double_stream (start, count)
  v = start
  i = 0
  while i < count
    r = yield v
    v = v * 2 + r
    i += 1
  end
  return v
end

io run_internal (x) -> i64
  f = fiber_new _internal_scale x
  _s1 = fiber_step f 0
  _s2 = fiber_step f 5
  return fiber_result f
end
"#,
    )
    .expect("write math_fibers.ultra");

    let main_src = r#"use ./math_fibers as mf

fiber add_stream (base, step)
  a = yield (base + step)
  b = yield (base + step * 2 + a)
  return a + b
end

io run_test () -> i64
  f1 = fiber_new mf.double_stream 3 3
  f2 = fiber_new add_stream 10 4

  # Interleave imported fiber `f1` and local fiber `f2` through merged `__fiber_dispatch`
  assert_eq (fiber_step f1 0) 1
  assert_eq (fiber_result f1) 3
  assert_eq (fiber_step f2 0) 1
  assert_eq (fiber_result f2) 14

  assert_eq (fiber_step f1 1) 1
  assert_eq (fiber_result f1) 7
  assert_eq (fiber_step f2 6) 1
  assert_eq (fiber_result f2) 24

  assert_eq (fiber_step f1 2) 1
  assert_eq (fiber_result f1) 16
  assert_eq (fiber_step f2 9) 0
  r2 = fiber_result f2
  assert_eq r2 15

  assert_eq (fiber_step f1 3) 0
  r1 = fiber_result f1
  assert_eq r1 35

  hid = mf.run_internal 11
  assert_eq hid 27

  return r1 * 10000 + r2 * 100 + hid
end

io main ()
  res = run_test
  out = bytes_new 64
  bytes_push out "RESULT=" 7
  bytes_push_i64 out res
  bytes_push_u8 out 10
  _w = io_write 1 (bytes_ptr out) (bytes_len out)
end
"#;
    std::fs::write(&main_path, main_src).expect("write main.ultra");

    let module = parse_module_from_path(main_src, &main_path)
        .expect("parse multi-file fiber project");
    let checked = ultra_check::check_module(module).expect("check multi-file fiber project");
    // r1=35, r2=15, hid=27 -> 35*10000 + 15*100 + 27 = 351_527
    verify_jit_aot_and_check("multi_file_imported_fibers", &checked, 351_527);

    let _ = std::fs::remove_dir_all(&dir);
}
