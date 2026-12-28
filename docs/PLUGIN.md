# DeepSeek Harness host plugin

Unpack the complete directory into its final location. Use the build for the Host operating system and CPU. The Windows ARM64 binary is cross-compiled. Linux uses glibc and OpenSSL 3. Install Node.js 22 or newer and a compatible DeepSeek Harness build separately. The standalone CLI in `bin` does not require Node.js.

## Start a dedicated Web Host

Use a private user directory and the server public key from your RustDesk administrator. Keep the host identity separate from the controlling identity. Initialize the Host once, as described in [Access](ACCESS.md). Use a scoped service called `harness`. Never publish its configuration. From the unpacked directory, run

```sh
node bridge/host.mjs /absolute/path/host.json /absolute/path/to/dsh.js
```

On Windows use absolute Windows paths and quote them. The second path must point to the actual JavaScript CLI entry, not a shell shim. This launcher passes `bridge/cordis.patch.yml` to Harness, binds Web to loopback, and loads `bridge/plugin.mjs` in the Host process. Stop the launcher to end sharing. This is a Cordis Host plugin. The standard Harness LAN pairing panel does not manage NekoTunnel. The companion Desktop UI requires the [Neko fork](https://github.com/AoiNyanko/deepseek-harness/tree/neko-tunnel).

## Access

An approved Harness session has owner-level control of that instance, including tools, terminals and files. Use a dedicated account and workspace. Connection approval, delegated approval of another device and an Agent tool confirmation are separate actions. See [access controls](ACCESS.md). The plugin has no embedded account, server, key or password. Keep the entire directory together when upgrading and back up private state outside it.
