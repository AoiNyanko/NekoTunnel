// Real CLI and SDK against the loopback-only fixture from tests/loopback.rs.
// The second factor uses the public SHA-1 test secret from RFC 6238.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {createHmac,randomBytes} from 'node:crypto'
import {mkdtemp,readFile,rm,writeFile} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {setTimeout as wait} from 'node:timers/promises'
import {connect,runtimePath,serve} from '../sdk.mjs'

const [addr,key,mode]=process.argv.slice(2)
assert.match(addr,/^127\.0\.0\.1:\d+$/)
assert.ok(['both','password','approve'].includes(mode))
const dir=await mkdtemp(join(tmpdir(),'nt-policy-'))
const config=join(dir,'controller.json'),host=join(dir,'host.json')
const password=randomBytes(32).toString('base64')
const init=['init','--server',addr,'--relay',addr,'--key',key]
const cli=(file,...args)=>execFileSync(runtimePath(),['-c',file,...args],{
  encoding:'utf8',input:password+'\n',timeout:12000,windowsHide:true,stdio:'pipe'})
const owner=(...args)=>JSON.parse(cli(host,...args))
const auth=()=>owner('auth','status')
function otp(){
  const step=Buffer.alloc(8)
  step.writeBigUInt64BE(BigInt(Math.floor(Date.now()/30000)))
  const mac=createHmac('sha1','12345678901234567890').update(step).digest()
  return ((mac.readUInt32BE(mac.at(-1)&15)&0x7fffffff)%1000000).toString().padStart(6,'0')
}
let server
try{
  const client=JSON.parse(cli(config,...init))
  const {id:peer}=owner(...init,'--host')
  cli(host,'service','echo','builtin:echo')
  cli(host,'grant','*','echo')
  cli(host,'allowlist','add',client.id,'--key',client.public)
  cli(host,'allowlist','enable')
  cli(host,'auth','mode',mode)
  const profile=JSON.parse(await readFile(host,'utf8'))
  profile.totp='GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ'
  await writeFile(host,JSON.stringify(profile))
  server=await serve({config:host})
  assert.equal(auth().auth_mode,mode)
  const dial=(pass,code,path=config)=>connect({config:path,peer,password:pass,route:'tcp',otp:code})
  const refused=async promise=>{
    const result=await promise.then(async link=>{await link.close();return 'accepted'},err=>err.message)
    assert.match(result,/refused/)
    assert.equal(auth().pending.length,0)
  }
  const unknown=join(dir,'other.json')
  cli(unknown,...init)
  await refused(dial('',otp(),unknown))
  await refused(dial(''))
  await refused(dial(password))
  if(mode==='approve'){
    assert.ok(!auth().temp_password)
    await refused(dial(password,otp()))
  }else{
    const initial=auth().temp_password
    assert.equal(initial.length,8)
    const fresh=owner('auth','refresh').temp_password
    assert.ok(initial!==fresh)
    await refused(dial(initial,otp()))
    const session=await dial(fresh,otp())
    assert.equal(auth().sessions.length,1)
    await session.close()
    for(let i=0;i<80&&auth().sessions.length;i++)await wait(80)
    assert.equal(auth().sessions.length,0)
    assert.ok(auth().temp_password!==fresh)
    await (await dial(password,otp())).close()
  }
  if(mode==='password'){
    await refused(dial('',otp()))
  }else{
    const pending=dial('',otp()).then(link=>({link}),err=>({error:err.message}))
    const start=Date.now()
    let entry
    for(let i=0;i<75&&!entry;i++){
      entry=auth().pending[0]
      if(!entry)await wait(80)
    }
    assert.ok(entry&&entry.key===client.public&&entry.client_id===client.id)
    if(mode==='both'){
      const result=await pending
      assert.match(result.error,/refused/)
      assert.ok(Date.now()-start>=59000)
      assert.equal(auth().pending.length,0)
      assert.throws(()=>cli(host,'requests','approve',String(entry.id)),/request not found/)
      console.log('PASS full approval deadline and stale decision refused')
    }else{
      // Cross at least one Host keepalive. An empty frame must not start a
      // second request, change its ID, or be treated as a login decision.
      await wait(11500)
      assert.deepEqual(auth().pending.map(x=>x.id),[entry.id])
      assert.ok(owner('requests','approve',String(entry.id)).ok)
      const {link}=await pending
      assert.ok(link)
      try{
        const echo=await link.open('echo')
        echo.destroy()
      }finally{await link.close()}
    }
  }
  console.log('PASS',mode,'policy, OTP, pinned allowlist and session cleanup')
}finally{
  await server?.close()
  await rm(dir,{recursive:true,force:true,maxRetries:3})
}
