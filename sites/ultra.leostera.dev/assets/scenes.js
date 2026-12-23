import { createCosmic, row, col, solveLayout } from './cosmic.js'

const ink = '#15120c'
const ivory = '#f1eee6'
const muted = '#b6b4ac'
const amber = '#ffad38'
const honey = '#ffd992'
const green = '#a9dfbc'
const wire = '#948976'
const reduced = matchMedia('(prefers-reduced-motion: reduce)')
const mono = '"IBM Plex Mono", monospace'
const sans = 'Inter, sans-serif'

// Drive the emitters from a local Cosmic clock. Offscreen instruments sleep
// without accumulating lost time. A paused instrument still responds to input.
const paused = () => reduced.matches || document.documentElement.dataset.motion === 'paused'
function instrument(canvas) {
  let visible = !window.IntersectionObserver, elapsed = 0, pending = 0
  let running = false
  function sync() {
    running = visible && !document.hidden && !paused()
    if (!running) pending = 0
  }
  sync()
  return {
    get time() { return elapsed },
    get running() { return running },
    frame(dt, dirty) {
      if (!running) return dirty
      pending += Math.min(dt, .07)
      if (!dirty && pending < .031) return false
      elapsed += pending
      pending = 0
      return true
    },
    watch(refresh) {
      function update() {
        sync()
        refresh()
      }
      if (window.IntersectionObserver) {
        new IntersectionObserver(([entry]) => {
          visible = entry.isIntersecting
          update()
        }).observe(canvas)
      }
      reduced.addEventListener('change', update)
      document.addEventListener('motionchange', update)
      document.addEventListener('visibilitychange', update)
    }
  }
}

// Fixed particle phases keep the fine grain coherent as the wave advances.
const turn = 2*Math.PI
const wrap = n => n-Math.floor(n)
const dust = Array.from({ length: 512 }, (_, i) => ({
  phase: wrap(i*.618034), speed: wrap(i*.414214 + .43),
  angle: turn*wrap(i*.754878), spread: 2*wrap(i*.56984) - 1
}))

function bloom(ctx, x, y, rx, ry, opacity) {
  ctx.save()
  ctx.translate(x, y)
  ctx.scale(rx, ry)
  ctx.globalAlpha *= opacity
  const light = ctx.createRadialGradient(0, 0, 0, 0, 0, 1)
  light.addColorStop(0, amber)
  light.addColorStop(.43, '#e98b224f')
  light.addColorStop(1, '#b9690c00')
  ctx.fillStyle = light
  ctx.fillRect(-1, -1, 2, 2)
  ctx.restore()
}

function spark(ctx, x, y, size, strength) {
  ctx.globalAlpha = strength
  ctx.fillStyle = size > 1.65 ? '#ffdf9c' : amber
  ctx.fillRect(x-size/2, y-size/2, size, size)
}

// Narrow packets travel between states. Wide ones fan out into three ribbons
// and come back into phase as they meet the next instruction.
function stream(ctx, from, to, y, t, spread, strands = 1) {
  const w = to-from
  if (w < 2) return
  const count = Math.min(420, Math.ceil(w*2 + 25))
  const head = wrap(t*.48)
  ctx.save()
  bloom(ctx, from+w*head, y, Math.min(w*.45, 32), spread+3, .28*Math.sin(head*Math.PI))
  for (let i = 0; i < count; i++) {
    const p = dust[i]
    const u = wrap(p.phase + t*(.19+.17*p.speed))
    const edge = Math.sin(Math.PI*u)
    const depth = Math.cos(u*6 - t*2.5 + turn*(i%strands)/strands)
    const wave = Math.sin(u*6 - t*2.5 + turn*(i%strands)/strands)
    const dy = spread*edge*(wave*.64 + .35*p.spread + .15*Math.sin(p.angle+t*3))
    const pulse = Math.max(0, 1 - Math.abs(u-head)*5)
    const intensity = (.44 + .19*depth + .36*pulse)*Math.min(1, edge*4)
    spark(ctx, from+w*u, y+dy, .85+p.speed+.44*pulse, intensity)
  }
  ctx.restore()
}

