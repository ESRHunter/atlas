#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

usage() {
    echo 'Установка Atlas: ./install.sh [--with-greeter] [--skip-deps | --dry-run [arch|gentoo|debian|ubuntu|fedora]]'
}
fail() { echo "$*" >&2; exit 1; }
greeter=no
if [[ ${1:-} == --with-greeter ]]; then
    greeter=yes
    shift
fi
mode=${1:-install}
case "$mode" in
    --help|-h) usage; exit ;;
    --dry-run) (( $# <= 2 )) || fail 'Слишком много аргументов' ;;
    --skip-deps|install) (( $# <= 1 )) || fail 'Слишком много аргументов' ;;
    *) usage >&2; exit 2 ;;
esac
run() {
    if [[ $mode == --dry-run ]]; then
        printf '%q ' "$@"
        printf '\n'
    else
        "$@"
    fi
}
if [[ $mode != --dry-run ]]; then
    (( EUID != 0 )) || fail 'Запустите ./install.sh от обычного пользователя без sudo.'
    command -v sudo >/dev/null || fail 'Для установки требуется sudo.'
fi

rust_ready() {
    local version
    version=$(rustc --version 2>/dev/null) || return 1
    [[ $version =~ ^rustc\ ([0-9]+)\.([0-9]+) ]] || return 1
    (( BASH_REMATCH[1] > 1 || BASH_REMATCH[2] >= 89 )) && command -v cargo >/dev/null
}

if [[ $mode != --skip-deps ]]; then
    distro=${2:-}
    if [[ -z $distro ]]; then
        [[ -r /etc/os-release ]] || fail 'Не найден /etc/os-release. См. --skip-deps.'
        . /etc/os-release
        distro=${ID:-unknown}
    fi
    echo "Atlas — $distro"
    common=(foot fuzzel swaylock pipewire wireplumber nano btop)
    case "$distro" in
        arch)
            manager=(pacman -S --needed)
            packages=("${common[@]}" base-devel pkgconf wayland libinput libdrm mesa
                systemd-libs seatd libxkbcommon cairo pango dbus xorg-xwayland
                ttf-dejavu pipewire-pulse pipewire-alsa gtk3 python-gobject networkmanager firefox
                libnm wpa_supplicant bluez bluez-utils blueman pipewire-audio polkit)
            compiler=(rust)
            ;;
        debian|ubuntu)
            manager=(apt-get install)
            packages=("${common[@]}" build-essential pkg-config libwayland-dev libinput-dev
                libdrm-dev libgbm-dev libegl1 libgles2 libudev-dev libseat-dev libxkbcommon-dev
                libcairo2-dev libpango1.0-dev dbus-daemon xwayland fonts-dejavu-core
                pipewire-pulse pipewire-alsa python3-gi gir1.2-gtk-3.0 network-manager ca-certificates
                gir1.2-nm-1.0 wpasupplicant bluez blueman libspa-0.2-bluetooth polkitd)
            if [[ $distro == debian ]]; then packages+=(firefox-esr); else packages+=(firefox); fi
            compiler=(rustup)
            ;;
        fedora)
            manager=(dnf install)
            packages=("${common[@]}" gcc pkgconf-pkg-config wayland-devel libinput-devel
                libdrm-devel mesa-libgbm-devel mesa-libEGL libglvnd-gles systemd-devel
                libseat-devel libxkbcommon-devel cairo-devel pango-devel dbus-daemon
                xorg-x11-server-Xwayland dejavu-sans-fonts dejavu-sans-mono-fonts
                pipewire-pulseaudio pipewire-alsa gtk3 python3-gobject NetworkManager-tui firefox
                NetworkManager NetworkManager-wifi NetworkManager-libnm wpa_supplicant bluez blueman polkit)
            compiler=(rust cargo)
            ;;
        gentoo)
            manager=(emerge --ask --noreplace)
            packages=(virtual/pkgconfig virtual/libudev dev-libs/wayland dev-libs/libinput
                x11-libs/libdrm media-libs/mesa sys-auth/seatd x11-libs/libxkbcommon
                x11-libs/cairo x11-libs/pango sys-apps/dbus x11-base/xwayland
                media-fonts/dejavu gui-terms/foot gui-apps/fuzzel 'gui-apps/swaylock[pam]'
                'media-video/pipewire[sound-server,pipewire-alsa,bluetooth]' media-video/wireplumber
                'x11-libs/gtk+:3[introspection,wayland]' dev-python/pygobject
                app-editors/nano sys-process/btop 'net-misc/networkmanager[tools,wifi,introspection]' www-client/firefox-bin
                net-wireless/wpa_supplicant net-wireless/bluez net-wireless/blueman sys-auth/polkit)
            compiler=(dev-lang/rust-bin)
            if [[ $mode != --dry-run ]] && ! portageq get_repo_path / guru >/dev/null 2>&1 &&
                ! portageq match / gui-apps/fuzzel | grep -q .; then
                fail 'Для Fuzzel подключите GURU по инструкции в README.md.'
            fi
            ;;
        *) fail "Нет профиля для $distro. Установите зависимости вручную и используйте --skip-deps." ;;
    esac
    if [[ $greeter == yes ]]; then
        if [[ $distro == gentoo ]]; then
            packages+=(gui-libs/greetd gui-wm/sway)
            # Sway and the installed wlroots must agree on Xwayland support.
            if [[ $mode == --dry-run ]]; then
                echo 'При необходимости будет предложен USE-флаг X для Sway.'
            elif portageq has_version / 'gui-libs/wlroots[X]' &&
                ! portageq has_version / gui-wm/sway &&
                [[ -d /etc/portage/package.use && ! -e /etc/portage/package.use/atlas-sway ]]; then
                echo 'wlroots собран с X. Для совместимости Sway предлагается gui-wm/sway X.'
                read -r -p 'Добавить флаг в /etc/portage/package.use/atlas-sway? [y/N] ' answer
                if [[ $answer == [Yy] ]]; then
                    printf '%s\n' 'gui-wm/sway X' | sudo tee -a /etc/portage/package.use/atlas-sway
                fi
            fi
        else
            packages+=(greetd sway)
        fi
    fi
    if ! rust_ready && ! command -v rustup >/dev/null; then
        if [[ ${compiler[0]} == rustup ]] && { command -v cargo >/dev/null || command -v rustc >/dev/null; }; then
            fail 'Обновите системный Rust до 1.89+ или настройте rustup. См. README.md.'
        fi
        packages+=("${compiler[@]}")
    fi
    if [[ ${manager[0]} == apt-get ]]; then run sudo apt-get update; fi
    run sudo "${manager[@]}" "${packages[@]}"
