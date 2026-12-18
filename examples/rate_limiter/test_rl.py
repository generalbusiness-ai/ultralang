#!/usr/bin/env python3
"""End-to-end test for examples/rate_limiter."""

import http.client
import json
import pathlib
import socket
import subprocess
import sys
import tempfile
import threading
import time


ROOT = pathlib.Path(__file__).resolve().parents[2]


def free_port() -> int:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]
    finally:
        s.close()


def request(port: int, method: str, path: str, body=None, timeout: float = 5.0):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        headers = {}
        if body is not None:
            headers["Content-Length"] = str(len(body))
        conn.request(method, path, body=body, headers=headers)
        resp = conn.getresponse()
        data = resp.read()
        hdrs = {k.lower(): v for k, v in resp.getheaders()}
        return resp.status, hdrs, data
    finally:
        conn.close()


def parse_metrics(data: bytes) -> dict:
    out = {}
    for line in data.decode().splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split()
        if len(parts) >= 2:
            out[parts[0]] = int(parts[1])
    return out


def wait_ready(port: int, proc: subprocess.Popen, log_path: pathlib.Path):
    deadline = time.monotonic() + 10.0
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            log = log_path.read_text(errors="replace") if log_path.exists() else ""
            raise RuntimeError(
                f"rate_limiter exited early with code {proc.returncode}\n{log}"
            )
        try:
            status, _, _ = request(port, "GET", "/health", timeout=0.5)
            if status == 200:
                return
        except (OSError, http.client.HTTPException):
            pass
        time.sleep(0.02)
    log = log_path.read_text(errors="replace") if log_path.exists() else ""
    raise RuntimeError(f"rate_limiter did not become ready on port {port}\n{log}")


