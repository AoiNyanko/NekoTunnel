// Offline. No external connections, actual account, OAuth codes or model usage.
const {app}=require('electron')
const {createServer}=require('node:http')
const {createConnection}=require('node:net')
const {randomUUID,randomBytes}=require('node:crypto')
const {once}=require('node:events')
const {tmpdir}=require('node:os')
const {join}=require('node:path')
const assert=require('node:assert/strict')
const {harnessWindow}=require('../bridge/window.cjs')
const delay=ms=>new Promise(r=>setTimeout(r,ms))
const check=async f=>{for(let n=0;n<80;n++){if(f())return;await delay(100)}throw Error('timeout')}
app.whenReady().then(async()=>{
  const {registerHarness,harnessClient}=await import('../bridge/harness.mjs')
  const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(tmpdir(),randomUUID())
  const context='NEKO/1 '+randomUUID()+' '+randomBytes(32).toString('base64')
  const session={async open(){
    const socket=createConnection(ipc)
    const ack=once(socket,'data')
    socket.write(context+'\n')
    assert.equal((await ack)[0].toString(),'OK\n')
    return socket.pause()
  }}
  let callback,requests=0
  const dsh=createServer((req,res)=>{
    if(req.url==='/?token=test')return res.writeHead(302,{'set-cookie':'dsh-auth-test=fake'}).end()
    if(req.headers.cookie!=='dsh-auth-test=fake')return res.writeHead(403).end()
    if(req.url.startsWith('/oauth/callback?')){
      callback=req.headers.host
      return res.writeHead(204).end()
    }
    res.setHeader('Content-Type','text/html')
    res.end('<!doctype html><title>Test</title>')
  })
  dsh.listen(0,'127.0.0.1')
  await once(dsh,'listening')
  const host=await registerHarness({ipc:'scoped:'+ipc,launchUrl:'http://127.0.0.1:'+dsh.address().port+'/?token=test'})
  const web=await harnessClient({session})
  const uri=web.origin+'/oauth/callback?code=test&state=test'
  assert.equal((await fetch(uri)).status,403)
  assert.equal(callback,undefined)
  const win=await harnessWindow(web,{show:false})
  const wc=win.webContents
  wc.session.protocol.handle('https',req=>{
    requests++
    assert.ok(!req.headers.get('cookie'))
    return new Response('<!doctype html><title>Local test</title>',{headers:{'content-type':'text/html'}})
  })
  const pop=async url=>{
    const created=once(wc,'did-create-window')
    await wc.executeJavaScript("window.test=window.open('about:blank','_blank');window.test.opener=null;true",true)
    const [child]=await created
    await wc.executeJavaScript('window.test.location.replace('+JSON.stringify(url)+');true',true)
    return child
  }
  const blocked=await pop('https://example.invalid/dsh/authorize')
  await check(()=>blocked.isDestroyed())
  assert.equal(requests,0)
  console.log('PASS unrelated destination blocked')
  const child=await pop('https://platform.deepseek.com/dsh/authorize?fixture')
  await check(()=>child.isVisible())
  await child.webContents.executeJavaScript('location.replace('+JSON.stringify(uri)+');true').catch(()=>{})
  await check(()=>child.isDestroyed())
  assert.equal(callback,new URL(web.origin).host)
  console.log('PASS official popup path and authenticated loopback callback authority')
  web.close()
  await host.close()
  dsh.close()
  app.exit(0)
}).catch(e=>{console.error(e.message,e.stack.split('\n').slice(-2));app.exit(1)})
setTimeout(()=>{console.error('account fixture timed out');app.exit(1)},24000).unref()
