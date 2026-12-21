# RFD0017 - Cooperative Native Temporary Artifact Workspaces

- Feature Name: `native-temp-artifact-workspace`
- Status: Accepted experimental architecture/API/IDs; implementation in progress; no production cutover approval
- Author: `native-temp-artifact`
- Start Date: `2026-12-21`
- Extends: `RFD0014` (`exclusive-artifact-write`); adjacent NativeCLI and execv contracts remain separately owned

## Summary

Give native run/test callers one runtime-owned private directory and one artifact,
managed by an opaque generation-checked process-local capability. Creation,
writing/sealing, and structured normal disposal are intrinsic operations; callers
never supply a cleanup pathname. For the initial experiment only, the clarified
scope assumes cooperative trusted workspace/process participants, including
same-UID parents, children, and background processes. This is an operational
precondition, not protection against hostile same-UID actors, a strong sealed-image
identity guarantee, or approval of a broader production threat model. `0700` does
not provide that isolation. This is not a container, an atomic compare-and-unlink
primitive, or FD-backed execution on macOS. The superseding coordinator ACK
approves the implementation and IDs below, not consumer/default cutover.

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

## Existing Primitive Boundaries

Reading the b31 primitives establishes why this is a separate capability rather
than a composition of existing pathname helpers:

- `crates/ultra-jit/src/io_jit.rs::ultra_dir_create` and ARM64 runtime helper 72
  implement recursive mkdir-p, mode `0755`, accepting an existing directory.
  They establish neither exclusive creation nor retained directory ownership.
- `ultra_path_remove` and ARM64 helper 50 remove a supplied pathname, with an
  empty-directory fallback. They carry no ownership capability; do not reuse them
  for temporary-workspace disposal. `path_rename` likewise supplies no ownership.
- `file_write_new.rs::finish` supplies the verified partial-write/EINTR and FD
  chmod behavior worth factoring after approval. `publish` closes before return;
  calling it cannot establish a retained artifact lifetime for this proposal.
- The AOT writer's Apple ARM64 variadic `open` adapter is specific to its two
  fixed arguments. Anchored `openat` has a different fixed-argument boundary;
  validate that ABI separately rather than reusing the adapter blindly.

No existing primitive, writer semantics, or frozen C body changes in this proposal.

## Accepted Experimental Public API

The current builtin parser/typechecker recognizes registered names globally.
Leading underscores or an ordinary library wrapper do not make a builtin
inaccessible. Do not describe a numeric dispatch builtin as private without a
real enforced boundary. Prefer these three explicit, small public operations:

| Operation | Arity | Allocated builtin/native IDs |
| --- | --- | --- |
| `temp_artifact_new(parent_ptr, parent_len, path_out, path_capacity)` | 4 | 114 / 97 |
| `temp_artifact_seal(cap, data_ptr, data_len)` | 3 | 115 / 98 |
| `temp_artifact_dispose(cap, cleanup_policy)` | 2 | 116 / 99 |

RFD0017 and builtin/native pairs 114/97, 115/98, and 116/99 are allocated by the
superseding coordinator ACK for this exact public shape, including two-argument
dispose. Preserve the adjacent 110/93 through 113/96 reservations. Collision checks
precede registry edits. Combining these helpers
with writer 112/95 and execv 113/96 requires native tables through index 99, hence
**100 entries**, preserving every intervening entry and initialization loop.
No WASM helper slot is requested; unsupported routes return `-4` before effects.
Rust extern tables must be counted from actual entries, not an assumed increment.

### Results

`new` returns a positive opaque capability, never zero, on success. `seal` returns
zero on success. Disposal's named result domain is `Removed = 0` or
`ReleasedWithoutRemoval = 1`; both require successful close-once release. The
latter means no directory entries were removed by this call, not an assertion
that particular entries still exist or remain owned. Negative results are:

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

Required caller flow (consumer/default integration remains separately approved):

