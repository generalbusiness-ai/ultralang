#!/usr/bin/env python3
"""Mechanical extraction parity + real native self-host fixed point; no Cargo."""
import argparse
import json
from pathlib import Path
import subprocess

from native_harness import NativeHarness, sha256


def original(repo, ref, path):
    return subprocess.check_output(["git", "-C", str(repo), "show", f"{ref}:{path}"]).decode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--baseline-ref", default="fc5917a")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    old_main = original(repo, args.baseline_ref, "examples/ultrac/main.ultra")
    old_schema = original(repo, args.baseline_ref, "examples/ultrac/schema.ultra")
    # Preserve the original mechanical-extraction assertion against its immutable commit.
    # The working loader now has a separately authorized ambiguity semantic fix.
    extraction_ref = "42642e098853f6f99aafad239fc48f95ebbf4604"
    loader = original(repo, extraction_ref, "lib/compiler/loader.ultra")
    block = old_main[old_main.index("io uc_set_err ("):old_main.index("io uc_is_static_arith_err (")]
    structure = old_schema[old_schema.index("struct UltracLoader"):]
    assert loader.endswith(block.rstrip() + "\n"), "loader bodies changed during extraction"
    assert structure in loader, "loader layout changed during extraction"
    current_main = (repo / "examples/ultrac/main.ultra").read_text()
    assert "use compiler/loader\n" in current_main
    for declaration in block.splitlines():
        if declaration.startswith("io "):
            assert declaration not in current_main, "duplicated loader helper in ultrac entrypoint"
    assert "struct UltracLoader" not in (repo / "examples/ultrac/schema.ultra").read_text()
    baseline = harness.output / "baseline source with spaces"
    baseline.mkdir()
    (baseline / "main.ultra").write_text(old_main)
    (baseline / "schema.ultra").write_text(old_schema)
    before = harness.build(baseline, harness.output / "ultrac-before", "build-before-extraction")
    # Exactly one explicit cross-revision bridge: pinned old S0 -> current-source S1.
    # Then require current-source S1 -> S2 -> S3 equality. Never loop to convergence.
    bridge = harness.build(repo / "examples/ultrac", harness.output / "ultrac-bridge-S1", "old-seed-to-current-bridge-S1")
    stage2 = harness.build(repo / "examples/ultrac", harness.output / "ultrac-S2", "current-source-S2", bridge)
    stage3 = harness.build(repo / "examples/ultrac", harness.output / "ultrac-S3", "current-source-S3", stage2)
    assert sha256(stage2) == sha256(stage3), "current-source S2 == S3 fixed point failed"
    immediate_fixed_point = sha256(bridge) == sha256(stage2)
    harness.record_artifact("historical_main_compiler", before, "old-seed-product")
    harness.record_artifact("compiler_bridge", bridge, "seed-built-producer-S1")
    harness.record_artifact("compiler_S2", stage2, "postbridge-S2")
    harness.record_artifact("compiler_S3", stage3, "postbridge-S3")
    fixtures = Path(__file__).resolve().parent
    probes = [
        ("relative-file", fixtures / "relative/main.ultra"),
        ("relative-directory", fixtures / "relative"),
        ("package-discovery", fixtures / "package"),
        ("native-ambiguity-priority-not-Rust-parity", fixtures / "ambiguous/main.ultra"),
        ("cycle", fixtures / "cycle/main.ultra"),
        ("missing-import", fixtures / "missing-import.ultra"),
        ("missing-file", harness.output / "not present.ultra"),
    ]
    count = 0
    ambiguity_rejections = 0
    for label, source in probes:
        for command in ("format", "hash", "check"):
            extra = ["--lib-dir", repo / "lib"]
            left = harness.run([before, command, source, *extra], f"before-{label}-{command}")
            right = harness.run([stage3, command, source, *extra], f"after-{label}-{command}")
            if label == "native-ambiguity-priority-not-Rust-parity":
                assert left.returncode == 0, left.stderr
                expected = (f"ultrac: ambiguous module `./foo`: both `{fixtures}/ambiguous/foo.ultra` "
                            f"and `{fixtures}/ambiguous/foo/lib.ultra` exist\n").encode()
                assert (right.returncode, right.stdout, right.stderr) == (1, b"", expected), right
                ambiguity_rejections += 1
            else:
                assert (left.returncode, left.stdout, left.stderr) == (right.returncode, right.stdout, right.stderr), (label, command, left, right)
                assert (left.returncode != 0) == label.startswith(("cycle", "missing")), (label, left)
                count += 1
    pulled = harness.output / "pulled.ultra"
    result = harness.run([stage3, "pull", stage3, "-o", pulled], "pull-stage3")
    assert result.returncode == 0, result.stderr
    quine = harness.build(pulled, harness.output / "ultrac-quine", "build-pulled-source", stage3)
    assert sha256(quine) == sha256(stage3), "source capsule rebuild changed artifact"
    summary = {"passed": True, "unchanged_loader_differential_probes": count,
               "current_differential_probe_stage": "postbridge-S3",
               "historical_baseline_probe_stage": "old-seed-product",
               "approved_ambiguity_rejections": ambiguity_rejections,
               "historical_mechanical_extraction_ref": extraction_ref,
               "bridge_policy": "exactly one explicit S0(old seed) -> S1(current-source bridge); require S1 -> S2 -> S3 with S2 == S3",
               "old_seed_bridge_equals_current_S2": immediate_fixed_point,
               "baseline_old_backend_output_sha256": sha256(before),
               "bridge_S1_sha256": sha256(bridge), "S2_sha256": sha256(stage2),
               "S3_sha256": sha256(stage3), "fixed_point_sha256": sha256(stage3),
               "source_capsule_rebuild_sha256": sha256(quine),
               "pulled_source_capsule_sha256": sha256(pulled), "baseline_ref": args.baseline_ref}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
