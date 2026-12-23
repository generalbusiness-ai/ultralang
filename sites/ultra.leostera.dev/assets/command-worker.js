import {demos,execute} from './commands.js'
import {runWasi} from './wasi.js'

let module
onmessage=async({data:{id,slug,values}})=>{
  try {
    if(!Object.hasOwn(demos,slug))throw Error('Unknown example.')
    if(!module){
      const response=await fetch('/wasm/examples/'+slug+'.wasm')
      if(!response.ok)throw Error('The example could not be loaded. Check your connection and try again.')
      module=await WebAssembly.compile(await response.arrayBuffer())
    }
    const result=await execute(module,slug,values,runWasi)
    postMessage({id,...result})
  }catch(error){
    const body=error instanceof WebAssembly.RuntimeError?
      'The program stopped while processing this input. Edit it or reset the sample.':error.message
    postMessage({id,body,failed:true,commands:[]})
  }
}
