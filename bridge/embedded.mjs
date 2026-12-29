// Host-only Node-API binding. No shell, child daemon, or executable lookup.
import { createRequire } from 'node:module'
import { existsSync } from 'node:fs'
import { mkdir, readFile } from 'node:fs/promises'
import { randomUUID } from 'node:crypto'
import { dirname, join, resolve } from 'node:path'
import { homedir } from 'node:os'
import { fileURLToPath } from 'node:url'
import { setTimeout as delay } from 'node:timers/promises'
import { serverConfig } from './network.mjs'

const single = fileURLToPath(new URL('../bin/nekotunnel.node', import.meta.url))
const nativePath = existsSync(single) ? single :
  fileURLToPath(new URL('../bin/'+process.platform+'-'+process.arch+'.node', import.meta.url))
const require = createRequire(import.meta.url)
export const hasEmbedded = () => existsSync(nativePath)
export async function connectNative(params) {
  const rules = params.relay_mode || params.relay_rules?.length || (params.relay_protocol && params.relay_protocol !== 'auto')
  if (params.hostKey || rules) {
    const caps = command({action:'capabilities'})
    if ((params.hostKey && !caps.pin) || (rules && !caps.relay_rules)) throw Error('A newer NekoTunnel runtime is required')
  }
  const reply = await require(nativePath).connectHarness(JSON.stringify(params))
  const result = JSON.parse(reply)
  if (!result.ok) throw Object.assign(Error('Connection failed'),{code:result.code})
  return result
}

export function command(params) {
  const result = JSON.parse(require(nativePath).hostCommand(JSON.stringify(params)))
  if (!result.ok) throw Error(result.error || 'Host command failed')
  return result
}

// Installing the plugin must never advertise an unconfigured device.
export async function configuredHost() {
  if (process.env.NEKO_CONFIG) return resolve(process.env.NEKO_CONFIG)
  const dir = resolve(process.env.DSH_HOME || join(homedir(), '.dsh'), 'nekotunnel')
  const config = join(dir, 'host.json')
  const servers = join(dir, 'server.txt')
  if (!existsSync(config)) {
    if (!existsSync(servers)) return
    await provisionHost(config, (await readFile(servers, 'utf8')).trim())
  }
  return config
}

export async function provisionHost(config, server) {
  if (typeof server !== 'string') server = JSON.stringify(serverConfig(server))
  config = resolve(config)
  const dir = dirname(config)
  await mkdir(dir, {recursive:true, mode:0o700})
  const endpoint = process.platform === 'win32' ? '\\\\.\\pipe\\neko-harness-' + randomUUID() : join(dir,'harness.sock')
  if (process.platform !== 'win32' && Buffer.byteLength(endpoint) > 103) throw Error('Choose a shorter profile path')
  return command({action:'prepare', config, server_config:server, endpoint:existsSync(config)?undefined:endpoint})
}

export async function embeddedHost({config, signal, timeout=45000}) {
  signal?.throwIfAborted()
  const {handle} = command({action:'start',config:resolve(config)})
  let stopped = false, finish, timer
  const done = new Promise(resolve => { finish=resolve })
  const close = () => {
    if (stopped) return done
    stopped=true
    clearInterval(timer)
    signal?.removeEventListener('abort', close)
    try {command({action:'stop',handle})} finally {finish()}
    return done
  }
  signal?.addEventListener('abort',close,{once:true})
  const check=()=>command({action:'ready',handle}).registered
  try {
    const deadline=Date.now()+timeout
    while (!check()) {
      if (Date.now() >= deadline) throw Error('Registration timed out')
      await delay(120,undefined,{signal})
    }
    timer=setInterval(()=>{try{check()}catch{close()}},2000)
    timer.unref()
    return {close,done,admin:request=>command({action:'admin',handle,request})}
  } catch(error) {close();throw error}
}

export function attachedHost(config){
  return command({action:'attached',config}).attached
}
