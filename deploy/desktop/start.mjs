/** Companion launcher for trusted local builds of Harness Neko and NekoTunnel. */
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { prepareNekoDesktop } from './neko-desktop.mjs'

try {
  const { values } = parseArgs({ options: {
    state: { type: 'string' }, neko: { type: 'string' }, server: { type: 'string' }, check: { type: 'boolean' },
  } })
  const win = process.platform === 'win32'
  const state = resolve(values.state ?? join(homedir(), '.dsh-neko'))
  const neko = values.neko ? resolve(values.neko) : win
    ? resolve(import.meta.dirname, '..', '..', 'NekoTunnel-Windows-x64', 'resources', 'app')
    : resolve(import.meta.dirname, '..', '..', 'NekoTunnel-Host-Linux-x64')
  const runtime = join(neko, 'bin', win ? 'nekotunnel.exe' : 'nekotunnel')
  const desktop = join(import.meta.dirname, 'app', win ? 'DeepSeek Harness.exe' : 'deepseek-harness')
  if (!existsSync(desktop)) throw new Error('Keep this launcher next to its complete app folder.')
  if (!existsSync(runtime)) throw new Error('Pass --neko <trusted NekoTunnel folder containing bin and bridge>.')
  if (!values.server && !existsSync(join(state, 'host.json'))) {
    throw new Error('First run: add --server <server configuration file>. See README.zh.md for examples.')
  }
  const action = values.server ? ['--server', resolve(values.server)] : values.check ? ['--check'] : ['--desktop', desktop]
  const launch = prepareNekoDesktop(['--state', state, '--neko', neko, '--runtime', runtime, ...action], process.env)
  if (launch) {
    const child = spawnSync(launch.executable, launch.args, { cwd: launch.cwd, env: launch.env, stdio: 'inherit' })
    if (child.error) throw child.error
    process.exitCode = child.status ?? 1
  } else {
    console.log('NekoTunnel profile ready. Start again without --server or --check to open Desktop.')
  }
} catch (error) {
  console.error(error instanceof Error ? error.message : 'Launch failed')
  process.exitCode = 1
}
