//! L'ordonnanceur : des tâches du noyau, chacune avec sa pile, réparties sur tous les cœurs et reprises de
//! force à chaque tranche de temps (préemption par la minuterie de l'APIC, `FREQUENCE` fois par seconde).
//!
//! Une seule file des tâches prêtes, partagée par les cœurs. Chaque cœur a une tâche d'attente (qui arrête le
//! cœur jusqu'à la prochaine interruption) quand il n'y a rien à faire. Une tâche quittée n'est remise dans la
//! file qu'une fois le changement de pile terminé ([`terminer_changement`]) : un autre cœur ne peut donc pas la
//! reprendre pendant qu'elle tourne encore ici.
//!
//! Les fils des programmes sont des tâches comme les autres, rattachées à leur processus : en passant à l'une
//! d'elles, le cœur charge l'espace mémoire du processus (CR3), sa pile du noyau (TSS), ses registres de calcul
//! flottant (`fxsave`/`fxrstor` : le noyau, lui, n'en utilise pas) et sa base FS.

extern crate alloc;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::naked_asm;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering};

use crate::coeurs::{self, Coeur};
use crate::interruptions::Cadre;
use crate::verrou::Verrou;
use crate::espace::Espace;
use crate::processus::Processus;
use crate::{apic, cpu, horloge, memoire};

/// Tics de la minuterie par seconde, et tics par tranche de temps.
pub const FREQUENCE: u64 = 1000;
const TRANCHE: u32 = 4;
const PAGES_PILE: u64 = 16;
/// Pile des tâches du monde : 256 Kio.
const PAGES_PILE_MONDE: u64 = 64;

const PRETE: u8 = 0;
const EN_COURS: u8 = 1;
const FINIE: u8 = 2;

#[repr(C)]
pub struct Tache {
    rsp: u64,
    pub id: u64,
    pub nom: &'static str,
    etat: AtomicU8,
    reveil: AtomicU64,
    /// Signal attendu (et sa valeur au début de l'attente) : la tâche repart quand il change.
    signal: AtomicPtr<AtomicU64>,
    signal_vu: AtomicU64,
    pub coeur: AtomicU32,
    /// Le seul cœur où elle peut tourner (`u32::MAX` : n'importe lequel).
    fixe: AtomicU32,
    pile: Option<(u64, u64)>,
    entree: Option<(fn(usize), usize)>,
    /// Fil d'un programme : son processus, son espace mémoire, ses registres flottants, sa base FS, les signaux
    /// en cours de traitement.
    pub processus: Option<Arc<Processus>>,
    pub espace: Option<Arc<Espace>>,
    fpu: *mut Fpu,
    pub fs: AtomicU64,
    /// Programmes Linux : l'adresse d'un mot mis à zéro (et réveillé) à la fin du fil (`set_tid_address`,
    /// `CLONE_CHILD_CLEARTID`).
    pub fin_tid: AtomicU64,
    pub masque: AtomicU32,
    /// Programmes Linux : les signaux bloqués de ce fil (bit `s - 1`).
    pub masque_linux: AtomicU64,
    /// Le masque à garder dans le cadre du prochain signal (`rt_sigsuspend`), `u64::MAX` : aucun.
    pub masque_rendu: AtomicU64,
    /// Programmes Linux : l'appel système interrompu (numéro + 1) qu'un signal peut faire refaire, 0 : aucun.
    pub relance: AtomicU64,
    /// La fin (ns) du sommeil interrompu que cet appel reprendra, 0 : aucun.
    pub sommeil: AtomicU64,
}

/// Registres x87 et SSE (`fxsave`), à leur état de départ.
#[repr(C, align(16))]
struct Fpu([u8; 512]);

impl Fpu {
    fn neuf() -> Box<Fpu> {
        let mut f = Box::new(Fpu([0; 512]));
        f.0[0..2].copy_from_slice(&0x037Fu16.to_le_bytes()); // x87 : toutes exceptions masquées, double précision étendue
        f.0[24..28].copy_from_slice(&0x1F80u32.to_le_bytes()); // MXCSR : toutes exceptions masquées
        f
    }
}

