//! Clavier et souris PS/2 (contrôleur i8042), avec interruptions (IRQ 1 et 12 par les IOAPIC).
//!
//! Le contrôleur traduit les codes du clavier en jeu 1 ; ils sont convertis ici en usages USB (positions des
//! touches) et passés à `entrees`. Souris : paquets de 3 octets, ou 4 avec la molette (mode « IntelliMouse »).
//! Sur bien des PC récents, ce contrôleur est imité par le firmware à partir de l'USB ; il disparaît quand le
//! pilote USB reprend le contrôleur (les touches arrivent alors par l'USB).

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::verrou::Verrou;
use crate::{acpi, apic, coeurs, cpu, entrees, horloge, interruptions};

const DONNEES: u16 = 0x60;
const ETAT: u16 = 0x64;

static PRESENT: AtomicBool = AtomicBool::new(false);
static SOURIS: AtomicBool = AtomicBool::new(false);
static MOLETTE: AtomicBool = AtomicBool::new(false);

struct Etat {
    prefixe: u8,
    a_sauter: u8,
    paquet: [u8; 4],
    n: usize,
}

static ETAT_LECTURE: Verrou<Etat> = Verrou::new(Etat { prefixe: 0, a_sauter: 0, paquet: [0; 4], n: 0 });
static BOUTONS: AtomicU8 = AtomicU8::new(0);

fn ecrire(port: u16, v: u8) -> bool {
    let debut = horloge::ms();
    while unsafe { cpu::entree8(ETAT) } & 2 != 0 {
        if horloge::ms() - debut > 50 {
            return false;
        }
    }
    unsafe { cpu::sortie8(port, v) };
    true
}

fn lire() -> Option<u8> {
    let debut = horloge::ms();
    while unsafe { cpu::entree8(ETAT) } & 1 == 0 {
        if horloge::ms() - debut > 50 {
            return None;
        }
    }
    Some(unsafe { cpu::entree8(DONNEES) })
}

fn vider() {
    for _ in 0..64 {
        if unsafe { cpu::entree8(ETAT) } & 1 == 0 {
            break;
        }
        unsafe { cpu::entree8(DONNEES) };
    }
}

/// Envoie un octet à la souris, rend sa réponse (0xFA : reçu).
fn souris_ecrire(v: u8) -> Option<u8> {
    ecrire(ETAT, 0xD4);
    ecrire(DONNEES, v);
    lire()
}

/// Prépare le contrôleur ; rend une phrase pour le journal. À appeler interruptions permises (attentes).
pub fn init(a: Option<&acpi::Acpi>) -> &'static str {
    if unsafe { cpu::entree8(ETAT) } == 0xFF {
        return "absent";
    }
    // Ports coupés le temps du réglage.
    ecrire(ETAT, 0xAD);
    ecrire(ETAT, 0xA7);
    vider();
    ecrire(ETAT, 0x20);
    let Some(config) = lire() else { return "ne répond pas" };
    ecrire(ETAT, 0x60);
    ecrire(DONNEES, (config & 0x8C) | 0x40); // sans interruptions, traduction en jeu 1
    ecrire(ETAT, 0xAE);
    ecrire(ETAT, 0xA8);
    ecrire(DONNEES, 0xF4); // le clavier envoie ses touches
    lire();
    vider();
    let mut souris = souris_ecrire(0xF6) == Some(0xFA) && souris_ecrire(0xF4) == Some(0xFA);
    if souris {
        // Molette : fréquences 200, 100, 80, puis identité 3.
        for f in [200, 100, 80] {
            souris_ecrire(0xF3);
            souris_ecrire(f);
        }
        if souris_ecrire(0xF2) == Some(0xFA) && lire() == Some(3) {
            MOLETTE.store(true, Ordering::Relaxed);
        }
        souris = souris_ecrire(0xF4) == Some(0xFA);
    }
    vider();
    SOURIS.store(souris, Ordering::Relaxed);
    PRESENT.store(true, Ordering::Relaxed);

    // Interruptions : IRQ 1 (clavier) et 12 (souris).
    let apic_cible = coeurs::coeur(0).map_or(0, |c| c.apic);
    let mut dirigees = 0;
    for irq in [1u8, 12] {
        let (gsi, niveau, bas) = a.map_or((u32::from(irq), false, false), |a| apic::isa(a, irq));
        if let Some(v) = interruptions::allouer(interruption, 0) {
            if apic::diriger(gsi, v, apic_cible, niveau, bas) {
                dirigees += 1;
            }
        }
    }
    ecrire(ETAT, 0x20);
    let config = lire().unwrap_or(0x40);
    ecrire(ETAT, 0x60);
    ecrire(DONNEES, (config & !0x30) | 0x40 | if dirigees == 2 { 3 } else { 0 });
    match (souris, MOLETTE.load(Ordering::Relaxed)) {
        (true, true) => "clavier et souris (avec molette)",
        (true, false) => "clavier et souris",
        _ => "clavier",
    }
}

