#!/bin/sh
set -eu
cd "$(dirname "$0")"
for tool in /usr/bin/sway /usr/bin/swaymsg /usr/bin/dbus-run-session /usr/local/bin/start-atlas; do
    test -x "$tool" || { echo "Не найден $tool" >&2; exit 1; }
done
env -u DISPLAY -u WAYLAND_DISPLAY GDK_BACKEND=none /usr/bin/python3 -IsB -c 'import gi,tomllib; gi.require_version("Gtk","3.0"); from gi.repository import Gtk'
dest=/usr/local/lib/atlas/greeter
install -d -m755 "$dest"
install -m644 preview.py live.py protocol.py sway.conf "$dest/"
install -m755 run session "$dest/"
/usr/bin/python3 -IB configure.py
echo 'Atlas Greeter настроен. Службы не перезапускались. Для входа нужен активный greetd.'
