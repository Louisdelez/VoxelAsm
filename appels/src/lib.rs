//! Le contrat entre le noyau et les programmes (mode utilisateur) : numéros des appels système, codes d'erreur,
//! droits et signaux. Partagé par le noyau et par la bibliothèque des programmes (`programmes/voxel`) ; la
//! bibliothèque C (`programmes/libc`) en reprend les valeurs dans `voxel.h`.
//!
//! Un appel système : instruction `syscall`, numéro dans `rax`, arguments dans `rdi`, `rsi`, `rdx`, `r10`,
//! `r8`, `r9` ; le résultat revient dans `rax` (négatif : une erreur `-E…`). `rcx` et `r11` sont perdus.
//!
//! Démarrage d'un programme (fil principal) : `rdi` = adresse des arguments (texte UTF-8), `rsi` = leur longueur,
//! `rdx` = nombre d'objets transmis par le parent (numéros 3, 4…) ; la pile est alignée comme après un `call`.
//! Objets ouverts au départ : 0 entrée (vide pour l'instant), 1 sortie et 2 erreurs (le journal du système).

#![no_std]

/// Change à chaque modification de ce contrat.
pub const VERSION: u32 = 12;

// --- Appels système ---------------------------------------------------------------------------------------------

/// `quitter(code)` : fin du processus (tous ses fils).
pub const QUITTER: u64 = 0;
/// `ecrire(objet, adresse, longueur)` → octets écrits.
pub const ECRIRE: u64 = 1;
/// `lire(objet, adresse, longueur)` → octets lus (0 : fin).
pub const LIRE: u64 = 2;
/// `ouvrir(chemin, longueur, mode)` → objet. Modes : [`LECTURE`], [`ECRITURE`] (crée ou vide), [`AJOUT`].
pub const OUVRIR: u64 = 3;
/// `fermer(objet)`.
pub const FERMER: u64 = 4;
/// `ceder()` : laisse passer les autres.
pub const CEDER: u64 = 5;
/// `dormir(millisecondes)`.
pub const DORMIR: u64 = 6;
/// `temps()` → nanosecondes depuis le démarrage.
pub const TEMPS: u64 = 7;
/// `projeter(pages)` → adresse de `pages` pages neuves (remises à zéro), lisibles et inscriptibles.
pub const PROJETER: u64 = 8;
/// `retirer(adresse, pages)`.
pub const RETIRER: u64 = 9;
/// `lancer(chemin, longueur, arguments, longueur, droits, objets)` → numéro du processus. `objets` : adresse
/// d'une liste de numéros d'objets (u32) terminée par `u32::MAX`, transmis dans l'ordre (3, 4…), ou 0. Pour un
/// programme Linux, les trois premiers deviennent son entrée, sa sortie et ses erreurs (0, 1, 2) : un canal y
/// est lu et écrit comme un flot d'octets ; un terminal ([`terminal`]) devient le sien (premier plan, `/dev/tty`).
pub const LANCER: u64 = 10;
/// `attendre(processus)` → son code de fin (`FIN_PAR_SIGNAL + n` s'il a été arrêté par le signal `n`).
pub const ATTENDRE: u64 = 11;
/// `numero()` → numéro du processus.
pub const NUMERO: u64 = 12;
/// `fil(entree, pile, argument)` → numéro du fil ; le fil commence dans `entree(argument)` sur `pile`.
pub const FIL: u64 = 13;
/// `fin_fil()` : fin du fil qui appelle (le processus finit avec son dernier fil, code 0).
pub const FIN_FIL: u64 = 14;
/// `gerer_signal(signal, gestionnaire)` : 0 = action par défaut, 1 = ignorer, sinon l'adresse d'une fonction
/// `gestionnaire(signal, contexte)` qui finit par [`RETOUR_SIGNAL`]`(contexte)`.
pub const GERER_SIGNAL: u64 = 15;
/// `envoyer_signal(processus, signal)`.
pub const ENVOYER_SIGNAL: u64 = 16;
/// `retour_signal(contexte)` : reprend là où le signal a interrompu le fil.
pub const RETOUR_SIGNAL: u64 = 17;
/// `canal()` → deux objets reliés (bas et haut du résultat) : ce qu'on envoie dans l'un se reçoit dans l'autre.
pub const CANAL: u64 = 18;
/// `envoyer(objet, adresse, longueur)` : un message (au plus [`MESSAGE_MAX`] octets) ; attend s'il y a déjà
/// [`MESSAGES_MAX`] messages en attente.
pub const ENVOYER: u64 = 19;
/// `recevoir(objet, adresse, longueur, delai_ms)` → longueur du message (attend au plus `delai_ms`,
/// `u64::MAX` : sans limite) ; [`EVIDE`] si rien n'est arrivé, [`EFERME`] si l'autre bout est fermé.
pub const RECEVOIR: u64 = 20;
/// `partage(pages)` → objet : une mémoire partageable entre processus.
pub const PARTAGE: u64 = 21;
/// `projeter_partage(objet)` → adresse où la mémoire partagée est vue.
pub const PROJETER_PARTAGE: u64 = 22;
/// `regler_fs(adresse)` : base du segment FS du fil (données propres à chaque fil).
pub const REGLER_FS: u64 = 23;
/// `attendre_adresse(adresse, valeur, delai_ms)` : dort tant que le mot de 32 bits à `adresse` vaut `valeur`
/// (au plus `delai_ms`) ; de quoi faire verrous et attentes entre fils.
pub const ATTENDRE_ADRESSE: u64 = 24;
/// `reveiller_adresse(adresse)` : réveille les fils qui attendent sur `adresse`.
pub const REVEILLER_ADRESSE: u64 = 25;
/// `dossier(chemin, longueur, tampon, longueur)` → octets écrits : les noms, un par ligne (`/` à la fin des
/// dossiers).
pub const DOSSIER: u64 = 26;
/// `fil_numero()` → numéro du fil.
pub const FIL_NUMERO: u64 = 27;
/// `supprimer(chemin, longueur)`.
pub const SUPPRIMER: u64 = 28;
/// `creer_dossier(chemin, longueur)`.
pub const CREER_DOSSIER: u64 = 29;
/// `taille(objet)` → taille d'un fichier ouvert.
pub const TAILLE: u64 = 30;
/// `positionner(objet, position)` → nouvelle position dans un fichier ouvert (`u64::MAX` : la position
/// actuelle, sans la changer).
pub const POSITIONNER: u64 = 31;
/// `date()` → secondes depuis le 1er janvier 1970 (heure de l'horloge de la machine).
pub const DATE: u64 = 32;
/// `ecran(largeur, hauteur)` → adresse de l'image du programme : `largeur × hauteur` pixels de 32 bits
/// (`0x00RRVVBB`), ligne par ligne. Le monde la montre sur l'écran posé où tourne le programme. Au plus
/// [`ECRAN_LARGEUR_MAX`] × [`ECRAN_HAUTEUR_MAX`] ; un nouvel appel remplace l'image précédente (une image qui
/// tient dans la précédente en garde la mémoire et l'adresse).
pub const ECRAN: u64 = 33;
/// `montrer()` : l'image est prête, le monde peut la prendre.
pub const MONTRER: u64 = 34;
/// `entree(adresse, delai_ms)` → 1 : une [`Entree`] (clavier ou souris) est écrite à `adresse` ; [`EVIDE`] si
/// rien n'est arrivé dans le délai (`u64::MAX` : sans limite). Le programme ne reçoit clavier et souris que
/// quand le joueur a pris en main son écran.
pub const ENTREE: u64 = 35;
/// `son(adresse, trames, delai_ms)` → trames prises : `trames` paires (gauche, droite) de `i16` à 48 kHz. Le
/// son part de l'écran du programme, dans le monde (plus fort de près). Attend qu'il y ait de la place au plus
/// `delai_ms` (`u64::MAX` : sans limite) ; [`EVIDE`] si rien n'a pu être pris. Droit [`DROIT_SON`].
pub const SON: u64 = 36;
/// Fréquence du son des programmes, et ce qu'il peut attendre d'être joué (une demi-seconde).
pub const SON_FREQUENCE: u32 = 48_000;
pub const SON_TRAMES_MAX: u64 = 24_000;
/// `monde(requete, longueur, reponse, capacite, delai_ms)` → taille de la réponse : une demande au monde (voir
/// [`monde`]), pour un programme qui tourne sur une machine posée dans le monde (droit [`DROIT_DOCUMENTS`]). La
/// réponse est écrite à `reponse` (au plus `capacite` octets : une taille rendue plus grande dit qu'elle est
/// coupée). Erreurs du monde en négatif ; [`EVIDE`] si le monde n'a pas répondu dans le délai.
pub const MONDE: u64 = 37;
pub const MONDE_REQUETE_MAX: u64 = 8 << 20;

