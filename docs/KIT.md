# Kit de développement : écrire une machine

Une **machine** est un bloc du monde qui fait tourner un programme. On la fabrique à l'établi, on la pose, elle
s'allume : son programme démarre, et son image apparaît sur la face du bloc tournée vers le joueur. Un clic
droit la prend en main : le clavier et la souris vont au programme. Échap la lâche (Ctrl + Échap envoie Échap
au programme).

Le système livre huit machines, chacune avec son bloc et sa recette (un écran et ce qui fait son métier) :

| Machine | Programme | Ce qu'elle fait |
|---|---|---|
| Console | `CONSOLE.ELF` | interpréteur de commandes : documents du coffre, calcul, heure, programmes |
| Pupitre d'écriture | `PUPITRE.ELF` | éditeur de texte pour les carnets du coffre |
| Calculateur | `CALCULATEUR.ELF` | touches à cliquer ou clavier, derniers calculs |
| Chevalet | `CHEVALET.ELF` | peinture (pinceau, gomme, pot), toile rangée en PNG |
| Visionneuse | `VISIONNEUSE.ELF` | toiles du coffre (PNG, JPEG, PPM), défilement |
| Phonographe | `PHONOGRAPHE.ELF` | cristaux sonores du coffre (WAV, FLAC) |
| Projecteur | `PROJECTEUR.ELF` | bobines du coffre (AVI en JPEG animé ou RVB, avec son) |
| Antenne | `ANTENNE.ELF` | visites entre mondes, boîte aux lettres chiffrée, téléchargements, mises à jour |

L'**écran** est la machine à tout faire : posé, il propose les programmes de `/SYSTEME/PROGRAMMES` (ceux du
système et les vôtres).

`/SYSTEME` est l'emplacement du système qui tourne (`\VOXELASM\A` ou `\VOXELASM\B` du volume de démarrage) et
`/RELEVE` l'autre, où s'écrit une mise à jour ; `#N:/chemin` désigne le volume de la partition N. Le module
`voxel::systeme` donne l'état (`etat()` : emplacement, relève, essai en cours, retour à la version d'avant),
prépare la relève (`preparer_releve()` : elle reçoit une copie du système) et la fait essayer au prochain
démarrage (`essayer()`, appel `SYSTEME`, 48, qui demande `DROIT_ECRIRE`). C'est par lui qu'on fait tourner un programme qu'on a écrit.

## Ce qu'une machine peut faire