```ultra
# Caller-owned buffer stays alive through launch and disposal.
path = buf_alloc 4096
cap = temp_artifact_new parent_ptr parent_len path 4096
# Check cap > 0 before reading path. Success writes one NUL-terminated path.
# capacity includes the terminator; find its exact bounded offset, excluding NUL.
path_len = mem_find_u8 path 4096 0
# Pass exactly (path, path_len) to proc_execv, never 4096 or a guessed length.

# Emit before allocating the workspace when possible, so compiler failures need
# no workspace cleanup. The shown byte buffer was already successfully emitted.
status = temp_artifact_seal cap (bytes_ptr executable) (bytes_len executable)

# If status == 0, use the separately approved execv interface while cap remains
# alive. Save any launch/program result instead of exiting before disposal.
# This path-based launch is NOT an FD-backed launch or an intrinsic Launched state.

# Proposed cleanup policy: 0=RemoveOwned, 1=LeaveEntriesAndClose.
# If a path-call error leaves outstanding use uncertain, select 1 instead.
cleanup_policy = 0
cleanup = temp_artifact_dispose cap cleanup_policy
# Handle 0=removed, 1=released without removal, or negative cleanup error.
# Preserve the original operation outcome, then report and return/exit once.
```

The actual caller must validate all results. Resource-owning frontend orchestration
must return outcomes instead of calling exit-on-error helpers while a capability
is live. For each successfully acquired capability, the top level attempts disposal
exactly once, preserves both operation and cleanup outcomes, then reports and
exits. Runtime setup failures, write/seal failures, negative execv errors,
nonzero child status, and successful child return
all require explicit normal cleanup paths. An interrupted/killed CLI is different.

Reporter and test-per-process frontends must use this same real workspace
lifecycle, not substitute mock statuses, separate pathname cleanup, or a
reporter-only temporary-file scheme. This is frontend-owned integration after a
tested API and an approved boundary; it is not a runtime workaround or a consumer
launch/temp switch authorized by this proposal.

## Reference-level Explanation

### Domain and Capability Lifetime

A live record contains the generation/kind, state, retained trusted-parent FD,
private-directory FD, original inode identities, runtime-generated child basename,
fixed artifact basename `program`, and a private copy of the parent path/components
used to construct the absolute launch path. Open/Failed records can retain the
writable artifact FD; Sealed records cannot. `TempArtifactCap` names the semantic capability type; its
proposed public ABI is a positive `i64` token, not a new compiler-native handle
kind, FD, raw struct pointer, bytes/vec handle, or pathname. The shared runtime
validates the token before arena lookup; a Rust newtype or library wrapper may
improve call sites but cannot claim compiler-enforced opacity, linear ownership,
or lifetime checking. No cryptographic secrecy or isolation from malicious in-process code is
claimed. A live valid token carries authority; its integer encoding is not an
unforgeability boundary.

Validate kind, slot, generation, and state before touching a descriptor. Reusing a
slot changes generation; retire it instead of wrapping generation into an old
valid token. Reject malformed/stale/cross-kind tokens and double disposal. Copies
alias the same resource, not independent leases; disposing any copy invalidates
all copies. The capability is process-local, not persistent or transferable.
Check process affinity before acquiring an arena lock or touching inherited FDs;
a raw-fork child must reject inherited capabilities. This process-affinity check
is not a PID-based filesystem cleanup policy or a janitor. Child use of a copied
arena is unsupported in the initial scope. The initial arena has 64 records of
8192 bytes each, retained as process-lifetime memory for stale-generation checks.
Exhaustion fails before acquiring workspace FDs/entries; retired generations are
never reused.

Serialize runtime operations on a record; correctness comes before concurrency
optimizations. That lock is not a launch lease: the caller must serialize the
whole seal/spawn/wait/dispose lifetime and prevent `RemoveOwned` disposal while
any user still needs the workspace. `LeaveEntriesAndClose` releases authority
without removing entries when outstanding use is uncertain. Retain FDs until the corresponding normal cleanup step, with
close-on-exec set atomically on acquisition. No runtime FD numbers are exposed.

The states are:

```text
new success -> Open
Open + invalid seal input -> Open (no effects)
Open + complete write/chmod/fstat + successful writable-FD close -> Sealed
Open + post-write/seal failure -> Failed
Open | Sealed | Failed + accepted-policy disposal -> Closed (token invalidated)
```

