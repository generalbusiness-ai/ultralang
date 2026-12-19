# RFD0004 - Self-Hosting Compiler in `std/` (Zero-New-IR Bootstrap)

- Feature Name: `std-self-hosting-compiler`
- Status: Implemented (Stage 2 Self-Hosting Fixed-Point Achieved)
- Author: `leostera`
- Start Date: `2026-12-19`
- Updated: `2026-12-19`

## Summary

Move the self-hosting UltraLang compiler, cryptographic content hasher, and code generators
into pure-UltraLang standard library modules (`use std/blake3`, `use std/arm64`, `use std/ultra`)
with **zero new IR opcodes, zero new C runtime code, and zero external library dependencies**.
Any running UltraLang program can `use std/ultra` to parse, statically check, canonically format,
BLAKE3-hash, live-evaluate, live-hot-swap with state preservation, rollback, emit AArch64 machine
code, and compile standalone native executables from UltraLang source at runtime.

## Motivation

Keeping the core language IR small and frozen while placing the compiler inside `std/` unlocks
**live reflective self-extension**:

1. **In-process language extension:** An agent operating on a running UltraLang program that embeds
   `std/ultra` can `swap` the compiler passes themselves (adding desugarings, checks, or backends)
   without restarting the process or losing live state.
2. **Safe rollback:** Invalid compiler edits fail static verification before activation and leave
   the active epoch untouched; valid edits snapshot the prior epoch for atomic `ultra_rollback`.
3. **Zero core-language bloat:** `std/blake3`, `std/arm64`, and `std/ultra` compile cleanly on
   native JIT/AOT and require zero changes to `ultra-ir`'s wire format or `ultra pull`.

## Design

### 1. `std/blake3` (`std/blake3.ultra`)
Full spec-compliant pure-UltraLang BLAKE3 implementation (single-chunk and arbitrary multi-chunk
Merkle tree hashing):
- `blake3_hash (ptr, len, out32_ptr) -> i64`
- `blake3_hex (ptr, len) -> bytes`
- `blake3_bytes_hex (b:bytes) -> bytes`

### 2. `std/arm64` (`std/arm64.ultra`)
Pure-UltraLang AArch64 machine-code encoder targeting AAPCS64:
- Instruction emission and branch backpatching (`arm64_emit`, `arm64_patch_u32`)
- Minimal 64-bit immediate materialization (`arm64_mov_imm64`)
- 64-bit ALU, shifts, comparisons, `cset`/`csel`, branches (`b`, `b.cond`, `cbz`, `cbnz`, `bl`, `blr`, `ret`),
  memory loads/stores (`ldr`/`str`/`ldrb`/`strb`), and stack frames (`arm64_prologue`, `arm64_epilogue`).

### 3. `std/ultra` (`std/ultra.ultra`)
Self-contained compiler + live runtime built on a 3-address register IR (4 `i64` words per
instruction: `[op, dst, a, b]`):
- **Frontend & Checker (`ultra_compile`):** Two-pass tokenizer + precedence-climbing parser
  supporting `state`/`reg`, `fn`/`io`, full infix precedence, unary ops, compound assignments
  (`+=`, `-=`, `*=`, `|=`, `&=`, `^=`, `<<=`, `>>=`), prefix ops, `if`/`elif`/`else`, inline
  `if..then..else..end`, `while`, `for`, `break`, `continue`, `return`, recursion, and static checks
  (duplicate definitions/params, undefined identifiers, call arity, literal divide-by-zero).
- **Canonical Format & Content Hash (`ultra_format`, `ultra_hash`):** Deterministic IR formatting
  hashed via `std/blake3` (desugared equivalents produce identical content hashes).
- **Live Reflective VM (`ultra_call0..3`, `ultra_swap`, `ultra_rollback`, `ultra_reg_get/set`):**
  Executes compiled functions in-process while preserving live `reg` state across atomic swaps and
  rollbacks.
- **Self-Hosted Backends (`ultra_emit_c`, `ultra_build_exe`, `ultra_emit_arm64`):**
  - C99 emitter + `proc_exec cc -O2` produces standalone native executables directly from inside a
    running UltraLang program.
  - Direct AArch64 backend emits real machine code via `std/arm64` with automatic branch backpatching.

## Stage 2 Self-Hosting Bootstrap (Implemented & Fixed-Point Verified)

`std/ultra.ultra` now supports the full pure-UltraLang systems subset required to compile
`std/blake3.ultra`, `std/arm64.ultra`, and `std/ultra.ultra` itself with **zero new core IR opcodes**
and **zero host C runtime changes**:

- **Language & Type Support:** `const` arrays (`const NAME = [...]`, `const_get`, `const_len`),
  `struct ... end` with `alloc`/`new` and `s.field` read/write/compound assigns, typed params &
  locals (`bytes`, `vec`, `map`, `i64[]`, `u8[]`, `i32[]`, structs), `array <ty> <n>`, indexed
  reads/writes/compound assigns (`b[i]`, `v[i]`, `a[i]`), `"..."` string literals with escapes,
  char & hex literals (`_` separators), `for_lines`, `use` directives, top-level `test ... end`,
  `assert`/`assert_eq`, and 62 runtime builtins (`bytes_*`, `vec_*`, `map_*`, `ptr_*`, `buf_*`,
  `io_*`, `file_*`, `path_remove`, `arg_*`, `proc_exec`, `mem_*`, `parse_i64`, `str_eq`, `exit`).
- **Self-Hosted C99 AOT Backend (`ultra_emit_c`, `ultra_build_exe`):** Emits standalone C99 with
  inline `UBytes`/`UVec`/`UMap`/OS helpers matching `STATIC_RT_C` semantics and compiles via `cc -O2`.
- **Verified Fixed-Point (`crates/ultra-jit/tests/std_bootstrap_e2e.rs`):**
  - `stage2_self_compiled_std_blake3_exact_test_vectors` (official `""`, `"abc"`, 1025B, 5000B vectors)
  - `stage2_self_compiled_std_arm64_exact_machine_code` (bit-for-bit match vs host Cranelift AOT)
  - `stage2_self_compiled_structs_bytes_vec_map_const_os`
  - `stage2_to_stage3_true_self_hosting_fixed_point`: Stage 1 compiles Stage 2, Stage 2 compiles
    Stage 3 with **bit-for-bit identical emitted C99 and 64-char BLAKE3 canonical IR hashes**, and
    Stage 3 compiles `std/blake3.ultra` passing official test vectors.

## Future Stage 3 (Direct Native Self-Hosting Without `cc`)

All compilation, hashing, checking, formatting, VM execution, C99 AOT builds, ARM64 code emission,
and Stage 1 → Stage 2 → Stage 3 fixed-point bootstrapping work today with zero IR changes. Future
direct-native self-hosting (eliminating `cc` entirely) requires extending `ultra_emit_arm64` to emit
Mach-O/ELF object binaries directly (or adding a single `call_ptr` primitive for in-process `MAP_JIT`
execution).
