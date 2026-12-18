//! Compact agent-oriented language specification printed by `ultra spec`.

pub const AGENT_SPEC: &str = r#"# ultralang v0.3 — Complete Agent Specification
Flat line-oriented SSA IR. Zero braces, zero parens around call args, `#` or `//` comments.
Files: single `.ultra` OR project directory containing `main.ultra` + sibling `*.ultra` (merged in sorted order).

## 1. Pure Functions (`fn`) — Total, Cranelift-JITted (0..=6 scalar args native ARM64/x86_64)
Header: `fn <name> (p0:<ty>, p1:<ty>, ...) -> <ret_ty>` (or unnamed `(<ty>, ...)`).
Types: `i64` | `b1` (0..1) | `u8` (0..255) | `lo..hi` | `[N]<iv>` | `[H,W]<iv>` (`N`/`H`/`W` const or sym).
Bindings: `x = <op> ...` (local name) or positional `@0, @1, ...`. Last line is return value (bare `x` or `0` = `id x`). Inline parenthesized sub-expressions like `y = add (mul x 2) 1` work in `fn`, `tx`, and `io` (desugared cleanly to flat SSA with identical BLAKE3 content hashes).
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
Invariants (BFS model-checked at `check`/`build`/`swap`):
- `inv <name> no_dangling <rel> <col> <tbl>`
- `inv <name> col_implies_no_rel <tbl> <idx_or_col_name> <val> <rel> <rel_col>`
- `inv <name> count_eq tbl|rel|queue <target> <reg>`
- `inv <name> reg_bound <reg> ==|!=|<|<=|>|>= <lit|reg>`
- `inv <name> count_bound tbl|rel|queue <target> ==|!=|<|<=|>|>= <lit>`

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

`io <name> (p0, p1, ...)` (slot-indexed VM with direct native `fn` + C FFI calls):
- Statements: `x = <expr>`, `set x <expr>`, `buf_set_i32 buf off val`, `buf_set_i64 buf off val`, `buf_set_u8 buf off val` (dynamic offsets OK, bounds-checked; zero-branch on constant offsets in native `io_jit`!), `ptr_write_u8 ptr off val`, `ptr_write_i32 ptr off val`, `ptr_write_i64 ptr off val` (for writing `malloc`/heap/C buffers; native `io_jit` supported!), `if <cond_or_expr> ... [elif/else if <cond_or_expr> ...] [else ...] end`, `while <cond_or_expr> ... end`, `for_range i start end ... end`, `for_tbl <tbl> id ... end`, `break`.
  - Inline parenthesized sub-expressions are supported in `io` statements, conditions, and `for_range` bounds (desugared cleanly to flat SSA): e.g. `if and (eq a '/') (lt i n)`, `while and (lt i n) (ne ch 0)`, `x = add (mul a 3) 1`, `for_range i 0 (add n 1)`!
  - Character literals (`'a'`, `'/'`, `' '`, `'\n'`, `'\0'`, `'\\'`, `'\''`) and hex literals (`0xFF`) work in `fn`, `tx`, and `io`!
  - String literals `"..."` are first-class NUL-terminated pointers EVERYWHERE in `io` (bind to vars `s = "+OK\r\n"`, pass to `io_call`, read via `ptr_read_u8`, or pass to `ext` calls). Escapes: `\"`, `\\`, `\n`, `\r`, `\t`.
  - Local vars may reuse keywords (`inv = ...`, `end = ...`) — `<ident> = ...` is always a local binding.
- Expressions: scalar ops (`add sub mul divz mod min max abs neg eq ne lt le gt ge and or xor not shl shr sel`), **unified direct calls** `my_fn a b` / `my_io a b` / `MY_TX a b` / `puts "hi\n"` (no `call`/`io_call`/`step` prefix required — though explicit `call`/`io_call`/`step` still work and hash identically!), `const_get NAME idx` & `const_len NAME` (O(1) bounds-clamped lookup in top-level `const NAME = [v0, v1, ...]`, native ARM64 load in `fn`/`tx`/`io`!), `reg_get r`, `tbl_has t id`, `tbl_get t id <idx_or_col_name>`, `tbl_count t`, `rel_count r`, `buf_alloc <const_bytes>` (auto-reclaimed on helper return unless returned; stack-allocated in native `io_jit`), `buf_get_u32 buf off`, `buf_get_i64 buf off`, `buf_get_u8 buf off`, `ptr_read_u8 ptr off`, `ptr_read_i32 ptr off`, `ptr_read_i64 ptr off`, `arg_count`, `arg_len i`, `arg_ptr i`, and `hotswap_poll`.
- Static lookup tables: `const SIN32 = [0, 25, 49, 71, 91, 106, 118, 126, 128]` (single- or multi-line, supports negative/hex/char literals; `const_get NAME idx` clamps `idx` to `0..len-1` with exact `[min..max]` interval typing — replaces giant `sel` chains!).
  - Standalone binaries built with `ultra build` forward all CLI args directly to `arg_count`/`arg_len`/`arg_ptr` with zero stderr noise; `ultra run <path> -- <args...>` forwards args too. Use libc `ext c_exit = exit (code:i32) -> void` for exact POSIX exit codes.

## 4. CLI & Parallel Multi-Agent Live Workflows
- `ultra spec` — print this specification
- `ultra check [--against <pid|sock>] <file.ultra | dir>` — typecheck + model-check + JIT verify (use `--against` to check a single file against a live process without being blocked by teammates)
- `ultra run <file.ultra | dir> [io_entry] [-- <args...>]` — run `io main` (or `io_entry`) watching path + live Unix control socket (or `ultra run <path> <fn> <json_args>` for pure `fn`, `--repl <path>` for JSON-lines REPL, `--bench <N> <path> <fn> <json_args>`)
- `ultra build <file.ultra | dir | --from <pid|sock>> [-o <exe>]` — compile verified standalone native executable from source or snapshot a live process
- `ultra inspect <pid|sock>` — view live epoch, hash, and state snapshot
- `ultra swap <pid|sock> <file.ultra | dir>` — live hot-swap! Single component files auto-patch only their own `fn`/`tx`/`io`/`inv` + additive `state` without disturbing teammates! (Override with `--patch` or `--replace`.)
- `ultra rollback <pid|sock>` — atomic O(1) rollback
- `ultra pull <pid|sock|exe> [-o out.ultra]` — recover canonical `.ultra` source from a live process or built binary
"#;
