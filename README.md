# VoxelAsm

Jeu voxel original écrit en assembleur x86-64 qui **démarre seul, sans système d'exploitation**.
C'est une application UEFI : on la met sur une clé USB ou un SSD, on allume le PC, et le jeu démarre.
Le rendu est entièrement logiciel (calculé par le processeur).

```
make deps    # compile NASM dans tools/ (une seule fois)
make run     # lance le jeu dans le banc d'essai macOS (imitation de l'UEFI)
make image   # crée build/voxelasm.img, à copier sur une clé USB
```

Projet autonome : tout vit dans ce dossier, rien n'est installé dans le système.
Feuille de route : [docs/PLAN.md](docs/PLAN.md). Règles du projet : `CLAUDE.md`.

## Licence

MIT — voir [LICENSE](LICENSE). NASM, compilé dans `tools/`, garde sa propre licence.
