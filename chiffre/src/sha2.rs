//! SHA-256, SHA-384, SHA-512 (FIPS 180-4), HMAC (RFC 2104) et HKDF (RFC 5869).

/// Une fonction de hachage.
pub trait Hachage: Clone {
    /// Taille d'un bloc, en octets.
    const BLOC: usize;
    /// Taille de l'empreinte.
    const TAILLE: usize;
    fn new() -> Self;
    fn ajouter(&mut self, d: &[u8]);
    /// L'empreinte, dans les `TAILLE` premiers octets.
    fn finir(self) -> [u8; 64];

    fn empreinte(d: &[u8]) -> [u8; 64] {
        let mut h = Self::new();
        h.ajouter(d);
        h.finir()
    }
}

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];
const H256: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
const K512: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];
const H512: [u64; 8] = [
    0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
    0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
];
const H384: [u64; 8] = [
    0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939,
    0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4,
];

#[derive(Clone)]
pub struct Sha256 {
    h: [u32; 8],
    bloc: [u8; 64],
    n: usize,
    total: u64,
}

impl Sha256 {
    fn compresser(h: &mut [u32; 8], b: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b_, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K256[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b_) ^ (a & c) ^ (b_ & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b_;
            b_ = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b_, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
}

impl Hachage for Sha256 {
    const BLOC: usize = 64;
    const TAILLE: usize = 32;
    fn new() -> Self {
        Sha256 { h: H256, bloc: [0; 64], n: 0, total: 0 }
    }
    fn ajouter(&mut self, mut d: &[u8]) {
        self.total += d.len() as u64;
        while !d.is_empty() {
            if self.n == 0 && d.len() >= 64 {
                Self::compresser(&mut self.h, &d[..64]);
                d = &d[64..];
                continue;
            }
            let k = (64 - self.n).min(d.len());
            self.bloc[self.n..self.n + k].copy_from_slice(&d[..k]);
            self.n += k;
            d = &d[k..];
            if self.n == 64 {
                let b = self.bloc;
                Self::compresser(&mut self.h, &b);
                self.n = 0;
            }
        }
    }
    fn finir(mut self) -> [u8; 64] {
        let bits = self.total * 8;
        self.ajouter(&[0x80]);
        while self.n != 56 {
            self.ajouter(&[0]);
        }
        self.ajouter(&bits.to_be_bytes());
        let mut r = [0u8; 64];
        for (i, v) in self.h.iter().enumerate() {
            r[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
        }
        r
    }
}

#[derive(Clone)]
struct Sha512Coeur {
    h: [u64; 8],
    bloc: [u8; 128],
    n: usize,
    total: u128,
}

impl Sha512Coeur {
    fn compresser(h: &mut [u64; 8], b: &[u8]) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes(b[8 * i..8 * i + 8].try_into().unwrap());
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b_, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K512[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b_) ^ (a & c) ^ (b_ & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b_;
            b_ = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b_, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    fn ajouter(&mut self, mut d: &[u8]) {
        self.total += d.len() as u128;
        while !d.is_empty() {
            if self.n == 0 && d.len() >= 128 {
                Self::compresser(&mut self.h, &d[..128]);
                d = &d[128..];
                continue;
            }
            let k = (128 - self.n).min(d.len());
            self.bloc[self.n..self.n + k].copy_from_slice(&d[..k]);
            self.n += k;
            d = &d[k..];
            if self.n == 128 {
                let b = self.bloc;
                Self::compresser(&mut self.h, &b);
                self.n = 0;
            }
        }
    }
    fn finir(mut self) -> [u8; 64] {
        let bits = self.total * 8;
        self.ajouter(&[0x80]);
        while self.n != 112 {
            self.ajouter(&[0]);
        }
        self.ajouter(&bits.to_be_bytes());
        let mut r = [0u8; 64];
        for (i, v) in self.h.iter().enumerate() {
            r[8 * i..8 * i + 8].copy_from_slice(&v.to_be_bytes());
        }
        r
    }
}

#[derive(Clone)]
pub struct Sha512(Sha512Coeur);
#[derive(Clone)]
pub struct Sha384(Sha512Coeur);

impl Hachage for Sha512 {
    const BLOC: usize = 128;
    const TAILLE: usize = 64;
    fn new() -> Self {
        Sha512(Sha512Coeur { h: H512, bloc: [0; 128], n: 0, total: 0 })
    }
    fn ajouter(&mut self, d: &[u8]) {
        self.0.ajouter(d)
    }
    fn finir(self) -> [u8; 64] {
        self.0.finir()
    }
}

impl Hachage for Sha384 {
    const BLOC: usize = 128;
    const TAILLE: usize = 48;
    fn new() -> Self {
        Sha384(Sha512Coeur { h: H384, bloc: [0; 128], n: 0, total: 0 })
    }
    fn ajouter(&mut self, d: &[u8]) {
        self.0.ajouter(d)
    }
    fn finir(self) -> [u8; 64] {
        let mut r = self.0.finir();
        r[48..].fill(0);
        r
    }
}

/// HMAC en cours de calcul.
#[derive(Clone)]
pub struct Hmac<H: Hachage> {
    interne: H,
    externe: H,
}

impl<H: Hachage> Hmac<H> {
    pub fn new(cle: &[u8]) -> Self {
        let mut k = [0u8; 128];
        if cle.len() > H::BLOC {
            k[..H::TAILLE].copy_from_slice(&H::empreinte(cle)[..H::TAILLE]);
        } else {
            k[..cle.len()].copy_from_slice(cle);
        }
        let mut interne = H::new();
        let mut externe = H::new();
        let mut b = [0u8; 128];
        for i in 0..H::BLOC {
            b[i] = k[i] ^ 0x36;
        }
        interne.ajouter(&b[..H::BLOC]);
        for i in 0..H::BLOC {
            b[i] = k[i] ^ 0x5c;
        }
        externe.ajouter(&b[..H::BLOC]);
        Hmac { interne, externe }
    }
    pub fn ajouter(&mut self, d: &[u8]) {
        self.interne.ajouter(d);
    }
    pub fn finir(self) -> [u8; 64] {
        let i = self.interne.finir();
        let mut e = self.externe;
        e.ajouter(&i[..H::TAILLE]);
        e.finir()
    }
    pub fn calculer(cle: &[u8], d: &[u8]) -> [u8; 64] {
        let mut m = Self::new(cle);
        m.ajouter(d);
        m.finir()
    }
}

/// HKDF-Extract : la clé pseudo-aléatoire.
pub fn hkdf_extraire<H: Hachage>(sel: &[u8], ikm: &[u8]) -> [u8; 64] {
    Hmac::<H>::calculer(sel, ikm)
}

/// HKDF-Expand : `sortie.len()` octets (au plus 255 empreintes).
pub fn hkdf_etendre<H: Hachage>(prk: &[u8], info: &[u8], sortie: &mut [u8]) {
    let mut t = [0u8; 64];
    let mut tn = 0;
    for (i, morceau) in sortie.chunks_mut(H::TAILLE).enumerate() {
        let mut m = Hmac::<H>::new(&prk[..H::TAILLE.min(prk.len())]);
        m.ajouter(&t[..tn]);
        m.ajouter(info);
        m.ajouter(&[i as u8 + 1]);
        t = m.finir();
        tn = H::TAILLE;
        morceau.copy_from_slice(&t[..morceau.len()]);
    }
}

/// Compare sans fuite de temps.
pub fn egaux(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |r, (x, y)| r | (x ^ y)) == 0
}

/// PBKDF2 avec HMAC-SHA-256 (RFC 8018) : la clé tirée d'un mot de passe, `iterations` fois plus lente à
/// essayer qu'une simple empreinte.
pub fn pbkdf2_sha256(mdp: &[u8], sel: &[u8], iterations: u32, sortie: &mut [u8]) {
    let base = Hmac::<Sha256>::new(mdp);
    for (i, morceau) in sortie.chunks_mut(32).enumerate() {
        let mut m = base.clone();
        m.ajouter(sel);
        m.ajouter(&(i as u32 + 1).to_be_bytes());
        let mut u = m.finir();
        let mut t = [0u8; 32];
        t.copy_from_slice(&u[..32]);
        for _ in 1..iterations.max(1) {
            let mut m = base.clone();
            m.ajouter(&u[..32]);
            u = m.finir();
            for (x, y) in t.iter_mut().zip(&u[..32]) {
                *x ^= y;
            }
        }
        morceau.copy_from_slice(&t[..morceau.len()]);
    }
}
