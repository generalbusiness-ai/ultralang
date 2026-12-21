# RFD0022 — candidate and cutover readiness

Authoritative contracts: [RFD0022](RFD0022-linux-ultraboot-and-pure-ci.md).
This checklist is **not** production cutover or publication authorization.

## Candidate acceptance

- [x] Preserve production workflows, Rust/Cargo/Python and compiler/runtime code.
- [x] Select host-specific pins and native policy/capsule/report identities.
- [x] Native macOS ARM64 S0→S1→S2→S3, first comparison S2==S3,
      ten targets, deterministic packages and installed-only regeneration.
- [x] Live ARM64 Linux VM/container core proof under non-root, CapEff0,
      NNP1 and mandatory Landlock/BPF; genuine read/exec/loader/network denials.
- [x] Independently authenticate native S0 before first execution; retain setup
      record, published `dirty:true` provenance and OS-helper/package ledger.
- [x] Separate test-only reference utilities/Perl/locale profile from strict
      bootstrap/cross-tool profiles; positively calibrate device IO and independently
      prove source-write/network denial.
- [x] Manual/reusable read-only candidate workflows; exact selected SHA/actual
      runner architecture checks, failure artifacts, no tag/release publication.
- [x] Complete approved BSD-contract reference/metadata portability, preserving
      all original assertions and independent oracles/goldens.
- [x] Fresh full426/426 on both macOS ARM64 and live Linux ARM64, imported
      execution counts separate; fresh actual-S3 driver and cross-tool3 proof.
- [x] Freeze source; run aggregate native/WASM/archive/behavior/host/policy/
      pure-driver contracts and native adapter fail-closed/quoting controls.
- [x] Independently review Linux architecture/x32 filter checks, required kernel
      rights and canonical policy/BPF/launcher audits at build/finalization.
- [ ] Coordinator review/integration of the feature commit and its external
      exact-commit replay receipts. Commit identities and raw receipts stay
      outside the source tree to avoid a self-referential documentation replay.

## Before atomic removal of Rust/Python

- [ ] Integrate/review native `ultra` CLI (`3c0d8ae4` workstream), including public
      CLI/installation/build/verification parity; compiler capsules have no alias.
- [ ] Rebase/integrate onto current main in the separately coordinated step.
      Actor work `360f988a` adds nine library tests: discover new totals instead of
      reusing base18d35's368 library/426 canonical counts.
- [ ] Audit the integrated test-root contract, including intentionally-invalid
      native-CLI fixtures: exercise them as explicit negative controls, not normal
      recursive positive modules or silently omitted positive declarations.
- [ ] Replay exact integrated source on actual native macOS ARM64, Linux ARM64
      **and Linux x86_64** hosted runners; local ISA emulation/format validation
      does not discharge the last requirement.
- [ ] Audit runner/image/setup trust, real filesystem read/exec denials, retained
      failed-run artifacts and unsupported-kernel refusal. Hosted preinstalled
      toolchains are not a global-file-absence claim.
- [ ] Specify multi-host release assembly: per-host manifests and native drivers
      make candidate bundles host-specific, even when all ten raw compiler outputs
      agree. Do not publish overlapping matrix filenames without this contract.
- [ ] Close every production Python/Cargo workflow dependency, including native
      packaging, signing/publication, checksum verification, installation, upgrade,
      rollback, docs and any historical verification jobs still required.
- [ ] Explicitly authorize one atomic cutover removing `crates/`, `Cargo.toml`,
      `Cargo.lock`, `.py` scripts and replaced production workflow paths together.
- [ ] Run all required pure-Ultra/public artifact checks after cutover, including
      negative controls, installed-only closure and native CLI behavior.

## Evidence interpretation

Use final `report.json` plus raw `calls.jsonl`, installed handoff, native controls,
seed authentication, package/image/kernel identities, test inventory and cross
manifest. Pending build75 is not success. Linux has20 **pending** gates vs19 on
macOS, before installed/final audit gates. A passing optional-branch test block
does not prove Rosetta, codesign or lipo ran. No arbitrary mode preservation,
cryptographic signature authenticity, diverse compilation, whole instruction/type
validity, arbitrary executable equivalence, or same-user race protection is claimed.
