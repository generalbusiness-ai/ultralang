import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { ask, bind, bytes, change, environment, hex, last, pin, record, release, reserve, reclaim, program, limit } from './environment.mjs'
import { check, fixedWorldKey, exitsOver, comparePast, afterDeparture, exits, friday, reservations, over, along, lendingClaims } from './study.mjs'
import { workshop } from './workshop.mjs'

const load = name => readFileSync(process.argv[2] + '/' + name + '.wasm')
const owner = load('owner'), member = load('member'), shared = load('shared')
const fixture = () => workshop(owner, member, shared)
const send = (desk, who, act) => desk.submit(ask(desk.read(), who, 100 + desk.read().length, act))
function verify(f, view) {
  assert.deepEqual(f.reader().replay(record(view), pin(view)), view)
}

test('try two futures, including a program change, without publishing either', () => {
  const f = fixture(), desk = f.begin(), before = desk.read()
  const trial = (point, who, act) => f.env.step(point, { who, act, facts: f.observe(who) })
  const mine = trial(last(before), f.rita, change(bind(f.individual, 2)))
  const club = trial(last(before), f.rita, change(bind(f.pooled, 2)))
  assert.equal(mine.status, 'accepted')
  assert.equal(club.status, 'accepted')
  assert.equal(mine.state.holds, last(before).holds)
  assert.equal(club.state.holds, last(before).holds)
  assert.notEqual(club.state.rule, mine.state.rule)
  assert.equal(trial(last(before), f.una, reserve(5)).status, 'accepted')
  assert.equal(trial(mine.state, f.una, reserve(5)).reason, 1)
  assert.equal(trial(mine.state, f.vic, reserve(5)).status, 'accepted')
  assert.equal(trial(club.state, f.vic, reserve(5)).reason, 1)
  assert.equal(desk.read(), before)
  const adopted = desk.submit(ask(before, f.rita, 18, change(mine.state.rule)))
  assert.equal(adopted.row.rule, mine.state.rule)
  assert.equal(adopted.row.holds, mine.state.holds)
  assert.equal(adopted.row.reply, 0n)
  verify(f, desk.read())
})

test('the current program judges the change and the next program inherits every hold', () => {
  const f = fixture(), desk = f.begin(), cut = change(bind(f.individual, 2))
  const before = desk.read()
  assert.equal(send(desk, f.vic, cut).reason, 5)
  assert.equal(desk.read(), before)
  assert.equal(send(desk, f.rita, cut).status, 'accepted')
  assert.equal(last(desk.read()).holds, '010102010401')
  assert.equal(send(desk, f.vic, release(1)).reason, 4)
  assert.equal(send(desk, f.laptop, release(1)).status, 'accepted')
  assert.equal(send(desk, f.una, reserve(5)).reason, 1)
  assert.equal(send(desk, f.una, release(2)).status, 'accepted')
  assert.equal(send(desk, f.una, reserve(5)).status, 'accepted')
  assert.equal(last(desk.read()).holds, '04010501')
  verify(f, desk.read())
})

test('membership and time belong to the witnessed turn', () => {
  const f = fixture(), v = f.begin().read()
  const lie = f.env.explore(v, ask(v, f.vic, 20, release(1)), f.observe(f.una))
  assert.equal(lie.reason, 6)
  const pretend = f.env.explore(v, ask(v, f.vic, 20, release(1) + '01'), f.observe(f.vic))
  assert.equal(pretend.reason, 7)
  let today = 6
  const desk = f.env.library(v, who => f.observe(who, today))
  assert.equal(send(desk, f.una, reserve(5)).reason, 8)
  assert.equal(send(desk, f.una, reserve(7)).status, 'accepted')
  today = 8
  verify(f, desk.read())
})