| Quoi | Rust (`voxel`) | C (`voxel.h`) |
|---|---|---|
| Son image dans le monde (au plus 1280 × 800) | `ecran::ouvrir(l, h)`, `Ecran::montrer` | `voxel_ecran`, `voxel_montrer` |
| Dessin | `Ecran::rectangle`, `texte`, `trait_`, `image`, `cadre` | `voxel_rectangle`, `voxel_texte` |
| Clavier et souris (quand elle est prise en main) | `ecran::entree(delai_ms)`, `ecran::touches` | `voxel_entree`, `V_TOUCHE_…` |
| Son (48 kHz, stéréo, entendu depuis la machine) | `son::donner`, `son::jouer`, `lecteur::Sortie` | `voxel_son` |
| Documents du coffre posé contre elle | `documents::liste`, `lire`, `lire_tout`, `ecrire` | `voxel_documents`, `voxel_document_lire`, `voxel_document_ecrire` |
| Images, sons et vidéos | caisse `medias` (`image`, `son`, `avi`) | — |
| Écrire une toile | `png::coder` | — |
| Calcul d'une expression | `calcul::evaluer` | — |
| Le circuit qui touche la machine | `circuit::entree`, `etat`, `sortie` | `voxel_circuit_entree`, `voxel_circuit_sortie` |
| Fichiers, fils, canaux, signaux, autres programmes | `fichier`, `fil`, `canal`, `signal`, `processus` | `stdio.h`, `pthread.h`, `signal.h`, `unistd.h` |
| Réseau : état, noms, TCP, UDP, écho | `reseau::etat`, `resoudre`, `Tcp`, `Ecouteur`, `Udp`, `echo` | `voxel_reseau_etat`, `voxel_resoudre`, `voxel_connecter`, `voxel_ecouter`, `voxel_udp…`, `voxel_echo` |
| Pages web (HTTP et HTTPS) | `http::obtenir(url)` | — |
| Connexion chiffrée (TLS 1.3) | `tls::Tls::connecter(nom, port, …)` | — |
| Visites et liens chiffrés entre antennes | `antenne::ouvrir`, `visiter`, `dire`, `Lien` | — |
| Hasard (du processeur) | `tls::hasard` | `voxel_aleatoire` |
| Une machine virtuelle Linux (le caisson) | `caisson::Caisson::demarrer`, `lire`, `taper`, `demande`, `repondre` | — |
| Un terminal texte (séquences ANSI, couleurs, dessin sur l'écran, touches) | `terminal::Terminal::new(colonnes, lignes)`, `recevoir`, `octets_touche`, `dessiner` | — |
| Le terminal donné à un programme (écho, Ctrl-C, mode brut) | `terminal::ouvrir(colonnes, lignes)`, `Maitre::lire`, `taper`, `regler`, `histoire`, `poser_histoire` | — |
| Ce que ce programme garde dans sa machine (64 Kio au plus, chiffré dans le monde, effacé avec elle) | `documents::memoire()`, `documents::retenir(octets)` | — |
| Le dossier personnel de l'habitant (machine privée ; droit « fichiers » ; 64 Mio au plus, chiffré dans le monde) | les fichiers de `/MAISON/…` | les fichiers de `/MAISON/…` |

### Le réseau

Les machines qui en ont besoin (console, antenne, écran) ont le droit `DROIT_RESEAU` ; l'antenne a aussi celui des fichiers (mises à jour). Une connexion TCP se lit et s'écrit comme un fichier (`Tcp::lire`,
`ecrire_tout` ; en C `read`, `write`), et se ferme quand on la lâche :

```rust
let ip = voxel::reseau::resoudre("exemple.org", 5000)?;   // DNS (ou une adresse « a.b.c.d »)
let page = voxel::http::obtenir("https://exemple.org/")?; // HTTP ou HTTPS, redirections suivies
let mut t = voxel::tls::Tls::connecter("exemple.org", 443, 5000)?; // TLS 1.3 seul
```

TLS 1.3 vérifie le certificat du serveur jusqu'à une racine de confiance (celles de Mozilla, dans
`/SYSTEME/RACINES.BIN`), et son nom : un serveur inconnu ou mal nommé est refusé. Suites AES-GCM et
ChaCha20-Poly1305, échanges X25519 et P-256, signatures ECDSA, RSA-PSS, RSA PKCS#1 et Ed25519 ; tout est écrit
dans la caisse `chiffre`, sans bibliothèque extérieure. L'heure vient de NTP (`temps::date`), ce qui permet de
vérifier les dates des certificats.

### L'antenne

L'antenne du monde ouvre ses visites sur le port 7700, annonce les mondes ouverts au réseau local (UDP 7701),
et les programmes antenne gardent une boîte aux lettres sur le port 7702. Deux antennes se parlent par un
`antenne::Lien` : clés éphémères X25519, clés de session tirées du **code d'ami** (HKDF), messages
ChaCha20-Poly1305. Sans le bon code, le premier message ne s'ouvre pas et l'autre côté ferme.

### Le caisson

`caisson::Caisson::demarrer(mio, ligne)` fait tourner Linux (`/SYSTEME/CAISSON/LINUX.BIN` et son disque
mémoire `INITRD.IMG`) dans une machine virtuelle du noyau : AMD-V ou Intel VT-x, sinon `EVIRTUALISATION`. Sa
console est un port série, qu'on lit (`lire`) et où l'on tape (`taper`). Les programmes de Linux demandent des
fichiers au monde par une **boîte d'échange** (ports `0x5F0`–`0x5F7`, `appels::caisson::BOITE`) : chaque
demande arrive au programme (`demande`), qui y répond (`repondre`) ; le caisson du monde s'en sert pour les
documents du coffre voisin (commandes `coffre`, `prendre`, `deposer` de son Linux, dans `caisson/init`). Lâcher
l'objet arrête la machine virtuelle.

