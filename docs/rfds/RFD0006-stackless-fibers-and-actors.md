# RFD0006 - Stackless Fibers (`v0.76`) & Typed Actors (`v0.77`)

- Feature Name: `stackless-fibers-and-actors`
- Status: Proposed (Implementation-Ready Spec)
- Author: `systems-architect`
- Start Date: `2026-12-19`
- Targets: All 6 zero-`cc` backends (`macos-arm64`, `linux-arm64`, `linux-x86_64`, `windows-x86_64`, `wasm`, `wasi`) + Cranelift JIT/AOT + VM

## Summary

UltraLang adds **cooperative stackless fibers in `v0.76`** and **bounded typed actors in `v0.77`** with **zero new IR opcodes**, **zero viral `async`/`await` coloring**, **zero stack-switching assembly**, and **zero `cc`/`libc` dependencies**:

1. **Surface syntax (`fiber` + `yield*`):** straight-line SSA with 4 suspension primitives; ordinary `fn`/`io`/`tx` helpers remain completely uncolored.
2. **Single-point `UltraIR` state-machine lowering:** lowers each `fiber` into a flat 64–256 B frame + `__finit_<name>` / `__fstep_<name>` + static `__fiber_dispatch` (no function pointers, no indirect calls, works identically on all 6 zero-`cc` targets + Cranelift JIT/AOT).
3. **Direct-syscall non-blocking reactor (`net_poll_*` + `io_set_nonblock`):** raw `kqueue`/`kevent` on macOS ARM64, `epoll` on Linux ARM64 & x86-64, WASI `poll_oneoff` / JS host loop on WASM, driving pure-UltraLang `std/fiber/` scheduler + deterministic `fiber_run_dst(seed)` via `std/dst`.
4. **Typed actors (`std/actor/`):** `Actor = 1 stackless fiber + 1 bounded ring-buffer mailbox + 1 COI-verified state/tx/inv`, proving **1,000+ concurrent keep-alive HTTP/1.1 connections in `< 2 MB` RSS**.

