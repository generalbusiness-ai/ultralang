import { createCosmic } from './cosmic.js'


const canvas = document.querySelector('#hero-field')
const hero = canvas.parentElement
const poster = hero.querySelector('.sculpture img')
const controls = [...hero.querySelectorAll('.action')]
const preference = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)')
const proofLinks = [...hero.querySelectorAll('.proofs a')]
const paper = '#000000'
const cursor = hero.querySelector('.cursor')

// Measure what the browser actually wrapped. This also works with a resized
// viewport, a fallback font, and user zoom, without a second set of breakpoints.
function printText(ctx, el, bounds) {
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
  const range = document.createRange()
  for (let node; (node = walker.nextNode());) {
    const style = getComputedStyle(node.parentElement)
    ctx.fillStyle = style.color
    ctx.font = [style.fontStyle, style.fontWeight, style.fontSize, style.fontFamily].join(' ')
    ctx.letterSpacing = style.letterSpacing === 'normal' ? '0px' : style.letterSpacing
    const metrics = ctx.measureText('Hg')
    for (const match of node.data.matchAll(/\S+/g)) {
      range.setStart(node, match.index)
      range.setEnd(node, match.index + match[0].length)
      const box = range.getBoundingClientRect()
      const word = style.textTransform === 'uppercase' ? match[0].toUpperCase() : match[0]
      const width = ctx.measureText(word).width
      const baseline = (box.height + metrics.fontBoundingBoxAscent - metrics.fontBoundingBoxDescent) / 2
      ctx.save()
      ctx.translate(box.left - bounds.left, Math.round(box.top - bounds.top + baseline))
      // Bound fractional letter-spacing differences between native and Canvas text.
      if (width) ctx.scale(box.width / width, 1)
      ctx.fillText(word, 0, 0)
      ctx.restore()
    }
  }
}

function frameBox(el, bounds) {
  const r = el.getBoundingClientRect()
  return { x:r.left - bounds.left, y:r.top - bounds.top, width:r.width, height:r.height }
}

function button(ctx, link, bounds) {
  const style = getComputedStyle(link)
  const box = frameBox(link, bounds)
  const primary = link.classList.contains('primary')
  ctx.save()
  ctx.beginPath()
  ctx.roundRect(box.x+.5, box.y+.5, box.width-1, box.height-1, 3)
  const hover = link.matches(':hover')
  ctx.fillStyle = primary ? (hover ? '#ffc96c' : '#ffad38') : (hover ? '#151514' : paper)
  ctx.strokeStyle = primary ? ctx.fillStyle : (hover ? '#666860' : '#64625f')
  ctx.fill()
  ctx.stroke()
  printText(ctx, link, bounds)
  ctx.restore()
  if (link.querySelector('svg')) iconGlyph(ctx, link, bounds)
}

function iconGlyph(ctx, link, bounds) {
  ctx.save()
  const svg = link.querySelector('svg')
  const icon = frameBox(svg, bounds)
  const scale = Math.min(icon.width/svg.viewBox.baseVal.width, icon.height/svg.viewBox.baseVal.height)
  ctx.translate(icon.x + (icon.width-scale*svg.viewBox.baseVal.width)/2, icon.y + (icon.height-scale*svg.viewBox.baseVal.height)/2)
  ctx.scale(scale, scale)
  ctx.strokeStyle = getComputedStyle(svg).color
  ctx.lineWidth = Number(svg.getAttribute('stroke-width'))
  ctx.stroke(new Path2D(svg.firstElementChild.getAttribute('d')))
  ctx.restore()
}