fn interruption(_: usize) {
    let mut e = ETAT_LECTURE.prendre();
    for _ in 0..16 {
        let etat = unsafe { cpu::entree8(ETAT) };
        if etat & 1 == 0 {
            break;
        }
        let octet = unsafe { cpu::entree8(DONNEES) };
        if etat & 0x20 != 0 {
            souris_octet(&mut e, octet);
        } else {
            clavier_octet(&mut e, octet);
        }
    }
}

fn clavier_octet(e: &mut Etat, octet: u8) {
    if e.a_sauter > 0 {
        e.a_sauter -= 1;
        return;
    }
    match octet {
        0xE0 => {
            e.prefixe = 0xE0;
            return;
        }
        0xE1 => {
            e.a_sauter = 5; // Pause : suite fixe de 6 octets
            return;
        }
        0xFA | 0xFE | 0xEE | 0x00 | 0xFF => return,
        _ => {}
    }
    let code = octet & 0x7F;
    let usage = if e.prefixe == 0xE0 { etendu(code) } else { JEU1.get(code as usize).copied().unwrap_or(0) };
    e.prefixe = 0;
    if usage != 0 {
        entrees::touche(usage, octet & 0x80 == 0, 0);
    }
}

fn souris_octet(e: &mut Etat, octet: u8) {
    if e.n == 0 && octet & 8 == 0 {
        return; // hors synchronisation : on attend un premier octet valide
    }
    e.paquet[e.n] = octet;
    e.n += 1;
    let taille = if MOLETTE.load(Ordering::Relaxed) { 4 } else { 3 };
    if e.n < taille {
        return;
    }
    e.n = 0;
    let p = e.paquet;
    if p[0] & 0xC0 != 0 {
        return; // débordement
    }
    let dx = i32::from(p[1]) - if p[0] & 0x10 != 0 { 256 } else { 0 };
    let dy = i32::from(p[2]) - if p[0] & 0x20 != 0 { 256 } else { 0 };
    let molette = if taille == 4 { i32::from((p[3] << 4) as i8 >> 4) } else { 0 };
    let boutons = p[0] & 7;
    BOUTONS.store(boutons, Ordering::Relaxed);
    entrees::souris(dx, -dy, molette, boutons);
}

/// Codes du jeu 1 → usages USB.
const JEU1: [u8; 0x59] = [
    0x00, 0x29, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E, 0x2A, 0x2B, //
    0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x28, 0xE0, 0x04, 0x16, //
    0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34, 0x35, 0xE1, 0x32, 0x1D, 0x1B, 0x06, 0x19, //
    0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0xE5, 0x55, 0xE2, 0x2C, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, //
    0x3F, 0x40, 0x41, 0x42, 0x43, 0x53, 0x47, 0x5F, 0x60, 0x61, 0x56, 0x5C, 0x5D, 0x5E, 0x57, 0x59, //
    0x5A, 0x5B, 0x62, 0x63, 0x00, 0x00, 0x64, 0x44, 0x45,
];

/// Codes étendus (après 0xE0) → usages USB.
fn etendu(code: u8) -> u8 {
    match code {
        0x1C => 0x58,
        0x1D => 0xE4,
        0x35 => 0x54,
        0x37 => 0x46,
        0x38 => 0xE6,
        0x47 => 0x4A,
        0x48 => 0x52,
        0x49 => 0x4B,
        0x4B => 0x50,
        0x4D => 0x4F,
        0x4F => 0x4D,
        0x50 => 0x51,
        0x51 => 0x4E,
        0x52 => 0x49,
        0x53 => 0x4C,
        0x5B => 0xE3,
        0x5C => 0xE7,
        0x5D => 0x65,
        _ => 0,
    }
}
