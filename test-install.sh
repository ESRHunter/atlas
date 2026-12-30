#!/usr/bin/env bash
# No network, root access or package manager required.
set -euo pipefail
cd "$(dirname "$0")"
check_plan() {
    local plan
    plan=$(./install.sh --dry-run "$1")
    [[ $plan == *"sudo $2 "* && $plan == *"$3"* && $plan == *"$4"* ]]
    for package in foot fuzzel swaylock pipewire wireplumber; do
        [[ $plan == *"$package"* ]]
    done
    [[ $plan == *'build --release --locked'*'--session --check'*'sudo ./install-session.sh'* ]]
    echo "$1 OK"
}
check_plan arch pacman pipewire-pulse seatd
check_plan debian apt-get firefox-esr libseat-dev
check_plan ubuntu apt-get ' firefox ' pipewire-alsa
check_plan fedora dnf pipewire-pulseaudio libseat-devel
check_plan gentoo emerge sound-server firefox-bin
if ./install.sh --dry-run unknown 2>/dev/null; then exit 1; fi
if ./install.sh --skip-deps ubuntu 2>/dev/null; then exit 1; fi
