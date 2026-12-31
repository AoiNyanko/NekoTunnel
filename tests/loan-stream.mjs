import assert from 'node:assert/strict'
import {createInterface} from 'node:readline'
import {setTimeout as wait} from 'node:timers/promises'
import {installLending,loanHello,writeLoan} from '../bridge/lending.mjs'
import {registerHarness} from '../bridge/harness.mjs'

// The same controller and Host exercise scoped IPC alone and the Rust loopback.
export async function checkLending({link,ipc,root}){
  const registered=new Set()
  const agent={id:'chat',ctx:{tools:{register(def){
    registered.add(def)
    return ()=>registered.delete(def)
  }}}}
  const lending=await installLending({
    webServer:{register(){}},get:()=>new Map([[agent.id,agent]])
  },root)
  const provider={async create(session){
    const auth=new AbortController()
    lending.bind(auth,session)
    return {lend:socket=>lending.stream(auth,socket),close:()=>auth.abort()}
  }}
  const service=await registerHarness({ipc:'scoped:'+ipc,provider})
  const sockets=[]
  const invoke=()=>[...registered].find(d=>d.name.startsWith('borrow_')).execute({},{agent})
  async function open(){
    const s=await link.open('harness')
    sockets.push(s)
    const lines=createInterface({input:s})[Symbol.asyncIterator]()
    s.write(loanHello.slice(0,1))
    s.write(loanHello.slice(1))
    const send=data=>writeLoan(s,data)
    send({type:'offer',name:'sample',sessions:['chat'],tools:[
      {id:'android_status',name:'Status',inputSchema:{type:'object'}}
    ]})
    const read=async()=>{
      const timeout=setTimeout(()=>s.destroy(),5000)
      try{return JSON.parse((await lines.next()).value)}
      finally{clearTimeout(timeout)}
    }
    return {read,send,s}
  }
  try{
    const first=await open()
    assert.equal((await first.read()).offers[0].state,'pending')
    assert.equal(registered.size,0)
    const [{id}]=lending.list()
    await lending.manage({op:'approve',id})
    assert.equal((await first.read()).offers[0].state,'ready')
    const unknown=assert.rejects(invoke(),/offline_result_unknown/)
    const old=await first.read()
    assert.equal(old.type,'call')
    // Race a new stream against the FIN from the original stream.
    const next=await open()
    assert.equal((await next.read()).offers[0].state,'ready')
    await unknown
    first.s.destroy()
    const response=invoke()
    const call=await next.read()
    assert.notEqual(call.id,old.id)
    next.send({type:'result',id:old.id,value:'stale'})
    next.send({type:'result',id:call.id,value:'ok'})
    assert.deepEqual(await response,{result:'ok'})
    next.send({type:'stop'})
    for(let i=0;i<100&&lending.list()[0].online;i++)await wait(20)
    assert.equal(lending.list()[0].online,false)
    assert.equal(registered.size,0)
    next.s.destroy()
    const last=await open()
    assert.equal((await last.read()).offers[0].state,'ready')
    const revoked=assert.rejects(invoke(),/revoked_result_unknown/)
    const pending=await last.read()
    await lending.manage({op:'remove',id})
    await revoked
    assert.deepEqual(await last.read(),{type:'cancel',id:pending.id})
    assert.equal((await last.read()).offers[0].state,'removed')
    assert.equal(registered.size,0)
    const retry=await open()
    assert.equal((await retry.read()).offers[0].state,'removed')
    assert.deepEqual(lending.list(),[])
  }finally{
    for(const s of sockets)s.destroy()
    await service.close()
    await lending.close()
  }
}
