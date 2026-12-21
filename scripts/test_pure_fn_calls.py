#!/usr/bin/env python3
"""Pure-call parity regression; Rust is a reference, never a bootstrap producer.

Build the reference separately with `cargo gc build --release -p ultra-cli`, then:
  python3 -B scripts/test_pure_fn_calls.py --seed /path/to/pinned/ultrac \
    --rust-ultra target/release/ultra --out /tmp/new-pure-call-proof

The native S0 -> current S1 -> S2 == S3 chain uses the existing bootstrap pin
and isolation backend, with empty PATH. Outputs must be fresh and stay outside
this checkout. No Rust source/runtime changes or downloaded compiler fallback.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess

import bootstrap as boot

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "crates/ultra-jit/tests/fixtures/pure_fn_calls.ultra"
INPUTS = (-100, -7, 0, 1, 9, 100)
NEGATIVE_BODIES = {
    "missing-callee": "call",
    "non-name-callee": "call 7",
    "unknown-callee": "call absent 1",
    "builtin-is-not-fn": "call abs 2",
    "too-few": "call leaf2 1",
    "too-many": "call leaf1 1 2",
    "zero-arg-too-many": "call leaf0 1",
}


def expected_output(x: int) -> bytes:
    values = (16, 7, 2*x + 1, 10*x + 3, 204 + 10*x, 1000*x + 234,
              10000*x + 2345, 100000*x + 23456, 1000000*x + 234567, 10000000*x + 2345678,
              210*x + 73, 20*x + 17, 10*x + 3, x + 1, 3*x,
              20*x + 207, 30*x + 13)
    return "".join(f"{value}\n" for value in values).encode()


class Runner:
    def __init__(self, out: Path, seed: Path, host: boot.NativeHost):
        self.out = out
        self.backend = boot.backend_for_host(host)
        self.policy = out / "native.policy"
        self.backend.write_policy(self.policy, seed=seed, output=out, stages=out)
        self.calls = []

    def run(self, argv, label: str, *, native: bool = True, status: int = 0):
        argv = [str(arg) for arg in argv]
        environment = {"PATH": ""} if native else dict(os.environ)
        if native:
            result, _ = self.backend.execute(self.policy, argv, cwd=ROOT, env=environment)
        else:
            result = subprocess.run(argv, cwd=ROOT, env=environment, capture_output=True, timeout=90)
        stdout = self.out / f"{label}.stdout"
        stderr = self.out / f"{label}.stderr"
        stdout.write_bytes(result.stdout)
        stderr.write_bytes(result.stderr)
        self.calls.append(dict(label=label, argv=argv, cwd=str(ROOT),
                               role="isolated-native" if native else "rust-reference",
                               environment=environment if native else "inherited-reference-toolchain",
                               status=result.returncode,
                               stdout_sha256=boot.digest(stdout), stderr_sha256=boot.digest(stderr)))
        if result.returncode != status:
            raise RuntimeError(f"{label}: expected status {status}, got {result.returncode}: {result.stderr!r}")
        return result


def build_native(runner: Runner, producer: Path, source: Path, output: Path,
                 host: boot.NativeHost, label: str):
    runner.run([producer, "build", *host.build_flags, source,
                "--lib-dir", ROOT / "lib", "-o", output], label)


def bootstrap(runner: Runner, seed: Path, host: boot.NativeHost, report: dict):
    producer = seed
    stages = []
    for number in (1, 2, 3):
        output = runner.out / f"S{number}"
        build_native(runner, producer, ROOT / "examples/ultrac", output, host, f"build-S{number}")
        stages.append(output)
        report[f"S{number}_sha256"] = boot.digest(output)
        producer = output
    if stages[1].read_bytes() != stages[2].read_bytes():
        raise RuntimeError("first current-source S2/S3 comparison differs; no convergence retry")
    report["S2_equals_S3"] = True
    return stages[1:]


def positive_cases(runner: Runner, rust_ultra: Path, producers: list[Path], host: boot.NativeHost):
    aot = runner.out / "rust-aot"
    runner.run([rust_ultra, "build", FIXTURE, "-o", aot], "rust-aot-build", native=False)
    executables = [("rust-aot", aot)]
    for number, producer in enumerate(producers, 2):
        output = runner.out / f"fixture-S{number}"
        build_native(runner, producer, FIXTURE, output, host, f"fixture-build-S{number}")
        executables.append((f"native-S{number}", output))
    for index, value in enumerate(INPUTS):
        expected = expected_output(value)
        jit = runner.run([rust_ultra, "run", FIXTURE, "main", "--", value],
                         f"rust-jit-{index}", native=False)
        if jit.stdout != expected:
            raise RuntimeError(f"Rust JIT differs for input {value}: {jit.stdout!r}")
        for engine, executable in executables:
            observed = runner.run([executable, value], f"{engine}-{index}")
            if observed.stdout != expected or observed.stderr:
                raise RuntimeError(f"{engine} differs for input {value}: {observed.stdout!r}, {observed.stderr!r}")
    return dict(inputs=list(INPUTS), output_values_per_input=17,
                engines=["rust-jit", "rust-aot", "native-S2", "native-S3"],
                scalar_arities=list(range(9)),
                nested_calls=True, io_fn_fn=True, explicit_callee_shadowing=True)


def negative_cases(runner: Runner, rust_ultra: Path, producers: list[Path], host: boot.NativeHost):
    declarations = ("fn leaf0 () -> i64\n  7\n\n"
                    "fn leaf1 (a:i64) -> i64\n  a\n\n"
                    "fn leaf2 (a:i64, b:i64) -> i64\n  add a b\n\n")
    for name, body in NEGATIVE_BODIES.items():
        source = runner.out / f"{name}.ultra"
        source.write_text(declarations + "fn bad () -> i64\n  " + body +
                          "\n\nio main ()\n  println (bad)\n  return 0\n")
        runner.run([rust_ultra, "check", source], f"rust-reject-{name}", native=False, status=1)
        for number, producer in enumerate(producers, 2):
            output = runner.out / f"reject-S{number}-{name}"
            result = runner.run([producer, "build", *host.build_flags, source,
                                 "--lib-dir", ROOT / "lib", "-o", output],
                                f"native-reject-S{number}-{name}", status=1)
            if output.exists() or b"compile error" not in result.stderr:
                raise RuntimeError(f"invalid call did not fail before emission: {name}")
    return dict(cases=list(NEGATIVE_BODIES), engines=["rust-check", "native-S2", "native-S3"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=Path, required=True)
    parser.add_argument("--rust-ultra", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    host = boot.NativeHost.detect()
    pin = boot.read_seed(boot.MANIFEST, host.value)
    seed = boot.verify_seed(args.seed.resolve(), pin)
    rust_ultra = args.rust_ultra.resolve(strict=True)
    out = args.out.resolve()
    if out == ROOT or ROOT in out.parents:
        raise RuntimeError("keep test outputs outside the source checkout")
    out.mkdir(parents=True, exist_ok=False)
    runner = Runner(out, seed, host)
    report = dict(base_revision=subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
                  source_diff_sha256=hashlib.sha256(subprocess.check_output(["git", "diff", "HEAD"], cwd=ROOT)).hexdigest(),
                  compiler_ir_sha256=boot.digest(ROOT / "lib/compiler/ir.ultra"),
                  fixture_sha256=boot.digest(FIXTURE), host=host.value, seed_sha256=pin.sha256,
                  rust_reference_sha256=boot.digest(rust_ultra), passed=False)
    try:
        producers = bootstrap(runner, seed, host, report)
        report["positive"] = positive_cases(runner, rust_ultra, producers, host)
        report["negative"] = negative_cases(runner, rust_ultra, producers, host)
        report["passed"] = True
    finally:
        report["calls"] = runner.calls
        (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({key: value for key, value in report.items() if key != "calls"}, indent=2))


if __name__ == "__main__":
    main()
