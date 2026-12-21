# RFD0017 - Cooperative Native Temporary Artifact Workspaces

- Feature Name: `native-temp-artifact-workspace`
- Status: Proposed boundary; API/IDs awaiting ACK; runtime implementation not started
- Author: `native-temp-artifact`
- Start Date: `2026-12-21`
- Extends: `RFD0014` (`exclusive-artifact-write`); adjacent NativeCLI and execv contracts remain separately owned

## Summary

Give native run/test callers one runtime-owned private directory and one artifact,
managed by an opaque generation-checked process-local capability. Creation,
writing/sealing, and structured normal disposal are intrinsic operations; callers
never supply a cleanup pathname. The supported namespace is cooperative and
trusted, including same-UID parents, children, and background processes. This is
not a container, a hostile-child sandbox, an atomic compare-and-unlink primitive,
or a claim of FD-backed execution on macOS.

## Motivation and Scope

`file_write_new` prevents overwriting an existing destination, but closes its FD
before returning. It does not make a later pathname launch or unlink owned. The
first milestone is a usable workspace for NativeCLI run/test: emit bytes, obtain
a fresh artifact, seal it, invoke the separately owned execv contract, then dispose
normally on both success and error. No compiler, loader, or CLI policy is changed
by this proposal. Commit `b31ab11` remains immutable.

No signal handlers, recursive temporary trees, arbitrary filenames, janitors,
prefix scans, PID-reuse heuristics, automatic crash recovery, or production cutover
are part of this slice. No Launched state is invented by a caller notification.

## Proposed Public API — Approval Requested

The current builtin parser/typechecker recognizes registered names globally.
Leading underscores or an ordinary library wrapper do not make a builtin
inaccessible. Do not describe a numeric dispatch builtin as private without a
real enforced boundary. Prefer these three explicit, small public operations:

| Operation | Arity | Proposed builtin/native IDs, not yet reserved |
| --- | --- | --- |
| `temp_artifact_new(parent_ptr, parent_len, path_out, path_capacity)` | 4 | 114 / 97 |
| `temp_artifact_seal(cap, data_ptr, data_len)` | 3 | 115 / 98 |
| `temp_artifact_dispose(cap)` | 1 | 116 / 99 |

Only RFD0017 is allocated. The previously tentative private 114/97 reservation
must be confirmed for this public shape; 115/116 and 98/99 require explicit ACK.
Ref/worktree collision checks precede any registry change. Combining these helpers
with writer 112/95 and execv 113/96 requires native tables through index 99, hence
**100 entries**, preserving every intervening entry and initialization loop.
No WASM helper slot is requested; unsupported routes return `-4` before effects.
Rust extern tables must be counted from actual entries, not an assumed increment.

### Results

`new` returns a positive opaque capability, never zero, on success. `seal` and
`dispose` return zero on success. Negative results are:

- `-1`: invalid arguments/capability/state, or setup failure with no remaining
  owned resources known after completed cleanup. Invalid requests have no effects.
- `-2`: bounded creation-name collision retries exhausted, with no newly owned
  workspace left. This is not permission to remove the colliding name.
- `-3`: write/seal/setup/disposal failed after resource acquisition, or ownership,
  close lifetime, or residue is uncertain. Residue may remain; no pathname retry.
- `-4`: platform/backend unsupported before filesystem or output-buffer effects.

For `new`, a negative result leaves the caller's output buffer unchanged under the
raw-buffer precondition. A setup failure attempts normal disposal only of known
owned resources in the cooperative namespace; uncertain cases report `-3`.

## Guide-level Explanation

Proposed flow; these APIs are not implemented yet:

```ultra
# Caller-owned buffer stays alive through launch and disposal.
path = buf_alloc 4096
cap = temp_artifact_new parent_ptr parent_len path 4096
# Check cap > 0 before reading path. Success writes one NUL-terminated path.

# Emit before allocating the workspace when possible, so compiler failures need
# no workspace cleanup. The shown byte buffer was already successfully emitted.
status = temp_artifact_seal cap (bytes_ptr executable) (bytes_len executable)

# If status == 0, use the separately approved execv interface while cap remains
# alive. Save any launch/program result instead of exiting before disposal.
# This path-based launch is NOT an FD-backed launch or an intrinsic Launched state.

cleanup = temp_artifact_dispose cap
# Report original and cleanup errors deliberately, then return/exit once.
```

The actual caller must validate all results. It must not call an exit-on-error
helper between successful `new` and `dispose`. Runtime setup failures, write
failures, negative execv errors, nonzero child status, and successful child return
all have explicit normal cleanup paths. An interrupted/killed CLI is different.

## Reference-level Explanation

### Domain and Capability Lifetime

