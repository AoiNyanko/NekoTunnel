// Use only with tests/connected-resume.mjs host. Stub the OS picker, not
// the launcher, preload, SDK, Rust runtime or remote file service.
const {app,dialog}=require('electron')
const {mkdtempSync,rmSync,readFileSync,existsSync}=require('node:fs')
const {tmpdir}=require('node:os')
const {join}=require('node:path')
const {randomUUID}=require('node:crypto')
const assert=require('node:assert/strict')
const {setTimeout:wait}=require('node:timers/promises')
const peer=process.env.NEKO_TEST_PEER
const password=process.env.NEKO_PASSWORD
delete process.env.NEKO_PASSWORD
if(!peer||!password||!process.env.NEKO_CONFIG)throw Error('test device credentials required')
const dir=mkdtempSync(join(tmpdir(),'nt-files-ui-'))
const file=join(dir,'artifact')
let target=file
dialog.showSaveDialog=async()=>({filePath:target,canceled:false})
dialog.showOpenDialog=async()=>({filePaths:[file],canceled:false})
const timer=setTimeout(()=>{console.error('timeout');app.exit(1)},120000)
app.once('will-quit',()=>clearTimeout(timer))
app.once('browser-window-created',(_,win)=>{
  win.hide()
  const wc=win.webContents
  const run=(fn,...args)=>wc.executeJavaScript('('+fn.toString()+')(...'+JSON.stringify(args)+')',true)
  wc.once('did-finish-load',async()=>{
    let rc=1
    try{
      for(let i=0;i<100&&await run(()=>document.querySelector('button[type=submit]').disabled);i++)await wait(100)
      async function test(direction,name,stop=false,conflict=false){
        const visible=await run((peer,password,direction,name,stop)=>{
          const f=document.querySelector('form')
          f.querySelector('input[value=files]').click()
          const sel=f.elements.direction
          sel.value=direction
          sel.dispatchEvent(new Event('change'))
          f.elements.namedItem('name').value=name
          f.elements.peer.value=peer
          f.elements.password.value=password
          if(stop){
            const progress=document.querySelector('progress')
            const listener=new MutationObserver(()=>{
              if(progress.value>0){
                listener.disconnect()
                document.querySelector('#stop').click()
              }
            })
            listener.observe(progress,{attributes:true})
          }
          if(!f.checkValidity())return false
          f.requestSubmit()
          return f.elements.password.value==='' && document.querySelector('button[type=submit]').getBoundingClientRect().bottom<document.querySelector('footer').getBoundingClientRect().top
        },peer,password,direction,name,stop)
        assert.ok(visible,'form submission / layout')
        for(let i=0;i<450;i++){
          const state=await run(()=>({busy:document.querySelector('button[type=submit]').disabled,
            status:document.querySelector('#status').textContent,error:document.querySelector('#status').className==='error'}))
          if(!state.busy){
            if(conflict)assert.equal(state.error,true)
            else if(stop)assert.ok(state.status.includes('已停止'))
            else if(!state.status.includes('校验通过'))throw Error('transfer failed: '+state.status.slice(0,90))
            return state.status
          }
          await wait(100)
        }
        throw Error('transfer timeout')
      }
      await test('get','blob',true)
      assert.equal(existsSync(file),false)
      const status=await test('get','blob')
      assert.ok(!status.includes('复用 0 KiB'))
      const name='ui-'+randomUUID()
      await test('put',name)
      target=join(dir,'readback')
      await test('get',name)
      assert.deepEqual(readFileSync(target),readFileSync(file))
      require('node:fs').writeFileSync(target,'existing')
      await test('get',name,false,true)
      assert.equal(readFileSync(target,'utf8'),'existing')
      console.log('PASS desktop cancel, resume, upload, byte-for-byte readback and no overwrite')
      rc=0
    }catch(e){console.error(e.message?.slice(0,120))}
    finally{rmSync(dir,{recursive:true,force:true,maxRetries:4});app.exit(rc)}
  })
})
require('../bridge/desktop.cjs')
