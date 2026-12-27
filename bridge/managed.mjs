import {connect} from '../sdk.mjs'
import {setTimeout as delay} from 'node:timers/promises'

// A new transport never inherits byte streams or pending service opens.
// Applications re-query state and re-subscribe after the connected event.
export async function managed(options, dial=connect) {
  const {onState=()=>{},retry=3,signal,...config}=options
  signal?.throwIfAborted()
  let current, stopped=false, generation=0, finish
  const done=new Promise(resolve=>{finish=resolve})
  const ac=new AbortController()
  const changes=new EventTarget()
  function waitForReconnect(previous,signal){
    return new Promise((resolve,reject)=>{
      function changed(){
        if(!stopped&&!signal?.aborted&&(!current||generation<=previous))return
        changes.removeEventListener('change',changed)
        signal?.removeEventListener('abort',changed)
        if(signal?.aborted)reject(signal.reason)
        else if(stopped)reject(Error('session closed'))
        else resolve(generation)
      }
      changes.addEventListener('change',changed)
      signal?.addEventListener('abort',changed,{once:true})
      changed()
    })
  }
  async function close(){
    if(stopped)return done
    stopped=true
    changes.dispatchEvent(new Event('change'))
    signal?.removeEventListener('abort',close)
    ac.abort()
    config.password=undefined
    config.otp=undefined
    try{await current?.close()}
    finally{finish();onState('closed',generation)}
  }
  async function disconnected(link,reason){
    if(stopped||current!==link)return
    current=undefined
    if(reason?.ownerDisconnected)return close()
    onState('offline',generation)
    // Manual approval is single-use. A disconnect must not silently ask again.
    if(!config.otp&&config.password!==''){
      for(let n=0;n<retry&&!stopped;n++){
        try{
          await delay(Math.min(8000,500*2**n),undefined,{signal:ac.signal})
          if(stopped)return
          await start()
          return
        }catch(e){
          if(stopped)return
          if(/refused|identity|signature|password|login|rate limit/i.test(e.message))break
        }
      }
    }
    await close()
  }
  async function start(){
    const link=await dial({...config,signal:ac.signal})
    if(stopped){await link.close();throw Error('closed')}
    current=link
    ++generation
    changes.dispatchEvent(new Event('change'))
    link.done.then(result=>disconnected(link,result),()=>disconnected(link))
    onState('connected',generation)
  }
  signal?.addEventListener('abort',close,{once:true})
  try{await start()}catch(e){await close();throw e}
  return {done,close,waitForReconnect,get generation(){return generation},async open(service){
    const link=current
    if(!link||stopped)throw Error('session offline')
    const stream=await link.open(service)
    if(current!==link||stopped){
      stream.destroy()
      throw Error('session changed during service open')
    }
    return stream
  }}
}
