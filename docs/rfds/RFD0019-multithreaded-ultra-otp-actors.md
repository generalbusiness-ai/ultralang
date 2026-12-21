# RFD0019: Multithreaded-by-Default Ultra-OTP Actors

- **Status:** Draft -> Implementing
- **Date:** 2026-12-21
- **Depends on:** RFD0018 (Hardware Atomics & OS Threads — landed at `8b0c4d63`)
- **Scope:** 100% Pure-Ultra standard library (`lib/actor/mt_runtime.ultra`, re-exported by `lib/actor/lib.ultra`)
- **Compiler / C Runtime / Rust Changes:** **ZERO** (zero new builtins, zero IR opcodes, zero `STATIC_RT_C` changes, zero Rust edits)

---

## 1. Motivation & Core Principle

With RFD0018 landed across both the Rust toolchain and all self-hosted backends (`arm64`, `x86_64`, `riscv64`, `wasm`, `c99`), UltraLang now provides portable SeqCst hardware atomics (`atomic_load_i64`, `atomic_store_i64`, `atomic_cas_i64`, `atomic_fetch_add_i64`, `atomic_load_u32`, `atomic_store_u32`, `atomic_fence`) and portable OS threads (`thread_spawn`, `thread_join`, `cpu_count`).

UltraLang's core philosophy is to **keep the compiler and runtime kernel tiny and push higher-level concurrency abstractions into the pure-Ultra standard library**. Accordingly, RFD0019 implements a **multithreaded-by-default Ultra-OTP Actor Runtime (`MtActorRuntime`)** entirely in pure UltraLang (`lib/actor/mt_runtime.ultra`), while preserving 100% backward compatibility with the existing cooperative `ActorSystem`, `Supervisor`, `OtpSignals`, `ActorRegistry`, `DynamicSupervisor`, `FiberDst`, `otp_chaos`, and the Spock-verified `state ActorLifecycle` protocol.

### Key Goals
1. **Multithreaded by default on multi-core hosts:** Automatically size the worker pool to `cpu_count()` (configurable via `ULTRA_ACTOR_THREADS` or explicit API), executing independent actors in true parallel across OS CPU cores.
2. **Automatic single-threaded & deterministic fallback:** Automatically fall back to inline single-threaded execution when `cpu_count() <= 1` (e.g. WASM/WASI), when `ULTRA_ACTOR_THREADS=1`, or when created in deterministic DST mode (`mt_sys_new_deterministic`), guaranteeing bit-identical replay digests (`mt_sys_digest`) under `--dst` / `--chaos`.
3. **Strict Erlang/OTP actor isolation & FIFO guarantees:** At most one OS worker thread executes any given actor at any instant; per-actor message delivery is strictly FIFO; per-actor state memory is isolated and reset cleanly on supervision restarts.
4. **Lock-free message-passing hot path:** Zero mutexes, zero syscalls, and zero heap allocations per `mt_send`, `mt_call`, `mt_reply`, `mt_actor_recv`, `mt_worker_claim`, or `mt_worker_release`.
5. **Full OTP fault tolerance under real OS threads:** Lock-free crash reporting with deadlock-free `SUP_ONE_FOR_ONE`, `SUP_ONE_FOR_ALL`, and `SUP_REST_FOR_ONE` supervision restarts, sliding-window intensity escalation, bidirectional links (`trap_exit` / `MT_MSG_EXIT`), and unidirectional monitors (`MT_MSG_DOWN`).
6. **Zero impact on bootstrap producer graph:** `examples/ultrac/` does not import `lib/actor/`, keeping the old-seed (`v0.83.0`) `S0 -> S1 -> S2 == S3` bootstrap lineage and empty `nm -u` on non-threaded `ultrac` binaries completely untouched.

---

## 2. Memory & Thread-Safety Architecture

All cross-thread shared state of an `MtActorRuntime` resides in a **single pre-allocated flat memory arena** (`bytes_new total_bytes`, addressed by raw pointer `rt:i64 = bytes_ptr arena`). Worker threads never touch shared `vec` or `bytes` headers; all cross-thread synchronization uses RFD0018 SeqCst atomics and race-free flat `ptr_read_i64` / `ptr_write_i64` operations guarded by atomic ownership transitions.

This makes `MtActorRuntime` **100% thread-safe across all four execution engines** (Self-Hosted S3 `macos-arm64` / `linux-arm64` / `linux-x86_64`, Rust JIT, Rust AOT, and Rust VM) with zero per-message heap allocations and cache-line-aligned (64-byte) control blocks to eliminate false sharing.

