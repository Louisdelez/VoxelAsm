//! Grands nombres : mots de 64 bits, poids faible d'abord ; multiplication de Montgomery (CIOS) pour RSA et les
//! courbes elliptiques.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// Lit un nombre écrit en gros-boutiste dans `n` mots (les octets en trop, nuls, sont ignorés).
pub fn depuis_octets(b: &[u8], n: usize) -> Option<Vec<u64>> {
    let b = &b[b.iter().position(|&x| x != 0).unwrap_or(b.len())..];
    if b.len() > 8 * n {
        return None;
    }
    let mut r = vec![0u64; n];
    for (i, &x) in b.iter().rev().enumerate() {
        r[i / 8] |= u64::from(x) << (8 * (i % 8));
    }
    Some(r)
}

/// Écrit `a` en gros-boutiste sur `taille` octets.
pub fn vers_octets(a: &[u64], taille: usize) -> Vec<u8> {
    let mut r = vec![0u8; taille];
    for i in 0..taille.min(8 * a.len()) {
        r[taille - 1 - i] = (a[i / 8] >> (8 * (i % 8))) as u8;
    }
    r
}

pub fn comparer(a: &[u64], b: &[u64]) -> Ordering {
    for i in (0..a.len().max(b.len())).rev() {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x.cmp(&y);
        }
    }
    Ordering::Equal
}

pub fn est_nul(a: &[u64]) -> bool {
    a.iter().all(|&x| x == 0)
}

/// a -= b (même longueur) ; rend l'emprunt.
pub fn soustraire(a: &mut [u64], b: &[u64]) -> bool {
    let mut emprunt = false;
    for i in 0..a.len() {
        let (d, e1) = a[i].overflowing_sub(b.get(i).copied().unwrap_or(0));
        let (d, e2) = d.overflowing_sub(u64::from(emprunt));
        a[i] = d;
        emprunt = e1 || e2;
    }
    emprunt
}

/// a += b (même longueur) ; rend la retenue.
pub fn ajouter(a: &mut [u64], b: &[u64]) -> bool {
    let mut retenue = false;
    for i in 0..a.len() {
        let (s, r1) = a[i].overflowing_add(b.get(i).copied().unwrap_or(0));
        let (s, r2) = s.overflowing_add(u64::from(retenue));
        a[i] = s;
        retenue = r1 || r2;
    }
    retenue
}

/// x mod m (division bit à bit : pour des réductions occasionnelles).
pub fn reste(x: &[u64], m: &[u64]) -> Vec<u64> {
    let n = m.len();
    let mut r = vec![0u64; n + 1];
    for i in (0..64 * x.len()).rev() {
        // r = 2r + bit
        let mut retenue = (x[i / 64] >> (i % 64)) & 1;
        for w in r.iter_mut() {
            let h = *w >> 63;
            *w = (*w << 1) | retenue;
            retenue = h;
        }
        if comparer(&r, m) != Ordering::Less {
            soustraire(&mut r, m);
        }
    }
    r.truncate(n);
    r
}

/// Produit complet.
pub fn multiplier(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut r = vec![0u64; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut c = 0u128;
        for (j, &y) in b.iter().enumerate() {
            let t = u128::from(x) * u128::from(y) + u128::from(r[i + j]) + c;
            r[i + j] = t as u64;
            c = t >> 64;
        }
        r[i + b.len()] = c as u64;
    }
    r
}

/// Arithmétique modulo un nombre impair `m`, en forme de Montgomery (R = 2^(64n)).
#[derive(Clone)]
pub struct Montgomery {
    pub m: Vec<u64>,
    m0: u64,
    r2: Vec<u64>,
}