// --- Réseau (droit DROIT_RESEAU) ---------------------------------------------------------------------------------
// Une adresse IPv4 a.b.c.d se passe en nombre : (a << 24) | (b << 16) | (c << 8) | d.

/// `(sortie: *mut EtatReseau)` → 0 ; `ERESEAU` sans carte.
pub const RESEAU_ETAT: u64 = 38;
/// `(nom, longueur, délai ms)` → adresse IPv4 (DNS ; une adresse écrite « a.b.c.d » est rendue telle quelle).
pub const RESOUDRE: u64 = 39;
/// `(adresse, port, délai ms)` → objet : une connexion TCP établie. On y lit et écrit par `LIRE` et `ECRIRE`
/// (`LIRE` rend 0 quand l'autre a fermé), `RECEVOIR` attend au plus un délai ; `FERMER` la ferme proprement.
pub const CONNECTER: u64 = 40;
/// `(port)` → objet : un port TCP écouté.
pub const ECOUTER: u64 = 41;
/// `(écouteur, délai ms)` → objet : une connexion entrante.
pub const ACCEPTER: u64 = 42;
/// `(port ; 0 : un port libre)` → objet : une prise UDP.
pub const UDP_OUVRIR: u64 = 43;
/// `(prise, adresse, port, tampon, longueur)` → 0. Adresse 255.255.255.255 : diffusion sur le réseau local.
pub const UDP_ENVOYER: u64 = 44;
/// `(prise, tampon, capacité, délai ms, *expéditeur: u64)` → longueur ; l'expéditeur est écrit
/// `(adresse << 16) | port`.
pub const UDP_RECEVOIR: u64 = 45;
/// `(adresse, délai ms)` → durée de l'aller-retour d'un écho ICMP, en ms.
pub const ECHO: u64 = 46;
/// `(tampon, n)` : remplit le tampon de hasard (RDRAND, sinon horloge mêlée) ; n ≤ 4096. Sans droit.
pub const ALEATOIRE: u64 = 47;
/// `(opération)` : les emplacements du système (module [`systeme`]).
pub const SYSTEME: u64 = 48;
/// `(opération, …)` : un autre système (Linux) dans une machine virtuelle (module [`caisson`]).
pub const CAISSON: u64 = 49;
/// `(opération, …)` : les terminaux (module [`terminal`]).
pub const TERMINAL: u64 = 50;

