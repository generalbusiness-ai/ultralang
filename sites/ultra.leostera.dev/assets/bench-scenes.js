import { col, row, solveLayout, createCosmic } from './cosmic.js'

// Cosmic installs input listeners per scene. Keep inactive surfaces asleep
// and only advance a local clock while the corresponding plot is visible.
const reduced = matchMedia('(prefers-reduced-motion: reduce)')
export function instrument(canvas, paint) {
  if (!canvas?.getContext('2d')) return null
  let visible = false, dirty = true, resized = true, previous = 0, elapsed = 0
  const enabled = () => !reduced.matches && document.documentElement.dataset.motion !== 'paused'
  const moving = () => visible && !document.hidden && enabled()
  const scene = createCosmic(canvas, {
    idle: () => !moving(),
    settleFrames: 1,
    onResize() { resized = dirty = true },
    render(ctx, state) {
      const active = moving()
      if (!state.w || !state.h || (!dirty && (!active || state.t - previous < 1 / 32))) return
      if (active && previous) elapsed += Math.min(.09, state.t - previous)
      previous = active ? state.t : 0
      dirty = false
      ctx.clearRect(0, 0, state.w, state.h)
      paint(ctx, state, elapsed, resized, enabled())
      resized = false
    }
  })
  function redraw() {
    dirty = true
    scene.wake('refresh')
  }
  const size = new ResizeObserver(scene.resize)
  size.observe(canvas)
  if (window.IntersectionObserver) {
    new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting
      redraw()
    }).observe(canvas)
  }
  document.addEventListener('motionchange', redraw)
  document.addEventListener('visibilitychange', redraw)
  reduced.addEventListener('change', redraw)
  return { redraw, observe: element => size.observe(element) }
}

// A single sprite keeps the warm halos cheap even on high-density screens.
let glow
function spark(ctx, x, y, radius, alpha) {
  if (!glow) {
    glow = document.createElement('canvas')
    glow.width = glow.height = 36
    const g = glow.getContext('2d')
    const falloff = g.createRadialGradient(18, 18, 0, 18, 18, 18)
    falloff.addColorStop(0, '#ffce69')
    falloff.addColorStop(.22, '#ff8c1b8a')
    falloff.addColorStop(1, '#e9570000')
    g.fillStyle = falloff
    g.fillRect(0, 0, 36, 36)
  }
  ctx.globalAlpha = alpha
  ctx.drawImage(glow, x - radius, y - radius, radius * 2, radius * 2)
}

// Keep the perimeter of the solid reading intact. Particles travel along
// the two edges, converging just inside the end of the measured interval.
export function flow(ctx, bar, t, index) {
  if (bar.w < 4) return
  ctx.save()
  ctx.beginPath()
  ctx.rect(bar.x, bar.y - 6, bar.w, bar.h + 12)
  ctx.clip()
  const end = bar.x + bar.w
  const count = Math.min(64, 8 + Math.ceil(bar.w / 11))
  const energy = index ? .56 : 1
  ctx.fillStyle = '#ffc05f'
  for (let i = 0; i < count; i++) {
    const phase = (i * .618 + index * .28 + t * (.16 + i % 6 * .025)) % 1
    const f = 1 - (1 - phase) ** 1.4
    const x = bar.x + f * bar.w
    const offset = 1.4 + (1 - f) * (2 + 1.7 * Math.sin(t * 3 + i * 9))
    const y = (i % 2 ? bar.y - offset : bar.y + bar.h + offset)
    const strength = energy * (.24 + .68 * f)
    ctx.globalAlpha = strength * .31
    ctx.fillRect(x - 6, y, 6, 1)
    if (i % 3 === 0) spark(ctx, x, y, 6, strength * .78)
    ctx.globalAlpha = strength
    ctx.fillRect(x - 1.2, y - .4, 1.7, 1.35)
  }
  const pulse = .7 + .22 * Math.sin(t * 3 + index)
  spark(ctx, end - 2, bar.y, 14, energy * pulse)
  spark(ctx, end - 2, bar.y + bar.h, 14, energy * pulse)
  ctx.fillStyle = '#fff5d8'
  ctx.globalAlpha = .93
  ctx.fillRect(end - 1, bar.y - 2, 1, bar.h + 4)
  ctx.restore()
}

