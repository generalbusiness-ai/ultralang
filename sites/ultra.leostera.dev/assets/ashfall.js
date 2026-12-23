const markup = `
<div class="gfx-screen ash-stage">
  <canvas tabindex="0" aria-label="UltraAshfall dungeon. Click to move, attack, or collect an item." aria-describedby="ash-help"></canvas>
  <div class="ash-toast" role="status" hidden></div>
  <div class="ash-curtain" hidden>
    <div><strong></strong><p></p>
      <div class="ash-bless">
        <button data-gift="1">Edge <small>+6 blade damage</small></button>
        <button data-gift="2">Heart <small>+35 max HP, heal 65</small></button>
        <button data-gift="3">Ember <small>+35 nova damage, 1s faster</small></button>
      </div>
      <button class="ash-again">Resume</button>
    </div>
  </div>
</div>
<div class="gfx-panel">
  <div class="ash-chapter"><small></small><strong></strong><span></span></div>
  <div class="ash-stats">
    <div><span>Health</span><b id="health"></b></div><meter class="ash-hp" aria-label="Health"></meter>
    <div><span id="rank"></span><b id="xp"></b></div><meter class="ash-xp" aria-label="Experience"></meter>
    <div class="ash-gear"><span>Attack <b id="power"></b></span><span>Gold <b id="gold"></b></span></div>
  </div>
  <div class="gfx-keys" role="group" aria-label="Skills">
    <button data-skill="1" title="Chase and attack the nearest enemy (Space)">
      <svg viewBox="0 0 32 32"><path d="M12 20 24 4 30 2 28 9 14 22M6 17l10 10M11 22l-7 7M2 26l4 4M6 16l1 4M16 26l-4-1"/></svg>
      <span>Attack</span><kbd>Space</kbd>
    </button>
    <button data-skill="2">
      <svg viewBox="0 0 32 32"><path d="M16 1 19 12 26 6 21 14 31 17 21 19 26 27 18 22 16 31 13 21 5 26 11 18 1 16 11 13 7 6 13 11Z"/></svg>
      <span>Nova</span><kbd>Q</kbd>
    </button>
    <button data-skill="4" title="Drink one potion to heal up to 55 HP (E)">
      <svg viewBox="0 0 32 32"><path d="M11 3h10v4H11ZM13 7v5a9 9 0 1 0 6 0V7M8 20h16M16 21v6M13 24h6"/></svg>
      <span>Potion</span><kbd>E</kbd>
    </button>
  </div>
  <button class="ash-gate" hidden>Enter the gate ↗</button>
  <p id="ash-help">Click the floor to move, a foe to attack or loot to collect it. Step out of red circles before enemies strike.</p>
  <div class="gfx-actions">
    <button>Play</button><button>Reset</button>
    <button class="ash-audio" aria-label="Enable sound" aria-pressed="false" title="Enable sound">
      <svg viewBox="0 0 24 24"><path d="M3 9H7L12 5V19L7 15H3ZM16 9q3 3 0 6m3-9q6 6 0 12"/></svg>
    </button>
    <button class="ash-full" title="Full screen" aria-label="Full screen"><svg viewBox="0 0 24 24"><path d="M3 9V3H9M15 3H21V9M21 15V21H15M9 21H3V15"/></svg></button>
  </div>
  <small class="gfx-shortcuts">WASD or arrows to move · P to pause</small>
</div>`

// Decode the two static art files once. No compositing happens here.
async function loadPNG(w, url, id) {
  const file=await fetch(url)
  if(!file.ok)throw Error('Missing '+url)
  const image=await createImageBitmap(await file.blob())
  const {width,height}=image
  const scratch=document.createElement('canvas')
  scratch.width=width
  scratch.height=height
  const ctx=scratch.getContext('2d',{willReadFrequently:true})
  ctx.drawImage(image,0,0)
  image.close()
  const bytes=ctx.getImageData(0,0,width,height).data
  if(bytes.length!==Number(w.web_asset_size(id)))throw Error('Incorrect asset size for '+url)
  new Uint8Array(w.memory.buffer,Number(w.web_asset(id)),bytes.length).set(bytes)
  scratch.width=scratch.height=0
}

// Schedule mono PCM supplied by Ultra on the Web Audio clock.
function speaker(w) {
  let ctx,timer,until=0
  function pump(){
    until=Math.max(until,ctx.currentTime)
    while(until<ctx.currentTime+.075){
      const block=ctx.createBuffer(1,2048,ctx.sampleRate)
      const ptr=Number(w.web_mix(2048n,BigInt(ctx.sampleRate)))
      const input=new Int16Array(w.memory.buffer,ptr,2048)
      const output=block.getChannelData(0)
      for(let i=0;i<2048;i++)output[i]=input[i]/32768
      const source=ctx.createBufferSource()
      source.buffer=block
      source.connect(ctx.destination)
      source.start(until)
      until+=block.duration
    }
  }
  return {
    get on(){return !!ctx},
    start(){ctx=new AudioContext();until=0},
    sync(enabled){
      if(!ctx)return
      clearInterval(timer)
      if(!enabled){ctx.suspend();return}
      ctx.resume()
      pump()
      timer=setInterval(pump,30)
    },
    stop(){clearInterval(timer);ctx?.close();ctx=null}
  }
}