/// Un terminal : deux bouts. Le maître l'affiche : il lit (`RECEVOIR`) ce que le programme y écrit (texte et
/// séquences ANSI) et y envoie (`ENVOYER`) les touches ; l'autre bout est donné à un programme ([`LANCER`]), qui
/// le règle comme un terminal de Linux. Ctrl-C, Ctrl-Z, l'écho et l'édition de ligne sont faits par le système
/// selon ces réglages. Le maître reçoit [`EFERME`] quand plus aucun programme ne tient l'autre bout ; fermer le
/// maître envoie SIGHUP.
pub mod terminal {
    /// `(OUVRIR, colonnes, lignes)` → deux objets : le maître (bas du résultat), le bout du programme (haut).
    pub const OUVRIR: u64 = 0;
    /// `(REGLER, maître, colonnes, lignes)` : sa taille a changé (SIGWINCH).
    pub const REGLER: u64 = 1;
    /// `(HISTOIRE_LIRE, maître, adresse, n)` → la version de l'historique (haut du résultat) et sa longueur (bas),
    /// ses `n` premiers octets écrits à `adresse`. C'est le fichier `/dev/histoire` de la coquille lancée sur ce
    /// terminal, une commande par ligne ; sa version avance chaque fois que la coquille l'écrit.
    pub const HISTOIRE_LIRE: u64 = 2;
    /// `(HISTOIRE_POSER, maître, adresse, n)` : l'historique que la coquille trouvera (avant de la lancer).
    pub const HISTOIRE_POSER: u64 = 3;
    /// Au plus tant d'octets (les plus vieilles commandes sont oubliées).
    pub const HISTOIRE_MAX: usize = 32 * 1024;
}

