// Optional test. Only the host needs @modelcontextprotocol/sdk 1.31.0.
import {join} from 'node:path'
import {fileURLToPath,pathToFileURL} from 'node:url'
import {spawn} from 'node:child_process'
import {createInterface} from 'node:readline'
import {once} from 'node:events'
import assert from 'node:assert/strict'
import {connect} from '../sdk.mjs'

const [mode,arg,peer,route='auto']=process.argv.slice(2)
if(mode==='fixture'){
  const sdk=file=>import(pathToFileURL(join(arg,'dist/esm/server',file+'.js')))
  const {McpServer}=await sdk('mcp')
  const {StdioServerTransport}=await sdk('stdio')
  const server=new McpServer({name:'nt-test',version:'1'})
  server.registerTool('sample',{},async()=>({content:[{type:'text',text:'NekoTunnel ✓'}]}))
  await server.connect(new StdioServerTransport())
}else if(mode==='client'){
  const link=await connect({config:arg,peer,route,password:process.env.NEKO_PASSWORD,onStatus:console.error})
  const adapter=fileURLToPath(new URL('../bridge/stdio.mjs',import.meta.url))
  const p=spawn(process.execPath,[adapter,'attach',link.ipc,'test.mcp'],{
    windowsHide:true,timeout:20000,env:{},stdio:['pipe','pipe','inherit']})
  const done=once(p,'close')
  try{
    const lines=createInterface({input:p.stdout})[Symbol.asyncIterator]()
    async function call(id,method,params){
      p.stdin.write(JSON.stringify({jsonrpc:'2.0',id,method,params})+'\n')
      if(id===undefined)return
      const {value}=await lines.next()
      assert.ok(value,'stdio closed before reply')
      const r=JSON.parse(value)
      assert.equal(r.id,id)
      assert.ok(r.result)
      return r.result
    }
    const hello=await call(1,'initialize',{protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'nt-test',version:'1'}})
    assert.equal(hello.serverInfo.name,'nt-test')
    await call(undefined,'notifications/initialized')
    const list=await call(2,'tools/list',{})
    assert.deepEqual(list.tools.map(t=>t.name),['sample'])
    const result=await call(3,'tools/call',{name:'sample',arguments:{}})
    assert.equal(result.content[0].text,'NekoTunnel ✓')
    p.stdin.end()
    assert.equal((await done)[0],0)
    console.log('PASS MCP initialization, list, call and exit')
  }finally{
    if(p.exitCode===null)p.kill()
    await link.close()
  }
}else throw Error('fixture SDK_ROOT | client CONFIG PEER [ROUTE]')
