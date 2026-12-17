# ultralang

An agent-native, live-modifiable, model-checkable programming language designed
for LLMs to write, verify, hot-swap, and run at native CPU/GPU speed.

Humans specify contracts, invariants, and resource budgets; agents operate in a
flat, BPE-minimal, linearly-typed graph IR backed by a sub-millisecond
compiler, bounded model checker, native JIT, and atomic hot-reload runtime.

## Status

Early architecture and prototype stage. See
[docs/rfds/RFD0001-ultralang-architecture.md](docs/rfds/RFD0001-ultralang-architecture.md)
for the core design and double-blinded eval plan.

## Development

Build and test through `cargo gc`:

```sh
cargo gc build
cargo gc test
cargo gc clippy --all-targets -- -D warnings
```
