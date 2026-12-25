// UltraLang UI Browser Bridge (`examples/ui_web/ui_web.js`)
// Loads zero-import UltraLang `.wasm` (`ui_web.wasm` or `gallery.wasm`), renders via:
//   - WebGPU (`?renderer=webgpu` or `?renderer=auto` when `navigator.gpu` is available):
//     reads WGSL shaders + 128x128 R8Unorm glyph atlas + 16-byte-aligned GPU instance
//     buffers (`ui_web_gpu_*`) directly out of Wasm linear memory without running CPU SW
//     rasterization, and executes instanced SDF quad / A8 glyph / RGBA8 image draw calls.
//   - Canvas 2D (`?renderer=2d`, default fallback): blits RGBA8888 `UiFramebuffer` via `ImageData`.
//   - WebGL2 (`?renderer=webgl2`): fullscreen-triangle RGBA texture blit.
// Mirrors `UiSemLog`/`UiSemUpdate` into a visually-hidden ARIA DOM overlay with two-way
// focus/activation/value sync, independent of the active renderer.

const MOD_SHIFT = 1;
const MOD_CTRL  = 2;
const MOD_ALT   = 4;
const MOD_META  = 8;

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

const RUN_QUAD  = 1;
const RUN_GLYPH = 2;
const RUN_IMAGE = 3;
const RUN_GLASS = 4;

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

// ---- 1. Reusable WebGPU Instanced Renderer (works in Browser Canvas & Deno Offscreen!) ----

