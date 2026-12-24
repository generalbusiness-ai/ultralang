# RFD 0035: Windows Tier 3 — PE32+ Dynamic FFI (`dl_open`, `dl_sym`, `dl_close`, `ffi_call`, `ffi_call_fp`, `ffi_callback_ref`)

- **Status:** **Complete (Slices 1, 2, 3a, 3b & 4 landed on `main`)**
- **Targets:** `windows-x86_64` (PE32+ `0x8664`) and `windows-arm64` (PE32+ `0xAA64`)
- **Related:** `RFD0032` (Dynamic FFI), `RFD0033` (Native GUI Toolkit), `docs/ui-parity.md` (§9 Windows Tier 3)
- **Zero-Toolchain Contract:** 100% pure UltraLang (`link.exe`-free, zero `.lib` files, zero C shims, `extern = 0`, zero overhead on non-FFI binaries)

---

## 1. Problem & User Value

UltraLang already emits spec-compliant, self-contained Windows x86-64 PE32+ `.exe` executables directly from pure UltraLang (`lib/binfmt/pe.ultra` + `lib/compiler/x86_64.ultra`), with zero MSVC/MinGW toolchain dependencies. However, today (`v0.88.0`):

1. Every `windows-x86_64` executable imports a fixed 13-function `kernel32.dll` table (`PE_DEFAULT_IMPORTS_MASK = 0x1FFF` in `lib/binfmt/pe.ultra:111–115`).
2. All six `RFD0032` dynamic FFI builtins — `dl_open` (`bid 250`), `dl_sym` (`bid 251`), `dl_close` (`bid 252`), `ffi_call` (`bid 253`), `ffi_call_fp` (`bid 254`), and `ffi_callback_ref` (`bid 255`) — compile cleanly on `windows-x86_64` but emit `xor eax, eax` (`0`) stubs (`lib/compiler/x86_64.ultra:9839–9892, 10046–10085`).

As a result, Windows programs cannot call `user32.dll`, `gdi32.dll`, `dwmapi.dll`, `d3d12.dll`, `dxgi.dll`, `dwrite.dll`, `vulkan-1.dll`, `nvcuda.dll`, or any third-party DLL at runtime. This is the sole compiler blocker for **Windows Tier 3 UI** in `docs/ui-parity.md` (currently Desktop M1–M4 `81/81` + Web/WebGPU done on macOS, Linux, and browsers).

### Language Surface (No New Syntax Required)

UltraLang **already parses, type-checks, and effect-checks (`effects(io)`)** all six dynamic FFI builtins in `lib/compiler/ir.ultra:6264–6470`, and every macOS/Linux UI and GPU driver (`lib/ui/platform/{macos,linux,linux_wayland}.ultra`, `lib/ui/render/{metal,vulkan}.ultra`) uses them directly while preserving `extern = 0`. PE dynamic FFI implements those exact same six builtins on `windows-x86_64` — zero new syntax, zero `extern fn` declarations, and identical calling ergonomics across macOS, Linux, and Windows:

```ultra
// Pure UltraLang Windows Win32 call + WNDPROC callback (zero link.exe, zero C shims):
fn on_wndproc (hwnd, msg, wparam, lparam) -> i64 effects(read,write,alloc,io)
  if msg == 2; ffi_call(g_post_quit, 0); return 0; end // WM_DESTROY -> PostQuitMessage(0)
  return ffi_call(g_def_wndproc, hwnd, msg, wparam, lparam)
end

fn main () -> i64 effects(read,write,alloc,io)
  k32  = dl_open("kernel32.dll")
  u32  = dl_open("user32.dll")
  tick = ffi_call(dl_sym(k32, "GetTickCount64"))       // Win64 RCX/RDX/R8/R9 + 32B shadow
  sm_x = ffi_call(dl_sym(u32, "GetSystemMetrics"), 0)  // SM_CXSCREEN
  wp   = ffi_callback_ref(fn_ref(on_wndproc))          // W^X Win64->SysV trampoline
  dl_close(u32); dl_close(k32)
  return if tick > 0 && sm_x > 0 && wp != 0 then 0 else 1 end
end
```

---

## 2. Ground-Truth Audit of Existing Code

Direct inspection of `origin/main` established five facts that shape this design:

1. **`lib/binfmt/pe.ultra` already emits 90% of what PE dynamic FFI needs:**
   - `pe_build_x86_64_with_imports` (`pe.ultra:476–717`) already emits DOS header + stub (`0x00..0x80`), PE32+ Optional Header (`ImageBase = 0x140000000`, `SectionAlignment = 0x1000`, `FileAlignment = 0x200`, `DllCharacteristics = 0x8160` ASLR + HighEntropyVA + NX), `.text`, `.rdata` (rodata + 8-byte aligned IAT `DataDirectory[12]` + ILT + 40-byte Import Directory Table `DataDirectory[1]` + `"kernel32.dll\0"` + 2-byte aligned Hint/Name Table), and an **optional 3rd RW `.data` section (`PE_SCN_DATA = 0xC0000040`) with zero-init BSS** via `pe_import_spec_set_data` (`pe.ultra:312`).
   - `pe_validate_x86_64` (`pe.ultra:817–1038`) strictly verifies headers, RVAs, section alignment, entry point, ILT, IAT, and Hint/Name tables.
   - `PE_SUBSYSTEM_GUI = 2` is already defined (`pe.ultra:33`), though `pe_build_x86_64_with_imports:638` currently hardcodes `PE_SUBSYSTEM_CUI = 3`.
