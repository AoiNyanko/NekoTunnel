// Fixtures for two machines. Use dedicated, empty IPC and file directories.
import {managed} from '../bridge/managed.mjs'
import {connect} from '../sdk.mjs'
import {download,upload,registerFiles} from '../files.mjs'
import {registerEvents,subscribe} from '../events.mjs'
import {join} from 'node:path'
import {randomUUID} from 'node:crypto'
import {mkdtemp,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import assert from 'node:assert/strict'

const [mode,arg,peer]=process.argv.slice(2)
if(mode==='host'){
  const feed=await registerEvents({ipc:join(arg,'events.sock')})
  const files=await registerFiles({ipc:join(arg,'files.sock'),root:join(arg,'share'),allowUpload:true})
  let n=0
  const timer=setInterval(()=>feed.publish(++n),100)
  console.log('READY test services')
  for(const sig of ['SIGINT','SIGTERM'])process.once(sig,async()=>{
    clearInterval(timer)
    await Promise.all([feed.close(),files.close()])
  })
}else if(mode==='client'){
  const dir=await mkdtemp(join(tmpdir(),'neko-resume-'))
  let active,link
  try{
    const routes=['direct','relay']
    link=await managed({config:arg,peer,password:process.env.NEKO_PASSWORD,onStatus:console.error},
      async opts=>active=await connect({...opts,route:routes.shift()??'relay'}))
    let reopened=false
    const tracked={get generation(){return link.generation},waitForReconnect:link.waitForReconnect,
      async open(name){
        const stream=await link.open(name)
        if(link.generation===2)reopened=true
        return stream
      }}
    const stream=subscribe(tracked,{service:'test.events',signal:AbortSignal.timeout(60000)})
    const initial=(await stream.next()).value
    console.log('subscribed')
    const path=join(dir,'artifact')
    let stop
    const result=await download(link,{path,name:'blob',resumeAttempts:2,onProgress({transferred}){
      if(!stop&&transferred>=3*1048576)stop=active.close()
    }})
    await stop
    assert.equal(link.generation,2)
    assert.ok(result.reused>=3*1048576)
    const next=(await stream.next()).value
    assert.equal(next.value,initial.value+1)
    assert.equal(next.cursor.epoch,initial.cursor.epoch)
    // Ensure consumption advances beyond the previous connection's buffer.
    let last=next
    while(!reopened){
      const update=(await stream.next()).value
      assert.equal(update.value,last.value+1)
      assert.equal(update.cursor.epoch,initial.cursor.epoch)
      last=update
    }
    console.log('resumed event subscription on generation',link.generation)
    await stream.return()
    const up=await upload(link,{path,name:'check-'+randomUUID(),resumeAttempts:1})
    assert.equal(up.sha256,result.sha256)
    console.log('PASS sequential events, downloaded and uploaded',result.size,'reused',result.reused)
  }finally{
    await link?.close()
    await rm(dir,{recursive:true,force:true})
  }
}else throw Error('host DIR | client CONFIG PEER')
