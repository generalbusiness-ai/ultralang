# RFD0014 - Runtime-Owned Create-New File Writes

- Feature Name: `exclusive-artifact-write`
- Status: Experimental implementation; native CLI consumption remains separate
- Author: `exclusive-artifact-write`
- Start Date: `2026-12-20`
- Extends: `RFD0008` (`any-to-any-cross-compilation`), `RFD0013` (`native-cli-contract`, on the native CLI branch)

## Summary

Add `file_write_new path_ptr path_len data_ptr data_len mode`, a general runtime
operation that exclusively creates a file and completes its writes, permissions,
and close through the acquired descriptor. It never unlinks, truncates, or opens
an existing destination for writing. Existing `file_write`, `fd_open`, and native
executable writers retain their existing behavior. This is a fresh-only boundary,
not an atomic-replacement or secure-temporary-artifact API.

## Motivation

A compiler's source-overwrite checks cannot establish that its output is fresh.
Relative, absolute, symlink, hardlink, and imported-source aliases defeat textual
comparison. Refusing existing paths before writing still leaves a check/write
race. The old executable writer unlinks its destination, while ordinary file
writes create or truncate it. Only OS-exclusive creation establishes the required
boundary at the moment the descriptor is obtained.

## Goals and Non-goals

- Preserve every pre-existing destination and symlink target on a collision.
- Support explicit Unix permissions, complete writes, and observable failure.
- Share one parser/checker expression (`ExtCall`) without extending `STATIC_RT_C`.
- Initially support macOS ARM64 native S3 and Cranelift AOT/JIT; add straightforward
  Linux routes without making untested platform-parity claims.
- Do not change NativeCLI/loader consumers, bootstrap policy, process launching,
  existing writer semantics, signal handling, or release defaults.
- Do not promise durability, atomic replacement, pathname ownership after close,
  hostile-directory safety, or cleanup on forced termination.

## Guide-level explanation

```ultra
# Decimal 493 is Unix mode 0755. Both slices have explicit byte lengths.
status = file_write_new out_ptr out_len exe_ptr exe_len 493
```

| Status | Meaning |
| --- | --- |
| `0` | Complete payload, successful FD-bound permission update, successful close |
| `-1` | Invalid request or failure obtaining a descriptor |
| `-2` | Exclusive open reported `EEXIST`; existing destination was not written/chmodded/unlinked |
| `-3` | A descriptor was acquired, but writing, permissions, or close failed |
| `-4` | Unsupported backend/platform; returned without filesystem effects |

On any error, do **not** remove the pathname to retry. A post-open failure may
leave an empty, partial, or complete file, and another actor may have replaced the
pathname. A close failure can follow successful writes and `fchmod`, so `-3` does
not imply that the file remains nonexecutable. No negative result authorizes
pathname cleanup. The caller should surface the failure or select another fresh
output; an owned temporary-artifact lifecycle is a separate API.

## Reference-level explanation

### Boundary and input invariants

The initial supported targets use positive signed-64-bit raw addresses. As with
other raw-pointer operations, the caller keeps the path and payload ranges valid
and stable throughout the call. Payload addresses are handed to the OS writer,
not dereferenced as Rust references.

Before any filesystem effect, reject a nonpositive path pointer, an empty or
negative path length, path lengths above 4095 bytes, embedded NUL, negative data
pointer/length, null data with positive length, mode bits outside `0..0777`, or
signed address-plus-length overflow. A null payload is accepted only for zero
length. These numeric checks do not prove that an arbitrary positive address
range is readable; the OS may report a write fault after creation.

The permission parameter contains only the nine ordinary rwx bits, not file type,
set-ID, or sticky bits. Mode zero is valid. The final mode is exact and intentionally
not filtered by umask; callers choose that policy explicitly.

### Lifecycle

1. Validate numeric bounds, scan the supplied path for NUL, and make a terminated
   private copy. There is no security-relevant path-stat precheck.
2. Open with `O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW`, initial mode
   `0600`. Umask may reduce these initial permissions. Retry interrupted opens;
   classify `EEXIST` separately. No `O_TRUNC`, rename, or unlink is involved.
3. Complete writes using the same FD. Accumulate partial writes, retry `EINTR`,
   and reject zero progress or a short/error result. Do not enable the requested
   executable permissions until all payload bytes have been written.
4. Set exact requested permissions with `fchmod(fd, mode)`, never pathname chmod.
5. Close the acquired FD once on every post-open return path and check the result.
   Do not retry close on `EINTR`: the number may already have been released and
   reused. A close error means uncertain descriptor lifetime, not a safe retry.
6. Return a status without any pathname cleanup. If the pathname was renamed or
   replaced during the call, writes and permissions still affect the acquired
   inode, not the replacement pathname.

