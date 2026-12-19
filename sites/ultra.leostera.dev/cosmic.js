// Vendored from https://cosmic.customer0.dev/cosmic.js (MIT, v0.1.0)
// Includes Cosmic row/col/solveLayout, createCosmic, createTileCache, and Float32Array SoA sink spring engine.
// cosmic v0.1.0 — https://github.com/acoyfellow/cosmic
var __name = (f) => f;
export const row = (function row2(props, ...children) {
  if (props && (props.type === "row" || props.type === "col" || props.type === "box" || Array.isArray(props))) {
    children.unshift(props);
    props = {};
  }
  return { type: "row", props: props || {}, children: children.flat().filter(Boolean) };
});

export const col = (function col2(props, ...children) {
  if (props && (props.type === "row" || props.type === "col" || props.type === "box" || Array.isArray(props))) {
    children.unshift(props);
    props = {};
  }
  return { type: "col", props: props || {}, children: children.flat().filter(Boolean) };
});

export const solveLayout = (function solveLayout2(root, box) {
  const rects = [];
  const num = (v, d) => typeof v === "number" && isFinite(v) ? v : d;
  function pad(p) {
    const v = p.pad;
    if (Array.isArray(v)) return { t: num(v[0], 0), r: num(v[1], 0), b: num(v[2], v[0] || 0), l: num(v[3], v[1] || 0) };
    const n = num(v, 0);
    return { t: n, r: n, b: n, l: n };
  }
  function measureH(node, w2) {
    const p = node.props || node;
    if (typeof p.h === "function") return num(p.h(w2), 0);
    if (node.type === "row" || node.type === "col") {
      const dir = resolveDir(node, w2);
      const pd = pad(p);
      const iw = Math.max(0, w2 - pd.l - pd.r);
      const gap = num(p.gap, 0);
      const kids = node.children || [];
      if (typeof p.h === "number") return p.h;
      if (dir === "col") {
        let s = 0;
        kids.forEach((k, i) => {
          s += measureH(k, crossW(k, iw)) + (i ? gap : 0);
        });
        return s + pd.t + pd.b;
      }
      const widths = mainSizes(kids, iw, gap, "w");
      let m = 0;
      kids.forEach((k, i) => {
        m = Math.max(m, measureH(k, widths[i]));
      });
      return m + pd.t + pd.b;
    }
    return num(p.h, num(p.minH, 0));
  }
  function crossW(k, iw) {
    const p = k.props || k;
    return typeof p.w === "number" ? Math.min(p.w, iw) : iw;
  }
  function resolveDir(node, w2) {
    const p = node.props || {};
    if (node.type === "row" && typeof p.stackBelow === "number" && w2 < p.stackBelow) return "col";
    return node.type === "row" ? "row" : "col";
  }
  function mainSizes(kids, avail, gap, key) {
    const sizes = new Array(kids.length).fill(0);
    let fixed = 0;
    let grow = 0;
    kids.forEach((k, i) => {
      const p = k.props || k;
      if (typeof p[key] === "number") {
        sizes[i] = p[key];
        fixed += p[key];
      } else grow += num(p.grow, 1);
    });
    const rest = Math.max(0, avail - fixed - gap * Math.max(0, kids.length - 1));
    kids.forEach((k, i) => {
      const p = k.props || k;
      if (typeof p[key] !== "number") sizes[i] = grow ? rest * num(p.grow, 1) / grow : 0;
    });
    return sizes;
  }
  function place(node, x, y, w2, h2) {
    const p = node.props || node;
    const isBox = node.type !== "row" && node.type !== "col";
    const dir = isBox ? "box" : resolveDir(node, w2);
    rects.push({ id: p.id || null, x, y, w: w2, h: h2, node, dir });
    if (isBox) return;
    const pd = pad(p);
    const ix = x + pd.l;
    const iy = y + pd.t;
    const iw = Math.max(0, w2 - pd.l - pd.r);
    const ih = Math.max(0, h2 - pd.t - pd.b);
    const gap = num(p.gap, 0);
    const kids = node.children || [];
    if (dir === "row") {
      const ws = mainSizes(kids, iw, gap, "w");
      let cx = ix;
      kids.forEach((k, i) => {
        const kp = k.props || k;
        const kh = typeof kp.h === "number" ? kp.h : p.align === "start" ? measureH(k, ws[i]) : ih;
        place(k, cx, iy, ws[i], kh);
        cx += ws[i] + gap;
      });
    } else {
      const hs = kids.map((k) => measureH(k, crossW(k, iw)));
      const g = kids.reduce((a, k) => a + num((k.props || k).grow, 0), 0);
      const extra = ih - hs.reduce((a, b) => a + b, 0) - gap * Math.max(0, kids.length - 1);
      if (g > 0 && extra > 0 && isFinite(extra)) {
        kids.forEach((k, i) => {
          const kp = k.props || k;
          if (typeof kp.h !== "number") hs[i] += extra * num(kp.grow, 0) / g;
        });
      }
      let cy = iy;
      kids.forEach((k, i) => {
        const kw = crossW(k, iw);
        const off = p.align === "center" ? (iw - kw) / 2 : 0;
        place(k, ix + off, cy, kw, hs[i]);
        cy += hs[i] + gap;
      });
    }
  }
  const w = num(box && box.w, 0);
  const h = box && typeof box.h === "number" ? box.h : measureH(root, w);
  place(root, num(box && box.x, 0), num(box && box.y, 0), w, h);
  const height = rects.reduce((m, r) => Math.max(m, r.y + r.h), 0);
  return { rects, width: w, height, byId: Object.fromEntries(rects.filter((r) => r.id).map((r) => [r.id, r])) };
});

