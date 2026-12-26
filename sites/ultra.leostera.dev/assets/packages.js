// The generator supplies a usable directory before JS or the network.
const $ = selector => document.querySelector(selector)
const all = selector => [...document.querySelectorAll(selector)]
const query = $('#pkg-query'), source = $('.pkg-source select')
const tabs = all('[data-view]'), list = $('#packages')
const modules = all('#module-list .mod-row')
const alertBox = $('#pkg-alert')
let current = 'packages', pending = true
let entries = all('.pkg-entry')
const normal = text => text.toLowerCase().trim()
const url = () => new URL(location.href)
const element = (tag, text, className) => {
  const node = document.createElement(tag)
  if (text) node.textContent = text
  if (className) node.className = className
  return node
}

function detailURL(name) {
  const link = new URL('/packages/', location.origin)
  link.searchParams.set('package', name)
  return link
}

function connect(entry) {
  const link = element('a', 'Permalink')
  link.href = detailURL(entry.dataset.path)
  entry.querySelector('.pkg-links').append(link)
  entry.querySelector('.pkg-copy').hidden = false
  entry.addEventListener('toggle', () => {
    if (entry.hidden || current !== "packages") return
    const name = entry.dataset.path
    const selected = url().searchParams.get('package')
    if (entry.open) {
      for (const item of entries) if (item !== entry) item.open = false
      if (selected !== name) writeState(name, true)
    } else if (selected === name) writeState('')
  })
}

function writeState(name = '', push = false) {
  const next = url()
  next.search = ''
  if (query.value.trim()) next.searchParams.set('q', query.value.trim())
  if (current === 'modules') next.searchParams.set('view', current)
  else if (source.value) next.searchParams.set('source', source.value)
  if (name) next.searchParams.set('package', name)
  if (next.href !== location.href) history[push ? 'pushState' : 'replaceState'](null, '', next)
}

function view(selectName = '', restore = false) {
  const words = normal(query.value).split(/\s+/)
  const matches = value => words.every(word => value.includes(word))
  const showing = current === 'packages'
  list.hidden = !showing
  $('#modules').hidden = showing
  $('.pkg-source').hidden = !showing
  let np = 0, nm = 0, found = false
  for (const row of entries) {
    const visible = (!source.value || row.dataset.origin === source.value) && matches(normal(row.querySelector('summary').textContent + ' ' + row.dataset.path))
    row.hidden = !visible
    if (visible) np++
    const selected = visible && showing && row.dataset.path === selectName
    if (row.open !== selected) row.open = selected
    if (selected) {
      found = true
      if (restore) row.scrollIntoView({block:'nearest'})
    }
  }
  for (const row of modules) {
    row.hidden = !matches(normal(row.firstElementChild.textContent))
    if (!row.hidden) nm++
  }
  const counts = [np, nm]
  tabs.forEach((tab, i) => {
    tab.setAttribute('aria-pressed', String(tab.dataset.view === current))
    tab.querySelector('span').textContent = counts[i]
  })
  const count = showing ? np : nm
  $('#pkg-count').textContent = count + ' ' + current
  const nothing = !count || (selectName && !found)
  const empty = $('#pkg-empty')
  empty.hidden = !nothing
  if (nothing) {
    const waiting = pending && showing && (selectName || source.value === 'Registry')
    empty.querySelector('h2').textContent = waiting ? 'Looking up packages…' :
      selectName ? 'Package unavailable' : showing && !query.value && source.value === 'Registry' ? 'No public packages indexed yet' : 'No matching ' + current
    empty.querySelector('button').hidden = Boolean(waiting)
    const suggest = $('#pkg-suggest')
    suggest.hidden = Boolean(waiting || selectName || !query.value || !(showing ? nm : np))
    suggest.textContent = showing ? 'Show matching modules' : 'Show matching packages'
  }
  if (!restore) writeState(selectName)
}

