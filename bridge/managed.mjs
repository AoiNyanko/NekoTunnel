import {connect} from '../sdk.mjs'

// Reopen only the transport. The original byte streams terminate; callers
// decide how to query history or re-subscribe. Never replay a failed call.
export async function managed(options, dial=connect) {
  const {onState=()=>{},retry=3, ...config}=options
  let current, pending, stopped=false, generation=0, finish
  const done=new Promise(resolve=>{finish=resolve})
  const ac=new AbortController()
  const close=async()=>{
    if(stopped)return
    stopped=true
    ac.abort()
    await current?.close()
    config.password=undefined
    config.otp=undefined
    finish()
    onState('closed',generation)
  }
  async function start(){
    const link=await dial({...config,signal:ac.signal})
    if(stopped){await link.close();throw Error('closed')}
    current=link
    ++generation
    onState('connected',generation)
    link.done.then(async()=>{
      if(stopped||current!==link)return
      current=undefined
      onState('offline',generation)
      if(config.otp||!retry){await close();return}
      pending=(async()=>{
        for(let n=0; n<retry&&!stopped; n++){
          await new Promise(r=>setTimeout(r, Math.min(8000,500*2**n)))
          if(stopped)break
          try{return await start()}catch(e){
            if(/refused|identity|signature|password|login|rate limit/i.test(e.message))break
          }
        }
        await close()
      })()
    })
    return link
  }
  await start()
  return {done,close,get generation(){return generation},async open(service){
    const link=current??await pending
    if(!link||stopped)throw Error('session offline')
    return link.open(service)
  }}
}
