"""GTK side of the login session. Never invoked by preview mode."""
import os
import pwd
import queue
import subprocess
import threading
from pathlib import Path

from gi.repository import Gio, GLib, Gtk
from protocol import Conversation


def users():
    return sorted(p.pw_name for p in pwd.getpwall()
                  if 1000 <= p.pw_uid < 65534 and
                  Path(p.pw_shell).name not in ("false", "nologin"))


def sessions():
    # Only known launchers. Never interpret arbitrary .desktop Exec strings.
    result = {"Atlas": "/usr/local/bin/start-atlas"}
    for name, path in (("Umbriel", "/usr/bin/start-umbriel"),
                       ("Sway", "/usr/bin/sway"), ("GNOME", "/usr/bin/gnome-session"),
                       ("Plasma", "/usr/bin/startplasma-wayland")):
        if os.access(path, os.X_OK):
            result[name] = path
    return result


class Login:
    def __init__(self, ui, center, controls):
        self.ui = ui
        self.controls = controls
        self.answers = None
        self.entry = Gtk.Entry()
        self.entry.set_visibility(False)
        self.entry.set_input_purpose(Gtk.InputPurpose.PASSWORD)
        self.entry.set_placeholder_text("Имя пользователя")
        self.entry.set_width_chars(23)
        self.entry.connect("activate", lambda *_: self.submit())
        self.entry.connect("populate-popup", lambda _, menu: menu.hide())
        self.entry.set_no_show_all(True)
        box = Gtk.Box(spacing=4)
        box.set_halign(Gtk.Align.CENTER)
        box.set_name("enter")
        box.set_margin_top(12)
        box.add(self.entry)
        self.go = Gtk.Button(label="Войти  →")
        self.go.connect("clicked", lambda *_: self.submit())
        box.add(self.go)
        center.add(box)
        self.status = Gtk.Label()
        self.status.set_line_wrap(True)
        self.status.set_max_width_chars(48)
        self.status.set_justify(Gtk.Justification.CENTER)
        center.add(self.status)
        self.reset()

    def reset(self, message=""):
        self.answers = None
        for widget in self.controls:
            widget.set_sensitive(True)
        self.entry.set_text("")
        self.entry.set_visibility(False)
        self.entry.hide()
        self.go.set_sensitive(True)
        self.go.set_label("Войти  →")
        self.status.set_text(message)
        if self.ui.user == "Другой пользователь":
            self.ask("Имя пользователя", False)
        else:
            self.go.grab_focus()

    def ask(self, text, secret):
        self.entry.set_text("")
        self.entry.set_visibility(not secret)
        self.entry.set_input_purpose(Gtk.InputPurpose.PASSWORD if secret else Gtk.InputPurpose.FREE_FORM)
        self.entry.set_placeholder_text("Пароль" if secret else "Ответ")
        self.status.set_text(text.strip())
        self.entry.show()
        self.entry.set_sensitive(True)
        self.go.set_sensitive(True)
        self.go.set_label("→")
        self.entry.grab_focus()

    def submit(self):
        if not self.go.get_sensitive():
            return
        value = self.entry.get_text()
        self.entry.set_text("")
        self.entry.hide()
        self.go.set_sensitive(False)
        self.status.set_text("Проверка…")
        if self.answers is not None:
            self.answers.put(value)
            return
        username = value.strip() if self.ui.user == "Другой пользователь" else self.ui.user
        if not username:
            self.reset()
            return
        for widget in self.controls:
            widget.set_sensitive(False)
        self.answers = queue.Queue()
        command = self.ui.launchers[self.ui.session]
        threading.Thread(target=self.worker, args=(username, command, self.answers), daemon=True).start()

    def cancel(self):
        if self.answers is not None and self.entry.get_visible():
            self.entry.set_text("")
            self.entry.hide()
            self.go.set_sensitive(False)
            self.answers.put(None)
        elif self.answers is None:
            self.reset()

    def worker(self, username, command, answers):
        def prompt(text, secret):
            GLib.idle_add(self.ask, text, secret)
            return answers.get()

        def notify(text):
            GLib.idle_add(self.status.set_text, text)

        try:
            ok = Conversation(os.environ["GREETD_SOCK"]).authenticate(username, command, prompt, notify)
        except (OSError, ValueError, KeyError, TypeError):
            GLib.idle_add(self.reset, "Нет ответа от greetd. Повторите вход.")
            return
        if ok:
            GLib.idle_add(Gtk.main_quit)
        else:
            GLib.idle_add(self.reset, "Вход отменён или не удался.")


def switch_layout(index):
    try:
        subprocess.run(["/usr/bin/swaymsg", "input", "type:keyboard", "xkb_switch_layout", str(index)],
                       check=True, timeout=3, stdout=subprocess.DEVNULL)
        return True
    except (OSError, subprocess.SubprocessError):
        return False


def power(ui, title):
    method = {"Сон": "Suspend", "Выключить": "PowerOff", "Перезапуск": "Reboot"}[title]
    dialog = Gtk.MessageDialog(transient_for=ui.window, modal=True, text=title + "?")
    dialog.add_button("Отмена", Gtk.ResponseType.CANCEL)
    dialog.add_button(title, Gtk.ResponseType.OK)
    dialog.set_default_response(Gtk.ResponseType.CANCEL)
    result = dialog.run()
    dialog.destroy()
    if result == Gtk.ResponseType.OK:
        try:
            bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
            bus.call_sync("org.freedesktop.login1", "/org/freedesktop/login1",
                          "org.freedesktop.login1.Manager", method, GLib.Variant("(b)", (False,)),
                          None, Gio.DBusCallFlags.NONE, 4000, None)
        except GLib.Error:
            ui.message("Действие недоступно")
