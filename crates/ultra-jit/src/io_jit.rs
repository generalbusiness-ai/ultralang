//! Cranelift native JIT compiler for pure-compute `io` routines.
//!
//! Compiles `io` routines that use scalar arithmetic, structured control flow
//! (`if`/`else`, `while`, `for_range`, `break`), `ptr_read_u8`, local stack-scoped
//! `buf_alloc` with bounds-checked `buf_set_i32`/`buf_get_u32`/`buf_set_u8`/`buf_get_u8`,
//! native scalar `fn` calls, and calls to other native `io` routines directly to native
//! ARM64/x86_64 machine code.

use crate::{
    EvalError, emit_cl_bin, emit_cl_un, emit_const_get, emit_scalar_fn_inline, is_inlinable_scalar,
};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    AbiParam, AtomicRmwOp, Block, FuncRef, InstBuilder, MemFlagsData, StackSlot,
    StackSlotData, StackSlotKind, Value as ClVal, types,
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::JITModule;
use cranelift_module::{FuncId, Linkage, Module as ClModule};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use ultra_check::CheckedModule;
use ultra_ir::{ContentHash, IoArg, IoDef, IoExpr, IoStmt};

struct ThreadRegistry {
    next_tid: i64,
    handles: HashMap<i64, std::thread::JoinHandle<i64>>,
}

fn thread_registry() -> &'static Mutex<ThreadRegistry> {
    static REG: OnceLock<Mutex<ThreadRegistry>> = OnceLock::new();
    REG.get_or_init(|| {
        Mutex::new(ThreadRegistry {
            next_tid: 1,
            handles: HashMap::new(),
        })
    })
}

/// Registers an OS thread handle and returns a unique positive opaque `tid`.
pub fn ultra_thread_register(handle: std::thread::JoinHandle<i64>) -> i64 {
    let mut reg = match thread_registry().lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let tid = reg.next_tid;
    reg.next_tid = reg.next_tid.saturating_add(1);
    reg.handles.insert(tid, handle);
    tid
}

/// Spawns a real OS thread running a compiled native `io` routine `func(&[arg]) -> i64`.
pub fn ultra_thread_spawn_native(func: NativeIoFn, arg: i64) -> i64 {
    let fn_addr = func as usize;
    match std::thread::Builder::new().spawn(move || {
        #[allow(unsafe_code)]
        let f: NativeIoFn = unsafe { std::mem::transmute(fn_addr) };
        let mark = ultra_collections_mark();
        let args = [arg];
        let res = f(args.as_ptr());
        ultra_collections_reclaim(mark, 0);
        res
    }) {
        Ok(handle) => ultra_thread_register(handle),
        Err(_) => 0,
    }
}

/// Joins an OS thread handle created by `thread_spawn` and returns its `i64` result.
/// Safely rejects invalid (`<= 0`, unknown) and double-join handles by returning `-1`.
pub extern "C" fn ultra_thread_join(tid: i64) -> i64 {
    if tid <= 0 {
        return -1;
    }
    let handle = {
        let mut reg = match thread_registry().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        reg.handles.remove(&tid)
    };
    match handle {
        Some(h) => h.join().unwrap_or(-1),
        None => -1,
    }
}

/// Returns the hardware logical CPU count (`>= 1`).
pub extern "C" fn ultra_cpu_count() -> i64 {
    std::thread::available_parallelism()
        .map(|n| n.get() as i64)
        .unwrap_or(1)
        .max(1)
}

pub(crate) fn emit_atomic_load_i64(b: &mut FunctionBuilder<'_>, ptr: ClVal, off: ClVal) -> ClVal {
    let addr = b.ins().iadd(ptr, off);
    b.ins().atomic_load(types::I64, MemFlagsData::new(), addr)
}

pub(crate) fn emit_atomic_load_u32(b: &mut FunctionBuilder<'_>, ptr: ClVal, off: ClVal) -> ClVal {
    let addr = b.ins().iadd(ptr, off);
    let v32 = b.ins().atomic_load(types::I32, MemFlagsData::new(), addr);
    b.ins().uextend(types::I64, v32)
}

pub(crate) fn emit_atomic_store_i64(
    b: &mut FunctionBuilder<'_>,
    ptr: ClVal,
    off: ClVal,
    val: ClVal,
) {
    let addr = b.ins().iadd(ptr, off);
    b.ins().atomic_store(MemFlagsData::new(), val, addr);
}

pub(crate) fn emit_atomic_store_u32(
    b: &mut FunctionBuilder<'_>,
    ptr: ClVal,
    off: ClVal,
    val: ClVal,
) {
    let addr = b.ins().iadd(ptr, off);
    let v32 = b.ins().ireduce(types::I32, val);
    b.ins().atomic_store(MemFlagsData::new(), v32, addr);
}

pub(crate) fn emit_atomic_cas_i64(
    b: &mut FunctionBuilder<'_>,
    ptr: ClVal,
    off: ClVal,
    expected: ClVal,
    desired: ClVal,
) -> ClVal {
    let addr = b.ins().iadd(ptr, off);
    b.ins()
        .atomic_cas(MemFlagsData::new(), addr, expected, desired)
}

pub(crate) fn emit_atomic_fetch_add_i64(
    b: &mut FunctionBuilder<'_>,
    ptr: ClVal,
    off: ClVal,
    delta: ClVal,
) -> ClVal {
    let addr = b.ins().iadd(ptr, off);
    b.ins().atomic_rmw(
        types::I64,
        MemFlagsData::new(),
        AtomicRmwOp::Add,
        addr,
        delta,
    )
}

pub(crate) fn emit_atomic_fence(b: &mut FunctionBuilder<'_>) {
    b.ins().fence();
}

/// Native compiled pure-compute `io` routine: takes pointer to `args: [i64; param_count]` -> `i64`.
pub type NativeIoFn = extern "C" fn(*const i64) -> i64;

/// Native intrinsic: returns `1` if `a[0..len] == b[0..len]`, else `0`.
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_eq(a: i64, b: i64, len: i64) -> i64 {
    if len <= 0 {
        return 1;
    }
    if a == 0 || b == 0 {
        return 0;
    }
    let n = len as usize;
    // SAFETY: Caller passes valid raw buffer/string pointers and byte length.
    let sa = unsafe { std::slice::from_raw_parts(a as *const u8, n) };
    let sb = unsafe { std::slice::from_raw_parts(b as *const u8, n) };
    i64::from(sa == sb)
}

/// Native intrinsic: SIMD substring search via `libc::memmem` on Unix; returns byte offset or `-1`.
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_find(hay: i64, hlen: i64, needle: i64, nlen: i64) -> i64 {
    if nlen <= 0 {
        return 0;
    }
    if hlen < nlen || hay == 0 || needle == 0 {
        return -1;
    }
    #[cfg(unix)]
    {
        // SAFETY: Caller passes valid haystack/needle pointers and byte lengths.
        let found = unsafe {
            libc::memmem(
                hay as *const libc::c_void,
                hlen as usize,
                needle as *const libc::c_void,
                nlen as usize,
            )
        };
        if found.is_null() {
            -1
        } else {
            (found as usize - hay as usize) as i64
        }
    }
    #[cfg(not(unix))]
    {
        // SAFETY: Caller passes valid haystack/needle pointers and byte lengths.
        let h = unsafe { std::slice::from_raw_parts(hay as *const u8, hlen as usize) };
        let n = unsafe { std::slice::from_raw_parts(needle as *const u8, nlen as usize) };
        h.windows(n.len())
            .position(|w| w == n)
            .map_or(-1, |idx| idx as i64)
    }
}

/// Native intrinsic: formats signed decimal `val` into `dst[0..cap]`, returns bytes written.
#[allow(unsafe_code)]
pub extern "C" fn ultra_fmt_i64(val: i64, dst: i64, cap: i64) -> i64 {
    if dst == 0 || cap <= 0 {
        return 0;
    }
    let mut tmp = [0u8; 24];
    let mut pos = tmp.len();
    let neg = val < 0;
    let mut u = val.unsigned_abs();
    if u == 0 {
        pos -= 1;
        tmp[pos] = b'0';
    } else {
        while u > 0 {
            pos -= 1;
            tmp[pos] = b'0' + (u % 10) as u8;
            u /= 10;
        }
    }
    if neg {
        pos -= 1;
        tmp[pos] = b'-';
    }
    let slice = &tmp[pos..];
    let n = slice.len().min(cap as usize);
    // SAFETY: Caller passes valid writable buffer pointer with at least `cap` bytes.
    let out = unsafe { std::slice::from_raw_parts_mut(dst as *mut u8, n) };
    out.copy_from_slice(&slice[..n]);
    n as i64
}

/// Native intrinsic: parses optional whitespace + sign + ASCII decimal digits from `ptr[0..len]`.
#[allow(unsafe_code)]
pub extern "C" fn ultra_parse_i64(ptr: i64, len: i64) -> i64 {
    if ptr == 0 || len <= 0 {
        return 0;
    }
    // SAFETY: Caller passes valid readable buffer pointer and byte length.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
    let mut i = 0usize;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    if i >= bytes.len() {
        return 0;
    }
    let neg = if bytes[i] == b'-' {
        i += 1;
        true
    } else if bytes[i] == b'+' {
        i += 1;
        false
    } else {
        false
    };
    let mut acc: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        let d = i64::from(bytes[i] - b'0');
        acc = acc.wrapping_mul(10).wrapping_add(d);
        i += 1;
    }
    if neg { acc.wrapping_neg() } else { acc }
}

/// Native intrinsic: SIMD single-byte search via `libc::memchr`; returns offset or `-1`.
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_find_u8(ptr: i64, len: i64, byte: i64) -> i64 {
    if ptr == 0 || len <= 0 {
        return -1;
    }
    // SAFETY: Caller passes valid readable pointer and byte length.
    let found = unsafe {
        libc::memchr(
            ptr as *const libc::c_void,
            (byte & 0xFF) as libc::c_int,
            len as usize,
        )
    };
    if found.is_null() {
        -1
    } else {
        (found as usize - ptr as usize) as i64
    }
}

/// Native intrinsic: ARM64 NEON 64B/iter (or 4x unrolled portable) byte-occurrence counter.
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_count_u8(ptr: i64, len: i64, byte: i64) -> i64 {
    if ptr == 0 || len <= 0 {
        return 0;
    }
    let n = len as usize;
    let needle = (byte & 0xFF) as u8;
    // SAFETY: Caller passes valid readable pointer and byte length.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, n) };
    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::*;
        let mut total: u64 = 0;
        let mut i: usize = 0;
        unsafe {
            let vneedle = vdupq_n_u8(needle);
            while i + 64 <= n {
                let mut acc0 = vdupq_n_u8(0);
                let mut acc1 = vdupq_n_u8(0);
                let mut acc2 = vdupq_n_u8(0);
                let mut acc3 = vdupq_n_u8(0);
                let inner_end = (i + 255 * 64).min(n - (n % 64));
                while i + 64 <= inner_end {
                    let p = bytes.as_ptr().add(i);
                    let m0 = vceqq_u8(vld1q_u8(p), vneedle);
                    let m1 = vceqq_u8(vld1q_u8(p.add(16)), vneedle);
                    let m2 = vceqq_u8(vld1q_u8(p.add(32)), vneedle);
                    let m3 = vceqq_u8(vld1q_u8(p.add(48)), vneedle);
                    acc0 = vsubq_u8(acc0, m0);
                    acc1 = vsubq_u8(acc1, m1);
                    acc2 = vsubq_u8(acc2, m2);
                    acc3 = vsubq_u8(acc3, m3);
                    i += 64;
                }
                total += u64::from(vaddlvq_u8(acc0))
                    + u64::from(vaddlvq_u8(acc1))
                    + u64::from(vaddlvq_u8(acc2))
                    + u64::from(vaddlvq_u8(acc3));
            }
        }
        while i < n {
            total += u64::from(bytes[i] == needle);
            i += 1;
        }
        total as i64
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let mut total: i64 = 0;
        for &b in bytes {
            total += i64::from(b == needle);
        }
        total
    }
}

/// Native intrinsic: counts bytes in `ptr[0..len]` where `lut[b] != 0` (256-entry `i64` LUT).
/// Uses ARM64 NEON `vqtbl4q_u8` (16B/step, automatic 1-op `lo-only` / 2-op `hi-ones` / 4-op general).
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_count_class(ptr: i64, len: i64, lut_ptr: i64) -> i64 {
    if ptr == 0 || len <= 0 || lut_ptr == 0 {
        return 0;
    }
    let n = len as usize;
    // SAFETY: Caller passes valid readable pointer, length, and 256-entry `i64` const LUT.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, n) };
    let lut = unsafe { std::slice::from_raw_parts(lut_ptr as *const i64, 256) };
    let mut tbl = [0u8; 256];
    let mut hi_zero = true;
    let mut hi_one = true;
    for k in 0..256 {
        let v = u8::from(lut[k] != 0);
        tbl[k] = v;
        if k >= 64 {
            if v != 0 {
                hi_zero = false;
            } else {
                hi_one = false;
            }
        }
    }
    let mut total: u64 = 0;
    let mut i: usize = 0;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        use std::arch::aarch64::*;
        let load_tbl4 = |base: *const u8| {
            uint8x16x4_t(
                vld1q_u8(base),
                vld1q_u8(base.add(16)),
                vld1q_u8(base.add(32)),
                vld1q_u8(base.add(48)),
            )
        };
        if hi_zero {
            let t0 = load_tbl4(tbl.as_ptr());
            while i + 16 <= n {
                let mut acc = vdupq_n_u8(0);
                let end = (i + 255 * 16).min(n - (n % 16));
                while i + 16 <= end {
                    let v = vld1q_u8(bytes.as_ptr().add(i));
                    acc = vaddq_u8(acc, vqtbl4q_u8(t0, v));
                    i += 16;
                }
                total += u64::from(vaddlvq_u8(acc));
            }
        } else if hi_one {
            let mut inv = [0u8; 64];
            for k in 0..64 {
                inv[k] = 1 - tbl[k];
            }
            let it0 = load_tbl4(inv.as_ptr());
            let ones = vdupq_n_u8(1);
            while i + 16 <= n {
                let mut acc = vdupq_n_u8(0);
                let end = (i + 255 * 16).min(n - (n % 16));
                while i + 16 <= end {
                    let v = vld1q_u8(bytes.as_ptr().add(i));
                    let m = veorq_u8(ones, vqtbl4q_u8(it0, v));
                    acc = vaddq_u8(acc, m);
                    i += 16;
                }
                total += u64::from(vaddlvq_u8(acc));
            }
        } else {
            let t0 = load_tbl4(tbl.as_ptr());
            let t1 = load_tbl4(tbl.as_ptr().add(64));
            let t2 = load_tbl4(tbl.as_ptr().add(128));
            let t3 = load_tbl4(tbl.as_ptr().add(192));
            let c64 = vdupq_n_u8(64);
            let c128 = vdupq_n_u8(128);
            let c192 = vdupq_n_u8(192);
            while i + 16 <= n {
                let mut acc = vdupq_n_u8(0);
                let end = (i + 255 * 16).min(n - (n % 16));
                while i + 16 <= end {
                    let v = vld1q_u8(bytes.as_ptr().add(i));
                    let m = vorrq_u8(
                        vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                        vorrq_u8(
                            vqtbl4q_u8(t2, vsubq_u8(v, c128)),
                            vqtbl4q_u8(t3, vsubq_u8(v, c192)),
                        ),
                    );
                    acc = vaddq_u8(acc, m);
                    i += 16;
                }
                total += u64::from(vaddlvq_u8(acc));
            }
        }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (hi_zero, hi_one);
    }
    while i < n {
        total += u64::from(tbl[bytes[i] as usize]);
        i += 1;
    }
    total as i64
}

/// Native intrinsic: counts `0 -> 1` rising-edge transitions of `lut[b] != 0` across `ptr[0..len]`.
/// Uses ARM64 NEON `vqtbl4q_u8` + `vextq_u8` + `vbicq_u8` (16B/step for ANY 256-entry `const` LUT!).
/// Returns `(runs << 1) | final_in` so callers can stream across chunks without losing state!
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_count_runs(ptr: i64, len: i64, lut_ptr: i64, init_in: i64) -> i64 {
    let mut in_run = u8::from(init_in != 0);
    if ptr == 0 || len <= 0 || lut_ptr == 0 {
        return i64::from(in_run);
    }
    let n = len as usize;
    // SAFETY: Caller passes valid readable pointer, length, and 256-entry `i64` const LUT.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, n) };
    let lut = unsafe { std::slice::from_raw_parts(lut_ptr as *const i64, 256) };
    let mut tbl = [0u8; 256];
    let mut hi_zero = true;
    let mut hi_one = true;
    for k in 0..256 {
        let v = u8::from(lut[k] != 0);
        tbl[k] = v;
        if k >= 64 {
            if v != 0 {
                hi_zero = false;
            } else {
                hi_one = false;
            }
        }
    }
    let mut runs: u64 = 0;
    let mut i: usize = 0;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        use std::arch::aarch64::*;
        let load_tbl4 = |base: *const u8| {
            uint8x16x4_t(
                vld1q_u8(base),
                vld1q_u8(base.add(16)),
                vld1q_u8(base.add(32)),
                vld1q_u8(base.add(48)),
            )
        };
        let mut prev_vec = vdupq_n_u8(in_run);
        if hi_zero {
            let t0 = load_tbl4(tbl.as_ptr());
            while i + 16 <= n {
                let mut acc = vdupq_n_u8(0);
                let end = (i + 255 * 16).min(n - (n % 16));
                while i + 16 <= end {
                    let v = vld1q_u8(bytes.as_ptr().add(i));
                    let m = vqtbl4q_u8(t0, v);
                    let prev = vextq_u8(prev_vec, m, 15);
                    acc = vaddq_u8(acc, vbicq_u8(m, prev));
                    prev_vec = m;
                    i += 16;
                }
                runs += u64::from(vaddlvq_u8(acc));
            }
        } else if hi_one {
            let mut inv = [0u8; 64];
            for k in 0..64 {
                inv[k] = 1 - tbl[k];
            }
            let it0 = load_tbl4(inv.as_ptr());
            let ones = vdupq_n_u8(1);
            while i + 16 <= n {
                let mut acc = vdupq_n_u8(0);
                let end = (i + 255 * 16).min(n - (n % 16));
                while i + 16 <= end {
                    let v = vld1q_u8(bytes.as_ptr().add(i));
                    let m = veorq_u8(ones, vqtbl4q_u8(it0, v));
                    let prev = vextq_u8(prev_vec, m, 15);
                    acc = vaddq_u8(acc, vbicq_u8(m, prev));
                    prev_vec = m;
                    i += 16;
                }
                runs += u64::from(vaddlvq_u8(acc));
            }
        } else {
            let t0 = load_tbl4(tbl.as_ptr());
            let t1 = load_tbl4(tbl.as_ptr().add(64));
            let t2 = load_tbl4(tbl.as_ptr().add(128));
            let t3 = load_tbl4(tbl.as_ptr().add(192));
            let c64 = vdupq_n_u8(64);
            let c128 = vdupq_n_u8(128);
            let c192 = vdupq_n_u8(192);
            while i + 16 <= n {
                let mut acc = vdupq_n_u8(0);
                let end = (i + 255 * 16).min(n - (n % 16));
                while i + 16 <= end {
                    let v = vld1q_u8(bytes.as_ptr().add(i));
                    let m = vorrq_u8(
                        vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                        vorrq_u8(
                            vqtbl4q_u8(t2, vsubq_u8(v, c128)),
                            vqtbl4q_u8(t3, vsubq_u8(v, c192)),
                        ),
                    );
                    let prev = vextq_u8(prev_vec, m, 15);
                    acc = vaddq_u8(acc, vbicq_u8(m, prev));
                    prev_vec = m;
                    i += 16;
                }
                runs += u64::from(vaddlvq_u8(acc));
            }
        }
        in_run = vgetq_lane_u8(prev_vec, 15);
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (hi_zero, hi_one);
    }
    while i < n {
        let cur = tbl[bytes[i] as usize];
        runs += u64::from(cur & (1 - in_run));
        in_run = cur;
        i += 1;
    }
    ((runs as i64) << 1) | i64::from(in_run)
}

/// Native intrinsic: ARM64 NEON `vqtbl4q_u8` + `ctz` index of first byte where `lut[b] != 0`, or `-1`.
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_find_class(ptr: i64, len: i64, lut_ptr: i64) -> i64 {
    if ptr == 0 || len <= 0 || lut_ptr == 0 {
        return -1;
    }
    let n = len as usize;
    // SAFETY: Caller passes valid readable pointer, length, and 256-entry `i64` const LUT.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, n) };
    let lut = unsafe { std::slice::from_raw_parts(lut_ptr as *const i64, 256) };
    // Fast path: 95% of lexer/parser calls hit within the first 16 bytes — avoid packing 256-entry LUT!
    let probe = n.min(16);
    for (k, &b) in bytes[..probe].iter().enumerate() {
        if lut[b as usize] != 0 {
            return k as i64;
        }
    }
    if n <= 16 {
        return -1;
    }
    let mut tbl = [0u8; 256];
    let mut hi_zero = true;
    let mut hi_one = true;
    for k in 0..256 {
        let v = u8::from(lut[k] != 0);
        tbl[k] = v;
        if k >= 64 {
            if v != 0 {
                hi_zero = false;
            } else {
                hi_one = false;
            }
        }
    }
    let mut i: usize = 16;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        use std::arch::aarch64::*;
        let load_tbl4 = |base: *const u8| {
            uint8x16x4_t(
                vld1q_u8(base),
                vld1q_u8(base.add(16)),
                vld1q_u8(base.add(32)),
                vld1q_u8(base.add(48)),
            )
        };
        let first_match = |m: uint8x16_t| -> Option<usize> {
            let mask = vtstq_u8(m, m);
            let nibs = vshrn_n_u16(vreinterpretq_u16_u8(mask), 4);
            let bits = vget_lane_u64(vreinterpret_u64_u8(nibs), 0);
            if bits != 0 {
                Some((bits.trailing_zeros() as usize) >> 2)
            } else {
                None
            }
        };
        if hi_zero {
            let t0 = load_tbl4(tbl.as_ptr());
            while i + 16 <= n {
                let m = vqtbl4q_u8(t0, vld1q_u8(bytes.as_ptr().add(i)));
                if let Some(off) = first_match(m) {
                    return (i + off) as i64;
                }
                i += 16;
            }
        } else if hi_one {
            let mut inv = [0u8; 64];
            for k in 0..64 {
                inv[k] = 1 - tbl[k];
            }
            let it0 = load_tbl4(inv.as_ptr());
            let ones = vdupq_n_u8(1);
            while i + 16 <= n {
                let m = veorq_u8(ones, vqtbl4q_u8(it0, vld1q_u8(bytes.as_ptr().add(i))));
                if let Some(off) = first_match(m) {
                    return (i + off) as i64;
                }
                i += 16;
            }
        } else {
            let t0 = load_tbl4(tbl.as_ptr());
            let t1 = load_tbl4(tbl.as_ptr().add(64));
            let t2 = load_tbl4(tbl.as_ptr().add(128));
            let t3 = load_tbl4(tbl.as_ptr().add(192));
            let c64 = vdupq_n_u8(64);
            let c128 = vdupq_n_u8(128);
            let c192 = vdupq_n_u8(192);
            while i + 16 <= n {
                let v = vld1q_u8(bytes.as_ptr().add(i));
                let m = vorrq_u8(
                    vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                    vorrq_u8(
                        vqtbl4q_u8(t2, vsubq_u8(v, c128)),
                        vqtbl4q_u8(t3, vsubq_u8(v, c192)),
                    ),
                );
                if let Some(off) = first_match(m) {
                    return (i + off) as i64;
                }
                i += 16;
            }
        }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (hi_zero, hi_one);
    }
    while i < n {
        if tbl[bytes[i] as usize] != 0 {
            return i as i64;
        }
        i += 1;
    }
    -1
}

