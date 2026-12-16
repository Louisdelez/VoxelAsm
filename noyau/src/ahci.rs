//! Disques SATA par un contrôleur AHCI, avec interruptions (MSI) : une commande à la fois par disque
//! (emplacement 0), la tâche qui la donne attend sa fin sans tourner.
//!
//! Le contrôleur n'est pas réinitialisé (le firmware a déjà établi les liaisons) : chaque port avec un disque
//! est arrêté, reçoit ses propres structures, puis est relancé. Lecteurs ATAPI et multiplicateurs de ports :
//! laissés de côté pour l'instant.

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::disques::{self, Peripherique};
use crate::pci::Fonction;
use crate::taches::{Exclusif, Signal};
use crate::verrou::Verrou;
use crate::{horloge, memoire};

const CAP: u64 = 0x00;
const GHC: u64 = 0x04;
const IS: u64 = 0x08;
const PI: u64 = 0x0C;
const CAP2: u64 = 0x24;
const BOHC: u64 = 0x28;

// Registres d'un port (à 0x100 + 0x80 × n).
const P_CLB: u64 = 0x00;
const P_FB: u64 = 0x08;
const P_IS: u64 = 0x10;
const P_IE: u64 = 0x14;
const P_CMD: u64 = 0x18;
const P_TFD: u64 = 0x20;
const P_SIG: u64 = 0x24;
const P_SSTS: u64 = 0x28;
const P_SERR: u64 = 0x30;
const P_CI: u64 = 0x38;

const TAMPON_PAGES: u64 = 16; // 64 Kio par commande

fn lire(base: u64, r: u64) -> u32 {
    unsafe { ((base + r) as *const u32).read_volatile() }
}
fn ecrire(base: u64, r: u64, v: u32) {
    unsafe { ((base + r) as *mut u32).write_volatile(v) }
}

/// Attend que `(registre & masque) == valeur`, au plus `ms`.
fn attendre(base: u64, r: u64, masque: u32, valeur: u32, ms: u64) -> bool {
    let debut = horloge::ms();
    loop {
        if lire(base, r) & masque == valeur {
            return true;
        }
        if horloge::ms() - debut > ms {
            return false;
        }
        core::hint::spin_loop();
    }
}

struct Controleur {
    abar: u64,
    signal: Signal,
    /// Pas d'interruption : les fins de commandes sont guettées en lisant les registres.
    sonder: core::sync::atomic::AtomicBool,
}

/// Contrôleurs connus (pour l'interruption) ; jamais retirés.
static CONTROLEURS: Verrou<Vec<&'static Controleur>> = Verrou::new(Vec::new());

fn interruption(i: usize) {
    let Some(&c) = CONTROLEURS.prendre().get(i) else { return };
    let global = lire(c.abar, IS);
    for p in 0..32 {
        if global & (1 << p) != 0 {
            let port = c.abar + 0x100 + 0x80 * p;
            ecrire(port, P_IS, lire(port, P_IS));
        }
    }
    ecrire(c.abar, IS, global);
    c.signal.signaler();
}

struct Port {
    registres: u64,
    /// Liste de commandes (1 Kio), FIS reçus (256 octets, à +0x400), table de commande (à +0x500) dans une page.
    structures: (u64, u64),
    tampon: (u64, u64),
}

struct DisqueSata {
    controleur: &'static Controleur,
    port: Exclusif<Port>,
    taille_secteur: u32,
}

