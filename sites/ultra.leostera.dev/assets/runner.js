import { bytes, read, write, check } from './wasm.js'

// Separate each run from the page so even non-terminating input can be stopped.
// app.wasm selects the export, parses the integers and formats the arguments.
async function compile(module, appModule, source, input) {
  const ex = (await WebAssembly.instantiate(appModule)).exports
  const start = performance.now()
  const ux = (await WebAssembly.instantiate(module)).exports
  const env = ux.ultra_new()
  const buf = write(ux, source)
  if (ux.ultra_compile(env, ux.bytes_ptr(buf), ux.bytes_len(buf)) !== 1n)
    throw new Error('The compiler could not read this program. Check the UltraLang syntax.')
  const wasm = bytes(ux, ux.ultra_emit_native_wasm(env))
  const cMs = performance.now() - start
  const program = (await WebAssembly.instantiate(wasm)).instance.exports
  const fn = read(ex, ex.app_pg_name(write(ex, source)))
  const target = program[fn]
  const arity = typeof target === 'function' ? BigInt(target.length) : -1n
  const display = ex.bytes_new(64n), error = ex.bytes_new(128n)
  const values = ex.app_pg_inputs(write(ex, input), arity, display, error)
  if (!values) throw new Error(read(ex, error))
  const args = Array.from({ length: Number(ex.vec_len(values)) }, (_, i) => ex.vec_get(values, BigInt(i)))
  const run = performance.now()
  const result = target(...args)
  return { ok: 1, bytes: wasm.length, cMs, rMs: performance.now() - run, ms: performance.now() - start,
    fn, args: read(ex, display), res: String(result ?? 0), err: '' }
}

self.onmessage = async ({ data: { module, appModule, source, input, compute } }) => {
  try {
    const result = compute ? await compile(module, appModule, source, input) : await check(module, source)
    self.postMessage({ result })
  } catch (err) {
    self.postMessage({ error: err.message })
  }
}
