const {BrowserWindow,dialog}=require('electron')
const {randomUUID}=require('node:crypto')

// The official Harness web client preopens about:blank while requesting a
// sign-in link. Only show that window after a navigation to the provider.
// Keep cookies, the popup and its callback scoped to this one session.
function accountWindow(win,web){
  const wc=win.webContents,ses=wc.session
  let popup,started=false
  wc.setWindowOpenHandler(({url})=>{
    if(url!=='about:blank'||popup)return {action:'deny'}
    return {action:'allow',overrideBrowserWindowOptions:{
      show:false,parent:win,width:840,height:780,autoHideMenuBar:true,
      webPreferences:{nodeIntegration:false,contextIsolation:true,sandbox:true,webviewTag:false,devTools:false}
    }}
  })
  wc.on('did-create-window',child=>{
    popup=child
    started=false
    child.webContents.setWindowOpenHandler(()=>({action:'deny'}))
    child.webContents.on('page-title-updated',e=>e.preventDefault())
    child.webContents.on('did-navigate',(_,href)=>{
      const url=new URL(href)
      if(started&&url.protocol==='https:'){
        child.setTitle('DeepSeek · '+url.host)
        child.show()
      }
    })
    child.once('closed',()=>{popup=null})
  })
  const allowed=new Set([web.origin,web.origin.replace('http:','ws:')])
  ses.webRequest.onBeforeRequest((req,cb)=>{
    const url=new URL(req.url)
    if(url.href==='about:blank'||(req.resourceType!=='mainFrame'&&['data:','blob:'].includes(url.protocol)))return cb({})
    if(!popup||req.webContentsId!==popup.webContents.id)return cb({cancel:!allowed.has(url.origin)})
    if(req.resourceType!=='mainFrame')return cb({cancel:!started||url.protocol!=='https:'})
    if(!started){
      started=url.origin==='https://platform.deepseek.com'&&url.pathname==='/dsh/authorize'&&!url.username&&!url.password
      if(!started)popup.destroy()
      return cb({cancel:!started})
    }
    if(url.origin===web.origin&&url.pathname==='/oauth/callback'&&req.method==='GET'){
      // SameSite=Strict deliberately excludes cookies on this cross-site
      // redirect. Submit just this callback via the existing authenticated
      // loopback endpoint. Harness owns state, PKCE, exchange and storage.
      const child=popup
      cb({cancel:true})
      fetch(url,{redirect:'manual',headers:{cookie:web.name+'='+web.secret},signal:AbortSignal.timeout(35000)})
        .then(async r=>{await r.body?.cancel();return [204,302].includes(r.status)}).catch(()=>false)
        .then(ok=>{
          if(!child.isDestroyed())child.destroy()
          if(!ok&&!win.isDestroyed())void dialog.showMessageBox(win,{type:'warning',message:'登录回调未完成，请在 Harness 中重试。'})
        })
      return
    }
    cb({cancel:url.protocol!=='https:'||!/(^|\.)deepseek\.com$/.test(url.hostname)})
  })
  win.once('closed',()=>ses.webRequest.onBeforeRequest(null))
}

exports.harnessWindow=async function(web,{show=true}={}){
  const win=new BrowserWindow({
    title:'DeepSeek Harness · NekoTunnel',width:1360,height:880,minWidth:800,minHeight:540,
    show:false,autoHideMenuBar:true,backgroundColor:'#f7f7f8',
    webPreferences:{partition:'neko-'+randomUUID(),nodeIntegration:false,contextIsolation:true,
      sandbox:true,webviewTag:false,devTools:false}
  })
  const wc=win.webContents
  const ses=wc.session
  accountWindow(win,web)
  wc.on('will-navigate',(event,url)=>{if(new URL(url).origin!==web.origin)event.preventDefault()})
  ses.setPermissionRequestHandler((_wc,_kind,cb)=>cb(false))
  ses.setPermissionCheckHandler(()=>false)
  try{
    await ses.cookies.set({url:web.origin,name:web.name,value:web.secret,httpOnly:true,sameSite:'strict'})
    if(show)win.once('ready-to-show',()=>win.show())
    await win.loadURL(web.origin+'/')
    return win
  }catch(e){win.destroy();throw e}
}
