// UltraLang UI Browser Bridge (`examples/ui_web/ui_web.js`)
// Loads zero-import UltraLang `.wasm` (`ui_web.wasm` or `gallery.wasm`), blits
// RGBA8888 `UiFramebuffer` to `<canvas>` via Canvas 2D (`ImageData`) or optional
// WebGL2 (`?renderer=webgl2`), mirrors `UiSemLog`/`UiSemUpdate` into a visually-hidden
// ARIA DOM overlay with two-way focus/activation/value sync, and feeds pointer,
// wheel, keyboard, and resize events back into `ui_web_*` exports.

const MOD_SHIFT = 1;
const MOD_CTRL  = 2;
const MOD_ALT   = 4;
const MOD_META  = 8;

// Semantic role IDs aligned 1-for-1 with `lib/ui/sem.ultra` (`UI_SEM_ROLE_*`)
const SEM_ROLES = {
  0:  'none',
  1:  'application',
  2:  'group',
  3:  'button',
  4:  'checkbox',
  5:  'radio',
  6:  'switch',
  7:  'slider',
  8:  'textbox',
  9:  'status',
  10: 'heading',
  11: 'list',
  12: 'listitem',
  13: 'tablist',
  14: 'tab',
  15: 'dialog',
  16: 'menu',
  17: 'menuitem',
  18: 'progressbar',
};

const SEM_FLAG_FOCUSED     = 1;
const SEM_FLAG_DISABLED    = 2;
const SEM_FLAG_CHECKED     = 4;
const SEM_FLAG_SELECTED    = 8;
const SEM_FLAG_EXPANDED    = 16;
const SEM_FLAG_MODAL       = 32;
const SEM_FLAG_LIVE_POLITE = 64;
const SEM_FLAG_LIVE_ASSERT = 128;
const SEM_FLAG_FOCUSABLE   = 256;

const textDecoder = new TextDecoder();
const textEncoder = new TextEncoder();

function readMods(e) {
  return (e.shiftKey ? MOD_SHIFT : 0) |
         (e.ctrlKey  ? MOD_CTRL  : 0) |
         (e.altKey   ? MOD_ALT   : 0) |
         (e.metaKey  ? MOD_META  : 0);
}

function readCString(mem, ptr) {
  if (!ptr) return '';
  const u8 = new Uint8Array(mem.buffer);
  let end = ptr;
  while (end < u8.length && u8[end] !== 0) end++;
  return textDecoder.decode(u8.subarray(ptr, end));
}

function readSlice(mem, ptr, len) {
  if (!ptr || len <= 0) return '';
  return textDecoder.decode(new Uint8Array(mem.buffer, ptr, len));
}

function keyToCode(e) {
  if (e.key === 'Backspace')  return 8;
  if (e.key === 'Tab')        return 9;
  if (e.key === 'Enter')      return 13;
  if (e.key === 'Escape')     return 27;
  if (e.key === 'ArrowLeft')  return 37;
  if (e.key === 'ArrowUp')    return 38;
  if (e.key === 'ArrowRight') return 39;
  if (e.key === 'ArrowDown')  return 40;
  if (e.key.length === 1) {
    const cp = e.key.charCodeAt(0);
    if (cp >= 32 && cp <= 126) return cp;
  }
  return 0;
}

function createCanvas2DPresenter(canvas) {
  const ctx = canvas.getContext('2d', { alpha: false });
  let cachedBuf = null;
  let cachedImg = null;
  let cachedPtr = -1;
  let cachedW = 0;
  let cachedH = 0;

  return {
    name: 'Canvas 2D',
    present(mem, ptr, w, h) {
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
      if (cachedBuf !== mem.buffer || cachedPtr !== ptr || cachedW !== w || cachedH !== h) {
        cachedBuf = mem.buffer;
        cachedPtr = ptr;
        cachedW = w;
        cachedH = h;
        cachedImg = new ImageData(new Uint8ClampedArray(mem.buffer, ptr, w * h * 4), w, h);
      }
      ctx.putImageData(cachedImg, 0, 0);
    }
  };
}