// The advancing sampler rides the rim of a cell, never its number.
function rim(ctx, x, y, w, h, t, count = 44) {
  const length = 2*(w+h)
  ctx.save()
  for (let i=0; i<count; i++) {
    const p = dust[i]
    const d = wrap(t*.37 - p.phase*p.phase*.44)*length
    const jitter = p.spread*(1+3*p.phase)
    let u, v
    if (d < w) { u = d; v = jitter }
    else if (d < w+h) { u = w-jitter; v = d-w }
    else if (d < 2*w+h) { u = 2*w+h-d; v = h-jitter }
    else { u = jitter; v = length-d }
    if (!i) bloom(ctx, x+u, y+v, 14, 14, .56)
    spark(ctx, x+u, y+v, .95+p.speed+(1-p.phase)*.55, 1-.84*p.phase)
  }
  ctx.restore()
}



// The demos publish their results independently. Redraw only a changed scene,
// using an already-published model if the WebAssembly module finished first.
function diagram(canvas, paint) {
  if (!canvas?.getContext('2d')) return
  const clock = instrument(canvas)
  let dirty = true, last = 0
  const scene = createCosmic(canvas, {
    idle: ({ w, h }) => !w || !h || !clock.running,
    settleFrames: 1,
    onResize() { dirty = true },
    render(ctx, { w, h, dt }) {
      if (!w || !h || !clock.frame(dt, dirty)) return
      dirty = false
      ctx.clearRect(0, 0, w, h)
      ctx.save()
      ctx.textBaseline = 'middle'
      ctx.textAlign = 'center'
      ctx.lineCap = ctx.lineJoin = 'round'
      paint(ctx, w, h, canvas.model, clock, clock.time-last)
      last = clock.time
      ctx.restore()
    }
  })
  function repaint() {
    dirty = true
    scene.wake('repaint')
  }
  canvas.addEventListener('repaint', repaint)
  clock.watch(repaint)
  if (window.ResizeObserver) new ResizeObserver(scene.resize).observe(canvas)
  document.fonts.ready.then(repaint)
}

function label(ctx, text, x, y, size, color = ivory, family = sans, weight = 550) {
  ctx.font = weight + ' ' + size + 'px ' + family
  ctx.fillStyle = color
  ctx.fillText(text, x, y)
}

function box(ctx, x, y, w, h, fill, border, r = 6) {
  ctx.beginPath()
  ctx.roundRect(x, y, w, h, r)
  if (fill) {
    ctx.fillStyle = fill
    ctx.fill()
  }
  if (border) {
    ctx.strokeStyle = border
    ctx.stroke()
  }
}

function stroke(ctx, points, color, width = 1.5) {
  ctx.beginPath()
  for (const [x, y] of points) ctx.lineTo(x, y)
  ctx.strokeStyle = color
  ctx.lineWidth = width
  ctx.stroke()
}

function arrow(ctx, from, to, y, color = wire) {
  const head = Math.min(5, (to - from) / 2)
  stroke(ctx, [[from, y], [to, y]], color)
  stroke(ctx, [[to-head, y-head], [to, y], [to-head, y+head]], color)
}

function monogram(ctx, x, y, width, color) {
  ctx.save()
  ctx.translate(x - width/2, y - width*.415)
  ctx.scale(width/247, width/247)
  ctx.fillStyle = color
  ctx.fill(new Path2D('M0 0H50V135L75 160H172L197 135V0H247V156L198 205H49L0 156Z'))
  ctx.restore()
}

