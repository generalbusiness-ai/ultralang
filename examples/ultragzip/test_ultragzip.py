#!/usr/bin/env python3
"""140+ case bidirectional differential & RFC 1952 torture suite vs macOS /usr/bin/gzip
+ 50 MiB compressible text & 50 MiB mixed data 5-run median benchmarks for examples/ultragzip."""

import os
import stat
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import zlib


def run_cmd(cmd, stdin_bytes=None, cwd=None, env=None):
    return subprocess.run(
        cmd,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=cwd,
        env=env,
        check=False,
    )


def make_rfc1952(
    payload,
    flg=0,
    mtime=0,
    xfl=0,
    os_byte=3,
    extra=b"",
    fname=b"",
    fcomment=b"",
    bad_fhcrc=False,
    cm=8,
    bad_crc=False,
    bad_isize=None,
):
    hdr = bytearray([0x1F, 0x8B, cm, flg])
    hdr += struct.pack("<I", mtime & 0xFFFFFFFF)
    hdr += bytes([xfl & 0xFF, os_byte & 0xFF])
    if flg & 0x04:
        hdr += struct.pack("<H", len(extra)) + extra
    if flg & 0x08:
        hdr += fname + b"\x00"
    if flg & 0x10:
        hdr += fcomment + b"\x00"
    if flg & 0x02:
        c16 = zlib.crc32(bytes(hdr)) & 0xFFFF
        if bad_fhcrc:
            c16 ^= 0x0001
        hdr += struct.pack("<H", c16)
    comp = zlib.compressobj(6, zlib.DEFLATED, -15)
    body = comp.compress(payload) + comp.flush()
    crc = zlib.crc32(payload) & 0xFFFFFFFF
    if bad_crc:
        crc ^= 0x00000001
    isize = (len(payload) if bad_isize is None else bad_isize) & 0xFFFFFFFF
    trl = struct.pack("<II", crc, isize)
    return bytes(hdr) + body + trl


