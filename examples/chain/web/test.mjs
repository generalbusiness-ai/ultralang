// Run with Node's built-in test runner. No server or npm packages.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import {
  Theatre, opening, publish, compile, execute, auditBuilds, archive, unpack, hex, OFFICE, DOOR, OK, REFUSED, REPEAT,
  CONFLICT, STALE, MISMATCH, INCOMPLETE, UNSUPPORTED, INVALID
} from './host.mjs'

const [app, compiler, alternate, remembers] = process.argv.slice(2).map(path => readFileSync(path))
const texts = ['two', 'three', 'door'].map(name =>
  readFileSync(new URL('../models/' + name + '.ultra', import.meta.url), 'utf8'))
const original = opening(app, compiler, texts)
const { manifest, store } = publish(app, compiler, original, texts[1])
const fresh = (rules = store) => new Theatre(app, manifest, rules)
function live() {
  const t = fresh(), { x } = t, book = t.open()
  const submit = q => t.submit(book, q)
  const one = submit(t.sell(1n, 1n)), two = submit(t.sell(2n, 1n))
  assert.equal(one.code, OK)
  assert.equal(two.code, OK)
  return { t, x, book, submit, one, two }
}
function complete() {
  const scene = live(), { t, book, submit, x } = scene
  assert.equal(submit(t.propose(9n, 1n)).code, OK)
  const adoption = submit(t.change(7n, 1n)), three = submit(t.sell(1n, 2n))
  assert.equal(adoption.code, OK)
  assert.equal(three.code, OK)
  return { ...scene, adoption, three, snapshot: t.snapshot(book) }
}

test('check the proposed start and keep admission separate from the reply', () => {
  assert.deepEqual([manifest.office, manifest.changes[0], manifest.gate].map(d => d.report.states), [6, 8, 4])
  const { t, x, book, submit } = live()
  assert.equal(submit(t.sell(1n, 2n)).code, REFUSED)
  const moved = new Uint8Array(16)
  new DataView(moved.buffer).setBigInt64(0, 0n, true)
  new DataView(moved.buffer).setBigInt64(8, 2n, true)
  const { check } = compile(compiler, texts[1])
  assert.deepEqual(check(moved), { ok: true, states: 4, why: '' })
  assert.equal(check(moved, 1n).ok, false)
  const broken = compile(compiler, texts[1].replace('< 3', '<= 3'))
  assert.match(broken.check(moved).why, /capacity.*init -> SELL\(1\) -> SELL\(1\)$/)
  assert.equal(submit(t.change(7n, 1n)).code, REFUSED)
  assert.equal(submit(t.propose(9n, 1n)).code, OK)
  const previous = x.tip(book), before = t.describe(previous)
  const ok = submit(t.change(7n, 1n))
  const after = t.describe(ok.row, previous)
  assert.equal(ok.report.states, 4)
  assert.equal(ok.code, OK)
  assert.equal(after.reply, 0n)
  assert.equal(after.judged, before.active)
  assert.notEqual(after.active, before.active)
  assert.deepEqual(after.state, [0n, 2n])
  assert.equal(t.describe(submit(t.sell(1n, 2n)).row).reply, 3n)
  assert.equal(submit(t.sell(2n, 2n)).code, REFUSED)
})

test('caller, exact target and checking the actual state are each required', () => {
  const { t, x, book, submit } = live()
  assert.equal(submit(t.propose(8n, 1n)).code, REFUSED)
  assert.equal(submit(t.propose(9n, 1n)).code, OK)
  const head = x.tip(book)
  for (const q of [
    t.change(8n, 1n), t.change(7n, 1n, manifest.office.id), t.change(7n, 1n, manifest.gate.id)
  ]) assert.equal(submit(q).code, REFUSED)
  assert.equal(x.tip(book), head)
  // A replacement can be safe from zero and invalid at the point of adoption.
  const incompatible = texts[1].replace('sold <= 3', 'sold <= 1').replace('sold < 3', 'sold < 1')
  const other = publish(app, compiler, original, incompatible)
  const r = new Theatre(app, other.manifest, other.store)
  const copy = r.replay(OFFICE, t.snapshot(book, 2)).book
  assert.equal(r.submit(copy, r.propose(9n, 1n)).code, OK)
  const no = r.submit(copy, r.change(7n, 1n))
  assert.equal(no.code, REFUSED)
  assert.match(no.report.why, /capacity.*init/)
  assert.equal(r.x.position(r.x.tip(copy)), 3n)
})