export const drawTextWrap = (function drawTextWrap2(ctx, text, x, y, maxW, lineH, opts) {
  const o = opts || {};
  const out = [];
  const paras = String(text == null ? "" : text).split("\n");
  for (const para of paras) {
    const words = para.split(/\s+/).filter(Boolean);
    if (!words.length) {
      out.push("");
      continue;
    }
    let line = "";
    for (const word of words) {
      const test = line ? line + " " + word : word;
      if (line && ctx.measureText(test).width > maxW) {
        out.push(line);
        line = word;
      } else line = test;
    }
    if (line) out.push(line);
  }
  const lines = o.maxLines && out.length > o.maxLines ? out.slice(0, o.maxLines) : out;
  let width = 0;
  lines.forEach((ln, i) => {
    width = Math.max(width, ctx.measureText(ln).width);
    if (o.draw !== false && ctx.fillText) ctx.fillText(ln, x, y + i * lineH);
  });
  return { lines, height: lines.length * lineH, width };
});

export const parseInline = (function parseInline2(src) {
  const s = String(src == null ? "" : src);
  const out = [];
  let i = 0, buf = "";
  const flush = () => {
    if (buf) {
      out.push({ s: buf });
      buf = "";
    }
  };
  while (i < s.length) {
    if (s[i] === "`") {
      const j = s.indexOf("`", i + 1);
      if (j > i + 1) {
        flush();
        out.push({ s: s.slice(i + 1, j), code: true });
        i = j + 1;
        continue;
      }
    }
    if (s[i] === "*" && s[i + 1] === "*") {
      const j = s.indexOf("**", i + 2);
      if (j > i + 2) {
        flush();
        out.push({ s: s.slice(i + 2, j), b: true });
        i = j + 2;
        continue;
      }
    }
    buf += s[i++];
  }
  flush();
  return out;
});

export const layoutRich = (function layoutRich2(ctx, spans, maxW, opts) {
  const o = opts || {};
  const fonts = o.fonts || {};
  const fPlain = fonts.plain || ctx.font, fBold = fonts.bold || fPlain, fCode = fonts.code || fPlain;
  const lh = o.lineH || 20, pad = o.codePad == null ? 4 : o.codePad, cache = o.cache;
  const W = Math.max(1, maxW);
  let curFont = null;
  const meas = (f, str, keep) => {
    const key = keep && cache ? f + "" + str : null;
    if (key) {
      const v = cache.get(key);
      if (v !== void 0) return v;
    }
    if (curFont !== f) {
      ctx.font = f;
      curFont = f;
    }
    const w = ctx.measureText(str).width;
    if (key) {
      if (cache.size > 4e3) cache.clear();
      cache.set(key, w);
    }
    return w;
  };
  const lines = [];
  let line = { runs: [], w: 0 }, x = 0, gap = 0;
  const brk = () => {
    line.w = x;
    lines.push(line);
    line = { runs: [], w: 0 };
    x = 0;
    gap = 0;
  };
  const place = (str, st, f, w, ex) => {
    const rx = line.runs.length ? x + gap : 0;
    line.runs.push({ s: str, st, x: rx, w: w + ex, font: f });
    x = rx + w + ex;
    gap = 0;
  };
  const list = spans || [];
  for (let si = 0; si < list.length; si++) {
    const sp = list[si];
    const st = sp.code ? "code" : sp.b ? "bold" : "plain";
    const f = st === "code" ? fCode : st === "bold" ? fBold : fPlain;
    const ex = st === "code" ? pad * 2 : 0;
    const parts = String(sp.s == null ? "" : sp.s).split(/(\s+)/);
    for (let pi = 0; pi < parts.length; pi++) {
      const part = parts[pi];
      if (!part) continue;
      if (!part.trim()) {
        if (part.indexOf("\n") !== -1) brk();
        else if (line.runs.length) gap = meas(f, " ", true);
        continue;
      }
      const w = meas(f, part, true);
      const g = line.runs.length ? gap : 0;
      if (x + g + w + ex <= W) {
        place(part, st, f, w, ex);
        continue;
      }
      if (w + ex <= W) {
        brk();
        place(part, st, f, w, ex);
        continue;
      }
      let rest = part;
      while (rest) {
        const g2 = line.runs.length ? gap : 0;
        const avail = W - x - g2 - ex;
        let lo = 0, hi = rest.length;
        while (lo < hi) {
          const mid = lo + hi + 1 >> 1;
          if (meas(f, rest.slice(0, mid), false) <= avail) lo = mid;
          else hi = mid - 1;
        }
        if (line.runs.length && lo < Math.min(6, rest.length)) {
          brk();
          continue;
        }
        if (lo === 0) lo = 1;
        const piece = rest.slice(0, lo);
        place(piece, st, f, meas(f, piece, false), ex);
        rest = rest.slice(lo);
        if (rest) brk();
      }
    }
  }
  if (line.runs.length || !lines.length) brk();
  let width = 0;
  for (let i = 0; i < lines.length; i++) if (lines[i].w > width) width = lines[i].w;
  return { lines, height: lines.length * lh, width, lineH: lh };
});

export const drawRich = (function drawRich2(ctx, lay, x, y, opts) {
  const o = opts || {};
  const c = o.colors || {};
  const lh = lay.lineH || 20, pad = o.codePad == null ? 4 : o.codePad;
  const ph = Math.min(lh - 2, o.codeH || lh - 4);
  ctx.textBaseline = "middle";
  for (let i = 0; i < lay.lines.length; i++) {
    const runs = lay.lines[i].runs, cy = y + i * lh + lh / 2;
    if (c.codeBg) {
      ctx.beginPath();
      for (let j = 0; j < runs.length; j++) {
        if (runs[j].st !== "code") continue;
        let k = j;
        while (k + 1 < runs.length && runs[k + 1].st === "code") k++;
        const x0 = x + runs[j].x, x1 = x + runs[k].x + runs[k].w;
        if (ctx.roundRect) ctx.roundRect(x0, cy - ph / 2, x1 - x0, ph, 4);
        else ctx.rect(x0, cy - ph / 2, x1 - x0, ph);
        j = k;
      }
      ctx.fillStyle = c.codeBg;
      ctx.fill();
    }
    for (let j = 0; j < runs.length; j++) {
      const r = runs[j];
      ctx.font = r.font;
      ctx.fillStyle = c[r.st] || c.plain || ctx.fillStyle;
      ctx.fillText(r.s, x + r.x + (r.st === "code" ? pad : 0), cy);
    }
  }
  return lay.height;
});

