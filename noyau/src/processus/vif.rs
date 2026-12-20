//! Un volume FAT32 sur un disque en mémoire, dont seules les pages écrites prennent de la place : `/tmp` des
//! programmes Linux (`tmp.rs`) et la maison d'un habitant (`maison.rs`, qui suit ce qui change pour le ranger).

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use super::Verrou;
use crate::disques::{self, Peripherique};
use crate::fat::{self, Volume};
use crate::memoire;

const SECTEUR: usize = 512;
const PAGE: usize = 4096;
/// La taille annoncée (il en faut autant pour des clusters de 4 Kio en FAT32), en secteurs.
const SECTEURS: u64 = (512 << 20) / SECTEUR as u64;
/// Au plus tant de pages vraiment écrites (64 Mio), et pas plus du quart de la mémoire libre.
const PAGES_MAX: u64 = 16384;
/// Les changements se suivent par morceaux de tant de pages.
const PAR_MORCEAU: u64 = (services::maison::MORCEAU / PAGE) as u64;

type Page = Arc<Box<[u8]>>;

struct Pages {
    pages: BTreeMap<u64, Page>,
    /// Les morceaux écrits depuis le dernier [`Memoire::figer`], et combien de fois on a écrit en tout.
    changes: BTreeSet<u32>,
    ecritures: u64,
}

pub struct Memoire {
    p: Verrou<Pages>,
    max: usize,
    /// Faut-il suivre les changements ?
    suivre: bool,
}

/// Un morceau tel qu'il était à un instant (les pages sont partagées, et recopiées si on les récrit).
pub struct Fige {
    pub numero: u32,
    pages: [Option<Page>; PAR_MORCEAU as usize],
}

impl Fige {
    /// Copie le morceau, sans les zéros de sa fin ; rend sa longueur.
    pub fn copier(&self, sortie: &mut [u8]) -> usize {
        let mut fin = 0;
        for (i, p) in self.pages.iter().enumerate() {
            let s = &mut sortie[i * PAGE..(i + 1) * PAGE];
            match p {
                Some(p) => {
                    s.copy_from_slice(p);
                    if let Some(j) = p.iter().rposition(|&b| b != 0) {
                        fin = i * PAGE + j + 1;
                    }
                }
                None => s.fill(0),
            }
        }
        fin
    }
}

impl Memoire {
    pub fn new(suivre: bool) -> Arc<Memoire> {
        let max = (memoire::bilan().0 / 4).min(PAGES_MAX) as usize;
        Arc::new(Memoire { p: Verrou::new(Pages { pages: BTreeMap::new(), changes: BTreeSet::new(), ecritures: 0 }), max, suivre })
    }

    /// Écrit (ou met à zéro, sans `donnees`) ; une page toute à zéro est rendue.
    fn poser(&self, lba: u64, n: u64, donnees: Option<&[u8]>) -> bool {
        let mut g = self.p.prendre();
        let g = &mut *g;
        for i in 0..n {
            let (page, debut) = ((lba + i) / 8, ((lba + i) % 8) as usize * SECTEUR);
            let s = donnees.map(|d| &d[i as usize * SECTEUR..][..SECTEUR]).filter(|s| s.iter().any(|&b| b != 0));
            match (s, g.pages.get_mut(&page)) {
                (None, None) => continue,
                (Some(s), Some(p)) => Arc::make_mut(p)[debut..debut + SECTEUR].copy_from_slice(s),
                (Some(s), None) => {
                    if g.pages.len() >= self.max {
                        return false;
                    }
                    let mut p = vec![0u8; PAGE].into_boxed_slice();
                    p[debut..debut + SECTEUR].copy_from_slice(s);
                    g.pages.insert(page, Arc::new(p));
                }
                (None, Some(p)) => {
                    let p = Arc::make_mut(p);
                    p[debut..debut + SECTEUR].fill(0);
                    if p.iter().all(|&b| b == 0) {
                        g.pages.remove(&page);
                    }
                }
            }
            if self.suivre {
                g.changes.insert((page / PAR_MORCEAU) as u32);
                g.ecritures += 1;
            }
        }
        true
    }

