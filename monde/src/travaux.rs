//! Les travaux lents (fichiers des clés, gros documents) faits par une tâche à part : la boucle du jeu confie
//! un travail, continue d'afficher le monde, et reprend le résultat quand il est prêt.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use monde::disque;
use monde::documents::{self, Doc, Genre, Position};
use monde::sauvegarde::Transaction;

use crate::systeme::s;

pub enum Travail {
    /// Fait entrer le fichier `chemin` dans le magasin, comme document `id`.
    Importer { chemin: String, nom: String, id: u32, date: i64 },
    /// Écrit le contenu du document dans le fichier `chemin`.
    Exporter { doc: Doc, chemin: String },
    /// Les entrées d'un dossier d'un volume : (nom, dossier, taille).
    Lister { chemin: String },
    /// Un morceau d'un document, pour un programme (réponse directe à sa demande `req`).
    Lire { pid: u64, req: u64, doc: Doc, decalage: u64, longueur: u32 },
    /// Écrit un document pour un programme (son contenu, puis sa fiche) ; il ira dans `coffre`.
    Ecrire { pid: u64, req: u64, coffre: Position, doc: Doc, contenu: Vec<u8> },
    /// Lit le disque du caisson `machine`, pour son programme (réponse directe).
    DisqueLire { pid: u64, req: u64, machine: Position, decalage: u64, longueur: u32 },
    /// Écrit sur le disque du caisson `machine` (tout ou rien), pour son programme (réponse directe).
    DisqueEcrire { pid: u64, req: u64, machine: Position, decalage: u64, donnees: Vec<u8> },
    /// Lit ce que le programme `nom` garde dans `machine` (réponse directe).
    MemoireLire { pid: u64, req: u64, machine: Position, nom: String },
    /// Le remplace (vide : l'efface).
    MemoireEcrire { pid: u64, req: u64, machine: Position, nom: String, donnees: Vec<u8> },
    /// Efface le disque et les mémoires de la machine (cassée).
    DisqueEffacer { machine: Position },
}

pub enum Fini {
    Importe(Result<Doc, String>),
    Exporte(Result<String, String>),
    Liste(String, Result<Vec<(String, bool, u64)>, String>),
    /// Rien à reprendre (la réponse est partie).
    Rien,
    /// Document écrit pour un programme, avec son texte si c'est un carnet assez court.
    Ecrit { pid: u64, req: u64, coffre: Position, doc: Doc, texte: Option<String>, r: Result<(), String> },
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
        Travail::Lire { pid, req, doc, decalage, longueur } => {
            match lire_morceau(&doc, decalage, longueur) {
                Ok(o) => crate::machines::repondre(pid, req, Ok(&o)),
                Err(_) => crate::machines::repondre(pid, req, Err(services::appels::EDISQUE)),
            }
            Fini::Rien
        }
        Travail::DisqueLire { pid, req, machine, decalage, longueur } => {
            match disque_lire(machine, decalage, longueur) {
                Ok(o) => crate::machines::repondre(pid, req, Ok(&o)),
                Err(_) => crate::machines::repondre(pid, req, Err(services::appels::EDISQUE)),
            }
            Fini::Rien
        }
        Travail::DisqueEcrire { pid, req, machine, decalage, donnees } => {
            match disque_ecrire(machine, decalage, &donnees) {
                Ok(()) => crate::machines::repondre(pid, req, Ok(&[])),
                Err(x) => {
                    crate::journal!("Monde : disque du caisson {},{},{} : {}\n", machine.0, machine.1, machine.2, x);
                    crate::machines::repondre(pid, req, Err(services::appels::EPLEIN))
                }
            }
            Fini::Rien
        }
        Travail::MemoireLire { pid, req, machine, nom } => {
            match crate::surete::lire(disque::cle_memoire(machine, &nom).as_bytes()) {
                Ok(m) => crate::machines::repondre(pid, req, Ok(&m.unwrap_or_default())),
                Err(_) => crate::machines::repondre(pid, req, Err(services::appels::EDISQUE)),
            }
            Fini::Rien
        }
        Travail::MemoireEcrire { pid, req, machine, nom, donnees } => {
            let mut t = Transaction::default();
            let cle = disque::cle_memoire(machine, &nom);
            if donnees.is_empty() {
                t.supprimer(cle.as_bytes());
            } else {
                t.poser(cle.as_bytes(), &donnees);
            }
            match ecrire_transaction(&t) {
                Ok(()) => crate::machines::repondre(pid, req, Ok(&[])),
                Err(_) => crate::machines::repondre(pid, req, Err(services::appels::EPLEIN)),
            }
            Fini::Rien
        }
        Travail::DisqueEffacer { machine } => {
            match disque_effacer(machine) {
                Ok(n) if n > 0 => crate::journal!("Monde : disque du caisson {},{},{} efface ({} morceaux)\n", machine.0, machine.1, machine.2, n),
                Ok(_) => {}
                Err(x) => crate::journal!("Monde : disque du caisson {},{},{} : {}\n", machine.0, machine.1, machine.2, x),
            }
            Fini::Rien
        }
        Travail::Ecrire { pid, req, coffre, doc, contenu } => {
            let existait = matches!(crate::surete::lire_brut(documents::cle_doc(doc.id).as_bytes()), Ok(Some(_)));
            let r = ecrire_document(&doc, &contenu, existait);
            let texte = (doc.genre == Genre::Carnet && contenu.len() <= documents::CARNET_MAX)
                .then(|| String::from_utf8(contenu).ok())
                .flatten();
            Fini::Ecrit { pid, req, coffre, doc, texte, r }
        }
    }
}

