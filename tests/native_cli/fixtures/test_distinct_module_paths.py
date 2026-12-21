#!/usr/bin/env python3
"""Distinct resolved sources must never disappear behind one logical lib: key."""
import argparse
import json
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256
from test_imported_models import MODEL, UNSUPPORTED

REVIEWED_S2 = "b0982be13ea2dc26b87eacc845a3120014ed378ea67a602bf8e65f9a56523fa0"
PURE = "io api ()\n  return 0\nend\n"
MAIN = "io main ()\n  return 0\nend\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--candidate-stage", required=True)
    parser.add_argument("--expect-vulnerable", action="store_true")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    candidate = harness.output / "ultra-native-tested"
    shutil.copyfile(Path(args.candidate).resolve(strict=True), candidate)
    candidate.chmod(0o755)
    harness.record_artifact("native_cli", candidate, args.candidate_stage, args.candidate)
    if args.expect_vulnerable:
        assert sha256(candidate) == REVIEWED_S2
    observations = []

    def put(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    for order in ("relative-first", "bare-first"):
        root = harness.output / order
        local = put(root / "local/lib/sample.ultra", PURE)
        external = put(root / "external/lib/sample.ultra", MODEL)
        unused = put(root / "unused/lib/sample.ultra", PURE + "# shadowed root\n")
        imports = ["use ./lib/sample.ultra\n", "use sample\n"]
        if order == "bare-first":
            imports.reverse()
        main = put(root / "local/main.ultra", "".join(imports) + MAIN)
        roots = f"{external.parent}:{unused.parent}"
        for command in ("check", "build", "run"):
            destination = root / ("artifact-" + command)
            extra = ["-o", destination] if command == "build" else []
            before_runs = set(Path("/private/tmp").glob("ultra_native_run_*"))
            result = harness.run([candidate, command, main, *extra], order + "-" + command, cwd=harness.output, library_path=roots)
            leaked_runs = set(Path("/private/tmp").glob("ultra_native_run_*")) - before_runs
            vulnerable_success = args.expect_vulnerable and order == "relative-first"
            if vulnerable_success:
                assert result.returncode == 0, result
                if command == "check":
                    assert b"states:0 exhaustive:true" in result.stdout
            elif args.expect_vulnerable:
                assert result.returncode == 1 and result.stderr.startswith(UNSUPPORTED), result
            else:
                expected_paths = sorted((str(local), str(external)))
                expected = ("ultra-native: conflicting module paths for `lib:sample`: `" + "` and `".join(expected_paths) + "`\n").encode()
                assert (result.returncode, result.stdout, result.stderr) == (1, b"", expected), result
                assert not destination.exists() and not leaked_runs, (destination, leaked_runs)
            assert local.read_text() == PURE and external.read_text() == MODEL
            observations.append({"case": order + "-" + command, "returncode": result.returncode,
                                 "stdout": result.stdout.decode(), "stderr": result.stderr.decode(),
                                 "output_created": destination.exists(), "leaked_run_paths": list(map(str, leaked_runs))})

    if not args.expect_vulnerable:
        # Root precedence still selects exactly one candidate; conflict handling
        # must describe that actual candidate, never an unselected later root.
        root = harness.output / "relative-first"
        main = root / "local/main.ultra"
        for first, second in (("external", "unused"), ("unused", "external")):
            selected = root / first / "lib/sample.ultra"
            shadowed = root / second / "lib/sample.ultra"
            result = harness.run([candidate, "check", main], "selected-root-" + first, cwd=harness.output,
                                 library_path=f"{selected.parent}:{shadowed.parent}")
            assert result.returncode == 1 and result.stdout == b"" and b"conflicting module paths" in result.stderr, result
            assert str(selected).encode() in result.stderr and str(shadowed).encode() not in result.stderr, result
            observations.append({"case": "selected-root-" + first, "returncode": result.returncode, "stderr": result.stderr.decode()})
        # Content equality, including a hardlink, is not permission to omit a
        # separately resolved path with a potentially different import environment.
        for kind in ("identical-content", "hardlink"):
            root = harness.output / kind
            local = put(root / "local/lib/sample.ultra", PURE)
            external = root / "external/lib/sample.ultra"
            external.parent.mkdir(parents=True)
            if kind == "hardlink":
                external.hardlink_to(local)
            else:
                external.write_text(PURE)
            main = put(root / "local/main.ultra", "use ./lib/sample.ultra\nuse sample\n" + MAIN)
            result = harness.run([candidate, "check", main], kind, cwd=harness.output, library_path=external.parent)
            assert result.returncode == 1 and b"conflicting module paths" in result.stderr and result.stdout == b"", result
            observations.append({"case": kind, "returncode": result.returncode, "stderr": result.stderr.decode()})
        # Normalized aliases to one resolved path still dedup in either order.
        for reverse in (False, True):
            root = harness.output / ("same-path-" + str(reverse))
            module = put(root / "lib/sample.ultra", PURE)
            imports = ["use ./lib/../lib/sample.ultra\n", "use sample\n"]
            if reverse:
                imports.reverse()
            main = put(root / "main.ultra", "".join(imports) + MAIN)
            result = harness.run([candidate, "check", main], root.name, cwd=harness.output, library_path=module.parent)
            assert result.returncode == 0 and result.stderr == b"", result
            observations.append({"case": root.name, "returncode": result.returncode})
        root = harness.output / "cycle"
        main = put(root / "main.ultra", "use ./other\n" + MAIN)
        put(root / "other.ultra", "use ./main\n")
        result = harness.run([candidate, "check", main], "cycle-still-detected", cwd=harness.output)
        assert result.returncode == 1 and b"cycle:" in result.stderr, result
        observations.append({"case": "cycle-still-detected", "returncode": result.returncode})
    direct = put(harness.output / "direct.ultra", MODEL)
    result = harness.run([candidate, "check", direct], "direct-counterexample", cwd=harness.output)
    assert result.returncode == 1 and b"invariant violated: limited" in result.stderr, result
    bare = put(harness.output / "bare-control/main.ultra", "use sample\n" + MAIN)
    put(bare.parent / "lib/sample.ultra", MODEL)
    result = harness.run([candidate, "check", bare], "bare-only-coverage-rejection", cwd=harness.output)
    expected_prefix = UNSUPPORTED if args.expect_vulnerable else b"ultra-native: invariant violated: limited\n"
    assert result.returncode == 1 and result.stderr.startswith(expected_prefix), result
    summary = {"passed": True, "mode": "reviewed-S2-bypass-reproduction" if args.expect_vulnerable else "distinct-resolved-path-regression",
               "candidate_stage": args.candidate_stage, "candidate_sha256": sha256(candidate), "observations": observations,
               "physical_filesystem_identity_claimed": False, "full_library_model_parity_claimed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
