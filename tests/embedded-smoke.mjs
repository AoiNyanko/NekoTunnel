import {createRequire} from 'node:module'
import {randomBytes} from 'node:crypto'
import {mkdtemp,rm,readFile} from 'node:fs/promises'
import {join,resolve} from 'node:path'
import {tmpdir} from 'node:os'
import {pathToFileURL} from 'node:url'
import assert from 'node:assert/strict'

const root=resolve(process.argv[2])
const api=await import(pathToFileURL(join(root,'bridge/embedded.mjs')))
const {invitation,parseInvite}=await import(pathToFileURL(join(root,'bridge/network.mjs')))
const plugin=await import(pathToFileURL(join(root,'bridge/plugin.mjs')))
const lib=createRequire(import.meta.url)(join(root,'bin/nekotunnel.node'))
const dir=await mkdtemp(join(tmpdir(),'nt-'))
const config=join(dir,'host.json')
const run=p=>JSON.parse(lib.hostCommand(JSON.stringify(p)))
const server=process.argv[3]?await readFile(process.argv[3],'utf8'):JSON.stringify({
  host:'127.0.0.1:21116',relay:'127.0.0.1:21117',key:randomBytes(32).toString('base64')
})
try {
  process.env.DSH_HOME=dir
  delete process.env.NEKO_CONFIG
  await plugin.apply({})
  const first=await api.provisionHost(config,server)
  assert.equal((await api.provisionHost(config,server)).id,first.id)
  assert.equal(run({action:'capabilities'}).relay_rules,true)
  const relay_rules=[{relay:'node.example:21117',protocol:'wss',url:'wss://edge.example/relay'}]
  const profile=await api.provisionHost(join(dir,'relay.json'),{
    host:'id.example',key:randomBytes(32).toString('base64'),relay_protocol:'tcp',relay_rules})
  assert.equal(profile.relay_mode,'auto')
  assert.equal(profile.relay_protocol,'tcp')
  assert.deepEqual(profile.relay_rules,relay_rules)
  const text=invitation({...profile,peer:profile.id})
  assert.ok(text.startsWith('nekotunnel://pair?v=2#'))
  assert.deepEqual(parseInvite(text).relay_rules,relay_rules)
  assert.match(run({action:'qr',text}).qr,/^data:image\/svg\+xml;base64,/)
  assert.equal(typeof lib.connectHarness,'function')
  const password=randomBytes(20).toString('hex')
  const set=value=>run({action:'set_password',config,password:value})
  assert.equal(set('too-short').ok,false)
  assert.equal(set('中'.repeat(5)).ok,false)
  assert.ok(set(password).ok)
  const persisted=await readFile(config,'utf8')
  assert.ok(!persisted.includes(password))
  assert.ok(run({action:'clear_password',config}).ok)
  const cleared=JSON.parse(await readFile(config,'utf8'))
  assert.equal(cleared.id,first.id)
  assert.ok(cleared.verifier && cleared.verifier!==JSON.parse(persisted).verifier)
  const policy={action:'policy',config,ids:[],mode:'approve',enabled:true}
  assert.equal(run(policy).ok,false)
  assert.ok(run({...policy,ids:['12345678']}).ok)
  const legacy={action:'legacy',config,files:null,terminal:false,port_forward:false}
  assert.equal(run({...legacy,terminal:true}).ok,false)
  assert.ok(run({...policy,enabled:false,mode:'both'}).ok)
  assert.equal(run({...legacy,files:'.'}).ok,false)
  assert.equal(run({...legacy,files:dir,terminal:true,port_forward:true}).ok,process.platform==='linux')
  if(process.platform==='linux'){
    const enabled=JSON.parse(await readFile(config,'utf8'))
    assert.ok(enabled.legacy_files&&enabled.legacy_terminal&&enabled.legacy_port_forward)
    assert.ok(run(legacy).ok)
    const off=JSON.parse(await readFile(config,'utf8'))
    assert.ok(!off.legacy_files&&!off.legacy_terminal&&!off.legacy_port_forward)
  }
  const start=run({action:'start',config})
  assert.ok(start.ok)
  assert.equal(run({...policy,enabled:false}).ok,false)
  assert.equal(run(legacy).ok,false)
  assert.equal(run({action:'start',config}).ok,false)
  assert.ok(run({action:'stop',handle:start.handle}).ok)
  assert.equal(run({action:'ready',handle:start.handle}).ok,false)
  if(process.argv[3]){
    process.env.NEKO_CONFIG=config
    let dispose
    let count=0
    const ctx={effect(fn){dispose=fn()},connection:{authentication:{register(){count++;return ()=>count--}}}}
    for(let i=0;i<2;i++){
      await plugin.apply(ctx)
      assert.ok(api.attachedHost(config))
      assert.equal(count,1)
      await dispose()
      assert.equal(count,0)
      assert.equal(api.attachedHost(config),false)
    }
  }
  console.log('Embedded Host lifecycle passed')
}finally{await rm(dir,{recursive:true,force:true,maxRetries:4})}
