//! Courbes elliptiques NIST P-256 et P-384 (y² = x³ − 3x + b) : vérification ECDSA, échange de clés (ECDH).
//! Coordonnées jacobiennes, nombres en forme de Montgomery.

use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::nombre::{Montgomery, comparer, depuis_octets, est_nul, vers_octets};

pub struct Courbe {
    pub octets: usize,
    p: Montgomery,
    n: Montgomery,
    b: Vec<u64>,
    g: Point,
}

#[derive(Clone)]
struct Point {
    x: Vec<u64>,
    y: Vec<u64>,
    z: Vec<u64>,
}

pub fn hexa(s: &str) -> Vec<u8> {
    let s = s.as_bytes();
    (0..s.len() / 2).map(|i| u8::from_str_radix(core::str::from_utf8(&s[2 * i..2 * i + 2]).unwrap(), 16).unwrap()).collect()
}

impl Courbe {
    fn new(octets: usize, p: &str, n: &str, b: &str, gx: &str, gy: &str) -> Courbe {
        let mots = octets / 8;
        let p = Montgomery::new(depuis_octets(&hexa(p), mots).unwrap());
        let n = Montgomery::new(depuis_octets(&hexa(n), mots).unwrap());
        let m = |s: &str| p.vers(&depuis_octets(&hexa(s), mots).unwrap());
        let g = Point { x: m(gx), y: m(gy), z: p.un() };
        Courbe { octets, b: m(b), g, n, p }
    }

    pub fn p256() -> Courbe {
        Courbe::new(
            32,
            "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff",
            "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
            "5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b",
            "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
            "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
        )
    }

    pub fn p384() -> Courbe {
        Courbe::new(
            48,
            "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff",
            "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
            "b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef",
            "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
            "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
        )
    }

    fn infini(&self) -> Point {
        Point { x: self.p.un(), y: self.p.un(), z: alloc::vec![0; self.p.mots()] }
    }

    fn doubler(&self, a: &Point) -> Point {
        let f = &self.p;
        if est_nul(&a.z) || est_nul(&a.y) {
            return self.infini();
        }
        let delta = f.mul(&a.z, &a.z);
        let gamma = f.mul(&a.y, &a.y);
        let beta = f.mul(&a.x, &gamma);
        let t = f.mul(&f.soustraire(&a.x, &delta), &f.ajouter(&a.x, &delta));
        let alpha = f.ajouter(&f.ajouter(&t, &t), &t);
        let beta2 = f.ajouter(&beta, &beta);
        let beta4 = f.ajouter(&beta2, &beta2);
        let beta8 = f.ajouter(&beta4, &beta4);
        let x = f.soustraire(&f.mul(&alpha, &alpha), &beta8);
        let yz = f.ajouter(&a.y, &a.z);
        let z = f.soustraire(&f.soustraire(&f.mul(&yz, &yz), &gamma), &delta);
        let g2 = f.mul(&gamma, &gamma);
        let g4 = f.ajouter(&g2, &g2);
        let g8 = f.ajouter(&g4, &g4);
        let g8 = f.ajouter(&g8, &g8);
        let y = f.soustraire(&f.mul(&alpha, &f.soustraire(&beta4, &x)), &g8);
        Point { x, y, z }
    }

    fn additionner(&self, a: &Point, b: &Point) -> Point {
        let f = &self.p;
        if est_nul(&a.z) {
            return b.clone();
        }
        if est_nul(&b.z) {
            return a.clone();
        }
        let z1z1 = f.mul(&a.z, &a.z);
        let z2z2 = f.mul(&b.z, &b.z);
        let u1 = f.mul(&a.x, &z2z2);
        let u2 = f.mul(&b.x, &z1z1);
        let s1 = f.mul(&f.mul(&a.y, &b.z), &z2z2);
        let s2 = f.mul(&f.mul(&b.y, &a.z), &z1z1);
        let h = f.soustraire(&u2, &u1);
        let r = f.soustraire(&s2, &s1);
        if est_nul(&h) {
            return if est_nul(&r) { self.doubler(a) } else { self.infini() };
        }
        let h2 = f.ajouter(&h, &h);
        let i = f.mul(&h2, &h2);
        let j = f.mul(&h, &i);
        let r = f.ajouter(&r, &r);
        let v = f.mul(&u1, &i);
        let x = f.soustraire(&f.soustraire(&f.mul(&r, &r), &j), &f.ajouter(&v, &v));
        let s1j = f.mul(&s1, &j);
        let y = f.soustraire(&f.mul(&r, &f.soustraire(&v, &x)), &f.ajouter(&s1j, &s1j));
        let zz = f.ajouter(&a.z, &b.z);
        let z = f.mul(&f.soustraire(&f.soustraire(&f.mul(&zz, &zz), &z1z1), &z2z2), &h);
        Point { x, y, z }
    }

    fn fois(&self, k: &[u64], a: &Point) -> Point {
        let mut r = self.infini();
        for i in (0..64 * k.len()).rev() {
            r = self.doubler(&r);
            if (k[i / 64] >> (i % 64)) & 1 == 1 {
                r = self.additionner(&r, a);
            }
        }
        r
    }

