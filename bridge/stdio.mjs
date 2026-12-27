// One process per stream, chosen solely on the host. No shell or RPC replay.
// Windows pipes cannot half-close. Use a 4-byte BE length and an explicit
// zero-length EOF in each direction. A disconnect without EOF is an error.
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import {isAbsolute} from 'node:path'
import {existsSync,realpathSync} from 'node:fs'
import {fileURLToPath} from 'node:url'
import {register,openStream} from '../sdk.mjs'

const MAX=65536
const write=(dst,data)=>new Promise((ok,fail)=>dst.write(data,e=>e?fail(e):ok()))
async function send(src,socket){
  for await(const bytes of src){
    for(let i=0;i<bytes.length;i+=MAX){
      const data=bytes.subarray(i,i+MAX)
      const header=Buffer.alloc(4)
      header.writeUInt32BE(data.length)
      await write(socket,Buffer.concat([header,data]))
    }
  }
}
async function receive(socket,dst){
  const header=Buffer.alloc(4)
  let used=0,left=0
  for await(const chunk of socket.iterator({destroyOnReturn:false})){
    for(let i=0;i<chunk.length;){
      if(!left){
        const n=chunk.copy(header,used,i,i+4-used)
        i+=n
        used+=n
        if(used<4)continue
        used=0
        left=header.readUInt32BE()
        if(left===0xffffffff)throw Error('remote application failed')
        if(left>MAX)throw Error('invalid stdio length')
        if(!left)return
      }
      const bytes=chunk.subarray(i,i+left)
      if(bytes.length)await write(dst,bytes)
      i+=bytes.length
      left-=bytes.length
    }
  }
  throw Error('stdio service interrupted')
}

export async function registerStdio({ipc,executable,args=[],cwd,env=process.env,limit=4}){
  if(!isAbsolute(executable)||!Number.isSafeInteger(limit)||limit<1)throw Error('invalid stdio registration')
  const childEnv={...env}
  for(const key of Object.keys(childEnv))if(/^NEKO_/i.test(key))delete childEnv[key]
  const argv=[...args]
  const jobs=new Set()
  const server=await register(ipc,async socket=>{
    if(jobs.size>=limit)throw Error('service busy')
    const child=spawn(executable,argv,{cwd,env:childEnv,windowsHide:true,stdio:['pipe','pipe','inherit']})
    const job=once(child,'close')
    jobs.add(job)
    let grace,force
    function stop(){
      if(child.exitCode!==null||child.signalCode||force)return
      child.kill()
      force=setTimeout(()=>child.kill('SIGKILL'),2000).unref()
    }
    socket.once('close',stop)
    child.stdin.on('error',()=>socket.destroy())
    receive(socket,child.stdin).then(()=>{
      child.stdin.end()
      grace=setTimeout(stop,5000).unref()
      socket.resume()
      socket.once('end',stop)
    },()=>socket.destroy())
    try{
      const [[code]]=await Promise.all([job,send(child.stdout,socket)])
      // 0xffffffff distinguishes a failed program from a clean EOF.
      if(!socket.destroyed)socket.end(Buffer.alloc(4,code===0?0:255),()=>socket.destroy())
    }finally{
      stop()
      await job.catch(()=>{})
      jobs.delete(job)
      clearTimeout(grace)
      clearTimeout(force)
    }
  })
  return {async close(){await server.close();await Promise.allSettled(jobs)}}
}

async function main([mode,ipc,target,...args]){
  if(mode==='serve'&&target){
    const host=await registerStdio({ipc,executable:target,args})
    for(const sig of ['SIGINT','SIGTERM'])process.once(sig,()=>void host.close())
    console.error('READY stdio')
  }else if(mode==='attach'&&target&&!args.length){
    const socket=await openStream(ipc,target)
    process.stdout.on('error',()=>socket.destroy())
    send(process.stdin,socket).then(()=>write(socket,Buffer.alloc(4))).catch(()=>socket.destroy())
    try{await receive(socket,process.stdout)}
    finally{socket.destroy();process.stdin.destroy()}
  }else throw Error('serve IPC ABSOLUTE_EXECUTABLE [ARGS...] | attach CLIENT_IPC SERVICE')
}
if(import.meta.main??(process.argv[1]&&existsSync(process.argv[1])&&realpathSync(process.argv[1])===fileURLToPath(import.meta.url))){
  main(process.argv.slice(2)).catch(e=>{console.error(e.message);process.exitCode=1})
}
