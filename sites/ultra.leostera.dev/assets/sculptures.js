import { createCosmic } from './cosmic.js'

const {sin,cos,min,max,abs,PI} = Math
const turn = 2*PI
const reduced = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)')
const copper = [179,66,16], gold = [247,143,35], bone = [255,224,167], ice = [112,204,215]

function sculpture(kind) {
  let seed = 9034
  function rand() {
    seed = (Math.imul(1664525,seed)+1013904223) >>> 0
    return seed/4294967296
  }
  const dots = []
  // Each grain has its own breakaway vector. It returns to the same place
  // on the moving object after a pointer or keyboard interaction.
  function dot(x,y,z,color,gain,group=0,phase=0) {
    const q = turn*rand(), d = 8+75*rand()**2
    dots.push({x,y,z,color,gain,group,phase,dx:d*cos(q),dy:d*sin(q)*.63,noise:rand()})
  }
  function sphere(x,y,z,r,count,group) {
    const step = PI*(3-Math.sqrt(5))
    for (let i=0;i<count;i++) {
      const v=2*(i+.5)/count-1
      const u=Math.sqrt(1-v*v), a=i*step
      const radius = r*(i%9 ? 1 : .6)
      const light = .45+.85*max(0, u*cos(a)-v)
      const color = i%13===0 ? ice : v<-.4 ? bone : i%3 ? gold : copper
      dot(x+radius*u*cos(a),y+radius*v,z+radius*u*sin(a),color,light,group)
    }
  }
  if (kind==='search') {
    // Cut-glass lens, focus marks and a knurled handle floating in front
    // of a perforated page. The reading head sweeps along the rows.
    for (let i=0;i<4800;i++) {
      const a=rand()*turn, b=rand()*turn
      const r=47+4.1*cos(b)+(i%11===0?5:0)
      const c=i%11===0 ? bone : cos(b)>.45 ? gold : copper
      dot(r*cos(a),r*sin(a),10+6*sin(b),c,.35+rand(),1)
    }
    for (let i=0;i<720;i++) {
      const a=i*turn/720, r=i%5 ? 39 : 36
      dot(r*cos(a),r*sin(a),16,i%17 ? bone : ice,1.3,1)
    }
    for (let i=0;i<1650;i++) {
      const d=49+rand()*77, a=rand()*turn, r=d<64?5:9
      const u=r*cos(a)
      dot(.773*d-.635*u,.635*d+.773*u,9+r*sin(a),d<66||d>119?bone:i%4?gold:copper,
        (.18+rand())*(d>66&&Math.floor(d)%4===0?.32:1),1)
    }
    for (let row=0; row<15; row++) {
      const y=-61+row*8.6
      const length=75+rand()*108
      for (let i=0;i<185;i++) {
        const x=-94+rand()*length
        if (sin(x*.27+row)<-.65) continue
        dot(x,y+rand()*2,-29,row===6?gold:bone,.28+rand()*.64,2)
      }
    }
  } else if (kind==='storage') {
    // Three platters on a spindle. The spiral tracks and index stripes
    // rotate with the platters, rather than with the camera.
    for (let level=-1;level<=1;level++) {
      for (let i=0;i<3650;i++) {
        const a=rand()*turn
        const track=i%4===0
        const r=track ? 22+Math.floor(rand()*13)*4.3 : 77+rand()*1.4
        const y=level*45+(track?-7:rand()*13-6.5)
        const stripe=sin(12*a)>.97
        const col=stripe ? bone : track ? gold : sin(a*6)>.4 ? gold : copper
        dot(r*cos(a),y,r*sin(a),col,track ? .5+rand()*.6:.36+rand()*.74,level)
      }
      for (let i=0;i<620;i++) {
        const a=turn*i/620
        const r=i%3?78:19
        dot(r*cos(a),level*45-7,r*sin(a),i%3?gold:bone,1.24,level)
      }
    }
    for (let i=0;i<1250;i++) {
      const a=rand()*turn
      dot(12*cos(a),rand()*116-58,12*sin(a),i%12?bone:ice,.4+rand()*.7)
    }
  } else {
    // A central router with six orbiting peers. Each service owns an arc
    // carrying a repeating pulse in one direction.
    sphere(0,0,0,27,2100,0)
    for(let i=0;i<6;i++) {
      const a=i*turn/6
      const x=98*cos(a), y=sin(a*2+.65)*19, z=91*sin(a)
      sphere(x,y,z,14,650,i+1)
      for(let j=0;j<480;j++) {
        const u=rand(), arc=sin(u*PI)*(i%2?1:-1)
        dot(x*u+cos(a)*arc*6,y*u+arc*(18+rand()*3),z*u+arc*18,
          i%3===0?ice:gold,.19+rand()*.46,i+1,u)
      }
    }
    for(let i=0;i<2300;i++) {
      const a=rand()*turn, r=i%3 ? 37 : 101
      dot(r*cos(a),r===37?sin(a)*25:sin(2*a+.65)*19,r*sin(a),i%3?bone:copper,.19+rand()*.54)
    }
  }
  for (let i=0;i<640;i++) {
    const a=rand()*turn, r=54+rand()*118
    dot(cos(a)*r, (rand()-.5)*113, sin(a)*r, i%8 ? copper : bone,rand()*.6,-9,rand())
  }
  return dots
}

