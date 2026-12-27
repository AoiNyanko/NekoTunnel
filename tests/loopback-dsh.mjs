// DSH_GO_ROOT points at a patched checkout after flutter pub get.
// Standalone mode exercises both HTTP bridges and the real dsh-Go client.
// The Rust integration can also supply a real authenticated link.
import {spawn} from 'node:child_process'
import {randomBytes,randomUUID} from 'node:crypto'
import {createInterface} from 'node:readline'
import {join,resolve} from 'node:path'
import {pathToFileURL} from 'node:url'
import {once} from 'node:events'
import {tmpdir} from 'node:os'
import {mkdtemp,readFile,writeFile,rm} from 'node:fs/promises'
import assert from 'node:assert/strict'
import {createConnection} from 'node:net'
import {registerHarness,harnessClient} from '../bridge/harness.mjs'

export async function checkBridge({link,ipc,peer,root}){
  const checkout=resolve(process.env.DSH_GO_ROOT)
  const original=pathToFileURL(join(checkout,'app/.dart_tool/package_config.json'))
  const packages=JSON.parse(await readFile(original,'utf8'))
  for(const p of packages.packages)p.rootUri=new URL(p.rootUri,original).href
  packages.packages.push({name:'neko_fixtures',rootUri:pathToFileURL(join(checkout,'packages/dsh_client/test/support')).href+'/',packageUri:''})
  const config=join(root,'test.packages.json')
  await writeFile(config,JSON.stringify(packages))
  const runner=process.env.DART??'dart'
  const args=['--packages='+pathToFileURL(config).href,'tests/bridge_probe.dart']
  const options={windowsHide:true,timeout:45000}
  const host=spawn(runner,[...args,'host'],{...options,stdio:['pipe','pipe','inherit']})
  const exit=once(host,'exit')
  let service,web
  try{
    const lines=createInterface({input:host.stdout})
    const port=await Promise.race([once(lines,'line').then(([v])=>Number(v)),exit.then(()=>{throw Error('fixture failed to start')})])
    assert.ok(port>0 && port<=65535)
    service=await registerHarness({ipc:'scoped:'+ipc,launchUrl:'http://127.0.0.1:'+port+'/?token=launch-token'})
    web=await harnessClient({session:link})
    assert.equal((await fetch(web.origin)).status,403)
    const {origin,name,secret}=web
    const env={...process.env,NEKO_BRIDGE:JSON.stringify({peer,origin,name,secret})}
    const client=spawn(runner,[...args,'client'],{...options,env,stdio:'inherit'})
    assert.equal((await once(client,'exit'))[0],0)
    host.stdin.end('check\n')
    assert.equal((await exit)[0],0)
    console.log('PASS dsh-Go + FakeDsh: binary upload, approval, reconnect, rejection and cancellation')
  }finally{
    web?.close()
    await service?.close()
    if(host.exitCode===null)host.kill()
  }
}

if(import.meta.url===pathToFileURL(process.argv[1]).href){
  const root=await mkdtemp(join(tmpdir(),'nt-dsh-'))
  const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(root,'dsh.sock')
  const context='NEKO/1 '+randomUUID()+' '+randomBytes(32).toString('base64')
  const link={async open(name){
    assert.equal(name,'harness')
    const s=createConnection(ipc)
    const ready=once(s,'data')
    s.write(context+'\n')
    const [ack]=await ready
    assert.equal(ack.toString(),'OK\n')
    return s.pause()
  }}
  try{await checkBridge({root,ipc,peer:'fixture',link})}
  finally{await rm(root,{recursive:true,force:true})}
}