test('a pending sale keeps its parent, request and observed peer', () => {
  const t = fresh(), { x } = t, book = t.open()
  const pending = t.decide({ prev: x.tip(book), request: t.stage(t.sell(2n, 1n)), observed: t.address(DOOR) })
  assert.equal(pending.code, OK)
  const first = t.submit(book, t.sell(1n, 1n))
  assert.equal(t.describe(first.row).reply, 1n)
  assert.equal(Number(x.code(x.chain_commit(book, pending.effect))), STALE)
  assert.equal(x.tip(book), first.row)
  const second = t.submit(book, t.sell(2n, 1n))
  assert.equal(t.describe(second.row).reply, 2n)
  assert.equal(x.bytes_eq(x.observation(second.row), t.address(DOOR)), 1n)
  assert.equal(fresh().replay(OFFICE, t.snapshot(book)).code, OK)
  // Reusing the staging buffer hasn't changed the outstanding decision.
  const other = t.open()
  const old = x.chain_commit(other, pending.effect)
  assert.equal(Number(x.code(old)), OK)
  assert.equal(t.describe(x.receipt(old)).who, 2n)
  assert.equal(fresh().replay(OFFICE, t.snapshot(other)).code, OK)
})

test('an in-place edit during a refused turn never reaches a published seat count', () => {
  const { t, x, book } = live()
  const saved = t.snapshot(book), tip = x.tip(book)
  const turn = x.chain_turn(tip, t.stage(t.sell(1n, 2n)), t.address(DOOR))
  const privateState = x.registers(x.turn_parent(turn))
  const byte = Number(x.bytes_ptr(privateState))
  new Uint8Array(x.memory.buffer)[byte] ^= 1
  assert.equal(x.bytes_eq(privateState, x.registers(tip)), 0n)
  assert.equal(Number(x.code(x.chain_commit(book, 0n))), INVALID)
  const denied = x.chain_bind(turn, x.chain_refuse(0n))
  assert.equal(Number(x.code(x.chain_commit(book, denied))), REFUSED)
  assert.deepEqual(t.snapshot(book), saved)
  assert.equal(fresh().replay(OFFICE, saved).code, OK)
})

test('rewind any prefix, retry across the rule change, reject conflicting writes', () => {
  const { t, book, x, snapshot, one } = complete()
  for (let i = 0; i <= 5; i++) {
    const r = fresh(), result = r.replay(OFFICE, t.snapshot(book, i))
    assert.equal(result.code, OK)
    assert.equal(result.at, i)
    assert.deepEqual(r.describe(r.x.tip(result.book)), t.describe(x.at_position(book, BigInt(i))))
  }
  const r = fresh(), back = r.replay(OFFICE, snapshot).book
  const retry = r.submit(back, r.sell(1n, 1n))
  assert.equal(retry.code, REPEAT)
  assert.deepEqual(r.describe(retry.row), t.describe(one.row))
  assert.equal(r.submit(back, r.change(1n, 1n)).code, CONFLICT)
  assert.equal(r.x.position(r.x.tip(back)), 5n)
  assert.equal(x.position(x.tip(book)), 5n)
})

test('require all frames and the expected head before executing any rule', () => {
  const { snapshot } = complete()
  const reader = fresh()
  reader.get = () => assert.fail('rule executed before structural verification')
  assert.equal(reader.replay(OFFICE, { ...snapshot, frames: snapshot.frames.slice(0, -1) }).code, INCOMPLETE)
  const truncated = structuredClone(snapshot)
  truncated.frames.at(-1)[2] ^= 1
  assert.equal(reader.replay(OFFICE, truncated).code, MISMATCH)
  snapshot.expected[31] ^= 1
  assert.equal(reader.replay(OFFICE, snapshot).code, MISMATCH)
})

