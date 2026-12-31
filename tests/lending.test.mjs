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
    assert.equal(a.registered.size,2)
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
  assert.equal(a.registered.size,2)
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
  assert.equal(b.registered.size,2)
  handlers['agent/disposed']({agent:b})
  assert.equal(b.registered.size,0)
  const reloaded=agent('b')
  handlers['agent/created']({agent:reloaded})
  assert.equal(reloaded.registered.size,2)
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
  assert.equal(a.registered.size,2)
  await lending.manage({id,op:'disable'})
  assert.equal(a.registered.size,0)
  await lending.manage({id,op:'enable'})
  assert.equal(a.registered.size,2)
  await lending.manage({id,op:'remove'})
  assert.equal(a.registered.size,0)
  back.abort()
  assert.equal((await second).calls.length,0)
  assert.deepEqual(lending.list(),[])
})

test('a late close cannot revoke a new loan and prompt origin does not restrict other providers',async t=>{
  const {a,connect,lending,handlers}=await setup(t)
  const one=connect('first'),two=connect('second')
  const old=lending.poll(one,{...offer,loan:'old'},signal)
  const fresh=lending.poll(one,{...offer,loan:'new'},signal)
  const other=lending.poll(two,offer,signal)
  await lending.poll(one,{action:'close',loan:'old'},signal)
  for(const {id} of lending.list())await lending.manage({op:'approve',id})
  assert.equal(a.registered.size,3)
  lending.prompt(two,{sessionId:'a',requestId:'r'})
  const content=Object.freeze([Object.freeze({type:'text',text:'看看我手机电量'})])
  const message=Object.freeze({source:{kind:'user',rpcId:'r'},content})
  assert.equal(handlers['agent/pre-step'],undefined)
  const claim=(turn,rpcId)=>handlers['agent/inbox/claimed']({agent:a,turn,message:rpcId?{source:{kind:'user',rpcId}}:message})
  const lookup=[...a.registered].find(t=>t.name==='neko_device_sources')
  const query=()=>lookup.execute({},{agent:a,signal})
  claim(1)
  const sources=await query()
  assert.equal(sources.sender,lending.list()[1].source)
  assert.deepEqual(lending.list()[1].sentFrom,['a'])
  assert.equal(sources.available.length,2)
  assert.equal(sources.available.filter(x=>x.fromSender).length,1)
  assert.doesNotMatch(JSON.stringify(sources),/first|second|看看/)
  assert.deepEqual(message.content,[{type:'text',text:'看看我手机电量'}])
  lending.prompt(one,{sessionId:'a',requestId:'other'})
  claim(1,'other')
  assert.equal((await query()).sender,null)
  claim(2,'unattributed')
  assert.equal((await query()).sender,null)
  for(const auth of [one,two])lending.prompt(auth,{sessionId:'a',requestId:'collision'})
  claim(3,'collision')
  assert.equal((await query()).sender,null)
  lending.prompt(one,{sessionId:'a',requestId:'new'})
  claim(4,'new')
  assert.equal((await query()).sender,lending.list()[0].source)
  assert.equal((await fresh).offers[0].state,'ready')
  await Promise.all([old,other])
  one.abort()
  assert.equal(a.registered.size,2)
  assert.equal((await query()).sender,null)
  assert.equal((await query()).available.length,1)
  two.abort()
  await assert.rejects(query())
})

test('private Unix socket recovery refuses a live listener and a regular file',{skip:process.platform==='win32'},async t=>{
  const {listenLocal}=await import('../sdk.mjs')
  const {createServer}=await import('node:net')
  const {execFileSync}=await import('node:child_process')
  const {writeFile}=await import('node:fs/promises')
  const {dir}=await setup(t)
  const path=join(dir,'dead.sock')
  assert.throws(()=>execFileSync(process.execPath,['-e',
    "require('net').createServer().listen(process.argv[1],()=>process.kill(process.pid,'SIGKILL'))",path],
    {stdio:'ignore'}),{signal:'SIGKILL'})
  const server=createServer(socket=>socket.end())
  await listenLocal(server,path)
  try{await assert.rejects(listenLocal(createServer(),path),{code:'EADDRINUSE'})}
  finally{await new Promise(resolve=>server.close(resolve))}
  await writeFile(path,'safe')
  await assert.rejects(listenLocal(createServer(),path))
  assert.equal(await readFile(path,'utf8'),'safe')
})