2. **UltraLang internal calling convention on `windows-x86_64` is System V AMD64, NOT Win64:**
   - `lib/compiler/x86_64.ultra:315` maps internal parameter indices `0..5` to `RDI, RSI, RDX, RCX, R8, R9` even when `nx.is_windows != 0`, and keeps the bump-heap slab base in `R15`.
   - Every existing Win32 IAT call in `x86_64.ultra` (e.g., `WriteFile` at lines `1505–1545`, `VirtualAlloc` at `17505–17525`) manually marshals arguments into Win64 `RCX, RDX, R8, R9` + `[rsp+0x20..]` with a 32-byte shadow space and 16-byte stack alignment.
3. **Win64 `XMM6–XMM15` callee-saved requirement affects inbound callbacks (`ffi_callback_ref`):**
   - `x86_64.ultra` uses `XMM6`–`XMM15` in runtime helpers (e.g., lines `5219–5281`) and in the FP register allocator (`fp_reg_of_slot`).
   - Outbound Win64 calls preserve `XMM6–XMM15` and `R15`, so Windows DLLs will not clobber UltraLang's slab pointer.
   - **Inbound callbacks (`WNDPROC`, `qsort` comparators, DirectWrite/COM callbacks)** MUST save and restore `XMM6–XMM15` (160 B) alongside `RBX, RBP, RDI, RSI, R12–R15` so UltraLang code never corrupts Windows' callee-saved XMM registers. `lib/binfmt/x86_64.ultra:1041` already provides `x64_movdqu_load`; we add a 6-line `x64_movdqu_store` companion (`F3 [REX] 0F 7F`).
4. **Win64 parameter slot sharing differs from System V / AAPCS64 for `ffi_call_fp`:**
   - On System V (`x86_64.ultra:3211–3290`) and AAPCS64, integer registers and XMM/FP registers are independent banks.
   - On Microsoft x64, parameter positions `0..3` share a single 4-slot bank: position `k` is in `RCX/RDX/R8/R9` if integer/pointer, or `XMM0/XMM1/XMM2/XMM3` if float/double (both for variadics); positions `4+` go on the stack at `[rsp + 0x20 + (k - 4)*8]`.
5. **No x86-64 CPU interpreter exists in the repo:**
   - `tests/compiler/ptx_test.ultra` has a PTX interpreter, but x86-64 tests verify native execution or binary structure. For PE dynamic FFI, we combine strict static PE32+ verification + a compact Win64 ABI instruction-sequence checker + live `wine64` execution in Linux Docker.

---

## 3. Detailed Design

### 3.1 Opt-In PE32+ Import Directory & `.data` Layout (`lib/binfmt/pe.ultra`)

To preserve **0-byte overhead** on non-FFI Windows executables, the existing 13-import `PE_DEFAULT_IMPORTS_MASK` (`0x1FFF`) remains unchanged. Four additional `kernel32.dll` imports are added behind bits `13..16`, enabled **only** when `nx.uses_ffi != 0` (`x86_64.ultra:17456–17488`, extended to run when `nx.is_windows != 0`):

| Slot | Constant | `kernel32.dll` Symbol | Purpose |
|---:|---|---|---|
| `0..12` | `PE_IMP_EXIT_PROCESS`..`QUERY_PERF_FREQ` | *(existing 13 imports)* | Core runtime (unchanged) |
| `13` | `PE_IMP_LOAD_LIBRARY_EX_A` | `LoadLibraryExA` | Safe DLL loading (CWD-excluded search flags) |
| `14` | `PE_IMP_GET_PROC_ADDRESS` | `GetProcAddress` | Symbol & ordinal resolution |
| `15` | `PE_IMP_FREE_LIBRARY` | `FreeLibrary` | Module unload + cache invalidation |
| `16` | `PE_IMP_GET_MODULE_HANDLE_A` | `GetModuleHandleA` | `dl_open(0)` self-process handle lookup |

- `PE_DEFAULT_IMPORT_COUNT ()` becomes `17` (for `pe_mask_slot_index`), while `PE_DEFAULT_IMPORTS_MASK ()` remains `0x1FFF` (13 imports) and `PE_FFI_IMPORTS_MASK ()` is `0x1FFFF` (17 imports).
- Because `pe_build_x86_64_with_imports` places the IAT at `rdata_rva + align8(rodata_len)` with one 8-byte `IMAGE_THUNK_DATA64` slot per enabled import, `pe_iat_slot_rva_for_code(code_len, rodata_len, slot)` continues to compute exact IAT RVAs for all 17 slots with zero layout changes.
- Add `pe_rdata_aligned_vsize_for_spec(rodata_len, spec)` and `pe_data_rva(code_len, rodata_len, spec)` so `x86_64.ultra` can compute the exact `.data` section RVA (`rdata_rva + align4096(rdata_vsize)`) before emitting `pe_build_x86_64_with_imports`.
- When `nx.uses_ffi != 0`, attach a zero-initialized `.data` BSS section via `pe_import_spec_set_data(spec, 0, 0, bss_bytes)`:
  - Offset `0..1535` (`1,536 B`): `_ultra_pe_dlsym` 64-entry zero-alloc cache table (`64 × 24 B`).
  - Offset `1536..1551` (`16 B`): `ffi_callback_ref` atomic slot counter (`[0..7]`) + reserved (`[8..15]`) — only allocated when `nx.uses_cb != 0`.
  - Offset `1552..2575` (`1,024 B`): 64-entry callback table (`{ fn_ptr: u64, saved_r15: u64 }`) — only allocated when `nx.uses_cb != 0`.
  - Total `.data` BSS: `1,536 B` (FFI without callbacks) or `2,576 B` (FFI with callbacks), **0 raw file bytes** (`SizeOfRawData = 0`, `PointerToRawData = 0` — already handled cleanly by `pe_build_x86_64_with_imports:593–597` and `pe_validate_x86_64:942–946`!).

