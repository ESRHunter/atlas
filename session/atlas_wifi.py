"""Atlas Wi-Fi selector. NetworkManager owns the profiles and secrets."""
import os
import pwd
import subprocess

import gi
gi.require_version("Gtk", "3.0")
gi.require_version("NM", "1.0")
from gi.repository import GLib, Gtk, NM

SEC = getattr(NM, "80211ApSecurityFlags")


def security(ap):
    flags = ap.get_rsn_flags() | ap.get_wpa_flags()
    if flags & SEC.KEY_MGMT_PSK:
        return "wpa-psk"
    if flags & SEC.KEY_MGMT_SAE:
        return "sae"
    if flags & SEC.KEY_MGMT_OWE:
        return "owe"
    if flags or ap.get_flags() & 1:
        return "advanced"
    return "open"


def network_name(ap):
    return NM.utils_ssid_to_utf8(ap.get_ssid().get_data()).replace("\n", " ")


def new_profile(ap, password):
    mode = security(ap)
    if mode == "advanced":
        raise ValueError("Настройте этот тип защиты через «Другие сети»")
    profile = NM.SimpleConnection.new()
    base = NM.SettingConnection.new()
    base.props.id = network_name(ap)
    base.props.type = "802-11-wireless"
    base.add_permission("user", pwd.getpwuid(os.getuid()).pw_name, None)
    profile.add_setting(base)
    wifi = NM.SettingWireless.new()
    wifi.props.ssid = ap.get_ssid()
    profile.add_setting(wifi)
    if mode != "open":
        auth = NM.SettingWirelessSecurity.new()
        auth.props.key_mgmt = mode
        if mode != "owe":
            auth.props.psk = password
        profile.add_setting(auth)
    return profile


def button(name, action):
    widget = Gtk.Button(label=name)
    widget.connect("clicked", lambda *_: action())
    return widget


