//! Le contrat entre le noyau et le moteur du monde.
//!
//! Le moteur du monde (`MONDE.ELF`) est compilé à part, pour une cible qui permet SSE (le noyau, lui, calcule
//! sans). Le noyau le charge en haut de l'espace d'adressage ([`MONDE_VIRTUEL`]), avec les mêmes droits que
//! lui, et appelle son point d'entrée dans une tâche dont les registres SSE sont sauvés à chaque changement :
//! `extern "sysv64" fn(&'static Services) -> !`. Toutes les fonctions sont en convention System V.

#![no_std]

/// Marque en tête de [`Services`] : change quand la structure change.
pub const MAGIE: u64 = u64::from_le_bytes(*b"VOXMONDB");
/// L'anneau de sortie du son (trames de 48 kHz) : [`Services::son_place`] rend ce qui y est libre.
pub const SON_ANNEAU: usize = 12_288;

pub use appels::{self, Entree};

/// Adresse où le moteur du monde est placé (dans le dernier Gio, au-dessus du noyau : modèle de code `kernel`).
pub const MONDE_VIRTUEL: u64 = 0xFFFF_FFFF_C000_0000;
/// Place réservée au moteur du monde, à partir de [`MONDE_VIRTUEL`].
pub const MONDE_TAILLE: u64 = 256 * 1024 * 1024;

/// L'écran : 32 bits par pixel, `pas` pixels par ligne.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Ecran {
    pub base: *mut u32,
    pub largeur: u32,
    pub hauteur: u32,
    pub pas: u32,
    /// Ordre des octets d'un pixel : vrai pour bleu, vert, rouge (le plus courant), faux pour rouge, vert, bleu.
    pub bvr: bool,
}

/// Genre d'un [`Evenement`].
pub const TOUCHE: u32 = 1;
pub const SOURIS: u32 = 2;

/// Une entrée du clavier ou de la souris.
///
/// - [`TOUCHE`] : `usage` (position de la touche en usage USB), `appuyee`, `caractere` (0 si aucun) ;
/// - [`SOURIS`] : `dx`, `dy` (vers la droite et vers le bas), `molette` (vers soi : positive), `boutons` (bit 0
///   gauche, 1 droit, 2 milieu).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Evenement {
    pub genre: u32,
    pub usage: u32,
    pub appuyee: bool,
    pub caractere: u32,
    pub dx: i32,
    pub dy: i32,
    pub molette: i32,
    pub boutons: u32,
}

/// Un droit refusé à un programme (voir [`Services::refus`]) : le premier refus de chaque droit, par processus.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Refus {
    pub pid: u64,
    /// Le droit manquant (`appels::DROIT_…`).
    pub droit: u32,
    /// Le nom du programme (complété par des zéros).
    pub nom: [u8; 16],
}

/// État du magasin du monde (voir [`Services::magasin_etat`]).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct EtatMagasin {
    pub blocs: u64,
    pub utilises: u64,
    pub cles: u64,
    /// Numéro de la dernière transaction.
    pub numero: u64,
    pub instantanes: u32,
}

/// Réponses négatives des fonctions du magasin.
pub const ABSENT: i64 = -1;
pub const SANS_MAGASIN: i64 = -2;
pub const ERREUR: i64 = -3;
pub const PLEIN: i64 = -4;

/// Opérations d'une transaction (pour [`Services::magasin_ecrire`]), à la suite : genre (1 poser, 2 supprimer),
/// longueur de la clé (u16), longueur de la valeur (u32), la clé, la valeur ; entiers en petit-boutiste.
pub const POSER: u8 = 1;
pub const SUPPRIMER: u8 = 2;

/// Une opération lue : (genre, clé, valeur).
pub type OpLue<'a> = (u8, &'a [u8], &'a [u8]);

