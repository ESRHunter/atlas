#!/usr/bin/env bash
# No network, root access or package manager required.
set -euo pipefail
cd "$(dirname "$0")"
check_plan() {
    local plan
    plan=$(./install.sh --dry-run "$1")
    [[ $plan == *"sudo $2 "* && $plan == *"$3"* && $plan == *"$4"* ]]
    for package in foot fuzzel swaylock pipewire wireplumber bluez blueman; do
        [[ $plan == *"$package"* ]]
    done
    [[ $plan == *'build --release --locked'*'--session --check'*'sudo ./install-session.sh'* ]]
    case "$1" in
        debian|ubuntu) [[ $plan == *gir1.2-nm-1.0*libspa-0.2-bluetooth* ]] ;;
        arch) [[ $plan == *libnm*bluez-utils*pipewire-audio* ]] ;;
        gentoo) [[ $plan == *wifi*introspection*net-wireless/bluez* ]] ;;
        fedora) [[ $plan == *NetworkManager-wifi*NetworkManager-libnm* ]] ;;
    esac
    echo "$1 OK"
}
check_plan arch pacman pipewire-pulse seatd
check_plan debian apt-get firefox-esr libseat-dev
check_plan ubuntu apt-get ' firefox ' pipewire-alsa
check_plan fedora dnf pipewire-pulseaudio libseat-devel
check_plan gentoo emerge sound-server firefox-bin
if ./install.sh --dry-run unknown 2>/dev/null; then exit 1; fi
if ./install.sh --skip-deps ubuntu 2>/dev/null; then exit 1; fi
for distro in arch gentoo debian ubuntu fedora; do
    plan=$(./install.sh --with-greeter --dry-run "$distro")
    [[ $plan == *greetd*sway*'sudo ./greeter/install.sh'* ]]
    [[ $(./install.sh --dry-run "$distro") != *greeter/install.sh* ]]
    echo "$distro greeter OK"
done
