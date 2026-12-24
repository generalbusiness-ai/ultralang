import { readDecision, bindAcceptance } from '../outcome.mjs'
// The browser supplies WebAssembly instances and transports opaque bytes.
// Addresses are genesis digests. BigInt keeps all 64 bits of request
// numbers, registers and replies. OFFICE and DOOR are local view names.
export const OFFICE = 10n, DOOR = 20n
export const OK = 1, REFUSED = 0, REPEAT = -1, CONFLICT = -2, STALE = -3,
  MISMATCH = -4, INCOMPLETE = -5, UNSUPPORTED = -6, INVALID = -7, NEED = -8
export const hex = bytes => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('')
const closed = buffer => {
  const module = new WebAssembly.Module(buffer)
  if (WebAssembly.Module.imports(module).length) throw Error('Expected a closed module')
  return module
}
const instantiate = module => new WebAssembly.Instance(module).exports
const load = buffer => instantiate(closed(buffer))
const read = (x, b) => new Uint8Array(x.memory.buffer, Number(x.bytes_ptr(b)), Number(x.bytes_len(b))).slice()
const put = (x, a) => {
  const n = BigInt(a.length), b = x.bytes_new(n), p = x.alloc(n || 1n)
  new Uint8Array(x.memory.buffer, Number(p), a.length).set(a)
  x.bytes_push(b, p, n)
  return b
}
const list = (x, items) => {
  const v = x.vec_new(BigInt(items.length || 1))
  for (const item of items) x.vec_push(v, item)
  return v
}
export const words = bytes => {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length)
  return Array.from({ length: bytes.length / 8 }, (_, i) => view.getBigInt64(i * 8, true))
}

// The workshop is needed only when making a rule. Keep it out of the reader.
export function compile(compiler, source) {
  const x = load(compiler), text = new TextEncoder().encode(source)
  const m = x.chain_compile(put(x, text))
  const why = () => new TextDecoder().decode(read(x, x.rule_error(m)))
  if (!x.rule_source(m)) throw Error(why())
  const initial = read(x, x.rule_initial(m))
  return {
    initial, image: { text, wasm: read(x, x.rule_wasm(m)), layout: read(x, x.rule_layout(m)) },
    check(state = initial, budget = 500n) {
      const ok = x.chain_check(m, put(x, state), budget) === 1n
      return { ok, states: Number(x.rule_states(m)), why: why() }
    }
  }
}

const same = (a, b) => a?.length === b?.length && a.every((v, i) => v === b[i])
const hash = (x, bytes) => x.chain_hash(put(x, bytes))
const issued = new WeakMap()

// One digest names the entire executable module. Custom sections travel
// with the adapter, even in a compiler-free reader.
function sections(module) {
  const get = name => {
    const parts = WebAssembly.Module.customSections(module, 'chain.' + name)
    if (parts.length !== 1) throw Error('Expected one ' + name + ' section')
    return new Uint8Array(parts[0])
  }
  return { text: get('source'), wasm: get('code'), layout: get('layout'), compiler: get('compiler') }
}

function build(application, compiler, source) {
  const model = compile(compiler, source), report = model.check()
  if (!report.ok) throw Error(report.why)
  const x = load(application), { text, wasm, layout } = model.image
  const module = read(x, x.chain_module(put(x, application), put(x, text), put(x, wasm),
    put(x, layout), hash(x, compiler)))
  const id = read(x, hash(x, module))
  // Release the workshop heap after each check. Repeated attempts from
  // the same state can reuse the answer without retaining old heaps.
  let last = model.initial, result = report
  const check = state => {
    if (!same(state, last)) {
      result = compile(compiler, source).check(state)
      last = state.slice()
    }
    return result
  }
  return { descriptor: { id, initial: model.initial }, module, report, check }
}

function install(store, built) {
  const { descriptor, module, report, check } = built, key = hex(descriptor.id)
  issued.set(module, { key, check })
  store.set(key, module)
  return { ...descriptor, report }
}

export function opening(application, compiler, sources) {
  const store = new Map()
  const office = install(store, build(application, compiler, sources[0]))
  const gate = install(store, build(application, compiler, sources[2]))
  return { manifest: { office, gate, changes: [] }, store }
}

const latest = m => m.changes.at(-1) ?? m.office
const all = m => [m.office, m.gate, ...m.changes]

// Publication makes a candidate available. Only the old rule can activate it.
export function publish(application, compiler, original, source) {
  const { manifest: current } = original, store = new Map(original.store)
  const target = install(store, build(application, compiler, source))
  return { manifest: { ...current, changes: [...current.changes, target] }, store }
}

