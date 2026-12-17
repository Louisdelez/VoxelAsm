//! La table des partitions GPT (UEFI, chapitre 5) : un MBR « protecteur » au secteur 0, l'entête au secteur 1 et
//! sa copie au dernier secteur, la table des entrées (128 entrées de 128 octets) après l'entête et avant la copie.
//! Chaque entête porte la somme CRC-32 de lui-même et de la table.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::{Disque, Erreur, crc32, ec32, ec64, lu32, lu64};

/// Partition EFI : c12a7328-f81f-11d2-ba4b-00a0c93ec93b.
pub const TYPE_EFI: [u8; 16] = [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B];
/// Magasin du monde : 87febcf9-4b6e-4ad0-acbe-800c2a7d7970.
pub const TYPE_MAGASIN: [u8; 16] = [249, 188, 254, 135, 110, 75, 208, 74, 172, 190, 128, 12, 42, 125, 121, 112];
/// Données de base de Microsoft (exemple d'« autre système ») : ebd0a0a2-b9e5-4433-87c0-68b6b72699c7.
pub const TYPE_DONNEES: [u8; 16] = [0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7];

/// Entrées de la table (le minimum de la norme, ce que tout le monde fait).
pub const ENTREES: usize = 128;
pub const TAILLE_ENTREE: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entree {
    pub genre: [u8; 16],
    pub unique: [u8; 16],
    pub premier: u64,
    /// Dernier secteur, compris.
    pub dernier: u64,
    pub attributs: u64,
    pub nom: String,
}

impl Entree {
    pub fn secteurs(&self) -> u64 {
        self.dernier - self.premier + 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub disque: [u8; 16],
    pub premier_utilisable: u64,
    pub dernier_utilisable: u64,
    /// Les entrées à leur place (`None` : libre) ; le numéro de partition est l'indice + 1.
    pub entrees: Vec<Option<Entree>>,
}

/// Secteurs de la table des entrées.
fn secteurs_table(ts: usize) -> u64 {
    (ENTREES * TAILLE_ENTREE).div_ceil(ts) as u64
}

impl Table {
    /// Une table vide pour un disque de `secteurs` secteurs.
    pub fn vide(disque: [u8; 16], secteurs: u64, ts: usize) -> Table {
        let t = secteurs_table(ts);
        Table { disque, premier_utilisable: 2 + t, dernier_utilisable: secteurs - 2 - t, entrees: vec![None; ENTREES] }
    }

    /// Ajoute une entrée à la première place libre ; rend son numéro de partition.
    pub fn ajouter(&mut self, e: Entree) -> Result<u32, Erreur> {
        let i = self.entrees.iter().position(Option::is_none).ok_or(Erreur::TablePleine)?;
        self.entrees[i] = Some(e);
        Ok(i as u32 + 1)
    }

    pub fn partitions(&self) -> impl Iterator<Item = (u32, &Entree)> {
        self.entrees.iter().enumerate().filter_map(|(i, e)| e.as_ref().map(|e| (i as u32 + 1, e)))
    }

