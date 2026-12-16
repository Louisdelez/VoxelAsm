# VoxelAsm

Jeu voxel original (monde en cubes, minage, construction), écrit en assembleur x86-64,
qui **démarre seul sans système d'exploitation** : c'est une application UEFI (`BOOTX64.EFI`)
qu'on lance depuis une clé USB ou un SSD. Le jeu est son propre « OS ».

**Nouvelle direction (plan v2, `docs/PLAN.md`)** : un vrai système d'exploitation dont le bureau est le monde de
blocs, écrit surtout en Rust (assembleur là où c'est obligatoire). Le passage à Rust se fait en phase A, qui
réécrira aussi ce fichier ; d'ici là, les règles ci-dessous (assembleur, NASM) restent celles du code actuel.

## Isolation du projet (règle absolue)

- Ce projet est **totalement indépendant**. Il n'a aucun lien avec les autres dossiers du disque Dev
  (EpicubeCraft, EpicubeHub, EpicubeSons, atelier-epicube, etc.) ni avec aucun autre projet de cette machine.
- Ne jamais lire, copier, référencer ou importer quoi que ce soit en dehors de ce dossier.
- Tout fichier de travail, même temporaire (captures, essais, cartes de symboles), s'écrit sur le disque Dev,
  dans `build/` (par exemple `build/essais/`), jamais dans `/tmp` ni ailleurs sur le disque du Mac.
- Tout ce dont le projet a besoin (sources, ressources, scripts, outils, sorties de build) vit dans ce dossier.
- Outils autorisés : ceux déjà fournis par macOS/Xcode (`clang`, `ld`, `make`, `hdiutil`, `python3`…)
  et ceux que `tools/fetch-deps.sh` (NASM) et `tools/fetch-qemu.sh` (émulateur QEMU + firmware OVMF)
  téléchargent et construisent **dans** `tools/`. Le Python utilisé est celui de macOS (`/usr/bin/python3`),
  jamais celui de `/usr/local` ; `fetch-qemu.sh` refuse un QEMU qui dépendrait de bibliothèques hors de macOS.
- Aucun gestionnaire de paquets global (pas de `brew install`, `pip install`, `npm -g`…), rien d'installé
  dans le système, aucune variable d'environnement globale.

## Jeu original

On fait un jeu du genre voxel, pas une copie : nom, textures, sons, blocs et interface sont créés pour ce projet.
Aucun asset ni nom repris d'un jeu existant.

## Cible technique

- Matériel : tout PC x86-64 avec firmware UEFI (Mac Intel inclus). Pas de BIOS ancien, pas d'Apple Silicon.
- Assembleur : **NASM** (`tools/nasm/bin/nasm`), syntaxe NASM, fichiers `.asm`.
- Binaire : `BOOTX64.EFI`, image PE32+ construite à la main par NASM en sortie brute (`-f bin`),
  en-têtes PE écrits dans `src/uefi/image.asm`. Pas d'éditeur de liens. Les modules sont listés dans
  `src/modules.inc`, inclus deux fois (code puis données) ; un nouveau module s'ajoute là.
- Le code doit être **indépendant de la position** : adressage relatif à RIP (`default rel`),
  pas d'adresse absolue en dur dans les données (le firmware peut charger l'image n'importe où).
  Piège : `[etiquette + rsi*8]` ne peut pas être relatif à RIP et NASM l'encode en absolu sans prévenir ;
  écrire `lea rax, [etiquette]` puis `[rax + rsi*8]`. `tools/check-pic.py` le vérifie à chaque `make`.
- Convention d'appel : **Microsoft x64** (celle de l'UEFI), partout dans le jeu :
  arguments rcx, rdx, r8, r9 puis pile ; 32 octets d'« espace fantôme » réservés par l'appelant ;
  pile alignée sur 16 octets avant `call` ; rbx, rbp, rdi, rsi, r12–r15, xmm6–xmm15 préservés.
- Plusieurs cœurs : tout état modifiable du dessin, du maillage et de la génération vit dans le contexte du cœur
  (`struc CTX`, `src/game/context.asm`), adressé par **rbp** (`[rbp + C_…]`) ; une variable globale n'y est
  écrite que par le cœur principal, hors des travaux parallèles (`parallel_run`), ou avec `lock`/un verrou.
- Pas de GPU : le rendu est **logiciel** (le processeur calcule chaque pixel) puis copié dans le framebuffer
  fourni par l'UEFI (Graphics Output Protocol).