function createWebGL2Presenter(canvas) {
  const gl = canvas.getContext('webgl2', { alpha: false, antialias: false, preserveDrawingBuffer: true });
  if (!gl) return null;

  const vsSrc = `#version 300 es
    out vec2 v_uv;
    void main() {
      vec2 p = vec2((gl_VertexID == 1) ? 3.0 : -1.0, (gl_VertexID == 2) ? 3.0 : -1.0);
      v_uv = vec2((p.x + 1.0) * 0.5, 1.0 - (p.y + 1.0) * 0.5);
      gl_Position = vec4(p, 0.0, 1.0);
    }`;
  const fsSrc = `#version 300 es
    precision mediump float;
    uniform sampler2D u_tex;
    in vec2 v_uv;
    out vec4 o_col;
    void main() { o_col = texture(u_tex, v_uv); }`;

  const compile = (type, src) => {
    const sh = gl.createShader(type);
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
      throw new Error(gl.getShaderInfoLog(sh));
    }
    return sh;
  };
  const prog = gl.createProgram();
  gl.attachShader(prog, compile(gl.VERTEX_SHADER, vsSrc));
  gl.attachShader(prog, compile(gl.FRAGMENT_SHADER, fsSrc));
  gl.linkProgram(prog);
  gl.useProgram(prog);

  const tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

  let texW = 0;
  let texH = 0;
  return {
    name: 'WebGL2',
    present(mem, ptr, w, h) {
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
      gl.viewport(0, 0, w, h);
      const view = new Uint8Array(mem.buffer, ptr, w * h * 4);
      gl.bindTexture(gl.TEXTURE_2D, tex);
      if (texW !== w || texH !== h) {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, view);
        texW = w;
        texH = h;
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, view);
      }
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
  };
}

