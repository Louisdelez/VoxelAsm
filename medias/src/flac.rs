//! Sons FLAC (sans perte) : toutes les sortes de sous-trames (constante, brute, prédiction fixe, LPC),
//! voies stéréo décorrélées, 4 à 32 bits ; rendu en stéréo 16 bits.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Erreur, Lecteur, Resultat};

struct Bits<'a> {
    d: &'a [u8],
    /// Position en bits.
    p: usize,
}

impl Bits<'_> {
    fn lire(&mut self, k: u32) -> Resultat<u32> {
        if k == 0 {
            return Ok(0);
        }
        if self.p + k as usize > self.d.len() * 8 {
            return Err(Erreur::Tronque);
        }
        let mut v = 0u64;
        for _ in 0..k {
            let o = self.d[self.p / 8];
            v = v << 1 | u64::from(o >> (7 - self.p % 8) & 1);
            self.p += 1;
        }
        Ok(v as u32)
    }

    fn signe(&mut self, k: u32) -> Resultat<i32> {
        if k == 0 {
            return Ok(0);
        }
        let v = self.lire(k)?;
        Ok(((v << (32 - k)) as i32) >> (32 - k))
    }

    /// Nombre de zéros avant le prochain 1 (codage unaire).
    fn unaire(&mut self) -> Resultat<u32> {
        let mut n = 0;
        loop {
            let i = self.p / 8;
            let o = *self.d.get(i).ok_or(Erreur::Tronque)?;
            let reste = o << (self.p % 8);
            if reste != 0 {
                let z = reste.leading_zeros();
                self.p += z as usize + 1;
                return Ok(n + z);
            }
            let k = 8 - (self.p % 8) as u32;
            n += k;
            self.p += k as usize;
            if n > 1 << 20 {
                return Err(Erreur::Invalide("code unaire"));
            }
        }
    }

    fn aligner(&mut self) {
        self.p = self.p.div_ceil(8) * 8;
    }
}

pub struct Flac<'a> {
    d: &'a [u8],
    pos: usize,
    frequence: u32,
    canaux: usize,
    bits: u32,
    total: u64,
}

