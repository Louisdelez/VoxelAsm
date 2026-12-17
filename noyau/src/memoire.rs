//! La mémoire : cadres physiques, tables des pages du noyau, projections.
//!
//! Plan de l'espace d'adressage du noyau (la moitié basse reste vide, sauf ce que le firmware doit garder à
//! l'identique : ses services d'exécution, et la page de démarrage des cœurs) :
//!
//! | adresse                  | contenu                                                              |
//! |--------------------------|----------------------------------------------------------------------|
//! | `0xFFFF_8000_0000_0000`  | carte directe : toute la mémoire physique (adresse + `DIRECT`)       |
//! | `0xFFFF_A000_0000_0000`  | tas du noyau (grandit à la demande)                                  |
//! | `0xFFFF_B000_0000_0000`  | piles (une page de garde, non projetée, sous chacune)                |
//! | `0xFFFF_C000_0000_0000`  | projections des périphériques (sans cache, ou écritures combinées)   |
//! | `0xFFFF_FFFF_8000_0000`  | le noyau : code (lecture, exécution), constantes, données            |
//!
//! Les cadres libres sont suivis par une carte de bits (1 = occupé). Le chargeur et ses données (noyau, tables,
//! pile, carte de la mémoire) restent occupés ; la mémoire du firmware est reprise.

use core::sync::atomic::{AtomicU64, Ordering};

use demarrage::{InfosDemarrage, genre};

use crate::cpu;
use crate::verrou::Verrou;

pub const PAGE: u64 = 4096;
pub const DIRECT: u64 = 0xFFFF_8000_0000_0000;
pub const TAS: u64 = 0xFFFF_A000_0000_0000;
pub const PILES: u64 = 0xFFFF_B000_0000_0000;
pub const PROJECTIONS: u64 = 0xFFFF_C000_0000_0000;
/// Code machine produit pendant le jeu (circuits compilés du monde).
pub const CODE: u64 = 0xFFFF_D000_0000_0000;

pub const PRESENT: u64 = 1;
pub const ECRITURE: u64 = 2;
const PWT: u64 = 1 << 3;
const PCD: u64 = 1 << 4;
const GRANDE: u64 = 1 << 7;
pub const GLOBALE: u64 = 1 << 8;
pub const NX: u64 = 1 << 63;
pub const ADRESSE: u64 = 0x000F_FFFF_FFFF_F000;
const MO2: u64 = 2 << 20;
const GIO: u64 = 1 << 30;

/// Type de cache d'une projection (entrées de la PAT réglée par `cpu::regler_coeur`).
#[derive(Clone, Copy)]
pub enum Cache {
    /// Mémoire ordinaire (écriture différée).
    #[allow(dead_code)]
    Normal,
    /// Écritures combinées : l'image de l'écran.
    Combine,
    /// Sans cache : registres des périphériques.
    Aucun,
}

impl Cache {
    fn bits(self) -> u64 {
        match self {
            Cache::Normal => 0,
            Cache::Combine => PWT,
            Cache::Aucun => PWT | PCD,
        }
    }
}

/// Décalage entre adresse physique et adresse virtuelle : 0 tant que le noyau tourne sur les tables du chargeur
/// (vue à l'identique), `DIRECT` ensuite.
static DECALAGE: AtomicU64 = AtomicU64::new(0);

/// Adresse virtuelle d'une adresse physique (par la carte directe).
pub fn virt(phys: u64) -> u64 {
    phys + DECALAGE.load(Ordering::Relaxed)
}

pub fn ptr<T>(phys: u64) -> *mut T {
    virt(phys) as *mut T
}

// ---------------------------------------------------------------------------------------------------------------
// Cadres physiques

struct Cadres {
    carte: u64,
    nb: u64,
    libres: u64,
    total: u64,
    curseur: u64,
}

impl Cadres {
    fn mot(&self, cadre: u64) -> *mut u64 {
        ptr::<u64>(self.carte + cadre / 64 * 8)
    }

