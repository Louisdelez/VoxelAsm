//! Images PNG : toutes les sortes de pixels (gris, couleurs, palette, avec ou sans alpha, 1 à 16 bits),
//! entrelacement Adam7, transparence (tRNS) ; les sommes CRC des morceaux ne sont pas vérifiées (zlib l'est).

use alloc::vec;
use alloc::vec::Vec;

use crate::{Erreur, Image, Resultat, u32_be};

pub const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

struct Entete {
    largeur: usize,
    hauteur: usize,
    profondeur: u8,
    genre: u8,
    entrelace: bool,
}

impl Entete {
    fn canaux(&self) -> usize {
        match self.genre {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }

    /// Octets d'une ligne de `l` pixels (sans l'octet du filtre).
    fn octets_ligne(&self, l: usize) -> usize {
        (l * self.canaux() * usize::from(self.profondeur)).div_ceil(8)
    }

    /// Octets d'un pixel pour les filtres (au moins 1).
    fn octets_pixel(&self) -> usize {
        (self.canaux() * usize::from(self.profondeur)).div_ceil(8)
    }
}

pub fn lire(d: &[u8]) -> Resultat<Image> {
    if !d.starts_with(&SIGNATURE) {
        return Err(Erreur::Invalide("signature PNG"));
    }
    let mut i = 8;
    let mut entete: Option<Entete> = None;
    let mut palette: Vec<u32> = Vec::new();
    let mut transparent: Option<[u16; 3]> = None;
    let mut z: Vec<u8> = Vec::new();
    loop {
        let n = u32_be(d, i)? as usize;
        let genre = d.get(i + 4..i + 8).ok_or(Erreur::Tronque)?;
        let c = d.get(i + 8..i + 8 + n).ok_or(Erreur::Tronque)?;
        match genre {
            b"IHDR" => {
                if c.len() < 13 {
                    return Err(Erreur::Invalide("IHDR"));
                }
                let e = Entete {
                    largeur: u32_be(c, 0)? as usize,
                    hauteur: u32_be(c, 4)? as usize,
                    profondeur: c[8],
                    genre: c[9],
                    entrelace: c[12] == 1,
                };
                let permis: &[u8] = match e.genre {
                    0 => &[1, 2, 4, 8, 16],
                    3 => &[1, 2, 4, 8],
                    2 | 4 | 6 => &[8, 16],
                    _ => return Err(Erreur::Invalide("sorte de pixels")),
                };
                if !permis.contains(&e.profondeur) || c[10] != 0 || c[11] != 0 || c[12] > 1 {
                    return Err(Erreur::Invalide("IHDR"));
                }
                Image::nouvelle(e.largeur, e.hauteur)?; // tailles vérifiées
                if e.genre == 3 {
                    palette = vec![0xFF00_0000; 256];
                }
                entete = Some(e);
            }
            b"PLTE" => {
                for (k, p) in c.chunks_exact(3).take(256).enumerate() {
                    if let Some(x) = palette.get_mut(k) {
                        *x = 0xFF00_0000 | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]);
                    }
                }
            }
            b"tRNS" => match entete.as_ref().map(|e| e.genre) {
                Some(3) => {
                    for (k, &a) in c.iter().take(256).enumerate() {
                        if let Some(x) = palette.get_mut(k) {
                            *x = (*x & 0xFF_FFFF) | u32::from(a) << 24;
                        }
                    }
                }
                Some(0) if c.len() >= 2 => {
                    let g = crate::u16_be(c, 0)?;
                    transparent = Some([g, g, g]);
                }
                Some(2) if c.len() >= 6 => transparent = Some([crate::u16_be(c, 0)?, crate::u16_be(c, 2)?, crate::u16_be(c, 4)?]),
                _ => {}
            },
            b"IDAT" => {
                if z.len() + c.len() > 1 << 30 {
                    return Err(Erreur::TropGrand);
                }
                z.extend_from_slice(c);
            }
            b"IEND" => break,
            _ => {
                if genre[0] & 0x20 == 0 {
                    return Err(Erreur::NonGere("morceau PNG indispensable inconnu"));
                }
            }
        }
        i += 12 + n;
    }
    let e = entete.ok_or(Erreur::Invalide("pas d'IHDR"))?;
    // Taille exacte des données décompressées.
    let passes: Vec<(usize, usize, usize, usize)> = if e.entrelace {
        vec![(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]
    } else {
        vec![(0, 0, 1, 1)]
    };
    let taille_passe = |&(x0, y0, dx, dy): &(usize, usize, usize, usize)| {
        let (l, h) = (e.largeur.saturating_sub(x0).div_ceil(dx), e.hauteur.saturating_sub(y0).div_ceil(dy));
        (l, h)
    };
    let total: usize = passes.iter().map(taille_passe).filter(|&(l, h)| l > 0 && h > 0).map(|(l, h)| h * (1 + e.octets_ligne(l))).sum();
    let brut = crate::inflate::zlib(&z, total)?;
    if brut.len() < total {
        return Err(Erreur::Tronque);
    }
    let mut im = Image::nouvelle(e.largeur, e.hauteur)?;
    let mut pos = 0;
    let bpp = e.octets_pixel();
    for p in &passes {
        let (l, h) = taille_passe(p);
        if l == 0 || h == 0 {
            continue;
        }
        let ol = e.octets_ligne(l);
        let mut avant = vec![0u8; ol];
        let mut ligne = vec![0u8; ol];
        for y in 0..h {
            let filtre = brut[pos];
            ligne.copy_from_slice(&brut[pos + 1..pos + 1 + ol]);
            pos += 1 + ol;
            defiltrer(filtre, &mut ligne, &avant, bpp)?;
            for x in 0..l {
                let px = pixel(&e, &ligne, x, &palette, transparent);
                let (xx, yy) = (p.0 + x * p.2, p.1 + y * p.3);
                im.pixels[yy * e.largeur + xx] = px;
            }
            core::mem::swap(&mut avant, &mut ligne);
        }
    }
    Ok(im)
}