impl Tache {
    /// Nom à montrer : celui du programme pour ses fils.
    pub fn nom_affiche(&self) -> &str {
        self.processus.as_ref().map_or(self.nom, |p| p.nom.as_str())
    }
}

impl Drop for Tache {
    fn drop(&mut self) {
        if !self.fpu.is_null() {
            drop(unsafe { Box::from_raw(self.fpu) });
        }
    }
}

struct P(*mut Tache);
unsafe impl Send for P {}

static FILE: Verrou<VecDeque<P>> = Verrou::new(VecDeque::new());
static PROCHAIN_ID: AtomicU64 = AtomicU64::new(1);
static VIVANTES: AtomicU64 = AtomicU64::new(0);
/// Un signal a été donné : un cœur qui dort et que l'interruption réveille, ou au prochain tic les autres, regardent
/// si une tâche qui attendait peut repartir.
static REVEIL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn nouvelle(nom: &'static str, pile: Option<(u64, u64)>, entree: Option<(fn(usize), usize)>) -> *mut Tache {
    VIVANTES.fetch_add(1, Ordering::Relaxed);
    Box::into_raw(Box::new(Tache {
        rsp: 0,
        id: PROCHAIN_ID.fetch_add(1, Ordering::Relaxed),
        nom,
        etat: AtomicU8::new(PRETE),
        reveil: AtomicU64::new(0),
        signal: AtomicPtr::new(null_mut()),
        signal_vu: AtomicU64::new(0),
        coeur: AtomicU32::new(0),
        fixe: AtomicU32::new(u32::MAX),
        pile,
        entree,
        processus: None,
        espace: None,
        fpu: null_mut(),
        fs: AtomicU64::new(0),
        fin_tid: AtomicU64::new(0),
        masque: AtomicU32::new(0),
        masque_linux: AtomicU64::new(0),
        masque_rendu: AtomicU64::new(u64::MAX),
        relance: AtomicU64::new(0),
        sommeil: AtomicU64::new(0),
    }))
}

/// Pile neuve préparée pour que le premier passage par [`changer`] « revienne » dans [`debut_tache`].
fn pile_neuve(t: *mut Tache, pages: u64) -> (u64, u64) {
    let (bas, haut) = memoire::nouvelle_pile(pages).expect("plus de mémoire pour une pile");
    let sommet = haut - 8; // aligné comme après un `call`
    let rsp = sommet - 7 * 8;
    unsafe {
        let p = rsp as *mut u64;
        for i in 0..6 {
            *p.add(i) = 0; // r15, r14, r13, r12, rbx, rbp
        }
        *p.add(6) = (debut_tache as extern "sysv64" fn() -> !) as usize as u64;
        (*t).rsp = rsp;
    }
    (bas, pages)
}

/// Fait du fil qui tourne sur le cœur `c` une tâche : sa tâche d'attente (`attente`), ou une tâche ordinaire,
/// auquel cas le cœur reçoit en plus une tâche d'attente neuve.
pub fn adopter(c: &Coeur, nom: &'static str, attente: bool) {
    let t = nouvelle(nom, None, None);
    unsafe {
        (*t).etat.store(EN_COURS, Ordering::Relaxed);
        (*t).coeur.store(c.index, Ordering::Relaxed);
    }
    c.tache.store(t, Ordering::Release);
    if attente {
        c.attente.store(t, Ordering::Release);
    } else {
        let a = nouvelle("attente", None, Some((|_| attendre(), 0)));
        let pile = pile_neuve(a, PAGES_PILE);
        unsafe { (*a).pile = Some(pile) };
        c.attente.store(a, Ordering::Release);
    }
}

