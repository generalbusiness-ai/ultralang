// One choice for every Cosmic surface and every page.
const toggle = document.getElementById('motion')
const preference = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)')
let paused = false
try { paused = localStorage.getItem('ultra.motion') === 'paused' } catch {}
function apply() {
  toggle.hidden = preference.matches
  toggle.title = paused ? 'Resume motion' : 'Pause motion'
  toggle.setAttribute('aria-label', toggle.title)
  toggle.querySelector('path').setAttribute('d', paused ? 'M4 2l10 6-10 6z' : 'M4 3h3v10H4zM9 3h3v10H9z')
  document.documentElement.dataset.motion = paused || preference.matches ? 'paused' : 'running'
  document.dispatchEvent(new Event('motionchange'))
}
toggle.onclick = () => {
  paused = !paused
  try { localStorage.setItem('ultra.motion',paused?'paused':'running') } catch {}
  apply()
}
preference.addEventListener('change', apply)
apply()

// The background may fail independently of the controls or demos.
import('./air.js').catch(()=>{})
