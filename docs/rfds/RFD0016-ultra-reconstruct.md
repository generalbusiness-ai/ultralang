# RFD 0016: `ultra reconstruct` (`ultralift`) — Pure-Ultra Native Binary Lifter

- **Status:** Implemented (Milestone 1 — ARM64 Mach-O)
- **Package:** `lib/ultralift/` (`macho.ultra`, `arm64_decode.ultra`, `audit.ultra`, `lifter.ultra`)
- **CLI Route:** `ultra reconstruct <binary> [-o out.ultra] [--fn <symbol|0xaddr>] [--audit]` (`lib/cli/reconstruct_cmd.ultra`)

## 1. Motivation

`ultra pull` recovers verified embedded `UPUL` source capsules from Ultra-compiled artifacts. It cannot recover code from **foreign native binaries** compiled by other toolchains (Blood, Clang, Rust, Go, C, etc.) or stripped native binaries that carry no source capsule.

`ultra reconstruct` (backed by the reusable `lib/ultralift/` library) lifts compiled native ARM64 Mach-O machine code directly into **runnable, self-contained, 100% pure UltraLang (`.ultra`) source**. Once lifted into `.ultra`, UltraLang's zero-`cc` compiler (`ultrac`) cross-compiles the reconstructed program to any of UltraLang's 10 targets: macOS ARM64/x86_64/universal, Linux ARM64/x86_64/RISC-V64, Windows ARM64/x86_64, Wasm, and WASI.

The entire lifter — Mach-O parser, ARM64 instruction decoder, bitmask immediate evaluator, CFG builder, virtual memory runtime emitter, and instruction coverage auditor — is written in 100% pure UltraLang with zero Rust, C, Python, or external disassembler dependencies.

## 2. Architecture

### 2.1 `lib/ultralift/macho.ultra` — Fail-Closed 64-bit ARM64 Mach-O Parser
Validates and parses `MH_MAGIC_64` (`0xfeedfacf`), `CPU_TYPE_ARM64` (`0x0100000c`), `MH_EXECUTE` (`2`):
- **`LC_SEGMENT_64` (`0x19`):** Segments (`__PAGEZERO`, `__TEXT`, `__DATA_CONST`, `__DATA`, `__LINKEDIT`) and sections (`__text`, `__stubs`, `__cstring`, `__const`, `__data`, `__bss`, `__got`) with strict bounds checks on all file and virtual spans.
- **`LC_MAIN` (`0x80000028`) / `LC_UNIXTHREAD` (`0x05`):** Entry point resolution, validated to lie 4-byte aligned inside `__TEXT,__text`.
- **`LC_SYMTAB` (`0x02`) & `LC_DYSYMTAB` (`0x0b`):** Defined symbol tables (by name and by virtual address) plus indirect symbol table mapping for `__TEXT,__stubs` external dylib call sites.
- **`LC_FUNCTION_STARTS` (`0x26`):** ULEB128 delta stream decoding for exact function boundary discovery even in stripped release binaries.
- **`LC_LOAD_DYLIB` / `LC_LOAD_WEAK_DYLIB` / `LC_REEXPORT_DYLIB`:** Imported shared library inventory.

Malformed headers, unsupported architectures/filetypes, truncated load commands, and out-of-bounds spans fail closed with explicit diagnostics.

### 2.2 `lib/ultralift/arm64_decode.ultra` — A64 Scalar Instruction Decoder
Decodes 32-bit little-endian ARM64 instructions into `Arm64Insn` (`enum Arm64Op`), including exact ARMv8-A `DecodeBitMasks(sf, N, immr, imms)`:
- **Arithmetic:** `ADD`, `ADDS`, `SUB`, `SUBS` (imm12/lsl12, shifted reg, extended reg `UXT*`/`SXT*`), `ADC`/`ADCS`, `SBC`/`SBCS`, `MADD`/`MSUB` (`MUL`/`MNEG`), `SMADDL`/`SMSUBL`/`UMADDL`/`UMSUBL`, `SMULH`/`UMULH`, `UDIV`/`SDIV`.
- **Logical & Bitfield:** `AND`/`ANDS` (`TST`), `ORR` (`MOV`), `EOR`, `BIC`/`BICS`, `ORN` (`MVN`), `EON` (immediate bitmask & shifted register), `UBFM`/`SBFM`/`BFM` (`LSL`/`LSR`/`ASR`/`UBFX`/`SBFX`/`UXT*`/`SXT*`/`BFI`), `EXTR` (`ROR` imm), `LSLV`/`LSRV`/`ASRV`/`RORV`, `REV`/`REV32`/`REV16`/`RBIT`/`CLZ`/`CLS`.
- **Moves & PC-Relative:** `MOVZ`, `MOVN`, `MOVK`, `ADR`, `ADRP`.
- **Memory:** `LDR`/`LDRB`/`LDRH`/`LDRSB`/`LDRSH`/`LDRSW`, `STR`/`STRB`/`STRH` across unsigned offset, unscaled signed 9-bit (`LDUR`/`STUR`), pre-index, post-index, register-offset (`[Xn, Xm, ext #sh]`), and PC-relative literal loads; `LDP`/`STP`/`LDPSW`/`LDNP`/`STNP` (offset, pre-index, post-index).
- **Compare & Select:** `CMP`/`CMN`, `CSEL`/`CSINC` (`CSET`/`CINC`)/`CSINV`/`CSNEG`, `CCMP`/`CCMN` (reg & imm).
- **Control Flow & System:** `B`, `BL`, `B.cond` (all 16 condition codes), `CBZ`/`CBNZ`, `TBZ`/`TBNZ`, `RET`, `SVC`, `NOP`/hints/barriers, `BRK`, `UDF`.
- **Honest Unsupported Classification:** SIMD/FP (`Arm64UnsupKind.SimdFp`), atomics/exclusives/LSE/LRCPC2 (`Arm64UnsupKind.Atomic`), system registers (`Arm64UnsupKind.SysReg`), indirect branches `BR`/`BLR` (`Arm64UnsupKind.IndirectBranch`), and unknown opcodes (`Arm64UnsupKind.Unknown`).

