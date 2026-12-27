const {contextBridge,ipcRenderer}=require('electron')
contextBridge.exposeInMainWorld('neko',{
  info:()=>ipcRenderer.invoke('neko:info'),
  parseServer:raw=>ipcRenderer.invoke('neko:parseServer',raw),
  exportServer:()=>ipcRenderer.invoke('neko:exportServer'),
  init:data=>ipcRenderer.invoke('neko:init',data),
  saveDevice:(peer,save)=>ipcRenderer.invoke('neko:saveDevice',{peer,save}),
  connect:request=>ipcRenderer.invoke('neko:connect',request),
  manage:request=>ipcRenderer.invoke('neko:manage',request),
  disconnect:id=>ipcRenderer.invoke('neko:disconnect',id),
  onSessions:fn=>ipcRenderer.on('neko:sessions',(_,items)=>fn(items)),
  cancel:()=>ipcRenderer.invoke('neko:cancel'),
  onProgress:fn=>ipcRenderer.on('neko:progress',(_,progress)=>fn(progress)),
  onStatus:fn=>ipcRenderer.on('neko:status',(_,status)=>fn(status))
})
