//! Le joueur : déplacements (marche, nage, vol), collisions avec les blocs, visée (repris de la version 1). Les
//! créatures ont le même corps, à leur taille.

use crate::blocs::{self, EAU};
use crate::carte::Carte;
use crate::math::{cos, plancher64, sin};

pub const LARGEUR: f64 = 0.6;
pub const TAILLE: f64 = 1.8;
pub const YEUX: f64 = 1.62;
pub const PORTEE: f64 = 5.0;
const MARCHE: f64 = 4.5;
const NAGE: f64 = 3.0;
const VOL: f64 = 10.0;
const GRAVITE: f64 = 28.0;
const SAUT: f64 = 8.4;
const CHUTE_MAX: f64 = -50.0;
const GRAVITE_EAU: f64 = 6.0;
const CHUTE_EAU: f64 = -2.5;
const MONTEE_EAU: f64 = 3.5;
const BORD: f64 = 100_000.0;

/// Ce que demandent les commandes pendant une image.
#[derive(Clone, Copy, Debug, Default)]
pub struct Commandes {
    pub avant: bool,
    pub arriere: bool,
    pub gauche: bool,
    pub droite: bool,
    pub saut: bool,
    pub descendre: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Joueur {
    /// Position des pieds (milieu de la boîte, en bas).
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vy: f64,
    pub lacet: f32,
    pub tangage: f32,
    pub au_sol: bool,
    pub dans_eau: bool,
    pub vol: bool,
    /// Taille de la boîte (largeur, hauteur) et vitesse (1 : celle du joueur).
    pub largeur: f64,
    pub taille: f64,
    pub vitesse: f64,
    /// Plus haute position depuis que les pieds ont quitté le sol (ou l'eau).
    haut_de_chute: f64,
    /// Hauteur de la chute qui vient de finir (0 s'il ne s'en est pas fini une à cette image).
    pub chute: f64,
    /// Poussée reçue (un coup), en blocs par seconde ; elle s'amortit.
    pub pousse: (f64, f64),
}

/// Le bloc visé : sa place et la place libre devant la face touchée.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visee {
    pub bloc: (i32, i32, i32),
    pub devant: (i32, i32, i32),
}

fn solide(carte: &Carte, x: i32, y: i32, z: i32) -> bool {
    if y < 0 {
        return true;
    }
    if y >= crate::carte::HAUTEUR {
        return false;
    }
    if !carte.generee(x >> 4, z >> 4) {
        return true;
    }
    blocs::solide(carte.bloc(x, y, z))
}

impl Joueur {
    pub fn new(yeux: (f64, f64, f64)) -> Joueur {
        Joueur {
            x: yeux.0,
            y: yeux.1 - YEUX,
            z: yeux.2,
            vy: 0.0,
            lacet: 0.0,
            tangage: -0.35,
            au_sol: false,
            dans_eau: false,
            vol: false,
            largeur: LARGEUR,
            taille: TAILLE,
            vitesse: 1.0,
            haut_de_chute: yeux.1 - YEUX,
            chute: 0.0,
            pousse: (0.0, 0.0),
        }
    }

    /// Un corps de créature : pieds en (x, y, z).
    pub fn corps(x: f64, y: f64, z: f64, largeur: f64, taille: f64, vitesse: f64) -> Joueur {
        Joueur { largeur, taille, vitesse, tangage: 0.0, ..Joueur::new((x, y + YEUX, z)) }
    }

    /// Place les pieds en (x, y, z), sans élan ni chute en cours.
    pub fn teleporter(&mut self, x: f64, y: f64, z: f64) {
        (self.x, self.y, self.z) = (x, y, z);
        self.vy = 0.0;
        self.haut_de_chute = y;
        self.chute = 0.0;
    }

    /// La tête est-elle sous l'eau ?
    pub fn tete_dans_eau(&self, carte: &Carte) -> bool {
        let (x, y, z) = self.yeux();
        carte.bloc(plancher64(x) as i32, plancher64(y) as i32, plancher64(z) as i32) == EAU
    }

    pub fn yeux(&self) -> (f64, f64, f64) {
        (self.x, self.y + YEUX, self.z)
    }

    /// Tourne la tête (radians).
    pub fn tourner(&mut self, dlacet: f32, dtangage: f32) {
        self.lacet += dlacet;
        let tour = 2.0 * crate::math::PI;
        if self.lacet > tour {
            self.lacet -= tour;
        } else if self.lacet < 0.0 {
            self.lacet += tour;
        }
        self.tangage = (self.tangage + dtangage).clamp(-1.5, 1.5);
    }

    /// Direction du regard.
    pub fn regard(&self) -> (f64, f64, f64) {
        let (st, ct) = (sin(self.tangage) as f64, cos(self.tangage) as f64);
        (-(sin(self.lacet) as f64) * ct, st, -(cos(self.lacet) as f64) * ct)
    }

