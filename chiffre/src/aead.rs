//! Chiffres authentifiés : AES-GCM (FIPS 197, SP 800-38D) et ChaCha20-Poly1305 (RFC 8439).
//!
//! AES est écrit simplement (table de substitution) : il n'est pas à temps constant face à un espion qui
//! partagerait le cache du processeur, ce qui n'arrive pas dans ce système (pas de code étranger sur le cœur
//! pendant un chiffrement du monde). Là où le code est compilé avec SSE2 (le moteur du monde, les tests sur le
//! Mac), AES-GCM passe par les instructions du processeur (AES-NI et PCLMULQDQ, à temps constant) quand il les a.

use alloc::vec::Vec;

use crate::sha2::egaux;

/// Un chiffre authentifié : nonce de 12 octets, étiquette de 16.
pub trait Aead {
    /// Chiffre `d` sur place et y ajoute l'étiquette.
    fn sceller(&self, nonce: &[u8; 12], aad: &[u8], d: &mut Vec<u8>);
    /// Vérifie et déchiffre sur place (l'étiquette est retirée) ; faux si le message est faux.
    fn ouvrir(&self, nonce: &[u8; 12], aad: &[u8], d: &mut Vec<u8>) -> bool;
}

// --- AES ----------------------------------------------------------------------------------------------------

const fn fois2(x: u8) -> u8 {
    (x << 1) ^ if x & 0x80 != 0 { 0x1b } else { 0 }
}

const fn table_s() -> [u8; 256] {
    // Inverse dans GF(2^8) par 3 générateur (log/exp), puis transformation affine.
    let mut exp = [0u8; 256];
    let mut log = [0u8; 256];
    let mut x: u8 = 1;
    let mut i = 0;
    while i < 255 {
        exp[i] = x;
        log[x as usize] = i as u8;
        x ^= fois2(x);
        i += 1;
    }
    let mut s = [0u8; 256];
    let mut v = 0;
    while v < 256 {
        let inv = if v == 0 { 0 } else { exp[(255 - log[v] as usize) % 255] };
        let b = inv;
        s[v] = b ^ b.rotate_left(1) ^ b.rotate_left(2) ^ b.rotate_left(3) ^ b.rotate_left(4) ^ 0x63;
        v += 1;
    }
    s
}

const S: [u8; 256] = table_s();

pub struct Aes {
    cles: [[u8; 16]; 15],
    tours: usize,
}

impl Aes {
    /// Clé de 16 ou 32 octets.
    pub fn new(cle: &[u8]) -> Aes {
        let nk = cle.len() / 4;
        let tours = nk + 6;
        let mut w = [[0u8; 4]; 60];
        for i in 0..nk {
            w[i].copy_from_slice(&cle[4 * i..4 * i + 4]);
        }
        let mut rcon = 1u8;
        for i in nk..4 * (tours + 1) {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = [S[t[1] as usize] ^ rcon, S[t[2] as usize], S[t[3] as usize], S[t[0] as usize]];
                rcon = fois2(rcon);
            } else if nk > 6 && i % nk == 4 {
                t = t.map(|b| S[b as usize]);
            }
            for j in 0..4 {
                w[i][j] = w[i - nk][j] ^ t[j];
            }
        }
        let mut cles = [[0u8; 16]; 15];
        for (r, c) in cles.iter_mut().enumerate().take(tours + 1) {
            for j in 0..4 {
                c[4 * j..4 * j + 4].copy_from_slice(&w[4 * r + j]);
            }
        }
        Aes { cles, tours }
    }

    pub fn chiffrer(&self, b: &mut [u8; 16]) {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if materiel::present() {
            // SAFETY: le processeur a AES-NI (vu par cpuid).
            unsafe { materiel::bloc(&self.cles, self.tours, b) };
            return;
        }
        self.chiffrer_logiciel(b);
    }

    /// Le chiffrement écrit à la main (aussi là où le processeur a AES-NI : pour le comparer).
    pub fn chiffrer_logiciel(&self, b: &mut [u8; 16]) {
        for i in 0..16 {
            b[i] ^= self.cles[0][i];
        }
        for r in 1..=self.tours {
            // Substitution et décalage des lignes (l'octet i est à la ligne i % 4, colonne i / 4).
            let mut t = [0u8; 16];
            for c in 0..4 {
                for l in 0..4 {
                    t[4 * c + l] = S[b[4 * ((c + l) % 4) + l] as usize];
                }
            }
            if r != self.tours {
                for c in 0..4 {
                    let a = [t[4 * c], t[4 * c + 1], t[4 * c + 2], t[4 * c + 3]];
                    let x = a[0] ^ a[1] ^ a[2] ^ a[3];
                    for l in 0..4 {
                        t[4 * c + l] = a[l] ^ x ^ fois2(a[l] ^ a[(l + 1) % 4]);
                    }
                }
            }
            for i in 0..16 {
                b[i] = t[i] ^ self.cles[r][i];
            }
        }
    }
}