// Reuse the same calibrated pointer on the report and the home page. No
// pointer input is needed to read a measurement or change the scale.
export function ruler(host, redraw) {
  let x = null, timer
  function clear() {
    clearTimeout(timer)
    x = null
    redraw()
  }
  function move(event) {
    clearTimeout(timer)
    x = event.clientX - host.getBoundingClientRect().left
    if (event.pointerType === 'touch') timer = setTimeout(clear, 2000)
    redraw()
  }
  host.style.cursor = 'crosshair'
  host.addEventListener('pointermove', move)
  host.addEventListener('pointerdown', move)
  host.addEventListener('pointercancel', clear)
  host.addEventListener('pointerleave', event => {
    if (event.pointerType !== 'touch') clear()
  })

  return (ctx, bars, width, y, maximum, suffix) => {
    const left = bars[0].x
    if (x === null || x < left || x > left + width || !width) return
    const value = maximum * (x - left) / width
    const readout = (suffix === 'ms' ? value.toFixed(1) : Math.round(value).toLocaleString('en-US')) + ' ' + suffix
    const px = Math.round(x)
    ctx.save()
    for (const bar of bars) {
      ctx.fillStyle = '#060706'
      ctx.fillRect(px - 2, bar.y - 2, 5, bar.h + 4)
      ctx.fillStyle = '#fff8e5'
      ctx.fillRect(px, bar.y - 3, 1, bar.h + 6)
      ctx.fillRect(px - 2, bar.y - 4, 5, 2)
    }
    ctx.font = '500 12px "IBM Plex Mono", monospace'
    ctx.textBaseline = 'middle'
    const size = Math.ceil(ctx.measureText(readout).width) + 12
    const origin = Math.round(Math.max(left, Math.min(px - size / 2, left + width - size)))
    ctx.fillStyle = '#ffb642'
    ctx.fillRect(origin, y - 9, size, 18)
    ctx.fillStyle = '#060706'
    ctx.fillText(readout, origin + 6, y)
    ctx.restore()
  }
}

// The report is already readable in HTML. Cosmic lets readers compare the
// same measurements on either a per-chart or a shared zero-based axis.
function chart(figure) {
  const tracks = [...figure.querySelectorAll('.bm-track')]
  const values = tracks.map(track => Number(track.dataset.value))
  const max = Math.max(...values)
  const canvas = document.createElement('canvas')
  if (!canvas.getContext('2d')) return null
  canvas.setAttribute('aria-hidden', 'true')
  figure.append(canvas)

  // The generator stores times as hundredths of a millisecond for file
  // operations and tenths for computation. Counts are exact integers.
  const section = figure.closest('section').id
  const units = section === 'clis' ? 100 : section === 'compute' ? 10 : 1
  const suffix = section === 'servers' ? 'req/s' : section === 'tokens' ? 'tokens' : 'ms'
  const list = figure.querySelector('ul')
  let scale = max
  let bars, width, rulerY
  const scene = instrument(canvas, (ctx, { w, dpr }, t, resized) => {
    if (!bars || resized) {
      const bounds = canvas.getBoundingClientRect()
      let bottom = bounds.top
      // Measure space used by native labels, including wrapped lines. The
      // token chart reserves gutters beside the bars for names and counts.
      const rows = tracks.map((track, i) => {
        const box = track.getBoundingClientRect()
        const gap = box.top - bottom
        bottom = box.bottom
        return col({},
          { h: gap },
          row({ h: box.height },
            { w: box.left - bounds.left },
            { grow: values[i], id: 'value' + i },
            { grow: scale - values[i], id: 'rest' + i },
            { w: bounds.right - box.right }
          )
        )
      })
      const { byId } = solveLayout(col({}, rows), { w })
      const snap = n => Math.round(n * dpr) / dpr
      bars = tracks.map((track, i) => {
        const bar = byId['value' + i]
        bar.y = snap(bar.y)
        bar.color = getComputedStyle(track.firstElementChild).backgroundColor
        return bar
      })
      width = bars[0].w + byId.rest0.w
      rulerY = list.getBoundingClientRect().top - bounds.top - 14
      figure.classList.add('bm-drawn')
    }
    const divisions = Math.max(4, Math.round(width / 12))
    bars.forEach((bar, i) => {
      ctx.fillStyle = '#292a25'
      ctx.fillRect(bar.x, bar.y, width, bar.h)
      ctx.fillStyle = bar.color
      ctx.fillRect(bar.x, bar.y, bar.w, bar.h)
      for (let n = 1; n < divisions; n++) {
        const x = Math.round((bar.x + width * n / divisions) * dpr) / dpr
        ctx.clearRect(x, bar.y, 1, bar.h)
      }
      flow(ctx, bar, t, i)
    })
    drawRuler(ctx, bars, width, rulerY, scale / units, suffix)
  })
  const drawRuler = ruler(list, scene.redraw)
  tracks.forEach(scene.observe)
  return {
    max,
    rescale(limit) {
      scale = limit
      bars = null
      scene.redraw()
    }
  }
}