// A single, densely packed particle field. Each cell retains its full-resolution
// texels. Resting cells are drawn together in a single cached pass.
function makeField(bounds, dpr) {
  const surface = document.createElement('canvas')
  surface.width = canvas.width
  surface.height = canvas.height
  const ctx = surface.getContext('2d', {willReadFrequently:true})
  ctx.scale(dpr, dpr)
  ctx.fillStyle = paper
  ctx.fillRect(0, 0, bounds.width, bounds.height)
  const shape = frameBox(poster, bounds)
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(poster, shape.x, shape.y, shape.width, shape.height)
  const pixel = frameBox(cursor.querySelector('i'),bounds)
  const caption = frameBox(cursor.querySelector('span'),bounds)
  const center = caption.x+caption.width/2
  ctx.save()
  ctx.fillStyle=cursor.matches(':hover') ? '#fff2c3' : '#ffc268'
  ctx.font=getComputedStyle(cursor.querySelector('span')).font
  ctx.textAlign='center'
  ctx.textBaseline='middle'
  ctx.fillText('> ultra run',center,caption.y+caption.height*.5)
  ctx.shadowColor='#ff9800'
  ctx.shadowBlur=13
  ctx.fillStyle='#ffbb43'
  ctx.fillRect(pixel.x, pixel.y, pixel.width, pixel.height)
  ctx.restore()
  const heading = hero.querySelector('h1')
  const title = frameBox(heading, bounds)
  printText(ctx, heading, bounds)
  printText(ctx, hero.querySelector('p'), bounds)
  for (const link of proofLinks) {
    printText(ctx,link,bounds)
    iconGlyph(ctx,link,bounds)
    if (link.matches(':hover')) {
      const r = frameBox(link.querySelector('strong'),bounds)
      ctx.fillStyle = '#ffb642'
      ctx.fillRect(r.x,r.y+r.height, r.width, 1)
    }
  }
  for (const link of controls) button(ctx, link, bounds)

  // Small spatial buckets let the pointer wake only the nearby particles.
  const step = Math.max(2, Math.round(2.6*dpr))
  const cell = step / dpr
  const field = []
  const pixels = ctx.getImageData(0,0,surface.width,surface.height).data
  for (let j=0; j<surface.height; j+=step) {
    const line = []
    for (let i=0; i<surface.width; i+=step) {
      let filled = false
      for (let dy=0; dy<step && !filled && j+dy<surface.height; ++dy) {
        let at = 4*((j+dy)*surface.width + i)
        for (let dx=0; dx<step && i+dx<surface.width; ++dx, at+=4) {
          if (pixels[at] > 12) { filled = true; break }
        }
      }
      if (filled) line.push(i / dpr)
    }
    field.push(line)
  }
  // Emit particles from the bright samples of the hand, never from the body copy.
  const sparks = []
  for (let i=0; i<5000; ++i) {
    const x = shape.x + (.17 + Math.random()*.83)*shape.width
    const y = shape.y + (.29 + Math.random()*.64)*shape.height
    if (y<0 || y>bounds.height) continue
    const at = (Math.floor(y*dpr)*surface.width + Math.floor(x*dpr))*4
    if (pixels[at] > 65 && pixels[at+2] < 125)
      sparks.push({x,y,scale:Math.random(),phase:Math.random(),a:Math.random()})
  }
  return {surface, shape, title, field, cell, dpr, step, pixel, sparks}
}

function shedding(ctx, t, base) {
  const {sparks, shape} = base
  ctx.save()
  ctx.globalCompositeOperation = 'lighter'
  for (const p of sparks) {
    const q = (t*(.1 + .2*p.scale)+p.phase)%1
    const progress = q*q
    const r = p.scale*1.55 + .55
    const wave = Math.sin(q*7+p.phase*31+t*.62)
    const x = p.x + progress*(.34*shape.width*(p.a-.31)+wave*20)
    const y = p.y + progress*(.28*shape.height*(p.scale-.88)+wave*14)
    ctx.globalAlpha = .84 * Math.sin(Math.PI*q) * (.45 + .55*p.scale)
    ctx.fillStyle = p.scale>.88?'#ffcb63':'#ff871a'
    ctx.fillRect(x,y,p.phase>.945 ? r*5 : r,r)
  }
  ctx.restore()
}

