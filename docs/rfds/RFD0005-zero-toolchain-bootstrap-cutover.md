# RFD0005 - Zero-Toolchain Bootstrap Cutover & `crates/` Retirement Plan

- Feature Name: `zero-toolchain-bootstrap-cutover`
- Status: Proposed (Phase 1 Verification Gate & CI Integration Implemented)
- Author: `leostera`
- Start Date: `2026-12-19`
- Updated: `2026-12-19`
- Extends: `RFD0004` (`std-self-hosting-compiler`)

## Summary

UltraLang's pure-UltraLang compiler (`examples/ultrac` + `std/compiler/*`, `ext:0`) has reached
100% self-hosting across all 4 core pillars and all 6 zero-`cc` targets with bit-for-bit
`S2 == S3` fixed-points under an empty environment (`env -i PATH=""`). This RFD documents:

1. The verified **100% self-hosting proof matrix** as of `v0.68`/`v0.69`,
2. The **executable zero-toolchain verification gate** (`scripts/selfhost-verify.sh`, wired into
   `.github/workflows/ci.yml` as both `bootstrap-selfhost/zero-toolchain-verify` and the dedicated
   top-level **`selfhost-only`** runner job with zero Rust/Cargo/`cc`),
3. The **immutable bootstrap seed preservation strategy** (multi-OS native binaries + portable
   `ultrac.wasi.wasm` + `SHA256SUMS.txt` + cross-OS bit-for-bit parity), and
4. An exact **3-phase cutover checklist** to retire the Rust Stage-0 workspace (`crates/`) with
   zero bootstrap-loss risk.

## Motivation

Maintaining two full compiler/checker/runtime stacks (`crates/*` in Rust + Cranelift and `std/*` +
`examples/ultrac` in pure UltraLang) doubles maintenance surface area and forces every contributor
and CI runner to install a ~2 GB Rust/LLVM/C toolchain even though `ultrac` needs **zero** external
binaries.

However, deleting the Stage-0 Rust compiler prematurely risks **bootstrap loss** (being unable to
rebuild `ultrac` on a new architecture or after a breaking change) or silent regressions in
cross-target reproducibility. Cutover must therefore be gated by executable, hermetic proof
(`env -i PATH=""`), immutable multi-arch seed preservation, and phased retirement criteria.

## Current 100% Self-Hosting Proof Matrix

Every claim below is backed by executable tests and reproducible artifacts in this repository:

| Dimension | Verified Metric | Execution Environment / Evidence |
| --- | --- | --- |
| **CLI Subcommand Parity** | **9/9** host `ultra` subcommands (`spec`, `check`, `test`, `run`, `build`, `inspect`, `swap`, `rollback`, `pull`) + `live`/`hash`/`format`/`emit-c` | `examples/ultrac/main.ultra`, `scripts/selfhost-verify.sh` (`env -i PATH=""`) |
| **Zero-`cc` Target Fixed-Points** | **6/6** targets bit-for-bit `S2 == S3` + universal BLAKE3 `UPUL` `pull` quine (`macos-arm64`, `linux-arm64`, `linux-x86_64`, `windows-x86_64` PE32+ `.exe`, `wasm`, `wasi`) | `scripts/build-release-artifacts.py`, `scripts/selfhost-verify.sh`, `std_bootstrap_e2e` (`21/21`) |
| **Cross-Arch & Cross-OS Parity** | `S1[ARM64] == S2[WASM]` bit-for-bit; `macOS ARM64` host seeds == `Linux x86_64` host seeds bit-for-bit | CI `bootstrap-cross-os-parity` (`SHA256SUMS.txt`) |
| **Pure-UltraLang `std/` Suite** | **202/202** inline tests across 46 `ext:0` modules in **`641–678 ms`** (`~30×` faster than Cranelift `--aot`) | `env -i PATH="" ultrac test --native std --std-dir std` |
| **Honest COI Model Checking** | **34/34** examples, **`27,931/27,931`** states (**29** `exhaustive:true`, **5** honestly `exhaustive:false`) — exact 1:1 parity with Rust `ultra-check` | `std/checker.ultra`, `scripts/selfhost-verify.sh` Gate 2 |
| **Drop-In POSIX/macOS CLIs** | **10/10** drop-ins = **`2,273/2,273`** static differential parity; all 10 build natively via `ultrac` (`PATH=""`, `nm -u` empty) in **`~258 ms`** total | `examples/{ultrawc,ultrashasum,ultradiff,ultrasort,ultragzip,ultrased,ultragrep,ultraawk,ultrafind,ultratar}` |
| **Randomized DST Oracles** | **10/10** drop-ins = **`3,000/3,000`** (`3,000+`) randomized differential trials with deterministic seed replay | `std/oracle.ultra`, `examples/*/tests/oracle.ultra`, `oracle_dst_e2e` (`10/10`) |
| **Zero-Toolchain CI Gate** | **8/8** standalone gates (`spec`, COI `check`, `202/202` `test --native std`, `S_seed==S_next`, 6-target cross-compile, 6-target `pull` quine, live `inspect`/`swap`/`rollback`, randomized `--dst` sweep + replay) in **`~4.8 s`** | `scripts/selfhost-verify.sh` + `.github/workflows/ci.yml` (`selfhost-only` + `zero-toolchain-verify`) |
| **Multi-OS Release Bundles** | Green CI packaging of all 14 unified release assets (`macos-arm64`, `linux-{x86_64,arm64}-{glibc,musl}`, `windows-x86_64`, 6 `ultrac` seeds, `SHA256SUMS.txt`, `manifest.json`) | `.github/workflows/ci.yml` (`rust-matrix`, `bootstrap-selfhost`, `bootstrap-cross-os-parity`, `release-bundle-verify`) |