Sealing is one-shot. No append, reset, truncate, reopen, or retry of a partially
written artifact is provided. A Failed record accepts disposal only. Closed is
not a lease or a callable live handle, even if disposal reported residue. Never
retry close on EINTR or on an uncertain descriptor number. If seal's writer-close
attempt is uncertain, retain that uncertainty in Failed even though its FD number
is no longer close authority. A later disposal still returns `-3`, not a false
successful release, even if namespace removal and the remaining closes succeed.

### Creation and Path Output

The caller supplies a readable, stable, **absolute trusted parent path**, normally
a physical system temporary directory or a caller-created private test directory.
The runtime opens and retains that directory with no-follow/close-on-exec rules;
it does not clean or remove the supplied parent. The caller must keep its identity
and pathname stable, including all parent-path components. Trust is an explicit
scope assumption, not inferred from a prefix, ownership bit, package name, or a
successful stat. Final-component `O_NOFOLLOW` does not secure earlier untrusted
components; an untrusted or unstable parent path is outside this scope.

Validate path length/NUL/absolute form, numeric pointer/range arithmetic, and
enough output capacity for the bounded suffix plus terminating NUL before
filesystem effects. Actual readable/writable, live, stable memory is a caller
precondition: numeric checks are not a memory sandbox or a mapped-writability
proof. Accept at most a 4095-byte complete artifact path. The caller owns the
output memory and keeps it alive; the capability does not extend a stack buffer's
lifetime. Success writes every path byte followed by exactly one first NUL at
index `N`, with `1 <= N <= 4095` and `N + 1 <= path_capacity <= 4096`. No earlier
path byte is NUL. Thus `mem_find_u8(path_out, path_capacity, 0)` returns the exact
`path_len = N` for `proc_execv`; the length excludes the terminator. Failed creation
leaves the buffer unchanged. Output bytes are not cleanup authority.

Use an OS-entropy generated single-component name and atomic `mkdirat`/EEXIST
handling beneath the retained parent FD; never reuse a colliding directory.
Create with permissions no broader than `0700`, obtain its directory FD with
`O_DIRECTORY|O_NOFOLLOW|O_CLOEXEC`, and set exact `0700` through that FD when
acquisition succeeds. Directory creation plus FD acquisition is not one atomic
conditional-ownership operation against hostile same-UID replacement. A restrictive umask may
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
apply exact mode `0700` with `fchmod`, immediately capture `(st_dev, st_ino)` with
`fstat(artifact_fd)`, and close the writable artifact FD exactly once **before**
returning Sealed. Mark it no longer closeable before attempting close, including
EINTR. Zero status requires complete writes, chmod, identity capture and successful
close; it is not a durability guarantee. Retain only the close-on-exec parent and
private-directory FDs plus stored identities. No writable artifact FD remains in
a successful live Sealed capability, preventing write-open ETXTBSY and descriptor
leaks during execution. The directory anchors, not a post-close claim borrowed
from `file_write_new`, support cooperative `fstatat` identity verification.

Where an observed directory/entry identity no longer matches the retained object,
fail with `-3`/Failed and do not publish success. Writes already in progress can
have affected only the retained inode, not its replacement pathname. This is not
a promise that every hostile racing mutation can be detected. Sealing validates
permissions/completion, not executable format, instruction safety, or source trust.

### Launch Contract

`Sealed` records completed writes and permissions for the acquired artifact inode
at post-chmod fstat. Its writable FD is then closed; stored dev/inode values do
not themselves pin an inode against reuse. The cooperative namespace assumption
remains necessary. It does **not** bind the executable identity actually launched
by `proc_execv(path_ptr, path_len, argv_vec)`: that primitive is pathname-only.
Retaining directory FDs or checking identities before the call does not establish
that the kernel activated the sealed inode.

There is no Sealed-to-Launched transition, Launched operation, or Boolean mark.
The runtime does not know whether a copied path was passed to execv, whether
launch succeeded, or whether descendants continue using that path. NativeCLI owns
invoking execv after seal, retaining the capability until its synchronous
launch/wait returns, and disposing afterward.
The child and any descendants must stop using the workspace before `RemoveOwned`
disposal and must not mutate its namespace or retained descriptors. If the caller
cannot establish that use has ended, it chooses `LeaveEntriesAndClose` instead.

