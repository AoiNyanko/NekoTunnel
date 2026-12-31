"""Two isolated stock DSH Web profiles, a real private relay and a native iframe.

Run after building the plugin with the Node feature. Requires Python Playwright,
Chrome, Node, pnpm and a local dsh CLI. No user profile or model is used.
"""
import argparse
import json
import os
from pathlib import Path
import queue
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from contextlib import ExitStack

from playwright.sync_api import sync_playwright


ROOT = Path(__file__).resolve().parents[1]
ACTIONS = '/api/nekotunnel/settings'


def bundle(folder, addon):
    package = folder / 'package'
    package.mkdir()
    meta = {
        'name': '@aoinyanko/dsh-nekotunnel', 'version': json.loads((ROOT / 'package.json').read_text())['version'],
        'type': 'module', 'main': './bridge/plugin.mjs',
        'exports': {'.': './bridge/plugin.mjs', './client': './bridge/settings-client.js',
                    './package.json': './package.json', './bridge/cordis.patch.yml': './bridge/cordis.patch.yml'},
        'dsh': {'client': {'platform': 'web', 'inject': ['@deepseek-ai/dsh-client-ui-settings']},
                'bundle': {'patch': './bridge/cordis.patch.yml'}},
    }
    (package / 'package.json').write_text(json.dumps(meta), encoding='utf-8')
    shutil.copytree(ROOT / 'bridge', package / 'bridge')
    shutil.copy(ROOT / 'sdk.mjs', package)
    (package / 'bin').mkdir()
    shutil.copy(addon, package / 'bin' / ('win32-x64.node' if os.name == 'nt' else 'linux-x64.node'))
    tgz = folder / 'sample.tgz'
    with tarfile.open(tgz, 'w:gz') as archive:
        archive.add(package, arcname='package')
    return tgz


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
    proc.stdout.close()
    # Windows may keep N-API images mapped for a short time after process exit.
    if os.name == 'nt':
        time.sleep(1)


