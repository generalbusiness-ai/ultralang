#!/usr/bin/env python3
"""Offline native bootstrap candidate. Python + macOS sandbox-exec, never Cargo/cc.

Fetch is deliberately a separate script. This is NOT the stable ultra CLI/release.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
from enum import Enum
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from typing import Protocol

sys.dont_write_bytecode = True
from bootstrap_targets import EXPECTED_TARGETS, TargetFormatError, parse_target

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "bootstrap/seed.json"
ABSENT_CAPABILITIES = ("/usr/bin/lipo", "/usr/bin/xcrun", "/usr/bin/codesign", "/usr/bin/arch")
FORBIDDEN = ("/usr/bin/cc", "/usr/bin/clang", "/usr/bin/gcc", "/usr/bin/c++", "/usr/bin/ld",
             "/usr/bin/as", "/usr/bin/ar", "/usr/bin/codesign", "/usr/bin/xcrun",
             "/opt/homebrew/bin/cargo", "/opt/homebrew/bin/rustc")


def release_helpers():
    spec = importlib.util.spec_from_file_location("release_helpers", ROOT / "scripts/build-release-artifacts.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class NativeHost(Enum):
    MACOS_ARM64 = "macos-arm64"
    LINUX_ARM64 = "linux-arm64"
    LINUX_X86_64 = "linux-x86_64"

    @classmethod
    def detect(cls):
        names = {("Darwin", "arm64"): cls.MACOS_ARM64, ("Linux", "aarch64"): cls.LINUX_ARM64,
                 ("Linux", "arm64"): cls.LINUX_ARM64, ("Linux", "x86_64"): cls.LINUX_X86_64}
        try:
            return names[(platform.system(), platform.machine())]
        except KeyError:
            raise RuntimeError(f"unsupported isolation/seed host: {platform.system()}/{platform.machine()}; "
                               "no PATH-only fallback") from None

    @property
    def compiler_filename(self) -> str:
        name = f"ultrac-{self.value}"
        if not any(target.filename == name for target in EXPECTED_TARGETS):
            raise RuntimeError(f"host target lacks a registered artifact: {self.value}")
        return name

    @property
    def build_flags(self) -> tuple[str, ...]:
        return ("--native", "--target", self.value)

    @property
    def native_flags(self) -> tuple[str, ...]:
        return {NativeHost.MACOS_ARM64: ("--os", "macos", "--arch", "arm64"),
                NativeHost.LINUX_ARM64: ("--os", "linux", "--arch", "arm64"),
                NativeHost.LINUX_X86_64: ("--os", "linux", "--arch", "x86_64")}[self]


def host_target() -> str:
    return NativeHost.detect().value


class IsolationBackend(Protocol):
    name: str
    target: str

    def write_policy(self, path: Path, *, seed: Path, output: Path, stages: Path,
                     unreadable_roots: tuple[Path, ...] = ()) -> None: ...

    def execute(self, policy: Path, argv: list[str], *, cwd: Path | None,
                env: dict[str, str]) -> tuple[subprocess.CompletedProcess[bytes], float]: ...

    def probe(self, runner: "Sandbox") -> dict: ...


def backend_for_host(host: NativeHost) -> IsolationBackend:
    if host == NativeHost.MACOS_ARM64:
        backend = MacOSBackend(host.value)
    else:
        try:
            from bootstrap_linux import LinuxBackend
        except ImportError as error:
            raise RuntimeError("Linux isolation adapter is not installed; no PATH-only fallback") from error
        backend = LinuxBackend(host.value)
    if backend.target != host.value:
        raise RuntimeError("isolation backend/host target mismatch")
    return backend


@dataclass(frozen=True)
class Seed:
    target: str
    filename: str
    url: str
    sha256: str
    size_bytes: int


def read_seed(manifest: Path, target: str) -> Seed:
    raw = json.loads(manifest.read_text())
    if not isinstance(raw, dict) or raw.get("schema_version") != 1:
        raise RuntimeError("invalid seed manifest schema")
    revision = raw.get("source_revision")
    if not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise RuntimeError("invalid seed source revision")
    version = raw.get("release")
    if not isinstance(version, str) or not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", version):
        raise RuntimeError("seed release must be an explicit version, not latest")
    entries = raw.get("artifacts", [])
    if not isinstance(entries, list) or any(not isinstance(a, dict) for a in entries):
        raise RuntimeError("invalid seed artifact list")
    targets = [a.get("target") for a in entries]
    if any(not isinstance(value, str) for value in targets):
        raise RuntimeError("invalid seed target name")
    if len(set(targets)) != len(targets):
        raise RuntimeError("duplicate seed target")
    matches = [a for a in entries if a.get("target") == target]
    if len(matches) != 1:
        raise RuntimeError(f"unsupported seed target: {target}")
    item = matches[0]
    if set(item) != {"target", "filename", "url", "sha256", "size_bytes"}:
        raise RuntimeError("invalid seed artifact fields")
    name = item.get("filename")
    sha256 = item.get("sha256")
    if not isinstance(name, str) or not isinstance(sha256, str):
        raise RuntimeError("invalid seed filename/checksum types")
    expected_url = f"https://github.com/leostera/ultralang/releases/download/{version}/{name}"
    if (not re.fullmatch(r"[a-zA-Z0-9_.-]+", name) or name in (".", "..")
            or item.get("url") != expected_url
            or not re.fullmatch(r"[0-9a-f]{64}", item.get("sha256", ""))
            or type(item.get("size_bytes")) is not int or item["size_bytes"] <= 0):
        raise RuntimeError("invalid pinned seed artifact")
    return Seed(**item)


def verify_seed(path: Path, seed: Seed) -> Path:
    if not path.is_file():
        raise RuntimeError(f"seed missing: {path}; run scripts/fetch-ultrac-seed.py separately")
    if path.stat().st_size != seed.size_bytes or digest(path) != seed.sha256:
        raise RuntimeError(f"seed integrity mismatch: {path}")
    if not os.access(path, os.X_OK):
        raise RuntimeError(f"seed is not executable: {path}")
    return path.resolve()


class CommandFailure(RuntimeError):
    def __init__(self, argv, label, result):
        self.result = result
        self.returncode = result.returncode if result.returncode >= 0 else 128 - result.returncode
        super().__init__(f"sandbox command failed ({label}, exit {result.returncode}): {argv!r}\n"
                         + result.stderr.decode("utf-8", "replace"))


class MacOSBackend:
    name = "macos-seatbelt"

    def __init__(self, target: str):
        if target != NativeHost.MACOS_ARM64.value or platform.system() != "Darwin" or not Path("/usr/bin/sandbox-exec").is_file():
            raise RuntimeError("bootstrap proof requires supported macOS sandbox-exec; no PATH-only fallback")
        self.target = target

    def write_policy(self, path: Path, *, seed: Path, output: Path, stages: Path,
                     unreadable_roots: tuple[Path, ...] = ()) -> None:
        write_policy(path, seed, output, stages, unreadable_roots=unreadable_roots)

    def execute(self, policy: Path, argv: list[str], *, cwd: Path | None,
                env: dict[str, str]) -> tuple[subprocess.CompletedProcess[bytes], float]:
        start = time.monotonic()
        result = subprocess.run(["/usr/bin/sandbox-exec", "-f", str(policy), *argv],
                                cwd=cwd, env=env, capture_output=True, timeout=180)
        return result, time.monotonic() - start

    def probe(self, runner: "Sandbox") -> dict:
        return prove_isolation(runner)


class Sandbox:
    """Shared argv/logging/result boundary; one backend owns enforcement, not exceptions."""
    def __init__(self, policy: Path, *, phase: str = "mandatory-no-toolchain",
                 backend: IsolationBackend | None = None):
        self.backend = backend if backend is not None else backend_for_host(NativeHost.detect())
        self.policy = policy.resolve()
        self.phase = phase
        self.calls = []

    def run(self, argv, *, cwd=None, env=None, label=""):
        argv = [str(a) for a in argv]
        if not argv:
            raise RuntimeError("isolation runner requires executable argv")
        environment = {"PATH": "", "_": argv[0]}
        context = {"argv": argv, "cwd": str(Path(cwd).resolve() if cwd is not None else Path.cwd().resolve()),
                   "label": label, "profile": self.phase, "backend": self.backend.name,
                   "environment": environment}
        try:
            result, elapsed = self.backend.execute(self.policy, argv, cwd=cwd, env=environment)
            if (not isinstance(result, subprocess.CompletedProcess) or type(result.returncode) is not int
                    or not isinstance(result.stdout, bytes) or not isinstance(result.stderr, bytes)
                    or not isinstance(elapsed, (int, float)) or not math.isfinite(elapsed) or elapsed < 0):
                raise RuntimeError("invalid isolation backend result (requires bytes and actual status)")
        except (OSError, RuntimeError, subprocess.SubprocessError) as error:
            self.calls.append(dict(context, enforcement_error=str(error)))
            raise
        self.calls.append(dict(context, returncode=result.returncode,
                               stdout=result.stdout.decode("utf-8", "replace"),
                               stderr=result.stderr.decode("utf-8", "replace")))
        if result.returncode:
            raise CommandFailure(argv, label, result)
        return result, elapsed


def write_policy(path: Path, seed: Path, output: Path, stages: Path, *,
                 unreadable_roots: tuple[Path, ...] = ()) -> None:
    # JSON string encoding is also a valid quoted Seatbelt string; never shell-evaluate paths.
    # macOS /bin/sh dispatches to /bin/bash via exec; both are needed for proc_exec.
    literals = [seed.resolve(), Path("/bin/sh").resolve(), Path("/bin/bash").resolve(),
                Path("/usr/bin/file").resolve()]
    rules = [f"(literal {json.dumps(str(p))})" for p in literals]
    rules += [f"(subpath {json.dumps(str(p.resolve()))})" for p in (output, stages)]
    # ultrac currently chooses these names internally, not via TMPDIR. Narrowly allow
    # its generated test/run executables, not arbitrary /tmp binaries or toolchains.
    rules.append('(regex #"^(/private)?/tmp/ultrac_(test|run)_[0-9]+$")')
    # Model a host without Apple developer-tool capabilities, consistently across
    # compilation/tests/programs. Existing optional oracle branches see absence;
    # they are explicitly reported as unexercised, never claimed as oracle coverage.
    unavailable = ' '.join(f'(literal {json.dumps(p)})' for p in ABSENT_CAPABILITIES)
    path.write_text('(version 1)\n(allow default)\n(deny network*)\n(deny process-exec)\n'
                    + '(allow process-exec ' + ' '.join(rules) + ')\n'
                    + '(deny file-read-metadata ' + unavailable + ')\n'
                    + ''.join(f'(deny file-read* (subpath {json.dumps(str(root.resolve()))}))\n'
                              for root in unreadable_roots))


def prove_isolation(sandbox: Sandbox) -> dict:
    # Shell is intentionally allowed for proc_exec; denial MUST survive that child.
    probes = list(FORBIDDEN) + list(ABSENT_CAPABILITIES)
    for directory in (Path.home() / ".cargo/bin", Path.home() / ".rustup/toolchains"):
        if directory.is_dir():
            probes.extend(str(p) for p in directory.rglob("*") if p.name in ("cargo", "rustc", "rust-lld") and p.is_file())
    checked = []
    for program in sorted(set(probes)):
        if not Path(program).is_file():
            continue
        result, _ = sandbox.run(["/bin/sh", "-c", '"$1" --version >/dev/null 2>&1; r=$?; [ "$r" = 126 ] || [ "$r" = 127 ]',
                                 "probe", program], label="deny-absolute-tool")
        checked.append(program)
    if not checked:
        raise RuntimeError("no installed absolute-path toolchain denial probe was exercised")
    for capability in ABSENT_CAPABILITIES:
        sandbox.run(["/bin/sh", "-c", 'if [ -e "$1" ]; then exit 1; fi', "probe", capability],
                    label="deny-capability-metadata")
    # Python itself is NOT allowed inside the compiler sandbox. Probe network with
    # a dedicated deny-network profile that permits only this trusted interpreter.
    network_policy = sandbox.policy.with_name("network-probe.sb")
    network_policy.write_text(sandbox.policy.read_text() +
                              f'\n(allow process-exec (subpath {json.dumps(str(Path(sys.executable).resolve().parent.parent))}))\n')
    network = Sandbox(network_policy, backend=sandbox.backend, phase="trusted-network-probe")
    network.run([str(Path(sys.executable).resolve()), "-c",
                 "import socket,sys\ntry:\n s=socket.socket(); s.connect(('127.0.0.1',9))\n"
                 "except PermissionError: sys.exit(0)\nexcept OSError: sys.exit(2)\nsys.exit(3)"], label="deny-network")
    return {"backend": "macOS Seatbelt", "absolute_tools_denied": checked, "network_denied": True,
            "allowed_external_inspectors": ["/usr/bin/file"],
            "unavailable_capabilities": list(ABSENT_CAPABILITIES),
            "unexercised_optional_oracles": ["fat_macho lipo/file interoperability branch",
                                            "Rosetta execution and external codesign verification"]}


def install_archive(archive: Path, expected_sha: str, prefix: Path) -> Path:
    if not re.fullmatch(r"[0-9a-f]{64}", expected_sha) or digest(archive) != expected_sha:
        raise RuntimeError("candidate archive integrity mismatch")
    if prefix.exists():
        raise RuntimeError(f"candidate prefix must not exist: {prefix}")
    with tarfile.open(archive, "r:gz") as tf:
        members = tf.getmembers()
        for item in members:
            parts = Path(item.name).parts
            if (not item.isfile() or Path(item.name).is_absolute() or ".." in parts
                    or len(parts) < 2 or parts[0] != "ultralang-candidate"
                    or "/".join(parts) != item.name):
                raise RuntimeError(f"unsafe candidate archive member: {item.name}")
        names = [m.name for m in members]
        if len(set(names)) != len(names) or "ultralang-candidate/bin/ultrac" not in names:
            raise RuntimeError("invalid candidate archive contents")
        prefix.mkdir(parents=True)
        for item in members:
            destination = prefix.joinpath(*Path(item.name).parts[1:])
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(tf.extractfile(item).read())
            destination.chmod(0o755 if item.name.endswith("/bin/ultrac") else 0o644)
    return prefix / "bin/ultrac"


def validate_targets(directory: Path) -> list[dict]:
    # Parsing is structural evidence, NEVER evidence of executing a foreign target.
    if {p.name for p in directory.iterdir()} != {target.filename for target in EXPECTED_TARGETS}:
        raise RuntimeError("--target all inventory mismatch")
    artifacts = []
    for expected in EXPECTED_TARGETS:
        path = directory / expected.filename
        data = path.read_bytes()
        try:
            parsed = parse_target(data, expected)
        except TargetFormatError as error:
            raise RuntimeError(f"invalid target {path.name}: {error}") from error
        artifacts.append({"filename": path.name, "sha256": digest(path), "size_bytes": len(data),
                          "validation": "container-structure", "container": parsed.container.value,
                          "architectures": [arch.value for arch in parsed.architectures], "abi": parsed.abi.value,
                          "imports": [{"module": item.module, "name": item.name, "kind": item.kind}
                                      for item in parsed.imports],
                          "bounded_regions": len(parsed.regions), "execution_verified": False})
    return artifacts


def check_fixture(sandbox: Sandbox, compiler: Path, fixture: Path, lib: Path, output: Path, cwd: Path):
    common = [str(fixture), "--lib-dir", str(lib)]
    proc, _ = sandbox.run([compiler, "check", *common], cwd=cwd, label="formal-check")
    if not re.search(rb"states:[0-9]+ exhaustive:true", proc.stdout):
        raise RuntimeError("fixture checker did not report exhaustive:true")
    proc, _ = sandbox.run([compiler, "test", "--native", *common], cwd=cwd, label="native-test")
    # std/math contributes its four inline tests, plus the fixture's own test.
    if b"5/5 tests passed" not in proc.stdout:
        raise RuntimeError("fixture/imported inline tests missing/failed")
    sandbox.run([compiler, "build", "--native", *common, "-o", output], cwd=cwd, label="compile")
    proc, _ = sandbox.run([output], cwd=cwd, label="execute")
    if proc.stdout != b"bootstrap OK\n":
        raise RuntimeError(f"compiled fixture output mismatch: {proc.stdout!r}")
    proc, _ = sandbox.run([compiler, "run", "--native", *common], cwd=cwd, label="run-cli")
    if proc.stdout != b"bootstrap OK\n":
        raise RuntimeError(f"run --native output mismatch: {proc.stdout!r}")


FIXTURE = '''use std/math
state Bootstrap
reg n 0..2 0
inv bounded reg_bound n <= 2
tx INC ()
guard n < 2
n = n + 1
io main ()
  io_write 1 "bootstrap OK\\n"
  return 0
end
test math_smoke
  assert_eq (abs_i64 -7) 7
end
'''


def check_rejections(sandbox: Sandbox, compiler: Path, source: Path, out: Path):
    bad_model = out / "counterexample.ultra"
    bad_model.write_text("state Broken\nreg count 0..2 0\ninv narrow reg_bound count <= 1\n"
                         "tx INC ()\nguard count < 2\ncount = count + 1\n")
    bad_test = out / "failing-test.ultra"
    bad_test.write_text("test intentional_failure\n  assert_eq 1 2\nend\n")
    for command, marker in (([compiler, "check", bad_model], b"FAIL invariant:"),
                            ([compiler, "test", "--native", bad_test], b"assert_eq failed")):
        try:
            sandbox.run(command, cwd=source, label="required-negative-check-or-test")
        except CommandFailure as error:
            call = sandbox.calls[-1]
            if error.returncode != 1 or marker.decode() not in call["stdout"] + call["stderr"]:
                raise RuntimeError("negative fixture failed for an unexpected reason") from error
        else:
            raise RuntimeError("invalid model/failing inline test was incorrectly accepted")


def source_inventory(source: Path) -> dict[str, str]:
    paths = sorted(p for directory in (source / "examples/ultrac", source / "lib")
                   for p in directory.rglob("*.ultra"))
    if not paths:
        raise RuntimeError("current compiler source is missing")
    return {str(p.relative_to(source)): digest(p) for p in paths}


def bootstrap_current(helpers, sandbox, seed: Path, source: Path, out: Path, inputs: dict,
                      host: NativeHost | None = None):
    """Exactly one declared cold bridge, followed by the unchanged same-version gate."""
    host = NativeHost.detect() if host is None else host
    stages = out / "bootstrap-stages"
    stages.mkdir()
    bridge = stages / "S1-current-source-old-generator"
    seed_snapshot = stages / "S0-pinned-historical-seed"
    shutil.copyfile(seed, seed_snapshot)
    seed_snapshot.chmod(0o755)
    records = {"S0": {"path": str(seed_snapshot), "sha256": digest(seed_snapshot),
                       "size_bytes": seed_snapshot.stat().st_size, "role": "pinned historical seed"}}

    def run(argv, **kwargs):
        if source_inventory(source) != inputs:
            raise RuntimeError("compiler source changed during bootstrap")
        result = sandbox.run(argv, **kwargs)
        if source_inventory(source) != inputs:
            raise RuntimeError("compiler source changed during bootstrap")
        label = kwargs.get("label")
        stage_name = {"stage2-native": "S2", "stage3-native": "S3"}.get(label)
        if stage_name:
            emitted = Path(argv[argv.index("-o") + 1])
            snapshot = stages / stage_name
            shutil.copyfile(emitted, snapshot)
            snapshot.chmod(0o755)
            records[stage_name] = {"path": str(snapshot), "sha256": digest(snapshot),
                                   "size_bytes": snapshot.stat().st_size, "role": "current-source current-generator"}
        return result

    run([str(seed), "build", *host.build_flags, str(source / "examples/ultrac"),
         "--lib-dir", str(source / "lib"), "-o", str(bridge)], cwd=source, label="declared-cold-bridge")
    bridge.chmod(0o755)
    records["S1"] = {"path": str(bridge), "sha256": digest(bridge), "size_bytes": bridge.stat().st_size,
                     "role": "current-source historical-generator bridge"}
    # This is not retry-until-stable: the helper still requires S2==S3 on its FIRST comparison.
    compiler, proof, artifacts = helpers.bootstrap_and_verify_cross_seeds(
        ultra_bin=None, ultrac_seed_bin=bridge, ultrac_dir=source / "examples/ultrac",
        std_dir=source / "lib", out_dir=out, include_wasm=True, runner=run, host=host)
    proof["stage_roles"] = records
    proof["declared_bridge_count"] = 1
    proof["bridge_equals_current_generator"] = records["S1"]["sha256"] == records["S2"]["sha256"]
    return compiler, proof, artifacts


def package_candidate(helpers, compiler: Path, fixture: Path, source: Path, out: Path,
                      target: str, source_sha256: str, targets: list[dict]) -> tuple[Path, dict]:
    # Re-parse at the archive boundary and bind the actual bytes to the earlier
    # target proof. Malformed/swapped outputs must fail before writing metadata/archive.
    current = validate_targets(out / "targets")
    if {entry["filename"]: entry["sha256"] for entry in current} != {
            entry["filename"]: entry["sha256"] for entry in targets}:
        raise RuntimeError("target artifacts changed before packaging")
    files = [(compiler, "bin/ultrac", True), (fixture, "share/smoke.ultra", False)]
    files += [(p, str(p.relative_to(source)), False) for p in sorted((source / "lib").rglob("*.ultra"))]
    files += [(out / "targets" / entry["filename"], f'targets/{entry["filename"]}', False) for entry in targets]
    for name in ("README.md", "LICENSE"):
        if (source / name).is_file():
            files.append((source / name, name, False))
    contents = sorted([rel for _, rel, _ in files] + ["candidate-manifest.json"])
    contract = {"schema_version": 1, "candidate_only": True, "commands": ["ultrac"],
                "native_flag_required_for": ["build", "run", "test"], "library_directory": "lib",
                "compiler_sha256": digest(compiler), "source_tree_sha256": source_sha256,
                "execution_verified_host": target, "targets": targets, "contents": contents,
                "stable_ultra_behavior_parity": False}
    manifest = out / "candidate-manifest.json"
    manifest.write_text(json.dumps(contract, indent=2) + "\n")
    files.append((manifest, manifest.name, False))
    archive = out / f"ultralang-candidate-{target}.tar.gz"
    helpers.make_reproducible_tar_gz(archive, "ultralang-candidate", files)
    return archive, {"filename": archive.name, "sha256": digest(archive), "contents": contents,
                     "commands": ["ultrac"], "not_stable_ultra_parity": True}


def require_target_identity(actual: list[dict], expected: list[dict]) -> None:
    if {entry["filename"]: entry["sha256"] for entry in actual} != {
            entry["filename"]: entry["sha256"] for entry in expected}:
        raise RuntimeError("installed-only regenerated targets differ from source-built targets")


def verify_installed_regeneration(archive: Path, expected_sha: str, source: Path, out: Path,
                                  expected_targets: list[dict], expected_source_sha256: str, audit: dict, *,
                                  host: NativeHost, backend: IsolationBackend) -> None:
    """Regenerate the compiler/seeds after making the checkout kernel-inaccessible."""
    retained = out / "installed-regeneration"
    retained.mkdir()
    # Always install outside the checkout, even if --out was a directory inside it.
    with tempfile.TemporaryDirectory(prefix="ultra-installed-only-") as td:
        work = Path(td).resolve()
        prefix = work / "prefix with spaces"
        compiler = install_archive(archive, expected_sha, prefix)
        policy = work / "installed-only.policy"
        backend.write_policy(policy, seed=compiler, output=work, stages=work, unreadable_roots=(source,))
        sandbox = Sandbox(policy, phase="installed-only-no-checkout", backend=backend)
        recovered = work / "compiler.ultra"
        regenerated = work / "regenerated-ultrac"
        target_dir = work / "targets"
        target_dir.mkdir()
        audit.update({"success": False, "policy": policy.read_text(), "backend": backend.name,
                      "host": host.value, "checkout": str(source),
                      "requires_source_checkout": False})
        try:
            # Calibrate actual denied access with the installed compiler, not PATH or
            # a false assertion that running from another directory hides the checkout.
            try:
                sandbox.run([compiler, "check", source / "examples/ultrac", "--lib-dir", prefix / "lib"],
                            cwd=prefix, label="checkout-source-read-must-fail")
            except CommandFailure as error:
                if error.returncode != 1:
                    raise RuntimeError("checkout denial probe failed for an unexpected reason") from error
            else:
                raise RuntimeError("installed compiler could still load the denied checkout")
            audit["checkout_read_denied"] = True
            sandbox.run([compiler, "pull", compiler, "-o", recovered], cwd=prefix, label="installed-source-recovery")
            audit["source_capsule_sha256"] = digest(recovered)
            if digest(recovered) != expected_source_sha256:
                raise RuntimeError("installed source capsule differs from source-built compiler capsule")
            sandbox.run([compiler, "build", *host.build_flags, recovered,
                         "--lib-dir", prefix / "lib", "-o", regenerated], cwd=prefix, label="installed-self-rebuild")
            if digest(regenerated) != digest(compiler):
                raise RuntimeError("installed-only self-rebuild differs from installed compiler")
            proc, _ = sandbox.run([regenerated, "spec"], cwd=prefix, label="installed-rebuilt-compiler-execution")
            if b"Agent Spec" not in proc.stdout:
                raise RuntimeError("installed-only rebuilt compiler failed to print its spec")
            sandbox.run([regenerated, "build", "--native", "--target", "all", recovered,
                         "--lib-dir", prefix / "lib", "-o", target_dir / "ultrac"],
                        cwd=prefix, label="installed-all-target-seed-regeneration")
            targets = validate_targets(target_dir)
            require_target_identity(targets, expected_targets)
            audit.update({"success": True, "source_capsule_sha256": digest(recovered),
                          "compiler_sha256": digest(regenerated), "targets": targets})
        finally:
            audit["calls"] = sandbox.calls
            for artifact in (recovered, regenerated):
                if artifact.is_file():
                    shutil.copyfile(artifact, retained / artifact.name)
            for artifact in target_dir.iterdir():
                if artifact.is_file():
                    shutil.copyfile(artifact, retained / artifact.name)
            audit["retained_files"] = [{"path": str(p), "sha256": digest(p), "size_bytes": p.stat().st_size}
                                       for p in sorted(retained.iterdir())]


def build(args) -> None:
    host = NativeHost.detect()
    target = host.value
    seed_pin = read_seed(args.manifest, target)
    seed = verify_seed(args.seed, seed_pin)
    backend = backend_for_host(host)
    source = args.source_root.resolve()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    helpers = release_helpers()
    report = {"schema_version": 1, "candidate_only": True, "host": target,
              "seed": seed_pin.__dict__, "seed_manifest": json.loads(args.manifest.read_text()),
              "source": helpers.git_info(source), "gates": [], "success": False}
    sandbox = None
    # Keep native stage paths private and unique. Host tooling may use Python/git/sh;
    # only compiler invocations cross the inherited kernel-enforced boundary.
    with tempfile.TemporaryDirectory(prefix="ultra-bootstrap-") as td:
        stages = Path(td).resolve()
        policy = stages / "compiler.policy"
        # Execute a verified private snapshot, not a path another fetch can replace.
        seed_copy = stages / seed_pin.filename
        shutil.copyfile(seed, seed_copy)
        seed_copy.chmod(0o755)
        seed = verify_seed(seed_copy, seed_pin)
        backend.write_policy(policy, seed=seed, output=out, stages=stages)
        sandbox = Sandbox(policy, backend=backend)
        try:
            report["isolation"] = backend.probe(sandbox)
            report["isolation"]["policy"] = policy.read_text()
            report["isolation"]["policy_sha256"] = digest(policy)
            report["gates"].append("exec-and-network-denied")
            inputs = source_inventory(source)
            report["source_files"] = inputs
            report["source_tree_sha256"] = hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()
            # Reuse the release bootstrap, not its Rust entrypoint or final compiler downloads.
            previous_tempdir = tempfile.tempdir
            tempfile.tempdir = str(stages)
            try:
                compiler, proof, artifacts = bootstrap_current(helpers, sandbox, seed, source, out, inputs, host=host)
            finally:
                tempfile.tempdir = previous_tempdir
            report["bootstrap"] = proof
            report["artifacts"] = artifacts
            report["gates"].append("current-source-s2-equals-s3")
            report["seed_equals_current"] = digest(seed) == digest(compiler)
            # The runner is an executable receiving explicit argv, never a shell command string.
            call_log = stages / "selfhost-calls.jsonl"
            runner_env = dict(os.environ, ULTRA_BOOTSTRAP_POLICY=str(policy),
                              ULTRA_BOOTSTRAP_CALL_LOG=str(call_log), TMPDIR=str(stages))
            result = subprocess.run(["/bin/sh", str(ROOT / "scripts/selfhost-verify.sh"),
                                     "--host-target", host.value, "--runner", str(Path(__file__).resolve()), str(compiler)],
                                    cwd=source, env=runner_env, capture_output=True, timeout=180)
            if call_log.is_file():
                sandbox.calls.extend(json.loads(line) for line in call_log.read_text().splitlines())
            report["selfhost"] = {"returncode": result.returncode,
                                  "stdout": result.stdout.decode("utf-8", "replace"),
                                  "stderr": result.stderr.decode("utf-8", "replace")}
            if result.returncode or b"RESULT: PASS (8/8 gates PASS" not in result.stdout:
                raise RuntimeError("selfhost verification failed: " + result.stdout.decode("utf-8", "replace")
                                   + result.stderr.decode("utf-8", "replace"))
            report["gates"].append("selfhost-8-of-8")
            fixture = out / "smoke.ultra"
            fixture.write_text(FIXTURE)
            for stage in ("S1", "S2", "S3"):
                stage_compiler = Path(proof["stage_roles"][stage]["path"])
                check_fixture(sandbox, stage_compiler, fixture, source / "lib", out / f"smoke-{stage}", source)
            report["gates"].append("compile-run-check-test")
            check_rejections(sandbox, compiler, source, out)
            report["gates"].append("counterexample-and-failing-test-rejected")
            capsules = {}
            checks = {}
            for stage in ("S1", "S2", "S3"):
                stage_compiler = Path(proof["stage_roles"][stage]["path"])
                recovered = out / "bootstrap-stages" / f"{stage}.pulled.ultra"
                sandbox.run([compiler, "pull", stage_compiler, "-o", recovered], cwd=source, label=f"pull-{stage}")
                capsules[stage] = digest(recovered)
                proc, _ = sandbox.run([stage_compiler, "check", source / "examples/ultrac",
                                       "--lib-dir", source / "lib"], cwd=source, label=f"check-{stage}")
                checks[stage] = proc.stdout.decode("utf-8", "replace")
            report["stage_source_capsules"] = capsules
            report["stage_compiler_checks"] = checks
            if len(set(capsules.values())) != 1 or len(set(checks.values())) != 1:
                raise RuntimeError("cold-transition compiler source capsule/check behavior differs")
            report["gates"].append("cold-transition-source-and-behavior-parity")
            # Existing --target all is the authoritative ten-target emission inventory.
            all_dir = out / "targets"
            all_dir.mkdir()
            sandbox.run([compiler, "build", "--native", "--target", "all", source / "examples/ultrac",
                         "--lib-dir", source / "lib", "-o", all_dir / "ultrac"], cwd=source, label="all-targets")
            report["targets"] = validate_targets(all_dir)
            if digest(all_dir / host.compiler_filename) != digest(compiler):
                raise RuntimeError("all-target host output differs from rebuilt compiler")
            for artifact in report["targets"]:
                if artifact["filename"] == host.compiler_filename:
                    artifact["execution_verified"] = True  # Exact bytes of the already-executed compiler.
            report["gates"].append("ten-target-emission")
            archive, report["archive"] = package_candidate(helpers, compiler, fixture, source, out, target,
                                                           report["source_tree_sha256"], report["targets"])
            installed = install_archive(archive, digest(archive), out / "installed")
            # Test from outside the checkout; library files MUST survive installation.
            check_fixture(sandbox, installed, out / "installed/share/smoke.ultra", out / "installed/lib",
                          out / "installed/smoke", out / "installed")
            report["gates"].append("local-archive-install-smoke")
            report["installed_seed_regeneration"] = {}
            verify_installed_regeneration(archive, digest(archive), source, out, report["targets"],
                                          report["stage_source_capsules"]["S3"], report["installed_seed_regeneration"],
                                          host=host, backend=backend)
            report["gates"].append("installed-only-compiler-and-seed-regeneration")
            if source_inventory(source) != inputs:
                raise RuntimeError("compiler source changed during candidate validation")
            report["success"] = True
        except Exception as error:
            report["error"] = str(error)
            raise
        finally:
            report["calls"] = sandbox.calls
            stage_dir = out / "bootstrap-stages"
            report["retained_stage_files"] = [{"path": str(p), "sha256": digest(p), "size_bytes": p.stat().st_size}
                                              for p in sorted(stage_dir.glob("*")) if p.is_file()]
            report["final_source_files"] = source_inventory(source)
            report["gate_count"] = len(report["gates"])
            (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({"success": True, "gates": report["gate_count"], "report": str(out / "report.json")}))


def main():
    # selfhost-verify.sh --runner supplies <compiler> <argv...> unchanged.
    policy = os.environ.get("ULTRA_BOOTSTRAP_POLICY")
    if policy is not None:
        if len(sys.argv) < 2:
            raise RuntimeError("runner requires compiler argv")
        sandbox = Sandbox(Path(policy))
        try:
            result, _ = sandbox.run(sys.argv[1:], cwd=Path.cwd(), label="selfhost")
        except CommandFailure as error:
            # A runner is a transparent transport, not a diagnostic formatter.
            # Forward the child's exact bytes/status even on failure (including
            # non-UTF8 output); host build exceptions can still add their context.
            result = error.result
        finally:
            call_log = os.environ.get("ULTRA_BOOTSTRAP_CALL_LOG")
            if call_log:
                with Path(call_log).open("a") as log:
                    for call in sandbox.calls:
                        log.write(json.dumps(call) + "\n")
        sys.stdout.buffer.write(result.stdout)
        sys.stderr.buffer.write(result.stderr)
        return result.returncode if result.returncode >= 0 else 128 - result.returncode
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("build", help="offline seed -> current S2/S3 -> gates -> candidate archive")
    p.add_argument("--manifest", type=Path, default=MANIFEST)
    p.add_argument("--seed", type=Path, required=True)
    p.add_argument("--source-root", type=Path, default=ROOT)
    p.add_argument("--out", type=Path, required=True, help="new output directory (must not exist)")
    p = sub.add_parser("install", help="install LOCAL candidate archive, never download a compiler")
    p.add_argument("--archive", type=Path, required=True)
    p.add_argument("--sha256", required=True)
    p.add_argument("--prefix", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "build":
        build(args)
    else:
        print(install_archive(args.archive, args.sha256, args.prefix))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (RuntimeError, OSError, ValueError, subprocess.TimeoutExpired) as error:
        print(f"error: {error}", file=sys.stderr)
        raise SystemExit(1)
