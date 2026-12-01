# Règles du dépôt `vpn-mesh` (`rust-mesh`, anciennement `homelab-vpn`)

Ce fichier s'applique aux deux outils (Antigravity lit `AGENTS.md`, Claude Code lit `CLAUDE.md` qui pointe vers ce fichier).

## Vérifications obligatoires avant push

Avant de pousser du code Rust, toujours exécuter les vérifications brutes (sans filtrage susceptible de masquer des avertissements ou erreurs) :

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

*(Si RTK est actif sous Claude Code, préfixer par `rtk proxy`.)*

## Documentation à maintenir à chaque changement fonctionnel

- `CHANGELOG.md`
- `SUIVI-AVANCEMENT.md`
- `rust-mesh/docs/CONTRACTS.md`
- `rust-mesh/PROGRESS.md`
