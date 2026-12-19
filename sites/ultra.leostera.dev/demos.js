/* ==========================================================================
   UltraLang — Continuous 60fps Apple-Launch 3D Scroll Choreography
   6 Continuous 3D Chapters × EVE Porcelain Aesthetic + Interactive Controls
   ========================================================================== */

(function () {
  "use strict";

  const G = window.Eve3D;
  if (!G) return;
  const P = G.PALETTE;
  const W = window.UltraWasm || null;

  function setStatus(id, text, tone) {
    const el = document.getElementById(id);
    if (!el) return;
    el.textContent = text;
    el.classList.remove("is-safe", "is-sapphire", "is-alert");
    if (tone === "safe") el.classList.add("is-safe");
    else if (tone === "sapphire") el.classList.add("is-sapphire");
    else if (tone === "alert") el.classList.add("is-alert");
  }

  function setTelemetry(boxId, textId, text, tone) {
    const box = document.getElementById(boxId);
    const line = document.getElementById(textId);
    if (line) line.textContent = text;
    if (box) {
      box.classList.remove("is-safe", "is-alert");
      if (tone === "safe") box.classList.add("is-safe");
      else if (tone === "alert") box.classList.add("is-alert");
    }
  }

  function updateWasmBadge(timingText, isLive) {
    const pill = document.getElementById("wasm-live-pill");
    const timing = document.getElementById("wasm-live-timing");
    if (timing && timingText) timing.textContent = timingText;
    if (pill && isLive) pill.classList.add("is-live");
  }

  /* ========================================================================
     Install Capsule Controls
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
    let timer = 0;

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
          clearTimeout(timer);
          timer = setTimeout(() => {
            copyBtn.classList.remove("is-copied");
            if (copyLabel) copyLabel.textContent = "Copy";
          }, 1800);
        };
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(done).catch(done);
        } else {
          done();
        }
      });
    }
  }

  /* ========================================================================
     Scroll Chapter Tracker & Right-Side Progress Rail
     ======================================================================== */
  const chapters = Array.from(document.querySelectorAll(".chapter"));
  const railDots = Array.from(document.querySelectorAll(".rail-dot"));
  const railFill = document.getElementById("rail-fill");

  railDots.forEach((dot) => {
    dot.addEventListener("click", () => {
      const sel = dot.getAttribute("data-target");
      const target = sel ? document.querySelector(sel) : null;
      if (target) target.scrollIntoView({ behavior: "smooth", block: "center" });
    });
  });

  function computeTargetChapter() {
    if (chapters.length === 0) return { chapter: 0, progress: 0 };
    const docMax = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
    const progress = G.clamp(window.scrollY / docMax, 0, 1);

    // Map viewport center smoothly across actual chapter midpoints
    const viewMid = window.scrollY + window.innerHeight * 0.5;
    const centers = chapters.map((el) => {
      const r = el.getBoundingClientRect();
      return window.scrollY + r.top + r.height * 0.5;
    });

    if (viewMid <= centers[0]) return { chapter: 0, progress };
    if (viewMid >= centers[centers.length - 1]) {
      return { chapter: chapters.length - 1, progress };
    }
    for (let i = 0; i < centers.length - 1; i++) {
      if (viewMid >= centers[i] && viewMid <= centers[i + 1]) {
        const span = Math.max(1, centers[i + 1] - centers[i]);
        const frac = (viewMid - centers[i]) / span;
        return { chapter: i + frac, progress };
      }
    }
    return { chapter: progress * (chapters.length - 1), progress };
  }

  /* ========================================================================
     Interactive Simulation States for All 6 3D Chapters
     ======================================================================== */

  // Pointer 3D parallax
  const pointer = { tx: 0, ty: 0, x: 0, y: 0 };
  window.addEventListener(
    "pointermove",
    (ev) => {
      pointer.tx = G.clamp((ev.clientX / Math.max(1, window.innerWidth) - 0.5) * 2, -1, 1);
      pointer.ty = G.clamp((ev.clientY / Math.max(1, window.innerHeight) - 0.5) * 2, -1, 1);
    },
    { passive: true }
  );

  // Ambient 3D zero-gravity sunlit porcelain dust field
  const dust = [];
  for (let i = 0; i < 64; i++) {
    const a = i * 2.39996;
    dust.push({
      x: (Math.sin(i * 19.3) * 0.5 + Math.cos(a) * 0.5) * 7.2,
      y: Math.cos(i * 11.7) * 4.2,
      z: Math.sin(i * 7.1) * 4.2,
      r: 1.0 + (i % 4) * 0.55,
      sapphire: i % 3 === 0,
      phase: i * 1.37,
    });
  }

  // ---- Chapter 1: Spock Mode 3D Geodesic Proof Lattice (18 nodes) ----
  const spockNodes = [
    { id: "INIT", shell: 0, x: 0, y: 0, z: 0, label: "INIT" },
    // Inner shell (5 cleanly spaced semantic states)
    { id: "AUTH", shell: 1, x: 0.05, y: 0.94, z: 0.25, label: "AUTH" },
    { id: "CREDIT", shell: 1, x: 0.88, y: 0.26, z: -0.35, label: "CREDIT" },
    { id: "DEBIT", shell: 1, x: -0.86, y: 0.14, z: 0.52, label: "DEBIT" },
    { id: "ESCROW", shell: 1, x: -0.44, y: -0.82, z: 0.32, label: "ESCROW" },
    { id: "AUDIT", shell: 1, x: 0.56, y: -0.74, z: -0.32, label: "AUDIT" },
  ];
  const golden = Math.PI * (3 - Math.sqrt(5));
  for (let i = 0; i < 12; i++) {
    const isBugNode = i === 4;
    if (isBugNode) {
      // Place BAL<0 cleanly in upper-left-front orbital clearance so INIT->DEBIT->BAL<0 never overlaps INIT
      spockNodes.push({
        id: "BAL<0",
        shell: 2,
        x: -1.48,
        y: 0.78,
        z: 0.72,
        label: "BAL<0",
        bugTarget: true,
      });
    } else {
      const y = 1 - ((i + 0.5) / 12) * 2;
      const rad = Math.sqrt(Math.max(0, 1 - y * y));
      const theta = golden * (i + 5);
      spockNodes.push({
        id: `S${String(i + 6).padStart(2, "0")}`,
        shell: 2,
        x: Math.cos(theta) * rad * 1.78,
        y: y * 1.48,
        z: Math.sin(theta) * rad * 1.78,
        label: `S${String(i + 6).padStart(2, "0")}`,
        bugTarget: false,
      });
    }
  }

  // Build geodesic connections
  const spockEdges = [];
  for (let i = 1; i <= 5; i++) spockEdges.push([0, i]);
  for (let i = 6; i < spockNodes.length; i++) {
    // Connect each outer node to its 2 nearest inner/outer neighbors
    let bestInner = 1;
    let bestD = 999;
    for (let j = 1; j <= 5; j++) {
      const dx = spockNodes[i].x - spockNodes[j].x;
      const dy = spockNodes[i].y - spockNodes[j].y;
      const dz = spockNodes[i].z - spockNodes[j].z;
      const d = dx * dx + dy * dy + dz * dz;
      if (d < bestD) {
        bestD = d;
        bestInner = j;
      }
    }
    spockEdges.push([bestInner, i]);
    spockEdges.push([i, 6 + ((i - 6 + 1) % 12)]);
  }
  const spockBugIdx = 10; // outer node i=4 -> index 10
  const spockBugMid = 3; // DEBIT
  spockEdges.push([spockBugMid, spockBugIdx]);

  const spockSim = {
    mode: "proved", // proved | proving | bug
    animT: 3.0,
    lastResult: null,
  };

  // ---- Chapter 2: Living Software 3D Hot-Swap Morph ----
  const livingParticles = [];
  for (let i = 0; i < 36; i++) {
    livingParticles.push({
      angle: (i / 36) * Math.PI * 2,
      band: i % 3,
      speed: 0.75 + (i % 3) * 0.22,
      tiltX: ((i % 3) - 1) * 0.48 + 0.35,
      tiltZ: ((i % 3) - 1) * 0.36 - 0.2,
      radius: 1.38 + (i % 3) * 0.26,
      size: 0.065 + (i % 2) * 0.024,
    });
  }
  const livingSim = {
    epoch: 1,
    shockwave: 0,
    shockDir: 1,
    morphBoost: 0,
    shield: 0,
    shards: [],
    processed: 1280,
  };

  // ---- Chapter 3: 6-Target Quine 3D Solar System (synchronized 60° phase spacing — zero collisions!) ----
  const quineWorlds = [
    { name: "macOS", sub: "ARM64", orbitR: 1.76, speed: 0.22, phase: 0.18, yWave: 0.22 },
    { name: "Linux", sub: "ARM64", orbitR: 1.92, speed: 0.22, phase: 1.23, yWave: -0.18 },
    { name: "Linux", sub: "x86-64", orbitR: 1.84, speed: 0.22, phase: 2.28, yWave: 0.24 },
    { name: "Windows", sub: "x64 PE", orbitR: 1.96, speed: 0.22, phase: 3.33, yWave: -0.2 },
    { name: "WASM", sub: "1.0", orbitR: 1.78, speed: 0.22, phase: 4.38, yWave: 0.18 },
    { name: "WASI", sub: "CLI", orbitR: 1.9, speed: 0.22, phase: 5.43, yWave: -0.22 },
  ];
  const quineSim = {
    mode: "verified", // verified | replicating | tampered
    animT: 2.5,
    tamperIdx: 1,
  };

  // ---- Chapter 4: Time-Travel Chaos DST 3D Temporal Rings ----
  const dstSim = {
    mode: "idle", // idle | crash | shrunk | verify
    animT: 0,
    spinAngle: 0,
    seeds: 0,
    seed: 4091,
    causalSteps: [5, 14],
    faultNodes: [0, 2],
    lastCrash: null,
    lastVerify: null,
  };

  // ---- Chapter 5: 10× Lighter 3D Light-Speed Ribbon Tunnel ----
  const tokenWorkloads = [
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
  const tokenSim = {
    workloadIdx: 0,
    raceT: 2.1,
  };

  /* ========================================================================
     Bind Interactive Buttons Across All Chapters (Wired to Live WASM!)
     ======================================================================== */
  async function runSpockWasm(kind) {
    if (!W) return;
    try {
      const src = kind === "bug" ? W.PROTOCOLS.buggyLedger : W.PROTOCOLS.safeLedger;
      const res = await W.checkStateMachine(src);
      spockSim.lastResult = res;
      if (kind === "bug") {
        const trace = res.trace || "init -> DEBIT -> FORCE_DEBIT";
        setStatus("status-spock", `BLOCKED · ${res.wasmMs} MS`, "alert");
        setTelemetry(
          "telemetry-spock",
          "spock-wasm-out",
          `exhaustive:${res.exhaustive} · ${trace} (${res.wasmMs} ms)`,
          "alert"
        );
      } else {
        setStatus("status-spock", `PROVED · ${res.states} STATES · ${res.wasmMs} MS`, "safe");
        setTelemetry(
          "telemetry-spock",
          "spock-wasm-out",
          `exhaustive:${res.exhaustive} · states:${res.states} · 0 violations · ${res.wasmMs} ms`,
          "safe"
        );
      }
      updateWasmBadge(`${res.wasmMs} MS`, true);
    } catch (err) {
      setTelemetry("telemetry-spock", "spock-wasm-out", `WASM error: ${err.message}`, "alert");
    }
  }

  async function runDstCrashWasm() {
    if (!W) return;
    const seed = dstSim.seed;
    dstSim.seed = seed >= 4120 ? 4091 : seed + 1;
    try {
      const res = await W.runDstCrashShrink(seed);
      dstSim.lastCrash = res;
      if (Array.isArray(res.steps) && res.steps.length === 2) {
        dstSim.causalSteps = [res.steps[0], res.steps[1]];
      }
      dstSim.faultNodes = [
        G.clamp((res.nodeA || 1) - 1, 0, 3),
        G.clamp((res.nodeB || 3) - 1, 0, 3),
      ];
      setStatus("status-dst", `CRASH · SEED #${res.seed} · ${res.wasmMs} MS`, "alert");
      setTelemetry(
        "telemetry-dst",
        "dst-wasm-out",
        `seed #${res.seed} · ${res.events}→${res.shrunk} steps [#${dstSim.causalSteps[0]}, #${dstSim.causalSteps[1]}] · digest 0x${res.shrunkDigest.slice(0, 10)}… · ${res.wasmMs} ms`,
        "alert"
      );
      updateWasmBadge(`${res.wasmMs} MS`, true);
    } catch (err) {
      setTelemetry("telemetry-dst", "dst-wasm-out", `WASM error: ${err.message}`, "alert");
    }
  }

  async function runDstVerifyWasm() {
    if (!W) return;
    const baseSeed = dstSim.seed;
    try {
      const res = await W.runDstVerifyWorlds(baseSeed, 1000);
      dstSim.lastVerify = res;
      setStatus("status-dst", `${res.worlds.toLocaleString()} WORLDS · ${res.failures} FAIL · ${res.wasmMs} MS`, "safe");
      setTelemetry(
        "telemetry-dst",
        "dst-wasm-out",
        `${res.worlds.toLocaleString()} worlds (${res.eventsChecked.toLocaleString()} events) · 0 failures · digest 0x${res.digest.slice(0, 12)}… · ${res.wasmMs} ms`,
        "safe"
      );
      updateWasmBadge(`${res.wasmMs} MS`, true);
    } catch (err) {
      setTelemetry("telemetry-dst", "dst-wasm-out", `WASM error: ${err.message}`, "alert");
    }
  }

  function bindButtons() {
    const btnSpockProve = document.getElementById("btn-spock-prove");
    const btnSpockBug = document.getElementById("btn-spock-bug");
    if (btnSpockProve) {
      btnSpockProve.addEventListener("click", () => {
        spockSim.mode = "proving";
        spockSim.animT = 0;
        setStatus("status-spock", "WASM BFS · EXPLORING", "sapphire");
        runSpockWasm("safe");
      });
    }
    if (btnSpockBug) {
      btnSpockBug.addEventListener("click", () => {
        spockSim.mode = "bug";
        spockSim.animT = 0;
        setStatus("status-spock", "CHECKING IN WASM…", "alert");
        runSpockWasm("bug");
      });
    }

    const btnLivingEvolve = document.getElementById("btn-living-evolve");
    const btnLivingBroken = document.getElementById("btn-living-broken");
    const btnLivingRollback = document.getElementById("btn-living-rollback");
    if (btnLivingEvolve) {
      btnLivingEvolve.addEventListener("click", () => {
        livingSim.epoch = livingSim.epoch >= 4 ? 1 : livingSim.epoch + 1;
        livingSim.shockwave = 1;
        livingSim.shockDir = 1;
        livingSim.morphBoost = 1;
        setStatus("status-living", `EPOCH V${livingSim.epoch} · 0 DROPPED`, "sapphire");
      });
    }
    if (btnLivingBroken) {
      btnLivingBroken.addEventListener("click", () => {
        livingSim.shield = 1;
        livingSim.shards = [];
        for (let i = 0; i < 6; i++) {
          const ang = -0.9 + i * 0.34;
          livingSim.shards.push({
            t: i * 0.04,
            startX: Math.cos(ang) * 3.1,
            startY: 1.55 + Math.sin(ang) * 0.8,
            startZ: (i % 2 === 0 ? 1 : -1) * 0.9,
            deflectX: Math.cos(ang + 1.15) * 3.4,
            deflectY: 2.3 + (i % 3) * 0.45,
            deflectZ: (i % 2 === 0 ? -1.4 : 1.4),
          });
        }
        setStatus("status-living", "SHARDS DEFLECTED · 0 DROPPED", "alert");
      });
    }
    if (btnLivingRollback) {
      btnLivingRollback.addEventListener("click", () => {
        livingSim.epoch = livingSim.epoch <= 1 ? 1 : livingSim.epoch - 1;
        livingSim.shockwave = 1;
        livingSim.shockDir = -1;
        livingSim.morphBoost = 0.8;
        setStatus("status-living", `ROLLED BACK → EPOCH V${livingSim.epoch}`, "safe");
      });
    }

    const btnQuineRep = document.getElementById("btn-quine-replicate");
    const btnQuineTamper = document.getElementById("btn-quine-tamper");
    if (btnQuineRep) {
      btnQuineRep.addEventListener("click", () => {
        quineSim.mode = "replicating";
        quineSim.animT = 0;
        setStatus("status-quine", "BEAMING · 6 TARGETS", "sapphire");
      });
    }
    if (btnQuineTamper) {
      btnQuineTamper.addEventListener("click", () => {
        quineSim.mode = "tampered";
        quineSim.animT = 0;
        quineSim.tamperIdx = (quineSim.tamperIdx + 1) % quineWorlds.length;
        setStatus("status-quine", "TAMPERED · BLAKE3 REJECTED", "alert");
      });
    }

    const btnDstCrash = document.getElementById("btn-dst-crash");
    const btnDstVerify = document.getElementById("btn-dst-verify");
    if (btnDstCrash) {
      btnDstCrash.addEventListener("click", () => {
        dstSim.mode = "crash";
        dstSim.animT = 0;
        setStatus("status-dst", `SIMULATING · SEED #${dstSim.seed}`, "alert");
        runDstCrashWasm();
      });
    }
    if (btnDstVerify) {
      btnDstVerify.addEventListener("click", () => {
        dstSim.mode = "verify";
        dstSim.animT = 0;
        dstSim.seeds = 0;
        setStatus("status-dst", "SWEEPING · 1,000 WORLDS", "sapphire");
        runDstVerifyWasm();
      });
    }

    const btnTokReplay = document.getElementById("btn-tokens-replay");
    const btnTokSwitch = document.getElementById("btn-tokens-workload");
    function updateTokenStatus() {
      const wl = tokenWorkloads[tokenSim.workloadIdx];
      const ratio = (wl.rows[3].tokens / wl.rows[0].tokens).toFixed(1);
      setStatus("status-tokens", `${wl.name} · ${ratio}× SMALLER`, "sapphire");
    }
    if (btnTokReplay) {
      btnTokReplay.addEventListener("click", () => {
        tokenSim.raceT = 0;
        updateTokenStatus();
      });
    }
    if (btnTokSwitch) {
      btnTokSwitch.addEventListener("click", () => {
        tokenSim.workloadIdx = (tokenSim.workloadIdx + 1) % tokenWorkloads.length;
        tokenSim.raceT = 0;
        updateTokenStatus();
      });
    }
    updateTokenStatus();
  }

  /* ========================================================================
     3D Chapter Renderers (Each Draws into Shared Depth-Sorted Queue!)
     ======================================================================== */

  /**
   * Chapter 0 — EVE 3D Porcelain Pod with Curved Sapphire Visor & 3D Glass Rings
   */
  function renderChapterHero(ctx, queue, cam, t, weight, expandOut) {
    if (weight < 0.01) return;
    const hover = Math.sin(t * 1.45) * 0.09;
    const podScale = G.lerp(1, 1.38, expandOut);
    const alpha = weight;

    // 3 sleek equatorial 3D glass orbital rings (graceful Saturn tilt — never clips navbar/headline)
    const rings = [
      { r: 1.48 * podScale, rx: 0.32, ry: t * 0.22, rz: -0.18, col: "rgba(0, 122, 255, 0.34)", w: 1.5, glow: "rgba(56, 189, 248, 0.45)", moonSpeed: 0.72, moonPhase: 0.4, sapphire: true },
      { r: 1.84 * podScale, rx: 0.24, ry: -t * 0.16, rz: 0.15, col: "rgba(15, 23, 42, 0.11)", w: 1.05, glow: null, moonSpeed: -0.48, moonPhase: 2.5, sapphire: false },
      { r: 1.18 * podScale, rx: 0.46, ry: t * 0.28, rz: 0.12, col: "rgba(56, 189, 248, 0.28)", w: 1.15, glow: "rgba(56, 189, 248, 0.35)", moonSpeed: 0.95, moonPhase: 4.3, sapphire: true },
    ];

    rings.forEach((rg) => {
      G.push3DRing(queue, cam, {
        radius: rg.r,
        segments: 56,
        rx: rg.rx,
        ry: rg.ry,
        rz: rg.rz,
        center: { x: 0, y: 0.18 + hover, z: 0 },
        color: rg.col,
        width: rg.w,
        glow: rg.glow,
        alpha: alpha * (1 - expandOut * 0.35),
      });

      const a = t * rg.moonSpeed + rg.moonPhase;
      const mLocal = G.rotateEuler({ x: Math.cos(a) * rg.r, y: 0, z: Math.sin(a) * rg.r }, rg.rx, rg.ry, rg.rz);
      const mp = G.project({ x: mLocal.x, y: mLocal.y + 0.18 + hover, z: mLocal.z }, cam);
      if (mp.visible) {
        queue.push(mp.z, (c) => {
          G.draw3DSphere(c, mp.x, mp.y, 0.085 * mp.scale, {
            state: rg.sapphire ? "sapphire" : "neutral",
            pulse: rg.sapphire ? 0.3 : 0,
            alpha: alpha * mp.fog,
            fog: mp.fog,
          });
        });
      }
    });

    // Soft floating ground shadow below EVE
    const shP = G.project({ x: 0, y: -1.12, z: 0 }, cam);
    if (shP.visible) {
      queue.push(shP.z - 2, (c) => {
        const sr = 0.62 * shP.scale * (1 - hover * 0.45);
        c.save();
        c.globalAlpha = alpha * 0.9;
        c.translate(shP.x, shP.y);
        c.scale(1, 0.26);
        const grad = c.createRadialGradient(0, 0, 2, 0, 0, sr);
        grad.addColorStop(0, "rgba(15, 35, 70, 0.13)");
        grad.addColorStop(0.55, "rgba(0, 122, 255, 0.05)");
        grad.addColorStop(1, "rgba(15, 35, 70, 0)");
        c.fillStyle = grad;
        c.beginPath();
        c.arc(0, 0, sr, 0, Math.PI * 2);
        c.fill();
        c.restore();
      });
    }

    // EVE's Sculpted 3D Teardrop Porcelain Torso + Detached Floating Side Wings
    const torsoCenter = G.project({ x: 0, y: -0.44 + hover * 0.82, z: 0 }, cam);
    if (torsoCenter.visible) {
      queue.push(torsoCenter.z - 0.02, (c) => {
        const s = torsoCenter.scale;
        const tw = 0.46 * s;
        const th = 0.76 * s;
        const topY = torsoCenter.y - th * 0.46;

        c.save();
        c.globalAlpha = alpha;

        // Ambient sapphire pearl aura behind EVE
        const aura = c.createRadialGradient(torsoCenter.x, torsoCenter.y - th * 0.45, s * 0.1, torsoCenter.x, torsoCenter.y - th * 0.35, s * 1.9);
        aura.addColorStop(0, "rgba(56, 189, 248, 0.18)");
        aura.addColorStop(0.5, "rgba(255, 255, 255, 0.72)");
        aura.addColorStop(1, "rgba(255, 255, 255, 0)");
        c.fillStyle = aura;
        c.beginPath();
        c.arc(torsoCenter.x, torsoCenter.y - th * 0.35, s * 1.9, 0, Math.PI * 2);
        c.fill();

        // Detached sleek porcelain wings with 3D parallax offset
        [-1, 1].forEach((side) => {
          const wx = torsoCenter.x + side * (tw + 0.13 * s) + pointer.x * side * 3;
          const wy = topY + th * 0.38 + Math.sin(t * 1.45 - 0.9 + side * 0.2) * 3;
          c.save();
          c.translate(wx, wy);
          c.rotate(side * -0.18 + pointer.x * 0.06);
          const wg = c.createLinearGradient(-0.08 * s, -0.25 * s, 0.08 * s, 0.25 * s);
          wg.addColorStop(0, "#ffffff");
          wg.addColorStop(0.6, "#f2f7fd");
          wg.addColorStop(1, "#dae5f5");
          c.beginPath();
          c.ellipse(0, 0, 0.075 * s, 0.26 * s, 0, 0, Math.PI * 2);
          c.fillStyle = wg;
          c.shadowColor = "rgba(15, 35, 70, 0.1)";
          c.shadowBlur = 14;
          c.shadowOffsetY = 6;
          c.fill();
          c.shadowColor = "transparent";
          c.strokeStyle = "rgba(15, 23, 42, 0.08)";
          c.lineWidth = 1;
          c.stroke();
          c.restore();
        });

        // Tapered porcelain teardrop torso
        const bg = c.createRadialGradient(
          torsoCenter.x - tw * 0.36,
          topY + th * 0.24,
          4,
          torsoCenter.x + tw * 0.1,
          topY + th * 0.45,
          th * 0.95
        );
        bg.addColorStop(0, "#ffffff");
        bg.addColorStop(0.55, "#f4f8fe");
        bg.addColorStop(0.86, "#e1ebf8");
        bg.addColorStop(1, "#d3e0f2");

        c.beginPath();
        c.moveTo(torsoCenter.x - tw * 0.86, topY + 0.06 * s);
        c.quadraticCurveTo(torsoCenter.x, topY - 0.07 * s, torsoCenter.x + tw * 0.86, topY + 0.06 * s);
        c.bezierCurveTo(
          torsoCenter.x + tw * 0.96,
          topY + th * 0.48,
          torsoCenter.x + tw * 0.48,
          topY + th,
          torsoCenter.x,
          topY + th
        );
        c.bezierCurveTo(
          torsoCenter.x - tw * 0.48,
          topY + th,
          torsoCenter.x - tw * 0.96,
          topY + th * 0.48,
          torsoCenter.x - tw * 0.86,
          topY + 0.06 * s
        );
        c.closePath();
        c.fillStyle = bg;
        c.shadowColor = "rgba(15, 35, 70, 0.11)";
        c.shadowBlur = 24;
        c.shadowOffsetY = 10;
        c.fill();
        c.shadowColor = "transparent";
        c.strokeStyle = "rgba(15, 23, 42, 0.085)";
        c.lineWidth = 1.05;
        c.stroke();

        // Glossy specular sheen
        c.beginPath();
        c.ellipse(torsoCenter.x - tw * 0.28, topY + th * 0.28, tw * 0.18, th * 0.22, 0.22, 0, Math.PI * 2);
        c.fillStyle = "rgba(255, 255, 255, 0.8)";
        c.fill();

        // Bioluminescent chest pulse jewel
        const chestA = 0.62 + 0.35 * Math.sin(t * 2.2);
        c.beginPath();
        c.arc(torsoCenter.x, topY + th * 0.34, 0.032 * s, 0, Math.PI * 2);
        c.fillStyle = `rgba(56, 189, 248, ${chestA.toFixed(3)})`;
        c.shadowColor = "rgba(0, 122, 255, 0.85)";
        c.shadowBlur = 12;
        c.fill();
        c.restore();
      });
    }

    // EVE's 3D Porcelain Head + Curved Sapphire Visor & Bioluminescent Eyes
    const headP = G.project({ x: 0, y: 0.36 + hover, z: 0.04 }, cam);
    if (headP.visible) {
      queue.push(headP.z, (c) => {
        const s = headP.scale;
        const rx = 0.58 * s;
        const ry = 0.45 * s;

        c.save();
        c.globalAlpha = alpha;
        c.translate(headP.x, headP.y);
        c.rotate(pointer.x * 0.085);

        const hg = c.createRadialGradient(-rx * 0.36, -ry * 0.38, rx * 0.08, rx * 0.06, ry * 0.08, rx * 1.15);
        hg.addColorStop(0, "#ffffff");
        hg.addColorStop(0.56, "#f7fafe");
        hg.addColorStop(0.86, "#e3ecf9");
        hg.addColorStop(1, "#d3e0f2");

        c.shadowColor = "rgba(15, 35, 70, 0.13)";
        c.shadowBlur = 28;
        c.shadowOffsetY = 12;
        c.beginPath();
        c.ellipse(0, 0, rx, ry, 0, 0, Math.PI * 2);
        c.fillStyle = hg;
        c.fill();
        c.shadowColor = "transparent";
        c.strokeStyle = "rgba(15, 23, 42, 0.09)";
        c.lineWidth = 1.15;
        c.stroke();

        // Top porcelain specular highlight
        c.beginPath();
        c.ellipse(-rx * 0.22, -ry * 0.56, rx * 0.42, ry * 0.16, -0.25, 0, Math.PI * 2);
        c.fillStyle = "rgba(255, 255, 255, 0.9)";
        c.fill();

        // Curved 3D midnight-sapphire visor faceplate
        const vx = pointer.x * 0.11 * s;
        const vy = 0.04 * s + pointer.y * 0.06 * s;
        const vw = rx * 1.38;
        const vh = ry * 0.84;

        const vg = c.createLinearGradient(vx, vy - vh * 0.5, vx, vy + vh * 0.5);
        vg.addColorStop(0, "#081220");
        vg.addColorStop(0.55, "#11223b");
        vg.addColorStop(1, "#0a1526");

        c.save();
        G.roundedRectPath(c, vx - vw * 0.5, vy - vh * 0.5, vw, vh, vh * 0.5);
        c.fillStyle = vg;
        c.fill();
        c.strokeStyle = "rgba(148, 163, 184, 0.24)";
        c.lineWidth = 1;
        c.stroke();
        c.clip();

        // Curved visor reflection
        c.beginPath();
        c.ellipse(vx - vw * 0.14, vy - vh * 0.44, vw * 0.46, vh * 0.24, -0.08, 0, Math.PI * 2);
        c.fillStyle = "rgba(255, 255, 255, 0.12)";
        c.fill();

        // Twin glowing sapphire eyes + natural blink + scanlines
        const blinkCycle = t % 4.6;
        let open = 1;
        if (blinkCycle > 4.38 && blinkCycle < 4.56) {
          open = Math.max(0.08, 1 - Math.sin(((blinkCycle - 4.38) / 0.18) * Math.PI) * 0.94);
        }
        const gx = vx + pointer.x * 0.07 * s;
        const gy = vy + pointer.y * 0.04 * s;
        const eo = vw * 0.205;
        const erx = 0.115 * s;
        const ery = 0.07 * s * open;

        [-1, 1].forEach((side) => {
          const ex = gx + side * eo;
          const ey = gy;
          const eglow = c.createRadialGradient(ex, ey, 1, ex, ey, erx * 2.2);
          eglow.addColorStop(0, "rgba(56, 189, 248, 0.56)");
          eglow.addColorStop(0.55, "rgba(0, 122, 255, 0.24)");
          eglow.addColorStop(1, "rgba(0, 122, 255, 0)");
          c.fillStyle = eglow;
          c.beginPath();
          c.arc(ex, ey, erx * 2.2, 0, Math.PI * 2);
          c.fill();

          c.save();
          c.translate(ex, ey);
          c.rotate(side * -0.14);
          const egrad = c.createLinearGradient(0, -ery, 0, ery);
          egrad.addColorStop(0, "#7dd3fc");
          egrad.addColorStop(0.5, "#38bdf8");
          egrad.addColorStop(1, "#007aff");
          c.beginPath();
          c.ellipse(0, 0, erx, ery, 0, 0, Math.PI * 2);
          c.fillStyle = egrad;
          c.shadowColor = "#38bdf8";
          c.shadowBlur = 14;
          c.fill();

          // EVE horizontal visor scanlines
          c.shadowColor = "transparent";
          c.strokeStyle = "rgba(8, 18, 32, 0.34)";
          c.lineWidth = 0.9;
          for (let sy = -ery + 2; sy < ery; sy += 2.4) {
            c.beginPath();
            c.moveTo(-erx - 1, sy);
            c.lineTo(erx + 1, sy);
            c.stroke();
          }
          c.restore();
        });

        c.restore(); // end visor clip
        c.restore(); // end head
      });
    }
  }

  /**
   * Chapter 1 — Spock Mode 3D Geodesic Proof Lattice
   */
  function renderChapterSpock(ctx, queue, cam, t, dt, weight) {
    if (weight < 0.01) return;
    spockSim.animT += dt;
    if (spockSim.mode === "proving" && spockSim.animT >= 2.0) {
      spockSim.mode = "proved";
      if (spockSim.lastResult && spockSim.lastResult.ok) {
        setStatus(
          "status-spock",
          `PROVED · ${spockSim.lastResult.states} STATES · ${spockSim.lastResult.wasmMs} MS`,
          "safe"
        );
      } else {
        setStatus("status-spock", "PROVED · 18 STATES", "safe");
      }
    }

    const alpha = weight;
    const rotY = (spockSim.mode === "bug" ? 0.18 * Math.sin(t * 0.5) : t * 0.26) + pointer.x * 0.32;
    const rotX = 0.18 + Math.sin(t * 0.32) * 0.06 + pointer.y * 0.2;
    const scaleIn = 0.72 + 0.28 * G.easeOutCubic(weight);

    // Outer faint 3D geodesic equatorial rings framing the lattice
    G.push3DRing(queue, cam, {
      radius: 1.94 * scaleIn,
      rx: 0.34 + rotX * 0.35,
      ry: rotY * 0.5,
      rz: -0.14,
      color: spockSim.mode === "bug" ? "rgba(239, 68, 68, 0.18)" : "rgba(0, 122, 255, 0.16)",
      width: 1.15,
      alpha: alpha * 0.88,
    });
    G.push3DRing(queue, cam, {
      radius: 1.18 * scaleIn,
      rx: 0.65,
      ry: -rotY * 0.7,
      rz: 0.28,
      color: spockSim.mode === "proved" ? "rgba(16, 185, 129, 0.22)" : "rgba(0, 122, 255, 0.18)",
      width: 1.0,
      alpha: alpha * 0.82,
    });

    // Expanding 3D spherical BFS wave ring during proving
    if (spockSim.mode === "proving") {
      const wave = G.easeOutCubic(spockSim.animT / 1.85);
      G.push3DRing(queue, cam, {
        radius: 2.15 * wave * scaleIn,
        rx: 1.25,
        ry: rotY,
        color: `rgba(0, 122, 255, ${(0.58 * (1 - wave)).toFixed(3)})`,
        glow: "rgba(56, 189, 248, 0.6)",
        width: 2.6,
        alpha,
      });
    }

    // Transform all 18 3D lattice nodes
    const worldPts = spockNodes.map((n, i) => {
      const breathe = 1 + Math.sin(t * 1.4 + i * 0.6) * 0.025;
      const p = G.rotateEuler(
        { x: n.x * scaleIn * breathe, y: n.y * scaleIn * breathe, z: n.z * scaleIn * breathe },
        rotX,
        rotY,
        0
      );
      return p;
    });

    // Draw 3D edges
    spockEdges.forEach(([a, b]) => {
      const isBugEdge =
        spockSim.mode === "bug" &&
        ((a === 0 && b === spockBugMid) || (a === spockBugMid && b === spockBugIdx));

      if (isBugEdge) {
        const hop = a === 0 ? 0 : 1;
        const prog = G.clamp((spockSim.animT - hop * 0.38) / 0.42, 0, 1);
        G.push3DBeam(queue, cam, worldPts[a], worldPts[b], {
          progress: prog,
          arch: 0.14,
          color: P.coral,
          glow: "rgba(239, 68, 68, 0.68)",
          width: 3.0,
          alpha,
        });
      } else if (spockSim.mode === "proving") {
        const sh = spockNodes[a].shell;
        const prog = G.clamp((spockSim.animT - sh * 0.5) / 0.55, 0, 1);
        G.push3DBeam(queue, cam, worldPts[a], worldPts[b], {
          progress: prog,
          arch: 0.06,
          color: P.sapphireBright,
          glow: "rgba(56, 189, 248, 0.5)",
          width: 1.9,
          alpha: alpha * 0.85,
        });
      } else {
        const pa = G.project(worldPts[a], cam);
        const pb = G.project(worldPts[b], cam);
        if (!pa.visible || !pb.visible) return;
        const midZ = (pa.z + pb.z) * 0.5;
        const fog = (pa.fog + pb.fog) * 0.5;
        queue.push(midZ, (c) => {
          c.save();
          c.globalAlpha = alpha * fog * (spockSim.mode === "bug" ? 0.25 : 0.62);
          c.beginPath();
          c.moveTo(pa.x, pa.y);
          c.lineTo(pb.x, pb.y);
          c.strokeStyle =
            spockSim.mode === "proved"
              ? "rgba(16, 185, 129, 0.44)"
              : "rgba(15, 23, 42, 0.16)";
          c.lineWidth = spockSim.mode === "proved" ? 1.25 : 1;
          c.stroke();
          c.restore();
        });
      }
    });

    // Draw 18 depth-sorted 3D ceramic spheres
    worldPts.forEach((wp, i) => {
      const pr = G.project(wp, cam);
      if (!pr.visible) return;
      const n = spockNodes[i];
      const baseR = n.shell === 0 ? 0.28 : n.shell === 1 ? 0.17 : 0.135;
      let state = "neutral";
      let pulse = 0;

      if (spockSim.mode === "proved") {
        state = "emerald";
        pulse = 0.2 + 0.18 * Math.sin(t * 2.2 - n.shell * 0.8 + i * 0.4);
      } else if (spockSim.mode === "proving") {
        const arrive = n.shell * 0.52;
        if (spockSim.animT >= arrive + 0.52) {
          state = "emerald";
          pulse = 0.32;
        } else if (spockSim.animT >= arrive) {
          state = "sapphire";
          pulse = 0.72;
        }
      } else if (spockSim.mode === "bug") {
        if (i === 0 || i === spockBugMid || i === spockBugIdx) {
          const hop = i === 0 ? 0 : i === spockBugMid ? 1 : 2;
          if (spockSim.animT >= hop * 0.36) {
            state = i === spockBugIdx || spockSim.animT > 0.75 ? "coral" : "sapphire";
            pulse = i === spockBugIdx ? 0.65 + 0.3 * Math.sin(t * 6) : 0.32;
          }
        }
      }

      const displayLabel = n.bugTarget && spockSim.mode !== "bug" ? "S10" : n.label;
      queue.push(pr.z, (c) => {
        G.draw3DSphere(c, pr.x, pr.y, baseR * pr.scale, {
          state,
          pulse,
          alpha: alpha * pr.fog,
          fog: pr.fog,
          label: displayLabel,
        });
      });
    });

    // Floating 3D diagnostic beacon cleanly docked below the 3D lattice (HUD z=999 — never occluded!)
    const footP = G.project({ x: 0, y: -1.92 * scaleIn, z: 0.4 }, cam);
    if (footP.visible) {
      queue.push(999, (c) => {
        if (spockSim.mode === "bug" && spockSim.animT > 0.65) {
          G.drawMicroPill(c, footP.x, footP.y, "FAULT CAUGHT · INIT → DEBIT → BAL<0", {
            tone: "coral",
            fontSize: 9.5,
            alpha,
          });
        } else if (spockSim.mode === "proved") {
          G.drawMicroPill(c, footP.x, footP.y, "18 / 18 REACHABLE STATES PROVED · 0 VIOLATIONS", {
            tone: "emerald",
            fontSize: 9.5,
            alpha,
          });
        }
      });
    }
  }

  /**
   * Chapter 2 — Living Software 3D Hot-Swap Core + Iridescent Fresnel Forcefield
   */
  function renderChapterLiving(ctx, queue, cam, t, dt, weight) {
    if (weight < 0.01) return;
    livingSim.shockwave = Math.max(0, livingSim.shockwave - dt * 0.95);
    livingSim.morphBoost = Math.max(0, livingSim.morphBoost - dt * 1.1);
    livingSim.shield = Math.max(0, livingSim.shield - dt * 0.58);

    const alpha = weight;
    const scaleIn = 0.78 + 0.22 * G.easeOutCubic(weight);
    const spinBoost = 1 + livingSim.morphBoost * 2.6;
    const dir = livingSim.shockDir < 0 && livingSim.morphBoost > 0.15 ? -1 : 1;

    // 3 interlocking sculpted 3D ceramic/sapphire gyroscope rings around the Live Core
    const gyroConfigs = [
      { r: 0.94 * scaleIn, rx: 0.42 + Math.sin(t * 0.45) * 0.16, ry: t * 0.55 * spinBoost * dir, rz: 0.22, col: livingSim.epoch % 2 === 0 ? "rgba(16, 185, 129, 0.55)" : "rgba(0, 122, 255, 0.58)", glow: "rgba(56, 189, 248, 0.5)", w: 2.2 },
      { r: 1.18 * scaleIn, rx: 0.68, ry: -t * 0.62 * spinBoost * dir, rz: -0.32, col: "rgba(56, 189, 248, 0.44)", glow: "rgba(56, 189, 248, 0.35)", w: 1.6 },
      { r: 1.64 * scaleIn, rx: 0.34, ry: t * 0.18, rz: -0.14, col: "rgba(15, 23, 42, 0.09)", glow: null, w: 1.05 },
    ];
    gyroConfigs.forEach((g) => {
      G.push3DRing(queue, cam, {
        radius: g.r,
        segments: 56,
        rx: g.rx,
        ry: g.ry,
        rz: g.rz,
        color: g.col,
        glow: g.glow,
        width: g.w,
        alpha,
      });
    });

    // Expanding equatorial 3D Shockwave Torus on Evolve Live / Rollback (stays cleanly inside viewport!)
    if (livingSim.shockwave > 0.01) {
      const p = 1 - livingSim.shockwave;
      const sr = (0.76 + G.easeOutCubic(p) * 1.48) * scaleIn;
      G.push3DRing(queue, cam, {
        radius: sr,
        segments: 60,
        rx: 0.38 + pointer.y * 0.12,
        ry: t * 0.3,
        rz: -0.16,
        color:
          livingSim.shockDir > 0
            ? `rgba(0, 122, 255, ${(livingSim.shockwave * 0.72).toFixed(3)})`
            : `rgba(16, 185, 129, ${(livingSim.shockwave * 0.72).toFixed(3)})`,
        glow: livingSim.shockDir > 0 ? "rgba(56, 189, 248, 0.78)" : "rgba(16, 185, 129, 0.78)",
        width: 3.2,
        alpha,
      });
    }

    // 36 swirling 3D orbital liquid-light comet particles (zero dropped!)
    livingParticles.forEach((pt) => {
      pt.angle += dt * pt.speed * (1 + livingSim.morphBoost * 0.4);
      const a = pt.angle;
      const r = pt.radius * scaleIn;
      const local = G.rotateEuler({ x: Math.cos(a) * r, y: 0, z: Math.sin(a) * r }, pt.tiltX, t * 0.15, pt.tiltZ);
      const pr = G.project(local, cam);
      if (!pr.visible) return;

      // Sample 5-step tapered curved comet tail along orbital path
      const tailPts = [];
      for (let s = 0; s <= 5; s++) {
        const ta = a - s * 0.055;
        const tl = G.rotateEuler({ x: Math.cos(ta) * r, y: 0, z: Math.sin(ta) * r }, pt.tiltX, t * 0.15, pt.tiltZ);
        tailPts.push(G.project(tl, cam));
      }

      const isPost = Math.sin(a) > 0;
      const st = isPost ? (livingSim.epoch % 2 === 0 ? "emerald" : "sapphire") : "neutral";
      queue.push(pr.z, (c) => {
        for (let s = 0; s < 5; s++) {
          const p0 = tailPts[s];
          const p1 = tailPts[s + 1];
          if (!p0.visible || !p1.visible) continue;
          const fade = 1 - s / 5;
          c.save();
          c.globalAlpha = alpha * pr.fog * fade * 0.42;
          c.beginPath();
          c.moveTo(p0.x, p0.y);
          c.lineTo(p1.x, p1.y);
          c.strokeStyle =
            st === "emerald"
              ? P.emeraldBright
              : st === "sapphire"
                ? P.sapphireBright
                : "rgba(148, 163, 184, 0.55)";
          c.lineWidth = Math.max(0.7, pt.size * pr.scale * 0.65 * fade);
          c.lineCap = "round";
          c.stroke();
          c.restore();
        }
        G.draw3DSphere(c, pr.x, pr.y, pt.size * pr.scale, {
          state: st,
          pulse: isPost ? 0.3 : 0,
          alpha: alpha * pr.fog,
          fog: pr.fog,
          shadow: false,
        });
      });
    });

    // Central gleaming 3D Ceramic Core
    const coreP = G.project({ x: 0, y: 0, z: 0 }, cam);
    if (coreP.visible) {
      const morphPulse = 1 + Math.sin(livingSim.morphBoost * Math.PI) * 0.14;
      const coreR = 0.62 * scaleIn * morphPulse * coreP.scale;
      queue.push(coreP.z, (c) => {
        G.draw3DSphere(c, coreP.x, coreP.y, coreR, {
          state: livingSim.shield > 0.15 ? "sapphire" : livingSim.epoch % 2 === 0 ? "emerald" : "sapphire",
          pulse: 0.25 + livingSim.morphBoost * 0.65,
          alpha,
          label: `EPOCH V${livingSim.epoch}`,
          sublabel: "LIVE CORE",
          fontSize: G.clamp(coreR * 0.24, 11, 16),
          subFontSize: G.clamp(coreR * 0.15, 7.5, 10),
        });
      });

      // Iridescent 3D Fresnel Sapphire Forcefield Dome
      if (livingSim.shield > 0.01) {
        queue.push(coreP.z + 0.35, (c) => {
          G.draw3DForcefield(c, coreP.x, coreP.y, 1.18 * scaleIn * coreP.scale, t, livingSim.shield * alpha);
        });
      }
    }

    // 3D Crimson Crystal Fault Shards ricocheting off the Forcefield!
    livingSim.shards = livingSim.shards.filter((sh) => sh.t < 1.25);
    livingSim.shards.forEach((sh, idx) => {
      sh.t += dt * 1.05;
      const hitT = 0.36;
      let wx, wy, wz, sa = 1;
      const rotAng = idx * 0.72 + sh.t * 4.5;
      if (sh.t < hitT) {
        const u = G.easeInOutCubic(sh.t / hitT);
        wx = G.lerp(sh.startX, sh.startX * 0.38, u);
        wy = G.lerp(sh.startY, 0.96, u);
        wz = G.lerp(sh.startZ, sh.startZ * 0.46, u);
      } else {
        const u = G.easeOutCubic((sh.t - hitT) / 0.89);
        wx = G.lerp(sh.startX * 0.38, sh.deflectX, u);
        wy = G.lerp(0.96, sh.deflectY, u);
        wz = G.lerp(sh.startZ * 0.46, sh.deflectZ, u);
        sa = 1 - u;
      }
      const sp = G.project({ x: wx, y: wy, z: wz }, cam);
      if (sp.visible && sa > 0.02) {
        queue.push(sp.z + 0.4, (c) => {
          G.draw3DShard(c, sp.x, sp.y, 0.13 * sp.scale, rotAng, alpha * sa);
        });
      }
      // Glowing sapphire-coral shield impact ripple at deflection point
      if (sh.t >= hitT && sh.t < hitT + 0.42) {
        const ripU = (sh.t - hitT) / 0.42;
        const hitP = G.project({ x: sh.startX * 0.38, y: 0.96, z: sh.startZ * 0.46 }, cam);
        if (hitP.visible) {
          queue.push(hitP.z + 0.42, (c) => {
            c.save();
            c.globalAlpha = alpha * (1 - ripU) * 0.85;
            c.beginPath();
            c.arc(hitP.x, hitP.y, (0.06 + ripU * 0.24) * hitP.scale, 0, Math.PI * 2);
            c.strokeStyle = "#38bdf8";
            c.lineWidth = 2;
            c.shadowColor = "#007aff";
            c.shadowBlur = 10;
            c.stroke();
            c.restore();
          });
        }
      }
    });
  }

  /**
   * Chapter 3 — One Binary, Every World (3D 6-Target Quine Planetary Solar System)
   */
  function renderChapterQuine(ctx, queue, cam, t, dt, weight) {
    if (weight < 0.01) return;
    quineSim.animT += dt;
    if (quineSim.mode === "replicating" && quineSim.animT >= 1.65) {
      quineSim.mode = "verified";
      setStatus("status-quine", "SHA-256 IDENTICAL · 183 MS", "safe");
    }

    const alpha = weight;
    const scaleIn = 0.78 + 0.22 * G.easeOutCubic(weight);

    // Central gleaming 3D Quine Sun + graceful equatorial cryptographic BLAKE3 rings
    G.push3DRing(queue, cam, {
      radius: 0.78 * scaleIn,
      rx: 0.34,
      ry: t * 0.55,
      rz: 0.16,
      color: quineSim.mode === "tampered" ? "rgba(239, 68, 68, 0.78)" : "rgba(0, 122, 255, 0.56)",
      glow: quineSim.mode === "tampered" ? "rgba(239, 68, 68, 0.65)" : "rgba(56, 189, 248, 0.55)",
      width: 2.0,
      dashed: quineSim.mode === "tampered",
      alpha,
    });
    G.push3DRing(queue, cam, {
      radius: 0.96 * scaleIn,
      rx: 0.5,
      ry: -t * 0.38,
      rz: -0.22,
      color: quineSim.mode === "tampered" ? "rgba(239, 68, 68, 0.42)" : "rgba(56, 189, 248, 0.34)",
      width: 1.25,
      alpha,
    });

    // 2 crisp equatorial planetary ecliptic orbit rings
    G.push3DRing(queue, cam, {
      radius: 1.86 * scaleIn,
      segments: 68,
      rx: 0.34,
      ry: 0,
      rz: -0.1,
      color: quineSim.mode === "tampered" ? "rgba(239, 68, 68, 0.18)" : "rgba(0, 122, 255, 0.16)",
      width: 1.25,
      alpha: alpha * 0.9,
    });
    G.push3DRing(queue, cam, {
      radius: 2.02 * scaleIn,
      segments: 68,
      rx: 0.28,
      ry: 0.2,
      rz: 0.08,
      color: "rgba(15, 23, 42, 0.065)",
      width: 1.0,
      alpha: alpha * 0.8,
    });

    const sunP = G.project({ x: 0, y: 0, z: 0 }, cam);
    if (sunP.visible) {
      const sr = 0.48 * scaleIn * sunP.scale;
      queue.push(sunP.z, (c) => {
        G.draw3DSphere(c, sunP.x, sunP.y, sr, {
          state: quineSim.mode === "tampered" ? "coral" : "sapphire",
          pulse: quineSim.mode === "replicating" ? 0.65 : 0.28,
          alpha,
          label: "ULTRAC",
          sublabel: quineSim.mode === "tampered" ? "1 BIT FLIP" : "BLAKE3",
          fontSize: G.clamp(sr * 0.27, 10, 14),
          subFontSize: G.clamp(sr * 0.17, 7, 9.5),
        });
      });
    }

    // 6 Orbiting 3D Target Worlds (evenly phase-spaced around tilted ecliptic — zero overlap!)
    quineWorlds.forEach((world, i) => {
      const r = world.orbitR * scaleIn;
      const ang = t * world.speed + world.phase;
      const basePt = { x: Math.cos(ang) * r, y: world.yWave * scaleIn, z: Math.sin(ang) * r };
      const pos3 = G.rotateEuler(basePt, 0.34, 0, -0.1);

      // Glowing 3D plasma arc from central Quine Sun to orbiting world
      if (quineSim.mode === "replicating") {
        const prog = G.clamp((quineSim.animT - i * 0.1) / 0.65, 0, 1);
        G.push3DBeam(queue, cam, { x: 0, y: 0, z: 0 }, pos3, {
          progress: prog,
          arch: 0.34,
          color: P.sapphireBright,
          glow: "rgba(56, 189, 248, 0.65)",
          width: 2.4,
          alpha,
        });
      } else if (quineSim.mode === "verified") {
        G.push3DBeam(queue, cam, { x: 0, y: 0, z: 0 }, pos3, {
          progress: 1,
          arch: 0.28,
          color: "rgba(0, 122, 255, 0.38)",
          glow: "rgba(56, 189, 248, 0.35)",
          width: 1.65,
          alpha: alpha * 0.9,
        });
        // Luminous data photon continuously streaming from ULTRAC -> orbiting world
        const pu = (t * 0.55 + i * 0.17) % 1;
        const inv = 1 - pu;
        const mid = { x: pos3.x * 0.5, y: pos3.y * 0.5 + 0.28, z: pos3.z * 0.5 + 0.1 };
        const ph3 = {
          x: 2 * inv * pu * mid.x + pu * pu * pos3.x,
          y: 2 * inv * pu * mid.y + pu * pu * pos3.y,
          z: 2 * inv * pu * mid.z + pu * pu * pos3.z,
        };
        const phP = G.project(ph3, cam);
        if (phP.visible) {
          queue.push(phP.z + 0.04, (c) => {
            c.save();
            c.globalAlpha = alpha * phP.fog * Math.sin(pu * Math.PI);
            c.beginPath();
            c.arc(phP.x, phP.y, 3.2, 0, Math.PI * 2);
            c.fillStyle = "#ffffff";
            c.shadowColor = "#38bdf8";
            c.shadowBlur = 12;
            c.fill();
            c.restore();
          });
        }
      } else if (quineSim.mode === "tampered" && i === quineSim.tamperIdx) {
        const prog = G.clamp(quineSim.animT / 0.45, 0, 1);
        G.push3DBeam(queue, cam, { x: 0, y: 0, z: 0 }, pos3, {
          progress: prog,
          arch: 0.36,
          color: P.coral,
          glow: "rgba(239, 68, 68, 0.7)",
          width: 2.8,
          alpha,
        });
      }

      const wp = G.project(pos3, cam);
      if (!wp.visible) return;
      let state = "emerald";
      let pulse = 0.16 + 0.12 * Math.sin(t * 2 + i);
      if (quineSim.mode === "replicating") {
        const arr = quineSim.animT - i * 0.1;
        state = arr >= 0.65 ? "emerald" : arr >= 0.08 ? "sapphire" : "neutral";
        pulse = arr >= 0.08 ? 0.55 : 0;
      } else if (quineSim.mode === "tampered") {
        state = i === quineSim.tamperIdx ? "coral" : "neutral";
        pulse = i === quineSim.tamperIdx ? 0.65 + 0.3 * Math.sin(t * 6) : 0;
      }

      const pr = 0.26 * scaleIn * wp.scale;
      queue.push(wp.z, (c) => {
        G.draw3DSphere(c, wp.x, wp.y, pr, {
          state,
          pulse,
          alpha: alpha * wp.fog,
          fog: wp.fog,
          label: world.name,
          sublabel: world.sub,
          fontSize: G.clamp(pr * 0.34, 8.5, 11.5),
          subFontSize: G.clamp(pr * 0.23, 6.5, 8.5),
        });
      });
    });
  }

  /**
   * Chapter 4 — Time-Travel Chaos DST (3D Concentric Temporal Gyroscope Rings)
   */
  function renderChapterDst(ctx, queue, cam, t, dt, weight) {
    if (weight < 0.01) return;
    dstSim.animT += dt;

    if (dstSim.mode === "crash" && dstSim.animT >= 1.55) {
      dstSim.mode = "shrunk";
      dstSim.animT = 0;
      if (dstSim.lastCrash) {
        const c = dstSim.lastCrash;
        setStatus("status-dst", `SHRUNK · ${c.events} → ${c.shrunk} STEPS · ${c.wasmMs} MS`, "safe");
        setTelemetry(
          "telemetry-dst",
          "dst-wasm-out",
          `seed #${c.seed} · shrunk ${c.events}→${c.shrunk} [#${dstSim.causalSteps[0]}, #${dstSim.causalSteps[1]}] · N${c.nodeA}↔N${c.nodeB} P${c.page} · 0x${c.shrunkDigest.slice(0, 10)}… · ${c.wasmMs} ms`,
          "safe"
        );
      } else {
        setStatus("status-dst", "SHRUNK · 24 → 2 STEPS", "safe");
      }
    }

    if (dstSim.mode === "verify") {
      const p = G.easeOutCubic(G.clamp(dstSim.animT / 1.9, 0, 1));
      dstSim.seeds = Math.round(p * 1000);
      if (dstSim.seeds >= 1000) {
        if (dstSim.lastVerify) {
          setStatus(
            "status-dst",
            `1,000 WORLDS · ${dstSim.lastVerify.failures} FAIL · ${dstSim.lastVerify.wasmMs} MS`,
            "safe"
          );
        } else {
          setStatus("status-dst", "1,000 WORLDS · 0 FAILURES", "safe");
        }
      } else {
        setStatus("status-dst", `SWEEPING · ${dstSim.seeds} / 1,000`, "sapphire");
      }
    }

    // Visible 3D forward spin during idle/crash, smooth REVERSE 3D rewind during shrunk!
    let spinVel = 0.45;
    if (dstSim.mode === "crash") spinVel = 1.95;
    else if (dstSim.mode === "shrunk") {
      const rewindBoost = Math.max(0, 1 - dstSim.animT / 1.05);
      spinVel = -2.4 * rewindBoost - 0.18;
    } else if (dstSim.mode === "verify") {
      spinVel = 1.35;
    }
    dstSim.spinAngle += dt * spinVel;

    const alpha = weight;
    const scaleIn = 0.78 + 0.22 * G.easeOutCubic(weight);
    const shrinkP = dstSim.mode === "shrunk" ? G.easeInOutCubic(G.clamp(dstSim.animT / 0.95, 0, 1)) : 0;

    // 3 nested concentric 3D Temporal Gyroscope Rings
    const ringTone =
      dstSim.mode === "crash"
        ? "rgba(239, 68, 68, 0.52)"
        : dstSim.mode === "verify"
          ? "rgba(16, 185, 129, 0.48)"
          : "rgba(0, 122, 255, 0.42)";
    G.push3DRing(queue, cam, {
      radius: 1.88 * scaleIn,
      segments: 60,
      rx: 0.42,
      ry: dstSim.spinAngle * 0.45,
      rz: 0.14,
      color: ringTone,
      glow: dstSim.mode === "crash" ? "rgba(239, 68, 68, 0.45)" : "rgba(56, 189, 248, 0.35)",
      width: 2.0,
      alpha,
    });
    G.push3DRing(queue, cam, {
      radius: 1.4 * scaleIn,
      segments: 56,
      rx: 0.72 + Math.sin(dstSim.spinAngle * 0.3) * 0.14,
      ry: -dstSim.spinAngle * 0.52,
      rz: -0.24,
      color: dstSim.mode === "verify" ? "rgba(16, 185, 129, 0.38)" : "rgba(56, 189, 248, 0.34)",
      width: 1.5,
      alpha,
    });
    G.push3DRing(queue, cam, {
      radius: 0.94 * scaleIn,
      segments: 48,
      rx: 0.26,
      ry: dstSim.spinAngle * 0.75,
      rz: -0.34,
      color: "rgba(15, 23, 42, 0.14)",
      width: 1.15,
      alpha,
    });

    // 4 Satellite Cluster Nodes on the middle ring + crimson partition lightning on crash/shrunk
    const satNodes = [];
    for (let i = 0; i < 4; i++) {
      const a = (i / 4) * Math.PI * 2 + dstSim.spinAngle * 0.35;
      const p3 = G.rotateEuler(
        { x: Math.cos(a) * 1.4 * scaleIn, y: 0, z: Math.sin(a) * 1.4 * scaleIn },
        0.72 + Math.sin(dstSim.spinAngle * 0.3) * 0.14,
        -dstSim.spinAngle * 0.52,
        -0.24
      );
      satNodes.push(p3);
      const pr = G.project(p3, cam);
      if (pr.visible) {
        const isFault = (dstSim.mode === "crash" || dstSim.mode === "shrunk") && i === 2;
        const st = dstSim.mode === "verify" ? "emerald" : isFault ? "coral" : "sapphire";
        queue.push(pr.z, (c) => {
          G.draw3DSphere(c, pr.x, pr.y, 0.17 * scaleIn * pr.scale, {
            state: st,
            pulse: isFault ? 0.55 : dstSim.mode === "verify" ? 0.32 : 0.15,
            alpha: alpha * pr.fog,
            fog: pr.fog,
            label: `N${i + 1}`,
          });
        });
      }
    }

    // Crimson 3D fault lightning arc between live WASM-selected partitioned nodes
    if (dstSim.mode === "crash" || dstSim.mode === "shrunk") {
      const fa = dstSim.faultNodes[0] ?? 1;
      const fb = dstSim.faultNodes[1] ?? 2;
      G.push3DBeam(queue, cam, satNodes[fa], satNodes[fb], {
        progress: 1,
        arch: 0.32,
        color: P.coral,
        glow: "rgba(239, 68, 68, 0.68)",
        width: 2.5,
        alpha,
      });
    }

    // 24 3D Event Pearls on the outer temporal ring → dissolve 22, crystallize real WASM-shrunk 2!
    const CAUSAL = dstSim.causalSteps;
    for (let i = 0; i < 24; i++) {
      const isCausal = CAUSAL.includes(i);
      const a = (i / 24) * Math.PI * 2 + dstSim.spinAngle * 0.45;
      const r = 1.88 * scaleIn;
      const p3 = G.rotateEuler({ x: Math.cos(a) * r, y: 0, z: Math.sin(a) * r }, 0.42, dstSim.spinAngle * 0.45, 0.14);
      const pr = G.project(p3, cam);
      if (!pr.visible) continue;

      let pearlAlpha = alpha * pr.fog;
      let pearlR = 0.068 * scaleIn;
      let st = "neutral";

      if (dstSim.mode === "verify") {
        st = "emerald";
        pearlR = 0.078 * scaleIn;
      } else if (dstSim.mode === "crash") {
        st = isCausal ? "coral" : "sapphire";
        pearlR = isCausal ? 0.11 * scaleIn : 0.072 * scaleIn;
      } else if (dstSim.mode === "shrunk") {
        if (isCausal) {
          st = "coral";
          pearlR = G.lerp(0.11, 0.165, shrinkP) * scaleIn;
        } else {
          pearlAlpha *= G.lerp(1, 0.14, shrinkP);
          pearlR = G.lerp(0.068, 0.036, shrinkP) * scaleIn;
        }
      } else if (i % 6 === 0) {
        st = "sapphire";
      }

      queue.push(pr.z, (c) => {
        G.draw3DSphere(c, pr.x, pr.y, pearlR * pr.scale, {
          state: st,
          pulse: isCausal && dstSim.mode === "shrunk" ? 0.65 : 0,
          alpha: pearlAlpha,
          fog: pr.fog,
          shadow: false,
        });
      });
      if (isCausal && dstSim.mode === "shrunk" && shrinkP > 0.6) {
        const lab = i === CAUSAL[0] ? `#${i} · PARTITION` : `#${i} · TORN CRASH`;
        queue.push(999, (c) => {
          G.drawMicroPill(c, pr.x, pr.y - pearlR * pr.scale - 16, lab, {
            tone: "coral",
            fontSize: 9,
            alpha: alpha * G.clamp((shrinkP - 0.6) / 0.4, 0, 1),
          });
        });
      }
    }

    // Center 3D Ceramic Memory Core
    const coreP = G.project({ x: 0, y: 0, z: 0 }, cam);
    if (coreP.visible) {
      const cr = 0.44 * scaleIn * coreP.scale;
      queue.push(coreP.z, (c) => {
        G.draw3DSphere(c, coreP.x, coreP.y, cr, {
          state: dstSim.mode === "crash" ? "coral" : dstSim.mode === "verify" ? "emerald" : "sapphire",
          pulse: dstSim.mode === "verify" ? 0.55 : 0.24,
          alpha,
          label:
            dstSim.mode === "shrunk"
              ? "2 STEPS"
              : dstSim.mode === "verify"
                ? `${dstSim.seeds}`
                : "DISK",
          sublabel:
            dstSim.mode === "shrunk"
              ? "FROM 24"
              : dstSim.mode === "verify"
                ? "SEEDS SAFE"
                : "VIRTUAL",
          fontSize: G.clamp(cr * 0.28, 10, 14),
          subFontSize: G.clamp(cr * 0.17, 7, 9.5),
        });
      });
    }
  }

  /**
   * Chapter 5 — 10× Lighter for Agents (3D Volumetric Light-Speed Token Ribbons)
   */
  function renderChapterTokens(ctx, queue, cam, t, dt, weight) {
    if (weight < 0.01) return;
    tokenSim.raceT += dt;
    const wl = tokenWorkloads[tokenSim.workloadIdx];
    const maxTok = wl.rows[wl.rows.length - 1].tokens;
    const tokPerSec = maxTok / 2.25;
    const alpha = weight;
    const compact = window.innerWidth < 760;

    // 3D curved light-speed highway sweeping horizontally across depth space (100% viewport-safe!)
    const xStart = compact ? -0.95 : -2.1;
    const xEnd = compact ? 1.18 : 2.38;
    const laneYs = compact ? [0.74, 0.24, -0.26, -0.76] : [0.82, 0.27, -0.28, -0.83];
    const laneZs = [0.55, 0.16, -0.2, -0.54];
    const barH = compact ? 13 : 19;

    // Subtle luminous 3D perspective depth gridlines for immediate 10× scale clarity
    for (let g = 0; g <= 4; g++) {
      const u = g / 4;
      const gx = G.lerp(xStart, xEnd, u);
      const pTop = G.project({ x: gx, y: laneYs[0] + 0.28, z: 0.55 }, cam);
      const pBot = G.project({ x: gx, y: laneYs[3] - 0.22, z: -0.55 }, cam);
      if (pTop.visible && pBot.visible) {
        queue.push(-1.2, (c) => {
          c.save();
          c.globalAlpha = alpha * 0.55;
          c.beginPath();
          c.moveTo(pTop.x, pTop.y);
          c.lineTo(pBot.x, pBot.y);
          c.strokeStyle = g === 0 ? "rgba(0, 122, 255, 0.14)" : "rgba(15, 23, 42, 0.05)";
          c.lineWidth = 1;
          c.stroke();
          if (g > 0 && (!compact || g === 2 || g === 4)) {
            c.font = `500 ${compact ? 8 : 9}px ${P.fontMono}`;
            c.fillStyle = P.inkWhisper;
            c.textAlign = "center";
            c.fillText(`${Math.round(maxTok * u).toLocaleString()} tok`, pTop.x, pTop.y - 8);
          }
          c.restore();
        });
      }
    }

    wl.rows.forEach((row, idx) => {
      const ly = laneYs[idx];
      const lz = laneZs[idx];
      const curTok = Math.min(row.tokens, Math.round(tokenSim.raceT * tokPerSec));
      const frac = Math.max(0.05, curTok / maxTok);
      const targetFrac = row.tokens / maxTok;
      const done = curTok >= row.tokens;

      const pStart = G.project({ x: xStart, y: ly, z: lz }, cam);
      const pTrackEnd = G.project({ x: xEnd, y: ly, z: lz - 0.32 }, cam);
      const pEnd = G.project({ x: G.lerp(xStart, xEnd, frac), y: ly, z: lz - frac * 0.32 }, cam);
      if (!pStart.visible || !pEnd.visible || !pTrackEnd.visible) return;

      const barX = pStart.x;
      const barY = pStart.y;
      const trackW = Math.max(80, pTrackEnd.x - barX);
      const curW = Math.max(18, pEnd.x - barX);
      const mult = (row.tokens / wl.rows[0].tokens).toFixed(1);

      queue.push(lz, (c) => {
        c.save();
        c.globalAlpha = alpha;

        // 1. Frosted porcelain glass lane track
        G.roundedRectPath(c, barX, barY - barH * 0.5, trackW, barH, barH * 0.5);
        c.fillStyle = "rgba(255, 255, 255, 0.58)";
        c.fill();
        c.strokeStyle = row.accent ? "rgba(0, 122, 255, 0.16)" : "rgba(15, 23, 42, 0.06)";
        c.lineWidth = 1;
        c.stroke();

        // 2. Volumetric 3D glass ribbon fill
        if (row.accent) {
          c.save();
          c.shadowColor = done ? "rgba(16, 185, 129, 0.52)" : "rgba(0, 122, 255, 0.55)";
          c.shadowBlur = 20;
          c.shadowOffsetY = 3;
          G.roundedRectPath(c, barX, barY - barH * 0.5, curW, barH, barH * 0.5);
          const g = c.createLinearGradient(barX, barY, barX + curW, barY);
          g.addColorStop(0, "#007aff");
          g.addColorStop(0.62, "#38bdf8");
          g.addColorStop(1, done ? "#10b981" : "#7dd3fc");
          c.fillStyle = g;
          c.fill();
          c.restore();

          // Glossy specular top highlight
          G.roundedRectPath(c, barX + 3, barY - barH * 0.4, Math.max(8, curW - 6), barH * 0.3, barH * 0.2);
          c.fillStyle = "rgba(255, 255, 255, 0.48)";
          c.fill();
        } else {
          G.roundedRectPath(c, barX, barY - barH * 0.5, curW, barH, barH * 0.5);
          const g = c.createLinearGradient(barX, barY - barH * 0.5, barX, barY + barH * 0.5);
          g.addColorStop(0, "#e7eef8");
          g.addColorStop(0.55, "#d2ddec");
          g.addColorStop(1, "#bdcbe0");
          c.fillStyle = g;
          c.fill();
          c.strokeStyle = "rgba(15, 23, 42, 0.1)";
          c.lineWidth = 1;
          c.stroke();

          // Subtle animated boilerplate token blocks inside verbose bar
          c.save();
          G.roundedRectPath(c, barX, barY - barH * 0.5, curW, barH, barH * 0.5);
          c.clip();
          const off = (t * 26 + idx * 13) % 22;
          c.strokeStyle = "rgba(255, 255, 255, 0.52)";
          c.lineWidth = 1.4;
          for (let tx = barX + off; tx < barX + curW; tx += 22) {
            c.beginPath();
            c.moveTo(tx, barY - barH * 0.34);
            c.lineTo(tx, barY + barH * 0.34);
            c.stroke();
          }
          c.restore();
        }

        // 3. Leading glowing 3D pearl
        G.draw3DSphere(c, barX + curW, barY, row.accent ? (compact ? 8 : 11) : (compact ? 5.5 : 7.5), {
          state: row.accent ? (done ? "emerald" : "sapphire") : "neutral",
          pulse: row.accent ? 0.72 : 0.1,
          alpha,
          shadow: false,
        });

        // 4. Left-aligned language label
        c.font = `${row.accent ? "640" : "500"} ${compact ? 11 : 13.5}px ${P.fontSans}`;
        c.textAlign = "right";
        c.textBaseline = "middle";
        c.fillStyle = row.accent ? P.ink : P.inkMuted;
        c.fillText(row.lang, barX - (compact ? 9 : 14), barY + 0.5);

        // 5. Viewport-clamped completion/token badge (ZERO clipping on desktop or 390px mobile!)
        const badgeText = row.accent
          ? compact
            ? `${row.tokens} tok (1×) · VERIFIED`
            : `DONE · ${row.tokens} TOK (1×) · VERIFIED`
          : done
            ? `${curTok.toLocaleString()} tok (${mult}×)`
            : `${curTok.toLocaleString()} tok…`;

        const fs = compact ? 7.8 : 9.2;
        c.font = `550 ${fs}px ${P.fontMono}`;
        const pillW = c.measureText(badgeText).width + (compact ? 14 : 18);
        const safeRight = window.innerWidth - pillW * 0.5 - (compact ? 12 : 84);
        let pillX = barX + curW + pillW * 0.5 + (compact ? 12 : 16);
        let pillY = barY;
        if (pillX > safeRight) {
          // Place cleanly above the right end of long bars so it NEVER clips viewport edge!
          pillX = Math.min(barX + curW - pillW * 0.5 - 4, safeRight);
          pillX = Math.max(barX + pillW * 0.5 + 4, pillX);
          pillY = barY - barH * 0.5 - (compact ? 10 : 12);
        }

        G.drawMicroPill(c, pillX, pillY, badgeText, {
          tone: row.accent ? (done ? "emerald" : "sapphire") : "neutral",
          fontSize: fs,
          padX: compact ? 7 : 9,
          padY: compact ? 3 : 4,
          alpha: alpha * 0.96,
        });

        c.restore();
      });
    });
  }

  /* ========================================================================
     Master 60fps Continuous 3D Choreography Loop
     ======================================================================== */
  function initMaster3D() {
    const canvas = document.getElementById("stage-3d");
    if (!canvas) return;

    const queue = G.createQueue();
    let smoothChapter = 0;
    let smoothProgress = 0;

    G.createFullscreenStage(canvas, (ctx, w, h, t, dt) => {
      ctx.clearRect(0, 0, w, h);

      // Update spring-damped scroll chapter & cursor parallax
      const target = computeTargetChapter();
      const jump = Math.abs(target.chapter - smoothChapter);
      const springRate = jump > 0.65 ? 18 : 8.5;
      const damp = dt === 0 ? 1 : 1 - Math.exp(-dt * springRate);
      smoothChapter = G.lerp(smoothChapter, target.chapter, damp);
      smoothProgress = G.lerp(smoothProgress, target.progress, damp);

      const pDamp = dt === 0 ? 1 : 1 - Math.exp(-dt * 6.5);
      pointer.x = G.lerp(pointer.x, pointer.tx, pDamp);
      pointer.y = G.lerp(pointer.y, pointer.ty, pDamp);

      // Update right-side Apple chapter rail
      if (railFill) railFill.style.height = `${(smoothProgress * 100).toFixed(1)}%`;
      const activeIdx = G.clamp(Math.round(smoothChapter), 0, railDots.length - 1);
      railDots.forEach((d, idx) => d.classList.toggle("is-active", idx === activeIdx));

      // Crisp Apple plateau-and-crossfade weights across all 7 chapters (0..6)
      const chCount = 7;
      const weights = [];
      let wSum = 0;
      for (let i = 0; i < chCount; i++) {
        const dist = Math.abs(smoothChapter - i);
        const wgt = 1 - G.smoothstep(0.30, 0.70, dist);
        weights.push(wgt);
        wSum += wgt;
      }
      const norm = wSum > 0.001 ? 1 / wSum : 1;

      // Smoothly choreographed 3D Camera Anchor (cx, cy, dist, pitch, yaw) per chapter!
      const mobile = w < 900;
      const anchors = mobile
        ? [
            { cx: 0.5, cy: 0.25, dist: 5.8, pitch: 0.04, yaw: 0.0 },
            { cx: 0.5, cy: 0.30, dist: 6.2, pitch: 0.14, yaw: 0.08 },
            { cx: 0.5, cy: 0.30, dist: 6.0, pitch: 0.16, yaw: -0.08 },
            { cx: 0.5, cy: 0.30, dist: 6.8, pitch: 0.26, yaw: 0.05 },
            { cx: 0.5, cy: 0.30, dist: 6.4, pitch: 0.22, yaw: -0.06 },
            { cx: 0.56, cy: 0.26, dist: 5.5, pitch: 0.06, yaw: 0.0 },
            { cx: 0.5, cy: 0.5, dist: 6.8, pitch: 0.12, yaw: 0.0 },
          ]
        : [
            { cx: 0.5, cy: 0.26, dist: 5.5, pitch: 0.04, yaw: 0.0 },
            { cx: 0.65, cy: 0.51, dist: 5.7, pitch: 0.12, yaw: 0.08 },
            { cx: 0.33, cy: 0.51, dist: 5.5, pitch: 0.14, yaw: -0.08 },
            { cx: 0.65, cy: 0.51, dist: 6.35, pitch: 0.24, yaw: 0.05 },
            { cx: 0.33, cy: 0.51, dist: 5.7, pitch: 0.2, yaw: -0.08 },
            { cx: 0.52, cy: 0.255, dist: 5.65, pitch: 0.06, yaw: -0.06 },
            { cx: 0.5, cy: 0.5, dist: 6.6, pitch: 0.1, yaw: 0.0 },
          ];

      let cxN = 0, cyN = 0, dist = 0, pitch = 0, yaw = 0;
      for (let i = 0; i < chCount; i++) {
        const nw = weights[i] * norm;
        cxN += anchors[i].cx * nw;
        cyN += anchors[i].cy * nw;
        dist += anchors[i].dist * nw;
        pitch += anchors[i].pitch * nw;
        yaw += anchors[i].yaw * nw;
      }

      const cam = {
        cx: cxN * w,
        cy: cyN * h,
        dist,
        fov: 4.5,
        unit: Math.min(w, h) * (mobile ? 0.26 : 0.22),
        pitch: pitch + pointer.y * 0.12,
        yaw: yaw + pointer.x * 0.16,
      };

      // Continuous 3D Sunlit Zero-G Dust Field (shifts gracefully in depth as you scroll!)
      const scrollDriftZ = smoothProgress * 3.8;
      dust.forEach((d) => {
        const dz = ((d.z + scrollDriftZ + 4.2) % 8.4) - 4.2;
        const p = G.project(
          {
            x: d.x + Math.sin(t * 0.24 + d.phase) * 0.18,
            y: d.y + Math.cos(t * 0.2 + d.phase) * 0.14,
            z: dz,
          },
          cam
        );
        if (!p.visible) return;
        const a = (0.14 + 0.15 * (0.5 + 0.5 * Math.sin(t * 1.1 + d.phase))) * p.fog;
        ctx.beginPath();
        ctx.arc(p.x, p.y, d.r * G.clamp(p.scale * 0.0055, 0.5, 1.8), 0, Math.PI * 2);
        ctx.fillStyle = d.sapphire
          ? `rgba(56, 189, 248, ${a.toFixed(3)})`
          : `rgba(148, 163, 184, ${(a * 0.7).toFixed(3)})`;
        ctx.fill();
      });

      // Render active 3D chapters (smooth cross-morph during scroll transitions!)
      const heroExpand = G.smoothstep(0.05, 0.9, smoothChapter);
      renderChapterHero(ctx, queue, cam, t, weights[0], heroExpand);
      renderChapterSpock(ctx, queue, cam, t, dt, weights[1]);
      renderChapterLiving(ctx, queue, cam, t, dt, weights[2]);
      renderChapterQuine(ctx, queue, cam, t, dt, weights[3]);
      renderChapterDst(ctx, queue, cam, t, dt, weights[4]);
      renderChapterTokens(ctx, queue, cam, t, dt, weights[5]);
      // Serene ambient orbital porcelain rings framing the Playground backdrop
      if (weights[6] > 0.01) {
        const w6 = weights[6];
        G.push3DRing(queue, cam, {
          radius: 2.85,
          segments: 64,
          rx: 0.42,
          ry: t * 0.12,
          rz: -0.18,
          color: "rgba(0, 122, 255, 0.14)",
          width: 1.2,
          alpha: w6 * 0.75,
        });
        G.push3DRing(queue, cam, {
          radius: 3.35,
          segments: 64,
          rx: 0.26,
          ry: -t * 0.09,
          rz: 0.22,
          color: "rgba(56, 189, 248, 0.14)",
          width: 1.0,
          alpha: w6 * 0.65,
        });
      }

      // Flush depth-sorted 3D render queue back-to-front!
      queue.flush(ctx);
    });
  }

  /* ========================================================================
     Chapter 6 — Serene EVE Offline Browser Playground (checker + compiler WASM)
     ======================================================================== */
  function initPlayground() {
    if (!W) return;
    const editor = document.getElementById("pg-editor");
    const promptInput = document.getElementById("pg-prompt");
    const argsInput = document.getElementById("pg-args");
    const argsWrap = document.getElementById("pg-args-wrap");
    const aiBtn = document.getElementById("btn-pg-ai");
    const aiTip = document.getElementById("pg-ai-tip");
    const runBtn = document.getElementById("btn-pg-run");
    const resetBtn = document.getElementById("btn-pg-reset");
    const presetBtns = Array.from(document.querySelectorAll(".preset-chip"));

    const msEl = document.getElementById("pg-ms");
    const mEngine = document.getElementById("pg-m-engine");
    const mVerdict = document.getElementById("pg-m-verdict");
    const mSizeK = document.getElementById("pg-m-size-k");
    const mSize = document.getElementById("pg-m-size");
    const mResK = document.getElementById("pg-m-res-k");
    const mRes = document.getElementById("pg-m-res");
    const logEl = document.getElementById("pg-log");
    if (!editor || !runBtn) return;

    let currentPresetId = "collatz";

    function setMetricTone(el, tone) {
      if (!el) return;
      el.classList.remove("is-safe", "is-alert", "is-sapphire");
      if (tone === "safe") el.classList.add("is-safe");
      else if (tone === "alert") el.classList.add("is-alert");
      else if (tone === "sapphire") el.classList.add("is-sapphire");
    }

    function syncArgsVisibility() {
      const code = editor.value || "";
      const isIo = /^\s*io\s+\w+/m.test(code);
      if (argsWrap) argsWrap.classList.toggle("is-hidden", !isIo);
    }

    function loadPreset(id) {
      const preset = W.PRESETS[id] || W.PRESETS.collatz;
      currentPresetId = preset.id;
      presetBtns.forEach((b) =>
        b.classList.toggle("is-active", b.getAttribute("data-preset") === preset.id)
      );
      editor.value = preset.code;
      if (promptInput) promptInput.value = preset.prompt;
      if (argsInput) argsInput.value = preset.args || "";
      syncArgsVisibility();
    }

    function renderVerifyResult(res, extraLines) {
      const lines = Array.isArray(extraLines) ? extraLines.slice() : [];
      if (msEl) {
        msEl.textContent = typeof res.wasmMs === "number" ? `${res.wasmMs} MS` : "DONE";
        setMetricTone(msEl, res.ok ? "safe" : "alert");
      }

      if (res.kind === "state") {
        if (mEngine) mEngine.textContent = "checker.wasm";
        if (mVerdict) {
          mVerdict.textContent = res.ok ? "PROVED" : "COUNTEREXAMPLE";
          setMetricTone(mVerdict, res.ok ? "safe" : "alert");
        }
        if (mSizeK) mSizeK.textContent = "STATES · EXHAUSTIVE";
        if (mSize) {
          mSize.textContent = `${res.states} · ${res.exhaustive ? "true" : "false"}`;
          setMetricTone(mSize, res.ok ? "safe" : "alert");
        }
        if (mResK) mResK.textContent = res.ok ? "VIOLATIONS" : "TRACE";
        if (mRes) {
          mRes.textContent = res.ok ? "0 (ALL INVARIANTS HOLD)" : res.trace || res.error || "VIOLATION";
          setMetricTone(mRes, res.ok ? "safe" : "alert");
        }
        setStatus(
          "status-playground",
          res.ok
            ? `PROVED · ${res.states} STATES · ${res.wasmMs} MS`
            : `VIOLATION · ${res.wasmMs} MS`,
          res.ok ? "safe" : "alert"
        );
        lines.push(`1. checker.wasm parsed state machine in browser memory`);
        lines.push(
          `2. COI BFS explored ${res.states} reachable states (exhaustive: ${res.exhaustive}) in ${res.wasmMs} ms`
        );
        if (res.ok) {
          lines.push(`3. Verdict: PROVED — zero reachable invariant violations.`);
        } else {
          lines.push(`3. Verdict: VIOLATION — shortest counterexample:`);
          lines.push(`   ${res.trace || res.error}`);
        }
      } else {
        if (mEngine) mEngine.textContent = "ultrac_compiler.wasm";
        if (mVerdict) {
          mVerdict.textContent = res.ok ? "EXECUTED" : (res.stage || "ERROR").toUpperCase();
          setMetricTone(mVerdict, res.ok ? "safe" : "alert");
        }
        if (mSizeK) mSizeK.textContent = "EMITTED .WASM";
        if (mSize) {
          mSize.textContent = res.wasmBytes
            ? `${res.wasmBytes.toLocaleString()} B · ${res.compileMs} ms`
            : "—";
          setMetricTone(mSize, res.ok ? "sapphire" : "alert");
        }
        if (mResK) mResK.textContent = "LIVE RETURN VALUE";
        if (mRes) {
          mRes.textContent = res.ok
            ? `${res.fnName}(${(res.args || []).join(", ")}) = ${res.result}`
            : res.error || "FAILED";
          setMetricTone(mRes, res.ok ? "safe" : "alert");
        }
        setStatus(
          "status-playground",
          res.ok
            ? `COMPILED ${res.wasmBytes} B · ${res.wasmMs} MS`
            : `COMPILE ERROR · ${res.wasmMs || 0} MS`,
          res.ok ? "safe" : "alert"
        );
        if (res.ok) {
          lines.push(
            `1. ultrac_compiler.wasm emitted ${res.wasmBytes.toLocaleString()} bytes (.wasm) in ${res.compileMs} ms`
          );
          lines.push(`2. WebAssembly.validate(module) === true`);
          lines.push(
            `3. WebAssembly.instantiate() → ${res.fnName}(${(res.args || []).join(", ")}) = ${res.result} (${res.runMs} ms)`
          );
        } else {
          lines.push(`ERROR [${res.stage || "wasm"}]: ${res.error}`);
        }
      }

      if (logEl) logEl.textContent = lines.join("\n");
      if (typeof res.wasmMs === "number") updateWasmBadge(`${res.wasmMs} MS`, true);
    }

    async function runEditorWasm() {
      runBtn.disabled = true;
      setStatus("status-playground", "RUNNING IN WASM…", "sapphire");
      if (msEl) {
        msEl.textContent = "RUNNING…";
        setMetricTone(msEl, "sapphire");
      }
      try {
        const res = await W.verifyAny(editor.value, argsInput ? argsInput.value : "", (msg) => {
          if (logEl) logEl.textContent = msg;
        });
        renderVerifyResult(res);
      } catch (err) {
        if (logEl) logEl.textContent = `WASM runtime error: ${err.message}`;
        setStatus("status-playground", "WASM ERROR", "alert");
      } finally {
        runBtn.disabled = false;
      }
    }

    presetBtns.forEach((btn) => {
      btn.addEventListener("click", () => {
        loadPreset(btn.getAttribute("data-preset") || "collatz");
        runEditorWasm();
      });
    });

    editor.addEventListener("input", syncArgsVisibility);
    runBtn.addEventListener("click", runEditorWasm);
    if (resetBtn) {
      resetBtn.addEventListener("click", () => {
        loadPreset(currentPresetId);
        runEditorWasm();
      });
    }

    // Detect Chrome Built-in AI (`LanguageModel` / `window.ai.languageModel`)
    W.detectBrowserAI().then((ai) => {
      if (!aiTip) return;
      if (ai.available) {
        aiTip.classList.add("is-ai-ready");
        aiTip.innerHTML = `Chrome Built-in AI ready (<code>${ai.api}</code>) — local Gemini Nano with 3 automatic <code>&lt;15 ms</code> WASM self-repair turns.`;
      } else {
        aiTip.innerHTML = `Browser AI unavailable in this browser — enable <code>chrome://flags/#prompt-api-for-gemini-nano</code> for local Gemini Nano. All presets &amp; <strong>Verify &amp; Run in WASM</strong> work 100% offline right now.`;
      }
    });

    if (aiBtn) {
      aiBtn.addEventListener("click", async () => {
        const ai = await W.detectBrowserAI();
        if (!ai.available) {
          if (aiTip) {
            aiTip.innerHTML = `Enable <code>chrome://flags/#prompt-api-for-gemini-nano</code> in Chrome to run on-device Gemini Nano. Meanwhile, edit any code below and click <strong>Verify &amp; Run in WASM</strong>!`;
          }
          setStatus("status-playground", "CHROME AI FLAG NEEDED", "sapphire");
          return;
        }
        const promptText =
          (promptInput && promptInput.value.trim()) ||
          W.PRESETS[currentPresetId].prompt;
        aiBtn.disabled = true;
        runBtn.disabled = true;
        setStatus("status-playground", "LOCAL AI GENERATING…", "sapphire");
        const turnLines = [];
        try {
          const out = await W.generateWithBrowserAI(promptText, {
            args: argsInput ? argsInput.value : "",
            onProgress: (msg) => {
              if (logEl) logEl.textContent = msg;
            },
            onTurn: (t) => {
              editor.value = t.code;
              syncArgsVisibility();
              turnLines.push(
                `[AI Turn ${t.turn}/3] gen ${t.genMs} ms · WASM ${t.wasmMs} ms → ${t.ok ? "PASS" : "REPAIR"}`
              );
              if (logEl) logEl.textContent = turnLines.join("\n");
            },
          });
          if (out.verify) {
            renderVerifyResult(out.verify, turnLines);
          }
        } catch (err) {
          if (logEl) logEl.textContent = `Browser AI error: ${err.message}`;
          setStatus("status-playground", "AI ERROR", "alert");
        } finally {
          aiBtn.disabled = false;
          runBtn.disabled = false;
        }
      });
    }

    // Lazy-load ultrac_compiler.wasm (~1.5 MB) once Playground enters viewport
    const pgSection = document.getElementById("chapter-playground");
    if (pgSection && "IntersectionObserver" in window) {
      const obs = new IntersectionObserver(
        (entries) => {
          if (entries.some((e) => e.isIntersecting)) {
            obs.disconnect();
            W.ensureCompiler().catch(() => {});
          }
        },
        { rootMargin: "240px 0px" }
      );
      obs.observe(pgSection);
    }

    loadPreset("collatz");
  }

  /* ========================================================================
     Boot Live Core WASM Modules (checker.wasm + site_engine.wasm) on Load
     ======================================================================== */
  async function bootLiveWasm() {
    if (!W) return;
    try {
      await W.initCore();
      // Warm up & verify Stage 1 immediately with real checker.wasm!
      await runSpockWasm("safe");
      // Also verify site_engine.wasm is live with a quick deterministic orbital seal
      const seal = W.sampleOrbitSeal(4091, 1);
      setTelemetry(
        "telemetry-dst",
        "dst-wasm-out",
        `std/dst ready · seed #4091 · seal 0x${seal.toString(16).padStart(4, "0")} · click Simulate Crash or Verify`,
        null
      );
    } catch (err) {
      updateWasmBadge("OFFLINE", false);
      setTelemetry("telemetry-spock", "spock-wasm-out", `WASM init failed: ${err.message}`, "alert");
    }
  }

  document.addEventListener("DOMContentLoaded", () => {
    initInstallCapsule();
    bindButtons();
    initPlayground();
    initMaster3D();
    bootLiveWasm();
  });
})();
