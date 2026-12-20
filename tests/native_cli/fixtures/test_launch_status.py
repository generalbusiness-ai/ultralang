#!/usr/bin/env python3
"""Expose, do not disguise, proc_exec's real-program-127/failed-exec ambiguity."""
import argparse
import json
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--candidate")
    parser.add_argument("--candidate-stage")
    args = parser.parse_args()
    if args.candidate and not args.candidate_stage:
        parser.error("--candidate requires an explicit --candidate-stage")
    candidate_stage = args.candidate_stage if args.candidate else "current-producer-S1-built-consumer-C1"
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    candidate = harness.output / "ultra-native"
    if args.candidate:
        shutil.copyfile(Path(args.candidate).resolve(strict=True), candidate)
        candidate.chmod(0o755)
    else:
        producer_bridge = harness.build_producer_bridge()
        harness.build(repo / "examples/ultra", candidate, "current-producer-S1-builds-native-consumer-C1", producer_bridge)
    harness.record_artifact("native_cli", candidate, candidate_stage, args.candidate)
    source = harness.output / "real-program-127.ultra"
    source.write_text("io main ()\n  exit 127\nend\n")
    legitimate = harness.run([candidate, "run", source], "legitimate-program-exit-127")
    assert (legitimate.returncode, legitimate.stdout, legitimate.stderr) == (127, b"", b""), legitimate
    source.write_text("io main ()\n  io_write 1 \"PROGRAM EXECUTED\\n\"\n  return 0\nend\n")
    # Candidate exec is permitted, but generated run-artifact exec is denied.
    failed = harness.run([candidate, "run", source], "generated-exec-denied",
                         allow_run_executables=False)
    assert (failed.returncode, failed.stdout, failed.stderr) == (127, b"", b""), failed
    allowed = harness.run([candidate, "run", source], "generated-exec-allowed-control")
    assert (allowed.returncode, allowed.stdout, allowed.stderr) == (0, b"PROGRAM EXECUTED\n", b""), allowed
    summary = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": candidate_stage,
               "legitimate_program_status": legitimate.returncode, "failed_exec_status": failed.returncode,
               "failed_exec_is_distinguishable": False, "production_cutover_allowed": False,
               "required_boundary": "Runtime launch result with exec-error reporting independent of child exit status"}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
