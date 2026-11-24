#!/usr/bin/env bash
# Réveille le Z640 (Wake-on-LAN) depuis un job du runner gmktec (VLAN 60). Procédure : wiki z640.
# Le paquet magique est un broadcast : il ne sort pas du réseau bridge d'un conteneur de job, d'où un
# conteneur en --network host sur le démon Docker de gmktec (socket monté dans les jobs).
# Sans effet si le Z640 est déjà allumé.
set -euo pipefail
MAC=${Z640_MAC:-5065f35190ee}
BCAST=${Z640_BCAST:-192.168.60.255}
docker run --rm --network host python:3.13-alpine python -c "
import socket
p=b'\xff'*6+bytes.fromhex('$MAC')*16
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.setsockopt(socket.SOL_SOCKET,socket.SO_BROADCAST,1)
for _ in range(3): s.sendto(p,('$BCAST',9))
print('paquet magique envoyé à $MAC via $BCAST')
"
