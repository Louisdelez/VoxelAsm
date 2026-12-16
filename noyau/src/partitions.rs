//! Tables des partitions : GPT, MBR (partitions principales), ou disque sans table (« superfloppy », un volume
//! FAT occupe tout le disque). Chaque partition devient un disque (`disques::ajouter_partition`).

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use crate::disques::{self, Disque};

/// Une partition trouvée, avec ce qui permet de la reconnaître (comme le chemin UEFI du volume de démarrage).
#[derive(Clone)]
pub struct Partition {
    pub disque: Arc<Disque>,
    /// 1 : MBR (signature du disque dans les 4 premiers octets) ; 2 : GPT (identifiant unique de la partition) ;
    /// 0 : disque sans table.
    pub genre_signature: u8,
    pub signature: [u8; 16],
    pub numero: u32,
    pub debut: u64,
    /// Type de la partition : octet de la table MBR (0 pour GPT), identifiant du type GPT (zéros pour MBR).
    pub type_mbr: u8,
    pub type_gpt: [u8; 16],
}

/// Type MBR du magasin du monde (0x7F : « réservé aux usages propres et aux projets d'essai »).
pub const MAGASIN_MBR: u8 = 0x7F;
/// Type GPT du magasin du monde : 87febcf9-4b6e-4ad0-acbe-800c2a7d7970.
pub const MAGASIN_GPT: [u8; 16] = [249, 188, 254, 135, 110, 75, 208, 74, 172, 190, 128, 12, 42, 125, 121, 112];

impl Partition {
    /// Une partition du magasin du monde.
    pub fn magasin(&self) -> bool {
        (self.genre_signature == 1 && self.type_mbr == MAGASIN_MBR) || (self.genre_signature == 2 && self.type_gpt == MAGASIN_GPT)
    }
}

fn u32_(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// Un secteur de démarrage FAT plausible (pour un disque sans table).
fn secteur_fat(s: &[u8]) -> bool {
    (s[0] == 0xEB || s[0] == 0xE9) && (&s[82..87] == b"FAT32" || &s[54..57] == b"FAT") && s[510] == 0x55 && s[511] == 0xAA
}

/// Cherche les partitions d'un disque entier et les ajoute à la liste des disques.
pub fn explorer(d: &Arc<Disque>) -> Vec<Partition> {
    let ts = d.taille_secteur as usize;
    let mut s0 = vec![0u8; ts];
    if d.lire(0, &mut s0).is_err() || s0[510] != 0x55 || s0[511] != 0xAA {
        return Vec::new();
    }
    let entrees: Vec<(u8, u64, u64)> = (0..4)
        .map(|i| {
            let e = &s0[446 + 16 * i..446 + 16 * (i + 1)];
            (e[4], u64::from(u32_(e, 8)), u64::from(u32_(e, 12)))
        })
        .collect();
    if entrees.iter().any(|e| e.0 == 0xEE) {
        if let Some(p) = gpt(d) {
            return p;
        }
    }
    // Table MBR plausible : types connus, partitions dans le disque, pas de chevauchement grossier.
    let valides: Vec<_> = entrees
        .iter()
        .enumerate()
        .filter(|(_, e)| e.0 != 0 && e.1 > 0 && e.2 > 0 && e.1 + e.2 <= d.secteurs)
        .collect();
    if secteur_fat(&s0) && valides.is_empty() {
        return vec![Partition {
            disque: d.clone(),
            genre_signature: 0,
            signature: [0; 16],
            numero: 0,
            debut: 0,
            type_mbr: 0,
            type_gpt: [0; 16],
        }];
    }
    let signature_disque = u32_(&s0, 440).to_le_bytes();
    let mut liste = Vec::new();
    for (i, e) in valides {
        if matches!(e.0, 0x05 | 0x0F | 0x85) {
            continue; // partitions étendues : plus tard
        }
        let numero = i as u32 + 1;
        let p = disques::ajouter_partition(d, numero, e.1, e.2);
        let mut signature = [0; 16];
        signature[..4].copy_from_slice(&signature_disque);
        liste.push(Partition { disque: p, genre_signature: 1, signature, numero, debut: e.1, type_mbr: e.0, type_gpt: [0; 16] });
    }
    liste
}

fn gpt(d: &Arc<Disque>) -> Option<Vec<Partition>> {
    let ts = d.taille_secteur as usize;
    let mut h = vec![0u8; ts];
    d.lire(1, &mut h).ok()?;
    if &h[0..8] != b"EFI PART" {
        return None;
    }
    let debut_table = u64_(&h, 72);
    let nombre = u32_(&h, 80).min(1024) as usize;
    let taille_entree = u32_(&h, 84) as usize;
    if taille_entree < 128 || taille_entree > 4096 {
        return None;
    }
    let octets = (nombre * taille_entree).div_ceil(ts) * ts;
    let mut t = vec![0u8; octets];
    d.lire(debut_table, &mut t).ok()?;
    let mut liste = Vec::new();
    for i in 0..nombre {
        let e = &t[i * taille_entree..(i + 1) * taille_entree];
        if e[0..16].iter().all(|&o| o == 0) {
            continue;
        }
        let (premier, dernier) = (u64_(e, 32), u64_(e, 40));
        if premier == 0 || dernier < premier || dernier >= d.secteurs {
            continue;
        }
        let numero = i as u32 + 1;
        let p = disques::ajouter_partition(d, numero, premier, dernier - premier + 1);
        liste.push(Partition {
            disque: p,
            genre_signature: 2,
            signature: e[16..32].try_into().unwrap(),
            numero,
            debut: premier,
            type_mbr: 0,
            type_gpt: e[0..16].try_into().unwrap(),
        });
    }
    Some(liste)
}
