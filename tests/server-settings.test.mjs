// Synthetic, local-only profiles. No registration or login.
import test from 'node:test'
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {mkdtempSync, readFileSync, rmSync, symlinkSync, unlinkSync, writeFileSync} from 'node:fs'
import {fileURLToPath} from 'node:url'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {randomBytes} from 'node:crypto'
import profileModule from '../bridge/profile.cjs'
import {configureServer,serverConfig} from '../sdk.mjs'
const key=Buffer.alloc(32,5).toString('base64')
const publicFields={host:'[2001:db8::5]:24116',relay:'[2001:db8::5]:24117',api:'https://api.example.org',key}
const qr='config='+Buffer.from(JSON.stringify(publicFields)).toString('base64').replaceAll('/','_').replaceAll('+','-').split('').reverse().join('')
test('RustDesk JSON, QR, and clipboard settings recover the same public fields',()=>{
  for(const raw of [qr,qr.slice(7),JSON.stringify({...publicFields,relay:''})]){
    assert.deepEqual(profileModule.decodeServer(raw),{server:publicFields.host,relay:publicFields.relay,api:publicFields.api,key})
  }
  assert.throws(()=>profileModule.decodeServer(JSON.stringify({...publicFields,key:''})))
  assert.throws(()=>profileModule.decodeServer(JSON.stringify({...publicFields,host:'bad:90000'})))
})
test('local CLI import preserves identity and policy, deny overrides wildcard',{skip:!process.env.NEKO_RUNTIME},async t=>{
  const bin=process.env.NEKO_RUNTIME
  const dir=mkdtempSync(join(tmpdir(),'nt-settings-'))
  t.after(()=>rmSync(dir,{recursive:true,force:true}))
  const file=join(dir,'host.json')
  const cli=(args,input='')=>execFileSync(bin,['-c',file,...args],{encoding:'utf8',stdio:'pipe',input,env:{...process.env,NEKO_PASSWORD:randomBytes(32).toString('hex')}}).trim()
  cli(['init','--server','localhost:21116','--relay','localhost:21117','--key',key,'--host'])
  const id=cli(['info'])
  cli(['service','echo','builtin:echo'])
  cli(['grant','*','echo'])
  cli(['revoke',key])
  assert.equal(JSON.parse(cli(['allowlist','status'])).enabled,false)
  assert.throws(()=>cli(['allowlist','enable']))
  cli(['allowlist','add','123456789','--key',key])
  cli(['allowlist','enable'])
  assert.throws(()=>cli(['allowlist','remove','123456789']))
  cli(['allowlist','disable'])
  cli(['passwd'])
  cli(['import-server'],qr)
  assert.equal(cli(['export-server','--qr']),qr)
  const config={...publicFields,relay_mode:'auto',relay_protocol:'tcp',relay_rules:[
    {relay:'one.example:21117',protocol:'ws'},
    {relay:'two.example:21117',protocol:'wss',url:'wss://proxy.example/relay'}]}
  const applied=await configureServer({bin,config:file},config)
  const exported=()=>serverConfig(JSON.parse(Buffer.from(cli(['export-server']).split('').reverse().join(''),'base64url')))
  assert.deepEqual(exported(),applied)
  await assert.rejects(configureServer({bin,config:file},{...config,relay_protocol:'invalid'}))
  assert.deepEqual(exported(),applied)
  cli(['import-server'],qr)
  assert.equal(cli(['export-server','--qr']),qr)
  assert.equal(cli(['info']),id)
  const before=readFileSync(file)
  assert.deepEqual(JSON.parse(before).grants[key],[])
  assert.throws(()=>cli(['import-server'],'invalid'))
  assert.deepEqual(readFileSync(file),before)
  const shared=join(dir,'server.txt')
  writeFileSync(shared,qr)
  const imported=join(dir,'imported.json')
  execFileSync(bin,['-c',imported,'init','--server-config',shared])
  assert.equal(execFileSync(bin,['-c',imported,'export-server','--qr'],{encoding:'utf8'}).trim(),qr)
  const p=profileModule.profile({config:join(dir,'client.json'),bin})
  p.initialize(profileModule.decodeServer(qr))
  assert.equal(p.exportServer(),qr.slice(7))
})

test('provision through a directory link and retain both identities on a second run',
  {skip:!process.env.NEKO_RUNTIME},t=>{
  const dir=mkdtempSync(join(tmpdir(),'nt-link-'))
  const alias=join(dir,'link')
  let linked=false
  t.after(()=>{
    if(linked)unlinkSync(alias)
    rmSync(dir,{recursive:true,force:true})
  })
  symlinkSync(fileURLToPath(new URL('..',import.meta.url)),alias,process.platform==='win32'?'junction':'dir')
  linked=true
  const state=join(dir,'state'),server=join(dir,'server.txt')
  writeFileSync(server,qr)
  const run=()=>JSON.parse(execFileSync(process.execPath,[join(alias,'bridge','desktop.mjs'),state,server],
    {encoding:'utf8',windowsHide:true}))
  const info=run()
  const identities=()=>[info.client,info.host].map(path=>readFileSync(path))
  const before=identities()
  const [client,host]=before.map(bytes=>JSON.parse(bytes))
  assert.notEqual(client.id,host.id)
  assert.equal(info.id,host.id)
  assert.deepEqual(host.grants['*'],['harness'])
  assert.deepEqual(run(),info)
  assert.ok(before.every((bytes,i)=>bytes.equals(identities()[i])))
})
