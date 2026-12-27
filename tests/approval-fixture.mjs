// Local-only model driver for repeatable approval and cancellation tests.
// Run against the isolated test profile. Never load an account or send a
// request outside loopback. The real Agent, PTY, tools and UI are unchanged.
import {createServer,request} from 'node:http'
import {spawn} from 'node:child_process'
import {join} from 'node:path'
import {once} from 'node:events'
import {fileURLToPath,pathToFileURL} from 'node:url'
import {randomBytes} from 'node:crypto'

const [checkout,config]=process.argv.slice(2)
if(!process.env.DSH_HOME?.endsWith('/test-profile'))throw Error('use a disposable test-profile')
const {startMockLlmServer}=await import(pathToFileURL(join(checkout,'packages/test-support/llm-mock-server/lib/index.js')))
const key='sk-'+randomBytes(20).toString('hex')
const opt={host:'127.0.0.1',apiKey:key,repeatLast:true}
const tool=await startMockLlmServer({...opt,sequence:['tool_call_success'],toolName:'bash',
  toolArguments:JSON.stringify({description:'NekoTunnel test marker',command:"printf 'executed\\n' >> /work/approval.log && printf 'neko-approval-ok\\n'",sandbox_permissions:'workspace-write',justification:'Verify the single approval for this disposable workspace.'})})
const normal=await startMockLlmServer({...opt,sequence:['slow_success'],successText:'NekoTunnel test finished.',chunkSize:2,chunkDelayMs:35})
const slow=await startMockLlmServer({...opt,sequence:['slow_success'],successText:'NekoTunnel cancellable fixture. '.repeat(400),chunkSize:3,chunkDelayMs:160})
const server=createServer(async(req,res)=>{
  try{
    const body=[]
    for await(const part of req)body.push(part)
    const data=Buffer.concat(body)
    if(req.method!=='POST'||!req.url.endsWith('/v1/messages'))return res.writeHead(404).end()
    const input=JSON.parse(data.toString())
    const text=JSON.stringify(input.messages.at(-1)?.content??'')
    const tools=!!input.tools?.some(t=>t.name==='bash')
    const upstream=tools&&text.includes('NT_APPROVAL')&&!text.includes('tool_result')?tool:
      tools&&text.includes('NT_STOP')?slow:normal
    console.log('fixture',upstream===tool?'tool':upstream===slow?'slow':'reply')
    const proxy=request(upstream.baseURL+'/v1/messages',{method:'POST',headers:{'x-api-key':key,'content-type':'application/json'}},r=>{
      res.writeHead(r.statusCode,r.headers)
      r.pipe(res)
    })
    proxy.on('error',()=>res.destroy())
    res.on('close',()=>proxy.destroy())
    proxy.end(data)
  }catch{res.writeHead(400).end()}
})
server.listen(0,'127.0.0.1')
await once(server,'listening')
const env={...process.env,DEEPSEEK_BASE_URL:'http://127.0.0.1:'+server.address().port,DEEPSEEK_API_KEY:key}
const child=spawn(process.execPath,[fileURLToPath(new URL('../bridge/host.mjs',import.meta.url)),config,join(checkout,'apps/cli/lib/bin.js')],{env,stdio:'inherit'})
for(const name of ['SIGINT','SIGTERM'])process.once(name,()=>child.kill())
child.on('exit',code=>process.exit(code??1))