export const createCosmic = (function createCosmic2(canvas, options) {
  const o = options || {};
  const ctx = canvas.getContext("2d");
  const state = {
    w: 0,
    h: 0,
    dpr: 1,
    t: 0,
    dt: 0,
    pointer: { x: -1, y: -1, down: false },
    regions: [],
    running: true,
    sleeping: false,
    autoSleep: typeof o.idle === "function" && o.autoSleep !== false,
    idleFrames: 0,
    frames: 0,
    wakes: 0,
    sleeps: 0,
    wakeReason: "boot"
  };
  const settle = Math.max(1, o.settleFrames || 3);
  let last = 0, raf = 0;
  const schedule = () => {
    if (!raf && state.running) raf = requestAnimationFrame(frame);
  };
  function wake(reason) {
    state.idleFrames = 0;
    if (state.sleeping) {
      state.sleeping = false;
      state.wakes++;
      state.wakeReason = String(reason || "wake");
      last = 0;
    }
    schedule();
    return true;
  }
  function resize() {
    const dpr = Math.min(3, typeof devicePixelRatio === "number" && devicePixelRatio || 1);
    const r = canvas.getBoundingClientRect();
    state.w = r.width;
    state.h = r.height;
    state.dpr = dpr;
    canvas.width = Math.round(r.width * dpr);
    canvas.height = Math.round(r.height * dpr);
    if (o.onResize) o.onResize(state);
    wake("resize");
  }
  function hit(x, y) {
    for (let i = state.regions.length - 1; i >= 0; i--) {
      const g = state.regions[i];
      if (x >= g.x && x <= g.x + g.w && y >= g.y && y <= g.y + g.h) return g;
    }
    return null;
  }
  function frame(ts) {
    raf = 0;
    if (!state.running) return;
    state.dt = last ? Math.min(0.1, (ts - last) / 1e3) : 0;
    last = ts;
    state.t = ts / 1e3;
    if (state.autoSleep && !state.pointer.down && o.idle(state)) state.idleFrames++;
    else state.idleFrames = 0;
    if (state.idleFrames >= settle) {
      state.sleeping = true;
      state.sleeps++;
    }
    state.regions.length = 0;
    ctx.setTransform(state.dpr, 0, 0, state.dpr, 0, 0);
    o.render(ctx, state, api);
    state.frames++;
    canvas.style.cursor = hit(state.pointer.x, state.pointer.y) ? "pointer" : "default";
    if (!state.sleeping) schedule();
  }
  const pos = (e) => {
    const r = canvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };
  canvas.addEventListener("pointermove", (e) => {
    Object.assign(state.pointer, pos(e));
  });
  canvas.addEventListener("pointerdown", (e) => {
    Object.assign(state.pointer, pos(e), { down: true });
    wake("pointer");
  });
  canvas.addEventListener("pointerup", (e) => {
    const p = pos(e);
    state.pointer.down = false;
    const g = hit(p.x, p.y);
    if (g && g.onTap) g.onTap(p, e);
    wake("tap");
  });
  canvas.addEventListener("pointercancel", () => {
    state.pointer.down = false;
  });
  const wakers = ["pointerdown", "pointermove", "wheel", "keydown", "touchstart", "touchmove", "scroll", "focusin", "input"];
  wakers.forEach((ev) => addEventListener(ev, () => wake(ev), { passive: true, capture: true }));
  if (typeof document !== "undefined") document.addEventListener("visibilitychange", () => {
    if (!document.hidden) wake("visible");
  });
  const api = {
    ctx,
    state,
    resize,
    hit,
    wake,
    region(r) {
      state.regions.push(r);
      return r;
    },
    setAutoSleep(on) {
      state.autoSleep = !!on && typeof o.idle === "function";
      wake("mode");
      return state.autoSleep;
    },
    stop() {
      state.running = false;
    }
  };
  addEventListener("resize", resize);
  resize();
  schedule();
  return api;
});

