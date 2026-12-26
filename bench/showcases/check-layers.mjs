// Keep leaf imports narrow as the engine grows. Run from any directory.
import assert from 'node:assert/strict'
import {existsSync, readFileSync, readdirSync} from 'node:fs'
import {join, posix} from 'node:path'
import {fileURLToPath} from 'node:url'

const root = fileURLToPath(new URL('../../pkg/UltraEngine/', import.meta.url))
const allowed = {
  core: [],
  runtime: ['core','animation','world','render','physics','assets','audio','effects','navigation'],
  audio: ['core'],
  film: ['animation','runtime','audio'],
  effects: ['core','world'],
  navigation: ['core'],
  world: ['core'],
  animation: ['core','world'],
  physics: ['core'],
  assets: ['render'],
  render: ['core', 'world']
}
const files = readdirSync(root, {recursive:true})
  .filter(file => file.endsWith('.ultra'))
  .map(file => file.replaceAll('\\', '/'))
const active = new Set()
const complete = new Set()

function resolve(from, spec) {
  const to = spec.startsWith('UltraEngine/')
    ? spec.slice('UltraEngine/'.length)
    : posix.join(posix.dirname(from), spec)
  assert(!to.startsWith('../') && !to.startsWith('/'), from + ' leaves the engine tree')
  const dest = existsSync(join(root, to + '.ultra')) ? to + '.ultra' : to + '/lib.ultra'
  assert(files.includes(dest), from + ' cannot resolve ' + spec)
  return dest
}

// Native Metal encoders depend on the host runtime. Keep them opt-in so
// importing the portable engine cannot pull native FFI into browser builds.
const metalHosts = ['render/metal/commands.ultra', 'render/metal/raster/lib.ultra']

function visit(file) {
  if (complete.has(file)) return
  assert(!active.has(file), 'Import cycle: ' + [...active, file].join(' -> '))
  active.add(file)
  const source = readFileSync(join(root, file), 'utf8')
  const [layer, group] = file.split('/')
  for (const [, spec] of source.matchAll(/^\s*use\s+([^\s]+)/gm)) {
    if (spec === 'std/utf8' && file === 'assets/pak/lib.ultra') continue
    if (spec === 'std/gpu/metal' && metalHosts.includes(file)) continue
    if (spec === 'std/float64' && ['film/cinema/model.ultra', 'animation/time/lib.ultra', 'audio/foley/lib.ultra'].includes(file)) continue
    const dest = resolve(file, spec)
    const target = dest.split('/')[0]
    if (file !== 'lib.ultra') {
      assert(Object.hasOwn(allowed, layer), 'Undeclared engine library ' + layer)
      assert(layer === target || allowed[layer].includes(target), file + ' imports ' + dest)
      if (layer === 'runtime' && group === 'input') {
        assert(target === 'core' || dest.startsWith('runtime/input/'), file + ' pulls play into input')
      }
      if (layer === 'assets' && target === 'render') {
        assert(dest === 'render/mesh/data.ultra' || dest === 'render/material/texture.ultra', file + ' depends on a renderer')
      }
      if (layer === 'render' && group === 'scene') {
        assert(!dest.startsWith('render/hud/'), file + ' depends on the fixed HUD')
      }
    }
    visit(dest)
  }
  active.delete(file)
  complete.add(file)
}

visit('lib.ultra')
for (const entry of metalHosts) {
  assert(!complete.has(entry), 'Portable engine imports native Metal module ' + entry)
}
visit('render/metal/native.ultra')
assert.deepEqual([...complete].sort(), files.sort(), 'An engine module is missing from the package')
console.log('Verified dependencies of ' + complete.size + ' UltraEngine modules')
