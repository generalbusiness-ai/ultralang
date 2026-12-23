// The examples mix unsigned mono PCM in Wasm. Schedule on the audio clock,
// independent of how many 60 Hz simulation ticks land in one display frame.
const LEAD = 0.055
const FADE = 0.003
const LEVEL = 0.28

// WebAudio accepts planar Float32 samples. Ultra produces signed Q15 PCM
// at the current device rate, retaining the fractional phase between ticks.
function convert(ctx, stream, wasm) {
  const frames = Number(wasm.web_resample(BigInt(ctx.sampleRate),BigInt(stream.fresh)))
  stream.fresh = false
  const clip = ctx.createBuffer(1, frames, ctx.sampleRate)
  const samples = clip.getChannelData(0)
  const pcm = new Int32Array(wasm.memory.buffer,Number(wasm.web_converted()),frames)
  for (let i=0;i<frames;i++) samples[i]=pcm[i]/32768
  return clip
}

export function gameAudio() {
  let context, current, idleTimer
  let enabled = false, cursor = 0
  const playing = new Set()

  function silence() {
    current = null
    cursor = 0
    if (!context) return
    const now = context.currentTime
    for (const stream of playing) {
      const gain = stream.bus.gain
      if (context.state === 'running') {
        if (gain.cancelAndHoldAtTime) gain.cancelAndHoldAtTime(now)
        else {
          const level = gain.value
          gain.cancelScheduledValues(now)
          gain.setValueAtTime(level, now)
        }
        gain.linearRampToValueAtTime(0, now + FADE)
      } else stream.bus.disconnect()
      for (const node of stream.nodes) node.stop(now + FADE)
    }
    playing.clear()
  }

  function begin(start) {
    const bus = context.createGain()
    bus.gain.setValueAtTime(0, start)
    bus.gain.linearRampToValueAtTime(LEVEL, start + FADE)
    bus.connect(context.destination)
    const stream = { bus, nodes: new Set(), fresh:true }
    playing.add(stream)
    return stream
  }

  function push(wasm, count) {
    if (!enabled || context.state !== 'running') return
    const now = context.currentTime
    if (!count) {
      // Empty ticks separate sound effects. Leave the last release intact.
      current = null
      if (cursor > now && cursor < now + 2 * LEAD) cursor += 1 / 60
      return
    }
    // Leave room for a late frame, but never accumulate a delayed soundtrack.
    if (cursor - now > 2 * LEAD) return
    if (cursor < now + 0.008) {
      cursor = now + LEAD
      current = null
    }
    // Snap every start to a device frame to avoid a second fractional delay.
    cursor = Math.round(cursor * context.sampleRate) / context.sampleRate
    if (!current) current = begin(cursor)
    else current.bus.gain.cancelScheduledValues(cursor - FADE)

    const stream = current
    const node = context.createBufferSource()
    node.buffer = convert(context, stream, wasm)
    node.connect(stream.bus)
    stream.nodes.add(node)
    node.onended = () => {
      node.disconnect()
      stream.nodes.delete(node)
      if (!stream.nodes.size) {
        stream.bus.disconnect()
        playing.delete(stream)
        if (current === stream) current = null
      }
    }
    node.start(cursor)
    cursor += node.buffer.duration
    // Only the final buffer of a phrase fades. A contiguous push cancels
    // this release before it begins, preserving the game's waveform.
    stream.bus.gain.setValueAtTime(LEVEL, cursor - FADE)
    stream.bus.gain.linearRampToValueAtTime(0, cursor)
  }

  async function toggle() {
    clearTimeout(idleTimer)
    if (enabled) {
      enabled = false
      silence()
      idleTimer = setTimeout(() => context?.suspend().catch(() => {}), 50)
      return false
    }
    const Audio = globalThis.AudioContext || globalThis.webkitAudioContext
    if (!Audio) return false
    context ||= new Audio({ latencyHint: 'interactive' })
    const ctx = context
    enabled = true
    try {
      await ctx.resume()
    } catch (error) {
      if (context === ctx) enabled = false
      throw error
    }
    return enabled
  }

  function close() {
    clearTimeout(idleTimer)
    enabled = false
    silence()
    const ctx = context
    context = null
    if (ctx) setTimeout(() => ctx.close().catch(() => {}), 50)
  }

  return { toggle, push, silence, close, get enabled() { return enabled } }
}
