//! Appareils virtio sur PCI (transport « moderne », virtio 1.x) : capacités PCI, négociation, files partagées
//! (« split virtqueues ») lues sans interruption.

extern crate alloc;

use core::sync::atomic::{Ordering, fence};

use crate::memoire;
use crate::pci::Fonction;

pub const FABRICANT: u16 = 0x1AF4;

/// États de l'appareil.
const RECONNU: u8 = 1;
const PILOTE: u8 = 2;
const PRET: u8 = 4;
const OPTIONS_OK: u8 = 8;

/// Les zones de registres d'un appareil (adresses virtuelles).
pub struct Appareil {
    commun: u64,
    notif: u64,
    notif_mult: u32,
    pub config: u64,
}

fn adresse(f: &Fonction, cap: u16) -> Option<u64> {
    let bar = u16::from(f.lire8(cap + 4));
    let decalage = u64::from(f.lire32(cap + 8));
    Some(f.projeter(bar)? + decalage)
}

impl Appareil {
    /// Trouve les zones de registres, remet l'appareil à zéro et négocie (virtio 1.0, rien de plus).
    pub fn ouvrir(f: &Fonction) -> Result<Appareil, &'static str> {
        Appareil::ouvrir_avec(f, 0)
    }

    /// Comme [`Appareil::ouvrir`], en prenant aussi les options `options` (32 premiers bits) que l'appareil a.
    pub fn ouvrir_avec(f: &Fonction, options: u32) -> Result<Appareil, &'static str> {
        f.activer();
        let (mut commun, mut notif, mut config) = (None, None, None);
        let mut notif_mult = 0;
        if f.lire16(6) & 0x10 == 0 {
            return Err("pas de capacités PCI");
        }
        let mut p = u16::from(f.lire8(0x34) & 0xFC);
        for _ in 0..48 {
            if p < 0x40 {
                break;
            }
            if f.lire8(p) == 0x09 {
                match f.lire8(p + 3) {
                    1 if commun.is_none() => commun = adresse(f, p),
                    2 if notif.is_none() => {
                        notif = adresse(f, p);
                        notif_mult = f.lire32(p + 16);
                    }
                    4 if config.is_none() => config = adresse(f, p),
                    _ => {}
                }
            }
            p = u16::from(f.lire8(p + 1) & 0xFC);
        }
        let (Some(commun), Some(notif), Some(config)) = (commun, notif, config) else {
            return Err("capacités virtio absentes (ancien transport ?)");
        };
        let a = Appareil { commun, notif, notif_mult, config };
        a.e8(0x14, 0);
        for _ in 0..1000 {
            if a.l8(0x14) == 0 {
                break;
            }
            crate::horloge::attendre_us(100);
        }
        a.e8(0x14, RECONNU);
        a.e8(0x14, RECONNU | PILOTE);
        // VIRTIO_F_VERSION_1 (bit 32), et les options demandées que l'appareil a.
        a.e32(0x00, 1);
        if a.l32(0x04) & 1 == 0 {
            return Err("appareil sans virtio 1.0");
        }
        a.e32(0x00, 0);
        let offertes = a.l32(0x04);
        a.e32(0x08, 0);
        a.e32(0x0C, offertes & options);
        a.e32(0x08, 1);
        a.e32(0x0C, 1);
        a.e8(0x14, RECONNU | PILOTE | OPTIONS_OK);
        if a.l8(0x14) & OPTIONS_OK == 0 {
            return Err("options refusées");
        }
        Ok(a)
    }

    /// Prépare la file `n` (au plus `taille` descripteurs).
    pub fn file(&self, n: u16, taille: u16) -> Result<File, &'static str> {
        self.e16(0x16, n);
        let max = self.l16(0x18);
        if max == 0 {
            return Err("file absente");
        }
        let taille = taille.min(max).min(64);
        // Une page : descripteurs (16 octets), puis l'anneau du pilote (à 1024), puis celui de l'appareil (à 2048).
        let (phys, virt) = memoire::dma(1).ok_or("pas de mémoire")?;
        unsafe { core::ptr::write_bytes(virt as *mut u8, 0, 4096) };
        self.e16(0x18, taille);
        self.e64(0x20, phys);
        self.e64(0x28, phys + 1024);
        self.e64(0x30, phys + 2048);
        let notif = self.notif + u64::from(self.l16(0x1E)) * u64::from(self.notif_mult);
        self.e16(0x1C, 1);
        Ok(File { n, taille, desc: virt, pilote: virt + 1024, appareil: virt + 2048, notif, vu: 0, pose: 0 })
    }

    /// L'appareil peut travailler.
    pub fn demarrer(&self) {
        self.e8(0x14, RECONNU | PILOTE | OPTIONS_OK | PRET);
    }

    fn l8(&self, r: u64) -> u8 {
        unsafe { ((self.commun + r) as *const u8).read_volatile() }
    }
    fn l16(&self, r: u64) -> u16 {
        unsafe { ((self.commun + r) as *const u16).read_volatile() }
    }
    fn l32(&self, r: u64) -> u32 {
        unsafe { ((self.commun + r) as *const u32).read_volatile() }
    }
    fn e8(&self, r: u64, v: u8) {
        unsafe { ((self.commun + r) as *mut u8).write_volatile(v) }
    }
    fn e16(&self, r: u64, v: u16) {
        unsafe { ((self.commun + r) as *mut u16).write_volatile(v) }
    }
    fn e32(&self, r: u64, v: u32) {
        unsafe { ((self.commun + r) as *mut u32).write_volatile(v) }
    }
    fn e64(&self, r: u64, v: u64) {
        self.e32(r, v as u32);
        self.e32(r + 4, (v >> 32) as u32);
    }

    /// Un octet de la configuration propre à l'appareil.
    pub fn config8(&self, r: u64) -> u8 {
        unsafe { ((self.config + r) as *const u8).read_volatile() }
    }

    /// Un mot de 32 bits de la configuration propre à l'appareil.
    pub fn config32(&self, r: u64) -> u32 {
        unsafe { ((self.config + r) as *const u32).read_volatile() }
    }
}

