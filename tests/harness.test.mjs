import test from 'node:test'
import assert from 'node:assert/strict'
import {randomBytes,randomUUID} from 'node:crypto'
import {createConnection} from 'node:net'
import {createServer} from 'node:http'
import {once} from 'node:events'
import {mkdir,mkdtemp,rm,writeFile} from 'node:fs/promises'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import {setTimeout as wait} from 'node:timers/promises'
import {peerProvider,registerHarness,harnessClient} from '../bridge/harness.mjs'

// Exercise both HTTP proxies and real per-session IPC. Only the DSH Host and
// the authenticated tunnel's scoped preamble are simulated.
async function fixture(t){
  const dir=await mkdtemp(join(tmpdir(),'neko-peer-'))
  const endpoint=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(dir,'svc')
  const root=join(dir,'web')
  await mkdir(join(root,'assets'),{recursive:true})
  await writeFile(join(root,'index.html'),'workbench')
  await writeFile(join(root,'assets','app.js'),'app')
  await writeFile(join(dir,'private'),'outside')
  let auth,opens=0
  const created=[],calls=[]
  const host=createServer(async(req,res)=>{
    const peer=auth.authenticate(req)
    if(!peer)return res.writeHead(401).end()
    const call={peer,path:req.url,headers:req.headers}
    calls.push(call)
    if(req.url==='/api/slow'){
      call.body=''
      for await(const chunk of req)call.body+=chunk
      await wait(3800)
    }
    res.setHeader('Set-Cookie','private=local')
    res.end(String(peer.id))
  })
  host.listen(0,'127.0.0.1')
  await once(host,'listening')
  const ctx={
    webServer:{
      getOrigin:()=>'http://127.0.0.1:'+host.address().port,
      renderIndex:(html,peer)=>html+'-'+peer.id
    },
    connection:{
      authentication:{register(a){auth=a;return()=>{auth=undefined}}},
      createPeer({principal}){
        assert.equal(principal.kind,'owner')
        const ac=new AbortController()
        const peer={id:created.length+1,signal:ac.signal,dispose:()=>ac.abort()}
        created.push(peer)
        return peer
      }
    }
  }
  const origins=[]
  const provider=peerProvider(ctx,{webRoot:root,onLend:(_peer,socket)=>socket.destroy(),onPrompt:(peer,request)=>origins.push([peer.id,request.requestId])})
  const service=await registerHarness({ipc:'scoped:'+endpoint,provider})
  const clients=[]
  t.after(async()=>{
    for(const c of clients)c.close()
    await service.close()
    await provider.close()
    assert.equal(auth,undefined)
    assert.ok(created.every(p=>p.signal.aborted))
    host.closeAllConnections()
    host.close()
    await rm(dir,{recursive:true,force:true})
  })
  async function client(){
    const key=randomBytes(32).toString('base64'),id=randomUUID()
    const web=await harnessClient({session:{async open(name){
      assert.equal(name,'harness')
      opens++
      const s=createConnection(endpoint)
      const reply=once(s,'data')
      s.write('NEKO/1 '+id+' '+key+'\n')
      assert.equal(String((await reply)[0]),'OK\n')
      s.pause()
      return s
    }}})
    clients.push(web)
    const get=(path,headers={},init={})=>fetch(web.origin+path,{
      ...init,headers:{cookie:web.name+'='+web.secret,...headers},signal:AbortSignal.timeout(9000)})
    return {web,get}
  }
  return {client,created,calls,origins,opens:()=>opens,authenticate:h=>auth.authenticate({headers:h})}
}

test('tool stream replaces only its own binding and rejects stale results',{timeout:8000},async t=>{
  const {checkLending}=await import('./loan-stream.mjs')
  const root=await mkdtemp(join(tmpdir(),'nt-loan-'))
  t.after(()=>rm(root,{recursive:true,force:true}))
  const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(root,'sock')
  const context='NEKO/1 '+randomUUID()+' '+randomBytes(32).toString('base64')+'\n'
  const link={async open(){
    const s=createConnection(ipc)
    const reply=once(s,'data')
    s.write(context)
    assert.equal(String((await reply)[0]),'OK\n')
    s.pause()
    return s
  }}
  await checkLending({link,ipc,root})
})

test('prompt attribution comes from the tunnel peer',async t=>{
  const fx=await fixture(t)
  const client=await fx.client()
  const response=await client.get('/api/session/prompt',{'content-type':'application/json'},{
    method:'POST',body:JSON.stringify({payload:{args:{request:{sessionId:'s',requestId:'r'}}}})
  })
  assert.equal(response.status,200)
  assert.deepEqual(fx.origins,[[1,'r']])
})

test('each tunnel gets one Host peer, isolated static bootstrap and no upstream credentials',async t=>{
  const fx=await fixture(t)
  const a=await fx.client(),b=await fx.client()
  assert.equal((await a.get('/',{cookie:b.web.name+'='+b.web.secret})).status,403)
  assert.equal((await a.get('/',{origin:'http://example.invalid'})).status,403)
  assert.equal(fx.opens(),0)
  assert.equal(await (await a.get('/')).text(),'workbench-1')
  assert.equal(await (await b.get('/')).text(),'workbench-2')
  assert.equal(await (await a.get('/assets/app.js')).text(),'app')
  assert.equal((await a.get('/assets/..%2f..%2fprivate')).status,502)
  assert.equal((await a.get('/?token=blocked')).status,502)
  assert.equal((await a.get('/api/connect')).status,502)
  assert.equal(fx.calls.length,0)
  const response=await a.get('/api/session/list',{authorization:'invalid','x-forwarded-for':'invalid'})
  assert.equal(response.headers.has('set-cookie'),false)
  assert.equal(await response.text(),'1')
  assert.equal(await (await b.get('/api/session/list')).text(),'2')
  const [left,right]=fx.calls
  assert.equal(left.headers.authorization,undefined)
  assert.equal(left.headers['x-forwarded-for'],undefined)
  assert.notEqual(left.headers.cookie,right.headers.cookie)
  assert.ok(fx.authenticate(new Headers({cookie:left.headers.cookie}))===left.peer)
  assert.equal(fx.authenticate({cookie:'guess'}),undefined)
  assert.equal(fx.created.length,2)
})

test('retire idle pipes before HTTP keep-alive expires, without replaying requests',async t=>{
  const fx=await fixture(t)
  const {get}=await fx.client()
  assert.equal(await (await get('/api/first')).text(),'1')
  assert.equal(await (await get('/api/second')).text(),'1')
  assert.equal(fx.opens(),1)
  await wait(4200)
  assert.equal(await (await get('/api/third')).text(),'1')
  assert.equal(fx.opens(),2)
  assert.deepEqual(fx.calls.map(x=>x.path),['/api/first','/api/second','/api/third'])
})

test('the idle timeout does not cut off or repeat a slow write',async t=>{
  const fx=await fixture(t)
  const {get}=await fx.client()
  const body=randomUUID()
  assert.equal(await (await get('/api/slow',{},{method:'POST',body})).text(),'1')
  assert.equal(fx.opens(),1)
  assert.deepEqual(fx.calls.map(x=>x.body),[body])
})
