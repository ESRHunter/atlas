"""Small desktop utilities for the bundled Atlas configuration."""
import os
import sys
import subprocess
from pathlib import Path

def adjust_brightness(direction):
    panels = sorted(Path("/sys/class/backlight").glob("*"))
    if not panels:
        raise SystemExit("Нет доступной подсветки монитора")
    panel = panels[0]
    maximum = int((panel / "max_brightness").read_text())
    current = int((panel / "brightness").read_text())
    level = min(maximum, max(1, current + direction * max(1, maximum // 20)))
    subprocess.run([
        "busctl", "--system", "call", "org.freedesktop.login1",
        "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session",
        "SetBrightness", "ssu", "backlight", panel.name, str(level)
    ], check=True)


if __name__ == "__main__" and sys.argv[1] in ("brighter", "dimmer"):
    adjust_brightness(1 if sys.argv[1] == "brighter" else -1)
    sys.exit(0)

if __name__ == "__main__" and sys.argv[1] == "bluetooth":
    os.execlp("blueman-manager", "blueman-manager")

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gio, GLib, Gtk


def launch(window, app, files):
    try:
        app.launch(files, Gdk.Display.get_default().get_app_launch_context())
    except GLib.Error as error:
        dialog = Gtk.MessageDialog(
            transient_for=window, message_type=Gtk.MessageType.ERROR,
            buttons=Gtk.ButtonsType.CLOSE, text=error.message
        )
        dialog.run()
        dialog.destroy()
    else:
        window.destroy()


def applications(window):
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, margin=14)
    search = Gtk.SearchEntry(placeholder_text="Найти приложение")
    box.pack_start(search, False, False, 0)
    scroll = Gtk.ScrolledWindow()
    rows = Gtk.ListBox()
    scroll.add(rows)
    box.pack_start(scroll, True, True, 0)
    window.add(box)
    apps = sorted(Gio.AppInfo.get_all(), key=lambda app: app.get_display_name().casefold())
    for app in apps:
        if not app.should_show():
            continue
        row = Gtk.ListBoxRow()
        row.app = app
        row.keywords = (app.get_display_name() + " " + app.get_executable()).casefold()
        line = Gtk.Box(spacing=12, margin=9)
        if app.get_icon():
            line.pack_start(Gtk.Image.new_from_gicon(app.get_icon(), Gtk.IconSize.LARGE_TOOLBAR), False, False, 0)
        line.add(Gtk.Label(label=app.get_display_name(), xalign=0))
        row.add(line)
        rows.add(row)

    def filter_apps(entry):
        query = entry.get_text().casefold().strip()
        rows.set_filter_func(lambda row: query in row.keywords)
        first = next((r for r in rows.get_children() if r.get_child_visible()), None)
        rows.select_row(first)

    def activate(entry):
        row = rows.get_selected_row()
        if row and row.get_child_visible():
            launch(window, row.app, [])

    rows.connect("row-activated", lambda _, row: launch(window, row.app, []))
    search.connect("changed", filter_apps)
    search.connect("activate", activate)
    search.connect("stop-search", lambda _: window.destroy())
    box.show_all()
    filter_apps(search)
    search.grab_focus()


def wallpaper(window):
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, margin=10)
    chooser = Gtk.FileChooserWidget(action=Gtk.FileChooserAction.OPEN)
    chooser.set_local_only(True)
    pictures = GLib.get_user_special_dir(GLib.UserDirectory.DIRECTORY_PICTURES)
    chooser.set_current_folder(pictures or str(Path.home()))
    images = Gtk.FileFilter()
    images.set_name("Обои · PNG, JPEG, WebP")
    for kind in ("image/png", "image/jpeg", "image/webp"):
        images.add_mime_type(kind)
    chooser.add_filter(images)
    box.pack_start(chooser, True, True, 0)
    actions = Gtk.Box(spacing=8)
    modes = Gtk.ComboBoxText()
    for key, title in [("cover", "Заполнить"), ("fit", "Вписать"), ("stretch", "Растянуть")]:
        modes.append(key, title)
    modes.set_active_id(os.environ.get("ATLAS_WALLPAPER_MODE", "cover"))
    actions.pack_start(modes, False, False, 0)
    box.pack_start(actions, False, False, 0)
    box.reorder_child(actions, 0)
    window.add(box)

    def apply(name):
        if not name:
            return
        atlas = os.environ.get("ATLAS_BIN", "atlas")
        try:
            path = "" if name == "solid" else name
            subprocess.run([atlas, "wallpaper", path, modes.get_active_id()],
                           capture_output=True, text=True, check=True)
            subprocess.run([atlas, "ctl", "reload"], capture_output=True, text=True, check=True)
        except subprocess.CalledProcessError as error:
            dialog = Gtk.MessageDialog(transient_for=window, message_type=Gtk.MessageType.ERROR,
                                       buttons=Gtk.ButtonsType.CLOSE, text="Не удалось применить обои")
            dialog.format_secondary_text(error.stderr)
            dialog.run()
            dialog.destroy()
        else:
            window.destroy()

    for label, name in [("Без обоев", "solid"), ("Волны", "builtin"), ("Применить", None)]:
        button = Gtk.Button(label=label)
        button.connect("clicked", lambda _, n=name: apply(n or chooser.get_filename()))
        actions.pack_start(button, True, True, 0)
    chooser.connect("file-activated", lambda widget: apply(widget.get_filename()))


def files(window):
    chooser = Gtk.FileChooserWidget(action=Gtk.FileChooserAction.OPEN)
    chooser.set_current_folder(str(Path.home()))

    def open_file(widget):
        file = widget.get_file()
        if not file:
            return
        try:
            app = file.query_default_handler(None)
        except GLib.Error:
            dialog = Gtk.AppChooserDialog.new(window, Gtk.DialogFlags.MODAL, file)
            result = dialog.run()
            app = dialog.get_app_info() if result == Gtk.ResponseType.OK else None
            dialog.destroy()
        if app:
            launch(window, app, [file])

    chooser.connect("file-activated", open_file)
    window.add(chooser)


if __name__ == "__main__":
    mode = sys.argv[1]
    Gtk.Settings.get_default().set_property("gtk-application-prefer-dark-theme", True)
    windows = {"apps": applications, "files": files, "wallpaper": wallpaper}
    if mode == "wifi":
        from atlas_wifi import Wifi
        windows["wifi"] = Wifi
    window = Gtk.Window(title={"wifi": "Wi-Fi · Atlas", "apps": "Приложения", "wallpaper": "Обои", "files": "Файлы"}[mode])
    window.set_default_size(520 if mode in ("apps", "wifi") else 840, 480)
    window.connect("destroy", Gtk.main_quit)
    window.connect("key-press-event", lambda w, e: w.destroy() if e.keyval == Gdk.KEY_Escape else False)
    windows[mode](window)
    window.show_all()
    Gtk.main()
