// Read-only route diagnostics against a disposable echo + Harness host.
// Only stage, timings and error classes are recorded, never addresses or IDs.
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import {performance} from 'node:perf_hooks'
import {randomUUID} from 'node:crypto'
import {runtimePath,connect} from '../sdk.mjs'
import {harnessClient} from '../bridge/harness.mjs'

const [config,peer,...routes]=process.argv.slice(2)
const password=process.env.NEKO_PASSWORD
if(!config||!peer||!password)throw Error('routes.mjs CONFIG PEER [tcp direct relay ...], requires NEKO_PASSWORD')
delete process.env.NEKO_PASSWORD
for(const route of routes.length?routes:['tcp','direct','relay']){
  const start=performance.now()
  const elapsed=()=>Math.round(performance.now()-start)
  const row={route}
  let stage='connect',link,web
  try{
    const status=line=>{
      const path=/authenticated path=([\w-]+)/.exec(line)?.[1]
      if(path){row.path=path;row.login_ms=elapsed()}
    }
    if(route==='tcp'){
      const child=spawn(runtimePath(),['-c',config,'check',peer,'--route',route],{windowsHide:true,timeout:50000})
      child.stdin.end(password+'\n')
      child.stdout.resume()
      let error=''
      child.stderr.on('data',b=>error+=b)
      const [code]=await once(child,'exit')
      status(error)
      if(code!==0)throw Error(error)
    }else{
      link=await connect({config,peer,password,route,onStatus:status})
      stage='echo'
      const s=await link.open('echo')
      const reply=once(s,'data',{signal:AbortSignal.timeout(10000)})
      s.resume()
      s.write('ping')
      if((await reply)[0].toString()!=='ping')throw Error('echo mismatch')
      s.destroy()
      row.echo_ms=elapsed()
      stage='harness'
      web=await harnessClient({session:link})
      const call=async()=>{
        const before=performance.now()
        const res=await fetch(web.origin+'/api/session/list',{method:'POST',signal:AbortSignal.timeout(15000),
          headers:{cookie:web.name+'='+web.secret,'content-type':'application/json'},
          body:JSON.stringify({type:'client-request',rpcId:randomUUID(),method:'session/list',payload:{args:{_request:{}}}})})
        if(!res.ok||!(await res.json()).result?.ok)throw Error('RPC rejected')
        return Math.round(performance.now()-before)
      }
      row.first_rpc_ms=await call()
      stage='burst'
      const calls=await Promise.allSettled(Array.from({length:32},call))
      const times=calls.filter(r=>r.status==='fulfilled').map(r=>r.value).sort((a,b)=>a-b)
      row.success=times.length
      row.p95_ms=times[Math.floor(times.length*.95)]
      if(times.length!==32)throw Error('incomplete burst')
    }
    row.ok=true
  }catch(e){
    row.ok=false
    row.stage=stage
    row.error=/Failed to connect to .*deadline has elapsed/.test(e.message)?'tcp_connect_deadline':
      /timeout|timed out|deadline/i.test(e.message)?'timeout':e.name
  }finally{
    web?.close()
    await link?.close()
    row.total_ms=elapsed()
    console.log(JSON.stringify(row))
  }
}