function restore() {
  const p = url().searchParams
  query.value = p.get('q') || ''
  source.value = p.get('source') || ''
  if (source.selectedIndex < 0) source.selectedIndex = 0
  current = p.get('view') === 'modules' ? 'modules' : 'packages'
  view(p.get('package') || '', true)
}
const suggest = element('button','','pkg-suggest')
suggest.id = 'pkg-suggest'
suggest.hidden = true
suggest.onclick = () => tabs[current === 'packages' ? 1 : 0].click()
$('#pkg-empty').append(suggest)
query.oninput = () => view()
source.onchange = () => view()
for (const tab of tabs) tab.onclick = () => {
  current = tab.dataset.view
  if (current === 'modules') source.value = ''
  view()
}
$('#pkg-empty button').onclick = () => {
  query.value = ''
  source.value = ''
  view()
  query.focus()
}
addEventListener('popstate', restore)
document.addEventListener('keydown', event => {
  if (event.altKey || event.metaKey || event.ctrlKey || event.isComposing) return
  if (event.key === '/' && !event.target.closest('input,select,textarea,[contenteditable]')) {
    event.preventDefault()
    query.select()
  }
  if (event.key === 'Escape' && document.activeElement === query) {
    event.preventDefault()
    if (query.value) { query.value = ''; view() }
    else query.blur()
  }
  if ((event.key === 'Enter' || event.key === 'ArrowDown') && event.target === query) {
    const next = current === 'packages' ? $('#packages details:not([hidden]) summary') : $('#modules .mod-row:not([hidden]) button')
    if (next) {
      event.preventDefault()
      next.focus()
      if (event.key === 'Enter' && current === 'packages') next.parentElement.open = true
    }
  }
})

for (const item of entries) connect(item)
for (const row of modules) {
  const copy = element('button', 'Copy', 'pkg-copy')
  copy.setAttribute('aria-label','Copy ' + row.firstElementChild.textContent)
  row.lastElementChild.before(copy)
}
const hints = new WeakMap()
$('.registry').addEventListener('click', async event => {
  const button = event.target.closest('.pkg-copy')
  if (!button) return
  const code = button.parentElement.querySelector('code')
  clearTimeout(hints.get(button))
  try {
    await navigator.clipboard.writeText(code.textContent)
    button.textContent = 'Copied'
    $('#pkg-count').textContent = 'Copied ' + code.textContent
  } catch {
    const range = document.createRange()
    range.selectNodeContents(code)
    getSelection().removeAllRanges()
    getSelection().addRange(range)
    button.textContent = 'Selected'
    $('#pkg-count').textContent = 'Copy the selected text with your keyboard.'
  }
  hints.set(button, setTimeout(() => {button.textContent = 'Copy'}, 1800))
})

