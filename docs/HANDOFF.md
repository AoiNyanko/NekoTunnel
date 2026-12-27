# NekoDesk 源码交接 · preview.3

**2026-12-27**　当前交付物是三处配套源码。先查[计划与验收条件](PLAN.md)，首次安装见[试用指南](QUICKSTART.md)，早期网络基准和旧版本实验保存在[历史记录](HISTORY.md)。

## 取回匹配的源码

| 仓库 | 分支 | 本轮基准 |
| --- | --- | --- |
| [NekoTunnel](https://github.com/AoiNyanko/NekoTunnel/tree/main) | `main` | [aab1be3](https://github.com/AoiNyanko/NekoTunnel/tree/aab1be301f52bd6e4235658fa8fa21d2f5ece1e5) 包含完整运行时代码和便携版脚本。本页随文档提交更新 |
| [dsh-Go](https://github.com/AoiNyanko/dsh-Go/tree/neko-tunnel) | `neko-tunnel` | [782ce551d](https://github.com/AoiNyanko/dsh-Go/tree/782ce551dab6d201c1648ed617dc8584165721a2) |
| [deepseek-harness](https://github.com/AoiNyanko/deepseek-harness/tree/neko-tunnel) | `neko-tunnel` | [e7889743e9](https://github.com/AoiNyanko/deepseek-harness/tree/e7889743e928320a40df7020761313fa12a55f7e) |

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

| 检查 | 已验证内容 |
| --- | --- |
| NekoTunnel | Windows 24 项、Debian 26 项 Rust 单元测试通过。两端各 2 项回环集成、24 项 Node 测试通过。Windows 原生 DLL 和 Linux 共享库均验证过连接、取消和权限拒绝 |
| 审批与传输 | 真实中继双向等待 41 秒后同一申请可获批，过期后迟到的批准失败。已验证取消、重复决定、撤销代批和单设备断开。八路并发、半关闭与文件断点续传通过。实际网络直连限制见[网络记录](NETWORK.md) |
| Harness | Desktop 相关 354 项测试通过。启动器折行修复在两端各通过 3 项针对性测试。Windows 协议检查 1502 项通过。双向图形联调覆盖窗口隔离、同一设备聚焦、已存在会话和终端，Debian 使用 Xvfb |
| dsh-Go | Windows 及 Android x86_64 测试版验证过会话读取、主机快切、取消和草稿隔离。Android 最近一次主机保活改动后的两 ABI 验收仍在计划内 |

这些结果来自开发期间的分阶段构建。最新源码尚待成套打包并复测。模型相关场景使用隔离工作区与固定响应。实际用户账号登录、付费模型请求、ARM64 真机和公网持续直连均未作为通过项。

## 安全停用与回退

1. 机主撤销测试代批，断开临时会话并停止共享。单独断开连接不会删除长期授权。需要收回长期权限时按[权限说明](ACCESS.md)撤销。
2. 完整退出托盘应用。手工启动的 CLI、Web 实例和外部运行时由启动者分别关闭。确认测试进程已退出，再移除临时转发。保留用户原有服务和连接。
3. 备份私有配置、会话和草稿。更新或回退时配套更换主程序、原生库、桥接模块和 UI。可直接使用原版 Harness 和正式版 dsh-Go 各自的入口与数据目录。
4. 分享诊断时只附系统、提交号、匿名化路由和复现步骤。不要分享设备配置、临时密码、登录令牌、原始日志或工作区内容。
