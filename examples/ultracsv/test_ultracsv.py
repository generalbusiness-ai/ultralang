#!/usr/bin/env python3
"""Differential test suite (>=25 tests) + 200,000-row benchmark for examples/ultracsv vs Python csv + json."""

import csv
from decimal import Decimal, InvalidOperation
import io
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time

ULTRACSV = sys.argv[1] if len(sys.argv) > 1 else "/tmp/ultracsv"
STRICT_INT_RE = re.compile(r"^-?[0-9]{1,18}$")
STRICT_NUM_RE = re.compile(r"^-?[0-9]+(\.[0-9]+)?$")


# --- Pure-Python reference implementation using stdlib `csv` + `json` ---

def ref_resolve_col(headers, spec):
    if spec in headers:
        return headers.index(spec)
    if STRICT_INT_RE.match(spec):
        idx = int(spec)
        if 1 <= idx <= len(headers):
            return idx - 1
    return -1


def ref_headers(text):
    rows = list(csv.reader(io.StringIO(text, newline="")))
    if not rows:
        return b"", 0
    out = "".join(f"{i + 1}: {h}\n" for i, h in enumerate(rows[0]))
    return out.encode("utf-8"), 0


def ref_count(text):
    rows = list(csv.reader(io.StringIO(text, newline="")))
    cnt = max(0, len(rows) - 1)
    return f"{cnt}\n".encode("utf-8"), 0


def ref_select(cols_csv, text):
    rows = list(csv.reader(io.StringIO(text, newline="")))
    if not rows:
        return b"", 0
    headers = rows[0]
    idxs = []
    for spec in cols_csv.split(","):
        ci = ref_resolve_col(headers, spec)
        if ci < 0:
            return b"", 2
        idxs.append(ci)
    buf = io.StringIO(newline="")
    w = csv.writer(buf, lineterminator="\n")
    w.writerow([headers[i] for i in idxs])
    for r in rows[1:]:
        w.writerow([r[i] if i < len(r) else "" for i in idxs])
    return buf.getvalue().encode("utf-8"), 0


def ref_eval_op(op, cmp_res):
    if op == "==":
        return cmp_res == 0
    if op == "!=":
        return cmp_res != 0
    if op == ">":
        return cmp_res > 0
    if op == "<":
        return cmp_res < 0
    if op == ">=":
        return cmp_res >= 0
    if op == "<=":
        return cmp_res <= 0
    raise ValueError(op)


def ref_filter(col_spec, op, val, text):
    if op not in ("==", "!=", ">", "<", ">=", "<="):
        return b"", 2
    rows = list(csv.reader(io.StringIO(text, newline="")))
    if not rows:
        return b"", 0
    headers = rows[0]
    ci = ref_resolve_col(headers, col_spec)
    if ci < 0:
        return b"", 2
    val_is_num = bool(STRICT_NUM_RE.match(val))
    val_dec = Decimal(val) if val_is_num else None

    buf = io.StringIO(newline="")
    w = csv.writer(buf, lineterminator="\n")
    w.writerow(headers)
    for r in rows[1:]:
        cell = r[ci] if ci < len(r) else ""
        if val_is_num:
            if STRICT_NUM_RE.match(cell):
                cd = Decimal(cell)
                cmp_res = -1 if cd < val_dec else (1 if cd > val_dec else 0)
                ok = ref_eval_op(op, cmp_res)
            else:
                ok = (op == "!=")
        else:
            cb = cell.encode("utf-8")
            vb = val.encode("utf-8")
            cmp_res = -1 if cb < vb else (1 if cb > vb else 0)
            ok = ref_eval_op(op, cmp_res)
        if ok:
            w.writerow(r)
    return buf.getvalue().encode("utf-8"), 0


def ref_stats(col_spec, text):
    rows = list(csv.reader(io.StringIO(text, newline="")))
    if not rows:
        return b"", 1
    headers = rows[0]
    ci = ref_resolve_col(headers, col_spec)
    if ci < 0:
        return b"", 2
    vals = []
    for r in rows[1:]:
        if ci < len(r) and STRICT_INT_RE.match(r[ci]):
            vals.append(int(r[ci]))
    if vals:
        out = f"count: {len(vals)}\nsum: {sum(vals)}\nmin: {min(vals)}\nmax: {max(vals)}\n"
    else:
        out = "count: 0\nsum: 0\nmin: N/A\nmax: N/A\n"
    return out.encode("utf-8"), 0


def ref_to_json(text):
    rows = list(csv.reader(io.StringIO(text, newline="")))
    if not rows:
        return b"", 0
    headers = rows[0]
    lines = []
    for r in rows[1:]:
        obj = {}
        for i, h in enumerate(headers):
            obj[h] = r[i] if i < len(r) else None
        lines.append(json.dumps(obj, separators=(",", ":"), ensure_ascii=False))
    if not lines:
        return b"", 0
    return ("\n".join(lines) + "\n").encode("utf-8"), 0