test('lost reply beats stale basis, a changed observation and even a missing program', () => {
  const f = fixture(), desk = f.begin()
  const act = ask(desk.read(), f.rita, 11, change(bind(f.pooled, 3)))
  const first = desk.submit(act)
  send(desk, f.rita, change(bind(f.individual, 2)))
  const detached = environment(owner, () => assert.fail('unexpected lookup'))
  const asleep = detached.library(desk.read(), () => assert.fail('unexpected observation'))
  const repeat = asleep.submit(act)
  assert.equal(repeat.status, 'repeat')
  assert.equal(repeat.row, first.row)
  assert.equal(asleep.submit({ ...act, body: act.body + '00' }).status, 'conflict')
  assert.equal(asleep.submit({ ...act, basedOn: last(desk.read()).head }).status, 'conflict')
  assert.equal(asleep.submit({ ...act, basedOn: null }).status, 'conflict')
  assert.equal(asleep.submit({ ...act, basedOn: null, key: 13n }).status, 'invalid')
  assert.equal(asleep.submit({ ...act, basedOn: '00', key: 13n }).status, 'invalid')
  assert.equal(first.row.frame.slice(0, 8), '55434834')
  assert.equal(first.row.act, act.body)
  assert.equal(asleep.submit({ ...act, key: 12n }).status, 'stale')
  assert.equal(asleep.read(), desk.read())
})

test('a nested retry at the allocation boundary cannot split the live owner', () => {
  const f = fixture(), start = f.begin().read()
  const old = ask(start.slice(0, 1), f.una, 1, reserve(1))
  const fresh = ask(start, f.vic, 900, reserve(5))
  // Hit both sides of the owner refresh. A retry during observation
  // must leave the outer acceptance in the same book the next call sees.
  for (const count of [2046, 2047]) {
    let observations = 0
    const desk = f.env.library(start, who => {
      observations++
      assert.equal(desk.submit(old).status, 'repeat')
      return f.observe(who)
    })
    for (let i = 0; i < count; i++) assert.equal(desk.submit(old).status, 'repeat')
    const first = desk.submit(fresh)
    assert.equal(first.status, 'accepted')
    const again = desk.submit(fresh)
    assert.equal(again.status, 'repeat')
    assert.equal(again.row, first.row)
    assert.equal(observations, 1)
    assert.equal(desk.read().length, start.length + 1)
    verify(f, desk.read())
  }
})

test('a competing booking during observation wins only once', () => {
  const f = fixture(), start = f.begin().read()
  const winner = ask(start, f.una, 909, reserve(5))
  const desk = f.env.library(start, who => {
    if (who === f.vic) assert.equal(desk.submit(winner).status, 'accepted')
    return f.observe(who)
  })
  assert.equal(desk.submit(ask(start, f.vic, 90, reserve(5))).status, 'stale')
  assert.equal(desk.submit(winner).status, 'repeat')
  assert.equal(desk.read().length, start.length + 1)
  verify(f, desk.read())
})

test('returning to the same rules and state cannot revive an old approval', () => {
  const f = fixture(), desk = f.begin(), v = desk.read()
  const waiting = ask(v, f.rita, 80, change(bind(f.individual, 5)))
  for (const rule of [bind(f.pooled, 2), last(v).rule]) {
    assert.equal(send(desk, f.rita, change(rule)).status, 'accepted')
  }
  const now = last(desk.read())
  assert.equal(now.rule, last(v).rule)
  assert.equal(now.stateId, last(v).stateId)
  assert.notEqual(now.head, last(v).head)
  assert.equal(desk.submit(waiting).status, 'stale')
  assert.equal(send(desk, f.rita, change(bind(f.individual, 5))).status, 'accepted')
  verify(f, desk.read())
})

test('the library retains its release when the current build changes', () => {
  const f = fixture(), desk = f.begin()
  // A harmless custom section changes the binary identity.
  const rebuilt = Uint8Array.from([...member, 0, 2, 1, 120]), id = f.env.hash(rebuilt)
  assert.notEqual(id, f.individual)
  f.archive.set(id, rebuilt)
  const newer = f.reader().library(desk.read(), who => f.observe(who))
  assert.equal(send(newer, f.una, reserve(6)).row.rule, bind(f.individual, 4))
  assert.equal(send(newer, f.rita, change(bind(id, 4))).row.rule, bind(id, 4))
  assert.equal(send(newer, f.una, release(6)).row.rule, bind(id, 4))
  verify(f, newer.read())
  f.archive.delete(f.individual)
  assert.throws(() => verify(f, newer.read()), /CHAIN_UNSUPPORTED/)
  f.archive.set(f.individual, rebuilt)
  assert.throws(() => verify(f, newer.read()), /CHAIN_MISMATCH/)
  f.archive.set(f.individual, member)
  verify(f, newer.read())
})

