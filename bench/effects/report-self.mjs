// Report median latencies and resample matched rounds while retaining reversed build order.
import assert from "node:assert/strict"
import fs from "node:fs"

const file=process.argv[2]
assert(file && file.endsWith(".json") && !file.endsWith(".summary.json"),"Pass the raw self-build JSON path.")
const raw=JSON.parse(fs.readFileSync(file,"utf8"))
assert.equal(raw.schemaVersion,1)
assert(raw.complete && raw.errors.length===0)
const {rounds,warmups,legs,pilot}=raw.config
assert.deepEqual(legs,["AA","BB","CC","CU","CA","AC"])
assert(rounds>=2 && rounds%2===0 && warmups===2)
assert.equal(raw.setup.length,10)
assert(raw.setup.every(p=>p.checked && p.status===0))
assert.equal(raw.points.length,(rounds+warmups)*legs.length)
assert(raw.sources.U.removed>0 && raw.sources.C.annotations===raw.sources.U.removed)
for(const name of ["A","B","C"]){
  const stages=raw.setup.filter(p=>p.name===name)
  assert.deepEqual(stages.map(p=>p.stage),[1,2,3])
  for(const p of stages.slice(1))assert.equal(p.sha256,raw.reference[name+name])
}
for(let r=-warmups;r<rounds;r++){
  const offset=Math.floor(r/2+legs.length)%legs.length
  const order=legs.slice(offset).concat(legs.slice(0,offset))
  if(r%2!==0)order.reverse()
  order.forEach((leg,i)=>{
    const p=raw.points[(r+warmups)*legs.length+i]
    assert(p.round===r && p.warmup===(r<0) && p.position===i && p.leg===leg)
    assert(p.checked && p.status===0 && Number.isSafeInteger(p.ns) && p.ns>0)
    assert.equal(p.sha256,raw.reference[leg])
  })
}
function quantile(values,p){
  const sorted=[...values].sort((a,b)=>a-b)
  const index=p*(sorted.length-1)
  const low=Math.floor(index),high=Math.ceil(index)
  return sorted[low]+(index-low)*(sorted[high]-sorted[low])
}
const med=xs=>quantile(xs,.5)
const ci=xs=>[quantile(xs,.025),quantile(xs,.975)]
const pct=(a,b)=>100*(b/a-1)
const series={},timings={}
for (const key of legs){
  const ms=raw.points.filter(p=>p.leg===key && !p.warmup).map(p=>p.ns/1e6)
  assert.equal(ms.length,rounds)
  series[key]=ms
  timings[key]={n:rounds,p50Ms:med(ms),p95Ms:quantile(ms,.95),p99Ms:quantile(ms,.99),
    maxMs:Math.max(...ms),buildsPerSecond:1000*rounds/ms.reduce((a,b)=>a+b,0)}
}

// Resample adjacent forward/reverse round pairs. All legs share each sampled block.
const bootstrap={method:"Paired two-round block bootstrap, percentile interval",confidence:0.95,
  draws:pilot?0:10000,seed:20261223}
let state=bootstrap.seed
const blocks=Array.from({length:bootstrap.draws},()=>{
  const indices=[]
  for(let i=0;i<rounds/2;i++){
    state=(Math.imul(state,1664525)+1013904223)>>>0
    const first=2*Math.floor(state/4294967296*(rounds/2))
    indices.push(first,first+1)
  }
  return indices
})
const comparisons=[
  ["AA","BB","Inferred effects · self-build"],
  ["AA","CC","Declared effects · self-build"],
  ["BB","CC","Declared vs inferred · self-build"],
  ["CU","CC","Header declarations only"],
  ["AA","CA","Same input · main source"],
  ["AC","CC","Same input · annotated source"]
].map(([base,candidate,label])=>{
  const a=series[base],b=series[candidate]
  const paired=b.map((v,i)=>pct(a[i],v))
  const diffs=b.map((v,i)=>v-a[i])
  const result={base,candidate,label,deltaMs:med(b)-med(a),deltaPct:pct(med(a),med(b)),
    speedup:med(a)/med(b),pairedDeltaMs:med(diffs),pairedDeltaPct:med(paired)}
  if (!pilot){
    result.deltaPct95=ci(blocks.map(indices=>pct(med(indices.map(i=>a[i])),med(indices.map(i=>b[i])))))
    result.pairedDeltaPct95=ci(blocks.map(indices=>med(indices.map(i=>paired[i]))))
  }
  return result
})
const summary={schemaVersion:1,run:raw.id,pilot,revisions:raw.revisions,rounds,
  headers:raw.sources.U.removed,bootstrap,timings,comparisons}
