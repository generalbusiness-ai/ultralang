#!/usr/bin/env python3
"""Differential test suite + benchmark comparing examples/ultrajq against real `jq` (byte-for-byte!)."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

JQ = shutil.which("jq") or "/opt/homebrew/bin/jq"
ULTRAJQ = sys.argv[1] if len(sys.argv) > 1 else "/tmp/ultrajq"

CASES = [
    # Basic identity & pretty-printing
    ("null", ["."], "null"),
    ("bools", ["."], "true\nfalse"),
    ("int_neg", ["."], "-42"),
    ("float_raw", ["."], "3.14159"),
    ("empty_arr_obj", ["."], "[]\n{}"),
    ("nested_pretty", ["."], '{"b":[1,2,{"x":true,"y":null}],"a":"hi"}'),
    ("compact", ["-c", "."], '{"b": [1, 2, {"x": true}], "a": "hi"}'),
    ("sort_keys", ["-S", "."], '{"z":1,"a":{"d":4,"b":2},"m":3}'),
    ("sort_compact", ["-Sc", "."], '{"z":1,"a":{"d":4,"b":2},"m":3}'),
    # String escapes & UTF-8 / surrogate pairs
    ("escapes", ["."], r'{"s":"a\"b\\c\nd\te\bf\fr\u0001\u0041\u00e9\u2603\ud83d\ude00"}'),
    ("raw_output", ["-r", ".msg"], '{"msg":"hello\\nworld"}'),
    ("join_output", ["-j", ".[]"], '["a","b","c"]'),
    # Duplicate object keys (last wins)
    ("dup_keys", ["-c", "."], '{"a":1,"b":2,"a":3}'),
    # Field access, chaining, indexing, negative indexing, slices
    ("field_chain", [".a.b.c"], '{"a":{"b":{"c":99}}}'),
    ("field_missing", [".a.missing"], '{"a":{"b":1}}'),
    ("field_quoted", ['."foo-bar"'], '{"foo-bar":42}'),
    ("arr_index", [".[1]"], "[10,20,30]"),
    ("arr_neg_index", [".[-1]"], "[10,20,30]"),
    ("arr_oob", [".[99]"], "[10,20,30]"),
    ("arr_slice", ["-c", ".[1:3]"], "[10,20,30,40,50]"),
    ("arr_slice_open", ["-c", ".[:2], .[3:]"], "[10,20,30,40,50]"),
    ("str_slice", [".[1:4]"], '"abcdef"'),
    # Iteration, pipes, commas
    ("iter_arr", [".[]"], "[1,2,3]"),
    ("iter_obj", [".[]"], '{"a":10,"b":20}'),
    ("pipe_chain", [".items[] | .name"], '{"items":[{"name":"a"},{"name":"b"}]}'),
    ("comma", [".a, .b"], '{"a":1,"b":2}'),
    # Array & object constructors + shorthand
    ("arr_con", ["-c", "[.[] | . * 2]"], "[1,2,3,4]"),
    ("obj_con", ["-c", "{x: .a, y: (.b + 1)}"], '{"a":10,"b":20}'),
    ("obj_shorthand", ["-c", "{a, c}"], '{"a":1,"b":2,"c":3}'),
    # Operators & precedence
    ("arith", ["(.a + .b) * 3 - 4 / 2"], '{"a":5,"b":7}'),
    ("mod_neg", ["- .x, .y % 4"], '{"x":5,"y":11}'),
    ("str_concat", ['.a + " " + .b'], '{"a":"hello","b":"ultra"}'),
    ("arr_concat", ["-c", ".a + .b"], '{"a":[1,2],"b":[3,4]}'),
    ("obj_merge", ["-c", ".a + .b"], '{"a":{"x":1,"y":2},"b":{"y":9,"z":3}}'),
    ("alt_op", ['.missing // .fallback // "def"'], '{"fallback":null}'),
    ("alt_op_hit", ['.x // "def"'], '{"x":0}'),
    ("bool_ops", [".a == 1 and .b != 2, .a > 5 or .b < 10, (.a == 1 | not)"], '{"a":1,"b":3}'),
    # Conditionals
    ("if_elif_else", ['if . > 10 then "big" elif . > 5 then "med" else "small" end'], "15\n7\n2"),
    # Builtins
    ("select", ["-c", "[.[] | select(. > 3)]"], "[1,5,2,8,3,4]"),
    ("map", ["-c", "map(. * 10)"], "[1,2,3]"),
    ("keys", ["-c", "keys"], '{"z":1,"a":2,"m":3}'),
    ("keys_unsorted", ["-c", "keys_unsorted"], '{"z":1,"a":2,"m":3}'),
    ("keys_arr", ["-c", "keys"], '["x","y","z"]'),
    ("length_all", ["length"], 'null\n-7\n"hello"\n"héllo"\n[1,2,3]\n{"a":1,"b":2}'),
    ("type_all", ["type"], 'null\ntrue\n42\n"hi"\n[]\n{}'),
    ("has_obj", ['has("a"), has("z")'], '{"a":null}'),
    ("has_arr", ["has(1), has(5)"], "[10,20]"),
    ("empty", ["empty"], "[1,2,3]"),
    ("reverse", ["-c", "reverse"], "[1,2,3,4]"),
    ("sort", ["-c", "sort"], '[3,1,"b","a",null,true,false,2]'),
    ("unique", ["-c", "unique"], "[3,1,2,1,3,2]"),
    ("add_nums", ["add"], "[10,20,30]"),
    ("add_strs", ["add"], '["a","b","c"]'),
    ("add_empty", ["add"], "[]"),
    ("min_max", ["min, max"], "[5,1,9,3]"),
    ("first_last", ["first, last"], "[10,20,30]"),
    ("flatten", ["-c", "flatten"], "[1,[2,[3,4]],5]"),
    ("tonumber_tostring", ["tonumber, (42 | tostring)"], '"123"'),
    ("case_conv", ["ascii_downcase, ascii_upcase"], '"Hello Ultra123!"'),
    ("str_preds", ['startswith("he"), endswith("lo"), contains("ell")'], '"hello"'),
    ("split_join", ['-c', 'split(",") | join("-")'], '"a,b,c"'),
    ("entries_roundtrip", ["-c", "to_entries | from_entries"], '{"a":1,"b":2}'),
    # CLI flags: -n, -s, -e (truthy / falsy / empty), multi-doc NDJSON
    ("null_input", ["-n", "[1, 2, 3] | add"], ""),
    ("slurp", ["-sc", "map(.v) | add"], '{"v":10}\n{"v":20}\n{"v":30}\n'),
    ("exit_status_ok", ["-e", ".a"], '{"a":true}'),
    ("exit_status_false", ["-e", ".a"], '{"a":false}'),
    ("exit_status_null", ["-e", ".missing"], '{"a":1}'),
    ("exit_status_empty", ["-e", "empty"], '{"a":1}'),
    # Complex real-world query: filter + transform + sort + compact
    (
        "real_world_pipeline",
        ["-c", '[.users[] | select(.active and .score >= 50) | {name, grade: (if .score >= 90 then "A" else "B" end)}]'],
        '{"users":[{"name":"alice","active":true,"score":95},{"name":"bob","active":false,"score":99},{"name":"carol","active":true,"score":72},{"name":"dave","active":true,"score":40}]}',
    ),
]


def run_cmd(exe, args, stdin_bytes):
    return subprocess.run(
        [exe] + args,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


def main():
    passed = 0
    failed = 0
    for name, args, inp in CASES:
        data = inp.encode("utf-8")
        r_ref = run_cmd(JQ, args, data)
        r_got = run_cmd(ULTRAJQ, args, data)
        if r_ref.stdout != r_got.stdout or r_ref.returncode != r_got.returncode:
            failed += 1
            print(f"FAIL [{name}] args={args}")
            print(f"  rc:  ref={r_ref.returncode} got={r_got.returncode}")
            print(f"  ref: {r_ref.stdout!r}")
            print(f"  got: {r_got.stdout!r}")
            if r_got.stderr:
                print(f"  err: {r_got.stderr!r}")
        else:
            passed += 1

    # Also test file input + parse error exit code (5)
    with tempfile.NamedTemporaryFile("wb", suffix=".json", delete=False) as tf:
        tf.write(b'{"k":[10,20,30]}\n')
        fpath = tf.name
    try:
        r_ref = run_cmd(JQ, ["-c", ".k | add", fpath], b"")
        r_got = run_cmd(ULTRAJQ, ["-c", ".k | add", fpath], b"")
        if r_ref.stdout == r_got.stdout and r_ref.returncode == r_got.returncode:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [file_input] ref={r_ref.stdout!r} got={r_got.stdout!r}")

        r_bad = run_cmd(ULTRAJQ, ["."], b'{"broken": [1, 2,}')
        if r_bad.returncode == 5:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [parse_error_rc] got={r_bad.returncode}")
    finally:
        os.unlink(fpath)

    print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs {JQ})")
    if failed:
        sys.exit(1)

    # Benchmark on a ~10 MB JSON dataset (50,000 objects)!
    print("\n--- BENCHMARK (~10 MB JSON, 50,000 objects) ---")
    items = [
        {
            "id": i,
            "name": f"user_{i:05d}",
            "region": ["us-east", "eu-west", "ap-south", "us-west"][i % 4],
            "active": (i % 3) != 0,
            "score": (i * 37) % 100,
            "tags": ["alpha", "beta", "gamma"],
        }
        for i in range(50000)
    ]
    payload = json.dumps({"records": items}).encode("utf-8")
    with tempfile.NamedTemporaryFile("wb", suffix=".json", delete=False) as bf:
        bf.write(payload)
        bpath = bf.name

    try:
        sz_mb = len(payload) / (1024 * 1024)
        print(f"Dataset: {sz_mb:.2f} MB ({len(items)} objects)")
        queries = [
            ("count_length", [".records | length"]),
            ("filter_select", ["-c", '[.records[] | select(.active and .score >= 95) | .name] | length']),
            ("compact_dump", ["-c", "."]),
            ("extract_raw", ["-r", ".records[] | .name"]),
        ]
        for qname, qargs in queries:
            # Verify exact output match first!
            o_ref = run_cmd(JQ, qargs + [bpath], b"").stdout
            o_got = run_cmd(ULTRAJQ, qargs + [bpath], b"").stdout
            assert o_ref == o_got, f"Bench mismatch on {qname}: len {len(o_ref)} vs {len(o_got)}"

            def best_ms(exe):
                best = 1e9
                for _ in range(3):
                    t0 = time.perf_counter()
                    r = run_cmd(exe, qargs + [bpath], b"")
                    dt = (time.perf_counter() - t0) * 1000.0
                    assert r.returncode == 0
                    best = min(best, dt)
                return best

            t_jq = best_ms(JQ)
            t_ujq = best_ms(ULTRAJQ)
            speedup = t_jq / t_ujq
            print(f"  {qname:15s}: jq={t_jq:7.2f} ms | ultrajq={t_ujq:7.2f} ms | {speedup:5.2f}x")
    finally:
        os.unlink(bpath)


if __name__ == "__main__":
    main()