/// Lance une tâche ; rend son numéro.
pub fn lancer(nom: &'static str, f: fn(usize), arg: usize) -> u64 {
    let t = nouvelle(nom, None, Some((f, arg)));
    let pile = pile_neuve(t, PAGES_PILE);
    unsafe { (*t).pile = Some(pile) };
    let id = unsafe { (*t).id };
    FILE.prendre().push_back(P(t));
    id
}

/// Lance un fil du processus `p` : il entrera dans le programme en `entree(a, b, c)` avec la pile `pile`. Rend
/// son numéro.
pub fn lancer_fil(p: Arc<Processus>, espace: Arc<Espace>, entree: u64, pile: u64, args: [u64; 3]) -> u64 {
    let depart = Box::into_raw(Box::new((entree, pile, args)));
    let t = nouvelle("programme", None, Some((debut_fil, depart as usize)));
    let pile_noyau = pile_neuve(t, PAGES_PILE);
    unsafe {
        (*t).pile = Some(pile_noyau);
        (*t).processus = Some(p);
        (*t).espace = Some(espace);
        (*t).fpu = Box::into_raw(Fpu::neuf());
    }
    let id = unsafe { (*t).id };
    FILE.prendre().push_back(P(t));
    id
}

/// Lance un fil du processus `p` qui entre dans le programme avec les registres `cadre` (le fil d'un `clone` de
/// Linux), sa base FS et son adresse de fin ; son numéro est écrit aux adresses `tids` (32 bits) avant son
/// départ. Rend son numéro.
pub fn lancer_fil_cadre(p: Arc<Processus>, espace: Arc<Espace>, cadre: Cadre, fs: u64, fin_tid: u64, tids: &[u64], masque: u64) -> u64 {
    let depart = Box::into_raw(Box::new(cadre));
    let t = nouvelle("programme", None, Some((debut_fil_cadre, depart as usize)));
    let id = unsafe { (*t).id };
    for &a in tids {
        espace.ecrire(a, &(id as u32).to_le_bytes());
    }
    let pile_noyau = pile_neuve(t, PAGES_PILE);
    unsafe {
        (*t).pile = Some(pile_noyau);
        (*t).processus = Some(p);
        (*t).espace = Some(espace);
        (*t).fpu = Box::into_raw(Fpu::neuf());
        (*t).fs.store(fs, Ordering::Relaxed);
        (*t).fin_tid.store(fin_tid, Ordering::Relaxed);
        (*t).masque_linux.store(masque, Ordering::Relaxed);
    }
    FILE.prendre().push_back(P(t));
    id
}

fn debut_fil_cadre(depart: usize) {
    let cadre = *unsafe { Box::from_raw(depart as *mut Cadre) };
    // La base FS du fil n'est chargée qu'au changement de tâche : celle-ci vient d'y passer.
    unsafe { cpu::ecrire_msr(cpu::MSR_FS_BASE, courante().fs.load(Ordering::Relaxed)) };
    unsafe { crate::interruptions::entrer_cadre(&raw const cadre) }
}

/// Lance une tâche du moteur du monde : comme une tâche du noyau, mais ses registres x87 et SSE sont sauvés à
/// chaque changement (le moteur est compilé avec SSE), et sa pile est plus grande. Rend son numéro.
pub fn lancer_monde(f: extern "sysv64" fn(usize), arg: usize) -> u64 {
    let depart = Box::into_raw(Box::new((f, arg)));
    let t = nouvelle("monde", None, Some((debut_monde, depart as usize)));
    let pile = pile_neuve(t, PAGES_PILE_MONDE);
    unsafe {
        (*t).pile = Some(pile);
        (*t).fpu = Box::into_raw(Fpu::neuf());
    }
    let id = unsafe { (*t).id };
    FILE.prendre().push_back(P(t));
    id
}

