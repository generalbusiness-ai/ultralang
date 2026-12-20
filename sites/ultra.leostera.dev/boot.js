/* UltraLang — Native HTML-in-Canvas + Full-Viewport Cosmic Universe + Pure-UltraLang WASM
 * Built on Chrome's native HTML-in-Canvas (`<canvas content="drawable" layoutsubtree>`,
 * `ctx.drawElementImage`, `canvas.captureElementImage`, `canvas.updateElementGeometry`,
 * `canvas.getElementImageDefaultSize`, `canvas.requestPaint` / `paint` event) + vendored
 * `cosmic.js` (`createCosmic`, `createSink`, `cosmicSpring`, `cosmicEase`) + live
 * `app.wasm`, `checker.wasm`, and `ultrac_compiler.wasm`.
 *
 * Dual-Mode Architecture:
 *  - Mode A (Native HTML-in-Canvas): Reparents all `[data-hic-surface]` panels and all 24
 *    Chaos DST event tiles directly inside `<canvas content="drawable" layoutsubtree>` with
 *    `drawable`, drawing, warping, shattering, and self-replicating real interactive HTML on
 *    the canvas while preserving pixel-exact hit-testing via `updateElementGeometry`.
 *  - Mode B (Automatic Fallback): Browsers without `drawElementImage` (or `?hic=fallback`)
 *    render semantic DOM glass panels with 3D magnetic tilt + fracture feedback over the
 *    full-viewport Cosmic canvas with stylized shards, quine cards, and 0 console errors.
 */
import {
  createCosmic,
  createSink,
  sinkLayout,
  sinkStep,
  sinkDraw,
  sinkGuides,
  cosmicEase,
  cosmicSpring
} from "./cosmic.js";

