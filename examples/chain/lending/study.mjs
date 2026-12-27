import { put, bytes, reserve, release, reclaim, limit } from './environment.mjs'

// Only for a fixed clock, roster and set of choices. A scenario with a
// changing world must include that world in its own key.
export const fixedWorldKey = s => s.rule + s.holds

function requireKey(key) {
  if (typeof key !== 'function') throw Error('Supply a search key for this scenario')
}

// The queue, deduplication, budgets, verdicts and paths live in Ultra.
// This adapter supplies JS callbacks and retains their values by index.
export function check({ from, step, moves, always, transition, can,
  key, depth = Infinity, budget = 50000, walk = step?.walk }) {
  requireKey(key)
  if (can && (always || transition)) throw Error('Check each quantifier separately')
  const claims = [can, always, transition].filter(f => f != null)
  if (!claims.length || ![step, moves, walk, ...claims].every(f => typeof f === 'function'))
    throw Error('Missing search function')
  if (!Number.isSafeInteger(budget) || budget < 0 ||
      (depth !== Infinity && (!Number.isSafeInteger(depth) || depth < 0))) throw Error('Bad search limit')
  const x = walk(), s = x.study_open(can ? 1n : 0n, BigInt(budget), depth === Infinity ? -1n : BigInt(depth))
  const points = [null], seen = new Set(), encode = new TextEncoder()
  let unsupported
  function offer(state, move, ok) {
    const id = key(state), handle = BigInt(points.length)
    if (typeof id !== 'string') throw Error('Expected a string search key')
    // Encode the complete JS string, including isolated UTF-16 surrogates.
    const k = put(x, encode.encode(JSON.stringify(id)))
    if (x.study_offer(s, k, handle, handle, ok ? 1n : 0n)) {
      seen.add(id)
      points.push({ state, move })
      if (can || always) x.study_test(s, (can ?? always)(state) ? 1n : 0n)
    } else if (!ok) points.push({ state, move })
  }
  offer(from, undefined, true)
  for (let at; (at = x.study_take(s));) {
    const { state } = points[at]
    for (const move of moves(state)) {
      if (!x.study_attempt(s)) break
      let r
      try { r = step(state, move) }
      catch (error) {
        if (!error.message.startsWith('CHAIN_UNSUPPORTED')) throw error
        unsupported ??= error.message
        x.study_gap(s, 8n, 0n)
        continue
      }
      if (r.status === 'unavailable') { x.study_gap(s, 7n, BigInt(r.question)); continue }
      if (r.status === 'refused') continue
      if (r.status !== 'accepted') throw Error('Unexpected transition')
      offer(r.state, move, !transition || transition(state, move, r.state, r))
      if (x.why(s)) break
    }
  }
  const verdict = ['unsettled', 'broken', 'holds'][Number(x.verdict(s)) + 1]
  const why = [null, 'exhausted', 'witness', 'state', 'step', 'budget', 'depth',
    'missing fact ' + x.question(s), unsupported, 'invalid'][x.why(s)]
  const v = x.path(s)
  const path = Array.from({ length: Number(x.vec_len(v)) }, (_, i) => points[x.vec_get(v, BigInt(i))].move)
  return { verdict, why, path, states: Number(x.state_count(s)), attempts: Number(x.attempts(s)),
    accepted: Number(x.accepted_count(s)), seen }
}

export function reservations(point) {
  const data = bytes(point.holds), pairs = []
  for (let i = 0; i < data.length; i += 2) pairs.push({ day: data[i], member: data[i + 1] })
  return pairs
}

// A new question can be asked of an old program without renaming it.
// Use the successor's scope, threshold and date for BOTH counts.
export function lendingClaims(isShared) {
  function counts(point, shared, today) {
    const result = new Map()
    for (const { day, member } of reservations(point)) {
      if (day < today) continue
      const id = shared ? 0 : member
      result.set(id, (result.get(id) || 0) + 1)
    }
    return result
  }
  function oneHolderPerDay(state) {
    const entries = reservations(state)
    return new Set(entries.map(h => h.day)).size === entries.length
  }
  function preservesPromises(a, move, b, outcome) {
    if (outcome.adopted) return a.holds === b.holds
    const today = bytes(move.facts)[34], shared = isShared(b.rule)
    const before = counts(a, shared, today)
    for (const [id, n] of counts(b, shared, today))
      if (n > Math.max(limit(b.rule), before.get(id) || 0)) return false
    return true
  }
  return { always: oneHolderPerDay, transition: preservesPromises }
}

