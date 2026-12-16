//! Clés et disques USB (classe « mass storage », transport Bulk-Only, commandes SCSI), sur `xhci`.
//!
//! Chaque commande : bloc CBW de 31 octets (point sortant), données éventuelles, bloc d'état CSW de 13 octets
//! (point entrant). Un point bloqué est relancé dans le contrôleur puis débloqué chez l'appareil ; une erreur
//! de transport déclenche la remise à zéro « Bulk-Only » de l'interface. Une lecture ou une écriture ratée est
//! retentée une fois après REQUEST SENSE (l'appareil peut signaler un changement de support).

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::disques::{self, Peripherique};
use crate::taches::{self, Exclusif};
use crate::verrou::Verrou;
use crate::xhci::{self, Appareil, CC_BLOQUE, CC_COURT, CC_SUCCES, Requete, Xhci};
use crate::{memoire, stockage};

const TAMPON_PAGES: u64 = 16;

struct Cle {
    x: Arc<Xhci>,
    a: Arc<Appareil>,
    entree: u8,
    sortie: u8,
    interface: u8,
    /// CBW à +0, CSW à +512, réponses courtes à +1024.
    petit: (u64, u64),
    tampon: (u64, u64),
    tag: AtomicU32,
    verrou: Exclusif<()>,
    taille_secteur: u32,
}

/// Disques des clés branchées : (contrôleur, emplacement, numéro du disque).
static CLES: Verrou<Vec<(usize, u8, u32)>> = Verrou::new(Vec::new());

enum Sens<'a> {
    Aucun,
    Entrant(u32),
    Sortant(&'a [u8]),
}

impl Cle {
    fn adresse(dci: u8) -> u16 {
        u16::from(dci / 2) | if dci % 2 == 1 { 0x80 } else { 0 }
    }

    /// CLEAR_FEATURE(ENDPOINT_HALT) chez l'appareil.
    fn debloquer(&self, dci: u8) {
        let r = Requete { type_requete: 0x02, requete: 1, valeur: 0, index: Self::adresse(dci), longueur: 0 };
        self.x.controle(&self.a, r, &[]);
    }

    fn remise_a_zero(&self) {
        let r = Requete { type_requete: 0x21, requete: 0xFF, valeur: 0, index: u16::from(self.interface), longueur: 0 };
        self.x.controle(&self.a, r, &[]);
        self.debloquer(self.entree);
        self.debloquer(self.sortie);
    }

    /// Une commande SCSI ; rend vrai si l'appareil la dit réussie. Les données reçues sont dans `tampon`.
    fn scsi(&self, commande: &[u8], sens: Sens) -> bool {
        let tag = self.tag.fetch_add(1, Ordering::Relaxed);
        let (longueur, drapeaux) = match sens {
            Sens::Aucun => (0, 0),
            Sens::Entrant(n) => (n, 0x80),
            Sens::Sortant(d) => (d.len() as u32, 0),
        };
        unsafe {
            let c = self.petit.1 as *mut u8;
            core::ptr::write_bytes(c, 0, 31);
            core::ptr::copy_nonoverlapping(0x4342_5355u32.to_le_bytes().as_ptr(), c, 4);
            core::ptr::copy_nonoverlapping(tag.to_le_bytes().as_ptr(), c.add(4), 4);
            core::ptr::copy_nonoverlapping(longueur.to_le_bytes().as_ptr(), c.add(8), 4);
            *c.add(12) = drapeaux;
            *c.add(14) = commande.len() as u8;
            core::ptr::copy_nonoverlapping(commande.as_ptr(), c.add(15), commande.len().min(16));
        }
        if let Sens::Sortant(d) = sens {
            unsafe { core::ptr::copy_nonoverlapping(d.as_ptr(), self.tampon.1 as *mut u8, d.len()) };
        }
        let f = self.x.bulk(&self.a, self.sortie, self.petit.0, 31, 5000);
        if f.is_none_or(|f| f.code != CC_SUCCES) {
            self.remise_a_zero();
            return false;
        }
        if longueur > 0 {
            let dci = if drapeaux != 0 { self.entree } else { self.sortie };
            match self.x.bulk(&self.a, dci, self.tampon.0, longueur, 10_000) {
                Some(f) if f.code == CC_SUCCES || f.code == CC_COURT => {}
                Some(f) if f.code == CC_BLOQUE => self.debloquer(dci),
                _ => {
                    self.remise_a_zero();
                    return false;
                }
            }
        }
        // État (une nouvelle lecture si le point entrant était bloqué).
        for essai in 0..2 {
            match self.x.bulk(&self.a, self.entree, self.petit.0 + 512, 13, 5000) {
                Some(f) if f.code == CC_SUCCES || f.code == CC_COURT => {
                    let w = unsafe { core::slice::from_raw_parts((self.petit.1 + 512) as *const u8, 13) };
                    let sig = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
                    let t = u32::from_le_bytes([w[4], w[5], w[6], w[7]]);
                    if sig != 0x5342_5355 || t != tag || w[12] == 2 {
                        self.remise_a_zero();
                        return false;
                    }
                    return w[12] == 0;
                }
                Some(f) if f.code == CC_BLOQUE && essai == 0 => self.debloquer(self.entree),
                _ => {
                    self.remise_a_zero();
                    return false;
                }
            }
        }
        false
    }

