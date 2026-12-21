# RFD0022 - Linux ultraboot and pure-Ultra CI candidate

- Feature Name: `linux-ultraboot-and-pure-ci`
- Status: Accepted (owner-authorized primary source-toolchain cutover)
- Author: `ultraboot`
- Start Date: `2026-12-21`
- Extends: `RFD0005`, `RFD0012`, `RFD0021`

## Summary

Extend the pure-Ultra bootstrap candidate to native macOS ARM64, Linux ARM64,
and Linux x86_64. Linux confinement uses existing `bubblewrap` and util-linux
`setpriv` implementations, with Landlock rules and classic-seccomp data emitted
by Ultra. Add manual, non-publishing CI/release candidates which run the actual
pure-Ultra library, project, and example tests and cross-build ultraboot itself
with that run's S3. Existing production workflows, Rust, and Python remain intact.

"Pure Ultra" describes the bootstrap implementation and test blocks, not the
entire host OS: native security/process adapters are explicit dependencies.
Existing differential tests additionally require independent OS reference tools,
including Perl-backed `shasum`, in a **separate test-only profile**. Neither host
hashing nor Perl is allowed in the core bootstrap or cross-tool profile.

## Motivation and scope

RFD0021 proved the compiler bootstrap and installed-only regeneration on macOS
ARM64. The remaining release/cutover gap is native Linux execution, honest CI
coverage, and removal of host0 assumptions without adding another implementation
in Python, C, a compiler backend, or the native runtime.

This is not authorization to remove `crates/`, Cargo manifests, `.py` scripts, or
stable workflows. Native `ultra` CLI parity and the atomic cutover are independent
integration work. There is still no `bin/ultra` alias in these compiler capsules.

## Operator model

1. Authenticate the host-specific historical v0.83.0 seed **before first
   execution**, using a trusted OS tool and the reviewed committed manifest.
2. Run the native adapter with a new external output path. The adapter supplies
   the kernel boundary; the Ultra driver owns verification and artifact bytes.
3. Build S0→S1→S2→S3. The **first stage comparison is S2==S3**, not S1==S2.
4. Retain the pending build report; run the extracted installed verifier under a
   different profile; finalize only after its actual successful status and audits.
5. Separately build a fresh driver with that actual S3, run all pure-Ultra tests,
   and cross-build ultraboot for the three supported hosts.

`tools/ultraboot/run.sh` dispatches to the existing macOS or new Linux adapter.
The Linux adapter additionally requires `--verified-seed-sha256 PIN`, an explicit
operator attestation, not a replacement for authentication. CI's online
`fetch-seed.sh` performs the OS-native size/hash verification and records it
before the offline `run-candidate.sh` phase. No final compiler is downloaded.

The published seed manifest reports `dirty:true`. A verifier compiled by S0
cannot retroactively authenticate S0. The trust root is the authenticated
published binary, not a claim of clean-source attestation, diverse compilation,
or bootstrap from nothing.

## Architecture and invariants

### Host-specific leaves, common producer graph

`host.ultra` maps supported hosts to stable target IDs0/3/4, native seed pins,
policy filenames, and report identities. Linux reads its already-loaded
`/proc/self/exe` ELF class/endianness/machine. Missing procfs is the macOS adapter
case, **not** a standalone OS attestation: adapters independently check actual
`uname -sm`; Linux cannot complete without usable procfs. Other ELF architectures
fail. The existing full native-format validators remain separate.

Build, release, installed verification, and finalization use the host ID rather
than hardcoding target0. All four committed seed-artifact records remain pinned
and validated. The tool stays outside the compiler's `lib` + `examples/ultrac`
producer graph; auxiliary verification inputs are separately inventoried.

The host's capsule contains its native extracted ultraboot driver. Cross-tool
artifacts for all three hosts are separate evidence; a cross-built binary is not
an installed-only execution proof on that host. Capsule manifests record the
build host and `ultraboot_host_sha256`; they are not universal foreign-host
installation attestations. Raw compiler outputs can be compared across native
hosts, but bundles/capsules include host-specific driver/manifest data and are
not promised byte-identical across hosts. A future publishing/assembly contract
must select or assemble these explicitly; candidate matrix artifacts stay named
by host and are never combined into an accidental global release.

### Linux kernel boundary

- Run as a non-root UID. Before each phase the launcher and pure driver check
  actual kernel status: effective capabilities0, NoNewPrivs1, Seccomp2.
- `bwrap` provides a private `/tmp`; original shared host `/tmp` is never an
  executable/readable grant. Source, seed, output, and control paths must be
  outside Linux `/tmp`. The source mount is read-only.
- `setpriv --landlock-access fs` handles filesystem access and grants only
  necessary helper images/libraries, selected source reads, output writes, and
  private temporary execution. Compiler children inherit the boundary; they do
  not invoke a nested privileged adapter. The installed profile omits original
  checkout, seed, stage, source-snapshot, and normal control reads.
