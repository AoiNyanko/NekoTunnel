// Operator-driven integration: change the host policy after WAIT, then remove
// the controller grant after RECONNECTED. No stream is retried in this test.
import {managed} from '../bridge/managed.mjs'
import {once} from 'node:events'
import assert from 'node:assert/strict'
import {setTimeout as sleep} from 'node:timers/promises'
const [config,peer]=process.argv.slice(2)
const link=await managed({config,peer,password:process.env.NEKO_PASSWORD,route:'auto',
  onStatus:console.error,onState:(state,n)=>console.log(state,n)})
const timer=setTimeout(()=>{console.error('test timeout');process.exit(2)},180000)
async function echo(value){
  const sock=await link.open('echo')
  const got=once(sock,'data')
  sock.resume()
  sock.write(value)
  assert.equal((await got)[0].toString(),value)
  sock.on('error',()=>{})
  return sock
}
try{
  const first=await echo('first-only')
  const interrupted=new Promise(resolve=>first.once('close',resolve))
  console.log('WAIT')
  await interrupted
  assert.equal(first.destroyed,true)
  for(let i=0;i<160&&link.generation<2;i++)await sleep(200)
  assert.equal(link.generation,2)
  const next=await echo('second-only')
  const closed=new Promise(resolve=>next.once('close',resolve))
  console.log('RECONNECTED')
  await closed
  await link.done
  await assert.rejects(link.open('echo'))
  assert.equal(link.generation,2)
  console.log('PASS reauthentication, old stream closed, revocation')
}finally{clearTimeout(timer);await link.close()}