    /// Coordonnées ordinaires (x, y), ou rien pour le point à l'infini.
    fn affine(&self, a: &Point) -> Option<(Vec<u64>, Vec<u64>)> {
        if est_nul(&a.z) {
            return None;
        }
        let f = &self.p;
        let zi = f.inverse(&a.z);
        let zi2 = f.mul(&zi, &zi);
        Some((f.depuis(&f.mul(&a.x, &zi2)), f.depuis(&f.mul(&a.y, &f.mul(&zi2, &zi)))))
    }

    /// Un point écrit 04 || x || y, vérifié sur la courbe.
    fn lire_point(&self, d: &[u8]) -> Option<Point> {
        let o = self.octets;
        if d.len() != 1 + 2 * o || d[0] != 4 {
            return None;
        }
        let x = depuis_octets(&d[1..1 + o], o / 8)?;
        let y = depuis_octets(&d[1 + o..], o / 8)?;
        if comparer(&x, &self.p.m) != Ordering::Less || comparer(&y, &self.p.m) != Ordering::Less {
            return None;
        }
        let f = &self.p;
        let (x, y) = (f.vers(&x), f.vers(&y));
        let x3 = f.mul(&f.mul(&x, &x), &x);
        let x3 = f.soustraire(&f.soustraire(&f.soustraire(&x3, &x), &x), &x);
        if comparer(&f.mul(&y, &y), &f.ajouter(&x3, &self.b)) != Ordering::Equal {
            return None;
        }
        Some(Point { x, y, z: f.un() })
    }

    fn ecrire_point(&self, a: &Point) -> Option<Vec<u8>> {
        let (x, y) = self.affine(a)?;
        let mut r = alloc::vec![4u8];
        r.extend(vers_octets(&x, self.octets));
        r.extend(vers_octets(&y, self.octets));
        Some(r)
    }

    /// L'empreinte réduite à la taille de l'ordre (bits de gauche), modulo n.
    fn empreinte(&self, e: &[u8]) -> Vec<u64> {
        let e = &e[..e.len().min(self.octets)];
        let v = depuis_octets(e, self.octets / 8).unwrap();
        crate::nombre::reste(&v, &self.n.m)
    }

    /// Vérifie une signature ECDSA (r, s) d'une empreinte par la clé publique `cle` (04 || x || y).
    pub fn verifier(&self, cle: &[u8], empreinte: &[u8], r: &[u8], s: &[u8]) -> bool {
        let o = self.octets / 8;
        let (Some(q), Some(r), Some(s)) = (self.lire_point(cle), depuis_octets(r, o), depuis_octets(s, o)) else { return false };
        let n = &self.n;
        if est_nul(&r) || est_nul(&s) || comparer(&r, &n.m) != Ordering::Less || comparer(&s, &n.m) != Ordering::Less {
            return false;
        }
        let e = self.empreinte(empreinte);
        let w = n.inverse(&n.vers(&s));
        let u1 = n.depuis(&n.mul(&n.vers(&e), &w));
        let u2 = n.depuis(&n.mul(&n.vers(&r), &w));
        let x = self.additionner(&self.fois(&u1, &self.g), &self.fois(&u2, &q));
        let Some((x, _)) = self.affine(&x) else { return false };
        comparer(&crate::nombre::reste(&x, &n.m), &r) == Ordering::Equal
    }

    /// Signature ECDSA (pour les essais) avec le nonce `k` donné.
    pub fn signer(&self, privee: &[u8], empreinte: &[u8], k: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        let o = self.octets / 8;
        let n = &self.n;
        let d = crate::nombre::reste(&depuis_octets(privee, o)?, &n.m);
        let k = crate::nombre::reste(&depuis_octets(k, o)?, &n.m);
        let (x, _) = self.affine(&self.fois(&k, &self.g))?;
        let r = crate::nombre::reste(&x, &n.m);
        let e = self.empreinte(empreinte);
        let s = n.depuis(&n.mul(&n.inverse(&n.vers(&k)), &n.ajouter(&n.vers(&e), &n.mul(&n.vers(&r), &n.vers(&d)))));
        Some((vers_octets(&r, self.octets), vers_octets(&s, self.octets)))
    }

    /// La clé publique (04 || x || y) d'une clé privée.
    pub fn publique(&self, privee: &[u8]) -> Option<Vec<u8>> {
        let d = depuis_octets(privee, self.octets / 8)?;
        if est_nul(&d) || comparer(&d, &self.n.m) != Ordering::Less {
            return None;
        }
        self.ecrire_point(&self.fois(&d, &self.g))
    }

    /// Le secret partagé (x de d·Q) ; rien si le point de l'autre est faux.
    pub fn partager(&self, privee: &[u8], autre: &[u8]) -> Option<Vec<u8>> {
        let q = self.lire_point(autre)?;
        let d = depuis_octets(privee, self.octets / 8)?;
        let (x, _) = self.affine(&self.fois(&d, &q))?;
        Some(vers_octets(&x, self.octets))
    }

    /// Vrai si l'ordre de G est bien n (contrôle des constantes).
    pub fn controle(&self) -> bool {
        est_nul(&self.fois(&self.n.m, &self.g).z) && self.lire_point(&self.ecrire_point(&self.g).unwrap()).is_some()
    }
}
