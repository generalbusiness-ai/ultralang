import {createCosmic} from './cosmic.js'

const reduced = matchMedia('(prefers-reduced-motion: reduce)')
const stopped = () => reduced.matches || document.documentElement.dataset.motion==='paused'
const {sin,cos,PI,abs,max,min,round} = Math
const twoPi = PI*2
function random(seed) {
  let state=seed
  return () => ((state=Math.imul(state,1664525)+1013904223>>>0)/4294967296)
}
function light(ctx,x,y,r,intensity=1) {
  const halo=ctx.createRadialGradient(x,y,0,x,y,r)
  halo.addColorStop(0,'#ffcf74')
  halo.addColorStop(.18,'#ff970899')
  halo.addColorStop(1,'#ff820000')
  ctx.save()
  ctx.globalCompositeOperation='lighter'
  ctx.globalAlpha=intensity
  ctx.fillStyle=halo
  ctx.fillRect(x-r,y-r,2*r,2*r)
  ctx.restore()
}

// Responsive, independent simulations. Accumulate time only while in view.
function animate(canvas, create) {
  if (!canvas?.getContext('2d')) return
  const button=canvas.closest('button')
  if (button) button.hidden=false
  const draw=create()
  let visible=false, redraw=true, t=0, last=0, trigger=-10
  const mouse={x:.5,y:.5,active:false,light:0}
  const canPlay=()=>visible && !document.hidden && !stopped()
  const runtime=createCosmic(canvas,{
    idle:()=>!canPlay(), settleFrames:1,
    onResize(){redraw=true},
    render(ctx,{w,h}) {
      if (!visible || document.hidden || !w || !h) return
      const now=performance.now()
      if (!redraw && (!canPlay() || now-last<33)) return
      if (canPlay()){
        const dt=min(.08,(now-last)/1000)
        const rect=canvas.getBoundingClientRect()
        const distance=abs(rect.top+h/2-innerHeight/2)/(innerHeight/2+h/2)
        const fraction=min(1,max(0,(1-distance)*1.9))
        mouse.light+=(fraction*fraction*(3-2*fraction)-mouse.light)*(1-Math.exp(-dt*4.1))
        t+=dt*(.45+.55*mouse.light)
      }
      last=now
      redraw=false
      ctx.clearRect(0,0,w,h)
      ctx.save()
      draw(ctx,w,h,t,mouse,t-trigger,stopped())
      ctx.restore()
    }
  })
  function refresh(){redraw=true;last=performance.now();runtime.wake('motion')}
  new ResizeObserver(runtime.resize).observe(canvas)
  new IntersectionObserver(([e])=>{visible=e.isIntersecting;refresh()}).observe(canvas)
  document.addEventListener('motionchange',refresh)
  document.addEventListener('visibilitychange',refresh)
  reduced.addEventListener('change',refresh)
  function point(e) {
    const box=canvas.getBoundingClientRect()
    mouse.x=(e.clientX-box.x)/box.width
    mouse.y=(e.clientY-box.y)/box.height
    mouse.active=true
    if (canPlay()) runtime.wake('track')
  }
  canvas.addEventListener('pointermove',point)
  canvas.addEventListener('pointerdown',point)
  canvas.addEventListener('pointerleave',()=>{mouse.active=false})
  function activate(e) {
    if (!e?.detail) { mouse.x=.5;mouse.y=.5 }
    trigger=t
    draw.tap?.(mouse)
    if (stopped()) t+=.42
    refresh()
  }
  if (button) button.addEventListener('click',activate)
  for(const id of (canvas.dataset.listen||'').split(' ')) {
    const el=document.getElementById(id)
    if (el) el.addEventListener(el.tagName==='SELECT'?'change':'click',()=>activate())
  }
}

