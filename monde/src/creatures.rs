//! Les créatures (originales) : le **trotteur**, bête paisible à quatre pattes qui broute dans l'herbe et fuit
//! quand on le frappe ; le **rôdeur**, silhouette d'ombre aux yeux qui luisent, qui sort la nuit et dans le noir
//! des grottes, poursuit le joueur et se dissipe au soleil.
//!
//! Elles naissent autour du joueur, loin de lui, et disparaissent quand il s'éloigne. Leur corps est celui du
//! joueur (mêmes collisions, même nage), à leur taille ; on les dessine en boîtes.

use alloc::vec::Vec;

use crate::blocs::{self, EAU, HERBE};
use crate::carte::{Carte, HAUTEUR};
use crate::joueur::{Commandes, Joueur};
use crate::math::{PI, V3, atan2, cos, plancher64, racine64, sin, v3};
use crate::objets::{self, Objet};
use crate::rendu::Boite;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Espece {
    Trotteur,
    Rodeur,
}

impl Espece {
    pub fn nom(self) -> &'static str {
        match self {
            Espece::Trotteur => "trotteur",
            Espece::Rodeur => "rodeur",
        }
    }

    fn vie(self) -> f32 {
        match self {
            Espece::Trotteur => 8.0,
            Espece::Rodeur => 16.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Creature {
    pub espece: Espece,
    pub corps: Joueur,
    pub vie: f32,
    /// Ce qu'elle fait jusqu'à la fin du minuteur : marcher (vers `lacet`) ou rester.
    marche: bool,
    minuteur: f32,
    /// Fuite (trotteur frappé), en secondes.
    fuite: f32,
    /// Attente avant le prochain coup (rôdeur).
    recharge: f32,
    /// Rougeur après un coup.
    pub touche: f32,
    /// Phase de la marche (pour les pattes).
    pas: f32,
    saut: bool,
}

/// Ce qui s'est passé pendant une image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fait {
    /// Le joueur est frappé : dégâts, poussée (x, z).
    Coup(f32, f64, f64),
    Apparue(Espece),
    Dissipee(Espece),
}

/// Toutes les créatures autour du joueur.
pub struct Faune {
    pub liste: Vec<Creature>,
    hasard: u64,
    minuteur: f32,
}

const TROTTEURS: usize = 6;
const RODEURS: usize = 5;
const LOIN: f64 = 80.0;
/// Un coup de rôdeur (sur 20 points de vie).
pub const COUP_RODEUR: f32 = 2.0;

/// Le bloc (x, y, z) voit-il le ciel (rien d'opaque au-dessus) ?
pub fn ciel_ouvert(carte: &Carte, x: i32, y: i32, z: i32) -> bool {
    (y.max(0)..HAUTEUR).all(|yy| !blocs::opaque(carte.bloc(x, yy, z)))
}

/// Une torche à moins de `r` blocs ?
pub fn torche_proche(carte: &Carte, x: i32, y: i32, z: i32, r: i32) -> bool {
    (-r..=r).any(|dy| (-r..=r).any(|dz| (-r..=r).any(|dx| carte.bloc(x + dx, y + dy, z + dz) == blocs::TORCHE)))
}

/// Peut-on se tenir en (x, y, z) (pieds) : sol solide dessous, deux blocs libres, pas d'eau ?
fn place_libre(carte: &Carte, x: i32, y: i32, z: i32) -> bool {
    let libre = |b: u8| !blocs::solide(b) && b != EAU;
    y >= 1 && y + 2 < HAUTEUR && blocs::solide(carte.bloc(x, y - 1, z)) && libre(carte.bloc(x, y, z)) && libre(carte.bloc(x, y + 1, z))
}

/// Les pieds sur le sol en surface de la colonne (x, z).
fn surface(carte: &Carte, x: i32, z: i32) -> Option<i32> {
    let y = (0..HAUTEUR).rev().find(|&y| blocs::solide(carte.bloc(x, y, z)) || carte.bloc(x, y, z) == EAU)? + 1;
    place_libre(carte, x, y, z).then_some(y)
}

impl Creature {
    pub fn new(espece: Espece, x: f64, y: f64, z: f64) -> Creature {
        let corps = match espece {
            Espece::Trotteur => Joueur::corps(x, y, z, 0.8, 1.1, 0.5),
            Espece::Rodeur => Joueur::corps(x, y, z, 0.6, 1.9, 0.72),
        };
        Creature {
            espece,
            corps,
            vie: espece.vie(),
            marche: false,
            minuteur: 0.0,
            fuite: 0.0,
            recharge: 0.0,
            touche: 0.0,
            pas: 0.0,
            saut: false,
        }
    }

    /// Distance horizontale au carré et écart (dx, dz) vers le point.
    fn vers(&self, x: f64, z: f64) -> (f64, f64, f64) {
        let (dx, dz) = (x - self.corps.x, z - self.corps.z);
        (dx * dx + dz * dz, dx, dz)
    }

    fn tourner_vers(&mut self, dx: f64, dz: f64) {
        self.corps.lacet = atan2(-dx as f32, -dz as f32);
    }

    /// Boîte de collision (min, max).
    pub fn boite(&self) -> ([f64; 3], [f64; 3]) {
        let (c, l) = (&self.corps, self.corps.largeur / 2.0);
        ([c.x - l, c.y, c.z - l], [c.x + l, c.y + c.taille, c.z + l])
    }
}

impl Default for Faune {
    fn default() -> Faune {
        Faune::new(0x2545_F491_4F6C_DD1D)
    }
}

impl Faune {
    pub fn new(graine: u64) -> Faune {
        Faune { liste: Vec::new(), hasard: graine | 1, minuteur: 0.0 }
    }

    fn hasard(&mut self) -> u64 {
        let mut x = self.hasard;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.hasard = x;
        x
    }

    /// Un nombre entre 0 et 1.
    fn un(&mut self) -> f32 {
        (self.hasard() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn compter(&self, e: Espece) -> usize {
        self.liste.iter().filter(|c| c.espece == e).count()
    }

    /// Fait vivre les créatures pendant `dt` secondes. `nuit` : le ciel est sombre ; `hostiles` : les rôdeurs
    /// peuvent naître et frapper (survie).
    pub fn avancer(&mut self, carte: &Carte, joueur: &Joueur, dt: f32, nuit: bool, hostiles: bool) -> Vec<Fait> {
        let mut faits = Vec::new();
        let (jx, jy, jz) = (joueur.x, joueur.y, joueur.z);
        // Naissances et départs, une fois par seconde.
        self.minuteur -= dt;
        if self.minuteur <= 0.0 {
            self.minuteur = 1.0;
            self.naissances(carte, joueur, nuit, hostiles, &mut faits);
            let mut i = 0;
            while i < self.liste.len() {
                let tirage = self.un();
                let c = &self.liste[i];
                let (d2, _, _) = c.vers(jx, jz);
                let (bx, by, bz) = (plancher64(c.corps.x) as i32, plancher64(c.corps.y) as i32, plancher64(c.corps.z) as i32);
                let la = carte.generee(bx >> 4, bz >> 4);
                let au_soleil = c.espece == Espece::Rodeur && !nuit && ciel_ouvert(carte, bx, by + 2, bz);
                let dissipe = (au_soleil && tirage < 0.3) || (c.espece == Espece::Rodeur && !hostiles);
                if d2 > LOIN * LOIN || !la || dissipe {
                    let e = self.liste.swap_remove(i).espece;
                    if dissipe {
                        faits.push(Fait::Dissipee(e));
                    }
                } else {
                    i += 1;
                }
            }
        }
        // Chacune bouge.
        for i in 0..self.liste.len() {
            let mut au_hasard = [0f32; 2];
            au_hasard[0] = self.un();
            au_hasard[1] = self.un();
            let c = &mut self.liste[i];
            c.touche = (c.touche - dt).max(0.0);
            c.recharge = (c.recharge - dt).max(0.0);
            c.fuite = (c.fuite - dt).max(0.0);
            c.minuteur -= dt;
            let (d2, dx, dz) = c.vers(jx, jz);
            let mut cmd = Commandes::default();
            let chasse = c.espece == Espece::Rodeur && hostiles && d2 < 24.0 * 24.0 && (jy - c.corps.y).abs() < 8.0;
            if chasse {
                c.tourner_vers(dx, dz);
                cmd.avant = d2 > 1.0;
                if d2 < 1.6 * 1.6 && (jy - c.corps.y).abs() < 1.6 && c.recharge <= 0.0 {
                    c.recharge = 1.0;
                    let d = racine64(d2).max(0.1);
                    faits.push(Fait::Coup(COUP_RODEUR, dx / d * 6.0, dz / d * 6.0));
                }
            } else if c.fuite > 0.0 {
                c.tourner_vers(-dx, -dz);
                cmd.avant = true;
            } else {
                if c.minuteur <= 0.0 {
                    c.marche = au_hasard[0] < 0.6;
                    c.minuteur = 2.0 + 3.0 * au_hasard[1];
                    if c.marche {
                        c.corps.lacet = au_hasard[1] * 2.0 * PI;
                    }
                }
                cmd.avant = c.marche;
            }
            cmd.saut = c.saut || c.corps.dans_eau;
            let vitesse = c.corps.vitesse;
            if c.fuite > 0.0 || chasse {
                c.corps.vitesse = vitesse * 1.6;
            }
            let (x0, z0) = (c.corps.x, c.corps.z);
            c.corps.avancer(carte, &cmd, f64::from(dt));
            c.corps.vitesse = vitesse;
            let (fx, fz) = (c.corps.x - x0, c.corps.z - z0);
            let fait = racine64(fx * fx + fz * fz);
            c.pas += fait as f32 * 5.0;
            // Bloquée en marchant : elle saute à la prochaine image.
            c.saut = cmd.avant && c.corps.au_sol && fait < 0.2 * f64::from(dt) * 4.5 * c.corps.vitesse;
        }
        faits
    }

    fn naissances(&mut self, carte: &Carte, joueur: &Joueur, nuit: bool, hostiles: bool, faits: &mut Vec<Fait>) {
        let (jx, jz) = (joueur.x, joueur.z);
        // Trotteurs : sur l'herbe, au ciel ouvert.
        if self.compter(Espece::Trotteur) < TROTTEURS {
            let (a, r) = (self.un() * 2.0 * PI, 20.0 + 20.0 * self.un());
            let (x, z) = (plancher64(jx + f64::from(r * cos(a))) as i32, plancher64(jz + f64::from(r * sin(a))) as i32);
            if carte.generee(x >> 4, z >> 4)
                && let Some(y) = surface(carte, x, z)
                && carte.bloc(x, y - 1, z) == HERBE
            {
                self.liste.push(Creature::new(Espece::Trotteur, f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5));
                faits.push(Fait::Apparue(Espece::Trotteur));
            }
        }
        if !hostiles || self.compter(Espece::Rodeur) >= RODEURS {
            return;
        }
        // Rôdeurs : la nuit en surface ; à toute heure dans le noir, sous terre, loin des torches.
        let (a, r) = (self.un() * 2.0 * PI, 16.0 + 24.0 * self.un());
        let (x, z) = (plancher64(jx + f64::from(r * cos(a))) as i32, plancher64(jz + f64::from(r * sin(a))) as i32);
        if !carte.generee(x >> 4, z >> 4) {
            return;
        }
        let place = if nuit && self.un() < 0.5 {
            surface(carte, x, z)
        } else {
            let y = 2 + (self.un() * 40.0) as i32;
            (place_libre(carte, x, y, z) && !ciel_ouvert(carte, x, y + 2, z)).then_some(y)
        };
        if let Some(y) = place
            && !torche_proche(carte, x, y, z, 6)
        {
            self.liste.push(Creature::new(Espece::Rodeur, f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5));
            faits.push(Fait::Apparue(Espece::Rodeur));
        }
    }

    /// La créature visée par un regard (origine, direction de longueur 1), à moins de `portee` : (indice,
    /// distance).
    pub fn viser(&self, o: (f64, f64, f64), d: (f64, f64, f64), portee: f64) -> Option<(usize, f64)> {
        let (o, d) = ([o.0, o.1, o.2], [d.0, d.1, d.2]);
        let mut meilleure: Option<(usize, f64)> = None;
        for (i, c) in self.liste.iter().enumerate() {
            let (min, max) = c.boite();
            let (mut t0, mut t1) = (0.0f64, portee);
            let mut touche = true;
            for k in 0..3 {
                if d[k].abs() < 1e-9 {
                    if o[k] < min[k] || o[k] > max[k] {
                        touche = false;
                    }
                    continue;
                }
                let (a, b) = ((min[k] - o[k]) / d[k], (max[k] - o[k]) / d[k]);
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
            if touche && t0 <= t1 && meilleure.is_none_or(|(_, t)| t0 < t) {
                meilleure = Some((i, t0));
            }
        }
        meilleure
    }

    /// Frappe la créature `i` (poussée dans la direction (dx, dz)) ; rend son butin si elle tombe.
    pub fn frapper(&mut self, i: usize, degats: f32, dx: f64, dz: f64, hasard: u32) -> Option<Vec<(Objet, u8)>> {
        let c = self.liste.get_mut(i)?;
        c.vie -= degats;
        c.touche = 0.3;
        c.corps.pousse = (dx * 7.0, dz * 7.0);
        c.corps.vy = 5.0;
        if c.espece == Espece::Trotteur {
            c.fuite = 5.0;
        }
        if c.vie > 0.0 {
            return None;
        }
        let e = self.liste.swap_remove(i).espece;
        Some(match e {
            Espece::Trotteur => alloc::vec![(objets::VIANDE_CRUE, 1 + (hasard % 2) as u8)],
            Espece::Rodeur if hasard % 2 == 0 => alloc::vec![(objets::ECLAT_SOMBRE, 1)],
            Espece::Rodeur => Vec::new(),
        })
    }

    /// Les boîtes qui dessinent les créatures vues de `cam` (position des yeux).
    pub fn boites(&self, carte: &Carte, cam: (f64, f64, f64), sortie: &mut Vec<Boite>) {
        use crate::blocs::{T_OMBRE, T_OMBRE_TETE, T_PELAGE, T_TROTTEUR_TETE};
        for c in &self.liste {
            let b = &c.corps;
            let (dx, dz) = (b.x - cam.0, b.z - cam.2);
            if dx * dx + dz * dz > 64.0 * 64.0 {
                continue;
            }
            let o = v3(dx as f32, (b.y - cam.1) as f32, dz as f32);
            // Repère : z vers l'avant, x à droite.
            let (s, co) = (sin(b.lacet), cos(b.lacet));
            let (ax, az) = (v3(co, 0.0, -s), v3(-s, 0.0, -co));
            let (bx, by, bz) = (plancher64(b.x) as i32, plancher64(b.y + 1.0) as i32, plancher64(b.z) as i32);
            let ciel = if ciel_ouvert(carte, bx, by, bz) { 255 } else { 70 };
            let torche = if torche_proche(carte, bx, by, bz, 3) { 200 } else { 0 };
            let rouge = c.touche > 0.0;
            let jambe = sin(c.pas) * 0.12;
            let mut partie = |min: V3, max: V3, tex: [u8; 6]| {
                sortie.push(Boite { o, ax, az, min, max, tex, ciel, torche, rouge });
            };
            match c.espece {
                Espece::Trotteur => {
                    let p = [T_PELAGE; 6];
                    partie(v3(-0.32, 0.42, -0.5), v3(0.32, 0.9, 0.4), p);
                    let mut tete = p;
                    tete[4] = T_TROTTEUR_TETE;
                    partie(v3(-0.2, 0.68, 0.34), v3(0.2, 1.08, 0.74), tete);
                    for (k, (x, z)) in [(-0.2, 0.25), (0.2, 0.25), (-0.2, -0.38), (0.2, -0.38)].into_iter().enumerate() {
                        let d = if k == 0 || k == 3 { jambe } else { -jambe };
                        partie(v3(x - 0.08, 0.0, z - 0.08 + d), v3(x + 0.08, 0.44, z + 0.08 + d), p);
                    }
                }
                Espece::Rodeur => {
                    let p = [T_OMBRE; 6];
                    partie(v3(-0.21, 0.0, -0.09 + jambe), v3(-0.03, 0.82, 0.09 + jambe), p);
                    partie(v3(0.03, 0.0, -0.09 - jambe), v3(0.21, 0.82, 0.09 - jambe), p);
                    partie(v3(-0.26, 0.82, -0.13), v3(0.26, 1.46, 0.13), p);
                    partie(v3(-0.38, 0.62, -0.07 - jambe), v3(-0.27, 1.44, 0.07 - jambe), p);
                    partie(v3(0.27, 0.62, -0.07 + jambe), v3(0.38, 1.44, 0.07 + jambe), p);
                    let mut tete = p;
                    tete[4] = T_OMBRE_TETE;
                    partie(v3(-0.22, 1.46, -0.2), v3(0.22, 1.9, 0.24), tete);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carte() -> Carte {
        let carte = Carte::new(777);
        for cz in -4..=4 {
            for cx in -4..=4 {
                unsafe { carte.generer(cx, cz) };
            }
        }
        carte
    }

    #[test]
    fn vivent_et_meurent() {
        let carte = carte();
        let yeux = crate::generation::apparition(777);
        let joueur = Joueur::new(yeux);
        let mut f = Faune::new(12345);
        // Le jour, en survie : des trotteurs naissent sur l'herbe ; ils marchent sans traverser les blocs.
        let mut nes = 0;
        for _ in 0..(120 * 30) {
            for fait in f.avancer(&carte, &joueur, 1.0 / 30.0, false, true) {
                if fait == Fait::Apparue(Espece::Trotteur) {
                    nes += 1;
                }
            }
            for c in &f.liste {
                let (min, max) = c.boite();
                for y in [min[1] + 0.05, max[1] - 0.05] {
                    let b = carte.bloc(plancher64(c.corps.x) as i32, plancher64(y) as i32, plancher64(c.corps.z) as i32);
                    assert!(!blocs::solide(b), "{:?} dans un bloc", c.espece);
                }
            }
        }
        assert!(nes > 0 && f.compter(Espece::Trotteur) <= TROTTEURS);
        assert!(f.liste.iter().all(|c| c.espece == Espece::Trotteur || !ciel_ouvert(&carte, c.corps.x as i32, c.corps.y as i32 + 2, c.corps.z as i32)));
        // Un rôdeur près du joueur le poursuit et frappe ; en paisible, il se dissipe.
        let mut f = Faune::new(9);
        let (x, y, z) = (joueur.x + 3.0, joueur.y, joueur.z);
        f.liste.push(Creature::new(Espece::Rodeur, x, y + 1.0, z));
        let mut coups = 0;
        for _ in 0..(10 * 30) {
            for fait in f.avancer(&carte, &joueur, 1.0 / 30.0, true, true) {
                if let Fait::Coup(d, _, _) = fait {
                    assert_eq!(d, COUP_RODEUR);
                    coups += 1;
                }
            }
        }
        assert!(coups >= 2, "{coups} coups");
        let faits = f.avancer(&carte, &joueur, 1.5, true, false);
        assert!(faits.contains(&Fait::Dissipee(Espece::Rodeur)));
        assert_eq!(f.compter(Espece::Rodeur), 0);
        // Viser et frapper un trotteur jusqu'à ce qu'il tombe : de la viande.
        let mut f = Faune::new(3);
        f.liste.push(Creature::new(Espece::Trotteur, joueur.x, joueur.y, joueur.z - 2.0));
        let o = joueur.yeux();
        let (i, d) = f.viser((o.0, o.1 - 1.0, o.2), (0.0, 0.0, -1.0), 4.0).unwrap();
        assert!(d > 1.0 && d < 2.0, "{d}");
        assert!(f.viser(o, (0.0, 0.0, 1.0), 4.0).is_none());
        assert!(f.frapper(i, 5.0, 0.0, -1.0, 0).is_none());
        let butin = f.frapper(0, 5.0, 0.0, -1.0, 0).unwrap();
        assert_eq!(butin, alloc::vec![(objets::VIANDE_CRUE, 1)]);
        assert!(f.liste.is_empty());
        // Le dessin : des boîtes pour chacune.
        let mut f = Faune::new(5);
        f.liste.push(Creature::new(Espece::Trotteur, joueur.x, joueur.y, joueur.z - 3.0));
        f.liste.push(Creature::new(Espece::Rodeur, joueur.x, joueur.y, joueur.z + 3.0));
        let mut b = Vec::new();
        f.boites(&carte, o, &mut b);
        assert_eq!(b.len(), 12);
    }
}