    /// Les morceaux de place libre `(premier, dernier)`, alignés sur `alignement` secteurs, d'au moins un
    /// alignement, du plus grand au plus petit.
    pub fn libre(&self, alignement: u64) -> Vec<(u64, u64)> {
        let mut occupe: Vec<(u64, u64)> = self.partitions().map(|(_, e)| (e.premier, e.dernier)).collect();
        occupe.sort();
        let mut libre = Vec::new();
        let mut debut = self.premier_utilisable;
        let mut pousser = |a: u64, b: u64| {
            let a = a.div_ceil(alignement) * alignement;
            // b compris : le dernier secteur utilisable d'un bloc aligné.
            let fin = (b + 1) / alignement * alignement;
            if fin > a {
                libre.push((a, fin - 1));
            }
        };
        for (p, d) in occupe {
            if p > debut {
                pousser(debut, p - 1);
            }
            debut = debut.max(d + 1);
        }
        if self.dernier_utilisable >= debut {
            pousser(debut, self.dernier_utilisable);
        }
        libre.sort_by(|a, b| (b.1 - b.0).cmp(&(a.1 - a.0)));
        libre
    }
}

/// Lit la table d'un disque (l'entête principal, sinon sa copie). `None` sans table valide.
pub fn lire(d: &mut dyn Disque) -> Result<Option<Table>, Erreur> {
    let ts = d.taille_secteur() as usize;
    let mut h = vec![0u8; ts];
    for lba in [1, d.secteurs() - 1] {
        if !d.lire(lba, &mut h) {
            return Err(Erreur::Disque);
        }
        if let Some(t) = lire_entete(d, &h, lba)? {
            return Ok(Some(t));
        }
    }
    Ok(None)
}

fn lire_entete(d: &mut dyn Disque, h: &[u8], lba: u64) -> Result<Option<Table>, Erreur> {
    let ts = d.taille_secteur() as usize;
    if &h[0..8] != b"EFI PART" {
        return Ok(None);
    }
    let taille = lu32(h, 12) as usize;
    if !(92..=ts).contains(&taille) || lu64(h, 24) != lba {
        return Ok(None);
    }
    let mut copie = h[..taille].to_vec();
    ec32(&mut copie, 16, 0);
    if crc32(&copie) != lu32(h, 16) {
        return Ok(None);
    }
    let (debut_table, nombre, taille_entree) = (lu64(h, 72), lu32(h, 80) as usize, lu32(h, 84) as usize);
    if nombre == 0 || nombre > 1024 || taille_entree < 128 || taille_entree > 1024 {
        return Ok(None);
    }
    let mut t = vec![0u8; (nombre * taille_entree).div_ceil(ts) * ts];
    if !d.lire(debut_table, &mut t) {
        return Err(Erreur::Disque);
    }
    if crc32(&t[..nombre * taille_entree]) != lu32(h, 88) {
        return Ok(None);
    }
    let mut entrees = Vec::new();
    for i in 0..nombre {
        let e = &t[i * taille_entree..(i + 1) * taille_entree];
        if e[0..16].iter().all(|&o| o == 0) {
            entrees.push(None);
            continue;
        }
        let nom: Vec<u16> = (0..36).map(|k| crate::lu16(e, 56 + 2 * k)).take_while(|&c| c != 0).collect();
        entrees.push(Some(Entree {
            genre: e[0..16].try_into().unwrap(),
            unique: e[16..32].try_into().unwrap(),
            premier: lu64(e, 32),
            dernier: lu64(e, 40),
            attributs: lu64(e, 48),
            nom: String::from_utf16_lossy(&nom),
        }));
    }
    // Une table plus courte que la nôtre s'allonge (les places ajoutées sont libres) ; on écrit toujours 128
    // entrées de 128 octets.
    if taille_entree != TAILLE_ENTREE || nombre > ENTREES {
        if entrees.iter().skip(ENTREES).any(Option::is_some) {
            return Ok(None);
        }
    }
    entrees.resize(ENTREES, None);
    Ok(Some(Table { disque: h[56..72].try_into().unwrap(), premier_utilisable: lu64(h, 40), dernier_utilisable: lu64(h, 48), entrees }))
}

/// Écrit la table : MBR protecteur, entêtes et tables principaux et de secours.
pub fn ecrire(d: &mut dyn Disque, t: &Table) -> Result<(), Erreur> {
    let ts = d.taille_secteur() as usize;
    if ts != 512 && ts != 4096 {
        return Err(Erreur::Secteur);
    }
    let n = d.secteurs();
    let st = secteurs_table(ts);
    if t.premier_utilisable < 2 + st || t.dernier_utilisable > n - 2 - st {
        return Err(Erreur::TropPetit);
    }

    // Les entrées.
    let mut table = vec![0u8; st as usize * ts];
    for (i, e) in t.entrees.iter().enumerate() {
        let Some(e) = e else { continue };
        let o = i * TAILLE_ENTREE;
        table[o..o + 16].copy_from_slice(&e.genre);
        table[o + 16..o + 32].copy_from_slice(&e.unique);
        ec64(&mut table, o + 32, e.premier);
        ec64(&mut table, o + 40, e.dernier);
        ec64(&mut table, o + 48, e.attributs);
        for (k, c) in e.nom.encode_utf16().take(36).enumerate() {
            crate::ec16(&mut table, o + 56 + 2 * k, c);
        }
    }
    let somme_table = crc32(&table[..ENTREES * TAILLE_ENTREE]);

    let entete = |courant: u64, autre: u64, debut_table: u64| {
        let mut h = vec![0u8; ts];
        h[0..8].copy_from_slice(b"EFI PART");
        ec32(&mut h, 8, 0x0001_0000);
        ec32(&mut h, 12, 92);
        ec64(&mut h, 24, courant);
        ec64(&mut h, 32, autre);
        ec64(&mut h, 40, t.premier_utilisable);
        ec64(&mut h, 48, t.dernier_utilisable);
        h[56..72].copy_from_slice(&t.disque);
        ec64(&mut h, 72, debut_table);
        ec32(&mut h, 80, ENTREES as u32);
        ec32(&mut h, 84, TAILLE_ENTREE as u32);
        ec32(&mut h, 88, somme_table);
        let s = crc32(&h[..92]);
        ec32(&mut h, 16, s);
        h
    };

    // MBR protecteur : une seule partition de type 0xEE qui couvre le disque (au plus 2^32 - 1 secteurs).
    let mut mbr = vec![0u8; ts];
    let e = &mut mbr[446..462];
    e[1..4].copy_from_slice(&[0x00, 0x02, 0x00]);
    e[4] = 0xEE;
    e[5..8].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
    ec32(e, 8, 1);
    ec32(e, 12, (n - 1).min(0xFFFF_FFFF) as u32);
    mbr[510] = 0x55;
    mbr[511] = 0xAA;

    // Un MBR protecteur déjà là reste tel quel (avec le code de démarrage d'un autre système).
    let mut s0 = vec![0u8; ts];
    let garder = d.lire(0, &mut s0) && s0[510] == 0x55 && s0[511] == 0xAA && (0..4).any(|i| s0[446 + 16 * i + 4] == 0xEE);

    // La copie de secours d'abord : une coupure au milieu laisse l'ancienne table principale ou la nouvelle.
    let ok = d.ecrire(n - 1 - st, &table)
        && d.ecrire(n - 1, &entete(n - 1, 1, n - 1 - st))
        && d.ecrire(2, &table)
        && d.ecrire(1, &entete(1, n - 1, 2))
        && (garder || d.ecrire(0, &mbr));
    if ok { Ok(()) } else { Err(Erreur::Disque) }
}
