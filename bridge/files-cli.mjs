import {attach} from '../sdk.mjs'
import {registerFiles,download,upload} from '../files.mjs'
const [op,ipc,one,two,service='files.v2']=process.argv.slice(2)
if(op==='serve'&&one){
  const host=await registerFiles({ipc,root:one,allowUpload:two==='--allow-upload'})
  console.log('READY files.v2')
  for(const sig of ['SIGINT','SIGTERM'])process.once(sig,()=>host.close())
}else if(['get','put'].includes(op)&&two){
  const result=await (op==='get'?download:upload)(attach(ipc),{name:one,path:two,service})
  console.log(JSON.stringify(result))
}else{
  console.error('serve IPC ROOT [--allow-upload] | get|put IPC REMOTE_NAME LOCAL_PATH [SERVICE]')
  process.exitCode=2
}