test('a missing or replaced historical package stops at the last verifiable entry', () => {
  const { snapshot } = complete()
  for (const key of ['substitute', 'corrupt', 'missing']) {
    const rules = new Map(store), pin = hex(manifest.changes[0].id), original = rules.get(pin)
    if (key === 'missing') rules.delete(pin)
    else if (key === 'substitute') rules.set(pin, store.get(hex(manifest.office.id)))
    else {
      const broken = original.slice()
      broken[broken.length - 1] ^= 1
      rules.set(pin, broken)
    }
    const r = new Theatre(app, manifest, rules, { trustedArchive: true })
    assert.equal(r.replay(OFFICE, snapshot, false).code, OK)
    assert.deepEqual(r.replay(OFFICE, snapshot), { code: UNSUPPORTED, at: 3 })
  }
  assert.deepEqual(fresh(new Map()).replay(OFFICE, snapshot), { code: UNSUPPORTED, at: 0 })
})

test('a correctly linked lie fails semantic replay even with its own matching receipt', () => {
  const { t, x, book, one } = live()
  const previous = x.tip(book), q = t.change(7n, 1n)
  const fake = x.chain_accept(x.registers(previous), 442n)
  x.chain_send(fake, t.address(DOOR), x.registers(one.row))
  assert.equal(x.code(x.chain_commit(book, x.chain_bind(x.chain_turn(previous, t.stage(q), t.address(DOOR)), fake))), 1n)
  const receipt = t.snapshot(book)
  assert.equal(fresh().replay(OFFICE, receipt, false).code, OK)
  assert.deepEqual(fresh().replay(OFFICE, receipt), { code: MISMATCH, at: 2 })
})

test('the door accepts 3, 2, 1 once each and recognizes 3 again after restart', () => {
  const { t, x, book, one, two, three, adoption } = complete(), gate = t.open(DOOR)
  assert.equal(x.chain_message(adoption.row, 0n, t.address(DOOR)), 0n)
  assert.equal(x.chain_message(one.row, 0n, t.address(OFFICE)), 0n)
  for (const sale of [three, two, one]) {
    const a = t.submit(gate, x.chain_message(sale.row, 0n, t.address(DOOR)))
    assert.equal(a.code, OK)
    assert.equal(t.describe(a.row).cause, t.describe(sale.row).head)
    assert.equal(t.describe(a.row).reply, 0n)
  }
  const r = fresh(), office = r.replay(OFFICE, t.snapshot(book)).book
  const door = r.replay(DOOR, t.snapshot(gate)).book
  const retry = r.submit(door, r.x.chain_message(r.x.tip(office), 0n, r.address(DOOR)))
  assert.equal(retry.code, REPEAT)
  assert.equal(r.describe(retry.row).position, 1)
  assert.equal(r.describe(r.x.tip(door)).position, 3)
})

test('compiled adapters keep negative replies, full-width values and failed guards distinct', () => {
  const src = texts[0].replace(/^  sold$/m, '  -9007199254740993')
  const m = compile(compiler, src)
  const x = new WebAssembly.Instance(new WebAssembly.Module(m.image.wasm)).exports
  assert.throws(() => execute(x, new Uint8Array(7), 0n, [1n]), /width/)
  assert.throws(() => execute(x, new Uint8Array(m.initial.length).fill(255), 0n, [1n]), /layout/)
  const a = execute(x, m.initial, 0n, [1n])
  assert.equal(a.reply, -9007199254740993n)
  assert.equal(execute(x, a.state, 0n, [3n]), null)
  const pending = execute(x, a.state, 2n, [9n])
  assert.equal(execute(x, pending.state, 1n, [7n, 0n]), null)
  assert.equal(execute(x, pending.state, 1n, [7n, 1n]).reply, 0n)
})

test('a proposed rule cannot write a ticket before deciding whether to refuse', () => {
  const early = texts[0].replace('guard sold < 2', 'pending = 0\n  guard sold < 2')
  assert.throws(() => compile(compiler, early), /requires guards before register writes/)
})

