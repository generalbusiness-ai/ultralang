# RFD 0030: Payload Enums (Algebraic Sum Types)

- **Status:** Accepted (Slice 1 implemented across all 5 backends; Slice 2 null-niche 8-byte packing hooked via `enum_niche_kind`)
- **Authors:** UltraLang Team
- **Date:** 2026-12-24
- **Supersedes / Complements:** `evals/sum-types/REPORT.md`, RFD 0028 (`struct(union)` C-ABI layout control), RFD 0029 (`Result`/`Option` design)

---

## 1. Motivation

Before this RFD, UltraLang only supported tag-only `enum`s paired with flat side-payload `struct`s (Design C) or C-style `struct(union)` overlays (Design A, RFD 0028). An empirical 7-task, 3-LLM, native-ARM64 evaluation (`evals/sum-types/REPORT.md`, commit `5c35c6f`) compared all three options head-to-head:

| Dimension | Design A (`struct(union)`) | Design B (Payload `enum`) | Design C (Flat `struct`) |
|---|---:|---:|---:|
| Reference tokens (`o200k_base`, T1–T5) | 2,854 (+18.8%) | **2,008 (-16.4% vs C / -29.6% vs A)** | 2,402 |
| Live LLM tokens (T1–T5, 3 models) | 625 (+5.6%) | **400 (-32.4% vs C / -36.0% vs A)** | 592 |
| Injected sum-type bugs caught at compile time | 1 / 4 (wrong arm = SIGSEGV) | **4 / 4** | 1 / 4 |
| ARM64 AST traversal (51M nodes) | 440.0 ms (+64.0% slower) | **268.3 ms (fastest)** | 277.0–281.1 ms |
| Unconstrained LLM choice (sum types) | 0 / 6 | **6 / 6 (100%)** | 0 / 6 |
| Unconstrained LLM choice (C-ABI overlay) | **3 / 3 (100%)** | 0 / 3 | 0 / 3 |

The evaluation concluded that UltraLang should adopt **both** with a clean, non-overlapping boundary:
- **Payload `enum` (this RFD)** is UltraLang's primary sum type for JSON values, lexer tokens, recursive ASTs, rich errors, and state machines.
- **`struct(union) C` (RFD 0028)** remains strictly a low-level C-ABI / FFI / hardware-register bit-overlay mechanism.

---

## 2. Syntax & Grammar

### 2.1 Declaration Forms

Existing tag-only `enum` declarations are 100% backwards-compatible and remain pure scalar `i64` discriminants with zero heap allocation (`size_of == 8`):

```ultra
enum Color { Red, Green = 10, Blue }
enum Status = Idle | Busy
```

Any `enum` where at least one variant declares a non-empty parenthesized payload list becomes a **payload enum**. All three container forms are accepted (named or unnamed fields, optional explicit discriminants):

```ultra
// Multiline `end`-delimited form (idiomatic)
enum Expr
  Lit(n: i64)
  Neg(x: Expr)
  Add(l: Expr, r: Expr)
  Mul(l: Expr, r: Expr)
  IfZero(c: Expr, t: Expr, f: Expr)
end

// Single-line / multiline paren or brace forms, named or unnamed fields
enum OptBytes (Empty, Present(bytes))
enum ScalarBox { Int8(u8), Float(f64) }
```

Fail-closed declaration rules:
- Empty payload lists `Unit()` are rejected (`omit parentheses for unit variants`).
- Duplicate variant names are rejected.
- Unknown type names in payload fields are rejected in Pass 1b (deferred resolution supports recursive enums like `Expr` and forward-referenced structs/enums).
- Inline fixed-size arrays `[T; N]` are rejected fail-closed in payload variants (use `bytes`, `struct C`, or `array` handle).

### 2.2 Construction

```ultra
v0 = JVal.Null
v1 = JVal.Int(42)
v2 = JVal.Str("hello")         // string literals auto-materialize to `bytes` handles
v3 = JVal.Pair("age", 30)
e  = mod_alias.Expr.Add(mod_alias.Expr.Lit(1), mod_alias.Expr.Lit(2))
```

- Tag and payload fields are written atomically in a single allocation; it is impossible to construct a payload enum with an uninitialized or mismatched tag.
- Unit variants reject `(...)`; payload variants require `(...)` with exact arity and type-checked arguments.
- Constructing a payload enum allocates, so enclosing functions must declare `write,alloc` in `effects(...)` (attempting to construct in `effects(pure)` fails closed).
- Wrapping a `struct(linear)` handle inside a payload variant transfers linear ownership (identical to `Ok(f)` / `Some(f)`).

### 2.3 Exhaustive Destructuring `match`

```ultra
fn eval_expr (e: Expr) -> i64 effects(read)
  match e
    Lit(n) => return n
    Neg(x) => return -eval_expr(x)
    Add(l, r) => return eval_expr(l) + eval_expr(r)
    Mul(l, r) => return eval_expr(l) * eval_expr(r)
    IfZero(c, t, f) => return if eval_expr(c) == 0 then eval_expr(t) else eval_expr(f) end
  end
end
```

