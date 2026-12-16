//! Contrôleurs d'interruptions : l'APIC local de chaque cœur (mode x2APIC si le processeur le connaît, sinon
//! registres en mémoire), sa minuterie, les messages entre cœurs (IPI), les IOAPIC (interruptions des
//! périphériques), et l'ancien PIC 8259, masqué.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::interruptions::{VECTEUR_ERREUR_APIC, VECTEUR_HORLOGE, VECTEUR_PARASITE};
use crate::verrou::Verrou;
use crate::{acpi, cpu, horloge, memoire};

static X2: AtomicBool = AtomicBool::new(false);
static BASE: AtomicU64 = AtomicU64::new(0);
/// Décomptes de la minuterie de l'APIC par seconde (diviseur 16).
static MINUTERIE_HZ: AtomicU64 = AtomicU64::new(0);

const ID: u32 = 0x20;
const TPR: u32 = 0x80;
const EOI: u32 = 0xB0;
const SVR: u32 = 0xF0;
const ICR: u32 = 0x300;
const ICR_HAUT: u32 = 0x310;
const LVT_MINUTERIE: u32 = 0x320;
const LVT_LINT0: u32 = 0x350;
const LVT_LINT1: u32 = 0x360;
const LVT_ERREUR: u32 = 0x370;
const COMPTE_INITIAL: u32 = 0x380;
const COMPTE_ACTUEL: u32 = 0x390;
const DIVISEUR: u32 = 0x3E0;

fn lire(r: u32) -> u32 {
    if X2.load(Ordering::Relaxed) {
        unsafe { cpu::lire_msr(0x800 + (r >> 4)) as u32 }
    } else {
        unsafe { ((BASE.load(Ordering::Relaxed) + u64::from(r)) as *const u32).read_volatile() }
    }
}

fn ecrire(r: u32, v: u32) {
    if X2.load(Ordering::Relaxed) {
        unsafe { cpu::ecrire_msr(0x800 + (r >> 4), u64::from(v)) };
    } else {
        unsafe { ((BASE.load(Ordering::Relaxed) + u64::from(r)) as *mut u32).write_volatile(v) };
    }
}

/// Fin d'interruption.
pub fn fin() {
    ecrire(EOI, 0);
}

/// Identifiant APIC du cœur qui appelle.
pub fn id() -> u32 {
    if X2.load(Ordering::Relaxed) { lire(ID) } else { lire(ID) >> 24 }
}

pub fn x2() -> bool {
    X2.load(Ordering::Relaxed)
}

/// Prépare le mode (premier cœur) : x2APIC si possible, sinon projection des registres.
pub fn preparer() {
    if cpu::x2apic() {
        X2.store(true, Ordering::Relaxed);
    } else {
        let phys = unsafe { cpu::lire_msr(cpu::MSR_APIC_BASE) } & 0x000F_FFFF_FFFF_F000;
        BASE.store(memoire::projeter_es(phys, 0x1000, memoire::Cache::Aucun), Ordering::Relaxed);
    }
}

/// Allume l'APIC local du cœur qui appelle.
pub fn allumer_coeur() {
    unsafe {
        let mut base = cpu::lire_msr(cpu::MSR_APIC_BASE) | (1 << 11);
        if X2.load(Ordering::Relaxed) {
            base |= 1 << 10;
        }
        cpu::ecrire_msr(cpu::MSR_APIC_BASE, base);
    }
    ecrire(TPR, 0);
    ecrire(LVT_LINT0, 1 << 16); // masquée
    ecrire(LVT_LINT1, 0x400); // NMI
    ecrire(LVT_ERREUR, u32::from(VECTEUR_ERREUR_APIC));
    ecrire(SVR, 0x100 | u32::from(VECTEUR_PARASITE));
}

/// Mesure la minuterie de l'APIC contre le TSC (10 ms), une fois.
pub fn etalonner_minuterie() {
    ecrire(DIVISEUR, 0x3); // ÷16
    ecrire(LVT_MINUTERIE, 1 << 16);
    ecrire(COMPTE_INITIAL, u32::MAX);
    horloge::attendre_us(10_000);
    let ecoule = u32::MAX - lire(COMPTE_ACTUEL);
    ecrire(COMPTE_INITIAL, 0);
    MINUTERIE_HZ.store(u64::from(ecoule) * 100, Ordering::Relaxed);
}

pub fn minuterie_hz() -> u64 {
    MINUTERIE_HZ.load(Ordering::Relaxed)
}