// This verdict covers exactly this finite path. Only accepted turns
// change the point, even when a simulation includes unsuccessful tries.
export function along(from, trace, { always, transition, can }) {
  if (can) throw Error('Possibility needs a scenario at each starting point')
  let state = from, turns = 0
  if (always && !always(state)) return { verdict: 'broken', at: turns }
  for (const { move, outcome } of trace) {
    if (outcome.status === 'unavailable') return { verdict: 'unsettled', at: turns }
    if (outcome.status === 'refused') continue
    if (outcome.status !== 'accepted') throw Error('Unexpected transition')
    turns++
    const next = outcome.state
    if ((transition && !transition(state, move, next, outcome)) || (always && !always(next)))
      return { verdict: 'broken', at: turns }
    state = next
  }
  return { verdict: 'holds', through: turns }
}

export function over(view, claims) {
  const trace = view.slice(1).map(row => ({ move: row, outcome: { status: 'accepted',
    state: row, reply: row.reply, adopted: row.adopted, sends: row.sends } }))
  return along(view[0], trace, claims)
}

// Each historical question starts afresh, at its own original parent.
export function comparePast(step, view, candidate) {
  const results = []
  for (let i = 1; i < view.length; i++) {
    const row = view[i]
    if (row.adopted) continue
    const outcome = step({ rule: candidate, holds: view[i - 1].holds }, row)
    results.push({ at: i, outcome })
  }
  return results
}

// Different paths may free different days. Keep the evidence for each.
function freeDay(day, options) {
  const can = state => !reservations(state).some(h => h.day === day)
  const { verdict, path, why, states, attempts, accepted } = check({ ...options, can })
  return { day, verdict, path, why, states, attempts, accepted }
}

export function exits(options) {
  requireKey(options.key)
  const days = reservations(options.from).map(h => freeDay(h.day, options))
  const verdict = days.some(d => d.verdict === 'broken') ? 'broken'
    : days.some(d => d.verdict === 'unsettled') ? 'unsettled' : 'holds'
  return { verdict, days }
}

// Ask once per (entry, held day). A scenario supplies choices and facts
// afresh. The recorded calendar and rule start each independent search.
export function exitsOver(view, scenario) {
  return view.flatMap((point, at) => reservations(point).map(hold => ({
    at, member: hold.member,
    ...freeDay(hold.day, { ...scenario(point, hold, at), from: point })
  })))
}

// A script chooses its next input in response to the answer it just got.
// The script may change its mind on refusal. The book does not advance.
export function simulate(step, point, script) {
  let state = point
  const trace = []
  function attempt(move) {
    const outcome = step(state, move)
    trace.push({ before: state, move, outcome })
    if (outcome.status === 'accepted') state = outcome.state
    return outcome
  }
  script(attempt, () => state)
  return { state, trace }
}

// One possible human response to a limit. The library never chooses it.
export function friday(f, point, trade = true) {
  return simulate(f.env.step, point, (attempt, read) => {
    const ask = (who, act) => attempt({ who, act, facts: f.observe(who) })
    const mine = () => reservations(read()).filter(h => h.member === 1 && h.day !== 5)
    let result = ask(f.una, reserve(5))
    while (trade && result.status === 'refused' && result.reason === 1 && mine().length) {
      if (ask(f.una, release(mine()[0].day)).status !== 'accepted') break
      result = ask(f.una, reserve(5))
    }
    ask(f.vic, reserve(1))
  })
}

// Hold the clock and membership fixed. All moves are releases or
// witnessed reclamations. Nobody may rejoin or install a different rule.
export function afterDeparture(f, from, departed = 1, confirmed = true) {
  const roster = [f.una, f.vic, f.rita].filter((_, i) => i + 1 !== departed)
  const moves = state => reservations(state).flatMap(({ day }) =>
    roster.flatMap(who => [release(day), reclaim(day)].map(act => ({
      who, act, facts: f.observe(who, 1, confirmed ? departed : undefined)
    }))))
  return exits({ step: f.env.step, from, moves, key: fixedWorldKey })
}
