//! Les sons du monde, calculés au démarrage (aucun fichier : bruits filtrés, tons et cloches synthétisés), et
//! le mélangeur : chaque son est placé dans le monde (plus faible au loin, à gauche ou à droite selon le
//! regard), le son des programmes part de leur écran. Sortie : 48 kHz, 16 bits, stéréo.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;

use crate::blocs;
use crate::math::{abs, cos, racine, sin};

pub const FREQ: f32 = 48_000.0;
const TAU: f32 = core::f32::consts::TAU;

/// La matière d'un bloc, pour ses bruits (pas, coups, casse, pose).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matiere {
    Terre,
    Pierre,
    Bois,
    Sable,
    Feuilles,
    Cristal,
    Metal,
    Neige,
}

const MATIERES: [Matiere; 8] =
    [Matiere::Terre, Matiere::Pierre, Matiere::Bois, Matiere::Sable, Matiere::Feuilles, Matiere::Cristal, Matiere::Metal, Matiere::Neige];

pub fn matiere(b: u8) -> Matiere {
    match b {
        blocs::PIERRE | blocs::PAVES | blocs::BRIQUES | blocs::MINERAI_SOMBRE | blocs::MINERAI_FER | blocs::FOURNEAU => Matiere::Pierre,
        blocs::SABLE | blocs::GRAVIER => Matiere::Sable,
        blocs::FEUILLAGE => Matiere::Feuilles,
        blocs::CRISTAL => Matiere::Cristal,
        blocs::NEIGE => Matiere::Neige,
        b if blocs::machine(b) => Matiere::Metal,
        blocs::TRONC | blocs::PLANCHES | blocs::ETABLI | blocs::COFFRE | blocs::COUCHETTE | blocs::TORCHE => Matiere::Bois,
        b if blocs::porte(b) => Matiere::Bois,
        _ => Matiere::Terre,
    }
}

/// Ce que fait le monde, et donc ce qu'on entend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bruit {
    Pas(Matiere),
    Coup(Matiere),
    Casse(Matiere),
    Pose(Matiere),
    Chute,
    Blesse,
    Mange,
    Ramasse,
    Fabrique,
    Coffre,
    Porte,
    Clic,
    Eclabousse,
    Brule,
    Trotteur,
    Rodeur,
    Carillon,
}

impl Bruit {
    /// Place du son dans la table (`Melangeur::sons`).
    pub fn indice(self) -> usize {
        let m = |m: Matiere| MATIERES.iter().position(|&x| x == m).unwrap_or(0);
        match self {
            Bruit::Pas(x) => m(x),
            Bruit::Coup(x) => 8 + m(x),
            Bruit::Casse(x) => 16 + m(x),
            Bruit::Pose(x) => 24 + m(x),
            Bruit::Chute => 32,
            Bruit::Blesse => 33,
            Bruit::Mange => 34,
            Bruit::Ramasse => 35,
            Bruit::Fabrique => 36,
            Bruit::Coffre => 37,
            Bruit::Porte => 38,
            Bruit::Clic => 39,
            Bruit::Eclabousse => 40,
            Bruit::Brule => 41,
            Bruit::Trotteur => 42,
            Bruit::Rodeur => 43,
            Bruit::Carillon => 44,
        }
    }
}

const NOMBRE: usize = 45;

// --- Synthèse -------------------------------------------------------------------------------------------------

struct Hasard(u32);

