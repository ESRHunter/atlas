"""Preserve local greetd settings and the first pre-Atlas backup."""
import os
from pathlib import Path
import pwd
import re
import shutil
import tempfile
import tomllib

COMMAND = "/usr/local/lib/atlas/greeter/session"
LEGACY = "/usr/bin/dbus-run-session -- /usr/bin/sway -c /usr/local/lib/atlas/greeter/sway.conf"


def configure(path):
    if path.is_symlink() or not path.is_file():
        raise SystemExit("Нужен обычный файл /etc/greetd/config.toml")
    original = path.read_text()
    config = tomllib.loads(original)
    session = config["default_session"]
    user = session.get("user", "greeter")
    if pwd.getpwnam(user).pw_uid == 0:
        raise SystemExit("Нужен непривилегированный пользователь greetd")
    if session.get("command") == COMMAND:
        return
    upgrading = session.get("command") == LEGACY
    lines = original.splitlines(keepends=True)
    inside = False
    for i, line in enumerate(lines):
        if line.lstrip().startswith("["):
            inside = bool(re.fullmatch(r"\s*\[default_session\]\s*(#.*)?", line.rstrip()))
        elif inside and re.match(r"\s*command\s*=", line):
            lines[i] = f'command = "{COMMAND}"\n'
            break
    session["command"] = COMMAND
    updated = "".join(lines)
    if tomllib.loads(updated) != config:
        raise SystemExit("Нестандартный конфиг greetd. Измените default_session.command вручную.")
    backup = path.with_name("config.toml.before-atlas")
    if backup.is_symlink() or (backup.exists() and not upgrading and backup.read_text() != original):
        raise SystemExit(f"Уже есть резервная копия {backup}. Проверьте её перед заменой.")
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        tmp.write(updated.encode())
    temp = Path(tmp.name)
    try:
        os.chown(temp, path.stat().st_uid, path.stat().st_gid)
        shutil.copystat(path, temp)
        if not backup.exists():
            os.link(path, backup)
        os.replace(temp, path)
    finally:
        temp.unlink(missing_ok=True)
    print(f"Прежняя конфигурация сохранена в {backup}")


if __name__ == "__main__":
    configure(Path("/etc/greetd/config.toml"))
