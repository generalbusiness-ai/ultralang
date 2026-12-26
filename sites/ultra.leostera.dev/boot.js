import { check, loadModule, instance, read, write } from './assets/wasm.js'

const $ = id => document.getElementById(id)
const all = selector => [...document.querySelectorAll(selector)]
const text = (id, value) => { $(id).textContent = value }
const press = (buttons, current) => buttons.forEach((b, i) => b.setAttribute('aria-pressed', i === current))
const publish = (id, model) => {
  $(id).model = model
  $(id).dispatchEvent(new Event('repaint'))
}
const ticks = ms => BigInt(Math.round(ms * 100))
const ready = name => all('#' + name + ' [disabled]').forEach(control => { control.disabled = false })
const editor = $('pg-editor')
const run = $('btn-pg-run')
const input = $('pg-args')
const presets = all('[data-preset-idx]')

// Keep a direct link to onboarding, with native dialog focus and Escape behavior.
const dialog = $('onboard')
function syncDialog() {
  if (location.hash === '#onboard') {
    if (!dialog.open) dialog.showModal()
  } else if (dialog.open) dialog.close()
}
if (typeof dialog.showModal === 'function') {
  for (const link of all('a[href="#onboard"]')) link.onclick = e => {
    if (e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return
    e.preventDefault()
    dialog.showModal()
  }
  dialog.onclick = e => { if (e.target === dialog) dialog.close() }
  dialog.querySelector('a').onclick = () => dialog.close()
  dialog.onclose = () => {
    if (location.hash === '#onboard') history.replaceState(null, '', location.pathname + location.search)
  }
  window.addEventListener('hashchange',syncDialog)
  syncDialog()
}

for (const button of all('.copy')) {
  const original = button.textContent
  const label = button.getAttribute('aria-label') || original
  let reset
  button.onclick = async () => {
    const source = $(button.dataset.copy)
    const value = source.value ?? source.plainText ?? source.textContent
    let copied = false
    try {
      await navigator.clipboard.writeText(value)
      copied = true
    } catch {
      const temp = document.createElement('textarea')
      temp.value = value
      temp.className = 'a11y'
      const parent = button.closest('dialog') || document.body
      parent.append(temp)
      temp.select()
      try { copied = document.execCommand('copy') } finally { temp.remove(); button.focus() }
    }
    clearTimeout(reset)
    button.textContent = copied ? 'Copied' : 'Copy failed'
    button.setAttribute('aria-label', button.textContent)
    reset = setTimeout(() => {
      button.textContent = original
      if (label !== original) button.setAttribute('aria-label', label)
      else button.removeAttribute('aria-label')
    }, 1800)
  }
}

function previewUpdate(module) {
  let sequence = 0
  async function update(action) {
    const seq = ++sequence
    const { ex, json } = await instance(module)
    if (seq !== sequence) return
    const next = json(ex.app_live_json, BigInt(action))
    const installed = next.waitlist >= 0
    const changeFocus = $('live').contains(document.activeElement)
    text('version', 'Version ' + (next.epoch + 1))
    text('sales-result', next.result)
    text('sales-details', next.sold + ' seats sold · ' + (installed ? next.waitlist + ' on the waitlist' : 'No waitlist'))
    $('sales-result').parentElement.className = 'live-response ' + (action === 1 ? 'is-alert' : action ? 'is-safe' : '')
    $('add-wait').hidden = $('cut-limit').hidden = installed
    $('revert').hidden = !installed
    if (changeFocus && action > 1) $(installed ? 'revert' : 'add-wait').focus({preventScroll:true})
    publish('sales', next)
  }
  $('cut-limit').onclick = () => update(1)
  $('add-wait').onclick = () => update(2)
  $('revert').onclick = () => update(3)
  return update(0).then(() => ready('live'))
}

function setCommands({ ex, json, call }) {
  const os = all('.os-btn')
  function selectOs(index) {
    ex.SET_OS(BigInt(index))
    const selected = ex.GET_OS()
    press(os, Number(selected))
    text('install-command', call(ex.app_install_cmd, selected))
    const link = $('install-help').querySelector('a')
    link.href = selected ? '/install.ps1' : '/install.sh'
    link.textContent = selected ? 'PowerShell script' : 'shell script'
  }
  os.forEach((b, i) => { b.onclick = () => selectOs(i) })
  selectOs(/Win/i.test(navigator.userAgentData?.platform || navigator.platform) ? 1 : 0)
  const menu = $('target-menu')
  for (let i = 0; i < 10; ++i) menu.add(new Option(json(ex.app_target_json, BigInt(i)).title, i))
  menu.onchange = () => {
    const i = menu.selectedIndex
    ex.SET_TARGET(BigInt(Math.floor(i / 5)), BigInt(i % 5))
    const target = json(ex.app_target_json, ex.GET_TARGET())
    text('target-cmd', target.cmd)
    text('target-desc', target.descHtml + ' Output format is ' + target.format + '.')
    publish('target-flow', target)
  }
  menu.onchange()
  ready('targets')
  ready('install')
}

async function tickets({ ex, json, call }, checker) {
  const buttons = [$('btn-spock-safe'), $('btn-spock-bug')]
  let seq = 0
  async function inspect(index) {
    const current = ++seq
    ex.SET_SPOCK(BigInt(index))
    const choice = ex.GET_SPOCK()
    press(buttons, Number(choice))
    const src = call(ex.app_spock_source, choice)
    const ck = await check(checker, src)
    if (seq !== current) return
    const result = json(ex.app_spock_result_json, choice, BigInt(ck.ok), BigInt(ck.states),
      BigInt(ck.ex), ticks(ck.ms), write(ex, ck.trace))
    $('spock-code').plainText = src
    $('spock-code').innerHTML = result.codeHtml
    $('spock-verdict-card').className = 'verdict-card ' + (result.isSafe ? 'is-safe' : 'is-alert')
    text('spock-verdict', result.verdict)
    text('spock-summary', result.summary)
    text('spock-raw', result.raw)
    publish('ticket-path', result)
  }
  buttons.forEach((b, i) => { b.onclick = () => inspect(i) })
  return inspect(0).then(() => ready('spock'))
}

async function salesTrace({ ex, json }) {
  const plot = $('trace-plot')
  if (!plot) return
  try {
    const response = await fetch('/assets/trace.json')
    if (!response.ok) throw Error('Could not load the trace.')
    publish('trace-plot', json(ex.app_sales_trace_json, write(ex, await response.text())))
  } catch {
    plot.hidden = true
  }
}

function simulation(module, app) {
  let seed = app.app_dst_seed(), seq = 0
  async function replay(batch) {
    const current = ++seq
    app.SET_DST_MODE(BigInt(batch))
    const { ex, json } = await instance(module)
    if (seq !== current) return
    const start = performance.now()
    const d = json(ex.app_dst_replay_json, app.GET_DST_MODE(), seed)
    seed = BigInt(d.nextSeed)
    text('dst-m-ms', (performance.now() - start).toFixed(2) + ' ms')
    $('dst-status').className = d.statusTone
    text('dst-status', d.status)
    for (const key of ['seed', 'shrink', 'digest']) text('dst-m-' + key, d[key + 'Str'])
    $('dst-callout').innerHTML = d.calloutHtml
    const template = document.createElement('template')
    template.innerHTML = d.stripHtml
    const cells = Array.from(template.content.querySelectorAll('.dst-cell'), cell => cell.classList[1])
    publish('events', { cells, label: d.stripLabel })
  }
  $('btn-dst-verify').onclick = () => replay(true)
  $('btn-dst-crash').onclick = () => replay(false)
  return replay(false).then(() => ready('dst'))
}

function result({ verdict = 'Output', res = 'Ready', log = '', tone = '', size = '', ms = '' } = {}) {
  $('pg-m-verdict').className = 'out-label ' + tone
  text('pg-m-verdict', verdict)
  text('pg-m-res', res)
  text('pg-log', log)
  text('pg-m-size', size)
  text('pg-ms', ms)
}

function evaluate(module, appModule, source, input, compute) {
  return new Promise((resolve, reject) => {
    const worker = new Worker('/assets/runner.js', { type:'module' })
    const stop = () => { clearTimeout(timer); worker.terminate() }
    const timer = setTimeout(() => {
      stop()
      reject(new Error('Stopped after 6 seconds. Check the loop or try a smaller input.'))
    }, 6000)
    worker.onerror = () => { stop(); reject(new Error('The browser could not start the compiler.')) }
    worker.onmessage = ({ data }) => {
      stop()
      if (data.error) reject(new Error(data.error))
      else resolve(data.result)
    }
    worker.postMessage({ module, appModule, source, input, compute })
  })
}

function playground(module, app, checker) {
  let compiler, revision = 0, running = false
  const scratch = app.ex.bytes_new(4096n)
  const sourceMode = source => app.ex.app_pg_mode(write(app.ex, source, scratch))
  function onEdit() {
    revision++
    const compute = sourceMode(editor.value) === 1n
    $('pg-args-wrap').hidden = !compute
    text('btn-pg-run', compute ? 'Run code' : 'Check rules')
    result({log: compute ? 'Run the function to see its return value.' : 'Check the model to see if the rules hold.'})
    publish('pg-colors', editor.value)
  }
  function preset(index) {
    app.ex.SET_PRESET(BigInt(index))
    const p = app.json(app.ex.app_preset_json, app.ex.GET_PRESET())
    press(presets, p.idx)
    editor.value = p.code
    editor.scrollTop = editor.scrollLeft = 0
    input.value = p.args
    $('pg-prompt').value = p.prompt
    text('pg-file-label', p.filename)
    text('pg-description', p.hint)
    onEdit()
  }
  async function verify() {
    const source = editor.value, args = input.value
    const mode = sourceMode(source)
    if (mode < 0n) throw new Error('Enter a function or state machine, or reset the example.')
    const compute = mode === 1n
    if (compute && !compiler) {
      result({res:'Loading compiler…'})
      compiler = loadModule('ultrac_compiler').catch(err => { compiler = null; throw err })
    }
    const c = await evaluate(await (compute ? compiler : checker), module, source, args, compute)
    const { ex, json } = await instance(module)
    const fmt = compute
      ? json(ex.app_format_pg_compute, BigInt(c.ok), BigInt(c.bytes), ticks(c.cMs), ticks(c.rMs), ticks(c.ms),
        write(ex, c.fn), write(ex, c.args), write(ex, c.res), write(ex, c.err))
      : json(ex.app_format_pg_state, BigInt(c.ok), BigInt(c.states), BigInt(c.ex), ticks(c.ms), write(ex, c.trace), write(ex, c.err))
    return { fmt, ok: fmt.ok, diag: c.trace || c.err || fmt.log }
  }

  async function execute(generate = false) {
    if (running) return
    run.disabled = $('btn-pg-ai').disabled = running = true
    let rev = revision, session
    try {
      result({res:generate ? 'Generating…' : 'Running…'})
      let request = $('pg-prompt').value.trim()
      if (generate) {
        const spec = app.call(app.ex.app_micro_spec)
        session = await generate.create(window.LanguageModel ?
          { initialPrompts:[{role:'system', content:spec}], expectedOutputs:[{type:'text',languages:['en']}] } : {systemPrompt:spec})
      }
      for (let attempt = 1; attempt <= 3; attempt++) {
        if (session) {
          const answer = await session.prompt(request + '\nReturn only valid UltraLang code.')
          if (revision !== rev) return
          editor.value = read(app.ex, app.ex.app_pg_draft(write(app.ex, answer, scratch)))
          onEdit()
          rev = revision
          text('pg-description', 'Generated on this device. Review the program and its inputs.')
          text('pg-file-label', 'generated.ultra')
          result({res:'Checking draft ' + attempt + '…'})
        }
        const { fmt, ok, diag } = await verify()
        if (revision !== rev) return
        if (ok || !session || attempt === 3) { result(fmt); break }
        request = 'Check failed. ' + diag + '\nCorrect the program.'
      }
    } catch (err) {
      if (revision === rev) result({ verdict:'Could not run', res:'Check the input', log:err.message, tone:'is-alert' })
    } finally {
      session?.destroy?.()
      run.disabled = $('btn-pg-ai').disabled = running = false
    }
  }

  presets.forEach((b, i) => { b.onclick = () => preset(i) })
  editor.oninput = input.oninput = onEdit
  $('btn-pg-reset').onclick = () => preset(Number(app.ex.GET_PRESET()))
  run.onclick = () => execute()
  editor.onkeydown = input.onkeydown = e => {
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey || e.target === input)) {
      e.preventDefault()
      run.click()
    }
  }
  preset(0)
  ready('playground')
  const lm = window.LanguageModel ?? window.ai?.languageModel
  if (lm) (async () => {
    const availability = lm.availability ? await lm.availability({expectedOutputs:[{type:'text',languages:['en']}]}) : (await lm.capabilities()).available
    if (!['available','readily','after-download','downloadable'].includes(availability)) return
    $('pg-ai-bar').classList.remove('is-hidden')
    text('pg-ai-tip', 'Draft an example on this device. Chrome may need to download a model first.')
    $('btn-pg-ai').onclick = () => execute(lm)
  })().catch(() => {}) // The local generation API is optional.
}

try {
  const module = await loadModule('app')
  const app = await instance(module)
  setCommands(app)
  const checker = loadModule('checker')
  playground(module, app, checker)
  await Promise.all([salesTrace(app), previewUpdate(module), simulation(module, app.ex), checker.then(ck => tickets(app, ck))])
} catch (error) {
  text('load-error', 'Some interactive examples could not start. Reload this page in a browser with WebAssembly enabled.')
  $('load-error').hidden = false
  text('spock-verdict','Checker unavailable')
  if (!$('dst-m-seed').textContent) text('dst-status','Simulator unavailable')
  console.warn(error)
}
