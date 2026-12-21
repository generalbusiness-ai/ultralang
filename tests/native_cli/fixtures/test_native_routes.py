#!/usr/bin/env python3
"""Real native process benchmarks, 10-target builds/UPUL recovery and ULIV lifecycle.

These are native-contract tests, NOT aliases or fabricated Rust live/JIT parity.
Raw commands/samples are retained; there are no performance-comparison claims.
Foreign targets are emitted/format-checked/recovered, not claimed to execute here.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct

from native_harness import NativeHarness, sha256
from host_dispatch import verify_host_dispatch

TARGETS = ("macos-arm64", "macos-x86_64", "macos-universal", "linux-arm64",
           "linux-x86_64", "linux-riscv64", "windows-x86_64", "windows-arm64", "wasm", "wasi")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("seed", "output-dir", "candidate", "candidate-stage", "compiler", "compiler-stage"):
        parser.add_argument("--" + flag, required=True)
    parser.add_argument("--linux-probe-image", help="separate Docker HOST dispatch subjects, never bootstrap proof")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    h = NativeHarness(args.seed, args.output_dir, repo)
    candidate, compiler = h.output / "native-cli", h.output / "native-ultrac"
    for role, destination, source, stage in (("native_cli", candidate, args.candidate, args.candidate_stage),
                                             ("compiler", compiler, args.compiler, args.compiler_stage)):
        shutil.copyfile(source, destination)
        destination.chmod(0o755)
        h.record_artifact(role, destination, stage, source)
    observations = []

    def run(argv, name, status=0, **kwargs):
        result = h.run([candidate, *argv], name, cwd=h.output, **kwargs)
        observations.append({"case": name, "status": result.returncode})
        assert result.returncode == status, (name, result)
        return result

    quiet = h.output / "quiet.ultra"
    quiet.write_text("io main ()\n  return 0\nend\n")
    echo = h.output / "echo.ultra"
    echo.write_text('io main ()\n  io_write 1 "["\n  io_write 1 (arg_ptr 0) (arg_len 0)\n  io_write 1 "]\\n"\n  return 0\nend\n')
    outputs = {}
    capsules = {}
    for target in TARGETS:
        output = h.output / ("individual-" + target)
        result = run(["build", "--native", "--target", target, quiet, "-o", output], "build-" + target)
        assert not result.stdout and not result.stderr
        data = output.read_bytes()
        assert output.stat().st_mode & 0o777 == 0o755
        if target.startswith("macos-"):
            if target == "macos-universal":
                assert data[:4] == b"\xca\xfe\xba\xbe" and struct.unpack_from(">I", data, 4)[0] == 2
            else:
                assert data[:4] == b"\xcf\xfa\xed\xfe"
                assert struct.unpack_from("<I", data, 4)[0] == (0x100000c if target.endswith("arm64") else 0x1000007)
        elif target.startswith("linux-"):
            assert data[:6] == b"\x7fELF\x02\x01"
            assert struct.unpack_from("<H", data, 18)[0] == {"linux-arm64": 183, "linux-x86_64": 62, "linux-riscv64": 243}[target]
        elif target.startswith("windows-"):
            pe = struct.unpack_from("<I", data, 60)[0]
            assert data[:2] == b"MZ" and data[pe:pe + 4] == b"PE\0\0"
            assert struct.unpack_from("<H", data, pe + 4)[0] == (0xaa64 if target.endswith("arm64") else 0x8664)
        else:
            assert data[:8] == b"\0asm\x01\0\0\0"
            assert (b"wasi_snapshot_preview1" in data) == (target == "wasi")
        reference = h.output / ("producer-reference-" + target)
        r = h.run([compiler, "build", "--native", "--target", target, quiet, "-o", reference],
                  "separate-native-emitter-reference-" + target)
        assert r.returncode == 0, r
        assert reference.read_bytes() == data, target
        pulled = run(["pull", output], "pull-stdout-" + target)
        ref_pull = h.run([compiler, "pull", reference], "separate-native-pull-reference-" + target)
        assert (pulled.stdout, pulled.stderr) == (ref_pull.stdout, b"") and ref_pull.returncode == 0
        assert b"io main" in pulled.stdout
        recovered = h.output / (target + ".recovered.ultra")
        r = run(["pull", output, "-o", recovered], "pull-file-" + target)
        assert not r.stdout and not r.stderr and recovered.read_bytes() == pulled.stdout
        assert recovered.stat().st_mode & 0o777 == 0o644
        before = sha256(output)
        run(["pull", output, "-o", output], "pull-no-clobber-binary-" + target, 1)
        assert sha256(output) == before
        outputs[target], capsules[target] = data, pulled.stdout
    assert len(set(capsules.values())) == 1, "all formats retain the same source"
    execution = h.run([h.output / "individual-macos-arm64"], "execute-real-native-build")
    assert (execution.returncode, execution.stdout, execution.stderr) == (0, b"", b"")
    rebuilt = h.output / "source-recovery-rebuilt"
    run(["build", h.output / "macos-arm64.recovered.ultra", "-o", rebuilt], "rebuild-recovered-source")
    assert rebuilt.read_bytes() == outputs["macos-arm64"]
    prefix = h.output / "matrix"
    run(["build", quiet, "--target", "all", "-o", prefix], "build-all-ten")
    def suffix(target):
        return ".wasm" if target == "wasm" else ".wasi.wasm" if target == "wasi" else "-" + target + (".exe" if target.startswith("windows-") else "")
    for target in TARGETS:
        assert Path(str(prefix) + suffix(target)).read_bytes() == outputs[target], target
    blocked = h.output / "blocked-matrix"
    conflict = Path(str(blocked) + suffix(TARGETS[-1]))
    conflict.write_bytes(b"do not overwrite")
    run(["build", quiet, "--target", "all", "-o", blocked], "all-target-preflight-before-first-write", 1)
    assert conflict.read_bytes() == b"do not overwrite"
    assert not any(Path(str(blocked) + suffix(t)).exists() for t in TARGETS[:-1])
    invalid = h.output / "violating.ultra"
    invalid.write_text("state Counter\nreg n 0..2 0\ninv fails reg_bound n >= 1\nio main ()\n  return 0\nend\n")
    for target in (*TARGETS, "all"):
        output = h.output / ("rejected-" + target)
        run(["build", invalid, "--target", target, "-o", output], "model-reject-before-emission-" + target, 1)
        assert not list(h.output.glob(output.name + "*"))
    for flags in (("--target",), ("--target", "bogus"), ("--target", "wasm", "--target", "wasi")):
        run(["build", quiet, *flags], "invalid-target-" + "-".join(flags), 2)
    damaged = bytearray(outputs["macos-arm64"])
    # Mach-O inline code signing follows the source capsule; it need not be EOF.
    capsule_start = damaged.index(b"UPUL")
    payload_length = struct.unpack_from("<Q", damaged, capsule_start + 8)[0]
    assert damaged[capsule_start + 48 + payload_length:capsule_start + 52 + payload_length] == b"LUPU"
    damaged[capsule_start + 48] ^= 1
    corrupt = h.output / "corrupt-upul"
    corrupt.write_bytes(damaged)
    result = run(["pull", corrupt], "pull-reject-damaged-payload", 1)
    assert not result.stdout
    legacy = h.output / "legacy-ultr"
    legacy.write_bytes(b"ULTRnot-a-UPUL-capsule")
    run(["pull", legacy], "pull-does-not-label-ULTR-as-source", 1)
    for argv in (["pull"], ["pull", legacy, "-o"], ["pull", legacy, "extra"]):
        run(argv, "pull-usage-" + str(len(argv)), 2)

    # Full benchmark records, not speed claims: subjects are real fresh processes.
    raw_argv = ["literal $;", "", os.fsdecode(b"\xff")]
    for count in (0, 1, 3):
        result = run(["run", "--bench", str(count), quiet, "--", *raw_argv], "bench-" + str(count))
        records = [json.loads(line) for line in result.stdout.splitlines()]
        assert len(records) == count + 2 and not result.stderr
        config, summary = records[0], records[-1]
        samples = records[1:-1]
        assert config["iterations"] == summary["iterations"] == count
        assert [bytes.fromhex(v) for v in config["argv_hex"]] == list(map(os.fsencode, raw_argv))
        assert len(config["image_blake3"]) == 64 and summary["measurement"] == "spawn-execute-wait"
        assert summary["total_ns"] == sum(s["elapsed_ns"] for s in samples)
        assert all(s["iteration"] == i and s["phase"] == 3 and s["status"] == 0 and s["elapsed_ns"] > 0
                   and s["cleanup_attempted"] == 1 and s["cleanup_status"] == s["cleanup_policy"] == 0 for i, s in enumerate(samples))
        assert not list(h.temp_parent.iterdir())
    result = run(["run", "--bench", quiet], "bench-default-ten")
    records = [json.loads(line) for line in result.stdout.splitlines()]
    assert len(records) == 12 and records[-1]["iterations"] == 10
    literal = "a $; 'quoted'"
    result = run(["run", "--bench", "2", echo, "--", literal], "bench-real-inherited-stdout-and-literal-argv")
    assert result.stdout.splitlines().count(("[" + literal + "]").encode()) == 2
    for status in (7, 127):
        source = h.output / ("exit-" + str(status) + ".ultra")
        source.write_text("io main ()\n  exit " + str(status) + "\nend\n")
        result = run(["run", "--bench", "3", source], "bench-preserves-real-exit-" + str(status), status)
        records = [json.loads(line) for line in result.stdout.splitlines()]
        assert len(records) == 2 and records[-1]["status"] == status and records[-1]["cleanup_status"] == 0
        assert not list(h.temp_parent.iterdir())
    for count in ("1000001", "99999999999999999999", "1x", "-1"):
        run(["run", "--bench", count, quiet], "bench-invalid-count-" + count, 2)
        assert not list(h.temp_parent.iterdir())
    run(["run", "--bench", "2", invalid], "bench-model-check-before-acquisition", 1)
    result = run(["run", "--bench", "2", quiet], "bench-real-seal-EFBIG", 1, file_size_limit=0)
    record = json.loads(result.stdout.splitlines()[-1])
    assert record["phase"] == 2 and record["status"] == -3 and record["cleanup_status"] == 0
    assert not list(h.temp_parent.iterdir())

    checkpoint = h.output / "state.uliv"
    schema = h.output / "schema.ultra"
    schema.write_text("state Counter\nreg n 0..2 0\ninv bounded reg_bound n <= 2\n")
    newer = h.output / "new-schema.ultra"
    newer.write_text("state Counter\nreg n 0..3 0\nreg extra 0..1 1\ninv bounded reg_bound n <= 3\n")
    initial = run(["live", "init", checkpoint, schema], "live-init")
    before = checkpoint.read_bytes()
    assert before[:4] == b"ULIV" and json.loads(initial.stdout)["epoch"] == 0
    inspected = run(["live", "inspect", checkpoint], "live-inspect")
    assert initial.stdout == inspected.stdout and checkpoint.read_bytes() == before
    swapped = run(["live", "swap", checkpoint, newer], "live-compatible-swap")
    assert json.loads(swapped.stdout)["epoch"] == 1 and checkpoint.read_bytes() != before
    restored = run(["live", "rollback", checkpoint], "live-rollback")
    assert restored.stdout == initial.stdout and checkpoint.read_bytes() == before
    run(["live", "rollback", checkpoint], "live-no-previous-epoch", 1)
    run(["live", "init", checkpoint, schema], "live-init-no-clobber", 1)
    assert checkpoint.read_bytes() == before
    removed = h.output / "drop-reg.ultra"
    removed.write_text("state Counter\nreg other 0..2 0\n")
    run(["live", "swap", checkpoint, removed], "live-reject-dropped-register", 1)
    run(["live", "swap", checkpoint, invalid], "live-reject-initial-model-violation", 1)
    assert checkpoint.read_bytes() == before
    # Independently seed a bounds-valid noninitial value through existing std/live
    # producer CLI; native swap must check actual migrated invariant values too.
    result = h.run([compiler, "live", "set", checkpoint, "n", "1"], "fixture-producer-set-current-register")
    assert result.returncode == 0, result
    current = checkpoint.read_bytes()
    restricted = h.output / "initial-safe-current-unsafe.ultra"
    restricted.write_text("state Counter\nreg n 0..2 0\ninv zero reg_bound n <= 0\n")
    run(["live", "swap", checkpoint, restricted], "live-reject-migrated-current-invariant", 1)
    assert checkpoint.read_bytes() == current
    unsupported = h.output / "table-schema.ultra"
    unsupported.write_text("state Tables\ntbl Item cap 2 (value)\ninv cap count_bound tbl Item <= 2\n")
    nonscalar = run(["live", "init", h.output / "must-not-exist.uliv", unsupported], "live-reject-nonscalar-schema", 1)
    assert b"only scalar-register ULIV schemas are supported" in nonscalar.stderr
    assert not (h.output / "must-not-exist.uliv").exists()
    for argv in (["live"], ["live", "unknown"], ["live", "inspect"], ["live", "inspect", checkpoint, "extra"]):
        run(argv, "live-usage-" + "-".join(map(str, argv[1:])), 2)
    corrupt.write_bytes(b"ULIVgarbage")
    run(["live", "inspect", corrupt], "live-reject-invalid-checkpoint", 1)
    host_dispatch = verify_host_dispatch(h, candidate, compiler, args.linux_probe_image)
    # Last fault intentionally retains diagnostic residue; no pathname cleanup retry.
    result = run(["run", "--bench", "2", quiet], "bench-denied-execution-close-only", 1, allow_run_executables=False)
    record = json.loads(result.stdout.splitlines()[-1])
    assert record["phase"] == 3 and record["status"] < 0 and record["cleanup_policy"] == record["cleanup_status"] == 1
    assert list(h.temp_parent.iterdir())
    assert h.source_digest() == h.provenance["sources_sha256"]
    result = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": args.candidate_stage,
              "compiler_sha256": sha256(compiler), "compiler_stage": args.compiler_stage,
              "targets": {target: {"binary_sha256": hashlib.sha256(data).hexdigest(),
                                    "native_emitter_bytes_equal": True, "UPUL_roundtrip": True} for target, data in outputs.items()},
              "foreign_target_execution_claimed": False, "performance_comparison_claimed": False,
              "host_dispatch": host_dispatch,
              "checkpoint_is_PID_socket_live_service": False, "checkpoint_crash_atomic_or_durable": False,
              "intentional_denied_exec_residue": [str(p) for p in h.temp_parent.iterdir()],
              "observations": observations, "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps({k: v for k, v in result.items() if k != "observations"}))


if __name__ == "__main__":
    main()