### Flat Arena Layout (`rt:i64`)
| Section | Offset / Alignment | Contents |
|---|---|---|
| Global Header | `0..255` (4 cache lines) | Immutable config (`max_actors`, `mb_cap`, `state_words`, `num_workers`, `mode`, `reduction_budget`), table offsets, hot atomic counters (`next_aid`, `live_count`, `msg_count`, `dead_letters`, `next_reply_id`, `in_flight`, `queued_actors`, `active_workers`), lifecycle/shutdown/DST PRNG & digest |
| Worker Table | `workers_off` (`64 * 128 B`) | Per-worker cache-line-isolated scratch: `os_tid`, `turns_executed`, `msgs_processed`, `cur_aid`, 5-word receive envelope `(tag, arg0, arg1, reply_actor, reply_id)` |
| MPMC Ready Queue | `rq_off` (`128 B + rq_cap * 16 B`) | Cache-line-separated `rq_tail` / `rq_head` + Vyukov sequence-ticket slots `(seq, aid)` with `rq_cap = next_pow2(max_actors * 2)` |
| Actor Table | `actors_off` (`max_actors * actor_stride`) | Per-actor 64B-aligned control block (`lifecycle`, `sched_state`, `generation`, `exit_code`, `kind`, `sup_id`, `sup_index`, `trap_exit`, mailbox cursors), isolated `state_words * 8 B` actor state, Vyukov MPSC primary mailbox (`mb_cap * 48 B`), Vyukov MPSC reply mailbox (`mb_cap * 48 B`) |
| Supervisor Table | `sups_off` (`32 * 512 B`) | Per-supervisor spinlock (`sup_lock`), `strategy`, `max_restarts`, `window_ns`, `status`, `parent_sid`, sliding-window timestamp ring, ordered `children[0..31]` |
| Signal Table | `links_off` (`256 * 32 B`) | Spinlock-guarded (`signal_lock`) bidirectional links and unidirectional monitors `(kind, a_aid, b_aid, ref_id)` |

---

## 3. Lock-Free Protocols & Formal Invariants

### 3.1 Vyukov Bounded MPSC Actor Mailboxes & MPMC Ready Queue
Every actor owns a power-of-2 bounded primary mailbox and reply mailbox of 6-word (`48 B`) slots `(seq, tag, arg0, arg1, reply_actor, reply_id)` (exact 5-word envelope parity with `ActorMailbox`).
- **Multi-producer enqueue (`mt_send` / `mt_call` / `mt_reply`):** Loads `tail`, reads `slot.seq`. If `seq == pos`, attempts `CAS(tail, pos -> pos + 1)`. On success, writes the 5 envelope words and publishes `atomic_store_i64(slot.seq, pos + 1)`. If `seq < pos`, returns `MB_FULL` immediately (explicit bounded backpressure).
- **Single-consumer dequeue (`mt_actor_recv`):** Executed exclusively by the single worker holding `sched_state == RUNNING/RESCHED`. Checks `slot[head & mask].seq == head + 1` (with a tiny bounded spin if `tail > head` while a concurrent producer completes its 5-word store), copies the envelope into the worker's flat scratch buffer, advances `head`, and recycles `atomic_store_i64(slot.seq, head + mb_cap)`.
- **Overflow impossibility of MPMC ready queue:** Because each actor can enter the ready queue at most once (`CAS(sched_state, IDLE -> SCHEDULED)`), queue occupancy is strictly bounded by `max_actors < rq_cap = next_pow2(max_actors * 2)`.

### 3.2 Four-State Per-Actor Exclusive Execution (`sched_state`)
Each actor maintains an atomic `sched_state` in `{0=IDLE, 1=SCHEDULED, 2=RUNNING, 3=RESCHED}`:
1. **Strict Mutual Exclusion:** A worker enters an actor's turn only after popping `aid` from the ready queue and winning `CAS(sched_state, SCHEDULED(1) -> RUNNING(2))`. Only `CAS(IDLE(0) -> SCHEDULED(1))` (or the active worker releasing from `RESCHED(3) -> SCHEDULED(1)`) ever pushes `aid` to the ready queue. Hence at most one OS thread executes `aid` at any instant.
2. **Zero Lost Wakeups:** Every sender calls `_mt_schedule_actor(rt, aid)` *after* SeqCst-publishing `slot.seq = pos + 1`:
   - `IDLE(0)` -> `CAS(0 -> 1)` and push `aid` to ready queue.
   - `SCHEDULED(1)` -> already queued.
   - `RUNNING(2)` -> `CAS(2 -> 3 (RESCHED))`.
   - `RESCHED(3)` -> already flagged for re-scheduling.
   On turn completion (after draining up to `reduction_budget` messages for fairness), if messages remain or `CAS(RUNNING(2) -> IDLE(0))` fails (observing `RESCHED(3)`), the worker transitions `sched_state` to `SCHEDULED(1)` and re-enqueues `aid` at the tail of the ready queue.
3. **Strict Per-Actor FIFO:** Single-consumer reads from monotonically increasing sequence tickets guarantee exact FIFO order for every accepted message.