impl Hasard {
    fn bruit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// Décroissance exponentielle : facteur par échantillon pour diviser par e en `ms` millisecondes.
fn amorti(ms: f32) -> f32 {
    1.0 - 1.0 / (ms * FREQ / 1000.0)
}

fn duree(ms: f32) -> usize {
    (ms * FREQ / 1000.0) as usize
}

/// Bruit filtré (passe-bas à un pôle, `k` de 0 à 1 ; passe-haut si `haut`), attaque `att` ms, chute `tau` ms.
fn souffle(h: &mut Hasard, ms: f32, k: f32, haut: f32, att: f32, tau: f32, v: f32) -> Vec<f32> {
    let n = duree(ms);
    let (mut bas, mut bas2) = (0.0, 0.0);
    let (a, d) = (duree(att).max(1) as f32, amorti(tau));
    let mut env = 1.0;
    (0..n)
        .map(|i| {
            let x = h.bruit();
            bas += k * (x - bas);
            bas2 += haut * (bas - bas2);
            let s = bas - bas2;
            let e = if (i as f32) < a { i as f32 / a } else { 1.0 };
            env *= d;
            s * e * env * v
        })
        .collect()
}

/// Ton (sinus) de `f` à `f2` Hz, amorti en `tau` ms, avec ses partiels `(rapport, poids)`.
fn ton(ms: f32, f: f32, f2: f32, tau: f32, partiels: &[(f32, f32)], v: f32) -> Vec<f32> {
    let n = duree(ms);
    let d = amorti(tau);
    let mut env = 1.0;
    let mut phase = 0.0f32;
    let att = duree(2.0) as f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let fi = f + (f2 - f) * t;
            phase += fi / FREQ;
            if phase > 1.0 {
                phase -= 1.0;
            }
            let mut s = 0.0;
            for &(r, p) in partiels {
                let x = phase * r;
                s += p * sin(TAU * (x - (x as i32) as f32));
            }
            env *= d;
            let e = if (i as f32) < att { i as f32 / att } else { 1.0 };
            s * env * e * v
        })
        .collect()
}

/// Mélange `b` dans `a`, à partir de l'échantillon `debut`.
fn ajouter(a: &mut Vec<f32>, b: &[f32], debut: usize) {
    if a.len() < debut + b.len() {
        a.resize(debut + b.len(), 0.0);
    }
    for (i, &x) in b.iter().enumerate() {
        a[debut + i] += x;
    }
}

/// Le bruit d'une matière : `force` 0 (pas), 1 (coup), 2 (casse), 3 (pose).
fn matiere_son(h: &mut Hasard, m: Matiere, force: u32) -> Vec<f32> {
    let (ms, v) = match force {
        0 => (110.0, 0.5),
        1 => (70.0, 0.55),
        2 => (260.0, 0.8),
        _ => (120.0, 0.6),
    };
    let mut s = match m {
        Matiere::Terre => souffle(h, ms, 0.12, 0.02, 4.0, ms * 0.3, v * 1.6),
        Matiere::Neige => souffle(h, ms * 1.2, 0.25, 0.08, 10.0, ms * 0.35, v * 1.1),
        Matiere::Sable => souffle(h, ms * 1.3, 0.6, 0.25, 8.0, ms * 0.35, v * 0.9),
        Matiere::Feuilles => {
            // Craquements : de petites impulsions au hasard.
            let n = duree(ms * 1.4);
            let mut s = vec![0.0; n];
            let mut k = 0;
            while k < n {
                let c = souffle(h, 8.0, 0.5, 0.2, 0.5, 2.0, v);
                ajouter(&mut s, &c, k);
                k += duree(4.0 + 10.0 * abs(h.bruit()));
            }
            s.truncate(n);
            let d = amorti(ms * 0.5);
            let mut e = 1.0;
            for x in &mut s {
                e *= d;
                *x *= e;
            }
            s
        }
        Matiere::Pierre => {
            let mut s = souffle(h, ms, 0.45, 0.1, 0.5, ms * 0.2, v);
            ajouter(&mut s, &ton(ms * 0.6, 820.0, 760.0, ms * 0.15, &[(1.0, 1.0), (2.3, 0.4)], v * 0.35), 0);
            s
        }
        Matiere::Bois => {
            let mut s = souffle(h, ms, 0.25, 0.05, 0.5, ms * 0.15, v * 0.8);
            ajouter(&mut s, &ton(ms, 210.0, 190.0, ms * 0.25, &[(1.0, 1.0), (2.7, 0.35), (4.1, 0.15)], v * 0.6), 0);
            s
        }
        Matiere::Cristal => {
            let mut s = ton(ms * 2.5, 1760.0, 1760.0, ms * 0.8, &[(1.0, 0.6), (2.76, 0.3), (5.4, 0.15)], v * 0.45);
            ajouter(&mut s, &souffle(h, 20.0, 0.8, 0.4, 0.2, 5.0, v * 0.4), 0);
            s
        }
        Matiere::Metal => {
            let mut s = ton(ms * 2.0, 620.0, 610.0, ms * 0.6, &[(1.0, 0.6), (2.56, 0.35), (4.58, 0.2)], v * 0.45);
            ajouter(&mut s, &souffle(h, 25.0, 0.6, 0.2, 0.2, 6.0, v * 0.5), 0);
            s
        }
    };
    if force == 2 {
        // La casse s'émiette : deux éclats plus petits ensuite.
        for k in 1..3 {
            let mut e = matiere_son(h, m, 1);
            for x in &mut e {
                *x *= 0.5 / k as f32;
            }
            ajouter(&mut s, &e, duree(60.0 * k as f32));
        }
    }
    s
}

