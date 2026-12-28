# First Release

NekoTunnel 0.1.0 connects applications by RustDesk ID over encrypted direct or relay connections. This first release packages the DeepSeek Harness **Cordis Host plugin**, a standalone command-line runtime, the Node.js SDK and the native library for Windows and Linux on x64 and ARM64.

- Share a dedicated Harness Host and reconnect to its sessions from a compatible client.
- Approve a new device locally or delegate connection approval to an authorized, connected device.
- Run named services without opening an inbound application port or starting a remote desktop.

Download one archive for the **Host** operating system and architecture. Verify its SHA-256 checksum, extract the entire folder and read `docs/PLUGIN.md`. The plugin needs Node.js 22+ and a compatible Harness installation. Desktop and Android applications are distributed separately.

**Access and compatibility** — An authorized Harness connection has owner-level access. Use an isolated instance with trusted peers. The binaries are unsigned. Windows ARM64 is cross-compiled. Direct TCP and QUIC availability depends on the network. If a direct connection times out, try the relay. After interruption, confirm session state before repeating any write or approval.

This release includes no private configuration or model credentials. Thank you to the RustDesk, DeepSeek Harness and dsh-Go communities.
