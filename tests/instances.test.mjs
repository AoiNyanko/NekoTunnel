import test from 'node:test'
import {createInterface} from 'node:readline'
import {createServer} from 'node:net'
import {once} from 'node:events'
import assert from 'node:assert/strict'
import {mkdtemp,readFile,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {directory,invitation,parseInvite,favorite,groupProjects} from '../bridge/instances.mjs'
import * as sdk from '../sdk.mjs'

const key=n=>Buffer.alloc(32,n).toString('base64')
const device={name:'工作机',peer:'102345678',server:'[::1]',key:key(1),hostKey:key(2),api:'https://example.net',wss:'wss://example.net'}
test('pair links contain only public metadata and pin the device key',()=>{
  const value=invitation({...device,password:'sensitive',otp:'123456',lend:['mcp__secrets']})
  const data=parseInvite(value)
  assert.ok(value.startsWith('nekotunnel://pair?v=1#'))
  assert.deepEqual(data,{...device,server:'[::1]:21116',relay:'[::1]:21117',relay_mode:'auto'})
  assert.deepEqual(JSON.parse(Buffer.from(value.split('#')[1],'base64url')),{...device,server:'[::1]:21116',relay:''})
  assert.equal(favorite(data).id,favorite({...device,name:'Debian',route:'relay'}).id)
  for(const invalid of [{hostKey:''},{key:'a'},{server:'localhost:70000'},{api:'https://a:b@host'},{wss:'ws://localhost'}]){
    assert.throws(()=>invitation({...device,...invalid}))
  }
  for(const invalid of ['nekotunnel://pair?v=2#x',value+'?',value+'#x','',null])assert.throws(()=>parseInvite(invalid))
})
test('pairing and SDK preserve legacy pins, auto assignment, fixed nodes and independent HBBR settings',()=>{
  const legacy={...device,server:'id.example:21116',relay:'id.example:21117'}
  const original=sdk.invitation(legacy)
  assert.ok(original.startsWith('nekotunnel://pair?v=1#'))
  assert.deepEqual(parseInvite(original),legacy)
  const fixed={...legacy,relay_mode:'fixed'}
  assert.ok(invitation(fixed).startsWith('nekotunnel://pair?v=2#'))
  assert.deepEqual(sdk.parseInvite(invitation(fixed)),fixed)
  // HTTPS API alone does not opt in to WSS signaling or a WS relay.
  assert.deepEqual(sdk.serverConfig(legacy),{host:legacy.server,key:legacy.key,relay:legacy.relay,wss:legacy.wss,api:legacy.api})
  const policy={...legacy,relay_mode:'auto',protocol:'wss',ip_family:'ipv6',relay_protocol:'tcp',relay_rules:[
    {relay:'relay.example:21117',protocol:'wss'},
    {relay:'[::1]:24117',protocol:'ws',url:'ws://proxy.example:3000/hbbr'},
    {relay:'other.example:21117',protocol:'tcp'}]}
  const encoded=invitation({...policy,relay:'stale.example',password:'hidden'})
  assert.ok(encoded.startsWith('nekotunnel://pair?v=2#'))
  assert.deepEqual(sdk.parseInvite(encoded),policy)
  const wire=JSON.parse(Buffer.from(encoded.split('#')[1],'base64url'))
  assert.equal(wire.relay,'')
  assert.throws(()=>parseInvite(encoded.replace('v=2','v=1')))
  assert.equal(favorite(legacy).id,favorite(policy).id)
})
test('invalid or ambiguous node overrides never reach the runtime or leak in invites',()=>{
  const rule={relay:'relay.example',protocol:'wss'}
  const bad=[
    {relay_mode:'fixed'},{relay_mode:'always'},{relay_protocol:'https'},{relay_rules:'ws'},
    {relay_rules:[rule,{...rule,relay:'RELAY.EXAMPLE:21117'}]},
    {relay_rules:Array.from({length:65},(_,i)=>({...rule,relay:'hbbr'+i}))},
    ...[{protocol:'auto'},{url:'ws://wrong'},{url:'wss://u:p@host/path'},{url:'wss:///proxy'},
      {url:'wss://proxy:0'},{url:'wss://proxy?token'},{url:'wss://proxy#token'},
      {url:'wss://proxy/'+'中'.repeat(170)},{secret:'private'},{relay:'ws://relay.example'},
      {protocol:'tcp',url:'wss://proxy'},{relay:'relay:65534',protocol:'ws'}].map(change=>({relay_rules:[{...rule,...change}]}))
  ]
  for(const patch of bad){
    const raw={...device,...patch}
    assert.throws(()=>favorite(raw))
    assert.throws(()=>invitation(raw))
    assert.throws(()=>parseInvite('nekotunnel://pair?v=2#'+Buffer.from(JSON.stringify(raw)).toString('base64url')))
  }
})
test('favorites restore relay policy on reconnect, suggestions do not pin discovered nodes',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'nt-relay-'))
  const profile={...device,server:'local.example',relay:'local.example:21117',relay_protocol:'ws',relay_mode:'fixed'}
  const opened=[]
  const options={dir,client:join(dir,'client'),connect:async p=>{
    opened.push(p)
    return {hostKey:p.hostKey,handle:opened.length,path:'ws',relay_server:'relay.example:21117'}
  },createWeb:async()=>({close(){}}),run:()=>({alive:true})}
  let d=await directory(options)
  t.after(async()=>{await d.close();await rm(dir,{recursive:true,force:true})})
  const relay_rules=[{relay:'relay.example:21117',protocol:'ws'}]
  const {id}=await d.perform({...parseInvite(invitation(device)),action:'favorite',relay_rules},profile)
  await d.close()
  d=await directory(options)
  await d.perform({id,action:'connect'},profile)
  assert.deepEqual(opened[0].relay_rules,relay_rules)
  assert.equal(opened[0].relay_protocol,undefined)
  assert.equal(opened[0].relay_mode,'auto')
  assert.equal(d.status().remotes[0].relay_server,'relay.example:21117')
  assert.equal(d.status().remotes[0].path,'ws')
  await d.perform({id,action:'close'})
  assert.deepEqual(d.status().recentRelays,[{server:'[::1]:21116',key:device.key,relay:'relay.example:21117'}])
  assert.equal(d.status().favorites[0].relay,'[::1]:21117')
  assert.deepEqual(d.status().favorites[0].relay_rules,relay_rules)
})
test('project grouping keeps workspace membership and archived sessions but skips children',()=>{
  const projects=groupProjects({projects:[{id:'w',name:'Project',sessionIds:['1']}],archived:['2']},
    [{sessionId:'1',cwd:'/a',projections:{values:{title:'Title'}}},{sessionId:'2'},{sessionId:'3',parentSessionId:'1'},
      {sessionId:'4',cwd:'D:\\work\\local'}])
  assert.equal(projects.length,3)
  assert.equal(projects[0].sessions[0].title,'Title')
  assert.ok(projects[1].sessions[0].archived)
  assert.equal(projects[2].name,'local')
  assert.deepEqual(projects.flatMap(p=>p.sessions.map(s=>s.id)),['1','2','4'])
})
test('two connections route independently, never persist passwords and reject key changes before dial',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'nt-directory-'))
  const opened=[],closed=[]
  let count=0
  const d=await directory({dir,client:join(dir,'client'),connect:async p=>{
    opened.push(p)
    return {hostKey:p.hostKey||device.hostKey,handle:++count,path:'relay',ipFamily:'ipv6'}
  },createWeb:async()=>{
    const handle=count
    return {origin:'http://nt-'+handle+'.localhost',launch:p=>({handle,sessionId:p.sessionId}),close(){},
      request:async path=>path==='/__neko/workspaces'?{}:{result:{ok:true,value:{items:[{sessionId:'same-id',cwd:'/device-'+handle}]}}}}
  },run:p=>{if(p.action==='close')closed.push(p.handle);return {alive:true}}})
  t.after(async()=>{await d.close();await rm(dir,{recursive:true,force:true})})
  const saved=await d.perform({...device,action:'favorite',hostKey:''})
  const a=await d.perform({id:saved.id,action:'connect',password:'session-only',otp:'034291'})
  const b=await d.perform({...device,action:'connect',peer:'102345679'})
  assert.equal(d.status().remotes.length,2)
  const generation=d.status().remotes.find(r=>r.id===a.id).generation
  const scope={action:'scope',id:a.id,generation,sessionId:'same-id'}
  await assert.rejects(d.perform({...scope,id:b.id}),{code:'offline'})
  await assert.rejects(d.perform({...scope,generation:undefined}),{code:'offline'})
  assert.ok((await d.perform(scope)).ok)
  assert.equal(d.status().favorites[0].hostKey,device.hostKey)
  assert.doesNotMatch(await readFile(join(dir,'favorites.json'),'utf8'),/session-only|034291|password|otp/)
  await assert.rejects(d.perform({action:'launch'}))
  assert.equal((await d.perform({action:'projects',id:a.id})).projects[0].path,'/device-1')
  assert.equal((await d.perform({action:'launch',id:b.id,sessionId:'same-id'})).handle,2)
  await d.perform({action:'close',id:a.id})
  await assert.rejects(d.perform(scope),{code:'offline'})
  assert.deepEqual(closed,[1])
  assert.equal(d.status().remote.id,b.id)
  await assert.rejects(d.perform({...device,action:'connect',hostKey:key(3)}),{code:'host_key_mismatch'})
  assert.equal(opened.length,2)
})

