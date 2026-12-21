//! Compact agent-oriented language specification printed by `ultra spec`.

pub const AGENT_SPEC: &str = r#"# ultralang v0.83.0 — Agent Spec
Line SSA IR: no braces/call-arg parens, `#`/`//` comments, `;` multi-stmt.
Input: `.ultra` file OR dir (`main.ultra` + `*.ultra` sorted, OR library dir `lib.ultra`).
Modules (Rust + self-hosted `ultrac`, 10x fewer tokens, zero manifest/registration): `use <pkg>` / `use <pkg>/<submod>` auto-discovered via `ULTRA_LIB_PATH`, `--lib-dir`, and ancestor `./lib/` dirs (`use std`, `use web/html`, `use web/http`, `use crypto`, `use encoding`, `use binfmt`, `use compiler`, `use fiber`, `use actor`, `use net`, `use auth`, `use storage`, `use trace`), plus `use ./rel`, `use ../rel`, `use ... as alias` (`alias.fn`/`x:alias.Struct`/`alias.CONST`), `_private` (0-token file-private mangling), optional `export sym` whitelist.
Zero-`cc` `ultrac` (10 targets + `--target all` in one shot: `macos-arm64`, `macos-x86_64`, `macos-universal` Fat Mach-O `0xCAFEBABE`, `linux-arm64`, `linux-x86_64`, `linux-riscv64` RV64IM+D, `windows-x86_64` PE32+ `0x8664`, `windows-arm64` PE32+ `0xAA64`, `wasm`, `wasi` — `S2==S3` + `UPUL` `pull`) & first-class `ultrac test --dst [--seeds N] [--seed S]`.
Libraries (`./lib/<pkg>/`, 12 packages, 100% pure UltraLang, `ext:0`, zero C; legacy `std/*` aliases kept):
- `std`: `use std` (umbrella), `std/math` (`abs_i64`/`clamp_i64`/`min_i64`/`max_i64`), `std/str` (`str_lower_in_place`/`upper_in_place`/`starts_with`/`ends_with`/`trim_start`/`trim_len`), `std/bytes` (`bytes_eq`/`index_u8`/`count_u8`/`reverse_in_place`/`slice_copy`), `std/fmt` (`fmt_push_repeat`/`hex_u64`/`pad_i64`), `std/parse` (`is_ascii_*`/`parse_hex_u64`/`parse_u64_strict`), `std/sort` (`vec_is_sorted`/`binary_search`/`dedup_in_place`), `std/utf8` (`utf8_char_count`/`is_valid`), `std/glob` (`glob_match`), `std/csv` (`csv_write_field`/`next_field`), `std/json` (`json_is_valid`/`parse`/`ok`/`root`/`kind`/`len`/`at`/`get`/`as_*`/`write_*`), `std/regex` (`regex_compile`/`ok`/`is_match`/`find`/`find_at`/`replace_all`), `std/float64` (`f64_from_i64`/`to_i64`/`add`/`sub`/`mul`/`div`/`mod`/`sqrt`/`exp`/`log`/`sin`/`cos`/`atan2`/`pow`/`parse`/`fmt*`), `std/dst` (`dst_rng_*`/`clock_*`/`net_*`/`disk_*`/`trace_*`/`shrink_*`), `std/oracle` (`oracle_seed_from_env`/`trials_from_env`/`gen_*`/`run_pair`/`first_diff`/`emit_summary`), `std/checker` (`checker_parse`/`run`/`ok`/`states`/`exhaustive`/`violated_inv`/`trace`/`summary`), `std/live` (`live_schema_*`/`new`/`get`/`set`/`check_compat`/`swap`/`rollback`/`inspect_json`/`checkpoint_*`), `std/pull` (`pull_pack_capsule`/`append_capsule`/`extract_capsule`/`capsule_hash_hex`/`extract_host_ultr`).
- `web`: `use web/html` (`html_escape`/`attr`/`open`/`close`/`void`/`text_el`/`doc`), `use web/http` (`errors`, `url`, `chunked`, `parser`: `http_msg_new`/`reset`/`parse_req`/`resp`/`header_*`/`decode_chunked`/`write_*`, `url_encode`/`decode`/`query_get`).
- `crypto`: `use crypto` (`md5`, `sha1`, `sha256`, `sha512`, `hmac`, `blake3`: `blake3_hash`/`hex`/`bytes_hex`, `md5_hex`/`raw`, `sha1_hex`/`raw`, `sha224_hex`, `crypto_sha256_hex`/`raw`, `sha384_hex`, `sha512_hex`/`raw`/`224_hex`/`256_hex`, `hmac_sha256`/`512`, `ct_eq`, `hkdf_sha256*`).
- `encoding`: `use encoding` (`base64`, `hex`, `zlib`: `base64_encode`/`decode`, `b64_encode`/`decode`, `b64url_encode`/`decode`, `hex_encode`/`upper`/`decode`, `crc32_ieee`, `adler32`, `deflate_*`, `gzip_*`, `zlib_*`).
- `binfmt`: `use binfmt` (`arm64`, `x86_64`, `riscv64`, `elf`, `macho`, `fat_macho`, `pe`, `wasm`: `arm64_*`, `x64_*`, `rv64_*`, `macho_build_arm64_exe`, `fat_macho_build`/`validate`, `elf_build_arm64_exe`/`x86_64_exe`/`riscv64_exe`, `elf_validate_*`, `pe_build_x86_64_exe`/`validate_x86_64`, `wasm_mod_*`/`validate_basic`).
- `compiler`: `use compiler` (`ir`, `c99`, `arm64`, `x86_64`, `riscv64`, `macos_x86_64`, `win_arm64`, `wasm`: `ultra_new`/`compile`/`format`/`hash`/`call0..3`/`swap`/`rollback`/`emit_*`/`build_*`).
- `fiber`: `use fiber` (`fiber/sched`: RFD0006 frame ABI, `fsched_*`, `fchan_*`; `fiber/dst`: `fdst_*` deterministic fiber scheduler, replay digest & ddmin interleaving shrinker).
- `actor`: `use actor` (`actor/mailbox`: bounded ring-buffer `mb_*`; `actor/actor`: `asys_*` spawn/send/call/reply/recv/stop + Spock-verified `ActorLifecycle`; `actor/supervise`: Erlang/OTP `sup_*` `SUP_ONE_FOR_ONE`/`ALL`/`REST_FOR_ONE` + window escalation).
- `trace`: `use trace` (`trace/recorder`: RFD0009 flight recorder, Perfetto JSON & folded flamegraphs; `trace/usdt`: ELF `.note.stapsdt` & Mach-O `LC_SYMTAB`).

