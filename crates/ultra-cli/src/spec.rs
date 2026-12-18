//! Compact agent-oriented language specification printed by `ultra spec`.

pub const AGENT_SPEC: &str = r#"# ultralang v0.10 — Complete Agent Specification
Flat line-oriented SSA IR. Zero braces, zero parens around call args, `#` or `//` comments.
Files: single `.ultra` OR project directory containing `main.ultra` + sibling `*.ultra` (merged in sorted order).

## 1. Pure Functions (`fn`) — Total, Cranelift-JITted (0..=6 scalar args native ARM64/x86_64)
Header: `fn <name> (p0:<ty>, p1:<ty>, ...) -> <ret_ty>` (or unnamed `(<ty>, ...)`).
Types: `i64` | `b1` (0..1) | `u8` (0..255) | `lo..hi` | `[N]<iv>` | `[H,W]<iv>` (`N`/`H`/`W` const or sym).
Bindings: `x = <op> ...` (local name) or positional `@0, @1, ...`. Last line is return value (bare `x` or `0` = `id x`).
Infix operators (`+ - * / % == != < <= > >= && || & | ^ << >> !x`) AND parenthesized sub-expressions (`y = x * 2 + 1`, `guard a + b <= 100`) work across `fn`, `tx`, and `io` and desugar cleanly to flat SSA with **bit-identical BLAKE3 content hashes**!
- Scalar/broadcast ops: `id`, `add`, `sub`, `mul`, `div` (proves rhs!=0), `divz` (x/0=0), `rem`, `mod` (Euclidean), `min`, `max`, `eq`, `ne`, `lt`, `le`, `gt`, `ge`, `and`, `or`, `xor`, `shl` (0..63), `shr` (0..63), `neg`, `abs`, `not`, `sel cond t f`
- Arrays: `iota n`, `fill len v`, `len a`, `rows a`, `cols a`, `at a i def`, `at2 a r c def`, `slice a start len`, `shift1 a d fill`, `shift2 a dr dc fill`, `win_sum1 w a`, `win_sum2 kh kw a`, `rev a`, `sort a`, `keep mask a`, `where a`, `hist a bins`
- Reductions/linalg: `sum`, `sum_rows`, `sum_cols`, `prod`, `amin`, `amax`, `scan_add`, `scan_max`, `scan_min`, `dot a b`, `matmul a b`
- Total combinators: `map f a`, `zip f a b`, `fold f init a`, `scan f init a`, `gen f n`, `gen2 f h w`, `fix max_steps f init`, `call f args...`

## 2. Bounded State (`state`), Transitions (`tx`), and Invariants (`inv`)
Multiple files in a directory may declare `state <SameName>` additively (disjoint regs/tables/rels/queues merge automatically!).
```
state App
reg tick 0..1000000 0
tbl items cap 32 (kind, x, y, hp)    # named columns! (or legacy: `tbl items cap 32 cols 4`)
rel links cap 64 arity 2
queue jobs cap 16
```
Invariants (BFS model-checked at `check`/`build`/`swap`; exhaustive BFS also flags provably unreachable `dead_tx`):
- `inv <name> no_dangling <rel> <col> <tbl>`
- `inv <name> col_implies_no_rel <tbl> <idx_or_col_name> <val> <rel> <rel_col>`
- `inv <name> count_eq tbl|rel|queue <target> <reg>`
- `inv <name> reg_bound <reg> ==|!=|<|<=|>|>= <lit|reg>`
- `inv <name> count_bound tbl|rel|queue <target> ==|!=|<|<=|>|>= <lit>`
- `inv <name> expr <bool_expr>` — arbitrary read-only predicate (e.g. `inv conservation expr (reg_get a + reg_get b == 100)` or `inv cap_ok expr (tbl_count active + q_len pending <= 32)`); automatically COI-sliced & exhaustively BFS-verified!

Transactions (`tx <name> (p0:lo..hi, ...)` — atomic, clamped writes, no externs, pure scalar `call fn` faithfully evaluated during BFS model checking; inline parens like `guard (not (tbl_has t id))` and `reg_set n (tbl_count t)` work!):
- Scalar ops + `reg_get r`, `reg_set r v`, `tbl_has t id`, `tbl_get t id <idx_or_col_name>`, `tbl_put t id c0 ...`, `tbl_del t id`, `tbl_count t`, `rel_has/rel_add/rel_del r v0 ...`, `rel_del_where r col v`, `rel_count r`, `q_len/q_full/q_push/q_peek/q_pop q`, `guard cond` (aborts tx cleanly if 0; put guards BEFORE writes), `emit tag val`, `call fn args...`.

