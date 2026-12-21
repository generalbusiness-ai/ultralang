# ultraboot — primary offline pure-Ultra toolchain

Build, verify, package, extract, and regenerate the compiler without Python,
Rust/C compilers, linkers, or host hash/tar/gzip tools. The driver compiles directly
with the host-specific pinned v0.83.0 S0. Native security/process adapters remain
explicit OS dependencies, not a new compiler backend or C runtime.

Supported native adapters: **macOS ARM64, Linux ARM64, Linux x86_64**. Primary CI
requires actual execution on all three hosts, not just cross-emission or ISA
emulation. See [RFD0022](../../docs/rfds/RFD0022-linux-ultraboot-and-pure-ci.md)
and the [primary CI guide](ci/README.md) for the exact boundary and evidence scope.

## Authenticate S0 before execution

Provision and independently authenticate the exact native seed using
[`bootstrap/seed.json`](../../bootstrap/seed.json), **before its first execution**.
The existing published binary is a trust root; its release manifest reports
`dirty:true`. This is not clean-source attestation, diverse compilation, or
bootstrap from nothing. A seed-built verifier cannot retroactively authenticate
its producer.

The online setup-only `ci/fetch-seed.sh` performs native OS size/SHA-256
verification before writing its authentication record. Its host must match the
intended native proof; a macOS S0 is not a Linux S0. Core execution independently
validates all four pinned artifact records and rechecks the selected seed bytes.

### macOS ARM64

```sh
/bin/sh tools/ultraboot/run.sh \
  --source-root "$PWD" \
  --seed /private/tmp/ultralang-bootstrap-v083-seed \
  --out /private/tmp/my-new-ultraboot-proof
```

The output must not exist; its existing parent must be outside the checkout.
The adapter canonicalizes parents and rejects seed symlinks. Use printable ASCII
paths; the macOS adapter rejects double quotes/backslashes in source/seed paths
used by its initial native policy. Failure logs and private control directories
are retained, never silently reused. Children run from private control/install
locations rather than the caller's checkout.

### Linux ARM64 / x86_64

Use native `bubblewrap`, util-linux `setpriv` with Landlock/seccomp support,
`dash`, `mkdir`, and `file`. User namespaces, required Landlock rights, and
seccomp must work; unsupported hosts fail closed, without privileged fallback.
Run non-root with zero effective capabilities and NNP enabled.

```sh
/bin/sh tools/ultraboot/run.sh \
  --source-root /source \
  --seed /seed/S0 \
  --out /work/new-proof \
  --verified-seed-sha256 5b0a3d6008ad9a31329413af59821541761b7dd4178555d7cdc480dcad011e85
```

That pin is **Linux ARM64**, not x86_64. The explicit argument attests completed
operator authentication; it does not authenticate arbitrary bytes by itself.
Source, seed, output, and control must be outside Linux `/tmp`, which is replaced
with a fresh private tree. OUT is natively reserved0700 for Landlock inode grants;
Ultra verifies the reservation marker and exclusively claims `OUT/build-claim`.

[Linux boundary tests and container instructions](tests/linux/README.md) describe
minimal and test-oracle images, package ledgers, exact Docker options, required
kernel capabilities, and native denial probes. Network/package setup happens
before the offline proof. The CI launch keeps source/seed/root read-only,
capabilities dropped, non-root UID, NNP, and no network or mounted Docker socket.
Explicit outer Docker sandbox exceptions permit bwrap; mandatory inner
Landlock/BPF remains. No root proof, `--privileged`, or unsafe retry is supplied.

## Lifecycle and outputs

The driver inventories/freeze-copies producer and auxiliary verification inputs,
executes a checked private S0, and builds S1→S2→S3. **Its first comparison is
S2==S3**; S1 need not equal either. Every stage runs check/test/build/execute/run
and required semantic rejections. The eight selfhost gates, ten-target format
validation, deterministic archives, and installed-only proof are mandatory.

