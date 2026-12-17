//! Écrire une image en PNG (sans compression : blocs « stockés » de deflate), pour ranger une toile.

use alloc::vec::Vec;

fn crc32(d: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in d {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn bloc(sortie: &mut Vec<u8>, genre: &[u8; 4], d: &[u8]) {
    sortie.extend_from_slice(&(d.len() as u32).to_be_bytes());
    let debut = sortie.len();
    sortie.extend_from_slice(genre);
    sortie.extend_from_slice(d);
    let c = crc32(&sortie[debut..]);
    sortie.extend_from_slice(&c.to_be_bytes());
}

/// Les octets d'un PNG (RVB 8 bits) de l'image `pixels` (`0x..RRVVBB`, ligne par ligne).
pub fn coder(pixels: &[u32], largeur: usize, hauteur: usize) -> Vec<u8> {
    // Lignes brutes : filtre 0, puis R V B.
    let mut brut = Vec::with_capacity(hauteur * (1 + 3 * largeur));
    for y in 0..hauteur {
        brut.push(0);
        for &p in &pixels[y * largeur..(y + 1) * largeur] {
            brut.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    // zlib : entête, blocs stockés d'au plus 65535 octets, somme Adler-32.
    let mut z = Vec::with_capacity(brut.len() + brut.len() / 65535 * 5 + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let morceaux: Vec<&[u8]> = brut.chunks(65535).collect();
    for (k, m) in morceaux.iter().enumerate() {
        z.push(u8::from(k + 1 == morceaux.len()));
        z.extend_from_slice(&(m.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(m.len() as u16)).to_le_bytes());
        z.extend_from_slice(m);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &o in &brut {
        a = (a + u32::from(o)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut s = Vec::with_capacity(z.len() + 64);
    s.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(largeur as u32).to_be_bytes());
    ihdr.extend_from_slice(&(hauteur as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    bloc(&mut s, b"IHDR", &ihdr);
    bloc(&mut s, b"IDAT", &z);
    bloc(&mut s, b"IEND", &[]);
    s
}
