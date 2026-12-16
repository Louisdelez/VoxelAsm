//! Signaux et droits : un gestionnaire pour un signal ordinaire, des actions refusées faute de droit, puis une
//! faute rattrapée par son gestionnaire.

#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, Ordering};

use voxel::contrat::{Contexte, DROITS_TOUS, SIGNAL_MEMOIRE, SIGNAL_UTILISATEUR_1};
use voxel::{fichier, println, processus, signal};

voxel::principal!(principal);

static RECUS: AtomicU32 = AtomicU32::new(0);

fn recu(_: u32, _: &Contexte) {
    RECUS.fetch_add(1, Ordering::Relaxed);
}

fn faute(s: u32, c: &Contexte) {
    println!("faute rattrapée : signal {}, adresse {:#x}, à {:#x}", s, c.adresse, c.rip);
    processus::quitter(42);
}

fn principal() -> i32 {
    signal::gerer(SIGNAL_UTILISATEUR_1, recu).expect("gerer");
    let moi = voxel::numero();
    for _ in 0..3 {
        processus::envoyer_signal(moi, SIGNAL_UTILISATEUR_1).expect("signal");
        voxel::temps::ceder();
    }
    println!("signaux reçus : {}", RECUS.load(Ordering::Relaxed));
    match fichier::ecrire("/VOXELASM/GARDIEN.TXT", b"interdit") {
        Ok(()) => println!("écriture permise ?"),
        Err(e) => println!("écriture refusée : {}", e),
    }
    match processus::lancer("/VOXELASM/PROGRAMMES/BONJOUR.ELF", "", DROITS_TOUS, &[]) {
        Ok(_) => println!("lancement permis ?"),
        Err(e) => println!("lancement refusé : {}", e),
    }
    match fichier::dossier("/VOXELASM/PROGRAMMES") {
        Ok(l) => println!("lecture permise : {} programmes", l.len()),
        Err(e) => println!("lecture refusée : {}", e),
    }
    signal::gerer(SIGNAL_MEMOIRE, faute).expect("gerer");
    unsafe { core::ptr::write_volatile(0x20 as *mut u32, 1) };
    println!("toujours là ?");
    0
}
