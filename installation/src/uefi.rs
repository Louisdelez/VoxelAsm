//! L'entrée de démarrage du firmware : une variable `Boot####` (une « option de chargement » : actif, nom, chemin
//! du chargeur) et sa place en tête de `BootOrder` (UEFI, 3.1.3).

use alloc::string::String;
use alloc::vec::Vec;

/// Le fournisseur des variables globales de l'UEFI : 8be4df61-93ca-11d2-aa0d-00e098032b8c.
pub const GUID_GLOBAL: [u8; 16] = [0x61, 0xDF, 0xE4, 0x8B, 0xCA, 0x93, 0xD2, 0x11, 0xAA, 0x0D, 0x00, 0xE0, 0x98, 0x03, 0x2B, 0x8C];
/// Gardée après extinction, lue au démarrage et par le système.
pub const ATTRIBUTS: u32 = 0x1 | 0x2 | 0x4;
/// Le chemin du chargeur sur la partition EFI.
pub const CHEMIN_CHARGEUR: &str = "\\EFI\\VOXELASM\\BOOTX64.EFI";
/// Le chemin par défaut des supports amovibles (et des disques sans entrée).
pub const CHEMIN_PAR_DEFAUT: &str = "\\EFI\\BOOT\\BOOTX64.EFI";
pub const DESCRIPTION: &str = "VoxelAsm";

/// `Boot0003` en UTF-16 (sans zéro final).
pub fn nom_option(n: u16) -> Vec<u16> {
    let mut s = String::from("Boot");
    for k in (0..4).rev() {
        s.push(char::from_digit(u32::from((n >> (4 * k)) & 0xF), 16).unwrap().to_ascii_uppercase());
    }
    s.encode_utf16().collect()
}

pub fn nom(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Le chemin de périphérique UEFI d'un fichier sur une partition GPT : nœud « disque dur » (numéro, premier
/// secteur, taille, identifiant unique de la partition) puis nœud « chemin de fichier », puis la fin.
pub fn chemin(numero: u32, premier: u64, secteurs: u64, unique: [u8; 16], fichier: &str) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&[4, 1, 42, 0]);
    v.extend_from_slice(&numero.to_le_bytes());
    v.extend_from_slice(&premier.to_le_bytes());
    v.extend_from_slice(&secteurs.to_le_bytes());
    v.extend_from_slice(&unique);
    v.extend_from_slice(&[2, 2]); // table GPT, signature : identifiant de la partition
    let f: Vec<u16> = fichier.encode_utf16().chain([0]).collect();
    let n = 4 + 2 * f.len();
    v.extend_from_slice(&[4, 4]);
    v.extend_from_slice(&(n as u16).to_le_bytes());
    for c in f {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.extend_from_slice(&[0x7F, 0xFF, 4, 0]);
    v
}

/// Une option de chargement active : attributs, taille du chemin, description, chemin.
pub fn option(description: &str, chemin: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&1u32.to_le_bytes());
    v.extend_from_slice(&(chemin.len() as u16).to_le_bytes());
    for c in description.encode_utf16().chain([0]) {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.extend_from_slice(chemin);
    v
}

/// Le chemin d'une option de chargement (après la description).
pub fn chemin_de(option: &[u8]) -> Option<&[u8]> {
    if option.len() < 6 {
        return None;
    }
    let n = u16::from_le_bytes([option[4], option[5]]) as usize;
    let mut i = 6;
    while i + 1 < option.len() && (option[i], option[i + 1]) != (0, 0) {
        i += 2;
    }
    option.get(i + 2..i + 2 + n)
}

/// `BootOrder` avec `n` en tête (et nulle part ailleurs).
pub fn ordre_avec(ordre: &[u8], n: u16) -> Vec<u8> {
    let mut v = n.to_le_bytes().to_vec();
    for c in ordre.chunks_exact(2) {
        if u16::from_le_bytes([c[0], c[1]]) != n {
            v.extend_from_slice(c);
        }
    }
    v
}

/// Les numéros de `BootOrder`.
pub fn numeros(ordre: &[u8]) -> Vec<u16> {
    ordre.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}
