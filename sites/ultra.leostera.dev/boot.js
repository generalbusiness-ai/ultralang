/* Pure-UltraLang + Cosmic Kinetic Engine Host Trampoline
 * Bridges Pure-UltraLang WASM (app.wasm, checker.wasm, ultrac_compiler.wasm)
 * with vendored https://cosmic.customer0.dev/ canvas-native layout & Float32Array SoA spring engine.
 */
import {
  row,
  col,
  solveLayout,
  createCosmic,
  createSink,
  sinkLayout,
  sinkStep,
  sinkDraw,
  sinkGuides,
  cosmicEase,
  cosmicSpring,
  cosmicNgon,
  cosmicPolyInto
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

  // Smooth spring-eased numeric counter roll-up
  const rollUpText = (el, targetText, duration = 680) => {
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
    const decs = (numStr.split(".")[1] || "").length;
    const t0 = performance.now();
    const step = (now) => {
      const p = Math.min(1, (now - t0) / duration);
      const v = target * cosmicEase(p);
      el.textContent = pre + v.toFixed(decs) + suf;
      if (p < 1) requestAnimationFrame(step);
      else el.textContent = targetText;
    };
    requestAnimationFrame(step);
  };

  // Spring-gliding indicator for Apple/Cosmic segmented controls
  const createGlider = (container) => {
    if (!container) return { sync() {} };
    const glider = document.createElement("span");
    glider.className = "seg-glider";
    glider.setAttribute("aria-hidden", "true");
    container.prepend(glider);
    container.classList.add("has-glider");
    const st = { x: 0, y: 0, w: 0, h: 0, vx: 0, vy: 0, vw: 0, vh: 0, tx: 0, ty: 0, tw: 0, th: 0, init: false, raf: 0 };
    const apply = () => {
      glider.style.transform = `translate3d(${st.x.toFixed(2)}px, ${st.y.toFixed(2)}px, 0)`;
      glider.style.width = `${Math.max(0, st.w).toFixed(1)}px`;
      glider.style.height = `${Math.max(0, st.h).toFixed(1)}px`;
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
        Math.abs(st.x - st.tx) +
        Math.abs(st.y - st.ty) +
        Math.abs(st.w - st.tw) +
        Math.abs(st.h - st.th) +
        Math.abs(st.vx) +
        Math.abs(st.vw);
      if (err > 0.35) st.raf = requestAnimationFrame(tick);
      else {
        st.x = st.tx;
        st.y = st.ty;
        st.w = st.tw;
        st.h = st.th;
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
        st.x = st.tx;
        st.y = st.ty;
        st.w = st.tw;
        st.h = st.th;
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

  // Scroll-linked sapphire progress hairline & IntersectionObserver scroll reveals
  const updateScrollProgress = () => {
    const doc = document.documentElement;
    const max = Math.max(1, doc.scrollHeight - window.innerHeight);
    const p = Math.max(0, Math.min(1, window.scrollY / max));
    const bar = $("nav-progress");
    if (bar) bar.style.setProperty("--scroll-p", p.toFixed(4));
  };
  updateScrollProgress();
  on(window, "scroll", updateScrollProgress, { passive: true });
  on(window, "resize", updateScrollProgress, { passive: true });

  const revealEls = [...document.querySelectorAll(".reveal")];
  const triggerBenchCount = (el) => {
    const num = el.querySelector && el.querySelector("[data-count]");
    if (num && !num._counted) {
      num._counted = true;
      rollUpText(num, num.dataset.count, 720);
    }
  };
  if (!prefersReduced() && typeof IntersectionObserver !== "undefined") {
    document.documentElement.classList.add("cosmic-ready");
    const revIO = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          if (e.isIntersecting) {
            e.target.classList.add("is-revealed");
            triggerBenchCount(e.target);
            revIO.unobserve(e.target);
          }
        }
      },
      { threshold: 0.04, rootMargin: "0px 0px -24px 0px" }
    );
    for (const el of revealEls) {
      const r = el.getBoundingClientRect();
      if (r.top < window.innerHeight * 0.96) {
        el.classList.add("is-revealed");
        triggerBenchCount(el);
      } else {
        revIO.observe(el);
      }
    }
  } else {
    revealEls.forEach((el) => el.classList.add("is-revealed"));
  }

  // Hero telemetry counters roll-up
  rollUpText($("hero-stat-http"), "36.2k req/s", 760);
  rollUpText($("hero-stat-tests"), "183 ms", 720);
  rollUpText($("hero-stat-targets"), "6 Targets", 680);

  // Compile core WASM modules in parallel
  const [appMod, ckMod] = await Promise.all([
    compileWasm("wasm/app.wasm"),
    compileWasm("wasm/checker.wasm")
  ]);
  const app = (await WebAssembly.instantiate(appMod)).exports;
  const appOut = app.bytes_new(16384n);
  const visorVec = app.vec_new(128n);
  let compMod = null;
  let spockSeq = 0;
  let dstSeed = 4091;
  let activePreset = 0;
  let copyTimer = 0;
  const appCall = (fn, ...a) => (fn(...a, appOut), rStr(app, appOut));
  const appJson = (fn, ...a) => JSON.parse(appCall(fn, ...a));

  // ==========================================================================
  // 1. COSMIC-POWERED EVE PORCELAIN VISOR (`createCosmic` + `createSink` + `app.wasm`)
  // ==========================================================================
  const PALS = [
    ["#7dd3fc", "#0ea5e9", "rgba(0,113,227,", "rgba(56,189,248,", "#38bdf8"],
    ["#34d399", "#10b981", "rgba(16,185,129,", "rgba(52,211,153,", "#34d399"],
    ["#fb7185", "#ef4444", "rgba(239,68,68,", "rgba(251,113,133,", "#fb7185"]
  ];
  const COSMIC_MODES = ["ring", "wave", "snap", "grid"];
  const visorSink = createSink(180, { w: 960, h: 224, k: 135, c: 16, stagger: 0.35, seed: 4091 });
  sinkLayout(visorSink, "ring");

  // Cosmic orbital footprint shapes (from cosmic.customer0.dev)
  const ORB_SHAPES = [
    (k, out) => {
      const a = -Math.PI / 2 + k * Math.PI * 2;
      out[0] = Math.cos(a);
      out[1] = Math.sin(a);
    },
    (k, out) => cosmicPolyInto(cosmicNgon(6), k, out),
    (k, out) => cosmicPolyInto(cosmicNgon(4).map(([x, y]) => [x * 0.92, y * 0.92]), k, out),
    (k, out) => cosmicPolyInto(cosmicNgon(3), k, out)
  ];
  const ORB_N = 96;
  const ORB_PTS = new Float32Array(ORB_N * 2);
  const ORB_A = new Float32Array(2);
  const ORB_B = new Float32Array(2);

  const visor = {
    px: 0,
    py: 0,
    tx: 0,
    ty: 0,
    tone: 0,
    energy: 0.45,
    vis: true,
    modeIdx: 0
  };

  const setVisorCosmicMode = (modeName) => {
    const idx = COSMIC_MODES.indexOf(modeName);
    visor.modeIdx = idx >= 0 ? idx : (visor.modeIdx + 1) % COSMIC_MODES.length;
    const m = COSMIC_MODES[visor.modeIdx];
    sinkLayout(visorSink, m);
    if ($("visor-cosmic-mode")) {
      $("visor-cosmic-mode").textContent = `COSMIC · ${m.toUpperCase()} · CLICK TO MORPH`;
    }
    if (visorApp) visorApp.wake("morph");
  };

  const pulse = (t, e = 0.85, mode) => {
    visor.tone = t === "emerald" ? 1 : t === "ruby" ? 2 : 0;
    visor.energy = Math.max(visor.energy, e);
    if (mode) setVisorCosmicMode(mode);
    else if (visorApp) visorApp.wake("pulse");
  };

  const drawEye = (ctx, cx, cy, rx, ry, tilt, blk, p) => {
    const oy = Math.max(2.2, ry * (1 - blk * 0.88));
    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(tilt);
    ctx.fillStyle = stops(ctx.createRadialGradient(0, 0, rx * 0.12, 0, 0, rx * 2.1), [
      [0, `${p[3]}${(0.34 + visor.energy * 0.2).toFixed(3)})`],
      [0.5, `${p[2]}${(0.12 + visor.energy * 0.08).toFixed(3)})`],
      [1, `${p[2]}0)`]
    ]);
    ctx.beginPath();
    ctx.ellipse(0, 0, rx * 2.1, oy * 2.1, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.beginPath();
    ctx.ellipse(0, 0, rx, oy, 0, 0, Math.PI * 2);
    ctx.save();
    ctx.clip();
    ctx.fillStyle = stops(ctx.createRadialGradient(0, -oy * 0.18, rx * 0.08, 0, 0, rx * 1.05), [
      [0, "#e0f7ff"],
      [0.35, p[0]],
      [0.82, p[1]],
      [1, "#0369a1"]
    ]);
    ctx.fillRect(-rx - 2, -oy - 2, rx * 2 + 4, oy * 2 + 4);
    ctx.fillStyle = "rgba(6,12,26,0.34)";
    for (let y = -oy, st = Math.max(3, Math.round(oy / 7)); y < oy; y += st) {
      ctx.fillRect(-rx - 2, y, rx * 2 + 4, 1.15);
    }
    ctx.fillStyle = "rgba(255,255,255,0.22)";
    ctx.beginPath();
    ctx.ellipse(-rx * 0.2, -oy * 0.42, rx * 0.52, oy * 0.26, -0.1, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
    ctx.restore();
  };

  const visorCanvas = $("eve-visor-canvas");
  if (visorCanvas && typeof IntersectionObserver !== "undefined") {
    new IntersectionObserver(
      (es) => {
        visor.vis = es.some((e) => e.isIntersecting);
        if (visor.vis && visorApp) visorApp.wake("visible");
      },
      { threshold: 0.02 }
    ).observe(visorCanvas);
  }
  on(
    $("visor-chassis"),
    "pointermove",
    (e) => {
      const r = $("visor-chassis").getBoundingClientRect();
      visor.tx = Math.max(-1, Math.min(1, ((e.clientX - r.left) / Math.max(1, r.width)) * 2 - 1));
      visor.ty = Math.max(-1, Math.min(1, ((e.clientY - r.top) / Math.max(1, r.height)) * 2 - 1));
    },
    { passive: true }
  );
  on(
    $("visor-chassis"),
    "pointerleave",
    () => {
      visor.tx = visor.ty = 0;
    },
    { passive: true }
  );

  const visorApp = visorCanvas
    ? createCosmic(visorCanvas, {
        onResize(st) {
          visorSink.w = Math.max(240, st.w);
          visorSink.h = Math.max(120, st.h);
          sinkLayout(visorSink, COSMIC_MODES[visor.modeIdx]);
        },
        render(ctx, st, api) {
          const w = st.w;
          const h = st.h;
          if (!w || !h) return;
          api.region({
            x: 0,
            y: 0,
            w,
            h,
            onTap: () => {
              visor.energy = 0.92;
              setVisorCosmicMode();
            }
          });
          if (!visor.vis) return;
          const dt = prefersReduced() ? 0 : Math.min(0.05, st.dt || 0.016);
          const t = prefersReduced() ? 1.8 : st.t;
          visor.px += (visor.tx - visor.px) * Math.min(1, dt * 6 || 0.1);
          visor.py += (visor.ty - visor.py) * Math.min(1, dt * 6 || 0.1);
          visor.energy = Math.max(0.22, visor.energy - dt * 0.36);

          sinkStep(visorSink, dt || 0.016, t);

          const n = Number(
            app.app_visor_frame(
              BigInt(Math.round(t * 1000)),
              BigInt(Math.round(visor.px * 1000)),
              BigInt(Math.round(visor.py * 1000)),
              BigInt(visor.tone),
              BigInt(Math.round(visor.energy * 1000)),
              visorVec
            )
          );
          const v = new BigInt64Array(app.memory.buffer, Number(app.vec_ptr(visorVec)), n);
          const p = PALS[visor.tone];
          const sc = Math.min(1, w / 560);
          const ys = h / 224000;
          const ns = Number(v[8]);

          // Deep EVE obsidian ceramic glass gradient
          ctx.fillStyle = stops(
            ctx.createRadialGradient(w * (0.5 + visor.px * 0.08), h * 0.12, 10, w * 0.5, h * 0.55, w * 0.72),
            [
              [0, "#152542"],
              [0.45, "#0b1426"],
              [1, "#060b16"]
            ]
          );
          ctx.fillRect(0, 0, w, h);

          // Precision telemetry hairline grid
          ctx.strokeStyle = "rgba(148,163,184,0.05)";
          ctx.lineWidth = 1;
          ctx.beginPath();
          for (let x = (w * 0.5) % 36; x < w; x += 36) {
            ctx.moveTo(x, 0);
            ctx.lineTo(x, h);
          }
          for (let y = (h * 0.5) % 36; y < h; y += 36) {
            ctx.moveTo(0, y);
            ctx.lineTo(w, y);
          }
          ctx.stroke();

          // Cosmic Float32Array SoA trajectory guides + particles
          const view = { s: 1, ox: 0, oy: 0, x0: 0, y0: 0, x1: w, y1: h };
          if (!visorSink.settled && visorSink.age < 1.35) {
            ctx.save();
            ctx.setLineDash([3, 5]);
            ctx.lineDashOffset = -t * 22;
            ctx.strokeStyle = `${p[3]}0.15)`;
            ctx.lineWidth = 1;
            ctx.beginPath();
            sinkGuides(visorSink, ctx, view, 5);
            ctx.stroke();
            ctx.restore();
          }
          ctx.fillStyle = `${p[3]}0.22)`;
          ctx.beginPath();
          sinkDraw(visorSink, ctx, view, 2.2, 0, 48);
          ctx.fill();
          ctx.fillStyle = `${p[3]}0.62)`;
          ctx.beginPath();
          sinkDraw(visorSink, ctx, view, 3, 1, 48);
          ctx.fill();

          // Cosmic Sentinel-2-inspired morphing orbital proof reticle framing the visor
          const cx = w * 0.5 + (Number(v[3]) / 1000) * sc;
          const cy = h * 0.5 + (Number(v[4]) / 1000) * sc;
          const R = Math.min(w * 0.24, h * 0.39);
          const beat = 3.2;
          const ph = t / beat;
          const i0 = Math.floor(ph) % ORB_SHAPES.length;
          const i1 = (i0 + 1) % ORB_SHAPES.length;
          const fr = ph - Math.floor(ph);
          const m = cosmicEase(Math.max(0, Math.min(1, (fr - 0.62) / 0.38)));
          const s0 = ORB_SHAPES[i0];
          const s1 = ORB_SHAPES[i1];
          for (let k = 0; k < ORB_N; k++) {
            s0(k / ORB_N, ORB_A);
            s1(k / ORB_N, ORB_B);
            ORB_PTS[k * 2] = cx + (ORB_A[0] + (ORB_B[0] - ORB_A[0]) * m) * R * 1.55;
            ORB_PTS[k * 2 + 1] = cy + (ORB_A[1] + (ORB_B[1] - ORB_A[1]) * m) * R * 0.92;
          }
          ctx.save();
          ctx.setLineDash([4, 6]);
          ctx.lineDashOffset = -t * 16;
          ctx.strokeStyle = `${p[3]}0.20)`;
          ctx.lineWidth = 1.1;
          ctx.beginPath();
          ctx.moveTo(ORB_PTS[0], ORB_PTS[1]);
          for (let k = 1; k < ORB_N; k++) ctx.lineTo(ORB_PTS[k * 2], ORB_PTS[k * 2 + 1]);
          ctx.closePath();
          ctx.stroke();

          // Orbiting Cosmic proof-probe casting dashed telemetry beams onto the reticle
          const oa = t * 0.72;
          const satX = cx + Math.cos(oa) * R * 2.05;
          const satY = cy + Math.sin(oa) * R * 0.68;
          ctx.setLineDash([3, 5]);
          ctx.strokeStyle = `${p[3]}0.28)`;
          ctx.beginPath();
          const baseIdx = Math.floor(t * 10);
          for (let j = 0; j < 2; j++) {
            const g = (((Math.floor((j * ORB_N) / 2) + baseIdx) % ORB_N) + ORB_N) % ORB_N;
            ctx.moveTo(satX, satY);
            ctx.lineTo(ORB_PTS[g * 2], ORB_PTS[g * 2 + 1]);
          }
          ctx.stroke();
          ctx.setLineDash([]);
          ctx.fillStyle = p[4];
          ctx.beginPath();
          ctx.arc(satX, satY, 3.2, 0, Math.PI * 2);
          ctx.fill();
          ctx.restore();

          // app.wasm dual harmonic telemetry waves
          const wg = stops(ctx.createLinearGradient(0, 0, w, 0), [
            [0, `${p[3]}0)`],
            [0.2, `${p[3]}0.24)`],
            [0.5, `${p[3]}${(0.55 + visor.energy * 0.25).toFixed(3)})`],
            [0.8, `${p[3]}0.24)`],
            [1, `${p[3]}0)`]
          ]);
          const drawWave = (off, stColor, lw) => {
            ctx.beginPath();
            for (let i = 0; i < ns; i++) {
              const x = (i / (ns - 1)) * w;
              const y = h * 0.53 + Number(v[off + i]) * ys;
              i ? ctx.lineTo(x, y) : ctx.moveTo(x, y);
            }
            ctx.strokeStyle = stColor;
            ctx.lineWidth = lw;
            ctx.stroke();
          };
          drawWave(9, wg, 1.65);
          drawWave(9 + ns, `${p[3]}0.16)`, 1);

          // EVE luminescent optical eyes
          const blk = Number(v[0]) / 1000;
          const sx = w * (Number(v[5]) / 1000);
          ctx.fillStyle = stops(ctx.createRadialGradient(cx, cy, 10, cx, cy, 175 * sc), [
            [0, `${p[2]}${(0.24 + visor.energy * 0.16).toFixed(3)})`],
            [1, `${p[2]}0)`]
          ]);
          ctx.fillRect(0, 0, w, h);
          drawEye(ctx, cx - 54 * sc, cy, 31 * sc, 18.5 * sc, -0.09, blk, p);
          drawEye(ctx, cx + 54 * sc, cy, 31 * sc, 18.5 * sc, 0.09, blk, p);

          // Ceramic optical glass specular sweep + rim light
          ctx.fillStyle = stops(ctx.createLinearGradient(sx - 180, 0, sx + 140, h * 0.72), [
            [0, "rgba(255,255,255,0)"],
            [0.45, "rgba(255,255,255,0.055)"],
            [0.52, "rgba(255,255,255,0.095)"],
            [0.65, "rgba(255,255,255,0)"]
          ]);
          ctx.fillRect(0, 0, w, h);
          ctx.fillStyle = stops(ctx.createLinearGradient(w * 0.18, 0, w * 0.82, 0), [
            [0, "rgba(56,189,248,0)"],
            [0.5, "rgba(186,230,253,0.32)"],
            [1, "rgba(56,189,248,0)"]
          ]);
          ctx.fillRect(0, 0, w, 1.5);
        }
      })
    : null;

  // ==========================================================================
  // 2. COSMIC SPOCK COI STATE-GRAPH VISUALIZER (`createCosmic` + `solveLayout` + `createSink`)
  // ==========================================================================
  const spockSink = createSink(72, { w: 420, h: 86, k: 165, c: 19, stagger: 0.28, seed: 1337 });
  sinkLayout(spockSink, "ring");
  const spockVis = { isSafe: true, states: 18, vis: true, morphAge: 0 };
  const spockCanvas = $("spock-cosmic-canvas");
  if (spockCanvas && typeof IntersectionObserver !== "undefined") {
    new IntersectionObserver(
      (es) => {
        spockVis.vis = es.some((e) => e.isIntersecting);
        if (spockVis.vis && spockCosmic) spockCosmic.wake("visible");
      },
      { threshold: 0.02 }
    ).observe(spockCanvas);
  }
  const spockCosmic = spockCanvas
    ? createCosmic(spockCanvas, {
        onResize(st) {
          spockSink.w = Math.max(180, st.w);
          spockSink.h = Math.max(60, st.h);
          sinkLayout(spockSink, spockVis.isSafe ? "ring" : "snap");
        },
        render(ctx, st) {
          const w = st.w;
          const h = st.h;
          if (!w || !h || !spockVis.vis) return;
          const dt = prefersReduced() ? 0 : Math.min(0.05, st.dt || 0.016);
          const t = prefersReduced() ? 1.4 : st.t;
          spockVis.morphAge += dt;
          sinkStep(spockSink, dt || 0.016, t);

          ctx.fillStyle = stops(ctx.createRadialGradient(w * 0.5, 0, 8, w * 0.5, h * 0.6, w * 0.72), [
            [0, spockVis.isSafe ? "#102833" : "#2d1220"],
            [0.6, "#0b1426"],
            [1, "#060b16"]
          ]);
          ctx.fillRect(0, 0, w, h);

          // Cosmic Float32Array SoA background state constellation
          const view = { s: 1, ox: 0, oy: 0, x0: 0, y0: 0, x1: w, y1: h };
          const colSoft = spockVis.isSafe ? "rgba(52,211,153,0.22)" : "rgba(251,113,133,0.24)";
          const colFast = spockVis.isSafe ? "rgba(52,211,153,0.72)" : "rgba(251,113,133,0.85)";
          if (!spockSink.settled && spockSink.age < 1.1) {
            ctx.save();
            ctx.setLineDash([2, 4]);
            ctx.strokeStyle = colSoft;
            ctx.beginPath();
            sinkGuides(spockSink, ctx, view, 4);
            ctx.stroke();
            ctx.restore();
          }
          ctx.fillStyle = colSoft;
          ctx.beginPath();
          sinkDraw(spockSink, ctx, view, 2, 0, 32);
          ctx.fill();
          ctx.fillStyle = colFast;
          ctx.beginPath();
          sinkDraw(spockSink, ctx, view, 2.8, 1, 32);
          ctx.fill();

          // Solve crisp node coordinates using Cosmic's `row()` + `solveLayout()`!
          const labels = spockVis.isSafe
            ? ["INIT", "AUTH", "CREDIT", "DEBIT", "HOLD", "RELEASE"]
            : ["INIT", "DEBIT", "FORCE_DEBIT", "VIOLATION"];
          const tree = row(
            { pad: [34, 16, 12, 16], gap: 10 },
            ...labels.map((lb, idx) => ({ id: "n" + idx, grow: 1, h: 28, label: lb }))
          );
          const lay = solveLayout(tree, { x: 0, y: 0, w, h });
          const pts = labels.map((_, idx) => {
            const r = lay.byId["n" + idx];
            return { cx: r.x + r.w * 0.5, cy: r.y + r.h * 0.5, w: r.w, label: labels[idx] };
          });

          // Animated dashed transition edges between solved Cosmic rects
          ctx.save();
          ctx.setLineDash([4, 4]);
          ctx.lineDashOffset = -t * (spockVis.isSafe ? 16 : 34);
          ctx.strokeStyle = spockVis.isSafe ? "rgba(52,211,153,0.65)" : "rgba(251,113,133,0.85)";
          ctx.lineWidth = 1.6;
          ctx.beginPath();
          for (let i = 0; i < pts.length - 1; i++) {
            ctx.moveTo(pts[i].cx, pts[i].cy);
            ctx.lineTo(pts[i + 1].cx, pts[i + 1].cy);
          }
          ctx.stroke();
          ctx.restore();

          // Draw solved state nodes with opaque dark porcelain backing so dashed edges stay crisp
          ctx.font = '600 9.5px "SF Mono", ui-monospace, Menlo, monospace';
          ctx.textAlign = "center";
          ctx.textBaseline = "middle";
          pts.forEach((pt, idx) => {
            const isEndAlert = !spockVis.isSafe && idx === pts.length - 1;
            const pulseR = 1 + 0.06 * Math.sin(t * 4.5 - idx * 0.7);
            const tw = ctx.measureText(pt.label).width;
            const bw = Math.min(pt.w - 2, Math.max(52, tw + 16));
            const bh = 22;
            ctx.save();
            ctx.translate(pt.cx, pt.cy);
            ctx.scale(isEndAlert ? pulseR : 1, isEndAlert ? pulseR : 1);
            ctx.beginPath();
            ctx.roundRect(-bw / 2, -bh / 2, bw, bh, 7);
            ctx.fillStyle = "#0b1426";
            ctx.fill();
            ctx.fillStyle = isEndAlert
              ? "rgba(239,68,68,0.28)"
              : spockVis.isSafe
                ? "rgba(16,185,129,0.20)"
                : "rgba(56,189,248,0.18)";
            ctx.strokeStyle = isEndAlert
              ? "#fb7185"
              : spockVis.isSafe
                ? "rgba(52,211,153,0.72)"
                : "rgba(125,211,252,0.68)";
            ctx.lineWidth = 1.25;
            ctx.fill();
            ctx.stroke();
            ctx.fillStyle = isEndAlert ? "#fecdd3" : spockVis.isSafe ? "#a7f3d0" : "#e0f2fe";
            ctx.fillText(pt.label, 0, 0.5);
            ctx.restore();
          });
        }
      })
    : null;

  // ==========================================================================
  // 3. COSMIC 240-NODE SoA CHAOS FIELD (`#dst-cosmic-canvas`)
  // ==========================================================================
  const DST_N = 240;
  const dstSink = createSink(DST_N, { w: 980, h: 108, k: 155, c: 17, stagger: 0.32, seed: 4091 });
  const dstState = {
    mode: "crash", // "crash" | "worlds"
    stepA: 6,
    stepB: 15,
    vis: true,
    waveAge: 0,
    shrinkTimer: 0
  };

  const retargetDstShrink = (stepA, stepB) => {
    const W = dstSink.w || 980;
    const H = dstSink.h || 108;
    const ax = ((stepA - 0.5) / 24) * (W - 48) + 24;
    const bx = ((stepB - 0.5) / 24) * (W - 48) + 24;
    const cy = H * 0.47;
    for (let i = 0; i < DST_N; i++) {
      dstSink.ox[i] = dstSink.x[i];
      dstSink.oy[i] = dstSink.y[i];
      if (i < 16) {
        const a = (i / 16) * Math.PI * 2;
        const r = 7 + (i % 3) * 4;
        dstSink.tx[i] = ax + Math.cos(a) * r;
        dstSink.ty[i] = cy + Math.sin(a) * r;
      } else if (i < 32) {
        const a = ((i - 16) / 16) * Math.PI * 2;
        const r = 7 + (i % 3) * 4;
        dstSink.tx[i] = bx + Math.cos(a) * r;
        dstSink.ty[i] = cy + Math.sin(a) * r;
      } else {
        // 208 skipped events recede softly into calm peripheral baseline
        const u = (i - 32) / (DST_N - 32);
        const colX = 20 + u * (W - 40);
        const rowY = i % 2 === 0 ? H * 0.24 : H * 0.86;
        dstSink.tx[i] = colX;
        dstSink.ty[i] = rowY + Math.sin(i * 1.7) * 5;
      }
    }
    dstSink.mode = "snap";
    dstSink.age = 0;
    dstSink.settled = false;
  };

  const dstCanvas = $("dst-cosmic-canvas");
  if (dstCanvas && typeof IntersectionObserver !== "undefined") {
    new IntersectionObserver(
      (es) => {
        dstState.vis = es.some((e) => e.isIntersecting);
        if (dstState.vis && dstCosmic) dstCosmic.wake("visible");
      },
      { threshold: 0.02 }
    ).observe(dstCanvas);
  }
  const dstCosmic = dstCanvas
    ? createCosmic(dstCanvas, {
        onResize(st) {
          dstSink.w = Math.max(240, st.w);
          dstSink.h = Math.max(76, st.h);
          if (dstState.mode === "worlds") sinkLayout(dstSink, "grid");
          else retargetDstShrink(dstState.stepA, dstState.stepB);
        },
        render(ctx, st) {
          const w = st.w;
          const h = st.h;
          if (!w || !h || !dstState.vis) return;
          const dt = prefersReduced() ? 0 : Math.min(0.05, st.dt || 0.016);
          const t = prefersReduced() ? 1.5 : st.t;
          dstState.waveAge += dt;
          sinkStep(dstSink, dt || 0.016, t);

          ctx.fillStyle = stops(ctx.createRadialGradient(w * 0.5, 0, 12, w * 0.5, h * 0.65, w * 0.72), [
            [0, dstState.mode === "worlds" ? "#0f2930" : "#15233d"],
            [0.58, "#0b1426"],
            [1, "#060b16"]
          ]);
          ctx.fillRect(0, 0, w, h);

          // Subtle 24-slot tick baseline matching the 24 timeline cells below
          ctx.strokeStyle = "rgba(148,163,184,0.08)";
          ctx.lineWidth = 1;
          ctx.beginPath();
          for (let s = 1; s <= 24; s++) {
            const x = ((s - 0.5) / 24) * (w - 48) + 24;
            ctx.moveTo(x, h - 8);
            ctx.lineTo(x, h);
          }
          ctx.stroke();

          const view = { s: 1, ox: 0, oy: 0, x0: 0, y0: 0, x1: w, y1: h };

          // Dashed trajectory guides during active spring morph
          if (!dstSink.settled && dstSink.age < 1.35) {
            ctx.save();
            ctx.setLineDash([3, 5]);
            ctx.lineDashOffset = -t * 26;
            ctx.strokeStyle =
              dstState.mode === "worlds" ? "rgba(52,211,153,0.18)" : "rgba(56,189,248,0.17)";
            ctx.lineWidth = 1;
            ctx.beginPath();
            sinkGuides(dstSink, ctx, view, 5);
            ctx.stroke();
            ctx.restore();
          }

          if (dstState.mode === "worlds") {
            ctx.fillStyle = "rgba(52,211,153,0.34)";
            ctx.beginPath();
            sinkDraw(dstSink, ctx, view, 2.4, 0, 36);
            ctx.fill();
            ctx.fillStyle = "rgba(56,189,248,0.85)";
            ctx.beginPath();
            sinkDraw(dstSink, ctx, view, 3.2, 1, 36);
            ctx.fill();

            // Emerald verification sweep beam
            const sx = ((dstState.waveAge * 0.72) % 1.4) * w - w * 0.2;
            if (dstState.waveAge < 2.2) {
              ctx.fillStyle = stops(ctx.createLinearGradient(sx - 60, 0, sx + 60, 0), [
                [0, "rgba(16,185,129,0)"],
                [0.5, "rgba(52,211,153,0.22)"],
                [1, "rgba(16,185,129,0)"]
              ]);
              ctx.fillRect(Math.max(0, sx - 60), 0, 120, h);
            }
          } else {
            // Draw 208 dimmed non-causal particles
            ctx.fillStyle = "rgba(148,163,184,0.28)";
            ctx.beginPath();
            for (let i = 32; i < DST_N; i++) {
              ctx.rect(dstSink.x[i] - 1.1, dstSink.y[i] - 1.1, 2.2, 2.2);
            }
            ctx.fill();

            // Draw causal cluster A (sapphire) & cluster B (ruby)
            ctx.fillStyle = "#38bdf8";
            ctx.beginPath();
            for (let i = 0; i < 16; i++) {
              ctx.rect(dstSink.x[i] - 1.7, dstSink.y[i] - 1.7, 3.4, 3.4);
            }
            ctx.fill();
            ctx.fillStyle = "#fb7185";
            ctx.beginPath();
            for (let i = 16; i < 32; i++) {
              ctx.rect(dstSink.x[i] - 1.7, dstSink.y[i] - 1.7, 3.4, 3.4);
            }
            ctx.fill();

            // Pulsing causal fault arc linking #stepA -> #stepB
            const ax = ((dstState.stepA - 0.5) / 24) * (w - 48) + 24;
            const bx = ((dstState.stepB - 0.5) / 24) * (w - 48) + 24;
            const cy = h * 0.47;
            const midX = (ax + bx) * 0.5;
            const arcY = Math.max(16, cy - 30);

            ctx.save();
            const grad = ctx.createLinearGradient(ax, cy, bx, cy);
            grad.addColorStop(0, "#38bdf8");
            grad.addColorStop(1, "#fb7185");
            ctx.setLineDash([5, 5]);
            ctx.lineDashOffset = -t * 28;
            ctx.strokeStyle = grad;
            ctx.lineWidth = 1.8;
            ctx.beginPath();
            ctx.moveTo(ax, cy);
            ctx.quadraticCurveTo(midX, arcY, bx, cy);
            ctx.stroke();
            ctx.setLineDash([]);

            const drawFocal = (x, color, glow, tag) => {
              const r = 12 + Math.sin(t * 4) * 1.8;
              ctx.strokeStyle = glow;
              ctx.lineWidth = 1.4;
              ctx.beginPath();
              ctx.arc(x, cy, r, 0, Math.PI * 2);
              ctx.stroke();
              ctx.fillStyle = color;
              ctx.beginPath();
              ctx.arc(x, cy, 4.2, 0, Math.PI * 2);
              ctx.fill();
              ctx.font = '600 9.5px "SF Mono", ui-monospace, Menlo, monospace';
              const tw = ctx.measureText(tag).width + 12;
              const ly = Math.min(h - 16, cy + 28);
              ctx.fillStyle = "rgba(9,16,31,0.88)";
              ctx.strokeStyle = glow;
              ctx.lineWidth = 1;
              ctx.beginPath();
              ctx.roundRect(x - tw / 2, ly - 9, tw, 18, 6);
              ctx.fill();
              ctx.stroke();
              ctx.textAlign = "center";
              ctx.textBaseline = "middle";
              ctx.fillStyle = color;
              ctx.fillText(tag, x, ly + 0.5);
            };
            drawFocal(ax, "#7dd3fc", "rgba(56,189,248,0.48)", `#${dstState.stepA} NET`);
            drawFocal(bx, "#fda4af", "rgba(251,113,133,0.52)", `#${dstState.stepB} DISK`);
            ctx.restore();
          }
        }
      })
    : null;

  // ==========================================================================
  // 4. ANIMATED SVG SIGNAL ORBS ON THE `S2 == S3` QUINE LOOP
  // ==========================================================================
  const quineSvg = $("quine-svg");
  const orb1 = $("quine-orb-1");
  const orb2 = $("quine-orb-2");
  let quineVisible = true;
  if (quineSvg && typeof IntersectionObserver !== "undefined") {
    new IntersectionObserver(
      (es) => {
        quineVisible = es.some((e) => e.isIntersecting);
      },
      { threshold: 0.02 }
    ).observe(quineSvg);
  }
  const samplePolyline = (pts, u) => {
    let total = 0;
    const lens = [];
    for (let i = 0; i < pts.length - 1; i++) {
      const d = Math.hypot(pts[i + 1][0] - pts[i][0], pts[i + 1][1] - pts[i][1]);
      lens.push(d);
      total += d;
    }
    let dist = (u % 1) * total;
    for (let i = 0; i < lens.length; i++) {
      if (dist <= lens[i] || i === lens.length - 1) {
        const f = lens[i] ? dist / lens[i] : 0;
        return [
          pts[i][0] + (pts[i + 1][0] - pts[i][0]) * f,
          pts[i][1] + (pts[i + 1][1] - pts[i][1]) * f
        ];
      }
      dist -= lens[i];
    }
    return pts[0];
  };
  const QUINE_LOOP_TOP = [
    [136, 77],
    [180, 77],
    [312, 77],
    [370, 77],
    [441, 77]
  ];
  const QUINE_LOOP_PULL = [
    [441, 106],
    [441, 146],
    [148, 146],
    [68, 146],
    [68, 108]
  ];
  if (orb1 && orb2 && !prefersReduced()) {
    const animateOrbs = (ts) => {
      if (quineVisible) {
        const u1 = (ts * 0.00038) % 1;
        const u2 = (ts * 0.00032 + 0.5) % 1;
        const [x1, y1] = samplePolyline(QUINE_LOOP_TOP, u1);
        const [x2, y2] = samplePolyline(QUINE_LOOP_PULL, u2);
        orb1.setAttribute("cx", x1.toFixed(1));
        orb1.setAttribute("cy", y1.toFixed(1));
        orb2.setAttribute("cx", x2.toFixed(1));
        orb2.setAttribute("cy", y2.toFixed(1));
      }
      requestAnimationFrame(animateOrbs);
    };
    requestAnimationFrame(animateOrbs);
  }

  // ==========================================================================
  // 5. LIVE WASM VERIFIER (`checker.wasm`) & SELF-HOSTED COMPILER (`ultrac_compiler.wasm`)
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
  // 6. FORMALLY VERIFIED SiteUI EVENT BRIDGES (`app.wasm` + Cosmic Choreography)
  // ==========================================================================
  const osBtns = document.querySelectorAll(".os-btn");
  const tTabs = document.querySelectorAll(".target-tab");
  const svgNodes = document.querySelectorAll("[data-svg-target]");

  osBtns.forEach((b) =>
    on(b, "click", () => {
      app.SET_OS(BigInt(b.dataset.osIdx || 0));
      const c = app.GET_OS();
      setTabs(osBtns, (x) => BigInt(x.dataset.osIdx || 0) === c);
      $("install-command").textContent = appCall(app.app_install_cmd, c);
      replayClass($("install-command"), "is-tick", 360);
    })
  );

  on($("copy-install"), "click", () => {
    const lbl = $("copy-install").querySelector(".copy-label");
    const done = () => {
      $("copy-install").classList.add("is-copied");
      lbl.textContent = "Copied";
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        $("copy-install").classList.remove("is-copied");
        lbl.textContent = "Copy";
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
    setTabs(tTabs, (b) => Number(b.dataset.targetIdx) === t.idx);
    svgNodes.forEach((n) => n.classList.toggle("is-active", Number(n.dataset.targetIdx) === t.idx));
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
    if (!boot) {
      replayClass($("target-spec-pane"), "is-morph", 460);
      replayClass(quineSvg, "is-pulse", 620);
      pulse("sapphire", 0.72, COSMIC_MODES[t.idx % COSMIC_MODES.length]);
    }
  };
  [...tTabs, ...svgNodes].forEach((el) =>
    on(el, "click", () => selectTarget(Number(el.dataset.targetIdx || 0)))
  );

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

    // Drive Cosmic COI mini-visualizer & optical sweep
    spockVis.isSafe = !!p.isSafe;
    spockVis.states = ck.states;
    spockVis.morphAge = 0;
    sinkLayout(spockSink, p.isSafe ? "ring" : "snap");
    if ($("spock-cosmic-label")) {
      $("spock-cosmic-label").textContent = p.isSafe
        ? `COSMIC COI · ${ck.states} STATES PROVED`
        : "COSMIC COI · COUNTEREXAMPLE TRACE";
    }
    if (spockCosmic) spockCosmic.wake("spock");

    if (!boot) {
      replayClass($("spock-verdict-card"), "is-morph", 480);
      replayClass($("spock-code-frame"), p.isSafe ? "is-sweep-safe" : "is-sweep-alert", 740);
    }

    if (p.isSafe && $("hero-stat-proof")) {
      $("hero-stat-proof").textContent = p.ms;
      if (!boot) replayClass($("hero-stat-proof"), "is-tick", 440);
    }
    setHeader(p.headerTiming, p.headerActivity);
    pulse(boot ? "sapphire" : p.tone, 0.85, boot ? undefined : p.isSafe ? "ring" : "snap");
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
        "dst-strip": d.stripHtml,
        "dst-callout": d.calloutHtml.replace("__MS__", String(ms))
      },
      "innerHTML"
    );

    // Cosmic 240-SOA Chaos Choreography + 24-cell shrink / verification wave
    const strip = $("dst-strip");
    clearTimeout(dstState.shrinkTimer);
    if (worldsMode) {
      dstState.mode = "worlds";
      dstState.waveAge = 0;
      sinkLayout(dstSink, "grid");
      if ($("dst-cosmic-label")) {
        $("dst-cosmic-label").textContent = "COSMIC 240-SOA · 1,000 WORLDS VERIFIED";
      }
      if (!silent) {
        replayClass(strip, "is-sweeping", 1050);
        rollUpText($("dst-m-shrink"), d.shrinkStr, 540);
      }
    } else {
      dstState.mode = "crash";
      dstState.stepA = Number(d.stepA || 6);
      dstState.stepB = Number(d.stepB || 15);
      if ($("dst-cosmic-label")) {
        $("dst-cosmic-label").textContent = `COSMIC 240-SOA · SHRUNK [#${dstState.stepA} NET, #${dstState.stepB} DISK]`;
      }
      if (!silent && !prefersReduced()) {
        // Phase 1: chaos scatter wave -> Phase 2: delta-debug snap onto exact 2 causal nodes
        sinkLayout(dstSink, "wave");
        replayClass(strip, "is-shrinking", 980);
        dstState.shrinkTimer = setTimeout(() => {
          retargetDstShrink(dstState.stepA, dstState.stepB);
          if (dstCosmic) dstCosmic.wake("shrink");
        }, 210);
      } else {
        retargetDstShrink(dstState.stepA, dstState.stepB);
      }
    }
    if (dstCosmic) dstCosmic.wake("dst");

    if (!silent) {
      setHeader(`${ms} MS ${worldsMode ? "SWEEP" : "DST"}`, d.headerActivity);
      pulse(d.visorTone, 0.88, worldsMode ? "grid" : "wave");
    }
  };
  on($("btn-dst-crash"), "click", () => runDst(false, false));
  on($("btn-dst-verify"), "click", () => runDst(true, false));

  // Playground presets & live offline WASM compiler/checker
  const pBtns = document.querySelectorAll("[data-preset]");
  const ed = $("pg-editor");
  const gut = $("pg-gutter");
  const pgOutCol = $("pg-output-col");
  const syncGut = () => {
    gut.textContent = Array.from(
      { length: Math.max(ed.value.split("\n").length, 14) },
      (_, i) => i + 1
    ).join("\n");
  };
  on(ed, "input", syncGut);
  on(ed, "scroll", () => {
    gut.scrollTop = ed.scrollTop;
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
    if (!boot) {
      replayClass(ed.parentElement, "is-preset-swap", 320);
    }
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
    replayClass(pgOutCol, r.tone === "is-alert" ? "is-flash-alert" : "is-flash-safe", 640);
    if (r.size && r.size !== "—") rollUpText($("pg-m-size"), r.size, 380);
    setHeader(r.headerTiming, r.headerActivity);
    pulse(r.visorTone, 0.92, r.tone === "is-alert" ? "snap" : "ring");
  };

  const verifySrc = async (src, args) => {
    if (/^\s*io\s+\w+/m.test(src) && !/^\s*state\s+\w+/m.test(src)) {
      const c = await runCompiler(src, args, (m) => {
        $("pg-log").textContent = m;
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
    try {
      applyPg((await verifySrc(ed.value, $("pg-args").value)).fmt);
    } catch (e) {
      setTone($("pg-m-verdict"), "is-alert");
      $("pg-log").textContent = `✕ ${e.message}`;
    } finally {
      if (pgOutCol) pgOutCol.classList.remove("is-compiling");
      $("btn-pg-run").disabled = false;
    }
  });

  // 7. Chrome Built-in AI (`LanguageModel`) bridge using app.wasm's micro-spec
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
      return;
    }
    $("btn-pg-ai").disabled = true;
    $("pg-ms").textContent = "AI THINKING…";
    if (pgOutCol) pgOutCol.classList.add("is-compiling");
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
      if (pgOutCol) pgOutCol.classList.remove("is-compiling");
      $("btn-pg-ai").disabled = false;
    }
  });

  // Expose Cosmic telemetry handle for live inspection
  window.__ultraCosmic = {
    version: "cosmic-v0.1.0+ultra-v0.77",
    visor: {
      app: visorApp,
      sink: visorSink,
      cycleMode: () => setVisorCosmicMode()
    },
    spock: { app: spockCosmic, sink: spockSink, state: spockVis },
    dst: { app: dstCosmic, sink: dstSink, state: dstState }
  };

  loadPreset(0, true);
  runSpock(0, true);
  runDst(false, true);
})();