/// Multiplication dans GF(2^128) de GCM (bits inversés).
fn gf_mul(x: u128, y: u128) -> u128 {
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        let bit = (x >> (127 - i)) & 1;
        z ^= v & 0u128.wrapping_sub(bit);
        let bas = v & 1;
        v >>= 1;
        v ^= (0xE1u128 << 120) & 0u128.wrapping_sub(bas);
    }
    z
}

pub struct AesGcm {
    aes: Aes,
    h: u128,
}

impl AesGcm {
    pub fn new(cle: &[u8]) -> AesGcm {
        let aes = Aes::new(cle);
        let mut h = [0u8; 16];
        aes.chiffrer(&mut h);
        AesGcm { aes, h: u128::from_be_bytes(h) }
    }

    fn ghash(&self, aad: &[u8], c: &[u8]) -> u128 {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if materiel::present() {
            // SAFETY: le processeur a PCLMULQDQ (vu par cpuid).
            return unsafe { materiel::ghash(self.h, aad, c) };
        }
        self.ghash_logiciel(aad, c)
    }

    fn ghash_logiciel(&self, aad: &[u8], c: &[u8]) -> u128 {
        let mut y = 0u128;
        for d in [aad, c] {
            for m in d.chunks(16) {
                let mut b = [0u8; 16];
                b[..m.len()].copy_from_slice(m);
                y = gf_mul(y ^ u128::from_be_bytes(b), self.h);
            }
        }
        let longueurs = ((aad.len() as u128 * 8) << 64) | (c.len() as u128 * 8);
        gf_mul(y ^ longueurs, self.h)
    }

    fn ctr(&self, nonce: &[u8; 12], debut: u32, d: &mut [u8]) {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if materiel::present() {
            // SAFETY: le processeur a AES-NI (vu par cpuid).
            unsafe { materiel::ctr(&self.aes.cles, self.aes.tours, nonce, debut, d) };
            return;
        }
        let mut compteur = debut;
        for m in d.chunks_mut(16) {
            let mut b = [0u8; 16];
            b[..12].copy_from_slice(nonce);
            b[12..].copy_from_slice(&compteur.to_be_bytes());
            self.aes.chiffrer(&mut b);
            for (x, k) in m.iter_mut().zip(b) {
                *x ^= k;
            }
            compteur = compteur.wrapping_add(1);
        }
    }

    fn etiquette(&self, nonce: &[u8; 12], aad: &[u8], c: &[u8]) -> [u8; 16] {
        let mut j0 = [0u8; 16];
        j0[..12].copy_from_slice(nonce);
        j0[15] = 1;
        self.aes.chiffrer(&mut j0);
        (u128::from_be_bytes(j0) ^ self.ghash(aad, c)).to_be_bytes()
    }
}

impl Aead for AesGcm {
    fn sceller(&self, nonce: &[u8; 12], aad: &[u8], d: &mut Vec<u8>) {
        self.ctr(nonce, 2, d);
        let t = self.etiquette(nonce, aad, d);
        d.extend_from_slice(&t);
    }
    fn ouvrir(&self, nonce: &[u8; 12], aad: &[u8], d: &mut Vec<u8>) -> bool {
        if d.len() < 16 {
            return false;
        }
        let n = d.len() - 16;
        let t = self.etiquette(nonce, aad, &d[..n]);
        if !egaux(&t, &d[n..]) {
            return false;
        }
        d.truncate(n);
        self.ctr(nonce, 2, d);
        true
    }
}

