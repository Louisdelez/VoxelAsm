//! Tramage logiciel : chaque face visible est projetée, découpée par le cône de vue, puis remplie ligne par
//! ligne avec un tampon de profondeur (1/w), sa texture 16 × 16 (corrigée de la perspective), sa lumière et le
//! brouillard. L'image est partagée en bandes horizontales dessinées en même temps par tous les cœurs ; chaque
//! bande ne dessine que ce qui la touche. Repris de la version 1, à résolution libre.

use alloc::vec;
use alloc::vec::Vec;

use crate::blocs::{T_EAU, TEXTURES};
use crate::carte::{Carte, HAUTEUR, TRONCONS};
use crate::ciel::{self, Ambiance};
use crate::maillage::{AXES, Forme, Quad, Troncon};
use crate::math::{M3, V3, cos, sin, v3};
use crate::textures::COTE;

/// Plan proche (en blocs).
pub const PROCHE: f32 = 0.05;
/// Champ de vision vertical : 70°, f = 1 / tan(35°).
pub const FOCALE: f32 = 1.428_148;
/// Assombrissement de chaque direction de face (+X, −X, +Y, −Y, +Z, −Z).
const OMBRE: [u32; 6] = [218, 178, 256, 128, 198, 158];
const SOUS_EAU: u32 = 0x14466E;

pub type Textures = [[u32; COTE * COTE]; TEXTURES];

/// L'image calculée et sa profondeur.
pub struct Trame {
    pub l: usize,
    pub h: usize,
    pub couleur: Vec<u32>,
    pub profondeur: Vec<f32>,
}

impl Trame {
    pub fn new(l: usize, h: usize) -> Trame {
        Trame { l, h, couleur: vec![0; l * h], profondeur: vec![0.0; l * h] }
    }
}

/// Accès aux lignes de la trame depuis plusieurs cœurs : chacun n'écrit que ses lignes.
#[derive(Clone, Copy)]
pub struct Lignes {
    couleur: *mut u32,
    profondeur: *mut f32,
    l: usize,
}

unsafe impl Send for Lignes {}
unsafe impl Sync for Lignes {}

impl Lignes {
    pub fn de(t: &mut Trame) -> Lignes {
        Lignes { couleur: t.couleur.as_mut_ptr(), profondeur: t.profondeur.as_mut_ptr(), l: t.l }
    }
}

/// La caméra : position des yeux (f64 : précise loin de l'origine), lacet, tangage.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub lacet: f32,
    pub tangage: f32,
}

/// Un tronçon à dessiner : son origine par rapport à la caméra et les lignes de l'image qu'il peut toucher.
struct Element<'a> {
    rel: V3,
    y0: i32,
    y1: i32,
    t: &'a Troncon,
}

/// Une boîte texturée posée dans le monde (une partie de créature…) : coins `o + x·ax + y·Y + z·az` pour x, y,
/// z entre `min` et `max` (`o` par rapport à la caméra ; `ax`, `az` horizontaux, de longueur 1). Textures des
/// faces : +x, −x, +y, −y, +z, −z. Lumière : (ciel, torches), de 0 à 255.
#[derive(Clone, Copy, Debug)]
pub struct Boite {
    pub o: V3,
    pub ax: V3,
    pub az: V3,
    pub min: V3,
    pub max: V3,
    pub tex: [u8; 6],
    pub ciel: u8,
    pub torche: u8,
    /// Teinte rouge (créature touchée).
    pub rouge: bool,
}

struct BoitePlacee {
    b: Boite,
    y0: i32,
    y1: i32,
}

/// Une image posée dans le monde (l'écran d'un programme), `l` × `h` pixels découpés en tuiles de 16 × 16
/// (rangées de gauche à droite, puis de haut en bas : voir [`tuiles`]). Coins par rapport à la caméra : haut
/// gauche, haut droit, bas droit, bas gauche. Elle luit : la nuit ne l'assombrit pas.
#[derive(Clone, Copy)]
pub struct Panneau<'a> {
    pub coins: [V3; 4],
    pub tuiles: &'a [[u32; 256]],
    pub l: usize,
    pub h: usize,
}

struct PanneauPlace<'a> {
    p: Panneau<'a>,
    y0: i32,
    y1: i32,
}

/// Découpe une image (`l` × `h`, ligne par ligne) en tuiles de 16 × 16 pour un [`Panneau`] ; les bords qui
/// dépassent sont noirs.
pub fn tuiles(pixels: &[u32], l: usize, h: usize, sortie: &mut Vec<[u32; 256]>) {
    let (tl, th) = (l.div_ceil(16), h.div_ceil(16));
    sortie.resize(tl * th, [0; 256]);
    for ty in 0..th {
        for tx in 0..tl {
            let t = &mut sortie[ty * tl + tx];
            for y in 0..16 {
                for x in 0..16 {
                    let (px, py) = (tx * 16 + x, ty * 16 + y);
                    t[y * 16 + x] = if px < l && py < h { pixels[py * l + px] & 0xFFFFFF } else { 0 };
                }
            }
        }
    }
}

