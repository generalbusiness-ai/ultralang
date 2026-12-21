# Pure-Ultra CI / release candidate

**Manual candidate, not a cutover or published release.** Existing `ci.yml`,
`release.yml`, and `bootstrap-candidate.yml` remain unchanged. These new workflows
have `contents: read`, upload evidence as Actions artifacts, and never create a
release, push a tag, or install/invoke a Python/Rust/C compiler toolchain.
**The supplemental test matrix does use independent OS oracles and system Perl**;
“pure Ultra” describes the bootstrap implementation and test blocks, not an
oracle-free pipeline or an otherwise empty hosted machine.

## Dispatch the reviewed candidate, not default main

Select the candidate branch in GitHub's **Run workflow** UI and enter its exact
40-character HEAD SHA as `candidate_sha`. Both candidates reject tags, malformed
SHAs, and an input SHA different from the selected workflow revision. Checkout
uses that exact SHA, without persisted credentials. The release candidate calls
the local reusable workflow at the **caller revision**, not a remote `@main`.
A workflow must exist on the default branch before GitHub exposes manual dispatch;
this draft does not bypass that platform constraint or authorize integration.

- `.github/workflows/ultraboot-pure-candidate.yml`: native three-host matrix.
- `.github/workflows/release-pure-candidate.yml`: same proof/package matrix,
  artifacts only; no version input that might accidentally target a stable tag.

## Native hosts (do not infer architecture from macOS version)

| Workflow label | Required `uname -sm` | Seed manifest target |
| --- | --- | --- |
| `macos-latest` | `Darwin arm64` | `macos-arm64` |
| `ubuntu-latest` | `Linux x86_64` | `linux-x86_64` |
| `ubuntu-24.04-arm` | `Linux aarch64` | `linux-arm64` |

