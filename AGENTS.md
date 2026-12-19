# ultralang Agent Instructions

Read `.agents/AGENTS.md` before starting any task — it contains the full agent quickstart, language/module/stdlib reference, architecture, honest soundness boundaries, and release ledger.

- Integration: direct to `main`.
- Run all Cargo commands through `cargo gc` (`cargo gc build`, `cargo gc test`, `cargo gc clippy --all-targets -- -D warnings`).
- Record consequential architecture decisions in `docs/rfds/RFD####-title.md`; keep crates thin and validation evidence executable.