function comparison(section) {
  const plots = [...section.querySelectorAll('.bm-figure')].map(chart)
  if (plots.length < 2 || plots.includes(null)) return

  const hint = section.querySelector('.bm-scale-hint')
  const label = section.querySelector('.bm-reading label')
  const checkbox = label.querySelector('input')
  const shared = Math.max(...plots.map(plot => plot.max))
  function update() {
    plots.forEach(plot => plot.rescale(checkbox.checked ? shared : plot.max))
  }
  checkbox.addEventListener('change', update)
  hint.hidden = true
  label.hidden = false
  update()
}

if (window.ResizeObserver) {
  document.querySelectorAll('.bm-results section').forEach(comparison)
}

// The dots in a summary stand for comparison entries. Across a section
// divider they become a quiet sweep, with no quantitative axis.
function signal(host, count = 0) {
  const canvas = document.createElement('canvas')
  canvas.className = 'bm-trace'
  canvas.setAttribute('aria-hidden', 'true')
  if (count) host.querySelector('small').before(canvas)
  else host.append(canvas)
  let active = false
  const scene = instrument(canvas, (ctx, { w, h }, t) => {
    const n = count || Math.round(w / 5)
    const pitch = Math.min(10, (w - 8) / n)
    if (pitch < 1.5) return
    const origin = count ? w - 5 - (n - 1) * pitch : 2
    const phase = (t * .21 + count * .062) % 1
    const scan = phase * (n + 10) - 5
    const bright = active || (count && host.parentElement.open)
    ctx.save()
    for (let i = 0; i < n; i++) {
      const x = origin + i * pitch
      const delta = i - scan
      const strength = Math.exp(-delta * delta / (count ? 7 : 80))
      const y = h / 2 + Math.sin(t * 2.5 - .56 * i) * strength * 4
      ctx.globalAlpha = (bright ? .75 : count ? .5 : .18) + strength * .4
      ctx.fillStyle = bright || strength > .6 ? '#ffbf55' : '#b97832'
      const size = count ? 3 : 1.5
      ctx.fillRect(x, y - size / 2, size, size)
      if (strength > .35) spark(ctx, x + 1, y, 8, strength * .8)
    }
    ctx.restore()
  })
  if (scene && count) {
    for (const type of ['focus', 'blur', 'pointerenter', 'pointerleave']) {
      host.addEventListener(type, () => {
        active = host.matches(':hover, :focus-visible')
        scene.redraw()
      })
    }
    host.parentElement.addEventListener('toggle', scene.redraw)
  }
}