/// AES-GCM par les instructions du processeur.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
pub mod materiel {
    use core::arch::x86_64::*;
    use core::sync::atomic::{AtomicU8, Ordering};

    /// 0 : pas encore regardé ; 1 : absent ; 2 : présent ; 3 : écarté (`forcer_logiciel`).
    static ETAT: AtomicU8 = AtomicU8::new(0);

    /// Le processeur a AES-NI et PCLMULQDQ.
    pub fn present() -> bool {
        match ETAT.load(Ordering::Relaxed) {
            0 => {
                let c = __cpuid(1).ecx;
                let oui = c & (1 << 25) != 0 && c & (1 << 1) != 0;
                ETAT.store(if oui { 2 } else { 1 }, Ordering::Relaxed);
                oui
            }
            e => e == 2,
        }
    }

    /// Pour les essais : ne plus se servir des instructions (ou s'en resservir).
    pub fn forcer_logiciel(oui: bool) {
        ETAT.store(if oui { 3 } else { 0 }, Ordering::Relaxed);
    }

    #[inline(always)]
    unsafe fn charger(b: &[u8; 16]) -> __m128i {
        unsafe { _mm_loadu_si128(b.as_ptr().cast()) }
    }

    #[target_feature(enable = "aes")]
    pub unsafe fn bloc(cles: &[[u8; 16]; 15], tours: usize, b: &mut [u8; 16]) {
        unsafe {
            let mut x = _mm_xor_si128(charger(b), charger(&cles[0]));
            for c in &cles[1..tours] {
                x = _mm_aesenc_si128(x, charger(c));
            }
            x = _mm_aesenclast_si128(x, charger(&cles[tours]));
            _mm_storeu_si128(b.as_mut_ptr().cast(), x);
        }
    }

    /// Le compteur de GCM (nonce, compteur de 32 bits gros-boutiste), quatre blocs à la fois.
    #[target_feature(enable = "aes")]
    pub unsafe fn ctr(cles: &[[u8; 16]; 15], tours: usize, nonce: &[u8; 12], debut: u32, d: &mut [u8]) {
        unsafe {
            let k: [__m128i; 15] = core::array::from_fn(|i| charger(&cles[i]));
            let mut compteur = debut;
            let mut morceaux = d.chunks_exact_mut(64);
            let bloc_de = |n: u32| {
                let mut b = [0u8; 16];
                b[..12].copy_from_slice(nonce);
                b[12..].copy_from_slice(&n.to_be_bytes());
                charger(&b)
            };
            for m in &mut morceaux {
                let mut x = [0; 4].map(|_| {
                    let b = _mm_xor_si128(bloc_de(compteur), k[0]);
                    compteur = compteur.wrapping_add(1);
                    b
                });
                for c in &k[1..tours] {
                    for v in &mut x {
                        *v = _mm_aesenc_si128(*v, *c);
                    }
                }
                for (i, v) in x.iter().enumerate() {
                    let f = _mm_aesenclast_si128(*v, k[tours]);
                    let p = m[16 * i..].as_mut_ptr().cast::<__m128i>();
                    _mm_storeu_si128(p, _mm_xor_si128(_mm_loadu_si128(p), f));
                }
            }
            for m in morceaux.into_remainder().chunks_mut(16) {
                let mut x = _mm_xor_si128(bloc_de(compteur), k[0]);
                compteur = compteur.wrapping_add(1);
                for c in &k[1..tours] {
                    x = _mm_aesenc_si128(x, *c);
                }
                let mut f = [0u8; 16];
                _mm_storeu_si128(f.as_mut_ptr().cast(), _mm_aesenclast_si128(x, k[tours]));
                for (o, b) in m.iter_mut().zip(f) {
                    *o ^= b;
                }
            }
        }
    }

