# VoxelAsm — feuille de route

Jeu voxel original en assembleur x86-64 qui démarre seul (application UEFI) depuis une clé USB ou un SSD.
Rendu logiciel par le processeur. Chaque phase se termine par un programme qui démarre et montre quelque chose de nouveau.

Légende : ✅ fait · 🚧 en cours · ⬜ à faire

> Historique : la première version visait macOS avec Vulkan (MoltenVK). Sa phase 1 (fenêtre + Vulkan)
> fonctionnait ; elle reste consultable dans l'historique git (commit `c7b04fd`). Le projet a été
> réorienté vers un jeu qui démarre sans système d'exploitation.

## Fondations

### Phase 0 — Outils ✅
- NASM compilé depuis ses sources dans `tools/nasm/` (`make deps`).
- Makefile : `BOOTX64.EFI` en sortie brute NASM, image disque FAT32 avec `hdiutil`.
- Retrait du code macOS/Vulkan et de MoltenVK/glslang.

### Phase 1 — Premier démarrage ✅ (démarre dans QEMU + OVMF ; test sur vraie machine à faire)
- En-tête PE32+ écrit à la main, point d'entrée `efi_main(ImageHandle, SystemTable)`.
- Message texte via `ConOut`, puis écran rempli de couleur via le Graphics Output Protocol.
- Banc d'essai macOS : charge le `.efi`, imite les tables UEFI, affiche le framebuffer dans une fenêtre.
- Démarrage validé dans QEMU avec le firmware OVMF (`make qemu-test`).
- Premier test sur vraie machine depuis une clé USB (voir [DEMARRAGE.md](DEMARRAGE.md)).

### Phase 2 — Couche plateforme 🚧
- ✅ Vue interne 640×360 (`src/uefi/video.asm`), agrandie du plus grand facteur entier et centrée ;
  conversion RGBX/BGRX.
- ✅ Horloge (`src/uefi/timer.asm`) : `rdtsc` calibré avec `Stall` ; temps par image, ~60 images/s, images/s mesurées.
- ✅ Mémoire : `platform_alloc` (`AllocatePages`, pages mises à zéro).
- ✅ Clavier (`src/uefi/input.asm`) : état des touches déduit des frappes et de leurs répétitions
  (l'entrée texte UEFI ne signale pas les relâchements : un appui bref compte ~½ s).
  À terme : lire le clavier USB directement (`EFI_USB_IO_PROTOCOL`) pour l'état exact.
- ✅ Dessin (`src/game/draw.asm`) et police 5×7 propre au jeu (`src/game/font.asm`).
- ✅ Scène d'essai (`src/game/game.asm`) : bloc qui se déplace et saute, nuages, infos F3 ;
  validée dans QEMU/OVMF (`make qemu-test` bouge, fait sauter, masque les infos, quitte).
- Souris : `EFI_SIMPLE_POINTER_PROTOCOL` quand le firmware le fournit, sinon contrôle de la vue au clavier.
- Fichiers : lecture/écriture sur la partition EFI (Simple File System).
- Quitter : `ResetSystem` (éteindre ou redémarrer).
- Choix du mode vidéo (`QueryMode`/`SetMode`) quand le mode par défaut est mal adapté.

### Phase 3 — Rendu logiciel ⬜
- Maths 3D en SSE : vecteurs, matrices 4×4, projection perspective.
- Rasterisation de triangles en virgule fixe, tampon de profondeur, découpage (clipping).
- Résultat : un cube 3D qui tourne.

### Phase 4 — Caméra et textures ⬜
- Caméra à la première personne, déplacement au clavier.
- Textures appliquées par face ; atlas **généré procéduralement** au démarrage (herbe, terre, pierre,
  sable, bois, feuilles, eau…), style propre au jeu.

## Monde voxel

### Phase 5 — Chunks et maillage ⬜
- Chunks de 16×16×16 blocs, table des chunks chargés.
- Maillage : seules les faces visibles, faces voisines fusionnées quand c'est possible.
- Élimination des chunks hors du champ de vision.

### Phase 6 — Génération de terrain ⬜
- Bruit de Perlin/simplex 2D et 3D, graine aléatoire (`rdrand` si disponible, sinon horloge).
- Relief, couches, plages et eau, grottes, arbres, minerais, biomes simples.

### Phase 7 — Monde infini et performances ⬜
- Chargement/déchargement des chunks autour du joueur, distance de vue réglable.
- **Plusieurs cœurs** via `EFI_MP_SERVICES_PROTOCOL` : génération et rendu répartis par tuiles d'écran.

## Gameplay

### Phase 8 — Physique du joueur ⬜
- Boîte de collision, gravité, saut, modes marche et vol.

### Phase 9 — Interaction avec les blocs ⬜
- Lancer de rayon DDA, contour du bloc visé, casser et poser, remaillage.
- Réticule et barre d'objets, police bitmap originale.

### Phase 10 — Lumière et ambiance ⬜
- Occlusion ambiante, lumière du ciel, torches, brouillard, cycle jour/nuit, eau transparente.

### Phase 11 — Sauvegarde ⬜
- Chunks modifiés et position du joueur dans `\VOXELASM\SAVES\` sur la partition EFI.

### Phase 12 — Système complet ⬜
- Écran de démarrage, menu (jouer, réglages, éteindre).
- Installation sur un SSD comme système de démarrage, seul ou en double démarrage.
- Guide : désactiver Secure Boot, autoriser le démarrage externe sur Mac (puce T2).
- Option : quitter les services de démarrage (`ExitBootServices`) pour prendre toute la machine.

## Risques connus

- **Clavier** : pas d'événement « touche relâchée » en UEFI standard (voir phase 2).
- **Firmwares variés** : chaque PC a son UEFI ; tester sur plusieurs machines.
- **Performances** : tout repose sur le processeur ; la résolution interne et le multicœur sont les leviers.
- **Son** : aucun service UEFI ; demanderait un pilote HD Audio écrit à la main (hors plan pour l'instant).
