# RFD0027 — First-Class `(ptr, len)` UTF-8 `str` Slice Representation (Stage 2)

- **Status**: Proposed (Stage 1 landed; Stage 2 ready for dedicated implementation pass)
- **Related**: RFD0020 (Phase C typed slices), RFD0023 / RFD0024 (heap lifetime & slab reclamation)

---

## 1. Problem Statement

Stage 1 established compile-time RFC 3629 UTF-8 validation on all string and char literals, `\xHH` and `\u{...}` escapes, UTF-8 code-point iteration (`for c in s` / `for i, c in s`), and UTF-8-aware `std/utf8` and `std/str` helpers.

However, at runtime a string literal `"..."` still evaluates to a single `i64` pointer into `.rodata` (`OP_STR_PTR`) that relies on a trailing NUL byte (`0x00`) whenever its compile-time literal ID (`c.last_str_id`) is lost (e.g., stored in a variable, passed to a user function `fn f(s:str)`, returned from a function, or placed in a struct field). This causes three concrete limitations:

1. **O(n) length**: Calling `str_len s` on a runtime string variable scans until the first NUL byte.
2. **Embedded NUL truncation**: While embedded `\0` (U+0000) is valid UTF-8 and preserved in literal-direct (`for c in "a\0b"`, `bytes_push b "a\0b"`, `const MAGIC: [u8] = "ULTRA\0"`) and `bytes`/slice contexts, binding `s = "a\0b"` and later reading `str_len s` or `for c in s` truncates at the first NUL byte.
3. **Weak type separation**: `str` currently parses to `kind == 0` (`i64`), so the type checker cannot distinguish a UTF-8 string slice from an arbitrary integer or raw pointer.

Stage 2 replaces the NUL-terminated pointer runtime model with a first-class **`(ptr, len)` UTF-8 byte slice** for values of type `str`, while keeping NUL-terminated `.rodata` storage for zero-copy C interop and minimizing Wasm / native code-size overhead.

---

## 2. Representation Trade-Offs & Chosen Design

Every slot in UltraLang's 4-word SSA IR (`[op, dst, a, b]`) holds a single 64-bit value (`i64`) across all 10 backends (`arm64`, `x86_64`, `riscv64`, `macos_x86_64`, `win_arm64`, `wasm`, `wasi`, `c99`, plus the in-process VM and all analysis passes `range.ultra`, `verify.ultra`, `lifetime.ultra`).

Three candidate representations exist for `str`:

| Candidate | Value Size | Passing / Returning | Embedded `\0` & O(1) len | Compiler & Backend Blast Radius | Wasm Impact |
|---|---|---|---|---|---|
| **A. Compiler-lowered 2-slot SSA pair `(ptr_slot, len_slot)`** | 2 IR slots (16 B) | 2 ABI regs (or 2 Wasm params + multi-value / out-ptr return) | Yes, zero heap alloc | **High** — requires multi-return ABI across all 7 native backends + Wasm + VM + `verify.ultra` + `range.ultra` | Smallest runtime overhead; Wasm multi-value return or 1-word scratch global |
| **B. 16-byte `{ptr: i64, len: i64}` descriptor pointer (1 IR slot)** | 1 IR slot (8 B ptr to `{ptr, len}`) | 1 ABI reg (unchanged!) | Yes; static literals point to 16 B `.rodata` header | **Low-Medium** — IR stays 1-slot everywhere; slice creation (`s[a..b]`) allocates or stack-spills 16 B | +16 B per static literal in `.rodata` + 1 extra load per access |
| **C. Hybrid: 2-slot SSA locals/params + 16-byte in-memory `{ptr, len}` layout** | 2 slots in SSA, 16 B in structs/arrays | 2 params in IR (desugared in `ir.ultra`!); 2-reg return (`x0/x1`, `rax/rdx`, `a0/a1`, Wasm `(result i64 i64)`) | Yes, zero heap alloc for slicing `s[a..b]` | **Medium** — desugaring lives mostly in `ir.ultra`; backends only need 2-value return (`OP_RET2`) | Zero `.rodata` descriptor bloat; zero heap alloc for subslices; ~0–12 B per `str`-returning fn |

### Recommendation: **Option C (Desugared 2-Slot SSA Pair + 16-Byte Struct Layout)**

