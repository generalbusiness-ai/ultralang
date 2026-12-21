#!/usr/bin/env python3
"""Real TempArtifact run/test consumers, raw outcomes and pinned Rust observations."""
import argparse
import json
from pathlib import Path
import re
import shutil
import stat

from native_harness import NativeHarness, sha256
from rust_oracle import RustOracle


def test_events(stdout):
    return re.findall(rb"^(PASS|FAIL) (.*?) \([0-9.]+ms\)", stdout, re.M)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("seed", "output-dir", "candidate", "candidate-stage", "compiler", "compiler-stage", "rust-reference"):
        parser.add_argument("--" + key, required=True)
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
    probe = h.build(Path(__file__).with_name("process_probe.ultra"), h.output / "process-probe", "build-process-probe", compiler)
    h.record_artifact("process_probe", probe, "built-by-" + args.compiler_stage)
    source = h.output / "child.ultra"
    source.write_text("io main ()\n  exit 127\nend\n")
    image = h.build(source, h.output / "child-image", "build-real-child-image", compiler)
    parent = h.output / "explicit-cooperative-parent"
    parent.mkdir()
    outcomes = []

    def observe(name, payload, parent_path=parent, **kwargs):
        run = h.run([probe, payload, parent_path], name, **kwargs)
        assert run.returncode == 0 and not run.stderr, run
        data = json.loads(run.stdout)
        outcomes.append({"case": name, **data})
        return data

    data = observe("actual-child-127", image)
    assert data["phase"] == 3 and data["operation"] == 127
    assert data["cleanup_attempted"] == 1 and data["cleanup"] == data["policy"] == 0
    assert not Path(data["path"]).exists() and not list(parent.iterdir())
    data = observe("create-failure-no-dispose", image, "relative-untrusted-parent")
    assert data["phase"] == 0 and data["operation"] < 0 and data["cleanup_attempted"] == 0 and data["path"] == ""
    data = observe("kernel-EFBIG-seal-failure-disposes", image, file_size_limit=0)
    assert data["phase"] == 2 and data["operation"] == -3 and data["cleanup_attempted"] == 1
    assert data["cleanup"] == data["policy"] == 0 and not Path(data["path"]).exists()
    assert not list(parent.iterdir())
    invalid = h.output / "invalid-image"
    invalid.write_bytes(b"not an executable; no shell fallback\n")
    data = observe("ENOEXEC-close-only-residue", invalid)
    assert data["phase"] == 3 and data["operation"] == -8
    assert data["cleanup_attempted"] == data["cleanup"] == data["policy"] == 1
    residue = Path(data["path"])
    assert residue.read_bytes() == invalid.read_bytes()
    assert stat.S_IMODE(residue.stat().st_mode) == stat.S_IMODE(residue.parent.stat().st_mode) == 0o700
    # Do NOT turn diagnostic path text into cleanup authority or retry disposal.
    assert list(parent.iterdir()) == [residue.parent]

    # Public run uses exactly the same lifecycle, literal argv and inherited IO.
    source.write_text('io main ()\n  io_write 1 "LIVE CHILD\\n"\n  return 0\nend\n')
    run = h.run([candidate, "run", source], "public-run-removes-cooperative-workspace")
    assert (run.returncode, run.stdout, run.stderr) == (0, b"LIVE CHILD\n", b""), run
    assert not list(h.temp_parent.iterdir())
    denied = h.run([candidate, "run", source], "public-run-denied-exec-leaves-and-closes", allow_run_executables=False)
    assert denied.returncode == 1 and not denied.stdout and b"disposal:1 policy:1" in denied.stderr, denied
    assert b"program may have run" in denied.stderr and b"no pathname cleanup retry" in denied.stderr
    retained = list(h.temp_parent.iterdir())
    assert len(retained) == 1 and (retained[0] / "program").is_file()

    observations = []

    def compare(name, paths, *, flags=(), status=0, barrier=False):
        arguments = ["test", *paths, *flags]
        before = set(h.temp_parent.iterdir())
        native = h.run([candidate, *arguments], name, library_path=str(repo / "lib"), deny_temp_writes=barrier, timeout=180)
        rust = oracle.run(arguments, name)
        assert native.returncode == rust.returncode == status, (name, native, rust)
        events = test_events(native.stdout)
        assert events == test_events(rust.stdout), (name, native, rust)
        assert set(h.temp_parent.iterdir()) == before, (name, list(h.temp_parent.iterdir()))
        observations.append({"case": name, "status": status,
                             "events": [(kind.decode(), label.decode()) for kind, label in events],
                             "exact_streams_equal": native.stdout == rust.stdout and native.stderr == rust.stderr})
        return native

    def put(name, text):
        path = h.output / (name + ".ultra")
        path.write_text(text)
        return path

    returns = put("returns", "test implicit\n  incidental = 17\nend\ntest explicit\n  return 7\nend\ntest afterward\n  assert_eq 2 2\nend\n")
    compare("implicit-zero-explicit-seven-and-continue", [returns], status=1)
    assertions = put("assertions", "test fails\n  assert_eq 1 2\nend\ntest afterward\n  println 303\n  assert_eq 3 3\nend\n")
    failed = compare("assertion-real-exit-and-next-test", [assertions], status=1)
    assert b"303\n" in failed.stdout and b"assert_eq failed" in failed.stderr
    state = put("fresh-state", "state Local\nreg n 0..1 0\ninv bound reg_bound n <= 1\ntx SET ()\n  n = 1\nend\ntest mutates\n  assert_eq (SET) 1\nend\ntest fresh\n  assert_eq (reg_get n) 0\nend\n")
    compare("state-is-fresh-per-case", [state])
    dependency = put("dependency", "io value ()\n  return 4\nend\ntest must_not_run\n  exit 99\nend\n")
    root = put("root", "use ./dependency\ntest _selected\n  assert_eq (value) 4\nend\n")
    compare("dependencies-not-selected", [root])
    compare("filter-no-matches-no-workspace", [returns], flags=["--filter", "no-match"], barrier=True)
    compare("multi-target-raw-order-duplicates", [root, state, root], flags=["--filter=selected"])
    compare("explicit-aot-same-real-process-engine", [state], flags=["--aot"])
    bad = put("checked-even-filtered", "fn bad (x:0..1) -> i64\n  div 1 x\ntest good\n  assert_eq 1 1\nend\n")
    compare("check-before-empty-selection", [bad], flags=["--filter=no-match"], status=1, barrier=True)
    compare("actual-pure-library-math-tests", [repo / "lib/std/math.ultra"])
    compare("actual-pure-library-dns-tests", [repo / "lib/net/dns.ultra"])
    assert h.source_digest() == h.provenance["sources_sha256"]
    result = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": args.candidate_stage,
              "outcomes": outcomes, "public_test_differentials": observations,
              "cooperative_workspace_precondition": True, "hostile_same_uid_isolation": False,
              "child_return_proves_descendant_quiescence": False,
              "failure_stderr_capture_matches_Rust": False, "default_engine_is_Rust_JIT": False,
              "full_426_suite_success_claimed": False, "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


if __name__ == "__main__":
    main()
