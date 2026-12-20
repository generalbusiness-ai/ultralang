# RFD0015 - Direct Native Argv-Vector Launch

- Feature Name: `native-execv`
- Status: Proposed; isolated implementation, no consumer cutover
- Author: `native-execv`
- Start Date: `2026-12-20`
- Extends: `RFD0005`, `RFD0008`

## Summary

Add `proc_execv(path_ptr, path_len, argv_vec) -> i64`, represented as an
`ExtCall`, without changing existing `proc_exec`. The first supported target is
macOS ARM64. A direct Darwin kernel `posix_spawn` call provides synchronous exec
errors without an error pipe or any fork-child userspace. One relocation-free
assembly core is shared by Rust JIT, Cranelift AOT, and the self-hosted emitter.
This is not a CLI migration, bootstrap cutover, or production-readiness claim.

## Motivation and guide

The existing native `proc_exec` may tokenize an absolute command or invoke a
shell; its exec-failure status can be indistinguishable from a program exiting
127. Other callers retain that contract. The new primitive accepts byte spans
and never interprets argument contents.

`argv_vec` is a live `vec` of **flat `(ptr, len)` pairs**, excluding argv[0]. The
helper prepends the exact path bytes as argv[0]. Consumers should use a named
argument builder/ByteSpan abstraction retaining backing buffers until return,
not distribute positional tuples throughout application code. An empty vector
means no user arguments. An empty span is one empty argument, not omission.

There is no shell, PATH search, quote removal, whitespace splitting, expansion,
stream capture, environment override, PID API, or process-group manipulation.
Relative paths are relative to the inherited current directory. Explicit
kernel shebang interpretation is allowed; executable text without a valid image
or shebang returns ENOEXEC rather than implicitly invoking a shell.

## Reference contract

- Native vector header is `{data, len, cap}` in three 64-bit words. Its data
  contains alternating pointer and signed byte-length words. Rust JIT validates
  tagged vector handles and snapshots their elements into this same layout.
- The vector and every supplied nonempty raw span must be live, readable, and
  stable throughout parent preparation. A valid live vector is a precondition,
  not a claim of safety for arbitrary forged S3/AOT pointers.
- Odd vector length, inconsistent native length/capacity, null nonempty spans,
  negative lengths, address overflow, and embedded NUL are rejected before
  launch. Zero-length spans may have null pointers. Non-UTF-8 bytes are accepted.
- At most 4096 arguments and 4096 environment entries are accepted. A private
  1 MiB mapping bounds pointer arrays and all NUL-terminated copies. Bounds
  failures return E2BIG; the kernel independently enforces its ARG_MAX.
- The parent copies the actual path, every argument, and the inherited
  environment before spawning. The internal fourth core argument is envp:
  `_NSGetEnviron()` for Rust JIT/AOT; the native entry environment saved at
  `[x28+40]` for S3. Concurrent unsafe environment mutation or backing-buffer
  mutation during preparation is outside this contract.
- Stdin, stdout, stderr and other non-CLOEXEC descriptors are inherited as the
  kernel sees them. **Closed descriptors 0/1/2 remain closed.** The helper opens
  no descriptors, does not flush or capture streams, and changes none of the
  parent's descriptor state. Inheritance of unrelated existing descriptors is
  the caller's responsibility.
- Nonnegative return is the child's exit status 0..255, including 127, or
  `128 + signal` for signal termination. These encodings can overlap: 143 alone
  does not distinguish exit(143) from SIGTERM. Negative return is actual
  spawn/wait/mapping errno, EINVAL for malformed input, or EIO for impossible
  kernel result/status shapes. Unsupported backends return -95 before effects.
- Successful launch waits for exactly the returned positive PID. Wait retries
  EINTR, not unrelated errors. There is no arbitrary PID kill and no wait(-1).
  The caller must not install a competing reaper, ignore SIGCHLD, use
  SA_NOCLDWAIT, or externally trace/stop the child. ECHILD is reported negatively,
  never translated to success. A nonterminating program can make this
  synchronous API wait forever; this is not a timeout/cancellation API.
- All private mappings are unmapped after validation failure, spawn failure,
  wait failure or child exit. Cleanup failure remains negative, never a
  plausible child status. There are no close retries or error-pipe descriptors.

## Kernel protocol and atomicity

The inspected SDK is macOS 26.5, with `SYS_posix_spawn=244`,
`SYS_wait4_nocancel=400`, `SYS_mmap=197`, `SYS_munmap=73`. Darwin ARM64 uses
`svc #0x80`, syscall number in x16, carry for errno. The spawn ABI is:

`posix_spawn(pid_t *pid, const char *path, const descriptor *adesc, char **argv, char **envp)`.

