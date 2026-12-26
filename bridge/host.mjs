import {spawn} from 'node:child_process'
import {createInterface} from 'node:readline'
import {fileURLToPath} from 'node:url'
import {resolve} from 'node:path'

const [config,cli,service='harness']=process.argv.slice(2)
if(!config||!cli)throw Error('node host.mjs CONFIG DSH_BIN_JS [SERVICE]')
const patch=fileURLToPath(new URL('./cordis.patch.yml',import.meta.url))
const env={...process.env,NEKO_CONFIG:resolve(config),NEKO_SERVICE:service}
delete env.NEKO_PASSWORD
delete env.NEKO_OTP
const child=spawn(process.execPath,[resolve(cli),'web','--patch',patch,'--host','127.0.0.1','--port','0','--no-open'],
  {stdio:['ignore','pipe','pipe'],windowsHide:true,env})
let ready=false
let stopping=false
function stop(){
  if(stopping)return
  stopping=true
  child.kill('SIGTERM')
  setTimeout(()=>child.kill('SIGKILL'),8000).unref()
}
for(const name of ['SIGINT','SIGTERM'])process.on(name,stop)
const timer=setTimeout(()=>{console.error('Harness plugin startup timeout');stop()},60000)
child.once('error',e=>{console.error(e.code);process.exitCode=1})
child.once('close',code=>{
  clearTimeout(timer)
  if(!ready)console.error('Harness failed to start. Check the DSH build, profile and service configuration.')
  process.exitCode=ready&&stopping?0:code||1
})
for(const input of [child.stdout,child.stderr]){
  createInterface({input}).on('line',line=>{
    // Never expose DSH's login URL, credential, or other Host output.
    if(line==='READY NekoTunnel'){ready=true;clearTimeout(timer);console.log('READY harness')}
    if(line.startsWith('[NekoTunnel] failed:')||line==='[NekoTunnel] runtime stopped'){
      console.error('NekoTunnel host unavailable')
      stop()
    }
  })
}