(async () => {
  "use strict";
  const $ = (id) => document.getElementById(id);
  const on = (el, ev, fn, o) => el && el.addEventListener(ev, fn, o);
  const prefersReduced = () =>
    typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

  const enc = new TextEncoder();
  const dec = new TextDecoder();
  const wStr = (ex, s) => {
    const b = enc.encode(s);
    const h = ex.bytes_new(BigInt(b.length + 1));
    for (let i = 0; i < b.length; i++) ex.bytes_push_u8(h, BigInt(b[i]));
    return h;
  };
  const rBytes = (ex, h) =>
    new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(h)), Number(ex.bytes_len(h))).slice();
  const rStr = (ex, h) => dec.decode(rBytes(ex, h));
  const compileWasm = async (u) => WebAssembly.compile(await (await fetch(u)).arrayBuffer());
  const patch = (o, p = "textContent") =>
    Object.entries(o).forEach(([k, v]) => {
      if ($(k)) $(k)[p] = v;
    });
  const setTone = (el, t) =>
    el && (el.classList.remove("is-safe", "is-alert", "is-sapphire"), t && el.classList.add(t));
  const setHeader = (t, a) => {
    if (t && $("wasm-live-timing")) $("wasm-live-timing").textContent = t;
    if (a && $("visor-activity")) $("visor-activity").textContent = a;
  };
  const setTabs = (els, fn) =>
    els.forEach((b) => {
      const a = fn(b);
      b.classList.toggle("is-active", a);
      b.setAttribute("aria-selected", String(a));
    });
  const stops = (g, arr) => (arr.forEach(([o, c]) => g.addColorStop(o, c)), g);
  const replayClass = (el, cls, ms = 700) => {
    if (!el || prefersReduced()) return;
    el.classList.remove(cls);
    void el.offsetWidth;
    el.classList.add(cls);
    clearTimeout(el._rcTimer);
    el._rcTimer = setTimeout(() => el.classList.remove(cls), ms);
  };

  // ==========================================================================
  // 1. HTML-IN-CANVAS CAPABILITY DETECTION (MODE A NATIVE vs MODE B FALLBACK)
  // ==========================================================================
  const worldCanvas = $("cosmic-world");
  const qs = new URLSearchParams(window.location.search);
  const forceFallback = qs.get("hic") === "fallback";

  const apiCaps = {
    drawElementImage:
      typeof CanvasRenderingContext2D !== "undefined" &&
      "drawElementImage" in CanvasRenderingContext2D.prototype,
    requestPaint:
      typeof HTMLCanvasElement !== "undefined" &&
      "requestPaint" in HTMLCanvasElement.prototype,
    captureElementImage:
      typeof HTMLCanvasElement !== "undefined" &&
      "captureElementImage" in HTMLCanvasElement.prototype,
    updateElementGeometry:
      typeof HTMLCanvasElement !== "undefined" &&
      "updateElementGeometry" in HTMLCanvasElement.prototype,
    clearElementGeometry:
      typeof HTMLCanvasElement !== "undefined" &&
      "clearElementGeometry" in HTMLCanvasElement.prototype,
    getElementImageDefaultSize:
      typeof HTMLCanvasElement !== "undefined" &&
      "getElementImageDefaultSize" in HTMLCanvasElement.prototype,
    getElementTransform:
      typeof HTMLCanvasElement !== "undefined" &&
      "getElementTransform" in HTMLCanvasElement.prototype,
    setElementTransform:
      typeof HTMLCanvasElement !== "undefined" &&
      "setElementTransform" in HTMLCanvasElement.prototype,
    texElementImage2D:
      typeof WebGL2RenderingContext !== "undefined" &&
      ("texElementImage2D" in WebGL2RenderingContext.prototype ||
        "texElementSubImage2D" in WebGL2RenderingContext.prototype)
  };

  let nativeHtmlInCanvas =
    !forceFallback && !!worldCanvas && apiCaps.drawElementImage && apiCaps.requestPaint;

  const updateHicBadge = (nativeActive) => {
    const badge = $("hic-mode-badge");
    const lbl = $("hic-mode-label");
    const hint = $("hic-fallback-hint");
    if (badge && lbl) {
      badge.classList.toggle("is-native", nativeActive);
      badge.classList.toggle("is-fallback", !nativeActive);
      lbl.textContent = nativeActive ? "HTML-IN-CANVAS · NATIVE" : "COSMIC · FALLBACK";
    }
    if (hint) {
      if (nativeActive) {
        hint.classList.add("is-hidden");
        hint.innerHTML = "";
      } else {
        hint.classList.remove("is-hidden");
        hint.innerHTML =
          'Enable <code>chrome://flags/#canvas-draw-element</code> for native GPU HTML-in-Canvas';
      }
    }
  };

  document.documentElement.classList.add(nativeHtmlInCanvas ? "hic-native" : "hic-fallback");
  updateHicBadge(nativeHtmlInCanvas);

  // Smooth spring-eased numeric counter roll-up
  const rollUpText = (el, targetText, duration = 260) => {
    if (!el) return;
    if (prefersReduced()) {
      el.textContent = targetText;
      return;
    }
    const m = String(targetText).match(/^([^0-9.-]*)(-?\d+(?:\.\d+)?)(.*)$/);
    if (!m) {
      el.textContent = targetText;
      return;
    }
    const [, pre, numStr, suf] = m;
    const target = parseFloat(numStr);
    const startVal = target * 0.72;
    const decs = (numStr.split(".")[1] || "").length;
    const t0 = performance.now();
    const step = (now) => {
      const p = Math.min(1, (now - t0) / duration);
      const v = startVal + (target - startVal) * cosmicEase(p);
      el.textContent = pre + v.toFixed(decs) + suf;
      if (p < 1) requestAnimationFrame(step);
      else el.textContent = targetText;
      requestCanvasPaint();
    };
    requestAnimationFrame(step);
  };

  // Helper to request Chrome's HTML-in-Canvas element rasterization
  let paintRequested = false;
  const requestCanvasPaint = () => {
    if (!nativeHtmlInCanvas || !worldCanvas || paintRequested) return;
    paintRequested = true;
    try {
      worldCanvas.requestPaint();
    } catch {
      paintRequested = false;
    }
  };

  // Spring-gliding segmented control indicator
  const createGlider = (container) => {
    if (!container) return { sync() {} };
    const glider = document.createElement("span");
    glider.className = "seg-glider";
    glider.setAttribute("aria-hidden", "true");
    container.prepend(glider);
    const st = { x: 0, y: 0, w: 0, h: 0, vx: 0, vy: 0, vw: 0, vh: 0, tx: 0, ty: 0, tw: 0, th: 0, init: false, raf: 0 };
    const apply = () => {
      glider.style.transform = `translate3d(${st.x.toFixed(2)}px, ${st.y.toFixed(2)}px, 0)`;
      glider.style.width = `${Math.max(0, st.w).toFixed(1)}px`;
      glider.style.height = `${Math.max(0, st.h).toFixed(1)}px`;
      requestCanvasPaint();
    };
    const tick = () => {
      st.raf = 0;
      const dt = 1 / 60;
      [st.x, st.vx] = cosmicSpring(st.x, st.tx, st.vx, dt, 340, 29);
      [st.y, st.vy] = cosmicSpring(st.y, st.ty, st.vy, dt, 340, 29);
      [st.w, st.vw] = cosmicSpring(st.w, st.tw, st.vw, dt, 340, 29);
      [st.h, st.vh] = cosmicSpring(st.h, st.th, st.vh, dt, 340, 29);
      apply();
      const err =
        Math.abs(st.x - st.tx) + Math.abs(st.y - st.ty) +
        Math.abs(st.w - st.tw) + Math.abs(st.h - st.th) +
        Math.abs(st.vx) + Math.abs(st.vw);
      if (err > 0.35) st.raf = requestAnimationFrame(tick);
      else {
        st.x = st.tx; st.y = st.ty; st.w = st.tw; st.h = st.th;
        st.vx = st.vy = st.vw = st.vh = 0;
        apply();
      }
    };
    const sync = (instant = false) => {
      const act = container.querySelector(".seg-btn.is-active");
      if (!act) return;
      st.tx = act.offsetLeft;
      st.ty = act.offsetTop;
      st.tw = act.offsetWidth;
      st.th = act.offsetHeight;
      if (!st.init || instant || prefersReduced()) {
        st.x = st.tx; st.y = st.ty; st.w = st.tw; st.h = st.th;
        st.init = true;
        apply();
        return;
      }
      if (!st.raf) st.raf = requestAnimationFrame(tick);
    };
    on(window, "resize", () => sync(true), { passive: true });
    requestAnimationFrame(() => sync(true));
    return { sync };
  };

  const spockGlider = createGlider($("spock-seg"));
  const pgGlider = createGlider($("pg-seg"));

  // ==========================================================================
  // 2. COMPILE PURE-ULTRALANG WASM MODULES IN PARALLEL
  // ==========================================================================
  const [appMod, ckMod] = await Promise.all([
    compileWasm("wasm/app.wasm"),
    compileWasm("wasm/checker.wasm")
  ]);
  const app = (await WebAssembly.instantiate(appMod)).exports;
  const appOut = app.bytes_new(16384n);
  let compMod = null;
  let spockSeq = 0;
  let dstSeed = 4091;
  let activePreset = 0;
  let copyTimer = 0;
  const appCall = (fn, ...a) => (fn(...a, appOut), rStr(app, appOut));
  const appJson = (fn, ...a) => JSON.parse(appCall(fn, ...a));

  // ==========================================================================
  // 3. WORLD STATE & PALETTES
  // ==========================================================================
  const COSMIC_MODES = ["ring", "wave", "snap", "grid"];
  const TARGET_SPECS = [
    { tag: "MACH-O 64", full: "macOS ARM64", color: "#38bdf8", glow: "rgba(56,189,248," },
    { tag: "ELF64 ARM", full: "Linux ARM64", color: "#60a5fa", glow: "rgba(96,165,250," },
    { tag: "ELF64 X64", full: "Linux x86-64", color: "#818cf8", glow: "rgba(129,140,248," },
    { tag: "PE32+ EXE", full: "Windows PE32+", color: "#c084fc", glow: "rgba(192,132,252," },
    { tag: "WASM 1.0", full: "WebAssembly 1.0", color: "#34d399", glow: "rgba(52,211,153," },
    { tag: "WASI CLI", full: "WASI Preview 1", color: "#2dd4bf", glow: "rgba(45,212,191," }
  ];
  const PALETTES = {
    sapphire: { core: "#e0f7ff", mid: "#7dd3fc", deep: "#0ea5e9", rgb: "56,189,248", accent: "#38bdf8" },
    emerald: { core: "#ecfdf5", mid: "#6ee7b7", deep: "#10b981", rgb: "52,211,153", accent: "#34d399" },
    ruby: { core: "#fff1f2", mid: "#fda4af", deep: "#f43f5e", rgb: "251,113,133", accent: "#fb7185" },
    violet: { core: "#f5f3ff", mid: "#c4b5fd", deep: "#8b5cf6", rgb: "167,139,250", accent: "#a78bfa" }
  };

  const world = {
    w: window.innerWidth || 1440,
    h: window.innerHeight || 900,
    dpr: Math.min(window.devicePixelRatio || 1, 2),
    t: 0,
    chapter: 0,
    scrollP: 0,
    tone: "sapphire",
    modeIdx: 0,
    freeFloat: false,
    reverseGravity: false,
    spockSafe: true,
    spockStates: 18,
    targetIdx: 0,
    dstMode: "crash",
    dstStepA: 8,
    dstStepB: 16,
    dstWaveAge: 5,
    ptr: { x: -999, y: -999, vx: 0, vy: 0, down: false, dragDist: 0, lastX: -999, lastY: -999 },
    fps: 60,
    fpsSmooth: 60,
    frames: 0,
    lastHudTs: 0,
    shake: 0,
    totalMitosis: 0,
    paintCount: 0,
    drawElementCalls: 0,
    drawnSurfacesThisFrame: 0
  };

  // --- A. Cosmic 780-Node Ambient Constellation (`createSink`) ---
  const AMB_N = window.innerWidth < 720 ? 320 : 780;
  const ambSink = createSink(AMB_N, { w: world.w, h: world.h, k: 118, c: 15, stagger: 0.42, seed: 4091 });
  sinkLayout(ambSink, "ring");

  // --- B. Kinetic Particle Text Engine (Float32Array SoA) ---
  const TEXT_MAX = window.innerWidth < 720 ? 780 : 1450;
  const textField = {
    label: "",
    active: 0,
    x: new Float32Array(TEXT_MAX),
    y: new Float32Array(TEXT_MAX),
    vx: new Float32Array(TEXT_MAX),
    vy: new Float32Array(TEXT_MAX),
    tx: new Float32Array(TEXT_MAX),
    ty: new Float32Array(TEXT_MAX),
    size: new Float32Array(TEXT_MAX),
    ph: new Float32Array(TEXT_MAX),
    tone: "sapphire",
    centerY: 168
  };
  for (let i = 0; i < TEXT_MAX; i++) {
    textField.x[i] = Math.random() * world.w;
    textField.y[i] = Math.random() * world.h * 0.4;
    textField.tx[i] = textField.x[i];
    textField.ty[i] = textField.y[i];
    textField.size[i] = 1.6 + (i % 5) * 0.34;
    textField.ph[i] = ((i * 2654435761) >>> 0) / 4294967296;
  }

  const textSampler = document.createElement("canvas");
  const textSampleCtx = textSampler.getContext("2d", { willReadFrequently: true });

  const setParticleHeadline = (label, tone = world.tone, explode = false) => {
    const W = Math.max(320, world.w);
    const isMobile = W < 720;
    const isHero = label === "ULTRALANG";
    const fontSize = isHero
      ? Math.max(38, Math.min(isMobile ? 48 : 124, W * (isMobile ? 0.128 : 0.1)))
      : Math.max(28, Math.min(isMobile ? 38 : 74, W * (isMobile ? 0.1 : 0.058)));
    const centerY = isHero ? (isMobile ? 176 : 194) : isMobile ? 114 : 132;

    textField.label = label;
    textField.tone = tone;
    textField.centerY = centerY;

    const cw = Math.min(1260, Math.round(W * 0.94));
    const ch = Math.round(fontSize * 1.55);
    textSampler.width = cw;
    textSampler.height = ch;
    textSampleCtx.clearRect(0, 0, cw, ch);
    textSampleCtx.fillStyle = "#ffffff";
    textSampleCtx.font = `900 ${fontSize}px -apple-system, BlinkMacSystemFont, "SF Pro Display", "Inter", system-ui, sans-serif`;
    textSampleCtx.textAlign = "center";
    textSampleCtx.textBaseline = "middle";
    textSampleCtx.fillText(label, cw * 0.5, ch * 0.52);

    const img = textSampleCtx.getImageData(0, 0, cw, ch).data;
    const step = isMobile ? 3 : isHero ? 4 : 3;
    const pts = [];
    for (let y = 0; y < ch; y += step) {
      for (let x = 0; x < cw; x += step) {
        if (img[(y * cw + x) * 4 + 3] > 128) {
          pts.push([x + (W - cw) * 0.5, y + (centerY - ch * 0.5)]);
        }
      }
    }
    if (!pts.length) return;
    const stride = Math.max(1, pts.length / TEXT_MAX);
    const count = Math.min(TEXT_MAX, pts.length);
    textField.active = count;
    for (let i = 0; i < TEXT_MAX; i++) {
      const p = pts[Math.min(pts.length - 1, Math.floor((i % count) * stride))];
      textField.tx[i] = p[0];
      textField.ty[i] = p[1];
      if (explode) {
        const ang = textField.ph[i] * Math.PI * 2;
        const spd = 200 + (i % 13) * 40;
        textField.vx[i] += Math.cos(ang) * spd;
        textField.vy[i] += Math.sin(ang) * spd;
      }
    }
  };

  // ==========================================================================
  // 4. NATIVE HTML-IN-CANVAS SURFACE REGISTRY (`<canvas content="drawable">`)
  // ==========================================================================
  const hicSurfaces = [];
  const hicById = new Map();
  const targetCardSurfaces = [];
  const targetCardSnaps = new Array(6).fill(null);

  const safeCapture = (el) => {
    if (!nativeHtmlInCanvas || !apiCaps.captureElementImage || !el || el.parentNode !== worldCanvas) {
      return null;
    }
    try {
      return worldCanvas.captureElementImage(el);
    } catch {
      return null;
    }
  };

  const safeDefaultSize = (el) => {
    if (nativeHtmlInCanvas && apiCaps.getElementImageDefaultSize && el && el.parentNode === worldCanvas) {
      try {
        const sz = worldCanvas.getElementImageDefaultSize(el);
        if (sz && sz.width > 0 && sz.height > 0) return { w: sz.width, h: sz.height };
      } catch {}
    }
    const w = Math.max(1, el ? el.offsetWidth : 1);
    const h = Math.max(1, el ? el.offsetHeight : 1);
    return { w: w * world.dpr, h: h * world.dpr };
  };

  const safeUpdateGeometry = (el, matrix) => {
    if (!nativeHtmlInCanvas || !el || el.parentNode !== worldCanvas) return;
    try {
      if (apiCaps.updateElementGeometry) {
        worldCanvas.updateElementGeometry(el, matrix);
      } else if (apiCaps.setElementTransform) {
        worldCanvas.setElementTransform(el, matrix);
      }
    } catch {}
  };

  const safeClearGeometry = (el) => {
    if (!nativeHtmlInCanvas || !el || el.parentNode !== worldCanvas) return;
    try {
      if (apiCaps.clearElementGeometry) worldCanvas.clearElementGeometry(el);
    } catch {}
  };

  const getSurfaceBaseRect = (s) => {
    if (s.pinned === "top") {
      const w = Math.min(1180, Math.max(300, world.w - 20));
      const h = s.el.offsetHeight || s.cssH || 58;
      return { left: (world.w - w) * 0.5, top: 10, width: w, height: h };
    }
    if (s.pinned === "bottom") {
      const w = Math.min(world.w - 16, s.el.offsetWidth || s.cssW || 680);
      const h = s.el.offsetHeight || s.cssH || 50;
      return { left: (world.w - w) * 0.5, top: world.h - h - 14, width: w, height: h };
    }
    if (s.slot) {
      const r = s.slot.getBoundingClientRect();
      return { left: r.left, top: r.top, width: r.width, height: r.height };
    }
    const r = s.el.getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  };

  const syncSurfaceLayout = (s) => {
    if (!nativeHtmlInCanvas || !s) return;
    if (s.pinned === "top") {
      const targetW = Math.min(1180, Math.max(300, Math.round(world.w - 20)));
      if (Math.abs(s.cssW - targetW) >= 1) {
        s.el.style.width = `${targetW}px`;
        s.cssW = targetW;
      }
      s.cssH = Math.max(44, Math.ceil(s.el.offsetHeight));
      return;
    }
    if (s.pinned === "bottom") {
      s.el.style.width = "max-content";
      s.el.style.maxWidth = `${Math.max(300, Math.round(world.w - 16))}px`;
      s.cssW = Math.min(Math.round(world.w - 16), Math.ceil(s.el.offsetWidth));
      s.cssH = Math.max(40, Math.ceil(s.el.offsetHeight));
      return;
    }
    if (!s.slot) return;
    const sr = s.slot.getBoundingClientRect();
    const targetW = Math.max(60, Math.round(sr.width));
    if (targetW > 0 && Math.abs(s.cssW - targetW) >= 1) {
      s.el.style.width = `${targetW}px`;
      s.cssW = targetW;
    }
    const h = Math.max(24, Math.ceil(s.el.offsetHeight));
    if (Math.abs(s.cssH - h) >= 1) {
      s.cssH = h;
      s.slot.style.minHeight = `${h}px`;
    }
  };

  const syncAllSurfaces = () => {
    if (!nativeHtmlInCanvas) return;
    for (const s of hicSurfaces) syncSurfaceLayout(s);
    requestCanvasPaint();
  };

  const surfaceRO =
    typeof ResizeObserver !== "undefined"
      ? new ResizeObserver((entries) => {
          if (!nativeHtmlInCanvas) return;
          let changed = false;
          for (const ent of entries) {
            const s = hicById.get(ent.target.dataset.hicSurface);
            if (s && s.slot) {
              const h = Math.max(24, Math.ceil(s.el.offsetHeight));
              if (Math.abs(s.cssH - h) >= 1) {
                s.cssH = h;
                s.slot.style.minHeight = `${h}px`;
                changed = true;
              }
            }
          }
          if (changed) requestCanvasPaint();
        })
      : null;

  const mountNativeHicSurfaces = () => {
    const els = Array.from(document.querySelectorAll("[data-hic-surface]"));
    for (const el of els) {
      const id = el.dataset.hicSurface;
      const kind = el.dataset.hicKind || "panel";
      const pinned = el.dataset.hicPinned || "";
      const isHud = kind === "hud-nav" || kind === "hud-dock";
      const s = {
        id,
        kind,
        pinned,
        isHud,
        el,
        slot: null,
        cssW: el.offsetWidth || 320,
        cssH: el.offsetHeight || 56,
        dragX: 0,
        dragY: 0,
        userScale: 1,
        detached: false,
        ox: 0,
        oy: 0,
        vx: 0,
        vy: 0,
        scale: 1,
        vscale: 0,
        rot: 0,
        vrot: 0,
        tiltX: 0,
        tiltY: 0,
        waveAmp: 0,
        wavePhase: 0,
        scanPos: -1,
        scanTone: "sapphire",
        crackAlpha: 0,
        crackTone: "ruby",
        cracks: [],
        lastRect: { left: 0, top: 0, width: 320, height: 120 },
        visible: false,
        snap: null,
        quineIdx: el.dataset.hicQuineCard != null ? Number(el.dataset.hicQuineCard) : -1
      };
      // Build deterministic internal fracture lines for Spock shatter visuals
      let seed = id.split("").reduce((a, c) => (a * 31 + c.charCodeAt(0)) >>> 0, 1337);
      const rnd = () => {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
        return seed / 4294967296;
      };
      for (let i = 0; i < 9; i++) {
        const cx = 0.25 + rnd() * 0.5;
        const cy = 0.25 + rnd() * 0.5;
        const ang = (i / 9) * Math.PI * 2 + (rnd() - 0.5) * 0.45;
        const len = 0.28 + rnd() * 0.34;
        const mx = cx + Math.cos(ang + 0.16) * len * 0.52;
        const my = cy + Math.sin(ang + 0.16) * len * 0.52;
        s.cracks.push([cx, cy, mx, my, cx + Math.cos(ang) * len, cy + Math.sin(ang) * len]);
      }

      if (nativeHtmlInCanvas) {
        if (!pinned) {
          const slot = document.createElement("div");
          slot.className = "hic-slot";
          slot.dataset.hicSlot = id;
          const rect = el.getBoundingClientRect();
          s.cssW = Math.max(60, Math.round(rect.width));
          s.cssH = Math.max(24, Math.ceil(rect.height));
          slot.style.minHeight = `${s.cssH}px`;
          el.parentNode.insertBefore(slot, el);
          s.slot = slot;
          el.style.width = `${s.cssW}px`;
        }
        el.setAttribute("drawable", "");
        worldCanvas.appendChild(el);
        if (pinned) syncSurfaceLayout(s);
        if (surfaceRO) surfaceRO.observe(el);
      }

      hicSurfaces.push(s);
      hicById.set(id, s);
      if (s.quineIdx >= 0) targetCardSurfaces[s.quineIdx] = s;
    }

    if (nativeHtmlInCanvas) {
      updateHicBadge(true);
      // Listen to Chrome's HTML-in-Canvas paint event
      on(worldCanvas, "paint", () => {
        paintRequested = false;
        world.paintCount++;
        // Refresh cached ElementImage snapshots for the 6 target cards so quine clones stay live!
        for (let i = 0; i < targetCardSurfaces.length; i++) {
          const ts = targetCardSurfaces[i];
          if (ts) {
            const cap = safeCapture(ts.el);
            if (cap) targetCardSnaps[i] = { img: cap, sz: safeDefaultSize(ts.el), w: ts.cssW, h: ts.cssH };
          }
        }
      });
      // Request paint on any DOM interaction inside the canvas
      for (const ev of ["input", "change", "keydown", "keyup", "focus", "blur", "click", "pointerdown", "pointerup"]) {
        on(worldCanvas, ev, () => requestCanvasPaint(), true);
      }
      requestCanvasPaint();
    }
  };

  mountNativeHicSurfaces();

  // ==========================================================================
  // 5. EFFECTS: SHOCKWAVES, SPARKS, SHATTERED HTML SHARDS, LIVE HTML QUINES
  // ==========================================================================
  const shockwaves = [];
  const sparks = [];
  const htmlShards = [];
  const quines = [];
  const filaments = [];
  let quineNextId = 1;

  const addShockwave = (x, y, maxR = 320, tone = world.tone, lineW = 2.6) => {
    shockwaves.push({ x, y, r: 10, maxR, tone, lineW, alpha: 0.95 });
    // Send physical blast impulse & wave ripple into ALL visible HTML-in-Canvas bodies — INCLUDING the in-canvas HUDs!
    for (const s of hicSurfaces) {
      if (!s.visible) continue;
      const cx = s.lastRect.left + s.lastRect.width * 0.5;
      const cy = s.lastRect.top + s.lastRect.height * 0.5;
      const dx = cx - x;
      const dy = cy - y;
      const d = Math.hypot(dx, dy) || 1;
      if (d < maxR * 1.65) {
        const k = 1 - d / (maxR * 1.65);
        s.waveAmp = Math.min(1.2, s.waveAmp + k * 0.85);
        s.vscale -= k * 0.42;
        const kick = (s.isHud ? 95 : 70) * k;
        s.vx += (dx / d) * kick;
        s.vy += (dy / d) * kick;
        s.vrot += ((dx >= 0 ? 1 : -1) * 0.35) * k;
      }
    }
  };

  const spawnSparks = (x, y, count = 20, tone = world.tone, speed = 340) => {
    for (let i = 0; i < count; i++) {
      const ang = Math.random() * Math.PI * 2;
      const spd = (0.28 + Math.random() * 0.95) * speed;
      sparks.push({
        x,
        y,
        vx: Math.cos(ang) * spd,
        vy: Math.sin(ang) * spd - 45,
        life: 0.55 + Math.random() * 0.65,
        maxLife: 1.2,
        size: 1.5 + Math.random() * 2.5,
        tone
      });
    }
  };

  // --- SHATTER A LIVE HTML SURFACE INTO REAL TEXTURED POLYGON SHARDS ---
  const shatterSurface = (s, impactX, impactY, tone = world.tone, power = 1.15) => {
    if (!s) return 0;
    const r = s.lastRect && s.lastRect.width > 20 ? s.lastRect : getSurfaceBaseRect(s);
    if (r.width < 20 || r.height < 20 || r.bottom < -40 || r.top > world.h + 40) return 0;

    // Recoil + wave + fracture seams on the live interactive surface
    const cx = r.left + r.width * 0.5;
    const cy = r.top + r.height * 0.5;
    const dxC = cx - impactX;
    const dyC = cy - impactY;
    const dC = Math.hypot(dxC, dyC) || 1;
    s.vx += (dxC / dC) * 160 * power;
    s.vy += (dyC / dC) * 120 * power;
    s.vrot += (Math.random() - 0.5) * 1.2 * power;
    s.vscale -= 0.75 * power;
    s.waveAmp = Math.min(1.3, s.waveAmp + 1.0 * power);
    s.crackAlpha = Math.min(1, s.crackAlpha + 0.92);
    s.crackTone = tone;

    if (!nativeHtmlInCanvas) {
      replayClass(s.el, "is-shattered-fallback", 560);
    }

    // Capture a LIVE GPU ElementImage snapshot of the HTML panel!
    const snap = safeCapture(s.el);
    const fullW = Math.max(20, s.el.offsetWidth || r.width);
    const fullH = Math.max(20, s.el.offsetHeight || r.height);
    const snippet = (s.el.innerText || "ULTRALANG").replace(/\s+/g, " ").trim().slice(0, 72);

    // Slice into jittered irregular crystal polygon grid (12-15 rich, readable shards per panel!)
    const cols = fullW > 520 ? 4 : 3;
    const rows = fullH > 260 ? 3 : 2;
    const cellW = fullW / cols;
    const cellH = fullH / rows;

    // Limit total active shards for locked 60fps & crisp visual clarity
    if (htmlShards.length > 32) htmlShards.splice(0, htmlShards.length - 20);

    let spawned = 0;
    for (let row = 0; row < rows; row++) {
      for (let col = 0; col < cols; col++) {
        const homeRelX = (col + 0.5) * cellW;
        const homeRelY = (row + 0.5) * cellH;
        const sx0 = r.left + homeRelX;
        const sy0 = r.top + homeRelY;
        const dx = sx0 - impactX;
        const dy = sy0 - impactY;
        const dist = Math.hypot(dx, dy) || 1;
        const falloff = Math.max(0.5, 1.3 - dist / 640);
        const blast = (195 + Math.random() * 205) * power * falloff;

        // Irregular 5-vertex crystalline shard polygon inside [-cellW/2, +cellW/2] x [-cellH/2, +cellH/2]
        const hw = cellW * 0.52;
        const hh = cellH * 0.52;
        const jx = (Math.random() - 0.5) * hw * 0.22;
        const jy = (Math.random() - 0.5) * hh * 0.22;
        const poly = [
          [-hw + Math.random() * hw * 0.14, -hh + Math.random() * hh * 0.14],
          [hw - Math.random() * hw * 0.14, -hh + Math.random() * hh * 0.18],
          [hw + jx * 0.35, jy],
          [hw - Math.random() * hw * 0.16, hh - Math.random() * hh * 0.14],
          [-hw + Math.random() * hw * 0.14, hh - Math.random() * hh * 0.16]
        ];

        htmlShards.push({
          surface: s,
          snap,
          snippet: snippet.slice((col * 11 + row * 7) % Math.max(1, snippet.length), (col * 11 + row * 7) % Math.max(1, snippet.length) + 18),
          fullW,
          fullH,
          w: cellW,
          h: cellH,
          poly,
          homeRelX,
          homeRelY,
          x: sx0,
          y: sy0,
          vx: (dx / dist) * blast + (Math.random() - 0.5) * 120,
          vy: (dy / dist) * blast - (70 + Math.random() * 110) * power,
          rot: (Math.random() - 0.5) * 0.22,
          vr: (Math.random() - 0.5) * 4.2 * power,
          scale: 0.94,
          tone,
          returning: false,
          age: 0,
          alpha: 0.98
        });
        spawned++;
      }
    }

    addShockwave(impactX, impactY, Math.max(240, r.width * 0.72), tone, 3.0);
    spawnSparks(impactX, impactY, 26, tone, 420);
    world.shake = Math.min(12, world.shake + 5.5 * power);
    return spawned;
  };

  const shatterNearestAt = (cx, cy, tone = world.tone, power = 1.1) => {
    let best = null;
    let bestD = Infinity;
    for (const s of hicSurfaces) {
      if (!s.visible || s.kind === "quine-card") continue;
      const r = s.lastRect;
      const sx = Math.max(r.left, Math.min(cx, r.left + r.width));
      const sy = Math.max(r.top, Math.min(cy, r.top + r.height));
      const d = Math.hypot(cx - sx, cy - sy);
      if (d < bestD) {
        bestD = d;
        best = s;
      }
    }
    // Scatter kinetic particle headline too
    for (let i = 0; i < textField.active; i++) {
      const dx = textField.x[i] - cx;
      const dy = textField.y[i] - cy;
      const d = Math.hypot(dx, dy);
      if (d < 220 && d > 0.1) {
        const f = (1 - d / 220) * 520 * power;
        textField.vx[i] += (dx / d) * f;
        textField.vy[i] += (dy / d) * f;
      }
    }
    if (best) shatterSurface(best, cx, cy, tone, power);
    else {
      addShockwave(cx, cy, 260, tone, 2.6);
      spawnSparks(cx, cy, 22, tone, 360);
    }
  };

  const healAllSurface = (tone = "emerald", resetBodies = false) => {
    for (const sh of htmlShards) sh.returning = true;
    for (const s of hicSurfaces) {
      s.crackAlpha = 0;
      s.waveAmp = Math.max(s.waveAmp, 0.35);
      if (resetBodies) {
        s.detached = false;
        s.dragX = 0;
        s.dragY = 0;
        s.userScale = 1;
        s.vx = 0;
        s.vy = 0;
        s.vrot = 0;
        if (!nativeHtmlInCanvas) s.el.style.transform = "";
      }
    }
    if (resetBodies && world.freeFloat) {
      world.freeFloat = false;
      const fb = $("dock-freefloat");
      if (fb) {
        fb.classList.remove("is-active");
        fb.setAttribute("aria-pressed", "false");
      }
    }
    addShockwave(world.w * 0.5, world.h * 0.42, Math.max(world.w, world.h) * 0.72, tone, 3.2);
    spawnSparks(world.w * 0.5, world.h * 0.42, 30, tone, 340);
    setHeader(null, resetBodies ? "WORLD REASSEMBLED & HUDS RE-DOCKED" : "HTML SHARDS REASSEMBLING · CRYSTAL LOCK");
  };

  // --- SELF-REPLICATING LIVE HTML QUINE CLONES (CAPTURE OF 6 REAL TARGET CARDS) ---
  const HASH_HEX = ["9a4e7c", "f18b2d", "3c6d91", "e40ab5", "72c81f", "5b94e0"];

  const spawnQuineClone = (x, y, targetIdx, gen = 1, parentId = 0, vx, vy) => {
    const idx = ((targetIdx % 6) + 6) % 6;
    const spec = TARGET_SPECS[idx];
    const maxQ = world.w < 720 ? 12 : 22;
    if (quines.length >= maxQ) {
      quines.sort((a, b) => a.age - b.age);
      quines.pop();
    }
    // Capture a fresh live HTML ElementImage snapshot of the real target card if available!
    let snapObj = targetCardSnaps[idx];
    const srcSurface = targetCardSurfaces[idx];
    if (nativeHtmlInCanvas && srcSurface) {
      const fresh = safeCapture(srcSurface.el);
      if (fresh) {
        snapObj = { img: fresh, sz: safeDefaultSize(srcSurface.el), w: srcSurface.cssW, h: srcSurface.cssH };
        targetCardSnaps[idx] = snapObj;
      }
    }

    const ang = Math.random() * Math.PI * 2;
    const spd = 48 + Math.random() * 58;
    const baseScale = Math.max(0.42, 0.66 - (gen - 1) * 0.07);
    const id = quineNextId++;
    const q = {
      id,
      parentId,
      targetIdx: idx,
      spec,
      hash: `b3:${HASH_HEX[(idx + gen) % HASH_HEX.length]}`,
      gen,
      snapObj,
      w: Math.round(142 * baseScale + 36),
      h: Math.round(64 * baseScale + 18),
      x,
      y,
      vx: vx !== undefined ? vx : Math.cos(ang) * spd,
      vy: vy !== undefined ? vy : Math.sin(ang) * spd,
      rot: (Math.random() - 0.5) * 0.24,
      vr: (Math.random() - 0.5) * 0.35,
      scale: 0.15,
      targetScale: 1,
      vscale: 3.4,
      age: 0,
      phase: Math.random() * Math.PI * 2
    };
    quines.push(q);
    world.totalMitosis++;
    if (parentId) {
      filaments.push({ aId: parentId, bId: id, color: spec.color, hash: q.hash, life: 1.0 });
      if (filaments.length > 28) filaments.shift();
    }
    if ($("quine-count-val")) $("quine-count-val").textContent = `${quines.length} live HTML tiles`;
    if ($("quine-gen-val")) $("quine-gen-val").textContent = `S2 == S3 · ×${world.totalMitosis}`;
    return q;
  };

  const splitQuineClone = (q) => {
    if (!q) return;
    const nextGen = Math.min(5, q.gen + 1);
    const nextT = (q.targetIdx + 1) % 6;
    const ang = Math.random() * Math.PI * 2;
    const sep = 105;
    spawnQuineClone(q.x + Math.cos(ang) * 20, q.y + Math.sin(ang) * 20, nextT, nextGen, q.id, Math.cos(ang) * sep, Math.sin(ang) * sep);
    spawnQuineClone(q.x - Math.cos(ang) * 20, q.y - Math.sin(ang) * 20, q.targetIdx, nextGen, q.id, -Math.cos(ang) * sep, -Math.sin(ang) * sep);
    q.vscale -= 2.2;
    addShockwave(q.x, q.y, 170, "sapphire", 2.2);
    spawnSparks(q.x, q.y, 16, "sapphire", 290);
    setHeader(null, `HTML QUINE MITOSIS · ${q.spec.full} → ${TARGET_SPECS[nextT].full}`);
  };

  const spawnQuineCascade = (cx, cy, count = 6) => {
    for (let i = 0; i < count; i++) {
      const idx = (world.targetIdx + i) % 6;
      const src = targetCardSurfaces[idx];
      let ox = cx;
      let oy = cy;
      if (src && src.visible) {
        ox = src.lastRect.left + src.lastRect.width * 0.5;
        oy = src.lastRect.top + src.lastRect.height * 0.5;
      }
      const ang = (i / count) * Math.PI * 2 + world.t * 0.4;
      const vx = Math.cos(ang) * (90 + (i % 3) * 28);
      const vy = -75 + Math.sin(ang) * 60;
      const parent = quines.length ? quines[i % quines.length].id : 0;
      spawnQuineClone(ox + Math.cos(ang) * 18, oy + Math.sin(ang) * 18, idx, 1 + (i % 2), parent, vx, vy);
    }
    addShockwave(cx, cy, 310, "sapphire", 2.6);
    spawnSparks(cx, cy, 24, "emerald", 320);
  };

  // ==========================================================================
  // 6. FULL-VIEWPORT 24-TILE HTML-IN-CANVAS CHAOS DST ENGINE
  // ==========================================================================
  const dstTiles = [];
  const dstArenaEl = $("dst-arena");
  const dstStripEl = $("dst-strip");

  const initDstTiles = () => {
    if (!nativeHtmlInCanvas || dstTiles.length === 24) return;
    for (let i = 0; i < 24; i++) {
      const el = document.createElement("div");
      el.className = "dst-cell is-dim";
      el.setAttribute("drawable", "");
      el.id = `hic-dst-cell-${i}`;
      el.innerHTML = `<span class="dst-cell-idx">#${i + 1}</span><span class="dst-cell-tag">skip</span>`;
      worldCanvas.appendChild(el);
      dstTiles.push({
        idx: i + 1,
        el,
        role: "skip", // skip | causalA | causalB | verified
        x: world.w * 0.5,
        y: world.h * 0.5,
        vx: 0,
        vy: 0,
        rot: 0,
        vr: 0,
        scale: 1,
        vscale: 0,
        tx: world.w * 0.5,
        ty: world.h * 0.5,
        tscale: 1,
        trot: 0,
        init: false
      });
    }
    if (dstStripEl) dstStripEl.style.display = "none";
    requestCanvasPaint();
  };

  const updateDstTilesFromHtml = (stripHtml, worldsMode, stepA, stepB, animateBlast) => {
    if (!nativeHtmlInCanvas) {
      if (dstStripEl) dstStripEl.innerHTML = stripHtml;
      return;
    }
    initDstTiles();
    const tmp = document.createElement("div");
    tmp.innerHTML = stripHtml;
    const parsed = Array.from(tmp.querySelectorAll(".dst-cell"));
    const ar = dstArenaEl ? dstArenaEl.getBoundingClientRect() : { left: 100, top: 300, width: 960, height: 220 };
    const acx = ar.left + ar.width * 0.5;
    const acy = ar.top + ar.height * 0.5;

    for (let i = 0; i < 24; i++) {
      const tile = dstTiles[i];
      const src = parsed[i];
      if (src) {
        tile.el.className = src.className;
        tile.el.innerHTML = src.innerHTML;
      }
      const isA = !worldsMode && i + 1 === stepA;
      const isB = !worldsMode && i + 1 === stepB;
      tile.role = worldsMode ? "verified" : isA ? "causalA" : isB ? "causalB" : "skip";

      if (!tile.init || Math.abs(tile.y - acy) > 520 || animateBlast) {
        tile.x = acx + ((i % 8) - 3.5) * 96;
        tile.y = acy + (Math.floor(i / 8) - 1) * 62;
        tile.init = true;
      }

      if (animateBlast && !worldsMode && tile.role === "skip") {
        // PHYSICALLY BLAST ALL 22 SKIPPED REAL HTML TILES INTO TUMBLING ZERO-G DEBRIS!
        const ang = (i / 24) * Math.PI * 2 + (Math.random() - 0.5) * 0.25;
        const spd = 210 + (i % 5) * 48;
        tile.vx = Math.cos(ang) * spd;
        tile.vy = Math.sin(ang) * spd * 0.65;
        tile.vr = (Math.random() - 0.5) * 3.6;
        tile.tscale = 0.86;
      } else if (animateBlast && worldsMode) {
        tile.vx *= 0.2;
        tile.vy *= 0.2;
        tile.vr = 0;
        tile.tscale = 1.0;
        tile.trot = 0;
      }
    }
    requestCanvasPaint();
  };

  // ==========================================================================
  // 7. SCROLL & CHAPTER CHOREOGRAPHY
  // ==========================================================================
  const chapters = Array.from(document.querySelectorAll(".chapter[data-chapter]"));
  const navLinks = Array.from(document.querySelectorAll(".nav-links a[data-nav-ch]"));
  const navProgress = $("nav-progress");

  const CHAPTER_CONFIG = [
    { headline: "ULTRALANG", tone: "sapphire", mode: "ring" },
    { headline: "SPOCK PROOF", tone: "emerald", mode: "ring" },
    { headline: "6 TARGETS", tone: "sapphire", mode: "wave" },
    { headline: "24 → 2 DST", tone: "ruby", mode: "snap" },
    { headline: "WASM STUDIO", tone: "emerald", mode: "grid" },
    { headline: "ZERO DEPS", tone: "violet", mode: "ring" }
  ];

  const activateChapter = (chIdx, force = false) => {
    if (chIdx === world.chapter && !force) return;
    world.chapter = chIdx;
    // Cleanly clear leftover shards from previous chapters so each stage opens pristine!
    if (!force && htmlShards.length) htmlShards.length = 0;
    const cfg = CHAPTER_CONFIG[chIdx] || CHAPTER_CONFIG[0];
    const tone = chIdx === 1 ? (world.spockSafe ? "emerald" : "ruby") : cfg.tone;
    const headline = chIdx === 1 && !world.spockSafe ? "AUTH BUG!" : cfg.headline;
    world.tone = tone;
    setParticleHeadline(headline, tone, !force && chIdx > 0);
    sinkLayout(ambSink, cfg.mode);
    navLinks.forEach((a) => a.classList.toggle("is-active", Number(a.dataset.navCh) === chIdx));
    if (chIdx === 2 && quines.length < 6) {
      spawnQuineCascade(world.w * 0.5, Math.min(220, world.h * 0.28), 6);
    }
  };

  const updateScrollAndChapter = () => {
    const sy = window.scrollY || 0;
    const maxS = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
    world.scrollP = Math.max(0, Math.min(1, sy / maxS));
    if (navProgress) navProgress.style.transform = `scaleX(${world.scrollP.toFixed(4)})`;

    const mid = window.innerHeight * 0.42;
    let best = 0;
    let bestDist = Infinity;
    for (const sec of chapters) {
      const r = sec.getBoundingClientRect();
      const ch = Number(sec.dataset.chapter || 0);
      if (r.top <= mid && r.bottom >= mid * 0.35) {
        best = ch;
        bestDist = 0;
        break;
      }
      const d = Math.abs(r.top - mid);
      if (d < bestDist) {
        bestDist = d;
        best = ch;
      }
    }
    activateChapter(best, false);
  };
  on(window, "scroll", updateScrollAndChapter, { passive: true });

  // Reveal observer
  const reveals = document.querySelectorAll(".reveal");
  reveals.forEach((el) => el.classList.add("is-visible"));

  // ==========================================================================
  // 8. DIRECT MANIPULATION WORLD INTERACTION (DRAG/FLING/RESIZE ANY HUD OR PANEL!)
  // ==========================================================================
  const dragState = {
    body: null,       // hicSurface or dstTile
    isDstTile: false,
    mode: "move",     // "move" | "resize"
    startX: 0,
    startY: 0,
    origDragX: 0,
    origDragY: 0,
    origScale: 1,
    vx: 0,
    vy: 0,
    moved: false
  };

  const isInteractiveControl = (target) => {
    if (!target || !target.closest) return false;
    if (target.closest(".hic-grip")) return false;
    return !!target.closest("button, a, input, textarea, select, label, [role='tab']");
  };

  const findSurfaceUnderPoint = (cx, cy) => {
    // Check in reverse draw order: HUDs first, then page panels!
    const ordered = [
      ...hicSurfaces.filter((s) => s.isHud),
      ...hicSurfaces.filter((s) => !s.isHud)
    ].reverse();
    // Wait: HUDs should be checked FIRST!
    const huds = hicSurfaces.filter((s) => s.isHud && s.visible);
    for (let i = huds.length - 1; i >= 0; i--) {
      const s = huds[i];
      const r = s.lastRect;
      if (cx >= r.left && cx <= r.left + r.width && cy >= r.top && cy <= r.top + r.height) return s;
    }
    const others = hicSurfaces.filter((s) => !s.isHud && s.visible);
    for (let i = others.length - 1; i >= 0; i--) {
      const s = others[i];
      const r = s.lastRect;
      if (cx >= r.left && cx <= r.left + r.width && cy >= r.top && cy <= r.top + r.height) return s;
    }
    return null;
  };

  const findDstTileUnderPoint = (cx, cy) => {
    if (!nativeHtmlInCanvas || dstTiles.length !== 24) return null;
    for (let i = dstTiles.length - 1; i >= 0; i--) {
      const t = dstTiles[i];
      const hw = ((t.el.offsetWidth || 78) * t.scale) * 0.55;
      const hh = ((t.el.offsetHeight || 54) * t.scale) * 0.55;
      if (Math.abs(cx - t.x) <= hw && Math.abs(cy - t.y) <= hh) return t;
    }
    return null;
  };

  const applyFallbackBodyTransform = (s) => {
    if (nativeHtmlInCanvas || !s || !s.el) return;
    if (Math.abs(s.dragX) > 0.2 || Math.abs(s.dragY) > 0.2 || Math.abs(s.rot) > 0.002 || Math.abs(s.userScale - 1) > 0.005) {
      const baseTx = s.id === "hud-dock" ? "translateX(-50%) " : "";
      s.el.style.transform = `${baseTx}translate3d(${s.dragX.toFixed(1)}px, ${s.dragY.toFixed(1)}px, 0) rotate(${s.rot.toFixed(3)}rad) scale(${s.userScale.toFixed(3)})`;
    } else if (!s.hoveredFallback) {
      s.el.style.transform = "";
    }
  };

  on(
    window,
    "pointermove",
    (e) => {
      const nx = e.clientX;
      const ny = e.clientY;
      const dx = nx - (world.ptr.lastX < -100 ? nx : world.ptr.lastX);
      const dy = ny - (world.ptr.lastY < -100 ? ny : world.ptr.lastY);
      world.ptr.vx = dx;
      world.ptr.vy = dy;
      world.ptr.x = nx;
      world.ptr.y = ny;
      world.ptr.lastX = nx;
      world.ptr.lastY = ny;

      // Active drag or resize of ANY HUD, panel, or Chaos DST tile!
      if (dragState.body) {
        dragState.moved = true;
        dragState.vx = dragState.vx * 0.55 + dx * 28;
        dragState.vy = dragState.vy * 0.55 + dy * 28;
        if (dragState.isDstTile) {
          dragState.body.x = nx;
          dragState.body.y = ny;
          dragState.body.vx = dragState.vx * 0.65;
          dragState.body.vy = dragState.vy * 0.65;
        } else if (dragState.mode === "resize") {
          const distDelta = (nx - dragState.startX + (ny - dragState.startY)) / 420;
          dragState.body.userScale = Math.max(0.58, Math.min(1.32, dragState.origScale + distDelta));
          dragState.body.detached = true;
          applyFallbackBodyTransform(dragState.body);
        } else {
          dragState.body.dragX = dragState.origDragX + (nx - dragState.startX);
          dragState.body.dragY = dragState.origDragY + (ny - dragState.startY);
          dragState.body.rot = Math.max(-0.14, Math.min(0.14, dx * 0.008));
          dragState.body.detached = true;
          applyFallbackBodyTransform(dragState.body);
        }
        requestCanvasPaint();
        return;
      }

      // Mode B fallback subtle 3D tilt on hovered surface (when not moved)
      if (!nativeHtmlInCanvas && !prefersReduced()) {
        for (const s of hicSurfaces) {
          if (s.kind === "playground" || s.detached) continue;
          const r = s.el.getBoundingClientRect();
          if (nx >= r.left && nx <= r.right && ny >= r.top && ny <= r.bottom) {
            s.hoveredFallback = true;
            const rx = ((ny - (r.top + r.height * 0.5)) / (r.height * 0.5)) * -2.0;
            const ry = ((nx - (r.left + r.width * 0.5)) / (r.width * 0.5)) * 2.0;
            const baseTx = s.id === "hud-dock" ? "translateX(-50%) " : "";
            s.el.style.transform = `${baseTx}perspective(1100px) rotateX(${rx.toFixed(2)}deg) rotateY(${ry.toFixed(2)}deg)`;
          } else if (s.hoveredFallback) {
            s.hoveredFallback = false;
            s.el.style.transform = "";
          }
        }
      }

      // Drag-slice live HTML shards if dragging across open canvas sky
      if (world.ptr.down && e.target === worldCanvas) {
        world.ptr.dragDist += Math.hypot(dx, dy);
        if (world.ptr.dragDist > 110) {
          world.ptr.dragDist = 0;
          shatterNearestAt(nx, ny, world.tone, 0.72);
        }
      }
    },
    { passive: true }
  );

  on(
    window,
    "pointerdown",
    (e) => {
      if (e.button !== 0) return;
      world.ptr.down = true;
      world.ptr.dragDist = 0;
      const cx = e.clientX;
      const cy = e.clientY;

      // 1. Let real interactive buttons/links/inputs/textareas work 100% natively!
      if (isInteractiveControl(e.target)) return;

      // 2. Check if user grabbed ANY in-canvas HUD or panel (via .hic-grip or any non-button card area!)
      let grabbed = null;
      const gripEl = e.target && e.target.closest ? e.target.closest("[data-hic-surface]") : null;
      if (gripEl) grabbed = hicById.get(gripEl.dataset.hicSurface);
      if (!grabbed) grabbed = findSurfaceUnderPoint(cx, cy);

      if (grabbed && grabbed.kind !== "quine-card") {
        const r = grabbed.lastRect;
        const nearBottomRight =
          !grabbed.isHud &&
          cx >= r.left + r.width - 28 &&
          cy >= r.top + r.height - 28;
        dragState.body = grabbed;
        dragState.isDstTile = false;
        dragState.mode = nearBottomRight ? "resize" : "move";
        dragState.startX = cx;
        dragState.startY = cy;
        dragState.origDragX = grabbed.dragX;
        dragState.origDragY = grabbed.dragY;
        dragState.origScale = grabbed.userScale;
        dragState.vx = 0;
        dragState.vy = 0;
        dragState.moved = false;
        grabbed.vx = 0;
        grabbed.vy = 0;
        grabbed.vrot = 0;
        if (e.cancelable && e.target && e.target.closest && e.target.closest(".hic-grip")) {
          e.preventDefault();
        }
        setHeader(null, `GRABBED IN-CANVAS ${grabbed.isHud ? "HUD" : "PANEL"} · ${grabbed.id.toUpperCase()}`);
        return;
      }

      // 3. Check if user grabbed one of the 24 real HTML Chaos DST tiles!
      const dstTile = findDstTileUnderPoint(cx, cy);
      if (dstTile) {
        dragState.body = dstTile;
        dragState.isDstTile = true;
        dragState.mode = "move";
        dragState.startX = cx;
        dragState.startY = cy;
        dragState.vx = 0;
        dragState.vy = 0;
        dragState.moved = false;
        setHeader(null, `GRABBED LIVE HTML DST TILE #${dstTile.idx}`);
        return;
      }

      // 4. Check if user clicked a floating HTML Quine Clone -> MITOSIS SPLIT!
      for (let i = quines.length - 1; i >= 0; i--) {
        const q = quines[i];
        if (Math.abs(cx - q.x) <= q.w * 0.56 && Math.abs(cy - q.y) <= q.h * 0.62) {
          splitQuineClone(q);
          return;
        }
      }

      // 5. Open canvas click -> slice & shatter the nearest visible live HTML surface!
      const isDirectCanvas =
        e.target === worldCanvas ||
        e.target === document.body ||
        e.target === document.documentElement ||
        (e.target.closest && e.target.closest(".sky-stage"));
      if (isDirectCanvas) {
        shatterNearestAt(cx, cy, world.tone, 1.05);
      }
    },
    true
  );

  on(
    window,
    "pointerup",
    () => {
      world.ptr.down = false;
      if (dragState.body) {
        if (!dragState.isDstTile && dragState.mode === "move" && dragState.moved) {
          // Fling the HUD or panel with real physical momentum!
          dragState.body.vx = Math.max(-720, Math.min(720, dragState.vx * 0.72));
          dragState.body.vy = Math.max(-720, Math.min(720, dragState.vy * 0.72));
          dragState.body.vrot = Math.max(-1.6, Math.min(1.6, dragState.vx * 0.0014));
          spawnSparks(world.ptr.x, world.ptr.y, 10, "sapphire", 200);
        }
        dragState.body = null;
        dragState.isDstTile = false;
      }
    },
    { passive: true }
  );

  // ==========================================================================
  // 9. MAIN 60FPS COSMIC + HTML-IN-CANVAS RENDER LOOP (`createCosmic`)
  // ==========================================================================
  const drawRoundedRect = (ctx, x, y, w, h, r) => {
    const rad = Math.min(r, w * 0.5, h * 0.5);
    ctx.beginPath();
    ctx.moveTo(x + rad, y);
    ctx.arcTo(x + w, y, x + w, y + h, rad);
    ctx.arcTo(x + w, y + h, x, y + h, rad);
    ctx.arcTo(x, y + h, x, y, rad);
    ctx.arcTo(x, y, x + w, y, rad);
    ctx.closePath();
  };

  const drawPlasmaArc = (ctx, ax, ay, bx, by, t, alpha = 1) => {
    ctx.save();
    ctx.globalAlpha = alpha;
    for (let pass = 0; pass < 2; pass++) {
      ctx.beginPath();
      ctx.moveTo(ax, ay);
      const segs = 12;
      const dx = bx - ax;
      const dy = by - ay;
      const len = Math.hypot(dx, dy) || 1;
      const nx = -dy / len;
      const ny = dx / len;
      for (let i = 1; i < segs; i++) {
        const f = i / segs;
        const env = Math.sin(f * Math.PI);
        const jit =
          (Math.sin(t * 28 + i * 2.3 + pass * 1.9) * 14 +
            Math.cos(t * 41 - i * 3.1) * 7) *
          env;
        ctx.lineTo(ax + dx * f + nx * jit, ay + dy * f + ny * jit);
      }
      ctx.lineTo(bx, by);
      const g = stops(ctx.createLinearGradient(ax, ay, bx, by), [
        [0, "#38bdf8"],
        [0.5, "#f8fafc"],
        [1, "#fb7185"]
      ]);
      ctx.strokeStyle = g;
      ctx.lineWidth = pass === 0 ? 5.5 : 2.1;
      ctx.globalAlpha = alpha * (pass === 0 ? 0.34 : 0.96);
      ctx.stroke();
    }
    ctx.restore();
  };

  const drawSingleHicSurface = (ctx, s, dt) => {
    const base = getSurfaceBaseRect(s);
    const visible =
      s.isHud ||
      (base.top + base.height + s.dragY > -260 &&
        base.top + s.dragY < world.h + 260 &&
        base.width > 10 &&
        base.height > 10);
    s.visible = visible;

    if (!visible) {
      safeClearGeometry(s.el);
      return;
    }

    // Keep element width synced with slot/viewport
    if (s.pinned || Math.abs(s.cssW - Math.round(base.width)) >= 2) {
      syncSurfaceLayout(s);
    }

    const w = s.el.offsetWidth || s.cssW || base.width;
    const h = s.el.offsetHeight || s.cssH || base.height;
    const isBeingDragged = dragState.body === s && !dragState.isDstTile;

    if (!isBeingDragged) {
      if (world.freeFloat) {
        // ZERO-G INTERACTIVE WORLD: every HUD & panel floats, rotates gently, and bounces off edges!
        s.detached = true;
        s.vy += (world.reverseGravity ? -48 : 0) * dt;
        s.dragX += s.vx * dt;
        s.dragY += s.vy * dt;
        s.rot += s.vrot * dt;
        s.vx *= Math.pow(0.92, dt);
        s.vy *= Math.pow(0.92, dt);
        s.vrot *= Math.pow(0.88, dt);
        // Gentle orbital buoyancy so panels feel alive in zero-G
        s.vx += Math.sin(world.t * 0.8 + s.id.length) * 14 * dt;
        s.vy += Math.cos(world.t * 0.7 + s.id.charCodeAt(0)) * 12 * dt;
        // Soft viewport wall bounce (account for rotation so every HUD button stays 100% onscreen!)
        const curX = base.left + (base.width - w) * 0.5 + s.dragX;
        const curY = base.top + s.dragY;
        const rotPadX = Math.abs(Math.sin(s.rot)) * h * 0.5 + 16;
        const rotPadY = Math.abs(Math.sin(s.rot)) * w * 0.5 + 16;
        const mx = Math.min(80, rotPadX);
        const my = Math.min(90, rotPadY);
        if (curX < mx) { s.dragX += mx - curX; s.vx = Math.abs(s.vx) * 0.75 + 22; }
        if (curX + w > world.w - mx) { s.dragX -= curX + w - (world.w - mx); s.vx = -Math.abs(s.vx) * 0.75 - 22; }
        if (curY < my) { s.dragY += my - curY; s.vy = Math.abs(s.vy) * 0.75 + 20; }
        if (curY + h > world.h - my) { s.dragY -= curY + h - (world.h - my); s.vy = -Math.abs(s.vy) * 0.75 - 20; }
        s.rot = Math.max(-0.14, Math.min(0.14, s.rot));
        [s.ox, s.vx] = [0, s.vx];
        [s.oy, s.vy] = [0, s.vy];
      } else if (s.detached) {
        // User dragged/flung this HUD or panel: coast with friction & bounce softly off walls, then rest where placed!
        s.dragX += s.vx * dt;
        s.dragY += s.vy * dt;
        s.vx *= Math.pow(0.06, dt);
        s.vy *= Math.pow(0.06, dt);
        if (Math.abs(s.vx) < 2) s.vx = 0;
        if (Math.abs(s.vy) < 2) s.vy = 0;
        const curX = base.left + (base.width - w) * 0.5 + s.dragX;
        const curY = base.top + s.dragY;
        if (curX < 10) { s.dragX += 10 - curX; s.vx = Math.abs(s.vx) * 0.5; }
        if (curX + w > world.w - 10) { s.dragX -= curX + w - (world.w - 10); s.vx = -Math.abs(s.vx) * 0.5; }
        if (s.isHud) {
          if (curY < 8) { s.dragY += 8 - curY; s.vy = Math.abs(s.vy) * 0.5; }
          if (curY + h > world.h - 8) { s.dragY -= curY + h - (world.h - 8); s.vy = -Math.abs(s.vy) * 0.5; }
        }
        [s.rot, s.vrot] = cosmicSpring(s.rot, 0, s.vrot, dt, 180, 18);
        s.ox = 0;
        s.oy = 0;
      } else {
        // Docked spring physics (responds to shockwaves & snaps cleanly back to rest!)
        [s.ox, s.vx] = cosmicSpring(s.ox, 0, s.vx, dt, 220, 22);
        [s.oy, s.vy] = cosmicSpring(s.oy, 0, s.vy, dt, 220, 22);
        [s.rot, s.vrot] = cosmicSpring(s.rot, 0, s.vrot, dt, 240, 22);
      }
      [s.scale, s.vscale] = cosmicSpring(s.scale, s.userScale, s.vscale, dt, 260, 24);
    } else {
      s.scale = s.userScale;
    }

    s.waveAmp *= Math.pow(0.08, dt);
    if (s.waveAmp < 0.004) s.waveAmp = 0;
    s.wavePhase += dt * 11;

    const drawX = base.left + (base.width - w) * 0.5 + s.dragX + s.ox;
    const drawY = base.top + s.dragY + s.oy;
    s.lastRect = {
      left: drawX,
      top: drawY,
      width: w * s.scale,
      height: h * s.scale,
      right: drawX + w * s.scale,
      bottom: drawY + h * s.scale
    };

    const cx = drawX + w * 0.5;
    const cy = drawY + h * 0.5;
    let targetTiltX = 0;
    let targetTiltY = 0;
    const hovered =
      world.ptr.x >= drawX &&
      world.ptr.x <= drawX + w &&
      world.ptr.y >= drawY &&
      world.ptr.y <= drawY + h;
    if (hovered && s.kind !== "playground" && !isBeingDragged && !prefersReduced()) {
      targetTiltX = ((world.ptr.x - cx) / Math.max(1, w * 0.5)) * 0.01;
      targetTiltY = ((world.ptr.y - cy) / Math.max(1, h * 0.5)) * 0.01;
    }
    s.tiltX += (targetTiltX - s.tiltX) * Math.min(1, dt * 10);
    s.tiltY += (targetTiltY - s.tiltY) * Math.min(1, dt * 10);

    const pal = PALETTES[s.crackAlpha > 0.2 ? s.crackTone : world.tone] || PALETTES.sapphire;
    const cornerR = s.kind === "hud-dock" ? 999 : s.kind === "hud-nav" ? 18 : s.kind === "quine-card" ? 14 : 22;

    ctx.save();
    ctx.translate(drawX + w * 0.5, drawY + h * 0.5);
    ctx.rotate(s.rot);
    ctx.transform(1, s.tiltY, s.tiltX, 1, 0, 0);
    ctx.scale(s.scale, s.scale);
    ctx.translate(-w * 0.5, -h * 0.5);

    // 1. Ambient luminous backdrop halo behind the HTML-in-Canvas body
    ctx.save();
    ctx.shadowColor = isBeingDragged
      ? "rgba(56, 189, 248, 0.58)"
      : `rgba(${pal.rgb}, ${hovered || s.isHud ? 0.3 : 0.16})`;
    ctx.shadowBlur = isBeingDragged ? 40 : hovered || s.isHud ? 32 : 22;
    ctx.shadowOffsetY = isBeingDragged ? 18 : 10;
    drawRoundedRect(ctx, 2, 2, w - 4, h - 4, cornerR);
    ctx.fillStyle = "rgba(4, 10, 24, 0.58)";
    ctx.fill();
    ctx.restore();

    // 2. Capture the canonical DOMMatrix BEFORE any strip slicing so hit-testing stays 100% pixel-exact!
    const canonicalMatrix = ctx.getTransform();
    s.canonicalMatrix = canonicalMatrix;

    // 3. Draw the REAL LIVE HTML ELEMENT via Chrome's native `ctx.drawElementImage`!
    //    CRITICAL: For mesh-wave strip slicing, ALWAYS draw from a captured `ElementImage`
    //    snapshot so we NEVER narrow the live element's hit-test box to a single strip!
    try {
      if (s.waveAmp > 0.025 && !prefersReduced()) {
        const waveSnap = safeCapture(s.el);
        if (waveSnap) {
          const strips = 14;
          const srcH = h / strips;
          const dstH = h / strips;
          for (let i = 0; i < strips; i++) {
            const wave = Math.sin(s.wavePhase + i * 0.58) * s.waveAmp * 8.5;
            ctx.drawElementImage(
              waveSnap,
              0,
              i * srcH,
              w,
              srcH + 0.6,
              wave,
              i * dstH,
              w,
              dstH + 0.6
            );
          }
        } else {
          ctx.drawElementImage(s.el, 0, 0, w, h);
        }
      } else {
        ctx.drawElementImage(s.el, 0, 0, w, h);
      }
      world.drawElementCalls++;
      world.drawnSurfacesThisFrame++;
    } catch {
      // Defensive fallback if an element hasn't finished first layout paint yet
    }

    // 4. Sync native browser hit-testing, hover, focus, and <textarea> caret geometry!
    safeUpdateGeometry(s.el, canonicalMatrix);

    // 5. Interactive grab border + corner resize handle cue + hover sheen
    if (isBeingDragged || s.detached) {
      ctx.save();
      drawRoundedRect(ctx, 1, 1, w - 2, h - 2, cornerR);
      ctx.strokeStyle = isBeingDragged ? "rgba(56, 189, 248, 0.92)" : "rgba(167, 139, 250, 0.42)";
      ctx.lineWidth = isBeingDragged ? 2.2 : 1.3;
      if (!isBeingDragged && s.detached) ctx.setLineDash([6, 4]);
      ctx.stroke();
      ctx.restore();
    }

    if (hovered && !s.isHud && s.kind !== "quine-card") {
      // Subtle bottom-right resize bracket cue so users see panels are scalable in-world!
      ctx.save();
      ctx.strokeStyle = "rgba(125, 211, 252, 0.65)";
      ctx.lineWidth = 2;
      ctx.lineCap = "round";
      ctx.beginPath();
      ctx.moveTo(w - 18, h - 7);
      ctx.lineTo(w - 7, h - 7);
      ctx.lineTo(w - 7, h - 18);
      ctx.stroke();
      ctx.restore();
    }

    if (hovered && s.kind !== "playground") {
      const lx = world.ptr.x - drawX;
      const ly = world.ptr.y - drawY;
      const sg = stops(ctx.createRadialGradient(lx, ly, 4, lx, ly, Math.max(w, h) * 0.45), [
        [0, `rgba(${pal.rgb}, 0.14)`],
        [1, "rgba(0,0,0,0)"]
      ]);
      ctx.save();
      drawRoundedRect(ctx, 0, 0, w, h, cornerR);
      ctx.clip();
      ctx.fillStyle = sg;
      ctx.fillRect(0, 0, w, h);
      ctx.restore();
    }

    if (s.scanPos >= 0) {
      s.scanPos += dt * 1.45;
      if (s.scanPos > 1.2) {
        s.scanPos = -1;
      } else {
        const sy = s.scanPos * h;
        const scPal = PALETTES[s.scanTone] || PALETTES.emerald;
        ctx.save();
        drawRoundedRect(ctx, 0, 0, w, h, 22);
        ctx.clip();
        const sg = stops(ctx.createLinearGradient(0, sy - 38, 0, sy + 12), [
          [0, "rgba(0,0,0,0)"],
          [0.75, `rgba(${scPal.rgb}, 0.28)`],
          [1, scPal.core]
        ]);
        ctx.fillStyle = sg;
        ctx.fillRect(0, sy - 38, w, 50);
        ctx.restore();
      }
    }

    if (s.crackAlpha > 0.02) {
      const cPal = PALETTES[s.crackTone] || PALETTES.ruby;
      ctx.save();
      drawRoundedRect(ctx, 1, 1, w - 2, h - 2, 22);
      ctx.clip();
      ctx.strokeStyle = `rgba(${cPal.rgb}, ${(s.crackAlpha * 0.85).toFixed(3)})`;
      ctx.lineWidth = 1.6;
      ctx.beginPath();
      for (const [x1, y1, mx, my, x2, y2] of s.cracks) {
        ctx.moveTo(x1 * w, y1 * h);
        ctx.lineTo(mx * w, my * h);
        ctx.lineTo(x2 * w, y2 * h);
      }
      ctx.stroke();
      ctx.strokeStyle = `rgba(${cPal.rgb}, ${(s.crackAlpha * 0.55).toFixed(3)})`;
      ctx.lineWidth = 2.4;
      drawRoundedRect(ctx, 1, 1, w - 2, h - 2, 22);
      ctx.stroke();
      ctx.restore();
    }

    ctx.restore();
  };

  const drawDstCanvasTiles = (ctx, dt) => {
    if (!nativeHtmlInCanvas || dstTiles.length !== 24 || !dstArenaEl) return;
    const ar = dstArenaEl.getBoundingClientRect();
    const visible = ar.bottom > -280 && ar.top < world.h + 280;
    if (!visible) {
      for (const tile of dstTiles) safeClearGeometry(tile.el);
      return;
    }

    const isMobile = world.w < 720;
    const cols = isMobile ? 4 : world.w < 960 ? 6 : 8;
    const rows = Math.ceil(24 / cols);
    const padX = isMobile ? 10 : 18;
    const padY = 16;
    const cellW = (ar.width - padX * 2) / cols;
    const cellH = Math.max(54, (ar.height - padY * 2) / rows);
    const acx = ar.left + ar.width * 0.5;
    const acy = ar.top + ar.height * 0.5;

    let posA = null;
    let posB = null;

    // First draw tumbling 22 skipped debris tiles, THEN draw the 2 foreground causal tiles on top!
    const ordered = [...dstTiles].sort((a, b) => {
      const pa = a.role === "causalA" || a.role === "causalB" ? 1 : 0;
      const pb = b.role === "causalA" || b.role === "causalB" ? 1 : 0;
      return pa - pb;
    });

    for (const tile of ordered) {
      const i = tile.idx - 1;
      const col = i % cols;
      const row = Math.floor(i / cols);
      const gridX = ar.left + padX + (col + 0.5) * cellW;
      const gridY = ar.top + padY + (row + 0.5) * cellH;

      if (world.dstMode === "worlds") {
        // Snap all 24 real HTML tiles back into a glowing emerald lattice!
        tile.tx = gridX;
        tile.ty = gridY;
        tile.tscale = 1.0;
        tile.trot = 0;
        [tile.x, tile.vx] = cosmicSpring(tile.x, tile.tx, tile.vx, dt, 160, 18);
        [tile.y, tile.vy] = cosmicSpring(tile.y, tile.ty, tile.vy, dt, 160, 18);
        tile.rot *= Math.pow(0.04, dt);
        [tile.scale, tile.vscale] = cosmicSpring(tile.scale, tile.tscale, tile.vscale, dt, 180, 18);
      } else if (tile.role === "causalA" || tile.role === "causalB") {
        // Magnetize #8 NET and #16 DISK to foreground center stage!
        const sep = Math.min(ar.width * 0.26, isMobile ? 96 : 195);
        tile.tx = acx + (tile.role === "causalA" ? -sep : sep);
        tile.ty = acy + Math.sin(world.t * 2.6 + (tile.role === "causalA" ? 0 : Math.PI)) * 6;
        tile.tscale = isMobile ? 1.24 : 1.46;
        [tile.x, tile.vx] = cosmicSpring(tile.x, tile.tx, tile.vx, dt, 145, 16);
        [tile.y, tile.vy] = cosmicSpring(tile.y, tile.ty, tile.vy, dt, 145, 16);
        tile.rot += (0 - tile.rot) * Math.min(1, dt * 8);
        [tile.scale, tile.vscale] = cosmicSpring(tile.scale, tile.tscale, tile.vscale, dt, 170, 17);
        if (tile.role === "causalA") posA = { x: tile.x, y: tile.y };
        if (tile.role === "causalB") posB = { x: tile.x, y: tile.y };
      } else {
        // 22 skipped real HTML tiles float & tumble visibly as zero-gravity debris around the arena!
        const orbAng = (i / 22) * Math.PI * 2 + world.t * (0.34 + (i % 4) * 0.05) * (i % 2 ? 1 : -1);
        const rx = Math.min(world.w * 0.43, Math.max(ar.width * 0.36, isMobile ? 140 : 385)) + (i % 3) * 44;
        const ry = Math.max(ar.height * 0.38, 86) + (i % 3) * 28;
        const ox = acx + Math.cos(orbAng) * rx;
        const oy = acy + Math.sin(orbAng) * ry + (world.reverseGravity ? -45 : 0);
        // Gentle orbital attraction + zero-G drift
        tile.vx += (ox - tile.x) * 2.1 * dt;
        tile.vy += (oy - tile.y) * 2.1 * dt;
        tile.vx *= Math.pow(0.45, dt);
        tile.vy *= Math.pow(0.45, dt);
        tile.x += tile.vx * dt;
        tile.y += tile.vy * dt;
        tile.rot += (tile.vr || (i % 2 ? 0.55 : -0.55)) * dt;
        tile.vr *= Math.pow(0.7, dt);
        [tile.scale, tile.vscale] = cosmicSpring(tile.scale, 0.86, tile.vscale, dt, 120, 16);
      }

      const tw = tile.el.offsetWidth || (isMobile ? 54 : 78);
      const th = tile.el.offsetHeight || (isMobile ? 44 : 54);
      ctx.save();
      ctx.translate(tile.x, tile.y);
      ctx.rotate(tile.rot);
      ctx.scale(tile.scale, tile.scale);
      ctx.globalAlpha = tile.role === "skip" && world.dstMode === "crash" ? 0.9 : 1;

      if (tile.role === "causalA" || tile.role === "causalB" || tile.role === "verified") {
        const glowColor =
          tile.role === "causalA"
            ? "rgba(56,189,248,0.55)"
            : tile.role === "causalB"
              ? "rgba(251,113,133,0.58)"
              : "rgba(52,211,153,0.4)";
        ctx.shadowColor = glowColor;
        ctx.shadowBlur = 24;
      }

      try {
        ctx.drawElementImage(tile.el, -tw * 0.5, -th * 0.5, tw, th);
        world.drawElementCalls++;
        world.drawnSurfacesThisFrame++;
      } catch {}
      ctx.restore();
    }

    // Draw crackling high-voltage plasma arc between causal HTML tiles #8 NET and #16 DISK!
    if (world.dstMode === "crash" && posA && posB) {
      drawPlasmaArc(ctx, posA.x + 36, posA.y, posB.x - 36, posB.y, world.t, 1);
      // Label pill above the arc
      const mx = (posA.x + posB.x) * 0.5;
      const my = (posA.y + posB.y) * 0.5 - 32;
      ctx.save();
      ctx.font = '700 11px "SF Mono", ui-monospace, monospace';
      const txt = `CAUSAL SINGULARITY · #${world.dstStepA} NET ⟷ #${world.dstStepB} DISK`;
      const tw = ctx.measureText(txt).width + 20;
      drawRoundedRect(ctx, mx - tw * 0.5, my - 12, tw, 24, 999);
      ctx.fillStyle = "rgba(6, 14, 32, 0.88)";
      ctx.fill();
      ctx.strokeStyle = "rgba(56, 189, 248, 0.5)";
      ctx.lineWidth = 1;
      ctx.stroke();
      ctx.fillStyle = "#e0f7ff";
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(txt, mx, my);
      ctx.restore();
    }
  };

  const drawFloatingHtmlQuines = (ctx, dt) => {
    const qMap = new Map();
    for (const q of quines) {
      q.age += dt;
      [q.scale, q.vscale] = cosmicSpring(q.scale, q.targetScale, q.vscale, dt, 150, 14);

      // Keep floating HTML quines gracefully on the outer wings when NOT on Quines chapter
      // so central kinetic particle typography (ULTRALANG, SPOCK PROOF, 24 -> 2 DST) shines clearly!
      const isQuineChapter = world.chapter === 2;
      const side = q.id % 2 === 0 ? -1 : 1;
      const targetWingX = isQuineChapter
        ? world.w * (0.14 + ((q.id * 0.19) % 0.72))
        : side < 0
          ? Math.max(92, world.w * 0.085)
          : Math.min(world.w - 92, world.w * 0.915);
      const targetWingY = isQuineChapter
        ? 110 + (q.targetIdx % 3) * 52
        : 112 + (q.id % 2 === 0 ? 0 : 12) + Math.floor((q.id % 4) / 2) * 142;
      const swirlX = Math.sin(world.t * 0.9 + q.phase) * 24 + (targetWingX - q.x) * 1.45;
      const swirlY =
        Math.cos(world.t * 0.75 + q.phase) * 18 +
        (targetWingY - q.y) * 1.15 +
        (world.reverseGravity ? -48 : 0);
      q.vx += swirlX * dt;
      q.vy += swirlY * dt;

      // Subtle pointer avoidance
      const pdx = q.x - world.ptr.x;
      const pdy = q.y - world.ptr.y;
      const pd = Math.hypot(pdx, pdy);
      if (pd < 120 && pd > 1) {
        q.vx += (pdx / pd) * 180 * dt;
        q.vy += (pdy / pd) * 180 * dt;
      }

      q.vx *= Math.pow(0.55, dt);
      q.vy *= Math.pow(0.55, dt);
      q.x += q.vx * dt;
      q.y += q.vy * dt;
      q.rot += q.vr * dt;
      q.rot = Math.max(-0.34, Math.min(0.34, q.rot));

      const pad = 74;
      if (q.x < pad) { q.x = pad; q.vx = Math.abs(q.vx) + 24; }
      if (q.x > world.w - pad) { q.x = world.w - pad; q.vx = -Math.abs(q.vx) - 24; }
      if (q.y < 78) { q.y = 78; q.vy = Math.abs(q.vy) + 20; }
      if (q.y > world.h - 110) { q.y = world.h - 110; q.vy = -Math.abs(q.vy) - 20; }

      qMap.set(q.id, q);
    }

    // Draw BLAKE3 hash filaments connecting parent & daughter HTML quine clones
    for (let i = filaments.length - 1; i >= 0; i--) {
      const f = filaments[i];
      f.life -= dt * 0.14;
      const a = qMap.get(f.aId);
      const b = qMap.get(f.bId);
      if (f.life <= 0 || !a || !b) {
        filaments.splice(i, 1);
        continue;
      }
      ctx.save();
      ctx.strokeStyle = f.color;
      ctx.globalAlpha = Math.min(0.58, f.life * 0.65);
      ctx.lineWidth = 1.4;
      ctx.setLineDash([5, 5]);
      ctx.beginPath();
      ctx.moveTo(a.x, a.y);
      ctx.lineTo(b.x, b.y);
      ctx.stroke();
      ctx.setLineDash([]);
      // Hash tag at midpoint
      ctx.font = '600 9.5px "SF Mono", ui-monospace, monospace';
      ctx.fillStyle = "#bae6fd";
      ctx.textAlign = "center";
      ctx.fillText(f.hash, (a.x + b.x) * 0.5, (a.y + b.y) * 0.5 - 5);
      ctx.restore();
    }

    // Draw each floating live HTML Quine Clone!
    for (const q of quines) {
      const w = q.w * q.scale;
      const h = q.h * q.scale;
      ctx.save();
      ctx.translate(q.x, q.y);
      ctx.rotate(q.rot);

      // Luminous mitosis halo
      ctx.shadowColor = `${q.spec.glow}0.45)`;
      ctx.shadowBlur = 18;
      drawRoundedRect(ctx, -w * 0.5, -h * 0.5, w, h, 11);
      ctx.fillStyle = "rgba(7, 16, 36, 0.9)";
      ctx.fill();
      ctx.shadowBlur = 0;

      // Render REAL MINI-HTML SNAPSHOT via `ctx.drawElementImage(ElementImage, ...)`!
      let drewNative = false;
      if (nativeHtmlInCanvas && q.snapObj && q.snapObj.img) {
        try {
          ctx.save();
          drawRoundedRect(ctx, -w * 0.5, -h * 0.5, w, h, 11);
          ctx.clip();
          ctx.drawElementImage(q.snapObj.img, -w * 0.5, -h * 0.5, w, h);
          ctx.restore();
          world.drawElementCalls++;
          drewNative = true;
        } catch {}
      }

      if (!drewNative) {
        // Fallback crisp mini HTML card replica
        ctx.fillStyle = q.spec.color;
        ctx.font = '700 9.5px "SF Mono", ui-monospace, monospace';
        ctx.textAlign = "left";
        ctx.fillText(q.spec.tag, -w * 0.5 + 10, -h * 0.5 + 16);
        ctx.fillStyle = "#f8fafc";
        ctx.font = '700 12px -apple-system, BlinkMacSystemFont, sans-serif';
        ctx.fillText(q.spec.full, -w * 0.5 + 10, 4);
        ctx.fillStyle = "#6ee7b7";
        ctx.font = '600 9px "SF Mono", ui-monospace, monospace';
        ctx.fillText(`${q.hash} · S2==S3`, -w * 0.5 + 10, h * 0.5 - 9);
      }

      // Glowing crystalline border + generation pill
      drawRoundedRect(ctx, -w * 0.5, -h * 0.5, w, h, 11);
      ctx.strokeStyle = q.spec.color;
      ctx.lineWidth = 1.5;
      ctx.stroke();

      ctx.restore();
    }
  };

  const drawShatteredHtmlShards = (ctx, dt) => {
    const grav = world.reverseGravity ? -240 : 190;
    for (let i = htmlShards.length - 1; i >= 0; i--) {
      const sh = htmlShards[i];
      sh.age += dt;
      const r = sh.surface && sh.surface.slot
        ? sh.surface.slot.getBoundingClientRect()
        : sh.surface
          ? sh.surface.el.getBoundingClientRect()
          : { left: world.w * 0.5, top: world.h * 0.4 };
      const homeX = r.left + sh.homeRelX;
      const homeY = r.top + sh.homeRelY;

      if (sh.returning) {
        // Magnetic rewind straight back into the live HTML surface!
        [sh.x, sh.vx] = cosmicSpring(sh.x, homeX, sh.vx, dt, 220, 20);
        [sh.y, sh.vy] = cosmicSpring(sh.y, homeY, sh.vy, dt, 220, 20);
        sh.rot *= Math.pow(0.02, dt);
        sh.scale += (1 - sh.scale) * Math.min(1, dt * 10);
        if (Math.hypot(sh.x - homeX, sh.y - homeY) < 8) {
          spawnSparks(homeX, homeY, 3, "emerald", 140);
          htmlShards.splice(i, 1);
          continue;
        }
      } else {
        sh.vy += grav * dt;
        // Pointer swirl repulsion through flying HTML shards!
        const dx = sh.x - world.ptr.x;
        const dy = sh.y - world.ptr.y;
        const d = Math.hypot(dx, dy);
        if (d < 150 && d > 1) {
          const push = (1 - d / 150) * 620 * dt;
          sh.vx += (dx / d) * push;
          sh.vy += (dy / d) * push;
          sh.vr += ((dx > 0 ? 1 : -1) * 4) * dt;
        }
        sh.vx *= Math.pow(0.76, dt);
        sh.vy *= Math.pow(0.76, dt);
        sh.x += sh.vx * dt;
        sh.y += sh.vy * dt;
        sh.rot += sh.vr * dt;
        sh.vr *= Math.pow(0.84, dt);

        // Soft viewport bounds so shattered HTML shards stay visibly tumbling & interactive!
        const floorY = world.h - 92;
        if (sh.y > floorY) {
          sh.y = floorY;
          sh.vy = -Math.abs(sh.vy) * 0.52;
          sh.vx *= 0.86;
          sh.vr *= 0.78;
        }
        if (sh.y < 76) {
          sh.y = 76;
          sh.vy = Math.abs(sh.vy) * 0.56;
        }
        if (sh.x < 36) {
          sh.x = 36;
          sh.vx = Math.abs(sh.vx) * 0.65;
        }
        if (sh.x > world.w - 36) {
          sh.x = world.w - 36;
          sh.vx = -Math.abs(sh.vx) * 0.65;
        }

        // Auto-fade very old shards gently after 18s (keep them visible plenty long for inspection!)
        if (sh.age > 18) {
          sh.alpha -= dt * 0.5;
          if (sh.alpha <= 0.02) {
            htmlShards.splice(i, 1);
            continue;
          }
        }
      }

      const pal = PALETTES[sh.tone] || PALETTES.ruby;
      ctx.save();
      ctx.globalAlpha = sh.alpha;
      ctx.translate(sh.x, sh.y);
      ctx.rotate(sh.rot);
      ctx.scale(sh.scale, sh.scale);

      // Build irregular polygon path
      ctx.beginPath();
      for (let k = 0; k < sh.poly.length; k++) {
        const [px, py] = sh.poly[k];
        if (k === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      }
      ctx.closePath();

      // Drop shadow behind flying HTML shard
      ctx.save();
      ctx.shadowColor = `rgba(${pal.rgb}, 0.45)`;
      ctx.shadowBlur = 18;
      ctx.fillStyle = "rgba(6, 13, 30, 0.92)";
      ctx.fill();
      ctx.restore();

      // Clip to polygon and draw REAL CAPTURED HTML PIXELS via `ctx.drawElementImage`!
      // Shift full snapshot by (-homeRelX, -homeRelY) so 100% of every shard shows real HTML!
      ctx.save();
      ctx.clip();
      let drewRealHtml = false;
      if (nativeHtmlInCanvas && sh.snap) {
        try {
          ctx.drawElementImage(
            sh.snap,
            -sh.homeRelX,
            -sh.homeRelY,
            sh.fullW,
            sh.fullH
          );
          world.drawElementCalls++;
          drewRealHtml = true;
        } catch {}
      }
      if (!drewRealHtml) {
        // Mode B fallback: crisp obsidian-glass shard displaying real card text snippet
        const g = stops(ctx.createLinearGradient(-sh.w * 0.5, -sh.h * 0.5, sh.w * 0.5, sh.h * 0.5), [
          [0, "rgba(14, 28, 56, 0.95)"],
          [1, "rgba(5, 10, 24, 0.95)"]
        ]);
        ctx.fillStyle = g;
        ctx.fillRect(-sh.w * 0.5, -sh.h * 0.5, sh.w, sh.h);
        ctx.fillStyle = pal.core;
        ctx.font = '700 10px "SF Mono", ui-monospace, monospace';
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(sh.snippet || "ULTRALANG", 0, 0);
      }
      ctx.restore();

      // Glowing crystalline fracture bevel edge
      ctx.strokeStyle = `rgba(${pal.rgb}, 0.88)`;
      ctx.lineWidth = 1.6;
      ctx.stroke();

      ctx.restore();
    }
  };

  // Start the full-viewport `createCosmic` 60fps loop!
  const cosmicApp = createCosmic(worldCanvas, {
    autoSleep: false,
    onResize: (st) => {
      const w = st.w || window.innerWidth || 1440;
      const h = st.h || window.innerHeight || 900;
      world.w = w;
      world.h = h;
      world.dpr = st.dpr || Math.min(window.devicePixelRatio || 1, 2);
      ambSink.w = w;
      ambSink.h = h;
      sinkLayout(ambSink, COSMIC_MODES[world.modeIdx]);
      setParticleHeadline(textField.label || "ULTRALANG", world.tone, false);
      syncAllSurfaces();
    },
    render: (ctx, st) => {
      const w = st.w || window.innerWidth || 1440;
      const h = st.h || window.innerHeight || 900;
      const cdt = Math.min(0.05, Math.max(0.004, st.dt || 1 / 60));
      world.t += cdt;
      world.frames++;
      world.w = w;
      world.h = h;
      world.dpr = st.dpr || world.dpr;
      world.drawnSurfacesThisFrame = 0;

      // Smooth FPS readout
      const instFps = 1 / cdt;
      world.fpsSmooth = world.fpsSmooth * 0.92 + instFps * 0.08;
      world.fps = Math.round(Math.min(120, Math.max(15, world.fpsSmooth)));
      const now = performance.now();
      if (now - world.lastHudTs > 350) {
        world.lastHudTs = now;
        if ($("cosmic-fps-readout")) {
          const suffix = nativeHtmlInCanvas ? `HIC · ${htmlShards.length} SHARDS` : "FALLBACK";
          $("cosmic-fps-readout").textContent = `${world.fps} FPS · ${suffix}`;
        }
      }

      // 1. Deep Obsidian-Sapphire Nebula Backdrop
      const pal = PALETTES[world.tone] || PALETTES.sapphire;
      const bg = stops(ctx.createRadialGradient(w * 0.5, h * 0.16, 20, w * 0.5, h * 0.45, Math.max(w, h) * 0.85), [
        [0, `rgba(${pal.rgb}, 0.14)`],
        [0.42, "#060e21"],
        [1, "#02050f"]
      ]);
      ctx.fillStyle = bg;
      ctx.fillRect(0, 0, w, h);

      // Subtle architectural coordinate grid
      ctx.save();
      ctx.strokeStyle = `rgba(${pal.rgb}, 0.045)`;
      ctx.lineWidth = 1;
      const gStep = w < 720 ? 52 : 68;
      const offY = -((window.scrollY || 0) * 0.25) % gStep;
      ctx.beginPath();
      for (let x = 0; x <= w; x += gStep) { ctx.moveTo(x, 0); ctx.lineTo(x, h); }
      for (let y = offY; y <= h; y += gStep) { ctx.moveTo(0, y); ctx.lineTo(w, y); }
      ctx.stroke();
      ctx.restore();

      // Screen shake on high-impact shatter
      ctx.save();
      if (world.shake > 0.1) {
        const sx = (Math.random() - 0.5) * world.shake;
        const sy = (Math.random() - 0.5) * world.shake;
        ctx.translate(sx, sy);
        world.shake *= Math.pow(0.015, cdt);
      }

      // 2. Cosmic 780-Node Ambient Constellation (`sinkStep` + `sinkDraw`)
      sinkStep(ambSink, cdt);
      sinkGuides(ctx, ambSink, { color: `rgba(${pal.rgb}, 0.08)` });
      sinkDraw(ctx, ambSink, { color: `rgba(${pal.rgb}, 0.46)`, r: 1.75 });

      // 3. Kinetic Particle Headline (`ULTRALANG`, `SPOCK PROOF`, `AUTH BUG!`, `6 TARGETS`, `24 → 2 DST`)
      const tfPal = PALETTES[textField.tone] || pal;
      ctx.fillStyle = tfPal.core;
      for (let i = 0; i < textField.active; i++) {
        let px = textField.x[i];
        let py = textField.y[i];
        let vx = textField.vx[i];
        let vy = textField.vy[i];
        const tx = textField.tx[i];
        const ty = textField.ty[i] + Math.sin(world.t * 2.2 + textField.ph[i] * 6.28) * 1.6;
        [px, vx] = cosmicSpring(px, tx, vx, cdt, 145, 16);
        [py, vy] = cosmicSpring(py, ty, vy, cdt, 145, 16);
        // Magnetic cursor swirl!
        const dx = px - world.ptr.x;
        const dy = py - world.ptr.y;
        const d2 = dx * dx + dy * dy;
        if (d2 < 14400 && d2 > 1) {
          const d = Math.sqrt(d2);
          const f = (1 - d / 120) * 420 * cdt;
          vx += (dx / d) * f;
          vy += (dy / d) * f;
        }
        textField.x[i] = px;
        textField.y[i] = py;
        textField.vx[i] = vx;
        textField.vy[i] = vy;
        const sz = textField.size[i];
        ctx.fillRect(px - sz * 0.5, py - sz * 0.5, sz, sz);
      }

      // 4. Floating Self-Replicating Live HTML Quine Clones (behind active HUD surfaces, visible in sky!)
      drawFloatingHtmlQuines(ctx, cdt);

      // 5. ALL LIVE INTERACTIVE HTML-IN-CANVAS PAGE BODIES (drawn in canvas!)
      if (nativeHtmlInCanvas) {
        // Pairwise soft repulsion in Zero-G Free-Float mode so floating windows gently bounce apart!
        if (world.freeFloat) {
          const vis = hicSurfaces.filter((s) => s.visible && dragState.body !== s);
          for (let i = 0; i < vis.length; i++) {
            for (let j = i + 1; j < vis.length; j++) {
              const a = vis[i];
              const b = vis[j];
              const acx = a.lastRect.left + a.lastRect.width * 0.5;
              const acy = a.lastRect.top + a.lastRect.height * 0.5;
              const bcx = b.lastRect.left + b.lastRect.width * 0.5;
              const bcy = b.lastRect.top + b.lastRect.height * 0.5;
              const dx = acx - bcx;
              const dy = acy - bcy;
              const ox = (a.lastRect.width + b.lastRect.width) * 0.46 - Math.abs(dx);
              const oy = (a.lastRect.height + b.lastRect.height) * 0.46 - Math.abs(dy);
              if (ox > 0 && oy > 0) {
                const nx = dx >= 0 ? 1 : -1;
                const ny = dy >= 0 ? 1 : -1;
                if (ox < oy) {
                  a.vx += nx * 120 * cdt;
                  b.vx -= nx * 120 * cdt;
                } else {
                  a.vy += ny * 120 * cdt;
                  b.vy -= ny * 120 * cdt;
                }
              }
            }
          }
        }
        for (const s of hicSurfaces) {
          if (!s.isHud) drawSingleHicSurface(ctx, s, cdt);
        }
        // 6. All 24 Real HTML-in-Canvas Chaos DST Event Tiles!
        drawDstCanvasTiles(ctx, cdt);
      }

      // 7. Flying Shattered HTML Shards (drawn OVER page panels so shattered HTML pieces soar across viewport!)
      drawShatteredHtmlShards(ctx, cdt);

      // 7b. IN-CANVAS MODIFIABLE HUD BODIES (Nav HUD & Tool Dock — drawn INSIDE canvas, ZERO static DOM HUD!)
      if (nativeHtmlInCanvas) {
        for (const s of hicSurfaces) {
          if (s.isHud) drawSingleHicSurface(ctx, s, cdt);
        }
      }

      // 8. Shockwaves & Sparks
      for (let i = shockwaves.length - 1; i >= 0; i--) {
        const sw = shockwaves[i];
        sw.r += (sw.maxR - sw.r) * Math.min(1, cdt * 5.8) + 95 * cdt;
        sw.alpha = Math.max(0, 1 - sw.r / sw.maxR);
        if (sw.alpha <= 0.02) {
          shockwaves.splice(i, 1);
          continue;
        }
        const sp = PALETTES[sw.tone] || pal;
        ctx.save();
        ctx.beginPath();
        ctx.arc(sw.x, sw.y, sw.r, 0, Math.PI * 2);
        ctx.strokeStyle = `rgba(${sp.rgb}, ${(sw.alpha * 0.72).toFixed(3)})`;
        ctx.lineWidth = sw.lineW * sw.alpha + 0.8;
        ctx.stroke();
        ctx.restore();
      }

      for (let i = sparks.length - 1; i >= 0; i--) {
        const spk = sparks[i];
        spk.life -= cdt;
        if (spk.life <= 0) {
          sparks.splice(i, 1);
          continue;
        }
        spk.vy += (world.reverseGravity ? -300 : 380) * cdt;
        spk.x += spk.vx * cdt;
        spk.y += spk.vy * cdt;
        const sp = PALETTES[spk.tone] || pal;
        ctx.fillStyle = `rgba(${sp.rgb}, ${Math.min(1, spk.life * 1.4).toFixed(3)})`;
        ctx.fillRect(spk.x, spk.y, spk.size, spk.size);
      }

      // 9. Re-lock canonical unclipped hit-test geometry AFTER all shard/quine/wave draws!
      //    In Chrome 159, drawing a clipped `ElementImage` shard or wave strip updates the
      //    source element's hit-test clip/transform to that last draw; issuing a 0.001-alpha
      //    unclipped draw under `canonicalMatrix` restores 100% full-panel clickability
      //    while keeping all shattered HTML shards visibly soaring on top!
      if (nativeHtmlInCanvas) {
        const needsReset = new Set();
        for (const sh of htmlShards) if (sh.surface) needsReset.add(sh.surface);
        for (const q of quines) {
          const ts = targetCardSurfaces[q.targetIdx];
          if (ts) needsReset.add(ts);
        }
        for (const s of hicSurfaces) {
          if (!s.visible || !s.canonicalMatrix) continue;
          if (s.waveAmp > 0.025 || needsReset.has(s)) {
            ctx.save();
            ctx.setTransform(s.canonicalMatrix);
            ctx.globalAlpha = 0.001;
            try {
              ctx.drawElementImage(s.el, 0, 0, s.el.offsetWidth || s.cssW, s.el.offsetHeight || s.cssH);
            } catch {}
            ctx.restore();
          }
          safeUpdateGeometry(s.el, s.canonicalMatrix);
        }
      }

      ctx.restore();
    }
  });

  // ==========================================================================
  // 10. MODIFIABLE IN-CANVAS WORLD CONTROLS (HUD DOCK LIVES INSIDE CANVAS!)
  // ==========================================================================
  const toggleZeroG = () => {
    world.freeFloat = !world.freeFloat;
    const btn = $("dock-freefloat");
    if (btn) {
      btn.classList.toggle("is-active", world.freeFloat);
      btn.setAttribute("aria-pressed", String(world.freeFloat));
    }
    if (world.freeFloat) {
      for (const s of hicSurfaces) {
        if (!s.visible) continue;
        s.detached = true;
        s.vx += (Math.random() - 0.5) * 140;
        s.vy += (Math.random() - 0.5) * 110;
        s.vrot += (Math.random() - 0.5) * 0.25;
      }
      addShockwave(world.w * 0.5, world.h * 0.5, Math.max(world.w, world.h) * 0.72, "violet", 3.0);
      setHeader(null, "ZERO-G WORLD ACTIVE · ALL HUDS & PANELS UNPINNED");
    } else {
      healAllSurface("emerald", true);
    }
    requestCanvasPaint();
  };

  on($("dock-freefloat"), "click", toggleZeroG);

  on($("dock-shatter"), "click", () => {
    // Shatter whichever visible HTML panels (including HUDs!) are on screen right now!
    const visiblePanels = hicSurfaces.filter((s) => s.visible && s.kind !== "head" && s.kind !== "quine-card" && !s.isHud);
    const navHud = hicById.get("hud-nav");
    if (visiblePanels.length) {
      const picks = visiblePanels.slice(0, 2);
      for (const s of picks) {
        const cx = s.lastRect.left + s.lastRect.width * (0.35 + Math.random() * 0.3);
        const cy = s.lastRect.top + s.lastRect.height * (0.35 + Math.random() * 0.3);
        shatterSurface(s, cx, cy, world.chapter === 1 && !world.spockSafe ? "ruby" : "sapphire", 1.25);
      }
      if (navHud && navHud.visible) {
        navHud.waveAmp = 0.9;
        navHud.vy += 65;
      }
    } else {
      shatterNearestAt(world.w * 0.5, world.h * 0.4, "sapphire", 1.2);
    }
    setHeader(null, `SLICED LIVE HTML INTO ${htmlShards.length} CANVAS SHARDS`);
  });

  on($("dock-quines"), "click", () => {
    spawnQuineCascade(world.w * 0.5, Math.min(220, world.h * 0.28), 6);
    setHeader(null, `CLONED ${quines.length} LIVE HTML QUINE TILES`);
  });

  on($("dock-gravity"), "click", () => {
    world.reverseGravity = !world.reverseGravity;
    const btn = $("dock-gravity");
    btn.classList.toggle("is-active", world.reverseGravity);
    btn.setAttribute("aria-pressed", String(world.reverseGravity));
    addShockwave(world.w * 0.5, world.h * 0.5, 360, "violet", 2.6);
    for (const sh of htmlShards) sh.vy += world.reverseGravity ? -280 : 200;
    for (const q of quines) q.vy += world.reverseGravity ? -90 : 70;
    requestCanvasPaint();
  });

  on($("dock-morph"), "click", () => {
    world.modeIdx = (world.modeIdx + 1) % COSMIC_MODES.length;
    const m = COSMIC_MODES[world.modeIdx];
    sinkLayout(ambSink, m);
    addShockwave(world.w * 0.5, world.h * 0.45, Math.max(world.w, world.h) * 0.7, world.tone, 2.8);
    for (const s of hicSurfaces) if (s.visible) s.waveAmp = 1.1;
    setHeader(null, `WAVE RIPPLE & FIELD · ${m.toUpperCase()}`);
  });

  on($("dock-heal"), "click", () => {
    healAllSurface("emerald", true);
  });

  on(window, "keydown", (e) => {
    if (e.key === "r" && !e.metaKey && !e.ctrlKey && !e.altKey) {
      const tag = document.activeElement && document.activeElement.tagName;
      if (tag !== "INPUT" && tag !== "TEXTAREA") healAllSurface("emerald", true);
    }
  });

  on($("btn-quine-cascade"), "click", () => {
    spawnQuineCascade(world.w * 0.5, Math.min(220, world.h * 0.28), 6);
  });

  // ==========================================================================
  // 11. LIVE WASM VERIFIER (`checker.wasm`) & COMPILER (`ultrac_compiler.wasm`)
  // ==========================================================================
  const runChecker = async (src) => {
    const t0 = performance.now();
    const cx = (await WebAssembly.instantiate(ckMod)).exports;
    const sh = wStr(cx, src);
    const chH = cx.checker_parse(cx.bytes_ptr(sh), cx.bytes_len(sh));
    if (!chH) {
      return {
        ok: 0,
        states: 0,
        ex: 0,
        trace: "",
        err: "checker.wasm could not parse state machine.",
        ms: performance.now() - t0
      };
    }
    const ok = cx.checker_run(chH, 10000n) === 1n ? 1 : 0;
    const tr = cx.bytes_new(512n);
    cx.checker_trace(chH, tr);
    return {
      ok,
      states: Number(cx.checker_states(chH)),
      ex: cx.checker_exhaustive(chH) === 1n ? 1 : 0,
      trace: rStr(cx, tr).trim(),
      err: "",
      ms: performance.now() - t0
    };
  };

  const runCompiler = async (src, argsStr, onProg) => {
    if (!compMod) {
      if (onProg) onProg("Loading ultrac_compiler.wasm (1.7 MB)...");
      compMod = await compileWasm("wasm/ultrac_compiler.wasm");
    }
    const t0 = performance.now();
    const ux = (await WebAssembly.instantiate(compMod)).exports;
    const env = ux.ultra_new();
    const sh = wStr(ux, src);
    const fail = (err, bytes = 0, cMs = performance.now() - t0) => ({
      ok: 0,
      bytes,
      cMs,
      rMs: 0,
      ms: performance.now() - t0,
      fn: "",
      args: "",
      res: "",
      err
    });
    if (ux.ultra_compile(env, ux.bytes_ptr(sh), ux.bytes_len(sh)) !== 1n) {
      return fail("ultrac_compiler.wasm rejected source (check UltraLang syntax).");
    }
    const wasm = rBytes(ux, ux.ultra_emit_native_wasm(env));
    const cMs = performance.now() - t0;
    if (!WebAssembly.validate(wasm)) {
      return fail("WebAssembly.validate() rejected emitted binary.", wasm.length, cMs);
    }
    const tR = performance.now();
    const sx = (await WebAssembly.instantiate(wasm)).instance.exports;
    const m = src.match(/^\s*io\s+([A-Za-z_]\w*)\s*\(([^)]*)\)/m);
    const fn =
      m && typeof sx[m[1]] === "function"
        ? m[1]
        : Object.keys(sx).find((k) => typeof sx[k] === "function" && !/^(bytes_|vec_|map_|__)/.test(k));
    if (!fn) return fail("No exported io function found.", wasm.length, cMs);
    const toks = (argsStr || "").trim() ? argsStr.trim().split(/[\s,]+/) : [];
    const arity = m ? m[2].split(",").filter((s) => s.trim()).length : sx[fn].length;
    const args = toks.map((t) => {
      if (!/^-?\d+$/.test(t)) throw new Error(`Argument "${t}" must be an integer.`);
      return BigInt(t);
    });
    while (args.length < arity) args.push(0n);
    const callA = args.slice(0, arity);
    const ret = sx[fn](...callA);
    return {
      ok: 1,
      bytes: wasm.length,
      cMs,
      rMs: performance.now() - tR,
      ms: performance.now() - t0,
      fn,
      args: callA.map(String).join(", "),
      res: String(ret ?? 0),
      err: ""
    };
  };

  // ==========================================================================
  // 12. FORMALLY VERIFIED `SiteUI` EVENT BRIDGES (`app.wasm`)
  // ==========================================================================
  const osBtns = document.querySelectorAll(".os-btn");
  const tTabs = document.querySelectorAll(".target-tab");

  osBtns.forEach((b) =>
    on(b, "click", () => {
      app.SET_OS(BigInt(b.dataset.osIdx || 0));
      const c = app.GET_OS();
      setTabs(osBtns, (x) => BigInt(x.dataset.osIdx || 0) === c);
      $("install-command").textContent = appCall(app.app_install_cmd, c);
      replayClass($("install-command"), "is-tick", 360);
      const heroS = hicById.get("hero-deck");
      if (heroS) heroS.waveAmp = 0.6;
      addShockwave(world.w * 0.5, world.h * 0.48, 220, "sapphire", 2.0);
      requestCanvasPaint();
    })
  );

  on($("copy-install"), "click", () => {
    const lbl = $("copy-install").querySelector(".copy-label");
    const done = () => {
      $("copy-install").classList.add("is-copied");
      lbl.textContent = "Copied";
      addShockwave(world.w * 0.5, world.h * 0.52, 240, "emerald", 2.4);
      requestCanvasPaint();
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        $("copy-install").classList.remove("is-copied");
        lbl.textContent = "Copy";
        requestCanvasPaint();
      }, 1800);
    };
    (navigator.clipboard
      ? navigator.clipboard.writeText($("install-command").textContent)
      : Promise.resolve()
    ).then(done, done);
  });

  const selectTarget = (idx, boot = false) => {
    app.SET_TARGET(BigInt(idx));
    const t = appJson(app.app_target_json, app.GET_TARGET());
    world.targetIdx = t.idx;
    setTabs(tTabs, (b) => Number(b.dataset.targetIdx) === t.idx);
    patch({
      "target-arch": t.arch,
      "target-title": t.title,
      "target-cmd": t.cmd,
      "fact-format": t.format,
      "fact-backend": t.backend,
      "fact-deps": t.deps,
      "fact-pull": t.pull,
      "svg-target-badge": t.badge
    });
    $("target-desc").innerHTML = t.descHtml;
    requestCanvasPaint();
    syncAllSurfaces();
    if (!boot) {
      const specS = hicById.get("target-spec");
      if (specS) {
        specS.waveAmp = 0.72;
        specS.vscale -= 0.4;
      }
      world.modeIdx = t.idx % COSMIC_MODES.length;
      sinkLayout(ambSink, COSMIC_MODES[world.modeIdx]);
      const cardS = targetCardSurfaces[t.idx];
      const ox = cardS && cardS.visible ? cardS.lastRect.left + cardS.lastRect.width * 0.5 : world.w * 0.5;
      const oy = cardS && cardS.visible ? cardS.lastRect.top + cardS.lastRect.height * 0.5 : 220;
      spawnQuineCascade(ox, oy, 4);
    }
  };
  tTabs.forEach((el) => on(el, "click", () => selectTarget(Number(el.dataset.targetIdx || 0))));

  const runSpock = async (mode, boot) => {
    const seq = ++spockSeq;
    app.SET_SPOCK(BigInt(mode));
    const cur = app.GET_SPOCK();
    setTabs([$("btn-spock-safe"), $("btn-spock-bug")], (b) => (b.id === "btn-spock-bug") === (cur === 1n));
    spockGlider.sync(boot);

    const ck = await runChecker(appCall(app.app_spock_source, cur));
    if (seq !== spockSeq) return;
    const p = appJson(
      app.app_spock_result_json,
      cur,
      BigInt(ck.ok),
      BigInt(ck.states),
      BigInt(ck.ex),
      BigInt(Math.round(ck.ms * 100)),
      wStr(app, ck.trace)
    );
    $("spock-verdict-card").className = `verdict-card ${p.isSafe ? "is-safe" : "is-alert"}`;
    patch({
      "spock-filename": p.filename,
      "spock-verdict": p.verdict,
      "spock-ms": p.ms,
      "spock-summary": p.summary,
      "spock-trace-label": p.traceLabel,
      "spock-raw": p.raw
    });
    patch({ "spock-code": p.codeHtml, "spock-pills": p.pillsHtml, "spock-inv-list": p.invHtml }, "innerHTML");
    requestCanvasPaint();
    syncAllSurfaces();

    world.spockSafe = !!p.isSafe;
    world.spockStates = ck.states;

    if (!boot) {
      const codeS = hicById.get("spock-code");
      const resS = hicById.get("spock-result");
      if (!p.isSafe) {
        // CRIMSON COUNTEREXAMPLE SHOCKWAVE -> PHYSICALLY SHATTER LIVE HTML CODE & VERDICT CARDS!
        world.tone = "ruby";
        setParticleHeadline("AUTH BUG!", "ruby", true);
        sinkLayout(ambSink, "snap");
        // Wait 1 animation frame so the crimson VIOLATION DOM has painted before capturing shards!
        requestAnimationFrame(() => {
          if (resS) {
            const rr = resS.slot ? resS.slot.getBoundingClientRect() : resS.el.getBoundingClientRect();
            shatterSurface(resS, rr.left + rr.width * 0.5, rr.top + rr.height * 0.4, "ruby", 1.35);
          }
          if (codeS) {
            const cr = codeS.slot ? codeS.slot.getBoundingClientRect() : codeS.el.getBoundingClientRect();
            shatterSurface(codeS, cr.left + cr.width * 0.55, cr.top + cr.height * 0.5, "ruby", 1.2);
          }
        });
        if ($("spock-sky-caption")) {
          $("spock-sky-caption").textContent =
            "CRIMSON COUNTEREXAMPLE BLAST · LIVE HTML SHATTERED INTO CANVAS SHARDS · CLICK SAFE TRANSFER TO REWIND";
        }
      } else {
        // SAPPHIRE-EMERALD MAGNETIC REWIND BACK INTO CRYSTAL PLATE!
        world.tone = "emerald";
        setParticleHeadline("SPOCK PROOF", "emerald", false);
        sinkLayout(ambSink, "ring");
        healAllSurface("emerald");
        if (codeS) { codeS.scanPos = 0; codeS.scanTone = "emerald"; }
        if (resS) { resS.scanPos = 0; resS.scanTone = "emerald"; }
        if ($("spock-sky-caption")) {
          $("spock-sky-caption").textContent =
            `PROVED · ${ck.states} REACHABLE STATES · HTML SHARDS LOCKED INTO CRYSTAL PLATE`;
        }
      }
    }

    if (p.isSafe && $("hero-stat-proof")) {
      $("hero-stat-proof").textContent = p.ms;
      if (!boot) replayClass($("hero-stat-proof"), "is-tick", 440);
    }
    setHeader(p.headerTiming, p.headerActivity);
  };
  on($("btn-spock-safe"), "click", () => runSpock(0, false));
  on($("btn-spock-bug"), "click", () => runSpock(1, false));

  const runDst = async (worldsMode, silent) => {
    app.SET_DST_MODE(BigInt(worldsMode ? 1 : 0));
    const seed = dstSeed;
    if (!worldsMode) dstSeed = seed >= 4120 ? 4091 : seed + 1;
    const t0 = performance.now();
    const inst = (await WebAssembly.instantiate(appMod)).exports;
    const out = inst.bytes_new(16384n);
    if (worldsMode) inst.app_dst_worlds_json(BigInt(seed), 1000n, out);
    else inst.app_dst_crash_json(BigInt(seed), out);
    const ms = +(performance.now() - t0).toFixed(2);
    const d = JSON.parse(rStr(inst, out));
    setTone($("dst-status"), d.statusTone);
    patch({
      "dst-status": d.status,
      "dst-strip-label": d.stripLabel,
      "dst-m-seed": d.seedStr,
      "dst-m-shrink": d.shrinkStr,
      "dst-m-digest": d.digestStr,
      "dst-m-ms": `${ms} ms`
    });
    patch(
      {
        "dst-legend": d.legendHtml,
        "dst-callout": d.calloutHtml.replace("__MS__", String(ms))
      },
      "innerHTML"
    );

    world.dstMode = worldsMode ? "worlds" : "crash";
    world.dstWaveAge = 0;
    if (!worldsMode) {
      world.dstStepA = Number(d.stepA || 8);
      world.dstStepB = Number(d.stepB || 16);
    }

    updateDstTilesFromHtml(d.stripHtml, worldsMode, world.dstStepA, world.dstStepB, !silent);
    syncAllSurfaces();
    requestCanvasPaint();

    if (!silent) {
      const ar = dstArenaEl ? dstArenaEl.getBoundingClientRect() : { left: 0, top: 200, width: world.w, height: 220 };
      const acx = ar.left + ar.width * 0.5;
      const acy = ar.top + ar.height * 0.5;
      if (worldsMode) {
        world.tone = "emerald";
        setParticleHeadline("1,000 WORLDS", "emerald", false);
        sinkLayout(ambSink, "grid");
        addShockwave(acx, acy, Math.max(world.w, world.h) * 0.72, "emerald", 3.4);
        spawnSparks(acx, acy, 34, "emerald", 380);
        if ($("dst-sky-caption")) {
          $("dst-sky-caption").textContent =
            "ALL 24 REAL HTML TILES SNAPPED INTO GLOWING EMERALD LATTICE · 1,000 WORLDS VERIFIED";
        }
      } else {
        world.tone = "ruby";
        setParticleHeadline("24 → 2 DST", "sapphire", true);
        sinkLayout(ambSink, "wave");
        addShockwave(acx, acy, 360, "ruby", 3.2);
        spawnSparks(acx, acy, 32, "ruby", 430);
        if ($("dst-sky-caption")) {
          $("dst-sky-caption").textContent =
            `22 HTML TILES BLASTED INTO ZERO-G DEBRIS · CAUSAL #${world.dstStepA} NET ⟷ #${world.dstStepB} DISK LOCKED`;
        }
      }
      setHeader(`${ms} MS ${worldsMode ? "SWEEP" : "DST"}`, d.headerActivity);
    }
  };
  on($("btn-dst-crash"), "click", () => runDst(false, false));
  on($("btn-dst-verify"), "click", () => runDst(true, false));

  // ==========================================================================
  // 13. HTML-IN-CANVAS LIVE OFFLINE WASM PLAYGROUND (ALL 4 PRESETS)
  // ==========================================================================
  const pBtns = document.querySelectorAll("[data-preset]");
  const ed = $("pg-editor");
  const gut = $("pg-gutter");
  const pgOutCol = $("pg-output-col");
  const syncGut = () => {
    gut.textContent = Array.from(
      { length: Math.max(ed.value.split("\n").length, 14) },
      (_, i) => i + 1
    ).join("\n");
    requestCanvasPaint();
  };
  on(ed, "input", syncGut);
  on(ed, "scroll", () => {
    gut.scrollTop = ed.scrollTop;
    requestCanvasPaint();
  });
  on(ed, "keydown", (e) => {
    if (e.key === "Tab") {
      e.preventDefault();
      const s = ed.selectionStart;
      ed.value = ed.value.slice(0, s) + "  " + ed.value.slice(ed.selectionEnd);
      ed.selectionStart = ed.selectionEnd = s + 2;
      syncGut();
    }
  });

  const loadPreset = (idx, boot = false) => {
    app.SET_PRESET(BigInt(idx));
    const p = appJson(app.app_preset_json, app.GET_PRESET());
    activePreset = p.idx;
    setTabs(pBtns, (b) => Number(b.dataset.presetIdx) === p.idx);
    pgGlider.sync(boot);
    ed.value = p.code;
    syncGut();
    $("pg-prompt").value = p.prompt;
    $("pg-args").value = p.args;
    $("pg-args-wrap").classList.toggle("is-hidden", p.kind !== "compute");
    setTone($("pg-m-verdict"), "is-sapphire");
    setTone($("pg-ms"), "is-sapphire");
    $("pg-log").classList.remove("is-safe", "is-alert");
    patch({
      "pg-file-label": p.filename,
      "btn-pg-run": p.btnText,
      "pg-m-engine": p.engine,
      "pg-m-verdict": "READY",
      "pg-m-size-k": p.sizeK,
      "pg-m-size": "—",
      "pg-m-res-k": p.resK,
      "pg-m-res": "—",
      "pg-ms": "READY",
      "pg-log": p.hint
    });
    syncAllSurfaces();
    requestCanvasPaint();
  };

  const applyPg = (r, pre) => {
    setTone($("pg-m-verdict"), r.tone);
    setTone($("pg-ms"), r.tone);
    $("pg-log").className = `pg-console ${r.tone === "is-safe" || r.tone === "is-alert" ? r.tone : ""}`;
    patch({
      "pg-m-engine": r.engine,
      "pg-m-verdict": r.verdict,
      "pg-m-size-k": r.sizeK,
      "pg-m-size": r.size,
      "pg-m-res-k": r.resK,
      "pg-m-res": r.res,
      "pg-ms": r.ms,
      "pg-log": pre ? `${pre}\n${r.log}` : r.log
    });
    if (r.size && r.size !== "—") rollUpText($("pg-m-size"), r.size, 380);
    setHeader(r.headerTiming, r.headerActivity);
    syncAllSurfaces();
    requestCanvasPaint();

    // Live HTML-in-Canvas scanline sweep + spring recoil wave on every WASM compile!
    const shockTone = r.tone === "is-alert" ? "ruby" : "emerald";
    const pgS = hicById.get("pg-card");
    if (pgS) {
      pgS.scanPos = 0;
      pgS.scanTone = shockTone;
      pgS.waveAmp = 0.85;
      pgS.vscale -= 0.45;
    }
    world.tone = shockTone;
    addShockwave(world.w * 0.5, world.h * 0.45, Math.max(world.w, world.h) * 0.62, shockTone, 3.4);
    spawnSparks(world.w * 0.5, world.h * 0.35, 30, shockTone, 390);
    if (r.tone === "is-alert" && pgS) {
      const pr = pgS.slot ? pgS.slot.getBoundingClientRect() : pgS.el.getBoundingClientRect();
      shatterSurface(pgS, pr.left + pr.width * 0.72, pr.top + pr.height * 0.4, "ruby", 0.95);
    } else if (r.tone === "is-safe") {
      healAllSurface("emerald");
    }
  };

  const verifySrc = async (src, args) => {
    if (/^\s*io\s+\w+/m.test(src) && !/^\s*state\s+\w+/m.test(src)) {
      const c = await runCompiler(src, args, (m) => {
        $("pg-log").textContent = m;
        requestCanvasPaint();
      });
      return {
        ok: !!c.ok,
        ms: c.ms,
        diag: c.err,
        fmt: appJson(
          app.app_format_pg_compute,
          BigInt(c.ok),
          BigInt(c.bytes),
          BigInt(Math.round(c.cMs * 100)),
          BigInt(Math.round(c.rMs * 100)),
          BigInt(Math.round(c.ms * 100)),
          wStr(app, c.fn),
          wStr(app, c.args),
          wStr(app, c.res),
          wStr(app, c.err)
        )
      };
    }
    const s = await runChecker(src);
    return {
      ok: !!s.ok,
      ms: s.ms,
      diag: s.trace || s.err,
      fmt: appJson(
        app.app_format_pg_state,
        BigInt(s.ok),
        BigInt(s.states),
        BigInt(s.ex),
        BigInt(Math.round(s.ms * 100)),
        wStr(app, s.trace),
        wStr(app, s.err)
      )
    };
  };

  pBtns.forEach((b) => on(b, "click", () => loadPreset(Number(b.dataset.presetIdx || 0))));
  on($("btn-pg-reset"), "click", () => loadPreset(activePreset));
  on($("btn-pg-run"), "click", async () => {
    $("btn-pg-run").disabled = true;
    $("pg-ms").textContent = "RUNNING…";
    if (pgOutCol) pgOutCol.classList.add("is-compiling");
    requestCanvasPaint();
    try {
      applyPg((await verifySrc(ed.value, $("pg-args").value)).fmt);
    } catch (e) {
      setTone($("pg-m-verdict"), "is-alert");
      $("pg-log").textContent = `✕ ${e.message}`;
    } finally {
      if (pgOutCol) pgOutCol.classList.remove("is-compiling");
      $("btn-pg-run").disabled = false;
      requestCanvasPaint();
    }
  });

  // Chrome Built-in AI (`LanguageModel`) bridge using app.wasm's micro-spec
  const lm = typeof LanguageModel !== "undefined" ? LanguageModel : window.ai && window.ai.languageModel;
  const aiReady = /^(available|readily|downloadable|after-download)$/.test(
    String(
      lm
        ? await Promise.race([
            (lm.availability
              ? lm.availability()
              : lm.capabilities
                ? lm.capabilities().then((c) => c && c.available)
                : Promise.resolve("available")
            ).catch(() => "no"),
            new Promise((r) => setTimeout(() => r("no"), 800))
          ])
        : "no"
    )
  );
  $("pg-ai-tip").classList.toggle("is-ai-ready", aiReady);
  $("pg-ai-tip").innerHTML = aiReady
    ? "Chrome Built-in AI (<code>LanguageModel</code>) ready — on-device generation with 3 automatic WASM self-repair turns."
    : "Chrome Built-in AI unavailable here — enable <code>chrome://flags/#prompt-api-for-gemini-nano</code> for local Gemini Nano. All presets &amp; WASM tools run 100% offline right now.";

  on($("btn-pg-ai"), "click", async () => {
    if (!aiReady) {
      $("pg-ms").textContent = "OFFLINE WASM";
      $("pg-log").textContent =
        "Chrome Built-in AI (LanguageModel) is not enabled in this browser.\nEnable chrome://flags/#prompt-api-for-gemini-nano or run any preset directly in offline WASM.";
      requestCanvasPaint();
      return;
    }
    $("btn-pg-ai").disabled = true;
    $("pg-ms").textContent = "AI THINKING…";
    requestCanvasPaint();
    const spec = appCall(app.app_micro_spec);
    const ses = await lm.create(
      typeof LanguageModel !== "undefined"
        ? { initialPrompts: [{ role: "system", content: spec }] }
        : { systemPrompt: spec }
    );
    try {
      let msg = `${$("pg-prompt").value.trim()}\nReply ONLY with valid UltraLang inside \`\`\`ultra ... \`\`\`.`;
      const log = [];
      for (let t = 1; t <= 3; t++) {
        const t0 = performance.now();
        const raw = await ses.prompt(msg);
        const m = raw.match(/```(?:ultra|ultralang|[a-z0-9_-]*)\s*\n([\s\S]*?)```/i);
        ed.value = (m ? m[1] : raw).trim();
        syncGut();
        const v = await verifySrc(ed.value, $("pg-args").value);
        log.push(`Turn ${t}: AI ${(performance.now() - t0).toFixed(1)} ms → WASM ${v.ms.toFixed(1)} ms (${v.ok ? "PASS" : "REPAIR"})`);
        if (v.ok || t === 3) {
          applyPg(v.fmt, log.join("\n"));
          break;
        }
        msg = `WASM verification failed: ${v.diag}\nFix and reply ONLY inside \`\`\`ultra ... \`\`\`.`;
      }
    } finally {
      if (ses.destroy) ses.destroy();
      $("btn-pg-ai").disabled = false;
      requestCanvasPaint();
    }
  });

  // Roll up hero telemetry
  rollUpText($("hero-stat-http"), "36.2k req/s", 760);
  rollUpText($("hero-stat-tests"), "183 ms", 720);
  rollUpText($("hero-stat-targets"), "6 Targets", 680);

  // Live inspection & QA control handle
  window.__ultraCosmic = {
    version: "html-in-canvas-modifiable-world-v3.0+ultra-v0.77",
    nativeHtmlInCanvas,
    apiCaps,
    app: cosmicApp,
    stats: () => ({
      nativeHtmlInCanvas,
      staticDomHudOutsideCanvas: nativeHtmlInCanvas
        ? Array.from(document.querySelectorAll("header, aside")).filter((el) => el.parentNode !== worldCanvas).length
        : 2,
      inCanvasHudBodies: hicSurfaces.filter((s) => s.isHud && s.el.parentNode === worldCanvas).length,
      fps: world.fps,
      frames: world.frames,
      paintCount: world.paintCount,
      drawElementCalls: world.drawElementCalls,
      drawnSurfacesThisFrame: world.drawnSurfacesThisFrame,
      hicSurfaces: hicSurfaces.length,
      dstTiles: dstTiles.length,
      freeFloat: world.freeFloat,
      detachedBodies: hicSurfaces.filter((s) => s.detached).length,
      chapter: world.chapter,
      headline: textField.label,
      textParticles: textField.active,
      ambientNodes: AMB_N,
      htmlShards: htmlShards.length,
      htmlQuines: quines.length,
      capturedTargetSnaps: targetCardSnaps.filter(Boolean).length,
      filaments: filaments.length,
      totalMitosis: world.totalMitosis,
      reverseGravity: world.reverseGravity
    }),
    bodyState: (id) => {
      const s = hicById.get(id);
      return s
        ? {
            id: s.id,
            inCanvas: s.el.parentNode === worldCanvas,
            detached: s.detached,
            dragX: +s.dragX.toFixed(1),
            dragY: +s.dragY.toFixed(1),
            rot: +s.rot.toFixed(3),
            scale: +s.scale.toFixed(3),
            rect: s.lastRect
          }
        : null;
    },
    toggleZeroG,
    resetWorld: () => healAllSurface("emerald", true),
    shatterSurface: (id, tone = world.tone, power = 1.2) => {
      const s = hicById.get(id);
      if (!s) return 0;
      const r = s.lastRect && s.lastRect.width > 20 ? s.lastRect : getSurfaceBaseRect(s);
      return shatterSurface(s, r.left + r.width * 0.5, r.top + r.height * 0.45, tone, power);
    },
    shatter: (x, y, power = 1.2, tone = world.tone) =>
      shatterNearestAt(x ?? world.w * 0.5, y ?? world.h * 0.4, tone, power),
    heal: (tone = "emerald") => healAllSurface(tone, true),
    spawnQuines: (n = 6) => spawnQuineCascade(world.w * 0.5, Math.min(220, world.h * 0.28), n),
    syncAllSurfaces,
    activateChapter
  };

  // Boot initial state cleanly
  setParticleHeadline("ULTRALANG", "sapphire", false);
  loadPreset(0, true);
  selectTarget(0, true);
  await runSpock(0, true);
  await runDst(false, true);
  updateScrollAndChapter();
  syncAllSurfaces();
  // Seed 4 wing-orbiting live HTML target-card quines once first paint settles
  requestAnimationFrame(() => {
    syncAllSurfaces();
    for (let i = 0; i < 4; i++) {
      const side = i % 2 === 0 ? 0.12 : 0.88;
      spawnQuineClone(world.w * side, 140 + i * 48, i, 1, 0, (i % 2 ? -1 : 1) * 28, -12);
    }
  });
})();
