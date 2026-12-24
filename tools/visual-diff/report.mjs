#!/usr/bin/env node
// Pure-Node (zero dependencies) Self-Contained HTML + JSON Visual Diff Report Generator
// Usage:
//   node tools/visual-diff/report.mjs --ref-dir docs/screenshots/reference --actual-dir <dir> --out-dir <dir> [--tol 0]

import fs from "node:fs";
import path from "node:path";
import { readPng, compareImages } from "./diff.mjs";

const args = process.argv.slice(2);
if (args.length === 0 || args.includes("-h") || args.includes("--help")) {
  console.log(`Usage:
  node tools/visual-diff/report.mjs --ref-dir <dir> --actual-dir <dir> --out-dir <dir> [--tol 0] [--max-diff-pct 0]`);
  process.exit(0);
}

let refDir = "", actualDir = "", outDir = "", tol = 0, maxDiffPct = 0;
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (a === "--ref-dir") refDir = args[++i];
  else if (a === "--actual-dir") actualDir = args[++i];
  else if (a === "--out-dir") outDir = args[++i];
  else if (a === "--tol") tol = Number(args[++i]);
  else if (a === "--max-diff-pct") maxDiffPct = Number(args[++i]);
}
if (!refDir || !actualDir || !outDir) {
  console.error("Missing required flags: --ref-dir, --actual-dir, --out-dir");
  process.exit(2);
}

const manifestPath = path.join(refDir, "reference.json");
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
fs.mkdirSync(outDir, { recursive: true });
const heatDir = path.join(outDir, "heatmaps");
fs.mkdirSync(heatDir, { recursive: true });

const toDataUri = (filePath) => {
  if (!filePath || !fs.existsSync(filePath)) return "";
  return "data:image/png;base64," + fs.readFileSync(filePath).toString("base64");
};

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

const results = [];
let passedCount = 0;
let failedCount = 0;

for (const entry of manifest.entries) {
  const refPath = path.join(refDir, entry.file);
  const actualPath = path.join(actualDir, entry.file);
  const heatPath = path.join(heatDir, `${entry.name}-diff.png`);
  let rec;

  if (!fs.existsSync(refPath)) {
    rec = { name: entry.name, file: entry.file, example: entry.example, passed: false, error: `missing reference PNG: ${refPath}` };
  } else if (!fs.existsSync(actualPath)) {
    rec = { name: entry.name, file: entry.file, example: entry.example, passed: false, error: `missing actual PNG: ${actualPath}` };
  } else {
    const imgRef = readPng(refPath);
    const imgAct = readPng(actualPath);
    const cmp = compareImages(imgRef, imgAct, tol, heatPath);
    const passed = !cmp.error && cmp.diffOverTolPct <= maxDiffPct;
    rec = {
      name: entry.name,
      file: entry.file,
      example: entry.example,
      theme: entry.theme,
      passed,
      ...cmp,
      expectedBlake3: entry.blake3,
      blake3Match: cmp.blake3RgbaB === entry.blake3,
      refDataUri: toDataUri(refPath),
      actualDataUri: toDataUri(actualPath),
      heatDataUri: fs.existsSync(heatPath) ? toDataUri(heatPath) : "",
    };
  }
  if (rec.passed) passedCount++;
  else failedCount++;
  results.push(rec);
}

const summary = {
  generatedAt: new Date().toISOString(),
  refDir,
  actualDir,
  tol,
  maxDiffPct,
  total: results.length,
  passed: passedCount,
  failed: failedCount,
  entries: results.map(({ refDataUri, actualDataUri, heatDataUri, ...rest }) => rest),
};

fs.writeFileSync(path.join(outDir, "report.json"), JSON.stringify(summary, null, 2) + "\n");

const cardsHtml = results.map((r) => {
  const statusCls = r.passed ? "pass" : "fail";
  const statusLbl = r.passed ? "PASS" : "FAIL";
  const bboxStr = r.bbox ? `[${r.bbox.join(", ")}]` : "none";
  const metrics = r.error
    ? `<div class="err">${esc(r.error)}</div>`
    : `<div class="metrics">
         <span><b>Dims:</b> ${r.width}&times;${r.height}</span>
         <span><b>Exact:</b> ${r.exactPct.toFixed(2)}%</span>
         <span><b>Within &plusmn;${tol}:</b> ${r.withinTolPct.toFixed(2)}%</span>
         <span><b>Max &Delta;:</b> ${r.maxChannelDelta}</span>
         <span><b>BBox:</b> <code>${esc(bboxStr)}</code></span>
         <span><b>Mean Lum:</b> ${r.meanLumA} / ${r.meanLumB}</span>
         <span><b>BLAKE3:</b> <code>${esc((r.blake3RgbaB || "").slice(0, 16))}</code></span>
       </div>`;
  const imgs = r.error ? "" : `
    <div class="tri">
      <figure><figcaption>Reference</figcaption><img src="${r.refDataUri}" alt="Reference ${esc(r.name)}"></figure>
      <figure><figcaption>Actual</figcaption><img src="${r.actualDataUri}" alt="Actual ${esc(r.name)}"></figure>
      <figure><figcaption>Heat-Map (&plusmn;${tol})</figcaption><img src="${r.heatDataUri}" alt="Diff ${esc(r.name)}"></figure>
    </div>`;
  return `<section class="card ${statusCls}" data-status="${statusCls}">
    <header>
      <span class="badge ${statusCls}">${statusLbl}</span>
      <h2>${esc(r.name)}</h2>
      <span class="src">${esc(r.example || "")}</span>
    </header>
    ${metrics}
    ${imgs}
  </section>`;
}).join("\n");

