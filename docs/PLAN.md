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

### Phase 2 — Couche plateforme ✅
- ✅ Vue interne 640×360 (`src/uefi/video.asm`), agrandie du plus grand facteur entier et centrée ;
  conversion RGBX/BGRX.
- ✅ Horloge (`src/uefi/timer.asm`) : `rdtsc` calibré avec `Stall` ; temps par image, ~60 images/s, images/s mesurées.
- ✅ Mémoire : `platform_alloc` (`AllocatePages`, pages mises à zéro).
- ✅ Clavier (`src/uefi/input.asm`) : état des touches déduit des frappes et de leurs répétitions
  (l'entrée texte UEFI ne signale pas les relâchements : un appui bref compte ~½ s).
  À terme : lire le clavier USB directement (`EFI_USB_IO_PROTOCOL`) pour l'état exact.
- ✅ Dessin (`src/game/draw.asm`) et police 5×7 propre au jeu (`src/game/font.asm`).
- ✅ Souris : tous les périphériques `EFI_SIMPLE_POINTER_PROTOCOL` lus et additionnés, mouvement en 1/8 mm
  (selon la résolution annoncée). ⚠️ L'OVMF fourni avec QEMU n'a pas de pilote de souris : la souris se
  vérifie sur le banc d'essai et sur vraie machine ; sans souris, le jeu reste jouable au clavier.
- ✅ Fichiers (`src/uefi/file.asm`) : volume de démarrage (LoadedImage → Simple File System),
  dossier `\VOXELASM`, sauvegarde `\VOXELASM\PARTIE.DAT` écrite en quittant, reprise au démarrage.
- ✅ Menu pause (Échap) : reprendre, éteindre (`ResetSystem` shutdown), redémarrer, revenir au firmware.
- ✅ Mode vidéo : celui du firmware s'il convient, sinon le mode qui permet le plus grand agrandissement.
- ✅ Scène d'essai (`src/game/game.asm`) : bloc qui se déplace, saute, se place au clic ; nuages ; infos F3.
- ✅ `make qemu-test` : joue, met en pause, redémarre, vérifie la reprise de la partie, éteint
  (QEMU doit s'arrêter seul).
- ✅ Contrôle à chaque construction (`tools/check-pic.py`) : aucune adresse absolue dans l'image.
- Plus tard : clavier USB lu directement (état exact des touches), souris absolue (écrans tactiles).

### Phase 3 — Rendu logiciel ✅ (vérifiée dans QEMU/OVMF)
- ✅ Maths 3D en SSE (`src/game/math3d.asm`) : matrices 4×4 (rangées par colonnes), produit,
  matrice × vecteur, translation, échelle, rotations X/Y/Z, projection perspective ; sinus/cosinus par le x87.
- ✅ Rasterisation (`src/game/raster.asm`) : découpage des triangles contre le plan proche et les bords
  de l'écran (Sutherland–Hodgman, en coordonnées homogènes), élimination des faces arrière, remplissage
  par fonctions d'arête en virgule fixe 28.4 avec règle « haut-gauche », tampon de profondeur en 1/w.
- ✅ Scène d'essai (`src/game/game.asm`) : sol en damier, cube aux faces colorées qui tourne, anneau de
  cubes en orbite, éclairage directionnel par face ; caméra libre (clavier, flèches, souris) ;
  compteurs de triangles dessinés / éliminés / découpés (F3).
- ✅ Sauvegarde v2 : position et orientation de la caméra (valeurs absurdes ou non finies refusées).
- ✅ `make qemu-test` : avance jusqu'au cube, tourne, redémarre et retrouve la même vue.
- Mesure : ~650 triangles soumis par image à 60 images/s dans QEMU (un seul cœur, sans accélération).

### Phase 4 — Caméra et textures ✅ (vérifiée dans QEMU/OVMF)
- ✅ Caméra à la première personne (faite en phase 3) : clavier, flèches, souris, Espace/C.
- ✅ Textures **générées au démarrage** (`src/game/textures.asm`) : 12 textures de 16 × 16 (herbe dessus et
  côté, terre, pierre, sable, tronc côté et coupe, feuillage, planches, pavés, briques, eau). Chacune suit
  une recette : deux couleurs, un motif (taches, plaques, écorce, cernes, planches, pierres jointoyées,
  vaguelettes…) et un grain, avec un hachage de (texture, x, y) comme hasard reproductible.
- ✅ Rasterisation texturée « en perspective » : 1/w, u/w et v/w interpolés ensemble dans un registre SSE,
  w retrouvé par pixel (rcpss + une itération de Newton) ; pixel de texture éclairé par face (SSE2).
- ✅ Blocs : textures du dessus, des côtés et du dessous par type de bloc ; décor de démonstration.
- ✅ Durée du dessin affichée (F3). Mesure dans QEMU avec virtualisation (hvf), écran 1280 × 800 :
  ~6 ms par image copie comprise, 60 images/s.
- Plus tard : niveaux de détail (mipmaps) contre le scintillement des textures au loin ; transparence
  (feuillage, eau) en phase 10.

## Monde voxel

### Phase 5 — Chunks et maillage ✅ (vérifiée dans QEMU/OVMF)
- ✅ Monde (`src/game/world.asm`) : région de 8 × 4 × 8 tronçons de 16 × 16 × 16 blocs (128 × 64 × 128),
  un octet par bloc ; lecture et écriture d'un bloc par ses coordonnées ; table des tronçons.
- ✅ Terrain d'essai : collines en ondes triangulaires, pierre, terre, herbe, sable et eau sous le niveau
  de la mer, arbres (remplacé par du bruit en phase 6).
- ✅ Maillage (`src/game/mesh.asm`) : seules les faces visibles (bloc plein contre de l'air), fusionnées en
  rectangles de même orientation et de même texture (maillage glouton, tranche par tranche) ; la texture
  se répète sur le rectangle. Terrain d'essai : 57 470 faces visibles → 25 710 rectangles.
- ✅ Dessin : tronçons hors du champ de vision éliminés (8 coins de leur boîte), faces tournées vers l'arrière
  éliminées avant toute transformation, tronçons dessinés du plus proche au plus lointain.
- ✅ Rasteriseur : sur chaque ligne, bornes du triangle calculées directement (plus aucun pixel parcouru
  hors du triangle) ; images comparées à l'ancien parcours : mêmes pixels couverts.
- ✅ `make profile` : profil par fonction sur le banc d'essai (outil `sample` de macOS).
- Mesure dans QEMU avec virtualisation, 1280 × 800 : ~7,6 ms par image (contre 19 avant les deux
  optimisations), 60 images/s, ~65 tronçons et ~7 000 rectangles dessinés.
- Plus tard : remaillage d'un seul tronçon après une modification (phase 9) ; jointures en T entre
  rectangles fusionnés (aucun trou visible pour l'instant).

### Phase 6 — Génération de terrain ✅
- Bruit de gradient (type Perlin) 3D en SSE, sommes d'octaves (`src/game/noise.asm`) ; le 2D est le 3D en y = 0.
- Graine aléatoire : `rdrand` si le processeur l'a (CPUID), sinon l'horloge (`rdtsc`) ; gardée dans la
  sauvegarde (version 3), le monde est régénéré à l'identique quand la partie reprend.
- Relief : continents (grande échelle) + collines, plus marquées sur les hauteurs ; pentes rocheuses et sommets
  enneigés ; rivages de sable ou de gravier ; fonds sableux ; eau jusqu'au niveau de la mer.
- Biomes selon un bruit de température : froid (neige), tempéré (herbe, forêts), chaud (désert de sable).
- Grottes : galeries là où deux bruits 3D sont tous deux proches de zéro, avec un toit épais sous l'eau.
- Minerais par amas : sombre (partout), fer (sous y = 36), cristal (sous y = 14). Arbres plus denses en forêt.
- Nouveaux blocs et textures : neige, gravier, trois minerais. Le joueur apparaît sur la terre ferme la plus
  proche du centre. Génération : ~0,2 s sur le banc d'essai, ~0,4 s dans QEMU.

### Phase 7 — Monde infini et performances ✅
- ✅ Monde infini à l'horizontale : fenêtre de 32 × 32 colonnes de tronçons en mémoire (16 Mio), où la colonne
  (cx, cz) occupe la case (cx mod 32, cz mod 32). Les colonnes sont générées (rayon distance + 1), maillées
  (rayon distance, il faut les 4 voisines) puis dessinées autour du joueur, les plus proches d'abord, avec
  un budget de 4 ms par image ; les maillages au-delà de distance + 2 sont libérés.
- ✅ Génération par colonne sans dépendance aux autres (arbres des voisines recalculés) : une colonne jetée puis
  regénérée revient à l'identique (vérifié dans QEMU : même vue après une marche et après un redémarrage).
- ✅ Faces rangées dans des pages de 4 Kio chaînées (réserve de 4096 pages), rendues à la réserve.
- ✅ Distance de vue réglable (touches + et −, de 2 à 12 tronçons), gardée dans la sauvegarde.
- ✅ Dessin relatif à la caméra (entiers des tronçons − position) : précis loin de l'origine (testé à x = −5000).
- ✅ **Plusieurs cœurs** via `EFI_MP_SERVICES_PROTOCOL` (16 au plus) : les cœurs secondaires sont lancés une fois
  au démarrage (StartupAllAPs non bloquant) et attendent du travail en boucle. Chaque cœur a son contexte
  (variables de dessin, de maillage et de génération, adressé par rbp).
  - Rendu par bandes horizontales de l'écran (2 par cœur, distribuées au fil de l'eau) : chaque cœur peint
    le ciel, vide la profondeur, puis découpe et dessine les faces qui touchent sa bande.
  - Génération et maillage par lots d'une colonne par cœur (réserve de pages protégée par un verrou).
  - Mesure dans QEMU, 4 cœurs contre 1 : génération 125 ms au lieu de 353, dessin 13 ms au lieu de 22.
  - Sans services MP (ou un seul cœur), tout tourne sur le cœur principal comme avant.

## Gameplay

### Phase 8 — Physique du joueur ✅
- ✅ Boîte de collision de 0,6 × 1,8 × 0,6 blocs (yeux à 1,62), position en double précision ; déplacement
  découpé en pas de moins de 0,4 bloc, axe par axe (x, z, y), recollé contre le bloc touché.
- ✅ Gravité (28 blocs/s²), saut d'environ 1,25 bloc, chute bornée à 50 blocs/s.
- ✅ Modes marche et vol (touche V), gardés dans la sauvegarde ; nage dans l'eau (chute lente, Espace remonte,
  saut hors de l'eau contre un bord).
- ✅ Colonnes pas encore générées traitées comme pleines ; joueur coincé dans un bloc remonté jusqu'à l'air libre.
- ✅ Départ debout sur la terre ferme (pas sur un arbre).
- Test QEMU : marche en sautant par-dessus les marches du terrain, saut, vol, reprise en vol après redémarrage.

### Phase 9 — Interaction avec les blocs ✅
- ✅ Lancer de rayon DDA depuis les yeux (5 blocs de portée) : premier bloc ni air ni eau visé, case d'avant
  pour poser ; on ne pose pas là où se tient le joueur.
- ✅ Contour du bloc visé : arêtes des faces tournées vers la caméra et découvertes, coupées devant la caméra.
- ✅ Casser (clic gauche ou X) et poser (clic droit ou E), répétés si l'on tient ; remaillage immédiat de la
  colonne du bloc, et de la voisine quand le bloc est au bord.
- ✅ Réticule, barre de 9 blocs (touches 1 à 9, gardée dans la sauvegarde) avec leur texture et le nom du bloc
  choisi ; police bitmap 5 × 7 dessinée pour le jeu (phase 2).
- (Les blocs changés sont gardés et sauvegardés depuis la phase 11.)

### Phase 10 — Lumière et ambiance ✅
- ✅ Cycle jour/nuit : une journée de 20 minutes de jeu (`ambiance.asm`) ; lumière des faces de 22 % la nuit
  à 100 % le jour ; ciel en dégradé de la nuit au jour, horizon orangé à l'aube et au crépuscule ; soleil et
  lune (carrés projetés, sous l'horizon : cachés) ; heure dans les infos F3, T avance d'une heure.
- ✅ Brouillard : distance de chaque coin des faces, interpolée par pixel avec la perspective, vers la couleur
  de l'horizon, de la moitié de la distance de vue à son bord (cache le bord du monde chargé). Sous l'eau :
  bleu sombre, opaque à 16 blocs. Triangles hors du brouillard : boucle de pixels sans lui.
- ✅ Eau transparente : maillée dans une seconde liste par tronçon (le fond, sous l'eau, est maintenant
  maillé), dessinée après les blocs pleins, des colonnes lointaines aux proches, mélangée à moitié avec ce
  qui est derrière, sans écrire la profondeur.
- ✅ Lumière du ciel et des torches (`light.asm`), de 0 à 15, −1 par case : calculée à chaque maillage d'une
  colonne sur une région de 3 × 3 colonnes (rien au-delà ne l'atteint), donc jamais gardée ; propagation en
  largeur depuis les cases sous le ciel qui touchent un surplomb et depuis les torches. Ombre sous les
  arbres et les surplombs, grottes noires, fond de l'eau plus sombre avec la profondeur. La nuit n'assombrit
  que la lumière du ciel.
- ✅ Lissage et occlusion ambiante : chaque coin de face prend la moyenne des 4 cases qui le touchent devant
  la face, assombrie par les blocs voisins ; la lumière est interpolée par pixel (avec la perspective).
  Les faces ne fusionnent que le long des axes où leur lumière ne varie pas (≈ 1,8 fois plus de faces).
- ✅ Torche (case 9 de la barre) : bâton de 2/16 × 10/16 au milieu de la case, lumière 14, traversable.
- Après un bloc changé, la colonne et ses 8 voisines sont remaillées sur tous les cœurs ; une colonne
  n'est maillée que quand ses 8 voisines sont générées (génération jusqu'à view_distance + 2).
- Test QEMU (4 cœurs, distance 6) : 59 images/s, dessin 8 à 12 ms ; monde de départ en ~110 ms.

### Phase 11 — Sauvegarde ✅
- ✅ Blocs changés (`edits.asm`) : une colonne se regénère toujours à l'identique depuis la graine, donc seuls
  les blocs changés par le joueur sont gardés (un par endroit, le dernier posé), dans une table chaînée par
  colonne (hachage) ; ils sont remis chaque fois que leur colonne est générée (sur tous les cœurs : lecture
  seule). Jusqu'à 131 072 endroits ; table pleine : le changement est refusé plutôt que perdu.
- ✅ Fichiers sur la partition EFI : `\VOXELASM\PARTIE.DAT` (joueur, caméra, heure, réglages, graine) et
  `\VOXELASM\BLOCS.DAT` (en-tête avec la graine, puis la table telle quelle) ; des blocs d'un autre monde
  (autre graine) sont ignorés.
- ✅ Sauvegarde en quittant (pause : éteindre, redémarrer, quitter) et automatique toutes les 2 minutes de
  jeu, signalée en haut à droite (contre une coupure de courant).
- Test QEMU : 2 blocs changés avant le redémarrage, retrouvés à la reprise (« Blocs changes : 2 »).

### Phase 12 — Système complet ✅
- ✅ Écran titre (`menu.asm`) : le monde se charge derrière le nom du jeu et la vue tourne lentement ; menu
  jouer, nouveau monde (avec confirmation : l'ancien et ses blocs changés sont effacés), réglages, éteindre,
  redémarrer, revenir au firmware.
- ✅ Menu pause : reprendre, réglages, écran titre (la partie est sauvegardée), éteindre, redémarrer, firmware.
- ✅ Réglages : distance de vue, sensibilité de la souris (1 à 10), souris inversée, infos à l'écran ; gardés dans
  la sauvegarde (version 4 de `PARTIE.DAT` ; la version 3 se lit encore).
- ✅ Menus au clavier (flèches ou ZQSD, Entrée, Échap) et au clic ; chaque frappe compte, répétitions comprises
  (`IN_STROKES`), même quand une touche est vue comme tenue.
- ✅ Guide d'installation sur un disque, seul ou en double démarrage (Linux, Windows, Mac), Secure Boot,
  puce T2, désinstallation : [INSTALLATION.md](INSTALLATION.md).
- ❌ `ExitBootServices` (prendre toute la machine) : écarté, voir la fin d'INSTALLATION.md (il faudrait écrire
  des pilotes USB, disque et FAT pour chaque matériel, sans rien gagner pour le jeu).
- Test QEMU : écran titre, pause, réglages, redémarrage, reprise, nouveau monde et extinction par les menus ;
  le nombre de blocs changés sauvegardés est retrouvé au redémarrage (le monde est tiré au hasard).

## Risques connus

- **Clavier** : pas d'événement « touche relâchée » en UEFI standard (voir phase 2).
- **Firmwares variés** : chaque PC a son UEFI ; tester sur plusieurs machines.
- **Performances** : tout repose sur le processeur ; la résolution interne et le multicœur sont les leviers.
- **Son** : aucun service UEFI ; demanderait un pilote HD Audio écrit à la main (hors plan pour l'instant).
