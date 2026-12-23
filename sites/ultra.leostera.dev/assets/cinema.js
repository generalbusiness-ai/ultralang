import {createCosmic} from './cosmic.js'

const preference = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)')
const paused = () => preference.matches || document.documentElement.dataset.motion==='paused'
const clamp = n => Math.max(0,Math.min(1,n))
const smooth = n => clamp(n)**2*(3-2*clamp(n))
const {sin, cos, PI} = Math

// Back-project bright samples of the human scan into a shallow volume. Points
// nearest the cheek and temple release into the stream behind the skull.
function particles(image,w,h) {
  const sample=document.createElement('canvas')
  sample.width=w;sample.height=h
  const ctx=sample.getContext('2d')
  ctx.drawImage(image,0,0,w,h)
  const pixels=ctx.getImageData(0,0,w,h).data
  const points=[]
  let seed=417
  const r=()=>((seed=Math.imul(seed,16807)>>>0)/4294967296)
  for(let i=0;i<18500;i++){
    const x=Math.floor(w*r()*.56),y=Math.floor(h*r())
    const energy=pixels[(x+y*w)*4]/255
    if(energy<.38) continue
    const z=Math.sqrt(Math.max(0,1-((x-480)/570)**2-((y-385)/530)**2))
    points.push({x,y,z:z*155+energy*15,seed:r(),phase:r(),energy})
  }
  return points
}

async function portrait(image) {
  const face=new Image()
  face.src='/assets/human.png'
  await face.decode()
  const w=image.naturalWidth,h=image.naturalHeight
  const cloud=particles(face,w,h)
  // The two images are registered at the profile. The moving boundary follows
  // a radius from the ear, with separate speeds for different depths.
  let exposure=0, flipped=false, aim=0
  const draw=(ctx,f)=>{
    const {t,dt,scroll,x,y,hover,paused}=f
    // The boundary runs backwards too. It follows the reader, even when
    // they linger above the face or return from farther down the page.
    const progress=paused?1:smooth((scroll-.075)/.415)
    const choice=flipped?0:progress
    exposure=paused?choice:exposure+(choice-exposure)*(1-Math.exp(-dt*4.8))
    aim+=((hover?1:0)-aim)*Math.min(1,dt*5)
    const rad=8+exposure*805
    const ox=.176*w,oy=.46*h
    ctx.drawImage(face,0,0,w,h)
    ctx.save()
    ctx.beginPath()
    for(let i=0;i<=280;i++){
      const a=PI*2*i/280
      const r=rad+sin(11*a+2*t)*14+sin(21*a+t*3)*4
      ctx.lineTo(ox+cos(a)*r,oy+sin(a)*r)
    }
    ctx.closePath()
    ctx.clip()
    ctx.drawImage(image,0,0,w,h)
    ctx.restore()

    ctx.save()
    ctx.globalCompositeOperation='lighter'
    const wobble=sin(t*.61)*.033
    const angle=cos(t*.39)*.07+(scroll-.5)*.26
    for(const p of cloud){
      const q=(p.phase+t*(.09+.17*p.seed))%1
      let lift=Math.max(0,1-p.x/(w*.52))
      const d=Math.hypot(ox-p.x,oy-p.y)
      const boundary=clamp(1-Math.abs(rad-d)/52)
      const force=hover?aim*clamp(1-Math.hypot(x-p.x,y-p.y)/148):0
      const drift=q*q*lift*lift
      const z=p.z+drift*290-128
      const lens=1170/(1170-z*.55)
      const u=ox+((p.x-ox)*cos(angle)+z*sin(angle))*lens - drift*420 - force*45
      const v=oy+((p.y-oy)*cos(wobble)+z*sin(wobble))*lens+drift*92*sin(5*q+p.y*.016+t*.5)
      const size=.72+p.seed*1.8+boundary+force
      ctx.globalAlpha=clamp(sin(PI*q)*(.33+lift*.42+boundary*.62+force*.56)*p.energy)
      ctx.fillStyle=boundary>.3 || (p.seed>.96 && d<rad) ? '#7cdfff': p.seed>.8?'#ffd56d':'#ff8e22'
      ctx.fillRect(u,v,p.phase>.93&&p.x<430?size*6:size,size)
    }
    if (rad>120){
      ctx.globalAlpha=clamp((rad-120)/120)*.85
      // The coupling has oppositely rotating illuminated tracks.
      for(let i=0;i<3;i++){
        const r=[66,91,119][i]
        const a=t*(i===1?-.48:.26)+i*2*PI/3
        ctx.beginPath()
        ctx.ellipse(ox,oy,r*.8,r,.095,a,a+.8)
        ctx.lineWidth=i===2?1.7:2.6
        ctx.strokeStyle=i===2?'#76e1ff':'#ffb65a'
        ctx.stroke()
      }
    }
    ctx.restore()
  }
  draw.activate=()=>{flipped=!flipped}
  return draw
}