test('no activation with missing target bytes, no substitution of the latest choice', () => {
  const f = fixture(), desk = f.begin(), before = desk.read()
  const target = change(bind(f.pooled, 3))
  f.archive.delete(f.pooled)
  assert.throws(() => send(desk, f.rita, target), /CHAIN_UNSUPPORTED/)
  assert.equal(desk.read(), before)
  f.archive.set(f.pooled, shared)
  send(desk, f.rita, target)
  send(desk, f.una, release(2))
  send(desk, f.vic, reserve(7))
  verify(f, desk.read())
})

test('replay checks the decision even if someone recomputes the last receipt', () => {
  const f = fixture(), desk = f.begin()
  send(desk, f.rita, change(bind(f.pooled, 2)))
  const view = desk.read(), data = record(view), receipt = pin(view)
  const forged = bytes(last(view).frame)
  forged[forged.length - 16] ^= 1 // reply, followed by a zero send count
  data.frames[data.frames.length - 1] = hex(forged)
  assert.throws(() => f.reader().replay(data, { ...receipt, head: f.env.hash(forged) }), /CHAIN_MISMATCH/)
  assert.throws(() => f.reader().replay(record(view.slice(0, -1)), receipt), /CHAIN_MISMATCH/)
  assert.throws(() => f.reader().replay(record(view), { ...receipt, head: view[1].head }), /CHAIN_MISMATCH/)
  verify(f, view)
})

test('a large domain is admitted by runtime checks', () => {
  const f = fixture(), desk = f.begin()
  send(desk, f.rita, change(bind(f.pooled, 100)))
  assert.equal(send(desk, f.vic, reserve(100)).status, 'accepted')
  for (const act of ['0100', '0165', '010501', '00', '03' + bind(f.individual, 1).replace('3101', '3100')]) {
    assert.equal(send(desk, f.vic, act).reason, 7)
  }
  assert.throws(() => reserve(0))
  assert.throws(() => reserve(257))
  assert.throws(() => bind(f.pooled, 101))
  verify(f, desk.read())
})

test('the partial calendar shows only my dates and availability for the day I asked about', () => {
  const f = fixture()
  const show = f.env.personalCalendar
  const holds = last(f.begin().read()).holds
  assert.equal(show(holds, 1, 2), holds)
  assert.equal(show(holds, 2, 5), '')
  assert.equal(show(holds, 2, 2), hex([2, 0]))
  assert.equal(show(hex([2, 3]), 2, 2), hex([2, 0]))
  assert.equal(show(hex([1, 2, 3, 1, 4, 3]), 2, 4), hex([1, 2, 4, 0]))
  assert.throws(() => show(holds, 0, 2))
  assert.throws(() => show(holds, 2, 101))
})

test('Vic can judge a per-member limit without seeing the club total', () => {
  const f = fixture(), available = { free: 1, mine: 0 }
  const askVic = (rule, known) => f.env.consult(rule, f.vic, f.observe(f.vic), reserve(5), known)
  const individual = bind(f.individual, 2), pooled = bind(f.pooled, 2)
  assert.deepEqual(askVic(individual, available), { status: 'allowed' })
  assert.deepEqual(askVic(pooled, available), { status: 'unavailable', question: 6 })
  assert.deepEqual(askVic(pooled, { ...available, total: 3 }), { status: 'refused', reason: 1 })
  assert.deepEqual(askVic(pooled, { free: 0 }), { status: 'refused', reason: 2 })
  assert.deepEqual(askVic(individual, { free: 1 }), { status: 'unavailable', question: 5 })
})