/// La tâche courante ne tournera plus que sur le cœur `coeur`, et y va (un processeur virtuel : l'état de
/// virtualisation et les traductions mises en cache restent sur un cœur). Rend le cœur.
pub fn fixer_sur(coeur: u32) -> u32 {
    // Lue sur n'importe quel cœur, la tâche courante est celle-ci.
    let t = coeurs::courant().tache.load(Ordering::Relaxed);
    unsafe { (*t).fixe.store(coeur, Ordering::Relaxed) };
    // Les autres cœurs ne la reprennent plus : céder la laisse partir sur le sien.
    while coeurs::courant().index != coeur {
        ceder();
    }
    coeur
}

/// Lance une tâche du noyau dont les registres x87 et SSE sont sauvés à chaque changement : celle d'un
/// processeur virtuel (le système invité s'en sert ; le noyau, lui, n'y touche pas). Rend son numéro.
pub fn lancer_flottant(nom: &'static str, f: fn(usize), arg: usize) -> u64 {
    let t = nouvelle(nom, None, Some((f, arg)));
    let pile = pile_neuve(t, PAGES_PILE);
    unsafe {
        (*t).pile = Some(pile);
        (*t).fpu = Box::into_raw(Fpu::neuf());
    }
    let id = unsafe { (*t).id };
    FILE.prendre().push_back(P(t));
    id
}

fn debut_monde(depart: usize) {
    let (f, arg) = *unsafe { Box::from_raw(depart as *mut (extern "sysv64" fn(usize), usize)) };
    f(arg);
}

fn debut_fil(depart: usize) {
    let (entree, pile, [a, b, c]) = *unsafe { Box::from_raw(depart as *mut (u64, u64, [u64; 3])) };
    unsafe { crate::interruptions::entrer_programme(entree, pile, a, b, c) }
}

/// Fin de la tâche qui appelle (depuis n'importe où : appel système, interruption).
pub fn finir() -> ! {
    cpu::couper_interruptions();
    courante().etat.store(FINIE, Ordering::Relaxed);
    planifier();
    unreachable!("tâche finie reprise");
}

/// Nombre de tâches existantes (tâches d'attente comprises).
pub fn nombre() -> u64 {
    VIVANTES.load(Ordering::Relaxed)
}

/// La tâche en cours sur ce cœur.
pub fn courante() -> &'static Tache {
    // Une seule lecture relative à GS : une interruption qui déplacerait la tâche sur un autre cœur entre la
    // lecture du cœur et celle de sa tâche rendrait la tâche de l'ancien cœur.
    unsafe { &*coeurs::tache_courante() }
}

/// Laisse la place à une autre tâche prête, s'il y en a.
pub fn ceder() {
    let interruptions = cpu::interruptions_permises();
    cpu::couper_interruptions();
    planifier();
    if interruptions {
        cpu::permettre_interruptions();
    }
}

/// Dort au moins `ms` millisecondes.
pub fn dormir_ms(ms: u64) {
    dormir_ns(ms * 1_000_000);
}

/// Dort au moins `ns` nanosecondes (réveil au tic de la minuterie qui suit : 1 ms près).
pub fn dormir_ns(ns: u64) {
    let t = courante();
    t.reveil.store(horloge::ns() + ns, Ordering::Relaxed);
    ceder();
    t.reveil.store(0, Ordering::Relaxed);
}

/// Un signal qu'une tâche peut attendre (fin d'une commande d'un disque, événement d'un contrôleur…) :
/// un compteur que [`Signal::signaler`] avance, depuis une interruption ou une autre tâche.
pub struct Signal(AtomicU64);

impl Signal {
    pub const fn new() -> Signal {
        Signal(AtomicU64::new(0))
    }

    pub fn signaler(&self) {
        self.0.fetch_add(1, Ordering::Release);
        REVEIL.store(true, Ordering::Release);
    }

    /// Comme [`Signal::attendre_que`], mais si le périphérique n'a pas d'interruption (`sonder`), la condition est
    /// vérifiée en boucle en laissant passer les autres tâches.
    pub fn attendre_ou_sonder(&self, sonder: bool, delai_ms: u64, mut condition: impl FnMut() -> bool) -> bool {
        if !sonder {
            return self.attendre_que(delai_ms, condition);
        }
        let fin = horloge::ns().saturating_add(delai_ms.saturating_mul(1_000_000));
        loop {
            if condition() {
                return true;
            }
            if horloge::ns() >= fin {
                return false;
            }
            ceder();
        }
    }

