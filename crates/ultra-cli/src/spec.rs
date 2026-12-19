//! Compact agent-oriented language specification printed by `ultra spec`.

pub const AGENT_SPEC: &str = r#"# ultralang v0.67 — Agent Spec
Line SSA IR: no braces/call-arg parens, `#`/`//` comments, `;` multi-stmt.
Input: `.ultra` file OR dir (`main.ultra` + `*.ultra` sorted, OR library dir `lib.ultra`).
Modules (Rust + self-hosted `ultrac`, 10x fewer module tokens): `use std`, `use std/net/http`, `use std/crypto`, `use std/compiler`, `use ./rel`, `use ... as alias` (`alias.fn`/`x:alias.Struct`/`alias.CONST`), `_private` (0-token file-private mangling), optional `export sym` whitelist.
Zero-`cc` `ultrac` (6 targets: `macos-arm64`, `linux-arm64`, `linux-x86_64`, `windows-x86_64` PE32+ `.exe`, `wasm`, `wasi` — all `S2==S3` + `UPUL` `pull`) & first-class `ultrac test --dst [--seeds N] [--seed S]`.
Stdlib (`use std/<mod>`, pure UltraLang, zero C): `use std/lib` (umbrella), `use std/net/lib` & `use std/net/http` (`errors`, `url`, `chunked`, `parser`), `use std/crypto` (`md5`, `sha1`, `sha256`, `sha512`: `md5_hex`/`raw`, `sha1_hex`/`raw`, `sha224_hex`, `crypto_sha256_hex`/`raw`, `sha384_hex`, `sha512_hex`/`raw`/`224_hex`/`256_hex`), `use std/float64` (pure IEEE-754 `f64_from_i64`/`to_i64`/`add`/`sub`/`mul`/`div`/`mod`/`sqrt`/`exp`/`log`/`sin`/`cos`/`atan2`/`pow`/`parse`/`fmt`/`fmt_spec`/`fmt_awk`), `use std/compiler` (`ir`, `c99`, `arm64`, `x86_64`, `wasm`; re-exported via `use std/ultra`), `use std/str` (`str_lower_in_place b`, `str_upper_in_place b`, `str_starts_with p n pp pn`, `str_ends_with p n sp sn`, `str_trim_start p n`, `str_trim_len p n`), `use std/math` (`abs_i64`, `clamp_i64`, `min_i64`, `max_i64`), `use std/glob` (`glob_match pp pl sp sl`), `use std/bytes` (`bytes_eq a b`, `bytes_index_u8 b c`, `bytes_count_u8 b c`, `bytes_reverse_in_place b`, `bytes_slice_copy b s n`), `use std/fmt` (`fmt_push_repeat o c n`, `fmt_push_hex_u64 o v`, `fmt_push_pad_i64 o v w c`), `use std/sort` (`vec_is_sorted v`, `vec_binary_search v x`, `vec_dedup_in_place v`), `use std/parse` (`is_ascii_digit`, `is_ascii_alpha`, `is_ascii_alnum`, `is_ascii_space`, `parse_hex_u64 p n`, `parse_u64_strict p n`), `use std/utf8` (`utf8_char_count b`, `utf8_is_valid b`), `use std/base64` (`base64_encode b`, `base64_decode b`), `use std/csv` (`csv_write_field o p n`, `csv_next_field b pos o`), `use std/json` (`json_is_valid p n`, `json_parse p n`, `json_ok`/`root`/`kind`/`len`/`raw_ptr`/`raw_len`/`at`/`get`/`as_i64`/`as_bool`/`as_str`, `json_write_str`/`i64`/`bool`/`null`/`kv_*`), `use std/zlib` (`crc32_ieee`, `adler32`, `deflate_compress`/`decompress`, `gzip_compress`/`decompress`, `zlib_compress`/`decompress`), `use std/regex` (`regex_compile`, `regex_ok`, `regex_is_match`, `regex_find`, `regex_find_at`, `regex_replace_all`), `use std/http` (`http_msg_new`/`reset`, `http_parse_req`/`resp`, `http_header_count`/`get`/`name_at`/`val_at`, `http_decode_chunked`, `url_encode`/`decode`/`query_get`, `http_write_header`/`req`/`resp`), `use std/dst` (`dst_rng_new`/`next_u64`/`range`/`chance`, `dst_clock_new`/`now_ns`/`advance_ns`/`timer_schedule`/`timer_pop`, `dst_net_new`/`send`/`deliver_next`/`partition`/`heal`/`crash_node`, `dst_disk_new`/`write`/`fsync`/`read`/`crash`/`corrupt_bit`, `dst_trace_new`/`push`/`digest`/`fmt`, `dst_shrink_*`), `use std/oracle` (`oracle_seed_from_env`, `oracle_trials_from_env`, `oracle_env_or_default`, `oracle_sh_quote`, `oracle_temp_path`, `oracle_cleanup_path`, `oracle_gen_text`/`pattern`/`mutate_lines`, `oracle_run_pair`, `oracle_first_diff`, `oracle_format_mismatch`/`summary`, `oracle_emit_summary`, `oracle_report_mismatch`), `use std/blake3` (`blake3_hash p n out32`, `blake3_hex p n`, `blake3_bytes_hex b`), `use std/arm64` (`arm64_emit`, `arm64_mov_imm64`, `arm64_add`/`sub`/`mul`/`cmp`/`b`/`prologue`/`epilogue`), `use std/macho` (`sha256_hash`, `sha256_hex`, `arm64_adr`, `arm64_svc`, `macho_build_arm64_exe`), `use std/elf` (`elf_default_vaddr`, `elf_code_offset`, `arm64_svc0`, `elf_adr`, `elf_emit_write_stdout`, `elf_emit_exit`, `elf_build_arm64_exe`, `elf_validate_arm64`), `use std/x86_64` (`x64_mov_ri64`/`rr`, `x64_add`/`sub`/`imul`/`idiv`/`cmp`/`jcc`/`call`/`ret`/`syscall`, `x64_emit_write_stdout`/`exit`, `elf_build_x86_64_exe`, `elf_validate_x86_64`), `use std/pe` (`pe_import_spec_kernel32`/`add`, `pe_emit_call_iat`/`lea_rva`, `pe_build_x86_64_exe`/`with_imports`, `pe_validate_x86_64`, `pe_build_hello_exe`/`fib_exit_exe`), `use std/wasm` (`wasm_push_uleb`/`sleb`, `wasm_mod_new`/`add_type`/`add_import_fn`/`add_func`/`set_memory`/`add_export`/`add_data`/`finish`, `wasm_i64_*`/`block`/`loop`/`br_if`/`call`, `wasm_validate_basic`), `use std/checker` (`checker_parse`, `checker_run`, `checker_ok`, `checker_states`, `checker_exhaustive`, `checker_violated_inv`, `checker_trace`, `checker_summary`), `use std/pull` (`pull_pack_capsule`, `pull_append_capsule`, `pull_extract_capsule`, `pull_capsule_hash_hex`, `pull_scan_ultr_magic`, `pull_extract_host_ultr`), `use std/live` (`live_schema_new`/`add_reg`, `live_new`, `live_add_reg`/`get`/`set`, `live_check_compat`, `live_swap`, `live_rollback`, `live_inspect_json`, `live_checkpoint_encode`/`decode`), `use std/ultra` (`ultra_new`, `ultra_compile`, `ultra_format`, `ultra_hash`, `ultra_call0..3`, `ultra_swap`, `ultra_rollback`, `ultra_emit_c`, `ultra_build_exe`, `ultra_emit_arm64`, `ultra_emit_native_arm64`, `ultra_build_native_arm64`, `ultra_build_native_x86_64`, `ultra_emit_native_pe_x86_64`, `ultra_build_native_pe_x86_64`, `ultra_emit_native_wasm`, `ultra_build_native_wasm`, `ultra_emit_native_wasi`, `ultra_build_native_wasi`).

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
  max 0 (acc + x)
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
- Literals/calls: `"str"` (NUL ptr), `'a'`/`'\n'`/`'\0'`, `0xFF`; direct fn/io/tx/ext calls.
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
- SIMD/LUTs: `const T = [0,'a',0xFF]` (const_get T i, const_len T); `lut STOP = [0..31,'"','\\']` | `lut NON_WS = ~[' ','\t','\n','\r']`.
  str_eq p n "lit"|str_eq p1 l1 p2 l2, mem_eq a b n, mem_cmp a al b bl, mem_cmp_ci a al b bl, mem_find h hl n nl, mem_find_u8 p n c, mem_count_u8 p n c, mem_count_class p n LUT, mem_count_runs p n LUT in, mem_find_class p n LUT, mem_hash p n, mem_crc32 $S [seed] (IEEE 32b), mem_sha256 $S (64B hex bytes), mem_compress $S [m] / mem_decompress $S [m] (bytes/0; m&0xF: 0=raw DEFLATE,1=zlib,2=gzip; m>>4: lvl 0|1..9), mem_copy d s n, mem_set d b n, fmt_i64 v d cap, parse_i64 p n.
- Low-level/state: ptr_read_u8/i32/i64 p off, ptr_write_u8/i32/i64 p off v, buf_alloc N, buf_get_u8/u32/i64, buf_set_u8/i32/i64, reg_get r, tbl_has/tbl_get/tbl_count, rel_count.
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

- Tests: `test name ... end` (0-arg; `assert cond`, `assert_eq a b`, `assert_ne a b`; fresh state per test; excluded from `ultra build` & `use std/*`).

## 4. CLI (`ultra`)
spec | check [--against pid|sock] path | test path... [--filter p] [--aot] | run path [entry] [-- args..] | run f.ultra fn '[[1,2]]' | run --repl path | run --bench N f fn '[[1,2]]'
--repl JSON: `{"cmd":"step","tx":"NAME","args":[1]}` / `{"cmd":"state"}`
build path|--from pid|sock [-o exe] (AOT unless hotswap_poll) | inspect|swap|rollback pid|sock [path] | pull pid|sock|exe [-o out.ultra]
"#;
