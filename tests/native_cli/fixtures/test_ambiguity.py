#!/usr/bin/env python3
"""Compare resolver ambiguity/precedence with an existing Rust reference binary.

The reference is ONLY an explicit oracle, never a native compiler/backend.
Every native build/check/run remains under NativeHarness's exec-denial sandbox.
No Rust/Cargo build is performed. Raw oracle output is stored separately.
"""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import time
import shutil

from native_harness import NativeHarness, sha256


def run_reference(binary, args, root, library_path, output, name):
    environment = {"PATH": ""}
    if library_path is not None:
        environment["ULTRA_LIB_PATH"] = library_path
    argv = [str(binary), *map(str, args)]
    started = time.time_ns()
    result = subprocess.run(argv, cwd=root, env=environment, capture_output=True, timeout=30)
    record = {"role": "Rust reference oracle only, not native backend", "name": name,
              "argv": argv, "cwd": str(root), "environment": environment,
              "started_ns": started, "finished_ns": time.time_ns(), "returncode": result.returncode,
              "stdout_base64": base64.b64encode(result.stdout).decode(),
              "stderr_base64": base64.b64encode(result.stderr).decode(),
              "stdout": result.stdout.decode(errors="backslashreplace"),
              "stderr": result.stderr.decode(errors="backslashreplace")}
    with (output / "rust-reference.jsonl").open("a") as stream:
        stream.write(json.dumps(record, ensure_ascii=False) + "\n")
    return result


