//! Le son du monde, par une tâche à part : la boucle du jeu dit ce qui se passe (bruits, oreille, écrans qui
//! jouent), la tâche mélange et garde l'anneau de sortie du noyau un peu en avance (50 ms).

use alloc::vec;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use monde::sons::{Bruit, Melangeur, Position};

use crate::journal;
use crate::systeme::s;

enum Ordre {
    Jouer(Bruit, Option<Position>, f32),
    Oreille(Position, f32),
    Ecrans(Vec<(u64, Position)>),
    /// Trames d'un média (à l'oreille), et sa fin.
    Media(u64, Vec<[i16; 2]>),
    FinMedia(u64),
}

struct File {
    pris: AtomicBool,
    v: UnsafeCell<Vec<Ordre>>,
}

unsafe impl Sync for File {}

static FILE: File = File { pris: AtomicBool::new(false), v: UnsafeCell::new(Vec::new()) };
static SIGNAL: AtomicU32 = AtomicU32::new(0);
static LANCE: AtomicBool = AtomicBool::new(false);
/// Trames mélangées depuis le départ (pour le journal).
static TRAMES: AtomicU64 = AtomicU64::new(0);

fn donner(o: Ordre) {
    if !LANCE.load(Ordering::Relaxed) {
        return;
    }
    while FILE.pris.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        core::hint::spin_loop();
    }
    let v = unsafe { &mut *FILE.v.get() };
    if v.len() < 256 {
        v.push(o);
    }
    FILE.pris.store(false, Ordering::Release);
}

fn prendre() -> Vec<Ordre> {
    while FILE.pris.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        core::hint::spin_loop();
    }
    let v = core::mem::take(unsafe { &mut *FILE.v.get() });
    FILE.pris.store(false, Ordering::Release);
    v
}

/// Un bruit en `pos` (centre du bloc, pieds d'une créature…) ; `None` : à l'oreille.
pub fn jouer(b: Bruit, pos: Option<Position>, volume: f32) {
    donner(Ordre::Jouer(b, pos, volume));
}

/// Un bruit au centre du bloc (x, y, z).
pub fn jouer_bloc(b: Bruit, p: (i32, i32, i32), volume: f32) {
    jouer(b, Some((p.0 as f32 + 0.5, p.1 as f32 + 0.5, p.2 as f32 + 0.5)), volume);
}

pub fn oreille(p: (f64, f64, f64), lacet: f32) {
    donner(Ordre::Oreille((p.0 as f32, p.1 as f32, p.2 as f32), lacet));
}

/// Les écrans où un programme tourne : (processus, centre de l'écran).
pub fn ecrans(v: Vec<(u64, Position)>) {
    donner(Ordre::Ecrans(v));
}

/// Des trames (48 kHz) du média `id`, entendu à l'oreille.
pub fn media(id: u64, trames: Vec<[i16; 2]>) {
    donner(Ordre::Media(id, trames));
}

pub fn fin_media(id: u64) {
    donner(Ordre::FinMedia(id));
}

pub fn trames() -> u64 {
    TRAMES.load(Ordering::Relaxed)
}

/// Lance la tâche du son, s'il y a une carte son.
pub fn lancer() -> bool {
    if (s().son_place)() == 0 {
        journal!("Monde : pas de son (pas de carte son)\n");
        return false;
    }
    LANCE.store(true, Ordering::Release);
    (s().lancer)(tache, 0);
    true
}

/// Trames que la tâche garde d'avance dans l'anneau du noyau.
const AVANCE: usize = 2400;

extern "sysv64" fn tache(_: usize) {
    let debut = (s().ns)();
    let mut m = Melangeur::new();
    journal!("Monde : son pret ({} ms pour calculer les sons)\n", ((s().ns)() - debut) / 1_000_000);
    let mut ecrans: Vec<(u64, Position)> = Vec::new();
    let mut tampon = vec![[0i16; 2]; AVANCE];
    let mut programme = vec![[0i16; 2]; AVANCE];
    let mut entendus: Vec<u64> = Vec::new();
    loop {
        for o in prendre() {
            match o {
                Ordre::Jouer(b, p, v) => m.jouer(b, p, v),
                Ordre::Oreille(p, l) => {
                    m.oreille = p;
                    m.lacet = l;
                }
                Ordre::Ecrans(v) => {
                    for &(pid, _) in &ecrans {
                        if !v.iter().any(|e| e.0 == pid) {
                            m.retirer_flux(pid);
                        }
                    }
                    ecrans = v;
                }
                Ordre::Media(id, t) => m.ajouter_flux(id, None, &t),
                Ordre::FinMedia(id) => m.retirer_flux(id),
            }
        }
        let place = (s().son_place)();
        let rempli = services::SON_ANNEAU.saturating_sub(place);
        if rempli < AVANCE {
            let n = AVANCE - rempli;
            // Le son des programmes, pris à mesure.
            for &(pid, pos) in &ecrans {
                let manque = (2 * n).saturating_sub(m.attente_flux(pid)).min(programme.len());
                if manque == 0 {
                    continue;
                }
                let k = (s().programme_son)(pid, programme.as_mut_ptr(), manque);
                if k > 0 {
                    if !entendus.contains(&pid) {
                        entendus.push(pid);
                        journal!("Monde : son du programme {} entendu depuis son ecran\n", pid);
                    }
                    m.ajouter_flux(pid, Some(pos), &programme[..k as usize]);
                }
            }
            m.melanger(&mut tampon[..n]);
            (s().son_ecrire)(tampon.as_ptr(), n);
            TRAMES.fetch_add(n as u64, Ordering::Relaxed);
        }
        (s().attendre)(SIGNAL.as_ptr(), SIGNAL.load(Ordering::Acquire), 4);
    }
}
