//! Le cœur des périphériques virtio « à l'ancienne » de l'invité (virtio 0.9.5, sur PCI, registres en ports
//! d'entrée-sortie : chaque accès sort vers l'hôte, sans instruction à décoder) : registres communs, files en
//! mémoire de l'invité (descripteurs, anneau « disponible », anneau « utilisé »), interruption. La carte réseau
//! ([`super::carte`]) et la carte disque ([`super::disque`]) s'en servent ; leur configuration propre commence au
//! registre 0x14.

use alloc::vec;
use alloc::vec::Vec;

use super::Vue;

/// Taille des files (puissance de 2).
pub const TAILLE: u16 = 256;
const DESC_SUITE: u16 = 1;
const DESC_ECRITURE: u16 = 2;
/// Le pilote ne veut pas d'interruption pour cette file.
const AVAIL_SANS_INTERRUPTION: u16 = 1;
/// Premier registre de la configuration propre au périphérique.
pub const CONFIG: u16 = 0x14;

#[derive(Default, Clone, Copy)]
struct File {
    /// Adresse de la file / 4096 (0 : pas prête).
    pfn: u32,
    /// Prochaine entrée à prendre dans l'anneau « disponible ».
    prise: u16,
    /// Prochaine entrée de l'anneau « utilisé ».
    rendue: u16,
}

impl File {
    fn desc(&self) -> u64 {
        u64::from(self.pfn) << 12
    }
    fn avail(&self) -> u64 {
        self.desc() + 16 * u64::from(TAILLE)
    }
    fn used(&self) -> u64 {
        (self.avail() + 4 + 2 * u64::from(TAILLE) + 2).next_multiple_of(4096)
    }
}

/// Un descripteur d'une chaîne : adresse, longueur, écrivable par le périphérique.
#[derive(Clone, Copy)]
pub struct Morceau {
    pub adresse: u64,
    pub longueur: u32,
    pub ecriture: bool,
}

/// Ce qu'une écriture de registre demande au périphérique.
pub enum Evenement {
    /// Le pilote a mis des chaînes dans la file `n`.
    Notifier(u16),
    /// Le pilote a remis le périphérique à zéro.
    Remis,
}

pub struct Virtio {
    pub vue: Vue,
    /// Les caractéristiques offertes, celles choisies par le pilote.
    offertes: u32,
    caracteristiques: u32,
    choisie: u16,
    files: Vec<File>,
    statut: u8,
    isr: u8,
    /// L'ISR est passé de 0 à 1 : une interruption à lever.
    pub lever: bool,
}

impl Virtio {
    pub fn nouveau(vue: Vue, offertes: u32, files: usize) -> Virtio {
        Virtio { vue, offertes, caracteristiques: 0, choisie: 0, files: vec![File::default(); files], statut: 0, isr: 0, lever: false }
    }

    fn remettre(&mut self) {
        self.caracteristiques = 0;
        self.choisie = 0;
        self.files.fill(File::default());
        self.statut = 0;
        self.isr = 0;
        self.lever = false;
    }

    /// Lecture d'un registre commun ; `None` : un registre de la configuration propre.
    pub fn lire(&mut self, reg: u16) -> Option<u32> {
        let file = self.files.get(usize::from(self.choisie)).copied();
        Some(match reg {
            0x00 => self.offertes,
            0x04 => self.caracteristiques,
            0x08 => file.map_or(0, |f| f.pfn),
            0x0C => file.map_or(0, |_| u32::from(TAILLE)),
            0x0E => u32::from(self.choisie),
            0x12 => u32::from(self.statut),
            0x13 => {
                let v = self.isr;
                self.isr = 0;
                u32::from(v)
            }
            r if r >= CONFIG => return None,
            _ => 0,
        })
    }

    pub fn ecrire(&mut self, reg: u16, valeur: u32) -> Option<Evenement> {
        match reg {
            0x04 => self.caracteristiques = valeur & self.offertes,
            0x08 => {
                if let Some(f) = self.files.get_mut(usize::from(self.choisie)) {
                    *f = File { pfn: valeur, ..File::default() };
                }
            }
            0x0E => self.choisie = valeur as u16,
            0x10 => return Some(Evenement::Notifier(valeur as u16)),
            0x12 => {
                self.statut = valeur as u8;
                if self.statut == 0 {
                    self.remettre();
                    return Some(Evenement::Remis);
                }
            }
            _ => {}
        }
        None
    }

    fn l16(&self, a: u64) -> u16 {
        let mut b = [0u8; 2];
        self.vue.lire(a, &mut b);
        u16::from_le_bytes(b)
    }

    /// La chaîne de descripteurs qui commence à `tete`.
    fn chaine(&self, f: &File, tete: u16) -> Vec<Morceau> {
        let mut v = Vec::new();
        let mut i = tete;
        for _ in 0..TAILLE {
            if i >= TAILLE {
                break;
            }
            let mut d = [0u8; 16];
            if !self.vue.lire(f.desc() + 16 * u64::from(i), &mut d) {
                break;
            }
            let drapeaux = u16::from_le_bytes(d[12..14].try_into().unwrap());
            v.push(Morceau {
                adresse: u64::from_le_bytes(d[0..8].try_into().unwrap()),
                longueur: u32::from_le_bytes(d[8..12].try_into().unwrap()),
                ecriture: drapeaux & DESC_ECRITURE != 0,
            });
            if drapeaux & DESC_SUITE == 0 {
                break;
            }
            i = u16::from_le_bytes(d[14..16].try_into().unwrap());
        }
        v
    }

    /// La prochaine chaîne disponible de la file `n` : (tête, descripteurs).
    pub fn prendre(&mut self, n: usize) -> Option<(u16, Vec<Morceau>)> {
        let f = *self.files.get(n)?;
        if f.pfn == 0 || self.statut & 4 == 0 {
            return None;
        }
        let idx = self.l16(f.avail() + 2);
        if idx == f.prise {
            return None;
        }
        let tete = self.l16(f.avail() + 4 + 2 * u64::from(f.prise % TAILLE));
        self.files[n].prise = f.prise.wrapping_add(1);
        Some((tete, self.chaine(&f, tete)))
    }

    /// Rend une chaîne à l'invité (`longueur` octets écrits).
    pub fn rendre(&mut self, n: usize, tete: u16, longueur: u32) {
        let f = self.files[n];
        if f.pfn == 0 {
            return;
        }
        let e = f.used() + 4 + 8 * u64::from(f.rendue % TAILLE);
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&u32::from(tete).to_le_bytes());
        b[4..].copy_from_slice(&longueur.to_le_bytes());
        self.vue.ecrire(e, &b);
        let rendue = f.rendue.wrapping_add(1);
        self.vue.ecrire(f.used() + 2, &rendue.to_le_bytes());
        self.files[n].rendue = rendue;
    }

    /// Une interruption pour la file `n`, si le pilote en veut.
    pub fn signaler(&mut self, n: usize) {
        let f = self.files[n];
        if self.l16(f.avail()) & AVAIL_SANS_INTERRUPTION != 0 {
            return;
        }
        if self.isr & 1 == 0 {
            self.lever = true;
        }
        self.isr |= 1;
    }
}

/// Lit `taille` octets de `config` (la configuration propre) au décalage `i`, en petit-boutiste.
pub fn octets_config(config: &[u8], i: usize, taille: u8) -> u32 {
    let mut v = 0u32;
    for k in 0..usize::from(taille).min(4) {
        v |= u32::from(config.get(i + k).copied().unwrap_or(0)) << (8 * k);
    }
    v
}
