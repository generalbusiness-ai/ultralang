// A procedural sound installation. Frequencies in Hz follow the measured
// resonances of the engine, metal, pulse and air effects. No recorded audio,
// timers or audio device are needed until someone turns the sound on.
const unit = x => Number.isFinite(x) ? Math.max(0, Math.min(1, x)) : 0
const smooth = x => unit(x) ** 2 * (3 - 2 * unit(x))

function chamber(ctx) {
  const gain = (level, to) => {
    const g = ctx.createGain()
    g.gain.value = level
    g.connect(to)
    return g
  }
  function filter(type, hz, q, to) {
    const f = ctx.createBiquadFilter()
    f.type = type
    f.frequency.value = hz
    f.Q.value = q
    f.connect(to)
    return f
  }
  function pan(value, to) {
    if (!ctx.createStereoPanner) return to
    const p = ctx.createStereoPanner()
    p.pan.value = value
    p.connect(to)
    return p
  }
  function sine(hz, level, to) {
    const voice = ctx.createOscillator()
    voice.frequency.value = hz
    voice.connect(gain(level, to))
    voice.start()
    return voice
  }
  function approach(param, value, time) {
    const now = ctx.currentTime
    param.cancelScheduledValues(now)
    param.setTargetAtTime(value, now, time)
  }

  const volume = gain(0, ctx.destination)
  const guard = ctx.createDynamicsCompressor()
  guard.threshold.value = -19
  guard.knee.value = 9
  guard.ratio.value = 8
  guard.attack.value = .009
  guard.release.value = .4
  guard.connect(volume)
  const room = filter('highpass', 28, .6, guard)
  const ceiling = filter('lowpass', 1750, .59, room)
  const dry = gain(.8, ceiling)
  const metal = gain(1, dry)

  // Asymmetric reflections. Darkening each pass keeps the ringing distant.
  for (const side of [-1, 1]) {
    const echo = ctx.createDelay(1)
    echo.delayTime.value = side < 0 ? .357 : .541
    metal.connect(echo)
    const wall = filter('lowpass', 1140, .5, pan(side*.74, dry))
    echo.connect(gain(.32, wall))
    wall.connect(echo)
  }

  // Leave the bottom end in the centre. Only the upper partials drift.
  const floor = gain(1, dry)
  sine(73.24, .091, floor)
  sine(36.62, .051, floor)
  const mist = gain(.68, dry)
  const overtones = [[146.48,.033,-.6], [146.09,.024,.66], [220.7,.019,.44],
    [86.91,.029,-.25], [293.95,.012,-.47], [367.68,.008,.53]]
  for (const [hz, level, side] of overtones) {
    const voice = sine(hz, level, pan(side, mist))
    sine(.019 + hz*.00009, 5.7, voice.detune)
  }

  // A filtered wisp of air at the edge of the eclipse.
  const air = gain(0, metal)
  const breath = ctx.createBufferSource()
  breath.buffer = ctx.createBuffer(1, ctx.sampleRate*3, ctx.sampleRate)
  const noise = breath.buffer.getChannelData(0)
  for (let i=0; i<noise.length; i++) noise[i] = Math.random()*2 - 1
  breath.loop = true
  breath.connect(filter('bandpass', 1000, 2.6, air))
  breath.start()

  const pulse = gain(0, dry)
  const heart = gain(0, pulse)
  sine(56.64, .126, heart)
  sine(46.88, .084, heart)
  sine(117.19, .033, heart)
  sine(158.2, .026, heart)
  const distant = gain(0, metal)
  const near = gain(0, metal)
  for (const [hz, level, side] of [[583.98,.031,-.3],[872.56,.014,.56],[1171.39,.007,-.59]]) {
    sine(hz, level, pan(side, distant))
    sine(hz*.5, level, pan(-side, near))
  }
  // A target envelope preserves the current gain when a new event arrives.
  function swell(bus, peak, rise, decay, at = ctx.currentTime) {
    const p = bus.gain
    p.cancelScheduledValues(at)
    p.setTargetAtTime(peak, at, rise)
    p.setTargetAtTime(0, at + rise*3, decay)
  }

  let phase = 0, running = false, beatTimer, ringTimer, lastTouch = -1
  function heartbeat() {
    if (!running) return
    if (phase > .32 && phase < .71) {
      const now = ctx.currentTime + .02
      swell(heart, .9, .015, .055, now)
      swell(heart, .53, .011, .05, now + .26)
    }
    beatTimer = setTimeout(heartbeat, 1420)
  }
  function ring() {
    if (!running) return
    swell(distant, .31 + Math.random()*.33, .13, 1.47)
    ringTimer = setTimeout(ring, 8500 + Math.random()*7900)
  }
  function travel(value) {
    const middle = Math.exp(-(((value-.515)/.105)**2))
    const end = smooth((value-.81)/.17)
    approach(floor.gain, 1 - middle*.28 - end*.64, .8)
    approach(mist.gain, .62 + .43*Math.sin(Math.PI*value) - .23*end, 1.2)
    approach(ceiling.frequency, 1140 + value*960, .49)
    approach(pulse.gain, middle*.84, .32)
    if (value > .91 && phase <= .91 && running) {
      swell(air, .115, .33, 2.5)
      swell(distant, .82, .24, 2.35)
    } else if (value < .88) approach(air.gain, .012 + .024*value, .8)
    phase = value
  }
  function touch(amount) {
    if (!running || amount <= 0 || ctx.currentTime-lastTouch < .32) return
    lastTouch = ctx.currentTime
    swell(near, .31 + .45*amount, .025, .32 + .26*amount)
  }
  function open() {
    if (running) return
    running = true
    approach(volume.gain, .19, .55)
    heartbeat()
    ringTimer = setTimeout(ring, 3400)
  }
  function fade() {
    running = false
    clearTimeout(beatTimer)
    clearTimeout(ringTimer)
    approach(volume.gain, 0, .032)
  }
  return { open, fade, travel, touch }
}

