# 无头主机与控制端

以下命令使用当前源码构建的 CLI，在持有主机配置的系统账号下运行。更新配置会关闭已有会话，客户端需要重新认证。通过本机终端或独立管理通道操作，避免用即将关闭的会话执行后续命令。

## 口令、控制端公钥和白名单

主机先注册服务，再选择谁能打开它。白名单默认关闭，不会自动给任何服务授权。下例适用于已注册的 harness 服务，完整控制包括终端、文件与工具审批。通配授权前先使用独立的长随机口令。

```bash
nt() { nekotunnel -c "$HOME/.local/state/nekotunnel/host.json" "$@"; }
unset NEKO_PASSWORD
read -rsp 'New password: ' pass && printf '\n'
printf '%s\n' "$pass" | nt passwd
unset pass
nt grant '*' harness
nt allowlist status
```

- `grant '*'` 使持有正确口令和所需验证码的控制端可以访问列出的命名服务。无需手工传递控制端公钥。主机签名、控制端签名、加密、口令和已配置的 TOTP 仍生效。每次 grant 替换该条目的全部服务，保留其他服务时也要列出它们。
- 有独立公钥条目时优先采用该条目。在通配授权下，`nt revoke "$PUBLIC"` 会保留该公钥的空权限记录，避免重新继承通配权限。重新 grant 可解除。撤销公钥无法阻止知道口令的人使用全新身份，泄露时应立即改密。
- 仅允许特定公钥时，先 `nt grant "$PUBLIC" harness`，再撤销已有的 `nt revoke '*'`。命名服务权限与传统服务开关独立。

白名单是额外过滤条件。填入**控制端**的本机 ID，别填被控主机 ID。可在 dsh-Go 的远程主机页查看，或在控制端执行 `nekotunnel -c client.json info`。先添加再启用，启用时不能移除最后一项。

```bash
nt allowlist add "$CONTROLLER_ID"
nt allowlist enable
nt allowlist status
# 本地恢复，不依赖远端登录
nt allowlist disable
nt allowlist remove "$CONTROLLER_ID"
# 需要强绑定时，用可信渠道核对公钥后再添加
nt allowlist add "$CONTROLLER_ID" --key "$PUBLIC"
nt allowlist enable
```

NekoTunnel 的控制端 ID 在本机生成。签名将声明的 ID 绑定到本次登录，但 hbbs 没有为控制端签发独占该 ID 的证明。只填 ID 可过滤误连，无法防止知道口令的人冒用 ID。对有此要求的设备请绑定公钥。未携带 ID 证明的旧 NekoTunnel 客户端在白名单启用时被拒绝。传统 RustDesk 使用登录包里的 my_id，仅能匹配未绑定公钥的条目。已启用 TOTP 的主机拒绝传统登录。

## 传统入口

Linux 上运行 `nt legacy` 查看配置。以下操作分别或同时设置开关。启用终端会开放相应系统账号的命令执行能力，TCP 转发可到达主机可连接的目标。不要仅依靠应用工作区隔离这些入口。

```bash
nt legacy --files "$HOME/share" --terminal false --port-forward false
nt legacy --files off --terminal false --port-forward false
```

## RustDesk 配置分享

- 使用 RustDesk 的 host、relay、api、key 字段。key 是验证 hbbs 签名的服务器公钥，与控制端公钥不同。务必核对配置来源。分享不包含设备 ID、密码、动态验证码、服务授权或私钥。API 请使用无凭据的公开地址。
- RustDesk 配置串采用 JSON、Base64URL、字符反序。二维码在前面加 `config=`。直接兼容原扫码器，未引入额外的压缩格式。缺省 ID 端口为 21116，留空中继时沿用 ID 主机并将端口加一。
- CLI 执行 `nt export-server` 或 `nt export-server --qr`。创建控制端用 `nekotunnel -c client.json init --server-config server.txt`。已有配置用 `nekotunnel -c client.json import-server < server.txt`，保留身份。下发新服务器配置前核实信任根，主机别导入不可信的地址。
- Windows 启动器首次设置可粘贴配置，创建身份后可复制服务器配置。dsh-Go 独立版在“远程主机 → 添加 NekoTunnel 主机”粘贴或在手机上扫码，填写远端 ID 和口令。需要二次验证时打开“连接时输入动态验证码”，掉线后从远程主机页重新输入。编辑页面可以分享服务器二维码。

## 构建配套组件

FFI 客户端和动态库必须同步构建。新版库在本机每条 TCP 连接上读取 32 字节临时凭据，验证后才打开远端命名服务。凭据来自 neko_connect_bridge 返回的 token 字段，使用前先从十六进制解码。不得输出含 token 的返回对象。关闭句柄会同时关闭已接受的流。

1. Windows 构建 `cargo build --locked --release`。完整 dsh-Go 运行 `flutter build windows --release --no-pub`，将同次构建的 nekotunnel.dll 放在新 dsh_go.exe 旁。保留旧安装包和旧动态库的配对。启动器专用的 NEKO_TUNNEL_ONLY 构建步骤见[接入说明](INTEGRATIONS.md)。
2. Android 使用 NDK、预先安装的两个 Rust target、各自的静态 libsodium 及 Perl 和 make。运行 `pwsh -File deploy/build-android.ps1 -Ndk <NDK目录>`，仅更新 JNI 库时加 `-LibrariesOnly`。两种架构分别构建，避免装错。
3. 在 dsh-Go 的 app 目录运行 `dart --packages=.dart_tool/package_config.json tool/neko_transport_check.dart` 可离线检查分享格式、回环连接、附件与 WebSocket 握手。它不会登录主机或调用模型。
