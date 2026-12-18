#!/usr/bin/env python3
"""End-to-end tests for examples/task_queue (Agent D)."""

import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path


class TQClient:
    def __init__(self, host, port, timeout=3.0):
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.buf = b""

    def send(self, line):
        self.sock.sendall(line.encode() + b"\n")

    def recv_line(self):
        while b"\n" not in self.buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise ConnectionError("server closed connection")
            self.buf += chunk
        line, self.buf = self.buf.split(b"\n", 1)
        return line.decode().rstrip("\r")

    def cmd(self, line):
        self.send(line)
        return self.recv_line()

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def free_port():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def connect_ready(host, port, deadline=5.0):
    end = time.time() + deadline
    last_err = None
    while time.time() < end:
        try:
            return TQClient(host, port)
        except OSError as exc:
            last_err = exc
            time.sleep(0.02)
    raise RuntimeError(f"server did not become ready: {last_err}")


def worker(host, port):
    c = connect_ready(host, port)
    assert c.cmd("PING") == "PONG"
    return c


def parse_job_id(resp):
    parts = resp.split()
    assert len(parts) == 2 and parts[0] == "JOB", f"expected JOB <id>, got {resp!r}"
    return int(parts[1])


def parse_lease(resp):
    assert resp.startswith("LEASED "), f"expected LEASED, got {resp!r}"
    parts = resp.split(" ", 4)
    assert len(parts) == 5, f"bad LEASED line: {resp!r}"
    return int(parts[1]), int(parts[2]), int(parts[3]), parts[4]


def parse_stats(resp):
    parts = resp.split()
    assert len(parts) == 10, f"bad STATS line: {resp!r}"
    assert parts[0] == "JOBS" and parts[2] == "WORKERS" and parts[4] == "LEASES"
    assert parts[6] == "ACKED" and parts[8] == "DEAD", f"bad STATS line: {resp!r}"
    return {
        "jobs": int(parts[1]),
        "workers": int(parts[3]),
        "leases": int(parts[5]),
        "acked": int(parts[7]),
        "dead": int(parts[9]),
    }


