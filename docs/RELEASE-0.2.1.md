# NekoTunnel 0.2.1 — Localized Diagnostics and Recovery

This patch makes the Harness console quieter and fixes an issue that could prevent the Windows Host from recovering after a failed registration.

- Console messages follow the system language for English, Chinese, Japanese and Korean. Other locales fall back to English. Set `NEKO_LOG_LANG=en` before launching the Host to force English.
- Messages identify the affected operation and distinguish API reporting failures from HBBS registration failures. Repeated warnings are grouped. A recovery message reports the number of failed attempts.
- Routine socket closures appear only with `NEKO_DEBUG=1`. Diagnostics omit raw server responses, endpoint addresses and credentials.
- Windows releases the previous management pipe before waiting to register again. Existing profiles and relay rules continue to work. CLI readiness markers remain unchanged.

## Upgrade the Harness Web plugin

```sh
dsh plugin --profile web add https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.2.1/dsh-nekotunnel.tgz
```

Restart the Web Host to load the update. The universal plugin includes Windows and Linux binaries for x64 and ARM64. Windows ARM64 is cross-compiled. Platform archives also include the standalone CLI, SDK and native library.

[Console settings](https://github.com/AoiNyanko/NekoTunnel/blob/v0.2.1/docs/PLUGIN.md#console-diagnostics) · [Download checksums](https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.2.1/SHA256SUMS)
