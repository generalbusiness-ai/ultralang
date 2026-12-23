import {createCosmic, tokenize, drawCode, syntaxTheme} from './cosmic.js'

function mount(canvas, paint) {
  if (!canvas.getContext('2d')) return
  let dirty = true
  const view = createCosmic(canvas, {
    idle: () => true, settleFrames:1,
    onResize() { dirty = true },
    render(ctx, {w,h}) {
      if (!dirty || w < 1 || h < 1) return
      dirty = false
      ctx.save()
      ctx.clearRect(0, 0, w, h)
      paint(ctx, w, h)
      ctx.restore()
    }
  })
  const redraw = () => { dirty = true; view.wake('content') }
  canvas.addEventListener('repaint', redraw)
  new ResizeObserver(view.resize).observe(canvas)
  document.fonts.ready.then(redraw)
  return redraw
}

function highlight(code) {
  const keywords = /\b(state|reg|inv|guard|tx|io|end|expr|use|let|while|return|if|else|elif|fn|fiber|yield|test|for|in|struct|bytes|vec|i64|u8)\b/g
  return tokenize(code).map(line => {
    let comment = false
    return line.flatMap(token => {
      if (token.k === 'punct' && token.s.startsWith('#')) comment = true
      if (comment) return {k:'comment',s:token.s}
      if (token.k !== 'plain') return token
      return token.s.split(keywords).map((s,i) => ({
        k: i%2 === 0 ? 'plain' : /^(bytes|vec|i64|u8)$/.test(s) ? 'type' : 'keyword', s
      }))
    })
  })
}

const editor = document.querySelector('#pg-editor')
const colors = document.querySelector('#pg-colors')
const palette = { ...syntaxTheme('dark'), plain:'#f5f4ee', gutter:'#0e0f0e', num:'#93968b', line:null,
  type:'#b5ddea', punct:'#cfcec7', keyword:'#ffb550', number:'#ffcd7a', comment:'#a1b992' }
let previous, tokens
const paint = mount(colors,(ctx,w,h) => {
  // Keep the native editor, including caret, undo, selection and input methods.
  const source = editor.value
  if (!source || /[^\x20-\x7e\n]/.test(source) || source.length > 50000) {
    editor.classList.remove('painted')
    return
  }
  if (previous !== source) {
    tokens = highlight(source)
    previous = source
  }
  const style = getComputedStyle(editor)
  const pad = 9
  const y = Math.max(0,parseFloat(style.paddingTop)-editor.scrollTop)
  const font = style.fontWeight + ' ' + style.fontSize + ' ' + style.fontFamily
  const painted = drawCode(ctx,tokens,{x:0,y,w:editor.clientWidth,h:h-y},{
    scrollX:editor.scrollLeft,scrollY:Math.max(0,editor.scrollTop-parseFloat(style.paddingTop)),
    lineH:parseFloat(style.lineHeight),pal:palette,font,pad
  })
  editor.style.setProperty('--indent', painted.gutterW + pad + 'px')
  editor.classList.add('painted')
})
if (paint) {
  editor.addEventListener('scroll',paint)
  editor.addEventListener('input',paint)
  document.fonts.load('500 15px "IBM Plex Mono"').then(paint)
}

// Each linked example is a rotating point-cloud model.
import './sculptures.js'

const reduced = matchMedia('(prefers-reduced-motion: reduce)')
const motionOff = () => reduced.matches || document.documentElement.dataset.motion === 'paused'

// The agent prompt doubles as the input to a small Cosmic activity strip.
// Each character contributes to its column. Editing and copying wake the scene.
const signal = document.querySelector('#onboard-signal')
const prompt = document.querySelector('#agent-prompt')
if (signal?.getContext('2d') && prompt) {
  let heights = [], dirty = true, start = -Infinity
  function readPrompt() {
    heights = Array.from(prompt.value,c => c.codePointAt(0))
    dirty = true
    start = performance.now()
    activity.wake('edit')
  }
  const activity = createCosmic(signal,{
    idle: () => !dirty, settleFrames:2,
    onResize() { dirty = true },
    render(ctx,{w,h}) {
      if (!dirty || !w) return
      ctx.clearRect(0,0,w,h)
      const progress = motionOff() ? 1 : Math.min(1,(performance.now()-start)/510)
      const count = Math.floor(w/4)
      for (let i=0; i<count; ++i) {
        const value = heights[i%heights.length] || 0
        const height = 1+(value%13/13)*(h-1)
        ctx.fillStyle = i > count*progress || !value ? '#59452c' : '#ffae3d'
        ctx.fillRect(i*4, h-height, 2, height)
      }
      dirty = progress<1
    }
  })
  new ResizeObserver(() => { activity.resize(); readPrompt() }).observe(signal)
  prompt.addEventListener('input',readPrompt)
  document.querySelector('[data-copy="agent-prompt"]').addEventListener('click',readPrompt)
}