    /// Multiplication de GHASH sur des blocs aux octets retournés (les `u128` gros-boutistes du code écrit à
    /// la main) : produit sans retenue puis réduction (Gueron et Kounavis, « Intel Carry-Less Multiplication
    /// Instruction and its Usage for Computing the GCM Mode », algorithme 5).
    #[target_feature(enable = "pclmulqdq,sse2")]
    unsafe fn mul(a: __m128i, b: __m128i) -> __m128i {
        let mut t3 = _mm_clmulepi64_si128(a, b, 0x00);
        let mut t4 = _mm_clmulepi64_si128(a, b, 0x10);
        let mut t5 = _mm_clmulepi64_si128(a, b, 0x01);
        let mut t6 = _mm_clmulepi64_si128(a, b, 0x11);
        t4 = _mm_xor_si128(t4, t5);
        t5 = _mm_slli_si128(t4, 8);
        t4 = _mm_srli_si128(t4, 8);
        t3 = _mm_xor_si128(t3, t5);
        t6 = _mm_xor_si128(t6, t4);
        // Décalage d'un bit vers la gauche du produit de 256 bits (bits retournés).
        let mut t7 = _mm_srli_epi32(t3, 31);
        let mut t8 = _mm_srli_epi32(t6, 31);
        t3 = _mm_slli_epi32(t3, 1);
        t6 = _mm_slli_epi32(t6, 1);
        let t9 = _mm_srli_si128(t7, 12);
        t8 = _mm_slli_si128(t8, 4);
        t7 = _mm_slli_si128(t7, 4);
        t3 = _mm_or_si128(t3, t7);
        t6 = _mm_or_si128(t6, t8);
        t6 = _mm_or_si128(t6, t9);
        // Réduction modulo x^128 + x^7 + x^2 + x + 1.
        t7 = _mm_slli_epi32(t3, 31);
        t8 = _mm_slli_epi32(t3, 30);
        let t9 = _mm_slli_epi32(t3, 25);
        t7 = _mm_xor_si128(t7, t8);
        t7 = _mm_xor_si128(t7, t9);
        t8 = _mm_srli_si128(t7, 4);
        t7 = _mm_slli_si128(t7, 12);
        t3 = _mm_xor_si128(t3, t7);
        let mut t2 = _mm_srli_epi32(t3, 1);
        t4 = _mm_srli_epi32(t3, 2);
        t5 = _mm_srli_epi32(t3, 7);
        t2 = _mm_xor_si128(t2, t4);
        t2 = _mm_xor_si128(t2, t5);
        t2 = _mm_xor_si128(t2, t8);
        t3 = _mm_xor_si128(t3, t2);
        _mm_xor_si128(t6, t3)
    }

    fn vers(x: u128) -> __m128i {
        // SAFETY: lecture de 16 octets d'un u128 (petit-boutiste en mémoire, comme le registre).
        unsafe { _mm_loadu_si128((&raw const x).cast()) }
    }

    fn depuis(x: __m128i) -> u128 {
        let mut r = 0u128;
        // SAFETY: écriture de 16 octets dans un u128.
        unsafe { _mm_storeu_si128((&raw mut r).cast(), x) };
        r
    }

    /// Une multiplication seule (pour la comparer au code écrit à la main).
    pub fn produit(a: u128, b: u128) -> u128 {
        // SAFETY: appelé seulement si `present()`.
        assert!(present());
        unsafe { depuis(mul(vers(a), vers(b))) }
    }

    #[target_feature(enable = "pclmulqdq,sse2")]
    pub unsafe fn ghash(h: u128, aad: &[u8], c: &[u8]) -> u128 {
        unsafe {
            let hh = vers(h);
            let mut y = _mm_setzero_si128();
            for d in [aad, c] {
                for m in d.chunks(16) {
                    let mut b = [0u8; 16];
                    b[..m.len()].copy_from_slice(m);
                    y = mul(_mm_xor_si128(y, vers(u128::from_be_bytes(b))), hh);
                }
            }
            let longueurs = ((aad.len() as u128 * 8) << 64) | (c.len() as u128 * 8);
            depuis(mul(_mm_xor_si128(y, vers(longueurs)), hh))
        }
    }
}

/// Une multiplication de GHASH écrite à la main (pour les essais).
pub fn gf_mul_logiciel(x: u128, y: u128) -> u128 {
    gf_mul(x, y)
}

// --- ChaCha20-Poly1305 --------------------------------------------------------------------------------------

