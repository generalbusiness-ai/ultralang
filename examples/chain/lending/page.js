const $ = id => document.getElementById(id)
const source = document.documentElement.cloneNode(true)
const { env, individual, pooled, una, vic, rita, observe } = example
const origin = JSON.parse($('archive').textContent)
const days = ['', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']
const reasons = ['', 'The limit has been reached.', 'That day is taken.', 'That day is free.',
  'Only the holder can release it.', 'Only an admin can change the rule.',
  'This key is not a member.', 'The request is invalid.', 'That day has passed.',
  'The owner has not confirmed that this holder left.',
  'The draft could not free a day as promised.',
  'The draft would drop a required check at the next change.']
const nameOf = who => who === una ? 'Una' : who === rita ? 'Rita' : 'Vic'
const pooledRule = rule => program(rule) === pooled
const describe = rule => limit(rule) + (pooledRule(rule) ? ' for the club' : ' per member')
const short = rule => 'Limit ' + limit(rule)
const show = (element, message, tone = '') => {
  element.hidden = !message
  element.className = tone
  element.textContent = message
}
const button = (text, onClick) => {
  const el = document.createElement('button')
  el.textContent = text
  el.onclick = onClick
  return el
}
let desk, cursor, proposal
function reset(saved) {
  if (saved) {
    const verified = example.reader().replay(saved.record, saved.receipt)
    desk = env.library(verified, who => observe(who))
  } else desk = example.begin()
  cursor = desk.read().length - 1
  $('limit').value = '2'
  $('scope').value = 'member'
  $('author').value = 'rita'
  $('local').checked = false
  $('scenario').value = 'trade'
  $('inspect').open = false
  show($('verified'), saved ? 'Replayed this copy from the opening entry. The saved receipt matches.' : '', 'yes')
  render()
}
const viewAtCursor = () => desk.read().slice(0, cursor + 1)
const live = () => cursor === desk.read().length - 1
const intent = (v, who, act) => ask(v, who, 100 + v.length, act)
const trial = (point, who, act) => env.step(point, { who, act, facts: observe(who) })

function heldBy(row, member) {
  const data = bytes(row.holds), days = []
  for (let i = 0; i < data.length; i += 2) {
    if (data[i + 1] === member) days.push(data[i])
  }
  return days
}
function opinion(row, actor, act) {
  if (!$('local').checked) return trial(row, actor, act)
  const day = bytes(act)[1]
  const facts = observe(actor), member = bytes(facts)[32]
  const holds = env.personalCalendar(row.holds, member, day)
  const mine = heldBy({ holds }, member)
  const free = !bytes(holds).some((b, i) => i % 2 === 0 && b === day)
  return env.consult(row.rule, actor, facts, act,
    { free: Number(free), yours: Number(mine.includes(day)), mine: mine.length })
}
function resultCell(cell, result) {
  const ok = result.status === 'allowed' || result.status === 'accepted'
  const need = result.status === 'unavailable'
  cell.className = ok ? 'yes' : need ? 'need' : 'no'
  const icon = document.createElement('i')
  icon.setAttribute('aria-hidden', 'true')
  icon.textContent = ok ? '✓' : need ? '?' : '×'
  cell.append(icon, ok ? 'Allow' : need ? 'Need total' : 'Refuse')
  cell.title = ok ? 'Allowed in this view.' : need ? 'The rule needs the club total.' : reasons[result.reason]
}
function compare() {
  const view = viewAtCursor(), row = last(view), previous = row.rule
  const n = Number($('limit').value)
  const next = bind($('scope').value === 'club' ? pooled : individual, n)
  const same = previous === next
  const candidate = same ? null : trial(row, rita, change(next))
  const possible = same ? row : candidate.state
  proposal = intent(view, example[$('author').value], change(next))
  $('unit').textContent = n === 1 ? 'active hold.' : 'active holds.'
  $('current').textContent = (live() ? 'Live' : 'Then') + ' · ' + describe(previous)
  const suffix = rule => pooledRule(rule) ? ' total' : ''
  $('before').textContent = (live() ? 'Live' : 'Then') + ' · ' + limit(previous) + suffix(previous)
  $('after').textContent = 'Draft · ' + n + suffix(next)
  const mine = heldBy(row, 1)
  const wanted = [5, 3, 6, 7, 1, 2, 4].find(d => !mine.includes(d)) || 5
  const first = mine[0] || 1
  const items = [
    ['Una reserves ' + days[wanted], una, reserve(wanted)],
    ['Vic reserves ' + days[wanted], vic, reserve(wanted)],
    ['Una releases ' + days[first], una, release(first)],
    [mine.length && !$('local').checked ? 'Vic releases Una’s hold' : 'Vic releases ' + days[first], vic, release(first)]
  ]
  const list = $('compare')
  list.replaceChildren()
  let unknown = false
  for (const [label, who, act] of items) {
    const tr = list.insertRow()
    tr.insertCell().textContent = label
    for (const v of [row, possible]) {
      if (!v) {
        tr.insertCell().textContent = 'Blocked'
        continue
      }
      const answer = opinion(v, who, act)
      resultCell(tr.insertCell(), answer)
      unknown ||= answer.status === 'unavailable'
    }
  }
  const grouped = pooledRule(previous) || pooledRule(next)
  $('explanation').textContent = unknown ? 'This view omits the club total. A calendar showing every occupied day would let the member count it.' :
    $('local').checked ? 'Each member sees their dates and whether the requested day is free.' :
    grouped ? 'A club limit counts everyone’s holds.' : ''
  const count = row.holds.length / 4
  $('promise').textContent = !possible ? 'The current rule stays in force.' :
    count === 0 ? 'No reservations yet.' :
    count === 1 ? 'The reservation carries over.' :
    'All ' + (count === 3 ? 'three' : count) + ' reservations carry over.'
  $('adopt').textContent = !live() ? 'Return to live' : same ? 'Already in force' : 'Adopt limit of ' + n
  $('adopt').disabled = live() && (same || !possible)
  $('author').disabled = !live()
  show($('verdict'), possible ? '' : reasons[candidate.reason] || 'The draft needs more evidence.', 'no')
  future(view, possible, candidate)
}

function future(view, possible, candidate) {
  const mode = $('scenario').value
  const away = mode === 'gone' || mode === 'unknown'
  $('assumption').textContent = {
    trade: 'Una wants Friday. If the limit stops her, she gives up her earliest hold and tries again. Then Vic asks for Monday.',
    keep: 'Una asks for Friday once. Whatever the answer, she keeps her existing holds. Then Vic asks for Monday.',
    gone: 'The club confirms Una has left. Can Vic or Rita free each day? They can try to release or reclaim a hold. The date and membership stay fixed.',
    unknown: 'Una is unreachable. Vic and Rita can try to release or reclaim a hold, but neither has confirmation that Una left.'
  }[mode]
  function line(parent, text, className = '') {
    const li = document.createElement('li')
    li.textContent = text
    li.className = className
    parent.append(li)
  }
  function column(id, label, point) {
    const el = $(id)
    const heading = document.createElement('h3')
    heading.textContent = label + ' · ' + describe(point.rule)
    const items = document.createElement('ol')
    el.replaceChildren(heading, items)
    if (away) {
      const result = afterDeparture(example, point, 1, mode === 'gone')
      if (!result.days.length) line(items, 'There are no holds to free.')
      for (const row of result.days) {
        const action = row.path.at(-1)
        if (action) line(items, nameOf(action.who) + ' can reclaim ' + days[row.day] + '.', 'yes')
        else if (row.verdict === 'broken') line(items, 'No way to clear ' + days[row.day] + ' in this search.', 'no')
        else line(items, days[row.day] + ' needs evidence that Una left.', 'need')
      }
    } else {
      const outcome = friday(example, point, mode === 'trade')
      for (const { move, outcome: answer } of outcome.trace) {
        const [kind, day] = bytes(move.act)
        const text = nameOf(move.who) + (kind === 1 ? ' asks for ' : ' releases ') + days[day]
        if (answer.status === 'accepted') line(items, text + ' · allowed', 'yes')
        else line(items, text + ' · ' + (answer.reason === 1 ? 'at limit' : 'taken'), 'no')
      }
      const monday = reservations(outcome.state).find(h => h.day === 1)
      const ending = document.createElement('strong')
      ending.textContent = !monday ? 'Monday stays free.' : monday.member === 1 ? 'Una has Monday.' : 'Vic has Monday.'
      el.append(ending)
    }
  }
  column('actual', live() ? 'Live' : 'Then', last(view))
  if (!possible) {
    $('possible').textContent = 'The draft failed its handover check.'
    $('starting').textContent = 'The record is unchanged.'
    $('past').textContent = 'Choose an eligible draft to compare past requests.'
    return
  }
  column('possible', 'Draft', possible)
  $('starting').textContent = 'From entry ' + cursor + '. ' +
    (candidate?.examples ? 'The draft lets holders release each day and lets another member clear it after a confirmed departure. ' : '') +
    'This simulation leaves the record untouched.'
  const history = comparePast(env.step, view, possible.rule)
  const refused = history.filter(r => r.outcome.status === 'refused')
  $('past').textContent = history.length ?
    'The draft would refuse ' + refused.length + ' of ' + history.length + ' recorded booking requests.' +
    (refused.length ? ' The first difference is at entry ' + refused[0].at + '.' : '') :
    'No requests had been accepted at this point.'
}


function actText(row, i, brief) {
  if (!i) return brief ? 'Opened' : 'The library opened with a limit of ' + describe(row.rule) + '.'
  const [kind, day] = bytes(row.act), who = nameOf(row.who)
  if (brief) return row.adopted ? short(row.rule) : (kind === 2 ? '− ' : '') + days[day]
  const prior = describe(desk.read()[i - 1].rule)
  if (row.adopted) return who + ' changed the limit from ' + prior + ' to ' + describe(row.rule) + '. Every hold stayed in place.'
  return who + (kind === 1 ? ' reserved ' : ' released ') + days[day] + ' under the limit of ' + prior + '.'
}
function inspect(row) {
  const list = $('evidence')
  list.replaceChildren()
  function line(term, value, code = false) {
    const label = document.createElement('dt'), result = document.createElement('dd')
    label.textContent = term
    const span = document.createElement(code ? 'code' : 'span')
    span.textContent = value
    result.append(span)
    list.append(label, result)
  }
  if (cursor) {
    const prev = desk.read()[cursor - 1]
    const [member, admin, day] = bytes(row.facts).slice(32)
    line('Judged under', describe(prev.rule))
    line('Decision rule', env.hash(prev.rule), true)
    if (row.adopted) {
      const review = env.step(prev, row)
      line('Handover', review.examples + ' examples checked, with the clock withheld and on the booked day')
    }
    line('Request', nameOf(row.who) + ' · number ' + row.key + ' · reply ' + row.reply)
    line('Key', row.who, true)
    line('Owner observed', 'Member ' + member + (admin ? ' · admin' : '') + ' · ' + days[day])
  }
  line('Next turn', describe(row.rule))
  line('Active rule', env.hash(row.rule), true)
  line('Program', program(row.rule), true)
  line('Holds', heldBy(row, 1).map(n => days[n]).join(', ') || 'None')
  line('State digest', row.stateId, true)
  line('Receipt', row.head, true)
}
function go(i) {
  cursor = i
  render()
}
function render() {
  compare()
  const v = desk.read(), row = v[cursor]
  const track = $('track')
  track.replaceChildren()
  v.forEach((r, i) => {
    const step = button(actText(r, i, true), () => go(i))
    step.setAttribute('aria-label', 'Entry ' + i + '. ' + actText(r, i, false))
    if (i === cursor) step.setAttribute('aria-current', 'step')
    track.append(step)
  })
  const selected = track.children[cursor]
  track.scrollLeft += selected.getBoundingClientRect().left - track.getBoundingClientRect().left
    + (selected.offsetWidth - track.clientWidth) / 2
  const tag = document.createElement('strong')
  tag.textContent = 'Entry ' + cursor
  $('summary').replaceChildren(tag, '  ·  ' + actText(row, cursor, false))
  $('actions').replaceChildren()
  if (live()) {
    const mine = heldBy(row, 1)
    for (const day of [1, 2, 4, 5]) {
      const held = mine.includes(day)
      const act = intent(v, una, held ? release(day) : reserve(day))
      $('actions').append(button((held ? 'Release ' : 'Reserve ') + days[day], () => submit(act, 'response')))
    }
  } else {
    $('actions').append(button('Review only · Back to entry ' + (v.length - 1), () => go(v.length - 1)))
  }
  show($('response'), '')
  inspect(row)
}
function submit(request, target) {
  const result = desk.submit(request)
  if (result.status !== 'accepted') {
    const why = reasons[result.reason] || 'Review the latest entry first.'
    show($(target), 'Refused. ' + why + ' The record is unchanged.', 'no')
    return
  }
  show($('verified'), '')
  go(desk.read().length - 1)
  if (target === 'verdict') show($('verdict'), 'Adopted at entry ' + cursor + '. The new rule applies to the next request.', 'yes')
}
function replay() {
  const v = desk.read()
  const checked = example.reader().replay(record(v), pin(v))
  const report = over(checked, lendingClaims(pooledRule))
  if (report.verdict !== 'holds') {
    show($('verified'), 'Replay matched, but a claim failed at entry ' + report.at + '.', 'no')
    return
  }
  const count = new Set(checked.map(r => r.rule)).size
  show($('verified'), 'Verified all ' + checked.length + ' entries under ' + count +
    (count === 1 ? ' rule' : ' rules') + '. Every reply and state digest matched. The checks on existing holds passed.', 'yes')
}
function save() {
  const doc = source.cloneNode(true), view = desk.read()
  doc.querySelector('#archive').textContent = JSON.stringify({ record: record(view), receipt: pin(view) })
  const file = new Blob(['<!doctype html>\n', doc.outerHTML], { type: 'text/html' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(file)
  a.download = 'Library-entry-' + (view.length - 1) + '.html'
  a.click()
  setTimeout(() => URL.revokeObjectURL(a.href), 1000)
}
for (let n = 1; n <= 100; n++) $('limit').add(new Option(n, n))
for (const id of ['scope', 'limit', 'local', 'author', 'scenario']) $(id).onchange = compare
$('adopt').onclick = () => live() ? submit(proposal, 'verdict') : go(desk.read().length - 1)
$('track').onkeydown = e => {
  if (!['ArrowLeft', 'ArrowRight'].includes(e.key)) return
  e.preventDefault()
  go(Math.max(0, Math.min(desk.read().length - 1, cursor + (e.key === 'ArrowLeft' ? -1 : 1))))
  $('track').children[cursor].focus()
}
$('replay').onclick = replay
$('save').onclick = save
$('reset').onclick = () => reset(null)
try {
  reset(origin)
} catch (error) {
  show($('verified'), 'This copy could not be verified. ' + error.message, 'no')
  for (const control of document.querySelectorAll('button, select, input')) control.disabled = true
}
