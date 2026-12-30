#!/bin/sh
set -eu
cd "$(dirname "$0")"
prefix="${DESTDIR:-}/usr/local"

if [ ! -x target/release/atlas ]; then
    echo 'Сначала выполните cargo build --release --locked от своего пользователя.' >&2
    exit 1
fi
if ! command -v foot >/dev/null; then
    echo "Установите Foot для стандартной конфигурации Atlas." >&2
    exit 1
fi

install -Dm644 wallpapers/atlas-waves.png "$prefix/share/atlas/wallpapers/atlas-waves.png"
install -Dm755 target/release/atlas "$prefix/lib/atlas/atlas"
if [ -x target/tools/bin/alacritty ]; then
    install -Dsm755 target/tools/bin/alacritty "$prefix/lib/atlas/alacritty"
fi
install -Dm644 session/atlas-tools.py "$prefix/lib/atlas/atlas-tools.py"
for file in atlas_controls.py atlas_wifi.py waybar.jsonc waybar.css; do
    install -Dm644 "session/$file" "$prefix/lib/atlas/$file"
done
for file in appearance.toml monitors.toml autostart.toml shell.toml keybindings.toml atlas.toml; do
    install -Dm644 "$file" "$prefix/share/atlas/$file"
done
install -Dm644 session/share/applications/atlas-terminal.desktop "$prefix/lib/atlas/share/applications/atlas-terminal.desktop"
install -Dm755 session/start-atlas "$prefix/bin/start-atlas"
install -Dm644 session/atlas.desktop "$prefix/share/wayland-sessions/atlas.desktop"
echo "Установлен сеанс Atlas в $prefix/share/wayland-sessions"