/// Le caisson : Linux (`/SYSTEME/CAISSON/LINUX.BIN`, disque mémoire `INITRD.IMG`) tourne dans une machine
/// virtuelle (AMD-V ou Intel VT-x ; `EVIRTUALISATION` si le processeur ne le permet pas). Sa console est un
/// port série : on lit ce qu'il écrit, on lui tape des octets. Ses programmes demandent des fichiers par une boîte d'échange
/// (ports d'E/S `0x5F0`–`0x5F7`) : le programme du caisson reçoit chaque demande et y répond. Fermer l'objet
/// arrête la machine virtuelle. Droit : `DROIT_LIRE` (Linux est lu sur le volume du système).
pub mod caisson {
    /// `(DEMARRER, mémoire en Mio (64 à 2048), ligne, longueur, disque en Mio)` → objet. La ligne s'ajoute à la
    /// ligne de commande de Linux (au plus 256 octets). Disque : 0 pas de disque, sinon au plus [`DISQUE_MAX_MIO`] ;
    /// ses demandes arrivent au programme ([`DISQUE_DEMANDE`]).
    pub const DEMARRER: u64 = 0;
    /// `(LIRE, objet, tampon, capacité, délai ms)` → octets écrits par Linux sur sa console ; `EVIDE` dans le
    /// délai ; `EFERME` s'il s'est arrêté et que tout a été lu.
    pub const LIRE: u64 = 1;
    /// `(TAPER, objet, tampon, n)` : des octets tapés sur sa console.
    pub const TAPER: u64 = 2;
    /// `(DEMANDE, objet, tampon, capacité)` → longueur de la demande d'échange en attente (prise), `EVIDE` sans
    /// demande, `ETROP` si le tampon est trop petit (elle reste).
    pub const DEMANDE: u64 = 3;
    /// `(REPONDRE, objet, tampon, n)` : la réponse à la demande prise.
    pub const REPONDRE: u64 = 4;
    /// `(ETAT, objet)` → 0 en marche, 1 arrêté.
    pub const ETAT: u64 = 5;
    /// `(DISQUE_DEMANDE, objet, tampon, capacité)` → longueur de la plus ancienne demande du disque de Linux
    /// (prise) : `[op: u8, id: u32, decalage: u64, longueur: u32]`, suivis des octets à écrire pour
    /// [`DISQUE_ECRIRE`] ; `EVIDE` sans demande, `ETROP` si le tampon est trop petit (elle reste). Le signal de
    /// [`LIRE`] sonne aussi à chaque demande.
    pub const DISQUE_DEMANDE: u64 = 6;
    /// `(DISQUE_FINIR, objet, tampon, n)` : `[id: u32, ok: u8]`, suivis des octets lus pour [`DISQUE_LIRE`] (tous).
    pub const DISQUE_FINIR: u64 = 7;
    /// `(ECRAN, objet, tampon, capacité)` : copie l'image de l'écran de Linux ([`ECRAN_LARGEUR`] ×
    /// [`ECRAN_HAUTEUR`] points `0x00RRVVBB`, ligne par ligne ; la capacité doit être exactement
    /// [`ECRAN_OCTETS`]). Linux s'en sert comme d'un écran laissé par le firmware (console graphique `tty1`…).
    pub const ECRAN: u64 = 8;
    /// `(CLAVIER, objet, tampon, n)` : des octets de codes de touches (jeu 1 : appui, relâché avec le bit 7,
    /// `0xE0` devant les touches étendues) pour le clavier PS/2 de Linux (au plus 256).
    pub const CLAVIER: u64 = 9;
    pub const ECRAN_LARGEUR: usize = 1024;
    pub const ECRAN_HAUTEUR: usize = 768;
    pub const ECRAN_OCTETS: usize = ECRAN_LARGEUR * ECRAN_HAUTEUR * 4;
    /// Les opérations des demandes du disque.
    pub const DISQUE_LIRE: u8 = 0;
    pub const DISQUE_ECRIRE: u8 = 1;
    /// Taille maximale du disque d'un caisson.
    pub const DISQUE_MAX_MIO: u64 = 4096;
    /// Taille maximale d'une demande ou d'une réponse.
    pub const ECHANGE_MAX: usize = 16 << 20;
    /// Ports de la boîte d'échange, côté Linux : `BOITE` (octet) ajoute à la demande ou lit la réponse,
    /// `BOITE + 4` (32 bits) de même par quatre octets ; `BOITE + 1` : écrire 1 envoie la demande, 0 l'efface ;
    /// lire donne 0 (réponse attendue), 1 (réponse prête), 2 (rien en cours) ; `BOITE + 2` (32 bits) : octets
    /// de réponse restants.
    pub const BOITE: u16 = 0x5F0;
}

