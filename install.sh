#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

mode=${1:-install}
case "$mode" in
    --help|-h) echo 'Установка Gentoo: ./install.sh [--dry-run | --skip-deps]'; exit ;;
    install|--dry-run|--skip-deps) ;;
    *) echo "Неизвестный параметр: $mode" >&2; exit 2 ;;
esac
(( $# <= 1 )) || exit 2

packages=(
    virtual/pkgconfig virtual/libudev dev-libs/wayland dev-libs/libinput
    x11-libs/libdrm media-libs/mesa sys-auth/seatd x11-libs/libxkbcommon
    x11-libs/cairo x11-libs/pango sys-apps/dbus x11-base/xwayland
    media-fonts/dejavu gui-terms/foot gui-apps/fuzzel 'gui-apps/swaylock[pam]'
    'media-video/pipewire[sound-server,pipewire-alsa]' media-video/wireplumber
    'x11-libs/gtk+:3[introspection,wayland]' dev-python/pygobject
    app-editors/nano sys-process/btop 'net-misc/networkmanager[tools]' www-client/firefox-bin
)
if ! command -v cargo >/dev/null || ! command -v rustc >/dev/null; then
    packages+=(dev-lang/rust-bin)
fi
if [[ $mode == --dry-run ]]; then
    printf 'sudo emerge --ask --noreplace %q ' "${packages[0]}"
    printf '%q ' "${packages[@]:1}"
    printf '\ncargo build --release --locked\ntarget/release/atlas --session --check\nsudo ./install-session.sh\n'
    exit
fi
if (( EUID == 0 )); then
    echo 'Запустите ./install.sh от обычного пользователя без sudo.' >&2
    exit 1
fi
if [[ $mode == install ]]; then
    if ! command -v emerge >/dev/null; then
        echo 'Автоустановка пакетов доступна в Gentoo. См. --skip-deps в README.md.' >&2
        exit 1
    fi
    if ! portageq get_repo_path / guru >/dev/null 2>&1 && ! portageq match / gui-apps/fuzzel | grep -q .; then
        echo 'Для Fuzzel подключите GURU по инструкции в README.md.' >&2
        exit 1
    fi
    sudo emerge --ask --noreplace "${packages[@]}" || {
        echo 'Проверьте сообщения Portage, USE-флаги и ключевые слова в README.md.' >&2
        exit 1
    }
fi
for tool in cargo rustc foot fuzzel dbus-run-session Xwayland swaylock pipewire wireplumber wpctl python3; do
    command -v "$tool" >/dev/null || { echo "Не найден $tool" >&2; exit 1; }
done
python3 -c 'import gi; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk'
export CARGO_TARGET_DIR="$PWD/target" ATLAS_CONFIG="$PWD/atlas.toml"
cargo build --release --locked
target/release/atlas --session --check
sudo ./install-session.sh
echo 'Выберите Atlas при входе или запустите start-atlas из TTY. Проверка звука: wpctl status'
