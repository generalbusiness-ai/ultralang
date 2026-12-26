# RFD 0066 · Install Ultra and discover packages

## Decision

Give a first-time user a working installation, a short path from help to a first build and a searchable package directory. The CLI, directory generator and public catalog share the [manifest parser](../../lib/pkg/manifest.ultra). The directory is a view of the ecosystem. Package resolution continues to use the mechanisms in [RFD 0039](RFD0039-remote-packages.md).

## Installation

The v0.89 distribution includes its library and lacks a setup command. Both installers check archive integrity, recognize bundled libraries and print activation instructions. The activation file makes the selected binaries and library available in the calling shell. Existing shell profiles are left alone. Windows prefers the complete archive because the v0.89 ZIP contains only the compiler.

A compiler-only release with setup support follows the pinned-library path. Explicit inputs take precedence. Missing inputs should fail before tools are replaced. A failed setup should identify the installed binary to use for a retry. Quiet output retains the result and required actions.

## Command output

A command has one help page shared by `ultra help COMMAND`, `ultra COMMAND --help` and `ultra COMMAND -h`. The top level groups commands by task. A bad argument should identify the command and suggest its help page. A later filename must never hide an earlier invalid argument to `check`.

This revises the ordinary check report in [RFD 0013](RFD0013-native-cli-contract.md). A successful check names its input. Model checks include the explored state count and whether exploration was exhaustive. Use `--summary` for the existing structured summary. Successful builds report the target and artifact on stderr. Use `-q` or `--quiet` to omit the build receipt. Program streams, machine-readable output and binary data stay separate from help and progress.

## Directory

[Packages](../../sites/ultra.leostera.dev/src/packages_gen.ultra) reads the pinned toolchain version, immediate workspace manifests under `lib/` and `pkg/`, and the import paths in the source tree. The generated pages include local packages without a network request. The source tree may be newer than the current release. Workspace entries link to source and explain how to use them from the checkout.

The optional `description` in `ultra.json` is a string of at most 320 bytes without ASCII control characters. An omitted or empty description writes no new field. Existing clients with strict parsers may reject a new field, so package authors targeting older readers should omit it.

The browser fetches `GET /pkg/catalog` to discover additional packages, passing the opaque `next` value in `X-Ultra-Cursor` until it receives null. Empty intermediate pages are valid. A partial or failed fetch leaves the local directory intact, with a retry. The picker prefers stable versions and displays the install command for the chosen tag. A query, active view and package selection can be shared through the URL.

The [read-only Worker](../../sites/ultra-pkg-proxy/src/catalog.mjs) serves only the catalog endpoint. It reads public discovery entries, applies package and version exclusions, checks the manifest and exposes selected fields. It performs no origin fetch or publication. The ingestion timestamp is not the release date. Legacy entries for repositories without a manifest have no provenance flag. Their exact synthetic placeholder is omitted, which also omits authored manifests with identical bytes. Future ingest can resolve this ambiguity by storing provenance explicitly.

## Verification

Run the native manifest, help and catalog tests, the installer tests in the clean-prefix packaging proof and the Worker tests in CI. Serve the generated site on loopback and run `node tools/web-e2e/packages.mjs --origin http://127.0.0.1:8000` with Playwright and Chrome available. The browser test covers pagination, release selection, deep links, keyboard controls, copy, small screens and retry.
