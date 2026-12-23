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
  const lh = o.lineH || 20, pad = o.codePad == null ? 4 : o.codePad, cache2 = o.cache;
  const W = Math.max(1, maxW);
  let curFont = null;
  const meas = (f, str, keep) => {
    const key = keep && cache2 ? f + "" + str : null;
    if (key) {
      const v = cache2.get(key);
      if (v !== void 0) return v;
    }
    if (curFont !== f) {
      ctx.font = f;
      curFont = f;
    }
    const w = ctx.measureText(str).width;
    if (key) {
      if (cache2.size > 4e3) cache2.clear();
      cache2.set(key, w);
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
  let needsResize = false;
  function applyResize() {
    const dpr = Math.min(3, typeof devicePixelRatio === "number" && devicePixelRatio || 1);
    const r = canvas.getBoundingClientRect();
    state.w = r.width;
    state.h = r.height;
    state.dpr = dpr;
    const bw = Math.round(r.width * dpr);
    const bh = Math.round(r.height * dpr);
    if (canvas.width !== bw || canvas.height !== bh) {
      canvas.width = bw;
      canvas.height = bh;
    }
    if (o.onResize) o.onResize(state);
  }
  function resize() {
    needsResize = true;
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
    if (needsResize) {
      needsResize = false;
      applyResize();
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
  applyResize();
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
      const clean2 = {};
      for (const f of SCHEMA) if (p[f] !== void 0) clean2[f] = p[f];
      if (!clean2.type) clean2.type = Array.isArray(p.enum) ? "string" : "string";
      properties[k] = clean2;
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
  const esc4 = (v) => String(v).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
  const VOID = { input: 1, br: 1, img: 1, meta: 1 };
  const out = (d) => {
    if (d == null) return "";
    if (typeof d === "string") return esc4(d);
    const at = d.attrs || {};
    let s = "<" + d.tag;
    for (const k of Object.keys(at)) {
      const v = at[k];
      if (v == null || v === false) continue;
      s += " " + k + (v === "" || v === true ? "" : '="' + esc4(v) + '"');
    }
    s += ">";
    if (VOID[d.tag]) return s;
    if (d.text != null) s += esc4(d.text);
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

export const projectRect = (function projectRect2(r, scrollY2, scale) {
  const s = scale || 1;
  return "translate3d(" + (+r.x).toFixed(2) + "px," + (r.y - (scrollY2 || 0)).toFixed(2) + "px,0)" + (s !== 1 ? " scale(" + s.toFixed(4) + ")" : "");
});

export const createPromoter = (function createPromoter2(opts) {
  const o = opts || {};
  const st = { active: null, transform: "", size: "", promotions: 0, demotions: 0, last: null };
  const el = (k) => (o.elements || {})[k] || null;
  function place(r, scrollY2) {
    const e = el(st.active);
    if (!e || !r) return false;
    const tf = "translate3d(" + (+r.x).toFixed(2) + "px," + (r.y - (scrollY2 || 0)).toFixed(2) + "px,0)";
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
  function promote(key, r, scrollY2) {
    const e = el(key);
    if (!e || !r) return null;
    if (st.active === key) {
      place(r, scrollY2);
      return e;
    }
    if (st.active) demote("switch");
    const v = o.read ? o.read(key) : "";
    e.value = v == null ? "" : String(v);
    st.active = key;
    st.transform = "";
    st.size = "";
    st.promotions++;
    place(r, scrollY2);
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
export function expandCosmComponents(src, registry = {}, opts = {}) {
  const maxDepth = opts.maxDepth ?? 12;
  const raw = String(src || "");
  if (!raw.includes("@use") && !raw.includes("@def")) return raw;
  const defs = { ...registry };
  const lines = raw.replace(/\r\n?/g, "\n").split("\n");
  const bodyLines = [];
  for (let i = 0; i < lines.length; i++) {
    const m = lines[i].match(/^(\s*)@def\s+([A-Za-z0-9_-]+)\s*$/);
    if (m) {
      const defIndent = m[1].length;
      const name = m[2];
      const tpl = [];
      let baseIndent = null;
      while (i + 1 < lines.length) {
        const next = lines[i + 1];
        if (!next.trim()) {
          tpl.push("");
          i++;
          continue;
        }
        const ind = next.match(/^\s*/)[0].length;
        if (ind <= defIndent) break;
        if (baseIndent === null) baseIndent = ind;
        tpl.push(next.slice(Math.min(ind, baseIndent)));
        i++;
      }
      defs[name] = tpl.join("\n").replace(/\n+$/, "");
      continue;
    }
    bodyLines.push(lines[i]);
  }
  const parseArgs = (argStr) => {
    const props = {};
    const re = /([A-Za-z0-9_-]+)=(?:"([^"]*)"|'([^']*)'|(\S+))/g;
    let m;
    while ((m = re.exec(argStr)) !== null) {
      props[m[1]] = m[2] ?? m[3] ?? m[4] ?? "";
    }
    return props;
  };
  const expand = (text, stack) => {
    if (stack.length > maxDepth) {
      const err = new Error(`Component expansion exceeded max depth (${maxDepth}): ${stack.join(" -> ")}`);
      err.code = "COMPONENT_DEPTH_EXCEEDED";
      throw err;
    }
    const inLines = text.split("\n");
    const out = [];
    for (let i = 0; i < inLines.length; i++) {
      const line = inLines[i];
      const m = line.match(/^(\s*)@use\s+([A-Za-z0-9_-]+)(?:\s+(.*))?$/);
      if (!m) {
        out.push(line);
        continue;
      }
      const indent = m[1];
      const name = m[2];
      const props = parseArgs(m[3] || "");
      if (stack.includes(name)) {
        const err = new Error(`Component cycle detected: ${[...stack, name].join(" -> ")}`);
        err.code = "COMPONENT_CYCLE";
        throw err;
      }
      const tpl = defs[name];
      if (typeof tpl !== "string") {
        const err = new Error(`Unknown COSM component: ${name}`);
        err.code = "COMPONENT_NOT_FOUND";
        throw err;
      }
      const slotLines = [];
      let slotBase = null;
      while (i + 1 < inLines.length) {
        const next = inLines[i + 1];
        if (!next.trim()) {
          slotLines.push("");
          i++;
          continue;
        }
        const nInd = next.match(/^\s*/)[0].length;
        if (nInd <= indent.length) break;
        if (slotBase === null) slotBase = nInd;
        slotLines.push(next.slice(Math.min(nInd, slotBase)));
        i++;
      }
      const slotRaw = slotLines.join("\n").replace(/\n+$/, "");
      const slotExpanded = slotRaw ? expand(slotRaw, stack) : "";
      const renderedLines = [];
      for (const tLine of tpl.split("\n")) {
        const slotMatch = tLine.match(/^(\s*)\{\{\s*children\s*\}\}\s*$/);
        if (slotMatch) {
          if (slotExpanded) {
            for (const sl of slotExpanded.split("\n")) {
              renderedLines.push(sl ? indent + slotMatch[1] + sl : "");
            }
          }
          continue;
        }
        const replaced = tLine.replace(/\{\{\s*([A-Za-z0-9_-]+)(?:\|([^}]*))?\s*\}\}/g, (_, k, defVal) => {
          return Object.prototype.hasOwnProperty.call(props, k) ? props[k] : defVal ?? "";
        });
        renderedLines.push(replaced ? indent + replaced : "");
      }
      const expandedBlock = expand(renderedLines.join("\n"), [...stack, name]);
      out.push(expandedBlock);
    }
    return out.join("\n");
  };
  return expand(bodyLines.join("\n"), []);
}
export function cosmToJson(src, opts = {}) {
  src = expandCosmComponents(src, opts?.components, opts);
  const TAG_MAP = {
    col: "col",
    row: "row",
    h: "heading",
    heading: "heading",
    t: "text",
    text: "text",
    m: "metric",
    metric: "metric",
    btn: "button",
    button: "button",
    sld: "slider",
    slider: "slider",
    tgl: "toggle",
    toggle: "toggle",
    sel: "select",
    select: "select",
    chk: "checkbox",
    checkbox: "checkbox",
    fld: "field",
    field: "field",
    ta: "textarea",
    textarea: "textarea",
    tbl: "table",
    table: "table",
    bar: "bar",
    kv: "kv",
    prog: "progress",
    progress: "progress",
    bdg: "badge",
    b: "badge",
    badge: "badge",
    spk: "sparkline",
    sparkline: "sparkline",
    code: "code",
    hr: "divider",
    divider: "divider",
    link: "link",
    a: "link",
    video: "video",
    vid: "video",
    s3d: "scene3d",
    scene3d: "scene3d",
    swarm: "swarm",
    tabs: "tabs",
    tab: "tab"
  };
  const tokenizeLine = (line) => {
    const out = [];
    let i = 0, n = line.length;
    while (i < n) {
      while (i < n && (line[i] === " " || line[i] === "	")) i++;
      if (i >= n) break;
      if (line[i] === '"' || line[i] === "'") {
        const q = line[i++];
        let buf = "";
        while (i < n && line[i] !== q) {
          if (line[i] === "\\" && i + 1 < n) {
            i++;
            buf += line[i++];
          } else buf += line[i++];
        }
        if (i < n && line[i] === q) i++;
        out.push({ q: true, v: buf });
      } else {
        let s = i;
        while (i < n && line[i] !== " " && line[i] !== "	") {
          if ((line[i] === '"' || line[i] === "'") && i > s && line[i - 1] === "=") {
            const q = line[i++];
            while (i < n && line[i] !== q) {
              if (line[i] === "\\" && i + 1 < n) i++;
              i++;
            }
            if (i < n) i++;
          } else i++;
        }
        out.push({ q: false, v: line.slice(s, i) });
      }
    }
    return out;
  };
  const parseVal = (v) => {
    if (v === "true") return true;
    if (v === "false") return false;
    if (/^-?\d+(\.\d+)?$/.test(v)) return Number(v);
    if (typeof v === "string" && v.startsWith("[") && v.endsWith("]")) {
      try {
        const parsed = JSON.parse(v);
        if (Array.isArray(parsed)) return parsed;
      } catch {
      }
      const inner = v.slice(1, -1).trim();
      if (!inner) return [];
      return inner.split(",").map((s) => s.trim().replace(/^["']|["']$/g, "")).filter(Boolean);
    }
    return v;
  };
  const splitProps = (tokens) => {
    const pos = [], props = {};
    for (const tok of tokens) {
      if (!tok.q && tok.v.startsWith("#") && tok.v.length > 1) props.id = tok.v.slice(1);
      else if (!tok.q && tok.v.includes("=") && !tok.v.startsWith("=")) {
        const eq = tok.v.indexOf("="), k = tok.v.slice(0, eq);
        let raw = tok.v.slice(eq + 1);
        if (raw.startsWith('"') && raw.endsWith('"') || raw.startsWith("'") && raw.endsWith("'")) raw = raw.slice(1, -1);
        props[k] = parseVal(raw);
      } else pos.push(tok);
    }
    return { pos, props };
  };
  const parseTableRow = (raw) => raw.split("|").map((c) => parseVal(c.trim())).filter((_, i, a) => !(a.length === 1 && a[0] === ""));
  const lines = String(src || "").replace(/\r\n?/g, "\n").split("\n");
  const root = { type: "col", children: [] };
  const stack = [{ indent: -1, node: root }];
  for (let li = 0; li < lines.length; li++) {
    const raw = lines[li];
    if (!raw.trim() || raw.trim().startsWith("//")) continue;
    const indent = raw.match(/^\s*/)[0].length;
    const trimmed = raw.trim();
    while (stack.length > 1 && stack[stack.length - 1].indent >= indent) stack.pop();
    const parent = stack[stack.length - 1].node;
    if (parent.type === "table" && trimmed.includes("|")) {
      parent.rows.push(parseTableRow(trimmed));
      continue;
    }
    if (parent.type === "kv" && trimmed.includes(":")) {
      const idx = trimmed.indexOf(":");
      parent.items.push({ k: trimmed.slice(0, idx).trim(), v: trimmed.slice(idx + 1).trim() });
      continue;
    }
    if (parent.type === "bar" && !TAG_MAP[trimmed.split(/\s+/)[0]]) {
      const toks = tokenizeLine(trimmed);
      if (toks.length >= 2) {
        parent.items.push({ label: toks[0].v, value: parseVal(toks[1].v) });
        continue;
      }
    }
    const firstWord = trimmed.split(/\s+/)[0];
    const type = TAG_MAP[firstWord];
    if (!type) continue;
    let node;
    if (type === "table" && trimmed.includes("|")) {
      const pipeIdx = trimmed.indexOf("|");
      const { props } = splitProps(tokenizeLine(trimmed.slice(firstWord.length, pipeIdx)));
      const cols = trimmed.slice(pipeIdx + 1).split("|").map((s) => s.trim()).filter(Boolean);
      node = { type: "table", ...props, columns: cols, rows: [] };
    } else {
      const { pos, props } = splitProps(tokenizeLine(trimmed.slice(firstWord.length)));
      node = { type, ...props };
      switch (type) {
        case "col":
        case "row":
          node.children = [];
          break;
        case "heading":
        case "text": {
          const rest = [...pos];
          if (type === "text" && rest.length >= 2 && !rest[rest.length - 1].q && ["fg", "mut", "acc"].includes(rest[rest.length - 1].v)) {
            node.tone = rest.pop().v;
          }
          node.text = rest.map((t) => t.v).join(" ");
          break;
        }
        case "metric":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1]) node.value = parseVal(pos[1].v);
          for (let k = 2; k < pos.length; k++) {
            const v = pos[k].v;
            if (/^[+-]\d+(\.\d+)?%$/.test(v)) node.delta = Number(v.slice(0, -1));
            else if (!node.unit) node.unit = v;
          }
          break;
        case "button":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1] && (pos[1].v === "primary" || pos[1].v === "ghost" || pos[1].v === "danger")) node.variant = pos[1].v;
          break;
        case "slider":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1] && pos[1].v.includes("..")) {
            const [mn, mx] = pos[1].v.split("..").map(Number);
            node.min = mn;
            node.max = mx;
          }
          if (pos[2]) node.value = parseVal(pos[2].v);
          break;
        case "toggle":
        case "checkbox":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1]) {
            const on = pos[1].v === "on" || pos[1].v === "true";
            if (type === "toggle") node.value = on;
            else node.checked = on;
          }
          break;
        case "select":
          if (pos[0]) node.label = pos[0].v;
          if (trimmed.includes("|")) node.options = trimmed.slice(trimmed.indexOf("|") + 1).split("|").map((s) => s.trim()).filter(Boolean);
          break;
        case "field":
        case "textarea":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1]) node.placeholder = pos[1].v;
          break;
        case "progress":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1]) node.value = parseVal(pos[1].v);
          break;
        case "badge":
          if (pos[0]) node.text = pos[0].v;
          if (pos[1]) node.tone = pos[1].v;
          break;
        case "sparkline":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1] && pos[1].v.includes(",")) node.data = pos[1].v.split(",").map(Number);
          break;
        case "kv":
        case "bar":
          node.items = [];
          break;
        case "tabs":
          node.tabs = [];
          break;
        case "tab":
          node.label = pos[0]?.v || "Tab";
          node.children = [];
          break;
        case "link":
          if (pos[0]) node.label = pos[0].v;
          if (pos[1] && !node.href) node.href = pos[1].v;
          break;
        case "video":
          if (pos[0]) node.src = pos[0].v;
          if (pos[1]) node.title = pos[1].v;
          break;
      }
    }
    if (parent.type === "tabs" && node.type === "tab") {
      const childCol = { type: "col", children: [] };
      parent.tabs.push({ id: node.id || node.label.toLowerCase().replace(/\W+/g, "-"), label: node.label, child: childCol });
      stack.push({ indent, node: childCol });
    } else if (Array.isArray(parent.children)) {
      parent.children.push(node);
      if (["col", "row", "table", "kv", "bar", "tabs"].includes(node.type)) stack.push({ indent, node });
    }
  }
  return root.children.length === 1 ? root.children[0] : root;
}
export function jsonToCosm(node, depth = 0) {
  if (!node || typeof node !== "object") return "";
  const pad = "  ".repeat(depth);
  const q = (s) => /[\s"'=|#]/.test(String(s)) || s === "" ? JSON.stringify(String(s)) : String(s);
  const id = node.id ? ` #${node.id}` : "";
  const extra = (skip) => Object.entries(node).filter(([k, v]) => !skip.includes(k) && v !== void 0 && typeof v !== "object").map(([k, v]) => ` ${k}=${typeof v === "string" && /\s/.test(v) ? JSON.stringify(v) : v}`).join("");
  switch (node.type) {
    case "col":
    case "row":
      return [`${pad}${node.type}${id}${extra(["type", "id", "children"])}`, ...(node.children || []).map((c) => jsonToCosm(c, depth + 1)).filter(Boolean)].join("\n");
    case "heading":
      return `${pad}h${id} ${q(node.text)}${extra(["type", "id", "text"])}`;
    case "text":
      return `${pad}t${id} ${q(node.text)}${extra(["type", "id", "text"])}`;
    case "metric":
      return `${pad}m${id} ${q(node.label)}${node.value != null ? " " + q(node.value) + (node.unit ? " " + q(node.unit) : "") : node.unit ? " unit=" + q(node.unit) : ""}${typeof node.delta === "number" ? " " + (node.delta >= 0 ? "+" : "") + node.delta + "%" : ""}${extra(["type", "id", "label", "value", "unit", "delta"])}`;
    case "sparkline":
      return `${pad}spk${id} ${q(node.label || "")}${Array.isArray(node.data) ? " " + node.data.join(",") : ""}${extra(["type", "id", "label", "data"])}`;
    case "button":
      return `${pad}btn${id} ${q(node.label)}${node.variant ? " " + node.variant : ""}${extra(["type", "id", "label", "variant"])}`;
    case "slider":
      return `${pad}sld${id} ${q(node.label)} ${node.min ?? 0}..${node.max ?? 100} ${node.value ?? 0}${extra(["type", "id", "label", "min", "max", "value"])}`;
    case "table":
      return [`${pad}tbl${id}${extra(["type", "id", "columns", "rows"])} | ${(node.columns || []).join(" | ")}`, ...(node.rows || []).map((r) => `${pad}  ${r.join(" | ")}`)].join("\n");
    case "kv":
      return [`${pad}kv${id}`, ...(node.items || []).map((it) => `${pad}  ${it.k}: ${it.v}`)].join("\n");
    case "divider":
      return `${pad}hr`;
    default:
      return `${pad}${node.type}${id}${extra(["type", "id"])}`;
  }
}
export function applyCosmPatch(spec, patchText) {
  if (!spec || typeof spec !== "object" || typeof patchText !== "string" || !patchText.trim()) return spec;
  const root = JSON.parse(JSON.stringify(spec));
  function tokLine(s) {
    const out = [];
    let i = 0;
    while (i < s.length) {
      while (i < s.length && /\s/.test(s[i])) i++;
      if (i >= s.length) break;
      if (s[i] === '"') {
        let j = i + 1, v = "";
        while (j < s.length && s[j] !== '"') {
          if (s[j] === "\\" && j + 1 < s.length) {
            v += s[j + 1];
            j += 2;
          } else v += s[j++];
        }
        out.push({ v, q: true });
        i = j + 1;
      } else {
        let j = i;
        while (j < s.length && !/\s/.test(s[j])) {
          if (s[j] === '"') {
            j++;
            while (j < s.length && s[j] !== '"') {
              if (s[j] === "\\") j++;
              j++;
            }
          }
          j++;
        }
        out.push({ v: s.slice(i, j), q: false });
        i = j;
      }
    }
    return out;
  }
  function parseVal(v) {
    if (v === "true") return true;
    if (v === "false") return false;
    if (/^[+-]?\d+(\.\d+)?%$/.test(v)) return Number(v.slice(0, -1));
    if (/^[+-]?\d+(\.\d+)?$/.test(v)) return Number(v);
    return v;
  }
  function findById(node, id) {
    if (!node || typeof node !== "object") return null;
    if (node.id === id) return node;
    if (Array.isArray(node.children)) {
      for (const c of node.children) {
        const hit = findById(c, id);
        if (hit) return hit;
      }
    }
    if (Array.isArray(node.tabs)) {
      for (const t of node.tabs) {
        const hit = findById(t.child, id);
        if (hit) return hit;
      }
    }
    return null;
  }
  function deleteById(node, id) {
    if (!node || typeof node !== "object") return false;
    if (Array.isArray(node.children)) {
      const idx = node.children.findIndex((c) => c && c.id === id);
      if (idx !== -1) {
        node.children.splice(idx, 1);
        return true;
      }
      for (const c of node.children) if (deleteById(c, id)) return true;
    }
    if (Array.isArray(node.tabs)) {
      for (const t of node.tabs) if (deleteById(t.child, id)) return true;
    }
    return false;
  }
  for (const rawLine of patchText.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("//") || line.startsWith("#")) continue;
    const mSet = line.match(/^(?:set|@)\s+#([^\s]+)\s+(.+)$/i);
    if (mSet) {
      const target = findById(root, mSet[1]);
      if (!target) continue;
      for (const tok of tokLine(mSet[2])) {
        const eq = !tok.q ? tok.v.indexOf("=") : -1;
        if (eq > 0) {
          const k = tok.v.slice(0, eq);
          let v = tok.v.slice(eq + 1);
          if (v.startsWith('"') && v.endsWith('"')) v = v.slice(1, -1);
          target[k] = k === "delta" ? parseVal(v) : k === "text" || k === "label" || k === "tone" || k === "unit" || k === "expr" ? v : parseVal(v);
        } else if (tok.q) {
          if (target.type === "text" || target.type === "heading") target.text = tok.v;
          else target.label = tok.v;
        } else if (/^(brand|good|warn|bad|mut|fg|acc)$/.test(tok.v)) {
          target.tone = tok.v;
        } else if (/^[+-]\d+(\.\d+)?%$/.test(tok.v)) {
          target.delta = Number(tok.v.slice(0, -1));
        }
      }
      continue;
    }
    const mDel = line.match(/^(?:del|rm|-)\s+#([^\s]+)$/i);
    if (mDel) {
      deleteById(root, mDel[1]);
      continue;
    }
    const mAdd = line.match(/^(?:add|\+)\s+(?:under\s+#([^\s]+)\s+)?(.+)$/i);
    if (mAdd) {
      const parent = mAdd[1] ? findById(root, mAdd[1]) : root;
      if (!parent) continue;
      const compiled = cosmToJson(mAdd[2]);
      const child = compiled && compiled.type === "col" && Array.isArray(compiled.children) && compiled.children.length === 1 && !/^col\b/.test(mAdd[2].trim()) ? compiled.children[0] : compiled;
      if (child) {
        if (!Array.isArray(parent.children)) parent.children = [];
        parent.children.push(child);
      }
    }
  }
  return root;
}
export function cosmToHtml(input, opts = {}) {
  const spec = typeof input === "string" ? cosmToJson(input, opts) : input;
  const esc4 = (v) => String(v ?? "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  let h1Used = false;
  function render(node) {
    if (!node || typeof node !== "object") return "";
    const idAttr = node.id ? ` id="${esc4(node.id)}"` : "";
    switch (node.type) {
      case "col": {
        const cls = node.card ? "c-col c-card" : "c-col";
        return `<div${idAttr} class="${cls}">${(node.children || []).map(render).join("")}</div>`;
      }
      case "row": {
        const cls = node.card ? "c-row c-card" : "c-row";
        return `<div${idAttr} class="${cls}">${(node.children || []).map(render).join("")}</div>`;
      }
      case "heading": {
        const tag = !h1Used ? (h1Used = true, "h1") : "h2";
        return `<${tag}${idAttr} class="c-h">${esc4(node.text)}</${tag}>`;
      }
      case "text": {
        const tone = node.tone ? ` c-tone-${esc4(node.tone)}` : "";
        return `<p${idAttr} class="c-t${tone}">${esc4(node.text)}</p>`;
      }
      case "metric": {
        const d = typeof node.delta === "number" ? `<em class="c-delta ${node.delta <= 0 ? "good" : "warn"}">${node.delta > 0 ? "+" : ""}${node.delta}%</em>` : "";
        return `<div${idAttr} class="c-metric"><span>${esc4(node.label)}</span><strong>${esc4(node.value)}${node.unit ? ` <small>${esc4(node.unit)}</small>` : ""}</strong>${d}</div>`;
      }
      case "badge":
        return `<span${idAttr} class="c-badge c-tone-${esc4(node.tone || "brand")}">${esc4(node.label)}</span>`;
      case "button":
        return node.href ? `<a${idAttr} class="c-btn ${node.variant === "primary" ? "pri" : ""}" href="${esc4(node.href)}">${esc4(node.label)}</a>` : `<button${idAttr} type="button" class="c-btn ${node.variant === "primary" ? "pri" : ""}">${esc4(node.label)}</button>`;
      case "link":
        return `<a${idAttr} class="c-link" href="${esc4(node.href || "#")}">${esc4(node.label || node.href)}</a>`;
      case "video":
        return `<figure${idAttr} class="c-vid"><video controls playsinline preload="metadata" src="${esc4(node.src)}" aria-label="${esc4(node.title || "Demo video")}"></video>${node.title ? `<figcaption>${esc4(node.title)}</figcaption>` : ""}</figure>`;
      case "bar": {
        const items = node.items || [];
        const max = Math.max(1, ...items.map((x) => Number(x.value) || 0));
        return `<div${idAttr} class="c-bars">${items.map((it, i) => {
          const pct = Math.max(4, Math.round((Number(it.value) || 0) / max * 100));
          return `<div class="c-brow"><div class="c-bl"><strong>${esc4(it.label)}</strong><span>${esc4(it.value)}</span></div><div class="c-track"><div class="c-fill ${i === 0 ? "win" : ""}" style="width:${pct}%"></div></div></div>`;
        }).join("")}</div>`;
      }
      case "table": {
        const cols = node.columns || [];
        const rows = node.rows || [];
        return `<div${idAttr} class="c-tbl-wrap"><table class="c-tbl"><thead><tr>${cols.map((c) => `<th>${esc4(c)}</th>`).join("")}</tr></thead><tbody>${rows.map((r, ri) => `<tr${ri === 0 ? ' class="hl"' : ""}>${r.map((cell) => `<td>${esc4(cell)}</td>`).join("")}</tr>`).join("")}</tbody></table></div>`;
      }
      case "kv":
        return `<dl${idAttr} class="c-kv">${(node.items || []).map((it) => `<div><dt>${esc4(it.k)}</dt><dd>${esc4(it.v)}</dd></div>`).join("")}</dl>`;
      case "code":
        return `<pre${idAttr} class="c-code" role="region" tabindex="0" aria-label="${esc4(node.label || "Code block")}"><code>${esc4(node.code || "")}</code></pre>`;
      case "divider":
        return `<hr class="c-hr" />`;
      default:
        return "";
    }
  }
  return render(spec);
}
export function cosmicApp(cosmSource, opts = {}) {
  const title = opts.title || "cosmic app";
  const description = opts.description || "Live edge app compiled from pure COSM wire.";
  let liveSpec = typeof cosmSource === "string" ? cosmToJson(cosmSource) : cosmSource;
  const rawCosm = typeof cosmSource === "string" ? cosmSource : jsonToCosm(cosmSource);
  const HEADERS = {
    "strict-transport-security": "max-age=31536000; includeSubDomains; preload",
    "x-content-type-options": "nosniff",
    "referrer-policy": "strict-origin-when-cross-origin",
    "content-security-policy": "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src 'self' https://fonts.gstatic.com; img-src 'self' data: blob:; media-src 'self'; connect-src 'self'; frame-ancestors 'self'"
  };
  function pageHtml(spec) {
    const body = cosmToHtml(spec);
    const esc4 = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
    return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>${esc4(title)}</title>
<meta name="description" content="${esc4(description)}">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Google+Sans+Code:wght@400;600;700&family=Google+Sans+Flex:opsz,wght@6..144,400..800&display=swap" rel="stylesheet">
<style>
  :root{--bg:#141312;--card:#1b1a18;--panel:#121110;--fg:#faf9f7;--mut:#a29d97;--line:#2c2a27;--brand:#f38020;--gold:#e8b959;--good:#34d399;--bad:#ff5c66}
  *{box-sizing:border-box}
  body{margin:0;background:var(--bg);color:var(--fg);font:400 15px/1.55 "Google Sans Flex",system-ui,sans-serif;-webkit-font-smoothing:antialiased}
  main{max-width:980px;margin:0 auto;padding:24px 18px 48px}
  .c-col{display:flex;flex-direction:column;gap:14px}
  .c-row{display:grid;grid-template-columns:repeat(auto-fit,minmax(175px,1fr));gap:12px}
  .c-card{background:var(--card);border:1px solid var(--line);border-radius:14px;padding:18px}
  h1.c-h{margin:0;font-size:clamp(24px,3.6vw,34px);line-height:1.15;letter-spacing:-.02em}
  h2.c-h{margin:0;font-size:18px;line-height:1.25}
  .c-t{margin:0;font-size:14px;line-height:1.5}.c-tone-mut{color:var(--mut)}
  .c-metric{background:var(--card);border:1px solid var(--line);border-radius:12px;padding:12px 14px;display:flex;flex-direction:column;gap:2px}
  .c-metric span{font-size:11.5px;color:var(--mut)}
  .c-metric strong{font:700 22px/1.15 "Google Sans Code",monospace}
  .c-metric small{font-size:12px;color:var(--mut)}
  .c-delta{font-style:normal;font:600 11.5px/1 "Google Sans Code",monospace}.c-delta.good{color:var(--good)}.c-delta.warn{color:var(--gold)}
  .c-badge{display:inline-flex;align-items:center;padding:3px 9px;border-radius:99px;font:700 11.5px/1 "Google Sans Code",monospace;background:rgba(243,128,32,.14);color:var(--brand);border:1px solid rgba(243,128,32,.35)}
  .c-badge.c-tone-good{background:rgba(52,211,153,.14);color:var(--good);border-color:rgba(52,211,153,.35)}
  .c-badge.c-tone-bad{background:rgba(255,92,102,.14);color:var(--bad);border-color:rgba(255,92,102,.35)}
  .c-btn{display:inline-flex;align-items:center;justify-content:center;gap:6px;background:#262320;color:var(--fg);border:1px solid #3a3632;border-radius:8px;padding:8px 13px;font:600 13px/1 inherit;text-decoration:none;cursor:pointer}
  .c-btn.pri{background:var(--brand);color:#141312;border-color:var(--brand)}
  .c-bars{display:flex;flex-direction:column;gap:9px}
  .c-bl{display:flex;justify-content:space-between;font-size:12.5px;margin-bottom:3px}.c-bl span{font-family:"Google Sans Code",monospace;color:var(--mut)}
  .c-track{height:9px;background:var(--panel);border-radius:99px;overflow:hidden}.c-fill{height:100%;background:#6b655f;border-radius:99px}.c-fill.win{background:var(--brand)}
  .c-tbl-wrap{overflow-x:auto}.c-tbl{width:100%;border-collapse:collapse;font-size:13px}
  .c-tbl th,.c-tbl td{text-align:left;padding:8px 9px;border-bottom:1px solid var(--line)}.c-tbl th{color:var(--mut);font-size:11.5px}
  .c-tbl tr.hl td{background:rgba(243,128,32,.09);font-weight:600}
  .c-kv{margin:0;display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:9px}
  .c-kv>div{background:var(--panel);border:1px solid var(--line);border-radius:9px;padding:9px 11px}
  .c-kv dt{font-size:11px;color:var(--brand);font-weight:700;text-transform:uppercase;letter-spacing:.06em;margin-bottom:2px}
  .c-kv dd{margin:0;font-size:12.5px}
  .c-code{margin:0;background:var(--panel);border:1px solid var(--line);border-radius:9px;padding:11px;font:400 12px/1.5 "Google Sans Code",monospace;overflow:auto}
  .c-hr{border:0;border-top:1px solid var(--line);margin:4px 0}
</style>
</head>
<body>
<main id="app">${body}</main>
<script>
document.addEventListener('click', async (e) => {
  const btn = e.target.closest('button[id]');
  if (!btn) return;
  try {
    const res = await fetch('./action', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ id: btn.id }) });
    if (res.ok) {
      const data = await res.json();
      if (data && data.html) document.getElementById('app').innerHTML = data.html;
    }
  } catch {}
});
<\/script>
</body>
</html>`;
  }
  return {
    async fetch(request, env, ctx) {
      const url = new URL(request.url);
      const p = url.pathname;
      if (p.endsWith("/cosm")) return new Response(rawCosm, { headers: { "content-type": "text/plain; charset=utf-8", ...HEADERS } });
      if (p.endsWith("/spec.json")) return new Response(JSON.stringify(liveSpec, null, 2), { headers: { "content-type": "application/json; charset=utf-8", ...HEADERS } });
      if (request.method === "POST" && (p.endsWith("/action") || p.endsWith("/patch"))) {
        const body = await request.json().catch(() => ({}));
        if (typeof body.patch === "string") {
          liveSpec = applyCosmPatch(liveSpec, body.patch);
        } else if (typeof opts.onAction === "function") {
          const out = await opts.onAction({ id: body.id, body, spec: liveSpec, env, ctx });
          if (typeof out === "string") liveSpec = applyCosmPatch(liveSpec, out);
          else if (out && typeof out === "object" && out.type) liveSpec = out;
        }
        return new Response(JSON.stringify({ ok: true, spec: liveSpec, html: cosmToHtml(liveSpec) }), {
          headers: { "content-type": "application/json; charset=utf-8", ...HEADERS }
        });
      }
      return new Response(pageHtml(liveSpec), { headers: { "content-type": "text/html; charset=utf-8", ...HEADERS } });
    }
  };
}
