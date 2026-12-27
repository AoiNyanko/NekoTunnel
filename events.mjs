// A named, read-only feed. Every controller granted this service sees
// the same history. Never put requests, credentials or approvals in here.
import {randomUUID} from 'node:crypto'
import {register} from './sdk.mjs'

const MAX=256*1024
function invalid(message){return Object.assign(Error(message),{code:'NEKO_PROTOCOL'})}
function gap(){return Object.assign(Error('event history unavailable; fetch a snapshot'),{code:'NEKO_GAP'})}

async function* lines(socket,max){
  let rest=Buffer.alloc(0)
  for await(const chunk of socket.iterator({destroyOnReturn:false})){
    let start=0
    for(;;){
      const end=chunk.indexOf(10,start)
      const part=chunk.subarray(start,end<0?chunk.length:end)
      if(rest.length+part.length>max)throw invalid('oversized event frame')
      rest=rest.length?Buffer.concat([rest,part]):part
      if(end<0)break
      let value
      try{value=JSON.parse(rest.toString())}catch{throw invalid('invalid event frame')}
      rest=Buffer.alloc(0)
      yield value
      start=end+1
    }
  }
}
function valid(cursor){
  const {epoch,seq}=cursor??{}
  return typeof epoch==='string'&&epoch.length===36&&Number.isSafeInteger(seq)&&seq>=0
}

export async function registerEvents({ipc,maxBytes=4194304,maxEvents=1024}){
  if(![maxBytes,maxEvents].every(n=>Number.isSafeInteger(n)&&n>0))throw RangeError('invalid history limit')
  const epoch=randomUUID(),history=new Map(),readers=new Set()
  let seq=0,bytes=0,closed=false
  const server=await register(ipc,async s=>{
    s.setTimeout(8000,()=>s.destroy())
    let request
    for await(const frame of lines(s,256)){request=frame;break}
    if(request?.v!==1||!(request.after===null||request.after&&valid(request.after)))throw invalid('bad cursor')
    s.setTimeout(0)
    s.on('end',()=>s.destroy())
    s.on('data',()=>s.destroy())
    s.resume()
    let next=request.after===null?seq-history.size+1:request.after.seq+1
    const fail=()=>{readers.delete(pump);s.end('{"gap":true}\n')}
    let blocked=false
    function pump(){
      if(blocked||s.destroyed)return
      while(next<=seq){
        const frame=history.get(next++)
        if(!frame)return fail()
        if(!s.write(frame)){
          blocked=true
          s.once('drain',()=>{blocked=false;pump()})
          return
        }
      }
    }
    if(request.after&&(request.after.epoch!==epoch||request.after.seq>seq))return fail()
    readers.add(pump)
    s.once('close',()=>readers.delete(pump))
    pump()
  })
  return {
    publish(value){
      if(closed)throw Error('feed closed')
      const cursor={epoch,seq:seq+1}
      const data=JSON.stringify(value)
      if(data===undefined)throw invalid('expected JSON data')
      const frame=Buffer.from('{"cursor":'+JSON.stringify(cursor)+',"value":'+data+'}\n')
      if(frame.length>Math.min(MAX,maxBytes))throw invalid('event too large')
      history.set(++seq,frame)
      bytes+=frame.length
      while(bytes>maxBytes||history.size>maxEvents){
        const first=seq-history.size+1
        bytes-=history.get(first).length
        history.delete(first)
      }
      for(const pump of readers)pump()
      return cursor
    },
    get cursor(){return {epoch,seq}},
    async close(){closed=true;await server.close();history.clear();readers.clear()}
  }
}

// Resume after the last yielded event only. Consumers that need durable
// processing must save the cursor alongside their own committed state.
export async function* subscribe(session,{service,after=null,signal}){
  if(after!==null&&!valid(after))throw invalid('invalid starting cursor')
  for(;;){
    signal?.throwIfAborted()
    const generation=session.generation
    const s=await session.open(service)
    const cancel=()=>s.destroy()
    signal?.addEventListener('abort',cancel,{once:true})
    try{
      signal?.throwIfAborted()
      s.write(JSON.stringify({v:1,after})+'\n')
      for await(const record of lines(s,MAX)){
        signal?.throwIfAborted()
        if(record?.gap===true)throw gap()
        const cursor=record?.cursor
        if(!cursor||!valid(cursor)||!Object.hasOwn(record,'value'))throw invalid('invalid event')
        if(after&&(cursor.epoch!==after.epoch||cursor.seq!==after.seq+1))throw gap()
        after={epoch:cursor.epoch,seq:cursor.seq}
        yield record
      }
    }catch(e){
      if(!['ECONNRESET','EPIPE','ERR_STREAM_PREMATURE_CLOSE'].includes(e.code))throw e
    }finally{
      signal?.removeEventListener('abort',cancel)
      s.destroy()
    }
    signal?.throwIfAborted()
    if(!session.waitForReconnect)throw Error('event stream interrupted')
    const timeout=AbortSignal.timeout(45000)
    await session.waitForReconnect(generation,signal?AbortSignal.any([timeout,signal]):timeout)
  }
}
