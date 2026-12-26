#!/usr/bin/env node
/**
 * UltraLang "Flags Over Env" Policy Guard (zero-dependency, fail-closed)
 *
 * Enforces the durable "flags over env" directive across user-facing surfaces:
 *   - `lib/cli/**\/*.ultra` (native `ultra` CLI)
 *   - `sites/ultra.leostera.dev/install.sh` (POSIX installer)
 *   - `sites/ultra.leostera.dev/install.ps1` (Windows PowerShell installer)
 *   - `tools/**` entry scripts (`tools/ci/*`, `tools/release/*`, `tools/visual-diff/*`,
 *     `tools/web-e2e/*`, `tools/ultraboot/*.sh`, `tools/ultraboot/ci/*.sh`,
 *     `tools/ultraboot/*.ultra`)
 *
 * Policy:
 *   1. Standard OS/CI environment variables (`PATH`, `HOME`, `TMPDIR`, `CI`, etc.)
 *      are exempt.
 *   2. Every UltraLang / tool-specific environment variable read MUST be listed
 *      in `ALLOWLIST` with a documented CLI flag equivalent (`flag`) OR be a
 *      tracked pre-existing gap (`status: "gap"`, `plannedFlag`, `owner`).
 *   3. Any new or undocumented env-var read FAILS CLOSED (exit 1).
 *   4. With `--strict-no-gaps`, any remaining `status: "gap"` entry also fails.
 *
 * Usage:
 *   node tools/ci/check-env-flags.mjs [--root <repo>] [--summary-md <file>] \
 *     [--strict-no-gaps] [--self-test]
 */

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ROOT = path.resolve(HERE, "../..");

// Standard OS / shell / CI-platform variables (never user-facing UltraLang knobs).
const STANDARD_OS_ENV = new Set([
  "CI",
  "DISPLAY",
  "GITHUB_ACTIONS",
  "GITHUB_ENV",
  "GITHUB_RUN_ATTEMPT",
  "GITHUB_RUN_ID",
  "GITHUB_SHA",
  "GITHUB_STEP_SUMMARY",
  "GITHUB_WORKSPACE",
  "GTK_THEME",
  "HOME",
  "LANG",
  "LC_ALL",
  "NO_PROXY",
  "OS",
  "PATH",
  "PWD",
  "RUNNER_OS",
  "RUNNER_TEMP",
  "SHELL",
  "TEMP",
  "TERM",
  "TMP",
  "TMPDIR",
  "TZ",
  "USER",
  "WAYLAND_DISPLAY",
  "WINDIR",
  "XDG_CACHE_HOME",
  "XDG_CONFIG_HOME",
  "XDG_SESSION_TYPE",
  "http_proxy",
  "https_proxy",
]);

/**
 * Exact allowlist of every permitted non-OS env-var read across scanned user-facing
 * surfaces. Every entry MUST declare either:
 *   - `{ file, name, status: "ok", flag: "<implemented CLI flag>" }`, OR
 *   - `{ file, name, status: "gap", plannedFlag: "<flag to add>", owner: "<agent>", note: "..." }`
 *
 * Adding a new env knob anywhere in `lib/cli/**`, `install.sh`, `install.ps1`, or
 * `tools/**` entry scripts without a documented CLI flag equivalent FAILS CI.
 */
