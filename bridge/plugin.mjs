// Cordis Host plugin for both dsh web and the already running Desktop Host.
import {readFile} from 'node:fs/promises'
import {existsSync} from 'node:fs'
import {registerHarness,peerProvider} from './harness.mjs'
import {embeddedHost,configuredHost,attachedHost,hasEmbedded} from './embedded.mjs'
import {serve,logText} from '../sdk.mjs'
import {existingHost} from './desktop.mjs'

export const name='neko-tunnel'
// 0.4 Cordis normalizes the 0.3 spelling to connection:authentication.
export const inject=['webServer','connection','connection.authentication']

export async function apply(ctx){
  if (ctx.webServer && hasEmbedded() && !process.env.NEKO_CONFIG && !process.env.NEKO_EXTERNAL_RUNTIME &&
      !process.env.NEKO_DESKTOP_BRIDGE && !process.env.NEKO_SERVICE) {
    const {installSettings}=await import('./settings.mjs')
    return installSettings(ctx)
  }
  const config=await configuredHost()
  const service=process.env.NEKO_SERVICE??'harness'
  if(!config)return // A newly installed, unconfigured bundle remains dormant.
  if(!hasEmbedded() && !process.env.NEKO_RUNTIME && !process.env.NEKO_EXTERNAL_RUNTIME &&
     !process.env.NEKO_DESKTOP_BRIDGE && existsSync(new URL('../bin/linux-x64.node',import.meta.url)))throw Error('Unsupported platform')
  const ipc=JSON.parse(await readFile(config,'utf8')).services[service]
  if(!ipc?.startsWith('scoped:'))throw Error('Expected a scoped Harness IPC service')
  const provider=peerProvider(ctx,{webRoot:process.env.NEKO_WEB_ROOT})
  let bridge,runtime,stopped=false
  const close=async()=>{
    if(stopped)return
    stopped=true
    await runtime?.close()
    try{await bridge?.close()}finally{await provider.close()}
  }
  try{
    bridge=await registerHarness({ipc,provider})
    // Desktop only binds its private endpoint. Sharing starts explicitly from
    // the trusted main process, and stopping it must leave this Host running.
    if(!process.env.NEKO_EXTERNAL_RUNTIME&&!process.env.NEKO_DESKTOP_BRIDGE&&
       !(hasEmbedded()?attachedHost(config):await existingHost(config))){
      runtime=hasEmbedded()?await embeddedHost({config}):await serve({config,onStatus:line=>{
        // Never forward raw child errors, approval identifiers or launch URLs.
        if(/^\[NekoTunnel\] \[(INFO|WARN|ERROR|DEBUG)\] /.test(line))console.error(line)
      }})
      runtime.done.then(()=>{if(!stopped){console.error('[NekoTunnel] runtime stopped');void close()}})
    }
    ctx.effect(()=>close,'NekoTunnel: stop local bridge')
    // bridge/host.mjs consumes these exact startup and shutdown markers.
    console.log('READY NekoTunnel')
  }catch(error){
    await close()
    console.error('[NekoTunnel] failed:',logText(
      'Could not start sharing. Check the device configuration and local endpoint.',
      '无法启动共享，请检查设备配置和本机通信端点',
      '共有を開始できません。端末設定とローカルの通信先を確認してください。',
      '공유를 시작할 수 없습니다. 기기 설정과 로컬 통신 주소를 확인하세요.'))
    throw error
  }
}
