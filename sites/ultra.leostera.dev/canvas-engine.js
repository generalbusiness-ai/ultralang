/* ==========================================================================
   UltraLang Canvas Engine — Porcelain Ceramic & Bioluminescent Sapphire Primitives
   ========================================================================== */

(function (global) {
  "use strict";

  const PALETTE = {
    ink: "#0f172a",
    inkSoft: "#334155",
    inkMuted: "#64748b",
    inkWhisper: "#94a3b8",
    sapphire: "#007aff",
    sapphireBright: "#38bdf8",
    sapphirePale: "rgba(0, 122, 255, 0.14)",
    emerald: "#10b981",
    emeraldBright: "#34d399",
    coral: "#ef4444",
    coralSoft: "#f87171",
    ceramicTop: "#ffffff",
    ceramicMid: "#f6f9fe",
    ceramicRim: "#e2eaf6",
    hairline: "rgba(15, 23, 42, 0.08)",
    visorDark: "#0b1628",
    visorDeep: "#14243e",
    fontSans:
      '-apple-system, BlinkMacSystemFont, "SF Pro Display", "SF Pro Text", "Inter", sans-serif',
    fontMono:
      '"SF Mono", ui-monospace, "JetBrains Mono", Menlo, Monaco, Consolas, monospace',
  };

  function clamp(v, lo, hi) {
    return v < lo ? lo : v > hi ? hi : v;
  }

  function lerp(a, b, t) {
    return a + (b - a) * t;
  }

  function easeOutCubic(t) {
    const k = 1 - clamp(t, 0, 1);
    return 1 - k * k * k;
  }

  function easeInOutCubic(t) {
    const x = clamp(t, 0, 1);
    return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2;
  }

  function easeOutBack(t) {
    const x = clamp(t, 0, 1);
    const c1 = 1.4;
    const c3 = c1 + 1;
    return 1 + c3 * Math.pow(x - 1, 3) + c1 * Math.pow(x - 1, 2);
  }

  function roundedRectPath(ctx, x, y, w, h, r) {
    const rad = Math.min(r, w / 2, h / 2);
    ctx.beginPath();
    ctx.moveTo(x + rad, y);
    ctx.arcTo(x + w, y, x + w, y + h, rad);
    ctx.arcTo(x + w, y + h, x, y + h, rad);
    ctx.arcTo(x, y + h, x, y, rad);
    ctx.arcTo(x, y, x + w, y, rad);
    ctx.closePath();
  }

  /**
   * Subtle orbital porcelain atmosphere inside a ceramic stage canvas:
   * whisper-quiet concentric orbital rings + gentle pearl radiance.
   */
  function drawPorcelainField(ctx, w, h, t, opts) {
    const o = opts || {};
    const cx = o.cx !== undefined ? o.cx : w * 0.5;
    const cy = o.cy !== undefined ? o.cy : h * 0.5;
    const showRings = o.rings !== false;

    ctx.clearRect(0, 0, w, h);

    // Seamless pearl zenith radiance (transparent edges — zero inner box seam)
    const bg = ctx.createRadialGradient(cx, cy * 0.85, 8, cx, cy, Math.max(w, h) * 0.56);
    bg.addColorStop(0, "rgba(255, 255, 255, 0.72)");
    bg.addColorStop(0.55, "rgba(240, 249, 255, 0.24)");
    bg.addColorStop(1, "rgba(240, 249, 255, 0)");
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, w, h);

    if (showRings) {
      ctx.save();
      const baseR = Math.min(w, h) * 0.34;
      for (let i = 0; i < 3; i++) {
        const r = baseR * (0.72 + i * 0.42);
        ctx.beginPath();
        ctx.ellipse(
          cx,
          cy,
          r * 1.18,
          r * 0.76,
          (i === 1 ? -0.14 : 0.1) + Math.sin(t * 0.12 + i) * 0.015,
          0,
          Math.PI * 2
        );
        ctx.strokeStyle =
          i === 1 ? "rgba(0, 122, 255, 0.055)" : "rgba(15, 23, 42, 0.036)";
        ctx.lineWidth = 1;
        ctx.stroke();
      }
      ctx.restore();
    }

    // Gossamer zero-gravity dust motes
    const moteCount = o.motes !== undefined ? o.motes : 14;
    if (moteCount > 0) {
      ctx.save();
      for (let i = 0; i < moteCount; i++) {
        const seed = i * 97.31 + 13.7;
        const px = ((Math.sin(seed) * 0.5 + 0.5) * w + Math.sin(t * 0.22 + seed) * 14 + w) % w;
        const py = ((Math.cos(seed * 1.37) * 0.5 + 0.5) * h + Math.cos(t * 0.18 + seed) * 10 + h) % h;
        const alpha = 0.12 + 0.14 * (0.5 + 0.5 * Math.sin(t * 0.9 + seed));
        const r = 1.1 + (i % 3) * 0.45;
        ctx.beginPath();
        ctx.arc(px, py, r, 0, Math.PI * 2);
        ctx.fillStyle =
          i % 3 === 0
            ? `rgba(56, 189, 248, ${alpha.toFixed(3)})`
            : `rgba(148, 163, 184, ${(alpha * 0.75).toFixed(3)})`;
        ctx.fill();
      }
      ctx.restore();
    }
  }

  /**
   * Sculpted EVE-style seamless glossy porcelain ceramic sphere with optional
   * bioluminescent accent halo ("neutral" | "sapphire" | "emerald" | "coral").
   */
  function drawCeramicSphere(ctx, x, y, r, opts) {
    const o = opts || {};
    const state = o.state || "neutral"; // neutral | sapphire | emerald | coral
    const pulse = o.pulse || 0;
    const label = o.label || "";
    const sublabel = o.sublabel || "";
    const haloScale = o.haloScale || 1;

    ctx.save();

    // Soft zero-gravity ambient shadow below
    const shadowY = y + r * 0.36;
    const shadowGrad = ctx.createRadialGradient(x, shadowY, r * 0.1, x, shadowY, r * 1.45);
    if (state === "sapphire") {
      shadowGrad.addColorStop(0, "rgba(0, 122, 255, 0.18)");
    } else if (state === "emerald") {
      shadowGrad.addColorStop(0, "rgba(16, 185, 129, 0.18)");
    } else if (state === "coral") {
      shadowGrad.addColorStop(0, "rgba(239, 68, 68, 0.22)");
    } else {
      shadowGrad.addColorStop(0, "rgba(15, 30, 60, 0.10)");
    }
    shadowGrad.addColorStop(1, "rgba(15, 30, 60, 0)");
    ctx.fillStyle = shadowGrad;
    ctx.beginPath();
    ctx.arc(x, shadowY, r * 1.45, 0, Math.PI * 2);
    ctx.fill();

    // Bioluminescent outer aura halo
    if (state !== "neutral" || pulse > 0.01) {
      const auraR = r * (1.55 + pulse * 0.55) * haloScale;
      const aura = ctx.createRadialGradient(x, y, r * 0.7, x, y, auraR);
      if (state === "sapphire") {
        aura.addColorStop(0, `rgba(56, 189, 248, ${(0.28 + pulse * 0.18).toFixed(3)})`);
        aura.addColorStop(1, "rgba(56, 189, 248, 0)");
      } else if (state === "emerald") {
        aura.addColorStop(0, `rgba(16, 185, 129, ${(0.26 + pulse * 0.16).toFixed(3)})`);
        aura.addColorStop(1, "rgba(16, 185, 129, 0)");
      } else if (state === "coral") {
        aura.addColorStop(0, `rgba(239, 68, 68, ${(0.3 + pulse * 0.2).toFixed(3)})`);
        aura.addColorStop(1, "rgba(239, 68, 68, 0)");
      } else {
        aura.addColorStop(0, `rgba(0, 122, 255, ${(pulse * 0.22).toFixed(3)})`);
        aura.addColorStop(1, "rgba(0, 122, 255, 0)");
      }
      ctx.fillStyle = aura;
      ctx.beginPath();
      ctx.arc(x, y, auraR, 0, Math.PI * 2);
      ctx.fill();
    }

    // Porcelain ceramic body
    const bodyGrad = ctx.createRadialGradient(
      x - r * 0.32,
      y - r * 0.34,
      r * 0.08,
      x,
      y,
      r * 1.05
    );
    if (state === "sapphire") {
      bodyGrad.addColorStop(0, "#ffffff");
      bodyGrad.addColorStop(0.55, "#f0f9ff");
      bodyGrad.addColorStop(1, "#dbeeff");
    } else if (state === "emerald") {
      bodyGrad.addColorStop(0, "#ffffff");
      bodyGrad.addColorStop(0.55, "#effdf7");
      bodyGrad.addColorStop(1, "#d5f5e8");
    } else if (state === "coral") {
      bodyGrad.addColorStop(0, "#ffffff");
      bodyGrad.addColorStop(0.55, "#fff2f2");
      bodyGrad.addColorStop(1, "#fde0e0");
    } else {
      bodyGrad.addColorStop(0, "#ffffff");
      bodyGrad.addColorStop(0.62, "#f6f9fe");
      bodyGrad.addColorStop(1, "#e5edf8");
    }

    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    ctx.fillStyle = bodyGrad;
    ctx.fill();

    // Rim stroke
    let rimColor = "rgba(15, 23, 42, 0.09)";
    let rimWidth = 1.1;
    if (state === "sapphire") {
      rimColor = "rgba(0, 122, 255, 0.55)";
      rimWidth = 1.6;
    } else if (state === "emerald") {
      rimColor = "rgba(16, 185, 129, 0.58)";
      rimWidth = 1.6;
    } else if (state === "coral") {
      rimColor = "rgba(239, 68, 68, 0.68)";
      rimWidth = 1.8;
    }
    ctx.strokeStyle = rimColor;
    ctx.lineWidth = rimWidth;
    ctx.stroke();

    // Glossy porcelain specular highlight
    ctx.beginPath();
    ctx.ellipse(
      x - r * 0.28,
      y - r * 0.34,
      r * 0.34,
      r * 0.18,
      -0.55,
      0,
      Math.PI * 2
    );
    ctx.fillStyle = "rgba(255, 255, 255, 0.85)";
    ctx.fill();

    // Optional center core label + crisp smaller sublabel hierarchy
    const labelSize = o.fontSize || Math.max(9.5, Math.round(r * 0.42));
    const subSize = o.subFontSize || Math.max(7.5, Math.round(labelSize * 0.66));

    if (label) {
      ctx.font = `600 ${labelSize}px ${PALETTE.fontMono}`;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle =
        state === "coral"
          ? "#b91c1c"
          : state === "emerald"
            ? "#047857"
            : state === "sapphire"
              ? "#0369a1"
              : PALETTE.inkSoft;
      ctx.fillText(label, x, sublabel ? y - subSize * 0.72 : y + 0.5);
    }

    if (sublabel) {
      ctx.font = `500 ${subSize}px ${PALETTE.fontMono}`;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle = PALETTE.inkMuted;
      ctx.fillText(sublabel, x, y + labelSize * 0.74);
    }

    ctx.restore();
  }

  /**
   * Glossy ceramic floating pill label on canvas (Braun/Dieter Rams instrument tag).
   */
  function drawMicroPill(ctx, x, y, text, opts) {
    const o = opts || {};
    const tone = o.tone || "neutral"; // neutral | sapphire | emerald | coral
    const fontSize = o.fontSize || 10.5;
    const padX = o.padX || 10;
    const padY = o.padY || 5;

    ctx.save();
    ctx.font = `500 ${fontSize}px ${PALETTE.fontMono}`;
    const metrics = ctx.measureText(text);
    const w = metrics.width + padX * 2;
    const h = fontSize + padY * 2;
    const rx = x - w / 2;
    const ry = y - h / 2;

    ctx.shadowColor = "rgba(15, 30, 60, 0.08)";
    ctx.shadowBlur = 12;
    ctx.shadowOffsetY = 4;

    roundedRectPath(ctx, rx, ry, w, h, h / 2);
    if (tone === "sapphire") {
      ctx.fillStyle = "rgba(240, 249, 255, 0.96)";
    } else if (tone === "emerald") {
      ctx.fillStyle = "rgba(236, 253, 245, 0.96)";
    } else if (tone === "coral") {
      ctx.fillStyle = "rgba(254, 242, 242, 0.96)";
    } else {
      ctx.fillStyle = "rgba(255, 255, 255, 0.94)";
    }
    ctx.fill();

    ctx.shadowColor = "transparent";
    ctx.lineWidth = 1;
    if (tone === "sapphire") {
      ctx.strokeStyle = "rgba(0, 122, 255, 0.24)";
    } else if (tone === "emerald") {
      ctx.strokeStyle = "rgba(16, 185, 129, 0.28)";
    } else if (tone === "coral") {
      ctx.strokeStyle = "rgba(239, 68, 68, 0.3)";
    } else {
      ctx.strokeStyle = "rgba(15, 23, 42, 0.08)";
    }
    ctx.stroke();

    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillStyle =
      tone === "sapphire"
        ? "#0369a1"
        : tone === "emerald"
          ? "#047857"
          : tone === "coral"
            ? "#b91c1c"
            : PALETTE.inkSoft;
    ctx.fillText(text, x, y + 0.5);
    ctx.restore();
  }

  /**
   * Draws a whisper-thin luminous energy pulse along a quadratic curve.
   */
  function drawCurveBeam(ctx, x0, y0, cx, cy, x1, y1, progress, opts) {
    const o = opts || {};
    const color = o.color || PALETTE.sapphire;
    const glow = o.glow || "rgba(56, 189, 248, 0.45)";
    const width = o.width || 2;
    const alpha = o.alpha !== undefined ? o.alpha : 1;

    ctx.save();
    ctx.globalAlpha = alpha;

    // Base faint track
    ctx.beginPath();
    ctx.moveTo(x0, y0);
    ctx.quadraticCurveTo(cx, cy, x1, y1);
    ctx.strokeStyle = o.trackColor || "rgba(15, 23, 42, 0.07)";
    ctx.lineWidth = 1.1;
    ctx.stroke();

    if (progress > 0.001) {
      const steps = 28;
      const maxT = clamp(progress, 0, 1);
      ctx.beginPath();
      for (let i = 0; i <= steps; i++) {
        const u = (i / steps) * maxT;
        const inv = 1 - u;
        const px = inv * inv * x0 + 2 * inv * u * cx + u * u * x1;
        const py = inv * inv * y0 + 2 * inv * u * cy + u * u * y1;
        if (i === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      }
      ctx.strokeStyle = color;
      ctx.lineWidth = width;
      ctx.lineCap = "round";
      ctx.shadowColor = glow;
      ctx.shadowBlur = 10;
      ctx.stroke();

      // Luminous leading pearl head
      if (maxT < 0.995) {
        const inv = 1 - maxT;
        const hx = inv * inv * x0 + 2 * inv * maxT * cx + maxT * maxT * x1;
        const hy = inv * inv * y0 + 2 * inv * maxT * cy + maxT * maxT * y1;
        ctx.beginPath();
        ctx.arc(hx, hy, width * 1.9, 0, Math.PI * 2);
        ctx.fillStyle = "#ffffff";
        ctx.shadowColor = color;
        ctx.shadowBlur = 14;
        ctx.fill();
      }
    }

    ctx.restore();
  }

  /**
   * Manages a high-DPI responsive canvas animation loop, pausing when offscreen
   * while guaranteeing an immediate first paint so nothing ever appears blank.
   */
  function createStage(canvas, drawFn) {
    if (!canvas) return null;
    const ctx = canvas.getContext("2d");
    let width = 0;
    let height = 0;
    let dpr = 1;
    let visible = true;
    let rafId = 0;
    let lastTs = performance.now();
    let elapsed = 0;

    function resize() {
      const rect = canvas.getBoundingClientRect();
      width = Math.max(1, rect.width);
      height = Math.max(1, rect.height);
      dpr = Math.min(window.devicePixelRatio || 1, 2.5);
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      drawFn(ctx, width, height, elapsed, 0);
    }

    function tick(now) {
      rafId = 0;
      const dt = Math.min(0.05, Math.max(0.001, (now - lastTs) / 1000));
      lastTs = now;
      elapsed += dt;
      drawFn(ctx, width, height, elapsed, dt);
      if (visible) {
        rafId = requestAnimationFrame(tick);
      }
    }

    function start() {
      if (!rafId) {
        lastTs = performance.now();
        rafId = requestAnimationFrame(tick);
      }
    }

    function stop() {
      if (rafId) {
        cancelAnimationFrame(rafId);
        rafId = 0;
      }
    }

    resize();
    if (typeof ResizeObserver !== "undefined") {
      const ro = new ResizeObserver(resize);
      ro.observe(canvas);
    } else {
      window.addEventListener("resize", resize);
    }

    if (typeof IntersectionObserver !== "undefined") {
      const io = new IntersectionObserver(
        (entries) => {
          const entry = entries[0];
          visible = Boolean(entry && entry.isIntersecting);
          if (visible) start();
          else stop();
        },
        { rootMargin: "120px 0px" }
      );
      io.observe(canvas);
    }

    start();

    return {
      redraw: function () {
        drawFn(ctx, width, height, elapsed, 0);
      },
      getSize: function () {
        return { width, height };
      },
    };
  }

  global.EveEngine = {
    PALETTE,
    clamp,
    lerp,
    easeOutCubic,
    easeInOutCubic,
    easeOutBack,
    roundedRectPath,
    drawPorcelainField,
    drawCeramicSphere,
    drawMicroPill,
    drawCurveBeam,
    createStage,
  };
})(window);
