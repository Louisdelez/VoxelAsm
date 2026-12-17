//! Le monde dans le magasin : la partie est reprise au démarrage, puis enregistrée sans cesse (pas de
//! « sauvegarder ») par une tâche à part, pour que la boucle du jeu n'attende jamais le disque.
//!
//! La boucle du jeu prépare une transaction (colonnes changées, joueur) et la confie à l'enregistreur ; s'il
//! écrit encore la précédente, elle garde ses changements pour la fois suivante.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};

use monde::inventaire::Inventaire;
use monde::sauvegarde::{self, EtatJoueur, Partie, Transaction};
use services::EtatMagasin;

use crate::bureau::{self, RepriseBureau};
use crate::journal;
use crate::systeme::{ns, s};
use monde::documents::{self, Doc, Etiquette, Genre};

/// Transaction confiée à l'enregistreur (nulle : il est libre).
static CONFIEE: AtomicPtr<Vec<u8>> = AtomicPtr::new(core::ptr::null_mut());
static SIGNAL: AtomicU32 = AtomicU32::new(0);
/// L'enregistreur écrit (la transaction a été prise mais n'est pas encore sur le disque).
static ECRIT: AtomicBool = AtomicBool::new(false);
/// Dernier état connu du magasin (pour l'affichage, sans attendre le disque) : blocs, utilisés, numéro,
/// instantanés, durée de la dernière écriture (µs).
static ETAT: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static PRESENT: AtomicBool = AtomicBool::new(false);
static ERREURS: AtomicU32 = AtomicU32::new(0);

/// Ce que le magasin rend de la partie précédente.
pub struct Reprise {
    pub graine: u32,
    pub partie: Option<Partie>,
    pub joueur: Option<EtatJoueur>,
    pub colonnes: Vec<((i32, i32), Vec<(u16, u8)>)>,
    pub coffres: Vec<((i32, i32, i32), Inventaire)>,
    pub bureau: RepriseBureau,
}

/// Lit une valeur ; `Err` sans magasin.
fn lire(cle: &[u8]) -> Result<Option<Vec<u8>>, i64> {
    let mut t = vec![0u8; 4096];
    loop {
        let n = (s().magasin_lire)(cle.as_ptr(), cle.len(), t.as_mut_ptr(), t.len());
        if n == services::ABSENT {
            return Ok(None);
        }
        if n < 0 {
            return Err(n);
        }
        if n as usize <= t.len() {
            t.truncate(n as usize);
            return Ok(Some(t));
        }
        t.resize(n as usize, 0);
    }
}

fn cles(prefixe: &[u8]) -> Result<Vec<u8>, i64> {
    let mut t = vec![0u8; 4096];
    loop {
        let n = (s().magasin_cles)(prefixe.as_ptr(), prefixe.len(), t.as_mut_ptr(), t.len());
        if n < 0 {
            return Err(n);
        }
        if n as usize <= t.len() {
            t.truncate(n as usize);
            return Ok(t);
        }
        t.resize(n as usize, 0);
    }
}

fn ecrire(t: &[u8]) -> i64 {
    (s().magasin_ecrire)(t.as_ptr(), t.len())
}

fn noter_etat() {
    let mut e = EtatMagasin::default();
    if (s().magasin_etat)(&mut e) {
        for (a, v) in ETAT.iter().zip([e.blocs, e.utilises, e.numero, u64::from(e.instantanes)]) {
            a.store(v, Ordering::Relaxed);
        }
    }
}

/// Reprend la partie enregistrée, ou en commence une (et l'enregistre aussitôt). `None` : pas de magasin.
pub fn reprendre(nouvelle: impl FnOnce() -> (u32, Partie)) -> Option<Reprise> {
    let debut = ns();
    let graine = match lire(sauvegarde::CLE_GRAINE) {
        Err(services::SANS_MAGASIN) => {
            journal!("Monde : pas de magasin, rien ne sera enregistre\n");
            return None;
        }
        Err(e) => {
            journal!("Monde : magasin illisible ({}), rien ne sera enregistre\n", e);
            return None;
        }
        Ok(g) => g.as_deref().and_then(sauvegarde::decoder_graine),
    };
    PRESENT.store(true, Ordering::Relaxed);
    let Some(graine) = graine else {
        let (graine, partie) = nouvelle();
        let mut t = Transaction::default();
        t.poser(sauvegarde::CLE_GRAINE, &sauvegarde::coder_graine(graine));
        t.poser(sauvegarde::CLE_PARTIE, &partie.coder());
        let r = ecrire(&t.octets);
        noter_etat();
        journal!("Monde : nouvelle partie, enregistree dans le magasin (transaction {})\n", r);
        return Some(Reprise { graine, partie: Some(partie), joueur: None, colonnes: Vec::new(), coffres: Vec::new(), bureau: RepriseBureau::default() });
    };
    let partie = lire(sauvegarde::CLE_PARTIE).ok().flatten().as_deref().and_then(Partie::decoder);
    let mut colonnes = Vec::new();
    let liste = cles(sauvegarde::PREFIXE_COLONNES).unwrap_or_default();
    let mut blocs = 0;
    for cle in sauvegarde::lire_cles(&liste) {
        let (Some(c), Ok(Some(v))) = (sauvegarde::decoder_cle_colonne(cle), lire(cle)) else { continue };
        if let Some(m) = sauvegarde::decoder_colonne(&v) {
            blocs += m.len();
            colonnes.push((c, m));
        }
    }
    let joueur = lire(sauvegarde::CLE_JOUEUR).ok().flatten().as_deref().and_then(EtatJoueur::decoder);
    let mut coffres = Vec::new();
    let liste = cles(sauvegarde::PREFIXE_COFFRES).unwrap_or_default();
    for cle in sauvegarde::lire_cles(&liste) {
        let (Some(p), Ok(Some(v))) = (sauvegarde::decoder_cle_coffre(cle), lire(cle)) else { continue };
        if let Some(inv) = Inventaire::relire(&v) {
            coffres.push((p, inv));
        }
    }
    let bureau = reprendre_bureau();
    // Un instantané à chaque démarrage (les 8 derniers restent) : on peut revenir à une partie d'avant.
    let instantane = (s().magasin_instantane)(b"demarrage".as_ptr(), 9, 8);
    noter_etat();
    journal!(
        "Monde : partie reprise (graine {:#010x}, {} colonnes et {} blocs changes{}, {} coffres, {} documents, {} ecrans), instantane {}, {} ms\n",
        graine,
        colonnes.len(),
        blocs,
        if partie.is_some() { ", joueur" } else { "" },
        coffres.len(),
        bureau.docs.len(),
        bureau.ecrans.len(),
        instantane,
        (ns() - debut) / 1_000_000
    );
    Some(Reprise { graine, partie, joueur, colonnes, coffres, bureau })
}