test('the WebAssembly reader agrees on the native UCH3 and UCH4 wire vectors', () => {
  const t = fresh(), { x } = t
  const bytes = (...values) => {
    const b = x.bytes_new(BigInt(values.length))
    for (const v of values) x.bytes_push_u8(b, BigInt(v))
    return b
  }
  const rules = bytes(...Array.from({ length: 32 }, (_, i) => i))
  const id = n => x.chain_hash(bytes(n))
  const root = x.chain_start(id(7), rules, bytes(5))
  const dest = x.chain_start(id(11), rules, bytes(0))
  const q = x.chain_request(id(41), 9007199254740993n, bytes(0))
  const e = x.chain_accept(bytes(6), -9007199254740993n)
  x.chain_send(e, x.actor(dest), bytes(99))
  const row = x.chain_step(x.chain_bind(x.chain_turn(root, q, bytes(4, 0, 5)), e))
  const delivery = x.chain_turn(dest, x.chain_message(row, 0n, x.actor(dest)), bytes())
  const next = x.chain_step(x.chain_bind(delivery, x.chain_accept(bytes(1), 0n)))
  const head = r => {
    const p = Number(x.bytes_ptr(x.head(r)))
    return hex(new Uint8Array(x.memory.buffer, p, 32))
  }
  assert.equal(head(row), '86146f77ab4eda88a55ba4ff652f82e2c05af488b93df644c018f35a13520d3a')
  assert.equal(head(next), '91517d9d293541a1a77ae3c0c58ff2347558ab6b88ccb3263a61171e52088abd')
  const pin = x.chain_request_at(id(41), 9007199254740993n, bytes(0), x.head(root))
  const bound = x.chain_accept(bytes(6), -9007199254740993n)
  x.chain_send(bound, x.actor(dest), bytes(99))
  assert.equal(head(x.chain_step(x.chain_bind(x.chain_turn(root, pin, bytes(4, 0, 5)), bound))), 'fb0d1246bc37d56c0f2cee877671e2aaa3a80b02eeb7742970f7d5d411068b7c')
})

test('the same sold-out receipt can precede two future programs, with no substitution', () => {
  const first = new Theatre(app, original.manifest, original.store), office = first.open()
  first.submit(office, first.sell(1n, 1n))
  first.submit(office, first.sell(2n, 1n))
  const snapshot = first.snapshot(office)
  assert.equal(snapshot.through, 2)
  assert.equal(original.manifest.changes.length, 0)
  const other = publish(app, compiler, original, texts[1].replace('guard sold', 'guard desk == 1 && sold'))
  const a = fresh(), b = new Theatre(app, other.manifest, other.store)
  const ac = a.replay(OFFICE, snapshot).book, bc = b.replay(OFFICE, snapshot).book
  for (const [t, book] of [[a, ac], [b, bc]]) {
    assert.equal(t.describe(t.x.tip(book)).head, hex(snapshot.expected))
    assert.equal(t.submit(book, t.propose(9n, 1n)).code, OK)
  }
  assert.notEqual(a.describe(a.x.tip(ac)).head, b.describe(b.x.tip(bc)).head)
  const approvedA = b.replay(OFFICE, a.snapshot(ac))
  assert.equal(approvedA.code, OK)
  assert.equal(b.submit(approvedA.book, b.change(7n, 1n)).code, REFUSED)
  assert.equal(a.submit(ac, a.change(7n, 1n)).code, OK)
  assert.equal(b.submit(bc, b.change(7n, 1n)).code, OK)
  assert.equal(a.submit(ac, a.sell(2n, 2n)).code, OK)
  assert.equal(b.submit(bc, b.sell(2n, 2n)).code, REFUSED)
  assert.deepEqual(first.replay(OFFICE, a.snapshot(ac)), { code: UNSUPPORTED, at: 3 })
})

test('no slot order, omitted name or default can erase the first two tickets', () => {
  const reordered = texts[1].replace('reg pending 0..1 0\nreg sold 0..4 0', 'reg sold 0..4 0\nreg pending 0..1 0')
  assert.notEqual(reordered, texts[1])
  for (const source of [texts[1], reordered]) {
    for (const rename of [false, true]) {
      const rule = rename ? source.replaceAll('sold', 'issued') : source
      const deployment = publish(app, compiler, original, rule)
      const reader = () => new Theatre(app, deployment.manifest, deployment.store)
      const t = reader(), book = t.open()
      const send = q => t.submit(book, q)
      const seats = [1n, 2n].map(n => t.describe(send(t.sell(n, 1n)).row).reply)
      assert.equal(send(t.propose(9n, 1n)).code, OK)
      const adopted = send(t.change(7n, 1n))
      assert.equal(adopted.code, rename ? REFUSED : OK)
      if (!rename) {
        assert.deepEqual(t.describe(adopted.row).state, source === reordered ? [2n, 0n] : [0n, 2n])
        seats.push(t.describe(send(t.sell(1n, 2n)).row).reply)
        assert.deepEqual(seats, [1n, 2n, 3n])
      } else {
        assert.equal(send(t.sell(1n, 2n)).code, REFUSED)
        assert.deepEqual(seats, [1n, 2n])
      }
      assert.equal(send(t.sell(2n, 2n)).code, REFUSED)
      assert.equal(reader().replay(OFFICE, t.snapshot(book)).code, OK)
    }
  }
})

