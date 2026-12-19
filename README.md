# VoxelAsm

Un système d'exploitation original dont le cœur est un **monde de blocs**. On allume l'ordinateur et on apparaît
dans son monde, en survie : on y construit sa base, on range ses documents dans des coffres, on allume des machines
pour lancer des programmes, on éteint en allant se coucher. **Le jeu est l'OS** : c'est lui qui démarre sur la
machine nue et lui qui lance les programmes. Un OS vivant, en 3D, qu'on utilise en y jouant.

Feuille de route : [docs/PLAN.md](docs/PLAN.md). Le système est écrit en **Rust** (assembleur là où c'est
obligatoire), sans aucune bibliothèque extérieure, et démarre par l'UEFI sur tout PC x86-64.

## Où en est le système

| Phase | | État |
|---|---|---|
| A | Fondations Rust : chargeur UEFI, noyau en haut de la mémoire, écran d'erreur | ✅ |
| B | Noyau : mémoire, interruptions, tous les cœurs, ordonnanceur, ACPI, extinction | ✅ |
| C | Pilotes : PCI Express, clavier et souris (PS/2, USB), disques (SATA, NVMe, USB), FAT32 | ✅ |
| D | Processus et programmes : mode utilisateur, fils, signaux, canaux, droits ; bibliothèques Rust et C | ✅ |
| E | Moteur du monde en Rust : génération, lumière, rendu logiciel sur tous les cœurs, joueur | ✅ |
| F | Magasin du monde : transactions, sommes de contrôle, instantanés, enregistrement continu | ✅ |
| G | Survie : sac, recettes, outils, vie et faim, créatures, coffres, couchette, portes, trois modes | ✅ |
| H | Le monde devient le bureau : documents, coffres-dossiers, index, incinérateur, quai USB, écrans | ✅ |
| I | Son et médias : Intel HD Audio et virtio-sound, sons du jeu en 3D, PNG, JPEG, WAV, FLAC, vidéo AVI | ✅ |
| J | Machines : console, pupitre, calculateur, chevalet, visionneuse, phonographe, projecteur ; kit Rust et C | ✅ |
| K | Circuits : câbles, jonctions, bascules, horloges, capteurs, vérins ; compilés en code machine ; machines allumées | ✅ |
| L | Réseau et Internet : Ethernet, TCP/IP, TLS 1.3 ; l'antenne : visites entre mondes, lettres chiffrées, mises à jour signées | ✅ |
| M | Habitants et sécurité : comptes, magasin chiffré (AES-NI), coffres privés, partagés ou publics, droits des programmes, journal | ✅ |
| N | Installation depuis le monde (disque entier ou à côté d'un autre système, entrée UEFI) ; mises à jour A/B avec retour à la version d'avant | ✅ |
| O | Virtualisation : hyperviseur AMD-V et Intel VT-x ; le caisson, une machine du monde où tourne Linux, ses fichiers échangés par un coffre, le web (HTTP et HTTPS) par un pont réseau, Alpine Linux et ses paquets, gardés sur un disque rangé dans le monde, et son écran graphique (pas encore Windows) | 🟨 |
| P | Compatibilité et autonomie : programmes Linux lancés sans machine virtuelle (statiques, ou liés à musl comme le busybox d'Alpine et sa coquille, dans un vrai terminal du monde : `vi`, `top`, Ctrl-C, Ctrl-Z) ; le système se compilera lui-même | 🟨 |
| Q | Matériel étendu | ⬜ |

![Phase O : le caisson, Linux sur l'écran d'une machine du monde](docs/images/phase-o.png)

![Phase N : VoxelAsm installé depuis le monde, à côté d'un autre système](docs/images/phase-n.png)

![Phase L : un ami en visite dans le monde, l'antenne et ses lettres](docs/images/phase-l.png)

![Phase K : un banc de circuits (lampes, jonction, horloge, vérin, porte, sceau, compteur, console)](docs/images/phase-k.png)

![Phase J : les machines, chacune sur son coffre](docs/images/phase-j.png)

![Phase I : une toile (image JPEG d'une clé USB) ouverte dans le monde](docs/images/phase-i.png)

![Phase H : un programme sur un écran du monde, coffres-dossiers, et le guide de l'index](docs/images/phase-h.png)

![Phase G : le sac et les recettes, en survie](docs/images/phase-g.png)

## Version 1 : le jeu en assembleur

Avant le système, VoxelAsm a été un jeu complet écrit entièrement en **assembleur x86-64**, qui démarre seul, sans
système d'exploitation (application UEFI d'environ 80 Ko, rendu logiciel sur tous les cœurs). Il vit dans
[`v1/`](v1/) et se construit toujours (`make deps && make v1-run`) ; il sert de référence pour les pilotes et le
rendu repris en Rust.

![Écran titre](docs/images/titre.jpg)

| | |
|---|---|
| ![Plage et océan](docs/images/plage.jpg) | ![Forêt, en mode système, clavier et souris USB](docs/images/foret.jpg) |

### Le jeu

- Monde infini à l'horizontale (64 blocs de haut), tiré d'une graine au hasard : îles et continents,
  collines, montagnes enneigées, déserts, forêts, plages, grottes et minerais.
- À pied (saut, nage) ou en vol ; casser et poser des blocs (barre de 9 blocs, torches comprises).
- Jour et nuit (une journée dure 20 minutes), brouillard, eau transparente, lumière du ciel qui n'entre pas
  sous les arbres ni dans les grottes, torches, coins ombrés.
- Écran titre, pause, réglages (distance de vue, souris, disposition du clavier), nouveau monde à la demande.
- Sauvegarde de la partie et des blocs changés sur la clé, et automatiquement toutes les 2 minutes.
- Textures et interface dessinées par le jeu lui-même au démarrage : aucun fichier d'image, aucun asset repris
  d'un autre jeu.

### Sous le capot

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

### Ses phases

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
Détails : [docs/historique/PLAN-v1-assembleur.md](docs/historique/PLAN-v1-assembleur.md). Les phases 16 à 19
sont remplacées par le plan du système.

## Essayer

On développe sur un Mac, avec les outils de Xcode ; le système, lui, tourne sur PC x86-64 et Mac Intel.

```
make rust-deps                # installe Rust dans tools/rust (une seule fois, rien dans le système)
make                          # construit le chargeur UEFI, le noyau, le monde et les programmes (build/esp/)
make image                    # crée build/voxelasm.img, à écrire sur une clé USB
make qemu-deps && make qemu   # démarre l'image dans QEMU avec le firmware OVMF (QEMU compilé dans tools/)
make monde-test               # logique du moteur du monde, vérifiée sur le Mac
make qemu-test                # test automatique : démarrage (q35, pc, 6 Gio), programmes, monde, écrans d'erreur
make deps && make v1-run      # la version 1 (assembleur) dans son banc d'essai macOS
```

- Démarrer sur une vraie machine (clé USB, Mac Intel, commandes) : [docs/DEMARRAGE.md](docs/DEMARRAGE.md)
- Installer sur un disque, seul ou en double démarrage : [docs/INSTALLATION.md](docs/INSTALLATION.md)

**Matériel** : tout PC x86-64 avec un firmware UEFI (Mac Intel compris, Secure Boot désactivé). Pas de BIOS
ancien, pas de Mac Apple Silicon.

## Organisation

| Dossier | Contenu |
|---|---|
| `demarrage/` | le contrat entre le chargeur et le noyau |
| `chargeur/` | chargeur UEFI (`BOOTX64.EFI`) : lit le noyau, prépare la mémoire, quitte le firmware |
| `noyau/` | le noyau (`NOYAU.ELF`) : mémoire, cœurs, ordonnanceur, pilotes, FAT32, processus |
| `services/` | le contrat entre le noyau et le moteur du monde (services du noyau, écran, entrées) |
| `monde/` | le moteur du monde (`MONDE.ELF`) : génération, lumière, maillage, rendu logiciel, joueur, interface |
| `appels/` | le contrat entre le noyau et les programmes (numéros des appels système, erreurs, signaux) |
| `caisson/` | l'`init` du Linux qui tourne dans le caisson (machine virtuelle du monde), et un programme Linux d'essai lancé par le système lui-même |
| `programmes/` | bibliothèque Rust (`voxel`), bibliothèque C (`libc`), programmes des machines et d'essai (écrire le vôtre : [`docs/KIT.md`](docs/KIT.md)) |
| `v1/` | la version 1 en assembleur : le jeu, son mode système, son banc d'essai macOS, ses tests |
| `tools/` | scripts : Rust, QEMU et NASM installés dans le projet, test QEMU |
| `docs/` | feuille de route, démarrage, installation, captures |

Le projet est autonome : tout vit dans son dossier, rien n'est installé dans le système. Règles du projet :
[CLAUDE.md](CLAUDE.md).

## Licence

MIT — voir [LICENSE](LICENSE). Les outils installés dans `tools/` (Rust, NASM, QEMU, OVMF, glib, pixman…)
gardent leurs propres licences, comme le noyau Linux de Debian que `make linux-deps` télécharge pour le
caisson et les modules de sa carte réseau (GPL-2.0), et Alpine Linux (licences de ses paquets) : ils ne sont pas
dans ce dépôt.