export const tokenize = (function tokenize2(src, lang) {
  const L = String(lang || "js").toLowerCase();
  const rust = L === "rust" || L === "rs";
  const json = L === "json" || L === "jsonc";
  const ts = L === "ts" || L === "typescript" || L === "tsx";
  const KW = rust ? " as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while " : json ? " true false null " : " async await break case catch class const continue debugger default delete do else export extends false finally for from function get if import in instanceof let new null of return set static super switch this throw true try typeof undefined var void while with yield " + (ts ? "abstract as asserts declare enum implements infer interface is keyof namespace override private protected public readonly satisfies type unique " : "");
  const TY = rust ? " i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 bool char str " : ts ? " string number boolean bigint symbol object any unknown never " : "";
  const s = String(src == null ? "" : src).replace(/\r\n?/g, "\n").replace(/\t/g, "  ");
  const n = s.length;
  const lines = [[]];
  let cur = lines[0];
  function push(k, a, b) {
    let j = a;
    while (a < b) {
      while (j < b && s.charCodeAt(j) !== 10) j++;
      if (j > a) {
        const last = cur.length ? cur[cur.length - 1] : null;
        if (last && last.k === k && (k === "plain" || k === "punct")) last.s += s.slice(a, j);
        else cur.push({ k, s: s.slice(a, j) });
      }
      if (j < b) {
        cur = [];
        lines.push(cur);
      }
      a = ++j;
    }
  }
  const isId0 = (c) => c >= 65 && c <= 90 || c >= 97 && c <= 122 || c === 95 || c === 36 || c > 127;
  const isId = (c) => isId0(c) || c >= 48 && c <= 57;
  let i = 0, prev = "";
  while (i < n) {
    const c = s.charCodeAt(i), d = i + 1 < n ? s.charCodeAt(i + 1) : 0;
    let j = i + 1, k = "punct";
    if (c === 32 || c === 10) {
      while (j < n && (s.charCodeAt(j) === 32 || s.charCodeAt(j) === 10)) j++;
      k = "plain";
    } else if (c === 47 && d === 47) {
      j = s.indexOf("\n", i);
      if (j === -1) j = n;
      k = "comment";
    } else if (c === 47 && d === 42) {
      j = s.indexOf("*/", i + 2);
      j = j === -1 ? n : j + 2;
      k = "comment";
    } else if (c === 34 || c === 39 && !rust || c === 96 && !rust && !json) {
      while (j < n) {
        const e = s.charCodeAt(j);
        if (e === 92) {
          j += 2;
          continue;
        }
        if (e === 10 && c !== 96) break;
        j++;
        if (e === c) break;
      }
      if (j > n) j = n;
      k = "string";
      if (json && c === 34) {
        let q = j;
        while (q < n && s.charCodeAt(q) === 32) q++;
        if (s.charCodeAt(q) === 58) k = "fn";
      }
    } else if (c === 39 && rust) {
      if (d === 92) {
        j = s.indexOf("'", i + 3);
        j = j === -1 ? n : j + 1;
        k = "string";
      } else if (i + 2 < n && s.charCodeAt(i + 2) === 39) {
        j = i + 3;
        k = "string";
      } else {
        while (j < n && isId(s.charCodeAt(j))) j++;
        k = "type";
      }
    } else if (c >= 48 && c <= 57 || c === 46 && d >= 48 && d <= 57 && s.charCodeAt(i - 1) !== 46) {
      const hex = c === 48 && (d === 120 || d === 88);
      while (j < n) {
        const e = s.charCodeAt(j);
        if (isId(e) || e === 46 && s.charCodeAt(j + 1) !== 46 && !isId0(s.charCodeAt(j + 1))) {
          j++;
          continue;
        }
        if ((e === 43 || e === 45) && !hex && (s.charCodeAt(j - 1) | 32) === 101) {
          j++;
          continue;
        }
        break;
      }
      k = "number";
    } else if (isId0(c)) {
      while (j < n && isId(s.charCodeAt(j))) j++;
      const w = s.slice(i, j);
      let q = j;
      while (q < n && s.charCodeAt(q) === 32) q++;
      const nx = s.charCodeAt(q);
      if (KW.indexOf(" " + w + " ") !== -1) k = "keyword";
      else if (TY.indexOf(" " + w + " ") !== -1) k = "type";
      else if (prev === "fn" || prev === "function") k = "fn";
      else if (nx === 40 || rust && nx === 33 && s.charCodeAt(q + 1) !== 61) k = "fn";
      else if (prev === "class" || prev === "struct" || prev === "enum" || prev === "interface" || prev === "trait" || prev === "type" || c >= 65 && c <= 90) k = "type";
      else k = "plain";
      prev = w;
      push(k, i, j);
      i = j;
      continue;
    }
    if (k !== "plain") prev = "";
    push(k, i, j);
    i = j;
  }
  return lines;
});

export const drawCode = (function drawCode2(ctx, lines, box, opts) {
  const o = opts || {};
  const pal = o.pal || {};
  const lh = o.lineH || 20, pad = o.pad == null ? 10 : o.pad;
  const sy = Math.max(0, o.scrollY || 0), sx = Math.max(0, o.scrollX || 0);
  if (o.font) ctx.font = o.font;
  const cw = ctx.measureText("0").width;
  const gw = Math.ceil(cw * Math.max(2, String(lines.length).length) + pad * 2);
  let maxC = 0;
  for (let i = 0; i < lines.length; i++) {
    let c = 0;
    const t = lines[i];
    for (let j = 0; j < t.length; j++) c += t[j].s.length;
    if (c > maxC) maxC = c;
  }
  ctx.save();
  ctx.beginPath();
  ctx.rect(box.x, box.y, box.w, box.h);
  ctx.clip();
  if (pal.gutter) {
    ctx.fillStyle = pal.gutter;
    ctx.fillRect(box.x, box.y, gw, box.h);
  }
  if (pal.line) {
    ctx.fillStyle = pal.line;
    ctx.fillRect(box.x + gw, box.y, 1, box.h);
  }
  ctx.textBaseline = "middle";
  const first = Math.max(0, Math.floor(sy / lh)), last = Math.min(lines.length, Math.ceil((sy + box.h) / lh));
  const x0 = box.x + gw + pad - sx, right = box.x + box.w;
  ctx.textAlign = "left";
  ctx.save();
  ctx.beginPath();
  ctx.rect(box.x + gw + 1, box.y, box.w - gw - 1, box.h);
  ctx.clip();
  for (let i = first; i < last; i++) {
    const y = box.y + i * lh - sy + lh / 2;
    const t = lines[i];
    let x = x0;
    for (let j = 0; j < t.length && x < right; j++) {
      const tk = t[j], w = tk.s.length * cw;
      if (x + w > box.x + gw && (tk.k !== "plain" || tk.s.trim())) {
        ctx.fillStyle = pal[tk.k] || pal.plain || "#ccc";
        ctx.fillText(tk.s, x, y);
      }
      x += w;
    }
  }
  ctx.restore();
  ctx.textAlign = "right";
  ctx.fillStyle = pal.num || "#888";
  for (let i = first; i < last; i++) ctx.fillText(String(i + 1), box.x + gw - pad, box.y + i * lh - sy + lh / 2);
  ctx.textAlign = "left";
  ctx.restore();
  return { contentH: lines.length * lh, contentW: gw + pad * 2 + maxC * cw, gutterW: gw, first, last };
});

export const syntaxTheme = (function syntaxTheme2(theme) {
  return theme === "light" ? { keyword: "#c25a07", string: "#8f5f0a", number: "#b5481f", comment: "#5f7050", fn: "#6b3a12", type: "#7d5a3a", punct: "#7a746e", plain: "#2b2825", gutter: "#f3f0ec", num: "#a8a29b", line: "#e6e1db" } : { keyword: "#f38020", string: "#e8b04b", number: "#f59e6b", comment: "#8a9a78", fn: "#f3d9b1", type: "#c9a37b", punct: "#8f8a84", plain: "#e7e2dc", gutter: "#171615", num: "#5e5a55", line: "#2c2a27" };
});

