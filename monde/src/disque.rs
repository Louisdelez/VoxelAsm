//! Le disque d'un caisson, rangé dans le magasin du monde : des morceaux de [`MORCEAU`] octets, chacun sous sa
//! clé (`caisson/X,Y,Z/K`, la position de la machine et le numéro du morceau), scellés comme toute valeur. Un
//! morceau jamais écrit, ou remis tout à zéro, n'est pas gardé : il se lit en zéros. Le disque disparaît avec la
//! machine.
//!
//! Aussi, sous `machine/X,Y,Z/PROGRAMME`, ce que garde le programme d'une machine (appel `MONDE`, demandes
//! `MEMOIRE_…` : l'historique du terminal, par exemple) ; il s'efface de même.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::documents::Position;

/// La taille d'un morceau.
pub const MORCEAU: usize = 64 * 1024;

/// Le préfixe des clés du disque de la machine `p`.
pub fn prefixe(p: Position) -> String {
    format!("caisson/{},{},{}/", p.0, p.1, p.2)
}

/// La clé du morceau `k` du disque de la machine `p`.
pub fn cle(p: Position, k: u64) -> String {
    format!("caisson/{},{},{}/{k}", p.0, p.1, p.2)
}

/// Le préfixe de ce que gardent les programmes de la machine `p`.
pub fn prefixe_memoire(p: Position) -> String {
    format!("machine/{},{},{}/", p.0, p.1, p.2)
}

/// La clé de ce que garde le programme `nom` dans la machine `p`.
pub fn cle_memoire(p: Position, nom: &str) -> String {
    format!("{}{}", prefixe_memoire(p), nom.to_uppercase())
}

/// Les morceaux touchés par `longueur` octets depuis `decalage` : (numéro, début dans le morceau, octets).
pub fn decouper(decalage: u64, longueur: u64) -> Vec<(u64, usize, usize)> {
    let mut v = Vec::new();
    let mut p = decalage;
    let fin = decalage.saturating_add(longueur);
    while p < fin {
        let k = p / MORCEAU as u64;
        let debut = (p % MORCEAU as u64) as usize;
        let n = ((MORCEAU - debut) as u64).min(fin - p) as usize;
        v.push((k, debut, n));
        p += n as u64;
    }
    v
}

/// Un morceau tel qu'il se garde : `None` s'il n'est fait que de zéros (on efface sa clé).
pub fn a_garder(m: &[u8]) -> Option<&[u8]> {
    m.iter().any(|&b| b != 0).then_some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoupe() {
        assert_eq!(decouper(0, 4096), [(0, 0, 4096)]);
        assert_eq!(decouper(65536 - 512, 1024), [(0, 65024, 512), (1, 0, 512)]);
        assert_eq!(decouper(3 * 65536, 3 * 65536), [(3, 0, 65536), (4, 0, 65536), (5, 0, 65536)]);
        assert!(decouper(10, 0).is_empty());
        let total: usize = decouper(12345, 1 << 20).iter().map(|x| x.2).sum();
        assert_eq!(total, 1 << 20);
    }

    #[test]
    fn cles() {
        assert_eq!(cle((1, -2, 3), 7), "caisson/1,-2,3/7");
        assert!(cle((1, -2, 3), 7).starts_with(&prefixe((1, -2, 3))));
        assert_eq!(cle_memoire((1, -2, 3), "Terminal"), "machine/1,-2,3/TERMINAL");
        assert!(!prefixe_memoire((1, 2, 34)).starts_with(&prefixe_memoire((1, 2, 3))));
        assert_eq!(a_garder(&[0; 16]), None);
        assert!(a_garder(&[0, 0, 1]).is_some());
    }
}
