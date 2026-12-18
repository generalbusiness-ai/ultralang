#!/usr/bin/env python3
"""Comprehensive 120+ case differential torture suite for examples/ultrawc vs /usr/bin/wc."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

WC = "/usr/bin/wc"
REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_DIR = Path(__file__).resolve().parent


def resolve_ultra(argv: list[str]) -> Path:
    raw = argv[1] if len(argv) > 1 else "./target/release/ultra"
    p = Path(raw)
    if p.is_absolute():
        return p
    cwd_p = Path.cwd() / p
    if cwd_p.exists():
        return cwd_p.resolve()
    root_p = REPO_ROOT / p
    if root_p.exists():
        return root_p.resolve()
    return cwd_p


def run(
    cmd: list[str],
    *,
    input_bytes: bytes | None,
    cwd: Path,
    env: dict[str, str],
):
    kwargs: dict = {
        "stdout": subprocess.PIPE,
        "stderr": subprocess.PIPE,
        "cwd": str(cwd),
        "env": env,
    }
    if input_bytes is None:
        kwargs["stdin"] = subprocess.DEVNULL
    else:
        kwargs["input"] = input_bytes
    return subprocess.run(cmd, **kwargs)


def make_env(base: dict[str, str], overrides: dict[str, str | None] | None) -> dict[str, str]:
    env = base.copy()
    if overrides:
        for k, v in overrides.items():
            if v is None:
                env.pop(k, None)
            else:
                env[k] = v
    return env


def main() -> int:
    ultra = resolve_ultra(sys.argv)
    if not ultra.exists():
        print(f"error: ultra binary not found: {ultra}", file=sys.stderr)
        return 1

    with tempfile.TemporaryDirectory(prefix="ultrawc_e2e_") as tmp_s:
        tmp = Path(tmp_s)
        bin_path = tmp / "ultrawc"
        build = subprocess.run(
            [str(ultra), "build", str(SCRIPT_DIR), "-o", str(bin_path)],
            cwd=REPO_ROOT,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        if build.returncode != 0:
            print("error: ultra build failed", file=sys.stderr)
            print(build.stdout.decode("utf-8", "replace"), file=sys.stderr)
            print(build.stderr.decode("utf-8", "replace"), file=sys.stderr)
            return 1

        # === Fixtures ===
        (tmp / "empty.bin").write_bytes(b"")
        (tmp / "one_nl.txt").write_bytes(b"hello world\n")
        (tmp / "one_no_nl.txt").write_bytes(b"hello world")
        (tmp / "only_nls.txt").write_bytes(b"\n\n\n\n\n")
        (tmp / "only_ws.txt").write_bytes(b"   \t\r\v\f   ")
        (tmp / "multi.txt").write_bytes(b"alpha beta\ngamma\ndelta epsilon zeta\n")
        (tmp / "spaces.txt").write_bytes(b"  a\t\tb   c\n\n\t x  y \n")
        (tmp / "all_ascii_ws.txt").write_bytes(b"a\x09b\x0ac\x0bd\x0ce\x0df\x20g\x08h\x1bi\x00j\n")
        (tmp / "tabs.txt").write_bytes(b"\ta\n\t\tb\n1234567\tx\n")
        (tmp / "nonl_long_end.txt").write_bytes(b"ab\ncdefghijkl")
        (tmp / "nonl_long_start.txt").write_bytes(b"abcdefgh\nij")
        (tmp / "utf8.txt").write_bytes("héllo wörld\n日本語\n😀🚀👨‍👩‍👧‍👦\n".encode("utf-8"))
        (tmp / "utf8_nonl.txt").write_bytes("héllo\nwörld12345".encode("utf-8"))
        (tmp / "utf8_ws.txt").write_bytes(
            (
                "a\u00a0b\u1680c\u2000d\u2001e\u2002f\u2003g\u2004h\u2005i"
                "\u2006j\u2007k\u2008l\u2009m\u200an\u2028o\u2029p\u202fq"
                "\u205fr\u3000s\u0085t\u180eu\u2060v\ufeffw\n"
            ).encode("utf-8")
        )
        (tmp / "binary256.bin").write_bytes(bytes(range(256)))
        (tmp / "nul.bin").write_bytes(b"foo\x00bar baz\n\x00\x00\n")
        (tmp / "maxline.txt").write_bytes(b"abc\n" + b"x" * 120 + b"\nshort\n")
        (tmp / "large.txt").write_bytes(
            b"alpha beta gamma delta epsilon zeta eta theta iota kappa\n" * 6000
        )
        (tmp / "-dash.txt").write_bytes(b"-dash\nsecond line\n")
        (tmp / "space name.txt").write_bytes(b"spaced file name\n")
        (tmp / "tab\tname.txt").write_bytes(b"tabbed name\n")

        # Invalid UTF-8 fixtures
        (tmp / "inv_ff.bin").write_bytes(b"abc\xffdef\n")
        (tmp / "inv_a0.bin").write_bytes(b"abc\xa0def\n")
        (tmp / "inv_c3_sp.bin").write_bytes(b"\xc3 \n")
        (tmp / "inv_overlong2.bin").write_bytes(b"\xc0\xaf\xc1\xbf\n")
        (tmp / "inv_overlong3.bin").write_bytes(b"\xe0\x80\xaf\n")
        (tmp / "inv_surrogate.bin").write_bytes(b"a\xed\xa0\x80b\n")
        (tmp / "inv_overlong4.bin").write_bytes(b"\xf0\x80\x80\x80\n")
        (tmp / "inv_gt10ffff.bin").write_bytes(b"\xf4\x90\x80\x80\n")
        (tmp / "inv_eof_c2.bin").write_bytes(b"abc\xc2")
        (tmp / "inv_eof_e0a0.bin").write_bytes(b"abc\xe0\xa0")
        (tmp / "inv_eof_e080.bin").write_bytes(b"abc\xe0\x80")
        (tmp / "inv_eof_eda0.bin").write_bytes(b"abc\xed\xa0")
        (tmp / "inv_eof_ed9f.bin").write_bytes(b"abc\xed\x9f")
        (tmp / "inv_eof_f09080.bin").write_bytes(b"abc\xf0\x9f\x98")
        (tmp / "inv_eof_f080.bin").write_bytes(b"abc\xf0\x80")
        (tmp / "inv_eof_f490.bin").write_bytes(b"abc\xf4\x90")
        (tmp / "inv_eof_f48f.bin").write_bytes(b"abc\xf4\x8f")
        (tmp / "inv_mixed.bin").write_bytes(
            "héllo".encode("utf-8") + b"\xff\xfe" + "日本語\n".encode("utf-8")
        )

        # Sparse huge file (> 10^8 bytes) for wide number formatting
        with open(tmp / "huge123m.bin", "wb") as fh:
            fh.seek(123456789)
            fh.write(b"\n")

        # Directory, symlinks, unreadable file
        (tmp / "subdir").mkdir()
        os.symlink("one_nl.txt", tmp / "sym_file")
        os.symlink("subdir", tmp / "sym_dir")
        os.symlink("does_not_exist_target", tmp / "sym_broken")
        noaccess = tmp / "noaccess.txt"
        noaccess.write_bytes(b"secret\n")
        os.chmod(noaccess, 0o000)

        # Chunk-boundary straddling buffers (262144-byte io_read chunk boundary!)
        # 1. Word crossing 262144 boundary
        chunk_word = b"a" * 262140 + b"bbbbbbbb" + b" c\n"
        # 2. 2-byte UTF-8 'é' (c3 a9) straddling 262143..262144
        chunk_utf8_2b = b"a" * 262143 + "é".encode("utf-8") + b"xyz\n"
        # 3. 3-byte UTF-8 '日' (e6 97 a5) straddling 262142..262144 and 262143..262145
        chunk_utf8_3b_a = b"a" * 262142 + "日".encode("utf-8") + b"z\n"
        chunk_utf8_3b_b = b"a" * 262143 + "日".encode("utf-8") + b"z\n"
        # 4. 4-byte UTF-8 '😀' (f0 9f 98 80) straddling 262141..262144 and 262143..262146
        chunk_utf8_4b_a = b"a" * 262141 + "😀".encode("utf-8") + b"z\n"
        chunk_utf8_4b_b = b"a" * 262143 + "😀".encode("utf-8") + b"z\n"
        # 5. Unicode whitespace U+3000 straddling 262143..262145
        chunk_utf8_ws = b"a" * 262143 + "\u3000".encode("utf-8") + b"b\n"
        # 6. Invalid UTF-8 prefix at 262143 followed by ASCII at 262144 (file + stdin invariance)
        chunk_inv_split = b"a" * 262143 + b"\xe2\x80xyz\n"
        (tmp / "chunk_inv_split.bin").write_bytes(chunk_inv_split)
        # 7. Long line > 300KB crossing 262144 boundary with UTF-8
        chunk_long_line = ("é" * 150000 + "\nshort\n").encode("utf-8")

        base_env = os.environ.copy()
        env_utf8 = {"LC_ALL": "en_US.UTF-8"}
        env_c = {"LC_ALL": "C"}

        # (desc, args, stdin_bytes, env_override, check_exact_stderr)
        cases: list[tuple[str, list[str], bytes | None, dict[str, str | None], bool]] = [
            # === 1. Basic files & empty/edge files ===
            ("empty default", ["empty.bin"], None, env_utf8, True),
            ("empty -l", ["-l", "empty.bin"], None, env_utf8, True),
            ("empty -w", ["-w", "empty.bin"], None, env_utf8, True),
            ("empty -c", ["-c", "empty.bin"], None, env_utf8, True),
            ("empty -m", ["-m", "empty.bin"], None, env_utf8, True),
            ("empty -L", ["-L", "empty.bin"], None, env_utf8, True),
            ("empty -lwmL", ["-lwmL", "empty.bin"], None, env_utf8, True),
            ("only newlines -lwcL", ["-lwcL", "only_nls.txt"], None, env_utf8, True),
            ("only newlines -lwmL", ["-lwmL", "only_nls.txt"], None, env_utf8, True),
            ("only whitespace -lwcL", ["-lwcL", "only_ws.txt"], None, env_utf8, True),
            ("single line with nl", ["one_nl.txt"], None, env_utf8, True),
            ("single line no nl", ["one_no_nl.txt"], None, env_utf8, True),
            ("single line no nl -L", ["-L", "one_no_nl.txt"], None, env_utf8, True),
            ("single line no nl -cL", ["-cL", "one_no_nl.txt"], None, env_utf8, True),
            ("single line no nl -mL", ["-mL", "one_no_nl.txt"], None, env_utf8, True),
            ("nonl long end -lwcL", ["-lwcL", "nonl_long_end.txt"], None, env_utf8, True),
            ("nonl long end -lwmL", ["-lwmL", "nonl_long_end.txt"], None, env_utf8, True),
            ("nonl long start -lwcL", ["-lwcL", "nonl_long_start.txt"], None, env_utf8, True),
            ("utf8 nonl -L", ["-L", "utf8_nonl.txt"], None, env_utf8, True),
            ("utf8 nonl -mL", ["-mL", "utf8_nonl.txt"], None, env_utf8, True),
            ("utf8 nonl -mL C", ["-mL", "utf8_nonl.txt"], None, env_c, True),
            # === 2. All flag combinations & ordering & precedence ===
            ("flag -l", ["-l", "multi.txt"], None, env_utf8, True),
            ("flag -w", ["-w", "multi.txt"], None, env_utf8, True),
            ("flag -c", ["-c", "multi.txt"], None, env_utf8, True),
            ("flag -m", ["-m", "utf8.txt"], None, env_utf8, True),
            ("flag -L", ["-L", "maxline.txt"], None, env_utf8, True),
            ("combo -lw", ["-lw", "multi.txt"], None, env_utf8, True),
            ("combo -lc", ["-lc", "multi.txt"], None, env_utf8, True),
            ("combo -lm", ["-lm", "utf8.txt"], None, env_utf8, True),
            ("combo -lL", ["-lL", "maxline.txt"], None, env_utf8, True),
            ("combo -wc", ["-wc", "multi.txt"], None, env_utf8, True),
            ("combo -wm", ["-wm", "utf8.txt"], None, env_utf8, True),
            ("combo -wL", ["-wL", "maxline.txt"], None, env_utf8, True),
            ("combo -cL", ["-cL", "utf8.txt"], None, env_utf8, True),
            ("combo -mL", ["-mL", "utf8.txt"], None, env_utf8, True),
            ("combo -lwc", ["-lwc", "utf8.txt"], None, env_utf8, True),
            ("combo -lwm", ["-lwm", "utf8.txt"], None, env_utf8, True),
            ("combo -lwcL", ["-lwcL", "utf8.txt"], None, env_utf8, True),
            ("combo -lwmL", ["-lwmL", "utf8.txt"], None, env_utf8, True),
            ("reverse order -Lcwlm", ["-Lcwlm", "utf8.txt"], None, env_utf8, True),
            ("reverse order -Lmwlc", ["-Lmwlc", "utf8.txt"], None, env_utf8, True),
            ("precedence -cm", ["-cm", "utf8.txt"], None, env_utf8, True),
            ("precedence -mc", ["-mc", "utf8.txt"], None, env_utf8, True),
            ("precedence -c -m", ["-c", "-m", "utf8.txt"], None, env_utf8, True),
            ("precedence -m -c", ["-m", "-c", "utf8.txt"], None, env_utf8, True),
            ("precedence -m -c -m", ["-m", "-c", "-m", "utf8.txt"], None, env_utf8, True),
            ("repeated -llwwccmmLL", ["-llwwccmmLL", "utf8.txt"], None, env_utf8, True),
            ("separate -l -w -L", ["-l", "-w", "-L", "maxline.txt"], None, env_utf8, True),
            # === 3. Tabs & ASCII whitespace & binary & NULs ===
            ("tabs -L", ["-L", "tabs.txt"], None, env_utf8, True),
            ("tabs -mL", ["-mL", "tabs.txt"], None, env_utf8, True),
            ("spaces -lwcL", ["-lwcL", "spaces.txt"], None, env_utf8, True),
            ("all ascii ws -lwcL C", ["-lwcL", "all_ascii_ws.txt"], None, env_c, True),
            ("all ascii ws -lwcL UTF8", ["-lwcL", "all_ascii_ws.txt"], None, env_utf8, True),
            ("all ascii ws -lwmL UTF8", ["-lwmL", "all_ascii_ws.txt"], None, env_utf8, True),
            ("nul bytes -lwcL", ["-lwcL", "nul.bin"], None, env_utf8, True),
            ("nul bytes -lwmL", ["-lwmL", "nul.bin"], None, env_utf8, True),
            ("binary 0..255 -lwcL C", ["-lwcL", "binary256.bin"], None, env_c, True),
            ("binary 0..255 -lwmL C", ["-lwmL", "binary256.bin"], None, env_c, True),
            ("binary 0..255 -lwcL UTF8", ["-lwcL", "binary256.bin"], None, env_utf8, True),
            ("binary 0..255 -lwmL UTF8", ["-lwmL", "binary256.bin"], None, env_utf8, True),
            # === 4. Locale precedence & Unicode whitespace ===
            ("locale C -m", ["-m", "utf8.txt"], None, {"LC_ALL": "C"}, True),
            ("locale POSIX -m", ["-m", "utf8.txt"], None, {"LC_ALL": "POSIX"}, True),
            ("locale UTF-8 -m", ["-m", "utf8.txt"], None, {"LC_ALL": "UTF-8"}, True),
            ("locale C.UTF-8 -m", ["-m", "utf8.txt"], None, {"LC_ALL": "C.UTF-8"}, True),
            (
                "locale LC_ALL=C beats LC_CTYPE",
                ["-m", "utf8.txt"],
                None,
                {"LC_ALL": "C", "LC_CTYPE": "en_US.UTF-8", "LANG": "en_US.UTF-8"},
                True,
            ),
            (
                "locale empty LC_ALL uses LC_CTYPE",
                ["-m", "utf8.txt"],
                None,
                {"LC_ALL": "", "LC_CTYPE": "en_US.UTF-8", "LANG": "C"},
                True,
            ),
            (
                "locale fallback LANG=UTF-8",
                ["-m", "utf8.txt"],
                None,
                {"LC_ALL": None, "LC_CTYPE": None, "LANG": "en_US.UTF-8"},
                True,
            ),
            (
                "locale all unset defaults C",
                ["-m", "utf8.txt"],
                None,
                {"LC_ALL": None, "LC_CTYPE": None, "LANG": None},
                True,
            ),
            ("unicode ws -lwcL C", ["-lwcL", "utf8_ws.txt"], None, env_c, True),
            ("unicode ws -lwcL UTF8", ["-lwcL", "utf8_ws.txt"], None, env_utf8, True),
            ("unicode ws -lwmL UTF8", ["-lwmL", "utf8_ws.txt"], None, env_utf8, True),
            ("unicode ws -w UTF8", ["-w", "utf8_ws.txt"], None, env_utf8, True),
            ("unicode ws -wm UTF8", ["-wm", "utf8_ws.txt"], None, env_utf8, True),
            # === 5. Invalid UTF-8 torture ===
            ("inv_ff -lwmL UTF8", ["-lwmL", "inv_ff.bin"], None, env_utf8, True),
            ("inv_ff -lwcL UTF8", ["-lwcL", "inv_ff.bin"], None, env_utf8, True),
            ("inv_ff -w UTF8", ["-w", "inv_ff.bin"], None, env_utf8, True),
            ("inv_ff -m C", ["-m", "inv_ff.bin"], None, env_c, True),
            ("inv_a0 -lwmL UTF8", ["-lwmL", "inv_a0.bin"], None, env_utf8, True),
            ("inv_a0 -lwcL UTF8", ["-lwcL", "inv_a0.bin"], None, env_utf8, True),
            ("inv_a0 -lwcL C", ["-lwcL", "inv_a0.bin"], None, env_c, True),
            ("inv_c3_sp -lwmL UTF8", ["-lwmL", "inv_c3_sp.bin"], None, env_utf8, True),
            ("inv_overlong2 -lwmL UTF8", ["-lwmL", "inv_overlong2.bin"], None, env_utf8, True),
            ("inv_overlong3 -lwmL UTF8", ["-lwmL", "inv_overlong3.bin"], None, env_utf8, True),
            ("inv_surrogate -lwmL UTF8", ["-lwmL", "inv_surrogate.bin"], None, env_utf8, True),
            ("inv_surrogate -w UTF8", ["-w", "inv_surrogate.bin"], None, env_utf8, True),
            ("inv_overlong4 -lwmL UTF8", ["-lwmL", "inv_overlong4.bin"], None, env_utf8, True),
            ("inv_gt10ffff -lwmL UTF8", ["-lwmL", "inv_gt10ffff.bin"], None, env_utf8, True),
            ("inv_eof_c2 -lwmL UTF8", ["-lwmL", "inv_eof_c2.bin"], None, env_utf8, True),
            ("inv_eof_e0a0 -lwmL UTF8", ["-lwmL", "inv_eof_e0a0.bin"], None, env_utf8, True),
            ("inv_eof_e080 -lwmL UTF8", ["-lwmL", "inv_eof_e080.bin"], None, env_utf8, True),
            ("inv_eof_eda0 -lwmL UTF8", ["-lwmL", "inv_eof_eda0.bin"], None, env_utf8, True),
            ("inv_eof_ed9f -lwmL UTF8", ["-lwmL", "inv_eof_ed9f.bin"], None, env_utf8, True),
            ("inv_eof_f09080 -lwmL UTF8", ["-lwmL", "inv_eof_f09080.bin"], None, env_utf8, True),
            ("inv_eof_f080 -lwmL UTF8", ["-lwmL", "inv_eof_f080.bin"], None, env_utf8, True),
            ("inv_eof_f490 -lwmL UTF8", ["-lwmL", "inv_eof_f490.bin"], None, env_utf8, True),
            ("inv_eof_f48f -lwmL UTF8", ["-lwmL", "inv_eof_f48f.bin"], None, env_utf8, True),
            ("inv_mixed -lwmL UTF8", ["-lwmL", "inv_mixed.bin"], None, env_utf8, True),
            ("stdin inv utf8 -m", ["-m"], b"a\xffb\n", env_utf8, True),
            # === 6. Stdin & -- & huge widths ===
            ("stdin empty default", [], b"", env_utf8, True),
            ("stdin empty -l", ["-l"], b"", env_utf8, True),
            ("stdin empty -L", ["-L"], b"", env_utf8, True),
            ("stdin default", [], b"one two\nthree\n", env_utf8, True),
            ("stdin -l", ["-l"], b"one two\nthree\n", env_utf8, True),
            ("stdin -w", ["-w"], b"one two\nthree\n", env_utf8, True),
            ("stdin -c", ["-c"], b"one two\nthree\n", env_utf8, True),
            ("stdin -m", ["-m"], "héllo\n日本語\n".encode("utf-8"), env_utf8, True),
            ("stdin -mL", ["-mL"], "héllo\n日本語\n".encode("utf-8"), env_utf8, True),
            ("stdin -L no nl", ["-L"], b"abcdef", env_utf8, True),
            ("stdin --", ["--"], b"via double dash\n", env_utf8, True),
            ("stdin -l --", ["-l", "--"], b"a\nb\n", env_utf8, True),
            ("huge 123M -c", ["-c", "huge123m.bin"], None, env_utf8, True),
            ("huge 123M + small -c", ["-c", "huge123m.bin", "one_nl.txt"], None, env_utf8, True),
            # === 7. Multi-file totals & filenames ===
            ("2 files default", ["one_nl.txt", "multi.txt"], None, env_utf8, True),
            ("2 files -l", ["-l", "one_nl.txt", "multi.txt"], None, env_utf8, True),
            ("3 files -lwcL", ["-lwcL", "one_nl.txt", "maxline.txt", "spaces.txt"], None, env_utf8, True),
            ("3 files -lwmL", ["-lwmL", "utf8.txt", "maxline.txt", "one_no_nl.txt"], None, env_utf8, True),
            ("2 files -L one zero", ["-L", "one_nl.txt", "one_no_nl.txt"], None, env_utf8, True),
            ("2 files -L both zero", ["-L", "one_no_nl.txt", "empty.bin"], None, env_utf8, True),
            ("-- -dash.txt", ["--", "-dash.txt"], None, env_utf8, True),
            ("-l -- -dash.txt", ["-l", "--", "-dash.txt"], None, env_utf8, True),
            ("filename with spaces", ["space name.txt"], None, env_utf8, True),
            ("filename with tab", ["tab\tname.txt"], None, env_utf8, True),
            ("opt after filename", ["one_nl.txt", "-l"], None, env_utf8, True),
            ("/dev/null default", ["/dev/null"], None, env_utf8, True),
            ("/dev/null -c", ["-c", "/dev/null"], None, env_utf8, True),
            ("symlink to file", ["sym_file"], None, env_utf8, True),
            ("symlink to file -c", ["-c", "sym_file"], None, env_utf8, True),
            # === 8. Literal '-' filename (no '-' file -> error!) ===
            ("literal dash missing", ["-"], b"from stdin\n", env_utf8, True),
            ("literal dash after -- missing", ["--", "-"], b"from stdin\n", env_utf8, True),
            # === 9. Errors: missing, directory, symlink-dir, broken-symlink, chmod 000, empty arg, bad opts ===
            ("missing file", ["does_not_exist.txt"], None, env_utf8, True),
            ("missing + valid", ["does_not_exist.txt", "one_nl.txt"], None, env_utf8, True),
            ("two missing -> total", ["missing1.txt", "missing2.txt"], None, env_utf8, True),
            ("directory default", ["subdir"], None, env_utf8, True),
            ("directory -c", ["-c", "subdir"], None, env_utf8, True),
            ("directory + valid", ["subdir", "one_nl.txt"], None, env_utf8, True),
            ("symlink to dir", ["sym_dir"], None, env_utf8, True),
            ("broken symlink", ["sym_broken"], None, env_utf8, True),
            ("unreadable chmod 000", ["noaccess.txt"], None, env_utf8, True),
            ("unreadable chmod 000 -c", ["-c", "noaccess.txt"], None, env_utf8, True),
            ("empty path arg", [""], None, env_utf8, True),
            ("miss + dir + valid", ["nope.txt", "subdir", "one_nl.txt"], None, env_utf8, True),
            ("invalid opt -z", ["-z", "one_nl.txt"], None, env_utf8, False),
            ("invalid opt -lz", ["-lz", "one_nl.txt"], None, env_utf8, False),
            ("invalid opt --foo", ["--foo"], None, env_utf8, False),
            ("invalid opt --help", ["--help"], None, env_utf8, False),
            # === 10. Large files & 262KB chunk-boundary torture ===
            ("large file default", ["large.txt"], None, env_utf8, True),
            ("large file -l", ["-l", "large.txt"], None, env_utf8, True),
            ("large file -w", ["-w", "large.txt"], None, env_utf8, True),
            ("large file -c", ["-c", "large.txt"], None, env_utf8, True),
            ("large file -m", ["-m", "large.txt"], None, env_utf8, True),
            ("large file -L", ["-L", "large.txt"], None, env_utf8, True),
            ("large file -lwmL", ["-lwmL", "large.txt"], None, env_utf8, True),
            ("chunk boundary word", ["-lwcL"], chunk_word, env_utf8, True),
            ("chunk boundary 2B utf8", ["-lwmL"], chunk_utf8_2b, env_utf8, True),
            ("chunk boundary 3B utf8 a", ["-lwmL"], chunk_utf8_3b_a, env_utf8, True),
            ("chunk boundary 3B utf8 b", ["-lwmL"], chunk_utf8_3b_b, env_utf8, True),
            ("chunk boundary 4B utf8 a", ["-lwmL"], chunk_utf8_4b_a, env_utf8, True),
            ("chunk boundary 4B utf8 b", ["-lwmL"], chunk_utf8_4b_b, env_utf8, True),
            ("chunk boundary U+3000 ws", ["-lwmL"], chunk_utf8_ws, env_utf8, True),
            ("chunk boundary invalid split file", ["-lwmL", "chunk_inv_split.bin"], None, env_utf8, True),
            ("chunk boundary long utf8 line", ["-lwmL"], chunk_long_line, env_utf8, True),
        ]

        failures: list[str] = []
        total_cases = 0

        def run_case(
            desc: str,
            args: list[str],
            input_bytes: bytes | None,
            env_ov: dict[str, str | None],
            exact_stderr: bool,
        ) -> None:
            nonlocal total_cases
            total_cases += 1
            env = make_env(base_env, env_ov)
            ref = run([WC, *args], input_bytes=input_bytes, cwd=tmp, env=env)
            got = run([str(bin_path), *args], input_bytes=input_bytes, cwd=tmp, env=env)
            ok = ref.stdout == got.stdout and ref.returncode == got.returncode
            if exact_stderr:
                ok = ok and (ref.stderr == got.stderr)
            else:
                ok = ok and (bool(ref.stderr) == bool(got.stderr))
            if not ok:
                failures.append(
                    f"{desc}: args={args}\n"
                    f"  ref rc={ref.returncode} stdout={ref.stdout!r} stderr={ref.stderr!r}\n"
                    f"  got rc={got.returncode} stdout={got.stdout!r} stderr={got.stderr!r}"
                )

        try:
            for desc, args, inp, env_ov, exact_err in cases:
                run_case(desc, args, inp, env_ov, exact_err)

            # Also verify ultrawc stdin == file invariance on chunk-boundary invalid UTF-8!
            total_cases += 1
            env_u = make_env(base_env, env_utf8)
            u_file = run([str(bin_path), "-lwmL", "chunk_inv_split.bin"], input_bytes=None, cwd=tmp, env=env_u)
            u_stdin = run([str(bin_path), "-lwmL"], input_bytes=chunk_inv_split, cwd=tmp, env=env_u)
            exp_stdin_out = u_file.stdout.replace(b" chunk_inv_split.bin\n", b"\n")
            if u_stdin.stdout != exp_stdin_out or u_stdin.returncode != 0 or u_stdin.stderr != b"wc: stdin: Illegal byte sequence\n":
                failures.append(
                    f"chunk boundary invalid split stdin invariance failed:\n"
                    f"  expected={exp_stdin_out!r} got={u_stdin.stdout!r} err={u_stdin.stderr!r}"
                )

            # Also test literal file named "-" when it DOES exist!
            dash_file = tmp / "-"
            dash_file.write_bytes(b"literal dash file content\n")
            run_case("literal dash exists", ["-"], b"from stdin\n", env_utf8, True)
            run_case("literal dash after -- exists", ["--", "-"], b"from stdin\n", env_utf8, True)
            run_case("literal dash + file", ["-", "one_nl.txt"], b"from stdin\n", env_utf8, True)
            dash_file.unlink()
        finally:
            os.chmod(noaccess, 0o644)

        if failures:
            print(f"{len(failures)}/{total_cases} differential test(s) FAILED:", file=sys.stderr)
            for f in failures:
                print(f, file=sys.stderr)
            return 1

        print(f"ultrawc differential torture suite passed: {total_cases}/{total_cases} byte-for-byte parity!")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
