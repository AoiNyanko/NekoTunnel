import {spawn} from 'node:child_process'
import {createInterface} from 'node:readline'
import {fileURLToPath} from 'node:url'
import {resolve} from 'node:path'
import {logText} from '../sdk.mjs'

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
const fail=(...messages)=>console.error('[NekoTunnel] [ERROR] Harness · '+logText(...messages))
const timer=setTimeout(()=>{fail('Plugin startup timed out.','插件启动超时','プラグインの起動がタイムアウトしました。','플러그인 시작 시간이 초과되었습니다.');stop()},60000)
child.once('error',()=>{process.exitCode=1})
child.once('close',code=>{
  clearTimeout(timer)
  if(!ready&&!stopping)fail('Startup failed. Check the Harness profile and service configuration.',
    '启动失败，请检查 Harness 配置和服务设置','起動できません。Harness のプロファイルとサービス設定を確認してください。',
    '시작할 수 없습니다. Harness 프로필과 서비스 설정을 확인하세요.')
  process.exitCode=ready&&stopping?0:code||1
})
for(const input of [child.stdout,child.stderr]){
  createInterface({input}).on('line',line=>{
    // Never expose DSH's login URL, credential, or other Host output.
    if(line==='READY NekoTunnel'){ready=true;clearTimeout(timer);console.log('READY harness')}
    if(line.startsWith('[NekoTunnel] failed:')||line==='[NekoTunnel] runtime stopped'){
      fail('The host is unavailable.','被控端不可用','ホストを利用できません。','호스트를 사용할 수 없습니다.')
      stop()
    }
  })
}
