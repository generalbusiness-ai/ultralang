// Exercise the compiled examples without a browser, renderer or sound device.
// Run after build-graphics.sh with node src/graphics/tests/check-graphics.mjs.
import assert from 'node:assert/strict'
import {existsSync, readFileSync} from 'node:fs'

const site = new URL('../../../',import.meta.url)
const root = existsSync(new URL('public/wasm/',site)) ? new URL('public/',site) : site

const exercise = {
  snake(w, tick) {
    const x = w.web_head_x(), y = w.web_head_y()
    w.web_turn(w.web_gesture(0n,-30n,0n,0n))
    w.web_turn(w.web_gesture(-30n,0n,1n,0n))
    for (let i=0;i<24;i++) tick()
    assert.equal(w.web_direction(),3n)
    assert(w.web_head_x()<x && w.web_head_y()<y)
  },
  tetris(w, tick) {
    const old = w.web_piece_kind()
    const drop = w.web_gesture(0n,32n,0n,0n)
    assert.equal(drop,256n+44n)
    assert(tick(Number(drop & 255n))>0n)
    assert.notEqual(w.web_piece_kind(),old)
  },
  asteroids(w, tick) {
    const before = w.web_heading()
    tick(79)
    assert.notEqual(w.web_heading(),before)
  },
  galaga(w, tick) {
    for (let i=0;i<15;i++) tick()
    assert.equal(w.web_mode(),1n)
    tick(40)
    assert.equal(w.web_mode(),2n)
  },
  doomlike(w, tick, present) {
    // Each successful shot must animate its own model and consume the
    // right number of rounds. Rendering must never advance combat.
    for (const [slot,cost] of [[1,0n],[2,2n],[3,1n]]) {
      tick(29+slot)
      assert.equal(w.web_weapon(),BigInt(slot))
      const ready = present(), ammo = w.web_rounds()
      tick(44)
      assert.equal(w.web_kills(),1n)
      assert.equal(w.web_rounds(),ammo-cost)
      const fired = present()
      assert.deepEqual(present(),fired)
      // Sample the lower part of the weapon, clear of the minimap and sky.
      const gun = 640*300+400
      assert(fired.slice(gun,gun+200).some((c,i)=>c!==ready[gun+i]))
      const delay = Number(w.web_cooldown())
      assert(delay>0 && delay<=24)
      for (let i=0;i<delay;i++) tick()
      assert.equal(w.web_cooldown(),0n)
    }
  },
  life_studio(w, tick) {
    tick(6)
    assert.equal(w.web_population(),0n)
    w.web_begin_stroke(64n,80n,1n)
    w.web_stroke(104n,80n,1n)
    assert.equal(w.web_population(),6n)
    w.web_begin_stroke(64n,80n,4n)
    assert.equal(w.web_population(),5n)
  },
  synth_seq(w, tick) {
    tick(31)
    assert.equal(w.web_preset(),2n)
    let pcm=0, samples=0, peak=0
    for (let i=0;i<60;i++) {
      pcm+=Number(tick())
      const n=Number(w.web_resample(44100n,BigInt(i===0)))
      samples+=n
      const clip=new Int32Array(w.memory.buffer,Number(w.web_converted()),n)
      for (const s of clip) peak=Math.max(peak,Math.abs(s))
    }
    assert.equal(pcm,8000)
    assert.equal(samples,44100)
    assert(peak>0 && peak<=32768)
  }
}

for (const [slug, test] of Object.entries(exercise)) {
  const file = new URL('wasm/examples/'+slug+'.wasm',root)
  const module = new WebAssembly.Module(readFileSync(file))
  assert.deepEqual(WebAssembly.Module.imports(module),[])
  const w = new WebAssembly.Instance(module).exports
  const keys = w.web_start()
  const bytes = 4n*w.web_width()*w.web_height()
  const src=w.alloc(bytes), dst=w.alloc(bytes)
  const tick = (...codes) => {
    const input = new Uint8Array(w.memory.buffer,Number(keys),256)
    input.fill(0)
    for (const code of codes) input[code]=1
    return w.web_frame(src,keys,1n)
  }
  const present = () => {
    w.web_present(src,dst,0n)
    const pixels = new Uint32Array(w.memory.buffer,Number(dst),Number(bytes/4n))
    assert(pixels.every(c => c>>>24===255))
    assert(pixels.some(c => c!==pixels[0]))
    return pixels.slice()
  }
  w.web_session(1n,1n)
  assert.equal(w.web_active(),0n)
  w.web_frame(src,keys,0n)
  const before=present()
  const selection=w.web_run(1n)
  if (selection) tick(Number(selection))
  test(w,tick,present)
  tick()
  const after=present()
  assert(after.some((c,i)=>c!==before[i]))
  assert.deepEqual(present(),after)
  w.web_pause()
  assert.equal(w.web_active(),0n)
  console.log(slug,'passed')
}
