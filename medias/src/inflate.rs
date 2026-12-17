//! Décompression « deflate » (RFC 1951) et son enveloppe zlib (RFC 1950), pour PNG.
//!
//! Les codes de Huffman sont lus par une table de 10 bits (les codes plus longs sont finis bit à bit).

use alloc::vec;
use alloc::vec::Vec;

use crate::{Erreur, Resultat};

struct Bits<'a> {
    d: &'a [u8],
    i: usize,
    tampon: u64,
    n: u32,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self {
        Bits { d, i: 0, tampon: 0, n: 0 }
    }

    fn remplir(&mut self) {
        while self.n <= 56 {
            let Some(&o) = self.d.get(self.i) else { break };
            self.tampon |= u64::from(o) << self.n;
            self.i += 1;
            self.n += 8;
        }
    }

    fn lire(&mut self, k: u32) -> Resultat<u32> {
        if k == 0 {
            return Ok(0);
        }
        if self.n < k {
            self.remplir();
            if self.n < k {
                return Err(Erreur::Tronque);
            }
        }
        let v = (self.tampon & ((1u64 << k) - 1)) as u32;
        self.tampon >>= k;
        self.n -= k;
        Ok(v)
    }

    /// Les bits sans les consommer (zéros au-delà de la fin).
    fn voir(&mut self, k: u32) -> u32 {
        if self.n < k {
            self.remplir();
        }
        (self.tampon & ((1u64 << k) - 1)) as u32
    }

    fn sauter(&mut self, k: u32) -> Resultat<()> {
        if self.n < k {
            return Err(Erreur::Tronque);
        }
        self.tampon >>= k;
        self.n -= k;
        Ok(())
    }

    /// Jusqu'à l'octet suivant ; rend la position dans les données.
    fn aligner(&mut self) -> usize {
        let r = self.n % 8;
        self.tampon >>= r;
        self.n -= r;
        self.i - (self.n / 8) as usize
    }
}

const RAPIDE: u32 = 10;

struct Huffman {
    compte: [u16; 16],
    symboles: Vec<u16>,
    /// Pour chaque suite de 10 bits (lus dans l'ordre du flux) : symbole et longueur, ou 0.
    table: Vec<u32>,
}

impl Huffman {
    fn new(longueurs: &[u8]) -> Resultat<Huffman> {
        let mut compte = [0u16; 16];
        for &l in longueurs {
            compte[usize::from(l)] += 1;
        }
        compte[0] = 0;
        // Pas plus de codes que possible.
        let mut reste: i32 = 1;
        for &c in &compte[1..] {
            reste <<= 1;
            reste -= i32::from(c);
            if reste < 0 {
                return Err(Erreur::Invalide("codes de Huffman trop nombreux"));
            }
        }
        let mut debut = [0u16; 16];
        for l in 1..15 {
            debut[l + 1] = debut[l] + compte[l];
        }
        let mut symboles = vec![0u16; longueurs.len()];
        for (s, &l) in longueurs.iter().enumerate() {
            if l != 0 {
                symboles[usize::from(debut[usize::from(l)])] = s as u16;
                debut[usize::from(l)] += 1;
            }
        }
        // Table rapide : codes canoniques, bits inversés (le flux donne le bit de poids fort du code d'abord).
        let mut table = vec![0u32; 1 << RAPIDE];
        let mut code = 0u32;
        let mut k = 0usize;
        for l in 1..=15u32 {
            for _ in 0..compte[l as usize] {
                if l <= RAPIDE {
                    let inverse = code.reverse_bits() >> (32 - l);
                    let mut j = inverse;
                    while j < (1 << RAPIDE) {
                        table[j as usize] = (u32::from(symboles[k]) << 4) | l;
                        j += 1 << l;
                    }
                }
                code += 1;
                k += 1;
            }
            code <<= 1;
        }
        Ok(Huffman { compte, symboles, table })
    }

    fn decoder(&self, b: &mut Bits) -> Resultat<u16> {
        let t = self.table[b.voir(RAPIDE) as usize];
        if t != 0 {
            b.sauter(t & 0xF)?;
            return Ok((t >> 4) as u16);
        }
        // Code plus long : bit à bit.
        let (mut code, mut premier, mut indice) = (0i32, 0i32, 0i32);
        for l in 1..16 {
            code |= b.lire(1)? as i32;
            let c = i32::from(self.compte[l]);
            if code - c < premier {
                return self.symboles.get((indice + code - premier) as usize).copied().ok_or(Erreur::Invalide("code de Huffman"));
            }
            indice += c;
            premier += c;
            premier <<= 1;
            code <<= 1;
        }
        Err(Erreur::Invalide("code de Huffman"))
    }
}

