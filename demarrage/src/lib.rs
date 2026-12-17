//! Ce que le chargeur UEFI transmet au noyau, et rien d'autre : le contrat entre les deux.
//!
//! Le chargeur remplit [`InfosDemarrage`], quitte le firmware (`ExitBootServices`) puis saute au noyau avec un
//! pointeur vers cette structure dans `rdi` (convention System V). La mémoire basse est vue à l'identique
//! (adresse virtuelle = adresse physique) jusqu'à `identite_fin` ; le noyau est en haut de l'espace d'adressage.

#![no_std]

pub mod ab;

/// Marque en tête de [`InfosDemarrage`] : change quand la structure change.
pub const MAGIE: u64 = u64::from_le_bytes(*b"VOXOS-N1");

/// Adresse virtuelle où le noyau est placé (les 2 derniers Gio de l'espace d'adressage).
pub const NOYAU_VIRTUEL: u64 = 0xFFFF_FFFF_8000_0000;

/// Taille maximale du texte des options (`\VOXELASM\OPTIONS.TXT`).
pub const OPTIONS_MAX: usize = 1024;

/// Format des pixels de l'écran.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormatPixel {
    /// Octets dans l'ordre rouge, vert, bleu, réservé.
    Rvb = 0,
    /// Octets dans l'ordre bleu, vert, rouge, réservé (le plus courant).
    Bvr = 1,
    /// Couleurs décrites par des masques (`Ecran::masques` : rouge, vert, bleu, réservé).
    Masques = 2,
}

/// L'écran laissé par le firmware (Graphics Output Protocol), en 32 bits par pixel.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Ecran {
    pub base: u64,
    pub taille: u64,
    pub largeur: u32,
    pub hauteur: u32,
    /// Pixels par ligne (au moins `largeur`).
    pub pas: u32,
    pub format: FormatPixel,
    pub masques: [u32; 4],
}

/// Une entrée de la carte de la mémoire, telle que l'UEFI la donne (`EFI_MEMORY_DESCRIPTOR`).
/// Les entrées se suivent tous les `carte_pas` octets, qui peut dépasser la taille de cette structure.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ZoneMemoire {
    pub genre: u32,
    pub _reserve: u32,
    pub physique: u64,
    pub virtuelle: u64,
    pub pages: u64,
    pub attributs: u64,
}

/// Genres de zones de la carte de la mémoire (numéros de l'UEFI).
pub mod genre {
    pub const RESERVE: u32 = 0;
    pub const CHARGEUR_CODE: u32 = 1;
    pub const CHARGEUR_DONNEES: u32 = 2;
    pub const DEMARRAGE_CODE: u32 = 3;
    pub const DEMARRAGE_DONNEES: u32 = 4;
    pub const EXECUTION_CODE: u32 = 5;
    pub const EXECUTION_DONNEES: u32 = 6;
    pub const LIBRE: u32 = 7;
    pub const INUTILISABLE: u32 = 8;
    pub const ACPI_RECUPERABLE: u32 = 9;
    pub const ACPI_NVS: u32 = 10;
    pub const ES_MEMOIRE: u32 = 11;
    pub const ES_PORTS: u32 = 12;
    pub const PAL: u32 = 13;
    pub const PERSISTANTE: u32 = 14;

    /// Mémoire vive que le système peut reprendre une fois le firmware quitté (le chargeur et les données
    /// du chargeur en font partie : le noyau saura ce qu'il doit en garder).
    pub const fn reutilisable(g: u32) -> bool {
        matches!(g, CHARGEUR_CODE | CHARGEUR_DONNEES | DEMARRAGE_CODE | DEMARRAGE_DONNEES | LIBRE)
    }
}

/// Tout ce que le chargeur transmet au noyau.
#[repr(C)]
#[derive(Debug)]
pub struct InfosDemarrage {
    pub magie: u64,
    pub ecran: Ecran,
    /// Carte de la mémoire, prise juste avant de quitter le firmware.
    pub carte: u64,
    pub carte_taille: u64,
    pub carte_pas: u64,
    /// Table RSDP de l'ACPI (0 si absente).
    pub rsdp: u64,
    /// Services d'exécution de l'UEFI (`EFI_RUNTIME_SERVICES`), toujours utilisables (vue identique).
    pub services_execution: u64,
    /// Où le noyau a été copié en mémoire physique, et sa taille.
    pub noyau_physique: u64,
    pub noyau_taille: u64,
    /// Le fichier `\VOXELASM\MONDE.ELF` (moteur du monde) lu par le chargeur, tel quel : adresse physique et
    /// taille (0 s'il est absent). Lu par le firmware, il ne dépend d'aucun pilote de disque du noyau.
    pub monde_physique: u64,
    pub monde_taille: u64,
    /// Pile du noyau (adresses vues à l'identique).
    pub pile_base: u64,
    pub pile_taille: u64,
    /// Table des pages de premier niveau (PML4), et fin de la zone vue à l'identique.
    pub tables_pages: u64,
    pub identite_fin: u64,
    /// Fréquence approximative du compteur du processeur (TSC), mesurée avec le firmware.
    pub tsc_hz: u64,
    /// Texte de `\VOXELASM\OPTIONS.TXT` s'il existe (mots séparés par des espaces).
    pub options: [u8; OPTIONS_MAX],
    pub options_taille: u32,
    /// Partition d'où le chargeur a été lu (nœud « disque dur » du chemin du périphérique UEFI), pour que le
    /// noyau retrouve son volume de démarrage.
    pub volume: VolumeDemarrage,
    /// L'emplacement du système démarré (`b'A'`, `b'B'`, ou 0 : système rangé à l'ancienne, sans emplacement).
    pub emplacement: u8,
    /// 1 : démarrage d'essai d'une relève (à confirmer, voir [`ab`]).
    pub essai: u8,
    /// La relève abandonnée à ce démarrage (ses essais épuisés, ou son noyau illisible), 0 sinon.
    pub repli: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct VolumeDemarrage {
    /// 0 : inconnu ; 1 : table MBR (signature du disque dans les 4 premiers octets) ; 2 : GPT (identifiant unique
    /// de la partition).
    pub genre_signature: u8,
    pub numero: u32,
    pub debut: u64,
    pub secteurs: u64,
    pub signature: [u8; 16],
}

impl InfosDemarrage {
    /// Les entrées de la carte de la mémoire.
    ///
    /// # Sûreté
    /// `carte`, `carte_taille` et `carte_pas` doivent décrire une carte valide et accessible.
    pub unsafe fn zones(&self) -> impl Iterator<Item = ZoneMemoire> + '_ {
        let n = if self.carte_pas == 0 { 0 } else { self.carte_taille / self.carte_pas };
        (0..n).map(move |i| unsafe {
            core::ptr::read_unaligned((self.carte + i * self.carte_pas) as *const ZoneMemoire)
        })
    }

    /// Le texte des options.
    pub fn options(&self) -> &str {
        let n = (self.options_taille as usize).min(OPTIONS_MAX);
        core::str::from_utf8(&self.options[..n]).unwrap_or("")
    }

    /// Vrai si le mot `mot` figure dans les options.
    pub fn option(&self, mot: &str) -> bool {
        self.options().split_ascii_whitespace().any(|m| m == mot)
    }
}