impl DisqueSata {
    /// Une commande ATA en DMA (ou sans données si `octets` = 0) ; `ecriture` : données vers le disque.
    fn commande(&self, p: &Port, commande: u8, lba: u64, n: u16, octets: u32, ecriture: bool) -> bool {
        let r = p.registres;
        let (s_phys, s_virt) = p.structures;
        unsafe {
            let entete = s_virt as *mut u32;
            entete.write_volatile(5 | if ecriture { 1 << 6 } else { 0 } | if octets > 0 { 1 << 16 } else { 0 });
            entete.add(1).write_volatile(0);
            entete.add(2).write_volatile((s_phys + 0x500) as u32);
            entete.add(3).write_volatile(((s_phys + 0x500) >> 32) as u32);
            let table = (s_virt + 0x500) as *mut u8;
            core::ptr::write_bytes(table, 0, 0x80 + 16);
            let fis = [
                0x27,
                0x80,
                commande,
                0,
                lba as u8,
                (lba >> 8) as u8,
                (lba >> 16) as u8,
                0x40,
                (lba >> 24) as u8,
                (lba >> 32) as u8,
                (lba >> 40) as u8,
                0,
                n as u8,
                (n >> 8) as u8,
                0,
                0,
            ];
            core::ptr::copy_nonoverlapping(fis.as_ptr(), table, fis.len());
            let prdt = table.add(0x80) as *mut u32;
            prdt.write_volatile(p.tampon.0 as u32);
            prdt.add(1).write_volatile((p.tampon.0 >> 32) as u32);
            prdt.add(3).write_volatile(octets.saturating_sub(1) | (1 << 31));
        }
        if !attendre(r, P_TFD, 0x88, 0, 1000) {
            return false;
        }
        ecrire(r, P_IS, 0xFFFF_FFFF);
        ecrire(r, P_CI, 1);
        let sonder = self.controleur.sonder.load(core::sync::atomic::Ordering::Relaxed);
        let fini = self.controleur.signal.attendre_ou_sonder(sonder, 10_000, || lire(r, P_CI) & 1 == 0 || lire(r, P_IS) & (1 << 30) != 0);
        let erreur = lire(r, P_IS) & (1 << 30) != 0 || lire(r, P_TFD) & 1 != 0;
        if !fini || erreur {
            crate::journal!("AHCI : erreur (commande {:#x}, TFD {:#x}, IS {:#x})\n", commande, lire(r, P_TFD), lire(r, P_IS));
            relancer(r);
            return false;
        }
        true
    }
}

impl Peripherique for DisqueSata {
    fn lire(&self, lba: u64, n: u32, tampon: &mut [u8]) -> bool {
        let p = self.port.prendre();
        let octets = n * self.taille_secteur;
        if !self.commande(&p, 0x25, lba, n as u16, octets, false) {
            return false;
        }
        unsafe { core::ptr::copy_nonoverlapping(p.tampon.1 as *const u8, tampon.as_mut_ptr(), octets as usize) };
        true
    }

    fn ecrire(&self, lba: u64, n: u32, donnees: &[u8]) -> bool {
        let p = self.port.prendre();
        let octets = n * self.taille_secteur;
        unsafe { core::ptr::copy_nonoverlapping(donnees.as_ptr(), p.tampon.1 as *mut u8, octets as usize) };
        self.commande(&p, 0x35, lba, n as u16, octets, true)
    }

    fn vider(&self) -> bool {
        let p = self.port.prendre();
        self.commande(&p, 0xEA, 0, 0, 0, false)
    }

    fn max_secteurs(&self) -> u32 {
        (TAMPON_PAGES as u32 * 4096) / self.taille_secteur
    }
}

fn arreter(r: u64) -> bool {
    ecrire(r, P_CMD, lire(r, P_CMD) & !1);
    let a = attendre(r, P_CMD, 1 << 15, 0, 500);
    ecrire(r, P_CMD, lire(r, P_CMD) & !0x10);
    a && attendre(r, P_CMD, 1 << 14, 0, 500)
}

fn demarrer(r: u64) -> bool {
    ecrire(r, P_SERR, 0xFFFF_FFFF);
    ecrire(r, P_IS, 0xFFFF_FFFF);
    ecrire(r, P_CMD, lire(r, P_CMD) | 0x10);
    if !attendre(r, P_TFD, 0x88, 0, 2000) {
        return false;
    }
    ecrire(r, P_CMD, lire(r, P_CMD) | 1);
    true
}

fn relancer(r: u64) {
    arreter(r);
    demarrer(r);
}