Si le programme a `DROIT_RESEAU`, Linux a une carte réseau (virtio-net) branchée par le noyau sur le réseau de
la machine : il y prend sa propre adresse par DHCP, comme un ordinateur de plus. Son `init` le fait au démarrage
et donne `reseau`, `web URL [fichier]`, `telecharger URL [nom]` (HTTP et HTTPS, par le TLS 1.3 de la caisse
`chiffre`, racines de Mozilla) et `confiance certificat` (une racine de plus). `alpine [commande]` entre dans
Alpine Linux : `apk add …` y installe les logiciels d'Alpine.

`Caisson::demarrer_avec_disque(mio, ligne, disque_mio)` donne aussi un disque à Linux (`/dev/vda`) ; ses
demandes arrivent au programme (`disque_demande`, réponse par `disque_finir`), qui les fait faire au monde
(`documents::disque_lire`, `disque_ecrire` : le disque de la machine, rangé dans le magasin, effacé quand on
la casse). Le caisson du monde le fait (1 Gio) : son Linux le formate en ext2, le monte sur `/disque` et y
installe Alpine, qui y garde ce qu'on installe.

Linux a aussi un écran graphique (1024 × 768) : `Caisson::ecran(&mut image)` en copie l'image
(`ECRAN_LARGEUR` × `ECRAN_HAUTEUR` points), et `Caisson::clavier(&codes_ps2(usage, appuyee))` envoie une
touche à son clavier PS/2. Dans le caisson du monde, F12 passe de l'un à l'autre. Un programme peut changer la
taille de son image sans nouvelle mémoire : `ecran::ouvrir` avec une taille qui tient dans la première garde
la même adresse.

### Les documents du coffre

Les documents d'une machine sont ceux du **coffre posé contre elle** : sur un côté, dessous ou dessus. Ranger
des toiles dans le coffre d'une visionneuse, c'est les lui donner. Un programme peut :

- **lister** les documents du coffre, dans l'ordre de ses cases (numéro, genre, taille, date, nom) ;
- **lire** un document, par morceaux d'au plus 1 Mio ;
- **écrire** un nouveau document : il entre dans le coffre (le nom dit son genre : `.txt` donne un carnet,
  `.png` une toile, `.flac` un cristal…) ;
- **réécrire un carnet** du coffre (les autres documents ne sont jamais écrasés ; une nouvelle version est un
  nouveau document).

Une écriture est faite en une transaction du magasin : une coupure de courant laisse l'ancien document ou le
nouveau, jamais un mélange. Ce droit (`DROIT_DOCUMENTS`) n'est donné qu'aux programmes des machines.

### Les droits d'une machine

Le propriétaire d'une machine (celui qui l'a posée) règle ses droits en la visant (G) : fichiers (lire et
écrire hors du monde), coffre (`DROIT_DOCUMENTS`), réseau (`DROIT_RESEAU`), son (`DROIT_SON` : jouer un son
demande ce droit), programmes (`DROIT_LANCER` : en lancer d'autres, qui ont au plus les droits du premier). Un appel sans le droit voulu rend `EDROIT` et s'inscrit au
journal de sécurité ; un programme doit s'en passer sans tomber. Le coffre voisin n'est ouvert au programme que
si tous ceux qui peuvent se servir de la machine peuvent l'ouvrir : une machine publique posée sur un coffre
privé reçoit `EDROIT`.

### Le circuit

Une machine fait partie des circuits du monde qui la touchent. Alimentée, elle se rallume si son programme
était arrêté ; le programme peut lire si elle est alimentée (`circuit::entree`), et alimenter ses six voisins
(`circuit::sortie(true)`) : une lampe, une porte, un vérin, une autre machine. Exemple : la commande `COURANT 1`
de la console.

## Une machine en Rust

Un programme est un paquet de l'espace de travail `programmes/` (ajoutez-le à `members` dans
`programmes/Cargo.toml` et à `PROG_RUST` dans le `Makefile`) :