## 1. `fn` (Pure, Total, Interval-Typed)
`fn name (p0:ty,..) -> ret` (or `(ty,..)`). Types: i64|b1(0..1)|u8(0..255)|lo..hi|[N]iv|[H,W]iv.
Bind: `x = op..` or `@0,@1,..`. Last line returns. Infix (`+ - * / % == != < <= > >= && || & | ^ << >> !x`) & parens work in fn/tx/io.
- Scalar & auto-broadcast ops (no `zip`): id add sub mul div(rhs!=0) divz(x/0=0) rem mod(Euclid) min max eq ne lt le gt ge and or xor shl shr neg abs not sel(c t f)
- Arrays: iota n, fill n v, len a, rows a, cols a, at a i d, at2 a r c d, slice a s n, shift1 a d fill (len N, drops last; d>0 right `[fill,a[0],..]`), shift2 a dr dc fill, win_sum1 w a, win_sum2 kh kw a, rev a, sort a, keep mask a, where a, hist a bins
- Reduce: sum sum_rows sum_cols prod amin amax scan_add scan_max scan_min dot(a b) matmul(a b)
- Higher-order: map f a, zip f a b, fold f init a, scan f init a, gen f n, gen2 f h w, fix max f init, call f args..
```
fn life_step (g:[H,W]b1) -> [H,W]b1
  n = win_sum2 3 3 g - g; (n == 3) | (g & (n == 2))
fn step (acc:i64, x:i64) -> i64
  max x (acc + x)
fn kadane (a:[N]i64) -> i64
  amax (scan step 0 a)
```

