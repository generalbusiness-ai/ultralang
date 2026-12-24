# RFD 0029: Zero-Allocation `Result<T, E>` / `Option<T>` vs. Sentinel Return Values

- **Status:** Draft (Design Note — no implementation yet)
- **Authors:** UltraLang Team
- **Date:** 2026-12-24
- **Related:** Issue #13 (`ultra_compile_observed`), RFD 0020 (Phase D), RFD 0028 (`struct(union)`), `evals/sum-types/`

---

## 1. Bottom Line & Recommendation

**Do not migrate `lib/std`, `lib/cli`, or `tx` to `Result<T, E>` today, and do not introduce a second `Result` surface.**

Two findings drive this recommendation:

1. **UltraLang already has `Result<T, E>` and `Option<T>` in `lib/compiler/ir.ultra`** (landed in RFD 0020 Phase D: `Ok(v)` / `Err(e)` / `Some(v)` / `None`, postfix `?`, `.is_ok()` / `.is_err()` / `.is_some()` / `.is_none()` / `.unwrap_or(def)`, exhaustive `match`, `errdefer`, and linear handle transfer; tested in `tests/rfd0020_phase_d_defer_result_linear.ultra`).
2. **Adoption across `lib/` is currently `0` uses because the current lowering heap-allocates every constructor via `buf_alloc(16)` (`OP 45`, builtin `37` in `lib/compiler/ir.ultra:4614`).** Heap allocation forces `effects(write, alloc)` onto every caller — making `Result`/`Option` unusable in `effects(pure)` functions, `effects(state)` transactions (`tx`), and zero-allocation inner loops, while leaking 16 bytes per call outside RFD 0023/0024 call-local reclamation.

**Recommended two-step plan (incorporating the `evals/sum-types/REPORT.md` verdict):**

