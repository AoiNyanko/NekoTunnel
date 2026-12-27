# NekoTunnel 试用指南 · preview.3

先校验下载包的 SHA-256，再解压到新目录。试用构建未签名。只用机主提供的 RustDesk 服务器配置串或二维码，核对服务器公钥。每个设备分别生成身份，保留普通 RustDesk 客户端及原有设置。

## 选入口

| 目标 | 在哪里操作 |
| --- | --- |
| Windows 独立连接或共享文件 | `NekoTunnel.exe`。运行时和图形界面一起提供 |
| Windows 或 Android 的完整 dsh-Go | 启动 `dsh_go.exe` 或安装对应架构的 APK，进入“远程主机” |
| 在 Harness Desktop 内连接、共享或代批 | 用配套的 Desktop 启动脚本打开，点侧栏里的 NekoTunnel |
| 接入现有无头 Harness | 给 `dsh web` 加载 `bridge/cordis.patch.yml`，见下文 |
| 只用通道、CLI 或 SDK | Windows SDK 包、Debian Host 包的 `bin`、`include` 和 `sdk.mjs` |

## 连接与共享

1. Windows 启动器首次运行时粘贴服务器配置并创建身份。选择 Harness、dsh-Go 或文件传输。收藏只保存设备 ID。文件下载使用单个文件名，相同目录的同名文件不会被覆盖。
2. 输入**被控端展示的共享 ID**。填写临时或固定密码，或留空请求机主同意。已启用二次验证时仍需输入动态验证码。路由通常选自动，直连不通时可以选仅中继。显示的本机控制端 ID 用于白名单。
3. 启动器的“共享本机”默认只开放手动选择的目录，允许获准设备下载该层文件。目录选择不会持久化。请使用没有密钥或私人资料的专用文件夹。共享身份与控制端身份分开。开始后可查看和刷新临时密码、审批、授权代批或断开设备。
4. dsh-Go 选择“连接电脑或服务器”里的 NekoTunnel，导入配置并保存主机。在“切换主机”中点击目标。应用先验证连接并读取会话，再切换工作区。等待时可取消。各主机分别恢复会话和草稿。拒绝或超时时先检查原主机状态，再决定是否重试。
5. 在配套 Harness Desktop 的侧栏打开面板。机主主动开启共享后，获准的设备可**完整控制这一个 Harness 实例**，包括执行命令、修改文件和回答工具审批。另一台电脑输入共享 ID 连接。同一设备再次打开时聚焦原窗口。关闭远端窗口会保留本机 Host 和编辑内容。

允许设备进入 Harness 与同意某一次工具调用是两项决定。请只将完整控制交给可信设备。在线代批默认关闭。机主核对当前连接的 ID、公钥和服务后，可以单独授权。代批设备只能处理服务范围以内的其他设备，断线后授权失效。

## 无头 Web 主机

需要支持 Cordis 补丁的 Harness、配套 CLI 和 Node.js。以下在已解压的 Debian Host 包内执行。`server.txt` 只放服务器配置串。指定一个新私有目录。向同一目录重复运行初始化不会重写已有身份或授权。脚本为新主机配置 `harness` 服务和通配服务许可，仍须通过认证。

```bash
umask 077
state="$HOME/.local/state/neko-web"
export NEKO_RUNTIME="$PWD/bin/nekotunnel"
node bridge/desktop.mjs "$state" "$HOME/server.txt"
export NEKO_CONFIG="$state/host.json"
# 先将 DSH_BIN_JS 设置为已安装的 Harness CLI 入口绝对路径
./host.sh "$NEKO_CONFIG" "$DSH_BIN_JS"
```

也可在预期的工作区里运行下列命令。保留相同的 Harness 用户配置与原有启动参数，先在当前终端把环境变量 `NEKO_ROOT` 设为解压目录。以下两个示例按系统选择。

```sh
dsh web --patch "$NEKO_ROOT/bridge/cordis.patch.yml" --host 127.0.0.1 --port 0 --no-open
```

```powershell
$env:NEKO_RUNTIME = Join-Path $env:NEKO_ROOT 'bin\nekotunnel.exe'
$env:NEKO_CONFIG = Join-Path $env:LOCALAPPDATA 'neko-web\host.json'
node "$env:NEKO_ROOT\bridge\desktop.mjs" (Split-Path $env:NEKO_CONFIG) "$HOME\server.txt"
dsh web --patch "$env:NEKO_ROOT\bridge\cordis.patch.yml" --host 127.0.0.1 --port 0 --no-open
```

已经运行的 Web 进程首次加载插件时需要按原配置重启。无头包装脚本显示 `READY harness`，直接加载插件显示 `READY NekoTunnel`。保密原生 Web 登录链接。插件使用当前进程的独立认证 Peer，已有同一配置的本机运行时会复用。不要为 Desktop 用户另开一个空 Web 实例。

在另一个私有终端中，使用同一主机配置执行 `bin/nekotunnel -c /绝对路径/host.json auth status`，取得 ID、临时密码和在线会话。`requests list` 只返回待审批记录。`requests approve 请求编号`、`requests deny 请求编号` 处理一次接入。`requests delegate 会话UUID`、`requests revoke 会话UUID` 和 `requests disconnect 会话UUID` 只针对选中的在线连接。详见 [权限说明](ACCESS.md)。

## 停用、更新与回退

- 先在机主面板停止共享。若运行时由另一个应用启动，到该应用中停止。无头模式在对应终端按 Ctrl+C。独立启动器退出时关闭它创建的通道和共享。断开设备不改变其长期服务授权。
- 升级前退出应用，备份私有身份、授权、工作区和 Harness 配置。Windows 启动器默认使用 `%LOCALAPPDATA%\NekoTunnel`，Desktop 使用启动脚本的 `--state` 目录。切换版本时成套替换可执行文件、原生库、插件和界面。不要把身份目录放进安装包或提交到 Git。
- 停用 Web 插件时，去掉本次添加的 `--patch` 再按原命令启动。Desktop 可直接从原入口启动原版。回退时使用原安装目录和对应的配置备份。Android 试用包与正式包分开。卸载试用包会清除其中的本地会话与草稿，先备份。
- 本机管理命令仅在机主账号下执行。不要分享 `auth status` 的输出、截图、密码、身份文件或 API 令牌。疑似泄露时先停止共享，撤销相应许可，轮换密码并核查白名单。
