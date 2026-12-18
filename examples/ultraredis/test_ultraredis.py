#!/usr/bin/env python3
"""End-to-end TCP RESP2 test suite & throughput benchmark for examples/ultraredis."""

import concurrent.futures
import os
import re
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time


class RespError(Exception):
    """Represents a RESP2 `-ERR ...` / `-WRONGTYPE ...` error reply."""


class SimpleStr(str):
    """Distinguishes RESP2 simple strings (`+OK`) from bulk strings (`$2\\r\\nOK`)."""


def encode_cmd(*args) -> bytes:
    parts = [f"*{len(args)}\r\n".encode("ascii")]
    for a in args:
        b = a if isinstance(a, bytes) else str(a).encode("utf-8")
        parts.append(f"${len(b)}\r\n".encode("ascii"))
        parts.append(b)
        parts.append(b"\r\n")
    return b"".join(parts)


def read_line_with_timeout(stream, timeout_s=5.0):
    fd = stream.fileno()
    buf = bytearray()
    deadline = time.monotonic() + timeout_s
    while True:
        rem = deadline - time.monotonic()
        if rem <= 0:
            raise TimeoutError(f"Timed out waiting for line; got: {bytes(buf)!r}")
        r, _, _ = select.select([fd], [], [], rem)
        if not r:
            continue
        ch = os.read(fd, 1)
        if not ch:
            return bytes(buf).decode("utf-8", errors="replace")
        buf.extend(ch)
        if ch == b"\n":
            return bytes(buf).decode("utf-8", errors="replace")


def stop_proc(proc, force=False):
    if proc is None:
        return
    if proc.poll() is None:
        if force:
            proc.kill()
        else:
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


def start_ultraredis(bin_path, aof_path=None, max_cmds=None):
    cmd = [bin_path, "--port", "0"]
    if aof_path is not None:
        cmd += ["--aof", aof_path]
    if max_cmds is not None:
        cmd += ["--max-cmds", str(max_cmds)]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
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