// A ticket is drawn in print coordinates, then scaled and tilted as one piece.
function ticket(ctx, number) {
  const paper = new Path2D()
  paper.moveTo(6, 0)
  paper.lineTo(141, 0)
  paper.arc(148, 0, 7, Math.PI, 0, true)
  paper.arcTo(200, 0, 200, 100, 6)
  paper.arcTo(200, 100, 0, 100, 6)
  paper.lineTo(155, 100)
  paper.arc(148, 100, 7, 0, Math.PI, true)
  paper.arcTo(0, 100, 0, 0, 6)
  paper.arcTo(0, 0, 200, 0, 6)
  paper.closePath()
  ctx.save()
  ctx.shadowBlur = 11
  ctx.shadowOffsetY = 4
  ctx.shadowColor = '#000000b5'
  const stock = ctx.createLinearGradient(0, 0, 183, 102)
  stock.addColorStop(0, '#ffce76')
  stock.addColorStop(.45, amber)
  stock.addColorStop(1, '#f08c19')
  ctx.fillStyle = stock
  ctx.fill(paper)
  ctx.restore()

  // Fine engraved curves, clipped to the printable portion of the stub.
  ctx.save()
  ctx.clip(paper)
  ctx.fillStyle = '#ffd88b5e'
  ctx.fillRect(148, 0, 52, 100)
  ctx.strokeStyle = '#ffecb4a6'
  ctx.lineWidth = 1.5
  ctx.stroke(paper)
  ctx.beginPath()
  ctx.rect(0, 0, 145, 100)
  ctx.clip()
  ctx.strokeStyle = '#fff2b78c'
  ctx.lineWidth = .85
  for (let i = 0; i < 22; i++) {
    ctx.beginPath()
    ctx.ellipse(119, 75, 25 + i*1.6, 12 + i, -i*.055, 0, Math.PI*2)
    ctx.stroke()
  }
  ctx.restore()
  ctx.setLineDash([3, 4])
  stroke(ctx, [[148, 11], [148, 89]], '#612409ba', 1.25)
  ctx.setLineDash([])
  ctx.textAlign = 'left'
  ctx.save()
  ctx.letterSpacing = '1.3px'
  label(ctx, 'SEAT', 17, 20, 17, ink, mono, 600)
  ctx.restore()
  label(ctx, String(number).padStart(2, '0'), 14, 61, 61, ink, sans, 640)
  monogram(ctx, 121, 22, 21, ink)

  ctx.fillStyle = ink
  let y = 12
  const stripes = [2,1,4,2,1,2,1,1,3,1,1,1,2,1,1,4,1,1,3,2]
  if (number % 2) stripes.reverse()
  stripes.forEach((thickness, i) => {
    ctx.fillRect(162, y, 25, thickness)
    y += thickness + (i % 5 === 1 ? 3 : i % 3 === 0 ? 1 : 2)
  })
}

// An amber scan sweeps the perforations while the printed edges shed tiny
// particles. Only the first pass develops the paper from the point cloud.
function printTicket(ctx, number, time, entering) {
  const phase = time + (number-1)*1.65
  const formed = entering ? Math.min(1, Math.max(0, time*1.8 - (number-1)*.23)) : 1
  const cut = formed < 1 ? formed*236-18 : wrap(phase*.21)*276-38
  ctx.save()
  ctx.globalAlpha = .5 + formed*.5
  ticket(ctx, number)
  ctx.restore()
  ctx.save()
  ctx.beginPath()
  ctx.rect(2, 2, 196, 96)
  ctx.clip()
  const beam = ctx.createLinearGradient(cut-19, 0, cut+11, 0)
  beam.addColorStop(0, '#fff3c400')
  beam.addColorStop(.59, formed < 1 ? '#fff3c482' : '#fff3c432')
  beam.addColorStop(.63, '#fffae4cc')
  beam.addColorStop(.68, '#fffae425')
  beam.addColorStop(1, '#fff3c400')
  ctx.fillStyle = beam
  ctx.fillRect(cut-19, 0, 30, 100)
  ctx.restore()
  ctx.save()
  for (let i=0; i<252; i++) {
    const p = dust[i]
    const distance = wrap(p.phase + phase*(.14 + .24*p.speed))
    const side = i%6
    const u = .5 + p.spread*.5
    const strength = 1-distance
    const lift = distance*(12+22*p.speed)
    const drift = 7*distance*Math.sin(p.angle + time*2.1)
    const x = side < 4 ? 200*u + drift : side === 4 ? -lift : 200+lift
    const y = side < 4 ? (side%2 ? -lift : 100+lift) : 100*u + drift
    const glow = Math.max(0, 1 - Math.abs(cut-x)/36)
    spark(ctx, x, y, 1+1.25*p.speed+glow, (.68 + .32*glow)*strength)
    if (formed < 1) {
      spark(ctx, cut+52*p.spread*(1-formed), 100*p.phase, 1.5+p.speed, .8*(1-formed))
    }
  }
  ctx.restore()
}


