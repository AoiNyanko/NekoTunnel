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
mkdir "$out/bin" "$out/bridge"
install -m 700 "$bin" "$out/bin/nekotunnel"
install -m 700 deploy/host.sh "$out/host.sh"
cp bridge/{host.mjs,plugin.mjs,cordis.patch.yml,files-cli.mjs,managed.mjs,harness.mjs,stdio.mjs} "$out/bridge/"
cp sdk.mjs files.mjs events.mjs package.json LICENSE docs/PREVIEW.md docs/ACCESS.md "$out/"
echo 0.1.0-dev >"$out/VERSION"
tar -C "$(dirname "$out")" -czf "$out.tar.gz" "$(basename "$out")"
