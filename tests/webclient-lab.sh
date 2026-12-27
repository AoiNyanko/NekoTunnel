#!/usr/bin/env bash
# Node 24+, bubblewrap, hbbs, hbbr, NekoTunnel and a pinned WebClient npm ci.
# Keep the password-only compatibility test confined to a loopback namespace.
set -euo pipefail
if [[ "$1" != --inside ]]; then
  here=$(cd "$(dirname "$0")" && pwd)
  # hbbr reserves 127/8 for its console. This address exists only in the private netns.
  if [[ "$1" != --net ]]; then
    export ORIGINAL_NET=$(readlink /proc/self/ns/net)
    exec unshare -Urn bash "$0" --net "$@"
  fi
  shift
  [[ "$ORIGINAL_NET" != "$(readlink /proc/self/ns/net)" && $EUID == 0 ]] || exit 1
  ip link set lo up
  ip addr add 198.18.0.9/32 dev lo
  exec bwrap --unshare-user --uid 1000 --gid 1000 --unshare-pid --die-with-parent --new-session \
    --clearenv --setenv PATH /opt:/usr/bin:/bin --setenv HOME /lab --setenv USER tester \
    --ro-bind /usr /usr --ro-bind /etc /etc --symlink usr/bin /bin --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
    --dev /dev --proc /proc --tmpfs /tmp --tmpfs /lab --chdir /lab \
    --ro-bind "$(command -v node)" /opt/node --ro-bind "$(realpath "$1")" /opt/nekotunnel \
    --ro-bind "$(realpath "$2")" /opt/hbbs --ro-bind "$(realpath "$3")" /opt/hbbr \
    --ro-bind "$(realpath "$4")" /web --ro-bind "$here" /tests /bin/bash /tests/webclient-lab.sh --inside
fi
[[ "$PWD" == /lab && $$ -le 2 && ! -e /sys/class/net/eth0 ]] || exit 1
umask 077
mkdir share
head -c 262157 /dev/urandom >share/sample
hbbs -r 198.18.0.9:21117 -k _ >id.log 2>&1 &
for i in {1..60};do [[ -s id_ed25519.pub ]] && break; sleep .1;done
hbbr -k _ >relay.log 2>&1 &
export NEKO_PASSWORD=$(head -c 32 /dev/urandom |base64)
peer=$(nekotunnel -c host.json init --host --server 198.18.0.9:21116 --relay 198.18.0.9:21117 --key "$(cat id_ed25519.pub)" |python3 -c "import json,sys;print(json.load(sys.stdin)['id'])")
python3 - <<'PY'
import json
with open('host.json') as f: c=json.load(f)
c.update(legacy_files='/lab/share',legacy_terminal=True)
with open('host.json','w') as f: json.dump(c,f)
PY
nekotunnel -c host.json serve >host.log 2>&1 &
for i in {1..80};do grep -q READY host.log && break; sleep .1; done
grep READY host.log
timeout 45 node /tests/webclient-legacy.mjs /web "$peer" || { tail -4 host.log; exit 1; }
