//! Images JPEG : séquentielles (« baseline ») et progressives, codage de Huffman, 8 bits par échantillon, gris
//! ou couleurs (YCbCr, ou RVB d'après la marque Adobe), sous-échantillonnage quelconque (1 à 4), intervalles de
//! reprise. Les tables de Huffman absentes (images d'une vidéo MJPEG) sont les tables standard.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Erreur, Image, Resultat, u16_be};

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50,
    43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// `T[x][u] = 4096 · C(u) · cos((2x+1)uπ/16)`, `C(0) = 1/√2`.
const COS: [[i64; 8]; 8] = [
    [2896, 4017, 3784, 3406, 2896, 2276, 1567, 799],
    [2896, 3406, 1567, -799, -2896, -4017, -3784, -2276],
    [2896, 2276, -1567, -4017, -2896, 799, 3784, 3406],
    [2896, 799, -3784, -2276, 2896, 3406, -1567, -4017],
    [2896, -799, -3784, 2276, 2896, -3406, -1567, 4017],
    [2896, -2276, -1567, 4017, -2896, -799, 3784, -3406],
    [2896, -3406, 1567, 799, -2896, 4017, -3784, 2276],
    [2896, -4017, 3784, -3406, 2896, -2276, 1567, -799],
];

/// Tables de Huffman standard (annexe K de la norme) : longueurs, puis valeurs.
const DC_LUMA: ([u8; 16], &[u8]) = ([0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
const DC_CHROMA: ([u8; 16], &[u8]) = ([0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
const AC_LUMA: ([u8; 16], &[u8]) = (
    [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125],
    &[
        1, 2, 3, 0, 4, 17, 5, 18, 33, 49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145, 161, 8, 35, 66, 177, 193, 21, 82, 209, 240, 36, 51, 98,
        114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41, 42, 52, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86,
        87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 131, 132, 133, 134, 135, 136, 137, 138,
        146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186,
        194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 225, 226, 227, 228, 229, 230, 231, 232, 233,
        234, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250,
    ],
);
const AC_CHROMA: ([u8; 16], &[u8]) = (
    [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119],
    &[
        0, 1, 2, 3, 17, 4, 5, 33, 49, 6, 18, 65, 81, 7, 97, 113, 19, 34, 50, 129, 8, 20, 66, 145, 161, 177, 193, 9, 35, 51, 82, 240, 21, 98, 114,
        209, 10, 22, 36, 52, 225, 37, 241, 23, 24, 25, 26, 38, 39, 40, 41, 42, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85,
        86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 130, 131, 132, 133, 134, 135, 136,
        137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184,
        185, 186, 194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 226, 227, 228, 229, 230, 231, 232,
        233, 234, 242, 243, 244, 245, 246, 247, 248, 249, 250,
    ],
);

const RAPIDE: u32 = 9;

struct Huffman {
    /// Pour chaque suite de 9 bits : `valeur << 4 | longueur`, 0 si le code est plus long.
    rapide: Vec<u16>,
    maxcode: [i32; 18],
    decalage: [i32; 17],
    valeurs: Vec<u8>,
}

impl Huffman {
    fn new(longueurs: &[u8; 16], valeurs: &[u8]) -> Resultat<Huffman> {
        let total: usize = longueurs.iter().map(|&n| usize::from(n)).sum();
        if total > 256 || total > valeurs.len() {
            return Err(Erreur::Invalide("table de Huffman"));
        }
        let mut rapide = vec![0u16; 1 << RAPIDE];
        let mut maxcode = [-1i32; 18];
        let mut decalage = [0i32; 17];
        let (mut code, mut k) = (0i32, 0usize);
        for l in 1..=16usize {
            let n = i32::from(longueurs[l - 1]);
            decalage[l] = k as i32 - code;
            for _ in 0..n {
                if l as u32 <= RAPIDE {
                    let debut = (code as usize) << (RAPIDE as usize - l);
                    for e in &mut rapide[debut..debut + (1 << (RAPIDE as usize - l))] {
                        *e = u16::from(valeurs[k]) << 4 | l as u16;
                    }
                }
                code += 1;
                k += 1;
            }
            if n > 0 {
                maxcode[l] = code - 1;
            }
            if code > 1 << l {
                return Err(Erreur::Invalide("table de Huffman"));
            }
            code <<= 1;
        }
        maxcode[17] = i32::MAX;
        Ok(Huffman { rapide, maxcode, decalage, valeurs: valeurs[..total].to_vec() })
    }
}

/// Les bits du flux codé : octets `FF 00` → `FF`, arrêt (zéros) à la première marque.
struct Bits<'a> {
    d: &'a [u8],
    i: usize,
    tampon: u64,
    n: u32,
    /// Octets nuls fournis après la fin des données (un fichier tronqué) : borné.
    apres: u32,
}

impl<'a> Bits<'a> {
    fn remplir(&mut self) {
        while self.n <= 56 {
            let o = match self.d.get(self.i) {
                Some(&0xFF) => match self.d.get(self.i + 1) {
                    Some(0) => {
                        self.i += 2;
                        0xFF
                    }
                    _ => {
                        self.apres += 1;
                        0
                    }
                },
                Some(&o) => {
                    self.i += 1;
                    o
                }
                None => {
                    self.apres += 1;
                    0
                }
            };
            self.tampon |= u64::from(o) << (56 - self.n);
            self.n += 8;
        }
    }

    fn voir(&mut self, k: u32) -> u32 {
        if self.n < k {
            self.remplir();
        }
        (self.tampon >> (64 - k)) as u32
    }

    fn sauter(&mut self, k: u32) {
        self.tampon <<= k;
        self.n -= k;
    }

    fn lire(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        let v = self.voir(k);
        self.sauter(k);
        v
    }

    fn decoder(&mut self, h: &Huffman) -> Resultat<u8> {
        let t = h.rapide[self.voir(RAPIDE) as usize];
        if t != 0 {
            self.sauter(u32::from(t & 15));
            return Ok((t >> 4) as u8);
        }
        for l in RAPIDE + 1..=16 {
            let code = self.voir(l) as i32;
            if code <= h.maxcode[l as usize] {
                self.sauter(l);
                return h.valeurs.get((code + h.decalage[l as usize]) as usize).copied().ok_or(Erreur::Invalide("code de Huffman"));
            }
        }
        Err(Erreur::Invalide("code de Huffman"))
    }

    /// Une valeur de `s` bits, signée à la façon JPEG.
    fn valeur(&mut self, s: u8) -> Resultat<i32> {
        if s == 0 {
            return Ok(0);
        }
        if s > 16 {
            return Err(Erreur::Invalide("valeur trop longue"));
        }
        let v = self.lire(u32::from(s)) as i32;
        Ok(if v < 1 << (s - 1) { v - (1 << s) + 1 } else { v })
    }

    /// Après un intervalle : oublie les bits en réserve et passe la marque de reprise.
    fn reprise(&mut self) {
        self.tampon = 0;
        self.n = 0;
        while self.i + 1 < self.d.len() && !(self.d[self.i] == 0xFF && (0xD0..=0xD7).contains(&self.d[self.i + 1])) {
            if self.d[self.i] == 0xFF && self.d[self.i + 1] != 0 && self.d[self.i + 1] != 0xFF {
                return; // une autre marque : la reprise manque
            }
            self.i += 1;
        }
        self.i = (self.i + 2).min(self.d.len());
    }

    /// La place de la marque qui suit les données codées.
    fn fin(&self) -> usize {
        let mut i = self.i;
        while i + 1 < self.d.len() {
            if self.d[i] == 0xFF && self.d[i + 1] != 0 && self.d[i + 1] != 0xFF && !(0xD0..=0xD7).contains(&self.d[i + 1]) {
                return i;
            }
            i += 1;
        }
        self.d.len()
    }
}

struct Composante {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// Blocs par ligne et par colonne (comptés par MCU entières).
    bl: usize,
    bh: usize,
    coefs: Vec<i16>,
    dc: usize,
    ac: usize,
    pred: i32,
}

pub fn lire(d: &[u8]) -> Resultat<Image> {
    if !d.starts_with(&[0xFF, 0xD8]) {
        return Err(Erreur::Invalide("signature JPEG"));
    }
    let mut quant = [[0u16; 64]; 4];
    let mut tables: [Option<Huffman>; 8] = Default::default(); // DC 0-3, AC 4-7
    let mut comps: Vec<Composante> = Vec::new();
    let (mut largeur, mut hauteur, mut hmax, mut vmax) = (0usize, 0usize, 1usize, 1usize);
    let mut progressif = false;
    let mut reprise = 0usize;
    let mut adobe: Option<u8> = None;
    let mut balayages = 0;
    let mut i = 2;
    loop {
        // Marque suivante (octets FF de remplissage permis).
        while d.get(i) == Some(&0xFF) && d.get(i + 1) == Some(&0xFF) {
            i += 1;
        }
        if d.get(i) != Some(&0xFF) {
            if comps.is_empty() {
                return Err(Erreur::Invalide("marque JPEG attendue"));
            }
            break; // fin sans EOI : on garde ce qui est lu
        }
        let m = *d.get(i + 1).ok_or(Erreur::Tronque)?;
        if m == 0xD9 {
            break;
        }
        if (0xD0..=0xD7).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        let l = usize::from(u16_be(d, i + 2)?);
        let s = d.get(i + 4..i + 2 + l).ok_or(Erreur::Tronque)?;
        if l < 2 {
            return Err(Erreur::Invalide("longueur de segment"));
        }
        match m {
            0xDB => {
                let mut j = 0;
                while j < s.len() {
                    let (p, t) = (s[j] >> 4, usize::from(s[j] & 3));
                    j += 1;
                    for k in 0..64 {
                        quant[t][ZIGZAG[k]] = if p == 0 {
                            u16::from(*s.get(j + k).ok_or(Erreur::Tronque)?)
                        } else {
                            u16_be(s, j + 2 * k)?
                        };
                    }
                    j += if p == 0 { 64 } else { 128 };
                }
            }
            0xC4 => {
                let mut j = 0;
                while j < s.len() {
                    let (c, t) = (s[j] >> 4, usize::from(s[j] & 3));
                    let longueurs: [u8; 16] = s.get(j + 1..j + 17).ok_or(Erreur::Tronque)?.try_into().unwrap();
                    let n: usize = longueurs.iter().map(|&x| usize::from(x)).sum();
                    let valeurs = s.get(j + 17..j + 17 + n).ok_or(Erreur::Tronque)?;
                    tables[t + if c == 0 { 0 } else { 4 }] = Some(Huffman::new(&longueurs, valeurs)?);
                    j += 17 + n;
                }
            }
            0xDD => reprise = usize::from(u16_be(s, 0)?),
            0xEE if s.starts_with(b"Adobe") => adobe = s.get(11).copied(),
            0xC0 | 0xC1 | 0xC2 => {
                if !comps.is_empty() {
                    return Err(Erreur::Invalide("deux images"));
                }
                progressif = m == 0xC2;
                if s.first() != Some(&8) {
                    return Err(Erreur::NonGere("JPEG de plus de 8 bits"));
                }
                hauteur = usize::from(u16_be(s, 1)?);
                largeur = usize::from(u16_be(s, 3)?);
                Image::nouvelle(largeur, hauteur)?;
                let n = usize::from(*s.get(5).ok_or(Erreur::Tronque)?);
                if n != 1 && n != 3 {
                    return Err(Erreur::NonGere("JPEG en quatre couleurs (CMJN)"));
                }
                for k in 0..n {
                    let c = s.get(6 + 3 * k..9 + 3 * k).ok_or(Erreur::Tronque)?;
                    let (h, v) = (usize::from(c[1] >> 4), usize::from(c[1] & 15));
                    if !(1..=4).contains(&h) || !(1..=4).contains(&v) || c[2] > 3 {
                        return Err(Erreur::Invalide("composante"));
                    }
                    comps.push(Composante { id: c[0], h, v, tq: usize::from(c[2]), bl: 0, bh: 0, coefs: Vec::new(), dc: 0, ac: 0, pred: 0 });
                }
                hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
                vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
                for c in &comps {
                    if hmax % c.h != 0 || vmax % c.v != 0 {
                        return Err(Erreur::NonGere("sous-échantillonnage fractionnaire"));
                    }
                }
                let (mx, my) = (largeur.div_ceil(8 * hmax), hauteur.div_ceil(8 * vmax));
                for c in &mut comps {
                    c.bl = mx * c.h;
                    c.bh = my * c.v;
                    c.coefs = vec![0; c.bl * c.bh * 64];
                }
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err(Erreur::NonGere("JPEG sans perte ou arithmétique")),
            0xDA => {
                if comps.is_empty() {
                    return Err(Erreur::Invalide("balayage avant l'image"));
                }
                balayages += 1;
                if balayages > 100 {
                    return Err(Erreur::Invalide("trop de balayages"));
                }
                let n = usize::from(*s.first().ok_or(Erreur::Tronque)?);
                if n == 0 || n > comps.len() {
                    return Err(Erreur::Invalide("balayage"));
                }
                let mut membres = Vec::new();
                for k in 0..n {
                    let c = s.get(1 + 2 * k..3 + 2 * k).ok_or(Erreur::Tronque)?;
                    let x = comps.iter().position(|x| x.id == c[0]).ok_or(Erreur::Invalide("composante du balayage"))?;
                    comps[x].dc = usize::from(c[1] >> 4 & 3);
                    comps[x].ac = usize::from(c[1] & 3) + 4;
                    membres.push(x);
                }
                let p = s.get(1 + 2 * n..4 + 2 * n).ok_or(Erreur::Tronque)?;
                let (ss, se, ah, al) = (usize::from(p[0]), usize::from(p[1]), u32::from(p[2] >> 4), u32::from(p[2] & 15));
                if !progressif && (ss != 0 || se != 63 || ah != 0 || al != 0) {
                    return Err(Erreur::Invalide("balayage séquentiel"));
                }
                if ss > se || se > 63 || (ss == 0 && se != 0 && progressif) || al > 13 || (ss > 0 && n != 1) {
                    return Err(Erreur::Invalide("balayage progressif"));
                }
                // Tables manquantes : les tables standard (vidéo MJPEG).
                for &x in &membres {
                    for t in [comps[x].dc, comps[x].ac] {
                        if tables[t].is_none() {
                            let (l, v) = match t {
                                0 => DC_LUMA,
                                4 => AC_LUMA,
                                1 => DC_CHROMA,
                                5 => AC_CHROMA,
                                _ => return Err(Erreur::Invalide("table de Huffman absente")),
                            };
                            tables[t] = Some(Huffman::new(&l, v)?);
                        }
                    }
                }
                let mut b = Bits { d, i: i + 2 + l, tampon: 0, n: 0, apres: 0 };
                balayage(&mut b, &mut comps, &membres, &tables, (largeur, hauteur, hmax, vmax), (ss, se, ah, al), progressif, reprise)?;
                i = b.fin();
                continue;
            }
            _ => {}
        }
        i += 2 + l;
    }
    if comps.is_empty() {
        return Err(Erreur::Invalide("pas d'image"));
    }
    dessiner(&comps, &quant, largeur, hauteur, hmax, vmax, adobe)
}

#[allow(clippy::too_many_arguments)]
fn balayage(
    b: &mut Bits,
    comps: &mut [Composante],
    membres: &[usize],
    tables: &[Option<Huffman>; 8],
    (largeur, hauteur, hmax, vmax): (usize, usize, usize, usize),
    (ss, se, ah, al): (usize, usize, u32, u32),
    progressif: bool,
    reprise: usize,
) -> Resultat<()> {
    for c in comps.iter_mut() {
        c.pred = 0;
    }
    let mut fin_bande = 0u32;
    // Les blocs à lire, dans l'ordre : par MCU (plusieurs composantes) ou bloc par bloc (une seule).
    let (unites_x, unites_y) = if membres.len() == 1 {
        let c = &comps[membres[0]];
        ((largeur * c.h).div_ceil(hmax).div_ceil(8), (hauteur * c.v).div_ceil(vmax).div_ceil(8))
    } else {
        (largeur.div_ceil(8 * hmax), hauteur.div_ceil(8 * vmax))
    };
    let mut compte = 0usize;
    for uy in 0..unites_y {
        for ux in 0..unites_x {
            if reprise > 0 && compte > 0 && compte % reprise == 0 {
                b.reprise();
                for c in comps.iter_mut() {
                    c.pred = 0;
                }
                fin_bande = 0;
            }
            compte += 1;
            if b.apres > 4096 {
                return Err(Erreur::Tronque);
            }
            for &x in membres {
                let (h, v) = if membres.len() == 1 { (1, 1) } else { (comps[x].h, comps[x].v) };
                for by in 0..v {
                    for bx in 0..h {
                        let c = &mut comps[x];
                        let (px, py) = (ux * h + bx, uy * v + by);
                        let debut = (py * c.bl + px) * 64;
                        let Some(bloc) = c.coefs.get_mut(debut..debut + 64) else { continue };
                        let dc = tables[c.dc].as_ref().ok_or(Erreur::Invalide("table DC"))?;
                        let ac = tables[c.ac].as_ref().ok_or(Erreur::Invalide("table AC"))?;
                        if !progressif {
                            sequentiel(b, bloc, &mut c.pred, dc, ac)?;
                        } else if ss == 0 {
                            if ah == 0 {
                                let t = b.decoder(dc)?;
                                c.pred = c.pred.wrapping_add(b.valeur(t)?);
                                bloc[0] = (c.pred << al) as i16;
                            } else if b.lire(1) == 1 {
                                bloc[0] |= 1 << al;
                            }
                        } else if ah == 0 {
                            ac_premier(b, bloc, ac, ss, se, al, &mut fin_bande)?;
                        } else {
                            ac_affiner(b, bloc, ac, ss, se, al, &mut fin_bande)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn sequentiel(b: &mut Bits, bloc: &mut [i16], pred: &mut i32, dc: &Huffman, ac: &Huffman) -> Resultat<()> {
    let t = b.decoder(dc)?;
    *pred = pred.wrapping_add(b.valeur(t)?);
    bloc[0] = *pred as i16;
    let mut k = 1;
    while k < 64 {
        let rs = b.decoder(ac)?;
        let (r, s) = (usize::from(rs >> 4), rs & 15);
        if s == 0 {
            if r != 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += r;
        if k > 63 {
            return Err(Erreur::Invalide("coefficient hors du bloc"));
        }
        bloc[ZIGZAG[k]] = b.valeur(s)? as i16;
        k += 1;
    }
    Ok(())
}

fn ac_premier(b: &mut Bits, bloc: &mut [i16], ac: &Huffman, ss: usize, se: usize, al: u32, fin: &mut u32) -> Resultat<()> {
    if *fin > 0 {
        *fin -= 1;
        return Ok(());
    }
    let mut k = ss;
    while k <= se {
        let rs = b.decoder(ac)?;
        let (r, s) = (u32::from(rs >> 4), rs & 15);
        if s == 0 {
            if r < 15 {
                *fin = (1 << r) - 1 + b.lire(r);
                break;
            }
            k += 16;
            continue;
        }
        k += r as usize;
        if k > se {
            return Err(Erreur::Invalide("coefficient hors de la bande"));
        }
        bloc[ZIGZAG[k]] = (b.valeur(s)? << al) as i16;
        k += 1;
    }
    Ok(())
}

fn ac_affiner(b: &mut Bits, bloc: &mut [i16], ac: &Huffman, ss: usize, se: usize, al: u32, fin: &mut u32) -> Resultat<()> {
    let bit = 1i16 << al;
    let affiner = |b: &mut Bits, p: &mut i16| {
        if b.lire(1) == 1 && *p & bit == 0 {
            *p = if *p > 0 { p.wrapping_add(bit) } else { p.wrapping_sub(bit) };
        }
    };
    let mut k = ss;
    if *fin == 0 {
        while k <= se {
            let rs = b.decoder(ac)?;
            let (mut r, s) = (i32::from(rs >> 4), rs & 15);
            let mut valeur = 0i16;
            if s == 0 {
                if r < 15 {
                    *fin = (1 << r) + b.lire(r as u32);
                    break;
                }
            } else {
                if s != 1 {
                    return Err(Erreur::Invalide("affinage"));
                }
                valeur = if b.lire(1) == 1 { bit } else { -bit };
            }
            while k <= se {
                let p = &mut bloc[ZIGZAG[k]];
                k += 1;
                if *p != 0 {
                    affiner(b, p);
                } else {
                    if r == 0 {
                        *p = valeur;
                        break;
                    }
                    r -= 1;
                }
            }
        }
    }
    if *fin > 0 {
        while k <= se {
            let p = &mut bloc[ZIGZAG[k]];
            if *p != 0 {
                affiner(b, p);
            }
            k += 1;
        }
        *fin -= 1;
    }
    Ok(())
}

/// Coefficients → échantillons (transformée inverse) → pixels.
fn dessiner(comps: &[Composante], quant: &[[u16; 64]; 4], largeur: usize, hauteur: usize, hmax: usize, vmax: usize, adobe: Option<u8>) -> Resultat<Image> {
    let mut plans: Vec<Vec<u8>> = Vec::new();
    for c in comps {
        let q = &quant[c.tq];
        let pas = c.bl * 8;
        let mut plan = vec![0u8; pas * c.bh * 8];
        for by in 0..c.bh {
            for bx in 0..c.bl {
                let bloc = &c.coefs[(by * c.bl + bx) * 64..][..64];
                let mut f = [0i64; 64];
                for k in 0..64 {
                    f[k] = (i64::from(bloc[k]) * i64::from(q[k])).clamp(-65536, 65536);
                }
                idct(&f, &mut plan[by * 8 * pas + bx * 8..], pas);
            }
        }
        plans.push(plan);
    }
    let mut im = Image::nouvelle(largeur, hauteur)?;
    // Taille utile de chaque composante, et lecture avec agrandissement doux (facteur 2) ou simple.
    let ech = |k: usize, x: usize, y: usize| -> i32 {
        let c = &comps[k];
        let (fx, fy) = (hmax / c.h, vmax / c.v);
        let (lu, hu) = ((largeur * c.h).div_ceil(hmax), (hauteur * c.v).div_ceil(vmax));
        let pas = c.bl * 8;
        let p = &plans[k];
        let s = |x: usize, y: usize| i32::from(p[y * pas + x]);
        let voisin = |v: usize, f: usize, n: usize| -> (usize, usize) {
            let c = v / f;
            if f != 2 {
                (c.min(n - 1), c.min(n - 1))
            } else if v % 2 == 0 {
                (c.min(n - 1), c.saturating_sub(1))
            } else {
                (c.min(n - 1), (c + 1).min(n - 1))
            }
        };
        let (x0, x1) = voisin(x, fx, lu);
        let (y0, y1) = voisin(y, fy, hu);
        let ligne = |y: usize| 3 * s(x0, y) + s(x1, y);
        3 * ligne(y0) + ligne(y1) // ×16
    };
    let rvb = comps.len() == 3 && (adobe == Some(0) || (comps[0].id == b'R' && comps[1].id == b'G' && comps[2].id == b'B'));
    for y in 0..hauteur {
        for x in 0..largeur {
            let px = if comps.len() == 1 {
                let g = ((ech(0, x, y) + 8) >> 4) as u32;
                g << 16 | g << 8 | g
            } else if rvb {
                let c = |k| ((ech(k, x, y) + 8) >> 4) as u32;
                c(0) << 16 | c(1) << 8 | c(2)
            } else {
                // YCbCr → RVB, en 1/16 · 2^16.
                let (yy, cb, cr) = (i64::from(ech(0, x, y)) << 16, i64::from(ech(1, x, y) - 2048), i64::from(ech(2, x, y) - 2048));
                let arrondi = 1i64 << 19;
                let c = |v: i64| ((v + arrondi) >> 20).clamp(0, 255) as u32;
                c(yy + 91881 * cr) << 16 | c(yy - 22554 * cb - 46802 * cr) << 8 | c(yy + 116130 * cb)
            };
            im.pixels[y * largeur + x] = 0xFF00_0000 | px;
        }
    }
    Ok(im)
}

fn idct(f: &[i64; 64], sortie: &mut [u8], pas: usize) {
    let mut t = [0i64; 64];
    // Colonnes : t[y][u] = Σv COS[y][v] · f[v][u].
    for u in 0..8 {
        if (1..8).all(|v| f[v * 8 + u] == 0) {
            let c = COS[0][0] * f[u];
            for y in 0..8 {
                t[y * 8 + u] = c;
            }
            continue;
        }
        for y in 0..8 {
            t[y * 8 + u] = (0..8).map(|v| COS[y][v] * f[v * 8 + u]).sum();
        }
    }
    for y in 0..8 {
        for x in 0..8 {
            let s: i64 = (0..8).map(|u| COS[x][u] * t[y * 8 + u]).sum();
            sortie[y * pas + x] = (((s + (1 << 25)) >> 26) + 128).clamp(0, 255) as u8;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::essai;

    /// Écart moyen et plus grand écart (par canal) avec l'image que macOS tire du même fichier.
    pub fn ecarts(nom: &str, im: &Image) -> (f64, u32) {
        let a: Vec<u32> = essai::fichier(&alloc::format!("{nom}.argb")).chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(a.len(), im.pixels.len(), "{nom}");
        let (mut somme, mut max) = (0u64, 0u32);
        for (&x, &y) in im.pixels.iter().zip(&a) {
            for c in 0..3 {
                let e = ((x >> (8 * c)) & 0xFF).abs_diff((y >> (8 * c)) & 0xFF);
                somme += u64::from(e);
                max = max.max(e);
            }
        }
        (somme as f64 / (3 * a.len()) as f64, max)
    }

    #[test]
    fn comme_macos() {
        for (nom, l, h) in [("doux", 96, 71), ("doux-faible", 96, 71), ("motif", 129, 65), ("progressif", 150, 101)] {
            let im = lire(&essai::fichier(&alloc::format!("{nom}.jpg"))).unwrap_or_else(|e| panic!("{nom} : {e}"));
            assert_eq!((im.largeur, im.hauteur), (l, h));
            let (moyen, max) = ecarts(nom, &im);
            extern crate std;
            std::println!("{nom} : écart moyen {moyen:.2}, plus grand {max}");
            assert!(moyen < 3.0 && max < 64, "{nom} : écart moyen {moyen:.2}, plus grand {max}");
        }
    }

    #[test]
    fn fichiers_abimes() {
        for nom in ["doux.jpg", "motif.jpg", "progressif.jpg"] {
            essai::abimer(&essai::fichier(nom), 3000, |c| {
                let _ = lire(c);
            });
        }
    }
}
