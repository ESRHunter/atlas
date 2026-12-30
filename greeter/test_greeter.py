import json
import os
from pathlib import Path
import pwd
import socket
import struct
import tempfile
import threading
import tomllib
import unittest

from configure import COMMAND, LEGACY, configure
from protocol import Conversation, receive


class Tests(unittest.TestCase):
    def exchange(self, messages, answers):
        client, server = socket.socketpair()
        auth = Conversation.__new__(Conversation)
        auth.socket = client
        client.settimeout(3)
        requests = []
        notes = []

        def respond():
            with server:
                for message in messages:
                    size, = struct.unpack("=I", receive(server, 4))
                    requests.append(json.loads(receive(server, size)))
                    data = json.dumps(message).encode()
                    server.sendall(struct.pack("=I", len(data)))
                    server.sendall(data)

        thread = threading.Thread(target=respond)
        thread.start()
        result = auth.authenticate("test", "/usr/local/bin/start-atlas",
                                   lambda text, secret: answers.pop(0), notes.append)
        thread.join(3)
        self.assertEqual(len(requests), len(messages))
        return result, requests, notes

    def test_multiple_prompts(self):
        prompts = [dict(type="auth_message", auth_message_type=t, auth_message=t)
                   for t in ("info", "secret", "visible")]
        result, calls, notes = self.exchange(prompts + [dict(type="success")]*2, ["test", "code"])
        self.assertTrue(result)
        self.assertEqual(notes, ["info"])
        self.assertEqual([x.get("response") for x in calls[1:4]], [None, "test", "code"])
        self.assertEqual(calls[-1]["cmd"], ["/usr/local/bin/start-atlas"])

    def test_failure_and_cancel(self):
        for messages in [[dict(type="error")],
                         [dict(type="auth_message", auth_message_type="secret", auth_message="?")],
                         [dict(type="success"), dict(type="error")]]:
            result, calls, _ = self.exchange(messages + [dict(type="success")], [None])
            self.assertFalse(result)
            self.assertEqual(calls[-1]["type"], "cancel_session")

    def test_backup(self):
        user = pwd.getpwuid(os.getuid()).pw_name if os.getuid() else "nobody"
        with tempfile.TemporaryDirectory() as d:
            config = Path(d) / "config.toml"
            text = f'[terminal]\nvt=7\n[default_session]\ncommand="old"\nuser="{user}"\n'
            config.write_text(text)
            configure(config)
            configure(config)
            self.assertEqual(tomllib.loads(config.read_text())["default_session"]["command"], COMMAND)
            self.assertEqual((Path(d) / "config.toml.before-atlas").read_text(), text)
            config.write_text(text.replace("old", LEGACY))
            configure(config)
            self.assertEqual((Path(d) / "config.toml.before-atlas").read_text(), text)
            config.write_text(text)
            configure(config)
            config.write_text(text.replace("old", "custom"))
            with self.assertRaises(SystemExit):
                configure(config)


if __name__ == "__main__":
    unittest.main()
