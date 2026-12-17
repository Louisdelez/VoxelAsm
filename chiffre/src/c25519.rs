//! Le corps des entiers modulo 2^255 − 19 : échange de clés X25519 (RFC 7748) et signatures Ed25519 (RFC 8032).

use alloc::vec::Vec;

use crate::nombre::{depuis_octets, multiplier, reste, vers_octets};
use crate::sha2::{Hachage, Sha512};

const M51: u64 = (1 << 51) - 1;

/// Un élément du corps : cinq limbes de 51 bits.
#[derive(Clone, Copy)]
struct Fe([u64; 5]);

impl Fe {
    const ZERO: Fe = Fe([0; 5]);
    const UN: Fe = Fe([1, 0, 0, 0, 0]);

    fn petit(v: u64) -> Fe {
        Fe([v, 0, 0, 0, 0])
    }

    fn lire(b: &[u8; 32]) -> Fe {
        let w: [u64; 4] = core::array::from_fn(|i| u64::from_le_bytes(b[8 * i..8 * i + 8].try_into().unwrap()));
        Fe([
            w[0] & M51,
            ((w[0] >> 51) | (w[1] << 13)) & M51,
            ((w[1] >> 38) | (w[2] << 26)) & M51,
            ((w[2] >> 25) | (w[3] << 39)) & M51,
            (w[3] >> 12) & M51,
        ])
    }

    fn reduire(mut self) -> Fe {
        let h = &mut self.0;
        for _ in 0..2 {
            for i in 0..4 {
                h[i + 1] += h[i] >> 51;
                h[i] &= M51;
            }
            h[0] += 19 * (h[4] >> 51);
            h[4] &= M51;
        }
        self
    }

    fn ecrire(self) -> [u8; 32] {
        let mut h = self.reduire().0;
        // Soustrait p si h ≥ p.
        let mut q = (h[0] + 19) >> 51;
        for x in &h[1..] {
            q = (x + q) >> 51;
        }
        h[0] += 19 * q;
        for i in 0..4 {
            h[i + 1] += h[i] >> 51;
            h[i] &= M51;
        }
        h[4] &= M51;
        let w = [h[0] | (h[1] << 51), (h[1] >> 13) | (h[2] << 38), (h[2] >> 26) | (h[3] << 25), (h[3] >> 39) | (h[4] << 12)];
        let mut r = [0u8; 32];
        for i in 0..4 {
            r[8 * i..8 * i + 8].copy_from_slice(&w[i].to_le_bytes());
        }
        r
    }

    fn plus(self, b: Fe) -> Fe {
        Fe(core::array::from_fn(|i| self.0[i] + b.0[i])).reduire()
    }

    fn moins(self, b: Fe) -> Fe {
        let b = b.reduire();
        let deux_p = [0xF_FFFF_FFFF_FFDA, 0xF_FFFF_FFFF_FFFE, 0xF_FFFF_FFFF_FFFE, 0xF_FFFF_FFFF_FFFE, 0xF_FFFF_FFFF_FFFE];
        Fe(core::array::from_fn(|i| self.0[i] + deux_p[i] - b.0[i])).reduire()
    }

    fn fois(self, b: Fe) -> Fe {
        let a = self.0.map(u128::from);
        let b = b.0.map(u128::from);
        let r0 = a[0] * b[0] + 19 * (a[1] * b[4] + a[2] * b[3] + a[3] * b[2] + a[4] * b[1]);
        let mut r1 = a[0] * b[1] + a[1] * b[0] + 19 * (a[2] * b[4] + a[3] * b[3] + a[4] * b[2]);
        let mut r2 = a[0] * b[2] + a[1] * b[1] + a[2] * b[0] + 19 * (a[3] * b[4] + a[4] * b[3]);
        let mut r3 = a[0] * b[3] + a[1] * b[2] + a[2] * b[1] + a[3] * b[0] + 19 * (a[4] * b[4]);
        let mut r4 = a[0] * b[4] + a[1] * b[3] + a[2] * b[2] + a[3] * b[1] + a[4] * b[0];
        let m = u128::from(M51);
        r1 += r0 >> 51;
        r2 += r1 >> 51;
        r3 += r2 >> 51;
        r4 += r3 >> 51;
        let c = (r4 >> 51) as u64;
        let mut h = [(r0 & m) as u64, (r1 & m) as u64, (r2 & m) as u64, (r3 & m) as u64, (r4 & m) as u64];
        h[0] += 19 * c;
        h[1] += h[0] >> 51;
        h[0] &= M51;
        Fe(h)
    }

    fn carre(self) -> Fe {
        self.fois(self)
    }

    fn puissance(self, e: &[u8; 32]) -> Fe {
        let mut r = Fe::UN;
        for i in (0..256).rev() {
            r = r.carre();
            if (e[i / 8] >> (i % 8)) & 1 == 1 {
                r = r.fois(self);
            }
        }
        r
    }

