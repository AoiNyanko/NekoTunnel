// A controller-owned reader. Never send Host HTML, arbitrary RPC, tool inputs,
// client credentials, model reasoning or approval requests to this view.
import {randomUUID} from 'node:crypto'

function problem(code){return Object.assign(Error('Remote history unavailable'),{code})}
function failure(error){
  if([401,403].includes(error?.status)||/denied|forbidden|unauthorized/.test(error?.code))return 'denied'
  if(/not-found|unknown-session|missing-session/.test(error?.code))return 'missing'
  if(error?.code==='gateway/invocation-unavailable'||error?.status===404)return 'unsupported'
  return 'network'
}
function message(e){
  const role=e?.type==='user/message'?'user':e?.type==='assistant/message'?'assistant':null
  if(!role)return []
  const content=(role==='user'?e.data:e.data?.message)?.content
  const text=typeof content==='string'?content:Array.isArray(content)?
    content.filter(p=>p?.type==='text'&&typeof p.text==='string').map(p=>p.text).join(''):''
  return [{seq:e.seq,role,text}]
}
function page(input){
  if(!Array.isArray(input?.records)||!Number.isSafeInteger(input.cursor))throw problem('network')
  const events=input.records.map(r=>r.event)
  if(events.some(e=>!Number.isSafeInteger(e?.seq)))throw problem('network')
  const before=events[0]?.seq
  return {cursor:input.cursor,before,more:!!input.hasMore&&before!==undefined,messages:events.flatMap(message)}
}
const address=sessionId=>({kind:'session',sessionId})
export async function olderHistory(web,{sessionId,throughSeq,beforeSeq}){
  if(!Number.isSafeInteger(throughSeq)||!Number.isSafeInteger(beforeSeq)||beforeSeq<1||beforeSeq>throughSeq)
    throw problem('invalid')
  const request={address:address(sessionId),throughSeq,beforeSeq,maxMessages:40}
  const signal=AbortSignal.timeout(15000)
  for(const method of ['session/page','session/events']){
    let result
    try{
      const body={type:'client-request',method,rpcId:randomUUID(),payload:{args:{request}}}
      result=(await web.request('/api/'+method,body,signal))?.result
    }catch(error){
      if(error.status===404&&method==='session/page')continue
      throw problem(failure(error))
    }
    if(result?.ok){
      const data=page(result.value)
      if(data.before>=beforeSeq)throw problem('network')
      return data
    }
    const e=result?.error
    if(method==='session/page'&&e?.code==='gateway/invocation-unavailable'&&e.details?.endpoint===method)continue
    throw problem(failure(e))
  }
}

export function followHistory(web,sessionId,response,signal){
  signal.throwIfAborted()
  const socket=web.followSocket(),streamId=randomUUID()
  response.setHeader('Content-Type','application/x-ndjson')
  response.setHeader('X-Content-Type-Options','nosniff')
  response.setHeader('X-Accel-Buffering','no')
  let closed=false,cursor
  const deadline=setTimeout(()=>stop('network'),16000)
  function stop(code){
    if(closed)return
    closed=true
    clearTimeout(deadline)
    signal.removeEventListener('abort',offline)
    socket.close()
    if(!response.destroyed)response.end(code?JSON.stringify({type:'error',code})+'\n':undefined)
  }
  function offline(){stop('offline')}
  signal.addEventListener('abort',offline,{once:true})
  response.once('close',()=>stop())
  socket.onerror=socket.onclose=()=>stop('network')
  socket.onopen=()=>{
    if(!closed)socket.send(JSON.stringify({type:'open',streamId,endpoint:'session/follow',
      payload:{args:{request:{address:address(sessionId),maxMessages:40}}}}))
  }
  socket.onmessage=({data})=>{
    if(closed)return
    try{
      const frame=JSON.parse(data)
      if(frame.streamId!==streamId)return
      if(frame.type!=='item')return stop(failure(frame.error))
      const v=frame.value
      if(cursor===undefined){
        if(v?.type!=='snapshot')return stop('network')
        const snapshot=page(v)
        clearTimeout(deadline)
        cursor=snapshot.cursor
        response.write(JSON.stringify({type:'snapshot',...snapshot})+'\n')
      }else if(v?.type==='event'){
        if(v.event?.seq!==cursor+1)return stop('network')
        cursor=v.event.seq
        const messages=message(v.event)
        if(messages.length)response.write(JSON.stringify({type:'event',messages})+'\n')
      }
      if(response.writableLength>8*1024*1024)stop('network')
    }catch{stop('network')}
  }
}
