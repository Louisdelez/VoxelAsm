//! Lecture des médias, sans bibliothèque extérieure : images PNG, JPEG et PPM, sons WAV et FLAC, vidéo AVI en
//! JPEG animé (« MJPEG », son PCM).
//!
//! Les fichiers viennent de n'importe où (une clé USB) : un fichier abîmé ou hostile donne une [`Erreur`],
//! jamais une panique ni une lecture hors des données ; les tailles sont bornées ([`PIXELS_MAX`]).

#![no_std]

extern crate alloc;

pub mod avi;
pub mod flac;
pub mod inflate;
pub mod jpeg;
pub mod png;
pub mod wav;

use alloc::vec::Vec;

/// Au plus 64 millions de pixels par image (256 Mio une fois décodée).
pub const PIXELS_MAX: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erreur {
    /// Le fichier s'arrête trop tôt.
    Tronque,
    /// Le contenu est incohérent.
    Invalide(&'static str),
    /// Une variante du format qui n'est pas lue.
    NonGere(&'static str),
    /// Image ou son trop grand.
    TropGrand,
}

impl core::fmt::Display for Erreur {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Erreur::Tronque => f.write_str("fichier tronqué"),
            Erreur::Invalide(m) => write!(f, "fichier invalide ({m})"),
            Erreur::NonGere(m) => write!(f, "non géré : {m}"),
            Erreur::TropGrand => f.write_str("trop grand"),
        }
    }
}

pub type Resultat<T> = Result<T, Erreur>;

/// Une image : pixels `0xAARRVVBB` (alpha 255 : opaque), ligne par ligne.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub largeur: usize,
    pub hauteur: usize,
    pub pixels: Vec<u32>,
}

impl Image {
    pub fn nouvelle(largeur: usize, hauteur: usize) -> Resultat<Image> {
        if largeur == 0 || hauteur == 0 {
            return Err(Erreur::Invalide("image vide"));
        }
        if largeur as u64 * hauteur as u64 > PIXELS_MAX {
            return Err(Erreur::TropGrand);
        }
        Ok(Image { largeur, hauteur, pixels: alloc::vec![0xFF00_0000; largeur * hauteur] })
    }