// Mirror `UiSemLog` into a visually-hidden ARIA DOM layer, updating ONLY on `UiSemUpdate` diffs.
function createA11yBridge(ex, canvas, a11yRoot, onMutate) {
  if (!a11yRoot || typeof ex.ui_web_a11y_count !== 'function') {
    return { sync() {}, getStats() { return { count: 0, updates: 0, focus: -1 }; } };
  }

  let lastGen = -1;
  let updates = 0;
  let syncingFocus = false;

  const writeScratch = (str) => {
    const encoded = textEncoder.encode(str);
    const maxLen = Math.min(encoded.length, 255);
    const ptr = Number(ex.ui_web_a11y_scratch_ptr());
    new Uint8Array(ex.memory.buffer, ptr, maxLen).set(encoded.subarray(0, maxLen));
    return [ptr, maxLen];
  };

  function sync(force = false) {
    const gen = Number(ex.ui_web_a11y_gen());
    if (!force && gen === lastGen) return false;
    lastGen = gen;
    updates++;

    const count = Number(ex.ui_web_a11y_count());
    const focusIdx = Number(ex.ui_web_a11y_focus());
    const frag = document.createDocumentFragment();
    let focusedEl = null;

    for (let i = 0; i < count; i++) {
      const roleId = Number(ex.ui_web_a11y_role(BigInt(i)));
      const role = SEM_ROLES[roleId] || 'generic';
      const flags = Number(ex.ui_web_a11y_flags(BigInt(i)));
      const label = readSlice(
        ex.memory,
        Number(ex.ui_web_a11y_label_ptr(BigInt(i))),
        Number(ex.ui_web_a11y_label_len(BigInt(i)))
      );
      const val = readSlice(
        ex.memory,
        Number(ex.ui_web_a11y_value_ptr(BigInt(i))),
        Number(ex.ui_web_a11y_value_len(BigInt(i)))
      );
      const x = Number(ex.ui_web_a11y_rect(BigInt(i), 0n));
      const y = Number(ex.ui_web_a11y_rect(BigInt(i), 1n));
      const rw = Number(ex.ui_web_a11y_rect(BigInt(i), 2n));
      const rh = Number(ex.ui_web_a11y_rect(BigInt(i), 3n));

      const isTextbox = role === 'textbox';
      const isSlider  = role === 'slider';
      const el = document.createElement(isTextbox ? 'input' : 'div');
      el.id = `ultra-a11y-${i}`;
      el.dataset.semIdx = String(i);
      el.setAttribute('role', role);
      if (label) el.setAttribute('aria-label', label);

      if (isTextbox) {
        el.type = 'text';
        el.value = val;
        el.addEventListener('input', () => {
          const [p, l] = writeScratch(el.value);
          ex.ui_web_a11y_set_value(BigInt(i), BigInt(p), BigInt(l));
          onMutate();
        });
      } else if (val) {
        const num = parseFloat(val);
        if ((isSlider || role === 'progressbar') && !Number.isNaN(num)) {
          el.setAttribute('aria-valuenow', String(num));
          el.setAttribute('aria-valuemin', '0');
          el.setAttribute('aria-valuemax', num > 1 ? '100' : '1');
        }
        el.setAttribute('aria-valuetext', val);
      }

      if (role === 'checkbox' || role === 'switch' || role === 'radio') {
        el.setAttribute('aria-checked', (flags & SEM_FLAG_CHECKED) ? 'true' : 'false');
      }
      if (role === 'tab' || role === 'listitem' || role === 'menuitem') {
        if (flags & SEM_FLAG_SELECTED) el.setAttribute('aria-selected', 'true');
      }
      if (flags & SEM_FLAG_EXPANDED)    el.setAttribute('aria-expanded', 'true');
      if (flags & SEM_FLAG_DISABLED)    el.setAttribute('aria-disabled', 'true');
      if (flags & SEM_FLAG_MODAL)       el.setAttribute('aria-modal', 'true');
      if (flags & SEM_FLAG_LIVE_ASSERT) el.setAttribute('aria-live', 'assertive');
      else if (flags & SEM_FLAG_LIVE_POLITE) el.setAttribute('aria-live', 'polite');

      const focusable = (flags & SEM_FLAG_FOCUSABLE) !== 0 && (flags & SEM_FLAG_DISABLED) === 0;
      if (focusable) {
        el.tabIndex = (i === focusIdx) ? 0 : -1;
        el.addEventListener('focus', () => {
          if (syncingFocus) return;
          if (typeof ex.ui_web_a11y_focus_node === 'function') {
            ex.ui_web_a11y_focus_node(BigInt(i));
            onMutate();
          }
        });
        el.addEventListener('click', () => {
          ex.ui_web_a11y_activate(BigInt(i));
          onMutate();
        });
        el.addEventListener('keydown', (ev) => {
          if (!isTextbox && (ev.key === 'Enter' || ev.key === ' ')) {
            ev.preventDefault();
            ex.ui_web_a11y_activate(BigInt(i));
            onMutate();
          }
        });
      }

      el.style.position = 'absolute';
      el.style.left = `${x}px`;
      el.style.top = `${y}px`;
      el.style.width = `${Math.max(1, rw)}px`;
      el.style.height = `${Math.max(1, rh)}px`;

      if (i === focusIdx) focusedEl = el;
      frag.appendChild(el);
    }

    a11yRoot.replaceChildren(frag);
    if (focusedEl) {
      canvas.setAttribute('aria-activedescendant', focusedEl.id);
      a11yRoot.setAttribute('aria-activedescendant', focusedEl.id);
      if (document.activeElement === a11yRoot || a11yRoot.contains(document.activeElement)) {
        syncingFocus = true;
        focusedEl.focus({ preventScroll: true });
        syncingFocus = false;
      }
    } else {
      canvas.removeAttribute('aria-activedescendant');
      a11yRoot.removeAttribute('aria-activedescendant');
    }
    return true;
  }

  return {
    sync,
    getStats() {
      return {
        count: Number(ex.ui_web_a11y_count()),
        gen: lastGen,
        updates,
        focus: Number(ex.ui_web_a11y_focus()),
      };
    }
  };
}