/// Tous les sons du monde, calculés une fois (quelques dixièmes de seconde chacun).
pub fn creer() -> Vec<Vec<f32>> {
    let mut h = Hasard(0x5EED_50E5);
    let mut t: Vec<Vec<f32>> = vec![Vec::new(); NOMBRE];
    for force in 0..4u32 {
        for (k, &m) in MATIERES.iter().enumerate() {
            t[force as usize * 8 + k] = matiere_son(&mut h, m, force);
        }
    }
    t[32] = {
        let mut s = souffle(&mut h, 220.0, 0.06, 0.01, 2.0, 70.0, 1.8);
        ajouter(&mut s, &ton(200.0, 90.0, 55.0, 60.0, &[(1.0, 1.0)], 0.6), 0);
        s
    };
    t[33] = {
        let mut s = ton(220.0, 420.0, 210.0, 90.0, &[(1.0, 1.0), (2.0, 0.4), (3.0, 0.2)], 0.5);
        ajouter(&mut s, &souffle(&mut h, 80.0, 0.3, 0.05, 1.0, 30.0, 0.4), 0);
        s
    };
    t[34] = {
        let mut s = Vec::new();
        for k in 0..3 {
            ajouter(&mut s, &souffle(&mut h, 70.0, 0.35, 0.15, 3.0, 25.0, 0.7), duree(110.0 * k as f32));
        }
        s
    };
    t[35] = ton(90.0, 620.0, 1240.0, 40.0, &[(1.0, 1.0), (2.0, 0.2)], 0.45);
    t[36] = {
        let mut s = matiere_son(&mut h, Matiere::Bois, 1);
        ajouter(&mut s, &matiere_son(&mut h, Matiere::Bois, 1), duree(120.0));
        ajouter(&mut s, &ton(400.0, 988.0, 988.0, 150.0, &[(1.0, 0.7), (2.0, 0.2), (3.01, 0.1)], 0.35), duree(240.0));
        s
    };
    t[37] = {
        let mut s = ton(320.0, 140.0, 230.0, 200.0, &[(1.0, 0.5), (1.5, 0.3), (2.5, 0.2)], 0.35);
        for x in s.iter_mut() {
            *x *= 0.6 + 0.4 * h.bruit();
        }
        ajouter(&mut s, &matiere_son(&mut h, Matiere::Bois, 3), duree(250.0));
        s
    };
    t[38] = {
        let mut s = matiere_son(&mut h, Matiere::Bois, 1);
        let mut c = ton(260.0, 180.0, 120.0, 200.0, &[(1.0, 0.5), (1.33, 0.4), (2.2, 0.2)], 0.3);
        for x in c.iter_mut() {
            *x *= 0.5 + 0.5 * h.bruit();
        }
        ajouter(&mut s, &c, duree(30.0));
        s
    };
    t[39] = ton(18.0, 2000.0, 1800.0, 4.0, &[(1.0, 1.0)], 0.35);
    t[40] = {
        let mut s = souffle(&mut h, 450.0, 0.5, 0.15, 5.0, 140.0, 0.9);
        ajouter(&mut s, &souffle(&mut h, 300.0, 0.15, 0.02, 30.0, 120.0, 0.6), duree(60.0));
        s
    };
    t[41] = {
        let mut s = souffle(&mut h, 900.0, 0.08, 0.01, 200.0, 400.0, 1.6);
        let n = s.len();
        let mut k = 0;
        while k < n {
            let c = souffle(&mut h, 6.0, 0.7, 0.3, 0.3, 1.5, 0.6);
            ajouter(&mut s, &c, k);
            k += duree(15.0 + 50.0 * abs(h.bruit()));
        }
        s
    };
    t[42] = trotteur();
    t[43] = rodeur(&mut h);
    t[44] = {
        // Trois notes en cloche, montantes (do, mi, sol), partiels inharmoniques.
        let mut s = Vec::new();
        let cloche = [(1.0, 0.6), (2.0, 0.25), (2.76, 0.15), (5.4, 0.06)];
        for (k, f) in [523.25, 659.25, 783.99].into_iter().enumerate() {
            ajouter(&mut s, &ton(1100.0, f, f, 380.0, &cloche, 0.4), duree(170.0 * k as f32));
        }
        s
    };
    t
}

