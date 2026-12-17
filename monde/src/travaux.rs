//! Les travaux lents (fichiers des clés, gros documents) faits par une tâche à part : la boucle du jeu confie
//! un travail, continue d'afficher le monde, et reprend le résultat quand il est prêt.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use monde::documents::{self, Doc, Genre};
use monde::sauvegarde::Transaction;

use crate::systeme::s;

pub enum Travail {
    /// Fait entrer le fichier `chemin` dans le magasin, comme document `id`.
    Importer { chemin: String, nom: String, id: u32, date: i64 },
    /// Écrit le contenu du document dans le fichier `chemin`.
    Exporter { doc: Doc, chemin: String },
    /// Les entrées d'un dossier d'un volume : (nom, dossier, taille).
    Lister { chemin: String },
}

pub enum Fini {
    Importe(Result<Doc, String>),
    Exporte(Result<String, String>),
    Liste(String, Result<Vec<(String, bool, u64)>, String>),
}

/// Un verrou qui tourne (gardé un instant seulement).
pub(crate) struct Verrou<T> {
    pris: AtomicBool,
    v: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Verrou<T> {}

impl<T> Verrou<T> {
    pub(crate) const fn new(v: T) -> Self {
        Verrou { pris: AtomicBool::new(false), v: UnsafeCell::new(v) }
    }

    pub(crate) fn avec<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        while self.pris.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
        let r = f(unsafe { &mut *self.v.get() });
        self.pris.store(false, Ordering::Release);
        r
    }
}

static A_FAIRE: Verrou<VecDeque<Travail>> = Verrou::new(VecDeque::new());
static FAITS: Verrou<VecDeque<Fini>> = Verrou::new(VecDeque::new());
static SIGNAL: AtomicU32 = AtomicU32::new(0);
static EN_COURS: AtomicU32 = AtomicU32::new(0);
static LANCE: AtomicBool = AtomicBool::new(false);

pub fn confier(t: Travail) {
    if !LANCE.swap(true, Ordering::AcqRel) {
        (s().lancer)(tache, 0);
    }
    EN_COURS.fetch_add(1, Ordering::AcqRel);
    A_FAIRE.avec(|f| f.push_back(t));
    SIGNAL.fetch_add(1, Ordering::Release);
    (s().reveiller)(SIGNAL.as_ptr());
}

/// Un travail fini, s'il y en a un.
pub fn prendre() -> Option<Fini> {
    FAITS.avec(|f| f.pop_front())
}

/// Des travaux attendent ou sont en cours.
pub fn occupe() -> bool {
    EN_COURS.load(Ordering::Acquire) > 0
}

extern "sysv64" fn tache(_: usize) {
    let mut vu = SIGNAL.load(Ordering::Acquire);
    loop {
        let Some(t) = A_FAIRE.avec(|f| f.pop_front()) else {
            (s().attendre)(SIGNAL.as_ptr(), vu, 1000);
            vu = SIGNAL.load(Ordering::Acquire);
            continue;
        };
        let r = faire(t);
        FAITS.avec(|f| f.push_back(r));
        EN_COURS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn faire(t: Travail) -> Fini {
    match t {
        Travail::Importer { chemin, nom, id, date } => Fini::Importe(importer(&chemin, nom, id, date)),
        Travail::Exporter { doc, chemin } => Fini::Exporte(exporter(&doc, &chemin).map(|_| chemin)),
        Travail::Lister { chemin } => {
            let r = lister(&chemin);
            Fini::Liste(chemin, r)
        }
    }
}

fn erreur(e: i64) -> String {
    String::from(services::appels::nom_erreur(e))
}

/// Un fichier entier.
pub fn lire_fichier(chemin: &str, max: u64) -> Result<Vec<u8>, String> {
    let n = (s().fichier_lire)(chemin.as_ptr(), chemin.len(), core::ptr::null_mut(), 0);
    if n < 0 {
        return Err(erreur(n));
    }
    if n as u64 > max {
        return Err(alloc::format!("trop gros ({} Mio, au plus {})", n >> 20, max >> 20));
    }
    let mut d = vec![0u8; n as usize];
    let m = (s().fichier_lire)(chemin.as_ptr(), chemin.len(), d.as_mut_ptr(), d.len());
    if m < 0 {
        return Err(erreur(m));
    }
    d.truncate(m as usize);
    Ok(d)
}

fn ecrire_transaction(t: &Transaction) -> Result<(), String> {
    let r = (s().magasin_ecrire)(t.octets.as_ptr(), t.octets.len());
    match r {
        r if r >= 0 => Ok(()),
        services::PLEIN => Err(String::from("magasin plein")),
        services::SANS_MAGASIN => Err(String::from("pas de magasin")),
        _ => Err(String::from("erreur du magasin")),
    }
}

/// Le contenu d'abord, morceau par morceau, puis la fiche : le document n'existe qu'entier.
fn importer(chemin: &str, nom: String, id: u32, date: i64) -> Result<Doc, String> {
    let d = lire_fichier(chemin, documents::TAILLE_MAX)?;
    for (k, m) in d.chunks(documents::MORCEAU).enumerate() {
        let mut t = Transaction::default();
        t.poser(documents::cle_morceau(id, k as u32).as_bytes(), m);
        ecrire_transaction(&t)?;
    }
    let doc = Doc { id, genre: Genre::de_nom(&nom), nom, taille: d.len() as u64, cree: date, modifie: date };
    let mut t = Transaction::default();
    t.poser(documents::cle_doc(id).as_bytes(), &doc.coder());
    ecrire_transaction(&t)?;
    Ok(doc)
}

/// Le contenu d'un document, relu dans le magasin.
pub fn contenu(doc: &Doc) -> Result<Vec<u8>, String> {
    let mut d = Vec::with_capacity(doc.taille as usize);
    for k in 0..doc.morceaux() {
        let cle = documents::cle_morceau(doc.id, k);
        let mut m = vec![0u8; documents::MORCEAU];
        let n = (s().magasin_lire)(cle.as_ptr(), cle.len(), m.as_mut_ptr(), m.len());
        if n < 0 || n as usize > m.len() {
            return Err(String::from("morceau illisible"));
        }
        d.extend_from_slice(&m[..n as usize]);
    }
    Ok(d)
}

fn exporter(doc: &Doc, chemin: &str) -> Result<(), String> {
    let d = contenu(doc)?;
    let r = (s().fichier_ecrire)(chemin.as_ptr(), chemin.len(), d.as_ptr(), d.len());
    if r < 0 { Err(erreur(r)) } else { Ok(()) }
}

fn lister(chemin: &str) -> Result<Vec<(String, bool, u64)>, String> {
    let mut t = vec![0u8; 8192];
    loop {
        let n = (s().dossier)(chemin.as_ptr(), chemin.len(), t.as_mut_ptr(), t.len());
        if n < 0 {
            return Err(erreur(n));
        }
        if n as usize <= t.len() {
            t.truncate(n as usize);
            break;
        }
        t.resize(n as usize, 0);
    }
    let texte = String::from_utf8_lossy(&t);
    let mut v: Vec<(String, bool, u64)> = texte
        .lines()
        .filter_map(|l| {
            let (nom, taille) = l.split_once('\t')?;
            let dossier = nom.ends_with('/');
            Some((String::from(nom.trim_end_matches('/')), dossier, taille.parse().unwrap_or(0)))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    Ok(v)
}
