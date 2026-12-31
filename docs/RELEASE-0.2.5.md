## Duplex tool sharing

Upgrade the receiving Harness plugin first, then update dsh-Go or the controlling Harness plugin. Restart each upgraded Harness profile. Existing polling clients can still connect. No hbbs or hbbr update is required.

- Send tool offers, approvals, calls and results over a dedicated encrypted MUX stream.
- Restore eligible tools after stream loss without replaying interrupted actions. Check the device before retrying an action with an unknown result.
- Cancel pending confirmations on withdrawal or revocation. Reopening a stream cannot restore a removed grant.
- Report reconnects and timeouts without logging tool arguments or credentials.

The universal plugin is dsh-nekotunnel.tgz. Windows ARM64 is cross-compiled. Android Debug builds are published separately in [dsh-Go](https://github.com/AoiNyanko/dsh-Go/releases).