## 2. `state`, `tx`, `inv`
Additive `state SameName` merges across files:
```
state App
reg bal 0..1000 100
tbl clients cap 16 (authed)
rel members cap 64 arity 2
queue jobs cap 16
inv no_dangling members 0 clients
inv col_implies_no_rel clients authed 0 members 0
tx JOIN (c:0..15, ch:0..7)
  guard tbl_has clients c && tbl_get clients c authed == 1; rel_add members c ch
tx HAS (c:0..15, ch:0..7)
  return (rel_has members c ch)
```
Invariants (BFS; flags `dead_tx`; anonymous `inv <pred>` -> `inv_<idx>`; honest `exhaustive:false` whenever post-COI `cap > 8`, param span `> 6`, arg-combos `> 256`, or pure `fn` eval is bounded):
`inv [n]` + no_dangling rel col tbl | col_implies_no_rel tbl col val rel rcol | count_eq tbl|rel|queue t reg | reg_bound reg op lit|reg | count_bound tbl|rel|queue t op lit | expr e (e.g. `inv cons expr a + b == 100`, COI-sliced).

`tx name (p0:lo..hi,..)` (atomic; param domains `lo..hi` enforced at runtime — OOB aborts w/ 0; clamped regs; pure `fn` in BFS; **guard BEFORE writes**):
- Named cols: `tbl_get`/`tbl_set`/`tbl_put` & `inv col_implies_no_rel` accept declared column names (e.g. `authed`) OR numeric index (`0`).
- Regs (`r = e`, `r += -= *= |= &= ^= <<= >>= e`, reg_get/reg_set), tbl_has/tbl_get/tbl_set/tbl_put/tbl_del/tbl_count, rel_has/rel_add/rel_del/rel_del_where/rel_count, q_len/q_full/q_push/q_peek/q_pop, guard e, emit tag val, call fn args..
- `guard e` aborts tx & returns 0. Return: last expr or `return e` -> `return_val`; `emit tag val` yields 1 (never put `emit` last for custom `return_val`!).

## 3. `io` (JIT + AOT Mach-O/ELF)
`io name (p0, st:MyStruct, xs:i64[], v:vec, b:bytes)`
- Control: `x = e`, `x += -= *= |= &= ^= <<= >>= e`, if c..[elif..] [else..] end, inline `if c then a [elif..] else b end`, match e (`a|b => ..`/`_ => ..`) end, while c..end, for i s e..end, for_lines p l in buf|p n..end, for_split p l in buf|p n d..end, for_runs p l in buf|p n LUT..end (SIMD contiguous LUT runs — ideal for words/idents/tokens), for_tbl t id..end, break, continue, return [e], exit code.
- Literals/calls/fmt: `"str"` (NUL ptr), `'a'`/`'\n'`/`'\0'`, `0xFF`; direct fn/io/tx/ext calls; zero-overhead `fmt "a={x} b={s:s} {{"` (`bytes` auto-detected or `:s`/`:i`, `{{`/`}}` escapes), `print`/`println "ok={n}"` (or `println expr` / `println`).
- Structs: struct S (a, b:i32, c:u8), `s = alloc S`, `s:S = p`, s.a, `s.a = v`, `s.a += 1`, sizeof S, offsetof S a.
- Arrays (BCE): `a = array u8|i32|i64 n`, a[i], `a[i] = v`, `a[i] += v`, arr_len a.
- Vec<i64>: `v = vec_new [cap]`, `v:vec = e`, v[i], `v[i] = x`, `v[i] += x`, vec_push v x, vec_pop v, vec_len v, vec_ptr v, vec_trunc v n, vec_sort v, vec_clear v.
- bytes (BCE): `b = bytes_new [cap]`, `b:bytes = e`, prefer `b[i]` (u8/0 OOB) & `b[i] = c` (mmap-safe) over `bytes_get`/`bytes_set`, bytes_push b $S, bytes_push_u8 b c, bytes_push_i64 b n, bytes_clear b, bytes_ptr b, bytes_len b.
- map (`$S`=`"s"|bytes|p n`): `m = map_new`, map_set m $S $S, map_set_i64 m $S v, map_add_i64 m $S d (->i64), map_get_i64 m $S [def], map_get_ptr/map_get_len/map_has/map_del m $S, map_len/map_clear m, map_sort m [mode] (0=k+,1=k-,2=v+k+,3=v-k+), map_key_ptr/map_key_len/map_val_ptr/map_val_len/map_val_i64 m i.
  Handles auto-reclaim on return unless returned/stored in caller.
