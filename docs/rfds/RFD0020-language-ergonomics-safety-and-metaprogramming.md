# RFD0020 - Language Ergonomics, Memory/Resource Safety, and Compile-Time Metaprogramming

- Feature Name: `language-ergonomics-safety-and-metaprogramming`
- Status: Proposed (Empirical Design Study)
- Author: `language-ergonomics-audit`
- Start Date: `2026-12-21`
- Corpus Baseline: `origin/main` @ `62043c2317186f454f6373b412896b997da7573a` (`239` `.ultra` files, `176,108` LOC, `5.10 MiB`, `1,995,712` `o200k_base` tokens)
- Raw Empirical Data: `/tmp/ultra_corpus_scan/metrics.json`
- Prerequisites: Phase 1 Rust-Free Bootstrap Cutover (`RFD0012`/`RFD0013`) and Multithreading (`RFD0018`/`RFD0019`)

---

## Executive Summary (Bottom Line Up Front)

An exhaustive empirical scan of **all 239 `.ultra` source files** (`176,108` LOC, `5,351,562` bytes, **`1,995,712` `tiktoken:o200k_base` tokens**) reveals that **~34–40% of UltraLang's total token volume and its highest-severity agent footguns** stem from **eight concrete, non-overlapping language gaps** — led by two massive hidden elephants that did not appear on prior wishlists:

