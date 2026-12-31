// Started by tests/loopback.rs with a disposable loopback rendezvous address.
import {execFileSync,spawn} from 'node:child_process'
import {randomBytes,randomUUID} from 'node:crypto'
import {mkdtemp,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {once} from 'node:events'
import assert from 'node:assert/strict'
import {connect,serve,runtimePath,requests} from '../sdk.mjs'
import {registerStdio} from '../bridge/stdio.mjs'
import {managed} from '../bridge/managed.mjs'
import {setTimeout as sleep} from 'node:timers/promises'

const [addr,key]=process.argv.slice(2)
assert.match(addr,/^127\.0\.0\.1:\d+$/)
const root=await mkdtemp(join(tmpdir(),'nt-lab-'))
const host=join(root,'host.json'),config=join(root,'client.json')
const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(root,'dsh.sock')
const password=randomBytes(24).toString('hex')
const stdioIpc=ipc+'-stdio'
function cli(file,...args){
  return execFileSync(runtimePath(),['-c',file,...args],{encoding:'utf8',windowsHide:true,
    timeout:15000,input:password+'\n'})
}
const init=['init','--server',addr,'--relay',addr,'--key',key]
let server,link,attached,stdio
async function checkStdio(payload){
  const child=spawn(process.execPath,['bridge/stdio.mjs','attach',attached,'sample.stdio'],
    {windowsHide:true,timeout:10000,stdio:['pipe','pipe','inherit']})
  const chunks=[]
  child.stdout.on('data',b=>chunks.push(b))
  if(payload.length===262157)child.stdin.write(payload)
  else child.stdin.end(payload)
  const [code]=await once(child,'close')
  assert.equal(code,0,`exit ${code}, received ${Buffer.concat(chunks).length}`)
  assert.deepEqual(Buffer.concat(chunks),payload)
}
async function ping(){
  const s=await link.open('echo')
  s.on('error',()=>s.destroy())
  const data=once(s,'data')
  s.resume()
  s.write('ping')
  assert.equal((await data)[0].toString(),'ping')
  return s
}
try{
  const {public:pub}=JSON.parse(cli(config,...init))
  const {id:peer}=JSON.parse(cli(host,...init,'--host'))
  for(const mode of ['approve','password','both']){
    assert.equal(JSON.parse(cli(host,'auth','mode',mode)).auth_mode,mode)
  }
  assert.throws(()=>cli(host,'service','nekotunnel.admin','builtin:echo'),/reserved/)
  cli(host,'service','echo','builtin:echo')
  cli(host,'service','harness','scoped:'+ipc)
  cli(host,'service','sample.stdio',stdioIpc)
  cli(host,'grant',pub,'echo','harness','sample.stdio')
  server=await serve({config:host,onStatus:console.error})
  cli(config,'check',peer,'--route','tcp')
  console.log('PASS TCP punch, signed login and 8 simultaneous streams')
  if(process.env.NEKO_BENCH==='1'){
    for(const window of [128,512,2048]){
      for(const load of ['raw','one','eight','mixed']){
        const record=JSON.parse(cli(config,'bench',peer,'--route','tcp','--seconds','2',
          '--load',load,'--window-kib',String(window)))
        assert.equal(record.path,'lan')
        assert.ok(record.bytes_checked>0)
        console.log(JSON.stringify(record))
      }
    }
  }
  const options={config,peer,route:'tcp',password,onStatus:console.error}
  link=await managed(options,async opts=>{
    const conn=await connect(opts)
    attached=conn.ipc
    return conn
  })
  const useIPC=process.env.NEKO_CHECK_IPC==='1'||!!process.env.DSH_GO_ROOT
  const first=useIPC?await ping():null
  if(useIPC){
    stdio=await registerStdio({ipc:stdioIpc,executable:process.execPath,args:['-e',`
      if(process.env.NEKO_RUNTIME)process.exit(1)
      let n=0
      process.stdin.on('data',data=>{
        n+=data.length
        const last=n===262157
        process.stdout.write(data,()=>{if(last)process.exit(0)})
      })
      process.stdin.on('end',()=>process.stdout.end())
    `]})
    await Promise.all([checkStdio(randomBytes(262157)),checkStdio(randomBytes(131073))])
    console.log('PASS concurrent stdio round trips')
  }
  if (!useIPC) cli(config,'check',peer,'--route','tcp')
  if(useIPC){
    const {checkLending}=await import('./loan-stream.mjs')
    await checkLending({link,ipc,root})
    console.log('PASS MUX tool stream, replacement, revocation and stop')
  }
  if(process.env.DSH_GO_ROOT){
    const {checkBridge}=await import('./loopback-dsh.mjs')
    await checkBridge({link,ipc,peer,root})
  }
  // The local owner may opt one authenticated session into bounded approval.
  // Neither a wildcard application grant nor a second session inherits that right.
  const secondConfig=join(root,'requester.json')
  const requester=JSON.parse(cli(secondConfig,...init))
  cli(host,'grant',requester.public,'echo')
  // Reload closes the original session. Wait for managed() to reconnect.
  for(let i=0;i<100&&link.generation<2;i++)await sleep(100)
  assert.equal(link.generation,2)
  const auth=()=>JSON.parse(cli(host,'auth','status'))
  const delegate=auth().sessions.find(s=>s.key===pub)
  assert.ok(delegate)
  assert.equal(delegate.delegated,false)
  await assert.rejects(requests(link),/refused/)
  cli(host,'requests','delegate',delegate.session)
  assert.deepEqual((await requests(link)).pending,[])
  await assert.rejects(requests(link,'refresh_password'),/invalid/)
  async function manual(decision){
    const ac=new AbortController()
    const dial=connect({config:secondConfig,peer,password:'',route:'tcp',signal:ac.signal})
    const result=dial.then(session=>({session}),error=>({error}))
    try{
      let pending
      for(let i=0;i<80&&!pending;i++){
        pending=(await requests(link)).pending.find(r=>r.key===requester.public)
        if(!pending)await sleep(60)
      }
      assert.ok(pending)
      assert.equal(pending.client_id,requester.id)
      assert.deepEqual(pending.services,['echo'])
      if(decision==='cancel'){
        ac.abort()
        assert.equal((await result).error.name,'AbortError')
        for(let i=0;i<50&&(await requests(link)).pending.length;i++)await sleep(50)
        assert.deepEqual((await requests(link)).pending,[])
        return
      }
      const outcomes=await Promise.allSettled([requests(link,decision,pending.id),requests(link,decision,pending.id)])
      assert.equal(outcomes.filter(x=>x.status==='fulfilled').length,1)
      const {session,error}=await result
      if(decision==='deny'){assert.match(error.message,/refused/);return}
      assert.ok(session)
      try{
        const echo=await session.open('echo')
        echo.destroy()
        await assert.rejects(requests(session),/refused/)
      }finally{await session.close()}
    }finally{ac.abort()}
  }
  await manual('approve')
  await manual('deny')
  await manual('cancel')
  const openBeforeRevoke=await link.open('nekotunnel.admin')
  cli(host,'requests','revoke',delegate.session)
  openBeforeRevoke.write('{"cmd":"list"}\n')
  let reply=''
  openBeforeRevoke.setTimeout(5000,()=>openBeforeRevoke.destroy(Error('revocation response timed out')))
  // Named pipes do not have a TCP-style write half-close. Admin frames end at LF.
  for await(const chunk of openBeforeRevoke){
    reply+=chunk
    if(reply.includes('\n'))break
  }
  openBeforeRevoke.destroy()
  assert.equal(JSON.parse(reply).ok,false)
  await assert.rejects(requests(link),/refused/)
  console.log('PASS manual grant, denial, cancellation, concurrent decisions and revocation on open streams')
  const extra=await managed({...options,config:secondConfig})
  try{
    const online=auth().sessions.find(s=>s.key===requester.public)
    assert.ok(online)
    cli(host,'requests','disconnect',online.session)
    await Promise.race([extra.done,sleep(3500,undefined,{ref:false}).then(()=>{throw Error('forced disconnect did not close')})])
    assert.equal(extra.generation,1)
    assert.ok(auth().sessions.some(s=>s.session===delegate.session))
    assert.ok(!auth().sessions.some(s=>s.key===requester.public))
    const stream=await ping()
    stream.destroy()
    console.log('PASS owner disconnect closes one session without automatic reconnect')
  }finally{await extra.close()}
  cli(host,'grant',pub,'echo')
  for(let i=0;i<100 && link.generation<3;i++)await sleep(100)
  assert.equal(link.generation,3)
  if(first)assert.equal(first.destroyed,true)
  const second=useIPC?await ping():null
  if(useIPC)await assert.rejects(link.open('harness'))
  cli(host,'revoke',pub)
  await link.done
  if(second)assert.equal(second.destroyed,true)
  await assert.rejects(link.open('echo'))
  console.log('PASS LAN, policy reload, reconnect and revocation')
}finally{
  await link?.close()
  await stdio?.close()
  await server?.close()
  await rm(root,{recursive:true,force:true})
}
