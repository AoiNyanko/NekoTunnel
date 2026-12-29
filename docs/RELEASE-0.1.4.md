# NekoTunnel 0.1.4 — Remembered Devices

## Host approvals

Choose **同意此次接入** for a single session or **同意并记住** to approve future manual requests by the same signed controller ID and public key for the same services. Only the local owner can remember a decision. Delegates still have session-only authority.

In **Settings → Remote Connection**, the stock Harness device directory now shows NekoTunnel workspace connections through DeviceHub. The plugin's **共享本机 → 接入记录** keeps the last login, offline devices and remembered decisions across restarts. Removing a device ends its active connections and withdraws remembered approval. A valid password or a new owner decision can grant access again.

The standalone Host supports `requests approve <id> --remember` and `requests forget <device-uuid>`. Keep the adjacent `*.devices.json` private. Existing installations start with no remembered approvals.

## Client compatibility

An authenticated Host now reports a specific password rejection when it can do so unambiguously. The updated dsh-Go client keeps saved passwords on transport loss, ambiguous denials and failed replacement attempts. Older Hosts continue to work with generic errors. Android packages are distributed separately.

## Install

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.1.4/dsh-nekotunnel.tgz
```

Restart the Web Host after installing. The universal plugin includes Windows and Linux builds for x64 and ARM64. Platform archives include the standalone CLI and SDK. See [plugin setup](https://github.com/AoiNyanko/NekoTunnel/blob/v0.1.4/docs/PLUGIN.md) and [access controls](https://github.com/AoiNyanko/NekoTunnel/blob/v0.1.4/docs/ACCESS.md).

Access to a Harness workspace grants full control of that instance, including commands and files. Check the requesting device's key before remembering it.
