#!/usr/bin/env bash
# For an existing, dedicated Harness installation. This script never reads a
# password, creates an identity, changes grants or enables a startup service.
set -eo pipefail
config=$(realpath "$1")
cli=$(realpath "$2")
cd "$(dirname "$0")"
if ! command -v node >/dev/null; then
  source "$HOME/.nvm/nvm.sh"
fi
set -u
umask 077
export NEKO_RUNTIME="$PWD/bin/nekotunnel"
[[ -r "$config" && -r "$cli" && -x "$NEKO_RUNTIME" ]] || exit 1
exec node bridge/host.mjs "$config" "$cli"
