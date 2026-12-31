// Build self-contained archives from a positive list. Never copy user state.
import {mkdir, copyFile, readFile, chmod, writeFile} from 'node:fs/promises'
import {join,resolve} from 'node:path'
import {pathToFileURL} from 'node:url'
import assert from 'node:assert/strict'

const [platform,build] = process.argv.slice(2)
assert.match(platform,/^(linux|windows)-(x64|arm64)$/)
const windows = platform.startsWith('windows')
const arm = platform.endsWith('arm64')
const manifest = JSON.parse(await readFile('package.json','utf8'))
const crate = await readFile('Cargo.toml','utf8')
assert.equal(crate.match(/^version\s*=\s*"([^"]+)"/m)?.[1],manifest.version,'Rust and SDK versions differ')
const version = process.env.NEKO_LOCAL_VERSION || manifest.version
if(version!==manifest.version)assert.match(version,/^\d+\.\d+\.\d+-dev\.\d+$/)
const out = resolve('dist','NekoTunnel-'+version+'-'+platform)
await mkdir('dist',{recursive:true})
await mkdir(out)
for (const dir of ['bin','docs','bridge','include']) await mkdir(join(out,dir))
const resources = [
  'README.md','LICENSE','package.json','sdk.mjs','events.mjs','files.mjs','include/nekotunnel.h',
  ...['host','embedded','harness','history','managed','desktop','files-cli','plugin','stdio','network'].map(n=>'bridge/'+n+'.mjs'),
  'bridge/cordis.patch.yml','bridge/settings-client.js','bridge/settings.mjs','bridge/lending.mjs','bridge/instances.mjs','bridge/tools-cli.mjs',
  ...['ACCESS','QUICKSTART','INTEGRATIONS','NETWORK','PLUGIN'].map(n=>'docs/'+n+'.md')
]
if(!windows) resources.push('deploy/host.sh')
for (const file of resources) await copyFile(file,join(out,file==='deploy/host.sh'?'host.sh':file))
if(version!==manifest.version)await writeFile(join(out,'package.json'),JSON.stringify({...manifest,version},null,2)+'\n')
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
const addon=join(build,'nekotunnel.node')
const header=await readFile(addon)
assert.equal(windows ? header.readUInt16LE(header.readUInt32LE(0x3c)+4) : header.readUInt16LE(18),
  windows ? (arm?0xaa64:0x8664) : (arm?183:62))
await copyFile(addon,join(out,'bin/nekotunnel.node'))
const plugin=await import(pathToFileURL(join(out,'bridge/plugin.mjs')))
assert.equal(plugin.name,'neko-tunnel')
assert.equal(typeof plugin.apply,'function')
await writeFile(join(out,'VERSION'),version+'\n')
console.log('Checked',platform,'plugin entry and native binaries')

// The DSH installer expects dsh.bundle.patch in the root manifest.
// Keep the CLI/SDK archive and the installable npm tarball distinct.
const pkg=resolve('dist','bundle-'+platform)
await mkdir(pkg)
for(const dir of ['bridge','bin'])await mkdir(join(pkg,dir))
for(const resource of ['LICENSE','sdk.mjs','bin/nekotunnel.node','bridge/cordis.patch.yml','bridge/settings-client.js','bridge/settings.mjs',
    ...['embedded','harness','history','managed','desktop','plugin','lending','instances','tools-cli','network'].map(n=>'bridge/'+n+'.mjs')]){
  await copyFile(join(out,resource),join(pkg,resource))
}
await copyFile('docs/PLUGIN.md',join(pkg,'README.md'))
await writeFile(join(pkg,'package.json'),JSON.stringify({
  name:'@aoinyanko/dsh-nekotunnel',version,type:'module',license:'AGPL-3.0-only',
  description:'NekoTunnel for DeepSeek Harness — encrypted application sharing by RustDesk ID',
  os:[windows?'win32':'linux'],cpu:[arm?'arm64':'x64'],engines:{node:'>=22'},
  main:'./bridge/plugin.mjs',exports:{'.':'./bridge/plugin.mjs','./client':'./bridge/settings-client.js','./package.json':'./package.json','./bridge/cordis.patch.yml':'./bridge/cordis.patch.yml'},
  dsh:{client:{platform:'web',inject:['@deepseek-ai/dsh-client-ui-settings']},bundle:{patch:'./bridge/cordis.patch.yml'}}
},null,2)+'\n')
// The installer imports the settings entry lazily, after the package is installed.
await import(pathToFileURL(join(pkg,'bridge/settings.mjs')))