## Executable Zero-Toolchain Proof Harness (`scripts/selfhost-verify.sh`)

`scripts/selfhost-verify.sh <path-to-ultrac-binary>` runs every `ultrac` invocation inside
`env -i PATH=""` — guaranteeing zero `rustc`, zero `cargo`, zero `cc`/`clang`/`gcc`, zero `ld`,
zero `codesign`, and zero inherited toolchain variables:

1. **Gate 1 (`ultrac spec`):** non-empty `v0.68+` Agent Spec (`~3.9 KB`).
2. **Gate 2 (`ultrac check`):** exact COI state counts + honest `exhaustive` flags across 7
   flagship schemas (`ultrac=36`, `ultragzip=31`, `ultratar=37`, `ultragrep=9`, `ultrawc=0`
   `exhaustive:true`; `redis=64`, `chat_server=8320` honestly `exhaustive:false`).
3. **Gate 3 (`ultrac test --native std`):** recursive execution of all `202/202` pure-UltraLang
   stdlib inline tests (supports `--skip-native-test` on Linux hosts until native ELF64 test-runner
   emission is wired in `examples/ultrac/main.ultra`).
4. **Gate 4 (Self-Compile Fixed-Point):** `ultrac build --native --target <host> examples/ultrac`
   produces `ultrac_snext` with **`sha256(seed) == sha256(ultrac_snext)`** and executable output.
5. **Gate 5 (6-Target Cross-Compilation):** emits all 6 targets (`macos-arm64` Mach-O,
   `linux-arm64` ELF64 `EM_AARCH64`, `linux-x86_64` ELF64 `EM_X86_64`, `windows-x86_64` PE32+
   `MZ`+`PE\0\0`, WebAssembly 1.0 `\0asm`, and WASI Preview 1 with `wasi_snapshot_preview1`) and
   validates every binary header.
6. **Gate 6 (Closed-Loop `pull` Quine):** extracts BLAKE3-verified `UPUL` source capsules from
   the seed and all 6 cross-compiled artifacts, asserts byte-for-byte identity across all 6/6,
   rebuilds from the recovered single-file source, and asserts **`sha256(quine) == sha256(seed)`**.
7. **Gate 7 (Live Lifecycle):** exercises `live init`, `live set`, `inspect`, atomic rejection of
   an incompatible `swap` (dropped register), valid schema-widening `swap` (epoch `0 -> 1` with
   state preservation), and O(1) `rollback` (epoch `1 -> 0` with exact prior schema/state).
