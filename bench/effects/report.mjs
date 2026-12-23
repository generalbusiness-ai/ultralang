import fs from "node:fs"
import assert from "node:assert/strict"

const file=process.argv[2]
assert(file?.endsWith(".json") && !file.endsWith(".summary.json"), "Pass a raw results JSON file.")
const raw=JSON.parse(fs.readFileSync(file,"utf8"))
assert.equal(raw.schemaVersion,1)
assert(raw.complete,"Incomplete runs cannot support timing conclusions.")
assert(raw.points.every(p=>p.checksPassed)&&!raw.errors.length)
function pct(a,f){const x=[...a].sort((a,b)=>a-b), i=f*(x.length-1);return x[Math.floor(i)]+(i%1)*(x[Math.ceil(i)]-x[Math.floor(i)])}
const median=a=>pct(a,.5), sum=a=>a.reduce((s,n)=>s+n,0)
const labels=[
 ["weight-loop",["weight"],p=>p.loopNs/1e6],
 ["weight",["weight"]],["effect",["effect"]],["build-small",["build-small"]],["build-model",["build-model"]],
 ["init",["init"]],["swap-b",["swap-b"]],["swap-a",["swap-a"]],["swaps",["swap-b","swap-a"]],
 ["reject",["reject"]],["inspect",["inspect"]],["render",["render"]],["trace",["render"],p=>p.traceMs]
]
const results=[]
for(const [name,ops,clock=p=>p.ns/1e6] of labels){
 if(!raw.points.some(p=>ops.includes(p.label)))continue
 const durations={},metrics={}
 for (const target of Object.keys(raw.targets)){
   const ps=raw.points.filter(p=>!p.warmup && p.target===target && ops.includes(p.label))
   const a=ps.map(clock)
   assert.equal(a.length,raw.config.rounds*ops.length)
   durations[target]=a
   const sec=sum(a)/1000
   metrics[target]={n:a.length,p50Ms:median(a),p95Ms:pct(a,.95),p99Ms:pct(a,.99),maxMs:Math.max(...a),opsPerSecond:a.length/sec,bytesPerSecond:ps.every(p=>p.bytes!==undefined)?sum(ps.map(p=>p.bytes))/sec:null,errors:ps.filter(p=>!p.checksPassed).length,expectedRejections:ps.filter(p=>p.expectedRejection).length}
 }
 const row={name,...metrics}
 if(metrics.candidate){
   row.deltaPct=(metrics.candidate.p50Ms/metrics.baseline.p50Ms-1)*100
   row.pairDeltaPct=median(durations.candidate.map((c,i)=>(c/durations.baseline[i]-1)*100))
 }
 results.push(row)
}
const report={schemaVersion:1,run:raw.id,commits:Object.fromEntries(Object.entries(raw.targets).map(([k,v])=>[k,v.commit])),checks:raw.points.length,errors:raw.errors.length,results}
fs.writeFileSync(file.replace(/\.json$/,'.summary.json'),JSON.stringify(report,null,2)+"\n")
console.table(results.map(r=>({name:r.name,base:r.baseline.p50Ms.toFixed(3),candidate:r.candidate?.p50Ms.toFixed(3),change:r.deltaPct?.toFixed(2),paired:r.pairDeltaPct?.toFixed(2)})))

if(raw.targets.candidate){
const names=raw.config.workloads?.length===1 ? ["init","swap-b","swap-a","swaps","reject","inspect"] : ["weight-loop","build-small","build-model","init","swaps","render","trace"]
const chart=results.filter(r=>names.includes(r.name))
let svg='<svg xmlns="http://www.w3.org/2000/svg" width="900" height="540" viewBox="0 0 900 540"><rect width="900" height="540" fill="#101820"/><g fill="#eee" font-family="sans-serif"><text x="30" y="36" font-size="24" font-weight="bold">Median time per operation, milliseconds</text>'
svg+='<text x="30" y="62" fill="#80c4f5">'+raw.targets.baseline.commit.slice(0,9)+'</text><text x="170" y="62" fill="#ffb54d">'+raw.targets.candidate.commit.slice(0,9)+'</text><text x="312" y="62">'+raw.config.rounds+' pairs · Each row starts at zero and has its own scale</text>'
for(const [i,r] of chart.entries()){
 const max=Math.max(r.baseline.p50Ms,r.candidate.p50Ms)
 svg+='<text x="30" y="'+(108+i*62)+'">'+r.name+'</text>'
 for(const [j,t] of ["baseline","candidate"].entries()){
  const c=j?"#ffb54d":"#80c4f5", y=88+i*62+j*22, w=r[t].p50Ms/max*490
  svg+='<rect x="190" y="'+y+'" width="'+w+'" height="16" fill="'+c+'"/><text fill="'+c+'" x="'+(204+w)+'" y="'+(y+14)+'">'+r[t].p50Ms.toFixed(3)+'</text>'
 }
}
fs.writeFileSync(file.replace(/\.json$/,'.svg'),svg+'</g></svg>')
}
