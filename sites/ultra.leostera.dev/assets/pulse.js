// Heart coordinates, in the source plate's 1942 × 809 camera space.
// The first paths follow the coronary vessels. The last paths take that
// same impulse out through the etched copper traces.
const arteries = [
  'M1193 319 Q1240 300 1310 231 Q1356 199 1393 201 L1545 208',
  'M1198 321 Q1216 202 1244 157 Q1296 62 1397 104 Q1426 113 1441 157',
  'M1200 319 Q1142 297 1126 215 Q1107 131 1198 76',
  'M1196 320 Q1154 328 1120 357 L1076 382 Q1039 397 1017 411 L972 460',
  'M1076 382 Q1061 430 1034 467 Q1007 549 1068 641',
  'M1195 320 Q1252 340 1302 332 Q1354 344 1355 404 Q1350 460 1292 484 Q1250 497 1240 566 Q1229 619 1201 661 Q1168 724 1210 777',
  'M1357 398 Q1390 418 1422 395 Q1466 390 1486 461',
  'M1354 404 Q1334 421 1291 417 Q1250 417 1211 454 L1180 501',
  'M1327 464 Q1315 506 1339 544 Q1361 572 1375 644',
  'M1128 352 Q1111 390 1122 426 L1113 473'
]

const circuits = [
  'M1462 158 L1490 148 1520 148 1532 129 1580 129 1618 81 1637 81 1693 26 1733 26',
  'M1508 269 L1569 250 1644 252 1672 228 1722 228 1749 202 1754 186 1797 145 1834 145 1854 131 1942 131',
  'M1580 250 L1606 228 1620 228 1656 195 1693 195 1722 167 1793 94 1838 94 1860 72 1942 72',
  'M1648 254 L1680 263 1710 292 1800 292 1867 227 1942 227',
  'M1490 362 L1577 373 1606 368 1652 331 1715 330 1728 319 1823 319 1862 280 1942 280',
  'M1482 468 L1511 457 1592 457 1617 432 1650 432 1687 390 1717 390 1746 359 1816 359 1865 312 1942 312',
  'M1745 358 L1776 326 1806 326 1860 274 1942 274',
  'M1537 458 L1570 459 1603 492 1643 492 1684 533 1770 533 1806 514 1842 475 1942 475',
  'M1680 531 L1718 531 1731 543 1766 543 1807 585 1845 585 1924 665 1942 665',
  'M1439 637 L1491 631 1534 610 1596 615 1636 656 1680 658 1711 658 1718 653 1794 653 1850 709 1942 709',
  'M1595 615 L1665 685 1765 685 1817 739 1890 739 1913 766 1942 766'
]
const delays = [0,.05,.05,.015,.19,.01,.18,.19,.32,.13,.26,.28,.4,.46,.38,.29,.6,.39,.59,.51,.68]
const clamp = x => Math.min(1, Math.max(0,x))
const fract = x => x - Math.floor(x)
const bell = x => Math.exp(-x*x)
const cycle = 1.42

function doubleBeat(t) {
  const u = fract(t/cycle)*cycle
  return bell((u-.154)/.091) + .63*bell((u-.414)/.113)
}

function pathData(d, i) {
  const curve = document.createElementNS('http://www.w3.org/2000/svg', 'path')
  curve.setAttribute('d', d)
  const length = curve.getTotalLength()
  const nodes = Array.from({ length: Math.ceil(length/3) }, (_, n) => curve.getPointAtLength(n*3))
  return { nodes, delay: delays[i], wire: i >= arteries.length }
}

function lightMap() {
  const el = document.createElement('canvas')
  el.width = el.height = 96
  const ctx = el.getContext('2d')
  const g = ctx.createRadialGradient(48,48,0,48,48,48)
  g.addColorStop(0, '#fff1bd')
  g.addColorStop(.095, '#ffc054de')
  g.addColorStop(.3, '#ff720951')
  g.addColorStop(.62, '#f2440015')
  g.addColorStop(1, '#e42c0000')
  ctx.fillStyle = g
  ctx.fillRect(0,0,96,96)
  return el
}