/// Tout ce qu'il faut pour dessiner une image, préparé une fois puis partagé par les bandes.
pub struct Scene<'a> {
    textures: &'a Textures,
    m: M3,
    fx: f32,
    fy: f32,
    l: usize,
    h: usize,
    amb: Ambiance,
    brouillard: u32,
    debut: f32,
    echelle: f32,
    elements: Vec<Element<'a>>,
    boites: Vec<BoitePlacee>,
    panneaux: Vec<PanneauPlace<'a>>,
    soleil: Option<(f32, f32)>,
    lune: Option<(f32, f32)>,
    taille_astre: f32,
    pub sous_eau: bool,
    pub faces: core::sync::atomic::AtomicUsize,
}

unsafe impl Sync for Scene<'_> {}

/// Décalages des colonnes autour de la caméra, des plus proches aux plus lointaines (rayon `r`).
pub fn anneau(r: i32) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for dz in -r..=r {
        for dx in -r..=r {
            if dx * dx + dz * dz <= r * r + r {
                v.push((dx, dz));
            }
        }
    }
    v.sort_by_key(|&(dx, dz)| ((dx * dx + dz * dz) << 16) | ((dx & 255) << 8) | (dz & 255));
    v
}

impl<'a> Scene<'a> {
    /// Prépare une image `l` × `h` vue de `cam` : tronçons visibles dans l'ordre (du plus proche au plus
    /// lointain), ciel, brouillard. `distance` : rayon de vue en colonnes.
    pub fn preparer(
        carte: &'a Carte,
        textures: &'a Textures,
        cam: &Camera,
        l: usize,
        h: usize,
        distance: i32,
        temps: f32,
    ) -> Scene<'a> {
        let m = M3::vue(cam.lacet, cam.tangage);
        let fy = FOCALE;
        let fx = FOCALE * h as f32 / l as f32;
        let amb = ciel::ambiance(temps);
        let sous_eau = carte.bloc(cam.x.floor_() as i32, cam.y.floor_() as i32, cam.z.floor_() as i32) == crate::blocs::EAU;
        let (brouillard, debut, echelle) = if sous_eau {
            (ciel::assombrir(SOUS_EAU, amb.niveau), 0.5, 8.0)
        } else {
            let fin = 16.0 * distance as f32 - 2.0;
            (amb.bas, fin / 2.0, 128.0 / (fin / 2.0))
        };
        let mut s = Scene {
            textures,
            m,
            fx,
            fy,
            l,
            h,
            amb,
            brouillard,
            debut,
            echelle,
            elements: Vec::new(),
            boites: Vec::new(),
            panneaux: Vec::new(),
            soleil: None,
            lune: None,
            taille_astre: h as f32 / 360.0,
            sous_eau,
            faces: core::sync::atomic::AtomicUsize::new(0),
        };
        // Soleil et lune.
        let a = amb.soleil;
        let dir = v3(cos(a), sin(a), 0.35);
        s.soleil = s.astre(dir);
        s.lune = s.astre(-dir);
        // Tronçons visibles.
        let (ccx, ccz) = ((cam.x.floor_() as i32) >> 4, (cam.z.floor_() as i32) >> 4);
        let haut = cam.y >= f64::from(HAUTEUR / 2);
        for (dx, dz) in anneau(distance) {
            let (cx, cz) = (ccx + dx, ccz + dz);
            let Some(c) = carte.colonne(cx, cz) else { continue };
            for k in 0..TRONCONS {
                let cy = if haut { TRONCONS - 1 - k } else { k };
                let t = &c.troncons[cy];
                if t.vide() {
                    continue;
                }
                let rel = v3(
                    (f64::from(cx * 16) - cam.x) as f32,
                    (f64::from(cy as i32 * 16) - cam.y) as f32,
                    (f64::from(cz * 16) - cam.z) as f32,
                );
                if let Some((y0, y1)) = s.lignes_boite(rel) {
                    s.elements.push(Element { rel, y0, y1, t });
                }
            }
        }
        s
    }

    /// Ajoute une image posée dans le monde, si elle est devant la caméra.
    pub fn ajouter_panneau(&mut self, p: Panneau<'a>) {
        // Vue de dos : rien (la normale sort du côté de l'image).
        let normale = (p.coins[3] - p.coins[0]).croix(p.coins[1] - p.coins[0]);
        if p.coins[0].point(normale) >= 0.0 {
            return;
        }
        let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
        for c in p.coins {
            let c = self.m.fois(c);
            let w = -c.z;
            if w < PROCHE {
                self.panneaux.push(PanneauPlace { p, y0: 0, y1: self.h as i32 });
                return;
            }
            let sy = self.h as f32 * 0.5 - (self.fy * c.y / w) * (self.h as f32 * 0.5);
            ymin = ymin.min(sy);
            ymax = ymax.max(sy);
        }
        if ymax >= 0.0 && ymin <= self.h as f32 {
            self.panneaux.push(PanneauPlace { p, y0: (ymin as i32 - 1).max(0), y1: (ymax as i32 + 2).min(self.h as i32) });
        }
    }

    /// Ajoute une boîte (créature, objet) à l'image, si elle est dans le champ.
    pub fn ajouter(&mut self, b: Boite) {
        let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
        let mut derriere = false;
        let mut dedans = false;
        for k in 0..8 {
            let x = if k & 1 != 0 { b.max.x } else { b.min.x };
            let y = if k & 2 != 0 { b.max.y } else { b.min.y };
            let z = if k & 4 != 0 { b.max.z } else { b.min.z };
            let p = b.o + b.ax * x + v3(0.0, y, 0.0) + b.az * z;
            let c = self.m.fois(p);
            let w = -c.z;
            if w < PROCHE {
                derriere = true;
                continue;
            }
            dedans |= (self.fx * c.x).abs() <= w * 1.2 && (self.fy * c.y).abs() <= w * 1.2;
            let sy = self.h as f32 * 0.5 - (self.fy * c.y / w) * (self.h as f32 * 0.5);
            ymin = ymin.min(sy);
            ymax = ymax.max(sy);
        }
        if derriere {
            self.boites.push(BoitePlacee { b, y0: 0, y1: self.h as i32 });
        } else if dedans || ymax > ymin {
            self.boites.push(BoitePlacee { b, y0: (ymin as i32 - 1).max(0), y1: (ymax as i32 + 2).min(self.h as i32) });
        }
    }

    fn astre(&self, dir: V3) -> Option<(f32, f32)> {
        if dir.y < -0.05 {
            return None;
        }
        let p = self.m.fois(dir);
        let w = -p.z;
        if w < 0.05 {
            return None;
        }
        Some((
            (self.fx * p.x / w) * (self.l as f32 * 0.5) + self.l as f32 * 0.5,
            self.h as f32 * 0.5 - (self.fy * p.y / w) * (self.h as f32 * 0.5),
        ))
    }

    /// Lignes de l'image que peut toucher le cube 16³ d'origine `rel`, ou rien s'il est hors du champ.
    fn lignes_boite(&self, rel: V3) -> Option<(i32, i32)> {
        let mut dehors = [true; 5];
        let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
        let mut derriere = false;
        for k in 0..8 {
            let p = rel + v3(((k & 1) * 16) as f32, (((k >> 1) & 1) * 16) as f32, (((k >> 2) & 1) * 16) as f32);
            let c = self.m.fois(p);
            let (x, y, w) = (self.fx * c.x, self.fy * c.y, -c.z);
            let dedans = [w >= PROCHE, x >= -w, x <= w, y >= -w, y <= w];
            for i in 0..5 {
                dehors[i] &= !dedans[i];
            }
            if w < PROCHE {
                derriere = true;
            } else {
                let sy = self.h as f32 * 0.5 - (y / w) * (self.h as f32 * 0.5);
                ymin = ymin.min(sy);
                ymax = ymax.max(sy);
            }
        }
        if dehors.iter().any(|&d| d) {
            return None;
        }
        if derriere {
            return Some((0, self.h as i32));
        }
        Some(((ymin as i32 - 1).max(0), (ymax as i32 + 2).min(self.h as i32)))
    }

    /// Dessine les lignes `[y0, y1)` : ciel, faces pleines, torches, puis l'eau par-dessus.
    pub fn bande(&self, lignes: Lignes, y0: usize, y1: usize) {
        let mut b = Bande { lignes, y0: y0 as i32, y1: y1 as i32, faces: 0 };
        // Ciel et profondeur.
        for y in y0..y1 {
            let c = if self.sous_eau { self.brouillard } else { ciel::ligne(&self.amb, y, self.h) };
            unsafe {
                core::slice::from_raw_parts_mut(lignes.couleur.add(y * lignes.l), self.l).fill(c);
                core::slice::from_raw_parts_mut(lignes.profondeur.add(y * lignes.l), self.l).fill(0.0);
            }
        }
        if !self.sous_eau {
            let t = 9.0 * self.taille_astre;
            if let Some((x, y)) = self.soleil {
                b.carre(x, y, t, 0xFFF2C4);
            }
            if let Some((x, y)) = self.lune {
                b.carre(x, y, t * 6.0 / 9.0, 0xD8DFEA);
            }
        }
        for e in &self.elements {
            if e.y1 <= b.y0 || e.y0 >= b.y1 {
                continue;
            }
            for q in &e.t.pleines {
                self.quad(&mut b, e.rel, q, false);
            }
            for f in &e.t.formes {
                self.forme(&mut b, e.rel, f);
            }
        }
        for p in &self.boites {
            if p.y1 > b.y0 && p.y0 < b.y1 {
                self.boite(&mut b, &p.b);
            }
        }
        for p in &self.panneaux {
            if p.y1 > b.y0 && p.y0 < b.y1 {
                self.panneau(&mut b, &p.p);
            }
        }
        for e in self.elements.iter().rev() {
            if e.y1 <= b.y0 || e.y0 >= b.y1 || e.t.eau.is_empty() {
                continue;
            }
            for q in &e.t.eau {
                self.quad(&mut b, e.rel, q, true);
            }
        }
        self.faces.fetch_add(b.faces, core::sync::atomic::Ordering::Relaxed);
    }

    fn lumiere(&self, ciel: u8, torche: u8, dir: usize) -> f32 {
        let l = ((u32::from(ciel) * self.amb.niveau) >> 8).max(u32::from(torche));
        ((l * OMBRE[dir]) >> 8) as f32
    }

    /// Une face d'un tronçon.
    fn quad(&self, b: &mut Bande, rel: V3, q: &Quad, eau: bool) {
        let dir = q.dir as usize;
        let [n, a, bb] = AXES[dir];
        let mut base = [f32::from(q.x), f32::from(q.y), f32::from(q.z)];
        if dir & 1 == 0 {
            base[n] += 1.0;
        }
        // Face tournée vers la caméra ?
        let plan = [rel.x, rel.y, rel.z][n] + base[n];
        if (dir & 1 == 0 && plan >= 0.0) || (dir & 1 == 1 && plan <= 0.0) {
            return;
        }
        let (l, h) = (f32::from(q.l), f32::from(q.h));
        let mut p = [v3(0.0, 0.0, 0.0); 4];
        let coins = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let mut uv = [[0.0f32; 2]; 4];
        let mut lum = [0.0f32; 4];
        let cote = dir != 2 && dir != 3;
        for k in 0..4 {
            let (ka, kb) = coins[k];
            let mut c = base;
            c[a] += ka * l;
            c[bb] += kb * h;
            p[k] = rel + v3(c[0], c[1], c[2]);
            let u = ka * 16.0 * l;
            let v = if cote { (1.0 - kb) * 16.0 * h } else { kb * 16.0 * h };
            uv[k] = [u.clamp(0.02, 16.0 * l - 0.02), v.clamp(0.02, 16.0 * h - 0.02)];
            lum[k] = self.lumiere(q.lum[2 * k], q.lum[2 * k + 1], dir);
        }
        let tex = &self.textures[if eau { T_EAU as usize } else { q.tex as usize }];
        self.polygone(b, &p, &uv, &lum, tex, eau);
    }

    /// Un bloc qui n'est pas un cube.
    fn forme(&self, b: &mut Bande, rel: V3, f: &Forme) {
        use crate::blocs::*;
        if f.bloc == TORCHE {
            return self.torche(b, rel, f);
        }
        if porte(f.bloc) {
            // Battant de 3/16 : au milieu du bloc fermé, contre le côté ouvert.
            let (e0, e1) = (6.5 / 16.0, 9.5 / 16.0);
            let le_long_x = matches!(f.bloc, PORTE_X | PORTE_X_HAUT | PORTE_Z_OUVERTE | PORTE_Z_HAUT_OUVERTE);
            let ouverte = porte_ouverte(f.bloc);
            let (a, z) = if ouverte { (0.0, 3.0 / 16.0) } else { (e0, e1) };
            let (min, max) = if le_long_x { (v3(0.0, 0.0, a), v3(1.0, 1.0, z)) } else { (v3(a, 0.0, 0.0), v3(z, 1.0, 1.0)) };
            let o = rel + v3(f32::from(f.x), f32::from(f.y), f32::from(f.z));
            self.boite(
                b,
                &Boite {
                    o,
                    ax: v3(1.0, 0.0, 0.0),
                    az: v3(0.0, 0.0, 1.0),
                    min,
                    max,
                    tex: [T_PORTE; 6],
                    ciel: f.ciel,
                    torche: f.torche,
                    rouge: false,
                },
            );
        }
    }

    /// Une boîte : ses faces tournées vers la caméra, chacune avec toute sa texture.
    fn boite(&self, b: &mut Bande, bt: &Boite) {
        let ay = v3(0.0, 1.0, 0.0);
        let coin = |x: f32, y: f32, z: f32| bt.o + bt.ax * x + ay * y + bt.az * z;
        let (n, m) = (bt.min, bt.max);
        // Coins de chaque face, dans l'ordre (haut gauche, haut droit, bas droit, bas gauche) vu de dehors.
        let faces: [(V3, [V3; 4]); 6] = [
            (bt.ax, [coin(m.x, m.y, m.z), coin(m.x, m.y, n.z), coin(m.x, n.y, n.z), coin(m.x, n.y, m.z)]),
            (-bt.ax, [coin(n.x, m.y, n.z), coin(n.x, m.y, m.z), coin(n.x, n.y, m.z), coin(n.x, n.y, n.z)]),
            (ay, [coin(n.x, m.y, n.z), coin(m.x, m.y, n.z), coin(m.x, m.y, m.z), coin(n.x, m.y, m.z)]),
            (-ay, [coin(n.x, n.y, m.z), coin(m.x, n.y, m.z), coin(m.x, n.y, n.z), coin(n.x, n.y, n.z)]),
            (bt.az, [coin(n.x, m.y, m.z), coin(m.x, m.y, m.z), coin(m.x, n.y, m.z), coin(n.x, n.y, m.z)]),
            (-bt.az, [coin(m.x, m.y, n.z), coin(n.x, m.y, n.z), coin(n.x, n.y, n.z), coin(m.x, n.y, n.z)]),
        ];
        let uv = [[0.02, 0.02], [15.98, 0.02], [15.98, 15.98], [0.02, 15.98]];
        for (dir, (normale, p)) in faces.iter().enumerate() {
            if p[0].point(*normale) >= 0.0 {
                continue;
            }
            let l = self.lumiere(bt.ciel, bt.torche, dir);
            let tex = &self.textures[bt.tex[dir] as usize];
            if bt.rouge {
                let mut rouge = *tex;
                for c in rouge.iter_mut() {
                    *c = (*c & 0xFF0000).max(0xB00000) | ((*c & 0xFF00) >> 2 & 0xFF00) | ((*c & 0xFF) >> 2);
                }
                self.polygone(b, p, &uv, &[l; 4], &rouge, false);
            } else {
                self.polygone(b, p, &uv, &[l; 4], tex, false);
            }
        }
    }

    /// Une image posée : chaque tuile est un quadrilatère texturé, à pleine lumière.
    fn panneau(&self, b: &mut Bande, p: &Panneau) {
        let (tl, th) = (p.l.div_ceil(16), p.h.div_ceil(16));
        let [hg, hd, _, bg] = p.coins;
        let (u, v) = (hd - hg, bg - hg);
        let point = |px: f32, py: f32| hg + u * (px / p.l as f32) + v * (py / p.h as f32);
        for ty in 0..th {
            for tx in 0..tl {
                let (x0, y0) = ((tx * 16) as f32, (ty * 16) as f32);
                let (x1, y1) = (((tx + 1) * 16).min(p.l) as f32, ((ty + 1) * 16).min(p.h) as f32);
                let coins = [point(x0, y0), point(x1, y0), point(x1, y1), point(x0, y1)];
                let (du, dv) = (x1 - x0 - 0.02, y1 - y0 - 0.02);
                let uv = [[0.01, 0.01], [du, 0.01], [du, dv], [0.01, dv]];
                self.polygone(b, &coins, &uv, &[256.0; 4], &p.tuiles[ty * tl + tx], false);
            }
        }
    }

    /// Une torche : un bâton de 2 × 10 texels, quatre côtés et le dessus.
    fn torche(&self, b: &mut Bande, rel: V3, t: &Forme) {
        let o = rel + v3(f32::from(t.x), f32::from(t.y), f32::from(t.z));
        let (a, z) = (0.4375, 0.5625);
        let haut = 0.625;
        let tex = &self.textures[crate::blocs::T_TORCHE as usize];
        let cotes: [(usize, [V3; 4]); 4] = [
            (0, [v3(z, haut, z), v3(z, haut, a), v3(z, 0.0, a), v3(z, 0.0, z)]),
            (1, [v3(a, haut, a), v3(a, haut, z), v3(a, 0.0, z), v3(a, 0.0, a)]),
            (4, [v3(a, haut, z), v3(z, haut, z), v3(z, 0.0, z), v3(a, 0.0, z)]),
            (5, [v3(z, haut, a), v3(a, haut, a), v3(a, 0.0, a), v3(z, 0.0, a)]),
        ];
        let uv = [[7.02, 6.02], [8.98, 6.02], [8.98, 15.98], [7.02, 15.98]];
        for (dir, coins) in cotes {
            let normale = [v3(1.0, 0.0, 0.0), v3(-1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, -1.0, 0.0), v3(0.0, 0.0, 1.0), v3(0.0, 0.0, -1.0)][dir];
            if (o + coins[0]).point(normale) >= 0.0 {
                continue;
            }
            let l = self.lumiere(t.ciel, 255, dir);
            let p = coins.map(|c| o + c);
            self.polygone(b, &p, &uv, &[l; 4], tex, false);
        }
        if o.y + haut < 0.0 {
            let p = [v3(a, haut, a), v3(z, haut, a), v3(z, haut, z), v3(a, haut, z)].map(|c| o + c);
            let uv = [[7.02, 6.02], [8.98, 6.02], [8.98, 7.98], [7.02, 7.98]];
            let l = self.lumiere(t.ciel, 255, 2);
            self.polygone(b, &p, &uv, &[l; 4], tex, false);
        }
    }

    /// Projette, découpe et remplit un quadrilatère (`p` : coins par rapport à la caméra).
    fn polygone(&self, b: &mut Bande, p: &[V3; 4], uv: &[[f32; 2]; 4], lum: &[f32; 4], tex: &[u32; 256], eau: bool) {
        let mut s = [Sommet::default(); 4];
        let mut dedans = true;
        let mut brume = false;
        let (gx, gy) = (1.0 + 2.0 / self.l as f32, 1.0 + 2.0 / self.h as f32);
        for k in 0..4 {
            let c = self.m.fois(p[k]);
            let d = (p[k].longueur() - self.debut) * self.echelle;
            brume |= d > 0.0;
            s[k] = Sommet { x: self.fx * c.x, y: self.fy * c.y, w: -c.z, u: uv[k][0], v: uv[k][1], l: lum[k], s: d };
            let v = &s[k];
            dedans &= v.w >= PROCHE && v.x >= -gx * v.w && v.x <= gx * v.w && v.y >= -gy * v.w && v.y <= gy * v.w;
        }
        let mut poly = [Sommet::default(); 12];
        let n = if dedans {
            poly[..4].copy_from_slice(&s);
            4
        } else {
            let n = decouper(&s, &mut poly, gx, gy);
            if n < 3 {
                return;
            }
            n
        };
        // Projection.
        let (hl, hh) = (self.l as f32 * 0.5, self.h as f32 * 0.5);
        let mut e = [Ecran::default(); 12];
        let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
        for k in 0..n {
            let v = &poly[k];
            let iw = 1.0 / v.w;
            let y = hh - v.y * iw * hh;
            e[k] = Ecran { x: v.x * iw * hl + hl, y, a: [iw, v.u * iw, v.v * iw, v.l * iw, v.s * iw] };
            ymin = ymin.min(y);
            ymax = ymax.max(y);
        }
        if ymax < b.y0 as f32 || ymin > b.y1 as f32 {
            return;
        }
        b.faces += 1;
        for k in 1..n - 1 {
            match (brume, eau) {
                (false, false) => self.triangle::<false, false>(b, &e[0], &e[k], &e[k + 1], tex),
                (true, false) => self.triangle::<true, false>(b, &e[0], &e[k], &e[k + 1], tex),
                (false, true) => self.triangle::<false, true>(b, &e[0], &e[k], &e[k + 1], tex),
                (true, true) => self.triangle::<true, true>(b, &e[0], &e[k], &e[k + 1], tex),
            }
        }
    }

    #[inline(always)]
    fn triangle<const BRUME: bool, const EAU: bool>(&self, b: &mut Bande, v0: &Ecran, v1: &Ecran, v2: &Ecran, tex: &[u32; 256]) {
        let aire = (v1.x - v0.x) * (v2.y - v0.y) - (v2.x - v0.x) * (v1.y - v0.y);
        if aire.abs() < 1e-6 {
            return;
        }
        let inv = 1.0 / aire;
        let mut dx = [0.0f32; 5];
        let mut dy = [0.0f32; 5];
        for i in 0..5 {
            let (d1, d2) = (v1.a[i] - v0.a[i], v2.a[i] - v0.a[i]);
            dx[i] = (d1 * (v2.y - v0.y) - d2 * (v1.y - v0.y)) * inv;
            dy[i] = (d2 * (v1.x - v0.x) - d1 * (v2.x - v0.x)) * inv;
        }
        // Sommets rangés de haut en bas.
        let mut t = [v0, v1, v2];
        if t[0].y > t[1].y {
            t.swap(0, 1);
        }
        if t[1].y > t[2].y {
            t.swap(1, 2);
        }
        if t[0].y > t[1].y {
            t.swap(0, 1);
        }
        let [a, m, z] = t;
        if z.y - a.y < 1e-6 {
            return;
        }
        let pente_longue = (z.x - a.x) / (z.y - a.y);
        let pente_haut = if m.y - a.y > 1e-6 { (m.x - a.x) / (m.y - a.y) } else { 0.0 };
        let pente_bas = if z.y - m.y > 1e-6 { (z.x - m.x) / (z.y - m.y) } else { 0.0 };
        let ys = plafond(a.y - 0.5).max(b.y0);
        let ye = plafond(z.y - 0.5).min(b.y1);
        let largeur = self.l as i32;
        let (texels, brouillard) = (tex, self.brouillard);
        for y in ys..ye {
            let yc = y as f32 + 0.5;
            let xa = a.x + (yc - a.y) * pente_longue;
            let xb = if yc < m.y { a.x + (yc - a.y) * pente_haut } else { m.x + (yc - m.y) * pente_bas };
            let (xl, xr) = if xa < xb { (xa, xb) } else { (xb, xa) };
            let xs = plafond(xl - 0.5).max(0);
            let xe = plafond(xr - 0.5).min(largeur);
            if xs >= xe {
                continue;
            }
            let (ox, oy) = (xs as f32 + 0.5 - v0.x, yc - v0.y);
            let mut iw = v0.a[0] + ox * dx[0] + oy * dy[0];
            let mut uw = v0.a[1] + ox * dx[1] + oy * dy[1];
            let mut vw = v0.a[2] + ox * dx[2] + oy * dy[2];
            let mut lw = v0.a[3] + ox * dx[3] + oy * dy[3];
            let mut sw = v0.a[4] + ox * dx[4] + oy * dy[4];
            let ligne = y as usize * b.lignes.l;
            let couleur = unsafe { core::slice::from_raw_parts_mut(b.lignes.couleur.add(ligne), largeur as usize) };
            let profondeur = unsafe { core::slice::from_raw_parts_mut(b.lignes.profondeur.add(ligne), largeur as usize) };
            for x in xs as usize..xe as usize {
                if iw > profondeur[x] {
                    let w = 1.0 / iw;
                    let u = (uw * w) as i32 & 15;
                    let v = (vw * w) as i32 & 15;
                    let l = ((lw * w) as i32).clamp(0, 256) as u32;
                    let t = texels[(v * 16 + u) as usize];
                    let mut c = (((t & 0xFF00FF) * l >> 8) & 0xFF00FF) | (((t & 0x00FF00) * l >> 8) & 0x00FF00);
                    if BRUME {
                        let s = ((sw * w) as i32).clamp(0, 128) as u32;
                        if s > 0 {
                            let r = 128 - s;
                            c = ((((c & 0xFF00FF) * r + (brouillard & 0xFF00FF) * s) >> 7) & 0xFF00FF)
                                | ((((c & 0x00FF00) * r + (brouillard & 0x00FF00) * s) >> 7) & 0x00FF00);
                        }
                    }
                    if EAU {
                        couleur[x] = ((c & 0xFEFEFE) >> 1) + ((couleur[x] & 0xFEFEFE) >> 1);
                    } else {
                        couleur[x] = c;
                        profondeur[x] = iw;
                    }
                }
                iw += dx[0];
                uw += dx[1];
                vw += dx[2];
                lw += dx[3];
                if BRUME {
                    sw += dx[4];
                }
            }
        }
    }

    /// Projette un point (par rapport à la caméra) sur l'image : (x, y) en pixels, ou rien s'il est derrière.
    pub fn projeter(&self, p: V3) -> Option<(f32, f32)> {
        let c = self.m.fois(p);
        let w = -c.z;
        if w < PROCHE {
            return None;
        }
        Some((
            (self.fx * c.x / w) * (self.l as f32 * 0.5) + self.l as f32 * 0.5,
            self.h as f32 * 0.5 - (self.fy * c.y / w) * (self.h as f32 * 0.5),
        ))
    }

    /// Segment (par rapport à la caméra) coupé au plan proche, projeté : ses deux bouts en pixels.
    pub fn segment(&self, a: V3, b: V3) -> Option<((f32, f32), (f32, f32))> {
        let (ca, cb) = (self.m.fois(a), self.m.fois(b));
        let (wa, wb) = (-ca.z, -cb.z);
        let marge = PROCHE + 0.01;
        if wa < marge && wb < marge {
            return None;
        }
        let (mut a, mut b) = (a, b);
        if wa < marge {
            a = a + (b - a) * ((marge - wa) / (wb - wa));
        } else if wb < marge {
            b = b + (a - b) * ((marge - wb) / (wa - wb));
        }
        Some((self.projeter(a)?, self.projeter(b)?))
    }
}

