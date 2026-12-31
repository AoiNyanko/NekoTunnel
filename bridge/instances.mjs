// Per-profile directory. Persist names and public connection metadata only.
import {createHash,randomInt,randomUUID} from 'node:crypto'
import {mkdir,readFile,rename,unlink,writeFile} from 'node:fs/promises'
import {join} from 'node:path'
import {createConnection} from 'node:net'
import {once} from 'node:events'
import {setTimeout as wait} from 'node:timers/promises'
import {loanFrames,loanHello,writeLoan} from './lending.mjs'
import {harnessClient} from './harness.mjs'
import {command,connectNative} from './embedded.mjs'
import {followHistory,olderHistory} from './history.mjs'

import {descriptor,publicKey} from './network.mjs'
export {invitation,parseInvite} from './network.mjs'
function valid(ok){if(!ok)throw Error('Invalid device settings')}
export function favorite(d){
  const server=descriptor(d)
  const id=createHash('sha256').update(JSON.stringify([server.key,server.server,server.peer])).digest('hex').slice(0,32)
  const protocol=d.protocol||'auto',ip_family=d.ip_family||'auto',route=d.route||'auto'
  valid(['auto','direct','relay','tcp'].includes(route))
  valid(!(protocol==='wss'&&['direct','tcp'].includes(route)))
  valid(!(['quic','kcp','webrtc'].includes(protocol)&&['relay','tcp'].includes(route)))
  const lend=d.lend??[]
  valid(Array.isArray(lend)&&lend.length<=64&&lend.every(k=>typeof k==='string'&&k.length<=128))
  return {...server,id,route,protocol,ip_family,lend:[...new Set(lend)]}
}
function sessionFor({port,token}) {
  return {async open(){
    const socket=createConnection({host:'127.0.0.1',port})
    await once(socket,'connect')
    socket.write(Buffer.from(token,'hex'))
    return socket
  }}
}
export function groupProjects({projects=[],archived=[]},items){
  const hidden=new Set(archived)
  const known=projects.map(p=>({...p,sessions:[]}))
  const owner=new Map(known.flatMap(p=>(p.sessionIds??[]).map(id=>[id,p])))
  const folders=new Map()
  for(const row of items){
    if(!row?.sessionId||row.parentSessionId)continue
    let p=owner.get(row.sessionId)
    if(!p){
      const path=row.cwd||''
      if(!folders.has(path))folders.set(path,{id:'',path,name:path.split(/[\\/]/).filter(Boolean).at(-1)||'其他会话',sessions:[]})
      p=folders.get(path)
    }
    p.path||=row.cwd||''
    p.sessions.push({id:row.sessionId,title:row.projections?.values?.title||row.title||'新对话',archived:hidden.has(row.sessionId),running:!!row.running,updatedAt:row.updatedAt})
  }
  return [...known,...folders.values()].map(({id,name,path,sessions})=>({id,name:name||path||'项目',path:path||'',sessions}))
}
async function projects(web){
  const signal=AbortSignal.timeout(12000)
  const [index,response]=await Promise.all([
    web.request('/__neko/workspaces',undefined,signal).catch(()=>({})),
    web.request('/api/session/list',{type:'client-request',rpcId:randomUUID(),method:'session/list',payload:{args:{_request:{}}}},signal)])
  valid(response?.result?.ok&&Array.isArray(response.result.value?.items))
  return groupProjects(index,response.result.value.items)
}
export async function directory({dir,client,lending,connect=connectNative,createWeb=harnessClient,run=command}){
  const file=join(dir,'favorites.json')
  const saved=JSON.parse(await readFile(file,'utf8').catch(e=>{if(e.code==='ENOENT')return '[]';throw e}))
  const favorites=new Map(saved.map(p=>{const f=favorite(p);return [f.id,f]}))
  const active=new Map()
  // Suggestions are scoped to the ID server. Keep only recent successful
  // relays, never persist discoveries or silently convert them into pins.
  let recentRelays=[]
  let queue=Promise.resolve(),closed=false
  function change(fn){
    const pending=queue.then(async()=>{
      const copy=new Map(favorites)
      const value=fn(copy)
      await mkdir(dir,{mode:0o700,recursive:true})
      const tmp=file+'.'+randomUUID()
      try{
        await writeFile(tmp,JSON.stringify([...copy.values()]),{flag:'wx',mode:0o600})
        await rename(tmp,file)
      }finally{await unlink(tmp).catch(()=>{})}
      favorites.clear()
      for(const [k,v] of copy)favorites.set(k,v)
      return value
    })
    queue=pending.catch(()=>{})
    return pending
  }
  function stored(p,profile){
    const prev=favorites.get(p.id)
    // An invitation or saved device owns its complete server configuration.
    // Never inherit relay overrides from an unrelated local sharing profile.
    const base=prev??(p.server&&p.key?{}:profile)
    const data=favorite({...base,...p,hostKey:p.hostKey||prev?.hostKey||''})
    const old=favorites.get(data.id)
    if(old?.hostKey&&data.hostKey&&old.hostKey!==data.hostKey)throw Object.assign(Error('Host key changed'),{code:'host_key_mismatch'})
    data.hostKey||=old?.hostKey||''
    if(!Object.hasOwn(p,'lend'))data.lend=old?.lend??[]
    if(prev&&prev.id!==data.id)throw Error('Create a new device to change its identity')
    return data
  }
  function select(id){
    const entry=id?active.get(id):active.size===1?[...active.values()][0]:null
    if(!entry)throw Error('Select a connected device')
    return entry
  }
  function drop(entry){
    if(active.get(entry.id)!==entry)return
    active.delete(entry.id)
    entry.abort.abort()
    if(entry.connecting)run({action:'cancel',connect_id:entry.attempt})
    entry.web?.close()
    if(entry.handle){run({action:'close',handle:entry.handle});entry.handle=null}
  }
  async function dial(p,profile,browser){
    const f=stored(p,profile)
    valid(!closed&&!active.has(f.id)&&active.size<32)
    const password=p.password??'',otp=p.otp||null
    valid(typeof password==='string'&&password.length<=1024&&(!otp||/^\d{6}$/.test(otp)))
    const e={id:f.id,peer:f.peer,name:f.name,attempt:randomInt(1,2**47),connecting:true,abort:new AbortController(),sessions:new Set()}
    active.set(e.id,e)
    try{
      await mkdir(dir,{recursive:true,mode:0o700})
      e.abort.signal.throwIfAborted()
      const native=await connect({...f,identity_path:client,connect_id:e.attempt,password,otp})
      e.handle=native.handle
      e.abort.signal.throwIfAborted()
      valid(native.hostKey&&(!f.hostKey||f.hostKey===native.hostKey))
      f.hostKey=publicKey(native.hostKey)
      const session=sessionFor(native)
      e.openLoan=session.open
      const web=await createWeb({session,browser})
      e.web=web
      e.abort.signal.throwIfAborted()
      if(favorites.has(f.id)||p.lend?.length){
        await change(map=>{
          const current=map.get(f.id)
          valid(!current?.hostKey||current.hostKey===native.hostKey)
          valid(!e.abort.signal.aborted)
          map.set(f.id,{...f,...current,hostKey:native.hostKey,lend:p.lend?f.lend:current.lend})
        })
      }
      e.abort.signal.throwIfAborted()
      Object.assign(e,{connecting:false,generation:randomUUID(),hostKey:native.hostKey,path:native.path,ipFamily:native.ipFamily,relay_server:native.relay_server})
      if(native.relay_server){
        const {key,server}=f,relay=native.relay_server
        recentRelays=[{key,server,relay},...recentRelays.filter(r=>r.key!==key||r.server!==server||r.relay!==relay)].slice(0,16)
      }
      if(favorites.get(f.id)?.lend.length)startLending(e)
      return {ok:true,id:e.id,hostKey:native.hostKey}
    }catch(error){
      if(active.get(e.id)===e)active.delete(e.id)
      e.abort.abort()
      e.web?.close()
      if(e.handle)run({action:'close',handle:e.handle})
      throw error
    }
  }
  function startLending(entry){
    entry.lender?.abort()
    const allowed=()=>favorites.get(entry.id)?.lend??[]
    if(!allowed().length)return
    const controller=entry.lender=new AbortController()
    const signal=AbortSignal.any([controller.signal,entry.abort.signal])
    const seen=new Set()
    async function serve(){
      let delay=1000
      while(!signal.aborted){
        const tools=lending.tools().filter(t=>allowed().includes(t.id))
        if(!tools.length){await wait(3000,undefined,{signal});continue}
        let socket,timer
        const calls=new Map(),approved=new Set()
        let reason='eof'
        const stop=()=>socket?.destroy()
        const withdraw=()=>{
          if(!socket.destroyed)socket.end('{"type":"stop"}\n',stop)
        }
        try{
          socket=await entry.openLoan()
          if(signal.aborted)return
          signal.addEventListener('abort',withdraw,{once:true})
          entry.stream=socket
          socket.write(loanHello)
          const send=frame=>writeLoan(socket,frame)
          send({type:'offer',name:'Harness',tools,sessions:[...entry.sessions]})
          timer=setInterval(()=>{
            if(JSON.stringify(lending.tools().filter(t=>allowed().includes(t.id)))!==JSON.stringify(tools))stop()
            else send({type:'ping'})
          },10000)
          await loanFrames(socket,msg=>{
            if(signal.aborted||msg.type==='pong')return
            if(msg.type==='status'){
              delay=1000
              approved.clear()
              for(const offer of msg.offers){
                if(['ready','waiting','blocked'].includes(offer.state))approved.add(offer.id)
              }
              if(msg.offers.length&&msg.offers.every(t=>t.state==='removed'))controller.abort()
              return
            }
            if(msg.type==='cancel'){calls.get(msg.id)?.abort();return}
            if(msg.type!=='call'||!approved.has(msg.tool)||!allowed().includes(msg.tool)||!tools.some(t=>t.id===msg.tool)||
                typeof msg.id!=='string'||msg.id.length>128||calls.size>=16||signal.aborted)throw Error('Invalid tool call')
            if(seen.has(msg.id))return
            if(seen.size>=65536){controller.abort();return}
            seen.add(msg.id)
            const task=new AbortController()
            calls.set(msg.id,task)
            const finish=data=>{
              calls.delete(msg.id)
              if(!task.signal.aborted&&!signal.aborted)send({type:'result',id:msg.id,...data})
            }
            lending.execute(msg.tool,msg.args,task.signal)
              .then(value=>finish({value}),()=>finish({error:'provider_failed'}))
          })
        }catch(error){
          if(error.code==='UNSUPPORTED_HOST'){
            console.warn('[NekoTunnel] lending requires an updated Host')
            return
          }
          reason=error.code==='ETIMEDOUT'?'idle_timeout':error.name
        }finally{
          signal.removeEventListener('abort',withdraw)
          if(entry.stream===socket)entry.stream=null
          for(const task of calls.values())task.abort()
          clearInterval(timer)
          stop()
        }
        if(signal.aborted)return
        console.warn('[NekoTunnel] lending stream:',reason,'retry='+delay+'ms')
        await wait(delay,undefined,{signal})
        delay=Math.min(delay*2,15000)
      }
    }
    serve().catch(()=>{if(!signal.aborted)console.warn('[NekoTunnel] lending stopped')})
  }
  function status(){
    const remotes=[]
    for(const e of active.values()){
      if(!e.connecting&&!run({action:'alive',handle:e.handle}).alive){drop(e);continue}
      const {id,name,peer,path,hostKey,connecting,ipFamily,relay_server}=e
      remotes.push({id,name,peer,path,connecting,hostKey,ipFamily,relay_server,generation:e.generation,origin:e.web?.origin,probe:e.web?.probe})
    }
    return {remotes,connecting:remotes.some(r=>r.connecting),remote:remotes.find(r=>!r.connecting),
      favorites:[...favorites.values()],recentRelays}
  }
  function live(p){
    const entry=active.get(p.id)
    if(!entry?.generation||entry.generation!==p.generation)throw Object.assign(Error('Device changed'),{code:'offline'})
    valid(typeof p.sessionId==='string'&&p.sessionId.length>0&&p.sessionId.length<=180)
    return entry
  }
  function follow(p,res){
    const entry=live(p)
    return followHistory(entry.web,p.sessionId,res,entry.abort.signal)
  }
  async function perform(p,profile,browser){
    switch(p.action){
      case 'favorite':{
        const f=stored(p,profile)
        const live=active.get(f.id)
        const previous=favorites.get(f.id)?.lend??[]
        if(live?.hostKey){
          valid(!f.hostKey||live.hostKey===f.hostKey)
          f.hostKey=live.hostKey
        }
        await change(map=>{
          const pinned=map.get(f.id)?.hostKey
          valid(!pinned||pinned===f.hostKey)
          map.set(f.id,f)
        })
        if(live&&!live.connecting){
          live.name=f.name
          if(JSON.stringify(previous)!==JSON.stringify(f.lend))startLending(live)
        }
        return {ok:true,id:f.id,favorite:f}
      }
      case 'unfavorite':
        if(active.has(p.id))drop(active.get(p.id))
        await change(map=>map.delete(p.id))
        return {ok:true}
      case 'connect':return dial(p,profile,browser)
      case 'close':drop(select(p.id));return {ok:true}
      case 'scope':case 'launch':{
        const entry=p.action==='scope'?live(p):select(p.id)
        if(p.generation&&p.generation!==entry.generation)throw Error('Device changed')
        if(p.action==='scope'){
          valid(typeof p.sessionId==='string'&&p.sessionId.length<=180)
          entry.sessions.add(p.sessionId)
          if(entry.sessions.size>128)entry.sessions.delete(entry.sessions.values().next().value)
          if(entry.stream)writeLoan(entry.stream,{type:'scope',sessions:[...entry.sessions]})
        }
        return p.action==='launch'?entry.web.launch(p):{ok:true}
      }
      case 'older':return olderHistory(live(p).web,p)
      case 'projects':return {ok:true,projects:await projects(select(p.id).web)}
      case 'remote':
        valid(['list','approve','deny'].includes(p.cmd))
        return run({action:'requests',handle:select(p.remoteId).handle,request:{cmd:p.cmd,id:p.id}})
      default:throw Error('Unknown device action')
    }
  }
  return {status,perform,follow,get busy(){return active.size>0},close(){
    closed=true
    for(const entry of active.values())drop(entry)
    return queue
  }}
}