// Orthographic point samples on the actual faces of the little machine.
// Head yaw, the gait and the detached motes evolve independently.
function robot() {
  const rand=random(1821), dots=[]
  function block(x,y,z,w,h,d,gain,part=0,visor=false) {
    for (let axis=0;axis<3;axis++) {
      for (const sign of [-1,1]) {
        if (axis===2 && sign===-1) continue
        const dims=[w,h,d],a=(axis+1)%3,b=(axis+2)%3
        for (let i=0;i<=dims[a];i+=1.5) for (let j=0;j<=dims[b];j+=1.5) {
          const c=[0,0,0]
          c[axis]=dims[axis]*sign*.5
          c[a]=i-dims[a]*.5
          c[b]=j-dims[b]*.5
          const [u,v,k]=c
          if (visor && axis===2 && abs(u)<22 && abs(v)<11) continue
          const edge=min(i,j,dims[a]-i,dims[b]-j)<1.1
          const strength=axis===1?(sign<0?.87:.21):axis===0?.35:.71
          const g=gain*(edge?1.3:strength*(.52+rand()*.5))
          if (g<.3 && rand()<.48) continue
          dots.push({x:x+u,y:y+v,z:z+k,g,part,noise:rand(),rate:rand()})
        }
      }
    }
  }
  block(0,-27,0,56,32,25,.94,1,true)
  for(const side of [-1,1]){
    block(side*30,-27,0,5,15,13,.8,1)
    block(side*10,-27,13,5,9,1,1.85,1)
    block(side*24,1,0,10,13,12,.94,side*2)
    block(side*26,15,0,6,14,6,.65,side*2)
    block(side*26,23,0,10,8,11,.81,side*2)
    block(side*11,33,0,11,18,12,.61,side*3)
    block(side*11,46,3,16,9,18,1,side*3)
  }
  block(0,-51,0,2,15,2,.65,1)
  block(0,-59,0,5,5,5,1.4,1)
  block(0,-9,0,14,5,9,.57)
  block(0,8,0,36,30,19,.86)
  block(0,9,10,24,12,1,.29)
  for (let n=-1;n<=1;n++) block(n*6-2,9,11,2,6,1,1.2)
  let spin=0
  return (ctx,w,h,t,mouse,age,paused)=>{
    const scale=min(w/285,h/136)
    const pulse=paused?0:max((1-mouse.light)*.81,Math.sin(PI*min(1,age/2.2)))
    const turn=mouse.active ? (mouse.x-.4)*1.25 : sin(t*.89)*.18
    spin+=(turn-spin)*.13
    const angle=-.38 + spin, head=angle+sin(t*1.1)*.14
    const yaw=[sin(angle),sin(head)], depth=[cos(angle),cos(head)]
    const stride=sin(t*3.6), bounce=sin(t*1.8)*3
    ctx.translate(w*.35,h*.51+bounce)
    ctx.scale(scale,scale)
    ctx.globalCompositeOperation='lighter'
    for(const p of dots) {
      const top=Number(p.part===1)
      const limb=abs(p.part)>1 ? Math.sign(p.part)*stride : 0
      const z=p.z+(abs(p.part)===3?-6:4)*limb
      let u=p.x*depth[top]+z*yaw[top]
      let v=p.y+.145*(z*depth[top]-p.x*yaw[top])+abs(limb)*2.5
      const edge=(u+35)/70, q=(t*(.11+.21*p.rate)+p.noise)%1
      const tear=max(0,edge + .28*sin(v*.09+t*2) + pulse*1.36 - p.rate - .23)
      const drift=min(1.25,tear*1.6)*q*q
      u+=drift*(105+130*p.noise)
      v+=drift*(sin(t+v*.043)*37+(p.noise-.5)*91)
      const g=p.g*(1-.63*drift)*(.9+.1*sin(p.y*.51+t*3))
      ctx.globalAlpha=min(1,g)
      ctx.fillStyle=g>1.15?'#ffebaa':g>.54?'#ffaf34':'#ed6710'
      const size=p.rate>.92?1.47:.96
      ctx.fillRect(u,v,drift>.33&&p.rate<.13?4.3:size,size)
    }
    ctx.globalAlpha=1
    if(pulse<.5) light(ctx,0,-59,11,.5+.25*sin(t*3))
  }
}

