#!/usr/bin/env node
// Build Output Specification v1 emitter for `sites/ultra-pkg-proxy/`.
// Supports:
//   --engine ultra (default): compiles `src/ultra/worker_core.ultra` with
//       `ultrac build --native --target wasm --strip --deny-legacy-ptrs` (zero imports),
//       emits Build Output v1 via `src/ultra/emit_bundle.ultra` (`use cf/bundle`),
//       and copies `src/worker_ultra.mjs` as the thin async I/O bridge.
//   --engine js (fallback): bundles the zero-dependency 5-module ESM JS worker.
//
// Usage:
//   node sites/ultra-pkg-proxy/build.mjs [--mode production|staging|catalog] [--engine ultra|js] [--ultrac <path>] [--lib-dir <dir>]

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const SRC_DIR = path.join(__dirname, "src");
const OUT_ROOT = path.join(__dirname, ".cloudflare/output");
const OUT_V0 = path.join(OUT_ROOT, "v0");
const OUT_V1 = path.join(OUT_ROOT, "v1");
const WORKER_DIR = path.join(OUT_V1, "workers/default");
const BUNDLE_DIR = path.join(WORKER_DIR, "bundle");

const args = process.argv.slice(2);
let mode = "production";
let engine = "ultra";
let ultracBin = "ultrac";
let libDir = path.join(REPO_ROOT, "lib");

for (let i = 0; i < args.length; i++) {
  if (args[i] === "--mode" && args[i + 1]) {
    mode = args[++i];
  } else if (args[i] === "--engine" && args[i + 1]) {
    engine = args[++i];
  } else if (args[i] === "--ultrac" && args[i + 1]) {
    ultracBin = args[++i];
  } else if (args[i] === "--lib-dir" && args[i + 1]) {
    libDir = args[++i];
  } else if (args[i] === "--help" || args[i] === "-h") {
    console.log("Usage: node build.mjs [--mode production|staging|catalog] [--engine ultra|js] [--ultrac <path>] [--lib-dir <dir>]");
    process.exit(0);
  } else {
    console.error(`build.mjs: unknown argument '${args[i]}'`);
    process.exit(2);
  }
}

const isCatalog = mode === "catalog";
if (mode !== "production" && mode !== "staging" && !isCatalog) {
  console.error(`build.mjs: invalid --mode '${mode}' (expected production, staging or catalog)`);
  process.exit(2);
}
if (engine !== "ultra" && engine !== "js") {
  console.error(`build.mjs: invalid --engine '${engine}' (expected ultra or js)`);
  process.exit(2);
}

if (isCatalog && engine !== "ultra") {
  console.error("The isolated catalog requires --engine ultra.");
  process.exit(2);
}
const isStaging = mode === "staging";
fs.rmSync(OUT_V0, { recursive: true, force: true });
fs.rmSync(OUT_V1, { recursive: true, force: true });
fs.mkdirSync(BUNDLE_DIR, { recursive: true });

const WASM_EXPORTS = isCatalog ? "catalog_input,catalog_run,catalog_size" : [
  "wasm_in_ptr",
  "wasm_meta",
  "wasm_parse_route",
  "wasm_validate_origin",
  "wasm_compare_versions",
  "wasm_is_valid_version",
  "wasm_sha256_hex",
  "wasm_resolve_list_url",
  "wasm_ingest_start",
  "wasm_ingest_resume",
].join(",");