/// Lit les opérations d'une transaction codée ; `None` si elle est mal formée.
pub fn lire_op<'a>(d: &mut &'a [u8]) -> Option<OpLue<'a>> {
    if d.len() < 7 {
        return None;
    }
    let genre = d[0];
    let lc = usize::from(u16::from_le_bytes([d[1], d[2]]));
    let lv = u32::from_le_bytes([d[3], d[4], d[5], d[6]]) as usize;
    let fin = 7usize.checked_add(lc)?.checked_add(lv)?;
    if fin > d.len() || !matches!(genre, POSER | SUPPRIMER) {
        return None;
    }
    let op = (genre, &d[7..7 + lc], &d[7 + lc..fin]);
    *d = &d[fin..];
    Some(op)
}

/// L'image d'un programme (voir [`Services::programme_image`]).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ImageProgramme {
    pub largeur: u32,
    pub hauteur: u32,
    /// Numéro de la dernière image montrée par le programme (0 : aucune encore).
    pub numero: u64,
}

/// État d'un programme (voir [`Services::programme_etat`]).
pub const PROGRAMME_INCONNU: u32 = 0;
pub const PROGRAMME_EN_MARCHE: u32 = 1;
pub const PROGRAMME_FINI: u32 = 2;

/// Les services du noyau.
#[repr(C)]
pub struct Services {
    pub magie: u64,
    /// Nombre de cœurs en marche.
    pub coeurs: u32,
    pub ecran: Ecran,
    /// Écrit dans le journal du noyau (port série) : texte UTF-8.
    pub journal: extern "sysv64" fn(texte: *const u8, longueur: usize),
    /// Arrête la machine sur l'écran d'erreur, avec ce message.
    pub panne: extern "sysv64" fn(texte: *const u8, longueur: usize) -> !,
    /// Mémoire du tas du noyau (`alignement` : puissance de 2 ; nul si plus de mémoire).
    pub allouer: extern "sysv64" fn(taille: usize, alignement: usize) -> *mut u8,
    pub liberer: extern "sysv64" fn(adresse: *mut u8, taille: usize, alignement: usize),
    /// Temps depuis le démarrage, en nanosecondes.
    pub ns: extern "sysv64" fn() -> u64,
    /// Lance une tâche du monde (registres SSE sauvés), sur n'importe quel cœur ; rend son numéro.
    pub lancer: extern "sysv64" fn(entree: extern "sysv64" fn(usize), argument: usize) -> u64,
    /// Laisse la place aux autres tâches.
    pub ceder: extern "sysv64" fn(),
    /// Dort au moins ce nombre de microsecondes.
    pub dormir: extern "sysv64" fn(microsecondes: u64),
    /// Attend que `*adresse != valeur`, au plus `delai_ms` (réveillé par `reveiller`) ; vrai si la valeur a changé.
    pub attendre: extern "sysv64" fn(adresse: *const u32, valeur: u32, delai_ms: u64) -> bool,
    pub reveiller: extern "sysv64" fn(adresse: *const u32),
    /// Prochaine entrée du clavier ou de la souris ; faux s'il n'y en a pas.
    pub evenement: extern "sysv64" fn(sortie: *mut Evenement) -> bool,
    /// Un nombre aléatoire (rdrand si le processeur l'a, sinon horloge mêlée).
    pub aleatoire: extern "sysv64" fn() -> u64,
    /// Magasin du monde : la valeur d'une clé, copiée dans le tampon (au plus `capacite` octets) ; rend sa
    /// longueur entière (plus que `capacite` : à redemander avec un tampon plus grand), ou [`ABSENT`],
    /// [`SANS_MAGASIN`], [`ERREUR`].
    pub magasin_lire: extern "sysv64" fn(cle: *const u8, longueur: usize, tampon: *mut u8, capacite: usize) -> i64,
    /// Écrit une transaction (opérations codées comme le dit [`POSER`]) : toute ou rien, et sur le disque quand
    /// la fonction rend. Rend son numéro, ou [`SANS_MAGASIN`], [`ERREUR`], [`PLEIN`].
    pub magasin_ecrire: extern "sysv64" fn(ops: *const u8, longueur: usize) -> i64,
    /// Les clés qui commencent par `prefixe`, à la suite (longueur u16, octets) ; rend la longueur entière.
    pub magasin_cles: extern "sysv64" fn(prefixe: *const u8, longueur: usize, tampon: *mut u8, capacite: usize) -> i64,
    /// Prend un instantané nommé ; rend son numéro. Seuls les `garder` derniers instantanés de ce nom restent.
    pub magasin_instantane: extern "sysv64" fn(nom: *const u8, longueur: usize, garder: u32) -> i64,
    /// État du magasin ; faux s'il n'y en a pas.
    pub magasin_etat: extern "sysv64" fn(sortie: *mut EtatMagasin) -> bool,
    /// Efface le passé du magasin (instantanés, anciennes versions : la place libre est mise à zéro) ; rend le
    /// nombre de blocs effacés ou une réponse négative. Long (toute la partition est écrite).
    pub magasin_effacer: extern "sysv64" fn() -> i64,
    /// Texte des options du démarrage (`\VOXELASM\OPTIONS.TXT`).
    pub options: *const u8,
    pub options_taille: usize,
    /// Date de l'horloge de la machine, en secondes depuis le 1er janvier 1970 ; -1 si elle est inconnue.
    pub date: extern "sysv64" fn() -> i64,
    /// Volumes FAT32 montés, un par ligne : `NOM\tdisque\tdemarrage\tpartition\tpremier` (`disque` : le disque
    /// entier ; `demarrage` : 1 pour le volume de démarrage ; `partition` : le numéro de la partition parmi les
    /// disques du noyau, pour les chemins `#N:/…` ; `premier` : son premier secteur) ; rend la longueur entière.
    pub volumes: extern "sysv64" fn(tampon: *mut u8, capacite: usize) -> i64,
    /// Fichiers des volumes. Chemins : `NOM:/chemin` (volume nommé) ou `/chemin` (volume de démarrage). Erreurs :
    /// négatifs des codes de `appels` (`-EINTROUVABLE`…).
    ///
    /// Un dossier : une ligne par entrée, `nom\ttaille`, `/` à la fin du nom d'un dossier ; rend la longueur
    /// entière.
    pub dossier: extern "sysv64" fn(chemin: *const u8, longueur: usize, tampon: *mut u8, capacite: usize) -> i64,
    /// Un fichier entier, copié dans le tampon ; rend sa longueur entière.
    pub fichier_lire: extern "sysv64" fn(chemin: *const u8, longueur: usize, tampon: *mut u8, capacite: usize) -> i64,
    /// Écrit (crée ou remplace) un fichier ; rend 0.
    pub fichier_ecrire: extern "sysv64" fn(chemin: *const u8, longueur: usize, donnees: *const u8, taille: usize) -> i64,
    /// Lance un programme (ELF) avec ces arguments et ces droits (`appels::DROIT_…`) ; rend son numéro. `maison` :
    /// l'habitant dont il voit la maison (`/MAISON`, voir le module `maison`), vide s'il n'en voit pas.
    pub programme_lancer: extern "sysv64" fn(
        chemin: *const u8,
        longueur: usize,
        arguments: *const u8,
        taille: usize,
        droits: u32,
        maison: *const u8,
        longueur_maison: usize,
    ) -> i64,
    /// Arrête un programme ; faux s'il n'est pas en marche.
    pub programme_arreter: extern "sysv64" fn(numero: u64) -> bool,
    /// [`PROGRAMME_INCONNU`], [`PROGRAMME_EN_MARCHE`] ou [`PROGRAMME_FINI`] (son code est écrit dans `code`, et
    /// il est oublié).
    pub programme_etat: extern "sysv64" fn(numero: u64, code: *mut i64) -> u32,
    /// L'image d'un programme : ses dimensions et son numéro ; les pixels (`0x00RRVVBB`) sont copiés dans
    /// `pixels` (au moins largeur × hauteur, sinon rien n'est copié) seulement si le numéro n'est pas `deja`.
    /// Faux s'il n'a pas d'image.
    pub programme_image:
        extern "sysv64" fn(numero: u64, deja: u64, pixels: *mut u32, capacite: usize, sortie: *mut ImageProgramme) -> bool,
    /// Donne une entrée (clavier, souris) à un programme ; faux s'il n'est pas en marche.
    pub programme_entree: extern "sysv64" fn(numero: u64, entree: *const Entree) -> bool,
    /// Prend le son d'un programme : au plus `capacite` trames (gauche, droite, 48 kHz) ; rend le nombre prises,
    /// −1 s'il n'est pas en marche.
    pub programme_son: extern "sysv64" fn(numero: u64, trames: *mut [i16; 2], capacite: usize) -> i64,
    /// Sortie du son : trames qu'on peut déposer maintenant (0 : pas de carte son).
    pub son_place: extern "sysv64" fn() -> usize,
    /// Dépose des trames (gauche, droite, 48 kHz) ; rend le nombre prises.
    pub son_ecrire: extern "sysv64" fn(trames: *const [i16; 2], nombre: usize) -> usize,
    /// La plus ancienne demande d'un programme (appel `MONDE`) : copiée dans `tampon` si elle tient, et retirée ;
    /// rend sa taille (même si elle ne tient pas : rien n'est alors retiré), −1 s'il n'y en a pas.
    pub programme_demande: extern "sysv64" fn(numero: u64, tampon: *mut u8, capacite: usize, id: *mut u64) -> i64,
    /// Répond à la demande `id` : `statut` négatif (erreur) ou 0, et des octets.
    pub programme_repondre: extern "sysv64" fn(numero: u64, id: u64, statut: i64, octets: *const u8, longueur: usize) -> bool,
    /// Installe du code machine (les circuits compilés) dans des pages neuves, exécutables et en lecture seule ;
    /// rend son adresse (nulle s'il n'y a plus de mémoire). Rien n'y est jamais réécrit.
    pub code_installer: extern "sysv64" fn(octets: *const u8, longueur: usize) -> *const u8,
    /// Retire du code installé (plus personne ne l'appelle).
    pub code_retirer: extern "sysv64" fn(code: *const u8, longueur: usize),
    /// Le réseau (voir le module `reseau` : opérations, arguments) ; bloquant au plus le délai donné : à appeler
    /// depuis une tâche à part, jamais depuis la boucle du jeu. Rend un nombre positif ou une erreur négative
    /// (codes de la caisse `appels`).
    pub reseau: extern "sysv64" fn(op: u32, args: *mut [u64; 4], tampon: *mut u8, longueur: usize) -> i64,
    /// Le prochain droit refusé à un programme (pour le journal de sécurité) ; faux s'il n'y en a pas.
    pub refus: extern "sysv64" fn(sortie: *mut Refus) -> bool,
    /// Les emplacements du système (`systeme::…`) : état, confirmer l'essai d'une mise à jour, demander l'essai de
    /// la relève. Rend l'état (`ETAT`), 0, ou une erreur négative.
    pub systeme: extern "sysv64" fn(operation: u32) -> i64,
    /// Les disques entiers, une ligne chacun : `numéro\tgenre\tmodèle\toctets par secteur\tsecteurs\tdémarrage\tmagasin\n`
    /// (démarrage : 1 s'il porte le volume de démarrage ; magasin : 1 s'il porte le magasin ouvert).
    pub disques: extern "sysv64" fn(tampon: *mut u8, capacite: usize) -> i64,
    /// Lit `octets` (multiple de la taille d'un secteur, 1 Mio au plus) à partir du secteur `lba` d'un disque entier.
    pub disque_lire: extern "sysv64" fn(disque: u32, lba: u64, tampon: *mut u8, octets: usize) -> i64,
    /// Écrit sur un disque entier ; refusé sur le disque de démarrage et sur celui du magasin ouvert.
    pub disque_ecrire: extern "sysv64" fn(disque: u32, lba: u64, donnees: *const u8, octets: usize) -> i64,
    /// Oublie les partitions et volumes d'un disque entier et relit sa table des partitions (après l'avoir
    /// changée). Rend le nombre de volumes montés ; leurs noms sont dans `volumes` (`#N:` : la partition N).
    pub disque_explorer: extern "sysv64" fn(disque: u32) -> i64,
    /// Variable du firmware (UEFI) : nom en UTF-16 (`n` unités, sans zéro final), identifiant du fournisseur
    /// (16 octets). Rend la taille lue, ou une erreur négative (`INTROUVABLE` si elle n'existe pas).
    pub variable_lire: extern "sysv64" fn(nom: *const u16, n: usize, guid: *const u8, tampon: *mut u8, capacite: usize) -> i64,
    pub variable_ecrire:
        extern "sysv64" fn(nom: *const u16, n: usize, guid: *const u8, attributs: u32, donnees: *const u8, taille: usize) -> i64,
    /// Copie le magasin ouvert (toujours chiffré) au secteur `lba` du disque entier `disque`, sans que rien ne
    /// l'écrive pendant ce temps : la copie occupe les `secteurs` secteurs donnés. Rend sa taille en secteurs.
    pub magasin_copier: extern "sysv64" fn(disque: u32, lba: u64, secteurs: u64) -> i64,
    /// Crée un dossier (comme `fichier_ecrire`, pour les chemins) ; rend 0.
    pub dossier_creer: extern "sysv64" fn(chemin: *const u8, longueur: usize) -> i64,
    /// Supprime un fichier ou un dossier vide ; rend 0.
    pub supprimer: extern "sysv64" fn(chemin: *const u8, longueur: usize) -> i64,
    /// Les maisons des habitants (voir le module `maison`) : `nom` est celui de l'habitant ; rend 0 ou plus, ou
    /// une erreur négative ([`ABSENT`], [`ERREUR`], [`PLEIN`]).
    pub maison: extern "sysv64" fn(op: u32, nom: *const u8, longueur: usize, k: u64, tampon: *mut u8, taille: usize) -> i64,
    /// Les valeurs de plusieurs clés (`cles` : comme les rend `magasin_cles`), lues dans l'ordre du disque et
    /// données une à une à `f` (qui reçoit `contexte`, et ne doit pas se servir du magasin). Celles qui manquent
    /// ou sont illisibles sont passées. Rend le nombre de valeurs données, ou [`SANS_MAGASIN`].
    pub magasin_lire_liste: extern "sysv64" fn(cles: *const u8, longueur: usize, f: RecevoirValeur, contexte: *mut u8) -> i64,
}

