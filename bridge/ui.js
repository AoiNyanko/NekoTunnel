const $=selector=>document.querySelector(selector)
const form=$('#connect'),setup=$('#setup'),fields=form.elements
const submit=form.querySelector('button[type=submit]'),copy=$('#copy'),stopButton=$('#stop')
const progress=$('progress'),sessions=$('#sessions')
const bytes=n=>n<1048576?Math.ceil(n/1024)+' KiB':(n/1048576).toFixed(2)+' MiB'
let saved=[],samplePeer,harnessHost,showOwner=false,remoteId,ownerState,poll,revision=0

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
    [/Sharing belongs/,'该共享由其他进程启动，请在原应用中停止。'],
    [/Start Harness|Missing scoped/,'请先启动已配置 NekoTunnel 插件的 Harness。'],
    [/service refused|service unavailable/,'远端服务未启动或本机尚未获准使用。']
  ]
  show(friendly.find(([pattern])=>pattern.test(message))?.[1]??message.slice(0,120),true)
}
function setSaved(items){
  saved=items
  $('#savedPeers').replaceChildren(...items.map(id=>new Option(id,id)))
  credentials()
}
$('#favorite').onclick=async()=>{
  const peer=fields.peer.value
  const save=!saved.includes(peer)
  try{
    setSaved(await window.neko.saveDevice(peer,save))
    show(save?'已收藏设备 ID，未保存凭据。':'已移除收藏。')
  }catch(e){failure(e)}
}
function credentials(){
  $('#favorite').textContent=saved.includes(fields.peer.value)?'移除收藏':'收藏'
  $('#favorite').disabled=!fields.peer.checkValidity()||submit.disabled
  const match=samplePeer&&fields.peer.value===samplePeer
  $('#sample').hidden=!match
  if(!match)fields.sample.checked=false
  const useSample=fields.sample.checked
  if(useSample)fields.password.value=''
  $('#password').hidden=fields.password.disabled=useSample
  fields.password.required=false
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
  harnessHost=info.harnessHost
  $('nav').hidden=false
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
  setSaved(info.devices??[])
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
    show('本机身份已创建。可输入设备 ID 连接，需要绑定公钥时请复制给机主。')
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
  if(remoteId!==undefined&&!items.some(item=>item.id===remoteId))closeInbox()
  sessions.hidden=!items.length||showOwner
  sessions.replaceChildren(...items.map(({id,label,state})=>{
    const row=document.createElement('div'),title=document.createElement('b')
    const path=document.createElement('span'),close=document.createElement('button')
    const inbox=button('代批',()=>openInbox(id,label))
    title.textContent=label
    title.title=label
    path.textContent=state
    close.textContent='断开'
    close.setAttribute('aria-label','断开 '+label)
    close.onclick=()=>window.neko.disconnect(id)
    row.append(title,path,inbox,close)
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
  $('#incoming').disabled=true
  stopButton.hidden=false
  progress.hidden=true
  show(transfer?'等待选择文件…':'正在连接…')
  const inputs=[...form.querySelectorAll('input:not(:disabled),select,fieldset,button[type=submit],#favorite')]
  inputs.forEach(x=>x.disabled=true)
  try{
    const result=await window.neko.connect(data)
    if(result.cancelled)show(transfer?'已停止。重新选择相同文件可继续传输。':'已取消连接。')
    else if(transfer)show('校验通过 · '+bytes(result.size)+' · 复用 '+bytes(result.reused)+' · '+result.name)
    else show('')
  }catch(err){failure(err)}finally{
    progress.hidden=true
    $('#incoming').disabled=false
    stopButton.hidden=true
    inputs.forEach(x=>x.disabled=false)
    credentials()
  }
}

function button(label,action,style='quiet'){
  const node=document.createElement('button')
  node.type='button'
  node.className=style
  node.textContent=label
  node.onclick=action
  return node
}
function devices(node,items,online=false){
  const current=JSON.stringify(items.map(({age_secs,...item})=>item))
  if(node.dataset.version===current)return
  node.dataset.version=current
  node.replaceChildren()
  if(!items.length){
    const empty=document.createElement('small')
    empty.textContent=online?'暂无连接':'暂无请求'
    node.append(empty)
  }
  for(const item of items){
    const row=document.createElement('article'),title=document.createElement('b')
    title.textContent=(item.client_id||'未提供 ID')+'　'+item.services.join(' · ')
    const key=document.createElement('code')
    key.textContent=item.key
    const actions=document.createElement('div')
    actions.className='row'
    if(online){
      actions.append(button('断开设备',async()=>{
        if(confirm('结束当前连接？设备仍可按原授权重新登录。'))await manage('disconnect',item.session)
      },'danger'))
      actions.append(button(item.delegated?'撤销代批':'授权代批',async()=>{
        if(!item.delegated&&!confirm('仅在这次连接中，允许该设备为其他设备审批相同范围的服务？'))return
        await manage(item.delegated?'revoke':'delegate',item.session)
      }))
    }else{
      actions.append(button('拒绝',()=>manage('deny',item.id)),button('同意',()=>manage('approve',item.id),'accept'))
    }
    row.append(title,key,actions)
    node.append(row)
  }
}
let badgeTimer,badgeVersion=0
async function updateBadge(version){
  if(showOwner||!ownerState?.sharing)return
  try{
    const {pending}=await window.neko.manage({cmd:'list'})
    if(version===badgeVersion&&!showOwner)$('#incoming').textContent=pending.length?'待审批 · '+pending.length:'共享中'
  }catch{
    if(version===badgeVersion&&!showOwner)$('#incoming').textContent='检查共享状态'
    return
  }
  if(version===badgeVersion&&!showOwner&&ownerState?.sharing)badgeTimer=setTimeout(updateBadge,2400,version)
}
function renderOwner(state){
  ownerState={sharing:state.sharing}
  const {id,sharing,temp_password,root,sessions,pending}=state
  $('#hostId').textContent=id||'首次共享后生成'
  $('#incoming').textContent=sharing?'共享中'+(pending.length?' · '+pending.length:''):'共享本机'
  $('#toggleHost').textContent=sharing?'停止共享':harnessHost?'开始共享':'选择文件夹'
  $('#toggleHost').className=sharing?'danger':''
  $('#toggleHost').disabled=false
  $('#secret').textContent=sharing?temp_password||'':''
  $('#temporary').hidden=!sharing||!temp_password
  $('#sharedPath').textContent=sharing?root||'请核对设备 ID、公钥及服务后再同意。':''
  devices($('#requests'),pending)
  devices($('#clients'),sessions,true)
}
async function manage(cmd,id){
  clearTimeout(poll)
  const connection=remoteId,turn=++revision
  const panel=showOwner?$('#owner'):$('#delegated')
  const read=connection===undefined?'status':'list'
  const changing=cmd&&cmd!==read
  if(changing){
    panel.inert=true
    show(cmd==='start'?'正在准备共享…':'正在处理…')
  }
  try{
    if(changing)await window.neko.manage({cmd,id,connection})
    if(turn!==revision)return
    const result=await window.neko.manage({cmd:read,connection})
    if(turn!==revision)return
    if(connection===undefined)renderOwner(result)
    else devices($('#inbox'),result.pending)
    if(changing)show('')
    if(connection!==undefined||result.sharing)poll=setTimeout(()=>manage(),2400)
  }catch(e){
    if(turn!==revision)return
    if(connection!==undefined){
      devices($('#inbox'),[])
      show(/service refused|not delegated/.test(e.message)?'本次连接尚未获得代批权限，请机主授权后再试。':'读取或处理请求失败，请刷新后再试。',true)
    }else{
      if(!changing)renderOwner({sharing:false,pending:[],sessions:[]})
      failure(e)
    }
    if(changing)poll=setTimeout(()=>manage(),700)
  }finally{
    if(changing)panel.inert=false
  }
}
function closeInbox(){
  clearTimeout(poll)
  revision++
  remoteId=undefined
  $('#delegated').hidden=true
  devices($('#inbox'),[])
}
function openInbox(id,label){
  closeInbox()
  remoteId=id
  $('#remoteTitle').textContent='代批 · '+label
  $('#delegated').hidden=false
  $('#delegated').scrollIntoView({block:'end'})
  show('')
  void manage()
}
$('#dismiss').onclick=()=>{closeInbox();show('')}
$('#outgoing').onclick=()=>setOwner(false)
$('#incoming').onclick=()=>setOwner(true)
$('#refreshPassword').onclick=()=>manage('refresh')
$('#toggleHost').onclick=()=>manage(ownerState?.sharing?'stop':'start')
function setOwner(selected){
  if($('#owner').inert)return
  badgeVersion++
  clearTimeout(badgeTimer)
  closeInbox()
  showOwner=selected
  $('#outgoing').setAttribute('aria-pressed',String(!selected))
  $('#incoming').setAttribute('aria-pressed',String(selected))
  form.hidden=selected
  $('#owner').hidden=!selected
  sessions.hidden=selected||!sessions.childElementCount
  show('')
  if(!selected){
    $('#secret').textContent=''
    $('#temporary').hidden=true
    $('#sharedPath').textContent=''
    devices($('#requests'),[])
    devices($('#clients'),[],true)
    void updateBadge(badgeVersion)
    mode()
    return
  }
  $('h1').textContent=harnessHost?'共享 Harness 实例':'只读共享文件夹'
  $('p').textContent=harnessHost?'获准的设备可执行命令、修改文件并回答工具审批。':'仅开放所选文件夹内的文件。设备可用临时密码连接，或留空请求批准。'
  $('#toggleHost').disabled=true
  void manage()
}
