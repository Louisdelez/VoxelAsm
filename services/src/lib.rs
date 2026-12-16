//! Le contrat entre le noyau et le moteur du monde.
//!
//! Le moteur du monde (`MONDE.ELF`) est compilé à part, pour une cible qui permet SSE (le noyau, lui, calcule
//! sans). Le noyau le charge en haut de l'espace d'adressage ([`MONDE_VIRTUEL`]), avec les mêmes droits que
//! lui, et appelle son point d'entrée dans une tâche dont les registres SSE sont sauvés à chaque changement :
//! `extern "sysv64" fn(&'static Services) -> !`. Toutes les fonctions sont en convention System V.

#![no_std]

/// Marque en tête de [`Services`] : change quand la structure change.
pub const MAGIE: u64 = u64::from_le_bytes(*b"VOXMOND2");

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
}

unsafe impl Sync for Services {}
unsafe impl Send for Ecran {}
unsafe impl Sync for Ecran {}
