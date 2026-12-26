//! Le magasin du monde, chiffré : toute lecture et toute écriture du moteur passent par ici. Les valeurs sont
//! scellées (`monde::comptes::Sceau`) avec la clé maîtresse ouverte par le mot de passe de l'habitant ; seules
//! les clés de `comptes::en_clair` restent lisibles sans elle.
//!
//! Un monde d'avant les comptes (valeurs en clair) se chiffre à l'arrivée de son premier habitant : la marque
//! `securite/migration` est écrite avec le compte, puis les valeurs sont scellées par lots ; tant qu'elle est là,
//! une valeur en clair est encore acceptée (et la reprise continue le travail après une coupure). Ensuite, une
//! valeur non scellée ou abîmée est refusée (lue comme absente) : on ne peut pas glisser une valeur dans le
//! magasin sans la clé.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use monde::comptes::{self, Sceau};
use monde::sauvegarde::{self, Transaction};

use crate::journal;
use crate::systeme::s;

static SCEAU: AtomicPtr<Sceau> = AtomicPtr::new(core::ptr::null_mut());
static MIGRATION: AtomicBool = AtomicBool::new(false);
static REFUSEES: AtomicU32 = AtomicU32::new(0);

/// La clé du monde est ouverte : désormais tout est scellé.
pub fn installer(maitre: &[u8; 32]) {
    // Posé une fois pour toutes (un ancien sceau, s'il y en avait un, reste en mémoire : d'autres tâches
    // peuvent encore s'en servir).
    let p = Box::into_raw(Box::new(Sceau::new(maitre)));
    SCEAU.store(p, Ordering::Release);
}

fn sceau() -> Option<&'static Sceau> {
    let p = SCEAU.load(Ordering::Acquire);
    // SAFETY: posé une fois par `installer`, jamais libéré.
    (!p.is_null()).then(|| unsafe { &*p })
}

pub fn ouvert() -> bool {
    sceau().is_some()
}

pub fn empreinte() -> [u8; 8] {
    sceau().map_or([0; 8], |s| s.empreinte)
}

/// 12 octets de hasard (le nonce d'un sceau).
pub fn nonce() -> [u8; 12] {
    let (a, b) = ((s().aleatoire)(), (s().aleatoire)());
    let mut n = [0u8; 12];
    n[..8].copy_from_slice(&a.to_le_bytes());
    n[8..].copy_from_slice(&b.to_le_bytes()[..4]);
    n
}

pub fn hasard<const N: usize>() -> [u8; N] {
    let mut r = [0u8; N];
    for c in r.chunks_mut(8) {
        let v = (s().aleatoire)().to_le_bytes();
        c.copy_from_slice(&v[..c.len()]);
    }
    r
}

