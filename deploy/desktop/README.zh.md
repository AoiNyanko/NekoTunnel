# Harness Neko 便携版

这份本地开发版面向 Windows x64 和 Linux x64。完整保留 `app`、`node_modules`、启动脚本和配套的 NekoTunnel。应用未签名，不会接管已安装客户端的 `dsh://`，没有自动更新源。仅运行来自可信构建的文件。

## 从源码组装

1. 在 [Harness 的 neko-tunnel 分支](https://github.com/AoiNyanko/deepseek-harness/tree/e7889743e928320a40df7020761313fa12a55f7e/apps/desktop/packaging) 构建对应平台的本地应用目录。将包含可执行文件和 `resources` 的整个目录放到便携版根目录下，命名为 `app`。保留原来的权限和符号链接。
2. 将本目录的 `start.mjs`、`README.zh.md` 和目标平台的启动脚本复制到便携版根目录。Windows 使用 `Start-Harness.cmd`，Linux 使用 `start-harness`，并确保它可执行。
3. 从同一 Harness 提交复制 `apps/desktop/scripts/neko-desktop.mjs` 到便携版根目录。将 Harness 锁文件解析出的 `js-yaml` 及运行依赖安装在该目录的 `node_modules` 下。不要将开发机上的 pnpm 缓存链接原样复制到另一台机器。
4. 安装配套的 NekoTunnel 目录，按下文操作。验证时以新建的私有目录作为 `--state`，初始化后执行 `--check`。分发时排除该目录及所有设备配置。

## 首次使用

两端各自初始化一次。将服务器配置放在共享工作区以外的私有目录。以下示例使用当前用户主目录的 `server.txt`，请替换为自己的路径。启动器调用随应用附带的 Node.js。设备身份、登录数据和 Electron 用户数据默认保存在各自的 `~/.dsh-neko`。如需其他目录，请为每次命令追加相同的 `--state <私有目录>`。

在 Windows PowerShell 中进入 `Harness-Neko-Windows-x64` 目录。默认查找两级上方的 `NekoTunnel-Windows-x64\resources\app`。

```powershell
.\Start-Harness.cmd --server "$HOME\server.txt"
.\Start-Harness.cmd --check
.\Start-Harness.cmd
```

在 Linux 解压归档后进入 `Harness-Neko-Linux-x64` 目录，以普通用户执行以下命令。默认查找两级上方的 `NekoTunnel-Host-Linux-x64`。

```sh
./start-harness --server "$HOME/server.txt"
./start-harness --check
./start-harness
```

如配套软件放在其他位置，为每条命令追加 `--neko <受信任的 NekoTunnel 目录>`，该目录直接包含 `bin` 和 `bridge`。Windows 可使用 `NekoTunnel-SDK-Windows-x64`。日常启动只需要最后一条命令。初始化不会自动对外共享。

## 连接与断开

首次打开工作区时按应用提示单独完成登录或本机配置。机主进入 **更多 → NekoTunnel → 共享此实例 → 开启共享**，核对本机设备 ID。主控端选择 **连接设备**，输入对应 ID 和临时密码，或将密码留空请求机主同意。开启两步验证时还需输入六位验证码。

点击 **刷新** 查看接入请求。核对公钥和服务后再决定是否同意。完整控制允许以当前系统用户的权限操作文件、执行命令、处理工具审批。仅对可信设备开启共享。为在线会话选择 **授权代批** 后，受托方可以在已连接设备旁进入 **代批请求**。机主可撤销代批，也可按会话单独 **断开连接**，已保存的授权仍然保留。

重新连接同一设备会聚焦已有窗口。关闭远端窗口只释放主控会话，远端任务继续执行。结束共享请使用 **停止共享** 或从菜单完整退出应用。关掉主窗口后应用可能仍在后台运行。

## 更新与恢复

停止共享，完整退出客户端，备份各自的私有目录，再成套替换本地应用和 NekoTunnel。保留原有私有目录路径。移动配套软件后，请将私有目录内 `dsh/profiles/desktop/cordis.patch.yml` 中的插件文件 URL 指向新的 `bridge/plugin.mjs`。用 `--check` 检查文件与目录，再正常启动。更新失败时恢复匹配的版本和私有目录。不要把一台设备的身份复制给另一台设备。
