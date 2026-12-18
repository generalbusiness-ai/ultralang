#!/usr/bin/env python3
"""End-to-end test suite for examples/http_server (Agent D).

Usage: python3 examples/http_server/test_http.py [path-to-ultra-binary]
"""

import http.client
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path


INDEX_HTML = b"<!doctype html><html><body><h1>UltraLang HTTP</h1></body></html>\n"
APP_JS = b"console.log('ultralang');\n"
STYLE_CSS = b"body { color: #123456; }\n"
SECRET_TXT = b"TOP SECRET\n"


def free_port():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def raw_request(port, request: bytes) -> bytes:
    with socket.create_connection(("127.0.0.1", port), timeout=3) as s:
        s.sendall(request)
        s.settimeout(2)
        chunks = []
        while True:
            try:
                chunk = s.recv(65536)
            except socket.timeout:
                break
            if not chunk:
                break
            chunks.append(chunk)
        return b"".join(chunks)


def status_code(response: bytes) -> int:
    first = response.split(b"\r\n", 1)[0]
    parts = first.split()
    assert len(parts) >= 2 and parts[0].startswith(b"HTTP/"), response
    return int(parts[1])


def request(port, method, path, body=None, headers=None):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        resp = conn.getresponse()
        data = resp.read()
        return resp.status, dict(resp.getheaders()), data
    finally:
        conn.close()


def parse_prometheus(text: str):
    vals = {}
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        name = parts[0].split("{", 1)[0]
        try:
            val = float(parts[1])
        except ValueError:
            continue
        vals[name] = vals.get(name, 0.0) + val
    return vals


def find_metric(vals, predicate):
    for name, val in vals.items():
        if predicate(name.lower()):
            return name, val
    return None, None


def wait_for_port(port, proc):
    deadline = time.monotonic() + 10.0
    last_err = None
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            out, err = proc.communicate()
            raise RuntimeError(
                f"server exited early rc={proc.returncode}\nstdout={out!r}\nstderr={err!r}"
            )
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError as e:
            last_err = e
            time.sleep(0.03)
    raise RuntimeError(f"server did not open port {port}: {last_err}")