export async function createWebGPURenderer({ device, format, ex }) {
  const readShader = (kind) => {
    const ptr = Number(ex.ui_web_gpu_shader_ptr(BigInt(kind)));
    const len = Number(ex.ui_web_gpu_shader_len(BigInt(kind)));
    if (!ptr || len <= 0) throw new Error(`WGSL shader ${kind} unavailable (host uninitialized?)`);
    return readSlice(ex.memory, ptr, len);
  };

  const blend = {
    color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha', operation: 'add' },
    alpha: { srcFactor: 'one',       dstFactor: 'one-minus-src-alpha', operation: 'add' },
  };

  const bglFrame = device.createBindGroupLayout({
    entries: [
      { binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } },
      { binding: 1, visibility: GPUShaderStage.FRAGMENT, buffer: { type: 'read-only-storage' } },
      { binding: 2, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } },
    ],
  });
  const bglQuad = device.createBindGroupLayout({
    entries: [
      { binding: 0, visibility: GPUShaderStage.VERTEX, buffer: { type: 'read-only-storage' } },
    ],
  });
  const bglTexInst = device.createBindGroupLayout({
    entries: [
      { binding: 0, visibility: GPUShaderStage.VERTEX, buffer: { type: 'read-only-storage' } },
      { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
      { binding: 2, visibility: GPUShaderStage.FRAGMENT, sampler: { type: 'filtering' } },
    ],
  });
  const bglBlur = device.createBindGroupLayout({
    entries: [
      { binding: 0, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
      { binding: 1, visibility: GPUShaderStage.FRAGMENT, sampler: { type: 'filtering' } },
    ],
  });

  const makeModule = async (label, code) => {
    const mod = device.createShaderModule({ label, code });
    if (typeof mod.getCompilationInfo === 'function') {
      const info = await mod.getCompilationInfo();
      const errs = info.messages.filter((m) => m.type === 'error');
      if (errs.length > 0) {
        throw new Error(`WGSL ${label} compile error: ${errs.map((e) => `${e.lineNum}:${e.message}`).join('; ')}`);
      }
    }
    return mod;
  };

  const [mQuad, mGlyph, mImage, mGlass, mGlassComp] = await Promise.all([
    makeModule('quad',       readShader(0)),
    makeModule('glyph',      readShader(1)),
    makeModule('image',      readShader(2)),
    makeModule('glass',      readShader(3)),
    makeModule('glass_comp', readShader(4)),
  ]);

  const pipeQuad = device.createRenderPipeline({
    label: 'ui_webgpu_quad',
    layout: device.createPipelineLayout({ bindGroupLayouts: [bglFrame, bglQuad] }),
    vertex:   { module: mQuad, entryPoint: 'quad_vs' },
    fragment: { module: mQuad, entryPoint: 'quad_fs', targets: [{ format, blend }] },
    primitive: { topology: 'triangle-list' },
  });

  const pipeGlyph = device.createRenderPipeline({
    label: 'ui_webgpu_glyph',
    layout: device.createPipelineLayout({ bindGroupLayouts: [bglFrame, bglTexInst] }),
    vertex:   { module: mGlyph, entryPoint: 'glyph_vs' },
    fragment: { module: mGlyph, entryPoint: 'glyph_fs', targets: [{ format, blend }] },
    primitive: { topology: 'triangle-list' },
  });

  const pipeImage = device.createRenderPipeline({
    label: 'ui_webgpu_image',
    layout: device.createPipelineLayout({ bindGroupLayouts: [bglFrame, bglTexInst] }),
    vertex:   { module: mImage, entryPoint: 'image_vs' },
    fragment: { module: mImage, entryPoint: 'image_fs', targets: [{ format, blend }] },
    primitive: { topology: 'triangle-list' },
  });

  const pipeCopy = device.createRenderPipeline({
    label: 'ui_webgpu_copy',
    layout: device.createPipelineLayout({ bindGroupLayouts: [bglFrame, bglBlur] }),
    vertex:   { module: mGlass, entryPoint: 'blur_vs' },
    fragment: { module: mGlass, entryPoint: 'copy_fs', targets: [{ format }] },
    primitive: { topology: 'triangle-list' },
  });

  const pipeBlurH = device.createRenderPipeline({
    label: 'ui_webgpu_blur_h',
    layout: device.createPipelineLayout({ bindGroupLayouts: [bglFrame, bglBlur] }),
    vertex:   { module: mGlass, entryPoint: 'blur_vs' },
    fragment: { module: mGlass, entryPoint: 'blur_h_fs', targets: [{ format }] },
    primitive: { topology: 'triangle-list' },
  });

  const pipeBlurV = device.createRenderPipeline({
    label: 'ui_webgpu_blur_v',
    layout: device.createPipelineLayout({ bindGroupLayouts: [bglFrame, bglBlur] }),
    vertex:   { module: mGlass, entryPoint: 'blur_vs' },
    fragment: { module: mGlass, entryPoint: 'blur_v_fs', targets: [{ format }] },
    primitive: { topology: 'triangle-list' },
  });

  const pipeGlass = device.createRenderPipeline({
    label: 'ui_webgpu_glass',
    layout: device.createPipelineLayout({ bindGroupLayouts: [bglFrame, bglTexInst] }),
    vertex:   { module: mGlassComp, entryPoint: 'glass_vs' },
    fragment: { module: mGlassComp, entryPoint: 'glass_fs', targets: [{ format, blend }] },
    primitive: { topology: 'triangle-list' },
  });

  // Upload 128x128 R8Unorm glyph atlas ONCE from Wasm linear memory
  const atlasW = Number(ex.ui_web_gpu_atlas_w());
  const atlasH = Number(ex.ui_web_gpu_atlas_h());
  const atlasPtr = Number(ex.ui_web_gpu_atlas_ptr());
  const atlasLen = Number(ex.ui_web_gpu_atlas_len());
  const atlasTex = device.createTexture({
    label: 'ui_glyph_atlas_r8',
    size: [atlasW, atlasH, 1],
    format: 'r8unorm',
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
  });
  device.queue.writeTexture(
    { texture: atlasTex },
    new Uint8Array(ex.memory.buffer, atlasPtr, atlasLen),
    { bytesPerRow: atlasW, rowsPerImage: atlasH },
    [atlasW, atlasH, 1]
  );

  // 1x1 white RGBA8 fallback texture for image pipeline
  const whiteTex = device.createTexture({
    label: 'ui_white_rgba8',
    size: [1, 1, 1],
    format: 'rgba8unorm',
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
  });
  device.queue.writeTexture(
    { texture: whiteTex },
    new Uint8Array([255, 255, 255, 255]),
    { bytesPerRow: 4, rowsPerImage: 1 },
    [1, 1, 1]
  );

  const samplerNearest = device.createSampler({
    magFilter: 'nearest',
    minFilter: 'nearest',
    addressModeU: 'clamp-to-edge',
    addressModeV: 'clamp-to-edge',
  });
  const samplerLinear = device.createSampler({
    magFilter: 'linear',
    minFilter: 'linear',
    addressModeU: 'clamp-to-edge',
    addressModeV: 'clamp-to-edge',
  });

  // Persistent GPU buffers (0-alloc in steady state; auto-grow only if frame exceeds capacity)
  const uniformBuf = device.createBuffer({
    size: 32,
    usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  });
  // 12 KiB SpatialNode UBO (256 x 48 B = 12,288 B <= 16 KiB WebGPU floor), initialized to identity
  const SPATIAL_BYTES = 12288;
  const spatialBuf = device.createBuffer({
    label: 'ui_spatial_ubo_12k',
    size: SPATIAL_BYTES,
    usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
  });
  {
    const idArr = new Float32Array(256 * 12);
    for (let s = 0; s < 256; s++) {
      const o = s * 12;
      idArr[o + 2] = 1.0; // scale_x
      idArr[o + 3] = 1.0; // scale_y
      idArr[o + 4] = 1.0; // opacity
    }
    device.queue.writeBuffer(spatialBuf, 0, idArr);
  }
  let lastSpatialRev = -1;
  const makeSlot = (initBytes, label) => ({
    label,
    cap: initBytes,
    buf: device.createBuffer({ label, size: initBytes, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST }),
    dirtyBg: true,
  });
  const clipsSlot  = makeSlot(32 * 128,  'ui_clips');
  const quadsSlot  = makeSlot(64 * 512,  'ui_quads');
  const glyphsSlot = makeSlot(64 * 1024, 'ui_glyphs');
  const imagesSlot = makeSlot(64 * 64,   'ui_images');

  const ensureSlot = (slot, byteLen) => {
    const need = Math.max(64, Math.ceil(byteLen / 256) * 256);
    if (need > slot.cap) {
      slot.buf.destroy();
      slot.cap = need * 2;
      slot.buf = device.createBuffer({
        label: slot.label,
        size: slot.cap,
        usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
      });
      slot.dirtyBg = true;
    }
  };

  let bgFrame = null;
  let bgQuad  = null;
  let bgGlyph = null;
  let bgImage = null;

  // Lazy offscreen textures for 2-pass separable Gaussian blur + frosted glass
  let glassW = 0;
  let glassH = 0;
  let backdropTex = null;
  let blurTmpTex  = null;
  let blurOutTex  = null;
  let bgBlurFromBackdrop = null;
  let bgBlurFromTmp      = null;
  let bgGlassComp        = null;

  const ensureGlassTextures = (pw, ph) => {
    if (glassW === pw && glassH === ph && backdropTex && !quadsSlot.dirtyBg) return;
    if (glassW !== pw || glassH !== ph || !backdropTex) {
      backdropTex?.destroy();
      blurTmpTex?.destroy();
      blurOutTex?.destroy();
      const usage = GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING;
      backdropTex = device.createTexture({ label: 'ui_backdrop', size: [pw, ph, 1], format, usage });
      blurTmpTex  = device.createTexture({ label: 'ui_blur_tmp', size: [pw, ph, 1], format, usage });
      blurOutTex  = device.createTexture({ label: 'ui_blur_out', size: [pw, ph, 1], format, usage });
      glassW = pw;
      glassH = ph;
      bgBlurFromBackdrop = device.createBindGroup({
        layout: bglBlur,
        entries: [
          { binding: 0, resource: backdropTex.createView() },
          { binding: 1, resource: samplerLinear },
        ],
      });
      bgBlurFromTmp = device.createBindGroup({
        layout: bglBlur,
        entries: [
          { binding: 0, resource: blurTmpTex.createView() },
          { binding: 1, resource: samplerLinear },
        ],
      });
    }
    bgGlassComp = device.createBindGroup({
      layout: bglTexInst,
      entries: [
        { binding: 0, resource: { buffer: quadsSlot.buf } },
        { binding: 1, resource: blurOutTex.createView() },
        { binding: 2, resource: samplerLinear },
      ],
    });
  };

  let uploadedOnce = false;
  let lastClipsLen = -1;
  let lastQuadsLen = -1;
  let lastGlyphsLen = -1;
  let lastImagesLen = -1;
  let skippedUploads = 0;

  const refreshBindGroups = () => {
    if (!bgFrame || clipsSlot.dirtyBg) {
      bgFrame = device.createBindGroup({
        layout: bglFrame,
        entries: [
          { binding: 0, resource: { buffer: uniformBuf } },
          { binding: 1, resource: { buffer: clipsSlot.buf } },
          { binding: 2, resource: { buffer: spatialBuf } },
        ],
      });
      clipsSlot.dirtyBg = false;
    }
    if (!bgQuad || quadsSlot.dirtyBg) {
      bgQuad = device.createBindGroup({
        layout: bglQuad,
        entries: [{ binding: 0, resource: { buffer: quadsSlot.buf } }],
      });
      if (blurOutTex) {
        bgGlassComp = device.createBindGroup({
          layout: bglTexInst,
          entries: [
            { binding: 0, resource: { buffer: quadsSlot.buf } },
            { binding: 1, resource: blurOutTex.createView() },
            { binding: 2, resource: samplerLinear },
          ],
        });
      }
      quadsSlot.dirtyBg = false;
    }
    if (!bgGlyph || glyphsSlot.dirtyBg) {
      bgGlyph = device.createBindGroup({
        layout: bglTexInst,
        entries: [
          { binding: 0, resource: { buffer: glyphsSlot.buf } },
          { binding: 1, resource: atlasTex.createView() },
          { binding: 2, resource: samplerNearest },
        ],
      });
      glyphsSlot.dirtyBg = false;
    }
    if (!bgImage || imagesSlot.dirtyBg) {
      bgImage = device.createBindGroup({
        layout: bglTexInst,
        entries: [
          { binding: 0, resource: { buffer: imagesSlot.buf } },
          { binding: 1, resource: whiteTex.createView() },
          { binding: 2, resource: samplerLinear },
        ],
      });
      imagesSlot.dirtyBg = false;
    }
  };

  function encodeAndSubmit(targetView, physW = 0, physH = 0) {
    // Re-create typed-array views from `ex.memory.buffer` on every call (safe across memory.grow)
    const buf = ex.memory.buffer;
    const hdrPtr = Number(ex.ui_web_gpu_header_ptr());
    const hdrF32 = new Float32Array(buf, hdrPtr, 8);
    const clearColor = { r: hdrF32[4], g: hdrF32[5], b: hdrF32[6], a: hdrF32[7] };
    const vpW = Math.max(1, Math.round(hdrF32[0]));
    const vpH = Math.max(1, Math.round(hdrF32[1]));
    const sc  = Math.max(1, hdrF32[2]);
    const effW = physW > 0 ? physW : Math.round(vpW * sc);
    const effH = physH > 0 ? physH : Math.round(vpH * sc);

    const clipsPtr  = Number(ex.ui_web_gpu_clips_ptr());
    const clipsLen  = Number(ex.ui_web_gpu_clips_len());
    const quadsPtr  = Number(ex.ui_web_gpu_quads_ptr());
    const quadsLen  = Number(ex.ui_web_gpu_quads_len());
    const glyphsPtr = Number(ex.ui_web_gpu_glyphs_ptr());
    const glyphsLen = Number(ex.ui_web_gpu_glyphs_len());
    const imagesPtr = Number(ex.ui_web_gpu_images_ptr());
    const imagesLen = Number(ex.ui_web_gpu_images_len());
    const runsPtr   = Number(ex.ui_web_gpu_runs_ptr());
    const runsLen   = Number(ex.ui_web_gpu_runs_len());
    const dirtyMask = typeof ex.ui_web_gpu_dirty_mask === 'function' ? Number(ex.ui_web_gpu_dirty_mask()) : -1;

    ensureSlot(clipsSlot, clipsLen);
    ensureSlot(quadsSlot, quadsLen);
    ensureSlot(glyphsSlot, glyphsLen);
    ensureSlot(imagesSlot, imagesLen);
    refreshBindGroups();

    device.queue.writeBuffer(uniformBuf, 0, new Uint8Array(buf, hdrPtr, 32));
    if (typeof ex.ui_web_gpu_spatial_ptr === 'function' && typeof ex.ui_web_gpu_spatial_len === 'function') {
      const spPtr = Number(ex.ui_web_gpu_spatial_ptr());
      const spLen = Number(ex.ui_web_gpu_spatial_len());
      const spRev = typeof ex.ui_web_gpu_spatial_rev === 'function' ? Number(ex.ui_web_gpu_spatial_rev()) : -2;
      if (spPtr && spLen >= SPATIAL_BYTES && spRev !== lastSpatialRev) {
        device.queue.writeBuffer(spatialBuf, 0, new Uint8Array(buf, spPtr, SPATIAL_BYTES));
        lastSpatialRev = spRev;
      }
    }
    const canSkipUpload = uploadedOnce && dirtyMask === 0 &&
      clipsLen === lastClipsLen && quadsLen === lastQuadsLen &&
      glyphsLen === lastGlyphsLen && imagesLen === lastImagesLen;
    if (canSkipUpload) {
      skippedUploads++;
    } else {
      if (clipsLen  > 0) device.queue.writeBuffer(clipsSlot.buf,  0, new Uint8Array(buf, clipsPtr,  clipsLen));
      if (quadsLen  > 0) device.queue.writeBuffer(quadsSlot.buf,  0, new Uint8Array(buf, quadsPtr,  quadsLen));
      if (glyphsLen > 0) device.queue.writeBuffer(glyphsSlot.buf, 0, new Uint8Array(buf, glyphsPtr, glyphsLen));
      if (imagesLen > 0) device.queue.writeBuffer(imagesSlot.buf, 0, new Uint8Array(buf, imagesPtr, imagesLen));
      uploadedOnce = true;
      lastClipsLen = clipsLen; lastQuadsLen = quadsLen;
      lastGlyphsLen = glyphsLen; lastImagesLen = imagesLen;
    }

    const runsU32 = runsLen >= 16 ? new Uint32Array(buf, runsPtr, runsLen >> 2) : null;
    const runCnt  = runsU32 ? (runsLen >> 4) : 0;

    // Detect if any frosted glass run exists in this frame
    let firstGlassRun = -1;
    if (runsU32) {
      for (let i = 0; i < runCnt; i++) {
        if (runsU32[i * 4] === RUN_GLASS) { firstGlassRun = i; break; }
      }
    }

    const encoder = device.createCommandEncoder();

    const replayRange = (pass, startRun, endRun) => {
      let activeKind = 0;
      const drawKind = (kind, first, count) => {
        if (count <= 0) return;
        if (kind !== activeKind) {
          activeKind = kind;
          if (kind === RUN_QUAD) {
            pass.setPipeline(pipeQuad);
            pass.setBindGroup(1, bgQuad);
          } else if (kind === RUN_GLYPH) {
            pass.setPipeline(pipeGlyph);
            pass.setBindGroup(1, bgGlyph);
          } else if (kind === RUN_IMAGE) {
            pass.setPipeline(pipeImage);
            pass.setBindGroup(1, bgImage);
          } else if (kind === RUN_GLASS) {
            pass.setPipeline(pipeGlass);
            pass.setBindGroup(1, bgGlassComp);
          }
        }
        pass.draw(6, count, 0, first);
      };
      if (runsU32) {
        for (let i = startRun; i < endRun; i++) {
          const base = i * 4;
          drawKind(runsU32[base], runsU32[base + 1], runsU32[base + 2]);
        }
      } else {
        drawKind(RUN_QUAD,  0, Math.floor(quadsLen  / 64));
        drawKind(RUN_GLYPH, 0, Math.floor(glyphsLen / 64));
        drawKind(RUN_IMAGE, 0, Math.floor(imagesLen / 64));
      }
    };

    if (firstGlassRun < 0) {
      // Fast single-pass direct render (zero offscreen copy overhead)
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: targetView, clearValue: clearColor, loadOp: 'clear', storeOp: 'store' }],
      });
      pass.setBindGroup(0, bgFrame);
      replayRange(pass, 0, runCnt);
      pass.end();
    } else {
      // 2-pass separable Gaussian blur + frosted glass panel composite (LIB-3/LIB-4)
      ensureGlassTextures(effW, effH);

      // Pass 1: Render everything below the glass panel into offscreen `backdropTex`
      const pBg = encoder.beginRenderPass({
        colorAttachments: [{ view: backdropTex.createView(), clearValue: clearColor, loadOp: 'clear', storeOp: 'store' }],
      });
      pBg.setBindGroup(0, bgFrame);
      replayRange(pBg, 0, firstGlassRun);
      pBg.end();

      // Pass 2: Horizontal Gaussian blur (`backdropTex` -> `blurTmpTex`)
      const pBh = encoder.beginRenderPass({
        colorAttachments: [{ view: blurTmpTex.createView(), loadOp: 'clear', storeOp: 'store' }],
      });
      pBh.setBindGroup(0, bgFrame);
      pBh.setPipeline(pipeBlurH);
      pBh.setBindGroup(1, bgBlurFromBackdrop);
      pBh.draw(3, 1, 0, 0);
      pBh.end();

      // Pass 3: Vertical Gaussian blur (`blurTmpTex` -> `blurOutTex`)
      const pBv = encoder.beginRenderPass({
        colorAttachments: [{ view: blurOutTex.createView(), loadOp: 'clear', storeOp: 'store' }],
      });
      pBv.setBindGroup(0, bgFrame);
      pBv.setPipeline(pipeBlurV);
      pBv.setBindGroup(1, bgBlurFromTmp);
      pBv.draw(3, 1, 0, 0);
      pBv.end();

      // Pass 4: Copy unblurred backdrop to target, composite frosted glass panel, then draw children on top!
      const pFin = encoder.beginRenderPass({
        colorAttachments: [{ view: targetView, loadOp: 'clear', storeOp: 'store' }],
      });
      pFin.setBindGroup(0, bgFrame);
      pFin.setPipeline(pipeCopy);
      pFin.setBindGroup(1, bgBlurFromBackdrop);
      pFin.draw(3, 1, 0, 0);
      replayRange(pFin, firstGlassRun, runCnt);
      pFin.end();
    }

    device.queue.submit([encoder.finish()]);
  }

  return {
    shaderModules: { quad: mQuad, glyph: mGlyph, image: mImage, glass: mGlass, glassComp: mGlassComp },
    encodeAndSubmit,
    getStats() { return { skippedUploads }; },
    destroy() {
      uniformBuf.destroy();
      clipsSlot.buf.destroy();
      quadsSlot.buf.destroy();
      glyphsSlot.buf.destroy();
      imagesSlot.buf.destroy();
      atlasTex.destroy();
      whiteTex.destroy();
      backdropTex?.destroy();
      blurTmpTex?.destroy();
      blurOutTex?.destroy();
    },
  };
}

