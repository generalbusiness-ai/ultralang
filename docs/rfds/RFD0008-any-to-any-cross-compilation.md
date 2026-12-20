# RFD0008 - Any-Arch → Any-Arch Zero-`cc` Cross-Compilation (`v0.82`)

- Feature Name: `any-to-any-cross-compilation`
- Status: Implemented & Shipped (`v0.82` — All 10 Zero-`cc` Targets + `ultrac build --target all`)
- Author: `cross-compilation-architect`
- Start Date: `2026-12-20`
- Extends: `RFD0004` (`std-self-hosting-compiler`), `RFD0005` (`zero-toolchain-bootstrap-cutover`)

## Summary

UltraLang's self-hosted compiler (`examples/ultrac` + `lib/compiler/*` + `lib/binfmt/*`, `ext:0`) already compiles from any host to **6 zero-`cc` targets** (`macos-arm64`, `linux-arm64`, `linux-x86_64`, `windows-x86_64`, `wasm`, `wasi`) under `env -i PATH=""` with bit-for-bit `S2 == S3` fixed-points and BLAKE3-verified `UPUL` source capsules.

**RFD0008** completes UltraLang's **Any-Arch → Any-Arch Zero-`cc` Cross-Compilation Architecture** by factoring code generation along **3 orthogonal axes (`ISA × Container × OS-ABI`)**, scaling cleanly from **6 → 10 standalone zero-`cc` targets** without a single C compiler, linker, sysroot, SDK, or `codesign` binary:

1. **4 Target ISAs (`lib/binfmt/{arm64,x86_64,riscv64,wasm}.ultra`):**
   `AArch64`, `x86-64`, **`RISC-V 64 (RV64IM+D)`** *(new)*, and `WASM32`.
2. **4 Binary Containers (`lib/binfmt/{macho,elf,pe,wasm}.ultra` + Fat Mach-O `0xCAFEBABE`):**
   Mach-O 64 + Fat Mach-O (`0xCAFEBABE`), static ELF64, PE32+ (`.exe`), and WebAssembly 1.0 (`.wasm`).
3. **5 OS-ABIs:**
   macOS XNU (`svc #0x80` / `syscall` + inline SHA-256 `LC_CODE_SIGNATURE`), Linux `asm-generic` (`svc #0` / `ecall`) + Linux x86-64 (`syscall`), Windows Win64 (`kernel32.dll` IAT), Bare WebAssembly, and WASI Preview 1 (`wasi_snapshot_preview1`).
4. **Single-Command Universal Build (`ultrac build --target all`):**
   Emits all 10 targets in one hermetic invocation under `env -i PATH=""` with **bit-for-bit cross-host determinism** (`sha256(artifact_built_on_host_A) == sha256(artifact_built_on_host_B)` across macOS ARM64, Linux x86-64, Linux ARM64, Linux RISC-V 64, Windows x86-64, and WASI hosts).

---

## 1. Motivation & Design Principle

Traditional cross-compilation requires gigabytes of target-specific toolchains (GCC/LLVM sysroots, Apple Xcode SDKs, MinGW/MSVC linkers, `lipo`, `codesign`, `qemu-binfmt`) and frequently breaks bit-for-bit reproducibility across host OSes.

UltraLang avoids this entire complexity class because:
- Every program lowers to a single **canonical flat SSA IR (`UltraEnv`, 46 opcodes + 107 runtime builtins)** in `lib/compiler/ir.ultra`.
- Zero-libc static executables talk directly to the kernel syscall ABI (macOS XNU / Linux) or minimal OS loader import tables (`kernel32.dll` PE32+ IAT / `wasi_snapshot_preview1`).
- Every ISA encoder and binary container writer is a small, pure-UltraLang (`ext:0`) library under `lib/binfmt/` with zero host dependencies.

Therefore, **any UltraLang compiler binary running on any architecture can emit bit-identical executables for all 10 targets** with `PATH=""`.

---

## 2. The Orthogonal 3-Axis Target Matrix (`ISA × Container × OS-ABI`)