    fn sens(&self) {
        self.scsi(&[0x03, 0, 0, 0, 18, 0], Sens::Entrant(18));
    }

    fn lire_ecrire(&self, lba: u64, n: u32, donnees: Option<&[u8]>) -> bool {
        let cmd: Vec<u8> = if lba + u64::from(n) > 0xFFFF_FFFF {
            let mut c = alloc::vec![if donnees.is_some() { 0x8A } else { 0x88 }, 0];
            c.extend_from_slice(&lba.to_be_bytes());
            c.extend_from_slice(&n.to_be_bytes());
            c.extend_from_slice(&[0, 0]);
            c
        } else {
            let mut c = alloc::vec![if donnees.is_some() { 0x2A } else { 0x28 }, 0];
            c.extend_from_slice(&(lba as u32).to_be_bytes());
            c.push(0);
            c.extend_from_slice(&(n as u16).to_be_bytes());
            c.push(0);
            c
        };
        let octets = n * self.taille_secteur;
        for _ in 0..2 {
            let sens = match donnees {
                Some(d) => Sens::Sortant(&d[..octets as usize]),
                None => Sens::Entrant(octets),
            };
            if self.scsi(&cmd, sens) {
                return true;
            }
            self.sens();
        }
        false
    }
}

struct DisqueUsb(Arc<Cle>);

impl Peripherique for DisqueUsb {
    fn lire(&self, lba: u64, n: u32, tampon: &mut [u8]) -> bool {
        let c = &self.0;
        let _g = c.verrou.prendre();
        if !c.lire_ecrire(lba, n, None) {
            return false;
        }
        let octets = (n * c.taille_secteur) as usize;
        unsafe { core::ptr::copy_nonoverlapping(c.tampon.1 as *const u8, tampon.as_mut_ptr(), octets) };
        true
    }

    fn ecrire(&self, lba: u64, n: u32, donnees: &[u8]) -> bool {
        let c = &self.0;
        let _g = c.verrou.prendre();
        c.lire_ecrire(lba, n, Some(donnees))
    }

    fn vider(&self) -> bool {
        let c = &self.0;
        let _g = c.verrou.prendre();
        // SYNCHRONIZE CACHE ; une clé qui ne la connaît pas écrit sans cache.
        c.scsi(&[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], Sens::Aucun) || {
            c.sens();
            true
        }
    }

    fn max_secteurs(&self) -> u32 {
        (TAMPON_PAGES as u32 * 4096) / self.0.taille_secteur
    }
}