/// Native intrinsic: deterministic 64-bit word-at-a-time byte-slice hash (identical in JIT & AOT!).
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_hash(ptr: i64, len: i64) -> i64 {
    let mut h: u64 = 0xcbf29ce484222325;
    if ptr != 0 && len > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
        let n = bytes.len();
        h ^= n as u64;
        let mut i = 0usize;
        while i + 8 <= n {
            let w = u64::from_le_bytes([
                bytes[i],
                bytes[i + 1],
                bytes[i + 2],
                bytes[i + 3],
                bytes[i + 4],
                bytes[i + 5],
                bytes[i + 6],
                bytes[i + 7],
            ]);
            h = (h ^ w).wrapping_mul(0x9e3779b97f4a7c15);
            h ^= h >> 32;
            i += 8;
        }
        if i < n {
            let mut tail = 0u64;
            let mut shift = 0u32;
            while i < n {
                tail |= u64::from(bytes[i]) << shift;
                shift += 8;
                i += 1;
            }
            h = (h ^ tail).wrapping_mul(0x9e3779b97f4a7c15);
            h ^= h >> 32;
        }
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d049bb133111eb);
    h ^= h >> 31;
    h as i64
}

/// Compile-time slice-by-8 IEEE 802.3 CRC-32 lookup table (polynomial `0xEDB88320`).
const CRC32_SLICE8: [[u32; 256]; 8] = {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut s = 1usize;
    while s < 8 {
        let mut j = 0usize;
        while j < 256 {
            let prev = t[s - 1][j];
            t[s][j] = (prev >> 8) ^ t[0][(prev & 0xFF) as usize];
            j += 1;
        }
        s += 1;
    }
    t
};

/// Native intrinsic: IEEE 802.3 CRC-32 with optional `seed` (returns unsigned 32-bit value in low 32 bits of `i64`).
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_crc32(ptr: i64, len: i64, seed: i64) -> i64 {
    let mut crc = !(seed as u32);
    if ptr != 0 && len > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
        let mut i = 0usize;
        let n = bytes.len();
        while i + 8 <= n {
            let lo =
                u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) ^ crc;
            let hi = u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]);
            crc = CRC32_SLICE8[7][(lo & 0xFF) as usize]
                ^ CRC32_SLICE8[6][((lo >> 8) & 0xFF) as usize]
                ^ CRC32_SLICE8[5][((lo >> 16) & 0xFF) as usize]
                ^ CRC32_SLICE8[4][(lo >> 24) as usize]
                ^ CRC32_SLICE8[3][(hi & 0xFF) as usize]
                ^ CRC32_SLICE8[2][((hi >> 8) & 0xFF) as usize]
                ^ CRC32_SLICE8[1][((hi >> 16) & 0xFF) as usize]
                ^ CRC32_SLICE8[0][(hi >> 24) as usize];
            i += 8;
        }
        while i < n {
            crc = (crc >> 8) ^ CRC32_SLICE8[0][((crc ^ u32::from(bytes[i])) & 0xFF) as usize];
            i += 1;
        }
    }
    i64::from(!crc)
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5,
    0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3,
    0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc,
    0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13,
    0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3,
    0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5,
    0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208,
    0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

#[inline]
fn sha256_compress(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (slot, chunk) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *slot = u32::from_be_bytes(*chunk);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(SHA256_K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "sha2")]
#[allow(unsafe_code)]
unsafe fn sha256_compress_blocks_arm64(state: &mut [u32; 8], data: *const u8, nblocks: usize) {
    use std::arch::aarch64::{
        vaddq_u32, vld1q_u32, vld1q_u8, vreinterpretq_u32_u8, vrev32q_u8, vsha256h2q_u32,
        vsha256hq_u32, vsha256su0q_u32, vsha256su1q_u32, vst1q_u32,
    };
    unsafe {
        let mut s0 = vld1q_u32(state.as_ptr());
        let mut s1 = vld1q_u32(state.as_ptr().add(4));
        let k_ptr = SHA256_K.as_ptr();
        for bi in 0..nblocks {
            let blk = data.add(bi * 64);
            let a0 = s0;
            let a1 = s1;
            let mut m0 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk)));
            let mut m1 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk.add(16))));
            let mut m2 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk.add(32))));
            let mut m3 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk.add(48))));
            macro_rules! r4 {
                ($m:expr, $r:expr) => {{
                    let t = vaddq_u32($m, vld1q_u32(k_ptr.add($r)));
                    let tmp = s0;
                    s0 = vsha256hq_u32(s0, s1, t);
                    s1 = vsha256h2q_u32(s1, tmp, t);
                }};
            }
            macro_rules! su {
                ($a:expr, $b:expr, $c:expr, $d:expr) => {{
                    $a = vsha256su1q_u32(vsha256su0q_u32($a, $b), $c, $d);
                }};
            }
            r4!(m0, 0);
            su!(m0, m1, m2, m3);
            r4!(m1, 4);
            su!(m1, m2, m3, m0);
            r4!(m2, 8);
            su!(m2, m3, m0, m1);
            r4!(m3, 12);
            su!(m3, m0, m1, m2);
            r4!(m0, 16);
            su!(m0, m1, m2, m3);
            r4!(m1, 20);
            su!(m1, m2, m3, m0);
            r4!(m2, 24);
            su!(m2, m3, m0, m1);
            r4!(m3, 28);
            su!(m3, m0, m1, m2);
            r4!(m0, 32);
            su!(m0, m1, m2, m3);
            r4!(m1, 36);
            su!(m1, m2, m3, m0);
            r4!(m2, 40);
            su!(m2, m3, m0, m1);
            r4!(m3, 44);
            su!(m3, m0, m1, m2);
            r4!(m0, 48);
            r4!(m1, 52);
            r4!(m2, 56);
            r4!(m3, 60);
            s0 = vaddq_u32(s0, a0);
            s1 = vaddq_u32(s1, a1);
        }
        vst1q_u32(state.as_mut_ptr(), s0);
        vst1q_u32(state.as_mut_ptr().add(4), s1);
    }
}

/// Native intrinsic: streaming FIPS 180-4 SHA-256/SHA-224 64-byte block compressor.
/// Updates 8 host-endian `u32` state words at `state_ptr` across `nblocks` contiguous 64-byte blocks
/// starting at `data_ptr`. Uses ARMv8 hardware `sha256h`/`sha256h2`/`sha256su0`/`sha256su1` when available.
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_sha256_blocks(state_ptr: i64, data_ptr: i64, nblocks: i64) -> i64 {
    if state_ptr == 0 || data_ptr == 0 || nblocks <= 0 {
        return 0;
    }
    let nb = nblocks as usize;
    let st = unsafe { &mut *(state_ptr as *mut [u32; 8]) };
    let data = data_ptr as *const u8;
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("sha2") {
            unsafe {
                sha256_compress_blocks_arm64(st, data, nb);
            }
            return 0;
        }
    }
    for bi in 0..nb {
        let blk = unsafe { &*(data.add(bi * 64) as *const [u8; 64]) };
        sha256_compress(st, blk);
    }
    0
}

/// Native intrinsic: FIPS 180-4 SHA-256 returning a frame-reclaimed 64-byte lowercase hex `bytes` handle.
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_sha256(ptr: i64, len: i64) -> i64 {
    let data: &[u8] = if ptr != 0 && len > 0 {
        unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) }
    } else {
        &[]
    };
    let mut state: [u32; 8] = [
        0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
        0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
    ];
    let (chunks, rem) = data.as_chunks::<64>();
    for chunk in chunks {
        sha256_compress(&mut state, chunk);
    }
    let mut blk = [0u8; 64];
    blk[..rem.len()].copy_from_slice(rem);
    blk[rem.len()] = 0x80;
    if rem.len() >= 56 {
        sha256_compress(&mut state, &blk);
        blk = [0u8; 64];
    }
    let bit_len = (data.len() as u64).wrapping_mul(8);
    blk[56..64].copy_from_slice(&bit_len.to_be_bytes());
    sha256_compress(&mut state, &blk);

    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(64);
    for word in state {
        for byte in word.to_be_bytes() {
            out.push(HEX[(byte >> 4) as usize]);
            out.push(HEX[(byte & 0x0f) as usize]);
        }
    }
    alloc_bytes_handle(out, false)
}

#[cfg(all(unix, not(target_env = "musl")))]
#[repr(C)]
struct ZStream {
    next_in: *const u8,
    avail_in: libc::c_uint,
    total_in: libc::c_ulong,
    next_out: *mut u8,
    avail_out: libc::c_uint,
    total_out: libc::c_ulong,
    msg: *const libc::c_char,
    state: *mut libc::c_void,
    zalloc: *const libc::c_void,
    zfree: *const libc::c_void,
    opaque: *mut libc::c_void,
    data_type: libc::c_int,
    adler: libc::c_ulong,
    reserved: libc::c_ulong,
}

#[cfg(all(unix, not(target_env = "musl")))]
const Z_OK: libc::c_int = 0;
#[cfg(all(unix, not(target_env = "musl")))]
const Z_STREAM_END: libc::c_int = 1;
#[cfg(all(unix, not(target_env = "musl")))]
const Z_BUF_ERROR: libc::c_int = -5;
#[cfg(all(unix, not(target_env = "musl")))]
const Z_NO_FLUSH: libc::c_int = 0;
#[cfg(all(unix, not(target_env = "musl")))]
const Z_FINISH: libc::c_int = 4;
#[cfg(all(unix, not(target_env = "musl")))]
const Z_DEFLATED: libc::c_int = 8;
#[cfg(all(unix, not(target_env = "musl")))]
const Z_DEFAULT_STRATEGY: libc::c_int = 0;
#[cfg(all(unix, not(target_env = "musl")))]
const Z_DEFAULT_COMPRESSION: libc::c_int = -1;

#[cfg(all(unix, not(target_env = "musl")))]
#[allow(unsafe_code)]
#[link(name = "z")]
unsafe extern "C" {
    fn zlibVersion() -> *const libc::c_char;
    fn deflateInit2_(
        strm: *mut ZStream,
        level: libc::c_int,
        method: libc::c_int,
        window_bits: libc::c_int,
        mem_level: libc::c_int,
        strategy: libc::c_int,
        version: *const libc::c_char,
        stream_size: libc::c_int,
    ) -> libc::c_int;
    fn deflateBound(strm: *mut ZStream, source_len: libc::c_ulong) -> libc::c_ulong;
    fn deflate(strm: *mut ZStream, flush: libc::c_int) -> libc::c_int;
    fn deflateEnd(strm: *mut ZStream) -> libc::c_int;
    fn inflateInit2_(
        strm: *mut ZStream,
        window_bits: libc::c_int,
        version: *const libc::c_char,
        stream_size: libc::c_int,
    ) -> libc::c_int;
    fn inflateReset(strm: *mut ZStream) -> libc::c_int;
    fn inflate(strm: *mut ZStream, flush: libc::c_int) -> libc::c_int;
    fn inflateEnd(strm: *mut ZStream) -> libc::c_int;
}

/// Native intrinsic: portable compression (mode & 0xF: 0=raw DEFLATE, 1=zlib, 2=gzip;
/// (mode >> 4) & 0xF: level 0=default, 1..=9), returning a frame-reclaimed `bytes` handle or `0`.
#[cfg(all(unix, not(target_env = "musl")))]
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_compress(ptr: i64, len: i64, mode: i64) -> i64 {
    if len < 0 || (len > 0 && ptr == 0) || (mode & !0xFF) != 0 {
        return 0;
    }
    let fmt = mode & 0xF;
    let level_bits = (mode >> 4) & 0xF;
    if fmt > 2 || level_bits > 9 {
        return 0;
    }
    let window_bits: libc::c_int = match fmt {
        0 => -15,
        1 => 15,
        _ => 31,
    };
    let level: libc::c_int = if level_bits == 0 {
        Z_DEFAULT_COMPRESSION
    } else {
        level_bits as libc::c_int
    };

    let mut zs: ZStream = unsafe { std::mem::zeroed() };
    let init_rc = unsafe {
        deflateInit2_(
            &mut zs,
            level,
            Z_DEFLATED,
            window_bits,
            8,
            Z_DEFAULT_STRATEGY,
            zlibVersion(),
            std::mem::size_of::<ZStream>() as libc::c_int,
        )
    };
    if init_rc != Z_OK {
        return 0;
    }

    let in_len = len as usize;
    let init_cap = (unsafe { deflateBound(&mut zs, in_len as libc::c_ulong) } as usize).max(64);
    let mut out = Vec::<u8>::with_capacity(init_cap);
    static EMPTY: u8 = 0;
    let src: *const u8 = if in_len > 0 {
        ptr as *const u8
    } else {
        &EMPTY
    };
    zs.next_in = src;
    zs.avail_in = 0;

    const MAX_CHUNK: usize = 1 << 30;
    let mut in_off: usize = 0;
    let ok = loop {
        if zs.avail_in == 0 && in_off < in_len {
            let chunk = (in_len - in_off).min(MAX_CHUNK);
            zs.next_in = unsafe { src.add(in_off) };
            zs.avail_in = chunk as libc::c_uint;
            in_off += chunk;
        }
        let flush = if in_off == in_len {
            Z_FINISH
        } else {
            Z_NO_FLUSH
        };
        if out.len() == out.capacity() {
            let grow = out.capacity().max(64);
            if out.try_reserve(grow).is_err() {
                break false;
            }
        }
        let spare = out.spare_capacity_mut();
        let avail = spare.len().min(MAX_CHUNK);
        zs.next_out = spare.as_mut_ptr().cast::<u8>();
        zs.avail_out = avail as libc::c_uint;
        let rc = unsafe { deflate(&mut zs, flush) };
        let written = avail - (zs.avail_out as usize);
        unsafe { out.set_len(out.len() + written) };
        if rc == Z_STREAM_END {
            break true;
        }
        if rc == Z_OK || (rc == Z_BUF_ERROR && zs.avail_out == 0) {
            continue;
        }
        break false;
    };

    unsafe { deflateEnd(&mut zs) };
    if !ok {
        return 0;
    }
    alloc_bytes_handle(out, false)
}

#[cfg(any(not(unix), target_env = "musl"))]
pub extern "C" fn ultra_mem_compress(_ptr: i64, _len: i64, _mode: i64) -> i64 {
    0
}

/// Native intrinsic: portable decompression (mode & 0xF: 0=raw DEFLATE, 1=zlib, 2=gzip),
/// returning a frame-reclaimed `bytes` handle or `0` on corrupt/truncated input.
#[cfg(all(unix, not(target_env = "musl")))]
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_decompress(ptr: i64, len: i64, mode: i64) -> i64 {
    if ptr == 0 || len <= 0 || (mode & !0xFF) != 0 {
        return 0;
    }
    let fmt = mode & 0xF;
    if fmt > 2 {
        return 0;
    }
    let window_bits: libc::c_int = match fmt {
        0 => -15,
        1 => 15,
        _ => 31,
    };

    let mut zs: ZStream = unsafe { std::mem::zeroed() };
    let init_rc = unsafe {
        inflateInit2_(
            &mut zs,
            window_bits,
            zlibVersion(),
            std::mem::size_of::<ZStream>() as libc::c_int,
        )
    };
    if init_rc != Z_OK {
        return 0;
    }

    let in_len = len as usize;
    let init_cap = if in_len < (1 << 24) {
        in_len * 2
    } else {
        in_len
    }
    .max(64);
    let mut out = Vec::<u8>::with_capacity(init_cap);
    let src = ptr as *const u8;

    const MAX_CHUNK: usize = 1 << 30;
    let mut in_off: usize = 0;
    let ok = loop {
        if zs.avail_in == 0 && in_off < in_len {
            let chunk = (in_len - in_off).min(MAX_CHUNK);
            zs.next_in = unsafe { src.add(in_off) };
            zs.avail_in = chunk as libc::c_uint;
            in_off += chunk;
        }
        if out.len() == out.capacity() {
            let grow = out.capacity().max(64);
            if out.try_reserve(grow).is_err() {
                break false;
            }
        }
        let spare = out.spare_capacity_mut();
        let avail = spare.len().min(MAX_CHUNK);
        zs.next_out = spare.as_mut_ptr().cast::<u8>();
        zs.avail_out = avail as libc::c_uint;
        let rc = unsafe { inflate(&mut zs, Z_NO_FLUSH) };
        let written = avail - (zs.avail_out as usize);
        unsafe { out.set_len(out.len() + written) };
        if rc == Z_STREAM_END {
            if in_off < in_len || zs.avail_in > 0 {
                if fmt == 2 {
                    if unsafe { inflateReset(&mut zs) } != Z_OK {
                        break false;
                    }
                    continue;
                }
                break false;
            }
            break true;
        }
        if rc == Z_OK {
            if zs.avail_in == 0 && in_off == in_len && zs.avail_out > 0 {
                break false;
            }
            continue;
        }
        if rc == Z_BUF_ERROR && zs.avail_out == 0 {
            continue;
        }
        break false;
    };

    unsafe { inflateEnd(&mut zs) };
    if !ok {
        return 0;
    }
    alloc_bytes_handle(out, false)
}

#[cfg(any(not(unix), target_env = "musl"))]
pub extern "C" fn ultra_mem_decompress(_ptr: i64, _len: i64, _mode: i64) -> i64 {
    0
}

/// Native intrinsic: safe overlapping memory copy (`memmove`).
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_copy(dst: i64, src: i64, len: i64) -> i64 {
    if dst != 0 && src != 0 && len > 0 {
        unsafe {
            libc::memmove(
                dst as *mut libc::c_void,
                src as *const libc::c_void,
                len as usize,
            );
        }
    }
    0
}

/// Native intrinsic: fast memory fill (`memset`).
#[allow(unsafe_code)]
pub extern "C" fn ultra_mem_set(dst: i64, byte: i64, len: i64) -> i64 {
    if dst != 0 && len > 0 {
        unsafe {
            libc::memset(
                dst as *mut libc::c_void,
                (byte & 0xFF) as libc::c_int,
                len as usize,
            );
        }
    }
    0
}

// ---------------------------------------------------------------------------
// Safe auto-growing byte builders (`bytes`) & O(1) native hash maps (`map`)
// ---------------------------------------------------------------------------

const BYTES_HANDLE_TAG: u64 = 0x5542_0000_0000_0000;
const MAPS_HANDLE_TAG: u64 = 0x554D_0000_0000_0000;
const VECS_HANDLE_TAG: u64 = 0x5556_0000_0000_0000;
const REGEX_HANDLE_TAG: u64 = 0x5552_0000_0000_0000;
const HANDLE_MASK: u64 = 0xFFFF_0000_0000_0000;
const INDEX_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

#[cfg(unix)]
#[repr(C)]
struct PosixRegexBuf([u64; 16]);

#[cfg(any(target_os = "macos", target_env = "musl"))]
#[repr(C)]
struct PosixRegMatch {
    rm_so: isize,
    rm_eo: isize,
}

#[cfg(all(unix, not(target_os = "macos"), not(target_env = "musl")))]
#[repr(C)]
struct PosixRegMatch {
    rm_so: i32,
    rm_eo: i32,
}

#[cfg(unix)]
#[allow(unsafe_code)]
unsafe extern "C" {
    fn regcomp(preg: *mut PosixRegexBuf, pattern: *const libc::c_char, cflags: libc::c_int) -> libc::c_int;
    fn regexec(
        preg: *const PosixRegexBuf,
        string: *const libc::c_char,
        nmatch: libc::size_t,
        pmatch: *mut PosixRegMatch,
        eflags: libc::c_int,
    ) -> libc::c_int;
    fn regfree(preg: *mut PosixRegexBuf);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MultiLitScanMode {
    Lut { all_ascii: bool },
    One(u8),
    Two(u8, u8),
    Three(u8, u8, u8),
    IcaseTwo(u8, u8),
    IcaseThree(u8, u8, u8),
}

struct MultiLitRegex {
    /// Branches sorted by length descending (POSIX ERE leftmost-longest: first match at `pos` wins).
    /// When `is_icase` is true, every branch is pre-lowercased (pure ASCII).
    branches: Vec<Vec<u8>>,
    is_icase: bool,
    min_len: usize,
    first_lut: Box<[u8; 256]>,
    scan_mode: MultiLitScanMode,
}

struct CompiledRegex {
    kind: CompiledRegexKind,
}

enum CompiledRegexKind {
    #[cfg(unix)]
    Posix(Box<PosixRegexBuf>),
    Literal(Vec<u8>),
    LiteralIcase(Vec<u8>),
    ClassPlus(Box<[u8; 256]>),
    MultiLit(Box<MultiLitRegex>),
}

impl Drop for CompiledRegex {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        #[cfg(unix)]
        if let CompiledRegexKind::Posix(ref mut inner) = self.kind {
            unsafe { regfree(&mut **inner) };
        }
    }
}

fn try_parse_fast_class_plus(pat: &[u8], icase: bool) -> Option<[u8; 256]> {
    // Matches pure `[...]+` (no POSIX `[:...:]`, no trailing metachars, non-empty body).
    if pat.len() < 4 || pat[0] != b'[' || pat[pat.len() - 2] != b']' || pat[pat.len() - 1] != b'+' {
        return None;
    }
    let body = &pat[1..pat.len() - 2];
    if body.is_empty() || body.contains(&b'[') || body.contains(&b']') || body.contains(&b'\\') {
        return None;
    }
    let (neg, mut i) = if body[0] == b'^' { (true, 1) } else { (false, 0) };
    if i >= body.len() {
        return None;
    }
    let mut tbl = [0u8; 256];
    let mark = |t: &mut [u8; 256], c: u8| {
        t[c as usize] = 1;
        if icase {
            if c.is_ascii_lowercase() {
                t[(c - 32) as usize] = 1;
            } else if c.is_ascii_uppercase() {
                t[(c + 32) as usize] = 1;
            }
        }
    };
    while i < body.len() {
        if i + 2 < body.len() && body[i + 1] == b'-' {
            let lo = body[i];
            let hi = body[i + 2];
            if lo > hi {
                return None;
            }
            for c in lo..=hi {
                mark(&mut tbl, c);
            }
            i += 3;
        } else {
            mark(&mut tbl, body[i]);
            i += 1;
        }
    }
    if neg {
        for b in &mut tbl {
            *b = if *b == 0 { 1 } else { 0 };
        }
    }
    Some(tbl)
}

fn is_pure_regex_literal(pat: &[u8]) -> bool {
    !pat.is_empty()
        && pat.iter().all(|&b| {
            !matches!(
                b,
                b'^' | b'$' | b'.' | b'*' | b'+' | b'?' | b'[' | b']' | b'(' | b')' | b'{' | b'}' | b'|' | b'\\'
            )
        })
}

