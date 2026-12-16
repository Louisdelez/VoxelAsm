//! Le noyau du système (phase A : fondations).
//!
//! Le chargeur UEFI l'a copié en haut de l'espace d'adressage et lui passe [`InfosDemarrage`]. Pour l'instant, le
//! noyau installe ses tables du processeur (les exceptions affichent l'écran d'erreur), écrit son journal sur le
//! port série et montre à l'écran ce qu'il a trouvé : processeur, mémoire, écran, ACPI.
//! Options (`\VOXELASM\OPTIONS.TXT`) : `test-panne` provoque une exception, `test-panique` une panique, pour
//! vérifier l'écran d'erreur.

#![no_std]
#![no_main]

mod cpu;
mod ecran;
mod panne;
mod police;
mod serie;
mod verrou;

use core::fmt::Write;
use core::sync::atomic::{AtomicPtr, Ordering};

use demarrage::{FormatPixel, InfosDemarrage, MAGIE, genre};
use ecran::{CONSOLE, Console, Rvb, Surface};

static INFOS: AtomicPtr<InfosDemarrage> = AtomicPtr::new(core::ptr::null_mut());

/// Ce que le chargeur a transmis (une fois vérifié).
pub fn infos() -> Option<&'static InfosDemarrage> {
    unsafe { INFOS.load(Ordering::Relaxed).as_ref() }
}

/// Écrit sur le port série et, si l'écran est prêt, à l'écran.
macro_rules! afficher {
    ($($a:tt)*) => {{
        serie::ecrire(format_args!($($a)*));
        if let Some(c) = CONSOLE.prendre().as_mut() {
            let _ = c.write_fmt(format_args!($($a)*));
        }
    }};
}

#[unsafe(no_mangle)]
extern "sysv64" fn _start(infos: &'static InfosDemarrage) -> ! {
    serie::init();
    cpu::init();
    serie::ecrire(format_args!("\nNoyau : demarre (VoxelAsm, Rust)\n"));
    if infos.magie != MAGIE {
        // Chargeur d'une autre version : rien de ce qu'il transmet n'est sûr, pas même l'écran.
        serie::ecrire(format_args!("Noyau : chargeur incompatible (marque {:#x})\n", infos.magie));
        cpu::arreter();
    }
    INFOS.store(infos as *const _ as *mut _, Ordering::Relaxed);

    let surface = unsafe { Surface::depuis(&infos.ecran) };
    // Un ciel de jour en fond : le monde viendra s'y dessiner.
    surface.degrade(Rvb(96, 156, 230), Rvb(190, 222, 250));
    let echelle = if surface.largeur >= 1600 { 3 } else { 2 };
    let marge = 16 * echelle;
    let mut console = Console::new(surface, marge, marge, echelle + 2);
    console.ombre = Some(Rvb(30, 50, 90));
    let _ = write!(console, "VoxelAsm");
    console.a_la_ligne();
    console.echelle = echelle;
    let _ = write!(console, "Le système démarre (noyau en Rust, phase A)\n\n");
    *CONSOLE.prendre() = Some(console);

    let mut tampon = [0u8; 48];
    afficher!("Processeur : {}\n", cpu::nom(&mut tampon));

    let (mut utilisable, mut zones) = (0u64, 0u32);
    for z in unsafe { infos.zones() } {
        zones += 1;
        if genre::reutilisable(z.genre) {
            utilisable += z.pages * 4096;
        }
    }
    afficher!("Mémoire vive utilisable : {} Mio ({} zones)\n", utilisable >> 20, zones);

    let e = &infos.ecran;
    let format = match e.format {
        FormatPixel::Bvr => "BVR",
        FormatPixel::Rvb => "RVB",
        FormatPixel::Masques => "masques",
    };
    afficher!("Écran : {} × {}, {} pixels par ligne, {}\n", e.largeur, e.hauteur, e.pas, format);

    match unsafe { acpi(infos.rsdp) } {
        Some((oem, revision)) => afficher!("ACPI : révision {}, fabricant « {} »\n", revision, oem.trim()),
        None => afficher!("ACPI : absent\n"),
    }
    afficher!(
        "Noyau : {} Kio, copié à {:#x}, pile de {} Kio\n",
        infos.noyau_taille / 1024,
        infos.noyau_physique,
        infos.pile_taille / 1024
    );
    afficher!(
        "Horloge du processeur : {}.{:02} GHz\n",
        infos.tsc_hz / 1_000_000_000,
        infos.tsc_hz / 10_000_000 % 100
    );
    if !infos.options().trim().is_empty() {
        afficher!("Options : {}\n", infos.options().trim());
    }

    if infos.option("test-panne") {
        afficher!("Essai de l'écran d'erreur : instruction invalide\n");
        unsafe { core::arch::asm!("ud2") };
    }
    if infos.option("test-panique") {
        panic!("essai de l'écran d'erreur");
    }

    afficher!("\nPrêt. Le firmware est quitté : le système tient seul la machine.\n");
    cpu::arreter()
}

/// RSDP de l'ACPI : fabricant et révision, si la somme de contrôle est bonne.
unsafe fn acpi(rsdp: u64) -> Option<(&'static str, u8)> {
    if rsdp == 0 {
        return None;
    }
    let t = unsafe { core::slice::from_raw_parts(rsdp as *const u8, 20) };
    if &t[..8] != b"RSD PTR " || t.iter().fold(0u8, |s, &o| s.wrapping_add(o)) != 0 {
        return None;
    }
    Some((core::str::from_utf8(&t[9..15]).unwrap_or("?"), t[15]))
}
