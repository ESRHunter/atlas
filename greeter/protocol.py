"""One greetd conversation. Only the GTK worker uses the socket."""
import json
import socket
import struct


def receive(sock, size):
    data = bytearray()
    while len(data) < size:
        chunk = sock.recv(size - len(data))
        if not chunk:
            raise ConnectionError("greetd disconnected")
        data.extend(chunk)
    return data


class Conversation:
    def __init__(self, path):
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(90)
        self.socket.connect(path)

    def send(self, kind, **fields):
        packet = json.dumps(dict(type=kind, **fields)).encode()
        self.socket.sendall(struct.pack("=I", len(packet)) + packet)
        size, = struct.unpack("=I", receive(self.socket, 4))
        if not 0 < size <= 1024 * 1024:
            raise ValueError("Invalid greetd response size")
        reply = json.loads(receive(self.socket, size))
        if not isinstance(reply, dict):
            raise ValueError("Invalid greetd response")
        return reply

    def authenticate(self, username, command, prompt, notify):
        started = False
        try:
            reply = self.send("create_session", username=username)
            while reply.get("type") == "auth_message":
                kind = reply["auth_message_type"]
                message = reply["auth_message"]
                if kind in ("visible", "secret"):
                    answer = prompt(message, kind == "secret")
                    if answer is None:
                        return False
                elif kind in ("info", "error"):
                    notify(message)
                    answer = None
                else:
                    raise ValueError("Unknown PAM message")
                reply = self.send("post_auth_message_response", response=answer)
                del answer
            if reply.get("type") != "success":
                return False
            reply = self.send("start_session", cmd=[command], env=["XDG_SESSION_TYPE=wayland"])
            started = reply.get("type") == "success"
            return started
        finally:
            if not started:
                try:
                    self.socket.settimeout(2)
                    self.send("cancel_session")
                except (OSError, ValueError):
                    pass
            self.socket.close()
