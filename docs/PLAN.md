# Feuille de route — un vrai système d'exploitation, qui est un monde de blocs

> Version 2 du plan (décembre 2026). La version 1 (le jeu en assembleur, phases 0 à 19, dont 0 à 15 faites)
> est gardée dans [historique/PLAN-v1-assembleur.md](historique/PLAN-v1-assembleur.md).

Légende : ✅ fait · 🚧 en cours · ⬜ à faire

## La vision

> **Un OS vivant, en 3D, qu'on utilise en y jouant.** On vit dans son ordinateur comme dans le monde réel :
> on écrit à son pupitre, on range ses documents dans ses coffres, on allume une machine pour lancer un
> programme, on reçoit ses messages par un messager, on éteint en allant se coucher. Le monde vit sans nous
> (jour et nuit, météo, créatures, plantes), et plus la base grandit, plus l'ordinateur nous ressemble.

**Le jeu est l'OS.** Sur un PC classique, Windows est l'OS : c'est lui qui démarre, et c'est lui qui lance
Word, un jeu ou un navigateur. Ici, c'est le monde de blocs qui démarre sur la machine nue, et c'est **lui qui
lance les programmes** :

```
Windows :   matériel → Windows → Word, jeux, navigateur…
Ici :       matériel → le monde de blocs (l'OS) → traitement de texte, navigateur, autres programmes…
```

Rien n'existe au-dessus ni à côté du monde : il n'y a pas de bureau d'où on lancerait le jeu, puisque le jeu
est le système.

On allume l'ordinateur et on **apparaît dans son monde**. Il n'y a ni bureau, ni fenêtres, ni explorateur de
fichiers : le monde de blocs, en survie, *est* le système. On y construit sa base ; ses documents sont des
objets rangés dans des coffres, ses programmes des machines qu'on fabrique et qu'on pose. On éteint la machine
en allant se coucher. On vit dans son OS.

C'est un **vrai système d'exploitation**, pas un jeu qui en imite un. Tout ce qu'on fait avec un OS doit être
possible : gérer ses fichiers, faire tourner des programmes (plusieurs à la fois, isolés les uns des autres),
brancher ses clés et ses disques, aller sur le réseau et sur Internet, écouter de la musique, voir des images et
des vidéos, écrire, programmer et compiler, imprimer, faire tourner d'autres systèmes dans des machines
virtuelles, gérer plusieurs comptes, se protéger. Et **plus** : le monde en trois dimensions devient l'interface,
des circuits construits dans le jeu automatisent le système, on travaille à plusieurs dans le même monde, on
revisite son monde tel qu'il était à une date passée.

Le jeu reste **original** : du genre « survie et construction en blocs », pas la copie d'un jeu existant. Les noms,
blocs, créatures, recettes, textures, sons et l'interface sont créés pour ce projet ; rien n'est repris d'un
autre jeu.

### Le système, vu depuis le monde

| Dans un OS classique | Dans le monde |
|---|---|
| Bureau, session | Sa base et son monde ; on réapparaît à son lit |
| Dossier | Un coffre étiqueté ; des coffres reliés forment une arborescence (une pièce = un projet) |
| Fichier texte, image, son, vidéo | Un **carnet**, une **toile** (accrochable au mur), un **cristal sonore**, une **bobine** |
| Autres fichiers | Une **boîte scellée** (gardée telle quelle, ouverte par le programme qui la comprend) |
| Programme, application | Lancé par le monde : une **machine** fabriquée et posée, avec son écran dans le monde (ou en plein écran) ; elle tourne en vrai processus |
| Terminal | La **console**, une machine (avec un vrai interpréteur de commandes) |
| Gestionnaire de tâches | La salle des machines : chaque programme en marche est visible, on le coupe pour l'arrêter |
| Recherche | Un **index** qui trouve un objet par son nom ou son contenu et montre son coffre |
| Corbeille | Un **incinérateur** qui garde 30 jours ce qu'on y jette |
| Clé USB, disque externe | Un **quai d'échange** : la clé devient un coffre, ses fichiers des objets |
| Réseau, Internet | Une **antenne** ; amis invités dans son monde, boîte aux lettres |
| Navigateur web | Une machine (d'abord par une machine virtuelle, voir plus bas) |
| Machine virtuelle | Un **caisson** : un autre système (Linux, Windows…) tourne sur son écran |
| Automatisation, tâches planifiées | Des **circuits** (énergie, logique, capteurs) reliés aux machines et aux coffres |
| Imprimante | Une **presse** reliée à l'imprimante (réseau ou USB) |
| Comptes utilisateurs | Les joueurs, chacun avec son mot de passe, sa maison et ses coffres privés |
| Notifications | Un messager ou une cloche dans la base |
| Réglages | Un pupitre système, et le menu pause |
| Veille, extinction | Se coucher dans son lit |
| Sauvegarde, restauration | Automatiques ; une **horloge du temps** pour revoir ou restaurer son monde à une date passée |

### Les règles qui en font un OS

0. **Le monde est le cœur du système.** Il n'existe aucune autre interface : ni bureau, ni fenêtres, ni
   explorateur de fichiers, ni écran de connexion hors du monde. Tout ce que fait le système a une place dans le
   monde (un bloc, un objet, une machine, une créature, un son). Les fichiers n'existent pas « à côté » du monde :
   un document **est** un objet du monde, et l'endroit où il est rangé (quel coffre, dans quelle pièce) est son
   chemin. Le noyau et les pilotes, invisibles, ne servent qu'à faire vivre le monde ; les programmes ne
   s'affichent que sur des écrans posés dans le monde.
1. **Les données d'abord.** La survie ne détruit jamais un document : carnets, toiles, cristaux, bobines et
   boîtes ne brûlent pas, ne disparaissent pas, ne sont pas volés. Les coffres de documents résistent aux
   créatures et aux explosions. À la mort, on perd ses outils et ses ressources, jamais ses documents.
2. **Trois modes, au choix à tout moment** : survie, paisible et création. Celui qui veut juste travailler n'est
   jamais bloqué par le jeu.
3. **De vrais programmes** : chaque machine est un processus isolé (sa mémoire, ses droits) ; un programme qui
   plante ne fait pas tomber le monde.
4. **Rien ne bloque l'avenir** : accès complet au matériel (virtualisation, nouvelles instructions, nouveaux
   pilotes), interfaces internes documentées, formats ouverts pour les données.
5. **Le monde reste fluide** : 60 images/s visées, même quand des programmes tournent.
6. **Autonome et isolé** : le système ne dépend de rien d'autre sur la machine ; pendant le développement, tout
   reste dans le dossier du projet (voir `CLAUDE.md`).

## Choix techniques

### Langages
- **Rust** (`no_std`), langage principal : noyau, pilotes, moteur du monde, services. Aussi bas niveau que le C
  (accès direct à la mémoire et au matériel, `unsafe`, mise en mémoire exacte des structures), avec la sécurité
  de la mémoire vérifiée à la compilation, et sans ramasse-miettes.
- **Assembleur** (dans Rust, `asm!`/`global_asm!`) : partout où c'est obligatoire (interruptions, changement de
  tâche, démarrage des cœurs, instructions de virtualisation, compilation des circuits en code machine) et pour
  les boucles du rendu que le compilateur ne fait pas assez bien.
- **C** : seulement pour reprendre une bibliothèque qui n'a pas d'équivalent ; le système fournit une
  bibliothèque C pour les programmes qui en ont besoin.
- **Programmes** : en **natif** (processus en mode utilisateur, écrits en Rust, C, Zig, C++… pour notre système)
  ou en **WebAssembly** (portables, dans un bac à sable plus strict, de tout langage qui en produit).

### Outils, toujours dans le dossier du projet
- `tools/fetch-rust.sh` installe une version fixée de Rust **dans `tools/rust/`** (`RUSTUP_HOME` et `CARGO_HOME`
  y pointent, seulement pour les commandes du projet). Rien n'est installé dans le système.
- Bibliothèques Rust copiées dans `vendor/` (`cargo vendor`) : construction sans réseau, chaque bibliothèque relue
  avant d'entrer, et peu nombreuses (`uefi`, `x86_64`, `acpi`/`aml`, `smoltcp`…).
- QEMU + OVMF (`tools/qemu/`) restent le banc d'essai : tests automatiques repris, VT-x imbriqué pour la
  virtualisation. `cargo test` vérifie sur le Mac la logique (monde, lumière, physique, stockage, circuits).

### Architecture
- **Chargeur UEFI** (`x86_64-unknown-uefi`) : lit le noyau, prépare mémoire et écran, quitte le firmware, saute au
  noyau. Le firmware ne sert plus qu'au démarrage.
- **Noyau** (`x86_64-unknown-none`) = le monde + les pilotes : vraies interruptions (APIC, IOAPIC, MSI),
  ordonnanceur préemptif sur tous les cœurs, mémoire virtuelle, **programmes lancés par le monde** en mode
  utilisateur (anneau 3), avec des appels système vers le monde.
