const $ = id => document.getElementById(id)
const say = (id, text) => { $(id).textContent = text }
function expect(result, code = OK) {
  if (result.code !== code) throw Error(`Expected ${code}, received ${result.code}`)
  return result
}

function seats(id, labels, counts) {
  const group = $(id)
  group.className = 'plate'
  group.replaceChildren()
  labels.forEach((name, i) => {
    const label = document.createElement('span'), line = document.createElement('div')
    label.textContent = name
    line.className = 'seats'
    for (let n = 1; n <= 3; n++) {
      const seat = document.createElement('span')
      const sold = n <= counts[i], refused = !sold && n <= counts[0]
      seat.className = 'seat' + (sold ? ' sold' : refused ? ' bad' : '')
      seat.textContent = (sold ? '✓ ' : refused ? '× ' : '') + n
      seat.setAttribute('aria-label', 'Seat ' + n + (sold ? ' sold' : refused ? ' refused' : ' empty'))
      line.append(seat)
    }
    group.append(label, line)
  })
}

// A deliberately lossy projection. Replay just the sale requests against one
// installed program. Neither reader sees the adoption.
function countSales(program, initial, sales) {
  let state = initial, count = 0
  for (const sale of sales) {
    const post = execute(program.scalar, state, BigInt(program.actions.indexOf('SELL')), [sale.who])
    if (!post) break
    state = post.state
    count++
  }
  return count
}

