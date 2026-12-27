import {connect} from '../sdk.mjs'
import {harnessClient} from '../bridge/harness.mjs'
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import {createInterface} from 'node:readline'
import {managed} from '../bridge/managed.mjs'

const [config,peer,dart,packages,...modes]=process.argv.slice(2)
if(process.env.NEKO_SANDBOX_TASK!=='approvals'||!packages||!modes.length||modes.some(v=>!['allow','reject','race','cancel','recover'].includes(v)))throw Error('Use isolated approval fixture only')
const sessions=[],web=[]
let observer
try{
  for(const route of ['direct','relay']){
    const options={config,peer,route,password:process.env.NEKO_PASSWORD,onStatus:console.error}
    const link=route==='direct'?await connect(options):await managed(options,async opts=>observer=await connect(opts))
    sessions.push(link)
    const {origin,name,secret}=await harnessClient({session:link})
    web.push(JSON.stringify({peer,origin,name,secret}))
  }
  const env={...process.env,NEKO_BRIDGE:web[0],NEKO_OBSERVER:web[1]}
  delete env.NEKO_PASSWORD
  delete env.NEKO_OTP
  const p=spawn(dart,['--packages='+packages,'tests/approvals.dart',...modes],{env,stdio:['ignore','pipe','inherit'],windowsHide:true,timeout:150000})
  createInterface({input:p.stdout}).on('line',line=>{
    console.log(line)
    if(line==='DROP observer'&&modes.includes('recover'))void observer.close()
  })
  process.exitCode=(await once(p,'exit'))[0]??1
}finally{await Promise.all(sessions.map(s=>s.close()))}
