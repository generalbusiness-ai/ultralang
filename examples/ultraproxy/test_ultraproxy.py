#!/usr/bin/env python3
"""End-to-end TCP/HTTP/1.1 test suite & concurrent benchmark for examples/ultraproxy."""

import concurrent.futures
import hashlib
import json
import os
import re
import select
import socket
import subprocess
import sys
import threading
import time


BACKEND_SERVER_CODE = r"""
import hashlib
import http.server
import json
import socket
import socketserver
import sys
import urllib.parse

BACKEND_ID = sys.argv[1]
PORT = int(sys.argv[2])

# Deterministic 200 KB binary payload containing all byte values 0x00..0xFF
_CHUNK = bytes(range(256)) + b"ULTRAPROXY-BINARY-PAYLOAD-0123456789ABCDEF"
LARGE_BINARY = (_CHUNK * 685)  # 204,130 bytes (> 128 KB)
BENCH_BODY = (f'{{"ok":true,"backend":"{BACKEND_ID}"}}').encode("ascii")


class FastThreadingHTTPServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True
    request_queue_size = 128

    def finish_request(self, request, client_address):
        try:
            request.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        except Exception:
            pass
        super().finish_request(request, client_address)


class ProxyTestHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def _read_body(self):
        cl = self.headers.get("Content-Length")
        if cl is None:
            return b""
        n = int(cl)
        return self.rfile.read(n) if n > 0 else b""

    def _send_bytes(self, status, body, content_type="application/octet-stream", is_head=False, extra_headers=None):
        self.send_response(status)
        self.send_header("X-Backend", BACKEND_ID)
        if content_type:
            self.send_header("Content-Type", content_type)
        if extra_headers:
            for k, v in extra_headers:
                self.send_header(k, v)
        if status != 204:
            self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "keep-alive")
        self.end_headers()
        if not is_head and status != 204 and body:
            self.wfile.write(body)

    def _handle(self, method):
        is_head = (method == "HEAD")
        body = self._read_body()
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path

        if path == "/bench":
            self._send_bytes(200, BENCH_BODY, "application/json", is_head=is_head)
            return

        if path == "/ping":
            payload = f"pong:{BACKEND_ID}\n".encode("ascii")
            self._send_bytes(200, payload, "text/plain", is_head=is_head)
            return

        if path == "/large":
            self._send_bytes(200, LARGE_BINARY, "application/octet-stream", is_head=is_head)
            return

        if path == "/echo-sha256":
            digest = hashlib.sha256(body).hexdigest()
            resp = json.dumps({
                "backend": BACKEND_ID,
                "method": method,
                "len": len(body),
                "sha256": digest,
            }).encode("utf-8")
            self._send_bytes(200, resp, "application/json", is_head=is_head)
            return

        if path == "/echo":
            hdr_map = {k.lower(): v for k, v in self.headers.items()}
            resp = json.dumps({
                "backend": BACKEND_ID,
                "method": method,
                "path": path,
                "query": parsed.query,
                "raw_target": self.path,
                "headers": hdr_map,
                "body": body.decode("utf-8", errors="replace"),
                "body_len": len(body),
            }).encode("utf-8")
            self._send_bytes(200, resp, "application/json", is_head=is_head)
            return

        if path.startswith("/status/"):
            code = int(path.split("/", 2)[2])
            if code == 204:
                self._send_bytes(204, b"", None, is_head=is_head)
            else:
                msg = f"status:{code}:{BACKEND_ID}".encode("ascii")
                self._send_bytes(code, msg, "text/plain", is_head=is_head)
            return

        if path == "/close-body":
            # Intentionally HTTP/1.0 close-delimited response with NO Content-Length header
            payload = (f"close-delimited-from-{BACKEND_ID}-" + "Z" * 2048).encode("ascii")
            raw = (
                b"HTTP/1.0 200 OK\r\n"
                + f"X-Backend: {BACKEND_ID}\r\n".encode("ascii")
                + b"Content-Type: text/plain\r\n"
                + b"Connection: close\r\n\r\n"
                + (b"" if is_head else payload)
            )
            self.wfile.write(raw)
            self.wfile.flush()
            self.close_connection = True
            return

        if path == "/chunked":
            c1 = f"chunk-one-{BACKEND_ID}-".encode("ascii")
            c2 = b"chunk-two-ultralang-proxy!"
            self.send_response(200)
            self.send_header("X-Backend", BACKEND_ID)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Transfer-Encoding", "chunked")
            self.send_header("Connection", "keep-alive")
            self.end_headers()
            if not is_head:
                self.wfile.write(f"{len(c1):x}\r\n".encode("ascii") + c1 + b"\r\n")
                self.wfile.write(f"{len(c2):x}\r\n".encode("ascii") + c2 + b"\r\n")
                self.wfile.write(b"0\r\n\r\n")
            return

        self._send_bytes(404, b"not found", "text/plain", is_head=is_head)

    def do_GET(self):
        self._handle("GET")

    def do_HEAD(self):
        self._handle("HEAD")

    def do_POST(self):
        self._handle("POST")

    def do_PUT(self):
        self._handle("PUT")

    def do_DELETE(self):
        self._handle("DELETE")


srv = FastThreadingHTTPServer(("127.0.0.1", PORT), ProxyTestHandler)
actual_port = srv.server_address[1]
sys.stdout.write(f"LISTENING {actual_port}\n")
sys.stdout.flush()
try:
    srv.serve_forever()
except KeyboardInterrupt:
    pass
finally:
    srv.server_close()
"""