// Keep both sold tickets in view as the waitlist slides in. Only the paper
// moves. The announced sale count always comes from the current model.
let reveal = 0, waiting = 0
function sales(ctx, w, h, model = { sold: 2, waitlist: -1 }, clock, dt) {
  const goal = model.waitlist >= 0 ? 1 : 0
  if (goal) waiting = model.waitlist
  if (!clock.running || Math.abs(goal-reveal) < .005) reveal = goal
  else reveal += (goal-reveal) * (1-Math.exp(-18*(dt || 1/60)))
  const stacked = w < 405
  const slip = stacked ? 0 : 120 * reveal
  const gap = 15
  const width = model.sold * (200 + gap) - gap + slip
  const scale = Math.min(1.08, (w-14)/width, (h-20)/(119 + (stacked ? 50*reveal : 0)))
  ctx.translate(w/2, h/2)
  ctx.scale(scale, scale)
  for (let i = 0; i < model.sold; ++i) {
    ctx.save()
    ctx.translate(100 - width/2 + i*(200+gap), stacked ? -31*reveal : 0)
    ctx.rotate(i ? .055 : -.068)
    ctx.translate(-100, -50)
    printTicket(ctx, i+1, clock.time, clock.running)
    ctx.restore()
  }
  if (!reveal) return
  ctx.save()
  ctx.scale(1/scale, 1/scale)
  ctx.globalAlpha = reveal
  if (stacked) {
    const y = 58*scale + 30*(1-reveal)
    box(ctx, -80, y-16, 160, 32, '#211c14', '#886336', 2)
    label(ctx, 'Waitlist', -27, y, 14, honey, mono)
    label(ctx, String(waiting), 51, y, 17, green, mono)
  } else {
    const edge = 50*scale
    ctx.translate((width/2 - 52 + 125*(1-reveal))*scale, 0)
    ctx.rotate(-.034)
    box(ctx, -edge, -edge, 2*edge, 2*edge, '#211c14', '#886336', 2)
    label(ctx, 'Waitlist', 0, -.59*edge, 14, honey, mono)
    ctx.setLineDash([3, 3])
    stroke(ctx, [[-edge+9, -.26*edge], [edge-9, -.26*edge]], '#886336', 1)
    label(ctx, String(waiting), 0, .35*edge, edge*.73, green, mono)
  }
  ctx.restore()
}