def main() -> int:
    ultra = sys.argv[1] if len(sys.argv) > 1 else "./target/release/ultra"
    if not pathlib.Path(ultra).is_absolute():
        ultra = str((pathlib.Path.cwd() / ultra).resolve())

    with tempfile.TemporaryDirectory(prefix="rl-e2e-") as td:
        tmp = pathlib.Path(td)
        exe = tmp / "rate_limiter"
        build = subprocess.run(
            [ultra, "build", "examples/rate_limiter", "-o", str(exe)],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        if build.returncode != 0:
            sys.stderr.write(build.stdout)
            sys.stderr.write(build.stderr)
            raise RuntimeError(f"ultra build failed with code {build.returncode}")

        port = free_port()
        log_path = tmp / "server.log"
        log_file = open(log_path, "w")
        proc = subprocess.Popen(
            [str(exe), "--port", str(port)],
            cwd=ROOT,
            stdout=log_file,
            stderr=subprocess.STDOUT,
        )
        try:
            wait_ready(port, proc, log_path)

            # 1. health
            status, _, data = request(port, "GET", "/health")
            assert status == 200, f"health status {status}"
            assert json.loads(data) == {"status": "ok"}, data

            # unknown route -> 404
            status, _, _ = request(port, "GET", "/nope")
            assert status == 404, f"unknown route status {status}"

            # 2. configure api_user burst=3 rate=5
            status, _, data = request(
                port, "PUT", "/limits?key=api_user&burst=3&rate=5"
            )
            assert status == 200, f"configure status {status}"
            body = json.loads(data)
            assert body == {"configured": True, "burst": 3, "rate": 5}, body

            # 3. burst 3 requests -> allowed, remaining 2,1,0
            for expected_rem in (2, 1, 0):
                status, hdrs, data = request(
                    port, "POST", "/check?key=api_user&cost=1"
                )
                assert status == 200, f"burst check status {status}"
                assert hdrs.get("x-ratelimit-remaining") == str(
                    expected_rem
                ), f"remaining header {hdrs}"
                body = json.loads(data)
                assert body == {
                    "allowed": True,
                    "remaining": expected_rem,
                }, body

            # 4. immediate 4th request -> 429 + Retry-After: 1
            status, hdrs, data = request(
                port, "POST", "/check?key=api_user&cost=1"
            )
            assert status == 429, f"expected 429, got {status}"
            assert hdrs.get("retry-after") == "1", f"Retry-After {hdrs}"
            assert hdrs.get("x-ratelimit-remaining") == "0", f"remaining {hdrs}"
            body = json.loads(data)
            assert body == {"allowed": False, "remaining": 0}, body

            # 5. wait 0.45s -> rate=5/s refills >=2 tokens
            time.sleep(0.45)
            status, hdrs, data = request(
                port, "POST", "/check?key=api_user&cost=1"
            )
            assert status == 200, f"refilled check status {status}"
            body = json.loads(data)
            assert body["allowed"] is True, body
            assert hdrs.get("x-ratelimit-remaining") == str(
                body["remaining"]
            ), hdrs

            # 6. weighted cost + isolated second key still allowed independently
            status, _, _ = request(port, "PUT", "/limits?key=other&burst=4&rate=1")
            assert status == 200, f"configure other status {status}"

            status, hdrs, data = request(port, "POST", "/check?key=other&cost=2")
            assert status == 200, f"weighted cost check status {status}"
            body = json.loads(data)
            assert body == {"allowed": True, "remaining": 2}, body
            assert hdrs.get("x-ratelimit-remaining") == "2", hdrs

            # api_user still has its own bucket/tokens independent of `other`
            status, _, data = request(port, "POST", "/check?key=api_user&cost=1")
            assert status == 200, f"isolated api_user check status {status}"
            body = json.loads(data)
            assert body["allowed"] is True, body

            # 7. delete api_user -> 200, then exact metrics counters
            status, _, data = request(port, "DELETE", "/limits?key=api_user")
            assert status == 200, f"delete status {status}"
            assert json.loads(data) == {"deleted": True}, data

            status, _, data = request(port, "GET", "/metrics")
            assert status == 200, f"metrics status {status}"
            metrics = parse_metrics(data)
            assert metrics.get("rl_allowed_total") == 6, metrics
            assert metrics.get("rl_denied_total") == 1, metrics
            assert metrics.get("rl_buckets") == 1, metrics

            status, _, _ = request(port, "DELETE", "/limits?key=api_user")
            assert status == 404, f"second delete status {status}"

            # 8. multi-client concurrent requests from 8 Python threads
            status, _, _ = request(
                port, "PUT", "/limits?key=concurrent&burst=100&rate=100"
            )
            assert status == 200, f"configure concurrent status {status}"

            errors = []
            results = []
            lock = threading.Lock()

            def worker():
                local = []
                try:
                    for _ in range(5):
                        st, hd, bd = request(
                            port, "POST", "/check?key=concurrent&cost=1"
                        )
                        local.append((st, json.loads(bd)))
                except Exception as exc:  # noqa: BLE001
                    with lock:
                        errors.append(repr(exc))
                with lock:
                    results.extend(local)

            threads = [threading.Thread(target=worker) for _ in range(8)]
            for t in threads:
                t.start()
            for t in threads:
                t.join(timeout=20)
            assert all(not t.is_alive() for t in threads), "worker thread hung"
            assert not errors, f"concurrent errors: {errors}"
            assert len(results) == 40, f"got {len(results)} concurrent results"
            for st, body in results:
                assert st == 200, f"concurrent status {st}"
                assert body["allowed"] is True, body

            status, _, data = request(port, "GET", "/metrics")
            assert status == 200, f"final metrics status {status}"
            metrics = parse_metrics(data)
            assert metrics.get("rl_allowed_total") == 46, metrics
            assert metrics.get("rl_denied_total") == 1, metrics
            assert metrics.get("rl_buckets") == 2, metrics

            print("rate_limiter e2e passed")
            return 0
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=3)
            log_file.close()


if __name__ == "__main__":
    raise SystemExit(main())
