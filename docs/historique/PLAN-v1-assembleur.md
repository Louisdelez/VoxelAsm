# VoxelAsm — feuille de route

Jeu voxel original en assembleur x86-64 qui démarre seul (application UEFI) depuis une clé USB ou un SSD.
Rendu logiciel par le processeur. Chaque phase se termine par un programme qui démarre et montre quelque chose de nouveau.
Phases 0 à 12 : le jeu, qui s'appuie sur les services du firmware UEFI. Phases 13 à 19 : VoxelAsm devient le
système de la machine (ses propres pilotes, son installateur), comme un vrai OS.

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
- Premier test sur vraie machine depuis une clé USB (voir [DEMARRAGE.md](../DEMARRAGE.md)).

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
  puce T2, désinstallation : [INSTALLATION.md](../INSTALLATION.md).
- `ExitBootServices` (prendre toute la machine) : écarté à ce moment-là ; repris comme objectif des phases 13 à 19.
- Test QEMU : écran titre, pause, réglages, redémarrage, reprise, nouveau monde et extinction par les menus ;
  le nombre de blocs changés sauvegardés est retrouvé au redémarrage (le monde est tiré au hasard).

## Système : VoxelAsm devient l'OS de la machine

Objectif : on installe VoxelAsm sur un disque, on allume la machine, et c'est lui qui la fait marcher, sans
firmware derrière lui : il quitte les services de démarrage UEFI (`ExitBootServices`) et pilote lui-même le
processeur, la mémoire, le clavier, la souris, les disques, le son et le réseau.

### Principes
- **Le jeu ne change pas.** Le cœur du jeu (`src/game/`) garde la même interface avec la plateforme (`INPUT`,
  `FRAME`, `file_load`/`file_save`, `parallel_run`, `platform_alloc`…). Seule la couche du dessous change :
  un noyau (`src/kernel/`) et des pilotes (`src/drivers/`) remplacent les appels au firmware.
- **Deux modes.** *Mode firmware* : le fonctionnement actuel (phases 0 à 12). *Mode système* : le noyau et ses
  pilotes. Le choix se fait au démarrage, avant de quitter le firmware (après, on ne peut plus revenir) : le
  mode système n'est pris que si les pilotes trouvent ce qu'il faut (un clavier, le disque de démarrage).
  Jusqu'à la phase 16 il est à demander (réglage ou touche au démarrage) ; ensuite il devient le mode par défaut,
  le mode firmware restant le secours pour une machine mal reconnue.
- **Ce qu'on garde du firmware.** L'image de l'écran (le framebuffer du GOP) reste valable après
  `ExitBootServices` ; les services d'exécution UEFI (`ResetSystem`, `GetVariable`/`SetVariable`) restent
  utilisables : éteindre, redémarrer et créer l'entrée de démarrage sans interpréteur ACPI.
- **Matériel visé : les normes communes.** USB (contrôleur xHCI, claviers et souris HID, clés et disques USB),
  PS/2, NVMe, SATA (AHCI), Intel HD Audio, Ethernet Intel. Un seul pilote par norme couvre la plupart des PC.
