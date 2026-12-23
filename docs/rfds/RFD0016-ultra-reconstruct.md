# RFD 0016: `ultra reconstruct` (`ultralift`) — Pure-Ultra Native Binary Lifter

- **Status:** Implemented (Milestone 2 — Whole-Binary ARM64 Mach-O Lifting with Indirect Dispatch, Atomics, 128-bit NEON SIMD, Chained Fixups, and Portable `libSystem.B.dylib` Shims)
- **Package:** `lib/ultralift/` (`macho.ultra`, `arm64_decode.ultra`, `audit.ultra`, `simd_rt.ultra`, `shims_rt.ultra`, `lifter.ultra`)
- **CLI Route:** `ultra reconstruct <binary> [-o out.ultra] [--fn <symbol|0xaddr>] [--audit]` (`lib/cli/reconstruct_cmd.ultra`)

## 1. Motivation

`ultra pull` recovers verified embedded `UPUL` source capsules from Ultra-compiled artifacts. It cannot recover code from **foreign native binaries** compiled by other toolchains (Clang, LLVM-based AOT compilers, C, etc.) or stripped native binaries that carry no source capsule.

`ultra reconstruct` (backed by the reusable `lib/ultralift/` library) lifts compiled native ARM64 Mach-O machine code directly into **runnable, self-contained, 100% pure UltraLang (`.ultra`) source**. Once lifted into `.ultra`, UltraLang's zero-`cc` compiler (`ultrac`) cross-compiles the reconstructed program to any of UltraLang's 10 targets: macOS ARM64/x86_64/universal, Linux ARM64/x86_64/RISC-V64, Windows ARM64/x86_64, Wasm, and WASI.

The entire lifter — Mach-O parser, dyld chained fixups resolver, ARM64 scalar + atomic + NEON decoder, bitmask immediate evaluator, CFG + jump-table recovery, virtual memory & POSIX shim runtime emitter, and instruction coverage auditor — is written in 100% pure UltraLang with zero Rust, C, Python, or external disassembler dependencies.

## 2. Architecture

### 2.1 `lib/ultralift/macho.ultra` — Fail-Closed 64-bit ARM64 Mach-O Parser
Validates and parses `MH_MAGIC_64` (`0xfeedfacf`), `CPU_TYPE_ARM64` (`0x0100000c`), `MH_EXECUTE` (`2`):
- **`LC_SEGMENT_64` (`0x19`):** Segments (`__PAGEZERO`, `__TEXT`, `__DATA_CONST`, `__DATA`, `__LINKEDIT`) and sections (`__text`, `__stubs`, `__init_offsets`, `__cstring`, `__const`, `__data`, `__bss`, `__got`, `__thread_vars`, `__thread_data`, `__thread_bss`) with strict bounds checks on all file and virtual spans.
- **`LC_MAIN` (`0x80000028`) / `LC_UNIXTHREAD` (`0x05`):** Entry point resolution, validated to lie 4-byte aligned inside `__TEXT,__text`.
- **`LC_SYMTAB` (`0x02`) & `LC_DYSYMTAB` (`0x0b`):** Defined symbol tables (by name and by virtual address) plus indirect symbol table mapping for `__TEXT,__stubs` external dylib call sites.
- **`LC_FUNCTION_STARTS` (`0x26`):** ULEB128 delta stream decoding for exact function boundary discovery even in stripped release binaries.
- **`LC_DYLD_CHAINED_FIXUPS` (`0x80000034`):** Parses `DYLD_CHAINED_IMPORT`, `DYLD_CHAINED_PTR_64`, and `DYLD_CHAINED_PTR_64_OFFSET` chains to resolve static rebases (vtables, function-pointer tables) and binds (GOT entries, `__thread_vars` TLS thunks) into virtual memory and synthetic stub VAs.
- **`__TEXT,__init_offsets` & TLS:** Resolves static initializers and contiguous `__thread_data`/`__thread_bss` offsets for single-threaded portable TLS (`__tlv_bootstrap`).
- **`LC_LOAD_DYLIB` / `LC_LOAD_WEAK_DYLIB` / `LC_REEXPORT_DYLIB`:** Imported shared library inventory.

Malformed headers, unsupported architectures/filetypes, truncated load commands, and out-of-bounds spans fail closed with explicit diagnostics.