// Package, contacts and die are built in layers. A fresh routing seed changes
// the copper paths as the selected target changes.
function silicon() {
  let seed=118, routes=[]
  function layout(){
    routes=[]
    const rand=random(seed++)
    for (let side=0;side<4;side++) for(let i=-8;i<=8;i++){
      const v=i*4
      const elbow=48+rand()*16
      const finish=84+rand()*72
      const lane=v*1.9
      const pins=[[37,v],[elbow,v],[elbow+abs(lane-v),lane],[finish,lane]]
      routes.push({pins,side,delay:rand(),speed:.23+.28*rand(),dots:rand()<.25})
    }
  }
  layout()
  function draw(ctx,w,h,t,mouse,age,paused) {
    const scale=min(w/350,h/161)
    ctx.translate(w*.49,h*.5)
    ctx.scale(scale,scale)
    const phase=paused?4:(age+3.7)%9.4
    const grown=paused?1:min(1,phase*.92,.38+mouse.light*1.32)
    const opening=paused?1:min(1,age*.8,.1+1.05*mouse.light)
    const pulse=mouse.active?1.3:1
    for(const r of routes) {
      ctx.save()
      ctx.rotate(r.side*PI/2)
      const limit=min(1,max(.05,(phase-.38-r.delay*.7)*.67))*opening
      const travel=(t*r.speed+r.delay)%1
      ctx.beginPath()
      ctx.moveTo(...r.pins[0])
      for (let j=0;j<3;j++){
        const [ax,ay]=r.pins[j], [bx,by]=r.pins[j+1]
        const extent=max(0,min(1,limit*3-j))
        ctx.lineTo(ax+(bx-ax)*extent,ay+(by-ay)*extent)
      }
      ctx.strokeStyle=r.dots?'#9c601f':'#66451e'
      ctx.lineWidth=.9
      ctx.stroke()
      if(limit===1) {
        ctx.fillStyle='#e69941'
        ctx.fillRect(r.pins[3][0]-1,r.pins[3][1]-1,2.5,2.5)
      }
      const pos=min(.9999,travel,limit)*3
      const j=Math.floor(pos)
      const [ax,ay]=r.pins[j], [bx,by]=r.pins[j+1]
      const x=ax+(bx-ax)*(pos-j), y=ay+(by-ay)*(pos-j)
      ctx.fillStyle=travel<limit?'#ffbb56':'#ffedaf'
      ctx.fillRect(x-1,y-1,2.8,1.6)
      if(r.dots) light(ctx,x,y,4.4*pulse,.45)
      ctx.restore()
    }
    ctx.fillStyle='#100f0b'
    ctx.fillRect(-38,-38,76,76)
    ctx.strokeStyle='#ffb741'
    ctx.strokeRect(-37.5,-37.5,75,75)
    for(let side=0;side<4;side++) {
      ctx.rotate(PI/2)
      for(let j=-8;j<=8;j++) {
        ctx.fillStyle=(j+round(t*8))%6?'#c57822':'#ffeb99'
        ctx.fillRect(j*4-1,38,2,5)
      }
    }
    for(let i=-11;i<=11;i++) for(let j=-11;j<=11;j++) {
      if(max(abs(i),abs(j))>grown*12) continue
      const lit=abs(i-.7*j+11*sin(t*.98))<1.25
      ctx.fillStyle=lit?'#ffd276':(i*j+3*j+i)%5?'#894a1a':'#c68031'
      ctx.fillRect(i*2.8-1,j*2.8-1,1.8,1.8)
    }
    ctx.fillStyle='#100e0a'
    ctx.fillRect(-18,-18,36,36)
    ctx.fillStyle='#ffb749'
    ctx.beginPath()
    for (const [x,y] of [[-12,-10],[-7,-10],[-7,6],[7,6],[7,-10],[12,-10],[12,6],[7,11],[-7,11],[-12,6]]) ctx.lineTo(x,y)
    ctx.fill()
    ctx.fillRect(-34,-35,3,3)
  }
  draw.tap=layout
  return draw
}
// A toroidal Life grid. Drag to add cells. Space plants a pattern at center.
function life() {
  const cols=123, rows=24, rand=random(1031)
  let cells=Uint8Array.from({length:cols*rows},()=>rand()>.79?1:0)
  let generation=-1, trail=new Uint8Array(cells.length)
  function at(x,y){return (y+rows)%rows*cols+(x+cols)%cols}
  function seed(pointer){
    const x=round(pointer.x*cols),y=round(pointer.y*rows)
    for(let i=-3;i<=3;i++) for(let j=-2;j<=2;j++) if(rand()>.44) cells[at(x+i,y+j)]=1
  }
  function step(){
    const next=new Uint8Array(cells.length)
    for(let x=0;x<cols;x++) for(let y=0;y<rows;y++){
      let neighbors=0
      for(let dx=-1;dx<=1;dx++) for(let dy=-1;dy<=1;dy++)
        if(dx || dy) neighbors+=cells[at(x+dx,y+dy)]
      const i=at(x,y)
      next[i]=Number(neighbors===3 || neighbors===2 && cells[i])
      trail[i]=next[i]?5:max(0,trail[i]-1)
    }
    cells=next
  }
  function draw(ctx,w,h,t,mouse,age,paused){
    if (generation!==Math.floor(t*7) && !paused) {
      generation=Math.floor(t*7)
      if(mouse.active) seed(mouse)
      else if(generation%23===0) seed({x:rand(),y:rand()})
      step()
    }
    const dx=w/cols, dy=h/rows
    for(let i=0;i<cells.length;i++){
      const x=i%cols,y=Math.floor(i/cols)
      ctx.fillStyle=cells[i]?'#ffb849':trail[i]?'#ad5819':'#413626'
      ctx.globalAlpha=cells[i]?1:trail[i]?trail[i]/6:.68
      ctx.fillRect(x*dx,y*dy,trail[i]||cells[i]?max(1.25,dx-.95):1,trail[i]||cells[i]?max(1.25,dy-.95):1)
    }
  }
  draw.tap=seed
  return draw
}