    fn inverse(self) -> Fe {
        // p − 2 = 2^255 − 21
        let mut e = [0xFFu8; 32];
        e[0] = 0xEB;
        e[31] = 0x7F;
        self.puissance(&e)
    }

    fn est_nul(self) -> bool {
        self.ecrire() == [0; 32]
    }

    fn negatif(self) -> bool {
        self.ecrire()[0] & 1 == 1
    }

    fn oppose(self) -> Fe {
        Fe::ZERO.moins(self)
    }
}

fn echanger(a: &mut Fe, b: &mut Fe, oui: u64) {
    let m = 0u64.wrapping_sub(oui);
    for i in 0..5 {
        let t = m & (a.0[i] ^ b.0[i]);
        a.0[i] ^= t;
        b.0[i] ^= t;
    }
}

/// X25519 : `scalaire` fois le point d'abscisse `u`.
pub fn x25519(scalaire: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
    let mut k = *scalaire;
    k[0] &= 248;
    k[31] &= 127;
    k[31] |= 64;
    let x1 = Fe::lire(u);
    let (mut x2, mut z2, mut x3, mut z3) = (Fe::UN, Fe::ZERO, x1, Fe::UN);
    let a24 = Fe::petit(121_665);
    let mut echange = 0;
    for t in (0..255).rev() {
        let bit = u64::from((k[t / 8] >> (t % 8)) & 1);
        echange ^= bit;
        echanger(&mut x2, &mut x3, echange);
        echanger(&mut z2, &mut z3, echange);
        echange = bit;
        let a = x2.plus(z2);
        let aa = a.carre();
        let b = x2.moins(z2);
        let bb = b.carre();
        let e = aa.moins(bb);
        let c = x3.plus(z3);
        let d = x3.moins(z3);
        let da = d.fois(a);
        let cb = c.fois(b);
        x3 = da.plus(cb).carre();
        z3 = x1.fois(da.moins(cb).carre());
        x2 = aa.fois(bb);
        z2 = e.fois(aa.plus(a24.fois(e)));
    }
    echanger(&mut x2, &mut x3, echange);
    echanger(&mut z2, &mut z3, echange);
    x2.fois(z2.inverse()).ecrire()
}

/// La clé publique X25519 d'une clé privée.
pub fn x25519_publique(privee: &[u8; 32]) -> [u8; 32] {
    let mut neuf = [0u8; 32];
    neuf[0] = 9;
    x25519(privee, &neuf)
}

// --- Ed25519 ------------------------------------------------------------------------------------------------