Build exits **75** with `success:false` and
`status:awaiting-installed-verifier`. The native adapter starts the extracted
installed verifier under a separate profile and supplies its actual status/log
to the confined finalizer. Only successful finalization publishes success.

| Path under output | Evidence |
| --- | --- |
| `report.json` | Final success/error, host/backend, gates, provenance, stages, artifacts, actual statuses/log digests, installed proof |
| `build-report.json` | Preserved **not-successful** handoff checkpoint |
| `calls.jsonl`, `call-*.log`, `installed-handoff.log` | Raw command journal and combined output |
| `source-inventory.json`, `verification-inputs.json`, `source/` | Producer/verification inventories and checked private copies |
| `stages/S0`…`S3` | Historical seed and three new compiler stages |
| `targets/` | Exactly ten raw compiler outputs |
| `packages/ultralang-TARGET.tar.gz` | Ten deterministic USTAR/gzip capsules |
| `ultralang-bootstrap-bundle.tar.gz` | Capsules, capsule checksums, manifest, source inventory |
| `SHA256SUMS` | Sorted21-entry inventory: ten targets, ten capsules, bundle; excludes itself |
| `manifest.json` | Deterministic target identities and seed/source-capsule provenance |
| `installed/capsules/ultralang-HOST/` | Host capsule extracted by pure Ultra |
| `installed/proof/` | Installed report, recovered source, exact regenerated compiler/targets/seed roundtrips |
| `build.{sb,json}`, `installed.{sb,json}` | Host-specific canonical policies |
| `network.bpf`, `linux-kernel-status.txt` | Linux filter and actual kernel-state evidence |

Every capsule contains `bin/ultrac` (`bin/ultrac.exe` for Windows) and
`share/ultralang/{lib,examples/ultrac,bootstrap/seed.json,manifest.json,source-inventory.json}`.
The **build host's** capsule also contains its native `bin/ultraboot`. Other-host
cross-tool outputs are separate artifacts, not universally installed capsules.
There is **no `bin/ultra` alias**. Compiler invocations use explicit `--lib-dir`.
Primary CI separately builds the real native CLI from `examples/ultra/` with
both actual S2 and S3 producers, compares its images, runs live routes and the
complete native CLI corpus, and retains `current-s3/native-cli/ultra-S3`.
These CLI binaries are separate proof artifacts; compiler capsule/installer
layouts are not silently redefined.

All ten capsules and the bundle are built twice and byte-compared. Members are
sorted; uid/gid/mtime are zero; gzip metadata is fixed. Manifests include target
hashes without self-referential archive hashes.

## Honest native boundary

- macOS uses Seatbelt execution/network denial and original-source write denial.
  Normal filesystem access for fixtures is not a complete filesystem jail.
  Absolute forbidden tool images and forbidden-name seed aliases are tested.
- Linux uses native setpriv/bwrap, architecture-checked pure-generated BPF, and
  Landlock read/write/execute grants. Actual kernel status must show non-root,
  capabilities0, NNP1 and Seccomp2. Driver children inherit confinement.
- Positive same-binary TCP port0 calibration precedes required denial inside.
  Linux also calibrates existing safe ELF aliases outside every allowed image
  root, then proves direct execution, shell reads, and explicit-loader denial.
  Missing files, empty PATH, and command-not-found are not denial evidence.
- Canonical policies/filter/launchers and real handoff status/logs are audited.
  Installed descendants cannot read recorded original source/seed, snapshots,
  stages, targets/packages, or normal control data. They recover compiler source,
  exactly regenerate the compiler and ten targets, then pull/rebuild all ten seeds.
- Artifact-producing phases use umask022, private parents0700, and empty PATH.
  Shells may supply `_`, `PWD`, `SHLVL`; macOS inner-shell dispatch sets `_` to
  the actual compiler image. Shell arguments are quoted, not eval-interpolated.