- Zero-extern I/O/TCP/FS/Proc/Regex/CLI (`$S` = `"s"|bytes|p n`):
  io_write fd $S | io_read fd p cap (>0,0 EOF,-2 EAGAIN,-1 err) | io_read_all fd (bytes) | io_close fd | io_set_nonblock fd 0|1 | io_poll fds ready ms (POLLIN; fills ready; cnt/-1)
  tcp_listen port (0=ephem; fd/-1) | tcp_port fd (1..65535/-1) | tcp_accept fd (fd/-2 EAGAIN/-1; TCP_NODELAY) | tcp_connect $S port (fd/-1)
  file_read $S (bytes/0) | file_write $S $S | file_append $S $S | dir_list $S (\n bytes/0) | dir_list_typed $S (f|d|l|?\tname\n bytes/0) | path_stat $S (>=0 sz,-2 dir,-3 link/other,-1 err) | dir_create $S (mkdir -p) | path_remove $S | path_rename $S $S (rc 0/-1)
  env_get $S (bytes/0) | proc_exec "cmd"|buf [out_buf] / proc_exec ptr len out_buf (/bin/sh -c; out_buf!=0 appends stdout to bytes, stderr inherited; 0 inherits stdio; rc 0..255/128+sig/-1)
  re_compile "pat"|buf [f] / re_compile p n f (1=ERE,2=ICASE,4=NL; h/0) | re_match re $S (0/1) | re_find re $S ((start<<32)|len/-1)
  clock_ns | sleep_us us | exit code | arg_count | arg_len i | arg_ptr i (**PITFALL: arg_ptr 0 = 1st user arg, NOT argv[0]!**) | hotswap_poll
- Fibers & direct-syscall reactor: `fiber <name> (<params>)` with `yield [v]` / `yield_wait_read fd` / `yield_wait_write fd` / `yield_sleep ms` -> `fiber_new name args..`, `fiber_step f [v]` (0=DONE,1=YIELD,2=READ,3=WRITE,4=TIMER), `fiber_result f`; zero-`cc` `net_set_nonblock fd`, `net_poll_new`, `net_poll_add pfd fd mask` (1=R,2=W), `net_poll_wait pfd fds evs ms`, `net_poll_close pfd` (kqueue/epoll, `EAGAIN -> -2`).
- Typed actor protocols (RFD0007, 0 runtime alloc, 4x fewer tokens than Rust Actix):
  `protocol BankMsg` / `  Deposit acct:i64 amt:i64` / `  Withdraw acct:i64 amt:i64 -> i64` / `  Close` / `end` (wire tags `0,1,2...`; `-> ret` marks `pcall` variants).
  `Ref<P>` / `ActorRef<P>` (zero-cost `i64` PID): `r = actor_ref P pid`, `pid = actor_id r`, `P.Variant` (tag lit), `psend sys r P.V [a0] [a1]` (checked arity+proto), `pcall sys from r P.V [a0] [a1]` (requires `-> ret`).
  Exhaustive `pmatch tag P` (`V1 => ...`, `V2 | V3 => ...`, optional `_ => ...`) `end` OR envelope destructuring `pmatch [@env] env P` (`Deposit acct amt => ...`, `Withdraw _ amt @raid @rid => ...`) `end` — compile-time arity/`@reply`/exhaustiveness checks; additive-only `ultra swap` wire safety.