export function createSound() {
  let session, phase = 0

  async function start() {
    if (session) return session.ready
    const Context = window.AudioContext || window.webkitAudioContext
    if (!Context) throw new Error('Web Audio is unavailable.')
    const ctx = new Context()
    const current = { ctx }
    session = current
    try {
      // Resume synchronously in the originating user gesture, before awaiting.
      const resumed = ctx.resume()
      current.ready = resumed.then(() => {
        if (session !== current) return false
        const audio = current.audio = chamber(ctx)
        current.visibility = () => {
          clearTimeout(current.sleep)
          if (document.hidden) {
            audio.fade()
            current.sleep = setTimeout(() => {
              if (session === current && document.hidden) {
                ctx.suspend().catch(() => { if (session === current) stop() })
              }
            }, 190)
          } else {
            ctx.resume().then(() => {
              if (session === current && !document.hidden) audio.open()
            }).catch(() => { if (session === current) stop() })
          }
        }
        document.addEventListener('visibilitychange', current.visibility)
        if (document.hidden) current.visibility()
        else audio.open()
        audio.travel(phase)
        return true
      })
      return await current.ready
    } catch (error) {
      if (session === current) stop()
      throw error
    }
  }

  function stop() {
    if (!session) return
    const { ctx, audio, visibility, sleep } = session
    session = null
    clearTimeout(sleep)
    if (visibility) document.removeEventListener('visibilitychange', visibility)
    audio?.fade()
    const close = () => { if (ctx.state !== 'closed') ctx.close().catch(() => {}) }
    if (audio && ctx.state === 'running') setTimeout(close, 210)
    else close()
  }

  return {
    start,
    stop,
    travel(value) {
      phase = unit(value)
      session?.audio?.travel(phase)
    },
    touch(amount) { session?.audio?.touch(unit(amount)) }
  }
}
