#!/usr/bin/env python3
"""Direct/relative/bare schema coverage; old false-proof reproduction is explicit."""
import argparse
import json
import re
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256
from test_source_preservation import REVIEWED_CANDIDATE_SHA256

MODEL = "state Counter\nreg n 0..2 0\ninv limited reg_bound n <= 1\ntx STEP ()\n  guard n < 2\n  n += 1\nend\n"
UNSUPPORTED = b"ultra-native: model checking with library-root imports is unsupported\n"


def expect_unsupported(result):
    assert result.returncode == 1 and result.stdout == b"" and result.stderr.startswith(UNSUPPORTED), result
    omitted = result.stderr[len(UNSUPPORTED):].splitlines()
    assert omitted and all(re.fullmatch(rb"  omitted: path=`.+` raw-blake3=[0-9a-f]{64} kind=(LibraryRoot|ProjectRelative) root=`.*` projection=Excluded", row) for row in omitted), result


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
        assert sha256(candidate) == REVIEWED_CANDIDATE_SHA256
    direct = harness.output / "direct.ultra"
    direct.write_text(MODEL)
    relative = harness.output / "relative"
    relative.mkdir()
    (relative / "schema.ultra").write_text(MODEL)
    (relative / "main.ultra").write_text("use ./schema\nio main ()\n  return 0\nend\n")
    bare = harness.output / "bare"
    package = bare / "lib/sample/lib.ultra"
    package.parent.mkdir(parents=True)
    package.write_text(MODEL)
    (bare / "main.ultra").write_text("use sample\nio main ()\n  return 0\nend\n")
    sources = {"direct": direct, "relative": relative / "main.ultra", "bare": bare / "main.ultra"}
    observations = []
    for label, source in sources.items():
        result = harness.run([candidate, "check", source], "violating-model-" + label, cwd=harness.output)
        observations.append({"origin": label, "returncode": result.returncode,
                             "stdout": result.stdout.decode(), "stderr": result.stderr.decode()})
        if label == "bare" and args.expect_vulnerable:
            assert result.returncode == 0 and b"states:0 exhaustive:true" in result.stdout, result
        elif label == "bare":
            expect_unsupported(result)
        else:
            assert result.returncode == 1 and result.stdout == b"" and b"invariant violated: limited" in result.stderr, result
    # No package-path whitelist grants trust, even for a package named std.
    spoof = harness.output / "spoof-core"
    spoof_model = spoof / "lib/std/math.ultra"
    spoof_model.parent.mkdir(parents=True)
    spoof_model.write_text(MODEL)
    (spoof / "main.ultra").write_text("use std/math\nio main ()\n  return 0\nend\n")
    result = harness.run([candidate, "check", spoof / "main.ultra"], "violating-model-spoofed-core", cwd=harness.output)
    if args.expect_vulnerable:
        assert result.returncode == 0 and b"exhaustive:true" in result.stdout, result
    else:
        expect_unsupported(result)
        # Reject both safe and unsafe model imports when origin/coverage is unknown,
        # rather than pretending the decision is a successful invariant proof.
        package.write_text(MODEL.replace("<= 1", "<= 2"))
        safe_bare = harness.run([candidate, "check", sources["bare"]], "safe-model-still-unsupported", cwd=harness.output)
        expect_unsupported(safe_bare)
        for command in ("build", "run"):
            destination = harness.output / ("unsupported-" + command)
            extra = ["-o", destination] if command == "build" else []
            result = harness.run([candidate, command, sources["bare"], *extra], "coverage-" + command, cwd=harness.output)
            expect_unsupported(result)
            assert not destination.exists()
        # Expose the deliberate conservative overrejection: even when every model
        # declaration is in the root, an excluded model-free package is unsupported.
        root_model = harness.output / "root-model-pure-library"
        pure = root_model / "lib/sample/lib.ultra"
        pure.parent.mkdir(parents=True)
        pure.write_text("io helper ()\n  return 0\nend\n")
        safe_model = MODEL.replace("<= 1", "<= 2")
        (root_model / "main.ultra").write_text("use sample\n" + safe_model + "io main ()\n  return 0\nend\n")
        result = harness.run([candidate, "check", root_model / "main.ultra"], "root-model-pure-library-unsupported", cwd=harness.output)
        expect_unsupported(result)
        control = harness.output / "safe-root-no-imports.ultra"
        control.write_text(safe_model)
        result = harness.run([candidate, "check", control], "safe-root-no-imports-control", cwd=harness.output)
        assert result.returncode == 0 and b"exhaustive:true" in result.stdout and result.stderr == b"", result
        actor = harness.output / "core-actor-model.ultra"
        actor.write_text("use actor/actor\nio main ()\n  return 0\nend\n")
        result = harness.run([candidate, "check", actor, "--lib-dir", repo / "lib"], "core-actor-model-unsupported", cwd=harness.output)
        expect_unsupported(result)
    # Deliberate model-free std semantics remain accepted; do not include core
    # schemas as application state or infer trusted origin merely from a name.
    core = harness.output / "model-free-core.ultra"
    core.write_text("use std/math\nio main ()\n  return 0\nend\n")
    result = harness.run([candidate, "check", core, "--lib-dir", repo / "lib"], "model-free-core-unchanged", cwd=harness.output)
    assert (result.returncode, result.stdout, result.stderr) == (0, b"EXPERIMENTAL compiler:accepted jit:not-run states:0 exhaustive:true\n", b""), result
    summary = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": candidate_stage, "observations": observations,
               "mode": "reviewed-checkpoint-false-proof-reproduction" if args.expect_vulnerable else "fail-closed-model-coverage-regression",
               "trusted_core_origin_inferred_from_package_name": False,
               "complete_library_model_checking_claimed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
