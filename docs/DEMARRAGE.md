# Démarrer VoxelAsm sur une vraie machine

Le jeu est un fichier `BOOTX64.EFI`. Le firmware UEFI d'un PC le lance automatiquement s'il le trouve
à l'emplacement `EFI/BOOT/BOOTX64.EFI` d'une partition FAT32.

## Essayer d'abord en émulation

`make qemu-deps` (une fois), puis `make qemu` : la même image que la clé USB démarre dans QEMU avec
OVMF, un vrai firmware UEFI. `make qemu-test` le fait sans fenêtre et range les captures dans `build/qemu/`.

## Préparer une clé USB (méthode simple, sans effacer autre chose que la clé)

1. `make` — construit `build/esp/EFI/BOOT/BOOTX64.EFI`.
2. Dans **Utilitaire de disque**, sélectionner la **clé USB** (vérifier deux fois que c'est bien elle),
   « Effacer » avec le format **MS-DOS (FAT)** et le schéma **Enregistrement de démarrage principal (MBR)**.
3. Copier le dossier `build/esp/EFI` à la racine de la clé, puis éjecter la clé.

`make image` produit aussi `build/voxelasm.img` (64 Mo, MBR + FAT32), une image brute à écrire telle quelle
sur une clé avec un outil d'écriture d'images.

## Démarrer

- **PC** : brancher la clé, allumer, ouvrir le menu de démarrage (souvent F12, F11, F8 ou Échap selon
  le fabricant) et choisir la clé. Si le PC refuse, désactiver **Secure Boot** dans les réglages UEFI
  (le jeu n'est pas signé).
- **Mac Intel avec puce T2** (MacBook Pro 2018–2020…) : une fois pour toutes, démarrer en mode
  récupération (Cmd+R), ouvrir **Utilitaires › Utilitaire Sécurité au démarrage**, choisir
  **Aucune sécurité** et **Autoriser le démarrage à partir de supports externes**.
  Ensuite : brancher la clé, allumer en maintenant **Option (⌥)**, choisir « EFI Boot ».
- **Mac Apple Silicon** : non compatible (pas de firmware UEFI x86-64).

## Ce que fait la version actuelle (phase 1)

Message texte, résolution de l'écran, puis une animation plein écran.
**Échap** rend la main au firmware (retour au menu de démarrage ou démarrage normal).