test('a missing clock blocks a new hold, never the return of an existing one', () => {
  const f = fixture(), view = f.begin().read()
  const q = ask(view, f.una, 42, reserve(5))
  const noClock = f.observe(f.una, 0)
  const desk = f.env.library(view, () => noClock)
  assert.equal(f.env.explore(view, q, '').question, 1)
  const blocked = desk.submit(q)
  assert.equal(blocked.status, 'unavailable')
  assert.equal(blocked.question, 2)
  assert.equal(view, desk.read())
  assert.equal(desk.submit(ask(view, f.una, 42, release(1))).status, 'accepted')
  verify(f, desk.read())
})

test('a fresh decision can disagree with its preview at the same head', () => {
  const f = fixture(), view = f.begin().read()
  const act = ask(view, f.una, 70, reserve(5))
  const desk = f.env.library(view, who => f.observe(who, 6))
  assert.equal(f.env.explore(view, act, f.observe(f.una, 1)).status, 'accepted')
  assert.equal(desk.submit(act).reason, 8)
  assert.equal(desk.read(), view)
})

function install(f, name, n = 2) {
  const code = load(name), id = f.env.hash(code)
  f.archive.set(id, code)
  return bind(id, n)
}

test('permanent departure is about the holder, never just one key', () => {
  const f = fixture(), v = f.begin().read(), point = last(v)
  for (const who of [f.una, f.laptop])
    assert.equal(f.env.step(point, { who, facts: f.observe(who, 1, 1), act: release(1) }).reason, 6)
  const clear = departed => f.env.step(point, { who: f.vic, facts: f.observe(f.vic, 1, departed), act: reclaim(1) })
  assert.equal(clear().status, 'unavailable')
  assert.equal(clear(0).reason, 9)
  assert.equal(clear(3).reason, 9)
  assert.equal(clear(1).state.holds, '02010401')
  const desk = f.env.library(v, who => f.observe(who, 1, 1))
  assert.equal(send(desk, f.vic, release(1)).reason, 4)
  assert.equal(send(desk, f.vic, reclaim(1)).status, 'accepted')
  assert.equal(send(desk, f.vic, reserve(1)).status, 'accepted')
  verify(f, desk.read())
})

test('expired holds cease to count at the observed day, for both policies', () => {
  const f = fixture(), view = f.begin().read()
  for (const id of [f.individual, f.pooled]) {
    const state = { rule: bind(id, 1), holds: '0501' }
    const tryDay = today => f.env.step(state, { who: f.una, act: reserve(70), facts: f.observe(f.una, today) })
    assert.equal(tryDay(5).reason, 1)
    assert.equal(tryDay(6).status, 'accepted')
    assert.equal(tryDay(60).status, 'accepted')
  }
  const desk = f.env.library(view, who => f.observe(who, 5))
  send(desk, f.rita, change(bind(f.individual, 1)))
  assert.equal(send(desk, f.una, reserve(5)).status, 'accepted')
  verify(f, desk.read())
})

test('a book can fix a stranded hold and refuse to reintroduce the defect', () => {
  const f = fixture(), old = install(f, 'holder_only')
  const origin = f.env.open(f.env.hash(hex([8])), old)
  const desk = f.env.library(origin, who => f.observe(who))
  send(desk, f.una, reserve(1))
  const stuck = afterDeparture(f, last(desk.read()))
  assert.equal(stuck.verdict, 'broken')
  assert.equal(send(desk, f.vic, change(bind(f.individual, 4))).reason, 5)
  const switched = send(desk, f.rita, change(bind(f.individual, 4)))
  assert.equal(switched.status, 'accepted')
  const solved = afterDeparture(f, last(desk.read()))
  assert.equal(solved.verdict, 'holds')
  for (const { day, path } of solved.days) {
    const witness = path.reduce((s, move) => f.env.step(s, move).state, last(desk.read()))
    assert(!reservations(witness).some(h => h.day === day))
  }
  const before = desk.read()
  const blocked = send(desk, f.rita, change(old))
  assert.equal(blocked.reason, 10)
  assert.equal(blocked.counterexample.act, reclaim(1))
  assert.equal(desk.read(), before)
  verify(f, before)
})

