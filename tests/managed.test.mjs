import test from 'node:test'
import assert from 'node:assert/strict'
import {PassThrough} from 'node:stream'
import {managed} from '../bridge/managed.mjs'

function link(open){
  const {promise:done,resolve:close}=Promise.withResolvers()
  return {done,close,open}
}

test('offline requests cannot cross a login boundary, even if an old open finishes late',async t=>{
  const old=Promise.withResolvers()
  const ready=Promise.withResolvers()
  const calls=[]
  const first=link(name=>{calls.push(name);return old.promise})
  const second=link(name=>{calls.push(name);return new PassThrough()})
  const links=[first,second]
  const states=[]
  const session=await managed({onState(state,n){
    states.push([state,n])
    if(state==='connected'&&n===2)ready.resolve()
  }},async()=>links.shift())
  t.after(()=>session.close())
  const prior=session.open('old')
  first.close()
  await first.done
  await assert.rejects(session.open('mutation'),/offline/)
  await ready.promise
  const stale=new PassThrough()
  old.resolve(stale)
  await assert.rejects(prior,/session changed/)
  assert.equal(stale.destroyed,true)
  const next=await session.open('read')
  next.destroy()
  await session.close()
  assert.deepEqual(calls,['old','read'])
  assert.deepEqual(states,[['connected',1],['offline',1],['connected',2],['closed',2]])
})

test('one-time code is never reused and refusal stops retrying',async()=>{
  for(const otp of ['123456',undefined]){
    const first=link()
    let attempts=0
    const session=await managed({otp},async()=>{
      if(++attempts===1)return first
      throw Error('tunnel login refused')
    })
    first.close()
    await session.done
    assert.equal(attempts,otp?1:2)
    await assert.rejects(session.open('test'),/offline/)
  }
})

test('an explicit Host disconnect never redials a retained password',async()=>{
  const first=link()
  let attempts=0
  const session=await managed({password:'test-only'},async()=>{attempts++;return first})
  first.close({ownerDisconnected:true})
  await session.done
  assert.equal(attempts,1)
})

test('a manual grant never generates an automatic second prompt',async()=>{
  const first=link()
  let attempts=0
  const session=await managed({password:''},async()=>{attempts++;return first})
  first.close()
  await session.done
  assert.equal(attempts,1)
})

test('abort cancels pending backoff and closes exactly once',async()=>{
  const controller=new AbortController()
  const first=link()
  let attempts=0,closed=0
  const session=await managed({signal:controller.signal,onState(state){
    if(state==='closed')closed++
  }},async()=>{attempts++;return first})
  first.close()
  await first.done
  controller.abort()
  await session.done
  await session.close()
  assert.equal(closed,1)
  assert.equal(attempts,1)
  await assert.rejects(managed({signal:controller.signal}),{name:'AbortError'})
})
