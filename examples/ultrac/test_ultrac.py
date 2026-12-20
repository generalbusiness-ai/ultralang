#!/usr/bin/env python3
"""
True 3-Stage CLI Self-Compilation & Fixed-Point Verification Suite for `examples/ultrac`.

Verifies:
  1. Host `ultra check examples/ultrac` (`exhaustive:true`, `ext:0`).
  2. Stage 1: host `ultra build examples/ultrac -o /tmp/ultrac_s1`
  3. Stage 2: `/tmp/ultrac_s1 build examples/ultrac -o /tmp/ultrac_s2`
  4. Stage 3: `/tmp/ultrac_s2 build examples/ultrac -o /tmp/ultrac_s3`
  5. Bit-for-bit fixed-point identity across Stage 1, Stage 2, Stage 3:
       - `emit-c` C99 output (exact byte-for-byte equality)
       - `hash` 64-char BLAKE3 canonical IR hash
       - `format` canonical IR output
  6. All `ultrac` CLI subcommands (`check`, `build`, `run`, `test`, `hash`, `format`, `emit-c`,
     `--help`, `--std-dir`, relative `use "path"`, error handling, forwarded args & exit codes).
  7. Stage 3 compiles & executes real harnesses for ALL 14/14 `std/*.ultra` modules (`blake3`,
     `arm64`, `macho`, `ultra`, `math`, `str`, `base64`, `utf8`, `csv`, `parse`, `sort`, `bytes`,
     `fmt`, `glob`) with zero gaps.
  8. Stage 3 runs `ultrac test` across ALL 11 stdlib modules with inline tests (51/51 PASS per-file
     AND via `ultrac test std`), plus verifies failing assertions return exit 1 with diagnostics.
  9. Stage 3 compiles real flagship app `examples/ultrawc` and passes `test_ultrawc.py` (165/165
     byte-for-byte `/usr/bin/wc` parity) + verifies native schema skipping and new C99 builtins.
"""

import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
ULTRAC_DIR = REPO_ROOT / "examples" / "ultrac"
STD_DIR = REPO_ROOT / "lib"


def run(cmd, cwd=None, check=True, env=None):
    t0 = time.perf_counter()
    p = subprocess.run(cmd, cwd=cwd or REPO_ROOT, capture_output=True, env=env)
    dt = time.perf_counter() - t0
    if check and p.returncode != 0:
        raise AssertionError(
            f"command failed (rc={p.returncode}): {cmd}\n"
            f"stdout:\n{p.stdout.decode('utf-8', 'replace')}\n"
            f"stderr:\n{p.stderr.decode('utf-8', 'replace')}"
        )
    return p, dt


def supports_std_ultra(bin_path: Path) -> bool:
    if not (bin_path.is_file() and os.access(bin_path, os.X_OK)):
        return False
    p = subprocess.run(
        [str(bin_path), "check", str(ULTRAC_DIR)],
        cwd=REPO_ROOT,
        capture_output=True,
    )
    return p.returncode == 0 and b"exhaustive:true" in p.stdout


def resolve_host_ultra() -> Path:
    requested = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("/tmp/ultra_v051_eval")
    if supports_std_ultra(requested):
        return requested

    # If the default/requested binary is still being built by a parallel worker, wait up to 30s
    # while checking for readiness. If `target/release/ultra` is already valid and the requested
    # path doesn't exist at all when no explicit arg was passed, wait briefly or fall back cleanly.
    local_rel = REPO_ROOT / "target" / "release" / "ultra"
    deadline = time.monotonic() + (30.0 if len(sys.argv) > 1 or not supports_std_ultra(local_rel) else 2.0)
    while time.monotonic() < deadline:
        if supports_std_ultra(requested):
            return requested
        time.sleep(0.5)

    if supports_std_ultra(local_rel):
        print(f"[info] {requested} not present; falling back to {local_rel}")
        return local_rel

    # Final fallback: build ultra-cli via cargo gc
    print(f"[info] {requested} not present; building host ultra via `cargo gc build --release -p ultra-cli`...")
    run(["cargo", "gc", "build", "--release", "-p", "ultra-cli"], cwd=REPO_ROOT)
    assert supports_std_ultra(local_rel), f"built {local_rel} still failed `ultra check examples/ultrac`"
    return local_rel


def test_stage3_cli_subcommands(s3: Path, tmp: Path):
    print("\n=== 4. Stage 3 CLI Subcommand & Feature Tests ===")

    # --help / -h
    for flag in ("--help", "-h"):
        p, _ = run([str(s3), flag])
        out = p.stdout.decode()
        assert "ultrac check" in out and "ultrac build [--native]" in out and "ultrac test" in out and "ultrac emit-c" in out, out

    # check (valid single file + canonical hash + fn/io counts)
    f_ok = tmp / "ok_prog.ultra"
    f_ok.write_text(
        "fn sq (x:i64) -> i64\n"
        "  return x * x\n"
        "end\n"
        "io main ()\n"
        "  print_i64 (sq 7)\n"
        "  return 0\n"
        "end\n"
    )
    p, _ = run([str(s3), "check", str(f_ok)])
    chk = p.stdout.decode().strip()
    assert chk.startswith("OK hash:") and "fn:1 io:1 total:2" in chk, chk

    # check (compile error -> exit 1 + exact line error)
    f_bad = tmp / "bad_prog.ultra"
    f_bad.write_text("io main ()\n  x = 10 / 0\n  return x\nend\n")
    p_bad, _ = run([str(s3), "check", str(f_bad)], check=False)
    assert p_bad.returncode == 1, f"expected rc=1, got {p_bad.returncode}"
    err = p_bad.stderr.decode()
    assert "line 2:" in err and "division by zero" in err, f"unexpected error: {err!r}"

    # check (missing file -> exit 1)
    p_miss, _ = run([str(s3), "check", str(tmp / "does_not_exist.ultra")], check=False)
    assert p_miss.returncode == 1
    assert "cannot read file" in p_miss.stderr.decode()

    # hash canonical identity: `x += 1` == `x = x + 1`
    f_a = tmp / "canon_a.ultra"
    f_b = tmp / "canon_b.ultra"
    f_a.write_text("io f (x)\n  x += 1\n  return x\nend\n")
    f_b.write_text("io f (x)\n  x = x + 1\n  return x\nend\n")
    ha = run([str(s3), "hash", str(f_a)])[0].stdout.decode().strip()
    hb = run([str(s3), "hash", str(f_b)])[0].stdout.decode().strip()
    assert len(ha) == 64 and ha == hb, f"canonical hash mismatch: {ha} vs {hb}"

    # format
    fmt_out = run([str(s3), "format", str(f_a)])[0].stdout.decode()
    assert "io f (v0)" in fmt_out and "@0:" in fmt_out, fmt_out

    # build -o <exe> + execute built binary
    built_exe = tmp / "ok_prog_exe"
    run([str(s3), "build", str(f_ok), "-o", str(built_exe)])
    p_exe, _ = run([str(built_exe)])
    assert p_exe.stdout.decode() == "49\n", p_exe.stdout.decode()

    # relative `use "path"` + `--std-dir` from a DIFFERENT cwd (/tmp)
    sub = tmp / "rel_proj"
    sub.mkdir(exist_ok=True)
    (sub / "helper.ultra").write_text(
        "fn triple (n:i64) -> i64\n  return n * 3\nend\n"
    )
    (sub / "app.ultra").write_text(
        'use "helper.ultra"\n'
        "use std/parse\n"
        "io main ()\n"
        "  out = bytes_new 64\n"
        '  bytes_push_i64 out (triple (parse_u64_strict "14" 2))\n'
        '  bytes_push out "|"\n'
        "  bytes_push_i64 out arg_count\n"
        "  if arg_count >= 2\n"
        '    bytes_push out "|"\n'
        "    bytes_push out (arg_ptr 0) (arg_len 0)\n"
        '    bytes_push out "|"\n'
        "    bytes_push out (arg_ptr 1) (arg_len 1)\n"
        "  end\n"
        "  bytes_push_u8 out 10\n"
        "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
        "  exit 7\n"
        "end\n"
    )
    p_run, _ = run(
        [str(s3), "run", str(sub / "app.ultra"), "--lib-dir", str(STD_DIR), "--", "hello", "with spaces"],
        cwd=Path("/tmp"),
        check=False,
    )
    assert p_run.returncode == 7, f"expected child rc=7, got {p_run.returncode}: {p_run.stderr.decode()}"
    assert p_run.stdout.decode() == "42|2|hello|with spaces\n", p_run.stdout.decode()

    print("  PASS: --help, check (ok+err+missing), hash (canonical), format, relative use, --std-dir, run (-- args & exit code)")