test('a field outside every invariant can still make a sale fail', () => {
  const source = texts[1].replace('inv capacity', 'reg extra 0..1 0\ninv capacity')
    .replace('sold += 1', 'extra += 1\n  sold += 1')
  assert.throws(() => publish(app, compiler, original, source), /reg_range_safety.*SELL.*SELL/)
})

test('recompile the recorded source and reject a different executable or tool', () => {
  const copy = structuredClone(store)
  assert.equal(auditBuilds(manifest, copy, () => compiler, () => app), 3)
  const wrong = compile(compiler, texts[1].replace('sold < 3', 'sold < 4'))
  const forged = structuredClone(store), module = forged.get(hex(manifest.changes[0].id))
  const code = WebAssembly.Module.customSections(new WebAssembly.Module(module), 'chain.code')[0]
  const offset = Buffer.from(module).indexOf(Buffer.from(code))
  assert.ok(offset > 0)
  assert.equal(wrong.image.wasm.length, code.byteLength)
  module.set(wrong.image.wasm, offset)
  assert.throws(() => auditBuilds(manifest, forged, () => compiler, () => app), /recorded build/)
  // A publisher can hash the lie again. A matching digest by itself is
  // insufficient. Rebuilding must reject even the newly named module.
  const x = fresh().x, n = BigInt(module.length), p = x.alloc(n), b = x.bytes_new(n)
  new Uint8Array(x.memory.buffer, Number(p), module.length).set(module)
  x.bytes_push(b, p, n)
  const digest = x.chain_hash(b)
  const id = new Uint8Array(x.memory.buffer, Number(x.bytes_ptr(digest)), 32).slice()
  assert.notDeepEqual(id, manifest.changes[0].id)
  const lying = structuredClone(manifest)
  lying.changes[0].id = id
  forged.set(hex(id), module)
  assert.throws(() => auditBuilds(lying, forged, () => compiler, () => app), /recorded build/)
  assert.deepEqual(fresh(forged).replay(OFFICE, complete().snapshot), { code: UNSUPPORTED, at: 0 })
  const otherTool = Uint8Array.from([...compiler, 0, 2, 1, 65])
  assert.throws(() => auditBuilds(manifest, copy, () => otherTool, () => app), /recorded build/)
})

test('four adoptions use the pinned adapters and survive a host rebuild', () => {
  // Add a valid custom section to distinguish builds of the same adapter.
  const revision = n => Uint8Array.from([...app, 0, 2, 1, n])
  let next = original, snapshot
  const tools = new Map()
  for (let i = 1; i <= 4; i++) {
    const adapter = revision(65 + i)
    next = publish(adapter, compiler, next, texts[1])
    const target = next.manifest.changes.at(-1)
    tools.set(hex(target.id), adapter)
    const t = new Theatre(revision(90), next.manifest, next.store)
    const book = snapshot ? t.replay(OFFICE, snapshot).book : t.open()
    if (i === 1) assert.equal(t.submit(book, t.sell(1n, 1n)).code, OK)
    assert.equal(t.submit(book, t.propose(9n, BigInt(i))).code, OK)
    const adopted = t.submit(book, t.change(7n, BigInt(i)))
    assert.equal(adopted.code, OK)
    assert.equal(t.describe(adopted.row).active, hex(target.id))
    snapshot = t.snapshot(book)
  }
  const reader = new Theatre(revision(91), next.manifest, next.store)
  const checked = reader.replay(OFFICE, snapshot)
  assert.equal(checked.code, OK)
  assert.equal(checked.at, 9)
  assert.equal(reader.describe(reader.submit(checked.book, reader.sell(2n, 1n)).row).reply, 2n)
  assert.equal(auditBuilds(next.manifest, next.store, () => compiler, id => tools.get(id) ?? app), 6)
  const missing = new Map(next.store)
  missing.delete(hex(next.manifest.changes[1].id))
  const partial = new Theatre(app, next.manifest, missing)
  assert.deepEqual(partial.replay(OFFICE, snapshot), { code: UNSUPPORTED, at: 4 })
})

