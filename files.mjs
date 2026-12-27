// Optional files.v2 service. Fixed-size raw blocks stay inside an authorized
// channel. The partial file itself is the checkpoint: revalidate every block
// before reuse, even after a crash, and publish only after a whole-file hash.
import {constants as fs} from 'node:fs'
import {open,link,unlink,realpath,stat,lstat} from 'node:fs/promises'
import {createHash} from 'node:crypto'
import {join,resolve} from 'node:path'
import {register,runtimePath} from './sdk.mjs'
import {execFile} from 'node:child_process'
import {promisify} from 'node:util'

const CHUNK=1024*1024
const MAX_BLOCKS=262144
const noFollow=fs.O_NOFOLLOW??0
const busy=new Set()
const digest=b=>createHash('sha256').update(b).digest()
function requireValue(ok,msg){if(!ok)throw Error(msg)}

class Interrupted extends Error {
  constructor(cause){super('transfer interrupted',{cause})}
}

function channel(s){
  const iter=s.iterator({destroyOnReturn:false})
  let pending=Buffer.alloc(0)
  s.on('error',()=>{})
  s.setTimeout(120000,()=>s.destroy(Error('transfer idle')))
  async function read(length){
    const buf=Buffer.allocUnsafe(length)
    for(let at=0;at<length;){
      if(!pending.length){
        const {done,value}=await iter.next().catch(e=>{throw new Interrupted(e)})
        if(done)throw new Interrupted()
        pending=value
      }
      const n=Math.min(length-at,pending.length)
      pending.copy(buf,at,0,n)
      pending=pending.subarray(n)
      at+=n
    }
    return buf
  }
  async function send(bytes){
    if(!bytes.length)return
    if(s.destroyed)throw new Interrupted()
    await new Promise((ok,fail)=>s.write(bytes,e=>e?fail(new Interrupted(e)):ok()))
  }
  async function header(obj){
    const body=Buffer.from(JSON.stringify(obj))
    const b=Buffer.alloc(4)
    b.writeUInt32BE(body.length)
    await send(Buffer.concat([b,body]))
  }
  async function next(){
    const n=(await read(4)).readUInt32BE()
    requireValue(n>0&&n<=2048,'invalid file header')
    const value=JSON.parse((await read(n)).toString())
    if(value?.error)throw Error('remote transfer refused')
    return value
  }
  return {read,send,header,next}
}
export function nameOf(name){
  requireValue(typeof name==='string' && name.length<=200 && !/^[. ]|[. ]$|[\x00-\x1f/\\:*?"<>|]/.test(name)
    && name.length>0 && !/^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(name),'expected one public file name')
  return name
}
async function readBlock(f,i,size){
  const b=Buffer.allocUnsafe(Math.min(CHUNK,size-i*CHUNK))
  for(let n=0;n<b.length;){
    const {bytesRead}=await f.read(b,n,b.length-n,i*CHUNK+n)
    requireValue(bytesRead>0,'file changed')
    n+=bytesRead
  }
  return b
}
async function writeBlock(f,i,b){
  for(let n=0;n<b.length;){
    const {bytesWritten}=await f.write(b,n,b.length-n,i*CHUNK+n)
    requireValue(bytesWritten>0,'file write failed')
    n+=bytesWritten
  }
}
async function hashFile(f,size){
  const hash=createHash('sha256')
  const hashes=Buffer.alloc(Math.ceil(size/CHUNK)*32)
  for(let i=0;i*CHUNK<size;i++){
    const chunk=await readBlock(f,i,size)
    hash.update(chunk)
    digest(chunk).copy(hashes,i*32)
  }
  return {sha256:hash.digest('hex'),hashes}
}
async function source(io,path,opts){
  const before=await lstat(path)
  requireValue(before.isFile(),'expected a regular file')
  const f=await open(path,fs.O_RDONLY|noFollow)
  try{
    const st=await f.stat()
    const size=st.size
    requireValue(st.isFile()&&before.ino===st.ino&&size<=MAX_BLOCKS*CHUNK,'not a regular file or too large')
    const {sha256,hashes}=await hashFile(f,size)
    opts.pin?.(sha256)
    await io.header({size,sha256})
    await io.send(hashes)
    const blocks=Math.ceil(size/CHUNK)
    requireValue((await io.next()).resume===blocks,'invalid resume response')
    const have=await io.read(blocks)
    requireValue(have.every(v=>v===0||v===1),'invalid resume map')
    let sent=0
    for(let i=0;i<blocks;i++){
      if(have[i]===1)continue
      const chunk=await readBlock(f,i,size)
      requireValue(digest(chunk).equals(hashes.subarray(i*32,i*32+32)),'source changed')
      await io.send(chunk)
      sent+=chunk.length
      opts.onProgress?.({size,transferred:sent,completed:Math.min(size,(i+1)*CHUNK)})
    }
    requireValue((await io.next()).verified===sha256,'missing final verification')
    return {sha256,size,transferred:sent,reused:size-sent}
  }finally{await f.close()}
}

async function metadata(path){
  try{return await lstat(path)}catch(e){if(e.code!=='ENOENT')throw e}
}
async function publish(partial,key){
  try{
    await link(partial,key)
  }catch(e){
    if(process.platform!=='win32'||!['EPERM','ENOTSUP','ENOSYS'].includes(e.code))throw e
    // Only a same-directory no-replace move is safe when links are unavailable.
    const env={...process.env}
    delete env.NEKO_PASSWORD
    delete env.NEKO_OTP
    await promisify(execFile)(runtimePath(),['publish-partial',partial,key],{windowsHide:true,env})
    return
  }
  await unlink(partial)
}
async function sink(io,path,opts){
  const {sha256,size}=await io.next()
  requireValue(Number.isSafeInteger(size)&&size>=0&&size<=Math.min(opts.maxBytes??MAX_BLOCKS*CHUNK,MAX_BLOCKS*CHUNK)
    &&typeof sha256==='string'&&/^[0-9a-f]{64}$/.test(sha256),'invalid size or hash')
  opts.pin?.(sha256)
  const blocks=Math.ceil(size/CHUNK)
  const hashes=await io.read(blocks*32)
  const key=resolve(path)
  requireValue(!busy.has(key),'destination is busy')
  busy.add(key)
  let f
  const partial=join(resolve(key,'..'),'.neko-'+digest(key+sha256).toString('hex')+'.partial')
  try{
    const existing=await metadata(key)
    if(existing){
      requireValue(existing.isFile()&&existing.size===size,'destination already exists')
      f=await open(key,fs.O_RDONLY|noFollow)
      requireValue((await hashFile(f,size)).sha256===sha256,'destination already exists')
      await io.header({resume:blocks})
      await io.send(Buffer.alloc(blocks,1))
      await io.header({verified:sha256})
      return {sha256,size,transferred:0,reused:size}
    }
    const old=await metadata(partial)
    requireValue(!old||(old.isFile()&&old.nlink===1&&old.size<=size),'unsafe partial')
    f=await open(partial,fs.O_RDWR|noFollow|(old?0:fs.O_CREAT|fs.O_EXCL),0o600)
    const actual=await f.stat()
    requireValue(actual.isFile()&&actual.nlink===1&&(!old||old.ino===actual.ino),'unexpected temporary file')
    const matches=(i,b)=>digest(b).equals(hashes.subarray(i*32,i*32+32))
    const have=Buffer.alloc(blocks)
    for(let i=0;i<blocks && Math.min((i+1)*CHUNK,size)<=actual.size;i++){
      if(matches(i,await readBlock(f,i,size)))have[i]=1
    }
    await io.header({resume:blocks})
    await io.send(have)
    let received=0
    for(let i=0;i<blocks;i++){
      if(have[i])continue
      const chunk=await io.read(Math.min(CHUNK,size-i*CHUNK))
      requireValue(matches(i,chunk),'chunk checksum mismatch')
      await writeBlock(f,i,chunk)
      received+=chunk.length
      opts.onProgress?.({size,transferred:received,completed:Math.min(size,(i+1)*CHUNK)})
    }
    opts.signal?.throwIfAborted()
    await f.sync()
    requireValue((await f.stat()).size===size && (await hashFile(f,size)).sha256===sha256,'final checksum mismatch')
    await f.close()
    f=undefined
    opts.signal?.throwIfAborted()
    await publish(partial,key)
    await io.header({verified:sha256})
    return {sha256,size,transferred:received,reused:size-received}
  }finally{busy.delete(key);await f?.close()}
}

export async function registerFiles({ipc,root,allowUpload=false,maxBytes}){
  root=await realpath(root)
  requireValue((await stat(root)).isDirectory(),'choose an existing dedicated directory')
  let active=0
  return register(ipc,async s=>{
    if(active>=8)return s.destroy()
    active++
    const io=channel(s)
    try{
      const {v,op,name}=await io.next()
      requireValue(v===2 && (op==='get'||(op==='put'&&allowUpload)),'operation denied')
      const path=join(root,nameOf(name))
      await io.header({v:2})
      if(op==='get')await source(io,path,{})
      else await sink(io,path,{maxBytes})
      s.end()
      s.resume()
    }catch{
      if(!s.destroyed){
        await io.header({error:true}).catch(()=>{})
        s.end()
        s.resume()
      }
    }finally{active--}
  })
}
async function attempt(session,opts,op){
  const name=nameOf(opts.name)
  const s=await session.open(opts.service??'files.v2')
  const io=channel(s)
  const stop=()=>s.destroy(Error('transfer cancelled'))
  opts.signal?.addEventListener('abort',stop,{once:true})
  try{
    opts.signal?.throwIfAborted()
    await io.header({v:2,op,name})
    requireValue((await io.next()).v===2,'incompatible file service')
    const result=await (op==='get'?sink:source)(io,opts.path,opts)
    s.end()
    s.resume()
    return result
  }catch(e){s.destroy();throw e}
  finally{opts.signal?.removeEventListener('abort',stop)}
}
// Opt in only for this idempotent, digest-checked protocol. Never retry
// an authorization failure, application error or a changed source file.
async function copy(session,opts,op){
  const retries=opts.resumeAttempts??0
  requireValue(Number.isSafeInteger(retries)&&retries>=0,'invalid resumeAttempts')
  if(retries)requireValue(typeof session.waitForReconnect==='function','resuming requires a managed session')
  let digest
  const pin=sha=>{
    if(digest && digest!==sha)throw Error('source changed while reconnecting')
    digest=sha
  }
  for(let n=0;;n++){
    opts.signal?.throwIfAborted()
    const generation=session.generation
    try{return await attempt(session,{...opts,pin},op)}
    catch(e){
      opts.signal?.throwIfAborted()
      if(!(e instanceof Interrupted)||n>=retries)throw e
      const timeout=AbortSignal.timeout(45000)
      const signal=opts.signal?AbortSignal.any([opts.signal,timeout]):timeout
      await session.waitForReconnect(generation,signal)
    }
  }
}
export const download=(session,opts)=>copy(session,opts,'get')
export const upload=(session,opts)=>copy(session,opts,'put')
