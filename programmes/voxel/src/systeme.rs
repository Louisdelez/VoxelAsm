//! Les emplacements du système (`/SYSTEME` : celui qui tourne ; `/RELEVE` : l'autre, où s'écrit une mise à jour)
//! et l'essai d'une mise à jour au prochain démarrage (voir `appels::systeme`).

use alloc::format;
use alloc::string::String;

use appels::SYSTEME;

use crate::Resultat;
use crate::appel::{appel1, resultat};
use crate::fichier;

/// L'état des emplacements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Etat {
    /// L'emplacement qui tourne (`'A'`, `'B'`), `None` pour un système sans emplacement.
    pub emplacement: Option<char>,
    pub releve: Option<char>,
    /// Ce système est une mise à jour à l'essai.
    pub essai: bool,
    /// La relève abandonnée à ce démarrage (elle n'a pas démarré).
    pub repli: Option<char>,
}

pub fn etat() -> Etat {
    let v = appel1(SYSTEME, appels::systeme::ETAT).max(0) as u64;
    let lettre = |o: u64| char::from_u32((o & 0xFF) as u32).filter(|&c| c == 'A' || c == 'B');
    Etat { emplacement: lettre(v), releve: lettre(v >> 8), essai: v >> 16 & 1 == 1, repli: lettre(v >> 24) }
}

/// Essayer la relève au prochain démarrage.
pub fn essayer() -> Resultat<()> {
    resultat(appel1(SYSTEME, appels::systeme::ESSAYER)).map(|_| ())
}

/// Vide un dossier (récursivement), sans le supprimer.
pub fn vider(dossier: &str) -> Resultat<()> {
    for nom in fichier::dossier(dossier)? {
        let nom = nom.split('\t').next().unwrap_or("");
        if let Some(d) = nom.strip_suffix('/') {
            let chemin = format!("{dossier}/{d}");
            vider(&chemin)?;
            fichier::supprimer(&chemin)?;
        } else if !nom.is_empty() {
            fichier::supprimer(&format!("{dossier}/{nom}"))?;
        }
    }
    Ok(())
}

/// Copie un dossier (récursivement) ; rend le nombre d'octets copiés.
pub fn copier(source: &str, cible: &str) -> Resultat<u64> {
    let _ = fichier::creer_dossier(cible);
    let mut total = 0;
    for nom in fichier::dossier(source)? {
        let nom = nom.split('\t').next().unwrap_or("");
        if let Some(d) = nom.strip_suffix('/') {
            total += copier(&format!("{source}/{d}"), &format!("{cible}/{d}"))?;
        } else if !nom.is_empty() {
            let donnees = fichier::lire(&format!("{source}/{nom}"))?;
            fichier::ecrire(&format!("{cible}/{nom}"), &donnees)?;
            total += donnees.len() as u64;
        }
    }
    Ok(total)
}

/// Prépare la relève : une copie exacte du système qui tourne, prête à recevoir les fichiers d'une mise à jour.
pub fn preparer_releve() -> Result<u64, String> {
    let _ = fichier::creer_dossier("/RELEVE");
    vider("/RELEVE").map_err(|e| format!("relève : {e}"))?;
    copier("/SYSTEME", "/RELEVE").map_err(|e| format!("copie du système : {e}"))
}
