/* Pure-UltraLang Generic WASM Host Trampoline — bridges DOM, Canvas 2D, WASM, & Chrome AI */
(async () => {
  "use strict";
  const $ = (id) => document.getElementById(id), on = (el, ev, fn, o) => el && el.addEventListener(ev, fn, o);
  const enc = new TextEncoder(), dec = new TextDecoder();
  const wStr = (ex, s) => { const b = enc.encode(s), h = ex.bytes_new(BigInt(b.length + 1)); for (let i = 0; i < b.length; i++) ex.bytes_push_u8(h, BigInt(b[i])); return h; };
  const rBytes = (ex, h) => new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();
  const rStr = (ex, h) => dec.decode(rBytes(ex, h)), compileWasm = async (u) => WebAssembly.compile(await (await fetch(u)).arrayBuffer());
  const patch = (o, p = "textContent") => Object.entries(o).forEach(([k, v]) => { if ($(k)) $(k)[p] = v; });
  const setTone = (el, t) => el && (el.classList.remove("is-safe", "is-alert", "is-sapphire"), t && el.classList.add(t));
  const setHeader = (t, a) => { if (t && $("wasm-live-timing")) $("wasm-live-timing").textContent = t; if (a && $("visor-activity")) $("visor-activity").textContent = a; };
  const setTabs = (els, fn) => els.forEach((b) => { const a = fn(b); b.classList.toggle("is-active", a); b.setAttribute("aria-selected", String(a)); });
  const stops = (g, arr) => (arr.forEach(([o, c]) => g.addColorStop(o, c)), g);

  // Homepage benchmark tab switcher (works even before WASM instantiates)
  const hbTabs = document.querySelectorAll("[data-hb-tab]");
  const hbPanels = document.querySelectorAll("[data-hb-panel]");
  if (hbTabs.length) {
    const selectHb = (key) => {
      setTabs(hbTabs, (b) => b.dataset.hbTab === key);
      hbPanels.forEach((p) => { const show = p.dataset.hbPanel === key; p.classList.toggle("is-hidden", !show); p.hidden = !show; });
      const meta = $("hb-meta");
      const activeBtn = [...hbTabs].find((b) => b.dataset.hbTab === key);
      if (meta && activeBtn && activeBtn.dataset.hbMeta) meta.textContent = activeBtn.dataset.hbMeta;
    };
    hbTabs.forEach((b) => on(b, "click", () => selectHb(b.dataset.hbTab)));
  }

  const [appMod, ckMod] = await Promise.all([compileWasm("wasm/app.wasm"), compileWasm("wasm/checker.wasm")]);
  const app = (await WebAssembly.instantiate(appMod)).exports, appOut = app.bytes_new(16384n), visorVec = app.vec_new(128n);
  let compMod = null, spockSeq = 0, dstSeed = 4091, activePreset = 0, copyTimer = 0;
  const appCall = (fn, ...a) => (fn(...a, appOut), rStr(app, appOut)), appJson = (fn, ...a) => JSON.parse(appCall(fn, ...a));

  // 1. Optical Telemetry Strip — Canvas 2D painted from app.wasm 60fps zero-alloc telemetry
  const visor = { px: 0, py: 0, tx: 0, ty: 0, tone: 0, energy: 0.35, vis: true, w: 1200, h: 118, dpr: 1 };
  const pulse = (t, e = 0.85) => { visor.tone = t === "emerald" ? 1 : t === "ruby" ? 2 : 0; visor.energy = Math.max(visor.energy, e); };
  const PALS = [
    ["#f4475f", "#dc1f3a", "rgba(220,31,58,", "rgba(244,71,95,"],
    ["#4ade80", "#22c55e", "rgba(34,197,94,", "rgba(74,222,128,"],
    ["#fb7185", "#ef4444", "rgba(239,68,68,", "rgba(251,113,133,"],
  ];
  const cv = $("eve-visor-canvas"), ctx = cv && cv.getContext("2d", { alpha: false });
  const resizeCv = () => { const r = cv && cv.getBoundingClientRect(); if (!r || !r.width || !r.height) return; visor.w = r.width; visor.h = r.height; visor.dpr = Math.min(devicePixelRatio || 1, 2); cv.width = Math.round(r.width * visor.dpr); cv.height = Math.round(r.height * visor.dpr); };
  resizeCv(); on(window, "resize", resizeCv, { passive: true });
  on($("visor-chassis"), "pointermove", (e) => { const r = $("visor-chassis").getBoundingClientRect(); visor.tx = Math.max(-1, Math.min(1, ((e.clientX - r.left) / Math.max(1, r.width)) * 2 - 1)); visor.ty = Math.max(-1, Math.min(1, ((e.clientY - r.top) / Math.max(1, r.height)) * 2 - 1)); }, { passive: true });
  on($("visor-chassis"), "pointerleave", () => { visor.tx = visor.ty = 0; }, { passive: true });
  if (cv && typeof IntersectionObserver !== "undefined") new IntersectionObserver((es) => { visor.vis = es.some((e) => e.isIntersecting); }, { threshold: 0.05 }).observe(cv);
  const drawEye = (cx, cy, rx, ry, tilt, blk, p) => {
    const oy = Math.max(2, ry * (1 - blk * 0.88)); ctx.save(); ctx.translate(cx, cy); ctx.rotate(tilt);
    ctx.fillStyle = stops(ctx.createRadialGradient(0, 0, rx * 0.14, 0, 0, rx * 2.1), [[0, `${p[3]}${(0.28 + visor.energy * 0.16).toFixed(3)})`], [0.55, `${p[2]}${(0.09 + visor.energy * 0.06).toFixed(3)})`], [1, `${p[2]}0)`]]);
    ctx.beginPath(); ctx.ellipse(0, 0, rx * 2.1, oy * 2.1, 0, 0, Math.PI * 2); ctx.fill();
    ctx.beginPath(); ctx.ellipse(0, 0, rx, oy, 0, 0, Math.PI * 2); ctx.save(); ctx.clip();
    ctx.fillStyle = stops(ctx.createRadialGradient(0, -oy * 0.16, rx * 0.08, 0, 0, rx * 1.05), [[0, "#fff1f2"], [0.35, p[0]], [0.85, p[1]], [1, "#6d0b1a"]]); ctx.fillRect(-rx - 2, -oy - 2, rx * 2 + 4, oy * 2 + 4);
    ctx.fillStyle = "rgba(10,10,12,0.42)"; for (let y = -oy, st = Math.max(2.5, Math.round(oy / 6)); y < oy; y += st) ctx.fillRect(-rx - 2, y, rx * 2 + 4, 1.1);
    ctx.restore(); ctx.restore();
  };
  let lastT = performance.now();
  const frame = (ts) => {
    const dt = Math.min(0.05, Math.max(0.001, (ts - lastT) / 1000)); lastT = ts;
    if (ctx && visor.vis) {
      visor.px += (visor.tx - visor.px) * Math.min(1, dt * 6); visor.py += (visor.ty - visor.py) * Math.min(1, dt * 6); visor.energy = Math.max(0.18, visor.energy - dt * 0.42);
      const n = Number(app.app_visor_frame(BigInt(Math.round(ts)), BigInt(Math.round(visor.px * 1000)), BigInt(Math.round(visor.py * 1000)), BigInt(visor.tone), BigInt(Math.round(visor.energy * 1000)), visorVec));
      const v = new BigInt64Array(app.memory.buffer, Number(app.vec_ptr(visorVec)), n), w = visor.w, h = visor.h, p = PALS[visor.tone], sc = Math.min(0.82, w / 680), ys = h / 240000, ns = Number(v[8]);
      ctx.save(); ctx.scale(visor.dpr, visor.dpr);
      ctx.fillStyle = "#08080a"; ctx.fillRect(0, 0, w, h);
      ctx.strokeStyle = "rgba(255,255,255,0.035)"; ctx.lineWidth = 1; ctx.beginPath();
      for (let x = (w * 0.5) % 40; x < w; x += 40) { ctx.moveTo(x, 0); ctx.lineTo(x, h); } for (let y = (h * 0.5) % 28; y < h; y += 28) { ctx.moveTo(0, y); ctx.lineTo(w, y); } ctx.stroke();
      const wg = stops(ctx.createLinearGradient(0, 0, w, 0), [[0, `${p[3]}0)`], [0.2, `${p[3]}0.22)`], [0.5, `${p[3]}${(0.5 + visor.energy * 0.24).toFixed(3)})`], [0.8, `${p[3]}0.22)`], [1, `${p[3]}0)`]]);
      const wave = (off, st, lw) => { ctx.beginPath(); for (let i = 0; i < ns; i++) { const x = (i / (ns - 1)) * w, y = h * 0.52 + Number(v[off + i]) * ys; i ? ctx.lineTo(x, y) : ctx.moveTo(x, y); } ctx.strokeStyle = st; ctx.lineWidth = lw; ctx.stroke(); };
      wave(9, wg, 1.4); wave(9 + ns, `${p[3]}0.15)`, 1);
      const cx = w * 0.5 + (Number(v[3]) / 1000) * sc, cy = h * 0.52 + (Number(v[4]) / 1000) * sc * 0.55, blk = Number(v[0]) / 1000, sx = w * (Number(v[5]) / 1000);
      ctx.fillStyle = stops(ctx.createRadialGradient(cx, cy, 8, cx, cy, 150 * sc), [[0, `${p[2]}${(0.16 + visor.energy * 0.12).toFixed(3)})`], [1, `${p[2]}0)`]]); ctx.fillRect(0, 0, w, h);
      drawEye(cx - 46 * sc, cy, 24 * sc, 13 * sc, -0.08, blk, p); drawEye(cx + 46 * sc, cy, 24 * sc, 13 * sc, 0.08, blk, p);
      ctx.fillStyle = stops(ctx.createLinearGradient(sx - 160, 0, sx + 120, h * 0.72), [[0, "rgba(255,255,255,0)"], [0.5, "rgba(255,255,255,0.035)"], [1, "rgba(255,255,255,0)"]]); ctx.fillRect(0, 0, w, h);
      ctx.restore();
    }
    requestAnimationFrame(frame);
  };
  frame(lastT);

  // 2. WASM Verifier (`checker.wasm`) & Lazy Self-Hosted Compiler (`ultrac_compiler.wasm`)
  const runChecker = async (src) => {
    const t0 = performance.now(), cx = (await WebAssembly.instantiate(ckMod)).exports, sh = wStr(cx, src), chH = cx.checker_parse(cx.bytes_ptr(sh), cx.bytes_len(sh));
    if (!chH) return { ok: 0, states: 0, ex: 0, trace: "", err: "checker.wasm could not parse state machine.", ms: performance.now() - t0 };
    const ok = cx.checker_run(chH, 10000n) === 1n ? 1 : 0, tr = cx.bytes_new(512n); cx.checker_trace(chH, tr);
    return { ok, states: Number(cx.checker_states(chH)), ex: cx.checker_exhaustive(chH) === 1n ? 1 : 0, trace: rStr(cx, tr).trim(), err: "", ms: performance.now() - t0 };
  };
  const runCompiler = async (src, argsStr, onProg) => {
    if (!compMod) { if (onProg) onProg("Loading ultrac_compiler.wasm (2.3 MB)..."); compMod = await compileWasm("wasm/ultrac_compiler.wasm"); }
    const t0 = performance.now(), ux = (await WebAssembly.instantiate(compMod)).exports, env = ux.ultra_new(), sh = wStr(ux, src);
    const fail = (err, bytes = 0, cMs = performance.now() - t0) => ({ ok: 0, bytes, cMs, rMs: 0, ms: performance.now() - t0, fn: "", args: "", res: "", err });
    if (ux.ultra_compile(env, ux.bytes_ptr(sh), ux.bytes_len(sh)) !== 1n) return fail("ultrac_compiler.wasm rejected source (check UltraLang syntax).");
    const wasm = rBytes(ux, ux.ultra_emit_native_wasm(env)), cMs = performance.now() - t0;
    if (!WebAssembly.validate(wasm)) return fail("WebAssembly.validate() rejected emitted binary.", wasm.length, cMs);
    const tR = performance.now(), sx = (await WebAssembly.instantiate(wasm)).instance.exports, m = src.match(/^\s*io\s+([A-Za-z_]\w*)\s*\(([^)]*)\)/m);
    const fn = m && typeof sx[m[1]] === "function" ? m[1] : Object.keys(sx).find((k) => typeof sx[k] === "function" && !/^(bytes_|vec_|map_|__)/.test(k));
    if (!fn) return fail("No exported io function found.", wasm.length, cMs);
    const toks = (argsStr || "").trim() ? argsStr.trim().split(/[\s,]+/) : [], arity = m ? m[2].split(",").filter((s) => s.trim()).length : sx[fn].length;
    const args = toks.map((t) => { if (!/^-?\d+$/.test(t)) throw new Error(`Argument "${t}" must be an integer.`); return BigInt(t); });
    while (args.length < arity) args.push(0n);
    const callA = args.slice(0, arity), ret = sx[fn](...callA);
    return { ok: 1, bytes: wasm.length, cMs, rMs: performance.now() - tR, ms: performance.now() - t0, fn, args: callA.map(String).join(", "), res: String(ret ?? 0), err: "" };
  };

  // 3. Verified SiteUI Event Bridges (ALL state transitions & HTML owned by app.wasm)
  const osBtns = document.querySelectorAll(".os-btn"), tTabs = document.querySelectorAll(".target-tab"), svgNodes = document.querySelectorAll("[data-svg-target]");
  osBtns.forEach((b) => on(b, "click", () => { app.SET_OS(BigInt(b.dataset.osIdx || 0)); const c = app.GET_OS(); setTabs(osBtns, (x) => BigInt(x.dataset.osIdx || 0) === c); $("install-command").textContent = appCall(app.app_install_cmd, c); }));
  on($("copy-install"), "click", () => { const lbl = $("copy-install").querySelector(".copy-label"), done = () => { $("copy-install").classList.add("is-copied"); lbl.textContent = "Copied"; clearTimeout(copyTimer); copyTimer = setTimeout(() => { $("copy-install").classList.remove("is-copied"); lbl.textContent = "Copy"; }, 1800); }; (navigator.clipboard ? navigator.clipboard.writeText($("install-command").textContent) : Promise.resolve()).then(done, done); });
  const selectTarget = (idx) => {
    const safeIdx = ((idx % 10) + 10) % 10;
    app.SET_TARGET(BigInt(Math.floor(safeIdx / 5)), BigInt(safeIdx % 5)); const t = appJson(app.app_target_json, app.GET_TARGET());
    setTabs(tTabs, (b) => Number(b.dataset.targetIdx) === t.idx); svgNodes.forEach((n) => n.classList.toggle("is-active", Number(n.dataset.targetIdx) === t.idx));
    patch({ "target-arch": t.arch, "target-title": t.title, "target-cmd": t.cmd, "fact-format": t.format, "fact-backend": t.backend, "fact-deps": t.deps, "fact-pull": t.pull, "svg-target-badge": t.badge }); $("target-desc").innerHTML = t.descHtml;
  };
  [...tTabs, ...svgNodes].forEach((el) => on(el, "click", () => selectTarget(Number(el.dataset.targetIdx || 0))));
  const runSpock = async (mode, boot) => {
    const seq = ++spockSeq; app.SET_SPOCK(BigInt(mode)); const cur = app.GET_SPOCK();
    setTabs([$("btn-spock-safe"), $("btn-spock-bug")], (b) => (b.id === "btn-spock-bug") === (cur === 1n));
    const ck = await runChecker(appCall(app.app_spock_source, cur)); if (seq !== spockSeq) return;
    const p = appJson(app.app_spock_result_json, cur, BigInt(ck.ok), BigInt(ck.states), BigInt(ck.ex), BigInt(Math.round(ck.ms * 100)), wStr(app, ck.trace));
    $("spock-verdict-card").className = `verdict-card ${p.isSafe ? "is-safe" : "is-alert"}`;
    patch({ "spock-filename": p.filename, "spock-verdict": p.verdict, "spock-ms": p.ms, "spock-summary": p.summary, "spock-trace-label": p.traceLabel, "spock-raw": p.raw });
    patch({ "spock-code": p.codeHtml, "spock-pills": p.pillsHtml, "spock-inv-list": p.invHtml }, "innerHTML");
    setHeader(p.headerTiming, p.headerActivity); pulse(boot ? "sapphire" : p.tone, 0.85);
  };
  on($("btn-spock-safe"), "click", () => runSpock(0, false)); on($("btn-spock-bug"), "click", () => runSpock(1, false));
  const runDst = async (worldsMode, silent) => {
    app.SET_DST_MODE(BigInt(worldsMode ? 1 : 0)); const seed = dstSeed; if (!worldsMode) dstSeed = seed >= 4120 ? 4091 : seed + 1;
    const t0 = performance.now(), inst = (await WebAssembly.instantiate(appMod)).exports, out = inst.bytes_new(16384n);
    if (worldsMode) inst.app_dst_worlds_json(BigInt(seed), 1000n, out); else inst.app_dst_crash_json(BigInt(seed), out);
    const ms = +(performance.now() - t0).toFixed(2), d = JSON.parse(rStr(inst, out)); setTone($("dst-status"), d.statusTone);
    patch({ "dst-status": d.status, "dst-strip-label": d.stripLabel, "dst-m-seed": d.seedStr, "dst-m-shrink": d.shrinkStr, "dst-m-digest": d.digestStr, "dst-m-ms": `${ms} ms` });
    patch({ "dst-legend": d.legendHtml, "dst-strip": d.stripHtml, "dst-callout": d.calloutHtml.replace("__MS__", String(ms)) }, "innerHTML");
    if (!silent) { setHeader(`${ms} MS ${worldsMode ? "SWEEP" : "DST"}`, d.headerActivity); pulse(d.visorTone, 0.85); }
  };
  on($("btn-dst-crash"), "click", () => runDst(false, false)); on($("btn-dst-verify"), "click", () => runDst(true, false));
  const pBtns = document.querySelectorAll("[data-preset]"), ed = $("pg-editor"), gut = $("pg-gutter");
  const syncGut = () => { gut.textContent = Array.from({ length: Math.max(ed.value.split("\n").length, 14) }, (_, i) => i + 1).join("\n"); };
  on(ed, "input", syncGut); on(ed, "scroll", () => { gut.scrollTop = ed.scrollTop; });
  on(ed, "keydown", (e) => { if (e.key === "Tab") { e.preventDefault(); const s = ed.selectionStart; ed.value = ed.value.slice(0, s) + "  " + ed.value.slice(ed.selectionEnd); ed.selectionStart = ed.selectionEnd = s + 2; syncGut(); } });
  const loadPreset = (idx) => {
    app.SET_PRESET(BigInt(idx)); const p = appJson(app.app_preset_json, app.GET_PRESET()); activePreset = p.idx;
    setTabs(pBtns, (b) => Number(b.dataset.presetIdx) === p.idx); ed.value = p.code; syncGut(); $("pg-prompt").value = p.prompt; $("pg-args").value = p.args;
    $("pg-args-wrap").classList.toggle("is-hidden", p.kind !== "compute"); setTone($("pg-m-verdict"), "is-sapphire"); setTone($("pg-ms"), "is-sapphire"); $("pg-log").classList.remove("is-safe", "is-alert");
    patch({ "pg-file-label": p.filename, "btn-pg-run": p.btnText, "pg-m-engine": p.engine, "pg-m-verdict": "READY", "pg-m-size-k": p.sizeK, "pg-m-size": "—", "pg-m-res-k": p.resK, "pg-m-res": "—", "pg-ms": "READY", "pg-log": p.hint });
  };
  const applyPg = (r, pre) => {
    setTone($("pg-m-verdict"), r.tone); setTone($("pg-ms"), r.tone); $("pg-log").className = `pg-console ${r.tone === "is-safe" || r.tone === "is-alert" ? r.tone : ""}`;
    patch({ "pg-m-engine": r.engine, "pg-m-verdict": r.verdict, "pg-m-size-k": r.sizeK, "pg-m-size": r.size, "pg-m-res-k": r.resK, "pg-m-res": r.res, "pg-ms": r.ms, "pg-log": pre ? `${pre}\n${r.log}` : r.log });
    setHeader(r.headerTiming, r.headerActivity); pulse(r.visorTone, 0.9);
  };
  const verifySrc = async (src, args) => {
    if (/^\s*io\s+\w+/m.test(src) && !/^\s*state\s+\w+/m.test(src)) {
      const c = await runCompiler(src, args, (m) => { $("pg-log").textContent = m; });
      return { ok: !!c.ok, ms: c.ms, diag: c.err, fmt: appJson(app.app_format_pg_compute, BigInt(c.ok), BigInt(c.bytes), BigInt(Math.round(c.cMs * 100)), BigInt(Math.round(c.rMs * 100)), BigInt(Math.round(c.ms * 100)), wStr(app, c.fn), wStr(app, c.args), wStr(app, c.res), wStr(app, c.err)) };
    }
    const s = await runChecker(src);
    return { ok: !!s.ok, ms: s.ms, diag: s.trace || s.err, fmt: appJson(app.app_format_pg_state, BigInt(s.ok), BigInt(s.states), BigInt(s.ex), BigInt(Math.round(s.ms * 100)), wStr(app, s.trace), wStr(app, s.err)) };
  };
  pBtns.forEach((b) => on(b, "click", () => loadPreset(Number(b.dataset.presetIdx || 0)))); on($("btn-pg-reset"), "click", () => loadPreset(activePreset));
  on($("btn-pg-run"), "click", async () => { $("btn-pg-run").disabled = true; $("pg-ms").textContent = "RUNNING…"; try { applyPg((await verifySrc(ed.value, $("pg-args").value)).fmt); } catch (e) { setTone($("pg-m-verdict"), "is-alert"); $("pg-log").textContent = `✕ ${e.message}`; } finally { $("btn-pg-run").disabled = false; } });

  // 4. Chrome Built-in AI (`LanguageModel`) bridge using app.wasm's micro-spec
  const lm = typeof LanguageModel !== "undefined" ? LanguageModel : window.ai && window.ai.languageModel;
  const aiReady = /^(available|readily|downloadable|after-download)$/.test(String(lm ? await Promise.race([(lm.availability ? lm.availability() : lm.capabilities ? lm.capabilities().then((c) => c && c.available) : Promise.resolve("available")).catch(() => "no"), new Promise((r) => setTimeout(() => r("no"), 800))]) : "no"));
  $("pg-ai-tip").classList.toggle("is-ai-ready", aiReady);
  $("pg-ai-tip").innerHTML = aiReady ? "Chrome Built-in AI (<code>LanguageModel</code>) ready — on-device generation with 3 automatic WASM self-repair turns." : "Chrome Built-in AI unavailable here — enable <code>chrome://flags/#prompt-api-for-gemini-nano</code> for local Gemini Nano. All presets &amp; WASM tools run 100% offline right now.";
  on($("btn-pg-ai"), "click", async () => {
    if (!aiReady) { $("pg-ms").textContent = "OFFLINE WASM"; $("pg-log").textContent = "Chrome Built-in AI (LanguageModel) is not enabled in this browser.\nEnable chrome://flags/#prompt-api-for-gemini-nano or run any preset directly in offline WASM."; return; }
    $("btn-pg-ai").disabled = true; $("pg-ms").textContent = "AI THINKING…";
    const spec = appCall(app.app_micro_spec), ses = await lm.create(typeof LanguageModel !== "undefined" ? { initialPrompts: [{ role: "system", content: spec }] } : { systemPrompt: spec });
    try {
      let msg = `${$("pg-prompt").value.trim()}\nReply ONLY with valid UltraLang inside \`\`\`ultra ... \`\`\`.`, log = [];
      for (let t = 1; t <= 3; t++) {
        const t0 = performance.now(), raw = await ses.prompt(msg), m = raw.match(/```(?:ultra|ultralang|[a-z0-9_-]*)\s*\n([\s\S]*?)```/i);
        ed.value = (m ? m[1] : raw).trim(); syncGut();
        const v = await verifySrc(ed.value, $("pg-args").value); log.push(`Turn ${t}: AI ${(performance.now() - t0).toFixed(1)} ms → WASM ${v.ms.toFixed(1)} ms (${v.ok ? "PASS" : "REPAIR"})`);
        if (v.ok || t === 3) { applyPg(v.fmt, log.join("\n")); break; }
        msg = `WASM verification failed: ${v.diag}\nFix and reply ONLY inside \`\`\`ultra ... \`\`\`.`;
      }
    } finally { if (ses.destroy) ses.destroy(); $("btn-pg-ai").disabled = false; }
  });
  loadPreset(0); runSpock(0, true); runDst(false, true);
})();
