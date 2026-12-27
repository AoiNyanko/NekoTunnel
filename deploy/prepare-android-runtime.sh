#!/usr/bin/env bash
# Run on x86-64 Linux. The build pins the archive hashes in dsh-Go itself.
# This optional mirror still carries versions missing from the live Packages index.
set -euo pipefail
[[ $# == 1 ]] || { echo 'Usage: prepare-android-runtime.sh DSH_GO_ROOT' >&2; exit 2; }
cd -P -- "$1"
[[ -f runtime/build-runtime.sh && -f tooling/check_runtime_bundle.py ]] || exit 2
unset RUNTIME_OUT
cache=runtime/.cache/termux
mkdir -p "$cache"
mirror=https://mirrors.ustc.edu.cn/termux/termux-main/pool/main
tmp=''
trap 'if [[ -n "$tmp" ]]; then rm -f -- "$tmp"; fi' EXIT
for arch in x86_64 aarch64; do
  for package in p/proot/proot_5.1.107.105 libt/libtalloc/libtalloc_2.6.0 liba/libandroid-shmem/libandroid-shmem_0.7; do
    name="$(basename "$package")_$arch.deb"
    hash=$(awk -F= -v name="[$name]" '$1 ~ /^[ \t]*\[/ && index($1,name)>0 {print $2}' runtime/build-runtime.sh)
    [[ $hash =~ ^[a-f0-9]{64}$ ]] || { echo "No matching pin for $name, using upstream builder" >&2; continue; }
    dest="$cache/$name"
    if [[ -f $dest ]] && echo "$hash  $dest" | sha256sum -c - >/dev/null; then continue; fi
    tmp=$(mktemp "$cache/$name.XXXXXX")
    if curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --max-time 90 "$mirror/$package"_"$arch.deb" -o "$tmp"; then
      echo "$hash  $tmp" | sha256sum -c -
      mv -- "$tmp" "$dest"
    else
      echo "Mirror unavailable for $name, using upstream builder" >&2
      rm -f -- "$tmp"
    fi
    tmp=''
  done
done
bash runtime/build-runtime.sh
python3 -I tooling/check_runtime_bundle.py arm64 x64