trait Plancher {
    fn floor_(self) -> f64;
}

impl Plancher for f64 {
    fn floor_(self) -> f64 {
        crate::math::plancher64(self) as f64
    }
}

#[inline]
fn plafond(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) < x { i + 1 } else { i }
}

struct Bande {
    lignes: Lignes,
    y0: i32,
    y1: i32,
    faces: usize,
}

impl Bande {
    fn carre(&mut self, cx: f32, cy: f32, t: f32, c: u32) {
        let (x0, x1) = (((cx - t) as i32).max(0), ((cx + t) as i32).min(self.lignes.l as i32));
        let (y0, y1) = (((cy - t) as i32).max(self.y0), ((cy + t) as i32).min(self.y1));
        for y in y0..y1 {
            for x in x0..x1 {
                unsafe { *self.lignes.couleur.add(y as usize * self.lignes.l + x as usize) = c };
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Sommet {
    x: f32,
    y: f32,
    w: f32,
    u: f32,
    v: f32,
    l: f32,
    s: f32,
}

#[derive(Clone, Copy, Default)]
struct Ecran {
    x: f32,
    y: f32,
    /// 1/w, u/w, v/w, lumière/w, brouillard/w.
    a: [f32; 5],
}

/// Découpe le quadrilatère par les cinq plans du champ (proche, gauche, droite, bas, haut) ; rend le nombre de
/// sommets du polygone obtenu.
fn decouper(entree: &[Sommet; 4], sortie: &mut [Sommet; 12], gx: f32, gy: f32) -> usize {
    let mut a = [Sommet::default(); 12];
    a[..4].copy_from_slice(entree);
    let mut n = 4;
    let plans: [&dyn Fn(&Sommet) -> f32; 5] = [
        &|s| s.w - PROCHE,
        &|s| s.x + gx * s.w,
        &|s| gx * s.w - s.x,
        &|s| s.y + gy * s.w,
        &|s| gy * s.w - s.y,
    ];
    let mut b = [Sommet::default(); 12];
    for d in plans {
        let mut m = 0;
        for i in 0..n {
            let (p, q) = (&a[i], &a[(i + 1) % n]);
            let (dp, dq) = (d(p), d(q));
            if dp >= 0.0 {
                b[m] = *p;
                m += 1;
            }
            if (dp >= 0.0) != (dq >= 0.0) && m < 12 {
                let t = dp / (dp - dq);
                b[m] = Sommet {
                    x: p.x + (q.x - p.x) * t,
                    y: p.y + (q.y - p.y) * t,
                    w: p.w + (q.w - p.w) * t,
                    u: p.u + (q.u - p.u) * t,
                    v: p.v + (q.v - p.v) * t,
                    l: p.l + (q.l - p.l) * t,
                    s: p.s + (q.s - p.s) * t,
                };
                m += 1;
            }
        }
        n = m;
        a = b;
        if n < 3 {
            return 0;
        }
    }
    sortie[..n].copy_from_slice(&a[..n]);
    n
}

/// Copie l'image calculée sur l'écran (lignes `[y0, y1)` de l'écran), agrandie au plus proche.
///
/// # Sûreté
/// `ecran` pointe sur une image de `hauteur` lignes de `pas` pixels ; `colonnes` donne pour chaque colonne de
/// l'écran la colonne de la trame.
#[allow(clippy::too_many_arguments)]
pub unsafe fn agrandir(
    trame: &[u32],
    l: usize,
    h: usize,
    ecran: *mut u32,
    pas: usize,
    hauteur: usize,
    colonnes: &[u16],
    bvr: bool,
    y0: usize,
    y1: usize,
) {
    for y in y0..y1 {
        let source = &trame[(y * h / hauteur).min(h - 1) * l..][..l];
        let ligne = unsafe { ecran.add(y * pas) };
        for (x, &c) in colonnes.iter().enumerate() {
            let p = source[c as usize];
            let p = if bvr { p } else { ((p & 0xFF) << 16) | (p & 0xFF00) | ((p >> 16) & 0xFF) };
            unsafe { ligne.add(x).write_volatile(p) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carte::Carte;
    use crate::lumiere::Region;
    use crate::maillage::mailler;

    /// Dessine une image du monde ; avec `VOXEL_IMAGE=chemin.ppm`, l'écrit pour la regarder.
    #[test]
    fn image() {
        let graine = 31337;
        let carte = Carte::new(graine);
        let r = 6;
        for (dx, dz) in anneau(r + 2) {
            unsafe { carte.generer(dx, dz) };
        }
        let mut region = Region::new();
        for (dx, dz) in anneau(r) {
            let t = mailler(&carte, &mut region, dx, dz);
            let c = unsafe { carte.case_mut(dx, dz) };
            c.troncons = t;
            c.maillee = true;
        }
        let textures = crate::textures::creer();
        let (x, y, z) = crate::generation::apparition(graine);
        let cam = Camera { x, y: y + 2.0, z, lacet: 0.6, tangage: -0.25 };
        let (l, h) = (640, 360);
        let mut trame = Trame::new(l, h);
        let scene = Scene::preparer(&carte, &textures, &cam, l, h, r, 300.0);
        let lignes = Lignes::de(&mut trame);
        for k in 0..8 {
            scene.bande(lignes, k * h / 8, (k + 1) * h / 8);
        }
        let faces = scene.faces.load(core::sync::atomic::Ordering::Relaxed);
        assert!(faces > 100, "{faces} faces");
        // Pas qu'une seule couleur.
        let differentes = trame.couleur.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(differentes > 10000, "{differentes}");
        if let Ok(chemin) = std::env::var("VOXEL_IMAGE")
            && !chemin.is_empty()
        {
            let mut ppm = std::format!("P6 {l} {h} 255\n").into_bytes();
            for p in &trame.couleur {
                ppm.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
            std::fs::write(chemin, ppm).unwrap();
        }
    }
}
