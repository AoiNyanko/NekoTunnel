// Build self-contained archives from a positive list. Never copy user state.
import {mkdir, copyFile, readFile, chmod, writeFile} from 'node:fs/promises'
import {join,resolve} from 'node:path'
import {pathToFileURL} from 'node:url'
import assert from 'node:assert/strict'

const [platform,build] = process.argv.slice(2)
assert.match(platform,/^(linux|windows)-(x64|arm64)$/)
const windows = platform.startsWith('windows')
const arm = platform.endsWith('arm64')
const version = JSON.parse(await readFile('package.json','utf8')).version
assert.equal(version,'0.1.0')
const out = resolve('dist','NekoTunnel-'+version+'-'+platform)
await mkdir('dist',{recursive:true})
await mkdir(out)
for (const dir of ['bin','docs','bridge','include']) await mkdir(join(out,dir))
const resources = [
  'README.md','LICENSE','package.json','sdk.mjs','events.mjs','files.mjs','include/nekotunnel.h',
  ...['host','harness','managed','desktop','files-cli','plugin','stdio'].map(n=>'bridge/'+n+'.mjs'),
  'bridge/cordis.patch.yml',
  ...['ACCESS','QUICKSTART','INTEGRATIONS','NETWORK','PLUGIN'].map(n=>'docs/'+n+'.md')
]
if(!windows) resources.push('deploy/host.sh')
for (const file of resources) await copyFile(file,join(out,file==='deploy/host.sh'?'host.sh':file))
if(!windows) await chmod(join(out,'host.sh'),0o755)
for (const file of windows?['nekotunnel.exe','nekotunnel.dll']:['nekotunnel','libnekotunnel.so']) {
  const path = join(build,file)
  const data = await readFile(path)
  if(windows){
    assert.equal(data.readUInt16LE(),0x5a4d)
    const pe=data.readUInt32LE(0x3c)
    assert.equal(data.readUInt32LE(pe),0x4550)
    assert.equal(data.readUInt16LE(pe+4),arm?0xaa64:0x8664)
  }else{
    assert.equal(data.readUInt32BE(),0x7f454c46)
    assert.equal(data.readUInt16LE(18),arm?183:62)
  }
  await copyFile(path,join(out,'bin',file))
  await chmod(join(out,'bin',file),0o755)
}
const plugin=await import(pathToFileURL(join(out,'bridge/plugin.mjs')))
assert.equal(plugin.name,'neko-tunnel')
assert.equal(typeof plugin.apply,'function')
await writeFile(join(out,'VERSION'),version+'\n')
console.log('Checked',platform,'plugin entry and native binaries')
