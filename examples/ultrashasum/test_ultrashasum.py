#!/usr/bin/env python3
"""Comprehensive 150+ case differential torture suite + 100 MiB benchmark for examples/ultrashasum vs /usr/bin/shasum."""

import hashlib
import os
import shutil
import stat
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
        print(f"usage: {sys.argv[0]} <path-to-ultrashasum-bin>", file=sys.stderr)
        sys.exit(2)

    bin_path = os.path.abspath(sys.argv[1])
    if not os.path.isfile(bin_path):
        print(f"error: binary not found: {bin_path}", file=sys.stderr)
        sys.exit(2)

    ref_bin = "/usr/bin/shasum"
    passed = 0
    failed = 0

    def check(name, cond, detail=""):
        nonlocal passed, failed
        if cond:
            passed += 1
        else:
            failed += 1
            print(f"  [FAIL] {name}: {detail}")

    def diff(name, args, stdin_bytes=None, cwd=None, check_stderr=False):
        u = run_cmd([bin_path] + args, stdin_bytes=stdin_bytes, cwd=cwd)
        r = run_cmd([ref_bin] + args, stdin_bytes=stdin_bytes, cwd=cwd)
        ok = (u.returncode == r.returncode) and (u.stdout == r.stdout)
        if check_stderr:
            ok = ok and (u.stderr == r.stderr)
        detail = ""
        if not ok:
            detail = (
                f"rc=({u.returncode} vs {r.returncode}) "
                f"out=({u.stdout!r} vs {r.stdout!r}) "
                f"err=({u.stderr!r} vs {r.stderr!r})"
            )
        check(name, ok, detail)
        return u, r

    with tempfile.TemporaryDirectory(prefix="ultrashasum_test_") as tmp:
        # Prepare core fixtures
        f_empty = os.path.join(tmp, "empty.bin")
        f_abc = os.path.join(tmp, "abc.txt")
        f_nist56 = os.path.join(tmp, "nist56.txt")
        f_bin256 = os.path.join(tmp, "bin256.bin")
        f_large = os.path.join(tmp, "large200k.bin")
        f_2m = os.path.join(tmp, "big2m.bin")
        f_dash = os.path.join(tmp, "-leading-dash.txt")
        f_123 = os.path.join(tmp, "123456789.txt")
        f_space = os.path.join(tmp, "a b (c).txt")
        f_parens = os.path.join(tmp, "a)b) = c.txt")
        f_bs = os.path.join(tmp, "a\\b.txt")
        f_nl = os.path.join(tmp, "a\nb.txt")
        f_both = os.path.join(tmp, "a\\n\nb.txt")
        f_crlf = os.path.join(tmp, "crlf.txt")
        f_bits = os.path.join(tmp, "bits.txt")
        sub_dir = os.path.join(tmp, "subdir")
        os.mkdir(sub_dir)

        open(f_empty, "wb").write(b"")
        open(f_abc, "wb").write(b"abc")
        open(f_nist56, "wb").write(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")
        open(f_bin256, "wb").write(bytes(range(256)))
        large_data = (bytes(range(256)) * 800) + b"tail-bytes-for-unaligned-len!"
        open(f_large, "wb").write(large_data)
        big2m_data = (bytes((i * 73 + 19) & 0xFF for i in range(4096)) * 512) + b"end"
        open(f_2m, "wb").write(big2m_data)
        open(f_dash, "wb").write(b"dash-filename-content\n")
        open(f_123, "wb").write(b"123456789")
        open(f_space, "wb").write(b"space and parens")
        open(f_parens, "wb").write(b"tricky parens = value")
        open(f_bs, "wb").write(b"backslash filename")
        open(f_nl, "wb").write(b"newline filename")
        open(f_both, "wb").write(b"both backslash and newline")
        open(f_crlf, "wb").write(b"line1\r\nline2\rline3\r\r\nline4\n\rline5\r")
        open(f_bits, "wb").write(b"01100001 01100010\n01100011 101xyz")

        # Pre-generate padding boundary files (1, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129)
        pad_files = {}
        for sz in (1, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129):
            fp = os.path.join(tmp, f"pad_{sz}.bin")
            open(fp, "wb").write(bytes((i * 37 + sz) & 0xFF for i in range(sz)))
            pad_files[sz] = fp

        all_algos = ["1", "224", "256", "384", "512", "512224", "512256"]

        # ------------------------------------------------------------------
        # Group 1: Default algorithm (SHA-1) & option forms (15 tests)
        # ------------------------------------------------------------------
        diff("001_default_sha1_empty", [f_empty], check_stderr=True)
        diff("002_default_sha1_abc", [f_abc], check_stderr=True)
        diff("003_default_sha1_nist56", [f_nist56], check_stderr=True)
        diff("004_default_sha1_bin256", [f_bin256], check_stderr=True)
        diff("005_default_sha1_large200k", [f_large], check_stderr=True)
        diff("006_default_sha1_2m_mmap", [f_2m], check_stderr=True)
        diff("007_default_sha1_stdin_no_args", [], stdin_bytes=b"abc", check_stderr=True)
        diff("008_flag_a1_compact", ["-a1", f_abc], check_stderr=True)
        diff("009_flag_algorithm_space", ["--algorithm", "256", f_abc], check_stderr=True)
        diff("010_flag_algorithm_eq_224", ["--algorithm=224", f_abc], check_stderr=True)
        diff("011_flag_algorithm_eq_384", ["--algorithm=384", f_abc], check_stderr=True)
        diff("012_flag_algorithm_eq_512", ["--algorithm=512", f_abc], check_stderr=True)
        diff("013_flag_algorithm_eq_512224", ["--algorithm=512224", f_abc], check_stderr=True)
        diff("014_flag_algorithm_eq_512256", ["--algorithm=512256", f_abc], check_stderr=True)
        diff("015_flag_a256_compact", ["-a256", f_abc], check_stderr=True)

        # ------------------------------------------------------------------
        # Group 2: ALL 7 FIPS 180-4 algorithms x padding boundaries + binary + 2 MiB (35 tests)
        # ------------------------------------------------------------------
        for alg in all_algos:
            diff(f"alg_{alg}_empty_and_1b", ["-a", alg, f_empty, pad_files[1]], check_stderr=True)
            diff(
                f"alg_{alg}_64b_boundaries",
                ["-a", alg, pad_files[55], pad_files[56], pad_files[63], pad_files[64], pad_files[65]],
                check_stderr=True,
            )
            diff(
                f"alg_{alg}_128b_boundaries",
                ["-a", alg, pad_files[111], pad_files[112], pad_files[127], pad_files[128], pad_files[129]],
                check_stderr=True,
            )
            diff(f"alg_{alg}_bin256_and_nist56", ["-a", alg, f_bin256, f_nist56], check_stderr=True)
            diff(f"alg_{alg}_2m_mmap", ["-a", alg, f_2m], check_stderr=True)

        # ------------------------------------------------------------------
        # Group 3: Input modes (-t, -b, -U UNIVERSAL, -0 BITS) (28 tests)
        # ------------------------------------------------------------------
        diff("mode_text_short", ["-t", f_abc], check_stderr=True)
        diff("mode_text_long", ["--text", f_abc], check_stderr=True)
        diff("mode_binary_short", ["-b", f_abc], check_stderr=True)
        diff("mode_binary_long", ["--binary", f_abc], check_stderr=True)
        diff("mode_binary_dup_ok", ["-b", "-b", f_abc], check_stderr=True)
        diff("mode_text_dup_ok", ["-t", "-t", f_abc], check_stderr=True)
        diff("mode_universal_no_cr_fastpath", ["-U"], stdin_bytes=b"hello\nworld\n", check_stderr=True)
        diff("mode_universal_crlf", ["-U"], stdin_bytes=b"hello\r\nworld\r\n", check_stderr=True)
        diff("mode_universal_bare_cr", ["-U"], stdin_bytes=b"hello\rworld\r", check_stderr=True)
        diff("mode_universal_mixed", ["-U", f_crlf], check_stderr=True)
        diff("mode_universal_long_flag", ["--UNIVERSAL", "-a", "256", f_crlf], check_stderr=True)
        diff("mode_universal_sha512", ["-U", "-a", "512", f_crlf], check_stderr=True)
        big_crlf = (b"line\r\n" * 15000) + (b"mac\r" * 5000) + b"end\r\r\n"
        f_big_crlf = os.path.join(tmp, "big_crlf.txt")
        open(f_big_crlf, "wb").write(big_crlf)
        diff("mode_universal_large_file", ["-U", "-a", "256", f_big_crlf], check_stderr=True)

        # BITS mode (-0 / --01): empty, 1-bit, 7/8/9-bit, exact padding bit boundaries, all 7 algos!
        diff("mode_bits_empty", ["-0"], stdin_bytes=b"", check_stderr=True)
        diff("mode_bits_single_0", ["-0"], stdin_bytes=b"0", check_stderr=True)
        diff("mode_bits_single_1", ["-0"], stdin_bytes=b"1", check_stderr=True)
        diff("mode_bits_ignore_non01", ["--01"], stdin_bytes=b"01100001 01100010\n01100011xyz", check_stderr=True)
        diff("mode_bits_7_bits", ["-0"], stdin_bytes=b"1011010", check_stderr=True)
        diff("mode_bits_9_bits", ["-0"], stdin_bytes=b"011000011", check_stderr=True)
        diff("mode_bits_447_bits", ["-0"], stdin_bytes=b"1" * 447, check_stderr=True)
        diff("mode_bits_448_bits", ["-0"], stdin_bytes=b"1" * 448, check_stderr=True)
        for alg in all_algos:
            diff(f"mode_bits_alg_{alg}_non_byte_aligned", ["-0", "-a", alg, f_bits], check_stderr=True)

        # ------------------------------------------------------------------
        # Group 4: Output modes (--tag, filename escaping, -z/--zero) (18 tests)
        # ------------------------------------------------------------------
        for alg in all_algos:
            diff(f"tag_alg_{alg}", ["--tag", "-a", alg, f_abc], check_stderr=True)
        diff("tag_with_binary_ok", ["--tag", "-b", "-a", "256", f_abc], check_stderr=True)
        diff("tag_stdin", ["--tag", "-a", "512224"], stdin_bytes=b"abc", check_stderr=True)
        diff("name_spaces_and_parens_std", [f_space, f_parens], check_stderr=True)
        diff("name_spaces_and_parens_tag", ["--tag", f_space, f_parens], check_stderr=True)
        diff("name_backslash_std", [f_bs], check_stderr=True)
        diff("name_newline_std", [f_nl], check_stderr=True)
        diff("name_both_bs_nl_std", [f_both], check_stderr=True)
        diff("name_bs_nl_both_tag", ["--tag", "-a", "256", f_bs, f_nl, f_both], check_stderr=True)

        # -z / --zero (GNU/shasum 6.03+ NUL-terminated, no backslash escaping)
        h1_abc = hashlib.sha1(b"abc").hexdigest()
        h1_bs = hashlib.sha1(b"backslash filename").hexdigest()
        h1_nl = hashlib.sha1(b"newline filename").hexdigest()
        u_z = run_cmd([bin_path, "-z", f_abc, f_bs, f_nl])
        exp_z = (
            f"{h1_abc}  {f_abc}\0"
            f"{h1_bs}  {f_bs}\0"
            f"{h1_nl}  {f_nl}\0"
        ).encode()
        check("zero_short_flag_nul_no_escape", u_z.returncode == 0 and u_z.stdout == exp_z and u_z.stderr == b"", f"got={u_z.stdout!r} exp={exp_z!r}")
        u_z_long = run_cmd([bin_path, "--zero", "--tag", "-a", "256", f_bs])
        h256_bs = hashlib.sha256(b"backslash filename").hexdigest()
        exp_z_tag = f"SHA256 ({f_bs}) = {h256_bs}\0".encode()
        check("zero_long_flag_tag_no_escape", u_z_long.returncode == 0 and u_z_long.stdout == exp_z_tag, f"got={u_z_long.stdout!r} exp={exp_z_tag!r}")
        u_z_stdin = run_cmd([bin_path, "-z"], stdin_bytes=b"abc")
        check("zero_stdin", u_z_stdin.returncode == 0 and u_z_stdin.stdout == f"{h1_abc}  -\0".encode(), f"got={u_z_stdin.stdout!r}")

        # ------------------------------------------------------------------
        # Group 5: CLI edge cases, bundling, errors, help, version (24 tests)
        # ------------------------------------------------------------------
        diff("cli_stdin_explicit_dash", ["-"], stdin_bytes=bytes(range(256)), check_stderr=True)
        diff("cli_stdin_empty", [], stdin_bytes=b"", check_stderr=True)
        diff("cli_mixed_file_dash_file", [f_abc, "-", f_empty], stdin_bytes=b"hello stdin\n", check_stderr=True)
        diff("cli_double_dash_leading_hyphen", ["--", "-leading-dash.txt"], cwd=tmp, check_stderr=True)
        diff("cli_bundle_ba256", ["-ba256", f_abc], check_stderr=True)
        diff("cli_bundle_Ua512", ["-Ua512", f_crlf], check_stderr=True)
        diff("cli_bundle_0a224", ["-0a224", f_bits], check_stderr=True)
        diff("cli_version_short", ["-v"], check_stderr=True)
        diff("cli_version_long", ["--version"], check_stderr=True)
        u_h = run_cmd([bin_path, "-h"])
        u_hl = run_cmd([bin_path, "--help"])
        check("cli_help_short_and_long", u_h.returncode == 0 and u_hl.returncode == 0 and b"Usage: shasum" in u_h.stdout and u_h.stdout == u_hl.stdout)

        missing = os.path.join(tmp, "does_not_exist.bin")
        diff("cli_missing_file_continues", [missing, f_abc], check_stderr=True)
        diff("cli_dir_without_r_continues", [sub_dir, f_abc], check_stderr=True)

        # Unreadable file (chmod 000) — only meaningful if not running as root
        if os.geteuid() != 0:
            f_unr = os.path.join(tmp, "unreadable.txt")
            open(f_unr, "wb").write(b"secret")
            os.chmod(f_unr, 0)
            try:
                diff("cli_unreadable_file_continues", [f_unr, f_abc], check_stderr=True)
            finally:
                os.chmod(f_unr, stat.S_IRUSR | stat.S_IWUSR)
        else:
            check("cli_unreadable_file_continues", True)

        # Invalid options & conflicting flags — exact exit code + stderr parity!
        diff("err_unknown_long_opt", ["--bogus-flag"], check_stderr=True)
        diff("err_unknown_short_opt", ["-X"], check_stderr=True)
        diff("err_a_missing_arg", ["-a"], check_stderr=True)
        diff("err_a_zero", ["-a", "0", f_abc], check_stderr=True)
        diff("err_a_999", ["-a", "999", f_abc], check_stderr=True)
        diff("err_a_non_numeric", ["-a", "md5", f_abc], check_stderr=True)
        diff("err_ambiguous_bt", ["-bt", f_abc], check_stderr=True)
        diff("err_ambiguous_bU", ["-bU", f_abc], check_stderr=True)
        diff("err_ambiguous_U0", ["-U", "-0", f_abc], check_stderr=True)
        diff("err_q_without_c", ["-q", f_abc], check_stderr=True)
        diff("err_s_without_c", ["-s", f_abc], check_stderr=True)
        diff("err_w_without_c", ["-w", f_abc], check_stderr=True)
        diff("err_strict_without_c", ["--strict", f_abc], check_stderr=True)
        diff("err_ignore_missing_without_c", ["--ignore-missing", f_abc], check_stderr=True)
        diff("err_tag_with_text", ["--tag", "-t", f_abc], check_stderr=True)
        diff("err_tag_with_universal", ["--tag", "-U", f_abc], check_stderr=True)
        diff("err_tag_with_bits", ["--tag", "-0", f_abc], check_stderr=True)

        # ------------------------------------------------------------------
        # Group 6: -c / --check mode comprehensive parity (40 tests)
        # ------------------------------------------------------------------
        # 6a. Standard roundtrip across ALL 7 algos
        for alg in all_algos:
            sums = run_cmd([ref_bin, "-a", alg, f_empty, f_abc, f_bin256, f_large]).stdout
            extra = ["-a", alg] if alg in ("512224", "512256") else []
            diff(f"check_std_alg_{alg}", extra + ["-c"], stdin_bytes=sums, check_stderr=True)

        # 6b. BSD --tag roundtrip across ALL 7 algos (NO -a needed even for 512/224 & 512/256!)
        for alg in all_algos:
            sums = run_cmd([ref_bin, "-a", alg, "--tag", f_empty, f_abc, f_bin256]).stdout
            diff(f"check_tag_alg_{alg}", ["-c"], stdin_bytes=sums, check_stderr=True)

        # 6c. Mode markers: *, ' ', U, ^
        sums_modes = (
            run_cmd([ref_bin, "-b", f_abc]).stdout
            + run_cmd([ref_bin, "-t", f_bin256]).stdout
            + run_cmd([ref_bin, "-U", f_crlf]).stdout
            + run_cmd([ref_bin, "-0", f_bits]).stdout
        )
        diff("check_all_4_mode_markers", ["-c"], stdin_bytes=sums_modes, check_stderr=True)

        # 6d. Special filenames (spaces, parens, backslashes, newlines) in std AND --tag
        sums_spec_std = run_cmd([ref_bin, f_space, f_parens, f_bs, f_nl, f_both]).stdout
        sums_spec_tag = run_cmd([ref_bin, "--tag", "-a", "256", f_space, f_parens, f_bs, f_nl, f_both]).stdout
        diff("check_special_filenames_std", ["-c"], stdin_bytes=sums_spec_std, check_stderr=True)
        diff("check_special_filenames_tag", ["-c"], stdin_bytes=sums_spec_tag, check_stderr=True)

        # 6e. Uppercase hex, leading spaces/tabs, tab separator, # comments
        h256_abc = hashlib.sha256(b"abc").hexdigest()
        h1_empty = hashlib.sha1(b"").hexdigest()
        chk_misc = (
            f"# header comment\n"
            f"  \t{h256_abc.upper()}  {f_abc}\n"
            f"{h1_empty.upper()}\t*{f_empty}\n"
            f"# footer comment\n"
        ).encode()
        diff("check_upper_leading_ws_tab_comments", ["-c", "--strict"], stdin_bytes=chk_misc, check_stderr=True)

        # 6f. Blank & malformed lines: default, -w, --strict, -s --strict, 2 bad lines, no valid lines
        h1_line = run_cmd([ref_bin, f_abc]).stdout.decode()
        diff("check_1_blank_line_default", ["-c"], stdin_bytes=(h1_line + "\n").encode(), check_stderr=True)
        diff("check_1_blank_line_warn", ["-c", "-w"], stdin_bytes=(h1_line + "\n").encode(), check_stderr=True)
        diff("check_1_blank_line_strict", ["-c", "--strict"], stdin_bytes=(h1_line + "\n").encode(), check_stderr=True)
        diff("check_1_blank_line_status_strict", ["-cs", "--strict"], stdin_bytes=(h1_line + "\n").encode(), check_stderr=True)
        diff("check_2_bad_lines_plural_warn", ["-cw"], stdin_bytes=(h1_line + "bad1\n # not a comment\n").encode(), check_stderr=True)
        diff("check_only_comments_no_valid", ["-c"], stdin_bytes=b"# comment only\n", check_stderr=True)
        diff("check_empty_sumfile", ["-c"], stdin_bytes=b"", check_stderr=True)

        # 6g. Mismatches (1 singular vs 2 plural), missing target, directory target
        bad1 = f"{'0' * 40}  {f_abc}\n{h1_empty}  {f_empty}\n".encode()
        bad2 = f"{'0' * 40}  {f_abc}\n{'f' * 40}  {f_empty}\n".encode()
        diff("check_1_mismatch_singular", ["-c"], stdin_bytes=bad1, check_stderr=True)
        diff("check_2_mismatches_plural", ["-c"], stdin_bytes=bad2, check_stderr=True)
        diff("check_1_missing_target", ["-c"], stdin_bytes=f"{h1_abc}  {missing}\n".encode(), check_stderr=True)
        diff("check_missing_and_dir_and_mismatch", ["-c"], stdin_bytes=f"{'a'*40}  {missing}\n{'a'*40}  {sub_dir}\n{'0'*40}  {f_abc}\n".encode(), check_stderr=True)

        # 6h. --quiet / -q and --status / -s
        sums_ok_file = os.path.join(tmp, "ok.sha1")
        open(sums_ok_file, "wb").write(run_cmd([ref_bin, f_empty, f_abc]).stdout)
        diff("check_quiet_all_ok", ["-cq", sums_ok_file], check_stderr=True)
        diff("check_quiet_with_fail", ["-c", "--quiet"], stdin_bytes=bad1, check_stderr=True)
        diff("check_status_all_ok", ["-cs", sums_ok_file], check_stderr=True)
        diff("check_status_with_fail", ["-c", "--status"], stdin_bytes=bad1, check_stderr=True)
        diff("check_status_with_missing", ["-cs"], stdin_bytes=f"{'a'*40}  {missing}\n".encode(), check_stderr=True)

        # 6i. --ignore-missing combinations
        diff("check_ignore_missing_1_ok_1_miss", ["-c", "--ignore-missing"], stdin_bytes=(h1_line + f"{'a'*40}  {missing}\n").encode(), check_stderr=True)
        diff("check_ignore_missing_1_fail_1_miss", ["-c", "--ignore-missing"], stdin_bytes=f"{'0'*40}  {f_abc}\n{'a'*40}  {missing}\n".encode(), check_stderr=True)
        diff("check_ignore_missing_all_miss", ["-c", "--ignore-missing"], stdin_bytes=f"{'a'*40}  {missing}\n".encode(), check_stderr=True)
        diff("check_ignore_missing_all_miss_status", ["-cs", "--ignore-missing"], stdin_bytes=f"{'a'*40}  {missing}\n".encode(), check_stderr=True)

        # 6j. Edge cases: 512224 without -a (must fail as 224), tag short digest, multiple checkfiles, missing checkfile
        sums_512224 = run_cmd([ref_bin, "-a", "512224", f_abc]).stdout
        diff("check_512224_without_a_fails", ["-c"], stdin_bytes=sums_512224, check_stderr=True)
        diff("check_tag_short_digest_fails", ["-c", "-w"], stdin_bytes=f"SHA256 ({f_abc}) = {'0'*40}\n".encode(), check_stderr=True)
        sums_ok2_file = os.path.join(tmp, "ok2.sha256")
        open(sums_ok2_file, "wb").write(run_cmd([ref_bin, "-a", "256", f_bin256]).stdout)
        diff("check_multiple_sumfiles", ["--check", sums_ok_file, sums_ok2_file], check_stderr=True)
        diff("check_explicit_dash_stdin", ["-c", "-"], stdin_bytes=run_cmd([ref_bin, f_abc]).stdout, check_stderr=True)
        u_no_chk = run_cmd([bin_path, "-c", os.path.join(tmp, "no_such_sums.txt")])
        check("check_missing_sumfile_errors", u_no_chk.returncode == 1 and b"No such file or directory" in u_no_chk.stderr, f"rc={u_no_chk.returncode} err={u_no_chk.stderr!r}")

        # ------------------------------------------------------------------
        # Group 7: UltraLang Extensions (--crc32, --hex, -r recursive) (5 tests)
        # ------------------------------------------------------------------
        crc_files = [(f_empty, b""), (f_abc, b"abc"), (f_123, b"123456789"), (f_bin256, bytes(range(256))), (f_large, large_data)]
        u_crc = run_cmd([bin_path, "--crc32"] + [p for p, _ in crc_files])
        exp_crc = "".join(f"{zlib.crc32(d) & 0xffffffff} {len(d)} {p}\n" for p, d in crc_files).encode()
        check("ext_crc32_decimal", u_crc.returncode == 0 and u_crc.stdout == exp_crc, f"got={u_crc.stdout!r}")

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
        check("ext_crc32_hex_leading_zero", u_hex.returncode == 0 and u_hex.stdout == exp_hex, f"got={u_hex.stdout!r}")

        u_crc_stdin = run_cmd([bin_path, "--crc32"], stdin_bytes=b"123456789")
        check("ext_crc32_stdin", u_crc_stdin.returncode == 0 and u_crc_stdin.stdout == f"{zlib.crc32(b'123456789') & 0xffffffff} 9 -\n".encode())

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
        u_rec1 = run_cmd([bin_path, "-r", tree])
        r_rec1 = run_cmd([ref_bin] + sorted_paths)
        u_rec256 = run_cmd([bin_path, "-r", "-a", "256", tree + "/"])
        r_rec256 = run_cmd([ref_bin, "-a", "256"] + sorted_paths)
        check("ext_recursive_sha1_and_sha256", u_rec1.returncode == 0 and u_rec1.stdout == r_rec1.stdout and u_rec256.stdout == r_rec256.stdout)

        u_rec_crc = run_cmd([bin_path, "-r", "--crc32", tree])
        exp_rec_crc = "".join(f"{zlib.crc32(tree_files[p]) & 0xffffffff} {len(tree_files[p])} {p}\n" for p in sorted_paths).encode()
        check("ext_recursive_crc32", u_rec_crc.returncode == 0 and u_rec_crc.stdout == exp_rec_crc)

        total = passed + failed
        print(f"\nDifferential torture suite: {passed}/{total} passed")
        if failed > 0:
            sys.exit(1)

        # ------------------------------------------------------------------
        # Head-to-head 100 MiB Throughput Benchmark (5-run median)
        # ------------------------------------------------------------------
        print("\n=== 100 MiB Throughput Benchmark (5-run median) ===")
        bench_size = 100 * 1024 * 1024  # 100 MiB
        bench_mb = bench_size / (1024 * 1024)
        f_100m = os.path.join(tmp, "bench_100mb.bin")

        base_chunk = bytearray(os.urandom(1024 * 1024))
        py_crc = 0
        with open(f_100m, "wb") as fp:
            for i in range(100):
                base_chunk[0] = i & 0xFF
                fp.write(base_chunk)
                py_crc = zlib.crc32(base_chunk, py_crc)
        exp_crc32 = py_crc & 0xFFFFFFFF

        def bench(cmd, runs=5):
            warm = run_cmd(cmd)
            assert warm.returncode == 0, f"bench cmd failed: {cmd}: {warm.stderr!r}"
            times = []
            for _ in range(runs):
                t0 = time.perf_counter()
                res = run_cmd(cmd)
                dt = time.perf_counter() - t0
                assert res.returncode == 0
                times.append(dt)
            return statistics.median(times), warm.stdout.decode().strip()

        for alg, label in [("1", "pure UltraLang"), ("224", "pure UltraLang"), ("256", "HW mem_sha256"), ("512", "pure UltraLang")]:
            ut, uo = bench([bin_path, "-a", alg, f_100m], runs=5)
            rt, ro = bench([ref_bin, "-a", alg, f_100m], runs=5)
            assert uo == ro, f"100 MiB SHA-{alg} mismatch: {uo!r} != {ro!r}"
            print(
                f"  SHA-{alg:3s} ({label:14s}) | "
                f"ultrashasum: {ut * 1000:7.2f} ms ({bench_mb / ut:7.1f} MiB/s) | "
                f"/usr/bin/shasum: {rt * 1000:7.2f} ms ({bench_mb / rt:7.1f} MiB/s) | "
                f"ratio: {rt / ut:.2f}x"
            )

        u_crc_t, u_crc_out = bench([bin_path, "--crc32", f_100m], runs=5)
        u_crc_val = int(u_crc_out.split()[0])
        u_crc_sz = int(u_crc_out.split()[1])
        assert u_crc_val == exp_crc32 and u_crc_sz == bench_size
        print(
            f"  CRC-32  (HW mem_crc32   ) | "
            f"ultrashasum: {u_crc_t * 1000:7.2f} ms ({bench_mb / u_crc_t:7.1f} MiB/s) | "
            f"(EXACT parity vs zlib)"
        )


if __name__ == "__main__":
    main()
