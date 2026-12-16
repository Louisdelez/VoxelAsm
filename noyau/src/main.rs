//! Le noyau du système (phase B : le noyau proprement dit).
//!
//! Le chargeur UEFI l'a copié en haut de l'espace d'adressage et lui passe [`InfosDemarrage`]. Le noyau :
//! 1. installe ses tables du processeur (les exceptions affichent l'écran d'erreur) et son journal série ;
//! 2. prend la mémoire en main (cadres, ses propres tables des pages, tas) et passe sur une pile à lui ;
//! 3. lit les tables ACPI, étalonne le temps, allume les APIC et la minuterie, démarre tous les cœurs ;
//! 4. lance l'ordonnanceur et des tâches de démonstration, et montre l'état de chaque cœur à l'écran ;
//! 5. éteint la machine au bouton d'alimentation.
//!
//! Options (`\VOXELASM\OPTIONS.TXT`), pour les essais : `test-panne` (exception), `test-panique`,
//! `test-ecriture` (écriture dans le code du noyau, interdite), `test-pile` (débordement de pile d'une tâche),
//! `test-redemarrage` (redémarre au bout d'une seconde), `test-extinction` (s'éteint au bout d'une seconde).

#![no_std]
#![no_main]

extern crate alloc;

/// Écrit sur le port série seulement.
#[macro_export]
macro_rules! journal {
    ($($a:tt)*) => { $crate::serie::ecrire(format_args!($($a)*)) };
}

/// Écrit sur le port série et, si l'écran est prêt, à l'écran.
macro_rules! afficher {
    ($($a:tt)*) => {{
        $crate::serie::ecrire(format_args!($($a)*));
        if let Some(c) = $crate::ecran::CONSOLE.prendre().as_mut() {
            let _ = core::fmt::Write::write_fmt(c, format_args!($($a)*));
        }
    }};
}

mod acpi;
mod alimentation;
mod apic;
mod coeurs;
mod cpu;
mod ecran;
mod horloge;
mod interruptions;
mod memoire;
mod panne;
mod police;
mod serie;
mod tas;
mod taches;
mod verrou;

use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use demarrage::{FormatPixel, InfosDemarrage, MAGIE};
use ecran::{CONSOLE, Console, Rvb};

const CIEL_HAUT: Rvb = Rvb(96, 156, 230);
const CIEL_BAS: Rvb = Rvb(190, 222, 250);

#[unsafe(no_mangle)]
extern "sysv64" fn _start(infos: &'static InfosDemarrage) -> ! {
    serie::init();
    interruptions::init_demarrage();
    journal!("\nNoyau : demarre (VoxelAsm, Rust)\n");
    if infos.magie != MAGIE {
        // Chargeur d'une autre version : rien de ce qu'il transmet n'est sûr, pas même l'écran.
        journal!("Noyau : chargeur incompatible (marque {:#x})\n", infos.magie);
        cpu::arreter();
    }
    unsafe { memoire::basculer(infos, suite) }
}