if (engine === "ultra") {
  const wasmName = isCatalog ? "catalog.wasm" : "proxy_core.wasm";
  const wasmOut = path.join(BUNDLE_DIR, wasmName);
  execFileSync(
    ultracBin,
    [
      "build",
      "--native",
      "--target",
      "wasm",
      "--strip",
      "--wasm-exports",
      WASM_EXPORTS,
      "--deny-legacy-ptrs",
      path.join(SRC_DIR, isCatalog ? "ultra/catalog.ultra" : "ultra/worker_core.ultra"),
      "--lib-dir",
      libDir,
      "-o",
      wasmOut,
    ],
    { stdio: "inherit" },
  );

  // Validate zero-import Wasm module
  const wasmBytes = fs.readFileSync(wasmOut);
  if (!WebAssembly.validate(wasmBytes)) {
    throw new Error(wasmName + " failed WebAssembly.validate");
  }
  const imps = WebAssembly.Module.imports(new WebAssembly.Module(wasmBytes));
  if (imps.length !== 0) {
    throw new Error(`${wasmName} must have zero host imports (found ${imps.length})`);
  }

  // Emit v1/config.json & worker.config.json via pure-Ultra `emit_bundle.ultra` (`use cf/bundle`)
  const tmpBin = path.join(os.tmpdir(), `ultra_pkg_emit_bundle_${process.pid}_${Date.now()}`);
  try {
    execFileSync(
      ultracBin,
      [
        "build",
        "--native",
        "--deny-legacy-ptrs",
        path.join(SRC_DIR, "ultra/emit_bundle.ultra"),
        "--lib-dir",
        libDir,
        "-o",
        tmpBin,
      ],
      { stdio: "inherit" },
    );
    const emit = ["--mode", mode, "--out", OUT_ROOT];
    if (process.env.RUN_NATIVE) emit.unshift(tmpBin);
    execFileSync(process.env.RUN_NATIVE || tmpBin, emit, { stdio: "inherit" });
  } finally {
    fs.rmSync(tmpBin, { force: true });
  }

  // Copy thin async Workers I/O shim (strip blank lines, leading indent, comments)
  const shimSrc = path.join(SRC_DIR, isCatalog ? "catalog.mjs" : "worker_ultra.mjs");
  const shimDst = path.join(BUNDLE_DIR, "index.mjs");
  const compactShim = fs
    .readFileSync(shimSrc, "utf8")
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l.length > 0 && !l.startsWith("//"))
    .join("\n") + "\n";
  fs.writeFileSync(shimDst, compactShim, "utf8");

  const shimSize = fs.statSync(shimDst).size;
  const totalBytes = wasmBytes.byteLength + shimSize;
  console.log(
    `Built ${isCatalog ? "ultra-pkg-catalog" : "ultra-pkg-proxy"} (${mode}, engine=ultra) -> .cloudflare/output/v1 (${wasmName}=${wasmBytes.byteLength} B + index.mjs=${shimSize} B, total=${totalBytes} B)`,
  );
} else {
  const MODULES = ["index.mjs", "encoding.mjs", "ssrf.mjs", "archive.mjs", "origin.mjs"];
  let totalBytes = 0;
  for (const mod of MODULES) {
    const src = path.join(SRC_DIR, mod);
    const dst = path.join(BUNDLE_DIR, mod);
    fs.copyFileSync(src, dst);
    totalBytes += fs.statSync(dst).size;
  }

  const rootConfig = {
    producer: { name: "ultralang-pkg-proxy", version: "0.90" },
    settings: { accountId: "0f436d2aabf1f872be90b8dd9d5715e6" },
    buildContext: { isPreview: false, mode },
  };

  const workerConfig = {
    name: isStaging ? "ultra-pkg-proxy-staging" : "ultra-pkg-proxy",
    compatibilityDate: "2026-04-01",
    workersDev: false,
    previewUrls: false,
    observability: { enabled: true },
    triggers: [
      {
        type: "fetch",
        pattern: isStaging ? "ultra.leostera.dev/pkg/_staging/*" : "ultra.leostera.dev/pkg/*",
        zone: "leostera.dev",
      },
    ],
    env: {
      PKG_CACHE: { type: "r2", name: "ultra-pkg-cache" },
      DENYLIST: { type: "kv", id: "e193d3b5a9cb4171a96e4f64c9ccaf2b" },
      RATE_LIMIT: { type: "kv", id: "8d2745829acc4a248df8dfe06517db7a" },
      PROXY_MODE: { type: "text", value: mode },
    },
    manifest: {
      type: "complete",
      mainModule: "index.mjs",
      modules: Object.fromEntries(MODULES.map((m) => [m, { type: "esm" }])),
    },
  };

  fs.writeFileSync(path.join(OUT_V1, "config.json"), JSON.stringify(rootConfig, null, 2) + "\n");
  fs.writeFileSync(path.join(WORKER_DIR, "worker.config.json"), JSON.stringify(workerConfig, null, 2) + "\n");

  console.log(
    `Built ultra-pkg-proxy (${mode}, engine=js) -> .cloudflare/output/v1 (${MODULES.length} ESM modules, ${totalBytes} B)`,
  );
}

// cf 1.0.0-beta.32 reads the v0 root and expects accountId at the top
// level. Generate both layouts from the same completed worker on every
// build so changing modes cannot leave a different deployment in v0.
const { settings, buildContext } = JSON.parse(fs.readFileSync(path.join(OUT_V1, "config.json"), "utf8"));
fs.cpSync(path.join(OUT_V1, "workers"), path.join(OUT_V0, "workers"), { recursive: true });
fs.writeFileSync(
  path.join(OUT_V0, "config.json"),
  JSON.stringify({ accountId: settings.accountId, buildContext }, null, 2) + "\n",
);