test('a cutoff or a missing observation cannot establish impossibility', () => {
  const f = fixture(), from = last(f.begin().read())
  const tryRelease = facts => ({ who: f.una, act: release(1), facts })
  const ok = tryRelease(f.observe(f.una))
  const goal = { from, key: fixedWorldKey, step: f.env.step, can: s => !s.holds.startsWith('01'), moves: () => [ok] }
  assert.equal(check({ ...goal, depth: 0 }).verdict, 'unsettled')
  assert.equal(check({ ...goal, budget: 0 }).verdict, 'unsettled')
  assert.equal(check({ ...goal, moves: () => [tryRelease('')] }).verdict, 'unsettled')
  assert.equal(check({ ...goal, moves: () => [tryRelease(''), ok] }).verdict, 'holds')
  assert.equal(check({ ...goal, moves: () => [] }).verdict, 'broken')
  const stuck = exits({ from, key: fixedWorldKey, step: f.env.step, moves: () => [], budget: 1 })
  assert.equal(stuck.verdict, 'broken')
})

test('the world belongs in the search key, even if the book did not move', () => {
  const f = fixture(), from = { ...last(f.begin().read()), gone: false }
  const outcome = check({
    from, key: s => s.holds + s.rule + s.gone,
    moves: s => s.gone ? ['clear'] : ['leave'],
    walk: f.env.step.walk,
    step(s, act) {
      if (act === 'leave') return { status: 'accepted', state: { ...s, gone: true } }
      return f.env.step(s, { who: f.vic, act: reclaim(1), facts: f.observe(f.vic, 1, 1) })
    },
    can: s => !s.holds.startsWith('01')
  })
  assert.deepEqual(outcome.path, ['leave', 'clear'])
})

test('historical comparisons are independent, simulated people react to answers', () => {
  const f = fixture(), desk = f.begin(), v = desk.read(), rule = bind(f.individual, 2)
  const past = comparePast(f.env.step, v, rule)
  assert.deepEqual(past.map(p => p.outcome.status), ['accepted', 'accepted', 'refused'])
  const draft = f.env.step(last(v), { act: change(rule), who: f.rita, facts: f.observe(f.rita) })
  assert.equal(draft.examples, 12)
  const live = friday(f, last(v)), future = friday(f, draft.state)
  assert.equal(live.trace.length, 2)
  assert.equal(future.trace.length, 6)
  assert.equal(live.state.holds, '0101020104010501')
  assert.equal(future.state.holds, '010204010501')
  assert.equal(desk.read(), v)
})

test('small complete search finds the bad claim and checks the stronger transition contract', () => {
  const f = fixture(), rules = [bind(f.individual, 1), bind(f.individual, 2), bind(f.pooled, 2)]
  const from = { rule: rules[1], holds: '' }
  const inputs = [f.una, f.vic, f.rita].flatMap(who =>
    [1, 2, 3].flatMap(day => [reserve(day), release(day)].map(act => ({ who, act, facts: f.observe(who) }))))
  const edits = rules.map(rule => ({ who: f.rita, act: change(rule), facts: f.observe(f.rita) }))
  const counts = (s, rule) => program(rule) === f.pooled ? [reservations(s).length]
    : [1, 2, 3].map(member => reservations(s).filter(h => h.member === member).length)
  const always = s => counts(s, s.rule).every(n => n <= limit(s.rule))
  const base = { from, key: fixedWorldKey, step: f.env.step, moves: () => inputs }
  const single = check({ ...base, always })
  assert.equal(single.verdict, 'holds')
  assert.deepEqual([single.states, single.attempts, single.accepted], [61, 1098, 270])
  const all = { ...base, moves: () => inputs.concat(edits) }
  const fails = check({ ...all, always })
  assert.equal(fails.verdict, 'broken')
  assert.equal(fails.path.length, 3)
  const claims = lendingClaims(rule => program(rule) === f.pooled)
  const result = check({ ...all, ...claims })
  assert.equal(result.verdict, 'holds')
  assert.deepEqual([result.states, result.attempts, result.accepted], [183, 3843, 1233])
})

