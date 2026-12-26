# VoxelAsm

Un système d'exploitation original dont le cœur est un monde de blocs : **le jeu est l'OS**. On allume la machine,
on apparaît dans son monde (survie, construction), et c'est ce monde qui démarre sur le matériel nu et qui lance
les programmes, comme Windows lance Word ailleurs. Un OS vivant, en 3D, qu'on utilise en y jouant.
Feuille de route : `docs/PLAN.md` (plan v2, phases A à Q).

Le système est écrit en **Rust** (assembleur là où c'est obligatoire). La version 1, le jeu complet écrit en
assembleur (phases 0 à 15), vit dans `v1/` et se construit toujours (`make v1`, voir plus bas) ; elle sert de
référence pour les pilotes et le rendu à réécrire en Rust. Étiquette git : `v1-assembleur`.

## Isolation du projet (règle absolue)

- Ce projet est **totalement indépendant**. Il n'a aucun lien avec les autres dossiers du disque Dev
  (EpicubeCraft, EpicubeHub, EpicubeSons, atelier-epicube, etc.) ni avec aucun autre projet de cette machine.
- Ne jamais lire, copier, référencer ou importer quoi que ce soit en dehors de ce dossier.
- Tout fichier de travail, même temporaire (captures, essais, cartes de symboles), s'écrit sur le disque Dev,
  dans `build/` (par exemple `build/essais/`), jamais dans `/tmp` ni ailleurs sur le disque du Mac.
- Tout ce dont le projet a besoin (sources, ressources, scripts, outils, sorties de build) vit dans ce dossier.
- Outils autorisés : ceux déjà fournis par macOS/Xcode (`clang`, `ld`, `make`, `hdiutil`, `python3`…)
  et ceux que les scripts de `tools/` téléchargent et installent **dans** `tools/` :
  `fetch-rust.sh` (Rust, version fixée, archives vérifiées ; bibliothèques des cibles UEFI, `none` et
  `linux-musl`), `fetch-qemu.sh` (QEMU + firmware OVMF + libslirp pour le réseau `user`),
  `fetch-racines.sh` (racines de confiance de Mozilla, version et empreinte fixées, dans `tools/racines/`),
  `fetch-deps.sh` (NASM, pour la version 1), `fetch-linux.sh` (noyau Linux de Debian 13 pour le caisson et le
  disque mémoire de son installation réseau et deux paquets de son installateur, d'où il tire les modules
  `virtio_net`, `virtio_blk`, `ext4`… ; pris dans snapshot.debian.org ; et le « minirootfs » d'Alpine Linux, les logiciels du caisson ; empreintes fixées, dans
  `tools/linux/`). Le Python utilisé est celui de macOS (`/usr/bin/python3`),
  jamais celui de `/usr/local` ; `fetch-qemu.sh` refuse un QEMU qui dépendrait de bibliothèques hors de macOS.
- Rust sans rustup : le Makefile appelle `tools/rust/bin/cargo` avec `RUSTC`, `CARGO_HOME` (`tools/rust/cargo-home`)
  et `CARGO_TARGET_DIR` (`build/cargo`) pointés dans le projet ; rien dans `~/.cargo` ni `~/.rustup`.
  Pour lancer cargo à la main, passer par `make` ou reprendre ces trois variables.
- Aucun gestionnaire de paquets global (pas de `brew install`, `pip install`, `npm -g`, `cargo install`…), rien
  d'installé dans le système, aucune variable d'environnement globale.
- Bibliothèques Rust (crates) : aucune pour l'instant. Toute bibliothèque ajoutée est copiée dans `vendor/`
  (`cargo vendor`), relue avant d'entrer, et la construction reste sans réseau (`--offline --locked`).

## Jeu original

Un jeu du genre « survie et construction en blocs », pas une copie : nom, blocs, créatures, recettes, textures,
sons et interface sont créés pour ce projet. Aucun asset ni nom repris d'un jeu existant.

## Cible technique

- Matériel : tout PC x86-64 avec firmware UEFI (Mac Intel inclus). Pas de BIOS ancien, pas d'Apple Silicon.
- Rust **1.100.1**, édition 2024, `#![no_std]`, sans bibliothèque extérieure. Espace de travail Cargo :
  - `demarrage/` — le contrat entre chargeur et noyau (`InfosDemarrage`, `#[repr(C)]`, marque `MAGIE`
    (`VOXOS-N1`) à changer quand la structure change ; `emplacement`, `essai`, `repli`) et le module `ab` : état
    des deux emplacements du système (`\VOXELASM\ETAT.TXT` : `actif A`, `essai B 2`, `echec B`), choix au
    démarrage (testé sur le Mac) ;
  - `chargeur/` — cible `x86_64-unknown-uefi` → `EFI/BOOT/BOOTX64.EFI` : lit `ETAT.TXT`, choisit l'emplacement
    (l'actif, ou la relève à l'essai : compte des essais décrémenté, retour à l'actif si elle est illisible ou à
    bout d'essais), lit `\VOXELASM\X\NOYAU.ELF`, `\VOXELASM\X\MONDE.ELF` et `\VOXELASM\OPTIONS.TXT` (sans
    `ETAT.TXT` ni `A\`, l'ancienne disposition `\VOXELASM\NOYAU.ELF`), prépare les tables des pages (mémoire vue à l'identique en pages de 2 Mio, noyau en
    haut), quitte le firmware et saute au noyau ; les structures UEFI sont écrites à la main (`chargeur/src/efi.rs`) ;
  - `noyau/` — cible `x86_64-unknown-none` → `VOXELASM/NOYAU.ELF`, placé à `0xFFFFFFFF80000000`
    (`noyau/link.ld`, `code-model=kernel`, `relocation-model=static` dans `.cargo/config.toml`) ;
  - `appels/` — le contrat entre le noyau et les programmes (`VERSION` 12) : numéros des appels système, erreurs,
    droits, signaux, contexte donné aux gestionnaires de signaux, demandes au monde (`MONDE`, module `monde` :
    documents du coffre voisin d'une machine, circuit qui la touche, antenne), réseau (appels 38 à 46,
    `DROIT_RESEAU`, module `reseau`), hasard (`ALEATOIRE`), système (`SYSTEME`, 48 : état des emplacements,
    essayer la relève, `DROIT_ECRIRE`), caisson (`CAISSON`, 49, module `caisson` : machine virtuelle Linux, sa
    console, sa boîte d'échange, son disque ; `EVIRTUALISATION`), terminaux (`TERMINAL`, 50, module `terminal`) ;
  - `services/` — le contrat entre le noyau et le moteur du monde : table `#[repr(C)]` de fonctions
    `extern "sysv64"` (journal, panne, mémoire, temps, tâches, attente sur une adresse, entrées, écran, magasin,
    options, date, volumes et fichiers, programmes : lancer, arrêter, état, image, entrée, son, demandes et
    réponses ; son du monde ; code machine des circuits, installé en pages exécutables en lecture seule ;
    réseau : prises TCP et UDP pour les visites ; effacer le passé du magasin, droits refusés aux programmes ;
    système : état, confirmer, essayer ; disques entiers (liste, lire, écrire sauf ceux du démarrage et du monde,
    relire la table), variables UEFI, copie du magasin, dossiers créés et supprimés), marque `MAGIE`
    (`VOXMONDA`) à changer quand elle change ;
  - `installation/` — l'installation (bibliothèque `no_std`, utilisée par le moteur du monde, testée sur le Mac
    par `make installation-test`) : table GPT (lue, écrite, sauvegarde d'abord), formatage FAT32, entrée de
    démarrage UEFI (`Boot####`, chemin du disque, `BootOrder`), plans « disque entier » (EFI 1 Gio, un huitième du disque sous 8 Gio, monde sur
    le reste) et « à côté » (EFI partagée, monde dans la plus grande place libre) ;
  - `reseau/` — la pile TCP/IP (bibliothèque `no_std` sans entrées-sorties, utilisée par le noyau, testée sur le
    Mac par `make reseau-test`) : Ethernet, ARP, IPv4, ICMP, UDP, TCP, DHCP, DNS, NTP ; les pilotes de cartes
    (virtio-net, Intel e1000/e1000e, Realtek RTL8111/8168) sont dans `noyau/src/reseau.rs` ;
  - `chiffre/` — la cryptographie (bibliothèque `no_std`, testée sur le Mac par `make chiffre-test` contre
    `/usr/bin/openssl` et les exemples des RFC) : SHA-2, HMAC, HKDF, AES-GCM, ChaCha20-Poly1305, X25519,
    Ed25519, P-256/P-384, RSA, X.509, client TLS 1.3, canal chiffré des antennes, manifestes de mise à jour
    signés. Racines de confiance : `\VOXELASM\RACINES.BIN` (`tools/racines.py`) ;
  - `magasin/` — le magasin du monde (bibliothèque `no_std`, utilisée par le noyau, testée sur le Mac par
    `make magasin-test`) : clés → valeurs en transactions (tout ou rien) dans un journal circulaire de blocs de
    4096 octets avec sommes de contrôle (CRC-32C), deux entêtes alternés, instantanés, nettoyage qui recopie le
    vivant (par petits pas ; journal tenu vers deux fois le vivant, 192 Mio au moins). `copier` : le magasin recopié sur
    un support d'une autre taille (l'installation), dont il prend toute la place. Sur sa propre partition : type MBR `0x7F`, ou GPT `87febcf9-4b6e-4ad0-acbe-800c2a7d7970` ; le noyau
    ne prépare qu'une partition dont les deux premiers blocs sont vides. C'est le seul stockage du monde (FAT32 :
    clés et disques d'échange). `effacer_passe` oublie les instantanés, recopie le vivant et met la place libre
    à zéro (après le chiffrement d'un ancien monde) ;
  - `medias/` — lecture des médias (bibliothèque `no_std`, utilisée par le moteur du monde, testée sur le Mac
    par `make medias-test`) : images PNG, JPEG (séquentiel et progressif) et PPM, sons WAV et FLAC, vidéo AVI
    (MJPEG ou RVB brut, son PCM), rééchantillonnage ; un fichier abîmé donne une erreur, jamais une panique.
    Fichiers d'essai dans `medias/essais`, refaits par `tools/medias-essais.py` avec les outils de macOS
    (`sips`, `afconvert`, ImageIO par `tools/jpeg-progressif.c`) ;
  - `monde/` — le moteur du monde → `VOXELASM/MONDE.ELF` : une bibliothèque (génération, lumière, maillage,
    tramage, joueur, circuits et leur compilation en code x86-64 : toute la logique, testée sur le Mac par
    `make monde-test`) et un exécutable (lien avec le
    noyau, allocateur, `memcpy`…, équipe d'une tâche par cœur, boucle du jeu). Compilé pour la cible
    `x86_64-unknown-linux-musl` (sa bibliothèque `core` utilise SSE ; rien de Linux n'est utilisé), lié par
    `rust-lld` en ELF statique à `0xFFFFFFFFC0000000` (`monde/link.ld`, réglages dans `.cargo/config.toml`). Le
    chargeur le lit, le noyau le projette (droits du noyau, pages protégées selon ses segments) et le lance dans
    une tâche dont les registres SSE sont sauvés ; il prend alors l'écran, le clavier et la souris. Compilé
    **sans zone rouge** (`-C no-redzone=yes`) : avec les droits du noyau, une interruption écrit sous son
    pointeur de pile ; `make` refuse un `MONDE.ELF` qui en utiliserait une.
- Programmes (`programmes/`, espace de travail Cargo à part, sorties dans `build/cargo-programmes`) : exécutables
  ELF statiques à `0x400000` (`programmes/programme.ld`), cible `x86_64-unknown-none` ; bibliothèque Rust
  `programmes/voxel`, bibliothèque C `programmes/libc` (compilée par le `clang` de Xcode,
  `-target x86_64-unknown-none-elf`, et liée par le `rust-lld` fourni avec Rust). `make` les copie dans
  `VOXELASM/A/PROGRAMMES/NOM.ELF`. Entrée par `syscall` (numéro dans `rax`, arguments dans `rdi rsi rdx r10 r8 r9`) ;
  au départ `rdi`/`rsi` = arguments, `rdx` = nombre d'objets hérités (0 entrée, 1 sortie, 2 erreurs).
  Les programmes **Linux** statiques (ELF x86-64 de Linux, reconnus à leurs entêtes : autre chose que des
  `PT_LOAD`, ou relogeables) sont lancés de même, sans machine virtuelle : `noyau/src/processus/linux.rs` (pile
  de départ de Linux, appels système de Linux faits avec les objets, zones, fils et attentes du noyau ; liés
  dynamiquement : l'interprète `PT_INTERP` chargé à `0x7000_0000_0000` ; `fork` (espace recopié), `execve`,
  `wait4`, tubes, `dup2` ; signaux de Linux : gestionnaires, cadre sur la pile, `rt_sigreturn`, groupes ;
  entrée et sortie par un canal, flot d'octets, ou par un terminal, `noyau/src/processus/terminal.rs` :
  `termios`, modes canonique et brut, `/dev/tty`, contrôle des tâches ; `/proc` et `/dev` par `proc.rs` ; `/tmp`
  en mémoire, propre à chaque lancement, par `tmp.rs` ; `/maison` (`HOME`, et
  `/MAISON/…` pour les autres programmes) : le dossier personnel de l'habitant, par `maison.rs`, voir plus bas ;
  réseau : `linux/prises.rs`, `socket`… sur la pile du noyau avec `DROIT_RESEAU`, IPv4 (TCP, UDP, échos), boucle
  locale ; `linux/locales.rs`, prises `AF_UNIX` sans droit particulier (flot, datagrammes, paquets, objets confiés par
  `SCM_RIGHTS` ; un nom est un petit fichier `!<voxprise>NUMÉRO`) ; `linux/alarmes.rs`, `alarm` et `setitimer` ;
  `/etc/resolv.conf` fait par `proc.rs` ; pas encore IPv6 ; `linux/epoll.rs` : `epoll`, `eventfd` ; `linux/verrous.rs` : `flock`, verrous de
  `fcntl`). Racine de Linux : `/SYSTEME/LINUX` (tout
  chemin absolu hors `/SYSTEME`, `/RELEVE`, `NOM:/`), où `make` copie busybox, musl, OpenSSL (`ssl_client`, pour HTTPS) et `apk` (installe d'autres paquets dans cette racine) d'Alpine
  (`tools/racine-linux.py`) ; liens symboliques émulés (petit fichier `!<voxlien>cible` : FAT32 n'en a pas).
  Essais lancés au démarrage : `caisson/linuxessai` (Rust `std`, musl, statique) → `PROGRAMMES/LINUXESSAI.ELF`,
  et le busybox d'Alpine (commandes, et sa coquille `sh -c` avec tubes) ; `terminal essai` (la coquille
  `sh -i` tapée par le programme `terminal` : édition de ligne, Ctrl-C, Ctrl-Z, `kill`, `trap`, `vi`, `less`).
  Dans le monde, option `test-terminal` (un écran posé, le terminal dessus, pris en main ; touches du clavier ; au
  démarrage suivant, le même écran, ou cassé et reposé avec `terminal-casse` ; `terminal-tape=CMD` : une commande
  tapée à la première invite, `_` pour les espaces). L'historique de la coquille
  (`/dev/histoire`) est gardé par son terminal ; le programme `terminal` le range dans la machine
  (`voxel::documents::retenir`, clés `machine/X,Y,Z/PROGRAMME` du magasin, effacées avec la machine).
  Échap lâche un écran pris en main ; Ctrl + Échap envoie Échap à son programme.
  Un fil ne finit jamais au fond d'un appel : l'appel rend `FIN_DU_FIL` et `terminer` (qui prend l'`Arc` du
  processus) est appelé tout en haut, sinon les copies d'`Arc` de la pile fuiraient (espace jamais rendu).
  Chemins : `/SYSTEME/…` est l'emplacement actif (`\VOXELASM\A` ou `B` du volume de démarrage), `/RELEVE/…`
  l'autre, `NOM:/…` un volume nommé, `#N:/…` le volume de la partition N.
  Les **machines** (blocs du monde, `monde/src/blocs.rs`) lancent chacune leur programme (`console`, `pupitre`,
  `calculateur`, `chevalet`, `visionneuse`, `phonographe`, `projecteur`, `antenne`, `caisson`) avec les droits que leur
  propriétaire leur donne (fichiers, `DROIT_DOCUMENTS`, `DROIT_RESEAU`, `DROIT_SON`, `DROIT_LANCER` ; par défaut
  selon la machine) ;
  l'écran lance celui qu'on choisit. Guide pour en écrire : `docs/KIT.md`. La police de la bibliothèque C
  (`programmes/libc/src/police.h`) est produite par `tools/police-c.py` depuis `noyau/src/police.rs`.
- Assembleur : dans Rust (`asm!`, `naked_asm!`, `global_asm!`), seulement là où c'est obligatoire (entrées des
  exceptions et interruptions, registres de contrôle, ports, changement de pile).
- Conventions d'appel : le chargeur suit celle de l'UEFI (`extern "efiapi"`) ; le noyau est appelé en
  `extern "sysv64"` avec `rdi` = `&InfosDemarrage`.
- Le noyau est compilé **sans SSE ni AVX** (cible à calcul flottant logiciel : pas d'état SIMD à sauvegarder à
  chaque interruption ; Rust refuse d'y activer SSE). Le moteur du monde, qui en a besoin, est compilé à part
  (`monde/`, voir plus haut) : `core` y est compilé avec SSE2, pas plus (AVX demanderait `xsave` au noyau).
- Après `ExitBootServices`, plus aucun service de démarrage ; restent les services d'exécution
  (`InfosDemarrage::services_execution`). Les chaînes UTF-16 passées au firmware doivent être à une adresse paire :
  la macro `w!` les place dans un tableau de `u16` (l'EDK2 vérifie l'alignement et s'arrête net sinon).
- `unsafe` : chaque bloc garde la plus petite portée possible ; pas de référence vers un `static mut`
  (utiliser `&raw mut`) ; état partagé derrière `verrou::Verrou`.
- Journal du noyau sur le port série COM1 (lu par les tests) et à l'écran ; l'écran d'erreur (`noyau/src/panne.rs`)
  affiche exceptions et paniques au lieu de redémarrer.
- Pas de GPU : le rendu est **logiciel** (le processeur calcule chaque pixel, en bandes réparties sur tous les
  cœurs) dans l'écran laissé par l'UEFI (GOP).

## Habitants et sécurité (phase M)

- Maison d'un habitant : volume FAT32 en mémoire (`noyau/src/processus/vif.rs`, qui suit les morceaux de 16 Kio
  changés), partagé par les programmes de ses machines **privées** (`comptes::maison` ; partagées ou publiques :
  pas de maison). Le moteur (tâche de `monde/src/maisons.rs`, service `maison` du noyau) le remplit au premier accès
  et le range dans le magasin : `maison/NOM/K.VERSION` puis `maison/NOM/index` (`monde/src/maison.rs`, testé sur le
  Mac), l'index changé dans la dernière transaction. Un index ou un morceau illisible ferme la maison : ne jamais
  la reformater.
- `monde/src/comptes.rs` (bibliothèque, testée sur le Mac) : comptes (clé du monde chiffrée en AES-256-GCM sous
  PBKDF2-HMAC-SHA256, 150 000 tours), `Sceau` (toute valeur du magasin : `VXS1` + nonce + chiffré + étiquette,
  la clé du magasin en données associées), accès (propriétaire, privé/partagé/public, invités, droits des
  machines), journal de sécurité. `monde/src/surete.rs` : toute lecture et écriture du magasin par le moteur
  passe par lui (`surete::lire`, `ecrire`, `cles`) ; jamais d'accès direct au magasin ailleurs. Restent en clair :
  `comptes/*`, `securite/attente`, `securite/migration`. `monde/src/habitants.rs` : accueil, session, écrans
  (H habitants, G réglages), accès vérifiés (ouvrir, casser, programmes), refus du noyau.
- AES-NI et PCLMULQDQ seulement là où SSE2 est compilé (moteur, tests sur le Mac), détectés par `cpuid` ; le
  noyau et les programmes gardent l'AES logiciel.
- Options d'essai : `test-compte=NOM:MDP` (entre sans clavier, ou crée le premier habitant ; `qemu-test` le met
  partout sauf aux essais de l'accueil), `test-comptes` (deux habitants, accès, droits, refus),
  `test-ancien-monde` (pas d'habitant, monde en clair, pour l'essai du chiffrement d'un ancien monde).

## Installation et mises à jour (phase N)

- Système en deux emplacements (`\VOXELASM\A\`, `\VOXELASM\B\`) ; une mise à jour (antenne) s'écrit dans la
  relève puis `systeme::essayer` ; le noyau (`noyau/src/systeme.rs`) confirme quand le monde a tourné 5 s
  (service `systeme`), échoue (retour à l'actif, redémarrage) si le monde ne se lance pas, surveille 180 s ;
  l'écran d'erreur redémarre au bout de 10 s pendant un essai.
- `monde/src/installer.rs` : pause → I (le gardien). Option d'essai `test-installer=entier|a-cote` (premier
  disque possible, sans clavier).
- `tools/autre-systeme.py` : un disque GPT d'« autre système » pour l'essai de l'installation à côté.

## Virtualisation et caisson (phase O)

- `noyau/src/hyperviseur/` : `svm.rs` (AMD-V : VMCB, tables imbriquées NPT, essayé dans QEMU), `vmx.rs` (Intel
  VT-x : VMCS, tables étendues EPT ; **jamais essayé** : QEMU sans KVM n'émule pas VT-x, à essayer sur une
  vraie machine Intel), `pc.rs` (PC émulé : PIC, PIT, port série, CMOS, boîte d'échange `0x5F0`, bus PCI),
  `carte.rs` (carte virtio-net « ancienne », IRQ 11, branchée sur le pont de `noyau/src/reseau.rs` : la vraie
  carte reçoit tout, l'invité a sa MAC `02:56:…` et son DHCP), `disque.rs` (virtio-blk, IRQ 10 : chaque demande
  va au programme du caisson, qui la fait faire au monde ; `monde/src/disque.rs` : morceaux de 64 Kio dans le
  magasin, sous `caisson/X,Y,Z/`), `virtio.rs` (le cœur commun aux deux cartes), `clavier.rs` (contrôleur 8042 et
  clavier PS/2, IRQ 1 : les touches de l'écran graphique), `linux.rs`
  (protocole de démarrage x86 en 64 bits, `tsc_early_khz` ; écran graphique : mémoire d'image 1024 × 768 en
  haut de la mémoire de l'invité, annoncée par `screen_info`), `essai.rs`. Le processeur virtuel est une tâche
  flottante fixée à son cœur (`taches::fixer_sur`) : la VMCB/VMCS et l'état du cœur ne la suivraient pas
  ailleurs. Jamais le cœur 0 (il reçoit les interruptions des périphériques ; dans QEMU multi-fil, un invité
  sur le cœur 0 perd parfois ses tables de pages et la machine redémarre) ; `caisson-coeur=N` l'impose.
- `caisson/` : espace de travail Cargo à part, l'`init` de Linux (Rust `std`, cible `x86_64-unknown-linux-musl`,
  statique ; sorties dans `build/cargo-caisson` ; aussi `linuxessai`, le programme Linux d'essai lancé par le
  système sans machine virtuelle) : coquille `caisson$` (`coffre`, `prendre`, `deposer`, `reseau`,
  `web`, `telecharger`, `confiance`…), modules réseau chargés et DHCP au démarrage, HTTPS par la caisse `chiffre`
  (`reseau.rs`), disque formaté en ext2 s'il est vierge et monté sur `/disque`, Alpine copié dessus
  (`disque.rs`) ; `tools/initramfs.py creer` en fait `VOXELASM/A/CAISSON/INITRD.IMG` (cpio newc, gzip, modules
  dans `/modules`, racines de confiance en `/etc/racines.bin`, Alpine déballé dans `/alpine` : commande
  `alpine [commande]`, par `chroot`). `make` copie le noyau de
  `tools/linux/` en `CAISSON/LINUX.BIN` s'il est là (`make linux-deps`).
- La machine `caisson` (`programmes/caisson`) : terminal 80 × 25 sur son écran, documents du coffre voisin
  servis à Linux par la boîte d'échange ; le réseau si elle a `DROIT_RESEAU` (par défaut) ; un disque de 1 Gio
  rangé dans le monde, effacé quand on casse la machine ; F12 : l'écran graphique de Linux (sa console `tty1`,
  touches au clavier PS/2).
- Options d'essai : `test-caisson` (invité d'essai de l'hyperviseur), `test-linux` (Linux seul, son essai puis
  extinction), `test-caisson-monde` (caisson posé sur un coffre, commandes tapées ; `caisson-web=URL[,URL_TLS]` : page
  et téléchargement depuis ce serveur, et HTTPS ; `caisson-plus=CMD;CMD` : commandes de plus, `_` pour les
  espaces). Dans QEMU :
  `-accel tcg -cpu qemu64,+svm,+npt` (macOS ne prête pas la virtualisation imbriquée).

## Émulation avec un vrai firmware UEFI

`make qemu-test` construit le système et le démarre dans QEMU avec OVMF, le firmware UEFI de référence (EDK2), sans
fenêtre : démarrage (q35 avec NVMe et USB : clavier, souris, clé, concentrateur, branchement à chaud ;
ancienne machine pc avec PS/2 ; 6 Gio de mémoire), le monde (chargé, généré, dessiné ; en survie, sol creusé et
ramassé dans le sac ; en création, bloc posé et cassé à la souris USB et au clavier PS/2 ; option `graine=N` pour
imposer la graine d'un nouveau monde, tirée au hasard sinon ; option `sans-monde`
pour ne pas le lancer ; le bureau : documents, coffres-dossiers, index, incinérateur, quai d'échange avec une
clé USB, programme sur un écran du monde, toile, bobine et cristal sonore ouverts, sept machines et l'exemple C
posés sur leurs coffres et utilisés, option `test-bureau` ; un banc de circuits, compteur compilé comparé à
l'interprète, machine allumée par un levier, option `test-circuits`), son
(carte Intel HD Audio enregistrée par QEMU dans un WAV puis mesurée : ton de 440 Hz, sons du monde et d'un
programme ; option `test-son`), réseau (cartes virtio-net, e1000 et e1000e contre `tools/reseau-essai.py` et
`openssl s_server` sur le Mac : DHCP, DNS, NTP, TCP, UDP, écho, TLS 1.3 ; options `test-reseau=ip:port`,
`dns=`, `ntp=`, `ip=a.b.c.d/masque[/passerelle]`), paquets d'Alpine (`apk` contre un dépôt d'essai signé fait par `tools/depot-essai.py` ; option
`test-script=CHEMIN` : un script donné à la coquille d'Alpine, avec tous les droits), l'antenne (mise à jour signée et téléchargement, option
`test-antenne=…` ; deux machines reliées par un câble : lettres chiffrées, document envoyé, visite du monde de
l'autre, options `antenne-hote=CODE`, `test-visite`, `nom=`), mises à jour A/B (relève bonne, noyau illisible,
moteur abîmé, panique pendant l'essai), installation (disque NVMe vide, à secteurs de 512 et de 4096 octets, et à côté d'un autre système ; puis le
disque démarre seul par son entrée UEFI, variables du firmware dans une mémoire flash qu'on écrit), habitants (écran d'accueil au clavier, mauvais
mot de passe, essai des comptes, rien de lisible dans le magasin, ancien monde chiffré), programmes d'essai (Rust et C : fils, fautes isolées, fichiers, canaux, mémoire
partagée, signaux, droits ; option `sans-programmes` pour ne pas les lancer), bouton d'alimentation qui éteint
la machine, fichiers écrits sur trois disques puis vérifiés par `fsck_msdos`, démarrage depuis une clé USB
derrière un concentrateur (`PAR_USB=1`), extinction, redémarrage et écran
d'erreur (options `test-…` dans `OPTIONS.TXT`, voir `noyau/src/main.rs`). Captures et journaux dans `build/qemu/`. C'est le test à faire avant chaque commit.
Ses démarrages se font en trois séries à la fois (`serie_a`, `serie_b`, `serie_c` ; `SERIES=1` : l'une après
l'autre), chacune avec son moniteur, ses ports et son dossier de travail ; les vérifications viennent après, sur les
journaux. Ses images FAT32 sont faites par `tools/fat32.py` (comme celle de `make image` ; la première par macOS), de 128 Mio, ou de 1 Gio avec `MIO=1024`.
Il coupe aussi le courant (QEMU tué net) pendant que le magasin écrit, et vérifie au démarrage suivant que rien
de validé n'est perdu et que la partie est reprise (option `test-coupure`).
`make qemu` démarre l'image dans une fenêtre, journal du noyau dans le terminal ; son disque (`build/qemu.img`)
est gardé, donc le monde aussi (`QEMU_NEUF=1` pour repartir de zéro).
Le processeur est virtualisé par macOS (`-accel hvf`) quand le Mac le permet ; `ACCEL=tcg` force l'émulation
(utile pour vérifier que rien ne dépend de la machine). La machine virtuelle a 4 cœurs (`SMP=1` pour un seul).
La logique du moteur du monde se vérifie sur le Mac (`make monde-test`, lancé aussi par `make qemu-test` ;
`MONDE_IMAGE=build/essais/x.ppm` y ajoute une image dessinée par le moteur) ; pour le reste du système, QEMU est le
banc d'essai. Un test sur vraie machine reste nécessaire à chaque étape importante.

## Arborescence

- `demarrage/`, `chargeur/`, `noyau/`, `appels/`, `services/`, `monde/`, `magasin/`, `installation/` — le système (voir plus haut) ;
  `Cargo.toml`, `Cargo.lock`, `.cargo/`
- `programmes/` — bibliothèques Rust et C pour les programmes, programmes des machines, programmes d'essai
- `v1/` — la version 1 en assembleur NASM, avec son Makefile, son banc d'essai macOS et ses tests ; ses règles
  propres (PE32+ écrit à la main, code indépendant de la position, convention Microsoft x64, contexte par cœur
  dans `rbp`…) sont décrites dans l'historique de ce fichier (étiquette `v1-assembleur`)
- `assets/` — ressources originales du jeu
- `docs/` — feuille de route (`PLAN.md`), démarrage, installation, kit de développement (`KIT.md`) ; `docs/historique/` : plan de la version 1
- `caisson/` — l'`init` du Linux du caisson et le programme Linux d'essai (espace de travail Cargo à part)
- `tools/` — scripts du projet ; `tools/rust/`, `tools/qemu/`, `tools/nasm/`, `tools/racines/`, `tools/linux/` construits par
  les scripts (ignorés)
- `cles/` — la clé privée des mises à jour (`maj.cle`, créée par `make`, ignorée par git : ne jamais la publier) ;
  sa clé publique (`build/maj.pub`) est fixée dans le programme antenne. `tools/maj.py signer` prépare une
  mise à jour (manifeste SHA-256 signé en Ed25519)
- `build/` — sorties : `cargo/`, `esp/` (arborescence de la partition EFI : `EFI/BOOT/BOOTX64.EFI`,
  `VOXELASM/A/…`), `voxelasm.img`, `qemu/` (ignoré par git)

## Commandes

- `make rust-deps` — installe Rust dans `tools/rust/` (une seule fois)
- `make` — construit le chargeur, le noyau et les programmes, et `build/esp/`
- `make image` — crée `build/voxelasm.img` (`tools/image.py`) : table MBR, partition 1 FAT32 (le système,
  `SYSTEME_MIO`, 1024 par défaut), partition 2 magasin du monde (`MAGASIN_MIO`, 256 par défaut), prête à écrire sur une clé USB
- `make qemu-deps` — compile QEMU + OVMF dans `tools/qemu/` (une seule fois, ~20 min) ; `make racines-deps` —
  télécharge les racines de confiance de Mozilla dans `tools/racines/` (fait par `make` s'il le faut) ;
  `make linux-deps` — télécharge le noyau Linux du caisson dans `tools/linux/` (fait par `make qemu-test`)
- `make monde-test` — tests du moteur du monde sur le Mac ; `make magasin-test` — tests du magasin (coupures de
  courant simulées ; `MAGASIN_LONG=1` pour la longue chasse aux cas rares, 2 min) ; `make medias-test` — tests des
  médias (fichiers d'essai, et des milliers de copies abîmées) ; `make reseau-test` — tests de la pile TCP/IP ;
  `make installation-test` — tests de l'installation (GPT, FAT32, entrée UEFI) et des emplacements A/B ;
  `make chiffre-test` — tests de la cryptographie (et de TLS contre `openssl s_server`)
- `make qemu-test` — test automatique dans QEMU/OVMF ; `make qemu` — même chose dans une fenêtre
- `make v1`, `make v1-run`, `make v1-image`, `make v1-qemu-test`, `make v1-qemu-test-systeme` — la version 1
  (`make deps` d'abord pour NASM) ; ses sorties vont dans `v1/build/`
- `make clean` — supprime `build/`
