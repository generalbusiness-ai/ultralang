import {createCosmic} from './cosmic.js'

// One persistent volume shared by all the sections of the page. Parallax is
// integrated separately for the foreground and the much finer distant dust.
const canvas=document.createElement('canvas')
canvas.id='air'
canvas.setAttribute('aria-hidden','true')
const {cos,sin,abs,exp,min,max,PI}=Math
const clamp=n=>min(1,max(0,n))
const wrap=n=>n-Math.floor(n)
const sleep=()=>document.hidden || document.documentElement.dataset.motion==='paused'
let serial=33655
function random() {return (serial=serial*16807%2147483647)/2147483647}
const dust=Array.from({length:2400},()=>({
  x:random(),y:random(),depth:random()**2,phase:random()*2*PI,
  mass:.3+random()*.7,blue:random()>.961
}))
let dirty=true, last=0, t=0, drift=window.scrollY,wind=0
let x=-1,y=-1,near=0,view
const cursor=e=>{
  if(e.pointerType==='mouse'){x=e.clientX;y=e.clientY;near=1}
}
function refresh(){last=0;dirty=true;view.wake('air')}
function illuminate(ctx,{w,h}){
  if(!w || !h || document.hidden)return
  const now=performance.now()
  if(!dirty && (sleep() || now-last<42))return
  const dt=sleep() || !last?0:min(.08,(now-last)/1000)
  t+=dt;last=now;dirty=false
  const move=scrollY-drift
  const ease=1-exp(-dt*5.5)
  drift+=move*ease
  wind+=(min(1,abs(move)*.008)-wind)*ease
  near*=exp(-dt*1.9)
  const count=min(dust.length,Math.round(w*h/805)+115)
  const edge=max(32,(w-1080)/2)
  ctx.clearRect(0,0,w,h)
  ctx.save()
  for(let i=0;i<count;i++){
    const p=dust[i]
    const z=p.depth
    const wave=p.phase+t*(.11+.23*z)
    const speed=(.025+.17*z)*drift
    let v=wrap(p.y-(t*(4+z*11)*p.mass+speed)/(h+80))*(h+80)-40
    let u=p.x*(w+80)-40+sin(wave+v*.006)*(8+z*22)+12*sin(t*.15+v*.009)
    if(near>.03){
      const du=u-x,dv=v-y
      const push=exp(-(du*du+dv*dv)/8200)*near*.49*z
      u+=push*(du-dv*.6);v+=push*(dv+du*.6)
    }
    const outer=clamp((edge+100-min(u,w-u))/(edge+58))
    const glint=.66+.34*sin(wave*1.85+v*.0045)
    const light=(.099+.29*outer+.09*wind)*glint*(.35+.65*p.mass)
    const r=.58+1.18*z
    ctx.fillStyle=p.blue?'#94d8f8':p.mass>.77?'#ffd18a':'#ff922b'
    ctx.globalAlpha=light
    ctx.fillRect(u,v,r,r*(1+wind*z*2.7))
    if(z>.77){
      ctx.globalAlpha=light*.11
      ctx.fillRect(u-r,v-r,3*r,3*r)
    }
  }
  ctx.restore()
}
if(canvas.getContext('2d')){
  document.body.prepend(canvas)
  view=createCosmic(canvas,{idle:sleep,settleFrames:1,onResize(){dirty=true},render:illuminate})
  document.addEventListener('motionchange',refresh)
  document.addEventListener('visibilitychange',refresh)
  addEventListener('pointermove',cursor,{passive:true})
}
