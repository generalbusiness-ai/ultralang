# UltraLang Self-Hosted CLI (`ultra` and `ultrac`)

UltraLang ships two 100% pure-UltraLang, zero-extern (`ext:0`) command-line binaries compiled directly from the pinned v0.83.0 seed with no Rust, Cargo, C compiler, LLVM, Python, or system linker:

- **`ultrac`** (`examples/ultrac/main.ultra`): the self-hosting compiler driver proven across `S0 -> S1 -> S2 == S3` in `tools/ultraboot/run.sh`, emitting all 10 targets and packaged into deterministic release capsules (`bin/ultrac`).
- **`ultra`** (`examples/ultra/main.ultra` + `lib/cli/*.ultra`): the production native user CLI built separately from `examples/ultra` across all 10 targets (never an alias for `ultrac`), packaged into deterministic release capsules (`bin/ultra`, `.exe` on Windows), and additionally verified across `ultra-S2 == ultra-S3` in `tools/ultraboot/ci/run-candidate.sh` (`tools/ultraboot/ci/native-cli/main.ultra`). Native-only (no C99 fallback) with exclusive create-new artifact writes (`file_write_new`), `proc_execv` argv launching, and isolated per-case test execution.

## Installing Prebuilt Releases

```sh
# macOS (arm64 / x86_64) & Linux (x86_64 / arm64)
curl -fsSL https://ultra.leostera.dev/install.sh | sh

# Windows (x86_64 / arm64) PowerShell
irm https://ultra.leostera.dev/install.ps1 | iex
```

`install.sh` verifies `SHA256SUMS.txt`, extracts `share/ultralang/lib` into `<prefix>/share/ultralang/lib` (default `~/.local/share/ultralang/lib`), installs `ultra` and `ultrac` into `$ULTRA_INSTALL_DIR` (default `~/.local/bin`), and configures them so standalone builds and tests outside a repository checkout find the installed standard library automatically without passing `--lib-dir`. Explicit `--lib-dir`/`--std-dir`, user-set `ULTRA_LIB_PATH` entries, and local repository `lib/` checkouts continue to take precedence. Set `ULTRA_ARCHIVE=/path/to/ultralang-<target>.tar.gz` (and optional `ULTRA_SHA256SUMS=...`) to install offline from a local tarball.

`install.ps1` similarly verifies `SHA256SUMS.txt`, extracts `share\ultralang\lib`, installs `ultra.exe` and `ultrac.exe` (x86_64 and ARM64), and appends `<prefix>\share\ultralang\lib` to `ULTRA_LIB_PATH` (`;`-separated on Windows, preserving drive-letter colons such as `C:\...`; `:` and `;` are both supported on POSIX).

Each GitHub Release publishes **32 verified assets**:
- 10 `.tar.gz` bundles (`ultralang-<target>.tar.gz`, each containing `bin/ultrac`, `bin/ultra`, and `share/ultralang/lib/...`)
- 10 standalone compiler binaries (`ultrac-<target>`, `.exe` on Windows, `ultrac.wasm`, `ultrac.wasi.wasm`)
- 10 standalone native CLI binaries (`ultra-<target>`, `.exe` on Windows, `ultra.wasm`, `ultra.wasi.wasm`)
- `SHA256SUMS.txt` and `manifest.json` (listing both `targets` and `cli_targets` with exact sizes and SHA-256 hashes)

## Bootstrap Pipeline

1. **Seed authentication**: `tools/ultraboot/ci/fetch-seed.sh` downloads the host-specific pinned v0.83.0 `ultrac` seed from `bootstrap/seed.json` and verifies its size and SHA-256 before execution.
2. **Compiler fixpoint (`tools/ultraboot/run.sh`)**: builds `tools/ultraboot/main.ultra` under OS confinement (`sandbox-exec` Seatbelt on macOS ARM64; `bubblewrap` + Landlock + seccomp on Linux ARM64 / x86_64) with `env -i PATH=''`, executes `S0 -> S1 -> S2 == S3` on `examples/ultrac`, validates all 10 emitted targets, packages deterministic `.tar.gz` capsules, and proves installed-only self-regeneration.
3. **Native CLI proof (`tools/ultraboot/ci/run-candidate.sh`)**: builds `examples/ultra` using both retained `S2` and `S3` compilers, proves byte-identity (`ultra-S2 == ultra-S3`), exercises live CLI routes (`help`, `version`, `spec`, `effects`, `check`, `build` across all 10 targets + `--strip` + `--print-pipeline`, `run`, `run --bench`, `test --lib-dir --verify-opt`, `pull`, `live`), verifies fail-closed rejection of retired flags (`run --repl`), and executes the entire dynamically discovered test corpus through `ultra test`.

## Command & Flag Reference

### `ultra` (native-only user CLI)