- Services UEFI utilisés : GOP (écran), Simple Text Input (clavier), Simple File System (sauvegardes),
  AllocatePages (mémoire), Stall (temps), ResetSystem (éteindre), MP Services (plusieurs cœurs).
- Mode système (`src/kernel/`, demandé par le fichier `\VOXELASM\SYSTEME`) : après `ExitBootServices`, plus
  aucun service de démarrage ; restent les services d'exécution (ResetSystem, Get/SetVariable). Toute la mémoire
  est réservée avant ; une fonction de plateforme qui appelle le firmware doit tester `system_mode`.
  Les chaînes UTF-16 passées au firmware doivent être à une adresse paire (`align 2`) : l'EDK2 le vérifie et
  s'arrête net sinon.

## Banc d'essai macOS

Pour développer sans redémarrer la machine, `host/` contient un petit programme macOS qui **imite l'UEFI** :
il charge `build/BOOTX64.EFI` en mémoire, lui fournit de fausses tables UEFI (écran dans une fenêtre,
clavier, fichiers dans `build/esp/`) et saute à son point d'entrée. C'est le même binaire que sur la clé.
Le banc d'essai ne remplace pas un test sur vraie machine à chaque étape importante.

## Émulation avec un vrai firmware UEFI

`make qemu-test` démarre `build/voxelasm.img` (l'image de la clé USB) dans QEMU avec OVMF, le firmware UEFI
de référence (EDK2), sans fenêtre : captures d'écran et texte de la console dans `build/qemu/`.
C'est le test à faire avant chaque commit qui touche au démarrage. `make qemu` fait la même chose dans une fenêtre.
Le processeur est virtualisé par macOS (`-accel hvf`, vitesse réelle) quand le Mac le permet ; `ACCEL=tcg` force
l'émulation (environ dix fois plus lente pour le rendu, utile pour vérifier qu'il ne dépend pas de la machine).
La machine virtuelle a 4 cœurs (`SMP=1` pour un seul). Le banc d'essai imite les services MP avec des fils
d'exécution (autant que de processeurs logiques, 8 au plus ; `UEFI_HOST_CORES=n` pour en imposer n).
Sur le banc d'essai macOS, l'affichage de la fenêtre coûte cher : ses images/s sous-estiment le jeu.

## Arborescence

- `src/uefi/` — en-tête PE, point d'entrée `efi_main`, services UEFI (console, horloge, clavier, vidéo, mémoire)
- `src/kernel/` — mode système : quitter le firmware, GDT/IDT/pages, écran d'erreur, cœurs (ACPI, APIC), PS/2, série,
  PCI, USB (xHCI, concentrateurs, claviers, souris et clés), disques (SATA AHCI, NVMe), partitions et FAT32
- `src/game/` — cœur du jeu (monde, rendu logiciel, physique), sans dépendance à la plateforme
- `src/inc/` — constantes et structures UEFI, macros communes (`.inc`)
- `host/` — banc d'essai macOS (imitation de l'UEFI)
- `assets/` — ressources originales du jeu
- `docs/` — feuille de route et notes de conception
- `tools/` — scripts du projet ; `tools/nasm/` et `tools/qemu/` construits par les scripts (ignorés par git)
- `build/` — sorties : `BOOTX64.EFI`, `esp/` (arborescence de la partition EFI), image disque (ignoré par git)

## Commandes

- `make deps` — télécharge et compile NASM dans `tools/nasm/` (une seule fois)
- `make` — construit `build/BOOTX64.EFI`
- `make run` — lance le jeu dans le banc d'essai macOS
- `make profile` — profil du jeu sur le banc d'essai, par fonction (`tools/profile-host.py`, outil `sample` de macOS)
- `make image` — crée `build/voxelasm.img`, image disque FAT32 prête à copier sur une clé USB
- `make qemu-deps` — compile QEMU + OVMF dans `tools/qemu/` (une seule fois, ~20 min)
- `make qemu-test` — test automatique dans QEMU/OVMF ; `make qemu` — même chose dans une fenêtre
- `make qemu-test-systeme` — test du mode système (le jeu quitte le firmware ; PS/2 puis USB), de l'écran d'erreur
  et des sauvegardes par nos pilotes (SATA, NVMe, clé USB, puis `fsck_msdos`), dans `build/qemu-systeme/`
- `make clean` — supprime `build/`
