# VoxelAsm

Jeu voxel original — un monde de blocs à explorer, creuser et construire — écrit entièrement en
**assembleur x86-64**, qui **démarre seul, sans système d'exploitation**. C'est une application UEFI
(`BOOTX64.EFI`, environ 80 Ko) : on la met sur une clé USB ou un disque, on allume le PC, et le jeu démarre.
Pas de carte graphique : chaque pixel est calculé par le processeur, sur tous ses cœurs.

VoxelAsm devient peu à peu le **système de la machine** : en mode système, il quitte le firmware et pilote
lui-même le processeur, ses cœurs, l'USB, le clavier et la souris.

![Écran titre](docs/images/titre.jpg)

| | |
|---|---|
| ![Plage et océan](docs/images/plage.jpg) | ![Forêt, en mode système, clavier et souris USB](docs/images/foret.jpg) |

## Le jeu

- Monde infini à l'horizontale (64 blocs de haut), tiré d'une graine au hasard : îles et continents,
  collines, montagnes enneigées, déserts, forêts, plages, grottes et minerais.
- À pied (saut, nage) ou en vol ; casser et poser des blocs (barre de 9 blocs, torches comprises).
- Jour et nuit (une journée dure 20 minutes), brouillard, eau transparente, lumière du ciel qui n'entre pas
  sous les arbres ni dans les grottes, torches, coins ombrés.
- Écran titre, pause, réglages (distance de vue, souris, disposition du clavier), nouveau monde à la demande.
- Sauvegarde de la partie et des blocs changés sur la clé, et automatiquement toutes les 2 minutes.
- Textures et interface dessinées par le jeu lui-même au démarrage : aucun fichier d'image, aucun asset repris
  d'un autre jeu.

## Sous le capot

- Image PE32+ écrite à la main avec NASM (`-f bin`), sans éditeur de liens ; code indépendant de la position.
- Rendu logiciel : maillage par tronçons de 16 blocs de côté, faces cachées retirées, tramage des triangles avec
  profondeur, réparti sur tous les cœurs (jusqu'à 16).
- **Mode firmware** (par défaut) : le jeu s'appuie sur les services UEFI (écran, clavier, souris, fichiers,
  cœurs).
- **Mode système** (à l'essai, fichier `VOXELASM/SYSTEME` sur la clé) : `ExitBootServices`, puis ses propres
  GDT, IDT, TSS et tables de pages (écran en *write-combining*), démarrage des cœurs par INIT-SIPI-SIPI (ACPI,
  APIC), écran d'erreur détaillé au lieu de figer, clavier et souris PS/2, PCI, **pilote USB xHCI**
  (concentrateurs, claviers et souris, branchement à chaud), **disques SATA, NVMe et clés USB**, partitions GPT/MBR
  et **FAT32 en lecture et écriture** pour les sauvegardes, console sur le port série.

![Écran d'erreur du mode système](docs/images/ecran-erreur.jpg)

## Où en est le projet

| Phases | | État |
|---|---|---|
| 0 – 12 | Le jeu complet, sur les services du firmware UEFI | ✅ |
| 13 | Prise de la machine : noyau, cœurs, écran d'erreur, PS/2 | ✅ |
| 14 | USB : contrôleur xHCI, concentrateurs, claviers et souris ; disposition du clavier | ✅ |
| 15 | Disques (SATA, NVMe, clés USB) et fichiers FAT32 : sauvegarde en mode système | ✅ |
| 16 | Installateur ; le mode système devient celui par défaut | ⬜ |
| 17 | Son (Intel HD Audio), sons originaux calculés par le jeu | ⬜ |
| 18 | Performances (AVX2, résolution au choix) | ⬜ |
| 19 | Réseau et multijoueur en réseau local (option) | ⬜ |

Tout est vérifié dans QEMU avec un vrai firmware UEFI (OVMF) ; les essais sur vraies machines suivent.
Détails de cette première version : [docs/historique/PLAN-v1-assembleur.md](docs/historique/PLAN-v1-assembleur.md).

**Nouvelle direction** : un système d'exploitation dont le bureau est le monde de blocs, en survie (documents
dans des coffres, applications en machines). Feuille de route : [docs/PLAN.md](docs/PLAN.md).

## Essayer

On développe sur un Mac, avec les outils de Xcode ; le jeu, lui, tourne sur PC x86-64 et Mac Intel.

```
make deps                     # compile NASM dans tools/ (une seule fois)
make                          # construit build/BOOTX64.EFI
make run                      # lance le jeu dans le banc d'essai macOS (imitation de l'UEFI)
make image                    # crée build/voxelasm.img, à écrire sur une clé USB
make qemu-deps && make qemu   # démarre l'image dans QEMU avec le firmware OVMF (QEMU compilé dans tools/)
make qemu-test                # test automatique (mode firmware) : jeu, sauvegarde, redémarrage, extinction
make qemu-test-systeme        # test du mode système : PS/2, USB, écran d'erreur, sauvegardes SATA/NVMe/USB
```

- Démarrer sur une vraie machine (clé USB, Mac Intel, commandes) : [docs/DEMARRAGE.md](docs/DEMARRAGE.md)
- Installer sur un disque, seul ou en double démarrage : [docs/INSTALLATION.md](docs/INSTALLATION.md)

**Matériel** : tout PC x86-64 avec un firmware UEFI (Mac Intel compris, Secure Boot désactivé). Pas de BIOS
ancien, pas de Mac Apple Silicon.

## Organisation

| Dossier | Contenu |
|---|---|
| `src/uefi/` | en-tête PE, point d'entrée, services UEFI (console, temps, clavier, souris, écran, fichiers, cœurs) |
| `src/game/` | le jeu : monde, génération, maillage, rendu logiciel, lumière, joueur, menus, sauvegarde |
| `src/kernel/` | mode système : prise de la machine, processeur, cœurs, PS/2, série, PCI, USB, clavier, disques, FAT32 |
| `src/inc/` | constantes UEFI et du jeu |
| `host/` | banc d'essai macOS : charge le même `BOOTX64.EFI` et imite l'UEFI dans une fenêtre |
| `tools/` | scripts : NASM et QEMU compilés dans le projet, tests QEMU, contrôle du code indépendant de la position |
| `docs/` | feuille de route, démarrage, installation, captures |

Le projet est autonome : tout vit dans son dossier, rien n'est installé dans le système. Règles du projet :
[CLAUDE.md](CLAUDE.md).

## Licence

MIT — voir [LICENSE](LICENSE). Les outils compilés dans `tools/` (NASM, QEMU, OVMF, glib, pixman…) gardent
leurs propres licences.
