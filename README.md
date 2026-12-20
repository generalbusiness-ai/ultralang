# UltraLang

**You don't write UltraLang. Your AI agents do.**

*Smalltalk's living image × Lisp Machine self-modification × Spock's formal verification — engineered from scratch as a native software substrate for AI agents.*

UltraLang is **1000% for AI agents, not humans.** You will not find syntax tutorials, grammar tables, or compiler-flag walls in this README — because humans never have to write a line of it. You describe what your system must do, what invariants must never break, and what budgets matter. Your AI agents write, formally verify, compile, hot-swap, and ship native software at machine speed.

---

## Five Superpowers Your Agents Give You

### 1. Living Software That Safely Evolves While Running
*Smalltalk × Lisp Machine, with guardrails.*

Agents don't have to stop your app, recompile a giant toolchain, and wipe live memory just to ship a change. UltraLang processes expose a live control plane where agents inspect state, verify schema compatibility, and **hot-swap running code without dropping state or restarting** — backed by **O(1) instant rollback** across 16 epochs and BLAKE3-verified checkpoints.

This isn't theoretical: parallel teams of agents booted blank windows and live-evolved a playable arcade shooter (*Galaga* with synthesized SFX & chiptune), a raycasting FPS (*ULTRA // BELOW*), and an HTTP tool-calling coding harness while the programs stayed running.

### 2. Spock Mode: Mathematical Proof Before Execution
*Stop hoping agent patches didn't break an edge case.*

Before an agent deploys or hot-swaps a state machine, UltraLang's built-in **Cone-of-Influence (COI) model checker** explores reachable protocol states and checks your invariants mathematically. If a patch can leak a resource, create a dangling reference, or violate a conservation law, UltraLang blocks it and hands the agent the **exact shortest counterexample trace**.

And it **never fakes a proof**: whenever a model exceeds exhaustive bounds (container cap, parameter domain, or state budget), both the Rust checker and the self-hosted checker honestly report `exhaustive:false`. Across all 36 bundled apps (`28,545` verified states), 31 are exhaustively proven and 5 are explicitly flagged as bounded.

### 3. Self-Replicating, Zero-Toolchain Binaries
*Send one signed binary across the network. No compiler install required.*

UltraLang compiles itself with **0 Rust, 0 C, 0 `cc`, 0 `ld`, 0 `codesign`, 0 `libc`, and `PATH=""`**. Every binary carries its own BLAKE3-verified source capsule and self-hosting compiler inside it:

- **Unpack & verify (`pull`):** Recover the exact source from any running process or compiled binary (`1-bit` tampering is rejected immediately), then rebuild it to the **exact bit-for-bit identical SHA-256 hash**.
- **10 native & portable zero-`cc` targets — plus `--target all` in one shot:** Emit signed **macOS ARM64** Mach-O, signed **macOS x86-64** Mach-O (live Rosetta 2 + `codesign -v`), **macOS Universal** Fat Mach-O (`0xCAFEBABE`, live `arch -arm64` & `arch -x86_64`), **Linux ARM64** ELF64, **Linux x86-64** ELF64, **Linux RISC-V 64** (`RV64IM+D` ELF64 `EM_RISCV=243`), **Windows x86-64** PE32+ (`0x8664`), **Windows ARM64** PE32+ (`0xAA64`), **WebAssembly 1.0** (`.wasm`), and **WASI Preview 1** (`.wasi.wasm`) — or emit **ALL 10 targets in a single `ultrac build --native --target all` invocation under `env -i PATH=""`** (**`16.5 ms`** for `ultrawc`, **`718.0 ms`** for the entire self-hosting `ultrac` compiler!).
- **Bit-for-bit any-arch → any-arch determinism:** `S2 == S3` across native targets, `S1[ARM64] == S2[WASM]` inside WebAssembly, a WASI build cross-compiling a signed Apple Silicon Mach-O bit-for-bit identically to native ARM64, AND a live `linux-riscv64` RISC-V Docker container self-compiling a signed Apple Silicon `macos-arm64` binary with the **exact bit-for-bit identical SHA-256**!

### 4. Time-Travel Chaos Built In (Deterministic Simulation Testing)
*FoundationDB & TigerBeetle-style fault injection, out of the box.*

Storage engines and distributed systems fail in the ugly gaps: power loss mid-write, torn disk sectors, silent bit-rot, dropped packets, and asymmetric network partitions. UltraLang ships pure deterministic simulation frameworks (`lib/std/dst` and `lib/fiber/dst`) with seeded PRNGs, virtual clocks, fault-injecting networks, crash/torn-write disk simulation, and deterministic fiber/actor scheduling.

When an agent hits a bug under chaos, it replays **bit-for-bit from a single seed** and automatically **delta-shrinks the failure to a minimal reproducer** (e.g., shrinking a 24-step WAL crash bug down to 2 steps, then validating the fix across `1,000/1,000` seeds).

### 5. 10× Cheaper, Faster Agent Loops at Native Speed
*Built for how LLMs actually read, edit, and iterate — without giving up native performance.*

