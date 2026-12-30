#!/usr/bin/env python3
"""Atlas Greeter and standalone preview."""
import datetime
import getpass
import sys
import os
from pathlib import Path

import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk

WAVES = Path(__file__).resolve().parents[1] / "wallpapers/atlas-waves.png"
LIVE = sys.argv[1:] == ["--greet"]
if LIVE:
    if not os.environ.get("GREETD_SOCK") or os.geteuid() == 0:
        raise SystemExit("Требуется сеанс greetd от непривилегированного пользователя")
    import live
    WAVES = Path("/usr/local/share/atlas/wallpapers/atlas-waves.png")

CSS = """
#login-row { background: transparent; border: none; box-shadow: none; }
#login-row entry {
    background: rgba(12,12,12,.54); border: 1px solid rgba(255,255,255,.36);
    border-radius: 12px; box-shadow: none; color: white; padding: 6px 12px;
}
#login-row entry:focus { border-color: rgba(255,255,255,.8); }
#login-row entry image { background: transparent; color: #eee; padding: 3px; }
#login-row entry placeholder { color: #ccc; }
#login-go, #login-go label { color: #191919; }
#login-go { background: #e0e0e0; border-radius: 12px; }
#login-go:hover { background: white; }

* { color: #f0f0f0; font-family: Sans; font-size: 15px; }
window { background-color: #202020; }
#scene {
    background-image: linear-gradient(rgba(12,12,12,.29),rgba(8,8,8,.50)), url("WAVES");
    background-size: cover; background-position: center;
}
#brand { font-weight: bold; letter-spacing: 5px; font-size: 16px; }
#clock { font-size: 88px; font-weight: 300; letter-spacing: -4px; }
#date { color: #dedede; font-size: 17px; }
#avatar { font-size: 28px; font-weight: bold; border-radius: 40px;
    background: linear-gradient(145deg,#eee,#aaa); color: #242424; }
button { background: transparent; padding: 8px 13px; border: 1px solid transparent;
    border-radius: 12px; box-shadow: none; text-shadow: none; transition: 150ms ease; }
button:hover, button:focus { background: rgba(255,255,255,.13); }
button:focus { border-color: #aaa; }
#user label { font-size: 19px; font-weight: bold; }
#enter { background: rgba(24,24,24,.76); border-color: rgba(255,255,255,.28); padding: 6px 6px 6px 18px; }
#enter:hover, #enter:focus { border-color: #eee; }
#arrow { color: #181818; background: #e0e0e0; border-radius: 8px; padding: 6px 10px; font-size: 19px; }
#muted { color: #ccc; font-size: 13px; }
#bar, popover { background: #191919; border: none; }
#bar { padding: 0 12px; }
#bar label { font-size: 13px; }
#body { padding: 20px 24px; }
#notice { background: #202020; border-radius: 12px; padding: 14px; }
"""

def label(text, name=""):
    widget = Gtk.Label(label=text)
    widget.set_name(name)
    return widget

def row(gap=6):
    return Gtk.Box(spacing=gap)

def column(gap=0):
    return Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=gap)

def button(text, action, icon=None):
    widget = Gtk.Button()
    content = row(8)
    if icon:
        content.add(Gtk.Image.new_from_icon_name(icon, Gtk.IconSize.BUTTON))
    caption = label(text)
    content.add(caption)
    widget.caption = caption
    widget.add(content)
    widget.connect("clicked", lambda _: action())
    return widget

def choice(options, changed, icon=None):
    def show():
        if trigger.menu is None:
            menu = Gtk.Popover.new(trigger)
            trigger.menu = menu
            choices = column(2)
            menu.add(choices)

            def pick(value):
                trigger.caption.set_text(value + "  ⌄")
                changed(value)
                menu.popdown()

            for item in options:
                choices.add(button(item, lambda value=item: pick(value)))
            choices.show_all()
        trigger.menu.popup()

    trigger = button(options[0] + "  ⌄", show, icon)
    trigger.menu = None
    return trigger

