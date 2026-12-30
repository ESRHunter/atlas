#!/bin/sh
set -eu
cd "$(dirname "$0")"
export ATLAS_CONFIG="$PWD/atlas.toml"
if [ ! -x ./target/release/atlas ]; then cargo build --release --locked; fi
export PATH="$PWD/session:$PWD/target/release:$PWD/target/tools/bin:$PATH:$PWD/target/desktop/bin"
export XDG_DATA_DIRS="$PWD/session/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
case "${1:-}" in
    --check|ctl) exec ./target/release/atlas "$@" ;;
esac
export ATLAS_PRIVATE_BUS=1
exec dbus-run-session -- ./target/release/atlas "$@"
