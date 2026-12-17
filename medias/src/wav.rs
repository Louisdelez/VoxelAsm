//! Sons WAV : PCM entier 8, 16, 24 ou 32 bits, ou flottant 32 bits, une voie ou plus (les deux premières sont
//! gardées), forme « extensible » comprise.

use alloc::vec::Vec;

use crate::{Erreur, Lecteur, Resultat, u16_le, u32_le};

/// La forme des échantillons (aussi celle du son d'une vidéo AVI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Forme {
    pub canaux: usize,
    pub bits: usize,
    pub flottant: bool,
    pub frequence: u32,
}

impl Forme {
    /// Lit un en-tête `WAVEFORMATEX` (bloc `fmt ` d'un WAV, `strf` d'une piste son AVI).
    pub fn lire(f: &[u8]) -> Resultat<Forme> {
        let mut genre = u16_le(f, 0)?;
        let canaux = usize::from(u16_le(f, 2)?);
        let frequence = u32_le(f, 4)?;
        let bits = usize::from(u16_le(f, 14)?);
        if genre == 0xFFFE {
            genre = u16_le(f, 24)?; // sous-format (premiers octets du GUID)
        }
        let flottant = match genre {
            1 => false,
            3 => true,
            _ => return Err(Erreur::NonGere("son WAV compressé")),
        };
        if canaux == 0 || canaux > 16 || !(1000..=384_000).contains(&frequence) {
            return Err(Erreur::Invalide("forme du son"));
        }
        if !(if flottant { bits == 32 } else { matches!(bits, 8 | 16 | 24 | 32) }) {
            return Err(Erreur::NonGere("taille d'échantillon"));
        }
        Ok(Forme { canaux, bits, flottant, frequence })
    }

    pub fn octets_trame(&self) -> usize {
        self.canaux * self.bits / 8
    }

    fn echantillon(&self, o: &[u8]) -> i16 {
        match (self.bits, self.flottant) {
            (8, _) => (i16::from(o[0]) - 128) << 8,
            (16, _) => i16::from_le_bytes([o[0], o[1]]),
            (24, _) => i16::from_le_bytes([o[1], o[2]]),
            (_, false) => i16::from_le_bytes([o[2], o[3]]),
            (_, true) => {
                let f = f32::from_le_bytes([o[0], o[1], o[2], o[3]]);
                // NaN → 0 ; la conversion sature.
                (f * 32767.0) as i16
            }
        }
    }

    /// Les trames entières de `d`, en stéréo 16 bits.
    pub fn convertir(&self, d: &[u8], sortie: &mut Vec<[i16; 2]>) {
        let (n, e) = (self.octets_trame(), self.bits / 8);
        for t in d.chunks_exact(n) {
            let g = self.echantillon(&t[..e]);
            let dr = if self.canaux > 1 { self.echantillon(&t[e..2 * e]) } else { g };
            sortie.push([g, dr]);
        }
    }
}

pub struct Wav<'a> {
    pub forme: Forme,
    donnees: &'a [u8],
    pos: usize,
}

impl<'a> Wav<'a> {
    pub fn ouvrir(d: &'a [u8]) -> Resultat<Wav<'a>> {
        if !d.starts_with(b"RIFF") || d.get(8..12) != Some(b"WAVE") {
            return Err(Erreur::Invalide("en-tête WAV"));
        }
        let mut i = 12;
        let mut forme = None;
        while i + 8 <= d.len() {
            let n = u32_le(d, i + 4)? as usize;
            let c = &d[i + 8..(i + 8).saturating_add(n).min(d.len())]; // un dernier bloc tronqué est gardé
            match &d[i..i + 4] {
                b"fmt " => forme = Some(Forme::lire(c)?),
                b"data" => {
                    let forme = forme.ok_or(Erreur::Invalide("données avant la forme"))?;
                    return Ok(Wav { forme, donnees: c, pos: 0 });
                }
                _ => {}
            }
            i = i.saturating_add(8 + n + (n & 1));
        }
        Err(Erreur::Invalide("pas de données"))
    }
}

impl Lecteur for Wav<'_> {
    fn frequence(&self) -> u32 {
        self.forme.frequence
    }

    fn trames(&self) -> Option<u64> {
        Some((self.donnees.len() / self.forme.octets_trame()) as u64)
    }

    fn suite(&mut self, sortie: &mut Vec<[i16; 2]>) -> Resultat<bool> {
        let n = self.forme.octets_trame() * 4096;
        let fin = (self.pos + n).min(self.donnees.len());
        self.forme.convertir(&self.donnees[self.pos..fin], sortie);
        self.pos = fin;
        Ok(self.pos + self.forme.octets_trame() <= self.donnees.len())
    }
}

/// Tout le son, en stéréo 16 bits.
pub fn tout(l: &mut dyn Lecteur) -> Resultat<Vec<[i16; 2]>> {
    let mut v = Vec::new();
    while l.suite(&mut v)? {
        if v.len() > 1 << 28 {
            return Err(Erreur::TropGrand);
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai;

    pub fn brut16(nom: &str) -> Vec<[i16; 2]> {
        // Les échantillons du WAV d'essai, lus directement (16 bits stéréo).
        let d = essai::fichier(nom);
        let i = d.windows(4).position(|w| w == b"data").unwrap() + 8;
        d[i..].chunks_exact(4).map(|c| [i16::from_le_bytes([c[0], c[1]]), i16::from_le_bytes([c[2], c[3]])]).collect()
    }

    #[test]
    fn formes() {
        let d = essai::fichier("stereo16.wav");
        let mut w = Wav::ouvrir(&d).unwrap();
        assert_eq!(w.forme, Forme { canaux: 2, bits: 16, flottant: false, frequence: 44100 });
        let s = tout(&mut w).unwrap();
        assert_eq!(s, brut16("stereo16.wav"));
        for (nom, freq, n, crete) in [("mono8.wav", 22050, 11025, 25600), ("mono24.wav", 48000, 24000, 11718), ("flottant.wav", 48000, 4800, 8191)] {
            let d = essai::fichier(nom);
            let mut w = Wav::ouvrir(&d).unwrap();
            assert_eq!(w.frequence(), freq, "{nom}");
            let s = tout(&mut w).unwrap();
            assert_eq!(s.len(), n, "{nom}");
            let c = s.iter().map(|t| i32::from(t[0].unsigned_abs())).max().unwrap();
            assert!((c - crete).abs() < 300, "{nom} : crête {c} au lieu de {crete}");
        }
    }

    #[test]
    fn fichiers_abimes() {
        essai::abimer(&essai::fichier("mono24.wav"), 2000, |c| {
            if let Ok(mut w) = Wav::ouvrir(c) {
                let _ = tout(&mut w);
            }
        });
    }
}