    fn occupe(&self, cadre: u64) -> bool {
        cadre >= self.nb || unsafe { *self.mot(cadre) } & (1 << (cadre % 64)) != 0
    }

    fn marquer(&mut self, cadre: u64, occupe: bool) {
        if cadre >= self.nb || self.occupe(cadre) == occupe {
            return;
        }
        unsafe { *self.mot(cadre) ^= 1 << (cadre % 64) };
        if occupe {
            self.libres -= 1;
        } else {
            self.libres += 1;
        }
    }

    fn un(&mut self) -> Option<u64> {
        let mots = self.nb.div_ceil(64);
        for k in 0..mots {
            let i = (self.curseur + k) % mots;
            let m = unsafe { *ptr::<u64>(self.carte + i * 8) };
            if m != u64::MAX {
                let cadre = i * 64 + u64::from(m.trailing_ones());
                if cadre < self.nb {
                    self.curseur = i;
                    self.marquer(cadre, true);
                    return Some(cadre * PAGE);
                }
            }
        }
        None
    }

    fn contigus(&mut self, n: u64, limite: u64) -> Option<u64> {
        let fin = self.nb.min(limite / PAGE);
        let mut debut = 1;
        while debut + n <= fin {
            match (debut..debut + n).find(|&c| self.occupe(c)) {
                Some(c) => debut = c + 1,
                None => {
                    for c in debut..debut + n {
                        self.marquer(c, true);
                    }
                    return Some(debut * PAGE);
                }
            }
        }
        None
    }
}

static CADRES: Verrou<Cadres> = Verrou::new(Cadres { carte: 0, nb: 0, libres: 0, total: 0, curseur: 0 });

/// Un cadre de 4 Kio remis à zéro.
pub fn cadre() -> Option<u64> {
    let p = CADRES.prendre().un()?;
    unsafe { core::ptr::write_bytes(ptr::<u8>(p), 0, PAGE as usize) };
    Some(p)
}

/// `n` cadres contigus remis à zéro, finissant sous `limite` (pour la page de démarrage des cœurs, ou un
/// périphérique qui ne voit que les 4 premiers Gio).
pub fn cadres_contigus(n: u64, limite: u64) -> Option<u64> {
    let p = CADRES.prendre().contigus(n, limite)?;
    unsafe { core::ptr::write_bytes(ptr::<u8>(p), 0, (n * PAGE) as usize) };
    Some(p)
}

/// Mémoire pour un périphérique (DMA) : `pages` cadres contigus sous 4 Gio, remis à zéro ; (physique, virtuelle).
pub fn dma(pages: u64) -> Option<(u64, u64)> {
    let p = cadres_contigus(pages, 1 << 32)?;
    Some((p, virt(p)))
}

pub fn liberer_cadre(p: u64) {
    CADRES.prendre().marquer(p / PAGE, false);
}

/// (cadres libres, cadres gérés)
pub fn bilan() -> (u64, u64) {
    let c = CADRES.prendre();
    (c.libres, c.total)
}

/// Mémoire que le noyau peut prendre : celle que le firmware déclare libre, et la sienne une fois quitté.
fn prenable(g: u32) -> bool {
    matches!(g, genre::LIBRE | genre::DEMARRAGE_CODE | genre::DEMARRAGE_DONNEES)
}

