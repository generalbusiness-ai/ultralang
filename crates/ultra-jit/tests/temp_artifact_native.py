#!/usr/bin/env python3
"""Pinned-S0 native-only temp artifact proof. No Rust/C/assembler producer fallback.
Native argv/environment/cwd/source/seed/artifact identities and raw output retained.
All literal API consumers are compiled only AFTER the current producer bridge.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import time

ROOT=Path(__file__).resolve().parents[3]
SEED='37be1d7e670f50c19aff14db8a84f1c52182368c460ec03db644332f38d15bf4'
FIXTURES=ROOT/'crates/ultra-jit/tests/fixtures'

def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--seed',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--allow-dirty-development',action='store_true')
    args=parser.parse_args();seed=args.seed.resolve(strict=True);assert sha(seed)==SEED
    work=args.output.resolve();work.mkdir(parents=True,exist_ok=False)
    status=subprocess.check_output(['git','status','--porcelain','--untracked-files=all'],cwd=ROOT,text=True)
    assert status=='' or args.allow_dirty_development,'final proof requires clean committed source'
    revision=subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip()
    report={'source_commit':revision,'working_tree_status':status,'development_only':bool(status),
            'scope':'macOS ARM64 native-only producer + real temporary capability lifecycle; not production/cutover or hostile isolation',
            'seed':{'path':str(seed),'sha256':sha(seed),'trust':'pinned maintainer v0.83 seed with dirty release source caveat; not diverse compilation'},
            'host':list(os.uname()),'commands':[],'artifacts':{},'sources':{},'consumer_sources':{},'passed':False}
    for base in [ROOT/'lib',ROOT/'examples/ultrac']:
        for path in sorted(base.rglob('*.ultra')):report['sources'][str(path.relative_to(ROOT))]=sha(path)
    for path in sorted(FIXTURES.glob('temp_artifact*.ultra')):report['consumer_sources'][str(path.relative_to(ROOT))]=sha(path)
    report['source_inventory_kind']='conservative lib + compiler source inventory, not a claim of exact loader-read order'
    table=(ROOT/'lib/compiler/native_temp_artifact.ultra').read_text().split('= [',1)[1].split(']',1)[0]
    words=[int(word,0) for word in re.findall(r'\b(?:0x[0-9A-Fa-f]+|[0-9]+)\b',table)]
    assert words, 'generated table must contain machine words'
    core=struct.pack('<'+'I'*len(words),*words)
    report['shared_core']={'bytes':len(core),'sha256':hashlib.sha256(core).hexdigest()}
    report['core_source_sha256']=sha(ROOT/'lib/compiler/native_temp_artifact_macos_arm64.S')
    report['harness_sha256']=sha(__file__)
    def save(): (work/'lineage.json').write_text(json.dumps(report,indent=2)+'\n')
    def run(label,argv,expected=0,umask=0o022):
        row={'label':label,'argv':list(map(str,argv)),'cwd':str(ROOT),'environment':{'PATH':''},'creation_umask':umask,
             'executable_sha256':sha(argv[0]),'started_ns':time.time_ns()}
        report['commands'].append(row);save()
        p=subprocess.run(list(map(str,argv)),cwd=ROOT,env={'PATH':''},umask=umask,capture_output=True,timeout=90)
        row.update({'exit':p.returncode,'expected_exit':expected,'finished_ns':time.time_ns()})
        for name,data in [('stdout',p.stdout),('stderr',p.stderr)]:
            path=work/(label+'.'+name);path.write_bytes(data);row[name]={'path':str(path),'sha256':sha(path),'bytes':len(data)}
        save();assert p.returncode==expected,(label,p.returncode,p.stdout,p.stderr)
        return p
    def build(producer,source,output,label,target='macos-arm64'):
        run(label,[producer,'build','--native','--target',target,source,'--lib-dir',ROOT/'lib','-o',output])
        report['artifacts'][label]={'path':str(output),'sha256':sha(output),'bytes':output.stat().st_size};save()
    try:
        s1,s2,s3=[work/('compiler-s'+str(i)) for i in [1,2,3]]
        for producer,out,label in [(seed,s1,'S0-S1'),(s1,s2,'S1-S2'),(s2,s3,'S2-S3')]:
            build(producer,ROOT/'examples/ultrac',out,label)
        assert s2.read_bytes()==s3.read_bytes();report['S2_equals_S3']=True
        for artifact in [s2,s3]: assert artifact.read_bytes().count(core)==1
        capsule=work/'producer-source.ultra'
        run('producer-pull',[s3,'pull',s3,'-o',capsule]);report['producer_capsule_sha256']=sha(capsule)
        assert not re.search(r'(?:return|=|\()\s*temp_artifact_(?:new|seal|dispose)\s',capsule.read_text())
        rebuilt=work/'producer-capsule-rebuild'
        build(s3,capsule,rebuilt,'S3-capsule-rebuild');assert rebuilt.read_bytes()==s3.read_bytes()
        child=work/'child';build(s3,FIXTURES/'temp_artifact_child.ultra',child,'S3-child')
        vm=work/'vm-unsupported';build(s3,FIXTURES/'temp_artifact_vm_unsupported.ultra',vm,'S3-vm-unsupported')
        run('vm-unsupported',[vm])
        consumers=[]
        for stage,producer in [('S2',s2),('S3',s3)]:
            consumer=work/('consumer-'+stage)
            build(producer,FIXTURES/'temp_artifact_lifecycle.ultra',consumer,stage+'-consumer')
            assert consumer.read_bytes().count(core)==1
            consumers.extend((stage,consumer,policy) for policy in [0,1])
        assert consumers[0][1].read_bytes()==consumers[-1][1].read_bytes()
        report['policies']=[]
        for stage,consumer,policy in consumers:
            parent=work/('owned-parent-'+stage+'-'+str(policy)+"-space ' λ");parent.mkdir(mode=0o700)
            result=run(stage+'-live-sealed-policy-'+str(policy),[consumer,parent,child,str(policy)])
            assert result.stderr==b''
            lines=result.stdout.decode().splitlines();assert lines[0]=='child-ok',lines
            fields=dict(line.split('=',1) for line in lines[1:])
            path=Path(fields['PATH']);n=int(fields['LENGTH'])
            assert n==len(os.fsencode(path)) and 1<=n<=4095
            assert int(fields['PATH_ATTEMPT_RESULT'])==127 and int(fields['CLEANUP'])==policy and int(fields['STALE'])==-1
            assert path.exists()==bool(policy)
            if policy:
                assert path.read_bytes()==child.read_bytes() and path.stat().st_mode&0o777==0o700
                # Self-authored known fixture only; not runtime pathname authority.
                path.unlink();path.parent.rmdir()
            else:assert not path.parent.exists()
            assert not list(parent.iterdir())
            report['policies'].append({'producer_stage':stage,'consumer_sha256':sha(consumer),'policy':policy,'exact_path_len':n,'live_sealed_execution':True,
                                       'writer_slot_reused_before_exec':True,'cap_directory_fds_absent_in_child':True,
                                       'invalid_policy_non_consumption':True,'stale_rejected':True})
        bad=work/'invalid-image';bad.write_bytes(b'invalid executable image\n')
        parent=work/'owned-parent-negative-attempt';parent.mkdir(mode=0o700)
        failed=run('S3-negative-attempt-close-only',[consumers[-1][1],parent,bad,'0'],expected=86)
        fields=dict(line.split('=',1) for line in failed.stdout.decode().splitlines())
        assert int(fields['PATH_ATTEMPT_RESULT'])<0 and fields['CLEANUP']=='1' and fields['STALE']=='-1'
        retained=Path(fields['PATH']);assert retained.read_bytes()==bad.read_bytes()
        assert retained.stat().st_mode&0o777==0o700 and failed.stderr==b''
        report['negative_attempt']={'path_primitive_return':int(fields['PATH_ATTEMPT_RESULT']),
                                    'cleanup':1,'retained_path':str(retained),'retained_sha256':sha(retained),
                                    'no_child_started_inference':False}
        # Keep this exact private residue as evidence of close-only behavior.
        # Own child with a restrictive creation mask: failed acquisition is clean,
        # or exact FD chmod repairs acquired modes; full 0777 prevents dir open.
        parent=work/'owned-parent-umask';parent.mkdir(mode=0o700)
        failed=run('S3-restrictive-umask',[consumers[-1][1],parent,child,'0'],expected=81,umask=0o777)
        assert failed.stdout==b'-1\n' and failed.stderr==b'' and not list(parent.iterdir())
        report['restrictive_umask_clean_failure']=True
        # Emission is not execution evidence for foreign native platforms.
        targets=['macos-arm64','macos-x86_64','linux-arm64','linux-x86_64','linux-riscv64',
                 'windows-arm64','windows-x86_64','macos-universal','wasm','wasi']
        emitted={}
        for target in targets:
            artifact=work/('emit-'+target+'.bin')
            build(s3,FIXTURES/'temp_artifact_unsupported.ultra',artifact,'emit-'+target,target)
            emitted[target]=artifact
        # Standard WASI implementation, zero preopens; bare WASM needs no imports.
        runner=work/'unsupported-wasm.cjs'
        runner.write_text("""const fs = require('node:fs');