// Sample the eight language groups as illuminated ridges. The label and
// highlighted column refer to the same list entry at every scan position.
function archive(header, groups) {
  const canvas = document.createElement('canvas')
  canvas.className = 'bm-scan'
  canvas.setAttribute('aria-hidden', 'true')
  if (!canvas.getContext('2d')) return
  header.append(canvas)
  header.classList.add('with-scan')
  const maximum = Math.max(...groups.map(g => g.count))
  let focused = -1
  const scene = instrument(canvas, (ctx, { w, h }, t) => {
    const pitch = (w - 20) / groups.length
    const selected = focused >= 0 ? focused : Math.floor(t / 2.4) % groups.length
    const focusX = 10 + (selected + .5) * pitch
    const floor = h - 18
    const height = h - 48
    ctx.save()
    ctx.font = '500 12px "IBM Plex Mono", monospace'
    ctx.fillStyle = '#ffc060'
    ctx.fillText(groups[selected].name.toUpperCase() + ' / ' + groups[selected].count + ' COMPARISONS', 6, 15)
    ctx.fillStyle = '#af9163'
    ctx.textAlign = 'right'
    ctx.fillText('0' + (selected + 1) + ' / 08', w - 6, 15)
    for (let i = 0; i < groups.length; i++) {
      const x = Math.round(10 + (i + .5) * pitch)
      ctx.fillStyle = i === selected ? '#97622b' : '#412d18'
      ctx.fillRect(x, 26, 1, h - 32)
      ctx.fillRect(x - 3, h - 7, 7, 1)
    }
    // Amber point cloud, projected through a tilted stack of depth slices.
    const columns = Math.round(w / 3)
    for (let i = 0; i <= columns; i++) {
      const u = i / columns
      const index = u * groups.length - .5
      const a = Math.max(0, Math.floor(index))
      const b = Math.min(groups.length - 1, a + 1)
      const mix = .5 - .5 * Math.cos(Math.PI * Math.max(0, index - a))
      const amp = (groups[a].count + (groups[b].count - groups[a].count) * mix) / maximum
      const x = 10 + u * (w - 20)
      const envelope = Math.min(1, Math.sin(u * Math.PI) * 5)
      const strength = Math.exp(-(((x - focusX) / pitch) ** 2) * 5)
      ctx.fillStyle = strength > .6 ? '#ffda93' : '#ffad38'
      for (let j = 0; j <= 20; j++) {
        const depth = j / 20
        const crest = Math.sin(depth * Math.PI)
        const z = Math.sin(16 * u + 5 * depth - t * 1.15) + .35 * Math.cos(45 * u + 2 * depth + t)
        const y = floor - height * (.16 * depth + crest * envelope * (.66 * amp + .13 * z))
        const offset = (depth - .5) * 15
        ctx.globalAlpha = .12 + .46 * depth + strength * .3
        ctx.fillRect(x + offset, y, 1.4, 1.4)
        if (j === 10 && (i % 6 === 0 || strength > .7)) spark(ctx, x, y, 12, .32 + strength * .38)
      }
    }
    ctx.restore()
  })
  function aim(event) {
    const box = canvas.getBoundingClientRect()
    focused = Math.max(0, Math.min(groups.length - 1, Math.floor((event.clientX - box.left - 10) * groups.length / (box.width - 20))))
    scene.redraw()
  }
  canvas.addEventListener('pointermove', aim)
  canvas.addEventListener('pointerdown', aim)
  canvas.addEventListener('pointerleave', () => { focused = -1; scene.redraw() })
}

const languages = [...document.querySelectorAll('.bm-language')]
if (languages.length && window.ResizeObserver) {
  const groups = languages.map(details => {
    const summary = details.querySelector('summary')
    const name = summary.querySelector('span').textContent.replace(/^Ultra vs /, '')
    const count = details.querySelectorAll('.bm-comparison').length
    signal(summary, count)
    return { name, count }
  })
  archive(document.querySelector('.bm-intro'), groups)
  document.querySelectorAll('.bm-results h2').forEach(heading => signal(heading))
}
