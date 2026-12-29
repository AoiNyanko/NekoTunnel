# DeepSeek Harness host plugin

## Install into the Web profile

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.1.4/dsh-nekotunnel.tgz
```

Alternatively, pass a local .tgz path. No npm account or install script is needed. The plugin loads a native module inside the Host and stays idle without configuration.

Restart the stock Web Host (`dsh web`) and open **Settings → Remote Connection → NekoTunnel** in the local owner's browser. The existing pairing and device sections stay in place. Use a private profile on loopback. A fresh install starts with sharing off.

1. Enter the trusted ID server and its public key or paste a RustDesk server export into **导入 RustDesk 配置**. Relay and API addresses are optional. Select **保存配置**. The plugin generates independent controller and Host identities.
2. On the Host, choose **共享本机**. Optionally configure the approval method and controller ID allowlist before starting. Click **开启共享**. Startup sharing is a separate preference. Keep temporary passwords private. **A connected Harness owner can run commands and modify files.**
3. On the controller, choose **连接远端**, enter the Host ID and either supply a password or leave it empty to request approval. Approve the controller on the Host, then choose **打开远程工作区**. Allow the new tab. The remote workspace uses a dedicated loopback origin. Its settings affect the remote Harness. Tunnel security settings remain local.
4. Close the connection explicitly with **断开连接**. To stop listening, choose **停止共享**. Turn off startup sharing if the next launch should stay private. Quitting the Host stops its embedded runtime.

No fork, extra CLI, npm login or manual configuration file is required for the Web profile. Tested with the official npm Web builds 0.3.0-rc.4 and 0.4.0-rc.1. The UI is currently in Chinese. A Web profile installation does not install into a separate Electron profile. Browsers must support loopback subdomains under `.localhost`.

Existing 0.1.1 and 0.1.2 profiles keep their configuration and prior startup behavior. Stopping and saving a new server clears startup consent. A process launched with an explicit `NEKO_CONFIG` continues to use its externally managed configuration. Keep private profile files outside source control.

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
