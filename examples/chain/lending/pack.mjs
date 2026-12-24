import { readFileSync, writeFileSync } from 'node:fs'
const folder = process.argv[2]
const read = name => readFileSync(new URL(name, import.meta.url), 'utf8')
const moduleText = name => read(name + '.mjs').replace(/^import .*$/gm, '').replace(/^export /gm, '')
const program = name => readFileSync(folder + '/' + name + '.wasm').toString('base64')
const contents = {
  style: read('style.css'), page: read('page.js'),
  host: moduleText('../outcome') + '\n' + moduleText('environment'), fixtures: moduleText('workshop'), study: moduleText('study'),
  owner: program('owner'), member: program('member'), shared: program('shared')
}
const html = read('page.html').replace(/@@(\w+)@@/g, (_, key) => contents[key])
writeFileSync(folder + '/Library.html', html, { flag: 'wx' })