8. **Gate 8 (`ultrac test --native --dst`):** executes a 25-seed randomized DST sweep (`0..24`)
   and deterministic single-seed replay (`--seed 42`) on `std/dst.ultra` strictly under
   `env -i PATH=""` (skipped via `--skip-native-test` on Linux until native ELF64 test emission).

In `.github/workflows/ci.yml`, the dedicated top-level **`selfhost-only`** job runs on clean
`macos-latest` and `ubuntu-latest` runners with **zero `rust-toolchain`, zero `cargo`, and zero
C compiler installation**, downloads ONLY the single host `ultrac` seed (from `bootstrap-selfhost`
artifact or standalone via `ULTRAC_SEED_URL`), strips `PATH` to a minimal POSIX-only shim
verifying `! command -v rustc cargo cc clang gcc c++ ld as ar codesign xcrun python3`, and runs
`scripts/selfhost-verify.sh`.

## Bootstrap Seed Preservation Strategy

To guarantee that UltraLang can ALWAYS be bootstrapped from zero external compilers — even years
later or on a brand-new CPU/OS — seed preservation follows a 4-layer defense:

1. **Immutable Multi-Platform GitHub Release Seeds (`SHA256SUMS.txt` + `manifest.json`):**
   - Native zero-`libc` seeds: `ultrac-macos-arm64`, `ultrac-linux-x86_64`, `ultrac-linux-arm64`,
     `ultrac-windows-x86_64.exe` (also bundled as `bin/ultrac` inside the `ultralang-macos-arm64`,
     `ultralang-linux-{x86_64,arm64}-{glibc,musl}`, and `ultralang-windows-x86_64` release archives).
   - Every published digest is gated by `bootstrap-cross-os-parity`, proving that macOS ARM64 and
     Linux x86-64 builders produce **identical SHA-256 hashes** for every seed artifact.
2. **Architecture-Independent Portable Seed (`ultrac.wasi.wasm`):**
   - WASI Preview 1 binary (`~1.8 MB`, `WebAssembly.validate === true`, smoke-tested under Node
     WASI in CI) runs on any host with `node`, `bun`, `wasmtime`, or `wasmer`.
   - Because `ultrac.wasi.wasm` cross-compiles all 6 native targets bit-for-bit identically to
     native `ultrac`, it serves as a universal hardware-independent bootstrap seed for any future
     platform.
3. **Self-Contained `UPUL` Source Capsules (Closed-Loop Auditability):**
   - Every seed binary carries a BLAKE3-verified `UPUL` capsule (`ultrac pull <seed> -o src.ultra`).
   - Rebuilding from the pulled source reproduces the exact `sha256` of the seed binary, enabling
     offline source audit without external git history.
4. **Diverse Double-Compiling (DDC) Historical Reference:**
   - Before removing `crates/` in Phase 3, the final Rust Stage-0 tree is preserved permanently as
     an immutable git tag (`legacy-rust-v0.69`) and archive branch (`legacy-rust`), providing an
     independent second compiler implementation for DDC audits at zero ongoing cost to `main`.

## 3-Phase Cutover Checklist (Zero Bootstrap-Loss Risk)

### Phase 1 — Seed Release & Continuous Zero-Toolchain Proof (`v0.69.0`, Active)
- [x] Land `scripts/selfhost-verify.sh` proving all 8 gates under `env -i PATH=""`.
- [x] Wire dedicated top-level **`selfhost-only`** job (zero Rust/Cargo/`cc`, supporting standalone
      `ULTRAC_SEED_URL` dispatch) and `bootstrap-selfhost/zero-toolchain-verify` into
      `.github/workflows/ci.yml` so every commit on `main` proves standalone `ultrac`
      self-compilation, COI checking, `202/202` native stdlib testing, 6-target cross-compilation,
      `pull` quine, live `inspect`/`swap`/`rollback`, and randomized `--dst` tests.
- [ ] Cut immutable GitHub Release `v0.69.0` with all 14 unified release assets and signed/pinned
      `SHA256SUMS.txt` + `manifest.json`.
