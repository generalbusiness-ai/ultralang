# RFD 0028: Explicit Struct Memory Layout Control & Compile-Time Introspection

- **Status:** Accepted (Slice 1 implemented; `volatile` & bitfields deferred to Slice 2)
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
| `union` | All fields placed at offset `0`; `size = align_up(max(max_field_size, size_param), align)` | Mutually exclusive with `transparent` |
| `transparent` | Single-field newtype with the field's exact `size`, `align`, and offset `0` | Must have **exactly 1 field**; mutually exclusive with `union`, `align(N)`, `size(N)`, `C packed`, and per-field `@ offset` / `align(N)` |
| `C` / `C packed` | C-ABI fixed field order + `bytes` overlay auto-unwrap + embedded `struct C` value fields (`packed` sets default field align to `1`) | Unchanged (`struct packed S` without `C` remains rejected) |

**Why `struct(union)` instead of a separate `union` keyword?**
1. Preserves UltraLang's minimal top-level keyword set (zero risk of breaking user identifiers named `union`).
2. Composes orthogonally with every struct modifier for free: `struct(union) C Reg`, `struct(union, align(16), size(64)) Packet`, `struct(linear, union) C Handle`, `size_of`/`align_of`/`offset_of`, `alloc`, `view`, and `ultrac check --print-layout`.

### 2.2 Per-Field Modifiers

In both multiline and single-line field lists:

```
field: Type [align(N)] [@ offset]
```

(`align(N)` and `@ offset` may appear in either order after `Type`.)

- **`align(N)`**: raises this field's alignment to `max(natural_field_align, N)` (`N` must be a power of two `>= 1`) and raises the struct's alignment accordingly.
- **`@ offset`**: places this field at exact byte offset `offset` (integer literal or scalar `const` expression, `offset >= 0`).
  - **Fail-closed checks:**
    - Rejected with `struct C` (`@ offset` specifies manual layout rather than C ABI layout).
    - Rejected with `transparent`.
    - Rejected if `offset < 0`.
    - Rejected if field `align(N)` is also specified and `(offset & (N - 1)) != 0`.
    - Rejected if any two fields have overlapping byte ranges `[off_i, off_i + sz_i)` and `[off_j, off_j + sz_j)` (unless `union` is set).
    - Rejected if `offset + fsz > size(N)`.
    - Unaligned 8-byte fields (`(offset & 7) != 0`) automatically lower via width-safe `ptr_read_i64`/`ptr_write_i64` (`fw = 7`) so all 10 targets remain sound.

## 3. Deterministic Layout Algorithm

For a struct `S` with modifiers `(repr_m, req_align, req_size, is_union, is_transparent)`:

1. Validate modifier exclusions (`union` vs `transparent`; `transparent` vs `align`/`size`/`packed`; `req_align` power of two; `req_size >= 1`).
2. For each field `i` in declaration order:
   - Determine natural `(fsz, fal, fw)` from its type: narrow scalars `u8`/`i8` `(1, 1, sw)`, `u16`/`i16` `(2, 2, sw)`, `u32`/`i32` `(4, 4, sw)`, fixed arrays `[T; N]` `(esz*N, esz, 8)`, embedded `struct C` in `struct C` `(sub_sz, sub_al, 8)`, and `i64`/`u64`/`f64`/handles/pointers `(8, 8, 0)` (or `fw = 7` in `struct C`).
   - If `C packed`, set `fal = 1` before applying any explicit per-field `align(N)`.
   - If per-field `align(N)` is present, validate power of two and set `fal = max(fal, N)`.
   - Determine field offset `off`:
     - If `is_union`: `off = explicit_off` if `@ offset` given, else `0`.
     - Else if `@ offset` given: validate `repr_m == 0`, `!is_transparent`, `off >= 0`, and alignment if explicit `align(N)` given; advance `cur_off = max(cur_off, off + fsz)`.
     - Else: `off = align_up(cur_off, fal)`; `cur_off = off + fsz`.
   - If `fw == 0 && (off & 7) != 0`, upgrade `fw = 7` for unaligned 8-byte access safety.
   - Update `max_al = max(max_al, fal)` and `max_end = max(max_end, off + fsz)`.
3. If `is_transparent`: verify field count `== 1`; set `align = max_al`, `size = fsz`, return.
4. If `!is_union`: verify no two fields overlap (`off_i < off_j + sz_j && off_j < off_i + sz_i`).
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

## 5. Deferred to Slice 2

### 5.1 `volatile` (MMIO Field Access)
- **Proposed syntax:** per-field `volatile` keyword (`reg: u32 volatile @ 0x04`).
- **Why deferred:** Truly sound MMIO semantics require a dedicated non-elidable, non-reorderable `OP_VOLATILE_LOAD`/`OP_VOLATILE_STORE` pair across all 5 backends (ARM64, x86-64, Wasm, RISC-V, C99), plus opt-out hooks in `range.ultra`, `arm64.ultra`/`x86_64.ultra` peephole caches (`cache_slot`/`st_slot`/load-reuse), and CSE. Threading volatile barriers cleanly across all backends is best done in its own focused backend slice rather than faked as a no-op hint.

### 5.2 Bitfields (`name: u8 : 3`)
- **Proposed syntax:** `field: <unsigned_or_signed_int> : <bit_width>` (e.g. `version: u8 : 4`, `ihl: u8 : 4`, `flags: u16 : 3`).
- **Proposed semantics (Slice 2):**
  - Pack consecutive bitfields LSB-first into storage units of their declared integer width (crossing a unit boundary starts a new unit unless `C packed`).
  - Zero-extend unsigned bitfields (`(unit >> bit_off) & ((1 << W) - 1)`); sign-extend signed bitfields (`(unit << (64 - bit_off - W)) >> (64 - W)`).
  - Reject `W == 0`, `W > width_bits(T)`, `@ offset` on a bitfield, and `offset_of` on a non-byte-aligned bitfield.
  - Lower directly in `ir.ultra` to shift/mask RMW operations over the underlying storage unit without adding backend opcodes.
