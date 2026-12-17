//! Le monde en mémoire : une fenêtre de 32 × 32 colonnes autour du joueur (16 × 64 × 16 blocs chacune), en
//! anneau : la colonne (cx, cz) occupe la case (cx & 31, cz & 31). Les modifications du joueur sont gardées à
//! part et rejouées quand leur colonne est générée de nouveau.
//!
//! Partage entre les cœurs : la génération et le maillage se font par lots, chaque tâche écrivant une seule case
//! (`case_mut`) et ne lisant que des cases que personne n'écrit pendant ce lot. C'est à l'appelant de le garantir.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::cell::UnsafeCell;

use crate::blocs::{AIR, PIERRE};
use crate::generation::{self, index};
use crate::maillage::Troncon;

pub const FENETRE: i32 = 32;
pub const HAUTEUR: i32 = 64;
pub const TRONCONS: usize = 4;

pub struct Colonne {
    pub cx: i32,
    pub cz: i32,
    pub generee: bool,
    pub maillee: bool,
    pub blocs: Box<[u8; 16 * 16 * 64]>,
    pub troncons: [Troncon; TRONCONS],
}

pub struct Carte {
    pub graine: u32,
    cases: Box<[UnsafeCell<Colonne>]>,
    /// Modifications par colonne : (index du bloc, bloc).
    modifications: BTreeMap<(i32, i32), Vec<(u16, u8)>>,
    /// Colonnes changées depuis le dernier enregistrement.
    changees: BTreeSet<(i32, i32)>,
}

unsafe impl Sync for Carte {}

#[inline]
pub fn case(cx: i32, cz: i32) -> usize {
    ((cz & (FENETRE - 1)) * FENETRE + (cx & (FENETRE - 1))) as usize
}

impl Carte {
    pub fn new(graine: u32) -> Carte {
        let cases = (0..FENETRE * FENETRE)
            .map(|_| {
                UnsafeCell::new(Colonne {
                    cx: i32::MIN,
                    cz: i32::MIN,
                    generee: false,
                    maillee: false,
                    blocs: Box::new([0; 16 * 16 * 64]),
                    troncons: Default::default(),
                })
            })
            .collect();
        Carte { graine, cases, modifications: BTreeMap::new(), changees: BTreeSet::new() }
    }

    /// La case de la colonne (cx, cz), quelle que soit la colonne qui l'occupe.
    #[inline]
    pub fn case(&self, cx: i32, cz: i32) -> &Colonne {
        unsafe { &*self.cases[case(cx, cz)].get() }
    }