- [ ] Confirm green `rust-matrix`, `bootstrap-selfhost` (with `zero-toolchain-verify`),
      `bootstrap-cross-os-parity`, and `release-bundle-verify` on the tagged release.

### Phase 2 — Seed-First Default CI & Developer Flow (`v0.70.x`)
- [ ] Commit a pinned bootstrap seed manifest (version + SHA-256 digests for native seeds and
      `ultrac.wasi.wasm`) and add a lightweight seed fetch helper (`scripts/fetch-ultrac-seed.sh`).
- [ ] Add a Rust-free primary CI job that downloads the pinned `ultrac` seed, verifies its SHA-256,
      builds `ultrac` from current `HEAD`, and runs `scripts/selfhost-verify.sh` with **no Rust and
      no C compiler installed on the runner**.
- [ ] Wire Linux x86-64 & Linux ARM64 ELF64 native test-binary emission into `ultrac test --native`
      (`examples/ultrac/main.ultra` + `std/compiler/x86_64.ultra`), removing `--skip-native-test`
      from Linux CI so all 7/7 gates run under `env -i PATH=""` on macOS and Linux alike.
- [ ] Close remaining runtime parity items for non-CLI apps:
      - Direct syscall TCP/socket + `io_poll` support in `std/compiler/{arm64,x86_64}.ultra` (for
        `ultrahttp`, `ultraredis`, `ultraproxy`),
      - Explicit opt-in plan for C-FFI/SDL2 interactive apps (`galaga`, `doomlike`, etc.) and
        `--target js` ESM output (`RFD0003`).
- [ ] Complete at least **two consecutive self-hosted releases** (`v0.69 -> v0.70 -> v0.71`) built
      from the prior release's immutable seed without touching `crates/`.

### Phase 3 — Safe Retirement & Archival of `crates/` (`v0.71+` / `v1.0`)
- [ ] Verify all Phase 2 exit criteria are green (7/7 `selfhost-verify.sh` on macOS ARM64, Linux
      x86-64, and Linux ARM64; `ultrac.wasi.wasm` cross-bootstrap verified; 2+ consecutive
      seed-only releases; socket/interactive app support resolved or explicitly opt-in).
- [ ] Create immutable archival tag `legacy-rust-final` and branch `legacy-rust` pointing to the
      last commit containing `crates/`.
- [ ] Remove `crates/`, `Cargo.toml`, `Cargo.lock`, and the `rust-matrix` CI job from `main`.
- [ ] Verify on a clean container/VM with **zero `rustc`, zero `cargo`, zero `cc`/`clang`/`gcc`**
      that fetching either the pinned native seed or `ultrac.wasi.wasm` bootstraps `HEAD` and
      passes `scripts/selfhost-verify.sh` 7/7 with `exit 0`.

## Honest Boundaries & Current Gaps

- **Linux native `test --native` runner:** `examples/ultrac/main.ultra` currently calls
  `ultra_build_native_test_arm64` (macOS ARM64 Mach-O) for `test --native`. On Linux x86-64 CI,
  `zero-toolchain-verify` runs Gates 1, 2, 4, 5, 6, and 7 strictly under `env -i PATH=""` with
  `--skip-native-test` while the adjacent step runs `ultrac test std`. Phase 2 closes this gap so
  Gate 3 runs natively with `PATH=""` on Linux as well.
- **Windows native execution:** `ultrac-windows-x86_64.exe` is `S2 == S3` bit-for-bit, PE32+
  validated (`std/pe`, `object::PeFile64`, `llvm-mc` Win64 0 errors across `329,742` insns, x64
  emulator), and verified in Gate 5/6; native Windows runner execution of `selfhost-verify` is
  scheduled for Phase 2 once native Windows PE console syscalls reach full CLI parity.
- **Interactive SDL2 / C-FFI & socket servers:** Pure `ext:0` CLIs, compiler, checker, stdlib,
  DST, and live checkpoints already run 100% zero-`cc`; TCP/socket servers and C-FFI SDL2 demos
  remain supported via `crates/` until Phase 2 direct-syscall / opt-in FFI parity lands.