    /// Attend que `condition` soit vraie (vérifiée à chaque signal), au plus `delai_ms` ; rend la condition.
    pub fn attendre_que(&self, delai_ms: u64, mut condition: impl FnMut() -> bool) -> bool {
        let fin = horloge::ns().saturating_add(delai_ms.saturating_mul(1_000_000));
        loop {
            let vu = self.0.load(Ordering::Acquire);
            if condition() {
                return true;
            }
            if horloge::ns() >= fin {
                return false;
            }
            let t = courante();
            t.signal_vu.store(vu, Ordering::Relaxed);
            t.signal.store((&raw const self.0).cast_mut(), Ordering::Release);
            t.reveil.store(fin, Ordering::Relaxed);
            ceder();
            t.signal.store(null_mut(), Ordering::Relaxed);
            t.reveil.store(0, Ordering::Relaxed);
        }
    }
}

/// Verrou pour les tâches : qui le trouve pris attend (sans tourner) qu'il se libère. Pour ce qui dure (une
/// commande d'un disque…) ; jamais dans une interruption.
pub struct Exclusif<T> {
    pris: core::sync::atomic::AtomicBool,
    signal: Signal,
    valeur: core::cell::UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Exclusif<T> {}
unsafe impl<T: Send> Send for Exclusif<T> {}

pub struct GardeExclusive<'a, T> {
    e: &'a Exclusif<T>,
}

impl<T> Exclusif<T> {
    pub const fn new(v: T) -> Self {
        Exclusif { pris: core::sync::atomic::AtomicBool::new(false), signal: Signal::new(), valeur: core::cell::UnsafeCell::new(v) }
    }

    /// Accès direct quand on tient seul la valeur (destruction).
    pub fn get_mut(&mut self) -> &mut T {
        self.valeur.get_mut()
    }

    pub fn prendre(&self) -> GardeExclusive<'_, T> {
        loop {
            if !self.pris.swap(true, Ordering::Acquire) {
                return GardeExclusive { e: self };
            }
            self.signal.attendre_que(u64::MAX, || !self.pris.load(Ordering::Relaxed));
        }
    }
}

impl<T> core::ops::Deref for GardeExclusive<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.e.valeur.get() }
    }
}

impl<T> core::ops::DerefMut for GardeExclusive<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.e.valeur.get() }
    }
}

impl<T> Drop for GardeExclusive<'_, T> {
    fn drop(&mut self) {
        self.e.pris.store(false, Ordering::Release);
        self.e.signal.signaler();
    }
}

fn attendait(t: &Tache) -> bool {
    t.reveil.load(Ordering::Relaxed) != 0 || !t.signal.load(Ordering::Relaxed).is_null()
}

/// Une tâche peut repartir : son heure de réveil est passée, ou le signal qu'elle attend a changé.
fn prete(t: &Tache, maintenant: u64) -> bool {
    let fixe = t.fixe.load(Ordering::Relaxed);
    if fixe != u32::MAX && fixe != coeurs::courant().index {
        return false;
    }
    if t.reveil.load(Ordering::Relaxed) <= maintenant {
        return true;
    }
    let s = t.signal.load(Ordering::Acquire);
    !s.is_null() && unsafe { (*s).load(Ordering::Acquire) } != t.signal_vu.load(Ordering::Relaxed)
}

