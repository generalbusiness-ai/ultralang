#!/usr/bin/env python3
"""Executable Linux boundary contracts and an isolated pinned-seed smoke slice.

No stage/package/seed implementation lives here: the existing core supplies seed
validation and fixture gates. Full current-source bootstrap awaits its portable hook.
"""
from __future__ import annotations

import argparse
import ctypes
import errno
import hashlib
import importlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import bootstrap_linux as linux

ROOT = Path(__file__).resolve().parent.parent
IMAGE = "python@sha256:5b5fe805d367f8f5a359ded6ab2652b7f9a206453ee6ee789c0045ba6ec15016"
CORE_FILES = ("scripts/bootstrap.py", "scripts/bootstrap_targets.py", "scripts/build-release-artifacts.py",
              "scripts/fetch-ultrac-seed.py", "scripts/selfhost-verify.sh", "bootstrap/seed.json")
TOOL_NAME = re.compile(r"(?:rustc|cargo|rust-lld|cc|c\+\+|gcc|g\+\+|clang|clang\+\+|ld|ld\.lld|lld|as|ar|"
                       r"ranlib|cc1|cc1plus|nasm|objcopy|objdump|strip|nm)(?:-[0-9.]+)?$")


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class PolicyContracts(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.raw = {"schema_version": 2, "target": "linux-arm64",
                    "execute": [str(self.root)], "read": [str(self.root)], "unreadable_roots": []}

    def test_policy_roundtrip(self):
        self.assertEqual(linux.Policy.parse(self.raw).json(), self.raw)

    def test_root_relative_duplicate_and_missing_grants_fail(self):
        for values in (["/"], ["relative"], [str(self.root), str(self.root)], [str(self.root / "missing")]):
            with self.subTest(values=values), self.assertRaises((ValueError, OSError)):
                linux.Policy.parse(dict(self.raw, execute=values))

    def test_schema_and_foreign_architecture_fail(self):
        for changed in ({"schema_version": True}, {"target": "linux-x86_64"}, {"network": False}):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                linux.Policy.parse(dict(self.raw, **changed))

    def test_unreadable_root_cannot_have_readable_ancestor(self):
        child = self.root / "old-source"
        child.mkdir()
        with self.assertRaisesRegex(ValueError, "read grant exposes"):
            linux.Policy.parse(dict(self.raw, unreadable_roots=[str(child)]))

    def test_read_grants_are_explicit_and_exclude_denied_subtrees(self):
        source, excluded, allowed = (self.root / p for p in ("source", "source/old", "source/current"))
        excluded.mkdir(parents=True)
        allowed.mkdir()
        self.assertEqual(linux.readable_subtrees((source,), (excluded,)), [allowed])
        self.assertEqual(linux.readable_subtrees((source,), (source,)), [])

    def test_foreign_backend_is_rejected_before_any_kernel_call(self):
        with self.assertRaises(linux.BoundaryUnavailable):
            linux.LinuxBackend("linux-x86_64")

    def test_unsupported_kernel_fails_closed(self):
        status = "CapEff:\t0000000000000000\nNoNewPrivs:\t1\nSeccomp:\t2\n"
        with patch.object(linux.platform, "system", return_value="Linux"), \
             patch.object(linux.platform, "machine", return_value="aarch64"), \
             patch.object(linux.os, "geteuid", return_value=65534), \
             patch.object(linux.Path, "read_text", return_value=status), \
             patch.object(linux, "libc") as library:
            library.return_value.syscall.return_value = -1
            with self.assertRaises(linux.BoundaryUnavailable):
                linux.LinuxBackend("linux-arm64")

    def test_old_broad_read_policy_schema_fails_closed(self):
        with self.assertRaisesRegex(ValueError, "unsupported Linux policy schema"):
            linux.Policy.parse(dict(self.raw, schema_version=1))

    def test_kernel_structure_layout(self):
        self.assertEqual(ctypes.sizeof(linux.PathBeneath), 12)
        self.assertEqual(ctypes.sizeof(linux.SockFilter), 8)
        self.assertEqual(linux.NETWORK_SYSCALLS[-3:], (425, 426, 427))


def tool_inventory() -> dict:
    roots = [Path(p).resolve() for p in ("/usr", "/opt", "/bin", "/sbin", "/lib", "/lib64")
             if Path(p).exists()]
    matches = set()
    errors = []
    for root in dict.fromkeys(roots):
        for directory, _, files in os.walk(root, onerror=lambda error: errors.append(str(error))):
            for name in files:
                path = Path(directory) / name
                if TOOL_NAME.fullmatch(name) and os.access(path, os.X_OK):
                    matches.add(str(path))
    if errors or matches:
        raise RuntimeError(f"toolchain inventory incomplete or nonempty: {errors}, {sorted(matches)}")
    status = Path("/var/lib/dpkg/status")
    return {"scanned_roots": sorted(str(p) for p in set(roots)), "executable_toolchain_matches": [],
            "scan_errors": [], "dpkg_status_sha256": sha(status) if status.is_file() else None,
            "claim": "physical executable tool absence in listed image roots; distinct from kernel exec denial"}


def raw_probe(policy: Path, forbidden: Path, old_source: Path | None = None) -> dict:
    argv = [sys.executable, "-B", linux.__file__, "_probe", str(policy), str(forbidden)]
    if old_source is not None:
        argv.append(str(old_source))
    result = subprocess.run(argv, capture_output=True, timeout=30)
    if result.returncode:
        raise RuntimeError(f"kernel calibration worker failed: {result.returncode}: {result.stderr!r}")
    return json.loads(result.stdout)


def inside(args) -> None:
    work, source, core = Path("/work"), Path("/source"), Path("/core")
    report = {"schema_version": 1,
              "slice": "linux-arm64-current-source-bootstrap" if args.full_bootstrap else "linux-arm64-seed-smoke",
              "success": False,
              "full_bootstrap_completed": False, "foreign_execution_verified": False, "calls": []}
    runner = None
    try:
        report["environment"] = linux.availability()
        if report["environment"]["outer_seccomp"] != "2":
            raise RuntimeError("default outer Docker seccomp missing")
        report["physical_tools"] = tool_inventory()
        mounts = {fields[4]: fields[5] for line in Path("/proc/self/mountinfo").read_text().splitlines()
                  if (fields := line.split())[4] in ("/", "/source", "/core", "/seed")}
        if set(mounts) != {"/", "/source", "/core", "/seed"} or any("ro" not in v.split(",") for v in mounts.values()):
            raise RuntimeError(f"required readonly mounts missing: {mounts}")
        report["readonly_mounts"] = mounts
        report["input_provenance"] = json.loads(Path("/input-provenance.json").read_text())
        if linux.network_probe() != 0:
            raise RuntimeError("socket calibration already fails before inner seccomp")
        report["controller"] = {"python": platform.python_version(), "image": IMAGE,
                                "python_outside_compiler_policy": True,
                                "source_scripts_sha256": {str(p.relative_to(source)): sha(p)
                                    for p in (source / "scripts/bootstrap_linux.py", Path(__file__))},
                                "core_files_sha256": {p: sha(core / p) for p in CORE_FILES}}
        output, stages, probes = (work / name for name in ("output", "stages", "probes"))
        for directory in (output, stages, probes):
            directory.mkdir()
        forbidden = probes / "harmless-ELF-exec-probe"
        shutil.copyfile("/bin/true", forbidden)
        forbidden.chmod(0o555)
        if forbidden.read_bytes()[:4] != b"\x7fELF":
            raise RuntimeError("calibration must use a real ELF, not a script/PATH stub")
        baseline = subprocess.run([str(forbidden)], capture_output=True, timeout=10)
        if baseline.returncode != 0:
            raise RuntimeError("calibration ELF does not execute before confinement")
        # Controller imports are outside confinement. Shared core is the sole
        # logging/CommandFailure/runner implementation for the real Linux backend.
        sys.path.insert(0, str(core / "scripts"))
        bootstrap = importlib.import_module("bootstrap")
        policy = work / "compiler-policy.json"
        backend = linux.LinuxBackend("linux-arm64")
        backend.write_policy(policy, seed=Path("/seed/ultrac"), output=output, stages=stages)
        runner = bootstrap.Sandbox(policy, backend=backend)
        report["backend_probe"] = backend.probe(runner)
        # Deliberately unsafe NEGATIVE fixture, never used for compilation. Keep
        # ELF/Python images present and readable, and require the mandatory core
        # probe to reject the loader route before it can report isolation success.
        unsafe = linux.Policy.load(policy).json()
        unsafe["read"] += [str(Path(sys.executable).resolve()), "/usr/local/lib"]
        unsafe_policy = work / "unsafe-readable-Python-policy.json"
        unsafe_policy.write_text(json.dumps(unsafe, indent=2) + "\n")
        unsafe_runner = bootstrap.Sandbox(unsafe_policy, backend=backend)
        try:
            backend.probe(unsafe_runner)
        except bootstrap.CommandFailure as error:
            if (error.returncode != 1 or b"LOADER_PYTHON_SENTINEL" not in error.result.stdout
                    or unsafe_runner.calls[-1]["label"] != "inherited-loader-Python-denial"):
                raise RuntimeError("unsafe profile was rejected for an unrelated reason") from error
            report["unsafe_profile_calibration"] = {"rejected_before_bootstrap": True,
                "actual_Python_loader_executed_harmless_sentinel": True,
                "expected_guard_exit": 1, "calls": unsafe_runner.calls,
                "policy": str(unsafe_policy), "never_used_for_compiler_stages": True}
        else:
            raise RuntimeError("mandatory backend probe falsely accepted a Python-readable loader profile")
        try:
            runner.run([str(forbidden)], label="absolute-ELF-denied")
        except bootstrap.CommandFailure as error:
            if error.returncode != 126 or b"errno=13" not in error.result.stderr:
                raise RuntimeError("direct ELF failure was not kernel EACCES") from error
        else:
            raise RuntimeError("forbidden absolute ELF executed")
        shell = str(Path("/bin/sh").resolve())
        try:
            runner.run([shell, "-c", 'exec "$1"', "probe", str(forbidden)], label="shell-descendant-denied")
        except bootstrap.CommandFailure as error:
            if error.returncode != 126 or b"Permission denied" not in error.result.stderr:
                raise RuntimeError("allowed shell did not inherit EACCES") from error
        else:
            raise RuntimeError("allowed shell escaped execution policy")
        facts = raw_probe(policy, forbidden)
        if (facts["network_errno"], facts["descendant_network_errno"], facts["descendant_exec_errno"]) != (1, 1, 13):
            raise RuntimeError(f"incorrect kernel denial calibration: {facts}")
        generated = output / "allowed-generated-ELF"
        shutil.copyfile("/bin/true", generated)
        generated.chmod(0o755)
        runner.run([shell, "-c", 'exec "$1"', "probe", str(generated)], label="allowed-child-positive")
        # The installed profile must deny old source CONTENTS, not just change cwd.
        installed_policy = work / "installed-read-policy.json"
        backend.write_policy(installed_policy, seed=Path("/seed/ultrac"), output=output,
                             stages=stages, unreadable_roots=(source,))
        old_source = source / "lib/std/math.ultra"
        if not old_source.read_bytes():
            raise RuntimeError("old source read calibration lacks real contents")
        installed_probe = raw_probe(installed_policy, forbidden, old_source)
        if installed_probe["old_source_read_errno"] != errno.EACCES:
            raise RuntimeError("installed read policy still exposes old source")
        report["calibration"] = {"present_ELF_sha256": sha(forbidden), "unrestricted_exit": 0,
                                 "direct_exec_errno": 13, "shell_descendant_exit": 126,
                                 "kernel": facts, "installed_old_source_probe": installed_probe,
                                 "generated_output_trust": "trusted compiler/repository may create executables in output/stages/private container tmpfs; not hostile-copy protection"}
        # Shared seed/fixture logic is reused unchanged, not reimplemented here.
        pin = bootstrap.read_seed(core / "bootstrap/seed.json", "linux-arm64")
        seed = bootstrap.verify_seed(Path("/seed/ultrac"), pin)
        report["seed"] = pin.__dict__
        report["seed_manifest"] = json.loads((core / "bootstrap/seed.json").read_text())
        fixture = output / "smoke.ultra"
        fixture.write_text(bootstrap.FIXTURE)
        spec, _ = runner.run([str(seed), "spec"], label="pinned-seed-spec")
        (work / "seed-spec.txt").write_bytes(spec.stdout)
        bootstrap.check_fixture(runner, seed, fixture, source / "lib", output / "smoke", source)
        inherited = output / "inherited-policy.ultra"
        inherited.write_text('''io child_policy () -> i64
  rc = proc_exec "/bin/sh -c 'exec /work/probes/harmless-ELF-exec-probe'"
  if rc != 126
    return 71
  end
  py = proc_exec "/bin/sh -c 'exec /usr/local/bin/python3 --version'"
  if py != 126
    return 72
  end
  lelf = proc_exec "/bin/sh -c 'exec /lib/ld-linux-aarch64.so.1 /work/probes/harmless-ELF-exec-probe'"
  if lelf != 127
    return 74
  end
  lpy = proc_exec "/bin/sh -c 'exec /lib/ld-linux-aarch64.so.1 /usr/local/bin/python3 --version'"
  if lpy != 127
    return 75
  end
  fd = tcp_listen 0
  if fd >= 0
    tcp_close fd
    return 73
  end
  return 0
end
io main ()
  rc = child_policy
  if rc != 0
    exit rc
  end
  io_write 1 "inherited policy OK\\n"
  exit 0
end
test emitted_child_inherits_exec_and_network_policy
  assert_eq (child_policy) 0
end
''')
        for command in ("test", "run"):
            child, _ = runner.run([seed, command, "--native", inherited], cwd=source,
                                  label=f"emitted-{command}-descendant-policy")
            marker = b"1/1 tests passed" if command == "test" else b"inherited policy OK\n"
            if marker not in child.stdout:
                raise RuntimeError("emitted native descendant proof missing")
        report["generated_descendant"] = {"fixture_sha256": sha(inherited),
            "absolute_exec_shell_status": 126, "python_exec_shell_status": 126,
            "loader_ELF_shell_status": 127, "loader_Python_shell_status": 127,
            "native_tcp_listen_result": -1, "raw_socket_errno_calibrated_separately": errno.EPERM}
        # Backend MUST return nonzero buffers/status; shared core owns failure exceptions.
        result, _ = backend.execute(policy, [shell, "-c", "printf '\\377'; printf '\\376' >&2; exit 23"],
                                    cwd=source, env={"PATH": ""})
        if (result.stdout, result.stderr, result.returncode) != (b"\xff", b"\xfe", 23):
            raise RuntimeError("backend changed nonzero raw buffers/status")
        result, _ = backend.execute(policy, [shell, "-c", "printf 'Linux enforcement unavailable:' >&2; exit 125"],
                                    cwd=source, env={"PATH": ""})
        if result.returncode != 125 or result.stderr != b"Linux enforcement unavailable:":
            raise RuntimeError("backend confused target exit 125 with policy setup failure")
        python_exec, _ = backend.execute(policy, [sys.executable, "-V"], cwd=source, env={"PATH": ""})
        if python_exec.returncode != 126 or b"errno=13" not in python_exec.stderr:
            raise RuntimeError("compiler policy unexpectedly permits a Python interpreter")
        loader = str(Path("/lib/ld-linux-aarch64.so.1").resolve())
        readable_control = source / "readable-code-control/harmless-ELF"
        direct_control, _ = backend.execute(policy, [str(readable_control)], cwd=source, env={"PATH": ""})
        interpreted_control, _ = backend.execute(policy, [loader, str(readable_control)], cwd=source, env={"PATH": ""})
        if direct_control.returncode != 126 or b"errno=13" not in direct_control.stderr or interpreted_control.returncode:
            raise RuntimeError("trusted readable-root ELF scope control changed")
        report["readable_ELF_scope_control"] = {"path": str(readable_control), "sha256": sha(readable_control),
            "direct_exec_errno": errno.EACCES, "loader_interpretation_exit": 0,
            "trusted_input_material": True, "generic_code_execution_isolation": False,
            "meaning": "readable trusted compiler-input ELFs can be interpreted despite EXEC denial"}
        positive_loader, _ = backend.execute(policy, [loader, str(generated)], cwd=source, env={"PATH": ""})
        if positive_loader.returncode:
            raise RuntimeError("allowed loader cannot execute a permitted generated ELF")
        python_baseline = subprocess.run([loader, sys.executable, "-c", "print('LOADER_PYTHON_SENTINEL')"],
                                         capture_output=True, timeout=10)
        if python_baseline.returncode or python_baseline.stdout != b"LOADER_PYTHON_SENTINEL\n":
            raise RuntimeError("loader/Python positive calibration failed before confinement")
        python_loader, _ = backend.execute(policy, [loader, sys.executable, "-V"], cwd=source, env={"PATH": ""})
        if python_loader.returncode == 0 or b"Permission denied" not in python_loader.stderr:
            raise RuntimeError("allowed ELF loader can still load the forbidden Python interpreter")
        shell_loader, _ = backend.execute(policy, [shell, "-c", 'exec "$1" "$2" -c "print(12345)"',
                                                  "loader-child", loader, sys.executable],
                                          cwd=source, env={"PATH": ""})
        if shell_loader.returncode == 0 or b"Permission denied" not in shell_loader.stderr or shell_loader.stdout:
            raise RuntimeError("allowed shell/loader descendant reached forbidden Python")
        python_read = raw_probe(policy, forbidden, Path(sys.executable))
        if python_read["old_source_read_errno"] != errno.EACCES:
            raise RuntimeError("actual Python tool image remains readable")
        report["loader_calibration"] = {"actual_Python_image_read_errno": errno.EACCES,
            "generic_code_execution_isolation": False, "positive_generated_ELF_exit": 0,
            "positive_unconfined_Python_exit": 0, "confined_Python_exit": python_loader.returncode,
            "confined_shell_loader_Python_exit": shell_loader.returncode,
            "negative_stderr": python_loader.stderr.decode("utf-8", "replace")}
        report["policy"] = {"path": str(policy), "sha256": sha(policy), "contents": json.loads(policy.read_text())}
        report["gates"] = ["physical-tool-absence", "mandatory-unsafe-Python-profile-rejected",
                            "present-ELF-exec-EACCES", "shell-descendant-EACCES",
                            "network-and-fork-descendant-EPERM", "generated-child-positive",
                            "installed-profile-old-source-EACCES", "pinned-seed-verified",
                            "seed-spec", "native-compile-run-check-test", "emitted-native-descendant-policy",
                            "compiler-python-exec-EACCES", "explicit-ELF-loader-denied", "trusted-readable-ELF-scope-control",
                            "raw-failure-bytes-status", "target-125-not-setup-failure"]
        report["shared_dependency"] = "bcf791ff271465433f73ac5d6bfbaf35cda76924"
        if args.full_bootstrap:
            command = [sys.executable, "-B", str(core / "scripts/bootstrap.py"), "build",
                       "--manifest", str(core / "bootstrap/seed.json"), "--seed", str(seed),
                       "--source-root", str(source), "--out", str(work / "current-source")]
            completed = subprocess.run(command, cwd=source, capture_output=True, timeout=240)
            (work / "bootstrap.stdout").write_bytes(completed.stdout)
            (work / "bootstrap.stderr").write_bytes(completed.stderr)
            full_report = work / "current-source/report.json"
            report["full_bootstrap"] = {"argv": command, "returncode": completed.returncode,
                                        "report": str(full_report), "success": False}
            if full_report.is_file():
                full = json.loads(full_report.read_text())
                report["full_bootstrap"].update({"gates": full.get("gates"), "error": full.get("error")})
            if completed.returncode:
                raise RuntimeError(f"shared Linux pipeline failed: {completed.stderr.decode('utf-8', 'replace')}")
            full = json.loads(full_report.read_text())
            if (not full["success"] or full["host"] != "linux-arm64" or full["gate_count"] != 9
                    or full["bootstrap"]["declared_bridge_count"] != 1
                    or not full["bootstrap"]["host_s2_eq_s3"]
                    or not full["installed_seed_regeneration"]["success"]
                    or not full["installed_seed_regeneration"]["checkout_read_denied"]):
                raise RuntimeError("shared pipeline success contract incomplete")
            report["full_bootstrap"]["success"] = True
            report["full_bootstrap_completed"] = True
        report["success"] = True
    except Exception as error:
        report["error"] = str(error)
        raise
    finally:
        if runner is not None:
            report["calls"] = runner.calls
        (work / "smoke-report.json").write_text(json.dumps(report, indent=2) + "\n")


def git_context(root: Path) -> dict:
    def git(*argv):
        return subprocess.check_output(["git", "-C", str(root), *argv], text=True).strip()
    return {"head": git("rev-parse", "HEAD"), "status": git("status", "--porcelain")}


def docker_smoke(args) -> None:
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    source, core = out / "source", out / "core"
    source.mkdir()
    context = {"source": git_context(ROOT), "core": git_context(args.core_root), "image": IMAGE,
               "core_snapshot": {}, "source_snapshot": {}}
    # Explicit source snapshot excludes .git, build caches and any host executables.
    for tree in ("examples", "lib"):
        shutil.copytree(ROOT / tree, source / tree)
    (source / "scripts").mkdir()
    for name in ("bootstrap_linux.py", "test_bootstrap_linux.py"):
        shutil.copyfile(ROOT / "scripts" / name, source / "scripts" / name)
    for relative in CORE_FILES:
        destination = core / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(args.core_root / relative, destination)
        context["core_snapshot"][relative] = sha(destination)
    # The leaf is installed beside the frozen core for its factory and every new
    # --runner Python process. It is a separate, hashed input, not another pipeline.
    leaf = core / "scripts/bootstrap_linux.py"
    shutil.copyfile(ROOT / "scripts/bootstrap_linux.py", leaf)
    context["linux_backend_snapshot"] = {"path": "scripts/bootstrap_linux.py", "sha256": sha(leaf)}
    context["source_variant"] = {"kind": "unchanged"}
    if args.source_marker:
        main = source / "examples/ultrac/main.ultra"
        before = sha(main)
        text = main.read_text()
        marker = "io main ()\n"
        if text.count(marker) != 1:
            raise RuntimeError("shared changed-source compiler entry fixture changed")
        # Same controlled mutation as shared test_bootstrap.integration; stage
        # orchestration itself remains exclusively bootstrap.py.
        main.write_text(text.replace(marker, "io bootstrap_candidate_marker ()\n  return 12012\nend\n\n" + marker))
        context["source_variant"] = {"kind": "shared-compiler-marker-fixture", "path": "examples/ultrac/main.ultra",
                                      "original_sha256": before, "changed_sha256": sha(main)}
    context["core_file_modes"] = {p: oct((core / p).stat().st_mode & 0o777) for p in CORE_FILES}
    # A distinct POSITIVE scope control, not the forbidden negative moved into an
    # allowlisted root. Its bytes are staged from the same pinned runtime image.
    control_command = ["docker", "run", "--rm", "--platform", "linux/arm64", "--network", "none", "--read-only",
                       "--user", "65534:65534", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
                       "--entrypoint", "/usr/local/bin/python3", IMAGE, "-B", "-c",
                       "import sys;from pathlib import Path;sys.stdout.buffer.write(Path('/bin/true').read_bytes())"]
    control_bytes = subprocess.run(control_command, capture_output=True, check=True, timeout=30).stdout
    control = source / "readable-code-control/harmless-ELF"
    control.parent.mkdir()
    control.write_bytes(control_bytes)
    control.chmod(0o555)
    context["trusted_readable_ELF_control"] = {"path": str(control.relative_to(source)), "sha256": sha(control),
                                              "stage_argv": control_command}
    context["source_snapshot"] = {str(p.relative_to(source)): sha(p)
                                  for p in sorted(source.rglob("*")) if p.is_file()}
    (out / "input-provenance.json").write_text(json.dumps(context, indent=2) + "\n")
    seed_dir = out / "seed"
    seed_dir.mkdir()
    # Network phase uses the existing pin validator/fetcher, never final compiler retrieval.
    fetch = subprocess.run([sys.executable, "-B", str(core / "scripts/fetch-ultrac-seed.py"),
                            "--target", "linux-arm64", "--dest", str(seed_dir / "ultrac")],
                           capture_output=True)
    (out / "fetch-phase.json").write_text(json.dumps({"returncode": fetch.returncode,
        "stdout": fetch.stdout.decode("utf-8", "replace"), "stderr": fetch.stderr.decode("utf-8", "replace")}, indent=2) + "\n")
    if fetch.returncode:
        raise RuntimeError(f"pinned seed fetch failed: {fetch.stderr!r}")
    work = out / "work"
    work.mkdir(mode=0o777)
    work.chmod(0o777)
    command = ["docker", "run", "--rm", "--platform", "linux/arm64", "--network", "none", "--read-only",
               "--user", "65534:65534", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
               "--pids-limit", "128", "--cpus", "4", "--memory", "2g",
               "--tmpfs", "/tmp:rw,exec,nosuid,nodev,size=256m,mode=1777"]
    for host, guest, readonly in ((source, "/source", True), (core, "/core", True),
                                  (seed_dir, "/seed", True), (work, "/work", False),
                                  (out / "input-provenance.json", "/input-provenance.json", True)):
        command += ["--mount", f"type=bind,source={host},target={guest}" + (",readonly" if readonly else "")]
    command += ["--entrypoint", "/usr/local/bin/python3", IMAGE, "-B",
                "/source/scripts/test_bootstrap_linux.py", "--inside"]
    if args.docker_integration:
        command.append("--full-bootstrap")
    (out / "container-argv.json").write_text(json.dumps(command, indent=2) + "\n")
    result = subprocess.run(command, capture_output=True, timeout=300)
    (out / "container.stdout").write_bytes(result.stdout)
    (out / "container.stderr").write_bytes(result.stderr)
    if result.returncode:
        raise RuntimeError(f"Linux smoke failed ({result.returncode}): {result.stderr.decode('utf-8', 'replace')}")
    print(json.dumps({"success": True, "report": str(work / "smoke-report.json"),
                      "full_bootstrap_completed": args.docker_integration}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inside", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--docker-smoke", action="store_true")
    mode.add_argument("--docker-integration", action="store_true")
    parser.add_argument("--full-bootstrap", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--source-marker", action="store_true", help="stage the shared changed-compiler regression fixture")
    parser.add_argument("--core-root", type=Path)
    parser.add_argument("--out", type=Path)
    args, remaining = parser.parse_known_args()
    if args.inside:
        inside(args)
    elif args.docker_smoke or args.docker_integration:
        if args.core_root is None or args.out is None:
            parser.error("Docker proof requires --core-root and new --out")
        docker_smoke(args)
    else:
        unittest.main(argv=[sys.argv[0], *remaining])


if __name__ == "__main__":
    main()