```toml
# programmes/horloge/Cargo.toml
[package]
name = "horloge"
version.workspace = true
edition.workspace = true
license.workspace = true

[[bin]]
name = "horloge"
test = false
bench = false

[dependencies]
voxel = { path = "../voxel" }
```

```rust
// programmes/horloge/src/main.rs
#![no_std]
#![no_main]

use voxel::ecran::{self, ENTREE_TOUCHE};
use voxel::{documents, format, temps};

voxel::principal!(principal);

fn principal() -> i32 {
    let Ok(mut e) = ecran::ouvrir(200, 80) else { return 1 };
    loop {
        let d = temps::date() % 86400;
        e.cadre("HORLOGE", "ENTREE : noter l'heure", 0x182028, 0x30485A);
        e.texte(20, 30, &format!("{:02}:{:02}:{:02}", d / 3600, d / 60 % 60, d % 60), 3, 0xF0E0A0);
        e.montrer();
        if let Some(x) = ecran::entree(500)
            && x.genre == ENTREE_TOUCHE
            && x.appuyee != 0
            && x.usage == ecran::touches::ENTREE
        {
            let _ = documents::ecrire(0, "heure.txt", format!("{:02}:{:02}\n", d / 3600, d / 60 % 60).as_bytes());
        }
    }
}
```

Les sept machines du système sont des exemples complets (`programmes/console`, `pupitre`, `calculateur`,
`chevalet`, `visionneuse`, `phonographe`, `projecteur`). Pour lire des médias, ajoutez
`medias = { path = "../../medias" }` aux dépendances.

## Une machine en C

Tout fichier `programmes/c/*.c` devient un programme (`NOM.ELF`), compilé par le `clang` de Xcode avec la
bibliothèque C du système. Exemple complet : `programmes/c/registre.c`, qui montre les documents du coffre et en
écrit la liste dans un carnet.

```c
#include <stdio.h>
#include <voxel.h>

int main(void) {
    uint32_t *im = voxel_ecran(200, 60);
    struct voxel_document d[16];
    for (;;) {
        int n = voxel_documents(d, 16);
        voxel_rectangle(im, 200, 60, 0, 0, 200, 60, 0x202830);
        char t[32];
        snprintf(t, sizeof t, "%d documents", n);
        voxel_texte(im, 200, 60, 8, 24, t, 2, 0xFFFFFF);
        voxel_montrer();
        struct voxel_entree e;
        voxel_entree(&e, 1000);
    }
}
```

## Un programme Linux