test('one contract covers the verified prefix, a simulated path and a live continuation', () => {
  const f = fixture(), desk = f.begin(), v = desk.read()
  const claims = lendingClaims(rule => program(rule) === f.pooled)
  const verified = f.reader().replay(record(v), pin(v))
  assert.deepEqual(over(verified, claims), { verdict: 'holds', through: 3 })
  const amended = send(desk, f.rita, change(bind(f.individual, 2))).row
  assert.deepEqual(along(amended, friday(f, amended).trace, claims), { verdict: 'holds', through: 4 })
  send(desk, f.una, release(1))
  assert.deepEqual(over(desk.read(), claims), { verdict: 'holds', through: 5 })
  const tampered = { ...amended, holds: '0101' }
  assert.deepEqual(over([...v, tampered], claims), { verdict: 'broken', at: 4 })
  const tooMany = { ...amended, act: reserve(5), holds: amended.holds + '0501' }
  assert.deepEqual(over([...v, amended, tooMany], claims), { verdict: 'broken', at: 5 })
})

test('a missing search dependency leaves a gap, an invalid calendar is a fault', () => {
  const f = fixture(), from = last(f.begin().read())
  const move = { act: release(1), who: f.una, facts: f.observe(f.una) }
  const query = { from, key: fixedWorldKey, step: f.reader().step, always: () => true, moves: () => [move] }
  f.archive.delete(f.individual)
  const result = check(query)
  assert.equal(result.verdict, 'unsettled')
  assert.match(result.why, /CHAIN_UNSUPPORTED/)
  assert.throws(() => check({ ...query, step: f.env.step,
    from: { rule: from.rule, holds: '01010102' } }), /Invalid starting point/)
})

test('previews cannot prime a register, even in an unchecked legacy program', () => {
  const f = fixture(), desk = f.begin(), stateful = install(f, 'stateful', 100)
  assert.equal(send(desk, f.rita, change(stateful)).status, 'accepted')
  const v = desk.read(), q = ask(v, f.una, 51, reserve(5))
  for (let i = 0; i < 5; i++) {
    assert.equal(f.env.explore(v, q, f.observe(f.una)).status, 'accepted')
  }
  assert.equal(desk.read(), v)
  assert.equal(desk.submit(q).status, 'accepted')
  for (let day = 6; day <= 10; day++)
    assert.equal(send(desk, f.una, reserve(day)).status, 'accepted')
  assert.equal(reservations(last(desk.read())).length, 9)
  verify(f, desk.read())
})

test('a successor must keep requiring the exits, even when it can perform them', () => {
  const f = fixture(), desk = f.begin(), silent = install(f, 'silent')
  const old = install(f, 'holder_only')
  for (const rule of [bind(f.pooled, 3), bind(f.individual, 2)]) {
    assert.equal(send(desk, f.rita, change(rule)).status, 'accepted')
    const v = desk.read()
    const blocked = send(desk, f.rita, change(silent))
    assert.equal(blocked.reason, 11)
    assert.equal(blocked.counterexample.act, release(1))
    assert.equal(bytes(blocked.counterexample.facts)[34], 0)
    assert.equal(send(desk, f.rita, change(old)).reason, 10)
    assert.equal(desk.read(), v)
  }
  verify(f, desk.read())
})

test('a date-free example plus the booked date catches a late notice restriction', () => {
  const f = fixture(), notice = install(f, 'notice')
  const desk = f.env.library(f.env.open(f.env.hash('02'), bind(f.individual, 2)), who => f.observe(who))
  for (const day of [5, 9]) assert.equal(send(desk, f.una, reserve(day)).status, 'accepted')
  const v = desk.read(), trial = { rule: notice, holds: last(v).holds }
  const releaseOn = date => f.env.step(trial, { who: f.una, act: release(5), facts: f.observe(f.una, date) })
  assert.equal(releaseOn(0).status, 'accepted')
  assert.equal(releaseOn(1).status, 'accepted')
  assert.equal(releaseOn(4).reason, 8)
  const clock = send(desk, f.rita, change(install(f, 'needs_day')))
  assert.equal(clock.reason, 10)
  assert.equal(bytes(clock.counterexample.facts)[34], 0)
  const blocked = send(desk, f.rita, change(notice))
  assert.equal(blocked.reason, 10)
  assert.equal(blocked.counterexample.act, release(5))
  assert.equal(bytes(blocked.counterexample.facts)[34], 5)
  assert.equal(desk.read(), v)
  verify(f, v)
})

