#!/usr/bin/env python3
"""Differential test suite + 100 MB throughput benchmark for examples/ultrashasum."""

import hashlib
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import zlib


def run_cmd(cmd, stdin_bytes=None, cwd=None):
    return subprocess.run(
        cmd,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=cwd,
        check=False,
    )


def ref_shasum(args, stdin_bytes=None, cwd=None):
    return run_cmd(["/usr/bin/shasum", "-a", "256"] + args, stdin_bytes=stdin_bytes, cwd=cwd)


def main():
    if len(sys.argv) < 2:
        print(f"usage: {sys.argv[0]} <path-to-ultrashasum-bin>", file=sys.stderr)
        sys.exit(2)

    bin_path = os.path.abspath(sys.argv[1])
    if not os.path.isfile(bin_path):
        print(f"error: binary not found: {bin_path}", file=sys.stderr)
        sys.exit(2)

    passed = 0
    failed = 0

    def check(name, cond, detail=""):
        nonlocal passed, failed
        if cond:
            passed += 1
            print(f"  [PASS] {name}")
        else:
            failed += 1
            print(f"  [FAIL] {name}: {detail}")

    with tempfile.TemporaryDirectory(prefix="ultrashasum_test_") as tmp:
        # Prepare fixtures
        f_empty = os.path.join(tmp, "empty.bin")
        f_abc = os.path.join(tmp, "abc.txt")
        f_bin256 = os.path.join(tmp, "bin256.bin")
        f_large = os.path.join(tmp, "large200k.bin")
        f_dash = os.path.join(tmp, "-leading-dash.txt")
        f_123 = os.path.join(tmp, "123456789.txt")

        open(f_empty, "wb").write(b"")
        open(f_abc, "wb").write(b"abc")
        open(f_bin256, "wb").write(bytes(range(256)))
        large_data = (bytes(range(256)) * 800) + b"tail-bytes-for-unaligned-len!"
        open(f_large, "wb").write(large_data)
        open(f_dash, "wb").write(b"dash-filename-content\n")
        open(f_123, "wb").write(b"123456789")

        # 1. Empty file parity vs /usr/bin/shasum -a 256
        u = run_cmd([bin_path, f_empty])
        r = ref_shasum([f_empty])
        check("01_empty_file_parity", u.returncode == 0 and u.stdout == r.stdout and u.stderr == b"", f"got={u.stdout!r} ref={r.stdout!r}")

        # 2. "abc" NIST FIPS 180-4 test vector parity
        u = run_cmd([bin_path, f_abc])
        r = ref_shasum([f_abc])
        check("02_abc_nist_vector", u.returncode == 0 and u.stdout == r.stdout and u.stdout.startswith(b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  "), f"got={u.stdout!r} ref={r.stdout!r}")

        # 3. SHA-256 padding boundary lengths (55, 56, 63, 64, 65, 119, 120, 128)
        b_ok = True
        b_detail = ""
        for sz in (1, 55, 56, 63, 64, 65, 119, 120, 128):
            fp = os.path.join(tmp, f"pad_{sz}.bin")
            data = bytes((i * 37 + sz) & 0xFF for i in range(sz))
            open(fp, "wb").write(data)
            u = run_cmd([bin_path, fp])
            r = ref_shasum([fp])
            if u.returncode != 0 or u.stdout != r.stdout:
                b_ok = False
                b_detail = f"sz={sz} got={u.stdout!r} ref={r.stdout!r}"
                break
        check("03_sha256_block_boundaries", b_ok, b_detail)

        # 4. Binary 256-byte (0x00..0xFF) parity
        u = run_cmd([bin_path, f_bin256])
        r = ref_shasum([f_bin256])
        check("04_binary_256byte_parity", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 5. Large >64 KB mmap path parity
        u = run_cmd([bin_path, f_large])
        r = ref_shasum([f_large])
        check("05_large_200kb_mmap_parity", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 6. Multi-file parity
        u = run_cmd([bin_path, f_empty, f_abc, f_bin256, f_large])
        r = ref_shasum([f_empty, f_abc, f_bin256, f_large])
        check("06_multi_file_parity", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 7. Stdin with no file args
        u = run_cmd([bin_path], stdin_bytes=b"abc")
        r = ref_shasum([], stdin_bytes=b"abc")
        check("07_stdin_no_args", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 8. Stdin with explicit '-'
        u = run_cmd([bin_path, "-"], stdin_bytes=bytes(range(256)))
        r = ref_shasum(["-"], stdin_bytes=bytes(range(256)))
        check("08_stdin_explicit_dash", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 9. Empty stdin
        u = run_cmd([bin_path], stdin_bytes=b"")
        r = ref_shasum([], stdin_bytes=b"")
        check("09_stdin_empty", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 10. Mixed file + '-' stdin + file
        u = run_cmd([bin_path, f_abc, "-", f_empty], stdin_bytes=b"hello stdin\n")
        r = ref_shasum([f_abc, "-", f_empty], stdin_bytes=b"hello stdin\n")
        check("10_mixed_file_and_stdin", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 11. Explicit -a 256 flag
        u = run_cmd([bin_path, "-a", "256", f_abc, f_bin256])
        r = ref_shasum([f_abc, f_bin256])
        check("11_flag_a_256", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 12. Compact -a256 flag
        u = run_cmd([bin_path, "-a256", f_abc])
        r = ref_shasum([f_abc])
        check("12_flag_a256_compact", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 13. '--' end-of-options for leading-dash filename
        u = run_cmd([bin_path, "--", "-leading-dash.txt"], cwd=tmp)
        r = ref_shasum(["--", "-leading-dash.txt"], cwd=tmp)
        check("13_double_dash_leading_hyphen_file", u.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 14. -c pass (byte-for-byte parity vs /usr/bin/shasum -a 256 -c)
        sums_ok = os.path.join(tmp, "sums_ok.sha256")
        ref_out = ref_shasum([f_empty, f_abc, f_bin256, f_large]).stdout
        open(sums_ok, "wb").write(ref_out)
        u = run_cmd([bin_path, "-c", sums_ok])
        r = ref_shasum(["-c", sums_ok])
        check("14_check_pass_parity", u.returncode == 0 and r.returncode == 0 and u.stdout == r.stdout, f"got={u.stdout!r} ref={r.stdout!r}")

        # 15. --check long flag pass
        u = run_cmd([bin_path, "--check", sums_ok])
        check("15_check_long_flag_pass", u.returncode == 0 and u.stdout == r.stdout, f"rc={u.returncode} out={u.stdout!r}")

        # 16. -c fail (1 bad checksum among valid ones)
        sums_fail = os.path.join(tmp, "sums_fail.sha256")
        bad_line = b"0" * 64 + b"  " + f_abc.encode() + b"\n"
        open(sums_fail, "wb").write(
            ref_shasum([f_empty]).stdout + bad_line + ref_shasum([f_bin256]).stdout
        )
        u = run_cmd([bin_path, "-c", sums_fail])
        r = ref_shasum(["-c", sums_fail])
        check("16_check_fail_parity", u.returncode == 1 and r.returncode == 1 and u.stdout == r.stdout, f"rc={u.returncode} got={u.stdout!r} ref={r.stdout!r}")

        # 17. -c binary star format (`<64-hex> *<path>`)
        sums_star = os.path.join(tmp, "sums_star.sha256")
        h_abc = hashlib.sha256(b"abc").hexdigest()
        h_bin = hashlib.sha256(bytes(range(256))).hexdigest()
        open(sums_star, "w").write(f"{h_abc} *{f_abc}\n{h_bin} *{f_bin256}\n")
        u = run_cmd([bin_path, "-c", sums_star])
        r = ref_shasum(["-c", sums_star])
        check("17_check_binary_star_format", u.returncode == 0 and u.stdout == r.stdout, f"rc={u.returncode} got={u.stdout!r} ref={r.stdout!r}")

        # 18. -c uppercase hex + CRLF + comments/blank lines
        sums_uc = os.path.join(tmp, "sums_uc.sha256")
        open(sums_uc, "wb").write(
            f"# comment line\r\n\r\n{h_abc.upper()}  {f_abc}\r\n{h_bin.upper()} *{f_bin256}\r\n".encode()
        )
        u = run_cmd([bin_path, "-c", sums_uc])
        exp_uc = f"{f_abc}: OK\n{f_bin256}: OK\n".encode()
        check("18_check_uppercase_crlf_comments", u.returncode == 0 and u.stdout == exp_uc, f"rc={u.returncode} out={u.stdout!r}")

        # 19. -c missing target file -> stderr diagnostic + FAILED + exit 1
        missing_target = os.path.join(tmp, "does_not_exist.bin")
        sums_miss = os.path.join(tmp, "sums_miss.sha256")
        open(sums_miss, "w").write(f"{h_abc}  {f_abc}\n{h_abc}  {missing_target}\n")
        u = run_cmd([bin_path, "-c", sums_miss])
        exp_miss = f"{f_abc}: OK\n{missing_target}: FAILED\n".encode()
        check(
            "19_check_missing_target_file",
            u.returncode == 1 and u.stdout == exp_miss and len(u.stderr) > 0,
            f"rc={u.returncode} out={u.stdout!r} err={u.stderr!r}",
        )

        # 20. -c with --quiet / -q (all OK suppresses output; failure prints only FAILED)
        u_q_ok = run_cmd([bin_path, "-c", "--quiet", sums_ok])
        u_q_fail = run_cmd([bin_path, "-q", "-c", sums_fail])
        exp_q_fail = f"{f_abc}: FAILED\n".encode()
        check(
            "20_check_quiet_mode",
            u_q_ok.returncode == 0 and u_q_ok.stdout == b"" and u_q_fail.returncode == 1 and u_q_fail.stdout == exp_q_fail,
            f"ok=({u_q_ok.returncode},{u_q_ok.stdout!r}) fail=({u_q_fail.returncode},{u_q_fail.stdout!r})",
        )

        # 21. -c reading checksum list from stdin
        u = run_cmd([bin_path, "-c"], stdin_bytes=ref_out)
        r = ref_shasum(["-c"], stdin_bytes=ref_out)
        check("21_check_from_stdin", u.returncode == 0 and u.stdout == r.stdout, f"rc={u.returncode} out={u.stdout!r}")

        # 22. -c missing checksum file + malformed checksum file
        u_no_chk = run_cmd([bin_path, "-c", os.path.join(tmp, "no_such_sums.txt")])
        sums_bad = os.path.join(tmp, "malformed.txt")
        open(sums_bad, "w").write("not a valid checksum line\n")
        u_bad_chk = run_cmd([bin_path, "-c", sums_bad])
        check(
            "22_check_missing_and_malformed_sumfile",
            u_no_chk.returncode == 1 and len(u_no_chk.stderr) > 0 and u_bad_chk.returncode == 1 and len(u_bad_chk.stderr) > 0,
            f"no_chk={u_no_chk.returncode}/{u_no_chk.stderr!r} bad={u_bad_chk.returncode}/{u_bad_chk.stderr!r}",
        )

        # 23. --crc32 decimal format vs Python zlib.crc32 (empty, abc, 123456789, bin256, large)
        crc_files = [
            (f_empty, b""),
            (f_abc, b"abc"),
            (f_123, b"123456789"),
            (f_bin256, bytes(range(256))),
            (f_large, large_data),
        ]
        u = run_cmd([bin_path, "--crc32"] + [p for p, _ in crc_files])
        exp_crc = "".join(
            f"{zlib.crc32(data) & 0xffffffff} {len(data)} {p}\n" for p, data in crc_files
        ).encode()
        check("23_crc32_decimal_vs_zlib", u.returncode == 0 and u.stdout == exp_crc, f"got={u.stdout!r} exp={exp_crc!r}")

        # 24. -a crc32 + --hex (including leading-zero CRC32 hex test!)
        # Find a tiny payload whose CRC32 has a leading zero nibble (< 0x10000000)
        lz_data = b"a"
        for k in range(1000):
            cand = f"lz_{k}".encode()
            if (zlib.crc32(cand) & 0xF0000000) == 0:
                lz_data = cand
                break
        f_lz = os.path.join(tmp, "lz.bin")
        open(f_lz, "wb").write(lz_data)
        u_hex = run_cmd([bin_path, "-a", "crc32", "--hex", f_123, f_lz, f_empty])
        exp_hex = (
            f"{zlib.crc32(b'123456789') & 0xffffffff:08x} 9 {f_123}\n"
            f"{zlib.crc32(lz_data) & 0xffffffff:08x} {len(lz_data)} {f_lz}\n"
            f"{zlib.crc32(b'') & 0xffffffff:08x} 0 {f_empty}\n"
        ).encode()
        check("24_crc32_hex_and_leading_zero", u_hex.returncode == 0 and u_hex.stdout == exp_hex, f"got={u_hex.stdout!r} exp={exp_hex!r}")

        # 25. --crc32 from stdin
        u_stdin_crc = run_cmd([bin_path, "--crc32"], stdin_bytes=b"123456789")
        exp_stdin_crc = f"{zlib.crc32(b'123456789') & 0xffffffff} 9 -\n".encode()
        check("25_crc32_stdin", u_stdin_crc.returncode == 0 and u_stdin_crc.stdout == exp_stdin_crc, f"got={u_stdin_crc.stdout!r} exp={exp_stdin_crc!r}")

        # 26. -r recursive directory tree (sorted, nested dirs, empty dir, trailing slash)
        tree = os.path.join(tmp, "tree")
        os.makedirs(os.path.join(tree, "b_dir", "nested"))
        os.makedirs(os.path.join(tree, "a_dir"))
        os.makedirs(os.path.join(tree, "empty_dir"))
        tree_files = {
            os.path.join(tree, "z_top.txt"): b"top-z",
            os.path.join(tree, "a_dir", "2.txt"): b"a2",
            os.path.join(tree, "a_dir", "1.txt"): b"a1",
            os.path.join(tree, "b_dir", "mid.txt"): b"mid",
            os.path.join(tree, "b_dir", "nested", "deep.bin"): bytes(range(128)),
        }
        for p, d in tree_files.items():
            open(p, "wb").write(d)
        sorted_paths = sorted(tree_files.keys())
        u_rec = run_cmd([bin_path, "-r", tree])
        r_rec = ref_shasum(sorted_paths)
        u_rec_slash = run_cmd([bin_path, "-r", tree + "/"])
        check(
            "26_recursive_sha256_sorted",
            u_rec.returncode == 0 and u_rec.stdout == r_rec.stdout and u_rec_slash.stdout == r_rec.stdout,
            f"got={u_rec.stdout!r} ref={r_rec.stdout!r}",
        )

        # 27. -r with --crc32
        u_rec_crc = run_cmd([bin_path, "-r", "--crc32", tree])
        exp_rec_crc = "".join(
            f"{zlib.crc32(tree_files[p]) & 0xffffffff} {len(tree_files[p])} {p}\n" for p in sorted_paths
        ).encode()
        check("27_recursive_crc32_sorted", u_rec_crc.returncode == 0 and u_rec_crc.stdout == exp_rec_crc, f"got={u_rec_crc.stdout!r} exp={exp_rec_crc!r}")

        # 28. Missing file -> stderr diagnostic + non-zero exit + continues remaining files
        missing = os.path.join(tmp, "no_such_file.bin")
        u_miss = run_cmd([bin_path, missing, f_abc])
        r_abc = ref_shasum([f_abc])
        check(
            "28_missing_file_diag_and_continue",
            u_miss.returncode == 1 and len(u_miss.stderr) > 0 and u_miss.stdout == r_abc.stdout,
            f"rc={u_miss.returncode} out={u_miss.stdout!r} err={u_miss.stderr!r}",
        )

        # 29. Directory passed without -r -> stderr diagnostic + non-zero exit
        u_dir = run_cmd([bin_path, tree])
        check(
            "29_dir_without_r_errors",
            u_dir.returncode == 1 and b"Is a directory" in u_dir.stderr,
            f"rc={u_dir.returncode} err={u_dir.stderr!r}",
        )

        # 30. Invalid option & unsupported algorithm -> stderr + non-zero exit
        u_bad_opt = run_cmd([bin_path, "--bogus-flag"])
        u_bad_alg = run_cmd([bin_path, "-a", "md5", f_abc])
        check(
            "30_invalid_flags_error",
            u_bad_opt.returncode == 1 and len(u_bad_opt.stderr) > 0 and u_bad_alg.returncode == 1 and len(u_bad_alg.stderr) > 0,
            f"opt={u_bad_opt.returncode} alg={u_bad_alg.returncode}",
        )

        print(f"\nDifferential tests: {passed}/{passed + failed} passed")
        if failed > 0:
            sys.exit(1)

        # ------------------------------------------------------------------
        # Head-to-head 100 MB Throughput Benchmark
        # ------------------------------------------------------------------
        print("\n=== 100 MB Throughput Benchmark ===")
        bench_size = 100 * 1024 * 1024  # 100 MiB = 104,857,600 bytes
        bench_mb = bench_size / (1024 * 1024)
        f_100m = os.path.join(tmp, "bench_100mb.bin")

        # Fast deterministic 100 MiB file (1 MiB chunk repeated 100x with varying byte)
        base_chunk = bytearray(os.urandom(1024 * 1024))
        py_sha = hashlib.sha256()
        py_crc = 0
        with open(f_100m, "wb") as fp:
            for i in range(100):
                base_chunk[0] = i & 0xFF
                fp.write(base_chunk)
                py_sha.update(base_chunk)
                py_crc = zlib.crc32(base_chunk, py_crc)
        exp_sha256 = py_sha.hexdigest()
        exp_crc32 = py_crc & 0xFFFFFFFF

        def bench(cmd, runs=5):
            # 1 warmup run to populate OS page cache & verify exit status
            warm = run_cmd(cmd)
            assert warm.returncode == 0, f"bench cmd failed: {cmd}: {warm.stderr!r}"
            times = []
            for _ in range(runs):
                t0 = time.perf_counter()
                res = run_cmd(cmd)
                dt = time.perf_counter() - t0
                assert res.returncode == 0
                times.append(dt)
            med = statistics.median(times)
            return med, warm.stdout.decode().strip()

        u_sha_t, u_sha_out = bench([bin_path, f_100m], runs=5)
        u_sha_dig = u_sha_out.split()[0]
        assert u_sha_dig == exp_sha256, f"ultrashasum SHA-256 mismatch: {u_sha_dig} != {exp_sha256}"

        sys_sha_t, sys_sha_out = bench(["/usr/bin/shasum", "-a", "256", f_100m], runs=3)
        sys_sha_dig = sys_sha_out.split()[0]
        assert sys_sha_dig == exp_sha256, f"/usr/bin/shasum mismatch: {sys_sha_dig} != {exp_sha256}"
        assert u_sha_out == sys_sha_out, f"stdout mismatch: {u_sha_out!r} != {sys_sha_out!r}"

        u_sha_mbs = bench_mb / u_sha_t
        sys_sha_mbs = bench_mb / sys_sha_t
        speedup_shasum = sys_sha_t / u_sha_t

        print(f"  100 MiB SHA-256 digest : {u_sha_dig} (EXACT parity vs /usr/bin/shasum & hashlib)")
        print(f"  ultrashasum SHA-256    : {u_sha_t * 1000:7.2f} ms ({u_sha_mbs:8.1f} MiB/s)")
        print(f"  /usr/bin/shasum -a 256 : {sys_sha_t * 1000:7.2f} ms ({sys_sha_mbs:8.1f} MiB/s)  -> ultrashasum is {speedup_shasum:.2f}x faster")

        openssl_bin = shutil.which("openssl") or ("/usr/bin/openssl" if os.path.exists("/usr/bin/openssl") else None)
        if openssl_bin:
            ossl_t, ossl_out = bench([openssl_bin, "dgst", "-sha256", f_100m], runs=5)
            ossl_dig = ossl_out.split()[-1]
            assert ossl_dig == exp_sha256, f"openssl mismatch: {ossl_dig} != {exp_sha256}"
            ossl_mbs = bench_mb / ossl_t
            print(f"  openssl dgst -sha256   : {ossl_t * 1000:7.2f} ms ({ossl_mbs:8.1f} MiB/s)  -> ultrashasum is {ossl_t / u_sha_t:.2f}x")

        u_crc_t, u_crc_out = bench([bin_path, "--crc32", f_100m], runs=5)
        u_crc_val = int(u_crc_out.split()[0])
        u_crc_sz = int(u_crc_out.split()[1])
        assert u_crc_val == exp_crc32 and u_crc_sz == bench_size, f"CRC-32 mismatch: {u_crc_out!r} != {exp_crc32} {bench_size}"
        u_crc_mbs = bench_mb / u_crc_t
        print(f"  ultrashasum --crc32    : {u_crc_t * 1000:7.2f} ms ({u_crc_mbs:8.1f} MiB/s)  (CRC32={u_crc_val}, EXACT parity vs zlib)")


if __name__ == "__main__":
    main()
