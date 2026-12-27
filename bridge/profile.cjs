const {existsSync,mkdirSync,readFileSync,writeFileSync,renameSync,rmSync}=require('node:fs')
const {createHash,randomUUID}=require('node:crypto')
const {dirname,join}=require('node:path')
const {execFileSync}=require('node:child_process')

// The runtime creates the identity with create_new. Never replace a user's profile.
function decodeServer(raw){
  const value=raw.trim().replace(/^config=/,'').trim()
  const obj=JSON.parse(value.startsWith('{')?value:Buffer.from([...value].reverse().join(''),'base64url').toString('utf8'))
  const endpoint=(value,port)=>{
    const v=value.trim()
    const m=/^([A-Za-z0-9][A-Za-z0-9.-]*|\[[a-fA-F0-9:.]+\])(?::(\d{1,5}))?$/.exec(v)
    if(!m&&require('node:net').isIPv6(v))return '['+v+']:'+port
    if(!m||(m[1].startsWith('[')&&!require('node:net').isIPv6(m[1].slice(1,-1))))throw Error('请核对服务器地址')
    const n=Number(m[2]??port)
    if(n<1||n>65535)throw Error('无效的端口')
    return m[1]+':'+n
  }
  const server=endpoint(obj.host,21116)
  const i=server.lastIndexOf(':')
  const relay=obj.relay?.trim()?endpoint(obj.relay,21117):endpoint(server.slice(0,i),Number(server.slice(i+1))+1)
  const key=obj.key.trim()
  if(!/^[A-Za-z0-9+/]{43}=$/.test(key)||Buffer.from(key,'base64').toString('base64')!==key)throw Error('请核对 hbbs 公钥')
  const api=obj.api?.trim()??''
  if(api&&(!/^https?:\/\/[^/\s]+/i.test(api)||/[\s@?#\\]/.test(api)))throw Error('请核对 API 地址')
  return {server,relay,key,api}
}

function profile({config,bin,safeStorage}){
  const run=(...args)=>JSON.parse(execFileSync(bin,['-c',config,...args],{
    encoding:'utf8',stdio:['ignore','pipe','pipe'],windowsHide:true,timeout:5000}))
  function initialize(data){
    const {server,relay,key,api}=decodeServer(JSON.stringify({host:data.server,relay:data.relay,key:data.key,api:data.api}))
    mkdirSync(dirname(config),{recursive:true,mode:0o700})
    try{run('init','--server',server,'--relay',relay,'--key',key,'--api-server',api)}
    catch{throw Error('无法创建身份，请检查文件权限或已有配置。')}
  }
  // A separately provisioned test account is bound to this controller and host.
  // Passwords entered in the launcher are never saved.
  function sample(controller){
    if(process.platform!=='win32')return
    const file=join(dirname(config),'sample.bin')
    if(!existsSync(file)||!safeStorage.isEncryptionAvailable())return
    try{
      const data=JSON.parse(safeStorage.decryptString(readFileSync(file)))
      if(data.controller===controller&&/^\d{6,20}$/.test(data.peer)&&data.password)return data
    }catch{/* A copied or expired Windows profile still supports manual login. */}
  }
  // Favorites are opt-in device IDs, separated by controller and server.
  // Never store credentials, live session handles or paths from the renderer.
  function favorites(identity,change){
    const scope=createHash('sha256').update(identity.public).update(exportServer()).digest('hex')
    const dir=join(dirname(config),'devices')
    const file=join(dir,scope+'.json')
    const valid=id=>typeof id==='string'&&/^[A-Za-z0-9_-]{1,64}$/.test(id)
    const saved=existsSync(file)?JSON.parse(readFileSync(file,'utf8')):[]
    if(!Array.isArray(saved)||saved.length>100||!saved.every(valid))throw Error('请检查本机收藏列表。')
    if(change===undefined)return saved
    const {peer,save}=change
    if(!valid(peer)||typeof save!=='boolean')throw Error('请检查设备 ID。')
    const ids=saved.filter(id=>id!==peer)
    if(save)ids.unshift(peer)
    if(ids.length>100)throw Error('最多收藏 100 个设备。')
    mkdirSync(dir,{recursive:true,mode:0o700})
    const temp=file+'.'+randomUUID()
    try{
      writeFileSync(temp,JSON.stringify(ids),{mode:0o600,flag:'wx'})
      renameSync(temp,file)
    }finally{rmSync(temp,{force:true})}
    return ids
  }
  function info(){
    if(!existsSync(config))return {setup:true}
    try{
      const identity=run('info')
      let devices=[]
      try{devices=favorites(identity)}catch{/* A damaged favorites file must not prevent login. */}
      return {...identity,devices,sample:sample(identity.public)?.peer}
    }catch{throw Error('无法读取控制端身份，请检查配置和运行时。')}
  }
  function passwordFor(peer){
    const data=sample(run('info').public)
    if(!data||data.peer!==peer)throw Error('此设备没有可用的样例凭据。')
    return data.password
  }
  function exportServer(){
    try{return execFileSync(bin,['-c',config,'export-server'],{encoding:'utf8',windowsHide:true,timeout:5000,stdio:['ignore','pipe','pipe']}).trim()}
    catch{throw Error('无法导出，请检查运行时版本和服务器配置。')}
  }
  return {info,initialize,passwordFor,exportServer,saveDevice:change=>favorites(run('info'),change)}
}
module.exports={profile,decodeServer}