    /// La boîte du joueur touche-t-elle un bloc solide ?
    fn heurte(&self, carte: &Carte, x: f64, y: f64, z: f64) -> bool {
        let e = 1e-6;
        let (l, t) = (self.largeur, self.taille);
        let (x0, x1) = (plancher64(x - l / 2.0 + e), plancher64(x + l / 2.0 - e));
        let (y0, y1) = (plancher64(y + e), plancher64(y + t - e));
        let (z0, z1) = (plancher64(z - l / 2.0 + e), plancher64(z + l / 2.0 - e));
        for by in y0..=y1 {
            for bz in z0..=z1 {
                for bx in x0..=x1 {
                    if solide(carte, bx as i32, by as i32, bz as i32) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Avance d'une image de `dt` secondes.
    pub fn avancer(&mut self, carte: &Carte, c: &Commandes, dt: f64) {
        let dt = dt.min(0.1);
        let pieds_eau = carte.bloc(plancher64(self.x) as i32, plancher64(self.y + 0.4) as i32, plancher64(self.z) as i32);
        self.dans_eau = pieds_eau == EAU;
        let (mut ax, mut az) = (0.0f64, 0.0f64);
        let (sl, cl) = (sin(self.lacet) as f64, cos(self.lacet) as f64);
        if c.avant {
            ax -= sl;
            az -= cl;
        }
        if c.arriere {
            ax += sl;
            az += cl;
        }
        if c.droite {
            ax += cl;
            az -= sl;
        }
        if c.gauche {
            ax -= cl;
            az += sl;
        }
        if (c.avant || c.arriere) && (c.gauche || c.droite) {
            ax *= 0.707_106_8;
            az *= 0.707_106_8;
        }
        let vitesse = if self.vol {
            VOL
        } else if self.dans_eau {
            NAGE
        } else {
            MARCHE
        };
        let (vx, vz) = (ax * vitesse * self.vitesse + self.pousse.0, az * vitesse * self.vitesse + self.pousse.1);
        let amorti = (1.0 - 6.0 * dt).max(0.0);
        self.pousse = (self.pousse.0 * amorti, self.pousse.1 * amorti);
        if self.vol {
            self.vy = if c.saut {
                VOL
            } else if c.descendre {
                -VOL
            } else {
                0.0
            };
        } else if self.dans_eau {
            self.vy = (self.vy - GRAVITE_EAU * dt).max(CHUTE_EAU);
            if c.saut {
                // Contre un mur, un saut entier pour sortir de l'eau.
                let mur = self.heurte(carte, self.x + vx * 0.05, self.y + 0.1, self.z + vz * 0.05);
                self.vy = if mur { SAUT } else { MONTEE_EAU };
            }
        } else {
            if c.saut && self.au_sol {
                self.vy = SAUT;
            }
            self.vy = (self.vy - GRAVITE * dt).max(CHUTE_MAX);
        }
        // Déplacement par petits pas, x puis z puis y.
        let (dx, dy, dz) = (vx * dt, self.vy * dt, vz * dt);
        let plus = dx.abs().max(dy.abs()).max(dz.abs());
        let pas = ((plus / 0.4) as usize + 1).min(64);
        self.au_sol = false;
        for _ in 0..pas {
            let (px, py, pz) = (dx / pas as f64, dy / pas as f64, dz / pas as f64);
            if !self.heurte(carte, self.x + px, self.y, self.z) {
                self.x += px;
            } else {
                self.coller_x(px);
            }
            if !self.heurte(carte, self.x, self.y, self.z + pz) {
                self.z += pz;
            } else {
                self.coller_z(pz);
            }
            if !self.heurte(carte, self.x, self.y + py, self.z) {
                self.y += py;
            } else {
                if py < 0.0 {
                    self.au_sol = true;
                    self.y = plancher64(self.y + py) as f64 + 1.0;
                    if self.heurte(carte, self.x, self.y, self.z) {
                        self.y = plancher64(self.y) as f64;
                    }
                } else {
                    let haut = plancher64(self.y + self.taille + py) as f64 - self.taille - 1e-6;
                    if !self.heurte(carte, self.x, haut, self.z) {
                        self.y = haut;
                    }
                }
                self.vy = 0.0;
            }
        }
        // Chute : de la plus haute position en l'air jusqu'au sol (l'eau et le vol l'arrêtent).
        self.chute = 0.0;
        if self.vol || self.dans_eau {
            self.haut_de_chute = self.y;
        } else if self.au_sol {
            self.chute = (self.haut_de_chute - self.y).max(0.0);
            self.haut_de_chute = self.y;
        } else {
            self.haut_de_chute = self.haut_de_chute.max(self.y);
        }
        // Coincé dans un bloc (posé, colonne arrivée) : dégagé vers le haut.
        let mut n = 0;
        while self.heurte(carte, self.x, self.y, self.z) && n < 70 {
            self.y = plancher64(self.y) as f64 + 1.0;
            n += 1;
        }
        self.x = self.x.clamp(-BORD, BORD);
        self.z = self.z.clamp(-BORD, BORD);
    }

    fn coller_x(&mut self, px: f64) {
        if px > 0.0 {
            self.x = plancher64(self.x + self.largeur / 2.0 + px) as f64 - self.largeur / 2.0 - 1e-6;
        } else if px < 0.0 {
            self.x = plancher64(self.x - self.largeur / 2.0 + px) as f64 + 1.0 + self.largeur / 2.0 + 1e-6;
        }
    }

    fn coller_z(&mut self, pz: f64) {
        if pz > 0.0 {
            self.z = plancher64(self.z + self.largeur / 2.0 + pz) as f64 - self.largeur / 2.0 - 1e-6;
        } else if pz < 0.0 {
            self.z = plancher64(self.z - self.largeur / 2.0 + pz) as f64 + 1.0 + self.largeur / 2.0 + 1e-6;
        }
    }

    /// Le bloc touché par le regard (DDA, portée 5) : ni air ni eau.
    pub fn viser(&self, carte: &Carte) -> Option<Visee> {
        let (ox, oy, oz) = self.yeux();
        let (dx, dy, dz) = self.regard();
        let mut b = [plancher64(ox), plancher64(oy), plancher64(oz)];
        let o = [ox, oy, oz];
        let d = [dx, dy, dz];
        let mut pas = [0i64; 3];
        let mut t_max = [f64::INFINITY; 3];
        let mut t_delta = [f64::INFINITY; 3];
        for i in 0..3 {
            if d[i] > 0.0 {
                pas[i] = 1;
                t_max[i] = (b[i] as f64 + 1.0 - o[i]) / d[i];
                t_delta[i] = 1.0 / d[i];
            } else if d[i] < 0.0 {
                pas[i] = -1;
                t_max[i] = (o[i] - b[i] as f64) / -d[i];
                t_delta[i] = -1.0 / d[i];
            }
        }
        let mut avant;
        loop {
            let i = if t_max[0] < t_max[1] {
                if t_max[0] < t_max[2] { 0 } else { 2 }
            } else if t_max[1] < t_max[2] {
                1
            } else {
                2
            };
            if t_max[i] > PORTEE {
                return None;
            }
            avant = b;
            b[i] += pas[i];
            t_max[i] += t_delta[i];
            let bloc = carte.bloc(b[0] as i32, b[1] as i32, b[2] as i32);
            if bloc != blocs::AIR && bloc != EAU && (0..crate::carte::HAUTEUR as i64).contains(&b[1]) {
                return Some(Visee {
                    bloc: (b[0] as i32, b[1] as i32, b[2] as i32),
                    devant: (avant[0] as i32, avant[1] as i32, avant[2] as i32),
                });
            }
        }
    }

    /// Le bloc (x, y, z) est-il dans la boîte du joueur ?
    pub fn occupe(&self, x: i32, y: i32, z: i32) -> bool {
        let (x, y, z) = (x as f64, y as f64, z as f64);
        x + 1.0 > self.x - self.largeur / 2.0
            && x < self.x + self.largeur / 2.0
            && y + 1.0 > self.y
            && y < self.y + self.taille
            && z + 1.0 > self.z - self.largeur / 2.0
            && z < self.z + self.largeur / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tombe_et_se_pose() {
        let carte = Carte::new(777);
        for cz in -2..=2 {
            for cx in -2..=2 {
                unsafe { carte.generer(cx, cz) };
            }
        }
        let yeux = crate::generation::apparition(777);
        let mut j = Joueur::new((yeux.0, yeux.1 + 5.0, yeux.2));
        let c = Commandes::default();
        let mut chute: f64 = 0.0;
        for _ in 0..200 {
            j.avancer(&carte, &c, 1.0 / 60.0);
            chute = chute.max(j.chute);
        }
        assert!(j.au_sol || j.dans_eau, "{j:?}");
        // La chute de 5 blocs est vue une fois, au sol (sauf dans l'eau).
        assert!(j.dans_eau || (4.0..6.0).contains(&chute), "chute {chute}");
        assert!((j.y + YEUX - yeux.1).abs() < 1.01, "{j:?} {yeux:?}");
        // Marche : ne traverse pas les blocs.
        let avant = Commandes { avant: true, ..Default::default() };
        for _ in 0..600 {
            j.avancer(&carte, &avant, 1.0 / 60.0);
            assert!(!j.heurte(&carte, j.x, j.y, j.z));
        }
        // Le regard vers le bas touche le sol.
        j.tangage = -1.5;
        assert!(j.viser(&carte).is_some());
    }
}
