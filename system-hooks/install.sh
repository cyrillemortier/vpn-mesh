#!/bin/bash
# À lancer avec sudo : installe les scripts et l'unité systemd.
set -euo pipefail
cd "$(dirname "$0")"
install -m 0755 vpn-stop.sh sys-update-reboot sys-update-halt /usr/local/sbin/
install -m 0644 vpn-stop.service /etc/systemd/system/
# sudoers : validé avant installation pour ne pas casser sudo
visudo -cf sudoers-sys-update
install -m 0440 sudoers-sys-update /etc/sudoers.d/sys-update
systemctl daemon-reload
systemctl enable --now vpn-stop.service
echo "OK. Commandes : sudo sys-update-reboot | sudo sys-update-halt"