    /// Une copie réduite (moyenne des pixels de chaque case) qui tient dans `l × h`, proportions gardées.
    pub fn reduite(&self, l: usize, h: usize) -> Image {
        let k = ((self.largeur as u64 * 1024) / l.max(1) as u64).max((self.hauteur as u64 * 1024) / h.max(1) as u64).max(1024);
        let nl = ((self.largeur as u64 * 1024 / k) as usize).max(1);
        let nh = ((self.hauteur as u64 * 1024 / k) as usize).max(1);
        let mut pixels = Vec::with_capacity(nl * nh);
        for y in 0..nh {
            let (y0, y1) = (y * self.hauteur / nh, ((y + 1) * self.hauteur / nh).max(y * self.hauteur / nh + 1));
            for x in 0..nl {
                let (x0, x1) = (x * self.largeur / nl, ((x + 1) * self.largeur / nl).max(x * self.largeur / nl + 1));
                let mut s = [0u64; 4];
                for yy in y0..y1 {
                    for &p in &self.pixels[yy * self.largeur + x0..yy * self.largeur + x1] {
                        for (c, v) in s.iter_mut().enumerate() {
                            *v += u64::from((p >> (8 * c)) & 0xFF);
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u64;
                pixels.push((0..4).fold(0u32, |a, c| a | (((s[c] / n) as u32) << (8 * c))));
            }
        }
        Image { largeur: nl, hauteur: nh, pixels }
    }
}

/// Lit une image PNG, JPEG ou PPM (d'après ses premiers octets).
pub fn image(d: &[u8]) -> Resultat<Image> {
    if d.starts_with(&png::SIGNATURE) {
        png::lire(d)
    } else if d.starts_with(&[0xFF, 0xD8]) {
        jpeg::lire(d)
    } else if d.starts_with(b"P6") {
        ppm(d)
    } else {
        Err(Erreur::NonGere("format d'image inconnu"))
    }
}

/// Image PPM binaire (`P6`, 8 bits).
pub fn ppm(d: &[u8]) -> Resultat<Image> {
    // Trois nombres après « P6 », séparés de blancs (commentaires « # » permis), puis un blanc et les pixels.
    let mut i = 2;
    let mut n = [0usize; 3];
    for v in &mut n {
        loop {
            match d.get(i) {
                Some(b'#') => {
                    while d.get(i).is_some_and(|&c| c != b'\n') {
                        i += 1;
                    }
                }
                Some(c) if c.is_ascii_whitespace() => i += 1,
                Some(_) => break,
                None => return Err(Erreur::Tronque),
            }
        }
        let debut = i;
        while d.get(i).is_some_and(u8::is_ascii_digit) && i - debut < 9 {
            *v = *v * 10 + usize::from(d[i] - b'0');
            i += 1;
        }
        if i == debut {
            return Err(Erreur::Invalide("en-tête PPM"));
        }
    }
    if n[2] != 255 {
        return Err(Erreur::NonGere("PPM de plus de 8 bits"));
    }
    let mut im = Image::nouvelle(n[0], n[1])?;
    let p = d.get(i + 1..i + 1 + 3 * n[0] * n[1]).ok_or(Erreur::Tronque)?;
    for (x, c) in im.pixels.iter_mut().zip(p.chunks_exact(3)) {
        *x = 0xFF00_0000 | u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
    }
    Ok(im)
}

/// Change la fréquence d'un son (interpolation linéaire), morceau par morceau.
pub struct Reechantillonneur {
    /// Pas dans l'entrée pour une trame de sortie, en 1/2^32.
    pas: u64,
    /// Position de la prochaine trame de sortie, en 1/2^32, depuis la trame `precedente`.
    pos: u64,
    precedente: [i16; 2],
}

impl Reechantillonneur {
    pub fn new(de: u32, vers: u32) -> Reechantillonneur {
        Reechantillonneur { pas: (u64::from(de.max(1)) << 32) / u64::from(vers.max(1)), pos: 0, precedente: [0; 2] }
    }

    pub fn pousser(&mut self, entree: &[[i16; 2]], sortie: &mut Vec<[i16; 2]>) {
        if self.pas == 1 << 32 {
            sortie.extend_from_slice(entree);
            return;
        }
        // Trame i de l'entrée étendue : i = 0 → `precedente`, i ≥ 1 → entree[i − 1].
        let trame = |i: usize, p: [i16; 2]| if i == 0 { p } else { entree[i - 1] };
        loop {
            let i = (self.pos >> 32) as usize;
            if i + 1 > entree.len() {
                break;
            }
            let f = ((self.pos & 0xFFFF_FFFF) >> 16) as i32;
            let (a, b) = (trame(i, self.precedente), trame(i + 1, self.precedente));
            let m = |c: usize| (i32::from(a[c]) + (((i32::from(b[c]) - i32::from(a[c])) * f) >> 16)) as i16;
            sortie.push([m(0), m(1)]);
            self.pos += self.pas;
        }
        if let Some(&d) = entree.last() {
            self.precedente = d;
            self.pos -= (entree.len() as u64) << 32;
        }
    }
}

/// Un son décodé morceau par morceau.
pub trait Lecteur {
    /// Fréquence d'échantillonnage (Hz).
    fn frequence(&self) -> u32;
    /// Durée totale en trames, si elle est connue.
    fn trames(&self) -> Option<u64>;
    /// Ajoute les trames suivantes (gauche, droite) à `sortie` ; faux à la fin du son.
    fn suite(&mut self, sortie: &mut Vec<[i16; 2]>) -> Resultat<bool>;
}

/// Ouvre un son WAV ou FLAC (d'après ses premiers octets).
pub fn son<'a>(d: &'a [u8]) -> Resultat<alloc::boxed::Box<dyn Lecteur + 'a>> {
    if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WAVE") {
        Ok(alloc::boxed::Box::new(wav::Wav::ouvrir(d)?))
    } else if d.starts_with(b"fLaC") {
        Ok(alloc::boxed::Box::new(flac::Flac::ouvrir(d)?))
    } else {
        Err(Erreur::NonGere("format de son inconnu"))
    }
}