test('a search reports reachability, attempts and accepted moves separately', () => {
  const f = fixture(), from = last(f.begin().read())
  const stay = { who: f.rita, act: change(from.rule), facts: f.observe(f.rita) }
  const no = { who: f.vic, act: release(1), facts: f.observe(f.vic) }
  const query = { from, step: f.env.step, always: s => s.holds === from.holds, moves: () => [no] }
  assert.throws(() => check(query), /search key/)
  assert.throws(() => check({ ...query, key: fixedWorldKey, step: null }), /Missing search function/)
  assert.throws(() => check({ ...query, key: fixedWorldKey, always: null }), /Missing search function/)
  assert.throws(() => check({ ...query, key: fixedWorldKey, moves: null }), /Missing search function/)
  assert.throws(() => exits({ ...query, from: { ...from, holds: '' } }), /search key/)
  const empty = check({ ...query, key: fixedWorldKey })
  assert.deepEqual([empty.verdict, empty.states, empty.attempts, empty.accepted], ['holds', 1, 1, 0])
  const cycle = check({ ...query, key: fixedWorldKey, moves: () => [no, stay] })
  assert.deepEqual([cycle.verdict, cycle.states, cycle.attempts, cycle.accepted], ['holds', 1, 2, 1])
  const failure = check({ ...query, key: fixedWorldKey, moves: () => [stay], transition: () => false })
  assert.deepEqual([failure.verdict, failure.accepted], ['broken', 1])
})

test('a moving clock changes the future even when the calendar is identical', () => {
  const f = fixture()
  const query = {
    from: { rule: bind(f.individual, 1), holds: '0501', today: 5 },
    key: s => fixedWorldKey(s) + '/' + s.today,
    moves: s => s.today === 5 ? ['try', 'wait'] : ['try'],
    walk: f.env.step.walk,
    step(s, action) {
      if (action === 'wait') return { status: 'accepted', state: { ...s, today: 6 } }
      return f.env.step(s, { who: f.una, act: reserve(8), facts: f.observe(f.una, s.today) })
    },
    can: s => s.holds.endsWith('0801')
  }
  const result = check(query)
  assert.deepEqual(result.path, ['wait', 'try'])
  assert.equal(result.verdict, 'holds')
  assert.equal(result.accepted, 2)
})

test('the possibility question uses the rule after each entry and preserves gaps', () => {
  const f = fixture(), old = install(f, 'holder_only')
  const desk = f.env.library(f.env.open(f.env.hash('03'), old), who => f.observe(who))
  send(desk, f.una, reserve(5))
  send(desk, f.rita, change(bind(f.individual, 2)))
  const verified = f.reader().replay(record(desk.read()), pin(desk.read()))
  const run = departed => exitsOver(verified, (point, hold) => ({
    step: f.env.step, key: fixedWorldKey, moves: () => [
      { who: f.vic, act: reclaim(hold.day), facts: f.observe(f.vic, 1, departed) }
    ]
  }))
  assert.deepEqual(run(1).map(r => [r.at, r.member, r.day, r.verdict, r.accepted]),
    [[1, 1, 5, 'broken', 0], [2, 1, 5, 'holds', 1]])
  assert.equal(run(undefined)[1].verdict, 'unsettled')
  assert.throws(() => over(verified, { can: () => false }), /scenario/)
})

