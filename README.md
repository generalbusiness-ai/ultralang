# UltraLang

A self-hosted systems language that brings Smalltalk liveness, Erlang supervision, and TLA+-style model checking to standalone native binaries — compiled with zero external toolchains.

[Website](https://ultra.leostera.dev) · [Examples](https://ultra.leostera.dev/examples) · [Benchmarks](https://ultra.leostera.dev/benchmark) · [RFDs](docs/rfds/) · [Agent Manual](.agents/AGENTS.md)

---

## Why UltraLang exists

Most systems languages ask you to pick one tradition and give up the others. C and Rust give you bare-metal control, but treat running programs as opaque artifacts that must be stopped and replaced from the outside. Erlang gives you supervision trees and fault isolation, but runs on a bytecode VM. TLA+ lets you model-check state transitions before deployment, but the specification lives in a separate language that drifts away from the implementation.

UltraLang is a bet that those ideas belong in one small, coherent substrate. Instead of trying to build a faster Rust or a heavier theorem prover, UltraLang focuses on software that evolves while keeping its invariants intact. State machines, bounds, and transitions are part of the source language; a built-in Cone-of-Influence model checker explores reachable states before an upgrade lands; and every compiled binary carries a BLAKE3-verified copy of its own source so nothing running in production is ever detached from the code that produced it.

The compiler itself follows the same discipline. UltraLang is written entirely in UltraLang, with no Rust, C, LLVM, Python, linker, or system libc required to build or cross-compile. One self-hosted binary checks invariants, runs tests, emits standalone executables for ten CPU and WebAssembly targets in roughly 16 milliseconds, and can rebuild itself bit-for-bit (`S2 == S3`).

Humans choose the architecture, the invariants, and the performance budgets; UltraLang is equally at home whether you write it directly or delegate implementation and live iteration to AI coding agents.

---

## A taste of the language

Here is a small, self-contained UltraLang program (`pool.ultra`) defining a bounded connection pool, its safety invariants, a `main` entry point, and an inline native test:

```ultra
state Pool
reg active 0..4 0
reg closed 0..1 0

inv active_bounded reg_bound active <= 4
inv closed_is_idle expr closed == 0 || active == 0

tx ACQUIRE () effects(state)
  guard closed == 0 && active < 4
  active = active + 1

tx RELEASE () effects(state)
  guard active > 0
  active = active - 1

tx CLOSE () effects(state)
  guard closed == 0 && active == 0
  closed = 1

fn main () effects(read, write, alloc, io, state, trap)
  ACQUIRE
  ACQUIRE
  RELEASE
  RELEASE
  CLOSE
  a = reg_get active
  println "pool closed cleanly (active={a})"

test acquire_release_and_close
  ACQUIRE
  assert_eq (reg_get active) 1
  RELEASE
  CLOSE
  assert_eq (reg_get closed) 1
end
```

Four commands take this file from mathematical check to a self-describing executable:

- `ultra check pool.ultra` runs the built-in model checker, exhaustively exploring all 6 reachable states of `Pool` and reporting `exhaustive:true`. If a transition could close the pool with active leases, checking fails and prints the shortest counterexample trace.
- `ultra test pool.ultra` compiles and runs the inline `test` block natively in isolation.
- `ultra build pool.ultra -o /tmp/pool` emits a standalone ~33 KB native binary with no external dynamic library dependencies (`nm -u` empty) and an embedded, BLAKE3-authenticated `UPUL` source capsule.
- `ultra pull /tmp/pool -o /tmp/recovered.ultra` verifies the embedded capsule (rejecting even a 1-bit modification) and recovers the exact original source.

---

## What comes in the box

### Built-in model checking and deterministic simulation

State declarations (`state`, `reg`, `inv`, `tx`) are checked directly by the toolchain's Cone-of-Influence explorer. The checker is explicit about its boundaries: when a model fits inside exhaustive search limits it reports `exhaustive:true`, and when a state space is bounded it says `exhaustive:false` rather than overstating a proof.

For systems whose behavior spans time, networks, or crashes, `lib/std/dst` and `lib/fiber/dst` provide deterministic simulation testing with seeded virtual clocks, fault-injecting networks, torn-write disk models, single-seed bit-identical replay, and automatic counterexample shrinking.

### Multithreaded OTP actors

Concurrency in UltraLang lives in the pure-Ultra standard library rather than a heavy C runtime. Built on hardware atomics and OS threads ([RFD0018](docs/rfds/RFD0018-threads-and-atomics.md), [RFD0019](docs/rfds/RFD0019-multithreaded-ultra-otp-actors.md)), `lib/actor` provides isolated actors with FIFO mailboxes, typed actor protocols (`Ref<P>` and exhaustive `pmatch`), bidirectional links, monitors, and `Supervisor` / `DynamicSupervisor` restart strategies.

Work is distributed across OS threads through 128-byte cache-line-isolated work-stealing rings, scaling to 9.0× on 12 cores while automatically falling back to deterministic single-threaded execution under simulation or single-core targets like WebAssembly.

### Changing the rules while others rely on them

Suppose that a client has been given a lease until tick 10, and you then shorten the length of a lease to five ticks. Both versions of the program pass `ultra check`. The new version can still give the same lease to another client at tick 5, because it doesn't know that the first client was promised ten ticks.

The [`chain`](docs/rfds/RFD0081-recorded-decisions-and-rule-changes.md) and [`study`](docs/rfds/RFD0082-search-from-any-state.md) libraries help with changes like this one. You write each decision as an ordinary function of your own type, with one case for each version. The library records every accepted request and identifies the version of the function that decided it, so that anyone can replay the history and check it. Before a new version takes over, it is tried on the state that it would inherit. You can also search for problems starting from any state, including the one that a running program is in now.

Everything runs in one process today. The participants communicate only through data that could be sent between machines, so people, agents and services can each try out changes and check the history for themselves. The [examples](examples/chain/) include a lease, a loan that involves two services, and a tool library whose members can change its booking rules.

### Recorded rules for actions that others rely on

The [press](examples/press/) checks that an editor can change the maximum
line length while preserving an existing approval. The [lookout](examples/lookout/)
shows why a retry should leave the wolves' clocks alone. In the
[rulebook](examples/rulebook/), two members edit one wolf model and
try an event on a fresh creature. Each example can serve an
[avatar](lib/avatar/) over MCP with `--mcp`. The
[design note](docs/rfds/RFD0079-recorded-rules-for-avatar-actions.md) explains
where the avatar, the chain owner and the engine each make a decision.

### Build a world while you're in it

In [the Observatory](examples/moo/), Una makes a room and a lantern.
Scout makes a green lantern that follows Una's. Refill the first lantern
and the second gains oil while staying green, even across a restart.
The [MOO library](lib/moo/) gives each object an actor mailbox. A terminal
and an MCP client can build, speak and write Ultra parts in the same world.
Agents can [hear the room](examples/moo/#hear-the-room) over MCP Events
or wait for the next observation with a tool.
At [the harbour](examples/moo/harbour.txt) a kiosk gives Scout a ticket,
a ferry checks it and takes Scout through a guarded exit. The server
restores a saved world directly from its actors and their relationships.
See [keeping a world](examples/moo/#keep-a-world) for upgrades and recovery.

### Live schema evolution and self-describing binaries

Pure-Ultra `std/live` tracks scalar-register checkpoints (`ULIV` files) with schema compatibility checks, state-preserving migrations, and O(1) rollback across a bounded epoch history via `ultra live init`, `inspect`, `swap`, and `rollback`. Alongside checkpoints, every compiled artifact embeds its authenticated `UPUL` source capsule, making any binary inspectable and reproducibly rebuildable with `ultra pull`.

### Zero-dependency compiler and observability

Both `ultra` and `ultrac` emit native Mach-O, ELF64, PE32+, and WebAssembly 1.0 binaries directly from UltraLang—with no external assembler, linker, or C compiler—under an empty `PATH`. Built-in `probe` tracepoints compile to a single `nop` when disabled and activate lock-free CPU timing, per-function allocation attribution, Perfetto JSON, FlameGraph stacks, Linux ELF `.note.stapsdt` USDT notes, and macOS `LC_SYMTAB` symbols when `ULTRA_TRACE` is set ([RFD0009](docs/rfds/RFD0009-ultratrace-usdt-and-flight-recorder.md)).

---

## Compilation targets

A single invocation of `ultra build <path> --target all -o <prefix>` emits all ten targets in ~16 ms from any supported host without external cross-compilers or SDKs.

| Target flag | Output format | Architecture / runtime | Notes |
| --- | --- | --- | --- |
| `macos-arm64` | Signed Mach-O | Apple Silicon (`arm64`) | Ad-hoc signed directly by the compiler |
| `macos-x86_64` | Signed Mach-O | Intel macOS (`x86_64`) | Native emission, zero Xcode dependency |
| `macos-universal` | Fat Mach-O | `arm64` + `x86_64` | Single `0xCAFEBABE` universal binary |
| `linux-arm64` | Static ELF64 | Linux AArch64 | Direct syscalls, zero libc |
| `linux-x86_64` | Static ELF64 | Linux x86-64 | Direct syscalls, zero libc |
| `linux-riscv64` | Static ELF64 | Linux `RV64IM+D` | Direct syscalls, zero libc |
| `windows-x86_64` | PE32+ | Windows x86-64 | Standalone executable |
| `windows-arm64` | PE32+ | Windows ARM64 | Standalone executable |
| `wasm` | WebAssembly 1.0 | Browser / embedded | Optional `--strip` omits `UPUL` capsule |
| `wasi` | WASI Preview 1 | Sandboxed CLI / edge | Portable `.wasi.wasm` module |

---

## Performance at a glance

<!-- ultra-release-metrics:start -->
### Latest release snapshot (`v0.89`, `553ab6b`, `linux-x86_64`)

| Metric | Value | Delta |
| --- | ---: | --- |
| Language-Index Ed.13 score (96/96, `ext=0`) | `75.64` | `+2.53` (+3.5%) vs `v0.88.2` |
| Language-Index wall / compile / RSS | `25.6 ms` / `8.8 ms` / `50.5 KiB` | wall -33.0%, compile -55.2%, RSS -31.0% vs `v0.88.2` |
| Empty ELF / Suite ELF (`linux-x86_64`) | `724 B` / `26,363 B` | empty ELF -94.9% vs `v0.83.0` (`14,240 B`) |
| Pure-Ultra tests (`lib/` + `tests/lang` + `tests/compiler`) | `1,437` | `+1,079` (+301.4%) vs `v0.83.0`; `+361` vs `v0.88.2` |
| Token gate (`o200k_base` vs `token-baseline-v0.88.0.json`) | tasks `-5.57%`, program `-5.86%` | Program-facing corpus only |
| Self-host `S2 == S3` (`ultrac` / `ultra`) | `PASS` (`4.25 MiB` / `4.28 MiB`) | Self-compile `1093.4 ms` · `640,912 KiB` peak RSS |
| UI toolkit (SW goldens / warm alloc) | `16/16` · `0 B/frame` | Pure UltraLang (zero C/ObjC) |
| Bare-metal MCU hello ELF (`rv32-virt` / `cm4-mps2`) | `240 B` / `212 B` | Zero-OS ELF32 + `--format bin\|hex\|uf2` |
<!-- ultra-release-metrics:end -->

Numbers below come from the audited Mac Studio benchmark suite at `c84c86e` (122 gated cells, 5.9M timed replies + 7.5M soak replies, zero errors, `S2 == S3` fixed-point binaries, and empty `nm -u`) plus the 12-core `lib/actor` scaling suite. Full methodology and interactive charts live at [ultra.leostera.dev/benchmark](https://ultra.leostera.dev/benchmark) (commit [`c84c86e`](https://github.com/leostera/ultralang/commit/c84c86e)).

| Benchmark | Audited result | Context |
| --- | --- | --- |
| WASM `fib` (`--strip`) | `88 B` (`250 B` with `UPUL`) | Smaller than Rust (`98 B`) and Clang (`108 B`) |
| Scalar `fib(38)` (ARM64) | `126.5 ms` (`17` insns) | Ahead of `clang -O3` (`126.7 ms`) and Rust release (`129.4 ms`) |
| `ultrahttp_actors` (1 core, `c=64`) | `97,292 req/s` (`p=1`) · `764,121 req/s` (`p=16`) | `0.000 B/req` across 500k soak; beats C `kqueue` & Rust Hyper |
| Multithreaded OTP actors (12 cores) | `9.0×` scaling | 128 B sharded lock-free work-stealing rings (`lib/actor/mt_runtime.ultra`) |
| `ultragrep` (100 MiB file, S3) | `23.43 ms` · `1.70 MiB` RSS | Beats `ripgrep` (`29.20 ms` · `5.16 MiB` RSS) |
| `ultrashasum -a 256` (100 MiB file) | `61.79 ms` · `1.56 MiB` RSS | Hardware SHA-256; beats `openssl` (`72.71 ms`) |
| `ultrawc` (100 MiB file, S3) | `76.6 ms` · `1.41 MiB` RSS | 3.8× faster than Apple `wc` (`295.2 ms` · `2.47 MiB` RSS) |
| 10-target cross-compile (`--target all`) | `15.96–16.5 ms` | All 10 targets emitted in one pass under `env -i PATH=""` |
| 5-task `o200k_base` token footprint | `1,717` tokens | #1 of 8 languages (ahead of Python `1,731`, TS `1,792`, Go `1,968`, C `4,146`) |

*Honest gaps:* `ultragzip -6` S3 currently produces archives 23.9% larger than Apple `gzip`; Go leads tight integer-division loops such as `sum_primes(1M)` (`58.7 ms` vs `68.2 ms`); and single-core `ultragrep` trails multi-threaded `ripgrep` when scanning large multi-file directory trees. See [ultra.leostera.dev/benchmark](https://ultra.leostera.dev/benchmark) and [`bench/`](bench/) for the benchmark suites and methodology.

---

## Getting started & bootstrapping

### Quick install (prebuilt releases)

```sh
# macOS and Linux
curl -fsSL https://ultra.leostera.dev/install.sh | sh

# Windows (x86_64 / arm64) PowerShell
irm https://ultra.leostera.dev/install.ps1 | iex
```

Follow the activation command printed by the installer, then run `ultra version` and `ultra --help`. The installer checks the archive against `SHA256SUMS.txt`. Releases such as v0.89 include the library in the download. For these releases, source the printed activation file in each new shell or add that line to your shell profile. Compiler-only releases with `ultra setup` fetch the pinned library separately.

To skip library installation, pass `--no-std` or `-NoStd`. Inside the Ultra repository, the tools find the workspace library automatically. Use `--lib-dir` to select another one.

[Browse packages and modules](https://ultra.leostera.dev/packages/) to see which libraries come with Ultra, which require a source checkout and which have public versions. Builds from main also support `ultra help <command>`, for example `ultra help build`.

### Bootstrapping from source

UltraLang builds natively on macOS ARM64, Linux ARM64, and Linux x86_64 with no host C compiler, Rust toolchain, or scripting runtime.

The primary source bootstrapper lives in [`tools/ultraboot/`](tools/ultraboot/). Authenticate the host-specific pinned seed listed in [`bootstrap/seed.json`](bootstrap/seed.json) before first execution, then run the offline confined bootstrap (`S0 → S1 → S2 == S3`) into a fresh directory outside the checkout:

```sh
# 1. Run the offline pure-Ultra bootstrap proof (macOS ARM64 example)
/bin/sh tools/ultraboot/run.sh \
  --source-root "$PWD" \
  --seed /private/tmp/ultralang-bootstrap-v083-seed \
  --out /private/tmp/ultraboot-proof

# 2. Build the native `ultra` user CLI from Stage 3 `ultrac` (zero external tools)
S3=/private/tmp/ultraboot-proof/stages/S3
ULTRA=/private/tmp/ultraboot-proof/ultra
"$S3" build --native examples/ultra --lib-dir "$PWD/lib" -o "$ULTRA"

# 3. Use the verified native `ultra` CLI (or run `tools/ultraboot/ci/run-candidate.sh`
#    for the full proof including `current-s3/native-cli/ultra-S3`)
export ULTRA_LIB_PATH="$PWD/lib"
"$ULTRA" version
"$ULTRA" check examples/ultradb
"$ULTRA" test examples/ultradb/tests/suite.ultra
"$ULTRA" build examples/ultradb -o /tmp/ultradb
"$ULTRA" pull /tmp/ultradb -o /tmp/ultradb_recovered.ultra
```

Run `ultra --help` / `ultra spec` (or see [`docs/rfds/RFD0013-native-cli-contract.md`](docs/rfds/RFD0013-native-cli-contract.md)) for the `ultra` / `ultrac` command reference. For Linux ARM64 / x86_64 confinement details (`bubblewrap`, Landlock, and seccomp) and CI reproduction, see [`tools/ultraboot/README.md`](tools/ultraboot/README.md) and [`tools/ultraboot/ci/README.md`](tools/ultraboot/ci/README.md). If you want to explore the language immediately without building locally, the browser playground at [ultra.leostera.dev](https://ultra.leostera.dev) runs the real WebAssembly model checker and compiler client-side.

---

## Exploring the repository

| Path | What lives here |
| --- | --- |
| [`lib/`](lib/) | 14 pure-Ultra standard packages: `std`, `fmt`, `cli`, `web`, `crypto`, `encoding`, `binfmt`, `compiler`, `fiber`, `actor`, `net`, `auth`, `storage`, and `trace` |
| [`examples/`](examples/) | 36 applications — POSIX coreutils (`ultragrep`, `ultrawc`, `ultrashasum`, `ultragzip`, `ultratar`, `ultrajq`, `ultraawk`), databases & tools (`ultradb`, `ultrasql`, `ultragit`, `ultramake`), actor servers (`ultrahttp_actors`, `ultrakv_otp`), live-swappable SDL2 games & DSP apps, and the `ultrac` compiler itself. Browse interactively at [ultra.leostera.dev/examples](https://ultra.leostera.dev/examples) |
| [`tools/ultraboot/`](tools/ultraboot/) | Sandboxed offline bootstrapper, ten-target packager, installed-only regeneration check, and 3-host native CI scripts |
| [`tests/`](tests/) | Native language, compiler, and CLI suites (1,437 dynamically discovered tests run across `lib/`, `tests/`, and `examples/`) |
| [`evals/`](evals/) | Reproducible LLM coding evaluation suites and `o200k_base` token-efficiency benchmarks |
| [`formal/`](formal/) | Executable Lean semantics, mechanized proofs, native conformance checks and white papers |
| [`docs/rfds/`](docs/rfds/) | Design documents covering architecture, fibers & actors, typed protocols, cross-compilation, tracing, atomics & threads, language ergonomics, and the pure-Ultra bootstrapper |
| [`sites/ultra.leostera.dev/`](sites/ultra.leostera.dev/) | Source for the interactive documentation site, benchmarks dashboard, and in-browser WASM playground |

If you are pointing a coding agent at this repository, start it with:

> Read `.agents/AGENTS.md` and run `ultra spec`.

To write Ultra anywhere else, connect the agent to the language: `claude mcp add ultra -- ultra mcp`, or give any other MCP client the command `ultra mcp`. The model can then read the reference and check, run and test programs. [`pkg/mcp`](pkg/mcp/) builds such servers.

---

## License

UltraLang is licensed under the [MIT License](LICENSE).