/// Minuterie périodique du cœur qui appelle, `frequence` fois par seconde.
pub fn demarrer_minuterie(frequence: u64) {
    ecrire(DIVISEUR, 0x3);
    ecrire(LVT_MINUTERIE, u32::from(VECTEUR_HORLOGE) | (1 << 17));
    ecrire(COMPTE_INITIAL, (minuterie_hz() / frequence).max(1) as u32);
}

#[allow(dead_code)]
pub fn arreter_minuterie() {
    ecrire(LVT_MINUTERIE, 1 << 16);
}

/// Envoie un message au cœur `apic` (`bas` : mode et vecteur, comme le registre ICR).
pub fn envoyer(apic: u32, bas: u32) {
    if X2.load(Ordering::Relaxed) {
        unsafe { cpu::ecrire_msr(0x830, (u64::from(apic) << 32) | u64::from(bas)) };
    } else {
        ecrire(ICR_HAUT, apic << 24);
        ecrire(ICR, bas);
        while lire(ICR) & (1 << 12) != 0 {
            core::hint::spin_loop();
        }
    }
}

/// Message à tous les autres cœurs.
pub fn envoyer_aux_autres(bas: u32) {
    if X2.load(Ordering::Relaxed) {
        unsafe { cpu::ecrire_msr(0x830, u64::from(bas | (3 << 18))) };
    } else {
        ecrire(ICR_HAUT, 0);
        ecrire(ICR, bas | (3 << 18));
    }
}

pub const IPI_INIT: u32 = 0x4500;
pub const IPI_DEMARRAGE: u32 = 0x4600;
pub const IPI_NMI: u32 = 0x4400;

// ---------------------------------------------------------------------------------------------------------------
// IOAPIC

struct IoApic {
    base: u64,
    gsi_base: u32,
    entrees: u32,
}

static IOAPICS: Verrou<[Option<IoApic>; 8]> = Verrou::new([const { None }; 8]);

fn io_lire(base: u64, r: u32) -> u32 {
    unsafe {
        (base as *mut u32).write_volatile(r);
        ((base + 0x10) as *const u32).read_volatile()
    }
}

fn io_ecrire(base: u64, r: u32, v: u32) {
    unsafe {
        (base as *mut u32).write_volatile(r);
        ((base + 0x10) as *mut u32).write_volatile(v);
    }
}

/// Masque l'ancien PIC (après l'avoir déplacé sur les vecteurs 0xE0–0xEF, pour que ses interruptions parasites
/// ne ressemblent pas à des exceptions), puis prépare les IOAPIC, toutes entrées masquées.
pub fn preparer_ioapics(a: &acpi::Acpi) -> usize {
    unsafe {
        for (port, valeur) in [(0x20, 0x11), (0xA0, 0x11), (0x21, 0xE0), (0xA1, 0xE8), (0x21, 4), (0xA1, 2), (0x21, 1), (0xA1, 1), (0x21, 0xFF), (0xA1, 0xFF)] {
            cpu::sortie8(port, valeur);
        }
    }
    let mut t = IOAPICS.prendre();
    let mut n = 0;
    for (i, io) in a.ioapics.iter().take(8).enumerate() {
        let base = memoire::projeter_es(io.adresse, 0x20, memoire::Cache::Aucun);
        let entrees = ((io_lire(base, 1) >> 16) & 0xFF) + 1;
        for e in 0..entrees {
            io_ecrire(base, 0x10 + 2 * e, 1 << 16);
        }
        t[i] = Some(IoApic { base, gsi_base: io.gsi_base, entrees });
        n += 1;
    }
    n
}

/// Dirige l'interruption globale `gsi` vers `vecteur` sur le cœur `apic`.
pub fn diriger(gsi: u32, vecteur: u8, apic: u32, niveau: bool, bas_actif: bool) -> bool {
    let t = IOAPICS.prendre();
    for io in t.iter().flatten() {
        if gsi >= io.gsi_base && gsi < io.gsi_base + io.entrees {
            let e = gsi - io.gsi_base;
            let bas = u32::from(vecteur) | if niveau { 1 << 15 } else { 0 } | if bas_actif { 1 << 13 } else { 0 };
            io_ecrire(io.base, 0x11 + 2 * e, apic << 24);
            io_ecrire(io.base, 0x10 + 2 * e, bas);
            return true;
        }
    }
    false
}

/// GSI et polarité d'une interruption ISA (redirections de la MADT, sinon front montant sur le même numéro).
pub fn isa(a: &acpi::Acpi, irq: u8) -> (u32, bool, bool) {
    match a.redirections.iter().find(|r| r.irq == irq) {
        Some(r) => {
            let polarite = r.drapeaux & 3;
            let declenchement = (r.drapeaux >> 2) & 3;
            (r.gsi, declenchement == 3, polarite == 3)
        }
        None => (u32::from(irq), false, false),
    }
}
