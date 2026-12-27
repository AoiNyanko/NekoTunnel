// Offline first-run test with an empty private profile and mock server addresses.
const {app}=require('electron')
const {mkdtempSync,readFileSync,rmSync}=require('node:fs')
const {randomBytes}=require('node:crypto')
const {tmpdir}=require('node:os')
const {join}=require('node:path')
const {setTimeout:delay}=require('node:timers/promises')
const assert=require('node:assert/strict')
const dir=mkdtempSync(join(tmpdir(),'nt-profile-'))
const config=process.env.NEKO_CONFIG=join(dir,'new','client.json')
const timer=setTimeout(()=>{console.error('first-run test timeout');app.exit(1)},20000)
app.once('browser-window-created',(_,win)=>{
  win.hide()
  const run=(f,...args)=>win.webContents.executeJavaScript('('+f.toString()+')(...'+JSON.stringify(args)+')',true)
  win.webContents.once('did-finish-load',async()=>{
    let code=1
    try{
      const input={server:'localhost:21116',relay:'localhost:21117',key:randomBytes(32).toString('base64')}
      for(let n=0;n<40&&await run(()=>document.querySelector('#setup').hidden);n++)await delay(100)
      assert.ok(await run(values=>{
        const setup=document.querySelector('#setup')
        if(setup.hidden||!document.querySelector('#connect').hidden)return false
        for(const [key,value] of Object.entries(values))setup.elements[key].value=value
        setup.requestSubmit()
        return true
      },input))
      for(let n=0;n<40&&await run(()=>document.querySelector('#connect').hidden);n++)await delay(100)
      const profile=await run(()=>window.neko.info())
      assert.equal(profile.public.length,44)
      assert.ok(!('secret' in profile)&&!profile.sample)
      assert.equal(await run(()=>document.querySelector('#sample').hidden&&!document.querySelector('#password input').required),true)
      await run(()=>{
        const input=document.querySelector('[name=peer]')
        input.value='1000000001'
        input.dispatchEvent(new Event('input'))
        document.querySelector('#favorite').click()
      })
      for(let n=0;n<40&&await run(()=>!document.querySelector('#savedPeers option'));n++)await delay(100)
      assert.deepEqual((await run(()=>window.neko.info())).devices,['1000000001'])
      await assert.rejects(run(()=>window.neko.saveDevice('../invalid',true)))
      await run(()=>document.querySelector('#favorite').click())
      for(let n=0;n<40&&await run(()=>!!document.querySelector('#savedPeers option'));n++)await delay(100)
      assert.deepEqual((await run(()=>window.neko.info())).devices,[])
      await run(()=>document.querySelector('#incoming').click())
      for(let n=0;n<60&&await run(()=>document.querySelector('#toggleHost').disabled);n++)await delay(100)
      assert.equal(await run(()=>!document.querySelector('#owner').hidden&&document.querySelector('#temporary').hidden&&
        !document.querySelector('#toggleHost').disabled&&document.querySelector('#secret').textContent===''),true)
      await assert.rejects(run(()=>window.neko.manage({cmd:'grant',id:'*'})))
      await assert.rejects(run(()=>window.neko.manage({cmd:'status',connection:1234})))
      assert.equal(await run(()=>{document.querySelector('#outgoing').click();return !document.querySelector('#connect').hidden}),true)
      const state=readFileSync(config)
      await assert.rejects(run(values=>window.neko.init(values),input))
      assert.deepEqual(readFileSync(config),state)
      assert.equal((await run(()=>window.neko.info())).id,profile.id)
      console.log('PASS first run, public information only, no overwrite and persistent identity')
      code=0
    }catch(e){console.error(e.message)}
    finally{clearTimeout(timer);rmSync(dir,{recursive:true,force:true});app.exit(code)}
  })
})
require('../bridge/desktop.cjs')