Any frontend observation must be named as a `PathLaunchAttempt` or
`PathLaunchCompletion`, conditional on the cooperative assumptions, never
`SealedIdentityLaunched`. An attempt means the caller invoked the path-based
primitive; it does not attest that an image started. A negative scalar result is
not a phase-tagged proof that no child was launched: preparation, spawn, wait, or
cleanup can fail. Preserve the actual result without inventing phase/identity
facts.

macOS path-only spawning remains path-only. Identity checks followed by execve do
not become atomic FD execution. No `/dev/fd`, inherited-descriptor alias, or FEXEC
workaround is proposed or approved. If an FD-backed launch or hostile-mutator
guarantee is required, this scope is unsupported until a separately reviewed
primitive/platform can actually supply it; do not relabel the path flow as such.

### Normal Disposal and Namespace Mutations

Dispose accepts a runtime capability and one explicit cleanup policy, not a
pathname. The proposed semantic policy choices are:

- `RemoveOwned = 0`: caller has established that workspace use has ended. Under
  the cooperative assumptions, remove only known owned entries as described below.
- `LeaveEntriesAndClose = 1`: make no namespace changes; close the retained FDs
  once and invalidate the capability. Return `ReleasedWithoutRemoval = 1` only if
  all closes succeed; a close failure remains `-3` with uncertain FD lifetime.

Reject other policy values with `-1` before effects or capability consumption.
This policy is cleanup intent, not a Boolean assertion that launch happened.
A scalar negative `proc_execv` result can follow a wait/cleanup error and does not
prove that no child started. If outstanding workspace use cannot be established
as ended, select `LeaveEntriesAndClose`, report possible residue, and do not turn
that uncertainty into permission to remove names. No process recovery, kill,
wait-any, or janitor operation is added.

For `RemoveOwned`, the runtime may unlink the one expected owned artifact through
the private-directory FD, remove the expected private directory through the
retained parent FD, and close retained FDs once. Keep descriptors while checking/removing owned entries. Do not recurse,
walk a prefix, search for moved files, follow symlinks, or unlink caller-provided
paths. Unexpected directory contents are residue, not additional cleanup work.

During `RemoveOwned`, observed renames, missing entries, replacements, unexpected
contents, close errors, or an unstable parent path produce `-3` and appropriate
residue. On an observed
foreign replacement, do not unlink that entry or search for the original inode;
close only still-owned descriptors. No check-inode-then-unlink atomic guarantee is
claimed: the namespace must remain cooperative between inspection and deletion.
If hostile concurrent mutators are part of the requirement, leave residue or fail
unsupported rather than attempt to prove conditional deletion with a stat check.

Every accepted-policy disposal attempt on a live capability invalidates it, even
on an operation or close error. Cleanup may
have removed some owned entries before an error. A close failure can leave an
uncertain descriptor lifetime until process exit; a second call must not close a
reused FD. The caller reports that result without treating a stale token as retry
authority. Normal success/error paths require executable tests; cleanup is not
delegated to exit handlers.

### Forced Termination Limits

SIGKILL, crashes, forced process termination, or failure of the caller's structured
cleanup can leave private filesystem residue. Default SIGINT/SIGTERM delivered to
the supervising CLI can also bypass normal cleanup, including foreground-group
signals delivered to both CLI and child. The kernel closes process FDs, not the
directory entries. No signal-safe handler, PID-based recovery, prefix sweep,
background janitor, or SIGKILL cleanup is proposed. This limit must be visible in
the NativeCLI cutover matrix. Normal child termination is not forced termination
of the supervising CLI: when wait returns normally, disposal still runs.

## Proposed Implementation Ownership and Sequence