// A scene has a single keyboard stop. Its slider value, caption and Cosmic
// hit regions describe the same ordered steps, even after a model change.
function inspect(canvas, paint, name, hint, replay = false) {
  if (!canvas?.getContext('2d')) return
  const clock = instrument(canvas)
  const output = document.getElementById(canvas.id + '-caption')
  // The slider announces its value. Hovering across the grid shouldn't also
  // queue dozens of announcements from the HTML output.
  output?.setAttribute('aria-live', 'off')
  let regions = [], pinned = -1, hover = -1, playing = null
  let dirty = true

  function update() {
    dirty = true
    scene.wake('inspect')
  }
  function choose(i, play) {
    hover = -1
    pinned = i
    playing = play && replay && clock.running
      ? { from: i === regions.length - 1 ? 0 : i, start: clock.time }
      : null
    update()
  }
  function region(x, y, w, h, caption) {
    const i = regions.length
    regions.push({ x, y, w, h, caption, i, onTap: () => choose(i, true) })
  }
  function describe(active) {
    const step = regions[active]
    const caption = step?.caption ?? hint
    if (output && output.textContent !== caption) output.textContent = caption
    const value = String(Math.max(0, active)+1)
    const description = step?.caption ?? regions[0].caption
    if (canvas.getAttribute('aria-valuenow') !== value) canvas.setAttribute('aria-valuenow', value)
    if (canvas.getAttribute('aria-valuetext') !== description) canvas.setAttribute('aria-valuetext', description)
  }
  const scene = createCosmic(canvas, {
    idle: ({ w, h }) => !w || !h || !canvas.model || !clock.running,
    settleFrames: 1,
    onResize() { dirty = true },
    render(ctx, { w, h, dt }, api) {
      if (!w || !h || !canvas.model) return
      if (clock.frame(dt, dirty)) {
        const count = regions.length
        let active = hover >= 0 ? hover : pinned
        let progress = 0
        if (playing) {
          const position = playing.from + (clock.time-playing.start) / .46
          active = Math.min(count-1, Math.floor(position))
          progress = position - active
          if (active === count-1) {
            playing = null
            pinned = active
            progress = 0
          }
        }
        dirty = false
        regions = []
        ctx.clearRect(0, 0, w, h)
        ctx.save()
        ctx.textBaseline = 'middle'
        ctx.textAlign = 'center'
        ctx.lineCap = ctx.lineJoin = 'round'
        paint(ctx, w, h, canvas.model, { active, progress, region, time: clock.time })
        ctx.restore()
        if (!regions.length) {
          playing = null
          canvas.removeAttribute('tabindex')
          canvas.setAttribute('aria-hidden', 'true')
          if (output) output.textContent = ''
          return
        }
        if (regions.length !== count) {
          canvas.removeAttribute('aria-hidden')
          canvas.tabIndex = 0
          canvas.setAttribute('role', 'slider')
          canvas.setAttribute('aria-label', name)
          canvas.setAttribute('aria-valuemin', '1')
          canvas.setAttribute('aria-valuemax', String(regions.length))
        }
        describe(active)
      }
      // Cosmic clears hit regions on each frame, including pointer wakes
      // where the diagram itself is unchanged.
      for (const item of regions) api.region(item)
    }
  })
  canvas.addEventListener('pointermove', e => {
    if (e.pointerType === 'touch') return
    const { x, y } = scene.state.pointer
    const i = scene.hit(x, y)?.i ?? -1
    if (hover === i || playing) return
    hover = i
    update()
  })
  canvas.addEventListener('pointerleave', () => {
    hover = -1
    scene.state.pointer.down = false
    update()
  })
  canvas.addEventListener('focus', () => {
    if (canvas.matches(':focus-visible') && pinned < 0) choose(0, false)
  })
  canvas.addEventListener('keydown', event => {
    if (event.metaKey || event.ctrlKey || event.altKey || !regions.length) return
    const selected = hover >= 0 ? hover : pinned
    const i = playing ? Number(canvas.getAttribute('aria-valuenow'))-1 : Math.max(0, selected)
    const last = regions.length-1
    switch (event.key) {
      case 'ArrowRight': case 'ArrowUp': choose(Math.min(i+1, last), false); break
      case 'ArrowLeft': case 'ArrowDown': choose(Math.max(i-1, 0), false); break
      case 'Home': choose(0, false); break
      case 'End': choose(last, false); break
      case 'Enter': case ' ': choose(i, true); break
      case 'Escape': choose(-1, false); break
      default: return
    }
    event.preventDefault()
  })
  canvas.addEventListener('repaint', () => {
    const replayChange = regions.length && replay && clock.running
    choose(replayChange ? 0 : -1, replayChange)
  })
  clock.watch(() => {
    if (playing && paused()) {
      pinned = Number(canvas.getAttribute('aria-valuenow'))-1
      playing = null
    }
    update()
  })
  if (window.ResizeObserver) new ResizeObserver(scene.resize).observe(canvas)
  document.fonts.ready.then(update)
}


function sequence(w, h, count, gap) {
  const steps = Array.from({ length: count }, (_, id) => ({ id: String(id), grow: 1 }))
  const { byId } = solveLayout(row({ gap }, steps), { w, h })
  return steps.map(({ id }) => byId[id])
}