### 3.2 Zero-Alloc `_ultra_pe_dlsym` Cache Thunk (`lib/compiler/x86_64.ultra`)

Runtime helper `-118` (emitted only when `nx.is_windows != 0 && nx.uses_ffi != 0`) implements a lock-free, **zero-allocation** `(hmodule, symbol) → proc_addr` cache backed by the 64-slot `.data` BSS table (`24 B` per slot: `{ hmodule: i64, key_hash: i64, proc_addr: i64 }`):

1. **Null check:** if `RDI == 0 || RSI == 0`, return `0`.
2. **Hash computation (0 allocs):**
   - If `RSI < 0x10000` (Win32 ordinal import via `MAKEINTRESOURCEA`): `hash = (RDI * 0x9E3779B97F4A7C15) ^ (RSI | (1 << 63))` (high bit distinguishes ordinals from string hashes).
   - Otherwise (`RSI >= 0x10000`, NUL-terminated ASCII name): 64-bit FNV-1a over `RSI[0..NUL)` mixed with `RDI`, clearing bit 63 (`hash &= 0x7FFFFFFFFFFFFFFF`; if `hash == 0`, set `hash = 1`).
3. **Probe (up to 4 linear slots from `idx = hash & 63`):**
   - Load base address of `.data` cache via RIP-relative `lea r10, [rip + disp_data0]`.
   - If `slot.hmodule == RDI && slot.key_hash == hash && slot.proc_addr != 0`, return `slot.proc_addr` immediately (no Win32 call, no allocation!).
4. **Cache miss → `GetProcAddress`:**
   - Reserve 40 B (`sub rsp, 40`: 32 B shadow + 8 B alignment), move `RCX = RDI`, `RDX = RSI`, call `IAT[PE_IMP_GET_PROC_ADDRESS]` (`call [rip + rel32]`), restore `add rsp, 40`.
   - If `RAX != 0`, store `{ hmodule, key_hash, proc_addr }` into the first empty slot (or evict `idx = hash & 63`), then return `RAX`.
5. **Invalidation on `dl_close(hmodule)` (`bid 252`):**
   - Scan the 64 slots in `.data`; for any slot with `slot.hmodule == RDI`, zero `slot.hmodule` and `slot.proc_addr` before calling `IAT[PE_IMP_FREE_LIBRARY]`. Prevents ABA stale-pointer reuse if a DLL is unloaded and a different DLL loads at the same base address.

### 3.3 `dl_open`, `dl_sym`, `dl_close` (`bid 250..252`)

