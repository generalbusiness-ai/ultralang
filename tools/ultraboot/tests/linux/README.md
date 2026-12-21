# Linux native boundary

The orchestration, canonical policy, filter and launcher generation are pure
Ultra. Enforcement deliberately trusts the Linux kernel, bubblewrap, util-linux
`setpriv`, the shell and the small explicitly granted OS utility/library set.
This is **not** a pure-Ultra sandbox or a bootstrap from nothing.

## Contract

- `ubl_policy(root, seed, out, control, installed)` returns byte-canonical JSON
  containing the exact launcher argv and the SHA-256 of its classic-BPF filter.
- `ubl_prepare(root, seed, out, control, e)` writes `build.json`,
  `installed.json`, `network.bpf`, `build-launch.sh`, `installed-launch.sh` in
  control. The native wrapper creates the three private-tmp directories.
- `ubl_probe(r, control)` journals direct execution, inherited-shell read and
  explicit-loader read denials for three pre-calibrated safe dynamic ELF files
  at `control/probes/{python3,rustc,cc}`. Direct execution must return 126 and an
  actual permission error; a missing executable does not pass. These safe
  aliases are not a claim that Rust/Python/C toolchains are installed.
- The wrapper exclusively creates OUT mode 0700. The owner's pure policy CLI
  writes `OUT/.ultraboot-root-claim` as `ultraboot-reserved-v1\nCONTROL\n`.
  The core permits only that exact marker plus the launcher's actual
  `boundary-build.status` before exclusively creating `OUT/build-claim`.
- Source, seed, OUT and control must be canonical, disjoint where appropriate,
  outside `/tmp`. Source grant roots must not be symlinks. No broad read or exec
  grant for control, `/usr`, `/lib`, host `/tmp` or `/proc` exists.
- Each entry first bind-mounts a private tree over `/tmp`, then installs
  Landlock filesystem restrictions and seccomp. Build and installed use
  **different** private trees, preventing installed access to build scratch.
  Compiler `/tmp/ultrac_test_PID` and `/tmp/ultrac_run_PID` remain functional.
- Root bind mounts are `nodev`. All core entries additionally use exactly
  `--dev-bind /dev/null /dev/null`; there is no broad `/dev` or `/dev/zero` grant.
  After Landlock/seccomp, the entering shell must successfully write bytes to
  `/dev/null`, then reopen/read it and observe empty EOF with read status 1.
  Status 2 (including an EACCES redirection error) fails before the target or
  kernel status file is written. This prevents a failed null redirection from
  being misattributed as a permission denial of the intended probe target.
- The post-setpriv shell refuses UID 0 in any UID field, nonzero effective
  capabilities, `NoNewPrivs != 1`, or `Seccomp != 2`. Actual kernel status is
  retained at `OUT/boundary-build.status` and
  `OUT/installed/boundary-installed.status`. `ubl_probe` independently reads and
  validates the pure driver's actual `/proc/self/status`, retaining it at
  `OUT/linux-kernel-status.txt`. The pure driver inherits the same
  PID/credentials/boundary through exec; descendants inherit enforcement.
- Only `/proc/self/status` is granted for the entering PID. `/proc/self/exe`
  resolves to each already read-granted executable inode. No new proc mount or
  PID namespace is required (Docker may refuse unprivileged proc mounts).
- Unknown/compat architectures and x32 syscalls return EPERM. Both ABI filters
  deny every network syscall, all three io_uring entry points, memfd creation,
  ptrace/process_vm/pidfd_getfd, open-by-handle and namespace/mount escape paths.
- Source is additionally read-only bind-mounted, denying metadata writes that
  Landlock does not handle. Landlock cannot restrict stat metadata and some
  other metadata operations. This is a read/write/exec boundary, not invisibility. There is no
  Landlock ABI downgrade or unsandboxed/privileged fallback.

## Setup and native proof

Build the setup-only image (network/package installation happens **here only**):

```sh
docker build --target boundary -f tools/ultraboot/ci/Dockerfile.linux-boundary -t ultraboot-boundary .
# Default final stage: prebuilt OS oracles for the separate supplemental suite.
docker build -f tools/ultraboot/ci/Dockerfile.linux-boundary -t ultraboot-tests .
```

On local OrbStack, prefix Docker commands with `DOCKER_CONTEXT=orbstack` rather
than changing the global Docker context. The base image is digest-pinned;
installed package versions are retained in
`/boundary-packages.txt` for the minimal `boundary` stage and
`/tests-packages.txt` for the default `tests` stage. Both stages assert that
Python/Rust/C compiler executables are absent. The test stage adds prebuilt
Perl/Digest::SHA, coreutils, grep, sed, mawk, diffutils, findutils, tar, gzip and
`locales-all`; it verifies `en_US.UTF-8` without running `localedef`. Perl and its
libraries remain **ungranted by the core policy**. Only the separate supplemental
oracle profile may grant them. The test launcher must override the inherited
wrapper entry point with `--entrypoint /bin/sh`. The
host must permit unprivileged user namespaces and the required Landlock rights
(including truncate/refer). `setpriv` must support both native Landlock and raw
seccomp filter loading (tested with Debian Trixie util-linux 2.41.5).

