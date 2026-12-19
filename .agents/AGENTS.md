# UltraLang — Agent Technical Manual & Architecture Reference

This document is the complete technical guide for **AI coding agents** working in or building with UltraLang. Humans read `README.md`; agents operate from this manual and `ultra spec`.

---

## 1. Repository Rules & Agent Quickstart

### Repo Conventions
- **Integration:** direct to `main`.
- **Cargo via `cargo gc`:** run all Rust builds/tests/lints through `cargo gc`:
  ```sh
  cargo gc build --release
  cargo gc test
  cargo gc clippy --all-targets -- -D warnings
  ```
- **Architecture decisions:** record consequential design decisions as numbered RFDs in `docs/rfds/RFD####-title.md` (`RFD0001`–`RFD0005`).
- **Crate hygiene:** keep library crates thin and focused; keep deployable binaries/CLIs as thin shims over library crates.
- **Executable validation:** keep all validation evidence executable (unit tests, differential torture suites, property tests, fuzzers, and scripted eval harnesses).
- **Zero-C-runtime discipline (since `v0.35`):** keep the OS kernel runtime (`STATIC_RT_C`) frozen and minimal. Implement higher-level codecs, parsers, verification, and tooling in pure-UltraLang `std/` (`ext:0`).

### Fast Agent Workflow (`ultra` & Self-Hosted `ultrac`)
Always inspect the compact grammar/builtin spec before writing `.ultra` code:

```sh
# 1. Print the compact agent language spec (~7–8 KB)
./target/release/ultra spec

# 2. Typecheck + COI model-check + JIT-verify a file or directory
./target/release/ultra check <file|dir>
./target/release/ultra check --against <pid|sock> <file>

# 3. Run inline `test` blocks (JIT or native Cranelift AOT)
./target/release/ultra test std/
./target/release/ultra test --aot std/
./target/release/ultra test <path> --filter <pat>

# 4. Run programs, pure fns, benchmarks, or JSON state-machine REPL
./target/release/ultra run <file|dir> [entry] [-- args..]
./target/release/ultra run f.ultra fn_name '[[1,2]]'
./target/release/ultra run --repl <file|dir>
./target/release/ultra run --bench 1000 f.ultra fn_name '[[1,2]]'

# 5. Build standalone native, WebAssembly, or ESM JS artifacts (or snapshot a live process)
./target/release/ultra build <file|dir> -o /tmp/app
./target/release/ultra build <file|dir> --target wasm -o /tmp/app.wasm
./target/release/ultra build <file|dir> --target js -o /tmp/app.mjs
./target/release/ultra build --from <pid|sock> -o /tmp/app_live

# 6. Live hot-swap, inspect, rollback, and signed source recovery
./target/release/ultra inspect <pid|sock>
./target/release/ultra swap <pid|sock> <file|dir>
./target/release/ultra rollback <pid|sock>
./target/release/ultra pull <pid|sock|exe|wasm|js> -o recovered.ultra
```

### Zero-`cc` Self-Hosted Toolchain (`examples/ultrac` — 9/9 Host `ultra` CLI Parity)
`ultrac` provides **9/9 host `ultra` subcommand parity** (`spec`, `check`, `test`, `run`, `build`, `inspect`, `swap`, `rollback`, `pull`) and compiles directly to native binaries with **zero Rust, zero C, zero `cc`, zero `ld`, zero `codesign`, zero `libc` (`nm -u` empty), and `PATH=""`**:

```sh
ultrac spec                                               # Self-hosted compact agent spec (zero Rust)
ultrac check <file|dir>                                   # Self-hosted COI BFS verifier (`std/checker`)
ultrac test --native std                                  # Recursive native zero-`cc` runner (all 202/202 `std/` tests in 606.8 ms!)
ultrac test --native --dst [--seeds N] [--seed S] <path>  # First-class seeded DST runner & replay
ultrac run --native <file|dir> [-- args..]                # Compile & run natively
ultrac build --native <file|dir> -o <out>                 # macOS ARM64 Mach-O (inline ad-hoc codesign)
ultrac build --native --os linux <file|dir> -o <out>      # Linux ARM64 static ELF64
ultrac build --native --arch x86_64 --os linux <src> -o <out> # Linux x86-64 static ELF64
ultrac build --native --target windows-x86_64 <src> -o <out.exe> # Windows x86-64 PE32+ `.exe`
ultrac build --native --target wasm <file|dir> -o <out.wasm>  # WebAssembly 1.0 module
ultrac build --native --target wasi <file|dir> -o <out.wasm>  # WASI Preview 1 CLI module
ultrac inspect <state.uliv>                               # Direct JSON live-state inspection
ultrac swap <state.uliv> <new_schema.ultra>               # Direct COI-verified atomic hot-swap
ultrac rollback <state.uliv>                              # Direct O(1) epoch rollback
ultrac pull <exe|wasm> -o recovered.ultra                 # Extract & verify BLAKE3 `UPUL` source capsule
ultrac live init|inspect|set|swap|rollback ...            # Full `ULIV` checkpoint lifecycle commands
```

### High-Signal Language Pitfalls for Agents
- **`arg_ptr 0` is the 1st user argument, NOT `argv[0]`.**
- **`guard` before writes in `tx`:** put all `guard <expr>` checks before mutating registers/tables/relations/queues.
- **`tx` return value vs `emit`:** last expression or `return <expr>` sets `return_val`; `emit tag val` returns `1` (do not place `emit` last if callers inspect `return_val`).
- **Prefer `ext:0`:** CLIs, network services, storage engines, and compilers need zero C `extern` declarations; if C FFI is required (e.g., SDL2/Metal), declarations must be strictly non-variadic on Apple Silicon ARM64.
- **No forged raw-int handles:** handle types (`bytes`, `vec`, `map`, `struct`, `array`) are checked by 6-point handle provenance; raw integers like `b:bytes = 1` are rejected at compile time.

---

## 2. Architecture & The 4 Core Pillars

### Workspace Layout
- `crates/ultra-ir` — Flat SSA IR, parser, zero-ceremony hierarchical module resolver (including embedded `std/`), canonical formatter, BLAKE3 structural hashing, and binary `.ultra` codec.
- `crates/ultra-check` — Interval/shape typechecker, handle-provenance checker, call/arity validator, and honest COI-sliced explicit-state BFS model checker.
- `crates/ultra-jit` — Cranelift native JIT & AOT compiler (`cranelift-object` + content-addressed cached runtime), BCE/LICM/CSE/DSE/inliner/SWAR/regalloc passes.
- `crates/ultra-rt` — Bounded state arena, C FFI, slot-indexed `io` VM, Unix-socket live hot-swap/rollback runtime.
- `crates/ultra-cli` — Thin `ultra` CLI shim (`spec`, `check`, `test`, `run`, `build`, `inspect`, `swap`, `rollback`, `pull`).
- `crates/ultra-web` — Web/WASM showcase integration crate.
- `std/` — Pure-UltraLang standard library (46 zero-extern, zero-C modules including hierarchical `std/net/http/`, `std/crypto/`, and `std/compiler/` trees, plus `std/oracle` randomized differential testing).
- `eval/` — Historical double-blinded `ultralang` vs. C11 LLM eval harness and recorded JSON results.
- `evals/` — Self-contained, reproducible LLM eval runner (`bun run evals <suite> <model>` / `bun evals/run.ts <suite> <model>`) covering `browser-llm` (5 tasks, `<= 500`-token micro-spec, live `checker.wasm` + `ultrac_compiler.wasm`) and `modules` (3 hierarchical module tasks) across local OpenAI-compatible servers, direct GGUF (`llama-server`), Cloudflare Workers AI, and `pi` providers.
- `docs/rfds/` — Architecture Decision Records (`RFD0001` architecture, `RFD0002` wake-inbox harness, `RFD0003` Wasm/JS backends, `RFD0004` self-hosting compiler, `RFD0005` zero-toolchain bootstrap cutover).
- `sites/ultra.leostera.dev/` — Interactive web showcase & canvas demo.

### The 4 Core Pillars (All 4/4 Available Both in Rust AND Self-Hosted in Pure UltraLang)
1. **Canonical Flat SSA IR (`ultra-ir`, `std/ultra`, `std/blake3`):**
   - Alpha-equivalent named local bindings canonicalize to identical 64-char BLAKE3 structural hashes.
   - Surface ergonomics (`+ - * / % == != && ||`, `+= |=`, `match`, `for_lines`, `for_split`, `for_runs`, named table columns, direct `tx` register reads/writes, anonymous `inv`, `bytes`-handle polymorphism) desugar to canonical IR with zero opcode bloat and bit-identical BLAKE3 hashes.
