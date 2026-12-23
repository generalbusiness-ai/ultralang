// The native compiler exposes byte buffers by handle and i64s as BigInts.
const encoder = new TextEncoder()
const decoder = new TextDecoder()

export async function loadModule(name) {
  const response = await fetch('/wasm/' + name + '.wasm')
  if (!response.ok) throw new Error('Unable to load ' + name)
  return WebAssembly.compile(await response.arrayBuffer())
}

export function bytes(ex, handle) {
  return new Uint8Array(ex.memory.buffer, Number(ex.bytes_ptr(handle)), Number(ex.bytes_len(handle))).slice()
}

export function read(ex, handle) {
  return decoder.decode(bytes(ex, handle))
}

export function write(ex, text, handle) {
  const data = encoder.encode(text)
  if (handle) ex.bytes_clear(handle)
  else handle = ex.bytes_new(BigInt(data.length + 1))
  for (const byte of data) ex.bytes_push_u8(handle, BigInt(byte))
  return handle
}

export async function instance(module) {
  const ex = (await WebAssembly.instantiate(module)).exports
  const out = ex.bytes_new(16384n)
  const call = (fn, ...args) => {
    fn(...args, out)
    return read(ex, out)
  }
  return { ex, call, json: (fn, ...args) => JSON.parse(call(fn, ...args)) }
}

export async function check(module, source) {
  const start = performance.now()
  const cx = (await WebAssembly.instantiate(module)).exports
  const buf = write(cx, source)
  const model = cx.checker_parse(cx.bytes_ptr(buf), cx.bytes_len(buf))
  if (!model) return { ok: 0, states: 0, ex: 0, trace: '', err: 'Check the state machine syntax.', ms: performance.now() - start }
  const ok = Number(cx.checker_run(model, 10000n) === 1n)
  const trace = cx.bytes_new(512n)
  cx.checker_trace(model, trace)
  return { ok, states: Number(cx.checker_states(model)), ex: Number(cx.checker_exhaustive(model) === 1n),
    trace: read(cx, trace).trim(), err: '', ms: performance.now() - start }
}
