#!/usr/bin/env python3
"""Build and exercise the experimental native CLI using only the pinned native seed.

python3 -B tests/native_cli/test_contract.py --seed /absolute/ultrac-macos-arm64 \
    --output-dir /absolute/new-proof-directory

Python and macOS sandbox-exec are trusted orchestration, not UltraLang backends.
The child execution environment has PATH empty; the sandbox denies execution of
all non-test artifacts including shell, Rust/Cargo, C compilers, and linkers.
"""
import argparse
import json
from pathlib import Path
import random
import re
import shutil
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent / "fixtures"))
from native_harness import NativeHarness, sha256


def expect_stream(case, stream, actual, fixtures):
    if f"{stream}_fixture" in case:
        expected = (fixtures / case[f"{stream}_fixture"]).read_bytes()
        assert actual == expected, (case["id"], stream, actual, expected)
    elif f"{stream}_pattern" in case:
        assert re.fullmatch(case[f"{stream}_pattern"].encode(), actual, re.DOTALL), (case["id"], stream, actual)
    else:
        expected = case[stream].encode()
        assert actual == expected, (case["id"], stream, actual, expected)


def main():
    if sys.flags.optimize:
        raise RuntimeError("assertions must be enabled for executable contracts")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[2]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    contract_path = Path(__file__).resolve().with_name("contract.json")
    contract = json.loads(contract_path.read_text())
    assert contract["status"] == "experimental-not-production-replacement"
    assert {row["command"] for row in contract["public_commands"] if row["parity"]} == {"help", "spec"}
    fixtures = harness.output / "fixtures with spaces and 'quotes' $;"
    shutil.copytree(contract_path.parent / "fixtures", fixtures)
    source = fixtures / "args.ultra"
    producer_bridge = harness.build_producer_bridge()
    bridge = harness.build(repo / "examples/ultra", harness.output / "ultra-native-consumer-C1",
                           "current-producer-S1-builds-new-builtin-consumer-C1", producer_bridge)
    candidate = harness.output / "ultra-native-experimental"
    result = harness.run([bridge, "build", repo / "examples/ultra", "--lib-dir", repo / "lib", "-o", candidate], "native-cli-builds-itself-S2")
    assert (result.returncode, result.stdout, result.stderr) == (0, b"", b""), result
    next_candidate = harness.output / "ultra-native-S3"
    result = harness.run([candidate, "build", repo / "examples/ultra", "--lib-dir", repo / "lib", "-o", next_candidate], "native-cli-builds-itself-S3")
    assert (result.returncode, result.stdout, result.stderr) == (0, b"", b""), result
    assert sha256(candidate) == sha256(next_candidate), "native CLI current-source S2 == S3 failed"
    harness.record_artifact("native_cli_consumer_C1", bridge, "current-producer-S1-built-consumer-C1")
    harness.record_artifact("native_cli", candidate, "postbridge-S2")
    harness.record_artifact("native_cli_next", next_candidate, "postbridge-S3")
    paths = {"source": str(source), "fixtures": str(fixtures), "lib": str(repo / "lib"),
             "out": str(harness.output / "out with spaces's $;"),
             "missing": str(harness.output / "not present.ultra")}
    count = 0
    failures = []
    for case in contract["cases"]:
        argv = []
        for arg in case["args"]:
            for key, value in paths.items():
                arg = arg.replace("{" + key + "}", value)
            argv.append(arg)
        result = harness.run([candidate, *argv], case["id"], cwd=harness.output)
        try:
            assert result.returncode == case["code"], (case["id"], result.returncode, case["code"], result.stderr)
            expect_stream(case, "stdout", result.stdout, fixtures)
            expect_stream(case, "stderr", result.stderr, fixtures)
            count += 1
        except AssertionError as failure:
            failures.append(str(failure))
            print(str(failure), file=sys.stderr)
    # One direct-exec invocation covers every non-NUL ASCII byte and replayable combinations.
    rng = random.Random(1313)
    alphabet = "abc '\\\"$();|&><`*?~\\n\\r\\tλ"
    literal_args = [chr(i) for i in range(1, 128)]
    literal_args += ["".join(rng.choice(alphabet) for _ in range(rng.randrange(40))) for _ in range(64)]
    result = harness.run([candidate, "run", source, "--", *literal_args], "literal-argv-ascii-and-seed-1313", cwd=harness.output)
    expected = "".join("[" + arg + "]\n" for arg in literal_args).encode()
    assert (result.returncode, result.stdout, result.stderr) == (0, expected, b""), result
    # Native default is observable without --native, PATH tools, or external compilers.
    explicit = harness.output / "fresh output with spaces\'s $;"
    result = harness.run([candidate, "build", source, "-o", explicit], "build-space-output", cwd=harness.output)
    assert result.returncode == 0 and not result.stdout and not result.stderr, result
    assert explicit.read_bytes()[:4] == b"\xcf\xfa\xed\xfe"
    result = harness.run([explicit, "one two", "a'b", ""], "execute-space-output", cwd=harness.output)
    assert (result.returncode, result.stdout, result.stderr) == (0, b"[one two]\n[a'b]\n[]\n", b""), result
    # Source filename with spaces, default basename, creation of nested output directories.
    default_source = fixtures / "hello world.ultra"
    shutil.copyfile(source, default_source)
    result = harness.run([candidate, "build", default_source], "build-default-basename", cwd=harness.output)
    assert result.returncode == 0, result.stderr
    result = harness.run([harness.output / "hello world", "literal $;"], "execute-default-basename")
    assert (result.returncode, result.stdout, result.stderr) == (0, b"[literal $;]\n", b""), result
    nested = harness.output / "new directory" / "nested" / "program"
    result = harness.run([candidate, "build", source, "-o", nested], "build-parent-directories")
    assert result.returncode == 0 and nested.is_file(), result.stderr
    assert not (harness.output / "should-not-exist").exists(), "program argv was shell-expanded"
    assert not Path(paths["missing"]).exists(), "unsupported invocation created output"
    assert source.read_bytes() == (contract_path.parent / "fixtures/args.ultra").read_bytes(), "source overwritten"
    # Forbid accidental backend fallback at source boundary as well as execution boundary.
    module = (repo / "lib/cli/native.ultra").read_text()
    for forbidden in ("ultra_build_exe", "ultra_emit_c", "use compiler/c99", "uc_cmd_", "STATIC_RT_C"):
        assert forbidden not in module, forbidden
    summary = {"passed": not failures, "command_contract_cases_passed": count,
               "command_contract_cases_total": len(contract["cases"]), "failures": failures,
               "literal_argv_ascii_bytes": 127, "literal_argv_random_cases": 64, "literal_argv_random_seed": 1313,
               "candidate": str(candidate), "candidate_sha256": sha256(candidate),
               "candidate_stage": "postbridge-S2", "next_candidate_stage": "postbridge-S3",
               "producer_bridge_sha256": sha256(producer_bridge),
               "consumer_C1_sha256": sha256(bridge), "consumer_C1_equals_S2": sha256(bridge) == sha256(candidate),
               "selfbuilt_current_source_S2_equals_S3": sha256(candidate) == sha256(next_candidate),
               "contract_sha256": sha256(contract_path), "production_cutover_allowed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