/// Un point de la courbe d'Edwards −x² + y² = 1 + d x² y², en coordonnées étendues.
#[derive(Clone, Copy)]
struct Pt {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

struct Constantes {
    d2: Fe,
    d: Fe,
    racine_m1: Fe,
    base: Pt,
}

fn constantes() -> Constantes {
    let d = Fe::petit(121_665).oppose().fois(Fe::petit(121_666).inverse());
    // √−1 = 2^((p−1)/4)
    let mut e = [0xFFu8; 32];
    e[0] = 0xFB;
    e[31] = 0x1F;
    let racine_m1 = Fe::petit(2).puissance(&e);
    let mut c = Constantes { d2: d.plus(d), d, racine_m1, base: Pt { x: Fe::ZERO, y: Fe::UN, z: Fe::UN, t: Fe::ZERO } };
    // B : y = 4/5, x positif.
    let y = Fe::petit(4).fois(Fe::petit(5).inverse());
    c.base = decompresser(&c, &y.ecrire()).unwrap();
    c
}

fn additionner(c: &Constantes, p: &Pt, q: &Pt) -> Pt {
    let a = p.y.moins(p.x).fois(q.y.moins(q.x));
    let b = p.y.plus(p.x).fois(q.y.plus(q.x));
    let cc = p.t.fois(c.d2).fois(q.t);
    let d = p.z.plus(p.z).fois(q.z);
    let (e, f, g, h) = (b.moins(a), d.moins(cc), d.plus(cc), b.plus(a));
    Pt { x: e.fois(f), y: g.fois(h), t: e.fois(h), z: f.fois(g) }
}

fn fois(c: &Constantes, k: &[u8; 32], p: &Pt) -> Pt {
    let mut r = Pt { x: Fe::ZERO, y: Fe::UN, z: Fe::UN, t: Fe::ZERO };
    for i in (0..256).rev() {
        r = additionner(c, &r, &r);
        if (k[i / 8] >> (i % 8)) & 1 == 1 {
            r = additionner(c, &r, p);
        }
    }
    r
}

fn compresser(p: &Pt) -> [u8; 32] {
    let zi = p.z.inverse();
    let x = p.x.fois(zi);
    let mut r = p.y.fois(zi).ecrire();
    r[31] |= u8::from(x.negatif()) << 7;
    r
}

fn decompresser(c: &Constantes, b: &[u8; 32]) -> Option<Pt> {
    let signe = b[31] >> 7 == 1;
    let mut yb = *b;
    yb[31] &= 0x7F;
    let y = Fe::lire(&yb);
    if y.ecrire() != yb {
        return None; // y ≥ p
    }
    let y2 = y.carre();
    let u = y2.moins(Fe::UN);
    let v = c.d.fois(y2).plus(Fe::UN);
    // x = u v³ (u v⁷)^((p−5)/8)
    let v3 = v.carre().fois(v);
    let v7 = v3.carre().fois(v);
    let mut e = [0xFFu8; 32];
    e[0] = 0xFD;
    e[31] = 0x0F;
    let mut x = u.fois(v3).fois(u.fois(v7).puissance(&e));
    let vx2 = v.fois(x.carre());
    if !vx2.moins(u).est_nul() {
        if !vx2.plus(u).est_nul() {
            return None;
        }
        x = x.fois(c.racine_m1);
    }
    if x.est_nul() && signe {
        return None;
    }
    if x.negatif() != signe {
        x = x.oppose();
    }
    Some(Pt { x, y, z: Fe::UN, t: x.fois(y) })
}

/// L'ordre du groupe : 2^252 + 27742317777372353535851937790883648493.
fn ordre() -> Vec<u64> {
    alloc::vec![0x5812_631a_5cf5_d3ed, 0x14de_f9de_a2f7_9cd6, 0, 0x1000_0000_0000_0000]
}

/// Un nombre petit-boutiste réduit modulo l, en 32 octets petit-boutistes.
fn modulo_l(b: &[u8]) -> [u8; 32] {
    let mut be: Vec<u8> = b.to_vec();
    be.reverse();
    let x = depuis_octets(&be, be.len().div_ceil(8)).unwrap();
    let mut r = vers_octets(&reste(&x, &ordre()), 32);
    r.reverse();
    r.try_into().unwrap()
}

fn le_vers_mots(b: &[u8; 32]) -> Vec<u64> {
    (0..4).map(|i| u64::from_le_bytes(b[8 * i..8 * i + 8].try_into().unwrap())).collect()
}

fn mots_vers_le(m: &[u64]) -> Vec<u8> {
    m.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn sha512(morceaux: &[&[u8]]) -> [u8; 64] {
    let mut h = Sha512::new();
    for m in morceaux {
        h.ajouter(m);
    }
    h.finir()
}

/// La clé publique Ed25519 d'une graine de 32 octets.
pub fn ed25519_publique(graine: &[u8; 32]) -> [u8; 32] {
    let c = constantes();
    let h = sha512(&[graine]);
    let mut a: [u8; 32] = h[..32].try_into().unwrap();
    a[0] &= 248;
    a[31] &= 127;
    a[31] |= 64;
    compresser(&fois(&c, &a, &c.base))
}

/// Signe `message` (64 octets : R || S).
pub fn ed25519_signer(graine: &[u8; 32], message: &[u8]) -> [u8; 64] {
    let c = constantes();
    let h = sha512(&[graine]);
    let mut a: [u8; 32] = h[..32].try_into().unwrap();
    a[0] &= 248;
    a[31] &= 127;
    a[31] |= 64;
    let pa = compresser(&fois(&c, &a, &c.base));
    let r = modulo_l(&sha512(&[&h[32..], message]));
    let pr = compresser(&fois(&c, &r, &c.base));
    let k = modulo_l(&sha512(&[&pr, &pa, message]));
    // S = r + k a mod l
    let ka = multiplier(&le_vers_mots(&k), &le_vers_mots(&a));
    let mut somme = ka.clone();
    crate::nombre::ajouter(&mut somme, &le_vers_mots(&r));
    let s = modulo_l(&mots_vers_le(&somme));
    let mut sig = [0u8; 64];
    sig[..32].copy_from_slice(&pr);
    sig[32..].copy_from_slice(&s);
    sig
}

/// Vérifie une signature Ed25519.
pub fn ed25519_verifier(publique: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let c = constantes();
    let s: [u8; 32] = signature[32..].try_into().unwrap();
    if crate::nombre::comparer(&le_vers_mots(&s), &ordre()) != core::cmp::Ordering::Less {
        return false;
    }
    let (Some(a), Some(_)) = (decompresser(&c, publique), decompresser(&c, signature[..32].try_into().unwrap())) else {
        return false;
    };
    let k = modulo_l(&sha512(&[&signature[..32], publique, message]));
    // [S]B − [k]A doit valoir R.
    let ka = fois(&c, &k, &a);
    let moins_ka = Pt { x: ka.x.oppose(), y: ka.y, z: ka.z, t: ka.t.oppose() };
    let r = additionner(&c, &fois(&c, &s, &c.base), &moins_ka);
    compresser(&r) == signature[..32]
}
