# RFD 0037: Microcontroller, Xbox, and PlayStation Backend Feasibility

- **Status:** Accepted (Decision Record + Landed `riscv32-virt` Bare-Metal Prototype)
- **Target ID Added:** `14` (`riscv32-virt` — standalone bare-metal RV32IM ELF32, excluded from `--target all`)
- **Related:** `RFD0026` (Per-Target Pipelines), `RFD0028` (Struct Layout & `volatile` MMIO), `RFD0031` (GPU Backends), `RFD0035` (Windows Tier 3 PE32+ Dynamic FFI)

---

## 1. Decision Summary

Should UltraLang add codegen backends for **microcontrollers**, **Xbox**, and **PlayStation**?

| Rank | Target Family | Decision | Effort | Primary Blocker | Build First |
|---:|---|---|---:|---|---|
| **1** | **Microcontrollers** (`RV32IM` direct + `emit-c --freestanding` for Cortex-M/ESP32/RP2040) | **YES — build now** | **M** (RV32IM zero-cc) / **S** (`emit-c --freestanding`) / **L** (direct Thumb-2) | No heap, no FPU, 32-bit word/ptr narrowing, board memory map & IRQ vectors | **1a.** Land `riscv32-virt` bare-metal ELF32 (done here); **1b.** add `ultrac emit-c --freestanding` + `mmio_ptr` for instant Cortex-M/STM32/RP2040/ESP32 reach |
| **2** | **Xbox** (Dev Mode UWP / Retail GDK x86-64) | **DEFER — runtime/D3D12 work, NOT a new CPU backend** | **L** (Dev Mode UWP) / **XL** (Retail GDK) | **D3D12 + DXIL shaders**, API-set/OneCoreUAP/GDK imports (no `user32`/`vulkan-1`), SEH `.pdata`/`.xdata`, MSIX/MSIXVC signing, ID@Xbox NDA (GDK) | Do **not** write a new CPU backend (`windows-x86_64` PE32+ already matches Xbox x64). Build a **D3D12 + DXIL** backend for Windows desktop first if console is ever desired |
| **3** | **PlayStation** (PS4 Orbis / PS5 Prospero) | **NO — hard reject** | **N/A** (NDA-blocked) | Closed proprietary Sony SDK/NDA, SELF encrypted/signed binary format, proprietary syscalls/`libSce*`, GNM/AGC GPU + PSSL shaders, leased devkits | Nothing. Licensed NDA studios can only consume freestanding C99 (`emit-c --freestanding`) inside `prospero-clang` |

---

## 2. Existing Compiler Architecture Audit

1. **Unified Flat IR + IR VM (`lib/compiler/ir.ultra`):**
   - Frontend lowers `.ultra` to a single 4-word SSA/slot bytecode (`[op, dst, a, b]`) with uniform 64-bit slots, `effects(...)` enforcement, and an in-process interpreter (`__u_vm_call_vec_ex`).
   - Hardware-facing primitives already exist: `struct C [packed]`, `: W` bitfields, `@ offset`, `volatile` fields lowering to `vread_{u8,u16,u32,i64}` / `vwrite_*` (`bid 220..227`), and static stack verification (`--max-stack-bytes`).
2. **Backend Dispatch (`lib/compiler/targets.ultra`, `target_desc.ultra`, `examples/ultrac/main.ultra`, `lib/cli/native.ultra`):**
   - IDs `0..9`: 10 zero-cc CPU/WASM targets (`macos-{arm64,x86_64,universal}`, `linux-{arm64,x86_64,riscv64}`, `windows-{x86_64,arm64}`, `wasm`, `wasi`), bundled by CLI ID `10` (`--target all`).
   - IDs `11..13`: standalone fail-closed GPU shader targets (`metal`, `ptx`, `wgsl`), excluded from `--target all`.
   - `c99.ultra` (`ultrac emit-c`): currently strictly POSIX-hosted (`#include <unistd.h>`, `<pthread.h>`, `<dlfcn.h>`, `<sys/wait.h>`, `calloc`/`snprintf`).

---

## 3. Microcontrollers — Prototype & Measurements

### 3.1 Landed Prototype: `--target riscv32-virt` (`lib/compiler/riscv32_bare.ultra`)

Reuses `lib/binfmt/riscv64.ultra` instruction encoders (RV32IM and RV64IM share identical 32-bit encodings for base ALU/M-ext/load/store/branch/jump instructions) to emit a **zero-cc, zero-ld, zero-heap standalone ELF32** (`EI_CLASS=1`, `EM_RISCV=243`, `e_flags=0`, single `PT_LOAD` at `0x80000000`):