- SIMD/LUTs: `const T = [0,'a',0xFF]` (const_get T i, const_len T); `lut STOP = [0..31,'"','\\']` | `lut NON_WS = ~[' ','\t','\n','\r']`.
  str_eq p n "lit"|str_eq p1 l1 p2 l2, mem_eq a b n, mem_cmp a al b bl, mem_cmp_ci a al b bl, mem_find h hl n nl, mem_find_u8 p n c, mem_count_u8 p n c, mem_count_class p n LUT, mem_count_runs p n LUT in, mem_find_class p n LUT, mem_hash p n, mem_crc32 $S [seed] (IEEE 32b), mem_sha256 $S (64B hex bytes), mem_compress $S [m] / mem_decompress $S [m] (bytes/0; m&0xF: 0=raw DEFLATE,1=zlib,2=gzip; m>>4: lvl 0|1..9), mem_copy d s n, mem_set d b n, fmt_i64 v d cap, parse_i64 p n.
- Low-level/state: ptr_read_u8/u16/i32/u32/i64 p off, ptr_write_u8/u16/i32/u32/i64 p off v, ushr a b, ult/ule/ugt/uge a b, buf_alloc N, buf_get_u8/u32/i64, buf_set_u8/i32/i64, reg_get r, tbl_has/tbl_get/tbl_count, rel_count.
- C FFI (non-variadic ARM64; CLIs need 0 extern): `extern "/usr/lib/libSystem.B.dylib"` + `ext f = sym (a:i32) -> i32`.
```
io main ()
  fb = file_read (arg_ptr 0) (arg_len 0); if fb == 0; exit 1; end
  m = map_new; for_lines p l in fb; if l > 0; map_add_i64 m p l 1; end; end
  map_sort m 3; o = bytes_new 4096
  for i 0 (map_len m)
    bytes_push o (map_key_ptr m i) (map_key_len m i); bytes_push_u8 o ' '
    bytes_push_i64 o (map_val_i64 m i); bytes_push_u8 o '\n'
  end
  io_write 1 o
```

- UltraTrace (RFD0009): `probe "name" [a0] [a1]` (0/1/2 i64 args; 0-cycle dormant `nop`; Linux `.note.stapsdt` USDT + macOS `LC_SYMTAB`).
  `ultrac build|run --native --trace` + `ULTRA_TRACE=time|alloc|out.json|out.folded`; `ultrac build --native --target all` emits all 10 targets in one shot.
- Atomics & OS Threads (RFD0018): `atomic_load_i64 p off`, `atomic_store_i64 p off v`, `atomic_cas_i64 p off exp des` (returns prev i64), `atomic_fetch_add_i64 p off d` (returns prev i64), `atomic_load_u32 p off`, `atomic_store_u32 p off v`, `atomic_fence`; `thread_spawn io_fn arg` (>0 tid / 0 err), `thread_join tid` (ret i64 / -1 invalid|double-join), `cpu_count` (>=1).
- Tests: `test name ... end` (0-arg; `assert cond`, `assert_eq a b`, `assert_ne a b`; fresh state per test; excluded from `ultra build` & `use std/*`).

## 4. CLI (`ultra`)
spec | check [--against pid|sock] path | test path... [--filter p] [--aot] | run path [entry] [-- args..] | run f.ultra fn '[[1,2]]' | run --repl path | run --bench N f fn '[[1,2]]'
--repl JSON: `{"cmd":"step","tx":"NAME","args":[1]}` / `{"cmd":"state"}`
build path|--from pid|sock [-o exe] (AOT unless hotswap_poll) | inspect|swap|rollback pid|sock [path] | pull pid|sock|exe [-o out.ultra]
"#;
