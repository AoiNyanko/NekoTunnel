import test from 'node:test'
import assert from 'node:assert/strict'
import {PassThrough} from 'node:stream'
import {followHistory,olderHistory} from '../bridge/history.mjs'

const params={sessionId:'same-id',throughSeq:90,beforeSeq:51}
const record=(seq,text)=>({event:{type:'user/message',seq,data:{content:[{type:'text',text}]}}})
const value={cursor:50,records:[record(40,'上一页')],hasMore:true}

test('preserve the history window on fallback only for an absent endpoint',async()=>{
  for(const missing of [{status:404},{code:'gateway/invocation-unavailable',details:{endpoint:'session/page'}}]){
    const calls=[]
    const data=await olderHistory({async request(path,body){
      calls.push(path)
      assert.deepEqual(body.payload.args.request,{address:{kind:'session',sessionId:'same-id'},throughSeq:90,beforeSeq:51,maxMessages:40})
      if(calls.length===1){
        if(missing.status)throw missing
        return {result:{ok:false,error:missing}}
      }
      return {result:{ok:true,value}}
    }},params)
    assert.deepEqual(calls,['/api/session/page','/api/session/events'])
    assert.equal(data.before,40)
    assert.equal(data.messages[0].text,'上一页')
    assert.ok(data.more)
  }
  for(const [error,code] of [[{status:403},'denied'],[{code:'session/not-found'},'missing'],
    [{code:'ECONNRESET'},'network'],[{code:'gateway/invocation-unavailable',details:{endpoint:'other'}},'unsupported']]){
    let calls=0
    await assert.rejects(olderHistory({async request(){
      calls++
      if(error.status)throw error
      return {result:{ok:false,error}}
    }},params),{code})
    assert.equal(calls,1)
  }
})

test('follow exposes only committed text from the chosen stream and stops on gaps or disconnect',async()=>{
  for(const disconnect of [false,true]){
    const abort=new AbortController(),response=new PassThrough()
    let closed=false,open
    const socket={send(s){open=JSON.parse(s)},close(){closed=true}}
    response.setHeader=()=>{}
    followHistory({followSocket:()=>socket},params.sessionId,response,abort.signal)
    socket.onopen()
    assert.equal(open.endpoint,'session/follow')
    assert.equal(open.payload.args.request.address.sessionId,'same-id')
    const send=(value,streamId=open.streamId)=>socket.onmessage({data:JSON.stringify({type:'item',streamId,value})})
    send({type:'snapshot',...value},'other')
    send({type:'snapshot',...value})
    send({type:'event',event:{seq:51,type:'assistant/message',data:{message:{content:[
      {type:'reasoning',text:'private'},{type:'text',text:'reply'}]}}}})
    if(disconnect)abort.abort()
    else send({type:'event',...record(53,'out-of-order')})
    send({type:'event',...record(52,'retired')})
    assert.ok(closed)
    let text=''
    for await(const chunk of response)text+=chunk.toString()
    const lines=text.trim().split('\n').map(s=>JSON.parse(s))
    assert.deepEqual(lines.map(v=>v.type),['snapshot','event','error'])
    assert.deepEqual(lines[1].messages,[{seq:51,role:'assistant',text:'reply'}])
    assert.equal(lines[2].code,disconnect?'offline':'network')
  }
})