export const defineModule = (function defineModule2(spec) {
  const s = spec || {};
  if (typeof s.id !== "string" || !/^[a-z][a-z0-9-]*$/.test(s.id)) throw new Error("defineModule: id must be kebab-case, got " + s.id);
  if (typeof s.role !== "string" || !s.role) throw new Error("defineModule(" + s.id + "): role is required");
  if (typeof s.label !== "string" || !s.label) throw new Error("defineModule(" + s.id + "): label is required");
  const SCHEMA = ["type", "enum", "minimum", "maximum", "maxLength", "description"];
  const acts = s.actions || {};
  const actions = Object.keys(acts).map((name) => {
    if (!/^[a-z][a-z0-9_]*$/.test(name)) throw new Error("defineModule(" + s.id + "): bad action name " + name);
    const a = acts[name] || {};
    const params = a.params || {};
    const properties = {};
    const required = [];
    for (const k of Object.keys(params)) {
      const p = params[k] || {};
      const clean = {};
      for (const f of SCHEMA) if (p[f] !== void 0) clean[f] = p[f];
      if (!clean.type) clean.type = Array.isArray(p.enum) ? "string" : "string";
      properties[k] = clean;
      if (!p.optional) required.push(k);
    }
    return {
      name,
      module: s.id,
      key: s.id + "." + name,
      tool: a.tool || "cosmic_" + name,
      label: a.label || name.replace(/_/g, " "),
      description: a.description || s.label + ": " + name.replace(/_/g, " "),
      params,
      properties,
      required,
      read: !!a.read,
      tap: !!a.tap,
      domId: a.domId || null,
      run: typeof a.run === "function" ? a.run : null,
      current: typeof a.current === "function" ? a.current : null
    };
  });
  const tools = actions.map((a) => ({ name: a.tool, description: a.description, inputSchema: { type: "object", properties: a.properties, required: a.required }, module: s.id, action: a.name }));
  const control = (a) => {
    const base = { "data-module-action": a.key };
    const keys = Object.keys(a.params);
    if (a.read) return { tag: "p", attrs: { ...base, "data-read": "true", "data-tool": a.tool }, text: a.label + " \u2014 agent tool " + a.tool + ": " + a.description };
    if (!keys.length) return { tag: "button", attrs: { ...base, type: "button", id: a.domId, "data-tool": a.tool }, text: a.label };
    if (keys.length === 1 && Array.isArray(a.params[keys[0]].enum)) {
      const k = keys[0], p = a.params[k];
      return {
        tag: "div",
        attrs: { role: "group", "aria-label": a.label, id: a.domId, "data-tool": a.tool },
        children: p.enum.map((v) => ({ tag: "button", attrs: { ...base, type: "button", "data-param": k, "data-arg": String(v), ...s.role === "navigation" ? { "aria-current": p.default === v ? "true" : null } : { "aria-pressed": String(p.default === v) } }, text: String(v).toUpperCase() }))
      };
    }
    if (keys.length === 1 && a.params[keys[0]].type === "number") {
      const k = keys[0], p = a.params[k], id = a.domId || "m-" + s.id + "-" + k;
      const lo = p.minimum == null ? 0 : p.minimum, hi = p.maximum == null ? 100 : p.maximum;
      const v = p.default == null ? lo : p.default;
      return {
        tag: "div",
        attrs: { "data-tool": a.tool },
        children: [
          { tag: "label", attrs: { for: id }, text: a.label },
          { tag: "input", attrs: { ...base, id, type: "range", min: String(lo), max: String(hi), step: "1", value: String(v), "data-param": k } },
          { tag: "output", attrs: { id: id + "-out", for: id }, text: String(v) }
        ]
      };
    }
    const kids = [];
    for (const k of keys) {
      const p = a.params[k], id = p.domId || "m-" + s.id + "-" + k;
      kids.push({ tag: "label", attrs: { for: id }, text: p.label || k });
      const at = { id, name: k, maxlength: p.maxLength == null ? null : String(p.maxLength), autocomplete: p.autocomplete || null, required: p.optional ? null : "" };
      kids.push(p.multiline ? { tag: "textarea", attrs: { ...at, rows: "3" }, text: "" } : { tag: "input", attrs: { ...at, type: "text" } });
    }
    kids.push({ tag: "button", attrs: { type: "submit" }, text: a.label });
    return { tag: "form", attrs: { ...base, id: a.domId, "aria-label": a.label, "data-tool": a.tool }, children: kids };
  };
  const nav = s.role === "navigation";
  const aria2 = {
    tag: nav ? "nav" : "div",
    attrs: { "data-module": s.id, role: nav ? null : s.role, "aria-label": s.label },
    children: actions.map(control)
  };
  const tapAction = actions.find((a) => a.tap && a.run);
  const meta = { module: s.id, role: s.role, label: s.label };
  function tag(node2) {
    const walk = (n) => {
      if (!n || typeof n !== "object") return;
      const p2 = n.props || n;
      if (p2.module == null) {
        p2.module = s.id;
        p2.moduleRole = s.role;
        p2.moduleLabel = s.label;
      }
      (n.children || []).forEach(walk);
    };
    walk(node2);
    const p = node2.props || node2;
    p.module = s.id;
    p.moduleRole = s.role;
    p.moduleLabel = s.label;
    return node2;
  }
  function node(props) {
    const p = props || {};
    const leaf = { id: p.id || s.id, ...p, module: s.id, moduleRole: s.role, moduleLabel: s.label };
    if (!leaf.draw && typeof s.render === "function") leaf.draw = s.render;
    if (!leaf.onTap && tapAction) leaf.onTap = (pt, e) => tapAction.run({ x: pt.x, y: pt.y }, e);
    return leaf;
  }
  function regions(r) {
    const extra = typeof s.hit === "function" ? s.hit(r) || [] : [];
    const out = [{ ...meta, id: s.id, x: r.x, y: r.y, w: r.w, h: r.h, onTap: tapAction ? (pt, e) => tapAction.run({ x: pt.x, y: pt.y }, e) : null }];
    for (const g of extra) out.push({ ...meta, ...g });
    return out;
  }
  function run(name, args) {
    const a = actions.find((x) => x.name === name || x.tool === name);
    if (!a) throw new Error("module " + s.id + " has no action " + name);
    if (!a.run) throw new Error("module " + s.id + ": action " + name + " is not bound");
    return a.run(args || {});
  }
  return {
    id: s.id,
    role: s.role,
    label: s.label,
    render: typeof s.render === "function" ? s.render : null,
    value() {
      return typeof s.value === "function" ? s.value() : s.value;
    },
    actions,
    tools,
    aria: aria2,
    node,
    tag,
    regions,
    run
  };
});