class Preview:
    def __init__(self, snapshot=False):
        self.window = Gtk.OffscreenWindow() if snapshot else Gtk.Window(title="Atlas Greeter · Предпросмотр")
        if LIVE:
            self.window.fullscreen()
            self.window.connect("delete-event", lambda *_: True)
        else:
            self.window.set_default_size(1100, 720)
        self.window.connect("destroy", lambda *_: Gtk.main_quit())
        self.window.connect("key-press-event", self.key)
        self.layout = "EN" if LIVE else "RU"
        self.session = "Atlas"
        self.timer = None
        self.stack = Gtk.Stack()
        self.stack.set_name("scene")
        self.stack.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.stack.set_transition_duration(350)
        self.window.add(self.stack)
        body = column()
        body.set_name("body")
        self.stack.add_named(body, "login")
        top = row()
        top.add(label("ATLAS", "brand"))
        if not LIVE:
            top.pack_end(label("Предпросмотр", "muted"), False, False, 0)
        body.add(top)

        center = column(4)
        center.set_halign(Gtk.Align.CENTER)
        center.set_valign(Gtk.Align.CENTER)
        body.pack_start(center, True, True, 0)
        self.clock = label("", "clock")
        self.date = label("", "date")
        center.add(self.clock)
        center.add(self.date)
        self.avatar = label("", "avatar")
        self.avatar.set_size_request(76, 76)
        self.avatar.set_halign(Gtk.Align.CENTER)
        self.avatar.set_margin_top(40)
        center.add(self.avatar)
        names = live.users() + ["Другой пользователь"] if LIVE else [getpass.getuser(), "Гость"]
        self.launchers = live.sessions() if LIVE else {"Atlas": "", "Umbriel": ""}
        self.select_user(names[0])
        users = choice(names, self.select_user)
        users.set_name("user")
        users.set_halign(Gtk.Align.CENTER)
        center.add(users)
        sessions = choice(list(self.launchers), self.select_session, "video-display-symbolic")
        if LIVE:
            self.auth = live.Login(self, center, [users, sessions])
        else:
            self.enter = button("••••••••", self.login)
            self.enter.set_name("enter")
            self.enter.set_margin_top(12)
            self.enter.set_tooltip_text("Показать переход без пароля · Enter")
            self.enter.set_size_request(300, -1)
            self.enter.get_child().pack_end(label("→", "arrow"), False, False, 0)
            center.add(self.enter)
        sessions.set_halign(Gtk.Align.CENTER)
        center.add(sessions)

        bottom = row()
        body.add(bottom)
        self.language = button(self.layout, self.toggle, "input-keyboard-symbolic")
        bottom.add(self.language)
        self.notice = label("", "muted")
        bottom.pack_start(self.notice, True, True, 0)
        for text, icon in [("Выключить", "system-shutdown"), ("Перезапуск", "view-refresh"), ("Сон", "weather-clear-night")]:
            bottom.pack_end(button(text, lambda t=text: live.power(self, t) if LIVE else self.message(t + " · демо"), icon+"-symbolic"), False, False, 0)

        desktop = column()
        self.stack.add_named(desktop, "desktop")
        bar = row(18)
        bar.set_name("bar")
        desktop.add(bar)
        self.desktop_name = label("Atlas")
        bar.add(self.desktop_name)
        bar.add(label("◈    1    2    3    4    5    6    7    8    9"))
        self.small_clock = label("")
        bar.pack_end(self.small_clock, False, False, 0)
        back = button("Вернуться к экрану входа", self.back, "go-previous-symbolic")
        back.set_name("notice")
        back.set_halign(Gtk.Align.CENTER)
        back.set_valign(Gtk.Align.CENTER)
        desktop.pack_start(back, True, True, 0)
        self.tick()
        GLib.timeout_add_seconds(1, self.tick)
        self.window.show_all()
        if LIVE:
            self.auth.reset()
        else:
            self.enter.grab_focus()

    def tick(self):
        now = datetime.datetime.now()
        day = "Понедельник Вторник Среда Четверг Пятница Суббота Воскресенье".split()[now.weekday()]
        month = "января февраля марта апреля мая июня июля августа сентября октября ноября декабря".split()[now.month-1]
        self.date.set_text(f"{day}, {now.day} {month}")
        self.clock.set_text(now.strftime("%H:%M"))
        self.small_clock.set_text(self.layout + "     " + self.clock.get_text())
        return True

    def select_user(self, name):
        self.user = name
        self.avatar.set_text(name[:2].upper())
        if hasattr(self, "auth"):
            self.auth.reset()

    def select_session(self, name):
        self.session = name

    def message(self, text):
        if self.timer:
            GLib.source_remove(self.timer)
        self.notice.set_text(text)
        def clear():
            self.notice.set_text("")
            self.timer = None
            return False
        self.timer = GLib.timeout_add(2200, clear)

    def toggle(self):
        if LIVE and not live.switch_layout(0 if self.layout == "RU" else 1):
            self.message("Не удалось сменить раскладку")
            return
        self.layout = "EN" if self.layout == "RU" else "RU"
        self.language.caption.set_text(self.layout)
        self.tick()

    def login(self):
        self.desktop_name.set_text(f"{self.session}  ·  {self.user}  ·  Демо")
        self.stack.set_visible_child_name("desktop")

    def back(self):
        self.stack.set_visible_child_name("login")
        self.enter.grab_focus()

    def key(self, window, event):
        if LIVE:
            if event.keyval == Gdk.KEY_Escape:
                self.auth.cancel()
                return True
            return False
        if event.keyval == Gdk.KEY_Escape:
            if self.stack.get_visible_child_name() == "desktop":
                self.back()
            else:
                window.destroy()
            return True
        if event.keyval == Gdk.KEY_F11:
            if window.get_window().get_state() & Gdk.WindowState.FULLSCREEN:
                window.unfullscreen()
            else:
                window.fullscreen()
            return True
        return False

if __name__ == "__main__":
    css = Gtk.CssProvider()
    css.load_from_data(CSS.replace("WAVES", WAVES.as_uri()).encode())
    Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    snapshot = sys.argv[1:] == ["--snapshot"]
    preview = Preview(snapshot)
    if snapshot:
        def save():
            try:
                folder = WAVES.parents[1] / "target"
                folder.mkdir(exist_ok=True)
                preview.window.get_pixbuf().savev(str(folder / "greeter-preview.png"), "png", [], [])
                preview.enter.clicked()
                assert preview.stack.get_visible_child_name() == "desktop"
                preview.back()
                preview.toggle()
                assert preview.layout == "EN"
            finally:
                Gtk.main_quit()
            return False
        GLib.timeout_add(450, save)
    Gtk.main()
