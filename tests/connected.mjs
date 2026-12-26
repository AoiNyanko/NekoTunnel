import {connect} from '../sdk.mjs'
import {harnessClient} from '../bridge/harness.mjs'
import {randomUUID} from 'node:crypto'
import {once} from 'node:events'
import {spawn} from 'node:child_process'
import assert from 'node:assert/strict'
const [config,peer,route='auto',...cmd]=process.argv.slice(2)
const session=await connect({config,peer,route,password:process.env.NEKO_PASSWORD,otp:process.env.NEKO_OTP,onStatus:console.error})
try{
 const sock=await session.open('echo')
 const echo=once(sock,'data')
 sock.resume();sock.write('ping')
 assert.equal((await echo)[0].toString(),'ping')
 sock.destroy()
 console.log('IPC echo OK')
 const web=await harnessClient({session})
 try{
   const headers={cookie:web.name+'='+web.secret}
   const get=(path,init)=>fetch(web.origin+path,{signal:AbortSignal.timeout(15000),headers,...init})
   assert.equal((await get('/',{headers:{}})).status,403)
   const main=await get('/')
   console.log('Harness UI',main.status,(await main.text()).length)
   assert.equal(main.status,200)
   async function rpc(method,args){
     const res=await get('/api/'+method,{method:'POST',headers:{...headers,'content-type':'application/json'},body:JSON.stringify({type:'client-request',rpcId:randomUUID(),method,payload:{args}})})
     if(!res.ok)throw Error('RPC HTTP '+res.status)
     const {result}=await res.json()
     if(!result.ok)throw Error(result.error?.code+' '+result.error?.message)
     return result.value
   }
   await rpc('session/list',{_request:{}})
   console.log('session/list OK')
   if(process.env.NEKO_BURST){
     const results=await Promise.allSettled(Array.from({length:32},()=>rpc('session/list',{_request:{}})))
     const failures=results.filter(x=>x.status==='rejected')
     console.log('32 simultaneous calls, failures:',failures.length,failures[0]?.reason?.message??'')
     assert.equal(failures.length,0)
   }
   if(cmd.length){
     const env={...process.env,NEKO_BRIDGE:JSON.stringify({origin:web.origin,name:web.name,secret:web.secret,peer})}
     delete env.NEKO_PASSWORD;delete env.NEKO_OTP
     const p=spawn(cmd[0],cmd.slice(1),{env,stdio:'inherit',windowsHide:true})
     process.exitCode=(await once(p,'exit'))[0]??1
   }
 } finally {web.close()}
}finally{await session.close()}