fi

# A second network manager can disconnect a working interface. Ask first.
offer_service() {
    local service=$1 answer
    if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null; then
        if systemctl is-active --quiet "$service" && systemctl is-enabled --quiet "$service"; then return; fi
        local manager=systemd
    elif command -v rc-service >/dev/null && command -v rc-update >/dev/null; then
        if rc-service "$service" status >/dev/null 2>&1 && [[ -e /etc/runlevels/default/$service ]]; then return; fi
        local manager=openrc
    else
        echo "Проверьте службу $service вручную."
        return
    fi
    if [[ $service == NetworkManager ]]; then
        echo 'Если сетью управляет другая служба, запуск NetworkManager может прервать соединение.'
    fi
    if [[ -t 0 ]] && read -r -p "Запустить $service и включить автозагрузку? [y/N] " answer && [[ $answer == [Yy] ]]; then
        if [[ $manager == systemd ]]; then
            sudo systemctl enable --now "$service" || echo "Проверьте службу $service."
        else
            sudo rc-update add "$service" default || echo "Проверьте автозагрузку $service."
            rc-service "$service" status >/dev/null 2>&1 || sudo rc-service "$service" start || echo "Проверьте службу $service."
        fi
    else
        echo "Настройки $service оставлены без изменений."
    fi
}

cargo_cmd=(cargo)
if ! rust_ready && [[ $mode != --skip-deps ]] &&
    { command -v rustup >/dev/null || [[ ${compiler[0]} == rustup ]]; }; then
    run rustup toolchain install stable --profile minimal
    cargo_cmd=(rustup run stable cargo)
fi
export CARGO_TARGET_DIR="$PWD/target" ATLAS_CONFIG="$PWD/atlas.toml"
if [[ $mode != --dry-run ]]; then
    if [[ ${cargo_cmd[0]} == cargo ]]; then
        rust_ready || fail 'Нужны Rust 1.89+ и Cargo. См. README.md.'
    fi
    for tool in foot fuzzel dbus-run-session Xwayland swaylock pipewire wireplumber wpctl python3 nmcli nmtui blueman-manager; do
        command -v "$tool" >/dev/null || fail "Не найден $tool"
    done
    python3 -c 'import gi; gi.require_version("Gtk", "3.0"); gi.require_version("NM", "1.0"); from gi.repository import Gtk, NM'
fi
run "${cargo_cmd[@]}" build --release --locked
run target/release/atlas --session --check
run sudo ./install-session.sh
if [[ $mode == install ]]; then
    offer_service NetworkManager
    offer_service bluetooth
elif [[ $mode == --dry-run ]]; then
    echo 'При необходимости будет предложен запуск NetworkManager и bluetooth.'
fi
if [[ $greeter == yes ]]; then
    run sudo ./greeter/install.sh
fi
if [[ $mode != --dry-run ]]; then
    personal="${XDG_CONFIG_HOME:-$HOME/.config}/atlas/atlas.toml"
    if [[ -f $personal ]] && ! grep -Eq '^[[:space:]]*include[[:space:]]*=' "$personal"; then
        echo "Сохранён прежний $personal без include. Новые файлы оформления и оболочки не подключены." >&2
        echo 'Как перейти на комплектные настройки, см. «Обновление старого профиля» в README.md.' >&2
    fi
    echo 'Выберите Atlas при входе или запустите start-atlas из TTY. Проверка звука: wpctl status'
fi
