# NekoDesk 源码交接 · preview.3

**2026-12-28**　已整理三处配套源码和本地试用构建。先查[计划与验收条件](PLAN.md)，首次安装见[试用指南](QUICKSTART.md)，早期网络基准和旧版本实验保存在[历史记录](HISTORY.md)。

## 取回匹配的源码

| 仓库 | 分支 | 本轮构建依据 |
| --- | --- | --- |
| NekoTunnel | `main` | [109b8d6](https://github.com/AoiNyanko/NekoTunnel/tree/109b8d6138b59fdb98664cbd531a205d707972a2)，后续仅更新文档 |
| dsh-Go | `neko-tunnel` | [e43e02bb3](https://github.com/AoiNyanko/dsh-Go/tree/e43e02bb3de50cf5d79f2ffe796bc21a14a7e9d7) |
| deepseek-harness | `neko-tunnel` | [e7889743e9](https://github.com/AoiNyanko/deepseek-harness/tree/e7889743e928320a40df7020761313fa12a55f7e)，复用已打包的 Desktop 应用，核对相应启动脚本 |

配套代码均在 Git 分支上。已有旧版 dsh-Go 时先查看工作区和远端，避免重复叠加同一变更。Harness Web 使用的 `bridge/cordis.patch.yml` 是运行时插件配置，启动和打包都要保留。除这三处源码外，构建还需要[固定版本的 RustDesk Neko 及子模块](../README.md#构建)。

在空目录中准备以下布局。现有仓库优先检查提交和本地修改，然后再决定是否快进。

```sh
git clone --branch main https://github.com/AoiNyanko/NekoTunnel.git nekotunnel
git clone --branch neko https://github.com/AoiNyanko/rustdesk-neko.git rustdesk
git -C rustdesk checkout --detach f247dfabe1e7ed7e74d7a7ebb0a19ae51ba1c790
git -C rustdesk submodule update --init libs/hbb_common
git clone --branch neko-tunnel https://github.com/AoiNyanko/dsh-Go.git external/dsh-Go
git clone --branch neko-tunnel https://github.com/AoiNyanko/deepseek-harness.git external/deepseek-harness
```

## 运行与回归

使用 Rust、Node.js 22 或更高版本及 RustDesk 的本机构建依赖。在 `nekotunnel` 中运行以下命令。两项集成测试会启动回环服务和一次性身份，其中一项要等满 60 秒的审批期限。指定 `NEKO_RUNTIME` 后 Node 测试也会检查 CLI 导入和服务策略。

```powershell
cargo build --locked --release
cargo test --locked --lib
cargo test --locked --test loopback -- --ignored
$env:NEKO_RUNTIME = (Resolve-Path .\target\release\nekotunnel.exe).Path
node --test tests/*.test.mjs
Remove-Item Env:\NEKO_RUNTIME
```

Linux 下沿用相同的 Cargo 命令。Node 测试命令为 `NEKO_RUNTIME="$PWD/target/release/nekotunnel" node --test tests/*.test.mjs`。

- [应用接入](INTEGRATIONS.md)说明如何让 Web 或 Desktop 共享当前 Host，以及如何构建 Windows、Debian 和 SDK 目录。便携版组装见[启动脚本说明](../deploy/desktop/README.zh.md)。
- [Android 构建](../deploy/ANDROID.md)覆盖运行时、JNI 与 APK。测试包和正式包使用不同的应用 ID。升级前检查目标设备、架构、包名和签名。
- [认证与权限](ACCESS.md)说明白名单、口令、两步验证和代批。用机主提供的服务器配置分别初始化两端。每台设备创建自己的身份，严禁复制私钥或将服务器配置加入仓库。

## 本轮证据及局限

**本地试用包，2026-12-28。** 桌面程序未做发行签名。Android 使用独立调试签名，应用 ID 为 `io.github.ccch1mneyyy.dsh_app.test`。本轮没有使用个人账号提交模型任务。

| 检查 | 证据 |
| --- | --- |
| Windows 核心 | Rust 单元 24/24、Node 24/24。首次回环套件的 CLI 用例在 TCP 认证后触发外层超时，单独重跑三次通过，完整复跑 2/2。未认定首次超时的原因 |
| Debian 与网络 | Node 24/24。真实网络两方向共 320 次并发会话读取，分 10 轮完成。DLL 和 SO 在真实连接上完成回显、未获授权的代批拒绝和取消。受控丢包及强制直连失败详见[网络记录](NETWORK.md) |
| 审批与文件 | 中继等待 41 秒后批准并回显成功，60 秒过期后不能批准。按连接授权后可处理申请，重复决定只成功一次，取消与撤销生效。64 MiB 文件断开后复用 3 MiB，下载剩余 61 MiB，再回传并核对三份摘要 |
| Windows UI | 启动器首次配置、只读下载、两次空闲重载和关闭通过。两套隔离的原生 Desktop 实例核对重复打开只聚焦一个窗口、远端无本机接口、终端有输入确认及计算输出。机主断开后窗口关闭，8 秒内未自动重连 |
| dsh-Go | 42 项定向 Flutter 测试通过，4 个 Dart 文件分析无问题。打包 Windows 应用连接 Harness，并通过配套 DLL 读取固定历史和终端。网络详情显示 NekoTunnel 和实际可确定的路径 |
| Android | x64 构建号 `12280201`，ARM64 构建号 `12280202`。均核对 JNI 导出、16 KiB 对齐、运行时和签名。Android 15 x86_64 模拟器升级后验证本机启动、远程 Web 手动同意、历史、草稿、P2P 标签和终端。ARM64 未用真机验证 |

**验收边界。** 前次开发构建做过 Windows 与 Debian 双向原生窗口联调，Debian 使用 Xvfb。新包的两端启动及双向 Web 已复验。中途运维连接中断，未完成新包的跨机 Desktop 双向复测和远端停机确认。最终 x64 的 Desktop 切换拒绝与批准也需补测。不能用同机或前一次构建的结果替代这些项目。

前次阶段记录另包括 Debian Rust 单元 26/26、回环集成 2/2、Harness Desktop 相关 354 项、两端启动器各 3 项和 Windows 协议检查 1502 项。上述历史计数不计入本轮复跑。

## 安全停用与回退

1. 机主撤销测试代批，断开临时会话并停止共享。单独断开连接不会删除长期授权。需要收回长期权限时按[权限说明](ACCESS.md)撤销。
2. 完整退出托盘应用。手工启动的 CLI、Web 实例和外部运行时由启动者分别关闭。确认测试进程已退出，再移除临时转发。保留用户原有服务和连接。
3. 备份私有配置、会话和草稿。更新或回退时配套更换主程序、原生库、桥接模块和 UI。可直接使用原版 Harness 和正式版 dsh-Go 各自的入口与数据目录。
4. 分享诊断时只附系统、提交号、匿名化路由和复现步骤。不要分享设备配置、临时密码、登录令牌、原始日志或工作区内容。