unsafe fn init_cadres(infos: &InfosDemarrage) {
    let mut fin = 0;
    for z in unsafe { infos.zones() } {
        if prenable(z.genre) {
            fin = fin.max(z.physique + z.pages * PAGE);
        }
    }
    let nb = fin / PAGE;
    let octets = nb.div_ceil(64) * 8;
    let pages_carte = octets.div_ceil(PAGE);
    // La carte de bits se loge dans la première zone libre assez grande (au-dessus du premier Mio).
    let carte = unsafe { infos.zones() }
        .filter(|z| z.genre == genre::LIBRE)
        .map(|z| (z.physique.max(0x10_0000), z.physique + z.pages * PAGE))
        .find(|&(d, f)| d + pages_carte * PAGE <= f)
        .map(|(d, _)| d)
        .expect("pas de place pour la carte des cadres");
    let mut c = CADRES.prendre();
    c.carte = carte;
    c.nb = nb;
    unsafe { core::ptr::write_bytes(ptr::<u8>(carte), 0xFF, octets as usize) };
    for z in unsafe { infos.zones() } {
        if prenable(z.genre) {
            let premier = z.physique / PAGE;
            for k in 0..z.pages {
                c.marquer(premier + k, false);
            }
        }
    }
    c.marquer(0, true);
    for k in 0..pages_carte {
        c.marquer(carte / PAGE + k, true);
    }
    c.total = c.libres;
    // Les cadres ordinaires se prennent à partir de 16 Mio : la mémoire basse reste pour ce qui en a besoin.
    c.curseur = (16 << 20) / PAGE / 64;
}

static PAGE_BASSE: AtomicU64 = AtomicU64::new(0);

/// Page réservée au démarrage sous 1 Mio (sous 64 Kio si possible), pour réveiller les autres cœurs.
pub fn page_basse() -> Option<u64> {
    Some(PAGE_BASSE.load(Ordering::Relaxed)).filter(|&p| p != 0)
}

// ---------------------------------------------------------------------------------------------------------------
// Tables des pages

static PML4: AtomicU64 = AtomicU64::new(0);
static TABLES: Verrou<()> = Verrou::new(());

/// Table suivante pour l'entrée `index` de `table` (adresses physiques), créée au besoin.
fn suivante(table: u64, index: u64, creer: bool) -> Option<u64> {
    let e = ptr::<u64>(table + index * 8);
    let v = unsafe { *e };
    if v & PRESENT != 0 {
        assert!(v & GRANDE == 0, "projection par-dessus une grande page");
        return Some(v & ADRESSE);
    }
    if !creer {
        return None;
    }
    let t = cadre().expect("plus de mémoire pour les tables des pages");
    unsafe { *e = t | PRESENT | ECRITURE };
    Some(t)
}

/// Entrée de niveau `niveau` (1 = page de 4 Kio, 2 = 2 Mio, 3 = 1 Gio) pour `v`, tables créées au besoin.
fn entree(v: u64, niveau: u32, creer: bool) -> Option<*mut u64> {
    let mut table = PML4.load(Ordering::Relaxed);
    for n in (niveau + 1..=4).rev() {
        table = suivante(table, (v >> (12 + 9 * (n - 1))) & 511, creer)?;
    }
    Some(ptr::<u64>(table + ((v >> (12 + 9 * (niveau - 1))) & 511) * 8))
}

fn poser(v: u64, phys: u64, drapeaux: u64, niveau: u32) {
    let e = entree(v, niveau, true).unwrap();
    unsafe { *e = phys | drapeaux | if niveau > 1 { GRANDE } else { 0 } };
}

/// Projette des pages de 4 Kio : `[v, v + taille)` vers `[phys, phys + taille)`.
pub fn projeter(v: u64, phys: u64, taille: u64, drapeaux: u64) {
    let _t = TABLES.prendre();
    let mut d = 0;
    while d < taille {
        poser(v + d, phys + d, drapeaux | PRESENT, 1);
        d += PAGE;
    }
}

/// Projette `pages` cadres neufs (remis à zéro) à partir de `v`.
pub fn projeter_neuf(v: u64, pages: u64) -> Option<()> {
    let _t = TABLES.prendre();
    for k in 0..pages {
        let c = cadre()?;
        poser(v + k * PAGE, c, PRESENT | ECRITURE | NX | GLOBALE, 1);
    }
    Some(())
}