- **Fixed memory map (replaces external linker script):**
  - `0x80000000`: `_start` reset entry, `.text`, `.rodata` (`PF_R | PF_X`).
  - `0x80010000`: initial `sp` (64 KiB downward stack) and `s11` static `.bss` base for module `reg` SRAM.
  - `0x10000000`: NS16550A UART0 MMIO (`THR @ +0`, `LSR @ +5` bit 5 THRE) for `io_write`, `io_write_err`, and zero-heap stack-buffered `println`/`print`.
  - `0x00100000`: SiFive Test Finisher (`0x5555` = exit 0; `(rc << 16) | 0x3333` = exit `rc`).
  - `clock_ns` -> `csrr rd, mcycle` (`0xB00`) for exact cycle counting.
- **Register allocation:** slots `0..9` live in callee-saved `s1..s10` (zero stack traffic for small MCU functions); slots `10+` spill to 4-byte stack slots.

### 3.2 Measured Results (QEMU 11.2.0 `-icount shift=0`)

Workload: MMIO UART banner (`PAYLOAD` `const` array), recursive `fib(20) == 6765` timed with hardware cycle counter, bitwise `crc32("UltraLang") == 325605164`, static `reg` tick counter.

| Build Path | Target / Board | External Tools | ELF Size | `.text+.rodata` | `fib(20)` Cycles | Exit |
|---|---|---|---:|---:|---:|---:|
| **`ultrac --target riscv32-virt`** | RV32IM / QEMU `virt` (minimal hello) | **0 (pure UltraLang)** | **409 B** | **281 B** | — | `0` |
| **`ultrac --target riscv32-virt`** | RV32IM / QEMU `virt` (full workload) | **0 (pure UltraLang)** | **2,138 B** | **2,010 B** | **581,118** (`mcycle`) | `0` |
| `clang 23 -Os` + `ld.lld` | RV32IM / QEMU `virt` (same workload) | `clang`, `ld.lld`, `.ld` | 6,096 B | 885 B | 247,576 (`mcycle`) | `0` |
| `clang 23 -Os` + `ld.lld` | ARM Cortex-M4 (`thumbv7em`) / QEMU `mps2-an385` | `clang`, `ld.lld`, `.ld` | 66,916 B | 621 B | 4,000 (SysTick) | `0` |

Key takeaways from real runs:
1. Pure-UltraLang zero-cc ELF32 achieves **409 B** hello-world and **2,138 B** full firmware (2.35× Clang `-Os` cycles on a 650-line first-pass backend with zero peephole passes).
2. Thumb-2 (`thumbv7em`) has ~30% denser code than uncompressed RV32IM (`621 B` vs `885 B`), but writing a pure-UltraLang variable-length 16/32-bit Thumb-2 encoder + NVIC vector/startup generator is **L** effort (~3,000+ LOC), whereas RV32IM reused `binfmt/riscv64` in **~650 LOC** (`S/M`).

### 3.3 Excluded Language Features (Fail-Closed Contract)

Verified statically before emission in `_rv32_verify_and_scan`:
- **Excluded (compile-time error):**
  - **Heap allocation (`effects(alloc)`):** `alloc S`, `array T n`, `buf_alloc`, `bytes_new`, `vec_new`, `map_new`.
  - **Dynamic strings & heap containers:** `bytes_*`, `vec_*`, `map_*`, `file_read`, `env_get`, `dir_list`.
  - **Floating point:** live `f32`/`f64` ops (`65..94`) on no-FPU RV32IM (soft-float or `RV32IMF` profile needed later).
  - **64-bit widths:** `i64[]` memory ops (`37/38`), `ptr_{read,write}_i64` (`33/36/209/211/223/227`), 64-bit atomics (`53..59`), and integer literals outside `[-2147483648, 4294967295]`.
  - **Host OS / FFI / GPU / WASM builtins:** filesystem, TCP/poll, threads, `proc_exec`, `argv`, `dl_open`/`ffi_*`, GPU grid/math intrinsics, `native_image_target`.
- **Supported with zero heap:** 32-bit integer arithmetic/bitwise/shifts/comparisons, `const` LUTs in `.rodata`, static string literals, module `reg` state in fixed SRAM, direct & `volatile` 8/16/32-bit MMIO, UART `io_write`/`println`/`print`, `mcycle` (`clock_ns`), `fn_ref`/`call_ind`, `mem_{eq,copy,set}`, `str_{eq,len}`.
- **Two language ergonomics gaps exposed by the spike:**
  1. Safe typed `struct` handles cannot be bound to a constant MMIO address (`0x10000000`) without `alloc`; raw `ptr_read_u8`/`ptr_write_u8` works today, and a future `mmio_ptr(Struct, addr)` builtin would unlock typed `volatile` register structs with zero heap.
  2. Non-escaping fixed-size stack arrays (`stack_array u8 N` without `effects(alloc)`) would allow zero-heap local DMA/ring buffers.

---

## 4. Xbox Feasibility Analysis

### 4.1 What Existing `windows-x86_64` Already Covers

Xbox One and Xbox Series X|S use **AMD x86-64 CPUs** (Jaguar / Zen 2; there is no ARM64 Xbox console hardware — `windows-arm64` applies only to Windows-on-ARM PCs/handhelds).

