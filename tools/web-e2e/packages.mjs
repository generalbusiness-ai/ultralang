// Serve sites/ultra.leostera.dev at a loopback origin, then run
// node tools/web-e2e/packages.mjs --origin http://127.0.0.1:8000
// Optional flags are --chrome, --playwright and --stills.
import assert from 'node:assert/strict'
import {createRequire} from 'node:module'
import {mkdir} from 'node:fs/promises'
import {join} from 'node:path'

import {parseArgs} from 'node:util'
const {values} = parseArgs({options:{
  origin: {type:'string'}, playwright: {type:'string'}, chrome: {type:'string'}, stills: {type:'string'},
}})
const {chromium} = createRequire(import.meta.url)(values.playwright || 'playwright')
const base = new URL(values.origin || 'http://127.0.0.1:8000')
assert(['127.0.0.1', 'localhost'].includes(base.hostname), 'Use the locally served site')
const {chrome:CHROME, stills:PACKAGE_STILLS} = values
const name = 'github.com/Acme/Lighting'
const longName = 'gitlab.com/another/' + 'very-long-package-name-'.repeat(5) + 'tools'
const description = 'Point lights, shadows and <em>fog</em> & reflections'
const published = {
  path: name, version: 'v1.10.0', description, ultra: '>=0.90',
  targets: ['wasm'], requires: {'ultralang/cf': 'v0.90'}, timestamp: '2026-06-01T00:00:00.000Z',
}
const older = {...published, version: 'v1.9.0', description: 'Simple shadows', targets: ['all']}
const pages = new Map([
  ['', {packages: [older, {...published, path: 'ultralang/UltraEngine'}], next: 'opaque+2='}],
  ['opaque+2=', {packages: [], next: 'opaque/3='}],
  ['opaque/3=', {packages: [
    published, {...published, version:'v1.10.0-rc.1'}, older,
    {...published, version:'v2.0.0-beta.1',description:'Preview only'},
    {...published, path:longName, description:'Geometry tools'},
  ], next: null}],
])

const browser = await chromium.launch({
  ...(CHROME ? {executablePath:CHROME} : {channel:'chrome'}),
  chromiumSandbox:true, headless:true,
  args:['--disable-background-networking', '--disable-component-update', '--disable-sync',
    '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost'],
})
const seen = []
const errors = []
const pkg = (page, path) => page.locator(`.pkg-entry[data-path="${path}"]`)
const nav = page => page.getByRole('navigation',{name:'Main'}).getByRole('link',{name:'Packages'})
const search = page => page.getByRole('searchbox')
const source = page => page.getByRole('combobox',{name:'Package source'})
const visiblePackages = page => page.locator('.pkg-entry:visible')
const linkTo = path => '/packages/?package=' + encodeURIComponent(path)

async function visit(opts = {}, respond = cursor => pages.get(cursor)) {
  const page = await browser.newPage({
    baseURL:base.origin, viewport:{width:1280,height:850}, serviceWorkers:'block', reducedMotion:'reduce', ...opts,
  })
  page.setDefaultTimeout(6000)
  page.on('pageerror', error => errors.push(error.message))
  await page.route('**/*', route => {
    const request = route.request()
    const url = new URL(request.url())
    if (url.origin !== base.origin) return route.abort()
    if (url.pathname !== '/pkg/catalog') return route.continue()
    if (request.method() !== 'GET' || url.search) errors.push('Invalid catalog request ' + request.url())
    const cursor = request.headers()['x-ultra-cursor'] || ''
    seen.push(cursor)
    const page = respond(cursor)
    if (page === null) return route.abort('internetdisconnected')
    if (!page) return route.fulfill({status:400})
    return route.fulfill({json:page})
  })
  return page
}

async function checkLayout(page, label) {
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
  assert(overflow <= 1, label + ' overflows by ' + overflow + 'px')
  if (PACKAGE_STILLS) await page.screenshot({path:join(PACKAGE_STILLS, label + '.png')})
}

