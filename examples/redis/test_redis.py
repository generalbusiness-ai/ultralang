#!/usr/bin/env python3
"""Drop-in RESP2 Redis end-to-end test for examples/redis."""

import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def encode_resp(*args):
    parts = [b"*%d\r\n" % len(args)]
    for arg in args:
        if isinstance(arg, str):
            arg = arg.encode()
        parts.append(b"$%d\r\n%s\r\n" % (len(arg), arg))
    return b"".join(parts)


class RespReader:
    def __init__(self, sock):
        self.f = sock.makefile("rb")

    def read(self):
        line = self.f.readline()
        if not line:
            raise EOFError("connection closed while reading RESP")
        if not line.endswith(b"\r\n"):
            raise ValueError(f"malformed RESP line: {line!r}")
        prefix = line[:1]
        body = line[1:-2]
        if prefix == b"+":
            return ("simple", body.decode())
        if prefix == b"-":
            return ("error", body.decode())
        if prefix == b":":
            return ("int", int(body))
        if prefix == b"$":
            n = int(body)
            if n == -1:
                return ("bulk", None)
            data = self.f.read(n)
            if len(data) != n:
                raise EOFError("short bulk string")
            crlf = self.f.read(2)
            if crlf != b"\r\n":
                raise ValueError(f"bad bulk terminator: {crlf!r}")
            return ("bulk", data)
        if prefix == b"*":
            n = int(body)
            if n == -1:
                return ("array", None)
            return ("array", [self.read() for _ in range(n)])
        raise ValueError(f"unknown RESP prefix: {prefix!r}")

    def close(self):
        self.f.close()


def cmd(sock, reader, *args):
    sock.sendall(encode_resp(*args))
    return reader.read()


def pipeline(sock, reader, commands):
    packet = b"".join(encode_resp(*c) for c in commands)
    sock.sendall(packet)
    return [reader.read() for _ in commands]


def expect(resp, kind, value=None):
    assert resp[0] == kind, f"expected {kind} {value!r}, got {resp!r}"
    if value is not None:
        assert resp[1] == value, f"expected {kind} {value!r}, got {resp!r}"
    return resp[1]


def expect_err(resp, needle=None):
    assert resp[0] == "error", f"expected error, got {resp!r}"
    if needle is not None:
        assert needle in resp[1], f"expected error containing {needle!r}, got {resp!r}"
    return resp[1]


def free_port():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def wait_connect(port, proc, timeout=10.0):
    deadline = time.monotonic() + timeout
    last_err = None
    while time.monotonic() < deadline:
        rc = proc.poll()
        if rc is not None:
            out, err = proc.communicate(timeout=1)
            raise RuntimeError(
                f"server exited early rc={rc}\nstdout:\n{out.decode(errors='replace')}\nstderr:\n{err.decode(errors='replace')}"
            )
        try:
            s = socket.create_connection(("127.0.0.1", port), timeout=0.25)
            s.settimeout(5.0)
            s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            return s
        except OSError as e:
            last_err = e
            time.sleep(0.02)
    raise RuntimeError(f"could not connect to 127.0.0.1:{port}: {last_err}")


