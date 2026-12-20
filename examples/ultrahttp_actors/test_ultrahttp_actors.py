#!/usr/bin/env python3
"""
End-to-End Verification & Concurrency Torture Suite for `examples/ultrahttp_actors`.

Verifies:
  1. Zero-`cc` `ultrac_native_s3` bootstrap in `/tmp/v077_ultrac` (`env -i PATH=""`, `nm -u` empty).
  2. Spock formal verification (`ultrac check` + host `ultra check schema.ultra`):
     `ext:0`, `exhaustive:true`, `167` COI states.
  3. Zero-`cc` native inline tests (`59/59`) + CLI `--dst` deterministic concurrent replay.
  4. Zero-`cc` macOS ARM64 Mach-O build (`env -i PATH=""`), `nm -u` 100% empty, `codesign -v` valid.
  5. Live macOS `kqueue` concurrent stress:
       - 64 simultaneous keep-alive TCP clients x 10 requests = 640 HTTP/1.1 requests
         (`GET /health`, `POST /echo`, `GET /stats`), 100% exact HTTP 200 responses,
         zero dropped connections, p99 latency & req/s throughput, RSS < 8 MB.
       - Slow-loris / 1-byte-at-a-time fragmented request test (50ms pauses) proving
         concurrent fast clients get instant responses (zero head-of-line blocking).
       - Live anti-smuggling `400 Bad Request` rejection + graceful `/quit` drain (exit 0).
  6. Cross-platform Linux ELF64 proof:
       - Cross-compiles to Linux x86-64 ELF64 & Linux ARM64 ELF64 (`env -i PATH=""`).
       - Structural ELF64 validation (static, zero `PT_INTERP`/`PT_DYNAMIC`) + `llvm-mc` 0 errors.
       - Live execution of Linux x86-64 ELF64 `epoll` server inside `docker --platform linux/amd64 alpine:3.20`
         driven by 64 concurrent keep-alive clients + slow-loris + `--dst`!
"""

import asyncio
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
APP_DIR = REPO_ROOT / "examples" / "ultrahttp_actors"
ULTRAC_DIR = REPO_ROOT / "examples" / "ultrac"
WORK_DIR = Path("/tmp/v077_ultrac")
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


def alloc_ephemeral_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def ensure_ultrac_s3() -> Path:
    WORK_DIR.mkdir(parents=True, exist_ok=True)
    s3 = WORK_DIR / "ultrac_s3"
    if s3.is_file() and os.access(s3, os.X_OK):
        # Quick smoke check that it supports `check` on current tree
        p, _ = run([str(s3), "check", str(APP_DIR / "schema.ultra")], check=False, env=EMPTY_ENV)
        if p.returncode == 0 and b"exhaustive:true" in p.stdout:
            return s3

    # Bootstrap cleanly from existing zero-cc `ultrac_native_s3` seed if present, else host `ultra`
    seed = Path("/tmp/ultrac_native_s3")
    s2 = WORK_DIR / "ultrac_s2"
    if seed.is_file() and os.access(seed, os.X_OK):
        run([str(seed), "build", "--native", str(ULTRAC_DIR), "-o", str(s2)], env=EMPTY_ENV)
    else:
        host_ultra = REPO_ROOT / "target" / "release" / "ultra"
        assert host_ultra.is_file(), f"Neither {seed} nor {host_ultra} found"
        s1 = WORK_DIR / "ultrac_s1"
        run([str(host_ultra), "build", str(ULTRAC_DIR), "-o", str(s1)])
        run([str(s1), "build", "--native", str(ULTRAC_DIR), "-o", str(s2)], env=EMPTY_ENV)

    run([str(s2), "build", "--native", str(ULTRAC_DIR), "-o", str(s3)], env=EMPTY_ENV)
    return s3


def verify_nm_u_empty(bin_path: Path):
    p, _ = run(["nm", "-u", str(bin_path)], check=False)
    out = p.stdout.decode("utf-8", "replace").strip()
    assert out == "", f"expected empty `nm -u` for {bin_path}, got:\n{out}"


def verify_codesign(bin_path: Path):
    run(["codesign", "-v", str(bin_path)])


def get_rss_mb(pid: int) -> float:
    p, _ = run(["ps", "-o", "rss=", "-p", str(pid)], check=False)
    txt = p.stdout.decode().strip()
    if not txt:
        return 0.0
    return int(txt) / 1024.0


