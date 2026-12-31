# DeepSeek Harness host plugin

## Multiple instances

Install the 0.2.5 plugin on each participating Web profile and restart each profile. The Android Debug build with the 0.2.3 guest adapter remains compatible.

**只读历史** means the browser can read the controller's stream, but cannot reach the separate workspace listener. In that mode the device index hides native workspace and new-session actions. Select **刷新** to check again after restoring access.

From a named conversation's native row menu, choose **在所有设备搜索同名会话**. This opens **项目与会话** with the title as the initial query. Hosts that expose the workspace header action also get a shortcut there. The native sidebar still lists its own Host's rows. [Upstream discussion of source-aware navigation](https://github.com/deepseek-ai/deepseek-harness/discussions/8404#discussioncomment-20944507).

When the browser cannot reach the controller's separate loopback listener, choose a conversation in the index. The authenticated controller streams a read-only text history, including older pages and new committed messages. Reading a preview does not grant tools. Full editing, attachments, files and terminal access use the isolated native workspace and require browser access to the controller's loopback. Keep the owner UI on loopback. For a forwarded browser, preserve the original controller port and origin. Never expose the ephemeral listener on the LAN.

Borrowing preserves user messages. The read-only `neko_device_sources` tool reports the session's authorized providers and the sender when the current turn has one known, available source. Unknown, mixed and offline sources have no default. Device names are display labels. Individual tool grants and confirmations still apply.

### Classic RustDesk compatibility

Open **共享本机 → 传统 RustDesk 兼容** as the local owner of an embedded Linux Host. Stop sharing before saving changes, check the startup preference and restart sharing. Each service starts disabled on new profiles. Choose an existing dedicated directory, a shell with the service account's rights, or TCP forwarding to destinations reachable by that account. Server permissions can further restrict each connection. Desktop access remains disabled.

Classic authentication requires a password and cannot verify TOTP or pinned controller keys. A classic ID alone is self-reported. Keep strict policies intact. A standalone Host is managed from its own terminal with `nekotunnel -c host.json legacy`.

* On the sharing device, open **共享本机 → 显示配对二维码**. Scan with dsh-Go or use **复制邀请链接**. The invitation includes the device ID, public keys and server endpoints. Treat it as identifying information. Passwords, session credentials and access grants are excluded. Check the key with the owner if you receive an invitation over an untrusted channel.
* On the controller, use **粘贴邀请** or manual entry. A saved device is pinned on its first successful login. Changing its key requires a new pairing. Configure optional tools when editing the device. New connections have no borrowed tools by default.
* Open **项目与会话** in the sidebar. Use **会话来源** to select all sources, local only, all remotes or one device. Search titles and filter archived sessions independently of the selected conversation. The plus sign on a project creates a conversation on that instance. The embedded work area uses the selected Host's original Harness Web UI in an isolated origin. It needs a browser that supports partitioned cookies on loopback. **新标签打开** remains available. Closing the panel keeps the connection open. Select **断开** to end it.
* Upgrade the receiving plugin first. New controllers use a separate bidirectional MUX stream within the authenticated `harness` service. No extra port or grant is required. The Host still accepts older polling clients. Local MCP discovery and execution stay on the lending device.
* If only the tool stream fails, the controller reoffers the selected tools on the current connection. Pending confirmations are cancelled. A lost result may mean that the action already ran. Check the device before retrying. Stopping sharing withdraws the offer. Removing a grant prevents automatic restoration. Device disconnection and revocation still apply to the entire tunnel.
* On the recipient, open **托管工具**. Check the source fingerprint and tool before approving. A grant is tied to the provider's public key and tool description and schema. By default only sessions that the controller opens or creates are eligible. The owner can add or exclude sessions, rename, disable or remove tools. Reconnecting a removed tool requires fresh consent. The provider retains the original MCP server configuration and credentials. Tool arguments and results travel between the two devices.
* An accepted connection has full Harness owner privileges, including settings, file and shell access. Tool scoping controls tool availability and does not sandbox the connected owner. Tunnel credentials, trusted devices and lending approvals are managed locally. Delegating connection approval does not transfer a lasting grant.

For a headless Linux Web profile the local owner may use the plugin's `node bridge/tools-cli.mjs list`. Run with the same `DSH_HOME` as the profile. The private `nekotunnel` subdirectory must be mode 0700. The plugin binds a mode 0600 Unix socket there after configuration. Use `approve ID`, `disable ID`, `enable ID`, `rename ID NAME`, `remove ID`, or `allow|block|inherit ID SESSION` with the same command. No public port is needed.

## Install into the Web profile

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.2.5/dsh-nekotunnel.tgz
```

Alternatively, pass a local .tgz path. No npm account or install script is needed. The plugin loads a native module inside the Host and stays idle without configuration.

Restart the stock Web Host (`dsh web`) and open **Settings → Remote Connection → NekoTunnel** in the local owner's browser. The existing pairing and device sections stay in place. Use a private profile on loopback. A fresh install starts with sharing off.

1. Enter the trusted ID server and its public key or paste a RustDesk server export into **导入 RustDesk 配置**. Relay and API addresses are optional. Select **保存配置**. The plugin generates independent controller and Host identities.
2. On the Host, choose **共享本机**. Optionally configure the approval method and controller ID allowlist before starting. Click **开启共享**. Startup sharing is a separate preference. Keep temporary passwords private. **A connected Harness owner can run commands and modify files.**
3. On the controller, choose **连接远端**, enter the Host ID and either supply a password or leave it empty to request approval. Approve the controller on the Host, then open the remote workspace. The remote workspace uses a dedicated loopback origin. Its settings affect the remote Harness. Tunnel security settings remain local.
4. Close the connection explicitly with **断开连接**. To stop listening, choose **停止共享**. Turn off startup sharing if the next launch should stay private. Quitting the Host stops its embedded runtime.

No fork, extra CLI, npm login or manual configuration file is required for the Web profile. Tested with the official npm Web builds 0.3.0-rc.4 and 0.4.0-rc.1. The UI is currently in Chinese. A Web profile installation does not install into a separate Electron profile. Browsers must support loopback subdomains under `.localhost`.

Existing 0.1.1 and 0.1.2 profiles keep their configuration and prior startup behavior. Stopping and saving a new server clears startup consent. A process launched with an explicit `NEKO_CONFIG` continues to use its externally managed configuration. Keep private profile files outside source control.

## Relay settings

Leave the relay blank to use the node announced by the ID server. A saved relay stays pinned until you choose automatic assignment. Expand **连接方式 → 按中继节点指定协议** to choose TCP, WS or WSS for one logical host and port. A custom WebSocket URL must reach the same relay process. Other nodes follow the default. WSS signalling uses the gateway's `/ws/id` endpoint. An HTTPS API address alone leaves the transport unchanged.

Legacy single-gateway profiles keep using that gateway for both endpoints. Review the server addresses and any overrides in invitations before connecting. Long invitations can be copied as text when the QR code would be too large.

## Console diagnostics

Console messages follow the Windows display language or the first nonempty Linux locale variable in `LC_ALL`, `LC_MESSAGES`, `LANG` order. English is the fallback for unsupported or missing locales, including `C`. Chinese, Japanese and Korean are also available. Regional variants use the corresponding base language.

Set `NEKO_LOG_LANG` to `en`, `zh`, `ja` or `ko` before starting the host to override detection. For English in PowerShell, run `$env:NEKO_LOG_LANG='en'` before `dsh web`. Remove the override with `Remove-Item Env:NEKO_LOG_LANG` and restart the host. On Linux use `NEKO_LOG_LANG=en dsh web`. This setting only affects NekoTunnel diagnostics. Machine-readable CLI markers and protocol values remain unchanged.

The Web profile prints one line when sharing starts. Look for `[NekoTunnel]`, the level and the affected component. An API heartbeat warning means the device list may be stale. A failed HBBS registration can interrupt sharing. A timeout while negotiating an incoming connection affects that attempt. Check the server settings if it persists.

Repeated negotiation warnings are grouped for one minute. Registration, device reporting and API heartbeat failures have separate five-minute reminder windows and report recovery. Routine socket closures appear only in debug output.

For one PowerShell session, run `$env:NEKO_DEBUG='1'` before starting `dsh web`. To return to normal, remove the variable with `Remove-Item Env:NEKO_DEBUG` and restart the Web Host. Share only the relevant NekoTunnel lines. Other components may print sign-in links or session tokens.

## Incoming connections and permanent passwords

For manual approval, select **密码或机主批准** or **仅机主批准** under **共享本机 → 接入方式与 ID 白名单** before starting sharing. Leave the controller's password field empty. On the Host, keep the local Web app open. A lower-left card shows the requesting controller and the remaining time, even with Settings closed. Check the ID and expand the device key before approving. Requests expire after 60 seconds. Hidden tabs check again when visible. No OS notification permission is required. Delegated controllers can still review requests in their connection panel.

**同意此次接入** is valid once. **同意并记住** is a local owner decision for future passwordless requests with the same signed ID, key and service list. The allowlist, authentication mode and any second factor still apply. Check the public key before remembering a controller. The ID alone is insufficient.

**Device management** shows the active Gateway connection once a remote workspace opens. The controller must support DeviceHub presence. The plugin's **共享本机 → 接入记录** separately tracks authenticated tunnels and retains offline devices across restarts. Removing a device disconnects all its sessions and revokes remembered approval, even if it knows a password. To prevent a fresh password login, also change the password or restrict access. You can remove a record while sharing is stopped. Native logout uses the running Host's device revocation handler.

The profile's private `host.devices.json` contains public device identifiers, last login and service scopes. It stores up to 128 records and evicts the oldest non-trusted record first. Deleting the file while the Host is stopped clears this history and all remembered decisions.

In **共享本机 → 固定密码**, enter the same 12–128 character password twice and save. Use a unique password without leading or trailing whitespace. The Host stores a salted verifier. Existing inbound connections close when credentials change. Clearing the permanent password replaces its verifier and leaves the temporary-password mechanism intact. Temporary password rotation does not invalidate a permanent password. Approval-only mode ignores both password types.

## Full SDK and CLI archive

Unpack the complete directory into its final location. Use the build for the Host operating system and CPU. The Windows ARM64 binary is cross-compiled. Linux uses glibc and OpenSSL 3. Install Node.js 22 or newer and a compatible DeepSeek Harness build separately. The standalone CLI in `bin` does not require Node.js.

## Start a dedicated Web Host

Keep the host identity separate from the controlling identity. Never publish its configuration. For an existing Host, skip initialization and check that the `harness` service uses a private `scoped:` endpoint. For a new Host, get a trusted RustDesk server configuration file (including its public key). The following Bash example uses an independent Harness profile and grants access to one controller. Set SERVER_FILE and CONTROLLER_PUBLIC first.

```bash
set -e
umask 077
state="$HOME/.local/state/nekotunnel"
mkdir -p "$state"
export DSH_HOME="$state/harness"
nt() { ./bin/nekotunnel -c "$state/host.json" "$@"; }
read -rs -p 'Private host password: ' pass; echo
printf '%s\n' "$pass" | nt init --host --server-config "${SERVER_FILE:?}"
unset pass
nt service harness "scoped:$state/dsh.sock"
nt grant "${CONTROLLER_PUBLIC:?}" harness
```

On Windows use `bin\nekotunnel.exe` and a unique named pipe such as `scoped:\\.\pipe\neko-harness-01`. See [Access](ACCESS.md) for optional password-based enrollment without pre-exchanging controller keys. Keep using the same DSH_HOME on later launches. From the unpacked directory, run

```sh
node bridge/host.mjs /absolute/path/host.json /absolute/path/to/dsh.js
```

On Windows use absolute Windows paths and quote them. The second path must point to the actual JavaScript CLI entry, not a shell shim. This launcher passes `bridge/cordis.patch.yml` to Harness, binds Web to loopback, and loads `bridge/plugin.mjs` in the Host process. Stop the launcher to end sharing. This is a Cordis Host plugin. The explicit-config launcher uses CLI administration. For graphics-based setup use the Web profile installation above.

## Access

Run `nt requests list` locally as the Host user. Approve or deny one pending request with `nt requests approve REQUEST_ID` or `nt requests deny REQUEST_ID`. To let an already connected session review other devices, use `nt requests delegate SESSION_UUID`. Revoke with `nt requests revoke SESSION_UUID`. The delegation ends on disconnect. It does not grant permission to change the Host access policy. To run the standalone runtime without Harness, use `nt serve`. A plugin launched with the same configuration can reuse that process.

An approved Harness session has owner-level control of that instance, including tools, terminals and files. Use a dedicated account and workspace. Connection approval, delegated approval of another device and an Agent tool confirmation are separate actions. See [access controls](ACCESS.md). The plugin has no embedded account, server, key or password. Keep the entire directory together when upgrading and back up private state outside it.
