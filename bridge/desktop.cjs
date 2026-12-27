const {app,BrowserWindow,ipcMain,dialog,safeStorage}=require('electron')
const {spawn}=require('node:child_process')
const {existsSync,mkdirSync}=require('node:fs')
const {join,resolve,basename,dirname}=require('node:path')
const {once}=require('node:events')
const {harnessWindow}=require('./window.cjs')
const config=resolve(process.env.NEKO_CONFIG??join(process.env.LOCALAPPDATA??app.getPath('userData'),'NekoTunnel','client.json'))
const go=process.env.NEKO_GO??join(__dirname,'..','dsh-go','dsh_go.exe')
let launcher
let pending,profile
const sessions=new Map()
let sequence=0
function refresh(){
  if(!launcher.isDestroyed())launcher.webContents.send('neko:sessions',
    [...sessions].map(([id,{label,state}])=>({id,label,state})))
}
function handle(name,callback){
  ipcMain.handle('neko:'+name,(event,data)=>{
    if(event.senderFrame!==launcher.webContents.mainFrame)throw Error('unexpected frame')
    return callback(data)
  })
}
function status(text){
  if(!launcher.isDestroyed())launcher.webContents.send('neko:status',text)
}
async function sendFile({peer,password,otp,route,direction,name},signal){
  if(!['get','put'].includes(direction))throw Error('无法启动传输')
  let link
  try{
    const {download,upload,nameOf}=await import('../files.mjs')
    const {managed}=await import('./managed.mjs')
    const get=direction==='get'
    // Local paths come exclusively from the native file chooser.
    if(get||name)nameOf(name)
    const choice=get?await dialog.showSaveDialog(launcher,{title:'保存远端文件',defaultPath:name}):
      await dialog.showOpenDialog(launcher,{title:'选择要上传的文件',properties:['openFile']})
    if(choice.canceled)return {cancelled:true}
    signal.throwIfAborted()
    const path=get?choice.filePath:choice.filePaths[0]
    if(!name)name=nameOf(basename(path))
    link=await managed({config,peer,password,otp:otp||undefined,route,signal,
      onState:state=>{
        if(state==='offline')status('连接中断，正在重新认证…')
        if(state==='connected')status('正在检查文件和已完成的分块…')
      }})
    const result=await (get?download:upload)(link,{name,path,signal,resumeAttempts:otp?0:2,
      onProgress:({size,completed})=>{
        if(!launcher.isDestroyed())launcher.webContents.send('neko:progress',{completed,size})
      }})
    return {...result,name}
  }catch(e){
    if(signal.aborted)return {cancelled:true}
    throw e
  }finally{
    await link?.close()
  }
}
async function launch(data,signal){
  const {peer,password,otp,route,client}=data
  if(!['auto','direct','relay','tcp'].includes(route)||!['harness','go','files'].includes(client))throw Error('无效选项')
  if(client==='files')return sendFile(data,signal)
  const {managed}=await import('./managed.mjs')
  const {harnessClient}=await import('./harness.mjs')
  const title=client==='go'?'dsh-Go':'Harness'
  const label=title+' · '+peer
  if(client==='go'&&!existsSync(go))throw Error('未找到 dsh-Go，请设置 NEKO_GO')
  if(client==='go'&&[...sessions.values()].some(x=>x.client==='go'))throw Error('请先断开现有 dsh-Go 会话。')
  let how=''
  const id=++sequence
  const item={label,client,state:'正在打开…'}
  function connected(){
    item.state=how.toUpperCase()+' · E2EE'
    refresh()
  }
  status('正在连接 '+peer+' …')
  const session=await managed({config,peer,password,otp:otp||undefined,route,signal,
    onStatus:line=>{if(line.startsWith('authenticated'))how=line.split('path=')[1].split(' ')[0]},
    onState:state=>{
      if(state==='offline')item.state='连接中断，正在重连…'
      if(state==='connected')item.state='等待应用连接…'
      refresh()
    }
  })
  item.session=session
  sessions.set(id,item)
  refresh()
  session.done.then(()=>{sessions.delete(id);refresh()})
  try{
    const web=await harnessClient({session,onUpgrade:connected})
    const probe=await fetch(web.origin+'/',{headers:{cookie:web.name+'='+web.secret},
        redirect:'error',signal:AbortSignal.any([signal,AbortSignal.timeout(12000)])})
    await probe.body?.cancel()
    if(!probe.ok)throw Error('主机未授权 Harness 或服务离线')
    status('正在打开 '+title+' …')
    if(client==='harness'){
      const win=await harnessWindow(web)
      win.on('closed',()=>session.close())
      session.done.then(()=>{if(!win.isDestroyed())win.destroy()})
      win.on('page-title-updated',e=>e.preventDefault())
      win.setTitle(label)
    }else{
      const env={...process.env,NEKO_BRIDGE:JSON.stringify({peer,origin:web.origin,name:web.name,secret:web.secret})}
      delete env.NEKO_PASSWORD
      delete env.NEKO_OTP
      if(process.platform==='win32'){
        // dsh-Go keys its single-instance lock and preferences to the profile.
        env.APPDATA=join(app.getPath('userData'),'dsh-Go',peer)
        mkdirSync(env.APPDATA,{recursive:true})
      }
      const child=spawn(go,[],{env,cwd:dirname(go),stdio:'ignore',windowsHide:true})
      item.child=child
      child.once('exit',code=>{
        if(code!==0&&sessions.has(id)&&!signal.aborted)status('dsh-Go 意外退出，请重新连接。')
        void session.close()
      })
      session.done.then(()=>{if(child.exitCode===null&&!child.killed)child.kill()})
      await once(child,'spawn')
    }
    if(!sessions.has(id))throw Error('窗口已退出，请重新连接。')
    return {opened:true}
  }catch(e){await session.close();throw e}
}
async function connect(data){
  if(pending)throw Error('已有连接正在建立')
  if(data.sample)data.password=profile.passwordFor(data.peer)
  const controller=pending=new AbortController()
  try{return await launch(data,controller.signal)}
  catch(e){
    if(controller.signal.aborted)return {cancelled:true}
    throw e
  }finally{pending=undefined}
}
app.setPath('userData',join(app.getPath('appData'),'NekoTunnel','ui'))
if(app.isPackaged&&!app.requestSingleInstanceLock())app.quit()
else app.whenReady().then(async()=>{
  const {runtimePath}=await import('../sdk.mjs')
  profile=require('./profile.cjs').profile({config,bin:runtimePath(),safeStorage})
  launcher=new BrowserWindow({width:542,height:754,minWidth:496,minHeight:534,autoHideMenuBar:true,
    backgroundColor:'#f5f6f9',webPreferences:{preload:join(__dirname,'preload.cjs'),
    nodeIntegration:false,contextIsolation:true,sandbox:true,devTools:false}})
  launcher.webContents.setWindowOpenHandler(()=>({action:'deny'}))
  launcher.webContents.on('will-navigate',e=>e.preventDefault())
  const info=()=>({...profile.info(),hasGo:existsSync(go),version:app.getVersion()})
  handle('info',()=>{refresh();return info()})
  handle('parseServer',raw=>{
    try{return require('./profile.cjs').decodeServer(raw)}
    catch{throw Error('请粘贴包含 hbbs 公钥的 RustDesk 服务器配置。')}
  })
  handle('exportServer',()=>profile.exportServer())
  handle('init',data=>{profile.initialize(data);return info()})
  handle('connect',connect)
  handle('disconnect',id=>sessions.get(id)?.session.close())
  handle('cancel',()=>pending?.abort())
  launcher.on('closed',()=>app.quit())
  await launcher.loadFile(join(__dirname,'index.html'))
})
app.on('second-instance',()=>{
  if(!launcher||launcher.isDestroyed())return
  if(launcher.isMinimized())launcher.restore()
  launcher.show()
  launcher.focus()
})
app.on('before-quit',()=>{
  pending?.abort()
  for(const {session,child} of sessions.values()){
    if(child?.exitCode===null&&!child.killed)child.kill()
    void session.close()
  }
})
app.on('window-all-closed',()=>app.quit())