- **Drastically fewer tokens:** Zero-ceremony hierarchical modules (**~10× fewer module tokens** than Rust), typed actor `protocol` declarations (**`4.05×` fewer tokens** than Rust Actix — `20` vs `81` tokens), and compact canonical IR produce **3.4×–3.95× smaller programs than C11** in double-blinded LLM evaluations.
- **Instant feedback loops:** **`16.5 ms`** to cross-compile a CLI to **all 10 targets at once (`--target all`)**, sub-millisecond checks, `229/229` Cargo tests, and **`343/343` inline library tests** across **11 modular `./lib/` packages** (74 modules, including zero-registration `lib/net`, `lib/auth`, and `lib/storage`) running natively in ~1.88 s (plus first-class `ultrac test --dst`).
- **Typed Actor Protocols (`4.05×` Fewer Tokens, Zero Runtime Alloc), Stackless Fibers & Full Ultra-OTP (`37.3k req/s` Self-Healing Replicated KV in `1.88 MB RSS`, Zero `cc`/`libc`):** Agents declare compile-time-proven actor `protocol`s with zero-cost nominal `Ref<P>` handles, checked `psend`/`pcall`, exhaustive `pmatch` (exact missing-variant diagnostics), and additive-only live hot-swap wire safety — erasing completely to `i64` PIDs with zero heap allocation across both Rust and all 6 self-hosted zero-`cc` targets. Paired with cooperative `fiber` coroutines, full Erlang/OTP supervision trees (links, monitors, named `ActorRegistry` auto-cleanup, `Supervisor`/`DynamicSupervisor`, self-healing `WorkerPool`), and direct-syscall `kqueue`/`epoll` event loops:
  - **`examples/ultrakv_otp/`** (36th flagship app): Zero-`cc` 3-node replicated KV cluster combining typed protocols (`KvMsg`/`AdminMsg` + `Ref<P>` + `psend`/`pcall` + exhaustive `pmatch`), full Ultra-OTP supervision + anti-entropy resync, Spock-verified `state KvCluster` (**`447` states, `exhaustive:true`, `ext:0`**), 1,000-seed `FiberDst` chaos (**`4,882` recoveries, `0` lost writes**), and a direct-syscall HTTP/1.1 server hitting **`37,300 req/s`** in **`1.88 MB RSS`** while surviving live `GET /kill/1` & `GET /kill/0` crashes with **0 data loss**.
  - **`examples/ultrahttp_actors/`**: Concurrent stackless-fiber + typed-actor HTTP/1.1 server hitting **`36,216 req/s`** on macOS ARM64 `kqueue` in **`2.41 MB RSS`** and **`28,843 req/s`** on Linux x86-64 `epoll` (`alpine:3.20`), immune to slow-loris head-of-line blocking, with **`167/167`** states exhaustively proven.
- **Proven native speed on real software:** All **10/10 POSIX/macOS drop-in Unix utilities** pass **`2,273/2,273`** byte-for-byte differential torture tests against Apple `/usr/bin/*` — compiling together in **~264 ms** with zero `libc` — and beat the system tools across the board:
  - `ultragrep` (`318/318`): **7×–108× faster** than `/usr/bin/grep` and faster than **`ripgrep`** on 9/10 benchmarks
  - `ultradiff` (`251/251`): **9.5×–40× faster** than `/usr/bin/diff`
  - `ultrawc` (`165/165`): **5×–21.7× faster** than `/usr/bin/wc`
  - `ultrased` (`315/315`): **2.4×–18.2× faster** than `/usr/bin/sed`
  - `ultraawk` (`202/202`): **12.6×–14.5× faster** than `/usr/bin/awk`
  - `ultrashasum` (`174/174`): **1,420 MiB/s** SHA-256 (`4.45×`) & **461 MiB/s** pure-UltraLang SHA-512 (`1.28×` C)
  - `ultrasort` (`261/261`), `ultrafind` (`232/232`), `ultratar` (`211/211`), `ultragzip` (`144/144`): beating system tools across every benchmarked operation.

---

## What UltraLang Is — and Is Not

| UltraLang **IS** | UltraLang **IS NOT** |
| --- | --- |
| A native, verifiable, live-evolving software substrate purpose-built for AI coding agents | A language meant for humans to hand-write in an editor |
| Honest about formal verification (`exhaustive:true` when proven, `exhaustive:false` whenever bounded) | A magic theorem prover claiming unbounded proofs where only bounded search ran |
| Self-hosting, zero-toolchain (`0` `cc`, `0` `libc`), deterministic across CPU and WebAssembly targets | A thin wrapper over LLVM, GCC, Python, or Node |
| Proven on 36 real applications (including `ultrakv_otp` `37.3k req/s`, `1.88 MB RSS` self-healing OTP KV cluster & `ultrahttp_actors` `36.2k req/s`), **10 zero-`cc` cross-compilation targets** (`--target all`), 11 modular `./lib/` packages (74 modules, `343/343` native tests), and 2,273/2,273 POSIX drop-in tests | A toy benchmark kernel or vaporware whitepaper |

Want to watch live hot-swapping, Spock-mode proofs, Chaos DST shrinking, and in-browser `Stackless Fiber → WASM` compilation interactively? Explore the **Zero-Static-HUD HTML-in-Canvas pure-UltraLang WASM Playground** in [`sites/ultra.leostera.dev`](sites/ultra.leostera.dev) (live at **[ultra.leostera.dev](https://ultra.leostera.dev)**).

---

## Give It To Your Agent

Point any coding agent at this repo with one sentence:

> **"Read `.agents/AGENTS.md` and run `ultra spec`."**

- **For your AI agents:** [`.agents/AGENTS.md`](.agents/AGENTS.md) — complete technical manual, CLI/toolchain reference, module system, stdlib catalog, soundness boundaries, and release ledger.
- **For humans exploring interactively:** [`sites/ultra.leostera.dev`](sites/ultra.leostera.dev) — interactive Canvas demo & visual showcase.