function automaton() {
  const cols=161,rows=48,rules=[30,90,110,150,60]
  let index=0,history=[],last=-1,generation=0
  const init=()=>{
    const line=new Uint8Array(cols)
    line[80]=1
    history=[line];generation=0
  }
  function step(){
    if(generation>106) init()
    const prev=history[history.length-1]
    const next=prev.map((v,i)=>(rules[index]>>((prev[i-1]<<2)|(v<<1)|prev[i+1]))&1)
    history.push(next)
    if(history.length>rows) history.shift()
    generation++
  }
  init()
  for(let i=0;i<48;i++) step()
  function draw(ctx,w,h,t){
    if(last!==Math.floor(t*9)) {last=Math.floor(t*9);step()}
    const dx=w/cols,dy=(h-27)/rows
    for (let row=0;row<history.length;row++){
      ctx.fillStyle=row===history.length-1?'#ffe29e':'#fe9828'
      ctx.globalAlpha=.35+.65*row/history.length
      for(let i=0;i<cols;i++) if(history[row][i]) ctx.fillRect(i*dx,row*dy,dx*.82,dy*.79)
    }
    ctx.globalAlpha=1
    ctx.font='500 12px "IBM Plex Mono"'
    ctx.fillStyle='#ffb45a'
    ctx.fillText('Rule '+rules[index]+'  ↻',0,h-4)
  }
  draw.tap=()=>{index=(index+1)%rules.length;init();for(let i=0;i<32;i++)step()}
  return draw
}

// The phosphor field resolves into real commands, one dot per type sample.
function terminal(){
  const phrases=['ultra spec','ultra check app.ultra','ultra test app.ultra','ultra build app.ultra']
  const surface=document.createElement('canvas')
  surface.width=520;surface.height=66
  const g=surface.getContext('2d',{willReadFrequently:true})
  let current=-1,offset=0,points=[]
  function draw(ctx,w,h,t,mouse,age,paused) {
    const cycle=(paused?0:t)/4
    const index=(Math.floor(cycle)+offset)%phrases.length
    if(current!==index){
      current=index
      g.clearRect(0,0,520,66)
      g.fillStyle='white'
      g.font='bold 35px monospace'
      g.fillText('> '+phrases[index],0,47)
      const pixels=g.getImageData(0,0,520,66).data
      points=[]
      for(let x=0;x<520;x+=2) for(let y=0;y<66;y+=2) if(pixels[(y*520+x)*4+3]>80)
        points.push([x,y,sin(x*452+y*27)])
    }
    const size=min(w/520,h/66)
    ctx.scale(size,size)
    const disperse=paused?0:max(0,abs(cycle%1-.5)*6-2)**2
    for(const [x,y,noise] of points){
      const near=mouse.active && !paused ? max(0,1-abs(x-mouse.x*520)/60):0
      const d=disperse + near*.32
      ctx.fillStyle=noise>.4?'#ffd278':'#ffa733'
      ctx.fillRect(x+d*noise*80,y+d*sin(3*t+noise)*50+noise*.54*sin(t*3),1.52,1.52)
    }
  }
  draw.tap=()=>offset++
  return draw
}

const machines={robot,silicon,life,automaton,terminal}
for (const [name,factory] of Object.entries(machines)){
  const canvas=document.getElementById('scene-'+name)
  if(!canvas) continue
  if(name==='robot') canvas.dataset.listen='btn-dst-crash'
  if(name==='silicon') canvas.dataset.listen='target-menu'
  animate(canvas,factory)
}
