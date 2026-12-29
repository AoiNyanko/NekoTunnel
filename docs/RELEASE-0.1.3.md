# NekoTunnel 0.1.3 — Connection Approvals

Approve or reject an incoming connection from a card in the lower-left corner of the local Harness Web app. The request shows the controller ID, device key and remaining time. Settings can stay closed. Requests expire after 60 seconds.

Set, change or clear a permanent password under **Settings → Remote Connection → NekoTunnel → 共享本机 → 固定密码**. It survives restarts and temporary password rotation. Changing credentials disconnects existing inbound sessions. Approval-only mode still requires an explicit decision.

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.1.3/dsh-nekotunnel.tgz
```

Restart Harness Web and reload the local page. Leave the controller password empty to ask the Host for approval. Only approve trusted devices. An authorized Harness owner can run commands and change files.

This update targets the stock Web profile. The plugin and standalone archives cover Windows and Linux on x64 and ARM64. See the [setup guide](https://github.com/AoiNyanko/NekoTunnel/blob/v0.1.3/docs/PLUGIN.md) and `SHA256SUMS`.
