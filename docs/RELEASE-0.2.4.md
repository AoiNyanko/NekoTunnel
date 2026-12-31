## NekoTunnel 0.2.4

This Web controller patch fixes two issues found during the multi-host rollout.

* Selected session titles and active buttons stay legible when you hover over them in a light theme.
* The project index labels a device **只读历史** when only its history stream is reachable. It hides the unavailable workspace and new-session actions. Refresh the index to check again after restoring access.

The [0.2.3 features](https://github.com/AoiNyanko/NekoTunnel/releases/tag/v0.2.3) are included. Existing profiles and the Android Debug build with the 0.2.3 guest adapter remain compatible. The patch changes the controller UI only. Full editing and terminals still require access to the isolated workspace.

Install the [universal plugin](https://github.com/AoiNyanko/NekoTunnel/releases/download/v0.2.4/dsh-nekotunnel.tgz) on your Web controller profile and restart Harness. See the [operator guide](https://github.com/AoiNyanko/NekoTunnel/blob/v0.2.4/docs/PLUGIN.md).