/// Tâche d'attente : arrête le cœur jusqu'à la prochaine interruption. Si elle a donné un signal (un disque ou une
/// carte réseau a fini), la tâche qui l'attendait repart tout de suite, sans attendre le tic suivant.
pub fn attendre() -> ! {
    loop {
        // Interruptions coupées entre ce regard et l'arrêt (`sti` ne les permet qu'après `hlt`) : un signal donné
        // entre les deux réveille le cœur.
        cpu::couper_interruptions();
        if REVEIL.load(Ordering::Relaxed) && REVEIL.swap(false, Ordering::Acquire) {
            planifier();
            cpu::permettre_interruptions();
        } else {
            unsafe { core::arch::asm!("sti", "hlt", options(nomem, nostack)) };
        }
    }
}

/// Interruption de la minuterie de l'APIC (enregistrée sur `VECTEUR_HORLOGE`).
pub fn tic(_cadre: &mut Cadre) {
    apic::fin();
    let c = coeurs::courant();
    if c.tics.fetch_add(1, Ordering::Relaxed) % (5 * FREQUENCE) == 0 && c.index == 0 {
        mesurer_charge();
    }
    let tranche = c.tranche.fetch_add(1, Ordering::Relaxed) + 1;
    let reveil = REVEIL.load(Ordering::Relaxed) && REVEIL.swap(false, Ordering::Acquire);
    if tranche >= TRANCHE || reveil || c.tache.load(Ordering::Relaxed) == c.attente.load(Ordering::Relaxed) {
        planifier();
    }
}

/// Le temps passé depuis le dernier compte va à la tâche en cours (à son programme, si c'en est un).
fn compter(c: &Coeur, t: *mut Tache, repos: bool, maintenant: u64) {
    let avant = c.compte.swap(maintenant, Ordering::Relaxed);
    let duree = if avant == 0 { 0 } else { maintenant.saturating_sub(avant) };
    if repos {
        c.repos.fetch_add(duree, Ordering::Relaxed);
    } else if let Some(p) = unsafe { &(*t).processus } {
        p.temps.fetch_add(duree, Ordering::Relaxed);
        c.temps_programmes.fetch_add(duree, Ordering::Relaxed);
    } else {
        c.temps_systeme.fetch_add(duree, Ordering::Relaxed);
    }
}

/// La charge moyenne sur 1, 5 et 15 minutes (en 2048es, comme Linux) : tâches en cours ou prêtes, regardées
/// toutes les 5 secondes.
pub static CHARGE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn mesurer_charge() {
    let pretes = FILE.prendre().iter().filter(|t| !attendait(unsafe { &*t.0 })).count() as u64;
    let en_cours = (0..coeurs::nombre())
        .filter_map(coeurs::coeur)
        .filter(|c| c.tache.load(Ordering::Relaxed) != c.attente.load(Ordering::Relaxed))
        .count() as u64;
    for (x, e) in CHARGE.iter().zip([1884u64, 2014, 2037]) {
        let v = x.load(Ordering::Relaxed);
        x.store((v * e + (pretes + en_cours) * 2048 * (2048 - e)) >> 11, Ordering::Relaxed);
    }
}

/// Combien de fils de chaque programme attendent quelque chose (numéro du processus, une fois par fil).
pub fn en_attente() -> Vec<u64> {
    let mut v = Vec::with_capacity(128);
    v.extend(FILE.prendre().iter().map(|t| unsafe { &*t.0 }).filter(|t| attendait(t)).filter_map(|t| t.processus.as_ref().map(|p| p.pid)));
    v
}

