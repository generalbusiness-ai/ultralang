const section=document.getElementById('ex-live')
const root=section.querySelector('.ex-mount')
const note=section.querySelector('.ex-live-note')
const {example:slug,group}=section.dataset

function linkStyles(sheet){
  const link=document.createElement('link')
  link.rel='stylesheet'; link.href=sheet
  document.head.append(link)
}
async function show(){
  section.hidden=false
  if(slug==='ultramodel'){
    const {mount}=await import('./ultramodel.js')
    mount(root)
    note.hidden=true
    return
  }
  if(slug==='ultraray'){
    linkStyles('/assets/ultraray.css')
    const {mount}=await import('./ultraray.js')
    mount(root, () => {note.hidden=true})
    return
  }
  if(!window.WebAssembly){
    note.textContent='WebAssembly is unavailable in this browser. See the source and local instructions below.'
    return
  }
  if(group==='apps'){
    root.classList.add('graphics-live')
    linkStyles('/graphics.css')
    const {mount}=slug==='ashfall' ? await import('./ashfall.js') : await import('./graphics.js')
    await mount(root,slug)
  }else if(group==='toolchain' || group==='otp'){
    root.classList.add('tools-live')
    root.dataset.toolsLive=''
    linkStyles('/tools-live.css')
    const {mount}=await import('./tools-live.js')
    await mount(root,slug)
  }else{
    const {demos}=await import('./commands.js')
    terminal(demos[slug])
  }
  note.hidden=true
}

function terminal(demo){
  root.innerHTML='<form class="ex-console"><div class="ex-edit"><h3></h3><div class="ex-fields"></div>'+
    '<div class="ex-buttons"><button class="ex-run" type="submit"><svg aria-hidden="true" width="11" height="12" viewBox="0 0 11 12"><path fill="currentColor" d="M1 0l10 6-10 6Z"/></svg>Run</button>'+
    '<button type="reset">Reset</button></div></div>'+
    '<div class="ex-result"><div class="ex-result-head"><h3>Output</h3><span role="status"></span></div>'+
    '<pre tabindex="0" aria-label="Program output"></pre><a class="ex-download" hidden></a>'+
    '<code class="ex-invoke"></code></div></form>'
  const form=root.querySelector('form')
  const fields=root.querySelector('.ex-fields')
  const pre=root.querySelector('pre')
  const cmd=root.querySelector('.ex-invoke')
  const download=root.querySelector('.ex-download')
  const status=root.querySelector('[role=status]')
  const runButton=root.querySelector('.ex-run')
  const inputs=[]
  root.querySelector('h3').textContent=demo.title
  for(const spec of demo.fields){
    const label=document.createElement('label')
    label.append(spec.label)
    const control=document.createElement(spec.options?'select':spec.multiline?'textarea':'input')
    if(spec.options){
      for(const [value,display] of spec.options)control.add(new Option(display,value,value===spec.value))
    }else{
      control.autocomplete='off'
      control.spellcheck=false
      control.autocapitalize='off'
      control.maxLength=spec.multiline?16384:512
      if(spec.multiline)control.rows=demo.fields.filter(f=>f.multiline).length>1?3:
        Math.min(10,Math.max(4,spec.value.trimEnd().split('\n').length))
      control.defaultValue=spec.value
    }
    control.value=spec.value
    label.append(control);fields.append(label);inputs.push(control)
  }
  let debounce,watchdog,active=0,worker,link
  function clearDownload(){
    if(link) URL.revokeObjectURL(link)
    link=null; download.hidden=true; download.removeAttribute('href')
  }
  function release(){
    clearTimeout(watchdog)
    worker?.terminate()
    worker=null
  }
  function display({id,body,failed,commands=[],download:archive}){
    if(id!==active)return
    clearTimeout(watchdog)
    runButton.disabled=false
    form.setAttribute('aria-busy','false')
    form.classList.toggle('ex-error',!!failed)
    pre.textContent=body.length>32768?body.slice(0,32768)+'\n… Output shortened.':body
    status.textContent=failed?'Check input':'Complete'
    cmd.textContent=commands.map(item=>'$ '+item).join('\n')
    if(archive){
      const [filename,mime]=demo.download
      link=URL.createObjectURL(new Blob([archive],{type:mime}))
      download.href=link;download.download=filename;download.textContent='Download '+filename
      download.hidden=false
    }
  }
  function run(){
    clearTimeout(debounce)
    clearDownload()
    const id=++active
    if(runButton.disabled)release()
    status.textContent='Running…'
    form.setAttribute('aria-busy','true')
    runButton.disabled=true
    try{
      if(!worker){
        worker=new Worker('/assets/command-worker.js',{type:'module'})
        worker.onmessage=event=>display(event.data)
        worker.onerror=()=>{
          release()
          display({id:active,failed:true,body:'The worker stopped. Run the example again.'})
        }
      }
      worker.postMessage({id,slug,values:inputs.map(el=>el.value)})
      watchdog=setTimeout(()=>{
        release()
        display({id,failed:true,body:'This run took too long. Try a smaller input or reset the sample.'})
      },10000)
    }catch{
      release()
      display({id,failed:true,body:'This browser could not start the example worker.'})
    }
  }
  form.addEventListener('input',()=>{
    clearTimeout(debounce)
    clearDownload()
    if(runButton.disabled){++active;release();runButton.disabled=false}
    status.textContent='Editing…'
    debounce=setTimeout(run,420)
  })
  form.addEventListener('submit',event=>{event.preventDefault();run()})
  form.addEventListener('reset',event=>{
    // Restore before rerunning. A trusted reset event fires before the
    // browser's default action, including its microtask checkpoint.
    event.preventDefault()
    inputs.forEach((input,index)=>{input.value=demo.fields[index].value})
    run()
  })
  form.addEventListener('keydown',event=>{
    if(event.key==='Enter'&&(event.ctrlKey||event.metaKey)){
      event.preventDefault();run()
    }
  })
  addEventListener('pagehide',()=>{clearTimeout(debounce);release();clearDownload()})
  addEventListener('pageshow',event=>{if(event.persisted)run()})
  run()
}
show().catch(error=>{
  console.error('Example could not start',error)
  note.hidden=false
  note.textContent='The live example could not start. Reload the page or explore the source below.'
})