async function browse() {
  const p = await visit()
  await p.context().grantPermissions(['clipboard-read','clipboard-write'],{origin:base.origin})
  await p.goto('/packages/')
  const subject = pkg(p, name)
  await subject.waitFor()
  assert.deepEqual(seen, [...pages.keys()])
  assert.equal(await nav(p).getAttribute('aria-current'), 'page')
  assert.equal(await pkg(p,'ultralang/UltraEngine').getAttribute('data-origin'), 'Workspace')
  assert.equal(await subject.locator('summary small').innerText(), published.version)
  assert.equal(await subject.locator('.summary').textContent(), description)
  assert.equal(await subject.locator('em').count(), 0)
  await source(p).selectOption('Registry')
  assert.equal(await visiblePackages(p).count(), 2)
  await search(p).fill('SHADOWS   light')
  assert.equal(await visiblePackages(p).count(), 1)
  await search(p).press('Enter')
  await p.waitForURL(url => url.searchParams.get('package') === name)
  const instructions = subject.getByRole('link',{name:'CLI built from main'})
  assert.equal(await instructions.getAttribute('href'), 'https://github.com/leostera/ultralang#bootstrapping-from-source')
  await subject.getByText(/Ultra v0\.89 lacks package commands/).waitFor()
  const picker = subject.getByRole('combobox')
  assert.deepEqual(await picker.locator('option').allTextContents(), ['v1.10.0','v1.9.0','v2.0.0-beta.1','v1.10.0-rc.1'])
  await picker.selectOption(older.version)
  const command = 'ultra get ' + name + '@' + older.version
  assert.equal(await subject.locator('code').innerText(), command)
  assert.equal(await subject.locator('.summary').innerText(), older.description)
  await subject.getByRole('button',{name:'Copy'}).click()
  await subject.getByText('Copied',{exact:true}).waitFor()
  assert.equal(await p.evaluate(() => navigator.clipboard.readText()), command)
  await checkLayout(p,'registry-desktop')
  await p.goBack()
  assert.equal(await subject.evaluate(e => e.open), false)
  assert.equal(await search(p).inputValue(), 'SHADOWS   light')
  assert.equal(await source(p).inputValue(), 'Registry')
  await p.goForward()
  await subject.locator('code').waitFor()
  await p.goto(linkTo(name))
  await subject.locator('code').waitFor()
  assert.equal(await subject.getByRole('link',{name:'Permalink'}).getAttribute('href'), new URL(linkTo(name),base).href)
  await subject.getByRole('link',{name:'ultralang/cf'}).click()
  await pkg(p,'ultralang/cf').locator('code').waitFor()
  await p.goBack()
  await subject.locator('code').waitFor()

  await p.keyboard.press('/')
  await search(p).pressSequentially('std/math')
  await p.getByRole('button',{name:/^Modules/}).click()
  await p.getByRole('button',{name:'Copy use std/math',exact:true}).click()
  await p.getByText('Copied',{exact:true}).waitFor()
  assert.equal(await p.evaluate(() => navigator.clipboard.readText()), 'use std/math')
  await search(p).fill('nonexistent-module-8102')
  await p.getByRole('button',{name:'Clear filters'}).click()
  assert.equal(await search(p).inputValue(), '')
  assert.equal(await p.locator('[data-view=modules]').getAttribute('aria-pressed'), 'true')
  await p.close()
}

async function retry() {
  let online = false
  const p = await visit({},cursor => !online && cursor ? null : pages.get(cursor))
  await p.goto(linkTo(name))
  const retryButton = p.getByRole('button',{name:'Retry'})
  await retryButton.waitFor()
  assert.equal(await p.locator('.pkg-entry[data-origin=Registry]').count(), 0)
  assert(await pkg(p,'std').isVisible())
  online = true
  await retryButton.click()
  await pkg(p,name).locator('code').waitFor()
  assert.equal(await p.locator('#pkg-alert').isVisible(), false)
  await p.close()
}

async function empty() {
  const p = await visit({},() => ({packages:[],next:null}))
  await p.goto('/packages/?source=Registry')
  await p.getByRole('heading',{name:'No public packages indexed yet'}).waitFor()
  await p.getByRole('button',{name:'Clear filters'}).click()
  assert(await pkg(p,'std').isVisible())
  assert(await pkg(p,'ultralang/UltraStudio').isVisible())
  await p.close()
}

async function mobile() {
  const p = await visit({viewport:{width:390,height:844},isMobile:true,hasTouch:true})
  await p.goto('/packages/')
  await pkg(p,longName).waitFor()
  await source(p).selectOption('Registry')
  await pkg(p,longName).locator('summary').tap()
  await pkg(p,longName).locator('code').waitFor()
  await checkLayout(p,'registry-mobile')
  await p.setViewportSize({width:320,height:640})
  await checkLayout(p,'registry-narrow')
  await search(p).fill('Acme')
  assert.equal(await visiblePackages(p).count(), 1)
  await pkg(p,name).locator('summary').tap()
  await pkg(p,name).getByRole('combobox').selectOption(older.version)
  assert.equal(await pkg(p,name).locator('code').innerText(),'ultra get ' + name + '@' + older.version)
  await checkLayout(p,'registry-version')
  await p.close()
}

async function staticDirectory() {
  const p = await visit({javaScriptEnabled:false})
  await p.goto('/packages/')
  assert.equal(await search(p).count(), 0)
  const studio = pkg(p,'ultralang/UltraStudio')
  await studio.locator('summary').click()
  await studio.getByRole('link',{name:'ultralang/UltraEngine'}).waitFor()
  const engine = pkg(p,'ultralang/UltraEngine')
  await engine.locator('summary').click()
  assert.equal(await engine.locator('code').innerText(), 'use UltraEngine')
  await p.close()
}

async function navigation() {
  const p = await visit()
  for (const section of ['/','/examples/','/benchmark/','/changelog/']) {
    await p.goto(section,{waitUntil:'domcontentloaded'})
    assert.equal(await nav(p).getAttribute('href'), '/packages/', section)
    await nav(p).click()
    await p.waitForURL('**/packages/')
    await search(p).waitFor()
  }
  await p.setViewportSize({width:390,height:844})
  await p.goto('/')
  await nav(p).click()
  await search(p).waitFor()
  await checkLayout(p,'registry-home-mobile')
  await p.close()
}

try {
  if (PACKAGE_STILLS) await mkdir(PACKAGE_STILLS,{recursive:true})
  for (const test of [browse,retry,empty,mobile,staticDirectory,navigation]) {
    await test()
    assert.deepEqual(errors,[])
    console.log('PASS', test.name)
  }
} finally {
  await browser.close()
}
