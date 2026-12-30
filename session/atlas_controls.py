"""Desktop controls, using session permissions only."""
import os
from pathlib import Path
import subprocess
from gi.repository import Gio, GLib, Gtk


def audio(*args):
    return subprocess.run(["wpctl", *args], env=dict(os.environ, LC_ALL="C"),
                          capture_output=True, text=True, timeout=2, check=True).stdout


def backlight():
    for path in sorted(Path("/sys/class/backlight").glob("*")):
        try:
            maximum = int((path / "max_brightness").read_text())
            current = int((path / "brightness").read_text())
            if maximum > 0:
                return path, current, maximum
        except (OSError, ValueError):
            continue
    raise OSError("Подсветка недоступна")


def brightness(value=None, step=0):
    path, current, maximum = backlight()
    if value is None:
        value = current * 100 / maximum + 5 * step
    level = max(1, min(maximum, round(max(value, 1) * maximum / 100)))
    bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
    bus.call_sync("org.freedesktop.login1", "/org/freedesktop/login1/session/auto",
                  "org.freedesktop.login1.Session", "SetBrightness",
                  GLib.Variant("(ssu)", ("backlight", path.name, level)),
                  None, Gio.DBusCallFlags.NONE, 1500, None)


class Controls:
    def __init__(self, window, focus):
        self.body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, margin=18)
        window.add(self.body)
        self.timers = {}
        self.errors = {}
        self.scales = {}
        self.syncing = False
        for key, title in [("volume", "Громкость"), ("brightness", "Яркость")]:
            row = Gtk.Box(spacing=8)
            row.add(Gtk.Label(label=title))
            self.body.add(row)
            if key == "volume":
                self.mute = Gtk.Button(label="Без звука")
                self.mute.connect("clicked", self.toggle)
                row.pack_end(self.mute, False, False, 0)
            scale = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, int(key == "brightness"), 100, 1)
            scale.set_digits(0)
            scale.set_value_pos(Gtk.PositionType.RIGHT)
            scale.connect("format-value", lambda _, value: f"{value:.0f}%")
            scale.connect("value-changed", self.schedule, key)
            self.scales[key] = scale
            self.body.add(scale)
            self.errors[key] = Gtk.Label(xalign=0)
            self.body.add(self.errors[key])
        self.refresh()
        self.scales[focus].grab_focus()
        self.timer = GLib.timeout_add_seconds(2, self.refresh)
        window.connect("destroy", self.close)

    def close(self, *_):
        GLib.source_remove(self.timer)
        for key, timer in list(self.timers.items()):
            GLib.source_remove(timer)
            self.apply(key)

    def refresh(self):
        self.syncing = True
        for key, scale in self.scales.items():
            if key in self.timers:
                continue
            try:
                if key == "volume":
                    text = audio("get-volume", "@DEFAULT_AUDIO_SINK@")
                    value = float(text.split()[1]) * 100
                    self.mute.set_label("Включить звук" if "MUTED" in text else "Без звука")
                else:
                    _, current, maximum = backlight()
                    value = current * 100 / maximum
                if not scale.get_sensitive():
                    self.errors[key].set_text("")
                scale.set_sensitive(True)
                scale.set_value(value)
            except (OSError, ValueError, IndexError, subprocess.SubprocessError):
                scale.set_sensitive(False)
                self.errors[key].set_text("Нет аудиовыхода · проверьте WirePlumber" if key == "volume"
                                          else "Подсветка не найдена")
        self.mute.set_sensitive(self.scales["volume"].get_sensitive())
        self.syncing = False
        return True

    def toggle(self, *_):
        try:
            audio("set-mute", "@DEFAULT_AUDIO_SINK@", "toggle")
            self.refresh()
        except (OSError, subprocess.SubprocessError):
            self.errors["volume"].set_text("Не удалось переключить звук")

    def schedule(self, scale, key):
        if not self.syncing and key not in self.timers:
            self.timers[key] = GLib.timeout_add(75, self.apply, key)

    def apply(self, key):
        self.timers.pop(key, None)
        value = round(self.scales[key].get_value())
        try:
            if key == "volume":
                audio("set-volume", "@DEFAULT_AUDIO_SINK@", f"{value}%")
            else:
                brightness(value)
            self.errors[key].set_text("")
        except (OSError, GLib.Error, subprocess.SubprocessError):
            self.errors[key].set_text("Не удалось изменить громкость" if key == "volume"
                                      else "Проверьте доступ к подсветке через login1")
        return False


