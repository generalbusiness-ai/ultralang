import { bytes, read, loadModule } from './wasm.js'
export { demos } from './data-demos.js'

const encoder = new TextEncoder()

// Copy text or raw bytes through the Ultra buffer ABI in one operation.
export function put(ex, value) {
  const data = typeof value === 'string' ? encoder.encode(value) : value
  const handle = ex.web_input(BigInt(data.byteLength))
  new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(handle)), data.byteLength).set(data)
  return handle
}

function vector(ex, handle) {
  const length = Number(ex.vec_len(handle))
  return Array.from({ length }, (_, i) => ex.vec_get(handle, BigInt(i)))
}

async function loadConsole() {
  if (import.meta.url.startsWith('file:')) {
    // Node also runs the same bridge against the local build in the CLI checks.
    const { readFile } = await import('node:fs/promises')
    return WebAssembly.compile(await readFile(new URL('../wasm/examples/console.wasm', import.meta.url)))
  }
  return loadModule('examples/console')
}

let compiled

// Ultra provides the files, argv, stdin and exit policy for each invocation.
// The browser supplies an isolated WASI filesystem and loads emitted modules.
export async function execute(module, slug, values, runWasi) {
  const adapter = await (compiled ??= loadConsole().catch(error => { compiled = null; throw error }))
  const ex = (await WebAssembly.instantiate(adapter)).exports
  const state = ex.console_begin(put(ex, slug), put(ex, values[0] ?? ''), put(ex, values[1] ?? ''))
  if (ex.console_failed(state)) throw Error(read(ex, ex.console_body(state)))

  const entries = vector(ex, ex.console_files(state))
  const files = new Map()
  for (let i = 0; i < entries.length; i += 2)
    files.set(read(ex, entries[i]), bytes(ex, entries[i + 1]))

  const commands = []
  for (let step = ex.console_step(state); step; step = ex.console_step(state)) {
    const args = vector(ex, ex.console_args(step)).map(h => read(ex, h))
    const stdin = bytes(ex, ex.console_stdin(step))
    commands.push(read(ex, ex.console_invocation(step)))
    const result = await runWasi(module, slug, { args, stdin }, files)
    ex.console_record(state, BigInt(result.code), put(ex, result.stdout), put(ex, result.stderr))
  }

  let wasm
  const path = ex.console_artifact(state)
  if (path) {
    const built = files.get(read(ex, path))
    if (!built) throw Error('No WebAssembly file was written.')
    const { instance } = await WebAssembly.instantiate(built)
    const run = instance.exports[read(ex, ex.console_name(state))]
    if (ex.console_arity(state, typeof run === 'function' ? BigInt(run.length) : -1n)) {
      const value = run(...vector(ex, ex.console_inputs(state)))
      ex.console_result(state, BigInt(built.byteLength), value)
      wasm = built
    }
  }

  const download = ex.console_download(state)
  return {
    failed: !!ex.console_failed(state),
    body: read(ex, ex.console_body(state)),
    summary: read(ex, ex.console_summary(state)),
    download: download ? bytes(ex, download) : null,
    commands, wasm
  }
}