- `ultra help | --help | -h` — top-level help (per-subcommand `--help` / `-h` also supported on every subcommand).
- `ultra version | --version | -V` — print the toolchain version (e.g. `ultra v0.88.1`).
- `ultra spec` — print the compact language specification.
- `ultra effects <path> [--lib-dir <dir>]` — print declared/inferred effect summary.
- `ultra check <path> [--lib-dir <dir>] [-q|--summary] [--verify-opt] [--max-stack-bytes <N>] [--stack-report] [--ct-audit] [--print-layout [Struct]]` — compile, scalar-check, model-check (`std/checker`), verify stack budgets / constant-time crypto / struct layouts.
- `ultra test <path...> [--filter <pat> | -f <pat>] [--aot] [--lib-dir <dir>] [--verify-opt]` — compile and execute isolated inline `test` blocks natively.
- `ultra run <path> [--lib-dir <dir>] [--verify-opt] [--bench [N]] [-- args...]` — build and launch native `main` (optional whole-process benchmark samples).
- `ultra build <path> [-o <out>] [--target <t|all|metal|ptx|wgsl>] [--target-profile <prof>] [--print-pipeline] [--print-targets] [--strip|--no-capsule] [--verify-opt] [--max-stack-bytes <N>] [--stack-report] [--ct-audit] [--lib-dir <dir>]` — emit standalone binary (all 10 CPU/Wasm targets supported; `--target all` emits all 10 in one shot; `--target metal` emits verified `.metal` MSL; `--target ptx` emits verified `.ptx` CUDA PTX; `--target wgsl` emits verified `.wgsl` WebGPU WGSL; exclusive create-new output).
- `ultra --print-targets` / `ultrac --print-targets` — list all 10 CPU/Wasm targets (in `--target all`) plus standalone GPU targets (`metal`, `ptx`, `wgsl`) and their shipping profiles.
- `ultra pull <binary> [-o <new-source.ultra>]` — BLAKE3-verify and extract embedded `UPUL` source capsule.
- `ultra reconstruct <binary> [-o <out.ultra>] [--fn <sym|0xaddr>] [--audit]` — lift an ARM64 Mach-O binary to `.ultra` (RFD0016; ARM64 Mach-O only).
- `ultra live <init|inspect|swap|rollback> <state.uliv> [schema.ultra] [--lib-dir <dir>]` — persistent scalar-register `ULIV` checkpoint lifecycle.

`--std-dir` is accepted as a deprecated alias for `--lib-dir` (along with `--lib-dir=<dir>` and `--std-dir=<dir>`).

### `ultrac` (self-hosted compiler driver)

In addition to `help`, `version`, `spec`, `effects`, `check`, `test` (with `--dst [--seeds N] [--seed S]`), `run` (with `--trace`), `build` (with `--native`, `--trace`, `--arch`, `--os`, `--target`, `--target-profile`, `--print-pipeline`, `--strip`, `--verify-opt`, `--max-stack-bytes`, `--stack-report`, `--ct-audit`), `pull`, and `live` (plus top-level `inspect`/`swap`/`rollback` checkpoint aliases), `ultrac` provides low-level compiler utilities: `hash`, `format` (canonical SSA IR dump), and `emit-c` (legacy C99 codegen).

## Target & Host Matrix

- **Cross-compilation (`build --target ...`)**: works identically for all 10 CPU/Wasm targets (`macos-arm64`, `macos-x86_64`, `macos-universal`, `linux-arm64`, `linux-x86_64`, `linux-riscv64`, `windows-x86_64`, `windows-arm64`, `wasm`, `wasi`) plus `--target all` (always the 10 CPU/Wasm targets), and standalone GPU compute targets **`metal`** (`.metal`, Apple MSL, zero-goto structured CFG + `ultra_verify_msl`), **`ptx`** (`.ptx`, NVIDIA CUDA PTX, `--target-profile ptx-sm75|ptx-sm80|ptx-sm90` + `ultra_verify_ptx`), and **`wgsl`** (`.wgsl`, WebGPU WGSL, 32-bit `i32`/`u32`/`f32`, zero-goto structured CFG + `ultra_verify_wgsl`) in both `ultra` and `ultrac`.
- **Host execution (`run`, `test`)**:
  - `ultra`: natively supported on `macos-arm64`, `linux-arm64`, and `linux-x86_64` (requires builtins `112..116`: `file_write_new`, `proc_execv`, `temp_artifact_new`).
  - `ultrac --native`: supported on `macos-arm64`, `macos-x86_64`, `linux-arm64`, `linux-x86_64`, and `linux-riscv64`.
- **`reconstruct`**: ARM64 Mach-O only (per RFD0016).

## Intentional Retirements & Non-CLI Features

The following pre-bootstrap Rust CLI modes depended on the deleted Cranelift JIT / embedded Rust runtime (`crates/ultra-cli`, removed in `36dfc4c`) and are **intentionally retired** rather than faked in the pure-Ultra native CLI (see `docs/rfds/RFD0013-native-cli-contract.md` and `tests/native_cli/parity_gaps.json`):

| Legacy / queried item | Status in native `ultra` | Rationale |
| --- | --- | --- |
| `ultra run --repl <path>` (`step`/`call`/`hotswap`/`rollback`/`state` JSON REPL) | **Intentionally retired** (fails closed with exit 2) | Required the retired in-process Cranelift JIT evaluator. Persistent schema evolution is explicitly separate under `ultra live <init\|inspect\|swap\|rollback>`. |
| `ultra run --bench N <path> <fn> '<json>'` (in-process JIT microbenchmark) | **Replaced** by `ultra run --bench [N] <path> [-- args...]` | Measures real native whole-process execution via `proc_execv` instead of JIT calls. |
| Top-level `inspect`/`swap`/`rollback <pid\|sock>`, `check --against <pid\|sock>`, `build --from <pid\|sock>` | **Intentionally retired** (fails closed with exit 2) | Required the deleted Rust Unix-socket live daemon and `ULTR` runtime-embedding slot. Checkpoint evolution lives explicitly under `ultra live`. |
| `fmt` / `doc` / `init` / `new` | **Never existed in pre-bootstrap CLI** | Neither the Rust CLI nor `ultra` dispatched source-level `fmt`, `doc`, `init`, or `new` (`ultrac format` prints canonical SSA IR, not formatted `.ultra` source). |
| `--wasm-dir` | **Not a CLI flag** | An `evals/` browser-LLM runner option for locating prebuilt `.wasm` assets, never an `ultra`/`ultrac` CLI flag. |
| `emit-c` | **`ultrac`-only** | `ultra` is strictly zero-C native-only per RFD0013. |
