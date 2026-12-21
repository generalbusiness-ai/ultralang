# RFD0018 - Hardware Atomics & OS Threads

- Feature Name: `threads-and-atomics`
- Status: Implemented
- Author: `threads-atomics`
- Start Date: `2026-12-21`
- Extends: `RFD0001` (`ultralang-architecture`), `RFD0004` (`std-self-hosting-compiler`), `RFD0006` (`stackless-fibers-and-actors`), `RFD0007` (`typed-actor-protocols`), `RFD0008` (`any-to-any-cross-compilation`)
- Foundation For: `RFD0019` (`multithreaded-by-default-ultra-otp-actors`)

## Summary

UltraLang achieves high single-core throughput via stackless fibers (`RFD0006`), typed actor protocols (`RFD0007`), and zero-`cc` native compilation (`RFD0008`), but previously lacked first-class hardware memory-ordering primitives and real OS thread parallelism.

**RFD0018** adds **7 hardware atomic IR opcodes** and **3 OS threading builtins** across the Rust Cranelift JIT, Cranelift AOT, `ultra-rt` VM, and self-hosted `lib/compiler/` backends, with:

1. **Zero `STATIC_RT_C` Additions:** `STATIC_RT_C` remains strictly frozen (0 bytes added). Atomics lower directly to Cranelift atomic IR ops and native hardware ISA instructions; OS threads use direct pthread/kernel-syscall trampolines.
2. **Collision-Free Slot Coordination:** Hardware atomics consume **zero builtin slots** (dedicated IR opcodes `48..54`, plus `OP_FN_ADDR = 55`). OS thread builtins occupy non-overlapping IDs `117..119` (`native rid 100..102`, native table capacity `>= 103`, avoiding `110..116` / `native 93..99`).
3. **ARMv8.0 Portable Atomics:** ARM64 lowering emits universal ARMv8.0 `ldar`, `stlr`, `ldaxr`/`stlxr`/`clrex` loops, and `dmb ish` — running on every ARM64 CPU (not LSE-only cores).
4. **Isolated Per-Thread Runtime Context:** Spawned OS threads receive a dedicated thread-local runtime context (`x28` bump slab on ARM64, `r15` bump slab on x86-64, isolated `IoRt` in JIT/VM), preventing cross-thread corruption of the parent's allocator while sharing raw memory pointers at full hardware speed.
5. **Bootstrap Seed Purity:** The old-seed bootstrap producer graph (`examples/ultrac`, `lib/`) contains zero literal calls to new ops, preserving clean `S0 -> S1 -> S2 == S3` self-hosting cutover.

---

## 1. Language Surface: Syntax, Types, and Semantics

All 10 operations are valid inside `io` and `fiber` bodies (pure `fn` and `tx` remain strictly deterministic, side-effect-free/transactional, and exhaustively checkable by Spock).

### 1.1 Hardware Atomics (7 IR Opcodes — Zero Builtin Slots)

