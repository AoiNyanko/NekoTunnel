#!/usr/bin/env bash
# Linux only. The outer, dedicated Host registers scoped:<PRIVATE_IPC_DIR>/dsh.sock.
set -euo pipefail
umask 077
[[ $# == 2 ]] || { echo 'DSH_CHECKOUT PRIVATE_IPC_DIR' >&2; exit 1; }
here=$(cd "$(dirname "$0")/.." && pwd)
dsh=$(realpath "$1")
ipc=$(realpath "$2")
[[ -d "$ipc" && -O "$ipc" && $(stat -c %a "$ipc") == 700 && ! -e "$ipc/dsh.sock" ]] || exit 1
lab=$(mktemp -d)
echo "Disposable test data in $lab"
mkdir "$lab/work" "$lab/state"
printf '%s\n' '{"services":{"harness":"scoped:/ipc/dsh.sock"}}' >"$lab/settings.json"
exec bwrap --unshare-net --unshare-user --unshare-pid --unshare-ipc --unshare-uts --hostname neko-test --die-with-parent --new-session \
 --clearenv --setenv HOME /home/test --setenv PATH /opt/node/bin:/usr/bin:/bin --setenv LANG C.UTF-8 --setenv USER test \
 --setenv DSH_HOME /state/test-profile --setenv NEKO_EXTERNAL_RUNTIME 1 \
 --ro-bind /usr /usr --ro-bind /etc /etc --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
 --dev /dev --proc /proc --tmpfs /tmp --dir /home/test \
 --ro-bind "$(command -v node)" /opt/node/bin/node --ro-bind "$dsh" /opt/dsh \
 --ro-bind "$here/sdk.mjs" /opt/tunnel/sdk.mjs --ro-bind "$here/bridge" /opt/tunnel/bridge \
 --ro-bind "$here/tests/approval-fixture.mjs" /opt/tunnel/tests/approval-fixture.mjs \
 --ro-bind "$lab/settings.json" /settings.json \
 --bind "$lab/state" /state --bind "$ipc" /ipc --bind "$lab/work" /work --chdir /work \
 /opt/node/bin/node /opt/tunnel/tests/approval-fixture.mjs /opt/dsh /settings.json
