# ultralang

An agent-native, live-modifiable, model-checkable programming language designed
for LLMs to write, verify, hot-swap, and run at native CPU/GPU speed.

Humans specify contracts, invariants, and resource budgets; agents operate in a
flat, BPE-minimal, linearly-typed SSA IR backed by a sub-millisecond compiler,
bounded model checker, Cranelift native JIT, and atomic hot-reload runtime.

## How We Discovered the Language

`ultralang` was not designed on paper and frozen. It was discovered empirically
by putting real LLM agents in the loop — running double-blinded evals, building
live interactive apps in parallel, mining agent transcripts for real friction,
and adding only strictly general-purpose fixes to the IR, checker, JIT, and
runtime.

### 1. Start from theory, test it blind (`v0.1` → `v0.2`)

The initial prototype ([RFD0001](docs/rfds/RFD0001-ultralang-architecture.md))
bet on pure positional SSA (`@0`, `@1`, …), closed integer intervals, symbolic
array shapes, bounded relational `state`/`tx`/`inv` with BFS model checking,
and single-pass Cranelift JIT.

We tested it immediately with a double-blinded eval (`eval/run-eval.ts`)
comparing DeepSeek v4.1-flash (`thinking=off`) on `ultralang` vs. C
(`clang -O2 -fsanitize=address,undefined`) across five tasks (`life`,
`trapped_water`, `kadane`, `balanced_parens`, `irc_room`):

- **What worked immediately:** DeepSeek passed 5/5 tasks in both arms on the
  first run, writing much smaller programs (`life`: 9 lines / 113 bytes vs. 17
  lines / 716 bytes in C) with sub-millisecond check+run loops (~163 µs vs.
  ~433 ms compile+run in C).
- **What broke:** Positional `@0/@1` references were brittle when editing longer
  state machines. On `irc_room`, the model burned 12 turns and **178k tokens**
  re-indexing lines after small edits.
- **What changed (`f090180`):** We added **alpha-equivalent named local SSA
  bindings** (`n = sub s g`) that still canonicalize to identical BLAKE3
  content hashes. Re-running the same eval cut `irc_room` from 178k → **46.6k
  tokens**, `trapped_water` from 19.9k → **11.3k**, and `balanced_parens` from
  27.5k → **17.5k** while keeping structural hashing intact.

### 2. Live-evolve real software, not toy kernels

Pure array kernels weren't enough to stress the language, so we added direct
non-variadic C FFI (`extern`/`ext`), effectful `io` routines, binary `.ultra`
packing, and live Unix-socket hot-swapping (`ultra run`, `swap`, `inspect`,
`rollback`, `pull`).

