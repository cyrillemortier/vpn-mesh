# Banc de débit : rust-mesh vs WireGuard kernel

**Date :** 23 novembre 2026
**Script :** [`scripts/bench-throughput.sh`](../scripts/bench-throughput.sh). Il se lance sans root : `unshare -rn bash scripts/bench-throughput.sh`.
**Machine :** Intel Core i7-1265U (12 threads), Fedora, kernel 7.2.

## Méthode

On place deux namespaces réseau reliés par une paire veth sur la même machine. On mesure le TCP avec `iperf3` sur 10 s, en 1 flux (`P=1`) puis en 4 flux parallèles (`P=4`). Le MTU des tunnels est de 1280.

| Configuration | Description |
|---|---|
| **veth** | Lien brut, sans tunnel ni chiffrement. Sert de plafond de référence. |
| **rust-mesh** | Notre démon : WireGuard userspace boringtun, tâche tokio unique, un paquet à la fois. |
| **wireguard-kernel** | Module WireGuard du noyau Linux, configuré avec `wg`. |

## Résultats

| Configuration | 1 flux | 4 flux | Retransmissions TCP | CPU |
|---|---:|---:|---:|---|
| veth (référence) | 27,0 Gbit/s | 83,4 Gbit/s | 0-1 | — |
| **rust-mesh** | **0,62 Gbit/s** | **0,74 Gbit/s** | 341-541 | **100 % d'un cœur** (saturé) |
| wireguard-kernel | 2,81 Gbit/s | 2,87 Gbit/s | 0 | réparti par le noyau |

**Écart : rust-mesh atteint ~25 % du débit du WireGuard kernel (environ 4× plus lent).**

## Analyse

1. **Le démon est limité par le CPU, pas par le réseau.** Il plafonne à 100 % d'un cœur, et passer de 1 à 4 flux ne change presque rien (+20 %). Le moteur est mono-tâche par conception : tout l'état vit dans une seule tâche tokio, sans verrou.
2. **Le coût est un coût par paquet, pas un coût cryptographique.** Pour chaque paquet de ~1,2 Ko, il y a :
   - 1 appel système de lecture TUN, 1 appel `sendto` UDP, 1 `recvfrom` et 1 écriture TUN de l'autre côté ;
   - au moins 2 copies de données entre noyau et espace utilisateur ;
   - un passage dans la boucle `select!` de tokio.

   À 0,7 Gbit/s, cela fait environ 70 000 paquets/s par sens. ChaCha20-Poly1305 seul est bien plus rapide que cela sur ce CPU.
3. **Les retransmissions indiquent des pertes de paquets.** Quand le démon sature, les files du TUN et du socket UDP débordent. Le TCP retransmet alors et réduit sa fenêtre, ce qui dégrade encore le débit.
4. **Ce qui permet au kernel d'aller plus vite :** il n'y a ni copie ni appel système par paquet. Le chiffrement est parallélisé sur plusieurs cœurs, et les paquets sont regroupés par lots (GSO/GRO).

## Impact selon l'usage

| Usage | Débit du lien | Suffisant aujourd'hui ? |
|---|---|:---:|
| Téléphone en 4G/5G → homelab | 50-300 Mbit/s | ✅ |
| Laptop à l'extérieur → homelab (limité par l'upload fibre) | ~0,5-1 Gbit/s | ⚠️ limite |
| Machine ↔ machine sur le LAN 1 Gbit/s | 1 Gbit/s | ❌ ~70 % du lien |
| LAN 2,5 / 10 Gbit/s (NAS, sauvegardes) | 2,5-10 Gbit/s | ❌ |

## TODO : optimisation du data plane userspace

Ce travail fait partie de la roadmap. **Ce n'est pas un « nice to have ».** On applique les étapes dans l'ordre, en relançant le banc après chacune.

| # | Étape | Principe | Gain attendu |
|:---:|---|---|---|
| 1 | **Traitement par lots (`sendmmsg` / `recvmmsg`)** | Lire et écrire N datagrammes UDP par appel système, et vider le TUN par lots avant d'envoyer. Moins d'appels système et moins de passages dans `select!`. | ×1,5-2 |
| 2 | **Offload TSO/GSO/GRO** | Activer `offload(true)` dans tun-rs (Linux, `IFF_VNET_HDR`). Le noyau délivre de gros segments TCP jusqu'à 64 Ko, que l'on découpe et chiffre en série. Côté UDP, on utilise `UDP_SEGMENT` et GRO. On fait un aller-retour noyau pour 64 Ko au lieu d'un par paquet de 1,2 Ko. | ×2-4 |
| 3 | **Plusieurs cœurs** | Séparer en pipeline : réception TUN, chiffrement par pair ou par lot sur des workers, puis envoi UDP. Avec tun-rs en multi-queue, une file par cœur. L'état de contrôle reste mono-tâche, seul le chemin de données est parallélisé. | ×N cœurs |

**Objectifs à atteindre :**
- **≥ 1 Gbit/s** après l'étape 1. Saturer un LAN gigabit.
- **≥ 2,5 Gbit/s** après l'étape 2. Être au niveau du WireGuard kernel sur cette machine.
- **≥ 5 Gbit/s** après l'étape 3. Ordre de grandeur de wireguard-go optimisé (Tailscale).

**Critère de validation :** `scripts/bench-throughput.sh` montre le gain, le CPU par Gbit/s baisse, et les retransmissions sont proches de 0. Les tests e2e existants doivent toujours passer.

**Références :** tun-rs annonce 35 Gbit/s en async avec offload sur son banc. Tailscale a documenté la même démarche pour wireguard-go en 2022-2023 : batching, puis TSO/GRO.

## Alternative non retenue pour l'instant

Le **backend WireGuard kernel sous Linux** (ADR 1) donnerait 2,8 Gbit/s immédiatement, mais :
- c'est le noyau qui posséderait le port UDP. Nos messages de contrôle ne pourraient plus partager le socket WireGuard, ce qui casse le partage du trou NAT ;
- le backend ne servirait que sous Linux.

Il reste une option si l'optimisation userspace ne suffit pas.
