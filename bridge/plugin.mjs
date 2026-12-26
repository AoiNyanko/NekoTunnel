// Cordis plugin for the normal DSH web profile. Use the official web carrier
// to preserve the Host's Peer lifecycle, Typert, approvals and resource routes.
import {readFile} from 'node:fs/promises'
import {registerHarness} from './harness.mjs'
import {serve} from '../sdk.mjs'

export const name='neko-tunnel'
export const inject=['webServer','typertGateway']

export function apply(ctx) {
  const config=process.env.NEKO_CONFIG
  const service=process.env.NEKO_SERVICE??'harness'
  if(!config)throw Error('NekoTunnel requires NEKO_CONFIG')
  let start
  let stopped=false
  async function run(entries){
    const login=entries.find(x=>x.label==='dsh web'&&x.open)
    if(!login)throw Error('Enable the DSH web authentication-token plugin')
    const ipc=JSON.parse(await readFile(config,'utf8')).services[service]
    if(!ipc?.startsWith('scoped:'))throw Error('Expected a scoped Harness IPC service')
    const bridge=await registerHarness({ipc,launchUrl:login.url})
    let runtime
    try{
      if(!process.env.NEKO_EXTERNAL_RUNTIME){
        runtime=await serve({config,onStatus:line=>console.error('[NekoTunnel]',line)})
        runtime.done.then(()=>{if(!stopped){console.error('[NekoTunnel] runtime stopped');void bridge.close()}})
      }
      if(!stopped)console.log('READY NekoTunnel')
      return async()=>{await runtime?.close();await bridge.close()}
    }catch(e){await bridge.close();throw e}
  }
  // After all auth providers have contributed their URLs, keep the selected
  // URL entirely in the host. No launch URL or DSH cookie crosses the tunnel.
  ctx.on('webserver/entry-url',(_base,entries)=>{
    queueMicrotask(()=>{
      if(stopped||start)return
      start=run(entries)
      start.catch(e=>console.error('[NekoTunnel] failed:',e.code??e.name))
    })
  })
  ctx.effect(()=>async()=>{
    stopped=true
    const close=await start?.catch(()=>undefined)
    await close?.()
  },'NekoTunnel: stop local bridge')
}
