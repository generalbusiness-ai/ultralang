#!/usr/bin/env python3
"""Explicit HOST execution tier for shell/tool-using Pure-Ultra test subjects.

This is NOT a confined producer/bootstrap proof. No host result or tool output is
substituted for S0/S1/S2/S3, and subprocess compilation uses the named native S2.
"""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time

from native_harness import NativeHarness, sha256
from rust_oracle import RUST_SHA256


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("seed", "output-dir", "candidate", "candidate-stage", "compiler", "compiler-stage", "rust-reference"):
        parser.add_argument("--" + name, required=True)
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    h = NativeHarness(args.seed, args.output_dir, repo)
    candidate, compiler = h.output / "native-cli", h.output / "native-ultrac"
    for role, destination, source, stage in (("native_cli", candidate, args.candidate, args.candidate_stage),
                                             ("compiler", compiler, args.compiler, args.compiler_stage)):
        shutil.copyfile(source, destination)
        destination.chmod(0o755)
        h.record_artifact(role, destination, stage, source)
    oracle = Path(args.rust_reference).resolve(strict=True)
    assert sha256(oracle) == RUST_SHA256
    work = h.output / "subject-work"
    work.mkdir()
    bins = h.output / "subject-binaries"
    bins.mkdir()
    environment = dict(os.environ)
    for key in ("ULTRA_WATCH", "ULTRA_LIVE_SOCK", "ULTRA_LIVE_LOG", "ULTRA_TEST_BIN"):
        environment.pop(key, None)
    environment.update(TMPDIR=str(h.temp_parent), ULTRA_ULTRAC=str(compiler),
                       ULTRA_LIB_DIR=str(repo / "lib"), ULTRA_LIB_PATH=str(repo / "lib"),
                       ULTRA_TEST_TMP_ROOT=str(work), ULTRA_TEST_BIN_DIR=str(bins))
    records = h.output / "host-commands.jsonl"
    observations = []
    inputs = {str(path.relative_to(repo)): sha256(path) for root in (repo / "tests/lang", repo / "tests/compiler")
              for path in root.glob("*.ultra")}
    inputs["tests/cli_harness.ultra"] = sha256(repo / "tests/cli_harness.ultra")

    def run(executable, target, role):
        label = target.name + "-" + role
        argv = [str(executable), "test", str(target)]
        before = sha256(executable)
        started = time.time_ns()
        result = subprocess.run(argv, cwd=repo, env=environment, capture_output=True, timeout=600)
        assert sha256(executable) == before
        (h.output / (label + ".stdout")).write_bytes(result.stdout)
        (h.output / (label + ".stderr")).write_bytes(result.stderr)
        record = {"tier": "host-test-subjects-NOT-bootstrap", "role": role, "argv": argv,
                  "cwd": str(repo), "environment": {k: environment.get(k) for k in
                      ("PATH", "TMPDIR", "ULTRA_ULTRAC", "ULTRA_LIB_DIR", "ULTRA_LIB_PATH", "ULTRA_TEST_TMP_ROOT", "ULTRA_TEST_BIN_DIR")},
                  "native_producer_exec_denial_claimed": False, "host_shell_and_tools_permitted": True,
                  "executable_sha256": before, "started_ns": started, "ended_ns": time.time_ns(),
                  "returncode": result.returncode, "stdout_base64": base64.b64encode(result.stdout).decode(),
                  "stderr_base64": base64.b64encode(result.stderr).decode()}
        with records.open("a") as stream:
            stream.write(json.dumps(record) + "\n")
        return result

    for target in (repo / "tests/lang", repo / "tests/compiler"):
        native = run(candidate, target, "native-cli-host-subjects")
        rust = run(oracle, target, "separate-pinned-Rust-observation")
        events = lambda data: re.findall(rb"^(PASS|FAIL) (.*?) \([0-9.]+ms\)", data, re.M)
        # Existing host fixtures intentionally use ultrac's fn return/end
        # extension; the separately pinned Rust parser rejects that syntax.
        # Preserve this named mismatch instead of pretending Rust ran the tests.
        if target.name == "lang":
            assert rust.returncode == 1 and b"unknown fn op `return`" in rust.stderr, rust
        else:
            assert rust.returncode == 0 and events(native.stdout) == events(rust.stdout), (native, rust)
        assert native.returncode == 0, native
        observations.append({"target": str(target), "native_status": native.returncode, "rust_status": rust.returncode,
                             "native_events": [(x.decode(), y.decode()) for x, y in events(native.stdout)],
                             "rust_events": [(x.decode(), y.decode()) for x, y in events(rust.stdout)],
                             "events_equal": events(native.stdout) == events(rust.stdout)})
    result = {"passed": all(row["native_status"] == 0 for row in observations),
              "passed_meaning": "native host-subject execution, NOT complete Rust parser/differential equivalence",
              "known_reference_dialect_mismatch": "tests/lang uses fn return/end; pinned Rust parser rejects unknown fn op return",
              "complete_Rust_equivalence": False,
              "tier": "host-test-subjects-NOT-bootstrap", "candidate_sha256": sha256(candidate), "candidate_stage": args.candidate_stage,
              "compiler_sha256": sha256(compiler), "compiler_stage": args.compiler_stage,
              "source_inputs": inputs, "observations": observations, "producer_bootstrap_proof_claimed": False,
              "host_shell_and_tools_permitted": True, "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))
    assert result["passed"], "native host-subject failures are retained verbatim, never relabeled as passed"
    assert all(sha256(repo / path) == digest for path, digest in inputs.items())


if __name__ == "__main__":
    main()