def main():
    ultra = sys.argv[1] if len(sys.argv) > 1 else "./target/release/ultra"
    root = Path(__file__).resolve().parents[2]
    tq_dir = Path(__file__).resolve().parent
    ultra_path = Path(ultra)
    if not ultra_path.is_absolute():
        ultra_path = (root / ultra_path).resolve()

    with tempfile.TemporaryDirectory(prefix="ultra-tq-") as tmp:
        exe = Path(tmp) / "ultra-tq"
        build = subprocess.run(
            [str(ultra_path), "build", str(tq_dir), "-o", str(exe)],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if build.returncode != 0:
            sys.stderr.write(build.stdout)
            sys.stderr.write(build.stderr)
            raise SystemExit(f"ultra build failed with code {build.returncode}")

        port = free_port()
        proc = subprocess.Popen(
            [str(exe), "--port", str(port), "--bind", "127.0.0.1"],
            cwd=root,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        clients = []
        try:
            host = "127.0.0.1"

            # 1. Priority ordering: higher priority leased first.
            c = worker(host, port)
            clients.append(c)
            low_id = parse_job_id(c.cmd("ENQUEUE 2 3 low-payload"))
            high_id = parse_job_id(c.cmd("ENQUEUE 9 3 high-payload"))
            jid, prio, att, payload = parse_lease(c.cmd("LEASE"))
            assert jid == high_id and prio == 9 and att == 1 and payload == "high-payload", (
                jid, prio, att, payload, high_id
            )
            assert c.cmd(f"ACK {jid}") == "OK"
            jid, prio, att, payload = parse_lease(c.cmd("LEASE"))
            assert jid == low_id and prio == 2 and att == 1 and payload == "low-payload"
            assert c.cmd(f"ACK {jid}") == "OK"
            c.close()
            clients.remove(c)

            # 2. Two concurrent workers: lease exclusivity and ACK ownership.
            w1 = worker(host, port)
            w2 = worker(host, port)
            clients.extend([w1, w2])
            job_a = parse_job_id(w1.cmd("ENQUEUE 5 3 job-A"))
            job_b = parse_job_id(w2.cmd("ENQUEUE 1 3 job-B"))
            jid_a, prio_a, att_a, payload_a = parse_lease(w1.cmd("LEASE"))
            assert jid_a == job_a and prio_a == 5 and payload_a == "job-A"
            resp_w2 = w2.cmd("LEASE")
            if resp_w2 != "EMPTY":
                jid_b, prio_b, att_b, payload_b = parse_lease(resp_w2)
                assert jid_b == job_b, f"w2 leased wrong job: {resp_w2!r}"
                assert payload_b == "job-B"
            assert w2.cmd(f"ACK {job_a}") == "ERR NOT_LEASED"
            assert w1.cmd(f"ACK {job_a}") == "OK"
            if resp_w2 != "EMPTY":
                assert w2.cmd(f"ACK {job_b}") == "OK"
            else:
                jid_b, prio_b, att_b, payload_b = parse_lease(w1.cmd("LEASE"))
                assert jid_b == job_b and payload_b == "job-B"
                assert w1.cmd(f"ACK {job_b}") == "OK"

            # 3. Worker disconnect auto-releases leased job for another worker.
            job_c = parse_job_id(w1.cmd("ENQUEUE 5 3 job-C"))
            jid_c, _, _, payload_c = parse_lease(w1.cmd("LEASE"))
            assert jid_c == job_c and payload_c == "job-C"
            w1.close()
            clients.remove(w1)
            end = time.time() + 3.0
            got_c = False
            while time.time() < end:
                resp = w2.cmd("LEASE")
                if resp != "EMPTY":
                    jid_c2, prio_c2, att_c2, payload_c2 = parse_lease(resp)
                    assert jid_c2 == job_c and payload_c2 == "job-C", resp
                    assert att_c2 == 2, f"expected second attempt after requeue, got {att_c2}"
                    assert w2.cmd(f"ACK {jid_c2}") == "OK"
                    got_c = True
                    break
                time.sleep(0.02)
            assert got_c, "disconnected worker's lease was not released"

            # 4. Lease TTL expiry: reaped and re-leased by another worker.
            w3 = worker(host, port)
            w4 = worker(host, port)
            clients.extend([w3, w4])
            job_d = parse_job_id(w3.cmd("ENQUEUE 5 3 job-D"))
            jid_d, prio_d, att_d, payload_d = parse_lease(w3.cmd("LEASE 150"))
            assert jid_d == job_d and payload_d == "job-D" and att_d == 1
            time.sleep(0.25)
            resp_d2 = w4.cmd("LEASE")
            jid_d2, prio_d2, att_d2, payload_d2 = parse_lease(resp_d2)
            assert jid_d2 == job_d and payload_d2 == "job-D", resp_d2
            assert att_d2 == 2, f"expected attempt 2 after TTL reap, got {att_d2}"
            assert w4.cmd(f"ACK {jid_d2}") == "OK"

            # 5. Dead-lettering after max_attempts NACKs.
            job_e = parse_job_id(w3.cmd("ENQUEUE 5 2 job-E"))
            jid_e, _, att_e, payload_e = parse_lease(w3.cmd("LEASE"))
            assert jid_e == job_e and payload_e == "job-E" and att_e == 1
            assert w3.cmd(f"NACK {jid_e}") == "REQUEUED"
            jid_e2, _, att_e2, payload_e2 = parse_lease(w4.cmd("LEASE"))
            assert jid_e2 == job_e and payload_e2 == "job-E" and att_e2 == 2
            assert w4.cmd(f"NACK {jid_e2}") == "DEADLETTERED"
            assert w3.cmd(f"NACK {jid_e}") == "ERR NOT_LEASED"

            # 6. STATS and SHUTDOWN.
            stats = parse_stats(w3.cmd("STATS"))
            assert stats["jobs"] == 7, stats
            assert stats["leases"] == 0, stats
            assert stats["acked"] == 6, stats
            assert stats["dead"] == 1, stats
            assert stats["workers"] >= 2, stats

            assert w4.cmd("SHUTDOWN") == "BYE"
            w4.close()
            clients.remove(w4)
            proc.wait(timeout=5)
            assert proc.returncode == 0, f"server exited with {proc.returncode}"
        finally:
            for c in clients:
                c.close()
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)

    print("task_queue e2e passed")


if __name__ == "__main__":
    main()
