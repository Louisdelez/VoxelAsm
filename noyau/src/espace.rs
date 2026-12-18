//! Espace mémoire d'un processus : ses propres tables des pages pour la moitié basse de l'espace d'adressage
//! (celle des programmes) ; la moitié haute, celle du noyau, est la même partout (les 256 entrées hautes de la
//! PML4 du noyau existent toutes dès le démarrage et sont recopiées).
//!
//! Le noyau ne lit ni n'écrit jamais la mémoire d'un programme directement : [`Espace::lire`] et
//! [`Espace::ecrire`] passent par ses tables (page présente, accessible au programme, inscriptible s'il le faut)
//! et par la carte directe, sous le verrou de l'espace. Une adresse fausse donnée par un programme est donc une
//! erreur rendue au programme, jamais une faute du noyau.

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use appels::FIN_UTILISATEUR;

use crate::memoire::{self, ADRESSE, ECRITURE, NX, PAGE, PRESENT};
use crate::taches::Exclusif;
use crate::{apic, coeurs, cpu, interruptions};

/// Page accessible au programme.
pub const PROGRAMME: u64 = 1 << 2;

/// Où [`Espace::reserver`] place les zones demandées par le programme (mémoire, piles des fils, partages).
const DEBUT_ZONES: u64 = 0x1000_0000_0000;
const FIN_ZONES: u64 = 0x7000_0000_0000;

/// Mémoire partageable entre processus : ses cadres sont rendus quand plus personne ne la tient.
pub struct Partage {
    pub cadres: Vec<u64>,
}

impl Partage {
    pub fn new(pages: u64) -> Option<Arc<Partage>> {
        let mut cadres = Vec::new();
        for _ in 0..pages {
            match memoire::cadre() {
                Some(c) => cadres.push(c),
                None => {
                    for c in cadres {
                        memoire::liberer_cadre(c);
                    }
                    return None;
                }
            }
        }
        Some(Arc::new(Partage { cadres }))
    }
}

impl Drop for Partage {
    fn drop(&mut self) {
        for &c in &self.cadres {
            memoire::liberer_cadre(c);
        }
    }
}

struct Zone {
    pages: u64,
    /// `None` : cadres propres à ce processus, rendus avec la zone.
    partage: Option<Arc<Partage>>,
}

struct Carte {
    zones: BTreeMap<u64, Zone>,
    prochaine: u64,
}

pub struct Espace {
    /// Adresse physique de la PML4.
    pub racine: u64,
    carte: Exclusif<Carte>,
    pub pages: AtomicU64,
}

/// Espaces créés et rendus depuis le démarrage (pour vérifier que rien ne fuit).
static CREES: AtomicU64 = AtomicU64::new(0);
static RENDUS: AtomicU64 = AtomicU64::new(0);

/// (espaces créés, espaces rendus)
pub fn bilan() -> (u64, u64) {
    (CREES.load(Ordering::Relaxed), RENDUS.load(Ordering::Relaxed))
}

fn table(phys: u64) -> *mut u64 {
    memoire::ptr::<u64>(phys)
}

impl Espace {
    pub fn new() -> Option<Arc<Espace>> {
        let racine = memoire::cadre()?;
        let noyau = memoire::tables();
        for i in 256..512 {
            unsafe { *table(racine).add(i) = *table(noyau).add(i) };
        }
        CREES.fetch_add(1, Ordering::Relaxed);
        Some(Arc::new(Espace {
            racine,
            carte: Exclusif::new(Carte { zones: BTreeMap::new(), prochaine: DEBUT_ZONES }),
            pages: AtomicU64::new(0),
        }))
    }

    /// Entrée de la page de 4 Kio de `v` (tables créées au besoin).
    fn entree(&self, v: u64, creer: bool) -> Option<*mut u64> {
        let mut t = self.racine;
        for niveau in (2..=4).rev() {
            let e = unsafe { table(t).add(((v >> (12 + 9 * (niveau - 1))) & 511) as usize) };
            let valeur = unsafe { *e };
            if valeur & PRESENT == 0 {
                if !creer {
                    return None;
                }
                let n = memoire::cadre()?;
                unsafe { *e = n | PRESENT | ECRITURE | PROGRAMME };
                t = n;
            } else {
                t = valeur & ADRESSE;
            }
        }
        Some(unsafe { table(t).add(((v >> 12) & 511) as usize) })
    }

