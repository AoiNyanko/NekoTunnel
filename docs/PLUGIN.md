# DeepSeek Harness host plugin

## Install into the Web profile

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.1.1/dsh-nekotunnel.tgz
```

Alternatively, pass a local .tgz path. No npm account or install script is needed. The plugin loads a native module inside the Host and stays idle without configuration.

1. Use a private profile. Put a trusted RustDesk server configuration export in `$DSH_HOME/nekotunnel/server.txt` (default `~/.dsh/nekotunnel/server.txt`).
2. Restart `dsh web`. First launch creates `nekotunnel/host.json` within that profile. Subsequent launches reuse the existing configuration. To select another scoped Host, set `NEKO_CONFIG` to its absolute configuration path.
3. For local administration use the CLI from the full archive. Run `nekotunnel -c /absolute/path/to/host.json auth status` and `nekotunnel -c /absolute/path/to/host.json requests list`. Keep temporary passwords private. A fresh profile allows manual approval or temporary password access to Harness. **Owner access includes command execution.**
4. Quit Harness to stop its embedded Host. Remove the plugin from the Web profile to prevent restart. An independently managed CLI remains running.

The companion Desktop fork exposes sharing, connections and approval in Settings → Remote Connection when the Neko bridge is enabled. Sharing on startup is opt-in. Outbound connections and some management actions still use the CLI. Installing the Web bundle alone leaves Desktop's UI unchanged.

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

On Windows use absolute Windows paths and quote them. The second path must point to the actual JavaScript CLI entry, not a shell shim. This launcher passes `bridge/cordis.patch.yml` to Harness, binds Web to loopback, and loads `bridge/plugin.mjs` in the Host process. Stop the launcher to end sharing. This is a Cordis Host plugin. The standard Harness LAN pairing panel does not manage NekoTunnel. The companion Desktop UI requires the [Neko fork](https://github.com/AoiNyanko/deepseek-harness/tree/neko-tunnel).

## Access

Run `nt requests list` locally as the Host user. Approve or deny one pending request with `nt requests approve REQUEST_ID` or `nt requests deny REQUEST_ID`. To let an already connected session review other devices, use `nt requests delegate SESSION_UUID`. Revoke with `nt requests revoke SESSION_UUID`. The delegation ends on disconnect. It does not grant permission to change the Host access policy. To run the standalone runtime without Harness, use `nt serve`. A plugin launched with the same configuration can reuse that process.

An approved Harness session has owner-level control of that instance, including tools, terminals and files. Use a dedicated account and workspace. Connection approval, delegated approval of another device and an Agent tool confirmation are separate actions. See [access controls](ACCESS.md). The plugin has no embedded account, server, key or password. Keep the entire directory together when upgrading and back up private state outside it.
