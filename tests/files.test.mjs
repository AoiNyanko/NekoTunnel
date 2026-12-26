import test from 'node:test'
import assert from 'node:assert/strict'
import {randomBytes,randomUUID} from 'node:crypto'
import {join} from 'node:path'
import {tmpdir} from 'node:os'
import {mkdtemp,rm,readFile,writeFile,readdir,open} from 'node:fs/promises'
import {registerFiles,download,upload} from '../files.mjs'
import {attach} from '../sdk.mjs'
import {createConnection} from 'node:net'
import {once} from 'node:events'

test('restart, verify each old chunk, accept only missing bytes, refuse overwrite', {timeout:8000},async t=>{
  const root=await mkdtemp(join(tmpdir(),'nt-files-'))
  const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(root,'test.sock')
  let host=await registerFiles({ipc,root,allowUpload:true})
  t.after(async()=>{await host.close();await rm(root,{recursive:true,force:true})})
  // Exercise the service independently from the network client.
  const session={async open(){const s=createConnection(ipc);await once(s,'connect');return s}}
  const bytes=randomBytes(4*1048576+74)
  await writeFile(join(root,'source'),bytes)
  const args={name:'source',path:join(root,'output')}
  await assert.rejects(download(session,{...args,onProgress({transferred}){if(transferred>=2*1048576)throw Error('test interruption')}}),/test interruption/)
  await host.close()
  const partial=(await readdir(root)).find(n=>n.endsWith('.partial'))
  assert.ok(partial)
  const f=await open(join(root,partial),'r+')
  await f.write(Buffer.from([bytes[0]^1]),0,1,0)
  await f.close()
  host=await registerFiles({ipc,root,allowUpload:true})
  t.diagnostic('restarting receiver')
  const resume=await download(session,args)
  assert.equal(resume.reused,1048576)
  assert.deepEqual(await readFile(args.path),bytes)
  assert.equal((await download(session,args)).transferred,0)
  t.diagnostic('upload')
  assert.equal((await upload(session,{name:'copy',path:args.path})).sha256,resume.sha256)
  await writeFile(join(root,'copy'),'unrelated data')
  await assert.rejects(upload(session,{name:'copy',path:args.path}))
  assert.equal(await readFile(join(root,'copy'),'utf8'),'unrelated data')
  for(const name of ['../bad','/etc/a','NUL','a:b','x/../y','.hidden'])await assert.rejects(download(session,{...args,name}))
  t.diagnostic('empty')
  await writeFile(join(root,'zero'),Buffer.alloc(0))
  assert.equal((await download(session,{name:'zero',path:join(root,'empty')})).size,0)
  t.diagnostic('closing')
  await host.close()
  t.diagnostic('read only')
  host=await registerFiles({ipc,root})
  await assert.rejects(upload(session,{name:'write',path:args.path}))
  t.diagnostic('teardown')
  assert.equal(attach(ipc).ipc,ipc)
})