    /// Projette `pages` pages à `v` (fixée par le programme chargé, ou choisie par [`Espace::reserver`]) :
    /// cadres neufs, ou ceux d'une mémoire partagée.
    fn projeter_dans(&self, c: &mut Carte, v: u64, pages: u64, drapeaux: u64, partage: Option<Arc<Partage>>) -> Option<()> {
        for k in 0..pages {
            let a = v + k * PAGE;
            let cadre = match &partage {
                Some(p) => p.cadres[k as usize],
                None => memoire::cadre()?,
            };
            let Some(e) = self.entree(a, true) else {
                if partage.is_none() {
                    memoire::liberer_cadre(cadre);
                }
                return None;
            };
            unsafe { *e = cadre | PRESENT | PROGRAMME | drapeaux };
        }
        if partage.is_none() {
            self.pages.fetch_add(pages, Ordering::Relaxed);
        }
        c.zones.insert(v, Zone { pages, partage });
        Some(())
    }

    /// Zone à une adresse fixe (segments d'un programme, pile du fil principal). Les pages déjà là (deux segments
    /// qui se partagent une page) gagnent les droits demandés.
    pub fn projeter_fixe(&self, v: u64, pages: u64, ecriture: bool, execution: bool) -> Option<()> {
        if v % PAGE != 0 || v < PAGE || v.checked_add(pages * PAGE)? > FIN_UTILISATEUR {
            return None;
        }
        let mut c = self.carte.prendre();
        let mut k = 0;
        while k < pages {
            let a = v + k * PAGE;
            if let Some(e) = self.entree(a, false).filter(|&e| unsafe { *e } & PRESENT != 0) {
                unsafe {
                    if ecriture {
                        *e |= ECRITURE;
                    }
                    if execution {
                        *e &= !NX;
                    }
                }
                k += 1;
                continue;
            }
            // Pages libres qui se suivent : une zone.
            let mut n = 1;
            while k + n < pages && self.entree(a + n * PAGE, false).is_none_or(|e| unsafe { *e } & PRESENT == 0) {
                n += 1;
            }
            let d = if ecriture { ECRITURE } else { 0 } | if execution { 0 } else { NX };
            self.projeter_dans(&mut c, a, n, d, None)?;
            k += n;
        }
        Some(())
    }

    /// Zone neuve, choisie par le noyau (une page de garde libre après chaque zone) ; rend son adresse.
    pub fn reserver(&self, pages: u64, partage: Option<Arc<Partage>>) -> Option<u64> {
        if pages == 0 || pages > (1 << 24) {
            return None;
        }
        let mut c = self.carte.prendre();
        let v = c.prochaine;
        if v + (pages + 1) * PAGE > FIN_ZONES {
            return None;
        }
        c.prochaine = v + (pages + 1) * PAGE;
        self.projeter_dans(&mut c, v, pages, ECRITURE | NX, partage)?;
        Some(v)
    }

