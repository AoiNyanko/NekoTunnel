# 早期联调与基准记录

> 这些结果来自早期版本。请先看 [preview.3 交接说明](HANDOFF.md)和[当前计划](PLAN.md)。当前安装、认证、停用和回退请读[试用指南](QUICKSTART.md)和[权限说明](ACCESS.md)。

本地测试包见[启动与试用](PREVIEW.md)。从源码联调时先按 [README](../README.md) 完成双机回显，再按 [接入说明](INTEGRATIONS.md) 运行应用。只接入可信测试环境。无需更换线上 hbbs、hbbr 二进制。

**preview.2 复验** 使用隔离工作区副本，启动器加载官方 Harness Web 界面和 dsh-Go Windows 原生正式构建。两者分别经 QUIC 和强制中继连接，再互换路径。Harness 读回两轮回复，dsh-Go 收到同一会话列表。断开 Harness 后另一个连接仍在线，文件服务可单独下载样例。这个用例不调用模型。官方登录弹窗和回调使用离线夹具验证，真实账号登录和新任务需在试用时复核。上游 Harness Desktop 本体未改动。

## 早期进度

**源码更新** 当前 Windows 和 Android 独立版 dsh-Go 增加了 FFI 路径。配置导入、白名单、口令轮换和传统服务开关见[主机权限和接入](ACCESS.md)。下面的跨机验收记录针对当时的构建，未覆盖新增双栈与 FFI 变更。

| 阶段 | 已实现和验证 | 待验证或尚未实现 |
| --- | --- | --- |
| P0 依赖边界 | 独立 Rust 库和 CLI，Node SDK 可随应用启动或连接已有进程。普通 RustDesk 无业务改动 | 构建仍依赖相邻的 RustDesk Neko 源码 |
| P1 网络 | Host 注册 ID，校验 hbbs 签名、SignedId 和 KX v1 加密。IPv4 QUIC 直连、hbbr TCP 中继、双 NAT 下阻断直连后自动回落均已实测 | 强制 TCP 直连在测试环境超时。IPv6 QUIC 仅做本机回环检查。未覆盖完整 GameViewer 多端口策略、KCP、WebRTC、WSS |
| P2 服务 | 独立设备密钥，控制端签名挑战、口令证明、可选 TOTP、按公钥授权服务。撤权断开及重新登录拒绝通过 | 跨系统用户 IPC 拒绝测试待补。传统入口未用正式 GUI 走完整流程 |
| P3 MUX | yamux 动态流控、8 流双向校验、半关闭、慢消费者和混合负载测试 | 当前吞吐见下表。还需定位中继和大窗口瓶颈，未做通用压缩和 FEC |
| P4 Bridge | Harness 和 dsh-Go 双向改码与读回、附件及 PTY 验证。隔离模型下验证真实工具的单次审批、拒绝、竞态、重连和取消。MCP stdio 已通过 QUIC 和 hbbr 调用样例工具 | ACP 未实测。审批竞态仅覆盖同一授权身份的两条独立连接 |
| P5 恢复 | 重鉴权使旧流失效，取消可中止重连。只读事件以游标恢复，跨机切换中继后连续读回 | 历史有内存上限，重启或游标过期需读快照。无持久化或通用写操作重放 |
| P6 文件 | files.v2 分块和整文件 SHA-256 校验。跨机自动续传及反向上传通过。独立启动器可收发、取消和续传 | 单层文件名，不覆盖已有文件。传统客户端仍走旧协议，未接入 v2 |

跨机 TCP 仍然超时。QUIC 短测通过，先前的 Flutter 请求超时原因尚未确定。详见[连接排查记录和复测命令](NETWORK.md)。本轮变更需从当前工作树构建，已发布的 alpha.1 不含这些新增功能。

## 从代码哪里开始

- [network.rs](../src/network.rs) 负责会合、路由和中继。Host 注册 ID，控制端通过本机生成的公钥获授权，不要求控制端也一直注册在线。
- [identity.rs](../src/identity.rs) 处理加密握手、服务授权和协议扩展。使用扩展字段 31001 协商 `nekotunnel/1+yamux`。若服务器下发 ControlPermissions，仍需满足隧道权限。应用层不再维护第二套设备配对。客户端不以 PORT_FORWARD 暴露任意目的地址。
- [mux.rs](../src/mux.rs) 将一条加密连接切为最多 128 条流，总接收窗口预算 64 MiB，分片 16 KiB。每条流以服务名和换行开始，收到 OK 和换行后才交给应用。[ipc.rs](../src/ipc.rs) 使用本机用户受限的命名管道或 Unix Socket。
- [sdk.mjs](../sdk.mjs) 管理进程、IPC 和服务注册。[managed.mjs](../bridge/managed.mjs) 在无需 TOTP 时可用内存中的口令尝试最多三次重连。应用需重开流、重新订阅，并核实上次写操作是否已执行。
- [plugin.mjs](../bridge/plugin.mjs) 和 [harness.mjs](../bridge/harness.mjs) 对接 Harness 原有 Web 服务。Host 在本地保管登录信息，按已认证会话隔离 Cookie。客户端使用带临时凭据的本机 HTTP 和 WebSocket 桥。
- [files.mjs](../files.mjs) 提供独立文件协议。一次下载总计 12,648,567 字节，断开前完成 3,145,728 字节，重启后仅传输剩余 9,502,839 字节。下载与上传均核对摘要。