| Operation | Surface Syntax | Result Type | Memory Ordering | Exact Semantics |
|---|---|---|---|---|
| **64-bit Atomic Load** | `atomic_load_i64 <ptr> <off>` | `i64` | `SeqCst` (acquire on load) | Atomically loads a 64-bit signed integer from `addr = ptr + off`. |
| **64-bit Atomic Store** | `atomic_store_i64 <ptr> <off> <val>` | statement (void) | `SeqCst` (release on store) | Atomically stores `val: i64` to `addr = ptr + off`. |
| **64-bit Atomic CAS** | `atomic_cas_i64 <ptr> <off> <expected> <desired>` | `i64` | `SeqCst` | Atomically compares `*(i64*)(ptr + off)` with `expected`; if equal, writes `desired`. **Always returns the PREVIOUS `i64` value** stored at `addr` (standard Rust/C11/LLVM/Cranelift `atomic_cas` semantics; caller checks `prev == expected` for success). |
| **64-bit Atomic Fetch-Add** | `atomic_fetch_add_i64 <ptr> <off> <delta>` | `i64` | `SeqCst` | Atomically adds `delta` (wrapping 64-bit two's complement) to `*(i64*)(ptr + off)` and **returns the PREVIOUS `i64` value**. |
| **32-bit Atomic Load** | `atomic_load_u32 <ptr> <off>` | `i64` | `SeqCst` (acquire on load) | Atomically loads an unsigned 32-bit integer from `addr = ptr + off` and zero-extends to `i64` (`0..=4294967295`). |
| **32-bit Atomic Store** | `atomic_store_u32 <ptr> <off> <val>` | statement (void) | `SeqCst` (release on store) | Atomically stores `(val & 0xFFFF_FFFF) as u32` to `addr = ptr + off`. |
| **Full Memory Fence** | `atomic_fence` | statement (void) | `SeqCst` | Full sequentially consistent hardware memory barrier (`dmb ish` on ARM64, `mfence` on x86-64, `fence rw, rw` on RISC-V 64). |

**Alignment & Pointer Contract:**
- `addr = ptr + off` MUST point to valid, non-null memory shared between threads (e.g., `buf_alloc`, `array i64 N`, `alloc Struct`, or `mmap`).
- 64-bit atomics (`*_i64`) MUST be 8-byte aligned (`(addr & 7) == 0`).
- 32-bit atomics (`*_u32`) MUST be 4-byte aligned (`(addr & 3) == 0`).
- In Rust VM (`ultra-rt`) and checked modes, null or misaligned pointers fail cleanly rather than invoking Rust undefined behavior.
- Note: `atomic_cas_i64` and `atomic_fetch_add_i64` may be used either as expressions (`prev = atomic_fetch_add_i64 p 0 1`) or as standalone statements (ignoring the returned previous value).

### 1.2 OS Threads (3 Builtins — IDs `117..119`, Native `rid 100..102`)

| Operation | Surface Syntax | Result Type | Exact Semantics |
|---|---|---|---|
| **Spawn OS Thread** | `thread_spawn <io_fn> <arg_i64>` | `i64` | Spawns a real OS thread running compiled `io` routine `io_fn(arg: i64) -> i64`. `<io_fn>` is a statically resolved `io` function identifier taking exactly 1 `i64` parameter. Returns an opaque **positive thread handle (`> 0`)** on success, or **`0`** on error (thread limit reached, OS error, or unsupported single-threaded target). |
| **Join OS Thread** | `thread_join <tid>` | `i64` | Blocks until thread `<tid>` terminates, reclaims its per-thread resources, and returns the thread's `i64` return value. **Safely rejects invalid (`<= 0`, unknown) and double-join handles by returning `-1`** with zero UB, zero UAF, and zero crashes (generation-tagged atomic slot state). |
| **Hardware CPU Count** | `cpu_count` | `i64` | Returns the logical hardware CPU count available to the process (`>= 1`). Always returns `1` on single-threaded targets (WASM/WASI). |

**Static Checking (`ultra-check` & Self-Hosted `ir.ultra`):**
- `thread_spawn <io_fn> <arg>`: `<io_fn>` MUST resolve to a defined `io` routine (not `fn`, not `tx`, not undefined) with arity `== 1`, and `<arg>` must be a valid `i64` expression.
- Module visibility (`_private`, `export`, `use ... as alias`) and whole-program DCE (`ultra_opt_dce`) track `<io_fn>` as a live root callee whenever referenced by `thread_spawn`.

---

## 2. Thread-Safety Boundary & Unsupported Targets

### 2.1 Explicit Thread-Safety Boundary

Spawned OS threads **MAY** safely execute:
- Arbitrary `io` routines and pure `fn` helpers.
- Shared raw memory (`buf_alloc`, `array`, `alloc Struct`, `bytes_ptr`, `vec_ptr`, `mmap`) synchronized via `atomic_*` ops.
- Thread-local allocations (`bytes_new`, `vec_new`, `map_new`, `buf_alloc`, `alloc`) in backends with per-thread arenas (self-hosted native ARM64/x86-64/RISC-V and Rust JIT/VM).
- Note on Cranelift AOT (`STATIC_RT_C` frozen): because `STATIC_RT_C`'s `g_bufs` arena is single-threaded and frozen, worker threads in Cranelift AOT MUST allocate shared buffers on the parent thread before `thread_spawn` and operate on raw pointers, scalars, atomics, pure `fn`s, and thread-safe FFI — they MUST NOT concurrently call `STATIC_RT_C` arena allocators (`buf_alloc`/`bytes_new`/`vec_new`/`map_new`) without external synchronization.
- Spawned OS threads **MUST NOT** concurrently mutate the single-threaded `state`/`tx` arena (`step`, `reg_set`, `tbl_*`, `rel_*`) without external synchronization (e.g., an atomic spinlock). Pure `state`/`tx` models remain single-threaded for Spock formal verification.

### 2.2 Target Support Matrix & Unsupported Target Behavior

| Target | Hardware Atomics (`53..59`) | `thread_spawn` | `thread_join` | `cpu_count` |
|---|---|---|---|---|
| **Rust Cranelift JIT** (`ultra run`/`test`) | Cranelift `atomic_load`/`store`/`cas`/`rmw`/`fence` | Real `std::thread::spawn` running compiled JIT code with isolated per-thread `IoRt` | Real `JoinHandle::join()` (safe invalid/double-join -> `-1`) | `available_parallelism()` (`>= 1`) |
| **Rust Cranelift AOT** (`ultra build`/`test --aot`) | Cranelift `atomic_load`/`store`/`cas`/`rmw`/`fence` | Direct Cranelift trampoline + imported `pthread_create` (0 `STATIC_RT_C` additions) | Atomic generation-tagged slot CAS + imported `pthread_join` (invalid/double-join -> `-1`) | Imported `sysconf(_SC_NPROCESSORS_ONLN)` (`>= 1`) |
| **Rust VM** (`ultra-rt`) | Rust `AtomicI64` / `AtomicU32` / `fence(SeqCst)` | Real `std::thread::spawn` running cloned `CompiledIoProgram` in thread-local VM | Real `JoinHandle::join()` (invalid/double-join -> `-1`) | `available_parallelism()` (`>= 1`) |
| **Self-Hosted `macos-arm64`** | ARMv8.0 `ldar`/`stlr`/`ldaxr`+`stlxr`+`clrex`/`dmb ish` | Conditional `__DATA_CONST __got` + `LC_DYLD_CHAINED_FIXUPS` -> `_pthread_create` + per-thread 4 MiB `x28` slab | Atomic generation-tagged slot CAS + `_pthread_join` + `munmap` slab (invalid/double-join -> `-1`) | Raw `svc #0x80` `SYS_sysctl` (`CTL_HW`, `HW_NCPU`) (`>= 1`) |
| **Self-Hosted `linux-arm64`** | ARMv8.0 `ldar`/`stlr`/`ldaxr`+`stlxr`+`clrex`/`dmb ish` | Direct `svc #0` `SYS_clone` (`0x00350F00`) + 2 MiB stack + 4 MiB `x28` slab (ZERO `libc`) | Atomic generation-tagged slot CAS + `SYS_futex` wait on `CLONE_CHILD_CLEARTID` + `munmap` (invalid/double-join -> `-1`) | Raw `svc #0` `SYS_sched_getaffinity` bit popcount (`>= 1`) |
| **Self-Hosted `linux-x86_64`** | `mov`/`xchg`/`lock cmpxchg`/`lock xadd`/`mfence` | Direct `syscall` `SYS_clone` (`0x00350F00`) + 2 MiB stack + 4 MiB `r15` slab (ZERO `libc`) | Atomic generation-tagged slot CAS + `SYS_futex` wait on `CLONE_CHILD_CLEARTID` + `munmap` (invalid/double-join -> `-1`) | Raw `syscall` `SYS_sched_getaffinity` bit popcount (`>= 1`) |
| **Self-Hosted `macos-x86_64`** | `mov`/`xchg`/`lock cmpxchg`/`lock xadd`/`mfence` | Unsupported stub (`0`) | Rejects (`-1`) | Raw `syscall` `SYS_sysctl` (`>= 1`) |
| **Self-Hosted `linux-riscv64`** | RV64IMA `fence`/`amoadd.d.aqrl`/`lr.d.aqrl`+`sc.d.aqrl` | Direct `ecall` `SYS_clone` / stub (`0`) | Rejects (`-1`) | Raw `ecall` `SYS_sched_getaffinity` (`>= 1`) |
| **Self-Hosted `windows-x86_64` / `windows-arm64`** | Native hardware x86-64 / ARMv8.0 atomics | Unsupported stub (`0`, future `CreateThread` IAT) | Rejects (`-1`) | `1` |
| **Self-Hosted `wasm` / `wasi`** | Single-threaded exact semantics (`i64.load`/`store`/`load32_u`/`store32`, CAS/fetch_add inline, fence=`nop`) | Returns `0` (unsupported on MVP single-threaded WASM) | Returns `-1` | Returns `1` |
| **Self-Hosted `c99`** | GCC/Clang `__atomic_*` (`__ATOMIC_SEQ_CST`) | POSIX `pthread_create` trampoline | POSIX `pthread_join` | `sysconf(_SC_NPROCESSORS_ONLN)` |

---

## 3. Slot Registry & IR Opcode Layout

### 3.1 Builtin & Native Table Coordination

To avoid colliding with parallel active branches reserving `110..116` (`native 93..99`):

| Builtin ID | Native `rid` | WASM `rt_id` | Symbol | Owner |
|---|---|---|---|---|
| `1..109` | `0..92` | `0..96` | Existing UltraLang runtime | `main` |
| `110..116` | `93..99` | `97` | Reserved by active sibling branches | Do not touch |
| **`117`** | **`100`** | inline (`0`) | **`thread_spawn`** | **RFD0018** |
| **`118`** | **`101`** | inline (`-1`) | **`thread_join`** | **RFD0018** |
| **`119`** | **`102`** | inline (`1`) | **`cpu_count`** | **RFD0018** |

Native `rt_offs` vector capacity is raised to **`104`** (`>= 103`), zero-initialized for `0..103`.

### 3.2 Self-Hosted IR Opcodes (`lib/compiler/ir.ultra`)

Existing IR opcodes occupy `1..52` (`47 = OP_PROBE`, `48..52 = ushr/ult/ule/ugt/uge`). RFD0018 assigns `53..60`:

| Opcode | Name | 4-Word Encoding `[op, dst, a, b]` | Semantics |
|---|---|---|---|
| **`53`** | `OP_ATOMIC_LOAD_I64` | `[53, dst, ptr_slot, off_slot]` | `dst = atomic_load_i64(ptr + off)` |
| **`54`** | `OP_ATOMIC_STORE_I64` | `[54, ptr_slot, off_slot, val_slot]` | `atomic_store_i64(ptr + off, val)` |
| **`55`** | `OP_ATOMIC_CAS_I64` | `OP_ARG 0 addr`, `OP_ARG 1 exp`, `OP_ARG 2 des`, `[55, dst, 0, 0]` | `dst = atomic_cas_i64(addr, exp, des)` (returns previous `i64`) |
| **`56`** | `OP_ATOMIC_FETCH_ADD_I64` | `[56, dst, addr_slot, delta_slot]` | `dst = atomic_fetch_add_i64(addr, delta)` (returns previous `i64`) |
| **`57`** | `OP_ATOMIC_LOAD_U32` | `[57, dst, ptr_slot, off_slot]` | `dst = zero_extend(atomic_load_u32(ptr + off))` |
| **`58`** | `OP_ATOMIC_STORE_U32` | `[58, ptr_slot, off_slot, val_slot]` | `atomic_store_u32(ptr + off, val & 0xFFFFFFFF)` |
| **`59`** | `OP_ATOMIC_FENCE` | `[59, 0, 0, 0]` | Full `SeqCst` hardware memory fence |
| **`60`** | `OP_FN_ADDR` | `[60, dst, fid, 0]` | Materializes PIE/ASLR-safe runtime code address of function `fid` |

Note: `OP_FN_ADDR` (`60`) enables `ultra_opt_dce` to trace and remap thread entry functions automatically, and lets `thread_spawn <io_fn> <arg>` lower cleanly to `OP_FN_ADDR fn_slot fid` + `OP_ARG 0 fn_slot` + `OP_ARG 1 arg_slot` + `OP_BUILTIN dst 117 2`.

---

## 4. Hardware ISA Lowering & Runtime Trampoline ABI

### 4.1 ARM64 ISA Encoding (ARMv8.0 Portable)

All ARM64 atomic ops use strictly ARMv8.0 instructions (zero LSE dependency):

- `atomic_fence`: `dmb ish` (`0xD5033BBF`)
- `atomic_load_i64`: `add x9, ptr, off; ldar dst, [x9]` (`0xC8DFFC00 | (rn << 5) | rt`)
- `atomic_store_i64`: `add x9, ptr, off; stlr val, [x9]` (`0xC89FFC00 | (rn << 5) | rt`)
- `atomic_load_u32`: `add x9, ptr, off; ldar W_dst, [x9]` (`0x88DFFC00 | (rn << 5) | rt`, zero-extends to 64-bit)
- `atomic_store_u32`: `add x9, ptr, off; stlr W_val, [x9]` (`0x889FFC00 | (rn << 5) | rt`)
- `atomic_fetch_add_i64`:
  ```asm
  .Lretry:
    ldaxr x12, [x9]
    add   x11, x12, x10
    stlxr w16, x11, [x9]
    cbnz  w16, .Lretry
    mov   dst, x12
  ```
- `atomic_cas_i64`:
  ```asm
  .Lretry:
    ldaxr x12, [x9]
    cmp   x12, x10
    b.ne  .Lfail
    stlxr w16, x11, [x9]
    cbnz  w16, .Lretry
    b     .Ldone
  .Lfail:
    clrex
  .Ldone:
    mov   dst, x12
  ```

### 4.2 x86-64 ISA Encoding

- `atomic_fence`: `mfence` (`0F AE F0`)
- `atomic_load_i64`: `mov rax, [rcx]` (`48 8B 01`)
- `atomic_store_i64`: `xchg [rcx], rax` (`48 87 01`, implicit `LOCK` = full `SeqCst`)
- `atomic_load_u32`: `mov eax, [rcx]` (`8B 01`, zero-extends to `rax`)
- `atomic_store_u32`: `xchg [rcx], eax` (`87 01`, implicit `LOCK` = full `SeqCst`)
- `atomic_fetch_add_i64`: `lock xadd [rcx], rax` (`F0 48 0F C1 01`, leaves previous value in `rax`)
- `atomic_cas_i64`: `lock cmpxchg [rcx], rdx` with `rax = expected` (`F0 48 0F B1 11`, leaves previous value in `rax`)

### 4.3 Generation-Tagged Lock-Free Thread Slot Table & Per-Thread Context

To guarantee zero ABA races, zero double-join UB, zero parent-slab corruption, and zero memory leaks across spawn/join cycles:

1. **Thread Slot Table (`1024` slots × `64` bytes = `64 KiB`):**
   - `+0`: `meta: atomic i64` = `(gen << 2) | state`, where `state ∈ {0=FREE, 1=RUNNING, 2=JOINING, 3=CLAIMING}` and `gen >= 1`.
   - `+8`: `fn_addr: i64` (compiled Ultra `io` entry address).
   - `+16`: `arg: i64` (`arg_i64` passed to `io_fn`).
   - `+24`: `result: i64` (`io_fn`'s `i64` return value).
   - `+32`: `os_handle: i64` (`pthread_t` on macOS/AOT, or `ctid: u32` + pad on Linux `clone`).
   - `+40`: `stack_base: i64` (Linux `mmap`'d 2 MiB stack base, or `0` on pthread).
   - `+48`: `slab_base: i64` (worker's 4 MiB thread-local bump slab for `x28`/`r15`).
   - `+56`: `parent_rt: i64` (parent's `x28`/`r15` to copy read-only `argc`/`argv`/`envp` offsets `24..40`).
2. **Opaque Positive Handle Encoding:** `tid = (gen << 10) | slot_idx`. Since `gen >= 1`, every valid handle satisfies `tid >= 1024 > 0`.
3. **Atomic Join Validation:** `thread_join(tid)` extracts `slot_idx = tid & 1023`, `exp_gen = tid >> 10`, and executes a single atomic CAS on `slot.meta`: `(exp_gen << 2) | 1  -->  (exp_gen << 2) | 2`. Any invalid handle, stale generation, concurrent double-join, or repeated join fails the CAS atomically and immediately returns `-1`.
4. **Per-Thread Bump Slab (`x28` on ARM64, `r15` on x86-64):**
   - On startup, the thread trampoline mmaps a fresh 4 MiB anonymous slab into `x28` (`r15`), initializes `[slab+0] = slab + 64`, `[slab+8] = slab + 4 MiB`, `[slab+16] = 0` (`in_test = 0`), and copies `argc/argv/envp` from `parent_rt`.
   - It saves `slab_base` in `slot[+48]`, calls `fn_addr(arg)`, stores `result` in `slot[+24]`, and exits cleanly.
   - `thread_join` waits for OS thread exit (`pthread_join` on macOS/AOT; `futex_wait` on `CLONE_CHILD_CLEARTID` on Linux), reads `slot.result`, `munmap`s `slab_base` (and `stack_base` on Linux), and release-stores `slot.meta = (exp_gen << 2) | 0` (preserving `exp_gen` so the next reuse increments to `exp_gen + 1`).
5. **macOS ARM64 `nm -u` Preservation:**
   - Programs that do NOT call `thread_spawn`/`thread_join` emit the exact existing Mach-O layout (`__PAGEZERO`, `__TEXT`, `__LINKEDIT`) with **zero `__DATA_CONST` and empty `nm -u`**.
   - Programs that DO call `thread_spawn`/`thread_join` conditionally emit a 16 KiB `__DATA_CONST __got` section + 120-byte `LC_DYLD_CHAINED_FIXUPS` binding `_pthread_create` and `_pthread_join` from the already-loaded `/usr/lib/libSystem.B.dylib`, ad-hoc signed with `LC_CODE_SIGNATURE` — zero `cc`, zero `ld`, zero `codesign`, 100% official Apple Silicon ABI.

---

## 5. Foundation for RFD0019: Multithreaded-by-Default Ultra-OTP Actors

RFD0018 provides the exact low-level substrate required by **RFD0019 (Multithreaded-by-Default Ultra-OTP Actors)** without adding any further C runtime code or ISA extensions:

1. **M:N Work-Stealing Scheduler Pool:** An `ActorSystem` queries `cpu_count` and spawns `N - 1` OS worker threads via `thread_spawn __actor_worker sched_ptr`, each running a lock-free Chase-Lev work-stealing deque over stackless `fiber` frames (`RFD0006`).
2. **Lock-Free Bounded MPSC Actor Mailboxes:** Cross-core `psend`/`pcall` (`RFD0007`) claims ring slots via `atomic_fetch_add_i64`, publishes payload readiness via `atomic_store_u32` (release), and transitions actor scheduling state (`IDLE -> SCHEDULED -> RUNNING`) via `atomic_cas_i64` — guaranteeing single-actor sequential execution invariant with zero global locks.
3. **Zero-Contention Per-Core Allocation:** Because every worker thread owns a dedicated `x28`/`r15` bump slab, actors executing concurrently on distinct cores allocate message buffers and scratch state with zero cross-core cache-line bouncing.
4. **Preserved Verification & DST:** Formal Spock COI verification (`state`/`tx`/`inv`) and deterministic single-thread `--dst` replay (`lib/fiber/dst.ultra`) remain intact; only the scheduler transport swaps between single-thread DST and multi-core OS threads.
