import { readDecision, bindAcceptance } from '../outcome.mjs'
// A small, synchronous host for trusted local releases. All history values
// outside Wasm are immutable strings. No evaluator receives an owner handle.
export const hex = data => data.toHex ? data.toHex() : Array.from(data, n => n.toString(16).padStart(2, '0')).join('')
export const bytes = s => {
  if (typeof s !== 'string' || !/^(?:[a-f0-9]{2})*$/.test(s)) throw Error('Bad bytes')
  if (Uint8Array.fromHex) return Uint8Array.fromHex(s)
  return Uint8Array.from(s.match(/../g) || [], h => parseInt(h, 16))
}
const requireThat = (ok, why = 'CHAIN_MISMATCH') => { if (!ok) throw Error(why) }
const image = code => {
  const module = new WebAssembly.Module(code)
  requireThat(!WebAssembly.Module.imports(module).length, 'Open dependency')
  return module
}
const start = module => new WebAssembly.Instance(module).exports
export function put(x, data) {
  const a = typeof data === 'string' ? bytes(data) : data
  const n = BigInt(a.length), b = x.bytes_new(n), p = x.alloc(n || 1n)
  new Uint8Array(x.memory.buffer, Number(p), a.length).set(a)
  x.bytes_push(b, p, n)
  return b
}
function get(x, b) {
  requireThat(b, 'Missing value')
  return hex(new Uint8Array(x.memory.buffer, Number(x.bytes_ptr(b)), Number(x.bytes_len(b))))
}
const digest = (x, data) => get(x, x.chain_hash(put(x, data)))
const freeze = Object.freeze
export const last = view => view.at(-1)
export const pin = view => freeze({ origin: view[0].head, through: view.length - 1, head: last(view).head })
export const record = view => ({ initial: view[0].rule, frames: view.map(row => row.frame) })
export const limit = rule => parseInt(rule.slice(8, 10), 16)
export const program = rule => rule.slice(10)
export function bind(id, n) {
  requireThat(Number.isInteger(n) && n >= 1 && n <= 100 && bytes(id).length === 32, 'Bad definition')
  return '4c4e4431' + hex([n]) + id
}
export const reserve = day => action(1, day)
export const release = day => action(2, day)
export const reclaim = day => action(4, day)
export const change = rule => '03' + rule
function action(tag, day) {
  requireThat(Number.isInteger(day) && day >= 1 && day <= 100, 'Bad day')
  return hex([tag, day])
}
// Bind a fresh intent explicitly. A retry reuses this entire value.
export const ask = (view, who, key, act) => freeze({ who, key: BigInt(key), body: act, basedOn: last(view).head })

const noSends = freeze([])
function readRow(x, row, rule, act, choice) {
  const q = x.original(row)
  requireThat(digest(x, rule) === get(x, x.definition_id(row)))
  return freeze({
    sends: choice?.sends ?? noSends, adopted: choice?.adopted ?? false,
    rule, head: get(x, x.receipt(row)), frame: get(x, x.saved(row)),
    holds: get(x, x.checkpoint(row)), stateId: get(x, x.state_id(row)),
    who: q && get(x, x.caller(q)), key: q && x.nonce(q), reply: x.reply(row),
    basedOn: q && x.basis(q) ? get(x, x.basis(q)) : null,
    act: q && act, facts: q && get(x, x.witnessed(row))
  })
}