A live record contains the generation/kind, state, retained trusted-parent FD,
private-directory FD, artifact FD, original inode identities, runtime-generated
child basename, fixed artifact basename `program`, and a private copy of the
absolute launch path. The public capability is an opaque integer token, not an
FD, a raw struct pointer, or a pathname. It is not persistent or transferable to
another process. No cryptographic secrecy or isolation from malicious in-process
code is claimed.

Validate kind, slot, generation, and state before touching a descriptor. Reusing a
slot changes generation; retire it instead of wrapping generation into an old
valid token. Reject forged/malformed/stale/cross-kind tokens and double disposal.
Serialize concurrent operations on a record; correctness comes before concurrency
optimizations. Retain FDs until the corresponding normal cleanup step, with
close-on-exec set atomically on acquisition. No runtime FD numbers are exposed.

The states are:

```text
new success -> Open
Open + invalid seal input -> Open (no effects)
Open + complete write/chmod -> Sealed
Open + post-write/seal failure -> Failed
Open | Sealed | Failed + disposal attempt -> Closed (token invalidated)
```

Sealing is one-shot. No append, reset, truncate, reopen, or retry of a partially
written artifact is provided. A Failed record accepts disposal only. Closed is
not a lease or a callable live handle, even if disposal reported residue. Never
retry close on EINTR or on an uncertain descriptor number.

### Creation and Path Output

The caller supplies a readable, stable, **absolute trusted parent path**, normally
a physical system temporary directory or a caller-created private test directory.
The runtime opens and retains that directory with no-follow/close-on-exec rules;
it does not clean or remove the supplied parent. The caller must keep its identity
and pathname stable. Trust is an explicit scope assumption, not inferred from a
prefix, ownership bit, package name, or a successful stat.

Validate path length/NUL/absolute form, pointer arithmetic, writable output range,
and enough room for the bounded generated suffix plus terminating NUL before
filesystem effects. Accept at most a 4095-byte complete artifact path. The caller
owns the output memory and keeps it alive; the capability does not extend a stack
buffer's lifetime. Output bytes are a launch-path copy, not cleanup authority.

Use an OS-entropy generated single-component name and atomic `mkdirat`/EEXIST
handling beneath the retained parent FD; never reuse a colliding directory.
Create with permissions no broader than `0700`, obtain its directory FD, and set
exact `0700` through that FD when acquisition succeeds. A restrictive umask may
make acquisition fail; handle that as setup failure, not by changing process-wide
umask or pathname chmod. Ancillary ACL/isolation guarantees are outside scope;
the selected parent must have compatible trusted policy.

Create exactly `program` relative to the private-directory FD using
`O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC`, initial mode at most `0600`. Retain the artifact
FD and identities. Register the Open capability and copy the bounded absolute
path into the caller buffer only after successful acquisition. No arbitrary
parent/child path is accepted by later operations.

### Write and Seal

`seal` accepts a stable caller payload with the same numeric/raw-pointer bounds
as RFD0014. Zero length may use a null payload; other invalid requests fail before
writes. Reuse the checked partial-write/EINTR core through the retained FD, then
apply exact mode `0700` with `fchmod`. Keep the FD open. Zero status means complete
writes and successful permission update, not a successful close or durable data.
It is deliberately a different lifetime from `file_write_new`.

Where an observed directory/entry identity no longer matches the retained object,
fail with `-3`/Failed and do not publish success. Writes already in progress can
have affected only the retained inode, not its replacement pathname. This is not
a promise that every hostile racing mutation can be detected. Sealing validates
permissions/completion, not executable format, instruction safety, or source trust.

### Launch Contract

There is no Launched operation or Boolean mark. The runtime does not know whether
a copied path was passed to execv, whether launch succeeded, or whether descendants
continue using that path. NativeCLI owns invoking execv after seal, retaining the
capability until its synchronous launch/wait returns, and disposing afterward.
The child and any descendants must stop using the workspace before disposal and
must not mutate its namespace or retained descriptors.

macOS path-only spawning remains path-only. Identity checks followed by execve do
not become atomic FD execution. If an FD-backed launch or hostile-mutator guarantee
is required, this scope is unsupported until the launch primitive/platform can
supply it; do not relabel the path flow as such.

### Normal Disposal and Namespace Mutations

Dispose accepts only a runtime capability. Under the cooperative namespace it may
unlink the one expected owned artifact through the private-directory FD, remove
the expected private directory through the retained parent FD, and close retained
FDs once. Keep descriptors while checking/removing owned entries. Do not recurse,
walk a prefix, search for moved files, follow symlinks, or unlink caller-provided
paths. Unexpected directory contents are residue, not additional cleanup work.

