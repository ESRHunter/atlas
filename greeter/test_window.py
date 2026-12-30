"""Run directly inside a graphical session. No system daemon or real accounts."""
import os
from pathlib import Path
import socket
import tempfile
import threading
import sys
import json
import struct
from protocol import receive


def main():
    with tempfile.TemporaryDirectory() as d, socket.socket(socket.AF_UNIX) as server:
        path = str(Path(d) / "mock.sock")
        server.bind(path)
        server.listen(1)
        os.environ["GREETD_SOCK"] = path
        sys.argv[1:] = ["--greet"]
        import preview
        from gi.repository import Gtk, GLib
        requests = []
        def mock():
            with server.accept()[0] as peer:
                for msg in [dict(type="auth_message", auth_message_type="secret",
                                 auth_message="Test"), dict(type="success"), dict(type="success")]:
                    size, = struct.unpack("=I", receive(peer, 4))
                    requests.append(json.loads(receive(peer, size)))
                    data = json.dumps(msg).encode()
                    peer.sendall(struct.pack("=I", len(data)) + data)

        threading.Thread(target=mock, daemon=True).start()
        preview.live.users = lambda: ["test"]
        preview.WAVES = Path(__file__).resolve().parents[1] / "wallpapers/atlas-waves.png"
        from gi.repository import Gdk
        css = Gtk.CssProvider()
        css.load_from_data(preview.CSS.replace("WAVES", preview.WAVES.as_uri()).encode())
        Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        ui = preview.Preview(snapshot=True)
        ui.auth.go.clicked()

        def answer():
            if not ui.auth.entry.get_visible():
                return True
            assert not ui.auth.entry.get_visibility()
            ui.auth.entry.set_text("demo")
            entry = ui.auth.entry
            pos = Gtk.EntryIconPosition.SECONDARY
            assert entry.get_icon_name(pos) == "view-reveal-symbolic"
            entry.emit("icon-release", pos, None)
            assert entry.get_visibility()
            ui.auth.conceal()
            assert not entry.get_visibility()
            entry.emit("icon-release", pos, None)
            assert entry.get_visibility()
            entry.emit("icon-release", pos, None)
            assert not entry.get_visibility()
            if os.environ.get("ATLAS_TEST_SNAPSHOT"):
                GLib.timeout_add(350, snapshot)
            else:
                entry.activate()
            return False

        def snapshot():
            ui.window.get_pixbuf().savev("target/greeter-login.png", "png", [], [])
            ui.auth.entry.activate()
            return False

        GLib.timeout_add(50, answer)
        GLib.timeout_add_seconds(5, Gtk.main_quit)
        Gtk.main()
        assert not ui.auth.entry.get_visibility() and not ui.auth.entry.get_text()
        assert len(requests) == 3, "Incomplete dialogue"
        assert requests[1]["response"] == "demo"
        assert requests[-1]["cmd"] == ["/usr/local/bin/start-atlas"]
        print("GTK → mock greetd → Atlas OK")


if __name__ == "__main__":
    main()
