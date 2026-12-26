//! Où va quoi sur le disque choisi.
//!
//! - **Disque entier** : tout ce qu'il contenait est perdu. Table GPT neuve : une partition EFI de 1 Gio (le
//!   système, ses deux emplacements, les logiciels installés, le chargeur ; moins sur un petit disque) puis le magasin du monde sur tout le reste.
//! - **À côté d'un autre système** : le disque a déjà une table GPT et une partition EFI (Windows, Linux…). Rien
//!   n'est déplacé ni effacé : le système va dans la partition EFI (dossiers `\EFI\VOXELASM` et `\VOXELASM`), le
//!   magasin dans la plus grande place libre (au moins 64 Mio ; il faut parfois d'abord réduire l'autre système
//!   avec ses propres outils). Un magasin déjà là (une installation précédente) est repris.

use alloc::string::String;

use crate::gpt::{Entree, TYPE_EFI, TYPE_MAGASIN, Table};
use crate::{Erreur, guid_aleatoire};

pub const MIO: u64 = 1 << 20;
/// La partition EFI d'un disque entier, au plus et au moins.
pub const EFI_MAX: u64 = 1024 * MIO;
pub const EFI_MIN: u64 = 128 * MIO;
/// Le plus petit magasin accepté.
pub const MAGASIN_MIN: u64 = 64 * MIO;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    DisqueEntier,
    ACote,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub mode: Mode,
    /// La table à écrire (celle du disque, complétée, pour « à côté »).
    pub table: Table,
    /// La partition EFI (numéro de partition, entrée).
    pub efi: (u32, Entree),
    /// La partition du magasin.
    pub magasin: (u32, Entree),
    /// La partition EFI est neuve (à formater).
    pub efi_neuve: bool,
    /// La partition du magasin est neuve (sinon : celle d'une installation précédente).
    pub magasin_neuf: bool,
}

/// La taille de la partition EFI d'un disque entier : 1 Gio, ou un huitième d'un disque de moins de 8 Gio. Avec des
/// secteurs de 4096 octets (un par cluster au moins), FAT32 demande au moins 256 Mio et ses tables.
pub fn efi_octets(secteurs: u64, ts: u64) -> u64 {
    let min = if ts > 512 { 264 * MIO } else { EFI_MIN };
    (secteurs * ts / 8 / MIO * MIO).clamp(min, EFI_MAX)
}

/// Tout le disque. `hasard` : 48 octets aléatoires (identifiants du disque et des partitions).
pub fn disque_entier(secteurs: u64, ts: u64, hasard: [u8; 48]) -> Result<Plan, Erreur> {
    let a = MIO / ts;
    let id = |i: usize| guid_aleatoire(hasard[16 * i..16 * (i + 1)].try_into().unwrap());
    let mut table = Table::vide(id(0), secteurs, ts as usize);
    let premier = table.premier_utilisable.div_ceil(a) * a;
    let fin_efi = premier + efi_octets(secteurs, ts) / ts - 1;
    let dernier = (table.dernier_utilisable + 1) / a * a - 1;
    if dernier <= fin_efi || (dernier - fin_efi) * ts < MAGASIN_MIN {
        return Err(Erreur::TropPetit);
    }
    let efi = Entree { genre: TYPE_EFI, unique: id(1), premier, dernier: fin_efi, attributs: 0, nom: String::from("Partition EFI") };
    let magasin =
        Entree { genre: TYPE_MAGASIN, unique: id(2), premier: fin_efi + 1, dernier, attributs: 0, nom: String::from("Monde VoxelAsm") };
    let ne = table.ajouter(efi.clone())?;
    let nm = table.ajouter(magasin.clone())?;
    Ok(Plan { mode: Mode::DisqueEntier, table, efi: (ne, efi), magasin: (nm, magasin), efi_neuve: true, magasin_neuf: true })
}

/// À côté de ce qui est sur le disque (sa table actuelle).
pub fn a_cote(actuelle: &Table, ts: u64, hasard: [u8; 16]) -> Result<Plan, Erreur> {
    let mut table = actuelle.clone();
    let (ne, efi) = table.partitions().find(|(_, e)| e.genre == TYPE_EFI).map(|(n, e)| (n, e.clone())).ok_or(Erreur::PasDePartitionEfi)?;
    let ancien = table.partitions().find(|(_, e)| e.genre == TYPE_MAGASIN).map(|(n, e)| (n, e.clone()));
    if let Some((nm, m)) = ancien {
        return Ok(Plan { mode: Mode::ACote, table, efi: (ne, efi), magasin: (nm, m), efi_neuve: false, magasin_neuf: false });
    }
    let &(premier, dernier) = table.libre(MIO / ts).first().ok_or(Erreur::TropPetit)?;
    if (dernier - premier + 1) * ts < MAGASIN_MIN {
        return Err(Erreur::TropPetit);
    }
    let m = Entree { genre: TYPE_MAGASIN, unique: guid_aleatoire(hasard), premier, dernier, attributs: 0, nom: String::from("Monde VoxelAsm") };
    let nm = table.ajouter(m.clone())?;
    Ok(Plan { mode: Mode::ACote, table, efi: (ne, efi), magasin: (nm, m), efi_neuve: false, magasin_neuf: true })
}