class Bluetooth:
    def __init__(self, window):
        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12, margin=16)
        window.add(body)
        header = Gtk.Box(spacing=8)
        body.add(header)
        self.title = Gtk.Label(xalign=0)
        header.pack_start(self.title, True, True, 0)
        self.toggle = Gtk.Button()
        self.toggle.connect("clicked", self.power)
        header.add(self.toggle)
        self.rows = Gtk.ListBox()
        self.rows.set_selection_mode(Gtk.SelectionMode.NONE)
        self.rows.connect("row-activated", self.select)
        scroll = Gtk.ScrolledWindow()
        scroll.add(self.rows)
        body.pack_start(scroll, True, True, 0)
        self.info = Gtk.Label(xalign=0)
        self.info.set_line_wrap(True)
        body.add(self.info)
        self.manage = Gtk.Button(label="Поиск и сопряжение в Blueman…")
        self.manage.connect("clicked", self.manager)
        body.add(self.manage)
        self.bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
        self.last = None
        self.busy = False
        self.refresh()
        self.timer = GLib.timeout_add_seconds(3, self.refresh)
        window.connect("destroy", lambda *_: GLib.source_remove(self.timer))

    def refresh(self):
        try:
            devices = self.bus.call_sync("org.bluez", "/", "org.freedesktop.DBus.ObjectManager",
                "GetManagedObjects", None, None, Gio.DBusCallFlags.NO_AUTO_START, 1500, None).unpack()[0]
        except GLib.Error:
            devices = {}
        adapters = [(props["org.bluez.Adapter1"].get("Powered", False), path)
                    for path, props in devices.items() if "org.bluez.Adapter1" in props]
        self.on, self.adapter = max(adapters, default=(False, None))
        self.title.set_text("Bluetooth включён" if self.on else
                            "Bluetooth выключен" if self.adapter else "Проверьте службу Bluetooth и адаптер")
        self.toggle.set_label("Выключить" if self.on else "Включить")
        self.toggle.set_sensitive(bool(self.adapter) and not self.busy)
        self.manage.set_sensitive(self.on and not self.busy)
        self.rows.set_sensitive(self.on and not self.busy)
        paired = []
        for path, props in devices.items():
            device = props.get("org.bluez.Device1", {})
            if self.on and device.get("Adapter") == self.adapter and (device.get("Paired") or device.get("Connected")):
                paired.append((device.get("Alias", "Устройство"), path, device.get("Connected", False)))
        paired.sort()
        if self.last != paired:
            self.last = paired
            for row in self.rows.get_children():
                row.destroy()
            for name, path, connected in paired:
                row = Gtk.ListBoxRow()
                row.path = path
                row.connected = connected
                box = Gtk.Box(spacing=10, margin=12)
                label = Gtk.Label(label=name, xalign=0)
                label.set_ellipsize(3)
                box.pack_start(label, True, True, 0)
                box.add(Gtk.Label(label="Отключить" if connected else "Подключить"))
                row.add(box)
                self.rows.add(row)
            self.rows.show_all()
        return True

    def request(self, path, interface, method, params=None):
        if self.busy:
            return
        self.busy = True
        self.info.set_text("Выполняется…")
        self.refresh()
        def complete(bus, result):
            try:
                bus.call_finish(result)
                self.info.set_text("")
            except GLib.Error as err:
                self.info.set_text(err.message)
            self.busy = False
            self.refresh()
        self.bus.call("org.bluez", path, interface, method, params, None,
                      Gio.DBusCallFlags.NONE, 25000, None, complete)

    def power(self, *_):
        self.request(self.adapter, "org.freedesktop.DBus.Properties", "Set",
                     GLib.Variant("(ssv)", ("org.bluez.Adapter1", "Powered", GLib.Variant("b", not self.on))))

    def select(self, _, row):
        self.request(row.path, "org.bluez.Device1", "Disconnect" if row.connected else "Connect")

    def manager(self, *_):
        try:
            proc = subprocess.Popen(["blueman-manager"])
        except OSError:
            self.info.set_text("Установите Blueman")
            return
        def check():
            if proc.poll() is None:
                return True
            if proc.returncode:
                self.info.set_text("Ошибка Blueman. Проверьте запуск blueman-applet.")
            return False
        GLib.timeout_add_seconds(1, check)
