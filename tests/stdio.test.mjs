import {test} from 'node:test'
import assert from 'node:assert/strict'
import {randomUUID} from 'node:crypto'
import {createConnection} from 'node:net'
import {once} from 'node:events'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {registerStdio} from '../bridge/stdio.mjs'

async function fixture(t,code){
  const ipc=process.platform==='win32'?'\\\\.\\pipe\\neko-'+randomUUID():join(tmpdir(),randomUUID())
  const host=await registerStdio({ipc,executable:process.execPath,args:['-e',code],limit:1})
  t.after(()=>host.close())
  return async ()=>{
    const socket=createConnection(ipc)
    const data=[]
    socket.on('data',b=>data.push(b))
    const done=once(socket,'close').then(()=>Buffer.concat(data))
    await once(socket,'connect')
    return {socket,done}
  }
}

test('stdio refuses additional sessions at capacity and releases on invalid length',{timeout:6000},async t=>{
  const open=await fixture(t,"process.stdout.write('ok');process.stdin.resume()")
  const active=await open()
  await once(active.socket,'data')
  const extra=await open()
  assert.equal((await extra.done).length,0)
  active.socket.write(Buffer.from([0,1]))
  active.socket.write(Buffer.from([0,1]))
  const body=await active.done
  assert.equal(body.subarray(4).toString(),'ok')
})
test('stdio reports failure after delivering the last output',{timeout:6000},async t=>{
  const open=await fixture(t,"process.stdout.write('x');process.exitCode=3")
  const {done}=await open()
  assert.deepEqual(await done,Buffer.from([0,0,0,1,120,255,255,255,255]))
})
test('stdio rejects relative program resolution',async()=>{
  await assert.rejects(registerStdio({ipc:'unused',executable:'node'}),/invalid stdio/)
})