## 3. Direct C FFI (`extern`/`ext`) & Effectful Routines (`io`)
```
extern "/usr/lib/libSystem.B.dylib"
ext c_read = read (fd:i32, buf:ptr, n:i64) -> i64    # alias = C_symbol (0..=6 non-variadic args)
ext puts (s:str) -> i32                              # types: i32 u32 u8 i64 ptr str void
```
NOTE (Apple Silicon ARM64): Only declare NON-VARIADIC C symbols (use `poll`/`read`/`write`/`fopen`/`fwrite`/`fread`/`fclose`/`popen`/`pclose`/`fgets`/`system`/`puts`/`getenv`; avoid variadic `fcntl`/`printf`).
Identical `ext` declarations across files deduplicate automatically; 0-arg extern calls work in any file order.

`io <name> (p0, p1:MyStruct, xs:i64[], v:vec)` (100% Cranelift-JITted native ARM64/x86_64 with direct C FFI + AOT compilation):
- Statements: `x = <expr>` / `x += <expr>` / `x -= <expr>` / `x *= <expr>` (multi-statement lines with `;`: `a = 1; b = 2`), typed struct fields (`st = alloc MyStruct`, `st:MyStruct = ptr`, `st.field`, `st.field = v`, `st.field += 1`, `sizeof MyStruct`, `offsetof MyStruct field`), **bounds-checked typed arrays** (`a = array u8|i32|i64 <len>`, `a[i]`, `a[i] = v`, `a[i] += v`, `arr_len a` — out-of-bounds reads safely return `0`, writes are no-ops, auto-reclaimed unless returned!), **safe auto-growing `Vec<i64>`** (`v = vec_new [cap]`, first-class `v[i]`, `v[i] = x`, `v[i] += x` on locals & `v:vec` params, `vec_push v val`, `vec_set v i val`, `vec_trunc v n`, `vec_sort v`, `vec_clear v` — inlined AOT fast paths, provable loop BCE, escape-analyzed reclamation!), **safe auto-growing byte builders** (`b = bytes_new [cap]`, `bytes_push b "lit"` or `bytes_push b ptr len`, `bytes_push_u8 b ch`, `bytes_push_i64 b n`, `bytes_clear b`), **safe O(1) native hash maps** (`m = map_new`, `map_set m "k" "v"` / `map_set m kp kl vp vl`, `map_set_i64 m "k" val`, `map_clear m`), `mem_copy dst src len`, `mem_set dst byte len`, `buf_set_i32/i64/u8`, `ptr_write_u8/i32/i64`, `if <cond_or_expr> ... [elif/else if ...] [else ...] end`, **short-circuiting inline `if <cond> then <a> [elif ...] else <b> end` expressions**, **`match <expr>` with `a | b => ...` / `_ => ...` arms `end`**, `while <cond_or_expr> ... end`, `for i start end ... end` (alias `for_range`), `for_tbl <tbl> id ... end`, `break`.
- Typed structs (`struct WcState (lines, words, bytes)` or `struct Pkt (tag:u8, len:i32, data:i64)` or multi-line `struct Name ... end`): natural C alignment, compile-time field checking, zero-init bounds-safe `alloc Name` (auto-reclaimed on return unless returned), zero runtime overhead!
  - Infix expressions & inline parens work everywhere: `if ch >= 'a' && ch <= 'z'`, `while i < n && ch != '\n'`, `tot = tot + x * 2`, `for i 0 (n - 1)`!
  - Character literals (`'a'`, `'/'`, `' '`, `'\n'`, `'\0'`, `'\\'`, `'\''`) and hex literals (`0xFF`) work in `fn`, `tx`, and `io`!
  - String literals `"..."` are first-class NUL-terminated pointers EVERYWHERE in `io` (bind to vars `s = "+OK\r\n"`, pass to functions, `mem_eq`/`mem_find`, `ptr_read_u8`, or `ext` calls). Escapes: `\"`, `\\`, `\n`, `\r`, `\t`.
  - Local vars may reuse keywords (`inv = ...`, `end = ...`) — `<ident> = ...` is always a local binding.
