# NekoDesk 源码交接

## 0.2.4 之后的接手顺序

先看[当前计划](PLAN.md)。优先处理 **dsh-Go 主控 → 原版 DeepSeek Harness 被控** 的实际使用问题。被控端安装官方 Harness 和 [NekoTunnel 插件](PLUGIN.md) 即可。下文 preview.3 的定制 Harness 仓库与打包步骤仅供复现旧版使用。

当前对照版本为 [NekoTunnel 0.2.4](RELEASE-0.2.4.md) 和 [dsh-Go Android Debug 12311827](https://github.com/AoiNyanko/dsh-Go/releases/tag/android-debug-12311827)。Android 包内的桥接代码固定在 0.2.3，0.2.4 只调整 Web 主控界面。测试包使用公开测试签名，仅用于隔离测试。

### Web 跨机只读历史 · 已调查，暂缓开发

- **触发条件**　主控后端可以经隧道读取目录和历史。浏览器还需访问主控机的独立回环地址才能打开完整原生工作区。浏览器与主控分处两台机器时，浏览器的 `localhost` 指向自己，因而可能看到「只读历史」。该标签不能用来判断隧道断开或被控端拒绝写入。详见[浏览器探测](../bridge/settings-client.js#L211-L216)和[工作区降级](../bridge/settings-client.js#L678-L713)。
- **显示限制**　[历史组件](../bridge/history.mjs#L12-L25)只提取文本块，可能将工具调用等显示为「非文字消息」，也没有按来源区分真人输入和上下文消息。dsh-Go 使用[独立的 Harness 客户端连接](https://github.com/AoiNyanko/dsh-Go/blob/4bef0758e3941239a3662a4673bfe19f0a3d1231/app/lib/remote/neko/neko_host_link.dart#L159-L176)，不依赖浏览器的回环地址探测。
- **后续参考**　原版 Harness 的 [WebWorker 客户端](https://github.com/deepseek-ai/deepseek-harness/blob/fe1994a9894feb384224038199a985798d81b1ce/packages/experimental/webworker-runtime/src/client/index.ts#L134-L171)和 [Host](https://github.com/deepseek-ai/deepseek-harness/blob/fe1994a9894feb384224038199a985798d81b1ce/packages/experimental/webworker-runtime/src/worker-host.ts#L249-L262)展示了自定义请求、双向流和上传通道。普通插件能否在已启动的页面内安全复用第二套原生客户端仍未实测，尤其要隔离同 ID 会话的草稿、审批与终端。
- **重新评估条件**　等[上游多主机接口讨论](https://github.com/deepseek-ai/deepseek-harness/discussions/8404#discussioncomment-20944507)有可用扩展点，或出现明确的跨机 Web 操作需求后再评估。保留现有插件能力，不开放回环端口，不替换主页面的全局连接，不为此改造或维护 Harness Fork。

## 历史交接 · 0.2.0

0.2.0 参阅[发布说明](RELEASE-0.2.0.md)、[中继策略](NETWORK.md)和[插件安装](PLUGIN.md)。[多实例候选版记录](LOCAL-020.md)及以下 preview.3 验收记录供历史对照。

## preview.3

**2026-12-28**　已整理三处配套源码和本地试用构建。先查[计划与验收条件](PLAN.md)，首次安装见[试用指南](QUICKSTART.md)，早期网络基准和旧版本实验保存在[历史记录](HISTORY.md)。

## 12281541 候选包与后续源码

**本批覆盖 Windows SDK、Debian Host 和两个 Android ABI。** 原组合包保留。按 [fbce6bf](https://github.com/AoiNyanko/NekoTunnel/tree/fbce6bf76bb4dab34fa928b0631c1bf0ad2ca0c7) 可取回本批运行时代码和 Android 构建脚本，搭配下表中的 dsh-Go 及 Harness。后续主分支合入了插件打包工作流及 `0.1.0` 的包元数据。此处验收只覆盖 preview.3。核对[四份交付文件的摘要](preview.3-12281541.sha256)。

- Android 两个 ABI 均使用原模拟器匹配的调试签名，统一为 `12281541`。每包验证 20 个 ELF、ZIP 对齐、7 个导出、JNI 关键节、运行时和 APK v2 签名。Android 15 x86_64 从 `12280201` 保留数据升级，设备回读摘要和新包一致，正式版摘要不变。ARM64 仅做离线验证。
- x64 从本机切换到隔离的 Debian Desktop。取消和拒绝均保留原主机，审批队列清空。批准后验证了一条在线连接、既有会话、远端草稿和终端计算结果。切回本机时本机草稿恢复，远端会话归零。另一次自动化审批等待超时后重新发起请求，未复用已过期的批准。远端四套旧测试实例和本轮回显服务均已停止。
- 该批 APK 内的网页版入口可能把「不支持网页版」误报成「尚未连接」。后续 [dsh-Go 4914c7345](https://github.com/AoiNyanko/dsh-Go/commit/4914c7345402db8e0590f429f885365596acd684) 修正提示，未添加浏览器登录功能。定向 Flutter 测试 62 项通过，静态分析通过。扩大到网页测试后，英文面板截图差异和宠物截图导入两项失败，在原始 `e43e02bb3` 上同样复现。外部引擎检测另有一次连接重置。
- Windows、Debian 分别通过 Rust 单测 24、26 项，Node 各 27 项。两端均通过 TCP 反向与主动拨号回环、完整签名登录和审批期限测试。真实两机的显式直连仍失败，自动回落和中继通过，见[网络记录](NETWORK.md)。

## 取回原组合包匹配的源码

| 仓库 | 分支 | 本轮构建依据 |
| --- | --- | --- |
| NekoTunnel | `main` | [109b8d6](https://github.com/AoiNyanko/NekoTunnel/tree/109b8d6138b59fdb98664cbd531a205d707972a2)，适用于以下较早两批组合包 |
| dsh-Go | `neko-tunnel` | [e43e02bb3](https://github.com/AoiNyanko/dsh-Go/tree/e43e02bb3de50cf5d79f2ffe796bc21a14a7e9d7) |
| deepseek-harness | `neko-tunnel` | [e7889743e9](https://github.com/AoiNyanko/deepseek-harness/tree/e7889743e928320a40df7020761313fa12a55f7e)，最新批次从此提交构建两端 Desktop |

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
cargo test --locked --test loopback -- --include-ignored --test-threads=1
$env:NEKO_RUNTIME = (Resolve-Path .\target\release\nekotunnel.exe).Path
node --test tests/*.test.mjs
Remove-Item Env:\NEKO_RUNTIME
```

Linux 下沿用相同的 Cargo 命令。Node 测试命令为 `NEKO_RUNTIME="$PWD/target/release/nekotunnel" node --test tests/*.test.mjs`。

- [应用接入](INTEGRATIONS.md)说明如何让 Web 或 Desktop 共享当前 Host，以及如何构建 Windows、Debian 和 SDK 目录。便携版组装见[启动脚本说明](../deploy/desktop/README.zh.md)。
- [Android 构建](../deploy/ANDROID.md)覆盖运行时、JNI 与 APK。测试包和正式包使用不同的应用 ID。升级前检查目标设备、架构、包名和签名。
- [认证与权限](ACCESS.md)说明白名单、口令、两步验证和代批。用机主提供的服务器配置分别初始化两端。每台设备创建自己的身份，严禁复制私钥或将服务器配置加入仓库。

## 组合包交接 · Android 12280740

**已用解压后的 Windows 和 Debian 组合包完成双向 Desktop 回归。** 接手先看 [Android 验收顺序](PLAN.md) 和 [网络问题](NETWORK.md)。本次没有更换 hbbs、hbbr 或使用个人账号调用模型。

| 场景 | 这次实际核对的结果 |
| --- | --- |
| 两端同时共享 | Windows 与 Debian 各用新配置启动，Debian 使用 Xvfb。通过原生 Desktop 的预加载接口互开隔离窗口，远程窗口没有本机原生接口，再次打开同一设备时聚焦已有窗口 |
| 会话和终端 | 两个方向均在远端工作区创建会话、改名、并发读取 4 次，核对会话 ID 和标题。两端都创建、查询、关闭了 PTY。Windows 通过 dsh-Go 的 Dart 载体和组合包 DLL 续接 Debian 会话，核对工作目录、快照与终端 ID，向该 PTY 写入命令并读回预期输出 |
| 权限和退出 | 双向授予代批、撤销、按连接断开。远程窗口关闭，本机窗口仍可用，申请和会话列表清空，观察 3 秒未重拨。首次自动化脚本在应用退出后等待调试回执，改为监听进程退出后复跑，两端停止共享并正常退出。保留此前已运行的实例 |
| Web 和传输 | 两端分别用编译出的 CLI 加载插件，强制中继下创建和改名会话、各并发读回 4 次、创建并列出终端。SDK 双向 8 路回显，验证拒绝、取消、代批范围和撤权。双向下载 5 MiB + 527 字节样例，中断后各复用 3 MiB，再回传并核对 SHA-256 |
| dsh-Go 和 Android | 更新到路径显示修复后，快切和网络详情测试 27/27。两个 ABI 同为 `12280740`，各检查 20 个 ELF、16 KiB 对齐、7 个接口、JNI 与 PRoot 资源。已有模拟器测试版 `12280201` 与新包签名不同，保留原安装和数据。两份新 APK 都未做设备验收 |

**交付范围**　[本批 SHA-256 清单](preview.3-12280740.sha256) 对应 8 个归档和 2 个 APK，供接收本地试用包的协作者核对。GitHub 仅提供源码、文档和摘要，未发布二进制。桌面端未经发行签名，Android 为调试签名。构建副本中适配了 VS Insiders、同版本 Electron 缓存和编译产物复用。

在收到的试用包根目录运行 `sha256sum --check --ignore-missing preview.3-12280740.sha256`，确认输出包含自己收到的每个文件。Windows 可用 `Get-FileHash` 逐包对照。重新签名或重建后需要另出摘要。

**验收边界**　这次没有完整点选 dsh-Go Flutter 界面，也没有验证真实模型任务、工具审批、任务取消或长时恢复。接入审批和代批验证不能代替 Agent 工具审批。

## 同日较早批次 · Android 12280201 / 12280202

以下结果属于之前的构建，测试次数与最新批次分开记录。

**较早批次的本地试用包。** 桌面程序未做发行签名。Android 使用独立调试签名，应用 ID 为 `io.github.ccch1mneyyy.dsh_app.test`。本轮没有使用个人账号提交模型任务。

| 检查 | 证据 |
| --- | --- |
| Windows 核心 | Rust 单元 24/24、Node 24/24。首次回环套件的 CLI 用例在 TCP 认证后触发外层超时，单独重跑三次通过，完整复跑 2/2。未认定首次超时的原因 |
| Debian 与网络 | Node 24/24。真实网络两方向共 320 次并发会话读取，分 10 轮完成。DLL 和 SO 在真实连接上完成回显、未获授权的代批拒绝和取消。受控丢包及强制直连失败详见[网络记录](NETWORK.md) |
| 审批与文件 | 中继等待 41 秒后批准并回显成功，60 秒过期后不能批准。按连接授权后可处理申请，重复决定只成功一次，取消与撤销生效。64 MiB 文件断开后复用 3 MiB，下载剩余 61 MiB，再回传并核对三份摘要 |
| Windows UI | 启动器首次配置、只读下载、两次空闲重载和关闭通过。两套隔离的原生 Desktop 实例核对重复打开只聚焦一个窗口、远端无本机接口、终端有输入确认及计算输出。机主断开后窗口关闭，8 秒内未自动重连 |
| dsh-Go | 42 项定向 Flutter 测试通过，4 个 Dart 文件分析无问题。打包 Windows 应用连接 Harness，并通过配套 DLL 读取固定历史和终端。网络详情显示 NekoTunnel 和实际可确定的路径 |
| Android | x64 构建号 `12280201`，ARM64 构建号 `12280202`。均核对 JNI 导出、16 KiB 对齐、运行时和签名。Android 15 x86_64 模拟器升级后验证本机启动、远程 Web 手动同意、历史、草稿、P2P 标签和终端。ARM64 未用真机验证 |

该批次运维连接中断时未完成跨机 Desktop 复测。上方最新批次已经补验。Android 设备结果仍按构建号区分。

前次阶段记录另包括 Debian Rust 单元 26/26、回环集成 2/2、Harness Desktop 相关 354 项、两端启动器各 3 项和 Windows 协议检查 1502 项。上述历史计数不计入本轮复跑。

## 安全停用与回退

1. 机主撤销测试代批，断开临时会话并停止共享。单独断开连接不会删除长期授权。需要收回长期权限时按[权限说明](ACCESS.md)撤销。
2. 完整退出托盘应用。手工启动的 CLI、Web 实例和外部运行时由启动者分别关闭。确认测试进程已退出，再移除临时转发。保留用户原有服务和连接。
3. 备份私有配置、会话和草稿。更新或回退时配套更换主程序、原生库、桥接模块和 UI。可直接使用原版 Harness 和正式版 dsh-Go 各自的入口与数据目录。
4. 分享诊断时只附系统、提交号、匿名化路由和复现步骤。不要分享设备配置、临时密码、登录令牌、原始日志或工作区内容。
