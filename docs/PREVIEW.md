# NekoTunnel 本地试用

> 本页保留早期版本的记录。当前安装、认证、停用和回退请读[试用指南](QUICKSTART.md)和[权限说明](ACCESS.md)。

运行 Windows x64 目录中的 `NekoTunnel.exe`。保留同级目录和文件，应用自带 Electron、无头运行时和 Windows dsh-Go。preview.2 和仅限启动器的构建会在单独打开 dsh_go.exe 时退出。独立完整版可以直接打开，在“远程主机 → NekoTunnel”添加主机。启动器的样例凭据与 dsh-Go 独立版身份分开。Harness 远程窗口加载开发机上的官方 Web 界面，普通 RustDesk 和本机 Harness 不受影响。

## 已配置的开发机

1. 核对设备 ID。仅配置过样例的 Windows 用户能看到“使用本机保护的样例凭据”。保持勾选，动态验证码留空。改选其他 ID 时需用对应的口令。
2. 选择 Harness，点“连接工作区”。如果出现首次引导，按界面继续。打开历史中修复 math.js 的会话，检查 DOUBLE_OK 和 SQUARE_OK 两轮回复。
3. 保持启动器运行，选择 dsh-Go 再连接。选择同一工作区和会话。终端可运行 `pwd`、`git diff -- math.js`、`node double.test.js && node square.test.js`。本次样例的 /work 是独立副本。
4. 在启动器查看各条连接的实际路径。用“断开”结束一条，另一条应仍能操作。关闭任一远程窗口也会结束对应连接，关闭启动器则关闭全部连接。远端任务由 Harness 管理。重连后先查历史，避免重复发送命令或批准。
5. 文件传输可下载 `sample.txt`，对应样例的 /work/share。上传只允许在这个共享目录内创建新文件。传输中取消后选回相同的名称和路径，程序会校验并复用已有分块。

查看历史、打开终端和传文件无需登录模型账号。要发起新的模型任务，请先在 Harness 远程窗口的账号设置里登录 DeepSeek，按弹出的官方页面完成授权。账号授权保存在开发机的隔离样例环境中，所有获准完整控制这个实例的客户端都能使用它。仅在 `/work` 运行短任务，实际提交会消耗模型额度。试用后请在 Harness 里退出账号。关闭启动器不会退出模型账号。

推荐自动选择路径。若强制 TCP 直连超时，改用仅中继。QUIC 偶发请求超时尚未稳定复现。需要验证码的连接断开后要重新登录。文件下载和上传均不替换已有文件。

## 新机器或新身份

测试包不含设备身份、密码、模型凭据和项目数据。新构建支持直接粘贴 RustDesk 的服务器配置，手机可在 dsh-Go 内扫描服务器二维码。服务端开放通配授权时，不需要逐台复制控制端公钥。Windows 首次打开时输入可信的 hbbs、hbbr 地址（包含端口）和 hbbs 公钥。若采用逐台授权，创建后复制本机公钥，请主机管理员授权。当前用户的默认配置为 `%LOCALAPPDATA%\NekoTunnel\client.json`，请勿分享。

Linux 主机需要已构建的 DeepSeek Harness、Node.js 26 和运行时系统库。解压 Host 包，在专用测试用户下执行。下面的地址、公钥和控制端公钥变量由部署者填写。已有 Host 配置时跳过 init。grant 会替换该公钥的全部授权。

```bash
cd NekoTunnel-Host
chmod +x bin/nekotunnel
umask 077
state="$HOME/.local/state/nekotunnel"
mkdir -p "$state"
config="$state/host.json"
read -rsp 'Host password (at least 12 characters): ' pass
printf '%s\n' "$pass" | bin/nekotunnel -c "$config" init --host --server "$HBBS" --relay "$HBBR" --key "$HBBS_PUBLIC"
unset pass
bin/nekotunnel -c "$config" service harness "scoped:$state/dsh.sock"
bin/nekotunnel -c "$config" grant "$CONTROLLER_PUBLIC" harness
bash host.sh "$config" "$HOME/deepseek-harness/apps/cli/lib/bin.js"
```

只将 harness 授予可信设备，它给出整个 Harness 实例的操作权限，包括文件、审批和终端。通用启动脚本使用当前用户的 Harness 环境，**不会自行隔离**。需要专用用户或容器来限制访问。样例开发机另有隔离配置。

## 停止与卸载

- Windows 退出启动器，再移除应用目录即可。更新时先解压到新目录，验证后再移除旧版本。身份和本机状态分别保存在 `%LOCALAPPDATA%\NekoTunnel` 和 `%APPDATA%\NekoTunnel\ui`。保留身份可继续使用原授权。请勿整目录清空已有测试配置。
- Linux 通用脚本用 Ctrl+C 停止。撤权用 `bin/nekotunnel -c "$config" revoke "$CONTROLLER_PUBLIC"`。先停止进程再替换程序，保留主机配置、项目和 Harness 数据。试用环境使用独立限时运行脚本，结束试用后可另行撤权。
- 样例凭据仅绑定已配置的控制端和样例 ID，由 Windows 当前用户保护。要移除本机快捷登录，请删除 `%LOCALAPPDATA%\NekoTunnel\sample.bin`。手动输入的密码不会保存。
