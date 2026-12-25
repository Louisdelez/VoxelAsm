//! L'écran d'erreur : quand le noyau ne peut pas continuer (exception du processeur, panique), il l'écrit sur le
//! port série et à l'écran, puis arrête la machine. Rien n'est perdu de ce qui était enregistré.

use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::cpu;
use crate::ecran::{self, Console, Rvb};
use crate::interruptions::{Cadre, NOMS_EXCEPTIONS};
use crate::{apic, coeurs, serie};

static EN_PANNE: AtomicBool = AtomicBool::new(false);
/// Cœurs arrêtés à la demande de celui qui affiche l'écran d'erreur.
static FIGES: AtomicUsize = AtomicUsize::new(0);

pub fn exception(c: &Cadre) -> ! {
    let v = c.vecteur as usize;
    if v == 2 && EN_PANNE.load(Ordering::Relaxed) {
        // NMI envoyée par le cœur qui affiche l'écran d'erreur : on s'arrête là.
        FIGES.fetch_add(1, Ordering::AcqRel);
        cpu::arreter();
    }
    let nom = NOMS_EXCEPTIONS.get(v).copied().unwrap_or("?");
    let cr2 = if v == 14 { cpu::cr2() } else { 0 };
    arreter(
        format_args!("Exception {v} : {nom}"),
        format_args!(
            "code {:#x}   RIP {:#018x}   RSP {:#018x}   CR2 {:#x}\n\
             RAX {:#018x}  RBX {:#018x}  RCX {:#018x}\n\
             RDX {:#018x}  RSI {:#018x}  RDI {:#018x}\n\
             RBP {:#018x}  R8  {:#018x}  R9  {:#018x}\n\
             R10 {:#018x}  R11 {:#018x}  R12 {:#018x}\n\
             R13 {:#018x}  R14 {:#018x}  R15 {:#018x}\n\
             RFLAGS {:#x}   CS {:#x}   SS {:#x}",
            c.code, c.rip, c.rsp, cr2, c.rax, c.rbx, c.rcx, c.rdx, c.rsi, c.rdi, c.rbp, c.r8, c.r9, c.r10,
            c.r11, c.r12, c.r13, c.r14, c.r15, c.rflags, c.cs, c.ss
        ),
    )
}

/// Panne du moteur du monde (sa panique, ou une erreur qu'il ne sait pas traiter).
pub fn monde(message: &str) -> ! {
    arreter(format_args!("Panne du monde"), format_args!("{message}"))
}

#[panic_handler]
fn panique(info: &core::panic::PanicInfo) -> ! {
    arreter(format_args!("Panique du noyau"), format_args!("{info}"))
}

fn arreter(titre: fmt::Arguments, details: fmt::Arguments) -> ! {
    unsafe { core::arch::asm!("cli", options(nomem, nostack)) };
    if EN_PANNE.swap(true, Ordering::Relaxed) {
        // Erreur pendant l'affichage de l'erreur : on s'en tient au port série.
        serie::ecrire_force(format_args!("\nPANNE (pendant l'ecran d'erreur) : {titre}\n"));
        FIGES.fetch_add(1, Ordering::AcqRel);
        cpu::arreter();
    }
    // Les autres cœurs s'arrêtent (NMI) : plus rien ne bouge pendant l'affichage.
    if coeurs::nombre() > 1 && coeurs::pret() {
        apic::envoyer_aux_autres(apic::IPI_NMI);
        // Un cœur au milieu d'une ligne du journal la mêlerait à la nôtre : on attend qu'ils soient arrêtés
        // (100 ms au plus : l'un d'eux peut être bloqué, ou lui-même en panne).
        for _ in 0..10_000 {
            if FIGES.load(Ordering::Acquire) + 1 >= coeurs::nombre() {
                break;
            }
            crate::horloge::attendre_us(10);
        }
    }
    let coeur = if coeurs::pret() { coeurs::courant().index } else { 0 };
    serie::ecrire_force(format_args!("\nPANNE : {titre}\ncoeur {coeur}\n{details}\n"));
    if let Some(&s) = ecran::principal() {
        s.degrade(Rvb(70, 18, 24), Rvb(20, 6, 10));
        let echelle = if s.largeur >= 1600 { 3 } else { 2 };
        let marge = 12 * echelle;
        let mut c = Console::new(s, marge, marge, echelle + 1);
        c.ombre = Some(Rvb(0, 0, 0));
        let _ = write!(c, "Le système s'est arrêté");
        c.a_la_ligne();
        c.echelle = echelle;
        c.a_la_ligne();
        c.couleur = Rvb(255, 210, 120);
        let _ = write!(c, "{titre} (cœur {coeur})\n\n");
        c.couleur = Rvb(255, 255, 255);
        let _ = write!(c, "{details}\n\n");
        c.couleur = Rvb(200, 200, 200);
        if crate::systeme::en_essai() {
            let _ = write!(c, "Cette version du système est à l'essai : retour à la précédente dans 10 secondes.");
        } else {
            let _ = write!(
                c,
                "Notez ce message (ou prenez-le en photo). Maintenez le bouton d'alimentation pour éteindre."
            );
        }
    }
    if crate::systeme::en_essai() {
        // Une mise à jour à l'essai : le chargeur comptera cet essai manqué, et reviendra à la version d'avant.
        serie::ecrire_force(format_args!("Systeme : panne pendant l'essai d'une mise a jour, redemarrage\n"));
        crate::horloge::attendre_us(10_000_000);
        crate::alimentation::redemarrer_en_panne();
    }
    cpu::arreter()
}
