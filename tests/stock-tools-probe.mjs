// Fixture for stock-workspace.py. Only installed in a throwaway DSH_HOME.
// No HTTP listener or arbitrary tool dispatch. The caller selects two test
// sessions and the sole permitted invocation is our fixed stdio sample.
import {readFile,writeFile,rename,unlink} from 'node:fs/promises'
import {join} from 'node:path'
import {randomUUID} from 'node:crypto'

export const name='ntqa-observer'
export const inject=['agents','tools']
const match=tool=>/^borrow_[0-9a-f]{12}_mcp__ntqa__sample$/.test(tool.name)

export function apply(ctx){
  const root=process.env.DSH_HOME
  if(!root||process.env.NEKO_TEST_OBSERVER!=='1')throw Error('isolated stock workspace test only')
  const input=join(root,'sample-request.json')
  const output=join(root,'sample-result.json')
  const signal=new AbortController()
  let busy=false
  async function check({selected,unrelated,invoke,sample}){
    if(sample==='history'||sample==='live'){
      const agent=ctx.agents.get(selected)
      for(let i=0;i<(sample==='history'?48:1);i++){
        const turn=sample==='history'?i+1:49
        agent.session.append('turn/start',{turn})
        const text=sample==='history'?'历史样例 '+i:'看看我手机电量'
        agent.session.append('user/message',{id:randomUUID(),role:'user',source:{kind:'user'},
          content:[{type:'text',text}]},{surfaceOp:'append'})
        agent.session.append('turn/end',{turn,reason:{kind:'completed'}})
      }
      return {seeded:true}
    }
    const a=ctx.agents.get(selected),b=ctx.agents.get(unrelated)
    if(!a||!b||a===b)return {agent:false}
    const granted=ctx.tools.getAll(a).filter(match)
    const result={agent:true,selected:granted.length,unrelated:ctx.tools.getAll(b).filter(match).length,
      global:ctx.tools.getAll().filter(match).length}
    if(!invoke||granted.length!==1||result.unrelated||result.global)return result
    const batch=await ctx.tools.execute({agent:a,
      signal:AbortSignal.any([signal.signal,AbortSignal.timeout(24000)]),
      calls:[{type:'tool-call',id:randomUUID(),name:granted[0].name,arguments:'{}'}]})
    const reply=batch.results[0]?.result
    result.passed=reply?.isError!==true&&JSON.stringify(reply?.value??'').includes('NekoTunnel ✓')
    return result
  }
  async function poll(){
    if(busy||signal.signal.aborted)return
    busy=true
    try{
      const text=await readFile(input,'utf8').catch(()=>null)
      if(!text)return
      await unlink(input)
      const body=await check(JSON.parse(text)).catch(()=>({failed:true}))
      await writeFile(output+'.tmp',JSON.stringify(body),{mode:0o600})
      await rename(output+'.tmp',output)
    }finally{busy=false}
  }
  const timer=setInterval(()=>void poll().catch(()=>{}),120)
  ctx.effect(()=>()=>{signal.abort();clearInterval(timer)},'End NekoTunnel tool test')
}
