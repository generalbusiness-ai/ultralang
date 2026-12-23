import {createSound} from './resonance.js'

// Use the position of the actual heart, even when the examples wrap on mobile.
const control=document.getElementById('sound')
const heart=document.querySelector('.heartbeat .vista')
const sound=createSound()
let enabled=false
function score(){
  if(!enabled)return
  const bounds=heart.getBoundingClientRect()
  const middle=scrollY+bounds.y+(bounds.height-innerHeight)/2
  const length=document.documentElement.scrollHeight-innerHeight
  const phase=scrollY<middle?.515*scrollY/Math.max(1,middle):
    .515+.485*(scrollY-middle)/Math.max(1,length-middle)
  sound.travel(phase)
}
function sync(){
  control.setAttribute('aria-pressed', String(enabled))
  control.title=enabled?'Mute sound':'Enable sound'
  control.setAttribute('aria-label',control.title)
  score()
}
control.onclick=async()=>{
  control.disabled=true
  try {
    if(enabled) {sound.stop();enabled=false}
    else enabled=await sound.start()
    sync()
  }catch{
    control.title='Sound is unavailable in this browser'
    control.setAttribute('aria-label',control.title)
  }finally{control.disabled=false}
}
addEventListener('scroll',score,{passive:true})
addEventListener('resize',score)
addEventListener('pagehide',()=>{sound.stop();enabled=false;sync()})
document.addEventListener('click',e=>{
  if(!enabled || !e.target.closest('button,a,summary') || e.target.closest('#motion,#sound'))return
  sound.touch(e.target.closest('.explore-vista,.specimen')?.85:.27)
})
if(window.AudioContext || window.webkitAudioContext)control.hidden=false
