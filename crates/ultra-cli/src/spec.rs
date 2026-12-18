//! Compact agent-oriented language specification printed by `ultra spec`.

pub const AGENT_SPEC: &str = r#"# ultralang v0.33 — Agent Spec
Line-oriented SSA IR. Zero braces, zero parens around call args, `#` or `//` comments.
Files: single `.ultra` OR directory with `main.ultra` + sibling `*.ultra` (merged sorted).

## 1. Pure Functions (`fn`) — Total, Interval-Typed, Cranelift-JITted
Header: `fn <name> (p0:<ty>, ...) -> <ret_ty>` (or unnamed `(<ty>, ...)`).
Types: `i64` | `b1` (0..1) | `u8` (0..255) | `lo..hi` | `[N]<iv>` | `[H,W]<iv>` (`N`/`H`/`W` const or sym).
Bindings: `x = <op> ...` or positional `@0, @1, ...`. Last line is return value.
Infix ops (`+ - * / % == != < <= > >= && || & | ^ << >> !x`) & parens work in `fn`, `tx`, `io`!
- Scalar & **auto-broadcast array** ops (work directly on arrays — NO `zip` wrapper needed!):
  `id add sub mul div(rhs!=0) divz(x/0=0) rem mod(Euclid) min max eq ne lt le gt ge and or xor shl shr neg abs not sel(cond t f)`
- Arrays: `iota n`, `fill len v`, `len a`, `rows a`, `cols a`, `at a i def`, `at2 a r c def`, `slice a s n`, `shift1 a d fill` (`d>0` shifts right: `[fill, a[0], ...]`, e.g. exclusive min = `scan_min (shift1 p 1 0)`), `shift2 a dr dc fill`, `win_sum1 w a`, `win_sum2 kh kw a`, `rev a`, `sort a`, `keep mask a`, `where a`, `hist a bins`
- Reductions/linalg: `sum sum_rows sum_cols prod amin amax scan_add scan_max scan_min dot(a b) matmul(a b)`
- Combinators: `map f a`, `zip f a b`, `fold f init a`, `scan f init a`, `gen f n`, `gen2 f h w`, `fix max f init`, `call f args...`
Example (Game of Life & Trapped Water — notice direct broadcast ops!):
```
fn life_step (g:[H,W]b1) -> [H,W]b1
  n = win_sum2 3 3 g - g
  (n == 3) | (g & (n == 2))
fn trap (h:[N]i64) -> i64
  sum (max (min (scan_max h) (rev (scan_max (rev h))) - h) 0)
```

## 2. State (`state`), Transactions (`tx`), Invariants (`inv`)
Multiple files may declare `state <SameName>` additively (disjoint regs/tables/rels/queues merge).
```
state App
reg bal 0..1000 100
tbl users cap 32 (role, score)   # named cols!
rel links cap 64 arity 2
queue jobs cap 16
```
Invariants (BFS-checked at `check`/`build`/`swap`; flags unreachable `dead_tx`):
- `inv <n> no_dangling <rel> <col> <tbl>` | `col_implies_no_rel <tbl> <col> <val> <rel> <rel_col>`
- `inv <n> count_eq tbl|rel|queue <target> <reg>` | `reg_bound <reg> <op> <lit|reg>` | `count_bound tbl|rel|queue <target> <op> <lit>`
- `inv <n> expr <bool_expr>` — arbitrary predicate with direct register names (e.g. `inv cons expr a + b == 100`), COI-sliced & exhaustively proven!

`tx <name> (p0:lo..hi, ...)` (atomic, clamped writes, pure `fn` calls evaluated in BFS; registers are directly readable & assignable: `guard bal >= amt; bal -= amt; spent += amt`, or explicit `reg_get r`/`reg_set r v`; multi-stmt `;` supported; put `guard` BEFORE writes!):
- Scalar ops + direct register read/write (`r = expr`, `r +=|-=|*= expr`, `reg_get r`, `reg_set r v`), `tbl_has t id`, `tbl_get t id <col>`, `tbl_put t id c0 ...`, `tbl_del t id`, `tbl_count t`, `rel_has/rel_add/rel_del r v0 ...`, `rel_del_where r col v`, `rel_count r`, `q_len/q_full/q_push/q_peek/q_pop q`, `guard <expr>`, `emit tag val`, `call fn args...`.
- Return value: last expression (or `return <expr>`) is `return_val`; `emit tag val` emits a side-channel event and evaluates to `1` (do NOT put `emit` last if you want a custom `return_val`!).

