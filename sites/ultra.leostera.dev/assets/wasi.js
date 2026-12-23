// The 19 Preview 1 imports emitted by ultrac. Each run starts with exactly
// three streams and a preopened directory containing only the example files.
// There is no host filesystem, shell, or network behind these handles.
const encoder = new TextEncoder()
const decoder = new TextDecoder()
const encode = value => typeof value === 'string' ? encoder.encode(value) : value
const empty = new Uint8Array()
const MAX_BYTES = 4 * 1024 * 1024
const modified = 1700000000000000000n
const BADF=8, EXIST=20, ISDIR=31, NOENT=44, NOTDIR=54, NOTEMPTY=55, DENIED=76
function flatten(chunks) {
  const bytes = new Uint8Array(chunks.reduce((n,chunk)=>n+chunk.length,0))
  let offset=0
  for (const chunk of chunks) {bytes.set(chunk,offset);offset+=chunk.length}
  return bytes
}
export async function runWasi(module, slug, {args=[],stdin=''}={}, files=new Map()) {
  // Fresh memory and file offsets on each invocation. Only files are shared
  // between consecutive commands within the same user-initiated run.
  const argv = [slug,...args].map(s=>encode(String(s)+'\0'))
  const env = [encode('LANG=en_US.UTF-8\0')]
  const stdout=[],stderr=[], exit={}
  const dirs=new Set([''])
  for (const [name,body] of files) {
    files.set(name,encode(body))
    const parts=name.split('/')
    for (let i=1;i<parts.length;i++)dirs.add(parts.slice(0,i).join('/'))
  }
  const handles=new Map([[0,{data:encode(stdin),at:0}],[1,{stream:stdout}],[2,{stream:stderr}],[3,{dir:''}]])
  let memory,code=0,next=4,total=0
  const bytes=(at,n)=>new Uint8Array(memory.buffer,at,n)
  const view=()=>new DataView(memory.buffer)
  const store=(p,n)=>view().setUint32(p,n,true)
  const load=p=>view().getUint32(p,true)
  function strings(list,p,buf){
    for(const arg of list){store(p,buf);bytes(buf,arg.length).set(arg);buf+=arg.length;p+=4}
    return 0
  }
  function sizes(list,count,n){
    store(count,list.length);store(n,list.reduce((a,b)=>a+b.length,0));return 0
  }
  function path(fd,ptr,len){
    const base=handles.get(fd)?.dir
    if(base===undefined)return null
    const parts=base?base.split('/'):[]
    for(const part of decoder.decode(bytes(ptr,len)).split('/')){
      if(!part || part==='.')continue
      if(part==='..'){
        if(!parts.length)return null
        parts.pop()
      }else parts.push(part)
    }
    return parts.join('/')
  }
  function stat(name,out,type=0,size=0){
    if(!type){
      if(dirs.has(name))type=3
      else if(files.has(name)){type=4;size=files.get(name).length}
      else return NOENT
    }
    bytes(out,64).fill(0)
    const v=view()
    v.setUint8(out+16,type)
    v.setBigUint64(out+24,1n,true)
    v.setBigUint64(out+32,BigInt(size),true)
    for(const i of [40,48,56])v.setBigUint64(out+i,modified,true)
    return 0
  }
  function list(dir){
    const entries=[]
    const prefix=dir?dir+'/':''
    for(const name of [...dirs,...files.keys()]){
      const tail=name.slice(prefix.length)
      if(!name.startsWith(prefix)||!tail||tail.includes('/'))continue
      entries.push({name:encode(tail),type:dirs.has(name)?3:4})
    }
    return entries
  }
  const api={
    args_sizes_get:(c,n)=>sizes(argv,c,n),
    args_get:(p,b)=>strings(argv,p,b),
    environ_sizes_get:(c,n)=>sizes(env,c,n),
    environ_get:(p,b)=>strings(env,p,b),
    fd_prestat_get(fd,p){
      if(fd!==3)return BADF
      store(p,0);store(p+4,1);return 0
    },
    fd_prestat_dir_name(fd,p,n){
      if(fd!==3 || !n)return BADF
      bytes(p,1)[0]=46;return 0
    },
    fd_close:fd=>handles.delete(fd)?0:BADF,
    fd_filestat_get(fd,p){
      const h=handles.get(fd)
      if(!h)return BADF
      return fd<3?stat(null,p,2):stat(h.dir??h.file,p)
    },
    path_filestat_get:(fd,flags,p,n,out)=>stat(path(fd,p,n),out),
    path_open(fd,lookup,p,n,flags,rights,inherit,mode,out){
      const name=path(fd,p,n)
      if(name===null)return DENIED
      if(dirs.has(name)){
        if(flags&1)return ISDIR
        handles.set(next,{dir:name})
      }else{
        if(flags&2)return files.has(name)?NOTDIR:NOENT
        if(files.has(name)){
          if((flags&5)===5)return EXIST
          if(flags&8)files.set(name,empty)
        }else{
          if(!(flags&1))return NOENT
          if(!dirs.has(name.slice(0,Math.max(0,name.lastIndexOf('/')))))return NOENT
          files.set(name,empty)
        }
        handles.set(next,{file:name,at:mode&1?files.get(name).length:0})
      }
      store(out,next++);return 0
    },
    fd_read(fd,iov,count,out){
      const h=handles.get(fd)
      if(!h || h.stream)return BADF
      if(h.dir!==undefined)return ISDIR
      const data=h.data??files.get(h.file)
      if(!data)return NOENT
      const start=h.at
      for(let i=0;i<count && h.at<data.length;i++,iov+=8){
        const n=Math.min(load(iov+4),data.length-h.at)
        bytes(load(iov),n).set(data.subarray(h.at,h.at+n));h.at+=n
      }
      store(out,h.at-start);return 0
    },
    fd_write(fd,iov,count,out){
      const h=handles.get(fd)
      if(!h || h.data)return BADF
      if(h.dir!==undefined)return ISDIR
      let written=0
      for(let i=0;i<count;i++,iov+=8){
        const n=load(iov+4)
        total+=n
        if(total>MAX_BYTES)throw Error('The example produced too much output. Try a smaller input.')
        const chunk=bytes(load(iov),n)
        if(h.stream)h.stream.push(chunk.slice())
        else{
          const current=files.get(h.file)
          if(!current)return NOENT
          let target=current
          if(h.at+n>current.length){
            target=new Uint8Array(h.at+n)
            target.set(current)
            files.set(h.file,target)
          }
          target.set(chunk,h.at)
          h.at+=n
        }
        written+=n
      }
      store(out,written);return 0
    },
    fd_readdir(fd,ptr,len,cookie,out){
      const h=handles.get(fd)
      if(!h)return BADF
      if(h.dir===undefined)return NOTDIR
      const entries=list(h.dir)
      let used=0
      for(let i=Number(cookie);i<entries.length && used<len;i++){
        const {name,type}=entries[i]
        const record=new Uint8Array(24+name.length)
        const v=new DataView(record.buffer)
        v.setBigUint64(0,BigInt(i+1),true)
        v.setBigUint64(8,BigInt(i+2),true)
        v.setUint32(16,name.length,true)
        v.setUint8(20,type);record.set(name,24)
        const n=Math.min(len-used,record.length)
        bytes(ptr+used,n).set(record.subarray(0,n));used+=n
      }
      store(out,used);return 0
    },
    path_create_directory(fd,p,n){
      const name=path(fd,p,n)
      if(name===null)return DENIED
      if(files.has(name)||dirs.has(name))return EXIST
      dirs.add(name);return 0
    },
    path_remove_directory(fd,p,n){
      const name=path(fd,p,n)
      if(!name)return DENIED
      if(list(name).length)return NOTEMPTY
      return dirs.delete(name)?0:NOENT
    },
    path_unlink_file:(fd,p,n)=>files.delete(path(fd,p,n))?0:NOENT,
    path_rename(a,p,n,b,q,m){
      const from=path(a,p,n),to=path(b,q,m)
      if(!from||!to)return DENIED
      if(!files.has(from))return NOENT
      if(from!==to){files.set(to,files.get(from));files.delete(from)}
      return 0
    },
    clock_time_get(kind,precision,p){
      const ms=kind===0?Date.now():performance.now()
      view().setBigUint64(p,BigInt(Math.floor(ms*1e6)),true)
      return 0
    },
    proc_exit(status){code=status;throw exit}
  }
  const app=await WebAssembly.instantiate(module,{wasi_snapshot_preview1:api})
  memory=app.exports.memory
  try{app.exports._start()}catch(error){if(error!==exit)throw error}
  return {code,stdout:flatten(stdout),stderr:decoder.decode(flatten(stderr))}
}