| Builtin | Internal Entry Args | Win64 Marshaling & Behavior | Return Mapping |
|---|---|---|---|
| `dl_open(path [, mode])` (`bid 250`) | `RDI = path`, `RSI = mode` (ignored on PE) | If `RDI == 0`: `RCX = 0`, call `IAT[PE_IMP_GET_MODULE_HANDLE_A]`. Else scan `RDI` for `\`, `/`, or `:`: if bare name, `R8 = 0x1000` (`LOAD_LIBRARY_SEARCH_DEFAULT_DIRS`, **excludes CWD**); if explicit path, `R8 = 0x1100` (`LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR \| LOAD_LIBRARY_SEARCH_DEFAULT_DIRS`). Call `IAT[PE_IMP_LOAD_LIBRARY_EX_A]` (`RCX = path, RDX = 0, R8 = flags`). | `HMODULE` (`i64`, `0` on failure) |
| `dl_sym(handle, name)` (`bid 251`) | `RDI = handle`, `RSI = name_or_ord` | Call internal helper `-118` (`_ultra_pe_dlsym`). | `FARPROC` (`i64`, `0` on failure) |
| `dl_close(handle)` (`bid 252`) | `RDI = handle` | If `RDI == 0`, return `0`. Invalidate `.data` cache entries matching `RDI`. Call `IAT[PE_IMP_FREE_LIBRARY]` (`RCX = RDI`). | POSIX-compatible: `FreeLibrary != 0 → 0`, `FreeLibrary == 0 → -1` |

### 3.4 `ffi_call` (`bid 253`) — Win64 ABI Marshaling

`x86_64.ultra:9839–9873` currently handles `nx.is_windows == 0` (SysV: `RDI, RSI, RDX, RCX, R8, R9` + stack args `6..10`). For `nx.is_windows != 0`, we emit a parallel Win64 branch supporting all `0..11` integer/pointer arguments (`argc = 1..12`, `n_cargs = argc - 1`):

- **Stack frame sizing:**
  - `stack_slots = if n_cargs > 4 then (n_cargs - 4) else 0 end`
  - `raw_bytes = 32 + (stack_slots * 8)` (32-byte Win64 home/shadow space at `[rsp+0x00..0x1F]` + stack args `a4..a10` at `[rsp+0x20..0x50]`)
  - `frame_bytes = (raw_bytes + 15) & (-16)` — because UltraLang function frames keep `RSP % 16 == 0` at every call site (`x86_64.ultra` prologue pushes `RBP` + aligned frame), subtracting a multiple of 16 guarantees `RSP % 16 == 0` immediately before `call rax`!
- **Argument loading (zero register clobbering):**
  1. `sub rsp, frame_bytes` (plus 16 B scratch slot at `fn_off = frame_bytes` if needed, or load `fn_ptr` last into `RAX`).
  2. For `si` in `4..n_cargs`: load `arg_slots[si + 1]` into `RAX`, store to `[rsp + 0x20 + (si - 4)*8]`.
  3. Load `arg_slots[1..min(4, n_cargs)]` into Win64 GPRs via temporary scratch/order: `RCX`, `RDX`, `R8`, `R9` (using a 4-element Win64 reg table `[X64_RCX, X64_RDX, X64_R8, X64_R9]`, avoiding clobbering source slots by loading into stack shadow `[rsp+0x00..0x18]` first if any arg resides in `RCX/RDX/R8/R9`, then popping/loading `RCX, RDX, R8, R9` cleanly!).
  4. Load `arg_slots[0]` (`fn_ptr`) into `RAX`; `test rax, rax; je skip`; `call rax`; `skip: add rsp, frame_bytes`.
- **Preserved invariants:**
  - `DF = 0` (direction flag clear; `x86_64.ultra` never emits `std`).
  - `R15` (UltraLang slab base), `RBX, RBP, RDI, RSI, R12–R14`, and `XMM6–XMM15` are all Win64 callee-saved — preserved across the foreign call.
  - `RAX` holds the 64-bit integer/pointer return value.

### 3.5 `ffi_call_fp` (`bid 254`, Runtime Helper `-116`) — Win64 Shared-Slot FP Marshaling

On `windows-x86_64`, `ffi_call_fp(fn_ptr, int_args, n_int, fp_args, n_fp, out_fp)` (`RDI..R9` on internal entry) dispatches to a Win64 variant of helper `-116`:

- **Slot-mapping rule (backwards-compatible with RFD0032):**
  - `n_fp_lo = n_fp & 0xFF` (number of `f64`/`f32` values in `fp_args`, up to 8).
  - `fp_mask = (n_fp >> 8) & 0xFFFF` (optional bitmask where bit `k = 1` means Win64 parameter slot `k` comes from `fp_args`, `0` means `int_args`).
  - **Default (`fp_mask == 0`):** integer arguments occupy slots `0..n_int-1`, and FP arguments occupy slots `n_int..n_int + n_fp_lo - 1`. This naturally matches COM / Direct2D / DirectWrite / Win32 methods such as `ID2D1RenderTarget::DrawRoundedRectangle(this, rect_ptr, brush_ptr, stroke_width_f32)` and `msvcrt` math (`sin(x)`, `atan2(y, x)` where `n_int = 0` → `XMM0, XMM1`) with zero call-site changes!
  - **Interleaved (`fp_mask != 0`):** caller sets bit `k` for each FP parameter position (e.g., `(this, float x, ptr, float y)` → `fp_mask = 0b1010`, `n_fp = 2 | (0b1010 << 8)`).
- **Register & stack placement (up to 12 total slots):**
  - Frame: `push rbp; mov rbp, rsp; push rbx; push r12; push r13; sub rsp, 120` (32 B shadow + 64 B stack args `slots 4..11` + 24 B locals; `3` callee pushes + `rbp` = 32 B, plus 8 B return addr + 120 B → `RSP % 16 == 0`!).
  - For slot `k` in `0..min(total, 12)`:
    - Fetch 64-bit value `v` from `fp_args[fi++]` (if FP slot) or `int_args[ii++]` (if int slot).
    - If `k < 4`: store `v` into `[rsp + k*8]` (shadow slot) and load **both** GPR `k` (`RCX/RDX/R8/R9`) and `XMM{k}` (`movq xmm{k}, reg`) — valid for non-variadic Win64 calls and automatically satisfies Win64 variadic calls too!
    - If `k >= 4`: store `v` into `[rsp + 0x20 + (k - 4)*8]`.
  - `call r11` (`fn_ptr`).
  - If `out_fp != 0`: store `movq [rbx + 0], xmm0` and zero `[rbx + 8..24]`. (Note: Win64 returns scalar `float`/`double` in `XMM0`; structs `> 8 B` are returned via hidden `RCX` pointer in Win64, which callers pass explicitly as `int_args[0]`.)

### 3.6 `ffi_callback_ref` (`bid 255`, Runtime Helper `-117`) — Win64 W^X Trampoline

Reuses the exact static 64-slot W^X trampoline architecture already proven on Linux ELF64 (`x86_64.ultra:3292–3360`) and macOS ARM64 (`arm64.ultra`), adapted for PE `.data` + Win64 ABI:

1. **Registration (`rto[117]`):**
   - `RDI = fn_ptr` (internal SysV entry). If `RDI == 0`, return `0`.
   - `lea rcx, [rip + disp_cb_base]` (patched via `pe_data_rva` to `.data + 1536`).
   - `mov eax, 1; lock xadd [rcx], rax` (atomic slot allocation; if `rax >= 64`, return `0`).
   - Store `fn_ptr` (`RDI`) at `[rcx + 16 + rax*16]` and `saved_r15` (`R15`) at `[rcx + 24 + rax*16]`.
   - Return `tramp0_addr + rax * 16` (`lea rcx, [rip + disp_tramp0]; shl rax, 4; add rax, rcx`).
2. **64 Static 16-Byte Trampolines in `.text` (`RX`, never `RWX`):**
   - Each trampoline `i ∈ 0..63` executes `mov r11d, i; jmp xcb_disp_off` padded with `0x90` NOPs to 16 bytes (`1,024 B` total).
3. **Win64 Inbound Dispatcher (`xcb_disp_off`):**
   ```
   ; Entry from Windows (e.g. user32!DispatchMessageW -> WNDPROC):
   ;   RCX=a0, RDX=a1, R8=a2, R9=a3, [rsp+0x28]=a4, [rsp+0x30]=a5
   ;   R11=slot_index (0..63), RSP % 16 == 8
   push rbp; mov rbp, rsp                 ; RSP % 16 == 0
   push rbx; push rdi; push rsi           ; save Win64 callee-saved GPRs
   push r12; push r13; push r14; push r15 ; (7 pushes = 56 B -> RSP % 16 == 8)
   sub rsp, 168                           ; 160 B for XMM6..XMM15 + 8 B align -> RSP % 16 == 0!
   movdqu [rsp +   0], xmm6  ..  movdqu [rsp + 144], xmm15
   ; Shuffle Win64 (RCX, RDX, R8, R9, [rbp+0x30], [rbp+0x38]) -> UltraLang SysV (RDI..R9):
   mov rdi, rcx
   mov rsi, rdx
   mov rdx, r8
   mov rcx, r9
   mov r8,  [rbp + 0x30]                  ; stack arg 4 (past rbp + ret + 32B shadow)
   mov r9,  [rbp + 0x38]                  ; stack arg 5
   ; Lookup (fn_ptr, saved_r15) from .data + 1536:
   lea rax, [rip + disp_cb_base]
   shl r11, 4
   add rax, r11
   mov r10, [rax + 16]                    ; fn_ptr
   mov r15, [rax + 24]                    ; UltraLang slab base!
   test r10, r10; jz null_ret
   call r10                               ; UltraLang callback executes with full slab + SysV ABI!
   ; Restore XMM6..XMM15 + Win64 callee-saved GPRs, return RAX (LRESULT)
   movdqu xmm6, [rsp + 0]  ..  movdqu xmm15, [rsp + 144]
   add rsp, 168
   pop r15; pop r14; pop r13; pop r12; pop rsi; pop rdi; pop rbx; pop rbp
   ret
   ```
   - **Note on stack args 4 & 5 (`[rbp+0x30]`, `[rbp+0x38]`):** For callbacks with ≤ 4 arguments (like `WNDPROC` or `qsort` comparator), reading `[rbp+0x30]`/`[rbp+0x38]` reads caller stack memory; to avoid any potential page fault near stack top when a caller passes < 5 args, the dispatcher reads them only if needed or relies on the caller's stack frame (standard Windows x64 frames always have ≥ 48 B above the return address; even safer: read only `[rbp+0x30]`/`[rbp+0x38]` inside a dedicated 6-arg variant or document the 4-arg-safe default + stack-probe guard). In Slice 2, `WNDPROC` (4 args) and `qsort` (2 args) need only `RCX, RDX, R8, R9` → `RDI, RSI, RDX, RCX`, so **zero reads above `[rbp+0x28]`** are needed for 0–4 arg callbacks!

---

## 4. Compatibility, Security & ABI Details

| Topic | Decision & Rationale |
|---|---|
| **Architecture Scope** | **PE32+ `windows-x86_64` (`0x8664`) AND `windows-arm64` (`0xAA64`)** complete (Slices 1–4). **Round 12 hardening implemented on both targets:** (1) `SizeOfStackCommit` raised to `0x10000` (64 KiB) + inline 4 KiB `__chkstk` stack-probe loops in `arm64.ultra` (`sub sp, sp, #1, lsl #12; ldr x17, [sp]`, `x16/x17` scratch only, `x18` TEB untouched) and `x86_64.ultra` (`sub rsp, 4096; mov rax, [rsp]`, `R11/RAX` scratch only) for every Windows frame `>= 4096 B`; (2) `pe_validate_x86_64` & `pe_validate_arm64` enforce `PE_DLL_CHARS` (`0x8160`: forbids `RELOCS_STRIPPED` with `DYNAMIC_BASE`, requires `LARGE_ADDRESS_AWARE` with `HIGH_ENTROPY_VA`), stack/heap commit bounds, Base Relocation Directory validation if present, and static PIC `.text` scans (`pe_check_pic_x86_64` / `pe_check_pic_arm64`) rejecting absolute `[ImageBase, ImageBase+SizeOfImage)` immediates/literal-pool loads when `DataDirectory[5] == 0`. |
| **SEH / `.pdata` / `.xdata` Unwind Tables** | **Not required** for normal execution: UltraLang never throws C++/SEH exceptions, and traps terminate via `ExitProcess`. Stack-walking debuggers / `RtlVirtualUnwind` crash handlers would need `.pdata` later (tracked as non-blocking follow-up). |
| **DLL Search Order & CWD Hijacking** | `dl_open` uses `LoadLibraryExA` with `LOAD_LIBRARY_SEARCH_DEFAULT_DIRS (0x1000)` for bare DLL names (explicitly **excluding the current working directory**), and `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR \| LOAD_LIBRARY_SEARCH_DEFAULT_DIRS (0x1100)` for paths containing `\`, `/`, or `:`. `dl_open(0)` calls `GetModuleHandleA(NULL)`. |
| **`GetProcAddress` Ordinal vs Name** | Passed directly in `RDX`: values `< 0x10000` are treated by Windows as 16-bit ordinals (`MAKEINTRESOURCEA`); values `>= 0x10000` are NUL-terminated ASCII symbol pointers. `_ultra_pe_dlsym` handles both without dereferencing ordinals. |
| **`PE_SUBSYSTEM_GUI` vs `CUI`** | Default remains `PE_SUBSYSTEM_CUI (3)` for CLI/test programs; Slice 3 exposes `pe_import_spec_set_subsystem` + `--subsystem gui` (or automatic GUI flag when requested) so desktop UI apps launch without a flashing console window. |
| **`ULTRA_LIB_PATH` & `extern`** | `ULTRA_LIB_PATH` (`;` separator on Windows, landed in `f792b52`) is compile-time UltraLang module resolution only and does not affect runtime DLL search. `extern` stays `0` (`check-source.sh` & `bench/index` invariant preserved). |
| **Non-Windows Targets** | Zero behavior change: macOS (`macos-arm64`, `macos-x86_64`) uses Mach-O `dlopen`/`dlsym`, Linux (`linux-x86_64`, `linux-arm64`) uses ELF64 `DT_NEEDED`/`dlopen`/`dlsym`, and `wasm`/`wasi`/`riscv64`/`windows-arm64` continue compiling cleanly and returning `0`. |

---

## 5. Files to Change & Token-Budget Estimate (Post-`v0.88.0` Baseline)

Measured current token counts on `origin/main` (`e1a88fe`, `gpt-tokenizer` `o200k_base`) and estimated post-`v0.88.0` deltas for Slices 1 & 2:

| File | Current Lines | Current Tokens | Estimated Δ Lines | Estimated Δ Tokens | What Changes |
|---|---:|---:|---:|---:|---|
| `lib/binfmt/pe.ultra` | 1,442 | 17,718 | +45 | **+480** | 4 opt-in `kernel32.dll` imports (`13..16`), `PE_FFI_IMPORTS_MASK`, `pe_data_rva`, optional `subsystem` field on `PeImportSpec` |
| `lib/binfmt/x86_64.ultra` | 2,408 | ~26,000 | +10 | **+110** | `x64_movdqu_store` (mirror of `x64_movdqu_load` at line 1041) |
| `lib/compiler/x86_64.ultra` | 17,933 | 264,632 | +290 | **+3,100** | Scan `nx.uses_ffi`/`nx.uses_cb` on Windows; `.data` BSS fixups; Win64 `bid 250–255` lowering; `_ultra_pe_dlsym` (`-118`); Win64 `-116` (`ffi_call_fp`) & `-117` (`ffi_callback_ref` w/ `XMM6–XMM15` save) |
| `lib/compiler/ir.ultra` | 21,525 | 278,017 | 0 | **0** | Already parses & type-checks `bid 250..255` |
| `tests/compiler/pe_ffi_test.ultra` *(new)* | 0 | 0 | +260 | **0** *(new file)* | Static PE32+ FFI import/IAT/BSS checks + Win64 ABI instruction-sequence verifier |
| **Total existing-file delta (Slices 1–2)** | — | — | **+345** | **~+3,690** | **~+0.09%** of `v0.88.0` `same-files` corpus (well inside `+2.00%` once `v0.88.0` baseline is cut!) |

*Note:* During the `v0.88.0` release freeze (`same-files` at `+1.93%` vs `v0.87.0`, ~2.5k tokens remaining), Slices 1–2 MUST wait until the `v0.88.0` token baseline is refreshed.

---

## 6. Testing & Verification Plan

### 6.1 Layer 1 — Static PE32+ Structural Tests (`tests/compiler/pe_ffi_test.ultra`)
- Cross-compile minimal non-FFI and FFI UltraLang programs via `--target windows-x86_64` on macOS & Linux CI hosts:
  1. **Zero-overhead non-FFI proof:** assert `pe_validate_x86_64 == 1`, `NumberOfSections == 2`, and exactly `13` `kernel32.dll` imports (`LoadLibraryExA` absent).
  2. **FFI import & `.data` proof:** assert `pe_validate_x86_64 == 1`, `NumberOfSections == 3` (`.text`, `.rdata`, `.data` with `PE_SCN_DATA = 0xC0000040`, `SizeOfRawData == 0`, `VirtualSize >= 1536`), and all 17 `kernel32.dll` imports (`LoadLibraryExA`, `GetProcAddress`, `FreeLibrary`, `GetModuleHandleA`) present with matching ILT/IAT RVAs and 2-byte aligned Hint/Name entries.
  3. **Fixup resolution proof:** decode every `FF 15 <rel32>` IAT call and `48 8D <modrm> <rel32>` `.data` reference inside `.text`, asserting every computed target RVA lands inside the exact expected IAT slot or `.data` range.

### 6.2 Layer 2 — Win64 ABI Micro-Verifier (Inside `tests/compiler/pe_ffi_test.ultra`)
- Because UltraLang does not ship an x86-64 CPU interpreter (only PTX in `tests/compiler/ptx_test.ultra`), include a ~100-line x86-64 sequence checker verifying:
  - `ffi_call` emits `sub rsp, >= 0x20` (multiple of 16) before `call rax` and matching `add rsp` after.
  - `ffi_callback_ref` dispatcher emits all 10 `movdqu` stores (`F3 [REX] 0F 7F`) and 10 `movdqu` loads (`F3 [REX] 0F 6F`) for `XMM6–XMM15`, plus `lock xadd` (`F0 48 0F C1`) in registration.

### 6.3 Layer 3 — Live Execution Under Wine (Linux x86-64 Docker)
- Run compiled `windows-x86_64` `.exe` binaries under `wine64` inside a `debian:bookworm-slim` (`linux/amd64`) container (`apt-get install wine64` in an opt-in CI/local verification job):
  1. `dl_open("kernel32.dll")` + `dl_sym(h, "GetTickCount64")` + `ffi_call(p)` → non-zero monotonic return.
  2. `dl_open("msvcrt.dll")` + `dl_sym(h, "strlen")` / `"puts"` → exact string length & stdout output.
  3. `dl_open("msvcrt.dll")` + `dl_sym(h, "qsort")` + **`ffi_callback_ref(cmp_fn)`** (allocating from the UltraLang slab & touching `f64` inside the comparator!) → verifies Win64→SysV arg shuffle, `R15` restoration, `XMM6–XMM15` preservation, and sorted output!
  4. `ffi_call_fp` calling `msvcrt.dll` `sin` / `atan2` → verifies `XMM0`/`XMM1` input & `XMM0` return accuracy.
  5. `dl_close(h)` → returns `0` and invalidates `_ultra_pe_dlsym` cache.

### 6.4 What Cannot Be Verified Without a Real Windows 10/11 x64 Host
- Windows kernel high-entropy 64-bit ASLR (`IMAGE_DLLCHARACTERISTICS_HIGH_ENTROPY_VA = 0x20`) loading `.exe` images above 4 GiB.
- Real Windows Defender / SmartScreen heuristics on freshly emitted unsigned PE32+ binaries.
- DirectComposition (`dcomp.dll`), D3D12 hardware swapchains (`dxgi.dll`, `d3d12.dll`), DirectWrite glyph metrics, IMM32 IME composition, and UI Automation (`uiautomationcore.dll`) — Wine's implementations do not faithfully test real Windows DWM/UIA semantics.
- Windows Side-by-Side (SxS) activation contexts & AppContainer `LoadLibraryExA` search behavior.

---

## 7. Risks & Fallbacks

| Risk | Likelihood | Mitigation / Fallback |
|---|---|---|
| **Stack alignment off by 8 B on `ffi_call`/`ffi_call_fp` or `ffi_callback_ref`** (causes `#GP` on `movaps` inside Windows DLLs like `user32`/`ucrtbase`) | Medium | Explicitly assert `frame_bytes % 16 == 0` in Layer 2 verifier and test against `msvcrt.dll` + `user32.dll` (which execute `movaps` heavily) under Wine & Windows. |
| **`LoadLibraryExA` `LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` (`0x1000`) rejects relative paths on older Wine/Win7** | Low | Windows 8+ and modern Wine support `0x1000` natively; if `LoadLibraryExA` returns `0` with `0x1000` on an explicit path, fallback to `LOAD_WITH_ALTERED_SEARCH_PATH (0x8)` (never bare `LoadLibraryA` for untrusted names). |
| **Callback stack-arg read (`[rbp+0x30]`) on 0–4 arg Win32 callbacks** | Low | Default `xcb_disp_off` shuffles only register args `RCX..R9 → RDI..RCX` (safe for all 0–4 arg Win32 callbacks including `WNDPROC`, `TIMERPROC`, `qsort`), avoiding out-of-frame reads; 5–6 arg callbacks can opt in via a separate flag if ever needed. |
| **COM vtable `HRESULT` / `f32` vs `f64` narrowing in `ffi_call_fp`** | Medium | `ffi_call_fp` loads raw 64-bit lanes into `XMM0..XMM3` (`movq`), so callers pass IEEE-754 `f32` bits in the low 32 bits (matching `lib/ui/render/metal.ultra` & `lib/ui/platform/macos.ultra` conventions on ARM64/x86-64). |
| **64-slot callback pool exhaustion** | Low | Matches macOS & Linux (`64` static W^X trampolines); `ffi_callback_ref` returns `0` cleanly on overflow, and a Win32 host needs only `1–2` `WNDPROC` trampolines total (dispatching per-`HWND` via `GetWindowLongPtrA(GWLP_USERDATA)`). |