## 3. Effectful Native `io` (100% Cranelift JIT + True AOT Mach-O/ELF)
Header: `io <name> (p0, st:MyStruct, xs:i64[], v:vec)`
- Statements: `x = <expr>`, `x +=|-=|*= <expr>`, multi-stmt `;`, `if <cond> ... [elif ...] [else ...] end`, inline `if <cond> then <a> [elif ...] else <b> end`, `match <expr>` (`a | b => ...` / `_ => ...`) `end`, `while <cond> ... end`, `for i start end ... end`, `for_lines p l in buf|ptr len ... end`, `for_split p l in buf|ptr len delim ... end`, `for_tbl <tbl> id ... end`, `break`, `continue`, `return [expr]`, `exit <code>`.
- Literals: `"str"` (first-class NUL-terminated ptr), `'a'`/`'\n'`/`'\0'`, `0xFF`. Direct calls: `my_fn a b` / `my_io a b` / `MY_TX a b` / `ext_fn a b`.
- Structs: `struct S (a, b:i32, c:u8)`, `s = alloc S`, `s:S = p`, `s.a`, `s.a = v`, `s.a += 1`, `sizeof S`, `offsetof S a`.
- Safe Arrays (bounds-checked + loop BCE): `a = array u8|i32|i64 <len>`, `a[i]`, `a[i] = v`, `a[i] += v`, `arr_len a`.
- Safe `Vec<i64>` (inline AOT + BCE): `v = vec_new [cap]`, `v:vec = expr`, `v[i]`, `v[i] = x`, `v[i] += x`, `vec_push v x`, `vec_pop v`, `vec_len v`, `vec_ptr v`, `vec_trunc v n`, `vec_sort v`, `vec_clear v`.
- Safe `bytes` builder (auto-growing): `b = bytes_new [cap]`, `bytes_push b "s" | src_bytes | ptr len`, `bytes_push_u8 b c`, `bytes_push_i64 b n`, `bytes_clear b`, `bytes_ptr b`, `bytes_len b`.
- Safe `map` (O(1) hash + dense iteration + native sort!):
  `m = map_new`, `map_set m kp kl vp vl` (or `"k" "v"`), `map_set_i64 m kp kl val`, `map_add_i64 m kp kl delta` (single-probe atomic add/upsert returning new `i64`!), `map_get_ptr/map_get_len/map_has/map_del m kp kl`, `map_get_i64 m kp kl def`, `map_len m`, `map_clear m`, **`map_sort m [mode]`** (`0`=key asc, `1`=key desc, `2`=val_i64 asc+key asc, `3`=val_i64 desc+key asc!), `map_key_ptr/map_key_len/map_val_ptr/map_val_len/map_val_i64 m i` (`0 <= i < map_len m`).
  All `alloc`/`array`/`vec`/`bytes`/`map` handles auto-reclaim on return unless returned or stored in caller memory!
