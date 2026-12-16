//! Ce que le monde garde dans le magasin, et sa forme : la graine, la partie (joueur, heure, réglages) et les
//! blocs changés, colonne par colonne. Les transactions sont codées comme le veut `services` (`POSER`).
//!
//! Clés : `monde/graine`, `monde/partie`, `monde/colonnes/CX,CZ`. Entiers en petit-boutiste.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::joueur::Joueur;

pub const CLE_GRAINE: &[u8] = b"monde/graine";
pub const CLE_PARTIE: &[u8] = b"monde/partie";
pub const PREFIXE_COLONNES: &[u8] = b"monde/colonnes/";

/// Ce qui change sans cesse : le joueur et les réglages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Partie {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub lacet: f32,
    pub tangage: f32,
    pub vol: bool,
    pub temps: f32,
    pub choix: u8,
    pub distance: u8,
    pub hauteur: u8,
}

const VERSION_PARTIE: u8 = 1;
const TAILLE_PARTIE: usize = 1 + 3 * 8 + 3 * 4 + 4;

impl Partie {
    pub fn de(j: &Joueur, temps: f32, choix: usize, distance: i32, hauteur: usize) -> Partie {
        Partie {
            x: j.x,
            y: j.y,
            z: j.z,
            lacet: j.lacet,
            tangage: j.tangage,
            vol: j.vol,
            temps,
            choix: choix as u8,
            distance: distance as u8,
            hauteur: hauteur as u8,
        }
    }

    /// Place le joueur comme elle le dit.
    pub fn appliquer(&self, j: &mut Joueur) {
        j.x = self.x;
        j.y = self.y;
        j.z = self.z;
        j.vy = 0.0;
        j.lacet = self.lacet;
        j.tangage = self.tangage;
        j.vol = self.vol;
    }

    pub fn coder(&self) -> Vec<u8> {
        let mut d = Vec::with_capacity(TAILLE_PARTIE);
        d.push(VERSION_PARTIE);
        for v in [self.x, self.y, self.z] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for v in [self.lacet, self.tangage, self.temps] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&[u8::from(self.vol), self.choix, self.distance, self.hauteur]);
        d
    }

    pub fn decoder(d: &[u8]) -> Option<Partie> {
        if d.len() != TAILLE_PARTIE || d[0] != VERSION_PARTIE {
            return None;
        }
        let f64_ = |o: usize| f64::from_le_bytes(d[o..o + 8].try_into().unwrap());
        let f32_ = |o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let p = Partie {
            x: f64_(1),
            y: f64_(9),
            z: f64_(17),
            lacet: f32_(25),
            tangage: f32_(29),
            temps: f32_(33),
            vol: d[37] != 0,
            choix: d[38],
            distance: d[39],
            hauteur: d[40],
        };
        let fini = [p.x, p.y, p.z, f64::from(p.lacet), f64::from(p.tangage), f64::from(p.temps)].iter().all(|v| v.is_finite());
        fini.then_some(p)
    }
}

pub fn coder_graine(g: u32) -> [u8; 4] {
    g.to_le_bytes()
}

pub fn decoder_graine(d: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(d.try_into().ok()?))
}

pub fn cle_colonne(cx: i32, cz: i32) -> String {
    format!("monde/colonnes/{cx},{cz}")
}

pub fn decoder_cle_colonne(cle: &[u8]) -> Option<(i32, i32)> {
    let reste = core::str::from_utf8(cle.strip_prefix(PREFIXE_COLONNES)?).ok()?;
    let (a, b) = reste.split_once(',')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Blocs changés d'une colonne : (index du bloc, bloc), 3 octets chacun.
pub fn coder_colonne(m: &[(u16, u8)]) -> Vec<u8> {
    let mut d = Vec::with_capacity(m.len() * 3);
    for &(i, b) in m {
        d.extend_from_slice(&i.to_le_bytes());
        d.push(b);
    }
    d
}

pub fn decoder_colonne(d: &[u8]) -> Option<Vec<(u16, u8)>> {
    if d.len() % 3 != 0 {
        return None;
    }
    let m: Vec<(u16, u8)> = d.chunks(3).map(|c| (u16::from_le_bytes([c[0], c[1]]), c[2])).collect();
    m.iter().all(|&(i, _)| (i as usize) < 16 * 16 * crate::carte::HAUTEUR as usize).then_some(m)
}

/// Une transaction en préparation (forme de `services`).
#[derive(Default)]
pub struct Transaction {
    pub octets: Vec<u8>,
    pub ops: usize,
}

impl Transaction {
    pub fn poser(&mut self, cle: &[u8], valeur: &[u8]) {
        self.octets.push(services::POSER);
        self.octets.extend_from_slice(&(cle.len() as u16).to_le_bytes());
        self.octets.extend_from_slice(&(valeur.len() as u32).to_le_bytes());
        self.octets.extend_from_slice(cle);
        self.octets.extend_from_slice(valeur);
        self.ops += 1;
    }

    pub fn supprimer(&mut self, cle: &[u8]) {
        self.octets.push(services::SUPPRIMER);
        self.octets.extend_from_slice(&(cle.len() as u16).to_le_bytes());
        self.octets.extend_from_slice(&0u32.to_le_bytes());
        self.octets.extend_from_slice(cle);
        self.ops += 1;
    }

    pub fn vide(&self) -> bool {
        self.ops == 0
    }
}

/// Les clés renvoyées par `magasin_cles` (longueur u16, octets, à la suite).
pub fn lire_cles(mut d: &[u8]) -> Vec<&[u8]> {
    let mut cles = Vec::new();
    while d.len() >= 2 {
        let n = usize::from(u16::from_le_bytes([d[0], d[1]]));
        if d.len() < 2 + n {
            break;
        }
        cles.push(&d[2..2 + n]);
        d = &d[2 + n..];
    }
    cles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aller_retour() {
        let mut j = Joueur::new((12.5, 40.0, -7.25));
        j.lacet = 1.25;
        j.vol = true;
        let p = Partie::de(&j, 333.5, 4, 8, 3);
        let d = p.coder();
        assert_eq!(Partie::decoder(&d), Some(p));
        assert_eq!(Partie::decoder(&d[1..]), None);
        let mut k = Joueur::new((0.0, 0.0, 0.0));
        p.appliquer(&mut k);
        assert_eq!((k.x, k.y, k.z, k.lacet, k.vol), (j.x, j.y, j.z, j.lacet, j.vol));

        let m = alloc::vec![(0u16, 3u8), (16383, 9), (700, 0)];
        assert_eq!(decoder_colonne(&coder_colonne(&m)), Some(m));
        assert_eq!(decoder_colonne(&[0, 0x40, 1]), None);
        assert_eq!(decoder_cle_colonne(cle_colonne(-3, 17).as_bytes()), Some((-3, 17)));
        assert_eq!(decoder_cle_colonne(b"monde/partie"), None);

        let mut t = Transaction::default();
        t.poser(b"a", b"xyz");
        t.supprimer(b"bc");
        let mut d = &t.octets[..];
        assert_eq!(services::lire_op(&mut d), Some((services::POSER, &b"a"[..], &b"xyz"[..])));
        assert_eq!(services::lire_op(&mut d), Some((services::SUPPRIMER, &b"bc"[..], &b""[..])));
        assert!(d.is_empty());
        assert_eq!(lire_cles(&[1, 0, b'k', 2, 0, b'a', b'b']), alloc::vec![&b"k"[..], &b"ab"[..]]);
    }
}
