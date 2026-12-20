#!/usr/bin/env python3
"""Real create-new consumer: permissions, existing aliases, EFBIG, and racing builds."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import stat

from native_harness import NativeHarness, sha256


class ArtifactProbe:
    def __init__(self, harness, compiler, compiler_stage):
        self.harness = harness
        self.binary = harness.build(Path(__file__).with_name("artifact_probe.ultra"),
                                    harness.output / "artifact-probe", "current-producer-builds-new-builtin-artifact-probe", compiler)
        harness.record_artifact("artifact_probe", self.binary, "built-by-" + compiler_stage)

    def write(self, path, mode, data, expected, label, limit=None):
        result = self.harness.run([self.binary, path, mode, data], label, file_size_limit=limit)
        assert (result.returncode, result.stdout, result.stderr) == (0, f"{expected}\n".encode(), b""), result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--candidate-stage", required=True)
    parser.add_argument("--compiler", required=True)
    parser.add_argument("--compiler-stage", required=True)
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    candidate, compiler = harness.output / "ultra-native-tested", harness.output / "compiler-test-input"
    for role, source, target, stage in (("native_cli", args.candidate, candidate, args.candidate_stage),
                                        ("compiler", args.compiler, compiler, args.compiler_stage)):
        shutil.copyfile(Path(source).resolve(strict=True), target)
        target.chmod(0o755)
        harness.record_artifact(role, target, stage, source)
    probe = ArtifactProbe(harness, compiler, args.compiler_stage)
    private = harness.output / "private-magic"
    probe.write(private, "private", "magic", 0, "magic-does-not-grant-execute")
    assert private.read_bytes() == b"\xcf\xfa\xed\xfe" and stat.S_IMODE(private.stat().st_mode) == 0o600
    executable = harness.output / "explicit-executable"
    probe.write(executable, "native", "payload", 0, "explicit-0755-mode")
    assert executable.read_bytes() == b"payload" and stat.S_IMODE(executable.stat().st_mode) == 0o755
    empty = harness.output / "empty"
    probe.write(empty, "private", "", 0, "empty-artifact-valid")
    assert empty.read_bytes() == b"" and stat.S_IMODE(empty.stat().st_mode) == 0o600

    original = harness.output / "original"
    original.write_bytes(b"SOURCE BYTES")
    symlink = harness.output / "symlink"
    symlink.symlink_to(original)
    hardlink = harness.output / "hardlink"
    hardlink.hardlink_to(original)
    dangling = harness.output / "dangling"
    absent_target = harness.output / "absent-target"
    dangling.symlink_to(absent_target)
    directory = harness.output / "directory"
    directory.mkdir()
    fifo = harness.output / "fifo"
    os.mkfifo(fifo)
    kinds = {"regular": original, "symlink": symlink, "hardlink": hardlink,
             "dangling-symlink": dangling, "directory": directory, "fifo": fifo}
    for kind, path in kinds.items():
        before = path.lstat()
        probe.write(path, "native", "REPLACEMENT", -2, "existing-" + kind)
        after = path.lstat()
        assert (before.st_dev, before.st_ino, before.st_mode) == (after.st_dev, after.st_ino, after.st_mode)
        assert original.read_bytes() == b"SOURCE BYTES"
    assert dangling.readlink() == absent_target and not absent_target.exists()
    invalid = harness.output / "invalid-mode"
    probe.write(invalid, "invalid", "payload", -1, "invalid-mode-before-create")
    assert not invalid.exists()
    missing = harness.output / "missing-parent/file"
    probe.write(missing, "private", "payload", -1, "missing-parent-before-create")
    assert not missing.parent.exists()
    probe.write("", "private", "payload", -1, "empty-path-before-create")

    # Actual kernel EFBIG after successful exclusive creation, not a mocked status.
    partial = harness.output / "partial-probe"
    probe.write(partial, "private", "abcdef", -3, "postcreate-EFBIG-preserves-partial", limit=1)
    assert partial.read_bytes() == b"a" and stat.S_IMODE(partial.stat().st_mode) & ~0o600 == 0
    probe.write(partial, "private", "replacement", -2, "partial-is-never-retried-or-unlinked")
    assert partial.read_bytes() == b"a"

    source_a, source_b = harness.output / "a.ultra", harness.output / "b.ultra"
    source_a.write_text("io main ()\n  return 7\nend\n")
    source_b.write_text("io main ()\n  return 9\nend\n")
    source_hashes = [sha256(source_a), sha256(source_b)]
    controls = []
    for source in (source_a, source_b):
        target = harness.output / (source.stem + "-control")
        result = harness.run([candidate, "build", source, "-o", target], "build-control-" + source.stem)
        assert (result.returncode, result.stdout, result.stderr) == (0, b"", b""), result
        assert stat.S_IMODE(target.stat().st_mode) == 0o755
        controls.append(sha256(target))
    result = harness.run([candidate, "build", source_a, "-o", dangling], "CLI-dangling-symlink-OEXCL")
    assert (result.returncode, result.stdout, result.stderr) == (1, b"", b"ultra-native: build destination already exists\n"), result
    assert dangling.readlink() == absent_target and not absent_target.exists()
    cli_partial = harness.output / "partial-native-artifact"
    result = harness.run([candidate, "build", source_a, "-o", cli_partial], "CLI-postcreate-EFBIG", file_size_limit=64)
    assert result.returncode == 1 and result.stdout == b"" and b"-3 (post-create failure; partial artifact may remain)" in result.stderr, result
    assert len(cli_partial.read_bytes()) == 64 and stat.S_IMODE(cli_partial.stat().st_mode) & ~0o600 == 0
    partial_hash = sha256(cli_partial)
    result = harness.run([candidate, "build", source_a, "-o", cli_partial], "CLI-partial-destination-no-retry")
    assert result.returncode == 1 and b"already exists" in result.stderr and sha256(cli_partial) == partial_hash, result

    races = []
    for iteration in range(4):
        destination = harness.output / ("concurrent-" + str(iteration))
        def build(index):
            return harness.run([candidate, "build", (source_a, source_b)[index], "-o", destination],
                               f"concurrent-{iteration}-writer-{index}")
        with ThreadPoolExecutor(max_workers=2) as pool:
            results = list(pool.map(build, (0, 1)))
        assert sorted(r.returncode for r in results) == [0, 1], results
        winner = next(i for i, result in enumerate(results) if result.returncode == 0)
        assert sha256(destination) == controls[winner]
        executed = harness.run([destination], "execute-winner-" + str(iteration))
        assert executed.returncode == (7, 9)[winner], executed
        assert all(result.stdout == b"" for result in results)
        assert results[1 - winner].stderr == b"ultra-native: build destination already exists\n"
        races.append({"iteration": iteration, "winner": winner, "sha256": sha256(destination)})
    assert [sha256(source_a), sha256(source_b)] == source_hashes
    summary = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": args.candidate_stage,
               "probe_compiler_stage": args.compiler_stage, "existing_object_kinds": list(kinds), "races": races,
               "exclusive_creation_consumed": True, "postcreate_failure_not_unlinked": True,
               "durability_or_after_close_path_ownership_claimed": False, "production_cutover_allowed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