export const compileScene = (function compileScene2(modules) {
  const mods = (modules || []).slice();
  const byId = {}, byTool = {}, byKey = {};
  for (const m of mods) {
    if (byId[m.id]) throw new Error("compileScene: duplicate module " + m.id);
    byId[m.id] = m;
    for (const a of m.actions) {
      if (byTool[a.tool]) throw new Error("compileScene: duplicate tool " + a.tool + " (" + byTool[a.tool].key + ", " + a.key + ")");
      byTool[a.tool] = a;
      byKey[a.key] = a;
    }
  }
  const tools = [];
  for (const m of mods) for (const t of m.tools) tools.push(t);
  function find(name) {
    return byTool[name] || byKey[name] || null;
  }
  function act(name, args) {
    const a = find(name);
    if (!a) throw new Error("unknown action " + name);
    if (!a.run) throw new Error("action " + a.key + " is not bound");
    return a.run(args || {});
  }
  return { modules: mods, byId, byTool, byKey, tools, find, act };
});

export const ariaHTML = (function ariaHTML2(desc) {
  const esc2 = (v) => String(v).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
  const VOID = { input: 1, br: 1, img: 1, meta: 1 };
  const out = (d) => {
    if (d == null) return "";
    if (typeof d === "string") return esc2(d);
    const at = d.attrs || {};
    let s = "<" + d.tag;
    for (const k of Object.keys(at)) {
      const v = at[k];
      if (v == null || v === false) continue;
      s += " " + k + (v === "" || v === true ? "" : '="' + esc2(v) + '"');
    }
    s += ">";
    if (VOID[d.tag]) return s;
    if (d.text != null) s += esc2(d.text);
    for (const c of d.children || []) s += out(c);
    return s + "</" + d.tag + ">";
  };
  return out(desc);
});

export const ariaMount = (function ariaMount2(desc, doc) {
  const D = doc || document;
  const make = (d) => {
    if (typeof d === "string") return D.createTextNode(d);
    const el = D.createElement(d.tag);
    const at = d.attrs || {};
    for (const k of Object.keys(at)) {
      const v = at[k];
      if (v == null || v === false) continue;
      el.setAttribute(k, v === true ? "" : String(v));
    }
    if (d.text != null) el.textContent = d.text;
    for (const c of d.children || []) el.appendChild(make(c));
    return el;
  };
  return make(desc);
});

export const ariaSync = (function ariaSync2(mod, root) {
  if (!root) return;
  for (const a of mod.actions) {
    if (!a.current) continue;
    const cur = a.current();
    const nodes = root.querySelectorAll('[data-module-action="' + a.key + '"]');
    nodes.forEach((el) => {
      if (el.dataset && el.dataset.arg != null) {
        const on = String(cur) === el.dataset.arg;
        if (mod.role === "navigation") {
          if (on) el.setAttribute("aria-current", "true");
          else el.removeAttribute("aria-current");
        } else el.setAttribute("aria-pressed", String(on));
      } else if (el.type === "range") {
        if (String(el.value) !== String(cur)) el.value = cur;
      }
    });
  }
});

export const createTileCache = (function createTileCache2(opts) {
  const o = opts || {};
  const max = o.max || 40, maxPixels = o.maxPixels || 4e6;
  const make = o.create || ((w, h) => {
    if (typeof OffscreenCanvas === "function") return new OffscreenCanvas(w, h);
    const c = document.createElement("canvas");
    c.width = w;
    c.height = h;
    return c;
  });
  const tiles = /* @__PURE__ */ new Map();
  const stats = { hits: 0, misses: 0, bypass: 0, evictions: 0, painted: 0, saved: 0, frame: { hits: 0, misses: 0, saved: 0, painted: 0 } };
  const key = (id, w, h, theme, version) => id + "|" + Math.round(w) + "|" + Math.round(h) + "|" + theme + "|" + (version == null ? 0 : version);
  function counted(c, paint) {
    let n = 0;
    const own = Object.prototype.hasOwnProperty.call(c, "fillText");
    const ft = c.fillText;
    c.fillText = function() {
      n++;
      return ft.apply(c, arguments);
    };
    try {
      paint(c);
    } finally {
      if (own) c.fillText = ft;
      else delete c.fillText;
    }
    return n;
  }
  function get(k, w, h, dpr, pad, paint) {
    let t = tiles.get(k);
    if (t) {
      tiles.delete(k);
      tiles.set(k, t);
      stats.hits++;
      stats.frame.hits++;
      stats.saved += t.fillText;
      stats.frame.saved += t.fillText;
      return t;
    }
    const d = dpr || 1, p = pad || 0;
    const pw = Math.max(1, Math.ceil((w + p * 2) * d)), ph = Math.max(1, Math.ceil((h + p * 2) * d));
    if (pw * ph > maxPixels) return null;
    const canvas = make(pw, ph);
    const c = canvas.getContext("2d");
    if (c.setTransform) c.setTransform(d, 0, 0, d, p * d, p * d);
    const n = counted(c, paint);
    t = { key: k, canvas, w, h, pad: p, fillText: n };
    tiles.set(k, t);
    while (tiles.size > max) {
      const first = tiles.keys().next().value;
      tiles.delete(first);
      stats.evictions++;
    }
    stats.misses++;
    stats.frame.misses++;
    stats.painted += n;
    stats.frame.painted += n;
    return t;
  }
  function draw(ctx, id, r, theme, version, dpr, paint, pad) {
    const p = pad == null ? 4 : pad;
    const t = get(key(id, r.w, r.h, theme, version), r.w, r.h, dpr, p, (c) => paint(c));
    if (!t) {
      stats.bypass++;
      const n = counted(ctx, (c) => {
        c.save();
        c.translate(r.x, r.y);
        paint(c);
        c.restore();
      });
      stats.frame.painted += n;
      return false;
    }
    ctx.drawImage(t.canvas, r.x - t.pad, r.y - t.pad, r.w + t.pad * 2, r.h + t.pad * 2);
    return true;
  }
  function frame() {
    const f = stats.frame;
    f.hits = 0;
    f.misses = 0;
    f.saved = 0;
    f.painted = 0;
  }
  function hitRate() {
    const n = stats.hits + stats.misses;
    return n ? stats.hits / n : 0;
  }
  return {
    key,
    get,
    draw,
    frame,
    hitRate,
    stats,
    tiles,
    get size() {
      return tiles.size;
    },
    invalidate(prefix) {
      let n = 0;
      for (const k of Array.from(tiles.keys())) if (!prefix || k.startsWith(prefix)) {
        tiles.delete(k);
        n++;
      }
      return n;
    }
  };
});

