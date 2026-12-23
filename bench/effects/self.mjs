// Self-hosting experiment. The three producers and their inputs are isolated Git snapshots.
import assert from "node:assert/strict"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import crypto from "node:crypto"
import {execFileSync, spawnSync} from "node:child_process"
import {fileURLToPath} from "node:url"

const here = path.dirname(fileURLToPath(import.meta.url))
const read = file => fs.readFileSync(file, "utf8")
const sha = file => crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex")
const repo = fs.realpathSync(process.env.ULTRA_REPO)
const proof = fs.realpathSync(process.env.ULTRA_PROOF)
const git = (...args) => execFileSync("git", ["-C", repo, ...args], {encoding:"utf8"}).trim()
const a = "75a918424e66650ec3d7e82929e6dd3bd0d7466d"
const b = "63dc1dac7cee5a4232b43f17c39c37d7810fd5f6"
const pilot = process.argv[2] === "--pilot"
const c = pilot ? b : git("rev-parse", "--verify", "--end-of-options", process.argv[2] + "^{commit}")
const rounds = pilot ? 2 : Number(process.argv[3] || 32)
assert(Number.isSafeInteger(rounds) && rounds >= 2 && rounds <= 100 && rounds % 2 === 0)
const preflight = path.join(here,"run.mjs")
execFileSync(process.execPath, [preflight, "--check", b], {
  env:{...process.env, ULTRA_BASELINE:a}
})
if (!pilot) {
  assert.notEqual(c,b)
  assert.equal(git("merge-base",b,c), b, "Use a committed descendant of the inference branch.")
}

const id = "self-" + (pilot ? "pilot-" : "") + new Date().toISOString().replace(/[:.]/g,"-") + "-" + c.slice(0,9)
const dir = path.join(here,"scratch",id)
const output = path.join(dir,"output")
const out = path.join(here,"results",id + ".json")
fs.mkdirSync(path.dirname(out),{recursive:true})
fs.mkdirSync(path.dirname(dir),{recursive:true})
fs.mkdirSync(dir,{mode:0o700})
fs.mkdirSync(output)
console.log(out)
const s3 = path.join(proof,"bootstrap/stages/S3")
const timer = path.join(output,"timer")
const timerSrc = path.join(here,"workloads/timer.ultra")
const forbidden = read(path.join(proof,"supplemental.sb")).split("\n")
  .filter(line=>line.startsWith("(deny ") && line.includes("(regex")).join("\n")
