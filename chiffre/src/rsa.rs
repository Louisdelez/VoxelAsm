//! Vérification des signatures RSA : PKCS #1 v1.5 et PSS (RFC 8017), avec SHA-256, SHA-384 ou SHA-512.

use alloc::vec::Vec;

use crate::nombre::{Montgomery, comparer, depuis_octets, vers_octets};
use crate::sha2::{Hachage, Sha256, Sha384, Sha512, egaux};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hache {
    Sha256,
    Sha384,
    Sha512,
}

impl Hache {
    pub fn taille(self) -> usize {
        match self {
            Hache::Sha256 => 32,
            Hache::Sha384 => 48,
            Hache::Sha512 => 64,
        }
    }
    pub fn empreinte(self, d: &[u8]) -> Vec<u8> {
        self.empreinte_de(&[d])
    }
    pub fn empreinte_de(self, morceaux: &[&[u8]]) -> Vec<u8> {
        fn h<H: Hachage>(m: &[&[u8]]) -> Vec<u8> {
            let mut x = H::new();
            for d in m {
                x.ajouter(d);
            }
            x.finir()[..H::TAILLE].to_vec()
        }
        match self {
            Hache::Sha256 => h::<Sha256>(morceaux),
            Hache::Sha384 => h::<Sha384>(morceaux),
            Hache::Sha512 => h::<Sha512>(morceaux),
        }
    }
    fn oid(self) -> u8 {
        match self {
            Hache::Sha256 => 1,
            Hache::Sha384 => 2,
            Hache::Sha512 => 3,
        }
    }
}

/// s^e mod n, sur la taille de n ; rien si s ≥ n.
fn rsa_public(n: &[u8], e: &[u8], s: &[u8]) -> Option<Vec<u8>> {
    let n = &n[n.iter().position(|&x| x != 0)?..];
    if s.len() != n.len() || n.len() < 128 || n.len() > 1024 || n[n.len() - 1] & 1 == 0 {
        return None;
    }
    let mots = n.len().div_ceil(8);
    let m = depuis_octets(n, mots)?;
    let s = depuis_octets(s, mots)?;
    if comparer(&s, &m) != core::cmp::Ordering::Less {
        return None;
    }
    let e = depuis_octets(e, e.len().div_ceil(8).max(1))?;
    let mg = Montgomery::new(m);
    let r = mg.depuis(&mg.puissance(&mg.vers(&s), &e));
    Some(vers_octets(&r, n.len()))
}

/// PKCS #1 v1.5 : EM = 00 01 FF… 00 DigestInfo.
pub fn verifier_pkcs1(n: &[u8], e: &[u8], h: Hache, message: &[u8], signature: &[u8]) -> bool {
    let Some(em) = rsa_public(n, e, signature) else { return false };
    let empreinte = h.empreinte(message);
    let mut t = alloc::vec![0x30, 0x0d + 4 + empreinte.len() as u8 + 4, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, h.oid(), 0x05, 0x00, 0x04, empreinte.len() as u8];
    t[1] = (t.len() - 2 + empreinte.len()) as u8;
    t.extend_from_slice(&empreinte);
    let k = em.len();
    if k < t.len() + 11 {
        return false;
    }
    let mut attendu = alloc::vec![0xFFu8; k];
    attendu[0] = 0;
    attendu[1] = 1;
    attendu[k - t.len() - 1] = 0;
    attendu[k - t.len()..].copy_from_slice(&t);
    egaux(&em, &attendu)
}

fn mgf1(h: Hache, graine: &[u8], n: usize) -> Vec<u8> {
    let mut r = Vec::new();
    let mut c = 0u32;
    while r.len() < n {
        r.extend(h.empreinte_de(&[graine, &c.to_be_bytes()]));
        c += 1;
    }
    r.truncate(n);
    r
}

/// PSS (MGF1 avec la même empreinte ; sel de longueur quelconque).
pub fn verifier_pss(n: &[u8], e: &[u8], h: Hache, message: &[u8], signature: &[u8]) -> bool {
    let Some(em) = rsa_public(n, e, signature) else { return false };
    let n0 = &n[n.iter().position(|&x| x != 0).unwrap_or(0)..];
    let bits = 8 * n0.len() - n0[0].leading_zeros() as usize;
    let em_bits = bits - 1;
    let em_len = em_bits.div_ceil(8);
    // em a la taille de n : un octet de tête nul si em_bits est multiple de 8.
    let em = if em.len() > em_len {
        if em[0] != 0 {
            return false;
        }
        &em[1..]
    } else {
        &em[..]
    };
    let hl = h.taille();
    if em_len < hl + 2 || em[em_len - 1] != 0xbc {
        return false;
    }
    let (masque, hh) = (&em[..em_len - hl - 1], &em[em_len - hl - 1..em_len - 1]);
    let gauche = 8 * em_len - em_bits;
    if gauche > 0 && masque[0] >> (8 - gauche) != 0 {
        return false;
    }
    let mut db: Vec<u8> = masque.iter().zip(mgf1(h, hh, masque.len())).map(|(a, b)| a ^ b).collect();
    if gauche > 0 {
        db[0] &= 0xFF >> gauche;
    }
    let Some(un) = db.iter().position(|&x| x != 0) else { return false };
    if db[un] != 1 {
        return false;
    }
    let sel = &db[un + 1..];
    let mh = h.empreinte(message);
    egaux(hh, &h.empreinte_de(&[&[0u8; 8], &mh, sel]))
}
