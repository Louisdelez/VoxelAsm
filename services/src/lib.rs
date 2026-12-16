//! Le contrat entre le noyau et le moteur du monde.
//!
//! Le moteur du monde (`MONDE.ELF`) est compilé à part, pour une cible qui permet SSE (le noyau, lui, calcule
//! sans). Le noyau le charge en haut de l'espace d'adressage ([`MONDE_VIRTUEL`]), avec les mêmes droits que
//! lui, et appelle son point d'entrée dans une tâche dont les registres SSE sont sauvés à chaque changement :
//! `extern "sysv64" fn(&'static Services) -> !`. Toutes les fonctions sont en convention System V.

#![no_std]

/// Marque en tête de [`Services`] : change quand la structure change.
pub const MAGIE: u64 = u64::from_le_bytes(*b"VOXMONDE");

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
}

unsafe impl Sync for Services {}
unsafe impl Send for Ecran {}
unsafe impl Sync for Ecran {}