def main():
    if len(sys.argv) < 2:
        print(f"usage: {sys.argv[0]} <path-to-ultragzip-bin> [--no-bench]", file=sys.stderr)
        sys.exit(2)

    bin_path = os.path.abspath(sys.argv[1])
    run_bench = "--no-bench" not in sys.argv[2:]
    if not os.path.isfile(bin_path):
        print(f"error: binary not found: {bin_path}", file=sys.stderr)
        sys.exit(2)

    passed = 0
    failed = 0

    def check(name, cond, detail=""):
        nonlocal passed, failed
        if cond:
            passed += 1
        else:
            failed += 1
            print(f"  [FAIL] {name}: {detail}")

    print("=== examples/ultragzip differential & RFC 1952 torture suite ===")

    # Clean environment without stray GZIP var
    clean_env = dict(os.environ)
    clean_env.pop("GZIP", None)

    with tempfile.TemporaryDirectory(prefix="ultragzip_torture_") as tmp:
        sample_text = (
            b"The quick brown fox jumps over the lazy dog.\n"
            b"UltraLang v0.43 pure zero-extern RFC 1952 macOS gzip drop-in!\n"
        ) * 200
        bin256 = bytes(range(256)) * 64 + b"\x00\xff\x7f\x80tail"
        comp_payload = (
            b"2026-12-19T00:00:00Z INFO worker=3 path=/api/v1/items/12345 status=200 latency_ms=1.23\n"
            b"2026-12-19T00:00:01Z WARN worker=2 path=/api/v1/items/67890 status=404 latency_ms=0.45\n"
            b"2026-12-19T00:00:02Z INFO worker=1 path=/api/v1/users/alice status=200 latency_ms=2.10\n"
        ) * 500

        # =====================================================================
        # SECTION 1: Bidirectional Interop, Data Shapes & Compression Levels (22)
        # =====================================================================
        # 1. File compress -> /usr/bin/gzip -dc
        f1 = os.path.join(tmp, "s01.txt")
        open(f1, "wb").write(sample_text)
        u = run_cmd([bin_path, f1], env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-dc", f1 + ".gz"], env=clean_env)
        check("001_ultra_file_to_sys_dc", u.returncode == 0 and not os.path.exists(f1) and os.path.exists(f1 + ".gz") and r.returncode == 0 and r.stdout == sample_text)

        # 2. /usr/bin/gzip -> ultragzip -dc
        f2 = os.path.join(tmp, "s02.txt")
        open(f2, "wb").write(sample_text)
        run_cmd(["/usr/bin/gzip", f2], env=clean_env)
        u = run_cmd([bin_path, "-dc", f2 + ".gz"], env=clean_env)
        check("002_sys_file_to_ultra_dc", u.returncode == 0 and u.stdout == sample_text and os.path.exists(f2 + ".gz"))

        # 3. /usr/bin/gzip -> ultragzip -d file mode
        u = run_cmd([bin_path, "-d", f2 + ".gz"], env=clean_env)
        check("003_sys_file_to_ultra_d", u.returncode == 0 and os.path.exists(f2) and not os.path.exists(f2 + ".gz") and open(f2, "rb").read() == sample_text)

        # 4. ultragzip -> ultragzip -d roundtrip
        f4 = os.path.join(tmp, "s04.txt")
        open(f4, "wb").write(sample_text)
        u1 = run_cmd([bin_path, f4], env=clean_env)
        u2 = run_cmd([bin_path, "-d", f4 + ".gz"], env=clean_env)
        check("004_ultra_roundtrip", u1.returncode == 0 and u2.returncode == 0 and open(f4, "rb").read() == sample_text)

        # 5-13. Every compression level -1 through -9 bidirectional + XFL & OS verification
        for lvl in range(1, 10):
            uc = run_cmd([bin_path, f"-{lvl}", "-c"], stdin_bytes=comp_payload, env=clean_env)
            rd = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=uc.stdout, env=clean_env)
            rc = run_cmd(["/usr/bin/gzip", f"-{lvl}", "-c"], stdin_bytes=comp_payload, env=clean_env)
            ud = run_cmd([bin_path, "-dc"], stdin_bytes=rc.stdout, env=clean_env)
            expected_xfl = 4 if lvl == 1 else (2 if lvl == 9 else 0)
            hdr_ok = len(uc.stdout) >= 18 and uc.stdout[0:3] == b"\x1f\x8b\x08" and uc.stdout[8] == expected_xfl and uc.stdout[9] == 3
            check(f"00{4+lvl}_level_{lvl}_interop_xfl", uc.returncode == 0 and rd.returncode == 0 and rd.stdout == comp_payload and ud.returncode == 0 and ud.stdout == comp_payload and hdr_ok, f"lvl={lvl} xfl={uc.stdout[8] if len(uc.stdout)>8 else None}")

        # 14. --fast and --best size ordering & XFL
        cfast = run_cmd([bin_path, "--fast", "--stdout"], stdin_bytes=comp_payload, env=clean_env)
        cbest = run_cmd([bin_path, "--best", "--stdout"], stdin_bytes=comp_payload, env=clean_env)
        check("014_fast_best_ordering", cfast.returncode == 0 and cbest.returncode == 0 and len(cbest.stdout) <= len(cfast.stdout) and cfast.stdout[8] == 4 and cbest.stdout[8] == 2 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=cbest.stdout).stdout == comp_payload)

        # 15. Empty file (0 bytes) bidirectional
        fe = os.path.join(tmp, "empty.bin")
        open(fe, "wb").write(b"")
        u_ec = run_cmd([bin_path, "-k", fe], env=clean_env)
        r_ed = run_cmd(["/usr/bin/gzip", "-dc", fe + ".gz"], env=clean_env)
        r_ec = run_cmd(["/usr/bin/gzip", "-c", fe], env=clean_env)
        u_ed = run_cmd([bin_path, "-dc"], stdin_bytes=r_ec.stdout, env=clean_env)
        check("015_empty_file_bidir", u_ec.returncode == 0 and r_ed.returncode == 0 and r_ed.stdout == b"" and u_ed.returncode == 0 and u_ed.stdout == b"")

        # 16. Empty stdin bidirectional
        u_es = run_cmd([bin_path, "-c"], stdin_bytes=b"", env=clean_env)
        r_es = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=b"", env=clean_env)
        check("016_empty_stdin_bidir", u_es.returncode == 0 and len(u_es.stdout) == 20 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_es.stdout).stdout == b"" and run_cmd([bin_path, "-dc"], stdin_bytes=r_es.stdout).stdout == b"")

        # 17. 1-byte inputs (\x00, \xff, A) bidirectional
        one_ok = True
        for b1 in [b"\x00", b"\xff", b"A"]:
            uc = run_cmd([bin_path, "-c"], stdin_bytes=b1, env=clean_env)
            rd = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=uc.stdout, env=clean_env)
            rc = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=b1, env=clean_env)
            ud = run_cmd([bin_path, "-dc"], stdin_bytes=rc.stdout, env=clean_env)
            if rd.stdout != b1 or ud.stdout != b1:
                one_ok = False
        check("017_single_byte_bidir", one_ok)

        # 18. Binary 0..255 all byte values bidirectional
        u_bc = run_cmd([bin_path, "-c"], stdin_bytes=bin256, env=clean_env)
        r_bc = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=bin256, env=clean_env)
        check("018_binary_0_255_bidir", run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_bc.stdout).stdout == bin256 and run_cmd([bin_path, "-dc"], stdin_bytes=r_bc.stdout).stdout == bin256)

        # 19. Incompressible 256 KiB random bidirectional
        rand256k = os.urandom(256 * 1024)
        u_rc = run_cmd([bin_path, "-c"], stdin_bytes=rand256k, env=clean_env)
        r_rc = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=rand256k, env=clean_env)
        check("019_incompressible_256k_bidir", u_rc.returncode == 0 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_rc.stdout).stdout == rand256k and run_cmd([bin_path, "-dc"], stdin_bytes=r_rc.stdout).stdout == rand256k)

        # 20. Highly compressible 512 KiB zeros bidirectional
        zeros = b"\x00" * (512 * 1024)
        u_zc = run_cmd([bin_path, "-c"], stdin_bytes=zeros, env=clean_env)
        check("020_highly_compressible_512k_zeros", u_zc.returncode == 0 and len(u_zc.stdout) < 2048 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_zc.stdout).stdout == zeros)

        # 21. Multi-MB (2 MiB) mixed file bidirectional
        big2m = (sample_text[:32768] + os.urandom(32768)) * 32
        fbig = os.path.join(tmp, "big2m.bin")
        open(fbig, "wb").write(big2m)
        u_big = run_cmd([bin_path, "-k", fbig], env=clean_env)
        r_big = run_cmd(["/usr/bin/gzip", "-dc", fbig + ".gz"], env=clean_env)
        check("021_multi_mb_2m_ultra_to_sys", u_big.returncode == 0 and r_big.returncode == 0 and r_big.stdout == big2m)

        # 22. Multi-MB (2 MiB) /usr/bin/gzip -> ultragzip -d
        fbig2 = os.path.join(tmp, "big2m_sys.bin")
        open(fbig2, "wb").write(big2m)
        run_cmd(["/usr/bin/gzip", fbig2], env=clean_env)
        u_big2 = run_cmd([bin_path, "-d", fbig2 + ".gz"], env=clean_env)
        check("022_multi_mb_2m_sys_to_ultra", u_big2.returncode == 0 and open(fbig2, "rb").read() == big2m)

        # =====================================================================
        # SECTION 2: Concatenated Multi-Member RFC 1952 Streams (14)
        # =====================================================================
        m1 = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=b"alpha-111\n" * 30).stdout
        m2 = run_cmd([bin_path, "-c"], stdin_bytes=b"beta-222\n" * 40, env=clean_env).stdout
        m3 = run_cmd(["/usr/bin/gzip", "-c"], stdin_bytes=b"gamma-333\n" * 50).stdout
        m_empty = run_cmd([bin_path, "-c"], stdin_bytes=b"", env=clean_env).stdout
        m4 = make_rfc1952(b"delta-444", flg=0x04 | 0x08 | 0x10 | 0x02, extra=b"EX", fname=b"d.txt", fcomment=b"cmt")
        m5 = make_rfc1952(b"eps-555", flg=0x01 | 0x02)

        # 23. 2-member stream -dc
        cat2 = m1 + m2
        u = run_cmd([bin_path, "-dc"], stdin_bytes=cat2, env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=cat2, env=clean_env)
        check("023_multimember_2_dc", u.returncode == 0 and u.stdout == r.stdout == (b"alpha-111\n" * 30 + b"beta-222\n" * 40))

        # 24. 3-member stream -dc
        cat3 = m1 + m2 + m3
        u = run_cmd([bin_path, "-dc"], stdin_bytes=cat3, env=clean_env)
        check("024_multimember_3_dc", u.returncode == 0 and u.stdout == (b"alpha-111\n" * 30 + b"beta-222\n" * 40 + b"gamma-333\n" * 50))

        # 25. 5-member mixed (sys + ultra + empty + crafted FEXTRA/FNAME/FCOMMENT/FHCRC + FTEXT/FHCRC)
        cat5 = m1 + m_empty + m2 + m4 + m5
        exp5 = b"alpha-111\n" * 30 + b"beta-222\n" * 40 + b"delta-444" + b"eps-555"
        u = run_cmd([bin_path, "-dc"], stdin_bytes=cat5, env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=cat5, env=clean_env)
        check("025_multimember_5_mixed_flags_dc", u.returncode == 0 and u.stdout == exp5 and r.stdout == exp5)

        # 26. Multi-member with leading empty member
        u = run_cmd([bin_path, "-dc"], stdin_bytes=m_empty + m1, env=clean_env)
        check("026_multimember_leading_empty", u.returncode == 0 and u.stdout == b"alpha-111\n" * 30)

        # 27. Multi-member with trailing empty member
        u = run_cmd([bin_path, "-dc"], stdin_bytes=m1 + m_empty, env=clean_env)
        check("027_multimember_trailing_empty", u.returncode == 0 and u.stdout == b"alpha-111\n" * 30)

        # 28. Multi-member all-empty (3 empty members)
        u = run_cmd([bin_path, "-dc"], stdin_bytes=m_empty * 3, env=clean_env)
        check("028_multimember_all_empty_3", u.returncode == 0 and u.stdout == b"")

        # 29. Multi-member file -d replacement
        fm5 = os.path.join(tmp, "five.dat.gz")
        open(fm5, "wb").write(cat5)
        u = run_cmd([bin_path, "-dk", fm5], env=clean_env)
        check("029_multimember_5_file_dk", u.returncode == 0 and open(os.path.join(tmp, "five.dat"), "rb").read() == exp5)

        # 30. Multi-member -t test passes
        u = run_cmd([bin_path, "-t", fm5], env=clean_env)
        check("030_multimember_5_test_ok", u.returncode == 0 and u.stdout == b"" and u.stderr == b"")

        # 31. Multi-member -l sums uncompressed size across ALL 5 members!
        u = run_cmd([bin_path, "-l", fm5], env=clean_env)
        lines = u.stdout.decode().splitlines()
        cols = lines[1].split() if len(lines) >= 2 else []
        check("031_multimember_5_list_sums_uncomp", u.returncode == 0 and len(cols) == 4 and int(cols[0]) == len(cat5) and int(cols[1]) == len(exp5), f"lines={lines}")

        # 32. Multi-member -lv displays summed uncompressed size and valid header
        u = run_cmd([bin_path, "-lv", fm5], env=clean_env)
        lines = u.stdout.decode().splitlines()
        check("032_multimember_5_list_verbose", u.returncode == 0 and len(lines) == 2 and lines[0].startswith("method  crc") and str(len(exp5)) in lines[1], f"lines={lines}")

        # 33. Multi-member created by `ultragzip -c f1 f2 f3` -> `/usr/bin/gzip -dc`
        mf1, mf2, mf3 = os.path.join(tmp, "mc1.txt"), os.path.join(tmp, "mc2.txt"), os.path.join(tmp, "mc3.txt")
        open(mf1, "wb").write(b"ONE")
        open(mf2, "wb").write(b"TWO")
        open(mf3, "wb").write(b"THREE")
        u = run_cmd([bin_path, "-c", mf1, mf2, mf3], env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u.stdout, env=clean_env)
        check("033_ultra_c_multifile_to_sys_dc", u.returncode == 0 and r.returncode == 0 and r.stdout == b"ONETWOTHREE")

        # 34. Multi-member with 2nd member bad CRC32 rejected by -dc & -t
        bad_m2_crc = m1 + make_rfc1952(b"second", bad_crc=True)
        u1 = run_cmd([bin_path, "-dc"], stdin_bytes=bad_m2_crc, env=clean_env)
        u2 = run_cmd([bin_path, "-t"], stdin_bytes=bad_m2_crc, env=clean_env)
        check("034_multimember_bad_m2_crc_rejected", u1.returncode == 1 and u2.returncode == 1)

        # 35. Multi-member with 2nd member bad ISIZE rejected
        bad_m2_sz = m1 + make_rfc1952(b"second", bad_isize=999)
        u1 = run_cmd([bin_path, "-dc"], stdin_bytes=bad_m2_sz, env=clean_env)
        u2 = run_cmd([bin_path, "-t"], stdin_bytes=bad_m2_sz, env=clean_env)
        check("035_multimember_bad_m2_isize_rejected", u1.returncode == 1 and u2.returncode == 1)

        # 36. Multi-member with 2nd member bad FHCRC rejected
        bad_m2_hcrc = m1 + make_rfc1952(b"second", flg=0x02, bad_fhcrc=True)
        u = run_cmd([bin_path, "-t"], stdin_bytes=bad_m2_hcrc, env=clean_env)
        check("036_multimember_bad_m2_fhcrc_rejected", u.returncode == 1)

        # =====================================================================
        # SECTION 3: Crafted RFC 1952 Header Flags & Metadata (18)
        # =====================================================================
        # 37. FTEXT (0x01)
        b_ftext = make_rfc1952(b"ascii text\n", flg=0x01)
        u = run_cmd([bin_path, "-dc"], stdin_bytes=b_ftext, env=clean_env)
        check("037_rfc1952_ftext", u.returncode == 0 and u.stdout == b"ascii text\n")

        # 38. FHCRC (0x02) valid bare header
        b_fhcrc = make_rfc1952(b"fhcrc ok", flg=0x02)
        u = run_cmd([bin_path, "-dc"], stdin_bytes=b_fhcrc, env=clean_env)
        check("038_rfc1952_fhcrc_valid", u.returncode == 0 and u.stdout == b"fhcrc ok")

        # 39. FHCRC (0x02) corrupt CRC16 -> REJECTED!
        b_fhcrc_bad = make_rfc1952(b"fhcrc bad", flg=0x02, bad_fhcrc=True)
        u1 = run_cmd([bin_path, "-dc"], stdin_bytes=b_fhcrc_bad, env=clean_env)
        u2 = run_cmd([bin_path, "-t"], stdin_bytes=b_fhcrc_bad, env=clean_env)
        check("039_rfc1952_fhcrc_corrupt_rejected", u1.returncode == 1 and u2.returncode == 1 and b"CRC16" in u1.stderr)

        # 40. FEXTRA (0x04) empty (XLEN=0)
        b_ex0 = make_rfc1952(b"extra0", flg=0x04, extra=b"")
        check("040_rfc1952_fextra_empty", run_cmd([bin_path, "-dc"], stdin_bytes=b_ex0, env=clean_env).stdout == b"extra0")

        # 41. FEXTRA (0x04) non-empty + large (4096B)
        b_ex4k = make_rfc1952(b"extra4k", flg=0x04, extra=b"AB\x00\x01" * 1024)
        u = run_cmd([bin_path, "-dc"], stdin_bytes=b_ex4k, env=clean_env)
        check("041_rfc1952_fextra_4k", u.returncode == 0 and u.stdout == b"extra4k")

        # 42. FNAME (0x08) parsed & decompressed
        b_fn = make_rfc1952(b"fname payload", flg=0x08, fname=b"original.txt")
        check("042_rfc1952_fname_dc", run_cmd([bin_path, "-dc"], stdin_bytes=b_fn, env=clean_env).stdout == b"fname payload")

        # 43. FCOMMENT (0x10) empty & multi-line
        b_cmt = make_rfc1952(b"comment payload", flg=0x10, fcomment=b"line1\nline2\tcomment")
        check("043_rfc1952_fcomment", run_cmd([bin_path, "-dc"], stdin_bytes=b_cmt, env=clean_env).stdout == b"comment payload")

        # 44. ALL 5 flags combined (FTEXT | FHCRC | FEXTRA | FNAME | FCOMMENT)
        b_all = make_rfc1952(b"all five flags!", flg=0x1F, mtime=1797641280, extra=b"SUB1234", fname=b"all.txt", fcomment=b"full header")
        u = run_cmd([bin_path, "-dc"], stdin_bytes=b_all, env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=b_all, env=clean_env)
        check("044_rfc1952_all_5_flags", u.returncode == 0 and u.stdout == b"all five flags!" and r.stdout == u.stdout)

        # 45. ALL 5 flags with bad FHCRC -> REJECTED!
        b_all_bad = make_rfc1952(b"all five bad!", flg=0x1F, extra=b"SUB", fname=b"all.txt", fcomment=b"cmt", bad_fhcrc=True)
        check("045_rfc1952_all_5_flags_bad_fhcrc", run_cmd([bin_path, "-dc"], stdin_bytes=b_all_bad, env=clean_env).returncode == 1)

        # 46-49. Reserved flags 0x20, 0x40, 0x80, 0xE0 -> ALL REJECTED!
        for idx, rflg in enumerate([0x20, 0x40, 0x80, 0xE0], start=46):
            b_res = make_rfc1952(b"reserved", flg=rflg)
            u = run_cmd([bin_path, "-dc"], stdin_bytes=b_res, env=clean_env)
            check(f"0{idx}_rfc1952_reserved_flag_{hex(rflg)}", u.returncode == 1)

        # 50. Default file compress writes FNAME (basename only, no dir path!)
        fn_dir = os.path.join(tmp, "fn_test")
        os.mkdir(fn_dir)
        fn_src = os.path.join(fn_dir, "secret_doc.txt")
        open(fn_src, "wb").write(b"hello fname")
        u_def = run_cmd([bin_path, "-c", fn_src], env=clean_env)
        check("050_default_writes_fname_basename", u_def.returncode == 0 and (u_def.stdout[3] & 0x08) != 0 and u_def.stdout[10:25] == b"secret_doc.txt\x00", f"hdr={u_def.stdout[:26]!r}")

        # 51. -n / --no-name omits FNAME and sets MTIME=0
        u_nn = run_cmd([bin_path, "-nc", fn_src], env=clean_env)
        u_nn2 = run_cmd([bin_path, "--no-name", "-c", fn_src], env=clean_env)
        check("051_no_name_omits_fname_mtime0", u_nn.returncode == 0 and u_nn.stdout[3] == 0 and u_nn.stdout[4:8] == b"\x00\x00\x00\x00" and u_nn.stdout == u_nn2.stdout)

        # 52. -N / --name restores original filename from FNAME on decompress!
        n_dir = os.path.join(tmp, "restore_n")
        os.mkdir(n_dir)
        ren_gz = os.path.join(n_dir, "renamed.gz")
        open(ren_gz, "wb").write(u_def.stdout)
        u = run_cmd([bin_path, "-dkN", ren_gz], env=clean_env)
        restored_p = os.path.join(n_dir, "secret_doc.txt")
        check("052_dash_N_restores_fname", u.returncode == 0 and os.path.exists(restored_p) and open(restored_p, "rb").read() == b"hello fname" and not os.path.exists(os.path.join(n_dir, "renamed")))

        # 53. -N path traversal defense (FNAME="../../escape.txt" stays inside n_dir!)
        trav_gz = os.path.join(n_dir, "trav.gz")
        open(trav_gz, "wb").write(make_rfc1952(b"safe!", flg=0x08, fname=b"../../escape_safe.txt"))
        u = run_cmd([bin_path, "-dkN", trav_gz], env=clean_env)
        check("053_dash_N_path_traversal_defense", u.returncode == 0 and os.path.exists(os.path.join(n_dir, "escape_safe.txt")) and not os.path.exists(os.path.join(tmp, "escape_safe.txt")))

        # 54. -N with FNAME=".." falls back safely to stripped suffix
        dotdot_gz = os.path.join(n_dir, "dotdot.gz")
        open(dotdot_gz, "wb").write(make_rfc1952(b"dotdot", flg=0x08, fname=b".."))
        u = run_cmd([bin_path, "-dkN", dotdot_gz], env=clean_env)
        check("054_dash_N_dotdot_fallback", u.returncode == 0 and os.path.exists(os.path.join(n_dir, "dotdot")) and open(os.path.join(n_dir, "dotdot"), "rb").read() == b"dotdot")

        # =====================================================================
        # SECTION 4: Corrupt Stream Torture (18)
        # =====================================================================
        good_gz = make_rfc1952(b"the quick brown fox jumps over the lazy dog!" * 5)
        corrupt_cases = [
            ("055_corrupt_empty_0b", b""),
            ("056_corrupt_1b", b"\x1f"),
            ("057_corrupt_2b_magic_only", b"\x1f\x8b"),
            ("058_corrupt_9b_trunc_hdr", good_gz[:9]),
            ("059_corrupt_bad_magic_text", b"not a gzip stream at all!"),
            ("060_corrupt_bad_magic_zip", b"PK\x03\x04" + good_gz[4:]),
            ("061_corrupt_bad_cm_0", make_rfc1952(b"x", cm=0)),
            ("062_corrupt_bad_cm_9", make_rfc1952(b"x", cm=9)),
            ("063_corrupt_trunc_fextra", b"\x1f\x8b\x08\x04\x00\x00\x00\x00\x00\x03\x64\x00short"),
            ("064_corrupt_trunc_fname_no_nul", b"\x1f\x8b\x08\x08\x00\x00\x00\x00\x00\x03unterminated"),
            ("065_corrupt_trunc_fcomment_no_nul", b"\x1f\x8b\x08\x10\x00\x00\x00\x00\x00\x03unterminated"),
            ("066_corrupt_trunc_fhcrc", b"\x1f\x8b\x08\x02\x00\x00\x00\x00\x00\x03\xaa"),
            ("067_corrupt_trunc_deflate", good_gz[:-12]),
            ("068_corrupt_flipped_deflate_bit", good_gz[:14] + bytes([good_gz[14] ^ 0xFF]) + good_gz[15:]),
            ("069_corrupt_bad_crc32", make_rfc1952(b"crc test payload", bad_crc=True)),
            ("070_corrupt_bad_isize", make_rfc1952(b"isize test payload", bad_isize=12345)),
            ("071_corrupt_trunc_trailer_4b", good_gz[:-4]),
            ("072_corrupt_trailing_garbage", good_gz + b"TRAILING_GARBAGE"),
        ]
        for cname, cblob in corrupt_cases:
            ud = run_cmd([bin_path, "-dc"], stdin_bytes=cblob, env=clean_env)
            ut = run_cmd([bin_path, "-t"], stdin_bytes=cblob, env=clean_env)
            check(cname, ud.returncode == 1 and ut.returncode == 1, f"dc={ud.returncode} t={ut.returncode}")

        # Also check trailing zero bytes rejected (73)
        u_tz = run_cmd([bin_path, "-t"], stdin_bytes=good_gz + b"\x00\x00\x00\x00", env=clean_env)
        check("073_corrupt_trailing_zeroes", u_tz.returncode == 1)

        # Corrupt file -d preserves input file and does not create output (74)
        cfile = os.path.join(tmp, "corrupt_keep.txt.gz")
        open(cfile, "wb").write(make_rfc1952(b"data", bad_crc=True))
        u_cf = run_cmd([bin_path, "-d", cfile], env=clean_env)
        check("074_corrupt_file_preserves_input", u_cf.returncode == 1 and os.path.exists(cfile) and not os.path.exists(os.path.join(tmp, "corrupt_keep.txt")))

        # =====================================================================
        # SECTION 5: File Lifecycle, Suffixes, Overwrite & Error Safety (26)
        # =====================================================================
        # 75. -k / --keep on compress
        fk = os.path.join(tmp, "keep1.txt")
        open(fk, "wb").write(b"keep me")
        u = run_cmd([bin_path, "-k", fk], env=clean_env)
        check("075_keep_compress", u.returncode == 0 and os.path.exists(fk) and os.path.exists(fk + ".gz"))

        # 76. -k on decompress
        os.remove(fk)
        u = run_cmd([bin_path, "-dk", fk + ".gz"], env=clean_env)
        check("076_keep_decompress", u.returncode == 0 and os.path.exists(fk) and os.path.exists(fk + ".gz") and open(fk, "rb").read() == b"keep me")

        # 77. --keep long flag
        os.remove(fk + ".gz")
        u = run_cmd([bin_path, "--keep", fk], env=clean_env)
        check("077_long_keep_flag", u.returncode == 0 and os.path.exists(fk) and os.path.exists(fk + ".gz"))

        # 78. Overwrite protection on compress (without -f)
        ow = os.path.join(tmp, "ow1.txt")
        open(ow, "wb").write(b"new data")
        open(ow + ".gz", "wb").write(b"SENTINEL")
        u = run_cmd([bin_path, ow], env=clean_env)
        check("078_overwrite_compress_refused", u.returncode == 1 and os.path.exists(ow) and open(ow + ".gz", "rb").read() == b"SENTINEL")

        # 79. Overwrite with -f on compress
        u = run_cmd([bin_path, "-f", ow], env=clean_env)
        check("079_overwrite_compress_forced", u.returncode == 0 and not os.path.exists(ow) and run_cmd(["/usr/bin/gzip", "-dc", ow + ".gz"]).stdout == b"new data")

        # 80. Overwrite protection on decompress (without -f)
        open(ow, "wb").write(b"KEEP_EXISTING")
        u = run_cmd([bin_path, "-d", ow + ".gz"], env=clean_env)
        check("080_overwrite_decomp_refused", u.returncode == 1 and os.path.exists(ow + ".gz") and open(ow, "rb").read() == b"KEEP_EXISTING")

        # 81. Overwrite with --force on decompress
        u = run_cmd([bin_path, "--decompress", "--force", ow + ".gz"], env=clean_env)
        check("081_overwrite_decomp_forced", u.returncode == 0 and not os.path.exists(ow + ".gz") and open(ow, "rb").read() == b"new data")

        # 82. Refuse to compress file already ending in .gz without -f
        agz = os.path.join(tmp, "already.gz")
        open(agz, "wb").write(good_gz)
        u = run_cmd([bin_path, agz], env=clean_env)
        check("082_refuse_already_gz_no_force", u.returncode == 1 and os.path.exists(agz) and not os.path.exists(agz + ".gz"))

        # 83. Allow compressing .gz with -f
        u = run_cmd([bin_path, "-kf", agz], env=clean_env)
        check("083_force_already_gz", u.returncode == 0 and os.path.exists(agz + ".gz"))

        # 84. Allow compressing .gz with -c
        u = run_cmd([bin_path, "-c", agz], env=clean_env)
        check("084_stdout_already_gz", u.returncode == 0 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u.stdout).stdout == good_gz)

        # 85-88. Suffixes: .tgz -> .tar, .taz -> .tar, .z -> stripped, .Z -> stripped
        for idx, (src_nm, dst_nm) in enumerate([
            ("pkg.tgz", "pkg.tar"),
            ("old.taz", "old.tar"),
            ("low.z", "low"),
            ("cap.Z", "cap"),
        ], start=85):
            sp = os.path.join(tmp, src_nm)
            dp = os.path.join(tmp, dst_nm)
            open(sp, "wb").write(make_rfc1952(b"payload-" + src_nm.encode()))
            u = run_cmd([bin_path, "-d", sp], env=clean_env)
            check(f"0{idx}_suffix_{src_nm}_to_{dst_nm}", u.returncode == 0 and not os.path.exists(sp) and os.path.exists(dp) and open(dp, "rb").read() == b"payload-" + src_nm.encode())

        # 89. Unknown suffix on -d rejected without -c
        unk = os.path.join(tmp, "mystery.bin")
        open(unk, "wb").write(good_gz)
        u = run_cmd([bin_path, "-d", unk], env=clean_env)
        check("089_unknown_suffix_rejected", u.returncode == 1 and os.path.exists(unk))

        # 90. Unknown suffix allowed with -dc
        u = run_cmd([bin_path, "-dc", unk], env=clean_env)
        check("090_unknown_suffix_allowed_dc", u.returncode == 0 and u.stdout == b"the quick brown fox jumps over the lazy dog!" * 5)

        # 91. Implicit .gz suffix on -d (`ultragzip -d foo` finds `foo.gz`)
        imp = os.path.join(tmp, "implicit.txt")
        open(imp + ".gz", "wb").write(make_rfc1952(b"implicit lookup"))
        u = run_cmd([bin_path, "-d", imp], env=clean_env)
        check("091_implicit_suffix_decomp", u.returncode == 0 and os.path.exists(imp) and not os.path.exists(imp + ".gz") and open(imp, "rb").read() == b"implicit lookup")

        # 92. Custom suffix `-S .zst` compress & decompress
        fs1 = os.path.join(tmp, "csuf1.txt")
        open(fs1, "wb").write(b"custom zst")
        u1 = run_cmd([bin_path, "-S", ".zst", fs1], env=clean_env)
        u2 = run_cmd([bin_path, "-d", "-S", ".zst", fs1 + ".zst"], env=clean_env)
        check("092_custom_suffix_S_space", u1.returncode == 0 and u2.returncode == 0 and os.path.exists(fs1) and not os.path.exists(fs1 + ".zst") and open(fs1, "rb").read() == b"custom zst")

        # 93. Custom suffix `-S.myz` attached & `--suffix=.myz` & `--suffix .myz`
        fs2 = os.path.join(tmp, "csuf2.txt")
        open(fs2, "wb").write(b"attached suffix")
        u1 = run_cmd([bin_path, "-S.myz", fs2], env=clean_env)
        u2 = run_cmd([bin_path, "-d", "--suffix=.myz", fs2 + ".myz"], env=clean_env)
        u3 = run_cmd([bin_path, "--suffix", ".myz", fs2], env=clean_env)
        u4 = run_cmd([bin_path, "-dkS.myz", fs2 + ".myz"], env=clean_env)
        check("093_custom_suffix_forms", u1.returncode == 0 and u2.returncode == 0 and u3.returncode == 0 and u4.returncode == 0 and open(fs2, "rb").read() == b"attached suffix")

        # 94. Custom suffix refuses already-suffixed & invalid empty `-S ""`
        u_dup = run_cmd([bin_path, "-S", ".myz", fs2 + ".myz"], env=clean_env)
        u_emp = run_cmd([bin_path, "-S", "", fs2], env=clean_env)
        check("094_custom_suffix_guards", u_dup.returncode == 1 and u_emp.returncode == 1)

        # 95. Missing `-S` argument fails cleanly
        u_ms = run_cmd([bin_path, "-S"], env=clean_env)
        check("095_missing_S_arg_error", u_ms.returncode == 1 and len(u_ms.stderr) > 0)

        # 96. Target path is existing directory -> error, preserves input
        tdir_src = os.path.join(tmp, "asdir")
        open(tdir_src, "wb").write(b"abc")
        os.mkdir(tdir_src + ".gz")
        u = run_cmd([bin_path, "-f", tdir_src], env=clean_env)
        check("096_target_is_dir_error", u.returncode == 1 and os.path.exists(tdir_src))

        # 97. Symlink refused without -f/-c, allowed with -c and -f
        sym_tgt = os.path.join(tmp, "sym_target.txt")
        sym_lnk = os.path.join(tmp, "sym_link.txt")
        open(sym_tgt, "wb").write(b"symlink data")
        os.symlink(sym_tgt, sym_lnk)
        u_no = run_cmd([bin_path, "-k", sym_lnk], env=clean_env)
        u_c = run_cmd([bin_path, "-c", sym_lnk], env=clean_env)
        u_f = run_cmd([bin_path, "-kf", sym_lnk], env=clean_env)
        check("097_symlink_rules", u_no.returncode == 1 and u_c.returncode == 0 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u_c.stdout).stdout == b"symlink data" and u_f.returncode == 0 and os.path.exists(sym_lnk + ".gz"))

        # 98. Unreadable file (chmod 000) errors cleanly and continues batch
        unr = os.path.join(tmp, "unreadable.txt")
        good_after = os.path.join(tmp, "after_unr.txt")
        open(unr, "wb").write(b"nope")
        open(good_after, "wb").write(b"still processed")
        os.chmod(unr, 0)
        try:
            u = run_cmd([bin_path, unr, good_after], env=clean_env)
            check("098_unreadable_file_continues_batch", u.returncode == 1 and os.path.exists(good_after + ".gz") and run_cmd(["/usr/bin/gzip", "-dc", good_after + ".gz"]).stdout == b"still processed")
        finally:
            os.chmod(unr, 0o644)

        # 99. Missing file errors and continues batch
        ok_b = os.path.join(tmp, "batch_ok.txt")
        open(ok_b, "wb").write(b"batch ok")
        u = run_cmd([bin_path, os.path.join(tmp, "does_not_exist.txt"), ok_b], env=clean_env)
        check("099_missing_file_continues_batch", u.returncode == 1 and os.path.exists(ok_b + ".gz"))

        # 100. Directory without -r errors and continues batch
        sub_empty = os.path.join(tmp, "just_a_dir")
        os.mkdir(sub_empty)
        ok_b2 = os.path.join(tmp, "batch_ok2.txt")
        open(ok_b2, "wb").write(b"after dir")
        u = run_cmd([bin_path, sub_empty, ok_b2], env=clean_env)
        check("100_dir_without_r_continues_batch", u.returncode == 1 and os.path.exists(ok_b2 + ".gz"))

        # =====================================================================
        # SECTION 6: Recursive -r / --recursive Directory Trees (8)
        # =====================================================================
        rtree = os.path.join(tmp, "rtree")
        os.makedirs(os.path.join(rtree, "sub1", "sub2"))
        rf1 = os.path.join(rtree, "a.txt")
        rf2 = os.path.join(rtree, "sub1", "b.txt")
        rf3 = os.path.join(rtree, "sub1", "sub2", "c.txt")
        rlnk = os.path.join(rtree, "skip_link.txt")
        open(rf1, "wb").write(b"tree file A\n" * 10)
        open(rf2, "wb").write(b"tree file B\n" * 20)
        open(rf3, "wb").write(b"tree file C\n" * 30)
        os.symlink(rf1, rlnk)

        # 101. -r compress nested tree & skip symlink
        u = run_cmd([bin_path, "-r", rtree], env=clean_env)
        check("101_recursive_compress_tree", u.returncode == 0 and os.path.exists(rf1 + ".gz") and not os.path.exists(rf1) and os.path.exists(rf2 + ".gz") and os.path.exists(rf3 + ".gz") and os.path.islink(rlnk) and not os.path.exists(rlnk + ".gz"))

        # 102. -r again reports already-has-suffix & keeps files intact
        u = run_cmd([bin_path, "-r", rtree], env=clean_env)
        check("102_recursive_compress_already_gz", u.returncode == 1 and os.path.exists(rf1 + ".gz") and not os.path.exists(rf1 + ".gz.gz"))

        # 103. -rt tests entire compressed tree
        u = run_cmd([bin_path, "-rt", rtree], env=clean_env)
        check("103_recursive_test_tree", u.returncode == 0)

        # 104. -rl lists all 3 files + (totals)
        u = run_cmd([bin_path, "-rl", rtree], env=clean_env)
        lines = u.stdout.decode().splitlines()
        check("104_recursive_list_tree_totals", u.returncode == 0 and len(lines) == 5 and "(totals)" in lines[-1], f"lines={lines}")

        # 105. -drc streams all files in tree to stdout
        u = run_cmd([bin_path, "-drc", rtree], env=clean_env)
        check("105_recursive_drc_stdout", u.returncode == 0 and len(u.stdout) == (12 * 10 + 12 * 20 + 12 * 30))

        # 106. -dr decompresses nested tree, skipping symlink
        u = run_cmd([bin_path, "-dr", rtree], env=clean_env)
        check("106_recursive_decompress_tree", u.returncode == 0 and open(rf1, "rb").read() == b"tree file A\n" * 10 and open(rf2, "rb").read() == b"tree file B\n" * 20 and open(rf3, "rb").read() == b"tree file C\n" * 30 and not os.path.exists(rf1 + ".gz"))

        # 107. --recursive --keep keeps originals
        u = run_cmd([bin_path, "--recursive", "--keep", rtree], env=clean_env)
        check("107_recursive_keep", u.returncode == 0 and os.path.exists(rf1) and os.path.exists(rf1 + ".gz") and os.path.exists(rf3) and os.path.exists(rf3 + ".gz"))

        # 108. -rc on clean tree produces valid multi-member stream readable by /usr/bin/gzip -dc
        rtree2 = os.path.join(tmp, "rtree2")
        os.mkdir(rtree2)
        open(os.path.join(rtree2, "1.txt"), "wb").write(b"AAA")
        open(os.path.join(rtree2, "2.txt"), "wb").write(b"BBB")
        u = run_cmd([bin_path, "-rc", rtree2], env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u.stdout, env=clean_env)
        check("108_recursive_rc_to_sys_dc", u.returncode == 0 and r.returncode == 0 and r.stdout == b"AAABBB")

        # =====================================================================
        # SECTION 7: -l/-lv, -v, -q, -h/-V/-L, GZIP env, -fcd passthrough (18)
        # =====================================================================
        la = os.path.join(tmp, "la.txt")
        lb = os.path.join(tmp, "lb.txt")
        le = os.path.join(tmp, "le.txt")
        open(la, "wb").write(b"hello world\n" * 100)
        open(lb, "wb").write(b"abcdefghij" * 500)
        open(le, "wb").write(b"")
        run_cmd(["/usr/bin/gzip", "-k", la, lb, le], env=clean_env)

        # 109. -l single file exact byte-for-byte match vs /usr/bin/gzip -l!
        u = run_cmd([bin_path, "-l", la + ".gz"], env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-l", la + ".gz"], env=clean_env)
        check("109_list_single_exact_vs_sys", u.returncode == 0 and u.stdout == r.stdout, f"u={u.stdout!r}\nr={r.stdout!r}")

        # 110. -l empty file exact byte-for-byte match vs /usr/bin/gzip -l!
        u = run_cmd([bin_path, "-l", le + ".gz"], env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-l", le + ".gz"], env=clean_env)
        check("110_list_empty_exact_vs_sys", u.returncode == 0 and u.stdout == r.stdout, f"u={u.stdout!r}\nr={r.stdout!r}")

        # 111. -l multi-file + (totals) exact byte-for-byte match vs /usr/bin/gzip -l!
        u = run_cmd([bin_path, "-l", la + ".gz", le + ".gz", lb + ".gz"], env=clean_env)
        r = run_cmd(["/usr/bin/gzip", "-l", la + ".gz", le + ".gz", lb + ".gz"], env=clean_env)
        check("111_list_multi_totals_exact_vs_sys", u.returncode == 0 and u.stdout == r.stdout, f"u={u.stdout!r}\nr={r.stdout!r}")

        # 112. -lv single & multi-file exact columns, hex CRC, UTC datetime & (totals)
        ts_gz = os.path.join(tmp, "ts.txt.gz")
        ts_data = b"datetime check!"
        open(ts_gz, "wb").write(make_rfc1952(ts_data, mtime=1797641280))  # 2026-12-19 00:48:00 UTC
        exp_crc = f"{zlib.crc32(ts_data) & 0xFFFFFFFF:08x}"
        u = run_cmd([bin_path, "-lv", ts_gz, la + ".gz"], env=clean_env)
        lines = u.stdout.decode().splitlines()
        check(
            "112_list_verbose_format_crc_date_totals",
            u.returncode == 0
            and len(lines) == 4
            and lines[0] == "method  crc     date  time    compressed uncompressed  ratio uncompressed_name"
            and lines[1].startswith(f"defla {exp_crc} Dec 19 00:48 ")
            and lines[3].startswith("                            ")
            and lines[3].endswith(" (totals)"),
            f"lines={lines}",
        )

        # 113. -lv MTIME=0 prints Jan  1 00:00
        zts_gz = os.path.join(tmp, "zts.txt.gz")
        open(zts_gz, "wb").write(make_rfc1952(b"epoch zero", mtime=0))
        u = run_cmd([bin_path, "-lv", zts_gz], env=clean_env)
        check("113_list_verbose_mtime_zero", u.returncode == 0 and "Jan  1 00:00" in u.stdout.decode())

        # 114. -lN displays stored FNAME from header
        u = run_cmd([bin_path, "-lN", ren_gz], env=clean_env)
        check("114_list_N_shows_stored_fname", u.returncode == 0 and u.stdout.decode().splitlines()[1].endswith("secret_doc.txt"))

        # 115. -l on stdin shows (stdin)
        u = run_cmd([bin_path, "-l"], stdin_bytes=open(la + ".gz", "rb").read(), env=clean_env)
        lines = u.stdout.decode().splitlines()
        check("115_list_stdin", u.returncode == 0 and len(lines) == 2 and lines[1].endswith(" (stdin)"))

        # 116. -v verbose compress file & -c stdout
        vf = os.path.join(tmp, "verb.txt")
        open(vf, "wb").write(b"verbose test\n" * 50)
        u1 = run_cmd([bin_path, "-vkf", vf], env=clean_env)
        u2 = run_cmd([bin_path, "-vc", vf], env=clean_env)
        check("116_verbose_compress", u1.returncode == 0 and b"replaced with" in u1.stderr and b"%" in u1.stderr and u2.returncode == 0 and b"%" in u2.stderr and b"replaced" not in u2.stderr)

        # 117. -dv verbose decompress file & stdin
        u1 = run_cmd([bin_path, "-dvkf", vf + ".gz"], env=clean_env)
        u2 = run_cmd([bin_path, "-dvc"], stdin_bytes=open(vf + ".gz", "rb").read(), env=clean_env)
        check("117_verbose_decompress", u1.returncode == 0 and b"replaced with" in u1.stderr and u2.returncode == 0 and b"%" in u2.stderr)

        # 118. -tv verbose test file & stdin
        u1 = run_cmd([bin_path, "-tv", vf + ".gz"], env=clean_env)
        u2 = run_cmd([bin_path, "-tv"], stdin_bytes=open(vf + ".gz", "rb").read(), env=clean_env)
        check("118_verbose_test", u1.returncode == 0 and b"OK" in u1.stderr and u2.returncode == 0 and b"(stdin):" in u2.stderr and b"OK" in u2.stderr)

        # 119. -q / --quiet suppresses stderr on errors while preserving exit code 1
        u1 = run_cmd([bin_path, "-q", os.path.join(tmp, "nope_q.txt")], env=clean_env)
        u2 = run_cmd([bin_path, "--quiet", "-t"], stdin_bytes=b"bad", env=clean_env)
        check("119_quiet_suppresses_stderr_keeps_rc1", u1.returncode == 1 and u1.stderr == b"" and u2.returncode == 1 and u2.stderr == b"")

        # 120. -h and --help exit 0
        u1 = run_cmd([bin_path, "-h"], env=clean_env)
        u2 = run_cmd([bin_path, "--help"], env=clean_env)
        check("120_help_flags", u1.returncode == 0 and u2.returncode == 0 and b"usage:" in u1.stderr and u1.stderr == u2.stderr)

        # 121. -V and --version exit 0
        u1 = run_cmd([bin_path, "-V"], env=clean_env)
        u2 = run_cmd([bin_path, "--version"], env=clean_env)
        check("121_version_flags", u1.returncode == 0 and u2.returncode == 0 and b"ultragzip" in u1.stderr and u1.stderr == u2.stderr)

        # 122. -L and --license exit 0
        u1 = run_cmd([bin_path, "-L"], env=clean_env)
        u2 = run_cmd([bin_path, "--license"], env=clean_env)
        check("122_license_flags", u1.returncode == 0 and u2.returncode == 0 and len(u1.stderr) > 0 and u1.stderr == u2.stderr)

        # 123. -a / --ascii accepted without error
        u = run_cmd([bin_path, "-ac"], stdin_bytes=b"ascii flag", env=clean_env)
        check("123_ascii_flag_accepted", u.returncode == 0 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u.stdout).stdout == b"ascii flag")

        # 124. GZIP env var applies options AND CLI overrides GZIP env var
        env_best = dict(clean_env, GZIP="-9 -c")
        u_env = run_cmd([bin_path, vf], env=env_best)
        u_ovr = run_cmd([bin_path, "-1", vf], env=env_best)
        check("124_GZIP_env_and_cli_override", u_env.returncode == 0 and u_env.stdout[8] == 2 and u_ovr.returncode == 0 and u_ovr.stdout[8] == 4)

        # 125. -fcd passthrough on non-gzip stdin & file
        plain_f = os.path.join(tmp, "plain_pass.txt")
        open(plain_f, "wb").write(b"raw passthrough bytes!")
        u1 = run_cmd([bin_path, "-fcd"], stdin_bytes=b"plain stdin!", env=clean_env)
        u2 = run_cmd([bin_path, "-fcd", plain_f], env=clean_env)
        check("125_fcd_passthrough", u1.returncode == 0 and u1.stdout == b"plain stdin!" and u2.returncode == 0 and u2.stdout == b"raw passthrough bytes!")

        # 126. -fcd still rejects empty stdin (matching macOS /usr/bin/gzip)
        u = run_cmd([bin_path, "-fcd"], stdin_bytes=b"", env=clean_env)
        check("126_fcd_empty_stdin_rejected", u.returncode == 1)

        # =====================================================================
        # SECTION 8: argv[0] Personalities (gunzip, zcat, gzcat) & CLI Parsing (14)
        # =====================================================================
        pdir = os.path.join(tmp, "personalities")
        os.mkdir(pdir)
        gunzip_bin = os.path.join(pdir, "gunzip")
        zcat_bin = os.path.join(pdir, "zcat")
        gzcat_bin = os.path.join(pdir, "gzcat")
        os.symlink(bin_path, gunzip_bin)
        os.symlink(bin_path, zcat_bin)
        os.symlink(bin_path, gzcat_bin)

        # 127. gunzip file.gz (default -d, deletes .gz)
        gp1 = os.path.join(pdir, "g1.txt")
        open(gp1, "wb").write(b"gunzip file mode")
        run_cmd(["/usr/bin/gzip", gp1], env=clean_env)
        u = run_cmd([gunzip_bin, gp1 + ".gz"], env=clean_env)
        check("127_personality_gunzip_file", u.returncode == 0 and os.path.exists(gp1) and not os.path.exists(gp1 + ".gz") and open(gp1, "rb").read() == b"gunzip file mode")

        # 128. gunzip -k file.gz keeps .gz
        run_cmd(["/usr/bin/gzip", gp1], env=clean_env)
        u = run_cmd([gunzip_bin, "-k", gp1 + ".gz"], env=clean_env)
        check("128_personality_gunzip_keep", u.returncode == 0 and os.path.exists(gp1) and os.path.exists(gp1 + ".gz"))

        # 129. gunzip -c file.gz writes to stdout
        u = run_cmd([gunzip_bin, "-c", gp1 + ".gz"], env=clean_env)
        check("129_personality_gunzip_stdout", u.returncode == 0 and u.stdout == b"gunzip file mode")

        # 130. gunzip < stdin
        u = run_cmd([gunzip_bin], stdin_bytes=open(gp1 + ".gz", "rb").read(), env=clean_env)
        check("130_personality_gunzip_stdin", u.returncode == 0 and u.stdout == b"gunzip file mode")

        # 131. gunzip -t and gunzip -l and gunzip -h
        ut = run_cmd([gunzip_bin, "-t", gp1 + ".gz"], env=clean_env)
        ul = run_cmd([gunzip_bin, "-l", gp1 + ".gz"], env=clean_env)
        uh = run_cmd([gunzip_bin, "-h"], env=clean_env)
        check("131_personality_gunzip_t_l_h", ut.returncode == 0 and ul.returncode == 0 and uh.returncode == 0 and b"usage: gunzip" in uh.stderr)

        # 132. zcat file.gz (default -dc, keeps .gz)
        u = run_cmd([zcat_bin, gp1 + ".gz"], env=clean_env)
        check("132_personality_zcat_file", u.returncode == 0 and u.stdout == b"gunzip file mode" and os.path.exists(gp1 + ".gz"))

        # 133. zcat multiple files
        gp2 = os.path.join(pdir, "g2.txt.gz")
        open(gp2, "wb").write(make_rfc1952(b" + second"))
        u = run_cmd([zcat_bin, gp1 + ".gz", gp2], env=clean_env)
        check("133_personality_zcat_multifile", u.returncode == 0 and u.stdout == b"gunzip file mode + second")

        # 134. zcat < stdin
        u = run_cmd([zcat_bin], stdin_bytes=open(gp1 + ".gz", "rb").read(), env=clean_env)
        check("134_personality_zcat_stdin", u.returncode == 0 and u.stdout == b"gunzip file mode")

        # 135. zcat -h prints usage: zcat
        uh = run_cmd([zcat_bin, "-h"], env=clean_env)
        check("135_personality_zcat_help", uh.returncode == 0 and b"usage: zcat" in uh.stderr)

        # 136. gzcat file.gz & stdin
        u1 = run_cmd([gzcat_bin, gp1 + ".gz"], env=clean_env)
        u2 = run_cmd([gzcat_bin], stdin_bytes=open(gp1 + ".gz", "rb").read(), env=clean_env)
        check("136_personality_gzcat", u1.returncode == 0 and u1.stdout == b"gunzip file mode" and u2.returncode == 0 and u2.stdout == b"gunzip file mode")

        # 137. Bundled short flags (-9kf, -dkf, -cf, -tv, -lv)
        fb = os.path.join(tmp, "bundle.txt")
        open(fb, "wb").write(b"bundled flags!\n" * 40)
        u1 = run_cmd([bin_path, "-9kf", fb], env=clean_env)
        u2 = run_cmd([bin_path, "-dkf", fb + ".gz"], env=clean_env)
        check("137_bundled_short_flags", u1.returncode == 0 and u2.returncode == 0 and open(fb, "rb").read() == b"bundled flags!\n" * 40)

        # 138. `--` end-of-options with leading-hyphen filename (`-dash.txt`)
        u1 = run_cmd([bin_path, "--", "-dash.txt"], cwd=tmp, env=clean_env)  # missing -> rc=1
        open(os.path.join(tmp, "-dash.txt"), "wb").write(b"hyphen file")
        u2 = run_cmd([bin_path, "--", "-dash.txt"], cwd=tmp, env=clean_env)
        u3 = run_cmd([bin_path, "-dc", "--", "-dash.txt.gz"], cwd=tmp, env=clean_env)
        check("138_double_dash_hyphen_file", u1.returncode == 1 and u2.returncode == 0 and u3.returncode == 0 and u3.stdout == b"hyphen file")

        # 139. `-` stdin mixed with regular file in `-dc`
        u = run_cmd([bin_path, "-dc", gp1 + ".gz", "-"], stdin_bytes=make_rfc1952(b" + stdin"), env=clean_env)
        check("139_dash_stdin_mixed_with_file", u.returncode == 0 and u.stdout == b"gunzip file mode + stdin")

        # 140. Unknown short & long options rejected with rc=1
        u1 = run_cmd([bin_path, "-Z"], env=clean_env)
        u2 = run_cmd([bin_path, "--no-such-option"], env=clean_env)
        check("140_unknown_options_rejected", u1.returncode == 1 and u2.returncode == 1)

        # =====================================================================
        # SECTION 9: Bonus Format Extensions (--zlib RFC 1950, --raw RFC 1951) (4)
        # =====================================================================
        # 141. --zlib stdin interop vs Python zlib
        uz = run_cmd([bin_path, "--zlib", "-c"], stdin_bytes=sample_text, env=clean_env)
        uzd = run_cmd([bin_path, "--zlib", "-dc"], stdin_bytes=zlib.compress(sample_text), env=clean_env)
        check("141_bonus_zlib_stdin_interop", uz.returncode == 0 and zlib.decompress(uz.stdout) == sample_text and uzd.returncode == 0 and uzd.stdout == sample_text)

        # 142. --zlib file mode
        fz = os.path.join(tmp, "z.dat")
        open(fz, "wb").write(bin256)
        u1 = run_cmd([bin_path, "--zlib", fz], env=clean_env)
        u2 = run_cmd([bin_path, "--zlib", "-d", fz + ".zlib"], env=clean_env)
        check("142_bonus_zlib_file_mode", u1.returncode == 0 and u2.returncode == 0 and open(fz, "rb").read() == bin256)

        # 143. --raw stdin interop vs Python raw DEFLATE
        co = zlib.compressobj(6, zlib.DEFLATED, -15)
        py_raw = co.compress(sample_text) + co.flush()
        ur = run_cmd([bin_path, "--raw", "-c"], stdin_bytes=sample_text, env=clean_env)
        urd = run_cmd([bin_path, "--raw", "-dc"], stdin_bytes=py_raw, env=clean_env)
        check("143_bonus_raw_deflate_interop", ur.returncode == 0 and zlib.decompress(ur.stdout, -15) == sample_text and urd.returncode == 0 and urd.stdout == sample_text)

        # 144. --raw file mode + --gzip explicit flag
        fr = os.path.join(tmp, "r.dat")
        open(fr, "wb").write(bin256)
        u1 = run_cmd([bin_path, "--raw", fr], env=clean_env)
        u2 = run_cmd([bin_path, "--raw", "-d", fr + ".deflate"], env=clean_env)
        u3 = run_cmd([bin_path, "--gzip", "-c"], stdin_bytes=b"explicit gzip", env=clean_env)
        check("144_bonus_raw_file_and_explicit_gzip", u1.returncode == 0 and u2.returncode == 0 and open(fr, "rb").read() == bin256 and u3.returncode == 0 and run_cmd(["/usr/bin/gzip", "-dc"], stdin_bytes=u3.stdout).stdout == b"explicit gzip")

    print(f"\nDifferential torture summary: {passed}/{passed + failed} passed")
    if failed > 0:
        sys.exit(1)

    if not run_bench:
        return

    # =========================================================================
    # BENCHMARK: 50 MiB Compressible Text & 50 MiB Mixed Data (5-run median)
    # =========================================================================
    print("\n=== 50 MiB Head-to-Head Benchmark (5-run median, ultragzip vs /usr/bin/gzip) ===")

    def bench_median(cmd, runs=5):
        # Warmup
        r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=clean_env)
        assert r.returncode == 0, f"warmup failed: {cmd} rc={r.returncode}"
        times = []
        for _ in range(runs):
            t0 = time.perf_counter()
            r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=clean_env)
            assert r.returncode == 0, f"bench failed: {cmd} rc={r.returncode}"
            times.append((time.perf_counter() - t0) * 1000.0)
        return statistics.median(times)

    with tempfile.TemporaryDirectory(prefix="ultragzip_bench_") as btmp:
        size_mb = 50
        size_bytes = size_mb * 1024 * 1024

        # Dataset A: 50 MiB compressible structured log text
        unit = (
            b"2026-12-19T00:00:00Z INFO service=ultragzip worker=7 req_id=9876543210 "
            b"path=/api/v2/streams/compress status=200 bytes_in=4096 bytes_out=512 latency_us=142\n"
        )
        text50 = (unit * (size_bytes // len(unit) + 1))[:size_bytes]
        ft = os.path.join(btmp, "text50.txt")
        open(ft, "wb").write(text50)
        subprocess.check_call(["/usr/bin/gzip", "-k", ft], env=clean_env)
        ft_gz = ft + ".gz"

        # Dataset B: 50 MiB mixed (alternating 64 KiB compressible text + 64 KiB fresh random)
        chunk_t = text50[:65536]
        mixed = bytearray()
        for i in range(size_bytes // 65536):
            mixed += chunk_t if (i % 2 == 0) else os.urandom(65536)
        fm = os.path.join(btmp, "mixed50.bin")
        open(fm, "wb").write(mixed)
        subprocess.check_call(["/usr/bin/gzip", "-k", fm], env=clean_env)
        fm_gz = fm + ".gz"

        print(f"{'Workload':26s} | {'ultragzip':>10s} | {'MiB/s':>8s} | {'/usr/bin/gzip':>13s} | {'Ratio':>7s}")
        print("-" * 78)
        for label, ucmd, gcmd in [
            ("50MiB text  compress -1",  [bin_path, "-1", "-c", ft], ["/usr/bin/gzip", "-1", "-c", ft]),
            ("50MiB text  compress -6",  [bin_path, "-6", "-c", ft], ["/usr/bin/gzip", "-6", "-c", ft]),
            ("50MiB text  compress -9",  [bin_path, "-9", "-c", ft], ["/usr/bin/gzip", "-9", "-c", ft]),
            ("50MiB text  decomp   -dc", [bin_path, "-dc", ft_gz],   ["/usr/bin/gzip", "-dc", ft_gz]),
            ("50MiB text  test     -t",  [bin_path, "-t", ft_gz],    ["/usr/bin/gzip", "-t", ft_gz]),
            ("50MiB mixed compress -1",  [bin_path, "-1", "-c", fm], ["/usr/bin/gzip", "-1", "-c", fm]),
            ("50MiB mixed compress -6",  [bin_path, "-6", "-c", fm], ["/usr/bin/gzip", "-6", "-c", fm]),
            ("50MiB mixed compress -9",  [bin_path, "-9", "-c", fm], ["/usr/bin/gzip", "-9", "-c", fm]),
            ("50MiB mixed decomp   -dc", [bin_path, "-dc", fm_gz],   ["/usr/bin/gzip", "-dc", fm_gz]),
            ("50MiB mixed test     -t",  [bin_path, "-t", fm_gz],    ["/usr/bin/gzip", "-t", fm_gz]),
        ]:
            ut = bench_median(ucmd, runs=5)
            gt = bench_median(gcmd, runs=5)
            mib_s = size_mb / (ut / 1000.0)
            ratio = gt / ut
            print(f"{label:26s} | {ut:7.1f} ms | {mib_s:8.1f} | {gt:10.1f} ms | {ratio:6.2f}x")


if __name__ == "__main__":
    main()
