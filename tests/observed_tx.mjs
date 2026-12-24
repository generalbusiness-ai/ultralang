// The native Ultra fixture emits this module. Validate and exercise its exports in a separate engine.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const bytes = readFileSync(process.argv[2])
assert.equal(WebAssembly.validate(bytes), true, 'emitted observed tx Wasm must validate')
const { instance } = await WebAssembly.instantiate(bytes)
const { TAKE, clear, admitted, count } = instance.exports
for (const [allowed, total] of [[1n, 1n], [0n, 1n], [0n, 1n], [1n, 2n]]) {
  clear()
  assert.equal(TAKE(allowed), 0n)
  assert.equal(admitted(), allowed)
  assert.equal(count(), total)
}
console.log('Wasm passed WebAssembly.validate, zero replies, two refusals and a successful retry')