fn try_parse_multi_lit(pat: &[u8], is_icase: bool) -> Option<MultiLitRegex> {
    let inner = if pat.len() >= 2 && pat[0] == b'(' && pat[pat.len() - 1] == b')' {
        &pat[1..pat.len() - 1]
    } else {
        pat
    };
    if inner.is_empty() || !inner.contains(&b'|') {
        return None;
    }
    let mut branches: Vec<Vec<u8>> = Vec::new();
    for seg in inner.split(|&b| b == b'|') {
        if seg.is_empty() || !is_pure_regex_literal(seg) {
            return None;
        }
        if is_icase && !seg.iter().all(|&b| b < 128) {
            return None;
        }
        if branches.len() >= 16 {
            return None;
        }
        if is_icase {
            branches.push(seg.iter().map(u8::to_ascii_lowercase).collect());
        } else {
            branches.push(seg.to_vec());
        }
    }
    if branches.len() < 2 {
        return None;
    }
    // Sort by length descending so the first branch matching at `pos` is the POSIX longest match.
    branches.sort_by_key(|a| std::cmp::Reverse(a.len()));
    let min_len = branches.last().map_or(1, Vec::len);
    let mut first_lut = Box::new([0u8; 256]);
    for br in &branches {
        let c = br[0];
        first_lut[c as usize] = 1;
        if is_icase && c.is_ascii_lowercase() {
            first_lut[(c - 32) as usize] = 1;
        }
    }
    let mut fb = [0u8; 4];
    let mut fb_count = 0usize;
    let mut all_ascii = true;
    let mut all_alpha = true;
    let mut lo_letters = [0u8; 4];
    let mut lo_count = 0usize;
    for (c, &mark) in first_lut.iter().enumerate() {
        if mark != 0 {
            if fb_count < 4 {
                fb[fb_count] = c as u8;
            }
            fb_count += 1;
            if c >= 128 {
                all_ascii = false;
            }
            let cu = c as u8;
            if !cu.is_ascii_alphabetic() {
                all_alpha = false;
            } else if cu.is_ascii_lowercase() {
                if lo_count < 4 {
                    lo_letters[lo_count] = cu;
                }
                lo_count += 1;
            }
        }
    }
    let scan_mode = match fb_count {
        1 => MultiLitScanMode::One(fb[0]),
        2 => MultiLitScanMode::Two(fb[0], fb[1]),
        3 => MultiLitScanMode::Three(fb[0], fb[1], fb[2]),
        _ if is_icase && all_alpha && lo_count == 2 => {
            MultiLitScanMode::IcaseTwo(lo_letters[0], lo_letters[1])
        }
        _ if is_icase && all_alpha && lo_count == 3 => {
            MultiLitScanMode::IcaseThree(lo_letters[0], lo_letters[1], lo_letters[2])
        }
        _ => MultiLitScanMode::Lut { all_ascii },
    };
    Some(MultiLitRegex {
        branches,
        is_icase,
        min_len,
        first_lut,
        scan_mode,
    })
}

#[inline]
fn eq_ascii_icase_lower(hay: &[u8], pat_lower: &[u8]) -> bool {
    for (&h, &p) in hay.iter().zip(pat_lower.iter()) {
        if h.to_ascii_lowercase() != p {
            return false;
        }
    }
    true
}

#[allow(unsafe_code)]
fn find_lit_icase(hay: &[u8], lit_lower: &[u8]) -> Option<(i64, i64)> {
    let nlen = lit_lower.len();
    if hay.len() < nlen {
        return None;
    }
    let scan_len = hay.len() - nlen + 1;
    let b0 = lit_lower[0];
    if !b0.is_ascii_lowercase() {
        let mut pos = 0usize;
        while pos < scan_len {
            let p = unsafe {
                libc::memchr(
                    hay.as_ptr().add(pos) as *const libc::c_void,
                    libc::c_int::from(b0),
                    scan_len - pos,
                )
            };
            if p.is_null() {
                return None;
            }
            let idx = p as usize - hay.as_ptr() as usize;
            if nlen == 1 || eq_ascii_icase_lower(&hay[idx + 1..idx + nlen], &lit_lower[1..]) {
                return Some((idx as i64, (idx + nlen) as i64));
            }
            pos = idx + 1;
        }
        return None;
    }
    let mut i = 0usize;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        use std::arch::aarch64::*;
        let vlo = vdupq_n_u8(b0);
        let v20 = vdupq_n_u8(0x20);
        let check_mask = |m: uint8x16_t, base: usize| -> Option<(i64, i64)> {
            let nibs = vshrn_n_u16(vreinterpretq_u16_u8(m), 4);
            let mut bits = vget_lane_u64(vreinterpret_u64_u8(nibs), 0);
            while bits != 0 {
                let off = (bits.trailing_zeros() as usize) >> 2;
                let pos = base + off;
                if nlen == 1 || eq_ascii_icase_lower(&hay[pos + 1..pos + nlen], &lit_lower[1..]) {
                    return Some((pos as i64, (pos + nlen) as i64));
                }
                bits &= !(0xFu64 << (off << 2));
            }
            None
        };
        while i + 32 <= scan_len {
            let v0 = vld1q_u8(hay.as_ptr().add(i));
            let v1 = vld1q_u8(hay.as_ptr().add(i + 16));
            let m0 = vceqq_u8(vorrq_u8(v0, v20), vlo);
            let m1 = vceqq_u8(vorrq_u8(v1, v20), vlo);
            if vmaxvq_u8(vorrq_u8(m0, m1)) != 0 {
                if let Some(span) = check_mask(m0, i) {
                    return Some(span);
                }
                if let Some(span) = check_mask(m1, i + 16) {
                    return Some(span);
                }
            }
            i += 32;
        }
        while i + 16 <= scan_len {
            let v0 = vld1q_u8(hay.as_ptr().add(i));
            let m0 = vceqq_u8(vorrq_u8(v0, v20), vlo);
            if vmaxvq_u8(m0) != 0
                && let Some(span) = check_mask(m0, i)
            {
                return Some(span);
            }
            i += 16;
        }
    }
    while i < scan_len {
        if (hay[i] | 0x20) == b0
            && (nlen == 1 || eq_ascii_icase_lower(&hay[i + 1..i + nlen], &lit_lower[1..]))
        {
            return Some((i as i64, (i + nlen) as i64));
        }
        i += 1;
    }
    None
}

#[inline]
fn ml_match_at(hay: &[u8], ml: &MultiLitRegex, pos: usize) -> Option<usize> {
    let rem = hay.len() - pos;
    let c0 = hay[pos];
    if !ml.is_icase {
        for br in &ml.branches {
            let bl = br.len();
            if bl <= rem && br[0] == c0 && (bl == 1 || hay[pos + 1..pos + bl] == br[1..]) {
                return Some(bl);
            }
        }
    } else {
        let lc0 = c0.to_ascii_lowercase();
        for br in &ml.branches {
            let bl = br.len();
            if bl <= rem
                && br[0] == lc0
                && (bl == 1 || eq_ascii_icase_lower(&hay[pos + 1..pos + bl], &br[1..]))
            {
                return Some(bl);
            }
        }
    }
    None
}

#[allow(unsafe_code)]
fn find_multi_lit(hay: &[u8], ml: &MultiLitRegex) -> Option<(i64, i64)> {
    if hay.len() < ml.min_len {
        return None;
    }
    let scan_len = hay.len() - ml.min_len + 1;
    if let MultiLitScanMode::One(b0) = ml.scan_mode {
        let mut pos = 0usize;
        while pos < scan_len {
            let p = unsafe {
                libc::memchr(
                    hay.as_ptr().add(pos) as *const libc::c_void,
                    libc::c_int::from(b0),
                    scan_len - pos,
                )
            };
            if p.is_null() {
                return None;
            }
            let idx = p as usize - hay.as_ptr() as usize;
            if let Some(bl) = ml_match_at(hay, ml, idx) {
                return Some((idx as i64, (idx + bl) as i64));
            }
            pos = idx + 1;
        }
        return None;
    }
    let mut i = 0usize;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        use std::arch::aarch64::*;
        let check_mask = |m: uint8x16_t, base: usize| -> Option<(i64, i64)> {
            let nibs = vshrn_n_u16(vreinterpretq_u16_u8(m), 4);
            let mut bits = vget_lane_u64(vreinterpret_u64_u8(nibs), 0);
            while bits != 0 {
                let off = (bits.trailing_zeros() as usize) >> 2;
                let pos = base + off;
                if let Some(bl) = ml_match_at(hay, ml, pos) {
                    return Some((pos as i64, (pos + bl) as i64));
                }
                bits &= !(0xFu64 << (off << 2));
            }
            None
        };
        match ml.scan_mode {
            MultiLitScanMode::One(_) => {}
            MultiLitScanMode::Two(a, b) => {
                let va = vdupq_n_u8(a);
                let vb = vdupq_n_u8(b);
                while i + 32 <= scan_len {
                    let v0 = vld1q_u8(hay.as_ptr().add(i));
                    let v1 = vld1q_u8(hay.as_ptr().add(i + 16));
                    let m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
                    let m1 = vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb));
                    if vmaxvq_u8(vorrq_u8(m0, m1)) != 0 {
                        if let Some(span) = check_mask(m0, i) {
                            return Some(span);
                        }
                        if let Some(span) = check_mask(m1, i + 16) {
                            return Some(span);
                        }
                    }
                    i += 32;
                }
                while i + 16 <= scan_len {
                    let v0 = vld1q_u8(hay.as_ptr().add(i));
                    let m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
                    if vmaxvq_u8(m0) != 0
                        && let Some(span) = check_mask(m0, i)
                    {
                        return Some(span);
                    }
                    i += 16;
                }
            }
            MultiLitScanMode::Three(a, b, c) => {
                let va = vdupq_n_u8(a);
                let vb = vdupq_n_u8(b);
                let vc = vdupq_n_u8(c);
                while i + 32 <= scan_len {
                    let v0 = vld1q_u8(hay.as_ptr().add(i));
                    let v1 = vld1q_u8(hay.as_ptr().add(i + 16));
                    let m0 = vorrq_u8(
                        vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)),
                        vceqq_u8(v0, vc),
                    );
                    let m1 = vorrq_u8(
                        vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb)),
                        vceqq_u8(v1, vc),
                    );
                    if vmaxvq_u8(vorrq_u8(m0, m1)) != 0 {
                        if let Some(span) = check_mask(m0, i) {
                            return Some(span);
                        }
                        if let Some(span) = check_mask(m1, i + 16) {
                            return Some(span);
                        }
                    }
                    i += 32;
                }
                while i + 16 <= scan_len {
                    let v0 = vld1q_u8(hay.as_ptr().add(i));
                    let m0 = vorrq_u8(
                        vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)),
                        vceqq_u8(v0, vc),
                    );
                    if vmaxvq_u8(m0) != 0
                        && let Some(span) = check_mask(m0, i)
                    {
                        return Some(span);
                    }
                    i += 16;
                }
            }
            MultiLitScanMode::IcaseTwo(a, b) => {
                let va = vdupq_n_u8(a);
                let vb = vdupq_n_u8(b);
                let v20 = vdupq_n_u8(0x20);
                while i + 32 <= scan_len {
                    let v0 = vorrq_u8(vld1q_u8(hay.as_ptr().add(i)), v20);
                    let v1 = vorrq_u8(vld1q_u8(hay.as_ptr().add(i + 16)), v20);
                    let m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
                    let m1 = vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb));
                    if vmaxvq_u8(vorrq_u8(m0, m1)) != 0 {
                        if let Some(span) = check_mask(m0, i) {
                            return Some(span);
                        }
                        if let Some(span) = check_mask(m1, i + 16) {
                            return Some(span);
                        }
                    }
                    i += 32;
                }
                while i + 16 <= scan_len {
                    let v0 = vorrq_u8(vld1q_u8(hay.as_ptr().add(i)), v20);
                    let m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
                    if vmaxvq_u8(m0) != 0
                        && let Some(span) = check_mask(m0, i)
                    {
                        return Some(span);
                    }
                    i += 16;
                }
            }
            MultiLitScanMode::IcaseThree(a, b, c) => {
                let va = vdupq_n_u8(a);
                let vb = vdupq_n_u8(b);
                let vc = vdupq_n_u8(c);
                let v20 = vdupq_n_u8(0x20);
                while i + 32 <= scan_len {
                    let v0 = vorrq_u8(vld1q_u8(hay.as_ptr().add(i)), v20);
                    let v1 = vorrq_u8(vld1q_u8(hay.as_ptr().add(i + 16)), v20);
                    let m0 = vorrq_u8(
                        vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)),
                        vceqq_u8(v0, vc),
                    );
                    let m1 = vorrq_u8(
                        vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb)),
                        vceqq_u8(v1, vc),
                    );
                    if vmaxvq_u8(vorrq_u8(m0, m1)) != 0 {
                        if let Some(span) = check_mask(m0, i) {
                            return Some(span);
                        }
                        if let Some(span) = check_mask(m1, i + 16) {
                            return Some(span);
                        }
                    }
                    i += 32;
                }
                while i + 16 <= scan_len {
                    let v0 = vorrq_u8(vld1q_u8(hay.as_ptr().add(i)), v20);
                    let m0 = vorrq_u8(
                        vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)),
                        vceqq_u8(v0, vc),
                    );
                    if vmaxvq_u8(m0) != 0
                        && let Some(span) = check_mask(m0, i)
                    {
                        return Some(span);
                    }
                    i += 16;
                }
            }
            MultiLitScanMode::Lut { all_ascii } if scan_len >= 64 => {
                let tbl = ml.first_lut.as_ptr();
                let load_tbl4 = |base: *const u8| {
                    uint8x16x4_t(
                        vld1q_u8(base),
                        vld1q_u8(base.add(16)),
                        vld1q_u8(base.add(32)),
                        vld1q_u8(base.add(48)),
                    )
                };
                let t0 = load_tbl4(tbl);
                let t1 = load_tbl4(tbl.add(64));
                let c64 = vdupq_n_u8(64);
                if all_ascii {
                    while i + 16 <= scan_len {
                        let v = vld1q_u8(hay.as_ptr().add(i));
                        let m = vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64)));
                        if vmaxvq_u8(m) != 0
                            && let Some(span) = check_mask(vtstq_u8(m, m), i)
                        {
                            return Some(span);
                        }
                        i += 16;
                    }
                } else {
                    let t2 = load_tbl4(tbl.add(128));
                    let t3 = load_tbl4(tbl.add(192));
                    let c128 = vdupq_n_u8(128);
                    let c192 = vdupq_n_u8(192);
                    while i + 16 <= scan_len {
                        let v = vld1q_u8(hay.as_ptr().add(i));
                        let m = vorrq_u8(
                            vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                            vorrq_u8(
                                vqtbl4q_u8(t2, vsubq_u8(v, c128)),
                                vqtbl4q_u8(t3, vsubq_u8(v, c192)),
                            ),
                        );
                        if vmaxvq_u8(m) != 0
                            && let Some(span) = check_mask(vtstq_u8(m, m), i)
                        {
                            return Some(span);
                        }
                        i += 16;
                    }
                }
            }
            MultiLitScanMode::Lut { .. } => {}
        }
    }
    let lut = &ml.first_lut;
    while i + 4 <= scan_len {
        if (lut[hay[i] as usize]
            | lut[hay[i + 1] as usize]
            | lut[hay[i + 2] as usize]
            | lut[hay[i + 3] as usize])
            != 0
        {
            for k in 0..4 {
                if lut[hay[i + k] as usize] != 0
                    && let Some(bl) = ml_match_at(hay, ml, i + k)
                {
                    return Some(((i + k) as i64, (i + k + bl) as i64));
                }
            }
        }
        i += 4;
    }
    while i < scan_len {
        if lut[hay[i] as usize] != 0
            && let Some(bl) = ml_match_at(hay, ml, i)
        {
            return Some((i as i64, (i + bl) as i64));
        }
        i += 1;
    }
    None
}

enum UltraMapVal {
    Bytes(Vec<u8>),
    Int(i64),
}

struct UltraMapEntry {
    key: Vec<u8>,
    val: UltraMapVal,
}

/// Dense-entry O(1) map: O(1) insert/lookup/swap-remove + cache-linear O(1) indexed iteration!
#[derive(Default)]
struct UltraMap {
    entries: Vec<UltraMapEntry>,
    index: HashMap<Vec<u8>, usize>,
}

impl UltraMap {
    fn insert(&mut self, key: Vec<u8>, val: UltraMapVal) {
        if let Some(&pos) = self.index.get(&key) {
            self.entries[pos].val = val;
        } else {
            let pos = self.entries.len();
            self.index.insert(key.clone(), pos);
            self.entries.push(UltraMapEntry { key, val });
        }
    }
    fn get(&self, key: &[u8]) -> Option<&UltraMapVal> {
        self.index.get(key).map(|&pos| &self.entries[pos].val)
    }
    fn contains_key(&self, key: &[u8]) -> bool {
        self.index.contains_key(key)
    }
    fn remove(&mut self, key: &[u8]) -> bool {
        let Some(pos) = self.index.remove(key) else {
            return false;
        };
        let last = self.entries.len() - 1;
        self.entries.swap_remove(pos);
        if pos < last {
            let moved_key = self.entries[pos].key.clone();
            self.index.insert(moved_key, pos);
        }
        true
    }
    fn len(&self) -> usize {
        self.entries.len()
    }
    fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
    }
}

struct BytesBuf {
    data: Vec<u8>,
    is_mmap: bool,
}

thread_local! {
    static BYTES_ARENA: RefCell<Vec<Option<BytesBuf>>> = const { RefCell::new(Vec::new()) };
    static MAPS_ARENA: RefCell<Vec<Option<UltraMap>>> = const { RefCell::new(Vec::new()) };
    static VECS_ARENA: RefCell<Vec<Option<Vec<i64>>>> = const { RefCell::new(Vec::new()) };
    static REGEX_ARENA: RefCell<Vec<Option<CompiledRegex>>> = const { RefCell::new(Vec::new()) };
}

fn alloc_bytes_handle(data: Vec<u8>, is_mmap: bool) -> i64 {
    BYTES_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        let idx = v.len();
        v.push(Some(BytesBuf { data, is_mmap }));
        (BYTES_HANDLE_TAG | (idx as u64)) as i64
    })
}

#[inline]
fn decode_handle(h: i64, expected_tag: u64) -> Option<usize> {
    let u = h as u64;
    if (u & HANDLE_MASK) != expected_tag {
        return None;
    }
    Some((u & INDEX_MASK) as usize)
}

/// Snapshot current `(bytes_len, maps_len, vecs_len, regex_len)` watermarks for frame-scoped reclamation.
pub fn ultra_collections_mark() -> (usize, usize, usize, usize) {
    let b = BYTES_ARENA.with(|a| a.borrow().len());
    let m = MAPS_ARENA.with(|a| a.borrow().len());
    let v = VECS_ARENA.with(|a| a.borrow().len());
    let r = REGEX_ARENA.with(|a| a.borrow().len());
    (b, m, v, r)
}

/// Reclaims temporary `bytes`/`map`/`vec`/`regex` handles created since `mark` unless returned by the routine.
pub fn ultra_collections_reclaim(mark: (usize, usize, usize, usize), returned_val: i64) {
    let (bm, mm, vm, rm) = mark;
    let keep_b = decode_handle(returned_val, BYTES_HANDLE_TAG);
    BYTES_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if v.len() > bm {
            if let Some(kb) = keep_b
                && kb >= bm
                && kb < v.len()
            {
                for (i, slot) in v.iter_mut().enumerate().skip(bm) {
                    if i != kb {
                        *slot = None;
                    }
                }
                return;
            }
            v.truncate(bm);
        }
    });
    let keep_m = decode_handle(returned_val, MAPS_HANDLE_TAG);
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if v.len() > mm {
            if let Some(km) = keep_m
                && km >= mm
                && km < v.len()
            {
                for (i, slot) in v.iter_mut().enumerate().skip(mm) {
                    if i != km {
                        *slot = None;
                    }
                }
                return;
            }
            v.truncate(mm);
        }
    });
    let keep_v = decode_handle(returned_val, VECS_HANDLE_TAG);
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if v.len() > vm {
            if let Some(kv) = keep_v
                && kv >= vm
                && kv < v.len()
            {
                for (i, slot) in v.iter_mut().enumerate().skip(vm) {
                    if i != kv {
                        *slot = None;
                    }
                }
                return;
            }
            v.truncate(vm);
        }
    });
    let keep_r = decode_handle(returned_val, REGEX_HANDLE_TAG);
    REGEX_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if v.len() > rm {
            if let Some(kr) = keep_r
                && kr >= rm
                && kr < v.len()
            {
                for (i, slot) in v.iter_mut().enumerate().skip(rm) {
                    if i != kr {
                        *slot = None;
                    }
                }
                return;
            }
            v.truncate(rm);
        }
    });
}

pub extern "C" fn ultra_bytes_new(cap: i64) -> i64 {
    let c = cap.clamp(0, 64 * 1024 * 1024) as usize;
    alloc_bytes_handle(Vec::with_capacity(c.max(16)), false)
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_bytes_push(h: i64, ptr: i64, len: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    if ptr == 0 || len <= 0 {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
    BYTES_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.is_mmap = false;
            buf.data.extend_from_slice(slice);
        }
    });
    0
}

pub extern "C" fn ultra_bytes_push_u8(h: i64, byte: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    BYTES_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.is_mmap = false;
            buf.data.push((byte & 0xFF) as u8);
        }
    });
    0
}

pub extern "C" fn ultra_bytes_push_i64(h: i64, val: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    let mut tmp = [0u8; 32];
    let n = ultra_fmt_i64(val, tmp.as_mut_ptr() as usize as i64, 32) as usize;
    BYTES_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.is_mmap = false;
            buf.data.extend_from_slice(&tmp[..n]);
        }
    });
    0
}

pub extern "C" fn ultra_bytes_ptr(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    BYTES_ARENA.with(|a| {
        let v = a.borrow();
        match v.get(idx) {
            Some(Some(buf)) => buf.data.as_ptr() as usize as i64,
            _ => 0,
        }
    })
}

pub extern "C" fn ultra_bytes_len(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    BYTES_ARENA.with(|a| {
        let v = a.borrow();
        match v.get(idx) {
            Some(Some(buf)) => buf.data.len() as i64,
            _ => 0,
        }
    })
}

pub extern "C" fn ultra_bytes_get(h: i64, i: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    if i < 0 {
        return 0;
    }
    BYTES_ARENA.with(|a| {
        let v = a.borrow();
        v.get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|buf| buf.data.get(i as usize).copied())
            .map_or(0, i64::from)
    })
}

pub extern "C" fn ultra_bytes_set(h: i64, i: i64, byte: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    if i < 0 {
        return 0;
    }
    BYTES_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx)
            && !buf.is_mmap
            && let Some(slot) = buf.data.get_mut(i as usize)
        {
            *slot = (byte & 0xFF) as u8;
        }
    });
    0
}

pub extern "C" fn ultra_bytes_clear(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, BYTES_HANDLE_TAG) else {
        return 0;
    };
    BYTES_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.data.clear();
        }
    });
    0
}

pub extern "C" fn ultra_map_new() -> i64 {
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        let idx = v.len();
        v.push(Some(UltraMap::default()));
        (MAPS_HANDLE_TAG | (idx as u64)) as i64
    })
}

#[allow(unsafe_code)]
fn slice_from_raw<'a>(ptr: i64, len: i64) -> &'a [u8] {
    if ptr == 0 || len <= 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) }
    }
}

pub extern "C" fn ultra_map_set(h: i64, kptr: i64, klen: i64, vptr: i64, vlen: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    let key = slice_from_raw(kptr, klen).to_vec();
    let val = slice_from_raw(vptr, vlen).to_vec();
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(m)) = v.get_mut(idx) {
            m.insert(key, UltraMapVal::Bytes(val));
        }
    });
    0
}

pub extern "C" fn ultra_map_set_i64(h: i64, kptr: i64, klen: i64, val: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    let key = slice_from_raw(kptr, klen).to_vec();
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(m)) = v.get_mut(idx) {
            m.insert(key, UltraMapVal::Int(val));
        }
    });
    0
}

pub extern "C" fn ultra_map_get_ptr(h: i64, kptr: i64, klen: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    let key = slice_from_raw(kptr, klen);
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        match v.get(idx).and_then(|o| o.as_ref()).and_then(|m| m.get(key)) {
            Some(UltraMapVal::Bytes(b)) => b.as_ptr() as usize as i64,
            _ => 0,
        }
    })
}

pub extern "C" fn ultra_map_get_len(h: i64, kptr: i64, klen: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return -1;
    };
    let key = slice_from_raw(kptr, klen);
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        match v.get(idx).and_then(|o| o.as_ref()).and_then(|m| m.get(key)) {
            Some(UltraMapVal::Bytes(b)) => b.len() as i64,
            _ => -1,
        }
    })
}