---

## 8. Phased Implementation Plan & Acceptance Gates

### Slice 1: PE32+ Opt-In FFI Imports + `dl_open`/`dl_sym`/`dl_close` + `ffi_call`
- **Scope:** `lib/binfmt/pe.ultra` (4 opt-in `kernel32.dll` imports, `PE_FFI_IMPORTS_MASK`, `pe_data_rva`), `lib/compiler/x86_64.ultra` (Windows `nx.uses_ffi` scan, `.data` BSS fixups, `_ultra_pe_dlsym` cache `-118`, Win64 `bid 250–253`), `tests/compiler/pe_ffi_test.ultra`.
- **Acceptance Gates:**
  - `pe_validate_x86_64 == 1` for both non-FFI (13 imports, 2 sections, 0 B delta) and FFI (17 imports, 3 sections) `.exe` outputs.
  - Wine Docker live pass: `kernel32!GetTickCount64`, `msvcrt!strlen`, `dl_close` cache invalidation.
  - `S2 == S3` (macOS arm64 + Linux x86-64 Docker), `check-source.sh`, `tests/compiler` + `tests/lang` + `lib`, `bench/index --ci --check`, token-eval `<= +2.00%` vs `v0.88.0`.

### Slice 2: Win64 `ffi_call_fp` + `ffi_callback_ref` (W^X Trampoline & `XMM6–XMM15` Save)
- **Scope:** `lib/binfmt/x86_64.ultra` (`x64_movdqu_store`), `lib/compiler/x86_64.ultra` (Win64 `-116` shared-slot FP marshaling + Win64 `-117` 64-slot W^X trampoline & `XMM6–XMM15` save/restore), extended `tests/compiler/pe_ffi_test.ultra`.
- **Acceptance Gates:**
  - Layer 2 micro-verifier passes on `movdqu` pairs, `lock xadd`, and 16-byte stack alignment.
  - Wine Docker live pass: `msvcrt!qsort` with UltraLang comparator allocating from slab + touching `f64`, plus `msvcrt!atan2`/`sin` via `ffi_call_fp`.
  - Full `S2 == S3` + CI regression & token gates.