function start() {
  const original = opening(app, compiler, sources)
  const first = new Theatre(app, original.manifest, original.store)
  const desk = first.open()
  expect(first.submit(desk, first.sell(1n, 1n)))
  expect(first.submit(desk, first.sell(2n, 1n)))
  expect(first.submit(desk, first.sell(1n, 2n)), REFUSED)
  const soldOut = first.snapshot(desk)

  // Only now compile the replacement and hand the existing receipt to it.
  const { manifest, store } = publish(app, compiler, original, sources[1])
  const reader = (rules = store) => new Theatre(app, manifest, rules)
  const live = reader(), x = live.x
  const office = expect(live.replay(OFFICE, soldOut)).book
  expect(live.submit(office, live.propose(9n, 1n)))
  const approval = { ...live.change(7n, 1n), basedOn: live.snapshot(office).expected }
  const adoption = expect(live.submit(office, approval))
  expect(live.submit(office, live.sell(1n, 2n)))
  expect(live.submit(office, live.sell(2n, 2n)), REFUSED)
  say('offer', live.describe(x.at_position(office, 3n)).proposal)
  const end = Number(x.position(x.tip(office)))
  const snapshots = Array.from({ length: end + 1 }, (_, i) => live.snapshot(office, i))
  const rows = snapshots.map((_, i) => live.describe(x.at_position(office, BigInt(i)), x.at_position(office, BigInt(Math.max(0, i - 1)))))
  const label = pin => pin === rows[0].active ? '2 seats' : '3 seats'
  const issued = row => {
    const id = row.active === rows[0].active ? manifest.office.id : manifest.changes[0].id
    const { fields } = live.get(id)
    return Number(row.state[fields.indexOf('sold')])
  }
  const isSale = row => row.who === 1n || row.who === 2n
  rows.slice(1).forEach(row => {
    const tr = $('rows').insertRow()
    const decision = isSale(row) ? `Booth ${row.who} sells` : row.who === 9n ? 'Propose rule' : 'Adopt 3 seats'
    for (const value of [row.position, decision, label(row.judged), label(row.active),
      issued(row), row.reply, row.head.slice(0, 12)]) tr.insertCell().textContent = value
  })
  sources.forEach((source, i) => say('v' + (i + 1), source))
  say('proof', `Spock exhausted ${manifest.office.report.states} states under the first rule and ${adoption.report.states} from the two sales carried forward under the second. Replay runs the saved WebAssembly without recompiling.`)

  const notes = [
    'The office starts with two seats. Its first receipt identifies the opening state and rule.',
    'Booth 1 sells the first seat. Both rules would allow this sale.',
    'Booth 2 sells the second seat. A third request fails the guard. A refusal adds no entry.',
    'The venue names the exact replacement program. The two-seat rule still applies.',
    'The old rule approves the manager’s request. The new program lists the registers in reverse order. Both sales survive by name. ADOPT succeeds with a reply of 0.',
    'Entry 4 changes the rule. Entry 5 uses it. Rewinding changes your view of the office and sends no tickets.'
  ]
  let position
  function draw(i) {
    position = i
    const r = reader(), snapshot = snapshots[i], entry = rows[i]
    const restored = expect(r.replay(OFFICE, snapshot, false))
    const verified = expect(r.replay(OFFICE, snapshot))
    const describe = copy => r.describe(r.x.tip(copy.book))
    const sales = rows.slice(1, i + 1).filter(isSale)
    const old = countSales(r.get(manifest.office.id), manifest.office.initial, sales)
    const current = countSales(r.get(manifest.changes[0].id), manifest.changes[0].initial, sales)
    seats('before', ['Sales', 'Old reader', 'New reader'], [sales.length, old, current])
    seats('after', ['Live office', 'Restored', 'Replayed'], [issued(entry), issued(describe(restored)), issued(describe(verified))])
    const split = old !== current
    $('left').className = split ? 'note danger' : 'note'
    say('left', split ? `The old reader accepts ${old} of ${sales.length} sales. The new reader accepts all ${current}. Which rule applied when?` :
      i === 3 ? 'The venue has proposed a third seat. The limit is still two.' :
      i >= 4 ? 'The list still shows two sales. There is no record of when the limit changed.' :
      'Both readers agree so far. The sales alone say nothing about the limit.')
    const limit = entry.active === rows[0].active ? 'two' : 'three'
    say('right', `Both copies match the receipt at entry ${i}. The ${limit}-seat rule applies next.`)
    say('story', notes[i])
    say('cursor', `Entry ${i} of ${end}`)
    say('digest', describe(verified).head)
    say('judge', entry.judged)
    say('active', entry.active)
    $('seek').value = i
    $('seek').setAttribute('aria-valuetext', $('cursor').textContent)
    $('prev').disabled = i === 0
    $('next').disabled = i === end
    for (const b of document.querySelectorAll('[data-step]')) b.setAttribute('aria-pressed', String(Number(b.dataset.step) === i))
    Array.from($('rows').rows).forEach((tr, j) => { tr.className = j + 1 === i ? 'focus' : j >= i ? 'future' : '' })
  }
  for (const b of document.querySelectorAll('[data-step]')) b.onclick = () => draw(Number(b.dataset.step))
  $('prev').onclick = () => draw(position - 1)
  $('next').onclick = () => draw(position + 1)
  $('seek').oninput = e => draw(Number(e.target.value))
  draw(end)

  function experiment(id, run) {
    $(id).onclick = () => {
      for (const b of document.querySelectorAll('.experiments button')) b.setAttribute('aria-pressed', String(b.id === id))
      say('result', run())
    }
  }
  function rejected(who) {
    const r = reader()
    const { book } = expect(r.replay(OFFICE, snapshots[3]))
    expect(r.submit(book, r.change(who, 1n)), REFUSED)
    return r.x.position(r.x.tip(book))
  }
  experiment('stranger', () => `Caller 8 proposes the approved change. ADOPT requires manager 7. The office stays at entry ${rejected(8n)}.`)
  experiment('replace', () => {
    const source = sources[1].replace('guard sold', 'guard desk == 1 && sold')
    const other = publish(app, compiler, original, source)
    const r = new Theatre(app, other.manifest, other.store)
    const { book } = expect(r.replay(OFFICE, snapshots[3]))
    expect(r.submit(book, r.change(7n, 1n)), REFUSED)
    return 'Both programs pass the capacity check. The replacement only lets booth 1 sell. Its digest differs from the proposal, so even manager 7 cannot adopt it.'
  })
  experiment('rename', () => {
    const other = publish(app, compiler, original, sources[1].replaceAll('sold', 'issued'))
    const r = new Theatre(app, other.manifest, other.store)
    const { book } = expect(r.replay(OFFICE, snapshots[2]))
    expect(r.submit(book, r.propose(9n, 1n)))
    expect(r.submit(book, r.change(7n, 1n)), REFUSED)
    return 'The new rule calls the counter issued and omits sold. The name check fails even with both approvals. Entry 3 still holds both sales.'
  })
  experiment('bad', () => {
    const broken = compile(compiler, sources[1].replace('< 3', '<= 3'))
    const test = broken.check(read(x, x.registers(x.at_position(office, 4n))))
    if (test.ok) throw Error('Expected a counterexample')
    return `Using ≤ would allow a fourth sale. Spock starts with two tickets and finds the violation in two steps. ${test.why.replaceAll('->', '→')}`
  })
  experiment('missing', () => {
    const partial = new Map(store)
    partial.delete(hex(manifest.changes[0].id))
    const r = reader(partial)
    const restored = expect(r.replay(OFFICE, snapshots[end], false))
    const verified = expect(r.replay(OFFICE, snapshots[end]), UNSUPPORTED)
    const saved = unpack(archive(manifest, store, [snapshots[end]]))
    const copy = new Theatre(app, saved.manifest, saved.store, { trustedArchive: true })
    const whole = expect(copy.replay(OFFICE, { ...snapshots[end], frames: saved.logs[0], checkpoint: saved.checkpoints[0] }))
    return `Without the new rules we can read through entry ${restored.at}. Verification stops at ${verified.at}. Reopen the archive with both programs and verification reaches entry ${whole.at} without a compiler.`
  })
  experiment('retry', () => {
    const r = reader(), { book } = expect(r.replay(OFFICE, snapshots[end]))
    const retry = expect(r.submit(book, r.sell(1n, 1n)), REPEAT)
    const receipt = r.describe(retry.row)
    return `Booth 1 retries request 1 after the change. The office returns seat ${receipt.reply} from entry ${receipt.position}. The log still ends at ${r.x.position(r.x.tip(book))}.`
  })

  // The door is a separate owner. Its only input is a committed send.
  let room, senderBook, door
  function resetDoor(snapshot) {
    room = reader()
    senderBook = expect(room.replay(OFFICE, snapshots[end])).book
    door = snapshot ? expect(room.replay(DOOR, snapshot)).book : room.open(DOOR)
    const n = room.x.position(room.x.tip(door))
    say('count', `${n} admitted`)
    say('arrival', snapshot ? `Replayed ${n} admissions. Try delivering a ticket again.` : 'Waiting for a ticket.')
    if (!snapshot) {
      say('cause', '')
      for (const b of document.querySelectorAll('[data-ticket]')) b.className = ''
    }
  }
  $('restart').onclick = () => resetDoor(room.snapshot(door))
  $('reset').onclick = () => resetDoor()
  for (const b of document.querySelectorAll('[data-ticket]')) b.onclick = () => {
    const api = room.x, ticket = BigInt(b.dataset.ticket)
    const sale = rows.find(row => row.reply === ticket)
    const entry = api.at_position(senderBook, BigInt(sale.position))
    const result = room.submit(door, api.chain_message(entry, 0n, room.address(DOOR)))
    if (![OK, REPEAT].includes(result.code)) throw Error('Ticket delivery failed')
    const receipt = room.describe(result.row)
    b.className = 'used'
    say('count', `${api.position(api.tip(door))} admitted`)
    say('arrival', result.code === REPEAT ?
      `Ticket ${ticket} already arrived at door entry ${receipt.position}. The door returns that receipt without admitting anyone again.` :
      `Ticket ${ticket} came from office entry ${receipt.key}. The door admits it at entry ${receipt.position} and replies ${receipt.reply}.`)
    say('cause', `Office ${receipt.who.slice(0, 12)} · entry ${receipt.key} · send ${receipt.ordinal} · ${receipt.cause}`)
  }
  resetDoor()
}
try { start() } catch (err) {
  say('story', 'The demonstration stopped. ' + err.message)
  throw err
}