export const ALLOWLIST = [
  // --- lib/cli/** (native `ultra` CLI) ---
  {
    file: "lib/cli/native.ultra",
    name: "ULTRA_VERIFY_OPT",
    status: "ok",
    flag: "--verify-opt",
    note: "CI/env fallback for `ultra check|test|run|build --verify-opt`",
  },
  {
    file: "lib/cli/process.ultra",
    name: "ULTRA_TEST_BIN_DIR",
    status: "ok",
    flag: "--temp-dir <dir>",
    note: "Silent back-compat env fallback for `--temp-dir <dir>` on `ultra run|test|ui watch`",
  },

  // --- sites/ultra.leostera.dev/install.sh (POSIX installer) ---
  {
    file: "sites/ultra.leostera.dev/install.sh",
    name: "ULTRA_LIB_PATH",
    status: "ok",
    flag: "--no-std",
    note: "Only legacy bundle activation preserves a preconfigured search path. --no-std skips it.",
  },
  {
    file: "sites/ultra.leostera.dev/install.sh",
    name: "ULTRA_REPO",
    status: "ok",
    flag: "--repo <owner/name>",
    note: "Silent back-compat env fallback for --repo",
  },
  {
    file: "sites/ultra.leostera.dev/install.sh",
    name: "ULTRA_VERSION",
    status: "ok",
    flag: "--version <vMAJOR.MINOR|latest>",
    note: "Silent back-compat env fallback for --version",
  },
  {
    file: "sites/ultra.leostera.dev/install.sh",
    name: "ULTRA_INSTALL_DIR",
    status: "ok",
    flag: "--install-dir <dir> / --prefix <dir>",
    note: "Silent back-compat env fallback for --install-dir / --prefix",
  },
  {
    file: "sites/ultra.leostera.dev/install.sh",
    name: "ULTRA_ARCHIVE",
    status: "ok",
    flag: "--archive <path>",
    note: "Silent back-compat env fallback for --archive",
  },
  {
    file: "sites/ultra.leostera.dev/install.sh",
    name: "ULTRA_SHA256SUMS",
    status: "ok",
    flag: "--sha256sums <path>",
    note: "Silent back-compat env fallback for --sha256sums",
  },
  {
    file: "sites/ultra.leostera.dev/install.sh",
    name: "ULTRA_LIBC",
    status: "ok",
    flag: "--libc <glibc|musl>",
    note: "Silent back-compat env fallback for --libc",
  },

  // --- sites/ultra.leostera.dev/install.ps1 (Windows PowerShell installer) ---
  {
    file: "sites/ultra.leostera.dev/install.ps1",
    name: "ULTRA_LIB_PATH",
    status: "ok",
    flag: "-NoStd",
    note: "Only legacy bundle activation preserves a preconfigured search path. -NoStd skips it.",
  },
  {
    file: "sites/ultra.leostera.dev/install.ps1",
    name: "ULTRA_REPO",
    status: "ok",
    flag: "-Repo <owner/name>",
    note: "Silent back-compat env fallback for -Repo",
  },
  {
    file: "sites/ultra.leostera.dev/install.ps1",
    name: "ULTRA_VERSION",
    status: "ok",
    flag: "-Version <vMAJOR.MINOR|latest>",
    note: "Silent back-compat env fallback for -Version",
  },
  {
    file: "sites/ultra.leostera.dev/install.ps1",
    name: "ULTRA_INSTALL_DIR",
    status: "ok",
    flag: "-InstallDir <dir> / -Prefix <dir>",
    note: "Silent back-compat env fallback for -InstallDir / -Prefix",
  },
  {
    file: "sites/ultra.leostera.dev/install.ps1",
    name: "ULTRA_ARCHIVE",
    status: "ok",
    flag: "-Archive <path>",
    note: "Silent back-compat env fallback for -Archive",
  },
  {
    file: "sites/ultra.leostera.dev/install.ps1",
    name: "ULTRA_NO_MODIFY_PATH",
    status: "ok",
    flag: "-NoModifyPath",
    note: "Silent back-compat env fallback for -NoModifyPath",
  },

  // --- tools/** entry scripts ---
  {
    file: "tools/ci/check-examples.mjs",
    name: "ULTRA_ULTRAC",
    status: "ok",
    flag: "--ultrac <path>",
    note: "Env fallback for `--ultrac <path>`",
  },
  {
    file: "tools/release/cut.sh",
    name: "ULTRAC_BIN",
    status: "ok",
    flag: "--ultrac <bin>",
    note: "Env fallback for `--ultrac <bin>`",
  },
  {
    file: "tools/release/cut.sh",
    name: "ULTRA_BIN",
    status: "ok",
    flag: "--ultra <bin>",
    note: "Env fallback for `--ultra <bin>`",
  },
  {
    file: "tools/visual-diff/render-all.sh",
    name: "ULTRAC",
    status: "ok",
    flag: "--ultrac <path>",
    note: "Env fallback for `--ultrac <path>`",
  },
  {
    file: "tools/web-e2e/run-chrome.mjs",
    name: "CHROME_BIN",
    status: "ok",
    flag: "--chrome <path>",
    note: "Env fallback for `--chrome <path>`",
  },
];