/// Reçoit une valeur du magasin : contexte, clé, valeur.
pub type RecevoirValeur = extern "sysv64" fn(contexte: *mut u8, cle: *const u8, longueur: usize, valeur: *const u8, taille: usize);

/// Les opérations du service `maison` : le dossier personnel d'un habitant est un volume que le noyau tient en
/// mémoire, et que le monde remplit et range par morceaux de [`maison::MORCEAU`] octets.
pub mod maison {
    /// La taille d'un morceau.
    pub const MORCEAU: usize = 16384;
    /// → ce qu'attend une maison ([`REMPLIR`] ou [`RANGER`]) `<< 32 | longueur` de son nom, copié dans `tampon` ; 0 : rien.
    pub const SUIVANTE: u32 = 0;
    /// Un programme attend qu'elle soit remplie : [`MORCEAU_POSER`] puis [`PRETE`], ou [`REFUSER`].
    pub const REMPLIR: u64 = 1;
    /// Elle a changé : [`FIGER`], [`MORCEAU_PRENDRE`], puis [`RANGEE`].
    pub const RANGER: u64 = 2;
    /// `k` : le numéro du morceau ; `tampon` : son contenu (la suite est à zéro).
    pub const MORCEAU_POSER: u32 = 1;
    /// `k` : 1 pour une maison neuve (aucun morceau), 0 sinon. Les programmes y entrent.
    pub const PRETE: u32 = 2;
    /// Elle est illisible : elle reste fermée.
    pub const REFUSER: u32 = 3;
    /// Prend une image de ce qui a changé ; → le nombre de morceaux.
    pub const FIGER: u32 = 4;
    /// `k` : le rang d'un morceau de l'image ; → son numéro `<< 32 | longueur` sans les zéros de la fin (0 : il
    /// n'a plus rien), copié dans `tampon` ([`MORCEAU`] octets).
    pub const MORCEAU_PRENDRE: u32 = 5;
    /// `k` : 1, l'image est rangée pour de bon ; 0, elle n'a pas pu l'être (elle reste à ranger).
    pub const RANGEE: u32 = 6;
}

