// UltraLang UI Browser Bridge (`examples/ui_web/ui_web.js`)
// Loads zero-import UltraLang `.wasm`, blits RGBA8888 `UiFramebuffer` to `<canvas>`
// via Canvas 2D (`ImageData`) or optional WebGL2 (`?renderer=webgl2`), and feeds
// pointer, wheel, keyboard, and resize events back into `ui_web_*` exports.

const MOD_SHIFT = 1;
const MOD_CTRL  = 2;
const MOD_ALT   = 4;
const MOD_META  = 8;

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
  return new TextDecoder().decode(u8.subarray(ptr, end));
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

export async function mountUltraUi({
  wasmUrl = './ui_web.wasm',
  canvas,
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
  canvas.style.width = `${width}px`;
  canvas.style.height = `${height}px`;
  canvas.tabIndex = 0;

  let fbPtr = Number(ex.ui_web_init(BigInt(width), BigInt(height)));
  let w = Number(ex.ui_web_width());
  let h = Number(ex.ui_web_height());
  presenter.present(ex.memory, fbPtr, w, h);

  let presents = 1;
  const updateStatus = () => {
    const hash = readCString(ex.memory, Number(ex.ui_web_checksum_ptr()));
    if (statusEl) {
      statusEl.textContent = `${presenter.name} · ${w}×${h} (DPR ${dpr}) · frames ${presents} · blake3 ${hash.slice(0, 12)}…`;
    }
    window.__ultraUiState = { renderer: presenter.name, width: w, height: h, presents, blake3: hash };
  };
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

  // Optional responsive resize when ?autosize=1 is set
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

  function stepFrame(ts) {
    if (Number(ex.ui_web_damage()) !== 0) {
      fbPtr = Number(ex.ui_web_frame(BigInt(Math.floor(ts))));
      w = Number(ex.ui_web_width());
      h = Number(ex.ui_web_height());
      presenter.present(ex.memory, fbPtr, w, h);
      presents++;
      updateStatus();
    }
  }

  // Optional synthetic interaction script via `?script=...` (semicolon-separated):
  //   move:x,y | down:x,y | up:x,y | click:x,y | type:text | key:Enter | wheel:dx,dy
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
          ex.ui_web_pointer(0n, x, y, 0n, 0n);
          flush();
        } else if (op === 'down') {
          ex.ui_web_pointer(1n, x, y, 1n, 0n);
          flush();
        } else if (op === 'up') {
          ex.ui_web_pointer(2n, x, y, 0n, 0n);
          flush();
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
      } else if (op === 'settle') {
        // Advance clock so spring animations (e.g. rolling odometer, switch) settle cleanly
        for (let k = 0; k < 20; k++) {
          ex.ui_web_frame(BigInt(simMs += 32));
        }
        fbPtr = Number(ex.ui_web_frame(BigInt(simMs += 32)));
        w = Number(ex.ui_web_width());
        h = Number(ex.ui_web_height());
        presenter.present(ex.memory, fbPtr, w, h);
        presents++;
        updateStatus();
      }
    }
    window.__ultraUiScriptDone = true;
  }

  function tick(now) {
    stepFrame(now);
    requestAnimationFrame(tick);
  }
  requestAnimationFrame(tick);
  window.__ultraUiReady = true;
  return { exports: ex, presenter };
}