def find_free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def start_redis_server(redis_bin):
    port = find_free_port()
    proc = subprocess.Popen(
        [redis_bin, "--port", str(port), "--save", "", "--appendonly", "no", "--loglevel", "warning"],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        try:
            s = socket.create_connection(("127.0.0.1", port), timeout=0.2)
            s.close()
            return proc, port
        except OSError:
            if proc.poll() is not None:
                raise RuntimeError("redis-server exited early")
    stop_proc(proc)
    raise TimeoutError("Timed out waiting for redis-server")


class RespConn:
    """Zero-dependency raw TCP RESP2 client with pipelining support."""

    def __init__(self, host, port, timeout=5.0):
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.buf = bytearray()
        self.pos = 0

    def close(self):
        try:
            self.sock.close()
        except Exception:
            pass

    def _fill(self):
        if self.pos > 0:
            if self.pos == len(self.buf):
                self.buf.clear()
            else:
                del self.buf[: self.pos]
            self.pos = 0
        chunk = self.sock.recv(65536)
        if not chunk:
            raise EOFError("Unexpected EOF from Redis server")
        self.buf.extend(chunk)

    def _read_line(self) -> bytes:
        while True:
            idx = self.buf.find(b"\r\n", self.pos)
            if idx != -1:
                line = bytes(self.buf[self.pos : idx])
                self.pos = idx + 2
                return line
            self._fill()

    def _read_exact(self, n: int) -> bytes:
        while len(self.buf) - self.pos < n:
            self._fill()
        data = bytes(self.buf[self.pos : self.pos + n])
        self.pos += n
        return data

    def read_reply(self):
        line = self._read_line()
        if not line:
            raise ValueError("Empty RESP line")
        prefix = line[:1]
        payload = line[1:]
        if prefix == b"+":
            return SimpleStr(payload.decode("utf-8"))
        if prefix == b"-":
            return RespError(payload.decode("utf-8", errors="replace"))
        if prefix == b":":
            return int(payload)
        if prefix == b"$":
            n = int(payload)
            if n == -1:
                return None
            data = self._read_exact(n)
            crlf = self._read_exact(2)
            if crlf != b"\r\n":
                raise ValueError(f"Expected CRLF after bulk string, got {crlf!r}")
            return data
        if prefix == b"*":
            n = int(payload)
            if n == -1:
                return None
            return [self.read_reply() for _ in range(n)]
        raise ValueError(f"Unknown RESP2 prefix: {line!r}")

    def cmd(self, *args):
        self.sock.sendall(encode_cmd(*args))
        return self.read_reply()

    def pipeline(self, cmds):
        payload = b"".join(encode_cmd(*c) for c in cmds)
        self.sock.sendall(payload)
        return [self.read_reply() for _ in range(len(cmds))]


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

    print(f"Running E2E TCP RESP2 tests against {bin_path}...")

    proc, port = start_ultraredis(bin_path)
    try:
        c = RespConn("127.0.0.1", port)
        try:
            # 1. PING & case-insensitive command names
            r1 = c.cmd("PING")
            r2 = c.cmd("ping", "hello world")
            r3 = c.cmd("PiNg")
            check(
                "PING [msg] & case-insensitive dispatch",
                isinstance(r1, SimpleStr) and r1 == "PONG" and r2 == b"hello world" and r3 == "PONG",
                f"r1={r1!r} r2={r2!r} r3={r3!r}",
            )

            # 2. ECHO including empty & binary bytes
            bin_val = b"\x00\x01\r\nhello\xff\xfe"
            e1 = c.cmd("ECHO", "ultralang")
            e2 = c.cmd("echo", "")
            e3 = c.cmd("ECHO", bin_val)
            check(
                "ECHO (text, empty, binary CRLF+NUL safe)",
                e1 == b"ultralang" and e2 == b"" and e3 == bin_val,
                f"e1={e1!r} e2={e2!r} e3={e3!r}",
            )

            # 3. Inline protocol commands
            c.sock.sendall(b"PING\r\nSET inline_k inline_v\r\nGET inline_k\r\n")
            i1 = c.read_reply()
            i2 = c.read_reply()
            i3 = c.read_reply()
            check(
                "Inline commands (PING, SET, GET)",
                i1 == "PONG" and i2 == "OK" and i3 == b"inline_v",
                f"i=({i1!r},{i2!r},{i3!r})",
            )

            # 4. SET / GET basic, overwrite, missing, empty, binary
            s1 = c.cmd("SET", "k1", "v1")
            g1 = c.cmd("GET", "k1")
            s2 = c.cmd("SET", "k1", "v2")
            g2 = c.cmd("GET", "k1")
            g_miss = c.cmd("GET", "no_such_key")
            c.cmd("SET", "empty_k", "")
            g_emp = c.cmd("GET", "empty_k")
            c.cmd("SET", "bin_k", bin_val)
            g_bin = c.cmd("GET", "bin_k")
            check(
                "SET/GET (basic, overwrite, nil, empty, binary)",
                s1 == "OK" and g1 == b"v1" and s2 == "OK" and g2 == b"v2"
                and g_miss is None and g_emp == b"" and g_bin == bin_val,
                f"g1={g1!r} g2={g2!r} g_miss={g_miss!r} g_emp={g_emp!r}",
            )

            # 5. SET NX
            nx1 = c.cmd("SET", "nx_key", "first", "NX")
            nx2 = c.cmd("SET", "nx_key", "second", "nx")
            nxg = c.cmd("GET", "nx_key")
            check(
                "SET NX (sets if absent, returns nil if present)",
                nx1 == "OK" and nx2 is None and nxg == b"first",
                f"nx1={nx1!r} nx2={nx2!r} nxg={nxg!r}",
            )

            # 6. SET XX
            xx1 = c.cmd("SET", "xx_missing", "v", "XX")
            xx2 = c.cmd("SET", "nx_key", "updated", "xx")
            xxg = c.cmd("GET", "nx_key")
            check(
                "SET XX (nil if absent, overwrites if present)",
                xx1 is None and xx2 == "OK" and xxg == b"updated",
                f"xx1={xx1!r} xx2={xx2!r} xxg={xxg!r}",
            )

            # 7. SET EX / PX options & validation errors
            ex_ok = c.cmd("SET", "ex_key", "val", "EX", "30")
            ex_ttl = c.cmd("TTL", "ex_key")
            px_ok = c.cmd("SET", "px_key", "val", "PX", "15000", "NX")
            px_pttl = c.cmd("PTTL", "px_key")
            bad_ex = c.cmd("SET", "bad", "v", "EX", "0")
            bad_conflict = c.cmd("SET", "bad", "v", "NX", "XX")
            check(
                "SET EX/PX + option validation",
                ex_ok == "OK" and 25 <= ex_ttl <= 30
                and px_ok == "OK" and 10000 <= px_pttl <= 15000
                and isinstance(bad_ex, RespError) and isinstance(bad_conflict, RespError),
                f"ex_ttl={ex_ttl} px_pttl={px_pttl} bad_ex={bad_ex!r} bad_conflict={bad_conflict!r}",
            )

            # 8. DEL & EXISTS
            c.cmd("SET", "d1", "1")
            c.cmd("SET", "d2", "2")
            ex_cnt = c.cmd("EXISTS", "d1", "d2", "d1", "missing_d")
            del_cnt = c.cmd("DEL", "d1", "d2", "missing_d")
            ex_after = c.cmd("EXISTS", "d1", "d2")
            check(
                "EXISTS & DEL (multi-key, repeated & missing)",
                ex_cnt == 3 and del_cnt == 2 and ex_after == 0,
                f"ex={ex_cnt} del={del_cnt} after={ex_after}",
            )

            # 9. INCR & DECR (missing key, positive, negative, GET string representation)
            ic1 = c.cmd("INCR", "ctr")
            ic2 = c.cmd("INCR", "ctr")
            dc1 = c.cmd("DECR", "ctr")
            dc2 = c.cmd("DECR", "ctr")
            dc3 = c.cmd("DECR", "ctr")
            gc = c.cmd("GET", "ctr")
            check(
                "INCR/DECR (init from 0, negative values, GET as string)",
                ic1 == 1 and ic2 == 2 and dc1 == 1 and dc2 == 0 and dc3 == -1 and gc == b"-1",
                f"seq=({ic1},{ic2},{dc1},{dc2},{dc3}) get={gc!r}",
            )

            # 10. INCRBY & DECRBY (including string-to-int promotion)
            c.cmd("SET", "num_str", "100")
            ib1 = c.cmd("INCRBY", "num_str", "25")
            db1 = c.cmd("DECRBY", "num_str", "40")
            ib2 = c.cmd("INCRBY", "num_str", "-10")
            gn = c.cmd("GET", "num_str")
            check(
                "INCRBY/DECRBY (string promotion & signed deltas)",
                ib1 == 125 and db1 == 85 and ib2 == 75 and gn == b"75",
                f"ib1={ib1} db1={db1} ib2={ib2} gn={gn!r}",
            )

            # 11. INCR error cases (non-integer string, overflow, bad delta)
            c.cmd("SET", "not_a_num", "abc123")
            err_str = c.cmd("INCR", "not_a_num")
            c.cmd("SET", "max_i64", "9223372036854775807")
            err_ovf = c.cmd("INCR", "max_i64")
            err_delta = c.cmd("INCRBY", "ctr", "xyz")
            check(
                "INCR/INCRBY errors (non-integer string, i64 overflow, bad delta)",
                isinstance(err_str, RespError) and isinstance(err_ovf, RespError) and isinstance(err_delta, RespError),
                f"err_str={err_str!r} err_ovf={err_ovf!r} err_delta={err_delta!r}",
            )

            # 12. APPEND & STRLEN (new key, string key, int-encoded counter key)
            a1 = c.cmd("APPEND", "app_k", "hello")
            a2 = c.cmd("APPEND", "app_k", " world")
            ag = c.cmd("GET", "app_k")
            sl1 = c.cmd("STRLEN", "app_k")
            sl_miss = c.cmd("STRLEN", "no_such_strlen")
            # Append to int counter key ("75" -> "75px")
            sl_int = c.cmd("STRLEN", "num_str")
            a_int = c.cmd("APPEND", "num_str", "px")
            g_int = c.cmd("GET", "num_str")
            check(
                "APPEND & STRLEN (new, string, missing, int-counter promotion)",
                a1 == 5 and a2 == 11 and ag == b"hello world" and sl1 == 11
                and sl_miss == 0 and sl_int == 2 and a_int == 4 and g_int == b"75px",
                f"a=({a1},{a2},{ag!r}) sl=({sl1},{sl_miss},{sl_int}) a_int=({a_int},{g_int!r})",
            )

            # 13. MSET & MGET (including int keys, missing keys, odd arity error)
            ms = c.cmd("MSET", "mk1", "mv1", "mk2", "mv2", "mk3", "mv3")
            mg = c.cmd("MGET", "mk1", "missing_m", "mk2", "ctr", "mk3")
            ms_err = c.cmd("MSET", "odd_k")
            check(
                "MSET & MGET (multi-get, nil, counter key, arity check)",
                ms == "OK" and mg == [b"mv1", None, b"mv2", b"-1", b"mv3"] and isinstance(ms_err, RespError),
                f"ms={ms!r} mg={mg!r} ms_err={ms_err!r}",
            )

            # 14. GETSET (missing, existing string, existing counter, clears TTL)
            gs1 = c.cmd("GETSET", "gs_key", "first")
            gs2 = c.cmd("GETSET", "gs_key", "second")
            gs_cur = c.cmd("GET", "gs_key")
            c.cmd("INCR", "gs_ctr")
            gs3 = c.cmd("GETSET", "gs_ctr", "reset")
            gs_ctr_cur = c.cmd("GET", "gs_ctr")
            check(
                "GETSET (nil -> old string -> counter -> new value)",
                gs1 is None and gs2 == b"first" and gs_cur == b"second"
                and gs3 == b"1" and gs_ctr_cur == b"reset",
                f"gs=({gs1!r},{gs2!r},{gs_cur!r},{gs3!r},{gs_ctr_cur!r})",
            )

            # 15. EXPIRE, TTL, PEXPIRE, PTTL, PERSIST
            c.cmd("SET", "ttl_k", "alive")
            t_noexp = c.cmd("TTL", "ttl_k")
            t_miss = c.cmd("TTL", "no_ttl_k")
            ex_miss = c.cmd("EXPIRE", "no_ttl_k", "10")
            ex_set = c.cmd("EXPIRE", "ttl_k", "20")
            t_val = c.cmd("TTL", "ttl_k")
            pt_val = c.cmd("PTTL", "ttl_k")
            per1 = c.cmd("PERSIST", "ttl_k")
            per2 = c.cmd("PERSIST", "ttl_k")
            t_after_per = c.cmd("TTL", "ttl_k")
            # PEXPIRE <= 0 immediately deletes key
            c.cmd("SET", "imm_del", "x")
            imm_r = c.cmd("PEXPIRE", "imm_del", "0")
            imm_g = c.cmd("GET", "imm_del")
            check(
                "EXPIRE/PEXPIRE/TTL/PTTL/PERSIST & non-positive delete",
                t_noexp == -1 and t_miss == -2 and ex_miss == 0 and ex_set == 1
                and 15 <= t_val <= 20 and 15000 <= pt_val <= 20000
                and per1 == 1 and per2 == 0 and t_after_per == -1
                and imm_r == 1 and imm_g is None,
                f"t=({t_noexp},{t_miss},{t_val},{pt_val}) per=({per1},{per2},{t_after_per}) imm=({imm_r},{imm_g!r})",
            )

            # 16. Actual TTL expiration via PX 60ms
            c.cmd("SET", "ephemeral", "soon_gone", "PX", "60")
            before_exp = c.cmd("GET", "ephemeral")
            pttl_init = c.cmd("PTTL", "ephemeral")
            exp_deadline = time.monotonic() + 1.0
            after_exp = before_exp
            while time.monotonic() < exp_deadline:
                after_exp = c.cmd("GET", "ephemeral")
                if after_exp is None:
                    break
            ttl_gone = c.cmd("TTL", "ephemeral")
            ex_gone = c.cmd("EXISTS", "ephemeral")
            check(
                "Actual TTL expiration (PX 60ms -> expires lazily to nil / -2)",
                before_exp == b"soon_gone" and pttl_init > 0
                and after_exp is None and ttl_gone == -2 and ex_gone == 0,
                f"before={before_exp!r} pttl={pttl_init} after={after_exp!r} ttl={ttl_gone} ex={ex_gone}",
            )

            # 17. DBSIZE, FLUSHDB, INFO
            db_before = c.cmd("DBSIZE")
            info_txt = c.cmd("INFO")
            fl = c.cmd("FLUSHDB")
            db_after = c.cmd("DBSIZE")
            check(
                "DBSIZE, INFO & FLUSHDB",
                db_before >= 10 and isinstance(info_txt, bytes) and b"ultraredis" in info_txt
                and b"# Keyspace" in info_txt and fl == "OK" and db_after == 0,
                f"before={db_before} fl={fl!r} after={db_after}",
            )

            # 18. HSET & HGET (single, multi-field, update returns 0 new)
            hs1 = c.cmd("HSET", "user:1", "name", "alice")
            hs2 = c.cmd("HSET", "user:1", "role", "admin", "name", "alice2", "age", "30")
            hg1 = c.cmd("HGET", "user:1", "name")
            hg2 = c.cmd("HGET", "user:1", "role")
            hg_miss = c.cmd("HGET", "user:1", "nope")
            hg_nokey = c.cmd("HGET", "user:999", "name")
            check(
                "HSET & HGET (multi-field, update count, nil on missing)",
                hs1 == 1 and hs2 == 2 and hg1 == b"alice2" and hg2 == b"admin"
                and hg_miss is None and hg_nokey is None,
                f"hs=({hs1},{hs2}) hg=({hg1!r},{hg2!r},{hg_miss!r},{hg_nokey!r})",
            )

            # 19. HEXISTS, HLEN, HGETALL
            he1 = c.cmd("HEXISTS", "user:1", "role")
            he0 = c.cmd("HEXISTS", "user:1", "missing")
            he_nk = c.cmd("HEXISTS", "user:999", "role")
            hl = c.cmd("HLEN", "user:1")
            hl_nk = c.cmd("HLEN", "user:999")
            hga = c.cmd("HGETALL", "user:1")
            hga_dict = {hga[i]: hga[i + 1] for i in range(0, len(hga), 2)}
            hga_nk = c.cmd("HGETALL", "user:999")
            check(
                "HEXISTS, HLEN & HGETALL",
                he1 == 1 and he0 == 0 and he_nk == 0 and hl == 3 and hl_nk == 0
                and hga_dict == {b"name": b"alice2", b"role": b"admin", b"age": b"30"}
                and hga_nk == [],
                f"he=({he1},{he0},{he_nk}) hl=({hl},{hl_nk}) hga={hga_dict!r}",
            )

            # 20. HDEL & auto-delete empty hash
            hd1 = c.cmd("HDEL", "user:1", "role", "nope")
            hl_mid = c.cmd("HLEN", "user:1")
            hd2 = c.cmd("HDEL", "user:1", "name", "age")
            ex_h = c.cmd("EXISTS", "user:1")
            check(
                "HDEL (multi-field & auto-delete empty hash key)",
                hd1 == 1 and hl_mid == 2 and hd2 == 2 and ex_h == 0,
                f"hd=({hd1},{hd2}) mid={hl_mid} ex={ex_h}",
            )

            # 21. Hash WRONGTYPE checks & DEL + overwrite cleanup (no ghost fields)
            c.cmd("SET", "str_only", "hello")
            c.cmd("HSET", "hash_only", "f", "v", "f2", "v2")
            wt1 = c.cmd("HSET", "str_only", "f", "v")
            wt2 = c.cmd("HGET", "str_only", "f")
            wt3 = c.cmd("GET", "hash_only")
            wt4 = c.cmd("INCR", "hash_only")
            c.cmd("HSET", "ghost_h", "old1", "1", "old2", "2")
            c.cmd("SET", "ghost_h", "now_a_string")
            gh_str = c.cmd("GET", "ghost_h")
            c.cmd("DEL", "ghost_h")
            c.cmd("HSET", "ghost_h", "fresh", "ok")
            gh_all = c.cmd("HGETALL", "ghost_h")
            check(
                "Hash WRONGTYPE & overwrite/DEL cleanup (zero ghost fields)",
                all(isinstance(x, RespError) and "WRONGTYPE" in str(x) for x in (wt1, wt2, wt3, wt4))
                and gh_str == b"now_a_string" and gh_all == [b"fresh", b"ok"],
                f"wt=({wt1!r},{wt2!r},{wt3!r},{wt4!r}) gh_str={gh_str!r} gh_all={gh_all!r}",
            )

            # 22. LPUSH, RPUSH, LLEN
            lp = c.cmd("LPUSH", "mylist", "a", "b", "c")  # -> [c, b, a]
            rp = c.cmd("RPUSH", "mylist", "d", "e")       # -> [c, b, a, d, e]
            ll = c.cmd("LLEN", "mylist")
            ll_nk = c.cmd("LLEN", "no_list")
            check(
                "LPUSH, RPUSH & LLEN (multi-arg ordering)",
                lp == 3 and rp == 5 and ll == 5 and ll_nk == 0,
                f"lp={lp} rp={rp} ll={ll} ll_nk={ll_nk}",
            )

            # 23. LRANGE (full, positive, negative indices, out-of-bounds, inverted, missing)
            lr_all = c.cmd("LRANGE", "mylist", "0", "-1")
            lr_sub = c.cmd("LRANGE", "mylist", "1", "3")
            lr_neg = c.cmd("LRANGE", "mylist", "-3", "-1")
            lr_oob = c.cmd("LRANGE", "mylist", "-100", "100")
            lr_inv = c.cmd("LRANGE", "mylist", "3", "1")
            lr_nk = c.cmd("LRANGE", "no_list", "0", "-1")
            check(
                "LRANGE (0 -1, slice, negative indices, clamping, inverted)",
                lr_all == [b"c", b"b", b"a", b"d", b"e"]
                and lr_sub == [b"b", b"a", b"d"]
                and lr_neg == [b"a", b"d", b"e"]
                and lr_oob == [b"c", b"b", b"a", b"d", b"e"]
                and lr_inv == [] and lr_nk == [],
                f"all={lr_all!r} sub={lr_sub!r} neg={lr_neg!r} oob={lr_oob!r}",
            )

            # 24. LPOP, RPOP & auto-delete empty list
            p1 = c.cmd("LPOP", "mylist")  # c
            p2 = c.cmd("RPOP", "mylist")  # e
            p3 = c.cmd("LPOP", "mylist")  # b
            p4 = c.cmd("RPOP", "mylist")  # d
            p5 = c.cmd("LPOP", "mylist")  # a
            p6 = c.cmd("LPOP", "mylist")  # None
            ex_l = c.cmd("EXISTS", "mylist")
            check(
                "LPOP/RPOP (FIFO/LIFO order & auto-delete empty list)",
                p1 == b"c" and p2 == b"e" and p3 == b"b" and p4 == b"d"
                and p5 == b"a" and p6 is None and ex_l == 0,
                f"pops=({p1!r},{p2!r},{p3!r},{p4!r},{p5!r},{p6!r}) ex={ex_l}",
            )

            # 25. List WRONGTYPE checks & handle recycling
            c.cmd("RPUSH", "list_only", "x")
            lwt1 = c.cmd("LPUSH", "str_only", "x")
            lwt2 = c.cmd("LRANGE", "hash_only", "0", "-1")
            lwt3 = c.cmd("GET", "list_only")
            # Delete & recreate list to exercise free_lists pool
            c.cmd("DEL", "list_only")
            c.cmd("RPUSH", "list_only", "fresh1", "fresh2")
            lr_fresh = c.cmd("LRANGE", "list_only", "0", "-1")
            check(
                "List WRONGTYPE & recycled list cleanliness",
                all(isinstance(x, RespError) and "WRONGTYPE" in str(x) for x in (lwt1, lwt2, lwt3))
                and lr_fresh == [b"fresh1", b"fresh2"],
                f"lwt=({lwt1!r},{lwt2!r},{lwt3!r}) fresh={lr_fresh!r}",
            )

            # 26. KEYS glob patterns (*, prefix*, ?, [a-z], excludes expired)
            c.cmd("FLUSHDB")
            c.cmd("MSET", "user:1", "a", "user:2", "b", "user:10", "c", "session:x", "d", "k1", "1", "k5", "5")
            c.cmd("SET", "user:exp", "gone", "PX", "40")
            dl = time.monotonic() + 1.0
            while time.monotonic() < dl:
                if c.cmd("GET", "user:exp") is None:
                    break
            k_all = set(c.cmd("KEYS", "*"))
            k_usr = set(c.cmd("KEYS", "user:*"))
            k_q = set(c.cmd("KEYS", "user:?"))
            k_cls = set(c.cmd("KEYS", "k[1-3]"))
            k_none = c.cmd("KEYS", "nomatch*")
            check(
                "KEYS glob patterns (*, prefix*, ?, [1-3], excludes expired)",
                k_all == {b"user:1", b"user:2", b"user:10", b"session:x", b"k1", b"k5"}
                and k_usr == {b"user:1", b"user:2", b"user:10"}
                and k_q == {b"user:1", b"user:2"}
                and k_cls == {b"k1"}
                and k_none == [],
                f"all={k_all!r} usr={k_usr!r} q={k_q!r} cls={k_cls!r}",
            )

            # 27. Unknown command & arity errors
            u_err = c.cmd("NO_SUCH_CMD", "1")
            a_err = c.cmd("GET")
            check(
                "Unknown command & arity error responses",
                isinstance(u_err, RespError) and "unknown command" in str(u_err).lower()
                and isinstance(a_err, RespError) and "wrong number of arguments" in str(a_err).lower(),
                f"u={u_err!r} a={a_err!r}",
            )

            # 28. Large pipelined batch: 500 commands in ONE TCP sendall()
            c.cmd("FLUSHDB")
            pipe_cmds = []
            for i in range(200):
                pipe_cmds.append(("SET", f"pk:{i}", f"pv:{i}"))
            for i in range(100):
                pipe_cmds.append(("INCR", "pipe_ctr"))
            for i in range(200):
                pipe_cmds.append(("GET", f"pk:{i}"))
            assert len(pipe_cmds) == 500
            replies = c.pipeline(pipe_cmds)
            pipe_ok = (
                len(replies) == 500
                and all(replies[i] == "OK" for i in range(200))
                and all(replies[200 + i] == i + 1 for i in range(100))
                and all(replies[300 + i] == f"pv:{i}".encode() for i in range(200))
            )
            check("Large pipelined batch: 500 commands in 1 TCP send", pipe_ok, f"len={len(replies)}")

            # 29. Split TCP frame (1 command sent across 3 separate TCP writes)
            raw_split = encode_cmd("SET", "split_key", "split_value_12345")
            c.sock.sendall(raw_split[:7])
            c.sock.sendall(raw_split[7:19])
            c.sock.sendall(raw_split[19:])
            sp_r = c.read_reply()
            sp_g = c.cmd("GET", "split_key")
            check(
                "Split TCP frame across 3 partial writes",
                sp_r == "OK" and sp_g == b"split_value_12345",
                f"sp_r={sp_r!r} sp_g={sp_g!r}",
            )

            # 30. QUIT closes client connection cleanly; second client sees persisted state
            q_r = c.cmd("QUIT")
            eof_after_quit = c.sock.recv(16)
        finally:
            c.close()

        c2 = RespConn("127.0.0.1", port)
        try:
            c2_val = c2.cmd("GET", "split_key")
            c2_ctr = c2.cmd("GET", "pipe_ctr")
        finally:
            c2.close()
        check(
            "QUIT closes socket cleanly & sequential client 2 reads state",
            q_r == "OK" and eof_after_quit == b"" and c2_val == b"split_value_12345" and c2_ctr == b"100",
            f"q={q_r!r} eof={eof_after_quit!r} v={c2_val!r} ctr={c2_ctr!r}",
        )

        # 31. Concurrent idle/partial-frame client non-blocking test:
        # Client A holds an incomplete RESP2 frame open while 8 concurrent worker threads
        # each execute 100 SET/GET/INCR cycles (800 atomic INCRs total) simultaneously,
        # then Client A completes its frame and receives b"800".
        prep = RespConn("127.0.0.1", port)
        try:
            prep.cmd("FLUSHDB")
        finally:
            prep.close()

        client_a = RespConn("127.0.0.1", port, timeout=5.0)
        conc_ok = False
        conc_detail = ""
        try:
            # Send partial RESP2 frame: `*2\r\n$3\r\nGET\r\n` (missing key bulk string)
            client_a.sock.sendall(b"*2\r\n$3\r\nGET\r\n")
            start_barrier = threading.Barrier(8)

            def concurrent_worker(wid: int):
                wc = RespConn("127.0.0.1", port, timeout=10.0)
                try:
                    start_barrier.wait(timeout=5.0)
                    for j in range(100):
                        k = f"w{wid}:k{j}"
                        v = f"val_{wid}_{j}".encode()
                        rs = wc.cmd("SET", k, v)
                        if rs != "OK":
                            return f"worker {wid} iter {j}: SET -> {rs!r}"
                        rg = wc.cmd("GET", k)
                        if rg != v:
                            return f"worker {wid} iter {j}: GET -> {rg!r} != {v!r}"
                        ri = wc.cmd("INCR", "counter")
                        if not isinstance(ri, int) or ri < 1:
                            return f"worker {wid} iter {j}: INCR -> {ri!r}"
                    return None
                finally:
                    wc.close()

            t0 = time.perf_counter()
            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as ex:
                futs = [ex.submit(concurrent_worker, wid) for wid in range(8)]
                errs = [f.result(timeout=15.0) for f in futs]
            elapsed_ms = (time.perf_counter() - t0) * 1000.0
            errs = [e for e in errs if e is not None]

            # Complete Client A's partial frame and verify exact atomic INCR total == b"800"
            client_a.sock.sendall(b"$7\r\ncounter\r\n")
            final_reply = client_a.read_reply()
            conc_ok = len(errs) == 0 and final_reply == b"800"
            conc_detail = f"errs={errs} final_reply={final_reply!r} elapsed={elapsed_ms:.1f}ms"
        finally:
            client_a.close()
        check(
            "Concurrent idle/partial-frame non-blocking: 8 threads x 100 SET/GET/INCR (atomic=800) + finish partial -> b'800'",
            conc_ok,
            conc_detail,
        )

        # 32. Concurrent O(1) swap-remove compaction & buffer-pool reuse with multiple partial-frame clients:
        # Open clients in sequence, close earlier slots so later clients with buffered partial frames
        # are swap-removed into lower indices, then finish their frames and verify exact replies.
        swap_ok = False
        swap_detail = ""
        c_drop1 = RespConn("127.0.0.1", port, timeout=5.0)
        c_drop2 = RespConn("127.0.0.1", port, timeout=5.0)
        c_hold1 = RespConn("127.0.0.1", port, timeout=5.0)
        c_hold2 = RespConn("127.0.0.1", port, timeout=5.0)
        try:
            c_drop1.cmd("SET", "swap_key", "alive_after_swap")
            c_drop2.cmd("PING")
            # Buffer partial frames on higher-indexed clients before closing lower-indexed clients
            c_hold1.sock.sendall(b"*2\r\n$3\r\nGET\r\n$8\r\nswap_")
            c_hold2.sock.sendall(b"*2\r\n$4\r\nECHO\r\n$7\r\ncom")
            # Close c_drop1 and c_drop2 via QUIT to trigger O(1) swap-remove of c_hold1/c_hold2
            q1 = c_drop1.cmd("QUIT")
            q2 = c_drop2.cmd("QUIT")
            c_drop1.close()
            c_drop2.close()
            # Open a fresh client (reuses freed pooled buffer) and verify clean state
            c_reuse = RespConn("127.0.0.1", port, timeout=5.0)
            try:
                r_reuse = c_reuse.cmd("PING", "reused_buf_clean")
            finally:
                c_reuse.close()
            # Finish partial frames on swap-removed clients
            c_hold1.sock.sendall(b"key\r\n")
            c_hold2.sock.sendall(b"pact\r\n")
            r_h1 = c_hold1.read_reply()
            r_h2 = c_hold2.read_reply()
            swap_ok = (
                q1 == "OK"
                and q2 == "OK"
                and r_reuse == b"reused_buf_clean"
                and r_h1 == b"alive_after_swap"
                and r_h2 == b"compact"
            )
            swap_detail = f"q=({q1!r},{q2!r}) reuse={r_reuse!r} h1={r_h1!r} h2={r_h2!r}"
        finally:
            for conn in (c_drop1, c_drop2, c_hold1, c_hold2):
                conn.close()
        check(
            "Concurrent O(1) swap-remove compaction preserves partial frames & recycles buffer pool cleanly",
            swap_ok,
            swap_detail,
        )
    finally:
        stop_proc(proc)

    # 31. --max-cmds deterministic graceful shutdown with exit code 0
    proc_m, port_m = start_ultraredis(bin_path, max_cmds=4)
    try:
        cm = RespConn("127.0.0.1", port_m)
        try:
            mr = cm.pipeline([("PING",), ("SET", "a", "1"), ("INCR", "a"), ("GET", "a")])
        finally:
            cm.close()
        rc = proc_m.wait(timeout=5.0)
        check(
            "--max-cmds 4 gracefully exits with code 0",
            mr == ["PONG", "OK", 2, b"2"] and rc == 0,
            f"mr={mr!r} rc={rc}",
        )
    finally:
        stop_proc(proc_m)

    # 32-34. AOF crash-restart persistence test (SIGKILL + multi-restart recovery!)
    with tempfile.TemporaryDirectory(prefix="ultraredis_aof_") as tmpdir:
        aof_file = os.path.join(tmpdir, "appendonly.aof")
        p1, port1 = start_ultraredis(bin_path, aof_path=aof_file)
        try:
            ca = RespConn("127.0.0.1", port1)
            try:
                ca.cmd("SET", "str1", "hello\r\nworld\x00end")
                ca.cmd("SET", "to_del", "bye")
                ca.cmd("DEL", "to_del")
                ca.cmd("INCRBY", "views", "42")
                ca.cmd("DECR", "views")
                ca.cmd("APPEND", "log", "line1;")
                ca.cmd("APPEND", "log", "line2")
                ca.cmd("MSET", "m1", "v1", "m2", "v2")
                ca.cmd("GETSET", "m2", "v2_new")
                ca.cmd("HSET", "profile:7", "name", "leo", "lang", "ultra", "drop", "x")
                ca.cmd("HDEL", "profile:7", "drop")
                ca.cmd("RPUSH", "queue", "j1", "j2", "j3")
                ca.cmd("LPUSH", "queue", "j0")
                ca.cmd("LPOP", "queue")
                ca.cmd("SET", "persisted", "stay", "EX", "300")
                ca.cmd("PERSIST", "persisted")
            finally:
                ca.close()
            # Simulate hard crash via SIGKILL!
            stop_proc(p1, force=True)
        finally:
            stop_proc(p1, force=True)

        aof_size = os.path.getsize(aof_file) if os.path.exists(aof_file) else 0
        check("AOF file written on disk prior to SIGKILL", aof_size > 100, f"size={aof_size}")

        # Restart server #2 against same AOF and verify 100% state recovery
        p2, port2 = start_ultraredis(bin_path, aof_path=aof_file)
        try:
            cb = RespConn("127.0.0.1", port2)
            try:
                r_str1 = cb.cmd("GET", "str1")
                r_del = cb.cmd("GET", "to_del")
                r_views = cb.cmd("GET", "views")
                r_log = cb.cmd("GET", "log")
                r_mget = cb.cmd("MGET", "m1", "m2")
                r_hget = cb.cmd("HGETALL", "profile:7")
                r_hdict = {r_hget[i]: r_hget[i + 1] for i in range(0, len(r_hget), 2)}
                r_list = cb.cmd("LRANGE", "queue", "0", "-1")
                r_per = cb.cmd("GET", "persisted")
                r_per_ttl = cb.cmd("TTL", "persisted")
                check(
                    "AOF crash-restart #1: all strings/counters/hashes/lists/DEL/PERSIST recovered",
                    r_str1 == b"hello\r\nworld\x00end"
                    and r_del is None
                    and r_views == b"41"
                    and r_log == b"line1;line2"
                    and r_mget == [b"v1", b"v2_new"]
                    and r_hdict == {b"name": b"leo", b"lang": b"ultra"}
                    and r_list == [b"j1", b"j2", b"j3"]
                    and r_per == b"stay" and r_per_ttl == -1,
                    f"str1={r_str1!r} views={r_views!r} h={r_hdict!r} list={r_list!r}",
                )
                # Append additional mutations after restart #1
                cb.cmd("INCR", "views")
                cb.cmd("RPUSH", "queue", "j4")
            finally:
                cb.close()
            stop_proc(p2, force=True)
        finally:
            stop_proc(p2, force=True)

        # Restart server #3 with a simulated truncated tail frame appended to AOF
        with open(aof_file, "ab") as f:
            f.write(b"*3\r\n$3\r\nSET\r\n$7\r\npartial\r\n$10\r\ntrunc")
        p3, port3 = start_ultraredis(bin_path, aof_path=aof_file)
        try:
            cc = RespConn("127.0.0.1", port3)
            try:
                v3 = cc.cmd("GET", "views")
                l3 = cc.cmd("LRANGE", "queue", "0", "-1")
                p_miss = cc.cmd("GET", "partial")
                info3 = cc.cmd("INFO")
                check(
                    "AOF crash-restart #2: cumulative mutations + truncated tail resilience + INFO",
                    v3 == b"42" and l3 == [b"j1", b"j2", b"j3", b"j4"]
                    and p_miss is None and b"aof_enabled:1" in info3,
                    f"v3={v3!r} l3={l3!r} p_miss={p_miss!r}",
                )
            finally:
                cc.close()
        finally:
            stop_proc(p3)

    print(f"\nE2E Summary: {passed}/{passed + failed} tests passed.")
    if failed > 0:
        sys.exit(1)


def bench_target(label: str, port: int):
    seq_n = 5000
    pipe_n = 50000
    batch = 64

    c = RespConn("127.0.0.1", port, timeout=15.0)
    try:
        # Warmup
        for i in range(200):
            c.cmd("SET", f"w:{i}", "val")

        # 1. Sequential SET (5,000 ops)
        t0 = time.perf_counter()
        for i in range(seq_n):
            r = c.cmd("SET", f"sk:{i % 1000}", "bench_payload_0123456789")
            if r != "OK":
                raise AssertionError(f"Unexpected SET reply: {r!r}")
        dt_seq_set = time.perf_counter() - t0

        # 2. Sequential GET (5,000 ops)
        t0 = time.perf_counter()
        for i in range(seq_n):
            r = c.cmd("GET", f"sk:{i % 1000}")
            if r != b"bench_payload_0123456789":
                raise AssertionError(f"Unexpected GET reply: {r!r}")
        dt_seq_get = time.perf_counter() - t0

        # Pre-encode pipelined batches (so Python encoding doesn't dominate TCP/server timing)
        set_batch = b"".join(encode_cmd("SET", f"pk:{i}", "bench_payload_0123456789") for i in range(batch))
        get_batch = b"".join(encode_cmd("GET", f"pk:{i}") for i in range(batch))
        incr_batch = b"".join(encode_cmd("INCR", f"ic:{i}") for i in range(batch))
        rounds = pipe_n // batch
        total_pipe = rounds * batch

        def drain_exact(sock, expected_bytes: int):
            got = 0
            while got < expected_bytes:
                chunk = sock.recv(65536)
                if not chunk:
                    raise EOFError("EOF during pipelined benchmark")
                got += len(chunk)

        # 3. Pipelined SET (batch=64, ~50,000 ops) -> each reply is b"+OK\r\n" (5 bytes)
        c.sock.sendall(set_batch)
        drain_exact(c.sock, 5 * batch)  # warmup
        t0 = time.perf_counter()
        for _ in range(rounds):
            c.sock.sendall(set_batch)
            drain_exact(c.sock, 5 * batch)
        dt_pipe_set = time.perf_counter() - t0

        # 4. Pipelined GET (batch=64, ~50,000 ops) -> each reply is b"$24\r\nbench_payload_0123456789\r\n" (31 bytes)
        c.sock.sendall(get_batch)
        drain_exact(c.sock, 31 * batch)  # warmup
        t0 = time.perf_counter()
        for _ in range(rounds):
            c.sock.sendall(get_batch)
            drain_exact(c.sock, 31 * batch)
        dt_pipe_get = time.perf_counter() - t0

        # 5. Pipelined INCR (batch=64, ~50,000 ops) -> read lines using RespConn parser
        t0 = time.perf_counter()
        for _ in range(rounds):
            c.sock.sendall(incr_batch)
            for _ in range(batch):
                c._read_line()
        dt_pipe_incr = time.perf_counter() - t0

        # 6-8. Multi-client concurrent pipelined benchmarks: 8 threads x batch=64
        conc_threads = 8
        conc_rounds_per_thread = max(1, rounds // conc_threads)
        conc_total = conc_threads * conc_rounds_per_thread * batch

        def bench_concurrent_pipe(mode: str):
            barrier = threading.Barrier(conc_threads)

            def worker(wid: int):
                wc = RespConn("127.0.0.1", port, timeout=15.0)
                try:
                    if mode == "set":
                        payload = b"".join(
                            encode_cmd("SET", f"c{wid}:pk:{i}", "bench_payload_0123456789") for i in range(batch)
                        )
                        exp_bytes = 5 * batch
                    elif mode == "get":
                        payload = b"".join(encode_cmd("GET", f"c{wid}:pk:{i}") for i in range(batch))
                        exp_bytes = 31 * batch
                    else:
                        payload = b"".join(encode_cmd("INCR", f"c{wid}:ic:{i}") for i in range(batch))
                        exp_bytes = 0
                    barrier.wait(timeout=10.0)
                    if exp_bytes > 0:
                        for _ in range(conc_rounds_per_thread):
                            wc.sock.sendall(payload)
                            drain_exact(wc.sock, exp_bytes)
                    else:
                        for _ in range(conc_rounds_per_thread):
                            wc.sock.sendall(payload)
                            for _ in range(batch):
                                wc._read_line()
                finally:
                    wc.close()

            with concurrent.futures.ThreadPoolExecutor(max_workers=conc_threads) as ex:
                t_start = time.perf_counter()
                futs = [ex.submit(worker, wid) for wid in range(conc_threads)]
                for f in futs:
                    f.result(timeout=30.0)
                return time.perf_counter() - t_start

        dt_c_pipe_set = bench_concurrent_pipe("set")
        dt_c_pipe_get = bench_concurrent_pipe("get")
        dt_c_pipe_incr = bench_concurrent_pipe("incr")

        results = {
            "seq_set": (seq_n / dt_seq_set, (dt_seq_set / seq_n) * 1e6),
            "seq_get": (seq_n / dt_seq_get, (dt_seq_get / seq_n) * 1e6),
            "pipe_set": (total_pipe / dt_pipe_set, (dt_pipe_set / total_pipe) * 1e6),
            "pipe_get": (total_pipe / dt_pipe_get, (dt_pipe_get / total_pipe) * 1e6),
            "pipe_incr": (total_pipe / dt_pipe_incr, (dt_pipe_incr / total_pipe) * 1e6),
            "c8_pipe_set": (conc_total / dt_c_pipe_set, (dt_c_pipe_set / conc_total) * 1e6),
            "c8_pipe_get": (conc_total / dt_c_pipe_get, (dt_c_pipe_get / conc_total) * 1e6),
            "c8_pipe_incr": (conc_total / dt_c_pipe_incr, (dt_c_pipe_incr / conc_total) * 1e6),
        }
        print(f"\nBenchmark ({label}, loopback TCP):")
        print(f"  Sequential SET     ({seq_n:>5} ops)              : {results['seq_set'][0]:>10,.0f} ops/s  ({results['seq_set'][1]:>6.2f} us/op)")
        print(f"  Sequential GET     ({seq_n:>5} ops)              : {results['seq_get'][0]:>10,.0f} ops/s  ({results['seq_get'][1]:>6.2f} us/op)")
        print(f"  Pipelined  SET     (1t, b=64, {total_pipe:>5} ops)  : {results['pipe_set'][0]:>10,.0f} ops/s  ({results['pipe_set'][1]:>6.2f} us/op)")
        print(f"  Pipelined  GET     (1t, b=64, {total_pipe:>5} ops)  : {results['pipe_get'][0]:>10,.0f} ops/s  ({results['pipe_get'][1]:>6.2f} us/op)")
        print(f"  Pipelined  INCR    (1t, b=64, {total_pipe:>5} ops)  : {results['pipe_incr'][0]:>10,.0f} ops/s  ({results['pipe_incr'][1]:>6.2f} us/op)")
        print(f"  Concurrent SET     (8t, b=64, {conc_total:>5} ops)  : {results['c8_pipe_set'][0]:>10,.0f} ops/s  ({results['c8_pipe_set'][1]:>6.2f} us/op)")
        print(f"  Concurrent GET     (8t, b=64, {conc_total:>5} ops)  : {results['c8_pipe_get'][0]:>10,.0f} ops/s  ({results['c8_pipe_get'][1]:>6.2f} us/op)")
        print(f"  Concurrent INCR    (8t, b=64, {conc_total:>5} ops)  : {results['c8_pipe_incr'][0]:>10,.0f} ops/s  ({results['c8_pipe_incr'][1]:>6.2f} us/op)")
        return results
    finally:
        c.close()


def run_benchmarks(bin_path: str):
    proc, port = start_ultraredis(bin_path)
    try:
        ur = bench_target("ultraredis (ext:0 AOT)", port)
    finally:
        stop_proc(proc)

    redis_bin = shutil.which("redis-server")
    if redis_bin:
        rproc, rport = start_redis_server(redis_bin)
        try:
            rr = bench_target("redis-server (system)", rport)
            print("\nHead-to-Head Speedup (ultraredis vs redis-server):")
            for k in ("seq_set", "seq_get", "pipe_set", "pipe_get", "pipe_incr", "c8_pipe_set", "c8_pipe_get", "c8_pipe_incr"):
                ratio = ur[k][0] / rr[k][0]
                print(f"  {k:<12}: {ratio:.2f}x ({ur[k][0]:,.0f} vs {rr[k][0]:,.0f} ops/s)")
        finally:
            stop_proc(rproc)


def main():
    if len(sys.argv) < 2:
        print(f"usage: {sys.argv[0]} <ultraredis-binary>", file=sys.stderr)
        sys.exit(2)
    bin_path = sys.argv[1]
    run_tests(bin_path)
    run_benchmarks(bin_path)


if __name__ == "__main__":
    main()
