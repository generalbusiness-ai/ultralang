// No browser, geometry helper, canvas or image codec. The original bare
// Ultra Wasm module can render and encode both previews in its own memory.
import assert from 'node:assert/strict'
import {existsSync, readFileSync} from 'node:fs'
import {createHash} from 'node:crypto'

const site = new URL('../../../',import.meta.url)
const root = existsSync(new URL('public/wasm/',site)) ? new URL('public/',site) : site
const file = path => readFileSync(new URL(path,root))
const module = new WebAssembly.Module(file('wasm/examples/ultraray.wasm'))
assert.deepEqual(WebAssembly.Module.imports(module),[])
const preview = 2n
const scene = 64n * 1024n * 1024n
const context = 1024n * 1024n
const pixels = 2n * context

function check(name, count, expected) {
  const api = new WebAssembly.Instance(module).exports
  const bytes = file('examples/ultraray/' + name + '.bin')
  const input = api.alloc(BigInt(bytes.length))
  new Uint8Array(api.memory.buffer,Number(input),bytes.length).set(bytes)
  const page = api.web_page(input,BigInt(bytes.length))
  assert(page)
  const capacity = api.web_capacity(page)
  assert(capacity > 0n)
  api.memory.grow(Math.ceil((Number(scene+capacity)-api.memory.buffer.byteLength)/65536))
  assert.equal(api.web_unpack(scene,capacity,page,0n,preview),1n)
  assert.equal(api.web_validate(scene,capacity),count)
  api.web_prepare(context,scene,preview,0n,0n)
  const height = api.web_height(preview)
  assert.equal(api.web_rows(context,pixels,0n,height),height)
  const out = api.web_png(pixels,preview)
  assert(out)
  const png = new Uint8Array(api.memory.buffer,Number(api.web_data(out)),Number(api.web_length(out)))
  assert.equal(createHash('sha256').update(png).digest('hex'),expected)
  console.log(name, Number(count), 'triangles, standalone Wasm PNG matches reference')
}

check('hat',202870n,'74f3fac30d34923e5c3fe8fbb23d861af9439d86af922da58846b757e310af8c')
check('original',179574n,'5dbc191531a0e333cbf85892b0ec74bbe5202aba2c4c0b09044ac83fb1593886')
