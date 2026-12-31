import test from 'node:test'
import assert from 'node:assert/strict'
import {request} from 'node:http'
import {admitted,binding} from '../bridge/settings.mjs'
import {harnessClient} from '../bridge/harness.mjs'

test('new relay policy changes require startup consent, legacy defaults keep it',()=>{
  const legacy={id:'123456',uuid:'id',server:'id:21116',key:'key',relay:'id:21117'}
  assert.equal(binding(legacy),binding({...legacy,relay_mode:'',relay_protocol:'auto',relay_rules:[]}))
  assert.equal(binding(legacy),binding({...legacy,legacy_files:null,legacy_terminal:false,legacy_port_forward:false}))
  for(const patch of [{legacy_terminal:true},{legacy_files:'/srv/share'},{legacy_port_forward:true}])
    assert.notEqual(binding(legacy),binding({...legacy,...patch}))
  for(const patch of [{relay_mode:'auto'},{relay_mode:'fixed'},{relay_protocol:'ws'},{relay_rules:[{relay:'id:21117',protocol:'wss'}]}])
    assert.notEqual(binding(legacy),binding({...legacy,...patch}))
})

test('management needs a same-origin, directly connected local owner',()=>{
  const server='http://127.0.0.1:3080',owner={principal:{kind:'owner'}}
  const req={socket:{remoteAddress:'127.0.0.1'},method:'POST',url:'/api/nekotunnel/settings',
    headers:{origin:server,host:'127.0.0.1:3080','content-type':'application/json','x-nekotunnel':'1'}}
  assert.ok(admitted(req,owner,server))
  assert.ok(!admitted(req,undefined,server))
  assert.ok(!admitted(req,{principal:{kind:'user'}},server))
  assert.ok(!admitted({...req,socket:{remoteAddress:'192.0.2.1'}},owner,server))
  assert.ok(!admitted({...req,method:'GET'},owner,server))
  for(const headers of [{origin:'http://localhost:3081'},{origin:'null'},{'x-nekotunnel':undefined},
    {host:'untrusted.example:3080',origin:'http://untrusted.example:3080'},
    {'x-forwarded-for':'127.0.0.1'},{cookie:'neko-session=remote'}]){
    assert.ok(!admitted({...req,headers:{...req.headers,...headers}},owner,server))
  }
})

test('workspace credentials require a fresh single-use launch and stay off URLs',async t=>{
  const browser='http://127.0.0.1:3080'
  const web=await harnessClient({browser,session:{open:()=>assert.fail('unexpected forwarding')}})
  t.after(web.close)
  const {url,ticket}=web.launch()
  const target=new URL(url)
  assert.match(target.hostname,/^nt-[a-f0-9]+\.localhost$/)
  assert.equal(target.search,'')
  assert.ok(!url.includes(web.secret))
  const post=(origin,value)=>new Promise((resolve,reject)=>{
    const body='ticket='+value
    const req=request({hostname:'127.0.0.1',port:target.port,path:target.pathname,method:'POST',headers:{
      host:target.host,origin,'content-length':Buffer.byteLength(body),'content-type':'application/x-www-form-urlencoded'
    }},response=>{response.resume();resolve(response)})
    req.on('error',reject)
    req.end(body)
  })
  assert.equal((await post('http://127.0.0.1:4567',ticket)).statusCode,403)
  assert.equal((await post(browser,'0'.repeat(64))).statusCode,403)
  const first=await post(browser,ticket)
  assert.equal(first.statusCode,303)
  assert.equal(first.headers.location,'/')
  assert.match(first.headers['set-cookie'][0],/HttpOnly; SameSite=Lax/)
  assert.equal((await post(browser,ticket)).statusCode,403)
})