An open error other than `EEXIST` does not establish that a pathname is absent.
Filesystem error behavior and concurrent namespace changes remain observable;
this API does not grant continuing ownership of a pathname after returning.

### Implementation boundaries

- `crates/ultra-ir/src/io_parser.rs` and `crates/ultra-check/src/typecheck.rs`
  register the five-argument `ExtCall`; no dedicated IR variant or parser fork.
- `crates/ultra-jit/src/file_write_new.rs` owns the Unix host operation and an
  injectable private syscall boundary for failure/ownership tests. The shared
  builtin extern table also exposes it to effectful JIT and Rust IO VM dispatch.
- `crates/ultra-jit/src/aot/file_write_new.rs` emits a local Cranelift helper,
  reusing the frozen kernel's checked `io_write`. Apple ARM64 variadic `open`
  requires mode on the stack: a seven-instruction private ABI adapter stores
  mode at `[sp]` and calls libc's real two-fixed-argument `open`. It does not reuse
  the old two-argument AOT `fd_open` helper for creation. Linux uses its native
  three-argument register ABI. The helper checks libc open/chmod/close results.
- `lib/compiler/ir.ultra` reserves builtin **112**, arity five. ARM64 calls native
  helper **95**, within the existing **96**-entry table. Adjacent jobs 110/93,
  pair 111/94, and pair WASM 97/98 reservations remain untouched. This change
  introduces no WASM helper slot. The separately owned launch primitive may grow
  native tables for helper 96; integrations must retain both additions.
- `lib/compiler/arm64.ultra` emits the direct macOS/Linux syscall implementation.
  Windows ARM64 explicitly overrides inherited helper 95 with `-4`; x86-64,
  RISC-V, WASM/WASI, self-hosted VM, and legacy C99 emit/return `-4`, not a
  truncating fallback or success-shaped zero.

### Support and validation boundaries

| Route | Initial boundary |
| --- | --- |
| macOS ARM64 Rust host/effectful JIT/Cranelift AOT | Implemented and exercised by focused Rust tests |
| macOS ARM64 S3 | Implemented; shared native fixture and S2/S3 fixed-point check |
| Linux ARM64 S3 | Implemented; same fixture executes in a Linux ARM64 container |
| Linux 64-bit Rust host/JIT/AOT | Implemented; no Linux Rust-host execution asserted here |
| macOS x86-64 Rust host/JIT | Host implementation available; not executed here |
| macOS x86-64 Cranelift AOT | Explicit `-4`; not executed on such a host here |
| S3 x86-64/RISC-V/Windows/WASM/WASI; self-hosted VM; C99 | Unsupported `-4`; execution coverage must be reported per route |
| Other Rust targets | Explicit `-4` before effects |

Executable checks live in `crates/ultra-jit/tests/file_write_new_e2e.rs`, the private
unit tests, and `tests/fixtures/{file_write_new.ultra,check_file_write_new_native.py}`
under that crate. They cover existing files/symlinks/hardlinks, no creation through
a dangling symlink, one winner among concurrent creators, spaces/Unicode, empty
and large payloads, invalid bounds/NUL/modes, actual post-create write faults,
initial and final permissions, interrupted/partial writes, injected chmod/close
errors, and replacement-path preservation through a retained FD. Injection tests
are Rust control-flow tests, not proof that every OS error was induced on S3.

```sh
cargo gc test -p ultra-jit --lib file_write_new -- --test-threads=1
cargo gc test -p ultra-jit --test file_write_new_e2e -- --test-threads=1
cargo gc clippy -p ultra-jit --lib --test file_write_new_e2e -- -D warnings
```

Versioned raw logs/JSON and compiler hashes are separate artifacts. NativeCLI's
source-alias and sandbox suites belong to its consumer owner and must be rerun
on the integrated candidate. No performance or production-cutover claim follows.

## Drawbacks and Alternatives

- `fd_create_new` plus application-level writes would expose FD ownership and
  duplicate partial-write/chmod/close policy in every caller. The bounded complete
  operation is smaller for artifact consumers while remaining general-purpose.
- A lexical guard or path-stat precheck does not solve aliases or concurrency.
- Modifying existing writers would silently change other callers; rejected.
- A C helper would extend the frozen runtime boundary; rejected.
- A low-level operation requires maintained backend implementations and explicit
  unsupported behavior. Post-open failures can leave residue; hiding that by
  pathname unlink would introduce a different correctness/security bug.

## Unresolved Questions and Future Possibilities

A separate slice must define private temporary-directory/artifact handles,
anchored ownership, launch coordination, and normal cleanup. Forced termination,
concurrent namespace mutation, and recovery policies need their own explicit
limits and tests. This file-write operation alone is not that lifecycle and does
not authorize runtime cleanup or native CLI cutover.
