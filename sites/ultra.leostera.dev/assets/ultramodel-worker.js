// One job per worker, with private Wasm memory. All geometry, shading,
// ray tracing and PNG encoding run inside the standalone Ultra module.
self.onmessage = async ({data}) => {
  try {
    const response = await fetch('/wasm/examples/ultramodel.wasm')
    if (!response.ok) throw Error('Could not load UltraModel.')
    const {instance} = await WebAssembly.instantiate(await response.arrayBuffer())
    const api = instance.exports
    const triangles = Number(api.web_render(...data.map(BigInt)))
    if (triangles <= 0) throw Error('Could not build the model.')
    const width = Number(api.web_width()), height = Number(api.web_height())
    const base = Number(api.web_pixels())
    self.postMessage({width, height, triangles})
    // Each strip also traces two neighboring rows on either side for depth of field.
    const stripRows = 20
    for (let first = 0; first < height; first += stripRows) {
      const count = Math.min(stripRows, height - first)
      if (Number(api.web_rows(BigInt(first), BigInt(count))) !== count) {
        throw Error('Could not render the frame.')
      }
      // Wasm memory can grow during the call. Always copy from its current buffer.
      const offset = base + first * width * 4
      const pixels = api.memory.buffer.slice(offset, offset + count * width * 4)
      self.postMessage({first, count, pixels}, [pixels])
    }
    const start = Number(api.web_png()), size = Number(api.web_png_size())
    if (!start || !size) throw Error('Could not encode the PNG.')
    const png = api.memory.buffer.slice(start, start + size)
    self.postMessage({png}, [png])
  } catch (error) {
    self.postMessage({error:error.message})
  }
}
