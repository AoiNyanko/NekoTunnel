// Run in the release assets directory. Build a single install spec across
// all four targets without an install script or first-start downloads.
import {execFileSync} from 'node:child_process'
import {mkdir, readFile, rename, writeFile} from 'node:fs/promises'
import {createRequire} from 'node:module'
import {resolve} from 'node:path'
import assert from 'node:assert/strict'
const {version} = JSON.parse(await readFile(new URL('../package.json',import.meta.url),'utf8'))
await mkdir('universal')
for (const platform of ['linux','windows']) for (const arch of ['x64','arm64']) {
  const os = platform==='linux'?'linux':'win32'
  const name = 'dsh-nekotunnel-'+version+'-'+platform+'-'+arch+'.tgz'
  const metadata = JSON.parse(execFileSync('tar',['-xOzf',name,'package/package.json'],{encoding:'utf8'}))
  assert.equal(metadata.version,version)
  assert.deepEqual(metadata.os,[os])
  assert.deepEqual(metadata.cpu,[arch])
  const first = platform==='linux' && arch==='x64'
  execFileSync('tar',['-xzf',name,'-C','universal','--strip-components=1',...(first?[]:['package/bin/nekotunnel.node'])])
  const path = 'universal/bin/'+os+'-'+arch+'.node'
  await rename('universal/bin/nekotunnel.node',path)
  if(first)assert.equal(typeof createRequire(import.meta.url)(resolve(path)).hostCommand,'function')
}
const path='universal/package.json'
const manifest=JSON.parse(await readFile(path,'utf8'))
delete manifest.os
delete manifest.cpu
manifest.repository={type:'git',url:'git+https://github.com/AoiNyanko/NekoTunnel.git'}
manifest.publishConfig={access:'public'}
await writeFile(path,JSON.stringify(manifest,null,2)+'\n')
