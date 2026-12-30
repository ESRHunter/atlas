#!/bin/sh
# Run this checkout as a native session from a logged-in Linux console.
set -eu
cd "$(dirname "$0")"
export ATLAS_CONFIG="$PWD/atlas.toml"
export PATH="$PWD/target/release:$PATH:$PWD/target/desktop/bin:$PWD/target/tools/bin"
export XDG_DATA_DIRS="$PWD/session/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

if [ ! -x target/release/atlas ]; then
    cargo build --release --locked
fi
for tool in foot fuzzel dbus-run-session; do
    if ! command -v "$tool" >/dev/null; then
        echo "Не найдена программа $tool" >&2
        exit 1
    fi
done
./target/release/atlas --session --check
if [ "${1:-}" = --check ]; then
    exit 0
fi

console=$(tty 2>/dev/null || true)
case "$console" in
    /dev/tty[0-9]*) ;;
    *) echo 'Войдите на свободной консоли (например, Ctrl+Alt+F3) и запустите скрипт там.' >&2
       exit 1 ;;
esac
if [ "$console" != "/dev/$(cat /sys/class/tty/tty0/active)" ]; then
    echo 'Для запуска Atlas переключитесь на эту консоль.' >&2
    exit 1
fi
export XDG_SESSION_TYPE=wayland
export XDG_CURRENT_DESKTOP=Atlas
export XDG_SESSION_DESKTOP=atlas
exec dbus-run-session -- ./target/release/atlas --session