/// Le système est rangé deux fois sur son volume (`/VOXELASM/A`, `/VOXELASM/B`). `/SYSTEME/…` est l'emplacement
/// qui tourne, `/RELEVE/…` l'autre : une mise à jour s'y écrit (droit `DROIT_ECRIRE`), puis demande à être essayée
/// au prochain démarrage ; si elle ne démarre pas, la machine revient d'elle-même à la version d'avant.
pub mod systeme {
    /// → `emplacement | relève << 8 | essai << 16 | repli << 24` (lettres `b'A'`/`b'B'` ; 0 : système sans
    /// emplacement) ; essai : 1 si ce système est une mise à jour à l'essai ; repli : la relève abandonnée à ce
    /// démarrage. Sans droit.
    pub const ETAT: u64 = 0;
    /// Essayer la relève au prochain démarrage (`DROIT_ECRIRE`).
    pub const ESSAYER: u64 = 1;
}

pub mod reseau {
    /// L'état de la carte réseau.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct EtatReseau {
        pub mac: [u8; 6],
        /// 0 : pas d'adresse, 1 : DHCP, 2 : lien local (169.254.x.y), 3 : fixe.
        pub origine: u8,
        /// 1 si le lien est établi (câble branché).
        pub lien: u8,
        pub ip: [u8; 4],
        pub masque: [u8; 4],
        pub passerelle: [u8; 4],
        pub dns: [u8; 4],
        /// Trames reçues, émises.
        pub recues: u64,
        pub emises: u64,
    }

    pub fn ip_vers_nombre(ip: [u8; 4]) -> u64 {
        u64::from(u32::from_be_bytes(ip))
    }

    pub fn nombre_vers_ip(n: u64) -> [u8; 4] {
        (n as u32).to_be_bytes()
    }
}

