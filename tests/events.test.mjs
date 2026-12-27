import {test} from 'node:test'
import assert from 'node:assert/strict'
import {randomUUID} from 'node:crypto'
import {createConnection} from 'node:net'
import {once} from 'node:events'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {registerEvents,subscribe} from '../events.mjs'
import {managed} from '../bridge/managed.mjs'

async function setup(t,options={}){
  const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(tmpdir(),randomUUID())
  const host=await registerEvents({ipc,...options})
  let cut
  const link=await managed({},async()=>{
    const {promise:done,resolve:close}=Promise.withResolvers()
    return {done,close,async open(name){
      assert.equal(name,'build.log')
      const s=createConnection(ipc)
      await once(s,'connect')
      cut=()=>{s.destroy();close()}
      return s
    }}
  })
  t.after(async()=>{await link.close();await host.close()})
  return {host,link,cut:()=>cut(),read:(opts={})=>subscribe(link,{service:'build.log',...opts})}
}
test('replay after disconnect continues after delivered cursor and handles split UTF-8', {timeout:6000},async t=>{
  const {host,read,link,cut}=await setup(t)
  const after=host.publish('already processed')
  const stream=read({after})
  host.publish('next')
  const first=(await stream.next()).value
  assert.equal(first.value,'next')
  first.cursor.seq=99
  cut()
  const long='喵'.repeat(50000)
  host.publish(long)
  const cursor=host.publish({done:true})
  assert.equal((await stream.next()).value.value,long)
  assert.deepEqual((await stream.next()).value,{cursor,value:{done:true}})
  assert.equal(link.generation,2)
  await stream.return()
})
test('stale and foreign cursors require a new snapshot, history stays bounded',{timeout:6000},async t=>{
  const {host,read}=await setup(t,{maxEvents:2,maxBytes:350})
  const after=host.cursor
  for(let n=0;n<4;n++)host.publish(n)
  for(const cursor of [after,{...host.cursor,epoch:randomUUID()},{...host.cursor,seq:999}]){
    await assert.rejects(read({after:cursor}).next(),{code:'NEKO_GAP'})
  }
  assert.throws(()=>host.publish('x'.repeat(400)),/too large/)
  const feed=read()
  assert.equal((await feed.next()).value.value,2)
  await feed.return()
})
test('cancel releases an idle subscriber',{timeout:3000},async t=>{
  const {host,read}=await setup(t)
  const controller=new AbortController()
  const feed=read({signal:controller.signal})
  host.publish('start')
  await feed.next()
  const pending=feed.next()
  controller.abort()
  await assert.rejects(pending,{name:'AbortError'})
})
