# VoxelAsm

Jeu voxel original écrit en assembleur x86-64 qui **démarre seul, sans système d'exploitation**.
C'est une application UEFI : on la met sur une clé USB ou un SSD, on allume le PC, et le jeu démarre.
Le rendu est entièrement logiciel (calculé par le processeur).
Il devient peu à peu le système de la machine : en mode système, il quitte le firmware et pilote lui-même
le processeur, ses cœurs, l'USB, le clavier et la souris (feuille de route, phases 13 à 19).

```
make deps    # compile NASM dans tools/ (une seule fois)
make run     # lance le jeu dans le banc d'essai macOS (imitation de l'UEFI)
make image   # crée build/voxelasm.img, à copier sur une clé USB
make qemu-deps && make qemu   # (optionnel) démarre le jeu dans QEMU avec un vrai firmware UEFI
```

Projet autonome : tout vit dans ce dossier, rien n'est installé dans le système.
Démarrer sur une vraie machine : [docs/DEMARRAGE.md](docs/DEMARRAGE.md) (clé USB, commandes) ;
installer sur un disque, seul ou en double démarrage : [docs/INSTALLATION.md](docs/INSTALLATION.md).
Feuille de route : [docs/PLAN.md](docs/PLAN.md). Règles du projet : `CLAUDE.md`.

## Licence

MIT — voir [LICENSE](LICENSE). Les outils compilés dans `tools/` (NASM, QEMU, OVMF, glib, pixman…) gardent leurs propres licences.