/// Reprend un contrôleur AHCI ; rend le nombre de disques ajoutés.
pub fn init(f: &Fonction) -> usize {
    f.activer();
    let Some(abar) = f.projeter(5) else { return 0 };
    // Le firmware rend la main (BIOS/OS handoff) s'il la garde.
    if lire(abar, CAP2) & 1 != 0 {
        ecrire(abar, BOHC, lire(abar, BOHC) | 2);
        attendre(abar, BOHC, 1, 0, 2000);
        horloge::attendre_us(25_000);
    }
    ecrire(abar, GHC, lire(abar, GHC) | (1 << 31));
    let c: &'static Controleur =
        Box::leak(Box::new(Controleur { abar, signal: Signal::new(), sonder: core::sync::atomic::AtomicBool::new(true) }));
    let index = {
        let mut t = CONTROLEURS.prendre();
        t.push(c);
        t.len() - 1
    };
    let msi = f.interruption(interruption, index).is_some();
    c.sonder.store(!msi, core::sync::atomic::Ordering::Relaxed);
    let adresses_64 = lire(abar, CAP) & (1 << 31) != 0;
    let ports = lire(abar, PI);
    ecrire(abar, IS, 0xFFFF_FFFF);
    if msi {
        ecrire(abar, GHC, lire(abar, GHC) | 2);
    }
    let mut n = 0;
    for p in 0..32u64 {
        if ports & (1 << p) == 0 {
            continue;
        }
        let r = abar + 0x100 + 0x80 * p;
        if lire(r, P_SSTS) & 0xF != 3 || lire(r, P_SIG) != 0x0000_0101 {
            continue;
        }
        if port(c, r, p as u32, msi, adresses_64) {
            n += 1;
        }
    }
    n
}

fn port(c: &'static Controleur, r: u64, numero: u32, msi: bool, _adresses_64: bool) -> bool {
    if !arreter(r) {
        crate::journal!("AHCI : port {} ne s'arrête pas\n", numero);
        return false;
    }
    let (Some(structures), Some(tampon)) = (memoire::dma(1), memoire::dma(TAMPON_PAGES)) else { return false };
    ecrire(r, P_CLB, structures.0 as u32);
    ecrire(r, P_CLB + 4, (structures.0 >> 32) as u32);
    ecrire(r, P_FB, (structures.0 + 0x400) as u32);
    ecrire(r, P_FB + 4, ((structures.0 + 0x400) >> 32) as u32);
    ecrire(r, P_IE, if msi { 1 | (1 << 30) | (1 << 29) | (1 << 27) } else { 0 });
    if !demarrer(r) {
        crate::journal!("AHCI : port {} ne démarre pas\n", numero);
        return false;
    }
    let disque = DisqueSata { controleur: c, port: Exclusif::new(Port { registres: r, structures, tampon }), taille_secteur: 512 };
    // IDENTIFY DEVICE : 512 octets.
    let p = disque.port.prendre();
    if !disque.commande(&p, 0xEC, 0, 0, 512, false) {
        return false;
    }
    let id = unsafe { core::slice::from_raw_parts(tampon.1 as *const u16, 256) };
    let secteurs = if id[83] & (1 << 10) != 0 {
        u64::from(id[100]) | (u64::from(id[101]) << 16) | (u64::from(id[102]) << 32) | (u64::from(id[103]) << 48)
    } else {
        u64::from(id[60]) | (u64::from(id[61]) << 16)
    };
    let mut taille = 512;
    if id[106] & 0xC000 == 0x4000 && id[106] & (1 << 12) != 0 {
        taille = (u32::from(id[117]) | (u32::from(id[118]) << 16)) * 2;
    }
    let mut modele = String::new();
    for &mot in &id[27..47] {
        for o in [(mot >> 8) as u8, mot as u8] {
            if (0x20..0x7F).contains(&o) {
                modele.push(o as char);
            }
        }
    }
    let modele = String::from(modele.trim());
    drop(p);
    if secteurs == 0 || !(taille == 512 || taille == 4096) {
        return false;
    }
    let disque = DisqueSata { taille_secteur: taille, ..disque };
    disques::ajouter(format!("SATA, port {}", numero), modele, taille, secteurs, Box::new(disque));
    true
}
