//! Les emplacements du système (A et B, voir `demarrage::ab`) vus du noyau : les chemins `/SYSTEME/…` (le
//! système qui tourne) et `/RELEVE/…` (l'autre emplacement, où s'écrit une mise à jour) sur le volume de
//! démarrage ; l'essai d'une mise à jour, sa confirmation quand le monde tourne, ou le retour à l'emplacement
//! actif quand elle ne démarre pas.

extern crate alloc;

use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use demarrage::ab::{self, Etat};
use demarrage::InfosDemarrage;

use crate::{horloge, stockage, taches};

static EMPLACEMENT: AtomicU8 = AtomicU8::new(0);
static ESSAI: AtomicBool = AtomicBool::new(false);
static REPLI: AtomicU8 = AtomicU8::new(0);
static CONFIRME: AtomicBool = AtomicBool::new(false);

/// Un système essayé qui n'est pas confirmé dans ce délai est abandonné (la machine redémarre sur l'actif).
const DELAI_CONFIRMATION_S: u64 = 180;

pub fn init(infos: &InfosDemarrage) {
    EMPLACEMENT.store(infos.emplacement, Ordering::Relaxed);
    ESSAI.store(infos.essai != 0, Ordering::Relaxed);
    REPLI.store(infos.repli, Ordering::Relaxed);
    let e = infos.emplacement;
    if e == 0 {
        journal!("Systeme : range a l'ancienne (sans emplacement)\n");
    } else if infos.essai != 0 {
        journal!("Systeme : emplacement {} (essai d'une mise a jour, a confirmer)\n", e as char);
        taches::lancer("essai-systeme", surveiller, 0);
    } else {
        journal!("Systeme : emplacement {}\n", e as char);
    }
    if infos.repli != 0 {
        journal!("Systeme : la mise a jour en {} n'a pas demarre : retour a {}\n", infos.repli as char, e as char);
    }
}

/// L'emplacement qui tourne (`b'A'`, `b'B'`, 0 sans emplacement).
pub fn emplacement() -> u8 {
    EMPLACEMENT.load(Ordering::Relaxed)
}

pub fn en_essai() -> bool {
    ESSAI.load(Ordering::Relaxed) && !CONFIRME.load(Ordering::Relaxed)
}

/// La relève abandonnée à ce démarrage (0 sinon).
pub fn repli() -> u8 {
    REPLI.load(Ordering::Relaxed)
}

/// `/SYSTEME/x` → `/VOXELASM/A/x` (l'emplacement qui tourne), `/RELEVE/x` → `/VOXELASM/B/x` (l'autre) ; les
/// autres chemins ne changent pas. `None` : `/RELEVE` sans emplacement.
pub fn traduire(chemin: &str) -> Option<String> {
    let e = emplacement();
    let prefixe = |nom: &str| {
        let n = nom.len();
        (chemin.len() >= n && chemin[..n].eq_ignore_ascii_case(nom) && matches!(chemin.as_bytes().get(n), None | Some(b'/')))
            .then(|| &chemin[n..])
    };
    if let Some(reste) = prefixe("/SYSTEME") {
        return Some(if e == 0 { format!("/VOXELASM{reste}") } else { format!("/VOXELASM/{}{reste}", e as char) });
    }
    if let Some(reste) = prefixe("/RELEVE") {
        return (e != 0).then(|| format!("/VOXELASM/{}{reste}", ab::autre(e) as char));
    }
    Some(String::from(chemin))
}

fn lire_etat() -> Etat {
    stockage::demarrage().and_then(|v| v.lire(ab::CHEMIN_ETAT).ok()).map(|t| Etat::lire(&t)).unwrap_or_default()
}

fn ecrire_etat(e: &Etat) -> bool {
    let mut t = [0u8; ab::ETAT_MAX];
    let n = e.ecrire(&mut t);
    stockage::demarrage().is_some_and(|v| v.ecrire(ab::CHEMIN_ETAT, &t[..n]).is_ok())
}

/// Une mise à jour est écrite dans la relève : elle sera essayée au prochain démarrage.
pub fn essayer() -> Result<(), &'static str> {
    let e = emplacement();
    if e == 0 {
        return Err("systeme sans emplacement");
    }
    let mut etat = lire_etat();
    // L'état peut dater d'avant : c'est l'emplacement qui tourne qui est actif.
    etat.actif = e;
    if !ecrire_etat(&etat.essayer()) {
        return Err("etat non ecrit");
    }
    journal!("Systeme : mise a jour prete en {}, essayee au prochain demarrage\n", ab::autre(e) as char);
    Ok(())
}

/// Le système essayé fonctionne (le monde tourne) : il devient l'emplacement actif.
pub fn confirmer() {
    if !ESSAI.load(Ordering::Relaxed) || CONFIRME.swap(true, Ordering::Relaxed) {
        return;
    }
    let e = emplacement();
    if ecrire_etat(&lire_etat().confirmer(e)) {
        journal!("Systeme : emplacement {} confirme, il devient l'actif\n", e as char);
    } else {
        journal!("Systeme : confirmation de {} non ecrite\n", e as char);
    }
}

/// Le système essayé ne fonctionne pas : retour à l'emplacement actif, et la machine redémarre.
pub fn echouer(raison: &str) -> ! {
    let e = emplacement();
    journal!("Systeme : l'essai de {} echoue ({}), retour a l'emplacement actif\n", e as char, raison);
    let etat = lire_etat();
    if !ecrire_etat(&etat.echouer(e)) {
        journal!("Systeme : etat non ecrit (le chargeur epuisera les essais)\n");
    }
    horloge::attendre_us(500_000);
    crate::alimentation::redemarrer()
}

/// Un système essayé doit se confirmer à temps.
fn surveiller(_: usize) {
    let debut = horloge::ns();
    while horloge::ns() - debut < DELAI_CONFIRMATION_S * 1_000_000_000 {
        if CONFIRME.load(Ordering::Relaxed) {
            return;
        }
        taches::dormir_ms(1000);
    }
    if !CONFIRME.load(Ordering::Relaxed) {
        echouer("pas de confirmation");
    }
}