Supported pattern features and fail-closed rules:
- **Qualifiers:** bare `Variant(...)`, `Enum.Variant(...)`, `Enum::Variant(...)`, and `alias.Enum.Variant(...)`.
- **Wildcards:** `_ =>` covers all remaining variants; `_` inside a payload list ignores that slot (`Pair(_, v) =>`).
- **OR-patterns:** `Disconnected | Failed(_, _) =>` allowed whenever no payload variables are bound; OR-patterns attempting to bind non-`_` variables fail closed.
- **Exhaustiveness:** omitting any variant without `_ =>` is a compile error (`non-exhaustive match on <Enum>: missing <V1>, ...`).
- **Arm-local lexical scoping:** payload bindings are pushed onto an arm-scoped restore stack (`mb_*`) and restored/deleted (`map_del`) on every arm transition and at `match ... end`. Referencing a binding from a sibling arm or after `match` is a compile error; shadowing an outer local restores the outer variable cleanly when the arm ends.
- **Arity & duplicates:** wrong pattern arity, unknown variants, wrong enum qualifiers, duplicate variant arms, and duplicate binder names within a pattern (`Pair(x, x)`) are all compile errors.

### 2.4 Type Safety & Operations

- **Strict typing:** payload enums are distinct types; passing `i64`, `bytes`, `f64`, a `struct`, or another `enum` where a payload enum is expected (or returning `i64` from `-> MyEnum`) is a compile error.
- **No direct field peeking:** `x.tag` or `x.n` on a payload enum is rejected (`cannot access field directly on payload enum; use match to destructure`). UFCS calls (`x.method(...)`) remain available.
- **No pointer-identity `==`/`!=` trap:** binary operators (`==`, `!=`, `+`, `<`, etc.) on payload enums are rejected (`cannot apply binary operator to payload enum; use match to inspect`), preventing false negatives from comparing two freshly allocated unit variants.
- **`Result<T, E>` / `Option<T>` interop:** payload enums work directly as `T` or `E` in `Result<T, E>`, `Option<T>`, and postfix `?`.

---

## 3. Memory Layout, Lowering & Niche Hook

### 3.1 Uniform Inline Overlaid Layout

| Enum Category | Representation | `size_of(E)` | `align_of(E)` | Heap Allocations |
|---|---|---:|---:|---:|
| Unit-only `enum` | Scalar `i64` discriminant | `8` | `8` | `0` |
| Payload `enum` (max variant arity `K >= 1`) | Contiguous inline block: `[0..8)` tag, `[8..8+8*K)` overlaid payload slots | `8 + 8 * K` | `8` | `1` (zero sub-struct boxing) |

- Every variant's `i`-th payload field lives at byte offset `8 + i * 8` (overlaid across variants, zeroed for trailing unused slots of smaller variants).
- **Zero backend divergence:** construction lowers to `OP 45 (rt_alloc = 37)` + `OP 44 (OP_STORE_OFF)` and `match` lowers to `OP 43 (OP_LOAD_OFF)` + `OP 8 (OP_EQ)` + `OP 27 (OP_JZ)`. All five backends (**ARM64, x86-64, Wasm/WASI, RISC-V 64, C99**), the bytecode VM, the IR optimizer, `--verify-opt`, and `lifetime.ultra` execute payload enums identically.
- Introspection: `sizeof(E)` / `size_of(E)`, `alignof(E)` / `align_of(E)`, `comptime assert`, and `ultrac check --print-layout [E]` all report exact enum layouts.

### 3.2 Niche Optimization Rule & Compiler Hook

Slice 1 computes and records `enum_niche_kind[eid]` during Pass 1b layout resolution (surfaced as `niche_eligible=nonnull` in `--print-layout`):

- **Non-null handle niche rule (`enum_niche_kind == 1`):** a 2-variant payload enum with:
  1. exactly one unit variant (`arity == 0`), and
  2. exactly one single-field variant (`arity == 1`) whose payload is a guaranteed non-null heap handle (`struct`, `bytes`, `vec`, `map`, `Vec<T>`, `Map<K,V>`, or payload `enum`).
- **Slice 2 packing (future, zero source change):** represent the unit variant as word `0` (`NULL`) and the handle variant directly as its non-null 8-byte pointer word (`size_of == 8`, `0` extra allocations). Because payload enum internals are encapsulated (no direct field access, no `offset_of` on enum fields), enabling Slice 2 niche packing preserves 100% source compatibility.

---

## 4. Boundary with `struct(union) C` (RFD 0028)

- Use **payload `enum`** whenever a value is one of several tagged alternatives (`JVal`, `Tok`, `Expr`, `StdErr`, `ConnState`).
- Use **`struct(union) C`** (RFD 0028) **only** for C-ABI / FFI / hardware descriptors where multiple types must alias byte offset `0` simultaneously (e.g. `raw: u64` overlaid with `{ lo: u32, hi: u32 }` and `[u8; 8]`).
- **Parser hint:** Because live LLM evaluations showed agents frequently writing `union C Name` instead of `struct(union) C Name`, a top-level `union <Ident>` declaration emits an explicit compile error guiding users to `struct(union) C Name` (for C-ABI bit overlays) or payload `enum Name` (for sum types).

---

## 5. Standard Library Adoption (`std/result`)

`lib/std/result.ultra` (`use std/result`) is the first stdlib consumer of payload enums, providing:
- `StdErr` (`Io`, `Parse`, `Timeout`, `NotFound`, `Invalid`) + `std_err_fmt` / `std_err_code` / `std_err_is_retryable`
- Concrete payload-enum `OptionI64`, `OptionBytes` (niche-eligible), `ResultI64`, `ResultBytes`, plus conversion helpers (`opt_*_to_option`, `res_*_to_result`) interoperating cleanly with compiler built-in `Option<T>` / `Result<T, E>` and `?`.