*(Path note: modules follow the repo's embedded `STD_MODULES` convention `std/{fiber,actor,dst}`; if a top-level `lib/` package layout is introduced later, `std/{fiber,actor,dst}` maps 1:1 to `lib/{fiber,actor,std/dst}`.)*

---

## 1. Zero-Ceremony Surface Syntax (`fiber` + `yield`)

A `fiber` is a top-level declaration alongside `fn` and `io` (`crates/ultra-ir/src/parser.rs`, `std/compiler/ir.ultra`):

```ultra
fiber http_conn (fd, router_pid)
  buf = bytes_new 1024
  while 1
    n = tcp_read fd buf 1024
    if n == -2                       # EAGAIN: suspend until socket readable
      ev = yield_wait_read fd
      if (ev & 4) != 0; break; end   # EOF / ERR
      continue
    end
    if n <= 0; break; end
    resp = actor_call router_pid 1 (bytes_ptr buf) (bytes_len buf)
    written = tcp_write fd resp
    if written == -2; yield_wait_write fd; end
    bytes_clear buf
  end
  tcp_close fd
  return 0
```

### Suspension & Control Forms (Zero Viral Coloring)
- Ordinary `fn`, `io`, `tx`, and builtins are called normally inside a `fiber` with no `async`/`await` annotations. Suspension points occur only directly inside `fiber` bodies (single-frame stackless lowering in `v0.76`; composition uses `fiber_spawn`, `FiberChan`, and `actor_call`).
- **4 suspension expressions** (each returns `resume_val: i64` provided by the scheduler):
  - `yield <expr>` (`yield` alone = `yield 0`) — cooperative yield (`FIBER_YIELD = 1`, `out_val = expr`)
  - `yield_wait_read <fd>` — wait for read readiness (`FIBER_WAIT_READ = 2`, `out_val = fd`)
  - `yield_wait_write <fd>` — wait for write readiness (`FIBER_WAIT_WRITE = 3`, `out_val = fd`)
  - `yield_sleep <ms>` — sleep for `ms` milliseconds (`FIBER_WAIT_TIMER = 4`, `out_val = ms`)
- **Creation & stepping intrinsics** (desugared at parse/lower time to regular `CALL` / `FIELD_GET`):
  - `f = fiber_new <name> <arg0> ...` — allocates and initializes a frame handle (`i64`)
  - `st = fiber_step <frame> <resume_val>` — advances until next `yield*` or `return`, returns status `0..4`
  - `v = fiber_result <frame>` — reads `frame.out_val` (`ptr_read_i64 frame 16`)

---

## 2. Single-Point `UltraIR` State-Machine Lowering

Lowering runs **once** immediately after parsing — in `crates/ultra-ir/src/fiber_lower.rs` (before `ultra-check`/`ultra-jit`) and in `std/compiler/ir.ultra` (`__u_lower_fibers`, right before `__u_opt_inline`, `__u_opt_simplify`, and `ultra_opt_dce`). Backends (`arm64`, `x86_64`, `wasm`, `wasi`, `pe`, `c99`, Cranelift JIT/AOT, VM) see **only standard 4-word `UltraIR` opcodes (`1..46`)** — **0 new opcodes**, **0 indirect calls**, **0 stack-switching asm**.

### 2.1 Flat Frame Layout (`40 + 8·K` bytes, 16B-aligned via `__rt_alloc`)

| Offset | Field | Type | Semantics |
| --- | --- | --- | --- |
| `0` | `pc` | `i64` | State index: `0` = entry, `1..Y` = resume after yield `k`, `-1` = done |
| `8` | `status` | `i64` | `FIBER_DONE=0`, `FIBER_YIELD=1`, `FIBER_WAIT_READ=2`, `FIBER_WAIT_WRITE=3`, `FIBER_WAIT_TIMER=4` |
| `16` | `out_val` | `i64` | Yielded value / fd / sleep-ms, or `return` value when `status == 0` |
| `24` | `resume_val` | `i64` | Last resume value delivered by `fiber_step(frame, resume_val)` |
| `32` | `kind` | `i64` | Dense compile-time fiber type ID `0..F-1` for static `__fiber_dispatch` |
| `40 + 8*j` | `live_slot_j` | `i64` | `j ∈ 0..K-1`: locals/params live across ≥1 yield point |

Typical frame sizes: `K = 3 → 64 B`, `K = 11 → 128 B`, `K = 27 → 256 B` (vs. 64 KB–2 MB OS thread stacks = **256×–8,000×** smaller).

### 2.2 Exact Liveness Analysis Across `yield` Points
1. Parse each `fiber` body into flat IR using temporary pseudo-op `YIELD_TMP(dst, kind_status, val_slot)` (never escapes lowering).
2. Partition instructions into basic blocks splitting at jump targets, `JMP (26)`, `JZ (27)`, `RET (30)`, and every `YIELD_TMP` (`y_1..y_Y`). Each `y_k` splits its block into `pre_k` (ending at suspend) and `res_k` (starting at resume).
3. Run backward dataflow fixed-point over local slots `0..next_slot-1`:
   `live_in[B] = use[B] ∪ (live_out[B] \ def[B])`, `live_out[B] = ⋃_{S ∈ succ(B)} live_in[S]`.
4. A slot `v` requires a frame slot iff `v ∈ live_in[res_k]` for some `k ∈ 1..Y` or `v` is an initial parameter (`0..arity-1`). Pure intra-step temporaries stay strictly in CPU registers / WASM locals and never inflate the frame.
5. Greedy interference coloring over yield sets `{live_in[res_k]}` packs disjoint live locals into minimal `K` slots (`live_slot_0..K-1`).

### 2.3 Generated Functions (`__finit`, `__fstep`, `__fiber_dispatch`)
- **`__finit_<name>(p0..pA-1) -> frame`:** allocates `align16(40 + 8*K)` zeroed bytes, writes `pc=0`, `status=1`, `kind=FID`, stores params into their assigned `live_slot_*`, returns `frame`.
- **`__fstep_<name>(frame, resume_val) -> status`:**
  - **Entry jump table:** reads `pc = ptr_read_i64 frame 0` and dispatches `pc == 0 → L_entry`, `pc == k → L_res_k` (`k=1..Y`), else `RET 0`. On `std/compiler/wasm.ultra`, this compiles directly into Mode-2/3 `br_table`; on ARM64/x86-64, balanced binary compare-and-branch (or `pc`-indexed table for `Y > 8`).
  - **`L_entry`:** reloads params `p0..pA-1` from `frame`.
  - **At `dst = YIELD_TMP(STATUS_K, val)` (yield `k`):** spills only `v ∈ live_in[res_k]` (`ptr_write_i64 frame (40+8*slot(v)) v`), stores `frame.pc = k`, `frame.status = STATUS_K`, `frame.out_val = val`, and executes `RET STATUS_K`.
  - **At `L_res_k`:** reloads only `v ∈ live_in[res_k]` from `frame`, writes `frame.resume_val = resume_val`, sets `dst = resume_val`, and falls through.
  - **At `return expr`:** stores `frame.pc = -1`, `frame.status = 0`, `frame.out_val = expr`, executes `RET 0`.
- **Static whole-program `__fiber_dispatch(frame, resume_val) -> status`:** reads `kind = ptr_read_i64 frame 32` and switches `0..F-1` using normal `CALL (29) __fstep_<name>(frame, resume_val)`. **Eliminates function pointers, indirect branches, and WASM `TABLE`/`ELEM` sections across all 6 targets.**

---

## 3. Direct-Syscall Non-Blocking I/O Reactor & `std/fiber/` Scheduler

### 3.1 Minimal Kernel Reactor Builtins (`bid 103..107`, `rid 82..86`)

`std/compiler/{arm64,x86_64}.ultra` already emit zero-`libc` TCP syscalls (`bid 97..102`, `rid 76..81`). We add 5 tiny builtins (plus `EAGAIN → -2` parity in `rid 19, 77, 79, 80` matching `crates/ultra-jit/src/aot.rs`):

| Builtin | `bid` / `rid` | Signature | Semantics |
| --- | --- | --- | --- |
| `io_set_nonblock` | `103` / `82` | `(fd, flag) -> 0\|-1` | `fcntl(F_GETFL)` + `fcntl(F_SETFL, O_NONBLOCK)` (already in Rust `ultra-ir`/`ultra-jit`) |
| `net_poll_new` | `104` / `83` | `() -> pfd\|-1` | Create `kqueue()` / `epoll_create1(0)` reactor fd (or WASI poll table) |
| `net_poll_ctl` | `105` / `84` | `(pfd, op, fd, ev, udata) -> 0\|-1` | `op`: `1=ADD, 2=DEL, 3=MOD`; `ev`: `1=READ, 2=WRITE`; `udata`: fiber ID |
| `net_poll_wait` | `106` / `85` | `(pfd, out_udata:vec, out_ev:vec, max_ev, timeout_ms) -> n\|-1` | Wait up to `timeout_ms` (`-1`=inf); retries `EINTR`; pushes ready `udata` & mask (`1=R, 2=W, 4=EOF/ERR`) |
| `tcp_port` | `107` / `86` | `(fd) -> port\|-1` | `getsockname` bound TCP port (ephemeral port `0` test parity with Rust) |

### 3.2 Exact Syscall Numbers & ABI Struct Layouts (Zero `libc`)

| Target | Syscalls (nr / reg / err) | Non-blocking & `EAGAIN` | Event Struct Layout (CRITICAL ABI) |
| --- | --- | --- | --- |
| **macOS ARM64** (`svc #0x80`, `x16`, `C==1`) | `fcntl=92`, `kqueue=362`, `kevent=363`, `getsockname=32` | `F_GETFL=3`, `F_SETFL=4`, `O_NONBLOCK=0x4`, `EAGAIN=35`, `EINTR=4` | **`struct kevent` (32 B):** `ident:u64@0`, `filter:i16@8` (`EVFILT_READ=-1`, `EVFILT_WRITE=-2`), `flags:u16@10` (`ADD=0x1, DEL=0x2, EN=0x4, ONESHOT=0x10, CLEAR=0x20, EOF=0x8000, ERR=0x4000`), `fflags:u32@12`, `data:i64@16`, `udata:u64@24`. `timespec` (16 B): `tv_sec@0, tv_nsec@8`. |
| **Linux ARM64** (`svc #0`, `x8`, `<0`) | `fcntl=25`, `epoll_create1=20`, `epoll_ctl=21`, `epoll_pwait=22`, `getsockname=204` | `F_GETFL=3`, `F_SETFL=4`, `O_NONBLOCK=0x800`, `EAGAIN=11`, `EINTR=4` | **`struct epoll_event` (16 B, aligned):** `events:u32@0` (`IN=1, OUT=4, ERR=8, HUP=16`), `pad:u32@4`, `data:u64@8`. `epoll_pwait(epfd, evs, max, to, sigmask=0, sigsetsize=8)`. |
| **Linux x86-64** (`syscall`, `rax`, `<0`) | `fcntl=72`, `epoll_create1=291`, `epoll_ctl=233`, `epoll_pwait=281`, `getsockname=51` | `F_GETFL=3`, `F_SETFL=4`, `O_NONBLOCK=0x800`, `EAGAIN=11`, `EINTR=4` | **`struct epoll_event` (12 B PACKED!):** `events:u32@0`, `data:u64@4` (x86-64 Linux UAPI `__attribute__((packed))` — 4-byte smaller stride than ARM64!). `r10=to_ms, r8=0, r9=8`. |
| **WASM / WASI** | WASI `poll_oneoff` (`48 B sub`, `32 B ev`: `CLOCK`/`FD_READ`/`FD_WRITE`); bare WASM exports `fiber_step` to host JS event loop | Host-driven (`net_poll_*` returns `-1` when bare WASM unhosted) | Standard WASI Preview 1 linear-memory structs; zero OS syscalls needed for compute/channel/DST fibers. |
| **Windows x86-64** | `v0.76`: compute/timer/channel/DST fibers native; `net_poll_*` returns `-1` (`WSAPoll` via `ws2_32.dll` IAT in follow-up) | — | Same flat frame & `__fiber_dispatch` across PE32+ `.exe`. |

*(macOS `kevent` note: `EV_ONESHOT` on `WAIT_READ`/`WAIT_WRITE` eliminates stale wakeups and avoids redundant `EV_DELETE` syscalls; on Linux `epoll`, use `EPOLLONESHOT` (`0x40000000`) + `EPOLL_CTL_MOD` on re-arm, or `ADD`/`DEL` tracked per fd.)*

### 3.3 Pure-UltraLang Scheduler (`std/fiber/`, `ext:0`)
- **`std/fiber/sched.ultra`:**
  - `fiber_sched_new(max_fibers) -> FiberSched` — ready ring-buffer (`vec`), frame table + free-list, binary min-heap timer queue (`due_ns`, `fid`), `pfd` handle, reusable `out_udata`/`out_ev` poll vectors.
  - `fiber_spawn(s:FiberSched, frame) -> fid` — registers `frame`, enqueues `fid` on ready queue.
  - `fiber_wake(s:FiberSched, fid, resume_val) -> 0` — records pending `resume_val`, pushes `fid` to ready queue.
  - `fiber_run(s:FiberSched) -> completed` — drains ready queue via `fiber_step`; on `FIBER_YIELD` re-enqueues; on `WAIT_READ`/`WAIT_WRITE` arms `net_poll_ctl`; on `WAIT_TIMER` pushes `clock_ns() + ms*1_000_000` into timer heap; when ready queue empties, sleeps in `net_poll_wait` until next timer or I/O readiness.
  - `fiber_run_dst(s:FiberSched, seed, max_steps) -> DstTrace` — **Deterministic Simulation Mode** on `std/dst` (`DstRng`, `DstClock`, `DstTrace`): selects ready fibers via `dst_range(rng, 0, n_ready)` (adversarial interleaving), advances `DstClock` to virtual timers without real syscalls, records `(step, fid, status, out_val)` in `DstTrace` for FNV-1a replay digest, and shrinks failing schedules via `dst_shrink_step` + `ultrac test --native --dst --seed <S>`.
- **`std/fiber/chan.ultra`:** bounded ring-buffer `FiberChan` (`chan_new(cap)`, `chan_try_send`, `chan_try_recv`) with waiter queues waking suspended fibers via `fiber_wake`.

---

## 4. Typed Actors Built on Top (`std/actor/`, `v0.77`)

**`Actor = 1 stackless fiber + 1 bounded ring-buffer mailbox + 1 COI-verified state/tx/inv`.**

Actors add **zero** compiler changes or IR opcodes; `std/actor/` is 100% pure UltraLang (`ext:0`) over `std/fiber` + `std/dst`:

```ultra
struct ActorMailbox       # Fixed power-of-2 ring buffer (~512 B for cap=16, O(1) zero-alloc)
  tags:i64                # vec of msg tags (i64)
  a:i64                   # vec of payload word 0 (i64 / handle)
  b:i64                   # vec of payload word 1 (i64 / len)
  reply_fid:i64           # vec of caller fiber ID (0 for fire-and-forget send)
  head:i64; tail:i64; cap:i64; mask:i64
end
```

### Core API (`std/actor/{lib,mailbox,sys,supervisor}.ultra`)
- `actor_sys_new(sched:FiberSched) -> ActorSys` — owns actor table, mailboxes, reply slots, and supervisor links.
- `actor_spawn(sys, frame, mailbox_cap) -> pid` — binds a stackless fiber + bounded mailbox + wakes on first message.
- `actor_send(sys, pid, tag, a, b) -> 0|-1` — O(1) bounded push (`-1` if mailbox full = explicit backpressure); wakes parked target fiber.
- `actor_recv(sys, pid, out_msg:vec)` — pops next `(tag, a, b, reply_fid)` or parks via `yield 0` until `actor_send` wakes it.
- `actor_call(sys, pid, tag, a, b) -> reply` — pushes request with `reply_fid = current_fid`, yields until callee executes `actor_reply(sys, reply_fid, val)` (synchronous-looking RPC with zero thread blocking!).
- `actor_supervise(sys, sup_pid, child_pid, policy, max_restarts, window_ms)` — policies `SUP_ONE_FOR_ONE=1`, `SUP_ONE_FOR_ALL=2`, `SUP_REST_FOR_ONE=3`. Abnormal child exit (`status == 0 && out_val < 0`) triggers bounded restart from saved init args or escalation; supervisor state transitions (`RUNNING`/`RESTARTING`/`ESCALATED`) live in a **`state`/`tx`/`inv` schema verified `exhaustive:true` by `ultra check` & `ultrac check`**.
- `actor_run_dst(sys, seed, drop_pct, reorder_pct, max_steps) -> DstTrace` — composes `fiber_run_dst` + `DstNet` (message drop/dup/reorder/partition/node-crash) + `DstTrace` delta-debug shrinking!

### Flagship Proof (`examples/ultrahttp_actors`)
- Replaces the manual 4-array `io_poll` loop in `examples/ultrahttp/main.ultra` with: 1 acceptor fiber + 1 stackless fiber per keep-alive client (`std/net/http/parser`) + 1 COI-verified KV/router actor.
- **Target benchmark:** **1,000+ concurrent keep-alive HTTP/1.1 connections in `< 2 MB` RSS** (1,000 × 128 B frames = `128 KB` + pooled read/write buffers), built with `env -i PATH="" ultrac build --native` (zero `cc`, zero `libc`), passing both live concurrency stress AND 1,000-seed `actor_run_dst`!

---

## 5. Concrete 2-Round Implementation Plan (Parallel Subagent Splits)

Every worker owns **strictly disjoint files** to maximize parallel subagent execution with zero merge conflicts.

### Round 1 — `v0.76` Stackless Fibers + Direct-Syscall Reactor + Deterministic Scheduler
| Worker | Exclusive File Ownership | Deliverable & Unit Proof |
| --- | --- | --- |
| **W1: Rust IR & Lowering** | `crates/ultra-ir/src/fiber_lower.rs` (new), `crates/ultra-ir/src/{parser.rs,io_parser.rs,lib.rs,format.rs}` | Parse `fiber`/`yield*`/`fiber_new`/`fiber_step`/`fiber_result`; liveness + frame lowering + `__fiber_dispatch`; register `std/fiber` in `STD_MODULES`. |
| **W2: Self-Hosted IR** | `std/compiler/ir.ultra` | Identical syntax + `__u_lower_fibers` before `__u_opt_inline`; register `bid 103..107`. |
| **W3: ARM64 Reactor** | `std/compiler/arm64.ultra` | Direct syscalls `rid 82..86` (macOS `kqueue`/`kevent` 32 B + Linux ARM64 `epoll` 16 B + `fcntl` + `getsockname`) + `EAGAIN → -2` in `rid 19, 77, 79, 80`. |
| **W4: x86-64, WASM & Rust RT** | `std/compiler/{x86_64,wasm}.ultra`, `crates/ultra-jit/src/{io_jit,io_host_jit,aot}.rs`, `crates/ultra-rt/src/{io_vm,lib}.rs` | Linux x86-64 `epoll` (12 B packed!) `rid 82..86` + `EAGAIN → -2`; WASI `poll_oneoff`; Rust JIT/AOT/VM `net_poll_*` parity. |
| **W5: Pure `std/fiber/`** | `std/fiber/{lib,sched,chan}.ultra` (new) | Cooperative scheduler, timer heap, `FiberChan`, `fiber_run_dst(seed)` + shrinker + inline `test` blocks. |

**`v0.76` Exit Gate:** `cargo gc test` + `cargo gc clippy --all-targets -- -D warnings`; `ultrac test --native std` all green; `scripts/selfhost-verify.sh` 8/8 (`S2 == S3` all 6 targets); 10,000-fiber ping-pong `< 2 MB` RSS; 100-seed `fiber_run_dst` catches & shrinks injected race `20 → ≤ 3` steps.

### Round 2 — `v0.77` Typed Actors + Supervision + Concurrent HTTP/1.1 Server Proof
| Worker | Exclusive File Ownership | Deliverable & Unit Proof |
| --- | --- | --- |
| **W6: Pure `std/actor/`** | `std/actor/{lib,mailbox,sys,supervisor}.ultra` (new), `STD_MODULES` entry in `crates/ultra-ir/src/parser.rs` | Bounded ring-buffer `ActorMailbox`, `actor_spawn`/`send`/`recv`/`call`/`reply`/`supervise`, `actor_run_dst`, COI-verified supervisor `state`/`tx`/`inv`. |
| **W7: DST & E2E Proof** | `std/actor/tests.ultra` (new), `crates/ultra-cli/tests/fiber_actor_e2e.rs` (new) | COI `exhaustive:true` check on mailbox/supervisor schemas; 1,000-seed multi-actor `DstNet` fault-injection + shrinker; cross-target JIT/AOT/zero-`cc` parity. |
| **W8: HTTP/1.1 Actor Server** | `examples/ultrahttp_actors/{schema,main,bench}.ultra` (new) | Zero-`cc` keep-alive HTTP/1.1 server on `std/net/http` + `std/fiber` + `std/actor`; live benchmark proving **1,000+ concurrent keep-alive conns in `< 2 MB` RSS**. |

**`v0.77` Exit Gate:** 1,000+ concurrent keep-alive HTTP/1.1 connections verified live in `< 2 MB` RSS under zero-`cc` `ultrac build --native` (`nm -u` empty, `PATH=""`); COI model check `exhaustive:true`; 1,000-seed multi-actor DST pass; `S2 == S3` 6/6 targets; **0 new IR opcodes**.