const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>UltraLang Visual Diff Report (${passedCount}/${results.length} PASS)</title>
<style>
  :root { color-scheme: dark; }
  body { margin: 0; font-family: ui-sans-serif, system-ui, -apple-system, sans-serif; background: #0b0e14; color: #e5eaf4; padding: 24px; }
  .top { display: flex; flex-wrap: wrap; align-items: center; gap: 16px; border-bottom: 1px solid #232c3d; padding-bottom: 16px; margin-bottom: 20px; }
  .top h1 { margin: 0; font-size: 20px; }
  .pill { padding: 4px 10px; border-radius: 999px; font-size: 13px; font-weight: 600; }
  .pill.pass { background: #14532d; color: #bbf7d0; }
  .pill.fail { background: #7f1d1d; color: #fecaca; }
  .pill.meta { background: #1e293b; color: #cbd5e1; }
  .filters button { background: #1e293b; color: #e5eaf4; border: 1px solid #334155; border-radius: 6px; padding: 5px 10px; cursor: pointer; margin-right: 6px; }
  .filters button.active { background: #2563eb; border-color: #3b82f6; }
  .card { background: #121722; border: 1px solid #232c3d; border-radius: 10px; padding: 14px 16px; margin-bottom: 16px; }
  .card.fail { border-color: #dc2626; }
  .card header { display: flex; align-items: center; gap: 10px; margin-bottom: 8px; }
  .card h2 { margin: 0; font-size: 15px; font-family: ui-monospace, SFMono-Regular, monospace; }
  .card .src { margin-left: auto; color: #94a3b8; font-size: 12px; font-family: ui-monospace, monospace; }
  .badge { padding: 2px 8px; border-radius: 4px; font-size: 11px; font-weight: 700; }
  .badge.pass { background: #15803d; color: #fff; }
  .badge.fail { background: #dc2626; color: #fff; }
  .metrics { display: flex; flex-wrap: wrap; gap: 14px; font-size: 12px; color: #cbd5e1; margin-bottom: 10px; }
  .metrics code { background: #1e293b; padding: 1px 5px; border-radius: 4px; }
  .err { color: #fca5a5; font-family: ui-monospace, monospace; font-size: 13px; }
  .tri { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; }
  figure { margin: 0; background: #0b0e14; border: 1px solid #1f2937; border-radius: 6px; padding: 6px; text-align: center; }
  figcaption { font-size: 11px; color: #94a3b8; margin-bottom: 6px; text-transform: uppercase; letter-spacing: .04em; }
  figure img { max-width: 100%; height: auto; image-rendering: pixelated; border-radius: 4px; }
</style>
</head>
<body>
  <div class="top">
    <h1>UltraLang UI Visual Diff Report</h1>
    <span class="pill pass">${passedCount} PASS</span>
    <span class="pill ${failedCount ? "fail" : "meta"}">${failedCount} FAIL</span>
    <span class="pill meta">Tolerance: &plusmn;${tol}/255</span>
    <span class="pill meta">${esc(summary.generatedAt)}</span>
    <div class="filters">
      <button class="active" onclick="filt('all',this)">All (${results.length})</button>
      <button onclick="filt('fail',this)">Failed (${failedCount})</button>
      <button onclick="filt('pass',this)">Passed (${passedCount})</button>
    </div>
  </div>
  ${cardsHtml}
  <script>
    function filt(mode, btn) {
      document.querySelectorAll('.filters button').forEach(b => b.classList.remove('active'));
      btn.classList.add('active');
      document.querySelectorAll('.card').forEach(c => {
        c.style.display = (mode === 'all' || c.dataset.status === mode) ? '' : 'none';
      });
    }
  </script>
</body>
</html>
`;

fs.writeFileSync(path.join(outDir, "report.html"), html);
console.log(`Visual diff report written: ${path.join(outDir, "report.html")} (${passedCount}/${results.length} PASS, ${failedCount} FAIL)`);
process.exit(failedCount === 0 ? 0 : 1);
