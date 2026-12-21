# ultraboot — offline pure-Ultra bootstrap candidate

Build, verify, package, extract, and regenerate the current compiler without
running Python, Rust/C compilers, linkers, or host hash/tar/gzip tools. The
implementation compiles directly with the pinned v0.83.0 native seed.

**Execution proof: macOS ARM64 only.** Ten emitted targets receive bounded
container/import-ABI checks, including the exact 19 emitted WASI import signatures;
this is not foreign execution or full stable-CLI parity.

## Run

Provision and independently verify the seed **before executing it** using the pin
in [`bootstrap/seed.json`](../../bootstrap/seed.json). This is an existing binary
trust root, whose release manifest explicitly reports `dirty:true`; not a clean-source
attestation, diverse compilation, or bootstrap from nothing.

```sh
sh tools/ultraboot/run-macos.sh \
  --source-root "$PWD" \
  --seed /private/tmp/ultralang-bootstrap-v083-seed \
  --out /private/tmp/my-new-ultraboot-proof
```

The output must not exist, its parent must exist, and it must be outside the checkout.
The wrapper canonicalizes existing parents and rejects seed symlinks. Use printable
ASCII paths without double quotes, backslashes or control characters. Failed runs and
the printed `/private/tmp/ultraboot-control.*` directory are retained, never silently reused.
Compilation and test children run from private control/install directories, not the
caller's checkout. Failures before driver compilation or exclusive output claiming
leave native control logs/stderr but do not create or overwrite an output report.

The driver verifies the manifest and actual seed bytes again, executes a readback-checked
private S0, freezes and inventories source inputs, builds exactly S1→S2→S3, and requires
**S2==S3 on its first comparison**. S1 need not equal S0 or S2. Every stage exercises
check/test/build/execute/run plus intentional checker/test rejection. The eight native
selfhost gates, ten-target validation, deterministic archives, and installed-only proof
are mandatory. There is no retry-until-stable loop or permission fallback.

## Outputs

| Path under output | Evidence |
| --- | --- |
| `report.json` | Final success/error, gates, seed/source provenance, stages, artifacts, actual command statuses/log digests, nested installed proof |
| `build-report.json` | Preserved **not-successful** pending/native-handoff checkpoint |
| `calls.jsonl`, `call-*.log`, `installed-handoff.log` | Raw command journal and combined stdout/stderr |
| `source-inventory.json`, `verification-inputs.json`, `source/` | Canonical producer graph and separate verification fixtures, with checked private copies |
| `stages/S0`…`S3` | Historical seed and all three new compiler stages |
| `targets/` | Exactly ten raw compiler outputs |
| `packages/ultralang-TARGET.tar.gz` | Ten deterministic USTAR/gzip capsules |
| `ultralang-bootstrap-bundle.tar.gz` | All capsules, capsule checksums, manifest, source inventory |
| `SHA256SUMS` | Sorted checksums of ten raw targets, ten capsules and bundle; excludes itself |
| `manifest.json` | Deterministic target identities, seed and source-capsule provenance |
| `installed/capsules/ultralang-macos-arm64/` | Host capsule extracted by pure Ultra |
| `installed/proof/` | Installed verifier report, recovered source, regenerated compiler and ten targets/seed roundtrips |

Each capsule contains `bin/ultrac` (`bin/ultrac.exe` for Windows),
`share/ultralang/{lib,examples/ultrac,bootstrap/seed.json,manifest.json,source-inventory.json}`.
The macOS ARM64 capsule also contains the native `bin/ultraboot` verifier. There is
**no `bin/ultra` alias**. Compiler invocations use the capsule's explicit `--lib-dir`.

Every capsule and the bundle are constructed twice and compared byte-for-byte.
Member paths are sorted; UID/GID/mtime are zero; gzip metadata is fixed. Capsule
manifests include all ten target hashes without a self-referential archive hash.

## Honest native boundary

The implementation is Ultra, but kernel confinement and its process adapter are not:

