/* ==========================================================================
   UltraLang 3D Engine — Perspective Camera, Depth-Sorted Specular Porcelain
   & Volumetric Bioluminescent Sapphire Primitives (Zero External Dependencies)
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
    sapphireIce: "#7dd3fc",
    emerald: "#10b981",
    emeraldBright: "#34d399",
    coral: "#ef4444",
    coralBright: "#fb7185",
    visorDark: "#091322",
    visorMid: "#13233c",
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

  function smoothstep(e0, e1, x) {
    const t = clamp((x - e0) / (e1 - e0), 0, 1);
    return t * t * (3 - 2 * t);
  }

  function easeOutCubic(t) {
    const k = 1 - clamp(t, 0, 1);
    return 1 - k * k * k;
  }

  function easeInOutCubic(t) {
    const x = clamp(t, 0, 1);
    return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2;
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

  /* ------------------------------------------------------------------------
     3D Vector & Euler Rotation Math
     ------------------------------------------------------------------------ */
  function rotX(p, a) {
    const c = Math.cos(a);
    const s = Math.sin(a);
    return { x: p.x, y: p.y * c - p.z * s, z: p.y * s + p.z * c };
  }

  function rotY(p, a) {
    const c = Math.cos(a);
    const s = Math.sin(a);
    return { x: p.x * c + p.z * s, y: p.y, z: -p.x * s + p.z * c };
  }

  function rotZ(p, a) {
    const c = Math.cos(a);
    const s = Math.sin(a);
    return { x: p.x * c - p.y * s, y: p.x * s + p.y * c, z: p.z };
  }

  function rotateEuler(p, rx, ry, rz) {
    let q = p;
    if (rx) q = rotX(q, rx);
    if (ry) q = rotY(q, ry);
    if (rz) q = rotZ(q, rz);
    return q;
  }

  /**
   * Projects a 3D world point through a perspective camera with yaw/pitch parallax.
   * Camera looks from (0, 0, cam.dist) toward origin (0, 0, 0) mapped to screen (cam.cx, cam.cy).
   */
  function project(pt, cam) {
    let q = { x: pt.x, y: pt.y, z: pt.z };
    if (cam.yaw) q = rotY(q, cam.yaw);
    if (cam.pitch) q = rotX(q, cam.pitch);
    const dz = cam.dist - q.z;
    if (dz < 0.4) {
      return { x: cam.cx, y: cam.cy, z: q.z, scale: 0, fog: 0, visible: false };
    }
    const scale = (cam.fov * cam.unit) / dz;
    const x = cam.cx + q.x * scale;
    const y = cam.cy - q.y * scale;
    // Soft sunlit porcelain atmospheric depth factor (near = 1.0, far = 0.35)
    const fog = clamp(1 - (-q.z + 0.8) * 0.12, 0.32, 1.08);
    return { x, y, z: q.z, dz, scale, fog, visible: true };
  }

  /* ------------------------------------------------------------------------
     Specular Porcelain 3D Sphere Renderer
     ------------------------------------------------------------------------ */
  function draw3DSphere(ctx, sx, sy, sr, opts) {
    if (sr < 0.8) return;
    const o = opts || {};
    const state = o.state || "neutral"; // neutral | sapphire | emerald | coral | dark
    const pulse = o.pulse || 0;
    const alpha = o.alpha !== undefined ? o.alpha : 1;
    const fog = o.fog !== undefined ? o.fog : 1;

    ctx.save();
    ctx.globalAlpha = clamp(alpha, 0, 1);

    // Ambient volumetric halo (sapphire / emerald / coral)
    if (state !== "neutral" || pulse > 0.02) {
      const auraR = sr * (1.72 + pulse * 0.65);
      const aura = ctx.createRadialGradient(sx, sy, sr * 0.5, sx, sy, auraR);
      if (state === "sapphire") {
        aura.addColorStop(0, `rgba(56, 189, 248, ${(0.34 + pulse * 0.22).toFixed(3)})`);
        aura.addColorStop(0.55, `rgba(0, 122, 255, ${(0.12 + pulse * 0.08).toFixed(3)})`);
        aura.addColorStop(1, "rgba(0, 122, 255, 0)");
      } else if (state === "emerald") {
        aura.addColorStop(0, `rgba(16, 185, 129, ${(0.32 + pulse * 0.2).toFixed(3)})`);
        aura.addColorStop(0.55, `rgba(52, 211, 153, ${(0.12 + pulse * 0.08).toFixed(3)})`);
        aura.addColorStop(1, "rgba(16, 185, 129, 0)");
      } else if (state === "coral") {
        aura.addColorStop(0, `rgba(239, 68, 68, ${(0.38 + pulse * 0.22).toFixed(3)})`);
        aura.addColorStop(0.55, `rgba(251, 113, 133, ${(0.14 + pulse * 0.08).toFixed(3)})`);
        aura.addColorStop(1, "rgba(239, 68, 68, 0)");
      } else {
        aura.addColorStop(0, `rgba(56, 189, 248, ${(pulse * 0.24).toFixed(3)})`);
        aura.addColorStop(1, "rgba(56, 189, 248, 0)");
      }
      ctx.fillStyle = aura;
      ctx.beginPath();
      ctx.arc(sx, sy, auraR, 0, Math.PI * 2);
      ctx.fill();
    }

    // Soft 3D contact/floating ambient shadow
    if (sr > 5 && o.shadow !== false) {
      const shY = sy + sr * 0.34;
      const sh = ctx.createRadialGradient(sx, shY, sr * 0.1, sx, shY, sr * 1.38);
      sh.addColorStop(0, "rgba(15, 35, 70, 0.11)");
      sh.addColorStop(1, "rgba(15, 35, 70, 0)");
      ctx.fillStyle = sh;
      ctx.beginPath();
      ctx.arc(sx, shY, sr * 1.38, 0, Math.PI * 2);
      ctx.fill();
    }

    // 3D directional ceramic shading (key light top-left, cool bounce bottom-right)
    const body = ctx.createRadialGradient(
      sx - sr * 0.34,
      sy - sr * 0.36,
      sr * 0.06,
      sx + sr * 0.08,
      sy + sr * 0.1,
      sr * 1.08
    );

    if (state === "sapphire") {
      body.addColorStop(0, "#ffffff");
      body.addColorStop(0.42, "#eef8ff");
      body.addColorStop(0.78, "#cde9ff");
      body.addColorStop(1, "#9bd0ff");
    } else if (state === "emerald") {
      body.addColorStop(0, "#ffffff");
      body.addColorStop(0.45, "#edfdf6");
      body.addColorStop(0.8, "#c7f5e2");
      body.addColorStop(1, "#9ae6c9");
    } else if (state === "coral") {
      body.addColorStop(0, "#ffffff");
      body.addColorStop(0.42, "#fff1f2");
      body.addColorStop(0.78, "#fecdd3");
      body.addColorStop(1, "#fda4af");
    } else {
      body.addColorStop(0, "#ffffff");
      body.addColorStop(0.55, "#f5f8fe");
      body.addColorStop(0.85, "#e2eaf6");
      body.addColorStop(1, "#cfdced");
    }

    ctx.beginPath();
    ctx.arc(sx, sy, sr, 0, Math.PI * 2);
    ctx.fillStyle = body;
    ctx.fill();

    // Fresnel rim highlight
    ctx.lineWidth = Math.max(0.8, Math.min(2, sr * 0.06));
    if (state === "sapphire") ctx.strokeStyle = "rgba(0, 122, 255, 0.55)";
    else if (state === "emerald") ctx.strokeStyle = "rgba(16, 185, 129, 0.55)";
    else if (state === "coral") ctx.strokeStyle = "rgba(239, 68, 68, 0.68)";
    else ctx.strokeStyle = "rgba(15, 23, 42, 0.1)";
    ctx.stroke();

    // Glossy Apple/EVE top-left specular crescent
    if (sr > 4) {
      ctx.beginPath();
      ctx.ellipse(
        sx - sr * 0.28,
        sy - sr * 0.34,
        sr * 0.34,
        sr * 0.17,
        -0.55,
        0,
        Math.PI * 2
      );
      ctx.fillStyle = "rgba(255, 255, 255, 0.88)";
      ctx.fill();
    }

    // Optional depth-aware center typography (auto-fits inside sphere diameter)
    if (o.label && sr > 11 && fog > 0.45) {
      let labelSize = o.fontSize || clamp(sr * 0.36, 8, 13.5);
      ctx.font = `600 ${labelSize.toFixed(1)}px ${PALETTE.fontMono}`;
      const maxLabelW = sr * 1.62;
      const measuredW = ctx.measureText(o.label).width;
      if (measuredW > maxLabelW && measuredW > 0) {
        labelSize = Math.max(6.8, labelSize * (maxLabelW / measuredW));
        ctx.font = `600 ${labelSize.toFixed(1)}px ${PALETTE.fontMono}`;
      }
      const subSize = o.subFontSize || clamp(labelSize * 0.72, 6.5, 9.5);
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle =
        state === "coral"
          ? "#991b1b"
          : state === "emerald"
            ? "#065f46"
            : state === "sapphire"
              ? "#075985"
              : PALETTE.inkSoft;
      ctx.fillText(o.label, sx, o.sublabel ? sy - subSize * 0.62 : sy + 0.5);

      if (o.sublabel) {
        let fittedSub = subSize;
        ctx.font = `500 ${fittedSub.toFixed(1)}px ${PALETTE.fontMono}`;
        const subW = ctx.measureText(o.sublabel).width;
        if (subW > sr * 1.56 && subW > 0) {
          fittedSub = Math.max(6, fittedSub * ((sr * 1.56) / subW));
          ctx.font = `500 ${fittedSub.toFixed(1)}px ${PALETTE.fontMono}`;
        }
        ctx.fillStyle = PALETTE.inkMuted;
        ctx.fillText(o.sublabel, sx, sy + labelSize * 0.72);
      }
    }

    ctx.restore();
  }

  /**
   * Renders a sharp faceted 3D crimson crystal shard (for deflected broken patches).
   */
  function draw3DShard(ctx, sx, sy, sr, angle, alpha) {
    if (sr < 1.5 || alpha <= 0.01) return;
    ctx.save();
    ctx.globalAlpha = clamp(alpha, 0, 1);
    ctx.translate(sx, sy);
    ctx.rotate(angle);

    // Volumetric coral glow
    const glow = ctx.createRadialGradient(0, 0, sr * 0.1, 0, 0, sr * 2.1);
    glow.addColorStop(0, "rgba(239, 68, 68, 0.45)");
    glow.addColorStop(1, "rgba(239, 68, 68, 0)");
    ctx.fillStyle = glow;
    ctx.beginPath();
    ctx.arc(0, 0, sr * 2.1, 0, Math.PI * 2);
    ctx.fill();

    // Faceted diamond crystal body
    ctx.beginPath();
    ctx.moveTo(sr * 1.45, 0);
    ctx.lineTo(0, -sr * 0.62);
    ctx.lineTo(-sr * 1.15, 0);
    ctx.lineTo(0, sr * 0.62);
    ctx.closePath();

    const grad = ctx.createLinearGradient(-sr, -sr * 0.6, sr, sr * 0.6);
    grad.addColorStop(0, "#fff1f2");
    grad.addColorStop(0.45, "#fb7185");
    grad.addColorStop(1, "#dc2626");
    ctx.fillStyle = grad;
    ctx.fill();
    ctx.strokeStyle = "rgba(255, 255, 255, 0.85)";
    ctx.lineWidth = 1;
    ctx.stroke();

    // Inner specular facet
    ctx.beginPath();
    ctx.moveTo(sr * 1.1, 0);
    ctx.lineTo(0, -sr * 0.36);
    ctx.lineTo(-sr * 0.4, 0);
    ctx.closePath();
    ctx.fillStyle = "rgba(255, 255, 255, 0.52)";
    ctx.fill();
    ctx.restore();
  }

  /**
   * Glossy floating 3D-tracked ceramic micro-pill badge.
   */
  function drawMicroPill(ctx, x, y, text, opts) {
    const o = opts || {};
    const tone = o.tone || "neutral";
    const fontSize = o.fontSize || 10;
    const padX = o.padX || 9;
    const padY = o.padY || 4.5;
    const alpha = o.alpha !== undefined ? o.alpha : 1;

    ctx.save();
    ctx.globalAlpha = clamp(alpha, 0, 1);
    ctx.font = `550 ${fontSize}px ${PALETTE.fontMono}`;
    const w = ctx.measureText(text).width + padX * 2;
    const h = fontSize + padY * 2;
    const rx = x - w * 0.5;
    const ry = y - h * 0.5;

    ctx.shadowColor = "rgba(15, 35, 70, 0.1)";
    ctx.shadowBlur = 12;
    ctx.shadowOffsetY = 4;

    roundedRectPath(ctx, rx, ry, w, h, h * 0.5);
    if (tone === "sapphire") ctx.fillStyle = "rgba(240, 249, 255, 0.94)";
    else if (tone === "emerald") ctx.fillStyle = "rgba(236, 253, 245, 0.94)";
    else if (tone === "coral") ctx.fillStyle = "rgba(254, 242, 242, 0.95)";
    else ctx.fillStyle = "rgba(255, 255, 255, 0.92)";
    ctx.fill();

    ctx.shadowColor = "transparent";
    ctx.lineWidth = 1;
    if (tone === "sapphire") ctx.strokeStyle = "rgba(0, 122, 255, 0.25)";
    else if (tone === "emerald") ctx.strokeStyle = "rgba(16, 185, 129, 0.28)";
    else if (tone === "coral") ctx.strokeStyle = "rgba(239, 68, 68, 0.32)";
    else ctx.strokeStyle = "rgba(15, 23, 42, 0.08)";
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

  /* ------------------------------------------------------------------------
     Depth-Sorted 3D Render Queue (Painter's Algorithm Back-to-Front)
     ------------------------------------------------------------------------ */
  function createQueue() {
    const items = [];
    return {
      push(z, drawFn) {
        items.push({ z, draw: drawFn });
      },
      flush(ctx) {
        items.sort((a, b) => a.z - b.z);
        for (let i = 0; i < items.length; i++) {
          items[i].draw(ctx);
        }
        items.length = 0;
      },
    };
  }

  /**
   * Pushes a 3D ring/torus wireframe split into depth-sorted segments so it wraps
   * authentically behind and in front of 3D spheres.
   */
  function push3DRing(queue, cam, opts) {
    const r = opts.radius || 1.4;
    const segs = opts.segments || 52;
    const rx = opts.rx || 0;
    const ry = opts.ry || 0;
    const rz = opts.rz || 0;
    const offset = opts.center || { x: 0, y: 0, z: 0 };
    const color = opts.color || "rgba(0, 122, 255, 0.34)";
    const baseWidth = opts.width || 1.6;
    const alpha = opts.alpha !== undefined ? opts.alpha : 1;
    const glow = opts.glow || null;
    const dashed = opts.dashed || false;

    const pts = [];
    for (let i = 0; i <= segs; i++) {
      const a = (i / segs) * Math.PI * 2;
      const local = rotateEuler({ x: Math.cos(a) * r, y: 0, z: Math.sin(a) * r }, rx, ry, rz);
      const world = { x: local.x + offset.x, y: local.y + offset.y, z: local.z + offset.z };
      pts.push(project(world, cam));
    }

    for (let i = 0; i < segs; i++) {
      if (dashed && i % 2 === 1) continue;
      const p0 = pts[i];
      const p1 = pts[i + 1];
      if (!p0.visible || !p1.visible) continue;
      const midZ = (p0.z + p1.z) * 0.5;
      const fog = (p0.fog + p1.fog) * 0.5;
      const lw = baseWidth * clamp((p0.scale + p1.scale) * 0.0045, 0.65, 1.9);
      queue.push(midZ, (ctx) => {
        ctx.save();
        ctx.globalAlpha = clamp(alpha * fog, 0, 1);
        ctx.beginPath();
        ctx.moveTo(p0.x, p0.y);
        ctx.lineTo(p1.x, p1.y);
        ctx.strokeStyle = color;
        ctx.lineWidth = lw;
        ctx.lineCap = "round";
        if (glow) {
          ctx.shadowColor = glow;
          ctx.shadowBlur = 10;
        }
        ctx.stroke();
        ctx.restore();
      });
    }
  }

  /**
   * Pushes a 3D glowing curved arc/plasma beam between two 3D world points.
   */
  function push3DBeam(queue, cam, a3, b3, opts) {
    const o = opts || {};
    const segs = o.segments || 18;
    const progress = o.progress !== undefined ? clamp(o.progress, 0, 1) : 1;
    const arch = o.arch !== undefined ? o.arch : 0.25;
    const color = o.color || PALETTE.sapphire;
    const glow = o.glow || "rgba(56, 189, 248, 0.5)";
    const width = o.width || 2.1;
    const alpha = o.alpha !== undefined ? o.alpha : 1;

    const mid = {
      x: (a3.x + b3.x) * 0.5,
      y: (a3.y + b3.y) * 0.5 + arch,
      z: (a3.z + b3.z) * 0.5 + arch * 0.35,
    };

    const pts = [];
    for (let i = 0; i <= segs; i++) {
      const u = (i / segs) * progress;
      const inv = 1 - u;
      const wpt = {
        x: inv * inv * a3.x + 2 * inv * u * mid.x + u * u * b3.x,
        y: inv * inv * a3.y + 2 * inv * u * mid.y + u * u * b3.y,
        z: inv * inv * a3.z + 2 * inv * u * mid.z + u * u * b3.z,
      };
      pts.push(project(wpt, cam));
    }

    for (let i = 0; i < segs; i++) {
      const p0 = pts[i];
      const p1 = pts[i + 1];
      if (!p0.visible || !p1.visible) continue;
      const midZ = (p0.z + p1.z) * 0.5;
      const fog = (p0.fog + p1.fog) * 0.5;
      queue.push(midZ, (ctx) => {
        ctx.save();
        ctx.globalAlpha = clamp(alpha * fog, 0, 1);
        ctx.beginPath();
        ctx.moveTo(p0.x, p0.y);
        ctx.lineTo(p1.x, p1.y);
        ctx.strokeStyle = color;
        ctx.lineWidth = width * clamp(p0.scale * 0.0042, 0.65, 1.8);
        ctx.lineCap = "round";
        if (glow) {
          ctx.shadowColor = glow;
          ctx.shadowBlur = 12;
        }
        ctx.stroke();
        ctx.restore();
      });
    }

    // Glowing head pearl while traveling
    if (progress > 0.02 && progress < 0.99 && pts.length > 0) {
      const head = pts[pts.length - 1];
      if (head.visible) {
        queue.push(head.z + 0.02, (ctx) => {
          ctx.save();
          ctx.globalAlpha = clamp(alpha, 0, 1);
          ctx.beginPath();
          ctx.arc(head.x, head.y, Math.max(2.6, width * 1.75), 0, Math.PI * 2);
          ctx.fillStyle = "#ffffff";
          ctx.shadowColor = color;
          ctx.shadowBlur = 14;
          ctx.fill();
          ctx.restore();
        });
      }
    }
  }

  /**
   * Renders a translucent iridescent 3D Fresnel sapphire forcefield sphere.
   */
  function draw3DForcefield(ctx, sx, sy, sr, t, strength) {
    if (strength <= 0.01 || sr < 4) return;
    ctx.save();
    ctx.globalAlpha = clamp(strength, 0, 1);

    // Iridescent Fresnel shell gradient (clear center, glowing cyan/sapphire rim)
    const grad = ctx.createRadialGradient(sx, sy, sr * 0.45, sx, sy, sr * 1.08);
    grad.addColorStop(0, "rgba(56, 189, 248, 0.01)");
    grad.addColorStop(0.72, "rgba(56, 189, 248, 0.08)");
    grad.addColorStop(0.92, "rgba(0, 122, 255, 0.28)");
    grad.addColorStop(1, "rgba(125, 211, 252, 0)");
    ctx.fillStyle = grad;
    ctx.beginPath();
    ctx.arc(sx, sy, sr * 1.08, 0, Math.PI * 2);
    ctx.fill();

    // Sharp glowing Fresnel outer ring + subtle hexagonal/meridian arcs
    ctx.beginPath();
    ctx.arc(sx, sy, sr, 0, Math.PI * 2);
    ctx.strokeStyle = "rgba(56, 189, 248, 0.72)";
    ctx.lineWidth = 2;
    ctx.shadowColor = "rgba(0, 122, 255, 0.65)";
    ctx.shadowBlur = 16;
    ctx.stroke();
    ctx.shadowColor = "transparent";

    for (let i = 0; i < 3; i++) {
      ctx.beginPath();
      ctx.ellipse(
        sx,
        sy,
        sr * (0.38 + i * 0.24),
        sr,
        t * 0.4 + i * 0.55,
        0,
        Math.PI * 2
      );
      ctx.strokeStyle = "rgba(125, 211, 252, 0.22)";
      ctx.lineWidth = 1;
      ctx.stroke();
    }

    ctx.restore();
  }

  /**
   * High-DPI full-viewport 60fps stage host.
   */
  function createFullscreenStage(canvas, drawFn) {
    const ctx = canvas.getContext("2d");
    let width = window.innerWidth;
    let height = window.innerHeight;
    let dpr = 1;
    let lastTs = performance.now();
    let elapsed = 0;

    function resize() {
      width = window.innerWidth;
      height = window.innerHeight;
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      drawFn(ctx, width, height, elapsed, 0);
    }

    function tick(now) {
      const dt = Math.min(0.05, Math.max(0.001, (now - lastTs) / 1000));
      lastTs = now;
      elapsed += dt;
      drawFn(ctx, width, height, elapsed, dt);
      requestAnimationFrame(tick);
    }

    resize();
    window.addEventListener("resize", resize);
    requestAnimationFrame(tick);

    return {
      redraw() {
        drawFn(ctx, width, height, elapsed, 0);
      },
    };
  }

  global.Eve3D = {
    PALETTE,
    clamp,
    lerp,
    smoothstep,
    easeOutCubic,
    easeInOutCubic,
    roundedRectPath,
    rotX,
    rotY,
    rotZ,
    rotateEuler,
    project,
    draw3DSphere,
    draw3DShard,
    drawMicroPill,
    createQueue,
    push3DRing,
    push3DBeam,
    draw3DForcefield,
    createFullscreenStage,
  };
})(window);