/// Le trotteur : un appel court en deux notes, avec un léger vibrato.
fn trotteur() -> Vec<f32> {
    let n = duree(380.0);
    let mut phase = 0.0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / FREQ;
            let base = if t < 0.16 { 540.0 } else { 690.0 };
            let f = base * (1.0 + 0.03 * sin(TAU * 7.0 * t));
            phase += f / FREQ;
            phase -= (phase as i32) as f32;
            let s = sin(TAU * phase) + 0.45 * sin(TAU * 2.0 * phase) + 0.2 * sin(TAU * 3.0 * phase);
            // Enveloppe : deux bosses.
            let e = if t < 0.16 { sin(core::f32::consts::PI * t / 0.16) } else { sin(core::f32::consts::PI * (t - 0.16) / 0.22) };
            s * e * e * 0.28
        })
        .collect()
}

/// Le rôdeur : un grondement grave, granuleux.
fn rodeur(h: &mut Hasard) -> Vec<f32> {
    let n = duree(750.0);
    let mut phase = 0.0f32;
    let mut grain = 0.0;
    (0..n)
        .map(|i| {
            let t = i as f32 / FREQ;
            let f = 78.0 + 14.0 * sin(TAU * 1.3 * t);
            phase += f / FREQ;
            phase -= (phase as i32) as f32;
            // Dent de scie adoucie, modulée par du bruit lent.
            let scie = 2.0 * phase - 1.0;
            grain += 0.004 * (h.bruit() - grain);
            let e = sin(core::f32::consts::PI * t / 0.75);
            (scie * 0.6 + sin(TAU * 2.0 * phase) * 0.3) * (0.6 + 8.0 * abs(grain)) * e * 0.3
        })
        .collect()
}

// --- Mélangeur ------------------------------------------------------------------------------------------------

pub type Position = (f32, f32, f32);

struct Voix {
    son: usize,
    pos: Option<Position>,
    volume: f32,
    vitesse: f32,
    t: f32,
}

/// Un son qui arrive à mesure : celui d'un programme, joué depuis son écran, ou un média (à l'oreille).
struct Flux {
    pos: Option<Position>,
    trames: VecDeque<[i16; 2]>,
}

pub struct Melangeur {
    sons: Vec<Vec<f32>>,
    voix: Vec<Voix>,
    flux: BTreeMap<u64, Flux>,
    /// L'oreille : position et orientation (lacet).
    pub oreille: Position,
    pub lacet: f32,
    pub volume: f32,
    hasard: Hasard,
}

/// Les gains (gauche, droite) d'un son placé en `p`, entendu de `o` regardant selon `lacet`.
pub fn gains(o: Position, lacet: f32, p: Position) -> (f32, f32) {
    let (dx, dy, dz) = (p.0 - o.0, p.1 - o.1, p.2 - o.2);
    let d = racine(dx * dx + dy * dy + dz * dz);
    let a = 1.0 / (1.0 + d * d / 24.0);
    if d < 0.3 {
        return (a * 0.707, a * 0.707);
    }
    // Côté droit : (cos lacet, 0, −sin lacet) ; le regard est (−sin lacet, 0, −cos lacet).
    let cote = (dx * cos(lacet) - dz * sin(lacet)) / d * 0.85;
    (a * racine((1.0 - cote) * 0.5), a * racine((1.0 + cote) * 0.5))
}

impl Default for Melangeur {
    fn default() -> Self {
        Self::new()
    }
}

impl Melangeur {
    pub fn new() -> Melangeur {
        Melangeur {
            sons: creer(),
            voix: Vec::new(),
            flux: BTreeMap::new(),
            oreille: (0.0, 0.0, 0.0),
            lacet: 0.0,
            volume: 0.8,
            hasard: Hasard(0x1234_5678),
        }
    }