export async function mount(root) {
  const file=await fetch('/wasm/examples/ashfall.wasm')
  if(!file.ok)throw Error('Could not load UltraAshfall')
  const {instance:{exports:w}}=await WebAssembly.instantiate(await file.arrayBuffer())
  w.web_boot()
  await Promise.all([loadPNG(w,'/assets/ash-stage.png',0n),loadPNG(w,'/assets/ash-sprites.png',1n)])
  const sound=speaker(w)
  const decoder=new TextDecoder()
  const string=ptr=>{
    const bytes=new Uint8Array(w.memory.buffer,Number(ptr),256)
    return decoder.decode(bytes.subarray(0,bytes.indexOf(0)))
  }
  root.dataset.game='ashfall'
  root.innerHTML=markup
  const get=s=>root.querySelector(s)
  const canvas=get('canvas'),ctx=canvas.getContext('2d',{alpha:false})
  const [play,reset,audio,expand]=root.querySelectorAll('.gfx-actions button')
  const prompt=get('.ash-curtain'),again=get('.ash-again'),gifts=get('.ash-bless')
  const nova=get('[data-skill="2"]'),heal=get('[data-skill="4"]'),toast=get('.ash-toast')
  const focus=()=>canvas.focus({preventScroll:true})
  const reduced=()=>document.documentElement.dataset.motion==='paused'
  let visible=false,away=false,last=null,frame=null,image
  const active=()=>visible&&!away&&!document.hidden&&root.isConnected
  const text=(el,value)=>{if(el.textContent!==String(value))el.textContent=value}
  function meter(el,max,value){
    if(el.max!==Number(max))el.max=Number(max)
    if(el.value!==Number(value))el.value=Number(value)
  }
  const labels=['.ash-chapter small','.ash-chapter span','#health','#rank','#xp','[data-skill="2"] span',null,'[data-skill="4"] span','.ash-curtain p'].map(s=>s&&get(s))
  function present(){
    const pixels=Number(w.web_draw())
    if(!image||image.data.buffer!==w.memory.buffer){
      image=new ImageData(new Uint8ClampedArray(w.memory.buffer,pixels,canvas.width*canvas.height*4),canvas.width,canvas.height)
    }
    ctx.putImageData(image,0,0)
    labels.forEach((el,i)=>{if(el)text(el,string(w.web_label(BigInt(i))))})
    text(get('.ash-chapter strong'),string(w.web_name()))
    text(get('#power'),w.web_power())
    text(get('#gold'),w.web_gold())
    meter(get('.ash-hp'),w.web_maxhp(),w.web_hp())
    meter(get('.ash-xp'),w.web_needed(),w.web_xp())
    nova.disabled=!!w.web_nova()
    nova.title=string(w.web_label(6n))
    heal.disabled=!w.web_potions()
    get('.ash-gate').hidden=!w.web_can_leave()
    text(toast,string(w.web_toast()))
    toast.hidden=!toast.textContent
    canvas.title=string(w.web_tooltip())
    canvas.style.cursor=canvas.title?'pointer':'crosshair'
    const mode=['ready','play','pause','choice','end'][Number(w.web_mode())]
    if(mode!==root.dataset.mode){
      root.dataset.mode=mode
      const choice=mode==='choice'
      play.disabled=choice
      text(play,['Play','Pause','Resume','Choose','Replay'][Number(w.web_mode())])
      text(get('.ash-curtain strong'),string(w.web_overlay()))
      text(again,mode==='end'?'New run':'Resume')
      prompt.hidden=!get('.ash-curtain strong').textContent
      gifts.hidden=!choice
      again.hidden=choice
      for(const button of root.querySelectorAll('[data-skill]'))button.tabIndex=prompt.hidden?0:-1
      if(!prompt.hidden)(choice?gifts.querySelector('button'):again).focus({preventScroll:true})
      sound.sync(active()&&!!w.web_audio())
      last=null
    }
  }
  function resize(){
    w.web_resize(BigInt(canvas.parentElement.clientWidth),BigInt(innerWidth),BigInt(innerHeight))
    canvas.width=Number(w.web_width())
    canvas.height=Number(w.web_height())
    canvas.classList.toggle('ash-compact',!!w.web_compact())
    image=null
    present()
  }
  function queue(){
    if(frame===null&&active()&&w.web_running())frame=requestAnimationFrame(advance)
  }
  function advance(now){
    frame=null
    const us=Math.round(now*1000)
    if(w.web_clock(BigInt(us-(last??us))))present()
    last=us
    queue()
  }
  function sync(){
    if(!active())w.web_suspend()
    cancelAnimationFrame(frame)
    frame=last=null
    sound.sync(active()&&!!w.web_audio())
    present()
    queue()
  }
  function input(){
    present()
    if(prompt.hidden)focus()
    queue()
  }
  function action(code){w.web_action(BigInt(code));input()}
  play.onclick=again.onclick=()=>action(10)
  reset.onclick=()=>action(0)
  get('.ash-gate').onclick=()=>action(8)
  for(const b of root.querySelectorAll('[data-gift]'))b.onclick=()=>action(20+Number(b.dataset.gift))
  for(const b of root.querySelectorAll('[data-skill]'))b.onclick=()=>action(b.dataset.skill)
  function pointer(e,event){
    const rect=canvas.getBoundingClientRect()
    const x=Math.round((e.clientX-rect.left)*canvas.width/rect.width)
    const y=Math.round((e.clientY-rect.top)*canvas.height/rect.height)
    w.web_pointer(BigInt(x),BigInt(y),event,BigInt(e.pointerType!=='mouse'))
  }
  canvas.onpointerdown=e=>{
    if(!e.isPrimary)return
    e.preventDefault()
    pointer(e,e.button===2?2n:1n)
    input()
  }
  canvas.onpointermove=e=>{if(e.pointerType==='mouse'){pointer(e,0n);if(reduced())present()}}
  canvas.onpointerleave=e=>{pointer(e,3n);if(reduced())present()}
  canvas.oncontextmenu=e=>e.preventDefault()
  const keys=['KeyA','KeyD','KeyW','KeyS','ArrowLeft','ArrowRight','ArrowUp','ArrowDown','Space','KeyQ','KeyE']
  root.addEventListener('keydown',e=>{
    if(e.altKey||e.ctrlKey||e.metaKey)return
    if(e.repeat){
      if(e.target===canvas&&keys.includes(e.code))e.preventDefault()
      return
    }
    if(e.code==='KeyP'||e.code==='Escape'){action(11);return}
    if(e.code==='KeyF'){expand.click();return}
    if(e.target===canvas&&w.web_key(BigInt(keys.indexOf(e.code)),1n)){
      e.preventDefault()
      input()
    }
  })
  window.addEventListener('keyup',e=>w.web_key(BigInt(keys.indexOf(e.code)),0n))
  root.addEventListener('focusout',e=>{if(!root.contains(e.relatedTarget))w.web_suspend()})
  function audioLabel(){
    audio.title=sound.on?'Mute sound':'Enable sound'
    audio.setAttribute('aria-pressed',String(sound.on))
    audio.setAttribute('aria-label',audio.title)
  }
  audio.onclick=()=>{
    try{if(sound.on)sound.stop();else sound.start();sync();audioLabel()}
    catch{sound.stop();text(toast,'Audio unavailable');toast.hidden=false}
    if(prompt.hidden)focus()
  }
  function full(on){
    root.classList.toggle('gfx-full',on)
    document.documentElement.classList.toggle('gfx-expanded',on)
    expand.setAttribute('aria-pressed',String(on))
    expand.title=on?'Exit full screen':'Full screen'
    expand.setAttribute('aria-label',expand.title)
    if(prompt.hidden)focus()
    resize()
  }
  expand.onclick=async()=>{
    if(document.fullscreenElement===root)await document.exitFullscreen()
    else if(root.classList.contains('gfx-full'))full(false)
    else try{await root.requestFullscreen()}catch{full(true)}
  }
  document.addEventListener('fullscreenchange',()=>full(document.fullscreenElement===root))
  document.addEventListener('keydown',e=>{
    if(e.code==='Escape'&&root.classList.contains('gfx-full')&&!document.fullscreenElement)full(false)
  })
  new ResizeObserver(resize).observe(canvas.parentElement)
  new IntersectionObserver(([entry])=>{visible=entry.isIntersecting;sync()}).observe(canvas)
  document.addEventListener('motionchange',()=>{w.web_motion(BigInt(reduced()));sync()})
  document.addEventListener('visibilitychange',sync)
  window.addEventListener('blur',()=>{away=true;sync()})
  window.addEventListener('focus',()=>{away=false;sync()})
  window.addEventListener('pagehide',()=>{away=true;sync();sound.stop();audioLabel()})
  window.addEventListener('pageshow',()=>{away=false;sync()})
  w.web_motion(BigInt(reduced()))
  resize()
}
