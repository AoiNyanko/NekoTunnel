const $=selector=>document.querySelector(selector)
const form=$('#connect'),setup=$('#setup'),fields=form.elements
const submit=form.querySelector('button'),copy=$('#copy'),stopButton=$('#stop')
const progress=$('progress'),sessions=$('#sessions')
const bytes=n=>n<1048576?Math.ceil(n/1024)+' KiB':(n/1048576).toFixed(2)+' MiB'
let samplePeer

function show(text,error=false){
  $('#status').textContent=text
  $('#status').className=error?'error':''
}
function failure(e){
  const message=e.message.split('Error: ').pop()
  const friendly=[
    [/login refused|peer closed|login rate limit/i,'登录未通过。请核对访问密码、动态验证码和本机公钥授权。'],
    [/does not support NekoTunnel|split keys required/,'对端不支持 NekoTunnel，请使用无头节点的设备 ID。'],
    [/no signed peer|missing relay identity|rendezvous/,'未能联系设备。请检查主机是否在线、ID 及服务器配置。'],
    [/signature|identity mismatch|invalid challenge/,'设备身份验证失败，连接已关闭。'],
    [/deadline|timed out|timeout|direct unavailable/i,'连接超时或无法直连。请检查网络，或尝试仅中继。'],
    [/destination already exists/,'目标文件已存在，请另选文件名。'],
    [/expected one public file name/,'请输入单个文件名，不含路径或保留字符。'],
    [/remote transfer refused/,'远端拒绝传输，请检查文件名、共享目录和写入权限。'],
    [/service refused|service unavailable/,'远端服务未启动或本机尚未获准使用。']
  ]
  show(friendly.find(([pattern])=>pattern.test(message))?.[1]??message.slice(0,120),true)
}
function credentials(){
  const match=samplePeer&&fields.peer.value===samplePeer
  $('#sample').hidden=!match
  if(!match)fields.sample.checked=false
  const useSample=fields.sample.checked
  if(useSample)fields.password.value=''
  $('#password').hidden=fields.password.disabled=useSample
  fields.password.required=!useSample
}
function mode(){
  const files=fields.client.value==='files',get=fields.direction.value==='get'
  document.body.classList.toggle('transfer',files)
  $('#files').hidden=!files
  $('h1').textContent=files?'传输文件':'连接远程工作区'
  $('p').textContent=files?'支持分块续传和 SHA-256 校验，不覆盖已有文件。':'在独立窗口中打开远端的项目、会话和终端。'
  fields.namedItem('name').required=files&&get
  fields.namedItem('name').placeholder=get?'共享目录内的文件名':'留空沿用本机文件名'
  submit.textContent=files?(get?'选择保存位置并下载':'选择本机文件并上传'):'连接工作区　→'
  progress.hidden=true
  show('')
}
function initialize(info){
  form.hidden=!!info.setup
  setup.hidden=!info.setup
  if(info.setup){
    $('h1').textContent='配置连接服务器'
    $('p').textContent='使用可信的 RustDesk 服务器创建独立身份，无需修改普通客户端。'
    setup.elements.server.focus()
    return
  }
  mode()
  $('#device').textContent='本机 ID  '+info.id
  $('#device').title='NekoTunnel '+info.version
  $('#go').disabled=!info.hasGo
  submit.disabled=copy.disabled=$('#share').disabled=false
  samplePeer=info.sample
  if(samplePeer){
    fields.peer.value=samplePeer
    fields.sample.checked=true
  }
  credentials()
  copy.onclick=async()=>{
    try{await navigator.clipboard.writeText(info.public);show('已复制控制端公钥，按需在主机绑定。')}
    catch{show('无法写入剪贴板。',true)}
  }
}
$('#paste').onclick=async()=>{
  try{
    const config=await window.neko.parseServer(await navigator.clipboard.readText())
    for(const [k,v] of Object.entries(config))setup.elements[k].value=v
    show('已填入服务器配置，请核对地址与公钥后创建身份。')
  }catch(e){failure(e)}
}
$('#share').onclick=async()=>{
  try{
    await navigator.clipboard.writeText(await window.neko.exportServer())
    show('已复制 RustDesk 服务器配置，不含设备口令和身份。')
  }catch(e){failure(e)}
}
setup.onsubmit=async event=>{
  event.preventDefault()
  const values=Object.fromEntries(new FormData(setup))
  for(const key in values)values[key]=values[key].trim()
  try{
    initialize(await window.neko.init(values))
    show('本机身份已创建。请复制公钥并在远端授权。')
  }catch(e){failure(e)}
}
form.querySelector('fieldset').onchange=fields.direction.onchange=mode
fields.peer.oninput=fields.sample.onchange=credentials
stopButton.onclick=()=>window.neko.cancel()
window.neko.onProgress(({completed,size})=>{
  progress.hidden=false
  progress.value=size?completed/size:1
  show(completed===size?'正在核对文件摘要…':bytes(completed)+' / '+bytes(size))
})
window.neko.onSessions(items=>{
  sessions.hidden=!items.length
  sessions.replaceChildren(...items.map(({id,label,state})=>{
    const row=document.createElement('div'),title=document.createElement('b')
    const path=document.createElement('span'),close=document.createElement('button')
    title.textContent=label
    title.title=label
    path.textContent=state
    close.textContent='断开'
    close.setAttribute('aria-label','断开 '+label)
    close.onclick=()=>window.neko.disconnect(id)
    row.append(title,path,close)
    return row
  }))
})
window.neko.onStatus(show)
window.neko.info().then(initialize).catch(failure)
form.onsubmit=async e=>{
  e.preventDefault()
  if(submit.disabled)return
  const data=Object.fromEntries(new FormData(form))
  fields.password.value=fields.otp.value=''
  const transfer=data.client==='files'
  stopButton.hidden=false
  progress.hidden=true
  show(transfer?'等待选择文件…':'正在连接…')
  const inputs=[...form.querySelectorAll('input:not(:disabled),select,fieldset,button[type=submit]')]
  inputs.forEach(x=>x.disabled=true)
  try{
    const result=await window.neko.connect(data)
    if(result.cancelled)show(transfer?'已停止。重新选择相同文件可继续传输。':'已取消连接。')
    else if(transfer)show('校验通过 · '+bytes(result.size)+' · 复用 '+bytes(result.reused)+' · '+result.name)
    else show('')
  }catch(err){failure(err)}finally{
    progress.hidden=true
    stopButton.hidden=true
    inputs.forEach(x=>x.disabled=false)
    credentials()
  }
}