- Wrapper-only native helpers: `/bin/sh`, `/bin/bash`, `/usr/bin/env`,
  `/usr/bin/sandbox-exec`, `/usr/bin/mktemp`, `/usr/bin/uname`; output root claiming
  additionally uses `/bin/mkdir -m700`. `/usr/bin/file` is an optional allowed inspector.
- Seatbelt denies network operations and uses an execution allowlist. Absolute installed
  Python/Rust/C/linker attempts and seed-byte aliases with forbidden names must be denied.
  A real successful TCP port-0 bind outside confinement calibrates the same driver's
  required denial inside. An empty `PATH` alone is deliberately insufficient.
- macOS rejects changing to a different installed profile inside an already-confined
  process. The adapter therefore launches **build**, **installed verifier**, and **finish**
  under explicit profiles. `build` exits **75**, with `success:false` and
  `status:awaiting-installed-verifier`. Only `finish`, after the actual installed status
  and all retained artifact/source audits, may publish `success:true`.
- The installed process is the **extracted** driver. Its compiler descendants inherit
  denial of reads from the original checkout/seed, private source/stages/targets/packages,
  and control directory. It recovers its compiler's source capsule, regenerates the
  compiler, emits all ten targets, and separately pulls/rebuilds every target exactly.
- Normal filesystem access remains available for library fixtures; this is not a complete
  filesystem jail. Installed denial applies to the explicitly recorded original inputs.
  No lipo/codesign/Rosetta optional oracle coverage is claimed.
- The adapter sets `umask022` and starts phases with `env -i PATH=''`. Shells may add
  `_`, `PWD`, and `SHLVL`. `/bin/sh` dispatch supplies `_` as the actual compiler image
  for native host detection. Every shell argument is quoted; no argv interpolation is eval.
- Initial driver compilation uses the **operator-verified** seed. Runtime verification
  cannot retroactively authenticate a compiler already executed to build the verifier.

## Extraction and permissions

Extraction accepts one bounded gzip member, validates the entire USTAR before writing,
and rejects unsafe paths, duplicates/case aliases, links, devices, conflicting ancestors,
truncation, overflows, malformed metadata, CRC/length errors, trailing gzip data, and
expansion beyond **128 MiB**. Maximum explicit entries: **100,000**. The destination
must be absent under a trusted private parent. I/O failure can leave partial new output.

The pinned runtime has no general chmod or descriptor-relative no-follow API. Extraction
fails before mutation unless requested modes match its policy: directories0755,
Mach-O/ELF-magic files0755, everything else0644 (including PE/WASM). The wrapper's umask
makes those creation modes reproducible. Arbitrary chmod preservation and race resistance
against a concurrent same-user filesystem writer are **not** claimed. See
[`tests/archive/README.md`](tests/archive/README.md) for exact path/mode/resource rules.

## Tests

```sh
# All generated drivers/results go to a fresh external directory.
sh tools/ultraboot/tests/run-macos.sh /private/tmp/ultralang-bootstrap-v083-seed
```

Pure-Ultra contracts cover seed size/hash rejection before stage execution, decoded
JSON duplicates, first-error preservation, bounds, existing-output preservation,
empty-PATH-without-isolation rejection, explicit pending status, frozen-source mutation,
and archive mutation across the native handoff. Native/WASM suites include fresh regular
and traced compiler outputs plus malformed structures/import contracts. Archive tests
use system tar and Bun **only as independent test-time interoperability oracles**;
neither appears in the runtime wrapper or driver.

The main CLI's `policy`, `build`, `verify-installed`, and `finish` modes are explicit
adapter interfaces, not unsandboxed alternatives. Use `run-macos.sh` for the complete
proof. Stage errors, malformed artifacts, missing isolation, partial handoffs, and
unexpected statuses always remain failure or pending—not success.

The historical Python scripts and stable release workflow are not deleted or promoted
by this candidate. Design and rollout boundaries:
[`RFD0021`](../../docs/rfds/RFD0021-pure-ultra-bootstrapper.md).