// No executable from the archive runs during this audit. Rebuild its bytes
// with independently supplied compiler and application inputs, then compare.
export function auditBuilds(manifest, store, compilerFor, adapterFor) {
  const verified = []
  for (const d of all(manifest)) {
    const key = hex(d.id), bytes = store.get(key)
    if (!bytes) throw Error('Missing rule')
    const parts = sections(new WebAssembly.Module(bytes))
    const tool = compilerFor(hex(parts.compiler)), adapter = adapterFor(key)
    if (!tool || !adapter) throw Error('Missing trusted build inputs')
    const source = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(parts.text)
    const built = build(adapter, tool, source)
    if (!same(built.descriptor.id, d.id) || !same(built.descriptor.initial, d.initial) ||
        !same(built.module, bytes)) throw Error('Rule does not match its recorded build')
    verified.push([bytes, { key, check: built.check }])
  }
  for (const [bytes, proof] of verified) issued.set(bytes, proof)
  return verified.length
}

// A portable copy retains each module once alongside the decisions that
// use it. Keep the expected receipts separately. This file cannot vouch
// for its own contents or authorize running unknown code.
export function archive(manifest, store, snapshots) {
  const rules = all(manifest).map(d => {
    const key = hex(d.id), module = store.get(key)
    if (!module) throw Error('Missing rule ' + key)
    return [key, hex(d.initial), hex(module)]
  })
  const logs = snapshots.map(({ frames, through }) => frames.slice(0, through + 1).map(hex))
  const checkpoints = snapshots.map(s => s.checkpoint ? hex(s.checkpoint) : null)
  return JSON.stringify({ format: 'third-seat/3', rules, logs, checkpoints })
}

export function unpack(file) {
  const { format, rules, logs, checkpoints } = JSON.parse(file), store = new Map()
  if (format !== 'third-seat/3' || rules.length < 2 || checkpoints.length !== logs.length) throw Error('Unknown archive')
  const bytes = s => {
    if (s.length % 2 || /[^a-f0-9]/.test(s)) throw Error('Invalid hex')
    return Uint8Array.from(s.match(/../g) ?? [], h => parseInt(h, 16))
  }
  const [office, gate, ...changes] = rules.map(([key, initial, module]) => {
    if (key.length !== 64) throw Error('Invalid rule identity')
    store.set(key, bytes(module))
    return { id: bytes(key), initial: bytes(initial) }
  })
  return { manifest: { office, gate, changes }, store, logs: logs.map(frames => frames.map(bytes)), checkpoints: checkpoints.map(c => c == null ? undefined : bytes(c)) }
}

// The scalar adapter runs both the guards and the writes. Never read back
// scratch state on refusal. A malformed module or trap is an evaluation error.
export function execute(x, state, tag, args) {
  if (BigInt(state.length) !== x.turn__get(-2n) * 8n) throw Error('Unexpected state width')
  const fields = words(state)
  for (const [i, value] of fields.concat(args).entries()) {
    if (x.turn__set(BigInt(i), value) !== 1n) throw Error('Input outside scalar layout')
  }
  const status = x.turn__step(tag, BigInt(args.length))
  if (status === 0n) return null
  if (status !== 1n) throw Error('State outside the declared domain')
  const out = new DataView(new ArrayBuffer(state.length))
  fields.forEach((_, i) => out.setBigInt64(i * 8, x.turn__get(BigInt(i)), true))
  return { state: new Uint8Array(out.buffer), reply: x.turn__get(-1n) }
}

// Only codec operations use reusable scratch. Decisions always start
// with fresh memory and globals, including those of historical adapters.
class Scratch {
  constructor(bytes) {
    this.module = closed(bytes)
  }
  use() {
    if (!this.x || this.x.memory.buffer.byteLength > 2 ** 21)
      this.x = instantiate(this.module)
    return this.x
  }
}

