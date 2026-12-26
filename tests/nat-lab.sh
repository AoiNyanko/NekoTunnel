#!/usr/bin/env bash
# All routing state, keys, test processes and network addresses live inside
# disposable unprivileged namespaces. No host firewall or route is changed.
set -Eeuo pipefail
export PATH="$PATH:/usr/sbin"
if [[ ${1:-} != --inside ]]; then
  export PARENT_NET="$(readlink /proc/self/ns/net)"
  export NT="$(realpath "$1")" HBBS="$(realpath "$2")" HBBR="$(realpath "$3")"
  exec unshare -Urnpf --mount-proc bash "$0" --inside
fi
[[ -n ${PARENT_NET:-} && $(readlink /proc/self/ns/net) != "$PARENT_NET" && $$ -eq 1 ]] || exit 2
umask 077
work=$(mktemp -d)
cd "$work"
cleanup() {
  local rc=$?
  if ((rc)); then
    for pid in "${router[@]}"; do nsenter -t "$pid" -n nft list table ip lab | grep -E "counter" || :; done
    grep -E -i 'error|failed|refused|timeout|ready|not found|offline|panicked' ./*.log 2>/dev/null | tail -16 || :
  fi
  for p in $(jobs -pr); do kill "$p" 2>/dev/null || :;done
  cd /
  rm -rf -- "$work"
}
trap cleanup EXIT
ip link set lo up
echo 1 >/proc/sys/net/ipv4/ip_forward
# Root namespace is the WAN; two NAT routers give identically addressed
# private hosts independent external mappings.
for i in 1 2;do
  unshare -n sleep 900 & router[$i]=$!
  unshare -n sleep 900 & node[$i]=$!
  sleep .1
  r=(nsenter -t "${router[$i]}" -n)
  n=(nsenter -t "${node[$i]}" -n)
  ip link add name "wan$i" type veth peer name ext
  ip link set ext netns "${router[$i]}"
  ip addr add 198.18.$i.1/24 dev "wan$i"
  ip link set "wan$i" up
  ip link add name lan type veth peer name host
  ip link set lan netns "${router[$i]}"
  ip link set host netns "${node[$i]}"
  "${r[@]}" ip link set lo up
  "${r[@]}" ip addr add 198.18.$i.2/24 dev ext
  "${r[@]}" ip addr add 10.99.0.1/24 dev lan
  "${r[@]}" ip link set ext up
  "${r[@]}" ip link set lan up
  "${r[@]}" ip route add default via 198.18.$i.1
  "${r[@]}" sh -c 'echo 1 >/proc/sys/net/ipv4/ip_forward'
  "${r[@]}" nft -f - <<'RULES'
table ip lab {
 chain input { type filter hook input priority filter; iifname "ext" udp dport 1-65535 counter drop; }
 chain nat { type nat hook postrouting priority srcnat; oifname "ext" masquerade; }
 chain forward { type filter hook forward priority filter; policy drop; iifname "lan" counter accept; ct state established,related counter accept; }
}
RULES
  "${n[@]}" ip link set lo up
  "${n[@]}" ip addr add 10.99.0.2/24 dev host
  "${n[@]}" ip link set host up
  "${n[@]}" ip route add default via 10.99.0.1
done
idserver=198.18.1.1
# UDP replies must leave with the same source that the NAT mapping targeted.
ip route replace 198.18.2.0/24 dev wan2 src "$idserver"
"$HBBS" -r "$idserver:21117" -k _ >hbbs.log 2>&1 &
for _ in {1..80};do [[ -s id_ed25519.pub ]] && break; sleep .1; done
key=$(cat id_ed25519.pub)
"$HBBR" -k _ >hbbr.log 2>&1 &
sleep 1
common=(init --server "$idserver:21116" --relay "$idserver:21117" --key "$key")
password=$(head -c 32 /dev/urandom|base64)
read_key(){ python3 -c "import json,sys; print(json.load(sys.stdin)['$1'])"; }
host=$(printf '%s\n' "$password" | "$NT" -c host.json "${common[@]}" --host |read_key id)
controller=$("$NT" -c client.json "${common[@]}" |read_key public)
"$NT" -c host.json service echo builtin:echo
"$NT" -c host.json grant "$controller" echo
nsenter -t "${node[1]}" -n "$NT" -c host.json serve >host.log 2>&1 &
for _ in {1..100};do grep -q 'READY' host.log && break; sleep .1;done
grep 'READY' host.log
check(){
  local route=$1 expected=$2
  echo "test $route, expected $expected"
  printf '%s\n' "$password" | nsenter -t "${node[2]}" -n "$NT" -c client.json check "$host" --route "$route" 2>&1 |tee result.log
  grep -q "authenticated path=$expected kx=1" result.log
  grep -q 'PASS access denied' result.log
}
check direct quic
check relay hbbr
# Only the routers' inter-peer traffic is dropped. Both control planes
# remain available. Auto must fall back to the existing relay.
nft -f - <<'RULES'
table ip faults {
 chain forward { type filter hook forward priority filter; policy drop; }
}
RULES
check auto hbbr
nft delete table ip faults
# Impair the isolated links in each direction.
tc qdisc add dev wan1 root netem delay 7ms 2ms loss 1%
tc qdisc add dev wan2 root netem delay 7ms 2ms loss 1%
check direct quic
tc -s qdisc show dev wan1
tc -s qdisc show dev wan2
echo "NAT lab PASS"