- Portable zero-`extern` I/O, TCP, FS, Regex & CLI (all `"s"|ptr len` slice args below — `io_write`, `tcp_connect`, `file_read`, `file_write`, `file_append`, `dir_list`, `dir_list_typed`, `path_stat`, `dir_create`, `path_remove`, `path_rename`, `env_get`, `re_compile`, `re_match`, `re_find` — also accept a `bytes` handle directly!): `io_write fd "s"|bytes|ptr len` (reliable full write), `io_read fd ptr cap` (`>0` bytes, `0`=EOF, `-2`=EAGAIN, `-1`=err), `io_read_all fd` (reads until EOF into `bytes` handle!), `io_close fd` (`0`/`-1`), `io_set_nonblock fd 0|1` (`O_NONBLOCK`; `0`/`-1`), `io_poll fds_vec ready_vec timeout_ms` (POSIX `poll` `POLLIN`; clears `ready_vec`, pushes ready indices; returns ready count `>=0` or `-1`), `tcp_listen port` (`0`=ephemeral; returns fd `>=0` or `-1`), `tcp_port listen_fd` (`1..65535` or `-1`), `tcp_accept listen_fd` (client fd `>=0`, `-2`=EAGAIN, or `-1`; `TCP_NODELAY`), `tcp_connect "host"|bytes|ptr len port` (IPv4/hostname, `TCP_NODELAY`; fd `>=0` or `-1`), `file_read "p"|bytes|ptr len` (`bytes` handle or `0`), `file_write "p"|bytes "d"|bytes` (or `ptr len` forms; `0`/`-1`), `file_append "p"|bytes "d"|bytes` (O(1) append, `0`/`-1`), `dir_list "p"|bytes|ptr len` (`\n`-delimited entry names `bytes` or `0`), `dir_list_typed "p"|bytes|ptr len` (zero-`lstat` `f|d|l|?\tname\n` `bytes` or `0`), `path_stat "p"|bytes|ptr len` (`>=0` file bytes, `-2` dir, `-3` symlink/other, `-1` err), `dir_create "p"|bytes|ptr len` (recursive `mkdir -p` mode 0755, idempotent on existing dir; `0`/`-1`), `path_remove "p"|bytes|ptr len` (`unlink` file or `rmdir` empty dir; `0`/`-1`), `path_rename "old"|bytes "new"|bytes` (or `ptr len` forms; atomic `rename`; `0`/`-1`), `env_get "K"|bytes|ptr len` (`bytes` or `0`), `re_compile "pat"|bytes [flags]|ptr len flags` (flags: `1`=ERE, `2`=ICASE, `4`=NEWLINE; handle or `0`), `re_match re "s"|bytes|ptr len` (`0`/`1`), `re_find re "s"|bytes|ptr len` (`(start<<32)|mlen` or `-1`), `clock_ns`, `sleep_us us`, `exit <code>`, `arg_count`, `arg_len i`, `arg_ptr i` (**NOTE: `arg_ptr 0` is the FIRST user CLI arg, NOT `argv[0]`!**), `hotswap_poll`.
- SIMD byte-stream & LUTs:
  `const T = [0, 'a', 0xFF]` (`const_get T i`, `const_len T`); 1-line NEON LUTs: `lut STOP = [0..31, '"', '\\']` or `lut NON_WS = ~[' ', '\t', '\n', '\r']`.
  `str_eq p n "lit"` | `str_eq p1 l1 p2 l2`, `mem_eq a b n`, `mem_cmp a al b bl`, `mem_cmp_ci a al b bl`, `mem_find h hl n nl`, `mem_find_u8 p n c`, `mem_count_u8 p n c`, `mem_count_class p n LUT`, `mem_count_runs p n LUT in`, `mem_find_class p n LUT`, `mem_hash p n`, `mem_crc32 "s"|bytes|ptr len [seed]` (IEEE 802.3 CRC-32 in low 32 bits; streaming via `seed`), `mem_sha256 "s"|bytes|ptr len` (FIPS 180-4 SHA-256 returning 64-byte lowercase hex `bytes` handle), `mem_compress "s"|bytes|ptr len [mode]` / `mem_decompress "s"|bytes|ptr len [mode]` (portable RFC 1951/1950/1952 compression returning `bytes` handle or `0` on err; `mode&0xF`: `0`=raw DEFLATE, `1`=zlib, `2`=gzip default; `(mode>>4)&0xF`: level `0`=default, `1..9`), `mem_copy dst src n`, `mem_set dst b n`, `fmt_i64 v dst cap`, `parse_i64 p n`.
- Low-level & state reads: `ptr_read_u8/i32/i64 p off`, `ptr_write_u8/i32/i64 p off v`, `buf_alloc N`, `buf_get_u8/u32/i64`, `buf_set_u8/i32/i64`, `reg_get r`, `tbl_has/tbl_get/tbl_count`, `rel_count`.
- Optional C FFI (non-variadic only on ARM64; pure CLIs need ZERO `extern`!): `extern "/usr/lib/libSystem.B.dylib"` + `ext my_fn = c_sym (a:i32) -> i32`.
Example (line/CSV/word-freq CLI using `for_lines` + `map_add_i64` + `map_sort`):
```
io main ()
  fb = file_read (arg_ptr 0) (arg_len 0); if fb == 0; exit 1; end
  m = map_new
  for_lines lp ll in fb              # zero-alloc SIMD line loop (or `for_split p l in lp ll ','`)
    if ll > 0; map_add_i64 m lp ll 1; end
  end
  map_sort m 3                       # sort by count desc, key asc!
  out = bytes_new 4096
  for i 0 (map_len m)
    bytes_push out (map_key_ptr m i) (map_key_len m i); bytes_push_u8 out ' '
    bytes_push_i64 out (map_val_i64 m i); bytes_push_u8 out '\n'
  end
  io_write 1 out
```

## 4. CLI (`ultra`)
- `ultra spec` | `ultra check [--against <pid|sock>] <path>` | `ultra run <path> [entry] [-- args...]` (or `<path> <fn> <json>` / `--repl <path>` / `--bench N <path> <fn> <json>`)
- `--repl` stdin JSON: `{"cmd":"step","tx":"NAME","args":[1]}` / `{"cmd":"state"}`
- `ultra build <path|--from pid|sock> [-o exe]` (AOT Mach-O/ELF unless `hotswap_poll` used)
- `ultra inspect <pid|sock>` | `ultra swap <pid|sock> <path>` | `ultra rollback <pid|sock>` | `ultra pull <pid|sock|exe> [-o out.ultra]`
"#;
