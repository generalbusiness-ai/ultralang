#!/usr/bin/env python3
"""Bidirectional differential test suite (>=35 tests vs /usr/bin/gzip & Python zlib)
+ 50 MiB compressible text head-to-head benchmark for examples/ultragzip."""

import hashlib
import os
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


def main():
    if len(sys.argv) < 2:
        print(f"usage: {sys.argv[0]} <path-to-ultragzip-bin>", file=sys.stderr)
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

    print("=== examples/ultragzip differential & interop tests ===")

    with tempfile.TemporaryDirectory(prefix="ultragzip_test_") as tmp:
        sample_text = (
            b"The quick brown fox jumps over the lazy dog.\n"
            b"UltraLang v0.33 portable RFC 1951/1950/1952 compression!\n"
        ) * 200
        bin256 = bytes(range(256)) * 64 + b"\x00\xff\x7f\x80tail"

        # 01. ultragzip default file compress -> /usr/bin/gzip -dc byte-for-byte + deletes original
        f1 = os.path.join(tmp, "t01.txt")
        open(f1, "wb").write(sample_text)
        u = run_cmd([bin_path, f1])
        r = run_cmd(["/usr/bin/gzip", "-dc", f1 + ".gz"])
        check(
            "01_ultragzip_file_to_sys_gzip_dc",
            u.returncode == 0
            and not os.path.exists(f1)
            and os.path.exists(f1 + ".gz")
            and r.returncode == 0
            and r.stdout == sample_text,
            f"u.rc={u.returncode} r.rc={r.returncode} len={len(r.stdout)}",
        )

        # 02. /usr/bin/gzip file -> ultragzip -dc byte-for-byte (keeps .gz)
        f2 = os.path.join(tmp, "t02.txt")
        open(f2, "wb").write(sample_text)
        run_cmd(["/usr/bin/gzip", f2])
        u = run_cmd([bin_path, "-dc", f2 + ".gz"])
        check(
            "02_sys_gzip_to_ultragzip_dc",
            u.returncode == 0
            and u.stdout == sample_text
            and os.path.exists(f2 + ".gz"),
            f"rc={u.returncode} len={len(u.stdout)}",
        )

        # 03. /usr/bin/gzip file -> ultragzip -d file mode (removes .gz)
        u = run_cmd([bin_path, "-d", f2 + ".gz"])
        check(
            "03_sys_gzip_to_ultragzip_d_file",
            u.returncode == 0
            and os.path.exists(f2)
            and not os.path.exists(f2 + ".gz")
            and open(f2, "rb").read() == sample_text,
            f"rc={u.returncode} err={u.stderr!r}",
        )

        # 04. ultragzip -> ultragzip -d full file roundtrip
        f4 = os.path.join(tmp, "t04.txt")
        open(f4, "wb").write(sample_text)
        u1 = run_cmd([bin_path, f4])
        u2 = run_cmd([bin_path, "-d", f4 + ".gz"])
        check(
            "04_ultragzip_file_roundtrip",
            u1.returncode == 0
            and u2.returncode == 0
            and os.path.exists(f4)
            and not os.path.exists(f4 + ".gz")
            and open(f4, "rb").read() == sample_text,
            f"u1={u1.returncode} u2={u2.returncode}",
        )

        # 05. Levels -1, -6, -9: -9 size <= -1 size on compressible text & /usr/bin/gzip -dc parity
        comp_payload = (
            b"2025-12-18T20:00:00Z INFO worker=3 path=/api/v1/items/12345 status=200 latency_ms=1.23\n"
            b"2025-12-18T20:00:01Z WARN worker=2 path=/api/v1/items/67890 status=404 latency_ms=0.45\n"
            b"2025-12-18T20:00:02Z INFO worker=1 path=/api/v1/users/alice status=200 latency_ms=2.10\n"
        ) * 500
        c1 = run_cmd([bin_path, "-1", "-c"], stdin_bytes=comp_payload)
        c6 = run_cmd([bin_path, "-6", "-c"], stdin_bytes=comp_payload)
        c9 = run_cmd([bin_path, "-9", "-c"], stdin_bytes=comp_payload)
        d1 = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=c1.stdout)
        d6 = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=c6.stdout)
        d9 = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=c9.stdout)
        check(
            "05_levels_1_6_9_size_and_sys_gzip_interop",
            c1.returncode == 0
            and c6.returncode == 0
            and c9.returncode == 0
            and len(c9.stdout) <= len(c1.stdout)
            and len(c9.stdout) < len(comp_payload) // 10
            and d1.stdout == comp_payload
            and d6.stdout == comp_payload
            and d9.stdout == comp_payload,
            f"l1={len(c1.stdout)} l6={len(c6.stdout)} l9={len(c9.stdout)}",
        )

        # 06. Every compression level -1..-9 interop with /usr/bin/gzip
        lvls_ok = True
        lvls_detail = ""
        for lvl in range(1, 10):
            uc = run_cmd([bin_path, f"-{lvl}", "-c"], stdin_bytes=sample_text)
            rd = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=uc.stdout)
            if uc.returncode != 0 or rd.returncode != 0 or rd.stdout != sample_text:
                lvls_ok = False
                lvls_detail = f"lvl={lvl} uc={uc.returncode} rd={rd.returncode}"
                break
        check("06_all_levels_1_through_9_interop", lvls_ok, lvls_detail)

        # 07. --fast and --best long flags
        cfast = run_cmd([bin_path, "--fast", "--stdout"], stdin_bytes=comp_payload)
        cbest = run_cmd([bin_path, "--best", "--stdout"], stdin_bytes=comp_payload)
        check(
            "07_long_fast_and_best_flags",
            cfast.returncode == 0
            and cbest.returncode == 0
            and len(cbest.stdout) <= len(cfast.stdout)
            and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=cfast.stdout).stdout == comp_payload
            and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=cbest.stdout).stdout == comp_payload,
            f"fast={len(cfast.stdout)} best={len(cbest.stdout)}",
        )

        # 08. Empty file roundtrip & bidirectional interop with /usr/bin/gzip
        fe = os.path.join(tmp, "empty.bin")
        open(fe, "wb").write(b"")
        u_ec = run_cmd([bin_path, fe])
        r_ed = run_cmd(["/usr/bin/gzip", "-dc", fe + ".gz"])
        u_ed = run_cmd([bin_path, "-d", fe + ".gz"])
        r_ec = run_cmd(["/usr/bin/gzip", "-c", fe])
        u_ed2 = run_cmd([bin_path, "-dc"], stdin_bytes=r_ec.stdout)
        check(
            "08_empty_file_bidirectional",
            u_ec.returncode == 0
            and r_ed.returncode == 0
            and r_ed.stdout == b""
            and u_ed.returncode == 0
            and open(fe, "rb").read() == b""
            and u_ed2.returncode == 0
            and u_ed2.stdout == b"",
            f"u_ec={u_ec.returncode} r_ed={r_ed.returncode} u_ed={u_ed.returncode}",
        )

        # 09. Empty stdin -> ultragzip -c -> /usr/bin/gzip -dc & reverse
        u_es = run_cmd([bin_path, "-c"], stdin_bytes=b"")
        r_es = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=b"")
        check(
            "09_empty_stdin_bidirectional",
            u_es.returncode == 0
            and len(u_es.stdout) >= 20
            and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_es.stdout).stdout == b""
            and run_cmd([bin_path, "-dc"], stdin_bytes=r_es.stdout).stdout == b"",
            f"u_len={len(u_es.stdout)} r_len={len(r_es.stdout)}",
        )

        # 10. Binary all-256-byte input (0x00..0xFF) bidirectional interop
        u_bc = run_cmd([bin_path, "-c"], stdin_bytes=bin256)
        r_bd = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_bc.stdout)
        r_bc = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=bin256)
        u_bd = run_cmd([bin_path, "-dc"], stdin_bytes=r_bc.stdout)
        check(
            "10_binary_all_256_bytes_bidirectional",
            u_bc.returncode == 0
            and r_bd.stdout == bin256
            and u_bd.returncode == 0
            and u_bd.stdout == bin256,
            f"u_bc={u_bc.returncode} r_bd={len(r_bd.stdout)} u_bd={len(u_bd.stdout)}",
        )

        # 11. Incompressible 256 KiB random bytes bidirectional interop
        rand_bytes = os.urandom(256 * 1024 + 13)
        u_rc = run_cmd([bin_path, "-c"], stdin_bytes=rand_bytes)
        r_rd = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_rc.stdout)
        r_rc = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=rand_bytes)
        u_rd = run_cmd([bin_path, "-dc"], stdin_bytes=r_rc.stdout)
        check(
            "11_incompressible_256k_random_bidirectional",
            u_rc.returncode == 0
            and r_rd.stdout == rand_bytes
            and u_rd.returncode == 0
            and u_rd.stdout == rand_bytes,
            f"u_rc={u_rc.returncode} match1={r_rd.stdout == rand_bytes} match2={u_rd.stdout == rand_bytes}",
        )

        # 12. Large >256 KiB file (mmap file_read path) bidirectional interop
        flarge = os.path.join(tmp, "large300k.txt")
        large_data = (b"ultragzip mmap test line 0123456789 abcdefghijklmnopqrstuvwxyz\n") * 5000
        open(flarge, "wb").write(large_data)
        u_lc = run_cmd([bin_path, "-k", flarge])
        r_ld = run_cmd(["/usr/bin/gzip", "-dc", flarge + ".gz"])
        check(
            "12_large_300k_mmap_file_interop",
            u_lc.returncode == 0
            and os.path.exists(flarge)
            and os.path.exists(flarge + ".gz")
            and r_ld.returncode == 0
            and r_ld.stdout == large_data,
            f"u_lc={u_lc.returncode} r_ld={r_ld.returncode}",
        )

        # 13. Multi-member concatenated gzip streams from /usr/bin/gzip -> ultragzip -dc
        p1, p2, p3 = b"first-member-payload\n" * 50, b"second-member-binary\x00\xff" * 40, b"third-tail!"
        mm_sys = (
            run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=p1).stdout
            + run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=p2).stdout
            + run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=p3).stdout
        )
        u_mm = run_cmd([bin_path, "-dc"], stdin_bytes=mm_sys)
        check(
            "13_multimember_sys_gzip_to_ultragzip",
            u_mm.returncode == 0 and u_mm.stdout == p1 + p2 + p3,
            f"rc={u_mm.returncode} got_len={len(u_mm.stdout)} exp_len={len(p1+p2+p3)}",
        )

        # 14. Multi-member concatenated gzip streams from ultragzip -> /usr/bin/gzip -dc & ultragzip -dc
        mm_ultra = (
            run_cmd([bin_path, "-1c"], stdin_bytes=p1).stdout
            + run_cmd([bin_path, "-6c"], stdin_bytes=b"").stdout
            + run_cmd([bin_path, "-9c"], stdin_bytes=p3).stdout
        )
        r_mmu = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=mm_ultra)
        u_mmu = run_cmd([bin_path, "-dc"], stdin_bytes=mm_ultra)
        check(
            "14_multimember_ultragzip_with_empty_middle",
            r_mmu.returncode == 0
            and r_mmu.stdout == p1 + p3
            and u_mmu.returncode == 0
            and u_mmu.stdout == p1 + p3,
            f"r={r_mmu.returncode} u={u_mmu.returncode}",
        )

        # 15. -c / --stdout on file keeps original and writes gzip to stdout
        f15 = os.path.join(tmp, "t15.txt")
        open(f15, "wb").write(sample_text)
        u = run_cmd([bin_path, "-c", f15])
        check(
            "15_stdout_flag_keeps_original",
            u.returncode == 0
            and os.path.exists(f15)
            and not os.path.exists(f15 + ".gz")
            and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u.stdout).stdout == sample_text,
            f"rc={u.returncode}",
        )

        # 16. Stdin piping with no args & with explicit '-'
        u_noarg = run_cmd([bin_path], stdin_bytes=sample_text)
        u_noarg_d = run_cmd([bin_path, "-d"], stdin_bytes=u_noarg.stdout)
        u_dash = run_cmd([bin_path, "-c", "-"], stdin_bytes=bin256)
        u_dash_d = run_cmd([bin_path, "-dc", "-"], stdin_bytes=u_dash.stdout)
        check(
            "16_stdin_no_args_and_explicit_dash",
            u_noarg.returncode == 0
            and u_noarg_d.returncode == 0
            and u_noarg_d.stdout == sample_text
            and u_dash.returncode == 0
            and u_dash_d.returncode == 0
            and u_dash_d.stdout == bin256,
            f"rcs={(u_noarg.returncode, u_noarg_d.returncode, u_dash.returncode, u_dash_d.returncode)}",
        )

        # 17. -k / --keep on compress AND -dk / --decompress --keep on decompress
        f17 = os.path.join(tmp, "t17.txt")
        open(f17, "wb").write(sample_text)
        uk1 = run_cmd([bin_path, "-k", f17])
        os.remove(f17)
        uk2 = run_cmd([bin_path, "-dk", f17 + ".gz"])
        check(
            "17_keep_compress_and_dk_decompress",
            uk1.returncode == 0
            and uk2.returncode == 0
            and os.path.exists(f17)
            and os.path.exists(f17 + ".gz")
            and open(f17, "rb").read() == sample_text,
            f"uk1={uk1.returncode} uk2={uk2.returncode}",
        )

        # 18. Overwrite protection on compress without -f, and overwrite WITH -f / --force
        f18 = os.path.join(tmp, "t18.txt")
        open(f18, "wb").write(b"new payload data")
        open(f18 + ".gz", "wb").write(b"EXISTING_SENTINEL")
        u_no_f = run_cmd([bin_path, f18])
        sentinel_kept = open(f18 + ".gz", "rb").read() == b"EXISTING_SENTINEL" and os.path.exists(f18)
        u_with_f = run_cmd([bin_path, "-f", f18])
        decompressed = run_cmd(["/usr/bin/gzip", "-dc", f18 + ".gz"]).stdout
        check(
            "18_compress_overwrite_protection_and_force",
            u_no_f.returncode == 1
            and len(u_no_f.stderr) > 0
            and sentinel_kept
            and u_with_f.returncode == 0
            and not os.path.exists(f18)
            and decompressed == b"new payload data",
            f"no_f={u_no_f.returncode} kept={sentinel_kept} with_f={u_with_f.returncode}",
        )

        # 19. Overwrite protection on decompress without -f, and overwrite WITH -df / --force
        f19 = os.path.join(tmp, "t19.txt")
        open(f19, "wb").write(b"ORIGINAL_KEEP")
        open(f19 + ".gz", "wb").write(run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=b"REPLACED_CONTENT").stdout)
        u_d_nof = run_cmd([bin_path, "-d", f19 + ".gz"])
        orig_kept = open(f19, "rb").read() == b"ORIGINAL_KEEP" and os.path.exists(f19 + ".gz")
        u_d_f = run_cmd([bin_path, "-df", f19 + ".gz"])
        check(
            "19_decompress_overwrite_protection_and_force",
            u_d_nof.returncode == 1
            and len(u_d_nof.stderr) > 0
            and orig_kept
            and u_d_f.returncode == 0
            and not os.path.exists(f19 + ".gz")
            and open(f19, "rb").read() == b"REPLACED_CONTENT",
            f"nof={u_d_nof.returncode} kept={orig_kept} f={u_d_f.returncode}",
        )

        # 20. Combined short flags (-9kf, -dkf, -cf)
        f20 = os.path.join(tmp, "t20.txt")
        open(f20, "wb").write(sample_text)
        open(f20 + ".gz", "wb").write(b"stale")
        u_9kf = run_cmd([bin_path, "-9kf", f20])
        open(f20, "wb").write(b"stale_uncomp")
        u_dkf = run_cmd([bin_path, "-dkf", f20 + ".gz"])
        u_cf = run_cmd([bin_path, "-cf", f20])
        check(
            "20_combined_short_flags_9kf_dkf_cf",
            u_9kf.returncode == 0
            and u_dkf.returncode == 0
            and u_cf.returncode == 0
            and os.path.exists(f20)
            and os.path.exists(f20 + ".gz")
            and open(f20, "rb").read() == sample_text
            and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_cf.stdout).stdout == sample_text,
            f"rcs={(u_9kf.returncode, u_dkf.returncode, u_cf.returncode)}",
        )

        # 21. Long flags (--keep --force --decompress --stdout)
        f21 = os.path.join(tmp, "t21.txt")
        open(f21, "wb").write(sample_text)
        u_lc = run_cmd([bin_path, "--keep", "--force", f21])
        u_ld = run_cmd([bin_path, "--decompress", "--stdout", f21 + ".gz"])
        check(
            "21_long_flags_keep_force_decompress_stdout",
            u_lc.returncode == 0
            and u_ld.returncode == 0
            and os.path.exists(f21)
            and os.path.exists(f21 + ".gz")
            and u_ld.stdout == sample_text,
            f"lc={u_lc.returncode} ld={u_ld.returncode}",
        )

        # 22. '--' end-of-options for leading-dash filename
        dash_name = "-dash-file.txt"
        dash_path = os.path.join(tmp, dash_name)
        open(dash_path, "wb").write(b"leading dash payload\n")
        u_dd1 = run_cmd([bin_path, "--", dash_name], cwd=tmp)
        u_dd2 = run_cmd([bin_path, "-d", "--", dash_name + ".gz"], cwd=tmp)
        check(
            "22_double_dash_leading_hyphen_filename",
            u_dd1.returncode == 0
            and u_dd2.returncode == 0
            and os.path.exists(dash_path)
            and open(dash_path, "rb").read() == b"leading dash payload\n",
            f"dd1={u_dd1.returncode} dd2={u_dd2.returncode}",
        )

        # 23. -t / --test pass on ultragzip, /usr/bin/gzip, multi-member, and stdin
        f23 = os.path.join(tmp, "t23.gz")
        open(f23, "wb").write(mm_sys)
        ut1 = run_cmd([bin_path, "-t", f23])
        ut2 = run_cmd([bin_path, "--test"], stdin_bytes=mm_ultra)
        ut3 = run_cmd([bin_path, "-td", f23])
        check(
            "23_test_mode_pass_file_multimember_stdin",
            ut1.returncode == 0
            and ut1.stdout == b""
            and os.path.exists(f23)
            and ut2.returncode == 0
            and ut2.stdout == b""
            and ut3.returncode == 0
            and ut3.stdout == b"",
            f"rcs={(ut1.returncode, ut2.returncode, ut3.returncode)}",
        )

        # 24. -t / --test failure on garbage, empty, truncated, flipped payload, flipped CRC32
        valid_gz = run_cmd([bin_path, "-c"], stdin_bytes=sample_text).stdout
        trunc_gz = valid_gz[:-4]
        flip_payload = bytearray(valid_gz)
        flip_payload[len(flip_payload) // 2] ^= 0xFF
        flip_crc = bytearray(valid_gz)
        flip_crc[-6] ^= 0x01
        bad_cases = [
            ("garbage", b"definitely not gzip data!"),
            ("empty", b""),
            ("truncated", trunc_gz),
            ("flip_payload", bytes(flip_payload)),
            ("flip_crc", bytes(flip_crc)),
        ]
        bad_ok = True
        bad_detail = ""
        for label, payload in bad_cases:
            res = run_cmd([bin_path, "-t"], stdin_bytes=payload)
            if res.returncode == 0 or len(res.stderr) == 0:
                bad_ok = False
                bad_detail = f"{label}: rc={res.returncode} stderr={res.stderr!r}"
                break
        check("24_test_mode_rejects_all_corrupt_and_truncated", bad_ok, bad_detail)

        # 25. -d on corrupt .gz file exits non-zero and does NOT delete the .gz file
        f25 = os.path.join(tmp, "corrupt25.gz")
        open(f25, "wb").write(trunc_gz)
        u25 = run_cmd([bin_path, "-d", f25])
        check(
            "25_decompress_corrupt_preserves_input_and_fails",
            u25.returncode == 1
            and len(u25.stderr) > 0
            and os.path.exists(f25)
            and not os.path.exists(os.path.join(tmp, "corrupt25")),
            f"rc={u25.returncode} exists={os.path.exists(f25)}",
        )

        # 26. -l / --list single file: exact compressed size, uncompressed size, ratio, stripped name
        f26 = os.path.join(tmp, "list_one.txt")
        open(f26, "wb").write(sample_text)
        run_cmd([bin_path, "-k", f26])
        comp_sz = os.path.getsize(f26 + ".gz")
        ul1 = run_cmd([bin_path, "-l", f26 + ".gz"])
        lines = ul1.stdout.decode().splitlines()
        row_parts = lines[1].split() if len(lines) >= 2 else []
        check(
            "26_list_single_file_table",
            ul1.returncode == 0
            and len(lines) == 2
            and "compressed" in lines[0]
            and "uncompressed" in lines[0]
            and "ratio" in lines[0]
            and len(row_parts) == 4
            and int(row_parts[0]) == comp_sz
            and int(row_parts[1]) == len(sample_text)
            and row_parts[2].endswith("%")
            and row_parts[3] == f26,
            f"lines={lines!r}",
        )

        # 27. -l / --list multi-file + (totals) row + multi-member accuracy + stdin
        f27a = os.path.join(tmp, "list_a.txt.gz")
        f27b = os.path.join(tmp, "list_b.txt.gz")
        open(f27a, "wb").write(mm_sys)
        open(f27b, "wb").write(valid_gz)
        ul2 = run_cmd([bin_path, "--list", f27a, f27b])
        lines2 = ul2.stdout.decode().splitlines()
        tot_parts = lines2[3].split() if len(lines2) >= 4 else []
        ul_stdin = run_cmd([bin_path, "-l"], stdin_bytes=valid_gz)
        stdin_parts = ul_stdin.stdout.decode().splitlines()[1].split() if ul_stdin.returncode == 0 else []
        exp_comp_tot = len(mm_sys) + len(valid_gz)
        exp_uncomp_tot = len(p1 + p2 + p3) + len(sample_text)
        check(
            "27_list_multifile_totals_multimember_and_stdin",
            ul2.returncode == 0
            and len(lines2) == 4
            and int(lines2[1].split()[1]) == len(p1 + p2 + p3)
            and int(tot_parts[0]) == exp_comp_tot
            and int(tot_parts[1]) == exp_uncomp_tot
            and tot_parts[3] == "(totals)"
            and ul_stdin.returncode == 0
            and int(stdin_parts[1]) == len(sample_text)
            and stdin_parts[3] == "stdout",
            f"lines2={lines2!r} stdin={stdin_parts!r}",
        )

        # 28. Multi-file batch compress, test, and decompress
        batch_files = []
        batch_data = []
        for idx in range(5):
            bp = os.path.join(tmp, f"batch_{idx}.dat")
            bd = f"batch-file-{idx}:".encode() * (100 * (idx + 1))
            open(bp, "wb").write(bd)
            batch_files.append(bp)
            batch_data.append(bd)
        ub_c = run_cmd([bin_path] + batch_files)
        gz_files = [p + ".gz" for p in batch_files]
        ub_t = run_cmd([bin_path, "-t"] + gz_files)
        ub_d = run_cmd([bin_path, "-d"] + gz_files)
        batch_ok = (
            ub_c.returncode == 0
            and ub_t.returncode == 0
            and ub_d.returncode == 0
            and all(os.path.exists(p) and not os.path.exists(p + ".gz") for p in batch_files)
            and all(open(p, "rb").read() == d for p, d in zip(batch_files, batch_data))
        )
        check("28_multifile_batch_compress_test_decompress", batch_ok, f"rcs={(ub_c.returncode, ub_t.returncode, ub_d.returncode)}")

        # 29. Missing file error + batch continues processing remaining valid files
        f29 = os.path.join(tmp, "valid29.txt")
        open(f29, "wb").write(b"still compressed!")
        missing = os.path.join(tmp, "does_not_exist.txt")
        u29 = run_cmd([bin_path, missing, f29])
        check(
            "29_missing_file_error_and_batch_continuation",
            u29.returncode == 1
            and len(u29.stderr) > 0
            and os.path.exists(f29 + ".gz")
            and run_cmd(["/usr/bin/gzip", "-dc", f29 + ".gz"]).stdout == b"still compressed!",
            f"rc={u29.returncode} stderr={u29.stderr!r}",
        )

        # 30. Directory operand error, unknown suffix on -d, and unknown CLI flag
        sub_dir = os.path.join(tmp, "adir")
        os.mkdir(sub_dir)
        f_nosuf = os.path.join(tmp, "plain_no_suffix.txt")
        open(f_nosuf, "wb").write(valid_gz)
        u_dir = run_cmd([bin_path, sub_dir])
        u_suf = run_cmd([bin_path, "-d", f_nosuf])
        u_badopt = run_cmd([bin_path, "-Z"])
        u_badlong = run_cmd([bin_path, "--bogus-flag"])
        check(
            "30_error_handling_dir_unknown_suffix_bad_flags",
            u_dir.returncode == 1
            and len(u_dir.stderr) > 0
            and u_suf.returncode == 1
            and len(u_suf.stderr) > 0
            and os.path.exists(f_nosuf)
            and u_badopt.returncode == 1
            and u_badlong.returncode == 1,
            f"rcs={(u_dir.returncode, u_suf.returncode, u_badopt.returncode, u_badlong.returncode)}",
        )

        # 31. Bonus --zlib (RFC 1950 mode 1) bidirectional interop vs Python zlib
        u_zc = run_cmd([bin_path, "--zlib", "-c"], stdin_bytes=sample_text)
        py_zd = zlib.decompress(u_zc.stdout)
        py_zc = zlib.compress(bin256, level=9)
        u_zd = run_cmd([bin_path, "--zlib", "-dc"], stdin_bytes=py_zc)
        u_zt = run_cmd([bin_path, "--zlib", "-t"], stdin_bytes=py_zc)
        u_zt_bad = run_cmd([bin_path, "--zlib", "-t"], stdin_bytes=valid_gz)
        check(
            "31_bonus_zlib_rfc1950_interop_vs_python_zlib",
            u_zc.returncode == 0
            and py_zd == sample_text
            and u_zd.returncode == 0
            and u_zd.stdout == bin256
            and u_zt.returncode == 0
            and u_zt_bad.returncode == 1,
            f"zc={u_zc.returncode} zd={u_zd.returncode} zt={u_zt.returncode} bad={u_zt_bad.returncode}",
        )

        # 32. Bonus --zlib file mode (.zlib suffix create & strip)
        f32 = os.path.join(tmp, "t32.bin")
        open(f32, "wb").write(bin256)
        u_zf1 = run_cmd([bin_path, "--zlib", f32])
        u_zf2 = run_cmd([bin_path, "--zlib", "-d", f32 + ".zlib"])
        check(
            "32_bonus_zlib_file_mode",
            u_zf1.returncode == 0
            and u_zf2.returncode == 0
            and os.path.exists(f32)
            and not os.path.exists(f32 + ".zlib")
            and open(f32, "rb").read() == bin256,
            f"f1={u_zf1.returncode} f2={u_zf2.returncode}",
        )

        # 33. Bonus --raw (RFC 1951 mode 0) bidirectional interop vs Python raw DEFLATE
        u_rawc = run_cmd([bin_path, "--raw", "-9", "-c"], stdin_bytes=sample_text)
        py_rawd = zlib.decompress(u_rawc.stdout, -15)
        co = zlib.compressobj(level=6, method=zlib.DEFLATED, wbits=-15)
        py_rawc = co.compress(bin256) + co.flush()
        u_rawd = run_cmd([bin_path, "--raw", "-dc"], stdin_bytes=py_rawc)
        u_rawt = run_cmd([bin_path, "--raw", "-t"], stdin_bytes=py_rawc)
        u_rawt_bad = run_cmd([bin_path, "--raw", "-t"], stdin_bytes=valid_gz)
        check(
            "33_bonus_raw_deflate_rfc1951_interop",
            u_rawc.returncode == 0
            and py_rawd == sample_text
            and u_rawd.returncode == 0
            and u_rawd.stdout == bin256
            and u_rawt.returncode == 0
            and u_rawt_bad.returncode == 1,
            f"rc={u_rawc.returncode} rd={u_rawd.returncode} rt={u_rawt.returncode} bad={u_rawt_bad.returncode}",
        )

        # 34. Bonus --raw file mode (.deflate suffix create & strip)
        f34 = os.path.join(tmp, "t34.bin")
        open(f34, "wb").write(sample_text)
        u_rf1 = run_cmd([bin_path, "--raw", f34])
        u_rf2 = run_cmd([bin_path, "--raw", "-d", f34 + ".deflate"])
        check(
            "34_bonus_raw_file_mode",
            u_rf1.returncode == 0
            and u_rf2.returncode == 0
            and os.path.exists(f34)
            and not os.path.exists(f34 + ".deflate")
            and open(f34, "rb").read() == sample_text,
            f"f1={u_rf1.returncode} f2={u_rf2.returncode}",
        )

        # 35. Exact gzip header magic (0x1F 0x8B 0x08) & trailer ISIZE parity
        u_h = run_cmd([bin_path, "-c"], stdin_bytes=sample_text).stdout
        isize = int.from_bytes(u_h[-4:], "little")
        crc32_trailer = int.from_bytes(u_h[-8:-4], "little")
        exp_crc = zlib.crc32(sample_text) & 0xFFFFFFFF
        check(
            "35_rfc1952_header_magic_crc32_and_isize",
            u_h[:3] == b"\x1f\x8b\x08"
            and isize == (len(sample_text) & 0xFFFFFFFF)
            and crc32_trailer == exp_crc,
            f"magic={u_h[:3]!r} isize={isize}/{len(sample_text)} crc={crc32_trailer:#x}/{exp_crc:#x}",
        )

        print(f"\nDifferential summary: {passed}/{passed + failed} passed")
        if failed > 0:
            sys.exit(1)

        # =====================================================================
        # Head-to-head 50 MiB compressible text benchmark vs /usr/bin/gzip
        # =====================================================================
        print("\n=== 50 MiB Compressible Text Benchmark: ultragzip vs /usr/bin/gzip ===")
        target_bytes = 50 * 1024 * 1024
        # Realistic varied structured log corpus (compressible ~8-10x, non-trivial LZ77/Huffman)
        lines_chunk = bytearray()
        endpoints = ["/api/v1/orders", "/api/v1/users", "/api/v1/search", "/healthz", "/metrics", "/api/v2/events"]
        levels = ["INFO", "WARN", "DEBUG", "ERROR"]
        regions = ["us-east-1", "us-west-2", "eu-central-1", "ap-northeast-1"]
        for i in range(4096):
            ep = endpoints[i % len(endpoints)]
            lv = levels[(i * 7) % len(levels)]
            rg = regions[(i * 3) % len(regions)]
            req_id = (i * 2654435761) & 0xFFFFFFFF
            lat = ((i * 37) % 997) / 10.0
            status = 200 if (i % 19) else (404 if (i % 3) else 503)
            line = (
                f"2025-12-18T20:{(i//60)%60:02d}:{i%60:02d}.{i%1000:03d}Z "
                f"{lv} region={rg} req={req_id:08x} method=GET path={ep}/{i%512} "
                f"status={status} bytes={128 + (i*53)%8192} latency_ms={lat:.1f}\n"
            ).encode()
            lines_chunk.extend(line)
        reps = (target_bytes // len(lines_chunk)) + 1
        bench_raw = bytes(lines_chunk * reps)[:target_bytes]
        bench_sha256 = hashlib.sha256(bench_raw).hexdigest()

        raw_path = os.path.join(tmp, "bench50m.log")
        open(raw_path, "wb").write(bench_raw)

        gz6_path = os.path.join(tmp, "bench50m.log.gz")
        with open(gz6_path, "wb") as f_out:
            subprocess.run(["/usr/bin/gzip", "-6", "-c", raw_path], stdout=f_out, check=True)
        gz6_size = os.path.getsize(gz6_path)

        # Verify exact SHA-256 roundtrip parity for -1, -6, and -d BEFORE timing
        for lvl_flag in ("-1", "-6"):
            u_c = run_cmd([bin_path, lvl_flag, "-c", raw_path])
            assert u_c.returncode == 0, f"ultragzip {lvl_flag} failed"
            r_d = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_c.stdout)
            assert r_d.returncode == 0 and hashlib.sha256(r_d.stdout).hexdigest() == bench_sha256, (
                f"SHA-256 mismatch on ultragzip {lvl_flag} -> /usr/bin/gzip -dc!"
            )
        u_d = run_cmd([bin_path, "-d", "-c", gz6_path])
        assert u_d.returncode == 0 and hashlib.sha256(u_d.stdout).hexdigest() == bench_sha256, (
            "SHA-256 mismatch on /usr/bin/gzip -6 -> ultragzip -dc!"
        )
        print(f"Input: 50.0 MiB ({target_bytes:,} B), SHA-256={bench_sha256[:16]}..., gzip -6 size={gz6_size:,} B ({100.0*(1-gz6_size/target_bytes):.1f}% reduction)")
        print("SHA-256 roundtrip parity verified: ultragzip -1/-6 -> /usr/bin/gzip -dc AND /usr/bin/gzip -6 -> ultragzip -dc = EXACT MATCH")

        def bench_cmd(cmd, runs=5):
            # 1 warmup + `runs` measured, writing stdout to /dev/null so pipe buffering doesn't skew I/O
            with open(os.devnull, "wb") as devnull:
                subprocess.run(cmd, stdout=devnull, stderr=subprocess.PIPE, check=True)
                times = []
                for _ in range(runs):
                    t0 = time.perf_counter()
                    subprocess.run(cmd, stdout=devnull, stderr=subprocess.PIPE, check=True)
                    times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        mib = target_bytes / (1024.0 * 1024.0)
        benchmarks = [
            ("Compress -1 (-c)", [bin_path, "-1", "-c", raw_path], ["/usr/bin/gzip", "-1", "-c", raw_path]),
            ("Compress -6 (-c)", [bin_path, "-6", "-c", raw_path], ["/usr/bin/gzip", "-6", "-c", raw_path]),
            ("Decompress -d (-c)", [bin_path, "-d", "-c", gz6_path], ["/usr/bin/gzip", "-d", "-c", gz6_path]),
        ]
        print(f"\n{'Benchmark':<20} {'ultragzip':>12} {'MiB/s':>10} {'/usr/bin/gzip':>14} {'MiB/s':>10} {'Speedup':>9}")
        print("-" * 79)
        for label, u_cmd, g_cmd in benchmarks:
            u_ms = bench_cmd(u_cmd)
            g_ms = bench_cmd(g_cmd)
            u_mibs = mib / (u_ms / 1000.0)
            g_mibs = mib / (g_ms / 1000.0)
            speedup = g_ms / u_ms
            print(f"{label:<20} {u_ms:>9.2f} ms {u_mibs:>9.1f} {g_ms:>11.2f} ms {g_mibs:>9.1f} {speedup:>8.2f}x")

    print(f"\nALL {passed}/{passed} TESTS PASSED!")


if __name__ == "__main__":
    main()