function ticketPath(ctx, w, h, model, { active, progress, region, time }) {
  if (!model) return
  const count = model.steps
  if (count < 2 || count > 4) return
  const gap = Math.min(52, w / count * .35)
  const steps = sequence(w-2, h, count, gap)
  const descriptions = [
    'No tickets sold. Both seats are free.',
    'One ticket sold. One seat remains.',
    count > 3 ? 'Both seats taken. The bug allows another sale.' : 'Both seats taken. The next sale is blocked.',
    'Three tickets sold for two seats.'
  ]
  const y = h/2
  for (const [i, step] of steps.entries()) {
    const last = i === count-1
    const highlight = last && (!model.ok || model.ex)
    const tone = model.ok ? green : amber
    const fill = model.ok ? '#172a20' : '#392510'
    const left = 1 + step.x
    const center = left + step.w/2
    const selected = active === i
    const border = highlight ? (model.ok ? '#547f62' : '#b77426') : '#58554c'
    const color = highlight ? tone : ivory
    const background = highlight ? fill : '#201f1c'
    const cursor = highlight ? tone : honey
    ctx.lineWidth = 1
    box(ctx, left, y-18, step.w, 36, selected ? cursor : background, selected ? cursor : border, 2)
    label(ctx, i + ' sold', center, y, step.w < 60 ? 12 : 14, selected ? ink : color, step.w < 56 ? sans : mono, highlight || selected ? 600 : 500)
    region(left, y-24, step.w, 48, descriptions[i])
    if (selected || (active < 0 && last)) rim(ctx, left, y-18, step.w, 36, time, 48)
    if (!last) {
      const x = left + step.w
      stream(ctx, x+1, x+gap-1, y, time-i*.9, 11)
      arrow(ctx, x+gap*.24, x+gap*.76, y, i < active ? honey : wire)
      if (selected && progress) {
        ctx.beginPath()
        ctx.arc(x + gap*(.15 + .7*progress), y, 3.5, 0, 2*Math.PI)
        ctx.fillStyle = honey
        ctx.fill()
      }
    }
  }
}

function events(ctx, w, h, model, { active, region, time }) {
  if (!model?.cells.length) return
  const { cells, label: title } = model
  const cols = w < 410 ? 6 : 8
  const rows = Math.ceil(cells.length / cols)
  const gap = w < 360 ? 4 : 6
  const key = cells.includes('is-causal-a')
  const extraLine = key && w < 412
  const heading = extraLine ? 45 : 27
  const cellHeight = (h - heading - (rows-1)*gap) / rows
  const grid = Array.from({ length: rows }, (_, j) => row({ h: cellHeight, gap },
    Array.from({ length: cols }, (_, i) => ({ id: String(j*cols + i), grow: 1 }))))
  const { byId } = solveLayout(col({ gap, pad: [heading, 0, 0, 0] }, grid), { w, h })
  ctx.textAlign = 'left'
  label(ctx, title, 0, 8, 13.5, muted, sans, 490)
  if (key) {
    const x = extraLine ? 0 : w - 208, y = extraLine ? 28 : 8
    box(ctx, x, y-5, 10, 10, '#392a16', honey, 1)
    label(ctx, 'Network split', x+16, y, 12.5)
    box(ctx, x+113, y-5, 10, 10, amber, null, 1)
    label(ctx, 'Disk crash', x+129, y, 12.5)
  }
  ctx.textAlign = 'center'
  cells.forEach((kind, i) => {
    const { x, y, w: width, h: height } = byId[i]
    const split = kind === 'is-causal-a'
    const crash = kind === 'is-causal-b'
    const passed = kind === 'is-verified'
    const selected = i === active
    const fill = split ? '#392a16' : crash ? amber : passed ? '#192c23' : selected ? '#3d3020' : '#252521'
    const color = split ? honey : crash ? ink : passed ? green : selected ? ivory : '#c6c2ba'
    ctx.lineWidth = 1.5
    box(ctx, x+1, y+1, width-2, height-2, fill, split ? honey : null, 2)
    if (selected) {
      ctx.lineWidth = 1.5
      const outline = passed ? green : crash ? ink : split ? honey : amber
      const inset = split || crash ? 4 : 1
      box(ctx, x+inset, y+inset, width-2*inset, height-2*inset, null, outline, 1)
    }
    if (selected || split || crash) rim(ctx, x, y, width, height, time + i*.28)
    const prefix = (key ? 'Step ' : 'Group ') + (i+1) + '. '
    const detail = split ? 'The network connection drops.'
      : passed ? 'Every simulation in this group passed.'
      : !key ? 'At least one simulation failed.'
      : crash ? 'The disk crashes during a write.'
      : 'The failure still occurs without this step.'
    region(x, y, width, height, prefix + detail)
    const tick = passed && width > 44
    const cx = x + width/2, cy = y + height/2
    if (tick) stroke(ctx, [[cx-16,cy], [cx-13,cy+3], [cx-8,cy-3]], green, 1.7)
    label(ctx, String(i+1), cx + (tick ? 7 : 0), cy, 14, color, mono, split || crash ? 650 : 500)
  })
  // Sweep the empty gutters together, as a sampler reading the event strip.
  ctx.save()
  for (let j=0; j<=rows; j++) {
    const y = j === rows ? h-1 : byId[j*cols].y - gap/2
    const head = wrap(time*.17 - j*.044)
    bloom(ctx, head*w, y, 34, 6, .48)
    for (let k=0; k<72; k++) {
      const p = dust[j*72+k]
      const x = wrap(head - .24*p.phase**2)*w
      spark(ctx, x, y + p.spread*(2 + p.phase*3), 1+p.speed, .88*(1-p.phase))
    }
  }
  ctx.restore()
}

