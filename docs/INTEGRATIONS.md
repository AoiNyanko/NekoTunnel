# 应用接入与复测

先按 [主文档](../README.md) 建立独立身份并通过回显。以下命令从 NekoTunnel 仓库根目录运行。使用发布页二进制时，核对 SHA256SUMS，Windows 改名为 `bin/nekotunnel.exe`，Linux 改名为 `bin/nekotunnel` 并执行 `chmod +x bin/nekotunnel`。也可以直接将 `NEKO_RUNTIME` 指向下载文件的绝对路径。发布包未签名，Linux x86_64 版本在 Debian 构建，依赖 glibc、OpenSSL 3、zlib 和 zstd。

## DeepSeek Harness Desktop

使用配套的 [deepseek-harness 仓库及其 neko-tunnel 分支](https://github.com/AoiNyanko/deepseek-harness/tree/neko-tunnel)及其 `apps/desktop/scripts/neko-desktop.mjs` 启动器。Desktop 主进程、预加载和侧栏入口需要配套构建。保留原版 Desktop 的安装目录和入口。便携版的文件布局见[启动脚本说明](../deploy/desktop/README.zh.md)。以下从 Harness 仓库根目录执行，`NEKO_ROOT` 是 SDK 目录。Linux 的运行时叫 `nekotunnel`，Windows 加 `.exe`。

```bash
neko_desktop() {
  node apps/desktop/scripts/neko-desktop.mjs --state "$HOME/.dsh-neko" \
    --neko "$NEKO_ROOT" --runtime "$NEKO_ROOT/bin/nekotunnel" "$@"
}
neko_desktop --server "$HOME/server.txt"
neko_desktop --check
neko_desktop --desktop "$DESKTOP_EXE"
```

三条命令依次初始化、检查、启动，`--server`、`--check` 与 `--desktop` 互斥。首次创建私有配置时才传 `--server`。日常只用最后一条命令。使用源码模式时省略 `--desktop`，按 Desktop 仓库的 `apps/desktop/README.zh.md` 构建。`--state` 同时确定本地 Harness 配置和设备身份。选择专用目录时，请在这个实例里打开要共享的项目和历史。更新前备份该目录。

侧栏通过 `ctx.slots.inject` 接入 `sidebar.panellist.actions`。`NEKO_DESKTOP_BRIDGE` 让 Host 插件只绑定本机套接字，机主点击共享后才注册。`NEKO_WEB_ROOT` 指向配套的静态客户端，`NEKO_CONFIG` 与 `NEKO_CLIENT_CONFIG` 分别指向主机和控制端。主进程只接受受限的设备操作，按 ID 打开或聚焦独立窗口。远端不加载本机预加载脚本，不获得本机 Host 的控制句柄。完整共享允许对端执行命令、修改文件和回答工具审批。

验证时从两台机器各打开另一台的共享 ID，核对工作区、既有会话 ID 和终端，再从 dsh-Go 核对同一份历史。重开相同 ID 应聚焦已有窗口。远端关窗后，本地主机和其他连接应继续工作。对无头 Web 也重复该组测试。

## DeepSeek Harness 无头 Web 主机

1. 使用下方固定版本，按上游说明构建 CLI 和 Web 界面，先确认本机能启动 `dsh web`。使用单独的系统用户、测试配置和隔离工作区，避免让测试用户访问生产项目。实测使用 Node.js 26。设置 `DSH_BIN_JS` 为已构建的 `deepseek-harness/apps/cli/lib/bin.js` 绝对路径。
2. 保留同一份 host.json 和既有授权。下例为新身份配置连接服务，已有配置先核对，避免重复修改授权导致断线。

```bash
umask 077
state="$HOME/.local/state/nekotunnel"
export NEKO_RUNTIME="$PWD/target/release/nekotunnel"  # 使用预编译版时改为实际路径
export NEKO_CONFIG="$state/host.json"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" service harness "scoped:$state/dsh.sock"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" grant "$CONTROLLER_PUBLIC" harness echo
node bridge/host.mjs "$NEKO_CONFIG" "$DSH_BIN_JS"
```

看到 `READY harness` 后即可连接。插件通过 `ctx.connection.authentication.register` 为每次通过认证的会话分配独立 Peer，断线时注销。它不读取一次性登录链接。保留原有 Web 登录插件和本机账号设置。同一配置已运行 `serve` 时自动复用，退出 Web 只释放自己的桥和 Peer。设置 `NEKO_EXTERNAL_RUNTIME=1` 时只绑定本机端点，要求另有进程运行主机。安装与回退见[试用指南](QUICKSTART.md)。

`connect({config,peer,password:''})` 发起手动请求。`AbortSignal` 取消等待。`managed` 在手动审批、动态验证码和机主主动断开后不会自动重新拨号。应用不得重放写操作或审批决定。已获代批权限的控制端通过 `requests(session,'list')` 和 `requests(session,'approve',id)` 或 `requests(session,'deny',id)` 处理接入，详见[主机权限](ACCESS.md)。控制端的 `attach(ipc)` 只打开现有连接，生命周期由原运行时所有者管理。

## Windows 控制端

使用 README 中的 `NEKO_CONFIG`。准备 Electron 44.11.5 或兼容运行时。Electron 只负责启动器和独立的 Harness 远程窗口，无需改动普通 RustDesk 或上游 Harness Desktop。

```powershell
$env:NEKO_RUNTIME = (Resolve-Path ./target/release/nekotunnel.exe).Path
$env:NEKO_CONFIG = Join-Path $env:LOCALAPPDATA NekoTunnel/client.json
electron ./bridge/desktop.cjs
```

在窗口输入主机 ID 和口令，选择 Harness。若只测协议，可在临时测试进程中提供 `NEKO_PASSWORD` 以及按需提供 `NEKO_OTP`，运行 `node tests/connected.mjs CONFIG HOST_ID auto`。它需要同时授权 echo 和 harness，检查回显、拒绝无凭据请求、Web 入口与 session/list。结束后清除临时环境变量。

## dsh-Go 原生窗口

dsh-Go 在主机设置和侧栏的「网络详情」显示 NekoTunnel 和当前连接已协商的路径。断开或路径未知时显示未确认，不会沿用上一次的路径。P2P 是界面分类，需要区分 QUIC、QUIC6 和 TCP 打洞时请使用实际连接记录。

检出 [dsh-Go 的 neko-tunnel 分支](https://github.com/AoiNyanko/dsh-Go/tree/neko-tunnel)，将仓库放到 NekoTunnel 同级的 `external/dsh-Go`。后文列出了验证过的提交。FFI 和主机切换已在该分支内维护。以下构建命令从 NekoTunnel 根目录执行。

```powershell
cargo build --locked --release
Push-Location ../external/dsh-Go/app
flutter pub get --enforce-lockfile
flutter build windows --release --no-pub
$runner = (Resolve-Path ./build/windows/x64/runner/Release).Path
Pop-Location
Copy-Item ./target/release/nekotunnel.dll $runner
pwsh -File ./deploy/pack.ps1 -Output D:\Applications\NekoTunnel -GoRunner $runner
pwsh -File ./deploy/pack-sdk.ps1 -Output D:\Applications\NekoTunnel-SDK
```

构建使用 Electron 44.11.5，`-Electron` 可指定解压目录，输出必须是新目录。完整版本能独立打开，也可从 NekoTunnel 启动器按 ID 使用独立配置。启动器仅向子进程传递本地能力，原生界面通过 DshHttpCarrier 接入。不要记录或分享 `NEKO_BRIDGE`。若构建时显式加入 `--dart-define=NEKO_TUNNEL_ONLY=true`，该版本只能由启动器打开。

Debian 上独立构建运行时后，在仓库根目录执行 `mkdir -p dist` 和 `bash deploy/pack-host.sh target/release/nekotunnel dist/NekoTunnel-Host`。这会生成一个新目录和同名 tar.gz。主机需另备已构建的 Harness。两端包均不包含设备配置和样例数据。

**早期样例验收** 以下两轮真实任务是旧版记录。本次回归使用隔离样例与固定响应，没有调用真实模型。

1. Harness 窗口发起修复 math.js 的 double 函数。dsh-Go 读回工具结果及完成事件。
2. dsh-Go 原生窗口通过 QUIC 连接，上传小附件后提交一次 square 修复任务。PTY 运行 double.test.js、square.test.js 并检查 Git 差异。另用 SSH 复核，只有 math.js 有修改。
3. 新建 Harness 窗口经 hbbr 读回两轮回复。修正 Hive 读取本机 Host 的问题后，dsh-Go 分别经 QUIC 和 hbbr 重开会话并通过窗口检查。一次 QUIC 读回曾超时，后续重测通过。审批、拒绝与取消另用隔离模型驱动真实工具复测，见[早期记录](HISTORY.md)。

**只读复测** 仅在上述独立样例环境使用。用 `flutter build windows --debug --no-pub --target tool/neko_window_probe.dart` 构建测试入口，设置 `NEKO_PROBE_STATUS` 为私有日志路径、`NEKO_SANDBOX_TASK=readback`。将该程序作为 `node tests/connected.mjs CONFIG HOST_ID auto` 的下一个参数，检查唯一非空闲置样例会话的两轮回复。Harness 端用 `node tests/connected.mjs CONFIG HOST_ID relay ELECTRON_PATH tests/renderer.cjs verify-square`，要求侧栏保留唯一同时含 math.js 和 double 的样例标题。两项检查都不发送新提示。完成后用常规入口重新构建 dsh-Go，避免误用测试程序。

## 通道与认证回归

在源码根目录执行 `cargo test --locked --test loopback -- --ignored --nocapture --test-threads=1`。该组检查只连接本机模拟会合服务。设置 `NEKO_CHECK_IPC=1` 可增加并发 stdio 与策略重载检查。认证用例会等待真实的 60 秒申请期限，再验证 CLI 拒绝迟到的同意。`node --test tests/*.test.mjs` 检查会话隔离、慢请求与空闲重连等，指定 `NEKO_RUNTIME` 后也会检查 CLI 配置导入。

对已授权的专用 echo 测试主机，使用 `python -I tests/native-bridge.py 动态库路径 控制端配置路径 主机ID` 从标准输入读取临时密码。追加 `--cancel` 验证取消手动申请。这两项要求测试主机开启对应认证方式，不配置 TOTP，且只授予 echo，不授予代批。测试文件不会进入发布包。

在带有固定历史和终端的专用测试实例中，可执行 `dart --packages=路径/app/.dart_tool/package_config.json tests/dsh-session.dart 控制端配置 服务器配置串文件 远端ID 会话ID 工作目录 终端ID 预期的历史标记`。使用 dsh-Go 的包配置和配套原生库，临时密码从标准输入读取。测试只核对已有数据，不提交提示、不新建终端。

`tests/setup-window.cjs` 可用 Electron 测试离线首启。`tests/owner-window.cjs` 需要 `NEKO_TEST_SERVER_FILE` 指向允许注册测试身份的服务器配置文件。`tests/desktop-harness.cjs` 需要专用测试控制端 `NEKO_CONFIG`、`NEKO_TEST_PEER` 及该进程的临时 `NEKO_PASSWORD`，用来检查空闲后刷新和远端权限。仅在测试机上运行，日志不得包含凭据。

## 通用 stdio 桥

将使用标准输入输出的应用注册成命名服务。Host 在本地固定程序绝对路径、参数和工作目录，每条流启动一个进程，默认上限四个。控制端只能选择已授权的服务。应用看到原始字节，适配器之间使用四字节大端长度、最多 64 KiB 的数据块和显式结束标记，以兼容 Windows 管道。断线后由应用决定是否重开，桥不会重放请求。

下面的样例需要 Host 安装测试用 @modelcontextprotocol/sdk 1.31.0，MCP_SDK 指向该包的根目录。它只提供返回固定字符串的 sample 工具。保持独立 Host 在线，使用专门的测试身份。grant 会替换此前的授权列表。

```bash
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" service test.mcp "$state/mcp.sock"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" grant "$CONTROLLER_PUBLIC" test.mcp
node bridge/stdio.mjs serve "$state/mcp.sock" "$(command -v node)" "$PWD/tests/stdio-mcp.mjs" fixture "$MCP_SDK"
```

控制端已通过 connect 建立本地 IPC 时，把下列程序及参数填到支持 stdio 的应用中。应用配置中请用绝对路径，CLIENT_IPC 替换为实际本机管道地址。

```sh
node bridge/stdio.mjs attach CLIENT_IPC test.mcp
```

也可让[测试客户端](../tests/stdio-mcp.mjs)自行登录，分别执行 `node tests/stdio-mcp.mjs client CONFIG HOST_ID direct` 和 `node tests/stdio-mcp.mjs client CONFIG HOST_ID relay`。已跨机验证 initialize、tools/list、tools/call 和正常退出。

Node Host 可调用 `registerStdio({ipc,executable,args,cwd,env,limit})`。默认继承 Host 环境并移除 NEKO_ 前缀变量，建议显式提供最小环境与专用系统账户。授权即允许调用目标程序开放的全部功能。stderr 留在 Host。标准输入结束后给程序五秒退出，超时会终止直接子进程。需要管理进程树的服务请使用独立容器或系统服务。

## 只读事件恢复

[events.mjs](../events.mjs) 适用于构建状态等可共享数据。Host 用 `const feed = await registerEvents({ipc})` 注册本地服务，授权例如 build.events，调用 `feed.publish(value)` 发送 JSON，结束时 `await feed.close()`。同一服务的全部授权者共享历史。不要发布凭据、审批或需要隔离的工作区信息。

```js
import {subscribe} from '../events.mjs'

export async function follow(session,after,signal,save){
  for await(const {cursor,value} of subscribe(session,{service:'build.events',after,signal})){
    await save(value,cursor)
  }
}
```

传入 managed 会话可跨重连续订。建议将业务状态和最后已处理的游标一起保存。首次不提供游标时从现存最早一条开始。默认最多保留 1024 条、4 MiB，每帧上限 256 KiB。历史被淘汰、服务重启或游标超前会抛出 NEKO_GAP，调用方应先重新读取应用快照及对应游标。该服务不持久化，不保证业务副作用只执行一次。

## 独立文件服务

在 Host 私有目录内注册普通 IPC 服务。下面沿用同一个 Host，授权命令会替换该公钥之前的所有服务。请根据需要调整清单。修改配置会断开现有连接。

```bash
mkdir -p "$state/share"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" service files.v2 "$state/files.sock"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" grant "$CONTROLLER_PUBLIC" harness files.v2
node bridge/files-cli.mjs serve "$state/files.sock" "$state/share"
```

默认只读，允许新建上传需加 `--allow-upload`。服务进程和 Rust Host 需同时在线。独立启动器选择文件模式，输入主机 ID、口令和远端文件名，在系统对话框中选择本地路径。上传时留空远端名会沿用本地文件名。取消后重新选择相同路径可复用有效分块。未使用一次性验证码时，传输中断后最多自动续传两次。目标已存在时拒绝覆盖。

使用 CLI 时，控制端先按 README 的 `connect` 命令建立本地 IPC，在另一终端使用相同的 IPC 地址。

```sh
node bridge/files-cli.mjs get "$IPC" sample.dat ./download.dat
node bridge/files-cli.mjs put "$IPC" uploaded.dat ./download.dat
```

仅支持单个文件名。默认以硬链接发布已校验的文件。Windows 不能使用硬链接时，同版本 Rust 运行时可执行禁止覆盖的同目录移动。此功能需要本次源码构建的二进制，v0.1.0-alpha.1 尚未包含。断线后重建连接并重复相同参数，保留未完成文件，程序按 1 MiB 块重新校验并在完成时验证整文件。已存在的完整目标不会覆盖。

### Node SDK 自动续传

在受管连接上显式指定 `resumeAttempts`。默认值为 0。每次断开后先等新会话重新鉴权，重新打开文件服务，再比对首次获得的 SHA-256 和本地已有分块。下载和上传共用这一选项。指定的尝试次数仅限本次调用。传输被取消、服务拒绝、文件内容变化、摘要不符或同名文件冲突时停止。普通 RPC 和终端输入不会进入此流程。

```js
import {managed} from './bridge/managed.mjs'
import {download} from './files.mjs'

export async function fetchArtifact({config,peer,password,signal}) {
  const session = await managed({config,peer,password,signal})
  try {
    return await download(session,{
      name:'artifact.zip',path:'./artifact.zip',resumeAttempts:2,signal
    })
  } finally {
    await session.close()
  }
}
```

结果中的 `transferred` 是最后一次连接实际传送的字节数，`reused` 包括之前尝试已完成的分块。`attach(ipc)` 不拥有登录信息，仍需重新连接后手动重复原命令。启用 TOTP 时需重新输入验证码。

**关闭** 退出控制端窗口及托盘实例，对手动启动的服务按 Ctrl+C。外部运行时需单独停止。移交时给新控制端创建独立身份并授权，离开项目的成员使用 `revoke PUBLIC` 撤权。请勿共用设备配置。

## 参考版本

| 用途 | 仓库及固定提交 |
| --- | --- |
| 运行时依赖 | [rustdesk-neko · f247dfabe](https://github.com/AoiNyanko/rustdesk-neko/tree/f247dfabe1e7ed7e74d7a7ebb0a19ae51ba1c790) 与 [hbb_common-neko · 954e0b5](https://github.com/AoiNyanko/hbb_common-neko/tree/954e0b5145049c9ce2fe87fa4941d3291b2f0888) |
| 实验服务器 | [rustdesk-server-neko · adf561d](https://github.com/AoiNyanko/rustdesk-server-neko/tree/adf561d72fd95f088813e0b2cf9a6a962cf4df02) 与 [hbb_common-neko · bc18be5](https://github.com/AoiNyanko/hbb_common-neko/tree/bc18be5027f970723b7661c22239b3b385d3a0c0) |
| Harness Desktop 与 Web | [deepseek-harness · e7889743e9](https://github.com/AoiNyanko/deepseek-harness/tree/e7889743e928320a40df7020761313fa12a55f7e) |
| Windows 与 Android 客户端 | [dsh-Go · e43e02bb3](https://github.com/AoiNyanko/dsh-Go/tree/e43e02bb3de50cf5d79f2ffe796bc21a14a7e9d7) |
| 设计参考，无运行时依赖 | [ds-harness-remote · d80fe26](https://github.com/liguobao/ds-harness-remote/tree/d80fe263a5d577c746f0ca0f748935de02fa3439) |

上游代码和构建要求以各自仓库对应提交为准。
