const {app}=require('electron')
const {harnessWindow}=require('../bridge/window.cjs')
const {setTimeout:wait}=require('node:timers/promises')
const opts=JSON.parse(process.env.NEKO_BRIDGE)
delete process.env.NEKO_BRIDGE
app.whenReady().then(async()=>{
  const win=await harnessWindow(opts,{show:false})
  const wc=win.webContents
  for(let i=0;i<55;i++){
    await wait(500)
    const result=await wc.executeJavaScript(`({
      chars:document.querySelector('#root')?.innerText.length??0,
      buttons:document.querySelectorAll('button').length,
      error:/failed to fetch|ERR_CONNECTION|initialization failed/i.test(document.body.innerText)
    })`)
    if(!result.error&&result.buttons>2&&result.chars>10){
      console.log('Harness renderer ready',JSON.stringify(result))
      app.exit(0)
      return
    }
  }
  throw Error('Harness renderer did not become interactive')
}).catch(e=>{console.error(e.message);app.exit(1)})
