// The plate is 1922 × 818. Project the floor from the central aisle and
// register each suspended thread against its endpoint in the crowd.
const { PI, sin, cos, abs, min, max, exp, floor } = Math
const center = 962, horizon = 633
const clamp = n => max(0, min(n, 1))
const fract = n => n - floor(n)
const sample = i => fract(sin(53.23 * i + 1.64) * 87453.735)
const list = (n, f) => Array.from({length:n}, (_, i) => f(i))

// Shared immutable light texture. All animation state comes from the frame.
function makeGlow() {
  const texture = document.createElement('canvas')
  texture.width = texture.height = 96
  const ctx = texture.getContext('2d')
  const falloff = ctx.createRadialGradient(48,48,0,48,48,48)
  falloff.addColorStop(0, '#ffdea4')
  falloff.addColorStop(.07, '#ffa032c0')
  falloff.addColorStop(.23, '#ff790b69')
  falloff.addColorStop(.55, '#ff68001f')
  falloff.addColorStop(1, '#e4500000')
  ctx.fillStyle = falloff
  ctx.fillRect(0,0,96,96)
  return texture
}
const glow = makeGlow()
function light(ctx, x, y, rx, ry, opacity) {
  if (opacity <= .005) return
  ctx.globalAlpha = clamp(opacity)
  ctx.drawImage(glow, x - rx, y - ry, rx * 2, ry * 2)
}

const anchors = [91, 205, 261, 293, 352, 397, 442, 469, 490, 522, 553, 574, 597, 623, 646, 669, 693, 711, 730, 748, 766, 780]
const fibers = [-1, 1].flatMap(side => anchors.flatMap((end, i) => {
  const count = i < 15 ? 3 : 1
  return list(count, j => {
    const key = (i + 3) * 127 + j * 31 + side * 17
    const depth = .42 + .58 * (1 - i / anchors.length)
    const bottom = 621 + 4 * sin(i * 4.5) - 13 * (i === 0 || i === 1 || i === 4)
    const reach = center - end + (i > 16 ? 60 : 0)
    const bend = (16 + 104 * sample(key)) * depth
    const lean = (sample(key+1) - .35) * depth * 55
    const speed = .12 + .27 * sample(key+2)
    const shift = sample(key+3)
    return {depth, bottom, reach, side, shift, speed, j, bend, lean}
  })
}))

// Fibers converge toward the ceiling and bow out just above the floor.
// Both the filament and its light pulse use the same projected 3D path.
function cableX(c, u, t, breeze) {
  const sag = u ** 9
  const z = 1 - .09 * c.depth * (1 - u)
  const drift = breeze * sin(PI*u) * sin(1.8*u + .48*t + c.shift*6)
  return center + c.side * (c.reach - c.bend * (1 - sag) + c.lean * (1 - u)) * z + drift
}
function illuminate(ctx, c, u, t, breeze, energy, reverse) {
  if (u < 0 || u > 1) return
  const x = cableX(c, u, t, breeze)
  const y = u * c.bottom
  const size = c.depth * (reverse ? 2.6 : 1.8)
  ctx.strokeStyle = '#ffc15f'
  for (let k = 0; k < 6; k++) {
    const step = reverse ? .021 : -.017
    const a = u + k * step
    if (a < 0 || a > 1) break
    const b = clamp(a + step)
    ctx.beginPath()
    ctx.moveTo(cableX(c, a, t, breeze), a * c.bottom)
    ctx.lineTo(cableX(c, b, t, breeze), b * c.bottom)
    ctx.globalAlpha = clamp(energy * (1 - k/6) ** 2)
    ctx.lineWidth = size * (1 - k/8)
    ctx.stroke()
  }
  light(ctx, x, y, 14*size, 14*size, energy * .92)
  light(ctx, x, y, 5*size, 21*size, energy)
  ctx.fillStyle = '#fff2bd'
  ctx.globalAlpha = clamp(energy * 1.6)
  ctx.fillRect(x - size/2, y - size, size, size*2)
}
function suspension(ctx, frame) {
  const { t, age, x, y, hover } = frame
  for (const c of fibers) {
    const u = clamp(y / c.bottom)
    const near = hover ? exp(-((x - cableX(c,u,t,0)) ** 2) / 15000) : 0
    const breeze = 3 + 7 * c.depth + near * 13
    const arrival = age - .06 - c.reach * .00072 - c.shift * .11
    const wave = arrival > 0 ? exp(-arrival * 2.9) : 0
    const intensity = (c.j ? .35 : .72) * c.depth + near * .46
    ctx.beginPath()
    for (let i = 0; i <= 30; i++) {
      const p = i / 30
      ctx.lineTo(cableX(c, p, t, breeze), p * c.bottom)
    }
    ctx.strokeStyle = '#ff9421'
    ctx.lineWidth = .65 + .62 * c.depth
    ctx.globalAlpha = clamp(intensity * .38 + wave * .68)
    ctx.stroke()
    const phase = fract(t * c.speed + c.shift)
    illuminate(ctx, c, phase * 1.37, t, breeze, intensity, false)
    if (arrival >= 0 && arrival < 1.3)
      illuminate(ctx, c, 1 - arrival * (.85 + c.shift * .44), t, breeze, 1.08, true)
    if (c.j === 0) {
      const x0 = cableX(c, 1, t, breeze)
      const flare = wave + .66 * near + clamp(1 - abs(1 - phase * 1.37)*14) * .44
      light(ctx, x0, c.bottom, 45, 55, flare)
      light(ctx, x0, c.bottom, 6, 148, flare * .65)
      light(ctx, x0, 693 + (c.depth - .6) * 63, 13, 68, flare * .38)
    }
  }
}

