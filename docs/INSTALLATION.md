# Installer VoxelAsm sur un disque (SSD, disque dur)

> Ce guide décrit la **version 1** (le jeu en assembleur, `make v1` ; `build/` s'entend `v1/build/`). Le système
> en Rust aura son installateur, dans le monde, en phase N ; d'ici là, il se copie de la même façon, avec le dossier
> `VOXELASM` (le noyau) en plus du dossier `EFI`.

La clé USB (voir [DEMARRAGE.md](DEMARRAGE.md)) suffit pour jouer. Ce guide sert à mettre le jeu sur un disque
interne ou externe, pour qu'il démarre sans clé : **à côté d'un système existant** (double démarrage) ou **seul**
sur un disque qui lui est réservé.

Rappel : le jeu est un seul fichier, `BOOTX64.EFI` (`make` le construit dans `build/esp/EFI/BOOT/`). Le firmware
UEFI démarre les fichiers `.EFI` rangés sur la **partition système EFI** (ESP), une partition FAT32 qu'a déjà
tout ordinateur UEFI sur lequel un système est installé. Le jeu sauvegarde la partie dans un dossier `\VOXELASM\`
du volume d'où il a démarré (environ 2 Mo au plus).

> **Prudence.** La partition EFI contient aussi de quoi démarrer le système déjà installé. On n'y ajoute que
> des fichiers ; on ne la formate jamais et on ne touche pas aux dossiers existants (`EFI/Microsoft`,
> `EFI/ubuntu`, `EFI/BOOT`…). Faire une sauvegarde de l'ordinateur avant de modifier ses entrées de démarrage.

## 1. Préparer le firmware

- **Mode UEFI** : le jeu ne démarre pas en mode « Legacy » / BIOS / CSM. Sur les PC récents, c'est le réglage
  par défaut.
- **Secure Boot** : le jeu n'est pas signé, le firmware le refuse tant que Secure Boot est actif. Le désactiver
  dans les réglages du firmware (touche F2, Suppr ou F10 au démarrage, selon le fabricant ; onglet *Security*
  ou *Boot*). Windows et la plupart des Linux démarrent aussi sans Secure Boot, mais BitLocker peut alors
  demander sa clé de récupération : la noter avant (ou suspendre BitLocker le temps du changement).
  Pour garder Secure Boot, il faudrait signer `BOOTX64.EFI` avec sa propre clé et l'inscrire dans le firmware
  (outil `sbsign` de Linux, par exemple), ce que ce guide ne couvre pas.
- **Fast Boot** : s'il est actif, le firmware peut ne pas lister les clés USB ni les nouvelles entrées. Le
  désactiver si le jeu n'apparaît pas dans le menu de démarrage.

### Mac Intel avec puce T2 (2018–2020)

Une fois pour toutes : démarrer en mode récupération (**Cmd+R** à l'allumage), menu **Utilitaires ›
Utilitaire Sécurité au démarrage**, puis :

- **Démarrage sécurisé** : **Aucune sécurité** (« sécurité moyenne » n'accepte que les systèmes signés par
  Apple ou Microsoft) ;
- **Démarrage externe** : **Autoriser le démarrage à partir de supports externes ou amovibles** (clé USB,
  disque externe).

Les Mac Intel plus anciens (sans T2) n'ont rien à régler. Les Mac Apple Silicon ne peuvent pas démarrer le jeu.

## 2. À côté d'un système existant (double démarrage)

Le jeu va dans un dossier à lui de la partition EFI, `\EFI\VOXELASM\VOXELASM.EFI`, et une entrée de démarrage
« VoxelAsm » s'ajoute à celles du firmware. Au démarrage, on le choisit dans le menu de démarrage du firmware
(F12, F11, F8 ou Échap selon le fabricant) ; le système habituel reste celui par défaut.

### Depuis Linux

```bash
findmnt /boot/efi                      # la partition EFI (souvent /boot/efi, parfois /efi ou /boot)
sudo mkdir -p /boot/efi/EFI/VOXELASM
sudo cp BOOTX64.EFI /boot/efi/EFI/VOXELASM/VOXELASM.EFI
lsblk -o NAME,PARTTYPENAME,MOUNTPOINT  # disque et numéro de la partition EFI, ici /dev/nvme0n1 et 1
sudo efibootmgr --create --disk /dev/nvme0n1 --part 1 --label VoxelAsm --loader '\EFI\VOXELASM\VOXELASM.EFI'
```

`efibootmgr --create` met la nouvelle entrée **en tête** de l'ordre de démarrage : `efibootmgr` affiche l'ordre
(`BootOrder`) et les numéros ; remettre le système d'abord avec `sudo efibootmgr --bootorder XXXX,YYYY` (le
système, puis VoxelAsm). Avec GRUB, on peut aussi ajouter le jeu à son menu, dans `/etc/grub.d/40_custom` :

```
menuentry "VoxelAsm" {
    insmod part_gpt
    insmod fat
    search --no-floppy --file --set=root /EFI/VOXELASM/VOXELASM.EFI
    chainloader /EFI/VOXELASM/VOXELASM.EFI
}
```

puis `sudo update-grub` (ou `sudo grub2-mkconfig -o …` selon la distribution).

### Depuis Windows

Dans une invite de commandes **en administrateur** :

```
mountvol S: /S
mkdir S:\EFI\VOXELASM
copy BOOTX64.EFI S:\EFI\VOXELASM\VOXELASM.EFI
bcdedit /copy {bootmgr} /d "VoxelAsm"
```

La dernière commande affiche l'identifiant de la nouvelle entrée, entre accolades ; on s'en sert ensuite :

```
bcdedit /set {identifiant} path \EFI\VOXELASM\VOXELASM.EFI
bcdedit /set {fwbootmgr} displayorder {identifiant} /addlast
mountvol S: /D
```

VoxelAsm apparaît alors dans le menu de démarrage du firmware, après Windows.

### Sur un Mac Intel

Le gestionnaire de démarrage du Mac (touche **Option ⌥** à l'allumage) ne montre que les volumes qui ont un
`EFI/BOOT/BOOTX64.EFI`. Le plus simple est de réserver au jeu une petite partition : dans **Utilitaire de
disque**, *Partitionner* le disque interne pour ajouter une partition de 200 Mo au format **MS-DOS (FAT)**,
nommée par exemple `VOXELASM`, puis y copier le dossier `build/esp/EFI`. Au démarrage, **Option** puis
« EFI Boot ». (Partitionner un disque APFS se fait sans effacer les données, mais une sauvegarde Time Machine
reste conseillée.)

## 3. Seul sur un disque

Pour un disque réservé au jeu (un vieux SSD, un disque externe…), on le prépare comme la clé USB : effacé avec
une seule partition FAT32, puis le dossier `EFI` copié à sa racine (`EFI/BOOT/BOOTX64.EFI`, le chemin que le
firmware démarre de lui-même). Sur macOS, dans **Utilitaire de disque** : *Effacer*, format **MS-DOS (FAT)**,
schéma **Table de partition GUID** (GPT, le schéma prévu par UEFI ; le MBR de la clé USB marche aussi sur la
plupart des PC).

Ensuite, dans les réglages du firmware, mettre ce disque en premier dans l'ordre de démarrage : l'ordinateur
démarre directement sur le jeu, et le menu du jeu permet d'**éteindre**, de **redémarrer** ou de **revenir au
firmware**.

## 4. Désinstaller

- Supprimer `\EFI\VOXELASM\` (et `\VOXELASM\`, les sauvegardes) de la partition EFI.
- Linux : `sudo efibootmgr` pour trouver le numéro de l'entrée, puis `sudo efibootmgr --delete-bootnum
  --bootnum XXXX` ; retirer l'entrée GRUB éventuelle et relancer `update-grub`.
- Windows : `bcdedit /enum firmware` pour retrouver l'identifiant, puis `bcdedit /delete {identifiant}`.
- Mac : supprimer la partition `VOXELASM` dans **Utilitaire de disque**.
- Réactiver Secure Boot si on l'avait désactivé pour le jeu.

## Le jeu et les services du firmware

Aujourd'hui, le jeu garde les services de démarrage du firmware UEFI : c'est le firmware qui lui fournit le
clavier, la souris et l'accès aux fichiers. Les phases 13 à 19 de la [feuille de route](PLAN.md) en font le
système de la machine : il les quitte (`ExitBootServices`), pilote lui-même le matériel courant (USB, NVMe,
SATA, son, réseau) et s'installe sur un disque depuis son propre menu. Ce guide sera alors simplifié.

Premiers pas (phases 13 à 15, à l'essai) : un fichier nommé `SYSTEME` dans le dossier `\VOXELASM\` de la clé
met le jeu en **mode système**. Claviers et souris USB (contrôleur xHCI, celui de tous les PC depuis 2012
environ) ou PS/2 ; la partie est sauvegardée sur la clé ou le disque de démarrage (USB, SATA ou NVMe, en FAT32 :
une clé formatée en exFAT ne convient pas). Sur les Mac avec puce T2, le clavier et le pavé intégrés passent par cette puce et ne sont pas vus :
il faut un clavier USB.