fn defiltrer(f: u8, l: &mut [u8], avant: &[u8], bpp: usize) -> Resultat<()> {
    match f {
        0 => {}
        1 => {
            for k in bpp..l.len() {
                l[k] = l[k].wrapping_add(l[k - bpp]);
            }
        }
        2 => {
            for k in 0..l.len() {
                l[k] = l[k].wrapping_add(avant[k]);
            }
        }
        3 => {
            for k in 0..l.len() {
                let a = if k >= bpp { u16::from(l[k - bpp]) } else { 0 };
                l[k] = l[k].wrapping_add(((a + u16::from(avant[k])) / 2) as u8);
            }
        }
        4 => {
            for k in 0..l.len() {
                let a = if k >= bpp { i16::from(l[k - bpp]) } else { 0 };
                let b = i16::from(avant[k]);
                let c = if k >= bpp { i16::from(avant[k - bpp]) } else { 0 };
                let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
                let p = if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c };
                l[k] = l[k].wrapping_add(p as u8);
            }
        }
        _ => return Err(Erreur::Invalide("filtre PNG")),
    }
    Ok(())
}

/// Valeur `k` (échantillon `k` de la ligne) sur `profondeur` bits.
fn echantillon(l: &[u8], k: usize, profondeur: u8) -> u16 {
    match profondeur {
        16 => u16::from_be_bytes([l[2 * k], l[2 * k + 1]]),
        8 => u16::from(l[k]),
        p => {
            let bit = k * usize::from(p);
            let o = l[bit / 8];
            let decale = 8 - usize::from(p) - bit % 8;
            u16::from(o >> decale) & ((1 << p) - 1)
        }
    }
}

fn pixel(e: &Entete, l: &[u8], x: usize, palette: &[u32], transparent: Option<[u16; 3]>) -> u32 {
    let c = e.canaux();
    let p = e.profondeur;
    let max = (1u32 << p) - 1;
    let huit = |v: u16| (u32::from(v) * 255 + max / 2) / max;
    let s = |k: usize| echantillon(l, x * c + k, p);
    match e.genre {
        3 => palette.get(usize::from(s(0))).copied().unwrap_or(0xFF00_0000),
        0 => {
            let v = s(0);
            let g = huit(v);
            let a = if transparent.is_some_and(|t| t[0] == v) { 0 } else { 255 };
            a << 24 | g << 16 | g << 8 | g
        }
        4 => {
            let g = huit(s(0));
            huit(s(1)) << 24 | g << 16 | g << 8 | g
        }
        2 => {
            let (r, v, b) = (s(0), s(1), s(2));
            let a = if transparent == Some([r, v, b]) { 0 } else { 255 };
            a << 24 | huit(r) << 16 | huit(v) << 8 | huit(b)
        }
        _ => huit(s(3)) << 24 | huit(s(0)) << 16 | huit(s(1)) << 8 | huit(s(2)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai;

    fn attendu(nom: &str) -> Vec<u32> {
        essai::fichier(nom).chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
    }

    #[test]
    fn toutes_les_sortes() {
        for nom in
            ["gris1", "gris8", "gris16", "rvb8", "rvb16", "palette4", "palette2", "grisalpha8", "rvba8", "rvba16", "rvba8-entrelace", "palette1-entrelace"]
        {
            let im = lire(&essai::fichier(&alloc::format!("{nom}.png"))).unwrap_or_else(|e| panic!("{nom} : {e}"));
            assert_eq!((im.largeur, im.hauteur), (37, 23), "{nom}");
            let a = attendu(&alloc::format!("{nom}.argb"));
            for (k, (&x, &y)) in im.pixels.iter().zip(&a).enumerate() {
                assert_eq!(x, y, "{nom} : pixel {} {} : {:08x} au lieu de {:08x}", k % 37, k / 37, x, y);
            }
        }
    }

    #[test]
    fn fichiers_abimes() {
        for nom in ["rvba8-entrelace.png", "palette4.png", "rvb16.png"] {
            essai::abimer(&essai::fichier(nom), 2000, |c| {
                let _ = lire(c);
            });
        }
    }

    #[test]
    fn reduite() {
        let im = lire(&essai::fichier("rvb8.png")).unwrap();
        let r = im.reduite(10, 10);
        assert_eq!((r.largeur, r.hauteur), (10, 6));
    }
}