Observed renames, missing entries, replacements, unexpected contents, close errors,
or an unstable parent path produce `-3` and appropriate residue. On an observed
foreign replacement, do not unlink that entry or search for the original inode;
close only still-owned descriptors. No check-inode-then-unlink atomic guarantee is
claimed: the namespace must remain cooperative between inspection and deletion.
If hostile concurrent mutators are part of the requirement, leave residue or fail
unsupported rather than attempt to prove conditional deletion with a stat check.

Every disposal attempt invalidates the capability, even on error. Cleanup may
have removed some owned entries before an error. A close failure can leave an
uncertain descriptor lifetime until process exit; a second call must not close a
reused FD. The caller reports that result without treating a stale token as retry
authority. Normal success/error paths are tested, not delegated to exit handlers.

### Forced Termination Limits

SIGKILL, crashes, forced process termination, or failure of the caller's structured
cleanup can leave private filesystem residue. The kernel closes process FDs, not
the directory entries. No signal-safe handler, PID-based recovery, prefix sweep,
background janitor, or SIGKILL cleanup is proposed. This limit must be visible in
the NativeCLI cutover matrix. Normal child termination is not forced termination
of the supervising CLI: when wait returns normally, disposal still runs.

## Proposed Implementation Ownership and Sequence

Only this RFD is written before boundary ACK. Planned paths after ACK:

- `crates/ultra-jit/src/artifact_io.rs`: factor the existing private FD write/seal
  core out of RFD0014 in its own regression-preserving commit; no b31 rewrite.
- `crates/ultra-jit/src/temp_artifact.rs`: host capability arena/state/FD ownership.
- `crates/ultra-jit/src/aot/temp_artifact.rs`: emitted AOT state/ownership helpers;
  no changes to frozen `STATIC_RT_C` and no new C runtime body.
- Narrow ExtCall registration in `ultra-ir/src/io_parser.rs`,
  `ultra-check/src/typecheck.rs`, and the shared JIT builtin extern table.
- `lib/compiler/{ir,arm64}.ultra`: three proposed mappings and narrow ARM64 helpers;
  other backends get explicit unsupported results until implemented/tested.
- `crates/ultra-jit/tests/temp_artifact_contract.rs` and self-authored fixtures:
  executable contracts, not a placeholder passing test or evidence Markdown.

The NativeCLI owner retains `lib/compiler/artifact.ultra`, CLI consumers, loaders,
and their tests. The execv owner retains 113/native96 and all launch-result work.
Initial implementation target is macOS ARM64 native S3 plus Rust host/JIT/AOT;
other implementations require explicit evidence before support is claimed.

Keep new consumer calls out of the old-seed compiler bridge import graph. The
compiler's new mappings are strings/emitter integers; first build a current
compiler bridge, then compile consumers which call the new builtins. Do not add
an implicit umbrella import or a sourcegraph cycle as a compatibility workaround.
Rerun semantic suites on the exact final self-built S2/S3 artifacts, not merely on
a source-identical old-backend bridge whose hash differs.

## Validation Gates

- Unique workspaces for concurrent creators under a self-authored parent; no
  collision reuse, stale-token acceptance, double cleanup, or cross-kind access.
- Initial/exact modes including restrictive umask; no leaked broader modes.
- Open/Sealed/Failed/Closed transitions, malformed tokens, slot reuse/generation
  rollover retirement, failed write/seal, and invalid lengths before effects.
- Descriptor-bound writing/chmod and detected static rename/replacement cases;
  no mutation of foreign sentinels in these non-racing tests. Do not advertise them
  as proof against hostile mutation between a check and unlink.
- Normal completion and every setup/write/seal/spawn/wait error cleanup path;
  injected unlink/rmdir/close failures explicitly return residue/uncertainty.
- A cooperative child with a valid sealed path; cleanup after its normal return,
  nonzero status, signal termination observed by its parent, and launch failure.
- A separately owned supervisor killed after reporting its exact workspace path:
  demonstrate documented private residue without scanning/deleting shared paths.
- Native compiler fixed point and NativeCLI run/test contracts on pinned final
  artifact hashes; no production parity, isolation, durability, or timing claims.

## Alternatives and Boundary ACK Requested

A private numeric dispatch builtin would use one ID, but current naming/privacy
rules do not enforce that privacy. A pathname-only wrapper around RFD0014 loses
anchored lifetime; a caller-supplied Launched flag would invent an unverified
state. A general container/recursive workspace manager is unnecessary for one
native executable.

Please ACK or revise the three public signatures, the two additional builtin/
native reservations, explicit parent/buffer contract, fixed `0700` seal policy,
Failed/Closed semantics, and cooperative normal-cleanup limits before runtime
implementation. There is no request to integrate, push, deploy, modify bootstrap
policy, or weaken existing NativeCLI containment gates.