class Wifi:
    def __init__(self, window):
        self.window = window
        self.client = NM.Client.new(None)
        self.device = None
        self.pending = False
        self.error = ""
        self.last = None
        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12, margin=16)
        window.add(body)
        header = Gtk.Box(spacing=10)
        body.add(header)
        self.summary = Gtk.Label(xalign=0)
        self.summary.set_ellipsize(3)
        header.pack_start(self.summary, True, True, 0)
        self.toggle = button("Включить", self.radio)
        header.add(self.toggle)
        self.scan = button("Обновить", self.rescan)
        header.add(self.scan)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        body.pack_start(scroll, True, True, 0)
        self.rows = Gtk.ListBox()
        self.rows.set_selection_mode(Gtk.SelectionMode.NONE)
        self.rows.connect("row-activated", lambda _, row: self.activate(row))
        scroll.add(self.rows)
        self.info = Gtk.Label(xalign=0)
        self.info.set_line_wrap(True)
        body.add(self.info)
        body.add(button("Другие сети и профили…", lambda: subprocess.Popen(["foot", "-e", "nmtui"])))
        self.refresh()
        self.timer = GLib.timeout_add_seconds(2, self.refresh)
        window.connect("destroy", lambda *_: GLib.source_remove(self.timer))

    def refresh(self):
        devices = [d for d in self.client.get_devices() if isinstance(d, NM.DeviceWifi)]
        dev = self.device = next((d for d in devices if d.get_active_access_point()),
                                 next(iter(devices), None))
        powered = self.client.wireless_get_enabled()
        radio_ok = self.client.wireless_hardware_get_enabled()
        self.toggle.set_label("Выключить" if powered else "Включить")
        self.toggle.set_sensitive(bool(dev and radio_ok and not self.pending))
        self.scan.set_sensitive(bool(dev and powered and radio_ok and not self.pending))
        self.rows.set_sensitive(not self.pending)
        active = dev.get_active_access_point() if dev and dev.get_state() == NM.DeviceState.ACTIVATED else None
        if not self.client.get_nm_running():
            title = "NetworkManager не запущен"
        elif not dev:
            title = "Адаптер Wi-Fi не найден"
        elif not radio_ok:
            title = "Wi-Fi заблокирован аппаратно"
        elif not powered:
            title = "Wi-Fi выключен"
        elif active and active.get_ssid():
            title = "Подключено · " + network_name(active)
        elif NM.DeviceState.PREPARE <= dev.get_state() <= NM.DeviceState.SECONDARIES:
            title = "Подключение…"
        else:
            title = "Нет подключения"
        self.summary.set_text(title)
        best = {}
        if dev and powered and radio_ok:
            for ap in dev.get_access_points():
                if not ap.get_ssid():
                    continue
                key = (ap.get_ssid().get_data(), security(ap))
                old = best.get(key)
                if old is None or ap == active or (old != active and ap.get_strength() > old.get_strength()):
                    best[key] = ap
        aps = sorted(best.values(), key=lambda ap: (ap != active, -ap.get_strength()))
        self.info.set_text(self.error or ("Выберите сеть для подключения" if aps else ""))
        fingerprint = [(ap.get_path(), ap.get_strength(), ap == active, security(ap)) for ap in aps]
        if self.last == fingerprint:
            return True
        self.last = fingerprint
        for row in self.rows.get_children():
            row.destroy()
        for ap in aps:
            row = Gtk.ListBoxRow()
            row.ap = ap
            row.active = ap == active
            box = Gtk.Box(spacing=10, margin=10)
            level = ap.get_strength()
            icon = ("weak", "ok", "good", "excellent")[min(3, level // 25)]
            box.add(Gtk.Image.new_from_icon_name("network-wireless-signal-" + icon + "-symbolic", Gtk.IconSize.BUTTON))
            name = Gtk.Label(label=network_name(ap), xalign=0)
            name.set_ellipsize(3)
            box.pack_start(name, True, True, 0)
            if security(ap) != "open":
                box.add(Gtk.Image.new_from_icon_name("changes-prevent-symbolic", Gtk.IconSize.MENU))
            box.add(Gtk.Label(label=f"{level}%"))
            if row.active:
                box.add(Gtk.Label(label="Отключить"))
            row.add(box)
            self.rows.add(row)
        self.rows.show_all()
        return True

    def request(self, obj, operation, *args):
        self.pending = True
        self.error = "Выполняется…"
        self.refresh()

        def done(source, result, *_):
            try:
                getattr(source, operation + "_finish")(result)
                self.error = ""
            except GLib.Error as err:
                self.error = err.message
            self.pending = False
            self.refresh()
        getattr(obj, operation + "_async")(*args, None, done)

    def radio(self):
        self.error = ""
        self.client.wireless_set_enabled(not self.client.wireless_get_enabled())
        self.refresh()

    def rescan(self):
        self.request(self.device, "request_scan")

    def activate(self, row):
        ap, dev = row.ap, self.device
        if self.pending or not dev:
            return
        if row.active:
            if dev.get_active_access_point() == ap:
                self.request(dev, "disconnect")
            return
        saved = next((c for c in dev.get_available_connections() if ap.connection_valid(c)), None)
        if saved:
            self.request(self.client, "activate_connection", saved, dev, ap.get_path())
            return
        mode = security(ap)
        if mode == "advanced":
            self.error = "Для этой сети откройте «Другие сети и профили»."
            self.refresh()
            return
        dialog = Gtk.Dialog(title="Подключение к Wi-Fi", transient_for=self.window, modal=True)
        dialog.add_button("Отмена", Gtk.ResponseType.CANCEL)
        dialog.add_button("Подключиться", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        area = dialog.get_content_area()
        area.set_border_width(15)
        area.set_spacing(12)
        area.add(Gtk.Label(label=network_name(ap)))
        entry = Gtk.Entry()
        if mode in ("wpa-psk", "sae"):
            entry.set_placeholder_text("Пароль сети")
            entry.set_visibility(False)
            entry.set_input_purpose(Gtk.InputPurpose.PASSWORD)
            entry.set_activates_default(True)
            area.add(entry)
        elif mode == "open":
            area.add(Gtk.Label(label="Открытая сеть без шифрования"))
        dialog.show_all()
        try:
            if dialog.run() == Gtk.ResponseType.OK:
                profile = new_profile(ap, entry.get_text())
                self.request(self.client, "add_and_activate_connection", profile, dev, ap.get_path())
        finally:
            entry.set_text("")
            dialog.destroy()