def launch(stack, cwd, cli, tgz, sdk=None, observer=False):
    cwd.mkdir()
    env = {k: v for k, v in os.environ.items() if k.upper() in (
        'PATH', 'PATHEXT', 'SYSTEMROOT', 'WINDIR', 'COMSPEC', 'TEMP', 'TMP',
        'PROGRAMFILES', 'PROGRAMFILES(X86)', 'PROCESSOR_ARCHITECTURE', 'OS', 'SYSTEMDRIVE')}
    env.update({k: str(cwd) for k in ('USERPROFILE', 'HOME', 'APPDATA', 'LOCALAPPDATA')})
    env.update({'DSH_HOME': str(cwd / 'profile'), 'DSH_TELEMETRY_DISABLED': '1',
                'npm_config_offline': 'true', 'npm_config_fetch_retries': '0',
                'HTTP_PROXY': 'http://127.0.0.1:1', 'HTTPS_PROXY': 'http://127.0.0.1:1',
                'NO_PROXY': '127.0.0.1,localhost', 'NODE_USE_ENV_PROXY': '1'})
    settings = dict(env=env, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                    creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    cmd = [shutil.which('node'), str(cli.resolve())]
    install = subprocess.run([*cmd, 'plugin', '--profile', 'web', 'add', str(tgz)], timeout=60, **settings)
    if install.returncode:
        raise RuntimeError('Plugin install failed')
    start = [*cmd, 'web', '--host', '127.0.0.1', '--port', '0', '--no-open']
    if sdk:
        # This read-only MCP fixture exists only on the lending controller.
        args = [str(ROOT / 'tests' / 'stdio-mcp.mjs'), 'fixture', str(sdk.resolve())]
        (cwd / 'profile' / 'sample.mjs').write_text(
            "export const name='sample',inject=['mcpManager'];"
            "export function apply(ctx){ctx.mcpManager.register('ntqa',{transport:'stdio',"
            "command:process.execPath,args:" + json.dumps(args) + "})}", encoding='utf-8')
        patch = cwd / 'profile' / 'cordis.patch.yml'
        patch.write_text('- insert:\n    - id: sample\n      name: ./sample.mjs\n', encoding='utf-8')
    if observer:
        env['NEKO_TEST_OBSERVER'] = '1'
        shutil.copy(ROOT / 'tests' / 'stock-tools-probe.mjs', cwd / 'profile')
        patch = cwd / 'profile' / 'cordis.patch.yml'
        with patch.open('a', encoding='utf-8') as file:
            file.write('- insert:\n    - id: ntqa-observer\n      name: ./stock-tools-probe.mjs\n')
    proc = subprocess.Popen(start, **settings)
    stack.callback(stop, proc)
    urls = queue.Queue()

    def read_output():
        for line in proc.stdout:
            match = re.search(rb'http://127\.0\.0\.1:\d+/\?token=[^ \x1b\r\n]+', line)
            if match:
                urls.put(match.group().decode())
        urls.put(None)

    threading.Thread(target=read_output, daemon=True).start()
    url = urls.get(timeout=55)
    if not url:
        raise RuntimeError('Stock Web Host did not start')
    return url


def tab(browser, url):
    page = browser.new_page(viewport={'width': 1560, 'height': 980})
    page.set_default_timeout(9000)
    page.route('**/*', lambda r: r.continue_() if re.match(
        r'http://(?:nt-[a-f0-9]+\.)?(?:127\.0\.0\.1|localhost):\d+/', r.request.url) else r.abort())
    page.goto(url, wait_until='domcontentloaded')
    page.get_by_text('继续', exact=True).first.click()
    page.locator('[role=dialog]').get_by_role('button', name='关闭').first.click()
    page.get_by_text('项目与会话', exact=True).first.wait_for()
    return page


def rpc(page, action, **params):
    result = page.evaluate("""async ([endpoint, body]) => {
      const response = await fetch(endpoint, {method:'POST',credentials:'same-origin',
        headers:{'Content-Type':'application/json','X-NekoTunnel':'1'},body:JSON.stringify(body)})
      return response.json()
    }""", [ACTIONS, dict(action=action, **params)])
    if not (result.get('ok') or (action == 'notices' and 'pending' in result)):
        raise RuntimeError('Local action failed: ' + action)
    return result


def session(page, operation, **params):
    result = page.evaluate("""async ([method,request]) => {
      const response=await fetch('/api/'+method,{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({type:'client-request',rpcId:crypto.randomUUID(),method,payload:{args:{request}}})})
      return (await response.json()).result
    }""", [operation if '/' in operation else 'session/' + operation, params])
    assert result['ok']
    return result['value']


def inspect_tools(page, folder, selected, unrelated, invoke):
    request, result = folder / 'sample-request.json', folder / 'sample-result.json'
    tmp = request.with_suffix('.tmp')
    tmp.write_text(json.dumps(dict(selected=selected, unrelated=unrelated, invoke=invoke)), encoding='utf-8')
    tmp.rename(request)
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and not result.exists():
        page.wait_for_timeout(200)
    evidence = json.loads(result.read_text(encoding='utf-8'))
    result.unlink()
    print('Sample tool check', evidence, flush=True)
    assert evidence['agent'] and not evidence['unrelated'] and not evidence['global']
    assert evidence['selected'] == int(invoke)
    if invoke:
        assert evidence['passed']


def seed(page, folder, selected, sample):
    request, result = folder / 'sample-request.json', folder / 'sample-result.json'
    tmp = request.with_suffix('.tmp')
    tmp.write_text(json.dumps(dict(selected=selected, sample=sample)), encoding='utf-8')
    tmp.rename(request)
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and not result.exists():
        page.wait_for_timeout(100)
    assert json.loads(result.read_text())['seeded']
    result.unlink()


def check(a, b, server, observer, mcp):
    click = lambda text: a.get_by_text(text, exact=True).first.click()
    rpc(a, 'save', server=server)
    rpc(b, 'save', server=server)
    if mcp:
        assert any(t['id'] == 'mcp__ntqa__sample' for t in rpc(a, 'status')['tools'])
        assert not rpc(b, 'status')['managed']
    identity = rpc(a, 'status')['profile']['controller']
    rpc(b, 'policy', mode='approve', enabled=True, ids=[identity])
    rpc(b, 'start')
    print('Two stock Hosts ready, sharing restricted to the test controller', flush=True)
    folder = observer.parents[1] / 'fixture'
    folder.mkdir()
    workspace = session(a, 'workspace/create', path=str(folder))['workspace']
    local = session(a, 'create', workspaceId=workspace['workspaceId'])['sessionId']
    seed(a, observer.parents[1] / 'left' / 'profile', local, 'live')
    session(a, 'rename', sessionId=local, title='Local Greeting')
    a.wait_for_timeout(500)
    if not a.get_by_text('Local Greeting', exact=True).first.is_visible():
        a.get_by_text('fixture', exact=True).first.click()
    a.get_by_text('Local Greeting', exact=True).first.click(button='right')
    click('在所有设备搜索同名会话')
    assert a.get_by_label('会话标题', exact=True).input_value() == 'Local Greeting'
    click('清除搜索')
    print('Stock session menu opened a scoped title search', flush=True)
    click('管理设备')
    click('粘贴邀请')
    a.get_by_label('邀请链接', exact=True).fill(rpc(b, 'invite')['invite'])
    click('识别并核对')
    a.get_by_label('备注', exact=True).fill('验收主机')
    click('连接方式 · 自动')
    a.locator('.nt-config select').first.select_option('relay')
    if mcp:
        click('向这台主机出借工具 · 关闭')
        a.get_by_label('mcp__ntqa__sample', exact=True).check()
    click('收藏设备')
    a.get_by_text('验收主机', exact=True).first.wait_for()
    click('连接')
    deadline = time.monotonic() + 24
    while time.monotonic() < deadline:
        pending = rpc(b, 'notices').get('pending', [])
        request = next((p for p in pending if p.get('client_id') == identity), None)
        if request:
            rpc(b, 'approve', id=request['id'])
            break
        a.wait_for_timeout(200)
    else:
        raise RuntimeError('Missing test-only approval')
    click('查看项目')
    remote = rpc(a, 'directory')['remotes'][0]
    projects = rpc(a, 'projects', id=remote['id'])['projects']
    assert projects
    print('Approved relay and read', len(projects), 'remote project(s)', flush=True)
    if mcp:
        b.get_by_text('项目与会话', exact=True).first.click()
        b.get_by_text('管理设备', exact=True).click()
        b.get_by_text('托管工具', exact=True).click()
        b.get_by_text('等待确认', exact=True).wait_for()
        assert rpc(b, 'status')['managed'][0]['approved'] is False
        b.get_by_text('确认接收', exact=True).click()
        b.get_by_text('已允许', exact=True).wait_for()
        print('Host explicitly accepted the MCP offer', flush=True)
    scopes = []
    outcomes = []
    errors = []
    a.evaluate("""() => {
      window._testFrameEvents=[]
      window.addEventListener('message',({data})=>{
        if (data?.channel==='nekotunnel.workspace.v1' && ['ready','failed','shown','selected'].includes(data.kind))
          window._testFrameEvents.push([data.kind,Boolean(data.sessionId)])
      })
    }""")
    a.on('response', lambda r: outcomes.append(('target' if '/__neko/target' in r.url else r.request.method, r.status))
         if r.url.startswith(remote['origin']) else None)
    a.on('pageerror', lambda e: errors.append(type(e).__name__))
    a.on('request', lambda r: scopes.append(r.post_data_json.get('sessionId'))
         if r.url.endswith(ACTIONS) and r.method == 'POST' and r.post_data_json.get('action') == 'scope' else None)
    tree = a.locator('.nt-tree')
    try:
        tree.get_by_text('打开工作区', exact=True).click()
        frame = a.frame_locator('.nt-frame')
        frame.locator('body').wait_for(timeout=16000)
        a.wait_for_function("window._testFrameEvents.some(([key])=>key==='shown')", timeout=35000)
        frame.get_by_role('button', name='新建会话', exact=True).first.wait_for(timeout=16000)
        assert not scopes
        tree.locator('.nt-heading button + button').first.click()
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline and not scopes:
            a.wait_for_timeout(200)
        if not scopes:
            raise RuntimeError('No target frame acknowledgement')
        rows = rpc(a, 'projects', id=remote['id'])['projects']
        assert any(item['id'] == scopes[0] for p in rows for item in p['sessions'])
        print('Embedded session selected in stock Harness', flush=True)
        extra = session(b, 'create', workspaceId=projects[0]['id'])['sessionId']
        assert extra != scopes[0]
        session(b, 'rename', sessionId=extra, title='另一条验收会话')
        click('刷新')
        tree.get_by_text('另一条验收会话', exact=True).first.click()
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline and len(scopes) < 2:
            a.wait_for_timeout(200)
        assert len(scopes) >= 2 and extra == scopes[-1]
        assert a.locator('.nt-frame').count() == 1
        assert not errors
        print('Two distinct session IDs opened without leaving the native frame', flush=True)
        if frame.get_by_text('继续', exact=True).first.is_visible():
            frame.get_by_text('继续', exact=True).first.click()
        if frame.locator('[role=dialog]').get_by_role('button', name='关闭').first.is_visible():
            frame.locator('[role=dialog]').get_by_role('button', name='关闭').first.click()
        action = frame.get_by_role('button', name='新建会话', exact=True).first
        # The native New Session action reuses its most recent blank. Supply a
        # different fresh blank, so the click causes a real selection change.
        blank = session(b, 'create', workspaceId=projects[0]['id'])['sessionId']
        assert blank != extra
        a.wait_for_timeout(900)
        action.click()
        a.wait_for_function("window._testFrameEvents.some(([key])=>key==='selected')", timeout=16000)
        assert len(scopes) >= 3 and extra != scopes[-1]
        print('Stock New Session announced by the child, initial restoration excluded', flush=True)
        if mcp:
            deadline = time.monotonic() + 22
            while time.monotonic() < deadline:
                tool = rpc(b, 'status')['managed'][0]
                if set(scopes).issubset(tool['sessions']):
                    break
                b.wait_for_timeout(400)
            assert tool['online'] and set(scopes).issubset(tool['sessions'])
            unrelated = session(b, 'create', workspaceId=projects[0]['id'])['sessionId']
            assert unrelated not in scopes
            inspect_tools(b, mcp, extra, unrelated, True)
            b.get_by_text('调整本机使用范围', exact=True).click()
            b.get_by_label('筛选本机会话', exact=True).fill(extra)
            rule = b.locator('.nt-rules select')
            rule.select_option('deny')
            b.get_by_text('保存本机规则', exact=True).click()
            b.get_by_text('保存本机规则', exact=True).and_(b.locator(':enabled')).wait_for()
            inspect_tools(b, mcp, extra, unrelated, False)
            rule.select_option('auto')
            b.get_by_text('保存本机规则', exact=True).click()
            b.get_by_text('保存本机规则', exact=True).and_(b.locator(':enabled')).wait_for()
            inspect_tools(b, mcp, extra, unrelated, True)
            b.get_by_text('停用', exact=True).click()
            b.get_by_text('已停用', exact=True).wait_for()
            inspect_tools(b, mcp, extra, unrelated, False)
            b.get_by_text('启用', exact=True).click()
            b.get_by_text('已允许', exact=True).wait_for()
            print('Managed tool session scope and enable/disable passed', flush=True)
        # Simulate a forwarded browser that cannot reach *any* ephemeral listener.
        seed(b, observer, extra, 'history')
        before = list(scopes)
        a.route(re.compile(r'^http://nt-[a-f0-9]+\.localhost:'), lambda route: route.abort())
        click('管理设备')
        click('返回项目')
        tree.locator('.nt-filter select').first.select_option('remote')
        tree.get_by_text('搜索标题', exact=True).click()
        query = tree.get_by_label('会话标题', exact=True)
        query.fill('no-match')
        tree.get_by_text('未找到匹配的会话', exact=True).wait_for()
        query.fill('验收会话')
        tree.get_by_text('另一条验收会话', exact=True).first.click()
        history = a.locator('.nt-history')
        history.get_by_text('历史样例 47', exact=True).wait_for(timeout=21000)
        tree.get_by_text('只读历史', exact=True).wait_for()
        assert not tree.locator('.nt-heading button + button').count()
        assert not tree.get_by_text('打开工作区', exact=True).count()
        selected = tree.locator('.nt-project button[aria-pressed=true]')
        selected.hover()
        a.wait_for_function("""() => {
          const row=document.querySelector('.nt-project button[aria-pressed=true]')
          return row && getComputedStyle(row).backgroundColor==='rgb(40, 71, 153)'
        }""")
        print('Readable selected row and read-only actions passed', flush=True)
        history.get_by_text('加载更早的消息', exact=True).click()
        history.get_by_text('历史样例 0', exact=True).wait_for()
        seed(b, observer, extra, 'live')
        history.get_by_text('看看我手机电量', exact=True).wait_for()
        tree.locator('.nt-filter select').first.select_option('local')
        history.get_by_text('看看我手机电量', exact=True).wait_for()
        assert scopes == before
        print('Controller-only snapshot, paging, live subscription and search passed', flush=True)
        rpc(a, 'close', id=remote['id'])
        a.get_by_text('此设备已断开', exact=True).wait_for()
        history.get_by_text('看看我手机电量', exact=True).wait_for()
        session(b, 'rename', sessionId=extra, title='断开后在原设备继续')
        if mcp:
            b.get_by_text('来源已离线', exact=True).wait_for(timeout=26000)
            assert not rpc(b, 'status')['managed'][0]['online']
            inspect_tools(b, mcp, extra, unrelated, False)
        assert rpc(b, 'status')['sharing']
        print('In-frame navigation and disconnection passed', flush=True)
    except Exception:
        print('History diagnostics', a.locator('.nt-history article').count(), 'messages,',
              a.locator('.nt-history [role=alert]').all_text_contents(), 'filters', tree.locator('select').count(), flush=True)
        print('Frame diagnostics', len(outcomes), 'responses, first statuses', outcomes[:7],
              'unexpected', [r for r in outcomes if r[1]>=400 or r[0]=='target'][:6],
              'messages', a.evaluate('window._testFrameEvents'),
              'page errors', errors[:4], 'scope count', len(scopes), flush=True)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--server-file', type=Path, required=True)
    parser.add_argument('--addon', type=Path, required=True)
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--browser', default='chrome')
    parser.add_argument('--mcp-sdk', type=Path, help='@modelcontextprotocol/sdk for the optional stdio fixture')
    args = parser.parse_args()
    server = args.server_file.read_text(encoding='utf-8-sig').strip()
    with tempfile.TemporaryDirectory(prefix='dsh-stock-ui-') as tmp, ExitStack() as stack:
        folder = Path(tmp)
        tgz = bundle(folder, args.addon)
        left = launch(stack, folder / 'left', args.cli, tgz, args.mcp_sdk, observer=True)
        right = launch(stack, folder / 'right', args.cli, tgz, observer=True)
        play = stack.enter_context(sync_playwright())
        browser = play.chromium.launch(channel=args.browser, headless=True,
                                       args=['--disable-background-networking'])
        stack.callback(browser.close)
        a, b = tab(browser, left), tab(browser, right)
        try:
            observer = folder / 'right' / 'profile'
            check(a, b, server, observer, observer if args.mcp_sdk else None)
        finally:
            rpc(b, 'stop')


if __name__ == '__main__':
    try:
        main()
    except Exception as err:
        # Never log local Web launch URLs, tickets, passwords or profile contents.
        import traceback
        line = traceback.extract_tb(err.__traceback__)
        print('Stock Harness QA failed:', type(err).__name__, 'at',
              [x.lineno for x in line if x.filename == __file__], file=sys.stderr)
        sys.exit(1)
