//! La carte réseau de l'invité : virtio-net « à l'ancienne » (virtio 0.9.5, sur PCI, registres en ports
//! d'entrée-sortie : chaque accès sort vers l'hôte, sans instruction à décoder), branchée sur le pont du réseau
//! de l'hôte ([`crate::reseau::Port`]). Deux files : réception (0) et émission (1). Linux s'en sert avec son
//! pilote `virtio_net` (module chargé par l'init du caisson) et `virtio-pci` (dans le noyau).

use alloc::sync::Arc;
use alloc::vec::Vec;

use super::Vue;
use crate::reseau::Port;

/// Taille des files (puissance de 2).
const TAILLE: u16 = 256;
/// L'en-tête de chaque trame (`struct virtio_net_hdr`, sans `VIRTIO_NET_F_MRG_RXBUF`).
const ENTETE: usize = 10;
const F_MAC: u32 = 1 << 5;
const F_STATUS: u32 = 1 << 16;
const DESC_SUITE: u16 = 1;
const DESC_ECRITURE: u16 = 2;
/// Le pilote ne veut pas d'interruption pour cette file.
const AVAIL_SANS_INTERRUPTION: u16 = 1;

/// La taille de la zone de ports de la carte (BAR 0).
pub const PORTS: u16 = 0x20;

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

pub struct CarteReseau {
    pub port: Arc<Port>,
    vue: Vue,
    caracteristiques: u32,
    choisie: u16,
    files: [File; 2],
    statut: u8,
    isr: u8,
    /// L'ISR est passé de 0 à 1 : une interruption à lever.
    pub lever: bool,
    /// Une trame reçue qui attend un tampon de l'invité.
    attente: Option<Vec<u8>>,
}

impl Drop for CarteReseau {
    fn drop(&mut self) {
        crate::reseau::debrancher(&self.port);
    }
}

impl CarteReseau {
    pub fn nouvelle(port: Arc<Port>, vue: Vue) -> CarteReseau {
        CarteReseau {
            port,
            vue,
            caracteristiques: 0,
            choisie: 0,
            files: [File::default(); 2],
            statut: 0,
            isr: 0,
            lever: false,
            attente: None,
        }
    }

    fn remettre(&mut self) {
        self.caracteristiques = 0;
        self.choisie = 0;
        self.files = [File::default(); 2];
        self.statut = 0;
        self.isr = 0;
        self.lever = false;
    }

    /// Lecture d'un registre (`reg` : décalage dans la zone de ports).
    pub fn lire(&mut self, reg: u16, taille: u8) -> u32 {
        let file = self.files.get(usize::from(self.choisie)).copied();
        match reg {
            0x00 => F_MAC | F_STATUS,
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
            // Configuration : l'adresse MAC, puis l'état du lien (branché).
            0x14..=0x1B => {
                let mut c = [0u8; 8];
                c[..6].copy_from_slice(&self.port.mac);
                c[6] = 1;
                let i = usize::from(reg - 0x14);
                let mut v = 0u32;
                for k in 0..usize::from(taille).min(8 - i) {
                    v |= u32::from(c[i + k]) << (8 * k);
                }
                v
            }
            _ => 0,
        }
    }

    pub fn ecrire(&mut self, reg: u16, valeur: u32) {
        match reg {
            0x04 => self.caracteristiques = valeur & (F_MAC | F_STATUS),
            0x08 => {
                if let Some(f) = self.files.get_mut(usize::from(self.choisie)) {
                    *f = File { pfn: valeur, ..File::default() };
                }
            }
            0x0E => self.choisie = valeur as u16,
            0x10 => match valeur {
                0 => self.recevoir(),
                1 => self.emettre(),
                _ => {}
            },
            0x12 => {
                self.statut = valeur as u8;
                if self.statut == 0 {
                    self.remettre();
                }
            }
            _ => {}
        }
    }

    fn l16(&self, a: u64) -> u16 {
        let mut b = [0u8; 2];
        self.vue.lire(a, &mut b);
        u16::from_le_bytes(b)
    }

    /// La chaîne de descripteurs qui commence à `tete` : (adresse, longueur, écrivable).
    fn chaine(&self, f: &File, tete: u16) -> Vec<(u64, u32, bool)> {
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
            let adresse = u64::from_le_bytes(d[0..8].try_into().unwrap());
            let longueur = u32::from_le_bytes(d[8..12].try_into().unwrap());
            let drapeaux = u16::from_le_bytes(d[12..14].try_into().unwrap());
            v.push((adresse, longueur, drapeaux & DESC_ECRITURE != 0));
            if drapeaux & DESC_SUITE == 0 {
                break;
            }
            i = u16::from_le_bytes(d[14..16].try_into().unwrap());
        }
        v
    }

    /// La prochaine chaîne disponible de la file `n` : (tête, descripteurs).
    fn prendre(&mut self, n: usize) -> Option<(u16, Vec<(u64, u32, bool)>)> {
        let f = self.files[n];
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
    fn rendre(&mut self, n: usize, tete: u16, longueur: u32) {
        let f = self.files[n];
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
    fn signaler(&mut self, n: usize) {
        let f = self.files[n];
        if self.l16(f.avail()) & AVAIL_SANS_INTERRUPTION != 0 {
            return;
        }
        if self.isr & 1 == 0 {
            self.lever = true;
        }
        self.isr |= 1;
    }

    /// Les trames de l'invité partent sur le réseau.
    fn emettre(&mut self) {
        let mut faites = false;
        while let Some((tete, chaine)) = self.prendre(1) {
            let mut trame = Vec::new();
            for &(a, l, ecriture) in &chaine {
                if ecriture || trame.len() + l as usize > ENTETE + 1514 {
                    break;
                }
                let debut = trame.len();
                trame.resize(debut + l as usize, 0);
                self.vue.lire(a, &mut trame[debut..]);
            }
            if trame.len() > ENTETE {
                self.port.emettre(&trame[ENTETE..]);
            }
            self.rendre(1, tete, 0);
            faites = true;
        }
        if faites {
            self.signaler(1);
        }
    }

    /// Les trames reçues pour l'invité entrent dans ses tampons (tant qu'il en a).
    pub fn recevoir(&mut self) {
        let mut faites = false;
        loop {
            let Some(trame) = self.attente.take().or_else(|| self.port.prendre()) else { break };
            let Some((tete, chaine)) = self.prendre(0) else {
                self.attente = Some(trame);
                break;
            };
            // En-tête (à zéro : ni somme à compléter, ni découpage) puis la trame, dans les tampons écrivables.
            let mut donnees = alloc::vec![0u8; ENTETE];
            donnees.extend_from_slice(&trame);
            let mut ecrit = 0usize;
            for &(a, l, ecriture) in &chaine {
                if !ecriture || ecrit == donnees.len() {
                    continue;
                }
                let n = (l as usize).min(donnees.len() - ecrit);
                self.vue.ecrire(a, &donnees[ecrit..ecrit + n]);
                ecrit += n;
            }
            // Trop grande pour ses tampons : perdue, le tampon est rendu vide.
            let longueur = if ecrit == donnees.len() { ecrit as u32 } else { 0 };
            self.rendre(0, tete, longueur);
            faites = true;
        }
        if faites {
            self.signaler(0);
        }
    }

    /// Des trames attendent l'invité.
    pub fn en_attente(&self) -> bool {
        self.attente.is_some() || self.port.en_attente()
    }
}