| # | CLI Target (`--target`) | ISA | Container | OS-ABI / Syscall / Imports | Status | Wave |
|---|---|---|---|---|---|---|
| 1 | `macos-arm64` | `AArch64` | Mach-O 64 (`0x0100000C`) | macOS XNU `svc #0x80` + inline ad-hoc `LC_CODE_SIGNATURE` | Shipped | `v0.55` |
| 2 | `macos-x86_64` | `x86-64` | Mach-O 64 (`0x01000007`) | macOS XNU `syscall` (`0x2000000 + nr`) + inline `LC_CODE_SIGNATURE` | **Shipped** | **`v0.82`** |
| 3 | `macos-universal` | `AArch64` + `x86-64` | **Fat Mach-O (`0xCAFEBABE`)** | Dual-slice universal container wrapping `macos-arm64` + `macos-x86_64` | **Shipped** | **`v0.82`** |
| 4 | `linux-arm64` | `AArch64` | Static ELF64 (`EM_AARCH64 = 183`) | Linux `asm-generic` `svc #0` (`x8`, `x0..x5`) | Shipped | `v0.55` |
| 5 | `linux-x86_64` | `x86-64` | Static ELF64 (`EM_X86_64 = 62`) | Linux x86-64 `syscall` (`rax`, `rdi/rsi/rdx/r10/r8/r9`) | Shipped | `v0.58` |
| 6 | **`linux-riscv64`** | **`RV64IM+D`** | **Static ELF64 (`EM_RISCV = 243`, `e_flags = 0x4`)** | **Linux `asm-generic` `ecall` (`a7`, `a0..a5`)** | **Shipped** | **`v0.82`** |
| 7 | `windows-x86_64` | `x86-64` | PE32+ (`0x8664`) | Win64 MS x64 ABI + `kernel32.dll` IAT | Shipped | `v0.65` |
| 8 | **`windows-arm64`** | `AArch64` | **PE32+ (`0xAA64`)** | Win64 ARM64 AAPCS64 + `kernel32.dll` IAT | **Shipped** | **`v0.82`** |
| 9 | `wasm` | `WASM32` | WebAssembly 1.0 (`.wasm`) | Bare linear-memory module (`memory`, exported fns) | Shipped | `v0.60` |
| 10 | `wasi` | `WASM32` | WebAssembly 1.0 (`.wasm`) | WASI Preview 1 (`wasi_snapshot_preview1`) | Shipped | `v0.63` |

### Orthogonality Reuse Matrix

Each new target reuses at least 2 of the 3 axes from existing modules:

```
                   ┌─────────────┬──────────────┬──────────────┬──────────────┐
                   │   Mach-O    │  Static ELF  │    PE32+     │  WASM 1.0    │
  ┌────────────────┼─────────────┼──────────────┼──────────────┼──────────────┤
  │ AArch64        │ macos-arm64 │ linux-arm64  │windows-arm64 │      —       │
  │ x86-64         │ macos-x86_64│ linux-x86_64 │windows-x86_64│      —       │
  │ RV64IM+D (new) │      —      │linux-riscv64 │      —       │      —       │
  │ WASM32         │      —      │      —       │      —       │ wasm / wasi  │
  └────────────────┴─────────────┴──────────────┴──────────────┴──────────────┘
                     └─ Fat Mach-O 0xCAFEBABE combines macos-arm64 + macos-x86_64
```

- **`linux-riscv64`** adds the 4th ISA (`lib/binfmt/riscv64.ultra` + `lib/compiler/riscv64.ultra`) and reuses Linux's exact `asm-generic/unistd.h` syscall numbering and single-`PT_LOAD` static ELF64 layout established by `linux-arm64`.
- **`macos-x86_64`** reuses `lib/binfmt/x86_64.ultra` + `lib/compiler/x86_64.ultra` and pairs them with `lib/binfmt/macho.ultra` (`CPU_TYPE_X86_64 = 0x01000007`) + macOS XNU BSD syscall numbers (`0x2000000 | nr`).
- **`macos-universal`** wraps the already-signed `macos-arm64` and `macos-x86_64` Mach-O slices in a big-endian Fat Mach-O header (`0xCAFEBABE`, `nfat_arch = 2`, 16 KB page-aligned slices matching Apple Silicon `align = 14`).
- **`windows-arm64`** reuses `lib/binfmt/arm64.ultra` + `lib/compiler/arm64.ultra` and pairs them with `lib/binfmt/pe.ultra` parameterized by `Machine = 0xAA64` (`IMAGE_FILE_MACHINE_ARM64`) and `kernel32.dll` IAT calls via `LDR X16, [IAT]; BLR X16`.