impl<'a> Flac<'a> {
    pub fn ouvrir(d: &'a [u8]) -> Resultat<Flac<'a>> {
        if !d.starts_with(b"fLaC") {
            return Err(Erreur::Invalide("signature FLAC"));
        }
        let mut i = 4;
        let mut info = None;
        loop {
            let entete = *d.get(i).ok_or(Erreur::Tronque)?;
            let n = (crate::u32_be(d, i)? & 0xFF_FFFF) as usize;
            let bloc = d.get(i + 4..i + 4 + n).ok_or(Erreur::Tronque)?;
            if entete & 0x7F == 0 {
                if n < 34 {
                    return Err(Erreur::Invalide("STREAMINFO"));
                }
                let mut b = Bits { d: bloc, p: 80 };
                let frequence = b.lire(20)?;
                let canaux = b.lire(3)? as usize + 1;
                let bits = b.lire(5)? + 1;
                let total = u64::from(b.lire(4)?) << 32 | u64::from(b.lire(32)?);
                if frequence == 0 || bits < 4 {
                    return Err(Erreur::Invalide("STREAMINFO"));
                }
                info = Some((frequence, canaux, bits, total));
            }
            i += 4 + n;
            if entete & 0x80 != 0 {
                break;
            }
        }
        let (frequence, canaux, bits, total) = info.ok_or(Erreur::Invalide("pas de STREAMINFO"))?;
        Ok(Flac { d, pos: i, frequence, canaux, bits, total })
    }

    /// Décode la trame qui commence à `self.pos`.
    fn trame(&mut self, sortie: &mut Vec<[i16; 2]>) -> Resultat<()> {
        let debut = self.pos;
        let mut b = Bits { d: &self.d[debut..], p: 0 };
        if b.lire(14)? != 0x3FFE {
            return Err(Erreur::Invalide("synchronisation"));
        }
        b.lire(2)?;
        let code_taille = b.lire(4)?;
        let code_freq = b.lire(4)?;
        let assignation = b.lire(4)?;
        let code_bits = b.lire(3)?;
        b.lire(1)?;
        // Numéro de trame (codage à la UTF-8).
        let premier = b.lire(8)?;
        let suite = (!premier as u8).leading_zeros().saturating_sub(1);
        if premier & 0xC0 == 0x80 || suite > 6 {
            return Err(Erreur::Invalide("numéro de trame"));
        }
        for _ in 0..suite {
            if b.lire(8)? & 0xC0 != 0x80 {
                return Err(Erreur::Invalide("numéro de trame"));
            }
        }
        let taille = match code_taille {
            0 => return Err(Erreur::Invalide("taille de bloc")),
            1 => 192,
            2..=5 => 576 << (code_taille - 2),
            6 => b.lire(8)? as usize + 1,
            7 => b.lire(16)? as usize + 1,
            _ => 256 << (code_taille - 8),
        };
        match code_freq {
            12 => {
                b.lire(8)?;
            }
            13 | 14 => {
                b.lire(16)?;
            }
            15 => return Err(Erreur::Invalide("fréquence")),
            _ => {}
        }
        let bits = match code_bits {
            0 => self.bits,
            1 => 8,
            2 => 12,
            4 => 16,
            5 => 20,
            6 => 24,
            7 => 32,
            _ => return Err(Erreur::Invalide("taille d'échantillon")),
        };
        // Somme CRC-8 de l'en-tête.
        let n = b.p / 8;
        let crc = b.lire(8)? as u8;
        if crc8(&self.d[debut..debut + n]) != crc {
            return Err(Erreur::Invalide("somme de l'en-tête de trame"));
        }
        let canaux = if assignation < 8 { assignation as usize + 1 } else if assignation <= 10 { 2 } else { return Err(Erreur::Invalide("voies")) };
        let mut voies: Vec<Vec<i32>> = Vec::with_capacity(canaux);
        for c in 0..canaux {
            // La voie « différence » a un bit de plus.
            let plus = match assignation {
                8 | 10 => u32::from(c == 1),
                9 => u32::from(c == 0),
                _ => 0,
            };
            voies.push(sous_trame(&mut b, taille, bits + plus)?);
        }
        b.aligner();
        b.lire(16)?; // CRC-16 de la trame
        self.pos = debut + b.p / 8;
        if canaux >= 2 {
            let (g, d) = voies.split_at_mut(1);
            let (g, d) = (&mut g[0], &mut d[0]);
            for k in 0..taille {
                let (a, s) = (g[k], d[k]);
                (g[k], d[k]) = match assignation {
                    8 => (a, a.wrapping_sub(s)),
                    9 => (s.wrapping_add(a), s),
                    10 => {
                        let m = (a << 1) | (s & 1);
                        (m.wrapping_add(s) >> 1, m.wrapping_sub(s) >> 1)
                    }
                    _ => (a, s),
                };
            }
        }
        let decale = bits.saturating_sub(16);
        let monte = 16u32.saturating_sub(bits);
        let e = |v: i32| (((v >> decale) << monte).clamp(-32768, 32767)) as i16;
        for k in 0..taille {
            let g = e(voies[0][k]);
            sortie.push([g, if canaux > 1 { e(voies[1][k]) } else { g }]);
        }
        Ok(())
    }
}

fn sous_trame(b: &mut Bits, n: usize, mut bits: u32) -> Resultat<Vec<i32>> {
    if b.lire(1)? != 0 {
        return Err(Erreur::Invalide("sous-trame"));
    }
    let genre = b.lire(6)?;
    let mut perdus = 0;
    if b.lire(1)? == 1 {
        perdus = b.unaire()? + 1;
        if perdus >= bits {
            return Err(Erreur::Invalide("bits perdus"));
        }
        bits -= perdus;
    }
    if bits > 32 {
        return Err(Erreur::Invalide("taille d'échantillon"));
    }
    let mut s = vec![0i32; n];
    match genre {
        0 => {
            let v = b.signe(bits)?;
            s.fill(v);
        }
        1 => {
            for x in &mut s {
                *x = b.signe(bits)?;
            }
        }
        8..=12 => {
            let ordre = (genre - 8) as usize;
            if ordre > n {
                return Err(Erreur::Invalide("ordre"));
            }
            for x in &mut s[..ordre] {
                *x = b.signe(bits)?;
            }
            residu(b, &mut s, ordre)?;
            const COEFS: [&[i64]; 5] = [&[], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]];
            predire(&mut s, COEFS[ordre], 0);
        }
        32..=63 => {
            let ordre = (genre - 31) as usize;
            if ordre > n {
                return Err(Erreur::Invalide("ordre"));
            }
            for x in &mut s[..ordre] {
                *x = b.signe(bits)?;
            }
            let precision = b.lire(4)? + 1;
            if precision == 16 {
                return Err(Erreur::Invalide("précision LPC"));
            }
            let decalage = b.signe(5)?;
            if decalage < 0 {
                return Err(Erreur::Invalide("décalage LPC"));
            }
            let mut coefs = [0i64; 32];
            for c in &mut coefs[..ordre] {
                *c = i64::from(b.signe(precision)?);
            }
            residu(b, &mut s, ordre)?;
            predire(&mut s, &coefs[..ordre], decalage as u32);
        }
        _ => return Err(Erreur::Invalide("sorte de sous-trame")),
    }
    if perdus > 0 {
        for x in &mut s {
            *x = x.wrapping_shl(perdus);
        }
    }
    Ok(s)
}

