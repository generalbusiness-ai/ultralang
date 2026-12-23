import { loadModule } from './wasm.js'

const examples = {
  ultrac: {
    intro: 'Edit the function or input. The browser runs the WebAssembly that ultrac builds.',
    run: 'Compile and run',
    fields: [
      ['source', 'Source · math.ultra', 'io square (n:i64) -> i64 # @effects(pure)\n  return n * n', 4],
      ['args', 'Function input', '12']
    ]
  },
  ultra: {
    intro: 'The booth has two seats. Change the guard from < to <= and see which sale breaks the rule.',
    run: 'Check rules',
    fields: [['source', 'Source · tickets.ultra', `state TicketBooth
reg sold 0..3 0
inv capacity expr sold <= 2

tx SELL () # @effects(state)
  guard sold < 2
  sold += 1`, 8]]
  },
  ultraboot: {
    intro: 'Check a module with the bootstrapper’s format validator. Try a truncated file. A full compiler rebuild requires the native toolchain.',
    run: 'Validate file',
    fields: [
      ['artifact', 'Module', [['ultrahttp_actors', 'UltraHTTP · Wasm'], ['ultra', 'UltraCLI · WASI'], ['ultraboot', 'UltraBoot · Wasm']]],
      ['variant', 'File contents', [['whole', 'Complete file'], ['truncated', 'Only the first six bytes']]]
    ]
  },
  ultrahttp_actors: {
    intro: 'Pass an HTTP request to the server’s parser and router in memory. No server starts or receives your data.',
    run: 'Run request',
    fields: [
      ['route', 'Request', ['POST /echo', 'GET /health', 'GET /stats', 'GET /missing']],
      ['body', 'Request body', 'Hello from UltraLang', 3, ['route', 'POST /echo']]
    ]
  },
  ultrakv_otp: {
    intro: 'Store a number, stop one node and read the key after recovery. All three nodes run in memory.',
    run: 'Run recovery',
    fields: [
      ['key', 'Key', 'seats'], ['value', 'Value', '42'],
      ['node', 'Node to stop', [['1', 'Node 1'], ['0', 'Node 0'], ['2', 'Node 2']]]
    ]
  }
}

function add(parent, tag, text) {
  const child = document.createElement(tag)
  if (text) child.textContent = text
  parent.append(child)
  return child
}

function makeInput(parent, [name, title, initial, rows]) {
  const label = add(parent, 'label', title)
  const field = add(label, Array.isArray(initial) ? 'select' : rows ? 'textarea' : 'input')
  field.name = name
  if (Array.isArray(initial)) {
    for (const option of initial) {
      const [value, text] = Array.isArray(option) ? option : [option, option]
      field.add(new Option(text, value))
    }
  } else {
    field.defaultValue = initial
    field.maxLength = rows ? 12288 : 160
    field.spellcheck = false
    field.autocapitalize = 'off'
    field.autocomplete = 'off'
    if (rows) field.rows = rows
  }
  return field
}

// Terminate the worker after each result. A non-terminating user function
// can never tie up the page or leave state behind for the next run.
function execute(module, slug, fields, signal) {
  return new Promise((resolve, reject) => {
    const task = new Worker(new URL('./tools-worker.js', import.meta.url), { type: 'module' })
    function finish(callback, result) {
      signal.onabort = null
      clearTimeout(timeout)
      task.terminate()
      callback(result)
    }
    const timeout = setTimeout(() => finish(reject, Error('The run timed out. Try a smaller example.')), 8000)
    signal.onabort = () => finish(reject, Error('Cancelled.'))
    task.onerror = () => finish(reject, Error('The browser could not start the worker.'))
    task.onmessage = event => finish(resolve, event.data)
    task.postMessage({ module, slug, fields })
  })
}

export async function mount(root, slug) {
  const example = examples[slug]
  if (!example) throw Error('Unknown tool.')
  root.classList.add('tools-live', 'ex-console')
  root.replaceChildren()
  add(root, 'p', example.intro)
  const form = add(root, 'form')
  const controls = add(form, 'div')
  controls.className = 'tool-fields ex-fields'
  const fields = Object.fromEntries(example.fields.map(spec => [spec[0], makeInput(controls, spec)]))
  const actions = add(form, 'div')
  actions.className = 'tool-controls ex-buttons'
  const run = add(actions, 'button', example.run)
  run.type = 'submit'
  run.className = 'ex-run'
  const reset = add(actions, 'button', 'Reset')
  reset.type = 'reset'
  const result = add(root, 'div')
  result.className = 'tool-result ex-result'
  const heading = add(result, 'div')
  heading.className = 'ex-result-head'
  add(heading, 'h3', 'Output')
  const summary = add(heading, 'span')
  summary.setAttribute('role', 'status')
  const output = add(result, 'pre')
  output.tabIndex = 0
  output.setAttribute('aria-label', 'Program output')
  const save = add(result, 'button', 'Download math.wasm')
  save.type = 'button'
  save.className = 'ex-download'
  const details = add(result, 'details')
  add(details, 'summary', 'HTTP exchanges')
  const raw = add(details, 'pre')
  raw.tabIndex = 0
  const command = add(result, 'code')
  command.className = 'ex-invoke'
  let compiled, artifact, active

  function sync() {
    for (const [name, , , , showWhen] of example.fields) {
      if (showWhen) fields[name].parentElement.hidden = fields[showWhen[0]].value !== showWhen[1]
    }
    artifact = null
    save.hidden = true
  }
  function show({ summary: title, output: text, failed, wasm, exchanges, invocation }) {
    root.classList.toggle('ex-error', !!failed)
    details.hidden = !exchanges
    raw.textContent = exchanges || ''
    command.textContent = invocation || ''
    summary.textContent = title
    output.textContent = text || ''
    output.hidden = !text
    artifact = wasm
    save.hidden = !artifact
  }
  async function launch() {
    active?.abort()
    active = new AbortController()
    const {signal} = active
    const data = Object.fromEntries(new FormData(form))
    sync()
    run.disabled = true
    show({ summary: compiled ? 'Running…' : 'Loading WebAssembly…' })
    try {
      if (!compiled) compiled = loadModule('examples/' + slug).catch(error => { compiled = null; throw error })
      const module = await compiled
      if (signal.aborted) return
      const outcome = await execute(module, slug, data, signal)
      if (!signal.aborted) show(outcome)
    } catch (error) {
      if (!signal.aborted) show({ failed: true, summary: 'Could not run', output: error.message })
    } finally {
      if (!signal.aborted) run.disabled = false
    }
  }
  form.oninput = () => {
    active?.abort()
    run.disabled = false
    sync()
    show({ summary: 'Run again to see the changes.' })
  }
  form.onsubmit = event => { event.preventDefault(); launch() }
  form.onkeydown = event => {
    if ((event.ctrlKey || event.metaKey) && event.key === 'Enter' && !run.disabled) {
      event.preventDefault()
      launch()
    }
  }
  reset.onclick = event => {
    event.preventDefault()
    form.reset()
    launch()
  }
  save.onclick = () => {
    if (!artifact) return
    const link = document.createElement('a')
    link.href = URL.createObjectURL(new Blob([artifact], { type: 'application/wasm' }))
    link.download = 'math.wasm'
    link.click()
    setTimeout(() => URL.revokeObjectURL(link.href), 1000)
  }
  await launch()
}