- Pure Ultra emits the architecture-checked BPF filter. Wrong/compat ABIs and
  x32 fail closed. Socket operations, io_uring, and specified process/namespace
  escape mechanisms are denied. Native `setpriv` installs the filter: no new C,
  handwritten native executable, ctypes adapter, or compiler/runtime change.
- A small shell-built bootstrap filter confines the authenticated S0 while it
  compiles the driver. Tests compare it with Ultra's emitted filter. There is
  no unconfined S0→S1 fallback.
- A real positive TCP port0 bind outside the profile calibrates the same
  driver's mandatory denial inside. Existing safe ELF probe images, outside
  every build read/execute grant, execute successfully before confinement.
  Inside, direct execution, shell reads, and explicit dynamic-loader reads
  must fail with permission-denial evidence, not command-not-found.
- Root bind mounts can mark devices `nodev`. Bind only the exact granted
  `/dev/null` device in core profiles and additionally `/dev/zero` for tests.
  Require successful in-boundary null writes and true EOF reads before recording
  status/starting the target. Test-only dd zero-to-null calibration prevents both
  compared commands failing redirection from masquerading as oracle success.

The adapter exclusively reserves OUT0700 because Landlock needs an existing
inode. Policy preparation writes `.ultraboot-root-claim` containing
`ultraboot-reserved-v1\nCONTROL\n`. Before any build writes, Ultra accepts only
that exact marker and the guard's `boundary-build.status`, then exclusively
claims `OUT/build-claim`. Unexpected content or a repeated claim is failure;
existing outputs are never silently adopted or overwritten.

Canonical `build.json`/`installed.json`, `network.bpf`, and both launchers are
byte-audited against pure generation, including during finalization. Native
control logs survive early failure. Control parents remain private; probe bytes
are never added to a broad control-directory read grant.

### macOS regression boundary

Keep Seatbelt and the required three-phase profile handoff. Both normal and
installed profiles deny writes to the original source root. Initial trusted
S0 driver compilation has the same source-write denial. The normal proof has
19 pending gates; Linux adds its real-ELF read/loader/exec gate for20. Kernel
status validation does not manufacture an extra successful test gate.

Both adapters set umask022 for artifact-producing phases. Native control/output
parents remain0700. Archive extraction still accepts only its explicit creation
mode policy: directories0755, Mach-O/ELF files0755, other files0644. General
chmod preservation, descriptor-relative race resistance, and concurrent
same-user filesystem adversaries remain outside the claim.

### Fixed point, formats, and installed closure

Retain all stage behavior/rejection checks, the eight selfhost gates, ten bounded
format validations, strict emitted WASI import ABI, two-build capsule/bundle
comparisons, sorted21-entry `SHA256SUMS`, and source inventories. There is no
magic-only validation or foreign instruction/type-equivalence claim.

Build exits75 with `success:false`/`awaiting-installed-verifier`. The adapter
executes the **extracted** driver under a fresh installed profile and passes its
actual exit status to the confined finalizer. Only finalization may publish
success after reauditing stages, sources, targets, capsules, bundle, installed
bytes, and the real handoff log. Installed verification must fail reads of the
original inputs, recover its compiler capsule, and exactly regenerate the host
compiler, all ten targets, and all ten seed pull/rebuild roundtrips.

## Pure test and cross-tool contracts

`pure-tests --compiler ABS --source-root ROOT --out NEWDIR` inventories canonical
test declarations and executes the real S3 test interface: `lib/`, `tests/lang`,
`tests/compiler`, and each discovered example suite separately. The integrated
positive corpus contains377 library +11 language +8 compiler +39 example cases
=435 across22 invocations and19 example suites. The intentionally-invalid
`tests/fixtures/` and `tests/native_cli/fixtures/` trees are not positive roots.
These numbers are **measured**, not hardcoded caps or executed success. Inventory
and raw logs distinguish declared cases, imported cases, observed PASS/FAIL,
and summary counts. Deliberate rejection controls require status1 and their
semantic marker; extra CLI paths cannot be silently ignored.

The CLI harness receives the actual compiler via `ULTRA_ULTRAC`, matching its
real interface; temporary binaries stay in new supplemental output directories.
Reference helpers and exact system Perl are allowed only in the separate tests
profile. Networking, source writes, and Python/Rust/C compiler capabilities stay
forbidden. No self-comparison substitution or skipped required suite hides a
missing OS oracle. Optional macOS lipo/codesign/Rosetta branches are not claimed.

`cross-tool --compiler ABS --source-root ROOT --out NEWDIR` uses that run's S3 to
emit macOS ARM64, Linux ARM64, and Linux x86_64 ultraboot images. Pure validators
check their formats; source capsules are pulled and required byte-identical.
`cross-hosts.json` explicitly records `foreign_execution_proved:false`.