/// Une interface de stockage vient d'être configurée : interrogée, puis ajoutée aux disques.
pub fn attacher(x: &Xhci, a: Arc<Appareil>, entree: u8, sortie: u8, interface: u8) {
    let (Some(petit), Some(tampon)) = (memoire::dma(1), memoire::dma(TAMPON_PAGES)) else { return };
    let mut cle = Cle {
        x: xhci::controleur(x.numero),
        a: a.clone(),
        entree,
        sortie,
        interface,
        petit,
        tampon,
        tag: AtomicU32::new(1),
        verrou: Exclusif::new(()),
        taille_secteur: 512,
    };
    // INQUIRY : un disque (pas un lecteur de CD).
    if !cle.scsi(&[0x12, 0, 0, 0, 36, 0], Sens::Entrant(36)) {
        crate::journal!("USB : stockage muet (INQUIRY)\n");
        return;
    }
    let r = unsafe { core::slice::from_raw_parts(tampon.1 as *const u8, 36) };
    if r[0] & 0x1F != 0 && r[0] & 0x1F != 0x0E {
        crate::journal!("USB : stockage d'un autre genre ({:#x}), laissé de côté\n", r[0] & 0x1F);
        return;
    }
    let texte = |b: &[u8]| String::from(String::from_utf8_lossy(b).trim());
    let modele = format!("{} {}", texte(&r[8..16]), texte(&r[16..32]));
    // TEST UNIT READY jusqu'à ce que le support soit prêt.
    for _ in 0..20 {
        if cle.scsi(&[0, 0, 0, 0, 0, 0], Sens::Aucun) {
            break;
        }
        cle.sens();
        taches::dormir_ms(100);
    }
    // READ CAPACITY (10), puis (16) pour les grands disques.
    if !cle.scsi(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], Sens::Entrant(8)) {
        cle.sens();
        if !cle.scsi(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], Sens::Entrant(8)) {
            crate::journal!("USB : stockage sans support\n");
            return;
        }
    }
    let r = unsafe { core::slice::from_raw_parts(tampon.1 as *const u8, 32) };
    let mut dernier = u64::from(u32::from_be_bytes([r[0], r[1], r[2], r[3]]));
    let mut taille = u32::from_be_bytes([r[4], r[5], r[6], r[7]]);
    if dernier == 0xFFFF_FFFF {
        let c16 = [0x9E, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0];
        if cle.scsi(&c16, Sens::Entrant(32)) {
            let r = unsafe { core::slice::from_raw_parts(tampon.1 as *const u8, 32) };
            dernier = u64::from_be_bytes(r[0..8].try_into().unwrap());
            taille = u32::from_be_bytes([r[8], r[9], r[10], r[11]]);
        }
    }
    if !(taille == 512 || taille == 1024 || taille == 2048 || taille == 4096) {
        crate::journal!("USB : secteurs de {} octets non gérés\n", taille);
        return;
    }
    cle.taille_secteur = taille;
    let lieu = match a.parent {
        Some((h, p)) => format!("USB, concentrateur {} port {}", h, p),
        None => format!("USB, port {}", a.port_racine),
    };
    let d = disques::ajouter(lieu, modele, taille, dernier + 1, Box::new(DisqueUsb(Arc::new(cle))));
    CLES.prendre().push((x.numero, a.emplacement, d.numero));
    crate::journal!(
        "Disque {} : {}, {}, {}\n",
        d.numero,
        d.genre,
        d.modele,
        disques::taille_lisible(d.octets())
    );
    stockage::brancher(&d);
}

/// L'appareil `emplacement` du contrôleur `controleur` est parti : ses disques sont retirés.
pub fn detacher(controleur: usize, emplacement: u8) {
    let partis: Vec<u32> = {
        let mut t = CLES.prendre();
        let p = t.iter().filter(|c| c.0 == controleur && c.1 == emplacement).map(|c| c.2).collect();
        t.retain(|c| !(c.0 == controleur && c.1 == emplacement));
        p
    };
    for n in partis {
        stockage::retirer(n);
        disques::retirer(n);
        crate::journal!("Disque {} retiré\n", n);
    }
}