- **Le monde est le noyau** : le moteur du monde (rendu, génération, physique, survie) fait partie du noyau,
  avec les pilotes ; c'est lui qui démarre la machine, gère la mémoire et les cœurs, et **lance les
  programmes** (chacun dans son processus isolé : s'il plante, le monde continue). Il leur donne l'écran
  (sur un écran posé dans le monde, ou en plein écran), le clavier et la souris. Le magasin du monde est le seul
  stockage : les documents sont des objets du monde.
- **Rendu logiciel** multicœur avec AVX2, puis accélération graphique là où un pilote existe (`virtio-gpu`,
  Intel).
- **Stockage** : le **magasin du monde**, un format à nous, transactionnel, avec sommes de contrôle et
  instantanés (l'horloge du temps). FAT32 et d'autres formats pour les clés et disques d'échange.

### Ce que devient la version 1
Le code assembleur reste dans l'historique git (étiquette `v1-assembleur`) et démarre toujours. Il sert de
référence pour les pilotes déjà au point (xHCI, AHCI, NVMe, FAT32, SMP) et pour le rendu. Le nom du projet
(« VoxelAsm ») pourra changer avec ce passage.

## Les phases

Chaque phase se termine par un système qui **démarre** et **montre quelque chose de nouveau**, un test automatique
dans QEMU, et un essai sur au moins une vraie machine.

### Socle

#### Phase A — Fondations Rust ✅
- `tools/fetch-rust.sh` : Rust 1.100.1 installé dans `tools/rust/` à partir des archives officielles, dont les
  empreintes viennent d'un manifeste à l'empreinte fixée ; ni rustup ni dossier personnel. Espace de travail
  Cargo sans aucune bibliothèque extérieure (`demarrage`, `chargeur`, `noyau`) ; `Makefile` comme point d'entrée.
- Chargeur UEFI en Rust (structures de l'UEFI écrites à la main) : lit `\VOXELASM\NOYAU.ELF` et les options,
  copie le noyau, construit les tables des pages (mémoire vue à l'identique en pages de 1 Gio ou 2 Mio jusqu'au
  bout de la carte de la mémoire et de l'écran ; noyau à `0xFFFFFFFF80000000` en pages de 4 Kio), relève l'écran,
  l'ACPI et la fréquence du processeur, quitte le firmware et saute au noyau.
- Noyau minimal : GDT et IDT à lui, port série, texte à l'écran (police de la version 1), écran d'erreur pour les
  exceptions et les paniques.
- La version 1 passe dans `v1/` (toujours construite et testée : `make v1`, `make v1-qemu-test…`) ; étiquette
  git `v1-assembleur`.
- `make qemu-test` : démarrage sur q35, sur l'ancienne machine pc et avec 6 Gio, écran d'erreur (exception et
  panique) ; 35/35 avec hvf, un cœur et TCG. Essai sur vraie machine : à faire.
- Constat pour la phase E : la cible du noyau (`x86_64-unknown-none`) calcule les flottants sans SSE, et Rust
  refuse d'y activer SSE ou AVX, même fonction par fonction. Le noyau reste ainsi (pas d'état SIMD à sauver à
  chaque interruption) ; le moteur du monde, qui a besoin de SIMD, sera compilé à part pour une cible qui le
  permet et chargé par le noyau avec les mêmes droits, l'état SIMD sauvé à chaque changement de tâche.

#### Phase B — Noyau ✅
- Mémoire : cadres physiques (table de bits, mémoire basse gardée pour ce qui en a besoin), tables des pages du
  noyau (toute la mémoire vue en haut, code en lecture et exécution seules, données non exécutables, piles avec
  page de garde, périphériques sans cache, écran en *write-combining* grâce au PAT), tas du noyau (`alloc`).
- Interruptions : IDT à 256 entrées, piles de secours (double faute, NMI, erreur de la machine), APIC local
  (x2APIC si présent), IOAPIC, ancien PIC coupé ; TSC étalonné sur la minuterie ACPI (ou l'HPET), minuterie de
  l'APIC à 1000 Hz sur chaque cœur.
- Cœurs : tous démarrés (trampoline 16 → 32 → 64 bits), GDT, TSS et données propres à chaque cœur ;
  ordonnanceur préemptif (une file partagée, tranches de 4 ms, sommeil, tâche d'attente par cœur), verrous qui
  coupent les interruptions.
- ACPI : RSDT/XSDT, MADT, FADT, HPET, `\_S5` ; extinction (S5), redémarrage (registre de la FADT, 0xCF9, clavier,
  firmware), bouton d'alimentation (SCI) ; l'écran d'erreur arrête les autres cœurs (NMI).
- `make qemu-test` : 53/53 avec hvf, TCG et un seul cœur (q35, pc, 6 Gio ; extinction, redémarrage, bouton ;
  exception, panique, écriture dans le code, débordement de pile). Essayé aussi sur 16 cœurs. Vraie machine : à faire.
- Reporté : interpréteur AML complet (avec les pilotes qui en ont besoin, phase C ou plus tard), MSI/MSI-X
  (phase C, avec PCI Express), `async` (quand les pilotes en auront l'usage).

#### Phase C — Pilotes de base (reprise de la v1, avec interruptions) ✅
- PCI et PCI Express (table MCFG, sinon ports 0xCF8), zones de registres, interruptions par message (MSI-X ou
  MSI) ; l'ordonnanceur gagne un signal d'attente (une tâche dort jusqu'à la fin de sa commande) et un verrou
  pour les tâches ; les tâches réveillées passent avant celles qui calculent.
- Entrées : une file commune pour tous les claviers et souris ; dispositions AZERTY (France), QWERTZ (Suisse),
  QWERTY (États-Unis) avec Maj, AltGr et verrouillage des majuscules. Clavier et souris PS/2 (molette) avec
  interruptions ; horloge de la machine (date et heure).
- Disques : SATA (AHCI) et NVMe avec interruptions, clés et disques USB (Bulk-Only, SCSI) ; partitions GPT et MBR ;
  FAT32 en lecture et écriture (noms longs, dossiers, suppression, ordre d'écriture prudent contre les coupures).
  Le chargeur transmet la partition de démarrage (chemin UEFI) : le noyau retrouve son volume.
- USB (xHCI) : reprise au firmware, ports Intel passés au xHCI, claviers et souris (protocole « boot ») servis
  depuis l'interruption, concentrateurs USB 2 (appareils lents derrière eux), branchement et retrait à chaud
  partout (les concentrateurs sont interrogés quatre fois par seconde).
- `make qemu-test` : 88/88 avec hvf, TCG et un seul cœur (q35 avec NVMe, clé USB 3, concentrateur, clavier et
  souris USB, clé branchée puis retirée ; pc avec PS/2 ; fichiers écrits sur trois disques, relus au démarrage
  suivant et vérifiés par `fsck_msdos`). Vraie machine : à faire.
- Reporté : concentrateurs USB 3 (leur moitié USB 2 sert), répétition des touches USB (avec l'interface),
  exFAT, disques IDE (anciennes machines en mode IDE), partitions étendues du MBR, touches mortes.

#### Phase D — Processus et programmes ✅
- Mode utilisateur (anneau 3) : GDT et TSS par cœur, entrée par `syscall`, sortie par `iretq` ; un espace mémoire
  par processus (la moitié basse est à lui, la moitié haute est le noyau, commune à tous) ; quand une zone est
  retirée, les autres cœurs oublient ses traductions (interruption entre cœurs).
- Appels système (contrat dans `appels/`, 33 appels) ; fils d'exécution répartis sur tous les cœurs (registres
  flottants sauvés à chaque changement de tâche) ; attente sur une adresse (verrous et conditions des
  programmes) ; signaux : gestionnaires, masque pendant le gestionnaire, fautes rattrapables, registres
  flottants rendus intacts ; une faute non rattrapée arrête le processus (code 128 + signal), les autres
  continuent.
- Chargeur ELF (exécutables statiques à 0x400000), arguments, objets hérités (entrée, sortie, erreurs, canaux…).
- Bibliothèque Rust `programmes/voxel` (allocation, `print!`, fils et verrous, canaux, mémoire partagée,
  signaux, fichiers) et bibliothèque C `programmes/libc` (stdio avec `printf` complet, stdlib, string, ctype,
  pthread, signal, unistd, fcntl, time), compilée par le clang de Xcode et liée par le `rust-lld` de Rust.
- Canaux (messages de 64 Kio au plus), mémoire partagée, droits par processus (lire, écrire, lancer, signaux) :
  un enfant n'a jamais plus de droits que son parent.
- Les programmes d'essai (`\VOXELASM\PROGRAMMES`) tournent au démarrage : calcul en quatre fils, fautes de toutes
  sortes, fichiers, canaux, mémoire partagée, signaux et droits, programme en C avec pthreads et signaux.
- Corrigé en chemin (ordonnanceur) : la tâche courante est lue en une seule instruction relative à GS ; lue en
  deux temps, une tâche déplacée entre les deux lectures prenait celle de son ancien cœur (rare, surtout quand
  la machine hôte est chargée).
- `make qemu-test` : 116/116 avec hvf, TCG et un seul cœur (28 vérifications nouvelles sur les programmes, au
  démarrage q35 et avec 6 Gio). Vraie machine : à faire.
- Reporté : bibliothèques partagées et `fork`/`exec` (on lance un programme neuf), entrée clavier des programmes
  (avec l'interface), pages à la demande et code partagé entre processus, flottants matériels pour les programmes
  Rust (la cible `x86_64-unknown-none` calcule les flottants en logiciel ; les programmes C utilisent SSE).

### Le monde

#### Phase E — Moteur du monde en Rust ✅
- Monde, génération, lumière, physique, rendu logiciel multicœur et SIMD, ciel, eau ; résolution réglable ;
  au moins aussi rapide que la v1.
- Le moteur (`monde/`) est compilé à part, pour une cible dont `core` utilise SSE (`x86_64-unknown-linux-musl`,
  rien de Linux n'est utilisé), en ELF statique placé à −1 Gio. Le chargeur UEFI le lit avec le noyau (il ne
  dépend donc d'aucun pilote de disque) ; le noyau le projette avec ses droits, pages protégées selon les
  segments, et le lance dans une tâche dont les registres SSE sont sauvés. Contrat dans `services/` : journal,
  panne, mémoire, temps, tâches, attente sur une adresse, entrées, écran.
- Repris de la v1, mêmes formules (même monde pour une même graine) : colonnes de 16 × 64 × 16 blocs dans une
  fenêtre de 32 × 32 autour du joueur, relief, biomes, eau, grottes, minerais, arbres ; textures calculées au
  démarrage ; lumière du ciel et des torches (propagation sur 3 × 3 colonnes), coins lissés et ombrés ; maillage
  glouton ; tramage avec profondeur, perspective juste, brouillard, eau transparente, ciel en dégradé, soleil et
  lune, jour et nuit ; joueur (marche, saut, nage, vol, collisions), visée, casser et poser ; barre de blocs,
  réticule, contour du bloc visé, informations (F3), aide (Échap).
- Une tâche par cœur (équipe) : génération et maillage des colonnes, bandes de l'image, copie à l'écran.
  Résolution réglable (F5, F6) : 240 lignes à celle de l'écran, la largeur suit la forme de l'écran.
- Vitesse (QEMU, hvf, 4 cœurs, distance 6) : 58 images/s (plafond de 60) en 576 × 360, dessin 8 ms ; encore
  58 images/s en 1280 × 800 (pleine résolution), dessin 13 ms. La v1 : 59 images/s en 640 × 360.
- SIMD : SSE2 (calcul flottant et ce que le compilateur vectorise) ; AVX2 attendra que le noyau sauve l'état
  étendu (`xsave`).
- `make monde-test` : la logique vérifiée sur le Mac (calcul, bruit, génération, maillage et lumière, joueur,
  une image entière). `make qemu-test` : 131/131 avec hvf, TCG et un seul cœur (15 vérifications nouvelles :
  monde chargé, généré et dessiné sur q35, pc et 6 Gio ; bloc posé puis cassé à la souris USB, cassé au clavier
  PS/2). Sur un seul cœur : encore 58 images/s, dessin 13 ms. Vraie machine : à faire.
- Reporté : réglages et écran titre, eau qui coule.

#### Phase F — Magasin du monde ✅
- Partition à nous, format transactionnel, sommes de contrôle, instantanés, enregistrement continu (plus de
  « sauvegarder ») ; tests de coupure de courant.
- `magasin/` : une bibliothèque `no_std` (clés → valeurs), utilisée par le noyau et vérifiée sur le Mac.
  Blocs de 4096 octets ; deux entêtes qui alternent (la génération valide la plus haute gagne) ; le reste est un
  journal circulaire de transactions (tout ou rien) : entête de 64 octets, opérations, CRC-32C sur le tout. Une
  écriture n'est validée qu'une fois sur le disque (vidage du cache du disque). À l'ouverture, le journal est
  relu depuis le début donné par l'entête, jusqu'à la première transaction absente, déchirée ou d'un autre
  magasin ; l'index (clé → versions) est en mémoire. Instantanés nommés (on relit une clé telle qu'elle était,
  on revient en arrière) ; nettoyage qui recopie ce qui vit encore en tête du journal, puis avance le début
  dans l'entête, sans jamais prendre plus de place qu'il n'en rend. Une réserve garde de quoi retirer un
  instantané quand le magasin est plein.
- Partition : type MBR `0x7F` ou GPT `87febcf9-4b6e-4ad0-acbe-800c2a7d7970`. Le noyau ouvre la première qu'il
  trouve (SATA, NVMe, USB), ne prépare qu'une partition dont les deux premiers blocs sont vides, et la sert au
  monde (services : lire, écrire une transaction, lister des clés, instantané, état). `make image` : MBR,
  partition 1 FAT32 (le système), partition 2 magasin (256 Mio par défaut, `tools/image.py`).
- Le monde : graine, partie (joueur, heure, réglages) et blocs changés par colonne. Repris au démarrage (même
  monde, bloc posé toujours là), un instantané à chaque démarrage (les 8 derniers restent), puis enregistré en
  continu, au plus une fois par seconde, par une tâche à part (la boucle du jeu n'attend jamais le disque). F3
  montre l'état du magasin. Sans magasin (clé FAT32 copiée à la main), le monde tourne sans rien enregistrer.
- `make magasin-test` : formats, nettoyage sur la durée (5000 écritures sur 160 blocs), et des milliers de
  coupures simulées (chaque écriture en attente gardée, perdue ou déchirée par secteurs de 512 octets), le
  contenu comparé à chaque fois à un modèle ; `MAGASIN_LONG=1` : 300 graines sur des disques de 64 à 304 blocs.
- `make qemu-test` : 156/156 (25 vérifications nouvelles) : magasin préparé sur la clé de démarrage ; 6
  coupures (QEMU tué net) pendant des écritures sans fin, aucune transaction validée perdue, contenu cohérent ;
  partie reprise après une coupure ; sans disque lisible (pc), le monde tourne sans magasin. Ouverture d'un
  journal de 17 Mio : 0,3 s (lecture anticipée de 64 blocs). Aussi 156/156 sur un seul cœur. Vraie machine :
  à faire.
- Reporté : revenir à un instantané depuis le monde (phase H, avec l'interface), plusieurs mondes.

#### Phase G — Survie ✅
- Inventaire, fabrication (recettes originales), outils, minerais ; santé, faim ; jour et nuit ; créatures
  originales ; coffres, lit, portes ; modes survie, paisible, création ; « les données d'abord ».
- Objets (`monde/src/objets.rs`) : les blocs, et bâton, éclat sombre, lingot de fer, éclat de cristal, viande
  crue et grillée, fruit de cime, porte ; outils pioche, hache, pelle et lame, en bois, pierre, fer et cristal
  (usure, vitesse, dégâts). Chaque bloc a sa dureté et son outil ; la pierre et les minerais ne donnent rien sans
  pioche (le cristal veut une pioche de fer). Icônes dessinées par le programme, comme les textures.
- Sac de 36 cases (les 9 premières font la barre), piles, coffres de 27 cases. Tab : le sac et la liste des
  recettes (25, originales) ; celles de l'établi et du fourneau demandent l'un ou l'autre à moins de 4 blocs (ou
  un clic droit dessus). Souris : prendre, poser, partager une pile ; 1 à 9 : vers la barre.
- Casser se fait en gardant le bouton, avec une barre d'avancement ; ce qui est cassé va droit dans le sac.
- Vie (20), satiété (20, baisse avec l'effort ; à 16 et plus la vie revient), air sous l'eau (12 s) ; chute
  au-delà de 3,5 blocs, noyade, faim, coups. À terre : tout ce qu'on porte reste sur place dans une sacoche
  (bloc qu'on ouvre comme un coffre et qui s'en va une fois vidée) ; on revient à sa couchette ou au départ.
  « Les données d'abord » : un coffre plein ne se casse pas.
- Créatures (`monde/src/creatures.rs`) : le trotteur (paisible, sur l'herbe, donne de la viande) et le rôdeur
  (la nuit et dans le noir loin des torches, poursuit et frappe, se dissipe au soleil, donne parfois un éclat
  sombre). Corps de boîtes texturées, dessinées par le tramage comme les portes ; pas enregistrées.
- Couchette (point de retour ; la nuit passe), portes à deux blocs qui s'ouvrent au clic droit, établi,
  fourneau, coffre.
- Modes (F4) : survie ; paisible (pas de faim ni de rôdeurs, la vie revient vite) ; création (rien ne s'use ni
  ne se consomme, on casse d'un coup, on vole, catalogue de tous les objets à la place des recettes).
- Magasin : `monde/joueur` (mode, couchette, vie, sac) et `monde/coffres/X,Y,Z`, dans les mêmes transactions
  que les blocs.
- `make qemu-test` : 161/161 (5 vérifications nouvelles : partie neuve en survie, sol creusé à la main et
  ramassé, créatures suivies, mode repris après une coupure ; les essais de blocs passent en création).
  Récolte, fabrication (planches, bâtons, établi), pose d'un établi, nuit, rôdeurs, mort et sacoche vérifiés
  à la main dans QEMU. Vraie machine : à faire.
- Reporté : objets lâchés par terre, cultures, combats plus riches (armure, arcs), sons (phase I).

#### Phase H — Le monde devient le bureau ✅
- Documents en objets (carnet, toile, cristal sonore, bobine, boîte scellée) ; coffres-dossiers étiquetés et
  reliés ; index, incinérateur, quai d'échange (clé USB ↔ coffre).
- Écrans dans le monde : une machine affiche son image sur un bloc ; on s'en approche et clavier et souris vont
  au programme.
- Documents (`monde/src/documents.rs`, `monde/src/bureau.rs`) : un document est un objet unique (une pile porte
  son numéro) ; sa fiche (`docs/N` : genre, nom, taille, dates) et son contenu (`docs/N/K`, morceaux de 512 Kio,
  écrits avant la fiche) sont dans le magasin. Le genre vient de l'extension : texte → carnet, image → toile,
  son → cristal sonore, vidéo → bobine, le reste → boîte scellée. Carnets (recette : feuillage et planches) :
  clic droit en main pour les écrire (16 Kio, enregistrés avec le reste à la fermeture ; leur nom est leur
  première ligne).
- Coffres-dossiers : clic sur le titre d'un coffre pour le nommer ; une ficelle (recette : feuillage) relie un
  coffre au coffre qui le contient, et le chemin s'affiche (`/Projets/Notes`) ; pas de boucle possible
  (`monde/etiquettes/X,Y,Z`).
- Index (bloc) : recherche dans les noms et le texte des carnets, sans casse ni accents ; un résultat montre son
  coffre : contour à travers les murs et distance, jusqu'à ce qu'on y soit.
- Incinérateur (bloc) : ce qu'on y met brûle, sauf un document, gardé 30 jours (date de la machine) et qu'on
  peut reprendre ; ensuite il est effacé du magasin (`monde/corbeille`).
- Quai d'échange (bloc) : la première clé branchée (pas celle de démarrage), ses dossiers et fichiers ; un clic
  fait entrer une copie d'un fichier dans le monde (jusqu'à 32 Mio) ; un document posé dessus part en copie sur
  la clé. Lectures, écritures et listes par une tâche à part (`monde/src/travaux.rs`) : la boucle du jeu
  n'attend jamais un disque.
- Écrans (bloc, `monde/src/bureau.rs`) : posé, il propose les programmes de `\VOXELASM\PROGRAMMES` ; le
  programme demande une image (appel `ECRAN`, mémoire partagée avec le monde, jusqu'à 1280×800), la montre
  (`MONTRER`) et lit clavier et souris (`ENTREE`, avec délai). L'image va sur la face tournée vers celui qui a
  posé l'écran (tramée comme un panneau texturé, tuiles de 16×16) ; clic droit : l'écran est pris en main, son
  image en grand et un curseur, clavier et souris vont au programme, Échap le lâche. Casser l'écran arrête le
  programme ; au démarrage, chaque écran relance le sien (`monde/ecrans/X,Y,Z`). Premier programme : l'ardoise
  (`programmes/ardoise`, texte au clavier, craies à la souris, heure de la machine), avec `voxel::ecran`.
- « Les données d'abord » : à terre, les documents restent dans le sac ; le reste part dans la sacoche.
- Services du monde (`VOXMOND3`) : options, date, volumes, dossiers et fichiers, programmes (lancer, arrêter,
  état, image, entrée). Appels (version 2) : `ECRAN`, `MONTRER`, `ENTREE`.
- `make qemu-test` : 179/179 (18 vérifications nouvelles, option `test-bureau` sur une clé USB de quatre
  fichiers : carnet écrit, coffres nommés et reliés, index, incinérateur, texte, image et gros fichier entrés,
  carnet copié sur la clé et relu par `tools/fat-lire.py` puis `fsck_msdos`, ardoise lancée sur un écran, clavier
  et souris donnés, tout repris au démarrage suivant et le programme relancé). Quai, éditeur de carnet et écran
  pris en main vérifiés à la main dans QEMU. Vraie machine : à faire.
- Reporté : revenir à un instantané depuis le monde, ouvrir une toile ou un cristal sonore dans un programme
  (phase I), plusieurs écrans pour un programme, son des programmes.

### Les programmes

#### Phase I — Son et médias ✅
- Intel HD Audio, `virtio-sound`, mélangeur, son en 3D ; sons originaux du jeu.
- Formats : WAV, FLAC, MP3, Ogg ; images PNG, JPEG ; vidéo (décodage logiciel d'un premier format).
- Pilotes (`noyau/src/son.rs`, `noyau/src/virtio.rs`) : Intel HD Audio (codecs parcourus, chemin réglé de
  chaque sortie branchée jusqu'à un convertisseur, flux de 8 périodes en boucle) et virtio-sound (transport PCI
  moderne, files partagées, périodes posées et rendues une fois jouées) ; 48 kHz, 16 bits, stéréo ; sans
  interruption, une pompe toutes les 4 ms garde 32 ms d'avance et met du silence s'il manque du son.
- Sons du jeu (`monde/src/sons.rs`) : 45 sons calculés au démarrage (pas, coups, casse et pose selon la
  matière, chute, blessure, repas, fabrication, coffre, porte, éclaboussure, feu, cris des créatures, carillon),
  rien d'enregistré. Mélangeur : voix à hauteur variée, distance et côté (gauche, droite) selon l'oreille du
  joueur ; tâche à part (`monde/src/audio.rs`) qui garde l'anneau du noyau 50 ms en avance.
- Programmes : appel `SON` (trames 48 kHz données au noyau, attente s'il n'y a pas de place), `voxel::son`
  (`donner`, `jouer`, `ton`) ; le monde fait entendre le son d'un programme depuis son écran (l'ardoise joue
  deux notes à chaque ligne écrite).
- Médias (`medias/`, bibliothèque sans dépendance, testée sur des fichiers faits par macOS et sur des milliers
  de copies abîmées) : PNG (toutes les sortes, entrelacé), JPEG séquentiel et progressif, PPM ; WAV (8 à 32
  bits, flottant), FLAC ; AVI en MJPEG ou RVB brut avec son PCM ; rééchantillonnage vers 48 kHz.
- Dans le monde (`monde/src/lecture.rs`) : une toile en main s'ouvre en grand, une bobine se regarde avec son
  son, un cristal sonore joue (ou s'arrête) ; décodés par une tâche à part, à l'heure (images en retard
  sautées).
- `make qemu-test` : 192/192 (13 vérifications nouvelles ; son enregistré par QEMU dans un WAV et mesuré : ton de 440 Hz pendant
  1 s par Intel HD Audio et par virtio-sound, sons du monde, programme entendu ; toile JPEG progressif, bobine AVI et cristal FLAC ouverts depuis une
  clé USB) ; `make medias-test`. Vraie machine : à faire.
- Corrigé en chemin : le moteur du monde utilisait la « zone rouge » sous son pointeur de pile, écrasée par
  les interruptions (il tourne avec les droits du noyau) ; compilé sans, et `make` le vérifie.
- Reporté : MP3 et Ogg Vorbis (macOS n'a pas d'encodeur pour en faire des fichiers d'essai, et les outils
  qui le font sont hors du projet), toile accrochée au mur, autres formats vidéo, entrée micro, son
  dans les écouteurs USB.

#### Phase J — Machines (applications) ✅
- Une machine = un programme (natif ou WebAssembly) lié à un bloc : on la fabrique, on la pose, elle s'allume.
- Kit de développement, exemples en Rust et en C ; API : écran dans le monde, documents d'un coffre, son,
  réseau, clavier et souris.
- Machines livrées : console (interpréteur de commandes), pupitre d'écriture (éditeur), calculateur,
  chevalet (dessin), visionneuse, phonographe, projecteur (vidéo).
- Sept blocs machines (`monde/src/blocs.rs`), chacun avec son programme, sa recette à l'établi (un écran et ce
  qui fait son métier) et son emblème ; posée, la machine lance son programme sur sa face, relancé au
  démarrage suivant ; l'écran garde la liste des programmes (les vôtres compris).
- Documents : appel système `MONDE` (droit `DROIT_DOCUMENTS`, donné aux programmes des machines) ; le
  programme liste, lit et écrit les documents du **coffre posé contre sa machine** (`monde/src/machines.rs`) ;
  écriture en une transaction du magasin, un carnet réécrit, les autres documents jamais écrasés.
- Programmes (`programmes/console` … `projecteur`, en Rust) ; la visionneuse, le phonographe et le projecteur
  lisent leurs médias avec la caisse `medias`. Bibliothèque Rust : `documents`, `calcul`, `png`, `lecteur`
  (son sans attente), touches, cadre et image dans `ecran`. Bibliothèque C : écran, entrées, dessin et texte
  (police du système), son, documents ; exemple `programmes/c/registre.c`. Guide : `docs/KIT.md`.
- Reporté : programmes WebAssembly (un interpréteur viendra quand un programme en aura besoin), réseau dans
  l'API (phase L).
- `make qemu-test` : 208/208 (16 vérifications nouvelles ; huit machines posées sur leurs coffres et utilisées au clavier et à la souris :
  console, carnet écrit et relu, calculs, carnet du pupitre, toile peinte rangée en PNG, toile JPEG, cristal
  FLAC et bobine AVI joués depuis le coffre, exemple C ; tout repris au démarrage suivant). Vraie machine : à faire.

#### Phase K — Circuits ✅
- Énergie et logique dans le jeu, avec nos propres blocs : conducteurs, portes logiques, mémoires, horloges,
  capteurs (présence, lumière, heure), pistons et mécanismes.
- Reliés au système : un circuit allume une machine, déclenche une sauvegarde, réagit à un message ou à une clé
  branchée (l'automatisation de l'OS se construit dans le monde).
- Gros circuits compilés en code machine pendant le jeu pour tourner à pleine vitesse.
- Quinze blocs fabriqués à l'établi (`monde/src/blocs.rs`, textures et emblèmes procéduraux) : câble ; sources
  (levier, bouton, dalle de présence, cellule de lumière, cadran du jour, horloge réglable) ; jonctions ET, OU,
  OU exclusif, inverseur ; bascule (mémoire d'un bit) ; relais (retard réglable) ; lampe (éclaire) ; sceau
  (instantané du magasin) ; vérin (pousse un bloc, sa tige le suit). Jonctions, bascules, relais et vérins
  tournés comme le regard ; clic droit pour lever un levier, presser un bouton, régler horloge et relais.
- Simulation (`monde/src/circuits.rs`, testée sur le Mac) : dix pas par seconde ; un réseau de câbles transmet
  sans délai, une jonction alimente son avant un pas plus tard. Les blocs deviennent un **plan** (opérations sur
  un tableau d'octets), refait seulement quand la forme du circuit change.
- Compilation : au-delà de 48 opérations, le plan devient du code x86-64 ; le noyau l'installe dans des pages
  exécutables en lecture seule (service `code_installer`, jamais écriture et exécution à la fois). Tests : des
  centaines de circuits tirés au hasard et un compteur de 8 bits, code compilé et interprète identiques à
  chaque pas ; dans le monde, l'option `test-circuits` les compare à chaque pas.
- Liens au système (`monde/src/courant.rs`) : une machine alimentée se rallume si son programme est arrêté ; un
  programme lit le courant de sa machine et alimente ses voisins (`voxel::circuit`, `voxel_circuit_entree` /
  `voxel_circuit_sortie`, commande `COURANT` de la console) ; le sceau prend un instantané du magasin ; le quai
  est une source tant qu'une clé est branchée ; les portes suivent le courant.
- Enregistrés : les blocs (avec leur état quand il retient quelque chose : bascule, relais, levier) et les
  réglages ; un état recalculé (câble, lampe, horloge) ne fait pas écrire le magasin.
- `make qemu-test` : 224/224 (16 vérifications nouvelles ; un banc de huit circuits posé dans le monde :
  lampe, ET, horloge et bascule, vérin, porte, sceau, compteur compilé, console allumée par un levier et qui
  allume une lampe ; tout repris et recompilé au démarrage suivant). Vraie machine : à faire.

### Ouvert sur le monde

#### Phase L — Réseau et Internet ✅
- Cartes Ethernet (virtio-net, Intel e1000/e1000e, Realtek RTL8111/8168), TCP/IP, DHCP, DNS, NTP, TLS.
- Antenne : amis invités dans son monde (réseau local puis Internet), boîte aux lettres, partage de documents.
- Téléchargements, mises à jour du système et des machines.
- Pilotes dans le noyau (`noyau/src/reseau.rs`) : virtio-net, Intel e1000 et e1000e (82540EM, 82574L, 82579,
  I217, I219), Realtek RTL8111/8168 (écrit d'après sa documentation, pas encore essayé : QEMU ne l'imite pas).
  Une tâche passe les trames à la pile ; une autre règle l'heure par NTP.
- Pile TCP/IP (`reseau/`, sans entrées-sorties, testée sur le Mac) : ARP, IPv4, ICMP, UDP (diffusion), TCP
  (connexions dans les deux sens, fenêtres, retransmissions), DHCP (sinon adresse de lien local), DNS, NTP.
  Programmes : appels 38 à 46 et droit `DROIT_RESEAU`, une connexion se lit et s'écrit comme un fichier ;
  `voxel::reseau`, `voxel::http` (HTTP et HTTPS), `voxel::tls` ; en C `voxel_connecter`, `read`, `write`…
- Cryptographie écrite pour le projet (`chiffre/`) : SHA-2, HMAC, HKDF, AES-GCM, ChaCha20-Poly1305, X25519,
  Ed25519, P-256 et P-384, RSA (PKCS#1, PSS), X.509 ; client TLS 1.3 (trois suites, X25519 et P-256, demande
  de nouvel essai), chaîne vérifiée jusqu'aux racines de Mozilla (`tools/fetch-racines.sh`, empreinte fixée).
  Essayé sur Internet : pages HTTPS de grands sites, heure de `pool.ntp.org`.
- L'antenne : un bloc et sa machine (`ANTENNE.ELF`). Le monde s'ouvre aux visites avec un **code d'ami** (port
  7700) et s'annonce au réseau local (UDP 7701) ; un ami le voit dans `VOISINS` et le visite : il reçoit la
  graine et les blocs changés, garde son propre monde de côté (rien de la visite n'est enregistré chez lui),
  voit l'hôte et les autres visiteurs (positions dix fois par seconde), pose et casse des blocs chez l'hôte (pas
  ses coffres ni ses machines), parle (`DIRE`), et rentre chez lui (`RENTRER`, ou R en pause). Tout passe par
  un canal chiffré (X25519, HKDF du code, ChaCha20-Poly1305) : sans le bon code, rien ne s'ouvre.
- Boîte aux lettres (port 7702) : `LETTRE` et `ENVOYER` remettent un texte ou un document du coffre (64 Mio
  au plus) dans le coffre de l'antenne d'un ami ; le code de la boîte est gardé dans un carnet du coffre.
- `TELECHARGER url` range une page ou un fichier dans le coffre. `MISEAJOUR url` : un manifeste (SHA-256 et
  taille de chaque fichier) signé en Ed25519 par la clé du projet (`tools/maj.py`, clé privée dans `cles/`) ;
  tout est téléchargé et vérifié avant d'écrire, puis relu ; une signature d'une autre clé est refusée.
- Corrigé en passant : le maillage gardait les textures sur 6 bits (les vérins et la tige de la phase K
  étaient mal texturés) ; un essai vérifie maintenant chaque bloc.
- `make qemu-test` : 281/281 (57 vérifications nouvelles : la pile et TLS avec trois cartes, mise à jour bonne et
  fausse, téléchargement ; deux machines reliées : lettre, mauvais code, document, visite, retour).
  Vraie machine : à faire.

#### Phase M — Utilisateurs et sécurité ✅
- Comptes, mots de passe, chiffrement du magasin du monde (AES-NI), coffres privés, partagés ou publics.
- Droits des programmes (accès aux coffres, au réseau, au son), journal de sécurité.

Fait :
- Les **habitants** : avant le monde, un écran d'accueil demande un nom et un mot de passe. Le premier habitant
  d'un monde en est le **gardien** : lui seul accueille les suivants (H en pause : habitants, mot de passe,
  journal, changer d'habitant). Chacun a sa place, son sac et sa vie (`habitants/NOM/…`) ; l'heure du monde est
  commune. Après trois essais manqués, l'attente double à chaque essai (2 s, 4 s… 60 s au plus) ; les essais
  manqués sont montrés à l'entrée suivante.
- **Le magasin chiffré** : une clé du monde tirée au hasard, gardée pour chaque habitant chiffrée (AES-256-GCM)
  par une clé tirée de son mot de passe (PBKDF2-HMAC-SHA256, 150 000 tours, sel de 16 octets). Toute valeur est
  scellée (AES-256-GCM, la clé du magasin en données associées : une valeur ne peut pas changer de place) ; seuls
  les comptes et les essais manqués restent en clair. AES-NI et PCLMULQDQ (GHASH) dans le moteur, vérifiés contre
  le calcul logiciel. Un monde d'avant les habitants est chiffré à l'arrivée du premier, puis son passé est
  effacé du disque : instantanés oubliés, vivant recopié, place libre mise à zéro (`magasin_effacer`).
- **Coffres et machines** ont un propriétaire (celui qui les pose) et un accès : privé, partagé (invités nommés)
  ou public (G en visant : réglages). Les autres habitants ne peuvent ni les ouvrir ni les casser ; l'index et
  l'incinérateur ne montrent à chacun que ce qui lui est ouvert.
- **Droits des programmes** : chaque machine a ses droits (fichiers, coffre, réseau, son ; par défaut selon la
  machine), que son propriétaire règle ; le son demande `DROIT_SON` (nouveau). Le programme d'une machine n'ouvre
  le coffre voisin que si tous ceux qui se servent de la machine peuvent l'ouvrir (une machine publique sur un
  coffre privé n'y lit rien). Le noyau signale chaque droit refusé au moteur.
- **Journal de sécurité** (chiffré, 400 événements) : entrées, essais manqués, accès changés, refus (habitants
  et programmes). Le gardien voit tout ; chacun voit ce qui le concerne.
- `make qemu-test` : 313/313 (32 vérifications nouvelles) : écran d'accueil au clavier (premier habitant, mauvais mot de passe, bon), essai des comptes
  (deux habitants, accès, droits, refus), rien de lisible dans le magasin, monde ancien chiffré et passé effacé.
  Vraie machine : à faire.

#### Phase N — Installation et mises à jour ✅
- Installation depuis la clé, dans le monde : disque entier ou à côté d'un autre système ; entrée UEFI.
- Mises à jour A/B (retour à la version d'avant si la nouvelle ne démarre pas).

Fait :
- **Deux emplacements** pour le système, `\VOXELASM\A\` et `\VOXELASM\B\` (noyau, moteur du monde, programmes,
  racines), et `\VOXELASM\ETAT.TXT` (`actif A`, `essai B 2`, `echec B`), lu et écrit par le chargeur (caisse
  `demarrage`, module `ab`). Les programmes voient `/SYSTEME` (l'actif) et `/RELEVE` (l'autre). L'antenne écrit
  une mise à jour signée dans la relève (copie du système, puis les fichiers du manifeste, relus) et demande son
  essai (appel `SYSTEME`, 48). Le chargeur l'essaie deux fois au plus ; le noyau la confirme quand le monde a
  tourné 5 s. Noyau illisible, moteur du monde qui ne se lance pas, panne pendant l'essai (l'écran d'erreur
  redémarre au bout de 10 s) ou 3 minutes sans confirmation : retour à la version d'avant, que le monde annonce.
- **L'installation**, dans le monde (pause, I ; le gardien) : caisse `installation` (`no_std`, testée sur le Mac :
  table GPT relue par Python, volume FAT32 vérifié par `fsck_msdos`, secteurs de 512 et 4096 octets) qui écrit
  la table GPT, formate la partition EFI et compose l'entrée de démarrage UEFI. **Disque entier** : EFI de
  128 Mio et le monde sur le reste. **À côté** : la partition EFI de l'autre système est partagée
  (`\EFI\VOXELASM\`), le monde va dans la plus grande place libre. Le noyau relit la table et monte le volume
  (chemins `#N:/…`), le système y est copié et relu, le monde copié (toujours chiffré ; il prend toute
  sa partition, voir la phase P), puis `Boot####` et `BootOrder` sont écrits par les services
  d'exécution du firmware. Le disque de démarrage et celui du monde ouvert sont protégés.
- Le magasin du disque de démarrage passe avant un autre déjà ouvert mais pas encore utilisé.
- `make qemu-test` : 355/355 (42 vérifications nouvelles) : relève bonne, noyau illisible, moteur abîmé,
  panique pendant l'essai ; installation sur un disque NVMe vide et à côté d'un « autre système » (ses données
  et fichiers intacts), puis démarrage du disque seul par son entrée UEFI, l'habitant et le monde retrouvés.
  `make installation-test` : 7 essais de la caisse `installation`, 4 de `demarrage::ab`.
  Vraie machine : à faire.

### Plus loin qu'un OS classique

#### Phase O — Virtualisation 🟨 (premier pas)
- Intel VT-x et AMD-V : hyperviseur dans le noyau (VMCS/VMCB, EPT/NPT), périphériques virtuels (virtio).
- Le **caisson** : une machine du monde qui fait tourner un autre système (Linux, Windows…) sur son écran,
  avec ses fichiers échangés par des coffres. Premier accès complet au web et aux logiciels existants.

Fait :
- **L'hyperviseur** (`noyau/src/hyperviseur/`). AMD-V : VMCB, tables imbriquées (NPT), `vmsave`/`vmload`
  autour de `vmrun`, interruptions virtuelles, événements interrompus redonnés. Intel VT-x : VMCS, tables
  étendues (EPT), registres échangés à la main, contrôles ajustés aux possibilités du processeur ; **écrit
  sans banc d'essai** (QEMU sans KVM n'émule pas VT-x, et macOS ne prête pas la virtualisation imbriquée) :
  à essayer sur une vraie machine Intel. `cpuid` filtré (marque `VoxelCaisson`, ni MCE ni MCA), registres
  spéciaux connus ou faute rattrapée par l'invité. Le processeur virtuel est une tâche fixée à un cœur, jamais
  le cœur 0 qui reçoit les interruptions des périphériques (dans QEMU multi-fil, un invité sur ce cœur perd
  parfois la vue de ses tables de pages et la machine redémarre ; pas en mono-fil) : à revoir sur vraie
  machine AMD.
- **Un petit PC émulé** : contrôleurs d'interruptions, minuterie (tous ses modes), port série 16550, horloge
  CMOS, remise à zéro, et une **boîte d'échange** (ports `0x5F0`–`0x5F7`) par laquelle l'invité demande des
  fichiers au programme qui le fait tourner. Linux démarre directement en mode 64 bits (protocole de démarrage
  x86), avec son disque mémoire.
- **Le caisson**, machine du monde (écran, coffre, fer, éclats de cristal) : son programme montre la console de
  Linux sur un terminal 80 × 25 (couleurs ANSI de base, UTF-8), y tape au clavier et sert les documents du
  coffre voisin. L'`init` de Linux (`caisson/`, Rust `std` pour Linux, statique) donne la coquille `caisson$` :
  `coffre`, `prendre`, `deposer`, `ls`, `cat`, `ecrire`, `processus`, `memoire`, `eteindre`… Le noyau Linux
  est celui de Debian 13 (`make linux-deps`, empreinte vérifiée, GPL-2.0).
- **Le réseau du caisson** : un bus PCI émulé (ports `0xCF8`/`0xCFC`) porte une carte **virtio-net**
  (`noyau/src/hyperviseur/carte.rs`, version « ancienne » : registres en ports d'E/S, files en mémoire de
  l'invité, interruption 11). Le noyau la branche sur un **pont** (`noyau/src/reseau.rs`) : la vraie carte
  passe en mode « tout recevoir », le caisson a sa propre adresse MAC (`02:56:…`) et prend sa propre adresse
  par DHCP sur le réseau local, comme une machine de plus ; les trames vers lui ne vont qu'à lui, les
  diffusions à tous. Les modules `virtio_net` de Linux (absents du noyau de Debian) viennent du disque
  d'installation réseau de Debian, même version (`make linux-deps`, empreinte vérifiée) ; l'`init` les charge,
  allume `eth0`, fait son DHCP et règle route et serveur de noms. Commandes `reseau`, `web URL [fichier]` et
  `telecharger URL [nom]` (droit dans le coffre), en HTTP et **HTTPS** : l'`init` emploie le TLS 1.3 du
  système (caisse `chiffre`), avec les racines de Mozilla (`/etc/racines.bin` du disque mémoire) et celles
  qu'on ajoute (`confiance certificat`). Le caisson n'a le réseau que si sa machine en a le droit (par défaut
  oui).
- **Les logiciels de Linux : Alpine Linux** (3.25, « minirootfs » : busybox, musl, `apk`), téléchargé par
  `make linux-deps` (empreinte fixée) et déballé dans le disque mémoire (`/alpine`). La commande
  `alpine [commande]` y entre (`chroot`, avec `/proc`, `/sys`, `/dev`, `/tmp` et le serveur de noms) : sa
  coquille prend la console. Essayé à la main : `apk add curl` installe 9 paquets depuis les serveurs d'Alpine,
  et `curl` lit une page HTTPS d'Internet.
- **Le disque du caisson**, rangé dans le magasin du monde (chiffré comme le reste) : carte **virtio-blk**
  (`noyau/src/hyperviseur/disque.rs`, appareil 4, interruption 10 ; le cœur virtio commun aux deux cartes est
  dans `virtio.rs`). Le noyau ne garde rien : chaque demande de Linux passe au programme du caisson
  (`DISQUE_DEMANDE`, `DISQUE_FINIR`), qui la fait faire au monde (`DISQUE_LIRE`, `DISQUE_ECRIRE` : morceaux
  de 64 Kio sous `caisson/X,Y,Z/K`, une demande en une transaction ; un morceau jamais écrit ou tout à zéro
  n'est pas gardé). 1 Gio par caisson, attaché à la machine : il disparaît quand on la casse. Les modules
  `virtio_blk` et `ext4` viennent de deux paquets de l'installateur de Debian (même noyau, empreintes fixées) ;
  l'`init` formate le disque vierge en ext2 (formateur à lui : busybox n'en a pas), le monte sur `/disque`,
  y copie Alpine au premier `alpine` (ce qu'`apk` installe est donc gardé), et le démonte avant l'arrêt.
  Commande `disque`.
- **L'écran graphique du caisson** : une mémoire d'image de 1024 × 768 en haut de la mémoire de l'invité,
  réservée et annoncée comme celle d'un firmware (`screen_info`) ; Linux s'en sert seul (`vesafb`, console
  `fbcon`), sans carte graphique émulée. Le programme la recopie sur l'écran de la machine (`caisson::ECRAN`,
  15 images par seconde) ; F12 passe du terminal à l'écran graphique et revient. Le clavier : un contrôleur
  8042 émulé (`noyau/src/hyperviseur/clavier.rs`, ports 0x60/0x64, interruption 1 ; pilotes `i8042` et
  `atkbd` du noyau de Debian), qui reçoit les touches du monde traduites en codes PS/2 (`caisson::CLAVIER`,
  `voxel::caisson::codes_ps2`). L'`init` y lance une seconde coquille (`tty1`), où `alpine` donne la vraie
  console d'Alpine. Clavier américain pour l'instant ; pas de souris.
- Appel `CAISSON` (49, `appels` version 8), erreur `EVIRTUALISATION` ; module `voxel::caisson`.
- `make qemu-test` : 377/377 (22 vérifications nouvelles) dans un processeur AMD émulé (TCG, `+svm,+npt`) :
  l'invité d'essai, Linux seul (son essai : processeur vu, fichiers, deux fils, extinction), puis le caisson du
  monde : Linux démarre sur son écran, prend un carnet du coffre, le relit, y dépose un fichier, répond à
  `uname`, s'éteint ; sans virtualisation, le caisson le dit.
- Réseau : 386/386 (9 vérifications nouvelles) : Linux voit la carte sur le bus PCI émulé, charge ses
  modules, prend son adresse par DHCP (le réseau `user` de QEMU) ; dans le monde, il lit une page du serveur
  d'essai du Mac et en télécharge 100 000 octets, rangés dans le coffre. HTTPS : 390/390 (4 de plus) : un
  certificat d'une racine inconnue refusé, puis, la racine d'essai ajoutée, 1,5 Mo reçus d'`openssl s_server`.
  Alpine : 394/394 (4 de plus) : sa version, `apk`, et son `wget` contre le serveur d'essai (les essais
  automatiques restent sans Internet). Disque : 400/400 (6 de plus) : Linux le voit, le formate, y copie
  Alpine, y écrit un fichier, redémarre et le relit ; démonté proprement. Écran graphique : 405/405 (5 de
  plus) : Linux prend l'écran et le clavier, une commande tapée au clavier PS/2 sur `tty1` écrit un fichier
  relu depuis le terminal.

Pas encore : la souris et une carte graphique accélérée (virtio-gpu, phase Q), plusieurs processeurs virtuels, Windows (il faudrait un firmware et un PC
émulé plus complet), et VT-x sur vraie machine.

#### Phase P — Compatibilité et autonomie 🟨 (premier pas)
- Couche de compatibilité Linux (appels système Linux) pour lancer des programmes Linux sans machine virtuelle.

  **Premier pas (fait) : les programmes Linux statiques.** `noyau/src/processus/linux.rs` : un ELF de Linux est
  reconnu à ses entêtes (autre chose que des `PT_LOAD`, ou relogeable) et lancé comme les autres programmes
  (sur un écran du monde, par le noyau), avec la pile de départ de Linux (arguments, environnement, vecteur
  auxiliaire). Ses appels système (numéros de Linux) sont faits avec ce qu'a déjà le noyau : descripteurs = les
  objets du processus (0 entrée, 1 et 2 la sortie du journal, fichiers, dossiers pour `getdents64`), `brk` et
  `mmap` = des zones de son espace, `clone` = un fil qui repart avec les registres de l'appel (pile et TLS à
  lui), `futex` = l'attente sur une adresse, fichiers et dossiers des volumes avec les droits du processus,
  temps, hasard, `uname`… (une soixantaine d'appels ; un appel inconnu rend `ENOSYS` et est noté une fois au
  journal). Essai : `LINUXESSAI.ELF`, un programme Rust `std` ordinaire compilé pour Linux (musl, statique,
  dans l'espace de travail `caisson/`) : arguments, 64 Mio alloués, quatre fils avec verrou et canal, date,
  fichier écrit, relu, listé, effacé. 412/412 (7 de plus).

  **Liaison dynamique (fait).** Un programme lié dynamiquement (`PT_INTERP`) est chargé avec son interprète
  (`ld-musl-x86_64.so.1`, placé à `0x7000_0000_0000`, `AT_BASE` et `AT_ENTRY` dans le vecteur auxiliaire),
  qui reçoit la main et fait le reste comme sous Linux (`mmap` d'un fichier pour d'autres bibliothèques). La
  racine des chemins de Linux est `/SYSTEME/LINUX` (`/SYSTEME`, `/RELEVE` et `NOM:/…` restent ceux du
  système) : `make` y copie busybox et musl d'Alpine (`tools/racine-linux.py`, liens symboliques changés en
  copies : la partition est en FAT32). Essai : le busybox d'Alpine, tel quel, lancé au démarrage (`echo`,
  `cat /etc/alpine-release`, `ls -l /lib`, `sha256sum` de 670 Kio comparé au Mac) ; `sendfile` ajouté.
  417/417 (5 de plus).

  **Processus et coquille (fait).** `fork` (l'espace recopié page à page, `Espace::copier` ; les objets
  partagés comme sous Linux), `execve` (nouvel espace et fil neuf dans le même processus, objets `O_CLOEXEC`
  fermés, scripts `#!`), `wait4` (statut de Linux), `pipe` (tube d'octets, fin de lecture quand plus personne
  n'écrit, `EPIPE`), `dup2`/`dup3`, `fcntl` (`F_DUPFD`, `FD_CLOEXEC`), `kill` d'un autre processus, groupes.
  Liens symboliques émulés (FAT32 n'en a pas) : un petit fichier `!<voxlien>cible`, suivi par `open`, `stat`,
  `execve`, montré par `lstat` et `readlink` ; les 309 commandes de busybox sont de tels liens. Essai : la
  coquille de busybox, `sh -c` avec tubes, `$(…)`, `grep`, `tr`, `wc`, `ls`, `uname`, `exit 3`.
  Au passage, une fuite corrigée : un fil qui finissait au milieu d'un appel système (`terminer_fil` ne
  revenait pas) gardait des copies d'`Arc`, et l'espace mémoire d'un programme fini n'était jamais rendu ;
  le fil finit maintenant une fois sorti de l'appel (`terminer`), et le démarrage vérifie que tous les
  espaces sont rendus. 426/426 (9 de plus).

  **Terminal et signaux (fait).** Signaux de Linux : `rt_sigaction`, masque par fil (`rt_sigprocmask`,
  `rt_sigsuspend`, `rt_sigpending`), donnés au retour vers le programme (cadre de Linux sur sa pile : registres,
  état flottant `fxsave`, `siginfo` ; `rt_sigreturn` par le `sa_restorer` de musl), action par défaut (fin,
  statut de `wait4` « tué par »), ignorés ; une attente du noyau ou `nanosleep` s'interrompt (`EINTR`).
  `kill` vers un processus ou un groupe (`setpgid`, `setsid`, hérités par `fork`), SIGPIPE, SIGCHLD ; les
  signaux du système traduits (l'interruption, nouvelle, `SIGNAL_INTERRUPTION` = 8 : SIGINT au groupe).
  Entrée et sortie d'un programme Linux lancé par un autre : un canal, lu et écrit comme un flot d'octets
  (message vide : fin de lecture). `/dev/null`, `/dev/zero`, `/dev/urandom`. Le clavier donne Ctrl + lettre en
  caractère de contrôle. Le programme `terminal` (sur un écran du monde) : la coquille de busybox (`sh -i`),
  ligne éditée avec écho, Ctrl-C, Ctrl-D, relance ; l'émulateur de terminal du caisson est passé dans
  `voxel::terminal`. Essai : `echo`, tube, `sleep 30` interrompu (statut 130), `kill` d'une commande en
  arrière-plan (143), `trap` (gestionnaire puis reprise), `exit 7`. 434/434 (8 de plus).

  **Vrai terminal (fait).** Le noyau a des terminaux (`noyau/src/processus/terminal.rs`, appel `TERMINAL`) :
  un bout pour le programme qui l'affiche, l'autre pour Linux, qui le règle (`ioctl` : `termios`, taille,
  groupe au premier plan, `/dev/tty`). Mode canonique (écho, effacement, Ctrl-U, Ctrl-W, Ctrl-D) et mode brut :
  la coquille édite sa ligne (flèches, historique, Tab), `vi` et `less` sont en plein écran. Contrôle des
  tâches : Ctrl-Z, `jobs`, `fg`, `bg` (processus suspendus et repris, `wait4` avec `WUNTRACED`, SIGTTIN,
  SIGHUP à la fin de la coquille). Vraies attentes pour `poll` et `select` ; appels refaits après un signal
  (`SA_RESTART`) ; `ftruncate`. L'émulateur (`voxel::terminal`) connaît les couleurs, les zones de défilement,
  l'autre écran, et a sa police en minuscules et avec tous les signes ; le caisson en profite. Ctrl + Échap
  envoie Échap au programme (Échap seul lâche l'écran). Nouveau droit des machines, « programmes » (en lancer
  d'autres, qui n'ont jamais plus de droits) : sans lui, le terminal de l'étape d'avant ne pouvait pas lancer
  sa coquille sur un écran posé dans le monde, seulement dans l'essai du démarrage. Les écrans posés avant ne
  l'ont pas : G, puis 5. Essai `test-terminal` : `vi` ouvert, écrit et quitté au clavier dans le monde.
  453/453 (19 de plus).

  **`/proc`, `/dev`, `/tmp` et l'historique (fait).** `/proc` (`noyau/src/processus/proc.rs`) est écrit au moment
  où on l'ouvre : processus, mémoire, charge, processeurs, volumes ; `ps`, `top`, `free`, `uptime`, `pidof`,
  `killall`, `df`, `times` marchent. Le noyau compte pour cela le temps de calcul de chaque programme et de chaque
  cœur. Les arguments et les fichiers ouverts d'un programme ne se voient que de la même machine du monde. `/tmp`
  (`tmp.rs`) est en mémoire (FAT32 sur un disque vif, 64 Mio au plus), propre à chaque programme lancé et à ses
  descendants, effacé à la fin du dernier. Nouveaux appels : `rename`, `symlink` (liens émulés), dates des fichiers,
  `statfs`, `sysinfo`, `getrusage`, `openat` relatif à un dossier… `stat` distingue enfin deux fichiers (`st_ino`)
  et donne leur date. L'historique de la coquille (`/dev/histoire`, gardé par le terminal) est rangé, chiffré, dans
  la machine (demandes `MEMOIRE_LIRE` et `MEMOIRE_ECRIRE` au monde, pour tout programme d'une machine) : retrouvé
  au démarrage suivant, effacé quand on casse l'écran. Le test complet : 479/479 (26 de plus).

  **Le dossier personnel (fait).** Chaque habitant a sa maison : `/maison` pour les programmes Linux (leur `HOME`,
  où s'ouvre la coquille), `/MAISON/…` pour les autres. C'est un volume FAT32 que le noyau tient en mémoire
  (`noyau/src/processus/maison.rs`, 64 Mio au plus), le même sur tous ses écrans ; le monde le remplit au premier
  accès et le range, chiffré, dans l'instant qui suit chaque changement (`monde/src/maisons.rs`, service `maison`).
  Les morceaux changés s'écrivent à côté des anciens et un index passe des uns aux autres d'un coup : après une
  coupure, c'est le dossier d'avant ou celui d'après, jamais un mélange. `sync` et `fsync` attendent que ce soit
  rangé. Casser l'écran n'efface rien. Seul le monde dit à qui est un programme, et un écran partagé ou public ne
  mène pas au dossier de son propriétaire : son `HOME` est alors `/tmp`. Un dossier illisible reste fermé, jamais
  remplacé par un neuf. Un volume en mémoire plein se voit dès l'écriture, et `close` rend l'erreur d'écriture.
  Essai : fichiers écrits sans cesse, courant coupé, tout est entier. Le test complet : 491/491 (12 de plus).

  **Commandes plus rapides (fait).** Une commande prenait environ 0,2 s, presque tout à relire le disque : chaque
  dossier du chemin, le lien de `/bin/true`, busybox et musl entiers (la copie de `fork` ne coûte que 4 ms). Un
  volume FAT32 sur un vrai disque garde maintenant en mémoire les dossiers et les fichiers lus (32 Mio au plus, ou
  1/32 de la mémoire ; les moins récemment lus oubliés d'abord), et toute écriture sur le volume l'oublie. Dans le
  monde, `/bin/true` passe de 0,21 s à 0,04-0,08 s, `ls /bin` de 5,6 s à 0,15 s (chaque `lstat` relisait le
  dossier), `gzip | wc` de 0,98 s à 0,18 s. Essai : un fichier du système réécrit est relu neuf, effacé il n'est
  plus là. Le test complet : 492/492 (1 de plus).

  **Le réseau des programmes Linux (fait).** `socket`, `connect`, `bind`, `listen`, `accept`, `sendmsg`, `poll`…
  (`noyau/src/processus/linux/prises.rs`) sur la pile du système, pour les écrans qui ont le droit « réseau » : TCP,
  UDP et `ping` en IPv4, bloquants ou non, avec leurs délais ; `socketpair` ; `alarm` et `setitimer`. La pile a
  maintenant une boucle locale (`127.0.0.1`), et jette ce qui prétend en venir par la carte. `/etc/resolv.conf` est
  fait par le noyau. Les commandes d'Alpine marchent telles quelles : `wget` (HTTPS aussi : `ssl_client`, OpenSSL et
  les racines de confiance d'Alpine sont copiés avec busybox), `nc`, `nslookup`, `ping`. Essai sur trois cartes :
  page, 3 Mo intacts, HTTPS vérifié et refusé, deux `nc` entre eux, `std::net` de Rust (quatre clients à la fois),
  rien sans le droit. Le test complet : 543/543 (51 de plus) ; il mène ses démarrages en trois
  séries à la fois, 8 à 12 minutes au lieu de 25. Il a aussi montré un vieux défaut, corrigé : après une panique
  pendant l'essai d'une mise à jour, le redémarrage attendait le verrou du journal, qu'un cœur figé pouvait tenir ;
  la machine restait bloquée au lieu de revenir à la version d'avant. L'essai panique maintenant avec ce verrou pris.

  **Les logiciels d'Alpine (fait).** `apk`, l'installateur d'Alpine, marche tel quel dans le système, sans machine
  virtuelle : `apk add NOM` sur un écran qui a les droits « fichiers » et « réseau » installe le paquet et ce dont il
  dépend dans `/SYSTEME/LINUX` (signatures vérifiées avec les clés d'Alpine) ; une mise à jour les recopie dans
  l'autre emplacement. Il a fallu les verrous de fichiers (`flock` et ceux de `fcntl`,
  `noyau/src/processus/linux/verrous.rs`). Ajoutés aussi, pour les gros programmes : `epoll` (par niveau, par front,
  une seule fois) et `eventfd` (`linux/epoll.rs`). Essai sans Internet, avec un petit dépôt signé par une clé d'essai
  (`tools/depot-essai.py`) : installation, script du paquet, lien, redémarrage, retrait ; clé inconnue, fausse
  signature et paquet abîmé refusés ; serveur `epoll` à un fil pour vingt clients. Le test complet : 560/560 (17 de plus).
  Il a montré un autre vieux défaut, corrigé : l'écran d'erreur n'attendait pas l'arrêt des autres cœurs, dont une
  ligne du journal pouvait couper son message.
  Essayé à la main avec un vrai paquet : `apk add nano` tapé sur un écran du monde prend `nano` et ses deux
  dépendances sur le serveur d'Alpine (HTTPS), il écrit un fichier en plein écran et il est encore là, sans réseau,
  au démarrage suivant.

  **Plus de place pour les logiciels (fait).** La partition du système passe de 128 Mio à 1 Gio (clés USB et
  installations sur un disque entier ; un huitième du disque sous 8 Gio) : une mise à jour y copie tout le système
  (41 Mo) avec les paquets, il reste donc environ 450 Mo pour eux au lieu d'une vingtaine. Ce qui est déjà installé
  garde sa taille ; à côté d'un autre système, c'est celle de sa partition EFI. `make qemu` garde le monde même quand
  la partition du système grandit. Corrigé au passage : l'installation sur un disque entier à secteurs de 4096 octets
  échouait après avoir réécrit sa table (128 Mio y sont trop peu pour du FAT32). Le test
  complet : 560/560, avec une mise à jour, des paquets, un monde gardé et une installation sur la nouvelle taille. Corrigé
  aussi : l'antenne donnait parfois le mauvais motif en refusant une lettre au mauvais code.

  **Le monde installé prend tout son disque (fait).** Il gardait la taille de celui de la clé (256 Mio) ; et sur un
  disque à secteurs de 4096 octets, il n'était pas copié du tout. Le journal est maintenant recopié transaction par
  transaction dans un magasin de la taille de la partition (`Magasin::copier` : clés, versions et instantanés ;
  identifiant neuf, pour que rien d'une copie d'avant ne revienne ; entêtes en dernier : une copie coupée n'est pas
  un magasin), puis rouvert et comparé. Le nettoyage du journal suit : il attendait les trois quarts du disque, donc
  des centaines de Go à relire à chaque démarrage ; il garde maintenant le journal vers deux fois ce qui est vivant
  (192 Mio au moins), par pas de 4 Mio à chaque écriture. Essais sur le Mac : 600 suites d'opérations et de coupures
  au hasard (`MAGASIN_LONG=1`), copies vers plus grand, pareil et plus petit, copies coupées à chaque bloc. Dans QEMU :
  un monde de 34 Mo devient un monde de 9,7 Go sur des disques à secteurs de 512 et de 4096 octets, et l'habitant y
  entre. Le test complet : 572/572 (12 de plus).
  Essayé à la main avec de gros mondes (130 et 800 Mio de données factices ajoutées au magasin d'une clé, avec un
  instantané), installés sur des disques à secteurs de 512 et de 4096 octets : chaque valeur est identique à
  l'arrivée, et après être entré dans le monde installé.
  Cet essai a montré que toute attente d'un disque durait jusqu'au tic suivant (1 ms), même sur un cœur qui dormait :
  la tâche repart maintenant dès l'interruption. Avec 800 Mio de données, l'ouverture du monde sur un disque NVMe passe
  de 23 s à 3,3 s et l'installation de 81 s à 16 s. Une clé USB reste vers 30 Mo/s dans QEMU.
  Le test complet : 572/572.

  **Entrer vite dans un monde très construit (fait).** Mesuré avec des villes fabriquées (maisons à deux étages,
  coffres, circuits) : le jeu n'en souffre pas (57 images/s au milieu de 25 600 zones et 21 millions de blocs
  changés), mais l'entrée lisait chaque zone, coffre et accès un par un. Ils sont maintenant lus dans l'ordre du
  disque, les voisins d'un coup (`Magasin::lire_liste`, service `magasin_lire_liste`). Avec le processeur du Mac :
  25 600 zones et 6 399 coffres, 8,3 s → 2,6 s ; 4 096 zones, 3,3 s → 1,7 s. Sans instructions AES (le processeur par
  défaut de QEMU), déchiffrer domine : 5,6 s au lieu de 12 pour la grande ville. Le test
  complet : 572/572.

  **Démarrer depuis une clé USB (corrigé).** En préparant le premier essai sur une vraie machine, la clé démarrée comme
  telle (QEMU, port USB 3) a montré un défaut que les disques SATA et NVMe des essais cachaient : une clé n'est
  reconnue qu'un moment après le départ du noyau, qui ne l'attendait pas. Le monde partait sans magasin (rien
  d'enregistré), sans programmes ni mises à jour. Le noyau attend maintenant le disque de démarrage (15 s au plus) ;
  sans disque, le monde le dit. Un disque n'est plus jamais exploré deux fois. Deux démarrages depuis une clé derrière
  un concentrateur sont dans le test complet : 578/578. Vérifié aussi : deux disques internes d'un autre système restent
  identiques à l'octet près.

  **Prises locales (`AF_UNIX`).** Les logiciels de Linux d'une même machine peuvent se parler sans réseau (un serveur et
  ses clients, comme `tmux` ou une base de données) : flot, datagrammes, paquets ; par un nom dans un dossier, un nom
  abstrait ou `socketpair` ; un programme peut confier un fichier ou un tube ouvert à un autre (`SCM_RIGHTS`) et savoir
  à qui il parle. Un nom est un petit fichier que `ls` montre comme une prise ; `/tmp` et les noms abstraits restent
  propres à chaque lancement : les programmes d'une autre machine du monde ne s'y relient pas. Essayé avec un
  programme d'essai seulement (huit clients à la fois, deux processus, deux programmes), pas encore avec un vrai
  logiciel d'Alpine qui s'en sert. Test complet : 585/585.

  Pas encore : IPv6, les prises locales dans `/dev` (`/dev/log`, le journal de `syslogd`), les cartes vues par `ifconfig` et `ip`, les droits et
  propriétaires des fichiers (FAT32). Sans carte réseau, pas de boucle locale non plus. Charger
  un programme prend encore quelques millisecondes (ses pages allouées et remplies d'un coup, la pile entière ;
  `fork` recopie tout) : des pages données au premier accès et partagées jusqu'à la première écriture feraient
  mieux. Un fichier ouvert en écriture n'est
  visible des autres programmes qu'à sa fermeture (ou à `fsync`).
- Le système se compile lui-même : Rust, C, éditeur et outils dans le monde (programmer son OS depuis son OS).
- Navigateur web natif (projet de longue haleine).

#### Phase Q — Matériel étendu ⬜
- Graphismes accélérés : `virtio-gpu`, puis cartes Intel (documentation publique), puis d'autres si possible.
- Wi-Fi (Intel en premier), Bluetooth, impression (IPP par le réseau, puis USB), plusieurs écrans, webcam.
- Portables : batterie, luminosité, veille, pavés tactiles I2C-HID.

### En continu : vraies machines
- Dès la phase A : essais sur plusieurs PC (bureau, portables) et Mac Intel ; liste de compatibilité tenue à
  jour ; profilage sur vraie machine.

## Ordre et priorités

A → B → C → D : sans ce socle, rien ne tient. E → F → G → H donnent le monde-bureau, cœur de l'idée.
I, J, K font les programmes ; L, M, N ouvrent le système ; O, P, Q vont au-delà. Les phases d'un même bloc
peuvent se chevaucher.

## Risques connus

- **Taille** : un OS complet est immense (des années). Chaque phase livre un système qui démarre ; la machine
  virtuelle (phase O) donne tôt l'accès aux logiciels existants, en attendant les versions natives.
- **Matériel** : pilotes de cartes graphiques et Wi-Fi peu documentés ; le rendu logiciel reste toujours possible.
- **Performances** : le monde et les programmes partagent le processeur ; ordonnanceur, SIMD, résolution.
- **Données** : « les données d'abord », format transactionnel, tests de coupure, instantanés.
- **Originalité** : chaque bloc, créature, recette, son et texture est créé pour ce projet.