- Expressions: infix or prefix scalar ops (`+ - * / % == != < <= > >= && || & | ^ << >> !`, `min max abs neg sel`), **unified direct calls** `my_fn a b` / `my_io a b` / `MY_TX a b` / `puts "hi\n"` (no `call`/`io_call`/`step` prefix required!), `const_get NAME idx` & `const_len NAME` (O(1) bounds-clamped lookup in top-level `const NAME = [...]`), **SIMD byte-stream & format intrinsics**:
  - `str_eq ptr len "lit"` (short-circuiting safe slice equality with auto-length literal!), `mem_eq a b len`, `mem_cmp a alen b blen` (or `"lit"`, `-1`/`0`/`1`), `mem_cmp_ci a alen b blen` (case-insensitive ASCII `-1`/`0`/`1`), `mem_find hay hlen needle nlen` (or `"lit"`, SIMD `memmem`), `mem_find_u8 ptr len byte` (SIMD `memchr`, `-1` if absent)
  - `mem_count_u8 ptr len byte` (ARM64 NEON 64B/iter byte counter)
  - `mem_count_class ptr len CONST_LUT` (ARM64 NEON `vqtbl4q_u8` count of bytes where 256-entry `const` LUT is non-zero)
  - `mem_count_runs ptr len CONST_LUT init_in` (ARM64 NEON `vqtbl4q_u8`+`vextq_u8`+`vbicq_u8` streaming `0→1` rising-edge counter; returns `(runs << 1) | final_in`)
  - `mem_find_class ptr len CONST_LUT` (ARM64 NEON `vqtbl4q_u8`+`ctz` + short-run fast-path & cached LUT table — ~7–15 GB/s for JSON/HTTP/RESP/CSV scanning!)
  - `mem_hash ptr len` (or `mem_hash "lit"` — deterministic 64-bit hash)
  - `vec_new [cap]`, `v[i]` / `vec_get v i`, `vec_pop v`, `vec_len v`, `vec_ptr v`, `vec_trunc v n`, `vec_sort v` (auto-growing `Vec<i64>`, inline AOT fast paths, provable loop BCE, static escape-analyzed frame reclamation!)
  - `bytes_new [cap]`, `bytes_ptr b`, `bytes_len b` (auto-growing, zero-overflow, inline AOT fast-paths, static escape-analyzed frame reclamation)
  - `map_new`, `map_get_ptr m kp kl`, `map_get_len m kp kl` (`-1` if absent), `map_get_i64 m kp kl def`, `map_has m kp kl`, `map_del m kp kl`, `map_len m`, plus O(1) dense indexed iteration `map_key_ptr m i`, `map_key_len m i`, `map_val_ptr m i`, `map_val_len m i`, `map_val_i64 m i` (`0 <= i < map_len m`; string literal keys auto-expand to `ptr + exact len`! Auto-reclaimed unless returned)
  - **Portable zero-`extern` system I/O & clock** (macOS + Linux, JIT + AOT): `io_write fd "lit" | ptr len`, `io_read fd ptr cap`, `file_read "path" | ptr len` (returns frame-reclaimed `bytes` handle or `0` on error), `file_write "path" "data" | ptr len dptr dlen` (`0` ok / `-1` err), `clock_ns` (monotonic ns), `sleep_us us`
  - **Provable BCE:** `for i 0 (arr_len a)` and `for i 0 (vec_len v)` automatically eliminate inner bounds checks into zero-branch loads/stores while preserving 100% memory safety!
  - `fmt_i64 val dst cap`, `parse_i64 ptr len`
  - Plus `reg_get r`, `tbl_has t id`, `tbl_get t id <idx_or_col_name>`, `tbl_count t`, `rel_count r`, `buf_alloc <const_bytes>`, `buf_get_u32/i64/u8 buf off`, `ptr_read_u8/i32/i64 ptr off`, `arg_count`, `arg_len i`, `arg_ptr i`, and `hotswap_poll`.
- Static lookup tables: `const SIN32 = [0, 25, 49, 71, 91, 106, 118, 126, 128]` (single- or multi-line, supports negative/hex/char literals; `const_get NAME idx` clamps `idx` to `0..len-1` with exact `[min..max]` interval typing — replaces giant `sel` chains!).
  - Standalone binaries built with `ultra build` forward all CLI args directly to `arg_count`/`arg_len`/`arg_ptr` with zero stderr noise; `ultra run <path> -- <args...>` forwards args too. Use libc `ext c_exit = exit (code:i32) -> void` for exact POSIX exit codes.

## 4. CLI & Parallel Multi-Agent Live Workflows
- `ultra spec` — print this specification
- `ultra check [--against <pid|sock>] <file.ultra | dir>` — typecheck + model-check + JIT verify (use `--against` to check a single file against a live process without being blocked by teammates)
- `ultra run <file.ultra | dir> [io_entry] [-- <args...>]` — run `io main` (or `io_entry`) watching path + live Unix control socket (or `ultra run <path> <fn> <json_args>` for pure `fn`, `--repl <path>` for JSON-lines REPL, `--bench <N> <path> <fn> <json_args>`)
- `ultra build <file.ultra | dir | --from <pid|sock>> [-o <exe>]` — compiles non-hotswap apps to tiny (~80 KB) true AOT Mach-O/ELF native executables via Cranelift+`cc` (~3.8 ms startup, beats `rg`/`grep`/`wc`!), or live-swappable binaries when `hotswap_poll` is used
- `ultra inspect <pid|sock>` — view live epoch, hash, and state snapshot
- `ultra swap <pid|sock> <file.ultra | dir>` — live hot-swap! Single component files auto-patch only their own `fn`/`tx`/`io`/`inv` + additive `state` without disturbing teammates! (Override with `--patch` or `--replace`.)
- `ultra rollback <pid|sock>` — atomic O(1) rollback
- `ultra pull <pid|sock|exe> [-o out.ultra]` — recover canonical `.ultra` source from a live process or built binary
"#;