Why Option C wins over A and B:
1. **Zero heap allocation for subslicing (`s[lo..hi]`) and `bytes_as_str`**: Slicing a string or viewing a `bytes` buffer as a `str` produces `(ptr + lo, hi - lo)` purely in registers — critical for UltraLang's zero-GC, slab-allocated systems model (RFD0023/0024).
2. **Minimal backend diff**:
   - Parameters of type `str` desugar in `ir.ultra` to two consecutive ordinary `i64` parameters (`s__ptr`, `s__len`). Backends see ordinary `i64` parameters — **zero changes to prologue/call-arg codegen**.
   - Local variables of type `str` allocate two slots (`loc_map[name] = ptr_slot`, `loc_aux[name] = len_slot`) with `loc_kind[name] = KIND_STR` (e.g. `12`).
   - Only `-> str` function returns require a 2-register return pair (`OP_RET2 a b` + `OP_CALL_RET2 dst_ptr dst_len`):
     - ARM64 (`macos-arm64`, `linux-arm64`, `win-arm64`): `x0, x1` (standard AAPCS64!)
     - x86-64 (`linux-x86_64`, `macos-x86_64`): `rax, rdx` (standard SysV AMD64!); `win-x86_64`: hidden out-ptr or `rax, rdx` for internal Ultra calls
     - RISC-V 64 (`linux-riscv64`): `a0, a1` (standard RV64 ABI!)
     - WebAssembly (`wasm`, `wasi`): WebAssembly 1.0 + multi-value `(result i64 i64)` (universally supported in V8/SpiderMonkey/Wasmtime/Wasmer since 2020), OR a 1-global `__ret1: (mut i64)` fallback if strictly targeting MVP Wasm 1.0 without multi-value!
     - C99 backend: `typedef struct { int64_t ptr, len; } u_str_t;`
     - In-process VM: `u.ret1` register field.
3. **Zero `.rodata` bloat**: Static string literals remain compact raw UTF-8 bytes + trailing `\0` in `.rodata` (no 16-byte descriptor table!). Loading `"hello"` emits `OP_STR_PTR ptr_slot sid` + `OP_CONST len_slot 5`.

---

## 3. Detailed Semantics Across Subsystems

### 3.1 String Literals & Embedded NUL (`\0`)
- Every string literal `"..."` continues to be RFC 3629 UTF-8 validated at compile time (Stage 1) and stored in `.rodata` as `[utf8 bytes..., 0x00]`.
- The trailing `0x00` is **retained in `.rodata`** (1 byte per literal) so static literals remain valid NUL-terminated C strings at zero runtime cost.
- Embedded `\0` (`\0`, `\x00`, `\u{0}`) is allowed because U+0000 is a valid Unicode scalar value; `len_slot` records the exact byte length (`"a\0b"` has `len == 3`, `s[0] == 'a'`, `s[1] == 0`, `s[2] == 'b'`, `str_len s == 3`, and `for c in s` visits `'a'`, `0`, `'b'`).

### 3.2 Interaction with `bytes`
- `bytes` remains a mutable, growable owned byte buffer (`kind == 1`), NOT required to be valid UTF-8 (it holds arbitrary binary payloads: gzip, ELF, Mach-O, TCP frames, etc.).
- Conversion APIs:
  - `bytes_as_str (b:bytes) -> str` (or checked `bytes_to_str`): returns `(bytes_ptr b, bytes_len b)`. Provide `str_from_bytes_unchecked (b:bytes) -> str` (O(1) zero-copy view) and `str_from_utf8 (b:bytes)` (validates with `utf8_is_valid`, returns empty/error on invalid UTF-8).
  - `bytes_push b s`: accepts `s:str` directly as a 1-arg slice (already supported for literals/slices via `__u_expand_slice`!).
  - `str_ptr (s:str) -> i64` and `str_len (s:str) -> i64`: O(1) slot reads (`ptr_slot` and `len_slot`).
  - `str_byte_len (s:str) -> i64`: O(1) alias for `str_len s`.
  - `utf8_len (s:str) -> i64`: O(n) code-point count with 8-byte SWAR ASCII fast path.

### 3.3 Equality, Ordering, `println`, and `fmt`
- `str_eq a b`: when both operands have `kind == KIND_STR`, emits length compare (`a_len == b_len`) followed by `mem_eq a_ptr b_ptr a_len` — O(1) mismatch on differing lengths and **embedded-NUL safe**! Existing 3-arg `str_eq p n "lit"` and 4-arg `str_eq p1 n1 p2 n2` remain supported during migration.
- `==` / `!=` on two `str` values: lowered directly to `str_eq` (content equality, not pointer equality!).
- `println` / `print` / `fmt "hello {s}"`: when `{s}` has `kind == KIND_STR`, writes `(s_ptr, s_len)` directly via `bytes_push` / `io_write` without calling `strlen`! `{s:s}` continues to work for both `str` and legacy raw NUL-terminated pointers.

### 3.4 C Interop (`extern` / `ext`)
- C functions expect NUL-terminated `const char*` (1 register), NOT `(ptr, len)` (2 registers).
- Rules:
  1. Passing a **string literal** `"foo"` to an `ext` parameter of type `i64` / `ptr` passes `ptr_slot` directly (zero copy — trailing NUL is guaranteed in `.rodata`). If the literal contains an embedded `\0`, emit a compile-time warning or error when passed to a C `cstr` parameter.
  2. Passing a **runtime `s:str`** to an `ext` function requires explicit conversion: either pass `(str_ptr s)` and `(str_len s)` to length-delimited C APIs, or `cstr_new s` (allocates `len + 1` bytes + trailing `\0`, checking/rejecting embedded NUL). Implicit passing of `s:str` to a raw C `const char*` is rejected at compile time so subslices (`s[0..3]`, which are NOT NUL-terminated) can never cause buffer over-reads in C!

