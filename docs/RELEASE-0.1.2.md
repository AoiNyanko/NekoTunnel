# NekoTunnel 0.1.2 — Harness Settings

Install one plugin on stock DeepSeek Harness Web to connect to remote workspaces and share this Host. The plugin adds a panel to **Settings → Remote Connection** alongside Harness's existing controls.

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.1.2/dsh-nekotunnel.tgz
```

Restart `dsh web` on each computer and open the settings panel locally. Paste a trusted RustDesk server export or enter the server address and public key. No fork, extra daemon or hand-edited configuration is required.

- Connect by ID with a password or request approval. Open the remote workspace in a separate browser tab.
- Start and stop sharing, choose automatic startup, rotate the temporary password, manage controller IDs, and delegate or revoke approval rights.
- New profiles start with sharing disabled. Existing 0.1.1 profiles retain their startup behavior. A connected owner can execute commands and change files. Grant access only to trusted devices.

The Chinese-language panel targets the Web profile. It has been exercised with the official npm distributions 0.3.0-rc.4 and 0.4.0-rc.1. Use a browser with loopback subdomain support. Installing the Web profile does not modify the separately packaged Desktop client.

The universal bundle contains Windows and Linux x64 and ARM64 modules. Platform-specific downloads are smaller. ZIP and tar.gz archives retain the standalone CLI and SDK. See [installation and access](https://github.com/AoiNyanko/NekoTunnel/blob/v0.1.2/docs/PLUGIN.md) and `SHA256SUMS`.
