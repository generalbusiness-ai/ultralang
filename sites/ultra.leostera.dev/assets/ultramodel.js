// DOM and media controls for the UltraModel example. The worker transfers
// completed rows and a ready-to-save PNG from Ultra's own framebuffer.
export function mount(root) {
  const find = selector => root.querySelector(selector)
  const film = find('[data-model-mode=film]'), build = find('[data-model-mode=build]')
  const video = find('video'), canvas = find('canvas'), ctx = canvas.getContext('2d')
  const movie = find('[data-model-movie]'), save = find('[data-model-save]')
  const engine = find('[data-model-engine]'), status = find('[data-model-status]')
  const progress = find('progress'), message = find('[data-model-message]')
  const form = find('form'), render = find('[data-model-render]')
  const detail = form.elements.detail
  const fields = [...form.querySelectorAll('input')]
  const reduced = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)')
  let onScreen = true, manuallyPaused = false
  let worker, png, summary = ''

  function canAutoplay() {
    return !video.hidden && onScreen && !document.hidden && !reduced.matches &&
      document.documentElement.dataset.motion !== 'paused'
  }
  function playback() {
    if (!canAutoplay()) video.pause()
    else if (!manuallyPaused) video.play().catch(() => {}) // Native controls remain available.
  }
  video.muted = true
  video.addEventListener('pause', () => {
    if (canAutoplay() && video.paused) manuallyPaused = true
  })
  video.addEventListener('play', () => { manuallyPaused = false })
  document.addEventListener('motionchange', playback)
  document.addEventListener('visibilitychange', playback)
  if ('IntersectionObserver' in window) {
    const observer = new IntersectionObserver(([entry]) => {
      onScreen = entry.isIntersecting
      playback()
    })
    observer.observe(video.parentElement)
  }
  playback()

  function showBuild(active) {
    film.setAttribute('aria-pressed', !active)
    build.setAttribute('aria-pressed', active)
    video.hidden = movie.hidden = active
    canvas.hidden = save.hidden = !active
    engine.textContent = active ? 'WebAssembly' : 'Native render'
    status.textContent = active ? summary : '5 s loop · 24 fps'
    playback()
  }

  function stop() {
    worker?.terminate()
    worker = null
    progress.hidden = true
    render.textContent = 'Render frame'
    render.classList.remove('model-cancel')
  }

  function invalidate(text) {
    stop()
    png = null
    save.disabled = true
    if (canvas.hidden) return
    message.textContent = text
    message.hidden = false
    status.textContent = ''
  }

  function trace() {
    showBuild(true)
    invalidate(detail.value === '1' ? 'Building the full film mesh…' : 'Building the scene…')
    status.textContent = 'UltraModel'
    render.textContent = 'Cancel render'
    render.classList.add('model-cancel')
    try {
      const job = worker = new Worker('/assets/ultramodel-worker.js')
      job.onerror = () => {
        if (worker === job) invalidate('Could not start UltraModel. Try rendering again.')
      }
      job.onmessage = ({data}) => {
        if (worker !== job) return
        if (data.error) {
          invalidate(data.error)
        } else if (data.triangles) {
          canvas.width = data.width
          canvas.height = progress.max = data.height
          progress.value = 0
          progress.hidden = false
          summary = data.width + ' × ' + data.height + ' · ' + data.triangles.toLocaleString() + ' triangles'
          status.textContent = 'Tracing rays…'
        } else if (data.pixels) {
          const rows = new ImageData(new Uint8ClampedArray(data.pixels), canvas.width, data.count)
          ctx.putImageData(rows, 0, data.first)
          progress.value = data.first + data.count
          message.hidden = true
          status.textContent = progress.value < progress.max
            ? 'Tracing rays · ' + Math.floor(100 * progress.position) + '%' : 'Encoding PNG…'
        } else if (data.png) {
          stop()
          png = new Blob([data.png], {type:'image/png'})
          save.disabled = false
          status.textContent = summary
        }
      }
      job.postMessage([...['brim','crown','turn','planks','frame'].map(key => form.elements[key].valueAsNumber), Number(detail.value)])
    } catch {
      invalidate('Could not start UltraModel. Try rendering again.')
    }
  }

  function readout(field) {
    const value = field.previousElementSibling
    value.value = field.value + value.dataset.unit
    field.setAttribute('aria-valuetext', value.value)
    const fraction = (field.valueAsNumber - field.min) / (field.max - field.min)
    field.style.setProperty('--position', (100 * fraction) + '%')
  }

  for (const field of fields) {
    readout(field)
    field.oninput = () => {
      readout(field)
      invalidate('Render to see your changes')
    }
  }
  detail.onchange = () => invalidate('Render to see your changes')
  form.onreset = event => {
    event.preventDefault()
    detail.selectedIndex = 0
    for (const field of fields) {
      field.value = field.defaultValue
      readout(field)
    }
    if (video.hidden) trace()
    else invalidate()
  }
  form.onsubmit = event => {
    event.preventDefault()
    if (worker) invalidate('Render cancelled')
    else trace()
  }
  film.onclick = () => {
    if (video.hidden) {
      stop()
      message.hidden = true
      showBuild(false)
    }
  }
  build.onclick = () => {
    if (png) showBuild(true)
    else if (!worker) trace()
  }
  save.onclick = () => {
    const link = document.createElement('a')
    link.download = 'ultramodel-' + form.elements.frame.value + '.png'
    link.href = URL.createObjectURL(png)
    link.click()
    setTimeout(() => URL.revokeObjectURL(link.href), 30000)
  }
  window.addEventListener('pagehide', () => {
    if (worker) invalidate('Render cancelled')
  })
  form.removeAttribute('inert')
  film.parentElement.removeAttribute('inert')
  if (!window.WebAssembly || !window.Worker || !ctx) {
    build.disabled = true
    for (const control of form.elements) control.disabled = true
    status.textContent = 'Live rendering unavailable in this browser'
  }
}