The implementation passes a valid aligned stack PID output and NULL descriptor
(default attributes/file actions). It checks both carry and nonzero result,
then waits on exactly that PID. There is **no userspace error protocol** to
short-read, corrupt, or block on an unrelated inherited write end. Failed exec
is a syscall error, not program status 127. Internal failed-child cleanup may
finish asynchronously after the syscall returns; the isolated cleanup test
checks bounded eventual disappearance and rejects any waitable failed zombie. No child-side allocation, mutex,
libc, Rust, or JIT operation exists: process creation/image activation is kernel
work, not a user fork branch.

The matched host kernel is Darwin 25.5.0 / `xnu-12377.121.6~2`, macOS 26.5
(25F71). Pinned Apple source tag `xnu-12377.121.6`, peeled commit
`ac9718fb1af618d5ce8678d0dc6e8a58f252216f`:

- [syscalls.master, syscall 244](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/kern/syscalls.master)
- [kern_exec.c, posix_spawn](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/kern/kern_exec.c): accepts NULL adesc; copies PID only on success; on failure explicitly performs an internal reap, marks `p_posix_spawn_failed`, and exits the failed process.

These references establish the mechanism, not support for every Darwin release.
Executable tests must establish host behavior separately. Ordinary `pipe` plus
`fcntl` was rejected: its foreign concurrent fork/exec leak window is not fixed
by a mutex private to this API. There is no such fallback here.

## Source authority, bootstrap, and backend boundaries

`lib/compiler/native_execv_macos_arm64.S` is the only authoritative assembly.
Rust `global_asm!` assembles it; AOT defines an object function from the exact
label-delimited linked bytes. `lib/compiler/native_execv.ultra` is a mechanically
generated instruction table consumed by the existing ARM64 emitter. The core
preserves x19..x28, SP alignment and the native x28 arena register; all branches
are internal and the core has no relocations.

`crates/ultra-jit/tests/execv_core_codegen.py --write` uses Apple's assembler as
a **developer regeneration/reference dependency**, checking zero relocations.
The normal Rust test compares linked bytes and a source-drift fingerprint with
the committed table. Normal Ultra-only builds consume that table directly:
no assembler, Rust, linker, or C is invoked by S2/S3. Editing the canonical
assembly still requires the developer reference assembler; this is not a fully
Ultra-only core-maintainer workflow.

Builtin ID 113 and native runtime ID 96 are reserved, with at least 97 native
slots. Adjacent reservations 110/93, 111/94, and 112/95 are not implemented here.
Unsupported native OS/ISA, self-hosted VM, WASM/WASI and C emission return the
reserved unsupported result -95 (not a claim of host-specific errno numbering); C emission adds
only a constant unsupported mapping, no new C helper body. Linux is not claimed.
`STATIC_RT_C`, CLI, loader and bootstrap files remain unchanged.

Compiler producer source contains a registry string and emitted instructions,
not a literal invocation of the new builtin. An old seed is not required to
parse a consumer containing literal `proc_execv` before building a current-source
producer. `proc_execv_native.py` verifies pinned S0 SHA256
`37be1d7e670f50c19aff14db8a84f1c52182368c460ec03db644332f38d15bf4`,
then builds current S1 -> S2 -> S3 with identical explicit macos-arm64 options
and environment exactly `PATH=""`, verifies S2 == S3, and separately builds
new-builtin consumers with S3. It records source inventory, pulled producer
capsule hash, actual argv/env/cwd, producer/artifact hashes and command exits in
lineage JSON. The Rust test separately uses Cranelift S1 (retaining existing
chmod/developer-PATH requirements) -> S2 -> S3 as **reference validation only**;
that reference is not the native bootstrap proof. Current source libraries,
including the new generated module, must be available; no embedded-loader table
change or disk-free embedded-library claim is included.

## Validation and limitations

Keep validation executable in `proc_execv` unit tests, `proc_execv_e2e.rs`,
`proc_execv_native.py`, the ABI fixture, and the optional codegen reference check. Tests cover literal
boundaries, native 127 versus exec errors, explicit shebang behavior, inherited
environment/stdio, closed stdio, FD exhaustion, exact-PID cleanup, EINTR, signal
mapping, competing-reaper errors, byte identity, ABI preservation, and S3
producer/consumer separation. Sandbox denial is exercised only when the host
provides sandbox-exec. Concurrency controls launch unrelated processes during
JIT execution; they are correctness tests, not benchmarks.

No fork/error-pipe fault injection applies to this implementation. General
kernel failure injection and untested Darwin versions remain outside the claim.
No resource-slot policy, private workspace lifecycle, stream capture, secure
temporary file creation, CLI cutover, or deployment is part of this slice.
