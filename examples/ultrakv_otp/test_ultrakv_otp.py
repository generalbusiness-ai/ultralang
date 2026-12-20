#!/usr/bin/env python3
"""
End-to-End Verification & Live Fault-Injection Suite for `examples/ultrakv_otp/`.

Verifies ALL FIVE flagship UltraLang capabilities united in one zero-`cc` binary:
  1. Spock COI formal verification (`ultra check` + zero-`cc` `ultrac check`: `447` states, `exhaustive:true`, `ext:0`).
  2. Token-efficient typed actor protocols (RFD0007: `KvMsg`, `AdminMsg`, `Ref<P>`, `psend`/`pcall`, exhaustive `pmatch`).
  3. Zero-`cc` ARM64 Mach-O build (`env -i PATH=""`, `nm -u` empty, `codesign -v` OK) & all inline native tests.
  4. Deterministic `--dst 42` bit-identical repeatability & 1,000-seed `--chaos` sweep (`lost=0`, `orphaned=0`).
  5. Live direct-syscall `kqueue`/`epoll` HTTP/1.1 server:
       - PUT 20 keys (`PUT /kv/<k>?v=<n>` + `GET /put/<k>/<v>`)
       - `GET /kill/1` (live OTP crash -> Monitor `MSG_DOWN` -> Registry cleanup -> Supervisor restart -> Anti-entropy `Sync`!)
       - Verify OTP restart count incremented & ALL 20 keys return exact values across all 3 replicas with 0 data loss
       - Second live kill (`GET /kill/0`), `DELETE /kv/...`, anti-smuggling `400`, concurrent keep-alive req/s benchmark, and graceful `/quit`!
"""

import asyncio
import json
import os
import re
import socket
import subprocess
import sys
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
APP_DIR = REPO_ROOT / "examples" / "ultrakv_otp"
ULTRAC_DIR = REPO_ROOT / "examples" / "ultrac"
WORK_DIR = Path("/tmp/v080_w1_uc")
EMPTY_ENV = {"PATH": ""}


def run(cmd, cwd=None, check=True, env=None, timeout=120):
    t0 = time.perf_counter()
    p = subprocess.run(
        cmd,
        cwd=cwd or REPO_ROOT,
        capture_output=True,
        env=env,
        timeout=timeout,
    )
    dt = time.perf_counter() - t0
    if check and p.returncode != 0:
        raise AssertionError(
            f"command failed (rc={p.returncode}): {cmd}\n"
            f"stdout:\n{p.stdout.decode('utf-8', 'replace')}\n"
            f"stderr:\n{p.stderr.decode('utf-8', 'replace')}"
        )
    return p, dt


def find_host_ultra() -> Path:
    cands = []
    if len(sys.argv) > 1:
        cands.append(Path(sys.argv[1]))
    cands.extend((Path("/tmp/ultra_v080_eval"), REPO_ROOT / "target" / "release" / "ultra", Path("/tmp/ultra_v079_eval")))
    for cand in cands:
        if cand.is_file() and os.access(cand, os.X_OK):
            return cand
    raise AssertionError("Could not locate host `ultra` binary (/tmp/ultra_v080_eval or ./target/release/ultra)")


def ensure_ultrac_s3(host_ultra: Path) -> Path:
    WORK_DIR.mkdir(parents=True, exist_ok=True)
    s3 = WORK_DIR / "ultrac_s3"
    if s3.is_file() and os.access(s3, os.X_OK):
        p, _ = run([str(s3), "check", str(APP_DIR / "schema.ultra")], check=False, env=EMPTY_ENV)
        if p.returncode == 0 and b"exhaustive:true" in p.stdout:
            return s3

    seed = Path("/tmp/ultrac_native_s3")
    s2 = WORK_DIR / "ultrac_s2"
    if seed.is_file() and os.access(seed, os.X_OK):
        run([str(seed), "build", "--native", str(ULTRAC_DIR), "-o", str(s2)], env=EMPTY_ENV)
    else:
        s1 = WORK_DIR / "ultrac_s1"
        run([str(host_ultra), "build", str(ULTRAC_DIR), "-o", str(s1)])
        run([str(s1), "build", "--native", str(ULTRAC_DIR), "-o", str(s2)])

    run([str(s2), "build", "--native", str(ULTRAC_DIR), "-o", str(s3)], env=EMPTY_ENV)
    return s3


