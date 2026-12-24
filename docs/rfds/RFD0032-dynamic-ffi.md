# RFD 0032: Dynamic FFI (`dl_open`, `dl_sym`, `dl_close`, `ffi_call`) & Dependency-Free Metal GPU Compute

- **Status**: Implemented (Slice 1: macOS ARM64 native Mach-O + C99 backend)
- **Date**: 2026-12-24
- **Related**: RFD0028 (`struct C` / `struct(union) C` layout control)

## Summary

UltraLang now provides four minimal, zero-overhead dynamic FFI builtins for calling system shared libraries and Objective-C frameworks (including Apple `Metal.framework`) directly from `ultrac build --target macos-arm64` with **zero external toolchain** (no `clang`, `ld`, `xcrun`, `metal`, Swift, or Objective-C build step):

| Builtin | Signature | Builtin ID | Required Effects | Description |
| :--- | :--- | :---: | :--- | :--- |
| `dl_open` | `dl_open(path [, mode]) -> i64` | `250` | `read, write, alloc, io` | Opens a dynamic library (`mode` defaults to `2 = RTLD_NOW`). Accepts a string literal (NUL-terminated `.rodata`) or a NUL-terminated `bytes` handle. Returns opaque handle or `0`. |
| `dl_sym` | `dl_sym(handle, name) -> i64` | `251` | `read, write, alloc, io` | Looks up symbol `name` in `handle`. Accepts a string literal or NUL-terminated `bytes` handle. Returns raw function/data address or `0`. |
| `dl_close` | `dl_close(handle) -> i64` | `252` | `read, write, alloc, io` | Closes a library handle opened by `dl_open`. Returns `0` on success. |
| `ffi_call` | `ffi_call(fn_ptr [, a0 .. a7]) -> i64` | `253` | `read, write, alloc, io` | Invokes C/ObjC function pointer `fn_ptr` with `0..8` 64-bit integer/pointer arguments in AAPCS64 `x0..x7` and returns `x0`. Null `fn_ptr` safely returns `0`. |

## Zero-Overhead Guarantee for Non-FFI Programs

Programs that do not call `dl_open`/`dl_sym`/`dl_close`/`ffi_call` emit **byte-identical** binaries to pre-RFD0032 compilers:
- No `extern` keyword or declaration syntax is introduced (`extern_decls = 0` on `bench/index/suite.ultra`).
- `macho_build_arm64_exe_symtab` (static pure-syscall Mach-O) and `macho_build_arm64_exe_pthreads` (2-slot GOT) are untouched.
- Only when `na.uses_ffi != 0` on `macos-arm64` does the Mach-O emitter select `macho_build_arm64_exe_dyn`.

## Mach-O Dynamic Binding (`macho_build_arm64_exe_dyn`)

`lib/binfmt/macho.ultra` emits a 16 KiB `__DATA_CONST __got` segment and 160-byte `LC_DYLD_CHAINED_FIXUPS` table binding 5 symbols from `/usr/lib/libSystem.B.dylib` (ordinal 1) with an inline ad-hoc `LC_CODE_SIGNATURE`:

| GOT Slot | Offset | Symbol |
| :---: | :---: | :--- |
| `0` | `+0` | `_pthread_create` |
| `1` | `+8` | `_pthread_join` |
| `2` | `+16` | `_dlopen` |
| `3` | `+24` | `_dlsym` |
| `4` | `+32` | `_dlclose` |

No additional `LC_LOAD_DYLIB` entries are linked at build time; system frameworks (`libobjc.A.dylib`, `Foundation.framework`, `Metal.framework`, etc.) are loaded on demand via `dl_open`.

## ARM64 AAPCS64 & Objective-C `objc_msgSend` ABI

In `lib/compiler/arm64.ultra`, `ffi_call` stages `arg[0]` (`fn_ptr`) into scratch register `x12`, stages `arg[1..argc-1]` into `x0..x7`, guards `cbz x12`, and executes `blr x12`. UltraLang's slab/heap base register (`x28`) and register-allocated locals (`x19..x27`) are all AAPCS64 callee-saved, so foreign C/ObjC/Metal calls preserve UltraLang state automatically.

### Passing `MTLSize` to `objc_msgSend`

On ARM64 AAPCS64, composite structs larger than 16 bytes (that are not HFA/HVA) are passed **indirectly by pointer** in the corresponding `xN` argument register. `MTLSize` (`{ uint64_t width, height, depth; }`, 24 bytes) matches RFD0028 `struct C`:

```ultra
struct C MTLSize
  width:  u64
  height: u64
  depth:  u64
end
```

Allocating `grid = alloc MTLSize` and `tg = alloc MTLSize` and passing them directly to `ffi_call(fn_msg_send, enc, sel_dispatch, grid, tg)` passes their addresses in `x2` and `x3`, matching `clang -arch arm64` `objc_msgSend` codegen identically.

## Dependency-Free Metal Compute Example & Measurements

See `examples/metal_compute/main.ultra`:
```sh
ultrac build --target macos-arm64 examples/metal_compute/main.ultra -o /tmp/metal_compute
/tmp/metal_compute
```

Measured on **Apple M4 Pro** (macOS ARM64, 49 KB standalone Mach-O, `otool -L` shows only `/usr/lib/libSystem.B.dylib`, `codesign -vv` valid on disk):
- **Workload**: `out[i] = a[i] * 2.0f + b[i]` over `1,048,576` IEEE-754 `f32` elements (12 MiB unified shared memory).
- **Correctness**: `0` bit mismatches across all `1,048,576` elements.
- **MSL runtime compile (`newLibraryWithSource:options:error:`)**: ~348 ms cold, ~1.2 ms warm shader cache.
- **Steady-state GPU dispatch + `waitUntilCompleted` (20-run avg)**: **235–265 µs** (vs **494–514 µs** pure-UltraLang CPU loop, ~2× faster even including command-buffer creation, encoding, commit, and host sync).

### Sandbox Notes

- **Network-denied sandbox** (`(allow default) (deny network*)`): works cleanly (exit 0); Metal requires zero network access.
- **Strict deny-default Seatbelt sandboxes**: macOS `MTLCreateSystemDefaultDevice` and `newLibraryWithSource:options:error:` require dyld shared cache access, IOKit GPU user-client access (`AGXDeviceUserClient`), and Mach IPC (`com.apple.MTLCompilerService`); denying those causes macOS frameworks to abort (`SIGABRT`).

## Target Matrix

- **`macos-arm64` (native Mach-O)**: Full support (`_dlopen`, `_dlsym`, `_dlclose`, `ffi_call`).
- **`c99` backend**: Full support (`<dlfcn.h>` + typed function pointer cast).
- **Other backends (`linux-*`, `macos-x86_64`, `windows-*`, `wasm`, `wasi`)**: Compile cleanly and return `0` (Slice 2 can add ELF `DT_NEEDED`/`dlopen` and Windows `LoadLibraryA`/`GetProcAddress`).
