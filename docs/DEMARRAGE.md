# Démarrer VoxelAsm sur une vraie machine

Deux choses peuvent démarrer depuis une clé USB :

- **le système** (dossier racine, en Rust) : `make` construit le chargeur `EFI/BOOT/BOOTX64.EFI`, le noyau
  `VOXELASM/A/NOYAU.ELF`, le moteur du monde `VOXELASM/A/MONDE.ELF` et les programmes dans `build/esp/`,
  `make image` en fait `build/voxelasm.img`. Il démarre, quitte le firmware, prend la machine en main, lance les
  programmes d'essai puis le monde : on y marche, on casse et on pose des blocs (ZQSD ou WASD selon le clavier,
  souris, Échap pour l'aide). Le monde s'enregistre tout seul, sans cesse, dans le **magasin du monde** :
  la partition 2 de l'image (voir plus bas) ;
- **la version 1**, le jeu complet en assembleur décrit dans la suite de ce guide : `make deps` (une fois) puis
  `make v1` construit `v1/build/esp/EFI/BOOT/BOOTX64.EFI`, et `make v1-image` donne `v1/build/voxelasm.img`.
  Dans ce guide, `make`, `make image`, `make qemu`… s'entendent alors `make v1`, `make v1-image`, `make v1-qemu`…,
  et `build/` est `v1/build/`.

Dans les deux cas, le firmware UEFI d'un PC lance automatiquement le fichier `EFI/BOOT/BOOTX64.EFI` d'une partition
FAT32. Pour le système, copier **tout le contenu** de `build/esp/` (dossiers `EFI` et `VOXELASM`) à la racine de la
clé. Pour l'installer ensuite sur un disque de la machine, depuis le monde : [INSTALLATION.md](INSTALLATION.md).

## Essayer d'abord en émulation

`make qemu-deps` (une fois), puis `make qemu` : la même image que la clé USB démarre dans QEMU avec
OVMF, un vrai firmware UEFI. Son disque (`build/qemu.img`) est gardé d'une fois sur l'autre : on retrouve son
monde ; `make qemu QEMU_NEUF=1` en commence un autre. `make qemu-test` le fait sans fenêtre et range les captures dans `build/qemu/`.
Sur un Mac Intel, QEMU utilise la virtualisation du processeur (hvf) : le jeu tourne à sa vitesse réelle.
Sans elle (`make qemu ACCEL=tcg`), le processeur est émulé et le rendu environ dix fois plus lent.
La machine virtuelle a 4 cœurs ; `make qemu SMP=1` la limite à un seul.
`make v1-qemu-test-systeme` essaie le **mode système** (le jeu quitte le firmware et pilote la machine, voir plus bas).

## Préparer une clé USB (méthode simple, sans effacer autre chose que la clé)

1. `make` — construit `build/esp/EFI/BOOT/BOOTX64.EFI`.
2. Dans **Utilitaire de disque**, sélectionner la **clé USB** (vérifier deux fois que c'est bien elle),
   « Effacer » avec le format **MS-DOS (FAT)** et le schéma **Enregistrement de démarrage principal (MBR)**.
3. Copier le dossier `build/esp/EFI` à la racine de la clé, puis éjecter la clé.

Avec cette méthode, la clé n'a pas de magasin : le monde tourne mais rien n'est enregistré.

`make image` produit `build/voxelasm.img`, une image brute à écrire telle quelle sur une clé avec un outil
d'écriture d'images : table MBR, partition 1 FAT32 de 1 Gio (le système, ses mises à jour et les logiciels installés ;
`SYSTEME_MIO=…` pour une autre taille), partition 2 de 256 Mio (type 0x7F) pour le magasin du monde, préparé au premier démarrage (`make image MAGASIN_MIO=1024` pour 1 Gio). Il faut donc une clé de 2 Go au moins. Le monde y est
enregistré en continu, il n'y a rien à « sauvegarder » : une coupure de courant perd au plus la dernière seconde.

Pour écrire l'image depuis un Mac (**tout le contenu de la clé est effacé** ; se tromper de numéro efface un autre
disque) : brancher la clé, relever son numéro avec `diskutil list external` (`/dev/disk4` par exemple : vérifier le nom
et la taille), puis, en remplaçant `N` par ce numéro :

    diskutil unmountDisk /dev/diskN
    sudo dd if=build/voxelasm.img of=/dev/rdiskN bs=4m
    diskutil eject /dev/diskN

### Ce qu'il faut à la machine (le système)

- La clé dans un port piloté par un contrôleur **USB 3** (xHCI : presque tous les ordinateurs depuis 2012 ; ses ports
  USB 2 conviennent aussi). Un ordinateur plus ancien (USB 2 seul) démarre, mais le système n'y retrouve pas la clé :
  au bout de 15 secondes le monde s'ouvre quand même, dit « rien ne sera enregistré », et n'a pas de programmes.
- Un clavier et une souris USB, ou PS/2 (beaucoup de portables). Sur un Mac à puce T2, le clavier et le pavé tactile
  intégrés ne sont pas pilotés : brancher un clavier et une souris USB.
- Rien n'est écrit sur les disques internes, sauf si l'on y installe VoxelAsm depuis le monde, ou s'ils ont déjà une
  partition de VoxelAsm.

## Démarrer