// Accumulate the projected light on a small independent plate. Bilinear
// splats preserve sub-pixel motion, even on low-density screens.
function expose(canvas) {
  const kind=canvas.dataset.program
  const search=kind==='search', disk=kind==='storage'
  const dots=sculpture(kind)
  const plate=document.createElement('canvas')
  const surface=plate.getContext('2d')
  const anchor=canvas.closest('a')
  let pixels, visible=false, dirty=true, clock=0, last=0
  let focus=0, px=0, py=0, target=0, mx=0, my=0
  const running=()=>visible&&!document.hidden&&!reduced.matches&&document.documentElement.dataset.motion!=='paused'
  function render(ctx,{w,h,t}) {
    const moving=running()
    if (!visible || document.hidden || !w || !h || (!dirty && (!moving || t-last<1/27))) return
    const dt=last ? min(.075,t-last) : 0
    last=t
    if (moving) {
      clock+=dt
      const spring=1-Math.exp(-dt*5.5)
      focus+=(target-focus)*spring
      px+=(mx-px)*spring
      py+=(my-py)*spring
    }
    dirty=false
    const width=Math.ceil(w*1.65), height=Math.ceil(h*1.65)
    if (plate.width!==width || plate.height!==height || !pixels) {
      plate.width=width
      plate.height=height
      pixels=surface.createImageData(width,height)
    }
    const pixelsRGB=pixels.data
    pixelsRGB.fill(0)
    const scale=min(width/273,height/(search ? 195 : disk ? 206 : 218))
    const yaw=(search ? .38*sin(clock*.76)+.13:clock*(disk ? .56 : .31)+.37) + px*focus*.58
    const pitch=(search ? -.19 : disk ? .34 : .57) + .07*sin(clock*.69) + py*focus*.15
    const ca=cos(yaw), sa=sin(yaw), cb=cos(pitch), sb=sin(pitch)
    const sx=-19+12*sin(clock*.71)+px*focus*15, sy=-16+4*sin(clock*.93)
    const pointerX=px*width/(2*scale), pointerY=py*height/(2*scale)
    for (const p of dots) {
      let x=p.x,y=p.y,z=p.z,g=p.gain
      if (p.group===-9) {
        y+=sin(p.phase*turn+clock)*9
        g*=.65+.35*sin(clock*1.9+p.phase*turn)
      } else if (search) {
        if (p.group===1) {
          x+=sx
          y+=sy
          z+=12*focus
        } else {
          const r=(x-sx)**2+(y-sy)**2
          if (r<1500) {
            x+=.19*(x-sx)
            y+=.19*(y-sy)
            g*=2
          }
        }
      } else if (disk) {
        y+=p.group*(2*sin(clock*1.45)+focus*8)
        if (abs((clock*49)%150-75-y)<3) g*=1.7
      } else {
        if (p.group>0) {
          const expand=1+focus*.065
          x*=expand
          z*=expand
          if (p.phase>0) {
            const spot=(clock*.54+p.group*.31)%1
            if (abs(spot-p.phase)<.055) g*=6
          }
        }
      }
      const u=x*ca-z*sa, depth=x*sa+z*ca
      const v=y*cb+depth*sb, d=depth*cb-y*sb
      const lens=440/(440-d)
      let a=u*lens, b=v*lens
      if (focus>.001) {
        const r=(a-pointerX)**2+(b-pointerY)**2
        const dissolve=focus*max(0,1-r/3400)*(.22+p.noise)
        a+=p.dx*dissolve
        b+=p.dy*dissolve
        g*=1+.65*dissolve
      }
      const fx=width/2+a*scale, fy=height/2+b*scale
      const ix=fx|0, iy=fy|0
      if (ix<1||iy<1||ix>=width-1||iy>=height-1) continue
      const tx=fx-ix, ty=fy-iy
      const light=g*max(.17,1+d*.008)*min(1.55,scale*1.08)
      const color=p.color
      for(let k=0;k<4;k++) {
        const i=4*((iy+(k>>1))*width+ix+(k&1))
        const gain=light*(k&1?tx:1-tx)*(k&2?ty:1-ty)
        pixelsRGB[i]+=color[0]*gain
        pixelsRGB[i+1]+=color[1]*gain
        pixelsRGB[i+2]+=color[2]*gain
        pixelsRGB[i+3]=255
      }
    }
    // Keep sparse dust translucent against the page instead of stamping
    // opaque black squares around the faintest samples.
    for (let i=0;i<pixelsRGB.length;i+=4) {
      if (pixelsRGB[i+3] && pixelsRGB[i]+pixelsRGB[i+1]+pixelsRGB[i+2]<64) {
        pixelsRGB[i]*=4
        pixelsRGB[i+1]*=4
        pixelsRGB[i+2]*=4
        pixelsRGB[i+3]=64
      }
    }
    surface.putImageData(pixels,0,0)
    ctx.clearRect(0,0,w,h)
    ctx.drawImage(plate,0,0,w,h)
    ctx.save()
    ctx.globalCompositeOperation='lighter'
    ctx.globalAlpha=.44
    ctx.filter='blur(2.6px)'
    ctx.drawImage(plate,0,0,w,h)
    ctx.restore()
  }
  const scene=createCosmic(canvas,{idle:()=>!running(),settleFrames:1,onResize(){dirty=true},render})
  function refresh() {
    dirty=true
    last=0
    if (visible) scene.wake('motion')
  }
  function inspect(event) {
    target=Number(anchor.matches(':hover,:focus-visible'))
    const rect=canvas.getBoundingClientRect()
    mx=event.pointerType ? max(-1,min(1,(event.clientX-rect.left)*2/rect.width-1)) : 0
    my=event.pointerType ? max(-1,min(1,(event.clientY-rect.top)*2/rect.height-1)) : 0
    if (running()) scene.wake('inspect')
  }
  new ResizeObserver(scene.resize).observe(canvas)
  new IntersectionObserver(([entry])=>{ visible=entry.isIntersecting; refresh() }).observe(canvas)
  for (const name of ['pointermove','pointerenter','pointerleave','focus','blur']) anchor.addEventListener(name,inspect)
  document.addEventListener('motionchange', refresh)
  document.addEventListener('visibilitychange', refresh)
  reduced.addEventListener('change', refresh)
}

for (const canvas of document.querySelectorAll('[data-program]')) {
  if (canvas.getContext('2d')) expose(canvas)
}
