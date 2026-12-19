/* ==========================================================================
   ULTRALANG — 6 Interactive HTML5 Canvas 2D Simulations (60fps)
   Apple Liquid Glass Edition · Luminous Caustics + 5 Spatial Glass Stages
   ========================================================================== */

(function () {
  "use strict";

  const U = window.UltraCanvas;
  if (!U) return;

  const {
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
  } = U;

  function setEl(id, text, tone) {
    const el = document.getElementById(id);
    if (!el) return;
    if (text != null) el.textContent = text;
    if (tone !== undefined) {
      el.classList.remove("emerald", "crimson", "amber", "cyan");
      if (tone) el.classList.add(tone);
    }
  }

  function setBadge(id, text, tone) {
    const el = document.getElementById(id);
    if (!el) return;
    el.textContent = text;
    if (tone) el.setAttribute("data-tone", tone);
  }

  function setActiveButton(groupSelector, activeId) {
    document.querySelectorAll(groupSelector).forEach((btn) => {
      btn.classList.toggle("is-active", btn.id === activeId);
    });
  }

  /* ========================================================================
     UI Polish: Liquid Glass Cursor Specular Sheen + Apple Scroll Reveal
     ======================================================================== */
  function initGlassEffects() {
    document.querySelectorAll(".glass-surface").forEach((el) => {
      el.addEventListener("pointermove", (e) => {
        const r = el.getBoundingClientRect();
        el.style.setProperty("--mx", (e.clientX - r.left).toFixed(1) + "px");
        el.style.setProperty("--my", (e.clientY - r.top).toFixed(1) + "px");
      });
    });

    const reveals = document.querySelectorAll(".reveal");
    if (typeof IntersectionObserver !== "undefined" && reveals.length) {
      const io = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (entry.isIntersecting) {
              entry.target.classList.add("is-visible");
              io.unobserve(entry.target);
            }
          }
        },
        { threshold: 0.08, rootMargin: "0px 0px -40px 0px" }
      );
      reveals.forEach((el) => io.observe(el));
    } else {
      reveals.forEach((el) => el.classList.add("is-visible"));
    }
  }

  /* ========================================================================
     0. HERO CANVAS — Apple Liquid Glass Caustics, Floating Lenses & Silk Lattice
     ======================================================================== */
  function initHeroCanvas() {
    const canvas = document.getElementById("hero-canvas");
    if (!canvas) return;

    const rng = seededRand(26065);
    const blobs = [];
    const nodes = [];
    const edges = [];
    const packets = [];
    const ripples = [];

    function buildScene(w, h) {
      blobs.length = 0;
      nodes.length = 0;
      edges.length = 0;
      packets.length = 0;

      // Subtle dark-obsidian optical blooms
      const palette = [COLORS.emerald, COLORS.cyan, "#38bdf8", COLORS.amber, "#10b981"];
      for (let i = 0; i < 6; i++) {
        blobs.push({
          bx: (0.12 + rng() * 0.76) * w,
          by: (0.12 + rng() * 0.72) * h,
          r: Math.min(w, h) * (0.24 + rng() * 0.18),
          phase: rng() * Math.PI * 2,
          speed: 0.22 + rng() * 0.25,
          color: palette[i % palette.length],
        });
      }

      // Floating obsidian computational constellation nodes
      const count = 46;
      for (let i = 0; i < count; i++) {
        const x = (0.04 + rng() * 0.92) * w;
        const y = (0.08 + rng() * 0.8) * h;
        const isLens = i % 7 === 0;
        nodes.push({
          bx: x,
          by: y,
          x,
          y,
          phase: rng() * Math.PI * 2,
          speed: 0.32 + rng() * 0.45,
          amp: 8 + rng() * 14,
          r: isLens ? 10 + rng() * 10 : 2.2 + rng() * 1.8,
          isLens,
          color: i % 5 === 0 ? COLORS.amber : i % 2 === 0 ? COLORS.emerald : COLORS.cyan,
          glow: 0,
        });
      }

      const maxDist = Math.min(w, h) * 0.26 + 50;
      for (let i = 0; i < nodes.length; i++) {
        let deg = 0;
        for (let j = i + 1; j < nodes.length; j++) {
          const d = Math.hypot(nodes[i].bx - nodes[j].bx, nodes[i].by - nodes[j].by);
          if (d < maxDist && deg < 3) {
            edges.push({ a: i, b: j });
            deg++;
          }
        }
      }

      for (let i = 0; i < Math.min(24, edges.length); i++) {
        packets.push({
          edgeIdx: Math.floor(rng() * edges.length),
          t: rng(),
          dir: rng() > 0.5 ? 1 : -1,
          speed: 0.2 + rng() * 0.36,
          color: i % 5 === 0 ? COLORS.amber : i % 2 === 0 ? COLORS.emerald : COLORS.cyan,
        });
      }
    }

    new CanvasStage(canvas, {
      onResize(w, h) {
        buildScene(w, h);
      },
      onClick(x, y) {
        ripples.push({ x, y, r: 10, maxR: 320, alpha: 0.55 });
      },
      update(dt, time, stage) {
        const { pointer } = stage;
        for (const n of nodes) {
          const tx = n.bx + Math.cos(time * n.speed + n.phase) * n.amp;
          const ty = n.by + Math.sin(time * n.speed * 0.8 + n.phase) * n.amp;
          let ox = 0;
          let oy = 0;
          if (pointer.inside) {
            const dx = n.x - pointer.x;
            const dy = n.y - pointer.y;
            const d = Math.hypot(dx, dy);
            if (d < 200 && d > 1) {
              const f = (1 - d / 200) * (n.isLens ? 34 : 22);
              ox = (dx / d) * f;
              oy = (dy / d) * f;
              n.glow = Math.min(1, n.glow + dt * 4);
            } else {
              n.glow = Math.max(0, n.glow - dt * 2);
            }
          } else {
            n.glow = Math.max(0, n.glow - dt * 1.5);
          }
          n.x = lerp(n.x, tx + ox, clamp(dt * 4, 0, 1));
          n.y = lerp(n.y, ty + oy, clamp(dt * 4, 0, 1));
        }

        for (const p of packets) {
          p.t += dt * p.speed * p.dir;
          if (p.t > 1 || p.t < 0) {
            p.t = p.t > 1 ? 0 : 1;
            if (edges.length) p.edgeIdx = Math.floor(Math.random() * edges.length);
          }
        }

        for (let i = ripples.length - 1; i >= 0; i--) {
          const rp = ripples[i];
          rp.r += dt * 190;
          rp.alpha = Math.max(0, 0.5 * (1 - rp.r / rp.maxR));
          if (rp.r >= rp.maxR) ripples.splice(i, 1);
        }
      },
      render(ctx, w, h, time, stage) {
        // Deep obsidian instrument studio base
        const base = ctx.createLinearGradient(0, 0, w, h);
        base.addColorStop(0, "#05070a");
        base.addColorStop(0.5, "#070b11");
        base.addColorStop(1, "#05070a");
        ctx.fillStyle = base;
        ctx.fillRect(0, 0, w, h);

        drawGrid(ctx, w, h, 44, { alpha: 0.045, crosshairs: true });

        // Flowing obsidian optical blooms
        for (const b of blobs) {
          const x = b.bx + Math.cos(time * b.speed + b.phase) * 75;
          const y = b.by + Math.sin(time * b.speed * 0.85 + b.phase) * 55;
          const g = ctx.createRadialGradient(x, y, 10, x, y, b.r);
          g.addColorStop(0, hexAlpha(b.color, 0.12));
          g.addColorStop(0.55, hexAlpha(b.color, 0.04));
          g.addColorStop(1, hexAlpha(b.color, 0));
          ctx.fillStyle = g;
          ctx.beginPath();
          ctx.arc(x, y, b.r, 0, Math.PI * 2);
          ctx.fill();
        }

        // Subtle radar concentric rings in upper-right instrument quadrant
        const rx = w * 0.76;
        const ry = h * 0.42;
        const rad = Math.min(w, h) * 0.4;
        ctx.save();
        ctx.strokeStyle = "rgba(34, 211, 238, 0.07)";
        ctx.lineWidth = 1;
        for (let k = 1; k <= 3; k++) {
          ctx.beginPath();
          ctx.arc(rx, ry, (rad * k) / 3, 0, Math.PI * 2);
          ctx.stroke();
        }
        const sweep = time * 0.32;
        ctx.strokeStyle = "rgba(16, 232, 144, 0.16)";
        ctx.beginPath();
        ctx.moveTo(rx, ry);
        ctx.lineTo(rx + Math.cos(sweep) * rad, ry + Math.sin(sweep) * rad);
        ctx.stroke();
        ctx.restore();

        // Flowing signal wave ribbons
        ctx.save();
        for (let k = 0; k < 3; k++) {
          ctx.beginPath();
          const yBase = h * (0.28 + k * 0.22);
          for (let x = 0; x <= w; x += 28) {
            const y =
              yBase +
              Math.sin(x * 0.0032 + time * (0.55 + k * 0.12) + k * 1.4) * (32 + k * 10) +
              Math.cos(x * 0.006 - time * 0.4) * 12;
            if (x === 0) ctx.moveTo(x, y);
            else ctx.lineTo(x, y);
          }
          ctx.strokeStyle = k === 1 ? "rgba(16, 232, 144, 0.14)" : "rgba(34, 211, 238, 0.11)";
          ctx.lineWidth = 1.4;
          ctx.stroke();
        }
        ctx.restore();

        // Obsidian lattice wires
        ctx.save();
        ctx.lineWidth = 1;
        for (const e of edges) {
          const a = nodes[e.a];
          const b = nodes[e.b];
          const hl = Math.max(a.glow, b.glow);
          ctx.strokeStyle =
            hl > 0.05
              ? hexAlpha(COLORS.cyan, 0.2 + hl * 0.36)
              : "rgba(116, 154, 196, 0.16)";
          ctx.beginPath();
          ctx.moveTo(a.x, a.y);
          ctx.lineTo(b.x, b.y);
          ctx.stroke();
        }
        ctx.restore();

        // Click ripples (verification wavefront rings)
        for (const rp of ripples) {
          ctx.save();
          ctx.strokeStyle = hexAlpha(COLORS.emerald, rp.alpha * 1.1);
          ctx.lineWidth = 1.6;
          ctx.beginPath();
          ctx.arc(rp.x, rp.y, rp.r, 0, Math.PI * 2);
          ctx.stroke();
          ctx.restore();
        }

        // Luminous binary packets gliding across lattice
        for (const p of packets) {
          const e = edges[p.edgeIdx];
          if (!e) continue;
          const a = nodes[e.a];
          const b = nodes[e.b];
          const px = lerp(a.x, b.x, p.t);
          const py = lerp(a.y, b.y, p.t);
          drawGlowDot(ctx, px, py, 2.2, p.color, 0.92);
        }

        // Smoked Obsidian Glass Lens Orbs + Lattice Nodes
        for (const n of nodes) {
          if (n.isLens) {
            drawGlassOrb(ctx, n.x, n.y, n.r, n.color, { glow: 0.38 + n.glow * 0.45 });
          } else if (n.glow > 0.15) {
            drawGlowDot(ctx, n.x, n.y, n.r, n.color, 0.9);
          } else {
            ctx.fillStyle = hexAlpha(n.color, 0.55);
            ctx.beginPath();
            ctx.arc(n.x, n.y, n.r, 0, Math.PI * 2);
            ctx.fill();
          }
        }

        // Subtle cursor instrument reticle
        if (stage.pointer.inside) {
          const { x, y } = stage.pointer;
          const cg = ctx.createRadialGradient(x, y, 2, x, y, 100);
          cg.addColorStop(0, "rgba(34, 211, 238, 0.16)");
          cg.addColorStop(1, "rgba(34, 211, 238, 0)");
          ctx.fillStyle = cg;
          ctx.beginPath();
          ctx.arc(x, y, 100, 0, Math.PI * 2);
          ctx.fill();

          ctx.save();
          ctx.strokeStyle = hexAlpha(COLORS.cyan, 0.34);
          ctx.lineWidth = 1;
          ctx.beginPath();
          ctx.arc(x, y, 20, 0, Math.PI * 2);
          ctx.stroke();
          ctx.restore();
        }

        // Corner obsidian coordinate readout
        ctx.save();
        ctx.font = "600 10px " + MONO;
        ctx.fillStyle = "rgba(148, 168, 194, 0.38)";
        ctx.textAlign = "right";
        ctx.fillText("SUBSTRATE.LATTICE // 60FPS · COI-SLICED · BLAKE3:696e9410", w - 20, 86);
        ctx.restore();
      },
    });
  }

  /* ========================================================================
     1. STAGE #1 — SPOCK MODE: PROOF BEFORE EXECUTION (Liquid Glass BFS)
     ======================================================================== */
  function initSpockStage() {
    const canvas = document.getElementById("canvas-spock");
    if (!canvas) return;

    const NODES = [
      { id: "INIT", label: "INIT", nx: 0.08, ny: 0.50, vec: "conn=0 · tls=0 · auth=0 · sec=0" },
      { id: "CONNECT", label: "CONNECT", nx: 0.24, ny: 0.33, vec: "conn=1 · tls=0 · auth=0 · sec=0" },
      { id: "RATE_LIM", label: "RATE_CHECK", nx: 0.24, ny: 0.73, vec: "conn=1 · rate=ok · auth=0" },
      { id: "TLS_OK", label: "TLS_HANDSHAKE", nx: 0.44, ny: 0.19, vec: "conn=1 · tls=1 · auth=0" },
      { id: "SKIP_AUTH", label: "SKIP_AUTH", nx: 0.45, ny: 0.50, vec: "conn=1 · auth=0  [AGENT BUG]", bugOnly: true },
      { id: "CHALLENGE", label: "CHALLENGE", nx: 0.44, ny: 0.79, vec: "conn=1 · tls=1 · nonce=1" },
      { id: "AUTH_OK", label: "AUTH_OK", nx: 0.65, ny: 0.23, vec: "conn=1 · tls=1 · auth=1" },
      { id: "READ_PUB", label: "READ_PUBLIC", nx: 0.65, ny: 0.77, vec: "conn=1 · auth=0 · pub=1" },
      { id: "ACCESS_SECRET", label: "ACCESS_SECRET", nx: 0.68, ny: 0.50, vec: "auth=? · secret_read=1" },
      { id: "SESSION_LIVE", label: "SESSION_LIVE", nx: 0.88, ny: 0.21, vec: "tls=1 · auth=1 · live=1" },
      { id: "AUDIT_LOG", label: "AUDIT_LOG", nx: 0.88, ny: 0.50, vec: "auth=1 · sec=1 · audited=1" },
      { id: "REVOKED", label: "REVOKED", nx: 0.88, ny: 0.79, vec: "conn=0 · auth=0 · revoked=1" },
    ];

    const BASE_EDGES = [
      ["INIT", "CONNECT"],
      ["INIT", "RATE_LIM"],
      ["CONNECT", "TLS_OK"],
      ["RATE_LIM", "CHALLENGE"],
      ["TLS_OK", "AUTH_OK"],
      ["CHALLENGE", "AUTH_OK"],
      ["CHALLENGE", "READ_PUB"],
      ["AUTH_OK", "SESSION_LIVE"],
      ["AUTH_OK", "ACCESS_SECRET"],
      ["ACCESS_SECRET", "AUDIT_LOG"],
      ["SESSION_LIVE", "AUDIT_LOG"],
      ["READ_PUB", "REVOKED"],
      ["SESSION_LIVE", "REVOKED"],
    ];

    const BUG_EDGES = [
      ["CONNECT", "SKIP_AUTH"],
      ["SKIP_AUTH", "ACCESS_SECRET"],
    ];

    const COUNTEREXAMPLE = ["INIT", "CONNECT", "SKIP_AUTH", "ACCESS_SECRET"];

    const nodeMap = Object.create(null);
    NODES.forEach((n, idx) => {
      n.idx = idx;
      nodeMap[n.id] = n;
    });

    const state = {
      buggy: true,
      bfsTime: 0,
      maxDepth: 4,
      depths: Object.create(null),
      finished: false,
      violated: false,
      hoveredId: null,
      waveRings: [],
    };

    function computeBfs(buggy) {
      const adj = Object.create(null);
      NODES.forEach((n) => (adj[n.id] = []));
      const edges = buggy ? BASE_EDGES.concat(BUG_EDGES) : BASE_EDGES;
      edges.forEach(([a, b]) => adj[a].push(b));

      const depths = Object.create(null);
      const q = ["INIT"];
      depths["INIT"] = 0;
      let maxD = 0;
      while (q.length) {
        const cur = q.shift();
        const d = depths[cur];
        maxD = Math.max(maxD, d);
        for (const nxt of adj[cur]) {
          if (depths[nxt] == null) {
            depths[nxt] = d + 1;
            q.push(nxt);
          }
        }
      }
      return { depths, maxD, edges };
    }

    let currentEdges = BASE_EDGES.concat(BUG_EDGES);

    function startScan(buggy) {
      state.buggy = buggy;
      state.bfsTime = 0;
      state.finished = false;
      state.violated = false;
      state.waveRings = [{ r: 12, maxR: 920, alpha: 0.65 }];

      const res = computeBfs(buggy);
      state.depths = res.depths;
      state.maxDepth = res.maxD;
      currentEdges = res.edges;

      setActiveButton("#stage-spock .deck-controls .btn", buggy ? "btn-spock-bug" : "btn-spock-fix");
      setBadge("badge-spock", "Exploring state space…", "cyan");
      setEl("tel-spock-status", "BFS wavefront active", "cyan");
      setEl("tel-spock-states", "1 / 12", "");
      setEl("tel-spock-exhaustive", "scanning…", "");
      setEl("tel-spock-gate", "Checking invariants", "amber");
    }

    document.getElementById("btn-spock-bug")?.addEventListener("click", () => startScan(true));
    document.getElementById("btn-spock-fix")?.addEventListener("click", () => startScan(false));
    document.getElementById("btn-spock-replay")?.addEventListener("click", () => startScan(state.buggy));

    startScan(true);

    const STEP_DUR = 0.52;

    new CanvasStage(canvas, {
      update(dt, time, stage) {
        state.bfsTime += dt;
        const activeLayer = state.bfsTime / STEP_DUR;

        if (!state.finished && Math.floor(activeLayer) > state.waveRings.length - 1 && activeLayer <= state.maxDepth + 0.5) {
          state.waveRings.push({ r: 14, maxR: Math.max(stage.width, stage.height) * 1.1, alpha: 0.58 });
        }

        for (let i = state.waveRings.length - 1; i >= 0; i--) {
          const wr = state.waveRings[i];
          wr.r += dt * 360;
          wr.alpha = Math.max(0, 0.52 * (1 - wr.r / wr.maxR));
          if (wr.r >= wr.maxR) state.waveRings.splice(i, 1);
        }

        let reached = 0;
        let totalReachable = 0;
        for (const n of NODES) {
          const d = state.depths[n.id];
          if (d != null) {
            totalReachable++;
            if (activeLayer >= d) reached++;
          }
        }

        if (state.buggy) {
          if (!state.violated && activeLayer >= 3.05) {
            state.violated = true;
            state.finished = true;
            setBadge("badge-spock", "Deploy Blocked · Invariant Violated", "crimson");
            setEl("tel-spock-status", "Counterexample found (d=3)", "crimson");
            setEl("tel-spock-states", reached + " explored (halted)", "crimson");
            setEl("tel-spock-exhaustive", "unauth_no_secret FAIL", "crimson");
            setEl("tel-spock-gate", "Blocked · 0 lines executed", "crimson");
          } else if (!state.violated) {
            setEl("tel-spock-states", reached + " / " + totalReachable, "cyan");
          }
        } else {
          if (!state.finished && activeLayer >= state.maxDepth + 0.65) {
            state.finished = true;
            setBadge("badge-spock", "Exhaustive: True · Deploy Unlocked", "emerald");
            setEl("tel-spock-status", "All states proved safe", "emerald");
            setEl("tel-spock-states", totalReachable + " / " + totalReachable + " reachable", "emerald");
            setEl("tel-spock-exhaustive", "exhaustive: true (0 violations)", "emerald");
            setEl("tel-spock-gate", "Verified · Live deploy ready", "emerald");
          } else if (!state.finished) {
            setEl("tel-spock-states", reached + " / " + totalReachable, "cyan");
          }
        }

        state.hoveredId = null;
        if (stage.pointer.inside) {
          for (const n of NODES) {
            if (!state.buggy && n.bugOnly) continue;
            const px = clamp(n.nx * stage.width, 58, stage.width - 58);
            const py = 58 + n.ny * (stage.height - 146);
            if (Math.hypot(stage.pointer.x - px, stage.pointer.y - py) < 30) {
              state.hoveredId = n.id;
              break;
            }
          }
        }
      },
      render(ctx, w, h, time) {
        drawSpatialBackdrop(
          ctx,
          w,
          h,
          time,
          state.violated ? COLORS.crimson : COLORS.cyan,
          !state.buggy && state.finished ? COLORS.emerald : COLORS.blue
        );
        drawGrid(ctx, w, h, 38, { alpha: 0.08 });

        const posOf = (n) => ({
          x: clamp(n.nx * w, 58, w - 58),
          y: 58 + n.ny * (h - 146),
        });

        const activeLayer = state.bfsTime / STEP_DUR;
        const initPos = posOf(nodeMap["INIT"]);

        // Wavefront light rings
        for (const wr of state.waveRings) {
          ctx.save();
          ctx.strokeStyle = hexAlpha(state.violated ? COLORS.crimson : state.finished ? COLORS.emerald : COLORS.cyan, wr.alpha * 0.65);
          ctx.lineWidth = 1.6;
          ctx.beginPath();
          ctx.arc(initPos.x, initPos.y, wr.r, 0, Math.PI * 2);
          ctx.stroke();
          ctx.restore();
        }

        // Curved optical transition ribbons
        for (const [aid, bid] of currentEdges) {
          const pa = posOf(nodeMap[aid]);
          const pb = posOf(nodeMap[bid]);
          const da = state.depths[aid];
          const db = state.depths[bid];
          const isBugPath =
            state.buggy &&
            COUNTEREXAMPLE.includes(aid) &&
            COUNTEREXAMPLE.includes(bid) &&
            COUNTEREXAMPLE.indexOf(bid) === COUNTEREXAMPLE.indexOf(aid) + 1;

          const edgeProgress = da != null ? clamp(activeLayer - da, 0, 1) : 0;

          ctx.save();
          ctx.strokeStyle = "rgba(180, 206, 240, 0.16)";
          ctx.lineWidth = 1.4;
          ctx.beginPath();
          ctx.moveTo(pa.x, pa.y);
          ctx.lineTo(pb.x, pb.y);
          ctx.stroke();

          if (state.violated && isBugPath) {
            ctx.strokeStyle = hexAlpha(COLORS.crimson, 0.34);
            ctx.lineWidth = 9;
            ctx.lineCap = "round";
            ctx.beginPath();
            ctx.moveTo(pa.x, pa.y);
            ctx.lineTo(pb.x, pb.y);
            ctx.stroke();

            ctx.strokeStyle = COLORS.crimson;
            ctx.lineWidth = 2.4;
            ctx.setLineDash([8, 6]);
            ctx.lineDashOffset = -time * 52;
            ctx.beginPath();
            ctx.moveTo(pa.x, pa.y);
            ctx.lineTo(pb.x, pb.y);
            ctx.stroke();
            ctx.setLineDash([]);
          } else if (edgeProgress > 0 && (!state.violated || (db != null && db <= 3))) {
            const col = !state.buggy && state.finished ? COLORS.emerald : COLORS.cyan;
            ctx.strokeStyle = hexAlpha(col, 0.72);
            ctx.lineWidth = 2;
            ctx.beginPath();
            ctx.moveTo(pa.x, pa.y);
            ctx.lineTo(lerp(pa.x, pb.x, edgeProgress), lerp(pa.y, pb.y, edgeProgress));
            ctx.stroke();

            if (edgeProgress > 0.05 && edgeProgress < 0.98) {
              drawGlowDot(ctx, lerp(pa.x, pb.x, edgeProgress), lerp(pa.y, pb.y, edgeProgress), 3.4, col, 1);
            }
          }
          ctx.restore();
        }

        // Glossy Liquid Glass State Orbs
        for (const n of NODES) {
          if (!state.buggy && n.bugOnly) continue;
          const p = posOf(n);
          const d = state.depths[n.id];
          const visited = d != null && activeLayer >= d;
          const isOnCe = state.violated && COUNTEREXAMPLE.includes(n.id);
          const isViolationNode = state.violated && n.id === "ACCESS_SECRET";
          const hovered = state.hoveredId === n.id;

          let color = "#5f7391";
          let labelCol = COLORS.textDim;
          let glow = 0;

          if (isViolationNode) {
            color = COLORS.crimson;
            labelCol = "#ffa1b2";
            glow = 0.85;
          } else if (isOnCe) {
            color = COLORS.crimson;
            labelCol = "#ffb3c1";
            glow = 0.55;
          } else if (!state.buggy && state.finished && visited) {
            color = COLORS.emerald;
            labelCol = "#c7fce6";
            glow = 0.55;
          } else if (visited) {
            color = COLORS.cyan;
            labelCol = COLORS.text;
            glow = 0.45;
          }

          if (isViolationNode) {
            const pulse = (Math.sin(time * 6.5) + 1) * 0.5;
            ctx.save();
            ctx.strokeStyle = hexAlpha(COLORS.crimson, 0.24 + pulse * 0.55);
            ctx.lineWidth = 2.2;
            ctx.beginPath();
            ctx.arc(p.x, p.y, 26 + pulse * 10, 0, Math.PI * 2);
            ctx.stroke();
            ctx.restore();
          }

          const radius = hovered ? 19 : 16;
          drawGlassOrb(ctx, p.x, p.y, radius, color, {
            glow: hovered ? Math.max(0.7, glow) : glow,
            lineWidth: isOnCe || hovered ? 2.2 : 1.5,
          });

          if (visited && d != null) {
            ctx.save();
            ctx.font = "600 9.5px " + MONO;
            ctx.fillStyle = hexAlpha(color, 0.95);
            ctx.textAlign = "left";
            ctx.fillText("d" + d, p.x + 19, p.y - 11);
            ctx.restore();
          }

          ctx.save();
          ctx.font = "600 10.5px " + MONO;
          ctx.fillStyle = labelCol;
          ctx.textAlign = "center";
          ctx.fillText(n.label, p.x, p.y + 32);
          ctx.restore();
        }

        // Top-left Liquid Glass Invariant Pill
        drawBadge(
          ctx,
          "LAW:  secret_read == 1  ⇒  auth == 1",
          18,
          28,
          state.violated ? COLORS.crimson : COLORS.emerald,
          "left"
        );

        // Bottom Frosted Glass Verdict Dock
        const boxH = 58;
        const boxY = h - boxH - 14;
        const boxW = w - 32;
        if (state.violated) {
          drawHudBox(ctx, 16, boxY, boxW, boxH, {
            bg: "rgba(42, 12, 22, 0.78)",
            border: hexAlpha(COLORS.crimson, 0.62),
            accent: COLORS.crimson,
            radius: 16,
          });
          ctx.save();
          ctx.font = "700 11px " + SANS;
          ctx.fillStyle = "#ff859d";
          ctx.textAlign = "left";
          ctx.fillText("SHORTEST COUNTEREXAMPLE  ·  DEPLOY BLOCKED BEFORE EXECUTION", 32, boxY + 21);
          ctx.font = "600 12px " + MONO;
          ctx.fillStyle = "#ffe2e8";
          ctx.fillText("INIT  →  CONNECT  →  SKIP_AUTH  →  ACCESS_SECRET   [auth=0, secret_read=1]", 32, boxY + 42);
          ctx.restore();
        } else if (state.finished) {
          drawHudBox(ctx, 16, boxY, boxW, boxH, {
            bg: "rgba(8, 34, 26, 0.78)",
            border: hexAlpha(COLORS.emerald, 0.58),
            accent: COLORS.emerald,
            radius: 16,
          });
          ctx.save();
          ctx.font = "700 11px " + SANS;
          ctx.fillStyle = COLORS.emerald;
          ctx.textAlign = "left";
          ctx.fillText("EXHAUSTIVE PROOF COMPLETE  ·  0 VIOLATIONS ACROSS ALL REACHABLE STATES", 32, boxY + 21);
          ctx.font = "500 12.5px " + SANS;
          ctx.fillStyle = "#d9fdf0";
          ctx.fillText("Every reachable protocol transition is mathematically verified. Live deployment unlocked.", 32, boxY + 42);
          ctx.restore();
        } else {
          drawHudBox(ctx, 16, boxY, boxW, boxH, {
            border: hexAlpha(COLORS.cyan, 0.4),
            accent: COLORS.cyan,
            radius: 16,
          });
          ctx.save();
          ctx.font = "600 11.5px " + SANS;
          ctx.fillStyle = COLORS.cyan;
          ctx.textAlign = "left";
          ctx.fillText("Spock Mode · Exploring reachable state space (BFS layer " + Math.min(state.maxDepth, Math.floor(activeLayer)) + ")", 32, boxY + 22);
          ctx.font = "400 12px " + SANS;
          ctx.fillStyle = COLORS.textDim;
          ctx.fillText("Hover any state sphere to inspect its live state vector.", 32, boxY + 42);
          ctx.restore();
        }

        // Hover state vector glass tooltip
        if (state.hoveredId) {
          const hn = nodeMap[state.hoveredId];
          const hp = posOf(hn);
          const tip = hn.id + "   { " + hn.vec + " }";
          ctx.save();
          ctx.font = "600 11px " + MONO;
          const tw = ctx.measureText(tip).width + 24;
          const tx = clamp(hp.x - tw / 2, 16, w - tw - 16);
          const ty = hp.y < 115 ? hp.y + 44 : hp.y - 50;
          drawHudBox(ctx, tx, ty, tw, 30, {
            bg: "rgba(9, 15, 28, 0.92)",
            border: hexAlpha(COLORS.cyan, 0.72),
            accent: COLORS.cyan,
            radius: 15,
          });
          ctx.fillStyle = COLORS.white;
          ctx.textAlign = "left";
          ctx.textBaseline = "middle";
          ctx.fillText(tip, tx + 12, ty + 15);
          ctx.restore();
        }
      },
    });
  }

  /* ========================================================================
     2. STAGE #2 — LIVING IMAGE: SAFE LIVE EVOLUTION (Liquid Glass Core)
     ======================================================================== */
  function initLivingStage() {
    const canvas = document.getElementById("canvas-living");
    if (!canvas) return;

    const HASHES = [
      "696e9410f5cf",
      "a8e8e3a74d41",
      "e88469eec7bd",
      "3a5a8fb32ce8",
      "25e23a4d086c",
      "b15f917e7bd1",
      "dda213bdc4c6",
    ];

    const state = {
      epoch: 0,
      maxEpoch: 0,
      connections: 42,
      packetsServed: 1420,
      dropped: 0,
      shieldFlash: 0,
      shieldTone: COLORS.cyan,
      coreMorph: 0,
      shockwaves: [],
      packets: [],
      patch: null,
      shards: [],
      floatingMsgs: [],
    };

    for (let i = 0; i < 24; i++) {
      state.packets.push({
        t: i / 24,
        lane: (i % 5) - 2,
        speed: 0.24 + (i % 4) * 0.04,
      });
    }

    function updateTelemetry(shieldText, shieldTone) {
      setEl("tel-live-epoch", "epoch: " + state.epoch, "amber");
      setEl("tel-live-conn", state.connections + " active", "emerald");
      setEl("tel-live-dropped", state.dropped + " dropped", "emerald");
      setEl("tel-live-uptime", "100.00% (no restart)", "emerald");
      if (shieldText) setEl("tel-live-shield", shieldText, shieldTone || "cyan");
    }

    function launchPatch(valid) {
      if (state.patch) return;
      state.patch = { valid, t: 0 };
      setBadge("badge-living", "Incoming agent patch · Verifying COI…", "amber");
      updateTelemetry("Verifying patch…", "amber");
    }

    function doRollback() {
      if (state.epoch <= 0) {
        state.floatingMsgs.push({ text: "Already at Epoch 0", x: 0.5, y: 0.22, life: 1.5, color: COLORS.cyan });
        return;
      }
      state.epoch -= 1;
      state.shockwaves.push({ r: 124, targetR: 12, reverse: true, alpha: 0.95, color: COLORS.cyan });
      state.floatingMsgs.push({
        text: "O(1) Instant Rollback → Epoch " + state.epoch + " (0.02 ms)",
        x: 0.5,
        y: 0.2,
        life: 2.3,
        color: COLORS.cyan,
      });
      setBadge("badge-living", "Rolled back to Epoch " + state.epoch + " · 0 dropped", "cyan");
      updateTelemetry("O(1) snap-back OK", "cyan");
    }

    document.getElementById("btn-live-valid")?.addEventListener("click", () => launchPatch(true));
    document.getElementById("btn-live-buggy")?.addEventListener("click", () => launchPatch(false));
    document.getElementById("btn-live-rollback")?.addEventListener("click", () => doRollback());

    updateTelemetry("Armed · COI active", "emerald");

    new CanvasStage(canvas, {
      update(dt, time, stage) {
        const cx = stage.width * 0.5;
        const cy = stage.height * 0.45;

        state.connections = 42 + Math.round(Math.sin(time * 0.9) * 3 + Math.cos(time * 0.4) * 2);
        state.shieldFlash = Math.max(0, state.shieldFlash - dt * 1.8);
        state.coreMorph = lerp(state.coreMorph, state.epoch, clamp(dt * 4, 0, 1));

        for (const p of state.packets) {
          p.t += dt * p.speed;
          if (p.t >= 1) {
            p.t -= 1;
            state.packetsServed++;
          }
        }

        if (state.patch) {
          state.patch.t += dt * 1.35;
          if (state.patch.t >= 1) {
            const valid = state.patch.valid;
            state.patch = null;
            if (valid) {
              state.epoch += 1;
              state.maxEpoch = Math.max(state.maxEpoch, state.epoch);
              state.shieldTone = COLORS.emerald;
              state.shieldFlash = 1;
              state.shockwaves.push({ r: 24, targetR: 240, reverse: false, alpha: 1, color: COLORS.amber });
              state.floatingMsgs.push({
                text: "Hot-Swap Applied → Epoch " + state.epoch + " · Zero Dropped Packets",
                x: 0.5,
                y: 0.19,
                life: 2.6,
                color: COLORS.amber,
              });
              setBadge("badge-living", "Live Evolved · Epoch " + state.epoch + " · 0 Dropped", "emerald");
              updateTelemetry("Patch proved & swapped", "emerald");
            } else {
              state.shieldTone = COLORS.crimson;
              state.shieldFlash = 1.2;
              const hitX = cx;
              const hitY = cy - 98;
              for (let i = 0; i < 36; i++) {
                const ang = Math.PI + (Math.random() - 0.5) * 2.4;
                const spd = 95 + Math.random() * 220;
                state.shards.push({
                  x: hitX + (Math.random() - 0.5) * 18,
                  y: hitY + (Math.random() - 0.5) * 10,
                  vx: Math.cos(ang) * spd,
                  vy: Math.sin(ang) * spd - 40,
                  size: 3 + Math.random() * 4.5,
                  rot: Math.random() * Math.PI,
                  vrot: (Math.random() - 0.5) * 10,
                  life: 0.75 + Math.random() * 0.6,
                  maxLife: 1.35,
                  color: i % 3 === 0 ? COLORS.amber : COLORS.crimson,
                });
              }
              state.shockwaves.push({ r: 96, targetR: 165, reverse: false, alpha: 0.85, color: COLORS.crimson });
              state.floatingMsgs.push({
                text: "Spock Shield Shattered Buggy Patch · Live Service Untouched",
                x: 0.5,
                y: 0.19,
                life: 2.7,
                color: COLORS.crimson,
              });
              setBadge("badge-living", "Buggy Patch Shattered · Service Untouched", "crimson");
              updateTelemetry("Rejected · Invariant safe", "crimson");
            }
          }
        }

        for (let i = state.shockwaves.length - 1; i >= 0; i--) {
          const sw = state.shockwaves[i];
          if (sw.reverse) {
            sw.r -= dt * 260;
            sw.alpha = clamp(sw.r / 124, 0, 1);
            if (sw.r <= sw.targetR) state.shockwaves.splice(i, 1);
          } else {
            sw.r += dt * 270;
            sw.alpha = Math.max(0, 1 - sw.r / sw.targetR);
            if (sw.r >= sw.targetR) state.shockwaves.splice(i, 1);
          }
        }

        for (let i = state.shards.length - 1; i >= 0; i--) {
          const s = state.shards[i];
          s.x += s.vx * dt;
          s.y += s.vy * dt;
          s.vy += 260 * dt;
          s.rot += s.vrot * dt;
          s.life -= dt;
          if (s.life <= 0) state.shards.splice(i, 1);
        }

        for (let i = state.floatingMsgs.length - 1; i >= 0; i--) {
          state.floatingMsgs[i].life -= dt;
          if (state.floatingMsgs[i].life <= 0) state.floatingMsgs.splice(i, 1);
        }

        if (Math.floor(time * 4) !== Math.floor((time - dt) * 4)) {
          setEl("tel-live-conn", state.connections + " active", "emerald");
        }
      },
      render(ctx, w, h, time) {
        const epochColors = [COLORS.emerald, COLORS.cyan, COLORS.amber, COLORS.violet];
        const outColor = epochColors[state.epoch % epochColors.length];

        drawSpatialBackdrop(ctx, w, h, time, COLORS.cyan, outColor);
        drawGrid(ctx, w, h, 38, { alpha: 0.08 });

        const cx = w * 0.5;
        const cy = h * 0.45;
        const coreR = Math.min(82, w * 0.14);
        const shieldR = coreR + 26;

        // Silky traffic streams
        ctx.save();
        for (let lane = -2; lane <= 2; lane++) {
          const ly = cy + lane * 26;
          ctx.strokeStyle = "rgba(125, 211, 252, 0.14)";
          ctx.lineWidth = 1.2;
          ctx.beginPath();
          ctx.moveTo(24, ly);
          ctx.quadraticCurveTo(cx * 0.52, ly, cx - coreR * 0.45, cy + lane * 8);
          ctx.moveTo(cx + coreR * 0.45, cy + lane * 8);
          ctx.quadraticCurveTo(w - cx * 0.52, ly, w - 24, ly);
          ctx.stroke();
        }
        ctx.restore();

        for (const p of state.packets) {
          const ly = cy + p.lane * 26;
          let px, py, col;
          if (p.t < 0.5) {
            const u = p.t * 2;
            px = lerp(28, cx - coreR * 0.25, u);
            py = lerp(ly, cy + p.lane * 6, easeInOutQuad(u));
            col = COLORS.cyan;
          } else {
            const u = (p.t - 0.5) * 2;
            px = lerp(cx + coreR * 0.25, w - 28, u);
            py = lerp(cy + p.lane * 6, ly, easeInOutQuad(u));
            col = outColor;
          }
          drawGlowDot(ctx, px, py, 2.8, col, 0.94);
        }

        ctx.save();
        ctx.font = "600 10.5px " + SANS;
        ctx.fillStyle = COLORS.textDim;
        ctx.textAlign = "left";
        ctx.fillText("LIVE TRAFFIC INGRESS", 26, cy - 74);
        ctx.textAlign = "right";
        ctx.fillText("RESPONSES (" + state.packetsServed + " OK · 0 LOST)", w - 26, cy - 74);
        ctx.restore();

        for (const sw of state.shockwaves) {
          ctx.save();
          ctx.strokeStyle = hexAlpha(sw.color, sw.alpha * 0.85);
          ctx.lineWidth = 3.2;
          ctx.beginPath();
          ctx.arc(cx, cy, Math.max(1, sw.r), 0, Math.PI * 2);
          ctx.stroke();
          ctx.restore();
        }

        // Translucent Spock Proof Shield Halo
        ctx.save();
        ctx.translate(cx, cy);
        ctx.rotate(time * 0.16);
        const shieldCol = state.shieldFlash > 0.05 ? state.shieldTone : COLORS.cyan;
        ctx.beginPath();
        ctx.arc(0, 0, shieldR, 0, Math.PI * 2);
        ctx.strokeStyle = hexAlpha(shieldCol, 0.36 + state.shieldFlash * 0.58);
        ctx.lineWidth = 1.6 + state.shieldFlash * 2.2;
        ctx.setLineDash([18, 8]);
        ctx.stroke();
        ctx.setLineDash([]);
        if (state.shieldFlash > 0.05) {
          ctx.fillStyle = hexAlpha(shieldCol, state.shieldFlash * 0.12);
          ctx.fill();
        }
        ctx.restore();

        // Living Image Refractive Glass Core
        drawGlassOrb(ctx, cx, cy, coreR, outColor, { glow: 0.68, lineWidth: 2.2 });

        // Morphing inner crystalline geometry
        const sides = 4 + (state.epoch % 5);
        ctx.save();
        ctx.translate(cx, cy);
        ctx.rotate(-time * 0.32 + state.coreMorph * 0.65);
        ctx.beginPath();
        for (let i = 0; i < sides; i++) {
          const ang = (i * Math.PI * 2) / sides;
          const r = coreR * 0.66;
          if (i === 0) ctx.moveTo(Math.cos(ang) * r, Math.sin(ang) * r);
          else ctx.lineTo(Math.cos(ang) * r, Math.sin(ang) * r);
        }
        ctx.closePath();
        ctx.strokeStyle = hexAlpha("#ffffff", 0.34);
        ctx.lineWidth = 1.4;
        ctx.stroke();
        ctx.restore();

        ctx.save();
        ctx.textAlign = "center";
        ctx.font = "700 15px " + SANS;
        ctx.fillStyle = COLORS.white;
        ctx.fillText("Epoch " + state.epoch, cx, cy - 5);
        ctx.font = "600 10px " + MONO;
        ctx.fillStyle = outColor;
        ctx.fillText("LIVING IMAGE", cx, cy + 13);
        ctx.font = "500 9.5px " + MONO;
        ctx.fillStyle = COLORS.textDim;
        ctx.fillText("h:" + HASHES[state.epoch % HASHES.length].slice(0, 8), cx, cy + 29);
        ctx.restore();

        // Incoming Agent Patch Glass Pill
        if (state.patch) {
          const py = lerp(28, state.patch.valid ? cy : cy - shieldR, easeInOutQuad(state.patch.t));
          const pCol = state.patch.valid ? COLORS.amber : COLORS.crimson;
          drawBadge(ctx, state.patch.valid ? "AGENT PATCH · VALID" : "AGENT PATCH · BUGGY", cx, py, pCol, "center");
        }

        // Prism Shards
        for (const s of state.shards) {
          const a = clamp(s.life / s.maxLife, 0, 1);
          ctx.save();
          ctx.translate(s.x, s.y);
          ctx.rotate(s.rot);
          ctx.fillStyle = hexAlpha(s.color, a);
          ctx.fillRect(-s.size / 2, -s.size / 2, s.size, s.size * 0.7);
          ctx.restore();
        }

        // Preserved State Registers Glass Card
        const cardW = Math.min(238, w * 0.34);
        drawHudBox(ctx, 18, 16, cardW, 92, {
          border: "rgba(255, 255, 255, 0.22)",
          accent: COLORS.emerald,
          radius: 16,
        });
        ctx.save();
        ctx.font = "700 10px " + SANS;
        ctx.fillStyle = COLORS.emerald;
        ctx.textAlign = "left";
        ctx.fillText("PRESERVED STATE REGISTERS", 32, 35);
        ctx.font = "500 11.5px " + MONO;
        ctx.fillStyle = COLORS.white;
        ctx.fillText("epoch       = " + state.epoch, 32, 55);
        ctx.fillText("connections = " + state.connections, 32, 73);
        ctx.fillText("uptime      = 100.00%", 32, 91);
        ctx.restore();

        // Floating messages with smooth alpha fade
        for (const m of state.floatingMsgs) {
          const alpha = clamp(m.life, 0, 1);
          ctx.save();
          ctx.globalAlpha = alpha;
          drawBadge(ctx, m.text, w * m.x, h * m.y, m.color, "center");
          ctx.restore();
        }

        // Glass Epoch Pill Tape at bottom
        const tapeY = h - 64;
        drawHudBox(ctx, 16, tapeY, w - 32, 48, {
          radius: 16,
          border: "rgba(255, 255, 255, 0.18)",
        });
        ctx.save();
        ctx.font = "600 11px " + SANS;
        ctx.fillStyle = COLORS.textDim;
        ctx.textAlign = "left";
        ctx.textBaseline = "middle";
        ctx.fillText("Epoch Timeline (O(1) Rollback)", 32, tapeY + 24);

        const startX = Math.min(242, w * 0.44);
        const slots = Math.max(5, Math.min(8, state.maxEpoch + 2));
        const slotW = Math.min(70, (w - startX - 38) / slots - 8);
        for (let i = 0; i < slots; i++) {
          const sx = startX + i * (slotW + 8);
          const isCur = i === state.epoch;
          const exists = i <= state.maxEpoch;
          roundRect(ctx, sx, tapeY + 11, slotW, 26, 13);
          ctx.fillStyle = isCur
            ? hexAlpha(outColor, 0.28)
            : exists
            ? "rgba(255,255,255,0.06)"
            : "rgba(255,255,255,0.02)";
          ctx.fill();
          ctx.strokeStyle = isCur ? outColor : exists ? "rgba(255,255,255,0.2)" : "rgba(255,255,255,0.08)";
          ctx.lineWidth = isCur ? 1.6 : 1;
          ctx.stroke();

          ctx.fillStyle = isCur ? "#ffffff" : exists ? COLORS.textDim : COLORS.textMuted;
          ctx.font = "600 11px " + MONO;
          ctx.textAlign = "center";
          ctx.fillText("E" + i, sx + slotW / 2, tapeY + 24.5);
        }
        ctx.restore();
      },
    });
  }

  /* ========================================================================
     3. STAGE #3 — SELF-REPLICATING ZERO-TOOLCHAIN BINARIES (6 Targets, 1 Binary)
     ======================================================================== */
  function initQuineStage() {
    const canvas = document.getElementById("canvas-quine");
    if (!canvas) return;

    const TARGETS = [
      { id: "macos-arm64", name: "Apple Silicon macOS", fmt: "Mach-O · codesign -v", time: "229 ms", size: "2.06 MB", ang: -Math.PI * 0.78 },
      { id: "linux-arm64", name: "Linux ARM64", fmt: "Static ELF64", time: "204 ms", size: "2.03 MB", ang: -Math.PI * 0.22 },
      { id: "linux-x86_64", name: "Linux x86-64", fmt: "Static ELF64 · 301k insns", time: "206 ms", size: "2.70 MB", ang: Math.PI * 0.05 },
      { id: "win-x86_64", name: "Windows x86-64", fmt: "PE32+ .exe · kernel32", time: "218 ms", size: "2.11 MB", ang: Math.PI * 0.30 },
      { id: "wasm", name: "WebAssembly 1.0", fmt: ".wasm · WASM→ARM64!", time: "174 ms", size: "1.41 MB", ang: Math.PI * 0.72 },
      { id: "wasi", name: "WASI Preview 1", fmt: ".wasi.wasm · bun & node", time: "212 ms", size: "1.72 MB", ang: Math.PI * 0.96 },
    ];

    const state = {
      phase: "beam",
      t: 0,
      selectedIdx: 0,
      tamperFlash: 0,
      crossArcT: 0,
    };

    function startReplicate() {
      state.phase = "beam";
      state.t = 0;
      state.tamperFlash = 0;
      state.crossArcT = 0;
      setActiveButton("#stage-quine .deck-controls .btn", "btn-quine-beam");
      setBadge("badge-quine", "Phase 1/3 · Beaming signed binary…", "cyan");
      setEl("tel-quine-toolchain", 'PATH="" · 0 cc · 0 libc', "emerald");
      setEl("tel-quine-phase", "Beaming → 6 targets", "cyan");
      setEl("tel-quine-time", "0 ms", "cyan");
      setEl("tel-quine-sha", "pending…", "");
      setEl("tel-quine-blake3", "Signing UPUL capsule…", "cyan");
    }

    function triggerTamper() {
      state.phase = "tampered";
      state.t = 0;
      state.tamperFlash = 1.4;
      setActiveButton("#stage-quine .deck-controls .btn", "btn-quine-tamper");
      setBadge("badge-quine", "BLAKE3 Mismatch · Tamper Rejected", "crimson");
      setEl("tel-quine-phase", "Bit flipped: 0x4A → 0x4B", "crimson");
      setEl("tel-quine-time", "Halted in 0.8 ms", "crimson");
      setEl("tel-quine-sha", "Aborted · 0 execution", "crimson");
      setEl("tel-quine-blake3", "Invalid signature (exit 1)", "crimson");
    }

    document.getElementById("btn-quine-beam")?.addEventListener("click", startReplicate);
    document.getElementById("btn-quine-tamper")?.addEventListener("click", triggerTamper);

    startReplicate();

    function targetPos(idx, w, h) {
      const cx = w * 0.5;
      const cy = h * 0.50;
      const rx = Math.min(w * 0.36, 390);
      const ry = Math.min(h * 0.33, 168);
      const a = TARGETS[idx].ang;
      return { x: cx + Math.cos(a) * rx, y: cy + Math.sin(a) * ry };
    }

    new CanvasStage(canvas, {
      onClick(x, y, stage) {
        for (let i = 0; i < TARGETS.length; i++) {
          const p = targetPos(i, stage.width, stage.height);
          if (Math.hypot(x - p.x, y - p.y) < 52) {
            state.selectedIdx = i;
            break;
          }
        }
      },
      update(dt) {
        state.t += dt;
        state.tamperFlash = Math.max(0, state.tamperFlash - dt * 1.4);

        if (state.phase === "beam" && state.t >= 1.15) {
          state.phase = "pull";
          state.t = 0;
          setBadge("badge-quine", "Phase 2/3 · Unpacking BLAKE3 Capsule", "amber");
          setEl("tel-quine-phase", "pull: 1,046 KB in 17.8 ms", "amber");
          setEl("tel-quine-blake3", "BLAKE3 Verified ✓", "emerald");
        } else if (state.phase === "pull" && state.t >= 0.95) {
          state.phase = "rebuild";
          state.t = 0;
          setBadge("badge-quine", 'Phase 3/3 · Self-Compiling (PATH="")', "cyan");
          setEl("tel-quine-phase", "Rebuilding from scratch…", "cyan");
        } else if (state.phase === "rebuild") {
          const ms = Math.min(229, Math.round((state.t / 1.45) * 229));
          setEl("tel-quine-time", "~" + ms + ' ms (PATH="")', "cyan");
          state.crossArcT = clamp((state.t - 0.35) / 1.0, 0, 1);
          if (state.t >= 1.45) {
            state.phase = "verified";
            state.t = 0;
            setBadge("badge-quine", "Bit-for-Bit Fixed-Point · S2 == S3", "emerald");
            setEl("tel-quine-phase", "6/6 Targets Identical", "emerald");
            setEl("tel-quine-time", "229 ms (65× faster than cc)", "emerald");
            setEl("tel-quine-sha", "sha256: 696e9410… (S2==S3)", "emerald");
            setEl("tel-quine-blake3", "6/6 Signatures Valid", "emerald");
          }
        }
      },
      render(ctx, w, h, time) {
        drawSpatialBackdrop(
          ctx,
          w,
          h,
          time,
          state.phase === "tampered" ? COLORS.crimson : COLORS.blue,
          state.phase === "verified" ? COLORS.emerald : COLORS.cyan
        );
        drawGrid(ctx, w, h, 38, { alpha: 0.08 });

        const cx = w * 0.5;
        const cy = h * 0.50;
        const rx = Math.min(w * 0.36, 390);
        const ry = Math.min(h * 0.33, 168);

        // Orbital guide ring
        ctx.save();
        ctx.strokeStyle = "rgba(255, 255, 255, 0.1)";
        ctx.setLineDash([4, 7]);
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.restore();

        // Optical beams
        for (let i = 0; i < TARGETS.length; i++) {
          const tp = targetPos(i, w, h);
          const col =
            state.phase === "tampered"
              ? COLORS.crimson
              : state.phase === "verified"
              ? COLORS.emerald
              : state.phase === "pull"
              ? COLORS.amber
              : COLORS.cyan;

          ctx.save();
          ctx.strokeStyle = hexAlpha(col, state.phase === "verified" ? 0.5 : 0.28);
          ctx.lineWidth = state.phase === "verified" ? 1.8 : 1.3;
          ctx.beginPath();
          ctx.moveTo(cx, cy);
          ctx.lineTo(tp.x, tp.y);
          ctx.stroke();
          ctx.restore();

          if (state.phase === "beam") {
            const p = easeOutCubic(clamp(state.t / 1.15, 0, 1));
            drawGlowDot(ctx, lerp(cx, tp.x, p), lerp(cy, tp.y, p), 4.2, COLORS.cyan, 1);
          } else if (state.phase === "verified") {
            const p = (time * 0.34 + i * 0.17) % 1;
            drawGlowDot(ctx, lerp(cx, tp.x, p), lerp(cy, tp.y, p), 2.3, COLORS.emerald, 0.78);
          }
        }

        // Golden Cross-Compile Arc: WebAssembly 1.0 -> Apple Silicon macOS Mach-O
        let crossBadgePos = null;
        if (state.phase === "rebuild" || state.phase === "verified") {
          const pWasm = targetPos(4, w, h);
          const pMac = targetPos(0, w, h);
          const ctrlX = clamp(cx - rx * 1.2, 24, w - 24);
          const ctrlY = cy;
          const arcProg = state.phase === "verified" ? 1 : state.crossArcT;

          if (arcProg > 0.02) {
            ctx.save();
            ctx.strokeStyle = hexAlpha(COLORS.amber, 0.8);
            ctx.lineWidth = 2.2;
            ctx.setLineDash([6, 5]);
            ctx.lineDashOffset = -time * 38;
            ctx.beginPath();
            ctx.moveTo(pWasm.x - 44, pWasm.y - 10);
            ctx.quadraticCurveTo(ctrlX, ctrlY, pMac.x - 44, pMac.y + 10);
            ctx.stroke();
            ctx.setLineDash([]);

            const u = state.phase === "verified" ? (time * 0.48) % 1 : arcProg;
            const sx = pWasm.x - 44;
            const sy = pWasm.y - 10;
            const ex = pMac.x - 44;
            const ey = pMac.y + 10;
            const qx = (1 - u) * (1 - u) * sx + 2 * (1 - u) * u * ctrlX + u * u * ex;
            const qy = (1 - u) * (1 - u) * sy + 2 * (1 - u) * u * ctrlY + u * u * ey;
            drawGlowDot(ctx, qx, qy, 4, COLORS.amber, 1);
            ctx.restore();

            crossBadgePos = { x: cx, y: Math.max(26, cy - ry - 26) };
          }
        }

        if (state.phase === "tampered") {
          const ringR = (state.t * 240) % 360;
          ctx.save();
          ctx.strokeStyle = hexAlpha(COLORS.crimson, clamp(1 - ringR / 360, 0, 0.85));
          ctx.lineWidth = 2.6;
          ctx.beginPath();
          ctx.arc(cx, cy, ringR, 0, Math.PI * 2);
          ctx.stroke();
          ctx.restore();

          if (state.tamperFlash > 0.15) {
            drawLightning(ctx, cx - 120, 18, cx, cy - 12, Math.floor(time * 24) + 7, COLORS.crimson, state.tamperFlash);
          }
        }

        // 6 Frosted Glass Target Stations
        const nodeW = w < 700 ? 120 : 162;
        const nodeH = 58;
        for (let i = 0; i < TARGETS.length; i++) {
          const t = TARGETS[i];
          const p = targetPos(i, w, h);
          const sel = i === state.selectedIdx;

          const borderCol =
            state.phase === "tampered"
              ? COLORS.crimson
              : state.phase === "verified"
              ? COLORS.emerald
              : state.phase === "pull"
              ? COLORS.amber
              : COLORS.cyan;

          drawHudBox(ctx, p.x - nodeW / 2, p.y - nodeH / 2, nodeW, nodeH, {
            bg: state.phase === "tampered" ? "rgba(42, 12, 22, 0.84)" : undefined,
            border: sel ? borderCol : hexAlpha(borderCol, 0.55),
            accent: borderCol,
            radius: 16,
          });

          if (state.phase === "rebuild" || state.phase === "verified" || state.phase === "pull") {
            const prog =
              state.phase === "verified"
                ? 1
                : state.phase === "rebuild"
                ? clamp(state.t / 1.45, 0, 1)
                : clamp(state.t / 0.95, 0, 1);
            roundRect(ctx, p.x - nodeW / 2 + 10, p.y + nodeH / 2 - 7, Math.max(6, (nodeW - 20) * prog), 3, 2);
            ctx.fillStyle = borderCol;
            ctx.fill();
          }

          ctx.save();
          ctx.textAlign = "center";
          ctx.font = "700 " + (w < 700 ? "10.5px " : "11.5px ") + SANS;
          ctx.fillStyle = state.phase === "tampered" ? "#ff9bad" : COLORS.white;
          ctx.fillText(t.name, p.x, p.y - 9);

          ctx.font = "500 9.5px " + MONO;
          ctx.fillStyle = COLORS.textDim;
          ctx.fillText(t.fmt, p.x, p.y + 7);

          ctx.font = "600 9.5px " + MONO;
          ctx.fillStyle = borderCol;
          const statusStr =
            state.phase === "tampered"
              ? "BLAKE3 FAIL ✗"
              : state.phase === "verified"
              ? "S2 == S3 ✓  " + t.time
              : state.phase === "rebuild"
              ? 'REBUILDING (PATH="")'
              : state.phase === "pull"
              ? "UNPACKING UPUL…"
              : "RECEIVING BINARY…";
          ctx.fillText(statusStr, p.x, p.y + 21);
          ctx.restore();
        }

        // Central Refractive `ultrac` Jewel Orb
        const coreCol =
          state.phase === "tampered"
            ? COLORS.crimson
            : state.phase === "verified"
            ? COLORS.emerald
            : COLORS.cyan;

        drawGlassOrb(ctx, cx, cy, 64, coreCol, { glow: 0.72, lineWidth: 2.2 });

        ctx.save();
        ctx.translate(cx, cy);
        ctx.rotate(time * 0.42);
        ctx.strokeStyle = hexAlpha(coreCol, 0.45);
        ctx.setLineDash([12, 8]);
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.arc(0, 0, 75, 0, Math.PI * 2);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.restore();

        ctx.save();
        ctx.textAlign = "center";
        ctx.font = "700 15px " + SANS;
        ctx.fillStyle = COLORS.white;
        ctx.fillText("ultrac", cx, cy - 10);
        ctx.font = "600 9.5px " + MONO;
        ctx.fillStyle = coreCol;
        ctx.fillText(state.phase === "tampered" ? "1 BIT FLIPPED!" : "1 SIGNED BINARY", cx, cy + 7);
        ctx.font = "500 9.5px " + MONO;
        ctx.fillStyle = COLORS.textDim;
        ctx.fillText("0 libc · 0 cc · 0 Rust", cx, cy + 23);
        ctx.restore();

        if (crossBadgePos) {
          drawBadge(
            ctx,
            "CROSS-COMPILE VERIFIED: WASM → SIGNED APPLE SILICON MACH-O (BIT-IDENTICAL)",
            crossBadgePos.x,
            crossBadgePos.y,
            COLORS.amber,
            "center"
          );
        }

        // Bottom status glass dock
        const selT = TARGETS[state.selectedIdx];
        const footY = h - 46;
        drawHudBox(ctx, 16, footY, w - 32, 32, {
          bg: state.phase === "tampered" ? "rgba(42, 12, 22, 0.85)" : undefined,
          border: hexAlpha(coreCol, 0.55),
          radius: 16,
        });
        ctx.save();
        ctx.font = "600 11px " + MONO;
        ctx.fillStyle = coreCol;
        ctx.textAlign = "left";
        ctx.textBaseline = "middle";
        const footTxt =
          state.phase === "tampered"
            ? "CRYPTOGRAPHIC REJECTION · UPUL capsule bit 4092 modified (0x4A → 0x4B) · BLAKE3 digest mismatch · exit(1)"
            : "TARGET [" + selT.id + "] · " + selT.fmt + " · " + selT.size + " · self-compile " + selT.time + " · sha256(S2)==sha256(S3)";
        ctx.fillText(footTxt, 30, footY + 16);
        ctx.restore();
      },
    });
  }

  /* ========================================================================
     4. STAGE #4 — TIME-TRAVEL CHAOS: DETERMINISTIC SIMULATION TESTING (DST)
     ======================================================================== */
  function initDstStage() {
    const canvas = document.getElementById("canvas-dst");
    if (!canvas) return;

    const NODE_NAMES = ["Node 0 · Leader", "Node 1", "Node 2", "Node 3"];
    const TOTAL_STEPS = 24;
    const MINIMAL_INDICES = [5, 17];
    const SHRINK_STAGES = [24, 12, 6, 3, 2];

    const state = {
      mode: "buggy",
      phase: "chaos",
      t: 0,
      seed: 1,
      faults: 0,
      stepCount: 24,
      partitioned: false,
      crashedNode: -1,
      lightningAlpha: 0,
      volatileHasKey: false,
      diskHasKey: false,
      keyLost: false,
      shrinkLevel: 0,
      packets: [],
      drops: [],
    };

    function resetPackets() {
      state.packets = [];
      for (let i = 0; i < 8; i++) {
        state.packets.push({
          from: i % 4,
          to: (i + 1 + (i % 2)) % 4,
          t: i / 8,
          speed: 0.7 + (i % 3) * 0.2,
          dropped: false,
        });
      }
    }

    function startBuggy() {
      state.mode = "buggy";
      state.phase = "chaos";
      state.t = 0;
      state.seed = 1;
      state.faults = 0;
      state.stepCount = 24;
      state.partitioned = false;
      state.crashedNode = -1;
      state.lightningAlpha = 0;
      state.volatileHasKey = false;
      state.diskHasKey = false;
      state.keyLost = false;
      state.shrinkLevel = 0;
      state.drops = [];
      resetPackets();

      setActiveButton("#stage-dst .deck-controls .btn", "btn-dst-buggy");
      setBadge("badge-dst", "Seed=1 · Injecting network & power chaos…", "amber");
      setEl("tel-dst-seed", "seed = 1", "amber");
      setEl("tel-dst-faults", "0 injected", "");
      setEl("tel-dst-steps", "24 trace steps", "");
      setEl("tel-dst-digest", "0x9f4a21c8 (recording)", "cyan");
    }

    function startFixed() {
      state.mode = "fixed";
      state.phase = "turbo";
      state.t = 0;
      state.seed = 1;
      state.faults = 0;
      state.stepCount = 0;
      state.partitioned = false;
      state.crashedNode = -1;
      state.lightningAlpha = 0;
      state.volatileHasKey = true;
      state.diskHasKey = true;
      state.keyLost = false;
      state.shrinkLevel = 0;
      state.drops = [];
      resetPackets();

      setActiveButton("#stage-dst .deck-controls .btn", "btn-dst-fixed");
      setBadge("badge-dst", "Turbo DST · Scrubbing 1,000 chaos seeds…", "cyan");
      setEl("tel-dst-seed", "1 / 1,000", "cyan");
      setEl("tel-dst-faults", "0 survived", "cyan");
      setEl("tel-dst-steps", "fsync barrier ON", "emerald");
      setEl("tel-dst-digest", "0 violations", "emerald");
    }

    function startReplay() {
      state.mode = "replay";
      state.phase = "shrunk";
      state.t = 0;
      state.seed = 1;
      state.stepCount = 2;
      state.shrinkLevel = 4;
      state.partitioned = false;
      state.crashedNode = 2;
      state.volatileHasKey = true;
      state.diskHasKey = false;
      state.keyLost = false;
      state.lightningAlpha = 0;

      setActiveButton("#stage-dst .deck-controls .btn", "btn-dst-replay");
      setBadge("badge-dst", "Replaying 2-step minimal reproducer (seed=1)", "crimson");
      setEl("tel-dst-seed", "seed = 1 (replay)", "crimson");
      setEl("tel-dst-steps", "2 steps (shrunk 24→2)", "amber");
      setEl("tel-dst-digest", "0x9f4a21c8 exact match", "crimson");
    }

    document.getElementById("btn-dst-buggy")?.addEventListener("click", startBuggy);
    document.getElementById("btn-dst-fixed")?.addEventListener("click", startFixed);
    document.getElementById("btn-dst-replay")?.addEventListener("click", startReplay);

    startBuggy();

    function nodePos(i, w, h) {
      const span = Math.min(w - 150, 740);
      const startX = (w - span) / 2;
      return { x: startX + (span * i) / 3, y: h * 0.25 };
    }

    new CanvasStage(canvas, {
      update(dt, time, stage) {
        state.t += dt;
        state.lightningAlpha = Math.max(0, state.lightningAlpha - dt * 1.6);

        for (const p of state.packets) {
          p.t += dt * p.speed * (state.phase === "turbo" ? 2.4 : 1);
          if (p.t >= 1) {
            p.t = 0;
            p.from = Math.floor(Math.random() * 4);
            p.to = (p.from + 1 + Math.floor(Math.random() * 3)) % 4;
            p.dropped = state.partitioned && (p.from < 2) !== (p.to < 2);
            if (p.dropped) {
              state.faults++;
              const pa = nodePos(p.from, stage.width, stage.height);
              const pb = nodePos(p.to, stage.width, stage.height);
              state.drops.push({ x: (pa.x + pb.x) / 2, y: (pa.y + pb.y) / 2, life: 0.7 });
            }
          }
        }

        for (let i = state.drops.length - 1; i >= 0; i--) {
          state.drops[i].life -= dt;
          if (state.drops[i].life <= 0) state.drops.splice(i, 1);
        }

        if (state.mode === "buggy") {
          if (state.phase === "chaos") {
            if (state.t > 0.5) state.volatileHasKey = true;
            state.partitioned = state.t > 0.9 && state.t < 1.8;

            if (state.t >= 1.95) {
              state.phase = "crash";
              state.t = 0;
              state.crashedNode = 2;
              state.lightningAlpha = 1.3;
              state.volatileHasKey = false;
              state.keyLost = true;
              state.faults += 3;
              setBadge("badge-dst", "Power Loss at Seed=1 · Missing fsync Caught", "crimson");
              setEl("tel-dst-faults", state.faults + " faults · POWER LOSS", "crimson");
              setEl("tel-dst-digest", "0x9f4a21c8 (DATA LOSS)", "crimson");
            }
          } else if (state.phase === "crash" && state.t >= 1.35) {
            state.phase = "shrinking";
            state.t = 0;
            setBadge("badge-dst", "Delta-Debug Shrinking: 24 → 2 Steps…", "amber");
          } else if (state.phase === "shrinking") {
            const lvl = Math.min(4, Math.floor(state.t / 0.55));
            if (lvl !== state.shrinkLevel) {
              state.shrinkLevel = lvl;
              state.stepCount = SHRINK_STAGES[lvl];
              setEl("tel-dst-steps", state.stepCount + " steps (shrinking…)", "amber");
            }
            if (state.t >= 2.4) {
              state.phase = "shrunk";
              state.stepCount = 2;
              state.shrinkLevel = 4;
              setBadge("badge-dst", "Shrunk 24 → 2 Steps · Exact Reproducer", "crimson");
              setEl("tel-dst-steps", "2 steps (minimal repro)", "amber");
              setEl("tel-dst-digest", "0x9f4a21c8 bit-exact", "crimson");
            }
          }
        } else if (state.mode === "replay") {
          const cycle = state.t % 2.8;
          if (cycle < 1.1) {
            state.volatileHasKey = true;
            state.keyLost = false;
            state.crashedNode = -1;
          } else if (cycle < 1.25 && state.lightningAlpha < 0.4) {
            state.lightningAlpha = 1.2;
            state.volatileHasKey = false;
            state.keyLost = true;
            state.crashedNode = 2;
          }
        } else if (state.mode === "fixed" && state.phase === "turbo") {
          const prog = clamp(state.t / 3.8, 0, 1);
          state.seed = Math.max(1, Math.min(1000, Math.round(easeOutCubic(prog) * 1000)));
          state.faults = Math.round(state.seed * 6.4);
          state.partitioned = Math.sin(time * 9) > 0.35;
          if (Math.sin(time * 16) > 0.82 && state.lightningAlpha < 0.3) {
            state.lightningAlpha = 0.95;
            state.crashedNode = Math.floor(Math.random() * 4);
          } else if (state.lightningAlpha < 0.2) {
            state.crashedNode = -1;
          }
          state.volatileHasKey = true;
          state.diskHasKey = true;
          state.keyLost = false;

          setEl("tel-dst-seed", state.seed + " / 1,000", "cyan");
          setEl("tel-dst-faults", state.faults.toLocaleString() + " chaos faults", "amber");

          if (prog >= 1) {
            state.phase = "passed";
            state.partitioned = false;
            state.crashedNode = -1;
            setBadge("badge-dst", "1,000 / 1,000 Chaos Seeds Passed · 0 Data Loss", "emerald");
            setEl("tel-dst-seed", "1,000 / 1,000 PASS", "emerald");
            setEl("tel-dst-faults", "6,400 faults survived", "emerald");
            setEl("tel-dst-steps", "fsync invariant 100%", "emerald");
            setEl("tel-dst-digest", "0 violations across 1k seeds", "emerald");
          }
        }
      },
      render(ctx, w, h, time) {
        drawSpatialBackdrop(
          ctx,
          w,
          h,
          time,
          state.keyLost ? COLORS.crimson : COLORS.blue,
          state.phase === "passed" ? COLORS.emerald : COLORS.amber
        );
        drawGrid(ctx, w, h, 38, { alpha: 0.08 });

        // Inter-node links
        for (let i = 0; i < 4; i++) {
          for (let j = i + 1; j < 4; j++) {
            const pa = nodePos(i, w, h);
            const pb = nodePos(j, w, h);
            const cut = state.partitioned && i < 2 && j >= 2;
            ctx.save();
            ctx.strokeStyle = cut ? hexAlpha(COLORS.crimson, 0.36) : "rgba(180, 210, 245, 0.2)";
            ctx.lineWidth = 1.4;
            if (cut) ctx.setLineDash([4, 5]);
            ctx.beginPath();
            ctx.moveTo(pa.x, pa.y);
            ctx.lineTo(pb.x, pb.y);
            ctx.stroke();
            ctx.setLineDash([]);
            ctx.restore();
          }
        }

        if (state.partitioned) {
          ctx.save();
          ctx.strokeStyle = hexAlpha(COLORS.crimson, 0.85);
          ctx.lineWidth = 2;
          ctx.setLineDash([7, 5]);
          ctx.beginPath();
          ctx.moveTo(w * 0.5, 48);
          ctx.lineTo(w * 0.5, h * 0.42);
          ctx.stroke();
          ctx.setLineDash([]);
          drawBadge(ctx, "NETWORK PARTITION", w * 0.5, 34, COLORS.crimson, "center");
          ctx.restore();
        }

        for (const p of state.packets) {
          const pa = nodePos(p.from, w, h);
          const pb = nodePos(p.to, w, h);
          const col = p.dropped ? COLORS.crimson : state.mode === "fixed" ? COLORS.emerald : COLORS.cyan;
          const u = p.dropped ? Math.min(p.t, 0.48) : p.t;
          drawGlowDot(ctx, lerp(pa.x, pb.x, u), lerp(pa.y, pb.y, u), 3, col, 0.94);
        }

        for (const d of state.drops) {
          ctx.save();
          ctx.font = "700 9.5px " + MONO;
          ctx.fillStyle = hexAlpha(COLORS.crimson, clamp(d.life * 1.4, 0, 1));
          ctx.textAlign = "center";
          ctx.fillText("DROP", d.x, d.y - 9);
          ctx.restore();
        }

        // 4 Liquid Glass Cluster Nodes
        const nw = w < 640 ? 98 : 132;
        const nh = 52;
        for (let i = 0; i < 4; i++) {
          const p = nodePos(i, w, h);
          const crashed = i === state.crashedNode;
          const col = crashed ? COLORS.crimson : state.phase === "passed" ? COLORS.emerald : COLORS.cyan;

          drawHudBox(ctx, p.x - nw / 2, p.y - nh / 2, nw, nh, {
            bg: crashed ? "rgba(44, 12, 22, 0.86)" : undefined,
            border: col,
            accent: col,
            radius: 16,
          });
          ctx.save();
          ctx.textAlign = "center";
          ctx.font = "700 11px " + SANS;
          ctx.fillStyle = crashed ? "#ff9bad" : COLORS.white;
          ctx.fillText(NODE_NAMES[i], p.x, p.y - 6);
          ctx.font = "600 9.5px " + MONO;
          ctx.fillStyle = col;
          ctx.fillText(
            crashed ? "POWER LOSS!" : state.mode === "fixed" ? "WAL + FSYNC ✓" : "WAL (no fsync)",
            p.x,
            p.y + 13
          );
          ctx.restore();

          if (crashed && state.lightningAlpha > 0.08) {
            drawLightning(ctx, p.x + 28, 10, p.x, p.y - nh / 2, Math.floor(time * 30) + i, COLORS.amber, state.lightningAlpha);
          }
        }

        // Middle Storage Bay: Volatile Page Cache vs FSYNC Barrier vs Persistent Disk
        const bayY = h * 0.46;
        const bayH = 86;
        const bayW = Math.min(w - 48, 840);
        const bayX = (w - bayW) / 2;
        const halfW = (bayW - 106) / 2;

        drawHudBox(ctx, bayX, bayY, halfW, bayH, {
          bg: state.keyLost ? "rgba(44, 12, 22, 0.84)" : undefined,
          border: state.keyLost ? COLORS.crimson : COLORS.amber,
          accent: state.keyLost ? COLORS.crimson : COLORS.amber,
          radius: 18,
        });
        ctx.save();
        ctx.font = "700 10.5px " + SANS;
        ctx.fillStyle = state.keyLost ? "#ff859d" : COLORS.amber;
        ctx.textAlign = "left";
        ctx.fillText("VOLATILE PAGE CACHE (RAM)", bayX + 16, bayY + 24);
        ctx.font = "600 12px " + MONO;
        ctx.fillStyle = state.keyLost ? "#ffd6de" : COLORS.white;
        ctx.fillText(
          state.keyLost
            ? "WIPED ON POWER LOSS · k=42 GONE!"
            : state.volatileHasKey
            ? "BUFFERED: PUT k=42  (dirty)"
            : "IDLE · awaiting writes",
          bayX + 16,
          bayY + 48
        );
        ctx.font = "500 10.5px " + SANS;
        ctx.fillStyle = COLORS.textDim;
        ctx.fillText("Survives power loss? No", bayX + 16, bayY + 70);
        ctx.restore();

        // FSYNC Crystal Bridge
        const brX = bayX + halfW + 8;
        const brY = bayY + bayH / 2;
        const fsyncOn = state.mode === "fixed";
        ctx.save();
        ctx.strokeStyle = fsyncOn ? COLORS.emerald : hexAlpha(COLORS.crimson, 0.55);
        ctx.lineWidth = 2;
        if (!fsyncOn) ctx.setLineDash([4, 4]);
        ctx.beginPath();
        ctx.moveTo(brX, brY);
        ctx.lineTo(brX + 90, brY);
        ctx.stroke();
        ctx.setLineDash([]);
        drawBadge(ctx, fsyncOn ? "FSYNC ✓" : "NO FSYNC", brX + 45, brY, fsyncOn ? COLORS.emerald : COLORS.crimson, "center");
        ctx.restore();

        // Persistent Disk Platter
        const diskX = bayX + halfW + 106;
        drawHudBox(ctx, diskX, bayY, halfW, bayH, {
          bg: state.diskHasKey ? "rgba(8, 34, 26, 0.82)" : undefined,
          border: state.diskHasKey ? COLORS.emerald : "rgba(255,255,255,0.2)",
          accent: state.diskHasKey ? COLORS.emerald : COLORS.textMuted,
          radius: 18,
        });
        ctx.save();
        ctx.font = "700 10.5px " + SANS;
        ctx.fillStyle = state.diskHasKey ? COLORS.emerald : COLORS.textDim;
        ctx.textAlign = "left";
        ctx.fillText("PERSISTENT DISK (DURABLE WAL)", diskX + 16, bayY + 24);
        ctx.font = "600 12px " + MONO;
        ctx.fillStyle = state.diskHasKey ? "#d7fded" : COLORS.textMuted;
        ctx.fillText(
          state.diskHasKey
            ? "DURABLE: PUT k=42 · CRC32 OK ✓"
            : state.keyLost
            ? "EMPTY · GET k=42 => MISSING!"
            : "EMPTY · un-flushed",
          diskX + 16,
          bayY + 48
        );
        ctx.font = "500 10.5px " + SANS;
        ctx.fillStyle = COLORS.textDim;
        ctx.fillText("Survives power loss? Yes (atomic)", diskX + 16, bayY + 70);
        ctx.restore();

        // Bottom 24-Step Delta-Shrink Glass Tape (or 1,000-seed bar)
        const tapeY = h - 98;
        const tapeW = w - 32;
        drawHudBox(ctx, 16, tapeY, tapeW, 82, {
          border: state.phase === "passed" ? COLORS.emerald : state.keyLost ? hexAlpha(COLORS.crimson, 0.6) : "rgba(255,255,255,0.2)",
          radius: 18,
        });

        if (state.mode === "fixed") {
          const prog = state.seed / 1000;
          ctx.save();
          ctx.font = "700 11.5px " + SANS;
          ctx.fillStyle = state.phase === "passed" ? COLORS.emerald : COLORS.cyan;
          ctx.textAlign = "left";
          ctx.fillText(
            state.phase === "passed"
              ? "1,000 / 1,000 Deterministic Chaos Seeds Verified · Zero Data Loss"
              : "Scrubbing Deterministic Simulation Seeds: " + state.seed + " / 1,000",
            32,
            tapeY + 26
          );

          const barX = 32;
          const barY = tapeY + 42;
          const barW = tapeW - 64;
          roundRect(ctx, barX, barY, barW, 20, 10);
          ctx.fillStyle = "rgba(255, 255, 255, 0.08)";
          ctx.fill();

          const fillGrad = ctx.createLinearGradient(barX, 0, barX + barW, 0);
          fillGrad.addColorStop(0, COLORS.cyan);
          fillGrad.addColorStop(1, COLORS.emerald);
          roundRect(ctx, barX, barY, Math.max(14, barW * prog), 20, 10);
          ctx.fillStyle = fillGrad;
          ctx.fill();
          ctx.restore();
        } else {
          const keepCount = SHRINK_STAGES[state.shrinkLevel];
          ctx.save();
          ctx.font = "700 11px " + SANS;
          ctx.fillStyle = state.shrinkLevel === 4 ? COLORS.amber : COLORS.textDim;
          ctx.textAlign = "left";
          ctx.fillText(
            state.shrinkLevel === 4
              ? "DELTA-SHRINK COMPLETE (24 → 2 STEPS):   [1] PUT k=42 (no fsync)   →   [2] POWER_LOSS ⇒ GET k==MISSING"
              : "DETERMINISTIC TRACE (" + keepCount + " / 24 STEPS ACTIVE) · DELTA-DEBUG SHRINKING…",
            32,
            tapeY + 24
          );

          const padX = 32;
          const cellGap = 5;
          const cellW = (tapeW - padX * 2 - cellGap * (TOTAL_STEPS - 1)) / TOTAL_STEPS;
          const cellY = tapeY + 38;
          for (let i = 0; i < TOTAL_STEPS; i++) {
            const cxCell = padX + i * (cellW + cellGap);
            const isMinimal = MINIMAL_INDICES.includes(i);
            let active = true;
            if (!isMinimal) {
              if (state.shrinkLevel >= 4) active = false;
              else if (state.shrinkLevel === 3) active = i === 11;
              else if (state.shrinkLevel === 2) active = i % 5 === 0;
              else if (state.shrinkLevel === 1) active = i % 2 === 0;
            }

            roundRect(ctx, cxCell, cellY, cellW, 28, 7);
            ctx.fillStyle = isMinimal && state.keyLost
              ? hexAlpha(COLORS.crimson, 0.36)
              : active
              ? "rgba(56, 214, 255, 0.16)"
              : "rgba(255, 255, 255, 0.03)";
            ctx.fill();
            ctx.strokeStyle = isMinimal && state.keyLost
              ? COLORS.crimson
              : active
              ? hexAlpha(COLORS.cyan, 0.52)
              : "rgba(255, 255, 255, 0.08)";
            ctx.lineWidth = isMinimal ? 1.6 : 1;
            ctx.stroke();

            ctx.font = "600 9.5px " + MONO;
            ctx.textAlign = "center";
            ctx.textBaseline = "middle";
            ctx.fillStyle = isMinimal && state.keyLost
              ? "#ffcbd4"
              : active
              ? COLORS.white
              : "rgba(148, 168, 198, 0.32)";
            ctx.fillText(isMinimal ? (i === 5 ? "PUT" : "⚡") : String(i + 1), cxCell + cellW / 2, cellY + 14.5);
          }
          ctx.restore();
        }
      },
    });
  }

  /* ========================================================================
     5. STAGE #5 — 10× FEWER TOKENS, 100% NATIVE SPEED (Liquid Glass Meters)
     ======================================================================== */
  function initTokensStage() {
    const canvas = document.getElementById("canvas-tokens");
    if (!canvas) return;

    const STREAMS = [
      {
        name: "TypeScript",
        targetTokens: 1840,
        color: "#60a5fa",
        lines: [
          'import { z } from "zod";',
          'import { createServer } from "node:http";',
          "export interface SessionRecord { id: string; auth: boolean; }",
          "const AuthSchema = z.object({ token: z.string() });",
          "export async function handleReq(req, res) { try { ... }",
        ],
      },
      {
        name: "Rust",
        targetTokens: 2120,
        color: COLORS.amber,
        lines: [
          "use std::collections::HashMap;",
          "use std::sync::{Arc, RwLock};",
          "#[derive(Debug, Clone, Serialize, Deserialize)]",
          "pub struct Session<'a> { pub id: &'a str, pub auth: bool }",
          "impl<'a> Store<'a> { pub fn verify(&mut self) -> Result<...> }",
        ],
      },
      {
        name: "UltraLang",
        targetTokens: 186,
        color: COLORS.emerald,
        isUltra: true,
        lines: [
          "tbl sess cap 32 (auth, sec)",
          "inv unauth_no_secret expr sec == 0 || auth == 1",
          "tx read_secret (id:0..31) guard tbl_get sess id auth == 1",
          "// PROVED (exhaustive:true) · NATIVE BINARY READY IN 18 ms",
        ],
      },
    ];

    const BENCHMARKS = [
      { label: "ultrac --native vs cc -O3", mult: "65×", frac: 0.94, note: "229 ms vs 15.7 s", col: COLORS.emerald },
      { label: "test --native vs Cranelift AOT", mult: "24×", frac: 0.72, note: "173 std tests in 637 ms", col: COLORS.cyan },
      { label: "ultragrep -Fi vs /usr/bin/grep", mult: "108×", frac: 1.0, note: "1.73× faster than ripgrep", col: COLORS.emerald },
      { label: "ultradiff -c vs /usr/bin/diff", mult: "40.3×", frac: 0.82, note: "251/251 byte-exact parity", col: COLORS.cyan },
      { label: "ultrawc -m vs /usr/bin/wc", mult: "21.7×", frac: 0.66, note: "165/165 byte-exact parity", col: COLORS.amber },
      { label: "ultraawk vs /usr/bin/awk", mult: "14.5×", frac: 0.55, note: "202/202 byte-exact parity", col: COLORS.amber },
    ];

    const state = { raceT: 0, running: true, barAnim: 0 };

    function restartRace() {
      state.raceT = 0;
      state.running = true;
      state.barAnim = 0;
      setActiveButton("#stage-tokens .deck-controls .btn", "btn-tokens-race");
      setBadge("badge-tokens", "Racing agent token streams…", "cyan");
    }

    function focusSpeed() {
      state.barAnim = 0;
      state.raceT = 6.0;
      setActiveButton("#stage-tokens .deck-controls .btn", "btn-tokens-bench");
      setBadge("badge-tokens", "Native Speed · 10/10 Unix Drop-Ins", "emerald");
    }

    document.getElementById("btn-tokens-race")?.addEventListener("click", restartRace);
    document.getElementById("btn-tokens-bench")?.addEventListener("click", focusSpeed);

    const TOK_PER_SEC = 285;

    new CanvasStage(canvas, {
      update(dt) {
        if (state.running) state.raceT += dt;
        state.barAnim = clamp(state.barAnim + dt * 1.15, 0, 1);

        const ultraTok = Math.min(186, Math.round(state.raceT * TOK_PER_SEC));
        const rustTok = Math.min(2120, Math.round(state.raceT * TOK_PER_SEC));

        setEl("tel-tok-ultra", ultraTok + " / 186 tok", ultraTok >= 186 ? "emerald" : "cyan");
        setEl("tel-tok-other", rustTok.toLocaleString() + " / 2,120 tok", "amber");

        if (ultraTok >= 186 && rustTok < 2120) {
          setBadge("badge-tokens", "UltraLang Finished & Proved · Others Still Typing Imports", "emerald");
        } else if (rustTok >= 2120) {
          setBadge("badge-tokens", "10× Fewer Tokens · 65× Faster Compile", "emerald");
        }
      },
      render(ctx, w, h, time) {
        drawSpatialBackdrop(ctx, w, h, time, COLORS.emerald, COLORS.blue);
        drawGrid(ctx, w, h, 38, { alpha: 0.08 });

        const stacked = w < 860;
        const pad = 18;
        const leftW = stacked ? w - pad * 2 : Math.round(w * 0.56) - pad * 1.5;
        const rightW = stacked ? w - pad * 2 : w - leftW - pad * 3;
        const leftH = stacked ? Math.round(h * 0.54) - pad : h - pad * 2;
        const rightX = stacked ? pad : leftW + pad * 2;
        const rightY = stacked ? leftH + pad * 2 : pad;
        const rightH = stacked ? h - rightY - pad : h - pad * 2;

        // Left Pane: Live Agent Token Stream Race
        drawHudBox(ctx, pad, pad, leftW, leftH, {
          border: "rgba(255,255,255,0.2)",
          accent: COLORS.emerald,
          radius: 18,
        });

        ctx.save();
        ctx.font = "700 11px " + SANS;
        ctx.fillStyle = COLORS.cyan;
        ctx.textAlign = "left";
        ctx.fillText("LIVE AGENT TOKEN RACE  ·  SAME VERIFIED SERVICE MODULE", pad + 16, pad + 24);
        ctx.restore();

        const laneGap = 12;
        const laneTop = pad + 40;
        const laneH = (leftH - 54 - laneGap * 2) / 3;

        for (let i = 0; i < STREAMS.length; i++) {
          const s = STREAMS[i];
          const ly = laneTop + i * (laneH + laneGap);
          const curTok = Math.min(s.targetTokens, Math.round(state.raceT * TOK_PER_SEC));
          const pct = curTok / s.targetTokens;
          const done = curTok >= s.targetTokens;

          drawHudBox(ctx, pad + 14, ly, leftW - 28, laneH, {
            bg: s.isUltra && done ? "rgba(8, 36, 27, 0.85)" : "rgba(10, 16, 28, 0.72)",
            border: done ? s.color : "rgba(255, 255, 255, 0.14)",
            radius: 14,
          });

          ctx.save();
          ctx.font = "700 12.5px " + SANS;
          ctx.fillStyle = s.color;
          ctx.textAlign = "left";
          ctx.fillText(s.name, pad + 28, ly + 22);

          ctx.font = "600 10.5px " + MONO;
          ctx.textAlign = "right";
          ctx.fillStyle = done ? s.color : COLORS.textDim;
          ctx.fillText(
            curTok.toLocaleString() + " / " + s.targetTokens.toLocaleString() + " tok" + (done ? (s.isUltra ? "  ✓ PROVED + NATIVE" : "  DONE") : "  typing…"),
            pad + leftW - 28,
            ly + 22
          );

          const barX = pad + 28;
          const barY = ly + 34;
          const barW = leftW - 56;
          roundRect(ctx, barX, barY, barW, 9, 5);
          ctx.fillStyle = "rgba(255, 255, 255, 0.08)";
          ctx.fill();

          const capW = Math.max(44, (s.targetTokens / 2120) * barW);
          roundRect(ctx, barX, barY, capW, 9, 5);
          ctx.fillStyle = hexAlpha(s.color, 0.24);
          ctx.fill();
          roundRect(ctx, barX, barY, Math.max(8, capW * pct), 9, 5);
          ctx.fillStyle = s.color;
          ctx.fill();

          const lineIdx = Math.min(s.lines.length - 1, Math.floor(pct * s.lines.length));
          const fullLine = s.lines[lineIdx];
          const charFrac = done ? 1 : (pct * s.lines.length) % 1;
          const typed = done ? fullLine : fullLine.slice(0, Math.max(4, Math.floor(fullLine.length * charFrac)));

          ctx.font = "500 11px " + MONO;
          ctx.fillStyle = done && s.isUltra ? "#d1fdec" : COLORS.textDim;
          ctx.textAlign = "left";
          const maxChars = Math.max(24, Math.floor((leftW - 64) / 6.8));
          const display = typed.length > maxChars ? typed.slice(0, maxChars - 1) + "…" : typed;
          ctx.fillText("> " + display + (done ? "" : "▌"), pad + 28, ly + laneH - 16);
          ctx.restore();
        }

        // Right Pane: Verified Native Speed Liquid Meters
        drawHudBox(ctx, rightX, rightY, rightW, rightH, {
          border: "rgba(255,255,255,0.2)",
          accent: COLORS.cyan,
          radius: 18,
        });

        ctx.save();
        ctx.font = "700 11px " + SANS;
        ctx.fillStyle = COLORS.emerald;
        ctx.textAlign = "left";
        ctx.fillText("VERIFIED NATIVE SPEEDUP (APPLE M4 PRO · ZERO C)", rightX + 16, rightY + 24);

        const rowTop = rightY + 46;
        const rowH = (rightH - 58) / BENCHMARKS.length;
        const eased = easeOutCubic(state.barAnim);

        for (let i = 0; i < BENCHMARKS.length; i++) {
          const b = BENCHMARKS[i];
          const ry = rowTop + i * rowH;

          ctx.font = "600 11.5px " + SANS;
          ctx.fillStyle = COLORS.white;
          ctx.textAlign = "left";
          ctx.fillText(b.label, rightX + 16, ry + 10);

          ctx.font = "700 12px " + MONO;
          ctx.fillStyle = b.col;
          ctx.textAlign = "right";
          ctx.fillText(b.mult, rightX + rightW - 16, ry + 10);

          const bx = rightX + 16;
          const bw = rightW - 32;
          const by = ry + 19;
          const bh = Math.min(13, Math.max(9, rowH * 0.26));

          roundRect(ctx, bx, by, bw, bh, bh / 2);
          ctx.fillStyle = "rgba(255, 255, 255, 0.08)";
          ctx.fill();

          const fillW = Math.max(12, bw * b.frac * eased);
          const barGrad = ctx.createLinearGradient(bx, 0, bx + fillW, 0);
          barGrad.addColorStop(0, hexAlpha(b.col, 0.72));
          barGrad.addColorStop(1, b.col);
          roundRect(ctx, bx, by, fillW, bh, bh / 2);
          ctx.fillStyle = barGrad;
          ctx.fill();

          if (rowH >= 46) {
            ctx.font = "500 10px " + MONO;
            ctx.fillStyle = COLORS.textDim;
            ctx.textAlign = "left";
            ctx.fillText(b.note, bx, by + bh + 13);
          }
        }
        ctx.restore();
      },
    });
  }

  function boot() {
    initGlassEffects();
    initHeroCanvas();
    initSpockStage();
    initLivingStage();
    initQuineStage();
    initDstStage();
    initTokensStage();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot);
  } else {
    boot();
  }
})();
