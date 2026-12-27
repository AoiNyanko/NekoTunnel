const {existsSync,mkdirSync,readFileSync}=require('node:fs')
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
  function info(){
    if(!existsSync(config))return {setup:true}
    try{
      const identity=run('info')
      return {...identity,sample:sample(identity.public)?.peer}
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
  return {info,initialize,passwordFor,exportServer}
}
module.exports={profile,decodeServer}
