//! Le strict nécessaire de l'UEFI pour le chargeur, écrit à la main d'après la spécification (UEFI 2.10) :
//! tables système et services de démarrage, protocoles de l'image chargée, des fichiers et de l'écran.
//! Les champs inutilisés sont gardés comme `usize` pour conserver les positions.

#![allow(dead_code)]

use core::ffi::c_void;

pub type Handle = *mut c_void;
pub type Status = usize;

pub const SUCCES: Status = 0;
const ERREUR: usize = 1 << (usize::BITS - 1);
pub const TAMPON_TROP_PETIT: Status = ERREUR | 5;
pub const INTROUVABLE: Status = ERREUR | 14;

#[repr(C)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

pub const GUID_IMAGE_CHARGEE: Guid =
    Guid(0x5B1B31A1, 0x9562, 0x11D2, [0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
pub const GUID_FICHIERS: Guid =
    Guid(0x964E5B22, 0x6459, 0x11D2, [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
pub const GUID_CHEMIN: Guid =
    Guid(0x09576E91, 0x6D3F, 0x11D2, [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
pub const GUID_ECRAN: Guid =
    Guid(0x9042A9DE, 0x23DC, 0x4A38, [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A]);
pub const GUID_ACPI2: Guid =
    Guid(0x8868E871, 0xE4F1, 0x11D3, [0xBC, 0x22, 0x00, 0x80, 0xC7, 0x3C, 0x88, 0x34]);
pub const GUID_ACPI1: Guid =
    Guid(0xEB9D2D30, 0x2D88, 0x11D3, [0x9A, 0x16, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D]);

impl Guid {
    pub fn egal(&self, autre: &Guid) -> bool {
        self.0 == autre.0 && self.1 == autre.1 && self.2 == autre.2 && self.3 == autre.3
    }
}

#[repr(C)]
pub struct EnTete {
    pub signature: u64,
    pub revision: u32,
    pub taille: u32,
    pub crc32: u32,
    pub reserve: u32,
}

#[repr(C)]
pub struct TableSysteme {
    pub en_tete: EnTete,
    pub fabricant: *const u16,
    pub revision_fabricant: u32,
    pub console_entree_poignee: Handle,
    pub console_entree: *mut c_void,
    pub console_sortie_poignee: Handle,
    pub console_sortie: *mut SortieTexte,
    pub erreur_poignee: Handle,
    pub erreur: *mut SortieTexte,
    pub services_execution: *mut c_void,
    pub services_demarrage: *mut ServicesDemarrage,
    pub nb_tables: usize,
    pub tables: *const TableConfiguration,
}

#[repr(C)]
pub struct TableConfiguration {
    pub guid: Guid,
    pub table: *mut c_void,
}

#[repr(C)]
pub struct SortieTexte {
    pub reinitialiser: usize,
    pub ecrire: unsafe extern "efiapi" fn(*mut SortieTexte, *const u16) -> Status,
}

/// Types d'allocation et de mémoire utilisés.
pub const ALLOUER_N_IMPORTE_OU: u32 = 0;
pub const DONNEES_CHARGEUR: u32 = 2;

#[repr(C)]
pub struct ServicesDemarrage {
    pub en_tete: EnTete,
    pub elever_tpl: usize,
    pub restaurer_tpl: usize,
    pub allouer_pages: unsafe extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status,
    pub liberer_pages: usize,
    pub carte_memoire:
        unsafe extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> Status,
    pub allouer: unsafe extern "efiapi" fn(u32, usize, *mut *mut u8) -> Status,
    pub liberer: usize,
    pub creer_evenement: usize,
    pub regler_minuterie: usize,
    pub attendre_evenement: usize,
    pub signaler_evenement: usize,
    pub fermer_evenement: usize,
    pub tester_evenement: usize,
    pub installer_protocole: usize,
    pub reinstaller_protocole: usize,
    pub desinstaller_protocole: usize,
    pub protocole: unsafe extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> Status,
    pub reserve: usize,
    pub notifier_protocole: usize,
    pub chercher_poignee: usize,
    pub chercher_chemin: usize,
    pub installer_table: usize,
    pub charger_image: usize,
    pub demarrer_image: usize,
    pub sortir: usize,
    pub decharger_image: usize,
    pub quitter: unsafe extern "efiapi" fn(Handle, usize) -> Status,
    pub compteur: usize,
    pub attendre: unsafe extern "efiapi" fn(usize) -> Status,
    pub chien_de_garde: unsafe extern "efiapi" fn(usize, u64, usize, *const u16) -> Status,
    pub connecter: usize,
    pub deconnecter: usize,
    pub ouvrir_protocole: usize,
    pub fermer_protocole: usize,
    pub infos_ouverture: usize,
    pub protocoles_poignee: usize,
    pub chercher_poignees: usize,
    pub chercher_protocole: unsafe extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status,
}

#[repr(C)]
pub struct ImageChargee {
    pub revision: u32,
    pub parent: Handle,
    pub table_systeme: *mut TableSysteme,
    pub peripherique: Handle,
    pub chemin: *mut c_void,
    pub reserve: *mut c_void,
    pub options_taille: u32,
    pub options: *mut c_void,
    pub base: *mut c_void,
    pub taille: u64,
}

#[repr(C)]
pub struct SystemeFichiers {
    pub revision: u64,
    pub ouvrir_volume: unsafe extern "efiapi" fn(*mut SystemeFichiers, *mut *mut Fichier) -> Status,
}

pub const LECTURE: u64 = 1;
pub const ECRITURE_FICHIER: u64 = 2;
pub const CREATION: u64 = 1 << 63;

#[repr(C)]
pub struct Fichier {
    pub revision: u64,
    pub ouvrir: unsafe extern "efiapi" fn(*mut Fichier, *mut *mut Fichier, *const u16, u64, u64) -> Status,
    pub fermer: unsafe extern "efiapi" fn(*mut Fichier) -> Status,
    /// Supprime le fichier (et le ferme).
    pub supprimer: unsafe extern "efiapi" fn(*mut Fichier) -> Status,
    pub lire: unsafe extern "efiapi" fn(*mut Fichier, *mut usize, *mut u8) -> Status,
    pub ecrire: unsafe extern "efiapi" fn(*mut Fichier, *mut usize, *const u8) -> Status,
    pub position: unsafe extern "efiapi" fn(*mut Fichier, *mut u64) -> Status,
    pub placer: unsafe extern "efiapi" fn(*mut Fichier, u64) -> Status,
    pub lire_infos: usize,
    pub ecrire_infos: usize,
    /// Écrit sur le support ce qui est encore en mémoire.
    pub vider: unsafe extern "efiapi" fn(*mut Fichier) -> Status,
}

#[repr(C)]
pub struct Ecran {
    pub mode_infos: usize,
    pub choisir_mode: usize,
    pub copier: usize,
    pub mode: *const ModeEcran,
}

#[repr(C)]
pub struct ModeEcran {
    pub nb_modes: u32,
    pub mode: u32,
    pub infos: *const InfosMode,
    pub taille_infos: usize,
    pub base: u64,
    pub taille: usize,
}

#[repr(C)]
pub struct InfosMode {
    pub version: u32,
    pub largeur: u32,
    pub hauteur: u32,
    pub format: u32,
    pub masques: [u32; 4],
    pub pas: u32,
}

/// Chaîne UTF-16 terminée par 0, construite à la compilation à partir d'une chaîne ASCII.
pub const fn utf16<const N: usize>(s: &str) -> [u16; N] {
    let octets = s.as_bytes();
    assert!(octets.len() + 1 == N);
    let mut r = [0u16; N];
    let mut i = 0;
    while i < octets.len() {
        assert!(octets[i] < 0x80);
        r[i] = octets[i] as u16;
        i += 1;
    }
    r
}

/// `w!("texte")` : pointeur vers la chaîne UTF-16 correspondante (alignée, comme l'UEFI l'exige).
#[macro_export]
macro_rules! w {
    ($s:literal) => {{
        const S: &str = $s;
        const N: usize = S.len() + 1;
        static A: [u16; N] = $crate::efi::utf16::<N>(S);
        A.as_ptr()
    }};
}
