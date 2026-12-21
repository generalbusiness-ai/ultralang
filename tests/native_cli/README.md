# Retained native CLI audit fixtures

The `.ultra` fixtures and JSON/text contract snapshots are retained for audit and
future focused regression tests. They include deliberate negative inputs.
Do not run this whole tree as a positive corpus.

The retired reference-toolchain test wrappers are no longer present. Their
historical contract/parity JSON and help text describe their recorded revision,
not the current native CLI's capabilities or release readiness.

Current executable route, host-dispatch, producer-equality and complete native
test-corpus gates are [pure Ultra](../../tools/ultraboot/ci/native-cli/main.ultra)
and run on all three [primary CI hosts](../../tools/ultraboot/ci/README.md).