### BSD contracts on GNU hosts

The existing example tools promise BSD/macOS semantics. A GNU reference utility
is not automatically an interchangeable oracle: BSD find flags and sorted walk
order, sed's POSIX `N` at EOF, and wc's fixed-width columns differ. Native Linux
initially executed all426 but correctly failed six blocks (420 passed); this is
not a missing compiler/runtime feature or permission to skip those cases.

The approved portability scope is a pure-Ultra GNU `stat` metadata adapter in
`examples/ultrafind`, plus test-reference adaptations in the three suites and
shared CLI harness as needed. Preserve BSD product behavior on both hosts.
Independent GNU reference calculations remain for shared predicates/counts;
BSD-specific order, options, and exact formatting require explicit independent
fixture goldens. Request GNU sed's POSIX-compatible EOF behavior rather than
changing the product to its default extension. Reference statuses remain checked;
no pipeline may hide failure, candidate may never serve as its own oracle, and
normalization must not discard a promised formatting/order property.

Canonical426 belongs to base18d35dd6. Later main changes can add declarations;
inventory must discover and execute them rather than cap coverage at426.

## CI/release candidates

Both workflows are manual/reusable candidates, read-only repository permissions,
exact selected-branch SHA checkout, immutable action refs, and artifact uploads
on failure. They do not push tags, publish releases, or replace stable CI.

Use runner labels `macos-latest`, `ubuntu-latest`, `ubuntu-24.04-arm`, with
mandatory actual-architecture assertions. The macOS job additionally requires
`uname -m == arm64`; a moving runner label is not an architecture attestation.
Hosted VMs contain toolchains; the claim is confinement and no
installation/invocation, not global file absence.

### macOS seed compatibility decision