function disperse(ctx, base, rect, move) {
  const {surface, dpr, step, cell, field} = base
  const x0 = Math.floor(rect.x/cell)*cell
  const x1 = Math.ceil((rect.x+rect.width)/cell)*cell
  const first = Math.max(0, Math.floor(rect.y/cell))
  const end = Math.min(field.length, Math.ceil((rect.y+rect.height)/cell))
  ctx.fillStyle = paper
  ctx.fillRect(x0, first*cell, x1-x0, (end-first)*cell)
  for (let j=first; j<end; ++j) {
    const y = j*cell
    for (const x of field[j]) {
      if (x<x0 || x>=x1) continue
      const [u,v] = move(x,y)
      ctx.drawImage(surface, Math.round(dpr*x), j*step, step, step,
        Math.round(u*dpr)/dpr, Math.round(v*dpr)/dpr, cell, cell)
    }
  }
}

function ripple(ctx, base, point, power) {
  const {title,shape} = base
  const inArt = point.y > shape.y + shape.height*.23 && point.x > shape.x + shape.width*.14
  const large = point.y < title.y + title.height
  const radius = inArt ? 86 : large ? 55 : 36
  const amount = power * (inArt ? 40 : large ? 15 : 4)
  disperse(ctx, base, {x:point.x-radius,y:point.y-radius,width:2*radius,height:2*radius}, (x,y) => {
    const dx = x-point.x, dy = y-point.y
    const d = Math.hypot(dx,dy)
    if (d>radius) return [x,y]
    const weight = amount * (1-d/radius)**2 * (.85 + .45*Math.sin(352.2*x+32.7*y))
    return [x+weight*(dx-.45*dy)/(d+1), y+weight*(dy+.45*dx)/(d+1)]
  })
}

// A brief, irregular shear across type, controls and voxels. All impulses
// fade to zero, and no animation frames are scheduled between bursts.
function glitch(ctx, base, width, phase, seed) {
  const {title, shape} = base
  const pulse = phase<.28 ? 1 : phase<.43 ? .14 : .76*((1-phase)/.57)**1.3
  const shift = Math.min(1,width/1000) * 31 * pulse
  const buttonBox = frameBox(controls[0], canvas.getBoundingClientRect())
  const slices = [
    [title.y+title.height*(.15+.70*seed), 7, 1],
    [title.y+title.height*(.15+.70*seed)+11, 3, -.48],
    [shape.y+shape.height*(.82-.6*seed), 10, -1.1],
    [title.y+title.height+(buttonBox.y-title.y-title.height)*(.3+.42*seed), 3, -.33],
    [buttonBox.y + buttonBox.height * (.1+.75*seed), 4, .53],
  ]
  const frame = Math.floor(phase*8)
  for (const [y, height, direction] of slices) {
    disperse(ctx,base,{x:0,y,width,height},(x,v) => {
      const r = Math.sin(x*91.7+v*37.2+frame)
      const offset = direction*shift*(.7+.33*Math.sin(v*2.5)+.85*r**9)
      return [x+offset, v + pulse*9*r**11]
    })
  }
}

let scene, base, blink, timer, started = 0, seed = 0
let dirty = true, initialized = false, visible = false, paused = document.documentElement.dataset.motion === 'paused', moving = false
let showing = true, blinking = false
let lastPaint = 0
let force = 0, until = 0, target = { x:0, y:0 }, point = { ...target }
const enabled = () => initialized && visible && !document.hidden && !paused && !preference.matches
const reading = () => hero.matches(':has(:focus-visible),.selecting') || !!hero.querySelector('a:hover') || !!document.querySelector('dialog[open]')
function schedule() {
  clearTimeout(timer)
  clearInterval(blink)
  if (!enabled()) return
  blink = setInterval(() => {
    if (!reading()) {
      showing = !showing
      blinking = true
      scene.wake('blink')
    }
  },680)
  timer = setTimeout(() => {
    if (enabled() && !reading() && !moving) {
      started = performance.now()
      seed = Math.random()
      scene.wake('glitch')
    }
    schedule()
  }, 4400 + Math.random()*5700)
}
function refresh() {
  hero.classList.remove('rendered')
  moving = false
  showing = true
  started = until = force = 0
  dirty = true
  scene.resize()
  schedule()
}

