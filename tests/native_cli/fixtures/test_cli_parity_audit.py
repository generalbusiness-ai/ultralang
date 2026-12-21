#!/usr/bin/env python3
"""Source-complete CLI inventory with named pinned-oracle observations, not cutover."""
import argparse
import json
import os
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256
from parity_audit import verify_parity_audit
from rust_oracle import RustOracle


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("seed", "output-dir", "rust-reference", "candidate", "candidate-stage"):
        parser.add_argument("--" + flag, required=True)
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    h = NativeHarness(args.seed, args.output_dir, repo)
    inventory = verify_parity_audit(repo)
    candidate = h.output / "native-cli-input"
    shutil.copyfile(Path(args.candidate).resolve(strict=True), candidate)
    candidate.chmod(0o755)
    h.record_artifact("native_cli", candidate, args.candidate_stage, args.candidate)
    oracle = RustOracle(args.rust_reference, h.output)
    safe = h.output / "safe.ultra"
    safe.write_text("io main ()\n  return 0\nend\n")
    unsafe = h.output / "unsafe.ultra"
    unsafe.write_text("state Counter\nreg n 0..2 0\ninv limited reg_bound n <= 1\ntx STEP ()\n  guard n < 2\n  n += 1\nend\nio main ()\n  return 0\nend\n")
    missing = h.output / "absent.ultra"
    sock = h.output / "absent.sock"
    observations = []

    def observe(name, argv, rust_status, native_status, stdin=None):
        n = h.run([candidate, *argv], name, cwd=h.output, stdin_data=stdin)
        r = oracle.run(argv, name, stdin_data=stdin)
        assert (r.returncode, n.returncode) == (rust_status, native_status), (name, r, n)
        if name.startswith(("help-", "spec")) or name in ("missing-command", "unknown-command", "not-dispatched-fmt", "not-dispatched-hash", "not-dispatched-bench"):
            assert (n.stdout, n.stderr) == (r.stdout, r.stderr), (name, r, n)
        observations.append({"case": name, "argv": list(map(str, argv)),
                             "rust_status": r.returncode, "native_status": n.returncode,
                             "exact_streams_equal": n.stdout == r.stdout and n.stderr == r.stderr})

    observe("missing-command", [], 2, 2)
    observe("unknown-command", ["not-a-command"], 2, 2)
    for command in ("fmt", "hash", "bench"):
        observe("not-dispatched-" + command, [command], 2, 2)
    observe("non-utf8-root-argv-panic-domain", [os.fsdecode(b"\xff")], 101, 2)
    for alias in ("help", "--help", "-h"):
        observe("help-" + alias, [alias], 0, 0)
        observe("help-extra-" + alias, [alias, "ignored"], 0, 0)
    observe("spec", ["spec"], 0, 0)
    observe("spec-extra", ["spec", "ignored"], 0, 0)
    observe("check-usage", ["check"], 2, 2)
    observe("check-missing-file", ["check", missing], 1, 1)
    observe("check-safe", ["check", safe], 0, 0)
    observe("check-invariant", ["check", unsafe], 1, 1)
    observe("check-last-path-wins", ["check", missing, safe], 0, 0)
    observe("check-option-looking-path-ignored-before-last", ["check", "--not-an-option", safe], 0, 0)
    observe("check-json-is-path-before-source", ["check", "--json", safe], 0, 0)
    observe("check-json-is-path-after-source", ["check", safe, "--json"], 1, 1)
    observe("check-last-path-wins-missing", ["check", safe, missing], 1, 1)
    observe("check-against-live-missing", ["check", "--against", sock, safe], 1, 2)
    observe("check-against-no-path", ["check", "--against", sock], 2, 2)
    observe("check-dangling-against-is-path", ["check", "--against"], 1, 1)
    observe("test-usage", ["test"], 2, 2)
    for flag in ("--help", "-h"):
        observe("test-help-" + flag, ["test", flag], 0, 0)
    for flags in (("--filter", "no-match"), ("-f", ""), ("--filter=",), ("--aot",)):
        observe("test-native-" + flags[0], ["test", safe, *flags], 0, 0)
    observe("test-filter-missing", ["test", "--filter"], 2, 2)
    observe("run-usage", ["run"], 2, 2)
    observe("run-repl-usage", ["run", "--repl"], 2, 2)
    observe("run-bench-usage", ["run", "--bench"], 2, 2)
    observe("run-bench-invalid-iteration-panic-domain", ["run", "--bench", "not-an-integer", safe, "main", "[]"], 101, 2)
    observe("run-io-return", ["run", safe], 0, 0)
    nonzero_return = h.output / "return-nine.ultra"
    nonzero_return.write_text("io main ()\n  return 9\nend\n")
    observe("run-nonzero-io-return-policy-gap", ["run", nonzero_return], 0, 9)
    observe("run-alternate-io-entry", ["run", safe, "main"], 0, 2)
    observe("run-literal-argv-separator", ["run", safe, "--", "a b", "--flag"], 0, 0)
    observe("run-json-object-rejected", ["run", safe, "main", "{}"], 1, 2)
    observe("build-usage", ["build"], 2, 2)
    observe("build-output-usage", ["build", safe, "-o"], 2, 2)
    observe("build-from-usage", ["build", "--from"], 2, 2)
    observe("build-from-live-missing", ["build", "--from", sock, "-o", h.output / "not-created"], 1, 2)
    observe("build-duplicate-options", ["build", unsafe, "-o", "one", "-o", "two"], 1, 2)
    observe("build-ignored-extra", ["build", unsafe, "ignored"], 1, 2)
    observe("build-flag-looking-output-value", ["build", unsafe, "-o", "--not-a-flag"], 1, 2)
    for command in ("inspect", "rollback", "pull"):
        observe(command + "-usage", [command], 2, 2)
        observe(command + "-missing-live-target", [command, sock], 1, 1 if command == "pull" else 2)
    observe("swap-usage", ["swap"], 2, 2)
    for flags in ([], ["--patch"], ["--replace"], ["--patch", "--replace"]):
        observe("swap-flags-" + str(len(flags)) + "-" + "-".join(flags), ["swap", sock, safe, *flags], 1, 2)
    observe("pull-output", ["pull", sock, "-o", "source.ultra"], 1, 1)
    observe("pull-dangling-output", ["pull", sock, "-o"], 1, 2)

    # The Rust checker infers slot intervals but intentionally compares return
    # SHAPES, not interval containment. Do not invent a stricter Rust contract.
    return_type = h.output / "return-interval-shape-only.ultra"
    return_type.write_text("fn bad () -> 0..1\n  2\n")
    observe("rust-return-interval-shape-only", ["check", return_type], 0, 0)
    # Closed scalar totality case: both reject a possibly-zero divisor.
    bad_type = h.output / "possibly-zero-divisor.ultra"
    bad_type.write_text("fn bad (x:0..1) -> i64\n  div 1 x\n")
    observe("scalar-division-totality", ["check", bad_type], 1, 1)
    tx_call = h.output / "pure-call-in-tx.ultra"
    tx_call.write_text("fn identity (x:i64) -> i64\n  x\nstate Counter\nreg n 0..2 0\ninv limited reg_bound n <= 2\ntx SET ()\n  value = call identity 2\n  n = value\nend\n")
    observe("tx-pure-call-compiler", ["check", tx_call], 0, 0)
    assert h.source_digest() == h.provenance["sources_sha256"]
    result = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": args.candidate_stage,
              "inventory": inventory, "observations": observations,
              "live_success_protocol_and_embedded_runtime_executed": False,
              "all_runtime_cross_products_exhaustively_tested": False,
              "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


if __name__ == "__main__":
    main()
