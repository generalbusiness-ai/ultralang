#!/usr/bin/env python3
"""End-to-end test suite (31 tests) + 50,000-op batch benchmark for examples/ultradb."""

import os
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import time

ULTRADB = sys.argv[1] if len(sys.argv) > 1 else "/tmp/ultradb"


def run_db(db_path, args, stdin_bytes=None):
    return subprocess.run(
        [ULTRADB, db_path] + args,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


def parse_stats(stdout_bytes):
    out = {}
    for line in stdout_bytes.decode("utf-8").splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            out[k.strip()] = int(v.strip())
    return out


def main():
    if not os.path.isfile(ULTRADB):
        print(f"ERROR: binary not found: {ULTRADB}", file=sys.stderr)
        sys.exit(2)

    passed = 0
    failed = 0

    def run_test(name, fn):
        nonlocal passed, failed
        with tempfile.TemporaryDirectory(prefix="ultradb_test_") as tmp:
            db = os.path.join(tmp, "data.udb")
            try:
                fn(db, tmp)
                passed += 1
            except AssertionError as e:
                print(f"FAIL [{name}]: {e}")
                failed += 1
            except Exception as e:
                print(f"ERROR [{name}]: {type(e).__name__}: {e}")
                failed += 1

    # 1. Basic put and get
    def t01_put_get(db, _):
        r = run_db(db, ["put", "hello", "world"])
        assert r.returncode == 0, r.stderr
        r = run_db(db, ["get", "hello"])
        assert r.returncode == 0 and r.stdout == b"world\n", (r.returncode, r.stdout)

    # 2. Get missing key on existing DB returns exit 1 and empty stdout
    def t02_get_missing_existing(db, _):
        assert run_db(db, ["put", "a", "1"]).returncode == 0
        r = run_db(db, ["get", "nope"])
        assert r.returncode == 1 and r.stdout == b"", (r.returncode, r.stdout)

    # 3. Get missing key on non-existent DB returns exit 1 and empty stdout
    def t03_get_missing_nonexistent(db, _):
        r = run_db(db, ["get", "anything"])
        assert r.returncode == 1 and r.stdout == b"", (r.returncode, r.stdout)

    # 4. Persistence across multiple process restarts
    def t04_persistence_restarts(db, _):
        pairs = [("user:1", "alice"), ("user:2", "bob"), ("user:3", "carol")]
        for k, v in pairs:
            assert run_db(db, ["put", k, v]).returncode == 0
        for k, v in pairs:
            r = run_db(db, ["get", k])
            assert r.returncode == 0 and r.stdout == f"{v}\n".encode(), (k, r.stdout)

    # 5. Overwrite existing key (latest value wins, WAL records grow)
    def t05_overwrite(db, _):
        assert run_db(db, ["put", "k", "v1"]).returncode == 0
        assert run_db(db, ["put", "k", "v2"]).returncode == 0
        assert run_db(db, ["put", "k", "v3_longer"]).returncode == 0
        r = run_db(db, ["get", "k"])
        assert r.returncode == 0 and r.stdout == b"v3_longer\n"
        st = parse_stats(run_db(db, ["stats"]).stdout)
        assert st["live_keys"] == 1 and st["wal_records"] == 3, st

    # 6. Delete existing key (tombstone removes key across restarts)
    def t06_delete_existing(db, _):
        assert run_db(db, ["put", "alpha", "100"]).returncode == 0
        assert run_db(db, ["put", "beta", "200"]).returncode == 0
        assert run_db(db, ["del", "alpha"]).returncode == 0
        assert run_db(db, ["get", "alpha"]).returncode == 1
        r = run_db(db, ["get", "beta"])
        assert r.returncode == 0 and r.stdout == b"200\n"
        st = parse_stats(run_db(db, ["stats"]).stdout)
        assert st["live_keys"] == 1 and st["wal_records"] == 3, st

    # 7. Delete non-existent key is idempotent
    def t07_delete_missing(db, _):
        assert run_db(db, ["del", "ghost"]).returncode == 0
        assert run_db(db, ["get", "ghost"]).returncode == 1
        st = parse_stats(run_db(db, ["stats"]).stdout)
        assert st["live_keys"] == 0 and st["wal_records"] == 1, st

    # 8. Re-insert deleted key resurrects it cleanly
    def t08_resurrect_after_del(db, _):
        assert run_db(db, ["put", "k", "first"]).returncode == 0
        assert run_db(db, ["del", "k"]).returncode == 0
        assert run_db(db, ["get", "k"]).returncode == 1
        assert run_db(db, ["put", "k", "second"]).returncode == 0
        r = run_db(db, ["get", "k"])
        assert r.returncode == 0 and r.stdout == b"second\n"

    # 9. Empty value round-trip
    def t09_empty_value(db, _):
        assert run_db(db, ["put", "empty", ""]).returncode == 0
        r = run_db(db, ["get", "empty"])
        assert r.returncode == 0 and r.stdout == b"\n", (r.returncode, r.stdout)
        r = run_db(db, ["scan"])
        assert r.returncode == 0 and r.stdout == b"empty\t\n", r.stdout

    # 10. Empty key round-trip & deletion
    def t10_empty_key(db, _):
        assert run_db(db, ["put", "", "blank_key_val"]).returncode == 0
        r = run_db(db, ["get", ""])
        assert r.returncode == 0 and r.stdout == b"blank_key_val\n"
        assert run_db(db, ["del", ""]).returncode == 0
        assert run_db(db, ["get", ""]).returncode == 1

    # 11. Special characters, spaces, symbols, and UTF-8
    def t11_special_and_utf8(db, _):
        cases = [
            ("k:space key", "hello world\twith\ttabs"),
            ("k:utf8", "café 日本語 🚀"),
            ("k:punct", "!@#$%^&*()_+-=[]{}|;':\",./<>?"),
        ]
        for k, v in cases:
            assert run_db(db, ["put", k, v]).returncode == 0
        for k, v in cases:
            r = run_db(db, ["get", k])
            assert r.returncode == 0 and r.stdout == (v + "\n").encode("utf-8")

    # 12. Large value (32 KiB) checksum & persistence
    def t12_large_value(db, _):
        big = ("0123456789abcdef" * 2048)
        assert len(big) == 32768
        assert run_db(db, ["put", "blob", big]).returncode == 0
        r = run_db(db, ["get", "blob"])
        assert r.returncode == 0 and r.stdout == (big + "\n").encode("ascii")

    # 13. Full sorted scan
    def t13_scan_sorted(db, _):
        items = [("z", "26"), ("a", "1"), ("m", "13"), ("aa", "2"), ("b", "3")]
        for k, v in items:
            assert run_db(db, ["put", k, v]).returncode == 0
        r = run_db(db, ["scan"])
        assert r.returncode == 0
        expected = "".join(f"{k}\t{v}\n" for k, v in sorted(items)).encode()
        assert r.stdout == expected, (r.stdout, expected)

    # 14. Prefix scan
    def t14_scan_prefix(db, _):
        items = [
            ("app:2", "two"),
            ("app:1", "one"),
            ("app:10", "ten"),
            ("api:1", "api"),
            ("ban:1", "ban"),
        ]
        for k, v in items:
            assert run_db(db, ["put", k, v]).returncode == 0
        r = run_db(db, ["scan", "app:"])
        assert r.returncode == 0
        assert r.stdout == b"app:1\tone\napp:10\tten\napp:2\ttwo\n", r.stdout

    # 15. Prefix scan with no matches
    def t15_scan_prefix_no_match(db, _):
        assert run_db(db, ["put", "foo", "bar"]).returncode == 0
        r = run_db(db, ["scan", "zzz"])
        assert r.returncode == 0 and r.stdout == b""

    # 16. Scan & stats on non-existent DB
    def t16_scan_stats_empty(db, _):
        r = run_db(db, ["scan"])
        assert r.returncode == 0 and r.stdout == b""
        r = run_db(db, ["stats"])
        assert r.returncode == 0
        st = parse_stats(r.stdout)
        assert st == {"live_keys": 0, "wal_records": 0, "wal_bytes": 0}, st

    # 17. Stats accuracy matches exact WAL file size on disk
    def t17_stats_exact_bytes(db, _):
        assert run_db(db, ["put", "k1", "val1"]).returncode == 0
        assert run_db(db, ["put", "k2", "val22"]).returncode == 0
        assert run_db(db, ["del", "k1"]).returncode == 0
        st = parse_stats(run_db(db, ["stats"]).stdout)
        disk_sz = os.path.getsize(db)
        # Record overhead = 13 header + 8 checksum = 21 bytes per record
        expected_sz = (21 + 2 + 4) + (21 + 2 + 5) + (21 + 2 + 0)
        assert disk_sz == expected_sz, (disk_sz, expected_sz)
        assert st == {"live_keys": 1, "wal_records": 3, "wal_bytes": disk_sz}, st

    # 18. Compaction reduces WAL size, removes overwrites & tombstones, preserves live keys
    def t18_compact_reduces_size(db, _):
        batch = []
        for i in range(40):
            batch.append(f"PUT k{i:02d} initial_value_{i:02d}")
        for r in range(4):
            for i in range(40):
                batch.append(f"PUT k{i:02d} round{r}_value_{i:02d}")
        for i in range(0, 40, 2):
            batch.append(f"DEL k{i:02d}")
        assert run_db(db, ["batch"], ("\n".join(batch) + "\n").encode()).returncode == 0

        before = parse_stats(run_db(db, ["stats"]).stdout)
        assert before["live_keys"] == 20
        assert before["wal_records"] == 220

        assert run_db(db, ["compact"]).returncode == 0

        after = parse_stats(run_db(db, ["stats"]).stdout)
        assert after["live_keys"] == 20
        assert after["wal_records"] == 20
        assert after["wal_bytes"] < before["wal_bytes"] // 5, (before, after)
        assert os.path.getsize(db) == after["wal_bytes"]

        # Verify every live & deleted key
        for i in range(40):
            r = run_db(db, ["get", f"k{i:02d}"])
            if i % 2 == 0:
                assert r.returncode == 1
            else:
                assert r.returncode == 0 and r.stdout == f"round3_value_{i:02d}\n".encode()

    # 19. Compaction of all-deleted DB yields 0-byte WAL
    def t19_compact_all_deleted(db, _):
        assert run_db(db, ["put", "x", "1"]).returncode == 0
        assert run_db(db, ["put", "y", "2"]).returncode == 0
        assert run_db(db, ["del", "x"]).returncode == 0
        assert run_db(db, ["del", "y"]).returncode == 0
        assert run_db(db, ["compact"]).returncode == 0
        assert os.path.getsize(db) == 0
        st = parse_stats(run_db(db, ["stats"]).stdout)
        assert st == {"live_keys": 0, "wal_records": 0, "wal_bytes": 0}, st

    # 20. Compaction idempotency
    def t20_compact_idempotent(db, _):
        assert run_db(db, ["put", "a", "1"]).returncode == 0
        assert run_db(db, ["put", "b", "2"]).returncode == 0
        assert run_db(db, ["put", "a", "3"]).returncode == 0
        assert run_db(db, ["compact"]).returncode == 0
        st1 = parse_stats(run_db(db, ["stats"]).stdout)
        scan1 = run_db(db, ["scan"]).stdout
        assert run_db(db, ["compact"]).returncode == 0
        st2 = parse_stats(run_db(db, ["stats"]).stdout)
        scan2 = run_db(db, ["scan"]).stdout
        assert st1 == st2 and scan1 == scan2

    # 21. Crash recovery: truncated mid-header tail
    def t21_crash_truncated_header(db, _):
        assert run_db(db, ["put", "k1", "good1"]).returncode == 0
        assert run_db(db, ["put", "k2", "good2"]).returncode == 0
        good_sz = os.path.getsize(db)
        # Simulate crash leaving 7 bytes of a partial header
        with open(db, "ab") as f:
            f.write(b"UW01\x01\x05\x00")
        assert run_db(db, ["get", "k1"]).stdout == b"good1\n"
        assert run_db(db, ["get", "k2"]).stdout == b"good2\n"
        st = parse_stats(run_db(db, ["stats"]).stdout)
        assert st["live_keys"] == 2 and st["wal_records"] == 2 and st["wal_bytes"] == good_sz + 7

    # 22. Crash recovery: truncated mid-payload tail
    def t22_crash_truncated_payload(db, _):
        assert run_db(db, ["put", "keep", "alive"]).returncode == 0
        assert run_db(db, ["put", "victim", "long_value_that_will_be_cut"]).returncode == 0
        raw = open(db, "rb").read()
        # Truncate 15 bytes from the end (cuts mid-value + checksum of 2nd record)
        with open(db, "wb") as f:
            f.write(raw[:-15])
        assert run_db(db, ["get", "keep"]).stdout == b"alive\n"
        assert run_db(db, ["get", "victim"]).returncode == 1
        st = parse_stats(run_db(db, ["stats"]).stdout)
        assert st["live_keys"] == 1 and st["wal_records"] == 1

    # 23. Crash recovery: truncated mid-checksum tail (only 3 bytes missing)
    def t23_crash_truncated_checksum(db, _):
        assert run_db(db, ["put", "a", "1"]).returncode == 0
        assert run_db(db, ["put", "b", "2"]).returncode == 0
        raw = open(db, "rb").read()
        with open(db, "wb") as f:
            f.write(raw[:-3])
        assert run_db(db, ["get", "a"]).stdout == b"1\n"
        assert run_db(db, ["get", "b"]).returncode == 1

    # 24. Corrupt tail recovery: single bit-flip in value caught by 64-bit mem_hash
    def t24_corrupt_bitflip_value(db, _):
        assert run_db(db, ["put", "k1", "intact"]).returncode == 0
        sz1 = os.path.getsize(db)
        assert run_db(db, ["put", "k2", "corrupted_payload"]).returncode == 0
        raw = bytearray(open(db, "rb").read())
        # Flip 1 bit inside the second record's value bytes
        raw[sz1 + 13 + 2 + 4] ^= 0x01
        with open(db, "wb") as f:
            f.write(raw)
        assert run_db(db, ["get", "k1"]).stdout == b"intact\n"
        assert run_db(db, ["get", "k2"]).returncode == 1

    # 25. Corrupt tail recovery: bit-flip in checksum + next PUT heals WAL cleanly
    def t25_corrupt_checksum_and_heal(db, _):
        assert run_db(db, ["put", "k1", "ok1"]).returncode == 0
        sz1 = os.path.getsize(db)
        assert run_db(db, ["put", "k2", "bad2"]).returncode == 0
        raw = bytearray(open(db, "rb").read())
        # Flip 1 bit in the last byte of the 64-bit checksum
        raw[-1] ^= 0x80
        with open(db, "wb") as f:
            f.write(raw)
        assert run_db(db, ["get", "k1"]).stdout == b"ok1\n"
        assert run_db(db, ["get", "k2"]).returncode == 1
        # Appending a new record should discard corrupt tail and write cleanly
        assert run_db(db, ["put", "k3", "healed"]).returncode == 0
        assert run_db(db, ["get", "k1"]).stdout == b"ok1\n"
        assert run_db(db, ["get", "k2"]).returncode == 1
        assert run_db(db, ["get", "k3"]).stdout == b"healed\n"
        st = parse_stats(run_db(db, ["stats"]).stdout)
        assert st["live_keys"] == 2 and st["wal_records"] == 2
        assert st["wal_bytes"] == sz1 + (21 + 2 + 6), st

    # 26. Batch mode: PUT (with spaces & empty val), GET (hit & miss), DEL, COUNT, CRLF, no trailing NL
    def t26_batch_protocol(db, _):
        script = (
            "PUT msg hello world from ultradb\r\n"
            "\r\n"
            "PUT empty \n"
            "PUT dropme bye\n"
            "COUNT\n"
            "GET msg\n"
            "GET empty\n"
            "DEL dropme\n"
            "GET dropme\n"
            "COUNT"
        ).encode()
        r = run_db(db, ["batch"], script)
        assert r.returncode == 0, r.stderr
        assert r.stdout == b"3\nhello world from ultradb\n\nNOT_FOUND\n2\n", r.stdout

    # 27. Batch persistence across restarts + scan + compact
    def t27_batch_persistence(db, _):
        script = b"PUT c 3\nPUT a 1\nPUT b 2\nPUT a 10\nDEL b\n"
        assert run_db(db, ["batch"], script).returncode == 0
        r = run_db(db, ["scan"])
        assert r.returncode == 0 and r.stdout == b"a\t10\nc\t3\n", r.stdout
        assert run_db(db, ["compact"]).returncode == 0
        r = run_db(db, ["scan"])
        assert r.returncode == 0 and r.stdout == b"a\t10\nc\t3\n"

    # 28. Batch read-only session does not modify WAL bytes
    def t28_batch_readonly_no_rewrite(db, _):
        assert run_db(db, ["put", "x", "42"]).returncode == 0
        before = open(db, "rb").read()
        r = run_db(db, ["batch"], b"GET x\nGET missing\nCOUNT\n")
        assert r.returncode == 0 and r.stdout == b"42\nNOT_FOUND\n1\n"
        after = open(db, "rb").read()
        assert before == after

    # 29. Large sorted scan (2,000 shuffled keys exercises introsort + heapsort/insertion paths)
    def t29_large_sorted_scan(db, _):
        rng = random.Random(42)
        keys = [f"item:{i:05d}" for i in range(2000)]
        rng.shuffle(keys)
        script = "".join(f"PUT {k} v_{k}\n" for k in keys).encode()
        assert run_db(db, ["batch"], script).returncode == 0
        r = run_db(db, ["scan"])
        assert r.returncode == 0
        expected = "".join(f"item:{i:05d}\tv_item:{i:05d}\n" for i in range(2000)).encode()
        assert r.stdout == expected, "sorted scan mismatch on 2000 keys"

        # Prefix subset scan
        r2 = run_db(db, ["scan", "item:005"])
        assert r2.returncode == 0
        expected2 = "".join(f"item:{i:05d}\tv_item:{i:05d}\n" for i in range(500, 600)).encode()
        assert r2.stdout == expected2

    # 30. CLI error handling: missing args, unknown cmd, invalid path
    def t30_cli_errors(db, tmp):
        r = subprocess.run([ULTRADB], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        assert r.returncode == 2 and b"usage:" in r.stderr
        r = run_db(db, ["bogus"])
        assert r.returncode == 2 and b"unknown command" in r.stderr
        r = run_db(db, ["put", "only_key"])
        assert r.returncode == 2 and b"usage:" in r.stderr
        bad_path = os.path.join(tmp, "no_such_dir", "db.udb")
        r = run_db(bad_path, ["put", "k", "v"])
        assert r.returncode == 2 and b"failed to write WAL" in r.stderr

    # 31. Corrupt tail headers: huge klen/vlen overflow, invalid op, DEL with non-zero vlen, bad magic
    def t31_corrupt_malformed_headers(db, _):
        assert run_db(db, ["put", "safe", "value"]).returncode == 0
        good = open(db, "rb").read()
        bad_tails = [
            b"XXXX" + struct.pack("<BII", 1, 1, 1) + b"ab" + b"\x00" * 8,
            b"UW01" + struct.pack("<BII", 99, 1, 1) + b"ab" + b"\x00" * 8,
            b"UW01" + struct.pack("<BII", 1, 0xFFFFFFFF, 0xFFFFFFFF) + b"\x00" * 16,
            b"UW01" + struct.pack("<BII", 2, 1, 4) + b"kval!" + b"\x00" * 8,
        ]
        for tail in bad_tails:
            with open(db, "wb") as f:
                f.write(good + tail)
            r = run_db(db, ["get", "safe"])
            assert r.returncode == 0 and r.stdout == b"value\n", (tail, r.returncode, r.stdout)
            st = parse_stats(run_db(db, ["stats"]).stdout)
            assert st["live_keys"] == 1 and st["wal_records"] == 1, st

    tests = [
        ("01_put_get", t01_put_get),
        ("02_get_missing_existing", t02_get_missing_existing),
        ("03_get_missing_nonexistent", t03_get_missing_nonexistent),
        ("04_persistence_restarts", t04_persistence_restarts),
        ("05_overwrite", t05_overwrite),
        ("06_delete_existing", t06_delete_existing),
        ("07_delete_missing", t07_delete_missing),
        ("08_resurrect_after_del", t08_resurrect_after_del),
        ("09_empty_value", t09_empty_value),
        ("10_empty_key", t10_empty_key),
        ("11_special_and_utf8", t11_special_and_utf8),
        ("12_large_value", t12_large_value),
        ("13_scan_sorted", t13_scan_sorted),
        ("14_scan_prefix", t14_scan_prefix),
        ("15_scan_prefix_no_match", t15_scan_prefix_no_match),
        ("16_scan_stats_empty", t16_scan_stats_empty),
        ("17_stats_exact_bytes", t17_stats_exact_bytes),
        ("18_compact_reduces_size", t18_compact_reduces_size),
        ("19_compact_all_deleted", t19_compact_all_deleted),
        ("20_compact_idempotent", t20_compact_idempotent),
        ("21_crash_truncated_header", t21_crash_truncated_header),
        ("22_crash_truncated_payload", t22_crash_truncated_payload),
        ("23_crash_truncated_checksum", t23_crash_truncated_checksum),
        ("24_corrupt_bitflip_value", t24_corrupt_bitflip_value),
        ("25_corrupt_checksum_and_heal", t25_corrupt_checksum_and_heal),
        ("26_batch_protocol", t26_batch_protocol),
        ("27_batch_persistence", t27_batch_persistence),
        ("28_batch_readonly_no_rewrite", t28_batch_readonly_no_rewrite),
        ("29_large_sorted_scan", t29_large_sorted_scan),
        ("30_cli_errors", t30_cli_errors),
        ("31_corrupt_malformed_headers", t31_corrupt_malformed_headers),
    ]

    for name, fn in tests:
        run_test(name, fn)

    print(f"E2E tests: {passed}/{len(tests)} passed ({failed} failed)")
    if failed:
        sys.exit(1)

    # Benchmark: 50,000 batch ops (25,000 PUT + 25,000 GET) vs sqlite3
    print("\n--- Benchmark: 50,000 batch ops (25,000 PUT + 25,000 GET) ---")
    n_keys = 25_000
    total_ops = n_keys * 2

    with tempfile.TemporaryDirectory(prefix="ultradb_bench_") as tmp:
        udb_path = os.path.join(tmp, "bench.udb")
        batch_lines = [f"PUT key:{i:06d} val_{i:06d}" for i in range(n_keys)]
        batch_lines += [f"GET key:{i:06d}" for i in range(n_keys)]
        batch_payload = ("\n".join(batch_lines) + "\n").encode()
        expected_out = ("\n".join(f"val_{i:06d}" for i in range(n_keys)) + "\n").encode()

        # Run 3 trials and report best/median for ultradb
        udb_times = []
        for _ in range(3):
            if os.path.exists(udb_path):
                os.remove(udb_path)
            t0 = time.perf_counter()
            r = run_db(udb_path, ["batch"], batch_payload)
            t1 = time.perf_counter()
            assert r.returncode == 0, r.stderr
            assert r.stdout == expected_out, "ultradb batch benchmark output mismatch!"
            udb_times.append(t1 - t0)

        udb_med = sorted(udb_times)[1]
        udb_ops = total_ops / udb_med
        udb_sz = os.path.getsize(udb_path)

        # Measure WAL replay + stats latency on the 25,000-record persistent WAL
        t0 = time.perf_counter()
        st_r = run_db(udb_path, ["stats"])
        t1 = time.perf_counter()
        assert st_r.returncode == 0
        st = parse_stats(st_r.stdout)
        assert st["live_keys"] == n_keys and st["wal_records"] == n_keys
        replay_ms = (t1 - t0) * 1000.0

        print(
            f"ultradb : {udb_med * 1000:7.2f} ms median | {udb_ops:11,.0f} ops/sec | "
            f"WAL {udb_sz:,} B | replay+stats {replay_ms:.2f} ms"
        )

        sqlite_bin = shutil.which("sqlite3")
        if sqlite_bin:
            sq_path = os.path.join(tmp, "bench.sqlite")
            sql_lines = [
                "PRAGMA journal_mode=WAL;",
                "CREATE TABLE kv (k TEXT PRIMARY KEY, v TEXT);",
                "BEGIN;",
            ]
            sql_lines += [
                f"INSERT OR REPLACE INTO kv VALUES ('key:{i:06d}','val_{i:06d}');"
                for i in range(n_keys)
            ]
            sql_lines += [
                f"SELECT v FROM kv WHERE k='key:{i:06d}';"
                for i in range(n_keys)
            ]
            sql_lines.append("COMMIT;")
            sql_payload = ("\n".join(sql_lines) + "\n").encode()

            sq_times = []
            for _ in range(3):
                for ext in ("", "-wal", "-shm"):
                    p = sq_path + ext
                    if os.path.exists(p):
                        os.remove(p)
                t0 = time.perf_counter()
                r = subprocess.run(
                    [sqlite_bin, sq_path],
                    input=sql_payload,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                )
                t1 = time.perf_counter()
                assert r.returncode == 0, r.stderr
                # Strip the "wal\n" line printed by PRAGMA journal_mode=WAL
                out = r.stdout
                if out.startswith(b"wal\n"):
                    out = out[4:]
                assert out == expected_out, "sqlite3 benchmark output mismatch!"
                sq_times.append(t1 - t0)

            sq_med = sorted(sq_times)[1]
            sq_ops = total_ops / sq_med
            sq_sz = sum(
                os.path.getsize(sq_path + ext)
                for ext in ("", "-wal", "-shm")
                if os.path.exists(sq_path + ext)
            )
            speedup = sq_med / udb_med
            print(
                f"sqlite3 : {sq_med * 1000:7.2f} ms median | {sq_ops:11,.0f} ops/sec | "
                f"DB+WAL {sq_sz:,} B"
            )
            print(f"speedup : {speedup:.2f}x faster than sqlite3 CLI")
        else:
            print("sqlite3 : not installed (skipped comparison)")


if __name__ == "__main__":
    main()
