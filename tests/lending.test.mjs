import test from 'node:test'
import assert from 'node:assert/strict'
import {mkdtemp,readFile,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {installLending} from '../bridge/lending.mjs'
import {listenTools,manageLocal} from '../bridge/tools-cli.mjs'

const tool={id:'mcp__clock',name:'Clock',description:'read time',inputSchema:{type:'object',properties:{}}}
const offer={action:'poll',name:'A',sessions:['a'],tools:[tool],results:[]}
const signal=new AbortController().signal
test('headless owner uses only the private Linux profile socket',{skip:process.platform!=='linux'},async t=>{
  const {a,lending,connect,dir}=await setup(t)
  const stop=await listenTools(dir,lending)
  const peer=connect()
  const request=lending.poll(peer,offer,signal)
  try{
    const {items:[{id}]}=await manageLocal(dir,['list'])
    assert.ok((await manageLocal(dir,['approve',id])).ok)
    assert.equal(a.registered.size,1)
    assert.ok((await manageLocal(dir,['block',id,'a'])).ok)
    assert.equal(a.registered.size,0)
    assert.equal((await manageLocal(dir,['execute',id])).ok,false)
  }finally{
    peer.abort()
    await request
    await stop()
  }
})
function agent(id){
  const registered=new Set()
  return {id,registered,ctx:{tools:{register(def){
    registered.add(def)
    return ()=>registered.delete(def)
  }}}}
}
async function setup(t){
  const dir=await mkdtemp(join(tmpdir(),'nt-lending-'))
  const a=agent('a'),b=agent('b')
  const handlers={}
  const ctx={
    on(type,fn){handlers[type]=fn},
    webServer:{register(){}},
    get(key){return key==='agents'?new Map([['a',a],['b',b]]):null}
  }
  const lending=await installLending(ctx,dir)
  t.after(async()=>{await lending.close();await rm(dir,{recursive:true,force:true})})
  let n=0
  function connect(publicKey='same-device'){
    const controller=new AbortController()
    lending.bind(controller,{sessionId:String(++n),publicKey})
    return controller
  }
  return {a,b,lending,handlers,connect,dir}
}
test('borrowed tools require owner approval and exist only in authorized active sessions',async t=>{
  const {a,b,lending,connect,dir,handlers}=await setup(t)
  const peer=connect()
  await assert.rejects(lending.poll(new AbortController(),offer,signal))
  const polling=lending.poll(peer,offer,signal)
  const [{id,approved}]=lending.list()
  assert.equal(approved,false)
  assert.equal(a.registered.size,0)
  await lending.manage({op:'approve',id})
  assert.equal(a.registered.size,1)
  assert.equal(b.registered.size,0)
  const [def]=a.registered
  await assert.rejects(def.execute({},{agent:b,signal}))
  const response=def.execute({},{agent:a,signal})
  const {calls:[call]}=await polling
  assert.equal(call.tool,tool.id)
  assert.equal(call.sessionId,a.id)
  const next=lending.poll(peer,{...offer,results:[{id:call.id,value:'answer'}]},signal)
  assert.deepEqual(await response,{result:'answer'})
  await lending.manage({op:'edit',id,name:'Clock B',extra:['b'],blocked:['a']})
  assert.equal(a.registered.size,0)
  await assert.rejects(def.execute({},{agent:a,signal}))
  assert.equal(b.registered.size,1)
  handlers['agent/disposed']({agent:b})
  assert.equal(b.registered.size,0)
  const reloaded=agent('b')
  handlers['agent/created']({agent:reloaded})
  assert.equal(reloaded.registered.size,1)
  peer.abort()
  await next
  assert.equal(reloaded.registered.size,0)
  assert.equal(lending.list()[0].online,false)
  const saved=await readFile(join(dir,'managed-tools.json'),'utf8')
  assert.doesNotMatch(saved,/same-device|read time|mcp__clock|inputSchema|answer/)
  const other=connect('changed-key')
  const offer2=lending.poll(other,offer,signal)
  assert.equal(lending.list().find(r=>r.online).approved,false)
  assert.equal(a.registered.size,0)
  other.abort()
  await offer2
})
test('disconnect cancels an in-flight request, reconnect never repeats it, removal revokes access',async t=>{
  const {a,lending,connect}=await setup(t)
  const peer=connect()
  const first=lending.poll(peer,offer,signal)
  const [{id}]=lending.list()
  await lending.manage({id,op:'approve'})
  const [def]=a.registered
  const call=def.execute({},{agent:a,signal})
  assert.equal((await first).calls.length,1)
  peer.abort()
  await assert.rejects(call,/result_unknown/)
  const back=connect()
  const second=lending.poll(back,offer,signal)
  assert.equal(a.registered.size,1)
  await lending.manage({id,op:'disable'})
  assert.equal(a.registered.size,0)
  await lending.manage({id,op:'enable'})
  assert.equal(a.registered.size,1)
  await lending.manage({id,op:'remove'})
  assert.equal(a.registered.size,0)
  back.abort()
  assert.equal((await second).calls.length,0)
  assert.deepEqual(lending.list(),[])
})