    /// Le contenu d'un morceau (au chargement : ce n'est pas un changement).
    pub fn charger(&self, numero: u32, donnees: &[u8]) -> bool {
        let mut d = donnees.to_vec();
        d.resize(services::maison::MORCEAU, 0);
        let (n, lba) = ((PAGE / SECTEUR) as u64, u64::from(numero) * PAR_MORCEAU * 8);
        let ok = lba < SECTEURS && d.chunks(PAGE).enumerate().all(|(i, p)| self.poser(lba + i as u64 * n, n, Some(p)));
        self.p.prendre().changes.clear();
        ok
    }

    /// Y a-t-il des changements à ranger ?
    pub fn changee(&self) -> bool {
        !self.p.prendre().changes.is_empty()
    }

    pub fn ecritures(&self) -> u64 {
        self.p.prendre().ecritures
    }

    /// Les morceaux changés, tels qu'ils sont maintenant, et le compte des écritures. À appeler quand aucune
    /// opération n'est en cours sur le volume ([`Volume::arrete`]).
    pub fn figer(&self) -> (Vec<Fige>, u64) {
        let mut g = self.p.prendre();
        let changes = core::mem::take(&mut g.changes);
        let morceau = |k: u32| Fige { numero: k, pages: core::array::from_fn(|i| g.pages.get(&(u64::from(k) * PAR_MORCEAU + i as u64)).cloned()) };
        (changes.iter().map(|&k| morceau(k)).collect(), g.ecritures)
    }

    /// Ces morceaux n'ont pas pu être rangés : ils restent à ranger.
    pub fn refaire(&self, f: &[Fige]) {
        self.p.prendre().changes.extend(f.iter().map(|f| f.numero));
    }

    /// Sa taille et sa place libre (octets).
    pub fn place(&self) -> (u64, u64) {
        let pris = self.p.prendre().pages.len();
        ((self.max * PAGE) as u64, (self.max.saturating_sub(pris) * PAGE) as u64)
    }
}

struct DisqueVif(Arc<Memoire>);

impl Peripherique for DisqueVif {
    fn lire(&self, lba: u64, n: u32, tampon: &mut [u8]) -> bool {
        let g = self.0.p.prendre();
        for i in 0..u64::from(n) {
            let s = &mut tampon[i as usize * SECTEUR..][..SECTEUR];
            let debut = ((lba + i) % 8) as usize * SECTEUR;
            match g.pages.get(&((lba + i) / 8)) {
                Some(p) => s.copy_from_slice(&p[debut..debut + SECTEUR]),
                None => s.fill(0),
            }
        }
        true
    }
    fn ecrire(&self, lba: u64, n: u32, donnees: &[u8]) -> bool {
        self.0.poser(lba, u64::from(n), Some(donnees))
    }
    fn vider(&self) -> bool {
        true
    }
    /// Peu à la fois : le verrou coupe les interruptions.
    fn max_secteurs(&self) -> u32 {
        64
    }
    fn oublier(&self, lba: u64, n: u64) {
        self.0.poser(lba, n, None);
    }
    fn place(&self) -> Option<u64> {
        Some(self.0.place().1 / SECTEUR as u64)
    }
}

/// Pour le préparer ([`installation::fat32`]).
struct Vue<'a>(&'a Memoire);

impl installation::Disque for Vue<'_> {
    fn taille_secteur(&self) -> u32 {
        SECTEUR as u32
    }
    fn secteurs(&self) -> u64 {
        SECTEURS
    }
    fn lire(&mut self, _lba: u64, _tampon: &mut [u8]) -> bool {
        false
    }
    fn ecrire(&mut self, lba: u64, donnees: &[u8]) -> bool {
        self.0.poser(lba, (donnees.len() / SECTEUR) as u64, Some(donnees))
    }
}

/// Monte le volume de cette mémoire, préparé d'abord s'il est `neuf`.
pub fn monter(m: &Arc<Memoire>, neuf: bool, nom: &str, chemin: &str) -> Option<Arc<Volume>> {
    if neuf {
        installation::fat32::formater(&mut Vue(m), 0, SECTEURS, nom, 1).ok()?;
    }
    let d = Box::new(DisqueVif(m.clone()));
    fat::monter_seul(&disques::seul(String::from("mémoire"), String::from(chemin), SECTEUR as u32, SECTEURS, d))
}