async function createWebGPUPresenter(canvas, ex, initW, initH, dpr, scaleFp) {
  if (typeof navigator === 'undefined' || !navigator.gpu || typeof ex.ui_web_gpu_frame !== 'function') {
    return null;
  }
  const adapter = await Promise.race([
    navigator.gpu.requestAdapter(),
    new Promise((resolve) => setTimeout(() => resolve(null), 1500)),
  ]);
  if (!adapter) return null;
  const device = await Promise.race([
    adapter.requestDevice(),
    new Promise((resolve) => setTimeout(() => resolve(null), 1500)),
  ]);
  if (!device) return null;
  // Ensure Wasm host + WebGPU state (shaders & glyph atlas) are initialized BEFORE shader compilation
  ex.ui_web_gpu_frame(BigInt(initW), BigInt(initH), scaleFp);
  const bw0 = Math.max(1, Math.round(initW * dpr));
  const bh0 = Math.max(1, Math.round(initH * dpr));
  canvas.width = bw0;
  canvas.height = bh0;
  const ctx = canvas.getContext('webgpu');
  if (!ctx) { device.destroy(); return null; }
  const format = navigator.gpu.getPreferredCanvasFormat();
  ctx.configure({ device, format, alphaMode: 'opaque' });
  const renderer = await createWebGPURenderer({ device, format, ex });
  return {
    name: 'WebGPU',
    isGpu: true,
    adapterInfo: adapter.info || {},
    present(logicalW, logicalH, curDpr) {
      const bw = Math.max(1, Math.round(logicalW * curDpr));
      const bh = Math.max(1, Math.round(logicalH * curDpr));
      if (canvas.width !== bw || canvas.height !== bh) {
        canvas.width = bw;
        canvas.height = bh;
        ctx.configure({ device, format, alphaMode: 'opaque' });
      }
      renderer.encodeAndSubmit(ctx.getCurrentTexture().createView(), bw, bh);
    },
    getStats() { return renderer.getStats(); },
  };
}