- No full instruction/type validity, arbitrary executable equivalence, signature
  authenticity, lipo/codesign/Rosetta coverage, or same-user race protection is
  claimed. Structural checks do not establish foreign execution.

## Extraction and permissions

Pure extraction validates a bounded single gzip member and the complete USTAR
before writing. Unsafe paths, duplicate/case aliases, links/devices, conflicting
ancestors, truncation, overflows, malformed metadata, CRC/length mismatch,
trailing gzip bytes, and expansion beyond **128 MiB** fail closed. Maximum explicit
entries: **100,000**. Destination must be absent beneath a private trusted parent;
I/O failure can leave partial new output.

The pinned runtime lacks general chmod and descriptor-relative no-follow APIs.
Supported creation modes are directories0755, thin/universal Mach-O or ELF-magic
files0755, other files0644 (including PE/WASM). Unsupported requested modes fail before mutation.
Arbitrary chmod preservation is not claimed. See [archive rules](tests/archive/README.md).

## Pure tests and tool cross-build

After a completed native proof, build a fresh driver with **that run's S3**:

```sh
S3=/absolute/completed-proof/stages/S3
"$S3" build --native tools/ultraboot/main.ultra --lib-dir "$PWD/lib" -o /external/ultraboot
/external/ultraboot pure-tests --compiler "$S3" --source-root "$PWD" --out /external/new-tests
/external/ultraboot cross-tool --compiler "$S3" --source-root "$PWD" --out /external/new-cross
```

These direct CLI commands inherit the caller's boundary; they do **not** install
isolation themselves. Use `ci/run-candidate.sh` for the separate constrained
core and test profiles. Positive discovery covers `lib/`, `tests/lang`,
`tests/compiler`, and each `examples/*/tests/suite.ultra`; the two negative-fixture
trees are not positive roots. Current declarations are **435**:377 library,
19 project,39 across19 example suites. Counts are discovered, never capped. Success requires actual statuses, observed names and
summaries; imported tests are reported separately. No count is fabricated,
required suite skipped, or legacy Rust/Python suite parity implied.

Existing differential suites require independent OS tools, including Perl-backed
`shasum`, only in a **distinct test-only profile**. That dependency is disclosed,
not replaced with self-comparison. Device IO and source/network protections are
calibrated separately; two equally denied commands cannot be treated as a
successful oracle comparison. Core bootstrap and cross-tool retain their strict
no-host-hashing/no-Perl execution/read boundary.

Cross-tool emits ultraboot for macOS ARM64, Linux ARM64, Linux x86_64, validates
all three, pulls their source capsules, and requires exact capsule equality.
`cross-hosts.json` records actual hashes and `foreign_execution_proved:false`.
See [pure test contracts](tests/pure/README.md) and [primary CI](ci/README.md).

## Development tests and promotion

```sh
# Fresh external outputs; independent host interoperability oracles are test-only.
/bin/sh tools/ultraboot/tests/run-macos.sh /private/tmp/ultralang-bootstrap-v083-seed
```

Contracts cover pinned seed rejection before execution, duplicate JSON keys,
first-error/bounds safety, output preservation, host/reservation protocols,
missing isolation, pending-not-success, source/archive mutations at handoff,
format/import validation, archive safety and interoperation. Existing archive
oracles use Bun/system tar only in these development tests, not candidate runtime
or orchestration. Linux tests cover native boundary and fail-closed adapters.

The owner-authorized source cutover retires the former implementation and its
wrappers. `ci.yml` is the primary automatic three-host native proof, with real
CLI routes and a second discovered corpus through `ultra test`; `release.yml`
reuses it for explicitly requested verified artifacts. Neither workflow creates
tags, publishes a release or deploys the website. Existing published artifacts
and installers are not republished by a source-tree cutover. See the accepted
[RFD0022 cutover scope](../../docs/rfds/RFD0022-linux-ultraboot-and-pure-ci.md).