export class Theatre {
  constructor(application, manifest, store, { trustedArchive = false } = {}) {
    const x = this.x = load(application)
    this.store = store
    this.manifest = manifest
    this.trustedArchive = trustedArchive
    this.catalog = new Map(all(manifest).map(d => [hex(d.id), d]))
    this.programs = new Map()
    this.requests = new Scratch(application)
    this.probe = x.probe_result()
    this.key = x.bytes_new(48n)
    const root = (label, d) => x.chain_start(x.booth_id(label), put(x, d.id), put(x, d.initial))
    this.roots = new Map([[OFFICE, root(OFFICE, manifest.office)], [DOOR, root(DOOR, manifest.gate)]])
    this.people = new Map()
    for (let i = 1n; i <= 9n; i++) this.people.set(i, x.booth_id(i))
    this.input = x.chain_request(this.people.get(1n), 1n, x.bytes_new(128n))
    this.basis = x.bytes_new(32n)
    this.capacity = 128n
    this.buffer = x.alloc(this.capacity)
  }
  address(role) { return this.x.actor(this.roots.get(role)) }
  open(actor = OFFICE) { return this.x.chain_open(this.roots.get(actor)) }
  sell(who, key) {
    const x = this.requests.use()
    return { who, key, body: read(x, x.payload(x.sell(who, key))) }
  }
  proposal(method, who, key, target = latest(this.manifest).id) {
    const x = this.requests.use()
    const q = x[method](who, key, put(x, target))
    if (!q) throw Error('Expected a complete rule identity')
    return { who, key, body: read(x, x.payload(q)) }
  }
  propose(...args) { return this.proposal('propose', ...args) }
  change(...args) { return this.proposal('change', ...args) }
  // Client requests reuse an input buffer. A successful turn takes its own copy.
  stage(q) {
    if (typeof q === 'bigint') return q
    const x = this.x, n = BigInt(q.body.length), b = x.payload(this.input)
    if (n > this.capacity) {
      this.capacity = n * 2n
      this.buffer = x.alloc(this.capacity)
    }
    new Uint8Array(x.memory.buffer, Number(this.buffer), q.body.length).set(q.body)
    x.bytes_clear(b)
    x.bytes_push(b, this.buffer, n)
    if (!this.people.has(q.who)) return 0n
    if (q.basedOn != null) {
      if (q.basedOn.length !== 32) return 0n
      new Uint8Array(x.memory.buffer, Number(this.buffer), 32).set(q.basedOn)
      x.bytes_clear(this.basis)
      x.bytes_push(this.basis, this.buffer, 32n)
    }
    x.client(this.input, this.people.get(q.who), q.key, q.basedOn == null ? 0n : this.basis)
    return this.input
  }
  get(id) {
    const key = hex(id)
    if (this.programs.has(key)) return this.programs.get(key)
    const bytes = this.store.get(key), d = this.catalog.get(key), proof = issued.get(bytes)
    if (!d || !bytes || (!this.trustedArchive && proof?.key !== key)) return null
    const x = this.requests.use()
    if (!same(read(x, hash(x, bytes)), id)) return null
    const adapter = closed(bytes), image = sections(adapter)
    // A historical adapter that required the preceding request needs
    // its original reader. Never reinterpret it with the state-only ABI.
    if (instantiate(adapter).office_abi?.() !== 4n) return null
    const layout = x.chain_layout(put(x, image.layout))
    if (!layout || !same(read(x, x.defaults(layout)), d.initial)) return null
    const names = v => Array.from({ length: Number(x.vec_len(v)) }, (_, i) =>
      new TextDecoder().decode(read(x, x.vec_get(v, BigInt(i)))))
    const scalar = closed(image.wasm)
    const info = { get scalar() { return instantiate(scalar) }, adapter, check: proof?.check,
      id: id.slice(), layout: image.layout, fields: names(x.fields(layout)), actions: names(x.actions(layout)) }
    this.programs.set(key, info)
    return info
  }
  describe(row, previous) {
    const x = this.x, q = x.request(row)
    const state = x.registers(row) ? read(x, x.registers(row)) : null
    const active = hex(read(x, x.active(row)))
    const width = this.catalog.get(active)?.initial.length
    return {
      position: Number(x.position(row)), head: hex(read(x, x.head(row))),
      active, judged: previous ? hex(read(x, x.active(previous))) : null,
      state: state && words(state.subarray(0, width)), reply: x.value(row),
      proposal: state?.length === width + 32 ? hex(state.subarray(width)) : null,
      basedOn: q && x.basis(q) ? hex(read(x, x.basis(q))) : null,
      who: q && (x.ordinal(q) < 0n ? x.booth_label(x.sender(q)) : hex(read(x, x.sender(q)))),
      key: q && x.identity(q),
      cause: q && x.cause(q) ? hex(read(x, x.cause(q))) : null, ordinal: q && x.ordinal(q)
    }
  }
  // The adapter closes over the selected model and role. It receives
  // only the current state, request and facts, with no handle to the book.
  rule(current, role) {
    return (state, request, observed) => {
      const x = this.x, a = instantiate(current.adapter), copy = b => b ? put(a, read(x, b)) : 0n
      const q = a.envelope(copy(x.sender(request)), x.identity(request), copy(x.payload(request)),
        x.ordinal(request), copy(x.address(request)), copy(x.cause(request)), copy(x.basis(request)))
      const call = a.prepare(a.chain_layout(put(a, current.layout)), role, copy(state), q, copy(observed))
      if (!call) return { code: REFUSED, reason: 1 }
      const args = a.arguments(call)
      const values = Array.from({ length: Number(a.vec_len(args)) }, (_, i) => a.vec_get(args, BigInt(i)))
      const registers = read(a, a.input_registers(call))
      if (!same(registers, read(x, state).subarray(0, current.fields.length * 8)))
        throw Error('Adapter changed input registers')
      const post = execute(current.scalar, registers, a.operation(call), values)
      if (!post) return { code: REFUSED, reason: 2 }
      const d = a.finish(call, put(a, post.state), post.reply)
      const result = readDecision(a, d, read)
      if (result.code === OK && !same(post.state, result.state.subarray(0, post.state.length)))
        throw Error('Adapter changed output registers')
      return result
    }
  }
  convert(current, next, state) {
    const k = this.requests.use()
    const layout = r => k.chain_layout(put(k, r.layout))
    const carried = k.chain_preserve(put(k, state), layout(current), layout(next))
    return carried && read(k, carried)
  }
  // Refusals live on scratch heaps. Only a successful turn is bound
  // to the exact parent and copied into the owner's heap.
  decide({ prev, request, observed }) {
    const x = this.x, current = this.get(read(x, x.active(prev)))
    if (!current) return { code: UNSUPPORTED }
    const role = x.bytes_eq(x.actor(prev), this.address(OFFICE)) ? OFFICE : DOOR
    if (!x.bytes_eq(observed, this.address(role === OFFICE ? DOOR : OFFICE)))
      return { code: INVALID }
    const answer = this.rule(current, role)(x.registers(prev), request, observed)
    if (answer.code !== OK) return answer
    let { state, next: target } = answer, report
    if (target) {
      if (!this.manifest.changes.some(d => same(d.id, target))) return { code: REFUSED, reason: 4 }
      const next = this.get(target)
      if (!next) return { code: UNSUPPORTED }
      state = this.convert(current, next, state)
      if (!state) return { code: REFUSED, reason: 4 }
      if (!this.trustedArchive) {
        report = next.check(state)
        if (!report.ok) return { code: REFUSED, reason: 4, report }
      }
    }
    const turn = x.chain_turn(prev, request, observed)
    const effect = bindAcceptance(x, turn, { ...answer, state }, put)
    return { code: OK, effect, report }
  }
  submit(book, input) {
    const x = this.x, request = this.stage(input)
    const found = x.chain_probe(book, request, this.key, this.probe)
    if (x.code(found) !== 2n) return { code: Number(x.code(found)), row: x.receipt(found) }
    if (this.trustedArchive) return { code: UNSUPPORTED }
    const prev = x.receipt(found)
    const observed = this.address(x.bytes_eq(x.actor(prev), this.address(OFFICE)) ? DOOR : OFFICE)
    const result = this.decide({ prev, request, observed })
    if (result.code !== OK) return result
    const out = x.chain_commit(book, result.effect)
    return { code: Number(x.code(out)), row: x.receipt(out), report: result.report }
  }
  snapshot(book, through = Number(this.x.position(this.x.tip(book)))) {
    const x = this.x, row = x.at_position(book, BigInt(through))
    const frames = Array.from({ length: through + 1 }, (_, i) => read(x, x.frame(x.at_position(book, BigInt(i)))))
    const state = x.registers(row)
    return { frames, through, expected: read(x, x.head(row)), checkpoint: state ? read(x, state) : undefined }
  }
  // First check the entire requested prefix against an independent receipt.
  // Only then load a historical rule. No sends are published by either pass.
  replay(actor, { frames, through, expected, checkpoint }, verify = true) {
    const x = this.x, copy = this.open(actor)
    const input = list(x, frames.map(f => put(x, f)))
    const r = x.chain_restore(copy, input, BigInt(through), put(x, expected),
      !verify && checkpoint ? put(x, checkpoint) : 0n)
    if (x.code(r) !== 1n || !verify)
      return { code: Number(x.code(r)), book: copy, at: Number(x.position(x.receipt(r))) }
    const book = this.open(actor)
    for (let i = 1; i <= through; i++) {
      const row = x.at_position(copy, BigInt(i))
      if (!x.bytes_eq(x.active(x.tip(book)), x.active(row)) && !this.get(read(x, x.active(row))))
        return { code: UNSUPPORTED, at: i - 1 }
      const d = this.decide({ prev: x.tip(book), request: x.request(row), observed: x.observation(row) })
      if (d.code === UNSUPPORTED) return { code: UNSUPPORTED, at: i - 1 }
      if (d.code !== OK || x.code(x.chain_verify(book, row, d.effect)) !== 1n)
        return { code: MISMATCH, at: i - 1 }
    }
    return { code: OK, book, at: through }
  }
}
