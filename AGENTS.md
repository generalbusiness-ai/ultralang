# UltraLang agent instructions

Read [`.agents/AGENTS.md`](.agents/AGENTS.md) and run native `ultra spec`.

- Integration: direct to `main`; use isolated clean checkouts for integration.
- The toolchain is pure Ultra: `tools/ultraboot/`, `examples/ultrac/`,
  `examples/ultra/`, and `lib/`. Do not reintroduce a retired backend or wrapper.
- Authenticate the unchanged host-specific `bootstrap/seed.json` S0 before use.
  No alternate compiler, seed mutation, or unsandboxed fallback.
- Run the full three-host primary CI contract from `tools/ultraboot/ci/README.md`.
  Release evidence must describe the exact committed, clean HEAD.
- Preserve negative fixtures; do not run the entire `tests/` tree as positives.
- Record consequential decisions in numbered `docs/rfds/RFD####-title.md`.