export async function mountUltraUi({
  wasmUrl = './ui_web.wasm',
  canvas,
  a11yRoot = null,
  statusEl = null,
  width = 640,
  height = 440,
} = {}) {
  const params = new URLSearchParams(window.location.search);
  const wantWebGL = params.get('renderer') === 'webgl2';
  const presenter = (wantWebGL && createWebGL2Presenter(canvas)) || createCanvas2DPresenter(canvas);

  const resp = await fetch(wasmUrl);
  if (!resp.ok) throw new Error(`Failed to fetch ${wasmUrl}: ${resp.status}`);
  const bytes = await resp.arrayBuffer();
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const ex = instance.exports;

  const dpr = Math.max(1, Math.min(2, window.devicePixelRatio || 1));
  const backingScale = Math.max(1, Math.min(2, Number(params.get('dpr_backing')) || 1));
  const initW = Math.round(width * backingScale);
  const initH = Math.round(height * backingScale);
  canvas.style.width = `${width}px`;
  canvas.style.height = `${height}px`;
  canvas.tabIndex = 0;

  const tInit0 = performance.now();
  let fbPtr = Number(ex.ui_web_init(BigInt(initW), BigInt(initH)));
  const initWasmMs = performance.now() - tInit0;
  let w = Number(ex.ui_web_width());
  let h = Number(ex.ui_web_height());
  presenter.present(ex.memory, fbPtr, w, h);
  const initTotalMs = performance.now() - tInit0;

  let presents = 1;
  let lastWasmMs = initWasmMs;
  let lastTotalMs = initTotalMs;

  let a11y = null;
  const updateStatus = () => {
    const hash = readCString(ex.memory, Number(ex.ui_web_checksum_ptr()));
    const aStats = a11y ? a11y.getStats() : { count: 0, updates: 0, focus: -1 };
    if (statusEl) {
      statusEl.textContent = `${presenter.name} · ${w}×${h} (DPR ${dpr}) · frames ${presents} · a11y ${aStats.count} · blake3 ${hash.slice(0, 12)}…`;
    }
    window.__ultraUiState = {
      renderer: presenter.name,
      width: w,
      height: h,
      dpr,
      presents,
      blake3: hash,
      a11y: aStats,
      lastWasmMs,
      lastTotalMs,
    };
  };

  function stepFrame(ts, force = false) {
    if (force || Number(ex.ui_web_damage()) !== 0) {
      const t0 = performance.now();
      fbPtr = Number(ex.ui_web_frame(BigInt(Math.floor(ts))));
      const tWasm = performance.now();
      w = Number(ex.ui_web_width());
      h = Number(ex.ui_web_height());
      presenter.present(ex.memory, fbPtr, w, h);
      const tEnd = performance.now();
      lastWasmMs = tWasm - t0;
      lastTotalMs = tEnd - t0;
      presents++;
      a11y.sync();
      updateStatus();
      return true;
    }
    return false;
  }

  a11y = createA11yBridge(ex, canvas, a11yRoot, () => stepFrame(performance.now()));
  a11y.sync(true);
  updateStatus();

  const canvasCoords = (e) => {
    const r = canvas.getBoundingClientRect();
    const sx = r.width > 0 ? (w / r.width) : 1;
    const sy = r.height > 0 ? (h / r.height) : 1;
    return [Math.round((e.clientX - r.left) * sx), Math.round((e.clientY - r.top) * sy)];
  };

  canvas.addEventListener('pointerdown', (e) => {
    canvas.focus({ preventScroll: true });
    canvas.setPointerCapture?.(e.pointerId);
    const [x, y] = canvasCoords(e);
    ex.ui_web_pointer(1n, BigInt(x), BigInt(y), BigInt(e.buttons || 1), BigInt(readMods(e)));
  });

  canvas.addEventListener('pointerup', (e) => {
    const [x, y] = canvasCoords(e);
    ex.ui_web_pointer(2n, BigInt(x), BigInt(y), BigInt(e.buttons), BigInt(readMods(e)));
  });

  canvas.addEventListener('pointermove', (e) => {
    const [x, y] = canvasCoords(e);
    ex.ui_web_pointer(0n, BigInt(x), BigInt(y), BigInt(e.buttons), BigInt(readMods(e)));
  });

  canvas.addEventListener('wheel', (e) => {
    e.preventDefault();
    ex.ui_web_wheel(BigInt(Math.round(e.deltaX)), BigInt(Math.round(e.deltaY)));
  }, { passive: false });

  canvas.addEventListener('keydown', (e) => {
    const code = keyToCode(e);
    if (code) {
      e.preventDefault();
      ex.ui_web_key(BigInt(code), 1n, BigInt(readMods(e)));
    }
  });

  canvas.addEventListener('keyup', (e) => {
    const code = keyToCode(e);
    if (code) ex.ui_web_key(BigInt(code), 0n, BigInt(readMods(e)));
  });

  if (params.get('autosize') === '1' && typeof ResizeObserver !== 'undefined') {
    const ro = new ResizeObserver((entries) => {
      for (const ent of entries) {
        const nw = Math.max(320, Math.round(ent.contentRect.width));
        const nh = Math.max(300, Math.round(ent.contentRect.height));
        if (nw !== w || nh !== h) {
          ex.ui_web_resize(BigInt(nw), BigInt(nh));
        }
      }
    });
    ro.observe(canvas.parentElement || canvas);
  }

  // Optional synthetic interaction script via `?script=...` (semicolon-separated):
  //   move:x,y | down:x,y | up:x,y | click:x,y | type:text | key:Tab|Enter|...
  //   tab | shifttab | wheel:dx,dy | a11y_activate:i | a11y_set:i,val | settle
  const scriptParam = params.get('script');
  if (scriptParam) {
    let simMs = 16;
    const flush = (dt = 16) => { simMs += dt; stepFrame(simMs); };
    for (const raw of scriptParam.split(';')) {
      const cmd = raw.trim();
      if (!cmd) continue;
      const idx = cmd.indexOf(':');
      const op = idx >= 0 ? cmd.slice(0, idx) : cmd;
      const arg = idx >= 0 ? cmd.slice(idx + 1) : '';
      if (op === 'move' || op === 'down' || op === 'up' || op === 'click') {
        const [xs, ys] = arg.split(',');
        const x = BigInt(Math.round(Number(xs) || 0));
        const y = BigInt(Math.round(Number(ys) || 0));
        if (op === 'move') {
          ex.ui_web_pointer(0n, x, y, 0n, 0n); flush();
        } else if (op === 'down') {
          ex.ui_web_pointer(1n, x, y, 1n, 0n); flush();
        } else if (op === 'up') {
          ex.ui_web_pointer(2n, x, y, 0n, 0n); flush();
        } else {
          ex.ui_web_pointer(0n, x, y, 0n, 0n); flush();
          ex.ui_web_pointer(1n, x, y, 1n, 0n); flush();
          ex.ui_web_pointer(2n, x, y, 0n, 0n); flush();
        }
      } else if (op === 'type') {
        for (let i = 0; i < arg.length; i++) {
          const cp = BigInt(arg.charCodeAt(i));
          ex.ui_web_key(cp, 1n, 0n);
          ex.ui_web_key(cp, 0n, 0n);
        }
        flush();
      } else if (op === 'tab') {
        ex.ui_web_key(9n, 1n, 0n); ex.ui_web_key(9n, 0n, 0n); flush();
      } else if (op === 'shifttab') {
        ex.ui_web_key(9n, 1n, 1n); ex.ui_web_key(9n, 0n, 1n); flush();
      } else if (op === 'key') {
        const map = { Backspace: 8, Tab: 9, Enter: 13, Escape: 27, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40 };
        const cp = map[arg] || (arg.length === 1 ? arg.charCodeAt(0) : 0);
        if (cp) {
          ex.ui_web_key(BigInt(cp), 1n, 0n);
          ex.ui_web_key(BigInt(cp), 0n, 0n);
          flush();
        }
      } else if (op === 'wheel') {
        const [dxs, dys] = arg.split(',');
        ex.ui_web_wheel(BigInt(Math.round(Number(dxs) || 0)), BigInt(Math.round(Number(dys) || 0)));
        flush();
      } else if (op === 'a11y_activate') {
        if (typeof ex.ui_web_a11y_activate === 'function') {
          ex.ui_web_a11y_activate(BigInt(Number(arg) || 0));
          flush();
        }
      } else if (op === 'a11y_set') {
        const comma = arg.indexOf(',');
        if (comma >= 0 && typeof ex.ui_web_a11y_set_value === 'function') {
          const ni = Number(arg.slice(0, comma)) || 0;
          const val = arg.slice(comma + 1);
          const enc = textEncoder.encode(val);
          const sp = Number(ex.ui_web_a11y_scratch_ptr());
          new Uint8Array(ex.memory.buffer, sp, Math.min(enc.length, 255)).set(enc.subarray(0, 255));
          ex.ui_web_a11y_set_value(BigInt(ni), BigInt(sp), BigInt(Math.min(enc.length, 255)));
          flush();
        }
      } else if (op === 'settle') {
        for (let k = 0; k < 20; k++) {
          ex.ui_web_frame(BigInt(simMs += 32));
        }
        stepFrame(simMs += 32, true);
      }
    }
    window.__ultraUiScriptDone = true;
  }

  // Expose frame-cost & idle-damage micro-benchmark hook for Chrome CDP measurement
  window.__ultraUiMeasure = async ({ frames = 30, idleMs = 2000 } = {}) => {
    const wasmTimes = [];
    const totalTimes = [];
    let tSim = performance.now();
    for (let i = 0; i < frames; i++) {
      await new Promise((resolve) => requestAnimationFrame(() => {
        const t0 = performance.now();
        fbPtr = Number(ex.ui_web_frame(BigInt(Math.floor(tSim += 16))));
        const t1 = performance.now();
        w = Number(ex.ui_web_width());
        h = Number(ex.ui_web_height());
        presenter.present(ex.memory, fbPtr, w, h);
        const t2 = performance.now();
        a11y.sync();
        wasmTimes.push(t1 - t0);
        totalTimes.push(t2 - t0);
        presents++;
        resolve();
      }));
    }
    updateStatus();
    const idleStartPresents = presents;
    const idleStartDamage = Number(ex.ui_web_damage());
    await new Promise((resolve) => setTimeout(resolve, idleMs));
    const idlePresentsDelta = presents - idleStartPresents;
    const median = (arr) => {
      const s = [...arr].sort((a, b) => a - b);
      return s[Math.floor(s.length / 2)] || 0;
    };
    const mean = (arr) => arr.reduce((a, b) => a + b, 0) / Math.max(1, arr.length);
    return {
      renderer: presenter.name,
      width: w,
      height: h,
      dpr,
      frames,
      wasmMedianMs: Number(median(wasmTimes).toFixed(3)),
      wasmMeanMs: Number(mean(wasmTimes).toFixed(3)),
      totalMedianMs: Number(median(totalTimes).toFixed(3)),
      totalMeanMs: Number(mean(totalTimes).toFixed(3)),
      idleMs,
      idleStartDamage,
      idlePresentsDelta,
      a11y: a11y.getStats(),
    };
  };

  function tick(now) {
    stepFrame(now);
    requestAnimationFrame(tick);
  }
  requestAnimationFrame(tick);
  window.__ultraUiReady = true;
  return { exports: ex, presenter, a11y };
}