/// Donne leurs droits à des pages déjà projetées par [`projeter_neuf`] (sur ce cœur : à faire avant que d'autres
/// cœurs ne s'en servent).
pub fn proteger(v: u64, pages: u64, ecriture: bool, execution: bool) {
    let _t = TABLES.prendre();
    for k in 0..pages {
        let a = v + k * PAGE;
        if let Some(e) = entree(a, 1, false) {
            unsafe {
                let mut x = *e & !(ECRITURE | NX);
                if ecriture {
                    x |= ECRITURE;
                }
                if !execution {
                    x |= NX;
                }
                *e = x;
            }
            cpu::invalider_page(a);
        }
    }
}

/// Retire des pages de 4 Kio et rend leurs cadres. (Sur ce cœur seulement pour le cache des traductions :
/// suffisant tant que ce ne sont que des piles de tâches terminées.)
pub fn retirer(v: u64, pages: u64) {
    let _t = TABLES.prendre();
    for k in 0..pages {
        let a = v + k * PAGE;
        if let Some(e) = entree(a, 1, false) {
            let valeur = unsafe { *e };
            if valeur & PRESENT != 0 {
                unsafe { *e = 0 };
                cpu::invalider_page(a);
                liberer_cadre(valeur & ADRESSE);
            }
        }
    }
}

/// Adresse physique derrière une adresse virtuelle (pages de toutes tailles).
pub fn traduire(v: u64) -> Option<u64> {
    let _t = TABLES.prendre();
    let mut table = PML4.load(Ordering::Relaxed);
    for niveau in (1..=4).rev() {
        let e = unsafe { *ptr::<u64>(table + ((v >> (12 + 9 * (niveau - 1))) & 511) * 8) };
        if e & PRESENT == 0 {
            return None;
        }
        let taille_page = 1u64 << (12 + 9 * (niveau - 1));
        if niveau == 1 || e & GRANDE != 0 {
            return Some((e & ADRESSE & !(taille_page - 1)) + (v & (taille_page - 1)));
        }
        table = e & ADRESSE;
    }
    None
}

static PROCHAINE_PROJECTION: AtomicU64 = AtomicU64::new(PROJECTIONS);

/// Projette les registres d'un périphérique (ou l'image de l'écran) et rend leur adresse virtuelle.
pub fn projeter_es(phys: u64, taille: u64, cache: Cache) -> u64 {
    if phys % MO2 == 0 && taille % MO2 == 0 && taille > 0 {
        // Grande zone alignée (espace de configuration PCI Express) : pages de 2 Mio.
        let mut v = PROCHAINE_PROJECTION.load(Ordering::Relaxed);
        loop {
            let debut = v.next_multiple_of(MO2);
            match PROCHAINE_PROJECTION.compare_exchange(v, debut + taille + MO2, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => {
                    v = debut;
                    break;
                }
                Err(x) => v = x,
            }
        }
        let _t = TABLES.prendre();
        let mut d = 0;
        while d < taille {
            poser(v + d, phys + d, PRESENT | ECRITURE | NX | GLOBALE | cache.bits(), 2);
            d += MO2;
        }
        return v;
    }
    let debut = phys & !(PAGE - 1);
    let pages = (phys + taille - debut).div_ceil(PAGE);
    let v = PROCHAINE_PROJECTION.fetch_add((pages + 1) * PAGE, Ordering::Relaxed);
    projeter(v, debut, pages * PAGE, ECRITURE | NX | GLOBALE | cache.bits());
    v + (phys - debut)
}

static PROCHAINE_PILE: AtomicU64 = AtomicU64::new(PILES);

/// Une pile de `pages` pages, avec une page de garde dessous ; rend (bas, haut).
pub fn nouvelle_pile(pages: u64) -> Option<(u64, u64)> {
    let base = PROCHAINE_PILE.fetch_add((pages + 1) * PAGE, Ordering::Relaxed) + PAGE;
    projeter_neuf(base, pages)?;
    Some((base, base + pages * PAGE))
}

pub fn liberer_pile(bas: u64, pages: u64) {
    retirer(bas, pages);
}

// ---------------------------------------------------------------------------------------------------------------
// Mise en place

