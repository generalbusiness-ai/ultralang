/* ==========================================================================
   UltraLang — Studio-Lit EVE Ceramic Optical Visor Canvas
   Zero external CDN deps · Retina DPI · 60fps Pointer-Tracked Specular Sheen
   Reacts live to checker.wasm, site_engine.wasm, and ultrac_compiler.wasm
   ========================================================================== */

(function (global) {
  "use strict";

  const canvas = document.getElementById("eve-visor-canvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d", { alpha: false });
  if (!ctx) return;

  const state = {
    w: 936,
    h: 224,
    dpr: Math.min(window.devicePixelRatio || 1, 2),
    px: 0,
    py: 0,
    tx: 0,
    ty: 0,
    t: 0,
    blink: 0,
    nextBlink: 3.4,
    pulseTone: "sapphire", // sapphire | emerald | ruby
    pulseEnergy: 0.35,
    visible: true,
  };

  function resize() {
    const rect = canvas.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    state.w = rect.width;
    state.h = rect.height;
    state.dpr = Math.min(window.devicePixelRatio || 1, 2);
    canvas.width = Math.round(state.w * state.dpr);
    canvas.height = Math.round(state.h * state.dpr);
  }

  resize();
  window.addEventListener("resize", resize, { passive: true });

  const chassis = document.getElementById("visor-chassis");
  if (chassis) {
    chassis.addEventListener(
      "pointermove",
      (ev) => {
        const r = chassis.getBoundingClientRect();
        const nx = ((ev.clientX - r.left) / Math.max(1, r.width)) * 2 - 1;
        const ny = ((ev.clientY - r.top) / Math.max(1, r.height)) * 2 - 1;
        state.tx = Math.max(-1, Math.min(1, nx));
        state.ty = Math.max(-1, Math.min(1, ny));
      },
      { passive: true }
    );
    chassis.addEventListener(
      "pointerleave",
      () => {
        state.tx = 0;
        state.ty = 0;
      },
      { passive: true }
    );
  }

  if (typeof IntersectionObserver !== "undefined") {
    const io = new IntersectionObserver(
      (entries) => {
        state.visible = entries.some((e) => e.isIntersecting);
      },
      { threshold: 0.05 }
    );
    io.observe(canvas);
  }

  function triggerPulse(tone, energy) {
    state.pulseTone = tone || "sapphire";
    state.pulseEnergy = Math.max(state.pulseEnergy, energy || 1.0);
  }

  function getPalette(tone) {
    if (tone === "emerald") {
      return {
        core: "#34d399",
        mid: "#10b981",
        glow: "rgba(16, 185, 129,",
        rim: "rgba(52, 211, 153,",
      };
    }
    if (tone === "ruby") {
      return {
        core: "#fb7185",
        mid: "#ef4444",
        glow: "rgba(239, 68, 68,",
        rim: "rgba(251, 113, 133,",
      };
    }
    return {
      core: "#7dd3fc",
      mid: "#0ea5e9",
      glow: "rgba(0, 113, 227,",
      rim: "rgba(56, 189, 248,",
    };
  }

  function drawVisorEye(cx, cy, rx, ry, tilt, blinkAmt, pal) {
    const openY = Math.max(2.2, ry * (1 - blinkAmt * 0.88));
    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(tilt);

    // Volumetric sapphire ambient bloom
    const bloom = ctx.createRadialGradient(0, 0, rx * 0.12, 0, 0, rx * 2.1);
    bloom.addColorStop(0, `${pal.rim} ${(0.34 + state.pulseEnergy * 0.2).toFixed(3)})`);
    bloom.addColorStop(0.5, `${pal.glow} ${(0.12 + state.pulseEnergy * 0.08).toFixed(3)})`);
    bloom.addColorStop(1, `${pal.glow} 0)`);
    ctx.fillStyle = bloom;
    ctx.beginPath();
    ctx.ellipse(0, 0, rx * 2.1, openY * 2.1, 0, 0, Math.PI * 2);
    ctx.fill();

    // Sculpted EVE eye aperture silhouette
    ctx.beginPath();
    ctx.ellipse(0, 0, rx, openY, 0, 0, Math.PI * 2);
    ctx.save();
    ctx.clip();

    const eyeGrad = ctx.createRadialGradient(0, -openY * 0.18, rx * 0.08, 0, 0, rx * 1.05);
    eyeGrad.addColorStop(0, "#e0f7ff");
    eyeGrad.addColorStop(0.35, pal.core);
    eyeGrad.addColorStop(0.82, pal.mid);
    eyeGrad.addColorStop(1, "#0369a1");
    ctx.fillStyle = eyeGrad;
    ctx.fillRect(-rx - 2, -openY - 2, rx * 2 + 4, openY * 2 + 4);

    // Crisp OLED micro-scanline louvers (EVE signature detail)
    ctx.fillStyle = "rgba(6, 12, 26, 0.34)";
    const pitch = Math.max(3, Math.round(openY / 7));
    for (let y = -openY; y < openY; y += pitch) {
      ctx.fillRect(-rx - 2, y, rx * 2 + 4, 1.15);
    }

    // Subtle glass specular highlight inside aperture
    ctx.fillStyle = "rgba(255, 255, 255, 0.22)";
    ctx.beginPath();
    ctx.ellipse(-rx * 0.2, -openY * 0.42, rx * 0.52, openY * 0.26, -0.1, 0, Math.PI * 2);
    ctx.fill();

    ctx.restore();
    ctx.restore();
  }

  function drawFrame(dt) {
    const w = state.w;
    const h = state.h;
    const dpr = state.dpr;

    state.t += dt;
    state.px += (state.tx - state.px) * Math.min(1, dt * 6);
    state.py += (state.ty - state.py) * Math.min(1, dt * 6);
    state.pulseEnergy = Math.max(0.18, state.pulseEnergy - dt * 0.42);

    // Gentle organic blink every ~4-6s
    state.nextBlink -= dt;
    if (state.nextBlink <= 0) {
      state.blink = 1;
      state.nextBlink = 4.2 + ((Math.sin(state.t * 3.1) + 1) * 1.4);
    }
    if (state.blink > 0) {
      state.blink = Math.max(0, state.blink - dt * 5.2);
    }
    const blinkCurve = Math.sin(state.blink * Math.PI);
    const pal = getPalette(state.pulseTone);

    ctx.save();
    ctx.scale(dpr, dpr);

    // 1. Deep obsidian curved optical glass base
    const bg = ctx.createRadialGradient(
      w * (0.5 + state.px * 0.08),
      h * 0.12,
      10,
      w * 0.5,
      h * 0.55,
      w * 0.72
    );
    bg.addColorStop(0, "#152542");
    bg.addColorStop(0.45, "#0b1426");
    bg.addColorStop(1, "#060b16");
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, w, h);

    // 2. Subtle precision architectural grid
    ctx.strokeStyle = "rgba(148, 163, 184, 0.055)";
    ctx.lineWidth = 1;
    const step = 36;
    ctx.beginPath();
    for (let x = (w * 0.5) % step; x < w; x += step) {
      ctx.moveTo(x, 0);
      ctx.lineTo(x, h);
    }
    for (let y = (h * 0.5) % step; y < h; y += step) {
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
    }
    ctx.stroke();

    // 3. Horizon optical telemetry wave (driven by real UltraWasm.sampleOrbitSeal when ready)
    const W = global.UltraWasm;
    const seedTick = Math.floor(state.t * 14);
    const wasmJitter =
      W && typeof W.sampleOrbitSeal === "function"
        ? ((W.sampleOrbitSeal(4091, seedTick) % 100) / 100) * 0.15
        : 0.05;

    ctx.save();
    const waveY = h * 0.53;
    const waveGrad = ctx.createLinearGradient(0, 0, w, 0);
    waveGrad.addColorStop(0, `${pal.rim} 0)`);
    waveGrad.addColorStop(0.2, `${pal.rim} 0.24)`);
    waveGrad.addColorStop(0.5, `${pal.rim} ${(0.52 + state.pulseEnergy * 0.25).toFixed(3)})`);
    waveGrad.addColorStop(0.8, `${pal.rim} 0.24)`);
    waveGrad.addColorStop(1, `${pal.rim} 0)`);

    // Primary luminous harmonic ribbon
    ctx.beginPath();
    const amp = (10 + state.pulseEnergy * 14 + wasmJitter * 8) * (h / 224);
    for (let x = 0; x <= w; x += 6) {
      const u = x / w;
      const env = Math.sin(u * Math.PI);
      const y =
        waveY +
        Math.sin(u * 14 - state.t * 2.1) * amp * env +
        Math.sin(u * 29 + state.t * 3.4) * (amp * 0.28) * env;
      if (x === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.strokeStyle = waveGrad;
    ctx.lineWidth = 1.6;
    ctx.stroke();

    // Secondary whisper harmonic
    ctx.beginPath();
    for (let x = 0; x <= w; x += 8) {
      const u = x / w;
      const env = Math.sin(u * Math.PI);
      const y =
        waveY +
        Math.cos(u * 11 + state.t * 1.6) * (amp * 0.6) * env;
      if (x === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.strokeStyle = `${pal.rim} 0.16)`;
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.restore();

    // 4. Sculpted EVE Bioluminescent Optical Eyes (centered, calm, iconic)
    const scale = Math.min(1, w / 560);
    const eyeGap = 54 * scale;
    const eyeRx = 31 * scale;
    const eyeRy = 18.5 * scale;
    const cx = w * 0.5 + state.px * 16 * scale;
    const cy = h * 0.5 + state.py * 7 * scale;

    // Soft unifying visor aura behind eyes
    const centerGlow = ctx.createRadialGradient(cx, cy, 10, cx, cy, 170 * scale);
    centerGlow.addColorStop(0, `${pal.glow} ${(0.22 + state.pulseEnergy * 0.16).toFixed(3)})`);
    centerGlow.addColorStop(1, `${pal.glow} 0)`);
    ctx.fillStyle = centerGlow;
    ctx.fillRect(0, 0, w, h);

    drawVisorEye(cx - eyeGap, cy, eyeRx, eyeRy, -0.09, blinkCurve, pal);
    drawVisorEye(cx + eyeGap, cy, eyeRx, eyeRy, 0.09, blinkCurve, pal);

    // 5. Studio softbox curved glass specular sweep (pointer-tracked)
    const sheenX = w * (0.38 + state.px * 0.18);
    const sheen = ctx.createLinearGradient(sheenX - 180, 0, sheenX + 140, h * 0.72);
    sheen.addColorStop(0, "rgba(255, 255, 255, 0)");
    sheen.addColorStop(0.45, "rgba(255, 255, 255, 0.055)");
    sheen.addColorStop(0.52, "rgba(255, 255, 255, 0.095)");
    sheen.addColorStop(0.65, "rgba(255, 255, 255, 0)");
    ctx.fillStyle = sheen;
    ctx.fillRect(0, 0, w, h);

    // Upper sapphire glass rim reflection
    const topRim = ctx.createLinearGradient(w * 0.18, 0, w * 0.82, 0);
    topRim.addColorStop(0, "rgba(56, 189, 248, 0)");
    topRim.addColorStop(0.5, "rgba(186, 230, 253, 0.28)");
    topRim.addColorStop(1, "rgba(56, 189, 248, 0)");
    ctx.fillStyle = topRim;
    ctx.fillRect(0, 0, w, 1.5);

    ctx.restore();
  }

  let lastTs = performance.now();
  function loop(ts) {
    const dt = Math.min(0.05, Math.max(0.001, (ts - lastTs) / 1000));
    lastTs = ts;
    if (state.visible) drawFrame(dt);
    requestAnimationFrame(loop);
  }

  // Paint first crisp frame immediately before RAF tick
  drawFrame(0.016);
  requestAnimationFrame(loop);

  global.EveVisor = {
    pulse: triggerPulse,
  };
})(window);
