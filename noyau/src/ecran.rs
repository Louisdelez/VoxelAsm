//! L'écran laissé par le firmware : pixels, rectangles, dégradés et texte (police 5 × 7 agrandie).

use core::fmt;

use demarrage::{Ecran, FormatPixel};

use crate::police;
use crate::verrou::{UneFois, Verrou};
use crate::memoire;

/// Couleur en rouge, vert, bleu.
#[derive(Clone, Copy)]
pub struct Rvb(pub u8, pub u8, pub u8);

impl Rvb {
    /// Mélange linéaire : `t` de 0 (self) à 255 (autre).
    pub fn vers(self, autre: Rvb, t: u32) -> Rvb {
        let m = |a: u8, b: u8| ((u32::from(a) * (255 - t) + u32::from(b) * t) / 255) as u8;
        Rvb(m(self.0, autre.0), m(self.1, autre.1), m(self.2, autre.2))
    }
}

#[derive(Clone, Copy)]
pub struct Surface {
    base: *mut u32,
    pub largeur: u32,
    pub hauteur: u32,
    pas: u32,
    format: FormatPixel,
    masques: [u32; 4],
}

unsafe impl Send for Surface {}
unsafe impl Sync for Surface {}

impl Surface {
    /// L'écran laissé par le firmware, projeté avec écritures combinées.
    pub fn depuis(e: &Ecran) -> Surface {
        Surface {
            base: memoire::projeter_es(e.base, e.taille, memoire::Cache::Combine) as *mut u32,
            largeur: e.largeur,
            hauteur: e.hauteur,
            pas: e.pas,
            format: e.format,
            masques: e.masques,
        }
    }

    /// Adresse de l'image (écritures combinées), pas en pixels et format, pour qui dessine lui-même.
    pub fn brut(&self) -> (*mut u32, u32, FormatPixel) {
        (self.base, self.pas, self.format)
    }

    pub fn valeur(&self, c: Rvb) -> u32 {
        let (r, v, b) = (u32::from(c.0), u32::from(c.1), u32::from(c.2));
        match self.format {
            FormatPixel::Bvr => (r << 16) | (v << 8) | b,
            FormatPixel::Rvb => (b << 16) | (v << 8) | r,
            FormatPixel::Masques => {
                let place = |valeur: u32, masque: u32| {
                    if masque == 0 {
                        return 0;
                    }
                    let bits = masque.count_ones();
                    let v = if bits >= 8 { valeur << (bits - 8) } else { valeur >> (8 - bits) };
                    (v << masque.trailing_zeros()) & masque
                };
                place(r, self.masques[0]) | place(v, self.masques[1]) | place(b, self.masques[2])
            }
        }
    }

    pub fn rectangle(&self, x: u32, y: u32, l: u32, h: u32, c: Rvb) {
        let v = self.valeur(c);
        let x1 = (x + l).min(self.largeur);
        let y1 = (y + h).min(self.hauteur);
        for yy in y.min(y1)..y1 {
            let ligne = unsafe { self.base.add((yy * self.pas) as usize) };
            for xx in x.min(x1)..x1 {
                unsafe { ligne.add(xx as usize).write_volatile(v) };
            }
        }
    }

    /// Dégradé vertical sur tout l'écran.
    pub fn degrade(&self, haut: Rvb, bas: Rvb) {
        self.degrade_lignes(0, self.hauteur, haut, bas);
    }

    /// Le même dégradé, seulement sur les lignes `[y, y + h)` (pour redessiner une partie du fond).
    pub fn degrade_lignes(&self, y: u32, h: u32, haut: Rvb, bas: Rvb) {
        for yy in y..(y + h).min(self.hauteur) {
            let t = yy * 255 / self.hauteur.max(1);
            self.rectangle(0, yy, self.largeur, 1, haut.vers(bas, t));
        }
    }

    fn glyphe(&self, x: u32, y: u32, c: char, echelle: u32, couleur: Rvb) {
        for (ligne, bits) in police::glyphe(c).iter().enumerate() {
            for colonne in 0..5 {
                if bits & (1 << (4 - colonne)) != 0 {
                    self.rectangle(x + colonne * echelle, y + ligne as u32 * echelle, echelle, echelle, couleur);
                }
            }
        }
    }
}

/// Texte qui s'écrit de haut en bas sur une surface, avec une ombre portée.
pub struct Console {
    pub surface: Surface,
    marge: u32,
    x: u32,
    pub y: u32,
    pub echelle: u32,
    pub couleur: Rvb,
    pub ombre: Option<Rvb>,
}

impl Console {
    pub fn new(surface: Surface, marge: u32, y: u32, echelle: u32) -> Console {
        Console { surface, marge, x: marge, y, echelle, couleur: Rvb(255, 255, 255), ombre: None }
    }

    pub fn hauteur_ligne(&self) -> u32 {
        10 * self.echelle
    }

    pub fn a_la_ligne(&mut self) {
        self.x = self.marge;
        self.y += self.hauteur_ligne();
    }

    fn caractere(&mut self, c: char) {
        if self.x + 6 * self.echelle > self.surface.largeur - self.marge.min(self.surface.largeur) {
            self.a_la_ligne();
        }
        if c != ' ' {
            if let Some(o) = self.ombre {
                let d = (self.echelle / 2).max(1);
                self.surface.glyphe(self.x + d, self.y + d, c, self.echelle, o);
            }
            self.surface.glyphe(self.x, self.y, c, self.echelle, self.couleur);
        }
        self.x += 6 * self.echelle;
    }
}

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            if c == '\n' {
                self.a_la_ligne();
                continue;
            }
            let (a, b) = police::ramener(c);
            self.caractere(a);
            if let Some(b) = b {
                self.caractere(b);
            }
        }
        Ok(())
    }
}

/// La console de l'écran principal, une fois l'écran prêt.
pub static CONSOLE: Verrou<Option<Console>> = Verrou::new(None);

static PRINCIPAL: UneFois<Surface> = UneFois::new();

/// Projette l'écran du firmware ; à faire une fois.
pub fn init(e: &Ecran) -> &'static Surface {
    PRINCIPAL.poser(Surface::depuis(e))
}

pub fn principal() -> Option<&'static Surface> {
    PRINCIPAL.lire()
}
