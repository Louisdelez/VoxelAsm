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
