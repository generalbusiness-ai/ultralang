// One private 64 KiB context per worker, then the shared RGBA frame.
export const frameBase = 2 * 1024 * 1024
// The Ultra renderer allocates no heap objects while a frame is in progress.
export function makeThread(module, memory, lane) {
  const api = new WebAssembly.Instance(module, {env:{memory}}).exports
  const context = BigInt((16 + lane) * 65536)
  let active = null
  return function trace(job, y, rows) {
    const {id, width, mode, angle, light, base} = job
    if (active !== id) {
      api.web_prepare(context, ...[base, mode, angle, light].map(BigInt))
      active = id
    }
    const bytes = 4 * width * rows
    const output = BigInt(frameBase + y * width * 4)
    api.web_rows(context, output, BigInt(y), BigInt(rows))
    return new Uint8Array(memory.buffer, Number(output), bytes).slice().buffer
  }
}

if (location.pathname.endsWith('/ultraray-thread.js')) {
  let trace
  self.onmessage = ({data}) => {
    if (data.module) {
      trace = makeThread(data.module, data.memory, data.lane)
      return
    }
    const pixels = trace(data.job, data.y, data.rows)
    self.postMessage(pixels, [pixels])
  }
}
