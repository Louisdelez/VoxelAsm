//! Dessin en deux dimensions sur une image 0x00RRVVBB : rectangles, cadres, lignes et texte (police 5 × 7).

use crate::police;

pub struct Image<'a> {
    pub pixels: &'a mut [u32],
    pub largeur: usize,
    pub hauteur: usize,
}

impl Image<'_> {
    #[inline]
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

    pub fn cadre(&mut self, x: i32, y: i32, l: i32, h: i32, e: i32, c: u32) {
        self.rectangle(x, y, l, e, c);
        self.rectangle(x, y + h - e, l, e, c);
        self.rectangle(x, y, e, h, c);
        self.rectangle(x + l - e, y, e, h, c);
    }

    /// Assombrit tout (moitié de la luminosité), sous un menu.
    pub fn assombrir(&mut self) {
        for p in self.pixels.iter_mut() {
            *p = (*p >> 1) & 0x7F7F7F;
        }
    }

    pub fn ligne(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u32) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        for _ in 0..4096 {
            self.point(x, y, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Largeur d'un texte à la taille `t`.
    pub fn largeur_texte(texte: &str, t: i32) -> i32 {
        let n: i32 = texte.chars().map(|c| if police::ramener(c).1.is_some() { 2 } else { 1 }).sum();
        n * 6 * t - t
    }

    /// Texte (capitales) à la taille `t`, avec une ombre décalée de `t` pixels si `ombre`.
    pub fn texte(&mut self, x: i32, y: i32, texte: &str, t: i32, c: u32, ombre: Option<u32>) {
        if let Some(o) = ombre {
            self.texte(x + t, y + t, texte, t, o, None);
        }
        let mut cx = x;
        for c0 in texte.chars() {
            let (a, b) = police::ramener(c0);
            for lettre in core::iter::once(a).chain(b) {
                let g = police::glyphe(lettre);
                for (ly, bits) in g.iter().enumerate() {
                    for lx in 0..5 {
                        if bits & (1 << (4 - lx)) != 0 {
                            self.rectangle(cx + lx * t, y + ly as i32 * t, t, t, c);
                        }
                    }
                }
                cx += 6 * t;
            }
        }
    }
}
