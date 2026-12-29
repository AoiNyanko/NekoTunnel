// Stock Harness Web. Only a local owner may configure this instance.
import {createHash} from 'node:crypto'
import {existsSync} from 'node:fs'
import {mkdir,readFile,writeFile} from 'node:fs/promises'
import {homedir} from 'node:os'
import {join,resolve} from 'node:path'
import {directory,invitation,parseInvite} from './instances.mjs'
import {qrLimit} from './network.mjs'
import {installLending} from './lending.mjs'
import {listenTools} from './tools-cli.mjs'
import {attachedHost,command,configuredHost,embeddedHost,provisionHost} from './embedded.mjs'
import {peerProvider,registerHarness} from './harness.mjs'

const route='/api/nekotunnel/settings'
const local=new Set(['127.0.0.1','::1','::ffff:127.0.0.1'])
export function admitted(req,peer,server) {
  const h=req.headers
  return peer?.principal?.kind==='owner' && req.method==='POST' && req.url===route &&
    local.has(req.socket.remoteAddress) && /^(127\.0\.0\.1|localhost):\d+$/.test(h.host) &&
    h.host.split(':')[1]===new URL(server).port && h.origin==='http://'+h.host &&
    h['content-type']==='application/json' && h['x-nekotunnel']==='1' &&
    !h.forwarded && !h['x-forwarded-for'] && !h.cookie?.includes('neko-session=')
}

export function binding(p){
  const fields=[p.id,p.uuid,p.server,p.key,p.relay,p.api_server,p.services]
  if(p.wss||p.ip_family||p.protocol)fields.push(p.wss,p.ip_family,p.protocol)
  if(p.relay_mode||(p.relay_protocol&&p.relay_protocol!=='auto')||p.relay_rules?.length)
    fields.push(p.relay_mode||'',p.relay_protocol||'auto',p.relay_rules??[])
  return createHash('sha256').update(JSON.stringify(fields)).digest('hex')
}

