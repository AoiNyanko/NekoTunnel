# 协作交接

这是第一版可联调的独立运行时。先按 [README](../README.md) 完成双机回显，再按 [接入说明](INTEGRATIONS.md) 运行应用。只接入可信测试环境。没有要求线上 hbbs、hbbr 更换二进制。

## 当前进度

| 阶段 | 已实现和验证 | 待验证或尚未实现 |
| --- | --- | --- |
| P0 依赖边界 | 独立 Rust 库和 CLI，Node SDK 可随应用启动或连接已有进程。普通 RustDesk 无业务改动 | 构建仍依赖相邻的 RustDesk Neko 源码 |
| P1 网络 | Host 注册 ID，校验 hbbs 签名、SignedId 和 KX v1 加密。IPv4 QUIC 直连、hbbr TCP 中继、双 NAT 下阻断直连后自动回落均已实测 | 强制 TCP 直连在测试环境超时。未覆盖完整 GameViewer 多端口策略、IPv6、KCP、WebRTC、WSS |
| P2 服务 | 独立设备密钥，控制端签名挑战、口令证明、可选 TOTP、按公钥授权服务。撤权断开及重新登录拒绝通过 | 跨系统用户 IPC 拒绝测试待补。传统入口未用正式 GUI 走完整流程 |
| P3 MUX | yamux 动态流控、8 流双向校验、半关闭、慢消费者和混合负载测试 | 当前吞吐见下表。还需定位中继和大窗口瓶颈，未做通用压缩和 FEC |
| P4 Bridge | Harness 远程窗口与 dsh-Go 原生窗口都已连接。一次真实模型改码通过样例单测，dsh-Go 读回同一会话的工具结果和完成状态 | dsh-Go 发起改码再由 Harness 验收、审批允许和拒绝、取消、多端竞争、跨 UI 文件与 Git 操作待测 |
| P5 恢复 | 断线重鉴权，旧流失效，重连不会自动重放写操作。模拟弱网校验通过 | 通用事件游标、补发和去重尚未实现 |
| P6 文件 | 独立 files.v2 服务，分块和整文件 SHA-256 校验。两端重启后从直连切换中继续传及反向上传通过 | 仅单层文件名，不覆盖已有文件。尚未接入传统客户端 UI |

## 从代码哪里开始

- [network.rs](../src/network.rs) 负责会合、路由和中继。Host 注册 ID，控制端通过本机生成的公钥获授权，不要求控制端也一直注册在线。
- [identity.rs](../src/identity.rs) 处理加密握手、服务授权和协议扩展。使用扩展字段 31001 协商 `nekotunnel/1+yamux`。若服务器下发 ControlPermissions，仍需满足隧道权限。应用层不再维护第二套设备配对。客户端不以 PORT_FORWARD 暴露任意目的地址。
- [mux.rs](../src/mux.rs) 将一条加密连接切为最多 128 条流，总接收窗口预算 64 MiB，分片 16 KiB。每条流以服务名和换行开始，收到 OK 和换行后才交给应用。[ipc.rs](../src/ipc.rs) 使用本机用户受限的命名管道或 Unix Socket。
- [sdk.mjs](../sdk.mjs) 管理进程、IPC 和服务注册。[managed.mjs](../bridge/managed.mjs) 在无需 TOTP 时可用内存中的口令尝试最多三次重连。应用需重开流、重新订阅，并核实上次写操作是否已执行。
- [plugin.mjs](../bridge/plugin.mjs) 和 [harness.mjs](../bridge/harness.mjs) 对接 Harness 原有 Web 服务。Host 在本地保管登录信息，按已认证会话隔离 Cookie。客户端使用带临时凭据的本机 HTTP 和 WebSocket 桥。
- [files.mjs](../files.mjs) 提供独立文件协议。一次下载总计 12,648,567 字节，断开前完成 3,145,728 字节，重启后仅传输剩余 9,502,839 字节。下载与上传均核对摘要。

### 传统客户端兼容边界

Linux Host 可在私有配置中显式设置 `legacy_terminal` 为 true 或将 `legacy_files` 指向专用共享目录的绝对路径。默认两者关闭。终端允许以 Host 用户运行 Bash PTY。文件服务支持列目录、下载和新建上传，禁止覆盖、删除和重命名。传统会话走原有口令认证，不受命名服务公钥授权约束。启用 TOTP 时禁用传统入口。已用原始 protobuf 测试兼容逻辑，尚未确认发行版 GUI 互通。传统桌面、普通端口转发均不开放。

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

## 建议接手顺序

1. 应用接入优先补 dsh-Go 发起、Harness 读回的反向短任务。独立样例仓库内先跑失败单测，再核对工具结果、最终文件和第二个客户端的会话。另测拒绝、取消、断线期间审批是否会重复执行。真实模型测试会消耗各自配置的额度。
2. 网络侧复现 TCP 直连超时。保持相同路由与负载，将窗口从 128 KiB 增至 512、2048 KiB，对照 Raw、单流和多流，记录 CPU、内存和尾延迟。
3. 文件侧先做多次中断和损坏分块回归，再接普通客户端。传统协议与 files.v2 分开验证，避免将续传能力误算在旧协议上。

提交问题时附系统、提交号、路由、能复现的最小步骤和脱敏日志。请勿附设备配置、会话凭据、模型密钥或工作区内容。
