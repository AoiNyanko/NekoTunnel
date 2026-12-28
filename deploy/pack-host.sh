#!/usr/bin/env bash
# Build from the NekoTunnel source tree. Keep credentials and test data outside it.
set -euo pipefail
[[ $# == 2 ]] || { echo 'pack-host.sh RELEASE_BINARY NEW_OUTPUT_DIRECTORY' >&2; exit 1; }
bin=$(realpath "$1")
out=$(realpath -m "$2")
cd "$(dirname "$0")/.."
test -x "$bin"
umask 077
mkdir "$out"
mkdir "$out/bin" "$out/bridge" "$out/include" "$out/docs"
cp include/nekotunnel.h "$out/include/"
lib="$(dirname "$bin")/libnekotunnel.so"
if [[ -f "$lib" ]]; then install -m 700 "$lib" "$out/bin/"; fi
install -m 700 "$bin" "$out/bin/nekotunnel"
install -m 700 deploy/host.sh "$out/host.sh"
cp bridge/{host.mjs,embedded.mjs,desktop.mjs,plugin.mjs,cordis.patch.yml,files-cli.mjs,managed.mjs,harness.mjs,stdio.mjs} "$out/bridge/"
cp sdk.mjs files.mjs events.mjs package.json LICENSE README.md "$out/"
cp docs/{QUICKSTART,ACCESS,INTEGRATIONS,NETWORK}.md "$out/docs/"
cp docs/{QUICKSTART,ACCESS}.md "$out/"
echo 0.1.0-preview.3 >"$out/VERSION"
tar -C "$(dirname "$out")" -czf "$out.tar.gz" "$(basename "$out")"
