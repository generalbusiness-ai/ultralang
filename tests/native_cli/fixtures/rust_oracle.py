"""Pinned, separately classified Rust observations; NEVER a native backend."""
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

RUST_SHA256 = "a0bcf51d1a5bb52ee29b3826ab7673045fade40af38a1e81c85d9382f43e1b9c"


class RustOracle:
    def __init__(self, executable, output, library_path=None):
        self.executable = Path(executable).resolve(strict=True)
        self.output = Path(output).resolve(strict=True)
        self.library_path = library_path
        self.records = self.output / "reference-commands.jsonl"
        assert self.digest() == RUST_SHA256, "unexpected reference oracle"

    def digest(self):
        return hashlib.sha256(self.executable.read_bytes()).hexdigest()

    def run(self, argv, name, stdin_data=None, library_path=None):
        environment = dict(os.environ)
        # Do not accidentally attach to a developer's live process/socket.
        for key in ("ULTRA_WATCH", "ULTRA_LIVE_SOCK", "ULTRA_LIVE_LOG", "ULTRA_LIB_PATH"):
            environment.pop(key, None)
        roots = self.library_path if library_path is None else library_path
        if roots is not None:
            environment["ULTRA_LIB_PATH"] = str(roots)
        command = [str(self.executable), *map(str, argv)]
        before = self.digest()
        assert before == RUST_SHA256
        started = time.time_ns()
        result = subprocess.run(command, cwd=self.output, env=environment, input=stdin_data,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=90)
        after = self.digest()
        assert before == after
        row = {"role": "separate pinned Rust observation, not native producer/fallback",
               "native_sandbox_claimed": False, "name": name, "argv": command,
               "cwd": str(self.output), "reference_sha256_before": before,
               "reference_sha256_after": after, "started_ns": started, "ended_ns": time.time_ns(),
               "environment": {k: environment.get(k) for k in
                               ("PATH", "ULTRA_LIB_PATH", "ULTRA_WATCH", "ULTRA_LIVE_SOCK", "ULTRA_LIVE_LOG")},
               "stdin_base64": None if stdin_data is None else base64.b64encode(stdin_data).decode(),
               "returncode": result.returncode,
               "stdout_base64": base64.b64encode(result.stdout).decode(),
               "stderr_base64": base64.b64encode(result.stderr).decode()}
        with self.records.open("a") as stream:
            stream.write(json.dumps(row) + "\n")
        return result
