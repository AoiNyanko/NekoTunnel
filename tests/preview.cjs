// Run in Electron against an unpacked preview on the enrolled test PC.
// Drives the actual launcher and companion. Only the OS save picker is stubbed.
// No model request. The sample profile must contain the two earlier turns.
const {app,BrowserWindow,dialog}=require('electron')
const {join,resolve}=require('node:path')
const {mkdtempSync,readFileSync,rmSync}=require('node:fs')
const {tmpdir}=require('node:os')
const http=require('node:http')
const {setTimeout:delay}=require('node:timers/promises')
const assert=require('node:assert/strict')
const root=resolve(process.argv[2],'resources','app')
const dest=mkdtempSync(join(tmpdir(),'nt-preview-'))
const file=join(dest,'sample')
// Observe only the dsh-Go bridge's completed list response. Never log request
// headers, cookies, messages or session IDs. The sample is an isolated fixture.
let watchingGo=false,sawHistory=false
const request=http.request
http.request=function(...args){
  const req=request.apply(this,args)
  if(watchingGo&&req.path==='/api/session/list'&&/Dart/i.test(req.getHeader('user-agent'))){
    req.on('response',res=>{
      const chunks=[]
      res.on('data',chunk=>chunks.push(chunk))
      res.once('end',()=>{
        const raw=Buffer.concat(chunks)
        const text=(res.headers['content-encoding']==='gzip'?require('node:zlib').gunzipSync(raw):raw).toString()
        if(res.statusCode===200&&text.includes('/work')&&text.includes('math.js')&&text.includes('double'))sawHistory=true
      })
    })
  }
  return req
}
dialog.showSaveDialog=async()=>({filePath:file,canceled:false})
let code=1
const timer=setTimeout(()=>{console.error('FAIL preview timeout');app.quit()},140000)
app.once('will-quit',e=>{
  e.preventDefault()
  clearTimeout(timer)
  try{rmSync(dest,{recursive:true,force:true,maxRetries:3})}
  finally{app.exit(code)}
})
const evaluate=(win,fn,...args)=>win.webContents.executeJavaScript('('+fn.toString()+')(...'+JSON.stringify(args)+')',true)
async function waitFor(label,check,seconds=28){
  for(let n=0;n<seconds*4;n++){
    const value=await check()
    if(value)return value
    await delay(250)
  }
  throw Error('Timeout: '+label)
}
app.once('browser-window-created',(_,win)=>{
  const run=(...args)=>evaluate(win,...args)
  const count=()=>run(()=>document.querySelectorAll('#sessions div').length)
  async function start(client,route){
    const ok=await run((client,route)=>{
      const f=document.querySelector('#connect')
      f.querySelector('input[value='+client+']').click()
      if(client==='files')f.elements.namedItem('name').value='sample.txt'
      f.elements.route.value=route
      if(!f.checkValidity()||!f.elements.sample.checked||f.querySelector('button').disabled)return false
      f.requestSubmit()
      return true
    },client,route)
    assert.ok(ok,'sample form unavailable')
    await waitFor('form unlock',()=>run(()=>!document.querySelector('#connect button').disabled),50)
    if(await run(()=>document.querySelector('#status').className==='error'))throw Error('application refused '+client)
  }
  async function channel(client,path){
    await waitFor(client+' '+path+' WebSocket',()=>run((client,path)=>[...document.querySelectorAll('#sessions div')].some(row=>
      row.querySelector('b').textContent.startsWith(client)&&row.querySelector('span').textContent===path+' · E2EE'),client,path),45)
    console.log('PASS',client,path,'WebSocket')
  }
  async function stop(client){
    const n=await count()
    await run(client=>[...document.querySelectorAll('#sessions div')].find(r=>r.querySelector('b').textContent.startsWith(client)).querySelector('button').click(),client)
    await waitFor('disconnect '+client,async()=>await count()===n-1)
  }
  async function history(){
    const remote=await waitFor('window',()=>BrowserWindow.getAllWindows().find(w=>w.id!==win.id))
    const read=fn=>evaluate(remote,fn)
    await waitFor('sample chat list',()=>read(()=>{
      const buttons=Array.from(document.querySelectorAll('button'))
      const next=buttons.find(b=>b.offsetWidth&&(b.innerText==='继续'||b.getAttribute('aria-label')==='继续'))
      if(next){next.click();return false}
      const label=Array.from(document.querySelectorAll('span')).find(el=>el.offsetWidth&&el.childElementCount===0&&el.innerText.includes('math.js')&&el.innerText.includes('double'))
      label?.click()
      return !!label
    }),40)
    await waitFor('sample history',()=>read(()=>{
      const text=document.body.innerText
      const lines=text.split('\n').map(s=>s.trim())
      return text.includes('/work')&&lines.includes('DOUBLE_OK')&&lines.includes('SQUARE_OK')
    }))
    console.log('PASS /work and both sample turns')
  }
  win.webContents.once('did-finish-load',async()=>{
    try{
      await waitFor('profile',()=>run(()=>document.querySelector('#sample input').checked),6)
      console.log('PASS sealed profile')
      const relay=process.argv.includes('reverse')
      const ga=relay?'direct':'relay',ha=relay?'relay':'direct'
      await start('harness',ha)
      await history()
      await channel('Harness',relay?'HBBR':'QUIC')
      watchingGo=true
      await start('go',ga)
      await channel('dsh-Go',relay?'QUIC':'HBBR')
      await waitFor('Flutter sample list',()=>sawHistory)
      console.log('PASS dsh-Go received the sample conversation list')
      if(process.env.NEKO_TEST_CAPTURE){
        await delay(500)
        require('node:fs').writeFileSync(process.env.NEKO_TEST_CAPTURE,(await win.webContents.capturePage()).toPNG())
      }
      assert.equal(await count(),2)
      await stop('Harness')
      await start('files',ga)
      assert.equal(readFileSync(file,'utf8'),'NekoTunnel file sample\n')
      assert.equal(await count(),1)
      await channel('dsh-Go',relay?'QUIC':'HBBR')
      await stop('dsh-Go')
      console.log('PASS concurrent windows, independent close, file readback and final disconnect')
      code=0
    }catch(e){console.error('FAIL',e.message?.slice(0,105))}
    finally{app.quit()}
  })
})
require(join(root,'bridge','desktop.cjs'))
