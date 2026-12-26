const {app,BrowserWindow,ipcMain}=require('electron')
const {spawn,execFileSync}=require('node:child_process')
const {existsSync}=require('node:fs')
const {join,resolve}=require('node:path')
const {once}=require('node:events')
const {harnessWindow}=require('./window.cjs')
const config=resolve(process.env.NEKO_CONFIG??join(process.env.LOCALAPPDATA??app.getPath('userData'),'NekoTunnel','client.json'))
const go=process.env.NEKO_GO??join(__dirname,'..','dsh-go','dsh_go.exe')
let launcher
const sessions=new Set()
function handle(name,callback){
  ipcMain.handle('neko:'+name,(event,data)=>{
    if(event.senderFrame!==launcher.webContents.mainFrame)throw Error('unexpected frame')
    return callback(data)
  })
}
function status(text){
  if(!launcher.isDestroyed())launcher.webContents.send('neko:status',text)
}
async function launch({peer,password,otp,route,client}){
  if(!['auto','direct','relay','tcp'].includes(route)||!['harness','go'].includes(client))throw Error('无效选项')
  const {managed}=await import('./managed.mjs')
  const {harnessClient}=await import('./harness.mjs')
  const title=client==='go'?'dsh-Go':'Harness'
  const label=title+' · '+peer
  if(client==='go'&&!existsSync(go))throw Error('未找到 dsh-Go，请设置 NEKO_GO')
  let how=''
  status('正在连接 '+peer+' …')
  const session=await managed({config,peer,password,otp:otp||undefined,route,
    onStatus:line=>{if(line.startsWith('authenticated'))how=line.split('path=')[1].split(' ')[0]},
    onState:(state,gen)=>status(label+' · '+({connected:'已连接 · '+how+' · E2EE'+(gen>1?' · 已重新认证':''),offline:'连接中断，正在重连',closed:'连接已关闭'})[state])
  })
  sessions.add(session)
  session.done.then(()=>sessions.delete(session))
  try{
    const web=await harnessClient({session})
    const probe=await fetch(web.origin+'/',{headers:{cookie:web.name+'='+web.secret},
        redirect:'error',signal:AbortSignal.timeout(12000)})
    await probe.body?.cancel()
    if(!probe.ok)throw Error('主机未授权 Harness 或服务离线')
    if(client==='harness'){
      const win=await harnessWindow(web)
      win.on('closed',()=>session.close())
      session.done.then(()=>{if(!win.isDestroyed())win.destroy()})
    }else{
      const env={...process.env,NEKO_BRIDGE:JSON.stringify({peer,origin:web.origin,name:web.name,secret:web.secret})}
      delete env.NEKO_PASSWORD
      delete env.NEKO_OTP
      const child=spawn(go,[],{env,cwd:require('node:path').dirname(go),stdio:'ignore',windowsHide:true})
      child.once('exit',()=>session.close())
      session.done.then(()=>{if(child.exitCode===null)child.kill()})
      await once(child,'spawn')
      await new Promise(r=>setTimeout(r,650))
      if(child.exitCode!==null) throw Error('dsh-Go 已在运行或启动失败，请先退出原窗口和托盘实例')
    }
  }catch(e){await session.close();throw e}
}
app.setPath('userData',join(app.getPath('appData'),'NekoTunnel','ui'))
app.whenReady().then(async()=>{
  const {runtimePath}=await import('../sdk.mjs')
  launcher=new BrowserWindow({width:530,height:705,resizable:false,autoHideMenuBar:true,
    backgroundColor:'#f5f6f9',webPreferences:{preload:join(__dirname,'preload.cjs'),
    nodeIntegration:false,contextIsolation:true,sandbox:true,devTools:false}})
  launcher.webContents.setWindowOpenHandler(()=>({action:'deny'}))
  launcher.webContents.on('will-navigate',e=>e.preventDefault())
  handle('info',()=>{
    if(!existsSync(config))return {error:'请初始化控制端配置 '+config}
    const info=JSON.parse(execFileSync(runtimePath(),['-c',config,'info'],{windowsHide:true,encoding:'utf8'}))
    return {...info,hasGo:existsSync(go)}
  })
  handle('connect',launch)
  launcher.on('closed',()=>app.quit())
  await launcher.loadFile(join(__dirname,'index.html'))
})
app.on('before-quit',()=>{for(const s of sessions)s.close()})
app.on('window-all-closed',()=>app.quit())