test('100,000 refused requests leave owner memory and history unchanged', () => {
  const { t, x, book, submit } = live()
  const size = x.memory.buffer.byteLength, tip = x.tip(book)
  for (let i = 2n; i < 100002n; i++) assert.equal(submit(t.sell(1n, i)).code, REFUSED)
  assert.equal(x.tip(book), tip)
  assert.equal(x.memory.buffer.byteLength, size)
  assert.ok(t.requests.use().memory.buffer.byteLength <= 2 ** 21)
  assert.equal(submit(t.propose(9n, 1n)).code, OK)
  assert.equal(submit(t.change(7n, 1n)).code, OK)
  assert.equal(submit(t.sell(1n, 2n)).code, OK)
})

test('retain complete handlers with the history and independently check a restored build', () => {
  const { snapshot } = complete()
  const file = archive(manifest, store, [snapshot])
  const copy = unpack(file)
  const { through, expected } = snapshot, receipt = { through, expected, frames: copy.logs[0], checkpoint: copy.checkpoints[0] }
  const host = () => new Theatre(app, copy.manifest, copy.store)
  assert.deepEqual(host().replay(OFFICE, receipt), { code: UNSUPPORTED, at: 0 })
  const reader = new Theatre(app, copy.manifest, copy.store, { trustedArchive: true })
  const restored = reader.replay(OFFICE, receipt)
  assert.equal(restored.code, OK)
  assert.equal(reader.submit(restored.book, reader.sell(2n, 2n)).code, UNSUPPORTED)
  assert.equal(auditBuilds(copy.manifest, copy.store, () => compiler, () => app), 3)
  assert.equal(host().replay(OFFICE, receipt).code, OK)
  assert.throws(() => archive(manifest, new Map(), [snapshot]), /Missing rule/)
})

test('a new handler changes the request language and sends, even after a cold restart', () => {
  const deployment = publish(alternate, compiler, original, texts[1])
  const t = new Theatre(app, deployment.manifest, deployment.store), book = t.open()
  const b = { who: 1n, key: 2n, body: Uint8Array.of(66) }
  assert.equal(t.submit(book, b).code, REFUSED)
  const one = t.submit(book, t.sell(1n, 1n))
  assert.equal(t.x.chain_message(one.row, 1n, t.x.accounts()), 0n)
  assert.equal(t.submit(book, t.propose(9n, 1n)).code, OK)
  assert.equal(t.submit(book, t.change(7n, 1n)).code, OK)
  assert.equal(t.submit(book, t.sell(1n, 2n)).code, REFUSED)
  const two = t.submit(book, b)
  assert.equal(t.describe(two.row).reply, 2n)
  assert.notEqual(t.x.chain_message(two.row, 0n, t.address(DOOR)), 0n)
  assert.notEqual(t.x.chain_message(two.row, 1n, t.x.accounts()), 0n)
  const receipt = t.snapshot(book)
  const copy = unpack(archive(deployment.manifest, deployment.store, [receipt]))
  for (const current of [app, alternate]) {
    const reader = new Theatre(current, copy.manifest, copy.store, { trustedArchive: true })
    const checked = reader.replay(OFFICE, { ...receipt, frames: copy.logs[0], checkpoint: copy.checkpoints[0] })
    assert.equal(checked.code, OK)
    assert.notEqual(reader.x.chain_message(reader.x.tip(checked.book), 1n, reader.x.accounts()), 0n)
  }
})