### 3.3 Deadlock-Free Supervision & Crash Recovery
To eliminate any wait-for cycle when multiple children of the same `ONE_FOR_ALL` / `REST_FOR_ONE` supervisor crash concurrently on different OS threads:
- `mt_actor_crash(rt, aid, err_code)` only records `exit_code` and atomically transitions `lifecycle: RUNNING(1) -> CRASHED(4)` without taking any supervisor lock.
- `mt_worker_release(rt, wid, aid)` **first releases exclusive turn ownership** (`sched_state -> IDLE(0)`), and **only afterward** runs `_mt_handle_actor_crash(rt, aid)` (guarded by `CAS(lifecycle, CRASHED(4) -> HANDLING_CRASH(6))` for exactly-once execution).
- `_mt_handle_actor_crash` delivers `MT_MSG_DOWN` to monitors and `MT_MSG_EXIT` (or linked crash propagation) to links, then acquires `sup_lock`. For each child `cid` in the restart set (`ONE_FOR_ONE` / `ONE_FOR_ALL` / `REST_FOR_ONE`), it marks `lifecycle = RESTARTING(5)` and claims `cid` via `CAS(sched_state, IDLE(0) -> RUNNING(2))` (waiting briefly if a sibling worker is finishing its current turn), drains any dead letters (keeping `in_flight` exact), zeroes `state_words`, increments `generation`, reopens the mailbox, sets `lifecycle = RUNNING(1)`, and releases `cid`.
- **Strict lock hierarchy:** No thread ever acquires `sup_lock` while holding an actor turn (`sched_state == RUNNING/RESCHED`). Therefore no deadlock cycle is possible.

### 3.4 Quiescent Graceful Shutdown Theorem
- `in_flight` is incremented *before* publishing `slot.seq` on send and decremented on pop/drain.
- `queued_actors` is incremented *before* pushing `aid` to the ready queue and decremented *after* `active_workers` is incremented by the claiming worker.
- `active_workers` is incremented *before* popping the ready queue and decremented *only at the very end* of `mt_worker_release` (after any re-enqueue or crash/supervision side effects).
- Consequently, whenever any message is in transit, queued, or being processed, `in_flight + queued_actors + active_workers >= 1`. When `mt_sys_shutdown_graceful(rt)` sets `shutdown = 1`, workers exit cleanly once `active_workers == 0 && queued_actors == 0 && in_flight == 0` (double-checked across `atomic_fence`), with zero dropped messages and zero hangs.

---

## 4. Mode Selection & Deterministic / WASM Fallback

| Mode | Trigger | `mt_is_multithreaded` | `mt_worker_count` | Behavior |
|---|---|---|---|---|
| `MT_MODE_MULTITHREADED (1)` | Default when `cpu_count() > 1` (or `ULTRA_ACTOR_THREADS=N > 1`) | `1` | `N` (`2..64`) | Spawns `N` OS worker threads via `thread_spawn`; lock-free MPMC work sharing across cores |
| `MT_MODE_SINGLE (0)` | `cpu_count() <= 1` (WASM/WASI) or `ULTRA_ACTOR_THREADS=1` or `mt_sys_new_with_workers(..., 1)` | `0` | `1` | Inline execution on calling thread; zero `thread_spawn` calls executed |
| `MT_MODE_DETERMINISTIC (2)` | `mt_sys_new_deterministic(..., seed)` | `0` | `1` | Inline single-threaded execution with `xorshift64*` deterministic ready-actor selection and FNV-1a execution digest (`mt_sys_digest`) |

---

## 5. Verification Plan
1. **Inline `lib/actor/mt_runtime.ultra` tests** (run automatically by `ultrac test --native lib` in `scripts/selfhost-verify.sh` Gate 3 under `env -i PATH=""`):
   - Default mode detection (`cpu_count()`), explicit worker counts, single-thread fallback, and deterministic mode bit-identical replay digest across runs.
   - Concurrent multi-thread fan-out/fan-in across `cpu_count()` OS workers proving zero lost messages, strict per-actor FIFO ordering, and multi-worker turn distribution.
   - Multi-threaded RPC (`mt_call` / `mt_reply` / `mt_actor_recv_reply`) under concurrent callers.
   - Multi-threaded OTP supervision (`SUP_ONE_FOR_ONE`, `SUP_ONE_FOR_ALL`, `SUP_REST_FOR_ONE`, window escalation, links `MT_MSG_EXIT`, monitors `MT_MSG_DOWN`) with concurrent crash injection & generation verification.
   - Graceful shutdown quiescence (`mt_sys_shutdown_graceful`) with chained multi-hop actor pipelines.
2. **Existing regression suites:** All `lib/` tests (`>= 368`), `ultrac test --native --lib-dir lib tests`, `examples/ultrahttp_actors/tests/suite.ultra` (`167 states exhaustive:true`), `examples/ultrakv_otp/tests/suite.ultra` (`447 states exhaustive:true`).
3. **Self-Hosted S3 multi-core scaling proof:** Standalone CPU-bound actor fan-out benchmark comparing `1` worker vs `cpu_count()` workers on `macos-arm64` S3 demonstrating genuine wall-clock parallel speedup.
4. **Bootstrap & zero-toolchain parity:** `S0 -> S1 -> S2 == S3` (both Rust S0 and pinned v0.83.0 seed), `scripts/selfhost-verify.sh` (8/8), `scripts/test_bootstrap.py` (51/51), `scripts/test_bootstrap_linux.py` (9/9), and empty `nm -u` on non-threaded S3 `ultrac`.
