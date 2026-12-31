# NekoTunnel 0.2.2

- Owners can opt into persistent approval delegation for a verified device. Reconnection still requires authentication with matching identity, key and service scope. Revoke even while offline.
- Tool lending now reports approval and availability per tool. A late close from an old loan no longer withdraws its replacement. Small remote prompts carry a sender fingerprint for device selection without restricting other authorized tools.
- Private Unix sockets left by interrupted processes can be reclaimed after ownership and liveness checks.
- Automatic connections without a WSS gateway can use the remaining connection deadline for relay fallback.

Update the Harness plugin on each host and restart Harness. Existing configuration remains valid. Android test builds are published separately in [dsh-Go](https://github.com/AoiNyanko/dsh-Go/releases).

Cross-network WebRTC and KCP timeouts remain under investigation. Windows ARM64 is cross-compiled.