test('both former overselling rules fail adoption and leave exactly two tickets', () => {
  for (const limit of ['limit', '3']) {
    const source = [
      'state BoxOffice', 'reg issued 0..4 0', 'reg limit 0..3 3',
      'inv capacity expr issued <= ' + limit,
      'tx SELL (desk:1..2) effects(state)', '  guard issued < ' + limit,
      '  issued += 1', '  issued', ''
    ].join('\n')
    const rules = publish(app, compiler, original, source)
    const t = new Theatre(app, rules.manifest, rules.store), book = t.open()
    const send = q => t.submit(book, q)
    assert.equal(t.describe(send(t.sell(1n, 1n)).row).reply, 1n)
    assert.equal(t.describe(send(t.sell(2n, 1n)).row).reply, 2n)
    assert.equal(send(t.propose(9n, 1n)).code, OK)
    const saved = t.snapshot(book)
    assert.equal(send(t.change(7n, 1n)).code, REFUSED)
    for (let i = 2n; i < 7n; i++) assert.equal(send(t.sell(1n, i)).code, REFUSED)
    assert.deepEqual(t.snapshot(book), saved)
    assert.equal(t.replay(OFFICE, saved).code, OK)
  }
})
test('compact rewind answers retries and verification can rebuild state', () => {
  const { snapshot } = complete(), bare = { ...snapshot, checkpoint: undefined }
  const cold = fresh(), index = cold.replay(OFFICE, bare, false)
  assert.equal(index.code, OK)
  assert.equal(cold.submit(index.book, cold.sell(1n, 1n)).code, REPEAT)
  assert.equal(cold.submit(index.book, cold.sell(1n, 8n)).code, INCOMPLETE)
  assert.equal(cold.submit(index.book, cold.change(1n, 1n)).code, CONFLICT)
  const stale = structuredClone(snapshot)
  stale.checkpoint[0] ^= 1
  assert.equal(fresh().replay(OFFICE, stale, false).code, MISMATCH)
  const t = fresh(), read = t.replay(OFFICE, bare)
  assert.equal(read.code, OK)
  assert.deepEqual(t.snapshot(read.book), snapshot)
  const rewind = t.replay(OFFICE, snapshot, false)
  assert.equal(rewind.code, OK)
  assert.equal(t.x.registers(t.x.at_position(rewind.book, 1n)), 0n)
  const earlier = t.snapshot(rewind.book, 1)
  assert.equal(earlier.checkpoint, undefined)
  assert.equal(t.replay(OFFICE, earlier).code, OK)
  const compact = unpack(archive(manifest, store, [earlier]))
  assert.equal(compact.checkpoints[0], undefined)
  assert.equal(t.submit(rewind.book, t.sell(1n, 1n)).code, REPEAT)
})

test('a pending proposal survives compact restore and its approval pins the precise offer', () => {
  const { t, book } = live()
  const offer = t.submit(book, t.propose(9n, 1n))
  const snap = t.snapshot(book), target = hex(manifest.changes[0].id)
  assert.equal(t.describe(offer.row).proposal, target)
  assert.equal(snap.checkpoint.length, manifest.office.initial.length + 32)
  const reader = fresh(), copy = reader.replay(OFFICE, snap, false).book
  const approve = { ...reader.change(7n, 1n), basedOn: snap.expected }
  const d = reader.rule(reader.get(manifest.office.id), OFFICE)
  const x = reader.x
  const standalone = d(x.registers(x.tip(copy)), reader.stage(approve), reader.address(DOOR))
  assert.equal(standalone.code, OK)
  assert.equal(hex(standalone.next), target)
  assert.equal(reader.submit(copy, reader.propose(9n, 2n)).code, OK)
  assert.equal(reader.submit(copy, approve).code, STALE)
  const confirmed = { ...approve, basedOn: reader.snapshot(copy).expected }
  const adopted = reader.submit(copy, confirmed)
  assert.equal(adopted.code, OK)
  assert.equal(reader.describe(adopted.row).proposal, null)
  assert.equal(reader.describe(adopted.row).basedOn, hex(confirmed.basedOn))
  assert.equal(reader.submit(copy, confirmed).code, REPEAT)
  assert.equal(reader.submit(copy, approve).code, CONFLICT)
  assert.equal(fresh().replay(OFFICE, reader.snapshot(copy)).code, OK)
})

test('a rehearsal cannot prime a register in the archived adapter', () => {
  const { manifest, store } = opening(remembers, compiler, texts)
  const reader = () => new Theatre(app, manifest, store)
  const t = reader(), x = t.x, book = t.open()
  const sell = t.rule(t.get(manifest.office.id), OFFICE)
  for (let i = 0; i < 3; i++) {
    const preview = sell(x.registers(x.tip(book)), t.stage(t.sell(1n, 1n)), t.address(DOOR))
    assert.equal(preview.code, OK)
    assert.equal(preview.reply, 1n)
  }
  for (let n = 1n; n <= 2n; n++) {
    const sale = t.submit(book, t.sell(1n, n))
    assert.equal(sale.code, OK)
    assert.equal(t.describe(sale.row).reply, n)
  }
  assert.equal(reader().replay(OFFICE, t.snapshot(book)).code, OK)
})