/// Le bureau : fiches des documents (et texte des petits carnets), étiquettes des coffres, incinérateurs,
/// écrans.
fn reprendre_bureau() -> RepriseBureau {
    let mut r = RepriseBureau::default();
    let liste = cles(b"docs/").unwrap_or_default();
    for cle in sauvegarde::lire_cles(&liste) {
        let Some(id) = documents::decoder_cle_doc(cle) else { continue };
        let Some(d) = lire(cle).ok().flatten().and_then(|v| Doc::decoder(id, &v)) else { continue };
        if d.genre == Genre::Carnet && d.taille <= 64 * 1024 {
            let texte = lire(documents::cle_morceau(id, 0).as_bytes()).ok().flatten().unwrap_or_default();
            if let Ok(t) = alloc::string::String::from_utf8(texte) {
                r.textes.push((id, t));
            }
        }
        r.docs.push(d);
    }
    let liste = cles(documents::PREFIXE_ETIQUETTES).unwrap_or_default();
    for cle in sauvegarde::lire_cles(&liste) {
        let Some(p) = documents::decoder_position(cle, documents::PREFIXE_ETIQUETTES) else { continue };
        if let Some(e) = lire(cle).ok().flatten().and_then(|v| Etiquette::decoder(&v)) {
            r.etiquettes.push((p, e));
        }
    }
    r.corbeille = lire(documents::CLE_CORBEILLE).ok().flatten().map(|v| documents::decoder_corbeille(&v)).unwrap_or_default();
    let liste = cles(bureau::PREFIXE_ECRANS).unwrap_or_default();
    for cle in sauvegarde::lire_cles(&liste) {
        let Some(p) = documents::decoder_position(cle, bureau::PREFIXE_ECRANS) else { continue };
        if let Some((face, chemin)) = lire(cle).ok().flatten().and_then(|v| bureau::decoder_ecran(&v)) {
            r.ecrans.push((p, face, chemin));
        }
    }
    r
}

pub fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}

/// L'enregistreur peut prendre une transaction.
pub fn libre() -> bool {
    CONFIEE.load(Ordering::Acquire).is_null() && !ECRIT.load(Ordering::Acquire)
}

/// Confie une transaction à l'enregistreur (qui doit être libre).
pub fn confier(t: Transaction) {
    let p = Box::into_raw(Box::new(t.octets));
    if CONFIEE.compare_exchange(core::ptr::null_mut(), p, Ordering::AcqRel, Ordering::Relaxed).is_err() {
        drop(unsafe { Box::from_raw(p) });
        return;
    }
    SIGNAL.fetch_add(1, Ordering::Release);
    (s().reveiller)(SIGNAL.as_ptr());
}

/// État du magasin pour l'affichage : (octets utilisés, octets, numéro de transaction, instantanés, durée de
/// la dernière écriture en µs).
pub fn etat() -> (u64, u64, u64, u64, u64) {
    let v = |i: usize| ETAT[i].load(Ordering::Relaxed);
    (v(1) * 4096, v(0) * 4096, v(2), v(3), v(4))
}

extern "sysv64" fn tache(_: usize) {
    let mut vu = SIGNAL.load(Ordering::Acquire);
    loop {
        let p = CONFIEE.load(Ordering::Acquire);
        if p.is_null() {
            (s().attendre)(SIGNAL.as_ptr(), vu, 1000);
            vu = SIGNAL.load(Ordering::Acquire);
            continue;
        }
        ECRIT.store(true, Ordering::Release);
        CONFIEE.store(core::ptr::null_mut(), Ordering::Release);
        let t = unsafe { Box::from_raw(p) };
        let debut = ns();
        let r = ecrire(&t);
        ETAT[4].store((ns() - debut) / 1000, Ordering::Relaxed);
        if r < 0 && ERREURS.fetch_add(1, Ordering::Relaxed) < 5 {
            journal!("Monde : enregistrement refuse ({}){}\n", r, if r == services::PLEIN { ", magasin plein" } else { "" });
        }
        noter_etat();
        ECRIT.store(false, Ordering::Release);
    }
}

/// Lance l'enregistreur.
pub fn lancer() {
    (s().lancer)(tache, 0);
}
