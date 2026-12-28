// Trusted main-process adapter. Renderer input never chooses a path, executable,
// service name, credential type, or a remote URL.
import {execFile} from 'node:child_process'
import {randomBytes,randomUUID} from 'node:crypto'
import {existsSync,realpathSync} from 'node:fs'
import {mkdir,readFile,writeFile,rm} from 'node:fs/promises'
import {createConnection} from 'node:net'
import {dirname,join,resolve} from 'node:path'
import {fileURLToPath} from 'node:url'
import {requests,runtimePath,serve} from '../sdk.mjs'
import {embeddedHost,hasEmbedded} from './embedded.mjs'
import {managed} from './managed.mjs'
import {harnessClient} from './harness.mjs'

function paths(){
  const host=process.env.NEKO_HOST_CONFIG??process.env.NEKO_CONFIG
  if(!host)throw Error('Set NEKO_CONFIG to the Host configuration path')
  return {host,client:process.env.NEKO_CLIENT_CONFIG??join(dirname(host),'client.json')}
}
function command(config,args,input=''){
  return new Promise((resolve,reject)=>{
    const env={...process.env}
    delete env.NEKO_PASSWORD
    delete env.NEKO_OTP
    const child=execFile(runtimePath(),['-c',config,...args],{env,timeout:8000,windowsHide:true,encoding:'utf8'},
      (error,out,stderr)=>{
        if(error)return reject(Error(stderr.trim().split('\n')[0]?.slice(0,240)||'runtime unavailable'))
        resolve(out.trim())
      })
    child.stdin.on('error',()=>{})
    child.stdin.end(input)
  })
}

// Explicit first-run setup. Existing grants and identities are never replaced.
// The generated fixed secret is discarded; only the rotating password and
// manual approval are presented until the owner chooses a fixed password.
export async function provision(folder,serverConfig,{client=join(folder,'client.json'),host=join(folder,'host.json')}={}){
  await mkdir(folder,{recursive:true,mode:0o700})
  if(resolve(client)===resolve(host))throw Error('Use separate client and host files')
  if(!existsSync(client))await command(client,['init','--server-config',serverConfig])
  if(!existsSync(host)){
    const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-harness-'+randomUUID():join(resolve(dirname(host)),'harness.sock')
    if(process.platform!=='win32'&&Buffer.byteLength(ipc)>103)throw Error('Choose a shorter Host path')
    await command(host,['init','--host','--server-config',serverConfig],randomBytes(32).toString('hex')+'\n')
    await command(host,['service','harness','scoped:'+ipc])
    await command(host,['grant','*','harness'])
  }
  const info=JSON.parse(await command(host,['info']))
  return {host,client,id:info.id}
}

export async function openRemote({peer,password,otp,route='auto',signal}){
  if(!['auto','direct','relay','tcp'].includes(route)||typeof peer!=='string'||typeof password!=='string'
      ||(otp&&!/^\d{6}$/.test(otp)))throw Error('Invalid remote device or credentials')
  const session=await managed({config:paths().client,peer,password,otp:otp||undefined,route,signal})
  let web
  try{
    web=await harnessClient({session})
    const timer=AbortSignal.timeout(15000)
    const probe=await fetch(web.origin+'/',{headers:{cookie:web.name+'='+web.secret},redirect:'error',
      signal:signal?AbortSignal.any([timer,signal]):timer})
    await probe.body?.cancel()
    if(!probe.ok)throw Error('Harness service unavailable: HTTP '+probe.status)
    signal?.throwIfAborted()
    return {origin:web.origin,name:web.name,secret:web.secret,done:session.done,
      close:async()=>{web.close();await session.close()},
      admin:(cmd,id)=>requests(session,cmd,id)}
  }catch(error){web?.close();await session.close();throw error}
}

async function status(host){
  try{
    const state=JSON.parse(await command(host,['auth','status']))
    return {...state,sharing:true}
  }catch(error){
    if(!error.message.includes('admin IPC unavailable'))throw error
    const info=existsSync(host)?JSON.parse(await command(host,['info'])):{}
    return {ok:true,id:info.id,sharing:false,pending:[],sessions:[]}
  }
}
// A web plugin may bind to a previously started CLI runtime. Its disposal
// must close only the plugin socket in that case.
export async function existingHost(host){
  return (await status(host)).sharing
}
async function checkPlugin(host){
  const config=JSON.parse(await readFile(host,'utf8'))
  const service=config.services[process.env.NEKO_SERVICE??'harness']
  if(!service?.startsWith('scoped:'))throw Error('Missing scoped Harness service')
  // Never publish a stale profile or a second copy of the Host.
  await new Promise((resolve,reject)=>{
    const probe=createConnection(service.slice(7))
    probe.setTimeout(3000,()=>probe.destroy(Error('Host plugin timeout')))
    probe.once('error',()=>reject(Error('Start Harness with the NekoTunnel plugin first')))
    probe.once('connect',()=>{probe.destroy();resolve()})
  })
}

