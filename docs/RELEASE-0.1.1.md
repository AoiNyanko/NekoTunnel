# NekoTunnel 0.1.1 — Embedded Host

The DeepSeek Harness Web plugin now runs the Rust Host inside the Harness process. Closing Harness stops the Host it started. An independently started CLI remains under its owner's control.

## Install the Web plugin

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.1.1/dsh-nekotunnel.tgz
```

The universal bundle includes the native Node-API modules for Windows and Linux on x64 and ARM64. Use Node.js 22+ and a compatible Harness build. Linux requires glibc and OpenSSL 3. The smaller platform-specific bundles install the same plugin.

Sharing stays off until configured. To enable it, place a trusted RustDesk server export in `~/.dsh/nekotunnel/server.txt` (or under the active `DSH_HOME`) and restart the Web Host. Existing configurations are preserved. Read the [setup and access guide](https://github.com/AoiNyanko/NekoTunnel/blob/v0.1.1/docs/PLUGIN.md) before granting access. A controller with Harness owner access can run tools and modify files.

## Standalone use and companion clients

- Choose a ZIP or tar.gz for the standalone CLI, Node SDK, native library and plugin. The CLI can still run without Node.
- The [companion Desktop fork](https://github.com/AoiNyanko/deepseek-harness/tree/neko-tunnel) provides opt-in sharing on startup and controls in Settings → Remote Connection. The Web plugin alone does not patch a stock Desktop installation.
- The [dsh-Go fork](https://github.com/AoiNyanko/dsh-Go/tree/neko-tunnel) integrates the mobile Host API. Android sharing is experimental. Client builds are distributed separately.

All four targets are built in GitHub Actions. Windows ARM64 is cross-compiled. See `SHA256SUMS` for the nine archives.