export const projectRect = (function projectRect2(r, scrollY, scale) {
  const s = scale || 1;
  return "translate3d(" + (+r.x).toFixed(2) + "px," + (r.y - (scrollY || 0)).toFixed(2) + "px,0)" + (s !== 1 ? " scale(" + s.toFixed(4) + ")" : "");
});

export const createPromoter = (function createPromoter2(opts) {
  const o = opts || {};
  const st = { active: null, transform: "", size: "", promotions: 0, demotions: 0, last: null };
  const el = (k) => (o.elements || {})[k] || null;
  function place(r, scrollY) {
    const e = el(st.active);
    if (!e || !r) return false;
    const tf = "translate3d(" + (+r.x).toFixed(2) + "px," + (r.y - (scrollY || 0)).toFixed(2) + "px,0)";
    if (tf !== st.transform) {
      e.style.transform = tf;
      st.transform = tf;
    }
    const size = Math.round(r.w) + "x" + Math.round(r.h);
    if (size !== st.size) {
      e.style.width = Math.round(r.w) + "px";
      e.style.height = Math.round(r.h) + "px";
      st.size = size;
    }
    return true;
  }
  function promote(key, r, scrollY) {
    const e = el(key);
    if (!e || !r) return null;
    if (st.active === key) {
      place(r, scrollY);
      return e;
    }
    if (st.active) demote("switch");
    const v = o.read ? o.read(key) : "";
    e.value = v == null ? "" : String(v);
    st.active = key;
    st.transform = "";
    st.size = "";
    st.promotions++;
    place(r, scrollY);
    if (e.classList) e.classList.add("on");
    e.style.visibility = "visible";
    if (o.onPromote) o.onPromote(key, e);
    if (e.focus) {
      try {
        e.focus({ preventScroll: true });
      } catch (err) {
        e.focus();
      }
    }
    return e;
  }
  function sync() {
    const e = el(st.active);
    if (!e) return null;
    if (o.write) o.write(st.active, e.value);
    return e.value;
  }
  function demote(reason) {
    if (!st.active) return null;
    const key = st.active, e = el(key);
    sync();
    st.active = null;
    st.demotions++;
    st.transform = "";
    st.size = "";
    st.last = { key, value: e ? e.value : "", reason: String(reason || "demote") };
    if (e) {
      if (e.classList) e.classList.remove("on");
      e.style.visibility = "hidden";
      e.style.transform = "translate3d(-9999px,0,0)";
      if (typeof document !== "undefined" && document.activeElement === e && e.blur) e.blur();
    }
    if (o.onDemote) o.onDemote(key, st.last.reason);
    return st.last;
  }
  return { state: st, promote, demote, place, sync, get active() {
    return st.active;
  } };
});


// Cosmic SoA Spring Engine & Orbital Morph Primitives (from https://cosmic.customer0.dev/)
export const createSink = (function createSink2(n, opts) {
  const o = opts || {};
  const N = Math.max(0, n | 0);
  const W = o.w || 1200;
  const H = o.h || 720;
  const e = {
    n: N,
    w: W,
    h: H,
    x: new Float32Array(N),
    y: new Float32Array(N),
    vx: new Float32Array(N),
    vy: new Float32Array(N),
    tx: new Float32Array(N),
    ty: new Float32Array(N),
    ox: new Float32Array(N),
    oy: new Float32Array(N),
    ph: new Float32Array(N),
    mode: "snap",
    age: 0,
    energy: 0,
    settled: false,
    k: o.k || 140,
    c: o.c || 17,
    stagger: o.stagger == null ? 0.45 : o.stagger
  };
  let s = o.seed >>> 0 || 9216;
  for (let i = 0; i < N; i++) {
    s = Math.imul(s, 1664525) + 1013904223 >>> 0;
    const a = s / 4294967296;
    s = Math.imul(s, 1664525) + 1013904223 >>> 0;
    const b = s / 4294967296;
    e.ph[i] = a;
    const ang = a * Math.PI * 2;
    const rad = Math.sqrt(b) * Math.min(W, H) * 0.08;
    e.x[i] = e.ox[i] = e.tx[i] = W * 0.5 + Math.cos(ang) * rad;
    e.y[i] = e.oy[i] = e.ty[i] = H * 0.5 + Math.sin(ang) * rad;
  }
  return e;
});

