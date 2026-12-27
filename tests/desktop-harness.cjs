// Opt-in: exercise a dedicated test Host without sending prompts or starting jobs.
// Use an isolated Electron profile. No driver is shipped in either application.
const {app}=require('electron')
const {join,resolve}=require('node:path')
const {once}=require('node:events')
const assert=require('node:assert/strict')
const {setTimeout:wait}=require('node:timers/promises')
const peer=process.env.NEKO_TEST_PEER,password=process.env.NEKO_PASSWORD
const bundle=process.env.NEKO_TEST_APP
delete process.env.NEKO_PASSWORD
delete process.env.NEKO_OTP
delete process.env.NEKO_HOST_CONFIG
if(!process.env.NEKO_CONFIG||!peer||!password)throw Error('Specify test controller, test peer and temporary password')
const timer=setTimeout(()=>{console.error('idle reload check timed out');app.quit();process.exitCode=1},130000)
async function until(probe){
  for(let n=0;n<100;n++){
    if(await probe())return
    await wait(200)
  }
  throw Error('condition timed out')
}
app.once('browser-window-created',(_,launcher)=>{
  launcher.hide()
  const run=(fn,...args)=>launcher.webContents.executeJavaScript('('+fn.toString()+')(...'+JSON.stringify(args)+')',true)
  launcher.webContents.once('did-finish-load',async()=>{
    let rc=1,stage='launcher'
    try{
      await until(()=>run(()=>!document.querySelector('#connect button[type=submit]').disabled))
      stage='connect'
      let win
      app.once('browser-window-created',(_,remote)=>{win=remote})
      const result=await run((peer,password)=>window.neko.connect({client:'harness',route:'relay',peer,password}),peer,password)
      assert.equal(result.opened,true)
      assert.ok(win)
      win.hide()
      const wc=win.webContents
      assert.notEqual(wc.session,launcher.webContents.session)
      const ready=()=>wc.executeJavaScript('document.readyState==="complete"&&document.querySelectorAll("button").length>6')
      const isolated=()=>wc.executeJavaScript('!window.neko&&!window.dshDesktop&&!window.require&&!window.__DSH_TRANSPORT__?.ownsHost')
      stage='load'
      await until(ready)
      assert.equal(await isolated(),true)
      const failures=[]
      const origins=new Set()
      wc.session.webRequest.onCompleted(({statusCode,resourceType,url})=>{
        if(statusCode>=400)failures.push(statusCode)
        if(resourceType==='mainFrame')origins.add(new URL(url).origin)
      })
      for(let i=1;i<=2;i++){
        stage='idle reload '+i
        await wait(8900)
        const loaded=once(wc,'did-finish-load')
        wc.reload()
        await loaded
        await until(ready)
        assert.equal(await isolated(),true)
        console.log('PASS',stage)
      }
      assert.equal(origins.size,1)
      assert.deepEqual(failures,[])
      stage='disconnect'
      win.close()
      await until(()=>run(()=>document.querySelector('#sessions').childElementCount===0))
      console.log('PASS isolated remote, same origin, session cleanup')
      rc=0
    }catch(e){console.error('Failed at',stage,e.name,e.code??'')}
    finally{clearTimeout(timer);process.exitCode=rc;app.quit()}
  })
})
require(bundle?join(resolve(bundle),'bridge','desktop.cjs'):'../bridge/desktop.cjs')