---

## 3. Target 6 Architecture: `linux-riscv64` (`RV64IM+D` Static ELF64)

### 3.1 ISA Profile (`lib/binfmt/riscv64.ultra`)

Targets the baseline Linux RISC-V 64-bit user-space ABI (`rv64imafd` / `lp64d`), emitting strictly uncompressed 32-bit little-endian instructions (`RV64IM` + `RV64D` — zero RVC compression complexity, universal across QEMU, StarFive JH7110, SiFive U74, SpacemiT K1, and Sophgo SG2042):

- **Integer Base (`RV64I`):** `add/sub/and/or/xor/sll/srl/sra/slt/sltu`, `addi/andi/ori/xori/slli/srli/srai/slti/sltiu`, `lui/auipc`, `ld/sd/lw/lwu/sw/lh/lhu/sh/lb/lbu/sb`, `beq/bne/blt/bge/bltu/bgeu`, `jal/jalr`, `ecall/ebreak/nop/ret`, plus 32-bit word ops (`addw/subw/sllw/srlw/sraw/addiw/slliw/srliw/sraiw`) for SHA-256 and 32-bit algorithms.
- **Integer Multiply/Divide (`RV64M`):** `mul/mulh/mulhu/div/divu/rem/remu`, `mulw/divw/remw`.
- **Double-Precision Floating-Point (`RV64D`):** `fld/fsd`, `fadd.d/fsub.d/fmul.d/fdiv.d/fsqrt.d`, `fmv.d.x/fmv.x.d`, `fcvt.d.l/fcvt.l.d`, `feq.d/flt.d/fle.d`.
- **Optimal 64-bit Materialization (`rv64_mov_imm64`):**
  - `[-2048, 2047]`: 1 instruction (`addi rd, zero, imm`)
  - `[-2147483648, 2147481599]`: 1–2 instructions (`lui` [+ `addi`], carefully avoiding the `0x7FFFF800..0x7FFFFFFF` RV64 sign-extension trap)
  - Full 64-bit signed range (`i64::MIN..i64::MAX`): exact carry-compensated 12-bit chunk ladder (`lui`/`addi` + `slli 12` + `addi`), zero scratch registers, zero signed overflow.
- **Relocation & Branch Patchers:**
  - Short B-type (`rv64_patch_branch`, ±4 KiB) for compact runtime helper branches
  - J-type (`rv64_patch_jal`, ±1 MiB) for intra-function jumps & long-branch idioms (`b<inv> +8; jal x0, target`)
  - PC-relative `auipc + addi` (`rv64_patch_auipc_addi`, ±2 GiB) for `.rodata` addressing
  - PC-relative `auipc + jalr` (`rv64_patch_auipc_jalr`, ±2 GiB) for inter-function calls (never overflows even on multi-megabyte self-hosted compiler binaries like `examples/ultrac`!).

### 3.2 Calling Convention, Register Discipline & Slab Layout (`lib/compiler/riscv64.ultra`)

Follows the standard Linux `lp64d` ABI cleanly:

| Register | ABI Name | Role in UltraLang `linux-riscv64` Codegen |
|---|---|---|
| `x0` | `zero` | Hardwired zero |
| `x1` | `ra` | Return address (saved in prologue on non-leaf functions) |
| `x2` | `sp` | 16-byte aligned stack pointer |
| `x5..x7` | `t0..t2` | Primary scratch / operand registers (`t0`, `t1`, `t2`) |
| `x28..x31` | `t3..t6` | Auxiliary scratch / runtime inner-loop temporaries |
| `x10..x17` | `a0..a7` | Function arguments (`a0..a7`), return value (`a0`), syscall args (`a0..a5`) & syscall number (`a7`) |
| `x8` (`s0/fp`) | `s0` | Frame pointer / callee-saved general register |
| `x9`, `x18..x26` | `s1..s10` | Loop-weighted callee-saved register allocation pool (up to 10 hot locals!) |
| **`x27`** | **`s11`** | **Dedicated global runtime slab pointer** (mirrors `x28` on ARM64 and `r15` on x86-64) |