export const sinkLayout = (function sinkLayout2(e, mode) {
  const N = e.n, W = e.w, H = e.h;
  const x = e.x, y = e.y, tx = e.tx, ty = e.ty, ox = e.ox, oy = e.oy;
  const m = mode === "grid" || mode === "ring" || mode === "wave" ? mode : "snap";
  for (let i = 0; i < N; i++) {
    ox[i] = x[i];
    oy[i] = y[i];
  }
  if (m === "snap") {
    const bc = 6, br = 4;
    const per = Math.max(1, Math.ceil(N / (bc * br)));
    const side = Math.ceil(Math.sqrt(per));
    const cw = W / bc, ch = H / br;
    const sp = Math.min(cw, ch) * 0.74 / side;
    const mid = (side - 1) / 2;
    for (let i = 0; i < N; i++) {
      const b = Math.floor(i / per), k = i - b * per;
      const bx = b % bc, by = Math.floor(b / bc) % br;
      tx[i] = bx * cw + cw * 0.5 + (k % side - mid) * sp;
      ty[i] = by * ch + ch * 0.5 + (Math.floor(k / side) - mid) * sp;
    }
  } else if (m === "grid" || m === "wave") {
    const cols = Math.max(1, Math.ceil(Math.sqrt(N * W / H)));
    const rows = Math.max(1, Math.ceil(N / cols));
    const sx = W / (cols + 1);
    const sy = m === "wave" ? H * 0.62 / (rows + 1) : H / (rows + 1);
    const y0 = m === "wave" ? H * 0.19 : 0;
    for (let i = 0; i < N; i++) {
      const c = i % cols, r = Math.floor(i / cols);
      tx[i] = (c + 1) * sx;
      ty[i] = y0 + (r + 1) * sy + (m === "wave" ? Math.sin(c * 0.21 + r * 0.35) * H * 0.1 : 0);
    }
  } else {
    const K = 24;
    const R = Math.min(W / 1.5, H) * 0.46;
    const tri = K * (K + 1) / 2;
    let i = 0;
    for (let j = 0; j < K && i < N; j++) {
      const cnt = j === K - 1 ? N - i : Math.min(N - i, Math.round(N * (j + 1) / tri));
      const r = R * (j + 1) / K;
      for (let q = 0; q < cnt; q++, i++) {
        const a = q / cnt * Math.PI * 2 + j * 0.37;
        tx[i] = W * 0.5 + Math.cos(a) * r * 1.5;
        ty[i] = H * 0.5 + Math.sin(a) * r;
      }
    }
  }
  e.mode = m;
  e.age = 0;
  e.settled = false;
  return m;
});

export const sinkStep = (function sinkStep2(e, dt, t) {
  const h = Math.min(0.05, Math.max(0, dt || 0));
  e.age += h;
  const N = e.n, x = e.x, y = e.y, vx = e.vx, vy = e.vy, tx = e.tx, ty = e.ty, ph = e.ph;
  const k = e.k, c = e.c, age = e.age, st = e.stagger, wave = e.mode === "wave", tt = t || 0;
  let energy = 0;
  for (let i = 0; i < N; i++) {
    if (age < ph[i] * st) continue;
    const gx = tx[i];
    const gy = wave ? ty[i] + Math.sin(tt * 1.8 + gx * 0.011 + ph[i] * 0.6) * 10 : ty[i];
    let u = vx[i] + ((gx - x[i]) * k - vx[i] * c) * h;
    let v = vy[i] + ((gy - y[i]) * k - vy[i] * c) * h;
    vx[i] = u;
    vy[i] = v;
    x[i] += u * h;
    y[i] += v * h;
    energy += u * u + v * v;
  }
  e.energy = N ? energy / N : 0;
  e.settled = age > st && e.energy < 0.05;
  return e.energy;
});

export const sinkDraw = (function sinkDraw2(e, ctx, view, size, pass, thr) {
  const N = e.n, x = e.x, y = e.y, vx = e.vx, vy = e.vy;
  const s = view.s, ox = view.ox, oy = view.oy, half = size * 0.5;
  const x0 = view.x0 - half, x1 = view.x1 + half, y0 = view.y0 - half, y1 = view.y1 + half;
  const t2 = (thr || 40) * (thr || 40);
  const p = pass == null ? -1 : pass;
  let drawn = 0;
  for (let i = 0; i < N; i++) {
    const px = ox + x[i] * s;
    if (px < x0 || px > x1) continue;
    const py = oy + y[i] * s;
    if (py < y0 || py > y1) continue;
    if (p !== -1) {
      const fast = vx[i] * vx[i] + vy[i] * vy[i] > t2;
      if (p === 1 !== fast) continue;
    }
    ctx.rect(px - half, py - half, size, size);
    drawn++;
  }
  return drawn;
});

export const sinkGuides = (function sinkGuides2(e, ctx, view, stride) {
  const N = e.n, ox0 = e.ox, oy0 = e.oy, tx = e.tx, ty = e.ty;
  const s = view.s, ox = view.ox, oy = view.oy;
  const st = Math.max(1, stride | 0);
  let drawn = 0;
  for (let i = 0; i < N; i += st) {
    const ax = ox + ox0[i] * s, ay = oy + oy0[i] * s, bx = ox + tx[i] * s, by = oy + ty[i] * s;
    if (ax < view.x0 && bx < view.x0 || ax > view.x1 && bx > view.x1 || ay < view.y0 && by < view.y0 || ay > view.y1 && by > view.y1) continue;
    ctx.moveTo(ax, ay);
    ctx.lineTo(bx, by);
    drawn++;
  }
  return drawn;
});

export const cosmicEase = (t) => {
  const c = t < 0 ? 0 : t > 1 ? 1 : t;
  return c < 0.5 ? 4 * c * c * c : 1 - Math.pow(-2 * c + 2, 3) / 2;
};

export const cosmicSpring = (cur, target, vel, dt, k = 180, c = 20) => {
  const h = Math.min(0.05, Math.max(0, dt || 0));
  const nv = vel + ((target - cur) * k - vel * c) * h;
  const nx = cur + nv * h;
  return [nx, nv];
};

export const cosmicNgon = (n) =>
  Array.from({ length: n }, (_, i) => {
    const a = -Math.PI / 2 + (i / n) * Math.PI * 2;
    return [Math.cos(a), Math.sin(a)];
  });

export const cosmicPolyInto = (verts, k, out) => {
  const n = verts.length;
  const seg = k * n;
  const i = Math.floor(seg) % n;
  const f = seg - Math.floor(seg);
  const a = verts[i];
  const b = verts[(i + 1) % n];
  out[0] = a[0] + (b[0] - a[0]) * f;
  out[1] = a[1] + (b[1] - a[1]) * f;
};