// The resolver takes a recorded digest, never a name in today's catalog.
export function environment(owner, resolve) {
  const wire = image(owner)
  const hash = data => digest(start(wire), data)
  const cache = new Map()
  function evaluator(rule) {
    const id = program(rule)
    if (!cache.has(id)) {
      const code = resolve(id)?.slice()
      requireThat(code, 'CHAIN_UNSUPPORTED ' + id)
      requireThat(hash(code) === id)
      cache.set(id, image(code))
    }
    // Share compiled code only. A preview, an adoption probe and a real
    // request each get fresh memory and globals, even for a legacy rule.
    return start(cache.get(id))
  }

  function open(seed, rule) {
    const x = start(wire), book = x.begin_book(put(x, seed), put(x, rule), put(x, ''))
    requireThat(book)
    const a = evaluator(rule)
    requireThat(a.definition_ok(put(a, rule)) && a.holds_ok(put(a, '')), 'Invalid initial state')
    return freeze([readRow(x, x.tip(book), rule)])
  }

  function explain(a, decision) {
    requireThat(decision, 'Broken rule')
    const question = Number(a.missing(decision)), reason = Number(a.refused(decision))
    if (question) return { status: 'unavailable', question }
    if (reason) return { status: 'refused', reason }
    return { status: 'allowed' }
  }

  // Use the same projection as the native visibility study. The page
  // simulates this disclosure locally and still holds the full calendar.
  function personalCalendar(holds, member, day) {
    const x = start(wire)
    return get(x, x.personal_calendar(put(x, holds), BigInt(member), BigInt(day)))
  }

  // A member with partial answers can ask the very same rule. This call
  // receives no frames, hidden state, or authority to publish a decision.
  function consult(rule, who, facts, act, { free, yours, mine, total }) {
    const a = evaluator(rule)
    const answers = a.answers(...[free, yours, mine, total].map(n => BigInt(n ?? -1)))
    return explain(a, a.consult(a.policy(BigInt(limit(rule))), answers,
      put(a, who), put(a, facts), put(a, act)))
  }

  // Old programs either requested no tests or checked their immediate
  // successor once. The program at the parent selects that contract.
  function* examplesFor(rule, calendar) {
    // Generate both lists from the same starting conditions. Neither
    // the preceding judgment nor a probe gets to prime the generator.
    const a = evaluator(rule), holds = put(a, calendar)
    const example = a.standing_example ?? a.obligation
    if (!example) return
    for (let i = 0n; ; i++) {
      const test = example(holds, i)
      if (!test) return
      const act = get(a, a.example_act(test))
      yield { who: get(a, a.example_key(test)), act, facts: get(a, a.example_facts(test)),
        expected: get(a, a.example_after(test)) }
    }
  }

  // Four hex strings. A successor may add or reorder examples.
  const identity = e => [e.who, e.act, e.facts, e.expected].join('/')

  function judge(a, rule, holds, { who, facts, act, key = 1n, basedOn }) {
    const h = put(a, holds), n = BigInt(limit(rule))
    requireThat(a.definition_ok(put(a, rule)) && a.holds_ok(h), 'Invalid starting point')
    if (a.lending_step) {
      const q = a.chain_request_at(put(a, who), key, put(a, act), basedOn ? put(a, basedOn) : 0n)
      const d = readDecision(a, a.lending_step(n, h, q, put(a, facts)), get)
      if (d.code === -8) return { status: 'unavailable', question: d.question }
      if (d.code === 0) return { status: 'refused', reason: d.reason }
      requireThat(a.holds_ok(put(a, d.state)), 'Broken rule')
      // The rule decodes its own proposal. Only the pinned digest crosses
      // into the book, so a substitution cannot be recorded as approved.
      const target = d.next && get(a, a.lending_definition(put(a, act)))
      if (d.next) requireThat(target && d.next === hash(target), 'Broken change')
      return { status: 'allowed', after: d.state, reply: d.reply, sends: d.sends, target }
    }
    // Historical releases exported a plan and a separate application
    // function. Never let the first call edit the input of the second.
    const d = a.checked_judge
      ? a.checked_judge(n, h, put(a, who), put(a, facts), put(a, act))
      : a.judge(a.policy(n), h, put(a, who), put(a, facts), put(a, act))
    const advice = explain(a, d)
    if (advice.status !== 'allowed') return advice
    const materialized = a.apply(d, put(a, holds)), target = a.changed_to(d)
    requireThat(materialized && a.holds_ok(materialized), 'Broken rule')
    // Preserve the original release's request format on replay.
    requireThat(Boolean(target) === act.startsWith('03'), 'Broken rule')
    if (target) requireThat(act === change(get(a, target)), 'Broken change')
    return { status: 'allowed', after: get(a, materialized), reply: a.answer(d),
      sends: noSends, target: target ? get(a, target) : null }
  }

  // Approval, conversion (this calendar keeps its representation), and
  // checking inherited promises are distinct. None needs the book.
  function step({ rule, holds }, input) {
    const a = evaluator(rule), choice = judge(a, rule, holds, input)
    if (choice.status !== 'allowed') return choice
    const { after, target, reply, sends } = choice, next = target ?? rule
    let examples = 0
    if (target) {
      requireThat(after === holds, 'Broken change')
      const b = evaluator(next)
      requireThat(b.definition_ok(put(b, next)) && b.holds_ok(put(b, after)), 'Invalid inherited state')
      const required = [...examplesFor(rule, holds)]
      for (const { expected, ...probe } of required) {
        // A probe must satisfy the promise directly. It cannot authorize
        // a second change or trigger a recursive handover.
        const r = judge(evaluator(next), next, after, probe)
        // The current promise requires success with precisely these
        // facts. A request for the withheld clock fails that promise.
        if (r.status === 'unavailable' && !a.standing_example) return r
        if (r.status !== 'allowed' || r.target || r.after !== expected)
          return { status: 'refused', reason: 10, counterexample: probe }
      }
      if (a.standing_example && required.length) {
        const kept = new Set(b.standing_example ? Array.from(examplesFor(next, after), identity) : [])
        const lost = required.find(e => !kept.has(identity(e)))
        if (lost) return { status: 'refused', reason: 11, counterexample: lost }
      }
      examples = required.length
    }
    return { status: 'accepted', state: freeze({ rule: next, holds: after }),
      reply, sends, adopted: Boolean(target), examples }
  }

  // Never manufacture a receipt or a request identity for a hypothetical future.
  function explore(view, request, facts) {
    const point = last(view)
    if (request.basedOn !== point.head) return { status: 'stale' }
    return step(point, { ...request, facts, act: request.body })
  }

  function advance(x, book, view, q, observe, recorded = 0n) {
    const lookup = x.chain_lookup(book, q)
    if (x.status(lookup) !== 2n) {
      requireThat(!recorded)
      if (x.status(lookup) === -1n)
        return { status: 'repeat', row: view[Number(x.number(x.entry(lookup)))], view }
      if (x.status(lookup) === -3n) return { status: 'stale', view }
      return { status: x.status(lookup) === -2n ? 'conflict' : 'invalid', view }
    }
    requireThat(x.direct(q))
    const parent = x.tip(book), rule = last(view).rule
    requireThat(digest(x, rule) === get(x, x.definition_id(parent)))
    const who = get(x, x.caller(q)), body = get(x, x.body(q))
    // Earlier Lending frames embedded the basis in the action. Only a
    // recorded request may use that codec. Old retries already matched above.
    if (!x.basis(q) && !recorded) return { status: 'invalid', view }
    if (!x.basis(q)) requireThat(body.startsWith(last(view).head))
    const act = x.basis(q) ? body : body.slice(64)
    const facts = recorded ? get(x, x.witnessed(recorded)) : observe(who)
    if (x.tip(book) !== parent) return { status: 'stale', view }
    const basedOn = x.basis(q) ? get(x, x.basis(q)) : null
    const choice = step({ rule, holds: get(x, x.checkpoint(parent)) },
      { who, act, facts, key: x.nonce(q), basedOn })
    if (x.tip(book) !== parent) return { status: 'stale', view }
    if (choice.status !== 'accepted') {
      requireThat(!recorded)
      return { ...choice, view }
    }
    const next = choice.state.rule
    const turn = x.chain_turn(parent, q, put(x, facts))
    const effect = bindAcceptance(x, turn, { state: choice.state.holds, reply: choice.reply,
      sends: choice.sends, next: choice.adopted ? digest(x, next) : null }, put)
    const result = recorded ? x.chain_verify(book, recorded, effect) : x.chain_commit(book, effect)
    requireThat(x.status(result) === 1n)
    const row = readRow(x, x.tip(book), next, act, choice)
    return { status: 'accepted', row, view: freeze([...view, row]) }
  }

  // Rehydrate a previously verified checkpoint. Ordinary decisions
  // and simulations use the tip alone. Retry lookup needs no evaluator.
  function restore(view) {
    const x = start(wire), root = view[0], tip = last(view)
    const book = x.reopen(put(x, root.frame), put(x, root.rule), put(x, ''))
    requireThat(book)
    const frames = x.vec_new(BigInt(view.length))
    for (const row of view) x.vec_push(frames, put(x, row.frame))
    const restored = x.chain_restore(book, frames, BigInt(view.length - 1), put(x, tip.head), put(x, tip.holds))
    requireThat(x.status(restored) === 1n)
    return { x, book }
  }

  function library(initial, observe) {
    let view = initial, session = restore(view), calls = 0, active = 0
    return {
      read: () => view,
      submit(request) {
        // An observer or resolver can submit synchronously. Keep a single
        // owner until all nested calls return, including an exact retry.
        if (!active && calls >= 2048) {
          session = restore(view)
          calls = 0
        }
        calls++
        active++
        try {
          const { x, book } = session, base = view
          const q = x.chain_request_at(put(x, request.who), request.key, put(x, request.body),
            request.basedOn == null ? 0n : put(x, request.basedOn))
          const result = advance(x, book, base, q, observe)
          if (base !== view) return { status: 'stale', view }
          if (result.status === 'accepted') view = result.view
          return result
        } finally { active-- }
      }
    }
  }

  function replay(data, receipt) {
    requireThat(data.frames.length === receipt.through + 1)
    const x = start(wire), first = data.frames[0]
    const book = x.reopen(put(x, first), put(x, data.initial), put(x, ''))
    requireThat(book)
    let view = freeze([readRow(x, x.tip(book), data.initial)])
    requireThat(view[0].head === receipt.origin)
    for (const frame of data.frames.slice(1)) {
      const row = x.chain_fold(x.tip(book), put(x, frame))
      requireThat(row)
      view = advance(x, book, view, x.original(row), null, row).view
    }
    requireThat(last(view).head === receipt.head)
    return view
  }
  // Each independent search gets an empty queue, separate from the book.
  step.walk = () => start(wire)
  return { hash, open, consult, personalCalendar, step, explore, library, replay }
}