/// Les opérations du service `systeme`.
pub mod systeme {
    /// → `emplacement | relève << 8 | essai << 16 | repli << 24` (lettres `b'A'`/`b'B'`, 0 sans emplacement ;
    /// essai : 1 si ce système est une mise à jour à l'essai ; repli : la relève abandonnée à ce démarrage).
    pub const ETAT: u32 = 0;
    /// Le monde tourne : le système essayé devient l'actif.
    pub const CONFIRMER: u32 = 1;
    /// Une mise à jour est écrite dans la relève : l'essayer au prochain démarrage.
    pub const ESSAYER: u32 = 2;
}

/// Erreurs des services des disques et des variables.
pub const INTROUVABLE: i64 = -10;
pub const REFUSE: i64 = -11;
pub const MATERIEL: i64 = -12;

/// Les opérations du service `reseau`. Les adresses IPv4 sont des nombres (a << 24 | b << 16 | c << 8 | d), les
/// poignées des numéros donnés par le noyau.
pub mod reseau {
    /// → `tampon` : un `appels::reseau::EtatReseau`.
    pub const ETAT: u32 = 0;
    /// `tampon` : le nom ; `[délai ms]` → adresse.
    pub const RESOUDRE: u32 = 1;
    /// `[adresse, port, délai ms]` → poignée d'une connexion TCP établie.
    pub const CONNECTER: u32 = 2;
    /// `[port]` → poignée d'un écouteur TCP.
    pub const ECOUTER: u32 = 3;
    /// `[écouteur, délai ms]` → poignée d'une connexion (erreur EVIDE au bout du délai).
    pub const ACCEPTER: u32 = 4;
    /// `[connexion, délai ms]` → octets lus dans `tampon` ; 0 : l'autre a fermé ; EVIDE au bout du délai.
    pub const LIRE: u32 = 5;
    /// `[connexion]`, `tampon` : tout est envoyé (attend la place qu'il faut).
    pub const ECRIRE: u32 = 6;
    /// `[poignée]` : ferme (proprement pour TCP).
    pub const FERMER: u32 = 7;
    /// `[port]` (0 : un libre) → poignée d'une prise UDP.
    pub const UDP_OUVRIR: u32 = 8;
    /// `[prise, adresse, port]`, `tampon` : un datagramme (255.255.255.255 : diffusion sur le réseau local).
    pub const UDP_ENVOYER: u32 = 9;
    /// `[prise, délai ms]` → longueur du datagramme reçu dans `tampon` ; `args[3]` = adresse << 16 | port.
    pub const UDP_RECEVOIR: u32 = 10;
    /// `[connexion]` → adresse << 16 | port de l'autre bout.
    pub const DISTANT: u32 = 11;
}

impl Services {
    /// Le texte des options du démarrage.
    pub fn options(&self) -> &str {
        if self.options.is_null() {
            return "";
        }
        let o = unsafe { core::slice::from_raw_parts(self.options, self.options_taille) };
        core::str::from_utf8(o).unwrap_or("")
    }

    /// Vrai si le mot `mot` figure dans les options.
    pub fn option(&self, mot: &str) -> bool {
        self.options().split_ascii_whitespace().any(|m| m == mot)
    }
}

unsafe impl Sync for Services {}
unsafe impl Send for Ecran {}
unsafe impl Sync for Ecran {}