2. **Honest COI Model Checker & Deterministic Simulation (`ultra-check`, `std/checker`, `std/dst`):**
   - Exact SSA-dataflow Cone-of-Influence (COI) invariant slicing + static discharge + BFS exploration with shortest counterexample traces and `dead_tx` detection.
   - Supports relational invariants (`no_dangling`, `col_implies_no_rel`, `count_eq`, `count_bound`, `reg_bound`, arbitrary `expr` conservation laws) and faithful pure `fn` evaluation (including 1D/2D `FnVal` arrays).
   - Paired with `std/dst` (FoundationDB/TigerBeetle-style deterministic PRNG, virtual clock, network partitions, disk crash/torn-write/bit-rot faults, replay digests, and delta-debug shrinking).
3. **Zero-`cc` 6-Target Native Self-Hosting Compiler (`std/ultra`, `std/arm64`, `std/x86_64`, `std/wasm`, `std/macho`, `std/elf`, `std/pe`, `examples/ultrac`):**
   - Direct machine-code and container emission with **zero `cc`, zero `ld`, zero `codesign`, zero `libc`**, and `PATH=""`:
     - **macOS ARM64 Mach-O** (`std/arm64` + `std/macho`, inline ad-hoc `LC_CODE_SIGNATURE`, `codesign -v` valid)
     - **Linux ARM64 static ELF64** (`std/arm64` + `std/elf`)
     - **Linux x86-64 static ELF64** (`std/x86_64`, loop-weighted callee-saved regalloc, `llvm-mc`-verified)
     - **Windows x86-64 PE32+ `.exe`** (`std/pe`, `kernel32.dll` IAT, validated via `object::PeFile64` + `llvm-mc` + `llvm-readobj` + x64 emulator)
     - **WebAssembly 1.0 `.wasm`** (`std/wasm`, 5-pass optimizer, `WebAssembly.validate === true`, live in `bun`)
     - **WASI Preview 1 `.wasi.wasm`** (`std/wasm`, `wasi_snapshot_preview1` CLI syscalls, live on `bun` + `node`)
     - Plus host `ultra build --target js` ESM output ([RFD0003](docs/rfds/RFD0003-wasm-and-js-backends.md)).
   - Proves bit-for-bit `S2 == S3` fixed-points + universal `UPUL` `pull` across **all 6/6 zero-`cc` targets** (`macos-arm64`, `linux-arm64`, `linux-x86_64`, `windows-x86_64` PE32+ `.exe`, `wasm`, and `wasi`), AND cross-architecture `S1[ARM64] == S2[WASM]` fixed-point + 4-for-4 cross-runtime determinism.
4. **Live Swap, O(1) Rollback & Signed `pull` Source Capsules (`ultra-rt`, `std/live`, `std/pull`):**
   - Epoch-tracked schema-compatibility verification, COI-verified atomic `swap` without dropping state, O(1) 16-epoch `rollback`, JSON `inspect`, and BLAKE3-verified `ULIV` binary checkpoints.
   - Every compiled artifact embeds a BLAKE3-verified `UPUL` (or host `ULTR`) source capsule; `pull` extracts byte-identical source across all targets and rejects 1-bit tampering (`exit 1`), closing the self-reproducing binary quine loop (`pull` -> rebuild -> exact `sha256`).

---

## 3. Zero-Ceremony Hierarchical Module System

UltraLang's module system is designed for minimum agent token overhead (~10× fewer module tokens than Rust) with zero boilerplate:

- **Directory Entry Points:**
  - `lib.ultra` defines a library module directory (e.g., `std/lib.ultra`, `std/net/lib.ultra`, `std/net/http/lib.ultra`, `mylib/lib.ultra`); `ultra check mylib/` and `ultra test mylib/` work directly without requiring `main.ultra`.
  - `main.ultra` defines an executable directory entry point; multi-file directories merge additively (including additive `state SameName` declarations).
- **Relative & Standard Library Imports (`use`):**
  - `use std` / `use std/lib` — imports the curated standard library umbrella.
  - `use std/<mod>` or `use std/net/http` — imports flat or hierarchical stdlib modules.
  - `use ./a`, `use ./sub/mod`, `use ../shared` — relative path imports resolved from the importing file's directory; diamond imports are automatically deduplicated.
- **Aliased Imports (`use ... as alias`):**
  - `use std/net/http as h`, `use std/net/http/errors as e`, `use ../mylib as ml`.
  - Access exported functions, `io`s, structs, and constants via `h.http_parse_req`, `msg:h.HttpMsg`, `e.HTTP_ERR_BAD_REQ`, `ml.combine`.
- **0-Token File-Private Visibility (`_private`):**
  - Any symbol starting with `_` (`const _MAX`, `struct _Box`, `fn _calc`, `io _helper`) is automatically **file-private** and module-mangled.
  - Two modules can define identical private names (`_MAX`, `_Box`, `_helper`) with completely different layouts/values without colliding.
  - External callers (both unqualified and aliased `a._helper`) are rejected at compile time with crisp diagnostics (`does not export ...`).
- **Optional Explicit `export` Whitelist:**
  - Adding `export pub_compute` restricts a file's external API exclusively to listed symbols (non-listed symbols are mangled/private to external callers), while inline `test` blocks in the same file can still test private helpers directly. Exporting a non-existent symbol is a compile error.

---

## 4. Complete Pure-UltraLang `std/` Module Catalog

All modules in `std/` are **pure UltraLang (`ext:0`, zero C runtime additions)**, embedded in `ultra-ir`, deduplicated across module graphs, and verified with inline `test` blocks (**`202/202`** tests across JIT, Cranelift `--aot`, AND recursive zero-`cc` `ultrac test --native std` in **`606.8 ms`** — `1.29×` faster after `v0.69` IR inlining + DCE).

### Umbrella & Hierarchical Trees (`std/net/http/`, `std/crypto/`, `std/compiler/`)
| Module | Purpose & Exports |
| --- | --- |
| `std/lib.ultra` | Root `use std` umbrella re-exporting `math`, `str`, `bytes`, `fmt`, `parse`, `sort`, `utf8`, `base64`, `blake3`, `csv`, `glob`, `net` |
| `std/net/lib.ultra` | `use std/net` networking umbrella (`use ./http`) |
| `std/net/http/lib.ultra` | `use std/net/http` hierarchical RFC 9110/9112 HTTP/1.1 package (`errors`, `url`, `chunked`, `parser`) |
| `std/net/http/errors.ultra` | `HTTP_OK`, `HTTP_ERR_BAD_REQ`, `HTTP_MAX_HEADERS`, error constants |
| `std/net/http/url.ultra` | RFC 3986 `url_encode`, `url_decode`, `url_query_get` |
| `std/net/http/chunked.ultra` | Strict RFC 9112 `http_decode_chunked` transfer-encoding decoder |
| `std/net/http/parser.ultra` | Zero-copy `HttpMsg` struct, `http_msg_new`/`reset`, `http_parse_req`/`resp`, header accessors, anti-smuggling & CRLF-guarded writer |
| `std/crypto/lib.ultra` | `use std/crypto` pure-UltraLang cryptographic hash umbrella (`md5`, `sha1`, `sha256`, `sha512`) — zero collisions with `std/blake3` & `std/macho` |
| `std/crypto/md5.ultra` | RFC 1321 MD5 (`md5_raw`, `md5_push_hex`, `md5_hex`, `md5_bytes_hex`) |
| `std/crypto/sha1.ultra` | FIPS 180-4 SHA-1 (`sha1_bits_hex`, `sha1_raw`, `sha1_hex`, `sha1_bytes_hex`) |
| `std/crypto/sha256.ultra` | FIPS 180-4 SHA-224 & SHA-256 (`sha256_family_bits_hex`, `sha224_raw`/`hex`/`bytes_hex`, `crypto_sha256_raw`/`hex`/`bytes_hex`) |
| `std/crypto/sha512.ultra` | FIPS 180-4 SHA-384, SHA-512, SHA-512/224 & SHA-512/256 (`sha512_family_bits_hex`, `sha384_*`, `sha512_*`, `sha512_224_hex`, `sha512_256_hex`) |
| `std/compiler/lib.ultra` | `use std/compiler` modular self-hosting compiler umbrella (`ir`, `c99`, `arm64`, `x86_64`, `wasm`), re-exported by 1-line `std/ultra.ultra` |
| `std/compiler/ir.ultra` | Core `UltraEnv` IR, lexer, parser, IR optimizer (`__u_opt_inline` + `ultra_opt_dce`), canonical formatter, BLAKE3 hasher, live bytecode VM, hot-swap/rollback (`4,282` LOC) |
| `std/compiler/c99.ultra` | Self-hosted C99 AOT emitter & test runner backend (`775` LOC) |
| `std/compiler/arm64.ultra` | Zero-`cc` native ARM64 multi-tier register-allocated backend: macOS Mach-O + Linux static ELF64 (`7,135` LOC) |
| `std/compiler/x86_64.ultra` | Zero-`cc` native x86-64 multi-tier register-allocated + CISC mem/imm-folding backend: Linux static ELF64 + Windows PE32+ `.exe` (`7,065` LOC) |
| `std/compiler/wasm.ultra` | Zero-`cc` stackified, local-compacted WebAssembly 1.0 & WASI Preview 1 backend (`7,649` LOC) |