// Each trusted main process manages one host. A renderer can never stop a
// pre-existing service, replace a profile or submit a path to the runtime.
function owner(host,prepare){
  let owned,starting
  const lifetime=new AbortController()
  async function start(){
    lifetime.signal.throwIfAborted()
    const current=await status(host)
    if(current.sharing)return current
    lifetime.signal.throwIfAborted()
    const endpoint=await prepare(host)
    let runtime
    try{
      runtime=await (prepare===checkPlugin&&hasEmbedded()?embeddedHost:serve)({config:host,signal:lifetime.signal})
      const result=await status(host)
      if(!result.sharing)throw Error('Host admin not ready')
      const cleanup=runtime.done.then(async()=>{
        if(owned?.runtime===runtime)owned=undefined
        await endpoint?.close()
      })
      owned={runtime,cleanup}
      return result
    }catch(error){
      await runtime?.close()
      await endpoint?.close()
      throw error
    }
  }
  const control=async(cmd,id)=>{
    switch(cmd){
      case 'start':
        starting??=start().finally(()=>{starting=undefined})
        return starting
      case 'stop':{
        if(starting)await starting
        const service=owned
        if(!service&&(await status(host)).sharing)throw Error('Sharing belongs to another runtime')
        await service?.runtime.close()
        await service?.cleanup
        return status(host)
      }
      case 'status':return status(host)
      default:return commandForOwner(host,cmd,id)
    }
  }
  // Only the creating process holds this callback. An attached Host has
  // no child registered on this signal, even during application shutdown.
  control.shutdown=()=>lifetime.abort()
  return control
}
async function commandForOwner(host,cmd,id){
  switch(cmd){
    case 'refresh':return JSON.parse(await command(host,['auth','refresh']))
    case 'list':return JSON.parse(await command(host,['requests','list']))
    case 'disconnect':case 'delegate':case 'revoke':
      if(typeof id!=='string'||!/^[a-f0-9-]{36}$/.test(id))throw Error('Invalid session')
      break
    case 'approve':case 'deny':
      if(!Number.isSafeInteger(id)||id<=0)throw Error('Invalid approval request')
      break
    default:throw Error('Unknown owner command')
  }
  return JSON.parse(await command(host,['requests',cmd,String(id)]))
}

let desktopOwner
export async function localAdmin(cmd,id){
  const {host}=paths()
  desktopOwner??=owner(host,checkPlugin)
  const preference=host+'.autoshare'
  if(cmd==='forget'){
    await rm(preference,{force:true})
    return {ok:true}
  }
  if(cmd==='remember'||cmd==='resume'||cmd==='status'){
    const profile=JSON.parse(await readFile(host,'utf8'))
    // Changing the Host identity, trust root or service cancels prior consent.
    const binding=JSON.stringify([profile.uuid,profile.id,profile.key,profile.server,profile.services])
    const enabled=(await readFile(preference,'utf8').catch(()=>''))===binding
    if(cmd==='remember'){
      await writeFile(preference,binding,{mode:0o600})
      return {ok:true}
    }
    if(cmd==='resume')return enabled?desktopOwner('start'):{ok:true}
    return {...await desktopOwner('status'),autoShare:enabled}
  }
  return desktopOwner(cmd,id)
}
localAdmin.shutdown=()=>desktopOwner?.shutdown()

// A separate identity for the standalone launcher's read-only file share.
// The directory comes from the native picker, and is never persisted.
export function fileOwner(folder,server,selectRoot){
  const host=join(folder,'host.json')
  return owner(host,async()=>{
    const root=await selectRoot()
    if(!root)throw Error('未选择共享目录。')
    const {registerFiles}=await import('../files.mjs')
    await mkdir(folder,{recursive:true,mode:0o700})
    const endpoint=process.platform==='win32'?'\\\\.\\pipe\\neko-files-'+randomUUID():join(resolve(folder),'files.sock')
    if(process.platform!=='win32'&&Buffer.byteLength(endpoint)>103)throw Error('Choose a shorter Host path')
    if(!existsSync(host)){
      const {server:address,relay,key,api}=server()
      await command(host,['init','--host','--server',address,'--relay',relay,'--key',key,'--api-server',api],
        randomBytes(32).toString('hex')+'\n')
      await command(host,['service','files.v2',endpoint])
      await command(host,['grant','*','files.v2'])
    }
    const cfg=JSON.parse(await readFile(host,'utf8'))
    const ipc=cfg.services['files.v2']
    const expected=server()
    if(cfg.server!==expected.server||cfg.relay!==expected.relay||cfg.key!==expected.key)
      throw Error('文件共享身份的服务器配置不匹配。')
    if(!ipc||Object.keys(cfg.services).length!==1||cfg.legacy_files||cfg.legacy_terminal||cfg.legacy_port_forward||
       (process.platform==='win32'?!/^\\\\\.\\pipe\\neko-files-[\da-f-]{36}$/.test(ipc):ipc!==endpoint))
      throw Error('需要单独的只读文件共享身份。')
    return registerFiles({ipc,root})
  })
}

// argv can point through a symlink while the module URL is canonical.
if(import.meta.main??(process.argv[1]&&existsSync(process.argv[1])&&realpathSync(process.argv[1])===fileURLToPath(import.meta.url))){
  const [dir,server]=process.argv.slice(2)
  if(!dir||!server)throw Error('Usage: node bridge/desktop.mjs <private-folder> <server-config-file>')
  console.log(JSON.stringify(await provision(resolve(dir),resolve(server))))
}
