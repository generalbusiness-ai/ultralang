#!/usr/bin/env python3
"""Catalog proof plus isolated native private-call controls; NOT a CLI test runner."""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time

from native_harness import NativeHarness, sha256

RUST_SHA256 = "a0bcf51d1a5bb52ee29b3826ab7673045fade40af38a1e81c85d9382f43e1b9c"
MAIN = "io main ()\n  return 0\nend\n"


def test_source(*names):
    return MAIN + "".join(f"test {name}\n  assert_eq 1 1\nend\n" for name in names)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--rust-reference", required=True)
    parser.add_argument("--compiler")
    parser.add_argument("--compiler-stage")
    args = parser.parse_args()
    if args.compiler and not args.compiler_stage:
        parser.error("--compiler requires --compiler-stage")
    repo = Path(__file__).resolve().parents[3]
    h = NativeHarness(args.seed, args.output_dir, repo)
    reference = Path(args.rust_reference).resolve(strict=True)
    assert sha256(reference) == RUST_SHA256, "pin the separately built reference oracle"
    compiler = None
    stage = "seed-built-producer-S1"
    if args.compiler:
        source = Path(args.compiler).resolve(strict=True)
        compiler = h.output / "compiler-input"
        shutil.copyfile(source, compiler)
        compiler.chmod(0o755)
        stage = args.compiler_stage
        h.record_artifact("compiler", compiler, stage, source)
    else:
        # The isolated body builder consumes writer112. Historical S0 must build
        # only the producer graph before this literal consumer is parsed.
        compiler = h.build_producer_bridge()
    probe = h.build(Path(__file__).with_name("test_frontend_probe.ultra"), h.output / "frontend-probe", "build-test-frontend-probe", compiler)
    h.record_artifact("frontend_probe", probe, "built-by-" + stage)
    body_builder = h.build(Path(__file__).with_name("private_test_body_probe.ultra"), h.output / "private-body-builder", "build-private-body-builder", compiler)
    h.record_artifact("private_body_builder", body_builder, "built-by-" + stage)
    body_executions = []
    observations = []
    roots = str(repo / "lib")

    def put(relative, source):
        path = h.output / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(source)
        return str(path)

    def native(mode, argv, name, status=0, library_path=roots):
        result = h.run([probe, mode, *argv], name, cwd=h.output,
                       library_path=library_path, deny_temp_writes=True)
        assert result.returncode == status and result.stderr == b"", (name, result)
        return json.loads(result.stdout)

    def rust(argv, name, library_path=roots):
        # Separate reference oracle, never a bootstrap/compiler fallback. Its
        # inherited host environment and possible AOT toolchain are not native
        # proof. Record actual streams and executable identity independently.
        command = [str(reference), "test", *argv]
        environment = dict(os.environ, ULTRA_LIB_PATH=library_path)
        started = time.time_ns()
        result = subprocess.run(command, cwd=h.output, env=environment,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=90)
        row = {"name": name, "argv": command, "cwd": str(h.output),
               "environment": {"PATH": environment.get("PATH"), "ULTRA_LIB_PATH": library_path},
               "reference_sha256": sha256(reference), "native_sandbox_claimed": False,
               "returncode": result.returncode, "started_ns": started, "ended_ns": time.time_ns(),
               "stdout_base64": base64.b64encode(result.stdout).decode(),
               "stderr_base64": base64.b64encode(result.stderr).decode()}
        with (h.output / "reference-commands.jsonl").open("a") as stream:
            stream.write(json.dumps(row) + "\n")
        return result

    a = put("files/space name 雪.ultra", test_source("alpha_one", "beta", "alpha_two"))
    b = put("files/other.ultra", test_source("gamma"))
    empty = put("files/empty.ultra", "")
    parse_errors = [[], ["--aot"], ["--filter"], ["-f"], ["--jit"], ["--"], [a, "--unknown"], ["--filter", "--help"]]
    for index, argv in enumerate(parse_errors):
        name = f"parse-error-{index}"
        data = native("parse", argv, name, 2)
        oracle = rust(argv, name)
        assert data["kind"] == 0 and oracle.returncode == 2
        assert data["diagnostic"].encode() == oracle.stderr, (name, data, oracle)
        observations.append({"case": name, "kind": "argument-error", "status": 2})
    for index, argv in enumerate([["--help"], ["-h"], ["--help", "--unknown"], [a, "--help", "--unknown"]]):
        name = f"help-{index}"
        data = native("parse", argv, name)
        oracle = rust(argv, name)
        assert data["kind"] == 2 and oracle.returncode == 0 and oracle.stderr == b""
        assert data["diagnostic"].encode() == oracle.stdout, (name, data, oracle)
        observations.append({"case": name, "kind": "help", "status": 0})

    def selection(name, argv, expected, expected_paths=None):
        data = native("catalog", argv, name)
        assert data["kind"] == 1 and data["discovery_status"] == 0
        cases = [case for catalog in data["catalogs"] for case in catalog["cases"]]
        assert all(c["status"] == 0 for c in data["catalogs"]), data
        labels = [case["label"] for case in cases]
        assert labels == expected, (name, labels, expected, data)
        for catalog in data["catalogs"]:
            assert len({c["fid"] for c in catalog["cases"]}) == len(catalog["cases"]), catalog
        assert all(c["line"] >= 1 and (h.output / c["unit"]).is_file() for c in cases)
        if expected_paths is not None:
            assert data["paths"] == expected_paths, data
        oracle = rust(argv, name)
        assert oracle.returncode == 0 and oracle.stderr == b"", (name, oracle)
        # Observational oracle extraction ONLY, for quiet fixed fixtures. This is
        # not a native reporter protocol and is never used by shipped Ultra code.
        observed = [m.group(1) for line in oracle.stdout.decode().splitlines()
                    if (m := re.fullmatch(r"PASS (.*) \([0-9.]+ms\)", line))]
        assert observed == expected, (name, observed, expected, oracle.stdout)
        observations.append({"case": name, "kind": "selection-metadata", "labels": labels,
                             "native_test_execution_claimed": False})
        return data

    selection("default-order", [a], ["alpha_one", "beta", "alpha_two"], [a])
    selection("literal-substring", [a, "--filter", "alpha_"], ["alpha_one", "alpha_two"])
    selection("short-filter", ["-f", "beta", a], ["beta"])
    selection("empty-filter", [a, "--filter="], ["alpha_one", "beta", "alpha_two"])
    selection("flag-token-is-filter-value", [a, "--filter", "--aot"], [])
    selection("help-token-is-filter-value", [a, "-f", "--help"], [])
    selection("last-filter-wins", [a, "-f", "beta", "--filter=alpha_two"], ["alpha_two"])
    selection("repeated-prefix-rust-trim", [a, "--filter=--filter=alpha_one"], ["alpha_one"])
    selection("filter-is-not-glob", [a, "--filter=*"], [])
    selection("filter-is-not-regex", [a, "--filter=^alpha"], [])
    selection("unicode-filter-no-match", [a, "--filter=雪"], [])
    selection("empty-file", [empty], [], [empty])
    selection("multipath-order-duplicates", [b, a, b], [f"{b}::gamma", f"{a}::alpha_one", f"{a}::beta", f"{a}::alpha_two", f"{b}::gamma"], [b, a, b])
    relative_a, relative_b = "./files/space name 雪.ultra", "./files/other.ultra"
    selection("relative-labels-preserved", [relative_a, relative_b],
              [f"{relative_a}::alpha_one", f"{relative_a}::beta", f"{relative_a}::alpha_two", f"{relative_b}::gamma"],
              [relative_a, relative_b])
    explicit = native("parse", [a, "--aot"], "explicit-native-backend")
    assert explicit["backend"] == 2
    selection("explicit-aot-oracle-selection", [a, "--aot", "-f", "beta"], ["beta"])

    dep = put("imports/dependency.ultra", "io helper ()\n  return 1\nend\ntest dependency_only\n  assert 0\nend\ntest root_only\n  assert 0\nend\n")
    entry = put("imports/entry.ultra", "# blank and comment lines affect header spans\n\nuse ./dependency\n" + test_source("root_only"))
    data = selection("relative-import-tests-excluded", [entry], ["root_only"])
    assert data["catalogs"][0]["cases"][0]["unit"] == entry, data
    # B was a dependency of A, but an explicit B invocation gets a FRESH root.
    # B's assertions deliberately fail. Native metadata success is NOT a native
    # runtime pass; the separate Rust oracle observes actual failing selections.
    data = native("catalog", [entry, dep], "explicit-dependency-own-root")
    assert [[c["name"] for c in cat["cases"]] for cat in data["catalogs"]] == [["root_only"], ["dependency_only", "root_only"]], data
    data = native("catalog", [dep, entry], "explicit-dependency-own-root-reversed")
    assert [[c["name"] for c in cat["cases"]] for cat in data["catalogs"]] == [["dependency_only", "root_only"], ["root_only"]], data
    for index, argv in enumerate(([entry, dep], [dep, entry])):
        oracle = rust(argv, f"explicit-root-oracle-{index}")
        assert oracle.returncode == 1, oracle
        expected = ([f"{entry}::root_only"] if index == 0 else []) + [f"{dep}::dependency_only", f"{dep}::root_only"] + ([f"{entry}::root_only"] if index == 1 else [])
        observed = [m.group(1) for line in oracle.stdout.decode().splitlines()
                    if (m := re.fullmatch(r"(?:PASS|FAIL) (.*) \([0-9.]+ms\)(?:: .*)?", line))]
        assert observed == expected, (observed, expected, oracle.stdout)
    observations.append({"case": "explicit-root-not-demoted-both-orders", "kind": "provenance", "native_test_execution_claimed": False})
    for mode in ("gap", "overlap"):
        data = native(mode, [entry], "provenance-" + mode, 1)
        assert data["catalogs"][0]["cases"] == [] and data["catalogs"][0]["error"] == "invalid test source provenance", data
        observations.append({"case": "provenance-" + mode, "kind": "metadata-fault-injection", "status": 1})

    bare_root = h.output / "bare"
    bare_root.mkdir()
    put("bare/sample.ultra", "io api ()\n  return 1\nend\ntest imported_should_not_run\n  assert 0\nend\n")
    bare_entry = put("bare-entry.ultra", "use sample\n" + test_source("bare_root_test"))
    data = native("catalog", [bare_entry], "bare-library-test-exclusion", library_path=f"{bare_root}:{roots}")
    assert [c["name"] for c in data["catalogs"][0]["cases"]] == ["bare_root_test"], data
    oracle = rust([bare_entry], "bare-library-test-exclusion", f"{bare_root}:{roots}")
    assert oracle.returncode == 0 and b"PASS bare_root_test (" in oracle.stdout, oracle
    bare_file = str(bare_root / "sample.ultra")
    direct = native("catalog", [bare_file], "same-library-as-explicit-root")
    assert [c["name"] for c in direct["catalogs"][0]["cases"]] == ["imported_should_not_run"], direct
    oracle = rust([bare_file], "same-library-as-explicit-root")
    assert oracle.returncode == 1 and b"FAIL imported_should_not_run (" in oracle.stdout, oracle
    selection("stdlib-test-exclusion", [put("math-entry.ultra", "use std/math\n" + test_source("math_root_test"))], ["math_root_test"])
    observations.append({"case": "bare-library-test-exclusion", "kind": "provenance", "native_test_execution_claimed": False})

    # Recursive discovery skips hidden entries, sorts EACH directory, preserves
    # argument order/duplicates, and does not merge test modules into one graph.
    x = put("tree/z.ultra", test_source("z_test"))
    y = put("tree/sub/a.ultra", test_source("a_test"))
    put("tree/.hidden.ultra", test_source("hidden"))
    put("tree/.hidden_dir/ignored.ultra", test_source("hidden_dir"))
    put("tree/not-ultra.txt", "not source")
    tree = str(h.output / "tree")
    selection("recursive-target-expansion", [tree], [f"{y}::a_test", f"{x}::z_test"], [y, x])
    # Directory modules have main.ultra: include immediate hidden *.ultra files,
    # preserve Rust byte order (not the producer's schema-first order).
    hidden = put("module/.hidden.ultra", "test module_hidden\n  assert_eq 1 1\nend\n")
    main_file = put("module/main.ultra", test_source("module_main"))
    schema = put("module/schema.ultra", "test module_schema\n  assert_eq 1 1\nend\n")
    put("module/sub/ignored.ultra", test_source("module_nested_ignored"))
    selection("directory-module-order", [str(h.output / "module")], ["module_hidden", "module_main", "module_schema"])
    # If main imports a sibling before enumeration reaches it, that sibling is a
    # dependency in this directory's shared graph and its tests remain excluded.
    imported = put("module-graph/z.ultra", "io sibling ()\n  return 0\nend\ntest sibling_not_root\n  assert 0\nend\n")
    put("module-graph/main.ultra", "use ./z\n" + test_source("directory_root"))
    selection("directory-module-first-load-role", [str(h.output / "module-graph")], ["directory_root"])

    duplicate = put("duplicate.ultra", test_source("duplicate", "duplicate"))
    data = native("catalog", [duplicate, "--filter=no-match"], "duplicates-before-filter", 1)
    assert data["catalogs"][0]["cases"] == [] and "duplicate test" in data["catalogs"][0]["error"], data
    assert rust([duplicate, "--filter=no-match"], "duplicates-before-filter").returncode == 1
    observations.append({"case": "duplicates-before-filter", "kind": "catalog-error", "status": 1})

    # Test names are labels in a separate namespace from private fn/io symbols.
    # Duplicate detection must see ORIGINAL names even when filtering selects none.
    private_dup_source = "io _same ()\n  return 1\nend\ntest _same\n  value = _same\n  assert_eq value 1\nend\n"
    put("private-duplicates/main.ultra", private_dup_source)
    put("private-duplicates/z.ultra", private_dup_source)
    private_dir = str(h.output / "private-duplicates")
    for suffix, flags in (("all", []), ("filter-none", ["--filter=no-match"])):
        name = "duplicate-original-private-test-names-" + suffix
        data = native("catalog", [private_dir, *flags], name, 1)
        assert data["catalogs"][0]["cases"] == [] and data["catalogs"][0]["error"] == "duplicate test `_same`", data
        oracle = rust([private_dir, *flags], name)
        assert oracle.returncode == 1 and b"duplicate `test` definition `_same`" in oracle.stderr, oracle
        observations.append({"case": name, "kind": "original-name-duplicate-error", "status": 1})

    put("private-whitespace-duplicates/main.ultra", private_dup_source.replace("\ntest _same", "\n  test _same"))
    put("private-whitespace-duplicates/z.ultra", private_dup_source.replace("\ntest _same", "\n\ttest\t_same"))
    whitespace_dir = str(h.output / "private-whitespace-duplicates")
    for suffix, flags in (("all", []), ("filter-none", ["--filter=no-match"])):
        name = "duplicate-private-test-names-whitespace-" + suffix
        data = native("catalog", [whitespace_dir, *flags], name, 1)
        assert data["catalogs"][0]["cases"] == [] and data["catalogs"][0]["error"] == "duplicate test `_same`", data
        oracle = rust([whitespace_dir, *flags], name)
        assert oracle.returncode == 1 and b"duplicate `test` definition `_same`" in oracle.stderr, oracle
        observations.append({"case": name, "kind": "original-name-duplicate-error", "status": 1})

    def private_body(name, source_path, marker, expected_status=0):
        # These quiet, stateless fixtures have exactly ONE test, enforced by the
        # builder. Use the existing native test emitter and fresh processes;
        # observe actual exit + helper marker, NEVER parse PASS as a protocol.
        executable = h.output / (name + "-native-test")
        emitted = h.run([body_builder, source_path, executable], name + "-emit", cwd=h.output, library_path=roots)
        assert emitted.returncode == 0 and emitted.stderr == b"", emitted
        inventory = json.loads(emitted.stdout)["units"]
        assert inventory and len({u["path"] for u in inventory}) == len(inventory), inventory
        assert all(Path(u["path"]).is_file() and u["role"] in (0, 1) for u in inventory), inventory
        h.record_artifact(name + "_native_body", executable, "emitted-by-private-body-builder-built-by-" + stage)
        result = h.run([executable], name + "-execute", cwd=h.output, deny_temp_writes=True)
        assert result.returncode == expected_status and result.stdout.count(marker) == 1, result
        if expected_status == 0:
            assert result.stderr == b"", result
        else:
            assert b"assert_eq failed" in result.stderr, result
        assert executable.stat().st_mode & 0o777 == 0o755
        body_executions.append({"case": name, "executable_sha256": sha256(executable), "status": result.returncode,
                                "expected_status": expected_status,
                                "builder_sha256": sha256(body_builder), "loaded_units": inventory,
                                "source_sha256": {u["path"]: sha256(u["path"]) for u in inventory}})
        observations.append({"case": name, "kind": "isolated-native-private-call", "status": result.returncode,
                             "expected_status": expected_status,
                             "native_cli_test_execution_claimed": False})

    local_private = put("private-local.ultra", "io _helper ()\n  io_write 1 \"PRIVATE_LOCAL_CALLED\\n\"\n  return 37\nend\ntest _helper\n  value = _helper\n  assert_eq value 37\nend\n")
    data = selection("original-private-label", [local_private], ["_helper"])
    assert data["catalogs"][0]["cases"][0]["name"] == "_helper", data
    selection("original-private-filter", [local_private, "--filter=_helper"], ["_helper"])
    selection("mangled-private-filter-is-not-label", [local_private, "--filter=__m1__helper"], [])
    private_body("private-local-io-call", local_private, b"PRIVATE_LOCAL_CALLED\n")
    bad_assert = put("private-local-failing.ultra", Path(local_private).read_text().replace("assert_eq value 37", "assert_eq value 38"))
    private_body("private-call-assertion-failure-calibration", bad_assert, b"PRIVATE_LOCAL_CALLED\n", expected_status=1)
    indented = put("private-indented.ultra", Path(local_private).read_text().replace("\ntest _helper", "\n\ttest\t_helper # original label"))
    selection("private-test-header-whitespace-comment", [indented, "--filter=_helper"], ["_helper"])
    private_body("private-indented-io-call", indented, b"PRIVATE_LOCAL_CALLED\n")

    put("private-cross/dep.ultra", "export api\nio _helper ()\n  io_write 1 \"PRIVATE_DEP_CALLED\\n\"\n  return 73\nend\nio api ()\n  value = _helper\n  return value\nend\n")
    cross_private = put("private-cross/root.ultra", "use ./dep as dep\nio _helper ()\n  return 11\nend\ntest _helper\n  own = _helper\n  value = dep.api\n  assert_eq own 11\n  assert_eq value 73\nend\n")
    selection("dependency-private-function-root-test-name", [cross_private, "--filter=_helper"], ["_helper"])
    selection("cross-module-mangled-filter-is-not-label", [cross_private, "--filter=__m2__helper"], [])
    private_body("private-dependency-io-call", cross_private, b"PRIVATE_DEP_CALLED\n")

    private_fn = put("private-fn.ultra", "fn _identity (n:i64) -> i64\n  n\ntest _identity\n  value = _identity 36\n  assert_eq value 36\n  io_write 1 \"PRIVATE_FN_CALLED\\n\"\nend\n")
    selection("private-pure-function-test-name", [private_fn], ["_identity"])
    private_body("private-pure-function-call", private_fn, b"PRIVATE_FN_CALLED\n")

    hidden_public_name = put("private-export.ultra", "export api\nio helper ()\n  io_write 1 \"PRIVATE_EXPORT_CALLED\\n\"\n  return 89\nend\nio api ()\n  return 0\nend\ntest helper\n  value = helper\n  assert_eq value 89\nend\n")
    selection("non-exported-function-test-label", [hidden_public_name], ["helper"])
    private_body("private-non-exported-call", hidden_public_name, b"PRIVATE_EXPORT_CALLED\n")

    literal_prefix = put("private-literal-prefix.ultra", "io _helper ()\n  io_write 1 \"PRIVATE_LITERAL_CALLED\\n\"\n  return 91\nend\ntest __m1__helper\n  value = _helper\n  assert_eq value 91\nend\n")
    selection("literal-mangle-like-test-name-not-demangled", [literal_prefix, "--filter=__m1__helper"], ["__m1__helper"])
    private_body("private-literal-prefix-call", literal_prefix, b"PRIVATE_LITERAL_CALLED\n")

    keyword = put("private-keyword.ultra", "export api\nio test (arg:i64)\n  io_write 1 \"PRIVATE_KEYWORD_CALLED\\n\"\n  return arg\nend\nio api ()\n  value = test 97\n  return value\nend\ntest keyword_label\n  value = api\n  assert_eq value 97\nend\n")
    selection("test-keyword-not-private-function-reference", [keyword], ["keyword_label"])
    private_body("private-keyword-function-call", keyword, b"PRIVATE_KEYWORD_CALLED\n")

    # Regression: the existing compiler removes fiber lines before capturing
    # fn_hdr_line. Unique mapping ALONE can silently demote a root test into a
    # dependency span. Reject actual replacement, not names/paths/identifiers.
    fiber_dep = put("fiber/dep.ultra", "fiber pauser ()\n  yield 1\n  return 0\nend\n")
    fiber_root = put("fiber/root.ultra", "use ./dep\ntest root_must_not_disappear\n  assert 0\nend\n")
    unsupported = "test header provenance after source lowering is unsupported"
    for name, path in (("dependency-fiber-origin", fiber_root),
                       ("direct-fiber-origin", put("fiber/direct.ultra", "fiber pauser ()\n  yield 1\n  return 0\nend\ntest direct_test\n  assert 1\nend\n"))):
        data = native("catalog", [path], name, 1)
        assert data["catalogs"][0]["error"] == unsupported and data["catalogs"][0]["cases"] == [], data
        observations.append({"case": name, "kind": "unsupported-source-replacement", "status": 1})
    data = native("catalog", [fiber_root, "--filter=no-match"], "lowering-guard-before-filter", 1)
    assert data["catalogs"][0]["error"] == unsupported and data["catalogs"][0]["cases"] == [], data
    observations.append({"case": "lowering-guard-before-filter", "kind": "unsupported-source-replacement", "status": 1})
    oracle = rust([fiber_root], "fiber-root-test-must-exist")
    assert oracle.returncode == 1 and b"FAIL root_must_not_disappear (" in oracle.stdout, oracle
    identifier = put("fiber/identifier.ultra", "test identifier_only\n  fiber = 7\n  assert_eq fiber 7\nend\n")
    selection("fiber-identifier-is-not-source-replacement", [identifier], ["identifier_only"])
    regex = put("append-only.ultra", "test append_only_runtime\n  re = re_compile \"a\" 1\n  matched = re_match re \"a\" 1\n  assert 1\nend\n")
    selection("append-only-runtime-preserves-origins", [regex], ["append_only_runtime"])

    bounded = h.output / "depth"
    leaf = bounded
    for _ in range(32):
        leaf /= "d"
    leaf.mkdir(parents=True)
    deep_file = put(str(leaf.relative_to(h.output) / "leaf.ultra"), test_source("deep_test"))
    data = native("discover", [str(bounded)], "depth-32-accepted")
    assert data["paths"] == [deep_file], data
    put(str(leaf.relative_to(h.output) / "d/too-deep.ultra"), test_source("too_deep"))
    data = native("discover", [a, str(bounded)], "depth-33-fails-clears-prefix", 1)
    assert data["paths"] == [] and "depth > 32" in data["discovery_error"], data
    observations.append({"case": "depth-32-accepted-33-fails-closed", "kind": "bounded-discovery", "status": 1})
    blocked = h.output / "blocked/sub"
    blocked.mkdir(parents=True)
    put("blocked/sub/test.ultra", test_source("blocked"))
    blocked.chmod(0)
    try:
        try:
            list(blocked.iterdir())
        except PermissionError:
            pass
        else:
            raise AssertionError("nested unreadable directory calibration did not fail")
        data = native("discover", [a, str(blocked.parent)], "nested-read-error-propagates", 1)
        assert data["paths"] == [] and data["discovery_status"] == 1, data
    finally:
        blocked.chmod(0o755)
    observations.append({"case": "calibrated-nested-read-error", "kind": "discovery-error", "status": 1})
    stat_dir = h.output / "stat-error"
    stat_dir.mkdir()
    (stat_dir / "dangling.ultra").symlink_to(stat_dir / "absent")
    data = native("discover", [a, str(stat_dir)], "nested-stat-error-propagates", 1)
    assert data["paths"] == [], data
    observations.append({"case": "nested-stat-error", "kind": "fail-closed-not-filesystem-parity", "status": 1})
    assert h.source_digest() == h.provenance["sources_sha256"], "sources changed during proof"
    result = {"passed": True, "compiler_stage": stage, "cases": observations,
              "native_cli_test_execution_claimed": False, "native_reporter_protocol_claimed": False,
              "isolated_native_private_body_executions": body_executions,
              "model_checking_parity_claimed": False, "arbitrary_filesystem_parity_claimed": False,
              "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
