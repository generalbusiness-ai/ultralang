import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import crypto from "node:crypto"
import {spawnSync,execFileSync} from "node:child_process"
import {fileURLToPath} from "node:url"
import assert from "node:assert/strict"

const here=path.dirname(fileURLToPath(import.meta.url)), cd=(...args)=>path.join(here,...args)
const baselineRef=process.env.ULTRA_BASELINE || "75a918424e66650ec3d7e82929e6dd3bd0d7466d"
for (const key of ["ULTRA_REPO", "ULTRA_PROOF"]) {
  if (!process.env[key]) throw Error("Set " + key + " first. See README.md.")
}
const repo=fs.realpathSync(process.env.ULTRA_REPO)
const proof=fs.realpathSync(process.env.ULTRA_PROOF)
const commitFile=path.join(proof, "../source-head.txt")
const producerCommit=process.env.S3_COMMIT || (fs.existsSync(commitFile) ? fs.readFileSync(commitFile, "utf8").trim() : "")
assert.match(producerCommit,/^[a-f0-9]{40}$/, "Provide the verified producer revision as S3_COMMIT.")
const read=p=>fs.readFileSync(p,"utf8"), sha=p=>crypto.createHash("sha256").update(fs.readFileSync(p)).digest("hex")
const git=(...a)=>execFileSync("git",["-C",repo,...a],{encoding:"utf8"}).trim()
const s3=path.join(proof,"bootstrap/stages/S3"), status=read(path.join(proof,"candidate-status.txt"))
const expected=process.env.S3_SHA256 || "92313ba29976ed07a067aa637b3b715ff24347e88489a3774949e8fb86393bab"
assert.equal(process.platform,"darwin"); assert.equal(process.arch,"arm64")
assert.equal(sha(s3),expected)
assert.equal(sha(path.join(proof,"bootstrap/stages/S2")),expected)
for(const key of ["pure_tests","native_cli_unit","native_cli_driver","native_cli","cross_tool","supplemental_test_io"])assert(status.includes(key+"_exit=0\n"))
assert(status.includes("compiler="+s3+"\n"))
const proofReport=path.join(proof,"bootstrap/report.json"), boot=JSON.parse(read(proofReport))
assert(boot.success && boot.gates.includes("pinned-published-seed-verified"))
const check=process.argv[2]==="--check"
const candidate=process.argv[check ? 3 : 2] || "baseline"
const commitOf=ref=>git("rev-parse","--verify","--end-of-options",ref+"^{commit}")
const runs={baseline:commitOf(baselineRef)}
if(candidate!=="baseline"){
  runs.candidate=commitOf(candidate)
  assert.notEqual(runs.baseline,runs.candidate,"Choose distinct compiler revisions.")
  assert.equal(git("merge-base",runs.baseline,runs.candidate),runs.baseline,"The candidate must contain the selected baseline.")
}
const workerMode=process.env.ULTRA_RENDER_THREADS || "1"
assert(["1","native"].includes(workerMode),"ULTRA_RENDER_THREADS must be 1 or native.")
const threads=workerMode==="native"?Math.min(64,os.cpus().length):1
if(check){
  console.log("Producer and proof statuses verified. No timings requested.",{...runs,threads})
  process.exit(0)
}
const rounds=Number(process.argv[3] || (candidate==="baseline" ? 3 : 16))
const warmups=2
const liveOnly=process.argv[4]==="live"
const buildOnly=process.argv[4]==="build"
if(process.argv[4]&&!liveOnly&&!buildOnly)throw Error("optional workload selectors are live and build")
assert(Number.isInteger(rounds)&&rounds>=1&&rounds<=100)
const stamp = new Date().toISOString().replace(/[:.]/g,"-")
const id=stamp+"-"+(runs.candidate?.slice(0,9)||"baseline")
fs.mkdirSync(cd("scratch"),{recursive:true});fs.mkdirSync(cd("results"),{recursive:true})
const dir=cd("scratch",id), out=cd("results",id+".json"), timer=path.join(dir,"output","timer")
fs.mkdirSync(dir,{mode:0o700});console.log(out)
const wrk=cd("workloads"), job=n=>path.join(wrk,n+".ultra")
const names=fs.readdirSync(wrk).sort(), workloadSha=Object.fromEntries(names.map(n=>[n,sha(path.join(wrk,n))]))
assert.equal(workloadSha["UltraModel.zip"],"bbea052e04021084eb47d45b6dcf9fafb2a901640174c6be1ffaa1f77bec4bee")
const inputDir=path.join(dir,"inputs")
fs.mkdirSync(inputDir)
execFileSync("/usr/bin/unzip",["-q",cd("workloads","UltraModel.zip"),"ultramodel/*","ultraray/*","-d",inputDir])
const modelSrc=path.join(inputDir,"ultramodel/main.ultra")
if(workerMode==="1"){
  const original=read(modelSrc)
  const serial=original.replace("threads = min 64 cpu_count","threads = 1")
  assert.notEqual(serial,original)
  fs.writeFileSync(modelSrc,serial)
}
const harness=sha(fileURLToPath(import.meta.url))
const raw={
 schemaVersion:1,generatedAt:new Date().toISOString(),id,question:read(cd("question.md")).trim(),revisions:runs,
 runtime:{os:os.type(),release:os.release(),cpu:os.cpus()[0].model,arch:os.arch(),logicalCpus:os.cpus().length,memoryBytes:os.totalmem(),node:process.version,region:"local macOS workstation",deployment:null},
 proof:{s3,sha256:expected,producerCommit,reportSha256:sha(proofReport),status},
 config:{mode:runs.candidate?"paired":"pilot",rounds,warmups,order:"alternate AB BA per workload and round",concurrency:1,seedCycle:["K","P","Q","Y"],iterations:6000000,render:{frame:0,width:320,height:180,samples:2,triangles:997047,threads,workerMode,sourceSha256:sha(modelSrc)},workloadSha,harnessSha256:harness,repo,source:"git archive of each revision, ignoring the working tree",workingTreeDirty:!!git("--no-optional-locks","status","--porcelain")},
 notes:["Primary per-command clock measures proc_execv spawn, execution, exit and wait inside Seatbelt. Node separately measures enclosing sandbox launch.","One foreground client. Not a concurrency, distributed, or release benchmark.","Every sample is preserved, including warmups. Compiler outputs are created under unique paths. Init, swap to B and back to A use a fresh checkpoint each round. Inspect and rejection checks are outside swap timing.","The same verified S3 builds both compiler producers and the timing shim. Each resulting producer compiles the corresponding native CLI and workload binaries. Runtime probes use stable artifacts.",workerMode==="1"?"The renderer is identical except for setting threads = 1.":"The renderer uses the unmodified driver and its native worker count.","Cost unavailable for local hardware."],
 stages:[],targets:{},points:[],errors:[],complete:false
}
function portable(value) {
  return value.replaceAll(here, "$BENCH").replaceAll(proof, "$PROOF").replaceAll(repo, "$REPO")
}
function save(){
 fs.writeFileSync(out+".tmp",portable(JSON.stringify(raw,null,2))+"\n")
 fs.renameSync(out+".tmp",out)
}
save()
const safe=s=>{assert(!/[\n"\\]/.test(s));return '"'+s+'"'}
const forb=read(path.join(proof,"supplemental.sb")).split("\n").filter(s=>s.includes("(regex")&&s.startsWith("(deny ")).join("\n")
assert(forb.includes("rustc")&&forb.includes("file-read"))
const sb=path.join(dir,"timing.sb"), outputDir=path.join(dir,"output")
fs.mkdirSync(outputDir)
const profile=["(version 1)","(allow default)","(deny network*)","(deny file-write*)",
 "(allow file-write* (subpath "+safe(outputDir)+"))",
 "(deny process-exec)","(allow process-exec (literal "+safe(s3)+") (literal "+safe(timer)+") (subpath "+safe(outputDir)+"))",forb].join("\n")+"\n"
fs.writeFileSync(sb,profile)
raw.config.profile=profile
function invoke(label,lib,exe,args,wrapped=true,expect=0){
 const before=process.hrtime.bigint()
 const child=spawnSync("/usr/bin/sandbox-exec",["-f",sb,...(wrapped?[timer]:[]),exe,...args],{cwd:dir,env:{PATH:"",TMPDIR:outputDir,ULTRA_LIB_PATH:lib},timeout:120000,encoding:"utf8"})
 const elapsed=Number(process.hrtime.bigint()-before)
 const marker=child.stdout?.match(/__elapsed_ns (\d+) (-?\d+)\s*$/)
 const info={label,envLib:lib,exe,args,outerNs:elapsed,status:child.status,signal:child.signal,stderr:child.stderr?.slice(-1500),stdout:child.stdout?.replace(/__elapsed_ns \d+ -?\d+\s*$/,"").trim(),ns:wrapped?Number(marker?.[1]):null}
 if(child.error||child.status!==expect||(wrapped&&(!marker||Number(marker[2])!==expect||!info.ns)))throw new Error("Launch failed "+JSON.stringify(info)+" "+(child.error||""))
 return info
}
function prepare(name,commit){
 const source=path.join(dir,name),res=path.join(outputDir,name)
 fs.mkdirSync(source); fs.mkdirSync(res)
 const archive=execFileSync("git",["-C",repo,"archive",commit,"lib","examples/ultrac","examples/ultra"],{maxBuffer:64000000})
 execFileSync("/usr/bin/tar",["-xf","-","-C",source],{input:archive})
 const lib=path.join(source,"lib"),compiler=path.join(res,"ultrac"),cli=path.join(res,"ultra")
 const t=raw.targets[name]={commit,dirty:false,tree:git("rev-parse",commit+"^{tree}"),compiler,cli,lib,res,binaries:{}}
 if(name==="baseline"){
   raw.stages.push(invoke("timer",lib,s3,["build","--native",job("timer"),"--lib-dir",lib,"-o",timer],false))
   raw.config.timerSha256=sha(timer)
 }
 function build(tag,builder,entry,bin){
   const info=invoke(name+"-"+tag,lib,builder,["build","--native",entry,"--lib-dir",lib,"-o",bin])
   raw.stages.push(info)
   t.binaries[tag]={file:bin,bytes:fs.statSync(bin).size,sha256:sha(bin)}
   save()
 }
 build("ultrac",s3,path.join(source,"examples/ultrac"),compiler)
 build("ultra",compiler,path.join(source,"examples/ultra"),cli)
 if(!liveOnly){
 build("weight",compiler,job("weight"),path.join(res,"weight"))
 build("effect",compiler,job("effect"),path.join(res,"effect"))
 build("model",compiler,modelSrc,path.join(res,"model"))
 }
 console.log("Prepared",name,commit)
}

function oracle(seed){
 // Only the low 16 bits matter. Intermediate values stay below 2^31.
 let acc=0
 const y=seed.charCodeAt(0)
 for(let i=0;i<raw.config.iterations;i++){
   let v=i+y*3
   for(const m of [17,23,29,31,37,41,43])v=((v*m+i)^y)&65535
   acc+=2*v
 }
 return acc
}
const expectedSums=liveOnly?{}:Object.fromEntries(raw.config.seedCycle.map(s=>[s,oracle(s)]))
raw.config.expectedSums=expectedSums
const witness=new Map()
function same(key,output){
 if(witness.has(key))assert.deepEqual(output,witness.get(key),key+" changed")
 else witness.set(key,output)
}
function sample(target,round,work){
 const {res,lib,cli,compiler}=raw.targets[target]
 const warmup=round<0
 const tag=warmup?"warm"+(-round):"trial"+round
 const n=round<0?round+warmups:round,seed=raw.config.seedCycle[n%raw.config.seedCycle.length]
 function jobStep(label,exe,args,expect,verify){
   const r=invoke(label,lib,exe,args,true,expect)
   const p={target,round,warmup,work,...r,checksPassed:false}
   raw.points.push(p)
   verify(p)
   p.checksPassed=true
   save()
   return p
 }
 if(work==="live"){
    const state=path.join(res,tag+".uliv")
    function live(op,label,epoch,schema){
      const args=["live",op,state]
      if(schema)args.push(job(schema))
      return jobStep(label,cli,args,0,p=>{
        const value=JSON.parse(p.stdout)
        assert.equal(value.epoch,epoch);assert.equal(value.history,epoch)
        assert.deepEqual(value.regs,{count:4})
        assert.match(value.hash,/^[a-f0-9]{64}$/)
        same("hash-"+epoch%2,value.hash)
        if(epoch===1)assert.notEqual(value.hash,witness.get("hash-0"))
        p.bytes=fs.statSync(state).size
        p.checkpointSha256=sha(state)
        same(label,p.checkpointSha256)
      })
    }
    live("init","init",0,"a")
    live("swap","swap-b",1,"b")
    const back=live("swap","swap-a",2,"a")
    jobStep("reject",cli,["live","swap",state,job("reject")],1,p=>{
      assert(p.stderr.includes("incompatible migration"))
      assert.equal(sha(state),back.checkpointSha256)
      p.expectedRejection=true
    })
    const final=live("inspect","inspect",2)
    assert.deepEqual(JSON.parse(final.stdout),JSON.parse(back.stdout))
 }else if(work==="weight"){
    jobStep("weight",path.join(res,"weight"),[seed],0,p=>{
       const [sum,ns]=p.stdout.split(" ").map(Number)
       assert.equal(sum,expectedSums[seed])
       assert(ns>0&&ns<=p.ns)
       p.seed=seed;p.total=sum;p.loopNs=ns;p.iterations=raw.config.iterations
    })
 }else if(work==="effect"){
    jobStep("effect",path.join(res,"effect"),[],0,p=>assert.equal(p.stdout,"199990000 20000"))
 }else if(work==="render"){
    const png=path.join(res,tag+".png")
    jobStep("render",path.join(res,"model"),[png,"0","320","2"],0,p=>{
       const m=p.stdout.match(/^997047 triangles, 320x180, 2 samples, (\d+) threads in (\d+) ms$/)
       assert(m,p.stdout); p.threads=Number(m[1]);assert.equal(p.threads,threads);p.traceMs=Number(m[2])
       p.bytes=fs.statSync(png).size;p.imageSha256=sha(png)
       same("render",p.imageSha256)
    })
 }else{
    const entry=work==="build-model"?modelSrc:job("weight")
    const bin=path.join(res,tag+"-"+work)
    jobStep(work,compiler,["build","--native",entry,"--lib-dir",lib,"-o",bin],0,p=>{
      p.bytes=fs.statSync(bin).size;p.outputSha256=sha(bin)
      assert.equal(p.outputSha256,raw.targets[target].binaries[work==="build-model"?"model":"weight"].sha256)
    })
 }
}
try{
 for(const [name,commit] of Object.entries(runs))prepare(name,commit)
 const workloads=buildOnly?["build-small","build-model"]:liveOnly?["live"]:["weight","effect","build-small","build-model","live","render"]
 raw.config.workloads=workloads
 for(let round=-warmups;round<rounds;round++){
   for(const [i,work] of workloads.entries()){
      const targets=Object.keys(runs)
      if((round+i)%2)targets.reverse()
      for(const name of targets)sample(name,round,work)
   }
   console.log(round<0?"warmup "+(warmups+round+1):"round "+(round+1)+"/"+rounds,raw.points.length+" observations")
 }
 raw.complete=true
 raw.finishedAt=new Date().toISOString()
 save()
}catch(e){
 raw.errors.push({message:e.message,stack:e.stack,at:new Date().toISOString()})
 save()
 throw e
}