/// Les demandes au monde (appel [`MONDE`]) : le premier octet dit laquelle, les nombres sont en petit-boutiste.
/// Les documents sont ceux du coffre posé contre la machine.
pub mod monde {
    /// `[DOC_LISTE]` → `n: u32`, puis `n` fiches : `id: u32, genre: u8, taille: u64, modifie: i64, nom: u16 + octets`.
    pub const DOC_LISTE: u8 = 1;
    /// `[DOC_LIRE, id: u32, decalage: u64, longueur: u32]` → les octets (au plus [`LIRE_MAX`]).
    pub const DOC_LIRE: u8 = 2;
    /// `[DOC_ECRIRE, id: u32, nom: u16 + octets, contenu…]` → `id: u32`. `id` 0 : un nouveau document, rangé
    /// dans le coffre ; sinon le contenu d'un carnet du coffre est remplacé (le nom aussi, s'il n'est pas vide).
    pub const DOC_ECRIRE: u8 = 3;
    /// `[CIRCUIT_LIRE]` → `[entree: u8, sortie: u8]` : la machine est-elle alimentée par un circuit, et ce que
    /// le programme y envoie.
    pub const CIRCUIT_LIRE: u8 = 4;
    /// `[CIRCUIT_ECRIRE, v: u8]` → rien : la machine alimente (1) ou non (0) ses six voisins.
    pub const CIRCUIT_ECRIRE: u8 = 5;
    /// `[ANTENNE, op: u8, texte…]` : les visites entre mondes (machine antenne). Ops : [`ANTENNE_ETAT`] → un
    /// texte, une ligne par fait (`nom N`, `adresse A`, `ouvert code C` | `visite NOM` | `visite en route` |
    /// `ferme`, `present ID NOM`, `voisin IP:PORT NOM`) ; [`ANTENNE_OUVRIR`] code ; [`ANTENNE_FERMER`] ;
    /// [`ANTENNE_VISITER`] `ip[:port] code` ; [`ANTENNE_RENTRER`] ; [`ANTENNE_DIRE`] texte. Les autres rendent
    /// rien, ou une erreur : [`crate::EINVALIDE`] (code trop court, adresse illisible), [`crate::EPRIS`] (déjà en
    /// visite).
    pub const ANTENNE: u8 = 6;
    pub const ANTENNE_ETAT: u8 = 0;
    pub const ANTENNE_OUVRIR: u8 = 1;
    pub const ANTENNE_FERMER: u8 = 2;
    pub const ANTENNE_VISITER: u8 = 3;
    pub const ANTENNE_RENTRER: u8 = 4;
    pub const ANTENNE_DIRE: u8 = 5;
    /// `[DISQUE_LIRE, decalage: u64, longueur: u32]` → les octets du disque de la machine (au plus [`LIRE_MAX`] ;
    /// jamais écrit : des zéros). Le disque est rangé dans le magasin du monde, attaché à la machine ; il
    /// disparaît quand on la casse.
    pub const DISQUE_LIRE: u8 = 7;
    /// `[DISQUE_ECRIRE, decalage: u64, octets…]` → rien (écrit d'un bloc, tout ou rien). Le disque fait au plus
    /// [`DISQUE_OCTETS`].
    pub const DISQUE_ECRIRE: u8 = 8;
    pub const DISQUE_OCTETS: u64 = super::caisson::DISQUE_MAX_MIO << 20;
    pub const LIRE_MAX: u32 = 1 << 20;
    /// `[MEMOIRE_LIRE]` → ce que ce programme a gardé dans cette machine (rien si c'est la première fois).
    /// Rangé dans le magasin du monde, chiffré comme le reste, attaché à la machine et au nom du programme ; il
    /// disparaît quand on casse la machine.
    pub const MEMOIRE_LIRE: u8 = 9;
    /// `[MEMOIRE_ECRIRE, octets…]` → rien : remplace ce que ce programme garde (au plus [`MEMOIRE_MAX`]).
    pub const MEMOIRE_ECRIRE: u8 = 10;
    pub const MEMOIRE_MAX: usize = 64 * 1024;
    /// Genres de document.
    pub const CARNET: u8 = 0;
    pub const TOILE: u8 = 1;
    pub const CRISTAL: u8 = 2;
    pub const BOBINE: u8 = 3;
    pub const BOITE: u8 = 4;
}

pub const ECRAN_LARGEUR_MAX: u64 = 1280;
pub const ECRAN_HAUTEUR_MAX: u64 = 800;

/// Genre d'une [`Entree`].
pub const ENTREE_TOUCHE: u32 = 1;
pub const ENTREE_SOURIS: u32 = 2;