async function start() {
  await Promise.all([document.fonts.ready, poster.decode()])
  const ctx = canvas.getContext('2d')
  if (!ctx?.roundRect || !('fontBoundingBoxAscent' in ctx.measureText('H'))) return
  initialized = true
  scene = createCosmic(canvas, {
    idle: () => !enabled(), settleFrames:1,
    onResize() { dirty = true },
    render(ctx, {w,h,dpr,dt}) {
      if (!enabled() || !w || !h) {
        moving=false
        started=0
        if (dirty && visible && w && h && !document.hidden && !matchMedia('(forced-colors:active)').matches) {
          base=makeField(canvas.getBoundingClientRect(),dpr)
          ctx.drawImage(base.surface,0,0,canvas.width/dpr,canvas.height/dpr)
          dirty=false
          hero.classList.add('rendered')
        }
        return
      }
      const now = performance.now()
      if (!dirty && !moving && !started && !blinking && now-lastPaint<32) return
      lastPaint=now
      blinking=false
      if (dirty) {
        base = makeField(canvas.getBoundingClientRect(), dpr)
        dirty = false
      }
      ctx.drawImage(base.surface,0,0,canvas.width/dpr,canvas.height/dpr)
      shedding(ctx, now/1000, base)
      if (started && (now-started > 255 || reading())) started = 0
      if (started) glitch(ctx, base, w, (now-started)/255, seed)
      if (moving) {
        const approach = 1-Math.exp(-21*(dt || 1/60))
        point.x += (target.x-point.x)*approach
        point.y += (target.y-point.y)*approach
        force += ((now<until?1:0)-force)*approach
        if (force<.015) moving=false
        else ripple(ctx,base,point,force)
      }
      if (!showing && !reading() && !started) {
        const {x,y,width,height} = base.pixel
        ctx.fillStyle=paper
        ctx.fillRect(x-9,y-8,width+18,height+16)
        ctx.fillStyle="#a26923"
        ctx.fillRect(x,y+height-2,width,2)
      }
      hero.classList.add('rendered')
    }
  })
  function update() {
    paused = document.documentElement.dataset.motion === 'paused'
    refresh()
  }
  document.addEventListener('motionchange',update)
  const observer = new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting
    refresh()
  })
  observer.observe(hero)
  new ResizeObserver(refresh).observe(hero)
  preference.addEventListener('change', update)
  document.addEventListener('visibilitychange', refresh)
  document.addEventListener('selectionchange', () => {
    const selection = document.getSelection()
    hero.classList.toggle('selecting', !!selection && !selection.isCollapsed && selection.containsNode(hero,true))
  })
  for (const button of [...controls, ...proofLinks, cursor]) {
    const paint = () => { dirty=true; until=0; scene.wake('hover') }
    button.addEventListener('pointerenter', paint)
    button.addEventListener('pointerleave', paint)
  }
  function impulse(e) {
    if (!enabled() || e.target.closest('a,button') || hero.matches('.selecting')) return
    const bounds = canvas.getBoundingClientRect()
    target = {x:e.clientX-bounds.x, y:e.clientY-bounds.y}
    if (!moving) point={...target}
    moving=true
    until=performance.now()+360
    scene.wake('interaction')
  }
  hero.addEventListener('pointermove', impulse)
  hero.addEventListener('pointerdown', impulse)
  hero.addEventListener('pointerleave', e => { if (e.pointerType !== 'touch') until=0 })
  hero.addEventListener('pointercancel', () => { until=0 })
  update()
}
start().catch(() => hero.classList.remove('rendered'))
