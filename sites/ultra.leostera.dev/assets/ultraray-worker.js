import {makeThread, frameBase} from './ultraray-thread.js'

const page = 65536
const limit = 12288 // 768 MiB virtual ceiling. Grow only on demand.
const previewBase = 1024 * page
const fullBase = 1536 * page
const sleep = () => new Promise(resolve => setTimeout(resolve, 0))

// The bare Ultra target defines one private memory capped at 256 MiB.
// Link that memory slot to the host arena instead. All function bodies,
// exports, indices and initial data stay unchanged. No other imports exist.
function linkMemory(bytes, shared) {
  const parts = [bytes.subarray(0, 8)]
  let p = 8, linked = false
  while (p < bytes.length) {
    const start = p, id = bytes[p++]
    let size = 0, shift = 0, value
    do {
      if (p >= bytes.length || shift > 28) throw Error('Bad renderer section.')
      value = bytes[p++]
      size += (value & 127) * (2 ** shift)
      shift += 7
    } while (value & 128)
    if (id === 2) throw Error('The renderer must be a standalone module.')
    if (id === 3) {
      // (import "env" "memory" (memory 16 12288 [shared]))
      parts.push(Uint8Array.of(2, 17, 1, 3, 101, 110, 118, 6, 109, 101, 109, 111, 114, 121,
                              2, shared ? 3 : 1, 16, 128, 96))
    }
    if (id === 5) {
      if (bytes[p] !== 1 || bytes[p + 2] !== 16) throw Error('Unexpected renderer arena.')
      linked = true
    } else parts.push(bytes.subarray(start, p + size))
    p += size
  }
  if (!linked) throw Error('No renderer arena.')
  return new Blob(parts).arrayBuffer().then(data => WebAssembly.compile(data))
}

async function fetchBytes(url, signal) {
  const res = await fetch(url, {signal})
  if (!res.ok) throw Error('Could not load ' + url + ' (' + res.status + ').')
  return new Uint8Array(await res.arrayBuffer())
}

function startLane(module, memory, lane) {
  const worker = new Worker('/assets/ultraray-thread.js', {type:'module'})
  worker.postMessage({module, memory, lane})
  return (job, y, rows) => new Promise((resolve, reject) => {
    worker.onmessage = ({data}) => resolve(data)
    worker.onerror = () => reject(Error('A render thread stopped.'))
    worker.postMessage({job, y, rows})
  })
}

async function initialize(bytes, codec) {
  const parallel = self.crossOriginIsolated && typeof SharedArrayBuffer !== 'undefined' &&
                   typeof Worker !== 'undefined' && navigator.hardwareConcurrency > 1
  const module = await linkMemory(bytes, parallel)
  const memory = new WebAssembly.Memory({initial:32, maximum:limit, shared:parallel})
  const api = new WebAssembly.Instance(module, {env:{memory}}).exports
  const lanes = []
  if (parallel) {
    const workers = Math.min(12, Math.max(2, navigator.hardwareConcurrency - 1))
    for (let i = 0; i < workers; i++) lanes.push(startLane(module, memory, i))
  } else {
    // Same renderer on hosts without cross-origin isolation or nested workers.
    const trace = makeThread(module, memory, 0)
    lanes.push(async (...args) => { await sleep(); return trace(...args) })
  }
  return {memory, module, codec, api, lanes, scenes:new Map()}
}

function reserve(memory, base, size) {
  const extra = Math.ceil((base + size - memory.buffer.byteLength) / page)
  if (extra > 0) memory.grow(extra)
  return new Uint8Array(memory.buffer, base, size)
}

function copyToWasm(api, bytes) {
  const ptr = api.alloc(BigInt(bytes.length))
  new Uint8Array(api.memory.buffer, Number(ptr), bytes.length).set(bytes)
  return ptr
}