### 传统客户端兼容边界

Linux Host 可在私有配置中显式设置 `legacy_terminal` 为 true 或将 `legacy_files` 指向专用共享目录的绝对路径。默认两者关闭。终端允许以 Host 用户运行 Bash PTY。文件服务支持列目录、下载和新建上传，禁止覆盖、删除和重命名。传统会话走原有口令认证，不受命名服务公钥授权约束。启用 TOTP 时禁用传统入口。桌面不可用。传统 TCP 转发支持单流和复用，需要显式开启 `legacy_port_forward`。白名单启用后也检查传统登录报告的 ID，但传统客户端无法提供控制端公钥绑定证明。

[隔离互通测试](../tests/webclient-lab.sh) 在 Linux 用户和网络命名空间内启动真实 hbbs、hbbr 和一次性 Host，以 Node 加载 [WebClient 860ade3](https://github.com/AoiNyanko/RustDesk-WebClient/tree/860ade376d501d9fb2fd7827cfe94f3cd6e39946fa6e620f35ce99891a75f3ee) 原版 RustDeskAuxSession，走 WebSocket 中继。已验证 PTY 命令回显、目录、下载、分块上传和空文件，拒绝同名、截断和乱序。浏览器界面和发行版桌面 GUI 尚未验收。旧版 WebClient 单文件上传省略 Digest，以 Done 结尾，Host 核对路径、文件名、块序号和总大小后才提交。旧协议没有 files.v2 的断点能力。

```bash
# 需要 Node 24+、ip、unshare、bubblewrap，WebClient 目录已执行 npm ci
bash tests/webclient-lab.sh /path/nekotunnel /path/hbbs /path/hbbr /path/RustDesk-WebClient
```

## 双机基准

[原始 36 条记录](bench-windows-debian.jsonl) 来自 Windows 到 Debian 的一次开发期基线，采集后调整过心跳等逻辑。每格取三轮中位数，每轮 60 秒，慢读测试每轮 10 秒。应用总在途窗口为 128 KiB，无压缩。Raw 是同一加密链路跳过 yamux 的受限回显。吞吐按校验的有效数据计算，不能据此推算物理链路上限。

| 路径 | Raw MiB/s | 单流 | 8 流 | 混合 | 空闲 p95 ms | 混合 p95 / p99 ms | 慢读 p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| QUIC | 6.70 | 6.70 | 6.68 | 6.70 | 7.05 | 25.58 / 33.18 | 7.03 |
| hbbr | 1.38 | 1.30 | 1.47 | 1.37 | 81.26 | 89.85 / 100.10 | 88.70 |

使用已授权 `echo` 的测试账户，按 [bench.ps1](../tests/bench.ps1) 复测。不要把口令写入脚本或日志。

```powershell
./tests/bench.ps1 -Bin $env:NEKO_RUNTIME -Config $env:NEKO_CONFIG -Peer $env:HOST_ID -Output ./bench-local.jsonl
```

Linux 网络实验需要支持用户和网络命名空间，以及 ip、nft、tc/netem。脚本创建两侧内网地址相同、独立 NAT 的临时网络。已测试强制中继、直连、阻断对端后自动回落，并在 7 ± 2 ms 延迟、1% 丢包条件下验证 8 流合计 4 MiB 一致性。

```sh
bash tests/nat-lab.sh /absolute/path/nekotunnel /absolute/path/hbbs /absolute/path/hbbr
```

## 本机复测

从仓库根目录执行。建议先按 README 构建 release，尤其是 Windows 无硬链接权限时，文件服务需要同版本二进制。

```powershell
cargo test --locked
node --test tests/*.test.mjs
cargo test --locked --test loopback -- --ignored --nocapture
```

- [loopback.rs](../tests/loopback.rs) 仅在 127.0.0.1 模拟 hbbs 的注册、签名和两种 TCP 会合消息。实际运行两个 Rust 进程，检查 tcp-punch 与 LAN 两条路径、KX v1 登录、8 条流及策略变化后的重连与撤权。这里没有跨设备 NAT，不能推断外网穿透率。
- 设置 `NEKO_CHECK_IPC=1` 后重跑 loopback 会额外从 Node 打开 Rust 的用户专属管道。已在 Windows 验证。若进程沙箱报告 EPERM，请确认执行环境允许同用户管道通信，保留管道访问控制。
- 设置 `NEKO_BENCH=1` 后执行 `cargo test --release --locked --test loopback -- --ignored --nocapture`，会多跑 12 组加密 TCP 回显。[Windows 本机短测](bench-loopback-windows.jsonl) 每项单轮 2 秒。128 / 512 / 2048 KiB 窗口下，混合吞吐分别为 48.36 / 51.77 / 53.04 MiB/s，混合延迟 p95 为 2.85 / 10.04 / 17.40 ms。信令使用 LAN 路径，数据全程在同机回环，不能与双机 QUIC 或中继结果直接比较。
- [Node 测试](../tests/resume.test.mjs) 通过本机 IPC 传输文件，模拟多次断线，并验证源文件替换、竞争写入、撤销操作与完成前取消。自动恢复只对显式选择的文件操作开启。

### dsh-Go 离线验收

请按[接入步骤](INTEGRATIONS.md)检出配套分支并在应用目录执行 `flutter pub get`。需要 Dart 可执行程序位于 PATH，或通过 `DART` 提供路径。

```powershell
$env:DSH_GO_ROOT = (Resolve-Path ../dsh-Go).Path
node tests/loopback-dsh.mjs
```

该命令用真实 dsh-Go Dart 客户端和两侧 HTTP / WebSocket Bridge，Host 使用 dsh-Go 上游测试套件的 FakeDsh。独立运行时用本地 IPC 模拟已鉴权服务，不需要模型额度。已验证附件、提示提交、单次批准、WebSocket 断开后待审批事件重新投递、拒绝及取消请求。测试检查调用次数和新连接身份，未执行真实工具。保留 `DSH_GO_ROOT` 再运行 Rust loopback 会尝试通过实际加密管道连接两端。仅测网络时清除该变量。

## 双机功能回归

使用专用 Host 和单独配置，控制端仅向测试进程提供 NEKO_PASSWORD。不要将测试服务挂到生产身份上。

1. **审批** 在 Debian 创建权限 0700 的独立 IPC 目录，给测试 Host 配置 harness 为 `scoped:该目录绝对路径/dsh.sock`。用 Node 26、bubblewrap 和已构建的上游仓库运行 `bash tests/approval-lab.sh DSH_CHECKOUT PRIVATE_IPC_DIR`。宿主机另起 serve，沙箱内只挂载最小配置、隔离工作区和本地模拟模型。出现 READY harness 后，在配套 dsh-Go 控制端设置 NEKO_SANDBOX_TASK 为 approvals，执行下方命令。两条连接分别走 QUIC、hbbr。五个样例结束后检查脚本输出目录下 work/approval.log 恰有三行 executed，对应允许、竞争批准和重连批准。拒绝和取消应无写入。
2. **文件与事件** 在空的私有目录 DIR 下创建 share/blob 样例文件（本轮 12,648,567 字节）。在 Host 注册并授权 files.v2 和 test.events，分别映射到 DIR/files.sock 和 DIR/events.sock。运行 `node tests/connected-resume.mjs host DIR`。控制端自动在下载 3 MiB 时断开直连，改走 hbbr，检查文件和事件。设置 NEKO_CONFIG 和 NEKO_TEST_PEER 后也可运行 Electron 测试，自动选择临时文件，验证取消、复用、上传、回读和同名保护。
3. **stdio** 按[接入说明](INTEGRATIONS.md#通用-stdio-桥)运行 MCP 样例。两端分别在 Windows 和 Linux 下通过加密回环并发收发测试，启用方式为 NEKO_CHECK_IPC=1。

```sh
node tests/approvals.mjs CONFIG HOST_ID DART_PATH DSH_GO_APP/.dart_tool/package_config.json allow reject race recover cancel
node tests/connected-resume.mjs client CONFIG HOST_ID
electron tests/desktop-files.cjs
```

## 当时提出的后续工作

1. 扩展不同公钥的多端审批与撤权验证。补测工具已执行但回复丢失的情形，先查询历史，不自动重发。
2. 网络侧复现 TCP 直连超时。保持相同路由与负载，将窗口从 128 KiB 增至 512、2048 KiB，对照 Raw、单流和多流，记录 CPU、内存和尾延迟。
3. 文件侧继续做大文件和长时间弱网回归，分别验收普通客户端的传统协议与新客户端的 files.v2。

提交问题时附系统、提交号、路由、能复现的最小步骤和脱敏日志。请勿附设备配置、会话凭据、模型密钥或工作区内容。
