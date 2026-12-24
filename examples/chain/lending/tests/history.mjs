// Run the RFD0038 questions on a reproducible history. Optionally read
// the earlier archived bytes, receipt and separate journal of denials.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ask, bind, bytes, change, hex, last, pin, reclaim, record, release, reserve } from '../environment.mjs'
import { comparePast, exitsOver, fixedWorldKey, reservations } from '../study.mjs'
import { workshop } from '../workshop.mjs'

const [, , build, ...args] = process.argv
const allDays = args.includes('--all-days')
const archive = args.find(arg => arg !== '--all-days')
const load = (name, dir = build) => readFileSync(dir + '/' + name + '.wasm')
const f = workshop(load('owner'), load('member'), load('shared'))
const { env } = f
function install(old, fixture) {
  const code = archive ? load(old, archive) : load(fixture)
  const id = env.hash(code)
  f.archive.set(id, code)
  return id
}
const member = install('member', 'holder_only'), shared = install('shared', 'pooled_old')
const observation = (p, day) => p.who + hex([p.member, p.steward, day])

function generate() {
  const name = text => env.hash(new TextEncoder().encode(text))
  const P = ['Una', 'Vic', 'Rita', 'Sam', 'Ida', 'Leo'].map((n, i) =>
    ({ who: name(n), member: i + 1, steward: Number(n === 'Rita') }))
  // Preserve the original workload's JS arithmetic and order of draws.
  let seed = 5, today = 1
  function draw(n) {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff
    return (seed >> 8) % n
  }
  const desk = env.library(env.open(name('drill'), bind(member, 4)),
    who => observation(P.find(p => p.who === who), today))
  const declined = []
  for (let i = 1; i <= 1194; i++) {
    if (i % 6 === 0 && today < 60) today++
    const p = P[draw(P.length)], view = desk.read(), state = last(view)
    const mine = reservations(state).filter(h => h.member === p.member)
    let act = mine.length && draw(2) ? release(mine[draw(mine.length)].day)
      : reserve(Math.min(100, today + draw(40)))
    if (p.steward && draw(25) === 0) act = change(bind(draw(2) ? member : shared, 3 + draw(6)))
    const result = desk.submit(ask(view, p.who, 1000 + i, act))
    if (result.status === 'refused')
      declined.push({ state, input: { who: p.who, facts: observation(p, today), act } })
    else assert.equal(result.status, 'accepted')
  }
  return { receipt: pin(desk.read()), journal: record(desk.read()), P, declined }
}

const { receipt, journal, P, declined } = archive
  ? JSON.parse(readFileSync(archive + '/session.json')) : generate()
const view = f.reader().replay(journal, receipt)
assert.equal(view.length - 1, 300)
const draft = bind(f.individual, 2)
const past = comparePast(env.step, view, draft)
const denied = past.filter(r => r.outcome.status === 'refused').length
const allowed = declined.filter(({ state, input }) => {
  assert(!input.act.startsWith('03'))
  assert.equal(env.step(state, input).status, 'refused')
  return env.step({ ...state, rule: draft }, input).status === 'accepted'
}).length
assert.deepEqual([past.length, denied, declined.length, allowed], [296, 33, 894, 516])
console.log('300 verified entries including 4 changes. The draft refuses 33 of 296 and allows 516 of 894 denials.')

// Each search starts immediately AFTER a decision. Keep its date and
// the assumed roster fixed. A direct test allows only one request.
function scenario(leaves, anyDay = false) {
  return (point, hold) => {
    const today = bytes(point.facts)[34]
    const here = P.filter(p => !leaves || p.member !== hold.member)
    const onDay = ({ day }) => here.flatMap(p => {
      const facts = observation(p, today)
      const options = [{ who: p.who, facts, act: release(day) }]
      if (leaves) options.push({ who: p.who, facts: facts + hex([hold.member]), act: reclaim(day) })
      return options
    })
    const moves = anyDay ? s => reservations(s).flatMap(onDay) : s => s === point ? onDay(hold) : []
    return { step: env.step, moves, key: fixedWorldKey, budget: 500000 }
  }
}

for (const leaves of [false, true]) {
  const results = exitsOver(view, scenario(leaves))
  assert.equal(results.length, 2024)
  assert.deepEqual([results[0].at, results[0].day], [1, 19])
  assert(results.every(r => r.verdict === (leaves ? 'broken' : 'holds')))
  assert(results.every(r => r.accepted === (leaves ? 0 : 1)))
  const attempts = results.reduce((sum, r) => sum + r.attempts, 0)
  console.log(leaves ? 'Holder leaves' : 'Everyone stays', results.length, 'entry/day pairs,',
    attempts, 'attempts,', results.filter(r => r.verdict === 'holds').length, 'direct exits')
}

// Optional, much slower cross-check. Permit clearing any other day first.
// Count cases where an exhaustive answer took more than the usual budget.
if (allDays) {
  const results = exitsOver(view, scenario(true, true))
  const hard = results.filter(r => r.attempts > 50000)
  assert.equal(results.length, 2024)
  assert(results.every(r => r.verdict === 'broken' && r.why === 'exhausted'))
  assert.equal(hard.length, 35)
  console.log('Holder leaves, any order of releases and reclaims.',
    results.length, 'exhausted,', hard.length, 'above 50000 attempts.',
    'Maximum', Math.max(...results.map(r => r.attempts)),
    'total', results.reduce((sum, r) => sum + r.attempts, 0))
}
