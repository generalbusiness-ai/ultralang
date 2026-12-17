# ultralang Agent Instructions

- Integration: direct to main
- Run all Cargo commands through `cargo gc` (`cargo gc build`, `cargo gc test`, `cargo gc clippy --all-targets -- -D warnings`).
- Record consequential architecture decisions as numbered RFDs in `docs/rfds/RFD####-title.md`.
- Keep crates thin and focused; keep deployable binaries/CLIs as thin shims over library crates.
- Keep all validation evidence executable (unit tests, property tests, fuzzers, and scripted eval harnesses).