The macOS label matches the existing Bootstrap Candidate workflow, with an
additional explicit `uname -m == arm64` guard. `macos-15` ARM64 / Darwin24
crashed in dyld before the pinned S0 entrypoint; the approved newer-host decision
and preserved crash evidence are documented in
[RFD0022](../../../docs/rfds/RFD0022-linux-ultraboot-and-pure-ci.md#macos-seed-compatibility-decision).
The seed is unchanged, and macOS15 compatibility is not claimed.

Every job fails on a mismatched actual architecture. There is no Rosetta/QEMU or
x86-as-ARM fallback. Availability/entitlements and kernel sandbox support still
need a real run on each selected image. `macos-latest` and `ubuntu-latest` are
moving labels, not image reproducibility pins; retain each Actions job's
runner-image metadata with evidence. See GitHub's [runner reference][runners]
and [runner-images table][images].

Checkout v4.2.2 and upload-artifact v4.6.2 are pinned to the exact SHAs resolved
from their official Git tag refs. GitHub's runner and JavaScript action machinery
are trusted infrastructure **outside** the offline pure-Ultra proof. No Node/Bun
program is used for bootstrap orchestration, hashing, testing, or packaging.

## Separate setup from proof

```sh
# Existing external parent; fresh output names, never reused.
sh tools/ultraboot/ci/fetch-seed.sh \
  --source-root "$PWD" --out /absolute/external/seed
sh tools/ultraboot/ci/run-candidate.sh \
  --source-root "$PWD" --seed /absolute/external/seed/S0 \
  --out /absolute/external/candidate
```

### Network/setup trust boundary

`fetch-seed.sh` uses native `uname`, strict line-oriented `awk` extraction of the
exact host record in `bootstrap/seed.json`, HTTPS-only OS `curl`, and a native OS
hash utility **before S0's first execution**. It checks exact size and SHA-256,
refuses existing output/symlinks, and retains failures. Manifest reformatting,
duplicate selected fields, absent hosts, or unexpected fields fail closed; this
is not a general JSON parser. The pure-Ultra driver subsequently validates the
manifest semantically and rechecks seed bytes before S1.

On macOS pre-execution authentication uses `/usr/bin/openssl dgst -sha256`, not
`shasum` (the latter is a Perl script). On Linux it uses `/usr/bin/sha256sum`.
Native shell/awk/curl/wc/chmod/mkdir/mv helpers are trusted setup capabilities,
not a claim that the fetcher is written in Ultra. No host hash/tar/gzip utility
belongs in the **core bootstrap/hashing/packaging proof**. Test-only reference
oracles are a separate, explicit capability below. No unpinned seed URL/hash
override is accepted. Setup and candidate adapters set `LC_ALL=C` before checking
ASCII path ranges, so hosted locale collation cannot reject ordinary paths.

The operator must trust the reviewed checkout's manifest, the OS authentication
utility, and the pinned historical compiler. A verifier compiled by S0 cannot
retroactively authenticate S0. The v0.83.0 release manifest reports **dirty:true**:
this is neither a clean-source attestation nor diverse compilation/bootstrap
from nothing. The download is S0 only, never a downloaded final compiler. `run-candidate.sh`
accepts the fetcher's `S0` plus sibling `pin.txt`/`authenticated.txt` as this setup
attestation. It does not rehash with host utilities; Linux receives that explicit
`--verified-seed-sha256` attestation, then pure Ultra rechecks the bytes. A text
record alone is not cryptographic authentication: do not manufacture one for an
unverified executable, and use trusted private output parents (no concurrent
same-user filesystem writer is in scope).

### Offline native proof

macOS uses `tools/ultraboot/run-macos.sh` and mandatory Seatbelt. Linux uses
`tools/ultraboot/run-linux.sh` in the separately maintained minimal
`Dockerfile.linux-boundary` image's explicit `tests` stage, built during
network/setup (`boundary` remains the smaller core-only stage). The test stage
adds prebuilt Perl/oracle packages and `locales-all`; no localedef or compiler is
invoked. Proof runs with
network disabled, a read-only source bind, read-only authenticated seed, and a
fresh external writable `/work` bind. The host's toolchain directories and
Docker socket are not mounted. Unsupported user namespaces, Landlock, seccomp,
or Seatbelt are failures, not permission to fall back to an unsandboxed proof.

The Linux container launch explicitly removes Docker's **outer** default seccomp,
AppArmor, and masked-system-path restrictions (`seccomp=unconfined`,
`apparmor=unconfined`, `systempaths=unconfined`) so non-root bubblewrap can create
user/PID namespaces and mount private `/proc`. It still uses `--network none`,
`--read-only`, `--cap-drop ALL`, `no-new-privileges`, a non-root UID, and no Docker
socket/host toolchain mounts. The **inner** audited seccomp filter and Landlock
rules are mandatory before compiler execution; these options do not remove them.
This is one explicit configuration, **not** a retry with weaker confinement after
failure. Native Linux ARM64 preflight used Docker 29.8.2, context `orbstack`,
kernel `7.2.12-orbstack-00394-gbecdd6130068`; it verified why both outer seccomp
and masked-path exceptions are needed by the supplemental launcher. The native
bootstrap adapter may inherit `/proc` instead; hosted Ubuntu kernel and
AppArmor behavior remains an actual-CI validation requirement. No `--privileged`,
root proof execution, or host sysctl mutation is used. Hosted Ubuntu can reject
UID mapping even for `apparmor=unconfined`. The workflow instead loads a uniquely
named per-run outer AppArmor profile with `flags=(unconfined) { userns, }` using
the existing native OS parser during trusted setup, and selects it for the
container. This does not disable AppArmor globally, grant container capabilities,
or relax the mandatory inner Landlock/BPF. The exact profile, parser version,
and read-only kernel-setting observations are retained as setup evidence.
Outer `/tmp` is explicitly
`rw,exec,nosuid,nodev`: Docker tmpfs otherwise defaults noexec. Isolated phases
bind their own private `/tmp` and retain mandatory execution restrictions.

Hosted macOS/Ubuntu VMs already contain Python/Rust/C and SDK files. The truthful
claim is **no toolchain installation steps or toolchain invocations**, not literal
absence from the entire host. macOS system stubs/files are unavailable execution
capabilities inside the proof, not removed host files. Linux's minimal container
adds audited OS boundary/helper packages and binary test-oracle packages,
including Perl/Digest::SHA and locale data. Native OS utilities and their existing
C implementation/libc are not a C compiler installation or a new Ultra C runtime. The bootstrap reports must contain actual calibrated exec/read/network
denial evidence, not merely an empty PATH or “command not found”.

## Required evidence and promotion blockers

The runner must fail if any required phase fails. Retain native wrapper control
logs even if failure precedes `report.json`; retain raw per-command logs and
journals, S0/S1/S2/S3, inventories, first-comparison S2==S3, ten compiler targets,
archives/checksums, and installed-source/seed-denial/regeneration evidence.
A pending build/handoff report is not success.

After the native proof, use **that run's actual `bootstrap/stages/S3`**, not the
historical seed or an older cached S3, for:

1. A fresh native ultraboot driver build from this checkout.
2. `pure-tests --compiler ABS --source-root ROOT --out NEWDIR`: all `lib/`,
   `tests/lang`, `tests/compiler`, and every `examples/*/tests/suite.ultra`
   separately. `tests/fixtures/` and `tests/native_cli/fixtures/` hold deliberate
   negative inputs, not positive roots. No Python/Rust/C test helpers or assumed
   multiple-path invocation. Keep declared-vs-observed inventory and deliberate
   rejection results. Current main has 377 library +11 language +8 compiler +39
   example declarations =435 across22 invocations. Discover every declaration;
   neither the historical426 count nor435 is a runtime cap. Imported duplicates
   and actual executions are different counts; the inventory must explain them.
3. Cross-compile **ultraboot itself**, not just ultrac, to `macos-arm64`,
   `linux-arm64`, and `linux-x86_64`, with bounded pure-Ultra output validation.
   Emission/structural validation is not foreign execution.

Supplemental commands use a fresh S3-built driver under `current-s3/`. On macOS
an independent Seatbelt profile denies networking, source writes, toolchain-image
reads/execution, and host hashing for driver building and `cross-tool`; it grants
only shells/mkdir, the actual S3, supplemental outputs, and native compiler
test/run images. Linux uses a separate
bubblewrap/setpriv launcher with the native proof's pure-generated seccomp bytes,
read-only source, a private `/tmp`, and narrow Landlock read/execute grants. Only
`/dev/null` and `/dev/zero` get exact device binds: an ordinary bwrap root bind
marks device paths nodev and breaks harness redirects. A mandatory test-profile
I/O calibration prevents a false pass when both compared commands are denied
before execution. It
never rewrites the completed bootstrap report or its status/inventories. Failure
of `pure-tests` does not suppress `cross-tool` evidence, but the candidate remains
failed. Raw status is retained in `candidate-status.txt`. Native wrapper control
logs are copied into `native-control/` on success **or** failure, including failures
before a report exists.

### Explicit test-only OS oracle / Perl boundary

`pure-tests` alone uses `tests.sb` on macOS and a distinct Linux Landlock grant
set. It permits the exact system images for awk, diff, find, wc, sed, grep, sort,
tar, gzip, shasum, and **`/usr/bin/perl`** (the system shasum interpreter), plus
fixture/application helpers rm, mkdir, chmod, ln, cat, head, file, stat, touch,
date, ls, echo, and dd. macOS tar's exact `bsdtar` image is also permitted when present;
Linux libraries, Perl modules, magic databases, and locales are read-only, not
executable directory grants. Test-generated native fixtures use the harness's
`/tmp/ultra_pt_*` directories (Linux's `/tmp` is private). No blanket `/usr/bin`
execution, Python, Rust, C compiler, Node, or Bun capability is granted.

This scope is intentional: some suites need independent native CLI references,
`ultrashasum` needs Perl-backed system shasum, and ultrafind itself currently
calls system stat/date/ls. Do not replace those references with Ultra's own
implementation, skip suites, or advertise oracle-free tests. Core bootstrap,
source/seed/artifact hashing, archives, installed verification, fresh driver
building, and `cross-tool` do **not** receive the test-oracle/Perl profile. Optional
Apple lipo/codesign/arch/Rosetta branches remain unavailable capabilities; passing
a containing test block does not claim that optional coverage or foreign execution.

### Cutover checklist (not completed by adding these files)

- [ ] Integrated native wrappers, pure-test CLI, and cross-tool CLI agree with the
  candidate runner; all three real hosted jobs pass with retained evidence.
- [ ] Native source checkout is enforced read-only in bootstrap and supplemental
  proof phases; all outputs and control directories remain external.
- [ ] Installed proof rejects original source/seed reads and forbidden executions;
  missing binaries are not counted as denials.
- [ ] Inspect actual pure-test discovery/execution inventory; resolve any failures
  honestly rather than reducing coverage or claiming an assumed count.
- [ ] Native Ultra CLI work at `3c0d8ae4` is integrated/audited; stable CLI and
  installer contracts are checked separately. A compiler capsule is not full
  `ultra` parity and this draft does not invent a `bin/ultra` alias.
- [ ] Review reproducibility across hosts and release/installer compatibility,
  provenance, native permissions, archive bounds, and operator bootstrap trust.
- [ ] Explicit owner/user approval for any stable workflow replacement, publishing,
  or retirement. **crates, Cargo, and Python are not deleted** by this candidate.

## Local validation (not remote CI)

- Native actionlint 1.7.7 (official prebuilt ARM64 executable, authenticated against
  its release checksum) accepts both YAML files; no Python YAML helper is used.
- Real macOS HTTPS fetch authenticates the pinned size/hash, including spaced
  paths; contract checks reject existing/relative/in-checkout outputs, duplicate
  options, unknown options, duplicate manifest fields, and missing host entries.
- Fresh native macOS candidate runs E and F **passed end to end**, including a literal
  space/apostrophe/`$(false);` output-path stress case. Bootstrap, actual-S3 driver,
  network denial, source-write denial, three cross-tool validations/source pulls,
  and all **426/426** tests passed. Inventory: 21 invocations, 368 library tests,
  19 root tests, 39 blocks in 19 suites; zero imported duplicates and failed gates.
- Native Linux ARM64 run F passed core bootstrap, installed regeneration,
  fresh S3 driver, network/source-write denial, test-I/O calibration, and all
  three cross-tool outputs. Its original 420/426 result exposed BSD-vs-GNU
  reference contracts; the failed journals remain preserved, not overwritten.
- After the separately approved narrow stat-adapter/shared-GNU-oracle/BSD-golden
  fixes, **both native macOS ARM64 and Linux ARM64 isolated profiles pass
  426/426** on current source: 21 invocations, zero imported duplicates, zero
  failed gates. Each reused its verified F S3 and freshly built the current
  driver; no redundant core bootstrap loop or self-comparison was used.
- Native Linux x86_64 and remote hosted jobs have not been executed by this
  worker. An ARM host's amd64 emulation is not a native x86_64 proof. Final
  exact-commit replay/cutover remains the owner's responsibility.

These are intermediate integration results, not a green three-host candidate.
Local syntax/contract tests do not establish remote CI success. No remote
workflow dispatch or release publication is claimed by this draft.

[runners]: https://docs.github.com/en/actions/reference/runners/github-hosted-runners
[images]: https://github.com/actions/runner-images/blob/main/README.md