    pub fn son(&self, b: Bruit) -> &[f32] {
        &self.sons[b.indice()]
    }

    /// Joue un bruit en `pos` (rien : à l'oreille), avec une petite variation de hauteur.
    pub fn jouer(&mut self, b: Bruit, pos: Option<Position>, volume: f32) {
        if let Some(p) = pos {
            let (g, d) = gains(self.oreille, self.lacet, p);
            if g + d < 0.01 {
                return;
            }
        }
        if self.voix.len() >= 48 {
            self.voix.remove(0);
        }
        let vitesse = 1.0 + 0.07 * self.hasard.bruit();
        self.voix.push(Voix { son: b.indice(), pos, volume, vitesse, t: 0.0 });
    }

    pub fn voix(&self) -> usize {
        self.voix.len()
    }

    /// Le son `id` placé en `pos` (rien : à l'oreille, en stéréo) : ses trames arrivent par `ajouter_flux`.
    pub fn ajouter_flux(&mut self, id: u64, pos: Option<Position>, trames: &[[i16; 2]]) {
        let f = self.flux.entry(id).or_insert_with(|| Flux { pos, trames: VecDeque::new() });
        f.pos = pos;
        f.trames.extend(trames.iter().copied());
        // Pas plus d'une demi-seconde de retard.
        while f.trames.len() > 24_000 {
            f.trames.pop_front();
        }
    }

    /// Trames qu'attend encore le flux `id`.
    pub fn attente_flux(&self, id: u64) -> usize {
        self.flux.get(&id).map_or(0, |f| f.trames.len())
    }

    pub fn retirer_flux(&mut self, id: u64) {
        self.flux.remove(&id);
    }

    /// Calcule `sortie.len()` trames.
    pub fn melanger(&mut self, sortie: &mut [[i16; 2]]) {
        let n = sortie.len();
        let mut g = vec![0.0f32; n];
        let mut d = vec![0.0f32; n];
        let (o, lacet) = (self.oreille, self.lacet);
        for v in &mut self.voix {
            let s = &self.sons[v.son];
            let (gg, gd) = match v.pos {
                Some(p) => gains(o, lacet, p),
                None => (0.707, 0.707),
            };
            let (gg, gd) = (gg * v.volume, gd * v.volume);
            for k in 0..n {
                let i = v.t as usize;
                if i + 1 >= s.len() {
                    v.t = s.len() as f32;
                    break;
                }
                let f = v.t - i as f32;
                let x = s[i] + (s[i + 1] - s[i]) * f;
                g[k] += x * gg;
                d[k] += x * gd;
                v.t += v.vitesse;
            }
        }
        self.voix.retain(|v| (v.t as usize) + 1 < self.sons[v.son].len());
        for f in self.flux.values_mut() {
            match f.pos {
                Some(p) => {
                    let (gg, gd) = gains(o, lacet, p);
                    // Le son d'un programme porte un peu plus loin qu'un bruit.
                    let (gg, gd) = ((gg * 2.0).min(1.0), (gd * 2.0).min(1.0));
                    for k in 0..n.min(f.trames.len()) {
                        let [a, b] = f.trames.pop_front().unwrap();
                        let m = (f32::from(a) + f32::from(b)) * (0.5 / 32768.0);
                        g[k] += m * gg;
                        d[k] += m * gd;
                    }
                }
                None => {
                    for k in 0..n.min(f.trames.len()) {
                        let [a, b] = f.trames.pop_front().unwrap();
                        g[k] += f32::from(a) / 32768.0;
                        d[k] += f32::from(b) / 32768.0;
                    }
                }
            }
        }
        for k in 0..n {
            sortie[k] = [echantillon(g[k] * self.volume), echantillon(d[k] * self.volume)];
        }
    }
}