const models = new WeakMap()
function prepare(image) {
  const area = document.createElement('canvas')
  area.width = 768
  area.height = 809
  const ctx = area.getContext('2d')
  ctx.drawImage(image, -864, 0)
  const source = ctx.getImageData(0, 0, 768, 809)
  const pixels = source.data
  let seed = 4951
  const rand = () => (seed = seed*16807 % 2147483647)/2147483647
  const surface = []
  // Cross-sections of the ventricle. Depth is greatest towards the front
  // of each section. The vessel walls above the chambers remain anchored.
  const widths = [230,263,275,269,247,209,157,102,33,0]
  for (let i=0; i<123000; i++) {
    const x = 946+rand()*615, y = rand()*809
    const r = pixels[((y|0)*768+((x-864)|0))*4]
    if (r < 32 || rand() > .26 + .74*r/255) continue
    const row = Math.max(0, (y-280)/66)
    const level = row|0
    const width = widths[level] + (widths[level+1]-widths[level])*fract(row)
    const axis = 1228 + Math.max(0,y-452)*.114
    const lateral = (x-axis)/(width+1)
    const z = Math.sqrt(Math.max(0, 1-lateral*lateral)) * Math.min(212, width*.91)
    const phase = rand()*2*Math.PI
    const muscle = clamp((y-172)/164)
    surface.push({ x, y, z, dx:x-axis, phase, power:r/255, muscle,
      twist: .82*muscle*(y-340)/475, flow: rand(), size: rand() })
  }
  const sparks = Array.from({ length: 950 }, () => ({
    angle:rand()*Math.PI*2, lag:rand(), dist:rand(), z:rand(), phase:rand()*6.28
  }))
  const data = { surface, sparks, paths: [...arteries,...circuits].map(pathData),
    glow: lightMap(), area, ctx, source }
  models.set(image, data)
  return data
}

function glow(ctx, model, x, y, r, alpha) {
  if (alpha < .005) return
  ctx.globalAlpha = Math.min(1, alpha)
  ctx.drawImage(model.glow, x-r, y-r, r*2, r*2)
}

// Project the contracting myocardial surface into an additive point buffer.
// Twisting around the long axis brings near fibers forward on each beat.
// The artwork below stays still, preserving the finest engraved linework.
function plasma(model, frame, t, pressure, boost) {
  const data = model.source.data
  data.fill(0)
  const turn = .026*Math.sin(t*1.4) + .059*pressure
  const hover = frame.hover && !frame.paused
  const ox = hover ? Math.max(-1, Math.min(1,(frame.x-1230)/360)) : 0
  const oy = hover ? Math.max(-1, Math.min(1,(frame.y-400)/420)) : 0
  for (const p of model.surface) {
    const flow = t*(1+p.flow) + p.phase
    const current = Math.sin(flow)
    const depth = p.z*(1+.13*pressure)
    const tension = pressure*p.muscle
    const facing = p.z/214
    let x = p.x - p.dx*.077*tension + depth*(turn*p.twist + .028*ox) +
      (1.3 + 2.2*facing)*Math.cos(flow)
    let y = p.y - (p.y-315)*.042*tension + depth*.022*oy + current*(2 + 5*facing)
    let power = 1
    if (hover) {
      const dx = x-frame.x, dy = y-frame.y
      const pull = Math.max(0,1-(dx*dx+dy*dy)/22500)**2
      x -= .16*pull*dx
      y -= .16*pull*dy
      power += 1.3*pull
    }
    const u = (x-864)|0, v = y|0
    if (u < 0 || u > 764 || v < 0 || v > 805) continue
    const i = (v*768+u)*4
    const energy = power*(.25+.75*p.power)*(.53+.31*current+.52*tension+.22*boost)
    const n = p.size > .94 ? 3 : p.size > .43 ? 2 : 1
    const g = Math.min(255,63+energy*98)
    const b = Math.max(0,(energy-.55)*152)
    const alpha = Math.min(255,72+energy*170)
    for (let a=0; a<n; a++) {
      for (let j=i+a*3072; j<i+a*3072+n*4; j+=4) {
        data[j] = 255
        data[j+1] = g
        data[j+2] = b
        data[j+3] = alpha
      }
    }
  }
  model.ctx.putImageData(model.source,0,0)
}

