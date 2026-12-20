# UltraLang `v0.83.0`

**You don't write UltraLang. Your AI agents do.**

*Smalltalk's living image × Lisp Machine self-modification × Spock's formal verification — engineered from scratch as a native software substrate for AI agents.*

UltraLang is **1000% for AI agents, not humans.** You will not find syntax tutorials, grammar tables, or compiler-flag walls in this README — because humans never have to write a line of it. You describe what your system must do, what invariants must never break, and what performance budgets matter. Your AI agents write, formally verify, trace, compile, hot-swap, and ship native software at machine speed.

```sh
curl -fsSL https://ultra.leostera.dev/install.sh | sh
```

---

## Six Superpowers Your Agents Give You

### 1. Living Software That Safely Evolves While Running
*Smalltalk × Lisp Machine, with guardrails.*

Agents don't have to stop your app, recompile a giant toolchain, and wipe live memory just to ship a change. UltraLang processes expose a live control plane where agents inspect state, verify schema compatibility, and **hot-swap running code without dropping state or restarting** — backed by **O(1) instant rollback** across 16 epochs and BLAKE3-verified checkpoints.

Parallel teams of agents have booted blank windows and live-evolved a playable arcade shooter (*Galaga* with synthesized SFX & chiptune), a raycasting FPS (*ULTRA // BELOW*), and an HTTP tool-calling coding harness while the programs stayed running.

### 2. Spock Mode: Exhaustive Mathematical Proof Before Execution
*Stop hoping agent patches didn't break an edge case.*

Before an agent deploys or hot-swaps a state machine, UltraLang's built-in **Cone-of-Influence (COI) model checker** explores reachable protocol states and checks your invariants mathematically. If a patch can leak a resource, create a dangling reference, or violate a conservation law, UltraLang blocks it and hands the agent the **exact shortest counterexample trace**.

And it **never fakes a proof**: whenever a model exceeds exhaustive bounds, both the host checker and the self-hosted checker honestly report `exhaustive:false`. Across all 36 bundled applications (`28,545` verified states), 31 are exhaustively proven and 5 are explicitly flagged as bounded.

### 3. 10-Target Any-Arch → Any-Arch Zero-`cc` Cross-Compilation
*Emit every platform in 16 milliseconds. Zero `cc`, zero `ld`, zero `libc`, `PATH=""`.*

UltraLang compiles itself and your software with **0 Rust, 0 C, 0 `cc`, 0 `ld`, 0 `codesign`, 0 `libc`, and an empty `PATH=""`**. One command — `--target all` — emits **all 10 native & portable targets in `15.96–16.5 ms`**:

- **Apple:** Signed **macOS ARM64** Mach-O, signed **macOS x86-64** Mach-O, and **macOS Universal Fat Mach-O** (`0xCAFEBABE`, live `arch -arm64` & `arch -x86_64`)
- **Linux:** Static **Linux ARM64**, **Linux x86-64**, and **Linux RISC-V 64** (`RV64IM+D` ELF64)
- **Windows:** **Windows x86-64** PE32+ and **Windows ARM64** PE32+
- **Web & Sandbox:** **WebAssembly 1.0** (`.wasm` — **`2,667 B`** total with embedded source capsule, compiled in **`4.2 ms`**) and **WASI Preview 1** (`.wasi.wasm`)
- **Self-Replicating Source Capsules (`pull`):** Every binary embeds a BLAKE3-verified `UPUL` source capsule. Recover exact source from any running process or binary (`1-bit` tampering is rejected immediately) and rebuild to the **exact bit-for-bit identical SHA-256** — even cross-compiling a signed Apple Silicon binary from inside a live Linux RISC-V container or WASI runtime.

### 4. Ultra-OTP Supervision Trees, Typed `protocol`s & Time-Travel Chaos
*Erlang/OTP fault tolerance meets FoundationDB chaos testing — in ~2.2 MiB of RAM.*

- **Token-Efficient Typed Actor Protocols ([RFD0007](docs/rfds/RFD0007-typed-actor-protocols.md)):** Compile-time-checked `protocol`s, zero-cost nominal `Ref<P>` handles, exhaustive `pmatch` / `pmatch_env` envelope destructuring, and additive-only live hot-swap wire safety — erasing completely to `i64` PIDs with zero heap allocation.
- **Full Ultra-OTP Supervision:** Cooperative stackless fibers, links, monitors, named `ActorRegistry` auto-cleanup, `Supervisor` / `DynamicSupervisor`, and direct-syscall `kqueue` / `epoll` reactors — powering `ultrakv_otp` (**`75.9k PUT/s`** in **`2.20 MiB` RSS**, **`0.936 ms`** live kill-and-recover with **`0` dropped writes**) and `ultrahttp_actors` (**`72.6k–78.7k req/s`** in **`2.27–2.56 MiB` RSS**, **#1** memory efficiency at **`28.3k–34.7k req/s/MiB`**).
- **Deterministic Simulation Testing (`lib/std/dst` & `lib/fiber/dst`):** Seeded virtual clocks, fault-injecting networks, crash/torn-write disks, bit-for-bit replay from a single seed, and automatic delta-shrinking (`24 → 2` steps).

### 5. `UltraTrace` ([RFD0009](docs/rfds/RFD0009-ultratrace-usdt-and-flight-recorder.md)): Zero-SIP, Zero-Overhead Observability
*Production-grade CPU, allocation, and probe tracing — without disabling macOS SIP or linking external profilers.*

- **Dormant `0`-cycle `probe` tracepoints:** Compact 4-token `probe` statements compile to a single architectural `nop` when tracing is off.
- **Zero-SIP Flight Recorder (`ULTRA_TRACE`):** Flip one environment variable (`time`, `alloc`, `trace.json`, or `flame.folded`) to capture lock-free Top-10 self-time, exact per-function allocator attribution (`B/call`), Perfetto / Chrome Trace JSON, and folded FlameGraph stacks across all 10 targets.
- **Native OS Profiler Integration:** Pure-UltraLang emission of **Linux ELF `.note.stapsdt` USDT probes** (for `bpftrace` / `perf`) and **macOS Mach-O `LC_SYMTAB` symbol tables** (for Apple `Instruments`, `sample`, `nm`, and `atos`).

### 6. #1 LLM Token Efficiency & 12 Modular `./lib/` Packages
*Fewer real tokens than Python and TypeScript — with native speed and formal proofs.*

- **Compact, Zero-Ceremony Design:** Compact `fmt` / `println`, `pmatch_env` envelope destructuring, `lib/net/server` (`HttpServer`), and zero-manifest hierarchical imports cut UltraLang's 5-task **`o200k_base` BPE** footprint by **`-35.4%`** (`2,659 → 1,717` tokens) — beating **Python (`1,731`)**, **TypeScript (`1,792`)**, **Go (`1,968`)**, **Elixir (`2,571`)**, **Zig (`2,977`)**, **Rust (`3,774`)**, and **C (`4,146`)**.
- **12 Pure-UltraLang `./lib/` Packages (`78` modules, `358/358` native tests, zero C runtime deps):** `std`, `web`, `crypto`, `encoding`, `binfmt`, `compiler`, `fiber`, `actor`, `net`, `auth`, `storage`, and `trace` — auto-discovered with zero manifest boilerplate.

---

## `v0.83.0` Headline Benchmarks

Verified on Apple M4 Pro & Mac Studio across `v0.81 → v0.83.0`. See **[`docs/benchmarks/v083.md`](docs/benchmarks/v083.md)** for the full dossier — including honest engineering gaps (single-core `ultragrep` vs multi-core `rg`, file-slurp RSS vs streaming stdin, LLVM scalar ceiling on `fib(38)`, single-core `kqueue` scaling, and the tiny `+1.34 B/req` 500k soak residual).

| Benchmark | `v0.83.0` Result | Context |
| --- | --- | --- |
| **5-Task `o200k_base` BPE Tokens** | **`1,717` tokens** (`-35.4%`) | **#1 overall** — beats Python (`1,731`), TS (`1,792`), Go (`1,968`), Rust (`3,774`), C (`4,146`) |
| **10-Target Cross-Compile (`--target all`)** | **`15.96–16.5 ms`** | All 10/10 OS/arch binaries in one shot under `env -i PATH=""` |
| **WASM Bundle & Compile Latency** | **`2,667 B`** (`1,659 B` WASM + `1,008 B` `UPUL`) in **`4.2 ms`** | **`2.89×` smaller** via helper DCE; **`31×–2,710×` faster** than clang/rustc/Zig/Emscripten |
| **10 Drop-In POSIX CLIs (`2,273/2,273`)** | **Beats system tools on 8/10 primary workloads** | `ultraawk` `8–17×`, `ultrawc` `9.3×`, `ultrased` `8.9×`, `ultradiff` `2.3–7.6×`, `ultrashasum` `4.4×` (`1.02×` `openssl`), `ultrafind` `3.2×`, `ultrajq` `2.0×`, `ultragrep` alt **`51.6×`** |
| **Zero-`cc` `ultrac_s3` Native Kernels** | **Heapsort `42.2×–64.5×`**, NEON **`65.5 GiB/s`**, HW SHA-256 **`1,145 MiB/s`** | Zero-`cc` `ultrasort` beats `/usr/bin/sort -n`; `zlib` inflate **`405 MiB/s` (`3.68×`)**; streaming stdin RSS **`1.66 MiB` (`60×` lower)** |
| **`ultrahttp_actors` (HTTP/1.1)** | **`72.6k–78.7k req/s`** in **`2.27–2.56 MiB` RSS** | **`28.3k–34.7k req/s/MiB`** — **#1 overall**, beating Rust (`19.7k`) & C (`14.9k`) |
| **`ultrakv_otp` (3-Node OTP Quorum KV)** | **`75.9k PUT/s`** in **`2.20 MiB` RSS** | **`0.936 ms`** live kill-and-recover, **`0` dropped writes**; beats 12-core Go/Bun/Node/Elixir/Python |
| **`lib/storage` BLAKE3-64 WAL** | **`1.115M PUT/s`** | **`1.97×` faster** than batched SQLite WAL (`ext:0`) |

---

## What UltraLang Is — and Is Not

| UltraLang **IS** | UltraLang **IS NOT** |
| --- | --- |
| A native, verifiable, traceable, live-evolving software substrate purpose-built for AI coding agents | A language meant for humans to hand-write in an editor |
| Honest about formal verification (`exhaustive:true` when proven, `exhaustive:false` whenever bounded) and honest about benchmark gaps | A magic theorem prover or cherry-picked benchmark whitepaper |
| Self-hosting, zero-toolchain (`0` `cc`, `0` `libc`), deterministic across 10 CPU and WebAssembly targets | A thin wrapper over LLVM, GCC, Python, or Node |
| Proven on 36 real applications, 12 pure-UltraLang `./lib/` packages (`78` modules, `358/358` native tests), and `2,273/2,273` POSIX drop-in tests | A toy kernel or vaporware demo |

Want to watch live hot-swapping, Spock-mode proofs, Chaos DST shrinking, and in-browser `Stackless Fiber → WASM` compilation interactively? Explore the **Zero-Static-HUD HTML-in-Canvas pure-UltraLang WASM Playground** in [`sites/ultra.leostera.dev`](sites/ultra.leostera.dev) (live at **[ultra.leostera.dev](https://ultra.leostera.dev)**).

---

## Give It To Your Agent

Point any coding agent at this repo with one sentence:

> **"Read `.agents/AGENTS.md` and run `ultra spec`."**

- **For your AI agents:** [`.agents/AGENTS.md`](.agents/AGENTS.md) — complete technical manual, CLI/toolchain reference, module system, stdlib catalog, soundness boundaries, and release ledger.
- **For benchmarks & honest gaps:** [`docs/benchmarks/v083.md`](docs/benchmarks/v083.md) — full `v0.83.0` benchmark dossier.
- **For humans exploring interactively:** [`sites/ultra.leostera.dev`](sites/ultra.leostera.dev) — interactive Canvas demo & live WASM playground.