To test live modification for real, we booted a blank SDL2 window and
**live-evolved a playable Galaga** (`examples/galaga`) — enemy formations,
lasers, collisions, explosions, synthesized 8-bit SFX, and hardware-mixed
chiptune music — without restarting the process. Later we built a raycasting
FPS (*ULTRA // BELOW*, `examples/doomlike`) and a from-scratch HTTP tool-calling
coding harness (`examples/harness`, [RFD0002](docs/rfds/RFD0002-harness-wake-inbox.md))
the same way.

### 3. Multi-agent parallel collaboration shaped the language (`v0.3`)

Running 3 agents simultaneously on `examples/galaga` (gameplay, pixel render,
chiptune) and 4 agents simultaneously on `examples/harness` (architect, tools,
LLM loop, CLI/REPL) exposed the real failure modes of agent-authored systems.
Every major v0.3 feature came directly from watching agents trip:

| Friction observed in real sessions | General-purpose language / runtime fix |
| --- | --- |
| Agents blocked each other on shared files and mid-edit teammate syntax errors | Multi-file directory merging, additive multi-file `state`, `ultra check --against <pid\|sock> <file>`, and single-file live patches (`ultra swap <pid> <file>`) |
| Render read enemy columns `(bx, by, kind)` while gameplay wrote `(kind, bx, by, hp)` — invisible enemies | Named table columns (`tbl items cap 32 (kind, x, y, hp)`) checked by `ultra-check` |
| Variadic C functions (`fcntl`, `printf`) crashed on Apple Silicon ARM64 ABI | Explicit non-variadic FFI contract (`poll`, `read`, `write`, `fopen`, `popen`) enforced and documented in `ultra spec` |
| Agents wasted tokens on temp vars for every branch/loop and manual ASCII codes | Inline `if`/`elif`/`else` and `while` comparisons (`if eq a '/'`), char (`'\n'`) & hex (`0xFF`) literals, keyword-safe local names |
| Byte-by-byte workarounds for binary/text buffers and C structs | `buf_set_u8`/`buf_get_u8`, `buf_set_i64`/`buf_get_i64`, and native `ptr_read_i32`/`ptr_read_i64` |
| Need to ship programs without carrying the dev CLI | Standalone native executables via `ultra build <file\|dir> [-o <exe>]` (with clean stdout/stderr — zero runtime banner noise) |
| Building drop-in Unix CLIs & TCP daemons needed `argv` and raw heap pointer writes | Built-in `arg_count`/`arg_len`/`arg_ptr` plus Cranelift-native `ptr_write_u8`/`ptr_write_i32`/`ptr_write_i64` |
| Agents hit verbose temp bindings and string-copy boilerplate across `fn`, `tx`, and `io` | First-class string literals everywhere in `io` plus inline parenthesized sub-expressions `(op a b)` across `fn`, `tx`, and `io` (preserving identical BLAKE3 hashes) |
| Concurrent multi-agent edits silently overwrote colliding symbols or mis-invoked `io`/`fn`/`tx` | Multi-file duplicate `fn`/`tx`/`inv`/`io` rejection naming the colliding file, named-column `col_implies_no_rel` invariants, and smart diagnostic hints (`declared under alias`, `use io_call`/`call`/`step`, `tx`-only op hints) |

### 4. Real workloads drove JIT speed and checker soundness

- **JIT & VM performance:** Profiling live Galaga, raycasting, and Levenshtein
  benchmarks drove a 15.6× faster slot-indexed `io` VM, native Cranelift codegen
  for scalar/SIMD kernels and `io` routines (`io_jit`), direct-register
  `io_call` ABI, and zero-branch constant-offset buffer ops. On Apple M4 Pro,
  pure `.ultra` Levenshtein runs within **1.2×–1.6× of `clang -O3 -mcpu=native`**
  on CPU (and up to 963 GCUPS via Metal GPU FFI).
- **Model-checker soundness (`6139dbc`):** Auditing multi-file agent code caught
  a soundness gap where `call <fn>` inside a `tx` was stubbed as `0`. Fixing it
  with faithful scalar evaluation, pre-compiled `tx`/`inv` indices, and
  zero-alloc BFS made `ultra check` both sound and **1.55×–2.96× faster**.
- **Session-mined self-improvement:** Rather than guessing features, we inspect
  recent agent sessions for parse/type/runtime errors and compiler workarounds,
  then land minimal general-purpose fixes backed by end-to-end tests.

### 5. Corpus-driven radical upgrades (`v0.4` → `v0.33`)

Mining 48 real agent sessions, all 31 apps, multi-model blind evals, and building complex drop-in real-world clones (`grep`, `wc`, `jq`, `sort`, `csv`, WAL KV DB, `find`, `sed`, `awk`, `diff`, `tar`, `shasum`, `git`, `gzip`, HTTP/1.1 server, HTTP/1.1 reverse proxy, Redis RESP2 server) uncovered systemic bottlenecks across tokens, speed, and safety — driving thirty-three structural upgrades:

| Empirical finding | `v0.4`–`v0.33` upgrade | Measured impact |
| --- | --- | --- |
| 13/13 real apps hit the 4,096-state BFS cap due to cosmetic counters; only 5 rigid invariant shapes | Exact SSA-dataflow **COI invariant slicing** + static discharge + **general `inv <name> expr <bool_expr>`** + **provable `dead_tx` detection** (`ultra-check`) | **16/16** real apps prove `exhaustive:true`; arbitrary conservation/cross-table laws & unreachable transitions verified automatically |
| Only 14.5% of `io` routines compiled natively; standalone binaries carried 6.7 MB JIT & 34 ms startup | **100% native Cranelift `io`** (`IoHostVtable`) + **True AOT Mach-O/ELF compiler** (`cranelift-object` + `cc -O3`) | **623/623 (100%)** native; standalone binaries shrink **80×** (`6.7 MB → 70 KB`–`231 KB`), startup **9× faster** (`34 ms → 3.8 ms`), **`ultragrep` beats `ripgrep`** on 50 MB `-F -c` (`6.58 ms` vs `11.95 ms`), `-F -i -c` (`6.41 ms` vs `17.16 ms`), `-E -c` (`6.28 ms` vs `12.16 ms`), & tree `-r -F -l` (`8.15 ms` vs `12.18 ms`) |
| 2,981 `io_call`/`step`/`call` prefixes, giant `if`/`elif` & `sel` chains, verbose boilerplate | **Unified direct calls**, **`const NAME = [...]`** `.rodata` tables, **infix ops** + `+=`/`-=`/`*=`, **`match ... end`** (`a \| b =>`, `_ =>`), **`for`**, and `;` | Bit-identical BLAKE3 SSA hashes; `ultrawc/cli.ultra` shrank **51%** (`321 → 156` lines) |
| 1,418 raw `ptr_*`/`buf_*` ops with error-prone manual byte offsets & `c_malloc`/`c_free` | First-class **typed `struct`** layouts (`alloc`, `st.field`, `sizeof`, `offsetof`) + **bounds-checked typed `array`** (`array u8\|i32\|i64`, `a[i]`, `arr_len`, `xs:T[]`) + **provable loop BCE** (`for i 0 (arr_len a)` → zero-branch single-instruction `ldr`/`str`) | Zero manual offsets, zero raw `malloc`/`free`, safe out-of-bounds semantics + zero-overhead verified inner loops |
| 2,115 lines of hand-rolled string builders, open-addressing hash tables, and `c_memcpy`/`c_memset`; 316 boilerplate macOS `ext` declarations | **Safe auto-growing `bytes`**, **dense O(1) native `map`** with O(1) indexed iteration (`map_key_ptr/len`, `map_val_*`), **portable zero-`extern` I/O & clock** (`io_write`, `io_read`, `file_read`, `file_write`, `clock_ns`, `sleep_us`), `mem_copy`/`mem_set`/`mem_hash` | **9.04 M ops/sec** (`map` + `bytes` in 70 KB AOT), `ultrawc` drops 8/9 C `ext`s (`fopen`/`fread`/`fclose`/`read`/`write`/`malloc`/`free`/`strlen`), zero leaks & zero UB |
| 12 hand-rolled `itoa`s, byte-by-byte scans, UTF-8 & delimiter/token scanners | **SIMD byte-stream algebra**: `mem_eq`, `mem_cmp`, `mem_find` (`memmem`), `mem_find_u8` (`memchr`), `mem_count_u8` (NEON 64B/iter), `mem_count_class`, `mem_count_runs`, & **`mem_find_class`** (ARM64 NEON `vqtbl4q_u8` + `ctz` + short-run probe & 4-entry LUT cache), `fmt_i64`, `parse_i64` | On 50 MB vs Apple `/usr/bin/wc`: **`-l`** `7.32 ms` vs `68.17 ms` (**9.3×**), **`-lwc`** `9.57 ms` vs `99.71 ms` (**10.4×**), **`-m`** `16.13 ms` vs `263.95 ms` (**16.4×**), **`-L`** `23.91 ms` vs `67.37 ms` (**2.8×**); **`mem_find_class`** **6.91 GB/s** on 500 MB + **80× faster** on short parser tokens |
| Building a full drop-in `jq` clone exposed missing growable `Vec<i64>`, out-of-line collection calls, and frame-reclamation use-after-free in struct initializers | **Safe auto-growing `vec`** (`vec_new/push/pop/get/set/len/ptr/clear/trunc/sort`, first-class `v[i]`/`v[i] = x` & `v:vec` params), **inline Cranelift AOT fast paths** for `vec`/`bytes`, **provable `vec` loop BCE**, & **static interprocedural escape analysis** (`io_allocs_may_escape`) | **`examples/ultrajq`** (`ext:1`, zero `malloc`/`free`, **71/71 byte-for-byte vs `jq-1.8.2`**) beats C `jq-1.8.2` by **2.20×–4.43×** on 5.88 MB JSON (`39.95 ms` vs `105.59 ms` length; `63.81 ms` vs `279.24 ms` `-c .`) |
| 384 manual string-length counts (`mem_eq p "foo" 3`), eager `sel` pitfalls, and building drop-in POSIX `sort` (`-r/-n/-u/-f/-b/-k/-t/-c/-o`) | **Short-circuiting `str_eq ptr len "lit"`**, auto-length `"lit"` in `mem_cmp`/`mem_cmp_ci`/`mem_find`, **short-circuiting inline `if ... then ... elif ... else ... end`** expressions, **`mem_cmp_ci`**, O(1) **`vec_trunc`**, & native O(N log N) **`vec_sort`** | **`examples/ultrasort`** (189 KB AOT, `ext:1`, **40/40 byte-for-byte vs `LC_ALL=C /usr/bin/sort`**) beats `/usr/bin/sort` on 500k lines lex (**1.14×**), `-r` (**1.16×**), `-f` (**1.45×**), & 250k `-n` (**3.00×**, `41.17 ms` vs `123.36 ms`) |
| Multi-model blind evals (Haiku 5.5, DeepSeek v4.1, GLM 5.3, Gemini 3.5) + building `ultradb` & `ultracsv` showed 65% of CLI code was hand-rolled map-key sorts, 18-line 256-entry LUT grids, and an 11.6 KB spec | **Built-in O(N log N) `map_sort m [mode]`** (`0`=key asc, `1`=key desc, `2`=val asc, `3`=val desc), **1-line NEON `lut NAME = [a..b, '\n']` / `~[...]`** (bit-identical BLAKE3 hash!), **`const` char literals**, unary **`-(expr)`**, **`v:vec = expr`**, & **1.75× tighter `ultra spec`** | **Haiku 5.5 (8/8 = 100% blind A/B):** code shrank **1.94×** (`3,796 B` vs C `9,964 B` = **2.62× smaller than C!**), total tokens **-56.5%** (`1.05M → 458k`), `word_freq_cli` **9.16× fewer tokens** (`521k → 56.9k`), **5.85× faster than `clang -O2`**; **DeepSeek v4.1 (8/8 = 100%):** **3.19× smaller code than C** (`3,806 B` vs `12,123 B`, `life` beats C on total tokens 2.0×!), **4.89× faster than C**; **`examples/ultradb`** shrank 135 lines to 123 KB (**3.03M ops/sec, 8.6×–8.8× faster than `sqlite3`**); **`examples/ultracsv`** shrank 75 lines (**7.8×–20.6× faster than Python `csv`**) |
| Gemini 3.5 Flash Lite hit an AOT compiler panic (`aot.rs:1783`) after writing `return` in `io` (116 turns / 5.18M tokens) because `io` lacked `return`/`continue` and `ultra-check` didn't validate undefined `io` variables | **First-class early `return [expr]` & loop `continue` in `io`** (escape-analyzed unified epilogue in AOT/JIT/HostJIT/VM), **compile-time undefined-variable & loop-control checker** (`ultra-check`), **zero-panic AOT `eval_arg`**, & explicit `arg_ptr 0` spec note | **Gemini 3.5 `word_freq_cli`:** flipped `FAIL 0/4` → **`PASS 4/4`** with **43.4× fewer total tokens** (`5.18M → 119k`), **8.3× fewer turns** (`116 → 14`), **4.23× smaller code than C** (`1,176 B` vs `4,979 B`), & **fewer output tokens than C11** (`1,785` vs `1,951`)! |
| All 5 modern drop-in CLIs (`ultrawc`, `ultrajq`, `ultrasort`, `ultradb`, `ultracsv`) still needed macOS `libSystem.B.dylib` solely for `ext c_exit = exit`; `tx` `guard` rejected prefix/unary expressions (`guard !has`, `guard tbl_has ...`) | **Built-in portable `exit <code>`** across IR/JIT/VM/AOT + **unified `tx` `guard <any_expr>` & attached `!x`/`-x` unary desugaring** (bit-identical BLAKE3 hashes!) | **All 5 modern drop-in apps (`ultrawc`, `ultrajq`, `ultrasort`, `ultradb`, `ultracsv`) drop to `ext:0`** (zero C `extern`s, 100% portable macOS+Linux AOT, **258/258** byte-for-byte differential tests passing); Haiku `escrow_ledger` drops **-28.2% total tokens** & **31% fewer lines** (`29L → 20L`, tying C!) |
| Every CLI duplicated 15-line `write_all` & `read_all_stdin` loops; `ultradb` had to rewrite the full WAL on single `put`/`del`; hash aggregation did 2 probes (`map_get_i64` + `map_set_i64`) | **Short-write-proof `io_write`** (EINTR + full-slice loop), **`io_read_all fd`**, **O(1) `file_append`**, & **single-probe `map_add_i64 m kp kl delta`** across IR/JIT/VM/AOT | **`examples/ultradb`** drops `write_all`/`read_all_stdin` + upgrades `put`/`del`/`batch` to O(1) WAL append (**3.06M ops/sec**, 31/31 E2E); Haiku `word_freq_cli` hits **`40L / 849B` (2.23× < C)**, **45.7k totalTok** (**11.4× ↓ vs v0.11**), **5 turns**! |
| AOT `UltraMap` did 2 `malloc()`/`free()` calls per key/value, byte-by-byte FNV-1a hashing, per-digit `% 10` formatting, and C calls for every `map_len`/`map_key_*`/`map_val_*` iteration | **64 KB bump-slab `UltraMap` + 64B cache-line `UltraMapEntry` (`idx << 6`)**, **8B word-at-a-time hash** (bit-identical JIT+AOT), **2-digit LUT `DIGITS200` `fmt_i64`/`bytes_push_i64`**, & **inlined Cranelift AOT `map_len`/`map_key_*`/`map_val_*`** | Zero source changes to apps: **`examples/ultradb`** jumps **3.06M → 3.56M ops/sec** (`14.04 ms` for 50k ops, **10.90× faster than `sqlite3` CLI**, replay `-10.3%`, 31/31 E2E); **`ultracsv`** **21.06×** (51/51), **`ultrajq`** **2.23×–4.46×** (71/71)! |
| Every line/delimited CLI duplicated an error-prone 18-line `while pos < n { mem_find_u8 ... }` scanner; `continue` inside `while <expr>` read a stale bottom-updated loop flag | **Zero-allocation SIMD `for_lines` & `for_split` loops** (`io_parser.rs` canonical desugaring, zero new IR ops) + **sound top-of-loop `while <expr>` `continue` fix** | **`examples/ultradb`** batch engine drops manual cursor boilerplate (**31/31 E2E**, **10.16× vs `sqlite3`**); Haiku 5.5 `csv_sum_cli` cuts total tokens **-51.5% (`107.9k → 52.3k`, 2.06× ↓)**, turns **`8 → 5`**, **3.61× smaller code than C** (`882B` vs `3,183B`)! |
| Directory traversal & metadata required fragile OS-specific `struct dirent`/`struct stat` offsets via C `extern`s; single-line `if cond; stmt; end` threw off top-level `io` depth splitting | **Portable zero-`extern` `dir_list`, `path_stat` (`lstat`, symlink-loop-safe), & `env_get`** across IR/JIT/VM/AOT + **quote-aware `;` depth tracking** in `parser.rs` | Built **App #21 `examples/ultrafind`** (`ext:0`, 139 KB AOT, `exhaustive:true` 5 states): full recursive `find` + globs (`*`/`?`/`[a-z]`/`[!a-z]`), `-type`, `-name`/`-iname`, `-maxdepth`/`-mindepth`, `-size`, `-empty`, `-count`/`-du` — **27/27 byte-for-byte vs `/usr/bin/find`** (~18 ms on 5,000 files)! |
| Every `tx` & `inv expr` forced explicit `reg_get r`/`reg_set r v` boilerplate — causing `unknown ref` retries on state machines and inflating token count | **Direct register reads/writes (`r = expr`, `r +=|-=|*= expr`) & `;` multi-stmt in `tx` + `inv expr`** (canonical desugaring to identical `RegGet`/`RegSet`, **bit-identical BLAKE3 hashes!**) | `examples/ultrafind/schema.ultra` hashes **bit-identically (`e663df64`)**; blind Haiku 5.5 `escrow_ledger` drops to **`17L / 417B` (1.53× smaller than C11's `20L / 639B`)** with full exhaustive conservation proof! |
| AOT still made C calls for `bytes_clear`, `vec_clear`, and small fixed-width `mem_eq`/`str_eq` (`1,2,4,8B`), and checked `is_mmap` before the hot capacity guard in `__ultra_bytes_grow` | **Inlined Cranelift AOT `bytes_clear`, `vec_clear`, constant-width `mem_eq` (1/2/4/8B single load+cmp), & branch-predicted `__ultra_bytes_grow`** | `ultradb` **3.56M ops/s (10.57× vs `sqlite3`)**, `ultrafind` **0.77×–0.78× `/usr/bin/find`** (27/27); full 8-task Haiku 5.5 blind eval: **3.95× smaller code than C11** (`136L/2,996B` vs `375L/11,828B`), `csv_sum_cli` **`26L/606B` (8.88× < C, 2.01× fewer output tokens than C, faster wall time than C!)**, `word_freq_cli` **14.5× fewer total tokens than v0.11**! |
| AOT `ultra build` recompiled the entire 1,200-line C runtime from scratch (~400 ms); POSIX regexes needed fragile macOS-only `regex_t`/`regmatch_t` ABI offsets via `extern`; `shift1` direction wasn't noted in `spec.rs` | **Content-addressed cached `rt_<hash>.o` AOT runtime** + **portable zero-`extern` `re_compile`/`re_match`/`re_find`** (frame-reclaimed `regfree`, packed `(start<<32)\|mlen`) + **`shift1` exclusive-scan note in `spec.rs`** | Warm AOT `ultra build` drops **2.3×–3.7× (`383–420 ms → 103–148 ms`)** across `ultrafind`/`ultracsv`/`ultrajq`/`ultradb`; blind Haiku 5.5 `kadane` flips **`FAIL 12/15 → PASS 15/15` in 3 turns (`5L / 118B` = 4.88× < C)**; JIT+AOT+`pull` regex e2e verified! |
| Multi-token prefix negation (`guard !tbl_has clients cid`) failed to parse inside `tx`/`inv expr` without explicit parens | **Multi-token unary `!`/`not`/`-` lowering in `expand_infix_tokens`** (bit-identical BLAKE3 hashes!) + **App #22 `examples/ultrased`** (`ext:0`, 140 KB AOT built in 112 ms, `exhaustive:true` 5 states) | Blind Haiku 5.5 `irc_room` drops **-38.7% total tokens (`275.9k → 169.1k`)** & **-35.3% turns (`17 → 11`)**; **`examples/ultrased`** passes **30/30 byte-for-byte vs `/usr/bin/sed`**! |
| POSIX `regexec()` re-initialized NFA state on every call for pure literals (`/row_123/`, `s/alice/bob/`) and char-class runs (`[0-9]+`); C eval timing included ASan overhead | **`UltraRegex` SIMD literal (`memmem`) & 256B bitmap `[...]+` fast paths** (JIT+AOT parity) + **objective compiled-binary eval** (clean `clang -O2` timing + ASan safety check + 6 adversarial CLI cases + `(aot \|` gate) | **`examples/ultrased`** jumps **17.4×** on `sub_ere_num` (**`7.64×` faster than `/usr/bin/sed`**), **`6.68×`** on `filter_quiet`, **`2.72×`** on `sub_literal`, **`2.24×`** on `delete_range` (30/30 byte-for-byte); objective Haiku 5.5 CLI eval: **beats clean `clang -O2` on EVERY metric** on `csv_sum_cli` (**6.79× smaller code**, **2.79× fewer output tokens**, **22.7% fewer total tokens incl. spec**, **3.3× faster wall time**, **faster binary execution `299.3 ms` vs `312.9 ms`**)! |
| `dir_list` discarded `readdir()` `d_type`, forcing 5,000+ redundant `lstat()` syscalls in recursive directory walkers (`examples/ultrafind`: 18–19 ms = 0.7× `/usr/bin/find`) | **Zero-`lstat` portable `dir_list_typed "p"\|ptr len`** (`f\|d\|l\|?\tname\n` from kernel `d_type`, with automatic `?` fallback to `path_stat`) across IR/checker/VM/JIT/AOT | **`examples/ultrafind`** (`ext:0`, 140 KB AOT, 27/27 byte-for-byte vs `/usr/bin/find`) drops **19.7 ms → 6.66 ms (`1.88×` faster)** on `all_entries` and **17.8 ms → 6.80 ms (`2.00×` faster than `/usr/bin/find`)** on `-type f -name *.ultra` — **all 7/7 `ext:0` drop-in CLIs now beat system C/Python/SQLite**! |
| Dynamic slice equality forced verbose `l1 == l2 && mem_eq p1 p2 l1` boilerplate, and writing/appending `bytes` handles required repeating `(bytes_ptr b) (bytes_len b)` at every `bytes_push`/`io_write` call | **3 zero-new-IR canonical shorthands** (`str_eq p1 l1 p2 l2`, `bytes_push dst src_bytes`, `io_write fd src_bytes` — bit-identical BLAKE3 hashes!) + **App #23 `examples/ultraawk`** (`ext:0`, 706 KB AOT, `exhaustive:true` 17 states) | **`examples/ultraawk`** passes **50/50 byte-for-byte vs `/usr/bin/awk`** and runs **11.82×–14.09× faster** across all 4 100k-line (4.97 MB) benchmarks (`field_proj` **12.87×**, `sum_col` **13.29×**, `group_by` **11.82×**, `regex_filt` **14.09×**) — **all 8/8 `ext:0` drop-in CLIs now beat system C/Python/SQLite** (`23/23` apps `exhaustive:true`)! |
| Passing `bytes` handles to FS/env/regex ops still forced `(bytes_ptr b) (bytes_len b)` pairs, and `examples/ultragrep` remained the last drop-in CLI carrying legacy macOS C `extern`s (`ext:24`, 1,802-line `cli.ultra`) | **Uniform zero-new-IR `bytes`-handle polymorphism** across all 10 FS/env/regex ops (`file_read`, `file_write`, `file_append`, `dir_list`, `dir_list_typed`, `path_stat`, `env_get`, `re_compile`, `re_match`, `re_find` — bit-identical BLAKE3 hashes!) + **`examples/ultragrep` upgraded `ext:24 → ext:0`** (284 KB AOT, obsolete `cli.ultra` deleted, `9 states exhaustive:true`) | **All 9/9 drop-in CLIs now `ext:0`** (`ultracsv`, `ultradb`, `ultrafind`, `ultragrep`, `ultrajq`, `ultrased`, `ultrasort`, `ultrawc`, `ultraawk`) & `23/23` apps `exhaustive:true`; **`examples/ultragrep`** passes **125/125 byte-for-byte vs `/usr/bin/grep`**, running **5.50×–40.16× faster than `/usr/bin/grep`** (`-Fi` **40.16×** = `0.94× rg`, `re_prefilter` **14.00×** = **1.09× faster than `rg`**, `re_grouped_alt` **12.79×**, `-Fc` **12.29×**, `-F` **11.86×**, `-Fn` **11.57×**, `-r` **5.77×** = `0.95× rg`, `-rl` **5.50×** = `0.90× rg`)! |
| Top-level ERE literal alternations (`A\|B\|C`) and case-insensitive regex literals (`-i`) still fell back to POSIX `regexec()`, leaving `ultragrep` `re_alt_lines (-E)` at `443.97 ms` | **NEON-accelerated `UltraRegex` `LiteralIcase` & ERE `MultiLit` (`A\|B\|C`)** with POSIX leftmost-longest semantics (100% JIT+AOT parity) + whole-buffer `re_find` fast path in `examples/ultragrep` + **App #24 `examples/ultradiff`** (`ext:0`, 348 KB AOT, Myers O(ND) diff with `-u`/`-U`/`-c`/`-q`/`-s`/`-i`/`-b`/`-w`/`-B`, `9 states exhaustive:true`) | **`examples/ultragrep` `re_alt_lines (-E)` drops `443.97 ms → 11.60 ms` (38.3× faster with zero app changes) → `8.58 ms` (51.7× faster vs v0.26, `47.78×` faster than `/usr/bin/grep`, & `1.17×` faster than `rg`!)** (125/125 byte-for-byte); **`examples/ultradiff`** passes **82/82 byte-for-byte vs `/usr/bin/diff`** and runs **`2.61×–9.68×` faster** on 50k lines (`10% edits -u`: `10.12 ms` vs `97.98 ms`) — **all 10/10 drop-in CLIs now `ext:0`** & **24/24 apps `exhaustive:true`**! |
| Building network servers/clients still required fragile OS-specific `struct sockaddr_in` byte-packing and macOS C `extern`s (`socket`/`setsockopt`/`bind`/`listen`/`accept`/`connect`/`close`) | **Portable zero-`extern` TCP builtins** (`tcp_listen`, `tcp_port`, `tcp_accept`, `tcp_connect`, `io_close` with `SO_REUSEADDR`, `TCP_NODELAY`, `SIGPIPE` ignore, & `bytes`-handle polymorphism) across IR/checker/VM/JIT/AOT + **App #25 `examples/ultrahttp`** (`ext:0`, 159 KB AOT, HTTP/1.1 static file + in-memory KV API server with keep-alive, pipelining, MIME detection, path-traversal `403`, `/health`, `18 states exhaustive:true`) | **`examples/ultrahttp`** passes **22/22 E2E TCP/HTTP/1.1 tests** with **zero C `extern`s (`ext:0`)** and beats `python3 -m http.server --protocol HTTP/1.1` on static GET (`2,247 B`): **`17,103 req/s` vs `8,409 req/s` (`2.03×` faster)** over 2,000 keep-alive reqs & **`9,115 req/s` vs `4,716 req/s` (`1.93×` faster)** over 500 fresh-conn reqs — **all 25/25 apps `exhaustive:true`**! |
| Blind v0.27 Haiku 5.5 state-machine evals tripped on `tx` return semantics (`emit` vs `return_val`, causing `irc_room` `FAIL 1/10`) and opaque `--repl` JSON error messages (`escrow_ledger` 7 turns) | **Zero-new-IR `tx return <expr>` desugaring** (bit-identical BLAKE3 hash) + **self-documenting `--repl` JSON schema error hint** + clearer `tx` `return_val`/`emit` docs in `ultra spec` + **App #26 `examples/ultraredis`** (`ext:0`, 343 KB AOT, drop-in RESP2 Redis server with pipelining, TTL, strings/counters/hashes/lists, glob `KEYS`, crash-resilient AOF, `31 states exhaustive:true`) | **Blind Haiku 5.5 state-machine eval:** **`irc_room`** flips **`FAIL 1/10 → PASS 10/10`** (`12 → 10` turns, OutTok `4,556 → 3,195` **-29.9%**, TotalTok `146.6k → 138.9k`, `34L / 828B` = **2.28× smaller than C11**); **`escrow_ledger`** **`PASS 6/6`** drops **`7 → 3` turns (-57.1%, tying C11!)** & TotalTok **`68.1k → 29.1k` (-57.3%, 2.34× ↓)** (`20L / 398B` = **1.61× < C11**); **`examples/ultraredis`** passes **34/34 E2E TCP RESP2 tests** (incl. `SIGKILL` AOF recovery) at **1.47M–2.12M ops/s pipelined** (`SET` 1.75M, `GET` 2.12M, `INCR` 1.47M ops/s over loopback TCP) — **all 26/26 apps `exhaustive:true`**! |
| Pure `ext:0` TCP servers could only handle one connection at a time without OS-specific `poll`/`fcntl` C `extern`s, blocking behind slow/idle clients | **Portable zero-`extern` event-loop multiplexing** (`io_poll fds_vec ready_vec timeout_ms`, `io_set_nonblock fd 0\|1`, `EAGAIN → -2` in `io_read` & `tcp_accept`) across IR/checker/VM/JIT/AOT + **`examples/ultrahttp` upgraded to true concurrent multi-client `io_poll` event loop** (`ext:0`, 176 KB AOT, `1,038 states exhaustive:true`) + **App #27 `examples/ultratar`** (`ext:0`, 225 KB AOT, POSIX USTAR `-c`/`-t`/`-x`/`-f`/`-v`/`-C` archiver, `19 states exhaustive:true`) | **`examples/ultrahttp`** passes **24/24 E2E TCP/HTTP/1.1 tests** (proving slowloris/idle-client non-blocking: 8 concurrent threads execute 80/80 reqs immediately while a partial request stays open, then completes `200 OK`; plus 8-thread concurrent KV CRUD isolation) and hits **`31,287 req/s`** (`63.9 ms`) vs `python3 -m http.server` `6,366 req/s` (`314.1 ms`) = **`4.91×` faster** on 8-thread concurrent 2,000 keep-alive GETs (single-conn keep-alive `16,889 req/s` = `2.00×`, fresh-conn `7,467 req/s` = `1.62×`); **`examples/ultratar`** passes **49/49 bidirectional interop tests vs `/usr/bin/tar`** and runs **`2.31×` faster on list `-tf`** (`5.77 ms` vs `13.33 ms`) & **`1.56×` faster on extract `-xf`** (`266.98 ms` vs `417.27 ms`) on 2,000 files (9.75 MB) — **all 27/27 apps `exhaustive:true`**! |
| Pure `ext:0` apps lacked directory creation, path removal, and atomic rename (blocking nested `ultratar -xf` extraction); `<64 KB` `file_read` triggered a wasted `realloc` + extra EOF `read()` syscall; `examples/ultraredis` remained single-client | **Portable zero-`extern` POSIX FS builtins** (`dir_create`, `path_remove`, `path_rename` with `bytes`-handle polymorphism) + **small-file `file_read` optimization** (stack path buffer + exact `fstat` read with zero wasted `realloc` & zero extra EOF `read()` syscall) across IR/checker/VM/JIT/AOT + **full nested-tree `examples/ultratar` extraction** (`dir_create` for `'5'` dirs & auto-parent creation for implicit nested files with `last_dir` cache) + **concurrent multi-client `io_poll` `examples/ultraredis`** (`ext:0`, 360 KB AOT, `1,561 states exhaustive:true`) | **`examples/ultratar`** (`ext:0`, 225 KB AOT, `19 states exhaustive:true`) passes **55/55 bidirectional interop tests vs `/usr/bin/tar`** (full nested directory trees, empty dirs, implicit nested paths, USTAR >100B prefix extract, & dir path-traversal rejection) and runs 2,000-file (9.75 MB) **`list -tf` `2.24×` faster** (`6.25 ms` vs `13.98 ms`), **`extract -xf` `1.40×` faster** (`356.72 ms` vs `497.78 ms`), & **`create -cf` `317.39 ms` vs `266.92 ms`** (`0.84×` wall; `0.06 s` vs `0.24 s` CPU); **`examples/ultraredis`** passes **36/36 E2E TCP RESP2 tests** (incl. 8-thread concurrent non-blocking partial-frame & swap-remove compaction) at **1.36M–1.84M ops/s single-client** (`SET` 1.84M, `GET` 1.75M, `INCR` 1.36M) & **1.52M–1.66M ops/s 8-thread concurrent pipelined** (peak `1.98M ops/s` concurrent `GET`) — **55/55 Cargo tests, 0 clippy warnings, all 27/27 apps `exhaustive:true`**! |
| Pure `ext:0` apps lacked fast cryptographic/integrity checksums (SHA-256 & IEEE 802.3 CRC-32) without C `extern`s or slow scalar loops, and real-world multi-upstream HTTP/1.1 reverse-proxy load balancing had not been stress-tested on `io_poll` | **Portable hardware-accelerated `mem_crc32` & `mem_sha256`** (ARM64 `__ARM_FEATURE_CRC32`/`__ARM_FEATURE_SHA2` with portable slice-by-8/scalar fallbacks & `bytes`-handle polymorphism) across IR/checker/VM/JIT/AOT + **App #28 `examples/ultraproxy`** (`ext:0`, 275 KB AOT, concurrent `io_poll` HTTP/1.1 reverse proxy & round-robin load balancer with automatic failover, `4,148 states exhaustive:true`) + **App #29 `examples/ultrashasum`** (`ext:0`, 159 KB AOT, drop-in `shasum -a 256`/`sha256sum` + `--crc32`/`--hex`/`-c`/`-r`/`-q`, `25 states exhaustive:true`) | **`examples/ultraproxy`** passes **27/27 E2E TCP/HTTP/1.1 tests** (round-robin, keep-alive, pipelining, chunked/close-delimited/204 framing, slowloris non-blocking, failover & `502` all-down) at **`18.8k–22.7k req/s`** across 8 concurrent threads (`22,693 req/s`, `352.5 ms` for 8,000 proxied reqs, `0.348 ms` avg latency); **`examples/ultrashasum`** passes **30/30 differential tests** byte-for-byte vs `/usr/bin/shasum -a 256` & `zlib.crc32` and hashes 100 MiB SHA-256 in **`72.64 ms` (`1,376.7 MiB/s`) = `4.30×` faster than `/usr/bin/shasum -a 256`** (`312.37 ms` / `320.1 MiB/s`) & **`1.02×` faster than `openssl dgst -sha256`** (`74.33 ms` / `1,345.4 MiB/s`), plus 100 MiB **`--crc32` in `24.21 ms` (`4,129.9 MiB/s`)** — **56/56 Cargo tests, 0 clippy warnings, all 29/29 apps `exhaustive:true`**! |
| Pure `ext:0` apps lacked portable RFC 1951/1950/1952 compression/decompression without C `extern`s, blocking compressed object stores (VCS) and drop-in archive/compression utilities | **Portable zero-new-crate `mem_compress` & `mem_decompress`** (RFC 1951 raw DEFLATE `mode=0`, RFC 1950 zlib `mode=1`, RFC 1952 gzip `mode=2` default, levels `1..9` in bits `4..8`, multi-member gzip, `bytes`-handle polymorphism) across IR/checker/VM/JIT/AOT + **App #30 `examples/ultragit`** (`ext:0`, 548 KB AOT, content-addressed SHA-256 Git VCS with `init`/`hash-object`/`cat-file`/`add`/`status`/`commit`/`log`/`diff`/`branch`/`checkout`/`tag`/`rev-parse`/`fsck`, `51 states exhaustive:true`) + **App #31 `examples/ultragzip`** (`ext:0`, 159 KB AOT, drop-in `gzip`/`gunzip`/`zcat` with `-d`/`-c`/`-k`/`-f`/`-t`/`-l`/`-1..-9`/`--fast`/`--best`/`--zlib`/`--raw`, `19 states exhaustive:true`) | **`examples/ultragit`** passes **42/42 E2E VCS tests** and runs a full 1,000-file (~5 MB) repo workflow **`4.54×` faster than `/usr/bin/git`** (`297.18 ms` vs `1,348.41 ms` total: `init` **33.23×**, `add .` **4.33×**, `commit` **22.08×**, `status` **2.26×**, `checkout (2x)` **2.25×**); **`examples/ultragzip`** passes **35/35 bidirectional interop & differential tests** vs `/usr/bin/gzip` & Python `zlib` (exact SHA-256 roundtrip parity on 50 MiB text: compress `-1` **`212.33 ms` / `235.5 MiB/s` (`0.99×`)**, compress `-6` **`504.89 ms` / `99.0 MiB/s` (`0.97×`)**, decompress `-d` **`42.34 ms` / `1,180.8 MiB/s` (`0.87×`)** vs `/usr/bin/gzip`) — **57/57 Cargo tests, 0 clippy warnings, all 31/31 apps `exhaustive:true`**! |

## Architecture

- `crates/ultra-ir` — Flat SSA IR, parser, canonical formatter, BLAKE3 hashing, binary codec
- `crates/ultra-check` — Interval/shape typechecker and bounded explicit-state BFS model checker
- `crates/ultra-jit` — Cranelift native JIT for scalar/array/SIMD `fn`s and `io` routines
- `crates/ultra-rt` — Bounded state arena, C FFI, slot-indexed `io` VM, Unix-socket live hotswap/rollback
- `crates/ultra-cli` — `ultra` CLI (`spec`, `check`, `run`, `build`, `inspect`, `swap`, `rollback`, `pull`)
- `eval/` — Double-blinded `ultralang` vs. C eval harness and recorded JSON results
- `docs/rfds/` — Design records ([RFD0001](docs/rfds/RFD0001-ultralang-architecture.md), [RFD0002](docs/rfds/RFD0002-harness-wake-inbox.md))

## Examples

### Live-Evolved Interactive Games & Creative Apps (SDL2 + Synth Audio)
- `examples/galaga` — 3-agent live-evolved SDL2 arcade shooter with homing plasma missiles, synthesized SFX, and chiptune
- `examples/doomlike` — *ULTRA // BELOW* raycasting FPS in `.ultra` + SDL2
- `examples/tetris` — Live-swappable SDL2 Tetris with SRS wall-kicks, ghost piece, hold, 7-bag, and synthesized SFX (`test_tetris.sh`)
- `examples/snake` — Live-swappable Neon Snake with wrap/wall modes, speed progression, and SFX (`test_snake.sh`)
- `examples/breakout` — Live-swappable Neon Breakout with multiball, powerups, and brick waves (`test_breakout.sh`)
- `examples/life_studio` — Live-swappable 80×60 Cranelift-JIT cellular automata studio (Conway, HighLife, Brian's Brain, Day & Night, mouse painting; `test_life.sh`)
- `examples/asteroids` — Live-swappable SDL2 vector-wireframe Asteroids with 32-step fixed-point trig, rock splitting, and hyperspace (`test_asteroids.sh`)
- `examples/synth_seq` — Live-swappable 16-step polyphonic chiptune drum machine & synthesizer sequencer with live waveform oscilloscope (`test_synth.sh`)

### Drop-In Unix CLIs & Network Services (Standalone Binaries + Formal Invariants)
- `examples/harness` — 4-agent live-swappable CLI coding harness with HTTP tool loop and wake-inbox handoffs
- `examples/redis` — Drop-in RESP2 Redis server (Strings, Lists, Hashes, Sets, multi-DB `SELECT`, ms TTL, globs, `WRONGTYPE`, 32-client `poll` + pipelining, `--port`/`--bind`; `test_redis.py`)
- `examples/ultragrep` — 100% drop-in POSIX/GNU `grep` standalone AOT binary (284 KB, **`ext:0`**, zero `malloc`/`free`, `9 states exhaustive:true`: BRE/ERE + SIMD literal prefilter & `-F`/`-Fi`, `dir_list_typed` recursive walk, exit `0`/`1`/`2`; **125/125 differential tests byte-for-byte vs `/usr/bin/grep`**, **5.50×–40.16× faster** than `/usr/bin/grep` and **1.09× faster than `rg`** on `re_prefilter`; `test_ultragrep.py`)
- `examples/ultrawc` — 100% drop-in POSIX/macOS `wc` standalone AOT binary (106 KB, **`ext:0`**, zero `malloc`/`free`, NEON SIMD byte-stream algebra + bounds-checked `array` + typed `struct` + `match` + portable `file_read`/`io_write`/`exit`, `-l/-w/-c/-m/-L`, stdin/multi-file totals; 65 differential tests byte-for-byte vs `/usr/bin/wc`, **10.4× faster** on `-lwc` & **16.4× faster** on `-m`; `test_ultrawc.py`)
- `examples/ultrajq` — 100% drop-in `jq` standalone AOT binary (457 KB, **`ext:0`**, zero `malloc`/`free`: 1-line NEON `lut` RFC 8259 JSON parser, recursive-descent filter compiler + stream evaluator supporting pipes/commas/slices/constructors/conditionals/25+ builtins, `-r/-c/-S/-e/-n/-s/-j`; **71/71 differential tests byte-for-byte vs `jq-1.8.2`**, **2.26×–4.68× faster** than C `jq-1.8.2` on 50,000-object JSON; `test_ultrajq.py`)
- `examples/ultrasort` — 100% drop-in POSIX `sort` standalone AOT binary (189 KB, **`ext:0`**, zero `malloc`/`free`: `-r/-n/-u/-f/-b/-k/-t/-c/-o`, multi-file zero-copy `mmap` + stdin, recursive 4-byte prefix `vec_sort` + O(N) numeric pre-key `vec_sort`; **40/40 differential tests byte-for-byte vs `LC_ALL=C /usr/bin/sort`**, **1.12×–3.08× faster** on 250k–500k lines; `test_ultrasort.py`)
- `examples/ultradb` — Crash-safe persistent WAL KV database standalone AOT binary (123 KB, **`ext:0`**, zero `malloc`/`free`: CRC32/FNV checksummed append-only WAL, torn-tail recovery, `put`/`get`/`del`/`scan [prefix]` via `map_sort`/`compact`/`stats`/`batch`, 4 exhaustively proven BFS invariants across 45 states; **31/31 E2E crash-recovery tests**, **2.6M–3.0M ops/sec** = **7.3×–8.8× faster than `sqlite3` CLI**; `test_ultradb.py`)
- `examples/ultracsv` — Full RFC 4180 CSV toolkit standalone AOT binary (240 KB, **`ext:0`**, zero `malloc`/`free`, 1-line NEON `lut`s: `count`/`headers`/`select`/`filter`/`stats`/`to-json`, quoted fields/embedded newlines/`""` escapes; **51/51 differential tests byte-for-byte vs Python `csv`/`json`**, **7.89×–21.00× faster** on 200k-row / 13.4 MB CSV; `test_ultracsv.py`)
- `examples/http_server` — Drop-in HTTP/1.1 static + REST server with Keep-Alive, `/health`, and Prometheus `/metrics` (`test_http.py`)
- `examples/chat_server` — Drop-in RFC 1459/2812 IRC server (`--port 6667`, 32 concurrent clients, proving RFD0001's 8 `no_ghost_member` / `unreg_no_channels` invariants live; `test_irc.py`)
- `examples/task_queue` — 32-client TCP job queue proving 10 relational invariants (`no_dangling`, `col_implies_no_rel`, `count_eq`; `test_tq.py`)
- `examples/rate_limiter` — Live-swappable HTTP/1.1 token-bucket rate-limiter sidecar (`POST /check`, `PUT/DELETE /limits`, `429 Retry-After`, Prometheus `/metrics`, model-checked bucket invariants; `test_rl.py`)

## Quickstart & Development

Build and test through `cargo gc`:

```sh
cargo gc build --release
cargo gc test
cargo gc clippy --all-targets -- -D warnings
```

Run and live-swap examples:

```sh
# Print the compact agent specification
./target/release/ultra spec

# Typecheck + model-check + JIT-verify a project
./target/release/ultra check examples/harness
./target/release/ultra check examples/galaga
./target/release/ultra check examples/doomlike

# Run with live hotswap watching + Unix control socket
./target/release/ultra run examples/harness
./target/release/ultra run examples/doomlike

# Build a standalone native executable (or snapshot a live process)
./target/release/ultra build examples/galaga -o /tmp/galaga
./target/release/ultra build --from <pid> -o /tmp/galaga_live

# Patch a single file into a live running process (or roll back / pull source)
./target/release/ultra check --against <pid> examples/harness/repl.ultra
./target/release/ultra swap <pid> examples/harness/repl.ultra
./target/release/ultra rollback <pid>
./target/release/ultra pull <pid|/tmp/galaga> -o recovered.ultra
```