test('a direct exit and a path to an exit answer different questions', () => {
  const f = fixture(), v = f.begin().read()
  const firstOnly = s => !s.holds ? [] :
    [{ who: f.una, act: release(reservations(s)[0].day), facts: f.observe(f.una) }]
  const scenario = { key: fixedWorldKey, step: f.env.step, moves: firstOnly }
  const all = exitsOver(v, () => scenario)
  assert.equal(all.length, 6)
  assert.equal(last(all).verdict, 'holds')
  assert.deepEqual(last(all).path.map(m => m.act), [release(1), release(2), release(4)])
  const limited = exitsOver(v, () => ({ ...scenario, depth: 1 }))
  assert.equal(last(limited).verdict, 'unsettled')
  const direct = exitsOver(v, point => ({
    ...scenario, moves: s => s === point ? firstOnly(s) : []
  }))
  assert.equal(last(direct).verdict, 'broken')
})

test('applying a reservation ignores edits to the judge’s input', () => {
  const f = fixture(), desk = f.begin()
  assert.equal(send(desk, f.rita, change(install(f, 'side_edit', 4))).status, 'accepted')
  assert.equal(send(desk, f.vic, reserve(5)).row.holds, '0101020104010502')
  verify(f, desk.read())
})

test('a later rule defines a new request, outbox and proposal encoding', () => {
  const f = fixture(), desk = f.begin(), address = f.env.hash('abcd')
  const invite = '0505' + address
  assert.equal(send(desk, f.vic, invite).reason, 7)
  const next = install(f, 'notify', 4)
  assert.equal(send(desk, f.rita, change(next)).status, 'accepted')
  const start = desk.read(), q = ask(start, f.vic, 811, invite), facts = f.observe(f.vic)
  const preview = f.env.explore(start, q, facts)
  const expected = [{ to: address, body: reserve(5) }]
  assert.deepEqual(preview.sends, expected)
  assert.equal(desk.read(), start)
  const silent = (a, move, b, answer) => answer.sends.length === 0
  const result = check({ from: last(start), step: f.env.step, key: fixedWorldKey,
    moves: p => p === last(start) ? [{ ...q, act: q.body, facts }] : [],
    transition: silent })
  assert.equal(result.verdict, 'broken')
  assert.equal(result.path.length, 1)
  const live = desk.submit(q)
  assert.equal(live.status, 'accepted')
  assert.equal(live.row.holds, preview.state.holds)
  assert.deepEqual(live.row.sends, expected)
  assert.deepEqual(over(desk.read(), { transition: silent }), { verdict: 'broken', at: 5 })
  assert(Object.isFrozen(live.row.sends[0]))
  assert.equal(desk.submit(q).status, 'repeat')
  verify(f, desk.read())
  const data = record(desk.read()), damaged = bytes(last(data.frames))
  damaged[damaged.length - 1] ^= 1
  data.frames[data.frames.length - 1] = hex(damaged)
  assert.throws(() => f.reader().replay(data, { ...pin(desk.read()), head: f.env.hash(damaged) }), /CHAIN_MISMATCH/)
  const back = bind(f.individual, 4)
  assert.equal(send(desk, f.rita, back + '06').row.rule, back)
  assert.equal(last(desk.read()).adopted, true)
  assert.deepEqual(comparePast(f.env.step, desk.read(), back).map(r => r.at), [1, 2, 3, 5])
  assert.equal(over(desk.read(), lendingClaims(() => false)).verdict, 'holds')
  assert.equal(desk.submit(q).row, live.row)
  verify(f, desk.read())
})

test('the full Ultra search also runs as a closed Wasm program', () => {
  const module = new WebAssembly.Module(load('compiled_study'))
  assert.deepEqual(WebAssembly.Module.imports(module), [])
  function trial(edits, protect, limit) {
    const x = new WebAssembly.Instance(module).exports
    const s = x.run_study(edits, protect, limit)
    return [x.verdict(s), x.state_count(s), x.attempts(s), x.accepted_count(s), x.path_length(s)]
  }
  assert.deepEqual(trial(0n, 0n, 1098n), [1n, 61n, 1098n, 270n, 0n])
  assert.deepEqual(trial(1n, 0n, 3843n), [0n, 60n, 271n, 131n, 3n])
  assert.deepEqual(trial(1n, 1n, 3843n), [1n, 183n, 3843n, 1233n, 0n])
  assert.equal(trial(1n, 1n, 3842n)[0], -1n)
})