def run_ultracsv(args, stdin_bytes=b""):
    return subprocess.run(
        [ULTRACSV] + args,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


BASIC_CSV = (
    "id,name,region,score,price\n"
    "1,alice,us-east,95,19.99\n"
    "2,bob,eu-west,72,5.50\n"
    "3,carol,us-east,100,100.00\n"
    "4,dave,ap-south,-10,0.00\n"
    "5,eve,eu-west,0,19.99\n"
)

QUOTED_CSV = (
    'id,"full, name","note ""raw""",score\r\n'
    '1,"Smith, Alice","says ""hello""\nworld",90\r\n'
    '2,"Bob","multi\r\nline\r\nfield",42\r\n'
    '3,"""","a""b""c",-7\r\n'
    '4,"","simple",0\r\n'
)

EDGE_CSV = (
    "a,b,c\n"
    ",,\n"
    "x,y\n"
    "\n"
    "1,\"2\",3\n"
    "tail1,tail2,"
)

JSON_ESC_CSV = (
    'key"1,back\\slash,ctrl\n'
    '"a""b","c\\d","line1\nline2\t\r\x08\x0c\x01\x1f"\n'
    'café,日本語,😀\n'
    'short_only\n'
)

STATS_EDGE_CSV = (
    "k,v\n"
    "a,1000000000000\n"
    "b,-999999999999\n"
    "c,\n"
    "d,not_a_num\n"
    "e,42\n"
    "f,3.14\n"
)


def run_differential_tests():
    # Each case: (name, subcmd_args_before_file, csv_text, ref_fn, use_stdin)
    cases = [
        # headers (6 tests)
        ("headers_basic", ["headers"], BASIC_CSV, lambda t: ref_headers(t), False),
        ("headers_quoted_crlf", ["headers"], QUOTED_CSV, lambda t: ref_headers(t), False),
        ("headers_empty", ["headers"], "", lambda t: ref_headers(t), False),
        ("headers_utf8", ["headers"], "café,名前,😀\n1,2,3\n", lambda t: ref_headers(t), False),
        ("headers_stdin", ["headers"], BASIC_CSV, lambda t: ref_headers(t), True),
        ("headers_single_no_nl", ["headers"], "only_col", lambda t: ref_headers(t), False),

        # count (8 tests)
        ("count_basic", ["count"], BASIC_CSV, lambda t: ref_count(t), False),
        ("count_empty", ["count"], "", lambda t: ref_count(t), False),
        ("count_header_only_nl", ["count"], "a,b,c\n", lambda t: ref_count(t), False),
        ("count_header_only_no_nl", ["count"], "a,b,c", lambda t: ref_count(t), False),
        ("count_no_trailing_nl", ["count"], "a,b\n1,2\n3,4", lambda t: ref_count(t), False),
        ("count_quoted_newlines_crlf", ["count"], QUOTED_CSV, lambda t: ref_count(t), False),
        ("count_blank_lines_trailing_comma", ["count"], EDGE_CSV, lambda t: ref_count(t), False),
        ("count_stray_quote_unquoted", ["count"], 'a,b\nfoo"bar,2\nbaz,3\n', lambda t: ref_count(t), False),

        # select (8 tests)
        ("select_by_index", ["select", "1,3"], BASIC_CSV, lambda t: ref_select("1,3", t), False),
        ("select_by_name", ["select", "name,score"], BASIC_CSV, lambda t: ref_select("name,score", t), False),
        ("select_mixed_reorder_dup", ["select", "score,1,score"], BASIC_CSV, lambda t: ref_select("score,1,score", t), False),
        ("select_quoted_escapes", ["select", "2,3"], QUOTED_CSV, lambda t: ref_select("2,3", t), False),
        ("select_edge_short_rows", ["select", "3,1"], EDGE_CSV, lambda t: ref_select("3,1", t), False),
        ("select_empty_file", ["select", "1"], "", lambda t: ref_select("1", t), False),
        ("select_unknown_col_err", ["select", "nope"], BASIC_CSV, lambda t: ref_select("nope", t), False),
        ("select_oob_col_err", ["select", "99"], BASIC_CSV, lambda t: ref_select("99", t), False),

        # filter (12 tests)
        ("filter_num_gt", ["filter", "score", ">", "72"], BASIC_CSV, lambda t: ref_filter("score", ">", "72", t), False),
        ("filter_num_ge", ["filter", "score", ">=", "72"], BASIC_CSV, lambda t: ref_filter("score", ">=", "72", t), False),
        ("filter_num_lt_neg", ["filter", "score", "<", "0"], BASIC_CSV, lambda t: ref_filter("score", "<", "0", t), False),
        ("filter_num_le_zero", ["filter", "score", "<=", "0"], BASIC_CSV, lambda t: ref_filter("score", "<=", "0", t), False),
        ("filter_num_eq_idx", ["filter", "4", "==", "100"], BASIC_CSV, lambda t: ref_filter("4", "==", "100", t), False),
        ("filter_num_ne", ["filter", "score", "!=", "0"], BASIC_CSV, lambda t: ref_filter("score", "!=", "0", t), False),
        ("filter_decimal_lt", ["filter", "price", "<", "19.99"], BASIC_CSV, lambda t: ref_filter("price", "<", "19.99", t), False),
        ("filter_decimal_eq", ["filter", "price", "==", "19.99"], BASIC_CSV, lambda t: ref_filter("price", "==", "19.99", t), False),
        ("filter_decimal_eq_int", ["filter", "price", "==", "100"], BASIC_CSV, lambda t: ref_filter("price", "==", "100", t), False),
        ("filter_str_eq", ["filter", "region", "==", "us-east"], BASIC_CSV, lambda t: ref_filter("region", "==", "us-east", t), False),
        ("filter_str_ge", ["filter", "name", ">=", "carol"], BASIC_CSV, lambda t: ref_filter("name", ">=", "carol", t), False),
        ("filter_num_nonnum_cells", ["filter", "v", ">", "0"], STATS_EDGE_CSV, lambda t: ref_filter("v", ">", "0", t), False),
        ("filter_num_ne_nonnum", ["filter", "v", "!=", "42"], STATS_EDGE_CSV, lambda t: ref_filter("v", "!=", "42", t), False),
        ("filter_quoted_preserve", ["filter", "4", ">=", "0"], QUOTED_CSV, lambda t: ref_filter("4", ">=", "0", t), False),
        ("filter_quoted_val_match", ["filter", "2", "==", "Smith, Alice"], QUOTED_CSV, lambda t: ref_filter("2", "==", "Smith, Alice", t), False),
        ("filter_escaped_quote_match", ["filter", "3", "==", 'a"b"c'], QUOTED_CSV, lambda t: ref_filter("3", "==", 'a"b"c', t), False),
        ("filter_bad_op_err", ["filter", "score", "~=", "10"], BASIC_CSV, lambda t: ref_filter("score", "~=", "10", t), False),

        # stats (6 tests)
        ("stats_by_name", ["stats", "score"], BASIC_CSV, lambda t: ref_stats("score", t), False),
        ("stats_by_idx", ["stats", "4"], QUOTED_CSV, lambda t: ref_stats("4", t), False),
        ("stats_quoted_ints", ["stats", "v"], 'k,v\na,"42"\nb,"-7"\nc,"100"\n', lambda t: ref_stats("v", t), False),
        ("stats_big_and_skipped", ["stats", "v"], STATS_EDGE_CSV, lambda t: ref_stats("v", t), False),
        ("stats_no_valid_ints", ["stats", "name"], BASIC_CSV, lambda t: ref_stats("name", t), False),
        ("stats_unknown_col_err", ["stats", "missing"], BASIC_CSV, lambda t: ref_stats("missing", t), False),

        # to-json (6 tests)
        ("to_json_basic", ["to-json"], BASIC_CSV, lambda t: ref_to_json(t), False),
        ("to_json_quoted_crlf", ["to-json"], QUOTED_CSV, lambda t: ref_to_json(t), False),
        ("to_json_escapes_utf8_short", ["to-json"], JSON_ESC_CSV, lambda t: ref_to_json(t), False),
        ("to_json_header_only", ["to-json"], "a,b,c\n", lambda t: ref_to_json(t), False),
        ("to_json_empty", ["to-json"], "", lambda t: ref_to_json(t), False),
        ("to_json_stdin", ["to-json"], BASIC_CSV, lambda t: ref_to_json(t), True),
    ]

    passed = 0
    failed = 0
    with tempfile.TemporaryDirectory() as td:
        for idx, (name, base_args, csv_text, ref_fn, use_stdin) in enumerate(cases):
            exp_out, exp_rc = ref_fn(csv_text)
            if use_stdin:
                res = run_ultracsv(base_args + ["-"], csv_text.encode("utf-8"))
            else:
                fpath = os.path.join(td, f"case_{idx}.csv")
                with open(fpath, "wb") as fp:
                    fp.write(csv_text.encode("utf-8"))
                res = run_ultracsv(base_args + [fpath])

            if res.stdout == exp_out and res.returncode == exp_rc:
                passed += 1
            else:
                failed += 1
                print(f"FAIL [{name}] args={base_args}")
                print(f"  rc:  ref={exp_rc} got={res.returncode}")
                print(f"  ref: {exp_out[:240]!r}")
                print(f"  got: {res.stdout[:240]!r}")
                if res.stderr:
                    print(f"  err: {res.stderr[:240]!r}")

    print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs Python csv + json)")
    if failed:
        sys.exit(1)