### 3.5 WebAssembly (`wasm` / `wasi`) & Module Size Impact
- **Linear memory**: String literals live in the passive/active Wasm data segment exactly as today (`[utf8 bytes..., 0x00]`). No descriptor table is added.
- **Params & locals**: Each `str` param/local lowers to two Wasm `i64` (or `i32` under Wasm32 ptr lowering) locals.
- **Returns**:
  - Using Wasm multi-value `(result i64 i64)` adds **0 bytes** of runtime helper code and **0 globals** (just 1 extra byte `0x7E` in the type signature of `-> str` functions).
  - Alternatively, a single mutable global `(global $__ret1 (mut i64) (i64.const 0))` keeps strict MVP Wasm 1.0 compatibility at a fixed cost of **11 bytes** module-wide + 4 bytes per `-> str` return/call site.
- **Module size impact**:
  - For modules that do NOT use `str` slices (e.g. `new-langs-on-convex` `todo.ultra` raw-buffer ABI): **+0 bytes** (completely unaffected!).
  - For typical CLI/WASI modules: net **code-size reduction** because calls to `str_len` (`rid` runtime loop) disappear for every `str` value and become a 2-byte `local.get $len`! Static `.rodata` size changes by **0 bytes**.

### 3.6 Struct Fields (`struct S` vs `struct C S`)
- In default Ultra structs (`struct S (name:str, age:i64)`):
  - A `str` field occupies **2 consecutive 8-byte slots** (16 bytes: `offset + 0 = ptr`, `offset + 8 = len`).
  - `s.name` loads both slots into `(ptr_slot, len_slot)` with `kind = KIND_STR`; `s.name = v` stores both slots.
  - `sizeof S` accounts for the 16-byte `str` field; `offsetof S age == 16`.
- In `struct C S` / `struct C packed S`:
  - `str` is **disallowed** in `struct C` (compile error: `"str slice is not a C ABI type; use explicit ptr:i64 and len:i64 fields"`), keeping `struct C` strictly ABI-compatible with C structs.

### 3.7 `for c in s`, `s[i]`, and `s[lo..hi]`
- `for c in s` / `for i, c in s`: when `s` has `kind == KIND_STR`, `__u_emit_utf8_for` uses `(s_ptr, s_len)` directly — **eliminating the `str_len` call** and preserving embedded `\0` bytes!
- `s[i]`: remains **O(1) byte indexing** (`u8` in `0..255`, bounds-checked against `s_len`, returning `0` on OOB just like `b[i]`), with `range.ultra` BCE using `s_len` as the symbolic upper bound!
- `s[lo..hi]`: byte-range slicing produces a new `str` (`(s_ptr + lo, hi - lo)` clamped/checked to `0..s_len`), with optional `str_slice_checked` asserting `utf8_is_char_boundary` at `lo` and `hi` so UTF-8 validity is preserved by construction!

---

## 4. Phased Migration Plan (Zero Flag-Day Breakage)

Stage 2 MUST be landed in four independently green, fixpoint-verified commits (never half-landed):

1. **Phase 2A — `OP_RET2` / `OP_CALL_RET2` backend support**:
   - Add 2-value return IR opcode and implement across all 7 native backends, Wasm/WASI, C99, VM, `verify.ultra`, and `range.ultra`.
   - Zero syntax/semantic changes to existing code; verified by dedicated compiler tests + `S2==S3` fixpoint.
2. **Phase 2B — Explicit `:str` type (`KIND_STR = 12`) opt-in**:
   - Typing a parameter, local, return, or struct field as `:str` activates the 2-slot `(ptr, len)` representation.
   - Untyped bindings `s = "lit"` temporarily retain legacy `i64` pointer compatibility (with a deprecation lint) so all 386 existing files keep compiling cleanly.
   - `str_len`, `str_ptr`, `str_eq`, `==`, `!=`, `fmt`, `println`, `bytes_push`, `io_write`, `s[i]`, `s[lo..hi]`, and `for c in s` all dispatch cleanly on `KIND_STR`.
3. **Phase 2C — Repo-wide migration**:
   - Migrate `lib/`, `examples/`, and `tests/` functions accepting `(p, n)` string pairs to `s:str` where idiomatic, and convert `cstr` callers at syscall/FFI boundaries explicitly.
   - Update `lib/std/str.ultra` and `lib/std/utf8.ultra` with primary `s:str` entrypoints while keeping `*_slice (p, n)` wrappers.
4. **Phase 2D — Default string literals to `str`**:
   - Flip untyped `s = "lit"` to infer `KIND_STR` by default; `ptr_read_u8 "lit" i` and `"lit" + off` require explicit `str_ptr` or `s[i]`.
   - Update `ultra spec`, `ultrac spec`, and bootstrap seed once fixpoint-verified across all 10 targets.