### Slice 3: Windows Tier 3 UI Foundation (`lib/ui/platform/windows.ultra` + `windows_ext.ultra` + `dwrite.ultra`)
- **Scope:** `PE_SUBSYSTEM_GUI` support (`--subsystem gui|cui`), pure-UltraLang Win32 window host (`user32.dll` + `gdi32.dll` `CreateDIBSection`/`BitBlt` zero-alloc present, `WNDPROC` via `ffi_callback_ref`, HiDPI Per-Monitor-V2, DWM dark titlebar, clipboard `CF_UNICODETEXT`, file dialogs), `VK_KHR_win32_surface` Vulkan GPU default, DirectWrite COM (`dwrite.dll`), Win32 native menu bar, IMM32 IME, UIA SemTree bridge, and `Shell_NotifyIconW` tray toasts.

### Slice 4: `windows-arm64` PE32+ Dynamic FFI & Round 12 Hardening
- **Scope:** `lib/compiler/win_arm64.ultra` (opt-in 19-import `.idata` adding `LoadLibraryExA`/`GetProcAddress`/`FreeLibrary`/`GetModuleHandleA`, 4th section zero-raw-byte `.data` BSS with `hdr_size = 0x400`, `_wa64_dlopen`/`_wa64_dlsym`/`_wa64_dlclose` `-119..-117`, `.data` GOT fixups `2047`/`2048` sharing `arm64.ultra` `rto[116]` W^X callback trampolines, full `pe_validate_arm64` + `pe_check_pic_arm64`), `lib/compiler/arm64.ultra` (`bid 250..252` for `TD_OS_WINDOWS`, `bid 254` `ffi_call_fp` 9–16 stack int args + Win64 `fp_mask` strip, inline 4 KiB `__chkstk` probe), `lib/binfmt/pe.ultra` & `lib/compiler/x86_64.ultra` (`SizeOfStackCommit = 0x10000`, inline x86-64 `__chkstk` probe, `pe_check_pic_x86_64` + ASLR/stack header validation), `tests/compiler/pe_arm64_ffi_test.ultra`.
- **Acceptance Gates:**
  - `pe_validate_arm64 == 1` for non-FFI (3 sections, 15 imports, `hdr_size = 0x200`) and FFI (4 sections, 19 imports, `.data` BSS, `hdr_size = 0x400`), plus negative PIC/ASLR/stack-commit rejections and `__chkstk` instruction micro-verification on both ARM64 & x86-64.
  - Native `linux/arm64` `wine-8.0` + `Xvfb` live pass: `dl_open`/`dl_sym`/`dl_close`/`ffi_call`/`ffi_call_fp`/`ffi_callback_ref` (`GetTickCount64`, `strlen`, `atan2`, `qsort`), 140 KiB `__chkstk` stack probe, and full Win32 GUI (`CreateWindowExW` 12 args + `WNDPROC` + GDI DIB + `HMENU` + IMM32 + DirectWrite COM + `Shell_NotifyIconW`).
  - Full `S2 == S3` + 3-host CI + Evals + Benchmark green.
