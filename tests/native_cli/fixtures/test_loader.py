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
    loader = (repo / "lib/compiler/loader.ultra").read_text()
    block = old_main[old_main.index("io uc_set_err ("):old_main.index("io uc_is_static_arith_err (")]
    structure = old_schema[old_schema.index("struct UltracLoader"):]
    assert loader.endswith(block.rstrip() + "\n"), "loader bodies changed during extraction"
    assert structure in loader, "loader layout changed during extraction"
    current_main = (repo / "examples/ultrac/main.ultra").read_text()
    assert current_main == old_main.replace("use compiler\n", "use compiler\nuse compiler/loader\n", 1).replace(block, "", 1)
    assert (repo / "examples/ultrac/schema.ultra").read_text() == old_schema.replace(structure, "", 1).rstrip() + "\n"
    baseline = harness.output / "baseline source with spaces"
    baseline.mkdir()
    (baseline / "main.ultra").write_text(old_main)
    (baseline / "schema.ultra").write_text(old_schema)
    before = harness.build(baseline, harness.output / "ultrac-before", "build-before-extraction")
    stage2 = harness.build(repo / "examples/ultrac", harness.output / "ultrac-stage2", "build-stage2")
    stage3 = harness.build(repo / "examples/ultrac", harness.output / "ultrac-stage3", "build-stage3", stage2)
    stage4 = harness.build(repo / "examples/ultrac", harness.output / "ultrac-stage4", "build-stage4", stage3)
    assert sha256(stage3) == sha256(stage4), "current-source native self-host fixed point failed"
    # A published seed may have different backend code than this source revision.
    # Preserve, report, and never relabel that first-generation divergence as equality.
    immediate_fixed_point = sha256(stage2) == sha256(stage3)
    fixtures = Path(__file__).resolve().parent
    probes = [
        ("relative-file", fixtures / "relative/main.ultra"),
        ("relative-directory", fixtures / "relative"),
        ("package-discovery", fixtures / "package"),
        ("cycle", fixtures / "cycle/main.ultra"),
        ("missing-import", fixtures / "missing-import.ultra"),
        ("missing-file", harness.output / "not present.ultra"),
    ]
    count = 0
    for label, source in probes:
        for command in ("format", "hash", "check"):
            extra = ["--lib-dir", repo / "lib"]
            left = harness.run([before, command, source, *extra], f"before-{label}-{command}")
            right = harness.run([stage2, command, source, *extra], f"after-{label}-{command}")
            assert (left.returncode, left.stdout, left.stderr) == (right.returncode, right.stdout, right.stderr), (label, command, left, right)
            assert (left.returncode != 0) == label.startswith(("cycle", "missing")), (label, left)
            count += 1
    pulled = harness.output / "pulled.ultra"
    result = harness.run([stage3, "pull", stage3, "-o", pulled], "pull-stage3")
    assert result.returncode == 0, result.stderr
    quine = harness.build(pulled, harness.output / "ultrac-quine", "build-pulled-source", stage3)
    assert sha256(quine) == sha256(stage3), "source capsule rebuild changed artifact"
    summary = {"passed": True, "loader_differential_probes": count,
               "seed_to_current_source_immediate_fixed_point": immediate_fixed_point,
               "generation1_sha256": sha256(stage2), "generation2_sha256": sha256(stage3),
               "generation3_sha256": sha256(stage4), "fixed_point_sha256": sha256(stage3),
               "source_capsule_rebuild_sha256": sha256(quine), "baseline_ref": args.baseline_ref}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