def main():
    ultra_arg = sys.argv[1] if len(sys.argv) > 1 else "./target/release/ultra"
    ultra = Path(ultra_arg)
    if not ultra.is_absolute():
        ultra = (Path.cwd() / ultra).resolve()
    repo_root = Path(__file__).resolve().parents[2]
    tmp = Path(tempfile.mkdtemp(prefix="ultra-redis-e2e-"))
    exe = tmp / "ultra-redis"

    build = subprocess.run(
        [str(ultra), "build", "examples/redis", "-o", str(exe)],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        timeout=60,
    )
    assert build.returncode == 0, f"build failed:\n{build.stdout}\n{build.stderr}"
    assert exe.exists(), "built binary missing"

    port = free_port()
    proc = subprocess.Popen(
        [str(exe), "--port", str(port), "--bind", "127.0.0.1"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )

    sock = None
    reader = None
    extra = []
    try:
        sock = wait_connect(port, proc)
        reader = RespReader(sock)

        # ---------------- handshake / connection ----------------
        expect(cmd(sock, reader, "PING"), "simple", "PONG")
        expect(cmd(sock, reader, "PING", "hello"), "bulk", b"hello")
        expect(cmd(sock, reader, "ping"), "simple", "PONG")
        expect(cmd(sock, reader, "ECHO", "hello world"), "bulk", b"hello world")

        hello = cmd(sock, reader, "HELLO", "2")
        assert hello[0] == "array" and hello[1], hello
        hello_pairs = {}
        for i in range(0, len(hello[1]), 2):
            k = hello[1][i][1]
            v = hello[1][i + 1][1]
            if isinstance(k, bytes):
                k = k.decode()
            hello_pairs[k] = v
        assert hello_pairs.get("server") in (b"redis", "redis"), hello_pairs
        assert hello_pairs.get("proto") == 2, hello_pairs

        expect(cmd(sock, reader, "CLIENT", "SETNAME", "tester"), "simple", "OK")
        expect(cmd(sock, reader, "CLIENT", "GETNAME"), "bulk", b"tester")
        cid = expect(cmd(sock, reader, "CLIENT", "ID"), "int")
        assert cid > 0, cid
        cinfo = expect(cmd(sock, reader, "CLIENT", "INFO"), "bulk")
        assert b"name=tester" in cinfo, cinfo
        expect(cmd(sock, reader, "CLIENT", "SETINFO", "lib-name", "pytest"), "simple", "OK")
        expect(cmd(sock, reader, "CLIENT", "SETINFO", "lib-ver", "1.0"), "simple", "OK")

        ccount = expect(cmd(sock, reader, "COMMAND", "COUNT"), "int")
        assert ccount >= 30, ccount
        cmd_all = cmd(sock, reader, "COMMAND")
        assert cmd_all[0] == "array", cmd_all
        cmd_docs = cmd(sock, reader, "COMMAND", "DOCS")
        assert cmd_docs[0] in ("array", "simple", "bulk"), cmd_docs

        cfg = cmd(sock, reader, "CONFIG", "GET", "maxmemory")
        assert cfg[0] == "array" and len(cfg[1]) >= 2, cfg
        assert cfg[1][0][1] == b"maxmemory", cfg

        t = cmd(sock, reader, "TIME")
        assert t[0] == "array" and len(t[1]) == 2, t
        assert t[1][0][0] == "bulk" and t[1][1][0] == "bulk", t
        assert int(t[1][0][1]) > 0 and int(t[1][1][1]) >= 0, t

        info = expect(cmd(sock, reader, "INFO"), "bulk")
        info_text = info.decode()
        for field in ("keys:", "cmds:", "hits:", "misses:"):
            assert field in info_text, info_text

        # ---------------- strings ----------------
        expect(cmd(sock, reader, "SET", "foo", "bar"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "foo"), "bulk", b"bar")
        expect(cmd(sock, reader, "SET", "foo", "baz"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "foo"), "bulk", b"baz")
        expect(cmd(sock, reader, "GET", "missing"), "bulk", None)

        large = b"x" * 1500 + b"-tail"
        expect(cmd(sock, reader, "SET", "large", large), "simple", "OK")
        expect(cmd(sock, reader, "GET", "large"), "bulk", large)
        expect(cmd(sock, reader, "STRLEN", "large"), "int", len(large))

        # SET NX / XX / GET / EX / PX / KEEPTTL
        expect(cmd(sock, reader, "SET", "nxkey", "one", "NX"), "simple", "OK")
        expect(cmd(sock, reader, "SET", "nxkey", "two", "NX"), "bulk", None)
        expect(cmd(sock, reader, "GET", "nxkey"), "bulk", b"one")
        expect(cmd(sock, reader, "SET", "xxmissing", "v", "XX"), "bulk", None)
        expect(cmd(sock, reader, "SET", "nxkey", "two", "XX"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "nxkey"), "bulk", b"two")
        expect(cmd(sock, reader, "SET", "nxkey", "three", "GET"), "bulk", b"two")
        expect(cmd(sock, reader, "GET", "nxkey"), "bulk", b"three")
        expect(cmd(sock, reader, "SET", "getmissing", "v", "GET"), "bulk", None)
        expect(cmd(sock, reader, "GET", "getmissing"), "bulk", b"v")

        expect(cmd(sock, reader, "SET", "exkey", "v", "EX", "5"), "simple", "OK")
        ttl = expect(cmd(sock, reader, "TTL", "exkey"), "int")
        assert 0 <= ttl <= 5, ttl
        expect(cmd(sock, reader, "SET", "exkey", "v2", "KEEPTTL"), "simple", "OK")
        ttl2 = expect(cmd(sock, reader, "TTL", "exkey"), "int")
        assert 0 <= ttl2 <= 5, ttl2
        expect(cmd(sock, reader, "SET", "exkey", "v3"), "simple", "OK")
        expect(cmd(sock, reader, "TTL", "exkey"), "int", -1)

        expect(cmd(sock, reader, "SET", "pxkey", "v", "PX", "120"), "simple", "OK")
        pttl = expect(cmd(sock, reader, "PTTL", "pxkey"), "int")
        assert 0 <= pttl <= 120, pttl
        expect(cmd(sock, reader, "SET", "pxkey", "v2", "KEEPTTL"), "simple", "OK")
        pttl2 = expect(cmd(sock, reader, "PTTL", "pxkey"), "int")
        assert 0 <= pttl2 <= 120, pttl2
        expect(cmd(sock, reader, "PERSIST", "pxkey"), "int", 1)
        expect(cmd(sock, reader, "PTTL", "pxkey"), "int", -1)
        expect(cmd(sock, reader, "PERSIST", "pxkey"), "int", 0)

        # short PX expiry
        expect(cmd(sock, reader, "SET", "shortpx", "v", "PX", "80"), "simple", "OK")
        deadline = time.monotonic() + 3.0
        gone = False
        while time.monotonic() < deadline:
            r = cmd(sock, reader, "GET", "shortpx")
            if r == ("bulk", None):
                gone = True
                break
            time.sleep(0.02)
        assert gone, "PX key did not expire"

        # MSET / MGET / APPEND / STRLEN
        expect(cmd(sock, reader, "MSET", "m1", "a", "m2", "bb", "m3", "ccc"), "simple", "OK")
        mget = cmd(sock, reader, "MGET", "m1", "m2", "nope", "m3")
        assert mget[0] == "array", mget
        assert [x[1] for x in mget[1]] == [b"a", b"bb", None, b"ccc"], mget
        expect(cmd(sock, reader, "APPEND", "m1", "XYZ"), "int", 4)
        expect(cmd(sock, reader, "GET", "m1"), "bulk", b"aXYZ")
        expect(cmd(sock, reader, "STRLEN", "m1"), "int", 4)
        expect(cmd(sock, reader, "STRLEN", "nope"), "int", 0)
        expect(cmd(sock, reader, "APPEND", "newapp", "hi"), "int", 2)
        expect(cmd(sock, reader, "GET", "newapp"), "bulk", b"hi")

        # INCR / DECR / INCRBY / DECRBY / GETDEL
        expect(cmd(sock, reader, "INCR", "counter"), "int", 1)
        expect(cmd(sock, reader, "INCR", "counter"), "int", 2)
        expect(cmd(sock, reader, "INCRBY", "counter", "5"), "int", 7)
        expect(cmd(sock, reader, "DECR", "counter"), "int", 6)
        expect(cmd(sock, reader, "DECRBY", "counter", "4"), "int", 2)
        expect(cmd(sock, reader, "SET", "word", "abc"), "simple", "OK")
        expect_err(cmd(sock, reader, "INCR", "word"), "not an integer")
        expect(cmd(sock, reader, "GET", "word"), "bulk", b"abc")
        expect(cmd(sock, reader, "GETDEL", "counter"), "bulk", b"2")
        expect(cmd(sock, reader, "GETDEL", "counter"), "bulk", None)
        expect(cmd(sock, reader, "SET", "gd", "bye"), "simple", "OK")
        expect(cmd(sock, reader, "GETDEL", "gd"), "bulk", b"bye")
        expect(cmd(sock, reader, "EXISTS", "gd"), "int", 0)

        # ---------------- lists ----------------
        expect(cmd(sock, reader, "LPUSH", "mylist", "a", "b", "c"), "int", 3)
        expect(cmd(sock, reader, "RPUSH", "mylist", "d", "e"), "int", 5)
        lr = cmd(sock, reader, "LRANGE", "mylist", "0", "-1")
        assert lr[0] == "array", lr
        assert [x[1] for x in lr[1]] == [b"c", b"b", b"a", b"d", b"e"], lr
        lr2 = cmd(sock, reader, "LRANGE", "mylist", "-2", "-1")
        assert [x[1] for x in lr2[1]] == [b"d", b"e"], lr2
        lr3 = cmd(sock, reader, "LRANGE", "mylist", "1", "2")
        assert [x[1] for x in lr3[1]] == [b"b", b"a"], lr3
        expect(cmd(sock, reader, "LLEN", "mylist"), "int", 5)
        expect(cmd(sock, reader, "LPOP", "mylist"), "bulk", b"c")
        expect(cmd(sock, reader, "RPOP", "mylist"), "bulk", b"e")
        expect(cmd(sock, reader, "LLEN", "mylist"), "int", 3)
        expect(cmd(sock, reader, "TYPE", "mylist"), "simple", "list")
        expect(cmd(sock, reader, "LPOP", "mylist"), "bulk", b"b")
        expect(cmd(sock, reader, "LPOP", "mylist"), "bulk", b"a")
        expect(cmd(sock, reader, "LPOP", "mylist"), "bulk", b"d")
        expect(cmd(sock, reader, "LPOP", "mylist"), "bulk", None)
        expect(cmd(sock, reader, "EXISTS", "mylist"), "int", 0)

        # ---------------- hashes ----------------
        expect(cmd(sock, reader, "HSET", "myhash", "f1", "v1", "f2", "v2"), "int", 2)
        expect(cmd(sock, reader, "HGET", "myhash", "f1"), "bulk", b"v1")
        expect(cmd(sock, reader, "HGET", "myhash", "nope"), "bulk", None)
        expect(cmd(sock, reader, "HEXISTS", "myhash", "f2"), "int", 1)
        expect(cmd(sock, reader, "HEXISTS", "myhash", "nope"), "int", 0)
        expect(cmd(sock, reader, "HLEN", "myhash"), "int", 2)
        expect(cmd(sock, reader, "HSET", "myhash", "f1", "v1b"), "int", 0)
        hg = cmd(sock, reader, "HGETALL", "myhash")
        assert hg[0] == "array", hg
        pairs = {}
        for i in range(0, len(hg[1]), 2):
            pairs[hg[1][i][1]] = hg[1][i + 1][1]
        assert pairs == {b"f1": b"v1b", b"f2": b"v2"}, pairs
        expect(cmd(sock, reader, "HDEL", "myhash", "f1", "f2", "nope"), "int", 2)
        expect(cmd(sock, reader, "HLEN", "myhash"), "int", 0)
        expect(cmd(sock, reader, "EXISTS", "myhash"), "int", 0)
        expect(cmd(sock, reader, "TYPE", "myhash"), "simple", "none")

        # ---------------- sets ----------------
        expect(cmd(sock, reader, "SADD", "myset", "a", "b", "c"), "int", 3)
        expect(cmd(sock, reader, "SADD", "myset", "a", "d"), "int", 1)
        expect(cmd(sock, reader, "SCARD", "myset"), "int", 4)
        expect(cmd(sock, reader, "SISMEMBER", "myset", "b"), "int", 1)
        expect(cmd(sock, reader, "SISMEMBER", "myset", "z"), "int", 0)
        sm = cmd(sock, reader, "SMEMBERS", "myset")
        assert sm[0] == "array" and {x[1] for x in sm[1]} == {b"a", b"b", b"c", b"d"}, sm
        expect(cmd(sock, reader, "SREM", "myset", "a", "b", "z"), "int", 2)
        expect(cmd(sock, reader, "SCARD", "myset"), "int", 2)
        expect(cmd(sock, reader, "TYPE", "myset"), "simple", "set")
        expect(cmd(sock, reader, "SREM", "myset", "c", "d"), "int", 2)
        expect(cmd(sock, reader, "EXISTS", "myset"), "int", 0)

        # ---------------- WRONGTYPE ----------------
        expect(cmd(sock, reader, "SET", "strkey", "hello"), "simple", "OK")
        expect_err(cmd(sock, reader, "LPUSH", "strkey", "x"), "WRONGTYPE")
        expect_err(cmd(sock, reader, "SADD", "strkey", "x"), "WRONGTYPE")
        expect_err(cmd(sock, reader, "HGET", "strkey", "f"), "WRONGTYPE")
        expect(cmd(sock, reader, "RPUSH", "listkey", "x"), "int", 1)
        expect_err(cmd(sock, reader, "GET", "listkey"), "WRONGTYPE")
        expect_err(cmd(sock, reader, "INCR", "listkey"), "WRONGTYPE")
        expect(cmd(sock, reader, "HSET", "hashkey", "f", "v"), "int", 1)
        expect_err(cmd(sock, reader, "LPUSH", "hashkey", "x"), "WRONGTYPE")
        expect(cmd(sock, reader, "SADD", "setkey", "x"), "int", 1)
        expect_err(cmd(sock, reader, "GET", "setkey"), "WRONGTYPE")
        expect(cmd(sock, reader, "TYPE", "strkey"), "simple", "string")
        expect(cmd(sock, reader, "TYPE", "nope"), "simple", "none")

        # ---------------- keys / TTL / globs / rename ----------------
        expect(cmd(sock, reader, "SET", "expsec", "v"), "simple", "OK")
        expect(cmd(sock, reader, "EXPIRE", "expsec", "5"), "int", 1)
        ttl_sec = expect(cmd(sock, reader, "TTL", "expsec"), "int")
        assert 0 <= ttl_sec <= 5, ttl_sec
        expect(cmd(sock, reader, "EXPIRE", "nope", "5"), "int", 0)
        expect(cmd(sock, reader, "SET", "unlink_me", "v"), "simple", "OK")
        expect(cmd(sock, reader, "UNLINK", "unlink_me"), "int", 1)
        expect(cmd(sock, reader, "EXISTS", "unlink_me"), "int", 0)
        expect(cmd(sock, reader, "PEXPIRE", "strkey", "5000"), "int", 1)
        pttl = expect(cmd(sock, reader, "PTTL", "strkey"), "int")
        assert 0 <= pttl <= 5000, pttl
        expect(cmd(sock, reader, "PERSIST", "strkey"), "int", 1)
        expect(cmd(sock, reader, "PTTL", "strkey"), "int", -1)
        expect(cmd(sock, reader, "PEXPIRE", "nope", "100"), "int", 0)
        expect(cmd(sock, reader, "PTTL", "nope"), "int", -2)
        expect(cmd(sock, reader, "TTL", "nope"), "int", -2)

        expect(cmd(sock, reader, "SET", "user:1", "a"), "simple", "OK")
        expect(cmd(sock, reader, "SET", "user:2", "b"), "simple", "OK")
        expect(cmd(sock, reader, "SET", "k1", "a"), "simple", "OK")
        expect(cmd(sock, reader, "SET", "k2", "b"), "simple", "OK")
        expect(cmd(sock, reader, "SET", "k10", "c"), "simple", "OK")
        k1 = cmd(sock, reader, "KEYS", "user:*")
        assert {x[1] for x in k1[1]} == {b"user:1", b"user:2"}, k1
        k2 = cmd(sock, reader, "KEYS", "k?")
        assert {x[1] for x in k2[1]} == {b"k1", b"k2"}, k2
        kall = cmd(sock, reader, "KEYS", "*")
        allkeys = {x[1] for x in kall[1]}
        assert {b"user:1", b"user:2", b"k1", b"k2", b"k10"}.issubset(allkeys), allkeys

        expect(cmd(sock, reader, "SET", "rename_src", "rv"), "simple", "OK")
        expect(cmd(sock, reader, "RENAME", "rename_src", "rename_dst"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "rename_src"), "bulk", None)
        expect(cmd(sock, reader, "GET", "rename_dst"), "bulk", b"rv")
        expect_err(cmd(sock, reader, "RENAME", "no_such_src", "x"), "no such key")

        # ---------------- SELECT db isolation / DBSIZE / FLUSHDB / FLUSHALL ----------------
        expect(cmd(sock, reader, "SELECT", "0"), "simple", "OK")
        expect(cmd(sock, reader, "SET", "dbkey", "db0"), "simple", "OK")
        expect(cmd(sock, reader, "SELECT", "1"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "dbkey"), "bulk", None)
        expect(cmd(sock, reader, "SET", "dbkey", "db1"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "dbkey"), "bulk", b"db1")
        expect(cmd(sock, reader, "DBSIZE"), "int", 1)
        expect(cmd(sock, reader, "SELECT", "0"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "dbkey"), "bulk", b"db0")
        expect_err(cmd(sock, reader, "SELECT", "16"), "out of range")

        expect(cmd(sock, reader, "SELECT", "1"), "simple", "OK")
        expect(cmd(sock, reader, "FLUSHDB"), "simple", "OK")
        expect(cmd(sock, reader, "DBSIZE"), "int", 0)
        expect(cmd(sock, reader, "SELECT", "0"), "simple", "OK")
        expect(cmd(sock, reader, "GET", "dbkey"), "bulk", b"db0")
        expect(cmd(sock, reader, "FLUSHALL"), "simple", "OK")
        expect(cmd(sock, reader, "DBSIZE"), "int", 0)
        expect(cmd(sock, reader, "SELECT", "1"), "simple", "OK")
        expect(cmd(sock, reader, "DBSIZE"), "int", 0)
        expect(cmd(sock, reader, "SELECT", "0"), "simple", "OK")

        # ---------------- concurrent clients + pipelining ----------------
        sock2 = wait_connect(port, proc)
        reader2 = RespReader(sock2)
        extra.extend([(sock2, reader2)])

        # both clients are open at once; interleave commands
        sock.sendall(encode_resp("PING"))
        sock2.sendall(encode_resp("SET", "shared", "from2"))
        assert reader.read() == ("simple", "PONG")
        assert reader2.read() == ("simple", "OK")
        sock2.sendall(encode_resp("GET", "shared"))
        sock.sendall(encode_resp("GET", "shared"))
        assert reader2.read() == ("bulk", b"from2")
        assert reader.read() == ("bulk", b"from2")

        # pipelined multi-command packet on client 1 while client 2 is active
        resps = pipeline(
            sock,
            reader,
            [
                ("SET", "pipe:a", "1"),
                ("INCR", "pipe:a"),
                ("INCR", "pipe:a"),
                ("GET", "pipe:a"),
                ("PING", "pipe"),
            ],
        )
        assert resps[0] == ("simple", "OK"), resps
        assert resps[1] == ("int", 2), resps
        assert resps[2] == ("int", 3), resps
        assert resps[3] == ("bulk", b"3"), resps
        assert resps[4] == ("bulk", b"pipe"), resps
        # client 2 still responsive
        assert cmd(sock2, reader2, "PING") == ("simple", "PONG")

        # QUIT closes only that client
        expect(cmd(sock2, reader2, "QUIT"), "simple", "OK")
        assert sock2.recv(1) == b"", "server did not close QUIT client"
        reader2.close()
        sock2.close()
        extra.pop()

        # ---------------- SHUTDOWN ----------------
        expect(cmd(sock, reader, "SHUTDOWN"), "simple", "OK")
        reader.close()
        sock.close()
        sock = None
        reader = None
        rc = proc.wait(timeout=5)
        out, err = proc.communicate(timeout=1)
        assert rc == 0, f"server exited rc={rc}\nstdout:{out.decode()}\nstderr:{err.decode()}"
        assert b"ERR io" not in err, err.decode()
        print("redis drop-in e2e passed")
    finally:
        for s, r in extra:
            try:
                r.close()
            except Exception:
                pass
            try:
                s.close()
            except Exception:
                pass
        if reader is not None:
            try:
                reader.close()
            except Exception:
                pass
        if sock is not None:
            try:
                sock.close()
            except Exception:
                pass
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