/// Un échantillon de 16 bits, adouci au-delà de ±0,8 (pas de craquement si tout sonne en même temps).
fn echantillon(x: f32) -> i16 {
    let y = if x > 0.8 {
        0.8 + 0.2 * (1.0 - 1.0 / (1.0 + (x - 0.8) * 5.0))
    } else if x < -0.8 {
        -0.8 - 0.2 * (1.0 - 1.0 / (1.0 + (-x - 0.8) * 5.0))
    } else {
        x
    };
    (y * 32767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energie(t: &[[i16; 2]], c: usize) -> f64 {
        t.iter().map(|x| f64::from(x[c]) * f64::from(x[c])).sum()
    }

    #[test]
    fn sons_et_melange() {
        let mut m = Melangeur::new();
        for (i, s) in m.sons.iter().enumerate() {
            assert!(!s.is_empty(), "son {i} vide");
            let crete = s.iter().fold(0.0f32, |a, &x| a.max(abs(x)));
            assert!(crete > 0.02 && crete < 3.0, "son {i} : crête {crete}");
            assert!(s.len() < 48_000 * 2, "son {i} trop long");
        }
        // Rien à jouer : silence.
        let mut t = vec![[0i16; 2]; 4800];
        m.melanger(&mut t);
        assert!(t.iter().all(|x| *x == [0, 0]));
        // Un son à droite (le regard est vers −z, lacet 0) : plus fort à droite.
        m.jouer(Bruit::Casse(Matiere::Pierre), Some((3.0, 0.0, 0.0)), 1.0);
        m.melanger(&mut t);
        assert!(energie(&t, 1) > 2.0 * energie(&t, 0));
        // Tourné d'un demi-tour : à gauche.
        m.lacet = core::f32::consts::PI;
        m.jouer(Bruit::Casse(Matiere::Pierre), Some((3.0, 0.0, 0.0)), 1.0);
        let mut t2 = vec![[0i16; 2]; 4800];
        m.voix.remove(0);
        m.melanger(&mut t2);
        assert!(energie(&t2, 0) > 2.0 * energie(&t2, 1));
        // Au loin : bien plus faible.
        let (g1, _) = gains((0.0, 0.0, 0.0), 0.0, (0.0, 0.0, -2.0));
        let (g2, _) = gains((0.0, 0.0, 0.0), 0.0, (0.0, 0.0, -20.0));
        assert!(g1 > 5.0 * g2);
        // Les voix finies s'en vont.
        let mut long = vec![[0i16; 2]; 96_000];
        m.melanger(&mut long);
        assert_eq!(m.voix(), 0);
        // Le son d'un programme sort de son écran.
        m.lacet = 0.0;
        let ton: Vec<[i16; 2]> = (0..4800).map(|i| { let v = (sin(TAU * 440.0 * i as f32 / FREQ) * 8000.0) as i16; [v, v] }).collect();
        m.ajouter_flux(7, Some((-3.0, 0.0, 0.0)), &ton);
        m.melanger(&mut t);
        assert!(energie(&t, 0) > 2.0 * energie(&t, 1));
        assert_eq!(m.attente_flux(7), 0);
        assert!(echantillon(10.0) > 30000 && echantillon(-10.0) < -30000);
    }

    /// Avec `VOXEL_SON=chemin.wav`, écrit tous les sons à la suite pour les écouter.
    #[test]
    fn ecouter() {
        extern crate std;
        let Some(chemin) = std::env::var("VOXEL_SON").ok().filter(|c| !c.is_empty()) else { return };
        let m = Melangeur::new();
        let mut t: Vec<i16> = Vec::new();
        for s in &m.sons {
            for &x in s {
                let v = echantillon(x * 0.8);
                t.extend([v, v]);
            }
            t.extend(core::iter::repeat_n(0, 2 * 12_000));
        }
        let mut d = Vec::new();
        let octets = (t.len() * 2) as u32;
        d.extend_from_slice(b"RIFF");
        d.extend_from_slice(&(36 + octets).to_le_bytes());
        d.extend_from_slice(b"WAVEfmt ");
        d.extend_from_slice(&16u32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&2u16.to_le_bytes());
        d.extend_from_slice(&48_000u32.to_le_bytes());
        d.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        d.extend_from_slice(&4u16.to_le_bytes());
        d.extend_from_slice(&16u16.to_le_bytes());
        d.extend_from_slice(b"data");
        d.extend_from_slice(&octets.to_le_bytes());
        for x in t {
            d.extend_from_slice(&x.to_le_bytes());
        }
        std::fs::write(chemin, d).unwrap();
    }
}
