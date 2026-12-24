// Package a single offline page from two native Ultra build outputs.
import { readFileSync, writeFileSync } from 'node:fs'
const [app, compiler, out] = process.argv.slice(2)
const read = file => readFileSync(new URL(file, import.meta.url), 'utf8')
const bundle = {
  style: read('style.css'),
  host: [read('../outcome.mjs'), read('host.mjs')].join('\n').replace(/^import .*$/gm, '').replace(/^export /gm, ''),
  view: read('page.js'),
  app: readFileSync(app).toString('base64'),
  compiler: readFileSync(compiler).toString('base64'),
  sources: JSON.stringify(['two', 'three', 'door'].map(name => read('../models/' + name + '.ultra')))
    .replaceAll('<', '\\u003c')
}
const html = read('page.html').replace(/@@(\w+)@@/g, (_, name) => bundle[name])
writeFileSync(out, html, { flag: 'wx' })
