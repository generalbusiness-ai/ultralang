// After building the site run node src/graphics/tests/ashfall.mjs
import assert from 'node:assert/strict'
import {existsSync, readFileSync} from 'node:fs'

const site = new URL('../../../', import.meta.url)
const root = existsSync(new URL('public/assets/ashfall.js',site)) ? new URL('public/',site) : site
const file = process.argv[2] || new URL('wasm/examples/ashfall.wasm',root)
const {instance,module} = await WebAssembly.instantiate(readFileSync(file))
assert.deepEqual(WebAssembly.Module.imports(module),[],'Game code requires a host callback')
const run = (key,...args)=>Number(instance.exports['web_'+key](...args.map(BigInt)))
const distance = (x,y)=>Math.hypot(run('x')-x,run('y')-y)
const select = (id,touch)=>run('pointer',run('target_x',id),run('target_y',id),1,touch)
run('boot')
// With deliberately blank artwork the game still draws its own UI and
// synthesizes non-silent audio. Both buffers are readable without a DOM.
const pixels=new Uint32Array(instance.exports.memory.buffer,run('draw'),run('width')*run('height'))
assert.ok(new Set(pixels).size>3,'Missing software-rendered HUD')
const samples=new Int16Array(instance.exports.memory.buffer,run('mix',2048,48000),2048)
assert.ok(samples.some(x=>x>0)&&samples.some(x=>x<0),'Missing PCM')
assert.equal(run('mix',4097,48000),0,'Unbounded audio request')
// Projected body centers account for the changing position of the camera.
for(const [x,y] of [[325,853],[854,821]]) {
  const dx=x-run('x'),dy=y-run('y')
  const px=run('target_x',0)+Math.round((dx-dy)*.4)
  const py=run('target_y',0)+28+Math.round((dx+dy)*.2)
  assert.equal(run('pointer',px,py,1,0),9)
  for(let i=0;i<150&&run('goal');i++)run('drive',0,0,0)
  assert.ok(distance(x,y)<9,'Click navigation stalled at a corner')
}
for(const rate of [30,60,90,120,144]){
  run('boot')
  run('action',10)
  for(let i=0;i<rate;i++)run('clock',Math.round((i+1)*1e6/rate)-Math.round(i*1e6/rate))
  assert.equal(run('tick'),60)
  run('clock',1000000)
  assert.equal(run('tick'),60)
}
for(const first of [1,2,3])for(const second of [1,2,3]){
  run('boot')
  select(8,0)
  assert.equal(run('goal'),0,'A sealed gate accepted movement')
  const choices=[first,second]
  let kills=0
  for(let i=0;i<6000&&!run('state');i++){
    if(run('choice')){
      const tick=run('tick')
      run('drive',0,0,0)
      assert.equal(run('tick'),tick,'The fight continued during a choice')
      assert.equal(run('action',20+choices.shift()),1)
      assert.equal(run('action',21),0,'A second blessing was granted')
    }
    const nearest=run('nearest')
    if(!run('goal')){
      let target=nearest
      if(!target){
        for(let k=0;k<run('count');k++)if(run('loot',k)){target=k+1;break}
      }
      if(!target)target=8
      assert.equal(select(target,first===2?1:0),target,'Missed body, drop or gate')
    }
    let buttons=run('hp')<=run('maxhp')/2&&run('potions')?4:0
    if(!run('nova')&&nearest&&distance(run('ex',nearest-1),run('ey',nearest-1))<260)buttons|=2
    if(!nearest)buttons|=1 // Holding attack must not cancel walking to the open gate.
    const alive=run('alive')
    run('drive',0,0,buttons)
    kills+=Math.max(0,alive-run('alive'))
    assert.equal(run('tile',Math.round(run('x')/100),Math.round(run('y')/100)),0)
  }
  assert.equal(run('state'),2,'Failed to win with blessings '+first+' and '+second)
  assert.equal(kills,19)
  assert.equal(choices.length,0)
  assert.ok(run('level')>1&&run('gold')>0&&run('hp')>0)
}
console.log('Ashfall passed corner navigation, refresh rates and all nine blessing paths')
