#!/bin/bash
# Arrêt propre des VPN (Tailscale, GlobalProtect). Best-effort : ne bloque jamais l'arrêt.
timeout 10 tailscale down 2>&1 || true
timeout 10 globalprotect disconnect 2>&1 || true
exit 0
