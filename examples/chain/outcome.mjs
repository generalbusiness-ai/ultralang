// A rule runs in a private instance. Copy the complete decision across
// the boundary, independent of how an application represents bytes.
export function readDecision(x, d, read) {
  const code = Number(x.decision_code(d))
  const detail = x.decision_detail(d)
  if (code === 0 || code === -8) {
    const value = Number.isSafeInteger(Number(detail)) ? Number(detail) : detail
    return code === 0 ? { code, reason: value } : { code, question: value }
  }
  if (code !== 1) throw Error('Broken rule')
  const c = x.decision_change(d)
  if (!x.chain_recordable(c)) throw Error('Unrecordable decision')
  const next = x.effect_rule(c), sends = []
  for (let i = 0n; i < x.send_count(c); i++) {
    sends.push(Object.freeze({ to: read(x, x.send_to(c, i)), body: read(x, x.send_body(c, i)) }))
  }
  return { code, reply: detail, state: read(x, x.output_state(c)), sends: Object.freeze(sends),
    next: next ? read(x, next) : null }
}

// Only a live owner or a verifying reader needs to bind an acceptance
// to a turn. Binding records the outbox without delivering anything.
export function bindAcceptance(x, turn, { state, reply, sends, next }, put) {
  const d = x.accept_state(put(x, state), reply)
  if (next != null) x.adopt_rule(d, put(x, next))
  for (const { to, body } of sends) x.add_send(d, put(x, to), put(x, body))
  return x.chain_bind(turn, d)
}
