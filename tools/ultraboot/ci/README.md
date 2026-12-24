# Primary pure-Ultra CI and verified release artifacts

[`ci.yml`](../../../.github/workflows/ci.yml) runs on pushes to main, pull
requests and manual dispatch; it is also reusable by
[`release.yml`](../../../.github/workflows/release.yml). The latter is an
explicit verified-artifact build, not implicit tag creation or publication.
There are no parallel candidate workflows or retired implementation pipelines.

| Runner | Required native host |
| --- | --- |
| `macos-latest` | Darwin arm64 |
| `ubuntu-24.04-arm` | Linux aarch64 |
| `ubuntu-latest` | Linux x86_64 |

Each checkout is exactly the event/caller SHA, without saved credentials.
An optional dispatch SHA must equal it. Architecture mismatches fail, never
emulate. The setup-only `check-source.sh` checks tracked implementation/config
purity and a clean committed checkout before downloads or execution.

## Trust and boundary

`fetch-seed.sh` downloads only the host-specific historical v0.83.0 S0 named in
`bootstrap/seed.json`, independently checks its size and native OS SHA-256,
then writes setup authentication evidence. Never execute it before that check.
The manifest's `dirty:true` is retained: this trust root is not a clean-source
attestation or diverse compilation. No downloaded final compiler, alternate
producer, seed mutation, or unsandboxed retry is allowed.

The offline adapter remains `run-candidate.sh` (its historical filename).
It keeps the proven native bootstrap boundary and separate supplemental
profiles. Core verification/hashing/archives are Ultra. Shell, native OS
confinement helpers and independent test-only OS CLI oracles are explicit
dependencies, not an implementation backend.

macOS requires Seatbelt, source-write/network denial and forbidden-tool
execution/read denial. Linux requires the documented minimal
`Dockerfile.linux-boundary` test image, bubblewrap, setpriv, Landlock, generated
seccomp BPF, non-root UID, zero effective capabilities and NNP. Source/seed/root
mounts are read-only; only external work and private temporary trees are writable.
The proof container has no network, mounted Docker socket, or host toolchain
directories.

Outer Docker seccomp/system-path exceptions and a named hosted AppArmor
`flags=(unconfined) { userns, }` setup profile permit non-root bubblewrap's
namespaces. They do not relax mandatory inner Landlock/BPF, grant container
capabilities, or alter host sysctls. Local OrbStack uses the documented
`apparmor=unconfined` launch; hosted Ubuntu uses the named per-run profile.
Missing kernel facilities are failures, not reasons for weaker retries.

Hosted VMs contain preinstalled SDK/tool images; the claim is no compiler
installation/invocation in the proof, not literal absence from the VM. The Linux
image's binary OS helpers/libc do not constitute a new Ultra C runtime.

## Required phases and evidence

1. Fresh S0→S1→S2→S3; the first equality comparison is S2==S3.
2. Ten target validations, deterministic archives/checksums, extracted installed
   verifier, original-source/seed denials and installed-only regeneration.
   Build's pending exit75 handoff is not success; finalization must exit0.
3. A fresh driver built by that run's actual S3; calibrated supplemental network,
   source-write and test-profile I/O denial/allowance checks.
4. Dynamic pure positive corpus: `lib/`, `tests/lang/`, `tests/compiler/`,
   every `examples/*/tests/suite.ultra`, and deliberate rejection controls.
   Current baseline is 435/435 (377+11+8+39), not a count cap.
5. Cross-emission and bounded validation of ultraboot itself for the three hosts;
   foreign emission is not foreign execution.
6. Native CLI protocol-parser unit tests and an actual-S3-built
   [pure native CLI proof](native-cli/main.ultra). It executes **the retained
   actual S2 and S3 producers**, builds `examples/ultra/` separately, and
   byte-compares both compiler images and both CLI images.
7. Live native CLI help, spec, default-host build and execution, run, inline test,
   three successful process-benchmark samples/summary, verified pull/rebuild,
   ten CLI target outputs byte-matched to S3, and ULIV init/inspect/swap/rollback.
8. A second complete dynamically discovered **435/435** corpus through native
   `ultra test`, with exact requested-file case identities, per-input source
   hashes, actual PASS records and exactly one matching summary per invocation.
   Imported tests are not silently substituted for requested tests.

