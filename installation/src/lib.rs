//! Installer le système sur un disque, depuis le monde : ce qui s'écrit secteur par secteur, sans dépendre d'un
//! pilote (bibliothèque `no_std`, utilisée par le moteur du monde, testée sur le Mac par `make installation-test`).
//!
//! - [`gpt`] : la table des partitions GPT (lire, écrire, place libre) ;
//! - [`fat32`] : préparer un volume FAT32 vide (la partition EFI du système) ;
//! - [`uefi`] : l'entrée de démarrage du firmware (`Boot####`, `BootOrder`) ;
//! - [`plan`] : où va quoi — un **disque entier** (partition EFI neuve, magasin du monde sur le reste) ou **à côté
//!   d'un autre système** (sa partition EFI est partagée, le magasin va dans la place libre ; rien d'autre ne
//!   bouge).
//!
//! Le moteur copie ensuite les fichiers (par le FAT32 du noyau) et le magasin.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod fat32;
pub mod gpt;
pub mod plan;
pub mod uefi;

#[cfg(test)]
mod tests;

/// Un disque vu secteur par secteur.
pub trait Disque {
    fn taille_secteur(&self) -> u32;
    fn secteurs(&self) -> u64;
    /// Lit `tampon.len() / taille_secteur` secteurs à partir de `lba`.
    fn lire(&mut self, lba: u64, tampon: &mut [u8]) -> bool;
    fn ecrire(&mut self, lba: u64, donnees: &[u8]) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erreur {
    /// Lecture ou écriture refusée par le disque.
    Disque,
    /// Pas de table GPT valide.
    PasDeTable,
    /// Disque ou place trop petits.
    TropPetit,
    /// Pas de partition EFI (installation à côté d'un autre système).
    PasDePartitionEfi,
    /// Plus d'entrée libre dans la table.
    TablePleine,
    /// Taille de secteur non prise en charge (512 ou 4096 octets).
    Secteur,
}

/// Un identifiant (GUID) tiré du hasard (version 4), à partir de 16 octets aléatoires.
pub fn guid_aleatoire(mut o: [u8; 16]) -> [u8; 16] {
    o[7] = (o[7] & 0x0F) | 0x40;
    o[8] = (o[8] & 0x3F) | 0x80;
    o
}

/// CRC-32 (IEEE 802.3, celui de la GPT et de zlib).
pub fn crc32(donnees: &[u8]) -> u32 {
    let mut c = !0u32;
    for &o in donnees {
        c ^= u32::from(o);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

pub(crate) fn lu16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
pub(crate) fn lu32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
pub(crate) fn lu64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
pub(crate) fn ec16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
pub(crate) fn ec32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
pub(crate) fn ec64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}