/// Suite du démarrage, sur les tables des pages et la pile du noyau.
extern "sysv64" fn suite(infos: u64) -> ! {
    let infos: &'static InfosDemarrage = unsafe { &*(infos as *const InfosDemarrage) };
    let (libres, total) = memoire::bilan();
    journal!("Memoire : tables du noyau en place, {} Mio libres sur {} Mio\n", libres >> 8, total >> 8);

    // L'écran, avec un ciel de jour en fond : le monde viendra s'y dessiner.
    let surface = *ecran::init(&infos.ecran);
    surface.degrade(CIEL_HAUT, CIEL_BAS);
    let echelle = if surface.largeur >= 1600 { 3 } else { 2 };
    let marge = 16 * echelle;
    let mut console = Console::new(surface, marge, marge, echelle + 2);
    console.ombre = Some(Rvb(30, 50, 90));
    let _ = write!(console, "VoxelAsm");
    console.a_la_ligne();
    console.echelle = echelle;
    let _ = write!(console, "Le système démarre (noyau en Rust, phase B)\n\n");
    *CONSOLE.prendre() = Some(console);

    let mut tampon = [0u8; 48];
    afficher!("Processeur : {}\n", cpu::nom(&mut tampon));
    afficher!("Mémoire : {} Mio libres sur {} Mio\n", libres >> 8, total >> 8);
    let e = &infos.ecran;
    let format = match e.format {
        FormatPixel::Bvr => "BVR",
        FormatPixel::Rvb => "RVB",
        FormatPixel::Masques => "masques",
    };
    afficher!("Écran : {} × {}, {}, écritures combinées\n", e.largeur, e.hauteur, format);

    let a = acpi::init(infos.rsdp);
    match a {
        Some(a) => afficher!(
            "ACPI : révision {}, « {} », {} tables, {} cœurs, {} IOAPIC\n",
            a.revision,
            core::str::from_utf8(&a.oem).unwrap_or("?").trim(),
            a.tables.len(),
            a.cpus.iter().filter(|c| c.actif).count(),
            a.ioapics.len()
        ),
        None => afficher!("ACPI : absent\n"),
    }
    let reference = horloge::init(infos.tsc_hz);

    coeurs::init_premier();
    if let Some(a) = a {
        apic::preparer_ioapics(a);
    }
    apic::etalonner_minuterie();
    afficher!(
        "Horloge : TSC {}.{:03} GHz ({}), minuterie APIC {} MHz, {}\n",
        horloge::tsc_hz() / 1_000_000_000,
        horloge::tsc_hz() / 1_000_000 % 1000,
        reference,
        apic::minuterie_hz() / 1_000_000,
        if apic::x2() { "x2APIC" } else { "xAPIC" }
    );
    interruptions::enregistrer(interruptions::VECTEUR_HORLOGE, taches::tic);
    interruptions::enregistrer(interruptions::VECTEUR_ERREUR_APIC, |_| {
        journal!("APIC : erreur\n");
        apic::fin();
    });
    apic::demarrer_minuterie(taches::FREQUENCE);
    cpu::permettre_interruptions();

    let n = match a {
        Some(a) => coeurs::demarrer_autres(a),
        None => 1,
    };
    afficher!("Cœurs : {} en marche\n", n);
    journal!("Coeurs : {} en marche\n", n);
    let alimentation = alimentation::init(a, infos.services_execution);
    afficher!("Alimentation : {}", alimentation);
    match a.and_then(|a| a.s5) {
        Some((x, y)) => afficher!(", extinction S5 ({}, {})\n", x, y),
        None => afficher!(", extinction par le firmware\n"),
    }
    journal!("Alimentation : {}\n", alimentation);

    essai_tas();
    essais(infos);

    // Tâches de démonstration : du calcul sur tous les cœurs (repris de force à chaque tranche), et une tâche
    // qui dort pour vérifier la précision du sommeil.
    let calculs = 2 * n;
    for i in 0..calculs {
        taches::lancer("calcul", calcul, i);
    }
    taches::lancer("sommeil", sommeil, 0);
    afficher!("Tâches : {} de calcul lancées\n\n", calculs);
    journal!("Taches : {} de calcul lancees\n", calculs);
    let y_etat = CONSOLE.prendre().as_ref().map_or(0, |c| c.y);

    // Cette tâche (le fil de démarrage) affiche l'état du système quatre fois par seconde.
    let mut bilan_ecrit = false;
    loop {
        etat(&surface, marge, y_etat, echelle, calculs);
        if !bilan_ecrit && horloge::ms() > 3000 {
            bilan_ecrit = true;
            bilan(calculs);
        }
        taches::dormir_ms(250);
    }
}

/// Nombres premiers trouvés par chaque tâche de calcul, et les cœurs sur lesquels elle a tourné.
static PREMIERS: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
static COEURS_VUS: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
static SOMMEIL_MESURE: AtomicUsize = AtomicUsize::new(0);

fn calcul(i: usize) {
    let i = i % 128;
    let mut n: u64 = 3;
    loop {
        if (3..).step_by(2).take_while(|d| d * d <= n).all(|d| n % d != 0) {
            PREMIERS[i].fetch_add(1, Ordering::Relaxed);
        }
        n += 2;
        COEURS_VUS[i].fetch_or(1 << (taches::courante().coeur.load(Ordering::Relaxed) % 64), Ordering::Relaxed);
    }
}

fn sommeil(_: usize) {
    let debut = horloge::ns();
    taches::dormir_ms(500);
    let mesure = (horloge::ns() - debut) / 1_000_000;
    SOMMEIL_MESURE.store(mesure as usize, Ordering::Relaxed);
    journal!("Sommeil : 500 ms demandees, {} ms mesurees\n", mesure);
}

