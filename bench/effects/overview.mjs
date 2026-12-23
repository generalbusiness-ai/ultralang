import fs from "node:fs"
import assert from "node:assert/strict"

const ids = [
  "2026-12-23T20-59-28-624Z-f49bc9f85",
  "2026-12-23T21-00-02-672Z-f49bc9f85",
  "2026-12-23T21-00-47-614Z-f49bc9f85",
  "2026-12-23T21-01-11-723Z-f49bc9f85"
]
const runs = ids.map(id => JSON.parse(fs.readFileSync("results/" + id + ".summary.json")))
for (const r of runs) {
  assert.deepEqual(r.commits, runs[0].commits)
  assert.equal(r.errors, 0)
}
const rows = [
  ["Repeated calculation", 0, "weight-loop"],
  ["Render · 20 workers", 0, "render"],
  ["Render · 1 worker", 1, "render"],
  ["Build · small program", 3, "build-small"],
  ["Build · UltraModel", 3, "build-model"],
  ["Live swap · both directions", 2, "swaps"]
]
const base = "#9bb6d2", trial = "#fbb865", white = "#f4f7fa", dim = "#acbdcd"
const out = ['<svg xmlns="http://www.w3.org/2000/svg" width="1060" height="605" viewBox="0 0 1060 605" role="img" aria-labelledby="title"><title id="title">Time for six Ultra workloads on an Apple M1 Ultra, milliseconds</title><rect width="1060" height="605" fill="#101821"/><g font-family="system-ui, sans-serif">']
function label(x,y,s,c=white,size=15,anchor="start",weight=400) {
  out.push(`<text x="${x}" y="${y}" fill="${c}" font-size="${size}" font-weight="${weight}" text-anchor="${anchor}" style="font-variant-numeric:tabular-nums">${s}</text>`)
}
label(32,48,"Where does effect inference save time?",white,29,"start",650)
label(32,80,"MAIN   " + runs[0].commits.baseline.slice(0,7),base,16,"start",600)
label(205,80,"EFFECTS   " + runs[0].commits.candidate.slice(0,7),trial,16,"start",600)
label(1026,80,"Apple M1 Ultra   /   macOS ARM64",dim,15,"end")
for(const [x,s] of [[32,"Operation"],[315,"Median time · own scale per row"],[705,"p50 ms"],[822,"p95 ms"],[926,"Pairs"],[1026,"Δ p50"]]) {
  label(x,122,s,dim,14,x<600?"start":"end")
}
rows.forEach(([title,idx,key],i)=>{
  const row = runs[idx].results.find(r=>r.name===key)
  const y=138+i*67, max=Math.max(row.baseline.p50Ms,row.candidate.p50Ms)
  out.push(`<path d="M32 ${y}h994" stroke="#304052"/>`)
  label(32,y+39,title,white,17)
  for(const [j,target] of ["baseline","candidate"].entries()) {
    const p=row[target], color=j?trial:base, top=y+15+21*j
    out.push(`<rect x="315" y="${top}" width="${270*p.p50Ms/max}" height="15" rx="2" fill="${color}"/>`)
    label(705,top+13,p.p50Ms.toFixed(3),color,16,"end")
    label(822,top+13,p.p95Ms.toFixed(3),color,16,"end")
  }
  label(926,y+39,String(row.baseline.n),dim,16,"end")
  label(1026,y+39,(row.deltaPct>0?"+":"")+row.deltaPct.toFixed(2)+"%",i?white:trial,17,"end",600)
})
label(32,572,"Lower is faster. Each bar starts at zero. Swaps include 100 pairs in each direction. Two warm-ups excluded.",dim)
fs.writeFileSync("results/overview.svg",out.join("\n")+"</g></svg>\n")
