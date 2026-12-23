import { runWasi } from './wasi.js'
import { execute, put } from './commands.js'
import { read } from './wasm.js'

async function run({ module, slug, fields }) {
  const values = Object.values(fields)
  if (WebAssembly.Module.imports(module).some(x => x.module === 'wasi_snapshot_preview1')) {
    const { summary, body, failed, commands, wasm } = await execute(module, slug, values, runWasi)
    return { summary, output: body, failed, invocation: commands[0], wasm }
  }

  // The service adapter may request a local example module as raw input.
  const ex = (await WebAssembly.instantiate(module)).exports
  const inputs = Array.from({ length: 3 }, (_, i) => put(ex, values[i] ?? ''))
  const asset = ex.web_asset?.(inputs[0])
  let data = new Uint8Array()
  if (asset) {
    const response = await fetch('/wasm/examples/' + read(ex, asset) + '.wasm')
    if (!response.ok) throw Error('Could not load the selected file.')
    data = new Uint8Array(await response.arrayBuffer())
  }
  const results = Array.from({ length: 3 }, () => ex.bytes_new(256n))
  const failed = ex.web_run(...inputs, put(ex, data), ...results) !== 0n
  const [summary, output, exchanges] = results.map(h => read(ex, h))
  return { summary: summary || 'Run stopped', output, exchanges, failed }
}

self.onmessage = async event => {
  try {
    self.postMessage(await run(event.data))
  } catch (error) {
    self.postMessage({ failed: true, summary: 'Run stopped', output: error.message })
  }
}