/// Une valeur telle qu'elle est sur le disque ; `Err` sans magasin.
pub fn lire_brut(cle: &[u8]) -> Result<Option<Vec<u8>>, i64> {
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

/// Une valeur, ouverte ; une valeur qui n'est pas du monde (non scellée, abîmée, d'une autre clé) est absente.
pub fn lire(cle: &[u8]) -> Result<Option<Vec<u8>>, i64> {
    Ok(lire_brut(cle)?.and_then(|v| desceller(cle, &v)))
}

/// La valeur de chacune de ces clés (comme les rend [`cles`]), ouverte et donnée à `f` dans l'ordre du disque : bien
/// plus rapide qu'une par une. Celles que [`lire`] dirait absentes sont passées. `f` ne se sert pas du magasin.
pub fn lire_liste<F: FnMut(&[u8], Vec<u8>)>(liste: &[u8], mut f: F) {
    extern "sysv64" fn recevoir<F: FnMut(&[u8], Vec<u8>)>(f: *mut u8, cle: *const u8, n: usize, valeur: *const u8, taille: usize) {
        // SAFETY: `f` est la fermeture passée plus bas, vivante et à nous seuls pendant l'appel ; le noyau donne des
        // tranches valables jusqu'au retour.
        let (f, cle, v) = unsafe { (&mut *f.cast::<F>(), core::slice::from_raw_parts(cle, n), core::slice::from_raw_parts(valeur, taille)) };
        if let Some(o) = desceller(cle, v) {
            f(cle, o);
        }
    }
    (s().magasin_lire_liste)(liste.as_ptr(), liste.len(), recevoir::<F>, (&raw mut f).cast());
}

/// Ouvre une valeur lue du magasin.
fn desceller(cle: &[u8], v: &[u8]) -> Option<Vec<u8>> {
    if comptes::en_clair(cle) {
        return Some(v.to_vec());
    }
    if let Some(o) = sceau().and_then(|s| s.ouvrir(cle, v)) {
        return Some(o);
    }
    if MIGRATION.load(Ordering::Relaxed) || !ouvert() {
        // Un monde qui n'est pas encore (ou pas encore tout) chiffré.
        return (!ouvert() || !comptes::scellee(v)).then(|| v.to_vec());
    }
    if REFUSEES.fetch_add(1, Ordering::Relaxed) < 8 {
        journal!("Surete : valeur refusee ({}) : {}\n", if comptes::scellee(v) { "sceau faux" } else { "pas scellee" }, crate::jeu::ascii(&alloc::string::String::from_utf8_lossy(cle)));
        crate::habitants::alerte(alloc::format!("valeur refusée dans le magasin : {}", alloc::string::String::from_utf8_lossy(cle)));
    }
    None
}

/// Les clés de ce préfixe (longueur u16, octets, à la suite).
pub fn cles(prefixe: &[u8]) -> Result<Vec<u8>, i64> {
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

/// Écrit une transaction (forme de `services`), ses valeurs scellées. Rend son numéro ou une erreur.
pub fn ecrire(octets: &[u8]) -> i64 {
    let Some(sc) = sceau() else { return (s().magasin_ecrire)(octets.as_ptr(), octets.len()) };
    let mut t = Transaction::default();
    let mut d = octets;
    while !d.is_empty() {
        let Some((genre, cle, valeur)) = services::lire_op(&mut d) else { return services::appels::EINVALIDE.wrapping_neg() };
        if genre == services::POSER {
            if comptes::en_clair(cle) {
                t.poser(cle, valeur);
            } else {
                t.poser(cle, &sc.sceller(cle, valeur, nonce()));
            }
        } else {
            t.supprimer(cle);
        }
    }
    (s().magasin_ecrire)(t.octets.as_ptr(), t.octets.len())
}

/// Les clés que le monde écrit (les autres, comme celles des essais du noyau, ne sont pas à lui).
fn du_monde(cle: &[u8]) -> bool {
    [&b"monde/"[..], b"docs/", b"habitants/", b"securite/journal", b"caisson/", b"machine/", b"maison/"].iter().any(|p| cle.starts_with(p))
}

/// Un monde écrit avant les comptes : des valeurs du monde en clair.
pub fn ancien_monde() -> bool {
    matches!(lire_brut(sauvegarde::CLE_GRAINE), Ok(Some(v)) if !comptes::scellee(&v))
}

/// Une migration est en cours (marque dans le magasin).
pub fn migration_en_cours() -> bool {
    matches!(lire_brut(comptes::CLE_MIGRATION), Ok(Some(_)))
}

/// Scelle tout ce qui est encore en clair, par lots, puis retire la marque. Rend le nombre de valeurs scellées.
pub fn migrer() -> Result<usize, i64> {
    let Some(sc) = sceau() else { return Err(services::appels::EINVALIDE.wrapping_neg()) };
    MIGRATION.store(true, Ordering::Relaxed);
    let liste = cles(b"")?;
    let mut t = Transaction::default();
    let mut n = 0;
    for cle in sauvegarde::lire_cles(&liste) {
        if !du_monde(cle) || comptes::en_clair(cle) {
            continue;
        }
        let Some(v) = lire_brut(cle)? else { continue };
        if sc.ouvrir(cle, &v).is_some() {
            continue;
        }
        t.poser(cle, &sc.sceller(cle, &v, nonce()));
        n += 1;
        if t.octets.len() > 1 << 20 {
            let r = (s().magasin_ecrire)(t.octets.as_ptr(), t.octets.len());
            if r < 0 {
                return Err(r);
            }
            t = Transaction::default();
        }
    }
    t.supprimer(comptes::CLE_MIGRATION);
    let r = (s().magasin_ecrire)(t.octets.as_ptr(), t.octets.len());
    if r < 0 {
        return Err(r);
    }
    MIGRATION.store(false, Ordering::Relaxed);
    Ok(n)
}

/// Une migration reprise après une coupure.
pub fn marquer_migration() {
    MIGRATION.store(true, Ordering::Relaxed);
}
