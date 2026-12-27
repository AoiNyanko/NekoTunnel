import test from 'node:test'
import assert from 'node:assert/strict'
import {randomBytes,randomUUID} from 'node:crypto'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import {mkdir,mkdtemp,rm,readFile,writeFile,stat,readdir} from 'node:fs/promises'
import {writeFileSync} from 'node:fs'
import {createConnection} from 'node:net'
import {once} from 'node:events'
import {registerFiles,download,upload} from '../files.mjs'
import {managed} from '../bridge/managed.mjs'

const block=1024*1024

// The actual files.v2 service and client run over local IPC. The dial
// function lets the test drop each connection at a known block boundary.
async function lab(t,{change=false}={}){
  const dir=await mkdtemp(join(tmpdir(),'nt-retry-'))
  const root=join(dir,'share')
  await mkdir(root)
  const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(dir,'test.sock')
  const host=await registerFiles({ipc,root,allowUpload:true})
  const path=join(root,'output')
  const bytes=randomBytes(5*block+319)
  const source=join(root,'source')
  await writeFile(source,bytes)
  let cut,opens=0
  const session=await managed({},async()=>{
    const {promise:done,resolve:close}=Promise.withResolvers()
    return {done,close,async open(name){
      assert.equal(name,'files.v2')
      ++opens
      const s=createConnection(ipc)
      await once(s,'connect')
      cut=()=>{
        s.destroy()
        if(change)writeFileSync(source,Buffer.from('replacement'))
        close()
      }
      return s
    }}
  })
  t.after(async()=>{
    await session.close()
    await host.close()
    await rm(dir,{recursive:true,force:true,maxRetries:3})
  })
  return {root,path,source,bytes,session,cut:()=>cut(),opens:()=>opens}
}

test('two disconnections reuse verified chunks only, then publish exactly once',{timeout:15000},async t=>{
  const x=await lab(t)
  const result=await download(x.session,{name:'source',path:x.path,resumeAttempts:2,
    onProgress({transferred}){
      if(x.session.generation<=2 && transferred===2*block)x.cut()
    }})
  assert.equal(x.opens(),3)
  assert.equal(result.reused,4*block)
  assert.equal(result.transferred,block+319)
  assert.deepEqual(await readFile(x.path),x.bytes)
  assert.deepEqual((await readdir(x.root)).sort(),['output','source'])
})

test('a replacement source is not silently downloaded after reconnect',{timeout:10000},async t=>{
  const x=await lab(t,{change:true})
  await assert.rejects(download(x.session,{name:'source',path:x.path,resumeAttempts:2,
    onProgress(){x.cut()}}),/source changed/)
  assert.equal(x.opens(),2)
  await assert.rejects(stat(x.path),{code:'ENOENT'})
})

test('upload reconnects without overwriting a completed destination',{timeout:10000},async t=>{
  const x=await lab(t)
  await upload(x.session,{name:'output',path:x.source,resumeAttempts:1,
    onProgress({transferred}){if(x.opens()===1 && transferred===2*block)x.cut()}})
  assert.equal(x.opens(),2)
  assert.deepEqual(await readFile(x.path),x.bytes)
  await writeFile(x.path,'competing file')
  await assert.rejects(upload(x.session,{name:'output',path:x.source,resumeAttempts:2}),/refused/)
  assert.equal(x.opens(),3)
  assert.equal(await readFile(x.path,'utf8'),'competing file')
})

test('a file appearing during finalization wins and is never overwritten',async t=>{
  const x=await lab(t)
  await assert.rejects(download(x.session,{name:'source',path:x.path,resumeAttempts:1,
    onProgress({transferred,size}){if(transferred===size)writeFileSync(x.path,'winner',{flag:'wx'})}}))
  assert.equal(x.opens(),1)
  assert.equal(await readFile(x.path,'utf8'),'winner')
})

test('aborting at the final block leaves only a recoverable partial',async t=>{
  const x=await lab(t)
  const controller=new AbortController()
  await assert.rejects(download(x.session,{name:'source',path:x.path,signal:controller.signal,
    onProgress({transferred,size}){if(transferred===size)controller.abort()}}),{name:'AbortError'})
  await assert.rejects(stat(x.path),{code:'ENOENT'})
  const result=await download(x.session,{name:'source',path:x.path})
  assert.equal(result.transferred,0)
  assert.deepEqual(await readFile(x.path),x.bytes)
})

test('cancellation during recovery stops waiting without reopening',async t=>{
  const x=await lab(t)
  const controller=new AbortController()
  await assert.rejects(download(x.session,{name:'source',path:x.path,resumeAttempts:1,signal:controller.signal,
    onProgress(){x.cut();setTimeout(()=>controller.abort(),20)}}),{name:'AbortError'})
  assert.equal(x.opens(),1)
  await assert.rejects(stat(x.path),{code:'ENOENT'})
})
