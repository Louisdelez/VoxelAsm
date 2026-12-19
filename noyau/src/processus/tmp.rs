//! `/tmp` des programmes Linux : un volume FAT32 sur un disque en mémoire, vide au départ, dont seules les pages
//! écrites prennent de la place. Chaque programme lancé par le système a le sien, partagé avec ses descendants
//! (une « famille ») : les programmes des autres machines du monde ne le voient pas. Il disparaît avec le dernier.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;

use appels::EMEMOIRE;

use super::{Exclusif, Verrou};
use crate::disques::{self, Peripherique};
use crate::fat::{self, Volume};
use crate::memoire;

const SECTEUR: usize = 512;
const PAGE: usize = 4096;
/// La taille annoncée (il en faut autant pour des clusters de 4 Kio en FAT32), en secteurs.
const SECTEURS: u64 = (512 << 20) / SECTEUR as u64;
/// Au plus tant de pages vraiment écrites (64 Mio), et pas plus du quart de la mémoire libre.
const PAGES_MAX: u64 = 16384;

struct Memoire {
    pages: Verrou<BTreeMap<u64, Box<[u8]>>>,
    max: usize,
}

struct DisqueVif(Arc<Memoire>);

impl Memoire {
    /// Écrit (ou met à zéro, sans `donnees`) ; une page toute à zéro est rendue.
    fn poser(&self, lba: u64, n: u64, donnees: Option<&[u8]>) -> bool {
        let mut pages = self.pages.prendre();
        for i in 0..n {
            let (page, debut) = ((lba + i) / 8, ((lba + i) % 8) as usize * SECTEUR);
            let s = donnees.map(|d| &d[i as usize * SECTEUR..][..SECTEUR]).filter(|s| s.iter().any(|&b| b != 0));
            match (s, pages.get_mut(&page)) {
                (Some(s), Some(p)) => p[debut..debut + SECTEUR].copy_from_slice(s),
                (Some(s), None) => {
                    if pages.len() >= self.max {
                        return false;
                    }
                    let mut p = vec![0u8; PAGE].into_boxed_slice();
                    p[debut..debut + SECTEUR].copy_from_slice(s);
                    pages.insert(page, p);
                }
                (None, Some(p)) => {
                    p[debut..debut + SECTEUR].fill(0);
                    if p.iter().all(|&b| b == 0) {
                        pages.remove(&page);
                    }
                }
                (None, None) => {}
            }
        }
        true
    }
}

impl Peripherique for DisqueVif {
    fn lire(&self, lba: u64, n: u32, tampon: &mut [u8]) -> bool {
        let pages = self.0.pages.prendre();
        for i in 0..u64::from(n) {
            let s = &mut tampon[i as usize * SECTEUR..][..SECTEUR];
            let debut = ((lba + i) % 8) as usize * SECTEUR;
            match pages.get(&((lba + i) / 8)) {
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
}

/// Pour le préparer ([`installation::fat32`]).
struct Vue<'a>(&'a DisqueVif);

impl installation::Disque for Vue<'_> {
    fn taille_secteur(&self) -> u32 {
        SECTEUR as u32
    }
    fn secteurs(&self) -> u64 {
        SECTEURS
    }
    fn lire(&mut self, lba: u64, tampon: &mut [u8]) -> bool {
        self.0.lire(lba, (tampon.len() / SECTEUR) as u32, tampon)
    }
    fn ecrire(&mut self, lba: u64, donnees: &[u8]) -> bool {
        self.0.0.poser(lba, (donnees.len() / SECTEUR) as u64, Some(donnees))
    }
}

/// Ce que partagent un programme Linux lancé par le système et ses descendants.
pub struct Famille {
    tmp: Exclusif<Option<(Arc<Volume>, Arc<Memoire>)>>,
}

impl Famille {
    pub fn new() -> Famille {
        Famille { tmp: Exclusif::new(None) }
    }

    /// Son `/tmp`, préparé la première fois.
    pub fn tmp(&self) -> Result<Arc<Volume>, i64> {
        self.avec(|v, _| v.clone())
    }

    /// Sa taille et sa place libre (octets).
    pub fn place(&self) -> Result<(u64, u64), i64> {
        self.avec(|_, m| {
            let pris = m.pages.prendre().len();
            ((m.max * PAGE) as u64, (m.max.saturating_sub(pris) * PAGE) as u64)
        })
    }

    fn avec<T>(&self, f: impl Fn(&Arc<Volume>, &Memoire) -> T) -> Result<T, i64> {
        let mut t = self.tmp.prendre();
        if let Some((v, m)) = &*t {
            return Ok(f(v, m));
        }
        let max = (memoire::bilan().0 / 4).min(PAGES_MAX) as usize;
        let m = Arc::new(Memoire { pages: Verrou::new(BTreeMap::new()), max });
        let d = DisqueVif(m.clone());
        installation::fat32::formater(&mut Vue(&d), 0, SECTEURS, "TMP", 1).map_err(|_| -EMEMOIRE)?;
        let disque = disques::seul(String::from("mémoire"), String::from("/tmp"), SECTEUR as u32, SECTEURS, Box::new(d));
        let v = fat::monter_seul(&disque).ok_or(-EMEMOIRE)?;
        let r = f(&v, &m);
        *t = Some((v, m));
        Ok(r)
    }
}
