"""Shared-host dispatch evidence; Linux Docker subjects are a separate HOST tier.

No Docker/compiler/tool execution is ever delegated to the native producer. Cross
builds use the confined native CLI. Linux runtime112..116 may still be unsupported
on this branch: record that limitation, never turn it into full runtime acceptance.
"""
import base64
import hashlib
import json
import shutil
import struct
import subprocess
import time
from pathlib import Path

from native_harness import sha256


def verify_host_dispatch(h, candidate, compiler, linux_image=None):
    repo = h.repo
    source = repo / "tests/native_cli/fixtures/host_dispatch_probe.ultra"
    quiet = h.output / "host-quiet.ultra"
    quiet.write_text("io main ()\n  return 0\nend\n")
    test = h.output / "host-test.ultra"
    test.write_text("io main ()\n  return 0\nend\ntest selected\n  return 17\nend\n")
    metadata = h.output / "host-metadata.ultra"
    metadata.write_text("io probe ()\n  return native_image_target\nend\nio main ()\n  return probe\nend\n")
    probe = h.output / "host-probe-macos-arm64"
    h.build(source, probe, "host-probe-current-compiler", compiler)
    result = h.run([probe], "host-probe-native-macos-empty-env")
    assert (result.returncode, result.stderr) == (0, b""), result
    info = json.loads(result.stdout)
    assert info == {"target": 0, "default_build": 0, "name": "macos-arm64", "temp_parent": "/private/tmp"}
    vm = h.run([probe, "vm", metadata], "host-opcode-VM-explicit-unsupported")
    assert (vm.returncode, vm.stdout, vm.stderr) == (0, b"-1\n", b""), vm
    shadow = h.output / "host-local-shadow.ultra"
    shadow.write_text("io main ()\n  native_image_target = 23\n  return native_image_target\nend\n")
    local = h.output / "host-local-shadow"
    h.build(shadow, local, "host-opcode-preserves-local-name", compiler)
    result = h.run([local], "host-opcode-local-value-not-metadata")
    assert result.returncode == 23 and not result.stdout and not result.stderr
    function = h.output / "host-function-shadow.ultra"
    function.write_text("io native_image_target ()\n  return 19\nend\nio main ()\n  return native_image_target\nend\n")
    own = h.output / "host-function-shadow"
    h.build(function, own, "host-opcode-preserves-defined-function", compiler)
    result = h.run([own], "host-opcode-defined-function-not-metadata")
    assert result.returncode == 19 and not result.stdout and not result.stderr
    pure = h.output / "host-opcode-pure.ultra"
    pure.write_text("fn bad () -> i64\n  native_image_target\n")
    result = h.run([compiler, "build", "--native", pure, "-o", h.output / "must-not-emit-host-pure"],
                   "host-opcode-is-not-a-pure-function-operation")
    assert result.returncode == 1 and not (h.output / "must-not-emit-host-pure").exists()

    def format_image(data, machine):
        assert data[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", data, 18)[0] == machine

    linux = {}
    for target, code, machine in (("linux-arm64", 3, 183), ("linux-x86_64", 4, 62)):
        cli = h.output / ("host-cli-" + target)
        cross_probe = h.output / ("host-probe-" + target)
        for entry, output, label in ((repo / "examples/ultra", cli, "CLI"), (source, cross_probe, "probe")):
            result = h.run([candidate, "build", entry, "--lib-dir", repo / "lib", "--target", target, "-o", output],
                           "cross-compile-current-" + label + "-" + target, timeout=180)
            assert (result.returncode, result.stdout, result.stderr) == (0, b"", b""), result
            format_image(output.read_bytes(), machine)
        linux[target] = {"target_id": code, "machine": machine, "cli_sha256": sha256(cli),
                         "probe_sha256": sha256(cross_probe), "cross_compile_passed": True,
                         "host_execution_performed": False, "full_process_runtime_verified": False}
    if linux_image is None:
        return {"macos": info, "linux": linux, "linux_execution_tier": "not requested; no foreign execution claim"}

    docker = shutil.which("docker")
    assert docker, "explicit Linux execution requested but docker is unavailable"
    image_id = subprocess.check_output([docker, "image", "inspect", "--format", "{{.Id}}", linux_image], text=True).strip()
    assert image_id.startswith("sha256:")
    image_platform = subprocess.check_output([docker, "image", "inspect", "--format", "{{.Os}}/{{.Architecture}}", image_id], text=True).strip()
    engine = json.loads(subprocess.check_output([docker, "version", "--format", "{{json .Server}}"], text=True))
    host_records = h.output / "host-commands.jsonl"

    def host(executable, argv, name):
        # No shell, network, Rust or compiler. Docker is trusted HOST orchestration,
        # not a confined producer subject. The subject itself gets empty PATH/env.
        command = [docker, "run", "--rm", "--platform", image_platform, "--network", "none", "--read-only", "--tmpfs", "/tmp:rw,exec,mode=1777", "--mount",
                   f"type=bind,source={h.output},target={h.output}", image_id,
                   "/usr/bin/env", "-i", "PATH=", str(executable), *map(str, argv)]
        before = sha256(executable)
        started = time.time_ns()
        result = subprocess.run(command, capture_output=True, timeout=180)
        assert sha256(executable) == before
        row = {"tier": "host-Linux-dispatch-subject-NOT-bootstrap", "name": name, "argv": command,
               "executable_sha256": before, "container_image_id": image_id, "docker_server": engine,
               "subject_environment": {"PATH": ""}, "native_producer_exec_denial_claimed": False,
               "host_tools_permitted": True, "started_ns": started, "ended_ns": time.time_ns(),
               "returncode": result.returncode, "stdout_base64": base64.b64encode(result.stdout).decode(),
               "stderr_base64": base64.b64encode(result.stderr).decode()}
        with host_records.open("a") as stream:
            stream.write(json.dumps(row) + "\n")
        return result

    for target, observation in linux.items():
        cli, cross_probe = h.output / ("host-cli-" + target), h.output / ("host-probe-" + target)
        result = host(cross_probe, [], "real-" + target + "-host-selection")
        assert (result.returncode, result.stderr) == (0, b""), result
        info = json.loads(result.stdout)
        assert info == {"target": observation["target_id"], "default_build": observation["target_id"],
                        "name": target, "temp_parent": "/tmp"}, info
        # These are the ACTUAL shared production run/test emitter functions. Dump
        # their bytes as test data, execute via the host driver (not a CLI fallback).
        for mode, subject, expected in (("run", quiet, 0), ("test", test, 17)):
            result = host(cross_probe, [mode, subject], target + "-actual-" + mode + "-image")
            assert result.returncode == 0 and not result.stderr, result
            format_image(result.stdout, observation["machine"])
            emitted = h.output / (target + "-shared-" + mode + "-image")
            emitted.write_bytes(result.stdout)
            emitted.chmod(0o755)
            executed = host(emitted, [], target + "-execute-" + mode + "-image")
            assert (executed.returncode, executed.stdout, executed.stderr) == (expected, b"", b""), executed
        digest = host(cross_probe, ["digest", quiet], target + "-selected-image-digest")
        assert digest.returncode == 0 and not digest.stderr, digest
        benchmark = host(cli, ["run", "--bench", "0", quiet], target + "-actual-bench-zero")
        assert benchmark.returncode == 0 and not benchmark.stderr, benchmark
        config, summary = [json.loads(line) for line in benchmark.stdout.splitlines()]
        assert config["platform"] == target and config["image_blake3"] == digest.stdout.decode().strip()
        assert summary["iterations"] == 0
        default = h.output / (target + "-default-build")
        built = host(cli, ["build", quiet, "-o", default], target + "-actual-default-build")
        build_runtime = built.returncode == 0
        if build_runtime:
            format_image(default.read_bytes(), observation["machine"])
            executed = host(default, [], target + "-execute-actual-default-build")
            assert (executed.returncode, executed.stdout, executed.stderr) == (0, b"", b""), executed
        else:
            assert built.returncode == 1 and b"artifact creation failed: -4" in built.stderr, built
            assert not default.exists()
        process_runtime = True
        for argv in (["run", quiet], ["run", "--bench", "1", quiet], ["test", test]):
            # The test's explicit return17 is a genuine FAIL if runtime support exists.
            result = host(cli, argv, target + "-runtime-readiness-" + "-".join(map(str, argv[:2])))
            if b"temporary artifact creation failed: -4" in result.stderr:
                assert result.returncode == 1
                process_runtime = False
            else:
                assert result.returncode == (1 if argv[0] == "test" else 0), result
                if argv[0] == "test":
                    assert b"FAIL selected" in result.stdout
                elif "--bench" in argv:
                    config, sample, summary = [json.loads(line) for line in result.stdout.splitlines()]
                    assert config["platform"] == target and summary["iterations"] == 1
                    assert sample["phase"] == 3 and sample["status"] == sample["cleanup_status"] == 0
        observation.update(host_execution_performed=True, selected=info,
                           shared_run_and_test_images_executed=True, real_bench_zero_platform_and_digest_match=True,
                           default_build_writer_supported=build_runtime,
                           full_process_runtime_verified=process_runtime,
                           runtime_scope="unsupported112..116 remains explicit until parallel runtime patch is integrated"
                                         if not build_runtime or not process_runtime else "basic run/test/bench/default-build executed")
    return {"macos": {"target": 0, "name": "macos-arm64"}, "linux": linux,
            "linux_execution_tier": "host Docker/possible CPU emulation, NOT confined native bootstrap",
            "container_image_id": image_id, "docker_server": engine,
            "source_inputs": {str(source.relative_to(repo)): sha256(source)},
            "complete_portable_runtime_claimed": all(v["full_process_runtime_verified"] and
                                                     v["default_build_writer_supported"] for v in linux.values())}