/// Une file partagée : le pilote y pose des chaînes de tampons, l'appareil les rend.
pub struct File {
    n: u16,
    pub taille: u16,
    desc: u64,
    pilote: u64,
    appareil: u64,
    notif: u64,
    /// Entrées rendues déjà vues, et chaînes posées (compteurs libres de 16 bits).
    vu: u16,
    pose: u16,
}

impl File {
    /// Remplit le descripteur `i` : tampon physique, longueur, écrit par l'appareil ou non, suivant.
    pub fn descripteur(&mut self, i: u16, adresse: u64, longueur: u32, ecrit: bool, suivant: Option<u16>) {
        let d = (self.desc + 16 * u64::from(i % self.taille)) as *mut u8;
        let drapeaux = u16::from(suivant.is_some()) | if ecrit { 2 } else { 0 };
        unsafe {
            (d as *mut u64).write_volatile(adresse);
            (d.add(8) as *mut u32).write_volatile(longueur);
            (d.add(12) as *mut u16).write_volatile(drapeaux);
            (d.add(14) as *mut u16).write_volatile(suivant.unwrap_or(0));
        }
    }

    /// Pose la chaîne qui commence au descripteur `tete` et prévient l'appareil.
    pub fn poser(&mut self, tete: u16) {
        let anneau = (self.pilote + 4 + 2 * u64::from(self.pose % self.taille)) as *mut u16;
        unsafe { anneau.write_volatile(tete) };
        fence(Ordering::SeqCst);
        self.pose = self.pose.wrapping_add(1);
        unsafe { ((self.pilote + 2) as *mut u16).write_volatile(self.pose) };
        fence(Ordering::SeqCst);
        unsafe { (self.notif as *mut u16).write_volatile(self.n) };
    }

    /// Une chaîne rendue par l'appareil : (descripteur de tête, octets écrits).
    pub fn rendue(&mut self) -> Option<(u16, u32)> {
        fence(Ordering::SeqCst);
        let fait = unsafe { ((self.appareil + 2) as *const u16).read_volatile() };
        if fait == self.vu {
            return None;
        }
        let e = (self.appareil + 4 + 8 * u64::from(self.vu % self.taille)) as *const u32;
        let r = unsafe { (e.read_volatile() as u16, e.add(1).read_volatile()) };
        self.vu = self.vu.wrapping_add(1);
        Some(r)
    }

    /// Chaînes posées que l'appareil n'a pas encore rendues.
    pub fn en_vol(&self) -> u16 {
        self.pose.wrapping_sub(self.vu)
    }
}
