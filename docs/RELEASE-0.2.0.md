# NekoTunnel 0.2.0 — Multi-Instance and Relay Controls

Install the universal plugin on each participating DeepSeek Harness Web profile and restart the Web Host.

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.2.0/dsh-nekotunnel.tgz
```

- Pair from a QR code or invitation link. Browse projects and sessions across saved devices and open the selected instance's native Web workspace.
- Choose which tools to lend to a device. The receiving owner can approve, rename, scope, disable or remove them. Disconnecting removes the live tools and leaves the sessions on the receiving Host.
- Follow the relay announced by HBBS or pin one explicitly. Select TCP, WS, WSS on 443 or a custom WebSocket endpoint per relay. Unlisted relays keep the default. Existing pinned profiles and shared WSS gateways stay compatible.
- Set an optional IP family preference and try KCP or WebRTC direct connections. Public network reachability depends on both ends. The HTTPS management API alone does not turn on WSS.
- The Node.js SDK, native bridge and [dsh-Go Android Debug builds](https://github.com/AoiNyanko/dsh-Go/releases) share network settings and versioned pairing links.

## Upgrade notes

Use 0.2.0 on both ends for extended invitations. Only authorize trusted controllers. An approved Harness owner can change settings, edit files and run commands. Keep invitation links private. For a private network relay, explicitly pin it or add a rule on each end. Use WSS with a valid TLS certificate for public WebSocket gateways.

## Downloads

Choose `dsh-nekotunnel.tgz` for the universal Cordis plugin or a platform-specific plugin archive. The Windows and Linux x64 and ARM64 platform archives include the standalone CLI, SDK and native library. Windows ARM64 is cross-compiled. Verify the downloads with `SHA256SUMS`.

[Setup](https://github.com/AoiNyanko/NekoTunnel/blob/v0.2.0/docs/PLUGIN.md) · [Network configuration](https://github.com/AoiNyanko/NekoTunnel/blob/v0.2.0/docs/NETWORK.md) · [Access controls](https://github.com/AoiNyanko/NekoTunnel/blob/v0.2.0/docs/ACCESS.md)