/// Un morceau du disque d'un caisson (des zéros s'il n'a jamais été écrit).
fn disque_morceau(machine: Position, k: u64) -> Result<Vec<u8>, String> {
    match crate::surete::lire(disque::cle(machine, k).as_bytes()) {
        Ok(Some(m)) if m.len() == disque::MORCEAU => Ok(m),
        Ok(None) => Ok(vec![0u8; disque::MORCEAU]),
        _ => Err(String::from("morceau illisible")),
    }
}

fn disque_lire(machine: Position, decalage: u64, longueur: u32) -> Result<Vec<u8>, String> {
    let mut r = Vec::with_capacity(longueur as usize);
    for (k, debut, n) in disque::decouper(decalage, u64::from(longueur)) {
        let m = disque_morceau(machine, k)?;
        r.extend_from_slice(&m[debut..debut + n]);
    }
    Ok(r)
}

/// Tous les morceaux touchés changent dans une seule transaction.
fn disque_ecrire(machine: Position, decalage: u64, donnees: &[u8]) -> Result<(), String> {
    let mut t = Transaction::default();
    let mut fait = 0usize;
    for (k, debut, n) in disque::decouper(decalage, donnees.len() as u64) {
        let mut m = if n == disque::MORCEAU { vec![0u8; disque::MORCEAU] } else { disque_morceau(machine, k)? };
        m[debut..debut + n].copy_from_slice(&donnees[fait..fait + n]);
        fait += n;
        let cle = disque::cle(machine, k);
        match disque::a_garder(&m) {
            Some(m) => t.poser(cle.as_bytes(), m),
            None => t.supprimer(cle.as_bytes()),
        }
    }
    ecrire_transaction(&t)
}

/// Rend le nombre de morceaux effacés.
fn disque_effacer(machine: Position) -> Result<usize, String> {
    let mut t = Transaction::default();
    let mut compte = [0; 2];
    for (prefixe, n) in [disque::prefixe(machine), disque::prefixe_memoire(machine)].iter().zip(&mut compte) {
        let cles = crate::surete::cles(prefixe.as_bytes()).map_err(erreur)?;
        let mut i = 0;
        while i + 2 <= cles.len() {
            let l = usize::from(u16::from_le_bytes([cles[i], cles[i + 1]]));
            let Some(c) = cles.get(i + 2..i + 2 + l) else { break };
            t.supprimer(c);
            *n += 1;
            i += 2 + l;
        }
    }
    if compte != [0; 2] {
        ecrire_transaction(&t)?;
    }
    Ok(compte[0])
}

/// `longueur` octets du document depuis `decalage` (moins à la fin).
fn lire_morceau(doc: &Doc, decalage: u64, longueur: u32) -> Result<Vec<u8>, String> {
    let fin = (decalage + u64::from(longueur)).min(doc.taille);
    let mut r = Vec::new();
    let mut p = decalage;
    while p < fin {
        let k = (p / documents::MORCEAU as u64) as u32;
        let cle = documents::cle_morceau(doc.id, k);
        let Ok(Some(m)) = crate::surete::lire(cle.as_bytes()) else { return Err(String::from("morceau illisible")) };
        let n = m.len();
        if n > documents::MORCEAU {
            return Err(String::from("morceau illisible"));
        }
        let debut = (p % documents::MORCEAU as u64) as usize;
        let jusqu_a = ((fin - (p - debut as u64)) as usize).min(n as usize);
        if jusqu_a <= debut {
            break;
        }
        r.extend_from_slice(&m[debut..jusqu_a]);
        p += (jusqu_a - debut) as u64;
    }
    Ok(r)
}

/// Le contenu morceau par morceau, puis la fiche (et l'effacement des morceaux en trop d'une version plus
/// longue) dans une seule transaction : un document réécrit est l'ancien ou le nouveau, jamais un mélange.
fn ecrire_document(doc: &Doc, contenu: &[u8], existait: bool) -> Result<(), String> {
    let morceaux: Vec<&[u8]> = if contenu.is_empty() { vec![&[][..]] } else { contenu.chunks(documents::MORCEAU).collect() };
    let mut fin = Transaction::default();
    for (k, m) in morceaux.iter().enumerate() {
        let cle = documents::cle_morceau(doc.id, k as u32);
        if existait {
            // Les morceaux d'un document qui existe changent avec sa fiche.
            fin.poser(cle.as_bytes(), m);
        } else {
            let mut t = Transaction::default();
            t.poser(cle.as_bytes(), m);
            ecrire_transaction(&t)?;
        }
    }
    if existait {
        for k in morceaux.len() as u32..morceaux.len() as u32 + 64 {
            fin.supprimer(documents::cle_morceau(doc.id, k).as_bytes());
        }
    }
    fin.poser(documents::cle_doc(doc.id).as_bytes(), &doc.coder());
    ecrire_transaction(&fin)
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
    let r = crate::surete::ecrire(&t.octets);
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
        let Ok(Some(m)) = crate::surete::lire(cle.as_bytes()) else { return Err(String::from("morceau illisible")) };
        if m.len() > documents::MORCEAU {
            return Err(String::from("morceau illisible"));
        }
        d.extend_from_slice(&m);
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