// Source document, compiler chip and compiled artifact.
function source(ctx) {
  stroke(ctx, [[-14,20],[-14,-20],[3,-20],[14,-9],[14,20],[-14,20]], ivory, 2)
  stroke(ctx, [[3,-20],[3,-9],[14,-9]], ivory, 2)
  stroke(ctx, [[-4,-2],[-9,3],[-4,8]], amber, 2)
  stroke(ctx, [[4,-2],[9,3],[4,8]], amber, 2)
}

function compiler(ctx) {
  for (let i = -10; i <= 10; i += 5) {
    for (const side of [-1, 1]) {
      stroke(ctx, [[i,side*15],[i,side*20]], ivory, 2)
      stroke(ctx, [[side*15,i],[side*20,i]], ivory, 2)
    }
  }
  box(ctx, -16, -16, 32, 32, amber, amber, 2)
  monogram(ctx, 0, 0, 17, ink)
}

function artifact(ctx) {
  stroke(ctx, [[0,-20],[18,-11],[0,-2],[-18,-11],[0,-20]], ivory, 2)
  ctx.fillStyle = '#8c510f'
  ctx.fill()
  stroke(ctx, [[-18,-11],[-18,10],[0,20],[18,10],[18,-11]], ivory, 2)
  stroke(ctx, [[0,-2],[0,20]], ivory, 2)
  stroke(ctx, [[-9,-15.5],[9,-6.5],[9,2]], ivory, 2)
}

function target(ctx, w, h, model, { active, region, time }) {
  if (!model) return
  const output = model.output
  const steps = sequence(w, h, 3, 0)
  const cy = h/2 - 14
  const labels = ['app.ultra', 'ultrac', output]
  const icons = [source, compiler, artifact]
  const captions = [
    'app.ultra is the source file you write.',
    'ultrac turns your code into ' + model.arch + ' instructions.',
    'The -o option names the output file ' + output + '.'
  ]
  for (const [i, step] of steps.entries()) {
    const cx = step.x + step.w/2
    const size = step.w < 96 ? 12 : 14
    const selected = i === active
    region(step.x+2, 8, step.w-4, h-14, captions[i])
    if (i) {
      const from = cx - step.w + 25, to = cx - 25
      stream(ctx, from, to, cy, time - (i-1)*.94, Math.min(20, step.w*.14), 3)
      arrow(ctx, from+3, to-3, cy, selected || active === i-1 ? honey : wire)
    }
    if (i === 1) bloom(ctx, cx, cy, 44, 40, .29 + .13*Math.sin(time*3))
    ctx.save()
    ctx.translate(cx, cy)
    if (selected) {
      const glow = ctx.createRadialGradient(0, 0, 4, 0, 0, 34)
      glow.addColorStop(0, '#ffad383f')
      glow.addColorStop(1, '#ffad3800')
      ctx.fillStyle = glow
      ctx.fillRect(-34, -34, 68, 68)
      for (const dx of [-1, 1]) {
        for (const dy of [-1, 1]) {
          stroke(ctx, [[20*dx, 27*dy], [27*dx, 27*dy], [27*dx, 20*dy]], amber, 1.5)
        }
      }
      ctx.scale(1.06, 1.06)
    }
    icons[i](ctx)
    ctx.restore()
    ctx.font = '500 ' + size + 'px ' + mono
    const split = ctx.measureText(labels[i]).width > step.w - 2
    const text = labels[i]
    const at = split ? Math.max(text.lastIndexOf('-'), text.lastIndexOf('.')) : -1
    const color = selected ? amber : ivory
    label(ctx, at < 0 ? text : text.slice(0, at+1), cx, cy+43, size, color, mono, 500)
    if (at >= 0) label(ctx, text.slice(at+1), cx, cy+59, size, color, mono, 500)
  }
}