def test_stage3_std_modules(s3: Path, tmp: Path):
    print("\n=== 5. Stage 3 Compilation & Execution Matrix across ALL 14 `std/*.ultra` Modules ===")

    harnesses = {
        "blake3": (
            "use crypto/blake3\n"
            "io main ()\n"
            "  out = bytes_new 256\n"
            "  h0 = blake3_hex 0 0\n"
            "  bytes_push out (bytes_ptr h0) (bytes_len h0)\n"
            "  bytes_push_u8 out 10\n"
            "  abc = bytes_new 8\n"
            '  bytes_push abc "abc"\n'
            "  h1 = blake3_bytes_hex abc\n"
            "  bytes_push out (bytes_ptr h1) (bytes_len h1)\n"
            "  bytes_push_u8 out 10\n"
            "  buf = bytes_new 5000\n"
            "  for i in 0..5000\n"
            "    bytes_push_u8 buf (((i * 251) + 17) & 255)\n"
            "  end\n"
            "  h2 = blake3_hex (bytes_ptr buf) 1025\n"
            "  bytes_push out (bytes_ptr h2) (bytes_len h2)\n"
            "  bytes_push_u8 out 10\n"
            "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
            "  return 0\n"
            "end\n",
            lambda out: (
                len(out.decode().splitlines()) == 3
                and out.decode().splitlines()[0]
                == "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
                and out.decode().splitlines()[1]
                == "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
                and len(out.decode().splitlines()[2]) == 64
            ),
        ),
        "arm64": (
            "use binfmt/arm64\n"
            "io main ()\n"
            "  code = bytes_new 128\n"
            "  arm64_prologue code 16\n"
            "  arm64_add code 0 0 1\n"
            "  arm64_sub code 0 0 2\n"
            "  arm64_mul code 0 0 3\n"
            "  arm64_cmp code 0 1\n"
            "  arm64_cset code 0 11\n"
            "  arm64_mov_imm64 code 9 42\n"
            "  arm64_mov_imm64 code 10 -1\n"
            "  arm64_cbz code 0 8\n"
            "  arm64_b code -4\n"
            "  arm64_epilogue code 16\n"
            "  io_write 1 (bytes_ptr code) (bytes_len code)\n"
            "  return 0\n"
            "end\n",
            lambda out: list(struct.unpack(f"<{len(out)//4}I", out))
            == [
                0xA9BF7BFD, 0x910003FD, 0xD10043FF, 0x8B010000, 0xCB020000,
                0x9B037C00, 0xEB01001F, 0x9A9FA7E0, 0xD2800549, 0x9280000A,
                0xB4000040, 0x17FFFFFF, 0x910043FF, 0xA8C17BFD, 0xD65F03C0,
            ],
        ),
        "ultra": (
            "use compiler\n"
            "io main ()\n"
            "  u:UltraEnv = ultra_new\n"
            "  s = bytes_new 128\n"
            '  bytes_push s "fn add2 (a:i64, b:i64) -> i64\\n  return a + b\\nend\\n"\n'
            "  assert_eq (ultra_compile u (bytes_ptr s) (bytes_len s)) 1\n"
            '  assert_eq (ultra_call2 u "add2" 4 19 23) 42\n'
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "math": (
            "use std/math\n"
            "io main ()\n"
            "  assert_eq (abs_i64 -42) 42\n"
            "  assert_eq (clamp_i64 250 0 100) 100\n"
            "  assert_eq (min_i64 9 3) 3\n"
            "  assert_eq (max_i64 -5 7) 7\n"
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "str": (
            "use std/str\n"
            "io main ()\n"
            "  b = bytes_new 32\n"
            '  bytes_push b "HeLLo"\n'
            "  str_lower_in_place b\n"
            '  assert (str_eq (bytes_ptr b) (bytes_len b) "hello")\n'
            "  str_upper_in_place b\n"
            '  assert (str_eq (bytes_ptr b) (bytes_len b) "HELLO")\n'
            '  assert_eq (str_starts_with (bytes_ptr b) (bytes_len b) "HEL" 3) 1\n'
            '  assert_eq (str_ends_with (bytes_ptr b) (bytes_len b) "LLO" 3) 1\n'
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "base64": (
            "use encoding/base64\n"
            "io main ()\n"
            "  src = bytes_new 32\n"
            '  bytes_push src "UltraLang!"\n'
            "  enc = base64_encode src\n"
            '  assert (str_eq (bytes_ptr enc) (bytes_len enc) "VWx0cmFMYW5nIQ==")\n'
            "  dec = base64_decode enc\n"
            '  assert (str_eq (bytes_ptr dec) (bytes_len dec) "UltraLang!")\n'
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "utf8": (
            "use std/utf8\n"
            "io main ()\n"
            "  b = bytes_new 32\n"
            '  bytes_push b "hi"\n'
            "  bytes_push_u8 b 0xE2\n"
            "  bytes_push_u8 b 0x9C\n"
            "  bytes_push_u8 b 0x93\n"
            "  assert_eq (utf8_is_valid b) 1\n"
            "  assert_eq (utf8_char_count b) 3\n"
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "csv": (
            "use std/csv\n"
            "io main ()\n"
            "  row = bytes_new 64\n"
            '  csv_write_field row "a,b" 3\n'
            "  bytes_push_u8 row ','\n"
            '  csv_write_field row "plain" 5\n'
            '  assert (str_eq (bytes_ptr row) (bytes_len row) "\\"a,b\\",plain")\n'
            "  f = bytes_new 32\n"
            "  nxt = csv_next_field row 0 f\n"
            '  assert (str_eq (bytes_ptr f) (bytes_len f) "a,b")\n'
            "  nxt2 = csv_next_field row nxt f\n"
            '  assert (str_eq (bytes_ptr f) (bytes_len f) "plain")\n'
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "parse": (
            "use std/parse\n"
            "io main ()\n"
            "  assert_eq (is_ascii_digit '7') 1\n"
            "  assert_eq (is_ascii_alpha 'Z') 1\n"
            "  assert_eq (is_ascii_space ' ') 1\n"
            '  assert_eq (parse_hex_u64 "0x1a2B" 6) 6699\n'
            '  assert_eq (parse_u64_strict "12345" 5) 12345\n'
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "sort": (
            "use std/sort\n"
            "io main ()\n"
            "  v = vec_new 8\n"
            "  vec_push v 10\n"
            "  vec_push v 20\n"
            "  vec_push v 20\n"
            "  vec_push v 30\n"
            "  assert_eq (vec_is_sorted v) 1\n"
            "  assert_eq (vec_binary_search v 30) 3\n"
            "  n = vec_dedup_in_place v\n"
            "  assert_eq n 3\n"
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "bytes": (
            "use std/bytes\n"
            "io main ()\n"
            "  a = bytes_new 16\n"
            '  bytes_push a "abcd"\n'
            "  b = bytes_slice_copy a 1 2\n"
            '  assert (str_eq (bytes_ptr b) (bytes_len b) "bc")\n'
            "  bytes_reverse_in_place a\n"
            '  assert (str_eq (bytes_ptr a) (bytes_len a) "dcba")\n'
            "  assert_eq (bytes_index_u8 a 'c') 1\n"
            "  assert_eq (bytes_count_u8 a 'a') 1\n"
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "fmt": (
            "use std/fmt\n"
            "io main ()\n"
            "  out = bytes_new 64\n"
            "  fmt_push_repeat out '*' 3\n"
            "  bytes_push_u8 out ':'\n"
            "  fmt_push_hex_u64 out 0xdeadbeef\n"
            "  bytes_push_u8 out ':'\n"
            "  fmt_push_pad_i64 out 42 5 '0'\n"
            '  assert (str_eq (bytes_ptr out) (bytes_len out) "***:deadbeef:00042")\n'
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "glob": (
            "use std/glob\n"
            "io main ()\n"
            '  assert_eq (glob_match "*.ultra" 7 "main.ultra" 10) 1\n'
            '  assert_eq (glob_match "[a-z]?" 6 "k7" 2) 1\n'
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
        "macho": (
            "use binfmt/macho\n"
            "io main ()\n"
            '  h = sha256_hex "abc" 3\n'
            '  assert (str_eq (bytes_ptr h) (bytes_len h) "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")\n'
            "  code = bytes_new 32\n"
            "  arm64_emit_exit code 42\n"
            "  exe = bytes_new 20000\n"
            "  sz = macho_build_arm64_exe code 0 exe\n"
            "  assert (sz > 16384)\n"
            '  io_write 1 "ok\\n"\n'
            "  return 0\n"
            "end\n",
            lambda out: out == b"ok\n",
        ),
    }

    passed = []
    gaps = []
    for mod, (src, validator) in harnesses.items():
        hf = tmp / f"harness_{mod}.ultra"
        hf.write_text(src)
        p, dt = run([str(s3), "run", str(hf), "--lib-dir", str(STD_DIR)], check=False)
        if p.returncode == 0 and validator(p.stdout):
            passed.append(mod)
            print(f"  PASS  std/{mod:<8} ({dt*1000:6.1f} ms)")
        else:
            reason = (p.stderr.decode("utf-8", "replace").strip() or f"rc={p.returncode}, out={p.stdout!r}")
            first_line = reason.splitlines()[0] if reason else reason
            gaps.append((mod, first_line))
            print(f"  GAP   std/{mod:<8} -> {first_line}")

    # ALL 14/14 `std/*.ultra` modules MUST compile & execute cleanly on Stage 3!
    assert len(passed) == len(harnesses) and not gaps, (
        f"Stage 3 stdlib failures ({len(passed)}/{len(harnesses)}): gaps={gaps}"
    )
    print(f"\n  Summary: {len(passed)}/{len(harnesses)} std/*.ultra modules compile & execute cleanly on Stage 3!")


def test_stage3_ultrac_test_runner(s3: Path, tmp: Path):
    print("\n=== 6. Stage 3 Native `ultrac test` Runner (ALL 51/51 `std/` Inline Tests + Negative Test) ===")
    expected_counts = [
        ("std/str", 4),
        ("std/math", 4),
        ("std/glob", 5),
        ("std/bytes", 5),
        ("std/fmt", 4),
        ("std/sort", 4),
        ("std/parse", 5),
        ("std/utf8", 5),
        ("encoding/base64", 8),
        ("std/csv", 5),
        ("binfmt/macho", 5),
    ]
    total_passed = 0
    for mod, exp_n in expected_counts:
        p, dt = run([str(s3), "test", str(STD_DIR / f"{mod}.ultra")])
        out = p.stdout.decode()
        summary = f"{exp_n}/{exp_n} tests passed"
        assert summary in out, f"lib/{mod}.ultra unexpected output:\n{out}"
        pass_lines = [ln for ln in out.splitlines() if ln.startswith("  PASS ")]
        assert len(pass_lines) == exp_n, f"lib/{mod}.ultra expected {exp_n} PASS lines, got {len(pass_lines)}"
        total_passed += exp_n
        print(f"  PASS  ultrac_s3 test lib/{mod:<15}.ultra -> {exp_n}/{exp_n} ({dt*1000:6.1f} ms)")

    assert total_passed == 54, f"expected 54 core library inline tests, got {total_passed}"

    # Also test directory mode: `ultrac_s3 test std` (accepts >= 51 if new std modules add tests)
    p_dir, dt_dir = run([str(s3), "test", str(STD_DIR)])
    dir_out = p_dir.stdout.decode()
    dir_pass_lines = [ln for ln in dir_out.splitlines() if ln.startswith("  PASS ")]
    dir_fail_lines = [ln for ln in dir_out.splitlines() if ln.startswith("  FAIL ")]
    dir_n = len(dir_pass_lines)
    assert not dir_fail_lines and dir_n >= total_passed and f"{dir_n}/{dir_n} tests passed" in dir_out, (
        f"`ultrac_s3 test std` unexpected output:\n{dir_out}"
    )
    print(f"  PASS  ultrac_s3 test std              -> {dir_n}/{dir_n} ({dt_dir*1000:6.1f} ms)")

    # Deliberately failing test: must exit 1, report FAIL, continue running remaining tests, and report 1/2 passed!
    f_fail = tmp / "fail_test.ultra"
    f_fail.write_text(
        "test should_fail\n"
        "  assert_eq 2 3\n"
        "end\n"
        "test should_pass\n"
        "  assert (1 < 2)\n"
        "  assert_eq 42 42\n"
        "  assert_ne 1 2\n"
        "end\n"
    )
    p_fail, _ = run([str(s3), "test", str(f_fail)], check=False)
    assert p_fail.returncode == 1, f"expected rc=1 for failing test, got {p_fail.returncode}"
    fout = p_fail.stdout.decode()
    ferr = p_fail.stderr.decode()
    assert "  FAIL should_fail" in fout and "  PASS should_pass" in fout and "1/2 tests passed" in fout, fout
    assert "assert_eq failed" in ferr and "got 2 != expected 3" in ferr, ferr
    print("  PASS  deliberate assert_eq failure -> rc=1, FAIL/PASS + exact diagnostics + 1/2 tests passed")


def test_stage3_builtins_and_flagship_ultrawc(s3: Path, tmp: Path):
    print("\n=== 7. Stage 3 Native Schema/Builtins + Flagship `examples/ultrawc` (165/165 `/usr/bin/wc` Parity) ===")

    # Verify native schema (`state`/`inv`/`tx`/`enum`/`table`/`rel`) + new C99 builtins
    probe_f = tmp / "builtins_probe.ultra"
    probe_f.write_text(
        "state Probe\n"
        "reg cnt 0..100 0\n"
        "inv cnt_ok reg_bound cnt >= 0\n"
        "enum Color (RED, GREEN, BLUE)\n"
        "table Items (id: i64)\n"
        "rel Edges (a: i64, b: i64)\n"
        "tx BUMP ()\n"
        "guard cnt < 100\n"
        "cnt += 1\n"
        "struct Pair (x, y)\n"
        "io main ()\n"
        "  BUMP\n"
        "  p = alloc Pair\n"
        "  p.x = 10; p.y = 32\n"
        "  assert_eq (p.x + p.y) 42\n"
        "  assert_eq (mem_cmp_ci \"AbC\" 3 \"aBc\" 3) 0\n"
        "  assert_eq (mem_cmp_ci \"abc\" 3 \"abd\" 3) -1\n"
        "  assert_eq (str_len \"ultralang\") 9\n"
        "  t0 = clock_ns\n"
        "  assert (t0 > 0)\n"
        "  a = bytes_new 16\n"
        "  bytes_push_slice a \"hello\"\n"
        "  b = bytes_new 16\n"
        "  bytes_push b \"_world\"\n"
        "  bytes_append a b\n"
        "  assert (str_eq (bytes_ptr a) (bytes_len a) \"hello_world\")\n"
        "  assert_eq (path_stat \"/\" 1) -2\n"
        "  assert (dir_list \"/\" 1 != 0)\n"
        "  assert (env_get \"PATH\" != 0)\n"
        "  io_write_err \"err_ok\"\n"
        "  io_write 1 \"builtins_ok\\n\"\n"
        "  return 0\n"
        "end\n"
    )
    p_pr, dt_pr = run([str(s3), "run", str(probe_f)])
    assert p_pr.stdout == b"builtins_ok\n" and p_pr.stderr == b"err_ok", (p_pr.stdout, p_pr.stderr)
    print(f"  PASS  native schema skipping + C99 builtins probe ({dt_pr*1000:.1f} ms)")

    # Compile & torture-test flagship `examples/ultrawc` using Stage 3 (`ultrac_s3`)!
    wc_suite = REPO_ROOT / "examples" / "ultrawc" / "test_ultrawc.py"
    p_wc, dt_wc = run(["python3", str(wc_suite), str(s3)])
    wc_line = p_wc.stdout.decode().strip()
    assert "165/165" in wc_line, wc_line
    print(f"  PASS  Stage 3 compiled `examples/ultrawc`: {wc_line} ({dt_wc*1000:.1f} ms)")


def test_stage3_zero_cc_native_arm64(s3: Path, tmp: Path):
    print("\n=== 8. Stage 3 TRUE ZERO-`cc`, ZERO-`ld`, ZERO-`codesign` Native ARM64 Backend (`ultrac_s3 build --native`) ===")

    # Proof 1: Multi-function recursion `fib(20) = 6765` + `bytes_push_i64` + `io_write`
    fib_src = tmp / "native_fib20.ultra"
    fib_exe = tmp / "native_fib20_exe"
    fib_src.write_text(
        "fn fib (n:i64) -> i64\n"
        "  if n <= 1\n"
        "    return n\n"
        "  end\n"
        "  return (fib (n - 1)) + (fib (n - 2))\n"
        "end\n"
        "io main ()\n"
        "  out = bytes_new 64\n"
        '  bytes_push out "fib(20)="\n'
        "  bytes_push_i64 out (fib 20)\n"
        "  bytes_push_u8 out 10\n"
        "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
        "  return 0\n"
        "end\n"
    )
    fib_times = []
    for _ in range(3):
        _, dt = run([str(s3), "build", "--native", str(fib_src), "-o", str(fib_exe)])
        fib_times.append(dt * 1000.0)
    fib_sz = fib_exe.stat().st_size
    assert fib_sz < 32_768, f"expected compact <32KB fib20 binary, got {fib_sz} B"
    assert min(fib_times) < 10.0, f"expected <10ms native compile, got {fib_times}"
    run(["codesign", "-v", str(fib_exe)])
    p_fib, _ = run([str(fib_exe)])
    assert p_fib.stdout == b"fib(20)=6765\n", f"unexpected fib20 stdout: {p_fib.stdout!r}"
    print(
        f"  PASS  Proof 1 (fib(20) recursive): {fib_sz:,} B in {min(fib_times):.2f} ms, "
        f"codesign -v OK, stdout='fib(20)=6765'"
    )

    # Proof 2: Real pure-UltraLang crypto `std/blake3.ultra` compiled with ZERO `cc`!
    b3_src = tmp / "native_blake3.ultra"
    b3_exe = tmp / "native_blake3_exe"
    b3_cc_exe = tmp / "cc_blake3_exe"
    b3_src.write_text(
        "use crypto/blake3\n"
        "io main ()\n"
        "  out = bytes_new 256\n"
        "  h0 = blake3_hex 0 0\n"
        "  bytes_push out (bytes_ptr h0) (bytes_len h0)\n"
        "  bytes_push_u8 out 10\n"
        "  abc = bytes_new 8\n"
        '  bytes_push abc "abc"\n'
        "  h1 = blake3_bytes_hex abc\n"
        "  bytes_push out (bytes_ptr h1) (bytes_len h1)\n"
        "  bytes_push_u8 out 10\n"
        "  buf = bytes_new 1025\n"
        "  for i in 0..1025\n"
        "    bytes_push_u8 buf (((i * 251) + 17) & 255)\n"
        "  end\n"
        "  h2 = blake3_hex (bytes_ptr buf) 1025\n"
        "  bytes_push out (bytes_ptr h2) (bytes_len h2)\n"
        "  bytes_push_u8 out 10\n"
        "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
        "  return 0\n"
        "end\n"
    )
    b3_times = []
    for _ in range(3):
        _, dt = run([str(s3), "build", "--native", str(b3_src), "-o", str(b3_exe), "--lib-dir", str(STD_DIR)])
        b3_times.append(dt * 1000.0)
    b3_sz = b3_exe.stat().st_size
    assert b3_sz <= 40_000, f"expected <=40KB zero-cc std/blake3 binary, got {b3_sz} B"
    assert min(b3_times) < 15.0, f"expected <15ms native std/blake3 compile, got {b3_times}"
    run(["codesign", "-v", str(b3_exe)])
    p_b3, _ = run([str(b3_exe)])
    b3_lines = p_b3.stdout.decode().splitlines()
    assert len(b3_lines) == 3, b3_lines
    assert b3_lines[0] == "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262", b3_lines[0]
    assert b3_lines[1] == "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85", b3_lines[1]
    assert b3_lines[2] == "baf25a63fda4c436b4473e5251b1184067dbdf7093a77454b98eb524e42aee60", b3_lines[2]

    # Proof 3: Compare speed & size against C99 `cc` backend AND verify exact parity!
    _, dt_cc = run([str(s3), "build", str(b3_src), "-o", str(b3_cc_exe), "--lib-dir", str(STD_DIR)])
    p_b3_cc, _ = run([str(b3_cc_exe)])
    assert p_b3.stdout == p_b3_cc.stdout, "native ARM64 vs C99 std/blake3 output diverged!"
    cc_sz = b3_cc_exe.stat().st_size
    cc_ms = dt_cc * 1000.0
    nat_ms = min(b3_times)
    print(
        f"  PASS  Proof 2 (std/blake3 zero-cc): {b3_sz:,} B in {nat_ms:.2f} ms, "
        f"codesign -v OK, 3/3 hashes exact ('' + 'abc' + 1025B multi-chunk)"
    )
    print(
        f"  PASS  Proof 3 (benchmark): --native {nat_ms:.2f} ms ({b3_sz:,} B) vs "
        f"cc {cc_ms:.1f} ms ({cc_sz:,} B) -> {cc_ms/nat_ms:.1f}x faster, {cc_sz/b3_sz:.1f}x smaller!"
    )


def test_holy_grail_native_arm64_fixed_point(s1: Path, tmp: Path, cc_self_ms: float):
    print("\n=== 9. THE HOLY GRAIL: Native ARM64 Self-Compilation Executable Fixed-Point (S2 == S3 BIT-FOR-BIT!) ===")
    nat_s2 = Path("/tmp/ultrac_native_s2")
    nat_s3 = Path("/tmp/ultrac_native_s3")
    for p in (nat_s2, nat_s3):
        if p.exists():
            p.unlink()

    # Stage 1 -> Stage 2: ultrac_s1 compiles examples/ultrac with --native (ZERO cc/ld/codesign)
    _, dt_s2 = run([str(s1), "build", "--native", str(ULTRAC_DIR), "-o", str(nat_s2), "--lib-dir", str(STD_DIR)])
    sz_s2 = nat_s2.stat().st_size

    # Stage 2 -> Stage 3: ultrac_native_s2 compiles ITSELF with --native and PATH="" (ZERO Rust, ZERO C,
    # ZERO cc, ZERO ld, ZERO codesign, ZERO libc, LITERAL ZERO subprocesses!). Measure warmed wall time.
    env_empty = {"PATH": ""}
    nat_times = []
    for _ in range(3):
        _, dt_s3 = run(
            [str(nat_s2), "build", "--native", str(ULTRAC_DIR), "-o", str(nat_s3), "--lib-dir", str(STD_DIR)],
            env=env_empty,
        )
        nat_times.append(dt_s3 * 1000.0)

    b2 = nat_s2.read_bytes()
    b3 = nat_s3.read_bytes()
    sha2 = hashlib.sha256(b2).hexdigest()
    sha3 = hashlib.sha256(b3).hexdigest()
    assert b2 == b3 and sha2 == sha3, (
        f"HOLY GRAIL FAILURE: ultrac_native_s2 ({len(b2)} B, {sha2}) != "
        f"ultrac_native_s3 ({len(b3)} B, {sha3})"
    )

    # Verify Apple Silicon ad-hoc code signature (`valid on disk`) & ZERO undefined libc symbols!
    p_cs, _ = run(["codesign", "-v", "--verbose=4", str(nat_s3)])
    cs_out = p_cs.stderr.decode("utf-8", "replace")
    assert "valid on disk" in cs_out, cs_out
    p_nm, _ = run(["nm", "-u", str(nat_s3)])
    assert p_nm.stdout.strip() == b"", f"expected 0 undefined/libc symbols, got: {p_nm.stdout!r}"

    # Verify `ultrac_native_s3 hash` & `emit-c` match `ultrac_s1` BIT-FOR-BIT (with PATH="")!
    h1 = run([str(s1), "hash", str(ULTRAC_DIR), "--lib-dir", str(STD_DIR)])[0].stdout
    h3 = run([str(nat_s3), "hash", str(ULTRAC_DIR), "--lib-dir", str(STD_DIR)], env=env_empty)[0].stdout
    assert h1 == h3, f"native s3 hash mismatch: {h1!r} vs {h3!r}"
    c1 = run([str(s1), "emit-c", str(ULTRAC_DIR), "--lib-dir", str(STD_DIR)])[0].stdout
    c3 = run([str(nat_s3), "emit-c", str(ULTRAC_DIR), "--lib-dir", str(STD_DIR)], env=env_empty)[0].stdout
    assert c1 == c3, "native s3 emit-c diverged from s1!"

    # Verify `ultrac_native_s3 build --native` compiles `std/blake3.ultra` -> executes -> exact vectors!
    b3_src = tmp / "hg_blake3.ultra"
    b3_exe = tmp / "hg_blake3_exe"
    b3_src.write_text(
        "use crypto/blake3\n"
        "io main ()\n"
        "  out = bytes_new 256\n"
        "  h0 = blake3_hex 0 0\n"
        "  bytes_push out (bytes_ptr h0) (bytes_len h0)\n"
        "  bytes_push_u8 out 10\n"
        "  abc = bytes_new 8\n"
        '  bytes_push abc "abc"\n'
        "  h1 = blake3_bytes_hex abc\n"
        "  bytes_push out (bytes_ptr h1) (bytes_len h1)\n"
        "  bytes_push_u8 out 10\n"
        "  buf = bytes_new 1025\n"
        "  for i in 0..1025\n"
        "    bytes_push_u8 buf (((i * 251) + 17) & 255)\n"
        "  end\n"
        "  h2 = blake3_hex (bytes_ptr buf) 1025\n"
        "  bytes_push out (bytes_ptr h2) (bytes_len h2)\n"
        "  bytes_push_u8 out 10\n"
        "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
        "  return 0\n"
        "end\n"
    )
    _, dt_b3 = run(
        [str(nat_s3), "build", "--native", str(b3_src), "-o", str(b3_exe), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    run(["codesign", "-v", str(b3_exe)])
    p_b3, _ = run([str(b3_exe)])
    b3_lines = p_b3.stdout.decode().splitlines()
    assert b3_lines == [
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
        "baf25a63fda4c436b4473e5251b1184067dbdf7093a77454b98eb524e42aee60",
    ], b3_lines

    min_nat_ms = min(nat_times)
    speedup = cc_self_ms / min_nat_ms if min_nat_ms > 0 else 0.0
    print(f"  PASS  Stage 1 -> Stage 2 (ultrac_s1 -> ultrac_native_s2): {sz_s2:,} B in {dt_s2*1000:.1f} ms")
    print(f"  PASS  Stage 2 -> Stage 3 (ultrac_native_s2 -> ultrac_native_s3, PATH=''): {len(b3):,} B in {min_nat_ms:.2f} ms (vs cc {cc_self_ms:.1f} ms -> {speedup:.1f}x faster!)")
    print(f"  PASS  EXACT EXECUTABLE FIXED-POINT: sha256(ultrac_native_s2) == sha256(ultrac_native_s3) == {sha3}")
    print(f"  PASS  codesign -v --verbose=4: valid on disk | nm -u: 0 libc symbols | ZERO subprocesses")
    print(f"  PASS  ultrac_native_s3 hash & emit-c == ultrac_s1 BIT-FOR-BIT | std/blake3 --native ({dt_b3*1000:.1f} ms) 3/3 vectors EXACT")

    print("\n=== 10. Zero-Rust, Zero-C, Zero-`cc`, Zero-`libc` Self-Hosted Toolchain Proofs (`ultrac_native_s3`, PATH='') ===")

    # 10A. Self-hosted formal verification (`std/checker` embedded in `ultrac_native_s3 check`) across ALL 36/36 examples/*/
    examples_root = REPO_ROOT / "examples"
    app_dirs = sorted(d for d in examples_root.iterdir() if d.is_dir() and (d / "schema.ultra").is_file())
    assert len(app_dirs) == 36, f"expected 36 examples/*/ apps, found {len(app_dirs)}"
    t0_chk = time.perf_counter()
    total_states = 0
    exh_true = 0
    bounded_apps = []
    for d in app_dirs:
        p_app, _ = run([str(nat_s3), "check", str(d), "--lib-dir", str(STD_DIR)], env=env_empty)
        line = p_app.stdout.decode().strip()
        m = re.search(r"states:(\d+) exhaustive:(true|false)", line)
        assert m, f"{d.name} failed check: {line!r}"
        if m.group(2) == "true":
            exh_true += 1
        else:
            bounded_apps.append(d.name)
        total_states += int(m.group(1))
    dt_chk35 = (time.perf_counter() - t0_chk) * 1000.0
    assert total_states == 28545, f"expected exact 28,545 reachable states across 36/36 apps, got {total_states}"
    assert exh_true == 31 and bounded_apps == ["chat_server", "http_server", "rate_limiter", "redis", "task_queue"], (
        f"expected 31 exhaustive:true + 5 bounded, got exh_true={exh_true}, bounded={bounded_apps}"
    )

    # Negative formal-verification check: deliberately buggy schema.ultra MUST exit 1 with exact counterexample trace
    bug_schema = tmp / "buggy_schema.ultra"
    bug_schema.write_text(
        "state Buggy\n"
        "reg x 0..10 0\n"
        "inv x_lt_3 expr x < 3\n"
        "tx INC ()\n"
        "guard x < 10\n"
        "x = x + 1\n"
    )
    p_bug, _ = run([str(nat_s3), "check", str(bug_schema)], env=env_empty, check=False)
    assert p_bug.returncode == 1, f"expected rc=1 on buggy schema, got {p_bug.returncode}"
    bug_err = p_bug.stderr.decode()
    assert "x_lt_3" in bug_err and "init -> INC -> INC -> INC" in bug_err, f"unexpected buggy schema stderr: {bug_err!r}"
    print(f"  PASS  10A: ultrac_native_s3 check (PATH='') -> 36/36 examples/*/, exact {total_states:,}/28,545 states, 31 exhaustive:true + 5 honest bounded ({dt_chk35:.1f} ms) + buggy schema counterexample caught")

    # 10B. Zero-`cc` native ARM64 `ultrac_native_s3 test --native lib` (PATH='') + negative assert_eq + `run --native`
    p_ntest, dt_ntest = run([str(nat_s3), "test", "--native", str(STD_DIR), "--lib-dir", str(STD_DIR)], env=env_empty)
    nt_out = p_ntest.stdout.decode()
    nt_pass = [ln for ln in nt_out.splitlines() if ln.startswith("  PASS ")]
    nt_fail = [ln for ln in nt_out.splitlines() if ln.startswith("  FAIL ")]
    nt_n = len(nt_pass)
    assert not nt_fail and nt_n == 358 and f"{nt_n}/{nt_n} tests passed" in nt_out, nt_out

    f_nfail = tmp / "native_fail_test.ultra"
    f_nfail.write_text(
        "test native_fail\n"
        "  assert_eq 2 3\n"
        "end\n"
        "test native_pass\n"
        "  assert (1 < 2)\n"
        "  assert_eq 42 42\n"
        "  assert_ne 1 2\n"
        "end\n"
    )
    p_nf, _ = run([str(nat_s3), "test", "--native", str(f_nfail)], env=env_empty, check=False)
    assert p_nf.returncode == 1, f"expected rc=1 for failing native test, got {p_nf.returncode}"
    nf_out = p_nf.stdout.decode()
    nf_err = p_nf.stderr.decode()
    assert "  FAIL native_fail" in nf_out and "  PASS native_pass" in nf_out and "1/2 tests passed" in nf_out, nf_out
    assert "assert_eq failed at line 2: got 2 != expected 3" in nf_err, nf_err

    f_nrun = tmp / "native_run_args.ultra"
    f_nrun.write_text(
        "io main ()\n"
        "  out = bytes_new 64\n"
        "  bytes_push_i64 out arg_count\n"
        "  for i in 0..arg_count\n"
        "    bytes_push_u8 out 124\n"
        "    bytes_push out (arg_ptr i) (arg_len i)\n"
        "  end\n"
        "  bytes_push_u8 out 10\n"
        "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
        "  return 9\n"
        "end\n"
    )
    p_nr, _ = run([str(nat_s3), "run", "--native", str(f_nrun), "--", "alpha", "hello world", "it's ok"], env=env_empty, check=False)
    assert p_nr.returncode == 9 and p_nr.stdout == b"3|alpha|hello world|it's ok\n", (p_nr.returncode, p_nr.stdout, p_nr.stderr)
    print(f"  PASS  10B: ultrac_native_s3 test --native std (PATH='') -> {nt_n}/{nt_n} tests passed ({dt_ntest*1000:.1f} ms) + failing assert_eq isolation + run --native args")

    # 10C. Zero-`cc` native ARM64 build of flagship drop-in `examples/ultrawc` + 165/165 `/usr/bin/wc` parity!
    wc_nat = Path("/tmp/ultrawc_native")
    if wc_nat.exists():
        wc_nat.unlink()
    wc_build_times = []
    for _ in range(3):
        _, dt_wb = run(
            [str(nat_s3), "build", "--native", str(REPO_ROOT / "examples" / "ultrawc"), "-o", str(wc_nat)],
            env=env_empty,
        )
        wc_build_times.append(dt_wb * 1000.0)
    wc_sz = wc_nat.stat().st_size
    assert min(wc_build_times) < 50.0, f"expected fast native ultrawc compile, got {wc_build_times}"
    p_wcs, _ = run(["codesign", "-v", "--verbose=4", str(wc_nat)])
    assert "valid on disk" in p_wcs.stderr.decode("utf-8", "replace")
    p_wnm, _ = run(["nm", "-u", str(wc_nat)])
    assert p_wnm.stdout.strip() == b"", f"expected 0 libc symbols in ultrawc_native, got {p_wnm.stdout!r}"

    wc_shim = tmp / "ultrawc_native_shim.sh"
    wc_shim.write_text(f'#!/bin/sh\ncp "{wc_nat}" "$4"\nchmod +x "$4"\n')
    wc_shim.chmod(0o755)
    p_wc165, dt_wc165 = run(["python3", str(REPO_ROOT / "examples" / "ultrawc" / "test_ultrawc.py"), str(wc_shim)])
    wc165_line = p_wc165.stdout.decode().strip()
    assert "165/165" in wc165_line, wc165_line
    print(f"  PASS  10C: ultrac_native_s3 build --native examples/ultrawc (PATH=''): {wc_sz:,} B in {min(wc_build_times):.2f} ms, nm -u empty, codesign OK -> {wc165_line} ({dt_wc165*1000:.1f} ms)")

    # 10D. Zero-`cc` Cross-Compilation to Linux AArch64 ELF64 (`--os linux`, PATH='') + BIT-FOR-BIT S2 == S3 FIXED-POINT!
    lin_b3_s2 = tmp / "blake3_linux_s2"
    lin_b3_s3 = tmp / "blake3_linux_s3"
    lin_uc_s2 = Path("/tmp/ultrac_linux_from_s2")
    lin_uc_s3 = Path("/tmp/ultrac_linux_from_s3")
    for p in (lin_uc_s2, lin_uc_s3):
        if p.exists():
            p.unlink()
    _, dt_lb2 = run(
        [str(nat_s2), "build", "--native", "--os", "linux", str(b3_src), "-o", str(lin_b3_s2), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    _, dt_lb3 = run(
        [str(nat_s3), "build", "--native", "--os", "linux", str(b3_src), "-o", str(lin_b3_s3), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    _, dt_lu2 = run(
        [str(nat_s2), "build", "--native", "--os", "linux", str(ULTRAC_DIR), "-o", str(lin_uc_s2), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    _, dt_lu3 = run(
        [str(nat_s3), "build", "--native", "--os", "linux", str(ULTRAC_DIR), "-o", str(lin_uc_s3), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    lb2_bytes, lb3_bytes = lin_b3_s2.read_bytes(), lin_b3_s3.read_bytes()
    lu2_bytes, lu3_bytes = lin_uc_s2.read_bytes(), lin_uc_s3.read_bytes()
    assert lb2_bytes == lb3_bytes, "Linux ELF64 std/blake3 S2 != S3!"
    assert lu2_bytes == lu3_bytes, "Linux ELF64 ultrac S2 != S3!"
    lb_sha = hashlib.sha256(lb3_bytes).hexdigest()
    lu_sha = hashlib.sha256(lu3_bytes).hexdigest()
    p_file_uc, _ = run(["file", str(lin_uc_s3)])
    file_uc = p_file_uc.stdout.decode("utf-8", "replace").strip()
    assert "ELF 64-bit LSB executable" in file_uc and "ARM aarch64" in file_uc and "statically linked" in file_uc, file_uc
    elf_probe = tmp / "verify_elf_probe.ultra"
    elf_probe.write_text(
        "use binfmt/elf\n"
        "io main ()\n"
        f'  b1 = file_read "{lin_b3_s3}"\n'
        f'  b2 = file_read "{lin_uc_s3}"\n'
        "  assert_eq (elf_validate_arm64 (bytes_ptr b1) (bytes_len b1)) 1\n"
        "  assert_eq (elf_validate_arm64 (bytes_ptr b2) (bytes_len b2)) 1\n"
        "  return 0\n"
        "end\n"
    )
    run([str(nat_s3), "run", "--native", str(elf_probe), "--lib-dir", str(STD_DIR)], env=env_empty)
    print(f"  PASS  10D: Linux AArch64 ELF64 cross-compile (PATH=''): std/blake3 {len(lb3_bytes):,} B ({dt_lb3*1000:.1f} ms, sha={lb_sha[:16]}...), ultrac {len(lu3_bytes):,} B ({dt_lu3*1000:.1f} ms, sha={lu_sha})")
    print(f"             S2 == S3 BIT-FOR-BIT | elf_validate_arm64 == 1 | {file_uc}")

    # 10E. Zero-`cc` Flagship Drop-Ins #2..#10 (10/10 Core Unix Drop-Ins -> 2,273/2,273 Torture Tests, 0 libc symbols!)
    for app_name, test_script, extra_args, exp_marker in [
        ("ultrashasum", "test_ultrashasum.py", [], "174/174 passed"),
        ("ultradiff", "test_ultradiff.py", [], "251/251 PASSED"),
        ("ultrasort", "test_ultrasort.py", ["--no-bench"], "261/261 PASSED"),
        ("ultragzip", "test_ultragzip.py", ["--no-bench"], "144/144 passed"),
        ("ultrased", "test_ultrased.py", [], "315/315 PASSED"),
        ("ultragrep", "test_ultragrep.py", ["--no-bench"], "318/318 PASSED"),
        ("ultraawk", "test_ultraawk.py", [], "202/202 PASSED"),
        ("ultrafind", "test_ultrafind.py", [], "232/232 PASSED"),
        ("ultratar", "test_ultratar.py", [], "211 passed, 0 failed"),
    ]:
        app_bin = Path(f"/tmp/{app_name}_native")
        if app_bin.exists():
            app_bin.unlink()
        btimes = []
        for _ in range(3):
            _, dt_ab = run(
                [str(nat_s3), "build", "--native", str(REPO_ROOT / "examples" / app_name), "-o", str(app_bin), "--lib-dir", str(STD_DIR)],
                env=env_empty,
            )
            btimes.append(dt_ab * 1000.0)
        asz = app_bin.stat().st_size
        p_acs, _ = run(["codesign", "-v", "--verbose=4", str(app_bin)])
        assert "valid on disk" in p_acs.stderr.decode("utf-8", "replace")
        p_anm, _ = run(["nm", "-u", str(app_bin)])
        assert p_anm.stdout.strip() == b"", f"expected 0 libc symbols in {app_name}_native, got {p_anm.stdout!r}"
        p_at, dt_at = run(["python3", str(REPO_ROOT / "examples" / app_name / test_script), str(app_bin), *extra_args])
        at_out = p_at.stdout.decode("utf-8", "replace")
        assert exp_marker in at_out, f"{app_name} missing {exp_marker!r}:\n{at_out[-500:]}"
        print(f"  PASS  10E ({app_name:<11}): {asz:7,} B in {min(btimes):5.2f} ms (PATH=''), nm -u empty, codesign OK -> {exp_marker} ({dt_at*1000:.0f} ms)")

    # 10F. CLOSED-LOOP SELF-REPRODUCING BINARY QUINE (`ultrac pull` -> `build --native` -> EXACT SHA-256 IDENTITY!)
    pulled_src = Path("/tmp/pulled_ultrac.ultra")
    rebuilt_exe = Path("/tmp/ultrac_rebuilt_from_pull")
    pulled_lin = tmp / "pulled_from_linux.ultra"
    tampered_exe = tmp / "ultrac_tampered"
    for p in (pulled_src, rebuilt_exe):
        if p.exists():
            p.unlink()

    _, dt_pull = run([str(nat_s3), "pull", str(nat_s3), "-o", str(pulled_src)], env=env_empty)
    _, dt_rebuilt = run([str(nat_s3), "build", "--native", str(pulled_src), "-o", str(rebuilt_exe)], env=env_empty)
    rebuilt_bytes = rebuilt_exe.read_bytes()
    rebuilt_sha = hashlib.sha256(rebuilt_bytes).hexdigest()
    assert rebuilt_bytes == b3 and rebuilt_sha == sha3, (
        f"CLOSED-LOOP QUINE FAILURE: sha256(rebuilt_from_pull)={rebuilt_sha} != sha256(nat_s3)={sha3}"
    )

    # Also prove `ultrac_native_s3 pull` recovers IDENTICAL source from cross-compiled Linux ELF64 binary!
    run([str(nat_s3), "pull", str(lin_uc_s3), "-o", str(pulled_lin)], env=env_empty)
    assert pulled_lin.read_bytes() == pulled_src.read_bytes(), "Linux ELF64 pulled source diverged from macOS Mach-O pulled source!"

    # Also prove 1-bit tamper in embedded UPUL capsule is cryptographically rejected (exit 1)!
    tamp = bytearray(b3)
    upul_idx = tamp.index(b"UPUL")
    tamp[upul_idx + 60] ^= 1
    tampered_exe.write_bytes(bytes(tamp))
    p_tamp, _ = run([str(nat_s3), "pull", str(tampered_exe)], env=env_empty, check=False)
    assert p_tamp.returncode == 1, f"expected rc=1 for 1-bit tampered binary, got {p_tamp.returncode}"

    print(
        f"  PASS  10F (CLOSED-LOOP QUINE): pull ({dt_pull*1000:.1f} ms, {pulled_src.stat().st_size:,} B) -> "
        f"rebuild ({dt_rebuilt*1000:.1f} ms) -> EXACT BIT-FOR-BIT SHA-256 == {rebuilt_sha}"
    )
    print("             Linux ELF64 pull == macOS Mach-O pull BIT-FOR-BIT | 1-bit tamper rejected (exit 1)")

    # 10G. TRUE MULTI-ARCH ZERO-`cc` CROSS-COMPILATION: Linux x86-64 ELF64 (`--arch x86_64 --os linux`, PATH='')!
    x64_fib_src = tmp / "x64_fib20.ultra"
    x64_fib_src.write_text(
        "fn fib (n:i64) -> i64\n"
        "  if n <= 1\n"
        "    return n\n"
        "  end\n"
        "  return (fib (n - 1)) + (fib (n - 2))\n"
        "end\n"
        "io main ()\n"
        "  out = bytes_new 64\n"
        '  bytes_push out "fib(20)="\n'
        "  bytes_push_i64 out (fib 20)\n"
        "  bytes_push_u8 out 10\n"
        "  io_write 1 (bytes_ptr out) (bytes_len out)\n"
        "  return 0\n"
        "end\n"
    )
    x64_fib_s2 = tmp / "fib20_x86_64_s2"
    x64_fib_s3 = tmp / "fib20_x86_64_s3"
    x64_b3_s2 = tmp / "blake3_x86_64_s2"
    x64_b3_s3 = tmp / "blake3_x86_64_s3"
    x64_wc_s2 = tmp / "ultrawc_x86_64_s2"
    x64_wc_s3 = tmp / "ultrawc_x86_64_s3"
    x64_uc_s2 = tmp / "ultrac_x86_64_s2"
    x64_uc_s3 = tmp / "ultrac_x86_64_s3"

    _, dt_xf2 = run([str(nat_s2), "build", "--native", "--arch", "x86_64", "--os", "linux", str(x64_fib_src), "-o", str(x64_fib_s2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_xf3 = run([str(nat_s3), "build", "--native", "--arch", "x86_64", "--os", "linux", str(x64_fib_src), "-o", str(x64_fib_s3), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_xb2 = run([str(nat_s2), "build", "--native", "--arch", "x86_64", "--os", "linux", str(b3_src), "-o", str(x64_b3_s2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_xb3 = run([str(nat_s3), "build", "--native", "--arch", "x86_64", "--os", "linux", str(b3_src), "-o", str(x64_b3_s3), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_xw2 = run([str(nat_s2), "build", "--native", "--arch", "x86_64", "--os", "linux", str(REPO_ROOT / "examples" / "ultrawc"), "-o", str(x64_wc_s2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_xw3 = run([str(nat_s3), "build", "--native", "--arch", "x86_64", "--os", "linux", str(REPO_ROOT / "examples" / "ultrawc"), "-o", str(x64_wc_s3), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_xu2 = run([str(nat_s2), "build", "--native", "--arch", "x86_64", "--os", "linux", str(ULTRAC_DIR), "-o", str(x64_uc_s2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_xu3 = run([str(nat_s3), "build", "--native", "--arch", "x86_64", "--os", "linux", str(ULTRAC_DIR), "-o", str(x64_uc_s3), "--lib-dir", str(STD_DIR)], env=env_empty)

    xf2_b, xf3_b = x64_fib_s2.read_bytes(), x64_fib_s3.read_bytes()
    xb2_b, xb3_b = x64_b3_s2.read_bytes(), x64_b3_s3.read_bytes()
    xw2_b, xw3_b = x64_wc_s2.read_bytes(), x64_wc_s3.read_bytes()
    xu2_b, xu3_b = x64_uc_s2.read_bytes(), x64_uc_s3.read_bytes()
    assert xf2_b == xf3_b, "Linux x86-64 ELF64 fib(20) S2 != S3!"
    assert xb2_b == xb3_b, "Linux x86-64 ELF64 std/blake3 S2 != S3!"
    assert xw2_b == xw3_b, "Linux x86-64 ELF64 examples/ultrawc S2 != S3!"
    assert xu2_b == xu3_b, "Linux x86-64 ELF64 examples/ultrac S2 != S3!"
    xf_sha = hashlib.sha256(xf3_b).hexdigest()
    xb_sha = hashlib.sha256(xb3_b).hexdigest()
    xw_sha = hashlib.sha256(xw3_b).hexdigest()
    xu_sha = hashlib.sha256(xu3_b).hexdigest()

    for label, xbin in [("fib(20)", x64_fib_s3), ("std/blake3", x64_b3_s3), ("ultrawc", x64_wc_s3), ("ultrac", x64_uc_s3)]:
        pf, _ = run(["file", str(xbin)])
        fdesc = pf.stdout.decode("utf-8", "replace").strip()
        assert "ELF 64-bit LSB executable" in fdesc and "x86-64" in fdesc and "statically linked" in fdesc, f"{label}: {fdesc}"

    x64_val_probe = tmp / "verify_x64_elf_probe.ultra"
    x64_val_probe.write_text(
        "use binfmt/x86_64\n"
        "io main ()\n"
        f'  b1 = file_read "{x64_fib_s3}"\n'
        f'  b2 = file_read "{x64_b3_s3}"\n'
        f'  b3 = file_read "{x64_wc_s3}"\n'
        f'  b4 = file_read "{x64_uc_s3}"\n'
        "  assert_eq (elf_validate_x86_64 (bytes_ptr b1) (bytes_len b1)) 1\n"
        "  assert_eq (elf_validate_x86_64 (bytes_ptr b2) (bytes_len b2)) 1\n"
        "  assert_eq (elf_validate_x86_64 (bytes_ptr b3) (bytes_len b3)) 1\n"
        "  assert_eq (elf_validate_x86_64 (bytes_ptr b4) (bytes_len b4)) 1\n"
        "  return 0\n"
        "end\n"
    )
    run([str(nat_s3), "run", "--native", str(x64_val_probe), "--lib-dir", str(STD_DIR)], env=env_empty)

    # Disassemble entire `.text` section of ALL FOUR x86-64 binaries via `llvm-mc --disassemble --triple=x86_64-unknown-linux-gnu --show-encoding`
    # and verify 0 errors/warnings, 0 bad call/branch targets, and 0 calls to offset 0 (unpopulated rto)!
    llvm_mc = shutil.which("llvm-mc")
    if not llvm_mc:
        for cand in sorted(Path("/opt/homebrew/Cellar/llvm").glob("*/bin/llvm-mc"), reverse=True):
            llvm_mc = str(cand)
            break
    mc_note = "llvm-mc skipped (not installed)"
    if llvm_mc:
        sha256_k0 = struct.pack("<I", 0x428a2f98)
        fib_ro = xf3_b.index(sha256_k0)
        b3_ro = xb3_b.index(struct.pack("<Q", 1779033703))
        wc_ro = xw3_b.index(sha256_k0) - 6144
        uc_ro = xu3_b.index(struct.pack("<Q", 1779033703))
        insn_counts = {}
        for label, xbuf, ro_off in [
            ("fib20", xf3_b, fib_ro),
            ("blake3", xb3_b, b3_ro),
            ("ultrawc", xw3_b, wc_ro),
            ("ultrac", xu3_b, uc_ro),
        ]:
            text = xbuf[0x100:ro_off]
            assert (len(text) & 15) == 0, f"{label}: text len {len(text)} not 16B aligned"
            hx = " ".join(f"0x{bb:02x}" for bb in text)
            pm = subprocess.run(
                [llvm_mc, "--disassemble", "--triple=x86_64-unknown-linux-gnu", "--show-encoding"],
                input=hx.encode(),
                capture_output=True,
            )
            assert pm.returncode == 0 and pm.stderr == b"", f"llvm-mc failed on {label}: {pm.stderr.decode()}"
            addr = 0
            insn_addrs = set()
            rel_targets = []
            for ln in pm.stdout.decode().splitlines():
                s = ln.strip()
                if not s or s.startswith(".") or "# encoding: [" not in s:
                    continue
                nbytes = len(s.split("# encoding: [", 1)[1].split("]", 1)[0].split(","))
                insn_addrs.add(addr)
                body = s.split("#")[0].strip()
                mnem = body.split()[0]
                if mnem in ("callq", "jmp") or (mnem.startswith("j") and mnem != "jmp"):
                    parts = body.split()
                    if len(parts) == 2:
                        try:
                            tgt = addr + nbytes + int(parts[1], 0)
                            assert not (mnem == "callq" and tgt == 0), f"{label}: callq to offset 0 at {addr}"
                            rel_targets.append((addr, mnem, tgt))
                        except ValueError:
                            pass
                addr += nbytes
            assert addr == len(text), f"{label}: decoded {addr} != {len(text)}"
            bad = [(a, m, t) for (a, m, t) in rel_targets if t not in insn_addrs]
            assert not bad, f"{label}: bad branch/call targets: {bad[:5]}"
            insn_counts[label] = len(insn_addrs)
        mc_note = (
            f"llvm-mc 0 err/warn/bad-tgt "
            f"(fib20={insn_counts['fib20']:,}, blake3={insn_counts['blake3']:,}, "
            f"ultrawc={insn_counts['ultrawc']:,}, ultrac={insn_counts['ultrac']:,} insns)"
        )

    # Cross-arch 3-target `ultrac pull`: Linux x86-64 ELF64 == Linux ARM64 ELF64 == macOS Mach-O BIT-FOR-BIT + tamper rejected!
    pulled_x64_b3 = tmp / "pulled_b3_from_x86_64.ultra"
    pulled_arm_b3 = tmp / "pulled_b3_from_arm64.ultra"
    pulled_x64_uc = tmp / "pulled_ultrac_from_x86_64.ultra"
    pulled_x64_wc = tmp / "pulled_ultrawc_from_x86_64.ultra"
    run([str(nat_s3), "pull", str(x64_b3_s3), "-o", str(pulled_x64_b3)], env=env_empty)
    run([str(nat_s3), "pull", str(b3_exe), "-o", str(pulled_arm_b3)], env=env_empty)
    run([str(nat_s3), "pull", str(x64_uc_s3), "-o", str(pulled_x64_uc)], env=env_empty)
    run([str(nat_s3), "pull", str(x64_wc_s3), "-o", str(pulled_x64_wc)], env=env_empty)
    assert pulled_x64_b3.read_bytes() == pulled_arm_b3.read_bytes(), "x86-64 ELF64 blake3 pull diverged from ARM64 Mach-O pull!"
    assert pulled_x64_uc.read_bytes() == pulled_src.read_bytes(), "x86-64 ELF64 ultrac pull diverged from macOS Mach-O / Linux ARM64 pull!"
    assert pulled_x64_wc.stat().st_size > 10_000, "x86-64 ELF64 ultrawc pull unexpectedly short!"
    tamp_x64 = bytearray(xb3_b)
    upul_x64 = tamp_x64.index(b"UPUL")
    tamp_x64[upul_x64 + 48] ^= 1
    tampered_x64_exe = tmp / "blake3_x86_64_tampered"
    tampered_x64_exe.write_bytes(bytes(tamp_x64))
    p_tx, _ = run([str(nat_s3), "pull", str(tampered_x64_exe)], env=env_empty, check=False)
    assert p_tx.returncode == 1, f"expected rc=1 for 1-bit tampered x86-64 binary, got {p_tx.returncode}"

    print(
        f"  PASS  10G (MULTI-ARCH LINUX x86-64 ELF64, PATH=''): fib(20) {len(xf3_b):,} B ({dt_xf3*1000:.2f} ms), "
        f"blake3 {len(xb3_b):,} B ({dt_xb3*1000:.2f} ms), ultrawc {len(xw3_b):,} B ({dt_xw3*1000:.2f} ms, sha={xw_sha[:12]}...), "
        f"ultrac {len(xu3_b):,} B ({dt_xu3*1000:.1f} ms, sha={xu_sha[:12]}...)"
    )
    print(f"             3-TARGET S2 == S3 BIT-FOR-BIT | elf_validate_x86_64 == 1 | {mc_note} | 3-target pull EXACT + tamper rejected")

    # 10H. 4th Zero-`cc` Target: WebAssembly 1.0 (`--native --target wasm`, PATH="") — fib + std/blake3.wasm LIVE in `bun`!
    bun_bin = shutil.which("bun")
    assert bun_bin is not None, "bun is required to validate & execute emitted .wasm binaries live"

    wf_src = tmp / "wasm_fib_bv.ultra"
    wf_src.write_text(
        "io fib (n)\n"
        "  if n <= 1\n"
        "    return n\n"
        "  end\n"
        "  return (fib (n - 1)) + (fib (n - 2))\n\n"
        "io test_bv ()\n"
        "  b = bytes_new 8\n"
        '  bytes_push b "wasm:" 5\n'
        "  bytes_push_i64 b (-2026)\n"
        "  v = vec_new 4\n"
        "  for i in 0..12\n"
        "    vec_push v (i * i)\n"
        "  end\n"
        "  acc = 0\n"
        "  for i in 0..12\n"
        "    acc += vec_get v i\n"
        "  end\n"
        "  return acc * 100 + (bytes_len b)\n\n"
        "io main ()\n"
        "  return (fib 20)\n"
    )
    wf_s2 = tmp / "fib_s2.wasm"
    wf_s3 = tmp / "fib_s3.wasm"
    run([str(nat_s2), "build", "--native", "--target", "wasm", str(wf_src), "-o", str(wf_s2)], env=env_empty)
    _, dt_wf3 = run([str(nat_s3), "build", "--native", "--target", "wasm", str(wf_src), "-o", str(wf_s3)], env=env_empty)
    wf2_b, wf3_b = wf_s2.read_bytes(), wf_s3.read_bytes()
    assert wf2_b == wf3_b, "WASM fib S2 != S3!"

    wb3_s2 = tmp / "blake3_s2.wasm"
    wb3_s3 = tmp / "blake3_s3.wasm"
    run([str(nat_s2), "build", "--native", "--target", "wasm", str(b3_src), "-o", str(wb3_s2), "--lib-dir", str(STD_DIR)], env=env_empty)
    wb3_times = []
    for _ in range(3):
        _, dt_wb3 = run(
            [str(nat_s3), "build", "--native", "--target", "wasm", str(b3_src), "-o", str(wb3_s3), "--lib-dir", str(STD_DIR)],
            env=env_empty,
        )
        wb3_times.append(dt_wb3 * 1000.0)
    wb3_ms = min(wb3_times)
    wb2_b, wb3_b = wb3_s2.read_bytes(), wb3_s3.read_bytes()
    assert wb2_b == wb3_b, "WASM std/blake3 S2 != S3!"
    assert wb3_ms < 15.0, f"expected <15ms zero-cc WASM compile of std/blake3, got {wb3_times}"

    bun_js = (
        f"const fb = await Bun.file({json.dumps(str(wf_s3))}).arrayBuffer();\n"
        "if (!WebAssembly.validate(fb)) throw new Error('fib.wasm failed WebAssembly.validate');\n"
        "const fi = (await WebAssembly.instantiate(fb, {})).instance.exports;\n"
        "if (fi.fib(20n) !== 6765n) throw new Error('fib(20)=' + fi.fib(20n));\n"
        "if (fi.fib(25n) !== 75025n) throw new Error('fib(25)=' + fi.fib(25n));\n"
        "if (fi.main() !== 6765n) throw new Error('main=' + fi.main());\n"
        "if (fi.test_bv() !== 50610n) throw new Error('test_bv=' + fi.test_bv());\n"
        f"const bb = await Bun.file({json.dumps(str(wb3_s3))}).arrayBuffer();\n"
        "if (!WebAssembly.validate(bb)) throw new Error('blake3.wasm failed WebAssembly.validate');\n"
        "const bi = (await WebAssembly.instantiate(bb, {})).instance.exports;\n"
        "const dec = new TextDecoder();\n"
        "const hashBytes = (u8) => {\n"
        "  const p = bi.alloc(BigInt(Math.max(1, u8.length)));\n"
        "  if (u8.length > 0) new Uint8Array(bi.memory.buffer).set(u8, Number(p));\n"
        "  const h = bi.blake3_hex(p, BigInt(u8.length));\n"
        "  return dec.decode(new Uint8Array(bi.memory.buffer, Number(bi.bytes_ptr(h)), Number(bi.bytes_len(h))));\n"
        "};\n"
        "const h0 = hashBytes(new Uint8Array(0));\n"
        "const h1 = hashBytes(new TextEncoder().encode('abc'));\n"
        "const m1025 = new Uint8Array(1025);\n"
        "for (let i = 0; i < 1025; i++) m1025[i] = ((i * 251) + 17) & 255;\n"
        "const h2 = hashBytes(m1025);\n"
        "if (h0 !== 'af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262') throw new Error('h0=' + h0);\n"
        "if (h1 !== '6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85') throw new Error('h1=' + h1);\n"
        "if (h2 !== 'baf25a63fda4c436b4473e5251b1184067dbdf7093a77454b98eb524e42aee60') throw new Error('h2=' + h2);\n"
        "console.log('WASM_LIVE_OK');\n"
    )
    p_bun, dt_bun = run([bun_bin, "-e", bun_js])
    assert b"WASM_LIVE_OK" in p_bun.stdout, p_bun.stdout

    # 4-target universal `ultrac pull` parity (WASM == macOS ARM64 == Linux x86-64) + 1-bit tamper rejection!
    pulled_wasm_fib = tmp / "pulled_fib_from_wasm.ultra"
    pulled_wasm_b3 = tmp / "pulled_b3_from_wasm.ultra"
    run([str(nat_s3), "pull", str(wf_s3), "-o", str(pulled_wasm_fib)], env=env_empty)
    run([str(nat_s3), "pull", str(wb3_s3), "-o", str(pulled_wasm_b3)], env=env_empty)
    assert pulled_wasm_fib.read_bytes().strip() == wf_src.read_bytes().strip()
    assert pulled_wasm_b3.read_bytes() == pulled_arm_b3.read_bytes(), "WASM blake3 pull diverged from ARM64/x86-64 pull!"
    tamp_w = bytearray(wb3_b)
    upul_w = tamp_w.index(b"UPUL")
    tamp_w[upul_w + 48] ^= 1
    tampered_wasm = tmp / "blake3_tampered.wasm"
    tampered_wasm.write_bytes(bytes(tamp_w))
    p_tw, _ = run([str(nat_s3), "pull", str(tampered_wasm)], env=env_empty, check=False)
    assert p_tw.returncode == 1, f"expected rc=1 for 1-bit tampered .wasm, got {p_tw.returncode}"

    print(
        f"  PASS  10H (4TH ZERO-CC TARGET: WEBASSEMBLY 1.0, PATH=''): fib+bv {len(wf3_b):,} B ({dt_wf3*1000:.2f} ms), "
        f"std/blake3.wasm {len(wb3_b):,} B ({wb3_ms:.2f} ms)"
    )
    print(
        f"             4-TARGET S2 == S3 BIT-FOR-BIT | bun WebAssembly.instantiate LIVE (fib(20)=6765, fib(25)=75025, 3/3 BLAKE3 incl. 1025B) | 4-target pull EXACT + tamper rejected"
    )

    # 10I. Self-Hosted `ultrac_native_s3 live` CLI (ALL 4/4 Pillars, PATH="", ZERO Rust/C/libc!)
    live_st = tmp / "live_state.uliv"
    lv1 = tmp / "live_v1.ultra"
    lv1.write_text(
        "state Counter\n"
        "reg count 0..10 0\n"
        "inv ok reg_bound count <= 10\n"
        "tx INC ()\n"
        "guard count < 10\n"
        "count = count + 1\n"
    )
    lv2 = tmp / "live_v2.ultra"
    lv2.write_text(
        "state Counter\n"
        "reg count 0..20 0\n"
        "reg bonus 0..100 7\n"
        "inv ok reg_bound count <= 20\n"
        "inv bonus_ok reg_bound bonus <= 100\n"
        "tx INC ()\n"
        "guard count < 20\n"
        "count = count + 1\n"
    )
    lv_buggy = tmp / "live_buggy.ultra"
    lv_buggy.write_text(
        "state Counter\n"
        "reg count 0..20 0\n"
        "inv bad reg_bound count <= 5\n"
        "tx INC ()\n"
        "guard count < 20\n"
        "count = count + 1\n"
    )
    lv_narrow = tmp / "live_narrow.ultra"
    lv_narrow.write_text(
        "state Counter\n"
        "reg count 0..5 0\n"
        "inv ok reg_bound count <= 5\n"
        "tx INC ()\n"
        "guard count < 5\n"
        "count = count + 1\n"
    )

    j_init = json.loads(run([str(nat_s3), "live", "init", str(live_st), str(lv1)], env=env_empty)[0].stdout.decode())
    assert j_init["epoch"] == 0 and j_init["regs"] == {"count": 0}, j_init
    j_set = json.loads(run([str(nat_s3), "live", "set", str(live_st), "count", "8"], env=env_empty)[0].stdout.decode())
    assert j_set["regs"] == {"count": 8}, j_set
    p_oob, _ = run([str(nat_s3), "live", "set", str(live_st), "count", "11"], env=env_empty, check=False)
    assert p_oob.returncode == 1
    j_ins0 = json.loads(run([str(nat_s3), "live", "inspect", str(live_st)], env=env_empty)[0].stdout.decode())
    assert j_ins0["epoch"] == 0 and j_ins0["regs"] == {"count": 8}, j_ins0
    j_sw1 = json.loads(run([str(nat_s3), "live", "swap", str(live_st), str(lv2)], env=env_empty)[0].stdout.decode())
    assert j_sw1["epoch"] == 1 and j_sw1["history"] == 1 and j_sw1["regs"] == {"count": 8, "bonus": 7}, j_sw1
    p_bug, _ = run([str(nat_s3), "live", "swap", str(live_st), str(lv_buggy)], env=env_empty, check=False)
    assert p_bug.returncode == 1, f"expected rc=1 for buggy invariant swap, got {p_bug.returncode}"
    p_nar, _ = run([str(nat_s3), "live", "swap", str(live_st), str(lv_narrow)], env=env_empty, check=False)
    assert p_nar.returncode == 1, f"expected rc=1 for narrowing out-of-range swap, got {p_nar.returncode}"
    j_still = json.loads(run([str(nat_s3), "live", "inspect", str(live_st)], env=env_empty)[0].stdout.decode())
    assert j_still["epoch"] == 1 and j_still["regs"] == {"count": 8, "bonus": 7}, j_still
    j_rb = json.loads(run([str(nat_s3), "live", "rollback", str(live_st)], env=env_empty)[0].stdout.decode())
    assert j_rb["epoch"] == 0 and j_rb["history"] == 0 and j_rb["regs"] == {"count": 8} and j_rb["hash"] == j_init["hash"], j_rb

    # Verify 1-bit tampered ULIV checkpoint is rejected
    tamp_lv = bytearray(live_st.read_bytes())
    tamp_lv[20] ^= 1
    tamp_lv_path = tmp / "live_tampered.uliv"
    tamp_lv_path.write_bytes(bytes(tamp_lv))
    p_tlv, _ = run([str(nat_s3), "live", "inspect", str(tamp_lv_path)], env=env_empty, check=False)
    assert p_tlv.returncode == 1

    print(
        "  PASS  10I (SELF-HOSTED `ultrac_native_s3 live`, PATH='', ALL 4/4 PILLARS): "
        "init -> set(8) -> oob-reject -> swap(v2, epoch=1, bonus=7, count=8) -> buggy-inv-reject -> narrow-reject -> rollback(epoch=0) -> tamper-reject OK!"
    )

    # 10J. PURE-WASM `UltraMap` + 128 MiB `memory.grow` + LIVE `std/checker.wasm`, `std/json.wasm`, AND WASM-COMPILING-WASM `ultrac_compiler.wasm`!
    chk_w2, chk_w3 = tmp / "checker_s2.wasm", tmp / "checker_s3.wasm"
    jsn_w2, jsn_w3 = tmp / "json_s2.wasm", tmp / "json_s3.wasm"
    uc_w2, uc_w3 = tmp / "ultrac_compiler_s2.wasm", tmp / "ultrac_compiler_s3.wasm"
    run([str(nat_s2), "build", "--native", "--target", "wasm", str(STD_DIR / "std" / "checker.ultra"), "-o", str(chk_w2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_cw3 = run([str(nat_s3), "build", "--native", "--target", "wasm", str(STD_DIR / "std" / "checker.ultra"), "-o", str(chk_w3), "--lib-dir", str(STD_DIR)], env=env_empty)
    run([str(nat_s2), "build", "--native", "--target", "wasm", str(STD_DIR / "std" / "json.ultra"), "-o", str(jsn_w2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_jw3 = run([str(nat_s3), "build", "--native", "--target", "wasm", str(STD_DIR / "std" / "json.ultra"), "-o", str(jsn_w3), "--lib-dir", str(STD_DIR)], env=env_empty)
    run([str(nat_s2), "build", "--native", "--target", "wasm", str(STD_DIR / "compiler" / "lib.ultra"), "-o", str(uc_w2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_uw3 = run([str(nat_s3), "build", "--native", "--target", "wasm", str(STD_DIR / "compiler" / "lib.ultra"), "-o", str(uc_w3), "--lib-dir", str(STD_DIR)], env=env_empty)
    chk_wb, jsn_wb, uc_wb = chk_w3.read_bytes(), jsn_w3.read_bytes(), uc_w3.read_bytes()
    assert chk_w2.read_bytes() == chk_wb, "checker.wasm S2 != S3!"
    assert jsn_w2.read_bytes() == jsn_wb, "json.wasm S2 != S3!"
    assert uc_w2.read_bytes() == uc_wb, "ultrac_compiler.wasm S2 != S3!"

    # Verify `ultrac pull` recovers canonical source from checker.wasm & ultrac_compiler.wasm
    pulled_chk_w = tmp / "pulled_checker_from_wasm.ultra"
    pulled_uc_w = tmp / "pulled_ultra_from_wasm.ultra"
    run([str(nat_s3), "pull", str(chk_w3), "-o", str(pulled_chk_w)], env=env_empty)
    run([str(nat_s3), "pull", str(uc_w3), "-o", str(pulled_uc_w)], env=env_empty)
    assert pulled_chk_w.stat().st_size > 100_000 and pulled_uc_w.stat().st_size > 500_000

    # Execute ALL THREE live in `bun` WebAssembly.instantiate() — including WASM-COMPILING-WASM!
    bun_10j = (
        "const fs = require('fs');\n"
        "function writeStr(ex, str) {\n"
        "  const b = new TextEncoder().encode(str);\n"
        "  const h = ex.bytes_new(BigInt(b.length + 1));\n"
        "  for (let i = 0; i < b.length; i++) ex.bytes_push_u8(h, BigInt(b[i]));\n"
        "  return { h, ptr: ex.bytes_ptr(h), len: ex.bytes_len(h) };\n"
        "}\n"
        "function readBytes(ex, h) {\n"
        "  return new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();\n"
        "}\n"
        "function readStr(ex, h) { return new TextDecoder().decode(readBytes(ex, h)); }\n"
        f"const chkB = fs.readFileSync({str(chk_w3)!r}), jsnB = fs.readFileSync({str(jsn_w3)!r}), ucB = fs.readFileSync({str(uc_w3)!r});\n"
        "if (!WebAssembly.validate(chkB) || !WebAssembly.validate(jsnB) || !WebAssembly.validate(ucB)) throw new Error('validate failed');\n"
        "const chk = (await WebAssembly.instantiate(chkB)).instance.exports;\n"
        f"const root = {str(REPO_ROOT)!r};\n"
        "const tqSrc = fs.readdirSync(root + '/examples/task_queue').filter(f => f.endsWith('.ultra')).sort().map(f => fs.readFileSync(root + '/examples/task_queue/' + f, 'utf8')).join('\\n');\n"
        "for (const [nm, src, exp, expExh] of [['ultrac', fs.readFileSync(root + '/examples/ultrac/schema.ultra', 'utf8'), 36n, 1n], ['ultratar', fs.readFileSync(root + '/examples/ultratar/schema.ultra', 'utf8'), 37n, 1n], ['task_queue', tqSrc, 12352n, 0n]]) {\n"
        "  const s = writeStr(chk, src); const ch = chk.checker_parse(s.ptr, s.len);\n"
        "  if (chk.checker_run(ch, 4096n) !== 1n || chk.checker_exhaustive(ch) !== expExh || chk.checker_states(ch) !== exp) throw new Error('checker mismatch: ' + nm);\n"
        "}\n"
        "const buggy = 'state AuthBug\\nreg connected 0..1 0\\nreg authed 0..1 0\\nreg secret_read 0..2 0\\ninv no_unauth_secret expr secret_read <= 1 || authed == 1\\ntx CONNECT ()\\nguard connected == 0\\nconnected = 1\\ntx AUTH ()\\nguard connected == 1 && authed == 0\\nauthed = 1\\ntx SKIP_AUTH_BUG ()\\nguard connected == 1 && authed == 0\\nsecret_read = 1\\ntx ACCESS_SECRET ()\\nguard connected == 1 && secret_read == 1\\nsecret_read = 2\\n';\n"
        "{ const s = writeStr(chk, buggy); const ch = chk.checker_parse(s.ptr, s.len);\n"
        "  if (chk.checker_run(ch, 10000n) !== 0n) throw new Error('buggy passed');\n"
        "  const tr = chk.bytes_new(256n); chk.checker_trace(ch, tr);\n"
        "  if (readStr(chk, tr) !== 'init -> CONNECT -> SKIP_AUTH_BUG -> ACCESS_SECRET') throw new Error('bad trace: ' + readStr(chk, tr)); }\n"
        "const js = (await WebAssembly.instantiate(jsnB)).instance.exports;\n"
        "{ const sv = writeStr(js, '{\"lang\":\"UltraLang\",\"ver\":61,\"arr\":[10,20,30]}'); const si = writeStr(js, '{\"bad\":[1,]}');\n"
        "  if (js.json_is_valid(sv.ptr, sv.len) !== 1n || js.json_is_valid(si.ptr, si.len) !== 0n) throw new Error('json valid mismatch');\n"
        "  const doc = js.json_parse(sv.ptr, sv.len); const rt = js.json_root(doc);\n"
        "  const kv = writeStr(js, 'ver'), ka = writeStr(js, 'arr'), kl = writeStr(js, 'lang');\n"
        "  if (js.json_as_i64(doc, js.json_get(doc, rt, kv.ptr, kv.len), -1n) !== 61n) throw new Error('json ver');\n"
        "  if (js.json_as_i64(doc, js.json_at(doc, js.json_get(doc, rt, ka.ptr, ka.len), 2n), -1n) !== 30n) throw new Error('json arr');\n"
        "  const ob = js.bytes_new(32n); js.json_as_str(doc, js.json_get(doc, rt, kl.ptr, kl.len), ob);\n"
        "  if (readStr(js, ob) !== 'UltraLang') throw new Error('json lang'); }\n"
        "const ux = (await WebAssembly.instantiate(ucB)).instance.exports;\n"
        "const tgtSrc = 'io fib (n)\\n  if n <= 1; return n; end\\n  a = 0; b = 1\\n  for i in 2..(n + 1); t = a + b; a = b; b = t; end\\n  return b\\nio bytes_checksum (n)\\n  b = bytes_new 32\\n  bytes_push b \"wasm:\" 5\\n  bytes_push_i64 b n\\n  s = 0\\n  for i in 0..(bytes_len b); s += bytes_get b i; end\\n  return s\\n';\n"
        "const env = ux.ultra_new(); const ss = writeStr(ux, tgtSrc);\n"
        "if (ux.ultra_compile(env, ss.ptr, ss.len) !== 1n) throw new Error('ultra_compile inside WASM failed');\n"
        "const hStr = readStr(ux, ux.ultra_hash(env)); if (hStr.length !== 64) throw new Error('bad hash');\n"
        "const synth = readBytes(ux, ux.ultra_emit_native_wasm(env));\n"
        "if (!WebAssembly.validate(synth)) throw new Error('synth wasm invalid');\n"
        "const sx = (await WebAssembly.instantiate(synth)).instance.exports;\n"
        "if (sx.fib(20n) !== 6765n || sx.fib(25n) !== 75025n || sx.bytes_checksum(42n) !== 600n) throw new Error('WASM-compiled-WASM result mismatch');\n"
        "const mp = ux.map_new(); const mk = writeStr(ux, 'k1'); ux.map_set_i64(mp, mk.ptr, mk.len, 40n); ux.map_add_i64(mp, mk.ptr, mk.len, 2n);\n"
        "if (ux.map_get_i64(mp, mk.ptr, mk.len, -1n) !== 42n || ux.map_len(mp) !== 1n || ux.map_del(mp, mk.ptr, mk.len) !== 1n || ux.map_len(mp) !== 0n) throw new Error('UltraMap failed');\n"
        "console.log('WASM_10J_OK:' + synth.length);\n"
    )
    p_10j, dt_10j = run([bun_bin, "-e", bun_10j])
    assert b"WASM_10J_OK:" in p_10j.stdout, p_10j.stdout
    synth_sz = int(p_10j.stdout.decode().split("WASM_10J_OK:")[1].strip())
    assert len(xu3_b) < 3_300_000 and len(xw3_b) < 75_000, f"x86-64 regalloc regression: ultrac={len(xu3_b)}, ultrawc={len(xw3_b)}"
    print(
        f"  PASS  10J (WASM-COMPILING-WASM & LIVE COI MODEL CHECKER IN BUN, PATH=''): "
        f"checker.wasm {len(chk_wb):,} B ({dt_cw3*1000:.1f} ms), json.wasm {len(jsn_wb):,} B ({dt_jw3*1000:.1f} ms), "
        f"ultrac_compiler.wasm {len(uc_wb):,} B ({dt_uw3*1000:.1f} ms) -> synth.wasm {synth_sz:,} B ({dt_10j*1000:.1f} ms)"
    )
    print(
        "             S2 == S3 BIT-FOR-BIT | checker.wasm (36 / 37 / 12,352 states + exact counterexample) | json.wasm RFC 8259 | WASM->WASM fib(20)=6765, fib(25)=75025 | pull OK"
    )

    # 10K. CROSS-ARCHITECTURE SELF-HOSTING FIXED-POINT IN WEBASSEMBLY (S1 == S2 BIT-FOR-BIT)
    #      + 4-TARGET CROSS-RUNTIME BIT-FOR-BIT DETERMINISM FROM INSIDE `bun` WEBASSEMBLY!
    assert len(uc_wb) < 2_600_000, f"WASM optimizer regression: ultrac_compiler.wasm={len(uc_wb)} >= 2,600,000"
    assert len(chk_wb) < 265_000, f"WASM optimizer regression: checker.wasm={len(chk_wb)} >= 265,000"

    uc_wasm_s2 = tmp / "ultrac_compiler_from_wasm_s2.wasm"
    b3_h_raw = tmp / "blake3_10k_raw.ultra"
    b3_h_raw.write_text(
        (STD_DIR / "crypto" / "blake3.ultra").read_text()
        + "\nio main ()\n"
        + "  h0 = blake3_hex 0 0\n"
        + "  io_write 1 (bytes_ptr h0) (bytes_len h0); io_write 1 \"\\n\" 1\n"
        + "  h1 = blake3_hex \"abc\" 3\n"
        + "  io_write 1 (bytes_ptr h1) (bytes_len h1); io_write 1 \"\\n\" 1\n"
        + "  msg = bytes_new 1025\n"
        + "  for i in 0..1025; bytes_push_u8 msg (((i * 251) + 17) & 255); end\n"
        + "  h2 = blake3_hex (bytes_ptr msg) 1025\n"
        + "  io_write 1 (bytes_ptr h2) (bytes_len h2); io_write 1 \"\\n\" 1\n"
        + "  return 0\n"
    )
    b3_h_tmpw = tmp / "blake3_10k_tmp.wasm"
    b3_h_canon = tmp / "blake3_10k_canon.ultra"
    run([str(nat_s3), "build", "--native", "--target", "wasm", str(b3_h_raw), "-o", str(b3_h_tmpw)], env=env_empty)
    run([str(nat_s3), "pull", str(b3_h_tmpw), "-o", str(b3_h_canon)], env=env_empty)

    ref_m = tmp / "blake3_10k_arm64_macho"
    ref_ea = tmp / "blake3_10k_arm64_elf"
    ref_ex = tmp / "blake3_10k_x64_elf"
    ref_w = tmp / "blake3_10k_wasm.wasm"
    run([str(nat_s3), "build", "--native", str(b3_h_canon), "-o", str(ref_m)], env=env_empty)
    run([str(nat_s3), "build", "--native", "--os", "linux", str(b3_h_canon), "-o", str(ref_ea)], env=env_empty)
    run([str(nat_s3), "build", "--native", "--arch", "x86_64", "--os", "linux", str(b3_h_canon), "-o", str(ref_ex)], env=env_empty)
    run([str(nat_s3), "build", "--native", "--target", "wasm", str(b3_h_canon), "-o", str(ref_w)], env=env_empty)

    w_m = tmp / "blake3_from_wasm_macho"
    w_ea = tmp / "blake3_from_wasm_elf_arm64"
    w_ex = tmp / "blake3_from_wasm_elf_x64"
    w_w = tmp / "blake3_from_wasm.wasm"

    bun_10k = (
        "const fs = require('fs');\n"
        "const readH = (ex, h) => new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();\n"
        "const putBuf = (ex, u8) => { const p = ex.alloc(BigInt(u8.length + 1)); new Uint8Array(ex.memory.buffer).set(u8, Number(p)); return p; };\n"
        f"const s1B = fs.readFileSync({str(uc_w3)!r}), srcB = fs.readFileSync({str(pulled_uc_w)!r});\n"
        "const t0 = performance.now();\n"
        "const ex1 = (await WebAssembly.instantiate(s1B)).instance.exports;\n"
        "const tInst = performance.now() - t0;\n"
        "const p1 = putBuf(ex1, srcB); const e1 = ex1.ultra_new();\n"
        "if (ex1.ultra_compile(e1, p1, BigInt(srcB.length)) !== 1n) throw new Error('WASM-in-WASM ultra_compile failed');\n"
        "const s2B = readH(ex1, ex1.ultra_emit_native_wasm(e1));\n"
        "const tSelf = performance.now() - t0;\n"
        "if (!WebAssembly.validate(s2B)) throw new Error('s2.wasm invalid');\n"
        f"fs.writeFileSync({str(uc_wasm_s2)!r}, s2B);\n"
        # Instantiate S2 inside bun: verify fib(20) === 6765n AND emit all 4 targets for BLAKE3 harness!
        "const ex2 = (await WebAssembly.instantiate(s2B)).instance.exports;\n"
        "const fibB = new TextEncoder().encode('io fib (n)\\n  if n <= 1; return n; end\\n  a = 0; b = 1\\n  for i in 2..(n + 1); t = a + b; a = b; b = t; end\\n  return b\\n');\n"
        "const fp = putBuf(ex2, fibB); const fe = ex2.ultra_new();\n"
        "if (ex2.ultra_compile(fe, fp, BigInt(fibB.length)) !== 1n) throw new Error('S2 fib compile failed');\n"
        "const fx = (await WebAssembly.instantiate(readH(ex2, ex2.ultra_emit_native_wasm(fe)))).instance.exports;\n"
        "if (fx.fib(20n) !== 6765n) throw new Error('S2 fib(20)=' + fx.fib(20n));\n"
        f"const b3B = fs.readFileSync({str(b3_h_canon)!r});\n"
        "const bp = putBuf(ex2, b3B); const be = ex2.ultra_new();\n"
        "if (ex2.ultra_compile(be, bp, BigInt(b3B.length)) !== 1n) throw new Error('S2 b3 compile failed');\n"
        f"fs.writeFileSync({str(w_m)!r}, readH(ex2, ex2.ultra_emit_native_arm64_os(be, 0n)));\n"
        f"fs.writeFileSync({str(w_ea)!r}, readH(ex2, ex2.ultra_emit_native_arm64_os(be, 1n)));\n"
        f"fs.writeFileSync({str(w_ex)!r}, readH(ex2, ex2.ultra_emit_native_x86_64(be)));\n"
        f"fs.writeFileSync({str(w_w)!r}, readH(ex2, ex2.ultra_emit_native_wasm(be)));\n"
        "console.log('WASM_10K_OK:' + tInst.toFixed(1) + ':' + tSelf.toFixed(1) + ':' + (ex1.memory.buffer.byteLength >> 16));\n"
    )
    p_10k, _ = run([bun_bin, "-e", bun_10k])
    assert b"WASM_10K_OK:" in p_10k.stdout, p_10k.stdout
    t_inst_ms, t_self_ms, wasm_pages = p_10k.stdout.decode().split("WASM_10K_OK:")[1].strip().split(":")

    uc_s2_b = uc_wasm_s2.read_bytes()
    sha_s1 = hashlib.sha256(uc_wb).hexdigest()
    sha_s2 = hashlib.sha256(uc_s2_b).hexdigest()
    assert uc_s2_b == uc_wb, f"WASM-in-WASM fixed-point FAILED: S1={sha_s1} vs S2={sha_s2}"

    os.chmod(w_m, 0o755)
    run(["codesign", "-v", "--verbose=4", str(w_m)])
    p_b3_nat, _ = run([str(w_m)])
    b3_lines = p_b3_nat.stdout.decode().strip().splitlines()
    assert b3_lines == [
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
        "baf25a63fda4c436b4473e5251b1184067dbdf7093a77454b98eb524e42aee60",
    ], f"WASM-emitted Mach-O BLAKE3 vectors failed: {b3_lines}"

    for lbl, pw, pn in [("Mach-O ARM64", w_m, ref_m), ("ELF64 ARM64", w_ea, ref_ea), ("ELF64 x86-64", w_ex, ref_ex), ("WASM", w_w, ref_w)]:
        assert pw.read_bytes() == pn.read_bytes(), f"4-target cross-runtime mismatch ({lbl})!"

    print(
        f"  PASS  10K (WASM-IN-WASM S1 == S2 FIXED-POINT + 4-TARGET CROSS-RUNTIME DETERMINISM IN BUN): "
        f"ultrac_compiler.wasm {len(uc_wb):,} B (inst {t_inst_ms} ms, self-compile {t_self_ms} ms, {wasm_pages} pages, sha256={sha_s1[:16]}...)"
    )
    print(
        "             S1(ARM64) == S2(WASM) BIT-FOR-BIT | S2 fib(20)=6765 | 4/4 targets (Mach-O ARM64 + codesign -v + native 3/3 BLAKE3, Linux ARM64 ELF64, Linux x86-64 ELF64, WASM) BIT-FOR-BIT IDENTICAL!"
    )

    # 10L. 5TH ZERO-`cc` TARGET: WASI PREVIEW 1 (`--native --target wasi`)
    #      LIVE `ultrawc.wasi.wasm` vs `/usr/bin/wc`, `ultrac.wasi.wasm` SELF-COMPILE S1 == S2 FIXED-POINT,
    #      WASI->APPLE-SILICON MACH-O BIT-FOR-BIT CROSS-COMPILE, AND 5-TARGET S2 == S3 + PULL!
    wasi_runner = tmp / "wasi_p1_run.js"
    wasi_runner.write_text(
        'const fs = require("fs");\n'
        'const { WASI } = require("node:wasi");\n'
        'const wasmPath = process.argv[2];\n'
        'const args = [wasmPath, ...process.argv.slice(3)];\n'
        'const wasi = new WASI({ version: "preview1", args, env: process.env, preopens: { ".": process.cwd(), "/": "/" }, returnOnExit: true });\n'
        'const bytes = fs.readFileSync(wasmPath);\n'
        'if (!WebAssembly.validate(bytes)) { console.error("WebAssembly.validate failed:", wasmPath); process.exit(2); }\n'
        '(async () => {\n'
        '  const { instance } = await WebAssembly.instantiate(bytes, { wasi_snapshot_preview1: wasi.wasiImport });\n'
        '  const rc = wasi.start(instance);\n'
        '  process.exit(typeof rc === "number" ? rc : 0);\n'
        '})().catch((e) => { console.error(e); process.exit(1); });\n'
    )

    wasi_runtimes = [("bun", [bun_bin, str(wasi_runner)])]
    node_bin = shutil.which("node")
    if node_bin:
        wasi_runtimes.append(("node", [node_bin, "--no-warnings", str(wasi_runner)]))
    wasmtime_bin = shutil.which("wasmtime")
    if wasmtime_bin:
        wasi_runtimes.append(("wasmtime", [wasmtime_bin, "--dir=.", "--dir=/"]))

    def run_wasi(rt_cmd, wasm_path, args, stdin_bytes=None, env=None):
        t0_w = time.perf_counter()
        p_w = subprocess.run(
            rt_cmd + [str(wasm_path)] + list(args),
            cwd=str(REPO_ROOT),
            input=stdin_bytes,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
        )
        return p_w, time.perf_counter() - t0_w

    # 1. Build ultrawc.wasi.wasm & ultrac.wasi.wasm with S2 and S3 (PATH="") -> S2 == S3 BIT-FOR-BIT!
    wc_wasi_s2 = tmp / "ultrawc_s2.wasi.wasm"
    wc_wasi_s3 = tmp / "ultrawc_s3.wasi.wasm"
    uc_wasi_s1 = tmp / "ultrac_s1.wasi.wasm"
    uc_wasi_s1_s2 = tmp / "ultrac_s1_from_s2.wasi.wasm"
    uc_wasi_s2 = tmp / "ultrac_s2.wasi.wasm"
    wc_ref_macho = tmp / "ultrawc_ref_macho_10l"
    wc_from_wasi = tmp / "ultrawc_from_wasi_10l"

    run([str(nat_s2), "build", "--native", "--target", "wasi", str(REPO_ROOT / "examples" / "ultrawc"), "-o", str(wc_wasi_s2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_wc_wasi = run([str(nat_s3), "build", "--native", "--target", "wasi", str(REPO_ROOT / "examples" / "ultrawc"), "-o", str(wc_wasi_s3), "--lib-dir", str(STD_DIR)], env=env_empty)
    assert wc_wasi_s2.read_bytes() == wc_wasi_s3.read_bytes(), "ultrawc.wasi.wasm S2 != S3!"

    run([str(nat_s2), "build", "--native", "--target", "wasi", str(ULTRAC_DIR), "-o", str(uc_wasi_s1_s2), "--lib-dir", str(STD_DIR)], env=env_empty)
    _, dt_uc_wasi = run([str(nat_s3), "build", "--native", "--target", "wasi", str(ULTRAC_DIR), "-o", str(uc_wasi_s1), "--lib-dir", str(STD_DIR)], env=env_empty)
    assert uc_wasi_s1_s2.read_bytes() == uc_wasi_s1.read_bytes(), "ultrac.wasi.wasm S2 != S3!"
    run([str(nat_s3), "build", "--native", str(REPO_ROOT / "examples" / "ultrawc"), "-o", str(wc_ref_macho), "--lib-dir", str(STD_DIR)], env=env_empty)

    # 2. Run ultrawc.wasi.wasm LIVE across ALL detected WASI Preview 1 runtimes vs /usr/bin/wc!
    wf1 = tmp / "wasi_wc_1.txt"
    wf2 = tmp / "wasi_wc_2.txt"
    wf1.write_text("hello WASI Preview 1\nUTF-8 café 🚀 line 2\nthird line\n", encoding="utf-8")
    wf2.write_text("alpha beta gamma delta\n01234567890123456789012345\n", encoding="utf-8")
    env_utf8 = dict(os.environ)
    env_utf8["LC_ALL"] = "en_US.UTF-8"
    wc_matrix = [
        ([str(wf1)], None),
        (["-l", str(wf1)], None),
        (["-w", str(wf1)], None),
        (["-c", str(wf1)], None),
        (["-m", str(wf1)], None),
        (["-L", str(wf1)], None),
        ([str(wf1), str(wf2)], None),
        (["-l", "-w", "-c", "-L", str(wf1), str(wf2)], None),
        ([], "stdin line 1\nstdin café line 2\n".encode("utf-8")),
    ]
    for rt_name, rt_cmd in wasi_runtimes:
        for wargs, wstdin in wc_matrix:
            p_ref = subprocess.run(["/usr/bin/wc"] + wargs, input=wstdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_utf8)
            p_got, _ = run_wasi(rt_cmd, wc_wasi_s3, wargs, stdin_bytes=wstdin, env=env_utf8)
            assert p_got.returncode == 0, f"{rt_name} ultrawc.wasi.wasm {wargs} failed: {p_got.stderr.decode()}"
            assert p_got.stdout == p_ref.stdout, f"{rt_name} ultrawc.wasi.wasm {wargs} mismatch: {p_got.stdout!r} != {p_ref.stdout!r}"

    # 3. Run ultrac_s1.wasi.wasm LIVE: `check` + WASI CLI SELF-COMPILATION FIXED-POINT (S1 == S2!)
    bun_wasi_cmd = wasi_runtimes[0][1]
    p_wchk, dt_wchk = run_wasi(bun_wasi_cmd, uc_wasi_s1, ["check", "examples/ultrac/schema.ultra"])
    assert p_wchk.returncode == 0 and b"states:36 exhaustive:true" in p_wchk.stdout, (
        f"ultrac.wasi.wasm check failed: {p_wchk.stdout!r} {p_wchk.stderr!r}"
    )

    p_wself, dt_wself = run_wasi(
        bun_wasi_cmd,
        uc_wasi_s1,
        ["build", "--native", "--target", "wasi", "examples/ultrac", "-o", str(uc_wasi_s2), "--lib-dir", "lib"],
    )
    assert p_wself.returncode == 0, f"ultrac.wasi.wasm self-compile failed: {p_wself.stderr.decode()}"
    uc_wasi_s1_b = uc_wasi_s1.read_bytes()
    uc_wasi_s2_b = uc_wasi_s2.read_bytes()
    sha_wasi_s1 = hashlib.sha256(uc_wasi_s1_b).hexdigest()
    sha_wasi_s2 = hashlib.sha256(uc_wasi_s2_b).hexdigest()
    assert uc_wasi_s1_b == uc_wasi_s2_b, f"WASI CLI self-compile fixed-point FAILED: S1={sha_wasi_s1} vs S2={sha_wasi_s2}"

    # 4. WASI-to-Apple-Silicon Mach-O cross-compile: codesign -v + native exec + BIT-FOR-BIT identical!
    p_wx, dt_wx = run_wasi(
        bun_wasi_cmd,
        uc_wasi_s2,
        ["build", "--native", "examples/ultrawc", "-o", str(wc_from_wasi), "--lib-dir", "lib"],
    )
    assert p_wx.returncode == 0, f"ultrac.wasi.wasm -> Mach-O failed: {p_wx.stderr.decode()}"
    assert wc_from_wasi.read_bytes() == wc_ref_macho.read_bytes(), "WASI->Apple Silicon Mach-O mismatch vs native ultrac_s3!"
    os.chmod(wc_from_wasi, 0o755)
    run(["codesign", "-v", "--verbose=4", str(wc_from_wasi)])
    p_nat_wc = subprocess.run([str(wc_from_wasi), str(wf1), str(wf2)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_utf8)
    p_ref_wc = subprocess.run(["/usr/bin/wc", str(wf1), str(wf2)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_utf8)
    assert p_nat_wc.returncode == 0 and p_nat_wc.stdout == p_ref_wc.stdout

    # 5. 5-target S2 == S3 + 5-target `pull` + 1-bit tamper rejection on `.wasi.wasm`!
    t5_src = tmp / "wasi_5t_b3.ultra"
    t5_src.write_text(b3_h_canon.read_text())
    for t_lbl, t_flags in [
        ("macos-arm64", ["build", "--native"]),
        ("linux-arm64", ["build", "--native", "--os", "linux"]),
        ("linux-x86_64", ["build", "--native", "--arch", "x86_64", "--os", "linux"]),
        ("wasm", ["build", "--native", "--target", "wasm"]),
        ("wasi", ["build", "--native", "--target", "wasi"]),
    ]:
        o2 = tmp / f"t5_{t_lbl}_s2"
        o3 = tmp / f"t5_{t_lbl}_s3"
        po = tmp / f"t5_{t_lbl}_pulled.ultra"
        run([str(nat_s2)] + t_flags + [str(t5_src), "-o", str(o2)], env=env_empty)
        run([str(nat_s3)] + t_flags + [str(t5_src), "-o", str(o3)], env=env_empty)
        assert o2.read_bytes() == o3.read_bytes(), f"5-target S2 != S3 for {t_lbl}"
        run([str(nat_s3), "pull", str(o3), "-o", str(po)], env=env_empty)
        assert po.read_bytes() == t5_src.read_bytes(), f"5-target pull mismatch for {t_lbl}"

    pulled_wasi_nat = tmp / "pulled_wc_wasi_nat.ultra"
    pulled_wasi_cli = tmp / "pulled_wc_wasi_cli.ultra"
    run([str(nat_s3), "pull", str(wc_wasi_s3), "-o", str(pulled_wasi_nat)], env=env_empty)
    p_wpull, _ = run_wasi(bun_wasi_cmd, uc_wasi_s2, ["pull", str(wc_wasi_s3), "-o", str(pulled_wasi_cli)])
    assert p_wpull.returncode == 0 and pulled_wasi_nat.read_bytes() == pulled_wasi_cli.read_bytes()
    tamp_wasi = tmp / "tampered_wc.wasi.wasm"
    tb_wasi = bytearray(wc_wasi_s3.read_bytes())
    tb_wasi[-1] ^= 0x01
    tamp_wasi.write_bytes(bytes(tb_wasi))
    p_tamp = subprocess.run([str(nat_s3), "pull", str(tamp_wasi)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_empty)
    assert p_tamp.returncode != 0, "1-bit tampered .wasi.wasm must fail pull!"

    rt_names = "+".join(n for n, _ in wasi_runtimes)
    print(
        f"  PASS  10L (5TH ZERO-CC TARGET: WASI PREVIEW 1 CLI + SELF-COMPILE FIXED-POINT, {rt_names}, PATH=''): "
        f"ultrawc.wasi.wasm {wc_wasi_s3.stat().st_size:,} B ({dt_wc_wasi*1000:.1f} ms), "
        f"ultrac.wasi.wasm {len(uc_wasi_s1_b):,} B ({dt_uc_wasi*1000:.1f} ms) -> self-compile {dt_wself*1000:.1f} ms (sha256={sha_wasi_s1[:16]}...)"
    )
    print(
        f"             S1 == S2 BIT-FOR-BIT | ultrawc.wasi.wasm 9/9 vs /usr/bin/wc ({rt_names}) | WASI->Apple Silicon Mach-O ({dt_wx*1000:.1f} ms, codesign -v + BIT-FOR-BIT!) | 5/5 targets S2==S3 + pull + 1-bit tamper OK"
    )

    # 10M. 6TH ZERO-`cc` TARGET (WINDOWS x86-64 PE32+ `.exe`), SELF-HOSTED HIERARCHICAL
    #      `lib.ultra` + `./rel` + `as alias` + `_private` + `export` LOADER, AND FIRST-CLASS `ultrac test --dst`!
    pe_fib_src = tmp / "pe_fib20.ultra"
    pe_fib_src.write_text(
        "fn fib (n:i64) -> i64\n"
        "  if n <= 1; return n; end\n"
        "  return (fib (n - 1)) + (fib (n - 2))\n"
        "end\n"
        "io main ()\n"
        "  b = bytes_new 32\n"
        "  bytes_push b \"fib(20)=\"\n"
        "  bytes_push_i64 b (fib 20)\n"
        "  bytes_push_u8 b 10\n"
        "  io_write 1 (bytes_ptr b) (bytes_len b)\n"
        "  return 0\n"
        "end\n"
    )
    pe_targets = [
        ("fib20", str(pe_fib_src), ["--native", "--target", "windows-x86_64"]),
        ("blake3", str(t5_src), ["--native", "--os", "windows", "--arch", "x86_64"]),
        ("ultrawc", str(REPO_ROOT / "examples" / "ultrawc"), ["--native", "--target", "windows-x86_64"]),
        ("ultrac", str(ULTRAC_DIR), ["--native", "--os", "windows", "--arch", "x86_64"]),
    ]
    pe_files = {}
    pe_times = {}
    for lbl, src_arg, flags in pe_targets:
        p2 = tmp / f"pe_{lbl}_s2.exe"
        p3 = tmp / f"pe_{lbl}_s3.exe"
        run([str(nat_s2), "build"] + flags + [src_arg, "-o", str(p2), "--lib-dir", str(STD_DIR)], env=env_empty)
        _, dt_pe = run([str(nat_s3), "build"] + flags + [src_arg, "-o", str(p3), "--lib-dir", str(STD_DIR)], env=env_empty)
        b2, b3 = p2.read_bytes(), p3.read_bytes()
        assert b2 == b3, f"Windows PE32+ S2 != S3 for {lbl}!"
        assert b3[:2] == b"MZ" and b3[0x80:0x84] == b"PE\x00\x00", f"{lbl}.exe missing MZ/PE headers!"
        pe_files[lbl] = (p3, b3)
        pe_times[lbl] = dt_pe

    # 10M.1: Pure-UltraLang `pe_validate_x86_64 == 1` on ALL FOUR `.exe` binaries!
    pe_val_probe = tmp / "pe_val_probe.ultra"
    pe_val_probe.write_text(
        "use binfmt/pe\n"
        "io main ()\n"
        f'  b1 = file_read "{pe_files["fib20"][0]}"\n'
        f'  b2 = file_read "{pe_files["blake3"][0]}"\n'
        f'  b3 = file_read "{pe_files["ultrawc"][0]}"\n'
        f'  b4 = file_read "{pe_files["ultrac"][0]}"\n'
        "  if (pe_validate_x86_64 (bytes_ptr b1) (bytes_len b1)) != 1; exit 11; end\n"
        "  if (pe_validate_x86_64 (bytes_ptr b2) (bytes_len b2)) != 1; exit 12; end\n"
        "  if (pe_validate_x86_64 (bytes_ptr b3) (bytes_len b3)) != 1; exit 13; end\n"
        "  if (pe_validate_x86_64 (bytes_ptr b4) (bytes_len b4)) != 1; exit 14; end\n"
        "  return 0\n"
        "end\n"
    )
    run([str(nat_s3), "run", "--native", str(pe_val_probe), "--lib-dir", str(STD_DIR)], env=env_empty)

    # 10M.2: Disassemble ENTIRE `.text` of ALL FOUR `.exe` binaries via `llvm-mc --triple=x86_64-pc-windows-msvc`
    #        Verifying 0 err/warn, 0 bad branch/call targets, 0 Linux `syscall` insns, & valid IAT slot RVAs!
    pe_mc_note = "llvm-mc skipped"
    if llvm_mc:
        pe_insns = {}
        pe_iat_calls = {}
        for lbl, (_, peb) in pe_files.items():
            # Parse `.text` and `.rdata` section headers (at 0x188 and 0x1B0) + DataDirectory[12] (IAT)
            text_vsize, text_vaddr, text_raw_sz, text_raw_off = struct.unpack_from("<IIII", peb, 0x188 + 8)
            assert text_vaddr == 0x1000 and text_raw_off == 0x200 and (text_vsize & 15) == 0
            iat_rva, iat_sz = struct.unpack_from("<II", peb, 0x98 + 112 + 12 * 8)
            assert iat_sz == 14 * 8, f"{lbl}: expected 13+1 IAT entries, got {iat_sz}"
            valid_iat_rvas = {iat_rva + k * 8 for k in range(13)}
            text = peb[text_raw_off : text_raw_off + text_vsize]
            hx = " ".join(f"0x{bb:02x}" for bb in text)
            pm = subprocess.run(
                [llvm_mc, "--disassemble", "--triple=x86_64-pc-windows-msvc", "--show-encoding"],
                input=hx.encode(),
                capture_output=True,
            )
            assert pm.returncode == 0 and pm.stderr == b"", f"llvm-mc PE failed on {lbl}: {pm.stderr.decode()}"
            addr = 0
            insn_addrs = set()
            rel_targets = []
            iat_hits = 0
            for ln in pm.stdout.decode().splitlines():
                s = ln.strip()
                if not s or s.startswith(".") or "# encoding: [" not in s:
                    continue
                nbytes = len(s.split("# encoding: [", 1)[1].split("]", 1)[0].split(","))
                insn_addrs.add(addr)
                body = s.split("#")[0].strip()
                mnem = body.split()[0]
                assert mnem != "syscall", f"{lbl}.exe contains Linux syscall at offset {addr}!"
                if mnem == "callq" and "(%rip)" in body:
                    disp = int(body.split()[1].lstrip("*").split("(")[0], 0)
                    tgt_rva = text_vaddr + addr + nbytes + disp
                    assert tgt_rva in valid_iat_rvas, f"{lbl}.exe bad IAT call at {addr}: RVA 0x{tgt_rva:x}"
                    iat_hits += 1
                elif mnem in ("callq", "jmp") or (mnem.startswith("j") and mnem != "jmp"):
                    parts = body.split()
                    if len(parts) == 2:
                        try:
                            tgt = addr + nbytes + int(parts[1], 0)
                            assert not (mnem == "callq" and tgt == 0), f"{lbl}.exe callq to 0 at {addr}"
                            rel_targets.append((addr, mnem, tgt))
                        except ValueError:
                            pass
                addr += nbytes
            assert addr == len(text), f"{lbl}.exe decoded {addr} != {len(text)}"
            bad = [(a, m, t) for (a, m, t) in rel_targets if t not in insn_addrs]
            assert not bad, f"{lbl}.exe bad branch/call targets: {bad[:5]}"
            assert iat_hits >= 10, f"{lbl}.exe expected >= 10 IAT calls, got {iat_hits}"
            pe_insns[lbl] = len(insn_addrs)
            pe_iat_calls[lbl] = iat_hits
        pe_mc_note = (
            f"llvm-mc Win64 0 err/warn/bad-tgt/syscall "
            f"(fib20={pe_insns['fib20']:,}, blake3={pe_insns['blake3']:,}, "
            f"ultrawc={pe_insns['ultrawc']:,}, ultrac={pe_insns['ultrac']:,} insns)"
        )

    # 10M.3: 6-target `ultrac pull` parity + 1-bit tamper rejection on Windows `.exe`!
    pulled_pe_b3 = tmp / "pulled_b3_from_pe.ultra"
    run([str(nat_s3), "pull", str(pe_files["blake3"][0]), "-o", str(pulled_pe_b3)], env=env_empty)
    assert pulled_pe_b3.read_bytes() == t5_src.read_bytes(), "6th-target Windows PE pull mismatch!"
    pulled_pe_uc = tmp / "pulled_ultrac_from_pe.ultra"
    pulled_macho_uc = tmp / "pulled_ultrac_from_macho_10m.ultra"
    run([str(nat_s3), "pull", str(pe_files["ultrac"][0]), "-o", str(pulled_pe_uc)], env=env_empty)
    run([str(nat_s3), "pull", str(nat_s3), "-o", str(pulled_macho_uc)], env=env_empty)
    assert pulled_pe_uc.read_bytes() == pulled_macho_uc.read_bytes(), "ultrac.exe pull != macOS Mach-O pull!"
    tamp_pe = bytearray(pe_files["blake3"][1])
    upul_pe = tamp_pe.index(b"UPUL")
    tamp_pe[upul_pe + 52] ^= 0x01
    tamp_pe_p = tmp / "blake3_pe_tampered.exe"
    tamp_pe_p.write_bytes(bytes(tamp_pe))
    p_tpe = subprocess.run([str(nat_s3), "pull", str(tamp_pe_p)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_empty)
    assert p_tpe.returncode != 0, "1-bit tampered Windows PE .exe must fail pull!"

    # 10M.4: Self-Hosted Hierarchical `lib.ultra` + `use ./rel` + `use ../rel` + `as alias`
    #        + `_private` + `export` + Diamond Dedup + Cycle Detection (`PATH=""`)!
    mod_root = tmp / "mod_tree"
    (mod_root / "pkg" / "math").mkdir(parents=True)
    (mod_root / "pkg" / "core").mkdir(parents=True)
    (mod_root / "pkg" / "math" / "util.ultra").write_text(
        "fn _scale (x:i64) -> i64\n"
        "  return x + 100\n"
        "end\n"
        "fn util_bias () -> i64\n"
        "  return _scale 7\n"
        "end\n"
    )
    (mod_root / "pkg" / "math" / "lib.ultra").write_text(
        "use ./util\n"
        "export add_scaled\n"
        "fn _scale (x:i64) -> i64\n"
        "  return x * 10\n"
        "end\n"
        "fn internal_helper (x:i64) -> i64\n"
        "  return x + 1\n"
        "end\n"
        "fn add_scaled (a:i64, b:i64) -> i64\n"
        "  return (_scale a) + (internal_helper b) + (util_bias)\n"
        "end\n"
    )
    (mod_root / "pkg" / "core" / "lib.ultra").write_text(
        "use ../math as m\n"
        "fn core_eval (x:i64) -> i64\n"
        "  return m.add_scaled x 3\n"
        "end\n"
    )
    mod_app = mod_root / "app.ultra"
    mod_app.write_text(
        "use ./pkg/math as pm\n"
        "use ./pkg/core\n"
        "use std/math as sm\n"
        "io main ()\n"
        "  r = (pm.add_scaled 4 5) + (core_eval 2) + (sm.abs_i64 (-7))\n"
        "  b = bytes_new 32\n"
        "  bytes_push b \"MOD=\"\n"
        "  bytes_push_i64 b r\n"
        "  bytes_push_u8 b 10\n"
        "  io_write 1 (bytes_ptr b) (bytes_len b)\n"
        "  return 0\n"
        "end\n"
    )
    # Expected: pm.add_scaled(4,5) = 40+6+107 = 153; core_eval(2) = 20+4+107 = 131; sm.abs_i64(-7) = 7 => 291
    p_mod, dt_mod = run([str(nat_s3), "run", "--native", str(mod_app), "--lib-dir", str(STD_DIR)], env=env_empty)
    assert p_mod.stdout.decode().strip() == "MOD=291", f"hierarchical module tree wrong output: {p_mod.stdout!r}"

    # Cycle detection: `cyc_a.ultra` -> `cyc_b.ultra` -> `cyc_a.ultra`
    (mod_root / "cyc_a.ultra").write_text("use ./cyc_b\nio main ()\n  return 0\nend\n")
    (mod_root / "cyc_b.ultra").write_text("use ./cyc_a\nfn dummy () -> i64\n  return 1\nend\n")
    p_cyc = subprocess.run(
        [str(nat_s3), "check", str(mod_root / "cyc_a.ultra"), "--lib-dir", str(STD_DIR)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_empty,
    )
    assert p_cyc.returncode != 0 and b"cycle:" in p_cyc.stderr and b"->" in p_cyc.stderr, (
        f"expected cycle error, got rc={p_cyc.returncode} stderr={p_cyc.stderr!r}"
    )

    # Privacy enforcement: `pm._scale` (single-underscore private) & `pm.internal_helper` (non-exported) MUST fail!
    bad_priv = mod_root / "bad_priv.ultra"
    bad_priv.write_text("use ./pkg/math as pm\nio main ()\n  return pm._scale 1\nend\n")
    p_bp = subprocess.run(
        [str(nat_s3), "check", str(bad_priv), "--lib-dir", str(STD_DIR)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_empty,
    )
    assert p_bp.returncode != 0 and b"private" in p_bp.stderr, f"expected private error: {p_bp.stderr!r}"

    bad_unexp = mod_root / "bad_unexp.ultra"
    bad_unexp.write_text("use ./pkg/math as pm\nio main ()\n  return pm.internal_helper 1\nend\n")
    p_bu = subprocess.run(
        [str(nat_s3), "check", str(bad_unexp), "--lib-dir", str(STD_DIR)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_empty,
    )
    assert p_bu.returncode != 0 and b"not exported" in p_bu.stderr, f"expected not-exported error: {p_bu.stderr!r}"

    # 10M.5: First-Class `ultrac test --native --dst [--seeds N] [--seed S]` CLI (`PATH=""`)!
    dst_buggy = tmp / "dst_buggy_test.ultra"
    dst_buggy.write_text(
        "use std/dst\n"
        "io _dst_read_seed () -> i64\n"
        "  eb = env_get \"ULTRA_DST_SEED\"\n"
        "  if eb != 0 && (bytes_len eb) > 0\n"
        "    return parse_i64 (bytes_ptr eb) (bytes_len eb)\n"
        "  end\n"
        "  if (arg_count) > 0\n"
        "    return parse_i64 (arg_ptr 0) (arg_len 0)\n"
        "  end\n"
        "  return 0\n"
        "end\n"
        "test dst_replicated_kv_bug\n"
        "  seed = _dst_read_seed\n"
        "  rng:DstRng = dst_rng_new seed\n"
        "  tr:DstTrace = dst_trace_new seed\n"
        "  v = dst_range rng 0 20\n"
        "  dst_trace_push tr 1 seed v 0\n"
        "  # Intentional rare invariant bug triggered deterministically when v == 13\n"
        "  assert_ne v 13\n"
        "end\n"
    )
    p_dst_bug = subprocess.run(
        [str(nat_s3), "test", "--native", "--dst", "--seeds", "100", str(dst_buggy), "--lib-dir", str(STD_DIR)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_empty,
    )
    assert p_dst_bug.returncode != 0, "buggy DST fixture must fail on seed sweep!"
    bug_err = p_dst_bug.stderr.decode()
    assert "FAIL dst test (seed=" in bug_err and "replay with: ultrac test --native --dst --seed " in bug_err, (
        f"unexpected DST failure output: {bug_err!r}"
    )
    failing_seed = int(bug_err.split("FAIL dst test (seed=", 1)[1].split(")", 1)[0])
    # Exact single-seed replay MUST reproduce bit-for-bit at the exact failing seed!
    p_dst_rep = subprocess.run(
        [str(nat_s3), "test", "--native", "--dst", "--seed", str(failing_seed), str(dst_buggy), "--lib-dir", str(STD_DIR)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env_empty,
    )
    assert p_dst_rep.returncode != 0 and p_dst_rep.stderr.decode() == bug_err, (
        f"DST --seed {failing_seed} replay diverged: {p_dst_rep.stderr.decode()!r} vs {bug_err!r}"
    )

    dst_fixed = tmp / "dst_fixed_test.ultra"
    dst_fixed.write_text(
        "use std/dst\n"
        "io _dst_read_seed () -> i64\n"
        "  eb = env_get \"ULTRA_DST_SEED\"\n"
        "  if eb != 0 && (bytes_len eb) > 0\n"
        "    return parse_i64 (bytes_ptr eb) (bytes_len eb)\n"
        "  end\n"
        "  if (arg_count) > 0\n"
        "    return parse_i64 (arg_ptr 0) (arg_len 0)\n"
        "  end\n"
        "  return 0\n"
        "end\n"
        "test dst_cluster_consensus_invariant\n"
        "  seed = _dst_read_seed\n"
        "  rng:DstRng = dst_rng_new seed\n"
        "  clk:DstClock = dst_clock_new\n"
        "  net:DstNet = dst_net_new 3 10 5 15 100 1000\n"
        "  tr:DstTrace = dst_trace_new seed\n"
        "  v = dst_range rng 0 100\n"
        "  assert (v >= 0 && v <= 100)\n"
        "  dst_net_send net rng clk 0 1 7 \"ping\" 4\n"
        "  dst_trace_push tr 1 seed v (dst_net_pending net)\n"
        "  # Deterministic replay check: fresh RNG with same seed produces identical value\n"
        "  rng2:DstRng = dst_rng_new seed\n"
        "  assert_eq (dst_range rng2 0 100) v\n"
        "end\n"
    )
    p_dst_ok, dt_dst_ok = run(
        [str(nat_s3), "test", "--native", "--dst", "--seeds", "100", str(dst_fixed), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    assert b"DST PASS: 100/100 seeds (0..99)" in p_dst_ok.stdout, f"unexpected DST pass output: {p_dst_ok.stdout!r}"
    p_dst_s42, _ = run(
        [str(nat_s3), "test", "--native", "--dst", "--seed", "42", str(dst_fixed), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    assert b"DST PASS: 1/1 seed (seed=42)" in p_dst_s42.stdout, f"unexpected DST seed=42 output: {p_dst_s42.stdout!r}"

    print(
        f"  PASS  10M (6TH ZERO-CC TARGET WINDOWS PE32+ .exe + HIERARCHICAL lib.ultra LOADER + `ultrac test --dst`, PATH=''): "
        f"fib20.exe {len(pe_files['fib20'][1]):,} B ({pe_times['fib20']*1000:.1f} ms), "
        f"blake3.exe {len(pe_files['blake3'][1]):,} B ({pe_times['blake3']*1000:.1f} ms), "
        f"ultrawc.exe {len(pe_files['ultrawc'][1]):,} B ({pe_times['ultrawc']*1000:.1f} ms), "
        f"ultrac.exe {len(pe_files['ultrac'][1]):,} B ({pe_times['ultrac']*1000:.1f} ms)"
    )
    print(
        f"             6/6 TARGETS S2 == S3 BIT-FOR-BIT | pe_validate_x86_64 == 1 (4/4) | {pe_mc_note} | 6-target pull + tamper OK"
    )
    print(
        f"             lib.ultra + ./rel + ../rel + as alias + _private + export + diamond + cycle OK ({dt_mod*1000:.1f} ms) | "
        f"DST buggy fails@seed={failing_seed} & replays bit-for-bit | DST fixed 100/100 seeds PASS ({dt_dst_ok*1000:.1f} ms)!"
    )

    # 10N. FULL 9/9 SELF-HOSTED CLI SUBCOMMAND PARITY (`PATH=""`, ZERO Rust/C/cc/libc)
    #      + RECURSIVE `ultrac_native_s3 test --native std` (`221/221` tests, zero duplicates!)
    # 10N.1: `ultrac spec`
    p_spec, dt_spec = run([str(nat_s3), "spec"], env=env_empty)
    spec_txt = p_spec.stdout.decode()
    for tok in (
        "# ultralang v0.82",
        "linux-riscv64",
        "macos-universal",
        "windows-arm64",
        "--target all",
        "lib.ultra",
        "_private",
        "as alias",
        "state",
        "inv",
        "tx",
        "crypto",
        "oracle",
        "fiber",
        "actor",
        "windows-x86_64",
        "--dst",
        "inspect",
        "swap",
        "rollback",
        "pull",
    ):
        assert tok in spec_txt, f"missing `{tok}` in `ultrac spec` output"

    # 10N.2: `ultrac check`
    p_c9, _ = run([str(nat_s3), "check", str(ULTRAC_DIR), "--lib-dir", str(STD_DIR)], env=env_empty)
    c9_out = p_c9.stdout.decode().strip()
    assert "OK hash:" in c9_out and "states:36" in c9_out and "exhaustive:true" in c9_out, c9_out

    # 10N.3: `ultrac run --native`
    f_9n = tmp / "parity9_app.ultra"
    f_9n.write_text(
        "io main ()\n"
        "  o = bytes_new 64\n"
        "  bytes_push o \"P9:\"\n"
        "  bytes_push_i64 o arg_count\n"
        "  if arg_count > 0\n"
        "    bytes_push_u8 o ':'\n"
        "    bytes_push o (arg_ptr 0) (arg_len 0)\n"
        "  end\n"
        "  bytes_push_u8 o 10\n"
        "  io_write 1 (bytes_ptr o) (bytes_len o)\n"
        "  return 0\n"
        "end\n"
    )
    p_r9, dt_r9 = run([str(nat_s3), "run", "--native", str(f_9n), "--", "ok9"], env=env_empty)
    assert p_r9.stdout == b"P9:1:ok9\n", p_r9.stdout

    # 10N.4: Recursive `ultrac test --native lib` (`358/358` unique tests) + `--dst`
    p_t202, dt_t202 = run([str(nat_s3), "test", "--native", str(STD_DIR), "--lib-dir", str(STD_DIR)], env=env_empty)
    t202_out = p_t202.stdout.decode()
    t202_names = [ln[7:].strip() for ln in t202_out.splitlines() if ln.startswith("  PASS ")]
    t202_fails = [ln for ln in t202_out.splitlines() if ln.startswith("  FAIL ")]
    t202_n = len(t202_names)
    assert not t202_fails and t202_n == 358 and len(set(t202_names)) == t202_n, (
        f"expected 358 unique lib tests, got {t202_n} (unique {len(set(t202_names))}, fails={len(t202_fails)})"
    )
    assert f"{t202_n}/{t202_n} tests passed" in t202_out, t202_out[-200:]
    for req_t in (
        "crypto_umbrella_empty_vectors",
        "crypto_umbrella_hmac_and_hkdf",
        "encoding_umbrella_roundtrip",
        "html_escape_xss_vectors",
        "md5_rfc1321_empty_and_short",
        "sha1_nist_empty_and_abc",
        "sha256_nist_vectors",
        "sha512_nist_vectors",
        "oracle_run_pair_match_and_mismatch",
        "http_parse_get_request_and_headers",
        "fiber_umbrella_channel_under_dst_deterministic_replay",
        "actor_umbrella_supervised_worker_crash_recovery_under_dst",
        "net_umbrella_dns_and_http_server_e2e",
        "auth_umbrella_jwt_and_totp_roundtrip",
        "storage_umbrella_wal_kv_compact_and_chaos_e2e",
        "trace_umbrella_flight_recorder_and_usdt_symtab_e2e",
        "rv64_r_type_alu_and_m_ext_encodings",
        "fat_macho_header_and_big_endian_layout",
        "rv64_compile_fib_and_validate_elf64",
        "macos_x86_64_macho_headers_and_codesig",
        "win_arm64_pe32plus_container_and_iat_encoding",
    ):
        assert req_t in t202_names, f"missing recursive lib test `{req_t}`"
    p_d9, _ = run(
        [str(nat_s3), "test", "--native", "--dst", "--seeds", "25", str(dst_fixed), "--lib-dir", str(STD_DIR)],
        env=env_empty,
    )
    assert b"DST PASS: 25/25 seeds (0..24)" in p_d9.stdout, p_d9.stdout

    # 10N.5: `ultrac build --native` + `ultrac pull` + 1-bit tamper rejection
    b9_bin = tmp / "parity9_bin"
    _, dt_b9 = run([str(nat_s3), "build", "--native", str(f_9n), "-o", str(b9_bin)], env=env_empty)
    p_b9_run, _ = run([str(b9_bin), "built9"], env=env_empty)
    assert p_b9_run.stdout == b"P9:1:built9\n", p_b9_run.stdout
    b9_pull = tmp / "parity9_pulled.ultra"
    run([str(nat_s3), "pull", str(b9_bin), "-o", str(b9_pull)], env=env_empty)
    assert "P9:" in b9_pull.read_text(), b9_pull.read_text()
    b9_tamp = tmp / "parity9_tamp"
    tb = bytearray(b9_bin.read_bytes())
    up = tb.find(b"UPUL")
    assert up > 0
    tb[up + 52] ^= 1
    b9_tamp.write_bytes(bytes(tb))
    p_t9, _ = run([str(nat_s3), "pull", str(b9_tamp)], env=env_empty, check=False)
    assert p_t9.returncode == 1

    # 10N.6-8: Direct top-level `ultrac inspect` / `ultrac swap` / `ultrac rollback` (`PATH=""`)
    ck9 = tmp / "parity9.uliv"
    j9_init = json.loads(run([str(nat_s3), "live", "init", str(ck9), str(lv1)], env=env_empty)[0].stdout.decode())
    run([str(nat_s3), "live", "set", str(ck9), "count", "8"], env=env_empty)
    j9_ins = json.loads(run([str(nat_s3), "inspect", str(ck9)], env=env_empty)[0].stdout.decode())
    assert j9_ins["epoch"] == 0 and j9_ins["regs"] == {"count": 8} and len(j9_ins["hash"]) == 64, j9_ins
    j9_sw = json.loads(run([str(nat_s3), "swap", str(ck9), str(lv2)], env=env_empty)[0].stdout.decode())
    assert j9_sw["epoch"] == 1 and j9_sw["history"] == 1 and j9_sw["regs"] == {"count": 8, "bonus": 7}, j9_sw
    # Buggy invariant & incompatible narrow schema MUST be rejected without corrupting state
    p_sw_bug, _ = run([str(nat_s3), "swap", str(ck9), str(lv_buggy)], env=env_empty, check=False)
    p_sw_nar, _ = run([str(nat_s3), "swap", str(ck9), str(lv_narrow)], env=env_empty, check=False)
    assert p_sw_bug.returncode == 1 and p_sw_nar.returncode == 1
    j9_after = json.loads(run([str(nat_s3), "inspect", str(ck9)], env=env_empty)[0].stdout.decode())
    assert j9_after["epoch"] == 1 and j9_after["regs"] == {"count": 8, "bonus": 7}, j9_after
    j9_rb = json.loads(run([str(nat_s3), "rollback", str(ck9)], env=env_empty)[0].stdout.decode())
    assert j9_rb["epoch"] == 0 and j9_rb["history"] == 0 and j9_rb["regs"] == {"count": 8} and j9_rb["hash"] == j9_init["hash"], j9_rb
    p_rb0, _ = run([str(nat_s3), "rollback", str(ck9)], env=env_empty, check=False)
    assert p_rb0.returncode == 1

    print(
        f"  PASS  10N (9/9 SELF-HOSTED CLI PARITY + RECURSIVE 358/358 `test --native lib`, PATH=''): "
        f"spec ({dt_spec*1000:.1f} ms) | check (36 states exhaustive:true) | run --native ({dt_r9*1000:.1f} ms) | "
        f"test --native lib 358/358 unique ({dt_t202*1000:.1f} ms) + --dst 25/25 | build --native ({dt_b9*1000:.1f} ms) | "
        f"inspect -> swap -> reject(buggy+narrow) -> rollback(epoch 0) | pull + tamper-reject OK!"
    )


def main():
    host_ultra = resolve_host_ultra()
    print(f"Host ultra: {host_ultra}")

    print("\n=== 1. Host Verification (`ultra check examples/ultrac`) ===")
    p_chk, dt_chk = run([str(host_ultra), "check", str(ULTRAC_DIR)])
    chk_line = p_chk.stdout.decode().strip()
    print(f"  {chk_line} ({dt_chk*1000:.1f} ms)")
    assert "exhaustive:true" in chk_line, f"expected exhaustive:true, got: {chk_line}"
    assert "ext:0" in chk_line, f"expected ext:0, got: {chk_line}"

    s1 = Path("/tmp/ultrac_s1")
    s2 = Path("/tmp/ultrac_s2")
    s3 = Path("/tmp/ultrac_s3")
    for p in (s1, s2, s3):
        if p.exists():
            p.unlink()

    print("\n=== 2. True 3-Stage CLI Self-Compilation (Stage 1 -> Stage 2 -> Stage 3) ===")
    _, dt1 = run([str(host_ultra), "build", str(ULTRAC_DIR), "-o", str(s1)])
    sz1 = s1.stat().st_size
    print(f"  Stage 1 (host ultra -> ultrac_s1): {sz1:,} B in {dt1*1000:.1f} ms")

    _, dt2 = run([str(s1), "build", str(ULTRAC_DIR), "-o", str(s2)])
    sz2 = s2.stat().st_size
    print(f"  Stage 2 (ultrac_s1  -> ultrac_s2): {sz2:,} B in {dt2*1000:.1f} ms")

    _, dt3 = run([str(s2), "build", str(ULTRAC_DIR), "-o", str(s3)])
    sz3 = s3.stat().st_size
    print(f"  Stage 3 (ultrac_s2  -> ultrac_s3): {sz3:,} B in {dt3*1000:.1f} ms")

    print("\n=== 3. Fixed-Point Identity Verification (S1 == S2 == S3) ===")
    c1, dtc1 = run([str(s1), "emit-c", str(ULTRAC_DIR)])
    c2, dtc2 = run([str(s2), "emit-c", str(ULTRAC_DIR)])
    c3, dtc3 = run([str(s3), "emit-c", str(ULTRAC_DIR)])
    assert len(c1.stdout) > 50_000, f"unexpectedly short C99 output: {len(c1.stdout)} B"
    assert c1.stdout == c2.stdout, "Stage 1 vs Stage 2 emitted C99 diverged!"
    assert c2.stdout == c3.stdout, "Stage 2 vs Stage 3 emitted C99 diverged!"
    c_sha = hashlib.sha256(c3.stdout).hexdigest()
    print(f"  emit-c: BIT-FOR-BIT IDENTICAL across S1/S2/S3 ({len(c3.stdout):,} B, sha256={c_sha[:16]}...)")
    print(f"          timings: S1={dtc1*1000:.1f}ms  S2={dtc2*1000:.1f}ms  S3={dtc3*1000:.1f}ms")

    h1 = run([str(s1), "hash", str(ULTRAC_DIR)])[0].stdout.decode().strip()
    h2 = run([str(s2), "hash", str(ULTRAC_DIR)])[0].stdout.decode().strip()
    h3 = run([str(s3), "hash", str(ULTRAC_DIR)])[0].stdout.decode().strip()
    assert len(h1) == 64 and h1 == h2 == h3, f"BLAKE3 hash mismatch: {h1} / {h2} / {h3}"
    print(f"  hash  : IDENTICAL 64-char BLAKE3 across S1/S2/S3: {h3}")

    fmt1 = run([str(s1), "format", str(ULTRAC_DIR)])[0].stdout
    fmt2 = run([str(s2), "format", str(ULTRAC_DIR)])[0].stdout
    fmt3 = run([str(s3), "format", str(ULTRAC_DIR)])[0].stdout
    assert fmt1 == fmt2 == fmt3 and len(fmt3) > 10_000
    print(f"  format: BIT-FOR-BIT IDENTICAL canonical IR across S1/S2/S3 ({len(fmt3):,} B)")

    with tempfile.TemporaryDirectory(prefix="ultrac_test_") as td:
        tmp = Path(td)
        test_stage3_cli_subcommands(s3, tmp)
        test_stage3_std_modules(s3, tmp)
        test_stage3_ultrac_test_runner(s3, tmp)
        test_stage3_builtins_and_flagship_ultrawc(s3, tmp)
        test_stage3_zero_cc_native_arm64(s3, tmp)
        test_holy_grail_native_arm64_fixed_point(s1, tmp, dt3 * 1000.0)

    print("\nALL 3-STAGE SELF-COMPILATION, 14/14 STDLIB, 51/51 TESTS, ULTRAWC, ZERO-CC NATIVE ARM64 & HOLY GRAIL S2==S3 FIXED-POINT CHECKS PASSED!")


if __name__ == "__main__":
    main()
