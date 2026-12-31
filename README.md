# NekoTunnel

**[0.2.4 · 只读工作区与选中态修复](https://github.com/AoiNyanko/NekoTunnel/releases/tag/v0.2.4)**　Windows 和 Linux 的 x64、ARM64 包包含 Cordis Host 插件、独立 CLI、Node SDK 和动态库。参阅[插件安装与管理](docs/PLUGIN.md)与[逐节点中继规则](docs/NETWORK.md)。[dsh-Go Android 测试版](https://github.com/AoiNyanko/dsh-Go/releases)单独提供。

原版 DeepSeek Harness Web 安装后重启 `dsh web`，在本机「设置 → 远程连接 → NekoTunnel」配置服务器、连接远端或共享本机。首次安装默认关闭共享。请只批准可信设备，接入者拥有该 Harness 的完整操作权限。

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.2.4/dsh-nekotunnel.tgz
```

把 RustDesk 的设备连接能力交给应用使用。内嵌运行时或独立的无头进程负责注册 ID、验证签名、打洞、中继和端到端加密。应用按名字打开双工字节流，使用本地 Unix Socket 或 Windows 命名管道接入。无需启动远程桌面，无需配置子网路由。

**本地测试版 0.1.0-preview.3**　支持 Windows 和 Debian 的独立通道、Harness Desktop 与无头 Web 互连，以及 Windows 和 Android 的 dsh-Go 主机快切。先读[试用指南](docs/QUICKSTART.md)、[主机权限](docs/ACCESS.md)和[构建与接入](docs/INTEGRATIONS.md)。[当前计划](docs/PLAN.md)列出剩余验收项，[交接说明](docs/HANDOFF.md)给出配套提交、复测命令和停用方法。请用独立账号和工作区试用。

```text
Harness 远程窗口 / dsh-Go / 自定义应用
      │ 本机 SDK 或二进制 IPC
      ▼
NekoTunnel 控制端 ── RustDesk ID、签名、KX v1 ── NekoTunnel Host
                      QUIC / TCP / hbbr             │
                                           按服务及控制端策略授权
                                                     │
                                   harness / files.v2 / 自定义服务
```

两端使用独立身份，可以与常规 RustDesk 共存。使用现有 Neko hbbs、hbbr。没有修改线上服务器，也没有在普通 RustDesk 客户端里添加 Agent 入口。新通道独立协商 `nekotunnel/1+yamux`，不会悄悄切回传统端口转发。

**主机接入**　支持固定口令、轮换临时密码和机主手动同意。可选 ID 白名单和控制端公钥绑定。机主可以把代批权限授予某次在线连接，也可为指定设备开启验证后恢复代批，随时撤销或断开单个设备。普通通道不依赖 Harness、Flutter 或 Node.js。

## 构建

运行时当前按相邻目录引用 [RustDesk Neko](https://github.com/AoiNyanko/rustdesk-neko/tree/f247dfabe1e7ed7e74d7a7ebb0a19ae51ba1c790) 中的 QUIC 适配、`libs/base` 和 `libs/hbb_common`。在一个空的工作目录运行以下命令。已有这些目录时请核对提交，保留原有工作区。

```sh
git clone https://github.com/AoiNyanko/NekoTunnel.git
git clone --branch neko https://github.com/AoiNyanko/rustdesk-neko.git rustdesk
git -C rustdesk checkout --detach f247dfabe1e7ed7e74d7a7ebb0a19ae51ba1c790
git -C rustdesk submodule update --init libs/hbb_common
cd NekoTunnel
cargo build --release --locked
cargo test --locked
node --test tests/*.test.mjs
cargo test --locked --test loopback -- --ignored --nocapture
```

最后一条在本机模拟会合服务，运行真实的 Host、控制端和重连测试，无需公网账号。更多测试模式见 [运行与回归](docs/HANDOFF.md#运行与回归)。

实测 Rust 1.101.0、Node.js 24 / 26。Rust 核心不依赖 Flutter 或 Electron。Windows 使用 MSVC 和 Windows SDK，Debian 构建需要 C/C++ 工具链、pkg-config、OpenSSL 开发文件等。Node SDK 只使用内置模块。构建好的二进制可以单独部署，也可放进 SDK 的 `bin/`，或以 `NEKO_RUNTIME` 指定绝对路径。

## 最小双机验证

请使用自己的 hbbs 地址、hbbr 地址与 **hbbs 公钥**。下面假设已将二进制加入 PATH。必须为控制端与主机分别创建独立配置。不要复制普通 RustDesk 私钥。配置和口令应保存在当前用户的私有目录，不能提交到仓库。

**Windows 控制端**（PowerShell）

```powershell
$dir = Join-Path $env:LOCALAPPDATA NekoTunnel
New-Item -ItemType Directory -Force $dir | Out-Null
$env:NEKO_CONFIG = Join-Path $dir client.json
nekotunnel -c $env:NEKO_CONFIG init --server $env:HBBS --relay $env:HBBR --key $env:HBBS_PUBLIC_KEY
nekotunnel -c $env:NEKO_CONFIG info
```

下例采用逐台公钥授权。若仅需口令登录，主机可按服务授权通配符 `'*'`，无需传递每台控制端的公钥。两种方式都要校验 hbbs 公钥。

**Debian 主机**（Bash）

```bash
umask 077
mkdir -p "$HOME/.local/state/nekotunnel"
cd "$HOME/.local/state/nekotunnel"
read -rsp 'New host password: ' pw && echo
printf '%s\n' "$pw" | nekotunnel -c host.json init --host --server "$HBBS" --relay "$HBBR" --key "$HBBS_PUBLIC_KEY"
unset pw
nekotunnel -c host.json service echo builtin:echo
nekotunnel -c host.json grant "$CONTROLLER_PUBLIC" echo
nekotunnel -c host.json serve
```

口令至少 12 字节，建议使用随机长口令。记下主机的 `id`，等待 `READY registered`。在 Windows 执行以下检查。

```powershell
$pw = Read-Host -MaskInput 'Host password'
$pw | nekotunnel -c $env:NEKO_CONFIG check $env:HOST_ID --route auto
$pw | nekotunnel -c $env:NEKO_CONFIG check $env:HOST_ID --route relay
Remove-Variable pw
```

检查涵盖服务拒绝、8 流回显、逐字节比对和半关闭。验完后可通过新的 `grant` 移除回显权限。`grant` 替换该公钥的整张服务清单。`revoke PUBLIC` 撤销该控制端的命名服务权限。配置变化会关闭现有连接，重新连接必须再次鉴权。

## 应用接入

- **独立二进制**运行 `nekotunnel -c client.json connect HOST_ID --ipc LOCAL_ENDPOINT --route auto`，密码从标准输入第一行读取。也可以加 `--request-approval` 请求手动同意。Windows 使用 `\\.\pipe\neko-<随机值>`，Linux 使用私有目录下的绝对路径。每个本地连接先写入 `服务名\n`，收到 `OK\n` 后双向收发原始字节。失败或断线时丢弃该流。
- **Node.js Host** 使用 `register(path, handler)` 注册服务端处理器，在主机配置中用 `service NAME PATH` 和 `grant PUBLIC NAME` 显式关联。使用 `serve({config})` 启动子进程，或复用已运行的二进制。需要可信会话标识时使用 `scoped:` 前缀和 `registerScoped`。
- **Node.js 控制端**可用 `attach(ipc)` 共享现有进程，或用 `connect` 为单个应用启动独立连接。SDK 返回的套接字初始暂停，读取时调用 `resume()`、`pipe()` 或异步迭代。

```js
import {connect} from './sdk.mjs'
import {once} from 'node:events'

export async function ping({config,peer,password}) {
  const session = await connect({config,peer,password})
  try {
    const socket = await session.open('echo')
    const reply = once(socket,'data')
    socket.resume()
    socket.write('ping')
    const [data] = await reply
    socket.destroy()
    return data.toString()
  } finally {
    await session.close()
  }
}
```

[应用接入说明](docs/INTEGRATIONS.md) 包含 Harness 插件、dsh-Go 配套分支、独立启动器文件收发、只读事件恢复和通用 stdio 桥。MCP SDK 样例已跨机实测，ACP 尚未实测。连接问题跟踪见[网络排查记录](docs/NETWORK.md)。

## 权限边界

授予 `harness` 等于授予对应 Harness 实例的完整操作权限，包括终端、文件与审批。工作区选择无法隔离主机账户。建议使用专用系统用户或容器。远程应用的身份与权限由签名、服务授权、认证策略和可选 TOTP 共同确定。本地 IPC 和启动器依赖当前操作系统用户的可信边界。

纯隧道默认关闭所有传统入口。Linux 可显式启用兼容文件传输、终端及 TCP 转发，见[权限说明](docs/ACCESS.md)。启用传统终端等于允许通过传统口令登录的客户端执行该系统用户权限下的命令。请勿在未理解差异时开启。

采用 [AGPL-3.0-only](LICENSE)。上游依赖及配套分支见 [参考版本](docs/INTEGRATIONS.md#参考版本)。