# Must match LARGE_BINARY in BACKEND_SERVER_CODE
EXPECTED_LARGE_BINARY = (bytes(range(256)) + b"ULTRAPROXY-BINARY-PAYLOAD-0123456789ABCDEF") * 685
EXPECTED_LARGE_SHA256 = hashlib.sha256(EXPECTED_LARGE_BINARY).hexdigest()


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


def kill_proc_hard(proc):
    if proc is None:
        return
    if proc.poll() is None:
        proc.kill()
        proc.wait(timeout=3.0)
    for s in (proc.stdout, proc.stderr):
        if s is not None:
            try:
                s.close()
            except Exception:
                pass


def start_backend(backend_id):
    proc = subprocess.Popen(
        [sys.executable, "-u", "-c", BACKEND_SERVER_CODE, backend_id, "0"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        line = read_line_with_timeout(proc.stdout, timeout_s=5.0).strip()
        m = re.match(r"^LISTENING (\d+)$", line)
        if not m:
            err = proc.stderr.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"Backend {backend_id}: expected 'LISTENING <port>', got {line!r} (stderr: {err!r})")
        return proc, int(m.group(1))
    except Exception:
        stop_proc(proc)
        raise


def start_ultraproxy(bin_path, backends, max_reqs=None):
    cmd = [bin_path, "--listen", "0"]
    for b in backends:
        cmd += ["--backend", b]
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


class HttpConn:
    """Minimal raw TCP HTTP/1.1 client supporting keep-alive, pipelining, Content-Length & chunked."""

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

    def _read_chunked(self):
        out = bytearray()
        while True:
            while True:
                idx = self.buf.find(b"\r\n")
                if idx != -1:
                    break
                if self._recv_into() == 0:
                    raise EOFError("EOF mid-chunk size")
            sz_line = bytes(self.buf[:idx]).split(b";", 1)[0].strip()
            del self.buf[: idx + 2]
            sz = int(sz_line, 16)
            if sz == 0:
                while len(self.buf) < 2:
                    if self._recv_into() == 0:
                        raise EOFError("EOF mid-chunk trailer")
                del self.buf[:2]
                return bytes(out)
            need = sz + 2
            while len(self.buf) < need:
                if self._recv_into() == 0:
                    raise EOFError("EOF mid-chunk data")
            out.extend(self.buf[:sz])
            del self.buf[:need]

    def request(self, raw_request: bytes, is_head: bool = False):
        if raw_request:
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

        if is_head or status == 204 or status == 304:
            body = b""
        elif "chunked" in headers.get("transfer-encoding", "").lower():
            body = self._read_chunked()
        elif "content-length" in headers:
            cl = int(headers["content-length"])
            while len(self.buf) < cl:
                if self._recv_into() == 0:
                    raise EOFError(f"EOF mid-body: expected {cl}, got {len(self.buf)}")
            body = bytes(self.buf[:cl])
            del self.buf[:cl]
        else:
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

    print(f"Running E2E TCP/HTTP/1.1 reverse-proxy tests against {bin_path}...")
    b1_proc = b2_proc = proxy_proc = None
    try:
        b1_proc, b1_port = start_backend("b1")
        b2_proc, b2_port = start_backend("b2")
        proxy_proc, proxy_port = start_ultraproxy(
            bin_path, [f"127.0.0.1:{b1_port}", f"127.0.0.1:{b2_port}"]
        )

        # 1. Basic GET forwarding
        _, st, hdrs, body = single_req(
            proxy_port, b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
        )
        check(
            "GET /ping -> 200 OK with X-Backend header",
            st == 200 and hdrs.get("x-backend") in ("b1", "b2") and body.startswith(b"pong:"),
            f"st={st} hdrs={hdrs} body={body!r}",
        )

        # 2. Round-robin distribution across b1 & b2 (10 requests -> 5 b1, 5 b2, alternating)
        rr_seq = []
        for _ in range(10):
            _, st, hdrs, _ = single_req(
                proxy_port, b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
            )
            assert st == 200
            rr_seq.append(hdrs.get("x-backend"))
        alternating = all(rr_seq[i] != rr_seq[i + 1] for i in range(len(rr_seq) - 1))
        check(
            "Round-robin distribution alternates evenly across b1 & b2 (5/5)",
            rr_seq.count("b1") == 5 and rr_seq.count("b2") == 5 and alternating,
            f"seq={rr_seq}",
        )

        # 3. GET path + query string preservation
        _, st, hdrs, body = single_req(
            proxy_port,
            b"GET /echo?alpha=1&beta=hello%20world&z=99 HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n",
        )
        data = json.loads(body)
        check(
            "GET preserves path & query string verbatim",
            st == 200 and data["method"] == "GET" and data["path"] == "/echo"
            and data["query"] == "alpha=1&beta=hello%20world&z=99",
            f"st={st} data={data}",
        )

        # 4. HEAD request -> accurate Content-Length + ZERO body bytes
        c = HttpConn("127.0.0.1", proxy_port)
        try:
            _, st, hdrs, _ = c.request(
                b"HEAD /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n",
                is_head=True,
            )
            extra = bytes(c.buf) + c.sock.recv(1024)
        finally:
            c.close()
        check(
            "HEAD /ping -> 200 OK, exact Content-Length, zero body bytes",
            st == 200 and int(hdrs.get("content-length", -1)) == len(b"pong:b1\n") and extra == b"",
            f"st={st} hdrs={hdrs} extra={extra!r}",
        )

        # 5. POST with JSON body echo
        post_payload = json.dumps({"user": "alice", "roles": ["admin", "ops"], "count": 42}).encode("utf-8")
        _, st, hdrs, body = single_req(
            proxy_port,
            (
                f"POST /echo HTTP/1.1\r\nHost: proxy.local\r\nContent-Type: application/json\r\n"
                f"Content-Length: {len(post_payload)}\r\nConnection: close\r\n\r\n"
            ).encode()
            + post_payload,
        )
        data = json.loads(body)
        check(
            "POST /echo preserves method, Content-Type & JSON body",
            st == 200 and data["method"] == "POST"
            and data["headers"].get("content-type") == "application/json"
            and json.loads(data["body"]) == {"user": "alice", "roles": ["admin", "ops"], "count": 42},
            f"st={st} data={data}",
        )

        # 6. PUT with body echo
        put_payload = b"updated-resource-payload-v032"
        _, st, _, body = single_req(
            proxy_port,
            (
                f"PUT /echo?rev=2 HTTP/1.1\r\nHost: proxy.local\r\n"
                f"Content-Length: {len(put_payload)}\r\nConnection: close\r\n\r\n"
            ).encode()
            + put_payload,
        )
        data = json.loads(body)
        check(
            "PUT /echo?rev=2 preserves method, query & body",
            st == 200 and data["method"] == "PUT" and data["query"] == "rev=2"
            and data["body"] == put_payload.decode(),
            f"st={st} data={data}",
        )

        # 7. DELETE with query string
        _, st, _, body = single_req(
            proxy_port,
            b"DELETE /echo?id=777 HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n",
        )
        data = json.loads(body)
        check(
            "DELETE /echo?id=777 preserves method & query",
            st == 200 and data["method"] == "DELETE" and data["query"] == "id=777",
            f"st={st} data={data}",
        )

        # 8. Custom request headers preserved
        _, st, _, body = single_req(
            proxy_port,
            (
                b"GET /echo HTTP/1.1\r\nHost: api.example.com\r\n"
                b"X-Trace-Id: trace-98765\r\nAuthorization: Bearer tok_abc\r\nConnection: close\r\n\r\n"
            ),
        )
        data = json.loads(body)
        check(
            "Custom request headers (Host, X-Trace-Id, Authorization) preserved",
            st == 200 and data["headers"].get("host") == "api.example.com"
            and data["headers"].get("x-trace-id") == "trace-98765"
            and data["headers"].get("authorization") == "Bearer tok_abc",
            f"headers={data.get('headers')}",
        )

        # 9. X-Forwarded-For & Via: 1.1 ultraproxy header injection verified on backend
        check(
            "X-Forwarded-For: 127.0.0.1 injected on forwarded request",
            data["headers"].get("x-forwarded-for") == "127.0.0.1",
            f"xff={data['headers'].get('x-forwarded-for')!r}",
        )
        check(
            "Via: 1.1 ultraproxy injected on forwarded request",
            data["headers"].get("via") == "1.1 ultraproxy",
            f"via={data['headers'].get('via')!r}",
        )

        # 10-13. Custom status codes: 201, 204, 404, 500
        _, st201, h201, b201 = single_req(
            proxy_port, b"POST /status/201 HTTP/1.1\r\nHost: proxy.local\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        check(
            "Upstream status 201 Created forwarded verbatim",
            st201 == 201 and b201.startswith(b"status:201:") and h201.get("x-backend") in ("b1", "b2"),
            f"st={st201} body={b201!r}",
        )

        _, st404, h404, b404 = single_req(
            proxy_port, b"GET /status/404 HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
        )
        check(
            "Upstream status 404 Not Found forwarded verbatim",
            st404 == 404 and b404.startswith(b"status:404:"),
            f"st={st404} body={b404!r}",
        )

        _, st500, h500, b500 = single_req(
            proxy_port, b"GET /status/500 HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
        )
        check(
            "Upstream status 500 Internal Server Error forwarded verbatim",
            st500 == 500 and b500.startswith(b"status:500:"),
            f"st={st500} body={b500!r}",
        )

        # 14. Upstream 204 No Content over keep-alive followed by another request on same socket
        c204 = HttpConn("127.0.0.1", proxy_port)
        try:
            _, s204, _, b204 = c204.request(b"DELETE /status/204 HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
            _, s_after, _, b_after = c204.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n")
        finally:
            c204.close()
        check(
            "Upstream 204 No Content over keep-alive preserves framing for next request",
            s204 == 204 and b204 == b"" and s_after == 200 and b_after.startswith(b"pong:"),
            f"s204={s204} b204={b204!r} s_after={s_after}",
        )

        # 15. Upstream HTTP/1.0 Connection: close (NO Content-Length) -> synthesized Content-Length + client keep-alive
        c_cl = HttpConn("127.0.0.1", proxy_port)
        try:
            _, sc1, hc1, bc1 = c_cl.request(b"GET /close-body HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
            _, sc2, hc2, bc2 = c_cl.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n")
        finally:
            c_cl.close()
        check(
            "Upstream close-delimited response (no Content-Length) framed & keeps client keep-alive",
            sc1 == 200 and "content-length" in hc1 and int(hc1["content-length"]) == len(bc1)
            and bc1.startswith(b"close-delimited-from-") and bc1.endswith(b"Z" * 2048)
            and sc2 == 200 and bc2.startswith(b"pong:"),
            f"sc1={sc1} hc1={hc1} len1={len(bc1)} sc2={sc2}",
        )

        # 16. Upstream Transfer-Encoding: chunked response forwarded cleanly
        c_ck = HttpConn("127.0.0.1", proxy_port)
        try:
            _, sck, hck, bck = c_ck.request(b"GET /chunked HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
            _, sck2, _, bck2 = c_ck.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n")
        finally:
            c_ck.close()
        check(
            "Upstream Transfer-Encoding: chunked forwarded intact over keep-alive",
            sck == 200 and bck.startswith(b"chunk-one-") and bck.endswith(b"chunk-two-ultralang-proxy!")
            and sck2 == 200 and bck2.startswith(b"pong:"),
            f"sck={sck} hck={hck} bck={bck!r} sck2={sck2}",
        )

        # 17. Large >128 KB binary response SHA-256 byte-for-byte integrity
        _, st, hdrs, body = single_req(
            proxy_port, b"GET /large HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
        )
        got_sha = hashlib.sha256(body).hexdigest()
        check(
            f"Large binary response ({len(EXPECTED_LARGE_BINARY)}B > 128KB) exact SHA-256 match",
            st == 200 and len(body) == len(EXPECTED_LARGE_BINARY) and got_sha == EXPECTED_LARGE_SHA256,
            f"st={st} len={len(body)} expected={len(EXPECTED_LARGE_BINARY)} sha_eq={got_sha == EXPECTED_LARGE_SHA256}",
        )

        # 18. Large >64 KB POST request body SHA-256 echo integrity
        big_post = (bytes(range(256)) * 384)  # 98,304 bytes (> 64 KB)
        big_post_sha = hashlib.sha256(big_post).hexdigest()
        _, st, _, body = single_req(
            proxy_port,
            (
                f"POST /echo-sha256 HTTP/1.1\r\nHost: proxy.local\r\n"
                f"Content-Length: {len(big_post)}\r\nConnection: close\r\n\r\n"
            ).encode()
            + big_post,
        )
        echo_res = json.loads(body)
        check(
            f"Large POST request body ({len(big_post)}B > 64KB) exact SHA-256 match",
            st == 200 and echo_res["len"] == len(big_post) and echo_res["sha256"] == big_post_sha,
            f"st={st} res={echo_res}",
        )

        # 19. Client Keep-Alive: 6 requests over 1 single TCP socket routed across BOTH backends
        ka = HttpConn("127.0.0.1", proxy_port)
        ka_backends = []
        ka_ok = True
        try:
            for idx in range(6):
                conn_hdr = "Connection: close\r\n" if idx == 5 else ""
                _, st, hdrs, body = ka.request(
                    f"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n{conn_hdr}\r\n".encode()
                )
                if st != 200 or not body.startswith(b"pong:"):
                    ka_ok = False
                ka_backends.append(hdrs.get("x-backend"))
        finally:
            ka.close()
        check(
            "Client Keep-Alive: 6 requests over 1 socket balanced across b1 & b2 (3/3)",
            ka_ok and ka_backends.count("b1") == 3 and ka_backends.count("b2") == 3,
            f"ok={ka_ok} backends={ka_backends}",
        )

        # 20. HTTP/1.1 Pipelining: 4 requests in 1 TCP write
        pipe = HttpConn("127.0.0.1", proxy_port)
        try:
            batch = (
                b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n\r\n"
                b"GET /status/201 HTTP/1.1\r\nHost: proxy.local\r\n\r\n"
                b"GET /status/404 HTTP/1.1\r\nHost: proxy.local\r\n\r\n"
                b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
            )
            pipe.sock.sendall(batch)
            _, ps1, _, pb1 = pipe.request(b"")
            _, ps2, _, pb2 = pipe.request(b"")
            _, ps3, _, pb3 = pipe.request(b"")
            _, ps4, _, pb4 = pipe.request(b"")
        finally:
            pipe.close()
        check(
            "HTTP/1.1 Pipelining: 4 requests in 1 TCP write returned in order",
            ps1 == 200 and pb1.startswith(b"pong:") and ps2 == 201 and ps3 == 404 and ps4 == 200,
            f"st=({ps1},{ps2},{ps3},{ps4})",
        )

        # 21. HTTP/1.0 defaults to Connection: close & terminates TCP socket cleanly
        c10 = HttpConn("127.0.0.1", proxy_port)
        try:
            _, st10, h10, b10 = c10.request(b"GET /ping HTTP/1.0\r\nHost: proxy.local\r\n\r\n")
            eof10 = c10.sock.recv(16)
        finally:
            c10.close()
        check(
            "HTTP/1.0 request defaults to Connection: close and closes cleanly",
            st10 == 200 and h10.get("connection") == "close" and b10.startswith(b"pong:") and eof10 == b"",
            f"st={st10} h={h10} eof={eof10!r}",
        )

        # 22. Slow/idle partial-request client held open while 8 concurrent threads run 80 proxied requests unblocked!
        slow = HttpConn("127.0.0.1", proxy_port, timeout=5.0)
        slow_ok = False
        slow_detail = ""
        try:
            slow.sock.sendall(b"GET /ping ")
            barrier = threading.Barrier(8)

            def burst_worker(wid: int):
                c = HttpConn("127.0.0.1", proxy_port, timeout=5.0)
                seen = {"b1": 0, "b2": 0}
                try:
                    barrier.wait(timeout=5.0)
                    for j in range(10):
                        if j % 2 == 0:
                            _, st, hdrs, body = c.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
                            if st != 200 or not body.startswith(b"pong:"):
                                return f"w{wid} r{j}: bad ping st={st}"
                            seen[hdrs.get("x-backend", "")] = seen.get(hdrs.get("x-backend", ""), 0) + 1
                        else:
                            msg = f'{{"w":{wid},"j":{j}}}'.encode()
                            _, st, hdrs, body = c.request(
                                f"POST /echo HTTP/1.1\r\nHost: proxy.local\r\nContent-Length: {len(msg)}\r\n\r\n".encode()
                                + msg
                            )
                            if st != 200 or json.loads(body)["body"] != msg.decode():
                                return f"w{wid} r{j}: bad echo st={st}"
                            seen[hdrs.get("x-backend", "")] = seen.get(hdrs.get("x-backend", ""), 0) + 1
                    return seen
                finally:
                    c.close()

            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as ex:
                futs = [ex.submit(burst_worker, i) for i in range(8)]
                results = [f.result(timeout=10.0) for f in futs]

            errs = [r for r in results if isinstance(r, str)]
            total_b1 = sum(r["b1"] for r in results if isinstance(r, dict))
            total_b2 = sum(r["b2"] for r in results if isinstance(r, dict))

            # Now complete the slow partial request and verify 200 OK
            _, st_slow, h_slow, b_slow = slow.request(
                b"HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
            )
            slow_ok = (
                len(errs) == 0
                and total_b1 + total_b2 == 80
                and total_b1 > 0
                and total_b2 > 0
                and st_slow == 200
                and b_slow.startswith(b"pong:")
            )
            slow_detail = f"errs={errs} b1={total_b1} b2={total_b2} st_slow={st_slow} b_slow={b_slow!r}"
        finally:
            slow.close()
        check(
            "Slow/idle partial-request client non-blocking: 8 threads x 10 reqs (80/80) + complete partial -> 200 OK",
            slow_ok,
            slow_detail,
        )

        # 23. GET /__proxy_stats JSON accuracy (before failover)
        _, st, hdrs, body = single_req(
            proxy_port, b"GET /__proxy_stats HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
        )
        stats1 = json.loads(body)
        check(
            "GET /__proxy_stats -> accurate JSON {requests, errors:0, backends:2, active_conns>=1}",
            st == 200 and "application/json" in hdrs.get("content-type", "")
            and isinstance(stats1.get("requests"), int) and stats1["requests"] >= 110
            and stats1.get("errors") == 0
            and stats1.get("backends") == 2
            and isinstance(stats1.get("active_conns"), int) and stats1["active_conns"] >= 1,
            f"st={st} stats={stats1}",
        )

        # 24. Backend failover: kill backend 1 -> ALL requests automatically failover to backend 2!
        kill_proc_hard(b1_proc)
        b1_proc = None
        fo_ok = True
        fo_backends = []
        c_fo = HttpConn("127.0.0.1", proxy_port)
        try:
            for idx in range(10):
                conn_hdr = "Connection: close\r\n" if idx == 9 else ""
                _, st, hdrs, body = c_fo.request(
                    f"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n{conn_hdr}\r\n".encode()
                )
                if st != 200 or hdrs.get("x-backend") != "b2" or body != b"pong:b2\n":
                    fo_ok = False
                fo_backends.append((st, hdrs.get("x-backend")))
        finally:
            c_fo.close()
        check(
            "Backend failover: kill b1 -> 10/10 requests automatically fail over to b2 (200 OK)",
            fo_ok,
            f"results={fo_backends}",
        )

        # 25. All-backends-down: kill backend 2 -> proxy cleanly returns 502 Bad Gateway!
        kill_proc_hard(b2_proc)
        b2_proc = None
        c_502 = HttpConn("127.0.0.1", proxy_port)
        try:
            _, st_502_1, _, b_502_1 = c_502.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
            _, st_502_2, _, b_502_2 = c_502.request(
                b"HEAD /ping HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n", is_head=True
            )
        finally:
            c_502.close()
        check(
            "All-backends-down: kill b2 -> proxy cleanly returns 502 Bad Gateway (GET & HEAD)",
            st_502_1 == 502 and b"Bad Gateway" in b_502_1 and st_502_2 == 502 and b_502_2 == b"",
            f"st1={st_502_1} b1={b_502_1!r} st2={st_502_2}",
        )

        # 26. /__proxy_stats after 502s confirms error counter incremented & proxy still healthy
        _, st, _, body = single_req(
            proxy_port, b"GET /__proxy_stats HTTP/1.1\r\nHost: proxy.local\r\nConnection: close\r\n\r\n"
        )
        stats2 = json.loads(body)
        check(
            "GET /__proxy_stats after all-down confirms errors==2 & proxy still alive",
            st == 200 and stats2.get("errors") == 2 and stats2.get("requests") == stats1["requests"] + 13,
            f"stats1={stats1} stats2={stats2}",
        )
    finally:
        stop_proc(proxy_proc)
        stop_proc(b1_proc)
        stop_proc(b2_proc)

    # 27. --max-reqs 4 graceful deterministic shutdown
    b_m = p_m = None
    try:
        b_m, b_m_port = start_backend("bm")
        p_m, p_m_port = start_ultraproxy(bin_path, [f"127.0.0.1:{b_m_port}"], max_reqs=4)
        c = HttpConn("127.0.0.1", p_m_port)
        try:
            _, s1, h1, _ = c.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
            _, s2, h2, _ = c.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
            _, s3, h3, _ = c.request(b"GET /__proxy_stats HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
            _, s4, h4, _ = c.request(b"GET /ping HTTP/1.1\r\nHost: proxy.local\r\n\r\n")
        finally:
            c.close()
        rc = p_m.wait(timeout=5.0)
        check(
            "--max-reqs 4 gracefully shuts down with exit code 0",
            s1 == 200 and s2 == 200 and s3 == 200 and s4 == 200 and h4.get("connection") == "close" and rc == 0,
            f"st=({s1},{s2},{s3},{s4}) h4={h4} rc={rc}",
        )
    finally:
        stop_proc(p_m)
        stop_proc(b_m)

    print(f"\nE2E Summary: {passed}/{passed + failed} tests passed.")
    if failed > 0:
        sys.exit(1)

    # --- Concurrent Throughput Benchmark: 8 threads x 1,000 proxied requests (8,000 total) ---
    workers = 8
    reqs_per_worker = 1000
    total_reqs = workers * reqs_per_worker
    bench_req = b"GET /bench HTTP/1.1\r\nHost: proxy.local\r\nConnection: keep-alive\r\n\r\n"

    b1_p = b2_p = px_p = None
    try:
        b1_p, b1_port = start_backend("b1")
        b2_p, b2_port = start_backend("b2")
        px_p, px_port = start_ultraproxy(bin_path, [f"127.0.0.1:{b1_port}", f"127.0.0.1:{b2_port}"])

        # Warmup (establish pooled backend connections)
        wconn = HttpConn("127.0.0.1", px_port)
        try:
            for _ in range(32):
                _, st, _, _ = wconn.request(bench_req)
                assert st == 200
        finally:
            wconn.close()

        barrier = threading.Barrier(workers)

        def bench_worker():
            c = HttpConn("127.0.0.1", px_port, timeout=15.0)
            lat_sum = 0.0
            c_b1 = 0
            c_b2 = 0
            try:
                barrier.wait(timeout=10.0)
                for _ in range(reqs_per_worker):
                    t_r0 = time.perf_counter()
                    _, st, hdrs, _ = c.request(bench_req)
                    lat_sum += (time.perf_counter() - t_r0)
                    if st != 200:
                        raise AssertionError(f"Non-200 during benchmark: {st}")
                    xb = hdrs.get("x-backend")
                    if xb == "b1":
                        c_b1 += 1
                    elif xb == "b2":
                        c_b2 += 1
                return lat_sum, c_b1, c_b2
            finally:
                c.close()

        print(f"\nRunning concurrent proxy benchmark ({workers} threads x {reqs_per_worker} reqs = {total_reqs:,} proxied requests)...")
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as ex:
            t0 = time.perf_counter()
            futs = [ex.submit(bench_worker) for _ in range(workers)]
            res = [f.result(timeout=60.0) for f in futs]
            elapsed = time.perf_counter() - t0

        tot_lat = sum(r[0] for r in res)
        tot_b1 = sum(r[1] for r in res)
        tot_b2 = sum(r[2] for r in res)
        rps = total_reqs / elapsed
        avg_lat_ms = (tot_lat / total_reqs) * 1000.0

        print(
            f"  Throughput: {rps:,.0f} req/s | Total: {elapsed * 1000.0:.1f} ms | "
            f"Avg latency: {avg_lat_ms:.3f} ms | Balance: b1={tot_b1:,} / b2={tot_b2:,}"
        )
        assert tot_b1 == total_reqs // 2 and tot_b2 == total_reqs // 2, f"Imbalanced RR: b1={tot_b1} b2={tot_b2}"
    finally:
        stop_proc(px_p)
        stop_proc(b1_p)
        stop_proc(b2_p)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print(f"Usage: {sys.argv[0]} <path-to-ultraproxy-binary>", file=sys.stderr)
        sys.exit(2)
    run_tests(sys.argv[1])