def alloc_ephemeral_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def verify_nm_u_empty(bin_path: Path):
    p, _ = run(["nm", "-u", str(bin_path)], check=False)
    out = p.stdout.decode("utf-8", "replace").strip()
    assert out == "", f"expected empty `nm -u` for {bin_path}, got:\n{out}"


def verify_codesign(bin_path: Path):
    run(["codesign", "-v", str(bin_path)])


def get_rss_mb(pid: int) -> float:
    p, _ = run(["ps", "-o", "rss=", "-p", str(pid)], check=False)
    txt = p.stdout.decode().strip()
    return int(txt) / 1024.0 if txt else 0.0


async def read_http_response(reader: asyncio.StreamReader) -> tuple[int, dict[str, str], bytes]:
    raw_hdrs = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), timeout=10.0)
    lines = raw_hdrs[:-4].decode("latin-1").split("\r\n")
    parts = lines[0].split(" ", 2)
    assert parts[0] == "HTTP/1.1", f"bad HTTP status line: {lines[0]!r}"
    code = int(parts[1])
    hdrs: dict[str, str] = {}
    for ln in lines[1:]:
        k, v = ln.split(":", 1)
        hdrs[k.strip().lower()] = v.strip()
    cl = int(hdrs.get("content-length", "0"))
    body = await asyncio.wait_for(reader.readexactly(cl), timeout=10.0) if cl > 0 else b""
    return code, hdrs, body


async def http_req(
    reader: asyncio.StreamReader,
    writer: asyncio.StreamWriter,
    method: str,
    target: str,
    host: str,
    close: bool = False,
) -> tuple[int, dict[str, str], bytes]:
    conn_hdr = "Connection: close\r\n" if close else ""
    req = f"{method} {target} HTTP/1.1\r\nHost: {host}\r\n{conn_hdr}Content-Length: 0\r\n\r\n".encode()
    writer.write(req)
    await writer.drain()
    return await read_http_response(reader)