    /// # Sûreté
    /// Personne d'autre ne lit ni n'écrit cette case pendant ce temps.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn case_mut(&self, cx: i32, cz: i32) -> &mut Colonne {
        unsafe { &mut *self.cases[case(cx, cz)].get() }
    }

    /// La colonne (cx, cz) si elle est générée.
    #[inline]
    pub fn colonne(&self, cx: i32, cz: i32) -> Option<&Colonne> {
        let c = self.case(cx, cz);
        (c.generee && c.cx == cx && c.cz == cz).then_some(c)
    }

    pub fn generee(&self, cx: i32, cz: i32) -> bool {
        self.colonne(cx, cz).is_some()
    }

    pub fn maillee(&self, cx: i32, cz: i32) -> bool {
        self.colonne(cx, cz).is_some_and(|c| c.maillee)
    }

    /// Le bloc en (x, y, z) : pierre sous le monde, air au-dessus, air si la colonne n'est pas là.
    #[inline]
    pub fn bloc(&self, x: i32, y: i32, z: i32) -> u8 {
        if y < 0 {
            return PIERRE;
        }
        if y >= HAUTEUR {
            return AIR;
        }
        match self.colonne(x >> 4, z >> 4) {
            Some(c) => c.blocs[index(x & 15, y, z & 15)],
            None => AIR,
        }
    }

    /// Génère la colonne (cx, cz) dans sa case (en remplaçant celle qui y était).
    ///
    /// # Sûreté
    /// Comme [`Carte::case_mut`].
    pub unsafe fn generer(&self, cx: i32, cz: i32) {
        let c = unsafe { self.case_mut(cx, cz) };
        c.generee = false;
        c.maillee = false;
        for t in c.troncons.iter_mut() {
            *t = Troncon::default();
        }
        generation::generer(self.graine, cx, cz, &mut c.blocs);
        if let Some(m) = self.modifications.get(&(cx, cz)) {
            for &(i, b) in m {
                c.blocs[i as usize] = b;
            }
        }
        c.cx = cx;
        c.cz = cz;
        c.generee = true;
    }

    /// Change un bloc (colonne générée) et s'en souvient ; rend faux si la colonne n'est pas là.
    pub fn poser(&mut self, x: i32, y: i32, z: i32, b: u8) -> bool {
        self.poser_avec(x, y, z, b, true)
    }

    /// Comme [`Carte::poser`], sans que la colonne soit à enregistrer pour autant : pour un état que le monde
    /// recalcule de lui-même (câble alimenté, lampe allumée, horloge qui bat). Il part avec le prochain
    /// enregistrement de la colonne.
    pub fn poser_etat(&mut self, x: i32, y: i32, z: i32, b: u8) -> bool {
        self.poser_avec(x, y, z, b, false)
    }

    fn poser_avec(&mut self, x: i32, y: i32, z: i32, b: u8, enregistrer: bool) -> bool {
        if !(0..HAUTEUR).contains(&y) || !self.generee(x >> 4, z >> 4) {
            return false;
        }
        let i = index(x & 15, y, z & 15);
        let (cx, cz) = (x >> 4, z >> 4);
        let c = self.cases[case(cx, cz)].get_mut();
        c.blocs[i] = b;
        let m = self.modifications.entry((cx, cz)).or_default();
        match m.iter_mut().find(|e| e.0 as usize == i) {
            Some(e) => e.1 = b,
            None => m.push((i as u16, b)),
        }
        if enregistrer {
            self.changees.insert((cx, cz));
        }
        true
    }

    /// Reprend les blocs changés d'une colonne (lus du magasin, avant que la colonne soit générée).
    pub fn reprendre(&mut self, cx: i32, cz: i32, m: Vec<(u16, u8)>) {
        if !m.is_empty() {
            self.modifications.insert((cx, cz), m);
        }
    }

    /// Les colonnes changées depuis l'appel précédent, avec leurs blocs changés.
    pub fn prendre_changees(&mut self) -> Vec<((i32, i32), &[(u16, u8)])> {
        let c = core::mem::take(&mut self.changees);
        c.into_iter().map(|k| (k, self.modifications.get(&k).map_or(&[][..], Vec::as_slice))).collect()
    }

    /// Des colonnes restent à enregistrer.
    pub fn a_enregistrer(&self) -> bool {
        !self.changees.is_empty()
    }

    /// Le maillage de la colonne et de ses voisines est à refaire (après une modification).
    pub fn a_remailler(&mut self, cx: i32, cz: i32) {
        for dz in -1..=1 {
            for dx in -1..=1 {
                if self.generee(cx + dx, cz + dz) {
                    self.cases[case(cx + dx, cz + dz)].get_mut().maillee = false;
                }
            }
        }
    }

    /// Seule la colonne (cx, cz) est à remailler (un bloc change d'aspect sans changer de lumière ni d'opacité).
    pub fn a_remailler_seule(&mut self, cx: i32, cz: i32) {
        if self.generee(cx, cz) {
            self.cases[case(cx, cz)].get_mut().maillee = false;
        }
    }

    /// Les blocs changés (posés par le joueur ou par le monde), où qu'ils soient : (x, y, z) et le bloc.
    pub fn blocs_changes(&self) -> impl Iterator<Item = ((i32, i32, i32), u8)> + '_ {
        self.modifications.iter().flat_map(|(&(cx, cz), m)| {
            m.iter().map(move |&(i, b)| {
                let i = i32::from(i);
                ((cx * 16 + (i & 15), i >> 8, cz * 16 + ((i >> 4) & 15)), b)
            })
        })
    }

    /// Toutes les colonnes changées et leurs blocs changés.
    pub fn modifications(&self) -> impl Iterator<Item = ((i32, i32), &[(u16, u8)])> + '_ {
        self.modifications.iter().map(|(&c, m)| (c, m.as_slice()))
    }

    /// Nombre de modifications gardées.
    pub fn nombre_modifications(&self) -> usize {
        self.modifications.values().map(Vec::len).sum()
    }
}