unsafe extern "C" {
    static __debut_noyau: u8;
    static __fin_code: u8;
    static __fin_lecture: u8;
    static __fin_noyau: u8;
}

/// Construit les tables des pages du noyau, passe dessus avec une pile neuve et continue dans `suite`, qui
/// reçoit l'adresse (dans la carte directe) des infos de démarrage.
pub unsafe fn basculer(infos: &InfosDemarrage, suite: extern "sysv64" fn(u64) -> !) -> ! {
    unsafe { init_cadres(infos) };
    if let Some(p) = cadres_contigus(1, 0x1_0000).or_else(|| cadres_contigus(1, 0x10_0000)) {
        PAGE_BASSE.store(p, Ordering::Relaxed);
    }
    // La PML4 sous 4 Gio : les cœurs la chargent depuis le mode 32 bits.
    let pml4 = cadres_contigus(1, 4 * GIO).expect("pas de mémoire pour les tables des pages");
    PML4.store(pml4, Ordering::Relaxed);

    // Carte directe : 4 Kio pour les 2 premiers Mio (types de cache mêlés du firmware), 2 Mio jusqu'à 4 Gio,
    // puis 1 Gio si le processeur le permet.
    let fin = infos.identite_fin;
    let d = ECRITURE | NX | GLOBALE;
    projeter(DIRECT, 0, MO2, d);
    let gros = cpu::pages_1g();
    let mut a = MO2;
    while a < fin {
        if gros && a % GIO == 0 && a >= 4 * GIO && a + GIO <= fin {
            poser(DIRECT + a, a, d | PRESENT, 3);
            a += GIO;
        } else {
            poser(DIRECT + a, a, d | PRESENT, 2);
            a += MO2;
        }
    }

    // Le noyau, avec les droits de chaque partie.
    let debut = &raw const __debut_noyau as u64;
    let fin_code = &raw const __fin_code as u64;
    let fin_lecture = &raw const __fin_lecture as u64;
    let fin_noyau = (&raw const __fin_noyau as u64).div_ceil(PAGE) * PAGE;
    let phys = |v: u64| infos.noyau_physique + (v - debut);
    projeter(debut, phys(debut), fin_code - debut, GLOBALE);
    projeter(fin_code, phys(fin_code), fin_lecture - fin_code, NX | GLOBALE);
    projeter(fin_lecture, phys(fin_lecture), fin_noyau - fin_lecture, ECRITURE | NX | GLOBALE);

    // Ce que les services d'exécution du firmware utilisent, à l'identique.
    for z in unsafe { infos.zones() } {
        if z.attributs & (1 << 63) != 0 {
            // Les registres d'un appareil (la mémoire flash des variables) sans cache.
            let cache = if matches!(z.genre, demarrage::genre::ES_MEMOIRE | demarrage::genre::ES_PORTS) { PWT | PCD } else { 0 };
            projeter(z.physique, z.physique, z.pages * PAGE, ECRITURE | cache);
        }
    }

    // Les 256 entrées hautes de la PML4 existent toutes : les espaces des programmes les recopient, et ce que le
    // noyau projette ensuite y paraît aussi.
    for i in 256..512 {
        suivante(pml4, i, true);
    }

    let (_, haut) = nouvelle_pile(16).expect("pas de mémoire pour la pile");
    let infos_v = infos as *const _ as u64 + DIRECT;
    unsafe {
        cpu::regler_coeur();
        DECALAGE.store(DIRECT, Ordering::Relaxed);
        core::arch::asm!(
            "mov cr3, {pml4}",
            "mov rsp, {pile}",
            "xor ebp, ebp",
            "push 0",
            "jmp {suite}",
            pml4 = in(reg) pml4,
            pile = in(reg) haut,
            suite = in(reg) suite,
            in("rdi") infos_v,
            options(noreturn)
        )
    }
}

/// Adresse physique des tables du noyau (pour les autres cœurs).
pub fn tables() -> u64 {
    PML4.load(Ordering::Relaxed)
}