### 2.3 `lib/ultralift/lifter.ultra` — CFG Discovery, Virtual Memory & Emitter
1. **Worklist Function & CFG Discovery:** Starting from `LC_MAIN` (or `--fn <symbol|0xaddr>`), discovers reachable instructions and basic block leaders, separating intra-function branches from inter-function tail calls (`B` crossing function boundaries) and recursively enqueuing intra-binary `BL` targets.
2. **Fail-Closed Verification:** Any reachable unsupported instruction, indirect branch (`BR`/`BLR`), or external `__stubs` dylib call immediately rejects lifting with `0x<vmaddr>: 0x<hexword>: <reason>`. Never silently skips instructions or emits placeholder code.
3. **Architectural State & Portable Virtual Memory Arena:**
   - `struct UlState` holds `x0..x30`, `sp`, `nf`/`zf`/`cf`/`vf`, and a flat portable arena (`bytes_new`) mapping loaded image slices (initialized via compact hex chunks), virtual stack (`256 KiB`), and virtual heap + dynamic `mmap` backing regions.
   - Only registers referenced by each function (`used_regs` bitmask) are synchronized between local variables and `UlState` at function boundaries and `BL` sites — preserving exact AAPCS64 and arbitrary custom/tail-call conventions while keeping hot loop registers in native CPU registers.
   - Exact 32-bit zero-extension (`& 0xffffffff`), exact 64-bit/32-bit NZCV computation, exact non-trapping `UDIV`/`SDIV` semantics, and exact `UMULH`/`SMULH`.
4. **Structured CFG Lifting:** Arbitrary CFGs (including loops, back-edges, and multi-exit blocks) lift deterministically into a `while __pc >= 0` dispatcher with balanced binary-tree `if __pc < mid` splitting (`O(log B)` dispatch); straight-line leaf functions emit directly without a loop.
5. **Syscall Lifting Boundary (`svc #0x80`):** Lifts core macOS ARM64 BSD syscalls: `SYS_exit` (1), `SYS_read` (3), `SYS_write` (4), `SYS_open` (5, read-only via virtual fd), `SYS_close` (6), and `SYS_mmap` (197, virtual heap/dynamic arena). Unrecognized syscalls fail closed at runtime (`exit 138`).
6. **Targeted Function Mode (`--fn <symbol|0xaddr>`):** Maps only referenced 4 KiB pages on large binaries (`> 256 KiB`), handles known runtime panic traps (`___blood_trap_*`) as fail-closed runtime traps (`exit 134`), and emits both `lifted_call(a0, a1, a2, a3)` and a runnable CLI `main()`.

### 2.4 `lib/ultralift/audit.ultra` — Coverage Auditor (`--audit`)
Scans the entire `__TEXT,__text` section of any ARM64 Mach-O binary and reports exact segment/section geometry, dylib imports, stub call counts, function counts, decoded vs liftable scalar instruction coverage (`%`), per-category unliftable breakdowns, and sample unknown opcodes.

## 3. CLI Contract

```sh
ultra reconstruct <binary> [-o <new-out.ultra>] [--fn <symbol|0xaddr>] [--audit]
```

- Output defaults to stdout; `-o` enforces create-new exclusive artifact creation (`ultra_write_artifact_new`, mode `0644`, never overwrites existing files or clobbers the input binary).
- Exit codes: `0` success, `1` parse/lift/write failure, `2` CLI usage error.

## 4. Honest Milestone 1 Boundaries & Roadmap

- **Supported in Milestone 1:** 64-bit ARM64 `MH_EXECUTE` Mach-O binaries; full scalar A64 integer, bitmask, memory, conditional-select, CFG/loop, intra-binary call/recursion, `.rodata`/`.data`, and core `svc #0x80` POSIX syscall lifting.
- **Explicitly Rejected (Fail-Closed) in Milestone 1:**
  - Non-ARM64 or non-Mach-O binaries (ELF/PE/x86_64 frontends planned for Milestone 2).
  - Reachable SIMD/NEON/FP instructions (planned for Milestone 2).
  - Reachable atomic/exclusive instructions and indirect branches `BR`/`BLR` (jump-table recovery planned for Milestone 2).
  - External `libSystem` / dylib stub calls (e.g., full Blood runtime `bgrep` currently depends on 97 `libSystem.B.dylib` stubs across 1,557 call sites and 81,288 NEON/FP instructions; targeted standalone functions inside Blood binaries already lift and cross-compile today).
