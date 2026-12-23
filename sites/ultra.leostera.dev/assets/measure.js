import { col, row, solveLayout } from './cosmic.js'
import { ruler, instrument, flow } from './bench-scenes.js'

// Named-file times in ms, self-hosted S3. docs/benchmarks/c84c86e.md §4.
function explorer(root) {
  const controls = root.querySelector('.measure-controls')
  const buttons = [...controls.querySelectorAll('button')]
  const lock = controls.querySelector('input')
  const labels = root.querySelectorAll('dt')
  const times = root.querySelectorAll('dd')
  const caption = root.querySelector('figcaption')
  const tests = [
    [['UltraGrep', '23.43'], ['ripgrep', '29.20'], 30, caption.textContent],
    [['UltraWC', '76.6'], ['Apple wc', '295.2'], 300,
      'Peak memory was 1.41 MiB for UltraWC and 2.47 MiB for Apple wc.'],
    [['UltraSHASum', '61.79'], ['OpenSSL', '72.71'], 80,
      'Reading the data from standard input took 60.98 ms with UltraSHASum and 71.97 ms with OpenSSL.'],
    [['UltraGzip', '378.42'], ['Apple gzip', '358.10'], 400,
      'At level 6, UltraGzip compressed the repeating text to 1.57 MB and Apple gzip to 1.27 MB.']
  ]

  const narrow = matchMedia('(max-width: 650px)')
  const canvas = root.querySelector('canvas')
  const palette = getComputedStyle(root)
  const amber = palette.getPropertyValue('--orange').trim()
  const current = [0, 0]
  let selected = 0, from, to, start
  const scene = instrument(canvas, (ctx, { w, h, t }, elapsed, resized, enabled) => {
    const progress = enabled ? Math.min(1, Math.max(0, (t - start) / .35)) : 1
    const inset = narrow.matches ? [29, 0, 19, 0] : [19, 126, 19, 154]
    const rows = to.map((target, i) => {
      current[i] = target + (from[i] - target) * (1 - progress) ** 3
      return row({ h: h / 2, pad: inset },
        { id: 'elapsed' + i, grow: current[i] },
        { id: 'rest' + i, grow: 1 - current[i] }
      )
    })
    const { byId } = solveLayout(col({}, rows), { w, h })
    current.forEach((_, i) => {
      const bar = byId['elapsed' + i]
      const width = bar.w + byId['rest' + i].w
      ctx.fillStyle = '#292a25'
      ctx.fillRect(bar.x, bar.y, width, bar.h)
      ctx.fillStyle = i ? '#a9aaa1' : amber
      ctx.fillRect(bar.x, bar.y, bar.w, bar.h)
      const divisions = Math.max(4, Math.round(width / 14))
      for (let tick = 1; tick < divisions; tick++) {
        ctx.clearRect(Math.round(bar.x + tick * width / divisions), bar.y, 1, bar.h)
      }
      flow(ctx, bar, elapsed, i)
    })
    drawRuler(ctx, [byId.elapsed0, byId.elapsed1], byId.elapsed0.w + byId.rest0.w,
      narrow.matches ? h - 9 : h / 2, lock.checked ? 400 : tests[selected][2], 'ms')
  })

  function show(index) {
    selected = index
    const test = tests[index]
    buttons.forEach((button, i) => button.setAttribute('aria-pressed', i === index))
    root.querySelector('dl').setAttribute('aria-label', buttons[index].textContent)
    labels.forEach((label, i) => {
      label.textContent = test[i][0]
      times[i].textContent = test[i][1] + ' ms'
    })
    caption.textContent = test[3]
    from = current.slice()
    to = [0, 1].map(i => Number(test[i][1]) / (lock.checked ? 400 : test[2]))
    start = performance.now() / 1000
    scene?.redraw()
  }
  buttons.forEach((button, i) => button.addEventListener('click', () => show(i)))
  lock.onchange = () => show(selected)
  const drawRuler = scene && ruler(root.querySelector('dl'), scene.redraw)
  if (!scene) lock.parentElement.hidden = true
  controls.hidden = false
  show(0)
}

const root = document.querySelector('#benchmarks .measure')
if (root?.querySelector('.measure-controls')) explorer(root)
