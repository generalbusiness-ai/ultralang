#!/usr/bin/env python3
"""Check an already-built self-hosted writer using only fresh, test-owned files.

No compiler, bootstrap, deployment, or performance measurement is invoked here.
"""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import threading


def main():
    if not __debug__:
        raise RuntimeError("contract assertions must be enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--writer", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    writer = Path(args.writer).resolve(strict=True)
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    records = []
    lock = threading.Lock()

    def run(path, kind="x", cwd=None, expected=0, mask=0):
        result = subprocess.run([str(writer), str(path), kind], cwd=cwd, env={"PATH": ""},
                                capture_output=True, timeout=30, umask=mask)
        with lock:
            records.append({"path": str(path), "kind": kind, "cwd": str(cwd) if cwd else None,
                            "umask": mask, "code": result.returncode,
                            "stdout_base64": base64.b64encode(result.stdout).decode(),
                            "stderr_base64": base64.b64encode(result.stderr).decode()})
        assert result.returncode == 0 and result.stderr == b"", result
        status = int(result.stdout)
        assert status == expected, (path, kind, status, expected)
        return status

    try:
        source = output / "source λ with spaces.ultra"
        source.write_bytes(b"original source bytes")
        source.chmod(0o640)
        hard = output / "hardlink"
        os.link(source, hard)
        link = output / "symlink"
        link.symlink_to(source)
        dangling = output / "dangling"
        absent = output / "absent target"
        dangling.symlink_to(absent)
        for path in (source, hard, link, dangling):
            run(path, expected=-2)
            assert source.read_bytes() == b"original source bytes"
            assert stat.S_IMODE(source.stat().st_mode) == 0o640
        run(Path(source.name), cwd=output, expected=-2)
        assert not absent.exists() and dangling.is_symlink() and link.is_symlink()
        for kind, expected, mode, payload in (
            ("x", 0, 0o755, b"payload"), ("z", 0, 0o644, b""),
            ("l", 0, 0o644, b"Z" * 2097152), ("f", -3, 0o600, b""),
            ("i", 0, 0o644, b"payload"),
        ):
            path = output / f"fresh λ {kind}"
            run(path, kind, expected=expected)
            assert path.read_bytes() == payload
            assert stat.S_IMODE(path.stat().st_mode) == mode
        run(output / "fresh λ f", expected=-2)
        private = output / "umask-restricted fault"
        run(private, "f", expected=-3, mask=0o777)
        assert stat.S_IMODE(private.stat().st_mode) == 0
        executable = output / "exact mode despite umask"
        run(executable, "x", mask=0o777)
        assert stat.S_IMODE(executable.stat().st_mode) == 0o755
        barrier = threading.Barrier(12)
        destination = output / "concurrent λ artifact"

        def contender(_):
            barrier.wait()
            result = subprocess.run([str(writer), str(destination), "x"], env={"PATH": ""},
                                    capture_output=True, timeout=30, umask=0)
            with lock:
                records.append({"concurrent": True, "code": result.returncode,
                                "stdout_base64": base64.b64encode(result.stdout).decode(),
                                "stderr_base64": base64.b64encode(result.stderr).decode()})
            assert result.returncode == 0 and not result.stderr, result
            return int(result.stdout)

        with ThreadPoolExecutor(max_workers=12) as pool:
            statuses = list(pool.map(contender, range(12)))
        assert statuses.count(0) == 1 and statuses.count(-2) == 11, statuses
        assert destination.read_bytes() == b"payload"
        assert stat.S_IMODE(destination.stat().st_mode) == 0o755
        report = {"passed": True, "writer": str(writer),
                  "writer_sha256": hashlib.sha256(writer.read_bytes()).hexdigest(),
                  "host": list(os.uname()), "concurrent_creators": statuses,
                  "scope": "native create-new writer only; not CLI integration, secure temp lifecycle, or durability"}
        (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps(report))
    finally:
        (output / "commands.json").write_text(json.dumps(records, indent=2) + "\n")


if __name__ == "__main__":
    main()
