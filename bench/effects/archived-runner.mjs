// Restore the measurement versions into scratch and check both recorded digests.
import fs from "node:fs"
import assert from "node:assert/strict"
import {createHash} from "node:crypto"
import {execFileSync} from "node:child_process"

const source = fs.readFileSync("run.mjs","utf8")
const build = source.replace("75a918424e66650ec3d7e82929e6dd3bd0d7466d","e75d113b0a42c140a3c0a99d2fd7a4517063b374") + "\n"
fs.mkdirSync("scratch",{recursive:true})
const dir = fs.mkdtempSync("scratch/versions-")
fs.writeFileSync(dir+"/run.mjs",build)
execFileSync("/usr/bin/patch",["-p0"],{cwd:dir,input:fs.readFileSync("results/original-runner.patch")})
for(const [name,data] of [["build",build],["original",fs.readFileSync(dir+"/run.mjs")]]) {
  const digest = createHash("sha256").update(data).digest("hex")
  for(const file of fs.readdirSync("results").filter(s=>s.endsWith("f49bc9f85.json"))){
    const raw = JSON.parse(fs.readFileSync("results/"+file))
    if((name==="build") === (raw.config.workloads.length === 2)) {
      assert.equal(digest,raw.config.harnessSha256)
    }
  }
  fs.writeFileSync(dir+"/"+name+".mjs",data)
  console.log(name,digest,dir)
}