pub extern "C" fn ultra_map_get_i64(h: i64, kptr: i64, klen: i64, default: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return default;
    };
    let key = slice_from_raw(kptr, klen);
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        match v.get(idx).and_then(|o| o.as_ref()).and_then(|m| m.get(key)) {
            Some(UltraMapVal::Int(n)) => *n,
            _ => default,
        }
    })
}

pub extern "C" fn ultra_map_has(h: i64, kptr: i64, klen: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    let key = slice_from_raw(kptr, klen);
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        i64::from(
            v.get(idx)
                .and_then(|o| o.as_ref())
                .is_some_and(|m| m.contains_key(key)),
        )
    })
}

pub extern "C" fn ultra_map_del(h: i64, kptr: i64, klen: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    let key = slice_from_raw(kptr, klen);
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        i64::from(
            v.get_mut(idx)
                .and_then(|o| o.as_mut())
                .is_some_and(|m| m.remove(key)),
        )
    })
}

pub extern "C" fn ultra_map_len(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        v.get(idx)
            .and_then(|o| o.as_ref())
            .map_or(0, |m| m.len() as i64)
    })
}

pub extern "C" fn ultra_map_clear(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(m)) = v.get_mut(idx) {
            m.clear();
        }
    });
    0
}

pub extern "C" fn ultra_map_sort(h: i64, mode: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(m)) = v.get_mut(idx) {
            let val_i64 = |val: &UltraMapVal| match val {
                UltraMapVal::Int(x) => *x,
                UltraMapVal::Bytes(_) => 0,
            };
            match mode {
                1 => m.entries.sort_unstable_by(|x, y| y.key.cmp(&x.key)),
                2 => m
                    .entries
                    .sort_unstable_by(|x, y| val_i64(&x.val).cmp(&val_i64(&y.val)).then_with(|| x.key.cmp(&y.key))),
                3 => m
                    .entries
                    .sort_unstable_by(|x, y| val_i64(&y.val).cmp(&val_i64(&x.val)).then_with(|| x.key.cmp(&y.key))),
                _ => m.entries.sort_unstable_by(|x, y| x.key.cmp(&y.key)),
            }
            m.index.clear();
            for (i, e) in m.entries.iter().enumerate() {
                m.index.insert(e.key.clone(), i);
            }
        }
    });
    0
}

pub extern "C" fn ultra_map_key_ptr(h: i64, entry_idx: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    if entry_idx < 0 {
        return 0;
    }
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        v.get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|m| m.entries.get(entry_idx as usize))
            .map_or(0, |e| e.key.as_ptr() as usize as i64)
    })
}

pub extern "C" fn ultra_map_key_len(h: i64, entry_idx: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return -1;
    };
    if entry_idx < 0 {
        return -1;
    }
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        v.get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|m| m.entries.get(entry_idx as usize))
            .map_or(-1, |e| e.key.len() as i64)
    })
}

pub extern "C" fn ultra_map_val_ptr(h: i64, entry_idx: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    if entry_idx < 0 {
        return 0;
    }
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        match v
            .get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|m| m.entries.get(entry_idx as usize))
        {
            Some(UltraMapEntry {
                val: UltraMapVal::Bytes(b),
                ..
            }) => b.as_ptr() as usize as i64,
            _ => 0,
        }
    })
}

pub extern "C" fn ultra_map_val_len(h: i64, entry_idx: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return -1;
    };
    if entry_idx < 0 {
        return -1;
    }
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        match v
            .get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|m| m.entries.get(entry_idx as usize))
        {
            Some(UltraMapEntry {
                val: UltraMapVal::Bytes(b),
                ..
            }) => b.len() as i64,
            _ => -1,
        }
    })
}

pub extern "C" fn ultra_map_val_i64(h: i64, entry_idx: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    if entry_idx < 0 {
        return 0;
    }
    MAPS_ARENA.with(|a| {
        let v = a.borrow();
        match v
            .get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|m| m.entries.get(entry_idx as usize))
        {
            Some(UltraMapEntry {
                val: UltraMapVal::Int(n),
                ..
            }) => *n,
            _ => 0,
        }
    })
}

// ---------------------------------------------------------------------------
// Portable zero-`extern` system I/O, file, and monotonic clock primitives
// ---------------------------------------------------------------------------

#[allow(unsafe_code)]
pub extern "C" fn ultra_io_write(fd: i64, ptr: i64, len: i64) -> i64 {
    if ptr == 0 || len <= 0 {
        return 0;
    }
    let total = len as usize;
    let mut off = 0usize;
    while off < total {
        #[cfg(unix)]
        let n = unsafe {
            libc::write(
                fd as libc::c_int,
                (ptr as usize + off) as *const libc::c_void,
                total - off,
            )
        };
        #[cfg(not(unix))]
        let n = unsafe {
            let chunk = (total - off).min(libc::c_uint::MAX as usize) as libc::c_uint;
            libc::write(
                fd as libc::c_int,
                (ptr as usize + off) as *const libc::c_void,
                chunk,
            )
        };
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return if off > 0 { off as i64 } else { -1 };
        }
        if n == 0 {
            break;
        }
        off += n as usize;
    }
    off as i64
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_io_read(fd: i64, ptr: i64, cap: i64) -> i64 {
    if ptr == 0 || cap <= 0 {
        return 0;
    }
    if fd < 0 || fd > i32::MAX as i64 {
        return -1;
    }
    loop {
        #[cfg(unix)]
        let n = unsafe { libc::read(fd as libc::c_int, ptr as *mut libc::c_void, cap as usize) };
        #[cfg(not(unix))]
        let n = unsafe {
            let chunk = (cap as usize).min(libc::c_uint::MAX as usize) as libc::c_uint;
            libc::read(fd as libc::c_int, ptr as *mut libc::c_void, chunk)
        };
        if n < 0 {
            #[cfg(unix)]
            {
                let raw = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                if raw == libc::EINTR {
                    continue;
                }
                if raw == libc::EAGAIN || raw == libc::EWOULDBLOCK {
                    return -2;
                }
            }
            #[cfg(not(unix))]
            {
                let kind = std::io::Error::last_os_error().kind();
                if kind == std::io::ErrorKind::Interrupted {
                    continue;
                }
                if kind == std::io::ErrorKind::WouldBlock {
                    return -2;
                }
            }
            return -1;
        }
        return n as i64;
    }
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_io_read_all(fd: i64) -> i64 {
    let mut data: Vec<u8> = Vec::with_capacity(65536);
    let mut chunk = [0u8; 65536];
    loop {
        #[cfg(unix)]
        let n = unsafe {
            libc::read(
                fd as libc::c_int,
                chunk.as_mut_ptr() as *mut libc::c_void,
                chunk.len(),
            )
        };
        #[cfg(not(unix))]
        let n = unsafe {
            libc::read(
                fd as libc::c_int,
                chunk.as_mut_ptr() as *mut libc::c_void,
                chunk.len() as libc::c_uint,
            )
        };
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return 0;
        }
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n as usize]);
    }
    alloc_bytes_handle(data, false)
}

#[cfg(unix)]
#[allow(unsafe_code)]
pub extern "C" fn ultra_fd_open(path_ptr: i64, path_len: i64, flags: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 || path_len > 65536 {
        return -1;
    }
    let slice = unsafe { std::slice::from_raw_parts(path_ptr as *const u8, path_len as usize) };
    if slice.contains(&0) {
        return -1;
    }
    let mut stack_buf = [0u8; 4096];
    let fd = if slice.len() < stack_buf.len() {
        stack_buf[..slice.len()].copy_from_slice(slice);
        stack_buf[slice.len()] = 0;
        unsafe { libc::open(stack_buf.as_ptr() as *const libc::c_char, flags as libc::c_int, 0o644) }
    } else {
        let mut heap_buf = Vec::with_capacity(slice.len() + 1);
        heap_buf.extend_from_slice(slice);
        heap_buf.push(0);
        unsafe { libc::open(heap_buf.as_ptr() as *const libc::c_char, flags as libc::c_int, 0o644) }
    };
    if fd < 0 { -1 } else { fd as i64 }
}