Before proof, download and independently verify the historical host-native seed
against `bootstrap/seed.json`. Supply the matching SHA as an explicit assertion
of that external verification. `--verified-seed-sha256` is **not** itself a hash
check: an unverified seed must never be run merely because that flag matches.
The pure driver independently rechecks the actual seed bytes before S1.

```sh
docker run --rm --cap-drop ALL \
  --security-opt no-new-privileges --security-opt seccomp=unconfined \
  -v "$PWD:/source:ro" -v "$SEED_DIR:/seed:ro" -v "$PROOF_DIR:/work" \
  ultraboot-boundary --source-root /source --seed /seed/ultrac-linux-arm64 \
  --out /work/new-proof \
  --verified-seed-sha256 5b0a3d6008ad9a31329413af59821541761b7dd4178555d7cdc480dcad011e85
```

The outer seccomp override permits native boundary setup; it is **not** proof
of isolation. The inner filter and kernel status/behavioral denials are proof
inputs. No downloads occur during proof. No compiler/backend/runtime changes
are required. ARM64 and x86_64 each require a native kernel execution to claim
live evidence; an emulated x86 ELF on an ARM kernel is not an x86 seccomp proof.

Full proof has three distinct entries: build must return pending status 75,
installed verification executes under its own profile, and the pure finalizer
consumes the actual installed exit status. Only the finalizer publishes success.
The installed handoff is `/usr/bin/env -i PATH= /bin/sh
CONTROL/installed-launch.sh CAPSULE/bin/ultraboot ...`.

## Focused tests

`policy.ultra` includes a bounded classic-BPF interpreter testing ARM64/x86_64,
compat/x32 denial, all network entry points, io_uring, and shell quoting. Run it
with a native self-hosted compiler's `test --native` command.

For a smaller live proof, compile `prepare/main.ultra` with the verified seed,
then inside the same non-root image run:

```sh
/bin/sh /source/tools/ultraboot/tests/linux/run-boundary.sh \
  /source /seed/ultrac-linux-arm64 /seed/prepare /work/new-boundary-proof
```

This checks real ELF/shell/loader/network denials, native compilation with S0,
fresh compiler build/run, compiler test execution through private `/tmp`,
installed source/seed/stage read denial, separate installed scratch, and refusal
to execute the target when the BPF filter is deliberately malformed. A second
negative launcher removes only the actual null dev-bind while retaining the
real LL/BPF/guard; it must exit 125 before executing the target. Installed read
probes do not hide errors with an in-boundary `/dev/null` redirection. The native
`file` oracle has exact read grants for `/etc/magic` and
`/usr/lib/file/magic.mgc` (Debian's share-directory symlink resolves there).

`run-wrapper-negative.sh ROOT SEED NEW_EXTERNAL_WORK` checks missing/wrong seed
verification assertions, duplicate flags, relative and host-/tmp outputs,
input/output overlap, existing outputs, seed symlinks, and symlinked grant roots. Use an
output path containing spaces, apostrophes, semicolons and dollars to exercise
actual argument quoting. All outputs belong outside the checkout.

### Canonical control-byte audit unit

Run `control-audit/run.sh ROOT VERIFIED_NATIVE_SEED NEW_EXTERNAL_WORK` on native
Linux ARM64. It compiles `control-audit/main.ultra` with the verified seed and
imports the actual `tools/ultraboot/build.ultra`, constructing real `UbBuild`
values with fresh control/output directories for each case.

The baseline requires `ubb_policy == 1`. Individually appending a byte to build
JSON, installed JSON, BPF, build launcher and installed launcher must instead
return 0 with error 5600 and offsets 0, 0, 1, 2 and 3 respectively. Every call
requires zero compiler children and an empty command journal. JSONL results and
all canonical/corrupted fixtures are retained under the new external work root.
This is a bounded byte-comparison unit test, not a kernel-confinement claim; the
native enforcement proof remains separate.

## Enforcement sources reviewed

- util-linux v2.41.5 `sys-utils/setpriv.c`, `do_seccomp_filter`: raw 8-byte
  `struct sock_filter` records, no-new-privileges before loading, fatal failure.
  It loads seccomp, then Landlock, then execs the requested command.
- util-linux v2.41.5 `sys-utils/setpriv-landlock.c`: opens rule roots O_PATH,
  handles its complete known FS access set through truncate, adds each rule,
  sets NNP, calls `landlock_restrict_self`, and fails on every kernel error.
- Linux UAPI `include/uapi/linux/{landlock,filter,seccomp,audit}.h`, ARM64
  asm-generic syscall numbering and x86 `syscall_64.tbl`: architecture constants,
  classic-BPF layout, EPERM action and network/compat syscall identities.

Sources: https://github.com/util-linux/util-linux/tree/v2.41.5/sys-utils and
https://github.com/torvalds/linux/tree/v6.12/include/uapi/linux .
