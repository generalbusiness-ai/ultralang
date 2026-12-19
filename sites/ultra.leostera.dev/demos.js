/* ==========================================================================
   UltraLang — Interactive EVE Porcelain Canvases
   ========================================================================== */

(function () {
  "use strict";

  const E = window.EveEngine;
  if (!E) return;
  const P = E.PALETTE;

  function setStatus(id, text, tone) {
    const el = document.getElementById(id);
    if (!el) return;
    el.textContent = text;
    el.classList.remove("is-safe", "is-sapphire", "is-alert");
    if (tone === "safe") el.classList.add("is-safe");
    else if (tone === "sapphire") el.classList.add("is-sapphire");
    else if (tone === "alert") el.classList.add("is-alert");
  }

  /* ========================================================================
     0. Install Capsule Tabs & Copy
     ======================================================================== */
  function initInstallCapsule() {
    const cmds = {
      unix: "curl -fsSL https://ultra.leostera.dev/install.sh | sh",
      windows: "irm https://ultra.leostera.dev/install.ps1 | iex",
    };
    const metas = {
      unix: "POSIX SH · SHA-256",
      windows: "POWERSHELL · SHA-256",
    };
    const cmdEl = document.getElementById("install-command");
    const metaEl = document.getElementById("install-meta");
    const copyBtn = document.getElementById("copy-install");
    const copyLabel = copyBtn ? copyBtn.querySelector(".copy-label") : null;
    const tabs = document.querySelectorAll(".install-tab");
    let current = "unix";
    let copyTimer = 0;

    tabs.forEach((tab) => {
      tab.addEventListener("click", () => {
        const os = tab.getAttribute("data-os") || "unix";
        if (!cmds[os]) return;
        current = os;
        tabs.forEach((t) => {
          const active = t === tab;
          t.classList.toggle("is-active", active);
          t.setAttribute("aria-selected", active ? "true" : "false");
        });
        if (cmdEl) cmdEl.textContent = cmds[os];
        if (metaEl) metaEl.textContent = metas[os];
      });
    });

    if (copyBtn) {
      copyBtn.addEventListener("click", () => {
        const text = cmds[current];
        const done = () => {
          copyBtn.classList.add("is-copied");
          if (copyLabel) copyLabel.textContent = "Copied";
          clearTimeout(copyTimer);
          copyTimer = setTimeout(() => {
            copyBtn.classList.remove("is-copied");
            if (copyLabel) copyLabel.textContent = "Copy";
          }, 1800);
        };
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(done).catch(done);
        } else {
          const ta = document.createElement("textarea");
          ta.value = text;
          ta.style.position = "fixed";
          ta.style.opacity = "0";
          document.body.appendChild(ta);
          ta.select();
          try {
            document.execCommand("copy");
          } catch (_) {
            // ignore
          }
          document.body.removeChild(ta);
          done();
        }
      });
    }
  }

  /* ========================================================================
     1. Hero — EVE Orbital Ceramic Probe with Pointer-Tracking Sapphire Eyes
     ======================================================================== */
  function initHero() {
    const canvas = document.getElementById("canvas-hero");
    if (!canvas) return;

    const pointer = { tx: 0, ty: 0, x: 0, y: 0 };
    window.addEventListener(
      "pointermove",
      (ev) => {
        const rect = canvas.getBoundingClientRect();
        const cx = rect.left + rect.width * 0.5;
        const cy = rect.top + rect.height * 0.48;
        pointer.tx = E.clamp((ev.clientX - cx) / 360, -1, 1);
        pointer.ty = E.clamp((ev.clientY - cy) / 260, -1, 1);
      },
      { passive: true }
    );

    const satellites = [
      { rx: 1.95, ry: 0.54, tilt: -0.22, speed: 0.42, phase: 0.4, r: 6.5, sapphire: true },
      { rx: 2.38, ry: 0.68, tilt: 0.16, speed: -0.28, phase: 2.6, r: 5.0, sapphire: false },
      { rx: 1.56, ry: 0.42, tilt: 0.08, speed: 0.55, phase: 4.4, r: 4.2, sapphire: true },
    ];

    E.createStage(canvas, (ctx, w, h, t, dt) => {
      ctx.clearRect(0, 0, w, h);

      // Smooth pointer spring
      const follow = 1 - Math.exp(-dt * 6.5);
      pointer.x = E.lerp(pointer.x, pointer.tx, follow);
      pointer.y = E.lerp(pointer.y, pointer.ty, follow);

      const cx = w * 0.5;
      const hover = Math.sin(t * 1.45) * 5.5;
      const cy = h * 0.36 + hover;
      const scale = Math.min(w / 540, h / 270, 1.04);
      const headRx = 56 * scale;
      const headRy = 44 * scale;

      // Ambient pearl halo behind EVE
      const halo = ctx.createRadialGradient(cx, cy, 12, cx, cy, 185 * scale);
      halo.addColorStop(0, "rgba(56, 189, 248, 0.14)");
      halo.addColorStop(0.42, "rgba(255, 255, 255, 0.85)");
      halo.addColorStop(1, "rgba(255, 255, 255, 0)");
      ctx.fillStyle = halo;
      ctx.beginPath();
      ctx.arc(cx, cy, 185 * scale, 0, Math.PI * 2);
      ctx.fill();

      // Gossamer dust motes around the orbital plane
      for (let i = 0; i < 16; i++) {
        const s = i * 47.2 + 5;
        const mx = cx + Math.sin(s + t * 0.16) * (160 + (i % 4) * 34) * scale;
        const my = h * 0.5 + Math.cos(s * 1.3 + t * 0.2) * (62 + (i % 3) * 22) * scale;
        const ma = 0.14 + 0.16 * (0.5 + 0.5 * Math.sin(t * 1.1 + s));
        ctx.beginPath();
        ctx.arc(mx, my, 1.15 + (i % 3) * 0.4, 0, Math.PI * 2);
        ctx.fillStyle =
          i % 2 === 0
            ? `rgba(56, 189, 248, ${ma.toFixed(3)})`
            : `rgba(148, 163, 184, ${(ma * 0.7).toFixed(3)})`;
        ctx.fill();
      }

      // Back halves of orbital rings + back satellites
      const satPos = satellites.map((s) => {
        const ang = t * s.speed + s.phase;
        const ox = Math.cos(ang) * headRx * s.rx;
        const oy = Math.sin(ang) * headRx * s.ry;
        const cosT = Math.cos(s.tilt);
        const sinT = Math.sin(s.tilt);
        return {
          s,
          x: cx + ox * cosT - oy * sinT,
          y: cy + ox * sinT + oy * cosT,
          depth: Math.sin(ang), // < 0 is behind
        };
      });

      satellites.forEach((s, idx) => {
        ctx.save();
        ctx.translate(cx, cy);
        ctx.rotate(s.tilt);
        ctx.beginPath();
        ctx.ellipse(0, 0, headRx * s.rx, headRx * s.ry, 0, Math.PI, Math.PI * 2);
        ctx.strokeStyle =
          idx === 0 ? "rgba(0, 122, 255, 0.16)" : "rgba(15, 23, 42, 0.065)";
        ctx.lineWidth = idx === 0 ? 1.25 : 1;
        ctx.stroke();
        ctx.restore();
      });

      satPos
        .filter((p) => p.depth < 0)
        .forEach((p) => {
          E.drawCeramicSphere(ctx, p.x, p.y, p.s.r * scale, {
            state: p.s.sapphire ? "sapphire" : "neutral",
          });
        });

      // Soft weightless ground shadow beneath levitating EVE probe
      const shadowScale = 1 - (hover / 5.5) * 0.08;
      const groundY = h * 0.905;
      const groundGrad = ctx.createRadialGradient(
        cx,
        groundY,
        4,
        cx,
        groundY,
        54 * scale * shadowScale
      );
      groundGrad.addColorStop(0, "rgba(15, 35, 70, 0.11)");
      groundGrad.addColorStop(0.6, "rgba(0, 122, 255, 0.04)");
      groundGrad.addColorStop(1, "rgba(15, 35, 70, 0)");
      ctx.save();
      ctx.translate(cx, groundY);
      ctx.scale(1, 0.25);
      ctx.fillStyle = groundGrad;
      ctx.beginPath();
      ctx.arc(0, 0, 54 * scale * shadowScale, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();

      // Sculpted levitating EVE teardrop porcelain torso + floating side wings
      const torsoTop = cy + headRy + 10 * scale + Math.sin(t * 1.45 - 0.55) * 2.2;
      const torsoH = 74 * scale;
      const torsoW = 46 * scale;
      ctx.save();

      // Detached sleek porcelain arms/wings gently hovering at torso sides
      [-1, 1].forEach((side) => {
        const wingX = cx + side * (torsoW + 13 * scale);
        const wingY = torsoTop + torsoH * 0.38 + Math.sin(t * 1.45 - 0.9 + side * 0.2) * 2.4;
        ctx.save();
        ctx.translate(wingX, wingY);
        ctx.rotate(side * -0.18 + pointer.x * 0.04);
        const wingGrad = ctx.createLinearGradient(-8 * scale, -22 * scale, 8 * scale, 22 * scale);
        wingGrad.addColorStop(0, "#ffffff");
        wingGrad.addColorStop(0.65, "#f3f7fd");
        wingGrad.addColorStop(1, "#dde7f5");
        ctx.beginPath();
        ctx.ellipse(0, 0, 7.5 * scale, 25 * scale, 0, 0, Math.PI * 2);
        ctx.fillStyle = wingGrad;
        ctx.shadowColor = "rgba(15, 35, 70, 0.08)";
        ctx.shadowBlur = 12;
        ctx.shadowOffsetY = 5;
        ctx.fill();
        ctx.shadowColor = "transparent";
        ctx.strokeStyle = "rgba(15, 23, 42, 0.075)";
        ctx.lineWidth = 0.95;
        ctx.stroke();
        ctx.restore();
      });

      // Teardrop egg-shell porcelain torso (iconic EVE tapered silhouette)
      const bodyGrad = ctx.createRadialGradient(
        cx - torsoW * 0.34,
        torsoTop + torsoH * 0.22,
        4,
        cx,
        torsoTop + torsoH * 0.45,
        torsoH * 0.9
      );
      bodyGrad.addColorStop(0, "#ffffff");
      bodyGrad.addColorStop(0.55, "#f5f9fe");
      bodyGrad.addColorStop(0.88, "#e3ecf8");
      bodyGrad.addColorStop(1, "#d8e3f3");

      ctx.beginPath();
      ctx.moveTo(cx - torsoW * 0.86, torsoTop + 6 * scale);
      ctx.quadraticCurveTo(cx, torsoTop - 6 * scale, cx + torsoW * 0.86, torsoTop + 6 * scale);
      ctx.bezierCurveTo(
        cx + torsoW * 0.96,
        torsoTop + torsoH * 0.48,
        cx + torsoW * 0.48,
        torsoTop + torsoH,
        cx,
        torsoTop + torsoH
      );
      ctx.bezierCurveTo(
        cx - torsoW * 0.48,
        torsoTop + torsoH,
        cx - torsoW * 0.96,
        torsoTop + torsoH * 0.48,
        cx - torsoW * 0.86,
        torsoTop + 6 * scale
      );
      ctx.closePath();
      ctx.fillStyle = bodyGrad;
      ctx.shadowColor = "rgba(15, 35, 70, 0.1)";
      ctx.shadowBlur = 22;
      ctx.shadowOffsetY = 10;
      ctx.fill();
      ctx.shadowColor = "transparent";
      ctx.strokeStyle = "rgba(15, 23, 42, 0.08)";
      ctx.lineWidth = 1.05;
      ctx.stroke();

      // Glossy specular sheen on torso
      ctx.beginPath();
      ctx.ellipse(
        cx - torsoW * 0.28,
        torsoTop + torsoH * 0.28,
        torsoW * 0.18,
        torsoH * 0.22,
        0.22,
        0,
        Math.PI * 2
      );
      ctx.fillStyle = "rgba(255, 255, 255, 0.78)";
      ctx.fill();

      // Tiny bioluminescent sapphire/emerald directive indicator on EVE's chest
      const chestAlpha = 0.6 + 0.35 * Math.sin(t * 2.2);
      ctx.beginPath();
      ctx.arc(cx, torsoTop + torsoH * 0.34, 3 * scale, 0, Math.PI * 2);
      ctx.fillStyle = `rgba(56, 189, 248, ${chestAlpha.toFixed(3)})`;
      ctx.shadowColor = "rgba(0, 122, 255, 0.8)";
      ctx.shadowBlur = 10;
      ctx.fill();
      ctx.restore();

      // Sculpted EVE porcelain ovoid head
      ctx.save();
      const tiltAngle = pointer.x * 0.08;
      ctx.translate(cx, cy);
      ctx.rotate(tiltAngle);

      const headGrad = ctx.createRadialGradient(
        -headRx * 0.34,
        -headRy * 0.38,
        headRx * 0.08,
        0,
        0,
        headRx * 1.15
      );
      headGrad.addColorStop(0, "#ffffff");
      headGrad.addColorStop(0.58, "#f7fafe");
      headGrad.addColorStop(0.88, "#e6eef9");
      headGrad.addColorStop(1, "#d9e4f4");

      ctx.shadowColor = "rgba(15, 35, 70, 0.12)";
      ctx.shadowBlur = 28;
      ctx.shadowOffsetY = 12;
      ctx.beginPath();
      ctx.ellipse(0, 0, headRx, headRy, 0, 0, Math.PI * 2);
      ctx.fillStyle = headGrad;
      ctx.fill();

      ctx.shadowColor = "transparent";
      ctx.strokeStyle = "rgba(15, 23, 42, 0.085)";
      ctx.lineWidth = 1.15;
      ctx.stroke();

      // Glossy top porcelain specular highlight
      ctx.beginPath();
      ctx.ellipse(
        -headRx * 0.22,
        -headRy * 0.54,
        headRx * 0.42,
        headRy * 0.16,
        -0.25,
        0,
        Math.PI * 2
      );
      ctx.fillStyle = "rgba(255, 255, 255, 0.88)";
      ctx.fill();

      // EVE's sleek curved midnight-sapphire visor faceplate
      const visorX = pointer.x * 7 * scale;
      const visorY = 4 * scale + pointer.y * 4.5 * scale;
      const visorW = headRx * 1.36;
      const visorH = headRy * 0.84;

      const visorGrad = ctx.createLinearGradient(
        visorX,
        visorY - visorH * 0.5,
        visorX,
        visorY + visorH * 0.5
      );
      visorGrad.addColorStop(0, "#091322");
      visorGrad.addColorStop(0.55, "#112038");
      visorGrad.addColorStop(1, "#0b1628");

      ctx.save();
      E.roundedRectPath(
        ctx,
        visorX - visorW * 0.5,
        visorY - visorH * 0.5,
        visorW,
        visorH,
        visorH * 0.5
      );
      ctx.fillStyle = visorGrad;
      ctx.fill();
      ctx.strokeStyle = "rgba(148, 163, 184, 0.22)";
      ctx.lineWidth = 1;
      ctx.stroke();
      ctx.clip();

      // Visor curved glass reflection
      ctx.beginPath();
      ctx.ellipse(
        visorX - visorW * 0.12,
        visorY - visorH * 0.44,
        visorW * 0.44,
        visorH * 0.24,
        -0.08,
        0,
        Math.PI * 2
      );
      ctx.fillStyle = "rgba(255, 255, 255, 0.11)";
      ctx.fill();

      // Bioluminescent Sapphire Eyes (gently follow pointer + natural blink)
      const blinkCycle = t % 4.8;
      let eyeOpen = 1;
      if (blinkCycle > 4.58 && blinkCycle < 4.76) {
        const b = (blinkCycle - 4.58) / 0.18;
        eyeOpen = Math.max(0.08, 1 - Math.sin(b * Math.PI) * 0.94);
      }

      const gazeX = visorX + pointer.x * 6 * scale;
      const gazeY = visorY + pointer.y * 3.5 * scale;
      const eyeOffset = visorW * 0.205;
      const eyeRx = 11.2 * scale;
      const eyeRy = 6.8 * scale * eyeOpen;

      [-1, 1].forEach((side) => {
        const ex = gazeX + side * eyeOffset;
        const ey = gazeY;
        const tilt = side * -0.14;

        // Soft sapphire ambient bloom inside visor
        const glow = ctx.createRadialGradient(ex, ey, 1, ex, ey, eyeRx * 2.1);
        glow.addColorStop(0, "rgba(56, 189, 248, 0.52)");
        glow.addColorStop(0.55, "rgba(0, 122, 255, 0.22)");
        glow.addColorStop(1, "rgba(0, 122, 255, 0)");
        ctx.fillStyle = glow;
        ctx.beginPath();
        ctx.arc(ex, ey, eyeRx * 2.1, 0, Math.PI * 2);
        ctx.fill();

        // Luminous sapphire eye arc
        ctx.save();
        ctx.translate(ex, ey);
        ctx.rotate(tilt);

        const eyeGrad = ctx.createLinearGradient(0, -eyeRy, 0, eyeRy);
        eyeGrad.addColorStop(0, "#7dd3fc");
        eyeGrad.addColorStop(0.5, "#38bdf8");
        eyeGrad.addColorStop(1, "#007aff");

        ctx.beginPath();
        ctx.ellipse(0, 0, eyeRx, eyeRy, 0, 0, Math.PI * 2);
        ctx.fillStyle = eyeGrad;
        ctx.shadowColor = "#38bdf8";
        ctx.shadowBlur = 12;
        ctx.fill();

        // Whisper-fine horizontal EVE scanlines across the eye
        ctx.shadowColor = "transparent";
        ctx.strokeStyle = "rgba(9, 19, 34, 0.34)";
        ctx.lineWidth = 0.85;
        for (let sy = -eyeRy + 2; sy < eyeRy; sy += 2.3) {
          ctx.beginPath();
          ctx.moveTo(-eyeRx - 1, sy);
          ctx.lineTo(eyeRx + 1, sy);
          ctx.stroke();
        }
        ctx.restore();
      });

      ctx.restore(); // end visor clip
      ctx.restore(); // end head transform

      // Front halves of orbital rings + front satellites
      satellites.forEach((s, idx) => {
        ctx.save();
        ctx.translate(cx, cy);
        ctx.rotate(s.tilt);
        ctx.beginPath();
        ctx.ellipse(0, 0, headRx * s.rx, headRx * s.ry, 0, 0, Math.PI);
        ctx.strokeStyle =
          idx === 0 ? "rgba(0, 122, 255, 0.26)" : "rgba(15, 23, 42, 0.085)";
        ctx.lineWidth = idx === 0 ? 1.35 : 1;
        ctx.stroke();
        ctx.restore();
      });

      satPos
        .filter((p) => p.depth >= 0)
        .forEach((p) => {
          E.drawCeramicSphere(ctx, p.x, p.y, p.s.r * scale, {
            state: p.s.sapphire ? "sapphire" : "neutral",
          });
        });
    });
  }

  /* ========================================================================
     2. Stage 01 — Proof Before Motion (Spock Mode)
     ======================================================================== */
  function initSpockDemo() {
    const canvas = document.getElementById("canvas-spock");
    if (!canvas) return;

    // 14 normalized orbital state nodes (ring 0 = INIT, ring 1 = 5 states, ring 2 = 8 states)
    const nodeDefs = [
      { id: "INIT", ring: 0, angle: 0, label: "INIT" },
      // Ring 1 (5 states)
      { id: "AUTH", ring: 1, angle: -1.57, label: "AUTH" },
      { id: "CREDIT", ring: 1, angle: -0.31, label: "CREDIT" },
      { id: "DEBIT", ring: 1, angle: 0.94, label: "DEBIT" },
      { id: "ESCROW", ring: 1, angle: 2.2, label: "ESCROW" },
      { id: "AUDIT", ring: 1, angle: 3.45, label: "AUDIT" },
      // Ring 2 (8 states)
      { id: "S06", ring: 2, angle: -2.1, label: "S06" },
      { id: "S07", ring: 2, angle: -1.2, label: "S07" },
      { id: "S08", ring: 2, angle: -0.5, label: "S08" },
      { id: "S09", ring: 2, angle: 0.22, label: "S09" },
      { id: "OVERDRAW", ring: 2, angle: 0.94, label: "BAL<0", bugTarget: true },
      { id: "S11", ring: 2, angle: 1.72, label: "S11" },
      { id: "S12", ring: 2, angle: 2.52, label: "S12" },
      { id: "S13", ring: 2, angle: 3.3, label: "S13" },
    ];

    const edges = [
      [0, 1], [0, 2], [0, 3], [0, 4], [0, 5],
      [1, 6], [1, 7],
      [2, 8], [2, 9],
      [3, 9], [3, 10],
      [4, 11], [4, 12],
      [5, 13], [5, 6],
    ];

    const bugPathNodes = [0, 3, 10];
    const bugPathEdges = [[0, 3], [3, 10]];

    const sim = {
      mode: "proved", // proved | proving | bug
      animT: 3.0,
    };

    function triggerProve() {
      sim.mode = "proving";
      sim.animT = 0;
      setStatus("status-spock", "EXPLORING · BFS WAVE", "sapphire");
    }

    function triggerBug() {
      sim.mode = "bug";
      sim.animT = 0;
      setStatus("status-spock", "BLOCKED · COUNTEREXAMPLE IN 2 HOPS", "alert");
    }

    const btnProve = document.getElementById("btn-spock-prove");
    const btnBug = document.getElementById("btn-spock-bug");
    if (btnProve) btnProve.addEventListener("click", triggerProve);
    if (btnBug) btnBug.addEventListener("click", triggerBug);

    setStatus("status-spock", "COI BFS · 14 STATES", "safe");

    E.createStage(canvas, (ctx, w, h, t, dt) => {
      E.drawPorcelainField(ctx, w, h, t, { rings: true, motes: 12 });

      sim.animT += dt;
      if (sim.mode === "proving" && sim.animT >= 2.0) {
        sim.mode = "proved";
        setStatus("status-spock", "COI BFS · 14 STATES", "safe");
      }

      const cx = w * 0.5;
      const cy = h * 0.46;
      const compact = w < 540;
      const rx1 = Math.min(w * 0.19, compact ? 82 : 132);
      const ry1 = Math.min(h * 0.185, compact ? 58 : 74);
      const rx2 = Math.min(w * 0.38, compact ? 142 : 268);
      const ry2 = Math.min(h * 0.34, compact ? 108 : 136);

      const pos = nodeDefs.map((n, i) => {
        if (n.ring === 0) {
          return { x: cx, y: cy + Math.sin(t * 1.4) * 2.5 };
        }
        const rx = n.ring === 1 ? rx1 : rx2;
        const ry = n.ring === 1 ? ry1 : ry2;
        const drift = Math.sin(t * 0.9 + i * 0.9) * 3.5;
        return {
          x: cx + Math.cos(n.angle) * rx,
          y: cy + Math.sin(n.angle) * ry + drift,
        };
      });

      // Expanding sapphire BFS wave ring during proving
      if (sim.mode === "proving") {
        const wave = E.easeOutCubic(sim.animT / 1.85);
        ctx.save();
        ctx.beginPath();
        ctx.ellipse(cx, cy, rx2 * 1.15 * wave, ry2 * 1.15 * wave, 0, 0, Math.PI * 2);
        ctx.strokeStyle = `rgba(0, 122, 255, ${(0.32 * (1 - wave)).toFixed(3)})`;
        ctx.lineWidth = 2;
        ctx.stroke();
        ctx.restore();
      }

      // Draw edges
      edges.forEach(([a, b]) => {
        const pa = pos[a];
        const pb = pos[b];
        const mx = (pa.x + pb.x) * 0.5 + (pb.y - pa.y) * 0.08;
        const my = (pa.y + pb.y) * 0.5 - (pb.x - pa.x) * 0.08;

        const isBugEdge =
          sim.mode === "bug" &&
          bugPathEdges.some(([u, v]) => u === a && v === b);

        if (isBugEdge) {
          const hopIdx = a === 0 ? 0 : 1;
          const localP = E.clamp((sim.animT - hopIdx * 0.42) / 0.45, 0, 1);
          E.drawCurveBeam(ctx, pa.x, pa.y, mx, my, pb.x, pb.y, localP, {
            color: P.coral,
            glow: "rgba(239, 68, 68, 0.55)",
            width: 2.6,
          });
        } else if (sim.mode === "proving") {
          const ringA = nodeDefs[a].ring;
          const localP = E.clamp((sim.animT - ringA * 0.55) / 0.55, 0, 1);
          E.drawCurveBeam(ctx, pa.x, pa.y, mx, my, pb.x, pb.y, localP, {
            color: P.sapphire,
            glow: "rgba(56, 189, 248, 0.55)",
            width: 2.0,
          });
        } else if (sim.mode === "proved") {
          // Serene emerald settled edge with subtle ambient sheen
          E.drawCurveBeam(ctx, pa.x, pa.y, mx, my, pb.x, pb.y, 1, {
            color: "rgba(16, 185, 129, 0.34)",
            glow: "rgba(16, 185, 129, 0.2)",
            width: 1.45,
          });
        } else {
          // Dimmed unaffected edges during bug state
          E.drawCurveBeam(ctx, pa.x, pa.y, mx, my, pb.x, pb.y, 0, {
            trackColor: "rgba(15, 23, 42, 0.055)",
          });
        }
      });

      // Draw ceramic state spheres
      nodeDefs.forEach((n, i) => {
        const p = pos[i];
        const r = n.ring === 0 ? (compact ? 22 : 27) : n.ring === 1 ? (compact ? 16 : 20) : (compact ? 13.5 : 17);
        let state = "neutral";
        let pulse = 0;

        if (sim.mode === "proved") {
          state = "emerald";
          pulse = 0.2 + 0.15 * Math.sin(t * 2.1 - n.ring * 0.9 + i * 0.3);
        } else if (sim.mode === "proving") {
          const arrive = n.ring * 0.55;
          if (sim.animT >= arrive + 0.5) {
            state = "emerald";
            pulse = 0.25;
          } else if (sim.animT >= arrive) {
            state = "sapphire";
            pulse = 0.7;
          }
        } else if (sim.mode === "bug") {
          const hop = bugPathNodes.indexOf(i);
          if (hop >= 0 && sim.animT >= hop * 0.42) {
            state = i === 10 ? "coral" : "sapphire";
            if (i === 10) {
              pulse = 0.55 + 0.35 * Math.sin(t * 5.2);
            } else if (sim.animT > 0.85) {
              state = "coral";
              pulse = 0.22;
            }
          }
        }

        const displayLabel = n.bugTarget && sim.mode !== "bug" ? "S10" : n.label;
        E.drawCeramicSphere(ctx, p.x, p.y, r, {
          state,
          pulse,
          label: displayLabel,
          fontSize: n.ring === 0 ? (compact ? 9.5 : 11) : compact ? 8.5 : 9.5,
        });
      });

      // Clean floating diagnostic pill with generous porcelain margin
      if (sim.mode === "bug" && sim.animT > 0.75) {
        E.drawMicroPill(
          ctx,
          cx,
          h - 22,
          "INVARIANT VIOLATED · INIT → DEBIT → BAL<0 · EXECUTION HALTED",
          { tone: "coral", fontSize: compact ? 8.5 : 10 }
        );
      } else if (sim.mode === "proved") {
        E.drawMicroPill(
          ctx,
          cx,
          h - 22,
          "ALL INVARIANTS PROVED · 0 COUNTEREXAMPLES",
          { tone: "emerald", fontSize: compact ? 8.5 : 10 }
        );
      }
    });
  }

  /* ========================================================================
     3. Stage 02 — Living Software (Smalltalk × Lisp Machine)
     ======================================================================== */
  function initLivingDemo() {
    const canvas = document.getElementById("canvas-living");
    if (!canvas) return;

    const orbs = [];
    for (let i = 0; i < 18; i++) {
      orbs.push({
        u: i / 18,
        lane: (i % 3) - 1, // -1, 0, 1
        speed: 0.145 + (i % 3) * 0.012,
        r: 5.5 + (i % 2) * 1.4,
      });
    }

    const sim = {
      epoch: 1,
      ripple: 0,
      rippleDir: 1, // 1 = evolve, -1 = rollback
      shield: 0,
      brokenPatch: null, // { t: 0..1 }
      processed: 420,
    };

    function evolve() {
      sim.epoch = sim.epoch >= 4 ? 1 : sim.epoch + 1;
      sim.ripple = 1;
      sim.rippleDir = 1;
      setStatus("status-living", `EPOCH V${sim.epoch} · 0 DROPPED`, "sapphire");
    }

    function sendBroken() {
      sim.brokenPatch = { t: 0 };
      sim.shield = 1;
      setStatus("status-living", "PATCH DEFLECTED · 0 DROPPED", "alert");
    }

    function rollback() {
      sim.epoch = sim.epoch <= 1 ? 1 : sim.epoch - 1;
      sim.ripple = 1;
      sim.rippleDir = -1;
      setStatus("status-living", `ROLLED BACK → EPOCH V${sim.epoch}`, "safe");
    }

    const b1 = document.getElementById("btn-living-evolve");
    const b2 = document.getElementById("btn-living-broken");
    const b3 = document.getElementById("btn-living-rollback");
    if (b1) b1.addEventListener("click", evolve);
    if (b2) b2.addEventListener("click", sendBroken);
    if (b3) b3.addEventListener("click", rollback);

    setStatus("status-living", "EPOCH V1 · 0 DROPPED", "safe");

    E.createStage(canvas, (ctx, w, h, t, dt) => {
      E.drawPorcelainField(ctx, w, h, t, { rings: false, motes: 10 });

      const cx = w * 0.5;
      const cy = h * 0.475;
      const compact = w < 540;
      const coreR = compact ? 50 : 66;

      sim.ripple = Math.max(0, sim.ripple - dt * 1.05);
      sim.shield = Math.max(0, sim.shield - dt * 0.72);

      // 3 gossamer flow streamlines passing seamlessly through the core
      [-1, 0, 1].forEach((lane) => {
        ctx.save();
        ctx.beginPath();
        for (let i = 0; i <= 48; i++) {
          const u = i / 48;
          const x = E.lerp(28, w - 28, u);
          const pinch = Math.exp(-Math.pow((u - 0.5) * 4.5, 2));
          const spread = (compact ? 42 : 58) * (1 - pinch * 0.68);
          const y = cy + lane * spread + Math.sin(u * Math.PI * 2 + t * 0.9 + lane) * 5;
          if (i === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.strokeStyle = "rgba(0, 122, 255, 0.11)";
        ctx.lineWidth = 1.25;
        ctx.stroke();
        ctx.restore();
      });

      // Flowing pearl request orbs
      orbs.forEach((orb) => {
        const prevU = orb.u;
        orb.u = (orb.u + orb.speed * dt) % 1;
        if (prevU < 0.5 && orb.u >= 0.5) sim.processed += 1;

        const x = E.lerp(28, w - 28, orb.u);
        const pinch = Math.exp(-Math.pow((orb.u - 0.5) * 4.5, 2));
        const spread = (compact ? 42 : 58) * (1 - pinch * 0.68);
        const y = cy + orb.lane * spread + Math.sin(orb.u * Math.PI * 2 + t * 0.9 + orb.lane) * 5;

        const transformed = orb.u > 0.5;
        const orbState = transformed
          ? sim.epoch % 2 === 0
            ? "emerald"
            : "sapphire"
          : "neutral";
        const edgeFade = Math.min(orb.u * 10, (1 - orb.u) * 10, 1);
        ctx.save();
        ctx.globalAlpha = edgeFade;
        E.drawCeramicSphere(ctx, x, y, orb.r, {
          state: orbState,
          pulse: transformed ? 0.22 : 0,
        });
        ctx.restore();
      });

      // Evolve / Rollback sapphire wave ring expanding cleanly inside the stage
      if (sim.ripple > 0.01) {
        const p = 1 - sim.ripple;
        const ringR = coreR + E.easeOutCubic(p) * (compact ? 64 : 88);
        ctx.save();
        ctx.beginPath();
        ctx.arc(cx, cy, ringR, 0, Math.PI * 2);
        ctx.strokeStyle =
          sim.rippleDir > 0
            ? `rgba(0, 122, 255, ${(sim.ripple * 0.52).toFixed(3)})`
            : `rgba(16, 185, 129, ${(sim.ripple * 0.52).toFixed(3)})`;
        ctx.lineWidth = 2.2;
        ctx.stroke();
        ctx.restore();
      }

      // Translucent Sapphire Proof-Field Dome when deflecting a broken patch
      if (sim.shield > 0.01) {
        const fieldR = coreR + 24;
        ctx.save();
        const grad = ctx.createRadialGradient(cx, cy, coreR * 0.8, cx, cy, fieldR + 12);
        grad.addColorStop(0, `rgba(56, 189, 248, ${(sim.shield * 0.04).toFixed(3)})`);
        grad.addColorStop(0.75, `rgba(0, 122, 255, ${(sim.shield * 0.24).toFixed(3)})`);
        grad.addColorStop(1, "rgba(0, 122, 255, 0)");
        ctx.fillStyle = grad;
        ctx.beginPath();
        ctx.arc(cx, cy, fieldR + 12, 0, Math.PI * 2);
        ctx.fill();

        ctx.beginPath();
        ctx.arc(cx, cy, fieldR, 0, Math.PI * 2);
        ctx.strokeStyle = `rgba(0, 122, 255, ${(sim.shield * 0.65).toFixed(3)})`;
        ctx.lineWidth = 2;
        ctx.stroke();
        ctx.restore();
      }

      // Broken patch orb arcing down and deflecting cleanly off the sapphire proof field
      if (sim.brokenPatch) {
        sim.brokenPatch.t += dt * 0.92;
        const bt = sim.brokenPatch.t;
        if (bt >= 1.15) {
          sim.brokenPatch = null;
        } else {
          const hitT = 0.42;
          let bx, by, alpha = 1;
          if (bt < hitT) {
            const u = E.easeInOutCubic(bt / hitT);
            bx = E.lerp(cx - 110, cx - 22, u);
            by = E.lerp(42, cy - coreR - 24, u);
          } else {
            const u = E.easeOutCubic((bt - hitT) / 0.73);
            bx = E.lerp(cx - 22, cx + 165, u);
            by = cy - coreR - 24 - Math.sin(u * Math.PI * 0.72) * 58 + u * u * 35;
            alpha = 1 - u;
          }
          ctx.save();
          ctx.globalAlpha = E.clamp(alpha, 0, 1);
          E.drawCeramicSphere(ctx, bx, by, 13, {
            state: "coral",
            pulse: 0.6,
            label: "BAD",
            fontSize: 8,
          });
          ctx.restore();
        }
      }

      // Sculpted Center Ceramic Core Capsule
      ctx.save();
      // Rotating orbital sapphire arc around core
      const orbitRot = t * (0.7 + sim.epoch * 0.25) * (sim.rippleDir < 0 && sim.ripple > 0.2 ? -2.2 : 1);
      ctx.beginPath();
      ctx.arc(cx, cy, coreR + 11, orbitRot, orbitRot + Math.PI * 1.25);
      ctx.strokeStyle =
        sim.epoch % 2 === 0 ? "rgba(16, 185, 129, 0.55)" : "rgba(0, 122, 255, 0.55)";
      ctx.lineWidth = 2;
      ctx.lineCap = "round";
      ctx.stroke();

      ctx.beginPath();
      ctx.arc(cx, cy, coreR + 11, orbitRot + Math.PI * 1.45, orbitRot + Math.PI * 1.85);
      ctx.strokeStyle = "rgba(148, 163, 184, 0.28)";
      ctx.lineWidth = 1.4;
      ctx.stroke();

      E.drawCeramicSphere(ctx, cx, cy, coreR, {
        state: sim.shield > 0.15 ? "sapphire" : sim.epoch % 2 === 0 ? "emerald" : "sapphire",
        pulse: sim.ripple * 0.65,
        label: `EPOCH V${sim.epoch}`,
        sublabel: "LIVE CORE",
        fontSize: compact ? 12 : 14.5,
        subFontSize: compact ? 8 : 9,
      });
      ctx.restore();

      // Whisper labels left & right + bottom summary pill
      if (!compact) {
        ctx.save();
        ctx.font = `500 10px ${P.fontMono}`;
        ctx.fillStyle = P.inkWhisper;
        ctx.textAlign = "left";
        ctx.fillText("INCOMING STREAM", 34, cy - 86);
        ctx.textAlign = "right";
        ctx.fillText("VERIFIED OUTPUT", w - 34, cy - 86);
        ctx.restore();
      }

      E.drawMicroPill(
        ctx,
        cx,
        h - 24,
        `PROCESSED ${sim.processed} REQUESTS · 0 DROPPED · O(1) ROLLBACK`,
        { tone: sim.shield > 0.2 ? "coral" : "sapphire", fontSize: compact ? 8.5 : 10 }
      );
    });
  }

  /* ========================================================================
     4. Stage 03 — One Binary, Every World (Self-Replicating 6-Target Quine)
     ======================================================================== */
  function initQuineDemo() {
    const canvas = document.getElementById("canvas-quine");
    if (!canvas) return;

    const worlds = [
      { name: "macOS", sub: "ARM64", angle: -Math.PI / 2 },
      { name: "Linux", sub: "ARM64", angle: -Math.PI / 6 },
      { name: "Linux", sub: "x86-64", angle: Math.PI / 6 },
      { name: "Windows", sub: "x64 PE", angle: Math.PI / 2 },
      { name: "WASM", sub: "1.0", angle: (5 * Math.PI) / 6 },
      { name: "WASI", sub: "CLI", angle: -(5 * Math.PI) / 6 },
    ];

    const sim = {
      mode: "verified", // verified | replicating | tampered
      animT: 2.5,
      tamperIdx: 1,
    };

    function replicate() {
      sim.mode = "replicating";
      sim.animT = 0;
      setStatus("status-quine", "REPLICATING · 6 TARGETS", "sapphire");
    }

    function tamper() {
      sim.mode = "tampered";
      sim.animT = 0;
      sim.tamperIdx = (sim.tamperIdx + 1) % worlds.length;
      setStatus("status-quine", "TAMPERED · BLAKE3 REJECTED", "alert");
    }

    const b1 = document.getElementById("btn-quine-replicate");
    const b2 = document.getElementById("btn-quine-tamper");
    if (b1) b1.addEventListener("click", replicate);
    if (b2) b2.addEventListener("click", tamper);

    setStatus("status-quine", "SHA-256 IDENTICAL · 230 MS", "safe");

    E.createStage(canvas, (ctx, w, h, t, dt) => {
      E.drawPorcelainField(ctx, w, h, t, { rings: true, motes: 12 });

      sim.animT += dt;
      if (sim.mode === "replicating" && sim.animT >= 1.65) {
        sim.mode = "verified";
        setStatus("status-quine", "SHA-256 IDENTICAL · 230 MS", "safe");
      }

      const cx = w * 0.5;
      const cy = h * 0.455;
      const compact = w < 540;
      const rx = Math.min(w * 0.355, compact ? 128 : 252);
      const ry = Math.min(h * 0.315, compact ? 102 : 124);

      // Orbit ellipse
      ctx.save();
      ctx.beginPath();
      ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
      ctx.strokeStyle =
        sim.mode === "tampered"
          ? "rgba(239, 68, 68, 0.14)"
          : "rgba(0, 122, 255, 0.12)";
      ctx.lineWidth = 1.1;
      ctx.stroke();
      ctx.restore();

      // World positions + whisper-thin energy beams
      const worldPositions = worlds.map((world, i) => {
        const ang = world.angle + Math.sin(t * 0.25) * 0.04;
        return {
          world,
          x: cx + Math.cos(ang) * rx,
          y: cy + Math.sin(ang) * ry + Math.sin(t * 1.2 + i) * 3,
        };
      });

      worldPositions.forEach((wp, i) => {
        const mx = (cx + wp.x) * 0.5 + (wp.y - cy) * 0.1;
        const my = (cy + wp.y) * 0.5 - (wp.x - cx) * 0.1;

        if (sim.mode === "replicating") {
          const p = E.clamp((sim.animT - i * 0.12) / 0.65, 0, 1);
          E.drawCurveBeam(ctx, cx, cy, mx, my, wp.x, wp.y, p, {
            color: P.sapphire,
            glow: "rgba(56, 189, 248, 0.55)",
            width: 2.1,
          });
        } else if (sim.mode === "verified") {
          E.drawCurveBeam(ctx, cx, cy, mx, my, wp.x, wp.y, 1, {
            color: "rgba(0, 122, 255, 0.24)",
            glow: "rgba(56, 189, 248, 0.22)",
            width: 1.35,
          });
        } else if (sim.mode === "tampered") {
          const isBad = i === sim.tamperIdx;
          if (isBad) {
            const p = E.clamp(sim.animT / 0.45, 0, 1);
            E.drawCurveBeam(ctx, cx, cy, mx, my, wp.x, wp.y, p, {
              color: P.coral,
              glow: "rgba(239, 68, 68, 0.6)",
              width: 2.5,
            });
          } else {
            E.drawCurveBeam(ctx, cx, cy, mx, my, wp.x, wp.y, 0, {
              trackColor: "rgba(15, 23, 42, 0.055)",
            });
          }
        }
      });

      // Center porcelain Quine Capsule with BLAKE3 seal ring
      const coreR = compact ? 38 : 48;
      ctx.save();
      ctx.beginPath();
      if (sim.mode === "tampered") {
        ctx.setLineDash([7, 6]);
        ctx.strokeStyle = "rgba(239, 68, 68, 0.68)";
      } else {
        ctx.strokeStyle = "rgba(0, 122, 255, 0.42)";
      }
      ctx.arc(cx, cy, coreR + 10, t * 0.55, t * 0.55 + Math.PI * 1.82);
      ctx.lineWidth = 1.8;
      ctx.stroke();
      ctx.restore();

      E.drawCeramicSphere(ctx, cx, cy, coreR, {
        state: sim.mode === "tampered" ? "coral" : "sapphire",
        pulse: sim.mode === "replicating" ? 0.55 : 0.22,
        label: "ULTRAC",
        sublabel: sim.mode === "tampered" ? "1 BIT FLIP" : "BLAKE3",
        fontSize: compact ? 11 : 13,
        subFontSize: compact ? 7.5 : 8.5,
      });

      // 6 Satellite Worlds
      worldPositions.forEach((wp, i) => {
        const satR = compact ? 24 : 31;
        let state = "neutral";
        let pulse = 0;

        if (sim.mode === "verified") {
          state = "emerald";
          pulse = 0.16 + 0.12 * Math.sin(t * 2 + i);
        } else if (sim.mode === "replicating") {
          const arrived = sim.animT - i * 0.12;
          if (arrived >= 0.65) {
            state = "emerald";
            pulse = 0.35;
          } else if (arrived >= 0.1) {
            state = "sapphire";
            pulse = 0.5;
          }
        } else if (sim.mode === "tampered" && i === sim.tamperIdx) {
          state = "coral";
          pulse = 0.55 + 0.3 * Math.sin(t * 6);
        }

        E.drawCeramicSphere(ctx, wp.x, wp.y, satR, {
          state,
          pulse,
          label: wp.world.name,
          sublabel: wp.world.sub,
          fontSize: compact ? 9 : 10.5,
          subFontSize: compact ? 7 : 8,
        });
      });

      E.drawMicroPill(
        ctx,
        cx,
        h - 24,
        sim.mode === "tampered"
          ? "1-BIT TAMPER DETECTED · BLAKE3 CAPSULE REJECTED · EXIT 1"
          : "ZERO CC · ZERO LD · ZERO LIBC · 6/6 FIXED-POINT VERIFIED",
        { tone: sim.mode === "tampered" ? "coral" : "emerald", fontSize: compact ? 8.5 : 10 }
      );
    });
  }

  /* ========================================================================
     5. Stage 04 — Time-Travel Chaos (Deterministic Simulation Testing)
     ======================================================================== */
  function initDstDemo() {
    const canvas = document.getElementById("canvas-dst");
    if (!canvas) return;

    const TOTAL_EVENTS = 24;
    const CAUSAL_INDICES = [7, 18]; // The 2 shrunk minimal steps

    const sim = {
      mode: "idle", // idle | crash | shrunk | verify
      animT: 0,
      seeds: 0,
    };

    function simulateCrash() {
      sim.mode = "crash";
      sim.animT = 0;
      setStatus("status-dst", "FAULT DETECTED · 24 EVENTS", "alert");
    }

    function verifyWorlds() {
      sim.mode = "verify";
      sim.animT = 0;
      sim.seeds = 0;
      setStatus("status-dst", "VERIFYING · 0 / 1,000 WORLDS", "sapphire");
    }

    const b1 = document.getElementById("btn-dst-crash");
    const b2 = document.getElementById("btn-dst-verify");
    if (b1) b1.addEventListener("click", simulateCrash);
    if (b2) b2.addEventListener("click", verifyWorlds);

    setStatus("status-dst", "SEED #4091 · READY", "sapphire");

    E.createStage(canvas, (ctx, w, h, t, dt) => {
      E.drawPorcelainField(ctx, w, h, t, { rings: true, motes: 10 });

      sim.animT += dt;
      const cx = w * 0.5;
      const compact = w < 540;
      const clusterY = h * 0.34;
      const diskY = h * 0.62;
      const timelineY = h * 0.84;

      if (sim.mode === "crash" && sim.animT >= 1.55) {
        sim.mode = "shrunk";
        sim.animT = 0;
        setStatus("status-dst", "SHRUNK · 24 → 2 STEPS", "safe");
      }

      if (sim.mode === "verify") {
        const p = E.easeOutCubic(E.clamp(sim.animT / 1.9, 0, 1));
        sim.seeds = Math.round(p * 1000);
        if (sim.seeds >= 1000) {
          setStatus("status-dst", "1,000 WORLDS · 0 FAILURES", "safe");
        } else {
          setStatus("status-dst", `SWEEPING · ${sim.seeds} / 1,000 WORLDS`, "sapphire");
        }
      }

      // 4 minimalist ceramic satellite nodes in a calm arc
      const spreadX = Math.min(w * 0.3, compact ? 115 : 210);
      const nodes = [
        { label: "N1", x: cx - spreadX, y: clusterY + 18 + Math.sin(t * 1.1) * 3 },
        { label: "N2", x: cx - spreadX * 0.36, y: clusterY - 22 + Math.sin(t * 1.1 + 1.2) * 3 },
        { label: "N3", x: cx + spreadX * 0.36, y: clusterY - 22 + Math.sin(t * 1.1 + 2.4) * 3 },
        { label: "N4", x: cx + spreadX, y: clusterY + 18 + Math.sin(t * 1.1 + 3.6) * 3 },
      ];

      // Links between constellation nodes & ceramic memory disk
      for (let i = 0; i < nodes.length - 1; i++) {
        const a = nodes[i];
        const b = nodes[i + 1];
        const partitioned = (sim.mode === "crash" || sim.mode === "shrunk") && i === 1;
        ctx.save();
        ctx.beginPath();
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
        if (partitioned) {
          ctx.setLineDash([5, 5]);
          ctx.strokeStyle = "rgba(239, 68, 68, 0.55)";
          ctx.lineWidth = 1.6;
        } else if (sim.mode === "verify") {
          ctx.strokeStyle = "rgba(16, 185, 129, 0.42)";
          ctx.lineWidth = 1.5;
        } else {
          ctx.strokeStyle = "rgba(0, 122, 255, 0.2)";
          ctx.lineWidth = 1.2;
        }
        ctx.stroke();
        ctx.restore();
      }

      // Write beams from nodes down to Ceramic Memory Disk
      nodes.forEach((n, i) => {
        const badWrite = (sim.mode === "crash" || sim.mode === "shrunk") && i === 2;
        const pulseP = sim.mode === "verify" ? 1 : (t * 0.55 + i * 0.24) % 1;
        const mx = (n.x + cx) * 0.5;
        const my = (n.y + diskY) * 0.5 + 8;
        E.drawCurveBeam(ctx, n.x, n.y, mx, my, cx, diskY - 12, badWrite ? 0.62 : pulseP, {
          color: badWrite ? P.coral : sim.mode === "verify" ? P.emerald : P.sapphire,
          glow: badWrite
            ? "rgba(239, 68, 68, 0.45)"
            : sim.mode === "verify"
              ? "rgba(16, 185, 129, 0.35)"
              : "rgba(56, 189, 248, 0.35)",
          width: badWrite ? 2.1 : 1.3,
        });
      });

      // Draw 4 satellite spheres
      nodes.forEach((n, i) => {
        let state = "neutral";
        if (sim.mode === "verify") state = "emerald";
        else if ((sim.mode === "crash" || sim.mode === "shrunk") && (i === 1 || i === 2)) {
          state = i === 2 ? "coral" : "sapphire";
        } else if (i === 0 || i === 3) {
          state = "sapphire";
        }
        E.drawCeramicSphere(ctx, n.x, n.y, compact ? 18 : 22, {
          state,
          pulse: state === "coral" ? 0.45 : sim.mode === "verify" ? 0.3 : 0.1,
          label: n.label,
          fontSize: compact ? 9 : 10.5,
        });
      });

      // Sculpted Ceramic Memory Disk (layered porcelain platter)
      const diskRx = compact ? 54 : 74;
      const diskRy = compact ? 15 : 19;
      ctx.save();

      // Verify sweep mint halo around disk
      if (sim.mode === "verify") {
        const wave = (t * 1.4) % 1;
        ctx.beginPath();
        ctx.ellipse(cx, diskY, diskRx + wave * 65, diskRy + wave * 20, 0, 0, Math.PI * 2);
        ctx.strokeStyle = `rgba(16, 185, 129, ${(0.36 * (1 - wave)).toFixed(3)})`;
        ctx.lineWidth = 1.8;
        ctx.stroke();
      }

      // Disk shadow
      ctx.beginPath();
      ctx.ellipse(cx, diskY + 13, diskRx * 0.96, diskRy * 0.72, 0, 0, Math.PI * 2);
      ctx.fillStyle = "rgba(15, 30, 60, 0.08)";
      ctx.fill();

      // Disk ceramic rim thickness
      const diskGrad = ctx.createLinearGradient(cx - diskRx, diskY, cx + diskRx, diskY);
      diskGrad.addColorStop(0, "#e5eef9");
      diskGrad.addColorStop(0.5, "#ffffff");
      diskGrad.addColorStop(1, "#e2ecf8");
      ctx.beginPath();
      ctx.ellipse(cx, diskY + 6, diskRx, diskRy, 0, 0, Math.PI);
      ctx.lineTo(cx - diskRx, diskY);
      ctx.ellipse(cx, diskY, diskRx, diskRy, 0, Math.PI, 0, true);
      ctx.closePath();
      ctx.fillStyle = diskGrad;
      ctx.fill();

      // Disk top glossy porcelain surface
      const topGrad = ctx.createRadialGradient(
        cx - diskRx * 0.25,
        diskY - diskRy * 0.3,
        4,
        cx,
        diskY,
        diskRx * 1.1
      );
      topGrad.addColorStop(0, "#ffffff");
      topGrad.addColorStop(0.7, "#f5f9fe");
      topGrad.addColorStop(1, "#e3ecf8");
      ctx.beginPath();
      ctx.ellipse(cx, diskY, diskRx, diskRy, 0, 0, Math.PI * 2);
      ctx.fillStyle = topGrad;
      ctx.fill();
      ctx.strokeStyle =
        sim.mode === "crash"
          ? "rgba(239, 68, 68, 0.62)"
          : sim.mode === "verify"
            ? "rgba(16, 185, 129, 0.52)"
            : "rgba(0, 122, 255, 0.34)";
      ctx.lineWidth = 1.5;
      ctx.stroke();

      ctx.font = `500 ${compact ? 8.5 : 9.5}px ${P.fontMono}`;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle =
        sim.mode === "crash"
          ? "#b91c1c"
          : sim.mode === "verify"
            ? "#047857"
            : P.inkSoft;
      ctx.fillText(
        sim.mode === "crash"
          ? "UNFLUSHED WRITE"
          : sim.mode === "shrunk"
            ? "REPLAY · 2 STEPS"
            : sim.mode === "verify"
              ? `${sim.seeds} SEEDS SAFE`
              : "MEMORY DISK",
        cx,
        diskY + 0.5
      );

      // Tiny Dieter Rams LED jewel on front rim of the ceramic disk
      ctx.beginPath();
      ctx.arc(cx, diskY + diskRy + 3, 2.2, 0, Math.PI * 2);
      ctx.fillStyle =
        sim.mode === "crash"
          ? P.coral
          : sim.mode === "verify"
            ? P.emerald
            : P.sapphireBright;
      ctx.fill();
      ctx.restore();

      // Deterministic Event Timeline (24 events → smoothly shrinks to 2 causal steps)
      const tlLeft = compact ? 30 : 88;
      const tlRight = w - tlLeft;
      ctx.save();
      ctx.beginPath();
      ctx.moveTo(tlLeft, timelineY);
      ctx.lineTo(tlRight, timelineY);
      ctx.strokeStyle = "rgba(15, 23, 42, 0.08)";
      ctx.lineWidth = 1.4;
      ctx.stroke();

      const shrinkP = sim.mode === "shrunk" ? E.easeInOutCubic(E.clamp(sim.animT / 0.9, 0, 1)) : 0;

      // Subtle ghost ticks remain where the 22 dissolved noisy events lived
      if (sim.mode === "shrunk") {
        for (let i = 0; i < TOTAL_EVENTS; i++) {
          const u = i / (TOTAL_EVENTS - 1);
          const gx = E.lerp(tlLeft, tlRight, u);
          ctx.beginPath();
          ctx.arc(gx, timelineY, 1.5, 0, Math.PI * 2);
          ctx.fillStyle = "rgba(148, 163, 184, 0.24)";
          ctx.fill();
        }
      }

      for (let i = 0; i < TOTAL_EVENTS; i++) {
        const u = i / (TOTAL_EVENTS - 1);
        const origX = E.lerp(tlLeft, tlRight, u);
        const isCausal = CAUSAL_INDICES.includes(i);

        let x = origX;
        let alpha = 1;
        let r = compact ? 3.2 : 4.1;
        let color = "rgba(148, 163, 184, 0.5)";

        if (sim.mode === "idle") {
          const active = Math.floor((t * 4) % TOTAL_EVENTS) === i;
          color = active ? P.sapphire : "rgba(148, 163, 184, 0.42)";
          if (active) r += 1.6;
        } else if (sim.mode === "crash") {
          const revealed = u <= E.clamp(sim.animT / 0.95, 0, 1);
          alpha = revealed ? 1 : 0.18;
          color = isCausal ? P.coral : "rgba(100, 116, 139, 0.52)";
          if (isCausal && revealed) r += 2;
        } else if (sim.mode === "shrunk") {
          if (isCausal) {
            const targetX = i === CAUSAL_INDICES[0] ? cx - (compact ? 64 : 110) : cx + (compact ? 64 : 110);
            x = E.lerp(origX, targetX, shrinkP);
            r = E.lerp(5.5, 7.5, shrinkP);
            color = P.coral;
          } else {
            alpha = 1 - shrinkP;
            color = "rgba(148, 163, 184, 0.42)";
          }
        } else if (sim.mode === "verify") {
          const sweep = (t * 1.3) % 1;
          color = Math.abs(u - sweep) < 0.14 ? P.emerald : "rgba(16, 185, 129, 0.42)";
          if (Math.abs(u - sweep) < 0.14) r += 1.5;
        }

        if (alpha > 0.02) {
          ctx.save();
          ctx.globalAlpha = alpha;
          ctx.beginPath();
          ctx.arc(x, timelineY, r, 0, Math.PI * 2);
          ctx.fillStyle = color;
          ctx.fill();
          ctx.restore();
        }
      }

      // Labels for the 2 minimal shrunk causal steps
      if (sim.mode === "shrunk" && shrinkP > 0.65) {
        const labAlpha = E.clamp((shrinkP - 0.65) / 0.35, 0, 1);
        ctx.save();
        ctx.globalAlpha = labAlpha;
        E.drawMicroPill(ctx, cx - (compact ? 68 : 118), timelineY + 24, "1 · PARTITION N2 ↔ N3", {
          tone: "coral",
          fontSize: compact ? 8 : 9.5,
        });
        E.drawMicroPill(ctx, cx + (compact ? 68 : 118), timelineY + 24, "2 · DROP FLUSH", {
          tone: "coral",
          fontSize: compact ? 8 : 9.5,
        });
        ctx.restore();
      } else {
        ctx.font = `500 ${compact ? 8.5 : 9.5}px ${P.fontMono}`;
        ctx.fillStyle = P.inkWhisper;
        ctx.textAlign = "center";
        ctx.fillText(
          sim.mode === "verify"
            ? "DETERMINISTIC SEED SWEEP · REPLAYABLE BIT-FOR-BIT"
            : "VIRTUAL TIMELINE · 24 DISCRETE EVENTS",
          cx,
          timelineY + 23
        );
      }
      ctx.restore();
    });
  }

  /* ========================================================================
     6. Stage 05 — 10× Lighter for Agents (Token Stream Ribbon Race)
     ======================================================================== */
  function initTokensDemo() {
    const canvas = document.getElementById("canvas-tokens");
    if (!canvas) return;

    const workloads = [
      {
        name: "STATE MACHINE",
        rows: [
          { lang: "UltraLang", tokens: 118, accent: true },
          { lang: "Go", tokens: 1020, accent: false },
          { lang: "Rust", tokens: 1140, accent: false },
          { lang: "C11", tokens: 1380, accent: false },
        ],
      },
      {
        name: "HTTP/1.1 PARSER",
        rows: [
          { lang: "UltraLang", tokens: 264, accent: true },
          { lang: "Go", tokens: 2180, accent: false },
          { lang: "Rust", tokens: 2490, accent: false },
          { lang: "C11", tokens: 3120, accent: false },
        ],
      },
    ];

    const sim = {
      workloadIdx: 0,
      raceT: 2.2, // Start mid-completed so first paint already communicates the 10× delta
    };

    function updateStatus() {
      const wl = workloads[sim.workloadIdx];
      const ratio = Math.round(wl.rows[3].tokens / wl.rows[0].tokens);
      setStatus("status-tokens", `${wl.name} · ~${ratio}× LIGHTER`, "sapphire");
    }

    function replay() {
      sim.raceT = 0;
      updateStatus();
    }

    function switchWorkload() {
      sim.workloadIdx = (sim.workloadIdx + 1) % workloads.length;
      sim.raceT = 0;
      updateStatus();
    }

    const b1 = document.getElementById("btn-tokens-replay");
    const b2 = document.getElementById("btn-tokens-workload");
    if (b1) b1.addEventListener("click", replay);
    if (b2) b2.addEventListener("click", switchWorkload);

    updateStatus();

    E.createStage(canvas, (ctx, w, h, t, dt) => {
      E.drawPorcelainField(ctx, w, h, t, { rings: false, motes: 8 });

      sim.raceT += dt;
      const wl = workloads[sim.workloadIdx];
      const maxTokens = wl.rows[wl.rows.length - 1].tokens;
      const tokensPerSec = maxTokens / 2.65; // UltraLang finishes in ~0.23s; others stream smoothly to target
      const compact = w < 540;

      const padLeft = compact ? 82 : 122;
      const padRight = compact ? 76 : 128;
      const trackW = Math.max(120, w - padLeft - padRight);
      const topY = compact ? 82 : 94;
      const rowGap = compact ? 52 : 57;

      // Subtle Braun-style vertical scale reference ticks
      const tickCount = compact ? 3 : 4;
      ctx.save();
      for (let i = 1; i <= tickCount; i++) {
        const u = i / tickCount;
        const tx = padLeft + u * trackW;
        ctx.beginPath();
        ctx.moveTo(tx, topY - 26);
        ctx.lineTo(tx, topY + (wl.rows.length - 1) * rowGap + 18);
        ctx.strokeStyle = "rgba(15, 23, 42, 0.04)";
        ctx.lineWidth = 1;
        ctx.stroke();

        ctx.font = `500 9px ${P.fontMono}`;
        ctx.fillStyle = P.inkWhisper;
        ctx.textAlign = "center";
        ctx.fillText(Math.round(maxTokens * u).toLocaleString(), tx, topY - 34);
      }
      ctx.restore();

      wl.rows.forEach((row, idx) => {
        const y = topY + idx * rowGap;
        const currentTokens = Math.min(row.tokens, Math.round(sim.raceT * tokensPerSec));
        const frac = currentTokens / maxTokens;
        const targetFrac = row.tokens / maxTokens;
        const barW = Math.max(8, frac * trackW);
        const targetW = Math.max(8, targetFrac * trackW);
        const done = currentTokens >= row.tokens;

        // Language label on left
        ctx.save();
        ctx.font = `${row.accent ? "600" : "450"} ${compact ? 12 : 13.5}px ${P.fontSans}`;
        ctx.textAlign = "right";
        ctx.textBaseline = "middle";
        ctx.fillStyle = row.accent ? P.ink : P.inkMuted;
        ctx.fillText(row.lang, padLeft - 16, y);

        // Gossamer background track + subtle target-extent ghost bar
        const trackH = row.accent ? 12 : 8;
        E.roundedRectPath(ctx, padLeft, y - trackH / 2, trackW, trackH, trackH / 2);
        ctx.fillStyle = "rgba(15, 23, 42, 0.032)";
        ctx.fill();

        E.roundedRectPath(ctx, padLeft, y - trackH / 2, targetW, trackH, trackH / 2);
        ctx.fillStyle = row.accent ? "rgba(0, 122, 255, 0.09)" : "rgba(148, 163, 184, 0.13)";
        ctx.fill();

        // Luminous streaming ribbon
        E.roundedRectPath(ctx, padLeft, y - trackH / 2, barW, trackH, trackH / 2);
        if (row.accent) {
          const g = ctx.createLinearGradient(padLeft, y, padLeft + barW, y);
          g.addColorStop(0, "#007aff");
          g.addColorStop(1, "#38bdf8");
          ctx.fillStyle = g;
          ctx.shadowColor = "rgba(0, 122, 255, 0.35)";
          ctx.shadowBlur = 12;
        } else {
          const g = ctx.createLinearGradient(padLeft, y, padLeft + barW, y);
          g.addColorStop(0, "rgba(148, 163, 184, 0.46)");
          g.addColorStop(1, "rgba(100, 116, 139, 0.62)");
          ctx.fillStyle = g;
        }
        ctx.fill();
        ctx.shadowColor = "transparent";

        // Leading pearl tip while streaming
        const headX = padLeft + barW;
        if (!done) {
          ctx.beginPath();
          ctx.arc(headX, y, row.accent ? 6.5 : 4.5, 0, Math.PI * 2);
          ctx.fillStyle = "#ffffff";
          ctx.shadowColor = row.accent ? P.sapphireBright : "rgba(100, 116, 139, 0.45)";
          ctx.shadowBlur = 10;
          ctx.fill();
          ctx.shadowColor = "transparent";
          ctx.strokeStyle = row.accent ? P.sapphire : "rgba(100, 116, 139, 0.5)";
          ctx.lineWidth = 1.4;
          ctx.stroke();
        } else if (row.accent) {
          // Serene emerald check halo + compact callout once UltraLang finishes
          ctx.beginPath();
          ctx.arc(headX, y, 6.2, 0, Math.PI * 2);
          ctx.fillStyle = P.emerald;
          ctx.shadowColor = "rgba(16, 185, 129, 0.5)";
          ctx.shadowBlur = 12;
          ctx.fill();
          ctx.shadowColor = "transparent";

          const pillX = headX + (compact ? 64 : 84);
          if (pillX < w - padRight - 10) {
            E.drawMicroPill(ctx, pillX, y, "DONE · VERIFIED", {
              tone: "emerald",
              fontSize: compact ? 8.5 : 9.5,
              padX: 8,
              padY: 4,
            });
          }
        }

        // Token counter on right
        ctx.font = `500 ${compact ? 10 : 11.5}px ${P.fontMono}`;
        ctx.textAlign = "left";
        ctx.fillStyle = row.accent ? P.sapphire : P.inkMuted;
        const mult = (row.tokens / wl.rows[0].tokens).toFixed(1);
        const suffix = !compact && done ? ` (${row.accent ? "1×" : mult + "×"})` : "";
        ctx.fillText(
          `${currentTokens.toLocaleString()} tok${suffix}`,
          padLeft + trackW + 14,
          y
        );
        ctx.restore();
      });

      const ratio = (wl.rows[3].tokens / wl.rows[0].tokens).toFixed(1);
      E.drawMicroPill(
        ctx,
        w * 0.5,
        h - 24,
        `${wl.rows[0].tokens} TOKENS VS ${wl.rows[3].tokens.toLocaleString()} IN C11 · ${ratio}× SMALLER CONTEXT`,
        { tone: "sapphire", fontSize: compact ? 8.5 : 10 }
      );
    });
  }

  /* ========================================================================
     Boot
     ======================================================================== */
  document.addEventListener("DOMContentLoaded", () => {
    initInstallCapsule();
    initHero();
    initSpockDemo();
    initLivingDemo();
    initQuineDemo();
    initDstDemo();
    initTokensDemo();
  });
})();
