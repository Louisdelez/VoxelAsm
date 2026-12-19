//! L'écran du programme : une image que le monde montre sur l'écran posé où le programme tourne, et les
//! entrées (clavier, souris) qu'il reçoit quand le joueur prend cet écran en main.
//!
//! ```ignore
//! let mut e = voxel::ecran::ouvrir(320, 200)?;
//! e.effacer(0x202830);
//! e.texte(8, 8, "Bonjour", 1, 0xFFFFFF);
//! e.montrer();
//! while let Some(x) = voxel::ecran::entree(u64::MAX) { /* … */ }
//! ```

use appels::{ECRAN, ENTREE, Entree, MONTRER};

use crate::appel::{appel0, appel2, resultat};
use crate::Resultat;

#[path = "../../../noyau/src/police.rs"]
mod police;

pub use appels::{ENTREE_SOURIS, ENTREE_TOUCHE};

/// Touches (usages USB) : `Entree::usage`.
pub mod touches {
    pub const ENTREE: u32 = 0x28;
    pub const ENTREE_PAVE: u32 = 0x58;
    pub const EFFACER: u32 = 0x2A;
    pub const TAB: u32 = 0x2B;
    pub const ECHAP: u32 = 0x29;
    pub const ESPACE: u32 = 0x2C;
    pub const F1: u32 = 0x3A;
    pub const F2: u32 = 0x3B;
    pub const F3: u32 = 0x3C;
    pub const INSERER: u32 = 0x49;
    pub const DEBUT: u32 = 0x4A;
    pub const PAGE_HAUT: u32 = 0x4B;
    pub const SUPPRIMER: u32 = 0x4C;
    pub const FIN: u32 = 0x4D;
    pub const PAGE_BAS: u32 = 0x4E;
    pub const DROITE: u32 = 0x4F;
    pub const GAUCHE: u32 = 0x50;
    pub const BAS: u32 = 0x51;
    pub const HAUT: u32 = 0x52;
}

/// L'image du programme (pixels `0x00RRVVBB`, ligne par ligne).
pub struct Ecran {
    pixels: &'static mut [u32],
    pub largeur: usize,
    pub hauteur: usize,
}

/// Demande une image de `largeur × hauteur` pixels (au plus 1280 × 800).
pub fn ouvrir(largeur: usize, hauteur: usize) -> Resultat<Ecran> {
    let a = resultat(appel2(ECRAN, largeur as u64, hauteur as u64))?;
    let pixels = unsafe { core::slice::from_raw_parts_mut(a as *mut u32, largeur * hauteur) };
    Ok(Ecran { pixels, largeur, hauteur })
}

/// La prochaine entrée, en attendant au plus `delai_ms` (`u64::MAX` : sans limite).
pub fn entree(delai_ms: u64) -> Option<Entree> {
    let mut x = Entree::default();
    (appel2(ENTREE, (&raw mut x) as u64, delai_ms) == 1).then_some(x)
}

impl Ecran {
    /// L'image est prête : le monde la prend.
    pub fn montrer(&self) {
        appel0(MONTRER);
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        self.pixels
    }

    pub fn effacer(&mut self, c: u32) {
        self.pixels.fill(c);
    }

    pub fn point(&mut self, x: i32, y: i32, c: u32) {
        if x >= 0 && y >= 0 && (x as usize) < self.largeur && (y as usize) < self.hauteur {
            self.pixels[y as usize * self.largeur + x as usize] = c;
        }
    }

    pub fn rectangle(&mut self, x: i32, y: i32, l: i32, h: i32, c: u32) {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + l).min(self.largeur as i32), (y + h).min(self.hauteur as i32));
        for yy in y0..y1 {
            let ligne = yy as usize * self.largeur;
            self.pixels[ligne + x0 as usize..ligne + x1.max(x0) as usize].fill(c);
        }
    }

    /// Un trait (Bresenham), de `epaisseur` pixels.
    pub fn trait_(&mut self, (mut x0, mut y0): (i32, i32), (x1, y1): (i32, i32), epaisseur: i32, c: u32) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let mut err = dx + dy;
        loop {
            self.rectangle(x0 - epaisseur / 2, y0 - epaisseur / 2, epaisseur, epaisseur, c);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    /// Cadre d'une machine : fond, bandeau de titre, ligne d'aide en bas.
    pub fn cadre(&mut self, titre: &str, aide: &str, fond: u32, bandeau: u32) {
        self.effacer(fond);
        let (l, h) = (self.largeur as i32, self.hauteur as i32);
        self.rectangle(0, 0, l, 13, bandeau);
        self.texte(4, 3, titre, 1, 0xF4F0E6);
        self.rectangle(0, h - 11, l, 11, bandeau);
        self.texte(4, h - 9, aide, 1, 0xD8D4CA);
    }

    /// Une image (`0xAARRVVBB`, alpha 0 : transparent) réduite ou agrandie pour tenir dans le rectangle
    /// (x, y, l, h), proportions gardées, centrée ; rend la place prise (x, y, l, h).
    pub fn image(&mut self, x: i32, y: i32, l: i32, h: i32, src: &[u32], sl: usize, sh: usize) -> (i32, i32, i32, i32) {
        if sl == 0 || sh == 0 || src.len() < sl * sh || l <= 0 || h <= 0 {
            return (x, y, 0, 0);
        }
        let k = (i64::from(l) * 4096 / sl as i64).min(i64::from(h) * 4096 / sh as i64);
        let (dl, dh) = (((sl as i64 * k) >> 12).max(1) as i32, ((sh as i64 * k) >> 12).max(1) as i32);
        let (x0, y0) = (x + (l - dl) / 2, y + (h - dh) / 2);
        for yy in 0..dh {
            let sy = yy as usize * sh / dh as usize;
            for xx in 0..dl {
                let sx = xx as usize * sl / dl as usize;
                let c = src[sy * sl + sx];
                let a = c >> 24;
                if a >= 128 {
                    self.point(x0 + xx, y0 + yy, c & 0xFF_FFFF);
                }
            }
        }
        (x0, y0, dl, dh)
    }

    /// Écrit un texte (police 5 × 7 du système, en capitales), `taille` fois plus grand ; rend sa largeur.
    pub fn texte(&mut self, x: i32, y: i32, texte: &str, taille: i32, c: u32) -> i32 {
        let mut cx = x;
        for ch in texte.chars() {
            let (a, b) = police::ramener(ch);
            for l in [Some(a), b].into_iter().flatten() {
                let g = police::glyphe(l);
                for (ligne, bits) in g.iter().enumerate() {
                    for col in 0..5 {
                        if bits & (1 << (4 - col)) != 0 {
                            self.rectangle(cx + col * taille, y + ligne as i32 * taille, taille, taille, c);
                        }
                    }
                }
                cx += 6 * taille;
            }
        }
        cx - x
    }
}