function parseArgs(argv) {
  const opts = {
    root: DEFAULT_ROOT,
    summaryMd: null,
    strictNoGaps: false,
    selfTest: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--root" && i + 1 < argv.length) opts.root = path.resolve(argv[++i]);
    else if (a === "--summary-md" && i + 1 < argv.length) opts.summaryMd = path.resolve(argv[++i]);
    else if (a === "--strict-no-gaps") opts.strictNoGaps = true;
    else if (a === "--self-test") opts.selfTest = true;
    else if (a === "-h" || a === "--help") {
      console.log(
        "Usage: node tools/ci/check-env-flags.mjs [--root <dir>] [--summary-md <file>] [--strict-no-gaps] [--self-test]"
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${a}`);
    }
  }
  return opts;
}

function listFiles(dir, relPrefix, predicate, recursive = true) {
  const out = [];
  if (!fs.existsSync(dir)) return out;
  for (const ent of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const rel = relPrefix ? `${relPrefix}/${ent.name}` : ent.name;
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) {
      if (recursive) out.push(...listFiles(full, rel, predicate, recursive));
    } else if (predicate(rel, ent.name)) {
      out.push({ rel, full });
    }
  }
  return out;
}

function discoverTargets(rootDir) {
  const targets = [];

  // 1. lib/cli/**/*.ultra
  for (const f of listFiles(path.join(rootDir, "lib/cli"), "lib/cli", (_r, n) => n.endsWith(".ultra"), true)) {
    targets.push({ ...f, kind: "ultra" });
  }

  // 2. installers
  for (const [rel, kind] of [
    ["sites/ultra.leostera.dev/install.sh", "sh"],
    ["sites/ultra.leostera.dev/install.ps1", "ps1"],
  ]) {
    const full = path.join(rootDir, rel);
    if (fs.existsSync(full)) targets.push({ rel, full, kind });
  }

  // 3. tools/** entry scripts (non-test)
  const toolGroups = [
    ["tools/ci", true],
    ["tools/release", true],
    ["tools/visual-diff", true],
    ["tools/web-e2e", true],
    ["tools/ultraboot", false],
    ["tools/ultraboot/ci", false],
  ];
  for (const [sub, rec] of toolGroups) {
    const files = listFiles(
      path.join(rootDir, sub),
      sub,
      (rel, name) => {
        if (rel === "tools/ci/check-env-flags.mjs") return false; // skip self allowlist/scanner strings
        return name.endsWith(".sh") || name.endsWith(".mjs") || name.endsWith(".ts") || name.endsWith(".ultra");
      },
      rec
    );
    for (const f of files) {
      const kind = f.rel.endsWith(".ultra") ? "ultra" : f.rel.endsWith(".sh") ? "sh" : "js";
      targets.push({ ...f, kind });
    }
  }

  return targets;
}

function scanUltraEnv(rel, text) {
  const hits = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const trimmed = line.trim();
    if (trimmed.startsWith("//") || trimmed.startsWith("#")) continue;
    // Skip prose help/spec output lines (`io_write 1 "..."`)
    if (/^\s*io_write\b/.test(line)) continue;
    for (const m of line.matchAll(/\benv_get\s+"([A-Za-z_][A-Za-z0-9_]*)"/g)) {
      hits.push({ file: rel, line: i + 1, name: m[1] });
    }
  }
  return hits;
}

function scanJsEnv(rel, text) {
  const hits = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const trimmed = line.trim();
    if (trimmed.startsWith("//") || trimmed.startsWith("*")) continue;
    for (const m of line.matchAll(/\b(?:process|Bun)\.env\.([A-Za-z_][A-Za-z0-9_]*)\b/g)) {
      hits.push({ file: rel, line: i + 1, name: m[1] });
    }
    for (const m of line.matchAll(/\b(?:process|Bun)\.env\[['"]([A-Za-z_][A-Za-z0-9_]*)['"]\]/g)) {
      hits.push({ file: rel, line: i + 1, name: m[1] });
    }
  }
  return hits;
}

function scanPs1Env(rel, text) {
  const hits = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const trimmed = line.trim();
    if (trimmed.startsWith("#")) continue;
    for (const m of line.matchAll(/\$env:([A-Za-z_][A-Za-z0-9_]*)\b/g)) {
      if (m[1].toLowerCase() === "path") continue;
      hits.push({ file: rel, line: i + 1, name: m[1] });
    }
    for (const m of line.matchAll(/GetEnvironmentVariable\(\s*["']([A-Za-z_][A-Za-z0-9_]*)["']/g)) {
      if (m[1].toLowerCase() === "path") continue;
      hits.push({ file: rel, line: i + 1, name: m[1] });
    }
  }
  return hits;
}

function scanShEnv(rel, text) {
  const hits = [];
  const lines = text.split(/\r?\n/);
  const assignedLocally = new Set();

  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    const trimmed = raw.trim();
    if (trimmed.startsWith("#")) continue;

    // Strip trailing shell comments outside quotes (best-effort)
    const code = raw.replace(/\s+#[^'"]*$/, "");

    // Capture `VAR=...` RHS first so `VAR="${VAR:-default}"` still detects reading `VAR` from env
    const assignMatch = /^\s*(?:local\s+|export\s+)?([A-Z][A-Z0-9_]*)=(.*)$/.exec(code);
    const scanExpr = assignMatch ? assignMatch[2] : code;

    // Detect `${VAR:-...}`, `${VAR-...}`, `${VAR:+...}`, `${VAR:=...}`, `${VAR?...}`
    for (const m of scanExpr.matchAll(/\$\{([A-Z][A-Z0-9_]*)[:?+-]/g)) {
      const name = m[1];
      if (!assignedLocally.has(name) || name.startsWith("ULTRA")) {
        hits.push({ file: rel, line: i + 1, name });
      }
    }

    // Also catch direct `$ULTRA_*` / `$ULTRAC_*` references (including escaped `\$` in generated wrappers)
    // when the variable was NOT previously initialized locally.
    for (const m of scanExpr.matchAll(/\\?\$\{?(ULTRAC?_[A-Z0-9_]+)\b/g)) {
      if (!assignedLocally.has(m[1])) {
        hits.push({ file: rel, line: i + 1, name: m[1] });
      }
    }

    if (assignMatch) {
      assignedLocally.add(assignMatch[1]);
    }
  }
  return hits;
}

export function checkEnvFlags(rootDir, { strictNoGaps = false } = {}) {
  const offenders = [];

  // 1. Validate allowlist integrity (every entry must document a flag or tracked gap)
  const allowByKey = new Map();
  for (const entry of ALLOWLIST) {
    const key = `${entry.file}::${entry.name}`;
    if (allowByKey.has(key)) {
      offenders.push(`duplicate allowlist entry: ${entry.file} ${entry.name}`);
      continue;
    }
    if (entry.status === "ok") {
      if (!entry.flag || !entry.flag.trim()) {
        offenders.push(`allowlist entry missing documented flag: ${entry.file} ${entry.name}`);
      }
    } else if (entry.status === "gap") {
      if (!entry.plannedFlag || !entry.owner) {
        offenders.push(`allowlist gap entry missing plannedFlag/owner: ${entry.file} ${entry.name}`);
      }
    } else {
      offenders.push(`invalid allowlist status '${entry.status}' for ${entry.file} ${entry.name}`);
    }
    allowByKey.set(key, entry);
  }

  // 2. Scan all user-facing surfaces
  const targets = discoverTargets(rootDir);
  if (targets.length === 0) {
    offenders.push(`no user-facing targets discovered under ${rootDir}`);
  }

  const seenByKey = new Map(); // key -> { file, name, lines: number[] }
  for (const t of targets) {
    const text = fs.readFileSync(t.full, "utf8");
    let rawHits = [];
    if (t.kind === "ultra") rawHits = scanUltraEnv(t.rel, text);
    else if (t.kind === "js") rawHits = scanJsEnv(t.rel, text);
    else if (t.kind === "ps1") rawHits = scanPs1Env(t.rel, text);
    else if (t.kind === "sh") rawHits = scanShEnv(t.rel, text);

    for (const h of rawHits) {
      if (STANDARD_OS_ENV.has(h.name)) continue;
      const key = `${h.file}::${h.name}`;
      if (!seenByKey.has(key)) {
        seenByKey.set(key, { file: h.file, name: h.name, lines: [] });
      }
      const rec = seenByKey.get(key);
      if (!rec.lines.includes(h.line)) rec.lines.push(h.line);
    }
  }

  // 3. Enforce allowlist
  const inventory = [];
  let okCount = 0;
  let gapCount = 0;

  for (const [key, rec] of [...seenByKey.entries()].sort((a, b) => a[0].localeCompare(b[0]))) {
    const allow = allowByKey.get(key);
    if (!allow) {
      offenders.push(
        `undocumented env knob '${rec.name}' in ${rec.file}:${rec.lines.join(",")} (prefer a CLI flag; if an env fallback is strictly needed, add a CLI flag and allowlist it in tools/ci/check-env-flags.mjs)`
      );
      inventory.push({ ...rec, status: "UNALLOWLISTED", flag: "-", owner: "-" });
      continue;
    }
    if (allow.status === "ok") {
      okCount++;
      inventory.push({ ...rec, status: "ok", flag: allow.flag, owner: "-" });
    } else {
      gapCount++;
      inventory.push({ ...rec, status: "gap", flag: allow.plannedFlag, owner: allow.owner });
      if (strictNoGaps) {
        offenders.push(
          `env knob '${rec.name}' in ${rec.file}:${rec.lines.join(",")} lacks CLI flag '${allow.plannedFlag}' (owner: ${allow.owner})`
        );
      }
    }
  }

  const staleAllow = [];
  for (const [key, allow] of allowByKey.entries()) {
    if (!seenByKey.has(key) && fs.existsSync(path.join(rootDir, allow.file))) {
      staleAllow.push(`${allow.file}::${allow.name}`);
    }
  }

  return {
    ok: offenders.length === 0,
    targetsScanned: targets.length,
    totalEnvReads: seenByKey.size,
    okCount,
    gapCount,
    offenders,
    staleAllow,
    inventory,
  };
}

function runSelfTest() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "ultra-env-flags-selftest-"));
  try {
    const mk = (rel, body) => {
      const full = path.join(tmp, rel);
      fs.mkdirSync(path.dirname(full), { recursive: true });
      fs.writeFileSync(full, body, "utf8");
    };

    // 1. Clean allowlisted + OS vars -> PASS
    mk("lib/cli/native.ultra", 'fn f ()\n  a = env_get "ULTRA_VERIFY_OPT"\n  b = env_get "CI"\nend\n');
    mk("sites/ultra.leostera.dev/install.sh", 'REPO="${ULTRA_REPO:-leostera/ultralang}"\nTMP="${TMPDIR:-/tmp}"\n');
    mk("sites/ultra.leostera.dev/install.ps1", '$Repo = if ($env:ULTRA_REPO) { $env:ULTRA_REPO } else { "x" }\n');
    mk("tools/ci/check-examples.mjs", 'const u = process.env.ULTRA_ULTRAC || "./ultrac";\n');

    const clean = checkEnvFlags(tmp);
    if (!clean.ok) {
      throw new Error(`self-test case 1 (clean) failed: ${clean.offenders.join("; ")}`);
    }

    // 2. --strict-no-gaps on clean allowlist -> PASS, and on synthetic gap -> FAIL
    mk("lib/cli/process.ultra", 'fn p ()\n  x = env_get "ULTRA_TEST_BIN_DIR"\nend\n');
    const strictOk = checkEnvFlags(tmp, { strictNoGaps: true });
    if (!strictOk.ok) {
      throw new Error(`self-test case 2a (--strict-no-gaps clean) failed: ${strictOk.offenders.join("; ")}`);
    }
    ALLOWLIST.push({
      file: "lib/cli/_synthetic_gap.ultra",
      name: "ULTRA_SYNTHETIC_GAP",
      status: "gap",
      plannedFlag: "--synthetic-gap",
      owner: "self-test",
    });
    mk("lib/cli/_synthetic_gap.ultra", 'fn sg ()\n  x = env_get "ULTRA_SYNTHETIC_GAP"\nend\n');
    const strictFail = checkEnvFlags(tmp, { strictNoGaps: true });
    ALLOWLIST.pop();
    fs.unlinkSync(path.join(tmp, "lib/cli/_synthetic_gap.ultra"));
    fs.unlinkSync(path.join(tmp, "lib/cli/process.ultra"));
    if (strictFail.ok) {
      throw new Error("self-test case 2b (--strict-no-gaps) did not reject synthetic gap entry");
    }

    // 3. New undocumented ULTRA_* knob in lib/cli/ -> FAIL
    mk("lib/cli/bad.ultra", 'fn g ()\n  x = env_get "ULTRA_SECRET_MODE"\nend\n');
    const rCli = checkEnvFlags(tmp);
    if (rCli.ok || !rCli.offenders.some((e) => e.includes("ULTRA_SECRET_MODE"))) {
      throw new Error("self-test case 3 (lib/cli/ undocumented env) did not fail");
    }
    fs.unlinkSync(path.join(tmp, "lib/cli/bad.ultra"));

    // 4. New undocumented env in install.sh -> FAIL
    mk("sites/ultra.leostera.dev/install.sh", 'FOO="${ULTRA_NEW_MAGIC:-1}"\n');
    const rSh = checkEnvFlags(tmp);
    if (rSh.ok || !rSh.offenders.some((e) => e.includes("ULTRA_NEW_MAGIC"))) {
      throw new Error("self-test case 4 (install.sh undocumented env) did not fail");
    }
    mk("sites/ultra.leostera.dev/install.sh", 'REPO="${ULTRA_REPO:-leostera/ultralang}"\n');

    // 5. New undocumented env in install.ps1 -> FAIL
    mk("sites/ultra.leostera.dev/install.ps1", '$X = $env:ULTRA_PS_MAGIC\n');
    const rPs = checkEnvFlags(tmp);
    if (rPs.ok || !rPs.offenders.some((e) => e.includes("ULTRA_PS_MAGIC"))) {
      throw new Error("self-test case 5 (install.ps1 undocumented env) did not fail");
    }
    mk("sites/ultra.leostera.dev/install.ps1", '$Repo = if ($env:ULTRA_REPO) { $env:ULTRA_REPO } else { "x" }\n');

    // 6. New undocumented env in tools/** -> FAIL
    mk("tools/ci/new-script.mjs", 'const x = process.env.ULTRA_NEW_TOOL_FLAG;\n');
    const rTool = checkEnvFlags(tmp);
    if (rTool.ok || !rTool.offenders.some((e) => e.includes("ULTRA_NEW_TOOL_FLAG"))) {
      throw new Error("self-test case 6 (tools/** undocumented env) did not fail");
    }

    console.log("env-flags-guard self-test PASS (6/6 cases verified)");
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

function writeSummaryMd(summaryFile, res) {
  const lines = [
    "### Flags-Over-Env Policy Guard",
    "",
    `- Status: **${res.ok ? "PASS" : "FAIL"}**`,
    `- Files scanned: **${res.targetsScanned}**`,
    `- Non-OS env reads: **${res.totalEnvReads}** (flag-backed: **${res.okCount}**, tracked gaps: **${res.gapCount}**, undocumented offenders: **${res.offenders.length}**)`,
    "",
    "| Surface | Env Var | Status | Flag / Planned Flag | Owner |",
    "|---|---|---|---|---|",
  ];
  for (const row of res.inventory) {
    lines.push(
      `| \`${row.file}:${row.lines.join(",")}\` | \`${row.name}\` | ${row.status} | \`${row.flag}\` | ${row.owner} |`
    );
  }
  lines.push("");
  fs.appendFileSync(summaryFile, lines.join("\n") + "\n", "utf8");
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.selfTest) {
    runSelfTest();
    return;
  }
  const res = checkEnvFlags(opts.root, { strictNoGaps: opts.strictNoGaps });
  if (opts.summaryMd) {
    writeSummaryMd(opts.summaryMd, res);
  }
  if (!res.ok) {
    console.error(
      `env-flags-guard FAIL: ${res.offenders.length} offender(s) across ${res.targetsScanned} files (flag-backed=${res.okCount}, tracked-gaps=${res.gapCount})`
    );
    for (const o of res.offenders) console.error(`  - ${o}`);
    process.exit(1);
  }
  console.log(
    `env-flags-guard PASS: ${res.targetsScanned} files scanned, ${res.totalEnvReads} non-OS env reads (flag-backed=${res.okCount}, tracked-gaps=${res.gapCount}, undocumented=0)`
  );
  if (res.staleAllow.length > 0) {
    console.log(`  info: ${res.staleAllow.length} resolved allowlist entry(s) can be pruned: ${res.staleAllow.join(", ")}`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
