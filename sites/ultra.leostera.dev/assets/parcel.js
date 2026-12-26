import { instrument } from './bench-scenes.js'

// A packet of three etched plates. Let the cursor separate the layers
// while keeping the drawing still when motion is disabled.
const canvas = document.querySelector('#parcel')
let hover = 0, spread = 0
const tau = Math.PI * 2
const seed = n => {
  const a = Math.sin(n * 34.124 + 3.01) * 7894.23
  return a - Math.floor(a)
}
const points = Array.from({length:1150}, (_,i) => [seed(i), seed(i+2032),seed(i+9106)])
function draw(ctx, {w,h}, t, resized, moving) {
  const s = Math.min(h/3.05, w/4.4)
  const x0 = w * .61, y0 = h * .5
  spread = moving ? spread + (hover-spread)*.08 : 0
  const theta = .73 + Math.sin(t*.42)*.16
  const sin = Math.sin(theta), cos = Math.cos(theta)
  const project = (x,y,z) => [x0+s*(x*cos-y*sin),y0+s*(.43*(x*sin+y*cos)-z)]
  const glow=ctx.createRadialGradient(x0,y0,0,x0,y0,s*2.7)
  glow.addColorStop(0,'#ad54094f')
  glow.addColorStop(1,'#c5710000')
  ctx.fillStyle=glow
  ctx.fillRect(0,0,w,h)
  ctx.fillStyle='#ffb651'
  for(const [i,j,k] of points) {
    const u = (i+t*(.025+k*.022))%1
    const envelope=.4+Math.abs(u-.61)*1.5
    const y=y0+s*((j-.5)*envelope*1.7+.3*Math.sin(u*8+t*.52+k*.63))
    ctx.globalAlpha=(.1+.85*k*k)*Math.sin(u*Math.PI)
    ctx.fillRect(u*w,y,.6+1.25*k,.6+1.25*k)
  }
  ctx.globalAlpha=1
  function line(a,b,color,width=1){
    ctx.beginPath()
    ctx.moveTo(...a)
    ctx.lineTo(...b)
    ctx.lineWidth=width
    ctx.strokeStyle=color
    ctx.stroke()
  }
  function face(vertices,color,border){
    ctx.beginPath()
    for (const point of vertices) ctx.lineTo(...point)
    ctx.closePath()
    ctx.fillStyle=color
    ctx.fill()
    ctx.strokeStyle=border
    ctx.lineWidth=.9
    ctx.stroke()
  }
  for (let layer=-1;layer<=1;layer++){
    const z=layer*(.56+spread*.12)+.17+.042*Math.sin(t*1.4+layer)
    const p=(x,y,d=0)=>project(x,y,z+d)
    for(const axis of [0,1]){
      const q=(u,v)=>axis?p(1,u,v):p(u,1,v)
      face([q(-1,0),q(1,0),q(1,-.31),q(-1,-.31)],axis?'#4a2108':'#211305','#e88a33')
      for(let n=0;n<=36;n++){
        const u=n/18-1
        line(q(u,-.06),q(u,-.245),n%4?'#e17b3572':'#ffbc6e',n%4?.65:1.5)
      }
      line(q(-1,-.31),q(1,-.31),'#ffb453',1.5)
    }
    face([p(-1,-1),p(1,-1),p(1,1),p(-1,1)],'#211205','#ffb255')
    for(let n=0;n<=34;n++){
      const x=n/17-1
      line(p(x,-1),p(x,1),'#e17b354c',.68)
      line(p(-1,x),p(1,x),'#e17b354c',.68)
      for(let j=0;j<=34;j++) {
        const y=j/17-1
        const [u,v]=p(x,y)
        const d = Math.max(Math.abs(x),Math.abs(y))
        const trail=.5+.5*Math.cos((x+y)*3.6-t*1.2)
        ctx.globalAlpha=.36+trail*.54
        ctx.fillStyle=d>.94?'#ffe8b2':'#ffac36'
        const a=d>.94?1.75:.62+trail*.68
        ctx.fillRect(u-a/2,v-a/2,a,a)
      }
    }
    ctx.globalAlpha=1
    for(const r of [.46,.59,.79]) {
      face([p(-r,-r),p(r,-r),p(r,r),p(-r,r)],'#0000',r===.59?'#ffbb64':'#d5934a88')
    }
    for(let i=0;i<10;i++) {
      const u=(i-4.5)*.069
      line(p(u,-.31),p(u,.3),i%3?'#dc7c2a':'#ffeab5',1.9)
    }
  }
}
const scene=instrument(canvas, draw)
canvas.addEventListener('pointerenter',()=>{hover=1;scene?.redraw()})
canvas.addEventListener('pointerleave',()=>{hover=0;scene?.redraw()})
