# 待修的连接问题

当前源码采用双栈信令。Host 优先使用明确的 IPv4 端点，只有 IPv4 信令地址可配合 UDP 端口兜底。有公网 IPv6 时并行监听，控制端先尝试 QUIC6，失败再尝试主候选。强制中继不打洞，强制 TCP 不尝试 QUIC。IPv6 采用内核路由选择，不依赖 hbbs 提供 AAAA。尚未覆盖 RustDesk 的全部 STUN 探测、保留前缀选项和多协议竞速。

以下记录来自先前测试版。普通使用建议选择 auto，必要时强制 relay。以下两项都需要后续复测，不能由应用层通过重复发送写操作规避。

## 强制 TCP 直连超时

Windows 控制端和 Debian Host 通过同一局域网 SSH 通信。Host 有三个 IPv4 接口，默认出口与 SSH 所在接口不同。本轮 hbbs 给出的 TCP 候选是公网地址。Windows 已经收到了会合回复，在 [network.rs](../src/network.rs) 的 direct 中调用 Wire::new 时触发 2400 ms 连接期限。三次从启动到失败共耗时 2640、2627、2643 ms，均未到达加密登录。Host 日志有三次 incoming timeout，当前日志没有逐条关联 ID。模拟会合的本机 TCP 打洞和 LAN 分支均已通过。

这些证据把故障定位到建立 TCP 连接的环节。地址映射、双出口、NAT 回环或防火墙均未单独证实。SSH 能连仅说明指定内网地址和 22 端口可用。当前 auto 在成功获得 UDP 映射后优先尝试 QUIC，失败可转 hbbr，不保证先遍历所有 TCP 候选。

后续在相同配置下记录双方路由类别、源端口复用是否成功、探测返回值、监听启动和 accept 时间。当前 incoming 的 35 ms 探测未记录结果。对照同一 LAN 会合与跨出口路径，区分 SYN 未抵达、返回路径错误和监听时序。确认原因后再改候选策略。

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
