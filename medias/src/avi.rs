//! Vidéo AVI : images JPEG (« MJPEG ») ou brutes (RVB 24 bits), son PCM. Le fichier reste en mémoire ; les
//! images sont décodées une à une, à la demande.

use alloc::vec::Vec;

use crate::wav::Forme;
use crate::{Erreur, Image, Lecteur, Resultat, u16_le, u32_le};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codage {
    Jpeg,
    Brut,
}

pub struct Avi<'a> {
    pub largeur: usize,
    pub hauteur: usize,
    /// Durée d'une image, en microsecondes.
    pub duree_image: u64,
    codage: Codage,
    images: Vec<&'a [u8]>,
    forme_son: Option<Forme>,
    son: Vec<&'a [u8]>,
}

/// Les blocs (identifiant, contenu) d'une liste RIFF ; un dernier bloc tronqué est coupé.
fn blocs(d: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut i = 0usize;
    core::iter::from_fn(move || {
        if i + 8 > d.len() {
            return None;
        }
        let id = &d[i..i + 4];
        let n = u32_le(d, i + 4).ok()? as usize;
        let c = &d[i + 8..(i + 8).saturating_add(n).min(d.len())];
        i = i.saturating_add(8).saturating_add(n).saturating_add(n & 1);
        Some((id, c))
    })
}

impl<'a> Avi<'a> {
    pub fn ouvrir(d: &'a [u8]) -> Resultat<Avi<'a>> {
        if !d.starts_with(b"RIFF") || d.get(8..12) != Some(b"AVI ") {
            return Err(Erreur::Invalide("en-tête AVI"));
        }
        let mut avi = Avi { largeur: 0, hauteur: 0, duree_image: 0, codage: Codage::Jpeg, images: Vec::new(), forme_son: None, son: Vec::new() };
        let mut pistes: Vec<(&[u8], &[u8])> = Vec::new(); // (genre, strf)
        let mut piste_video = None;
        let mut piste_son = None;
        for (id, c) in blocs(&d[12..]) {
            if id != b"LIST" || c.len() < 4 {
                continue;
            }
            match &c[..4] {
                b"hdrl" => {
                    for (id, c) in blocs(&c[4..]) {
                        if id == b"avih" {
                            avi.duree_image = u64::from(u32_le(c, 0)?);
                        } else if id == b"LIST" && c.starts_with(b"strl") {
                            let (mut genre, mut format): (&[u8], &[u8]) = (&[], &[]);
                            for (id, c) in blocs(&c[4..]) {
                                match id {
                                    b"strh" => genre = c.get(..4).unwrap_or(&[]),
                                    b"strf" => format = c,
                                    _ => {}
                                }
                            }
                            pistes.push((genre, format));
                        }
                    }
                }
                b"movi" => {
                    for (k, (genre, f)) in pistes.iter().enumerate() {
                        if *genre == b"vids" && piste_video.is_none() {
                            avi.largeur = u32_le(f, 4)? as usize;
                            avi.hauteur = (u32_le(f, 8)? as i32).unsigned_abs() as usize;
                            avi.codage = match f.get(16..20) {
                                Some(b"MJPG" | b"mjpg" | b"JPEG" | b"jpeg") => Codage::Jpeg,
                                Some([0, 0, 0, 0]) if u16_le(f, 14)? == 24 => Codage::Brut,
                                _ => return Err(Erreur::NonGere("codage vidéo (seuls MJPEG et RVB brut sont lus)")),
                            };
                            Image::nouvelle(avi.largeur, avi.hauteur)?;
                            piste_video = Some(k);
                        } else if *genre == b"auds" && piste_son.is_none() {
                            if let Ok(forme) = Forme::lire(f) {
                                avi.forme_son = Some(forme);
                                piste_son = Some(k);
                            }
                        }
                    }
                    let piste = |id: &[u8]| -> Option<usize> {
                        let n = core::str::from_utf8(id.get(..2)?).ok()?.parse::<usize>().ok()?;
                        Some(n)
                    };
                    let mut ranger = |id: &[u8], c: &'a [u8]| {
                        let p = piste(id);
                        if p.is_some() && p == piste_video && (id[2..] == *b"dc" || id[2..] == *b"db") && !c.is_empty() {
                            avi.images.push(c);
                        } else if p.is_some() && p == piste_son && id[2..] == *b"wb" {
                            avi.son.push(c);
                        }
                    };
                    for (id, c) in blocs(&c[4..]) {
                        if id == b"LIST" && c.starts_with(b"rec ") {
                            for (id, c) in blocs(&c[4..]) {
                                ranger(id, c);
                            }
                        } else {
                            ranger(id, c);
                        }
                    }
                }
                _ => {}
            }
        }
        if piste_video.is_none() || avi.images.is_empty() {
            return Err(Erreur::Invalide("pas d'images"));
        }
        if avi.duree_image == 0 {
            avi.duree_image = 40_000;
        }
        Ok(avi)
    }