async def read_http_response(reader: asyncio.StreamReader) -> tuple[int, dict[str, str], bytes]:
    raw_hdrs = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), timeout=10.0)
    lines = raw_hdrs[:-4].decode("latin-1").split("\r\n")
    status_parts = lines[0].split(" ", 2)
    assert status_parts[0] == "HTTP/1.1", f"bad status line: {lines[0]!r}"
    code = int(status_parts[1])
    hdrs: dict[str, str] = {}
    for ln in lines[1:]:
        k, v = ln.split(":", 1)
        hdrs[k.strip().lower()] = v.strip()
    cl = int(hdrs.get("content-length", "0"))
    body = await asyncio.wait_for(reader.readexactly(cl), timeout=10.0) if cl > 0 else b""
    return code, hdrs, body


async def run_concurrent_suite(host: str, port: int, server_pid: int | None, n_clients: int = 64, reqs_per_client: int = 10):
    latencies_ms: list[float] = []
    conn_barrier = asyncio.Barrier(n_clients)

    async def worker(cid: int):
        reader, writer = await asyncio.wait_for(asyncio.open_connection(host, port), timeout=10.0)
        try:
            # Synchronize all 64 clients so they are genuinely open concurrently!
            await conn_barrier.wait()
            for r in range(reqs_per_client):
                t0 = time.perf_counter()
                if r % 3 == 0:
                    req = f"GET /health HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n".encode()
                    writer.write(req)
                    await writer.drain()
                    code, hdrs, body = await read_http_response(reader)
                    assert code == 200 and body == b"ok\n", f"client {cid} req {r}: {code} {body!r}"
                    assert hdrs.get("connection") == "keep-alive", hdrs
                elif r % 3 == 1:
                    payload = f"client={cid};req={r};fiber=stackless;actor=typed".encode()
                    req = (
                        f"POST /echo HTTP/1.1\r\nHost: localhost:{port}\r\n"
                        f"Content-Length: {len(payload)}\r\n\r\n"
                    ).encode() + payload
                    writer.write(req)
                    await writer.drain()
                    code, hdrs, body = await read_http_response(reader)
                    assert code == 200 and body == payload, f"echo mismatch: {code} {body!r} != {payload!r}"
                    assert hdrs.get("connection") == "keep-alive", hdrs
                else:
                    req = f"GET /stats HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n".encode()
                    writer.write(req)
                    await writer.drain()
                    code, hdrs, body = await read_http_response(reader)
                    assert code == 200, f"stats bad status: {code}"
                    st = json.loads(body.decode())
                    assert st["total_reqs"] >= 1 and st["active_conns"] >= 1, st
                latencies_ms.append((time.perf_counter() - t0) * 1000.0)
        finally:
            writer.close()
            try:
                await writer.wait_closed()
            except Exception:
                pass

    t_start = time.perf_counter()
    await asyncio.gather(*(worker(i) for i in range(n_clients)))
    wall_s = time.perf_counter() - t_start

    rss_mb = get_rss_mb(server_pid) if server_pid is not None else 0.0

    # --- Slow-Loris / Fragmented 1-Byte-at-a-Time Non-Blocking Proof ---
    slow_req = f"GET /health HTTP/1.1\r\nHost: slowloris\r\nConnection: close\r\n\r\n".encode()
    slow_reader, slow_writer = await asyncio.wait_for(asyncio.open_connection(host, port), timeout=5.0)
    fast_lats_ms: list[float] = []
    slow_done_t = 0.0
    fast_done_t = 0.0

    async def slow_sender():
        nonlocal slow_done_t
        # Send first 12 bytes 1 byte every 50ms (600ms total while holding request half-open!)
        for i in range(12):
            slow_writer.write(slow_req[i : i + 1])
            await slow_writer.drain()
            await asyncio.sleep(0.05)
        # Send remaining bytes after fast clients have already completed
        slow_writer.write(slow_req[12:])
        await slow_writer.drain()
        code, _, body = await read_http_response(slow_reader)
        assert code == 200 and body == b"ok\n", f"slowloris failed: {code} {body!r}"
        slow_done_t = time.perf_counter()
        slow_writer.close()
        try:
            await slow_writer.wait_closed()
        except Exception:
            pass

    async def fast_probe(idx: int):
        # Small stagger inside the slow-loris pause window so slow socket is guaranteed mid-header
        await asyncio.sleep(0.08 + (idx % 4) * 0.02)
        t0 = time.perf_counter()
        fr, fw = await asyncio.wait_for(asyncio.open_connection(host, port), timeout=5.0)
        try:
            req = f"GET /health HTTP/1.1\r\nHost: fast{idx}\r\nConnection: close\r\n\r\n".encode()
            fw.write(req)
            await fw.drain()
            code, _, body = await read_http_response(fr)
            assert code == 200 and body == b"ok\n", f"fast probe {idx} failed: {code} {body!r}"
            fast_lats_ms.append((time.perf_counter() - t0) * 1000.0)
        finally:
            fw.close()
            try:
                await fw.wait_closed()
            except Exception:
                pass

    async def run_fast_group():
        nonlocal fast_done_t
        await asyncio.gather(*(fast_probe(i) for i in range(16)))
        fast_done_t = time.perf_counter()

    await asyncio.gather(slow_sender(), run_fast_group())
    assert fast_done_t < slow_done_t, (
        f"HEAD-OF-LINE BLOCKING DETECTED: fast probes finished AFTER slow-loris "
        f"({fast_done_t:.4f} >= {slow_done_t:.4f})"
    )

    # --- Anti-smuggling 400 Bad Request + 404 Not Found + Final /stats + Graceful /quit ---
    sr, sw = await asyncio.open_connection(host, port)
    sw.write(b"POST /echo HTTP/1.1\r\nHost: bad\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")
    await sw.drain()
    code, _, _ = await read_http_response(sr)
    assert code == 400, f"expected 400 on CL+TE smuggling, got {code}"
    sw.close()

    r404, w404 = await asyncio.open_connection(host, port)
    w404.write(b"GET /nope HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
    await w404.drain()
    code, _, body = await read_http_response(r404)
    assert code == 404 and body == b"not found\n", f"expected 404, got {code} {body!r}"
    w404.close()

    # Check final /stats before /quit
    rs, ws = await asyncio.open_connection(host, port)
    ws.write(b"GET /stats HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
    await ws.drain()
    code, _, body = await read_http_response(rs)
    assert code == 200
    final_stats = json.loads(body.decode())
    ws.close()

    assert final_stats["total_reqs"] >= n_clients * reqs_per_client + 18, final_stats
    assert final_stats["peak_conns"] >= n_clients // 2, f"expected high concurrency peak, got {final_stats}"
    assert final_stats["eagain_reads"] > 0, f"expected real EAGAIN non-blocking yields, got {final_stats}"

    # Graceful /quit
    rq, wq = await asyncio.open_connection(host, port)
    wq.write(b"GET /quit HTTP/1.1\r\nHost: x\r\n\r\n")
    await wq.drain()
    code, hdrs, body = await read_http_response(rq)
    assert code == 200 and body == b"bye\n" and hdrs.get("connection") == "close", (code, hdrs, body)
    wq.close()

    latencies_ms.sort()
    fast_lats_ms.sort()
    total_reqs = len(latencies_ms)
    p50 = latencies_ms[int(total_reqs * 0.50)]
    p99 = latencies_ms[min(total_reqs - 1, int(total_reqs * 0.99))]
    fast_p50 = fast_lats_ms[len(fast_lats_ms) // 2]
    fast_p99 = fast_lats_ms[-1]
    rps = total_reqs / wall_s
    return {
        "clients": n_clients,
        "total_reqs": total_reqs,
        "wall_s": wall_s,
        "rps": rps,
        "p50_ms": p50,
        "p99_ms": p99,
        "fast_during_slowloris_p50_ms": fast_p50,
        "fast_during_slowloris_p99_ms": fast_p99,
        "slowloris_headstart_ms": (slow_done_t - fast_done_t) * 1000.0,
        "rss_mb": rss_mb,
        "stats": final_stats,
    }


def wait_for_health_ready(host: str, port: int, timeout_s: float = 10.0):
    """Confirms the TCP endpoint (including Docker Desktop host port-forwarding) serves 200 /health."""
    deadline = time.monotonic() + timeout_s
    last_err = None
    while time.monotonic() < deadline:
        try:
            with socket.create_connection((host, port), timeout=1.0) as s:
                s.sendall(b"GET /health HTTP/1.1\r\nHost: probe\r\nConnection: close\r\n\r\n")
                resp = b""
                while b"\r\n\r\n" not in resp:
                    chunk = s.recv(256)
                    if not chunk:
                        break
                    resp += chunk
                if b"HTTP/1.1 200 OK" in resp:
                    return
        except OSError as e:
            last_err = e
        time.sleep(0.02)
    raise AssertionError(f"Endpoint {host}:{port} not reachable within {timeout_s}s: {last_err}")


def start_and_wait_ready(cmd: list[str], port: int, timeout_s: float = 15.0) -> subprocess.Popen:
    proc = subprocess.Popen(
        cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=REPO_ROOT,
    )
    deadline = time.monotonic() + timeout_s
    assert proc.stdout is not None
    line = proc.stdout.readline().decode("utf-8", "replace").strip()
    if not line.startswith(f"READY port={port}"):
        err = proc.stderr.read().decode("utf-8", "replace") if proc.stderr else ""
        proc.kill()
        raise AssertionError(f"Server did not emit READY port={port}: stdout={line!r} stderr={err!r}")
    assert time.monotonic() < deadline
    wait_for_health_ready("127.0.0.1", port, timeout_s=max(1.0, deadline - time.monotonic()))
    return proc


def validate_static_elf64(path: Path, expected_machine: int) -> tuple[int, int]:
    """Validates static zero-libc ELF64 header & program headers; returns (code_off, code_sz)."""
    data = path.read_bytes()
    assert len(data) >= 64, f"ELF too short: {len(data)}"
    assert data[0:4] == b"\x7fELF", f"bad ELF magic in {path}"
    assert data[4] == 2, f"not ELF64: class={data[4]}"
    assert data[5] == 1, f"not little-endian: data={data[5]}"
    e_type, e_machine, _e_ver, e_entry, e_phoff, _e_shoff, _e_flags, _e_ehsize, e_phentsize, e_phnum = struct.unpack_from(
        "<HHIQQQIHHH", data, 16
    )
    assert e_type == 2, f"expected ET_EXEC (2), got {e_type}"
    assert e_machine == expected_machine, f"expected e_machine={expected_machine}, got {e_machine}"
    assert e_entry > 0 and e_phnum >= 1

    code_off = 0
    code_sz = 0
    for i in range(e_phnum):
        off = e_phoff + i * e_phentsize
        p_type, p_flags, p_offset, p_vaddr, _p_paddr, p_filesz, p_memsz, _p_align = struct.unpack_from(
            "<IIQQQQQQ", data, off
        )
        # Must be 100% static (no PT_INTERP=3, no PT_DYNAMIC=2)
        assert p_type not in (2, 3), f"unexpected dynamic/interp phdr p_type={p_type} in static ELF"
        if p_type == 1 and (p_flags & 1) != 0:
            code_off = p_offset + (e_entry - p_vaddr)
            code_sz = p_filesz - (e_entry - p_vaddr)
    assert code_sz > 0, "no executable PT_LOAD segment found"
    return code_off, code_sz


def verify_llvm_mc_x86_64(elf_path: Path, code_off: int) -> tuple[int, int]:
    llvm_mc = shutil.which("llvm-mc") or "/opt/homebrew/opt/llvm/bin/llvm-mc"
    if not Path(llvm_mc).is_file():
        print("[warn] llvm-mc not found; skipping disassembly check")
        return -1, 0
    data = elf_path.read_bytes()
    # `.rodata` starts at `HEX_UPPER` (256 B) immediately preceding SHA-256 K0 (`0x428a2f98`)
    k0_off = data.index(struct.pack("<I", 0x428a2f98))
    ro_off = k0_off - 0x100
    assert ro_off > code_off and ((ro_off - code_off) & 15) == 0, f"unaligned .text end: {hex(ro_off)}"
    code = data[code_off:ro_off]
    hex_lines = []
    for i in range(0, len(code), 16):
        chunk = code[i : i + 16]
        hex_lines.append(" ".join(f"0x{b:02x}" for b in chunk))
    p = subprocess.run(
        [llvm_mc, "--disassemble", "--triple=x86_64-unknown-linux-gnu", "--show-encoding"],
        input=("\n".join(hex_lines) + "\n").encode(),
        capture_output=True,
        timeout=60,
    )
    stderr = p.stderr.decode("utf-8", "replace").strip()
    assert p.returncode == 0 and stderr == "", f"llvm-mc errors:\n{stderr[:1000]}"
    addr = 0
    insn_addrs: set[int] = set()
    rel_targets: list[tuple[int, int, str]] = []
    for ln in p.stdout.decode().splitlines():
        s = ln.strip()
        if not s or s.startswith(".") or "# encoding: [" not in s:
            continue
        nbytes = len(s.split("# encoding: [", 1)[1].split("]", 1)[0].split(","))
        insn_addrs.add(addr)
        body = s.split("#")[0].strip()
        parts = body.split()
        if len(parts) == 2 and (parts[0] in ("callq", "jmp") or parts[0].startswith("j")):
            try:
                rel = int(parts[1], 0)
                rel_targets.append((addr, addr + nbytes + rel, body))
            except ValueError:
                pass
        addr += nbytes
    assert addr == len(code), f"decoded {addr} != {len(code)}"
    bad_tgts = [(a, t, b) for (a, t, b) in rel_targets if t not in insn_addrs]
    assert not bad_tgts, f"bad x86-64 branch/call targets: {bad_tgts[:5]}"
    return len(insn_addrs), len(code)


def verify_ultra_elf_validators(ultrac: Path, lin_x64: Path, lin_a64: Path):
    """Runs pure-UltraLang `elf_validate_x86_64` & `elf_validate_arm64` via zero-`cc` `ultrac run --native`."""
    probe = WORK_DIR / "elf_validate_probe.ultra"
    probe.write_text(
        "use binfmt/elf\n"
        "use binfmt/x86_64\n"
        "io main ()\n"
        "  bx = file_read (arg_ptr 0) (arg_len 0)\n"
        "  ba = file_read (arg_ptr 1) (arg_len 1)\n"
        "  vx = elf_validate_x86_64 (bytes_ptr bx) (bytes_len bx)\n"
        "  va = elf_validate_arm64 (bytes_ptr ba) (bytes_len ba)\n"
        "  out = bytes_new 64\n"
        "  bytes_push out \"elf_validate_x86_64=\" 20\n"
        "  bytes_push_i64 out vx\n"
        "  bytes_push out \" elf_validate_arm64=\" 20\n"
        "  bytes_push_i64 out va\n"
        "  bytes_push_u8 out 10\n"
        "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
        "  if vx != 1 || va != 1; exit 1; end\n"
        "  return 0\n"
        "end\n"
    )
    p, _ = run(
        [str(ultrac), "run", "--native", str(probe), "--", str(lin_x64), str(lin_a64)],
        env=EMPTY_ENV,
    )
    out = p.stdout.decode().strip()
    assert out == "elf_validate_x86_64=1 elf_validate_arm64=1", f"unexpected validator output: {out!r}"
    return out


def main():
    print("=== 1. Bootstrap Zero-`cc` `ultrac_s3` (`env -i PATH=\"\"`) ===")
    ultrac = ensure_ultrac_s3()
    verify_nm_u_empty(ultrac)
    verify_codesign(ultrac)
    print(f"  ultrac_s3: {ultrac} ({ultrac.stat().st_size:,} B, nm -u EMPTY, codesign OK)")

    print("\n=== 2. Spock Formal Verification (`ext:0`, `exhaustive:true`) ===")
    p_chk, dt_chk = run([str(ultrac), "check", str(APP_DIR)], env=EMPTY_ENV)
    chk_out = p_chk.stdout.decode().strip()
    print(f"  ultrac check ({dt_chk*1000:.1f} ms): {chk_out}")
    assert "exhaustive:true" in chk_out and "states:167" in chk_out and "total:" in chk_out, chk_out

    host_ultra = REPO_ROOT / "target" / "release" / "ultra"
    if host_ultra.is_file():
        p_hchk, _ = run([str(host_ultra), "check", str(APP_DIR / "schema.ultra")])
        hchk_out = p_hchk.stdout.decode().strip()
        print(f"  host ultra check schema.ultra: {hchk_out}")
        assert "states:167, exhaustive:true" in hchk_out and "ext:0" in hchk_out, hchk_out

    print("\n=== 3. Zero-`cc` Native Inline Tests & DST Replay ===")
    p_tst, dt_tst = run([str(ultrac), "test", "--native", str(APP_DIR)], env=EMPTY_ENV)
    tst_out = p_tst.stdout.decode().strip()
    last_line = tst_out.splitlines()[-1]
    print(f"  ultrac test --native ({dt_tst*1000:.1f} ms): {last_line}")
    m_tst = re.search(r"(\d+)/(\d+) tests passed", last_line)
    assert m_tst and int(m_tst.group(1)) == int(m_tst.group(2)) and int(m_tst.group(1)) >= 59, tst_out

    print("\n=== 4. Zero-`cc` macOS ARM64 Build (`env -i PATH=\"\"`, `nm -u` EMPTY) ===")
    mac_bin = WORK_DIR / "ultrahttp_actors_macos"
    _, dt_bld = run([str(ultrac), "build", "--native", str(APP_DIR), "-o", str(mac_bin)], env=EMPTY_ENV)
    verify_nm_u_empty(mac_bin)
    verify_codesign(mac_bin)
    print(f"  built {mac_bin} in {dt_bld*1000:.1f} ms ({mac_bin.stat().st_size:,} B, nm -u EMPTY, codesign OK)")

    p_dst1, _ = run([str(mac_bin), "--dst", "77077"])
    p_dst2, _ = run([str(mac_bin), "--dst", "99991"])
    dst1 = p_dst1.stdout.decode().strip()
    dst2 = p_dst2.stdout.decode().strip()
    print(f"  DST seed=77077: {dst1}")
    print(f"  DST seed=99991: {dst2}")
    assert "DST OK" in dst1 and "replay=EXACT" in dst1 and "DST OK" in dst2 and "replay=EXACT" in dst2
    assert dst1 != dst2, "different DST seeds should produce distinct interleaving digests"

    print("\n=== 5. Live macOS ARM64 `kqueue` Concurrent HTTP/1.1 + Slow-Loris Stress ===")
    port = alloc_ephemeral_port()
    proc = start_and_wait_ready([str(mac_bin), str(port), "256"], port)
    try:
        mac_res = asyncio.run(run_concurrent_suite("127.0.0.1", port, proc.pid, n_clients=64, reqs_per_client=10))
        rc = proc.wait(timeout=5)
        assert rc == 0, f"server exited with non-zero rc={rc}"
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()

    print(
        f"  macOS kqueue: {mac_res['clients']} concurrent clients, {mac_res['total_reqs']} keep-alive reqs "
        f"in {mac_res['wall_s']*1000:.1f} ms ({mac_res['rps']:,.0f} req/s), "
        f"p50={mac_res['p50_ms']:.2f} ms, p99={mac_res['p99_ms']:.2f} ms, RSS={mac_res['rss_mb']:.2f} MB"
    )
    print(
        f"  Slow-loris proof: 16 fast probes completed {mac_res['slowloris_headstart_ms']:.1f} ms BEFORE slow-loris "
        f"(fast p50={mac_res['fast_during_slowloris_p50_ms']:.2f} ms, p99={mac_res['fast_during_slowloris_p99_ms']:.2f} ms)"
    )
    print(f"  Server stats: {mac_res['stats']}")
    assert mac_res["rss_mb"] < 8.0, f"RSS {mac_res['rss_mb']:.2f} MB exceeded 8 MB budget!"
    assert mac_res["fast_during_slowloris_p50_ms"] < 5.0, (
        f"fast probe latency too high during slow-loris: {mac_res['fast_during_slowloris_p50_ms']:.2f} ms"
    )

    print("\n=== 6. Cross-Platform Linux ELF64 Proof (x86-64 & ARM64) ===")
    lin_x64 = WORK_DIR / "ultrahttp_actors_linux_x86_64"
    lin_a64 = WORK_DIR / "ultrahttp_actors_linux_arm64"
    _, dt_x64 = run(
        [str(ultrac), "build", "--native", "--arch", "x86_64", "--os", "linux", str(APP_DIR), "-o", str(lin_x64)],
        env=EMPTY_ENV,
    )
    _, dt_a64 = run(
        [str(ultrac), "build", "--native", "--os", "linux", str(APP_DIR), "-o", str(lin_a64)],
        env=EMPTY_ENV,
    )
    x64_off, _x64_seg_sz = validate_static_elf64(lin_x64, expected_machine=62)
    a64_off, a64_sz = validate_static_elf64(lin_a64, expected_machine=183)
    val_out = verify_ultra_elf_validators(ultrac, lin_x64, lin_a64)
    x64_insns, x64_text_sz = verify_llvm_mc_x86_64(lin_x64, x64_off)
    print(f"  Pure-UltraLang ELF validators: {val_out}")
    print(
        f"  Linux x86-64 ELF64: {lin_x64.stat().st_size:,} B in {dt_x64*1000:.1f} ms "
        f"(static, e_machine=62, .text={x64_text_sz:,} B, llvm-mc 0 errors/0 bad-targets across {x64_insns:,} insns)"
    )
    print(
        f"  Linux ARM64  ELF64: {lin_a64.stat().st_size:,} B in {dt_a64*1000:.1f} ms "
        f"(static, e_machine=183, segment={a64_sz:,} B)"
    )

    # Live Docker `linux/amd64 alpine:3.20` proof (if Docker daemon available)
    docker_bin = shutil.which("docker")
    docker_ok = False
    if docker_bin:
        p_di, _ = run([docker_bin, "info"], check=False, timeout=10)
        docker_ok = p_di.returncode == 0
    if docker_ok:
        print("\n=== 7. LIVE Linux x86-64 `epoll` Proof Inside `docker --platform linux/amd64 alpine:3.20` ===")
        # 7a. Run --dst inside Linux x86-64 Alpine container (zero libc!)
        p_ldst, _ = run(
            [
                docker_bin, "run", "--rm", "--platform", "linux/amd64",
                "-v", f"{WORK_DIR}:/app:ro",
                "alpine:3.20", "/app/ultrahttp_actors_linux_x86_64", "--dst", "77077",
            ],
            timeout=30,
        )
        ldst_out = p_ldst.stdout.decode().strip()
        print(f"  Linux x86-64 Alpine DST: {ldst_out}")
        assert ldst_out == dst1, f"cross-arch DST digest mismatch: {ldst_out!r} != {dst1!r}"

        # 7b. Boot Linux x86-64 static ELF64 HTTP/1.1 server inside Alpine and hammer with 64 clients + slow-loris!
        dport = alloc_ephemeral_port()
        dproc = start_and_wait_ready(
            [
                docker_bin, "run", "--rm", "--platform", "linux/amd64",
                "-p", f"127.0.0.1:{dport}:{dport}",
                "-v", f"{WORK_DIR}:/app:ro",
                "alpine:3.20", "/app/ultrahttp_actors_linux_x86_64", str(dport), "256",
            ],
            dport,
            timeout_s=20.0,
        )
        try:
            lin_res = asyncio.run(run_concurrent_suite("127.0.0.1", dport, None, n_clients=64, reqs_per_client=10))
            drc = dproc.wait(timeout=10)
            assert drc == 0, f"Docker Linux server exited with rc={drc}"
        finally:
            if dproc.poll() is None:
                dproc.kill()
                dproc.wait()

        print(
            f"  Linux x86-64 Alpine epoll: {lin_res['clients']} concurrent clients, {lin_res['total_reqs']} keep-alive reqs "
            f"in {lin_res['wall_s']*1000:.1f} ms ({lin_res['rps']:,.0f} req/s), "
            f"p50={lin_res['p50_ms']:.2f} ms, p99={lin_res['p99_ms']:.2f} ms"
        )
        print(
            f"  Linux x86-64 slow-loris: 16 fast probes finished {lin_res['slowloris_headstart_ms']:.1f} ms BEFORE slow-loris "
            f"(fast p50={lin_res['fast_during_slowloris_p50_ms']:.2f} ms, p99={lin_res['fast_during_slowloris_p99_ms']:.2f} ms)"
        )
        print(f"  Linux x86-64 stats: {lin_res['stats']}")
    else:
        print("\n[info] Docker daemon unavailable; skipped live Alpine container test")

    print("\nALL ULTRAHTTP_ACTORS VERIFICATION GATES PASSED!")


if __name__ == "__main__":
    main()
