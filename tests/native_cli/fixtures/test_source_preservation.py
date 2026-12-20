#!/usr/bin/env python3
"""Byte-preservation regressions using ONLY newly created, self-authored sources.

--expect-vulnerable is restricted to the independently reviewed checkpoint binary.
It reproduces its destructive behavior only inside the new proof directory.
"""
import argparse
import json
import os
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256

REVIEWED_CANDIDATE_SHA256 = "6259f44388e1a7e27e09bed8367840a6216cf9e81b21b44fcba8ecfb82676537"
SOURCE = b"io main ()\n  return 0\nend\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--candidate")
    parser.add_argument("--candidate-stage")
    parser.add_argument("--expect-vulnerable", action="store_true")
    args = parser.parse_args()
    if args.candidate and not args.candidate_stage:
        parser.error("--candidate requires an explicit --candidate-stage")
    candidate_stage = args.candidate_stage if args.candidate else "current-producer-S1-built-consumer-C1"
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    candidate = harness.output / "ultra-native-tested"
    if args.candidate:
        shutil.copyfile(Path(args.candidate).resolve(strict=True), candidate)
        candidate.chmod(0o755)
    else:
        producer_bridge = harness.build_producer_bridge()
        harness.build(repo / "examples/ultra", candidate, "current-producer-S1-builds-native-consumer-C1", producer_bridge)
    harness.record_artifact("native_cli", candidate, candidate_stage, args.candidate)
    if args.expect_vulnerable:
        assert sha256(candidate) == REVIEWED_CANDIDATE_SHA256, "vulnerability reproduction requires the reviewed immutable artifact"
    names = ["relative-to-absolute", "absolute-to-relative", "directory-child-source",
             "relative-import-source", "bare-package-source", "parent-symlink-alias",
             "symlink-output", "hardlink-output"]
    observations = []
    for name in names:
        root = harness.output / name
        root.mkdir()
        source = root / "main.ultra"
        source.write_bytes(SOURCE)
        inventory = [source]
        input_path = "main.ultra"
        output_path = source
        if name == "absolute-to-relative":
            input_path, output_path = source, "main.ultra"
        elif name == "directory-child-source":
            input_path = "."
        elif name in ("relative-import-source", "bare-package-source"):
            imported = root / ("helper.ultra" if name == "relative-import-source" else "lib/sample/lib.ultra")
            imported.parent.mkdir(parents=True, exist_ok=True)
            imported.write_text("io helper ()\n  return 0\nend\n")
            spec = "./helper" if name == "relative-import-source" else "sample"
            source.write_text(f"use {spec}\nio main ()\n  return helper\nend\n")
            inventory.append(imported)
            output_path = imported
        elif name == "parent-symlink-alias":
            alias = root / "directory alias"
            alias.symlink_to(root, target_is_directory=True)
            output_path = alias / "main.ultra"
        elif name in ("symlink-output", "hardlink-output"):
            alias = root / "source alias.ultra"
            if name == "symlink-output":
                alias.symlink_to(source)
            else:
                os.link(source, alias)
            inventory.append(alias)
            output_path = alias
        before = {str(path): path.read_bytes() for path in inventory}
        result = harness.run([candidate, "build", input_path, "-o", output_path], name, cwd=root)
        changed = [str(path) for path in inventory if not path.is_file() or path.read_bytes() != before[str(path)]]
        observation = {"case": name, "returncode": result.returncode, "changed_source_paths": changed,
                       "source_bytes_preserved": not changed}
        observations.append(observation)
        if args.expect_vulnerable:
            assert result.returncode == 0 and changed, (observation, result.stderr)
        else:
            assert result.returncode != 0 and not changed, (observation, result.stderr)
            assert result.stdout == b"", result.stdout
            assert result.stderr == b"ultra-native: build destination already exists\n", result.stderr
    summary = {"passed": True, "mode": "reviewed-checkpoint-vulnerability-reproduction" if args.expect_vulnerable else "source-preservation-regression",
               "candidate_sha256": sha256(candidate), "candidate_stage": candidate_stage, "cases": observations,
               "exclusive_creation_or_hostile_filesystem_race_safety_claimed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
