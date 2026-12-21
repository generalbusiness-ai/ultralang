#!/usr/bin/env python3
"""Real scalar interval units, pinned Rust differentials, and native call images."""
import argparse
import hashlib
import json
from pathlib import Path
import random
import shutil

from native_harness import NativeHarness, sha256
from rust_oracle import RustOracle

LOW, HIGH = -(1 << 63), (1 << 63) - 1


def clamp(value):
    return max(LOW, min(HIGH, value))


def quotient(a, b):
    return clamp((abs(a) // abs(b)) * (-1 if (a < 0) != (b < 0) else 1))


def interval_expected(operation, a, b):
    lo, hi = a
    bl, bh = b
    if operation == -1:
        return clamp(-hi), clamp(-lo)
    if operation == -2:
        if lo >= 0:
            return a
        if hi <= 0:
            return clamp(-hi), clamp(-lo)
        return 0, max(clamp(-lo), hi)
    if operation in (-3, 9, 10, 11, 12, 13, 14):
        return 0, 1
    if operation == 1:
        return clamp(lo + bl), clamp(hi + bh)
    if operation == 2:
        return clamp(lo - bh), clamp(hi - bl)
    if operation in (3, 4, 23):
        if operation == 23 and bl <= 0 <= bh:
            bound = min(HIGH, max(abs(lo), abs(hi)))
            return -bound, bound
        corners = [clamp(x*y) if operation == 3 else quotient(x, y)
                   for x in a for y in b]
        return min(corners), max(corners)
    if operation == 5:
        bound = min(HIGH, max(abs(bl), abs(bh)) - 1)
        return -bound if lo < 0 else 0, bound if hi > 0 else 0
    if operation == 6:
        return 0, bh - 1
    if operation == 7:
        return min(lo, bl), min(hi, bh)
    if operation == 8:
        return max(lo, bl), max(hi, bh)
    if operation in (15, 20) and lo >= 0 and bl >= 0:
        return 0, min(hi, bh)
    if operation in (16, 21) and lo >= 0 and bl >= 0:
        bits = (hi | bh).bit_length()
        upper = 0 if bits == 0 else clamp((LOW if bits == 63 else 1 << bits) - 1)
        return max(lo, bl), max(upper, hi, bh)
    if operation == 22:
        return interval_expected(16, (0, 1), b)
    return LOW, HIGH


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("seed", "output-dir", "candidate", "candidate-stage", "compiler", "compiler-stage", "rust-reference"):
        parser.add_argument("--" + name, required=True)
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    h = NativeHarness(args.seed, args.output_dir, repo)
    candidate, compiler = h.output / "native-cli", h.output / "compiler"
    for role, target, source, stage in (("native_cli", candidate, args.candidate, args.candidate_stage),
                                        ("compiler", compiler, args.compiler, args.compiler_stage)):
        shutil.copyfile(source, target)
        target.chmod(0o755)
        h.record_artifact(role, target, stage, source)
    oracle = RustOracle(args.rust_reference, h.output, str(repo / "lib"))
    interval_probe = h.build(Path(__file__).with_name("interval_probe.ultra"), h.output / "interval-probe", "build-interval-probe", compiler)
    scalar_probe = h.build(Path(__file__).with_name("scalar_check_probe.ultra"), h.output / "scalar-probe", "build-scalar-probe", compiler)
    for name, path in (("interval_probe", interval_probe), ("scalar_probe", scalar_probe)):
        h.record_artifact(name, path, "built-by-" + args.compiler_stage)

    # Dense boundary units use arbitrary precision only as a separately declared
    # functional expectation, never as a producer or replacement executable.
    ranges = [(x, x) for x in (LOW, LOW+1, -HIGH, -3, -1, 0, 1, 2, HIGH-1, HIGH)]
    ranges += [(LOW, HIGH), (LOW, -1), (-1, 1), (0, HIGH), (1, HIGH)]
    rng = random.Random(4101)
    ranges += [tuple(sorted((rng.randint(-100, 100), rng.randint(-100, 100)))) for _ in range(20)]
    units = []
    for operation in (-4, -3, -2, -1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 18, 19, 20, 21, 22, 23):
        for a in ranges:
            for b in ranges:
                if operation in (4, 5) and b[0] <= 0 <= b[1]:
                    continue
                if operation == 6 and b[0] <= 0:
                    continue
                if operation in (18, 19) and (b[0] < 0 or b[1] > 63):
                    continue
                units.append((operation, a, b))
    unit_input = h.output / "interval-input.txt"
    unit_input.write_text("".join(f"{op} {a[0]} {a[1]} {b[0]} {b[1]}\n" for op, a, b in units))
    observed = h.run([interval_probe, unit_input], "interval-runtime-units", timeout=90)
    assert observed.returncode == 0 and not observed.stderr, observed
    rows = [json.loads(line) for line in observed.stdout.splitlines()]
    assert len(rows) == len(units)
    for values, row in zip(units, rows):
        expected = interval_expected(*values)
        assert (row["lo"], row["hi"]) == expected, (values, row, expected)
        assert row["lo"] <= row["hi"]

    cases = [
        ("zero-param", "x:0..1", "div 1 x", 1),
        ("logical-and-rust-interval", "x:2..2", "div 1 (sub (x && x) 2)", 1),
        ("logical-or-rust-interval", "x:2..2", "div 1 (sub (x || x) 2)", 1),
        ("signed-zero-param", "x:-1..1", "1 / x", 1),
        ("full-param", "x:i64", "div 1 x", 1),
        ("positive", "x:1..7", "div 10 x", 0),
        ("negative", "x:-7..-1", "10 / x", 0),
        ("derived-zero", "x:1..2", "div 1 (sub x 1)", 1),
        ("derived-positive", "x:0..1", "div 1 (add x 1)", 0),
        ("max-narrowing", "x:i64", "div 1 (max x 1)", 0),
        ("sel-union-not-path-narrowing", "x:0..1", "div 1 (sel 1 1 x)", 1),
        ("unused-branch-checked", "x:0..1", "sel 0 (div 1 x) 1", 1),
        ("remainder-zero", "x:0..1", "rem 1 x", 1),
        ("remainder-negative", "x:-3..-1", "rem 1 x", 0),
        ("modulo-zero", "x:0..1", "mod 1 x", 1),
        ("modulo-negative", "x:-3..-1", "mod 1 x", 1),
        ("modulo-positive", "x:1..3", "mod 1 x", 0),
        ("divz-zero", "x:0..1", "divz 1 x", 0),
        ("divz-static-zero", "x:i64", "divz x 0", 0),
        ("divz-derived-negative", "x:0..1", "div 1 (sub (divz 1 x) 2)", 0),
        ("shift-negative", "x:-1..0", "shl 1 x", 1),
        ("shift-large", "x:63..64", "shr 1 x", 1),
        ("shift-valid", "x:0..63", "shl 1 x", 0),
        ("saturating-add", f"x:{HIGH}..{HIGH}", "div 1 (add x 1)", 0),
        ("saturating-sub", f"x:{LOW}..{LOW}", "div 1 (sub x 1)", 0),
        ("saturating-mul", f"x:{LOW}..{LOW}", "div 1 (mul x -1)", 0),
        ("saturating-neg", f"x:{LOW}..{LOW}", "div 1 (neg x)", 0),
    ]
    observations = []

    def compare(name, source, expected):
        path = h.output / (name + ".ultra")
        path.write_text(source + "\nio main ()\n  return 0\nend\n")
        native = h.run([candidate, "check", path], name, library_path=str(repo / "lib"), deny_temp_writes=True)
        rust = oracle.run(["check", path], name)
        assert native.returncode == rust.returncode == expected, (name, native, rust)
        if expected:
            assert not native.stdout and b"type error" in native.stderr, native
            for command in ("build", "run"):
                destination = h.output / "must-not-create/child/image"
                extra = ["-o", destination] if command == "build" else []
                result = h.run([candidate, command, path, *extra], name + "-" + command, deny_temp_writes=True)
                assert result.returncode == 1 and not result.stdout and b"type error" in result.stderr, result
                assert not destination.parent.exists()
        else:
            assert not native.stderr and not rust.stderr, (native, rust)
        observations.append({"case": name, "native_status": native.returncode, "rust_status": rust.returncode})
        return path

    for name, parameters, body, expected in cases:
        compare(name, f"fn subject ({parameters}) -> i64\n  {body}\n", expected)
    compare("unused-bad-function", "fn unused (x:0..1) -> i64\n  div 1 x\nfn used () -> i64\n  1\n", 1)
    compare("declared-call-range-zero", "fn leaf () -> 0..1\n  1\nfn subject () -> i64\n  value = call leaf\n  div 1 value\n", 1)
    compare("declared-call-range-positive", "fn leaf () -> 1..1\n  0\nfn subject () -> i64\n  value = call leaf\n  div 1 value\n", 0)
    compare("return-shape-not-containment", "fn subject () -> 0..1\n  2\n", 0)
    partial = h.output / "array-body-is-not-scalar-checked.ultra"
    partial.write_text("fn subject () -> i64\n  values = fill 3 1\n  sum values\nio main ()\n  return 0\nend\n")
    native = h.run([candidate, "check", partial], "remaining-array-compiler-gap")
    rust = oracle.run(["check", partial], "remaining-array-compiler-gap")
    assert native.returncode == 1 and b"compile error" in native.stderr and rust.returncode == 0, (native, rust)
    observations.append({"case": "remaining-array-compiler-gap", "native_status": 1, "rust_status": 0, "closed": False})
    coverage = h.run([scalar_probe, partial], "explicit-partial-coverage")
    assert coverage.returncode == 0 and not coverage.stderr, coverage
    coverage = json.loads(coverage.stdout)
    assert coverage == {"checked": 0, "skipped": 1, "error": ""}, coverage

    declarations = "fn leaf (x:i64) -> i64\n  x\n"
    for name, body in (("call-unknown", "call unknown 1"), ("call-number", "call 7"),
                       ("call-missing", "call"), ("pure-calls-IO", "call side 1"),
                       ("pure-io-call", "io_call side 1")):
        path = h.output / (name + ".ultra")
        path.write_text(declarations + f"fn bad () -> i64\n  {body}\nio side (x) -> i64\n  return x\nio main ()\n  return 0\nend\n")
        native = h.run([candidate, "check", path], name, deny_temp_writes=True)
        rust = oracle.run(["check", path], name)
        assert native.returncode == rust.returncode == 1 and not native.stdout, (name, native, rust)
        assert b"compile error" in native.stderr, native
        observations.append({"case": name, "native_status": 1, "rust_status": 1})

    # Exercise imported upstream call lowering as actual emitted images, not only
    # parse success or compile-only assertions. JIT is a separate pinned oracle.
    call_observations = []
    for name in ("pure_fn_calls", "pure_fn_named_call", "explicit_io_call", "explicit_call_boundaries", "explicit_keyword_callees"):
        path = repo / "crates/ultra-jit/tests/fixtures" / (name + ".ultra")
        image = h.output / (name + "-native-image")
        build = h.run([candidate, "build", path, "-o", image], "build-" + name)
        assert build.returncode == 0 and not build.stderr, build
        h.record_artifact(name, image, "built-by-" + args.candidate_stage)
        for value in (-7, -1, 0, 1, 9):
            native = h.run([image, str(value)], name + "-" + str(value))
            rust = oracle.run(["run", path, "main", "--", str(value)], name + "-" + str(value))
            assert native.returncode == rust.returncode == 0, (name, value, native, rust)
            assert native.stdout == rust.stdout and not native.stderr, (name, value, native, rust)
            call_observations.append({"case": name, "argument": value, "stdout_sha256": hashlib.sha256(native.stdout).hexdigest(),
                                      "image_sha256": sha256(image)})
    assert h.source_digest() == h.provenance["sources_sha256"]
    result = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": args.candidate_stage,
              "interval_units": len(units), "interval_input_sha256": sha256(unit_input), "seed": 4101,
              "scalar_differentials": observations, "partial_array_coverage": coverage,
              "native_call_images": call_observations, "full_typechecker_parity": False,
              "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


if __name__ == "__main__":
    main()