const prefix=file.slice(0,-5)
fs.writeFileSync(prefix+".summary.json",JSON.stringify(summary,null,2)+"\n")
console.log(pilot?"Pilot only. C is a synthetic input.":"Measured self-builds",raw.revisions)
console.table(timings)
console.table(comparisons.map(r=>({leg:r.base+" → "+r.candidate,question:r.label,
  delta:r.deltaPct.toFixed(2)+"%",paired:r.pairedDeltaPct.toFixed(2)+"%",
  ci95:r.deltaPct95?.map(x=>x.toFixed(2)+"%").join(" to ")})))

const width=1060
const svg=['<svg xmlns="http://www.w3.org/2000/svg" width="1060" height="812" viewBox="0 0 1060 812" role="img">',
  '<title>Ultra compiler build times and paired comparisons</title>',
  '<rect width="1060" height="812" fill="#101922"/><g font-family="system-ui, sans-serif">']
const white="#f2f6fb",dim="#a9bfce",blue="#a8c9ec",gold="#ffc573",green="#89dfbc"
function text(x,y,t,color=white,size=16,anchor="start",weight=400){
  const escaped=String(t).replaceAll("&","&amp;").replaceAll("<","&lt;").replaceAll(">","&gt;")
  svg.push('<text x="'+x+'" y="'+y+'" fill="'+color+'" font-size="'+size+'" text-anchor="'+anchor+'" font-weight="'+weight+'" style="font-variant-numeric:tabular-nums">'+escaped+'</text>')
}
function rule(y){svg.push('<path d="M32 '+y+'H'+(width-32)+'" stroke="#344355"/>')}
function signed(v){return (v>0?"+":"")+v.toFixed(2)+"%"}
text(32,43,pilot?"Pilot · synthetic C · exclude from conclusions":"How fast does Ultra rebuild its compiler?",white,27,"start",650)
text(32,76,raw.host.cpu+"   /   "+rounds+" measured rounds   /   milliseconds   /   lower is faster",dim,16)
for (const [i,key] of ["A","B","C"].entries()){
  const label=["Main","Inferred effects","Declared effects"][i]
  text(32+i*300,112,key+"   "+label+"   "+raw.revisions[key].slice(0,8),[blue,green,gold][i],16,"start",600)
}
text(32,150,"Builder → source",dim,14)
text(392,150,"Median time · common zero baseline",dim,14)
text(898,150,"p50 ms",dim,14,"end")
text(1028,150,"p95 ms",dim,14,"end")
const max=Math.max(...legs.map(key=>timings[key].p50Ms))
const names=["Main self-build","Inferred self-build","Declared self-build","C with header tags removed","C building main","Main building annotated C"]
legs.forEach((key,i)=>{
  const y=164+40*i
  rule(y)
  const color=({A:blue,B:green,C:gold})[key[0]]
  text(32,y+26,key[0]+" → "+key[1],color,16,"start",600)
  text(118,y+26,names[i])
  svg.push('<rect x="392" y="'+(y+12)+'" width="'+(375*timings[key].p50Ms/max)+'" height="15" rx="2" fill="'+color+'"/>')
  text(898,y+26,timings[key].p50Ms.toFixed(2),white,16,"end")
  text(1028,y+26,timings[key].p95Ms.toFixed(2),white,16,"end")
})
text(32,449,"What changed?",white,20,"start",600)
text(565,449,"Build pair",dim,14,"end")
text(715,449,"Δ medians",dim,14,"end")
text(1028,449,"95% interval for Δ medians",dim,14,"end")
comparisons.forEach((v,i)=>{
  const y=465+i*39
  rule(y)
  text(32,y+26,v.label)
  text(565,y+26,v.base+" → "+v.candidate,dim,16,"end")
  text(715,y+26,signed(v.deltaPct),white,16,"end",600)
  text(1028,y+26,v.deltaPct95?v.deltaPct95.map(signed).join("  to  "):"Pilot",dim,16,"end")
})
text(32,742,"U is the same C source with end-of-header effect declarations stripped. Two warm-up rounds excluded.",dim,15)
text(32,770,"Intervals resample adjacent forward and reverse rounds together. Changes near zero may reflect timing noise.",dim,15)
fs.writeFileSync(prefix+".svg",svg.join("\n")+"\n</g></svg>\n")
