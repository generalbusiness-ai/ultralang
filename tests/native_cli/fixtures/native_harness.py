"""Native-only test launcher; trusted Python orchestrates, never compiles UltraLang."""
import base64
import hashlib
import json
import os
import resource
import signal
from pathlib import Path
import subprocess
import sys
import time

SEED_SHA256 = "37be1d7e670f50c19aff14db8a84f1c52182368c460ec03db644332f38d15bf4"
SEED_RELEASE = "v0.83.0"


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


class NativeHarness:
    def __init__(self, seed, output_dir, repo):
        if sys.flags.optimize:
            raise RuntimeError("assertions must be enabled for executable contracts")
        self.seed = Path(seed).resolve(strict=True)
        if sha256(self.seed) != SEED_SHA256:
            raise ValueError("seed digest does not match the explicit v0.83.0 trust root")
        self.repo = Path(repo).resolve(strict=True)
        self.output = Path(output_dir).resolve()
        self.output.mkdir(parents=True, exist_ok=False)
        self.temp_parent = self.output / "temp-workspaces"
        self.temp_parent.mkdir()
        self.records = self.output / "commands.jsonl"
        self.sandbox = Path("/usr/bin/sandbox-exec")
        if not self.sandbox.is_file():
            raise RuntimeError("macOS sandbox-exec is required; no PATH-only proof fallback")
        self.provenance = {
            "seed": str(self.seed), "seed_sha256": SEED_SHA256,
            "seed_release": SEED_RELEASE,
            "trust_root": "Pinned maintainer-published native seed; release manifest dirty:true. Not bootstrap from nothing or diverse compilation.",
            "repo": str(self.repo), "environment": {"PATH": ""},
            "consumer_temp_parent": str(self.temp_parent),
            "temp_parent_env_rule": "TMPDIR only for run/test consumers, never producer build commands",
            "source_revision": subprocess.check_output(["git", "-C", str(self.repo), "rev-parse", "HEAD"], text=True).strip(),
            "source_status": subprocess.check_output(["git", "-C", str(self.repo), "status", "--porcelain"], text=True),
            "host": list(os.uname()), "python": sys.version,
            "sandbox": "deny all process-exec except pinned seed, test output directory, and generated native run executables",
            "sources_sha256": self.source_digest(),
        }
        (self.output / "provenance.json").write_text(json.dumps(self.provenance, indent=2) + "\n")
        denied = self.run(["/bin/sh", "-c", "exit 0"], "sandbox-denies-shell")
        if denied.returncode == 0 or b"Operation not permitted" not in denied.stderr:
            raise AssertionError("sandbox did not enforce executable denial")

    def source_digest(self):
        digest = hashlib.sha256()
        for root in ("lib", "examples/ultra", "examples/ultrac", "tests/native_cli"):
            for path in sorted((self.repo / root).rglob("*")):
                if path.is_file() and "__pycache__" not in path.parts:
                    digest.update(str(path.relative_to(self.repo)).encode())
                    digest.update(b"\0")
                    digest.update(path.read_bytes())
        return digest.hexdigest()

    def build_producer_bridge(self):
        # Explicit stratum: historical S0 sees ONLY the compiler producer graph,
        # never the new-builtin artifact consumer. No fallback or copied bridge.
        bridge = self.build(self.repo / "examples/ultrac", self.output / "ultrac-producer-bridge-S1",
                            "S0-builds-current-producer-bridge-S1")
        self.record_artifact("compiler_producer_bridge", bridge, "seed-built-producer-S1")
        return bridge

    def record_artifact(self, role, path, stage, source=None):
        artifact = {"path": str(Path(path).resolve(strict=True)),
                    "sha256": sha256(path), "stage": stage}
        if source is not None:
            artifact["external_test_input"] = str(Path(source).resolve(strict=True))
            assert artifact["sha256"] == sha256(source)
            artifact["source_build_proof_claimed_by_copy"] = False
        self.provenance.setdefault("artifacts", {})[role] = artifact
        (self.output / "provenance.json").write_text(json.dumps(self.provenance, indent=2) + "\n")

    def policy(self, allow_run_executables=True, deny_temp_writes=False):
        # Canonical paths matter: macOS resolves /tmp to /private/tmp before matching.
        literal = json.dumps(str(self.seed))
        directory = json.dumps(str(self.output))
        run_rule = '(regex #"^(/private)?/tmp/ultra_native_run_[0-9]+$")' if allow_run_executables else ""
        run_denial = (f'(deny process-exec (subpath {json.dumps(str(self.temp_parent))}))'
                      if not allow_run_executables else '')
        write_barrier = (f'(deny file-write* (subpath "/tmp") (subpath "/private/tmp") (subpath {directory}))'
                         if deny_temp_writes else '')
        return (
            '(version 1)(allow default)(deny process-exec)'
            f'(allow process-exec (literal {literal}) (subpath {directory}) {run_rule})' + run_denial + write_barrier
        )

    def run(self, argv, name, timeout=90, cwd=None, library_path=None, allow_run_executables=True, file_size_limit=None, deny_temp_writes=False, stdin_data=None, extra_env=None):
        argv = [str(arg) for arg in argv]
        launch = [str(self.sandbox), "-p", self.policy(allow_run_executables, deny_temp_writes), *argv]
        started = time.time_ns()
        timed_out = False
        environment = {"PATH": ""}
        if len(argv) > 1 and argv[1] in ("run", "test"):
            environment["TMPDIR"] = str(self.temp_parent)
        if extra_env:
            assert "PATH" not in extra_env, "native proof PATH must stay empty"
            environment.update(extra_env)
        if library_path is not None:
            environment["ULTRA_LIB_PATH"] = str(library_path)
        child_limits = None
        if file_size_limit is not None:
            assert isinstance(file_size_limit, int) and file_size_limit >= 0
            # Trusted fault scenario: real kernel EFBIG, not a mocked writer.
            # This fixture driver is single-threaded on the limit-test paths.
            def child_limits():
                resource.setrlimit(resource.RLIMIT_FSIZE, (file_size_limit, file_size_limit))
                signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
        try:
            result = subprocess.run(launch, cwd=cwd or self.repo, env=environment,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout,
                                    preexec_fn=child_limits, input=stdin_data)
        except subprocess.TimeoutExpired as failure:
            timed_out = True
            result = subprocess.CompletedProcess(launch, -1, failure.stdout or b"", failure.stderr or b"")
        record = {
            "name": name, "argv": argv, "launcher": launch, "cwd": str(cwd or self.repo),
            "argv_base64": [base64.b64encode(os.fsencode(arg)).decode() for arg in argv],
            "started_ns": started, "finished_ns": time.time_ns(), "returncode": result.returncode,
            "timed_out": timed_out, "environment": environment,
            "file_size_limit": file_size_limit, "deny_temp_writes": deny_temp_writes,
            "stdin_base64": base64.b64encode(stdin_data).decode() if stdin_data is not None else None,
            "stdout_base64": base64.b64encode(result.stdout).decode(),
            "stderr_base64": base64.b64encode(result.stderr).decode(),
            "stdout": result.stdout.decode("utf-8", errors="backslashreplace"),
            "stderr": result.stderr.decode("utf-8", errors="backslashreplace"),
        }
        with self.records.open("a") as stream:
            stream.write(json.dumps(record, ensure_ascii=True) + "\n")
        if timed_out:
            raise TimeoutError(f"{name}: exceeded {timeout}s; raw output preserved in {self.records}")
        return result

    def build(self, source, output, name, compiler=None):
        result = self.run([compiler or self.seed, "build", "--native", "--target", "macos-arm64",
                           source, "--lib-dir", self.repo / "lib", "-o", output], name)
        if result.returncode != 0:
            raise AssertionError(f"{name}: {result.returncode}: {result.stderr!r}")
        if Path(output).read_bytes()[:4] != b"\xcf\xfa\xed\xfe":
            raise AssertionError(f"{name}: not a Mach-O artifact")
        return Path(output)
