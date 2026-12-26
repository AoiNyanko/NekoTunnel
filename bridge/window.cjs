const {BrowserWindow}=require('electron')
const {randomUUID}=require('node:crypto')

exports.harnessWindow=async function(web,{show=true}={}){
  const win=new BrowserWindow({
    title:'DeepSeek Harness · NekoTunnel',width:1360,height:880,minWidth:800,minHeight:540,
    show:false,autoHideMenuBar:true,backgroundColor:'#f7f7f8',
    webPreferences:{partition:'neko-'+randomUUID(),nodeIntegration:false,contextIsolation:true,
      sandbox:true,webviewTag:false,devTools:false}
  })
  const wc=win.webContents
  const ses=wc.session
  const allowed=new Set([web.origin,web.origin.replace('http:','ws:')])
  wc.setWindowOpenHandler(()=>({action:'deny'}))
  wc.on('will-navigate',(event,url)=>{if(new URL(url).origin!==web.origin)event.preventDefault()})
  ses.setPermissionRequestHandler((_wc,_kind,cb)=>cb(false))
  ses.setPermissionCheckHandler(()=>false)
  ses.webRequest.onBeforeRequest((req,cb)=>{
    const url=new URL(req.url)
    cb({cancel:!allowed.has(url.origin)&&!['data:','blob:','about:'].includes(url.protocol)})
  })
  try{
    await ses.cookies.set({url:web.origin,name:web.name,value:web.secret,httpOnly:true,sameSite:'strict'})
    if(show)win.once('ready-to-show',()=>win.show())
    await win.loadURL(web.origin+'/')
    return win
  }catch(e){win.destroy();throw e}
}