    /// Une copie de cet espace (`fork` des programmes Linux) : chaque page propre est recopiée dans un cadre
    /// neuf, avec les mêmes droits ; une mémoire partagée reste partagée.
    pub fn copier(&self) -> Option<Arc<Espace>> {
        let copie = Espace::new()?;
        let c = self.carte.prendre();
        let mut d = copie.carte.prendre();
        d.prochaine = c.prochaine;
        for (&v, z) in &c.zones {
            // La zone d'abord : si la mémoire manque en route, la copie rend ce qu'elle a déjà pris.
            d.zones.insert(v, Zone { pages: z.pages, partage: z.partage.clone() });
            if z.partage.is_none() {
                copie.pages.fetch_add(z.pages, Ordering::Relaxed);
            }
            for k in 0..z.pages {
                let a = v + k * PAGE;
                let Some(e) = self.entree(a, false) else { continue };
                let valeur = unsafe { *e };
                if valeur & PRESENT == 0 {
                    continue;
                }
                let cadre = match &z.partage {
                    Some(p) => p.cadres[k as usize],
                    None => {
                        let n = memoire::cadre()?;
                        unsafe { core::ptr::copy_nonoverlapping(memoire::ptr::<u8>(valeur & ADRESSE), memoire::ptr::<u8>(n), PAGE as usize) };
                        n
                    }
                };
                let Some(f) = copie.entree(a, true) else {
                    if z.partage.is_none() {
                        memoire::liberer_cadre(cadre);
                    }
                    return None;
                };
                unsafe { *f = cadre | (valeur & !ADRESSE) };
            }
        }
        drop(d);
        Some(copie)
    }

    /// Le nombre de pages de la zone qui commence à `v`, s'il y en a une.
    pub fn zone(&self, v: u64) -> Option<u64> {
        self.carte.prendre().zones.get(&v).map(|z| z.pages)
    }

    /// Retire la zone qui commence à `v` (de `pages` pages).
    pub fn retirer(&self, v: u64, pages: u64) -> bool {
        let mut c = self.carte.prendre();
        if c.zones.get(&v).is_none_or(|z| z.pages != pages) {
            return false;
        }
        let z = c.zones.remove(&v).unwrap();
        let mut cadres = Vec::new();
        for k in 0..pages {
            if let Some(e) = self.entree(v + k * PAGE, false) {
                let valeur = unsafe { *e };
                if valeur & PRESENT != 0 {
                    unsafe { *e = 0 };
                    cadres.push(valeur & ADRESSE);
                }
            }
        }
        invalider_partout(v, pages);
        if z.partage.is_none() {
            for c in cadres {
                memoire::liberer_cadre(c);
            }
            self.pages.fetch_sub(pages, Ordering::Relaxed);
        }
        true
    }

    /// Adresse physique de `v`, si la page est accessible au programme (et inscriptible si `ecriture`).
    fn physique(&self, v: u64, ecriture: bool) -> Option<u64> {
        if v >= FIN_UTILISATEUR {
            return None;
        }
        let e = unsafe { *self.entree(v, false)? };
        let voulu = PRESENT | PROGRAMME | if ecriture { ECRITURE } else { 0 };
        (e & voulu == voulu).then_some((e & ADRESSE) + (v & (PAGE - 1)))
    }

    fn parcourir(&self, v: u64, n: usize, ecriture: bool, mut f: impl FnMut(*mut u8, usize, usize)) -> bool {
        if v.checked_add(n as u64).is_none_or(|fin| fin > FIN_UTILISATEUR) {
            return false;
        }
        let _c = self.carte.prendre();
        // D'abord tout vérifier : rien n'est fait à moitié.
        let mut fait = 0;
        while fait < n {
            let a = v + fait as u64;
            if self.physique(a, ecriture).is_none() {
                return false;
            }
            fait += (PAGE - (a & (PAGE - 1))) as usize;
        }
        let mut fait = 0;
        while fait < n {
            let a = v + fait as u64;
            let morceau = ((PAGE - (a & (PAGE - 1))) as usize).min(n - fait);
            f(memoire::ptr::<u8>(self.physique(a, ecriture).unwrap()), fait, morceau);
            fait += morceau;
        }
        true
    }

    /// Copie la mémoire du programme à `v` dans `dest`.
    pub fn lire(&self, v: u64, dest: &mut [u8]) -> bool {
        let p = dest.as_mut_ptr();
        self.parcourir(v, dest.len(), false, |src, d, n| unsafe { core::ptr::copy_nonoverlapping(src, p.add(d), n) })
    }

    /// Copie `src` dans la mémoire du programme à `v`.
    pub fn ecrire(&self, v: u64, src: &[u8]) -> bool {
        self.parcourir(v, src.len(), true, |dest, d, n| unsafe { core::ptr::copy_nonoverlapping(src.as_ptr().add(d), dest, n) })
    }