/// Une entrée donnée au programme dont l'écran est pris en main.
///
/// - [`ENTREE_TOUCHE`] : `usage` (place de la touche, usage USB), `appuyee`, `caractere` (0 si aucun) ;
/// - [`ENTREE_SOURIS`] : `x`, `y` (position sur l'image du programme), `boutons` (bit 0 gauche, 1 droit,
///   2 milieu), `molette` (vers soi : positive).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entree {
    pub genre: u32,
    pub usage: u32,
    pub appuyee: u32,
    pub caractere: u32,
    pub x: i32,
    pub y: i32,
    pub boutons: u32,
    pub molette: i32,
}

// Modes d'ouverture.
pub const LECTURE: u64 = 0;
pub const ECRITURE: u64 = 1;
pub const AJOUT: u64 = 2;

pub const MESSAGE_MAX: usize = 65536;
pub const MESSAGES_MAX: usize = 64;

// --- Erreurs (rendues en négatif) -------------------------------------------------------------------------------

/// Appel inconnu.
pub const EINCONNU: i64 = 1;
/// Argument invalide (adresse hors du programme, longueur…).
pub const EINVALIDE: i64 = 2;
/// Droit manquant.
pub const EDROIT: i64 = 3;
/// Fichier ou dossier introuvable.
pub const EINTROUVABLE: i64 = 4;
/// Plus de mémoire.
pub const EMEMOIRE: i64 = 5;
/// Objet inconnu, ou pas du bon genre.
pub const EOBJET: i64 = 6;
/// Programme invalide (pas un ELF 64 bits x86-64 exécutable).
pub const EPROGRAMME: i64 = 7;
/// Rien à recevoir dans le délai.
pub const EVIDE: i64 = 8;
/// L'autre bout du canal est fermé.
pub const EFERME: i64 = 9;
/// Erreur du disque ou du système de fichiers.
pub const EDISQUE: i64 = 10;
/// Processus inconnu.
pub const EPROCESSUS: i64 = 11;
/// Existe déjà.
pub const EEXISTE: i64 = 12;
/// Trop grand.
pub const ETROP: i64 = 13;
/// Dossier non vide.
pub const ENONVIDE: i64 = 14;
/// Plus de place (coffre plein, magasin plein).
pub const EPLEIN: i64 = 15;
/// Pas de réseau (pas de carte, pas d'adresse).
pub const ERESEAU: i64 = 16;
/// Connexion refusée (rien n'écoute ce port).
pub const EREFUSE: i64 = 17;
/// Pas de réponse dans le délai.
pub const EDELAI: i64 = 18;
/// Connexion coupée par l'autre bout.
pub const ECOUPE: i64 = 19;
/// Nom inconnu.
pub const ENOM: i64 = 20;
/// Port déjà pris.
pub const EPRIS: i64 = 21;
/// Pas de virtualisation (processeur sans AMD-V ni VT-x, ou fermée par le firmware).
pub const EVIRTUALISATION: i64 = 22;

pub fn nom_erreur(e: i64) -> &'static str {
    match e.unsigned_abs() as i64 {
        EINCONNU => "appel inconnu",
        EINVALIDE => "argument invalide",
        EDROIT => "droit manquant",
        EINTROUVABLE => "introuvable",
        EMEMOIRE => "plus de mémoire",
        EOBJET => "objet inconnu",
        EPROGRAMME => "programme invalide",
        EVIDE => "rien reçu",
        EFERME => "canal fermé",
        EDISQUE => "erreur du disque",
        EPROCESSUS => "processus inconnu",
        EEXISTE => "existe déjà",
        ETROP => "trop grand",
        ENONVIDE => "dossier non vide",
        EPLEIN => "plus de place",
        ERESEAU => "pas de réseau",
        EREFUSE => "connexion refusée",
        EDELAI => "pas de réponse",
        ECOUPE => "connexion coupée",
        ENOM => "nom inconnu",
        EPRIS => "port déjà pris",
        EVIRTUALISATION => "pas de virtualisation",
        _ => "erreur inconnue",
    }
}