// ---- 2. Canvas 2D & WebGL2 Presenters ----

function createCanvas2DPresenter(canvas) {
  const ctx = canvas.getContext('2d', { alpha: false });
  let cachedBuf = null;
  let cachedImg = null;
  let cachedPtr = -1;
  let cachedW = 0;
  let cachedH = 0;

  return {
    name: 'Canvas 2D',
    isGpu: false,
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
    isGpu: false,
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

// ---- 3. ARIA Semantic DOM Bridge (diff-only via `UiSemUpdate`) ----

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
      let role = SEM_ROLES[roleId] || 'generic';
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
      if (val === 'role=table') role = 'table';
      else if (val === 'role=tree') role = 'tree';
      else if (val === 'listbox') role = 'listbox';
      else if (val.startsWith('columnheader')) role = 'columnheader';
      else if (val.startsWith('row;')) role = 'row';
      else if (val.startsWith('treeitem;')) role = 'treeitem';
      else if (val.startsWith('combobox;')) role = 'combobox';
      else if (val.startsWith('option;')) role = 'option';
      const x = Number(ex.ui_web_a11y_rect(BigInt(i), 0n));
      const y = Number(ex.ui_web_a11y_rect(BigInt(i), 1n));
      const rw = Number(ex.ui_web_a11y_rect(BigInt(i), 2n));
      const rh = Number(ex.ui_web_a11y_rect(BigInt(i), 3n));

      const isTextbox = role === 'textbox' || role === 'combobox';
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
      if (role === 'tab' || role === 'listitem' || role === 'menuitem' || role === 'row' || role === 'option' || role === 'treeitem') {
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

// ---- 4. Browser Host Mount ----

export async function mountUltraUi({
  wasmUrl = './ui_web.wasm',
  canvas,
  a11yRoot = null,
  statusEl = null,
  width = 640,
  height = 440,
} = {}) {
  const params = new URLSearchParams(window.location.search);
  const reqRenderer = params.get('renderer') || '2d';

  const resp = await fetch(wasmUrl);
  if (!resp.ok) throw new Error(`Failed to fetch ${wasmUrl}: ${resp.status}`);
  const bytes = await resp.arrayBuffer();
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const ex = instance.exports;

  const dpr = Math.max(1, Math.min(2, window.devicePixelRatio || 1));
  const scaleFp = BigInt(Math.round(dpr * 64));
  const backingScale = Math.max(1, Math.min(2, Number(params.get('dpr_backing')) || 1));
  const initW = Math.round(width * backingScale);
  const initH = Math.round(height * backingScale);
  canvas.style.width = `${width}px`;
  canvas.style.height = `${height}px`;
  canvas.tabIndex = 0;

  let presenter = null;
  const tGpuProbe0 = performance.now();
  if (reqRenderer === 'webgpu' || reqRenderer === 'auto') {
    try {
      presenter = await createWebGPUPresenter(canvas, ex, initW, initH, dpr, scaleFp);
    } catch (err) {
      console.warn('WebGPU init failed, falling back:', err);
    }
  }
  const gpuProbeMs = +(performance.now() - tGpuProbe0).toFixed(2);
  if (!presenter && reqRenderer === 'webgl2') {
    presenter = createWebGL2Presenter(canvas);
  }
  if (!presenter) {
    presenter = createCanvas2DPresenter(canvas);
  }

  let fbPtr = 0;
  let w = initW;
  let h = initH;

  const tInit0 = performance.now();
  if (presenter.isGpu) {
    ex.ui_web_gpu_frame(BigInt(initW), BigInt(initH), scaleFp);
    w = Number(ex.ui_web_width());
    h = Number(ex.ui_web_height());
    presenter.present(w, h, dpr);
  } else {
    fbPtr = Number(ex.ui_web_init(BigInt(initW), BigInt(initH)));
    w = Number(ex.ui_web_width());
    h = Number(ex.ui_web_height());
    presenter.present(ex.memory, fbPtr, w, h);
  }
  const initTotalMs = performance.now() - tInit0;

  let presents = 1;
  let lastWasmMs = initTotalMs;
  let lastTotalMs = initTotalMs;

  let a11y = null;
  const updateStatus = () => {
    const aStats = a11y ? a11y.getStats() : { count: 0, updates: 0, focus: -1 };
    const hash = presenter.isGpu
      ? `q${Number(ex.ui_web_gpu_quads_len()) / 64}/g${Number(ex.ui_web_gpu_glyphs_len()) / 64}`
      : readCString(ex.memory, Number(ex.ui_web_checksum_ptr()));
    if (statusEl) {
      const tag = presenter.isGpu ? hash : `blake3 ${hash.slice(0, 12)}…`;
      statusEl.textContent = `${presenter.name} · ${w}×${h} (DPR ${dpr}) · frames ${presents} · a11y ${aStats.count} · ${tag}`;
    }
    window.__ultraUiState = {
      renderer: presenter.name,
      isGpu: presenter.isGpu,
      gpuProbeMs,
      width: w,
      height: h,
      dpr,
      presents,
      blake3: hash,
      a11y: aStats,
      lastWasmMs,
      lastTotalMs,
      gpuStats: typeof presenter.getStats === 'function' ? presenter.getStats() : null,
    };
  };

  function stepFrame(ts, force = false) {
    if (force || Number(ex.ui_web_damage()) !== 0) {
      const t0 = performance.now();
      if (presenter.isGpu) {
        if (typeof ex.ui_web_gpu_tick === 'function') ex.ui_web_gpu_tick(BigInt(Math.floor(ts)));
        w = Number(ex.ui_web_width());
        h = Number(ex.ui_web_height());
        ex.ui_web_gpu_frame(BigInt(w), BigInt(h), scaleFp);
        const tWasm = performance.now();
        w = Number(ex.ui_web_width());
        h = Number(ex.ui_web_height());
        presenter.present(w, h, dpr);
        const tEnd = performance.now();
        lastWasmMs = tWasm - t0;
        lastTotalMs = tEnd - t0;
      } else {
        fbPtr = Number(ex.ui_web_frame(BigInt(Math.floor(ts))));
        const tWasm = performance.now();
        w = Number(ex.ui_web_width());
        h = Number(ex.ui_web_height());
        presenter.present(ex.memory, fbPtr, w, h);
        const tEnd = performance.now();
        lastWasmMs = tWasm - t0;
        lastTotalMs = tEnd - t0;
      }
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
          if (presenter.isGpu) {
            if (typeof ex.ui_web_gpu_tick === 'function') ex.ui_web_gpu_tick(BigInt(simMs += 32));
            ex.ui_web_gpu_frame(BigInt(w), BigInt(h), scaleFp);
          } else {
            ex.ui_web_frame(BigInt(simMs += 32));
          }
        }
        stepFrame(simMs += 32, true);
      }
    }
    window.__ultraUiScriptDone = true;
  }

  window.__ultraUiMeasure = async ({ frames = 30, idleMs = 2000 } = {}) => {
    const wasmTimes = [];
    const totalTimes = [];
    let tSim = performance.now();
    for (let i = 0; i < frames; i++) {
      await new Promise((resolve) => requestAnimationFrame(() => {
        stepFrame(tSim += 16, true);
        wasmTimes.push(lastWasmMs);
        totalTimes.push(lastTotalMs);
        resolve();
      }));
    }
    updateStatus();
    const idleStartPresents = presents;
    const idleStartDamage = Number(ex.ui_web_damage());
    // Measure direct CPU cost of 120 idle rAF damage-check ticks (damage == 0 path)
    const tIdle0 = performance.now();
    for (let k = 0; k < 120; k++) stepFrame(tSim += 16, false);
    const idleRafCpuUs = Number((((performance.now() - tIdle0) * 1000) / 120).toFixed(3));
    await new Promise((resolve) => setTimeout(resolve, idleMs));
    const idlePresentsDelta = presents - idleStartPresents;
    const median = (arr) => {
      const s = [...arr].sort((a, b) => a - b);
      return s[Math.floor(s.length / 2)] || 0;
    };
    const mean = (arr) => arr.reduce((a, b) => a + b, 0) / Math.max(1, arr.length);
    return {
      renderer: presenter.name,
      gpuProbeMs,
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
      idleRafCpuUs,
      gpuStats: typeof presenter.getStats === 'function' ? presenter.getStats() : null,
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
