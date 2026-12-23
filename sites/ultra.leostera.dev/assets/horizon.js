// The disc in the original plate is slightly elliptical. All motion is
// projected onto that surface, in the original 1983 × 793 coordinate system.
const { sin, cos, PI, max, min, abs, exp } = Math
const tau = 2 * PI
const cx = 1394, cy = 287, radius = 225, tilt = 214 / radius
const clamp = n => max(0, min(n, 1))
let seed = 4189
const rand = () => (seed = (Math.imul(1664525, seed) + 1013904223) >>> 0) / 4294967296
const pool = (n, make) => Array.from({length:n}, (_, i) => make(i))

function halo(tint) {
  const surface = document.createElement('canvas')
  surface.width = surface.height = 64
  const g = surface.getContext('2d')
  const glow = g.createRadialGradient(32, 32, 0, 32, 32, 32)
  for (const [stop, alpha] of [[0,'ff'],[.13,'ab'],[.35,'51'],[.65,'1d'],[1,'00']])
    glow.addColorStop(stop, tint + alpha)
  g.fillStyle = glow
  g.fillRect(0, 0, 64, 64)
  return surface
}
const fire = halo('#ff7b0f')
const ice = halo('#42bfff')
function light(ctx, x, y, r, alpha, sprite = fire) {
  ctx.globalAlpha = clamp(alpha)
  ctx.drawImage(sprite, x - r, y - r, 2 * r, 2 * r)
}

// Vertical data streams turn onto curved field lines as they approach the rim.
const streams = pool(135, i => {
  const angle = -PI / 2 + (rand() - .5) * 3.95
  const drift = sin(angle + PI / 2)
  const x = cx + drift * radius
  const y = cy + sin(angle) * radius * tilt
  return { x, y, dx: drift * (40 + rand() * 290), phase:rand(), speed:.16 + rand() * .35,
    width:1 + rand() * 1.8, depth:rand(), cold:i % 14 === 4 }
})
function rain(ctx, t, surge) {
  for (const s of streams) {
    const head = (s.phase + t * s.speed) % 1
    const gain = (.2 + .68 * s.depth) * clamp((675 - abs(s.x + s.dx - cx)) / 195)
    ctx.fillStyle = s.cold ? '#87cfff' : '#ff9916'
    for (let i = 0; i < 10; i++) {
      const u = head - i * 6.5 / (s.y + 65)
      if (u < 0) break
      const bend = u ** 4
      const x = s.x + s.dx * (1 - bend)
      const y = -48 + (s.y + 48) * u
      const mask = gain * clamp((x - 715) / 210) * (1 - i / 10)
      if (y < 0 || mask < .04) continue
      ctx.globalAlpha = mask
      ctx.fillRect(x, y, s.width, i ? 1.6 : 4.4)
      if (i === 0) light(ctx, x, y, 7 + 9 * bend, mask * (.7 + surge), s.cold ? ice : fire)
    }
  }
}

// Helical loops have two anchored feet, a tangent, and a depth axis.
// Advection changes the height and twist of each successive strand.
const loops = pool(26, i => ({
  angle:tau * (i + rand() * .45) / 26,
  phase:tau * rand(), length:23 + rand() * 54, span:12 + rand() * 30,
  speed:.68 + .85 * rand(), twist:rand() * 2 - 1
}))
function corona(ctx, t, aim, surge) {
  for (const arc of loops) {
    const phase = arc.phase + t * arc.speed
    const a = arc.angle + .067 * sin(phase * .47) + t * .047
    const nx = cos(a), ny = sin(a)
    const focus = aim === null ? 0 : exp(14 * (cos(a - aim) - 1))
    const envelope = .5 + .5 * sin(phase)
    const strength = .11 + .85 * envelope ** 3 + .8 * focus + .6 * surge
    const height = arc.length * strength * (1 - .84 * max(0, ny) ** 4)
    const foot = radius + 3
    light(ctx, cx + nx * foot, cy + ny * foot * tilt, 50 + 59 * strength, .43 * strength)
    for (let line = 0; line < 3; line++) {
      ctx.beginPath()
      for (let j = 0; j <= 24; j++) {
        const u = j / 24
        const lift = sin(u * PI)
        const curl = u * 5 + line * 1.7 + phase
        const tangent = -arc.span * cos(u * PI) + lift * (sin(curl) * 6 + height * arc.twist * .32)
        const depth = lift * (15 * sin(u * tau + phase) + 7 * cos(curl))
        const projection = 850 / (850 - depth)
        const r = foot + lift * (height + 3 * line + 5 * cos(curl))
        const x = cx + projection * (r * nx - tangent * ny)
        const y = cy + tilt * projection * (r * ny + tangent * nx)
        ctx.lineTo(x, y)
        const knot = (.5 + .5 * cos(u * tau - 3 * phase + line)) ** 4
        if (knot > .5 && j % 2 === 0) light(ctx, x, y, 8, .42 * knot * strength)
      }
      ctx.strokeStyle = line === 1 ? '#ffb729' : '#ff730b'
      ctx.lineWidth = line === 1 ? 1.2 : .8
      ctx.globalAlpha = clamp(.48 * strength)
      ctx.stroke()
    }
  }
}

