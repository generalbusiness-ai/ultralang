#!/usr/bin/env python3
"""End-to-end TCP/HTTP/1.1 test suite & head-to-head benchmark for examples/ultrahttp."""

import concurrent.futures
import hashlib
import json
import os
import re
import select
import socket
import subprocess
import sys
import tempfile
import threading
import time


def read_line_with_timeout(stream, timeout_s=5.0):
    fd = stream.fileno()
    buf = bytearray()
    deadline = time.monotonic() + timeout_s
    while True:
        rem = deadline - time.monotonic()
        if rem <= 0:
            raise TimeoutError(f"Timed out waiting for line; got so far: {bytes(buf)!r}")
        r, _, _ = select.select([fd], [], [], rem)
        if not r:
            continue
        ch = os.read(fd, 1)
        if not ch:
            return bytes(buf).decode("utf-8", errors="replace")
        buf.extend(ch)
        if ch == b"\n":
            return bytes(buf).decode("utf-8", errors="replace")


def start_ultrahttp(bin_path, root_dir, max_reqs=None):
    cmd = [bin_path, "--port", "0", "--root", root_dir]
    if max_reqs is not None:
        cmd += ["--max-reqs", str(max_reqs)]
    proc = subprocess.Popen(
        cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        line = read_line_with_timeout(proc.stdout, timeout_s=5.0).strip()
        m = re.match(r"^LISTENING (\d+)$", line)
        if not m:
            err = proc.stderr.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"Expected 'LISTENING <port>', got {line!r} (stderr: {err!r})")
        return proc, int(m.group(1))
    except Exception:
        stop_proc(proc)
        raise


def start_py_http(root_dir):
    cmd = [
        sys.executable,
        "-u",
        "-m",
        "http.server",
        "-b",
        "127.0.0.1",
        "-d",
        root_dir,
        "-p",
        "HTTP/1.1",
        "0",
    ]
    proc = subprocess.Popen(
        cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    try:
        line = read_line_with_timeout(proc.stdout, timeout_s=5.0).strip()
        m = re.search(r"port (\d+)", line)
        if not m:
            raise RuntimeError(f"Failed to parse python http.server port from: {line!r}")
        return proc, int(m.group(1))
    except Exception:
        stop_proc(proc)
        raise


def stop_proc(proc):
    if proc is None:
        return
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=3.0)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=3.0)
    for s in (proc.stdout, proc.stderr):
        if s is not None:
            try:
                s.close()
            except Exception:
                pass


class HttpConn:
    """Minimal raw TCP HTTP/1.1 client with zero path normalization."""

    def __init__(self, host, port, timeout=5.0):
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.buf = bytearray()

    def close(self):
        try:
            self.sock.close()
        except Exception:
            pass

    def _recv_into(self):
        chunk = self.sock.recv(65536)
        if chunk:
            self.buf.extend(chunk)
        return len(chunk)

    def request(self, raw_request: bytes, is_head: bool = False):
        self.sock.sendall(raw_request)
        while True:
            idx = self.buf.find(b"\r\n\r\n")
            if idx != -1:
                break
            if self._recv_into() == 0:
                raise EOFError(f"EOF while reading HTTP headers; partial={bytes(self.buf)!r}")
        hdr_bytes = bytes(self.buf[:idx])
        del self.buf[: idx + 4]

        lines = hdr_bytes.split(b"\r\n")
        status_line = lines[0].decode("ascii")
        parts = status_line.split(" ", 2)
        version = parts[0]
        status = int(parts[1])
        headers = {}
        for ln in lines[1:]:
            if b":" in ln:
                k, v = ln.split(b":", 1)
                headers[k.strip().lower().decode("ascii")] = v.strip().decode("ascii")

        if is_head or status == 204:
            body = b""
        elif "content-length" in headers:
            cl = int(headers["content-length"])
            while len(self.buf) < cl:
                if self._recv_into() == 0:
                    raise EOFError(f"EOF mid-body: expected {cl}, got {len(self.buf)}")
            body = bytes(self.buf[:cl])
            del self.buf[:cl]
        else:
            # Read until EOF
            while self._recv_into() > 0:
                pass
            body = bytes(self.buf)
            self.buf.clear()

        return version, status, headers, body


