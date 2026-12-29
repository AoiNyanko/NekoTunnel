// Run against the extracted plugin. Use a disposable profile and loopback
// fixtures so no external registration, model or owner credentials are needed.
import assert from 'node:assert/strict'
import {randomBytes} from 'node:crypto'
import {createSocket} from 'node:dgram'
import {createServer} from 'node:http'
import {once} from 'node:events'
import {execFile} from 'node:child_process'
import {promisify} from 'node:util'
import {fileURLToPath,pathToFileURL} from 'node:url'
import {mkdtemp,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join,resolve} from 'node:path'
import {setTimeout as wait} from 'node:timers/promises'

const root=resolve(process.argv[2])
if(process.argv[3]!=='child'){
  const cases=[
    ['en-US','0',/Sharing · This device is online/],
    ['zh_CN.UTF-8','1',/共享 · 本机已上线/,/API 设备上报 · 设备信息已登记/],
    ['ja-JP','1',/共有 · この端末はオンライン/,/API 端末情報送信 · 端末情報を登録しました/],
    ['ko_KR','1',/공유 · 이 기기가 온라인/,/API 기기 정보 전송 · 기기 정보를 등록했습니다/],
    ['fr-FR','1',/Sharing · This device is online/,/Device reporting · Device information registered/],
  ]
  if(process.platform!=='win32'){
    cases.push(['','1',/共有 · この端末はオンライン/,/API 端末情報送信 · 端末情報を登録しました/])
  }
  const output=await Promise.all(cases.map(async ([NEKO_LOG_LANG,NEKO_DEBUG,ready,uploaded])=>{
    const {stdout,stderr}=await promisify(execFile)(process.execPath,
      [fileURLToPath(import.meta.url),root,'child'],
      {env:{...process.env,NEKO_DEBUG,NEKO_LOG_LANG,LC_ALL:'',LC_MESSAGES:'ja_JP.UTF-8',LANG:'en_US.UTF-8'},
        timeout:60000,windowsHide:true})
    const text=stdout+stderr
    assert.doesNotMatch(text,/127\.0\.0\.1|PRIVATE|READY NekoTunnel|APPROVAL_REQUEST/)
    for(const line of text.trim().split(/\r?\n/)) assert.match(line,/^\[NekoTunnel\] \[(INFO|WARN|DEBUG)\] /)
    assert.match(stdout,ready)
    if(NEKO_DEBUG==='1'){
      assert.match(stderr,uploaded)
    }else{
      assert.doesNotMatch(text,/DEBUG/)
      assert.equal(stderr.match(/HBBS registration · The ID server rejected registration/g)?.length,1)
      assert.match(stderr,/HBBS registration · Service restored after 2 consecutive failures/)
      assert.equal(stderr.match(/API heartbeat · HTTP 503/g)?.length,1)
      assert.match(stderr,/API heartbeat · Service restored after 2 consecutive failures/)
    }
    return stdout.trim()+'\n'+stderr.trim()
  }))
  console.log(output.join('\n'))
  console.log('Plugin console checks passed')
}else{
  const dir=await mkdtemp(join(tmpdir(),'nt-log-'))
  const debug=process.env.NEKO_DEBUG==='1'
  let heartbeat=0, registrations=0
  const broker=createSocket('udp4')
  broker.on('message',(data,peer)=>{
    // RendezvousMessage field 16 (RegisterPkResponse) or 7 (RegisterPeerResponse).
    const reply=data[0]===0x7a
      ? ++registrations<=2&&!debug?[0x82,1,2,8,7]:[0x82,1,0]
      : [0x3a,0]
    broker.send(Buffer.from(reply),peer.port,peer.address)
  })
  const api=createServer((req,res)=>{
    req.resume()
    const failed=req.url.endsWith('/heartbeat')&&++heartbeat<=2&&!debug
    res.writeHead(failed?503:200).end('PRIVATE')
  })
  const cleanup=[]
  try{
    for(const key of ['NEKO_CONFIG','NEKO_DESKTOP_BRIDGE','NEKO_EXTERNAL_RUNTIME','NEKO_SERVICE'])delete process.env[key]
    process.env.DSH_HOME=dir
    broker.bind(0,'127.0.0.1')
    await once(broker,'listening')
    api.listen(0,'127.0.0.1')
    await once(api,'listening')
    const {provisionHost,attachedHost}=await import(pathToFileURL(join(root,'bridge/embedded.mjs')))
    const config=join(dir,'nekotunnel','host.json')
    await provisionHost(config,{
      host:'127.0.0.1:'+broker.address().port,relay:'127.0.0.1:21117',
      api:'http://127.0.0.1:'+api.address().port+'/PRIVATE',
      key:randomBytes(32).toString('base64')})
    const {apply}=await import(pathToFileURL(join(root,'bridge/plugin.mjs')))
    const register=()=>()=>{}
    await apply({webServer:{register},connection:{authentication:{register}},effect(fn){cleanup.push(fn())}})
    assert.ok(attachedHost(config),'Host failed to start after registration')
    const deadline=Date.now()+35000
    while(heartbeat<(debug?1:3)&&Date.now()<deadline)await wait(50)
    await wait(250)
    assert.ok(attachedHost(config),'Host exited during heartbeat retry')
  }finally{
    for(const off of cleanup.reverse())await off?.()
    broker.close()
    api.close()
    await rm(dir,{recursive:true,force:true,maxRetries:4})
  }
}