async function getScene(engine, job, signal) {
  const {memory, scenes, api, module} = engine
  const {id, full, original, mode} = job
  if (scenes.get(full)?.original === original) return scenes.get(full)
  scenes.delete(full)
  const base = full ? fullBase : previewBase
  const pages = Number(api.web_pages(mode))
  let capacity
  for (let i = 0; i < pages; i++) {
    const path = full ? (original ? 'original/' : 'geometry/') + 'hat-' + i + '.bin'
                      : (original ? 'original.bin' : 'hat.bin')
    if (full) postMessage({id, type:'status', message:'Loading full geometry · ' + (i+1) + '/' + pages})
    const bytes = await fetchBytes('/examples/ultraray/' + path, signal)
    // Reset the scratch allocator without touching the two resident meshes.
    const loader = new WebAssembly.Instance(module, {env:{memory}}).exports
    const payload = loader.web_page(copyToWasm(loader, bytes), BigInt(bytes.length))
    if (!payload) throw Error('Could not unpack the mesh.')
    if (i === 0) {
      capacity = loader.web_capacity(payload)
      const end = full ? limit * page : fullBase
      if (capacity <= 0n || base + Number(capacity) > end) throw Error('Mesh exceeds its allocation.')
      reserve(memory, base, Number(capacity))
    }
    if (!loader.web_unpack(BigInt(base), capacity, payload, BigInt(i), mode)) throw Error('Invalid mesh page.')
  }
  const triangles = Number(api.web_validate(BigInt(base), capacity))
  if (!triangles) throw Error('The mesh did not pass validation.')
  const scene = {base, triangles, original}
  scenes.set(full, scene)
  return scene
}

function saveFrame({id, filename}) {
  try {
    if (engine?.last?.id !== id) throw Error('The frame changed.')
    const {mode, width, height} = engine.last
    // Use a private heap for PNG scratch space, independent of render memory.
    const api = new WebAssembly.Instance(engine.codec).exports
    const frame = new Uint8Array(engine.memory.buffer, frameBase, width * height * 4)
    const encoded = api.web_png(copyToWasm(api, frame), mode)
    if (!encoded) throw Error('PNG encoding failed.')
    const buffer = new Uint8Array(api.memory.buffer, Number(api.web_data(encoded)), Number(api.web_length(encoded))).slice().buffer
    postMessage({type:'png', id, filename, buffer}, [buffer])
  } catch {
    postMessage({type:'png', id})
  }
}

async function render(engine, job, signal) {
  const {id, mode} = job
  const width = Number(engine.api.web_width(mode))
  const height = Number(engine.api.web_height(mode))
  if (!width) throw Error('Invalid display mode.')
  Object.assign(job, {width, height, full:engine.api.web_pages(mode) > 1n})
  engine.last = null
  const {base, triangles} = await getScene(engine, job, signal)
  if (signal.aborted) return
  const workers = engine.lanes.length
  postMessage({id, type:'status', message:'Rendering ' + width + ' × ' + height + '…'})
  const start = performance.now()
  const step = Number(engine.api.web_strip(mode))
  let next = 0, completed = 0
  job.base = base
  await Promise.all(engine.lanes.map(async trace => {
    while (!signal.aborted && next < height) {
      const y = next
      const rows = Math.min(step, height - y)
      next += rows
      const pixels = await trace(job, y, rows)
      if (signal.aborted) return
      completed += rows
      postMessage({id, type:'progress', width, height, y, rows, pixels, fraction:completed/height}, [pixels])
    }
  }))
  if (signal.aborted) return
  engine.last = job
  postMessage({id, type:'done', ms:performance.now()-start, triangles, workers})
}

// Finish at most one in-flight strip per lane before taking the newest pose.
let engine, current, pending
self.onmessage = async ({data}) => {
  if (data.type === 'save') return saveFrame(data)
  if (data.type === 'init') {
    engine = initialize(data.bytes, data.codec)
    return
  }
  pending = data
  if (current) { current.abort(); return }
  while (pending) {
    const job = pending
    pending = null
    current = new AbortController()
    try {
      engine = await engine
      if (!current.signal.aborted) await render(engine, job, current.signal)
    } catch (error) {
      if (!current.signal.aborted) postMessage({id:job.id, type:'error', message:error.message})
    }
    current = null
  }
}
