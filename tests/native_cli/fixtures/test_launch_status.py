#!/usr/bin/env python3
"""CLI consumes real argv-vector status; legacy127 reproduction remains explicit."""
import argparse
import json
from pathlib import Path
import re
import shutil
import stat

from native_harness import NativeHarness, sha256

LEGACY_CANDIDATE_SHA256 = "e8d9e2c8b9957e86e56332a91502c96d5fcac5e00caede2ea583bc46638b9cde"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--candidate")
    parser.add_argument("--candidate-stage")
    parser.add_argument("--compiler")
    parser.add_argument("--compiler-stage")
    parser.add_argument("--expect-legacy", action="store_true")
    args = parser.parse_args()
    if args.candidate and not args.candidate_stage:
        parser.error("--candidate requires --candidate-stage")
    if args.compiler and not args.compiler_stage:
        parser.error("--compiler requires --compiler-stage")
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    candidate = harness.output / "ultra-native"
    producer_bridge = None
    if args.candidate:
        shutil.copyfile(Path(args.candidate).resolve(strict=True), candidate)
        candidate.chmod(0o755)
        candidate_stage = args.candidate_stage
    else:
        producer_bridge = harness.build_producer_bridge()
        harness.build(repo / "examples/ultra", candidate, "producer-S1-builds-execv-consumer", producer_bridge)
        candidate_stage = "current-producer-S1-built-consumer-C1"
    harness.record_artifact("native_cli", candidate, candidate_stage, args.candidate)
    if args.expect_legacy:
        assert sha256(candidate) == LEGACY_CANDIDATE_SHA256
    source = harness.output / "real-program-127.ultra"
    source.write_text("io main ()\n  exit 127\nend\n")
    legitimate = harness.run([candidate, "run", source], "legitimate-program-exit-127")
    assert (legitimate.returncode, legitimate.stdout, legitimate.stderr) == (127, b"", b""), legitimate
    source.write_text("io main ()\n  io_write 1 \"PROGRAM EXECUTED\\n\"\n  return 0\nend\n")
    failed = harness.run([candidate, "run", source], "generated-exec-denied", allow_run_executables=False)
    if args.expect_legacy:
        assert (failed.returncode, failed.stdout, failed.stderr) == (127, b"", b""), failed
    else:
        assert failed.returncode == 1 and failed.stdout == b"", failed
        assert re.fullmatch(rb"ultra-native: launch/wait failed: -[0-9]+ \(program may have run\); disposal:1 policy:1 \(possible residue; no pathname cleanup retry\) path:.*\n", failed.stderr), failed
        retained_path = Path(failed.stderr.decode().split(" path:", 1)[1].strip())
        assert retained_path.parent.parent == harness.temp_parent and retained_path.is_file()
        assert stat.S_IMODE(retained_path.stat().st_mode) == 0o700
    allowed = harness.run([candidate, "run", source], "generated-exec-allowed-control")
    assert (allowed.returncode, allowed.stdout, allowed.stderr) == (0, b"PROGRAM EXECUTED\n", b""), allowed

    if not args.expect_legacy:
        if args.compiler:
            compiler = harness.output / "compiler-test-input"
            shutil.copyfile(Path(args.compiler).resolve(strict=True), compiler)
            compiler.chmod(0o755)
            compiler_stage = args.compiler_stage
            harness.record_artifact("compiler", compiler, compiler_stage, args.compiler)
        else:
            compiler = producer_bridge or harness.build_producer_bridge()
            compiler_stage = "seed-built-producer-S1"
        probe = harness.build(Path(__file__).with_name("launch_probe.ultra"), harness.output / "launch-probe",
                              "current-producer-builds-combined-writer-execv-VM-consumer", compiler)
        harness.record_artifact("launch_probe", probe, "built-by-" + compiler_stage)
        source.write_text("io main ()\n  env:bytes = env_get \"NATIVE_CLI_TEST_ENV\"\n  input:bytes = io_read_all 0\n  io_write 1 (bytes_ptr env) (bytes_len env)\n  io_write 1 (bytes_ptr input) (bytes_len input)\n  io_write 2 \"CHILD STDERR\\n\"\n  return 0\nend\n")
        env_value, stdin = "literal env '$;雪\n", b"literal stdin\n"
        result = harness.run([candidate, "run", source], "CLI-inherits-env-and-all-stdio",
                             extra_env={"NATIVE_CLI_TEST_ENV": env_value}, stdin_data=stdin)
        assert (result.returncode, result.stdout, result.stderr) == (0, env_value.encode() + stdin, b"CHILD STDERR\n"), result

        source.write_text("io main ()\n  out = bytes_new 128\n  for i in 0..(arg_count)\n    bytes_push_i64 out (arg_len i)\n    bytes_push_u8 out ':'\n    bytes_push out (arg_ptr i) (arg_len i)\n    bytes_push_u8 out '|'\n  end\n  io_write 1 out\n  exit 127\nend\n")
        child = harness.output / "native child 'quotes' $;雪"
        built = harness.run([candidate, "build", source, "-o", child], "CLI-writer112-builds-execv-child")
        assert (built.returncode, built.stdout, built.stderr) == (0, b"", b""), built
        literal = ["", "space name", "a'b", 'a"b', "$;`literal`", "line\nbreak", "雪😀"]
        expected = b"".join(str(len(s.encode())).encode() + b":" + s.encode() + b"|" for s in literal)
        result = harness.run([probe, "exec", child, *literal], "named-argv-builder-literal-spans")
        assert (result.returncode, result.stdout, result.stderr) == (0, expected + b"EXEC:127\n", b""), result
        missing = harness.output / "missing-program"
        result = harness.run([probe, "exec", missing], "execv-ENOENT-not-127")
        assert (result.returncode, result.stdout, result.stderr) == (0, b"EXEC:-2\n", b""), result
        denied = harness.output / "non-executable"
        denied.write_text("not executable\n")
        denied.chmod(0o600)
        result = harness.run([probe, "exec", denied], "execv-EACCES-not-127")
        assert (result.returncode, result.stdout, result.stderr) == (0, b"EXEC:-13\n", b""), result
        image = harness.output / "plain-executable-text"
        side_effect = harness.output / "must-not-be-shell-created"
        payload = f"printf SHELL_FALLBACK; touch '{side_effect}'\n"
        result = harness.run([probe, "write-exec", image, payload], "same-consumer-112-then-113-ENOEXEC")
        assert (result.returncode, result.stdout, result.stderr) == (0, b"WRITE:0\nEXEC:-8\n", b""), result
        assert image.read_text() == payload and stat.S_IMODE(image.stat().st_mode) == 0o755
        assert not side_effect.exists()
        result = harness.run([probe, "write-exec", image, "REPLACEMENT"], "same-consumer-existing-is-never-retried")
        assert (result.returncode, result.stdout, result.stderr) == (0, b"WRITE:-2\n", b""), result
        assert image.read_text() == payload
        result = harness.run([probe, "vm"], "same-consumer-VM-112-minus4-113-minus95")
        assert (result.returncode, result.stdout, result.stderr) == (0, b"VM:0\n", b""), result
    summary = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": candidate_stage,
               "mode": "legacy127-reproduction" if args.expect_legacy else "argv-vector-consumer-regression",
               "legitimate_program_status": legitimate.returncode, "failed_exec_cli_status": failed.returncode,
               "failed_exec_is_distinguishable": not args.expect_legacy,
               "negative_wait_error_guarantees_no_program_effects": False,
               "literal_argv_builder_and_combined_primitives_tested": not args.expect_legacy,
               "production_cutover_allowed": False, "private_temp_ownership_claimed": False,
               "capability_workspace_lifecycle_tested": not args.expect_legacy,
               "hostile_same_uid_isolation_claimed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