The superseding coordinator ACK accepts this experimental API and reservations.
Implementation uses one relocation-free Darwin ARM64 assembly core, shared by
Rust JIT, Cranelift AOT and the generated self-hosted instruction table, following
RFD0015's authority/identity convention. A private 32-byte writable state cell is
supplied by each backend: Rust writable static storage, AOT writable object data,
and a zeroed cell appended **after** the native register/trace header. Existing
register/trace/context offsets and frozen C layout are unchanged. Mach-O constant
data is read-only and must never hold a mutable arena pointer. The host
seal adapter uses the separately factored checked FD payload core; native/AOT
routes use equivalent direct-syscall completion. No assembler runs during native
bootstrap/runtime. Additional implementation sources are
`lib/compiler/native_temp_artifact_macos_arm64.S`, generated
`lib/compiler/native_temp_artifact.ultra`, and a developer-only table oracle.

Implementation paths:

- `crates/ultra-jit/src/artifact_io.rs`: factor the existing private FD write/seal
  core out of RFD0014 in its own regression-preserving commit; no b31 rewrite.
- `crates/ultra-jit/src/temp_artifact.rs`: host capability arena/state/FD ownership.
- `crates/ultra-jit/src/aot/temp_artifact.rs`: emitted AOT state/ownership helpers;
  no changes to frozen `STATIC_RT_C` and no new C runtime body.
- Narrow ExtCall registration in `crates/ultra-ir/src/io_parser.rs`,
  `crates/ultra-check/src/typecheck.rs`, and the shared builtin extern table in
  `crates/ultra-jit/src/io_jit.rs`; module wiring in `crates/ultra-jit/src/lib.rs`.
- `lib/compiler/{ir,arm64}.ultra`: three allocated mappings and narrow ARM64 helpers;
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
  Check inherited-capability rejection before any copied lock/FD access in a
  self-authored raw-fork child; no new raw-fork arena support is implied.
- Initial/exact modes including restrictive umask; no leaked broader modes.
- Execute a sealed binary while the capability remains live, using its exact
  bounded NUL-scan length. Verify no writable artifact FD remains and no capability
  FD leaks through exec; both parent/private-directory FDs are O_CLOEXEC.
- Open/Sealed/Failed/Closed transitions, malformed tokens, slot reuse/generation
  rollover retirement, failed write/seal, and invalid lengths before effects.
- Descriptor-bound writing/chmod and detected static rename/replacement cases;
  no mutation of foreign sentinels in these non-racing tests. Do not advertise them
  as proof against hostile mutation between a check and unlink.
- Normal completion and every setup/write/seal/spawn/wait error cleanup path;
  injected unlink/rmdir/close failures explicitly return residue/uncertainty.
  Both cleanup policies must close once/invalidate the handle; leave-entries
  policy must perform zero unlink/rmdir calls, and invalid policy must consume
  neither the capability nor its descriptors.
- A cooperative child with a valid sealed path; cleanup after its normal return,
  nonzero status, signal termination observed by its parent, and launch failure.
- A separately owned supervisor killed after reporting its exact workspace path:
  demonstrate documented private residue without scanning/deleting shared paths.
- Native compiler fixed point and NativeCLI run/test contracts on pinned final
  artifact hashes; no production parity, isolation, durability, or timing claims.

## Alternatives and Accepted Boundary

A private numeric dispatch builtin would use one ID, but current naming/privacy
rules do not enforce that privacy. A pathname-only wrapper around RFD0014 loses
anchored lifetime; a caller-supplied Launched flag would invent an unverified
state. A general container/recursive workspace manager is unnecessary for one
native executable.

The initial experimental scope is cooperative trusted workspace/processes only;
consumer agreement or `0700` must not be advertised as hostile-same-UID protection.
A broader production threat model remains unapproved. If hostile mutators become
a requirement, the current pathname-launch and check-then-unlink protocol cannot
be relabeled as an identity-bound launch or an atomic safe-deletion guarantee.
Revise the design or leave residue/report unsupported rather than assume those
guarantees.

The superseding final coordinator ACK accepts all three signatures and slot
pairs, runtime-checked handle representation, parent/buffer contract, fixed
`0700` seal policy, Failed/Closed semantics and two-argument disposal policy.
It additionally requires closing the writable artifact FD after post-chmod fstat
before Sealed, exact bounded NUL-scan path length, live sealed execution and
close-on-exec non-leak tests. This is implementation authorization for the initial
cooperative experiment, not production/default integration, push, deployment,
bootstrap-policy change or weakening of existing NativeCLI containment gates.