1. **Now (Issue #13):** Keep existing scalar `tx` ABI intact and ship `ultra_compile_observed` (zero allocation, zero new opcodes, all 10 targets including Wasm) for external transaction adapters/dispatchers.
2. **Next (aligned with Design B payload `enum`s from `evals/sum-types/REPORT.md`):**
   - **Upgrade the existing `Result<T, E>` / `Option<T>` lowering from `buf_alloc(16)` to a zero-allocation 2-register ABI `(tag, payload)`** (plus 1-register niche optimization for `Option<NonNull>` / narrow types), making `Result`/`Option` genuinely `effects(pure)` and zero-cost when unused.
   - **Sequence `lib/std` error-API migration with Design B payload `enum`s** (`evals/sum-types/REPORT.md` recommends shipping Rust-style payload `enum`s as the primary sum-type construct: `-32.4%` live LLM tokens vs flat structs, `4/4` compile-time safety catches, `0` silent runtime bugs, `6/6` LLM preference, and `-15.9%` ref tokens on `T4_err_data`), while keeping `struct(union) C` strictly for C-ABI/hardware overlays (`3/3` on `T6_c_overlay`). That avoids migrating `lib/std` twice and lets `Err(E)` carry rich error payloads (`ParseErr.BadByte(pos)`).

---

## 2. How Errors Are Represented Today

Across `lib/std/`, `lib/cli/`, and `lib/compiler/`, error reporting currently splits into three ad-hoc patterns (with `0` uses of `Result<T, E>` or `Option<T>` anywhere in `lib/`):

| Pattern | Examples in `lib/` | Failure Modes |
| --- | --- | --- |
| **Sentinel integers** (`-1`, `-2`, `0`) | `std/parse.ultra` (`parse_u64_strict`, `parse_hex_u64` return `-1`), `io_read` (`0` EOF / `-2` EAGAIN / `-1` err), `tcp_accept` (`-2`/`-1`), `path_stat` (`-1`/`-2`/`-3`), `re_find` (`-1`), **`tx` `guard` (Issue #13: returns `0`)** | **Domain theft & collision:** `parse_u64_strict` cannot parse `u64 >= 2^63` because `-1` is stolen; `tx` failed guard (`0`) collides with a legitimate `0` reply; callers routinely forget `-2` (`EAGAIN`) checks. |
| **Status-bearing struct + `.ok`/`.err`** | `std/json.ultra` (`JsonDoc` + `json_ok`), `std/regex.ultra` (`regex_ok`), `std/checker.ultra` (`checker_ok`), `compiler/ir.ultra` (`UltraEnv.err_buf` + `0`/`1`), `lib/cli/reconstruct_cmd.ultra` (`res.ok`/`res.err`) | Requires a heap-allocated carrier struct; easy to forget checking `.ok` before reading payload fields. |
| **Out-parameter buffer + status code** | `auth/jwt.ultra` (`jwt_verify_hs256(..., out)`), `std/scalar_check.ultra` (`ScalarFnCheck.error`) | Clunky at call sites; forces mutable caller state even for pure parses. |

---

## 3. Representation Options: Payload Enum vs. `{ ok, payload }` Struct+Tag vs. Built-in 2-Word Pair

| Option | Surface & Layout | Pros | Cons |
| --- | --- | --- | --- |
| **A. `struct(union)` + explicit tag** (RFD 0028) | `struct Result { ok: u8, data: struct(union) { val: T, err: E } }` | Uses RFD 0028 layout control directly. | Ruled out for sum types by `evals/sum-types/REPORT.md` (`+18.8%` ref tokens / `+5.6%` live LLM tokens vs flat structs, only `1/4` compile-time safety catches, `0/6` LLM preference); today structs are heap-allocated (`alloc S`), non-generic, lack `?`, and require `effects(write, alloc)`. Scope strictly to C-ABI/FFI overlays (`T6`). |
| **B. General payload `enum`** (`evals/sum-types/REPORT.md` winner) | `enum Result<T, E> { Ok(T), Err(E) }` + `enum Option<T> { Some(T), None }` | Decisive winner in `evals/sum-types/REPORT.md` (`-32.4%` live LLM tokens, `4/4` compile-time safety catches, `0` silent runtime bugs, `6/6` LLM preference, `-15.9%` ref tokens on `T4_err_data`); unifies `Result`/`Option` with user sum types and rich payload errors (`ParseErr.BadByte(pos: i64)`). | Requires implementing Design B payload `enum`s (and monomorphized generic enums for user-defined `Result<T, E>`) **plus** multi-register return ABI to avoid heap allocation. |
| **C. Existing built-in `Result<T, E>` / `Option<T>` upgraded to 2-register ABI** | Already parsed & type-checked in `lib/compiler/ir.ultra` (`5000000+tid`, `6000000+tid`), syntax identical to Option B (`Ok`/`Err`/`Some`/`None`, `?`, `match`). | Zero syntax churn; already wired to `?`, `match`, `errdefer`, and `linear` handles; works immediately for `effects(pure)`/`effects(state)` once lowered without `buf_alloc`; unifies cleanly once Design B payload `enum`s land. | Fixed 2-word payload (`T` and `E` must each fit in 1 register / 8B handle or scalar) until Design B payload `enum`s + aggregate returns land. |

Option C is strictly compatible with Option B (the `evals/sum-types/REPORT.md` winner): upgrading the existing built-in `Result<T, E>` / `Option<T>` to a 2-register return ABI keeps the exact same source syntax while Design B payload `enum`s land for rich error payloads `E`.

---

## 4. Lowering Design (Zero Allocation, Niche Layout, Zero Cost When Unused)

### 4.1 2-Register Value ABI (`(tag, payload)`)

Replace `buf_alloc(16)` in `Ok`/`Err`/`Some`/`None` with a 2-slot IR value (`slot_tag`, `slot_val`) and multi-value call/return (`OP_RET2 tag, val` / `OP_CALL2 dst_tag, dst_val, fid, argc`):

| Target | Calling Convention Mapping | Extra Allocation |
| --- | --- | --- |
| **ARM64** (macOS / Linux / Win) | `(x0 = tag, x1 = payload)` (native AAPCS64 16B return) | 0 bytes |
| **x86-64** (Linux / macOS / Win) | `(rax = tag, rdx = payload)` (native SysV 16B return) | 0 bytes |
| **RISC-V 64** | `(a0 = tag, a1 = payload)` (native LP64 16B return) | 0 bytes |
| **Wasm / WASI** | Multi-value `(result i64 i64)` (Wasm 1.0 standard, `WebAssembly.validate`-clean) | 0 bytes |
| **C99** | `typedef struct { int64_t tag; int64_t val; } u_res2_t;` returned by value | 0 bytes |
| **`UltraEnv` VM** | Returns `tag` in `regs[base + rdst]`, `val` in `regs[base + rdst + 1]` | 0 bytes |

`tag == 0` encodes `Ok`/`Some`; `tag == 1` encodes `Err`/`None` (matching existing `ir.ultra` branch polarity so `OP_JZ` jumps straight to the fast path).

### 4.2 Niche Optimization (1-Register Fast Path)

When `T` has an impossible bit pattern, `Option<T>` collapses to **a single 64-bit register** (8 bytes, identical ABI to scalar `i64`):

- **Non-null handle/pointer types** (`bytes`, `vec`, `map`, `struct`, `linear handle`, `Ref<P>`): `None = 0`, `Some(p) = p`.
- **Narrow / bounded integers** (`u8`, `i8`, `u16`, `i16`, `u32`, `i32`, `lo..hi`): `None = (-9223372036854775807) - 1` (`i64::MIN`, unreachable after sign/zero extension).
- **Full-width `i64` / `u64` / `f64` `Option<T>` and all `Result<T, E>`**: use the 2-register `(tag, payload)` ABI — **never stealing a value from the domain** (fixing both `parse_u64_strict` and Issue #13-style `0` collisions).

### 4.3 Zero Cost When Unused

- Functions returning ordinary scalars or handles keep the existing 1-register ABI unchanged.
- No exception tables, no unwinder, no runtime metadata, no binary-size or RSS impact on existing `bench/index` kernels or CLI binaries.
- `Result`/`Option` stored inside a heap `struct` field occupies 16 bytes inline (two 8-byte slots, or 8 bytes for niche-optimized `Option<T>`), never a nested heap pointer.

---

## 5. Ergonomics for Agents

- **Exhaustive `match`:** Already enforced at compile time (`ir.ultra:7991`). Agents cannot silently ignore `Err`/`None` or confuse `-2` (`EAGAIN`) with `-1`.
- **Postfix `?` propagation:** Already implemented (`ir.ultra:2898`) and integrated with `defer`/`errdefer` and `linear` handle consumption — a major safety win over manual error ladders, where `10/11` FD-acquiring functions in the corpus had multi-return cleanup risks (RFD 0020 §1.3).
- **Keep the surface minimal:** Stick to `match`, `?`, `.is_ok()`/`.is_err()`/`.is_some()`/`.is_none()`, and `.unwrap_or(def)`. **Do not** add Rust-style `From`/`Try` traits or monadic combinator chains (`.and_then`, `.map_err`, `.transpose`), which inflate grammar/typechecker complexity and hurt agent accuracy.

---

## 6. Interaction with `effects(...)` and Sentinel-Return APIs

### 6.1 Orthogonal to `effects(...)`

`effects(...)` and `Result<T, E>` solve different problems:

- **`effects(...)`** bounds *ambient capabilities* (`pure`, `read`, `write`, `alloc`, `io`, `state`, `trap`, custom `effect`).
- **`Result<T, E>`** models *recoverable domain outcomes* (malformed input, overflow, `EAGAIN`, guard refusal). `trap` remains reserved for unrecoverable faults (div-by-zero, OOB, failed `assert`).
- With 2-register lowering, `Ok`/`Err`/`Some`/`None`/`?` emit only pure scalar register moves and branches (`effect = 0`). Thus:
  - `fn safe_div (a: i64, b: i64) -> Result<i64, MathErr> effects(pure)` compiles as genuinely **`effects(pure)`** (eligible for `comptime const` and COI).
  - `fn parse_u64 (p, n) -> Result<u64, ParseErr> effects(read)` needs **no `write` and no `alloc`**.
  - A `tx` with `effects(state)` can use `Result`/`Option` without pulling in `alloc`.

### 6.2 Migration Path for Sentinel-Return APIs & `tx` (Issue #13)

- **Preserve backward compatibility:** Do not change existing scalar builtins (`io_read`, `tcp_accept`, `path_stat`, `parse_u64_strict`) or ordinary `tx` calling conventions in place — existing programs and C/Wasm scalar exports stay unchanged.
- **Issue #13 (`tx` guards):** `ultra_compile_observed` gives external dispatchers/adapters (including Wasm hosts) a dedicated 1-bit status register alongside the full 64-bit reply today. Once 2-register `Result` lands, in-language callers can optionally get a `try_tx` / `Result<i64, TxRefused>` surface without breaking plain `tx` exports.
- **New / v2 `std` APIs:** Once 2-register `Result`/`Option` + the `sum-types` decision land, expose clean fallible wrappers in `lib/std` (starting with full-range `u64` parsing in `std/parse`, UTF-8 decoding in `std/utf8`, and non-blocking I/O helpers) and document `Result<T, E>` / `Option<T>` in `ultra spec`.

---

## 7. Token Cost

Based on RFD 0020's corpus scan (`239` files, `1,995,712` `o200k_base` tokens):

- **Baseline sentinel boilerplate:** `1,066` manual error-check ladders (`3,097` LOC, **`19,598` `o200k_base` tokens**, `0.98%` of corpus).
- **Per-callsite comparison:**
  - Sentinel ladder: `v = parse_u64_strict p n; if v < 0; return -1; end` (~17 tokens, and loses `2^63..2^64-1`).
  - `Result` + `?`: `v = parse_u64(p, n)?` (~7 tokens — **~10 tokens saved per fallible call**, ~59% reduction).
- **Signature overhead:** `-> Result<i64, ParseErr>` adds ~7 tokens once per function header, and `Ok(...)`/`Err(...)` adds ~2–3 tokens per return.
- **Net effect:** Breakeven at **1–2 fallible calls per function**; net **-15% to -35% tokens** in multi-step parsers, CLI handlers, and network code; **0 token cost** in pure numeric kernels (`bench/index`) that do not use `Result`.

---

## 8. Decision Summary

| Question | Answer |
| --- | --- |
| Should we introduce a new `Result` type right now? | **No** — `Result<T, E>` / `Option<T>` syntax & `?` already exist in `ir.ultra` (RFD 0020 Phase D), but are currently heap-allocated (`buf_alloc(16)`). |
| Should we migrate `lib/std` or `tx` to it today? | **No** — heap allocation breaks `effects(pure)`/`effects(state)` and leaks 16B/call. Fix Issue #13 now with `ultra_compile_observed`. |
| Wait for payload `enum`s before adopting in `lib/std`? | **Yes for rich error payloads and `lib/std` migration** — `evals/sum-types/REPORT.md` decisively chose Design B payload `enum`s over `struct(union)` for sum types (`T4_err_data` included). Wait for Design B + 2-register lowering so `lib/std` migrates once. |
| What is the next compiler step? | **Lower existing `Result<T, E>` / `Option<T>` to a zero-alloc 2-register `(tag, payload)` ABI (+ 1-register niche for `Option<NonNull>`)** across all 6 backends + VM alongside Design B payload `enum`s, then document in `ultra spec` and adopt in `lib/std`. |