### 2.2 `lib/ultralift/arm64_decode.ultra` — A64 Scalar, Atomic & 128-bit NEON Decoder
Decodes 32-bit little-endian ARM64 instructions into `Arm64Insn` (`enum Arm64Op`), including exact ARMv8-A `DecodeBitMasks(sf, N, immr, imms)`:
- **Scalar Integer & Bitfield:** `ADD`/`ADDS`/`SUB`/`SUBS` (imm12/lsl12, shifted reg, extended reg), `ADC`/`ADCS`, `SBC`/`SBCS` (`NGC`/`NGCS`), `MADD`/`MSUB`/`SMADDL`/`SMSUBL`/`UMADDL`/`UMSUBL`/`SMULH`/`UMULH`, `UDIV`/`SDIV`, `AND`/`ANDS`/`ORR`/`EOR`/`BIC`/`ORN`/`EON`, `MOVZ`/`MOVN`/`MOVK`, `UBFM`/`SBFM`/`BFM`, `EXTR`, `LSLV`/`LSRV`/`ASRV`/`RORV`, `REV`/`REV32`/`REV16`/`RBIT`/`CLZ`/`CLS`, `ADR`/`ADRP`.
- **Scalar Memory:** `LDR`/`LDRB`/`LDRH`/`LDRSB`/`LDRSH`/`LDRSW`, `STR`/`STRB`/`STRH` (unsigned offset, unscaled signed 9-bit `LDUR`/`STUR`, pre/post-index, register-offset, PC-relative literal), `LDP`/`STP`/`LDPSW`/`LDNP`/`STNP`.
- **Compare, Select & Control Flow:** `CMP`/`CMN`, `CSEL`/`CSINC`/`CSINV`/`CSNEG`, `CCMP`/`CCMN`, `B`, `BL`, `B.cond`, `CBZ`/`CBNZ`, `TBZ`/`TBNZ`, `RET`, **`BR`**, **`BLR`**, `SVC`, `NOP`/hints/barriers (`DMB`/`DSB`/`ISB`/`CLREX`), `BRK`, `UDF`.
- **Atomics & Exclusives (Sequential Virtual-Memory Semantics):** `LDAR`/`LDARB`/`LDARH`, `STLR`/`STLRB`/`STLRH`, `LDXR`/`LDAXR`/`STXR`/`STLXR`, `LDAPR`/`LDAPRB`/`LDAPRH`, LRCPC2 `LDAPUR*`/`STLUR*`, `CAS`/`CASA`/`CASL`/`CASAL` (`B`/`H`/`W`/`X`), and LSE RMW `LDADD`/`LDCLR`/`LDEOR`/`LDSET`/`SWP` (`A`/`L`/`AL`, `B`/`H`/`W`/`X`).
- **128-bit Advanced SIMD / NEON (`v0..v31`):**
  - Vector loads/stores (`LDR`/`STR`/`LDUR`/`STUR`/`LDP`/`STP`/literal/reg-offset for `B`/`H`/`S`/`D`/`Q`).
  - GPR transfers (`FMOV`, `DUP` general, `INS`/`MOV` lane, `UMOV`, `SMOV`) and modified immediates (`MOVI`).
  - Bitwise & 3-same integer ALU (`AND`, `BIC`, `ORR`/`MOV`, `ORN`, `EOR`, `BSL`, `BIT`, `BIF`, `EOR3`, `ADD`, `SUB`, `MUL`, `MLA`, `MLS`, `ADDP`, `UQADD`, `UQSUB`, `UMIN`/`UMAX`/`SMIN`/`SMAX`, `USHL`/`SSHL`) and comparisons (`CMEQ`, `CMTST`, `CMGT`, `CMGE`, `CMHI`, `CMHS`).
  - Unary/misc (`REV64`, `CNT`, `NOT`/`MVN`, `CMEQ`/`CMLT`/`CMGT`/`CMGE`/`CMLE #0`, `NEG`, `XTN`/`XTN2`, `SHLL`/`SHLL2`), reductions (`ADDV`, `UADDLV`, scalar `ADDP.2D`), shifts (`SHL`, `USHR`, `SSHR`, `SHRN`/`SHRN2`, `USHLL`/`SSHLL`), permutes (`EXT`, `TBL`/`TBX`, `UZP1`/`UZP2`/`ZIP1`/`ZIP2`/`TRN1`/`TRN2`), and widening adds (`UADDL`/`UADDW`/`SADDL`/`SADDW`).
- **Honest Fail-Closed Classification:** Unimplemented FP arithmetic (`FDIV`/`FADD`/etc.), crypto extensions, system register accesses (`MRS`/`MSR`), and unknown opcodes remain rejected with exact `0x<va>: 0x<word>: <reason>`.