The first live `macos-15` ARM64 proof on macOS15.8.3 / Darwin24.6.0 failed
**before the authenticated v0.83.0 S0 entrypoint**. Its native `.ips` report in
[run50741457238](https://github.com/leostera/ultralang/actions/runs/50741457238)
locates `EXC_BAD_ACCESS` at address0x48 in
`dyld3::MachOAnalyzer::forEachRebase_Relocations`; no compiler frame ran. This
is a seed/host loader incompatibility, not a passing bootstrap or a test failure
to ignore. The same pinned bytes execute successfully on Darwin25 locally and
in the existing `macos-latest` Bootstrap Candidate
[run50741460966](https://github.com/leostera/ultralang/actions/runs/50741460966).

The approved candidate therefore follows that existing workflow's
`macos-latest` ARM64 host contract. The release candidate inherits the same
matrix through its local reusable-workflow call. The v0.83.0 seed pin and bytes
remain unchanged: no binary/header patch, alternate compiler, loader fallback,
or unsandboxed execution is permitted. macOS15 compatibility is **not** claimed.
The failed run and crash report remain evidence; temporary crash-only workflow
collection is removed after diagnosis. Any future seed refresh or expansion of
supported macOS versions requires separate review and fresh native proof.

Linux setup installs binary OS boundary/reference packages, including test-only
Perl/Digest::SHA and prebuilt locale data, with a package ledger and no Python,
Rust, or C compiler executables. Network/setup is separate from proof. The
container has no network, a read-only root/source/seed, non-root UID, dropped
capabilities and NNP. Explicit outer Docker seccomp/AppArmor/system-path
exceptions permit unprivileged bwrap; **mandatory inner** Landlock/BPF remains.
There is no privileged fallback or host sysctl modification. Unsupported kernels
and GitHub image capabilities fail honestly.

## Validation and rollout

Frozen-feature development proof completed native macOS ARM64 and live Linux
ARM64 candidates end to end: fresh S0→S3, first S2==S3, installed-only closure,
426/426 observed tests across21 positive invocations with zero imported extras,
four controlled negatives, and three-host tool emission from each actual S3.
There are21 final macOS gates and22 Linux gates, including installed/final audit;
the extracted installed verifier has five gates on each host.

Linux ARM64 runs inside an ARM64 Linux VM/container (not a macOS process or
structural stand-in). Both native hosts emitted byte-identical ten raw compiler
outputs and three ultraboot images; all three tool source capsules also agree.
Host-specific archives/manifests are not covered by that cross-host equality.
Independent development audits checked both21-entry checksum sets and fixed
installed modes. Read-only review found no blocking core/portability defect;
BPF interpretation covered3,009 cases per ABI, OS reference checks covered22 BSD
and29 GNU cases, and six native control-byte fixtures rejected each corruption
before compiler children. These development oracles do not become candidate
runtime dependencies or substitutes for its actual executions.

Raw reports, kernel status, package ledgers, command journals, and host/image
identities are the evidence; exact-commit replay must be retained externally.
Linux x86_64 structural/host-mode execution under ISA emulation is not a full
native x86_64 proof. Real hosted workflow execution remains separate from local
workflow syntax and launcher validation.

The companion [readiness checklist](RFD0022-implementation-checklist.md) records
remaining integration/replay obligations without changing these contracts.

### Atomic-cutover checklist (not authorization)

- [ ] Integrate/review native `ultra` CLI work and its established public parity.
- [ ] Independently review this candidate and replay the exact integrated commit.
- [ ] Complete actual native three-host GitHub candidate runs, not just local
      macOS/ARM64 Linux evidence or x86_64 ISA emulation.
- [ ] Review OS helper/oracle/package/image ledgers and runner architecture checks.
- [ ] Verify published native CLI/compiler/tool packaging, installation and upgrade
      contracts for every supported platform; cross-emission alone is insufficient.
- [ ] Enumerate every production Python/Cargo workflow and replace it atomically,
      including release signing, publication, checksums, installation, and rollback.
- [ ] Only then remove `crates/`, `Cargo.toml`, `Cargo.lock`, `.py` entrypoints and
      obsolete production paths in the separately authorized cutover commit.
- [ ] Replay native pure-Ultra tests, first-comparison bootstrap, installed-only
      regeneration, negative controls, and public artifact verification afterward.

## Owner-authorized primary source-toolchain cutover

The owner explicitly authorized the atomic source cutover after `04ef5c8b`
host dispatch and `a4d7dae163234b3e7e8ce076236d3f8382d29e3f` Linux ARM64/x86_64
native builtins112..116 landed. The earlier candidate/checklist sections above
are the historical rollout, not a claim that adding candidate files authorized
deletion. This section records the subsequent decision and its narrower current
publication scope.

- Retire `crates/`, build manifests/configuration, all tracked reference-language
  implementation/test scripts, the experimental wake harness, and obsolete
  host-only wrappers. Preserve pure language/compiler/negative fixtures, native
  application suites, website, pinned seed and native assembly audit sources.
- Promote the proven native matrix to primary `ci.yml` (push main, PR, dispatch
  and reuse). Replace release automation with explicit verified-artifact builds
  through that same workflow; deduplicate obsolete candidate workflows.
- This changes the source toolchain, not already-published releases. No tag,
  release publication, signing service, installer rewrite, website deployment,
  or `bin/ultra` alias in the compiler capsules is implied. Those release and
  compatibility concerns from the earlier broad checklist remain separate work.
- The new public frontend is real native `ultra`, not legacy API parity by
  assertion: no JIT/REPL, process-socket live service, `--from` or `--against`
  claim. Help/manual/spec describe supported native routes and explicit ULIV
  checkpoint semantics; retained parity snapshots are historical evidence.
- Keep compiler/runtime emission, context capacity104, builtin slots112..119,
  host-dispatch opcode61, seed pins and mandatory inner isolation unchanged.
  The only supplemental producer capability added is exact read/execute of the
  already-retained actual S2, alongside S3 and existing private outputs.
- A pure-Ultra CLI proof builds `examples/ultra/` separately with actual S2 and
  S3, compares images, executes host-native help/spec/build/run/test/process
  benchmark/pull/checkpoint routes, compares ten emitted outputs with S3, then
  runs every discovered positive declaration through native `ultra test`.
  Exact file/case identities and one matching summary are required; imports
  cannot substitute for requested tests. Actual-S3 fixture selection and private
  temporary roots prevent cache/producer ambiguity.
- Before push, require clean exact-HEAD native macOS ARM64 and live Linux ARM64
  end-to-end proofs: fresh stages, first S2==S3, installed-only closure,
  compiler/CLI byte equality, and both discovered 435-test corpora. Native
  x86_64 execution is a required real hosted CI job, never ARM ISA emulation.
- Retain failed evidence as well as successes. Observe all three real primary
  CI jobs after the non-forced push. This document specifies gates; actual
  command journals, reports, hashes, commit IDs and hosted run/job statuses are
  the evidence, not a prose assertion of an unobserved pass.

## Alternatives and limitations

Retaining Python ctypes would leave the dependency this phase removes. A new C
or handwritten-machine-code sandbox helper would duplicate native security code
and violate the implementation boundary. Empty PATH, Docker alone, or an
unconfined fallback cannot substantiate the required read/exec/network denials.
Native setpriv/bwrap is narrower and auditable but raises Linux kernel and
util-linux requirements. OS reference oracles remain explicit test dependencies.

No full instruction/type validity, signature authenticity, arbitrary executable
equivalence, diverse compilation, arbitrary mode restoration, same-user race
protection, bare-metal Linux, or unexecuted-host coverage is claimed. This is a
tested native boundary; the primary source cutover is authorized only in the
explicit subsequent scope above, not by the historical candidate checklist.
