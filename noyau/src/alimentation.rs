//! Alimentation : extinction (état S5 de l'ACPI), redémarrage, bouton d'alimentation (événement fixe de l'ACPI,
//! signalé par l'interruption SCI).
//!
//! Si l'ACPI ne suffit pas, l'extinction et le redémarrage passent par les services d'exécution du firmware
//! (`ResetSystem`), puis, pour le redémarrage, par le port 0xCF9 et le contrôleur du clavier.

use core::sync::atomic::{AtomicBool, Ordering};

use crate::interruptions::{self, Cadre, VECTEUR_ACPI};
use crate::{acpi, apic, coeurs, cpu, horloge, memoire};

const PWRBTN: u16 = 1 << 8;
const SCI_EN: u16 = 1;
const SLP_EN: u16 = 1 << 13;

static SERVICES_EXECUTION: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static EN_COURS: AtomicBool = AtomicBool::new(false);

/// Prépare le bouton d'alimentation ; rend une phrase pour le journal.
pub fn init(a: Option<&'static acpi::Acpi>, services_execution: u64) -> &'static str {
    SERVICES_EXECUTION.store(services_execution, Ordering::Relaxed);
    interruptions::enregistrer(interruptions::VECTEUR_ARRET, |_| cpu::arreter());
    let Some(a) = a else { return "pas d'ACPI : bouton d'alimentation non géré" };
    let Some(f) = a.fadt.as_ref() else { return "pas de FADT : bouton d'alimentation non géré" };
    if f.materiel_reduit {
        return "ACPI à matériel réduit : bouton d'alimentation non géré pour l'instant";
    }
    if f.pm1a_evt == 0 || f.pm1a_cnt == 0 {
        return "registres d'événements absents : bouton non géré";
    }
    unsafe {
        // Passage en mode ACPI si le firmware ne l'a pas fait.
        if cpu::entree16(f.pm1a_cnt as u16) & SCI_EN == 0 && f.smi_cmd != 0 && f.acpi_enable != 0 {
            cpu::sortie8(f.smi_cmd as u16, f.acpi_enable);
            let debut = horloge::ms();
            while cpu::entree16(f.pm1a_cnt as u16) & SCI_EN == 0 && horloge::ms() - debut < 3000 {
                core::hint::spin_loop();
            }
        }
        // Événements à usage général : tous coupés et effacés (aucun n'est géré sans interpréteur AML).
        for (bloc, longueur) in [(f.gpe0, f.gpe0_len), (f.gpe1, f.gpe1_len)] {
            if bloc != 0 && longueur >= 2 {
                let moitie = u32::from(longueur / 2);
                for i in 0..moitie {
                    cpu::sortie8((bloc + moitie + i) as u16, 0);
                    cpu::sortie8((bloc + i) as u16, 0xFF);
                }
            }
        }
        for bloc in [f.pm1a_evt, f.pm1b_evt] {
            if bloc != 0 {
                let activation = (bloc + u32::from(f.pm1_evt_len / 2)) as u16;
                cpu::sortie16(bloc as u16, 0xFFFF);
                cpu::sortie16(activation, PWRBTN);
            }
        }
    }
    // SCI : niveau, actif bas, sauf redirection contraire dans la MADT.
    let (gsi, niveau, bas) = match a.redirections.iter().find(|r| u16::from(r.irq) == f.sci) {
        Some(_) => apic::isa(a, f.sci as u8),
        None => (u32::from(f.sci), true, true),
    };
    interruptions::enregistrer(VECTEUR_ACPI, sci);
    if !apic::diriger(gsi, VECTEUR_ACPI, coeurs::courant().apic, niveau, bas) {
        return "interruption SCI introuvable : bouton non géré";
    }
    "bouton d'alimentation prêt"
}

fn sci(_c: &mut Cadre) {
    let mut bouton = false;
    if let Some(f) = acpi::acpi().and_then(|a| a.fadt.as_ref()) {
        for bloc in [f.pm1a_evt, f.pm1b_evt] {
            if bloc != 0 {
                let etat = unsafe { cpu::entree16(bloc as u16) };
                if etat != 0 {
                    unsafe { cpu::sortie16(bloc as u16, etat) };
                }
                bouton |= etat & PWRBTN != 0;
            }
        }
    }
    apic::fin();
    if bouton {
        crate::journal!("Bouton d'alimentation : extinction\n");
        eteindre();
    }
}

/// Arrête les autres cœurs (sauf pendant l'écran d'erreur, qui le fait lui-même).
fn arreter_autres() {
    if coeurs::nombre() > 1 && coeurs::pret() {
        apic::envoyer_aux_autres(u32::from(interruptions::VECTEUR_ARRET));
        horloge::attendre_us(1000);
    }
}

/// La table des services d'exécution du firmware (0 sans).
pub fn services_execution() -> u64 {
    SERVICES_EXECUTION.load(Ordering::Relaxed)
}

/// Appelle `ResetSystem` des services d'exécution du firmware (0 : redémarrage, 2 : extinction).
fn reinit_firmware(genre: u32) {
    let rt = SERVICES_EXECUTION.load(Ordering::Relaxed);
    if rt == 0 || memoire::traduire(rt).is_none() {
        return;
    }
    unsafe {
        let f = *((rt + 104) as *const usize);
        if f != 0 && memoire::traduire(f as u64).is_some() {
            let f: extern "efiapi" fn(u32, usize, usize, *const u8) = core::mem::transmute(f);
            f(genre, 0, 0, core::ptr::null());
        }
    }
}

/// Éteint la machine.
pub fn eteindre() -> ! {
    if EN_COURS.swap(true, Ordering::SeqCst) {
        cpu::arreter();
    }
    cpu::couper_interruptions();
    crate::journal!("Extinction\n");
    arreter_autres();
    if let Some(a) = acpi::acpi() {
        if let (Some(f), Some((typ_a, typ_b))) = (a.fadt.as_ref(), a.s5) {
            unsafe {
                if f.pm1b_cnt != 0 {
                    let v = cpu::entree16(f.pm1b_cnt as u16) & 0xE3FF;
                    cpu::sortie16(f.pm1b_cnt as u16, v | (u16::from(typ_b) << 10) | SLP_EN);
                }
                let v = cpu::entree16(f.pm1a_cnt as u16) & 0xE3FF;
                cpu::sortie16(f.pm1a_cnt as u16, v | (u16::from(typ_a) << 10) | SLP_EN);
            }
            horloge::attendre_us(100_000);
        }
    }
    reinit_firmware(2);
    crate::journal!("Extinction impossible : la machine peut être éteinte au bouton\n");
    cpu::arreter()
}

/// Redémarre la machine.
pub fn redemarrer() -> ! {
    if EN_COURS.swap(true, Ordering::SeqCst) {
        cpu::arreter();
    }
    cpu::couper_interruptions();
    crate::journal!("Redemarrage\n");
    arreter_autres();
    reinitialiser(false)
}

/// Redémarre depuis l'écran d'erreur, les autres cœurs déjà figés : sans prendre un seul verrou, l'un d'eux
/// pouvait en tenir un (le journal, les tables des pages…) quand il a été arrêté.
pub fn redemarrer_en_panne() -> ! {
    cpu::couper_interruptions();
    crate::serie::ecrire_force(format_args!("Redemarrage\n"));
    reinitialiser(true)
}

/// Remet la machine à zéro, d'une façon ou d'une autre ; `en_panne` : sans celles qui prennent des verrous.
fn reinitialiser(en_panne: bool) -> ! {
    unsafe {
        if let Some((r, valeur)) = acpi::acpi().and_then(|a| a.fadt.as_ref()).and_then(|f| f.reinit) {
            match r.espace {
                1 => cpu::sortie8(r.adresse as u16, valeur),
                0 if !en_panne => (memoire::projeter_es(r.adresse, 1, memoire::Cache::Aucun) as *mut u8).write_volatile(valeur),
                _ => {}
            }
            horloge::attendre_us(50_000);
        }
        cpu::sortie8(0xCF9, 0x02);
        cpu::sortie8(0xCF9, 0x06);
        horloge::attendre_us(50_000);
        for _ in 0..10_000 {
            if cpu::entree8(0x64) & 2 == 0 {
                break;
            }
        }
        cpu::sortie8(0x64, 0xFE);
        horloge::attendre_us(50_000);
    }
    if !en_panne {
        reinit_firmware(0);
    }
    // Dernier recours : triple faute (table des interruptions vide).
    unsafe {
        let d = interruptions::Descripteur { limite: 0, base: 0 };
        core::arch::asm!("lidt [{}]", "int3", in(reg) &d, options(noreturn));
    }
}
