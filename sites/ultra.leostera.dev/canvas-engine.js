/* ==========================================================================
   ULTRALANG — 60fps Retina DPR Canvas 2D Engine · Apple Liquid Glass Edition
   Refractive glass surfaces · Optical light blooms · IntersectionObserver pause
   ========================================================================== */

(function (global) {
  "use strict";

  const COLORS = {
    bg: "#070b14",
    bgDeep: "#050810",
    panel: "rgba(18, 28, 46, 0.62)",
    panelHi: "rgba(28, 42, 68, 0.72)",
    line: "rgba(255, 255, 255, 0.11)",
    lineStrong: "rgba(255, 255, 255, 0.22)",
    text: "#f4f7fc",
    textDim: "#a7b7ce",
    textMuted: "#6c7f9c",
    emerald: "#2ceaa3",
    cyan: "#38d6ff",
    blue: "#3b9eff",
    amber: "#fbbf24",
    crimson: "#ff4d6d",
    violet: "#8b8cff",
    white: "#ffffff",
  };

  const MONO = '"SF Mono", "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Monaco, monospace';
  const SANS = '-apple-system, BlinkMacSystemFont, "SF Pro Display", "Plus Jakarta Sans", "Inter", sans-serif';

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

  function easeInOutQuad(t) {
    const x = clamp(t, 0, 1);
    return x < 0.5 ? 2 * x * x : 1 - Math.pow(-2 * x + 2, 2) / 2;
  }

  function hexAlpha(hex, a) {
    if (!hex || hex[0] !== "#") return hex;
    const h = hex.replace("#", "");
    const r = parseInt(h.slice(0, 2), 16);
    const g = parseInt(h.slice(2, 4), 16);
    const b = parseInt(h.slice(4, 6), 16);
    return "rgba(" + r + "," + g + "," + b + "," + clamp(a, 0, 1).toFixed(3) + ")";
  }

  function seededRand(seed) {
    let s = (seed >>> 0) || 1;
    return function () {
      s ^= s << 13;
      s ^= s >>> 17;
      s ^= s << 5;
      return ((s >>> 0) % 1000000) / 1000000;
    };
  }

  function roundRect(ctx, x, y, w, h, r) {
    const rr = Math.min(r, w / 2, h / 2);
    ctx.beginPath();
    ctx.moveTo(x + rr, y);
    ctx.lineTo(x + w - rr, y);
    ctx.quadraticCurveTo(x + w, y, x + w, y + rr);
    ctx.lineTo(x + w, y + h - rr);
    ctx.quadraticCurveTo(x + w, y + h, x + w - rr, y + h);
    ctx.lineTo(x + rr, y + h);
    ctx.quadraticCurveTo(x, y + h, x, y + h - rr);
    ctx.lineTo(x, y + rr);
    ctx.quadraticCurveTo(x, y, x + rr, y);
    ctx.closePath();
  }

  function drawSpatialBackdrop(ctx, w, h, time, tintA, tintB) {
    const bgGrad = ctx.createLinearGradient(0, 0, w, h);
    bgGrad.addColorStop(0, "#080d1a");
    bgGrad.addColorStop(0.5, "#0a1122");
    bgGrad.addColorStop(1, "#060a14");
    ctx.fillStyle = bgGrad;
    ctx.fillRect(0, 0, w, h);

    const a = tintA || COLORS.cyan;
    const b = tintB || COLORS.emerald;
    const ox = Math.cos(time * 0.22) * w * 0.06;
    const oy = Math.sin(time * 0.18) * h * 0.06;

    ctx.save();
    const g1 = ctx.createRadialGradient(w * 0.22 + ox, h * 0.24 + oy, 10, w * 0.22 + ox, h * 0.24 + oy, Math.max(w, h) * 0.52);
    g1.addColorStop(0, hexAlpha(a, 0.16));
    g1.addColorStop(1, hexAlpha(a, 0));
    ctx.fillStyle = g1;
    ctx.fillRect(0, 0, w, h);

    const g2 = ctx.createRadialGradient(w * 0.78 - ox, h * 0.72 - oy, 10, w * 0.78 - ox, h * 0.72 - oy, Math.max(w, h) * 0.5);
    g2.addColorStop(0, hexAlpha(b, 0.14));
    g2.addColorStop(1, hexAlpha(b, 0));
    ctx.fillStyle = g2;
    ctx.fillRect(0, 0, w, h);
    ctx.restore();
  }

  function drawGrid(ctx, w, h, step, opts) {
    const s = step || 38;
    const alpha = (opts && opts.alpha) || 0.08;
    ctx.save();
    ctx.fillStyle = "rgba(210, 228, 255, " + alpha + ")";
    for (let x = s * 0.5; x < w; x += s) {
      for (let y = s * 0.5; y < h; y += s) {
        ctx.beginPath();
        ctx.arc(x, y, 0.9, 0, Math.PI * 2);
        ctx.fill();
      }
    }
    ctx.restore();
  }

  function drawHudBox(ctx, x, y, w, h, opts) {
    const o = opts || {};
    const r = o.radius != null ? o.radius : 14;
    const border = o.border || "rgba(255, 255, 255, 0.2)";
    const accent = o.accent || null;

    ctx.save();
    roundRect(ctx, x, y, w, h, r);

    if (o.bg) {
      ctx.fillStyle = o.bg;
      ctx.fill();
    } else {
      const grad = ctx.createLinearGradient(x, y, x, y + h);
      grad.addColorStop(0, "rgba(255, 255, 255, 0.11)");
      grad.addColorStop(0.45, "rgba(22, 34, 58, 0.62)");
      grad.addColorStop(1, "rgba(10, 17, 32, 0.76)");
      ctx.fillStyle = grad;
      ctx.fill();
    }

    ctx.strokeStyle = border;
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(x + r, y + 0.8);
    ctx.lineTo(x + w - r, y + 0.8);
    ctx.strokeStyle = accent ? hexAlpha(accent, 0.55) : "rgba(255, 255, 255, 0.42)";
    ctx.lineWidth = 1.25;
    ctx.stroke();
    ctx.restore();
  }

  function drawGlassOrb(ctx, x, y, r, color, opts) {
    const o = opts || {};
    const glow = o.glow != null ? o.glow : 0.45;
    const fill = o.fill || "rgba(18, 30, 52, 0.85)";

    ctx.save();
    if (glow > 0) {
      const halo = ctx.createRadialGradient(x, y, r * 0.4, x, y, r * 2.5);
      halo.addColorStop(0, hexAlpha(color, glow * 0.55));
      halo.addColorStop(1, hexAlpha(color, 0));
      ctx.fillStyle = halo;
      ctx.beginPath();
      ctx.arc(x, y, r * 2.5, 0, Math.PI * 2);
      ctx.fill();
    }

    const body = ctx.createRadialGradient(x - r * 0.3, y - r * 0.35, r * 0.12, x, y, r);
    body.addColorStop(0, "rgba(255, 255, 255, 0.32)");
    body.addColorStop(0.35, hexAlpha(color, 0.28));
    body.addColorStop(1, fill);
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    ctx.fillStyle = body;
    ctx.fill();

    ctx.strokeStyle = hexAlpha(color, 0.85);
    ctx.lineWidth = o.lineWidth || 1.6;
    ctx.stroke();

    ctx.beginPath();
    ctx.ellipse(x, y - r * 0.46, r * 0.48, r * 0.2, 0, 0, Math.PI * 2);
    ctx.fillStyle = "rgba(255, 255, 255, 0.36)";
    ctx.fill();
    ctx.restore();
  }

  function drawBadge(ctx, text, x, y, color, align) {
    ctx.save();
    ctx.font = "600 11px " + SANS;
    const tw = ctx.measureText(text).width;
    const padX = 12;
    const bh = 25;
    const bw = tw + padX * 2;
    let bx = x;
    if (align === "center") bx = x - bw / 2;
    else if (align === "right") bx = x - bw;

    roundRect(ctx, bx, y - bh / 2, bw, bh, bh / 2);
    ctx.fillStyle = "#0b1222";
    ctx.fill();
    ctx.fillStyle = hexAlpha(color, 0.2);
    ctx.fill();
    ctx.strokeStyle = hexAlpha(color, 0.65);
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(bx + bh / 2, y - bh / 2 + 1);
    ctx.lineTo(bx + bw - bh / 2, y - bh / 2 + 1);
    ctx.strokeStyle = "rgba(255, 255, 255, 0.36)";
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.fillStyle = "#f4f8ff";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(text, bx + bw / 2, y + 0.5);
    ctx.restore();
    return bw;
  }

  function drawGlowDot(ctx, x, y, r, color, alpha) {
    const a = alpha != null ? alpha : 1;
    ctx.save();
    const grad = ctx.createRadialGradient(x, y, 0, x, y, r * 3.6);
    grad.addColorStop(0, hexAlpha(color, 0.9 * a));
    grad.addColorStop(0.35, hexAlpha(color, 0.3 * a));
    grad.addColorStop(1, hexAlpha(color, 0));
    ctx.fillStyle = grad;
    ctx.beginPath();
    ctx.arc(x, y, r * 3.6, 0, Math.PI * 2);
    ctx.fill();

    ctx.fillStyle = hexAlpha("#ffffff", 0.92 * a);
    ctx.beginPath();
    ctx.arc(x, y, r * 0.72, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
  }

  function drawLightning(ctx, x1, y1, x2, y2, seed, color, alpha) {
    const rng = seededRand(seed);
    const segs = 7;
    const dx = x2 - x1;
    const dy = y2 - y1;
    const len = Math.hypot(dx, dy) || 1;
    const nx = -dy / len;
    const ny = dx / len;

    ctx.save();
    ctx.lineCap = "round";
    ctx.lineJoin = "round";

    const pts = [{ x: x1, y: y1 }];
    for (let i = 1; i < segs; i++) {
      const t = i / segs;
      const jitter = (rng() - 0.5) * Math.min(30, len * 0.22);
      pts.push({
        x: x1 + dx * t + nx * jitter,
        y: y1 + dy * t + ny * jitter,
      });
    }
    pts.push({ x: x2, y: y2 });

    ctx.strokeStyle = hexAlpha(color || COLORS.amber, 0.48 * alpha);
    ctx.lineWidth = 7;
    ctx.beginPath();
    pts.forEach((p, i) => (i === 0 ? ctx.moveTo(p.x, p.y) : ctx.lineTo(p.x, p.y)));
    ctx.stroke();

    ctx.strokeStyle = hexAlpha("#ffffff", 0.96 * alpha);
    ctx.lineWidth = 2;
    ctx.beginPath();
    pts.forEach((p, i) => (i === 0 ? ctx.moveTo(p.x, p.y) : ctx.lineTo(p.x, p.y)));
    ctx.stroke();
    ctx.restore();
  }

  class CanvasStage {
    constructor(canvas, hooks) {
      this.canvas = typeof canvas === "string" ? document.getElementById(canvas) : canvas;
      if (!this.canvas) throw new Error("Canvas element not found: " + canvas);
      this.ctx = this.canvas.getContext("2d", { alpha: false });
      this.hooks = hooks || {};

      this.width = 0;
      this.height = 0;
      this.dpr = 1;
      this.time = 0;
      this.visible = true;
      this.running = false;
      this.rafId = 0;
      this.lastTs = 0;

      this.pointer = { x: -9999, y: -9999, inside: false, down: false };

      this._onFrame = this._onFrame.bind(this);
      this._resize = this._resize.bind(this);

      this._setupSizing();
      this._setupPointer();
      this._setupVisibility();
      this._resize();
      this.start();
    }

    _setupSizing() {
      if (typeof ResizeObserver !== "undefined") {
        this._ro = new ResizeObserver(() => this._resize());
        this._ro.observe(this.canvas.parentElement || this.canvas);
      } else {
        window.addEventListener("resize", this._resize);
      }
    }

    _resize() {
      const rect = (this.canvas.parentElement || this.canvas).getBoundingClientRect();
      const w = Math.max(1, Math.round(rect.width));
      const h = Math.max(1, Math.round(rect.height));
      const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
      if (w === this.width && h === this.height && dpr === this.dpr) return;

      this.width = w;
      this.height = h;
      this.dpr = dpr;
      this.canvas.width = Math.round(w * dpr);
      this.canvas.height = Math.round(h * dpr);
      this.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

      if (this.hooks.onResize) {
        this.hooks.onResize(w, h, this);
      }
      if (this.hooks.render) {
        this.hooks.render(this.ctx, w, h, this.time, this);
      }
    }

    _setupPointer() {
      const updatePos = (e) => {
        const rect = this.canvas.getBoundingClientRect();
        this.pointer.x = e.clientX - rect.left;
        this.pointer.y = e.clientY - rect.top;
      };
      this.canvas.addEventListener("pointermove", (e) => {
        this.pointer.inside = true;
        updatePos(e);
      });
      this.canvas.addEventListener("pointerenter", (e) => {
        this.pointer.inside = true;
        updatePos(e);
      });
      this.canvas.addEventListener("pointerleave", () => {
        this.pointer.inside = false;
        this.pointer.down = false;
        this.pointer.x = -9999;
        this.pointer.y = -9999;
      });
      this.canvas.addEventListener("pointerdown", (e) => {
        this.pointer.down = true;
        updatePos(e);
        if (this.hooks.onClick) {
          this.hooks.onClick(this.pointer.x, this.pointer.y, this);
        }
      });
      window.addEventListener("pointerup", () => {
        this.pointer.down = false;
      });
    }

    _setupVisibility() {
      if (typeof IntersectionObserver !== "undefined") {
        this._io = new IntersectionObserver(
          (entries) => {
            const entry = entries[0];
            this.visible = Boolean(entry && entry.isIntersecting);
            if (this.visible && !this.running) {
              this.start();
            }
          },
          { threshold: 0.01, rootMargin: "120px 0px" }
        );
        this._io.observe(this.canvas);
      }

      document.addEventListener("visibilitychange", () => {
        if (!document.hidden && this.visible && !this.running) {
          this.start();
        }
      });
    }

    start() {
      if (this.running) return;
      this.running = true;
      this.lastTs = performance.now();
      this.rafId = requestAnimationFrame(this._onFrame);
    }

    stop() {
      this.running = false;
      if (this.rafId) cancelAnimationFrame(this.rafId);
      this.rafId = 0;
    }

    _onFrame(ts) {
      if (!this.running) return;
      if (!this.visible || document.hidden) {
        this.running = false;
        this.rafId = 0;
        return;
      }
      const dt = Math.min(0.05, Math.max(0.001, (ts - this.lastTs) / 1000));
      this.lastTs = ts;
      this.time += dt;

      if (this.hooks.update) {
        this.hooks.update(dt, this.time, this);
      }
      if (this.hooks.render) {
        this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
        this.hooks.render(this.ctx, this.width, this.height, this.time, this);
      }
      this.rafId = requestAnimationFrame(this._onFrame);
    }
  }

  global.UltraCanvas = {
    CanvasStage,
    COLORS,
    MONO,
    SANS,
    clamp,
    lerp,
    easeOutCubic,
    easeInOutQuad,
    hexAlpha,
    seededRand,
    roundRect,
    drawSpatialBackdrop,
    drawGrid,
    drawHudBox,
    drawGlassOrb,
    drawBadge,
    drawGlowDot,
    drawLightning,
  };
})(window);