test('Harness lends through a token-bound stream and stops without closing chat',{timeout:8000},async t=>{
  const dir=await mkdtemp(join(tmpdir(),'nt-provider-'))
  const token=Buffer.alloc(32,42)
  const server=createServer()
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  const tool={id:'mcp__clock',name:'Clock',inputSchema:{type:'object'}}
  let count=0,closed=false
  const d=await directory({dir,client:join(dir,'client'),
    lending:{tools:()=>[tool],execute:async()=>++count},
    connect:async()=>({hostKey:device.hostKey,handle:1,port:server.address().port,token:token.toString('hex')}),
    createWeb:async()=>({close(){closed=true}}),run:()=>({alive:true})})
  t.after(async()=>{await d.close();server.close();await rm(dir,{recursive:true,force:true})})
  const connection=once(server,'connection')
  const {id}=await d.perform({...device,action:'connect',lend:[tool.id]})
  const [socket]=await connection
  t.after(()=>socket.destroy())
  const lines=createInterface({input:socket})[Symbol.asyncIterator]()
  const line=async()=>(await lines.next()).value
  assert.equal(await line(),token.toString()+'\0NTL1')
  assert.equal(JSON.parse(await line()).type,'offer')
  await d.perform({action:'scope',id,generation:d.status().remote.generation,sessionId:'chat'})
  assert.deepEqual(JSON.parse(await line()),{type:'scope',sessions:['chat']})
  const send=frame=>socket.write(JSON.stringify(frame)+'\n')
  send({type:'status',offers:[{id:tool.id,state:'ready'}]})
  const call={type:'call',id:'test',tool:tool.id,sessionId:'chat',args:{}}
  send(call)
  send(call)
  assert.deepEqual(JSON.parse(await line()),{type:'result',id:call.id,value:1})
  await d.perform({...device,action:'favorite',lend:[]})
  assert.equal(JSON.parse(await line()).type,'stop')
  assert.equal(count,1)
  assert.equal(closed,false)
})
