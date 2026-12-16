//! Le tas du noyau (`alloc` : `Box`, `Vec`, `String`…).
//!
//! Liste des blocs libres rangée par adresse, dans les blocs eux-mêmes ; premier bloc qui convient, découpé, et
//! fusion avec les voisins à la libération. Tout est aligné sur 16 octets (taille minimale d'un bloc). Le tas
//! grandit à la demande dans sa zone de l'espace d'adressage (`memoire::TAS`), par tranches d'au moins 256 Kio.

use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;

use crate::memoire::{self, PAGE, TAS};
use crate::verrou::Verrou;

const GRAIN: usize = 16;
const TRANCHE: usize = 256 * 1024;

#[repr(C)]
struct Libre {
    taille: usize,
    suivant: *mut Libre,
}

struct Etat {
    premier: *mut Libre,
    fin: usize,
    utilise: usize,
}

unsafe impl Send for Etat {}

pub struct Tas(Verrou<Etat>);

#[global_allocator]
static TAS_NOYAU: Tas = Tas(Verrou::new(Etat { premier: null_mut(), fin: TAS as usize, utilise: 0 }));

fn arrondir(x: usize, a: usize) -> usize {
    (x + a - 1) & !(a - 1)
}

impl Etat {
    /// Remet `[adresse, adresse + taille)` dans la liste, fusionné avec ses voisins.
    unsafe fn rendre(&mut self, adresse: usize, taille: usize) {
        let mut precedent: *mut Libre = null_mut();
        let mut courant = self.premier;
        while !courant.is_null() && (courant as usize) < adresse {
            precedent = courant;
            courant = unsafe { (*courant).suivant };
        }
        let bloc = adresse as *mut Libre;
        unsafe {
            (*bloc).taille = taille;
            (*bloc).suivant = courant;
            if !courant.is_null() && adresse + taille == courant as usize {
                (*bloc).taille += (*courant).taille;
                (*bloc).suivant = (*courant).suivant;
            }
            if precedent.is_null() {
                self.premier = bloc;
            } else if precedent as usize + (*precedent).taille == adresse {
                (*precedent).taille += (*bloc).taille;
                (*precedent).suivant = (*bloc).suivant;
            } else {
                (*precedent).suivant = bloc;
            }
        }
    }

    unsafe fn prendre(&mut self, taille: usize, alignement: usize) -> *mut u8 {
        let mut precedent: *mut Libre = null_mut();
        let mut courant = self.premier;
        while !courant.is_null() {
            let a = courant as usize;
            let (t, suivant) = unsafe { ((*courant).taille, (*courant).suivant) };
            let debut = arrondir(a, alignement);
            if debut + taille <= a + t {
                // Retire le bloc, puis rend ce qui reste devant et derrière.
                unsafe {
                    if precedent.is_null() {
                        self.premier = suivant;
                    } else {
                        (*precedent).suivant = suivant;
                    }
                    if debut > a {
                        self.rendre(a, debut - a);
                    }
                    if debut + taille < a + t {
                        self.rendre(debut + taille, a + t - debut - taille);
                    }
                }
                self.utilise += taille;
                return debut as *mut u8;
            }
            precedent = courant;
            courant = suivant;
        }
        null_mut()
    }

    unsafe fn grandir(&mut self, besoin: usize) -> bool {
        let octets = arrondir(besoin.max(TRANCHE), PAGE as usize);
        if memoire::projeter_neuf(self.fin as u64, (octets / PAGE as usize) as u64).is_none() {
            return false;
        }
        let debut = self.fin;
        self.fin += octets;
        unsafe { self.rendre(debut, octets) };
        true
    }
}

unsafe impl GlobalAlloc for Tas {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let taille = arrondir(l.size().max(GRAIN), GRAIN);
        let alignement = l.align().max(GRAIN);
        let mut e = self.0.prendre();
        let p = unsafe { e.prendre(taille, alignement) };
        if !p.is_null() {
            return p;
        }
        if unsafe { !e.grandir(taille + alignement) } {
            return null_mut();
        }
        unsafe { e.prendre(taille, alignement) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let taille = arrondir(l.size().max(GRAIN), GRAIN);
        let mut e = self.0.prendre();
        e.utilise -= taille;
        unsafe { e.rendre(p as usize, taille) };
    }
}

/// (octets utilisés, taille du tas)
pub fn bilan() -> (usize, usize) {
    let e = TAS_NOYAU.0.prendre();
    (e.utilise, e.fin - TAS as usize)
}