impl Montgomery {
    pub fn new(m: Vec<u64>) -> Montgomery {
        let n = m.len();
        // -m^-1 mod 2^64, par Newton.
        let mut inv: u64 = 1;
        for _ in 0..6 {
            inv = inv.wrapping_mul(2u64.wrapping_sub(m[0].wrapping_mul(inv)));
        }
        // R^2 mod m : 1 doublé 128n fois.
        let mut r = vec![0u64; n];
        r[0] = 1;
        let mut r = reste(&r, &m);
        for _ in 0..128 * n {
            let haut = ajouter_soi(&mut r);
            if haut || comparer(&r, &m) != Ordering::Less {
                soustraire(&mut r, &m);
            }
        }
        Montgomery { m, m0: inv.wrapping_neg(), r2: r }
    }

    pub fn mots(&self) -> usize {
        self.m.len()
    }

    /// a b R^-1 mod m (a, b < m).
    pub fn mul(&self, a: &[u64], b: &[u64]) -> Vec<u64> {
        let n = self.m.len();
        let mut t = vec![0u64; n + 2];
        for i in 0..n {
            let mut c = 0u128;
            for j in 0..n {
                let s = u128::from(t[j]) + u128::from(a[j]) * u128::from(b[i]) + c;
                t[j] = s as u64;
                c = s >> 64;
            }
            let s = u128::from(t[n]) + c;
            t[n] = s as u64;
            t[n + 1] = (s >> 64) as u64;
            let q = t[0].wrapping_mul(self.m0);
            let s = u128::from(t[0]) + u128::from(q) * u128::from(self.m[0]);
            let mut c = s >> 64;
            for j in 1..n {
                let s = u128::from(t[j]) + u128::from(q) * u128::from(self.m[j]) + c;
                t[j - 1] = s as u64;
                c = s >> 64;
            }
            let s = u128::from(t[n]) + c;
            t[n - 1] = s as u64;
            t[n] = t[n + 1] + (s >> 64) as u64;
        }
        let haut = t[n] != 0;
        t.truncate(n);
        if haut || comparer(&t, &self.m) != Ordering::Less {
            soustraire(&mut t, &self.m);
        }
        t
    }

    pub fn vers(&self, a: &[u64]) -> Vec<u64> {
        let a = if comparer(a, &self.m) == Ordering::Less && a.len() == self.m.len() { a.to_vec() } else { reste(a, &self.m) };
        self.mul(&a, &self.r2)
    }

    pub fn depuis(&self, a: &[u64]) -> Vec<u64> {
        let mut un = vec![0u64; self.m.len()];
        un[0] = 1;
        self.mul(a, &un)
    }

    pub fn un(&self) -> Vec<u64> {
        let mut un = vec![0u64; self.m.len()];
        un[0] = 1;
        self.vers(&un)
    }

    pub fn ajouter(&self, a: &[u64], b: &[u64]) -> Vec<u64> {
        let mut r = a.to_vec();
        let haut = ajouter(&mut r, b);
        if haut || comparer(&r, &self.m) != Ordering::Less {
            soustraire(&mut r, &self.m);
        }
        r
    }

    pub fn soustraire(&self, a: &[u64], b: &[u64]) -> Vec<u64> {
        let mut r = a.to_vec();
        if soustraire(&mut r, b) {
            ajouter(&mut r, &self.m);
        }
        r
    }

    /// a^e (a en forme de Montgomery, e ordinaire).
    pub fn puissance(&self, a: &[u64], e: &[u64]) -> Vec<u64> {
        let mut r = self.un();
        for i in (0..64 * e.len()).rev() {
            r = self.mul(&r, &r);
            if (e[i / 64] >> (i % 64)) & 1 == 1 {
                r = self.mul(&r, a);
            }
        }
        r
    }

    /// a^-1 (m premier), en forme de Montgomery.
    pub fn inverse(&self, a: &[u64]) -> Vec<u64> {
        let mut e = self.m.clone();
        let mut deux = vec![0u64; e.len()];
        deux[0] = 2;
        soustraire(&mut e, &deux);
        self.puissance(a, &e)
    }
}

fn ajouter_soi(a: &mut [u64]) -> bool {
    let mut retenue = 0;
    for w in a.iter_mut() {
        let h = *w >> 63;
        *w = (*w << 1) | retenue;
        retenue = h;
    }
    retenue == 1
}
