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

## Résultats du spike d'optimisation (2026-11-23)

Spike [`spikes/perf-dataplane`](../spikes/perf-dataplane) : mêmes conditions (2 netns + veth, `iperf3 -t 8`), MTU TUN 1280, mêmes machine et méthode. Détail et analyse dans [spike-perf-dataplane.md](spike-perf-dataplane.md). Le spike est un squelette E/S pur (pas le moteur produit complet) ; la référence kernel varie de ±20 % entre runs (3,5 ici contre 2,8 plus haut).

| Variante | 1 flux | 4 flux | Retransmissions TCP (1 / 4 flux) | CPU (1 flux, émetteur / récepteur) |
|---|---:|---:|---|---|
| veth (référence) | 87,9 Gbit/s | 129,9 Gbit/s | 48 / 0 | — |
| wireguard-kernel | 3,53 Gbit/s | 3,53 Gbit/s | 0 / 0 | noyau |
| v0 tokio mono-tâche (miroir du produit) | 1,46 Gbit/s | 1,34 Gbit/s | 366 / 1227 | 115 % / 125 % |
| v1 threads bloquants | 2,40 Gbit/s | 1,98 Gbit/s | 75 / 1023 | 155 % / 149 % |
| v2 + `sendmmsg`/`recvmmsg` | 2,90 Gbit/s | 2,70 Gbit/s | 112 / 1477 | 124 % / 123 % |
| v3 + offload TUN + UDP GSO/GRO | 3,83 Gbit/s | 3,62 Gbit/s | 0 / 1203 | 106 % / 124 % |
| **v4 pipelines multi-threads** | **5,11 Gbit/s** | 4,05 Gbit/s | 0 / 711 | 120 % / 204 % |

Sens A→B ; B→A donne des valeurs voisines (v4 : 3,7-3,9 Gbit/s). À MTU 1420, v4 : 4,25 Gbit/s (1 flux), 4,04 (4 flux).

Conclusion initiale du spike : v4 à 5,1 Gbit/s, soit 1,45× le kernel. **Cette conclusion est invalidée par la contre-vérification ci-dessous.**

### Contre-vérification (3 runs indépendants, même machine, MTU 1280)

| Variante | 1 flux (6 mesures, A→B et B→A) | 4 flux (6 mesures) | CPU émetteur / récepteur | Stabilité |
|---|---|---|---|---|
| wireguard-kernel | 2,54-2,60 Gbit/s | 2,51-2,55 Gbit/s | noyau | stable |
| **v3-offload** | **3,36-3,79 Gbit/s** (médiane ≈ 3,65) | 3,16-3,61 Gbit/s | ~105 % / ~120 % | **stable, 0 retransmission en 1 flux** |
| v4-multicore | **0,64**-3,80 Gbit/s (médiane ≈ 3,6) | **0,49**-3,83 Gbit/s | ~120 % / **~205 %** | **instable** : effondrements ponctuels |

Le 5,11 Gbit/s de v4 ne se reproduit pas. Dans les bons runs, v4 fait jeu égal avec v3, mais il consomme environ **+80 % de CPU** côté récepteur. Il s'effondre aussi ponctuellement, sous 1 Gbit/s dans 2 mesures sur 12. Cause probable : réordonnancement des paquets entre les étages du pipeline, que TCP interprète comme des pertes. Ce point reste à confirmer.

**Conclusion retenue : on porte v3 dans le produit** (2 threads, offload TUN, UDP GSO/GRO, `sendmmsg`/`recvmmsg`). Il atteint **~3,6 Gbit/s, soit ~1,4× le WireGuard kernel** sur cette machine, de façon stable et avec le CPU le plus bas. v4 n'est pas porté tant que l'instabilité n'est pas comprise et corrigée.

Le chiffrement ne coûte que ~16 Gbit/s par cœur : le goulot est dans les appels noyau.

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

| # | Étape | Principe | Gain attendu | Mesuré en spike |
|:---:|---|---|---|:---|
| 1 | **Traitement par lots (`sendmmsg` / `recvmmsg`)** | Lire et écrire N datagrammes UDP par appel système, et vider le TUN par lots avant d'envoyer. Moins d'appels système et moins de passages dans `select!`. | ×1,5-2 | threads + `sendmmsg`/`recvmmsg` : 1,46 → 2,90 Gbit/s (×2,0, 1 flux ; threads seuls ×1,6) |
| 2 | **Offload TSO/GSO/GRO** | Activer `offload(true)` dans tun-rs (Linux, `IFF_VNET_HDR`). Le noyau délivre de gros segments TCP jusqu'à 64 Ko, que l'on découpe et chiffre en série. Côté UDP, on utilise `UDP_SEGMENT` et GRO. On fait un aller-retour noyau pour 64 Ko au lieu d'un par paquet de 1,2 Ko. | ×2-4 | 2,90 → 3,83 Gbit/s (×1,3 ; ×2,6 vs baseline), 0 retransmission en 1 flux, niveau du WireGuard kernel |
| 3 | **Plusieurs cœurs** | Séparer en pipeline : réception TUN, chiffrement par pair ou par lot sur des workers, puis envoi UDP. Avec tun-rs en multi-queue, une file par cœur. L'état de contrôle reste mono-tâche, seul le chemin de données est parallélisé. | ×N cœurs | pipelines par direction : 5,11 Gbit/s sur un run, **non reproduit** (contre-vérification : ≈ v3, CPU +80 %, effondrements ponctuels). Gain réel non démontré : **à reprendre après le portage de v3** ; chiffrement parallèle d'un même pair non exploré (boringtun 0.7 : `Session` privé, nécessite un fork ; inutile tant que le chiffrement ne pèse que ~25 % d'un cœur) |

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