def run_benchmark():
    print("\n--- BENCHMARK (200,000-row CSV, ~12 MB) vs Python csv ---")
    rng = random.Random(42)
    regions = ["us-east", "eu-west", "ap-south", "us-west"]
    statuses = ["active", "pending", "closed", "trial"]

    with tempfile.TemporaryDirectory() as td:
        csv_path = os.path.join(td, "bench_200k.csv")
        with open(csv_path, "w", newline="") as fp:
            w = csv.writer(fp, lineterminator="\n")
            w.writerow(["id", "name", "email", "region", "status", "score", "note"])
            for i in range(200_000):
                note = f"item, {i}" if (i % 10 == 0) else f"note_{i}"
                w.writerow([
                    i,
                    f"user_{i:06d}",
                    f"u{i:06d}@example.org",
                    regions[i & 3],
                    statuses[(i >> 2) & 3],
                    rng.randint(-500, 10000),
                    note,
                ])

        sz_mb = os.path.getsize(csv_path) / (1024 * 1024)
        print(f"Dataset: {sz_mb:.2f} MB (200,000 data rows, 7 cols, 10% quoted commas)")

        py_scripts = {
            "count": (
                "import csv, sys\n"
                "with open(sys.argv[1], newline='') as f:\n"
                "    r = csv.reader(f)\n"
                "    next(r, None)\n"
                "    print(sum(1 for _ in r))\n"
            ),
            "select": (
                "import csv, sys\n"
                "with open(sys.argv[1], newline='') as f:\n"
                "    r = csv.reader(f)\n"
                "    w = csv.writer(sys.stdout, lineterminator='\\n')\n"
                "    for row in r:\n"
                "        w.writerow((row[1], row[5]))\n"
            ),
            "filter": (
                "import csv, sys\n"
                "with open(sys.argv[1], newline='') as f:\n"
                "    r = csv.reader(f)\n"
                "    w = csv.writer(sys.stdout, lineterminator='\\n')\n"
                "    w.writerow(next(r))\n"
                "    for row in r:\n"
                "        if int(row[5]) >= 9500:\n"
                "            w.writerow(row)\n"
            ),
            "stats": (
                "import csv, sys\n"
                "with open(sys.argv[1], newline='') as f:\n"
                "    r = csv.reader(f)\n"
                "    next(r)\n"
                "    cnt = tot = 0; mn = None; mx = None\n"
                "    for row in r:\n"
                "        v = int(row[5])\n"
                "        tot += v; cnt += 1\n"
                "        if mn is None or v < mn: mn = v\n"
                "        if mx is None or v > mx: mx = v\n"
                "    print(f'count: {cnt}\\nsum: {tot}\\nmin: {mn}\\nmax: {mx}')\n"
            ),
            "to-json": (
                "import csv, json, sys\n"
                "with open(sys.argv[1], newline='') as f:\n"
                "    r = csv.reader(f)\n"
                "    hdr = next(r)\n"
                "    dumps = json.dumps\n"
                "    out = sys.stdout.write\n"
                "    for row in r:\n"
                "        out(dumps(dict(zip(hdr, row)), separators=(',', ':'), ensure_ascii=False) + '\\n')\n"
            ),
        }

        benches = [
            ("count", ["count", csv_path]),
            ("select", ["select", "name,score", csv_path]),
            ("filter", ["filter", "score", ">=", "9500", csv_path]),
            ("stats", ["stats", "score", csv_path]),
            ("to-json", ["to-json", csv_path]),
        ]

        for bname, uargs in benches:
            py_cmd = [sys.executable, "-c", py_scripts[bname], csv_path]
            o_ref = subprocess.run(py_cmd, stdout=subprocess.PIPE, check=True).stdout
            o_got = run_ultracsv(uargs).stdout
            assert o_ref == o_got, (
                f"Benchmark output mismatch on {bname}! "
                f"ref_len={len(o_ref)} got_len={len(o_got)}"
            )

            def best_ms(cmd):
                best = 1e9
                for _ in range(3):
                    t0 = time.perf_counter()
                    r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                    dt = (time.perf_counter() - t0) * 1000.0
                    assert r.returncode == 0
                    best = min(best, dt)
                return best

            t_py = best_ms(py_cmd)
            t_uc = best_ms([ULTRACSV] + uargs)
            print(f"  {bname:10s}: python={t_py:7.2f} ms | ultracsv={t_uc:7.2f} ms | {t_py / t_uc:6.2f}x")


if __name__ == "__main__":
    run_differential_tests()
    run_benchmark()