// --- Droits -----------------------------------------------------------------------------------------------------

/// Lire fichiers et dossiers.
pub const DROIT_LIRE: u32 = 1;
/// Écrire, créer, supprimer.
pub const DROIT_ECRIRE: u32 = 2;
/// Lancer d'autres programmes.
pub const DROIT_LANCER: u32 = 4;
/// Envoyer des signaux à d'autres processus que ses enfants.
pub const DROIT_SIGNAUX: u32 = 8;
/// Lire et écrire les documents du coffre de sa machine (appel [`MONDE`]).
pub const DROIT_DOCUMENTS: u32 = 16;
/// Se servir du réseau (appels [`RESEAU_ETAT`] à [`ECHO`]).
pub const DROIT_RESEAU: u32 = 32;
/// Jouer du son (appel [`SON`]).
pub const DROIT_SON: u32 = 64;
pub const DROITS_TOUS: u32 = 0x7F;

// --- Signaux ----------------------------------------------------------------------------------------------------

/// Arrêt demandé (peut être géré).
pub const SIGNAL_ARRET: u32 = 1;
/// Arrêt immédiat (ne peut être ni géré ni ignoré).
pub const SIGNAL_TUER: u32 = 2;
/// Accès mémoire interdit (défaut de page, protection générale).
pub const SIGNAL_MEMOIRE: u32 = 3;
/// Instruction invalide.
pub const SIGNAL_INSTRUCTION: u32 = 4;
/// Erreur de calcul (division par zéro, calcul flottant).
pub const SIGNAL_CALCUL: u32 = 5;
/// Signaux libres pour les programmes.
pub const SIGNAL_UTILISATEUR_1: u32 = 6;
pub const SIGNAL_UTILISATEUR_2: u32 = 7;
/// Interruption demandée au clavier (Ctrl-C d'un terminal). Envoyé à un programme Linux, c'est son `SIGINT`,
/// donné à tout son groupe de processus (la commande en cours et la coquille).
pub const SIGNAL_INTERRUPTION: u32 = 8;
pub const SIGNAUX: u32 = 32;

/// Code de fin d'un processus arrêté par le signal `n` : `FIN_PAR_SIGNAL + n`.
pub const FIN_PAR_SIGNAL: i64 = 128;

pub fn nom_signal(s: u32) -> &'static str {
    match s {
        SIGNAL_ARRET => "arrêt",
        SIGNAL_TUER => "tuer",
        SIGNAL_MEMOIRE => "accès mémoire interdit",
        SIGNAL_INSTRUCTION => "instruction invalide",
        SIGNAL_CALCUL => "erreur de calcul",
        SIGNAL_UTILISATEUR_1 => "utilisateur 1",
        SIGNAL_UTILISATEUR_2 => "utilisateur 2",
        SIGNAL_INTERRUPTION => "interruption",
        _ => "?",
    }
}

/// Registres de calcul flottant x87 et SSE (format de `fxsave`).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Flottants(pub [u8; 512]);

impl Default for Flottants {
    fn default() -> Self {
        Flottants([0; 512])
    }
}

impl core::fmt::Debug for Flottants {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Flottants")
    }
}

/// Ce que le noyau pose sur la pile du fil quand il lui donne un signal (et reprend à [`RETOUR_SIGNAL`]) : les
/// registres du fil interrompu, y compris ceux du calcul flottant (le gestionnaire peut s'en servir).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Contexte {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub rip: u64,
    pub rflags: u64,
    pub rsp: u64,
    /// Signal donné, et adresse fautive (défaut de page) s'il y en a une.
    pub signal: u64,
    pub adresse: u64,
    pub flottants: Flottants,
}

// --- Plan de la mémoire d'un programme --------------------------------------------------------------------------

/// Les programmes sont placés à partir d'ici (`programmes/programme.ld`).
pub const DEBUT_PROGRAMME: u64 = 0x40_0000;
/// Fin (exclue) de la moitié de l'espace d'adressage réservée au programme.
pub const FIN_UTILISATEUR: u64 = 0x0000_8000_0000_0000;