- **Pas de pilote de carte graphique** : chaque fabricant et chaque génération diffèrent, sans norme commune.
  Le rendu reste fait par le processeur (phase 18 pour l'accélérer).
- **Tests.** QEMU sait imiter tout ce matériel (`-device qemu-xhci`, `usb-kbd`, `usb-mouse`, `usb-storage`,
  `nvme`, `ich9-ahci`, `intel-hda`, `e1000`…) : chaque pilote a son test automatique dans `make qemu-test`,
  ou un test à part. Le banc d'essai macOS continue de servir au jeu (mode firmware) ; il ne peut pas imiter
  les pilotes. Un essai sur vraie machine à la fin de chaque phase.

### Phase 13 — Prise de la machine (noyau) ✅ (vérifiée dans QEMU/OVMF ; vraie machine à faire)
Le jeu tourne en mode système dans QEMU, au clavier PS/2, sans sauvegarde à la fin de cette phase (les disques sont venus en phase 15).
Le mode système se demande pour l'instant avec un fichier `\VOXELASM\SYSTEME` sur le volume de démarrage
(son contenu ne compte pas) ; sans lui, rien ne change. Code dans `src/kernel/`.
- ✅ Avant de quitter le firmware : PS/2 présent, tables ACPI lues, tables du processeur et page de démarrage
  des cœurs (sous 640 Kio) réservées et remplies, cœurs du firmware arrêtés ; sinon le jeu reste en mode firmware
  et dit pourquoi.
- ✅ `ExitBootServices` juste après `GetMemoryMap` (quatre essais si la carte change entre-temps).
- ✅ Processeur : nos GDT, IDT (32 exceptions) et TSS par cœur (pile IST à part pour NMI, double faute, machine
  check) ; tables de pages à nous, mémoire = adresse physique, pages de 1 Gio (2 Mio sans elles), écran en
  *write-combining* par la PAT.
- ✅ Écran d'erreur : nom de l'exception, cœur, code d'erreur, CR2, RIP, RSP, RFLAGS et registres, à l'écran et
  sur le port série ; les autres cœurs sont arrêtés (NMI) ; Entrée ou Échap redémarre.
- ✅ Mémoire : tout est réservé avant de quitter le firmware (`game_init`), il n'en faut plus après. Un allocateur
  tiré de la carte de la mémoire viendra quand un pilote en aura besoin (phases 14–15).
- ✅ Temps : `rdtsc` calibré avant ; les attentes deviennent des boucles sur ce compteur.
- ✅ ACPI : MADT (cœurs actifs, APIC et x2APIC). FADT et MCFG viendront quand un pilote en aura besoin.
- ✅ Plusieurs cœurs : INIT-SIPI-SIPI, un cœur après l'autre, petit programme 16 → 32 → 64 bits sous 1 Mio ;
  ils reprennent `parallel_run` (pas plus de cœurs que le firmware n'en donnait : un contexte chacun).
  APIC local en xAPIC ou x2APIC, comme le firmware l'a laissé.
- ✅ Clavier PS/2 (i8042 sans interruptions, codes traduits) : appui et relâchement exacts ; touches du jeu par
  position (ZQSD sur AZERTY), caractères en QWERTY pour l'instant (choix en phase 14).
- ✅ Console sur le port série (COM1). Éteindre et redémarrer : `ResetSystem` ; secours : port 0xCF9. « Quitter
  vers le firmware » redémarre sur ses réglages (`OsIndications`) quand il le permet.
- ✅ Test `make qemu-test-systeme` : mode système, 4 cœurs, marche au clavier PS/2, menu pause, extinction ;
  une seconde image (`-DTEST_PANNE`) provoque une exception : écran d'erreur, puis redémarrage par Entrée.
  Passe aussi avec `SMP=1` et `ACCEL=tcg` (sans pages de 1 Gio).

### Phase 14 — Clavier et souris USB ✅ (vérifiée dans QEMU/OVMF ; vraie machine à faire)
Code dans `src/kernel/` : `pci.asm`, `usb.asm`, `keyboard.asm` (et la souris PS/2 dans `devices.asm`).
- ✅ PCI : parcours des 256 bus par les ports 0xCF8/0xCFC (présents sur tous les PC, suffisants pour les registres
  standards) ; barres d'adresses 32 et 64 bits, maître du bus, INTx coupé. Pas d'interruptions (ni MSI) : les
  événements sont lus à chaque image. MCFG viendra si un pilote a besoin des registres étendus.
- ✅ Pages des registres des périphériques sans cache (PAT), découpe des pages de 1 Gio à la demande.
- ✅ xHCI : reprise au firmware (*USB legacy*, SMI coupées), réinitialisation, pages de travail du contrôleur,
  anneaux de commandes, d'événements et de transferts ; ports réinitialisés, vitesses ; contrôleurs Intel 7/8 :
  ports repris à l'EHCI. Jusqu'à 4 contrôleurs.
- ✅ Énumération : emplacement, adresse, taille des paquets du point 0, descripteurs, configuration ; erreurs
  (STALL) rattrapées. Branchements et débranchements sur les ports du contrôleur suivis pendant le jeu.
- ✅ Concentrateurs USB 2 (alimentation, réinitialisation des ports, traducteurs de transactions pour les
  appareils lents derrière un concentrateur rapide), jusqu'à 5 niveaux. Un concentrateur USB 3 est laissé de
  côté : sa moitié USB 2, qui porte claviers et souris, est prise. Derrière un concentrateur, seuls les appareils
  présents au démarrage sont vus (le suivi viendra avec la lecture de ses changements).
- ✅ HID, protocole « boot » : claviers (rapports comparés : appui et relâchement exacts, modificateurs) et souris ;
  récepteurs sans fil à deux fonctions (clavier et souris) compris.
- ✅ **État réel des touches** pour le PS/2 et l'USB, plusieurs claviers à la fois ; répétition faite par le jeu
  pour l'USB (menus).
- ✅ Disposition du clavier dans les réglages : AZERTY (France), QWERTZ (Suisse), QWERTY (US) ; touches du jeu par
  position, caractères par disposition ; gardée dans la sauvegarde.
- ✅ Souris PS/2 (second port de l'i8042).
- ✅ L'écran d'erreur se ferme aussi au clavier USB (ou redémarre seul au bout d'une minute).
- ✅ Test `make qemu-test-systeme` : en PS/2 puis en USB seul (`i8042=off`, `qemu-xhci`, `usb-hub`, `usb-kbd`,
  `usb-mouse`) : marche, arrêt quand la touche est relâchée, regard à la souris (images comparées), un clavier
  branché puis débranché pendant le titre, extinction.

### Phase 15 — Disques et fichiers ✅ (vérifiée dans QEMU/OVMF ; vraie machine à faire)
Code dans `src/kernel/` : `disk.asm` (AHCI, NVMe, table des disques), `msc.asm` (clés USB), `fat.asm`
(partitions, FAT32), et la recherche des contrôleurs dans `pci.asm`.
- ✅ SATA (AHCI) : reprise au firmware (*BIOS handoff*), ports arrêtés puis relancés sur nos pages, disques
  identifiés (IDENTIFY, LBA 48 bits, secteurs de 512 ou 4096 octets) ; READ/WRITE DMA EXT, FLUSH CACHE EXT ;
  port relancé après une erreur.
- ✅ NVMe : contrôleur réinitialisé, file d'administration, premier espace de noms actif identifié, une file
  d'entrées-sorties ; READ, WRITE (liste PRP au-delà de deux pages), FLUSH.
- ✅ Clés et disques USB (*mass storage*, Bulk-Only + SCSI : INQUIRY, TEST UNIT READY, READ CAPACITY, READ (10),
  WRITE (10), SYNCHRONIZE CACHE), en USB 2 et USB 3 ; STALL et erreurs de transport rattrapés (remise à zéro
  Bulk-Only) ; clé débranchée : disque retiré, volume cherché de nouveau à la sauvegarde suivante.
- ✅ Disque de démarrage retrouvé par une **marque** : 16 octets tirés au hasard, écrits par le firmware dans
  `\VOXELASM\DISQUE.ID` juste avant de partir ; après, le jeu cherche le volume FAT32 qui porte ce fichier avec
  ces octets (quel que soit le chemin matériel).
- ✅ Tables de partitions GPT et MBR, et volumes FAT32 sans table.
- ✅ FAT32 à nous, lecture et écriture : chemins en noms courts (8.3), chaînes de clusters, entrées de dossier
  (créées, ou un cluster ajouté au dossier plein), FSInfo tenu à jour, date et heure de l'horloge CMOS. **Ordre
  prudent** : données dans des clusters libres, puis la FAT (toutes ses copies), puis l'entrée du dossier, puis
  l'ancienne chaîne libérée, puis le cache du disque vidé ; une coupure laisse l'ancien fichier ou le nouveau.
- ✅ `file_load`/`file_save` inchangés pour le jeu : sauvegarde, sauvegarde automatique et reprise en mode système.
- ✅ Test `make qemu-test-systeme` : partie sauvegardée en mode système sur un disque SATA (MBR), NVMe (GPT) et une
  clé USB, reprise au démarrage suivant (fichiers relus par le firmware), sauvegardée de nouveau, puis l'image
  vérifiée par `fsck_msdos`. Essayé aussi à la main avec des clusters de 16 Kio (images de 1 Gio).
- Pas encore : secteurs de 4096 octets essayés seulement en lecture de code (QEMU les donne, mais l'image de test
  devrait être formatée pour eux) ; exFAT (clés de plus de 32 Go formatées ainsi) non géré : FAT32 seulement.

### Phase 16 — Installateur, mode système par défaut ⬜
- Mode système par défaut ; mode firmware en secours (automatique si un pilote manque, ou touche au démarrage).
- Menu « Installer » (depuis la clé USB) : liste des disques (modèle, taille), puis
  - **disque entier** : nouvelle table GPT, partition EFI FAT32 avec le jeu (`\EFI\BOOT\BOOTX64.EFI`) et ses
    sauvegardes, après une confirmation explicite (tout le disque est effacé) ;
  - **à côté d'un système** : le jeu copié dans la partition EFI existante (`\EFI\VOXELASM\`), sans toucher
    aux autres partitions (aucun redimensionnement).
- Entrée de démarrage « VoxelAsm » créée par `SetVariable` (`Boot####`, `BootOrder`).
- Test QEMU : installation sur un disque NVMe vierge, puis démarrage depuis ce disque sans la clé.

### Phase 17 — Son ⬜
- Pilote Intel HD Audio : CORB/RIRB, découverte du codec (chemin broche de sortie ← DAC), flux, liste de
  tampons (BDL), 48 kHz 16 bits stéréo.
- Mélangeur logiciel : plusieurs sons à la fois, volume, atténuation avec la distance, gauche/droite.
- Sons originaux calculés par le jeu au démarrage (comme les textures) : pas selon le sol, blocs cassés et posés,
  eau, ambiance du jour et de la nuit, menus.
- Réglage du volume.
- Test QEMU : `intel-hda` + `hda-output` enregistré dans un fichier WAV (`-audiodev wav`), vérifié non muet aux
  moments attendus.

### Phase 18 — Performances ⬜
- Tramage en AVX2 (8 pixels à la fois) si le processeur l'a (CPUID), SSE sinon.
- Écran en write-combining (phase 13) et copie de l'image partagée entre les cœurs.
- Résolution interne au choix dans les réglages (640×360, 960×540, 1280×720).
- Mesures avant/après dans QEMU et sur vraie machine.

### Phase 19 — Réseau et multijoueur (option) ⬜
- Cartes Ethernet Intel e1000/e1000e (QEMU et beaucoup de PC), puis Realtek RTL8111/8168 (très répandue).
- Ethernet, ARP, IPv4, UDP, DHCP.
- Multijoueur en réseau local entre machines VoxelAsm : partie trouvée par diffusion, héberger ou rejoindre,
  joueurs et blocs changés partagés.
- Test : deux QEMU reliés par un réseau virtuel (`-netdev socket`).

### Hors plan
- Pilotes de carte graphique (Intel, AMD, NVIDIA) : propres à chaque fabricant et génération.
- Wi-Fi, Bluetooth.
- Pavés tactiles I2C-HID de nombreux portables récents (une souris USB marchera).
- Veille (ACPI S3) et batterie : demanderaient un interpréteur AML.

## Risques connus

- **Clavier** : pas d'événement « touche relâchée » en UEFI standard (voir phase 2) ; réglé en mode système
  (phase 14).
- **Matériel varié (mode système)** : chaque PC a ses particularités (contrôleurs, firmware qui ne rend pas
  l'USB, tables ACPI fausses) ; le mode firmware reste le secours, et chaque phase finit par un essai sur
  vraie machine.
- **Firmwares variés** : chaque PC a son UEFI ; tester sur plusieurs machines.
- **Performances** : tout repose sur le processeur ; la résolution interne et le multicœur sont les leviers.
- **Son** : aucun service UEFI ; pilote HD Audio écrit à la main en phase 17.
