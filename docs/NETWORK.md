# 网络验证与连接问题

## preview.3 复测

- 真实 hbbr 路径下，原本在 30 多秒没有业务数据时会关闭待审批连接。现在主机只在等待机主决定期间每 10 秒发送一次既有协议支持的加密空帧。它不会延长 60 秒期限，也不会创建第二个请求。使用更新前的客户端实测，41 秒后仍能批准同一申请并通过回显，另一条申请到期后从队列移除，迟到的批准被拒绝。
- Windows 与 Debian 实际互连时，两方向都通过了强制 hbbr 回显与 Harness 会话读取。自动模式可在直连失败后使用 hbbr。一次 Debian 到 Windows 的 QUIC 直连成功并读到会话，后续两向强制直连仍有失败，强制 TCP 也未稳定建立。实际部署优先用自动或仅中继。没有更改生产服务器、系统防火墙或代理。
- 隔离 Linux 网络使用本地 hbbs/hbbr，覆盖 QUIC、中继、丢弃直连后自动回落，以及双向 7 ms 延迟、2 ms 抖动、1% 丢包下的 QUIC。各组均核对服务拒绝、八条全双工流、4 MiB 数据和半关闭。隔离环境无法推断实际公网 NAT 路由的可用性。
- 控制端首次未收到 QUIC offer 时再发一次探测。Host 在 TCP 探测已经成功时沿用该连接。`NEKO_TRACE_ROUTE=1` 可临时打开路由诊断，排查后移除环境变量。仅用于本机诊断，向外分享日志前清除设备信息。
- Windows 的回环 HTTP 代理缩短了可复用的空闲连接寿命。此前远端页面空闲后刷新可能等到超时。修正后在真实远程 Host 上复测了 API 和 Electron 空闲后刷新。此改动不会重放写入、终端命令或审批决定。
- 双机并发测试中，Debian 同时向 Windows 请求 32 次会话列表，最初有 2 次 HTTP 502。对应的 Windows Host 记录了两次命名管道繁忙（系统错误 231）。现在只在打开管道、尚未发送数据且收到该错误时限时重试。两方向经中继各复测 4 轮，每轮并发读取 32 次，共 256 次全部成功。控制端的空管道在收到服务名首字节前关闭时按取消处理，服务名缺少结束符仍会报错。

## 早期版本记录

当前源码采用双栈信令。Host 优先使用明确的 IPv4 端点，只有 IPv4 信令地址可配合 UDP 端口兜底。有公网 IPv6 时并行监听，控制端先尝试 QUIC6，失败再尝试主候选。强制中继不打洞，强制 TCP 不尝试 QUIC。IPv6 采用内核路由选择，不依赖 hbbs 提供 AAAA。尚未覆盖 RustDesk 的全部 STUN 探测、保留前缀选项和多协议竞速。

以下记录来自先前测试版。普通使用建议选择 auto，必要时强制 relay。以下两项都需要后续复测，不能由应用层通过重复发送写操作规避。

## 强制 TCP 直连超时

Windows 控制端和 Debian Host 通过同一局域网 SSH 通信。Host 有三个 IPv4 接口，默认出口与 SSH 所在接口不同。本轮 hbbs 给出的 TCP 候选是公网地址。Windows 已经收到了会合回复，在 [network.rs](../src/network.rs) 的 direct 中调用 Wire::new 时触发 2400 ms 连接期限。三次从启动到失败共耗时 2640、2627、2643 ms，均未到达加密登录。Host 日志有三次 incoming timeout，当前日志没有逐条关联 ID。模拟会合的本机 TCP 打洞和 LAN 分支均已通过。

这些证据把故障定位到建立 TCP 连接的环节。地址映射、双出口、NAT 回环或防火墙均未单独证实。SSH 能连仅说明指定内网地址和 22 端口可用。当前 auto 在成功获得 UDP 映射后优先尝试 QUIC，失败可转 hbbr，不保证先遍历所有 TCP 候选。

后续在相同配置下记录双方路由类别、源端口复用是否成功、探测返回值、监听启动和 accept 时间。旧版 incoming 的 35 ms 探测未记录结果。对照同一 LAN 会合与跨出口路径，区分 SYN 未抵达、返回路径错误和监听时序。确认原因后再改候选策略。

## QUIC 会话上的偶发请求超时

前次 Flutter 窗口已建立 QUIC + KX v1，回显、Web 首页和一次 session/list 均成功。随后 Dart 的 DshConnection._exchange 等待 listSessions 超时。窗口复测成功。上次没有同一时刻的传输、MUX、IPC 与 HTTP 关联记录，无法证明由 QUIC 丢包导致。

本轮使用真实 Harness Web、隔离的测试配置与两侧 Bridge。每次新建连接后先做回显和一次 session/list，再并发读取 32 次。测试时没有执行模型任务。[原始数据](diagnostics-windows-debian.jsonl) 不包含设备 ID、IP 和口令。

| 路径 | 登录成功 | 登录耗时 ms | 首次 RPC 耗时 ms | 并发请求成功 | 各轮并发 p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| QUIC | 6/6 | 255–277 | 64–331 | 192/192 | 273–382 |
| hbbr | 2/2 | 455–466 | 215–230 | 64/64 | 422–465 |

Host 日志还有一次 peer heartbeat expired 和一次 broken pipe。没有证据将它们与上次 Flutter 超时关联。短测未复现超时，不能推断长连接可靠性。下一步需要对照 Flutter 启动、长时间空闲后唤醒、多流文件负载，加入不含请求内容的关联计时，分别覆盖本地代理排队、开流、Host 首字节、响应完成和心跳。

后续审批和文件测试的临时 Host 在约 16 分钟内另记录了 11 次 heartbeat expired。测试包含主动停止控制端、取消和故意断线。没有逐连接的关闭原因和时间线，不能把这些日志直接计为业务超时。下一轮需将主动关闭后的 Host 清理耗时和存活会话分开计数。

## 复测

在测试 Host 给控制端授予 echo 与 harness，使用仅当前进程可用的 NEKO_PASSWORD。以下命令在仓库根目录运行。首次 RPC 包含 Host 登录和建立代理连接的成本。TCP check 只测传输和回显，未测 HTTP。

```sh
node tests/routes.mjs CONFIG HOST_ID tcp direct direct relay tcp direct direct relay tcp direct direct
```