#[cfg(not(unix))]
#[allow(unsafe_code)]
pub extern "C" fn ultra_fd_open(path_ptr: i64, path_len: i64, flags: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 || path_len > 65536 {
        return -1;
    }
    let slice = unsafe { std::slice::from_raw_parts(path_ptr as *const u8, path_len as usize) };
    if slice.contains(&0) {
        return -1;
    }
    let mut cpath = Vec::with_capacity(slice.len() + 1);
    cpath.extend_from_slice(slice);
    cpath.push(0);
    let oflags = if flags == 0 {
        libc::O_RDONLY | 0x8000 // _O_BINARY
    } else {
        (flags as libc::c_int) | 0x8000
    };
    let fd = unsafe { libc::open(cpath.as_ptr() as *const libc::c_char, oflags, 0o644) };
    if fd < 0 { -1 } else { fd as i64 }
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_io_close(fd: i64) -> i64 {
    if fd < 0 || fd > i32::MAX as i64 {
        return -1;
    }
    let rc = unsafe { libc::close(fd as libc::c_int) };
    if rc == 0 { 0 } else { -1 }
}

#[cfg(unix)]
#[allow(unsafe_code)]
pub extern "C" fn ultra_io_set_nonblock(fd: i64, flag: i64) -> i64 {
    if fd < 0 || fd > i32::MAX as i64 {
        return -1;
    }
    let flags = unsafe { libc::fcntl(fd as libc::c_int, libc::F_GETFL, 0) };
    if flags < 0 {
        return -1;
    }
    let new_flags = if flag != 0 {
        flags | libc::O_NONBLOCK
    } else {
        flags & !libc::O_NONBLOCK
    };
    let rc = unsafe { libc::fcntl(fd as libc::c_int, libc::F_SETFL, new_flags) };
    if rc == 0 { 0 } else { -1 }
}

#[cfg(not(unix))]
pub extern "C" fn ultra_io_set_nonblock(_fd: i64, _flag: i64) -> i64 {
    -1
}

/// Built-in direct-syscall reactor / TCP externs exposed to Host JIT & IO VM
/// with parity to Cranelift AOT (`aot.rs`) and zero-`cc` `ultrac` (ZERO `STATIC_RT_C` additions).
pub extern "C" fn ultra_net_set_nonblock(fd: i64) -> i64 {
    ultra_io_set_nonblock(fd, 1)
}

pub extern "C" fn ultra_net_tcp_read(fd: i64, buf_h: i64, max_len: i64) -> i64 {
    if buf_h == 0 {
        return -1;
    }
    if max_len <= 0 {
        return 0;
    }
    if max_len <= 4096 {
        let mut stack_buf = [0u8; 4096];
        let n = ultra_io_read(fd, stack_buf.as_mut_ptr() as i64, max_len);
        if n > 0 {
            ultra_bytes_push(buf_h, stack_buf.as_ptr() as i64, n);
        }
        return n;
    }
    let mut heap_buf = vec![0u8; max_len as usize];
    let n = ultra_io_read(fd, heap_buf.as_mut_ptr() as i64, max_len);
    if n > 0 {
        ultra_bytes_push(buf_h, heap_buf.as_ptr() as i64, n);
    }
    n
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_net_tcp_write(fd: i64, buf_h: i64) -> i64 {
    if buf_h == 0 || fd < 0 || fd > i32::MAX as i64 {
        return -1;
    }
    let len = ultra_bytes_len(buf_h);
    if len <= 0 {
        return 0;
    }
    let ptr = ultra_bytes_ptr(buf_h);
    if ptr == 0 {
        return -1;
    }
    let mut off: i64 = 0;
    while off < len {
        let rem = (len - off) as usize;
        let cur = (ptr as usize + off as usize) as *const libc::c_void;
        #[cfg(unix)]
        let w = unsafe { libc::write(fd as libc::c_int, cur, rem) } as i64;
        #[cfg(not(unix))]
        let w = unsafe {
            let chunk = rem.min(libc::c_uint::MAX as usize) as libc::c_uint;
            libc::write(fd as libc::c_int, cur, chunk) as i64
        };
        if w < 0 {
            #[cfg(unix)]
            {
                let raw = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                if raw == libc::EINTR {
                    continue;
                }
                if off > 0 {
                    return off;
                }
                if raw == libc::EAGAIN || raw == libc::EWOULDBLOCK {
                    return -2;
                }
                return -1;
            }
            #[cfg(not(unix))]
            {
                let kind = std::io::Error::last_os_error().kind();
                if kind == std::io::ErrorKind::Interrupted {
                    continue;
                }
                if off > 0 {
                    return off;
                }
                if kind == std::io::ErrorKind::WouldBlock {
                    return -2;
                }
                return -1;
            }
        }
        if w == 0 {
            break;
        }
        off += w;
    }
    off
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub extern "C" fn ultra_net_poll_new() -> i64 {
    unsafe { libc::kqueue() as i64 }
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub extern "C" fn ultra_net_poll_new() -> i64 {
    unsafe { libc::epoll_create1(0) as i64 }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub extern "C" fn ultra_net_poll_new() -> i64 {
    -1
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub extern "C" fn ultra_net_poll_add(pfd: i64, fd: i64, mask: i64) -> i64 {
    let mut changes: [libc::kevent; 2] = unsafe { std::mem::zeroed() };
    let mut nch = 0usize;
    if (mask & 1) != 0 {
        changes[nch] = libc::kevent {
            ident: fd as usize,
            filter: libc::EVFILT_READ,
            flags: libc::EV_ADD | libc::EV_ENABLE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        nch += 1;
    }
    if (mask & 2) != 0 {
        changes[nch] = libc::kevent {
            ident: fd as usize,
            filter: libc::EVFILT_WRITE,
            flags: libc::EV_ADD | libc::EV_ENABLE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        nch += 1;
    }
    if nch > 0 {
        loop {
            let rc = unsafe {
                libc::kevent(
                    pfd as libc::c_int,
                    changes.as_ptr(),
                    nch as libc::c_int,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null(),
                )
            };
            if rc >= 0 {
                break;
            }
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return -1;
        }
    }
    if (mask & 1) == 0 {
        let del = libc::kevent {
            ident: fd as usize,
            filter: libc::EVFILT_READ,
            flags: libc::EV_DELETE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let _ = unsafe {
            libc::kevent(
                pfd as libc::c_int,
                &del,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
    }
    if (mask & 2) == 0 {
        let del = libc::kevent {
            ident: fd as usize,
            filter: libc::EVFILT_WRITE,
            flags: libc::EV_DELETE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let _ = unsafe {
            libc::kevent(
                pfd as libc::c_int,
                &del,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
    }
    0
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub extern "C" fn ultra_net_poll_add(pfd: i64, fd: i64, mask: i64) -> i64 {
    if mask == 0 {
        let _ = unsafe {
            libc::epoll_ctl(
                pfd as libc::c_int,
                libc::EPOLL_CTL_DEL,
                fd as libc::c_int,
                std::ptr::null_mut(),
            )
        };
        return 0;
    }
    let mut evs: u32 = 0;
    if (mask & 1) != 0 {
        evs |= libc::EPOLLIN as u32;
    }
    if (mask & 2) != 0 {
        evs |= libc::EPOLLOUT as u32;
    }
    let mut ev = libc::epoll_event {
        events: evs,
        u64: fd as u64,
    };
    let rc = unsafe {
        libc::epoll_ctl(
            pfd as libc::c_int,
            libc::EPOLL_CTL_ADD,
            fd as libc::c_int,
            &mut ev,
        )
    };
    if rc >= 0 {
        return 0;
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
        let mrc = unsafe {
            libc::epoll_ctl(
                pfd as libc::c_int,
                libc::EPOLL_CTL_MOD,
                fd as libc::c_int,
                &mut ev,
            )
        };
        return if mrc >= 0 { 0 } else { -1 };
    }
    -1
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub extern "C" fn ultra_net_poll_add(_pfd: i64, _fd: i64, _mask: i64) -> i64 {
    -1
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub extern "C" fn ultra_net_poll_wait(pfd: i64, out_fds: i64, out_ev: i64, timeout_ms: i64) -> i64 {
    let mut evs: [libc::kevent; 64] = unsafe { std::mem::zeroed() };
    let ts = libc::timespec {
        tv_sec: if timeout_ms >= 0 {
            (timeout_ms / 1000) as libc::time_t
        } else {
            0
        },
        tv_nsec: if timeout_ms >= 0 {
            ((timeout_ms % 1000) * 1_000_000) as libc::c_long
        } else {
            0
        },
    };
    let ts_ptr = if timeout_ms >= 0 {
        &ts as *const libc::timespec
    } else {
        std::ptr::null()
    };
    let n = loop {
        let rc = unsafe {
            libc::kevent(
                pfd as libc::c_int,
                std::ptr::null(),
                0,
                evs.as_mut_ptr(),
                evs.len() as libc::c_int,
                ts_ptr,
            )
        };
        if rc >= 0 {
            break rc as usize;
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return -1;
    };
    for ev in &evs[..n] {
        let mut m: i64 = 0;
        if ev.filter == libc::EVFILT_READ {
            m |= 1;
        }
        if ev.filter == libc::EVFILT_WRITE {
            m |= 2;
        }
        if (ev.flags & (libc::EV_EOF | libc::EV_ERROR)) != 0 {
            m |= 4;
        }
        ultra_vec_push(out_fds, ev.ident as i64);
        ultra_vec_push(out_ev, m);
    }
    n as i64
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub extern "C" fn ultra_net_poll_wait(pfd: i64, out_fds: i64, out_ev: i64, timeout_ms: i64) -> i64 {
    let mut evs: [libc::epoll_event; 64] = unsafe { std::mem::zeroed() };
    let n = loop {
        let rc = unsafe {
            libc::epoll_wait(
                pfd as libc::c_int,
                evs.as_mut_ptr(),
                evs.len() as libc::c_int,
                timeout_ms as libc::c_int,
            )
        };
        if rc >= 0 {
            break rc as usize;
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return -1;
    };
    for ev in &evs[..n] {
        let mut m: i64 = 0;
        if (ev.events & (libc::EPOLLIN as u32)) != 0 {
            m |= 1;
        }
        if (ev.events & (libc::EPOLLOUT as u32)) != 0 {
            m |= 2;
        }
        if (ev.events & ((libc::EPOLLERR | libc::EPOLLHUP) as u32)) != 0 {
            m |= 4;
        }
        ultra_vec_push(out_fds, ev.u64 as i64);
        ultra_vec_push(out_ev, m);
    }
    n as i64
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub extern "C" fn ultra_net_poll_wait(
    _pfd: i64,
    _out_fds: i64,
    _out_ev: i64,
    _timeout_ms: i64,
) -> i64 {
    -1
}

/// Ordered `(name, fn_ptr)` table of built-in direct-syscall reactor/TCP/FD/SHA externs shared
/// between `io_host_jit` and `ultra-rt::io_vm`.
pub fn builtin_net_ext_entries() -> [(&'static str, *mut std::ffi::c_void); 15] {
    [
        ("tcp_read", ultra_net_tcp_read as *mut std::ffi::c_void),
        ("tcp_write", ultra_net_tcp_write as *mut std::ffi::c_void),
        ("tcp_close", ultra_io_close as *mut std::ffi::c_void),
        (
            "net_set_nonblock",
            ultra_net_set_nonblock as *mut std::ffi::c_void,
        ),
        ("net_poll_new", ultra_net_poll_new as *mut std::ffi::c_void),
        ("net_poll_add", ultra_net_poll_add as *mut std::ffi::c_void),
        (
            "net_poll_wait",
            ultra_net_poll_wait as *mut std::ffi::c_void,
        ),
        ("net_poll_close", ultra_io_close as *mut std::ffi::c_void),
        ("fd_open", ultra_fd_open as *mut std::ffi::c_void),
        (
            "file_write_new",
            crate::file_write_new::ultra_file_write_new as *mut std::ffi::c_void,
        ),
        (
            "mem_sha256_blocks",
            ultra_mem_sha256_blocks as *mut std::ffi::c_void,
        ),
        ("proc_execv", ultra_proc_execv as *mut std::ffi::c_void),
        ("temp_artifact_new", crate::temp_artifact::ultra_temp_artifact_new as *mut std::ffi::c_void),
        ("temp_artifact_seal", crate::temp_artifact::ultra_temp_artifact_seal as *mut std::ffi::c_void),
        ("temp_artifact_dispose", crate::temp_artifact::ultra_temp_artifact_dispose as *mut std::ffi::c_void),
    ]
}

#[cfg(unix)]
#[allow(unsafe_code)]
pub extern "C" fn ultra_io_poll(fds_h: i64, ready_h: i64, timeout_ms: i64) -> i64 {
    let (Some(fds_idx), Some(ready_idx)) = (
        decode_handle(fds_h, VECS_HANDLE_TAG),
        decode_handle(ready_h, VECS_HANDLE_TAG),
    ) else {
        return -1;
    };

    let mut stack_pfds = [libc::pollfd {
        fd: -1,
        events: libc::POLLIN,
        revents: 0,
    }; 256];
    let mut heap_pfds: Vec<libc::pollfd> = Vec::new();

    let nfds = VECS_ARENA.with(|a| {
        let v = a.borrow();
        let Some(Some(fds)) = v.get(fds_idx) else {
            return None;
        };
        if !matches!(v.get(ready_idx), Some(Some(_))) {
            return None;
        }
        let n = fds.len();
        if n <= stack_pfds.len() {
            for (i, &fd_val) in fds.iter().enumerate() {
                let cfd = if fd_val < 0 || fd_val > i32::MAX as i64 {
                    -1
                } else {
                    fd_val as libc::c_int
                };
                stack_pfds[i] = libc::pollfd {
                    fd: cfd,
                    events: libc::POLLIN,
                    revents: 0,
                };
            }
        } else {
            heap_pfds.reserve_exact(n);
            for &fd_val in fds {
                let cfd = if fd_val < 0 || fd_val > i32::MAX as i64 {
                    -1
                } else {
                    fd_val as libc::c_int
                };
                heap_pfds.push(libc::pollfd {
                    fd: cfd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }
        }
        Some(n)
    });

    let Some(nfds) = nfds else {
        return -1;
    };

    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(ready)) = v.get_mut(ready_idx) {
            ready.clear();
        }
    });

    let pfd_slice: &mut [libc::pollfd] = if nfds <= stack_pfds.len() {
        &mut stack_pfds[..nfds]
    } else {
        &mut heap_pfds[..nfds]
    };

    let to: libc::c_int = if timeout_ms < 0 {
        -1
    } else if timeout_ms > i32::MAX as i64 {
        i32::MAX
    } else {
        timeout_ms as libc::c_int
    };

    let rc = loop {
        let r = unsafe { libc::poll(pfd_slice.as_mut_ptr(), nfds as libc::nfds_t, to) };
        if r < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        break r;
    };
    if rc < 0 {
        return -1;
    }
    if rc == 0 {
        return 0;
    }

    let mask = libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL;
    let mut pushed = 0i64;
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(ready)) = v.get_mut(ready_idx) {
            for (i, pfd) in pfd_slice.iter().enumerate() {
                if (pfd.revents & mask) != 0 {
                    ready.push(i as i64);
                    pushed += 1;
                }
            }
        }
    });
    pushed
}

#[cfg(not(unix))]
pub extern "C" fn ultra_io_poll(_fds_h: i64, _ready_h: i64, _timeout_ms: i64) -> i64 {
    -1
}

#[cfg(unix)]
pub extern "C" fn ultra_tcp_listen(port: i64) -> i64 {
    if !(0..=65535).contains(&port) {
        return -1;
    }
    let Ok(listener) = std::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port as u16))
    else {
        return -1;
    };
    std::os::fd::IntoRawFd::into_raw_fd(listener) as i64
}

#[cfg(not(unix))]
pub extern "C" fn ultra_tcp_listen(_port: i64) -> i64 {
    -1
}

#[cfg(unix)]
#[allow(unsafe_code)]
pub extern "C" fn ultra_tcp_port(fd: i64) -> i64 {
    if fd < 0 || fd > i32::MAX as i64 {
        return -1;
    }
    let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockname(
            fd as libc::c_int,
            (&mut addr as *mut libc::sockaddr_in).cast::<libc::sockaddr>(),
            &mut len,
        )
    };
    if rc != 0 || addr.sin_family as libc::c_int != libc::AF_INET {
        return -1;
    }
    let port = u16::from_be(addr.sin_port);
    if port == 0 { -1 } else { port as i64 }
}

#[cfg(not(unix))]
pub extern "C" fn ultra_tcp_port(_fd: i64) -> i64 {
    -1
}

#[cfg(unix)]
#[allow(unsafe_code)]
pub extern "C" fn ultra_tcp_accept(fd: i64) -> i64 {
    if fd < 0 || fd > i32::MAX as i64 {
        return -1;
    }
    loop {
        let cfd = unsafe {
            libc::accept(
                fd as libc::c_int,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if cfd < 0 {
            let raw = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if raw == libc::EINTR {
                continue;
            }
            if raw == libc::EAGAIN || raw == libc::EWOULDBLOCK {
                return -2;
            }
            return -1;
        }
        let one: libc::c_int = 1;
        unsafe {
            let _ = libc::setsockopt(
                cfd,
                libc::IPPROTO_TCP,
                libc::TCP_NODELAY,
                (&one as *const libc::c_int).cast::<libc::c_void>(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
        return cfd as i64;
    }
}

#[cfg(not(unix))]
pub extern "C" fn ultra_tcp_accept(_fd: i64) -> i64 {
    -1
}

#[cfg(unix)]
pub extern "C" fn ultra_tcp_connect(host_ptr: i64, host_len: i64, port: i64) -> i64 {
    if host_ptr == 0 || host_len <= 0 || !(1..=65535).contains(&port) {
        return -1;
    }
    let slice = slice_from_raw(host_ptr, host_len);
    let Ok(host) = std::str::from_utf8(slice) else {
        return -1;
    };
    let Ok(stream) = std::net::TcpStream::connect((host, port as u16)) else {
        return -1;
    };
    let _ = stream.set_nodelay(true);
    std::os::fd::IntoRawFd::into_raw_fd(stream) as i64
}

#[cfg(not(unix))]
pub extern "C" fn ultra_tcp_connect(_host_ptr: i64, _host_len: i64, _port: i64) -> i64 {
    -1
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_file_read(path_ptr: i64, path_len: i64) -> i64 {
    use std::io::Read;
    if path_ptr == 0 || path_len <= 0 {
        return 0;
    }
    let slice = slice_from_raw(path_ptr, path_len);
    let Ok(path) = std::str::from_utf8(slice) else {
        return 0;
    };
    let Ok(mut f) = std::fs::File::open(path) else {
        return 0;
    };
    let Ok(md) = f.metadata() else {
        return 0;
    };
    if md.is_dir() {
        return 0;
    }
    let data = if md.is_file() {
        let expected = md.len() as usize;
        if expected == 0 {
            Vec::new()
        } else {
            let mut buf = vec![0u8; expected];
            let mut len = 0usize;
            while len < expected {
                match f.read(&mut buf[len..]) {
                    Ok(0) => break,
                    Ok(n) => len += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return 0,
                }
            }
            buf.truncate(len);
            buf
        }
    } else {
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return 0;
        }
        buf
    };
    let is_mmap = md.is_file() && data.len() >= 65536;
    alloc_bytes_handle(data, is_mmap)
}

/// Portable POSIX directory listing (`\n`-delimited entry names, skips `.`/`..`, returns `bytes` handle or `0`).
#[allow(unsafe_code)]
pub extern "C" fn ultra_dir_list(path_ptr: i64, path_len: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 {
        return 0;
    }
    let Ok(path) = std::str::from_utf8(slice_from_raw(path_ptr, path_len)) else {
        return 0;
    };
    let Ok(rd) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut out = Vec::with_capacity(256);
    for entry in rd.flatten() {
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        out.extend_from_slice(bytes);
        out.push(b'\n');
    }
    alloc_bytes_handle(out, false)
}

/// Zero-`lstat` typed directory listing (`f\tname\n`, `d\tname\n`, `l\tname\n`, `?\tname\n`).
#[allow(unsafe_code)]
pub extern "C" fn ultra_dir_list_typed(path_ptr: i64, path_len: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 {
        return 0;
    }
    let Ok(path) = std::str::from_utf8(slice_from_raw(path_ptr, path_len)) else {
        return 0;
    };
    let Ok(rd) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut out = Vec::with_capacity(512);
    for entry in rd.flatten() {
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        let kind = match entry.file_type() {
            Ok(ft) if ft.is_file() => b'f',
            Ok(ft) if ft.is_dir() => b'd',
            Ok(ft) if ft.is_symlink() => b'l',
            _ => b'?',
        };
        out.push(kind);
        out.push(b'\t');
        out.extend_from_slice(bytes);
        out.push(b'\n');
    }
    alloc_bytes_handle(out, false)
}

/// Portable POSIX `lstat`: `>= 0` regular file size, `-2` directory, `-3` symlink/other, `-1` error/missing.
#[allow(unsafe_code)]
pub extern "C" fn ultra_path_stat(path_ptr: i64, path_len: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 {
        return -1;
    }
    let Ok(path) = std::str::from_utf8(slice_from_raw(path_ptr, path_len)) else {
        return -1;
    };
    let Ok(md) = std::fs::symlink_metadata(path) else {
        return -1;
    };
    let ft = md.file_type();
    if ft.is_dir() {
        -2
    } else if ft.is_file() {
        md.len() as i64
    } else {
        -3
    }
}

/// Portable recursive `mkdir -p` (mode 0755; succeeds if path already exists as a directory).
#[allow(unsafe_code)]
pub extern "C" fn ultra_dir_create(path_ptr: i64, path_len: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 {
        return -1;
    }
    let Ok(path) = std::str::from_utf8(slice_from_raw(path_ptr, path_len)) else {
        return -1;
    };
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o755);
    }
    if builder.create(path).is_ok() {
        0
    } else {
        -1
    }
}

/// Portable POSIX file (`unlink`) or empty directory (`rmdir`) removal.
#[allow(unsafe_code)]
pub extern "C" fn ultra_path_remove(path_ptr: i64, path_len: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 {
        return -1;
    }
    let Ok(path) = std::str::from_utf8(slice_from_raw(path_ptr, path_len)) else {
        return -1;
    };
    if std::fs::remove_file(path).is_ok() {
        return 0;
    }
    match std::fs::symlink_metadata(path) {
        Ok(md) if md.file_type().is_dir() && std::fs::remove_dir(path).is_ok() => 0,
        _ => -1,
    }
}

/// Portable atomic POSIX `rename(old, new)`.
#[allow(unsafe_code)]
pub extern "C" fn ultra_path_rename(
    old_ptr: i64,
    old_len: i64,
    new_ptr: i64,
    new_len: i64,
) -> i64 {
    if old_ptr == 0 || old_len <= 0 || new_ptr == 0 || new_len <= 0 {
        return -1;
    }
    let Ok(old_p) = std::str::from_utf8(slice_from_raw(old_ptr, old_len)) else {
        return -1;
    };
    let Ok(new_p) = std::str::from_utf8(slice_from_raw(new_ptr, new_len)) else {
        return -1;
    };
    if std::fs::rename(old_p, new_p).is_ok() {
        0
    } else {
        -1
    }
}

/// Portable environment variable lookup into a frame-reclaimed `bytes` handle (`0` if unset).
#[allow(unsafe_code)]
pub extern "C" fn ultra_env_get(name_ptr: i64, name_len: i64) -> i64 {
    if name_ptr == 0 || name_len <= 0 {
        return 0;
    }
    let Ok(name) = std::str::from_utf8(slice_from_raw(name_ptr, name_len)) else {
        return 0;
    };
    let Some(val) = std::env::var_os(name) else {
        return 0;
    };
    let data = val.as_encoded_bytes().to_vec();
    alloc_bytes_handle(data, false)
}

#[path = "proc_execv.rs"]
#[allow(unsafe_code)]
pub(crate) mod proc_execv;
pub use proc_execv::ultra_proc_execv;

/// Portable subprocess execution via `/bin/sh -c <cmd>` on Unix (`cmd /C <cmd>` on Windows).
/// When `out_buf != 0`, captures child stdout via pipe and appends into `out_buf` (`bytes` handle),
/// leaving stderr inherited. When `out_buf == 0`, inherits parent stdout & stderr directly.
/// Returns exact child exit code (`0..=255`, `128 + sig` if killed by signal, or `-1` on spawn error).
#[allow(unsafe_code)]
pub extern "C" fn ultra_proc_exec(cmd_ptr: i64, cmd_len: i64, out_buf: i64) -> i64 {
    use std::io::{Read, Write};
    #[cfg(unix)]
    use std::ffi::OsStr;
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    if cmd_ptr == 0 || cmd_len < 0 {
        return -1;
    }
    let slice = slice_from_raw(cmd_ptr, cmd_len);
    if slice.contains(&0) {
        return -1;
    }
    let out_idx = if out_buf != 0 {
        match decode_handle(out_buf, BYTES_HANDLE_TAG) {
            Some(idx) => Some(idx),
            None => return -1,
        }
    } else {
        None
    };

    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();

    #[cfg(unix)]
    let mut cmd = {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(OsStr::from_bytes(slice));
        c
    };
    #[cfg(not(unix))]
    let mut cmd = {
        let Ok(cmd_str) = std::str::from_utf8(slice) else {
            return -1;
        };
        let mut c = Command::new("cmd");
        c.arg("/C").arg(cmd_str);
        c
    };

    let status = if let Some(idx) = out_idx {
        let mut child = match cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return -1,
        };
        let mut captured = Vec::new();
        if let Some(mut child_out) = child.stdout.take() {
            let _ = child_out.read_to_end(&mut captured);
        }
        let st = match child.wait() {
            Ok(s) => s,
            Err(_) => return -1,
        };
        if !captured.is_empty() {
            BYTES_ARENA.with(|a| {
                let mut v = a.borrow_mut();
                if let Some(Some(buf)) = v.get_mut(idx) {
                    buf.is_mmap = false;
                    buf.data.extend_from_slice(&captured);
                }
            });
        }
        st
    } else {
        match cmd
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
        {
            Ok(s) => s,
            Err(_) => return -1,
        }
    };

    if let Some(code) = status.code() {
        code as i64
    } else {
        #[cfg(unix)]
        if let Some(sig) = status.signal() {
            return (128 + sig) as i64;
        }
        -1
    }
}

/// Portable POSIX regex compile: `flags` bit 0=ERE, bit 1=ICASE, bit 2=NEWLINE. Returns handle or `0`.
#[allow(unsafe_code)]
pub extern "C" fn ultra_re_compile(pat_ptr: i64, pat_len: i64, flags: i64) -> i64 {
    if pat_ptr == 0 || pat_len < 0 {
        return 0;
    }
    let slice = slice_from_raw(pat_ptr, pat_len);
    let is_ere = (flags & 1) != 0;
    let is_icase = (flags & 2) != 0;
    let fast = if !is_icase && is_pure_regex_literal(slice) {
        Some(CompiledRegexKind::Literal(slice.to_vec()))
    } else if is_icase && is_pure_regex_literal(slice) && slice.iter().all(|&b| b < 128) {
        Some(CompiledRegexKind::LiteralIcase(
            slice.iter().map(u8::to_ascii_lowercase).collect(),
        ))
    } else if is_ere && let Some(tbl) = try_parse_fast_class_plus(slice, is_icase) {
        Some(CompiledRegexKind::ClassPlus(Box::new(tbl)))
    } else if is_ere && let Some(ml) = try_parse_multi_lit(slice, is_icase) {
        Some(CompiledRegexKind::MultiLit(Box::new(ml)))
    } else {
        None
    };
    let kind = if let Some(k) = fast {
        k
    } else {
        #[cfg(unix)]
        {
            let mut cpat = Vec::with_capacity(slice.len() + 1);
            cpat.extend_from_slice(slice);
            cpat.push(0);
            #[cfg(target_os = "macos")]
            let (f_ere, f_icase, f_nl) = (1i32, 2i32, 8i32);
            #[cfg(not(target_os = "macos"))]
            let (f_ere, f_icase, f_nl) = (1i32, 2i32, 4i32);
            let mut cflags: libc::c_int = 0;
            if is_ere {
                cflags |= f_ere;
            }
            if is_icase {
                cflags |= f_icase;
            }
            if (flags & 4) != 0 {
                cflags |= f_nl;
            }
            let mut inner = Box::new(PosixRegexBuf([0u64; 16]));
            let rc = unsafe { regcomp(&mut *inner, cpat.as_ptr() as *const libc::c_char, cflags) };
            if rc != 0 {
                return 0;
            }
            CompiledRegexKind::Posix(inner)
        }
        #[cfg(not(unix))]
        {
            return 0;
        }
    };
    REGEX_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        let idx = v.len();
        v.push(Some(CompiledRegex { kind }));
        (REGEX_HANDLE_TAG | (idx as u64)) as i64
    })
}

#[allow(unsafe_code)]
fn re_exec_span(re_h: i64, ptr: i64, len: i64) -> Option<(i64, i64)> {
    let idx = decode_handle(re_h, REGEX_HANDLE_TAG)?;
    if ptr == 0 || len < 0 {
        return None;
    }
    let slice = slice_from_raw(ptr, len);
    REGEX_ARENA.with(|a| {
        let v = a.borrow();
        let cre = v.get(idx)?.as_ref()?;
        match &cre.kind {
            CompiledRegexKind::Literal(lit) => {
                let pos = ultra_mem_find(ptr, len, lit.as_ptr() as i64, lit.len() as i64);
                if pos >= 0 {
                    Some((pos, pos + lit.len() as i64))
                } else {
                    None
                }
            }
            CompiledRegexKind::LiteralIcase(lit_lower) => find_lit_icase(slice, lit_lower),
            CompiledRegexKind::ClassPlus(tbl) => {
                let mut i = 0usize;
                while i < slice.len() && tbl[slice[i] as usize] == 0 {
                    i += 1;
                }
                if i >= slice.len() {
                    return None;
                }
                let mut j = i + 1;
                while j < slice.len() && tbl[slice[j] as usize] != 0 {
                    j += 1;
                }
                Some((i as i64, j as i64))
            }
            CompiledRegexKind::MultiLit(ml) => find_multi_lit(slice, ml),
            #[cfg(unix)]
            CompiledRegexKind::Posix(inner) => {
                #[cfg(target_os = "macos")]
                {
                    const REG_STARTEND: libc::c_int = 4;
                    let mut pm = PosixRegMatch {
                        rm_so: 0,
                        rm_eo: slice.len() as isize,
                    };
                    let rc = unsafe {
                        regexec(
                            &**inner,
                            slice.as_ptr() as *const libc::c_char,
                            1,
                            &mut pm,
                            REG_STARTEND,
                        )
                    };
                    if rc == 0 {
                        Some((pm.rm_so as i64, pm.rm_eo as i64))
                    } else {
                        None
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let mut tmp = Vec::with_capacity(slice.len() + 1);
                    tmp.extend_from_slice(slice);
                    tmp.push(0);
                    let mut pm = PosixRegMatch { rm_so: 0, rm_eo: 0 };
                    let rc = unsafe {
                        regexec(
                            &**inner,
                            tmp.as_ptr() as *const libc::c_char,
                            1,
                            &mut pm,
                            0,
                        )
                    };
                    if rc == 0 {
                        Some((pm.rm_so as i64, pm.rm_eo as i64))
                    } else {
                        None
                    }
                }
            }
        }
    })
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_re_match(re_h: i64, ptr: i64, len: i64) -> i64 {
    if re_exec_span(re_h, ptr, len).is_some() { 1 } else { 0 }
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_re_find(re_h: i64, ptr: i64, len: i64) -> i64 {
    match re_exec_span(re_h, ptr, len) {
        Some((s, e)) if s >= 0 && e >= s => (s << 32) | ((e - s) & 0xFFFF_FFFF),
        _ => -1,
    }
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_file_write(path_ptr: i64, path_len: i64, data_ptr: i64, data_len: i64) -> i64 {
    if path_ptr == 0 || path_len <= 0 {
        return -1;
    }
    let Ok(path) = std::str::from_utf8(slice_from_raw(path_ptr, path_len)) else {
        return -1;
    };
    let data = slice_from_raw(data_ptr, data_len);
    if std::fs::write(path, data).is_ok() {
        0
    } else {
        -1
    }
}

#[allow(unsafe_code)]
pub extern "C" fn ultra_file_append(path_ptr: i64, path_len: i64, data_ptr: i64, data_len: i64) -> i64 {
    use std::io::Write;
    if path_ptr == 0 || path_len <= 0 {
        return -1;
    }
    let Ok(path) = std::str::from_utf8(slice_from_raw(path_ptr, path_len)) else {
        return -1;
    };
    let data = slice_from_raw(data_ptr, data_len);
    let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return -1;
    };
    if f.write_all(data).is_ok() {
        0
    } else {
        -1
    }
}

pub extern "C" fn ultra_map_add_i64(h: i64, kptr: i64, klen: i64, delta: i64) -> i64 {
    let Some(idx) = decode_handle(h, MAPS_HANDLE_TAG) else {
        return 0;
    };
    let key = slice_from_raw(kptr, klen);
    MAPS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(m)) = v.get_mut(idx) {
            if let Some(&pos) = m.index.get(key) {
                let nv = match m.entries[pos].val {
                    UltraMapVal::Int(x) => x.wrapping_add(delta),
                    UltraMapVal::Bytes(_) => delta,
                };
                m.entries[pos].val = UltraMapVal::Int(nv);
                return nv;
            }
            let pos = m.entries.len();
            let kvec = key.to_vec();
            m.index.insert(kvec.clone(), pos);
            m.entries.push(UltraMapEntry {
                key: kvec,
                val: UltraMapVal::Int(delta),
            });
            return delta;
        }
        0
    })
}

#[allow(unsafe_code, clippy::unnecessary_cast)]
pub extern "C" fn ultra_clock_ns() -> i64 {
    #[cfg(unix)]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe {
            libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
        }
        (ts.tv_sec as i64)
            .wrapping_mul(1_000_000_000)
            .wrapping_add(ts.tv_nsec as i64)
    }
    #[cfg(not(unix))]
    {
        static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let t0 = EPOCH.get_or_init(std::time::Instant::now);
        t0.elapsed().as_nanos() as i64
    }
}

pub extern "C" fn ultra_sleep_us(us: i64) -> i64 {
    if us > 0 {
        std::thread::sleep(std::time::Duration::from_micros(us as u64));
    }
    0
}

pub extern "C" fn ultra_proc_exit(code: i64) -> i64 {
    std::process::exit(code as i32);
}

pub extern "C" fn ultra_mem_cmp(a: i64, alen: i64, b: i64, blen: i64) -> i64 {
    let sa = slice_from_raw(a, alen);
    let sb = slice_from_raw(b, blen);
    match sa.cmp(sb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

pub extern "C" fn ultra_mem_cmp_ci(a: i64, alen: i64, b: i64, blen: i64) -> i64 {
    let sa = slice_from_raw(a, alen);
    let sb = slice_from_raw(b, blen);
    let m = sa.len().min(sb.len());
    for i in 0..m {
        let ca = sa[i].to_ascii_lowercase();
        let cb = sb[i].to_ascii_lowercase();
        if ca != cb {
            return if ca < cb { -1 } else { 1 };
        }
    }
    match sa.len().cmp(&sb.len()) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

pub extern "C" fn ultra_vec_new(cap: i64) -> i64 {
    let c = cap.clamp(0, 64 * 1024 * 1024) as usize;
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        let idx = v.len();
        v.push(Some(Vec::with_capacity(c.max(8))));
        (VECS_HANDLE_TAG | (idx as u64)) as i64
    })
}

pub extern "C" fn ultra_vec_push(h: i64, val: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.push(val);
        }
    });
    0
}

pub extern "C" fn ultra_vec_pop(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        v.get_mut(idx)
            .and_then(|o| o.as_mut())
            .and_then(Vec::pop)
            .unwrap_or(0)
    })
}

pub extern "C" fn ultra_vec_get(h: i64, i: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    if i < 0 {
        return 0;
    }
    VECS_ARENA.with(|a| {
        let v = a.borrow();
        v.get(idx)
            .and_then(|o| o.as_ref())
            .and_then(|buf| buf.get(i as usize).copied())
            .unwrap_or(0)
    })
}

pub extern "C" fn ultra_vec_set(h: i64, i: i64, val: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    if i < 0 {
        return 0;
    }
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx)
            && let Some(slot) = buf.get_mut(i as usize)
        {
            *slot = val;
        }
    });
    0
}

pub extern "C" fn ultra_vec_len(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    VECS_ARENA.with(|a| {
        let v = a.borrow();
        v.get(idx)
            .and_then(|o| o.as_ref())
            .map_or(0, |buf| buf.len() as i64)
    })
}

pub extern "C" fn ultra_vec_ptr(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    VECS_ARENA.with(|a| {
        let v = a.borrow();
        v.get(idx)
            .and_then(|o| o.as_ref())
            .map_or(0, |buf| buf.as_ptr() as usize as i64)
    })
}

pub extern "C" fn ultra_vec_clear(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.clear();
        }
    });
    0
}

pub extern "C" fn ultra_vec_trunc(h: i64, new_len: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    let nl = new_len.max(0) as usize;
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.truncate(nl);
        }
    });
    0
}

pub extern "C" fn ultra_vec_sort(h: i64) -> i64 {
    let Some(idx) = decode_handle(h, VECS_HANDLE_TAG) else {
        return 0;
    };
    VECS_ARENA.with(|a| {
        let mut v = a.borrow_mut();
        if let Some(Some(buf)) = v.get_mut(idx) {
            buf.sort_unstable();
        }
    });
    0
}

/// Unchecked single-instruction array read when compiler has proven `0 <= idx < arr_len(arr)`.
pub(crate) fn emit_arr_get_unchecked(
    b: &mut FunctionBuilder,
    arr: ClVal,
    idx: ClVal,
    elem_size: u8,
) -> ClVal {
    let off = match elem_size {
        1 => idx,
        4 => b.ins().ishl_imm_u(idx, 2),
        _ => b.ins().ishl_imm_u(idx, 3),
    };
    let addr = b.ins().iadd(arr, off);
    match elem_size {
        1 => {
            let raw = b.ins().load(types::I8, MemFlagsData::new(), addr, 0);
            b.ins().uextend(types::I64, raw)
        }
        4 => {
            let raw = b.ins().load(types::I32, MemFlagsData::new(), addr, 0);
            b.ins().sextend(types::I64, raw)
        }
        _ => b.ins().load(types::I64, MemFlagsData::new(), addr, 0),
    }
}

/// Unchecked single-instruction array store when compiler has proven `0 <= idx < arr_len(arr)`.
pub(crate) fn emit_arr_set_unchecked(
    b: &mut FunctionBuilder,
    arr: ClVal,
    idx: ClVal,
    val: ClVal,
    elem_size: u8,
) {
    let off = match elem_size {
        1 => idx,
        4 => b.ins().ishl_imm_u(idx, 2),
        _ => b.ins().ishl_imm_u(idx, 3),
    };
    let addr = b.ins().iadd(arr, off);
    match elem_size {
        1 => {
            let v8 = b.ins().ireduce(types::I8, val);
            b.ins().store(MemFlagsData::new(), v8, addr, 0);
        }
        4 => {
            let v32 = b.ins().ireduce(types::I32, val);
            b.ins().store(MemFlagsData::new(), v32, addr, 0);
        }
        _ => {
            b.ins().store(MemFlagsData::new(), val, addr, 0);
        }
    }
}

