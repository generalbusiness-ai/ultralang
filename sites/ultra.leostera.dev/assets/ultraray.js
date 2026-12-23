export function mount(root, ready) {
  const section = root.closest('.ex-live')
  section.querySelector('#live-label').textContent = 'UltraRayTrace studio'
  section.querySelector('.ex-runtime').hidden = true
  root.classList.add('ray-studio')
  root.innerHTML = `
    <figure class="ray-live">
      <figcaption>
        <h3>Live preview</h3>
        <div class="ray-model" role="group" aria-label="Hat model">
          <button type="button" data-model="woven" aria-pressed="true">Woven reference</button>
          <button type="button" data-model="original" aria-pressed="false">Original mesh</button>
        </div>
        <span>CPU · WebAssembly</span>
      </figcaption>
      <div class="ray-view">
        <canvas width="320" height="180" aria-label="UltraRayTrace 3D view. Drag horizontally to orbit or use the camera slider."></canvas>
        <span class="ray-load">Loading scene…</span>
        <progress max="1" value="0" aria-label="Render progress"></progress>
      </div>
      <div class="ray-stats">
        <span role="status">Starting the renderer…</span>
        <span data-percent aria-hidden="true"></span>
        <button type="button" data-save disabled>Save PNG ↓</button>
      </div>
    </figure>
    <div class="ray-controls gfx-actions">
      <div class="ray-pose">
        <div class="ray-head">
          <h3>Scene</h3>
          <button type="button" data-reset>Reset</button>
        </div>
        <label>Camera angle <output for="ray-angle">0°</output>
          <input id="ray-angle" type="range" min="-180" max="180" value="0">
        </label>
        <label>Light direction <output for="ray-light">0°</output>
          <input id="ray-light" type="range" min="-180" max="180" value="0">
        </label>
      </div>
      <div class="ray-render">
        <label for="ray-resolution">Full-detail resolution</label>
        <select id="ray-resolution">
          <option value="detail">Detail</option>
          <option value="4k">4K</option>
        </select>
        <p id="ray-cost">The preview uses a lighter mesh. Full detail downloads 32–38 MB depending on the model and uses about 600 MB of memory. <span>Allow a minute or more.</span></p>
        <p class="ray-error" role="alert" hidden></p>
        <button type="button" data-render aria-describedby="ray-cost" disabled>Render full detail</button>
      </div>
      <a class="ray-native" href="/examples/ultraray/native.jpg" target="_blank" rel="noopener">
        <img src="/examples/ultraray/native-preview.jpg" alt="" width="1536" height="864">
        <span>Woven reference<strong>Native 4K render ↗</strong></span>
      </a>
    </div>`

  const el = selector => root.querySelector(selector)
  const canvas = el('canvas')
  const ctx = canvas.getContext('2d')
  const progress = el('progress')
  const percent = el('[data-percent]')
  const status = el('[role=status]')
  const load = el('.ray-load')
  const error = el('.ray-error')
  const angle = el('#ray-angle')
  const light = el('#ray-light')
  const resolution = el('#ray-resolution')
  const render = el('[data-render]')
  const reset = el('[data-reset]')
  const save = el('[data-save]')
  let worker, timer, gesture, active, pendingDrag
  let api, bytes, codec, presets, drag, draft, detail, fourK
  let original = false
  let serial = 0
  let visible = false

  function showAngles() {
    for (const input of [angle, light]) {
      const degrees = input.value + '°'
      input.previousElementSibling.value = degrees
      input.style.setProperty('--position', ((+input.value + 180) / 3.6) + '%')
      input.setAttribute('aria-valuetext', degrees)
    }
  }

  function stop() {
    clearTimeout(timer)
    worker?.terminate()
    worker = active = pendingDrag = null
  }

  function controls(full) {
    render.disabled = angle.disabled = light.disabled = !worker
    resolution.disabled = full
    render.textContent = full ? 'Cancel render' : 'Render full detail'
    render.classList.toggle('ray-cancel', full)
  }

  function fail(message) {
    if (active?.full) {
      // Release the full mesh after a failed download or allocation. A new
      // worker can resume with the preview without retrying the heavy job.
      stop()
      error.textContent = 'Full detail failed. ' + message
      error.hidden = false
      start()
      return
    }
    stop()
    load.textContent = message
    load.hidden = false
    progress.hidden = true
    percent.textContent = ''
    status.textContent = 'Renderer unavailable'
    save.disabled = true
    controls(false)
    reset.textContent = 'Retry'
    ready()
  }

  function paint({width, height, y, rows, pixels, fraction}) {
    if (width !== canvas.width) {
      // Scale the last frame under incoming strips. Even a 4K render only
      // needs a temporary copy as large as the smaller of the two frames.
      const old = document.createElement('canvas')
      old.width = Math.min(canvas.width, width)
      old.height = Math.min(canvas.height, height)
      old.getContext('2d').drawImage(canvas, 0, 0, old.width, old.height)
      canvas.width = width
      canvas.height = height
      ctx.drawImage(old, 0, 0, width, height)
    }
    ctx.putImageData(new ImageData(new Uint8ClampedArray(pixels), width, rows), 0, y)
    if (!load.hidden) {
      load.hidden = true
      ready()
    }
    progress.value = fraction
    percent.textContent = Math.floor(100 * fraction) + '%'
  }

  function update({data}) {
    if (data.type === 'png') {
      if (!active && data.id === serial) save.disabled = false
      if (!data.buffer) {
        error.textContent = 'PNG export failed. Try a smaller render.'
        error.hidden = false
        return
      }
      const a = document.createElement('a')
      a.download = data.filename
      a.href = URL.createObjectURL(new Blob([data.buffer], {type:'image/png'}))
      a.click()
      setTimeout(() => URL.revokeObjectURL(a.href), 60000)
      return
    }
    // Ignore late strips when a camera change supersedes a long render.
    if (!active || data.id !== active.id) return
    if (data.type === 'error') return fail(data.message)
    if (data.type === 'status') {
      if (!load.hidden) load.textContent = data.message
      status.textContent = data.message
      return
    }
    if (data.type === 'progress') return paint(data)
    if (data.type !== 'done') return
    const {width, height, samples, mode} = active
    active = null
    if (pendingDrag) return request(drag)
    progress.hidden = true
    percent.textContent = ''
    controls(false)
    const time = data.ms < 1000 ? Math.round(data.ms) + ' ms' : (data.ms / 1000).toFixed(1) + ' s'
    status.textContent = width + '×' + height + ' · ' + samples + (samples === 1 ? ' sample' : ' samples') + ' · ' + time
    status.title = data.triangles.toLocaleString() + ' triangles · ' + samples + ' sample(s) per pixel'
    save.disabled = false
    if (mode !== drag.mode) refine(mode)
  }

  function refine(mode) {
    const next = presets[Number(api.web_next(mode))]
    if (next) timer = setTimeout(() => request(next), Number(api.web_delay(mode)))
  }

  function request(mode) {
    if (mode !== drag) clearTimeout(timer)
    pendingDrag = false
    if (!visible || !worker) return
    active = {...mode, id:++serial, original, angle:+angle.value, light:+light.value}
    if (mode.full) error.hidden = true
    controls(mode.full)
    el('h3').textContent = mode.full ? 'Full detail' : 'Live preview'
    save.disabled = true
    status.textContent = 'Rendering ' + active.width + ' × ' + active.height + '…'
    status.title = ''
    progress.value = 0
    progress.hidden = false
    percent.textContent = ''
    worker.postMessage({id:active.id, mode:active.mode, angle:active.angle, light:active.light, original})
  }

  function adjust() {
    showAngles()
    clearTimeout(timer)
    // Let a small frame finish during a continuous drag. The latest pose
    // replaces queued poses. Once the user rests, start the two finer passes.
    if (!api || !worker) return
    if (active?.mode === drag.mode) pendingDrag = true
    else request(drag)
    refine(drag.mode)
  }

  function preset(mode) {
    return {mode, width:Number(api.web_width(mode)), height:Number(api.web_height(mode)),
            samples:Number(api.web_samples(mode)), full:api.web_pages(mode) > 1n}
  }

  async function start() {
    if (worker || !visible) return
    try {
      if (!api) {
        const res = await fetch('/wasm/examples/ultraray.wasm')
        if (!res.ok) throw Error('Could not load the renderer.')
        bytes = new Uint8Array(await res.arrayBuffer())
        codec = await WebAssembly.compile(bytes)
        if (worker || !visible) return
        api = new WebAssembly.Instance(codec).exports
        presets = [0n, 1n, 2n, 3n, 4n].map(preset)
        ;[drag, draft, , detail, fourK] = presets
        for (const [i, mode] of [detail, fourK].entries()) {
          resolution.options[i].textContent = mode.width + ' × ' + mode.height + ' · ' + mode.samples + ' samples per pixel'
        }
        for (const button of models) button.disabled = false
      }
      worker = new Worker('/assets/ultraray-worker.js', {type:'module'})
      worker.onmessage = update
      worker.postMessage({type:'init', bytes, codec})
      worker.onerror = () => fail('The renderer could not start.')
      load.textContent = 'Loading scene…'
      reset.textContent = 'Reset'
      request(draft)
    } catch {
      fail('This browser could not start a worker.')
    }
  }

  angle.oninput = light.oninput = adjust
  canvas.onpointerdown = event => {
    if (!worker || event.button !== 0 || !event.isPrimary) return
    canvas.setPointerCapture(event.pointerId)
    gesture = {x:event.clientX, angle:+angle.value}
  }
  canvas.onpointermove = event => {
    if (!gesture || !canvas.hasPointerCapture(event.pointerId)) return
    angle.value = Number(api.web_angle(BigInt(gesture.angle), BigInt(Math.round(event.clientX - gesture.x)), BigInt(canvas.clientWidth)))
    adjust()
  }
  canvas.onlostpointercapture = () => { gesture = null }
  resolution.onchange = () => {
    el('#ray-cost span').textContent = resolution.value === '4k'
      ? 'A 4K render can take several minutes.'
      : 'Allow a minute or more.'
  }
  render.onclick = () => {
    if (active?.full) request(draft)
    else request(resolution.value === '4k' ? fourK : detail)
  }
  function resetPose() {
    error.hidden = true
    angle.value = light.value = '0'
    showAngles()
    if (worker) request(draft)
    else start()
  }
  reset.onclick = resetPose
  const models = root.querySelectorAll('[data-model]')
  for (const button of models) {
    button.disabled = true
    button.onclick = () => {
      if (button.getAttribute('aria-pressed') === 'true') return
      original = button.dataset.model === 'original'
      for (const choice of models) choice.setAttribute('aria-pressed', String(choice === button))
      // The previous mesh should never show underneath a new model.
      canvas.width = draft.width
      canvas.height = draft.height
      load.textContent = 'Loading ' + button.textContent.toLowerCase() + '…'
      load.hidden = false
      resetPose()
    }
  }
  save.onclick = () => {
    const filename = 'ultraray-' + (original ? 'original-' : 'woven-') + canvas.width + 'x' + canvas.height + '.png'
    save.disabled = true
    worker.postMessage({type:'save', id:serial, filename})
  }
  controls(false)
  showAngles()
  if (!window.WebAssembly || !ctx) {
    fail('WebAssembly and Canvas are required for the live preview.')
    reset.disabled = true
    for (const button of models) button.disabled = true
    return
  }

  // Start once in view and let deliberate renders finish while reading code.
  const observer = new IntersectionObserver(entries => {
    if (entries.some(entry => entry.isIntersecting)) {
      observer.disconnect()
      visible = true
      start()
    }
  })
  observer.observe(root)
  addEventListener('pagehide', () => { visible = false; stop() })
  addEventListener('pageshow', event => { if (event.persisted) { visible = true; start() } })
}
