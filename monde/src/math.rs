//! Calcul flottant sans bibliothèque : racine carrée et arrondis par les instructions SSE, sinus et cosinus par
//! polynômes, petits vecteurs.

use core::arch::x86_64::{_mm_cvtss_f32, _mm_cvtss_si32, _mm_set_ss, _mm_sqrt_ss};
use core::ops::{Add, Mul, Neg, Sub};

pub const PI: f32 = core::f32::consts::PI;

#[inline]
pub fn racine(x: f32) -> f32 {
    unsafe { _mm_cvtss_f32(_mm_sqrt_ss(_mm_set_ss(x))) }
}

/// Racine carrée d'un `f64` (`sqrtsd`).
#[inline]
pub fn racine64(x: f64) -> f64 {
    use core::arch::x86_64::{_mm_cvtsd_f64, _mm_set_sd, _mm_sqrt_pd};
    unsafe { _mm_cvtsd_f64(_mm_sqrt_pd(_mm_set_sd(x))) }
}

/// Arrondi à l'entier le plus proche, égalités vers le pair (`cvtss2si`).
#[inline]
pub fn arrondi(x: f32) -> i32 {
    unsafe { _mm_cvtss_si32(_mm_set_ss(x)) }
}

/// Partie entière inférieure.
#[inline]
pub fn plancher(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i - 1 } else { i }
}

#[inline]
pub fn plancher64(x: f64) -> i64 {
    let i = x as i64;
    if (i as f64) > x { i - 1 } else { i }
}

#[inline]
pub fn fract(x: f32) -> f32 {
    x - plancher(x) as f32
}

#[inline]
pub fn abs(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7FFF_FFFF)
}

#[inline]
pub fn borne(x: f32, a: f32, b: f32) -> f32 {
    if x < a {
        a
    } else if x > b {
        b
    } else {
        x
    }
}

/// Sinus (erreur < 2e-6 sur [−π, π], réduit avant).
pub fn sin(x: f32) -> f32 {
    // Réduction à [−π, π].
    let tours = arrondi(x * (0.5 / PI));
    let x = x - tours as f32 * (2.0 * PI);
    // Réduction à [−π/2, π/2] : sin(π − x) = sin(x).
    let x = if x > PI / 2.0 {
        PI - x
    } else if x < -PI / 2.0 {
        -PI - x
    } else {
        x
    };
    let x2 = x * x;
    x * (1.0 + x2 * (-1.666_666_6e-1 + x2 * (8.333_331e-3 + x2 * (-1.984_087e-4 + x2 * (2.752_6e-6 + x2 * -2.386_9e-8)))))
}

pub fn cos(x: f32) -> f32 {
    sin(x + PI / 2.0)
}

/// Arc tangente de y / x, dans ]−π, π].
pub fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (abs(x), abs(y));
    if ax == 0.0 && ay == 0.0 {
        return 0.0;
    }
    let (t, inverse) = if ax > ay { (ay / ax, false) } else { (ax / ay, true) };
    let t2 = t * t;
    let mut a = t * (0.999_866 + t2 * (-0.330_299_5 + t2 * (0.180_141 + t2 * (-0.085_133 + t2 * 0.020_835_1))));
    if inverse {
        a = PI / 2.0 - a;
    }
    if x < 0.0 {
        a = PI - a;
    }
    if y < 0.0 { -a } else { a }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    #[inline]
    pub fn point(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    /// Produit vectoriel.
    #[inline]
    pub fn croix(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    #[inline]
    pub fn longueur(self) -> f32 {
        racine(self.point(self))
    }
}

impl Add for V3 {
    type Output = V3;
    #[inline]
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for V3 {
    type Output = V3;
    #[inline]
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for V3 {
    type Output = V3;
    #[inline]
    fn mul(self, k: f32) -> V3 {
        v3(self.x * k, self.y * k, self.z * k)
    }
}

impl Neg for V3 {
    type Output = V3;
    #[inline]
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}

/// Matrice 3 × 3 par colonnes.
#[derive(Clone, Copy, Debug)]
pub struct M3 {
    pub c: [V3; 3],
}

impl M3 {
    #[inline]
    pub fn fois(&self, v: V3) -> V3 {
        self.c[0] * v.x + self.c[1] * v.y + self.c[2] * v.z
    }

    /// Vue de la caméra : Rx(−tangage)·Ry(−lacet). Le regard (lacet 0, tangage 0) est vers −z.
    pub fn vue(lacet: f32, tangage: f32) -> M3 {
        let (sl, cl) = (sin(lacet), cos(lacet));
        let (st, ct) = (sin(tangage), cos(tangage));
        // Ry(−lacet) : colonnes (cl, 0, sl), (0, 1, 0), (−sl, 0, cl).
        // Rx(−tangage) : colonnes (1, 0, 0), (0, ct, −st), (0, st, ct).
        let rx = |v: V3| v3(v.x, ct * v.y + st * v.z, -st * v.y + ct * v.z);
        M3 { c: [rx(v3(cl, 0.0, sl)), rx(v3(0.0, 1.0, 0.0)), rx(v3(-sl, 0.0, cl))] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigonometrie() {
        for i in -2000..2000 {
            let x = i as f32 * 0.01;
            assert!(abs(sin(x) - (x as f64).sin() as f32) < 3e-6, "sin {x}");
            assert!(abs(cos(x) - (x as f64).cos() as f32) < 3e-6, "cos {x}");
        }
        for i in -50..50 {
            for j in -50..50 {
                let (y, x) = (i as f32 * 0.1, j as f32 * 0.1);
                if x != 0.0 || y != 0.0 {
                    assert!(abs(atan2(y, x) - (y as f64).atan2(x as f64) as f32) < 2e-4, "atan2 {y} {x}");
                }
            }
        }
    }

    #[test]
    fn arrondis() {
        assert_eq!(arrondi(2.5), 2);
        assert_eq!(arrondi(3.5), 4);
        assert_eq!(arrondi(-1.5), -2);
        assert_eq!(plancher(-0.5), -1);
        assert_eq!(plancher(-1.0), -1);
        assert_eq!(plancher(1.7), 1);
    }

    #[test]
    fn regard() {
        // Lacet 0 : avant (0, 0, −1) reste (0, 0, −1).
        let m = M3::vue(0.3, 0.2);
        let avant = v3(-sin(0.3) * cos(0.2), sin(0.2), -cos(0.3) * cos(0.2));
        let r = m.fois(avant);
        assert!(abs(r.x) < 1e-5 && abs(r.y) < 1e-5 && abs(r.z + 1.0) < 1e-5, "{r:?}");
    }
}
