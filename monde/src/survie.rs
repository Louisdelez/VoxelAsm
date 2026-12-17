//! La survie : mode de jeu, vie, satiété, air. Le joueur se fatigue (marcher, sauter, casser, frapper), la
//! fatigue creuse la faim ; rassasié, il guérit ; affamé, il dépérit. Chutes et noyade blessent.
//!
//! Trois modes, au choix à tout moment : survie ; paisible (ni faim ni créatures hostiles, on guérit vite) ;
//! création (rien ne blesse, tout se casse d'un coup, rien ne s'use, on vole).

pub const VIE: f32 = 20.0;
pub const SATIETE: f32 = 20.0;
/// Secondes sous l'eau avant de suffoquer.
pub const AIR: f32 = 12.0;
/// Chute sans mal (blocs).
const CHUTE_SANS_MAL: f64 = 3.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Survie,
    Paisible,
    Creation,
}

impl Mode {
    pub fn suivant(self) -> Mode {
        match self {
            Mode::Survie => Mode::Paisible,
            Mode::Paisible => Mode::Creation,
            Mode::Creation => Mode::Survie,
        }
    }

    pub fn nom(self) -> &'static str {
        match self {
            Mode::Survie => "Survie",
            Mode::Paisible => "Paisible",
            Mode::Creation => "Création",
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn de(c: u8) -> Mode {
        match c {
            1 => Mode::Paisible,
            2 => Mode::Creation,
            _ => Mode::Survie,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Chute,
    Noyade,
    Faim,
    Creature,
}

impl Cause {
    pub fn texte(self) -> &'static str {
        match self {
            Cause::Chute => "Tombé de trop haut",
            Cause::Noyade => "Plus d'air",
            Cause::Faim => "Mort de faim",
            Cause::Creature => "Vaincu par un rôdeur",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vital {
    pub vie: f32,
    pub satiete: f32,
    pub air: f32,
    pub fatigue: f32,
    /// Temps depuis la dernière guérison (ou le dernier tourment de la faim, ou de la noyade).
    minuteur: f32,
    noyade: f32,
    /// Rougeur de l'écran après un coup (secondes).
    pub coup: f32,
}

impl Default for Vital {
    fn default() -> Vital {
        Vital { vie: VIE, satiete: SATIETE, air: AIR, fatigue: 0.0, minuteur: 0.0, noyade: 0.0, coup: 0.0 }
    }
}

impl Vital {
    pub fn mort(&self) -> bool {
        self.vie <= 0.0
    }

    /// Un coup de `degats` (rien en création). Rend la cause si le joueur tombe.
    pub fn blesser(&mut self, degats: f32, mode: Mode, cause: Cause) -> Option<Cause> {
        if mode == Mode::Creation || degats <= 0.0 || self.mort() {
            return None;
        }
        self.vie = (self.vie - degats).max(0.0);
        self.coup = 0.4;
        self.mort().then_some(cause)
    }

    /// Le joueur vient de toucher le sol après une chute de `hauteur` blocs.
    pub fn chute(&mut self, hauteur: f64, mode: Mode) -> Option<Cause> {
        let d = crate::math::plancher64(hauteur - CHUTE_SANS_MAL) as f64;
        if d >= 1.0 { self.blesser(d as f32, mode, Cause::Chute) } else { None }
    }

    /// De l'effort (1 ≈ un saut).
    pub fn effort(&mut self, f: f32, mode: Mode) {
        if mode == Mode::Survie {
            self.fatigue += f;
        }
    }

    /// Mange ; faux si le joueur n'a pas faim.
    pub fn manger(&mut self, valeur: f32) -> bool {
        if self.satiete >= SATIETE {
            return false;
        }
        self.satiete = (self.satiete + valeur).min(SATIETE);
        true
    }

    /// Le temps passe (`dt` secondes) ; `sous_l_eau` : la tête dans l'eau. Rend la cause si le joueur tombe.
    pub fn avancer(&mut self, dt: f32, mode: Mode, sous_l_eau: bool) -> Option<Cause> {
        if self.mort() {
            return None;
        }
        self.coup = (self.coup - dt).max(0.0);
        if mode == Mode::Creation {
            *self = Vital { coup: self.coup, ..Vital::default() };
            return None;
        }
        // Air.
        if sous_l_eau {
            self.air -= dt;
            if self.air <= 0.0 {
                self.air = 0.0;
                self.noyade += dt;
                if self.noyade >= 1.0 {
                    self.noyade -= 1.0;
                    if let Some(c) = self.blesser(2.0, mode, Cause::Noyade) {
                        return Some(c);
                    }
                }
            }
        } else {
            self.air = (self.air + 4.0 * dt).min(AIR);
            self.noyade = 0.0;
        }
        // Faim.
        if mode == Mode::Paisible {
            self.satiete = SATIETE;
            self.fatigue = 0.0;
        } else {
            self.fatigue += dt * 0.02;
            while self.fatigue >= 4.0 {
                self.fatigue -= 4.0;
                self.satiete = (self.satiete - 1.0).max(0.0);
            }
        }
        // Guérison et dépérissement.
        self.minuteur += dt;
        let periode = if mode == Mode::Paisible { 1.0 } else { 4.0 };
        if self.minuteur >= periode {
            self.minuteur -= periode;
            if self.satiete >= 16.0 && self.vie < VIE {
                self.vie = (self.vie + 1.0).min(VIE);
                self.effort(1.5, mode);
            } else if self.satiete <= 0.0 {
                return self.blesser(1.0, mode, Cause::Faim);
            }
        }
        None
    }

    /// Codage : vie, satiété, air (f32), fatigue (f32).
    pub fn coder(&self) -> [u8; 16] {
        let mut d = [0u8; 16];
        for (i, v) in [self.vie, self.satiete, self.air, self.fatigue].iter().enumerate() {
            d[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        d
    }

    pub fn decoder(d: &[u8]) -> Option<Vital> {
        if d.len() != 16 {
            return None;
        }
        let f = |i: usize| f32::from_le_bytes(d[4 * i..4 * i + 4].try_into().unwrap());
        let ok = |v: f32, max: f32| v.is_finite() && (0.0..=max).contains(&v);
        let v = Vital { vie: f(0), satiete: f(1), air: f(2), fatigue: f(3), ..Vital::default() };
        (ok(v.vie, VIE) && ok(v.satiete, SATIETE) && ok(v.air, AIR) && ok(v.fatigue, 100.0)).then_some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vie_faim_air() {
        let s = Mode::Survie;
        let mut v = Vital::default();
        // Une petite chute ne fait rien ; une grande blesse ; une très grande tue.
        assert_eq!(v.chute(3.0, s), None);
        assert_eq!(v.vie, VIE);
        assert_eq!(v.chute(8.0, s), None);
        assert_eq!(v.vie, VIE - 4.0);
        assert_eq!(v.chute(40.0, s), Some(Cause::Chute));
        assert!(v.mort());
        // En création, rien ne blesse.
        let mut c = Vital::default();
        assert_eq!(c.chute(40.0, Mode::Creation), None);
        assert_eq!(c.vie, VIE);
        // Rassasié, on guérit.
        let mut v = Vital { vie: 10.0, ..Vital::default() };
        for _ in 0..(40 * 60) {
            v.avancer(1.0 / 60.0, s, false);
        }
        assert!(v.vie >= 19.0, "{v:?}");
        // Sous l'eau : l'air s'épuise, puis on suffoque.
        let mut v = Vital::default();
        let mut cause = None;
        for _ in 0..(60 * 60) {
            if let Some(c) = v.avancer(1.0 / 60.0, s, true) {
                cause = Some(c);
                break;
            }
        }
        assert_eq!(cause, Some(Cause::Noyade));
        // L'effort creuse la faim ; sans manger, on dépérit.
        let mut v = Vital::default();
        v.effort(4.0 * 20.0, s);
        v.avancer(0.01, s, false);
        assert_eq!(v.satiete, 0.0);
        let mut cause = None;
        for _ in 0..(200 * 60) {
            if let Some(c) = v.avancer(1.0 / 60.0, s, false) {
                cause = Some(c);
                break;
            }
        }
        assert_eq!(cause, Some(Cause::Faim));
        // Manger.
        let mut v = Vital { satiete: 5.0, ..Vital::default() };
        assert!(v.manger(7.0));
        assert_eq!(v.satiete, 12.0);
        assert!(!Vital::default().manger(3.0));
        // Paisible : jamais faim.
        let mut v = Vital { satiete: 2.0, ..Vital::default() };
        v.avancer(0.1, Mode::Paisible, false);
        assert_eq!(v.satiete, SATIETE);
        // Codage.
        let v = Vital { vie: 7.0, satiete: 3.5, air: 2.0, fatigue: 1.25, ..Vital::default() };
        assert_eq!(Vital::decoder(&v.coder()), Some(v));
        assert_eq!(Vital::decoder(&[0xFF; 16]), None);
        assert_eq!(Mode::de(Mode::Creation.code()), Mode::Creation);
    }
}