**Global Runtime Slab Header (`[s11 + 0..64]`):**
- `+0`: bump allocator cursor (`cur`)
- `+8`: bump allocator limit (`end`)
- `+16`: test-isolation active flag (`in_test`: `0` = normal, `1` = armed, `2` = failed)
- `+24`: `argc` (from Linux `_start`: `ld a0, 0(sp)`)
- `+32`: `argv` (from Linux `_start`: `addi a1, sp, 8`)
- `+40`: `envp` (from Linux `_start`: `argv + (argc + 1) * 8`)
- `+48`: test-isolation saved `sp`
- `+56`: test-isolation recovery PC (`after_call`)
- `+64 + r*8`: global `state` registers (`REG_GET` / `REG_SET`)

### 3.3 Static ELF64 Header & Linux `asm-generic` Syscall Table

- **ELF64 Header (`64 B`) + Single `PT_LOAD` RX (`56 B`), code at `0x100` (`e_entry = 0x400100`):**
  - `e_ident`: `\x7fELF`, `ELFCLASS64 (2)`, `ELFDATA2LSB (1)`, `EV_CURRENT (1)`, `ELFOSABI_NONE (0)`
  - `e_type = 2 (ET_EXEC)`, **`e_machine = 243 (EM_RISCV)`**, **`e_flags = 0x4 (EF_RISCV_FLOAT_ABI_DOUBLE)`**
  - `p_align = 0x10000` (64 KiB for universal 4 KiB / 64 KiB Linux kernel support)
  - 16-byte aligned `.rodata` immediately after `.text`, ending with a BLAKE3-verified `UPUL` source capsule so `ultrac pull` works identically across all 10 targets.
- **Linux RISC-V 64-bit `ecall` Syscalls (`a7` = nr, `a0..a5` = args, `a0` = return / negative `-errno`):**
  - `epoll_create1 = 20`, `epoll_ctl = 21`, `epoll_pwait = 22`, `dup3 = 24`, `fcntl = 25`
  - `mkdirat = 34`, `unlinkat = 35`, `openat = 56`, `close = 57`, `pipe2 = 59`, `getdents64 = 61`
  - `read = 63`, `write = 64`, `fstatat = 79`, `fstat = 80`, `exit_group = 94`, `clock_gettime = 113`
  - `gettimeofday = 169`, `socket = 198`, `bind = 200`, `listen = 201`, `connect = 203`, `getsockname = 204`, `setsockopt = 208`
  - `brk = 214`, `clone = 220`, `execve = 221`, `mmap = 222`, `accept4 = 242`, `wait4 = 260`, `renameat2 = 276`
  *(Note: On Linux `riscv64`, `struct stat` uses the `asm-generic/stat.h` layout — identical to Linux `aarch64`: `st_mode` at offset `+16` [u32] and `st_size` at offset `+48` [i64]; `O_CREAT = 0x40`, `O_TRUNC = 0x200`, `O_APPEND = 0x400`, `O_DIRECTORY = 0x10000`, `O_NONBLOCK = 0x800`, `MAP_PRIVATE|MAP_ANONYMOUS = 0x22`, `AT_FDCWD = -100`.)*

---

## 4. Planned Waves 2–3: `macos-x86_64`, `macos-universal`, `windows-arm64` & `--target all`

### 4.1 `macos-x86_64` & `macos-universal` (`v0.82-W2`)
- **Mach-O x86-64:** `lib/binfmt/macho.ultra` gains `macho_build_x86_64_exe` (`cputype = 0x01000007`, `cpusubtype = 3`, `LC_MAIN`, inline ad-hoc SHA-256 `LC_CODE_SIGNATURE`). `lib/compiler/x86_64.ultra` gains `target_os = 2` (macOS XNU BSD syscalls `0x2000000 + nr` via `syscall`, CF carry-flag errno check).
- **Fat Mach-O (`0xCAFEBABE`):** `macho_build_universal(arm64_exe, x86_64_exe, out)` writes big-endian `fat_header` (`magic = 0xCAFEBABE`, `nfat_arch = 2`) + two `fat_arch` structs (`align = 14` = 16 KiB) + zero-padded slices. Validated with `lipo -info`, `file`, and `codesign -v`.