/// Lecture d'entiers dans un tableau, sans jamais sortir des données.
pub(crate) fn u16_be(d: &[u8], i: usize) -> Resultat<u16> {
    Ok(u16::from_be_bytes(d.get(i..i + 2).ok_or(Erreur::Tronque)?.try_into().unwrap()))
}
pub(crate) fn u32_be(d: &[u8], i: usize) -> Resultat<u32> {
    Ok(u32::from_be_bytes(d.get(i..i + 4).ok_or(Erreur::Tronque)?.try_into().unwrap()))
}
pub(crate) fn u16_le(d: &[u8], i: usize) -> Resultat<u16> {
    Ok(u16::from_le_bytes(d.get(i..i + 2).ok_or(Erreur::Tronque)?.try_into().unwrap()))
}
pub(crate) fn u32_le(d: &[u8], i: usize) -> Resultat<u32> {
    Ok(u32::from_le_bytes(d.get(i..i + 4).ok_or(Erreur::Tronque)?.try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reechantillonner() {
        // 44,1 kHz → 48 kHz, en morceaux de tailles diverses : même nombre de trames qu'en une fois, rampe gardée.
        let entree: Vec<[i16; 2]> = (0..44100).map(|k| [(k % 30000) as i16, -((k % 30000) as i16)]).collect();
        let mut r = Reechantillonneur::new(44100, 48000);
        let mut s = Vec::new();
        let mut k = 0;
        for n in [1, 7, 4096, 333, 10000].iter().cycle() {
            let fin = (k + n).min(entree.len());
            r.pousser(&entree[k..fin], &mut s);
            k = fin;
            if k == entree.len() {
                break;
            }
        }
        assert!((47_998..=48_001).contains(&s.len()), "{}", s.len());
        for w in s[10..20000].windows(2) {
            let d = i32::from(w[1][0]) - i32::from(w[0][0]);
            assert!((0..=1).contains(&d), "{w:?}");
        }
        let im = ppm(b"P6\n# essai\n2 1\n255\n\x10\x20\x30\x40\x50\x60").unwrap();
        assert_eq!(im.pixels, [0xFF10_2030, 0xFF40_5060]);
        assert!(ppm(b"P6 2 1 255 abc").is_err());
    }
}

#[cfg(test)]
pub(crate) mod essai {
    extern crate std;
    use alloc::vec::Vec;

    /// Un fichier de medias/essais.
    pub fn fichier(nom: &str) -> Vec<u8> {
        let chemin = std::format!("{}/essais/{}", env!("CARGO_MANIFEST_DIR"), nom);
        std::fs::read(&chemin).unwrap_or_else(|e| panic!("{chemin} : {e}"))
    }

    /// Des copies abîmées au hasard (octets changés, coupées) : `f` ne doit jamais paniquer.
    pub fn abimer(d: &[u8], essais: u32, mut f: impl FnMut(&[u8])) {
        let mut h = 0x9E37_79B9_7F4A_7C15u64;
        let mut hasard = move || {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            h
        };
        for k in 0..essais {
            let mut c = d.to_vec();
            let n = 1 + hasard() % 8;
            for _ in 0..n {
                let i = (hasard() % c.len() as u64) as usize;
                c[i] = hasard() as u8;
            }
            if k % 4 == 0 {
                let l = (hasard() % c.len() as u64) as usize;
                c.truncate(l);
            }
            f(&c);
        }
    }
}