/// Inline native bounds-checked typed array read (`arr[-16]` = len, `arr[idx * elem_size]`).
pub(crate) fn emit_arr_get(
    b: &mut FunctionBuilder,
    arr: ClVal,
    idx: ClVal,
    elem_size: u8,
) -> ClVal {
    let zero = b.ins().iconst(types::I64, 0);
    let arr_nz = b.ins().icmp(IntCC::NotEqual, arr, zero);
    let check_blk = b.create_block();
    let load_blk = b.create_block();
    let merge_blk = b.create_block();
    b.append_block_param(merge_blk, types::I64);
    b.ins().brif(arr_nz, check_blk, &[], merge_blk, &[zero.into()]);

    b.switch_to_block(check_blk);
    b.seal_block(check_blk);
    let len = b.ins().load(types::I64, MemFlagsData::new(), arr, -16);
    let in_bounds = b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
    b.ins().brif(in_bounds, load_blk, &[], merge_blk, &[zero.into()]);

    b.switch_to_block(load_blk);
    b.seal_block(load_blk);
    let off = match elem_size {
        1 => idx,
        4 => b.ins().ishl_imm_u(idx, 2),
        _ => b.ins().ishl_imm_u(idx, 3),
    };
    let addr = b.ins().iadd(arr, off);
    let val = match elem_size {
        1 => {
            let raw = b.ins().load(types::I8, MemFlagsData::new(), addr, 0);
            b.ins().uextend(types::I64, raw)
        }
        4 => {
            let raw = b.ins().load(types::I32, MemFlagsData::new(), addr, 0);
            b.ins().sextend(types::I64, raw)
        }
        _ => b.ins().load(types::I64, MemFlagsData::new(), addr, 0),
    };
    b.ins().jump(merge_blk, &[val.into()]);

    b.switch_to_block(merge_blk);
    b.seal_block(merge_blk);
    b.block_params(merge_blk)[0]
}

/// Inline native bounds-checked typed array write (`arr[-16]` = len, `arr[idx * elem_size] = val`).
pub(crate) fn emit_arr_set(
    b: &mut FunctionBuilder,
    arr: ClVal,
    idx: ClVal,
    val: ClVal,
    elem_size: u8,
) {
    let zero = b.ins().iconst(types::I64, 0);
    let arr_nz = b.ins().icmp(IntCC::NotEqual, arr, zero);
    let check_blk = b.create_block();
    let store_blk = b.create_block();
    let done_blk = b.create_block();
    b.ins().brif(arr_nz, check_blk, &[], done_blk, &[]);

    b.switch_to_block(check_blk);
    b.seal_block(check_blk);
    let len = b.ins().load(types::I64, MemFlagsData::new(), arr, -16);
    let in_bounds = b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
    b.ins().brif(in_bounds, store_blk, &[], done_blk, &[]);

    b.switch_to_block(store_blk);
    b.seal_block(store_blk);
    let off = match elem_size {
        1 => idx,
        4 => b.ins().ishl_imm_u(idx, 2),
        _ => b.ins().ishl_imm_u(idx, 3),
    };
    let addr = b.ins().iadd(arr, off);
    match elem_size {
        1 => {
            let v8 = b.ins().ireduce(types::I8, val);
            b.ins().store(MemFlagsData::new(), v8, addr, 0);
        }
        4 => {
            let v32 = b.ins().ireduce(types::I32, val);
            b.ins().store(MemFlagsData::new(), v32, addr, 0);
        }
        _ => {
            b.ins().store(MemFlagsData::new(), val, addr, 0);
        }
    }
    b.ins().jump(done_blk, &[]);

    b.switch_to_block(done_blk);
    b.seal_block(done_blk);
}

/// Inline native typed array length load (`arr != 0 ? *(i64*)(arr - 16) : 0`).
pub(crate) fn emit_arr_len(b: &mut FunctionBuilder, arr: ClVal) -> ClVal {
    let zero = b.ins().iconst(types::I64, 0);
    let arr_nz = b.ins().icmp(IntCC::NotEqual, arr, zero);
    let load_blk = b.create_block();
    let merge_blk = b.create_block();
    b.append_block_param(merge_blk, types::I64);
    b.ins().brif(arr_nz, load_blk, &[], merge_blk, &[zero.into()]);

    b.switch_to_block(load_blk);
    b.seal_block(load_blk);
    let len = b.ins().load(types::I64, MemFlagsData::new(), arr, -16);
    b.ins().jump(merge_blk, &[len.into()]);

    b.switch_to_block(merge_blk);
    b.seal_block(merge_blk);
    b.block_params(merge_blk)[0]
}

/// Emits a direct native `call_indirect` to a 2/3/4-arg `extern "C" fn(i64, ...) -> i64` helper.
pub(crate) fn emit_intrinsic_call(
    b: &mut FunctionBuilder,
    ptr_ty: types::Type,
    fn_addr: usize,
    args: &[ClVal],
) -> ClVal {
    #[cfg(windows)]
    let cc = cranelift_codegen::isa::CallConv::WindowsFastcall;
    #[cfg(not(windows))]
    let cc = cranelift_codegen::isa::CallConv::SystemV;
    let mut sig = cranelift_codegen::ir::Signature::new(cc);
    for _ in 0..args.len() {
        sig.params.push(AbiParam::new(types::I64));
    }
    sig.returns.push(AbiParam::new(types::I64));
    let sig_ref = b.import_signature(sig);
    let callee = b.ins().iconst(ptr_ty, fn_addr as i64);
    let inst = b.ins().call_indirect(sig_ref, callee, args);
    b.inst_results(inst)[0]
}

const MAX_LOCAL_BUF_BYTES: usize = 16 * 1024;

/// Collects local `buf_alloc` buffers that are assigned once at top level (not re-assigned and not
/// returned) so they can safely live on the native stack with compile-time known sizes.
fn collect_local_bufs(stmts: &[IoStmt]) -> Option<HashMap<String, usize>> {
    let mut bufs: HashMap<String, usize> = HashMap::new();
    let mut reassigned: HashSet<String> = HashSet::new();
    let mut total_bytes: usize = 0;

    fn scan(
        stmts: &[IoStmt],
        top_level: bool,
        bufs: &mut HashMap<String, usize>,
        reassigned: &mut HashSet<String>,
        total_bytes: &mut usize,
    ) -> bool {
        for stmt in stmts {
            match stmt {
                IoStmt::Let {
                    name,
                    expr: IoExpr::BufAlloc { size },
                } if top_level && *size <= MAX_LOCAL_BUF_BYTES => {
                    if bufs.contains_key(name) {
                        reassigned.insert(name.clone());
                        return false;
                    }
                    *total_bytes = total_bytes.saturating_add(*size);
                    if *total_bytes > MAX_LOCAL_BUF_BYTES * 2 {
                        return false;
                    }
                    bufs.insert(name.clone(), *size);
                }
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    if matches!(expr, IoExpr::BufAlloc { .. }) {
                        return false;
                    }
                    if bufs.contains_key(name) {
                        reassigned.insert(name.clone());
                    }
                }
                IoStmt::Expr(IoExpr::BufAlloc { .. }) => return false,
                IoStmt::If {
                    body, else_body, ..
                } => {
                    if !scan(body, false, bufs, reassigned, total_bytes)
                        || !scan(else_body, false, bufs, reassigned, total_bytes)
                    {
                        return false;
                    }
                }
                IoStmt::While { body, .. } | IoStmt::ForRange { body, .. }
                    if !scan(body, false, bufs, reassigned, total_bytes) =>
                {
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    if !scan(stmts, true, &mut bufs, &mut reassigned, &mut total_bytes) {
        return None;
    }
    if !reassigned.is_empty() {
        return None;
    }
    // Never allow returning a local stack buffer handle!
    if let Some(last) = stmts.last() {
        let escapes = match last {
            IoStmt::Expr(IoExpr::Val(IoArg::Var(v))) => bufs.contains_key(v),
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => bufs.contains_key(name),
            _ => false,
        };
        if escapes {
            return None;
        }
    }
    Some(bufs)
}

/// Checks whether an `io` routine can be compiled 100% natively given the currently compiled
/// scalar `fn`s and previously compiled native `io` routines.
pub fn is_io_native_eligible(
    io_def: &IoDef,
    checked: &CheckedModule,
    scalar_compiled: &HashSet<ContentHash>,
    io_compiled: &HashSet<String>,
) -> bool {
    let Some(local_bufs) = collect_local_bufs(&io_def.body) else {
        return false;
    };
    // Ensure a local buffer handle is never passed as a raw integer value except to buf_* ops.
    stmts_eligible(
        &io_def.body,
        checked,
        scalar_compiled,
        io_compiled,
        &local_bufs,
    )
}

fn stmts_eligible(
    stmts: &[IoStmt],
    checked: &CheckedModule,
    scalar_compiled: &HashSet<ContentHash>,
    io_compiled: &HashSet<String>,
    local_bufs: &HashMap<String, usize>,
) -> bool {
    stmts.iter().all(|s| match s {
        IoStmt::Break | IoStmt::Continue => true,
        IoStmt::Return { expr } => expr
            .as_ref()
            .is_none_or(|e| expr_eligible(e, checked, scalar_compiled, io_compiled, local_bufs)),
        IoStmt::Exit { code } => arg_is_non_buf_int(code, local_bufs),
        IoStmt::Probe { .. } => true,
        IoStmt::Let {
            expr: IoExpr::BufAlloc { .. },
            ..
        } => true,
        IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => {
            expr_eligible(expr, checked, scalar_compiled, io_compiled, local_bufs)
        }
        IoStmt::BufSetI32 { buf, offset, val }
        | IoStmt::BufSetI64 { buf, offset, val }
        | IoStmt::BufSetU8 { buf, offset, val } => {
            matches!(buf, IoArg::Var(b) if local_bufs.contains_key(b))
                && arg_is_non_buf_int(offset, local_bufs)
                && arg_is_non_buf_int(val, local_bufs)
        }
        IoStmt::PtrWriteU8 { ptr, offset, val }
        | IoStmt::PtrWriteU16 { ptr, offset, val }
        | IoStmt::PtrWriteI32 { ptr, offset, val }
        | IoStmt::PtrWriteU32 { ptr, offset, val }
        | IoStmt::PtrWriteI64 { ptr, offset, val }
        | IoStmt::AtomicStoreI64 { ptr, offset, val }
        | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
            arg_is_non_buf_int(ptr, local_bufs)
                && arg_is_non_buf_int(offset, local_bufs)
                && arg_is_non_buf_int(val, local_bufs)
        }
        IoStmt::AtomicFence => true,
        IoStmt::ArrSet { arr, idx, val, .. } => {
            arg_is_non_buf_int(arr, local_bufs)
                && arg_is_non_buf_int(idx, local_bufs)
                && arg_is_non_buf_int(val, local_bufs)
        }
        IoStmt::MemCopy { dst, src, len } => {
            arg_is_non_buf_int(dst, local_bufs)
                && arg_is_non_buf_int(src, local_bufs)
                && arg_is_non_buf_int(len, local_bufs)
        }
        IoStmt::MemSet { dst, byte, len } => {
            arg_is_non_buf_int(dst, local_bufs)
                && arg_is_non_buf_int(byte, local_bufs)
                && arg_is_non_buf_int(len, local_bufs)
        }
        IoStmt::BytesPush { buf, ptr, len } => {
            arg_is_non_buf_int(buf, local_bufs)
                && arg_is_non_buf_int(ptr, local_bufs)
                && arg_is_non_buf_int(len, local_bufs)
        }
        IoStmt::BytesPushU8 { buf, byte } => {
            arg_is_non_buf_int(buf, local_bufs) && arg_is_non_buf_int(byte, local_bufs)
        }
        IoStmt::BytesPushI64 { buf, val } => {
            arg_is_non_buf_int(buf, local_bufs) && arg_is_non_buf_int(val, local_bufs)
        }
        IoStmt::BytesClear { buf } => arg_is_non_buf_int(buf, local_bufs),
        IoStmt::BytesSet { buf, idx, byte } => {
            arg_is_non_buf_int(buf, local_bufs)
                && arg_is_non_buf_int(idx, local_bufs)
                && arg_is_non_buf_int(byte, local_bufs)
        }
        IoStmt::MapSet {
            map,
            kptr,
            klen,
            vptr,
            vlen,
        } => {
            arg_is_non_buf_int(map, local_bufs)
                && arg_is_non_buf_int(kptr, local_bufs)
                && arg_is_non_buf_int(klen, local_bufs)
                && arg_is_non_buf_int(vptr, local_bufs)
                && arg_is_non_buf_int(vlen, local_bufs)
        }
        IoStmt::MapSetI64 {
            map,
            kptr,
            klen,
            val,
        } => {
            arg_is_non_buf_int(map, local_bufs)
                && arg_is_non_buf_int(kptr, local_bufs)
                && arg_is_non_buf_int(klen, local_bufs)
                && arg_is_non_buf_int(val, local_bufs)
        }
        IoStmt::MapClear { map } => arg_is_non_buf_int(map, local_bufs),
        IoStmt::MapSort { map, mode } => {
            arg_is_non_buf_int(map, local_bufs) && arg_is_non_buf_int(mode, local_bufs)
        }
        IoStmt::VecPush { vec, val } => {
            arg_is_non_buf_int(vec, local_bufs) && arg_is_non_buf_int(val, local_bufs)
        }
        IoStmt::VecSet { vec, idx, val } => {
            arg_is_non_buf_int(vec, local_bufs)
                && arg_is_non_buf_int(idx, local_bufs)
                && arg_is_non_buf_int(val, local_bufs)
        }
        IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => arg_is_non_buf_int(vec, local_bufs),
        IoStmt::VecTrunc { vec, new_len } => {
            arg_is_non_buf_int(vec, local_bufs) && arg_is_non_buf_int(new_len, local_bufs)
        }
        IoStmt::If {
            cond,
            body,
            else_body,
        } => {
            arg_is_non_buf_int(cond, local_bufs)
                && stmts_eligible(body, checked, scalar_compiled, io_compiled, local_bufs)
                && stmts_eligible(else_body, checked, scalar_compiled, io_compiled, local_bufs)
        }
        IoStmt::While { cond, body } => {
            arg_is_non_buf_int(cond, local_bufs)
                && stmts_eligible(body, checked, scalar_compiled, io_compiled, local_bufs)
        }
        IoStmt::ForRange {
            start, end, body, ..
        } => {
            arg_is_non_buf_int(start, local_bufs)
                && arg_is_non_buf_int(end, local_bufs)
                && stmts_eligible(body, checked, scalar_compiled, io_compiled, local_bufs)
        }
        IoStmt::ForTbl { .. } => false,
    })
}

fn arg_is_non_buf_int(arg: &IoArg, local_bufs: &HashMap<String, usize>) -> bool {
    match arg {
        IoArg::Lit(_) => true,
        IoArg::Var(name) => !local_bufs.contains_key(name),
        IoArg::Str(_) => false,
    }
}

fn expr_eligible(
    expr: &IoExpr,
    checked: &CheckedModule,
    scalar_compiled: &HashSet<ContentHash>,
    io_compiled: &HashSet<String>,
    local_bufs: &HashMap<String, usize>,
) -> bool {
    match expr {
        IoExpr::Val(a) => arg_is_non_buf_int(a, local_bufs),
        IoExpr::Bin { a, b, .. } => {
            arg_is_non_buf_int(a, local_bufs) && arg_is_non_buf_int(b, local_bufs)
        }
        IoExpr::Un { a, .. } => arg_is_non_buf_int(a, local_bufs),
        IoExpr::Sel { cond, t, f } => {
            arg_is_non_buf_int(cond, local_bufs)
                && arg_is_non_buf_int(t, local_bufs)
                && arg_is_non_buf_int(f, local_bufs)
        }
        IoExpr::PtrReadU8 { ptr, offset }
        | IoExpr::PtrReadU16 { ptr, offset }
        | IoExpr::PtrReadI32 { ptr, offset }
        | IoExpr::PtrReadU32 { ptr, offset }
        | IoExpr::PtrReadI64 { ptr, offset }
        | IoExpr::AtomicLoadI64 { ptr, offset }
        | IoExpr::AtomicLoadU32 { ptr, offset } => {
            arg_is_non_buf_int(ptr, local_bufs) && arg_is_non_buf_int(offset, local_bufs)
        }
        IoExpr::AtomicCasI64 {
            ptr,
            offset,
            expected,
            desired,
        } => {
            arg_is_non_buf_int(ptr, local_bufs)
                && arg_is_non_buf_int(offset, local_bufs)
                && arg_is_non_buf_int(expected, local_bufs)
                && arg_is_non_buf_int(desired, local_bufs)
        }
        IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
            arg_is_non_buf_int(ptr, local_bufs)
                && arg_is_non_buf_int(offset, local_bufs)
                && arg_is_non_buf_int(delta, local_bufs)
        }
        IoExpr::ThreadJoin { tid } => arg_is_non_buf_int(tid, local_bufs),
        IoExpr::CpuCount => true,
        IoExpr::ThreadSpawn { .. } => false,
        IoExpr::BufGetU32 { buf, offset }
        | IoExpr::BufGetI64 { buf, offset }
        | IoExpr::BufGetU8 { buf, offset } => {
            matches!(buf, IoArg::Var(b) if local_bufs.contains_key(b))
                && arg_is_non_buf_int(offset, local_bufs)
        }
        IoExpr::FnCall { func, args } => {
            args.iter().all(|a| arg_is_non_buf_int(a, local_bufs))
                && checked.get_fn(func).is_some_and(|cf| {
                    cf.def.params.len() == args.len() && scalar_compiled.contains(&cf.content_hash)
                })
        }
        IoExpr::IoCall { func, args } => {
            args.iter().all(|a| arg_is_non_buf_int(a, local_bufs))
                && io_compiled.contains(func)
                && checked
                    .get_io(func)
                    .is_some_and(|d| d.params.len() == args.len())
        }
        IoExpr::ConstGet { idx, .. } => arg_is_non_buf_int(idx, local_bufs),
        IoExpr::ConstLen { .. } => true,
        IoExpr::MemEq { a, b, len } => {
            arg_is_non_buf_int(a, local_bufs)
                && arg_is_non_buf_int(b, local_bufs)
                && arg_is_non_buf_int(len, local_bufs)
        }
        IoExpr::MemFind {
            hay,
            hlen,
            needle,
            nlen,
        } => {
            arg_is_non_buf_int(hay, local_bufs)
                && arg_is_non_buf_int(hlen, local_bufs)
                && arg_is_non_buf_int(needle, local_bufs)
                && arg_is_non_buf_int(nlen, local_bufs)
        }
        IoExpr::FmtI64 { val, dst, cap } => {
            arg_is_non_buf_int(val, local_bufs)
                && arg_is_non_buf_int(dst, local_bufs)
                && arg_is_non_buf_int(cap, local_bufs)
        }
        IoExpr::ParseI64 { ptr, len } => {
            arg_is_non_buf_int(ptr, local_bufs) && arg_is_non_buf_int(len, local_bufs)
        }
        IoExpr::MemFindU8 { ptr, len, byte } | IoExpr::MemCountU8 { ptr, len, byte } => {
            arg_is_non_buf_int(ptr, local_bufs)
                && arg_is_non_buf_int(len, local_bufs)
                && arg_is_non_buf_int(byte, local_bufs)
        }
        IoExpr::MemCountClass { ptr, len, .. } => {
            arg_is_non_buf_int(ptr, local_bufs) && arg_is_non_buf_int(len, local_bufs)
        }
        IoExpr::MemCountRuns {
            ptr, len, init_in, ..
        } => {
            arg_is_non_buf_int(ptr, local_bufs)
                && arg_is_non_buf_int(len, local_bufs)
                && arg_is_non_buf_int(init_in, local_bufs)
        }
        IoExpr::ArrGet { arr, idx, .. } => {
            arg_is_non_buf_int(arr, local_bufs) && arg_is_non_buf_int(idx, local_bufs)
        }
        IoExpr::ArrLen { arr } => arg_is_non_buf_int(arr, local_bufs),
        IoExpr::ArrAlloc { .. } => false,
        IoExpr::MemFindClass { ptr, len, .. } | IoExpr::MemHash { ptr, len } => {
            arg_is_non_buf_int(ptr, local_bufs) && arg_is_non_buf_int(len, local_bufs)
        }
        IoExpr::MemCrc32 { ptr, len, seed } => {
            arg_is_non_buf_int(ptr, local_bufs)
                && arg_is_non_buf_int(len, local_bufs)
                && arg_is_non_buf_int(seed, local_bufs)
        }
        IoExpr::MemSha256 { .. }
        | IoExpr::MemCompress { .. }
        | IoExpr::MemDecompress { .. } => false,
        IoExpr::BytesNew { .. } | IoExpr::MapNew => false,
        IoExpr::BytesPtr { buf } | IoExpr::BytesLen { buf } => arg_is_non_buf_int(buf, local_bufs),
        IoExpr::BytesGet { buf, idx } => {
            arg_is_non_buf_int(buf, local_bufs) && arg_is_non_buf_int(idx, local_bufs)
        }
        IoExpr::MapGetPtr { map, kptr, klen }
        | IoExpr::MapGetLen { map, kptr, klen }
        | IoExpr::MapHas { map, kptr, klen }
        | IoExpr::MapDel { map, kptr, klen } => {
            arg_is_non_buf_int(map, local_bufs)
                && arg_is_non_buf_int(kptr, local_bufs)
                && arg_is_non_buf_int(klen, local_bufs)
        }
        IoExpr::MapGetI64 {
            map,
            kptr,
            klen,
            default,
        } => {
            arg_is_non_buf_int(map, local_bufs)
                && arg_is_non_buf_int(kptr, local_bufs)
                && arg_is_non_buf_int(klen, local_bufs)
                && arg_is_non_buf_int(default, local_bufs)
        }
        IoExpr::MapLen { map } => arg_is_non_buf_int(map, local_bufs),
        IoExpr::MapKeyPtr { map, idx }
        | IoExpr::MapKeyLen { map, idx }
        | IoExpr::MapValPtr { map, idx }
        | IoExpr::MapValLen { map, idx }
        | IoExpr::MapValI64 { map, idx } => {
            arg_is_non_buf_int(map, local_bufs) && arg_is_non_buf_int(idx, local_bufs)
        }
        IoExpr::MapAddI64 {
            map,
            kptr,
            klen,
            delta,
        } => {
            arg_is_non_buf_int(map, local_bufs)
                && arg_is_non_buf_int(kptr, local_bufs)
                && arg_is_non_buf_int(klen, local_bufs)
                && arg_is_non_buf_int(delta, local_bufs)
        }
        IoExpr::IoWrite { .. }
        | IoExpr::IoRead { .. }
        | IoExpr::IoReadAll { .. }
        | IoExpr::IoClose { .. }
        | IoExpr::IoSetNonblock { .. }
        | IoExpr::IoPoll { .. }
        | IoExpr::TcpListen { .. }
        | IoExpr::TcpPort { .. }
        | IoExpr::TcpAccept { .. }
        | IoExpr::TcpConnect { .. }
        | IoExpr::FileRead { .. }
        | IoExpr::DirList { .. }
        | IoExpr::DirListTyped { .. }
        | IoExpr::PathStat { .. }
        | IoExpr::DirCreate { .. }
        | IoExpr::PathRemove { .. }
        | IoExpr::PathRename { .. }
        | IoExpr::EnvGet { .. }
        | IoExpr::ProcExec { .. }
        | IoExpr::ReCompile { .. }
        | IoExpr::ReMatch { .. }
        | IoExpr::ReFind { .. }
        | IoExpr::FileWrite { .. }
        | IoExpr::FileAppend { .. }
        | IoExpr::ClockNs
        | IoExpr::SleepUs { .. }
        | IoExpr::VecNew { .. } => false,
        IoExpr::MemCmp { a, alen, b, blen } | IoExpr::MemCmpCi { a, alen, b, blen } => {
            arg_is_non_buf_int(a, local_bufs)
                && arg_is_non_buf_int(alen, local_bufs)
                && arg_is_non_buf_int(b, local_bufs)
                && arg_is_non_buf_int(blen, local_bufs)
        }
        IoExpr::VecGet { vec, idx } => {
            arg_is_non_buf_int(vec, local_bufs) && arg_is_non_buf_int(idx, local_bufs)
        }
        IoExpr::VecPop { vec } | IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } => {
            arg_is_non_buf_int(vec, local_bufs)
        }
        IoExpr::ExtCall { .. }
        | IoExpr::StepTx { .. }
        | IoExpr::BufAlloc { .. }
        | IoExpr::RegGet { .. }
        | IoExpr::TblHas { .. }
        | IoExpr::TblGet { .. }
        | IoExpr::TblCount { .. }
        | IoExpr::RelCount { .. }
        | IoExpr::ArgCount
        | IoExpr::ArgLen { .. }
        | IoExpr::ArgPtr { .. }
        | IoExpr::HotswapPoll => false,
    }
}

