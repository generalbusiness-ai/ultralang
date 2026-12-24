# RFD 0028: Explicit Struct Memory Layout Control & Compile-Time Introspection

- **Status:** Accepted & Implemented (`align(N)`, `size(N)`, `transparent`, per-field `align(N)` / `@ offset` / `: W` bitfields / `volatile`, `comptime assert`, `--print-layout`; `union` held pending sum-types eval)
- **Authors:** UltraLang Team
- **Date:** 2026-12-24

## 1. Motivation

UltraLang agents write hardware descriptors, DMA rings, binary file headers, network packets, cache-line-isolated concurrent structures, and C-ABI wrappers directly in pure UltraLang without a C compiler. Prior to this RFD, `struct` only supported:

```
struct[(linear)] [C [packed]] Name [(fields...)]
```

That covered natural-width layout (default `struct`), C-ABI layout (`struct C`), and align-1 layout (`struct C packed`), plus `sizeof`/`offsetof`. Agents still lacked orthogonal, fail-closed controls for:

- Raising struct alignment to cache-line or page boundaries (`align(64)`).
- Enforcing exact/minimum padded struct sizes for hardware descriptors (`size(64)`).
- Tagged-union/register overlays where all fields share offset 0 (`union`).
- Zero-overhead single-field newtypes (`transparent`).
- Explicit per-field byte offsets (`field: T @ offset`) and per-field alignment (`field: T align(N)`).
- Compile-time layout assertions (`comptime assert offset_of(S, x) == 16`) and a CLI layout dumper (`ultrac check --print-layout`).

## 2. Syntax & Orthogonal Parameter Set

### 2.1 Struct Header Grammar

```
struct[(<param>, ...)] [C [packed]] Name [(fields...)]
```

All struct modifiers compose inside a single comma-separated, order-independent `struct(...)` list (duplicates rejected):

| Modifier | Meaning | Constraints / Fail-Closed Rules |
|---|---|---|
| `linear` | Must-consume linear handle (unchanged) | Composes with any layout modifier |
| `align(N)` | Raise struct alignment to `max(natural_align, N)` | `N` must be a power of two (`>= 1`); rounds total size to a multiple of `align_of(S)` |
| `size(N)` | Minimum / exact total size `N` bytes (zero-padded tail) | `N >= 1`; error if any field ends past `N` or if `N % align_of(S) != 0` |
| `transparent` | Single-field newtype with the field's exact `size`, `align`, and offset `0` | Must have **exactly 1 non-bitfield field**; mutually exclusive with `align(N)`, `size(N)`, `C packed`, and per-field `@ offset` / `align(N)` |
| `C` / `C packed` | C-ABI fixed field order + `bytes` overlay auto-unwrap + embedded `struct C` value fields (`packed` sets default field align to `1`) | Unchanged (`struct packed S` without `C` remains rejected) |

### 2.2 Per-Field Modifiers

In both multiline and single-line field lists:

```
field: Type [: bit_width] [volatile] [align(N)] [@ offset]
```

(Modifiers may appear in any order after `Type`.)

- **`: bit_width`**: LSB-first bitfield on an integer scalar type (`u8..i64`, `1 <= W <= width_bits(T)`). Consecutive bitfields of matching storage-unit byte size pack LSB-first into the same unit until overflowing; non-byte-aligned bitfields reject `offset_of`; bitfields reject `align(N)`, `@ offset`, and `struct(transparent)`; statically knowable out-of-range constants fail at compile time. Lowered to shift/mask RMW in IR across all 10 targets and the VM.
- **`volatile`**: MMIO field access lowered via dedicated opaque volatile builtins (`220..227`) that are never elided, cached, hoisted, or reordered by IR optimizers (`range.ultra`), backend peepholes (ARM64/x86-64/Wasm stack-forwarding), or C99 (`*(volatile T*)`). Composes with `@ offset`, `align(N)`, and bitfields; rejected on inline `[T; N]` / embedded `struct C` fields.
- **`align(N)`**: raises this field's alignment to `max(natural_field_align, N)` (`N` must be a power of two `>= 1`) and raises the struct's alignment accordingly.
- **`@ offset`**: places this field at exact byte offset `offset` (integer literal or scalar `const` expression, `offset >= 0`).
  - **Fail-closed checks:**
    - Rejected with `struct C` (`@ offset` specifies manual layout rather than C ABI layout).
    - Rejected with `transparent`.
    - Rejected if `offset < 0`.
    - Rejected if field `align(N)` is also specified and `(offset & (N - 1)) != 0`.
    - Rejected if any two fields have overlapping byte ranges `[off_i, off_i + sz_i)` and `[off_j, off_j + sz_j)`.
    - Rejected if `offset + fsz > size(N)`.
    - Unaligned 8-byte fields (`(offset & 7) != 0`) automatically lower via width-safe `ptr_read_i64`/`ptr_write_i64` (`fw = 7`) so all 10 targets remain sound.

## 3. Deterministic Layout Algorithm

For a struct `S` with modifiers `(repr_m, req_align, req_size, is_transparent)`:

1. Validate modifier exclusions (`transparent` vs `align`/`size`/`packed`; `req_align` power of two; `req_size >= 1`).
2. For each field `i` in declaration order:
   - Determine natural `(fsz, fal, fw)` from its type: narrow scalars `u8`/`i8` `(1, 1, sw)`, `u16`/`i16` `(2, 2, sw)`, `u32`/`i32` `(4, 4, sw)`, fixed arrays `[T; N]` `(esz*N, esz, 8)`, embedded `struct C` in `struct C` `(sub_sz, sub_al, 8)`, and `i64`/`u64`/`f64`/handles/pointers `(8, 8, 0)` (or `fw = 7` in `struct C`).
   - If `C packed`, set `fal = 1` before applying any explicit per-field `align(N)`.
   - If bitfield (`: W`): validate scalar integer type, `1 <= W <= fsz*8`, no `transparent`/`align`/`@ offset`; pack LSB-first into the active storage unit of equal byte size if space remains, otherwise open a new aligned unit.
   - If per-field `align(N)` is present, validate power of two and set `fal = max(fal, N)`.
   - Determine field offset `off`:
     - If `@ offset` given: validate `repr_m == 0`, `!is_transparent`, `off >= 0`, and alignment if explicit `align(N)` given; advance `cur_off = max(cur_off, off + fsz)`.
     - Else: `off = align_up(cur_off, fal)`; `cur_off = off + fsz`.
   - If `fw == 0 && ((off & 7) != 0 || is_volatile)`, upgrade `fw = 7` for unaligned/volatile 8-byte access safety.
   - Update `max_al = max(max_al, fal)` and `max_end = max(max_end, off + fsz)`.
3. If `is_transparent`: verify field count `== 1`; set `align = max_al`, `size = fsz`, return.
4. Verify no two fields overlap (`off_i < off_j + sz_j && off_j < off_i + sz_i`).
5. Compute final alignment: `final_al = max(max_al, req_align)` (or `8` for an empty default struct without `req_align`).
6. Compute natural padded size:
   - If `repr_m == 2 && req_align == 0`: `nat_sz = max(max_end, 1)` (unpadded `C packed`).
   - Else: `nat_sz = align_up(max_end, final_al)` (empty default struct: `max(final_al, 8)` if no `req_size`).
7. If `req_size > 0`:
   - Verify `req_size >= max_end` and `(req_size & (final_al - 1)) == 0`; set `final_sz = req_size`.
   - Else `final_sz = nat_sz`.

## 4. Compile-Time Introspection, `comptime assert`, and `--print-layout`

- **Introspection builtins** (available both in runtime expressions and compile-time `const` / `comptime const` / `comptime assert` expressions, in both `f(S)` and `f S` forms):
  - `size_of(S)` / `sizeof(S)` / `sizeof S` → byte size of `S`.
  - `align_of(S)` / `alignof(S)` / `alignof S` → byte alignment of `S`.
  - `offset_of(S, field)` / `offsetof(S, field)` / `offsetof S field` → byte offset of `field` in `S`.
- **`comptime assert <expr>`:**
  - Allowed at top level (immediately after struct definitions) and inside function bodies.
  - Evaluates `<expr>` via the compiler's constant evaluator; fails compilation immediately if the result is `0`.
  - Example: `comptime assert size_of(Desc) == 64 && align_of(Desc) == 64 && offset_of(Desc, flags) == 12`.
- **CLI layout diagnostic:**
  - `ultrac check --print-layout <file.ultra>` dumps all struct layouts (size, align, modifiers, field byte spans `[start..end)`, sizes, alignments, and padding gaps).
  - `ultrac check --print-layout <StructName> <file.ultra>` or `--print-layout=<StructName>` filters to a single struct (failing closed if unknown).

## 5. Slice 2 Implementation Notes (`volatile` & Bitfields)

### 5.1 `volatile` (MMIO Field Access — Implemented)
- **Syntax:** per-field `volatile` keyword (`reg: u32 volatile @ 0x04`, `irq: u8 : 1 volatile`).
- **Lowering:** Dedicated opaque volatile memory builtins (`220..223` reads, `224..227` writes) across all 5 backends (ARM64, x86-64, RISC-V, Wasm, C99) and the VM. Excluded from CSE/LICM/DCE/Wasm stack-forwarding (`elide_fwd`), flushing ARM64/x86-64 store/load caches on every access, and emitting true `*(volatile T*)` casts in C99.

### 5.2 Bitfields (`name: u8 : 3` — Implemented)
- **Syntax:** `field: <int_type> : <bit_width>` (e.g. `version: u8 : 4`, `ihl: u8 : 4`, `delta: i8 : 5`, `flags: u16 : 3`).
- **Semantics:**
  - Pack consecutive bitfields of equal storage-unit byte size LSB-first into storage units of their declared integer width (crossing a unit boundary starts a new unit; `C packed` lowers unit alignment to `1`).
  - Zero-extend unsigned bitfields (`(unit >>> bit_off) & mask`); sign-extend signed bitfields (`(unit << (64 - bit_off - W)) >> (64 - W)`).
  - Fail closed on `W == 0`, `W > width_bits(T)`, non-integer types, `@ offset` / `align(N)` on a bitfield, bitfields inside `struct(transparent)`, `offset_of` on non-byte-aligned bitfields, and out-of-range static constants.
  - Lowered purely in `ir.ultra` to shift/mask RMW operations (routing through volatile builtins when combined with `volatile`).

## 6. Pending Eval (Held — Not Implemented Yet): `union`

Unions are **intentionally held** pending the sum-types evaluation (`evals/sum-types/`) comparing `struct(union)` against Rust-style payload enums (`enum Shape (Circle(r: f64), Rect(w: f64, h: f64), Empty)`). The compiler currently rejects `struct(union)` fail-closed.

### Proposed Design (Pending Eval Decision)
- **Syntax:** `struct(union) [C [packed]] Name` (orthogonal modifier rather than a separate `union` top-level keyword, avoiding keyword collision and composing with `linear`, `align(N)`, `size(N)`, `C`, `alloc`, and `--print-layout`).
- **Semantics (if approved for C-ABI/hardware overlays):** All fields default to offset `0` (explicit `@ offset` sub-overlays permitted); `align = max(max_field_align, align(N))`; `size = align_up(max(max_field_size, size(N)), align)`; mutually exclusive with `transparent`.