/// Choisit la tâche suivante sur ce cœur et y passe (interruptions coupées).
fn planifier() {
    let c = coeurs::courant();
    let ancienne = c.tache.load(Ordering::Relaxed);
    let attente = c.attente.load(Ordering::Relaxed);
    let maintenant = horloge::ns();
    compter(c, ancienne, ancienne == attente, maintenant);
    let suivante = {
        let mut f = FILE.prendre();
        // D'abord une tâche qui attendait (sommeil, signal) et peut repartir : les tâches qui attendent des
        // entrées-sorties passent avant celles qui calculent.
        f.iter()
            .position(|t| attendait(unsafe { &*t.0 }) && prete(unsafe { &*t.0 }, maintenant))
            .or_else(|| f.iter().position(|t| prete(unsafe { &*t.0 }, maintenant)))
            .and_then(|i| f.remove(i))
            .map(|t| t.0)
    };
    let a = unsafe { &*ancienne };
    let suivante = match suivante {
        Some(t) => t,
        None => {
            let peut_continuer = a.etat.load(Ordering::Relaxed) == EN_COURS && prete(a, maintenant);
            if ancienne == attente || peut_continuer {
                c.tranche.store(0, Ordering::Relaxed);
                return;
            }
            attente
        }
    };
    if ancienne != attente {
        let _ = a.etat.compare_exchange(EN_COURS, PRETE, Ordering::Relaxed, Ordering::Relaxed);
        c.quittee.store(ancienne, Ordering::Relaxed);
    }
    unsafe {
        (*suivante).etat.store(EN_COURS, Ordering::Relaxed);
        (*suivante).coeur.store(c.index, Ordering::Relaxed);
    }
    c.tache.store(suivante, Ordering::Release);
    c.changements.fetch_add(1, Ordering::Relaxed);
    c.tranche.store(0, Ordering::Relaxed);
    unsafe { charger_contexte(c, &*ancienne, &*suivante) };
    unsafe { changer(&raw mut (*ancienne).rsp, (*suivante).rsp) };
    terminer_changement();
}

/// Ce qui change avec la tâche en plus de sa pile : registres flottants, espace mémoire, pile du noyau pour les
/// entrées depuis le programme, base FS.
unsafe fn charger_contexte(c: &Coeur, a: &Tache, s: &Tache) {
    unsafe {
        if !a.fpu.is_null() && a.etat.load(Ordering::Relaxed) != FINIE {
            core::arch::asm!("fxsave64 [{}]", in(reg) a.fpu, options(nostack));
        }
        if !s.fpu.is_null() {
            core::arch::asm!("fxrstor64 [{}]", in(reg) s.fpu, options(nostack, readonly));
        }
    }
    let cr3 = s.espace.as_ref().map_or_else(memoire::tables, |e| e.racine);
    if cpu::cr3() & !0xFFF != cr3 {
        unsafe { core::arch::asm!("mov cr3, {}", in(reg) cr3, options(nostack)) };
    }
    if let Some((bas, pages)) = s.pile {
        c.regler_pile_noyau(bas + pages * memoire::PAGE);
    }
    if !s.fpu.is_null() {
        unsafe { cpu::ecrire_msr(cpu::MSR_FS_BASE, s.fs.load(Ordering::Relaxed)) };
    }
}

/// Après un changement : remet en file la tâche quittée, ou la détruit si elle est finie.
fn terminer_changement() {
    let c = coeurs::courant();
    let q = c.quittee.swap(null_mut(), Ordering::Relaxed);
    if q.is_null() {
        return;
    }
    if unsafe { (*q).etat.load(Ordering::Relaxed) } == FINIE {
        let t = unsafe { Box::from_raw(q) };
        if let Some((bas, pages)) = t.pile {
            memoire::liberer_pile(bas, pages);
        }
        VIVANTES.fetch_sub(1, Ordering::Relaxed);
    } else {
        FILE.prendre().push_back(P(q));
    }
}

extern "sysv64" fn debut_tache() -> ! {
    terminer_changement();
    cpu::permettre_interruptions();
    let (f, arg) = courante().entree.expect("tâche sans point d'entrée");
    f(arg);
    cpu::couper_interruptions();
    courante().etat.store(FINIE, Ordering::Relaxed);
    planifier();
    unreachable!("tâche finie reprise");
}

/// Sauve les registres préservés et la pile de la tâche qui part (`*ancien`), reprend ceux de la suivante.
#[unsafe(naked)]
unsafe extern "sysv64" fn changer(ancien: *mut u64, nouveau: u64) {
    naked_asm!(
        "push rbp", "push rbx", "push r12", "push r13", "push r14", "push r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp",
        "ret",
    );
}