fn quart(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// Un bloc de 64 octets du flot ChaCha20.
pub fn chacha20_bloc(cle: &[u8; 32], compteur: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut e = [0u32; 16];
    e[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
    for i in 0..8 {
        e[4 + i] = u32::from_le_bytes(cle[4 * i..4 * i + 4].try_into().unwrap());
    }
    e[12] = compteur;
    for i in 0..3 {
        e[13 + i] = u32::from_le_bytes(nonce[4 * i..4 * i + 4].try_into().unwrap());
    }
    let mut s = e;
    for _ in 0..10 {
        quart(&mut s, 0, 4, 8, 12);
        quart(&mut s, 1, 5, 9, 13);
        quart(&mut s, 2, 6, 10, 14);
        quart(&mut s, 3, 7, 11, 15);
        quart(&mut s, 0, 5, 10, 15);
        quart(&mut s, 1, 6, 11, 12);
        quart(&mut s, 2, 7, 8, 13);
        quart(&mut s, 3, 4, 9, 14);
    }
    let mut r = [0u8; 64];
    for i in 0..16 {
        r[4 * i..4 * i + 4].copy_from_slice(&s[i].wrapping_add(e[i]).to_le_bytes());
    }
    r
}

/// Poly1305 (limbes de 26 bits).
pub struct Poly1305 {
    r: [u32; 5],
    s: [u32; 4],
    h: [u32; 5],
    reste: [u8; 16],
    n: usize,
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

impl Poly1305 {
    pub fn new(cle: &[u8; 32]) -> Poly1305 {
        let r = [
            le32(&cle[0..]) & 0x3ff_ffff,
            (le32(&cle[3..]) >> 2) & 0x3ff_ff03,
            (le32(&cle[6..]) >> 4) & 0x3ff_c0ff,
            (le32(&cle[9..]) >> 6) & 0x3f0_3fff,
            (le32(&cle[12..]) >> 8) & 0x00f_ffff,
        ];
        let s = [le32(&cle[16..]), le32(&cle[20..]), le32(&cle[24..]), le32(&cle[28..])];
        Poly1305 { r, s, h: [0; 5], reste: [0; 16], n: 0 }
    }

    fn bloc(&mut self, m: &[u8; 16], haut: u32) {
        let [r0, r1, r2, r3, r4] = self.r.map(u64::from);
        let (s1, s2, s3, s4) = (r1 * 5, r2 * 5, r3 * 5, r4 * 5);
        let h = &mut self.h;
        let h0 = u64::from(h[0] + (le32(&m[0..]) & 0x3ff_ffff));
        let h1 = u64::from(h[1] + ((le32(&m[3..]) >> 2) & 0x3ff_ffff));
        let h2 = u64::from(h[2] + ((le32(&m[6..]) >> 4) & 0x3ff_ffff));
        let h3 = u64::from(h[3] + ((le32(&m[9..]) >> 6) & 0x3ff_ffff));
        let h4 = u64::from(h[4] + ((le32(&m[12..]) >> 8) | haut));
        let d0 = h0 * r0 + h1 * s4 + h2 * s3 + h3 * s2 + h4 * s1;
        let mut d1 = h0 * r1 + h1 * r0 + h2 * s4 + h3 * s3 + h4 * s2;
        let mut d2 = h0 * r2 + h1 * r1 + h2 * r0 + h3 * s4 + h4 * s3;
        let mut d3 = h0 * r3 + h1 * r2 + h2 * r1 + h3 * r0 + h4 * s4;
        let mut d4 = h0 * r4 + h1 * r3 + h2 * r2 + h3 * r1 + h4 * r0;
        let m26 = 0x3ff_ffff;
        d1 += d0 >> 26;
        h[0] = (d0 & m26) as u32;
        d2 += d1 >> 26;
        h[1] = (d1 & m26) as u32;
        d3 += d2 >> 26;
        h[2] = (d2 & m26) as u32;
        d4 += d3 >> 26;
        h[3] = (d3 & m26) as u32;
        let c = d4 >> 26;
        h[4] = (d4 & m26) as u32;
        let h0 = u64::from(h[0]) + c * 5;
        h[0] = (h0 & m26) as u32;
        h[1] += (h0 >> 26) as u32;
    }

    pub fn ajouter(&mut self, mut d: &[u8]) {
        while !d.is_empty() {
            let k = (16 - self.n).min(d.len());
            self.reste[self.n..self.n + k].copy_from_slice(&d[..k]);
            self.n += k;
            d = &d[k..];
            if self.n == 16 {
                let b = self.reste;
                self.bloc(&b, 1 << 24);
                self.n = 0;
            }
        }
    }

    pub fn finir(mut self) -> [u8; 16] {
        if self.n > 0 {
            let mut b = [0u8; 16];
            b[..self.n].copy_from_slice(&self.reste[..self.n]);
            b[self.n] = 1;
            self.bloc(&b, 0);
        }
        let m = 0x3ff_ffffu32;
        let h = &mut self.h;
        let mut c;
        c = h[1] >> 26;
        h[1] &= m;
        h[2] += c;
        c = h[2] >> 26;
        h[2] &= m;
        h[3] += c;
        c = h[3] >> 26;
        h[3] &= m;
        h[4] += c;
        c = h[4] >> 26;
        h[4] &= m;
        h[0] += c * 5;
        c = h[0] >> 26;
        h[0] &= m;
        h[1] += c;
        let mut g = [0u32; 5];
        g[0] = h[0] + 5;
        c = g[0] >> 26;
        g[0] &= m;
        g[1] = h[1] + c;
        c = g[1] >> 26;
        g[1] &= m;
        g[2] = h[2] + c;
        c = g[2] >> 26;
        g[2] &= m;
        g[3] = h[3] + c;
        c = g[3] >> 26;
        g[3] &= m;
        g[4] = (h[4] + c).wrapping_sub(1 << 26);
        let masque = (g[4] >> 31).wrapping_sub(1);
        for i in 0..5 {
            h[i] = (h[i] & !masque) | (g[i] & masque);
        }
        let mots = [h[0] | (h[1] << 26), (h[1] >> 6) | (h[2] << 20), (h[2] >> 12) | (h[3] << 14), (h[3] >> 18) | (h[4] << 8)];
        let mut r = [0u8; 16];
        let mut f = 0u64;
        for i in 0..4 {
            f = u64::from(mots[i]) + u64::from(self.s[i]) + (f >> 32);
            r[4 * i..4 * i + 4].copy_from_slice(&(f as u32).to_le_bytes());
        }
        r
    }
}

pub struct ChaCha20Poly1305 {
    cle: [u8; 32],
}

impl ChaCha20Poly1305 {
    pub fn new(cle: &[u8]) -> ChaCha20Poly1305 {
        ChaCha20Poly1305 { cle: cle.try_into().unwrap() }
    }

    fn flot(&self, nonce: &[u8; 12], d: &mut [u8]) {
        for (i, m) in d.chunks_mut(64).enumerate() {
            let k = chacha20_bloc(&self.cle, i as u32 + 1, nonce);
            for (x, y) in m.iter_mut().zip(k) {
                *x ^= y;
            }
        }
    }

    fn etiquette(&self, nonce: &[u8; 12], aad: &[u8], c: &[u8]) -> [u8; 16] {
        let k = chacha20_bloc(&self.cle, 0, nonce);
        let mut p = Poly1305::new(k[..32].try_into().unwrap());
        let zeros = [0u8; 16];
        p.ajouter(aad);
        p.ajouter(&zeros[..(16 - aad.len() % 16) % 16]);
        p.ajouter(c);
        p.ajouter(&zeros[..(16 - c.len() % 16) % 16]);
        p.ajouter(&(aad.len() as u64).to_le_bytes());
        p.ajouter(&(c.len() as u64).to_le_bytes());
        p.finir()
    }
}

impl Aead for ChaCha20Poly1305 {
    fn sceller(&self, nonce: &[u8; 12], aad: &[u8], d: &mut Vec<u8>) {
        self.flot(nonce, d);
        let t = self.etiquette(nonce, aad, d);
        d.extend_from_slice(&t);
    }
    fn ouvrir(&self, nonce: &[u8; 12], aad: &[u8], d: &mut Vec<u8>) -> bool {
        if d.len() < 16 {
            return false;
        }
        let n = d.len() - 16;
        let t = self.etiquette(nonce, aad, &d[..n]);
        if !egaux(&t, &d[n..]) {
            return false;
        }
        d.truncate(n);
        self.flot(nonce, d);
        true
    }
}
