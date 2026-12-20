//! La maison d'un habitant, rangée dans le magasin du monde : son dossier personnel, un volume que le noyau
//! tient en mémoire (`services::maison`), par morceaux de [`MORCEAU`] octets sans les zéros de leur fin, scellés
//! comme toute valeur.
//!
//! Un morceau `k` est sous `maison/NOM/k.v`, où `v` change à chaque écriture ; `maison/NOM/index` dit quelle est
//! la bonne version de chacun. On range donc les nouveaux morceaux à côté des anciens, en autant de transactions
//! qu'il faut, et la dernière change l'index et efface les anciens : après une coupure de courant, la maison est
//! celle d'avant ou celle d'après, jamais un mélange. Ce que l'index ne nomme pas est un reste à effacer.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub use services::maison::MORCEAU;

const MARQUE: &[u8; 4] = b"VXM1";

/// Le préfixe des clés de la maison de cet habitant.
pub fn prefixe(nom: &str) -> String {
    format!("maison/{nom}/")
}

pub fn cle_index(nom: &str) -> String {
    format!("maison/{nom}/index")
}

pub fn cle(nom: &str, k: u32, version: u32) -> String {
    format!("maison/{nom}/{k}.{version}")
}

/// La version de chaque morceau gardé.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index(pub BTreeMap<u32, u32>);

impl Index {
    pub fn coder(&self) -> Vec<u8> {
        let mut v = MARQUE.to_vec();
        v.extend_from_slice(&(self.0.len() as u32).to_le_bytes());
        for (k, version) in &self.0 {
            v.extend_from_slice(&k.to_le_bytes());
            v.extend_from_slice(&version.to_le_bytes());
        }
        v
    }

    /// `None` s'il est abîmé.
    pub fn lire(d: &[u8]) -> Option<Index> {
        let d = d.strip_prefix(MARQUE)?;
        let (n, d) = d.split_first_chunk::<4>()?;
        if d.len() != 8 * u32::from_le_bytes(*n) as usize {
            return None;
        }
        let mot = |x: &[u8]| u32::from_le_bytes(x.try_into().unwrap());
        let t: BTreeMap<u32, u32> = d.chunks_exact(8).map(|x| (mot(&x[..4]), mot(&x[4..]))).collect();
        (t.len() * 8 == d.len()).then_some(Index(t))
    }

    /// La version sous laquelle écrire le morceau `k` maintenant.
    pub fn prochaine(&self, k: u32) -> u32 {
        self.0.get(&k).map_or(1, |v| v.wrapping_add(1))
    }

    /// Cette clé de la maison de `nom` est-elle encore utile ?
    pub fn nomme(&self, nom: &str, c: &[u8]) -> bool {
        c == cle_index(nom).as_bytes() || self.0.iter().any(|(k, v)| cle(nom, *k, *v).as_bytes() == c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index() {
        let mut i = Index::default();
        assert_eq!(Index::lire(&i.coder()), Some(i.clone()));
        assert_eq!(i.prochaine(3), 1);
        i.0.insert(3, 1);
        i.0.insert(70, u32::MAX);
        assert_eq!((i.prochaine(3), i.prochaine(70), i.prochaine(4)), (2, 0, 1));
        let d = i.coder();
        assert_eq!(Index::lire(&d), Some(i));
        // Abîmé : jamais pris pour une maison vide.
        for n in 0..d.len() {
            assert_eq!(Index::lire(&d[..n]), None);
        }
        assert_eq!(Index::lire(&[&d[..], &[0]].concat()), None);
        let double = [&b"VXM1\x02\0\0\0"[..], &[1, 0, 0, 0, 1, 0, 0, 0], &[1, 0, 0, 0, 2, 0, 0, 0]].concat();
        assert_eq!(Index::lire(&double), None);
    }

    #[test]
    fn restes() {
        let mut i = Index::default();
        i.0.insert(12, 5);
        assert!(i.nomme("ada", b"maison/ada/12.5") && i.nomme("ada", b"maison/ada/index"));
        assert!(!i.nomme("ada", b"maison/ada/12.6") && !i.nomme("ada", b"maison/ada/1.5") && !i.nomme("bob", b"maison/ada/12.5"));
        assert!(!prefixe("adam").starts_with(&prefixe("ada")));
    }
}
