# 应用接入与复测

先按 [主文档](../README.md) 建立独立身份并通过回显。以下命令从 NekoTunnel 仓库根目录运行。使用发布页二进制时，核对 SHA256SUMS，Windows 改名为 `bin/nekotunnel.exe`，Linux 改名为 `bin/nekotunnel` 并执行 `chmod +x bin/nekotunnel`。也可以直接将 `NEKO_RUNTIME` 指向下载文件的绝对路径。发布包未签名，Linux x86_64 版本在 Debian 构建，依赖 glibc、OpenSSL 3、zlib 和 zstd。

## DeepSeek Harness 主机

1. 使用下方固定版本，按上游说明构建 CLI 和 Web 界面，先确认本机能启动 `dsh web`。使用单独的系统用户、测试配置和隔离工作区，避免让测试用户访问生产项目。实测使用 Node.js 26。设置 `DSH_BIN_JS` 为已构建的 `deepseek-harness/apps/cli/lib/bin.js` 绝对路径。
2. 停止先前单独启动的 `serve`。保留同一份 host.json 和控制端授权公钥。以下命令由插件启动运行时。

```bash
umask 077
state="$HOME/.local/state/nekotunnel"
export NEKO_RUNTIME="$PWD/target/release/nekotunnel"  # 使用预编译版时改为实际路径
export NEKO_CONFIG="$state/host.json"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" service harness "scoped:$state/dsh.sock"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" grant "$CONTROLLER_PUBLIC" harness echo
node bridge/host.mjs "$NEKO_CONFIG" "$DSH_BIN_JS"
```

看到 `READY harness` 后即可连接。若已有独立运行的同身份 Host，设置 `NEKO_EXTERNAL_RUNTIME=1` 再启动插件，避免重复注册。保留官方 Web 登录插件。Cordis 插件从本地服务获得启动链接，控制端不需要保存这条链接。测试完后重新执行 grant 仅保留需要的服务。

## Windows 控制端

使用 README 中的 `NEKO_CONFIG`。准备 Electron 44.11.5 或兼容运行时。Electron 只负责启动器和独立的 Harness 远程窗口，无需改动普通 RustDesk 或上游 Harness Desktop。

```powershell
$env:NEKO_RUNTIME = (Resolve-Path ./target/release/nekotunnel.exe).Path
$env:NEKO_CONFIG = Join-Path $env:LOCALAPPDATA NekoTunnel/client.json
electron ./bridge/desktop.cjs
```

在窗口输入主机 ID 和口令，选择 Harness。若只测协议，可在临时测试进程中提供 `NEKO_PASSWORD` 以及按需提供 `NEKO_OTP`，运行 `node tests/connected.mjs CONFIG HOST_ID auto`。它需要同时授权 echo 和 harness，检查回显、拒绝无凭据请求、Web 入口与 session/list。结束后清除临时环境变量。

## dsh-Go 原生窗口

本仓库仅包含 [增量补丁](../integrations/dsh-go.patch)，请在干净的固定版本上应用一次。以下命令使用 PowerShell、Flutter 3.47.7 与 Windows 桌面构建工具链。

```powershell
$patch = (Resolve-Path ./integrations/dsh-go.patch).Path
git clone https://github.com/ccch1mneyyy/dsh-Go.git ../dsh-Go
git -C ../dsh-Go checkout --detach 9a2c6fe1f1323c2e1cf013cd44e453a0ef8190f2
git -C ../dsh-Go apply --check $patch
git -C ../dsh-Go apply $patch
Push-Location ../dsh-Go/app
flutter pub get
flutter build windows --debug --no-pub
$env:NEKO_GO = (Resolve-Path ./build/windows/x64/runner/Debug/dsh_go.exe).Path
Pop-Location
electron ./bridge/desktop.cjs
```

退出先前的 dsh-Go 窗口和托盘实例，选择 dsh-Go。启动器把临时本机桥接凭据交给子进程，原生界面使用 DshHttpCarrier。不要记录或分享 NEKO_BRIDGE。补丁对应的上游协议版本与主机存在版本差异，当前验证范围见 [交接记录](HANDOFF.md)。

**实际验收** 使用隔离样例仓库，Harness 端发起短任务，模型修复了 math.js 中的 double 函数，Node 单测通过。dsh-Go 的 Dart 客户端读取到同一会话的工具结果及完成事件。另已测原生窗口、创建会话和 PTY 读写。补丁中反向任务探针只完成编译，尚未进行反向模型验收。审批测试夹具也仍待验证。

## 独立文件服务

在 Host 私有目录内注册普通 IPC 服务。下面沿用同一个 Host，授权命令会替换该公钥之前的所有服务。请根据需要调整清单。修改配置会断开现有连接。

```bash
mkdir -p "$state/share"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" service files.v2 "$state/files.sock"
"$NEKO_RUNTIME" -c "$NEKO_CONFIG" grant "$CONTROLLER_PUBLIC" harness files.v2
node bridge/files-cli.mjs serve "$state/files.sock" "$state/share"
```

默认只读，允许新建上传需加 `--allow-upload`。服务进程和 Rust Host 需同时在线。控制端使用 README 的 `connect` 命令建立本地 IPC 后，在另一终端使用相同的 IPC 地址。

```sh
node bridge/files-cli.mjs get "$IPC" sample.dat ./download.dat
node bridge/files-cli.mjs put "$IPC" uploaded.dat ./download.dat
```

仅支持单个文件名。目标目录需支持硬链接。断线后重建连接并重复相同参数，保留未完成文件，程序按 1 MiB 块重新校验并在完成时验证整文件。已存在的完整目标不会覆盖。

**关闭** 退出控制端窗口及托盘实例，对手动启动的服务按 Ctrl+C。外部运行时需单独停止。移交时给新控制端创建独立身份并授权，离开项目的成员使用 `revoke PUBLIC` 撤权。请勿共用设备配置。

## 参考版本

| 用途 | 仓库及固定提交 |
| --- | --- |
| 运行时依赖 | [rustdesk-neko · f247dfabe](https://github.com/AoiNyanko/rustdesk-neko/tree/f247dfabe1e7ed7e74d7a7ebb0a19ae51ba1c790) 与 [hbb_common-neko · 954e0b5](https://github.com/AoiNyanko/hbb_common-neko/tree/954e0b5145049c9ce2fe87fa4941d3291b2f0888) |
| 实验服务器 | [rustdesk-server-neko · adf561d](https://github.com/AoiNyanko/rustdesk-server-neko/tree/adf561d72fd95f088813e0b2cf9a6a962cf4df02) 与 [hbb_common-neko · bc18be5](https://github.com/AoiNyanko/hbb_common-neko/tree/bc18be5027f970723b7661c22239b3b385d3a0c0) |
| Harness Host | [DeepSeek Harness · fe1994a](https://github.com/fujiwaerio/deepseek-harness/tree/fe1994a9894feb384224038199a985798d81b1ce) |
| Flutter 补丁基线 | [dsh-Go · 9a2c6fe](https://github.com/ccch1mneyyy/dsh-Go/tree/9a2c6fe1f1323c2e1cf013cd44e453a0ef8190f2) |
| 设计参考，无运行时依赖 | [ds-harness-remote · d80fe26](https://github.com/liguobao/ds-harness-remote/tree/d80fe263a5d577c746f0ca0f748935de02fa3439) |

上游代码和构建要求以各自仓库对应提交为准。
