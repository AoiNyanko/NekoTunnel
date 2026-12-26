const {contextBridge,ipcRenderer}=require('electron')
contextBridge.exposeInMainWorld('neko',{
  info:()=>ipcRenderer.invoke('neko:info'),
  connect:request=>ipcRenderer.invoke('neko:connect',request),
  onStatus:fn=>ipcRenderer.on('neko:status',(_,status)=>fn(status))
})