export async function installSettings(ctx){
  const dir=resolve(process.env.DSH_HOME || join(homedir(),'.dsh'),'nekotunnel')
  const file=join(dir,'host.json'), client=join(dir,'client.json'), pref=join(dir,'startup')
  // Bind the authenticated Gateway Peer, never a device supplied by an HTTP caller.
  // DeviceHub derives its own current-device marker and presence from that Peer.
  const lending=await installLending(ctx,dir)
  const devices=await directory({dir,client,lending})
  let hub
  const provider=peerProvider(ctx,{onPeer(peer,{sessionId,publicKey}){
    lending.bind(peer,{sessionId,publicKey})
    if(!runtime||!hub)return
    const {sessions,devices}=runtime.admin({cmd:'status'})
    const live=sessions.find(x=>x.session===sessionId&&x.key===publicKey)
    const device=devices?.find(x=>x.key===publicKey&&x.client_id===live?.client_id)
    if(!device)return
    hub.bind(peer,{id:device.id,kind:'nekotunnel',model:'NekoTunnel · '+device.client_id,
      loginAt:device.last_login,secure:false})
  }})
  ctx.inject?.(['deviceHub'],scope=>{
    hub=scope.deviceHub
    scope.effect(()=>()=>{hub=undefined},'NekoTunnel: device directory')
    hub.registerLogoutProvider('nekotunnel',{
      mode:'revoke',
      ownsDevice:id=>!!runtime?.admin({cmd:'status'}).devices?.some(x=>x.id===id),
      revokeDevice:device=>{
        runtime.admin({cmd:'forget',device})
        return {state:'revoked'}
      }
    })
  })
  let profile,runtime,bridge,external=false,busy=false,closing=false,auto=false,hostKey,stopTools
  const lifetime=new AbortController()
  async function reload(){
    profile=JSON.parse(await readFile(file,'utf8'))
    if(!profile.services.harness?.startsWith('scoped:'))throw Error('Invalid service')
    hostKey=command({action:'identity',config:file}).public
    external=attachedHost(file)
    // Configured 0.1.1 Web installations already opted in by creating
    // server.txt/host.json. New UI-created profiles always start disabled.
    const saved=await readFile(pref,'utf8').catch(e=>e.code==='ENOENT'?undefined:'off')
    auto=saved===undefined || saved===binding(profile)
    if(process.platform==='linux'&&!stopTools&&!closing){
      try{stopTools=await listenTools(dir,lending)}
      catch{console.warn('NekoTunnel local tool CLI unavailable. Use the local settings panel.')}
    }
  }
  async function stop(){
    const instance=runtime, listener=bridge
    runtime=bridge=undefined
    try {await instance?.close()} finally {await listener?.close()}
  }
  async function start(){
    if(closing||!profile||bridge)throw Error('Cannot start')
    external=attachedHost(file)
    const listener=await registerHarness({ipc:profile.services.harness,provider})
    bridge=listener
    try{
      if(closing)throw Error('Shutting down')
      if(!external){
        const instance=await embeddedHost({config:file,signal:lifetime.signal})
        runtime=instance
        instance.done.then(()=>{if(instance===runtime)void stop()})
      }
      console.log('READY NekoTunnel')
    }catch(e){await stop();throw e}
  }
  async function policy(p){
    if(!profile||bridge||attachedHost(file))throw Error('Busy')
    command({action:'policy',config:file,mode:p.mode,enabled:p.enabled,ids:p.ids})
    await reload()
  }
  async function save(server){
    if(!server||typeof server!=='string'||bridge||devices.busy||attachedHost(file))throw Error('Busy')
    await mkdir(dir,{recursive:true,mode:0o700})
    if(!existsSync(file)){
      await writeFile(pref,'off',{mode:0o600})
      await provisionHost(file,server)
    }else{
      command({action:'configure',config:file,server_config:server})
      await writeFile(pref,'off',{mode:0o600})
    }
    await reload()
  }
  function status(){
    const state=runtime?.admin({cmd:'status'})??{}
    return {ok:true,sharing:!!runtime,external,auto,pending:state.pending,sessions:state.sessions,
      devices:state.devices??(profile&&!external?command({action:'devices',config:file}).devices:[]),
      password:state.temp_password,...devices.status(),tools:lending.tools(),managed:lending.list(),
      profile:profile&&{id:profile.id,hostKey,protocol:profile.protocol,ip_family:profile.ip_family,wss:profile.wss,server:profile.server,relay:profile.relay,key:profile.key,api:profile.api_server,
        relay_mode:profile.relay_mode,relay_protocol:profile.relay_protocol,relay_rules:profile.relay_rules,
        mode:profile.auth_mode??'both',enabled:profile.allowlist?.enabled??false,
        ids:Object.keys(profile.allowlist?.ids??{}),controller:command({action:'identity',config:client}).id}}
  }
  async function perform(p,origin){
    if(closing)throw Error('Closed')
    // The shell poll needs neither the temporary password nor server settings.
    if(p.action==='notices')return {pending:runtime?.admin({cmd:'list'}).pending??[]}
    if(p.action==='status')return status()
    if(p.action==='directory'){
      const {remotes,favorites}=devices.status()
      return {ok:true,remotes,favorites:favorites.map(({id,peer,name})=>({id,peer,name})),profile:!!profile}
    }
    if(p.action==='parseInvite')return {ok:true,favorite:parseInvite(p.text.trim())}
    if(p.action==='invite'&&profile){
      const invite=invitation({...profile,peer:profile.id,api:profile.api_server,hostKey})
      return {ok:true,invite,qr:invite.length<=qrLimit?command({action:'qr',text:invite}).qr:null}
    }
    if(p.action==='managed')return lending.manage(p)
    if(['favorite','unfavorite','scope','connect','close','launch','projects','remote'].includes(p.action)){
      if(p.action==='connect'&&busy)throw Error('Busy')
      return devices.perform(p,profile,origin)
    }
    if(busy)throw Error('Busy')
    busy=true
    try{
      switch(p.action){
        case 'set_password':case 'clear_password':
          if(!profile||external||(!runtime&&attachedHost(file)))throw Error('External Host')
          command({action:p.action,config:file,password:p.password})
          break
        case 'save':await save(p.server);break
        case 'policy':await policy(p);break
        case 'start':await start();break
        case 'stop':if(external)throw Error('Standalone');await stop();break
        case 'auto':
          if(!profile||typeof p.enabled!=='boolean'||external)throw Error('Invalid preference')
          await writeFile(pref,p.enabled?binding(profile):'off',{mode:0o600})
          auto=p.enabled
          break
        case 'forget':
          if(runtime)runtime.admin({cmd:'forget',device:p.device})
          else if(profile&&!external)command({action:'forget_device',config:file,device:p.device})
          else throw Error('External Host')
          break
        case 'refresh_password':case 'approve_remember':case 'approve':case 'deny':case 'delegate':case 'revoke':case 'disconnect':
          runtime.admin({cmd:p.action,id:p.id,session:p.session})
          break
        default:throw Error('Unsupported command')
      }
      return {ok:true}
    }finally{busy=false}
  }
  async function handler(req,res,peer){
    res.setHeader('Cache-Control','no-store')
    res.setHeader('Content-Type','application/json')
    if(!admitted(req,peer,ctx.webServer.getOrigin()))return res.writeHead(403).end('{}')
    let body=''
    try{
      req.setEncoding('utf8')
      for await(const part of req){
        body+=part
        if(body.length>65536)return res.writeHead(413).end('{}')
      }
      const result=await perform(JSON.parse(body),req.headers.origin)
      res.end(JSON.stringify(result))
     }catch(err){
      const code=err.code==='host_key_mismatch'?err.code:'request_failed'
      res.writeHead(400).end(JSON.stringify({ok:false,code}))
    }
  }
  const timer=setInterval(()=>devices.status(),4000)
  timer.unref()
  ctx.effect(()=>ctx.webServer.register({kind:'exact',path:route,handler}),'NekoTunnel: local settings')
  ctx.effect(()=>async()=>{
    closing=true
    clearInterval(timer)
    lifetime.abort()
    await devices.close()
    await stopTools?.()
    try{await stop()}finally{await provider.close();await lending.close()}
  },'NekoTunnel: release embedded services')
  try{
    if(await configuredHost()){
      await reload()
      if(auto||external)await start()
    }
  }catch{console.warn('NekoTunnel could not start. Check Remote Connection settings.')}
}