def single_req(port, raw_req: bytes, is_head: bool = False):
    c = HttpConn("127.0.0.1", port)
    try:
        return c.request(raw_req, is_head=is_head)
    finally:
        c.close()


def run_tests(bin_path: str):
    passed = 0
    failed = 0

    def check(name, cond, detail=""):
        nonlocal passed, failed
        if cond:
            passed += 1
            print(f"  PASS [{passed:02d}] {name}")
        else:
            failed += 1
            print(f"  FAIL     {name}: {detail}")

    with tempfile.TemporaryDirectory(prefix="ultrahttp_test_") as tmpdir:
        # Prepare static fixtures
        html_body = b"<!doctype html><html><body><h1>UltraHTTP v0.28</h1></body></html>\n"
        css_body = b"body { font-family: monospace; color: #111; }\n"
        js_body = b"console.log('ultrahttp');\n"
        json_body = b'{"app":"ultrahttp","ext":0}\n'
        txt_body = b"Hello from pure ext:0 UltraLang HTTP/1.1!\n"
        svg_body = b'<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"></svg>\n'
        png_body = bytes([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF, 0x7F, 0x80]) + bytes(range(256))
        sub_html = b"<p>subdir index</p>\n"
        large_body = (b"ULTRALANG-AOT-STREAMING-CHUNK-0123456789ABCDEF\n" * 3000)  # > 128 KB
        bench_body = (b"<html><body>" + b"UltraHTTP benchmark line 0123456789.\n" * 60 + b"</body></html>\n")

        with open(os.path.join(tmpdir, "index.html"), "wb") as f:
            f.write(html_body)
        with open(os.path.join(tmpdir, "style.css"), "wb") as f:
            f.write(css_body)
        with open(os.path.join(tmpdir, "app.js"), "wb") as f:
            f.write(js_body)
        with open(os.path.join(tmpdir, "data.json"), "wb") as f:
            f.write(json_body)
        with open(os.path.join(tmpdir, "notes.txt"), "wb") as f:
            f.write(txt_body)
        with open(os.path.join(tmpdir, "icon.svg"), "wb") as f:
            f.write(svg_body)
        with open(os.path.join(tmpdir, "pixel.png"), "wb") as f:
            f.write(png_body)
        with open(os.path.join(tmpdir, "large.bin"), "wb") as f:
            f.write(large_body)
        with open(os.path.join(tmpdir, "bench.html"), "wb") as f:
            f.write(bench_body)
        os.makedirs(os.path.join(tmpdir, "sub"), exist_ok=True)
        with open(os.path.join(tmpdir, "sub", "index.html"), "wb") as f:
            f.write(sub_html)

        print(f"Running E2E TCP/HTTP/1.1 tests against {bin_path}...")
        proc, port = start_ultrahttp(bin_path, tmpdir)
        try:
            # 1. GET / -> automatic index.html + text/html
            _, st, hdrs, body = single_req(port, b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET / -> automatic index.html + text/html",
                st == 200 and "text/html" in hdrs.get("content-type", "")
                and int(hdrs.get("content-length", -1)) == len(html_body)
                and body == html_body,
                f"st={st} hdrs={hdrs} len={len(body)}",
            )

            # 2. GET /style.css -> text/css
            _, st, hdrs, body = single_req(port, b"GET /style.css HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET /style.css -> 200 text/css",
                st == 200 and "text/css" in hdrs.get("content-type", "") and body == css_body,
                f"st={st} hdrs={hdrs}",
            )

            # 3. GET /app.js -> application/javascript
            _, st, hdrs, body = single_req(port, b"GET /app.js HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET /app.js -> 200 application/javascript",
                st == 200 and "application/javascript" in hdrs.get("content-type", "") and body == js_body,
                f"st={st} hdrs={hdrs}",
            )

            # 4. GET /data.json -> application/json
            _, st, hdrs, body = single_req(port, b"GET /data.json HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET /data.json -> 200 application/json",
                st == 200 and "application/json" in hdrs.get("content-type", "") and body == json_body,
                f"st={st} hdrs={hdrs}",
            )

            # 5. GET /notes.txt -> text/plain
            _, st, hdrs, body = single_req(port, b"GET /notes.txt HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET /notes.txt -> 200 text/plain",
                st == 200 and "text/plain" in hdrs.get("content-type", "") and body == txt_body,
                f"st={st} hdrs={hdrs}",
            )

            # 6. GET /icon.svg -> image/svg+xml
            _, st, hdrs, body = single_req(port, b"GET /icon.svg HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET /icon.svg -> 200 image/svg+xml",
                st == 200 and "image/svg+xml" in hdrs.get("content-type", "") and body == svg_body,
                f"st={st} hdrs={hdrs}",
            )

            # 7. GET /pixel.png -> image/png binary exact match
            _, st, hdrs, body = single_req(port, b"GET /pixel.png HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET /pixel.png -> 200 image/png exact binary bytes",
                st == 200 and "image/png" in hdrs.get("content-type", "") and body == png_body,
                f"st={st} hdrs={hdrs} len={len(body)}",
            )

            # 8. GET /sub -> directory index.html + query string stripping
            _, st, hdrs, body = single_req(port, b"GET /sub?v=42 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                "GET /sub?v=42 -> automatic /sub/index.html",
                st == 200 and "text/html" in hdrs.get("content-type", "") and body == sub_html,
                f"st={st} hdrs={hdrs} body={body!r}",
            )

            # 9. HEAD /index.html -> accurate Content-Length + ZERO body bytes
            c = HttpConn("127.0.0.1", port)
            try:
                _, st, hdrs, _ = c.request(
                    b"HEAD /index.html HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                    is_head=True,
                )
                extra = bytes(c.buf) + c.sock.recv(1024)
            finally:
                c.close()
            check(
                "HEAD /index.html -> 200, exact Content-Length, zero body bytes",
                st == 200 and int(hdrs.get("content-length", -1)) == len(html_body) and extra == b"",
                f"st={st} cl={hdrs.get('content-length')} extra={extra!r}",
            )

            # 10. GET /missing.html -> 404 Not Found
            _, st, hdrs, _ = single_req(port, b"GET /missing.html HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check("GET /missing.html -> 404 Not Found", st == 404, f"st={st}")

            # 11. Path traversal /../etc/passwd -> 403 Forbidden
            _, st, _, _ = single_req(port, b"GET /../etc/passwd HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check("GET /../etc/passwd -> 403 Forbidden", st == 403, f"st={st}")

            # 12. Nested path traversal /sub/../../etc/passwd -> 403 Forbidden
            _, st, _, _ = single_req(port, b"GET /sub/../../etc/passwd HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check("GET /sub/../../etc/passwd -> 403 Forbidden", st == 403, f"st={st}")

            # 13. Percent-encoded traversal /%2e%2e/etc/passwd -> 403 Forbidden
            _, st, _, _ = single_req(port, b"GET /%2e%2e/etc/passwd HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check("GET /%2e%2e/etc/passwd -> 403 Forbidden", st == 403, f"st={st}")

            # 14. GET /health -> 200 JSON {"ok":true,"requests":N}
            _, st, hdrs, body = single_req(port, b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            health = json.loads(body.decode("utf-8"))
            check(
                "GET /health -> 200 JSON {ok:true, requests:N}",
                st == 200 and "application/json" in hdrs.get("content-type", "")
                and health.get("ok") is True and isinstance(health.get("requests"), int) and health["requests"] >= 14,
                f"st={st} body={body!r}",
            )

            # 15. HTTP/1.1 Keep-Alive: 5 requests over 1 single TCP socket
            ka = HttpConn("127.0.0.1", port)
            try:
                ka_ok = True
                ka_detail = ""
                _, st1, h1, b1 = ka.request(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
                r1 = json.loads(b1)["requests"]
                if st1 != 200 or h1.get("connection") != "keep-alive":
                    ka_ok, ka_detail = False, f"req1 st={st1} h={h1}"
                _, st2, h2, b2 = ka.request(b"GET /index.html HTTP/1.1\r\nHost: localhost\r\n\r\n")
                if st2 != 200 or b2 != html_body or h2.get("connection") != "keep-alive":
                    ka_ok, ka_detail = False, f"req2 st={st2}"
                _, st3, h3, b3 = ka.request(b"GET /data.json HTTP/1.1\r\nHost: localhost\r\n\r\n")
                if st3 != 200 or b3 != json_body:
                    ka_ok, ka_detail = False, f"req3 st={st3}"
                _, st4, h4, b4 = ka.request(b"HEAD /notes.txt HTTP/1.1\r\nHost: localhost\r\n\r\n", is_head=True)
                if st4 != 200 or int(h4.get("content-length", -1)) != len(txt_body):
                    ka_ok, ka_detail = False, f"req4 st={st4} h={h4}"
                _, st5, h5, b5 = ka.request(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                r5 = json.loads(b5)["requests"]
                if st5 != 200 or r5 != r1 + 4 or h5.get("connection") != "close":
                    ka_ok, ka_detail = False, f"req5 st={st5} r1={r1} r5={r5} h={h5}"
            finally:
                ka.close()
            check("HTTP/1.1 Keep-Alive: 5 requests over 1 socket", ka_ok, ka_detail)

            # 16. KV API: PUT new (201) -> GET (200) -> PUT overwrite (200) -> GET updated (200)
            kv = HttpConn("127.0.0.1", port)
            try:
                val1 = b"hello world!"
                _, st_put1, _, _ = kv.request(
                    f"PUT /kv/alpha HTTP/1.1\r\nHost: localhost\r\nContent-Length: {len(val1)}\r\n\r\n".encode() + val1
                )
                _, st_get1, _, b_get1 = kv.request(b"GET /kv/alpha HTTP/1.1\r\nHost: localhost\r\n\r\n")
                val2 = b"updated-value-2025"
                _, st_put2, _, _ = kv.request(
                    f"PUT /kv/alpha HTTP/1.1\r\nHost: localhost\r\nContent-Length: {len(val2)}\r\n\r\n".encode() + val2
                )
                _, st_get2, _, b_get2 = kv.request(b"GET /kv/alpha HTTP/1.1\r\nHost: localhost\r\n\r\n")
            finally:
                kv.close()
            check(
                "KV API: PUT (201) -> GET (200) -> overwrite (200) -> GET updated",
                st_put1 == 201 and st_get1 == 200 and b_get1 == val1 and st_put2 == 200 and st_get2 == 200 and b_get2 == val2,
                f"st=({st_put1},{st_get1},{st_put2},{st_get2}) b1={b_get1!r} b2={b_get2!r}",
            )

            # 17. KV API: DELETE (204) -> GET (404) -> DELETE missing (404)
            kv2 = HttpConn("127.0.0.1", port)
            try:
                _, st_del1, _, b_del1 = kv2.request(b"DELETE /kv/alpha HTTP/1.1\r\nHost: localhost\r\n\r\n")
                _, st_get_miss, _, _ = kv2.request(b"GET /kv/alpha HTTP/1.1\r\nHost: localhost\r\n\r\n")
                _, st_del_miss, _, _ = kv2.request(b"DELETE /kv/alpha HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            finally:
                kv2.close()
            check(
                "KV API: DELETE (204) -> GET (404) -> DELETE missing (404)",
                st_del1 == 204 and b_del1 == b"" and st_get_miss == 404 and st_del_miss == 404,
                f"st=({st_del1},{st_get_miss},{st_del_miss})",
            )

            # 18. Explicit Connection: close on HTTP/1.1 closes TCP socket cleanly
            cc = HttpConn("127.0.0.1", port)
            try:
                _, st, hdrs, body = cc.request(b"GET /notes.txt HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                eof_bytes = cc.sock.recv(16)
            finally:
                cc.close()
            check(
                "HTTP/1.1 Connection: close terminates TCP socket cleanly",
                st == 200 and hdrs.get("connection") == "close" and body == txt_body and eof_bytes == b"",
                f"st={st} hdrs={hdrs} eof={eof_bytes!r}",
            )

            # 19. HTTP/1.0 default closes connection without Connection header
            c10 = HttpConn("127.0.0.1", port)
            try:
                _, st, hdrs, body = c10.request(b"GET /notes.txt HTTP/1.0\r\nHost: localhost\r\n\r\n")
                eof_bytes = c10.sock.recv(16)
            finally:
                c10.close()
            check(
                "HTTP/1.0 defaults to Connection: close",
                st == 200 and hdrs.get("connection") == "close" and body == txt_body and eof_bytes == b"",
                f"st={st} hdrs={hdrs} eof={eof_bytes!r}",
            )

            # 20. Large file (> 64 KB zero-copy streaming branch) exact SHA-256 match
            _, st, hdrs, body = single_req(port, b"GET /large.bin HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            check(
                f"GET /large.bin ({len(large_body)}B > 64KB) exact SHA-256 match",
                st == 200 and len(body) == len(large_body)
                and hashlib.sha256(body).digest() == hashlib.sha256(large_body).digest(),
                f"st={st} len={len(body)} expected={len(large_body)}",
            )

            # 21. HTTP/1.1 pipelining: 3 requests in a single TCP sendall()
            pipe = HttpConn("127.0.0.1", port)
            try:
                batch = (
                    b"GET /notes.txt HTTP/1.1\r\nHost: localhost\r\n\r\n"
                    b"GET /data.json HTTP/1.1\r\nHost: localhost\r\n\r\n"
                    b"GET /index.html HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
                )
                pipe.sock.sendall(batch)
                _, ps1, _, pb1 = pipe.request(b"")
                _, ps2, _, pb2 = pipe.request(b"")
                _, ps3, _, pb3 = pipe.request(b"")
            finally:
                pipe.close()
            check(
                "HTTP/1.1 pipelining: 3 requests in 1 TCP write",
                ps1 == 200 and pb1 == txt_body and ps2 == 200 and pb2 == json_body and ps3 == 200 and pb3 == html_body,
                f"st=({ps1},{ps2},{ps3})",
            )

            # 22. Concurrent slowloris / idle-client non-blocking test:
            # Hold a partial request ("GET /health ") open while 8 concurrent threads each
            # execute 10 HTTP/1.1 requests (80 total), then finish the partial request -> 200 OK.
            slow = HttpConn("127.0.0.1", port, timeout=5.0)
            slow_ok = False
            slow_detail = ""
            try:
                slow.sock.sendall(b"GET /health ")
                # Wait briefly via barrier so all 8 threads hit the server simultaneously
                start_barrier = threading.Barrier(8)

                def worker_burst(wid: int):
                    c = HttpConn("127.0.0.1", port, timeout=5.0)
                    try:
                        start_barrier.wait(timeout=5.0)
                        for j in range(10):
                            if j % 2 == 0:
                                _, st, _, body = c.request(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
                                data = json.loads(body.decode("utf-8"))
                                if st != 200 or data.get("ok") is not True:
                                    return f"worker {wid} req {j}: bad health st={st} body={body!r}"
                            else:
                                _, st, _, body = c.request(b"GET /index.html HTTP/1.1\r\nHost: localhost\r\n\r\n")
                                if st != 200 or body != html_body:
                                    return f"worker {wid} req {j}: bad static st={st} len={len(body)}"
                        return None
                    finally:
                        c.close()

                t0 = time.perf_counter()
                with concurrent.futures.ThreadPoolExecutor(max_workers=8) as ex:
                    futs = [ex.submit(worker_burst, wid) for wid in range(8)]
                    errs = [f.result(timeout=10.0) for f in futs]
                elapsed_ms = (time.perf_counter() - t0) * 1000.0
                errs = [e for e in errs if e is not None]

                # Now complete the slowloris partial request and verify 200 OK
                _, st_slow, hdrs_slow, body_slow = slow.request(
                    b"HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
                )
                slow_json = json.loads(body_slow.decode("utf-8"))
                slow_ok = (
                    len(errs) == 0
                    and st_slow == 200
                    and "application/json" in hdrs_slow.get("content-type", "")
                    and slow_json.get("ok") is True
                    and isinstance(slow_json.get("requests"), int)
                    and slow_json["requests"] >= 80
                )
                slow_detail = f"errs={errs} st_slow={st_slow} body={body_slow!r} elapsed={elapsed_ms:.1f}ms"
            finally:
                slow.close()
            check(
                "Concurrent slowloris/idle-client non-blocking: 8 threads x 10 reqs (80/80) + complete partial -> 200 OK",
                slow_ok,
                slow_detail,
            )

            # 23. Concurrent 8-thread KV CRUD isolation over simultaneous keep-alive sockets
            kv_barrier = threading.Barrier(8)

            def kv_worker(wid: int):
                c = HttpConn("127.0.0.1", port, timeout=5.0)
                try:
                    kv_barrier.wait(timeout=5.0)
                    key = f"concurrent_{wid}"
                    val = f"payload-from-worker-{wid}-ok".encode()
                    _, s_put, _, _ = c.request(
                        f"PUT /kv/{key} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {len(val)}\r\n\r\n".encode()
                        + val
                    )
                    _, s_get, _, b_get = c.request(f"GET /kv/{key} HTTP/1.1\r\nHost: localhost\r\n\r\n".encode())
                    _, s_del, _, _ = c.request(
                        f"DELETE /kv/{key} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n".encode()
                    )
                    if s_put != 201 or s_get != 200 or b_get != val or s_del != 204:
                        return f"worker {wid}: st=({s_put},{s_get},{s_del}) body={b_get!r}"
                    return None
                finally:
                    c.close()

            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as ex:
                kv_errs = [e for e in (f.result(timeout=10.0) for f in [ex.submit(kv_worker, i) for i in range(8)]) if e]
            check(
                "Concurrent 8-thread KV PUT/GET/DELETE isolation across simultaneous sockets",
                len(kv_errs) == 0,
                f"errs={kv_errs}",
            )
        finally:
            stop_proc(proc)

        # 24. --max-reqs 3 graceful deterministic shutdown
        proc_m, port_m = start_ultrahttp(bin_path, tmpdir, max_reqs=3)
        try:
            c = HttpConn("127.0.0.1", port_m)
            try:
                _, s1, h1, _ = c.request(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
                _, s2, h2, _ = c.request(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
                _, s3, h3, _ = c.request(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n")
            finally:
                c.close()
            rc = proc_m.wait(timeout=5.0)
            check(
                "--max-reqs 3 gracefully shuts down with exit code 0",
                s1 == 200 and s2 == 200 and s3 == 200 and h3.get("connection") == "close" and rc == 0,
                f"st=({s1},{s2},{s3}) h3={h3} rc={rc}",
            )
        finally:
            stop_proc(proc_m)

        print(f"\nE2E Summary: {passed}/{passed + failed} tests passed.")
        if failed > 0:
            sys.exit(1)

        # --- Head-to-head throughput benchmark: ultrahttp vs python3 -m http.server ---
        ka_n = 2000
        fresh_n = 500
        ka_req = b"GET /bench.html HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n"
        close_req = b"GET /bench.html HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"

        def fast_read_resp(sock, buf, expected_len):
            while True:
                idx = buf.find(b"\r\n\r\n")
                if idx != -1:
                    break
                chunk = sock.recv(65536)
                if not chunk:
                    raise EOFError("EOF reading benchmark headers")
                buf.extend(chunk)
            if not buf.startswith(b"HTTP/1.1 200"):
                raise AssertionError(f"Non-200 response: {bytes(buf[:32])!r}")
            need = idx + 4 + expected_len
            while len(buf) < need:
                chunk = sock.recv(65536)
                if not chunk:
                    raise EOFError("EOF reading benchmark body")
                buf.extend(chunk)
            del buf[:need]

        def bench_server(port_num, expected_len):
            # Warmup
            c = HttpConn("127.0.0.1", port_num)
            try:
                for _ in range(50):
                    _, st, _, b = c.request(ka_req)
                    assert st == 200 and len(b) == expected_len
            finally:
                c.close()

            # 1) Keep-alive benchmark (lean raw-socket client to minimize client overhead)
            s = socket.create_connection(("127.0.0.1", port_num), timeout=5.0)
            s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            buf = bytearray()
            try:
                t0 = time.perf_counter()
                for _ in range(ka_n):
                    s.sendall(ka_req)
                    fast_read_resp(s, buf, expected_len)
                t_ka = time.perf_counter() - t0
            finally:
                s.close()

            # 2) Fresh-connection benchmark
            t0 = time.perf_counter()
            for _ in range(fresh_n):
                s = socket.create_connection(("127.0.0.1", port_num), timeout=5.0)
                s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                buf.clear()
                try:
                    s.sendall(close_req)
                    fast_read_resp(s, buf, expected_len)
                finally:
                    s.close()
            t_fresh = time.perf_counter() - t0

            # 3) Concurrent 8-thread keep-alive benchmark (2,000 total requests = 250/thread)
            conc_workers = 8
            conc_per_worker = ka_n // conc_workers
            conc_total = conc_workers * conc_per_worker
            conc_barrier = threading.Barrier(conc_workers)

            def conc_worker():
                ws = socket.create_connection(("127.0.0.1", port_num), timeout=5.0)
                ws.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                wbuf = bytearray()
                try:
                    conc_barrier.wait(timeout=5.0)
                    for _ in range(conc_per_worker):
                        ws.sendall(ka_req)
                        fast_read_resp(ws, wbuf, expected_len)
                finally:
                    ws.close()

            with concurrent.futures.ThreadPoolExecutor(max_workers=conc_workers) as ex:
                t0 = time.perf_counter()
                futs = [ex.submit(conc_worker) for _ in range(conc_workers)]
                for f in futs:
                    f.result(timeout=30.0)
                t_conc = time.perf_counter() - t0

            return (
                ka_n / t_ka,
                t_ka * 1000.0,
                fresh_n / t_fresh,
                t_fresh * 1000.0,
                conc_total / t_conc,
                t_conc * 1000.0,
            )

        print(
            f"\nBenchmarking static GET /bench.html ({len(bench_body)}B): "
            f"{ka_n} keep-alive + {fresh_n} fresh-conn + 8-thread concurrent {ka_n} keep-alive..."
        )
        p_ultra, port_u = start_ultrahttp(bin_path, tmpdir)
        try:
            u_ka_rps, u_ka_ms, u_fr_rps, u_fr_ms, u_c_rps, u_c_ms = bench_server(port_u, len(bench_body))
        finally:
            stop_proc(p_ultra)

        p_py, port_p = start_py_http(tmpdir)
        try:
            p_ka_rps, p_ka_ms, p_fr_rps, p_fr_ms, p_c_rps, p_c_ms = bench_server(port_p, len(bench_body))
        finally:
            stop_proc(p_py)

        ka_speedup = u_ka_rps / p_ka_rps
        fr_speedup = u_fr_rps / p_fr_rps
        c_speedup = u_c_rps / p_c_rps
        print(
            f"  Keep-Alive ({ka_n} reqs):        "
            f"ultrahttp {u_ka_rps:,.0f} req/s ({u_ka_ms:.1f} ms) vs "
            f"python3 -m http.server {p_ka_rps:,.0f} req/s ({p_ka_ms:.1f} ms) "
            f"-> {ka_speedup:.2f}x faster"
        )
        print(
            f"  Fresh-Conn ({fresh_n} reqs):         "
            f"ultrahttp {u_fr_rps:,.0f} req/s ({u_fr_ms:.1f} ms) vs "
            f"python3 -m http.server {p_fr_rps:,.0f} req/s ({p_fr_ms:.1f} ms) "
            f"-> {fr_speedup:.2f}x faster"
        )
        print(
            f"  Concurrent 8-Thr ({ka_n} reqs):  "
            f"ultrahttp {u_c_rps:,.0f} req/s ({u_c_ms:.1f} ms) vs "
            f"python3 -m http.server {p_c_rps:,.0f} req/s ({p_c_ms:.1f} ms) "
            f"-> {c_speedup:.2f}x faster"
        )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print(f"Usage: {sys.argv[0]} <path-to-ultrahttp-binary>", file=sys.stderr)
        sys.exit(2)
    run_tests(sys.argv[1])
