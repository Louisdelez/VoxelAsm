//! Le circuit qui touche la machine du programme (appel `MONDE`, droit `DROIT_DOCUMENTS`) : savoir si elle est
//! alimentée, et alimenter ses voisins (une lampe, une porte, une autre machine…).
//!
//! ```ignore
//! if voxel::circuit::entree()? {
//!     voxel::circuit::sortie(true)?; // allume ce qui touche la machine
//! }
//! ```

use appels::EINVALIDE;
use appels::monde as m;

use crate::documents::demander;
use crate::{Erreur, Resultat};

/// La machine est-elle alimentée par un circuit ?
pub fn entree() -> Resultat<bool> {
    Ok(etat()?.0)
}

/// (entrée, sortie) : ce que le circuit donne à la machine, et ce que le programme y envoie.
pub fn etat() -> Resultat<(bool, bool)> {
    let r = demander(&[m::CIRCUIT_LIRE])?;
    match r[..] {
        [a, b, ..] => Ok((a != 0, b != 0)),
        _ => Err(Erreur(-EINVALIDE)),
    }
}

/// La machine alimente (ou non) ses six voisins.
pub fn sortie(v: bool) -> Resultat<()> {
    demander(&[m::CIRCUIT_ECRIRE, u8::from(v)]).map(|_| ())
}
