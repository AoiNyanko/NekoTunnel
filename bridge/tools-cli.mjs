// Optional headless owner UI. Use only a private Linux profile directory.
// Never listen on a network interface or pass an owner cookie to a shell.
import {createConnection,createServer} from 'node:net'
import {once} from 'node:events'
import {chmod,lstat,readdir} from 'node:fs/promises'
import {homedir} from 'node:os'
import {join,resolve} from 'node:path'
import {pathToFileURL} from 'node:url'

async function checkProfile(dir){
  const st=await lstat(dir)
  if(process.platform!=='linux'||!st.isDirectory()||st.uid!==process.getuid()||(st.mode&0o077))
    throw Error('Requires a private Linux profile')
}
async function action(lending,[op,id,arg]){
  if(op==='list')return {ok:true,items:lending.list()}
  if(['approve','disable','enable','remove'].includes(op))return lending.manage({op,id})
  if(op==='rename'&&arg)return lending.manage({op:'edit',id,name:arg})
  const row=lending.list().find(r=>r.id===id)
  if(!row||!arg||!['allow','block','inherit'].includes(op))throw Error('Unknown command')
  const extra=row.extra.filter(s=>s!==arg),blocked=row.blocked.filter(s=>s!==arg)
  if(op==='allow')extra.push(arg)
  if(op==='block')blocked.push(arg)
  return lending.manage({op:'edit',id,extra,blocked})
}
function read(socket,max){
  return new Promise((resolve,reject)=>{
    let body=''
    socket.setTimeout(5000,()=>socket.destroy(Error('Timeout')))
    socket.setEncoding('utf8')
    socket.on('error',reject)
    socket.on('data',chunk=>{
      body+=chunk
      if(body.length>max)socket.destroy(Error('Invalid message'))
    })
    socket.once('end',()=>{try{resolve(JSON.parse(body))}catch(e){reject(e)}})
  })
}
export async function listenTools(dir,lending){
  await checkProfile(dir)
  const path=join(dir,'managed-'+process.pid+'.sock')
  if(Buffer.byteLength(path)>103)throw Error('Profile path too long')
  const server=createServer({allowHalfOpen:true},async socket=>{
    try{
      const args=await read(socket,2048)
      if(!Array.isArray(args)||args.length>3||args.some(a=>typeof a!=='string'))throw Error()
      socket.end(JSON.stringify(await action(lending,args)))
    }catch{socket.end('{"ok":false}')}
  })
  server.listen(path)
  await once(server,'listening')
  try{await chmod(path,0o600)}catch(e){server.close();throw e}
  server.unref()
  return ()=>new Promise(resolve=>server.close(resolve))
}
export async function manageLocal(dir,args){
  await checkProfile(dir)
  // Ignore dead socket files after an unclean exit. Never guess between owners.
  const files=(await readdir(dir)).filter(name=>{
    const m=/^managed-(\d+)\.sock$/.exec(name)
    if(!m)return false
    try{process.kill(Number(m[1]),0);return true}catch{return false}
  })
  if(files.length!==1)throw Error('Expected one local owner')
  const socket=createConnection(join(dir,files[0]))
  const result=read(socket,32*1024*1024)
  socket.end(JSON.stringify(args))
  return result
}
if(process.argv[1]&&import.meta.url===pathToFileURL(process.argv[1]).href){
  const dir=resolve(process.env.DSH_HOME||join(homedir(),'.dsh'),'nekotunnel')
  try{
    const response=await manageLocal(dir,process.argv.slice(2))
    if(!response.ok)throw Error('Request rejected')
    console.log(JSON.stringify(response,null,2))
  }catch{
    console.error('Use a running local Linux profile with a private nekotunnel directory (0700).')
    console.error('tools-cli.mjs list | approve|enable|disable|remove ID | rename ID NAME | allow|block|inherit ID SESSION')
    process.exitCode=1
  }
}