Le système lance aussi les programmes Linux tels quels, sans machine virtuelle : un ELF x86-64 de Linux,
statique ou lié dynamiquement à musl (comme les paquets d'Alpine), copié dans `PROGRAMMES` comme les autres.
Pour un programme lié dynamiquement, ses bibliothèques sont cherchées dans la racine de Linux,
`/SYSTEME/LINUX` (`/lib/…` y est `/SYSTEME/LINUX/lib/…`) : musl y est déjà, avec busybox. Il reçoit ses arguments et
son environnement comme sous Linux ; ce qu'il écrit sur la sortie va au journal ; ses fichiers sont ceux des
volumes (`/SYSTEME/…`, `NOM:/…`), avec les droits que la machine lui donne ; fils, verrous, temps et mémoire
marchent comme d'habitude, et aussi `fork`, `execve`, les tubes : la coquille de busybox tourne
(`busybox sh -c '… | …'`), et les signaux (`trap`, `kill`, Ctrl-C). Lancé par un autre programme, ses
objets 0, 1 et 2 sont l'entrée, la sortie et les erreurs : un canal y est un flot d'octets, un terminal
(`terminal::ouvrir`) un vrai terminal, que le programme règle (le programme `terminal` donne ainsi la coquille
de busybox, `vi`, `less` sur un écran du monde). Il trouve `/proc` (processus, mémoire,
processeurs), `/tmp` (en mémoire, à lui et à ses descendants seulement) et `/maison`, son `HOME` (le dossier
personnel de l'habitant, gardé dans le monde ; sur une machine partagée, `HOME` est `/tmp`). Avec `DROIT_RESEAU`, il a
aussi le réseau : `socket` et la suite en IPv4 (TCP, UDP, `ping`), `127.0.0.1` compris, noms par
`/etc/resolv.conf` ; `wget`, `nc`, `nslookup` et `ping` marchent sur un écran. `epoll`, `eventfd` et les verrous de fichiers (`flock`,
`fcntl`) y sont aussi. `apk add NOM` installe un logiciel d'Alpine dans `/SYSTEME/LINUX` (droits « fichiers » et
« réseau » ; la moitié de la place du système au plus, pour laisser celle d'une mise à jour : environ 450 Mo avec la
partition de 1 Gio, une vingtaine avec une ancienne de 128 Mio). Pas encore : IPv6,
l'écran (un programme Linux n'a pas l'image d'une machine). Exemple : `caisson/linuxessai`, du Rust ordinaire compilé pour
`x86_64-unknown-linux-musl` (`make` le copie en `LINUXESSAI.ELF`).

## Construire et essayer

```bash
make            # construit tout ; les programmes vont dans build/esp/VOXELASM/A/PROGRAMMES
make qemu       # démarre le système dans une fenêtre
```

Dans le monde : fabriquez un écran (ou mode création), posez-le, choisissez votre programme dans la liste. Ce
que le programme écrit (`println!`, `printf`) va au journal du système, sur le port série.

Pour une vraie machine : copiez le `.ELF` dans `\VOXELASM\A\PROGRAMMES` de la clé de démarrage (l'emplacement
nommé par `\VOXELASM\ETAT.TXT`, `actif A` au départ).

## Sous le capot

- Appel système `MONDE` (`appels::MONDE`, 37) : le programme envoie une demande (`appels::monde`), le noyau la
  garde et l'endort ; le monde la prend à l'image suivante (`services::programme_demande`), y répond tout de
  suite (liste) ou après un travail de fond dans le magasin (lecture, écriture), et le noyau réveille le
  programme (`services::programme_repondre`). Délai d'attente : 10 s.
- Une machine est isolée comme tout programme : sa mémoire est à elle, une faute ne touche qu'elle, et elle
  ne voit que le coffre posé contre elle.
- Caisson (appel `CAISSON`, 49) : l'hyperviseur du noyau (`noyau/src/hyperviseur/` : `svm.rs` pour AMD-V et
  ses tables imbriquées, `vmx.rs` pour Intel VT-x et ses tables étendues) émule un petit PC (contrôleurs
  d'interruptions, minuterie, port série, horloge CMOS, boîte d'échange) et démarre Linux directement en mode
  64 bits ; son processeur virtuel est une tâche fixée à un cœur. Sa carte réseau virtio-net (bus PCI émulé)
  passe par un pont du noyau : la vraie carte reçoit tout, les trames du caisson (sa propre adresse MAC) ne
  vont qu'à lui. Son disque virtio-blk ne garde rien dans le noyau : chaque demande va au programme, puis au
  monde.
- Réseau : la pile TCP/IP vit dans le noyau (caisse `reseau`, sans entrées-sorties, testée sur le Mac) ; une
  tâche y passe les trames de la carte (virtio-net, Intel e1000 et e1000e, Realtek RTL8111/8168). Les appels
  38 à 46 donnent aux programmes des prises (objets comme les fichiers) ; le moteur du monde a le service
  `reseau` pour ses visites.