async function mount(canvas,make) {
  const holder=canvas.parentElement
  const button=holder.nextElementSibling
  const image=holder.querySelector('img')
  if(!canvas.getContext('2d')) return
  const kind=canvas.dataset.vista
  const construct=await make()
  const draw=await construct(image)
  const w=image.naturalWidth,h=image.naturalHeight
  const f={image,w,h,t:0,dt:0,age:100,x:w*.5,y:h*.5,hover:false,scroll:0,paused:paused()}
  let visible=false,dirty=true,last=0,scale=1,dx=0,dy=0
  const running=()=>visible && !document.hidden && !paused()
  const engine=createCosmic(canvas,{
    idle:()=>!running(),settleFrames:1,
    onResize(){dirty=true},
    render(ctx,state){
      if (!visible || !state.w || !state.h || document.hidden) return
      const now=performance.now()
      if (!dirty && (!running() || now-last<32)) return
      const box=canvas.getBoundingClientRect()
      f.paused=paused()
      f.dt=f.paused?0:Math.min(.08,(now-last)/1000)
      const position=clamp((innerHeight-box.top)/(innerHeight+box.height))
      const gap=position-f.scroll
      f.scroll=f.paused?.5:f.scroll+gap*(1-Math.exp(-8*f.dt))
      f.energy=Math.sin(PI*f.scroll)**2
      f.drift=Math.min(1,Math.abs(gap)*4)
      f.t+=f.dt*(.52+.52*f.energy+.72*f.drift)
      f.age+=f.dt
      last=now
      dirty=false
      const compact=innerWidth<=805
      const profile=kind==='portrait'
      scale=compact?Math.max(state.w/w,state.h/h):
        Math.min(state.w/w*(profile?1:1.035),state.h/h*1.1)
      dx=(state.w-w*scale)*(profile?(compact?.09:0):(compact?.945:1))
      // The text column widens on tablets. Keep the chin and the coronary
      // branches outside the code panels while leaving the artwork full size.
      if (!compact && innerWidth<=1020) {
        if (profile) dx-=state.w*.05
        if (kind==='heartbeat') dx+=state.w*.056
      }
      if (kind==='crowd') {
        scale=Math.max(state.w/w,state.h/h)
        dx=(state.w-w*scale)/2
      }
      dy=(state.h-h*scale)*(kind==='crowd'?.81:.5)
      // A gentle camera advance registered on the temple, circuit and sun.
      // Keep the painted silhouette on its original side of the text.
      const gain=kind==='crowd'?.084:profile?.032:.047
      const push=f.paused?0:gain*smooth(f.scroll)
      dx-=w*scale*push*(profile?.48:kind==='crowd'?.5:.67)
      dy-=h*scale*push*(kind==='crowd'?.78:.54)
      scale*=1+push
      ctx.save()
      ctx.fillStyle='#000'
      ctx.fillRect(0,0,state.w,state.h)
      ctx.translate(dx,dy)
      ctx.scale(scale,scale)
      draw(ctx,f)
      // Blend the particle trails into the chapter when the text is taller.
      if (dy>0.5) {
        const edge=ctx.createLinearGradient(0,0,0,h)
        edge.addColorStop(0,'#000')
        edge.addColorStop(.055,'#0000')
        edge.addColorStop(.945,'#0000')
        edge.addColorStop(1,'#000')
        ctx.fillStyle=edge
        ctx.fillRect(0,0,w,h)
      }
      ctx.restore()
      if(!f.paused){
        ctx.fillStyle='rgba(0,0,0,'+(.54*(1-smooth(f.energy*1.36)))+')'
        ctx.fillRect(0,0,state.w,state.h)
      }
      holder.classList.add('playing')
    }
  })
  function refresh(){dirty=true;last=performance.now();engine.wake('story')}
  new ResizeObserver(engine.resize).observe(holder)
  new IntersectionObserver(([entry])=>{
    visible=entry.isIntersecting
    if(!visible)f.scroll=entry.boundingClientRect.top<0?1:0
    refresh()
  }).observe(holder)
  preference.addEventListener('change',refresh)
  document.addEventListener('motionchange',refresh)
  document.addEventListener('visibilitychange',refresh)
  function move(e) {
    const rect=canvas.getBoundingClientRect()
    f.x=(e.clientX-rect.left-dx)/scale
    f.y=(e.clientY-rect.top-dy)/scale
    f.hover=true
  }
  button.hidden=false
  button.addEventListener('pointermove',move)
  button.addEventListener('pointerenter',move)
  button.addEventListener('pointerleave',()=>{f.hover=false})
  button.addEventListener('click',e=>{
    if(e.detail && e.pointerType!=='touch') move(e)
    f.age=0
    draw.activate?.()
    refresh()
  })
}

// Fetch the large textures only as their chapter approaches the viewport.
const scenes={
  portrait:async()=>portrait,
  crowd:async()=>{const {procession}=await import('./procession.js');return ()=>procession},
  heartbeat:async()=>{const {pulse}=await import('./pulse.js');return ()=>pulse},
  eclipse:async()=>{const {horizon}=await import('./horizon.js');return ()=>horizon}
}
const approach=new IntersectionObserver(entries=>{
  for(const entry of entries){
    if(!entry.isIntersecting) continue
    const el=entry.target
    approach.unobserve(el)
    const image=el.parentElement.querySelector('img')
    image.loading='eager'
    image.decode().then(()=>mount(el,scenes[el.dataset.vista])).catch(()=> {
      // Keep the native background if high-resolution imagery is unavailable.
      el.parentElement.classList.remove('playing')
    })
  }
},{rootMargin:'850px 0px'})
document.querySelectorAll('canvas[data-vista]').forEach(el=>approach.observe(el))