def main():
    script_dir = Path(__file__).resolve().parent
    ultra_bin = Path(sys.argv[1] if len(sys.argv) > 1 else "./target/release/ultra")
    if not ultra_bin.is_absolute():
        ultra_bin = (Path.cwd() / ultra_bin).resolve()
    if not ultra_bin.exists():
        raise SystemExit(f"ultra binary not found: {ultra_bin}")

    with tempfile.TemporaryDirectory(prefix="ultra_http_e2e_") as tmp_str:
        tmp = Path(tmp_str)
        webroot = tmp / "webroot"
        webroot.mkdir()
        (webroot / "index.html").write_bytes(INDEX_HTML)
        (webroot / "app.js").write_bytes(APP_JS)
        (webroot / "style.css").write_bytes(STYLE_CSS)
        (tmp / "secret.txt").write_bytes(SECRET_TXT)

        exe = tmp / "ultra-httpd"
        build = subprocess.run(
            [str(ultra_bin), "build", str(script_dir), "-o", str(exe)],
            cwd=str(script_dir.parent.parent),
            capture_output=True,
            text=True,
        )
        assert build.returncode == 0, (
            f"build failed rc={build.returncode}\nstdout={build.stdout}\nstderr={build.stderr}"
        )
        assert exe.exists(), "ultra build did not produce executable"

        port = free_port()
        proc = subprocess.Popen(
            [str(exe), "--port", str(port), "--dir", str(webroot)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        try:
            wait_for_port(port, proc)

            # Static files + content types.
            st, hdrs, body = request(port, "GET", "/")
            assert st == 200, (st, hdrs, body)
            ct = hdrs.get("Content-Type", hdrs.get("content-type", ""))
            assert "text/html" in ct.lower(), (ct, hdrs)
            assert INDEX_HTML in body, body

            st, hdrs, body = request(port, "GET", "/app.js")
            assert st == 200, (st, hdrs, body)
            ct = hdrs.get("Content-Type", hdrs.get("content-type", ""))
            assert "javascript" in ct.lower(), (ct, hdrs)
            assert body == APP_JS, body

            st, hdrs, body = request(port, "GET", "/style.css")
            assert st == 200, (st, hdrs, body)
            ct = hdrs.get("Content-Type", hdrs.get("content-type", ""))
            assert "text/css" in ct.lower(), (ct, hdrs)
            assert body == STYLE_CSS, body

            # HEAD: exact Content-Length, empty body.
            st, hdrs, body = request(port, "HEAD", "/index.html")
            assert st == 200, (st, hdrs)
            cl = hdrs.get("Content-Length", hdrs.get("content-length", ""))
            assert cl == str(len(INDEX_HTML)), (cl, len(INDEX_HTML), hdrs)
            assert body == b"", body

            # Path traversal must be rejected with 403.
            resp = raw_request(
                port,
                b"GET /../secret.txt HTTP/1.1\r\n"
                b"Host: 127.0.0.1\r\nConnection: close\r\n\r\n",
            )
            assert status_code(resp) == 403, resp

            # Missing file -> 404.
            st, hdrs, body = request(port, "GET", "/nope.txt")
            assert st == 404, (st, hdrs, body)

            # /health -> valid JSON.
            st, hdrs, body = request(port, "GET", "/health")
            assert st == 200, (st, hdrs, body)
            health = json.loads(body.decode("utf-8"))
            assert isinstance(health, (dict, list)), health

            # /metrics -> Prometheus counters track 2xx / 4xx / total.
            st, hdrs, body = request(port, "GET", "/metrics")
            assert st == 200, (st, hdrs, body)
            m0_text = body.decode("utf-8")
            m0 = parse_prometheus(m0_text)
            assert m0, f"no Prometheus metrics parsed:\n{m0_text}"

            st_ok, _, _ = request(port, "GET", "/health")
            assert st_ok == 200
            st_missing, _, _ = request(port, "GET", "/nope-metrics.txt")
            assert st_missing == 404

            st, hdrs, body = request(port, "GET", "/metrics")
            assert st == 200, (st, hdrs, body)
            m1 = parse_prometheus(body.decode("utf-8"))

            req_key, req0 = find_metric(
                m0, lambda n: ("req" in n or "request" in n) and "2xx" not in n and "4xx" not in n
            )
            ok_key, ok0 = find_metric(m0, lambda n: "2xx" in n or "ok_" in n)
            err_key, err0 = find_metric(m0, lambda n: "4xx" in n or "err_" in n)
            assert req_key and ok_key and err_key, (m0, m0_text)
            req1 = m1[req_key]
            ok1 = m1[ok_key]
            err1 = m1[err_key]
            assert req1 > req0, (req_key, req0, req1)
            assert ok1 > ok0, (ok_key, ok0, ok1)
            assert err1 > err0, (err_key, err0, err1)
            assert req1 >= ok1 + err1, (req1, ok1, err1)
            active_key, active_val = find_metric(m1, lambda n: "active" in n)
            assert active_key is not None and active_val >= 0, (m1, body)

            # REST CRUD: PUT -> GET -> DELETE -> GET(404).
            item_path = "/api/items/7"
            payload = b'{"name":"widget","n":7}'
            st, hdrs, body = request(
                port,
                "PUT",
                item_path,
                body=payload,
                headers={"Content-Type": "application/json"},
            )
            assert st in (200, 201, 204), (st, hdrs, body)

            st, hdrs, body = request(port, "GET", item_path)
            assert st == 200, (st, hdrs, body)
            assert payload in body or b"widget" in body, body

            st, hdrs, body = request(port, "DELETE", item_path)
            assert st in (200, 204), (st, hdrs, body)

            st, hdrs, body = request(port, "GET", item_path)
            assert st == 404, (st, hdrs, body)

            # HTTP/1.1 Keep-Alive: 3 sequential requests over ONE persistent connection.
            ka = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
            try:
                ka.request("GET", "/")
                r1 = ka.getresponse()
                b1 = r1.read()
                assert r1.status == 200 and INDEX_HTML in b1, (r1.status, b1)
                first_sock = ka.sock
                assert first_sock is not None
                conn_hdr = r1.getheader("Connection", "")
                assert "close" not in conn_hdr.lower(), conn_hdr

                ka.request("GET", "/health")
                r2 = ka.getresponse()
                b2 = r2.read()
                assert r2.status == 200 and json.loads(b2.decode("utf-8")) is not None
                assert ka.sock is first_sock, "keep-alive connection was not reused (req 2)"

                ka.request("GET", "/app.js")
                r3 = ka.getresponse()
                b3 = r3.read()
                assert r3.status == 200 and b3 == APP_JS, (r3.status, b3)
                assert ka.sock is first_sock, "keep-alive connection was not reused (req 3)"
            finally:
                ka.close()

            # 2 concurrent clients simultaneously.
            barrier = threading.Barrier(2)
            errors = []

            def worker(tag):
                try:
                    c = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
                    try:
                        barrier.wait(timeout=3)
                        for i in range(4):
                            path = "/" if (i + tag) % 2 == 0 else "/health"
                            c.request("GET", path)
                            r = c.getresponse()
                            data = r.read()
                            if r.status != 200:
                                raise AssertionError(f"client {tag} {path}: {r.status}")
                            if path == "/":
                                if INDEX_HTML not in data:
                                    raise AssertionError("bad index body")
                            else:
                                json.loads(data.decode("utf-8"))
                    finally:
                        c.close()
                except Exception as e:  # noqa: BLE001
                    errors.append((tag, repr(e)))

            threads = [threading.Thread(target=worker, args=(i,)) for i in range(2)]
            for t in threads:
                t.start()
            for t in threads:
                t.join(timeout=10)
            assert all(not t.is_alive() for t in threads), "concurrent client hung"
            assert not errors, errors

            # POST /api/shutdown cleanly terminates the server.
            try:
                st, hdrs, body = request(port, "POST", "/api/shutdown", body=b"")
                assert st in (200, 202, 204), (st, hdrs, body)
            except (ConnectionError, http.client.HTTPException, OSError):
                # Server is allowed to close the connection immediately on shutdown.
                pass
            proc.wait(timeout=5)
            assert proc.returncode == 0, (
                f"shutdown exit code {proc.returncode}\n"
                f"stdout={proc.stdout.read()!r}\nstderr={proc.stderr.read()!r}"
            )
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    proc.kill()

    print("http_server e2e passed")


if __name__ == "__main__":
    main()
