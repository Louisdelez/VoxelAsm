//! Jour et nuit : couleurs du ciel, lumière du jour, place du soleil (repris de la version 1).

use crate::math::{PI, borne, fract, sin};

/// Durée d'un jour, en secondes de jeu.
pub const JOUR: f32 = 1200.0;

#[derive(Clone, Copy, Debug)]
pub struct Ambiance {
    /// Lumière du ciel : 56 la nuit, 256 en plein jour.
    pub niveau: u32,
    pub haut: u32,
    pub bas: u32,
    /// Angle du soleil (0 au lever, π/2 à midi).
    pub soleil: f32,
    /// Heure affichée (heures, minutes).
    pub heure: (u32, u32),
}

fn melange(a: u32, b: u32, t: u32) -> u32 {
    let canal = |d: u32| {
        let (x, y) = (((a >> d) & 255) as i32, ((b >> d) & 255) as i32);
        ((x + (y - x) * t as i32 / 256) as u32 & 255) << d
    };
    canal(16) | canal(8) | canal(0)
}

pub fn ambiance(temps: f32) -> Ambiance {
    let f = fract(temps / JOUR + 0.08);
    let s = sin(2.0 * PI * f);
    let jour = (borne(4.0 * s + 0.3, 0.0, 1.0) * 256.0) as u32;
    let niveau = 56 + jour * 200 / 256;
    let haut = melange(0x060B1C, 0x1B3A6B, jour);
    let mut bas = melange(0x18213A, 0x9CCDEB, jour);
    let teinte = (1.0 - 4.0 * crate::math::abs(s)).max(0.0);
    bas = melange(bas, 0xE8905A, (teinte * 150.0) as u32);
    let minutes = (f * 1440.0) as u32 + 6 * 60;
    Ambiance { niveau, haut, bas, soleil: 2.0 * PI * f, heure: ((minutes / 60) % 24, minutes % 60) }
}

/// Couleur `c` assombrie par `niveau` (256 = telle quelle).
pub fn assombrir(c: u32, niveau: u32) -> u32 {
    (((c & 0xFF00FF) * niveau >> 8) & 0xFF00FF) | (((c & 0x00FF00) * niveau >> 8) & 0x00FF00)
}

/// Dégradé vertical du ciel pour une ligne `y` sur `h`.
pub fn ligne(a: &Ambiance, y: usize, h: usize) -> u32 {
    melange(a.haut, a.bas, (y * 256 / h.max(1)) as u32)
}