// Never turn supplied HTML or unvalidated shell arguments into UI.
const modulePath = /^(?:[a-z0-9][a-z0-9.-]*\/)(?:[a-zA-Z0-9_][a-zA-Z0-9._-]*\/)*[a-zA-Z0-9_][a-zA-Z0-9._-]*$/
const tag = /^v\d+\.\d+(?:\.\d+)?(?:-[a-zA-Z0-9.-]+)?$/
function remoteEntry(name, versions) {
  const row = element('details', '', 'pkg-entry')
  row.dataset.origin = 'Registry'
  row.dataset.path = name
  const summary = element('summary')
  const icon = $('.pkg-entry .pkg-icon').cloneNode(true)
  const label = element('span', '', 'identity')
  const title = element('span', name + ' ', 'pkg-title')
  const version = element('small'), description = element('span', '', 'summary'), platforms = element('span')
  title.append(version)
  label.append(title, description)
  summary.append(icon, label, element('span', 'Registry'), platforms, element('i'))
  const body = element('div','','pkg-body'), left = element('div'), kv = element('dl')
  const block = element('div','','pkg-sample'), line = element('div'), code = element('code')
  line.append(code, element('button','Copy','pkg-copy'))
  const hint = element('span', 'This command needs the ')
  const install = element('a', 'CLI built from main')
  install.href = 'https://github.com/leostera/ultralang#bootstrapping-from-source'
  hint.append(install, '. Ultra v0.89 lacks package commands.')
  block.append(hint, line)
  const links = element('div','','pkg-links')
  const picker = element('select')
  picker.setAttribute('aria-label', 'Version of ' + name)
  for (const key of versions.keys()) picker.add(new Option(key, key))
  if (versions.size > 1) links.append(picker)
  const host = name.split('/')[0]
  if (['github.com','codeberg.org','gitlab.com'].includes(host)) {
    const sourceLink = element('a', 'Source ↗')
    sourceLink.href = 'https://' + name
    links.append(sourceLink)
  }
  function render() {
    const record = versions.get(picker.value)
    version.textContent = record.version
    code.textContent = 'ultra get ' + name + '@' + record.version
    description.textContent = record.description || ''
    platforms.textContent = record.targets?.length && !record.targets.includes('all') ? record.targets.join(', ') : 'All targets'
    kv.replaceChildren()
    if (record.ultra) kv.append(element('dt','Requires Ultra'), element('dd',record.ultra))
    if (record.timestamp) kv.append(element('dt','Indexed'),element('dd',record.timestamp.slice(0,10)))
    for (const [dep, constraint] of Object.entries(record.requires || {})) {
      const a = element('a', dep)
      a.href = detailURL(dep)
      const item = element('dd')
      item.append(a, ' ' + constraint)
      kv.append(element('dt','Dependency'), item)
    }
  }
  picker.onchange = render
  render()
  left.append(block,links)
  body.append(left,kv)
  row.append(summary,body)
  connect(row)
  return row
}

async function discover() {
  pending = true
  alertBox.hidden = true
  const remote = new Map(), cursors = new Set()
  let cursor
  try {
    do {
      const headers = cursor ? {'X-Ultra-Cursor':cursor} : {}
      const result = await fetch('/pkg/catalog', {headers,signal:AbortSignal.timeout(10000)})
      if (!result.ok) throw Error('Unavailable')
      const page = await result.json()
      if (!Array.isArray(page.packages)) throw Error('Invalid response')
      for (const item of page.packages) {
        if (typeof item.path !== 'string' || !modulePath.test(item.path) || !tag.test(item.version)) continue
        if (!remote.has(item.path)) remote.set(item.path, new Map())
        remote.get(item.path).set(item.version, item)
      }
      cursor = page.next
      if (cursor && (typeof cursor !== 'string' || cursors.has(cursor))) throw Error('Invalid cursor')
      cursors.add(cursor)
    } while (cursor)
    const known = new Set(entries.map(row => row.dataset.path))
    const byTag = (a,b) => {
      const [left] = a[0].split('-'), [right] = b[0].split('-')
      // Match the proxy's preference for a stable release, even when
      // a newer prerelease of another major version has been indexed.
      return Number(a[0].includes('-')) - Number(b[0].includes('-')) ||
        right.localeCompare(left, 'en', {numeric:true}) ||
        b[0].localeCompare(a[0], 'en', {numeric:true})
    }
    for (const name of [...remote.keys()].sort()) {
      if (!known.has(name)) list.append(remoteEntry(name, new Map([...remote.get(name)].sort(byTag))))
    }
    entries = all('.pkg-entry')
  } catch {
    const retry = element('button','Retry')
    retry.onclick = discover
    alertBox.replaceChildren('Public registry unavailable. Bundled and workspace packages are still listed. ',retry)
    alertBox.hidden = false
  } finally {
    pending = false
    view(url().searchParams.get('package') || '', true)
  }
}

$('.pkg-tools').hidden = $('.pkg-tabs').hidden = false
restore()
discover()
import('./parcel.js').catch(() => { document.getElementById('motion').hidden = true })
