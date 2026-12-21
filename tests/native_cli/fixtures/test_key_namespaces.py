#!/usr/bin/env python3
"""Path strings may equal logical module keys; their caches must stay disjoint."""
import argparse
from itertools import product
import json
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256
from test_imported_models import MODEL, UNSUPPORTED

VULNERABLE_S2_SHA256 = {
    "c9d39eb2e73a0e6dd5a3e1ab4499e979bae094c16bc2da0aa2b43595ba906486",
    "491b74b29efb4deea51b37b5e6eac65243245b00ccfa7ca3acec700a1e4f1f62",
}
PURE = "io api ()\n  return 0\nend\n"
MAIN = "io main ()\n  return 0\nend\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--candidate-stage", required=True)
    parser.add_argument("--compiler")
    parser.add_argument("--compiler-stage")
    parser.add_argument("--expect-vulnerable", action="store_true")
    args = parser.parse_args()
    if not args.expect_vulnerable and not (args.compiler and args.compiler_stage):
        parser.error("regressions require the explicit post-bridge compiler input and its stage")
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    candidate = harness.output / "ultra-native-tested"
    shutil.copyfile(Path(args.candidate).resolve(strict=True), candidate)
    candidate.chmod(0o755)
    harness.record_artifact("native_cli", candidate, args.candidate_stage, args.candidate)
    if args.expect_vulnerable:
        assert sha256(candidate) in VULNERABLE_S2_SHA256
    probe = None
    if not args.expect_vulnerable:
        compiler = harness.output / "compiler-test-input"
        shutil.copyfile(Path(args.compiler).resolve(strict=True), compiler)
        compiler.chmod(0o755)
        harness.record_artifact("compiler", compiler, args.compiler_stage, args.compiler)
        probe = harness.build(Path(__file__).with_name("namespace_probe.ultra"), harness.output / "namespace-probe",
                              "build-path-module-id-probe", compiler)
        harness.record_artifact("namespace_probe", probe, "built-by-" + args.compiler_stage)
    observations = []
    module_id_checks = 0

    def put(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    dimensions = product(("sample.ultra", "second.ultra", "pkg/nested.ultra"),
                         ("relative", "absolute"), (True, False), ("a", "b"))
    for index, (logical_name, entry_mode, relative_first, first_root) in enumerate(dimensions):
        root = harness.output / ("namespace-" + str(index))
        local = put(root / ("lib:" + logical_name), PURE)
        external = {}
        for name in ("a", "b"):
            external[name] = put(root / name / "lib" / (logical_name + ".ultra"), MODEL + "# root " + name + "\n")
        imports = ["use ./lib:" + logical_name + "\n", "use " + logical_name + ".ultra\n"]
        if not relative_first:
            imports.reverse()
        main_path = put(root / "main.ultra", "".join(imports) + MAIN)
        entry = "main.ultra" if entry_mode == "relative" else str(main_path)
        other_root = "b" if first_root == "a" else "a"
        library_roots = f"{root / first_root / 'lib'}:{root / other_root / 'lib'}"
        for command in ("check", "build", "run"):
            destination = root / ("artifact-" + command)
            extra = ["-o", destination] if command == "build" else []
            result = harness.run([candidate, command, entry, *extra], f"namespace-{index}-{command}",
                                 cwd=root, library_path=library_roots)
            vulnerable = args.expect_vulnerable and relative_first and entry_mode == "relative"
            if vulnerable:
                assert result.returncode == 0, result
                if command == "check":
                    assert b"states:0 exhaustive:true" in result.stdout, result
            else:
                expected_prefix = UNSUPPORTED if args.expect_vulnerable else b"ultra-native: invariant violated: limited\n"
                assert result.returncode == 1 and result.stdout == b"" and result.stderr.startswith(expected_prefix), result
                assert not destination.exists(), destination
                if not args.expect_vulnerable:
                    assert str(external[first_root]).encode() in result.stderr, result
                    assert str(external[other_root]).encode() not in result.stderr, result
            observations.append({"case": index, "logical_name": logical_name, "entry_mode": entry_mode,
                                 "relative_first": relative_first, "selected_root": first_root,
                                 "command": command, "returncode": result.returncode,
                                 "output_created": destination.exists(), "false_exhaustive": b"exhaustive:true" in result.stdout})
        if probe:
            result = harness.run([probe, entry, root / first_root / "lib"], f"namespace-{index}-module-ids", cwd=root)
            assert result.returncode == 0 and result.stderr == b"", result
            data = json.loads(result.stdout)
            assert data["error"] == "" and len(data["units"]) == 3, data
            # Both sources must be read and assigned distinct IDs, even when a raw
            # filename is byte-for-byte the same as another source's logical key.
            assert sorted(u["module_id"] for u in data["units"]) == [1, 2, 3], data
            assert sum(u["projection"] for u in data["units"]) == 1, data
            module_id_checks += 1
        assert local.read_text() == PURE

    if not args.expect_vulnerable:
        root = harness.output / "normal-alias"
        put(root / "lib:sample.ultra", PURE)
        main_path = put(root / "main.ultra", "use ./lib:sample.ultra\nuse ./sub/../lib:sample.ultra\n" + MAIN)
        result = harness.run([candidate, "check", "main.ultra"], "normal-alias-still-dedups", cwd=root)
        assert result.returncode == 0 and result.stderr == b"", result
        result = harness.run([probe, "main.ultra", ""], "normal-alias-distinct-path-ids", cwd=root)
        data = json.loads(result.stdout)
        assert result.returncode == 0 and len(data["units"]) == 2
        assert sorted(u["module_id"] for u in data["units"]) == [1, 2], data
        put(root / "lib:sample.ultra", "use ./main.ultra\n" + PURE)
        result = harness.run([candidate, "check", main_path], "cycle-with-key-shaped-filename", cwd=root)
        assert result.returncode == 1 and b"cycle:" in result.stderr, result
    direct = put(harness.output / "direct.ultra", MODEL)
    result = harness.run([candidate, "check", direct], "direct-model-counterexample", cwd=harness.output)
    assert result.returncode == 1 and b"invariant violated: limited" in result.stderr, result
    bare = put(harness.output / "bare/main.ultra", "use sample.ultra.ultra\n" + MAIN)
    put(bare.parent / "lib/sample.ultra.ultra", MODEL)
    result = harness.run([candidate, "check", bare], "bare-only-model-rejection", cwd=harness.output)
    expected_prefix = UNSUPPORTED if args.expect_vulnerable else b"ultra-native: invariant violated: limited\n"
    assert result.returncode == 1 and result.stderr.startswith(expected_prefix), result
    summary = {"passed": True, "mode": "namespace-bypass-reproduction" if args.expect_vulnerable else "disjoint-key-domain-regression",
               "candidate_stage": args.candidate_stage, "candidate_sha256": sha256(candidate),
               "module_id_checks": module_id_checks, "observations": observations,
               "full_checker_parity_claimed": False, "physical_filesystem_identity_claimed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps({k: v for k, v in summary.items() if k != "observations"}))


if __name__ == "__main__":
    main()
