// Run using the pinned RustDesk-WebClient checkout and its dev dependencies.
// Only browser globals are provided here. No changes to the protocol code.
import {createRequire} from 'node:module'
import {readFileSync,readdirSync} from 'node:fs'
import {join,resolve} from 'node:path'
import assert from 'node:assert/strict'
const [web,peer]=process.argv.slice(2)
const require=createRequire(join(resolve(web),'package.json'))
const {build}=require('esbuild')
const result=await build({entryPoints:[join(web,'src/protocol/auxSession.ts')],bundle:true,
  platform:'node',format:'cjs',write:false,alias:{'@':join(resolve(web),'src'),'libsodium-wrappers':require.resolve('libsodium-wrappers')},
  plugins:[{name:'proto',setup(b){
    b.onResolve({filter:/\.proto\?raw$/},a=>({path:resolve(a.resolveDir,a.path.slice(0,-4)),namespace:'raw'}))
    b.onLoad({filter:/.*/,namespace:'raw'},a=>({contents:readFileSync(a.path,'utf8'),loader:'text'}))
  }}]})
const output=join(process.cwd(),'aux.cjs')
require('node:fs').writeFileSync(output,result.outputFiles[0].contents)
globalThis.window=globalThis
globalThis.location=new URL('http://198.18.0.9:21114')
globalThis.localStorage={getItem:()=>null,setItem:()=>{},removeItem:()=>{}}
const {RustDeskAuxSession}=require(output)
const config={idServer:'198.18.0.9:21116',relayServer:'198.18.0.9:21117',apiServer:location.origin,
  key:readFileSync('id_ed25519.pub','utf8').trim()}
const sample=readFileSync('share/sample')
async function run(mode){
  const {promise,resolve,reject}=Promise.withResolvers()
  const fail=msg=>reject(Error(String(msg)))
  const timer=setTimeout(()=>fail('timed out: '+mode),14000)
  const chunks=[]
  let text='',started=false
  const aux=new RustDeskAuxSession(mode,{id:peer,transport:'ws'},config,'','test',
    process.env.NEKO_PASSWORD,{
      onError:fail,onClosed:fail,onStatus:state=>console.log(mode,state),
      onAuthenticated(){if(mode==='terminal')aux.openTerminal(1,24,80)},
      onTerminalOpened(id,ok){
        if(!ok)return fail('PTY open')
        aux.sendTerminalData(id,Buffer.from("printf 'hello-%s\\n' terminal\r"))
      },
      onTerminalData(id,bytes){
        text+=Buffer.from(bytes).toString()
        if(text.includes('hello-terminal'))resolve()
      },
      onTerminalError:(_,e)=>fail(e),
      onFileDir(_,path,entries){
        if(started)return
        if(!entries.some(e=>e.name==='sample'))return fail('missing sample')
        started=true
        aux.requestDownload(1,'/sample')
      },
      onFileDigest(id,n){aux.confirmDownload(id,n,0)},
      onFileBlock(id,n,bytes){chunks.push(Buffer.from(bytes))},
      onFileError(id,e){
        if(id===4){
          aux.startUpload(5,'/truncated','truncated',sample.length,1)
          aux.sendFileBlock(5,0,sample.subarray(0,512),0)
          aux.sendFileDone(5,0)
        }else if(id===5){
          aux.startUpload(6,'/unordered','unordered',512,1)
          aux.sendFileBlock(6,0,sample.subarray(0,512),1)
          aux.sendFileDone(6,0)
        }else if(id===6)resolve()
        else fail('file '+id+' '+e)
      },
      onFileDone(id){
        if(id===1){
          if(!Buffer.concat(chunks).equals(sample))return fail('incorrect download')
          console.log('PASS download')
          aux.startUpload(2,'/copy','copy',sample.length,1)
          for(let offset=0,n=0;offset<sample.length;offset+=65536)aux.sendFileBlock(2,0,sample.subarray(offset,offset+65536),n++)
          aux.sendFileDone(2,0)
        }else if(id===2){
          aux.startUpload(3,'/empty','empty',0,1)
          aux.sendFileDone(3,0)
        }else if(id===3){
          aux.startUpload(4,'/copy','copy',0,1)
          aux.sendFileDone(4,0)
        }else fail('accepted invalid upload '+id)
      }
    })
  try{await aux.start();await promise}
  finally{clearTimeout(timer);aux.close('done')}
}
await run('terminal')
console.log('PASS terminal')
await run('file')
assert.ok(readFileSync('share/copy').equals(sample))
assert.equal(readFileSync('share/empty').length,0)
assert.deepEqual(readdirSync('share').sort(),['copy','empty','sample'])
console.log('PASS upload, empty, no overwrite, truncated and out-of-order blocks')

