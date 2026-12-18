#!/usr/bin/env python3
"""End-to-end RFC 1459/2812 IRC test for examples/chat_server.

Usage: python3 examples/chat_server/test_irc.py [path-to-ultra-binary]
"""

import queue
import re
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path


def free_port():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def wait_for_port(port, proc, timeout=10.0):
    deadline = time.monotonic() + timeout
    last_err = None
    while time.monotonic() < deadline:
        rc = proc.poll()
        if rc is not None:
            out, err = proc.communicate(timeout=1)
            raise RuntimeError(
                f"server exited early rc={rc}\nstdout={out.decode(errors='replace')}\n"
                f"stderr={err.decode(errors='replace')}"
            )
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError as e:
            last_err = e
            time.sleep(0.02)
    raise RuntimeError(f"server did not open port {port}: {last_err}")


class IrcClient:
    """Concurrent line-oriented IRC client with background reader thread."""

    def __init__(self, name, port):
        self.name = name
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=5.0)
        self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.sock.settimeout(None)
        self.lines = queue.Queue()
        self.pending = []
        self.seen = []
        self.closed = threading.Event()
        self._buf = b""
        self._reader = threading.Thread(target=self._read_loop, daemon=True)
        self._reader.start()

    def _read_loop(self):
        try:
            while True:
                data = self.sock.recv(4096)
                if not data:
                    break
                self._buf += data
                while b"\n" in self._buf:
                    raw, self._buf = self._buf.split(b"\n", 1)
                    line = raw.rstrip(b"\r").decode("utf-8", errors="replace")
                    self.lines.put(line)
        except OSError:
            pass
        finally:
            self.closed.set()
            self.lines.put(None)

    def send(self, line):
        self.sock.sendall((line + "\r\n").encode("utf-8"))

    def _next_line(self, deadline):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return None
        try:
            line = self.lines.get(timeout=remaining)
        except queue.Empty:
            return None
        if line is None:
            self.lines.put(None)  # keep EOF sticky for later reads
            return None
        self.seen.append(line)
        return line

    def expect(self, pred, desc, timeout=4.0):
        for i, line in enumerate(self.pending):
            if pred(line):
                return self.pending.pop(i)
        deadline = time.monotonic() + timeout
        while True:
            line = self._next_line(deadline)
            if line is None:
                raise AssertionError(
                    f"[{self.name}] timed out waiting for {desc}; seen:\n"
                    + "\n".join(self.seen)
                )
            if pred(line):
                return line
            self.pending.append(line)

    def expect_numeric(self, code, desc=None, extra=None, timeout=4.0):
        token = f" {code} "

        def pred(line):
            if token not in f" {line} ":
                return False
            if extra is not None and extra not in line:
                return False
            return True

        return self.expect(pred, desc or f"numeric {code}", timeout=timeout)

    def wait_closed(self, timeout=4.0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.closed.is_set():
                return
            line = self._next_line(deadline)
            if line is None:
                if self.closed.is_set():
                    return
                break
        raise AssertionError(
            f"[{self.name}] connection did not close; seen:\n" + "\n".join(self.seen)
        )

    def assert_no_seen(self, pred, desc):
        bad = [l for l in self.seen if pred(l)]
        assert not bad, f"[{self.name}] unexpectedly saw {desc}: {bad}"

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def numeric_code(line):
    parts = line.split()
    for p in parts:
        if re.fullmatch(r"\d{3}", p):
            return p
    return None


def names_tokens(line):
    # RPL_NAMES: ":server 353 nick = #chan :a b c"
    idx = line.find(" :")
    if idx < 0:
        return []
    return line[idx + 2 :].split()


def main():
    script_dir = Path(__file__).resolve().parent
    ultra_arg = sys.argv[1] if len(sys.argv) > 1 else "./target/release/ultra"
    ultra_bin = Path(ultra_arg)
    if not ultra_bin.is_absolute():
        ultra_bin = (Path.cwd() / ultra_bin).resolve()
    if not ultra_bin.exists():
        raise SystemExit(f"ultra binary not found: {ultra_bin}")
    repo_root = script_dir.parent.parent

    with tempfile.TemporaryDirectory(prefix="ultra_irc_e2e_") as tmp_str:
        tmp = Path(tmp_str)
        exe = tmp / "ultra-ircd"
        build = subprocess.run(
            [str(ultra_bin), "build", str(script_dir), "-o", str(exe)],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            timeout=60,
        )
        assert build.returncode == 0, (
            f"build failed rc={build.returncode}\nstdout={build.stdout}\n"
            f"stderr={build.stderr}"
        )
        assert exe.exists(), "ultra build did not produce executable"

        port = free_port()
        proc = subprocess.Popen(
            [str(exe), "--port", str(port)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

        alice = bob = charlie = None
        try:
            wait_for_port(port, proc)

            # 3 concurrent clients (Alice, Bob, Charlie).
            alice = IrcClient("alice", port)
            bob = IrcClient("bob", port)
            charlie = IrcClient("charlie", port)

            # Unregistered JOIN -> 451.
            alice.send("JOIN #general")
            alice.expect_numeric("451", "unregistered JOIN rejection")

            # NICK + USER -> 001 welcome.
            alice.send("NICK alice")
            alice.send("USER alice 0 * :Alice")
            alice.expect_numeric("001", "alice welcome", extra="alice")

            bob.send("NICK bob")
            bob.send("USER bob 0 * :Bob")
            bob.expect_numeric("001", "bob welcome", extra="bob")

            charlie.send("NICK charlie")
            charlie.send("USER charlie 0 * :Charlie")
            charlie.expect_numeric("001", "charlie welcome", extra="charlie")

            # Duplicate NICK alice -> 433.
            bob.send("NICK alice")
            bob.expect_numeric("433", "duplicate nick rejection")

            # PING hello -> PONG ... :hello.
            alice.send("PING hello")
            alice.expect(
                lambda l: "PONG" in l and "hello" in l, "PONG hello"
            )

            # Alice & Bob JOIN #dev -> JOIN + 353 NAMES + 366.
            alice.send("JOIN #dev")
            alice.expect(
                lambda l: " JOIN " in l and "#dev" in l and "alice" in l,
                "alice JOIN #dev",
            )
            alice.expect_numeric("353", "alice 353 NAMES", extra="#dev")
            alice.expect_numeric("366", "alice 366 end of NAMES", extra="#dev")

            bob.send("JOIN #dev")
            bob.expect(
                lambda l: " JOIN " in l and "#dev" in l and "bob" in l,
                "bob JOIN #dev",
            )
            bob_names = bob.expect_numeric("353", "bob 353 NAMES", extra="#dev")
            toks = names_tokens(bob_names)
            assert "bob" in toks and "alice" in toks, bob_names
            bob.expect_numeric("366", "bob 366 end of NAMES", extra="#dev")
            alice.expect(
                lambda l: " JOIN " in l and "#dev" in l and "bob" in l,
                "alice sees bob JOIN",
            )

            # TOPIC broadcast & visible to Charlie when joining.
            alice.send("TOPIC #dev :UltraLang rocks")
            alice.expect(
                lambda l: "TOPIC" in l and "#dev" in l and "UltraLang rocks" in l,
                "alice TOPIC broadcast",
            )
            bob.expect(
                lambda l: "TOPIC" in l and "#dev" in l and "UltraLang rocks" in l,
                "bob TOPIC broadcast",
            )

            charlie.send("JOIN #dev")
            charlie.expect(
                lambda l: " JOIN " in l and "#dev" in l and "charlie" in l,
                "charlie JOIN #dev",
            )
            charlie.expect_numeric("353", "charlie 353 NAMES", extra="#dev")
            charlie.expect_numeric("366", "charlie 366 end of NAMES", extra="#dev")
            charlie.expect(
                lambda l: "#dev" in l and "UltraLang rocks" in l,
                "charlie sees channel topic on join",
            )
            alice.expect(
                lambda l: " JOIN " in l and "#dev" in l and "charlie" in l,
                "alice sees charlie JOIN",
            )
            bob.expect(
                lambda l: " JOIN " in l and "#dev" in l and "charlie" in l,
                "bob sees charlie JOIN",
            )

            # Channel PRIVMSG from Alice -> Bob & Charlie receive; Alice no echo.
            alice.send("PRIVMSG #dev :hi team")
            bob.expect(
                lambda l: "PRIVMSG" in l and "#dev" in l and "hi team" in l,
                "bob receives channel PRIVMSG",
            )
            charlie.expect(
                lambda l: "PRIVMSG" in l and "#dev" in l and "hi team" in l,
                "charlie receives channel PRIVMSG",
            )
            alice.send("PING noecho")
            alice.expect(lambda l: "PONG" in l and "noecho" in l, "alice no-echo marker")
            alice.assert_no_seen(
                lambda l: "PRIVMSG" in l and "hi team" in l, "own channel echo"
            )

            # Direct PRIVMSG bob -> Bob receives; Charlie does NOT.
            alice.send("PRIVMSG bob :secret dm")
            bob.expect(
                lambda l: "PRIVMSG" in l and "secret dm" in l and "bob" in l,
                "bob receives direct PRIVMSG",
            )
            charlie.send("PING nodm")
            charlie.expect(lambda l: "PONG" in l and "nodm" in l, "charlie no-dm marker")
            charlie.assert_no_seen(
                lambda l: "secret dm" in l, "direct message to bob"
            )

            # LIST -> 322/323.
            alice.send("LIST")
            alice.expect_numeric("322", "RPL_LIST #dev", extra="#dev")
            alice.expect_numeric("323", "RPL_LISTEND")

            # WHO #dev -> 352s / 315 with all three members.
            alice.send("WHO #dev")
            who_nicks = set()
            who_deadline = time.monotonic() + 4.0
            got_315 = False
            while time.monotonic() < who_deadline:
                line = alice.expect(
                    lambda l: (" 352 " in f" {l} ") or (" 315 " in f" {l} "),
                    "WHO 352/315",
                    timeout=max(0.05, who_deadline - time.monotonic()),
                )
                code = numeric_code(line)
                if code == "315":
                    assert "#dev" in line, line
                    got_315 = True
                    break
                assert code == "352" and "#dev" in line, line
                for nick in ("alice", "bob", "charlie"):
                    if re.search(rf"(?<![A-Za-z]){nick}(?![A-Za-z])", line):
                        who_nicks.add(nick)
            assert got_315, "missing 315 end of WHO"
            assert {"alice", "bob", "charlie"} <= who_nicks, (
                who_nicks,
                alice.seen,
            )

            # Bob disconnects abruptly (TCP close) -> QUIT broadcast, no ghost.
            bob.close()
            alice.expect(
                lambda l: "QUIT" in l and "bob" in l,
                "alice sees bob QUIT on abrupt close",
            )

            # NAMES #dev no longer contains bob (zero ghost members).
            alice.send("NAMES #dev")
            names_line = alice.expect_numeric("353", "NAMES #dev after bob drop", extra="#dev")
            alice.expect_numeric("366", "NAMES end after bob drop", extra="#dev")
            toks = names_tokens(names_line)
            assert "alice" in toks and "charlie" in toks, names_line
            assert "bob" not in toks, f"ghost member bob in NAMES: {names_line}"

            # PART #dev broadcast.
            charlie.send("PART #dev")
            charlie.expect(
                lambda l: "PART" in l and "#dev" in l and "charlie" in l,
                "charlie PART broadcast",
            )
            alice.expect(
                lambda l: "PART" in l and "#dev" in l and "charlie" in l,
                "alice sees charlie PART",
            )

            # QUIT closes the connection cleanly.
            alice.send("QUIT :bye")
            alice.wait_closed()

            # SHUTDOWN cleanly exits server.
            charlie.send("SHUTDOWN")
            rc = proc.wait(timeout=5.0)
            assert rc == 0, f"server exited with rc={rc}"
            charlie.wait_closed()

            print("chat_server irc e2e passed")
        finally:
            for c in (alice, bob, charlie):
                if c is not None:
                    c.close()
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)


if __name__ == "__main__":
    main()
