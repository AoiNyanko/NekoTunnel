// Integration driver for the test-only Electron process. No preload in
// remote windows and no renderer exposes this driver in packaged builds.
const {app}=require('electron')
const {harnessWindow}=require('../bridge/window.cjs')
const {setTimeout:wait}=require('node:timers/promises')
const opts=JSON.parse(process.env.NEKO_BRIDGE)
delete process.env.NEKO_BRIDGE
const mode=process.argv[2]??'inspect'
app.whenReady().then(async()=>{
  const win=await harnessWindow(opts,{show:false})
  const wc=win.webContents
  const run=(fn,...args)=>wc.executeJavaScript('('+fn.toString()+')(...'+JSON.stringify(args)+')',true)
  const inspect=()=>run(()=>({
    buttons:[...document.querySelectorAll('button')].filter(x=>x.offsetWidth).slice(0,32).map(b=>(b.title||b.getAttribute('aria-label')||b.innerText||'').slice(0,42)),
    inputs:[...document.querySelectorAll('input,textarea,[contenteditable="true"]')].filter(x=>x.offsetWidth).map(x=>x.getAttribute('placeholder')||x.className.slice(0,55)),
    doubleVerified:(document.body.innerText.match(/DOUBLE_OK/g)??[]).length>=2,
    sample:document.body.innerText.includes('/work'),
    ready:document.querySelectorAll('button').length
  }))
  for(let i=0;i<55;i++){if((await inspect()).ready>6)break;await wait(500)}
  await wait(3500)
  const click=async name=>{
    const ok=await run(name=>{
      const b=[...document.querySelectorAll('button')].find(x=>x.offsetWidth&&(x.title===name||x.getAttribute('aria-label')===name||x.innerText.trim()===name))
      if(!b||b.disabled)return false
      b.click()
      return true
    },name)
    if(!ok)throw Error('button unavailable '+name)
    await wait(1300)
  }
  for(let i=0;i<3;i++){
    if(!(await inspect()).buttons.includes('继续'))break
    await click('继续')
    await wait(800)
  }
  if(mode==='workspaces')await click('选择工作区')
  if(mode==='verify-square'){
    const opened=await run(()=>{
      const matches=[...document.querySelectorAll('span')].filter(el=>el.offsetWidth&&el.childElementCount===0
        &&el.innerText.includes('math.js')&&el.innerText.includes('double'))
      if(matches.length!==1)return false
      matches[0].click()
      return true
    })
    if(!opened)throw Error('Could not identify a unique sample conversation')
    for(let i=0;i<24;i++){
      const state=await run(()=>{
        const text=document.body.innerText
        return {
          sample:text.includes('/work'),
          first:text.split('\n').some(line=>line.trim()==='DOUBLE_OK'),
          second:text.split('\n').some(line=>line.trim()==='SQUARE_OK'),
          submitted:text.includes('node square.test.js'),
        }
      })
      if(Object.values(state).every(Boolean)){
        console.log('PASS Harness window read both turns and dsh-Go request')
        app.exit(0)
        return
      }
      if(i===23)throw Error('Expected both sample turns: '+JSON.stringify(state))
      await wait(500)
    }
  }
  const prompt='仅在 /work 的样例项目中，修复 math.js 的 double，使其返回 x * 2，保持 square 原样。执行 node double.test.js 验证。不要访问其他目录或联网，不要提交。最后简短回答 DOUBLE_OK。'
  if(mode==='compose'||mode==='double'){
    if(process.env.NEKO_SANDBOX_TASK!=='double')throw Error('Set NEKO_SANDBOX_TASK=double only in the isolated sample')
    const type=await run(()=>{
      if(!document.body.innerText.split('\n').includes('work'))return 'wrong workspace'
      const e=[...document.querySelectorAll('[contenteditable="true"],textarea')].find(x=>x.offsetWidth>100)
      if(!e)return 'missing editor'
      e.focus()
      return e.tagName
    })
    if(type==='wrong workspace'||type==='missing editor')throw Error(type)
    const prior=await run(()=>document.activeElement.value??document.activeElement.innerText??'')
    if(!prior.trim())await wc.insertText(prompt)
    else if(prior.trim()!==prompt)throw Error('existing draft')
    await wait(800)
    const text=await run(()=>document.activeElement.value??document.activeElement.innerText??'')
    if(!text.includes('DOUBLE_OK'))throw Error('editor did not accept text')
    if(mode==='double'){
      await click('发送消息')
      console.log('submitted once from Harness window')
      for(let i=0;i<120;i++){
        const state=await run(()=>({
          done:document.body.innerText.match(/DOUBLE_OK/g)?.length??0,
          buttons:[...document.querySelectorAll('button')].filter(x=>x.offsetWidth).map(b=>b.getAttribute('aria-label')||b.title||b.innerText)
              .filter(label=>/停止|拒绝|允许|批准|终止|重试/.test(label)).map(label=>label.slice(0,30))
        }))
        if(i%8===0)console.log(JSON.stringify(state))
        if(state.done>=2&&!state.buttons.some(t=>t.includes('停止')))break
        if(state.buttons.some(t=>t.includes('拒绝')))break
        await wait(1000)
      }
    }
  }
  console.log(JSON.stringify(await inspect()))
  app.exit(0)
}).catch(e=>{console.error(e.message);app.exit(1)})