    /// Copie `src` à `v` même dans une page en lecture seule pour le programme (chargement de ses segments).
    pub fn ecrire_charge(&self, v: u64, src: &[u8]) -> bool {
        self.parcourir(v, src.len(), false, |dest, d, n| unsafe { core::ptr::copy_nonoverlapping(src.as_ptr().add(d), dest, n) })
    }

    pub fn lire_u32(&self, v: u64) -> Option<u32> {
        let mut b = [0; 4];
        self.lire(v, &mut b).then(|| u32::from_le_bytes(b))
    }

    /// Adresse physique d'un mot de 32 bits aligné (attentes sur une adresse).
    pub fn mot(&self, v: u64) -> Option<u64> {
        if v % 4 != 0 {
            return None;
        }
        let _c = self.carte.prendre();
        self.physique(v, false)
    }
}

impl Drop for Espace {
    fn drop(&mut self) {
        // Plus aucun fil ne tourne dans cet espace (le dernier est parti, son cœur a changé de tables).
        let c = self.carte.get_mut();
        let zones = core::mem::take(&mut c.zones);
        for (v, z) in zones {
            if z.partage.is_none() {
                for k in 0..z.pages {
                    if let Some(e) = self.entree(v + k * PAGE, false) {
                        let valeur = unsafe { *e };
                        if valeur & PRESENT != 0 {
                            memoire::liberer_cadre(valeur & ADRESSE);
                        }
                    }
                }
            }
        }
        // Les tables de la moitié basse, puis la PML4.
        fn liberer(t: u64, niveau: u32) {
            if niveau > 1 {
                for i in 0..512 {
                    let e = unsafe { *table(t).add(i) };
                    if e & PRESENT != 0 {
                        liberer(e & ADRESSE, niveau - 1);
                    }
                }
            }
            memoire::liberer_cadre(t);
        }
        for i in 0..256 {
            let e = unsafe { *table(self.racine).add(i) };
            if e & PRESENT != 0 {
                liberer(e & ADRESSE, 3);
            }
        }
        memoire::liberer_cadre(self.racine);
        RENDUS.fetch_add(1, Ordering::Relaxed);
    }
}

// --- Invalidation des traductions sur les autres cœurs ----------------------------------------------------------

static INVALIDATION: Exclusif<()> = Exclusif::new(());
static REPONSES: AtomicUsize = AtomicUsize::new(0);

/// Les traductions de `[v, v + pages)` ne doivent plus servir nulle part : ce cœur les oublie, et les autres
/// (où un autre fil du même processus peut tourner) rechargent leurs tables ; on attend qu'ils l'aient fait.
fn invalider_partout(v: u64, pages: u64) {
    for k in 0..pages.min(64) {
        cpu::invalider_page(v + k * PAGE);
    }
    if pages > 64 {
        unsafe { core::arch::asm!("mov {0}, cr3", "mov cr3, {0}", out(reg) _, options(nostack)) };
    }
    let autres = coeurs::nombre() - 1;
    if autres == 0 {
        return;
    }
    let _g = INVALIDATION.prendre();
    let interruptions = cpu::interruptions_permises();
    cpu::permettre_interruptions();
    REPONSES.store(0, Ordering::Release);
    apic::envoyer_aux_autres(u32::from(interruptions::VECTEUR_INVALIDER));
    while REPONSES.load(Ordering::Acquire) < autres {
        core::hint::spin_loop();
    }
    if !interruptions {
        cpu::couper_interruptions();
    }
}

/// Gestionnaire de `VECTEUR_INVALIDER` : recharge les tables (oublie les traductions des programmes).
pub fn invalider(_: &mut interruptions::Cadre) {
    unsafe { core::arch::asm!("mov {0}, cr3", "mov cr3, {0}", out(reg) _, options(nostack)) };
    REPONSES.fetch_add(1, Ordering::AcqRel);
    apic::fin();
}