    pub fn images(&self) -> usize {
        self.images.len()
    }

    /// Image `k` (de 0 à `images() - 1`).
    pub fn image(&self, k: usize) -> Resultat<Image> {
        let d = *self.images.get(k).ok_or(Erreur::Invalide("numéro d'image"))?;
        let im = match self.codage {
            Codage::Jpeg => crate::jpeg::lire(d)?,
            Codage::Brut => {
                let mut im = Image::nouvelle(self.largeur, self.hauteur)?;
                let pas = (self.largeur * 3 + 3) & !3;
                for y in 0..self.hauteur {
                    let l = d.get((self.hauteur - 1 - y) * pas..).ok_or(Erreur::Tronque)?;
                    for x in 0..self.largeur {
                        let p = l.get(3 * x..3 * x + 3).ok_or(Erreur::Tronque)?;
                        im.pixels[y * self.largeur + x] = 0xFF00_0000 | u32::from(p[2]) << 16 | u32::from(p[1]) << 8 | u32::from(p[0]);
                    }
                }
                im
            }
        };
        Ok(im)
    }

    /// Le son de la vidéo, s'il y en a un.
    pub fn son(&self) -> Option<SonAvi<'_, 'a>> {
        Some(SonAvi { forme: self.forme_son?, blocs: &self.son, k: 0, reste: Vec::new() })
    }
}

pub struct SonAvi<'b, 'a> {
    forme: Forme,
    blocs: &'b [&'a [u8]],
    k: usize,
    /// Octets d'une trame coupée entre deux blocs.
    reste: Vec<u8>,
}

impl Lecteur for SonAvi<'_, '_> {
    fn frequence(&self) -> u32 {
        self.forme.frequence
    }

    fn trames(&self) -> Option<u64> {
        Some((self.blocs.iter().map(|b| b.len()).sum::<usize>() / self.forme.octets_trame()) as u64)
    }

    fn suite(&mut self, sortie: &mut Vec<[i16; 2]>) -> Resultat<bool> {
        let Some(b) = self.blocs.get(self.k) else { return Ok(false) };
        self.k += 1;
        self.reste.extend_from_slice(b);
        let n = self.reste.len() / self.forme.octets_trame() * self.forme.octets_trame();
        self.forme.convertir(&self.reste[..n], sortie);
        self.reste.drain(..n);
        Ok(self.k < self.blocs.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai;

    #[test]
    fn film() {
        let d = essai::fichier("film.avi");
        let a = Avi::ouvrir(&d).unwrap();
        assert_eq!((a.largeur, a.hauteur, a.images(), a.duree_image), (64, 48, 6, 100_000));
        for k in [0, 5] {
            let im = a.image(k).unwrap();
            let (moyen, max) = crate::jpeg::tests::ecarts(&alloc::format!("film-{k}"), &im);
            assert!(moyen < 3.0 && max < 64, "image {k} : {moyen} {max}");
        }
        let mut s = a.son().unwrap();
        assert_eq!(s.frequence(), 11025);
        let v = crate::wav::tout(&mut s).unwrap();
        let attendu: Vec<i16> = essai::fichier("film.son").chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(v.iter().map(|t| t[0]).collect::<Vec<_>>(), attendu);
    }

    #[test]
    fn fichiers_abimes() {
        essai::abimer(&essai::fichier("film.avi"), 1500, |c| {
            if let Ok(a) = Avi::ouvrir(c) {
                for k in 0..a.images() {
                    let _ = a.image(k);
                }
                if let Some(mut s) = a.son() {
                    let _ = crate::wav::tout(&mut s);
                }
            }
        });
    }
}