assert(forbidden.includes("rustc") && forbidden.includes("file-read") && forbidden.includes("process-exec"))
const quote = s => {assert(!/[\n"\\]/.test(s));return '"'+s+'"'}
const profile = [
  "(version 1)", "(allow default)", "(deny network*)", "(deny file-write*)",
  "(allow file-write* (subpath " + quote(output) + "))",
  "(deny process-exec)", "(allow process-exec (literal " + quote(s3) + ") (subpath " + quote(output) + "))", forbidden
].join("\n") + "\n"
const sb = path.join(dir,"self.sb")
fs.writeFileSync(sb,profile)
const warmups = 2
const legs = ["AA","BB","CC","CU","CA","AC"]
const raw = {
  schemaVersion:1, id, generatedAt:new Date().toISOString(), complete:false,
  question:"How long does each fixed-point compiler take to rebuild itself and identical inputs?",
  revisions:{A:a,B:b,C:c}, sources:{}, producers:{},
  proof:{producer:process.env.S3_COMMIT || read(path.join(proof,"../source-head.txt")).trim(),
    s3Sha256:sha(s3),statusSha256:sha(path.join(proof,"candidate-status.txt")),
    reportSha256:sha(path.join(proof,"bootstrap/report.json")),preflightSha256:sha(preflight)},
  host:{os:os.type(),release:os.release(),arch:process.arch,cpu:os.cpus()[0].model,
    logicalCpus:os.cpus().length,memoryBytes:os.totalmem(),node:process.version},
  config:{pilot,rounds,warmups,legs,concurrency:1,harnessSha256:sha(fileURLToPath(import.meta.url)),
    timerSourceSha256:sha(timerSrc),profile,command:"build --native examples/ultrac --lib-dir lib -o OUTPUT",
    order:"Rotate six legs by one place per pair of rounds. Reverse on alternate rounds.",
    clock:"clock_ns around proc_execv, including spawn and wait. Outer sandbox launch and artifact hashes excluded.",
    inputs:"Committed lib and examples/ultrac trees only. U derives from C by removing end-of-header declarations.",
    artifactPolicy:"Stage 2 equals stage 3. Self-builds match stage 3. Other legs match their own first warmup."},
  setup:[],points:[],reference:{},errors:[]
}
function save(){
  const data = JSON.stringify({...raw,points:[]},null,2).replace('"points": []','"points": [\n    '+raw.points.map(row=>JSON.stringify(row)).join(',\n    ')+'\n  ]')
    .replaceAll(here,"$BENCH").replaceAll(repo,"$REPO").replaceAll(proof,"$PROOF")
  fs.writeFileSync(out+".tmp",data+"\n")
  fs.renameSync(out+".tmp",out)
}
const root = name => path.join(dir,name)
const compiler = name => path.join(root(name),"examples/ultrac")
const library = name => path.join(root(name),"lib")
function snapshot(name,revision){
  fs.mkdirSync(root(name))
  const archive = execFileSync("git",["-C",repo,"archive",revision,"examples/ultrac","lib"],{maxBuffer:64_000_000})
  execFileSync("/usr/bin/tar",["-xf","-","-C",root(name)],{input:archive})
  if (pilot && (name==="C" || name==="U")) {
    const file = path.join(compiler(name),"main.ultra")
    const src = read(file)
    assert(src.includes("\nio uc_usage ()\n"))
    fs.writeFileSync(file,src.replace("\nio uc_usage ()\n","\nio uc_usage () # @effects(write)\n"))
  }
  let annotations = 0, bytes = 0, files = 0
  const digest = crypto.createHash("sha256")
  for (const file of fs.readdirSync(root(name),{recursive:true}).sort()) {
    const abs = path.join(root(name),file)
    if (!fs.statSync(abs).isFile()) continue
    if (name==="C" || name==="U") {
      if (/^(lib\/compiler\/[^/]+\.ultra|examples\/ultrac\/main\.ultra)$/.test(file)) {
        const src = read(abs)
        const stripped = src.replace(/^((?:io|fn)[ \t]+[^#\r\n]*?\)(?:[ \t]*->[ \t]*[^\s#]+)?)[ \t]+# @effects\([a-z_]+(?:,[a-z_]+)*\)(?=\r?$)/gm,
          (_,header)=>{annotations++; return header})
        assert(!/^(?:io|fn)[ \t]+[^#\r\n]*# @effects\(/m.test(stripped),"Unrecognized annotation in "+file)
        if(name==="U" && src!==stripped)fs.writeFileSync(abs,stripped)
      }
    }
    const data = fs.readFileSync(abs)
    digest.update(file + "\0" + data.length + "\0").update(data)
    files++; bytes+=data.length
  }
  raw.sources[name] = {revision,tree:git("rev-parse",revision+"^{tree}"),files,bytes,
    sha256:digest.digest("hex"),annotations,removed:name==="U"?annotations:0}
}
function invoke(input,producer,entry,file,meta,wrapped=true){
  assert(!fs.existsSync(file))
  fs.mkdirSync(path.dirname(file),{recursive:true})
  const args=["build","--native",entry,"--lib-dir",library(input),"-o",file]
  const start = process.hrtime.bigint()
  const child = spawnSync("/usr/bin/sandbox-exec",["-f",sb,...(wrapped?[timer]:[]),producer,...args],{
    cwd:root(input),env:{PATH:"",TMPDIR:output,ULTRA_LIB_PATH:library(input)},timeout:120000,encoding:"utf8"})
  const outerNs = Number(process.hrtime.bigint()-start)
  const marker = child.stdout?.match(/__elapsed_ns (\d+) (-?\d+)\s*$/)
  const info = {...meta,outerNs,ns:wrapped?Number(marker?.[1]):null,status:child.status,signal:child.signal,checked:false}
  const records=meta.leg?raw.points:raw.setup
  records.push(info)
  if(child.error || child.status!==0 || (wrapped && (!marker||Number(marker[2])!==0||!info.ns))) {
    throw Error("Child failure " + JSON.stringify({meta,status:child.status,signal:child.signal,code:child.error?.code}))
  }
  info.bytes = fs.statSync(file).size
  info.sha256 = sha(file)
  return info
}
function prepare(name){
  let producer=s3
  for (let stage=1;stage<=3;stage++) {
    const file = path.join(output,name+"-"+stage,"ultrac")
    const info = invoke(name,producer,compiler(name),file,{name,stage})
    if(stage===3){
      assert.equal(info.sha256,sha(producer),name+" stage 2 and 3 diverged")
      raw.producers[name]={sha256:info.sha256,bytes:info.bytes}
    }
    info.checked=true
    producer=file
    save()
  }
  console.log("Fixed point",name,raw.producers[name].sha256)
}
function measure(leg,round,position){
  const [builder,source] = leg
  const producer=path.join(output,builder+"-3","ultrac")
  const file=path.join(output,"round"+round,leg,"ultrac")
  const info=invoke(source,producer,compiler(source),file,{leg,round,position,warmup:round<0})
  if(!raw.reference[leg]){
    assert.equal(round,-warmups)
    raw.reference[leg]=builder===source?raw.producers[builder].sha256:info.sha256
  }
  assert.equal(info.sha256,raw.reference[leg],leg+" binary mismatch")
  info.checked=true
  save()
  fs.unlinkSync(file)
}
try {
  save()
  for (const [name,rev] of Object.entries({...raw.revisions,U:c}))snapshot(name,rev)
  assert(raw.sources.C.annotations>0,"No effect declarations matched the header grammar.")
  assert.equal(raw.sources.C.annotations,raw.sources.U.removed)
  assert.notEqual(raw.sources.C.sha256,raw.sources.U.sha256)
  if(pilot)assert.equal(raw.sources.B.sha256,raw.sources.U.sha256)
  const timerBuild=invoke("A",s3,timerSrc,timer,{name:"timer"},false)
  timerBuild.checked=true
  for (const name of ["A","B","C"])prepare(name)
  for(let round=-warmups;round<rounds;round++){
    const offset=Math.floor(round/2+legs.length)%legs.length
    const order=legs.slice(offset).concat(legs.slice(0,offset))
    if(round%2!==0)order.reverse()
    order.forEach((leg,index)=>measure(leg,round,index))
    console.log(round<0?"Warmup "+(round+warmups+1):"Round "+(round+1)+"/"+rounds,order.join(" "),raw.points.length)
  }
  raw.complete=true
  raw.finishedAt=new Date().toISOString()
  save()
} catch(error) {
  raw.errors.push({at:new Date().toISOString(),code:error.code || "failure",message:error.code==="ERR_ASSERTION"?String(error.message).split("\n")[0].slice(0,180):"Unsuccessful measurement"})
  save()
  throw error
}