def expect_ambiguity(result, spec, paths, prefix=None):
    assert result.returncode == 1 and result.stdout == b"", result
    match = re.search(rb"ambiguous module `([^`]+)`: both `([^`]+)` and `([^`]+)` exist", result.stderr)
    assert match, result.stderr
    assert match[1].decode() == spec, result.stderr
    actual = [os.path.normpath(part.decode()) for part in (match[2], match[3])]
    assert actual == list(map(str, paths)), (actual, paths)
    if prefix is not None:
        expected = f"{prefix}: ambiguous module `{spec}`: both `{paths[0]}` and `{paths[1]}` exist\n".encode()
        assert result.stderr == expected, (result.stderr, expected)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--rust-reference", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--candidate")
    parser.add_argument("--candidate-stage")
    parser.add_argument("--compiler")
    parser.add_argument("--compiler-stage")
    args = parser.parse_args()
    if args.candidate and not args.candidate_stage:
        parser.error("--candidate requires --candidate-stage")
    if args.compiler and not args.compiler_stage:
        parser.error("--compiler requires --compiler-stage")
    compiler_stage = args.compiler_stage if args.compiler else "seed-built-producer-S1"
    candidate_stage = args.candidate_stage if args.candidate else "built-by-" + compiler_stage
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    reference = Path(args.rust_reference).resolve(strict=True)
    reference_hash = sha256(reference)
    version = run_reference(reference, ["spec"], repo, None, harness.output, "reference-spec")
    assert version.returncode == 0 and b"Agent Spec" in version.stdout, version
    # Old local v0.2/v0.3 binaries do not understand modules; do not mistake
    # their unrelated parse failures for evidence of ambiguity rejection.
    assert b"use <pkg>" in version.stdout, "reference must support the documented module contract"
    provenance = {"path": str(reference), "sha256": reference_hash,
                  "spec_header": version.stdout.splitlines()[0].decode(),
                  "source_attestation": "Existing binary used only as observable oracle; no clean-source rebuild claimed."}
    (harness.output / "rust-reference-provenance.json").write_text(json.dumps(provenance, indent=2) + "\n")
    compiler = harness.output / "ultrac-current"
    candidate = harness.output / "ultra-native"
    if args.compiler:
        shutil.copyfile(Path(args.compiler).resolve(strict=True), compiler)
        compiler.chmod(0o755)
    else:
        harness.build(repo / "examples/ultrac", compiler, "S0-builds-current-producer-S1")
    if args.candidate:
        shutil.copyfile(Path(args.candidate).resolve(strict=True), candidate)
        candidate.chmod(0o755)
    else:
        harness.build(repo / "examples/ultra", candidate, "current-producer-builds-native-consumer", compiler)
    harness.record_artifact("native_cli", candidate, candidate_stage, args.candidate)
    harness.record_artifact("compiler", compiler, compiler_stage, args.compiler)
    cases = json.loads(Path(__file__).with_name("resolver_cases.json").read_text())["cases"]
    rejected = 0
    accepted = 0
    unsupported_reference_syntax = 0
    for case in cases:
        root = harness.output / case["id"]
        project = root / "project with spaces"
        project.mkdir(parents=True)
        for directory in case.get("dirs", []):
            (root / directory).mkdir(parents=True, exist_ok=True)
        for rel, value in case["files"].items():
            file = root / rel
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(f"fn chosen_value () -> i64\n  0 + {value}\nend\n")
        spec = case["import"].replace("{project}", str(project))
        import_text = f'"{spec}"' if case.get("quoted") else spec
        source = project / "main.ultra"
        source.write_text(f"use {import_text}\nio main ()\n  output = bytes_new 32\n  bytes_push_i64 output (chosen_value)\n  bytes_push_u8 output 10\n  io_write 1 output\n  return 0\nend\n")
        roots = case.get("library_roots")
        library_path = ":".join(str(root / path) for path in roots) if roots is not None else None
        oracle_roots = case.get("oracle_library_roots", roots)
        oracle_path = ":".join(str(root / path) for path in oracle_roots) if oracle_roots is not None else None
        options = ["--lib-dir", root / case["lib_dir"]] if "lib_dir" in case else []
        oracle = run_reference(reference, ["check", source], root, oracle_path, harness.output, case["id"] + "-check")
        results = []
        for binary, prefix in ((candidate, "ultra-native"), (compiler, "ultrac")):
            result = harness.run([binary, "check", source, *options], case["id"] + "-" + prefix,
                                 cwd=root, library_path=library_path)
            results.append((prefix, result))
        if "ambiguous" in case:
            paths = [root / path for path in case["ambiguous"]]
            if case.get("native_extension") and b"ambiguous module `" not in oracle.stderr:
                # Record the actual Rust syntax gap; its unrelated parse failure
                # must not be counted as equivalent ambiguity diagnostics.
                assert oracle.returncode == 1 and oracle.stdout == b"", oracle
                assert import_text.encode() in oracle.stderr or b"expected: use <path>" in oracle.stderr, oracle.stderr
                unsupported_reference_syntax += 1
            else:
                expect_ambiguity(oracle, spec, paths)
            for prefix, result in results:
                expect_ambiguity(result, spec, paths, prefix)
            # Repeated resolution must keep the same first error, not a lower-root result.
            repeat = harness.run([candidate, "check", source, *options], case["id"] + "-repeat",
                                 cwd=root, library_path=library_path)
            assert (repeat.returncode, repeat.stdout, repeat.stderr) == (results[0][1].returncode, results[0][1].stdout, results[0][1].stderr)
            rejected += 1
        else:
            assert oracle.returncode == 0, oracle.stderr
            for _, result in results:
                assert result.returncode == 0 and result.stderr == b"", result
            expected = f'{case["value"]}\n'.encode()
            oracle_value = run_reference(reference, ["run", source, "chosen_value", "[]"], root,
                                         oracle_path, harness.output, case["id"] + "-selected-value")
            native_value = harness.run([candidate, "run", source, *options], case["id"] + "-selected-value",
                                       cwd=root, library_path=library_path)
            assert oracle_value.returncode == 0 and oracle_value.stderr == b"", oracle_value
            oracle_json = json.loads(oracle_value.stdout)
            assert oracle_json["ok"] is True and oracle_json["result"] == case["value"], oracle_json
            assert (native_value.returncode, native_value.stdout, native_value.stderr) == (0, expected, b""), native_value
            accepted += 1
    assert sha256(reference) == reference_hash, "reference binary changed during the test"
    summary = {"passed": True, "resolver_cases": len(cases), "ambiguity_rejections": rejected,
               "unambiguous_selections": accepted,
               "oracle_comparable_cases": len(cases) - unsupported_reference_syntax,
               "native_extension_cases_without_Rust_syntax_parity": unsupported_reference_syntax,
               "rust_reference_sha256": reference_hash,
               "native_cli_sha256": sha256(candidate), "native_compiler_sha256": sha256(compiler),
               "candidate_stage": candidate_stage, "compiler_stage": compiler_stage,
               "reference_is_native_backend": False, "production_cutover_allowed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