fn collect_vars(
    stmts: &[IoStmt],
    local_bufs: &HashMap<String, usize>,
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => {
                if !local_bufs.contains_key(name) && seen.insert(name.clone()) {
                    out.push(name.clone());
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_vars(body, local_bufs, out, seen);
                collect_vars(else_body, local_bufs, out, seen);
            }
            IoStmt::While { body, .. } => {
                collect_vars(body, local_bufs, out, seen);
            }
            IoStmt::ForRange { var, body, .. } => {
                if seen.insert(var.clone()) {
                    out.push(var.clone());
                }
                collect_vars(body, local_bufs, out, seen);
            }
            _ => {}
        }
    }
}

fn collect_callees(
    stmts: &[IoStmt],
    fn_deps: &mut HashSet<String>,
    io_deps: &mut HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                match expr {
                    IoExpr::FnCall { func, .. } => {
                        fn_deps.insert(func.clone());
                    }
                    IoExpr::IoCall { func, .. } => {
                        io_deps.insert(func.clone());
                    }
                    _ => {}
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_callees(body, fn_deps, io_deps);
                collect_callees(else_body, fn_deps, io_deps);
            }
            IoStmt::While { body, .. } | IoStmt::ForRange { body, .. } => {
                collect_callees(body, fn_deps, io_deps);
            }
            _ => {}
        }
    }
}

/// Defines both the direct-register native `io` function (`direct_id`) and its `NativeIoFn`
/// wrapper (`wrap_id`) in `module` without calling `finalize_definitions()` yet (so callers can
/// batch finalization across all newly defined functions).
#[allow(clippy::too_many_arguments)]
pub fn define_io_def_native(
    module: &mut JITModule,
    builder_ctx: &mut FunctionBuilderContext,
    fn_counter: &mut u64,
    io_def: &IoDef,
    checked: &CheckedModule,
    scalar_ids: &HashMap<ContentHash, FuncId>,
    io_ids: &HashMap<String, FuncId>,
    const_tables: &HashMap<String, (*const i64, usize)>,
) -> Result<(FuncId, FuncId), EvalError> {
    let ptr_ty = module.target_config().pointer_type();

    // 1) Direct-register signature: (i64, i64, ...) -> i64
    let mut direct_sig = module.make_signature();
    for _ in &io_def.params {
        direct_sig.params.push(AbiParam::new(types::I64));
    }
    direct_sig.returns.push(AbiParam::new(types::I64));

    *fn_counter += 1;
    let direct_sym = format!("uio_d_{}_{}", *fn_counter, io_def.name);
    let direct_id = module
        .declare_function(&direct_sym, Linkage::Local, &direct_sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    let mut ctx = module.make_context();
    ctx.func.signature = direct_sig;

    let mut fn_deps = HashSet::new();
    let mut io_deps = HashSet::new();
    collect_callees(&io_def.body, &mut fn_deps, &mut io_deps);

    // Declare all scalar functions in the module so transitive inlined callees resolve cleanly.
    let mut fn_refs: HashMap<String, FuncRef> = HashMap::new();
    for cf in &checked.fns {
        if let Some(&dep_id) = scalar_ids.get(&cf.content_hash) {
            fn_refs.insert(
                cf.def.name.clone(),
                module.declare_func_in_func(dep_id, &mut ctx.func),
            );
        }
    }
    let mut io_refs: HashMap<String, FuncRef> = HashMap::new();
    for dep in &io_deps {
        if let Some(&dep_id) = io_ids.get(dep) {
            io_refs.insert(dep.clone(), module.declare_func_in_func(dep_id, &mut ctx.func));
        }
    }

    let local_buf_sizes = collect_local_bufs(&io_def.body).unwrap_or_default();

    let mut var_names = Vec::new();
    let mut seen = HashSet::new();
    for p in &io_def.params {
        if seen.insert(p.clone()) {
            var_names.push(p.clone());
        }
    }
    collect_vars(&io_def.body, &local_buf_sizes, &mut var_names, &mut seen);

    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);

        let zero = b.ins().iconst(types::I64, 0);

        let mut vars: HashMap<String, Variable> = HashMap::with_capacity(var_names.len());
        for name in &var_names {
            let v = b.declare_var(types::I64);
            b.def_var(v, zero);
            vars.insert(name.clone(), v);
        }
        let entry_params: Vec<ClVal> = b.block_params(entry).to_vec();
        for (i, p) in io_def.params.iter().enumerate() {
            let v = vars[p];
            b.def_var(v, entry_params[i]);
        }

        // Allocate stack slots for local buffers and hoist base addresses once at entry.
        let mut buf_slots: HashMap<String, (StackSlot, usize, ClVal)> = HashMap::new();
        for (name, &sz) in &local_buf_sizes {
            let ss = b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                sz.max(8) as u32,
                3,
            ));
            let base = b.ins().stack_addr(ptr_ty, ss, 0);
            buf_slots.insert(name.clone(), (ss, sz, base));
        }

        let last_var = b.declare_var(types::I64);
        b.def_var(last_var, zero);

        let ret_blk = b.create_block();
        b.append_block_param(ret_blk, types::I64);

        let mut emitter = IoEmitter {
            b: &mut b,
            checked,
            vars: &vars,
            buf_slots: &buf_slots,
            last_var,
            fn_refs: &fn_refs,
            io_refs: &io_refs,
            const_tables,
            ptr_ty,
            ret_blk,
            loop_exits: Vec::new(),
            loop_conts: Vec::new(),
            non_neg_vars: HashSet::new(),
            arr_len_vars: HashMap::new(),
            proven_arr_bounds: HashSet::new(),
        };

        let terminated = match emitter.emit_stmts(&io_def.body) {
            Ok(t) => t,
            Err(e) => {
                *builder_ctx = FunctionBuilderContext::new();
                return Err(e);
            }
        };
        if !terminated {
            let ret_v = emitter.b.use_var(last_var);
            emitter.b.ins().jump(ret_blk, &[ret_v.into()]);
        }
        emitter.b.switch_to_block(ret_blk);
        emitter.b.seal_block(ret_blk);
        let rv = emitter.b.block_params(ret_blk)[0];
        emitter.b.ins().return_(&[rv]);
        b.finalize(module.target_config());
    }

    module
        .define_function(direct_id, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    module.clear_context(&mut ctx);

    // 2) Thin extern "C" fn(*const i64) -> i64 entry trampoline
    let mut wrap_sig = module.make_signature();
    wrap_sig.params.push(AbiParam::new(ptr_ty));
    wrap_sig.returns.push(AbiParam::new(types::I64));

    *fn_counter += 1;
    let wrap_sym = format!("uio_w_{}_{}", *fn_counter, io_def.name);
    let wrap_id = module
        .declare_function(&wrap_sym, Linkage::Local, &wrap_sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    ctx.func.signature = wrap_sig;
    let direct_ref = module.declare_func_in_func(direct_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);

        let args_ptr = b.block_params(entry)[0];
        let mut arg_vals = Vec::with_capacity(io_def.params.len());
        for i in 0..io_def.params.len() {
            let v = b
                .ins()
                .load(types::I64, MemFlagsData::trusted(), args_ptr, (i * 8) as i32);
            arg_vals.push(v);
        }
        let call = b.ins().call(direct_ref, &arg_vals);
        let res = b.inst_results(call)[0];
        b.ins().return_(&[res]);
        b.finalize(module.target_config());
    }

    module
        .define_function(wrap_id, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    module.clear_context(&mut ctx);
    Ok((direct_id, wrap_id))
}

pub(crate) fn stmt_list_mutates_var(stmts: &[IoStmt], target: &str) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => name == target,
        IoStmt::If {
            body, else_body, ..
        } => stmt_list_mutates_var(body, target) || stmt_list_mutates_var(else_body, target),
        IoStmt::While { body, .. } => stmt_list_mutates_var(body, target),
        IoStmt::ForRange { var, body, .. } => var == target || stmt_list_mutates_var(body, target),
        IoStmt::ForTbl { id_var, body, .. } => {
            id_var == target || stmt_list_mutates_var(body, target)
        }
        _ => false,
    })
}

struct IoEmitter<'a, 'b> {
    b: &'a mut FunctionBuilder<'b>,
    checked: &'a CheckedModule,
    vars: &'a HashMap<String, Variable>,
    buf_slots: &'a HashMap<String, (StackSlot, usize, ClVal)>,
    last_var: Variable,
    fn_refs: &'a HashMap<String, FuncRef>,
    io_refs: &'a HashMap<String, FuncRef>,
    const_tables: &'a HashMap<String, (*const i64, usize)>,
    ptr_ty: types::Type,
    ret_blk: Block,
    loop_exits: Vec<Block>,
    loop_conts: Vec<Block>,
    non_neg_vars: HashSet<String>,
    arr_len_vars: HashMap<String, String>,
    proven_arr_bounds: HashSet<(String, String)>,
}

impl<'a, 'b> IoEmitter<'a, 'b> {
    fn eval_arg(&mut self, arg: &IoArg) -> Result<ClVal, EvalError> {
        match arg {
            IoArg::Lit(v) => Ok(self.b.ins().iconst(types::I64, *v)),
            IoArg::Var(name) => {
                let &v = self
                    .vars
                    .get(name)
                    .ok_or_else(|| EvalError::Jit(format!("undefined io var `{name}`")))?;
                Ok(self.b.use_var(v))
            }
            IoArg::Str(_) => Err(EvalError::Jit("string arg unsupported in native io".into())),
        }
    }

    fn emit_zero_buf(&mut self, slot: StackSlot, size: usize) {
        let z64 = self.b.ins().iconst(types::I64, 0);
        let words = size / 8;
        let rem = size % 8;
        if words <= 32 {
            // Unrolled zero stores for small stack buffers (<= 256B): zero branches, and
            // Cranelift pairs adjacent stores into ARM64 `stp xzr, xzr` instructions!
            for w in 0..words {
                self.b.ins().stack_store(types::I64, z64, slot, (w * 8) as i32);
            }
        } else {
            let base = self.b.ins().stack_addr(self.ptr_ty, slot, 0);
            let iv = self.b.declare_var(types::I64);
            self.b.def_var(iv, z64);
            let unrolled_bytes = (words / 4) * 32;
            let limit = self.b.ins().iconst(types::I64, unrolled_bytes as i64);
            let hdr = self.b.create_block();
            let body = self.b.create_block();
            let exit = self.b.create_block();
            self.b.ins().jump(hdr, &[]);
            self.b.switch_to_block(hdr);
            let cur = self.b.use_var(iv);
            let c = self.b.ins().icmp(IntCC::SignedLessThan, cur, limit);
            self.b.ins().brif(c, body, &[], exit, &[]);
            self.b.switch_to_block(body);
            self.b.seal_block(body);
            let addr = self.b.ins().iadd(base, cur);
            self.b.ins().store(MemFlagsData::trusted(), z64, addr, 0);
            self.b.ins().store(MemFlagsData::trusted(), z64, addr, 8);
            self.b.ins().store(MemFlagsData::trusted(), z64, addr, 16);
            self.b.ins().store(MemFlagsData::trusted(), z64, addr, 24);
            let step = self.b.ins().iconst(types::I64, 32);
            let next = self.b.ins().iadd(cur, step);
            self.b.def_var(iv, next);
            self.b.ins().jump(hdr, &[]);
            self.b.seal_block(hdr);
            self.b.switch_to_block(exit);
            self.b.seal_block(exit);
            for w in (words / 4 * 4)..words {
                self.b.ins().stack_store(types::I64, z64, slot, (w * 8) as i32);
            }
        }
        if rem > 0 {
            let base = self.b.ins().stack_addr(self.ptr_ty, slot, 0);
            for r in 0..rem {
                let off = (words * 8 + r) as i32;
                self.b.ins().istore8(MemFlagsData::trusted(), z64, base, off);
            }
        }
    }