### 2.3 `lib/ultralift/lifter.ultra`, `simd_rt.ultra`, `shims_rt.ultra` — Whole-Binary Lifter
1. **Worklist Function, Jump-Table & Indirect Target Discovery:**
   - Seeds `_main`, `__TEXT,__init_offsets` constructors, and rebased code pointers from `LC_DYLD_CHAINED_FIXUPS`, plus `ADRP+ADD` / `ADR` references to `LC_FUNCTION_STARTS` entries.
   - Recognizes LLVM ARM64 relative jump tables (`adrp+add`, `adr`, `ldrb`/`ldrh`, `add lsl #2`, `br`) to discover intra-function switch targets cleanly.
   - Separates intra-function branches from inter-function tail calls (including conditional tail calls) and maps `BR`/`BLR` to O(log N) balanced binary-tree `__ul_dispatch` / per-function `va2b` dispatchers.
2. **Portable Virtual Memory, SIMD & `libSystem.B.dylib` Shim Runtime:**
   - Flat portable arena (`UlState`) covering loaded image segments (compact 512-byte hex chunks + chained fixup patches), 1 MiB stack, dynamic 16-byte aligned heap + anonymous/file-backed `mmap`, contiguous TLS (`__tlv_bootstrap`), and `v0..v31` 128-bit alias-safe NEON register file (emitted on demand only when SIMD is used).
   - Marshals host `argc`/`argv` into virtual memory at startup (`__ul_init_argv`) and invokes `__init_offsets` constructors prior to `_main`.
   - Maps core `libSystem.B.dylib` symbols (`malloc`/`calloc`/`realloc`/`free`/`posix_memalign`/`mmap`/`munmap`, `memcpy`/`memmove`/`memset`/`bzero`/`memcmp`/`memchr`/`strlen`/`strcmp`/`strncmp`, `open`/`openat`/`read`/`pread`/`write`/`writev`/`close`/`lseek`/`fstat`/`stat`/`fstatat`/`fcntl`/`fflush`/`fwrite`/`fputs`/`dprintf`/`isatty`, `___error`/`__NSGetEnviron`/`getenv`/`clock_gettime*`/`__exit`/`abort`, and single-threaded POSIX/Mach stubs) onto 100% portable UltraLang builtins (`file_read`, `file_size`, `io_read`, `io_write`, `env_get`, `clock_ns`, `arg_count`/`arg_ptr`/`arg_len`) that execute identically across native macOS/Linux and WASI.
   - Unmodeled dylib stubs fail closed at lift time (for direct calls) or runtime (`exit 138` for unmodeled indirect targets).
3. **Syscall Lifting Boundary (`svc #0x80`):** Standalone static binaries continue to lift macOS `svc #0x80` BSD syscalls directly (`exit`, `read`, `write`, `open`, `close`, `mmap`) without emitting unused SIMD or dylib shim code.

### 2.4 `lib/ultralift/audit.ultra` — Coverage Auditor (`--audit`)
Scans the entire `__TEXT,__text` section of any ARM64 Mach-O binary and reports segment/section geometry, dylib imports, stub counts, function counts, decoded & liftable coverage (`%`) across scalar, indirect, atomic, and NEON SIMD categories, plus unliftable breakdowns and sample unknown opcodes.

## 3. CLI Contract

```sh
ultra reconstruct <binary> [-o <new-out.ultra>] [--fn <symbol|0xaddr>] [--audit]
```

- Output defaults to stdout; `-o` enforces create-new exclusive artifact creation (`ultra_write_artifact_new`, mode `0644`, never overwrites existing files or clobbers the input binary).
- Exit codes: `0` success, `1` parse/lift/write failure, `2` CLI usage error.

## 4. Honest Milestone 2 Boundaries & Roadmap

- **Supported in Milestone 2:** Whole-binary 64-bit ARM64 `MH_EXECUTE` Mach-O lifting including foreign LLVM-compiled CLI executables with `LC_DYLD_CHAINED_FIXUPS`, macOS TLS, `__init_offsets`, indirect `BR`/`BLR` + LLVM jump tables, LSE/LRCPC2/CAS atomics, 128-bit integer NEON SIMD, `argc`/`argv` marshaling, and portable `libSystem.B.dylib` POSIX shims — cross-compilable to all 10 UltraLang targets and verified bit-identical across macOS ARM64, macOS x86-64 (Rosetta 2), and WASI.
- **Explicitly Rejected (Fail-Closed):**
  - Non-ARM64 or non-Mach-O binaries (ELF/PE/x86_64 frontends planned for Milestone 3).
  - Unimplemented floating-point arithmetic (`FADD`/`FMUL`/`FDIV`/`FCMP`), cryptographic SIMD extensions (`SHA`/`AES`), privileged system registers (`MRS`/`MSR`), and unmodeled external dylib symbols.
  - True multi-threaded OS concurrency (atomic operations execute with exact sequential semantics and `pthread_create` returns `EAGAIN` for clean single-threaded fallback).