const { WASI } = require('node:wasi');
(async () => {
  const bytes = fs.readFileSync(process.argv[2]);
  if (process.argv[3] === 'wasi') {
    const wasi = new WASI({ version: 'preview1', args: ['probe'], env: { PATH: '' }, preopens: {}, returnOnExit: true });
    const { instance } = await WebAssembly.instantiate(bytes, { wasi_snapshot_preview1: wasi.wasiImport });
    process.exit(wasi.start(instance));
  }
  const { instance } = await WebAssembly.instantiate(bytes, {});
  process.exit(Number(instance.exports.main()));
})();
""")
        report['wasm_runner_sha256']=sha(runner)
        for target in ['wasm','wasi']:
            run('live-unsupported-'+target,['/opt/homebrew/bin/bun',runner,emitted[target],target])
        c_source=run('emit-c99',[s3,'emit-c',FIXTURES/'temp_artifact_unsupported.ultra','--lib-dir',ROOT/'lib'])
        c_path=work/'emit-c99.c';c_path.write_bytes(c_source.stdout)
        report['artifacts']['emit-c99']={'path':str(c_path),'sha256':sha(c_path),'bytes':c_path.stat().st_size}
        c99=work/'c99-unsupported'
        run('reference-cc-c99',['/usr/bin/cc','-std=c99','-O0',c_path,'-o',c99])
        report['artifacts']['reference-c99']={'path':str(c99),'sha256':sha(c99),'bytes':c99.stat().st_size}
        run('live-unsupported-c99',[c99])
        report['unsupported_live_routes']=['self-hosted VM','bare WASM/Bun','WASI/Bun','C99/Apple cc']
        report['foreign_native_runtime']='not executed; emission only'
        report['passed']=True
    finally:save()
    print(work/'lineage.json')

if __name__=='__main__':main()