    /// Emits statements; returns `true` if the current block was terminated (e.g. via `break`).
    fn emit_stmts(&mut self, stmts: &[IoStmt]) -> Result<bool, EvalError> {
        for stmt in stmts {
            match stmt {
                IoStmt::Break => {
                    let exit = *self
                        .loop_exits
                        .last()
                        .ok_or_else(|| EvalError::Jit("break outside loop".into()))?;
                    self.b.ins().jump(exit, &[]);
                    return Ok(true);
                }
                IoStmt::Continue => {
                    let cont = *self
                        .loop_conts
                        .last()
                        .ok_or_else(|| EvalError::Jit("continue outside loop".into()))?;
                    self.b.ins().jump(cont, &[]);
                    return Ok(true);
                }
                IoStmt::Return { expr } => {
                    let val = match expr {
                        Some(e) => self.emit_expr(e)?,
                        None => self.b.ins().iconst(types::I64, 0),
                    };
                    self.b.ins().jump(self.ret_blk, &[val.into()]);
                    return Ok(true);
                }
                IoStmt::Exit { code } => {
                    let vc = self.eval_arg(code)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_proc_exit as *const () as usize,
                        &[vc],
                    );
                }
                IoStmt::Probe { .. } => {}
                IoStmt::Let {
                    name,
                    expr: IoExpr::BufAlloc { .. },
                } => {
                    let &(slot, size, _) = &self.buf_slots[name];
                    self.emit_zero_buf(slot, size);
                }
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    let val = self.emit_expr(expr)?;
                    let var = self.vars[name];
                    self.b.def_var(var, val);
                    self.b.def_var(self.last_var, val);
                    self.non_neg_vars.remove(name);
                    self.arr_len_vars.remove(name);
                    self.arr_len_vars.retain(|_, a| a != name);
                    if let IoExpr::ArrLen { arr: IoArg::Var(a) } = expr {
                        self.arr_len_vars.insert(name.clone(), a.clone());
                    }
                }
                IoStmt::Expr(expr) => {
                    let val = self.emit_expr(expr)?;
                    self.b.def_var(self.last_var, val);
                }
                IoStmt::BufSetI32 { buf, offset, val } => {
                    let IoArg::Var(bname) = buf else { unreachable!() };
                    let (slot, size, base) = self.buf_slots[bname];
                    let v = self.eval_arg(val)?;
                    if size >= 4 {
                        if let IoArg::Lit(c) = *offset {
                            if c >= 0 && (c as usize) <= size - 4 {
                                let addr = self.b.ins().stack_addr(self.ptr_ty, slot, c as i32);
                                self.b.ins().istore32(MemFlagsData::new().with_notrap(), v, addr, 0);
                            }
                        } else {
                            let off = self.eval_arg(offset)?;
                            let max_off = self.b.ins().iconst(types::I64, (size - 4) as i64);
                            // Single unsigned compare rejects negative offsets AND > size-4!
                            let ok = self
                                .b
                                .ins()
                                .icmp(IntCC::UnsignedLessThanOrEqual, off, max_off);
                            let store_blk = self.b.create_block();
                            let done_blk = self.b.create_block();
                            self.b.ins().brif(ok, store_blk, &[], done_blk, &[]);
                            self.b.switch_to_block(store_blk);
                            self.b.seal_block(store_blk);
                            let addr = self.b.ins().iadd(base, off);
                            self.b.ins().istore32(MemFlagsData::new().with_notrap(), v, addr, 0);
                            self.b.ins().jump(done_blk, &[]);
                            self.b.switch_to_block(done_blk);
                            self.b.seal_block(done_blk);
                        }
                    }
                }
                IoStmt::BufSetI64 { buf, offset, val } => {
                    let IoArg::Var(bname) = buf else { unreachable!() };
                    let (slot, size, base) = self.buf_slots[bname];
                    let v = self.eval_arg(val)?;
                    if size >= 8 {
                        if let IoArg::Lit(c) = *offset {
                            if c >= 0 && (c as usize) <= size - 8 {
                                self.b.ins().stack_store(types::I64, v, slot, c as i32);
                            }
                        } else {
                            let off = self.eval_arg(offset)?;
                            let max_off = self.b.ins().iconst(types::I64, (size - 8) as i64);
                            let ok = self
                                .b
                                .ins()
                                .icmp(IntCC::UnsignedLessThanOrEqual, off, max_off);
                            let store_blk = self.b.create_block();
                            let done_blk = self.b.create_block();
                            self.b.ins().brif(ok, store_blk, &[], done_blk, &[]);
                            self.b.switch_to_block(store_blk);
                            self.b.seal_block(store_blk);
                            let addr = self.b.ins().iadd(base, off);
                            self.b.ins().store(MemFlagsData::new().with_notrap(), v, addr, 0);
                            self.b.ins().jump(done_blk, &[]);
                            self.b.switch_to_block(done_blk);
                            self.b.seal_block(done_blk);
                        }
                    }
                }
                IoStmt::BufSetU8 { buf, offset, val } => {
                    let IoArg::Var(bname) = buf else { unreachable!() };
                    let (slot, size, base) = self.buf_slots[bname];
                    let v = self.eval_arg(val)?;
                    if size >= 1 {
                        if let IoArg::Lit(c) = *offset {
                            if c >= 0 && (c as usize) < size {
                                let addr = self.b.ins().stack_addr(self.ptr_ty, slot, c as i32);
                                self.b.ins().istore8(MemFlagsData::new().with_notrap(), v, addr, 0);
                            }
                        } else {
                            let off = self.eval_arg(offset)?;
                            let lim = self.b.ins().iconst(types::I64, size as i64);
                            let ok = self.b.ins().icmp(IntCC::UnsignedLessThan, off, lim);
                            let store_blk = self.b.create_block();
                            let done_blk = self.b.create_block();
                            self.b.ins().brif(ok, store_blk, &[], done_blk, &[]);
                            self.b.switch_to_block(store_blk);
                            self.b.seal_block(store_blk);
                            let addr = self.b.ins().iadd(base, off);
                            self.b.ins().istore8(MemFlagsData::new().with_notrap(), v, addr, 0);
                            self.b.ins().jump(done_blk, &[]);
                            self.b.switch_to_block(done_blk);
                            self.b.seal_block(done_blk);
                        }
                    }
                }
                IoStmt::PtrWriteU8 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 1)?;
                }
                IoStmt::PtrWriteU16 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 2)?;
                }
                IoStmt::PtrWriteI32 { ptr, offset, val }
                | IoStmt::PtrWriteU32 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 4)?;
                }
                IoStmt::PtrWriteI64 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 8)?;
                }
                IoStmt::AtomicStoreI64 { ptr, offset, val } => {
                    let vp = self.eval_arg(ptr)?;
                    let vo = self.eval_arg(offset)?;
                    let vv = self.eval_arg(val)?;
                    emit_atomic_store_i64(self.b, vp, vo, vv);
                }
                IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                    let vp = self.eval_arg(ptr)?;
                    let vo = self.eval_arg(offset)?;
                    let vv = self.eval_arg(val)?;
                    emit_atomic_store_u32(self.b, vp, vo, vv);
                }
                IoStmt::AtomicFence => {
                    emit_atomic_fence(self.b);
                }
                IoStmt::ArrSet {
                    arr,
                    idx,
                    val,
                    elem_size,
                } => {
                    let va = self.eval_arg(arr)?;
                    let vi = self.eval_arg(idx)?;
                    let vv = self.eval_arg(val)?;
                    if let (IoArg::Var(a), IoArg::Var(i)) = (arr, idx)
                        && self.proven_arr_bounds.contains(&(a.clone(), i.clone()))
                    {
                        emit_arr_set_unchecked(self.b, va, vi, vv, *elem_size);
                    } else {
                        emit_arr_set(self.b, va, vi, vv, *elem_size);
                    }
                }
                IoStmt::MemCopy { dst, src, len } => {
                    let vd = self.eval_arg(dst)?;
                    let vs = self.eval_arg(src)?;
                    let vl = self.eval_arg(len)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_mem_copy as *const () as usize,
                        &[vd, vs, vl],
                    );
                }
                IoStmt::MemSet { dst, byte, len } => {
                    let vd = self.eval_arg(dst)?;
                    let vb = self.eval_arg(byte)?;
                    let vl = self.eval_arg(len)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_mem_set as *const () as usize,
                        &[vd, vb, vl],
                    );
                }
                IoStmt::BytesPush { buf, ptr, len } => {
                    let vb = self.eval_arg(buf)?;
                    let vp = self.eval_arg(ptr)?;
                    let vl = self.eval_arg(len)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_bytes_push as *const () as usize,
                        &[vb, vp, vl],
                    );
                }
                IoStmt::BytesPushU8 { buf, byte } => {
                    let vb = self.eval_arg(buf)?;
                    let vc = self.eval_arg(byte)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_bytes_push_u8 as *const () as usize,
                        &[vb, vc],
                    );
                }
                IoStmt::BytesPushI64 { buf, val } => {
                    let vb = self.eval_arg(buf)?;
                    let vv = self.eval_arg(val)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_bytes_push_i64 as *const () as usize,
                        &[vb, vv],
                    );
                }
                IoStmt::BytesClear { buf } => {
                    let vb = self.eval_arg(buf)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_bytes_clear as *const () as usize,
                        &[vb],
                    );
                }
                IoStmt::BytesSet { buf, idx, byte } => {
                    let vb = self.eval_arg(buf)?;
                    let vi = self.eval_arg(idx)?;
                    let vc = self.eval_arg(byte)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_bytes_set as *const () as usize,
                        &[vb, vi, vc],
                    );
                }
                IoStmt::MapSet {
                    map,
                    kptr,
                    klen,
                    vptr,
                    vlen,
                } => {
                    let vm = self.eval_arg(map)?;
                    let vkp = self.eval_arg(kptr)?;
                    let vkl = self.eval_arg(klen)?;
                    let vvp = self.eval_arg(vptr)?;
                    let vvl = self.eval_arg(vlen)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_map_set as *const () as usize,
                        &[vm, vkp, vkl, vvp, vvl],
                    );
                }
                IoStmt::MapSetI64 {
                    map,
                    kptr,
                    klen,
                    val,
                } => {
                    let vm = self.eval_arg(map)?;
                    let vkp = self.eval_arg(kptr)?;
                    let vkl = self.eval_arg(klen)?;
                    let vv = self.eval_arg(val)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_map_set_i64 as *const () as usize,
                        &[vm, vkp, vkl, vv],
                    );
                }
                IoStmt::MapClear { map } => {
                    let vm = self.eval_arg(map)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_map_clear as *const () as usize,
                        &[vm],
                    );
                }
                IoStmt::MapSort { map, mode } => {
                    let vm = self.eval_arg(map)?;
                    let vmode = self.eval_arg(mode)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_map_sort as *const () as usize,
                        &[vm, vmode],
                    );
                }
                IoStmt::VecPush { vec, val } => {
                    let vv = self.eval_arg(vec)?;
                    let vx = self.eval_arg(val)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_vec_push as *const () as usize,
                        &[vv, vx],
                    );
                }
                IoStmt::VecSet { vec, idx, val } => {
                    let vv = self.eval_arg(vec)?;
                    let vi = self.eval_arg(idx)?;
                    let vx = self.eval_arg(val)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_vec_set as *const () as usize,
                        &[vv, vi, vx],
                    );
                }
                IoStmt::VecClear { vec } => {
                    let vv = self.eval_arg(vec)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_vec_clear as *const () as usize,
                        &[vv],
                    );
                }
                IoStmt::VecTrunc { vec, new_len } => {
                    let vv = self.eval_arg(vec)?;
                    let vn = self.eval_arg(new_len)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_vec_trunc as *const () as usize,
                        &[vv, vn],
                    );
                }
                IoStmt::VecSort { vec } => {
                    let vv = self.eval_arg(vec)?;
                    let _ = emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        ultra_vec_sort as *const () as usize,
                        &[vv],
                    );
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    let c = self.eval_arg(cond)?;
                    let zero = self.b.ins().iconst(types::I64, 0);
                    let nz = self.b.ins().icmp(IntCC::NotEqual, c, zero);
                    let then_blk = self.b.create_block();
                    let else_blk = self.b.create_block();
                    let merge_blk = self.b.create_block();
                    self.b.ins().brif(nz, then_blk, &[], else_blk, &[]);

                    self.b.switch_to_block(then_blk);
                    self.b.seal_block(then_blk);
                    let term_then = self.emit_stmts(body)?;
                    if !term_then {
                        self.b.ins().jump(merge_blk, &[]);
                    }

                    self.b.switch_to_block(else_blk);
                    self.b.seal_block(else_blk);
                    let term_else = self.emit_stmts(else_body)?;
                    if !term_else {
                        self.b.ins().jump(merge_blk, &[]);
                    }

                    self.b.switch_to_block(merge_blk);
                    self.b.seal_block(merge_blk);
                    if term_then && term_else {
                        return Ok(true);
                    }
                }
                IoStmt::While { cond, body } => {
                    let header_blk = self.b.create_block();
                    let body_blk = self.b.create_block();
                    let exit_blk = self.b.create_block();

                    self.b.ins().jump(header_blk, &[]);
                    self.b.switch_to_block(header_blk);
                    let c = self.eval_arg(cond)?;
                    let zero = self.b.ins().iconst(types::I64, 0);
                    let nz = self.b.ins().icmp(IntCC::NotEqual, c, zero);
                    self.b.ins().brif(nz, body_blk, &[], exit_blk, &[]);

                    self.b.switch_to_block(body_blk);
                    self.b.seal_block(body_blk);
                    self.loop_exits.push(exit_blk);
                    self.loop_conts.push(header_blk);
                    let term = self.emit_stmts(body)?;
                    self.loop_conts.pop();
                    self.loop_exits.pop();
                    if !term {
                        self.b.ins().jump(header_blk, &[]);
                    }

                    self.b.seal_block(header_blk);
                    self.b.switch_to_block(exit_blk);
                    self.b.seal_block(exit_blk);
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    let sv = self.eval_arg(start)?;
                    let ev = self.eval_arg(end)?;
                    let iv = self.vars[var];
                    self.b.def_var(iv, sv);

                    let header_blk = self.b.create_block();
                    let body_blk = self.b.create_block();
                    let step_blk = self.b.create_block();
                    let exit_blk = self.b.create_block();

                    self.b.ins().jump(header_blk, &[]);
                    self.b.switch_to_block(header_blk);
                    let cur = self.b.use_var(iv);
                    let cond = self.b.ins().icmp(IntCC::SignedLessThan, cur, ev);
                    self.b.ins().brif(cond, body_blk, &[], exit_blk, &[]);

                    self.b.switch_to_block(body_blk);
                    self.b.seal_block(body_blk);
                    let inserted_non_neg = matches!(start, IoArg::Lit(s) if *s >= 0)
                        && !stmt_list_mutates_var(body, var)
                        && self.non_neg_vars.insert(var.clone());
                    let proven_pair = if matches!(start, IoArg::Lit(0))
                        && !stmt_list_mutates_var(body, var)
                        && let IoArg::Var(end_var) = end
                        && let Some(arr_var) = self.arr_len_vars.get(end_var).cloned()
                        && !stmt_list_mutates_var(body, &arr_var)
                        && self.proven_arr_bounds.insert((arr_var.clone(), var.clone()))
                    {
                        Some((arr_var, var.clone()))
                    } else {
                        None
                    };
                    self.loop_exits.push(exit_blk);
                    self.loop_conts.push(step_blk);
                    let term = self.emit_stmts(body)?;
                    self.loop_conts.pop();
                    self.loop_exits.pop();
                    if let Some(pair) = proven_pair {
                        self.proven_arr_bounds.remove(&pair);
                    }
                    if inserted_non_neg {
                        self.non_neg_vars.remove(var);
                    }
                    if !term {
                        self.b.ins().jump(step_blk, &[]);
                    }

                    self.b.switch_to_block(step_blk);
                    self.b.seal_block(step_blk);
                    let cur2 = self.b.use_var(iv);
                    let one = self.b.ins().iconst(types::I64, 1);
                    let next = self.b.ins().iadd(cur2, one);
                    self.b.def_var(iv, next);
                    self.b.ins().jump(header_blk, &[]);

                    self.b.seal_block(header_blk);
                    self.b.switch_to_block(exit_blk);
                    self.b.seal_block(exit_blk);
                }
                _ => unreachable!("is_io_native_eligible checked"),
            }
        }
        Ok(false)
    }

    fn emit_expr(&mut self, expr: &IoExpr) -> Result<ClVal, EvalError> {
        match expr {
            IoExpr::Val(a) => self.eval_arg(a),
            IoExpr::Bin { op, a, b } => {
                let x = self.eval_arg(a)?;
                let y = self.eval_arg(b)?;
                Ok(emit_cl_bin(self.b, *op, x, y))
            }
            IoExpr::Un { op, a } => {
                let x = self.eval_arg(a)?;
                Ok(emit_cl_un(self.b, *op, x))
            }
            IoExpr::Sel { cond, t, f } => {
                let c = self.eval_arg(cond)?;
                let tv = self.eval_arg(t)?;
                let fv = self.eval_arg(f)?;
                let zero = self.b.ins().iconst(types::I64, 0);
                let nz = self.b.ins().icmp(IntCC::NotEqual, c, zero);
                Ok(self.b.ins().select(nz, tv, fv))
            }
            IoExpr::BufGetU32 { buf, offset } => {
                let IoArg::Var(bname) = buf else { unreachable!() };
                let (slot, size, base) = self.buf_slots[bname];
                if size < 4 {
                    return Ok(self.b.ins().iconst(types::I64, 0));
                }
                if let IoArg::Lit(c) = *offset {
                    if c >= 0 && (c as usize) <= size - 4 {
                        let addr = self.b.ins().stack_addr(self.ptr_ty, slot, c as i32);
                        return Ok(self.b.ins().uload32(MemFlagsData::new().with_notrap(), addr, 0));
                    }
                    return Ok(self.b.ins().iconst(types::I64, 0));
                }
                let off = self.eval_arg(offset)?;
                let z = self.b.ins().iconst(types::I64, 0);
                let max_off = self.b.ins().iconst(types::I64, (size - 4) as i64);
                let ok = self
                    .b
                    .ins()
                    .icmp(IntCC::UnsignedLessThanOrEqual, off, max_off);
                let load_blk = self.b.create_block();
                let merge_blk = self.b.create_block();
                self.b.append_block_param(merge_blk, types::I64);
                self.b.ins().brif(ok, load_blk, &[], merge_blk, &[z.into()]);
                self.b.switch_to_block(load_blk);
                self.b.seal_block(load_blk);
                let addr = self.b.ins().iadd(base, off);
                let v = self.b.ins().uload32(MemFlagsData::new().with_notrap(), addr, 0);
                self.b.ins().jump(merge_blk, &[v.into()]);
                self.b.switch_to_block(merge_blk);
                self.b.seal_block(merge_blk);
                Ok(self.b.block_params(merge_blk)[0])
            }
            IoExpr::BufGetI64 { buf, offset } => {
                let IoArg::Var(bname) = buf else { unreachable!() };
                let (slot, size, base) = self.buf_slots[bname];
                if size < 8 {
                    return Ok(self.b.ins().iconst(types::I64, 0));
                }
                if let IoArg::Lit(c) = *offset {
                    if c >= 0 && (c as usize) <= size - 8 {
                        return Ok(self.b.ins().stack_load(self.ptr_ty, types::I64, slot, c as i32));
                    }
                    return Ok(self.b.ins().iconst(types::I64, 0));
                }
                let off = self.eval_arg(offset)?;
                let z = self.b.ins().iconst(types::I64, 0);
                let max_off = self.b.ins().iconst(types::I64, (size - 8) as i64);
                let ok = self
                    .b
                    .ins()
                    .icmp(IntCC::UnsignedLessThanOrEqual, off, max_off);
                let load_blk = self.b.create_block();
                let merge_blk = self.b.create_block();
                self.b.append_block_param(merge_blk, types::I64);
                self.b.ins().brif(ok, load_blk, &[], merge_blk, &[z.into()]);
                self.b.switch_to_block(load_blk);
                self.b.seal_block(load_blk);
                let addr = self.b.ins().iadd(base, off);
                let v = self.b.ins().load(types::I64, MemFlagsData::new().with_notrap(), addr, 0);
                self.b.ins().jump(merge_blk, &[v.into()]);
                self.b.switch_to_block(merge_blk);
                self.b.seal_block(merge_blk);
                Ok(self.b.block_params(merge_blk)[0])
            }
            IoExpr::BufGetU8 { buf, offset } => {
                let IoArg::Var(bname) = buf else { unreachable!() };
                let (slot, size, base) = self.buf_slots[bname];
                if size < 1 {
                    return Ok(self.b.ins().iconst(types::I64, 0));
                }
                if let IoArg::Lit(c) = *offset {
                    if c >= 0 && (c as usize) < size {
                        let addr = self.b.ins().stack_addr(self.ptr_ty, slot, c as i32);
                        return Ok(self.b.ins().uload8(types::I64, MemFlagsData::new().with_notrap(), addr, 0));
                    }
                    return Ok(self.b.ins().iconst(types::I64, 0));
                }
                let off = self.eval_arg(offset)?;
                let z = self.b.ins().iconst(types::I64, 0);
                let lim = self.b.ins().iconst(types::I64, size as i64);
                let ok = self.b.ins().icmp(IntCC::UnsignedLessThan, off, lim);
                let load_blk = self.b.create_block();
                let merge_blk = self.b.create_block();
                self.b.append_block_param(merge_blk, types::I64);
                self.b.ins().brif(ok, load_blk, &[], merge_blk, &[z.into()]);
                self.b.switch_to_block(load_blk);
                self.b.seal_block(load_blk);
                let addr = self.b.ins().iadd(base, off);
                let v = self.b.ins().uload8(types::I64, MemFlagsData::new().with_notrap(), addr, 0);
                self.b.ins().jump(merge_blk, &[v.into()]);
                self.b.switch_to_block(merge_blk);
                self.b.seal_block(merge_blk);
                Ok(self.b.block_params(merge_blk)[0])
            }
            IoExpr::PtrReadU8 { ptr, offset } => self.emit_ptr_read(ptr, offset, 1, true),
            IoExpr::PtrReadU16 { ptr, offset } => self.emit_ptr_read(ptr, offset, 2, true),
            IoExpr::PtrReadI32 { ptr, offset } => self.emit_ptr_read(ptr, offset, 4, false),
            IoExpr::PtrReadU32 { ptr, offset } => self.emit_ptr_read(ptr, offset, 4, true),
            IoExpr::PtrReadI64 { ptr, offset } => self.emit_ptr_read(ptr, offset, 8, false),
            IoExpr::AtomicLoadI64 { ptr, offset } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                Ok(emit_atomic_load_i64(self.b, vp, vo))
            }
            IoExpr::AtomicLoadU32 { ptr, offset } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                Ok(emit_atomic_load_u32(self.b, vp, vo))
            }
            IoExpr::AtomicCasI64 {
                ptr,
                offset,
                expected,
                desired,
            } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                let ve = self.eval_arg(expected)?;
                let vd = self.eval_arg(desired)?;
                Ok(emit_atomic_cas_i64(self.b, vp, vo, ve, vd))
            }
            IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                let vd = self.eval_arg(delta)?;
                Ok(emit_atomic_fetch_add_i64(self.b, vp, vo, vd))
            }
            IoExpr::ThreadJoin { tid } => {
                let vt = self.eval_arg(tid)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_thread_join as *const () as usize,
                    &[vt],
                ))
            }
            IoExpr::CpuCount => Ok(emit_intrinsic_call(
                self.b,
                self.ptr_ty,
                ultra_cpu_count as *const () as usize,
                &[],
            )),
            IoExpr::FnCall { func, args } => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval_arg(a)?);
                }
                if let Some(cf) = self.checked.get_fn(func)
                    && is_inlinable_scalar(cf)
                {
                    return Ok(emit_scalar_fn_inline(
                        self.b,
                        cf,
                        &vals,
                        self.checked,
                        self.fn_refs,
                        0,
                    ));
                }
                let fref = self.fn_refs[func];
                let inst = self.b.ins().call(fref, &vals);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::IoCall { func, args } => {
                let fref = self.io_refs[func];
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval_arg(a)?);
                }
                let inst = self.b.ins().call(fref, &vals);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ConstGet { name, idx } => {
                let iv = self.eval_arg(idx)?;
                let (ptr, len) = self.const_tables[name];
                Ok(emit_const_get(self.b, self.ptr_ty, ptr, len, iv))
            }
            IoExpr::ConstLen { name } => {
                let (_, len) = self.const_tables[name];
                Ok(self.b.ins().iconst(types::I64, len as i64))
            }
            IoExpr::MemEq { a, b, len } => {
                let va = self.eval_arg(a)?;
                let vb = self.eval_arg(b)?;
                let vl = self.eval_arg(len)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_eq as *const () as usize,
                    &[va, vb, vl],
                ))
            }
            IoExpr::MemFind {
                hay,
                hlen,
                needle,
                nlen,
            } => {
                let vh = self.eval_arg(hay)?;
                let vhl = self.eval_arg(hlen)?;
                let vn = self.eval_arg(needle)?;
                let vnl = self.eval_arg(nlen)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_find as *const () as usize,
                    &[vh, vhl, vn, vnl],
                ))
            }
            IoExpr::FmtI64 { val, dst, cap } => {
                let vv = self.eval_arg(val)?;
                let vd = self.eval_arg(dst)?;
                let vc = self.eval_arg(cap)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_fmt_i64 as *const () as usize,
                    &[vv, vd, vc],
                ))
            }
            IoExpr::ParseI64 { ptr, len } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_parse_i64 as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::MemFindU8 { ptr, len, byte } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vb = self.eval_arg(byte)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_find_u8 as *const () as usize,
                    &[vp, vl, vb],
                ))
            }
            IoExpr::MemCountU8 { ptr, len, byte } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vb = self.eval_arg(byte)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_count_u8 as *const () as usize,
                    &[vp, vl, vb],
                ))
            }
            IoExpr::MemCountClass { ptr, len, lut } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let (lut_ptr, _) = self.const_tables[lut];
                let vlp = self.b.ins().iconst(types::I64, lut_ptr as usize as i64);
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_count_class as *const () as usize,
                    &[vp, vl, vlp],
                ))
            }
            IoExpr::MemCountRuns {
                ptr,
                len,
                lut,
                init_in,
            } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let (lut_ptr, _) = self.const_tables[lut];
                let vlp = self.b.ins().iconst(types::I64, lut_ptr as usize as i64);
                let vin = self.eval_arg(init_in)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_count_runs as *const () as usize,
                    &[vp, vl, vlp, vin],
                ))
            }
            IoExpr::ArrGet {
                arr,
                idx,
                elem_size,
            } => {
                let va = self.eval_arg(arr)?;
                let vi = self.eval_arg(idx)?;
                if let (IoArg::Var(a), IoArg::Var(i)) = (arr, idx)
                    && self.proven_arr_bounds.contains(&(a.clone(), i.clone()))
                {
                    Ok(emit_arr_get_unchecked(self.b, va, vi, *elem_size))
                } else {
                    Ok(emit_arr_get(self.b, va, vi, *elem_size))
                }
            }
            IoExpr::ArrLen { arr } => {
                let va = self.eval_arg(arr)?;
                Ok(emit_arr_len(self.b, va))
            }
            IoExpr::MemFindClass { ptr, len, lut } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let (lut_ptr, _) = self.const_tables[lut];
                let vlp = self.b.ins().iconst(types::I64, lut_ptr as usize as i64);
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_find_class as *const () as usize,
                    &[vp, vl, vlp],
                ))
            }
            IoExpr::MemHash { ptr, len } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_hash as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::MemCrc32 { ptr, len, seed } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vs = self.eval_arg(seed)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_crc32 as *const () as usize,
                    &[vp, vl, vs],
                ))
            }
            IoExpr::BytesPtr { buf } => {
                let vb = self.eval_arg(buf)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_bytes_ptr as *const () as usize,
                    &[vb],
                ))
            }
            IoExpr::BytesLen { buf } => {
                let vb = self.eval_arg(buf)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_bytes_len as *const () as usize,
                    &[vb],
                ))
            }
            IoExpr::BytesGet { buf, idx } => {
                let vb = self.eval_arg(buf)?;
                let vi = self.eval_arg(idx)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_bytes_get as *const () as usize,
                    &[vb, vi],
                ))
            }
            IoExpr::MapGetPtr { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_get_ptr as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapGetLen { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_get_len as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapGetI64 {
                map,
                kptr,
                klen,
                default,
            } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                let vd = self.eval_arg(default)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_get_i64 as *const () as usize,
                    &[vm, vkp, vkl, vd],
                ))
            }
            IoExpr::MapHas { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_has as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapDel { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_del as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapAddI64 {
                map,
                kptr,
                klen,
                delta,
            } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                let vd = self.eval_arg(delta)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_add_i64 as *const () as usize,
                    &[vm, vkp, vkl, vd],
                ))
            }
            IoExpr::MapLen { map } => {
                let vm = self.eval_arg(map)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_len as *const () as usize,
                    &[vm],
                ))
            }
            IoExpr::MapKeyPtr { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_key_ptr as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapKeyLen { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_key_len as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapValPtr { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_val_ptr as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapValLen { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_val_len as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapValI64 { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_map_val_i64 as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MemCmp { a, alen, b, blen } => {
                let va = self.eval_arg(a)?;
                let val = self.eval_arg(alen)?;
                let vb = self.eval_arg(b)?;
                let vbl = self.eval_arg(blen)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_cmp as *const () as usize,
                    &[va, val, vb, vbl],
                ))
            }
            IoExpr::MemCmpCi { a, alen, b, blen } => {
                let va = self.eval_arg(a)?;
                let val = self.eval_arg(alen)?;
                let vb = self.eval_arg(b)?;
                let vbl = self.eval_arg(blen)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_mem_cmp_ci as *const () as usize,
                    &[va, val, vb, vbl],
                ))
            }
            IoExpr::VecGet { vec, idx } => {
                let vv = self.eval_arg(vec)?;
                let vi = self.eval_arg(idx)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_vec_get as *const () as usize,
                    &[vv, vi],
                ))
            }
            IoExpr::VecPop { vec } => {
                let vv = self.eval_arg(vec)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_vec_pop as *const () as usize,
                    &[vv],
                ))
            }
            IoExpr::VecLen { vec } => {
                let vv = self.eval_arg(vec)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_vec_len as *const () as usize,
                    &[vv],
                ))
            }
            IoExpr::VecPtr { vec } => {
                let vv = self.eval_arg(vec)?;
                Ok(emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    ultra_vec_ptr as *const () as usize,
                    &[vv],
                ))
            }
            _ => unreachable!("is_io_native_eligible checked"),
        }
    }

    fn emit_ptr_read(
        &mut self,
        ptr: &IoArg,
        offset: &IoArg,
        width: u8,
        unsigned: bool,
    ) -> Result<ClVal, EvalError> {
        let p = self.eval_arg(ptr)?;
        let off = self.eval_arg(offset)?;
        let zero = self.b.ins().iconst(types::I64, 0);
        let p_ok = self.b.ins().icmp(IntCC::NotEqual, p, zero);
        let off_known_non_neg = match offset {
            IoArg::Lit(c) => *c >= 0,
            IoArg::Var(v) => self.non_neg_vars.contains(v),
            IoArg::Str(_) => false,
        };
        let ok = if off_known_non_neg {
            p_ok
        } else {
            let off_ok = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, off, zero);
            self.b.ins().band(p_ok, off_ok)
        };

        let load_blk = self.b.create_block();
        let merge_blk = self.b.create_block();
        self.b.append_block_param(merge_blk, types::I64);
        self.b
            .ins()
            .brif(ok, load_blk, &[], merge_blk, &[zero.into()]);

        self.b.switch_to_block(load_blk);
        self.b.seal_block(load_blk);
        let addr_i64 = self.b.ins().iadd(p, off);
        let addr = if self.ptr_ty == types::I64 {
            addr_i64
        } else {
            self.b.ins().ireduce(self.ptr_ty, addr_i64)
        };
        let val = match (width, unsigned) {
            (1, _) => self.b.ins().uload8(types::I64, MemFlagsData::new(), addr, 0),
            (2, _) => self.b.ins().uload16(types::I64, MemFlagsData::new(), addr, 0),
            (4, false) => self.b.ins().sload32(MemFlagsData::new(), addr, 0),
            (4, true) => self.b.ins().uload32(MemFlagsData::new(), addr, 0),
            (8, _) => self.b.ins().load(types::I64, MemFlagsData::new(), addr, 0),
            _ => unreachable!(),
        };
        self.b.ins().jump(merge_blk, &[val.into()]);

        self.b.switch_to_block(merge_blk);
        self.b.seal_block(merge_blk);
        Ok(self.b.block_params(merge_blk)[0])
    }

    fn emit_ptr_write(
        &mut self,
        ptr: &IoArg,
        offset: &IoArg,
        val: &IoArg,
        width: u8,
    ) -> Result<(), EvalError> {
        let p = self.eval_arg(ptr)?;
        let off = self.eval_arg(offset)?;
        let v = self.eval_arg(val)?;
        let zero = self.b.ins().iconst(types::I64, 0);
        let p_ok = self.b.ins().icmp(IntCC::NotEqual, p, zero);
        let off_known_non_neg = match offset {
            IoArg::Lit(c) => *c >= 0,
            IoArg::Var(name) => self.non_neg_vars.contains(name),
            IoArg::Str(_) => false,
        };
        let ok = if off_known_non_neg {
            p_ok
        } else {
            let off_ok = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, off, zero);
            self.b.ins().band(p_ok, off_ok)
        };

        let store_blk = self.b.create_block();
        let done_blk = self.b.create_block();
        self.b.ins().brif(ok, store_blk, &[], done_blk, &[]);
        self.b.switch_to_block(store_blk);
        self.b.seal_block(store_blk);
        let addr_i64 = self.b.ins().iadd(p, off);
        let addr = if self.ptr_ty == types::I64 {
            addr_i64
        } else {
            self.b.ins().ireduce(self.ptr_ty, addr_i64)
        };
        match width {
            1 => {
                self.b.ins().istore8(MemFlagsData::new(), v, addr, 0);
            }
            2 => {
                self.b.ins().istore16(MemFlagsData::new(), v, addr, 0);
            }
            4 => {
                self.b.ins().istore32(MemFlagsData::new(), v, addr, 0);
            }
            8 => {
                self.b.ins().store(MemFlagsData::new(), v, addr, 0);
            }
            _ => unreachable!(),
        }
        self.b.ins().jump(done_blk, &[]);
        self.b.switch_to_block(done_blk);
        self.b.seal_block(done_blk);
        Ok(())
    }
}