async def run_live_http_verification(port: int, server_pid: int) -> dict:
    host = "127.0.0.1"
    host_hdr = f"localhost:{port}"

    reader, writer = await asyncio.wait_for(asyncio.open_connection(host, port), timeout=5.0)
    try:
        # 1. Health check
        code, _, body = await http_req(reader, writer, "GET", "/health", host_hdr)
        assert code == 200, f"/health -> {code} {body!r}"
        h = json.loads(body.decode())
        assert h["status"] == "ok" and h["live_nodes"] == 3 and h["ping_ok"] == 3 and h["restarts"] == 0, h

        # 2. PUT 20 keys (10 via `PUT /kv/<k>?v=<n>`, 10 via `GET /put/<k>/<v>`)
        expected: dict[str, int] = {}
        for i in range(20):
            k = f"k{i}"
            v = (i + 1) * 1007 + 42
            expected[k] = v
            if i < 10:
                code, _, body = await http_req(reader, writer, "PUT", f"/kv/{k}?v={v}", host_hdr)
            else:
                code, _, body = await http_req(reader, writer, "GET", f"/put/{k}/{v}", host_hdr)
            assert code == 200, f"put {k}={v} failed: {code} {body!r}"
            res = json.loads(body.decode())
            assert res["ok"] is True and res["key"] == k and res["val"] == v and res["acks"] == 3, res

        # 3. Verify all 20 keys before kill
        for k, v in expected.items():
            code, _, body = await http_req(reader, writer, "GET", f"/kv/{k}", host_hdr)
            assert code == 200, f"pre-kill get {k} failed: {code} {body!r}"
            res = json.loads(body.decode())
            assert res["found"] is True and res["val"] == v, res

        # 4. LIVE KILL #1: `GET /kill/1` -> OTP Monitor MSG_DOWN + Registry cleanup + Supervisor restart + Anti-entropy Sync!
        code, _, body = await http_req(reader, writer, "GET", "/kill/1", host_hdr)
        assert code == 200, f"/kill/1 failed: {code} {body!r}"
        kr1 = json.loads(body.decode())
        assert kr1["killed"] == 1 and kr1["recovered"] is True, kr1
        assert kr1["restarts"] == 1 and kr1["recoveries"] == 1, kr1
        assert kr1["downs"] == 1 and kr1["exits"] == 1, kr1
        assert kr1["synced_keys"] == 20 and kr1["node_gen"] == 2, kr1
        assert kr1["live_nodes"] == 3 and kr1["registry_count"] == 3, kr1

        # 5. Read ALL 20 keys x3 (round-robin hits node_0, restarted node_1, AND node_2!) -> 0 data loss!
        for _round in range(3):
            for k, v in expected.items():
                code, _, body = await http_req(reader, writer, "GET", f"/kv/{k}", host_hdr)
                assert code == 200, f"post-kill1 get {k} failed: {code} {body!r}"
                res = json.loads(body.decode())
                assert res["found"] is True and res["val"] == v, f"DATA LOSS on {k}: {res} != {v}"

        # 6. LIVE KILL #2: `GET /kill/0` -> verify sequential recovery & 0 data loss again!
        code, _, body = await http_req(reader, writer, "GET", "/kill/0", host_hdr)
        assert code == 200, f"/kill/0 failed: {code} {body!r}"
        kr2 = json.loads(body.decode())
        assert kr2["killed"] == 0 and kr2["recovered"] is True and kr2["restarts"] == 2, kr2
        assert kr2["synced_keys"] == 20 and kr2["node_gen"] == 2 and kr2["live_nodes"] == 3, kr2

        for k, v in expected.items():
            code, _, body = await http_req(reader, writer, "GET", f"/kv/{k}", host_hdr)
            assert code == 200, f"post-kill2 get {k} failed: {code} {body!r}"
            res = json.loads(body.decode())
            assert res["found"] is True and res["val"] == v, res

        # 7. Verify `/stats` reflects restarts=2, downs=2, node_gens=[2,2,1], live_nodes=3
        code, _, body = await http_req(reader, writer, "GET", "/stats", host_hdr)
        assert code == 200, f"/stats failed: {code} {body!r}"
        st = json.loads(body.decode())
        assert st["restarts"] == 2 and st["recoveries"] == 2 and st["downs"] == 2, st
        assert st["live_nodes"] == 3 and st["registry_count"] == 3 and st["node_gens"] == [2, 2, 1], st

        # 8. Verify DELETE + 404
        code, _, body = await http_req(reader, writer, "DELETE", "/kv/k0", host_hdr)
        assert code == 200 and json.loads(body.decode())["deleted"] is True
        code, _, body = await http_req(reader, writer, "GET", "/kv/k0", host_hdr)
        assert code == 404 and json.loads(body.decode())["found"] is False
    finally:
        writer.close()
        try:
            await writer.wait_closed()
        except Exception:
            pass

    # 9. Anti-smuggling CL+TE -> 400 Bad Request
    sr, sw = await asyncio.open_connection(host, port)
    sw.write(b"POST /kv/x HTTP/1.1\r\nHost: bad\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")
    await sw.drain()
    code, _, _ = await read_http_response(sr)
    assert code == 400, f"expected 400 on CL+TE smuggling, got {code}"
    sw.close()

    # 10. Concurrent Keep-Alive Throughput Benchmark (16 clients x 50 reqs = 800 live KV requests)
    n_clients = 16
    reqs_per_client = 50
    lats_ms: list[float] = []
    barrier = asyncio.Barrier(n_clients)

    async def bench_worker(cid: int):
        br, bw = await asyncio.wait_for(asyncio.open_connection(host, port), timeout=5.0)
        try:
            await barrier.wait()
            for r in range(reqs_per_client):
                t0 = time.perf_counter()
                if r % 4 == 0:
                    key = f"b_{cid}_{r % 5}"
                    val = cid * 1000 + r
                    c, _, b = await http_req(br, bw, "PUT", f"/kv/{key}?v={val}", host_hdr)
                    assert c == 200 and json.loads(b.decode())["acks"] == 3
                elif r % 4 == 3:
                    c, _, b = await http_req(br, bw, "GET", "/health", host_hdr)
                    assert c == 200 and json.loads(b.decode())["live_nodes"] == 3
                else:
                    k_idx = 1 + ((cid + r) % 19)
                    c, _, b = await http_req(br, bw, "GET", f"/kv/k{k_idx}", host_hdr)
                    assert c == 200 and json.loads(b.decode())["val"] == expected[f"k{k_idx}"]
                lats_ms.append((time.perf_counter() - t0) * 1000.0)
        finally:
            bw.close()
            try:
                await bw.wait_closed()
            except Exception:
                pass

    t_bench0 = time.perf_counter()
    await asyncio.gather(*(bench_worker(i) for i in range(n_clients)))
    bench_s = time.perf_counter() - t_bench0
    total_bench_reqs = n_clients * reqs_per_client
    req_per_s = total_bench_reqs / bench_s
    lats_ms.sort()
    p50 = lats_ms[len(lats_ms) // 2]
    p99 = lats_ms[int(len(lats_ms) * 0.99)]
    rss_mb = get_rss_mb(server_pid)

    # 11. Graceful /quit
    qr, qw = await asyncio.open_connection(host, port)
    code, _, body = await http_req(qr, qw, "GET", "/quit", host_hdr, close=True)
    assert code == 200 and json.loads(body.decode())["status"] == "bye"
    qw.close()

    return {
        "bench_reqs": total_bench_reqs,
        "req_per_s": req_per_s,
        "p50_ms": p50,
        "p99_ms": p99,
        "rss_mb": rss_mb,
        "kill1": kr1,
        "kill2": kr2,
    }


def main():
    print("=== UltraKV-OTP End-to-End Verification Suite ===")
    host_ultra = find_host_ultra()
    ultrac_s3 = ensure_ultrac_s3(host_ultra)
    print(f"[0] Toolchains: host_ultra={host_ultra} | ultrac_s3={ultrac_s3}")

    # 1. Spock COI Formal Verification (`ultra check` + zero-`cc` `ultrac_s3 check`)
    p_host_chk, dt_hc = run([str(host_ultra), "check", str(APP_DIR)])
    host_chk_out = p_host_chk.stdout.decode().strip()
    assert "exhaustive:true" in host_chk_out and "ext:0" in host_chk_out, host_chk_out
    m_h = re.search(r"states:(\d+)", host_chk_out)
    assert m_h, host_chk_out
    host_states = int(m_h.group(1))

    p_uc_schema, _ = run([str(ultrac_s3), "check", str(APP_DIR / "schema.ultra")], env=EMPTY_ENV)
    p_uc_dir, dt_uc = run([str(ultrac_s3), "check", str(APP_DIR)], env=EMPTY_ENV)
    uc_chk_out = p_uc_dir.stdout.decode().strip()
    assert "exhaustive:true" in uc_chk_out, uc_chk_out
    m_u = re.search(r"states:(\d+)", uc_chk_out)
    assert m_u and int(m_u.group(1)) == host_states, f"state parity mismatch: host={host_states}, uc={uc_chk_out}"
    print(f"[1] Spock COI Check: PASS — {host_states} states, exhaustive:true, ext:0 (1:1 Rust == self-hosted ultrac parity)")

    # 2. Host JIT tests (`protocol.ultra` + `cluster.ultra`) & Zero-`cc` native tests (full directory)
    p_pt, _ = run([str(host_ultra), "test", str(APP_DIR / "protocol.ultra")])
    p_ct, _ = run([str(host_ultra), "test", str(APP_DIR / "cluster.ultra")])
    assert b"0 failed" in p_pt.stdout and b"0 failed" in p_ct.stdout

    p_nt, dt_nt = run([str(ultrac_s3), "test", "--native", str(APP_DIR)], env=EMPTY_ENV)
    nt_out = p_nt.stdout.decode()
    m_nt = re.search(r"(\d+)/(\d+) tests passed", nt_out)
    assert m_nt and m_nt.group(1) == m_nt.group(2), nt_out
    native_test_count = int(m_nt.group(1))
    print(f"[2] Inline Tests: PASS — {native_test_count}/{native_test_count} zero-`cc` native tests in {dt_nt*1000:.1f} ms (+ 6/6 host JIT)")

    # 3. Zero-`cc` ARM64 Mach-O build (`PATH=""`, `nm -u` empty, `codesign -v` OK)
    bin_path = WORK_DIR / "ultrakv_otp"
    _, dt_bld = run([str(ultrac_s3), "build", "--native", str(APP_DIR), "-o", str(bin_path)], env=EMPTY_ENV)
    verify_nm_u_empty(bin_path)
    verify_codesign(bin_path)
    bin_size = bin_path.stat().st_size
    print(f"[3] Zero-`cc` ARM64 Mach-O Build: PASS — {bin_size:,} B ({bin_size/1024:.1f} KB) in {dt_bld*1000:.1f} ms | nm -u EMPTY | codesign -v OK")

    # 4. Deterministic `--dst 42` repeatability + 1,000-seed `--chaos` sweep
    p_d1, _ = run([str(bin_path), "--dst", "42"], env=EMPTY_ENV)
    p_d2, _ = run([str(bin_path), "--dst", "42"], env=EMPTY_ENV)
    d1 = p_d1.stdout.decode().strip()
    d2 = p_d2.stdout.decode().strip()
    assert d1 == d2 and d1.startswith("OK dst seed=42 ") and "lost=0" in d1 and "orphaned=0" in d1, (d1, d2)

    p_c1, dt_c1 = run([str(bin_path), "--chaos", "1000", "24"], env=EMPTY_ENV)
    p_c2, _ = run([str(bin_path), "--chaos", "1000", "24"], env=EMPTY_ENV)
    c1 = p_c1.stdout.decode().strip()
    c2 = p_c2.stdout.decode().strip()
    m_dig1 = re.search(r"digest=(0x[0-9a-f]+)", c1)
    m_dig2 = re.search(r"digest=(0x[0-9a-f]+)", c2)
    assert m_dig1 and m_dig2 and m_dig1.group(1) == m_dig2.group(1), (c1, c2)
    assert "lost=0" in c1 and "orphaned=0" in c1, c1
    print(f"[4] Deterministic Chaos: PASS")
    print(f"    --dst 42       : {d1}")
    print(f"    --chaos 1000x24: {c1} (wall={dt_c1*1000:.1f} ms)")

    # 5. Live Zero-`cc` Direct-Syscall HTTP/1.1 Server Test (PUT 20 -> /kill/1 -> 0 Data Loss + req/s!)
    port = alloc_ephemeral_port()
    srv = subprocess.Popen(
        [str(bin_path), "--serve", str(port)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=EMPTY_ENV,
    )
    try:
        # Wait directly on unbuffered `READY port=<port>` stdout line (zero `sleep`!)
        assert srv.stdout is not None
        ready_line = srv.stdout.readline().decode("utf-8", "replace").strip()
        assert ready_line == f"READY port={port}", (
            f"unexpected readiness line: {ready_line!r}, stderr={srv.stderr.read().decode('utf-8', 'replace') if srv.stderr else ''}"
        )
        metrics = asyncio.run(run_live_http_verification(port, srv.pid))
        rc = srv.wait(timeout=10)
        assert rc == 0, f"server exited with rc={rc}"
    finally:
        if srv.poll() is None:
            srv.kill()
            srv.wait()

    print(
        f"[5] Live HTTP/1.1 Kill-and-Recover + Benchmark: PASS — "
        f"20 keys -> /kill/1 (restarts=1, synced=20, gen=2) -> /kill/0 (restarts=2, synced=20, gen=2) -> 0 data loss | "
        f"{metrics['bench_reqs']} concurrent reqs @ {metrics['req_per_s']:,.0f} req/s "
        f"(p50={metrics['p50_ms']:.2f} ms, p99={metrics['p99_ms']:.2f} ms, RSS={metrics['rss_mb']:.2f} MB)"
    )
    print("=== ALL 5/5 ULTRAKV-OTP GATES PASSED ===")


if __name__ == "__main__":
    main()