fn essai_tas() {
    let mut v: Vec<u64> = Vec::new();
    for i in 0..100_000u64 {
        v.push(i * i);
    }
    let mut boites: Vec<alloc::boxed::Box<[u8; 1000]>> = (0..500).map(|_| alloc::boxed::Box::new([7u8; 1000])).collect();
    boites.truncate(10);
    let somme: u64 = v.iter().sum::<u64>() + boites.iter().map(|b| u64::from(b[999])).sum::<u64>();
    let attendu: u64 = (0..100_000u64).map(|i| i * i).sum::<u64>() + 70;
    drop(v);
    drop(boites);
    let (utilise, taille) = tas::bilan();
    journal!(
        "Tas : {} (utilise {} octets, tas de {} Kio)\n",
        if somme == attendu { "ok" } else { "ERREUR" },
        utilise,
        taille / 1024
    );
}

fn essais(infos: &InfosDemarrage) {
    if infos.option("test-panne") {
        afficher!("Essai de l'écran d'erreur : instruction invalide\n");
        unsafe { core::arch::asm!("ud2") };
    }
    if infos.option("test-panique") {
        panic!("essai de l'écran d'erreur");
    }
    if infos.option("test-ecriture") {
        afficher!("Essai : écriture dans le code du noyau\n");
        unsafe { (essais as *const () as *mut u8).write_volatile(0xC3) };
    }
    if infos.option("test-pile") {
        taches::lancer("débordement", |_| { deborder(0); }, 0);
    }
    if infos.option("test-redemarrage") {
        taches::lancer("redémarrage", |_| {
            taches::dormir_ms(1000);
            alimentation::redemarrer();
        }, 0);
    }
    if infos.option("test-extinction") {
        taches::lancer("extinction", |_| {
            taches::dormir_ms(1000);
            alimentation::eteindre();
        }, 0);
    }
}

#[allow(unconditional_recursion)]
fn deborder(n: u64) -> u64 {
    let tampon = core::hint::black_box([n; 64]);
    deborder(tampon[3] + 1) + tampon[5]
}

/// Bilan écrit une fois sur le port série (lu par les tests).
fn bilan(calculs: usize) {
    for i in 0..coeurs::nombre() {
        if let Some(c) = coeurs::coeur(i) {
            journal!(
                "Bilan : coeur {} (APIC {}) : {} tics, {} changements\n",
                i,
                c.apic,
                c.tics.load(Ordering::Relaxed),
                c.changements.load(Ordering::Relaxed)
            );
        }
    }
    let mut vus = 0u64;
    let mut premiers = 0u64;
    for i in 0..calculs.min(128) {
        vus |= COEURS_VUS[i].load(Ordering::Relaxed);
        premiers += PREMIERS[i].load(Ordering::Relaxed);
    }
    journal!(
        "Bilan : calcul sur {} coeur(s), {} nombres premiers, {} taches\n",
        vus.count_ones(),
        premiers,
        taches::nombre()
    );
}

/// L'état des cœurs et des tâches, redessiné en place.
fn etat(s: &ecran::Surface, marge: u32, y: u32, echelle: u32, calculs: usize) {
    let n = coeurs::nombre();
    let lignes = n as u32 + 3;
    s.degrade_lignes(y, lignes * 10 * echelle, CIEL_HAUT, CIEL_BAS);
    let mut c = Console::new(*s, marge, y, echelle);
    c.ombre = Some(Rvb(30, 50, 90));
    let t = horloge::ms();
    let premiers: u64 = (0..calculs.min(128)).map(|i| PREMIERS[i].load(Ordering::Relaxed)).sum();
    let (libres, _) = memoire::bilan();
    let _ = writeln!(
        c,
        "Allumé depuis {}.{} s ; {} tâches ; {} nombres premiers trouvés ; {} Mio libres",
        t / 1000,
        t / 100 % 10,
        taches::nombre(),
        premiers,
        libres >> 8
    );
    for i in 0..n {
        if let Some(k) = coeurs::coeur(i) {
            let tache = unsafe { k.tache.load(Ordering::Relaxed).as_ref() }.map_or("?", |t| t.nom);
            let _ = writeln!(
                c,
                "Cœur {:2} (APIC {:2}) : {:7} tics, {:6} changements, tâche : {}",
                i,
                k.apic,
                k.tics.load(Ordering::Relaxed),
                k.changements.load(Ordering::Relaxed),
                tache
            );
        }
    }
    let sommeil = SOMMEIL_MESURE.load(Ordering::Relaxed);
    if sommeil > 0 {
        let _ = writeln!(c, "Sommeil de 500 ms mesuré : {} ms", sommeil);
    }
    let _ = write!(c, "Le bouton d'alimentation éteint la machine.");
}
