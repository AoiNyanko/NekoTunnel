# 无头主机与控制端

以下命令使用当前源码构建的 CLI，在持有主机配置的系统账号下运行。更新配置会关闭已有会话，客户端需要重新认证。通过本机终端或独立管理通道操作，避免用即将关闭的会话执行后续命令。

## 接入审批与在线代批

以下命令在机主私有终端执行，`nt` 表示带 `-c 主机配置路径` 的 CLI。管理接口只在该账号的本机可用。Linux 在配置旁创建 `*.admin.sock`，权限 0600。Windows 使用受当前用户访问控制的命名管道。配置目录本身也应只允许机主访问。

```bash
nt() { nekotunnel -c "$HOME/.local/state/nekotunnel/host.json" "$@"; }
nt auth status
nt auth refresh
nt requests list
nt requests approve "$REQUEST_ID"
# 或在核对公钥后记住许可
nt requests approve "$REQUEST_ID" --remember
nt requests forget "$DEVICE_UUID"
nt requests deny "$OTHER_REQUEST_ID"
nt requests delegate "$SESSION_UUID"
# 可选，使用 auth status 返回的 devices[].id。仅本机机主操作。
nt requests device-delegation "$DEVICE_UUID" --enable
# 撤销持续代批，设备离线也可执行
nt requests device-delegation "$DEVICE_UUID"
nt requests revoke "$SESSION_UUID"
nt requests disconnect "$SESSION_UUID"
```

- `auth mode both` 是新主机的默认策略，接受固定口令、8 位随机临时密码或机主同意。`auth mode password` 关闭手动同意，`auth mode approve` 只接受手动同意。切换策略会关闭在线连接。旧客户端如无手动同意功能，需升级后才能连接仅审批主机。普通 RustDesk 传统入口不能发起审批。
- `auth status` 显示 ID、认证模式、在线会话、待处理申请和适用时的临时密码。`auth refresh` 立即生成新密码，旧密码失效，已经建立的连接保留。最后一条使用这一代临时密码的连接退出时也会换密。进程重启会生成新的临时密码。启动日志不打印密码，排查时避免记录上述两条命令的输出。
- 控制端可用 `nekotunnel -c client.json connect HOST_ID --request-approval --ipc LOCAL_ENDPOINT --route auto`。手动请求最多等待 60 秒，队列上限 16 条。取消、超时或任一端断开都会撤回待处理项。同一请求的第一个有效决定生效。使用 TOTP 时，控制端通过本次进程的 `NEKO_OTP` 传入六位验证码。签名、服务、白名单和二次验证在入队前检查。
- 本机机主可用 `--remember` 记住手动许可。下次仅当签名 ID、公钥和服务列表都匹配，且通过当前授权、白名单和二次验证后，才能免去重复批准。代审设备不能保存永久许可。用 `auth status` 返回的 `devices[].id` 执行 `requests forget`，撤销记忆并断开此公钥的所有会话。此操作不会禁用密码登录。配置旁的 `*.devices.json` 需要与主机配置一起保护。
- `requests list` 只显示待处理申请。用其中的数字 `id` 批准或拒绝。对照机主状态中的 `client_id`、`key` 和 `services`，用 `session` UUID 给某一次在线连接代批权。`disconnect` 结束这次连接，长期许可继续保留。需要收回长期访问时请调整 `grant`、`revoke`、白名单或固定口令。
- `nekotunnel.admin` 是保留服务，普通服务授权不会赋予管理权。即使之前已打开管理流，撤权后也无法继续做决定。被授权设备只可查看、批准或拒绝其服务范围以内的其他设备。相同公钥或相同非空控制端 ID 的申请不可代批。它不能获取临时密码、改变策略、转授权限或关闭其他会话。默认在会话重建后需重新授权。机主也可在接入记录中开启「重连后继续代审」。只有通过接入验证且签名 ID、公钥、服务范围均匹配的设备才恢复代审。它不会自动获得免密许可。撤销持续代审会同时收回该公钥的在线代审，移除设备也会清除此设置。
- 接入审批与 Harness 的工具审批分开。授权完整 `harness` 允许操作整个实例，包含执行命令、修改文件和回答工具审批。只授权文件服务不会授予这些操作。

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

- `grant '*'` 使经认证且通过其余策略校验的控制端可以访问列出的命名服务。无需手工传递控制端公钥。主机签名、控制端签名、加密、所选认证方式和已配置的 TOTP 仍生效。每次 grant 替换该条目的全部服务，保留其他服务时也要列出它们。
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
- Windows 启动器首次设置可粘贴配置，创建身份后可复制服务器配置。dsh-Go 独立版在“远程主机 → 添加 NekoTunnel 主机”粘贴或在手机上扫码，填写远端 ID，口令留空可请求机主同意。需要二次验证时打开“连接时输入动态验证码”，掉线后从远程主机页重新输入。编辑页面可以分享服务器二维码。

## 构建配套组件

FFI 客户端和动态库必须同步构建。新版库在本机每条 TCP 连接上读取 32 字节临时凭据，验证后才打开远端命名服务。凭据来自 neko_connect_bridge 返回的 token 字段，使用前先从十六进制解码。不得输出含 token 的返回对象。关闭句柄会同时关闭已接受的流。

C 调用约定见 `include/nekotunnel.h`。`neko_connect_bridge` 的 UTF-8 JSON 需要 `identity_path`、`server`、`relay`、`key`、`peer` 和 `password`。可选 `otp`、`route`、`service`、`connect_id`。空密码发起手动请求。指定进程内唯一非零的 `connect_id` 后，另一线程可用 `neko_cancel_connect` 取消正在建立的连接。若连接已成功返回，调用方仍要对 `handle` 调用 `neko_bridge_close`。不要复用正在取消的编号。

在工作线程上调用 `neko_bridge_requests(handle, json)`。`{"cmd":"list"}`、`{"cmd":"approve","id":123}` 和 `{"cmd":"deny","id":123}` 只使用该次连接已取得的代批权。只展示 `ok` 为真的响应中的数据。所有返回的 JSON 指针都要用 `neko_string_free` 释放一次。

1. Windows 构建 `cargo build --locked --release`。完整 dsh-Go 运行 `flutter build windows --release --no-pub`，将同次构建的 nekotunnel.dll 放在新 dsh_go.exe 旁。保留旧安装包和旧动态库的配对。完整构建也可由启动器打开。
2. Android 使用 NDK、预先安装的两个 Rust target、各自的静态 libsodium 及 Perl 和 make。运行 `pwsh -File deploy/build-android.ps1 -Ndk <NDK目录>`，仅更新 JNI 库时加 `-LibrariesOnly`。两种架构分别构建，避免装错。
3. 在 dsh-Go 的 app 目录运行 `dart --packages=.dart_tool/package_config.json tool/neko_transport_check.dart` 可离线检查分享格式、回环连接、附件与 WebSocket 握手。它不会登录主机或调用模型。