// The pulse travels left to right in recorded order. It is not a time axis.
function tracePulse(ctx, from, to, y, t) {
  const width = to-from
  const head = wrap(t*.37)
  const count = Math.min(370, Math.ceil(1.6*width + 50))
  ctx.save()
  const peak = Math.sin(head*Math.PI)
  bloom(ctx, from+head*width, y, Math.min(42, width*.42), 25, .44*peak)
  for (let i=0; i<count; i++) {
    const p = dust[i]
    const x = wrap(p.phase + t*.08)
    const d = (x-head)*Math.min(11,width/11)
    const amplitude = Math.exp(-d*d)*Math.sin(x*Math.PI)
    const dy = 18*amplitude*Math.sin(d*7) + p.spread*(2 + 9*amplitude)
    spark(ctx, from+x*width, y+dy, .9+p.speed, .35+.64*amplitude)
  }
  ctx.restore()
}


function trace(ctx, w, h, sales, clock) {
  if (!sales?.length) return
  const inset = w < 400 ? 16 : 24
  const gap = w < 350 ? 26 : 46
  const steps = sequence(w-inset*2, h, sales.length, gap)
  ctx.translate(inset, 0)
  const compact = steps[0].w < 146
  for (const [i, step] of steps.entries()) {
    const { sold, total } = sales[i]
    const pending = i >= (plot.shown ?? sales.length)
    ctx.globalAlpha = pending ? .66 : 1
    const center = step.x + step.w/2
    if (i) {
      const from = center-step.w-gap+47, to = center-47
      tracePulse(ctx, from, to, h/2-4, clock.time)
      arrow(ctx, step.x-gap+5, step.x-5, h/2-4, wire)
    }
    const width = Math.min(38, (step.w-18)/total)
    label(ctx, 'Sale ' + (i+1), center, 17, 14, muted, mono, 500)
    ctx.save()
    if (pending) ctx.globalAlpha = .24
    for (let j = 0; j < total; j++) {
      const x = center + (j - (total-1)/2)*(width+7)
      const y = h/2-4
      ctx.lineWidth = 1.5
      const taken = j < sold
      box(ctx, x - width/2, y - 17, width, 34, taken ? amber : null, taken ? null : wire, 2)
      if (taken) stroke(ctx, [[x-7,y],[x-2,y+5],[x+7,y-5]], ink, 2.5)
    }
    ctx.restore()
    label(ctx, sold + ' of ' + total + ' sold', center, h-23, compact ? 16 : 19, ivory)
  }
}

const select = id => document.getElementById(id)
diagram(select('sales'), sales)
inspect(select('ticket-path'), ticketPath, 'Ticket sales', 'Select a step to follow the sales.', true)
inspect(select('events'), events, 'Simulation steps', 'Select a number to inspect the result.')
inspect(select('target-flow'), target, 'Build steps', 'Select a step to see what it does.')

const plot = select('trace-plot')
if (plot) {
  diagram(plot, trace)
  function enableReplay() {
    const emit = () => plot.dispatchEvent(new Event('repaint'))
    const replay = select('probe-replay')
    const caption = select('trace-description')
    const original = caption.textContent
    function suspend() {
      if (paused()) clearTimeout(timer)
    }
    document.addEventListener('motionchange', suspend)
    reduced.addEventListener('change', suspend)
    let timer
    if (!replay || !plot.model.length) return
    replay.hidden = false
    function show(n) {
      clearTimeout(timer)
      const end = n >= plot.model.length
      plot.shown = n
      caption.textContent = n === 0 ? 'The program starts with both seats available.' :
        plot.model[n-1].caption
      replay.textContent = end ? 'Replay trace ↻' : 'Next event →'
      emit()
      if (!end && !paused()) timer = setTimeout(() => show(n+1),1100)
      if (end) timer = setTimeout(() => { caption.textContent=original },2500)
    }
    replay.onclick = () => show((plot.shown ?? plot.model.length) < plot.model.length ? plot.shown+1 : 0)
  }
  if (plot.model) enableReplay()
  else plot.addEventListener('repaint', enableReplay, { once:true })
}