### 4.2 `windows-arm64` (`v0.82-W3`)
- **PE32+ `0xAA64`:** `lib/binfmt/pe.ultra` generalizes `Machine = 0xAA64` (`IMAGE_FILE_MACHINE_ARM64`), emitting the exact same `kernel32.dll` IAT layout. `lib/compiler/arm64.ultra` gains `target_os = 2` calling Win64 ARM64 `kernel32.dll` functions (`VirtualAlloc`, `GetStdHandle`, `WriteFile`, `ReadFile`, `CreateFileA`, `CloseHandle`, `ExitProcess`, `GetCommandLineA`, `QueryPerformanceCounter`, etc.) using standard AAPCS64 (`x0..x7` args, `x18` untouched per Windows ARM64 ABI!).

### 4.3 `ultrac build --target all` & Bit-for-Bit Cross-Host Determinism (`v0.82-release`)
```sh
env -i PATH="" ultrac build --native --target all examples/app.ultra -o dist/app
```
Emits all 10 deterministic artifacts in a single command (plus `SHA256SUMS.txt` manifest):
- `dist/app-macos-arm64`
- `dist/app-macos-x86_64`
- `dist/app-macos-universal`
- `dist/app-linux-arm64`
- `dist/app-linux-x86_64`
- `dist/app-linux-riscv64`
- `dist/app-windows-x86_64.exe`
- `dist/app-windows-arm64.exe`
- `dist/app.wasm`
- `dist/app.wasi.wasm`

**Determinism Contract:**
1. Zero timestamps (`TimeDateStamp = 0` in PE, zero UUIDs in Mach-O, fixed base vaddrs in ELF64).
2. Deterministic map/function/rodata iteration order (indexed by `UltraEnv` dense IDs `0..N`).
3. Deterministic BLAKE3 `UPUL` source capsule appended at end of read-only data before signing/packaging.
4. **Cross-Host Invariant:** Running `ultrac build --target all` on `macos-arm64`, `linux-x86_64`, `linux-arm64`, `linux-riscv64`, `windows-x86_64`, or `wasi` produces **10/10 byte-for-byte identical SHA-256 hashes**.

---

## 5. Executable Verification Plan

| Layer | Proof Command / Harness | Pass Criterion |
|---|---|---|
| **ISA Encoding** | `llvm-mc --triple=riscv64 -mattr=+m,+d --disassemble` | **0 invalid instructions** across every `RV64IM+D` opcode + branch/jump/auipc patcher |
| **Static Type & Soundness** | `ultra check lib/binfmt/riscv64.ultra lib/compiler/riscv64.ultra` | `ext:0`, `exhaustive:true` |
| **Inline Unit Suites** | `ultra test` (JIT & `--aot`) | **100% PASS** on all `riscv64` encoder, ELF64 validator, and end-to-end compiler tests |
| **Object Disassembly** | `llvm-objdump -d --triple=riscv64 --mattr=+m,+d` | **0 invalid instructions** on emitted static `linux-riscv64` binaries |
| **Live Execution** | `docker run --rm --platform linux/riscv64 alpine:3.20` (or `qemu-riscv64`) | Live execution of Hello World, `fib(30) == 832040`, SHA-256, `std/float64`, stackless fibers, inline test runner, and self-hosted `examples/ultrac` compiled to `linux-riscv64`! |
| **Closed-Loop Quine** | `ultrac pull <riscv64-bin>` -> rebuild -> compare SHA-256 | Exact byte-for-byte `sha256` match |
| **Zero-Toolchain CI** | `env -i PATH="" ultrac build --target all` across GitHub Actions hosts | **10/10** targets match `SHA256SUMS.txt` bit-for-bit across every host OS/arch |