Inspecting an actual `ultrac build --native --target windows-x86_64` output (`4,096 B` PE32+):
- Already emits valid **PE32+ `IMAGE_FILE_MACHINE_AMD64 (0x8664)`** with `DllCharacteristics = 0x8160` (ASLR + HighEntropyVA + NX), 4 KiB `__chkstk` stack probes, `.text`/`.rdata`/`.data` BSS, `PE_SUBSYSTEM_GUI`, and RFD0035 Win64 dynamic FFI (`ffi_call`, `ffi_call_fp`, W^X `ffi_callback_ref` preserving `XMM6–XMM15`).
- **Conclusion:** UltraLang does **not** need a new CPU backend for Xbox.

### 4.2 What Remains (Why Xbox Is L–XL Effort)

1. **Import table & OS sandbox divergence:**
   - Current `windows-x86_64` statically imports 13 (or 17 with FFI) `kernel32.dll` symbols including `GetStdHandle`, `GetCommandLineA`, `CreateFileA`, `GetEnvironmentVariableA`, `LoadLibraryExA`.
   - **Xbox Dev Mode (UWP, public $19 license):** Runs inside AppContainer; rejects desktop `kernel32.dll`/`user32.dll` calls and requires `OneCoreUAP` API-set imports (`api-ms-win-core-*`), `LoadPackagedLibrary`, `CreateFile2`, WinRT `CoreApplication`/`CoreWindow` COM activation, and signed **MSIX** packaging.
   - **Retail Xbox (GDK, ID@Xbox NDA required):** Closer to Win32 (`VirtualAlloc`/`CreateFile2` allowed), but requires `xgameruntime.dll` (`XGameRuntimeInitialize`), `MicrosoftGame.config`, `makepkg` **MSIXVC** packaging, and passing XR certification.
2. **Graphics API = Direct3D 12 + DXIL (the biggest missing piece):**
   - Xbox has **no Vulkan (`vulkan-1.dll`) and no GDI/Win32 windowing**. `lib/ui/render/` currently supports SW, Metal, Vulkan, and WebGPU — zero D3D12.
   - D3D12 COM vtable calls can use `ffi_call`, but shaders MUST be **DXIL** (LLVM 3.7 bitcode wrapped in a signed DXBC container) — either a new DXIL emitter or runtime `dxcompiler.dll` (and Xbox GDK uses `d3d12_x.dll`/`d3d12_xs.dll` with console-specific extensions).
3. **SEH `.pdata`/`.xdata` unwind tables:** Currently omitted (RFD0035 §4); required by Xbox crash handling / WACK / XR certification.
4. **Console I/O:** `GameInput`/`XInput` + `XAudio2` instead of `user32` message loops.

---

## 5. PlayStation Feasibility Analysis (Hard NO)

PS4 (Orbis OS) and PS5 (Prospero OS) run AMD x86-64 CPUs on a proprietary FreeBSD-derived kernel, **but a public UltraLang PlayStation backend is a hard NO**:

1. **Strict NDA & closed SDK:** Sony PlayStation Partners requires a registered business entity, approved title pitch, static-IP portal access, and leased devkits. Headers, ABIs, syscall numbers, and library signatures (`libSce*`) cannot legally be published or tested in an open-source compiler.
2. **Proprietary binary format & toolchain:** Executables are **SELF** (Signed/Encrypted ELF) built and signed exclusively by Sony's proprietary LLVM/clang fork (`orbis-clang`/`prospero-clang`) and linker.
3. **Proprietary GPU & shaders:** PS4 uses **GNM/GNMX** and PS5 uses **AGC** — no Vulkan, no OpenGL, no D3D12 — with shaders compiled to proprietary AMD ISA by Sony's closed `psslc`/`prospero-wave-psslc`.
4. **Only viable interop:** If a licensed PlayStation studio ever wants UltraLang gameplay/simulation code, export freestanding C99 (`ultrac emit-c --freestanding`) as a `.c` static library compiled inside the studio's NDA Sony toolchain.

---

## 6. Recommended Next Step

Build in this exact order:
1. **Now (landed in this RFD):** `riscv32-virt` bare-metal ELF32 (`lib/compiler/riscv32_bare.ultra`) — proves zero-cc MCU compilation end-to-end under QEMU.
2. **Next (`S` effort, highest leverage across ALL MCUs + licensed consoles):** Add `ultrac emit-c --freestanding` (strips POSIX `<unistd.h>`/`<pthread.h>`/`<dlfcn.h>`/`calloc`, emits pure `<stdint.h>` C99) + `mmio_ptr(Struct, addr)`. That immediately unlocks ARM Cortex-M (STM32, RP2040/RP2350, nRF52), ESP32-C3/S3, and NDA console static libraries without writing a 3k-LOC Thumb-2 backend.
3. **Later (only if real Windows/Xbox demand appears):** Build a Windows desktop **D3D12 + DXIL** renderer + SEH `.pdata` emission on existing `windows-x86_64` — which is 80% of the prerequisite for Xbox Dev Mode without touching NDAs.