/// Ajoute la prédiction aux résidus (`s[ordre..]`).
fn predire(s: &mut [i32], coefs: &[i64], decalage: u32) {
    let ordre = coefs.len();
    for k in ordre..s.len() {
        let p: i64 = coefs.iter().enumerate().map(|(j, &c)| c.wrapping_mul(i64::from(s[k - 1 - j]))).fold(0i64, i64::wrapping_add);
        s[k] = s[k].wrapping_add((p >> decalage) as i32);
    }
}

/// Résidus codés de Rice, en partitions.
fn residu(b: &mut Bits, s: &mut [i32], ordre: usize) -> Resultat<()> {
    let methode = b.lire(2)?;
    let largeur_param = match methode {
        0 => 4,
        1 => 5,
        _ => return Err(Erreur::Invalide("codage du résidu")),
    };
    let ordre_part = b.lire(4)?;
    let parts = 1usize << ordre_part;
    let n = s.len();
    if n % parts != 0 || n / parts < ordre {
        return Err(Erreur::Invalide("partitions"));
    }
    let mut k = ordre;
    for p in 0..parts {
        let fin = (p + 1) * (n / parts);
        let param = b.lire(largeur_param)?;
        if param == (1 << largeur_param) - 1 {
            let taille = b.lire(5)?;
            while k < fin {
                s[k] = b.signe(taille)?;
                k += 1;
            }
        } else {
            while k < fin {
                let q = b.unaire()?;
                let v = (q << param.min(31)) | b.lire(param)?;
                s[k] = ((v >> 1) as i32) ^ -((v & 1) as i32);
                k += 1;
            }
        }
    }
    Ok(())
}

fn crc8(d: &[u8]) -> u8 {
    let mut c = 0u8;
    for &o in d {
        c ^= o;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { c << 1 ^ 0x07 } else { c << 1 };
        }
    }
    c
}

impl Lecteur for Flac<'_> {
    fn frequence(&self) -> u32 {
        self.frequence
    }

    fn trames(&self) -> Option<u64> {
        (self.total > 0).then_some(self.total)
    }

    fn suite(&mut self, sortie: &mut Vec<[i16; 2]>) -> Resultat<bool> {
        let _ = (self.canaux, self.bits);
        if self.pos + 2 > self.d.len() {
            return Ok(false);
        }
        match self.trame(sortie) {
            Ok(()) => Ok(self.pos + 2 <= self.d.len()),
            Err(e) => {
                // Trame abîmée : on cherche la synchronisation suivante (le son continue après un trou).
                let depart = self.pos + 1;
                match self.d[depart.min(self.d.len())..].windows(2).position(|w| w[0] == 0xFF && w[1] & 0xFE == 0xF8) {
                    Some(k) => {
                        self.pos = depart + k;
                        Ok(true)
                    }
                    None if e == Erreur::Tronque => Ok(false),
                    None => Err(e),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{essai, wav};

    #[test]
    fn comme_le_wav() {
        for (flac, wav_) in [("stereo16.flac", "stereo16.wav"), ("mono24.flac", "mono24.wav")] {
            let d = essai::fichier(flac);
            let mut f = Flac::ouvrir(&d).unwrap();
            let s = wav::tout(&mut f).unwrap_or_else(|e| panic!("{flac} : {e}"));
            let w = essai::fichier(wav_);
            let attendu = wav::tout(&mut wav::Wav::ouvrir(&w).unwrap()).unwrap();
            assert_eq!(f.frequence(), wav::Wav::ouvrir(&w).unwrap().forme.frequence);
            assert_eq!(s.len(), attendu.len(), "{flac}");
            assert!(s == attendu, "{flac} : échantillons différents");
        }
    }

    #[test]
    fn fichiers_abimes() {
        essai::abimer(&essai::fichier("stereo16.flac"), 1500, |c| {
            if let Ok(mut f) = Flac::ouvrir(c) {
                let mut v = Vec::new();
                let mut tours = 0;
                while let Ok(true) = f.suite(&mut v) {
                    tours += 1;
                    assert!(tours < 100_000);
                }
            }
        });
    }
}
