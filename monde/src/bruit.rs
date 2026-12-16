//! Hachage et bruit de Perlin (repris de la version 1, mêmes constantes : même monde pour une même graine).

/// Hachage de trois entiers et d'une graine (arithmétique 32 bits qui boucle).
#[inline]
pub fn hash(x: i32, y: i32, z: i32, graine: u32) -> u32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8DA6_B343)
        .wrapping_add((y as u32).wrapping_mul(0xD816_3841))
        .wrapping_add((z as u32).wrapping_mul(0xCB1A_B31F))
        .wrapping_add(graine);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    h
}

const GRADIENTS: [[f32; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [0.0, -1.0, -1.0],
];

#[inline]
fn fondu(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn melange(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn entier(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i - 1 } else { i }
}

/// Bruit de Perlin 3D du canal `canal` (environ −1 … 1).
pub fn bruit3(graine: u32, canal: u32, x: f32, y: f32, z: f32) -> f32 {
    let g = canal.wrapping_mul(0x632B_E5AB).wrapping_add(graine);
    let (ix, iy, iz) = (entier(x), entier(y), entier(z));
    let (fx, fy, fz) = (x - ix as f32, y - iy as f32, z - iz as f32);
    let mut c = [0.0f32; 8];
    for (k, v) in c.iter_mut().enumerate() {
        let (b0, b1, b2) = ((k & 1) as i32, ((k >> 1) & 1) as i32, ((k >> 2) & 1) as i32);
        let gr = GRADIENTS[(hash(ix + b0, iy + b1, iz + b2, g) & 15) as usize];
        *v = gr[0] * (fx - b0 as f32) + gr[1] * (fy - b1 as f32) + gr[2] * (fz - b2 as f32);
    }
    let (u, v, w) = (fondu(fx), fondu(fy), fondu(fz));
    let x00 = melange(c[0], c[1], u);
    let x10 = melange(c[2], c[3], u);
    let x01 = melange(c[4], c[5], u);
    let x11 = melange(c[6], c[7], u);
    melange(melange(x00, x10, v), melange(x01, x11, v), w)
}

/// Somme de `octaves` bruits (fréquence ×2, amplitude ×½ à chaque octave), ramenée à −1 … 1.
pub fn fbm3(graine: u32, canal: u32, x: f32, y: f32, z: f32, octaves: u32) -> f32 {
    let (mut somme, mut total, mut amplitude, mut frequence) = (0.0, 0.0, 1.0, 1.0);
    for i in 0..octaves {
        somme += amplitude * bruit3(graine, canal * 16 + i, x * frequence, y * frequence, z * frequence);
        total += amplitude;
        amplitude *= 0.5;
        frequence *= 2.0;
    }
    somme / total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bruit_borne_et_continu() {
        let mut max: f32 = 0.0;
        for i in 0..20000 {
            let x = i as f32 * 0.037 - 300.0;
            let a = bruit3(1234, 5, x, x * 0.7, -x * 0.3);
            let b = bruit3(1234, 5, x + 0.001, x * 0.7, -x * 0.3);
            max = max.max(a.abs());
            assert!((a - b).abs() < 0.01);
        }
        assert!(max < 1.5 && max > 0.3);
        // Nul aux points entiers.
        assert_eq!(bruit3(7, 1, 3.0, -4.0, 5.0), 0.0);
    }
}
