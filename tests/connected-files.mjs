import {connect} from '../sdk.mjs'
import {download,upload} from '../files.mjs'
import {stat} from 'node:fs/promises'
import assert from 'node:assert/strict'
const [config,peer,path,phase,route='auto']=process.argv.slice(2)
const session=await connect({config,peer,password:process.env.NEKO_PASSWORD,route,onStatus:console.error})
try{
  const file={name:'blob',path}
  if(phase==='stop'){
    await assert.rejects(download(session,{...file,onProgress:function({transferred}){
      if(transferred>=3*1048576)throw Error('intentional stop')
    }}),/intentional stop/)
    await assert.rejects(stat(path),{code:'ENOENT'})
    console.log('stopped after 3 MiB, destination unpublished')
  }else{
    const result=await download(session,file)
    console.log('received',JSON.stringify(result))
    if(phase==='resume')assert.equal(result.reused,3145728)
    const response=await upload(session,{name:'roundtrip',path})
    assert.equal(response.sha256,result.sha256)
    console.log('uploaded',JSON.stringify(response))
  }
}finally{await session.close()}