No phase failure is hidden by a later successful phase. CLI driver-build failure
records an explicit not-run status. Both raw journals and failed reports survive.
`candidate-status.txt` records every phase exit; all must be zero.

The native CLI phase grants execution/read of exactly the retained S2 in
addition to S3 and existing private outputs. It does not add broad executable
directories. Its TMPDIR and fixture roots are privately owned supplemental
outputs. `ULTRA_LIB_PATH` selects this checkout's lib; application fixtures use
this proof's actual S3 through explicit harness variables, not an older cached
binary or the CLI under test.

### Test-only OS oracle boundary

Only corpus/CLI-test profiles allow exact system images for awk, diff, find,
wc, sed, grep, sort, tar, gzip, shasum and Perl, plus fixture helpers rm, mkdir,
chmod, ln, cat, head, file, stat, touch, date, ls, echo and dd. macOS also permits
its exact bsdtar image. Linux oracle libraries/data are read-only, not executable
directory grants. No blanket executable /usr/bin grant exists. Core bootstrap,
hashing, archives, installed proof, driver building and cross-tool emission do
not receive this test-only capability. Do not replace independent references
with the implementation being tested or claim oracle-free testing.

## Local macOS ARM64

From a clean committed checkout, with absent seed/proof output paths:

```sh
ROOT=$(pwd -P)
WORK=$(mktemp -d /tmp/ultra-proof.XXXXXX)
WORK=$(cd "$WORK" && pwd -P)
sh tools/ultraboot/ci/check-source.sh
sh tools/ultraboot/ci/fetch-seed.sh --source-root "$ROOT" --out "$WORK/seed"
sh tools/ultraboot/ci/run-candidate.sh --source-root "$ROOT" --seed "$WORK/seed/S0" --out "$WORK/proof"
```

## Local native Linux / OrbStack

Authenticate a **Linux** seed on a native Linux network/setup host, then build
the explicit test image. The fetcher auto-detects its actual host: for OrbStack,
run authentication in a Linux VM/setup container, or independently authenticate
the exact Linux manifest record using trusted setup utilities before supplying
its authentication record. A macOS fetch selects macOS, not Linux; there is no
host-override flag. The offline proof never downloads anything.

```sh
# This authentication command runs on the actual native Linux setup host.
sh tools/ultraboot/ci/fetch-seed.sh --source-root "$ROOT" --out "$WORK/linux-seed"
docker build --target tests -t ultraboot-pure-boundary -f tools/ultraboot/ci/Dockerfile.linux-boundary tools/ultraboot/ci
mkdir -m 700 "$WORK/linux-work"
docker run --rm --pull never --network none --read-only \
  --cap-drop ALL --security-opt no-new-privileges \
  --security-opt seccomp=unconfined --security-opt systempaths=unconfined \
  --security-opt apparmor=unconfined --user "$(id -u):$(id -g)" \
  --mount "type=bind,source=$ROOT,target=/source,readonly" \
  --mount "type=bind,source=$WORK/linux-seed,target=/seed,readonly" \
  --mount "type=bind,source=$WORK/linux-work,target=/work" \
  --tmpfs /tmp:rw,exec,nosuid,nodev,mode=1777 --entrypoint /bin/sh ultraboot-pure-boundary \
  /source/tools/ultraboot/ci/run-candidate.sh --source-root /source --seed /seed/S0 --out /work/proof
```

See [Linux boundary documentation](../tests/linux/README.md) for kernel/package
requirements and the distinction between core and test-oracle images.

## Retained outputs

Every job uploads setup/boundary ledgers, authentication evidence, wrapper
control logs even on early failure, all raw logs, bootstrap stages/targets/
capsules/bundle, installed proofs, pure corpus inventory, cross-tool outputs and
`current-s3/native-cli/{report.json,calls.jsonl,ultra-S2,ultra-S3}`.
The latter are real separately built native CLI binaries. Deterministic release
capsules ship both `bin/ultrac` and the separately built `bin/ultra` (`.exe` on
Windows) alongside `share/ultralang/lib/`, and `tools/ultraboot/ci/verify-packaging.sh`
validates all 10 tarball checksums/contents plus a clean-prefix `install.sh`
smoke test in CI. No CLI alias is invented. Source bootstrap instructions use
the retained CLI directly. No tag, public release or website deployment occurs
in these workflows.