1. **Hand-assembled machine-code runtime cores inside `lib/compiler/` consume `231,235` tokens (`18,716` LOC = `11.59%` of the entire repository, `38.77%` of `lib/compiler/`).** Every ISA backend (`x86_64`, `arm64`, `riscv64`, `wasm`, `macos_x86_64`, `win_arm64`) hand-assembles its own copy of `bytes_push`, `vec_push`, `UltraMap`, `file_read`, `tcp_*`, and `net_poll_*` because UltraLang lacks **userland `@syscall` / typed FFI / C-layout structs** (Gap #7).
2. **Six manually-unrolled SHA compression functions consume `112,383` tokens (`3,230` LOC = `5.63%` of the entire repository)** because UltraLang lacks **bounded `comptime for` unrolling** and `rotr`/`bswap` intrinsics (Gap #8).
3. **Manual string-literal length counting (`"literal" N`) appears `4,774` times (`83,729` line-tokens = `4.20%` of the corpus)** — a notorious BPE-tokenizer LLM footgun — alongside `1,419` inline `(bytes_ptr b) (bytes_len b)` pairs and `677` `(ptr, len)` parameter pairs, because strings and byte slices are not first-class `(ptr, len)` values (Gap #2).
4. **100.0% of all `1,846` struct fields across all `107` structs are untyped/`i64` (`0` non-`i64` fields anywhere in the repo)**, creating `636` untyped handle fields (`95/107` structs), `93` parallel-SoA field groups (e.g., `UltraEnv` has `86` fields, `__UComp` has `96`), `2,049` manual handle re-casts (`v:vec = st.x`), `278` zero-arg `io` constant-getter functions (`12,660` callsites), and `911` unnamed magic integer `op == N` checks across `lib/compiler/` (Gap #5).
5. **General AST/token-tree macros (`macro_rules!`, `defmacro`, proc-macros) are REJECTED.** Corpus data proves that **7 of the top 8 token-waste hotspots are strictly better solved by first-class, statically typed, COI-transparent language features**. Only **two tiny, bounded, non-Turing-complete compile-time primitives** — `comptime for` (bounded unrolling) and `comptime const` (pure `fn` table evaluation) — earn their complexity budget, recovering `~130k+` tokens (`~6.5%` of the repo) at a cost of `<150` LOC in `lib/compiler/ir.ultra`.

Across **5 concrete real-file excerpts** from `lib/compiler/`, `examples/ultragrep/`, `examples/ultrahttp_actors/`, `examples/ultrac/`, and `lib/actor/`, lifting these gaps yields a measured **`-58.1%` token reduction** (`4,625 → 1,938` `o200k_base` tokens) and **`-58.4%` LOC reduction** (`409 → 170` LOC) while converting entire runtime bug classes (FD leaks, string-length off-by-ones, parallel-array desync, opcode magic-number drift, `i64` handle mixups) into compile-time errors.

---

## Core Design Constraint: Minimal Core Language, Push Everything Possible to `std`

> **Hard Rule (Design Directive):** UltraLang's core language and compiler exist solely to provide the smallest orthogonal set of safe, zero-cost building blocks. **Every higher-level data structure, container, formatter, runtime allocator, OS wrapper, and domain primitive MUST live in pure-UltraLang `lib/` (`std`), NOT in compiler syntax or hardcoded compiler builtins.**

### 1. Default to `lib/std/` Over Compiler Syntax or Builtins

Before adding **any** new keyword, syntax sugar, IR opcode, or compiler builtin during Phase 2, every proposal must pass a strict minimality gate:

1. **Can a tiny, orthogonal core mechanism let this live cleanly in pure-Ultra `lib/`?** (e.g., `lib/std/`, `lib/rt/`, `lib/os/`, `lib/fmt/`, `lib/actor/`). If yes, **do not hardcode it in the compiler** — add the minimal core mechanism and implement the feature in `lib/`.
2. **Does adding this to the compiler shrink net compiler LOC/complexity?** Adding `@syscall` + `@repr(C)` (~50 LOC per ISA) deletes `18,716` LOC (`231,235` tokens) of compiler-internal ISA runtime stubs — an unambiguous net shrinkage. Adding a hardcoded builtin for one CLI pattern fails this test.
3. **Is it zero-cost, statically typed, and transparent to COI verification & AI agents?** Anything that adds hidden runtime magic or obscures control flow fails this test.

### 2. Concrete `core` vs `std` Boundary

| Layer | Exact Scope | Rationale |
| --- | --- | --- |
| **Tiny Core Language (Compiler Only)** | • Per-module compilation units (`ModuleId`, `SymbolId`, visibility)<br>• Unambiguous LL(1)/Pratt grammar (`f(a, b)`, fixed reserved keywords)<br>• Scalar `const` & bounded `comptime for` / `comptime const`<br>• Typed `struct` & algebraic tagged `enum` + exhaustive `match`<br>• Minimal parametricity (generic `struct`/`enum`/`io` — monomorphized, no traits/HKTs)<br>• Nominal & `linear handle` + lexical `defer`<br>• 2-register multi-value return + postfix `?` / `catch` (wired to `std` `Result<T, E>` / `Option<T>`)<br>• Quarantined `unsafe`, `rawptr<T>`, `@repr(C)` layout, `@syscall` / thin ABI `extern`, and hardware atomics / sub-word / `rotr` / `bswap` ops | Smallest orthogonal kernel needed to express memory safety, linearity, zero-cost abstractions, and direct-to-metal codegen across all 10 targets without C or `libc`. |
| **Pushed to `std` (`lib/`)** | • `Str` & `Bytes` slice/buffer types and methods (`lib/std/str`, `lib/std/bytes`)<br>• Generic `Vec<T>`, `Map<K, V>`, `Slice<T>`, `Result<T, E>`, `Option<T>` (`lib/std/`)<br>• Non-allocating formatting & interpolation builders (`lib/fmt/`)<br>• Unified runtime allocator, I/O, networking, and poll reactor (`lib/rt/` — replacing `~209k` net tokens of 6× compiler-internal ISA stubs!)<br>• OS descriptors, sockets, process exec, and `TempArtifact` linear wrappers (`lib/os/`)<br>• Actors, typed protocols, supervision trees (`lib/actor/`), fibers (`lib/fiber/`)<br>• Crypto, compression, archives, codecs, HTTP, DNS, WAL/KV (`lib/{crypto,encoding,web,net,storage,auth,trace}/`) | Zero compiler-builtin bloat: containers, runtime primitives, and OS abstractions become ordinary readable, unit-tested, COI-verified UltraLang code compiled identically to all 10 targets. |

### 3. Net Compiler Shrinkage Goal

Phase 2 is explicitly evaluated on **net compiler simplification**, not feature count:

- **Fewer ad-hoc builtins:** retire compiler-hardcoded `bytes_*`, `vec_*`, `map_*`, `file_*`, `dir_*`, `tcp_*`, `net_poll_*`, `re_*`, and `proc_exec` builtins into ordinary `lib/std/`, `lib/rt/`, and `lib/os/` modules.
- **Zero duplicated ISA runtime stubs:** delete all `28` hand-assembled machine-code runtime core functions (`18,716` LOC / `231,235` tokens across 6 backends) once `lib/rt/` compiles through the standard backend pipeline.
- **Zero general macro system:** keep `lib/compiler/ir.ultra` fast, self-contained, and auditable — leaving the post-Phase-2 core grammar and self-hosted compiler **smaller, simpler, and more orthogonal** than today (`~16,800` fewer net LOC in `lib/compiler/`).

---

## 1. Full Empirical Corpus Inventory & Hotspot Measurements

### 1.1 Methodology

Every `.ultra` file under `lib/`, `examples/`, `sites/`, and `crates/**/tests/` was scanned on a clean clone of `origin/main` (`62043c231718`) using `/tmp/ultra_corpus_scan/scan_corpus.py` and `/tmp/ultra_corpus_scan/enrich_and_measure.py`, producing raw JSON metrics at `/tmp/ultra_corpus_scan/metrics.json`. Token counts are exact `tiktoken` **`o200k_base`** counts (zero heuristics).

Note on `crates/**/tests/`: there are **`0`** standalone `.ultra` files under `crates/**/tests/`, and **`28`** Rust integration test files (`crates/**/tests/*.rs`) containing **`176`** inline `.ultra` raw-string test snippets. All `239` standalone `.ultra` files live in `lib/` (`80`), `examples/` (`156`), and `sites/` (`3`).

### 1.2 Corpus Size by Subsystem

| Subsystem / Bucket | Files | Total LOC | Code LOC | Bytes | `o200k_base` Tokens | % of Corpus |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `examples/apps` (36 apps) | 143 | 71,630 | 64,295 | 1,937,535 | 702,278 | 35.19% |
| `lib/compiler/` (9 modules) | 9 | 45,083 | 41,250 | 1,528,791 | 596,440 | 29.89% |
| `lib/std/` (19 modules) | 19 | 16,098 | 13,562 | 444,479 | 159,787 | 8.01% |
| `lib/binfmt/` (9 modules) | 9 | 9,020 | 7,172 | 280,026 | 104,624 | 5.24% |
| `lib/crypto/` (7 modules) | 7 | 2,985 | 2,616 | 158,879 | 76,918 | 3.85% |
| `lib/encoding/` (4 modules) | 4 | 4,500 | 3,864 | 161,581 | 68,785 | 3.45% |
| `lib/actor/` (8 modules) | 8 | 5,016 | 4,033 | 160,102 | 52,194 | 2.62% |
| `examples/*/tests` (11 oracle suites) | 11 | 4,035 | 3,343 | 122,972 | 43,204 | 2.16% |
| `sites/ultra.leostera.dev/` | 3 | 2,880 | 2,528 | 117,129 | 40,200 | 2.01% |
| `examples/ultrac/` | 2 | 2,787 | 2,429 | 85,956 | 30,369 | 1.52% |
| `lib/net/` (4 modules) | 4 | 2,912 | 2,341 | 88,348 | 29,908 | 1.50% |
| `lib/trace/` (4 modules) | 4 | 2,460 | 2,005 | 73,013 | 24,959 | 1.25% |
| `lib/web/` (7 modules) | 7 | 2,149 | 1,752 | 58,057 | 19,755 | 0.99% |
| `lib/fiber/` (3 modules) | 3 | 2,003 | 1,622 | 53,921 | 18,519 | 0.93% |
| `lib/storage/` (3 modules) | 3 | 1,686 | 1,355 | 50,212 | 17,306 | 0.87% |
| `lib/auth/` (3 modules) | 3 | 864 | 719 | 30,561 | 10,466 | 0.52% |
| **Total** | **239** | **176,108** | **156,486** | **5,351,562** | **1,995,712** | **100.00%** |

**Top-Level Construct Distribution:** `io`: `3,933` | `test`: `396` (`10,119` LOC / `139,565` tok; `3,963` `assert_eq`, `528` `assert`, `18` `assert_ne`) | `tx`: `351` | `inv`: `222` | `use`: `178` (`90` relative, **`0` `as` aliases**, **`0` `export` whitelists**) | `struct`: `107` (`11` single-line, `96` multi-line) | `ext`: `90` (`18` `extern` blocks, almost entirely SDL2 games) | `const` (arrays only): `80` (`749` LOC / `33,705` tok) | `fn`: `61` | `state`: `38` | `lut`: `11` | `fiber`: `4` | `protocol`: `2`.

### 1.3 Ranked Boilerplate & Footgun Hotspots (Corpus-Wide)

Note: some lines exhibit two overlapping patterns (e.g., an `if`/`elif` arm containing a `"..." N` length count), so percentages represent each hotspot's individual corpus footprint rather than a disjoint partition.

| Rank | Empirical Pattern / Hotspot | Hits / Units | Lines | `o200k_base` Tokens | % of Repo | Primary Solution |
| ---: | --- | ---: | ---: | ---: | ---: | --- |
| **1** | **Hand-assembled ISA runtime cores** (`lib/compiler/*`) | 28 fns | 18,716 | **231,235** | **11.59%** | Gap #7: Userland `@syscall`/FFI + single `lib/rt/` |
| **2** | **`if`/`elif` chains ≥ 3 arms** (vs `58` `match` / `4` `pmatch`) | 904 chains | 17,595 | **173,849** | **8.71%** | Gap #5: `enum` + scalar `const` + string/union `match` |
| **3** | **Manually-unrolled SHA kernels** (6 fns; 3 unique + 3 dup) | 6 fns | 3,230 | **112,383** | **5.63%** | Gap #8: `comptime for` + `rotr`/`bswap` + streaming API |
| **4** | **Manual string-literal length counts** (`"lit" <exact_len>`) | 4,774 hits | 4,389 | **83,729** | **4.20%** | Gap #2: First-class `Str`/`Bytes` slices |
| **5** | **Deeply nested parens (depth ≥ 3)** (5,942 lines depth ≥ 2) | 1,790 lines | 1,790 | **81,665** | **4.09%** | Gap #6: LL(1)/Pratt `f(a, b)` call syntax |
| **6** | **Consecutive `bytes_push*` runs (≥ 3)** (`fmt` calls = **`0`**!) | 557 runs | 3,087 | **68,861** | **3.45%** | Gap #2: Non-allocating `fmt_into(buf, "...")` |
| **7** | **Manual bit-packing / endian shift+mask** (`>> 8..56`, `& 0xFF`) | 3,126 ops | 2,347 | **64,273** | **3.22%** | Gap #2/#7/#8: `read_u32_le`/`write_u64_be`/`bswap`/`rotr` |
| **8** | **Raw `ptr_read_*` / `ptr_write_*` + `buf_*`** (`2,028` `ptr_read_u8`) | 3,882 ops | 3,582 | **56,661** | **2.84%** | Gap #2: Bounds-checked `Bytes`/`Str` + `unsafe` quarantine |
| **9** | **Hardcoded `const` lookup arrays** (CRC/SHA/UTF-8/Base64/Huff) | 80 decls | 749 | **33,705** | **1.69%** | Gap #8: `comptime const` pure `fn` table generation |
| **10** | **Inline `(bytes_ptr b) (bytes_len b)` / `arg_*` / `map_*` pairs** | 1,419 pairs | 1,345 | **31,418** | **1.57%** | Gap #2: First-class `Bytes`/`Str` slices |
| **11** | **Handle re-cast annotations** (`v:vec = st.x`, `b:bytes = st.y`) | 2,049 hits | 1,950 | **20,253** | **1.01%** | Gap #5: Typed struct fields & `Vec<T>` / `Map<K, V>` |
| **12** | **Manual error-check ladders** (`if rc < 0; return rc; end`) | 1,066 ladders | 3,097 | **19,598** | **0.98%** | Gap #4: Zero-alloc 2-register `Result<T, E>` + `?` |
| **13** | **`(ptr, len)` parameter pairs in signatures** (`598` fns) | 677 pairs | 598 | **11,263** | **0.56%** | Gap #2: First-class `Str`/`Bytes` slice parameters |
| **14** | **0-arg `io` constant-getter workaround** (`12,660` callsites!) | 278 fns | 556 | **3,019** | **0.15%** | Gap #5: Scalar `const` & `enum` (unblocks `match`!) |
| **15** | **Manual `close`/`path_remove` cleanup** (`10/11` multi-ret FD fns) | 109 sites | 109 | **764** | **0.04%** | Gap #3: Linear `handle Fd`/`TempArtifact` + `defer` |

*(High-severity safety footguns like Rank #15 have tiny raw token counts (`764` tok) yet disproportionate correctness impact: `10` of `11` functions acquiring OS FDs have `49` early-return/exit paths and `14` functions duplicate identical `close`/`path_remove` calls on error arms.)*

### 1.4 Where Boilerplate Lives: `lib/compiler/` vs `lib/binfmt/` vs `lib/other/` vs `examples/`

| Hotspot (`o200k_base` tokens) | `lib/compiler` | `lib/binfmt` | `lib/other` | `examples/ultrac` | `examples/other` | `sites` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Total Area Tokens** | **596,440** | **104,624** | **478,597** | **30,369** | **745,482** | **40,200** |
| Hand-assembled ISA RT stubs | **231,235** | 0 | 0 | 0 | 0 | 0 |
| `if`/`elif` chains ≥ 3 arms | **48,730** | 587 | 19,125 | 4,483 | **95,228** | 5,696 |
| Unrolled SHA kernels | 0 | 0 | **56,193** | 0 | **56,190** | 0 |
| `"literal" <len>` pairs | **20,219** | 1,160 | **29,135** | 1,537 | **31,220** | 458 |
| Deep nested parens (≥ 3) | 3,444 | 1,194 | **40,095** | 424 | **36,226** | 282 |
| `bytes_push*` runs (≥ 3) | **42,789** | 2,597 | 13,437 | 616 | 9,422 | 0 |
| Manual bit-pack / endian | 5,194 | 5,313 | **28,012** | 136 | **25,386** | 232 |
| Raw `ptr_*` ops | 5,521 | 1,100 | 14,316 | 1,763 | **29,258** | 191 |
| Inline `(bytes_ptr b) (bytes_len b)` | 2,416 | 746 | **13,180** | 2,311 | **12,378** | 387 |
| Handle re-casts (`v:vec = st.x`) | **7,178** | 433 | 4,297 | 624 | **7,721** | 0 |
| Manual error-check ladders | 1,546 | 769 | **7,536** | 365 | **9,134** | 248 |

**Key Structural Takeaways from the Area Matrix:**
- **`lib/compiler/` is dominated by three compiler-specific pains:** (1) `231,235` tok of 6× hand-assembled ISA runtime stubs (`x86_64.ultra` `57.1%`, `riscv64.ultra` `67.8%`, `arm64.ultra` `44.6%`, `wasm.ultra` `39.7%`, `macos_x86_64.ultra` `48.2%`, `win_arm64.ultra` `34.8%`); (2) `911` unnamed magic integer `op == N` opcode comparisons + `307` `__u_emit c N` calls across `ir`/`arm64`/`x86_64`/`riscv64`/`wasm`/`c99`; (3) `42,789` tok (`62%` of all `bytes_push` runs repo-wide) formatting C99 codegen and canonical IR.
- **`lib/binfmt/` is surprisingly compact (`104,624` tok across 9 files):** its main scar tissue is `208` zero-arg `io` constant-getter functions (`86` in `riscv64.ultra`, `53` in `x86_64.ultra`, `32` in `pe.ultra`, `22` in `wasm.ultra`) and `323` manual bit-shift/mask expressions.
- **`lib/other/` and `examples/other/` share the same userland pains:** raw `(ptr, len)` & `"..." N` strings (`60,355` tok combined), `if`/`elif` dispatch (`114,353` tok), unrolled SHA kernels (`112,383` tok), deep space-call parens (`76,321` tok), raw `ptr_*` (`43,574` tok), untyped `i64` struct/handle soup (`1,199` re-casts), and manual error/cleanup ladders (`16,670` tok + `94` cleanup sites).

---

## 2. Design & Tradeoff Analysis — Built-In Features vs Macros/Templates

### Gap 1: Per-Module AST/IR Compilation Units (Replacing Text Concatenation & `_private` Mangling)

**Empirical Evidence:**
- `178` `use` directives (`90` relative), **`0`** `use ... as alias` usages, and **`0`** `export` whitelists across all `239` files.
- Instead of using module-qualified access, authors manually prefix almost every public symbol across `3,059` public `io` definitions (`ug_` 111×, `wasm_` 101×, `rv64_` 98×, `arm64_` 94×, `ultra_` 72×, `ud_` 63×, `x64_` 63×, `uf_` 55×, `ut_` 51×, `kv_` 47×, `uc_` 44×, `dst_` 42×, `http_` 39×, `f64_` 39×, `tr_` 32×, `fsched_` 29×, `elf_` 26×, `wal_` 25×, `asys_` 25×) and double-underscore compiler internals (`__na_`, `__nx_`, `__nw_`, `__u_`).
- `examples/ultrac/main.ultra` maintains a ~300-LOC lexical text rewriter (`uc_parse_use_line`, `uc_parse_export_line`, token-aware `_name -> __m<mod_id>_<name>` mangler) feeding a single concatenated `ld.merged` source buffer. This architecture has repeatedly produced subtle bugs (e.g., `v0.66` Pass 2 relative-`use` stripping bug in `UPUL` capsules; `v0.77` imported `state ActorLifecycle` colliding with application `state HttpServer`).

**Design:**
- Parse each `.ultra` file into an independent `ModuleAst { id: ModuleId, path, imports, exports, decls }` and lower to `ModuleIr` with nominal `(ModuleId, SymbolId)` references.
- **Visibility rule:** keep UltraLang's zero-token default (`_name` is module-private; everything else is public unless `export` whitelist is present), enforced cleanly at `SymbolTable` resolution — zero text rewriting, zero `__m<id>_` string synthesis.
- **Namespace rule:** `use web/http` binds module namespace `http` (or `use web/http as h`); allow `http.parse_req(...)` directly so library APIs drop mandatory 4–7 character prefixes while remaining 100% unambiguous to AI agents.
- **COI / `state` isolation:** imported `state` blocks remain scoped to their `ModuleId` unless explicitly merged in the same directory package, eliminating `from_import` hacks.
- **Incremental & caching payoff:** each `ModuleIr` gets its own BLAKE3 content hash, enabling per-module incremental re-typecheck and lowering in `ultrac` (crucial once `lib/rt/` compiles as normal UltraLang).

---

### Gap 2: First-Class Bounds-Checked `Bytes`/`Str` Slices + `fmt_into` + Quarantined `unsafe`

**Empirical Evidence:**
- **`4,774`** exact manual string-literal length counts (`"..." <exact_len>`, `83,729` line-tokens = `4.20%` of corpus) — e.g., `io_write 2 "ultrahttp_actors: net_set_nonblock inherited failed\n" 52` and `__u_err c "fiber_new expects: fiber_new <name> <args...>" 45`. LLMs operating on BPE subwords routinely miscount string byte lengths by ±1, causing silent truncation or out-of-bounds reads.
- **`1,419`** inline `(bytes_ptr b) (bytes_len b)` / `(arg_ptr i) (arg_len i)` / `(map_key_ptr m i) (map_key_len m i)` pairs (`31,418` tok) and **`677`** `(ptr, len)` parameter pairs across `598` functions (`11,263` tok).
- **`3,436`** raw `ptr_read_*`/`ptr_write_*` calls (`2,028` `ptr_read_u8`, `602` `ptr_read_i64`, `388` `ptr_write_i64`, `279` `ptr_write_u8`) + **`446`** `buf_*` calls (`56,661` tok total) scattered unrestricted across safe application and library code (`2,047` in `examples/other/`, `947` in `lib/other/`).
- **`557`** consecutive `bytes_push*` runs of ≥ 3 statements (`3,087` lines, `68,861` tok = `3.45%` of repo) vs **`0`** calls to `fmt "..."` / `print "..."` / `println "..."` across all `239` files — because `fmt "..."` allocates a fresh heap `bytes` on every call instead of formatting into an existing reusable buffer.

**Design:**
- **2-register value slices:** `Str` (immutable UTF-8/byte view `{ ptr, len }`) and `BytesSlice` / `Slice<u8>` (borrowed `{ ptr, len }`), distinct from owned growable `Bytes` (heap buffer with `ptr, len, cap`). String literals `"foo"` have type `Str` (passing both pointer and length automatically; zero manual byte counting!).
- **Safe slicing & endian helpers:** `s[lo..hi]` (bounds-checked, BCE-eliminable in loops), `s.starts_with(p)`, `s.strip_prefix(p) -> Option<Str>`, `s.read_u32_le(off) -> Result<u32, BoundsErr>`, `buf.push_u32_le(v)`, `buf.push_u64_be(v)`.
- **Zero-alloc `fmt_into(buf, "READY port={port} workers={n}\n")`:** lowers identically to `fmt` in `lib/compiler/ir.ultra` (which already parses `{expr}` interpolation templates!) directly into an existing `Bytes` buffer with zero extra allocation, retiring the majority of the `557` `bytes_push*` runs (`68,861` tok).
- **Quarantined `unsafe ... end`:** `ptr_read_*`, `ptr_write_*`, `rawptr<T>`, pointer arithmetic (`p.add(n)`), and `@syscall` / `extern` calls are **compile errors outside an explicit `unsafe ... end` block**. Safe userland (`examples/*`, `lib/{std,web,crypto,encoding,actor,fiber,net,auth,storage}`) drops to **zero `unsafe` blocks** (except `lib/rt/`, `lib/fiber/` frame ABI, and `lib/compiler/`).

---

### Gap 3: Nominal Opaque + Linear Handles (`handle Fd`, `handle TempArtifact`) + `defer`

**Empirical Evidence:**
- **`6,267` of `10,332` function parameters (`60.7%`)** are untyped `i64`, routinely mixing OS file descriptors (`lfd`, `pfd`, `cfd`), actor IDs (`aid`), fiber IDs (`fid`), capacities, offsets, and error codes (`-1`/`-2`).
- **`10` of `11` functions** that acquire OS descriptors (`tcp_listen`, `tcp_accept`, `tcp_connect`, `net_poll_new`) contain **multiple return/exit paths (`49` early returns/exits across those 10 functions)**, and **`14` functions** duplicate identical `tcp_close` / `net_poll_close` / `path_remove` calls across error branches (e.g., `examples/ultrahttp_actors/main.ultra:1090-1105`, `examples/ultrahttp/main.ultra`, `examples/ultraproxy/main.ultra`, `examples/ultrakv_otp/main.ultra`).
- **`14` functions** write temporary files (`file_write`) and manually `path_remove` them before returning (including `ultrac` temp artifacts and `examples/*/tests/oracle.ultra`), risking leaked temp files on early error returns.

**Design:**
- **Zero-cost nominal handles (`handle Name(Rep)`):** e.g., `handle Fd(i32)`, `handle PollFd(i32)`, `handle ActorId(u32)`, `handle FiberId(u32)`. Erases to the underlying scalar register at codegen (exact same proven zero-cost strategy as RFD0007's `Ref<P>`), while making `tcp_close(actor_id)` or `net_poll_add(lfd, pfd, 1)` (swapped args!) a compile-time type error.
- **Linear (`must_use` / single-consume) handles:** `linear handle Fd(i32)` and `linear handle TempArtifact(i64)` (aligning cleanly with the global slot registry `114..116`/`97..99` for `TempArtifact`). A linear handle **must** be consumed exactly once on every control-flow path (by passing to a consuming function like `fd.close()`, transferring ownership via `return`/`struct`, or registering a `defer`). Dropping a linear handle on an early `return` or `?` is a compile error.
- **Lexical `defer <stmt>`:** executes in LIFO order on every exit from the enclosing block (`return`, `?`, `break`, `continue`, fallthrough). Lowers purely at IR/CFG construction time — **0 new backend opcodes**, **0 runtime allocation**, **0 `STATIC_RT_C` additions**, and works identically across all 10 zero-`cc` targets including WASM/WASI.

---

### Gap 4: Zero-Alloc 2-Register `Result<T, E>` + `?` Propagation

**Empirical Evidence:**
- **`1,066` manual error-check ladders** (`3,097` lines, `19,598` tokens = `0.98%` of corpus): `177` single-line (`if rc < 0; return rc; end`), `616` 3-line blocks, and `273` 4-line log-and-return blocks.
- **`906`** explicit negative/error sentinel returns (`return -1`, `return -2`, `HTTP_ERR_*`), creating pervasive sentinel ambiguity (e.g., `io_read` returns `>0` bytes, `0` EOF, `-2` `EAGAIN`, `-1` error; `path_stat` returns `>=0` size, `-2` dir, `-3` symlink, `-1` error; `file_read` returns `0` on failure instead of `-1`).

**Design:**
- **Zero-allocation 2-register ABI:** `Result<T, E>` (and `Option<T>`) returns in two scalar registers `(tag_or_err, payload)` — `(x0, x1)` on ARM64, `(rax, rdx)` on x86-64, `(a0, a1)` on RISC-V 64, multi-value `(i64, i64)` on WASM 1.0/WASI. Zero heap allocation, zero exception tables, zero unwinding metadata.
- **Postfix `?` and `catch`:**
  - `x = fallible()?` unwraps `Ok(v)` into `x` or runs active `defer`s and returns `Err(e)` to the caller.
  - `x = fallible() catch |e| ...` handles errors inline without forcing a wrapper function (vital for `main` / CLI error formatting and `EAGAIN` non-blocking loops).
- **Zero-cost lowering:** compiles directly to a single compare-and-branch (`cbnz` / `test + jnz` / `bnez`) after the call — identical machine code to hand-written `if rc < 0`, while making ignored errors a compile error and eliminating sentinel-value confusion (`0` vs `-1` vs `-2`).

---

### Gap 5: Typed `Vec<T>` / `Map<K, V>`, Typed Struct Fields, Algebraic `enum`s, and Scalar `const`

**Empirical Evidence (One of the Largest Structural Findings of the Scan):**
- **100.0% of struct fields (`1,846 / 1,846` across `107` structs) are `i64` (`0` non-`i64` fields in the entire corpus!).**
- **`636` of those `1,846` fields across `95 / 107` structs (`88.8%`)** hold untyped handles (`vec`, `bytes`, `map`, `fd`, nested structs), forcing **`2,049` manual handle re-cast lines** (`v:vec = st.code` `1,152×`, `b:bytes = st.err_buf` `388×`, `s:HttpMsg = ...` `48×`, `sys:ActorSystem = ...` `32×`, etc. — `20,253` tok).
- Because `vec` only stores `i64` and structs cannot nest or be stored in `vec`, major data structures explode into **parallel-SoA `vec` arrays (`93` parallel-SoA field groups across the corpus)**:
  - `__UComp` (`lib/compiler/ir.ultra`): **`96` fields** (`50` handle-like `i64`)
  - `UltraEnv` (`lib/compiler/ir.ultra`): **`86` fields** (`72` handle-like `i64` — 7 parallel `vec`s for `fn_*`, duplicated again as `prev_fn_*`!)
  - `UltraChecker` (`lib/std/checker.ultra`): **`85` fields** (`32` handle-like `i64`)
  - `ActorSystem` (`lib/actor/actor.ultra`): **`10` parallel `vec`s** (`fids`, `mailboxes`, `reply_mbs`, `states`, `kinds`, `live_slots`, `mb_caps`, `generations`, `exit_codes`, `fid_to_aid`) — every `asys_spawn` must execute 9 synchronized `vec_push` calls!
- **Lack of scalar `const` and `enum` compounds directly into dispatch bloat:**
  - **`278` zero-arg `io` constant-getter functions** (`io X64_RAX ()\n return 0`) called **`12,660` times** across the repo (forcing `v0.69` to build a special 2-round IR constant-getter inliner just to erase fake function calls!).
  - **`911` unnamed magic integer `op == N` checks** and **`307` `__u_emit c N` calls** across `lib/compiler/`.
  - **`904` `if`/`elif` chains ≥ 3 arms** (`17,595` lines, **`173,849` tokens = `8.71%` of the entire repo!**) vs only `58` `match` blocks and `4` `pmatch` blocks — because `match` cannot match `enum` variants, scalar `const` names, tagged-union payloads, or `Str` literals (e.g., `examples/ultragrep/main.ultra:595` 60-arm chain, `examples/ultradiff/main.ultra:829` 45-arm chain, `lib/compiler/ir.ultra:8584` 36-arm chain).

**Design:**
- **Scalar `const NAME: T = <const_expr>`:** compile-time integer/bool/string constants usable directly in `match` arms, array sizes, and bitmasks. Retires all `278` constant-getter `io`s immediately.
- **Typed struct fields + struct literals:** allow `bytes`, `Str`, `Vec<T>`, `Map<K, V>`, `handle`, `enum`, nested `struct`, and fixed-width scalars (`u8`/`u16`/`u32`/`u64`/`i32`/`i64`/`bool`) in `struct` definitions, plus `Struct { field, ... }` literal syntax. Retires all `2,049` handle re-casts and `93` parallel-SoA field groups.
- **Minimal parametricity so `Vec<T>`, `Map<K, V>`, `Slice<T>`, `Result<T, E>`, `Option<T>`, `Str`, and `Bytes` live in `lib/std/`:** keep the compiler minimal (monomorphized generic `struct`/`enum`/`io`, zero trait/typeclass hierarchy or HKTs!) so containers and error/slice types are implemented cleanly in pure-UltraLang `lib/std/` rather than hardcoded as compiler builtins. `Vec<T>` stores contiguous inline `sizeof(T)` elements for value structs or `8`-byte handles, eliminating parallel-`vec` desync bugs and manual stride indexing while shrinking compiler builtin surface.
- **Algebraic `enum` (tagged unions) + exhaustive `match` + `Str` `match`:**
  - Fieldless `enum Op { Add, Sub, ... }` erases to a dense integer discriminant (`u8`/`u32`/`i64`) with automatic jump-table lowering and compile-time exhaustiveness checking (reusing RFD0007's proven `pmatch` exhaustiveness checker!).
  - Payload `enum IrInst { Add(dst: u32, a: u32, b: u32), Call(dst: u32, fid: u32) }` uses compact `{ tag, payload... }` layout and exhaustive destructuring `match`.
  - `match s` on `Str` lowers to length-bucketed + prefix-switched `mem_eq` dispatch, shrinking `ultragrep`/`ultradiff`/`ultrafind`/`ultrac` CLI parsers by ~50%.

---

### Gap 6: Unambiguous LL(1)/Pratt Call & Keyword Grammar

**Empirical Evidence:**
- Space-delimited calls (`f a b`) collide with infix expressions, unary minus, and nested calls:
  - **`5,942` lines** have parenthesis depth ≥ 2; **`1,790` lines** have depth ≥ 3 (**`81,665` tokens = `4.09%` of repo**); **`368` lines** have depth ≥ 4 (max depth **`7`** at `lib/trace/runtime_dump.ultra:219`).
  - **`1,515`** parenthesized negative-literal workarounds (`(-1)`, `(0 - 1)`) needed because `arm64_stp_pre code 19 20 31 -16` parses as `(arm64_stp_pre ...) - 16`!
  - **`16` explicit `(map_has c.loc_map np nl) == 0` keyword-shadowing guards** in `lib/compiler/ir.ultra` lines 1774–2084 (`neg`, `not`, `abs`, `sel`, `io_call`, `actor_ref`, `actor_id`, `psend`, `pcall`, `fmt`, `fiber_new`, `fiber_step`, `fiber_result`, `array`, `alloc`, `new`, plus prefix binary ops) — meaning the parser cannot even lex/parse expressions without consulting the mutable local-variable symbol table mid-parse!
  - **`4,983` lines** pack **`9,754` extra statements** onto single lines via `;` to avoid 3-line `if c\n return -1\nend` boilerplate.

**Design:**
- **Standard LL(1) + Pratt expression grammar:**
  - Calls use explicit parentheses and commas: `f(a, b, -1)` and method-style UFCS/receiver syntax `buf.push(s)` — **zero ambiguity** with binary `-`, **zero** nested-call parens around every argument (`foo (bar a) (baz b)` → `foo(bar(a), baz(b))`), and **zero** `(-1)` workarounds.
  - Strict reserved keyword set (small, ~28 keywords: `fn`, `io`, `fiber`, `state`, `tx`, `inv`, `struct`, `enum`, `handle`, `linear`, `protocol`, `const`, `lut`, `use`, `as`, `export`, `extern`, `if`, `elif`, `else`, `then`, `match`, `pmatch`, `while`, `for`, `in`, `return`, `break`, `continue`, `defer`, `unsafe`, `comptime`, `end`, `test`), eliminating all `16` `loc_map` shadow-guards in `lib/compiler/ir.ultra`.
  - Keep `fn` / `tx` / `state` / `inv` clean and readable; provide an automated mechanical `ultra fmt --migrate-v2` syntax upgrader so the `239`-file corpus migrates deterministically in a single diff with zero behavioral drift (preserving canonical BLAKE3 IR hashes!).

---

### Gap 7: Userland Typed FFI, C-Struct Layout, and `@syscall` Wrappers

**Empirical Evidence — The Single Largest Win in the Entire Corpus:**
- **`lib/compiler/` spends `18,716` LOC and `231,235` `o200k_base` tokens (`38.77%` of `lib/compiler/`, `11.59%` of the entire 239-file repository!)** inside **`28`** hand-assembled machine-code runtime core functions:

| Compiler Backend File | RT Stub Fns | RT Stub LOC / File LOC | RT Stub Tokens / File Tokens | % of File |
| --- | ---: | ---: | ---: | ---: |
| `lib/compiler/x86_64.ultra` | 7 | 4,707 / 8,649 | 73,664 / 129,055 | **57.1%** |
| `lib/compiler/arm64.ultra` | 9 | 4,746 / 9,670 | 54,091 / 121,185 | **44.6%** |
| `lib/compiler/riscv64.ultra` | 5 | 3,500 / 5,131 | 51,589 / 76,131 | **67.8%** |
| `lib/compiler/wasm.ultra` | 5 | 4,366 / 8,521 | 32,789 / 82,595 | **39.7%** |
| `lib/compiler/macos_x86_64.ultra` | 1 | 815 / 1,774 | 12,362 / 25,632 | **48.2%** |
| `lib/compiler/win_arm64.ultra` | 1 | 582 / 1,563 | 6,740 / 19,352 | **34.8%** |
| **Total Hand-Assembled RT Cores** | **28** | **18,716 / 35,308** | **231,235 / 453,945** | **50.9%** |

- Adding any new OS primitive (e.g., threads in RFD0018/RFD0019, `TempArtifact`, `execv`, `kqueue`/`epoll`, UltraTrace alloc recording) currently requires hand-assembling the same algorithm **4 to 6 separate times** in raw `arm64_*` / `x64_*` / `rv64_*` / `wasm_*` instruction calls — where one wrong register number or stack offset causes a silent segfault.

**Design:**
- **Minimal compiler-builtin ABI surface (zero `STATIC_RT_C` growth, respecting global slot registry `110..119`):**
  1. **`@syscall(nr, a0..a5) -> i64`** (only inside `unsafe`): lowers to a single 5-line ISA intrinsic per backend (`svc #0x80` macOS ARM64, `svc #0` Linux ARM64, `syscall` Linux/macOS x86-64, `ecall` Linux RISC-V 64) + WASI `import "wasi_snapshot_preview1"` and Win64/WinARM64 `extern "kernel32.dll"` IAT bindings.
  2. **`@repr(C)` / `@repr(packed)` struct layout** with exact `u8`/`i16`/`u16`/`i32`/`u32`/`i64`/`u64`/`[N]T` fields and `sizeof(T)` / `alignof(T)` / `offsetof(T, field)` (so `sockaddr_in`, `kevent`, `epoll_event`, `stat`, `timespec`, `dirent`, and PE/Mach-O/ELF headers are declared directly in UltraLang with zero magic byte offsets!).
  3. **Userland `lib/rt/` package (~1,800–2,200 LOC, ~22k tokens):** implements `rt_alloc`, `Bytes`, `Vec`, `UltraMap`, `file_read`, `dir_list_typed`, `tcp_*`, `net_poll_*`, `fmt_i64`, `parse_i64`, `mem_*`, and OS-specific syscall wrappers **ONCE** in ordinary UltraLang (compiled by `ultrac` like any other module, automatically receiving full IR optimization, regalloc, and peepholes across all 10 targets!).
- **Net corpus impact:** deletes **~18,716 LOC (`231,235` tokens)** of hand-assembled runtime cores, replaces them with ~2,000 LOC (`~22,000` tokens) of readable, testable UltraLang — a **net savings of `~209,000` tokens (`10.5%` of the entire repository!)** while making every future backend (e.g., FreeBSD, LoongArch, ARMv7) **~2.5× smaller**.

---

### Gap 8: Brutally Honest Analysis of Compile-Time Macros & Metaprogramming

> **Core Question:** Does UltraLang need Rust-style `macro_rules!`, procedural macros, Lisp `defmacro`, or C++ templates — or do they hurt AI readability, self-hosted compiler simplicity, and COI verification more than they help?

#### The Brutally Honest Verdict

| Mechanism | Recommendation | Why (Empirical Evidence) |
| --- | --- | --- |
| **Token-tree / AST / Procedural Macros** (`macro_rules!`, `defmacro`, Rust proc-macros) | **HARD REJECT** | **Zero top-15 hotspots require arbitrary syntax rewriting.** Every major pattern (`Result/?`, `defer`, `enum`/`match`, `Str`/`Bytes`, `Vec<T>`, `fmt_into`, `@syscall`) is strictly cleaner, faster to compile, and safer as a first-class feature. General macros cause **LLM expansion blindness** (agents cannot verify types, control flow, or COI state mutations without running a macro expander), break alpha-equivalent **BLAKE3 structural hashing** and **`UPUL` source capsules**, complicate **`lib/std/checker.ultra`**, and would add thousands of LOC to `lib/compiler/ir.ultra` (`8,953` LOC today). |
| **C++ / D-style Turing-Complete Templates** | **HARD REJECT** | Exponential compile-time blowup (threatening `ultrac`'s `245 ms` self-compile), unreadable error cascades for AI agents, and unnecessary when built-in parametric containers (`Vec<T>`, `Map<K, V>`, `Slice<T>`, `Option<T>`, `Result<T, E>`) + simple type-parameterized `struct`/`io` cover >98% of real container use cases. |
| **Bounded `comptime for` (Static Loop Unrolling)** | **ACCEPT (High ROI)** | Directly targets **`112,383` tokens (`5.63%` of the entire repo!)** in 6 manually-unrolled SHA-1/SHA-256/SHA-512 compression kernels (`_sha512_compress_blocks` alone is `29,148` tok / `703` LOC; `_sha256_compress_blocks` is `17,761` tok; `_sha1_compress_blocks` is `9,284` tok; duplicated identically in `examples/ultrashasum/main.ultra` for another `56,190` tok). With `comptime for r in 0..80` (hard compile-time iteration cap, e.g., `<= 256`, hygienic lexical scoping, no token pasting!) + `rotr64`/`rotr32`/`bswap64`/`bswap32` intrinsics, the 3 unique SHA kernels collapse from **`56,193` tokens (`1,618` LOC) → `~1,500` tokens (`~120` LOC) = `37×` smaller** while keeping identical register-allocated SSA speed (`461.5 MiB/s` SHA-512!). Implementation cost in `lib/compiler/ir.ultra`: **~80 LOC**. |
| **`comptime const` (Pure `fn` Table Evaluation)** | **ACCEPT (High ROI)** | Directly targets **`33,705` tokens (`1.69%` of the repo)** across `80` hardcoded `const` lookup arrays (CRC-32 tables, Base64 decode tables, UTF-8 DFA tables, Huffman/DEFLATE tables, SHA round constants). UltraLang **already has** a pure, total, terminating `fn` evaluator inside both `ultra-check` and `lib/compiler/ir.ultra`! Allowing `const CRC32_TAB: [256]u32 = comptime(gen_crc32_table())` reuses that exact total evaluator with a hard step budget (e.g., `100,000` ops), **zero** new syntax grammar, **100%** deterministic cross-arch output (`S2 == S3` bit-identical!), and **~60 LOC** in `ir.ultra`. |
| **Fixed Compiler `@derive(...)` (Optional, Later)** | **DEFER / NARROW** | Not justified yet: the corpus has only `107` structs and `~40` equality/format helpers. Only revisit if `serde`/wire codecs exceed `5%` of corpus tokens after Gaps #1–#7 land. |

#### Honest Check on `lib/binfmt/` ISA Encoders (`arm64`, `x86_64`, `riscv64`)

Before finalizing the macro verdict, we specifically audited `lib/binfmt/` (`9` files, `9,020` LOC, `104,624` tokens = `5.24%` of repo) to test whether a bit-packing macro DSL for ISA instruction encoders would pay for itself:
- `lib/binfmt/arm64.ultra` is only **`515` LOC (`6,762` tok)** across `87` encoders (**`78` tokens/fn**).
- `lib/binfmt/riscv64.ultra` is `1,426` LOC (`16,996` tok), of which `86` fns are zero-arg constant getters (solved by scalar `const`), leaving concise 3–5 line R/I/S/B/U/J-type format helpers (`rv64_enc_r`, `rv64_enc_i`, etc.).
- `lib/binfmt/x86_64.ultra` is `1,599` LOC (`19,261` tok), of which `53` fns are constant getters and the rest are irregular variable-length REX/ModRM/SIB encoders that benefit far more from `bytes.push_u32_le` + scalar `const` than from any bitfield macro.
- **Conclusion:** ISA encoders do **not** justify a macro system. Ordinary helper functions + scalar `const` + `push_u32_le` are already cleaner, faster to debug, and trivially readable by AI agents.

#### Decision Matrix: First-Class Language Feature vs `comptime` vs General Macro

| Corpus Problem | Token Footprint | First-Class Feature | Bounded `comptime` | General Macro | Winner |
| --- | ---: | --- | --- | --- | --- |
| 6× hand-assembled ISA RT cores | 231,235 (11.6%) | `@syscall` + `@repr(C)` + `lib/rt/` | `comptime(TARGET_OS)` | No (still duplicates ISA logic) | **First-class + `comptime` const** |
| `if`/`elif` chains & magic `op == N` | 173,849 (8.7%) | `enum` + `const` + exhaustive/str `match` | No | Hurts exhaustiveness & COI | **First-class** |
| Manually unrolled SHA kernels | 112,383 (5.6%) | `rotr`/`bswap` intrinsics | **`comptime for` unroll** | Overkill (breaks hygiene/hash) | **Bounded `comptime for` + intrinsics** |
| `"lit" N` & `(ptr, len)` pairs | 126,410 (6.3%) | `Str` / `Bytes` slices | No | Ugly call-site wrapper | **First-class** |
| Space-call parens & `(-1)` & shadow guards | 81,665 (4.1%) | LL(1)/Pratt `f(a, b)` grammar | No | Impossible cleanly | **First-class** |
| `bytes_push*` formatting runs | 68,861 (3.5%) | `fmt_into(buf, "...")` | No | Obscures buffer mutation | **First-class** |
| Hardcoded `const` LUT arrays | 33,705 (1.7%) | No | **`comptime const` pure `fn`** | Unnecessary | **Bounded `comptime const`** |
| Untyped `i64` structs & handle re-casts | 20,253 (1.0%) | Typed struct fields + `Vec<T>`/`Map<K,V>` | No | Uncheckable | **First-class** |
| Manual error-check ladders | 19,598 (1.0%) | 2-reg `Result<T, E>` + `?` | No | Hides control flow from COI/agents | **First-class** |
| Manual `close`/`path_remove` cleanup | 764 (0.04%, high bug risk) | `linear handle` + `defer` | No | Cannot enforce linearity | **First-class** |

---

## 3. Concrete Before/After Rewrites (5 Real Files from the Corpus)

Every `BEFORE` block below is extracted **verbatim** from the repository (`origin/main` `62043c231718`) and measured alongside its `AFTER` rewrite using exact `tiktoken:o200k_base` counts (recorded in `/tmp/ultra_corpus_scan/metrics.json`).

### Summary Table of Measured Reductions

| # | Real File Excerpt | LOC (Before → After) | Bytes (Before → After) | `o200k_base` Tokens (Before → After) | Footguns Eliminated |
| ---: | --- | --- | --- | --- | --- |
| **1** | `lib/compiler/arm64.ultra:479–570` (`__rt_alloc`) | `92 → 30` (**`-67.4%`**) | `2,715 → 871` (`-67.9%`) | `1,174 → 296` (**`-74.8%`**; **`-94%+`** across 6 ISAs!) | Raw register clobbering, duplicated 20-line trace asm, 6× cross-ISA RT drift, `(-16384)` magic masks |
| **2** | `examples/ultragrep/main.ultra:594–668` (CLI flags) | `75 → 35` (**`-53.3%`**) | `3,102 → 2,113` (`-31.9%`) | `1,092 → 523` (**`-52.1%`**) | Manual `"--color=" 8` / `"unknown --color option" 22` counts, raw `ptr_read_u8`, `(ap + 8) (al - 8)` OOB risk, `!= 0` noise |
| **3** | `examples/ultrahttp_actors/main.ultra:1073–1145` (worker init) | `73 → 35` (**`-52.1%`**) | `2,167 → 1,226` (`-43.4%`) | `727 → 410` (**`-43.6%`**) | Duplicated `tcp_close`/`net_poll_close` ladders, FD/actor `i64` soup, 4× manual string lengths, 9-line `bytes_push` formatter, 1-elem `vec` box |
| **4** | `examples/ultrac/main.ultra:800–870` (module mangler) | `71 → 14` (**`-80.3%`**) | `2,209 → 635` (`-71.3%`) | `719 → 179` (**`-75.1%`**; deletes entire ~300L rewriter!) | Lexical text-mangling fragility, raw pointer slicing `(lp + pos) il`, manual `"..." 30` lengths, `(bytes_ptr lbuf) (bytes_len lbuf)` |
| **5** | `lib/actor/actor.ultra:115–212` (`ActorSystem`) | `98 → 56` (**`-42.9%`**) | `2,709 → 1,617` (`-40.3%`) | `913 → 530` (**`-41.9%`**) | 9 parallel-`vec` desync hazards, `s:FiberSched = sys.sched` re-casts, untyped `ActorId`/`FiberId` `i64` mixups, `-1` error sentinels, 0-arg `(ACTOR_STATE_RUNNING)` fn call |
| | **Combined (5 Excerpts)** | **`409 → 170` (`-58.4%`)** | **`12,902 → 6,462` (`-49.9%`)** | **`4,625 → 1,938` (`-58.1%`)** | **Zero runtime allocation added; all zero-cost lowered** |

---

### Rewrite 1: `lib/compiler/arm64.ultra:479–570` — Hand-Assembled `__rt_alloc` → Single Cross-Target `lib/rt/alloc.ultra`

**BEFORE (`lib/compiler/arm64.ultra:479–570` — `92` LOC, `1,174` tokens; repeated 6× across backends for `~7,000+` tokens total):**
```ultra
  # --- rid 1: __rt_alloc(x0=size) -> x0=zero-filled 16B-aligned pointer ---
  rto[1] = bytes_len code
  arm64_cmp_imm code 0 16
  arm64_movz code 9 16 0
  arm64_csel code 0 9 0 11
  arm64_add_imm code 0 0 15
  arm64_movn code 9 15 0
  arm64_and code 0 0 9
  arm64_ldr code 9 28 0
  arm64_ldr code 10 28 8
  arm64_add code 11 9 0
  arm64_cmp code 11 10
  j_slow = bytes_len code
  arm64_b_cond code 8 0
  arm64_str code 11 28 0
  if na.trace_mode != 0
    # Fast inline check: `cbz x16` = ~1 cycle when ULTRA_TRACE unset; records (ALLOC, sym=-1, a0=x0, ts=cntvct_el0)
    __na_trace_load_state na 16
    j_tra_skip = bytes_len code
    arm64_cbz code 16 0
    arm64_ldr code 14 16 16
    arm64_add_imm code 15 14 1
    arm64_str code 15 16 16
    arm64_ldr code 15 16 8
    arm64_and code 14 14 15
    arm64_lsl_imm code 14 14 5
    arm64_ldr code 15 16 24
    arm64_add code 14 15 14
    arm64_mrs_cntvct code 15
    arm64_mov_imm64 code 17 (-65533)
    arm64_str code 17 14 0
    arm64_str code 15 14 8
    arm64_str code 0 14 16
    arm64_str code 31 14 24
    arm64_patch_cbz code j_tra_skip 16 (bytes_len code)
  end
  arm64_mov_reg code 0 9
  arm64_ret code
  # slow path: SYS_mmap(0, max(size, 64MiB) aligned 16KB, 3, 0x1002, -1, 0)
  arm64_patch_b_cond code j_slow 8 (bytes_len code)
  arm64_stp_pre code 19 20 31 (-16)
  arm64_mov_reg code 19 0
  arm64_mov_imm64 code 20 0x4000000
  arm64_cmp code 19 20
  arm64_csel code 20 19 20 12
  arm64_mov_imm64 code 9 16383
  arm64_add code 20 20 9
  arm64_mov_imm64 code 9 (-16384)
  arm64_and code 20 20 9
  arm64_movz code 0 0 0
  arm64_mov_reg code 1 20
  arm64_movz code 2 3 0
  if na.target_os == 0
    arm64_movz code 3 0x1002 0
  else
    arm64_movz code 3 0x22 0
  end
  arm64_movn code 4 0 0
  arm64_movz code 5 0 0
  __na_emit_syscall na 197 222
  j_mfail = bytes_len code
  arm64_b_cond code 2 0
  arm64_add code 9 0 19
  arm64_add code 10 0 20
  arm64_str code 9 28 0
  arm64_str code 10 28 8
  if na.trace_mode != 0
    __na_trace_load_state na 16
    j_tras_skip = bytes_len code
    arm64_cbz code 16 0
    arm64_ldr code 14 16 16
    arm64_add_imm code 15 14 1
    arm64_str code 15 16 16
    arm64_ldr code 15 16 8
    arm64_and code 14 14 15
    arm64_lsl_imm code 14 14 5
    arm64_ldr code 15 16 24
    arm64_add code 14 15 14
    arm64_mrs_cntvct code 15
    arm64_mov_imm64 code 17 (-65533)
    arm64_str code 17 14 0
    arm64_str code 15 14 8
    arm64_str code 19 14 16
    arm64_str code 31 14 24
    arm64_patch_cbz code j_tras_skip 16 (bytes_len code)
  end
  arm64_ldp_post code 19 20 31 16
  arm64_ret code
  arm64_patch_b_cond code j_mfail 2 (bytes_len code)
  arm64_movz code 0 0 0
  arm64_ldp_post code 19 20 31 16
  arm64_ret code
```

**AFTER (`lib/rt/alloc.ultra` — `30` LOC, `296` tokens = `-74.8%` vs ARM64 alone, `-94%+` across all 6 backends):**
```ultra
# lib/rt/alloc.ultra — Compiled ONCE for all 10 targets (replaces 6x ISA assembly stubs)
const MIN_ALLOC: u64 = 16
const CHUNK_SIZE: u64 = 64 * 1024 * 1024
const PAGE_MASK: u64 = 16383
const PROT_RW: i64 = 3
const MAP_ANON_PRIV: i64 = comptime(if TARGET_OS == Os.MacOS then 0x1002 else 0x22 end)

struct HeapState
  cur: rawptr<u8>
  end: rawptr<u8>
end

io rt_alloc(heap: HeapState, req: u64) -> rawptr<u8>
  size = (max(req, MIN_ALLOC) + 15) & ~15
  unsafe
    next = heap.cur.add(size)
    if next <= heap.end
      p = heap.cur
      heap.cur = next
      trace_record_alloc(size)
      return p
    end
    map_sz = (max(size, CHUNK_SIZE) + PAGE_MASK) & ~PAGE_MASK
    base = sys.mmap(null, map_sz, PROT_RW, MAP_ANON_PRIV, -1, 0) catch return null
    heap.cur = base.add(size)
    heap.end = base.add(map_sz)
    trace_record_alloc(size)
    return base
  end
end
```

---

### Rewrite 2: `examples/ultragrep/main.ultra:594–668` — 60-Arm Long-Option `if`/`elif` → `Str` `match` + `strip_prefix`

**BEFORE (`examples/ultragrep/main.ultra:594–668` — `75` LOC, `1,092` tokens):**
```ultra
    if (ptr_read_u8 ap 1) == '-'
      if (str_eq ap al "--extended-regexp") != 0
        cfg.is_ere = 1; cfg.is_fixed = 0; cfg.mode_explicit = 1; i += 1
      elif (str_eq ap al "--fixed-strings") != 0
        cfg.is_fixed = 1; cfg.is_ere = 0; cfg.mode_explicit = 1; i += 1
      elif (str_eq ap al "--basic-regexp") != 0
        cfg.is_ere = 0; cfg.is_fixed = 0; cfg.mode_explicit = 1; i += 1
      elif (str_eq ap al "--ignore-case") != 0
        cfg.icase = 1; i += 1
      elif (str_eq ap al "--invert-match") != 0
        cfg.invert = 1; i += 1
      elif (str_eq ap al "--word-regexp") != 0
        cfg.word = 1; i += 1
      elif (str_eq ap al "--line-regexp") != 0
        cfg.line_x = 1; i += 1
      elif (str_eq ap al "--count") != 0
        cfg.count_only = 1; i += 1
      elif (str_eq ap al "--line-number") != 0
        cfg.line_num = 1; i += 1
      elif (str_eq ap al "--byte-offset") != 0
        cfg.byte_off = 1; i += 1
      elif (str_eq ap al "--files-with-matches") != 0
        cfg.files_with = 1; cfg.files_without = 0; i += 1
      elif (str_eq ap al "--files-without-match") != 0
        cfg.files_without = 1; cfg.files_with = 0; i += 1
      elif (str_eq ap al "--quiet") != 0 || (str_eq ap al "--silent") != 0
        cfg.quiet = 1; i += 1
      elif (str_eq ap al "--only-matching") != 0
        cfg.only_match = 1; i += 1
      elif (str_eq ap al "--no-filename") != 0
        cfg.show_fn = 0; i += 1
      elif (str_eq ap al "--with-filename") != 0
        cfg.show_fn = 1; i += 1
      elif (str_eq ap al "--null") != 0
        cfg.null_sep = 1; i += 1
      elif (str_eq ap al "--null-data") != 0
        cfg.null_data = 1; i += 1
      elif (str_eq ap al "--decompress") != 0
        cfg.decompress = 1; i += 1
      elif (str_eq ap al "--text") != 0
        cfg.bin_mode = 1; i += 1
      elif (str_eq ap al "--binary") != 0
        cfg.bin_mode = 0; i += 1
      elif (str_eq ap al "--recursive") != 0
        cfg.dir_action = 2; i += 1
      elif (str_eq ap al "--dereference-recursive") != 0
        cfg.dir_action = 2; cfg.follow_links = 2; i += 1
      elif (str_eq ap al "--no-messages") != 0
        cfg.no_msgs = 1; i += 1
      elif (str_eq ap al "--line-buffered") != 0
        cfg.line_buf = 1; i += 1
      elif (str_eq ap al "--mmap") != 0
        i += 1
      elif (str_eq ap al "--version") != 0
        io_write 1 "ultragrep (UltraLang drop-in BSD/GNU grep) 2.6.0-UltraLang\n"
        exit 0
      elif (str_eq ap al "--help") != 0
        ug_usage cfg
        exit 2
      elif (str_eq ap al "--color") != 0 || (str_eq ap al "--colour") != 0
        cfg.color_mode = 1; i += 1
      elif (ug_starts_with ap al "--color=" 8) != 0
        cm = ug_parse_color_mode (ap + 8) (al - 8)
        if cm < 0
          ug_err cfg "unknown --color option" 22
          exit 2
        end
        cfg.color_mode = cm; i += 1
      elif (ug_starts_with ap al "--colour=" 9) != 0
        cm = ug_parse_color_mode (ap + 9) (al - 9)
        if cm < 0
          ug_err cfg "unknown --color option" 22
          exit 2
        end
        cfg.color_mode = cm; i += 1
```

**AFTER (`35` LOC, `523` tokens = `-52.1%` tokens, `-53.3%` LOC; zero raw pointers or manual lengths):**
```ultra
    if arg.starts_with("--")
      match arg
        "--extended-regexp"       => cfg.mode = Mode.Ere; cfg.mode_explicit = true
        "--fixed-strings"         => cfg.mode = Mode.Fixed; cfg.mode_explicit = true
        "--basic-regexp"          => cfg.mode = Mode.Bre; cfg.mode_explicit = true
        "--ignore-case"           => cfg.icase = true
        "--invert-match"          => cfg.invert = true
        "--word-regexp"           => cfg.word = true
        "--line-regexp"           => cfg.line_x = true
        "--count"                 => cfg.count_only = true
        "--line-number"           => cfg.line_num = true
        "--byte-offset"           => cfg.byte_off = true
        "--files-with-matches"    => cfg.file_filter = FileFilter.WithMatches
        "--files-without-match"   => cfg.file_filter = FileFilter.WithoutMatch
        "--quiet" | "--silent"    => cfg.quiet = true
        "--only-matching"         => cfg.only_match = true
        "--no-filename"           => cfg.show_fn = false
        "--with-filename"         => cfg.show_fn = true
        "--null"                  => cfg.null_sep = true
        "--null-data"             => cfg.null_data = true
        "--decompress"            => cfg.decompress = true
        "--text"                  => cfg.bin_mode = BinMode.Text
        "--binary"                => cfg.bin_mode = BinMode.Binary
        "--recursive"             => cfg.dir_action = DirAction.Recurse
        "--dereference-recursive" => cfg.dir_action = DirAction.Recurse; cfg.follow_links = Follow.All
        "--no-messages"           => cfg.no_msgs = true
        "--line-buffered"         => cfg.line_buf = true
        "--mmap"                  => ()
        "--version"               => io.write(STDOUT, "ultragrep 2.6.0-UltraLang\n")?; exit(0)
        "--help"                  => ug_usage(cfg); exit(2)
        "--color" | "--colour"    => cfg.color_mode = ColorMode.Always
        s if s.strip_prefix("--color=") | s.strip_prefix("--colour=") => |val|
          cfg.color_mode = parse_color_mode(val) catch |e| ug_err(cfg, e); exit(2)
      end
      i += 1
```

---

### Rewrite 3: `examples/ultrahttp_actors/main.ultra:1073–1145` — FD Cleanup Ladders + `bytes_push` → `Fd`/`PollFd` + `defer` + `?` + `fmt_into`

**BEFORE (`examples/ultrahttp_actors/main.ultra:1073–1145` — `73` LOC, `727` tokens):**
```ultra
io run_server_worker (port:i64, max_conns:i64, worker_id:i64, n_workers:i64, inherited_lfd:i64) -> i64
  shared_listen = 0
  lfd = inherited_lfd
  if lfd >= 0
    shared_listen = 1
    if (net_set_nonblock lfd) != 0
      io_write 2 "ultrahttp_actors: net_set_nonblock inherited failed\n" 52
      return 1
    end
  else
    lfd = net_listen port
    if lfd < 0
      io_write 2 "ultrahttp_actors: tcp_listen failed\n" 36
      return 1
    end
  end

  pfd = net_poll_new
  if pfd < 0
    if shared_listen == 0
      tcp_close lfd
    end
    io_write 2 "ultrahttp_actors: net_poll_new failed\n" 38
    return 1
  end
  if (net_poll_add pfd lfd 1) != 0
    net_poll_close pfd
    if shared_listen == 0
      tcp_close lfd
    end
    io_write 2 "ultrahttp_actors: net_poll_add listen failed\n" 45
    return 1
  end

  cap_fibers = if max_conns > 2048 then (max_conns + 64) else 4096 end
  sched:FiberSched = fsched_new cap_fibers
  sys:ActorSystem = asys_new sched cap_fibers
  stats:ServerStats = stats_new max_conns
  pool:ConnPool = conn_pool_new 256
  aid_to_pool = vec_new 256
  fd_to_pool = vec_new 512

  # Spawn typed `router_actor` backed by a real stackless `fiber` (1024-slot mailbox)
  router_aid_box = vec_new 1
  vec_push router_aid_box -1
  router_fr = fiber_new router_actor sys stats router_aid_box
  router_aid = asys_spawn_with_frame sys router_fr 8 1024
  vec_set router_aid_box 0 router_aid
  stats.router_aid = router_aid
  _set_vec_slot aid_to_pool router_aid -1

  # Prime router_actor so it runs to its initial `asys_recv` park
  _drain_ready_fibers sched sys pool aid_to_pool pfd router_aid

  # Emit unbuffered readiness line on stdout (single line in multi-worker mode: worker 0 only)
  if worker_id <= 0
    ready_msg = bytes_new 96
    bytes_push ready_msg "READY port=" 11
    bytes_push_i64 ready_msg port
    if n_workers > 1
      bytes_push ready_msg " workers=" 9
      bytes_push_i64 ready_msg n_workers
    end
    bytes_push_u8 ready_msg 10
    io_write 1 (bytes_ptr ready_msg) (bytes_len ready_msg)
  end

  out_fds = vec_new 256
  out_ev = vec_new 256
  listen_open = 1
  lfd_paused = 0
  lfd_resume_ns = 0
  drain_idle = 0
```

**AFTER (`35` LOC, `410` tokens = `-43.6%` tokens, `-52.1%` LOC; leak-impossible via linear `Fd`/`PollFd` + `defer`):**
```ultra
io run_server_worker(port: i64, max_conns: i64, worker_id: i64, n_workers: i64, inherited: Option<Fd>) -> Result<(), NetErr>
  lfd = match inherited
    Some(fd) => net.set_nonblock(fd)?; fd
    None     => fd = net.listen(port)?; defer fd.close(); fd
  end
  pfd = net.poll_new()?
  defer pfd.close()
  pfd.add(lfd, PollMask.Read)?

  cap_fibers = if max_conns > 2048 then max_conns + 64 else 4096 end
  sched = FiberSched.new(cap_fibers)
  sys   = ActorSystem.new(sched, cap_fibers)
  stats = ServerStats.new(max_conns)
  pool  = ConnPool.new(256)
  aid_to_pool = Vec<i64>.with_cap(256)
  fd_to_pool  = Vec<i64>.with_cap(512)

  router_aid = sys.spawn_fiber(router_actor, (sys, stats), 8, 1024)?
  stats.router_aid = router_aid
  set_vec_slot(aid_to_pool, router_aid, -1)
  drain_ready_fibers(sched, sys, pool, aid_to_pool, pfd, router_aid)

  if worker_id <= 0
    ready = Bytes.with_cap(96)
    if n_workers > 1
      fmt_into(ready, "READY port={port} workers={n_workers}\n")
    else
      fmt_into(ready, "READY port={port}\n")
    end
    io.write(STDOUT, ready)?
  end

  out_fds = Vec<Fd>.with_cap(256)
  out_ev  = Vec<PollEv>.with_cap(256)
  accept_limit = if inherited.is_some() && n_workers > 1 then 1 else 64 end
```

---

### Rewrite 4: `examples/ultrac/main.ultra:800–870` — Lexical `_private` Mangler → Per-Module AST `SymbolTable` Query

**BEFORE (`examples/ultrac/main.ultra:800–870` — `71` LOC, `719` tokens; part of a ~300-LOC lexical text rewriter):**
```ultra
    if (uc_is_ident_start c) != 0
      we = pos
      while we < ll && (uc_is_ident_ch (ptr_read_u8 lp we)) != 0
        we += 1
      end
      il = we - pos
      if prev_ch == '.'
        bytes_push lbuf (lp + pos) il
        pos = we
        prev_ch = 'a'
        continue
      end
      # Check `alias.sym`
      if aliases != 0 && we + 1 < ll && (ptr_read_u8 lp we) == '.' && (uc_is_ident_start (ptr_read_u8 lp (we + 1))) != 0 && (map_has aliases (lp + pos) il) != 0
        se = we + 1
        while se < ll && (uc_is_ident_ch (ptr_read_u8 lp se)) != 0
          se += 1
        end
        sym_p = lp + we + 1
        sym_l = se - (we + 1)
        t_mid = map_get_i64 aliases (lp + pos) il 0
        if t_mid > 0
          if sym_l >= 2 && (ptr_read_u8 sym_p 0) == '_' && (ptr_read_u8 sym_p 1) != '_'
            uc_set_err2 ld "cannot access private symbol: " 30 (lp + pos) (se - pos)
            return 0
          end
          if mod_has_exp[t_mid] != 0
            t_em = mod_exps[t_mid]
            if t_em == 0 || (map_has t_em sym_p sym_l) == 0
              uc_set_err2 ld "symbol not exported: " 21 (lp + pos) (se - pos)
              return 0
            end
          end
          t_pm = mod_privs[t_mid]
          if t_pm != 0 && (map_has t_pm sym_p sym_l) != 0
            uc_set_err2 ld "cannot access private symbol: " 30 (lp + pos) (se - pos)
            return 0
          end
        end
        bytes_push lbuf sym_p sym_l
        pos = se
        prev_ch = 'a'
        continue
      end
      # Check file-private symbol mangling (`__m<mod_id>_<ident>`)
      if priv_map != 0 && (map_has priv_map (lp + pos) il) != 0
        bytes_push lbuf "__m"
        bytes_push_i64 lbuf mod_id
        bytes_push_u8 lbuf '_'
        bytes_push lbuf (lp + pos) il
        pos = we
        prev_ch = 'a'
        continue
      end
      bytes_push lbuf (lp + pos) il
      pos = we
      prev_ch = 'a'
      continue
    end
    bytes_push_u8 lbuf c
    prev_ch = c
    pos += 1
  end
  bytes_push out (bytes_ptr lbuf) (bytes_len lbuf)
  bytes_push_u8 out 10
  if is_std == 0 && proj != 0
    bytes_push proj (bytes_ptr lbuf) (bytes_len lbuf)
    bytes_push_u8 proj 10
  end
  return 1
end
```

**AFTER (`14` LOC, `179` tokens = `-75.1%` tokens, `-80.3%` LOC; replaces the entire ~300-LOC lexical rewriter):**
```ultra
# With Gap #1 (Per-Module AST/IR Units), the entire ~300-LOC lexical rewriter disappears;
# visibility & alias lookup become a 14-line typed SymbolTable query on parsed AST nodes:
io resolve_symbol(mods: Vec<Module>, cur: ModuleId, alias: Option<Str>, name: Str) -> Result<SymbolId, LoadErr>
  target_id = match alias
    Some(a) => mods[cur].aliases.get(a).ok_or(LoadErr.UnknownAlias(a))?
    None    => cur
  end
  target = mods[target_id]
  sym = target.symbols.get(name).ok_or(LoadErr.Undefined(name))?
  if target_id != cur && !sym.is_exported
    return Err(LoadErr.PrivateSymbol(target.path, name))
  end
  return Ok(sym.id)
end
```

---

### Rewrite 5: `lib/actor/actor.ultra:115–212` — 10 Parallel Untyped `vec`s → `Vec<ActorSlot>` + `ActorId` + `enum` + `Result`

**BEFORE (`lib/actor/actor.ultra:115–212` — `98` LOC, `913` tokens):**
```ultra
struct ActorSystem
  sched:i64
  max_actors:i64
  next_aid:i64
  live_count:i64
  msg_count:i64
  dead_letters:i64
  next_reply_id:i64
  # Per-ActorId parallel tables
  fids:i64
  mailboxes:i64
  reply_mbs:i64
  states:i64
  kinds:i64
  live_slots:i64
  mb_caps:i64
  generations:i64
  exit_codes:i64
  # Reverse mapping: FiberSched fid -> ActorId (-1 if unmapped)
  fid_to_aid:i64
end

io _asys_set_fid_map (sys:ActorSystem, fid:i64, aid:i64) -> i64
  if fid < 0
    return 0
  end
  while (vec_len sys.fid_to_aid) <= fid
    vec_push sys.fid_to_aid -1
  end
  vec_set sys.fid_to_aid fid aid
  return 1

io _asys_valid_aid (sys:ActorSystem, aid:i64) -> i64
  if sys == 0 || aid < 0 || aid >= sys.next_aid
    return 0
  end
  return 1

# Creates a new `ActorSystem` backed by `sched` with bounded capacity `max_actors`.
io asys_new (sched:FiberSched, max_actors:i64) -> ActorSystem
  cap = if max_actors <= 0 then 64 else max_actors end
  init_cap = if cap < 64 then cap else 64 end
  sys = alloc ActorSystem
  sys.sched = sched
  sys.max_actors = cap
  sys.next_aid = 0
  sys.live_count = 0
  sys.msg_count = 0
  sys.dead_letters = 0
  sys.next_reply_id = 1
  sys.fids = vec_new init_cap
  sys.mailboxes = vec_new init_cap
  sys.reply_mbs = vec_new init_cap
  sys.states = vec_new init_cap
  sys.kinds = vec_new init_cap
  sys.live_slots = vec_new init_cap
  sys.mb_caps = vec_new init_cap
  sys.generations = vec_new init_cap
  sys.exit_codes = vec_new init_cap
  sys.fid_to_aid = vec_new init_cap
  return sys

io asys_sched (sys:ActorSystem) -> FiberSched
  s:FiberSched = sys.sched
  return s

# Spawns a new actor with a fresh stackless fiber frame (`kind`, `live_slots`) and a
# bounded mailbox of capacity `mb_cap` (plus a dedicated RPC reply mailbox).
# Returns `ActorId` (`0..max_actors-1`), or `-1` on capacity exhaustion.
io asys_spawn (sys:ActorSystem, kind:i64, live_slots:i64, mb_cap:i64) -> i64
  if sys == 0 || sys.sched == 0 || sys.next_aid >= sys.max_actors
    return -1
  end
  s:FiberSched = sys.sched
  slots = if live_slots < 0 then 0 else live_slots end
  cap = if mb_cap <= 0 then 16 else mb_cap end
  rcap = if cap < 16 then 16 else cap end
  frame = fiber_frame_new kind slots
  fid = fsched_spawn s frame
  if fid < 0
    return -1
  end
  mb = mb_new cap fid
  rmb = mb_new rcap fid
  aid = sys.next_aid
  sys.next_aid = aid + 1
  vec_push sys.fids fid
  vec_push sys.mailboxes mb
  vec_push sys.reply_mbs rmb
  vec_push sys.states (ACTOR_STATE_RUNNING)
  vec_push sys.kinds kind
  vec_push sys.live_slots slots
  vec_push sys.mb_caps cap
  vec_push sys.generations 1
  vec_push sys.exit_codes 0
  _asys_set_fid_map sys fid aid
  sys.live_count = sys.live_count + 1
  return aid
```

**AFTER (`56` LOC, `530` tokens = `-41.9%` tokens, `-42.9%` LOC; parallel-array desync & `ActorId`/`FiberId` mixups become impossible):**
```ultra
handle ActorId(u32)
handle FiberId(u32)

enum ActorState { Init, Running, Stopping, Stopped, Escalated }
enum ActorErr   { AtCapacity, InvalidSched, SpawnFailed }

struct ActorSlot
  fid: FiberId
  mailbox: ActorMailbox
  reply_mb: ActorMailbox
  state: ActorState
  kind: i64
  live_slots: i64
  mb_cap: i64
  generation: u32
  exit_code: i64
end

struct ActorSystem
  sched: FiberSched
  max_actors: i64
  live_count: i64
  msg_count: i64
  dead_letters: i64
  next_reply_id: i64
  slots: Vec<ActorSlot>
  fid_to_aid: Vec<Option<ActorId>>
end

io asys_new(sched: FiberSched, max_actors: i64) -> ActorSystem
  cap = if max_actors <= 0 then 64 else max_actors end
  init_cap = min(cap, 64)
  return ActorSystem {
    sched, max_actors: cap, live_count: 0, msg_count: 0,
    dead_letters: 0, next_reply_id: 1,
    slots: Vec<ActorSlot>.with_cap(init_cap),
    fid_to_aid: Vec<Option<ActorId>>.with_cap(init_cap),
  }
end

io asys_spawn(sys: ActorSystem, kind: i64, live_slots: i64, mb_cap: i64) -> Result<ActorId, ActorErr>
  if sys.slots.len() >= sys.max_actors; return Err(ActorErr.AtCapacity); end
  slots = max(live_slots, 0)
  cap   = if mb_cap <= 0 then 16 else mb_cap end
  frame = fiber_frame_new(kind, slots)
  fid   = sys.sched.spawn(frame).map_err(|_| ActorErr.SpawnFailed)?
  aid   = ActorId(sys.slots.len())
  sys.slots.push(ActorSlot {
    fid, mailbox: mb_new(cap, fid), reply_mb: mb_new(max(cap, 16), fid),
    state: ActorState.Running, kind, live_slots: slots,
    mb_cap: cap, generation: 1, exit_code: 0,
  })
  set_fid_map(sys.fid_to_aid, fid, Some(aid))
  sys.live_count += 1
  return Ok(aid)
end
```

---

### 3.6 Independent Real-World Validation: UltraAmp 12.9k-LOC Field Report

An independent production stress test — **UltraAmp** (`12,943` LOC across `15` `.ultra` modules, `67` live `ultra swap` epochs, **`8.5+` hours continuous uptime** running SDL2 UI + 44.1 kHz stereo audio + 10-band EQ + 128-pt FFT) — independently confirmed RFD0020's core bottlenecks and surfaced **four concrete, high-impact requirements** incorporated directly into the roadmap below:

1. **Static `const` Data Tables / Rodata LUTs (`Phase A / A.2`):**
   - Without typed read-only `const` tables, UltraAmp had to hand-encode **`~120` chained branches** for a 5×7 font glyph bitmap table, **`33` chained `sel` expressions** for an FFT cosine LUT, and **`~100` chained `sel` expressions** for EQ presets.
   - **Requirement:** First-class rodata tables (`const TABLE: [i64] = [...]`, `const GLYPHS: [u8] = [...]`, and `const` string tables) emitted into read-only data sections with **zero runtime heap allocation** and bounds-checked (BCE-eliminable) indexing, right alongside scalar `const` and `comptime const`.
2. **`@repr(C)` Fixed-Offset Struct Overlays Over Raw Memory Pointers — P0 (`Phase C`):**
   - UltraAmp's **#1 ergonomics & safety pain point** was manual raw byte offsets across FFI/audio/UI buffers (`ptr_read_i64 mb 168`, `wctx 104`, `384`-byte playlist entries × `256`).
   - **Requirement:** Promote zero-overhead `@repr(C)` fixed-offset `struct` layouts with `sizeof(T)` / `offsetof(T, field)` and typed field overlays over raw pointers (inside `unsafe`) to **P0 in Phase C**, rather than deferring `@repr(C)` to Phase E.
3. **Pure `fn` `match` + Lightweight 2–3 Register Multi-Value Returns (`Phase A` & `Phase D`):**
   - Confirm `match` is supported inside pure `fn` (eliminating deeply nested `sel` chains in DSP/graphics math while preserving total COI evaluation).
   - Generalize the 2-register `Result<T, E>` return ABI in **Phase D** to lightweight **2–3 register multi-value returns** (e.g., `(r, g, b)` color unpacking, `(val, err)` pairs) with zero heap allocation.
4. **Live-Hotswap, Non-Blocking Subprocess & CLI Tooling Ergonomics:**
   - **Live-hotswap event-loop idiom & future OSR:** Document the proven UltraAmp idiom — **"thin `main`, poll events inside `frame`"** (so every `ultra swap` epoch upgrades input handling, DSP, and rendering live without restarting the process) — and target a first-class `hotswap_loop` / On-Stack Replacement (OSR) primitive so long-running event loops can evolve cleanly without manual trampoline boilerplate.
   - **Non-blocking subprocesses & background I/O:** Add non-blocking `proc_spawn` / `proc_try_wait` with stdout/stderr capture in `lib/os/`, and pair interactive apps with `RFD0018`/`RFD0019` background OS threads/actors so blocking I/O never stalls audio or 60 fps frame loops.
   - **Toolchain & `std` polish:** Compile-once multi-test execution in native `ultra test` (eliminating per-file recompile overhead), `--summary` / `--quiet` output flags on `ultra check` (for tight agent feedback loops), and a `std` signed 32-bit `ptr_read_i32` / `buf_get_i32` helper (eliminating manual sign-extension shifts on audio/FFI buffers).

---

## 4. Compatibility with UltraLang's Core Invariants

1. **Zero `STATIC_RT_C` growth & global slot registry preservation:** None of Gaps #1–#8 add C runtime code. All new language constructs erase cleanly in `lib/compiler/ir.ultra` (and Rust `ultra-ir`/`ultra-check` during transition) and respect the global slot registry (`110/93` jobs, `111/94` pair, `112/95` writer, `113/96` execv, `114..116/97..99` `TempArtifact`, `117..119/100..102` threads).
2. **Honest COI Model Checking (`lib/std/checker.ultra`):** `state`/`tx`/`inv` remain total, bounded, and allocation-free. `enum` discriminants map directly to bounded integer domains (`0..N-1`), strengthening COI precision (`reg actor_state ActorState` instead of magic `0..4`). `comptime for` and `comptime const` expand *before* COI slicing, so the model checker sees only flat canonical SSA IR.
3. **Alpha-Equivalent BLAKE3 Hashing & `UPUL` Capsules:** Canonical formatting emits expanded `comptime` constants and normalized module-qualified IR, preserving deterministic cross-target `S2 == S3` fixed-points across all 10 zero-`cc` targets.
4. **Live Hot-Swap (`ultra swap`):** Additive-only schema compatibility extends naturally to `enum` (appending new variants at the end is compatible; removing/reordering/mutating payloads is rejected, identical to RFD0007's `protocol` rules).

---

## 5. Phased Implementation Roadmap (Post-Cutover & Post-Multithreading)

Sequenced strictly **after** Phase 1 Rust-Free Bootstrap Cutover (`RFD0012`/`RFD0013`) and Multithreading (`RFD0018`/`RFD0019`), ordered by compiler dependency graph and tokens-saved-per-LOC ROI. Every phase must maintain clean `S0 -> S1 -> S2 == S3` fixed-point parity and `100%` native `./lib/` test pass rates under `env -i PATH=""`.

### Phase A: High-ROI Zero-ABI-Risk Foundations (Scalar `const`, Rodata `const` Tables, `enum`/Pure-`fn` `match`, `fmt_into`, `rotr`/`bswap`, Bounded `comptime`)
- **Scope:**
  1. Scalar `const NAME: T = expr` + fieldless `enum` + exhaustive `match` (in **both `io` and pure `fn`**, eliminating nested `sel` chains) + `Str` `match`.
  2. **Phase A.2 — Static rodata `const` data tables / LUTs:** `const TABLE: [i64] = [...]`, `const BYTES: [u8] = [...]`, and `const` string tables placed directly in read-only data (zero runtime heap alloc, bounds-checked read-only indexing) — directly retiring UltraAmp's ~120-branch font table, 33-`sel` FFT cosine LUT, and ~100-`sel` EQ preset ladders.
  3. Non-allocating `fmt_into(buf, "...")` (reusing existing `fmt` template parser in `lib/compiler/ir.ultra`).
  4. `rotr32`/`rotr64`/`bswap32`/`bswap64` intrinsics + bounded `comptime for` (`<= 256` iters) + `comptime const` pure-`fn` table evaluation.
- **Immediate Payoff:** Retires all `278` constant-getter `io`s (`12,660` callsites), `911` magic `op == N` checks, `~105k+` tokens of unrolled SHA kernels (plus deduplicating `ultrashasum` onto streaming `lib/crypto/`), `~30k` tokens of hardcoded LUT arrays, chained `sel` LUT ladders in DSP/UI apps, and a large slice of the `68,861`-token `bytes_push*` runs and `173,849`-token `if`/`elif` chains.
- **Compiler Cost:** ~350 LOC in `lib/compiler/ir.ultra`; **0** new backend opcodes beyond 4 trivial single-instruction rotate/bswap ops.
- **Exit Gate:** `lib/compiler/` magic `op == N` count drops to `0`; `lib/crypto/{sha1,sha256,sha512}` + `ultrashasum` drop by `>90%` tokens while maintaining bit-identical NIST & `174/174` `/usr/bin/shasum` parity and `>= 450 MiB/s` SHA-512 throughput; rodata `const` tables + pure-`fn` `match` pass native + COI checks.

### Phase B: Per-Module AST/IR Units + Unambiguous LL(1)/Pratt Grammar (Gaps #1 & #6)
- **Scope:**
  1. Replace text concatenation and lexical `_private` mangling in `examples/ultrac/main.ultra` with per-module `ModuleAst`/`ModuleIr` + `(ModuleId, SymbolId)` resolution and direct `mod.sym` namespace access.
  2. Introduce LL(1)/Pratt `f(a, b)` call syntax and strict reserved keyword table (removing all `16` `loc_map` shadow-guards in `ir.ultra`), paired with a deterministic `ultrac fmt --migrate-v2` source upgrader.
- **Immediate Payoff:** Deletes ~300 LOC of fragile lexical mangler in `examples/ultrac/main.ultra`, eliminates `1,515` `(-1)` paren workarounds and `1,790` depth-≥3 paren lines (`81,665` tok), and enables incremental per-module compilation.
- **Exit Gate:** Zero lexical text mangling in `ultrac`; all `239` files format cleanly with identical canonical IR hashes; `S2 == S3` fixed-point holds across all 10 targets.

### Phase C: First-Class `Str`/`Bytes` Slices, Typed Structs/`@repr(C)` Overlays/`Vec<T>`/`Map<K,V>`, and Quarantined `unsafe` (Gaps #2 & #5)
- **Scope:**
  1. First-class 2-register `Str` / `Slice<T>` values (string literals are `Str`), bounds-checked `s[lo..hi]`, and `read_u32_le`/`write_u64_be` slice methods.
  2. Typed struct fields (`Bytes`, `Str`, `Vec<T>`, `Map<K, V>`, nested `struct`, fixed-width scalars), `Struct { ... }` literals, monomorphized `Vec<T>`/`Map<K, V>` in `lib/std/`, and payload `enum` tagged unions.
  3. **P0 `@repr(C)` / `@repr(packed)` fixed-offset struct overlays:** zero-overhead fixed-offset `struct` layouts with `sizeof(T)` / `offsetof(T, field)` and typed field access over raw memory pointers inside `unsafe` (eliminating manual byte-offset arithmetic like UltraAmp's `ptr_read_i64 mb 168`, `wctx 104`, and 384B×256 playlist tables).
  4. Quarantine `ptr_read_*`, `ptr_write_*`, `rawptr<T>`, and pointer arithmetic inside `unsafe ... end`.
- **Immediate Payoff:** Eliminates `4,774` manual `"..." N` length counts (`83,729` tok), `1,419` inline `(bytes_ptr b) (bytes_len b)` pairs (`31,418` tok), `677` `(ptr, len)` param pairs (`11,263` tok), `2,049` handle re-casts (`20,253` tok), `93` parallel-SoA field groups (e.g., `ActorSystem`, `UltraEnv`, `__UComp`), and manual raw-offset pointer overlays in FFI/audio/UI apps.
- **Exit Gate:** `0` `unsafe` blocks outside `lib/{rt,fiber,compiler}` and thin FFI boundaries; `0` manual string-length literals across `lib/` and `examples/`; `@repr(C)` overlay tests verify exact C-ABI offsets across ARM64/x86-64/RISC-V/WASM.

### Phase D: Linear Handles + `defer` + Lightweight 2–3 Register Multi-Value Returns (`Result<T, E>` & `?`) (Gaps #3 & #4)
- **Scope:**
  1. Nominal `handle Name(Rep)` and `linear handle Name(Rep)` (covering `Fd`, `PollFd`, `TempArtifact` [slots `114..116`], `ThreadHandle` [slots `117..119`], `ActorId`, `FiberId`).
  2. Lexical `defer` (CFG-lowered at IR time, 0 runtime cost).
  3. Lightweight **2–3 register multi-value return ABI** (`(val, err)`, `(r, g, b)`) powering zero-alloc `Result<T, E>` / `Option<T>` + `?` and `catch` propagation.
- **Immediate Payoff:** Eliminates `1,066` manual error-check ladders (`19,598` tok), `906` sentinel error returns, out-param/box workarounds for multi-value DSP/graphics helpers, and all `49` early-return FD-leak hazards across the `10` multi-return network/server functions plus `14` duplicated `close`/`path_remove` sites.
- **Exit Gate:** Compile-time negative tests prove leaked `Fd`/`TempArtifact` on `?` or early `return` is rejected; `examples/ultrahttp_actors` and `examples/ultrakv_otp` run leak-free with zero manual duplicate cleanup blocks.

### Phase E: Userland `@syscall` and Unified Pure-UltraLang `lib/rt/` (Gap #7 — The `209k`-Token Payoff)
- **Scope:**
  1. Add `unsafe` `@syscall(nr, a0..a5)` intrinsic (5 lines per ISA backend) and WASI/Win64 `extern` ABI bindings, building directly on Phase C's `@repr(C)` struct layout.
  2. Write unified `lib/rt/{alloc,bytes,vec,map,fs,net,poll,proc,fmt,mem}.ultra` **once** in pure UltraLang (compiled through `ultrac`'s standard IR optimizer + regalloc + peepholes across all 10 targets).
  3. Delete all `28` hand-assembled machine-code runtime stub functions (`18,716` LOC / `231,235` tokens) across `lib/compiler/{arm64,x86_64,riscv64,wasm,macos_x86_64,win_arm64}.ultra`.
- **Immediate Payoff:** Cuts **`~209,000` net tokens (`~10.5%` of the entire repository)** and shrinks `lib/compiler/` by **~39%** while automatically propagating every future IR/regalloc/peephole optimization into the runtime itself.
- **Exit Gate:** `ultrac build --native --target all` compiles all `10/10` targets under `env -i PATH=""` with `nm -u` empty, `S2 == S3` bit-for-bit identical, `10/10` POSIX drop-ins (`2,273/2,273` differential parity), and zero regression on `ultrac` self-compile latency or `ultrahttp_actors` (`>= 36k req/s`).

### Parallel Track: Live-Hotswap, Async Subprocess & CLI Ergonomics (UltraAmp Field Requests)
Shipped incrementally in `lib/os/`, `lib/std/`, and `examples/ultra` alongside Phases A–D with zero core grammar bloat:
1. **Live-hotswap event-loop evolution:** Document the **"thin `main`, poll events inside `frame`"** idiom in `ultra spec` / `.agents/AGENTS.md` immediately, and design a first-class `hotswap_loop` / OSR loop-boundary swap point so event loops evolve live without restart.
2. **Non-blocking subprocesses & interactive I/O:** Add `proc_spawn` / `proc_try_wait` with stdout/stderr pipe capture in `lib/os/` (paired with `RFD0018`/`RFD0019` background OS threads/actors for blocking I/O in interactive UI/audio apps).
3. **Developer & agent CLI velocity:** Compile-once multi-test execution in native `ultra test`, `--summary` / `--quiet` output flags on `ultra check`, and a `std` signed 32-bit `ptr_read_i32` / `buf_get_i32` helper.

---

## 6. Projected Aggregate Corpus Impact

| Metric | Current Corpus (`62043c231718`) | Projected Post-Phases A–E | Net Reduction |
| --- | ---: | ---: | ---: |
| `lib/compiler/` tokens | 596,440 | ~315,000 | **~-47%** |
| `lib/crypto/` + `ultrashasum` SHA tokens | 112,383 | ~4,500 | **~-96%** |
| Userland (`lib/other` + `examples`) boilerplate tokens | ~410,000 | ~155,000 | **~-62%** |
| **Total Repository Tokens (`o200k_base`)** | **1,995,712** | **~1,220,000–1,320,000** | **~-34% to -39%** |
| Compiler complexity added (`lib/compiler/ir.ultra`) | 8,953 LOC | ~10,800 LOC (while deleting ~18,716 LOC of RT asm!) | **Net ~-16,800 LOC in `lib/compiler/`!** |

---

## 7. Phase A Core Implemented Syntax & ABI Contract

Landed on `feat/rfd0020-phase-a-core` (zero new builtin slots, zero `STATIC_RT_C` changes, preserving slots `112..119`/capacity `104`, `opcode 61` host-dispatch, and pinned `v0.83.0` seed `S0 -> S1 -> S2 == S3` bootstrap compatibility):

1. **Scalar `const NAME [: i64] = <const_expr>`:**
   - Top-level compile-time `i64` constant folding arithmetic, bitwise, shift, comparison, `ushr`/`rotr`/`bswap`, earlier scalar `const`s, and `Enum.Variant` discriminants.
   - Array `const` declarations also accept constant expressions and direct `ARR[idx]` indexing (`OP_CONST_GET`, constant-folded by `__u_opt_dce` when `idx` is a compile-time constant).
2. **LL(1)-Friendly Scoped `enum` + Exhaustive & String `match`:**
   - Single-line braced (`enum Color { Red, Green = 10, Blue }`), multi-line braced (`enum Mode { Fast = 100, Safe = 200 }`), or multi-line `end` (`enum Algo\n  Sha1 = 1\n  Sha256 = 2\nend`), with auto-incrementing discriminants from `0` and explicit `= <const_expr>` overrides.
   - Variant access via `EnumName.Variant` (also accepts `EnumName::Variant`).
   - Exhaustive compile-time checking in `match` via typed enum parameter (`fn f (a: Algo)` + `match a`), explicit enum (`match a Algo`), or auto-inferred enum (`Color.Red => ...`); rejects missing variants (without `_`) and duplicate variants at compile time.
   - Multi-arm string `match` over `(ptr, len)` (`match p n`) or `bytes`/string literals (`match buf`) with `"a" | "b" => ...` arms lowered to `str_eq`.
3. **Pure-ISA Bit Intrinsics `rotr` (opcode `62`) & `bswap` (opcode `63`):**
   - `rotr x n` (64-bit unsigned rotate-right) and `bswap x` (64-bit byte-swap) across all self-hosted backends (ARM64 `ror`/`rorv`/`rev`, x86-64 `rorq`/`bswapq`, RV64I pure base ISA, WASM `i64.rotr`/SWAR, C99, IR optimizer, and self-hosted VM) with zero builtin slots.
4. **Bounded `comptime for` & `comptime const`:**
   - `comptime for i in lo..hi ... end` (nestable, strict compile-time cap `hi - lo <= 256` iterations; loop variable resolves as compile-time `OP_CONST`, enabling constant-index `K[i]` folding).
   - `comptime const NAME = <expr>` and `comptime const TABLE = [for i in lo..hi => <expr>]` (`<= 256` entries), evaluating pure `fn` calls at compile time in the self-hosted VM with a `2,000,000`-step determinism/termination budget.