### All 28 Flat Pure-UltraLang Modules (`use std/<mod>`)
| Category | Module | Key APIs & Verification |
| --- | --- | --- |
| **Text & Core** | `std/str` | `str_lower_in_place`, `str_upper_in_place`, `str_starts_with`, `str_ends_with`, `str_trim_start`, `str_trim_len` |
| | `std/math` | `abs_i64`, `clamp_i64`, `min_i64`, `max_i64` |
| | `std/float64` | Pure-UltraLang IEEE-754 software binary64 (`f64_from_i64`/`to_i64`/`add`/`sub`/`mul`/`div`/`mod`/`sqrt`/`exp`/`log`/`sin`/`cos`/`atan2`/`pow`/`parse`/`fmt`/`fmt_spec`/`fmt_awk`, differential-verified vs Python IEEE-754) |
| | `std/bytes` | `bytes_eq`, `bytes_index_u8`, `bytes_count_u8`, `bytes_reverse_in_place`, `bytes_slice_copy` |
| | `std/fmt` | `fmt_push_repeat`, `fmt_push_hex_u64`, `fmt_push_pad_i64` |
| | `std/parse` | `is_ascii_digit`, `is_ascii_alpha`, `is_ascii_alnum`, `is_ascii_space`, `parse_hex_u64`, `parse_u64_strict` |
| | `std/sort` | `vec_is_sorted`, `vec_binary_search`, `vec_dedup_in_place` |
| | `std/glob` | Iterative O(N×M) POSIX `glob_match` (`*`, `?`, `[a-z]`, `[!...]`, `\`) |
| **Codecs & Web** | `std/utf8` | Full RFC 3629 `utf8_char_count`, `utf8_is_valid` (`2.52 GB/s` ASCII / `1.75 GB/s` multibyte in AOT) |
| | `std/base64` | Branchless LUT RFC 4648 `base64_encode` (`1.37 GiB/s`), `base64_decode` (`1.27 GiB/s`), `217/217` parity |
| | `std/csv` | RFC 4180 `csv_write_field`, `csv_next_field` |
| | `std/json` | Iterative O(1)-stack RFC 8259 `json_is_valid`, zero-copy `JsonDoc` DOM/query & writer (`104/104` vs `serde_json`) |
| | `std/zlib` | Pure-UltraLang RFC 1951 DEFLATE (stored/fixed/dynamic Huffman) + RFC 1952 GZIP + RFC 1950 ZLIB + CRC-32 + Adler-32 (`72/72` + `18/18` vs Python `zlib`, 22/22 tamper rejections) |
| | `std/regex` | Linear-time ReDoS-proof Thompson NFA / lock-step `O(N*M)` PikeVM w/ 9 captures (`159/159` vs Python `re`; 5 ReDoS bombs in `<0.5 ms` total) |
| | `std/http` | Zero-copy RFC 9110/9112 HTTP/1.1 parser, chunked decoder, URL codec & serializer (`132/132` vs Python `http.client`/`urllib.parse`, `47/47` smuggling attacks rejected) |
| **Verification** | `std/checker` | Full relational COI BFS model checker (`tbl`/`rel`/`queue`/`fn`/all invariants, shortest counterexample traces, exact `34/34` = `27,931/27,931` parity with Rust `ultra-check`) |
| | `std/dst` | FoundationDB/TigerBeetle-style deterministic PRNG, virtual clock/min-heap, network partition/drop/crash & disk crash/torn/bit-rot simulator, FNV-1a replay digest, delta-debug shrinker (`24 -> 2` steps, `1,000/1,000` seeds) |
| | `std/oracle` | Pure-UltraLang randomized differential CLI oracle framework on `std/dst` (`oracle_seed_from_env`, `oracle_trials_from_env`, `oracle_sh_quote`, `oracle_temp_path`, `oracle_gen_text`/`pattern`/`mutate_lines`, `oracle_run_pair`, `oracle_first_diff`, `oracle_format_mismatch`/`summary`, `oracle_emit_summary`; 9/9 inline tests; drives **`3,000+` randomized trials** across **all 10/10** `examples/*/tests/oracle.ultra` drop-ins) |
| **Live & Pull** | `std/live` | Epoch-tracked schema compatibility checker, atomic `live_swap`, O(1) 16-epoch `live_rollback`, `live_inspect_json`, BLAKE3-verified `ULIV` checkpoints |
| | `std/pull` | BLAKE3-verified `UPUL` source capsule pack/append/extract (preserving Mach-O `codesign -v`) + host `ULTR` IR extraction + 1-bit tamper rejection |
| **Crypto & Targets** | `std/blake3` | Spec-compliant pure-UltraLang BLAKE3 Merkle-tree hash (`blake3_hash`, `blake3_hex`, `blake3_bytes_hex`, bit-for-bit parity vs Rust `blake3::hash`) |
| | `std/arm64` | Pure-UltraLang AArch64 machine-code encoder + optimizer |
| | `std/x86_64` | Pure-UltraLang AMD64 machine-code encoder (REX/ModRM/SIB/RIP/Jcc/CMOV/syscalls) + static Linux x86-64 ELF64 builder & verifier (`llvm-mc` 0 errors) |
| | `std/wasm` | Pure-UltraLang WebAssembly 1.0 binary encoder (ULEB/SLEB, `IMPORT`, all sections, `wasm_mod_*`, `wasm_validate_basic`) |
| | `std/macho` | Pure-UltraLang FIPS 180-4 SHA-256 + ARM64 Mach-O 64-bit executable + inline ad-hoc `LC_CODE_SIGNATURE` emitter |
| | `std/elf` | Pure-UltraLang static Linux AArch64 (`EM_AARCH64`) ELF64 executable builder, `svc #0` syscalls & structural verifier |
| | `std/pe` | Pure-UltraLang Windows x86-64 PE32+ `.exe` + `kernel32.dll` IAT builder & structural validator (`object::PeFile64` + `llvm-mc` + `llvm-readobj` + x64 step-emulator verified) |
| **Compiler** | `std/ultra` | 1-line compatibility re-export (`use std/compiler`) of the modular 6-file `std/compiler/` Stage-2/Stage-3 self-hosting compiler (lexer, parser, canonical formatter, BLAKE3 IR hasher, live reflective VM, C99 emitter, and 6 zero-`cc` native targets) |

---

## 5. Verified Drop-In CLIs (10/10 = `2,273/2,273` Parity) & Examples Index

### 10/10 POSIX/macOS Drop-Ins (`ext:0`, Zero-`cc`/Zero-`libc` Native Builds)
All 10 compile natively via `ultrac_native_s3 build --native` (`PATH=""`, `nm -u` empty, `codesign -v` valid) in **~258–264 ms total** and pass **100% (`2,273/2,273`)** byte-for-byte differential torture tests against Apple `/usr/bin/*` — plus **`3,000+` pure-UltraLang randomized differential oracle trials** across **all 10/10** drop-ins (`examples/{ultragrep,ultrased,ultrawc,ultrasort,ultradiff,ultrashasum,ultragzip,ultraawk,ultrafind,ultratar}/tests/oracle.ultra` using `use std/oracle`, verified by `oracle_dst_e2e` 10/10):

| App | Differential Parity | Zero-`cc` Build / Size | Verified Native Performance (Cranelift AOT) |
| --- | --- | --- | --- |
| `examples/ultrawc` | **`165/165`** vs `/usr/bin/wc` | `8.75 ms` / `66.2 KB` | **`5.1×–21.7×`** on 100 MiB ASCII (`-m`: `21.74×`), **`3.1×–14.3×`** on 50 MiB dense UTF-8 |
| `examples/ultrashasum` | **`174/174`** vs `/usr/bin/shasum` | `37.95 ms` / `280.8 KB` | **`1,420.7 MiB/s`** HW SHA-256 (`4.45×`), **`461.5 MiB/s`** pure-UltraLang SHA-512 (`1.28×` C), **`4,258 MiB/s`** CRC-32 |
| `examples/ultradiff` | **`251/251`** vs `/usr/bin/diff` | `24.84 ms` / `198.3 KB` | **`9.5×–40.3×`** faster on 50k lines (`-c`: `39.15×–40.33×`, `-u`: `9.55×–9.85×`) |
| `examples/ultrasort` | **`261/261`** vs `LC_ALL=C /usr/bin/sort` | `16.01 ms` / `115.7 KB` | Beats `/usr/bin/sort` on **8/8** 200k-line workloads (`-n`: `3.11×`, `-c`: `1.92×`, `-k`: `1.90×`, `-f`: `1.65×`) |
| `examples/ultragzip` | **`144/144`** vs `/usr/bin/gzip` | `16.20 ms` / `115.7 KB` | **`3,889 MiB/s`** decompress / **`3,968 MiB/s`** test on 50 MiB text; full RFC 1952 metadata + multi-member |
| `examples/ultrased` | **`315/315`** vs `/usr/bin/sed` | `27.32 ms` / `198.3 KB` | **`2.4×–18.2×`** faster (200k `-E s/[0-9]+/NUM/g`: `18.22×`, `/row_123/d`: `11.90×`, `s/alice/bob/g`: `9.48×`) |
| `examples/ultragrep` | **`318/318`** vs `/usr/bin/grep` (`egrep`/`fgrep`) | `29.54 ms` / `214.8 KB` | **`7.1×–108.3×`** faster than `/usr/bin/grep` AND beats **`ripgrep (rg)` on 9/10** benchmarks (`-Fi`: `1.73× rg`, `-F`: `1.31× rg`, `-E` alt: `1.28× rg`, `-r`: `1.12× rg`) |
| `examples/ultraawk` | **`202/202`** vs `/usr/bin/awk` | `51.73 ms` / `412.9 KB` | **`12.62×–14.54×`** faster across all 5 100k-line workloads (powered by `std/float64`, recursive fns, `getline`, pipes) |
| `examples/ultrafind` | **`232/232`** vs `/usr/bin/find` | `24.60 ms` / `181.7 KB` | **`1.70×–2.41×`** faster on 10k-file zero-`lstat` trees (`dir_list_typed`, full boolean AST, `-exec`/`-delete`/`-prune`) |
| `examples/ultratar` | **`211/211`** vs `/usr/bin/tar` | `23.11 ms` / `165.2 KB` | Beats `/usr/bin/tar` on **6/6** 1k-file ops (`-cf`: `4.07×`, `-czf`: `3.02×`, `-tf`: `2.18×`, `-xf`: `1.71×`); USTAR + PAX + GNU + `-z` |

### Additional Standalone Engines, Servers & Live SDL2 Apps (`examples/*`)
- **Compiler & Harness:** `examples/ultrac` (self-hosted 6-target zero-`cc` compiler & binary quine), `examples/harness` (4-agent live-swappable HTTP tool-calling coding harness, [RFD0002](docs/rfds/RFD0002-harness-wake-inbox.md)).
- **Data, Build & VCS (`ext:0`):** `examples/ultrajq` (`71/71` vs `jq-1.8.2`, `2.26×–4.68×` faster), `examples/ultradb` (`31/31` crash-safe WAL KV, `3.56M ops/s`, `10.9×` `sqlite3`), `examples/ultracsv` (`51/51` vs Python `csv`, `7.9×–21.0×` faster), `examples/ultrasql` (`40/40` vs `sqlite3`, `2.29×–3.65×` faster), `examples/ultramake` (`35/35` vs `/usr/bin/make`), `examples/ultragit` (`42/42`, `4.54×` faster than `/usr/bin/git` on 1k-file workflow).
- **Network Services:** `examples/ultrahttp` (`ext:0`, `io_poll` HTTP/1.1 server, `31,287 req/s` 8-thread = `4.91×` Python `http.server`), `examples/ultraredis` (`ext:0`, `io_poll` RESP2 KV + AOF, `1.52M–2.12M ops/s`), `examples/ultraproxy` (`ext:0`, `io_poll` HTTP/1.1 reverse proxy & load balancer, `22,693 req/s`), plus `examples/redis`, `examples/http_server`, `examples/chat_server`, `examples/task_queue`, `examples/rate_limiter`.
- **Live-Evolved Interactive SDL2 Games/Creative Apps:** `examples/galaga` (3-agent live-evolved arcade shooter + chiptune), `examples/doomlike` (*ULTRA // BELOW* raycasting FPS), `examples/tetris`, `examples/snake`, `examples/breakout`, `examples/life_studio`, `examples/asteroids`, `examples/synth_seq`.

---

## 6. Honest Engineering Boundaries & Firecracker Audit Guarantees

UltraLang never fakes proofs or hides bounds. As of `v0.64`, **ALL 5/5 Firecracker-class soundness audit findings** are fixed and enforced in **both** Rust (`crates/ultra-check`, `crates/ultra-jit/src/aot.rs`) and self-hosted `std/checker.ultra`:

1. **Honest `exhaustive:false` on Bounded Exploration:**
   - Default model-checker exploration budgets are `max_param_domain = 6`, `max_cap = 8`, `max_arg_combos = 256`.
   - If COI-sliced exploration hits **any** bound — post-COI container `cap > 8`, truncated parameter domain `> 6`, arg-combo cap `> 256`, state cap, or incomplete `fn` evaluation — the checker MUST report **`exhaustive:false`** (never `exhaustive:true`).
   - Current corpus verification truth (`v0.64`, exact 1:1 parity between Rust `ultra-check` and self-hosted `std/checker.ultra`): **`27,931 / 27,931` reachable states across 34/34 examples** — **29 apps `exhaustive:true`** (e.g., `ultrac=36`, `ultragzip=31`, `ultratar=37`) and **5 apps honestly `exhaustive:false`** (`chat_server`, `http_server`, `rate_limiter`, `redis`, `task_queue`).
2. **COI-Exact Observable Parameter Pruning:** `compute_tx_obs_params` prunes only genuinely unobservable parameters so domain checks remain sound.
3. **Faithful Pure `fn` Evaluation in Model Checking:** 1D/2D `FnVal` array functions are evaluated faithfully in both Rust `ultra-check` and `std/checker.ultra` (no stubbing as `0`).
4. **AOT `tbl` Cardinality Parity:** AOT `tbl` semantics match BTreeMap cardinality and runtime `tx` parameter bounds abort with `0` on out-of-range inputs, matching the model checker.
5. **Strict 6-Point Handle Provenance:** forged raw-integer handles (`b:bytes = 1`, etc.) are rejected statically.
6. **Target Coverage Distinction:**
   - Full `ultrac` self-compilation (`S2 == S3` bit-for-bit + universal 6-target `UPUL` `pull` + 1-bit tamper rejection) is proven across **all 6/6 zero-`cc` targets**: `macos-arm64`, `linux-arm64`, `linux-x86_64`, `windows-x86_64` PE32+ `.exe` (`pe_validate_x86_64 == 1`, `llvm-mc --triple=x86_64-pc-windows-msvc` 0 errors/warnings across `278,332` insns of `ultrac.exe`), WebAssembly 1.0 (`.wasm`), and WASI Preview 1 (`.wasi.wasm`), alongside cross-architecture `S1[ARM64] == S2[WASM]` and `ultrac.wasi S1 == S2` fixed-points.
   - Windows x86-64 PE32+ binaries are structurally and disassembly-verified on macOS (`pe_validate_x86_64` + `object::PeFile64` + `llvm-mc` Win64 + `llvm-readobj` + x64 step-emulator), paired with Windows `#[cfg]` portability in `ultra-rt` and cross-platform GitHub Actions CI/release builds (`macos-arm64`, `linux-x86_64`, `linux-arm64`, `windows-x86_64`, plus WASI seeds).

---

## 7. Empirical Discovery & Complete Release History Ledger (`v0.1` → `v0.71`)

### How UltraLang Was Discovered (`v0.1` → `v0.3`)
`ultralang` was discovered empirically by putting real LLM agents in the loop — running double-blinded evals, live-evolving interactive apps in parallel, mining transcripts for real friction, and landing only strictly general-purpose fixes:

- **`v0.1` → `v0.2` (Theory tested blind, [RFD0001](docs/rfds/RFD0001-ultralang-architecture.md)):** Initial positional SSA (`@0`, `@1`), interval/shape types, bounded relational `state`/`tx`/`inv` BFS checking, and single-pass Cranelift JIT passed 5/5 double-blinded eval tasks vs C (`clang -O2 -fsanitize=address,undefined`) on DeepSeek v4.1-flash (`life`: 9L/113B vs 17L/716B C; ~163 µs vs ~433 ms check+run). Positional re-indexing burned 178k tokens on `irc_room`; adding **alpha-equivalent named local SSA bindings** (`f090180`, identical BLAKE3 hashes) cut `irc_room` `178k → 46.6k` tokens, `trapped_water` `19.9k → 11.3k`, and `balanced_parens` `27.5k → 17.5k`.
- **Live-evolving real software:** Booted blank SDL2 windows and live-evolved `examples/galaga` (3 parallel agents), `examples/doomlike`, and `examples/harness` (4 parallel agents, [RFD0002](docs/rfds/RFD0002-harness-wake-inbox.md)) via Unix-socket `ultra swap`/`rollback`/`inspect`/`pull` without restarting processes.
- **`v0.3` (Multi-agent friction fixes & JIT/checker soundness):** Added multi-file merging & additive `state`, `ultra check --against <pid|sock>`, single-file `ultra swap`, named table columns, explicit non-variadic ARM64 FFI contract, inline `if`/`elif`/`while` & parenthesized sub-expressions, char/hex/first-class string literals, `buf_*`/`ptr_*`/`arg_*` ops, standalone `ultra build`, duplicate-symbol & smart diagnostic hints, 15.6× faster slot-indexed `io` VM + Cranelift `io_jit` (Levenshtein within `1.2×–1.6×` of `clang -O3 -mcpu=native` on M4 Pro; 963 GCUPS via Metal FFI), and sound `call <fn>` evaluation in `tx` (`6139dbc`, `1.55×–2.96×` faster zero-alloc BFS).

### Corpus-Driven Radical Upgrades Ledger (`v0.4` → `v0.71`)

| Version / Focus | Empirical Finding | Architectural / Language Upgrade | Measured Impact |
| --- | --- | --- | --- |
| **`v0.4`–`v0.10`** COI, 100% Native AOT, Structs/Arrays/Bytes/Map/SIMD/Vec/Sort | 13/13 apps hit 4,096-state BFS cap; only 14.5% of `io` compiled natively (6.7 MB binaries, 34 ms startup); 2,981 call prefixes, 1,418 raw `ptr`/`buf` offsets, 2,115L hand-rolled builders/maps, 316 macOS `ext`s | Exact SSA **COI invariant slicing** + `inv expr` + `dead_tx`; **100% native Cranelift `io`** + **True AOT Mach-O/ELF**; unified direct calls, `const`, infix, `match`, `for`, `;`; typed `struct` + BCE `array`/`vec`/`bytes` + dense `map` + escape analysis; zero-`extern` I/O & SIMD byte-stream algebra (`mem_find_class` NEON `vqtbl4q_u8`); `str_eq`, inline `if..then..else..end`, `vec_sort` | **623/623 (100%)** native; binaries shrink **80×** (`6.7 MB → 70–231 KB`), startup **9× faster** (`34 → 3.8 ms`); `mem_find_class` **6.91 GB/s**; `map`+`bytes` **9.04M ops/s**; `ultrawc` beats `/usr/bin/wc` `2.8×–16.4×`; `ultrajq` (`71/71`) beats `jq-1.8.2` `2.20×–4.43×`; `ultrasort` (`40/40`) beats `/usr/bin/sort` up to `3.00×`; `ultragrep` beats `rg` on 50 MB `-F -c`/`-Fi -c`/`-E -c`/`-r -F -l` |
| **`v0.11`–`v0.20`** `map_sort`, `lut`, `return`/`continue`, `ext:0`, Slab Map, `for_lines`/`for_split`, `dir_list`, Direct `tx` Regs, Inlined AOT Ops | 65% of CLI code was hand-rolled map sorts & 18-line LUTs; `io` lacked `return`/`continue`; CLIs still needed `c_exit` `ext`; per-key map `malloc` & manual line scanners; `reg_get`/`reg_set` boilerplate | `map_sort`, 1-line NEON `lut`, unary `-(expr)`; early `return`/`continue` in `io` + undefined-var checker; portable `exit`, `io_read_all`, `file_append`, `map_add_i64`; 64 KB bump-slab `UltraMap` + `DIGITS200` + inlined AOT map/clear/fixed-`mem_eq`; zero-alloc `for_lines`/`for_split`; portable `dir_list`/`path_stat`/`env_get`; direct `tx` register reads/writes | **All 5 modern CLIs drop to `ext:0`** (`258/258`); Haiku 5.5 8/8 blind eval **3.95× smaller than C11**, `word_freq_cli` **14.5× fewer total tokens than v0.11**; DeepSeek v4.1 8/8 **3.19× smaller than C11**; Gemini 3.5 `word_freq_cli` `FAIL → PASS 4/4` (**43.4× fewer tokens**); `ultradb` **3.56M ops/s (`10.9×` `sqlite3`)**; `ultracsv` **21.1×** Python `csv`; built `ultrafind` (`ext:0`, `27/27`) |
| **`v0.21`–`v0.26`** Cached AOT Runtime, Portable Regex + SIMD, `dir_list_typed`, `bytes`-Handle Polymorphism | AOT recompiled C runtime (~400 ms); POSIX regex needed OS offsets & re-init NFA on literals; `dir_list` forced redundant `lstat`s; `ultragrep` still carried 24 macOS `ext`s | Content-addressed cached `rt_<hash>.o`; portable `re_compile`/`re_match`/`re_find` with SIMD literal & 256B bitmap fast paths; multi-token `!`/`-` lowering; `dir_list_typed` (`d_type`); `str_eq` 4-arg & uniform `bytes`-handle polymorphism across all 10 FS/env/regex ops | Warm AOT builds **2.3×–3.7× faster (`103–148 ms`)**; `ultrafind` **`2.00×` faster** than `/usr/bin/find`; `ultrased` (`30/30`) up to **`7.64×`** `/usr/bin/sed`; `ultraawk` (`50/50`) **`11.8×–14.1×`** `/usr/bin/awk`; `ultragrep` upgraded **`ext:24 → ext:0`** (`125/125`, `5.5×–40.2×` `grep`); objective Haiku `csv_sum_cli` beats clean `clang -O2` on **every** metric |
| **`v0.27`–`v0.34`** NEON `MultiLit`, Portable TCP & `io_poll`, POSIX FS, HW SHA-256/CRC-32, DEFLATE/GZIP, `proc_exec`, Compact Spec | Regex `A\|B\|C` fell back to `regexec`; TCP/event-loops/FS/crypto/compression/subprocess still lacked `ext:0` builtins; `AGENT_SPEC` grew to 9,884 B | NEON `LiteralIcase` & ERE `MultiLit`; portable `tcp_listen`/`port`/`accept`/`connect`/`io_close`, `io_poll`, `io_set_nonblock`; `tx return` + `--repl` error hints; `dir_create`/`path_remove`/`path_rename` + fast small `file_read`; HW `mem_crc32`/`mem_sha256`; `mem_compress`/`mem_decompress` (DEFLATE/zlib/gzip); `proc_exec`; `AGENT_SPEC` `-35.4%` (`6,384 B`) | `ultragrep` `re_alt_lines` **51.7× faster (`47.8×` `grep`, `1.17×` `rg`)**; `ultradiff` (`82/82`, `9.68×`); `ultrahttp` (`24/24`, `31,287 req/s` = `4.91×` Python); `ultraredis` (`36/36`, `1.36M–2.12M ops/s`); `ultraproxy` (`27/27`, `22,693 req/s`); `ultrashasum` (`1,377 MiB/s` SHA-256 = `4.30×`); `ultragit` (`42/42`, `4.54×` `git`); `ultragzip` (`35/35`); `ultrasql` (`40/40`, `2.29×–3.40×` `sqlite3`); `ultramake` (`35/35`) |
| **`v0.35`–`v0.40`** Hard Zero-C Split, Pure `std/` (1→10), AOT Inlining/BCE/LICM/DSE, Named Cols, `for_runs` | Growing `STATIC_RT_C` blurred OS kernel vs stdlib; pure-UltraLang helpers paid AOT call/reload overhead; `tx` lacked runtime domain checks & named col names | **Frozen OS kernel** + memory-safe `bytes[i]`/`b[i]=c` w/ BCE; **10/10 pure `std/` modules** (`str`, `math`, `glob`, `bytes`, `fmt`, `sort`, `parse`, `utf8`, `base64`, `csv`); anonymous `inv`; `$S` `map_*`; sound runtime `tx` bounds; AOT leaf+guard-clause inlining, BCE+LICM data-ptr hoisting, post-inline const/copy-prop + DSE + pure-`fn` inlining + `tx` `return_val` parity; named cols & `for_runs` | **0 C runtime additions**; `bytes[i]` `2.59 GB/s` (5-insn ARM64 loop), `vec[i]` `20.50 GB/s`, `utf8_is_valid` `2.52 GB/s`, `inlined_starts_with` `1.31 Gops/s` (`4.50×`), 10,692 dead stores removed; **DeepSeek v4.1 full 8/8 = 100% PASS** (`-24.9%` TotalTok, `-64.7%` wall, **`3.44×` smaller than C11**, fewer turns than C on 7/8 tasks) |
| **`v0.41`–`v0.50`** AOT Reg-Promo, `const_get` BCE, `rotr`, Strength-Reduction, SWAR `parse_i64`/Mem/Map Inline, CSE/LICM, `ultra test`, **10/10 Drop-Ins (`2,273/2,273`)** | Tight push/LUT/crypto/div/parse/mem/map loops still hit out-of-line C calls or redundant reloads; lacked inline `test` blocks; needed full 100% POSIX/macOS parity across all 10 Unix tools | Loop-carried SSA push reg-promotion (`bytes_push_u8`/`vec_push`/`bytes_push` 1..16/`bytes_push_i64`); range-tracked `const_get` BCE; `BitDef` + demanded-bits `ushr`/`rotr` peepholes; Granlund-Montgomery constant `mul`/`div`/`mod`; inline SWAR `parse_i64` & `mem_find_u8`; branchless if-conversion; inline dynamic `mem_eq`/`mem_cmp`/`mem_cmp_ci`/`mem_set`; inline `UltraMap` probe fast paths; bitwise `\|=`/`&=`/`^=`/`<<=`/`>>=`; CSE + `struct`/`buf` LICM; first-class **`test` blocks + `ultra test`** | **0 C runtime additions**; `bytes_push_u8` `2.1 GB/s`, `bytes_push_const` `6.50 GB/s` (`5.20×`), `bytes_push_i64` `181M ints/s`, `parse_i64` `235M ints/s`, `map_add_i64` `182M ops/s` (`2.62×`), pure-UltraLang SHA-512 **`461.5 MiB/s` (`1.28×` C!)**, `std/base64` **`1.37 GiB/s`**, `buf_get` LICM `7.60×`; **10/10 true 100% POSIX/macOS drop-ins completed (`2,273/2,273` torture tests)** beating system tools across every suite; `46/46` `ultra test std/` (`42 ms` JIT & `--aot`) |
| **`v0.51`–`v0.55`** True Self-Hosting Bootstrap, `ultrac` CLI, `std/macho`, `std/checker`, **Zero-`cc`/Zero-`libc` Native Fixed-Point**, `std/elf` | Compiler, hashing, model checking, and native codegen still lived in Rust; needed self-hosting fixed-point without `cc`/`ld`/`codesign`/`libc` | Added `std/blake3`, `std/arm64`, `std/ultra`, `std/macho`, `std/checker`, `std/elf` & `examples/ultrac`; raw-syscall macOS ARM64 native backend with inline ad-hoc `LC_CODE_SIGNATURE` | **Holy Grail Fixed-Point (`v0.54`–`v0.55`):** `ultrac_native_s2 -> ultrac_native_s3` (`PATH=""`, `nm -u` empty, `codesign -v` OK) produces **bit-for-bit identical signed Mach-O** (`S2 == S3`) in `206–314 ms` (`18.8×–20×` faster than `cc`); `std/checker` hits **exact 34/34 parity** with Rust; `ultrac_native_s3 test --native std` runs `11.5×` faster than Cranelift `--aot`; `std/elf` emits `300 B` static Linux AArch64 ELF64 in `2–3 µs` |
| **`v0.56`–`v0.60`** ARM64 Regalloc, Linux ARM64 & x86-64 Cross-Compile, **10/10 Zero-`cc` Drop-Ins**, Binary Quine (`std/pull`), `std/live`, `std/wasm`, `std/json` | Needed native optimization, multi-arch zero-`cc` targets (Linux ARM64, Linux x86-64, Wasm), closed-loop `pull` quine, and all 4/4 pillars in one self-hosted binary | Loop-weighted ARM64 callee-saved regalloc + inline `bytes`/`vec`/`ptr`/`buf` + leaf frameless 14-reg alloc; `std/pull` (`UPUL` capsules), `std/x86_64`, `std/live` (`ultrac live`), `std/wasm` (`--target wasm`), `std/json` (`104/104` vs `serde_json`) | **Zero-`cc` `ultrac_native_s2` BEATS Cranelift Stage 1** (`182–208 ms` vs `228–259 ms`, `55.8×–57.7×` faster than `cc`); **ALL 10/10 drop-ins (`2,273/2,273`) compiled in `254–257 ms` total** (`PATH=""`, `nm -u` empty); **closed-loop quine (`pull` -> rebuild -> exact `sha256`)** across 4 targets; live `std/blake3.wasm` (`17.5 KB`) in `bun`; **ALL 4/4 pillars united in `ultrac_native_s3`** |
| **`v0.61`–`v0.63`** WASM-in-WASM Fixed-Point, 5-Pass WASM Opt, x86-64 Regalloc, **5th Target WASI Preview 1**, `std/zlib`, `std/regex`, `std/http` | Needed WASM-compiling-WASM fixed-point, x86-64 regalloc, WASI CLI target, and pure-UltraLang DEFLATE/regex/HTTP libraries | Pure-WASM `UltraMap` + 256 MiB heap + 5-pass WASM optimizer (`-47.6%` `CODE`, `5.16×` faster); loop-weighted x86-64 regalloc (`-38.9%` `.text`, `-31%` insns); WASI Preview 1 (`--target wasi`); `std/zlib`, `std/regex`, `std/http` | **Cross-arch `S1[ARM64] == S2[WASM]` fixed-point** (`ultrac_compiler.wasm` `1.36–1.42 MB`, self-compiles in `651–665 ms` in `bun` and emits **4/4 targets bit-for-bit identical** to native!); **WASI `ultrac.wasi.wasm` `S1 == S2` fixed-point** (`241.2 ms`) + **`ultrawc.wasi.wasm` 9/9 live on `bun`+`node`** + WASI->Apple Silicon Mach-O bit-for-bit cross-compile (`54.9 ms`)! `std/regex` `159/159` + ReDoS `<0.5 ms`; `std/http` `132/132` + `47/47` smuggling attacks blocked |
| **`v0.64`** **5/5 Firecracker Soundness Fixes**, Cross-Platform CI/Release, **`std/pe`** (Windows PE32+), **`std/dst`** (Deterministic Sim Testing) | Soundness audit found 5 gaps (bounded checks marked `exhaustive:true`, stubbed array `fn`s, AOT `tbl` cap parity, forged raw-int handles); needed CI/release matrix, Windows PE32+, and DST | **ALL 5/5 soundness fixes** in BOTH Rust `ultra-check`/`aot` & self-hosted `std/checker.ultra`; cross-platform GitHub Actions CI & release matrix (`macos-arm64`, `linux-x86_64`, `linux-arm64`, `windows-x86_64`, WASI seeds); **`std/pe`** (25th `std/`, Windows x86-64 PE32+ `.exe`); **`std/dst`** (26th `std/`, FoundationDB/TigerBeetle DST + delta shrinker) | **Exact 34/34 parity (`27,931/27,931` states: 29 `exhaustive:true`, 5 honestly `exhaustive:false`)**; `std/pe` verified (`object::PeFile64` + `llvm-mc` + `llvm-readobj` + x64 emulator); `std/dst` shrinks buggy WAL `24 → 2` steps & passes `1,000/1,000` seeds; `ultrac_native_s3` (`2,097,138 B`, `248.98 ms` = `62.5×` `cc`, `S2 == S3`), `165/165` Cargo tests, `173/173` `ultra test std/` (JIT, `--aot`, `ultrac_s3`, `ultrac_native_s3`), 0 clippy warnings, **0 C runtime additions**, **0 new IR opcodes** |
| **`v0.65`** **Zero-Ceremony Hierarchical Libraries (`lib.ultra`)**, **6th Zero-`cc` Target Windows PE32+ `.exe`**, First-Class **`ultrac test --dst`**, Human-First `README.md` + `.agents/AGENTS.md` | Flat `std/` lacked hierarchical namespaces, relative/aliased imports, and 0-token file-private visibility; `std/pe` was not yet wired as a full `ultrac` target (`S2 == S3`); DST lacked a first-class CLI runner; README mixed human value prop with agent manual | **Hierarchical `lib.ultra` module graph** (`use ./rel`, `use ../rel`, `use ... as alias`, `_private` 0-token file-private mangling, optional `export` whitelist, diamond dedup, cycle diagnostics) in **BOTH Rust `ultra-ir` & self-hosted `ultrac`**; split `std/http.ultra` -> `std/lib.ultra`, `std/net/lib.ultra`, `std/net/http/{lib,errors,url,chunked,parser}.ultra`; wired **6th zero-`cc` target `--target windows-x86_64`** (`ultra_build_native_pe_x86_64`); added **`ultrac test --dst [--seeds N] [--seed S]`**; split human-first `README.md` from `.agents/AGENTS.md` | **~10× fewer module tokens than Rust** & **1-shot 4/4 pass on DeepSeek v4.1-flash**; **`5/5` `module_graph_e2e`**; **6/6 zero-`cc` targets `S2 == S3` + `UPUL` `pull`** (`ultrac.exe` `2,961,408 B` in `230.2 ms`, `pe_validate_x86_64 == 1` 4/4, `llvm-mc` Win64 0 errors across `329,742` insns); `ultrac test --dst` catches buggy WAL `@seed=9` with bit-for-bit replay & passes `100/100` fixed seeds; `ultrac_native_s3` (`2,245,746 B`, `265.66 ms` = `62.2×` `cc`, `S2 == S3`); **`171/171` Cargo tests**, **33/33 `std/` (`ext:0`)**, **34/34 examples (`27,931` states)**, **173/173 `std/` tests (JIT, `--aot`, `ultrac_s3`, `ultrac_native_s3`)**, **10/10 drop-ins (`2,273/2,273`)**, 0 clippy warnings, **0 C runtime additions** |
| **`v0.66`** **The Great `std/` Extraction & Dogfooding Wave** (`std/crypto/`, `std/float64`, **`std/compiler/`** 6-module split, **`-3,412 LOC`** deleted across 6 flagship apps) | Flagship CLIs duplicated ~3.4k LOC of pure crypto, IEEE-754 binary64, glob, gzip, and CSV/JSON logic; `std/ultra.ultra` had grown into a 24,251-line monolith; `ultrac` Pass 2 `use` stripping skipped relative `./` directives inside embedded `UPUL` capsules | Extracted **`std/crypto/{lib,md5,sha1,sha256,sha512}.ultra`** (MD5/SHA-1/224/256/384/512, zero collisions with `std/blake3`/`std/macho`) & **`std/float64.ultra`** (full IEEE-754 binary64 + transcendentals + printf/awk formatting); dogfooded `std/{crypto,float64,glob,zlib,csv,json}` across 6 flagship apps (`ultrashasum`, `ultraawk`, `ultrafind`, `ultratar`, `ultracsv`, `ultragzip`); split 24,251-line `std/ultra.ultra` monolith into **`std/compiler/{lib,ir,c99,arm64,x86_64,wasm}.ultra`** + 1-line `std/ultra.ultra` (`use std/compiler`); fixed `ultrac` Pass 2 relative-`use` stripping for hierarchical `UPUL` quines | **`-3,412 LOC`** deleted (`98+ / 3,510-`) across 6 flagship apps (`ultrashasum` `-1,852`, `ultraawk` `-1,362`, `ultrafind` `-107`, `ultratar` `-40`, `ultracsv` `-29`, `ultragzip` `-22`) with **`1,014/1,014`** torture parity on host `--aot` & zero-`cc` `ultrac_native_s3`; **6/6 targets `S2 == S3` + closed-loop `UPUL` quine** (`ultrac_native_s3` `2,245,746 B` in `265.73 ms` = `59.8×` `cc`); **`174/174` Cargo tests** (`std_crypto_float64_e2e` differential vs Python `hashlib` + IEEE-754), **`45/45` `std/` (`ext:0`)**, **`34/34` examples (`27,931` states)**, **`193/193` inline tests** (JIT & `--aot`; `183/183` `std/` on `ultrac_native_s3` in `675.1 ms`), **10/10 zero-`cc` drop-ins (`2,273/2,273`)**, 0 clippy warnings, **0 C runtime additions** |
| **`v0.67`** **Pure-UltraLang Randomized Differential Oracle Testing (`std/oracle` + 5 CLI Oracle Suites = `1,500/1,500` Trials + 3 Real Edge-Case Fixes) & Reproducible `./evals/` Runner** | Static differential test suites missed rare flag/input edge cases (`ultragrep -w` zero-length matches, `ultradiff` unified context on insert-only/trailing hunks & `-L` labels in brief/binary/identical reports); LLM evals needed a self-contained reproducible CLI across local/GGUF/cloud backends | Added **`std/oracle.ultra`** (`ext:0`, 46th `std/` module, registered in `STD_MODULES`, 9/9 inline tests) built on `std/dst`; added 5 pure-UltraLang randomized differential oracle suites **`examples/{ultragrep,ultrased,ultrawc,ultrasort,ultradiff}/tests/oracle.ultra`** (`use std/oracle`) + `oracle_dst_e2e`; fixed 3 real edge-case bugs uncovered by randomized trials in `examples/ultragrep/matcher.ultra` & `examples/ultradiff/{format,main}.ultra`; added self-contained reproducible **`./evals/`** runner (`bun run evals <suite> <model>` / `bun evals/run.ts`, `browser-llm` + `modules` + `all` suites) | **`1,500/1,500`** randomized differential trials passing byte-for-byte & exit-code parity vs `/usr/bin/{grep,sed,wc,sort,diff}` with deterministic `seed=<S>` replay (`oracle_dst_e2e` 2/2); **3 real CLI edge-case bugs fixed**; **`176/176` Cargo tests**, **`46/46` `std/` (`ext:0`)**, **`202/202` inline `std/` tests** (JIT & `--aot`), `bun evals/run.ts list` verified clean, 0 clippy warnings, **0 C runtime additions**, **0 new IR opcodes** |
| **`v0.68`** **10/10 Pure-UltraLang Randomized Differential CLI Oracles (`3,000+` Trials + Edge-Case Fixes in `ultrashasum`/`ultraawk`) + 9/9 Self-Hosted `ultrac` CLI Subcommand Parity + Recursive `202/202` `ultrac test --native std`** | Only 5/10 drop-ins had randomized oracle suites (missing `shasum`, `gzip`, `awk`, `find`, `tar` — where randomized trials immediately caught `ultrashasum -U` binary detection and `ultraawk` `gsub`/`^` NOTBOL anchoring); self-hosted `ultrac` still lacked direct `spec`/`inspect`/`swap`/`rollback` top-level parity with Rust `ultra` and skipped nested `std/*/*.ultra` subdirs in `ultrac test --native std` | Added remaining 5 pure-UltraLang randomized differential oracle suites **`examples/{ultrashasum,ultragzip,ultraawk,ultrafind,ultratar}/tests/oracle.ultra`** (completing **10/10** drop-ins!) & extended `oracle_dst_e2e` to all 10/10 CLIs; fixed real edge-case bugs in `examples/ultrashasum/main.ultra` (Perl `-T` / `_istext` heuristic for `-U` Universal Newlines) & `examples/ultraawk/{parser,eval}.ultra` (`^` NOTBOL anchor handling in `gsub`/repeated matching); upgraded `examples/ultrac/main.ultra` to **full 9/9 host `ultra` CLI parity** (`spec`, `check`, `run`, `test` [+ `--dst`], `build`, `inspect`, `swap`, `rollback`, `pull` with `PATH=""`) + **recursive subdirectory test discovery** in `ultrac test --native std` (Section 10N in `test_ultrac.py` + `std_bootstrap_e2e` 21/21) | **10/10 pure-UltraLang randomized differential CLI oracles (`3,000+` trials, `oracle_dst_e2e` 10/10)** with byte-for-byte parity & deterministic `seed` replay + **2 real CLI edge-case bugs fixed**; **9/9 self-hosted `ultrac` CLI subcommands (`PATH=""`)**; **recursive `ultrac test --native std` runs ALL `202/202` `std/` inline tests in `677.6 ms` (`29.8×` faster than Cranelift `--aot`!)**; **6/6 zero-`cc` targets `S2 == S3` + `pull`** & **10/10 zero-`cc` drop-ins (`2,273/2,273`)**; **`177/177` Cargo tests** (`std_bootstrap_e2e` 21/21), **34/34 examples (`27,931` states)**, 0 clippy warnings, **0 C runtime additions**, **0 new IR opcodes** |
| **`v0.69`** **Self-Hosted IR Constant-Getter & Leaf Inliner + Whole-Program Call-Graph DCE Across All 6 Zero-`cc` Targets (`-5,613` Calls & `-283` Dead Fns in `ultrac`) + Dedicated Zero-Toolchain `selfhost-only` GitHub Actions CI Job + [RFD0005](docs/rfds/RFD0005-zero-toolchain-bootstrap-cutover.md)** | Self-hosted `std/compiler/` still emitted out-of-line calls for 0-arg constant getters & tiny 1-BB pure leaves plus hundreds of unreachable stdlib functions across all 6 backends; CI still lacked a dedicated zero-Rust/zero-Cargo/zero-`cc` verification gate proving standalone `ultrac` bootstrap independence | Added 2 IR-level optimization passes in **`std/compiler/ir.ultra`** (`__u_opt_inline` 2-round constant-getter folder + 1-BB pure leaf inliner, and `ultra_opt_dce` whole-program call-graph DCE) wired across **all 6/6 backends** (`arm64`, `x86_64`, `wasm`/`wasi`, `c99`) + `v069_ir_opt_inline_and_dce_e2e` (`std_bootstrap_e2e` 22/22); added **`scripts/selfhost-verify.sh`** (8/8 standalone gates under `env -i PATH=""`), dedicated top-level **`selfhost-only`** CI job in `.github/workflows/ci.yml` (`macos-latest` + `ubuntu-latest` with ZERO Rust/Cargo/`cc`/`ld`/`codesign`/`python3`, supporting standalone `ULTRAC_SEED_URL` dispatch), and **`docs/rfds/RFD0005-zero-toolchain-bootstrap-cutover.md`** | **All 6/6 `ultrac` targets shrink (`S2 == S3` + `UPUL` `pull` preserved):** `macos-arm64` `2,262,258 → 2,130,162 B` (**`-5.84%`**, `262.4 ms`), `linux-arm64` `2,240,983 → 2,107,109 B` (**`-5.97%`**, `219.5 ms`), `linux-x86_64` `2,982,806 → 2,712,692 B` (**`-9.06%`**, `219.0 ms`), `windows-x86_64` PE32+ `2,982,400 → 2,712,064 B` (**`-9.06%`**, **`329,742 → 278,332` Win64 insns = `-15.6%`**, `218.4 ms`), `wasm` `1,905,843 → 1,892,649 B` (`-0.69%`), `wasi` `1,894,238 → 1,817,459 B` (**`-4.05%`**, `221.8 ms`); **`ultrac test --native std` (`202/202`) speeds up `781.2 → 606.8 ms` (`1.29×` faster!)**; **`scripts/selfhost-verify.sh` 8/8 gates PASS in `5.06 s`** under strict POSIX-only zero-toolchain `env -i PATH=""`; **`178/178` Cargo tests**, **34/34 examples (`27,931` states)**, **10/10 zero-`cc` drop-ins (`2,273/2,273`)**, 0 clippy warnings, **0 C runtime additions**, **0 new IR opcodes** |
| **`v0.70`** **ARM64 Self-Hosted Multi-Tier Loop-Weighted Register Allocator (`std/compiler/arm64.ultra`) + `examples/ultrajq` Dogfooding `use std/json` (`-211 LOC`) + Live GitHub Actions `selfhost-only` Zero-Toolchain Proof (`runs/50513701701`)** | Self-hosted ARM64 backend only allocated 8 callee-saved regs (`x19..x26`) in non-leaf fns, spilled single-BB temps, emitted redundant zero-init/`movz` stores, and lacked dominated cross-BB constant propagation; `examples/ultrajq` still duplicated a hand-rolled JSON parser/writer (`json.ultra`); `selfhost-only` CI needed live cloud verification | Upgraded **`std/compiler/arm64.ultra`** with multi-tier loop-weighted AAPCS64 regalloc: ALL 9 callee-saved regs (`x19..x27`) in non-leaf fns + Tier-3 `O(N)` linear-scan caller-saved temp reuse (`x13..x17, x8`, exact `call_prefix` tracking), up to **22 regs in leaf fns** (`x1..x7` zero-copy pinned args/free + `x13..x17, x8` + `x19..x27`), dominated cross-BB const prop (`glob_const`), unused-param & definite-init elision, `str xzr`, dead-result suppression on mutator builtins + `v070_arm64_regalloc_x19_x27_and_temps_e2e` (`std_bootstrap_e2e` 23/23); refactored **`examples/ultrajq/{json,cli,schema}.ultra`** onto `use std/json` (`-211 LOC`: `168+ / 379-`) | **ARM64 BEFORE (`v0.69`) → AFTER (`v0.70`):** `ultrac` macOS ARM64 `2,130,162 → 2,064,114 B` (`-3.10%`), **`__text` `835,720 → 764,424 B` (`-8.53%`)**, self-compile **`261.7 → 224.7 ms` (`1.16×` faster, `77.6×` `cc`)**; Linux ARM64 `2,107,109 → 2,046,016 B` (`-2.90%`, `221.3 → 209.8 ms`); 10/10 POSIX drop-ins aggregate file `2,048,628 → 1,883,508 B` (`-8.06%`) & **`__text` `997,848 → 858,112 B` (`-14.00%`)**; **zero-`cc` native drop-in speedups:** `ultrashasum -a 512` (8 MiB) **`101.2 → 29.1 ms` (`3.48×` faster, `__text` `-25.04%`!)**, `ultraawk` 100k **`55.9 → 40.5 ms` (`1.38×`)**, `ultragzip -c` **`57.1 → 44.9 ms` (`1.27×`)**, `ultrased -E` **`90.7 → 74.7 ms` (`1.21×`)**, `ultrajq` 50k **`78.0 → 67.5 ms` (`1.16×`)**, `ultrac test --native std` (`202/202`) **`577.0 → 546.9 ms` (`1.06×`)**; **`ultrajq` (`use std/json`, `-211 LOC`):** **`71/71`** vs `jq-1.8.2` (`1.95×–3.58×` AOT; **`1.09×–2.18×` zero-`cc` native!**) + `36/36` edge cases; **live GitHub Actions `selfhost-only` CI (`runs/50513701701`):** `macos-latest` **8/8 in `3.39 s`** + `ubuntu-latest` **6/6 in `2.57 s`** (local `selfhost-verify.sh` 8/8 in **`4.75 s`** under `env -i PATH=""`); **`179/179` Cargo tests**, **34/34 examples (`27,931` states)**, **6/6 zero-`cc` targets `S2 == S3` + `UPUL` `pull`**, **10/10 zero-`cc` drop-ins (`2,273/2,273`)**, 0 clippy warnings, **0 C runtime additions**, **0 new IR opcodes** |
| **`v0.71`** **4-Target Backend Optimization Sweep (`linux-x86_64`, `windows-x86_64`, `wasm`, `wasi`): Multi-Tier x86-64 Regalloc + Frameless Leaves + CISC Mem/Imm Folding (`std/compiler/x86_64.ultra`) + WASM/WASI Expression-Tree Stackifier, `local.tee`, `i64.eqz`/`br_if` Fusion & Local Slot Compaction (`std/compiler/wasm.ultra`)** | After `v0.70`'s ARM64 regalloc win, x86-64 still spilled single-BB temps to `[rbp-off]`, emitted `movabs $0` instead of `xor r32,r32`, lacked frameless leaves, 3-address `leaq`, and CISC mem/imm ALU/CMP folding; WASM/WASI still materialized every single-use SSA temp through redundant `local.set`/`local.get` pairs with thousands of dead/non-reused `i64` locals | Upgraded **`std/compiler/x86_64.ultra`** with loop-weighted (1/8/64) multi-tier AMD64 regalloc: leaf fns up to **10 regs** (`r10, r11, r8, r9, rsi, rdi` w/ zero-copy arg pinning + `rbx, r12..r14`) & frameless prologues/epilogues, non-leaf 4 callee-saved + `O(N)` Tier-3 caller-saved temp reuse (`r10, r11, r8, r9, rsi, rdi`), cycle-safe parallel arg loading, cross-BB `glob_const`, compact `xor r32,r32`, 3-addr `leaq`, CISC `[rbp+off]` mem/imm ALU/CMP/store folding, BB0 zero-init elision + `v071_x86_64_regalloc_and_imm_folding_e2e` (`std_bootstrap_e2e` 24/24); upgraded **`std/compiler/wasm.ultra`** with Pass 4A/4B intra-BB expression-tree stackifier, `local.tee` forwarding, `i64.eqz`/`br_if` fusion & Pass 4.5 sound dead-local compaction + local-slot reuse + hotness-sorted index assignment | **x86-64 BEFORE (`v0.70`) → AFTER (`v0.71`, self-hosted even w/ `+1,822 LOC` more compiler source; fixed-v0.70-src in parens):** `linux-x86_64` `ultrac` **`2,745,119 → 2,328,765 B` (`-15.17%`; `-20.41%` fixed)**, **`.text` `1,463,920 → 991,040 B` (`-32.30%`; `-38.27%` fixed)**, **`llvm-mc` `282,916 → 212,918` insns (`-24.74%`, 0 err/warn/bad-tgt; `-30.41%` fixed)**, **`(%rbp)` stack ops `110,008 → 46,205` (`-58.00%`; `-63.33%` fixed)**, `xorl` `0 → 14,067`, `leaq` `2,118 → 2,666`; `windows-x86_64` PE32+ `ultrac.exe` **`2,744,832 → 2,328,576 B` (`-15.17%`; `-20.41%` fixed)**, **`.text` `1,462,352 → 989,488 B` (`-32.34%`; `-38.31%` fixed)**, **`llvm-mc` Win64 `282,509 → 212,527` insns (`-24.77%`, 0 err/warn/syscall)**, **`(%rbp)` `110,008 → 46,205` (`-58.00%`)**; `ultrawc` Linux `70,176 → 58,768 B` (`-16.26%`), Win64 `69,632 → 58,368 B` (`-16.18%`, `9,105 → 7,038` insns `-22.70%`, `(%rbp)` `2,213 → 840` `-62.04%`); **WASM/WASI BEFORE (`v0.70`) → AFTER (`v0.71`):** `ultrac_compiler.wasm` `CODE` **`472,865 → 457,143 B` (`-3.32%` self; `409,738 B` = `-13.35%` fixed)**, declared non-param locals **`16,011 → 2,335` (`-85.42%`; `-86.60%` fixed)**, WASM-in-WASM `S1 == S2` in `bun` warm **`145.0 ms`** (fixed-src cold **`783.3 → 638.5 ms` `-18.5%`**, warm **`125.4 ms`**); `ultrac.wasi.wasm` `CODE` **`557,387 → 525,756 B` (`-5.67%` self; `478,631 B` = `-14.13%` fixed)**, locals **`19,078 → 3,031` (`-84.11%`; `-85.10%` fixed)**, WASI `S1 == S2` fixed-src **`252.6 → 225.2 ms` (`-10.8%`)** / self **`260.8 ms`**; fixed-src corpus: `checker.wasm` `CODE` `96,616 → 82,264 B` (`-14.85%`, locals `4,228 → 868` `-79.47%`), `json.wasm` `CODE` `28,051 → 25,260 B` (`-9.95%`, locals `1,219 → 308` `-74.73%`), `ultrawc.wasi.wasm` `CODE` `22,335 → 19,824 B` (`-11.24%`, locals `791 → 314` `-60.30%`); **`scripts/selfhost-verify.sh` 8/8 PASS in `4.79 s`** under `env -i PATH=""`; **`180/180` Cargo tests (`std_bootstrap_e2e` 24/24)**, **34/34 examples (`27,931` states)**, **`test_ultrac.py` Sections 1–10N PASS**, **6/6 zero-`cc` targets `S2 == S3` + `UPUL` `pull`**, **10/10 zero-`cc` drop-ins (`2,273/2,273`)**, 0 clippy warnings, **0 C runtime additions**, **0 new IR opcodes** |