- **PC** : brancher la clé, allumer, ouvrir le menu de démarrage (souvent F12, F11, F8 ou Échap selon
  le fabricant) et choisir la clé. Si le PC refuse, désactiver **Secure Boot** dans les réglages UEFI
  (le jeu n'est pas signé).
- **Mac Intel avec puce T2** (MacBook Pro 2018–2020…) : une fois pour toutes, démarrer en mode
  récupération (Cmd+R), ouvrir **Utilitaires › Utilitaire Sécurité au démarrage**, choisir
  **Aucune sécurité** et **Autoriser le démarrage à partir de supports externes**.
  Ensuite : brancher la clé, allumer en maintenant **Option (⌥)**, choisir « EFI Boot ».
- **Mac Apple Silicon** : non compatible (pas de firmware UEFI x86-64).

Pour installer le jeu sur un disque, seul ou à côté d'un autre système : [INSTALLATION.md](INSTALLATION.md).

## Ce que fait la version 1 (phase 15)

Messages de démarrage (écran, souris, sauvegarde), puis l'écran titre, avec le monde derrière le menu, et un monde de blocs infini à l'horizontale (64 blocs de
haut), généré autour du joueur au fil de ses déplacements à partir d'une graine tirée au hasard (affichée
au démarrage et dans les infos F3) : îles et continents, collines,
montagnes enneigées, déserts, forêts, plages, grottes et minerais. Tout est dessiné par le processeur avec des
textures que le jeu dessine lui-même au démarrage, en se servant de tous les cœurs du processeur
(16 au plus ; le nombre est affiché au démarrage). Une nouvelle partie donne un nouveau monde ; une partie
reprise retrouve le sien ; « Nouveau monde », à l'écran titre, en tire un autre (après confirmation : l'ancien
et ses blocs changés sont effacés). On s'y promène à pied (on saute pour monter d'un bloc, on nage dans l'eau) ou en vol ;
les blocs arrêtent le joueur dans les deux modes. On casse le bloc visé (entouré d'un contour, à 5 blocs au
plus) et on en pose d'autres, choisis dans la barre en bas de l'écran ; ces changements sont gardés et
sauvegardés avec la partie. Le jour et la nuit
alternent (une journée dure 20 minutes ; l'heure est gardée dans la sauvegarde), le lointain se perd dans le
brouillard et l'eau laisse voir le fond. Le soleil n'entre pas sous les arbres ni dans les grottes, les coins
sont ombrés, et des torches (case 9 de la barre) éclairent la nuit et les souterrains. Commandes :

| Touche | Action |
|---|---|
| Z/W, S | avancer, reculer |
| Q/A, D | pas de côté |
| Flèches ou souris | regarder (tourner, lever/baisser la tête) |
| Espace | à pied : sauter ; dans l'eau : remonter ; en vol : monter |
| C | en vol : descendre |
| V | passer de la marche au vol et inversement (gardé dans la sauvegarde) |
| Clic gauche ou X | casser le bloc visé (tenir pour continuer) |
| Clic droit ou E | poser le bloc choisi contre la face visée |
| 1 à 9 | choisir le bloc dans la barre |
| T | avancer d'une heure |
| + (ou =), − | distance de vue : de 2 à 12 tronçons de 16 blocs (6 au départ ; gardée dans la sauvegarde) |
| F3 | afficher ou masquer les infos (images/s, triangles, position) |

En mode firmware, l'UEFI ne signale pas quand une touche est relâchée : une touche compte comme tenue tant
que le clavier répète la frappe, d'où un léger temps d'arrêt au relâchement. En mode système (plus bas), le jeu
lit lui-même le clavier et l'arrêt est immédiat.

**Menus** : flèches (ou ZQSD) pour choisir, Entrée (ou Espace, ou clic gauche) pour valider, Échap pour
revenir. L'écran titre propose Jouer, Nouveau monde, Réglages, Éteindre la machine, Redémarrer et Revenir au
firmware. En jeu, **Échap** ouvre la pause : Reprendre, Réglages, Écran titre, puis les mêmes choix pour
quitter. Les réglages (distance de vue, sensibilité de la souris, souris inversée, infos à l'écran) se changent
avec gauche/droite ou Entrée et sont gardés dans la sauvegarde. En quittant (ou en revenant au titre), la partie est sauvegardée sur la clé dans `VOXELASM/PARTIE.DAT`
(joueur, heure, réglages) et `VOXELASM/BLOCS.DAT` (blocs changés), et reprise au démarrage suivant. Elle l'est
aussi automatiquement toutes les 2 minutes (« Partie sauvegardee » en haut à droite) : éteindre la machine
d'un coup ne fait perdre que les dernières minutes.

**Mode système (à l'essai).** Avec un fichier `VOXELASM/SYSTEME` sur la clé, le jeu quitte les services du
firmware et pilote lui-même la machine : ses propres tables du processeur, ses cœurs, les claviers et souris
PS/2 et USB (même derrière un concentrateur, branchés à chaud sur les ports de l'ordinateur). Les messages
passent alors par le port série. Une erreur grave affiche un écran (exception, registres) au lieu de figer ;
Entrée redémarre. La disposition du clavier (AZERTY, QWERTZ suisse, QWERTY) se choisit dans les réglages.
Les sauvegardes y passent par les propres pilotes du jeu (disques SATA et NVMe, clés USB, FAT32) : elles
vont sur le volume de démarrage, comme en mode firmware.