const motes = list(1700, i => ({
  x:sample(i*5), y:sample(i*5+1), z:sample(i*5+2),
  phase:sample(i*5+3) * PI * 2, speed:sample(i*5+4)
}))
function eddies(ctx, { t, x, y, age, hover, scroll }) {
  ctx.fillStyle = '#ffbd4e'
  for (const p of motes) {
    const y0 = fract(p.y - t * (.018 + .067 * p.speed)) * 629
    const depth = p.z ** 3
    const theta = p.phase + t * .8 + y0 * .013
    const z = depth * 125 + 57 * cos(theta)
    const lens = 1200 / (1200 - z)
    let px = center + ((p.x - .5) * 1710 + 25 * sin(theta) + 35 * cos(.006 * y0 + t * .38)) * lens
    let py = 365 + (y0 - 365 + 19 * sin(theta*.85) + (scroll - .5)*z*.3) * lens
    if (hover) {
      const dx = px - x, dy = py - y
      const turn = .75 * exp(-(dx*dx + dy*dy) / 27000)
      px += (dx*.49 - dy) * turn
      py += (dy*.49 + dx) * turn
    }
    const distance = abs(px - center)
    const bloom = age < 2 ? exp(-(((distance - (age-.1)*1170) / 105) ** 2)) : 0
    const alpha = clamp((610 - py)/65) * clamp((980 - distance)/155) *
      (distance < 175 + py*.123 && py < 536 ? .11 : 1) *
      (.4 + .32 * sin(theta * 1.9) + .24 * depth + bloom)
    if (alpha < .025) continue
    const size = .88 + depth * 2.4
    ctx.globalAlpha = clamp(alpha)
    ctx.fillRect(px, py, size, size)
    if (depth > .72) light(ctx, px, py, 10, 10, alpha * .56)
  }
}

// A circle expanding in the floor plane projects into shallow arcs. Leave
// the foreground silhouette, its reflection and the crowd in the shadows.
function ripple(ctx, age) {
  if (age <= 0 || age >= 2.1) return
  const r = 12 - 204 / (17 + 197 * (age / 1.9) ** 1.7)
  const strength = clamp(age * 6) * clamp((2.1 - age) * 1.7)
  ctx.strokeStyle = '#ffb738'
  ctx.beginPath()
  for (let j = -160; j <= 160; j++) {
    const a = j * PI / 220
    const z = 12 - r * cos(a)
    const x = center + 610 * r * sin(a) / z
    const y = horizon + 204 / z
    ctx.lineTo(x, y)
    if (j % 2 === 0 && x > 0 && x < 1922)
      light(ctx, x, y, 48, 12, strength * .27)
  }
  ctx.globalAlpha = strength * .86
  ctx.lineWidth = 2.2
  ctx.stroke()
}
function floorLight(ctx, { t, age, scroll }) {
  ctx.save()
  ctx.beginPath()
  for (const edge of [0, 1922]) {
    const inner = center + (edge ? 19 : -19)
    ctx.moveTo(edge, 722)
    ctx.lineTo(inner, 639)
    ctx.lineTo(inner, 818)
    ctx.lineTo(edge, 818)
    ctx.closePath()
  }
  ctx.clip()
  for (const sign of [-1,1]) {
    for (const slope of [1.62,4.08,6.68,9.4]) {
      const d = 6 + 186 * fract(t*.16 + slope*.36) ** 2
      light(ctx, center + sign*d*slope, horizon + d, 35, 9, .39)
    }
  }
  ripple(ctx, (scroll-.235)*4.25)
  ripple(ctx, age)
  ripple(ctx, age - .24)
  ctx.restore()
}

export function procession(ctx, frame) {
  const { image, t, age, hover, x } = frame
  ctx.save()
  ctx.drawImage(image, 0, 0, 1922, 818)
  if (!frame.paused) {
    ctx.globalCompositeOperation = 'lighter'
    suspension(ctx, frame)
    eddies(ctx, frame)
    const heat = .22 + .43*frame.energy + .16 * sin(t * 1.6) + .12 * cos(t * 3.1)
    const ignition = exp(-age * 3.7)
    const pulse = fract(.35 * t+.63*frame.scroll)
    light(ctx, center, 535 * pulse, 11, 96, .85)
    light(ctx, center, 535 * pulse, 68, 68, .6)
    light(ctx, center, 546, 363, 79, heat + ignition)
    light(ctx, center, 567, 145, 53, .42 + ignition)
    if (hover) light(ctx, center + max(-185, min(185, (x-center)*.38)), 542, 106, 39, .73)
    floorLight(ctx, frame)
  }
  ctx.restore()
}
