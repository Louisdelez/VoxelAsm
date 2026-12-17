//! Préparer un volume FAT32 vide (spécification FAT de Microsoft, « FAT32 File System Specification ») : secteur
//! de démarrage et sa copie (secteur 6), secteur d'informations (FSInfo, 1 et 7), deux tables d'allocation,
//! dossier racine d'un cluster avec le nom du volume.

use alloc::vec;

use crate::{Disque, Erreur, ec16, ec32};

/// Secteurs réservés avant la première table.
const RESERVES: u64 = 32;
/// Il faut au moins 65 525 clusters pour que le volume soit lu comme du FAT32.
const CLUSTERS_MIN: u64 = 65_525;

/// Ce qui a été préparé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    pub secteurs_par_cluster: u64,
    pub secteurs_par_table: u64,
    pub clusters: u64,
}

/// Secteurs par cluster selon la taille (comme le formatage de Microsoft : 4 Kio jusqu'à 8 Gio…).
fn secteurs_par_cluster(octets: u64, ts: u64) -> u64 {
    let cluster = match octets {
        o if o < 260 << 20 => 512,
        o if o < 8 << 30 => 4096,
        o if o < 16 << 30 => 8192,
        o if o < 32 << 30 => 16384,
        _ => 32768,
    };
    (cluster / ts).max(1)
}

/// La géométrie d'un volume de `secteurs` secteurs.
pub fn calculer(secteurs: u64, ts: u64) -> Result<Volume, Erreur> {
    let spc = secteurs_par_cluster(secteurs * ts, ts);
    let par_secteur = ts / 4;
    // La table dépend du nombre de clusters, qui dépend de la table : on itère jusqu'à ce que ça tienne.
    let mut table = 1;
    loop {
        let clusters = secteurs.saturating_sub(RESERVES + 2 * table) / spc;
        let besoin = (clusters + 2).div_ceil(par_secteur);
        if besoin <= table {
            if clusters < CLUSTERS_MIN || clusters > 0x0FFF_FFF5 {
                return Err(Erreur::TropPetit);
            }
            return Ok(Volume { secteurs_par_cluster: spc, secteurs_par_table: table, clusters });
        }
        table = besoin;
    }
}

/// Prépare un volume FAT32 vide sur les secteurs `debut..debut+secteurs` du disque. `nom` : le nom du volume
/// (11 caractères au plus, en majuscules) ; `numero` : son numéro de série.
pub fn formater(d: &mut dyn Disque, debut: u64, secteurs: u64, nom: &str, numero: u32) -> Result<Volume, Erreur> {
    let ts = u64::from(d.taille_secteur());
    if ts != 512 && ts != 4096 {
        return Err(Erreur::Secteur);
    }
    let v = calculer(secteurs, ts)?;
    let t = ts as usize;
    let mut etiquette = [b' '; 11];
    for (i, c) in nom.bytes().filter(|c| c.is_ascii_graphic() || *c == b' ').take(11).enumerate() {
        etiquette[i] = c.to_ascii_uppercase();
    }

    // Secteur de démarrage.
    let mut b = vec![0u8; t];
    b[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
    b[3..11].copy_from_slice(b"VOXELASM");
    ec16(&mut b, 11, ts as u16);
    b[13] = v.secteurs_par_cluster as u8;
    ec16(&mut b, 14, RESERVES as u16);
    b[16] = 2;
    b[21] = 0xF8;
    ec16(&mut b, 24, 63);
    ec16(&mut b, 26, 255);
    ec32(&mut b, 28, debut.min(u64::from(u32::MAX)) as u32);
    ec32(&mut b, 32, secteurs.min(u64::from(u32::MAX)) as u32);
    ec32(&mut b, 36, v.secteurs_par_table as u32);
    ec32(&mut b, 44, 2); // dossier racine : cluster 2
    ec16(&mut b, 48, 1); // FSInfo
    ec16(&mut b, 50, 6); // copie du secteur de démarrage
    b[64] = 0x80;
    b[66] = 0x29;
    ec32(&mut b, 67, numero);
    b[71..82].copy_from_slice(&etiquette);
    b[82..90].copy_from_slice(b"FAT32   ");
    // Démarré par un vieux BIOS : « int 18h » (rien à démarrer ici).
    b[90..92].copy_from_slice(&[0xCD, 0x18]);
    b[510] = 0x55;
    b[511] = 0xAA;

    // Secteur d'informations : clusters libres (tous sauf la racine), prochain libre.
    let mut f = vec![0u8; t];
    ec32(&mut f, 0, 0x4161_5252);
    ec32(&mut f, 484, 0x6141_7272);
    ec32(&mut f, 488, (v.clusters - 1) as u32);
    ec32(&mut f, 492, 3);
    ec32(&mut f, 508, 0xAA55_0000);

    // Tout ce qui précède les données, remis à zéro, puis les secteurs écrits.
    let zero = vec![0u8; 64 * t];
    let fin = RESERVES + 2 * v.secteurs_par_table + v.secteurs_par_cluster;
    let mut s = 0;
    while s < fin {
        let k = (fin - s).min(64);
        if !d.ecrire(debut + s, &zero[..k as usize * t]) {
            return Err(Erreur::Disque);
        }
        s += k;
    }
    let mut table = vec![0u8; t];
    ec32(&mut table, 0, 0x0FFF_FFF8);
    ec32(&mut table, 4, 0x0FFF_FFFF);
    ec32(&mut table, 8, 0x0FFF_FFFF); // la racine : un cluster, fin de chaîne
    let mut racine = vec![0u8; t];
    racine[0..11].copy_from_slice(&etiquette);
    racine[11] = 0x08; // nom du volume
    let donnees = RESERVES + 2 * v.secteurs_par_table;
    let ok = d.ecrire(debut, &b)
        && d.ecrire(debut + 1, &f)
        && d.ecrire(debut + 6, &b)
        && d.ecrire(debut + 7, &f)
        && d.ecrire(debut + RESERVES, &table)
        && d.ecrire(debut + RESERVES + v.secteurs_par_table, &table)
        && d.ecrire(debut + donnees, &racine);
    if ok { Ok(v) } else { Err(Erreur::Disque) }
}
