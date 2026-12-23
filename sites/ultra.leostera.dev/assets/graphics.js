import {gameAudio} from './game-audio.js'

// SDL scancodes. Button order is also the keyboard legend and touch layout.
const scans = {'←':80, '→':79, '↑':82, '↓':81, Space:44, Enter:40}
for (let i=0;i<26;i++) scans[String.fromCharCode(65+i)] = 4+i
for (let i=1;i<=4;i++) scans[i] = 29+i
scans.ShiftLeft=225
scans.ShiftRight=229
const arrowKeys = {ArrowUp:'↑',ArrowRight:'→',ArrowDown:'↓',ArrowLeft:'←'}

function button(parent,label,icon) {
  const b = document.createElement('button')
  b.type = 'button'
  b.textContent = label
  if (icon) {
    b.title = label
    b.setAttribute('aria-label',label)
    b.innerHTML = '<svg viewBox="0 0 24 24" width="20" height="20" stroke="currentColor" stroke-width="1.8" fill="none" aria-hidden="true"><path d="'+icon+'"/></svg>'
  }
  parent.append(b)
  return b
}

export async function mount(root,slug) {
  const file = await fetch('/wasm/examples/'+slug+'.wasm')
  if (!file.ok) throw new Error('Could not fetch '+slug)
  const module = await WebAssembly.compile(await file.arrayBuffer())
  let wasm = new WebAssembly.Instance(module).exports
  const read = (key,...args) => Number(wasm['web_'+key]?.(...args) ?? 0)
  const decoder = new TextDecoder()
  function text(key,...args) {
    const p = read(key,...args)
    if (!p) return ''
    const bytes = new Uint8Array(wasm.memory.buffer)
    return decoder.decode(bytes.subarray(p,bytes.indexOf(0,p)))
  }
  const w=read('width'), h=read('height'), title=text('title')
  const spec = {pad:text('pad'), menu:text('menu'), actions:text('actions')}
  const editable = !!wasm.web_edit_tool
  root.dataset.game = slug
  root.style.setProperty('--ratio',w/h)
  root.innerHTML = '<div class="gfx-screen"><canvas tabindex="0" aria-describedby="gfx-help"></canvas>' +
    '<div class="gfx-cover" hidden><strong></strong></div></div>' +
    '<div class="gfx-panel"><div class="gfx-info"><span role="status"></span><span>60 Hz simulation</span></div>' +
    '<dl class="gfx-stats">' +
    '<div><dt></dt><dd></dd></div>'.repeat(3) + '</dl>' +
    '<div class="gfx-actions"></div><p id="gfx-help"></p>' +
    '<div class="gfx-keys" role="group" aria-label="Controls"><div class="gfx-pad"></div><div class="gfx-buttons"></div></div>' +
    '<small class="gfx-shortcuts">P to pause &nbsp;·&nbsp; F for full screen</small></div>'
  const get = sel => root.querySelector(sel)
  const canvas = get('canvas'), panel = get('.gfx-actions'), status = get('[role=status]')
  const cover = get('.gfx-cover'), help = get('#gfx-help')
  const start = button(panel,'Run')
  const reset = button(panel,'Reset')
  const sound = gameAudio()
  const audio = read('sound') && (window.AudioContext || window.webkitAudioContext) &&
    button(panel,'Sound off','M3 9h4l5-4v14l-5-4H3ZM16 9q3 3 0 6m3-9q6 6 0 12')
  const expand = button(panel,'Full screen','M3 9V3H9M15 3H21V9M21 15V21H15M9 21H3V15')
  const stats = Array.from(root.querySelectorAll('.gfx-stats dt,.gfx-stats dd'))
  const motion = matchMedia('(prefers-reduced-motion: reduce)')
  const reduced = () => motion.matches || document.documentElement.dataset.motion === 'paused'
  canvas.width=w
  canvas.height=h
  canvas.setAttribute('aria-label',title+' interactive display')
  const display = canvas.getContext('2d',{alpha:false})
  const held = new Map(), taps = new Set(), buttons = new Map()
  let keys,surface,view,pixels,mouse,paint,gesture,alternate=false
  let visible=false,away=false,frame=null,state=0
  const running = () => !!read('playing')
  const active = () => visible && !away && !document.hidden && root.isConnected && read('active')
  const focus = () => canvas.focus({preventScroll:true})

  function tick(animated) {
    const input = new Uint8Array(wasm.memory.buffer,Number(keys),256)
    input.fill(0)
    for (const code of held.values()) input[code]=1
    for (const code of taps) input[code]=1
    taps.clear()
    new Int32Array(wasm.memory.buffer,Number(keys)+272,3).set(mouse || paint || [0,0,0])
    paint=null
    const n = Number(wasm.web_frame(surface,keys,BigInt(animated)))
    if (sound.enabled && running()) sound.push(wasm,n)
    state=read('state')
  }

  function present() {
    wasm.web_present(surface,view,BigInt(reduced()))
    if (pixels?.data.buffer!==wasm.memory.buffer) {
      pixels=new ImageData(new Uint8ClampedArray(wasm.memory.buffer,Number(view),w*h*4),w,h)
    }
    display.putImageData(pixels,0,0)
    for (let i=0;i<stats.length;i+=2) {
      const slot=BigInt(i/2)
      const name=text('stat_label',slot)
      const value=text('stat_prefix',slot)+read('stat_value',slot)+text('stat_suffix',slot)
      if (stats[i].textContent!==name) stats[i].textContent=name
      if (stats[i+1].textContent!==value) stats[i+1].textContent=value
    }
  }

  function animate(now) {
    frame=null
    if (!active()) return
    let due=read('due',BigInt(Math.round(now*1000)))
    if (due < 0) sound.silence()
    let changed=false
    const previous=state
    while (due-- > 0) {
      tick(true)
      changed=true
      if (!read('active')) break
    }
    if (changed) present()
    if (previous!==state || !active()) sync()
    else frame=requestAnimationFrame(animate)
  }
  function clearKeys() {
    held.clear()
    taps.clear()
    wasm.web_turn?.(0n)
    mouse=paint=gesture=null
    for (const b of buttons.values()) b.classList.remove('gfx-held')
  }
  function resetClock() {
    cancelAnimationFrame(frame)
    frame=null
    wasm.web_reset_clock()
  }
  function sync() {
    start.textContent=text('action')
    const caption=text('caption')
    status.textContent=caption
    root.dataset.playing=String(running())
    cover.hidden=!(read('paused') || read('cover'))
    get('.gfx-cover strong').textContent=caption
    root.dataset.menu=String(!!read('menu_open'))
    if (wasm.web_select) buttons.get(40).lastChild.textContent=text('select')
    if (wasm.web_freeze) buttons.get(44).lastChild.textContent=text('freeze')
    if (!alternate) help.textContent=text('hint')
    if (!active()) {
      resetClock()
      clearKeys()
      sound.silence()
    } else if (frame===null) frame=requestAnimationFrame(animate)
  }
  function restart(initial=false) {
    resetClock()
    sound.silence()
    clearKeys()
    if (keys) wasm=new WebAssembly.Instance(module).exports
    keys=wasm.web_start()
    surface=wasm.alloc(BigInt(w*h*4))
    view=wasm.alloc(BigInt(w*h*4))
    wasm.web_session(BigInt(reduced()),BigInt(initial))
    tick(false)
    present()
    sync()
  }
  function run(value,select=false,code=0) {
    if (value && running()) {focus();return}
    if (value) {
      if (read('rewind',BigInt(code))) restart()
      const key=read('run',BigInt(select))
      if (key) taps.add(key)
    } else wasm.web_pause()
    sync()
    focus()
  }
  start.onclick=()=>run(!running(),true)
  reset.onclick=()=>{
    alternate=false
    if (editable) get('.gfx-buttons button:last-child').setAttribute('aria-pressed','false')
    restart()
    focus()
  }

  function press(id,code,hold=true) {
    if (!running()) run(true,false,code)
    if (hold) held.set(id,code)
    if (!wasm.web_turn?.(BigInt(code))) taps.add(code)
    buttons.get(code)?.classList.toggle('gfx-held',hold)
  }
  function release(id) {
    const code=held.get(id)
    held.delete(id)
    if (![...held.values()].includes(code)) buttons.get(code)?.classList.remove('gfx-held')
  }

  function makeKeys(parent,list,group) {
    for (const action of list.split('|')) {
      const [key,label] = action.split(' ')
      const code = scans[key]
      const b=button(parent,'')
      const keycap=document.createElement('kbd')
      keycap.textContent=key
      b.append(keycap)
      if (label) b.append(document.createTextNode(label))
      if (group) b.classList.add('gfx-'+group)
      b.dataset.key=key
      buttons.set(code,b)
      b.onpointerdown=event=>{
        if (event.button!==0) return
        event.preventDefault()
        focus()
        b.setPointerCapture(event.pointerId)
        press(event.pointerId,code)
      }
      b.onpointerup=b.onpointercancel=b.onlostpointercapture=event=>release(event.pointerId)
      b.onclick=event=>{ if (!event.detail) press('button',code,false) }
      // WebKit follows a tap with a mouse press that would blur the canvas
      // and discard the pending key before the next simulation tick.
      b.onmousedown=event=>event.preventDefault()
      b.oncontextmenu=event=>event.preventDefault()
    }
  }
  if (spec.pad) makeKeys(get('.gfx-pad'),spec.pad)
  makeKeys(get('.gfx-buttons'),spec.actions,spec.menu ? 'combat' : null)
  if (spec.menu) makeKeys(get('.gfx-buttons'),spec.menu,'menu')

  canvas.onkeydown=event=>{
    if (event.ctrlKey || event.metaKey || event.altKey) return
    const key=event.code
    if (key==='Escape' || key==='KeyP' || (read('audio_start') && key==='Space')) {
      if (key!=='Escape') event.preventDefault()
      if (!event.repeat) run(key==='Escape' ? false : !running(),true)
      return
    }
    if (key==='KeyF') { if (!event.repeat) expand.click();return }
    if (key==='KeyR' && !editable) { if (!event.repeat) reset.click();return }
    if (key==='Enter' && (!spec.menu || read('finished'))) {
      event.preventDefault()
      if (!event.repeat) run(true,true)
      return
    }
    const raw=scans[arrowKeys[key] || key.replace(/^(Key|Digit)/,'')]
    if (!raw) return
    const code=wasm.web_alias ? read('alias',BigInt(raw)) : raw
    if (!buttons.has(code)) return
    event.preventDefault()
    if (!event.repeat) press(key,code)
  }
  canvas.onkeyup=event=>release(event.code)
  canvas.onblur=clearKeys
  canvas.onpointerdown=()=>run(true,true)
  if (editable) {
    canvas.classList.add('gfx-editable')
    const mode=button(get('.gfx-buttons'),text('edit_tool'))
    mode.setAttribute('aria-pressed','false')
    mode.onclick=()=>{
      alternate=!alternate
      mode.setAttribute('aria-pressed',String(alternate))
      help.textContent=alternate ? text('edit_hint') : text('hint')
      focus()
    }
    const coords=event=>{
      const rect=canvas.getBoundingClientRect()
      return [Math.floor((event.clientX-rect.left)*w/rect.width),
        Math.floor((event.clientY-rect.top)*h/rect.height),alternate || event.buttons===2 ? 4 : 1]
    }
    canvas.oncontextmenu=event=>event.preventDefault()
    canvas.onpointerdown=event=>{
      run(true)
      canvas.setPointerCapture(event.pointerId)
      mouse=paint=coords(event)
      wasm.web_begin_stroke?.(...mouse.map(BigInt))
    }
    canvas.onpointermove=event=>{
      if (mouse && canvas.hasPointerCapture(event.pointerId)) {
        mouse=coords(event)
        if (read('drag')) paint=mouse
      }
    }
    canvas.onlostpointercapture=()=>{mouse=null}
  } else if (wasm.web_gesture) {
    canvas.classList.add('gfx-swipe')
    canvas.onpointerdown=event=>{
      if (!event.isPrimary || event.button!==0) return
      run(true)
      canvas.setPointerCapture(event.pointerId)
      gesture={x:event.clientX,y:event.clientY,moved:false}
    }
    canvas.onpointermove=event=>{
      if (!gesture || !canvas.hasPointerCapture(event.pointerId)) return
      const dx=event.clientX-gesture.x,dy=event.clientY-gesture.y
      const key=read('gesture',BigInt(Math.round(dx)),BigInt(Math.round(dy)),BigInt(gesture.moved),0n)
      if (!key) return
      gesture=key & 256 ? null : {x:event.clientX,y:event.clientY,moved:true}
      press('swipe',key & 255,false)
    }
    canvas.onpointerup=event=>{
      if (gesture && event.isPrimary) {
        const key=read('gesture',0n,0n,BigInt(gesture.moved),1n)
        if (key) press('tap',key,false)
      }
      gesture=null
    }
    canvas.onlostpointercapture=()=>{gesture=null}
  }

  function audioState() {
    if (!audio) return
    audio.setAttribute('aria-pressed',String(sound.enabled))
    audio.title=sound.enabled ? 'Mute sound' : 'Enable sound'
    audio.setAttribute('aria-label',audio.title)
  }
  audioState()
  if (audio) audio.onclick=async()=>{
    try {
      const enabled=await sound.toggle()
      if (read('audio_start') && enabled) run(true)
      audioState()
      focus()
    } catch {status.textContent='Audio unavailable'}
  }

  function fullScreen(on) {
    root.classList.toggle('gfx-full',on)
    document.documentElement.classList.toggle('gfx-expanded',on)
    expand.setAttribute('aria-pressed',String(on))
    expand.title=on ? 'Exit full screen' : 'Full screen'
    expand.setAttribute('aria-label',expand.title)
    focus()
  }
  document.addEventListener('fullscreenchange',()=>fullScreen(document.fullscreenElement===root))
  document.addEventListener('keydown',e=>{
    if (e.code==='Escape' && root.classList.contains('gfx-full') && !document.fullscreenElement) fullScreen(false)
  })
  expand.onclick=async()=>{
    if (document.fullscreenElement===root) await document.exitFullscreen()
    else if (root.classList.contains('gfx-full')) fullScreen(false)
    else {
      try { await root.requestFullscreen() }
      catch { fullScreen(true) }
    }
  }

  restart(true)
  const observer=new IntersectionObserver(([entry])=>{
    visible=entry.isIntersecting
    sync()
  })
  observer.observe(canvas)
  document.addEventListener('visibilitychange',sync)
  const motionChange=()=>{
    if (reduced()) { wasm.web_pause(); sync(); present() }
  }
  motion.addEventListener('change',motionChange)
  document.addEventListener('motionchange',motionChange)
  window.addEventListener('blur',()=>{away=true;sync()})
  window.addEventListener('focus',()=>{away=false;sync()})
  window.addEventListener('pagehide',()=>{away=true;sync();sound.close();audioState()})
  window.addEventListener('pageshow',()=>{away=false;sync()})
}
