// Opt-in real broker test. Two disposable identities are created in a private
// directory. Only a generated test fixture is available, never a user folder.
const {app,dialog}=require('electron')
const {mkdtempSync,readFileSync,writeFileSync,rmSync,mkdirSync}=require('node:fs')
const {execFileSync}=require('node:child_process')
const {randomBytes}=require('node:crypto')
const {tmpdir}=require('node:os')
const {join,resolve}=require('node:path')
const assert=require('node:assert/strict')
const {setTimeout:wait}=require('node:timers/promises')
if(!process.env.NEKO_TEST_SERVER_FILE)throw Error('set NEKO_TEST_SERVER_FILE to a test server configuration path')
const server=resolve(process.env.NEKO_TEST_SERVER_FILE)
const dir=mkdtempSync(join(tmpdir(),'nt-share-'))
const root=join(dir,'share')
mkdirSync(root)
writeFileSync(join(root,'example.bin'),randomBytes(4096))
process.env.NEKO_CONFIG=join(dir,'client.json')
delete process.env.NEKO_HOST_CONFIG
delete process.env.NEKO_PASSWORD
delete process.env.NEKO_OTP
dialog.showOpenDialog=async()=>({filePaths:[root],canceled:false})
dialog.showMessageBox=async()=>({response:1})
const timer=setTimeout(()=>{console.error('owner test timeout');app.quit();process.exitCode=1},130000)
app.once('browser-window-created',(_,win)=>{
  win.hide()
  const run=(f,...args)=>win.webContents.executeJavaScript('('+f.toString()+')(...'+JSON.stringify(args)+')',true)
  const click=selector=>run(s=>document.querySelector(s).click(),selector)
  const ready=async predicate=>{
    for(let i=0;i<180;i++){
      if(await run(predicate))return
      const error=await run(()=>document.querySelector('#status.error')?.textContent)
      if(error)throw Error(error)
      await wait(200)
    }
    throw Error('timeout: '+predicate)
  }
  win.webContents.once('did-finish-load',async()=>{
    let rc=1,link
    try{
      const {connect,requests,runtimePath}=await import('../sdk.mjs')
      const {download,upload}=await import('../files.mjs')
      const {decodeServer}=require('../bridge/profile.cjs')
      const config=join(dir,'counterpart.json')
      execFileSync(runtimePath(),['-c',config,'init','--server-config',server],{windowsHide:true,stdio:'ignore'})
      const client=JSON.parse(execFileSync(runtimePath(),['-c',config,'info'],{windowsHide:true}))
      await ready(()=>!document.querySelector('#setup').hidden)
      await run(fields=>{
        const form=document.querySelector('#setup')
        for(const [k,v] of Object.entries(fields))form.elements[k].value=v
        form.requestSubmit()
      },decodeServer(readFileSync(server,'utf8')))
      await ready(()=>!document.querySelector('nav').hidden)
      await click('#incoming')
      await ready(()=>!document.querySelector('#toggleHost').disabled)
      await click('#toggleHost')
      await ready(()=>!document.querySelector('#temporary').hidden&&!document.querySelector('#owner').inert)
      const peer=await run(()=>document.querySelector('#hostId').textContent)
      const first=await run(()=>document.querySelector('#secret').textContent)
      assert.equal(first.length,8)
      await click('#refreshPassword')
      await ready(()=>!document.querySelector('#owner').inert)
      assert.ok(first!==await run(()=>document.querySelector('#secret').textContent))
      await click('#outgoing')
      assert.equal(await run(()=>document.querySelector('#secret').textContent),'')
      const pending=connect({config,peer,password:'',route:'relay'})
      pending.catch(()=>{})
      await ready(()=>document.querySelector('#incoming').textContent==='待审批 · 1')
      await click('#incoming')
      await ready(()=>!!document.querySelector('#requests .accept'))
      assert.ok(await run(key=>document.querySelector('#requests code').textContent===key,client.public))
      await click('#requests .accept')
      link=await pending
      await assert.rejects(requests(link),/service refused/)
      await ready(()=>!!document.querySelector('#clients button.quiet'))
      await run(()=>{window.confirm=()=>true})
      await click('#clients button.quiet')
      await ready(()=>document.querySelector('#clients button.quiet')?.textContent==='撤销代批')
      assert.deepEqual((await requests(link)).pending,[])
      await click('#clients button.quiet')
      await ready(()=>document.querySelector('#clients button.quiet')?.textContent==='授权代批')
      await assert.rejects(requests(link),/service refused/)
      const path=join(dir,'download.bin')
      await download(link,{name:'example.bin',path})
      assert.deepEqual(readFileSync(path),readFileSync(join(root,'example.bin')))
      await assert.rejects(upload(link,{name:'upload.bin',path}),/refused/)
      await click('#clients button.danger')
      await ready(()=>!document.querySelector('#clients button')&&!document.querySelector('#owner').inert)
      assert.ok((await link.done).ownerDisconnected)
      assert.equal(await run(()=>document.querySelector('#temporary').hidden),false)
      await click('#toggleHost')
      await ready(()=>document.querySelector('#temporary').hidden&&!document.querySelector('#owner').inert)
      console.log('PASS manual request, refresh, session grant/revoke, read-only download and stop')
      rc=0
    }catch(e){console.error(e.message?.slice(0,180))}
    finally{
      clearTimeout(timer)
      await link?.close()
      await run(()=>window.neko.manage({cmd:'stop'})).catch(()=>{})
      rmSync(dir,{recursive:true,force:true,maxRetries:4})
      app.exit(rc)
    }
  })
})
require('../bridge/desktop.cjs')
