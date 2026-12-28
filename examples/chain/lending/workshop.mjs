import { environment, hex, ask, reserve, bind } from "./environment.mjs"

// Local fixtures. A real owner authenticates the key, reads membership
// at a known position and supplies a trusted clock. No secrets here.
export function workshop(owner, member, shared) {
  const archive = new Map()
  const reader = () => environment(owner, id => archive.get(id))
  const env = reader()
  const install = code => {
    const id = env.hash(code)
    archive.set(id, code)
    return id
  }
  const individual = install(member), pooled = install(shared)
  const name = text => env.hash(new TextEncoder().encode(text))
  const una = name('Una / phone'), laptop = name('Una / laptop')
  const vic = name('Vic / phone'), rita = name('Rita / phone')
  const members = new Map([[una, [1, 0]], [laptop, [1, 0]], [vic, [2, 0]], [rita, [3, 1]]])
  const observe = (who, today = 1, departed) => {
    const [member, role] = members.get(who) || [0, 0]
    const identity = (member === departed) ? [0, 0] : [member, role]
    return who + hex([...identity, today]) + (departed === undefined ? '' : hex([departed]))
  }
  function begin() {
    const origin = env.open(name('The workshop drill'), bind(individual, 4))
    const desk = env.library(origin, who => observe(who))
    for (const day of [1, 2, 4]) {
      const result = desk.submit(ask(desk.read(), una, day, reserve(day)))
      if (result.status !== 'accepted') throw Error('Opening reservation failed')
    }
    return desk
  }
  return { env, reader, archive, individual, pooled, una, laptop, vic, rita, observe, begin }
}
