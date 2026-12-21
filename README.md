# UltraLang `v0.83.0`

**You don't write UltraLang. Your AI agents do.**

*Smalltalk's living image × Lisp Machine self-modification × Spock's formal verification — engineered from scratch as a native software substrate for AI agents.*

UltraLang is **1000% for AI agents, not humans.** You will not find syntax tutorials, grammar tables, or compiler-flag walls in this README — because humans never have to write a line of it. You describe what your system must do, what invariants must never break, and what performance budgets matter. Your AI agents write, formally verify, trace, compile, hot-swap, and ship native software at machine speed.

## Pure-Ultra source toolchain

The primary toolchain is now **native `ultra` + self-hosted `ultrac`**, bootstrapped
by [`tools/ultraboot/`](tools/ultraboot/) from the unchanged, authenticated
host-specific v0.83.0 seed. No retired host-language toolchain or wrapper is used.

[Primary CI and source-bootstrap instructions](tools/ultraboot/ci/README.md)
cover **macOS ARM64, Linux ARM64 and Linux x86_64**. Every host verifies fresh
S0→S1→S2==S3, ten targets, installed-only regeneration, a dynamically discovered
435-test corpus, and real native CLI routes plus a second 435-test native CLI
corpus. The count is an observed baseline, not a discovery limit.

