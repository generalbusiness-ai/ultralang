#!/usr/bin/env python3
"""Resolved-unit provenance is first-read data, not trusted-core classification."""
import argparse
import json
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256
from test_imported_models import MODEL

EMPTY_BLAKE3 = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
MAIN = "io main ()\n  return 0\nend\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--compiler")
    parser.add_argument("--compiler-stage")
    args = parser.parse_args()
    if args.compiler and not args.compiler_stage:
        parser.error("--compiler requires --compiler-stage")
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    compiler = None
    compiler_stage = "historical-S0"
    if args.compiler:
        compiler = harness.output / "compiler-test-input"
        shutil.copyfile(Path(args.compiler).resolve(strict=True), compiler)
        compiler.chmod(0o755)
        compiler_stage = args.compiler_stage
        harness.record_artifact("compiler", compiler, compiler_stage, args.compiler)
    probe = harness.build(Path(__file__).with_name("metadata_probe.ultra"), harness.output / "metadata-probe", "build-metadata-probe", compiler)
    harness.record_artifact("metadata_probe", probe, "built-by-" + compiler_stage)
    cases = []

    def put(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def load(path, name, roots=None, status=0):
        result = harness.run([probe, path, ""], name, cwd=harness.output, library_path=roots)
        assert result.returncode == status and result.stderr == b"", result
        data = json.loads(result.stdout)
        units = data["units"]
        assert len({u["path"] for u in units}) == len(units), units
        for unit in units:
            # Independent direct raw read through the test utility, without loader
            # projection, comment removal, import rewriting, or canonicalization.
            direct = harness.run([probe, "--digest", unit["path"]], name + "-raw-digest", cwd=harness.output)
            assert direct.returncode == 0 and direct.stderr == b"", direct
            assert unit["digest"] == direct.stdout.decode() == unit["retained_digest"], unit
            assert unit["kind"] in (0, 1) and unit["projection"] in (0, 1), unit
            assert set(unit) == {"path", "digest", "retained_digest", "kind", "root", "projection", "role", "line_start", "line_end"}, unit
            assert unit["role"] in (0, 1), unit
        if status == 0:
            # First-read order differs from postorder emission; spans partition
            # actual emitted LF lines, not raw file lines or projected text.
            cursor = 1
            for unit in sorted(units, key=lambda u: (u["line_start"], u["line_end"])):
                assert unit["line_start"] == cursor, (unit, cursor)
                assert unit["line_end"] >= cursor, unit
                cursor = unit["line_end"]
            assert cursor == 1 + data["merged"].count("\n"), data
        cases.append({"case": name, "units": len(units), "status": status})
        return data

    diamond = harness.output / "diamond"
    entry = put(diamond / "main.ultra", "use ./left\nuse ./right\n" + MAIN)
    left = put(diamond / "left.ultra", "use ./shared\nio left ()\n  return 0\nend\n")
    shared = put(diamond / "shared.ultra", "io shared ()\n  return 0\nend\n")
    right = put(diamond / "right.ultra", "use ./shared\nio right ()\n  return 0\nend\n")
    data = load(entry, "diamond-first-read-order")
    assert [u["path"] for u in data["units"]] == [str(p) for p in (entry, left, shared, right)], data
    assert data["units"][0]["root"] == ""
    assert [u["role"] for u in data["units"]] == [0, 1, 1, 1], data
    assert all(u["kind"] == 0 and u["projection"] == 0 for u in data["units"])
    assert all(u["root"] == str(diamond) for u in data["units"][1:])
    assert data["merged"] == data["project"]

    libraries = harness.output / "libraries"
    root_a, root_b = libraries / "a", libraries / "b"
    package_a = put(root_a / "sample/lib.ultra", "use ./child\nio api ()\n  return 1\nend\n")
    child = put(root_a / "sample/child.ultra", "io child ()\n  return 0\nend\n")
    package_b = put(root_b / "sample.ultra", "io api ()\n  return 2\nend\n")
    app = put(libraries / "app/main.ultra", "use sample\n" + MAIN)
    data = load(app, "selected-environment-root-a", f"{root_a}:{root_b}")
    assert [u["path"] for u in data["units"]] == [str(app), str(package_a), str(child)]
    package, nested = data["units"][1:]
    assert (package["kind"], package["root"], package["projection"]) == (1, str(root_a), 1), package
    assert (nested["kind"], nested["root"], nested["projection"]) == (0, str(child.parent), 1), nested
    assert "io api" in data["merged"] and "io api" not in data["project"]
    data = load(app, "selected-environment-root-b", f"{root_b}:{root_a}")
    assert [u["path"] for u in data["units"]] == [str(app), str(package_b)]
    assert data["units"][1]["root"] == str(root_b)
    data = load(package_a, "same-library-as-direct-project-target")
    assert all(u["kind"] == 0 and u["projection"] == 0 for u in data["units"])
    assert data["units"][0]["root"] == ""

    # Later resolution cannot overwrite provenance of an already deduped unit.
    aliases = harness.output / "aliases"
    alias_root = aliases / "lib"
    module = put(alias_root / "sample.ultra", "io api ()\n  return 0\nend\n")
    for relative_first in (True, False):
        imports = ["use ./lib/sample.ultra\n", "use sample\n"]
        if not relative_first:
            imports.reverse()
        entry = put(aliases / "main.ultra", "".join(imports) + MAIN)
        data = load(entry, "first-resolution-relative" if relative_first else "first-resolution-library", str(alias_root))
        assert len(data["units"]) == 2 and data["units"][1]["path"] == str(module), data
        unit = data["units"][1]
        assert (unit["kind"], unit["root"], unit["projection"]) == ((0, str(aliases), 0) if relative_first else (1, str(alias_root), 1)), unit

    raw = harness.output / "raw"
    entry = put(raw / "main.ultra", "use ./empty\n" + MAIN)
    empty = put(raw / "empty.ultra", "")
    data = load(entry, "known-empty-raw-digest")
    assert data["units"][1]["digest"] == EMPTY_BLAKE3
    empty.write_text("# original comment\n")
    before = load(entry, "raw-comment-before")
    empty.write_text("# modified comment\n")
    after = load(entry, "raw-comment-after")
    assert before["merged"] == after["merged"] and before["project"] == after["project"]
    assert before["units"][1]["digest"] != after["units"][1]["digest"]
    assert before["units"][0] == after["units"][0]

    # Conflict checks precede logical dedup and projection: the second distinct
    # source is rejected, never silently assigned the first unit\'s raw digest.
    for relative_first in (True, False):
        root = harness.output / ("conflict-" + str(relative_first))
        local = put(root / "local/lib/sample.ultra", "io api ()\n  return 0\nend\n")
        external = put(root / "external/lib/sample.ultra", MODEL)
        imports = ["use ./lib/sample.ultra\n", "use sample\n"]
        if not relative_first:
            imports.reverse()
        entry = put(root / "local/main.ultra", "".join(imports) + MAIN)
        data = load(entry, root.name, roots=external.parent, status=1)
        assert data["error"].startswith("conflicting module paths for `lib:sample`"), data
        assert [u["path"] for u in data["units"]] == [str(entry), str(local if relative_first else external)], data
        assert data["units"][1]["projection"] == (0 if relative_first else 1), data

    missing = put(harness.output / "missing/main.ultra", "use ./absent\n" + MAIN)
    data = load(missing, "no-invented-unread-unit", status=1)
    assert len(data["units"]) == 1 and data["error"].startswith("cannot resolve module"), data
    summary = {"passed": True, "cases": cases, "probe_sha256": sha256(probe),
               "probe_compiler_stage": compiler_stage,
               "raw_content_not_canonical_digest": True,
               "first_read_dedup_and_projection_preserved": True,
               "metadata_grants_trusted_core_status": False,
               "complete_model_coverage_claimed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