const plasma = pool(1700, () => ({
  a:tau * rand(), phase:rand(), speed:.12 + .28 * rand(), size:.65 + rand() * 1.45,
  roll:rand() * tau, reach:17 + 122 * rand() ** 2
}))
function plume(ctx, t, aim, age) {
  const burst = age < 2.6 ? age / 2.6 : 0
  for (const p of plasma) {
    const u = (p.phase + t * p.speed) % 1
    const a = p.a + .12 * t + .26 * u + .04 * sin(p.roll + 6 * u + t)
    const nx = cos(a), ny = sin(a)
    const roll = p.roll + 6 * u + 3 * a + t
    const focus = aim === null ? 0 : max(0, cos(a - aim)) ** 14
    const curl = sin(roll + 3 * sin(3 * a + t))
    const front = 1 - .9 * max(0, ny) ** 4
    const emission = burst && p.phase < .42 ? 260 * (1 - (1 - burst) ** 3) * (1 - p.phase) : 0
    const lift = u * (p.reach * (.68 + .35 * curl) + focus * 88)
    const z = u * 30 * cos(roll)
    const r = 860 / (860 - z) * (radius + 3 + front * (lift + emission))
    const x = cx + r * nx, y = cy + r * ny * tilt
    const alpha = clamp((1 - u) * (1 + focus) * (emission ? 1 - burst : 1))
    const size = p.size * (1 + z / 60 + .45 * focus)
    ctx.globalAlpha = alpha
    ctx.fillStyle = p.size > 1.8 ? '#ffe17a' : '#ff8a0d'
    ctx.fillRect(x, y, size, size)
    if (p.size > 1.99) light(ctx, x, y, size * 4, alpha * .5)
  }
}

// Faster and larger grains skim along the ground nearer the viewer.
const grains = pool(490, i => ({
  x:rand(), z:rand(), wave:tau * rand(), width:rand(), cold:i % 65 === 0
}))
function dust(ctx, t, surge) {
  for (const p of grains) {
    const depth = p.z * p.z
    const progress = (p.x + t * (.043 + depth * .21)) % 1
    const x = 2050 - progress * 1470
    const ridge = 670 - .205 * (x - 1400) + 16 * sin(x * .011)
    const y = ridge - 58 + 163 * depth + 13 * sin(x * .014 + p.wave + t) + 18 * cos(p.wave + t * .8)
    if (y > 796) continue
    const alpha = (.28 + p.width * .57) * clamp((x - 700) / 440)
    const span = 1.2 + p.width * (1.6 + 6 * depth + 10 * surge)
    ctx.fillStyle = p.cold ? '#8acedf' : '#ffae35'
    ctx.globalAlpha = alpha
    ctx.fillRect(x, y, span, 1 + depth)
    if (p.width > .83) light(ctx, x, y, 5 + depth * 6, .55 * alpha, p.cold ? ice : fire)
  }
}

export function horizon(ctx, frame) {
  const { image, w, h, t, x, y, hover, age, paused } = frame
  ctx.save()
  ctx.drawImage(image, 0, 0, w, h)
  ctx.beginPath()
  ctx.rect(0, 0, w, h)
  ctx.ellipse(cx, cy, 222, 211, 0, 0, tau)
  // Preserve the observer and the windblown edge of the coat.
  ctx.moveTo(1397, 569)
  for (const [px, py] of [[1410,569],[1423,595],[1421,675],[1391,675],[1393,660],[1353,644],[1387,619],[1388,587]]) ctx.lineTo(px,py)
  ctx.closePath()
  ctx.clip('evenodd')
  ctx.globalCompositeOperation = 'lighter'
  const aim = hover && !paused ? Math.atan2((y - cy) / tilt, x - cx) : null
  const surge = age < 2 ? sin(min(1, age * 3) * PI / 2) * (1 - age / 2) : 0
  rain(ctx, t + frame.scroll*.62, surge)
  corona(ctx, t, aim, Math.max(surge,.53*frame.drift))
  plume(ctx, t, aim, age)
  dust(ctx, t, surge)
  ctx.restore()
}