function transmit(ctx, model, t, strength) {
  for (const path of model.paths) {
    const { delay, nodes, wire } = path
    const duration = nodes.length*3/(wire ? 490 : 590)
    for (let j=0; j<2; j++) {
      const age = t-delay-j*.264
      const phase = fract(age/cycle)*cycle
      if (phase > duration + .14) continue
      const head = phase/duration*(nodes.length-1)
      const tail = wire ? 28 : 20
      const level = strength*(j ? .61 : 1)*clamp(phase*18)*clamp((duration+.14-phase)*7)
      const end = Math.min(nodes.length-1, Math.floor(head))
      if (end < 1 || level < .03) continue
      const tip = nodes[end]
      glow(ctx, model, tip.x,tip.y,wire ? 43 : 36, level*.87)
      ctx.fillStyle = '#fff0a6'
      for (let k=end; k>=0 && k>head-tail; k--) {
        const pt = nodes[k]
        const weight = 1-(head-k)/tail
        ctx.globalAlpha = level*weight
        ctx.fillRect(pt.x-1,pt.y-1,3.5,3.5)
        ctx.fillRect(pt.x+7*Math.sin(k*9.87),pt.y+7*Math.cos(k*3.71),1.5,1.5)
      }
    }
  }
}

export function pulse(ctx, frame) {
  const { image, w, h, hover, x, y, age, paused } = frame
  if (!image?.naturalWidth) return
  const model = models.get(image) || prepare(image)
  const t = paused ? 0 : frame.t
  if (!paused && age < cycle) model.origin = t-age
  const boost = !paused && age < cycle ? clamp(cycle-age) : 0
  const impulse = t - (model.origin ?? 0)
  const pressure = paused ? 0 : doubleBeat(impulse)*(1+.4*boost)
  ctx.save()
  ctx.beginPath()
  ctx.rect(0,0,w,h)
  ctx.clip()
  ctx.fillStyle = '#000'
  ctx.fillRect(0,0,w,h)
  ctx.globalAlpha = paused ? 1 : .69 + pressure*.20
  ctx.drawImage(image,0,0,w,h)
  ctx.globalCompositeOperation = 'lighter'
  if (!paused) {
    plasma(model,frame,t,pressure,boost)
    ctx.globalAlpha = .47 + .27*pressure
    ctx.drawImage(model.area,864,0)
  }
  glow(ctx, model,1196,320,193,.16+.5*pressure)
  glow(ctx, model,1350,421,153,.09+.35*pressure)
  glow(ctx, model,1274,686,138,.04+.2*pressure)
  if (hover && !paused && x > 926) glow(ctx,model,x,y,142,.37)
  ctx.fillStyle = '#ffad37'
  for (const p of model.sparks) {
    const life = fract(t*(.12+.14*p.z) + p.lag)
    const radius = 1 + life*(.15+.47*p.dist) + pressure*.046
    const angle = p.angle + life*.18
    const sx = 1230 + 266*radius*Math.cos(angle) + 21*Math.sin(p.phase+t)
    const sy = 419 + 328*radius*Math.sin(angle)
    const size = 1 + 2.7*p.z**3
    const level = Math.sin(Math.PI*life)*(.29+.53*p.z)
    ctx.globalAlpha = level
    ctx.fillRect(sx,sy,size,size)
    if (p.z > .964) glow(ctx, model, sx,sy,15,level*.65)
  }
  transmit(ctx,model,impulse,.48+.49*frame.energy+.26*frame.drift)
  ctx.restore()
}