After a successful proof, use its actual binaries (not a renamed compiler):

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ULTRA=/absolute/proof/current-s3/native-cli/ultra-S3
ULTRAC=/absolute/proof/bootstrap/stages/S3
"$ULTRA" spec
"$ULTRA" build examples/ultrawc -o /some/new/external/ultrawc
"$ULTRA" run examples/ultrawc -- -l input.txt
"$ULTRA" test lib tests/lang tests/compiler
"$ULTRAC" build --native --target all examples/ultrawc --lib-dir lib -o /some/new/external/prefix
```

`ultra test` uses `ULTRA_LIB_PATH`, not `--lib-dir`. Negative fixture trees are
not positive test roots. `ultra live` is scalar-register **ULIV checkpoint**
init/inspect/swap/rollback, not a PID/socket service. Process benchmarks sample
spawn/execute/wait, not compilation or JIT calls. Unsupported legacy options fail
closed; see the [agent manual](.agents/AGENTS.md) for honest boundaries.

Release CI builds verified artifacts through the same native matrix. This
source cutover does not create tags, republish historical releases, change the
published installer, or invent a `bin/ultra` alias in compiler capsules.

---

## Six Superpowers Your Agents Give You

### 1. Living Software That Safely Evolves While Running
*Smalltalk × Lisp Machine, with guardrails.*

Pure-Ultra `std/live` provides schema compatibility, state-preserving migration,
**O(1) rollback** across a bounded epoch history, and verified checkpoints. The
native CLI exposes this through explicit `ultra live` checkpoint commands.
Checkpoint writes are cooperative single-writer operations, not crash-atomic,
durable, or CAS storage. Historical running-process demonstrations below used
the retired live service; the native CLI does not claim that PID/socket API.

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
- **Web & Sandbox:** **WebAssembly 1.0** (`.wasm` — **`88 B`** stripped `fib` beating Rust `98 B` & Clang `108 B`; **`1,573 B`** stripped / **`2,584 B`** +UPUL kernel beating `rustc -z` `2,333 B`) and **WASI Preview 1** (`.wasi.wasm`)
- **Self-Replicating Source Capsules (`pull`):** Every binary embeds a BLAKE3-verified `UPUL` source capsule. Recover verified embedded source from a binary (`1-bit` tampering is rejected immediately) and rebuild to the **exact bit-for-bit identical SHA-256** — even cross-compiling a signed Apple Silicon binary from inside a live Linux RISC-V container or WASI runtime.

### 4. Ultra-OTP Supervision Trees, Typed `protocol`s & Time-Travel Chaos
*Erlang/OTP fault tolerance meets FoundationDB chaos testing — in ~2.2 MiB of RAM.*

- **Token-Efficient Typed Actor Protocols ([RFD0007](docs/rfds/RFD0007-typed-actor-protocols.md)):** Compile-time-checked `protocol`s, zero-cost nominal `Ref<P>` handles, exhaustive `pmatch` / `pmatch_env` envelope destructuring, and additive-only live hot-swap wire safety — erasing completely to `i64` PIDs with zero heap allocation.
- **Full Ultra-OTP Supervision:** Cooperative stackless fibers, links, monitors, named `ActorRegistry` auto-cleanup, `Supervisor` / `DynamicSupervisor`, and direct-syscall `kqueue` / `epoll` reactors — powering `ultrakv_otp` (**`92,753 GET/s` · `90,419 PUT/s`** at `p=1`, **`740,714 GET/s` · `631,345 PUT/s`** at `p=16`, **`0.000 B/req`** 500k soak, **`0.936 ms`** live kill-and-recover with **`0` dropped writes**) and `ultrahttp_actors` (**`97,292 req/s`** `p=1` / **`764,121 req/s`** `p=16` on 1 core — beating BOTH C `kqueue` and Rust Hyper with **`0.000 B/req`** 500k soak).
- **Deterministic Simulation Testing (`lib/std/dst` & `lib/fiber/dst`):** Seeded virtual clocks, fault-injecting networks, crash/torn-write disks, bit-for-bit replay from a single seed, and automatic delta-shrinking (`24 → 2` steps).

### 5. `UltraTrace` ([RFD0009](docs/rfds/RFD0009-ultratrace-usdt-and-flight-recorder.md)): Zero-SIP, Zero-Overhead Observability
*Production-grade CPU, allocation, and probe tracing — without disabling macOS SIP or linking external profilers.*

- **Dormant `0`-cycle `probe` tracepoints:** Compact 4-token `probe` statements compile to a single architectural `nop` when tracing is off.
- **Zero-SIP Flight Recorder (`ULTRA_TRACE`):** Flip one environment variable (`time`, `alloc`, `trace.json`, or `flame.folded`) to capture lock-free Top-10 self-time, exact per-function allocator attribution (`B/call`), Perfetto / Chrome Trace JSON, and folded FlameGraph stacks across all 10 targets.
- **Native OS Profiler Integration:** Pure-UltraLang emission of **Linux ELF `.note.stapsdt` USDT probes** (for `bpftrace` / `perf`) and **macOS Mach-O `LC_SYMTAB` symbol tables** (for Apple `Instruments`, `sample`, `nm`, and `atos`).

### 6. #1 LLM Token Efficiency & 12 Modular `./lib/` Packages
*Fewer real tokens than Python and TypeScript — with native speed and formal proofs.*

- **Compact, Zero-Ceremony Design:** Compact `fmt` / `println`, `pmatch_env` envelope destructuring, `lib/net/server` (`HttpServer`), and zero-manifest hierarchical imports cut UltraLang's 5-task **`o200k_base` BPE** footprint by **`-35.4%`** (`2,659 → 1,717` tokens) — beating **Python (`1,731`)**, **TypeScript (`1,792`)**, **Go (`1,968`)**, **Elixir (`2,571`)**, **Zig (`2,977`)**, **Rust (`3,774`)**, and **C (`4,146`)**.
- **Pure-UltraLang `./lib/` packages (currently `377/377` native library tests, zero C runtime deps):** `std`, `web`, `crypto`, `encoding`, `binfmt`, `compiler`, `fiber`, `actor`, `net`, `auth`, `storage`, and `trace` — auto-discovered with zero manifest boilerplate.

---

## Audited Mac Studio Benchmarks (`c84c86e`)

Independently audited on Mac Studio across **`122` gated cells**, **`5,898,240` timed + `7.5M` soak replies**, **`0` errors**, **`S2 == S3`**, and **`nm -u` empty**. See **[`docs/benchmarks/c84c86e.md`](docs/benchmarks/c84c86e.md)** (and baseline [`docs/benchmarks/v083.md`](docs/benchmarks/v083.md)) for the full scorecard — including honest engineering gaps (`ultragzip -6` S3 `+23.9%` archive size / `+5.7%` time vs Apple `gzip`, `sum_primes(1M)` vs Go, single-core `ultragrep` on huge trees vs multi-threaded `rg`, single-worker `kqueue` vs multi-worker scaling, and LLM zero-pretraining spec-context overhead).

| Benchmark | Audited `c84c86e` Result | Standing |
| --- | --- | --- |
| **WASM Bundle Size (`--strip` / `+UPUL`)** | **`88 B`** `fib` (`250 B` +UPUL) · **`118 B`** `collatz` · **`333 B`** `mandelbrot` (`6.76 ms`) · **`1,573 B`** kernel | **Beats Rust (`98 B`), Clang (`108 B`) & `rustc -z` (`2,333 B`)**; `13.1×` faster compile than Clang (`88.5 ms`) |
| **Scalar Compute (Zero-`cc` `ultrac`)** | **`126.5 ms`** `fib(38)` (`17` ARM64 insns) · `68.2 ms` `sum_primes(1M)` | **Beats BOTH `clang -O3` (`126.7 ms`) & `rustc -O` (`129.4 ms`)**; Go leads `sum_primes` (`58.7 ms`) |
| **`ultrahttp_actors` (1w, `c=64`, `0` errors)** | **`97,292 req/s`** (`p=1`) · **`764,121 req/s`** (`p=16`) · **`0.000 B/req`** 500k soak | **Beats C `kqueue` (`92,871` / `310,465`) & Rust Hyper (`90,075` / `266,128`)** — `2.46×` C & `2.87×` Rust at `p=16` |
| **`ultrakv_otp` (3-Node OTP Quorum KV)** | **`92,753 GET/s` · `90,419 PUT/s`** (`p=1`) · **`740,714` / `631,345`** (`p=16`) | **`0.000 B/req`** 500k soak · **`0.936 ms`** live kill-and-recover · **`0` dropped writes** |
| **100 MiB Zero-`cc` S3 Streaming CLIs** | **`ultragrep` `23.43 ms` / `1.70 MiB`** · **`ultrashasum` `61.79 ms` / `1.56 MiB`** · **`ultrawc` `76.6 ms` / `1.41 MiB`** | **Beats `ripgrep` (`29.20 ms` / `5.16 MiB`), `openssl` (`72.71 ms`), & Apple `wc` (`295.2 ms` / `2.47 MiB`)**; `ultragzip -6` AOT `299.18 ms` (`1.20×` Apple `gzip`) |
| **5-Task `o200k_base` BPE Tokens** | **`1,717` tokens** (`-35.4%`) | **#1 of 8 languages** — fewer than Python (`1,731`), TS (`1,792`), Go (`1,968`), Rust (`3,774`), C (`4,146`) |
| **10-Target Cross-Compile (`--target all`)** | **`15.96–16.5 ms`** | All 10/10 OS/arch binaries in one shot under `env -i PATH=""` |
| **`lib/storage` BLAKE3-64 WAL** | **`1.115M PUT/s`** · **`6.33M GET/s`** | **`1.97×` faster** than batched SQLite WAL (`ext:0`, pure UltraLang) |

---

## What UltraLang Is — and Is Not

| UltraLang **IS** | UltraLang **IS NOT** |
| --- | --- |
| A native, verifiable, traceable, live-evolving software substrate purpose-built for AI coding agents | A language meant for humans to hand-write in an editor |
| Honest about formal verification (`exhaustive:true` when proven, `exhaustive:false` whenever bounded) and honest about benchmark gaps | A magic theorem prover or cherry-picked benchmark whitepaper |
| Self-hosting, zero-toolchain (`0` `cc`, `0` `libc`), deterministic across 10 CPU and WebAssembly targets | A thin wrapper over LLVM, GCC, Python, or Node |
| Historical application/differential evidence plus a current `435/435` pure-Ultra primary corpus on each supported native host | A toy kernel or vaporware demo |

Want to watch live hot-swapping, Spock-mode proofs, Chaos DST shrinking, and in-browser `Stackless Fiber → WASM` compilation interactively? Explore the **Zero-Static-HUD HTML-in-Canvas pure-UltraLang WASM Playground** in [`sites/ultra.leostera.dev`](sites/ultra.leostera.dev) (live at **[ultra.leostera.dev](https://ultra.leostera.dev)**).

---

## Give It To Your Agent

Point any coding agent at this repo with one sentence:

> **"Read `.agents/AGENTS.md` and run `ultra spec`."**

- **For your AI agents:** [`.agents/AGENTS.md`](.agents/AGENTS.md) — current native CLI/toolchain reference, module system, library map and soundness boundaries; historical releases remain in Git and RFDs.
- **For the primary pure-Ultra toolchain:** [`tools/ultraboot/README.md`](tools/ultraboot/README.md) — pinned-seed native adapters, deterministic ten-target packages, installed-only regeneration and automatic three-host CI with real native CLI proofs.
- **For benchmarks & honest gaps:** [`docs/benchmarks/c84c86e.md`](docs/benchmarks/c84c86e.md) — full audited Mac Studio `c84c86e` scorecard (and baseline [`docs/benchmarks/v083.md`](docs/benchmarks/v083.md)).
- **For humans exploring interactively:** [`sites/ultra.leostera.dev`](sites/ultra.leostera.dev) — interactive Canvas demo & live WASM playground.