const BASE_LONGUEUR: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const BITS_LONGUEUR: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const BASE_DISTANCE: [u16; 30] =
    [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const BITS_DISTANCE: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

/// Décompresse un flux deflate ; au plus `max` octets. Rend les octets et la place de la fin du flux.
pub fn inflate(d: &[u8], max: usize) -> Resultat<(Vec<u8>, usize)> {
    let mut b = Bits::new(d);
    let mut s: Vec<u8> = Vec::new();
    loop {
        let dernier = b.lire(1)?;
        match b.lire(2)? {
            0 => {
                b.aligner();
                let n = b.lire(16)?;
                let nn = b.lire(16)?;
                if n != !nn & 0xFFFF {
                    return Err(Erreur::Invalide("bloc stocké"));
                }
                if s.len() + n as usize > max {
                    return Err(Erreur::TropGrand);
                }
                for _ in 0..n {
                    s.push(b.lire(8)? as u8);
                }
            }
            1 => {
                let mut l = [0u8; 288];
                l[..144].fill(8);
                l[144..256].fill(9);
                l[256..280].fill(7);
                l[280..].fill(8);
                let lit = Huffman::new(&l)?;
                let dist = Huffman::new(&[5u8; 30])?;
                bloc(&mut b, &mut s, &lit, &dist, max)?;
            }
            2 => {
                let hlit = b.lire(5)? as usize + 257;
                let hdist = b.lire(5)? as usize + 1;
                let hclen = b.lire(4)? as usize + 4;
                const ORDRE: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let mut lc = [0u8; 19];
                for &o in &ORDRE[..hclen] {
                    lc[o] = b.lire(3)? as u8;
                }
                let codes = Huffman::new(&lc)?;
                let mut l = vec![0u8; hlit + hdist];
                let mut i = 0;
                while i < l.len() {
                    let sym = codes.decoder(&mut b)?;
                    let (valeur, n) = match sym {
                        0..=15 => (sym as u8, 1),
                        16 => {
                            let p = *l.get(i.wrapping_sub(1)).ok_or(Erreur::Invalide("répétition sans longueur"))?;
                            (p, 3 + b.lire(2)? as usize)
                        }
                        17 => (0, 3 + b.lire(3)? as usize),
                        18 => (0, 11 + b.lire(7)? as usize),
                        _ => return Err(Erreur::Invalide("code de longueur")),
                    };
                    if i + n > l.len() {
                        return Err(Erreur::Invalide("trop de longueurs"));
                    }
                    l[i..i + n].fill(valeur);
                    i += n;
                }
                if l[256] == 0 {
                    return Err(Erreur::Invalide("pas de fin de bloc"));
                }
                let lit = Huffman::new(&l[..hlit])?;
                let dist = Huffman::new(&l[hlit..])?;
                bloc(&mut b, &mut s, &lit, &dist, max)?;
            }
            _ => return Err(Erreur::Invalide("type de bloc")),
        }
        if dernier == 1 {
            let fin = b.aligner();
            return Ok((s, fin));
        }
    }
}

fn bloc(b: &mut Bits, s: &mut Vec<u8>, lit: &Huffman, dist: &Huffman, max: usize) -> Resultat<()> {
    loop {
        let sym = lit.decoder(b)?;
        match sym {
            0..=255 => {
                if s.len() >= max {
                    return Err(Erreur::TropGrand);
                }
                s.push(sym as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let k = usize::from(sym - 257);
                let longueur = usize::from(BASE_LONGUEUR[k]) + b.lire(u32::from(BITS_LONGUEUR[k]))? as usize;
                let ds = usize::from(dist.decoder(b)?);
                if ds >= 30 {
                    return Err(Erreur::Invalide("code de distance"));
                }
                let distance = usize::from(BASE_DISTANCE[ds]) + b.lire(u32::from(BITS_DISTANCE[ds]))? as usize;
                if distance > s.len() {
                    return Err(Erreur::Invalide("distance trop grande"));
                }
                if s.len() + longueur > max {
                    return Err(Erreur::TropGrand);
                }
                let debut = s.len() - distance;
                for k in 0..longueur {
                    let o = s[debut + k];
                    s.push(o);
                }
            }
            _ => return Err(Erreur::Invalide("code de longueur")),
        }
    }
}

/// Décompresse un flux zlib (en-tête, deflate, somme Adler-32 vérifiée) ; au plus `max` octets.
pub fn zlib(d: &[u8], max: usize) -> Resultat<Vec<u8>> {
    let (&cmf, &flg) = (d.first().ok_or(Erreur::Tronque)?, d.get(1).ok_or(Erreur::Tronque)?);
    if cmf & 0xF != 8 || (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return Err(Erreur::Invalide("en-tête zlib"));
    }
    if flg & 0x20 != 0 {
        return Err(Erreur::NonGere("dictionnaire zlib"));
    }
    let (s, fin) = inflate(&d[2..], max)?;
    let somme = crate::u32_be(d, 2 + fin)?;
    if somme != adler32(&s) {
        return Err(Erreur::Invalide("somme Adler-32"));
    }
    Ok(s)
}

pub fn adler32(d: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for c in d.chunks(5552) {
        for &o in c {
            a += u32::from(o);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deflate() {
        // Les trois sortes de blocs, faites par le zlib de Python (medias/essais/inflate-*.z).
        for (nom, attendu) in [("inflate-stocke.z", 0usize), ("inflate-fixe.z", 1), ("inflate-dynamique.z", 2)] {
            let z = crate::essai::fichier(nom);
            let s = zlib(&z, 1 << 24).unwrap_or_else(|e| panic!("{nom} : {e}"));
            let ref_ = crate::essai::fichier(&alloc::format!("{}.brut", &nom[..nom.len() - 2]));
            assert_eq!(s, ref_, "{nom} ({attendu})");
        }
        let z = crate::essai::fichier("inflate-dynamique.z");
        assert_eq!(zlib(&z, 100), Err(Erreur::TropGrand));
        crate::essai::abimer(&z, 3000, |c| {
            let _ = zlib(c, 1 << 22);
        });
    }
}
