//! L'ardoise : le premier programme qui vit sur un écran posé dans le monde. On y écrit au clavier et on y
//! dessine à la souris (craies de couleur, éponge pour effacer) ; l'heure tourne en haut.

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::ecran::{self, ENTREE_SOURIS, ENTREE_TOUCHE, Ecran};
use voxel::{String, Vec, format, println, temps};

voxel::principal!(principal);

const L: usize = 320;
const H: usize = 200;
const FOND: u32 = 0x1E3A2C;
const CADRE: u32 = 0x8A5E34;
const CRAIES: [u32; 6] = [0xF2F2EA, 0xF2D25A, 0xE8746A, 0x7CC7F0, 0x9CE07A, 0xD49AE8];
/// Zone de dessin : sous les lignes de texte, au-dessus des craies.
const HAUT: i32 = 62;
const BAS: i32 = 176;

struct Ardoise {
    e: Ecran,
    /// Ce qui est dessiné (gardé à part du texte et de l'heure).
    dessin: Vec<u32>,
    lignes: Vec<String>,
    craie: usize,
    dernier: Option<(i32, i32)>,
    traits: u32,
}

fn principal() -> i32 {
    let e = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("pas d'écran : {}", x);
            return 1;
        }
    };
    let mut a = Ardoise { e, dessin: voxel::vec![FOND; L * H], lignes: voxel::vec![String::new()], craie: 0, dernier: None, traits: 0 };
    a.dessiner();
    println!("prete, image {}x{}", L, H);
    let mut seconde = u64::MAX;
    loop {
        if let Some(x) = ecran::entree(200) {
            a.entree(x);
            // Tout ce qui attend, avant de redessiner.
            while let Some(x) = ecran::entree(0) {
                a.entree(x);
            }
            a.dessiner();
        }
        let s = temps::ns() / 1_000_000_000;
        if s != seconde {
            seconde = s;
            a.dessiner();
        }
    }
}

impl Ardoise {
    fn entree(&mut self, x: Entree) {
        match x.genre {
            ENTREE_TOUCHE if x.appuyee != 0 => match x.usage {
                0x28 | 0x58 => {
                    println!("texte : {}", self.lignes.last().map_or("", |l| l.as_str()));
                    // Deux notes : la ligne est écrite.
                    let mut s = voxel::son::ton(880, 90, 7000);
                    s.extend(voxel::son::ton(1320, 140, 7000));
                    match voxel::son::donner(&s, 0) {
                        Ok(n) => println!("son : {} trames", n),
                        Err(e) => println!("son refuse : {}", e),
                    }
                    self.lignes.push(String::new());
                    if self.lignes.len() > 4 {
                        self.lignes.remove(0);
                    }
                }
                0x2A => {
                    if let Some(l) = self.lignes.last_mut() {
                        l.pop();
                    }
                }
                _ => {
                    if let Some(c) = char::from_u32(x.caractere).filter(|c| !c.is_control())
                        && let Some(l) = self.lignes.last_mut()
                        && l.chars().count() < 50
                    {
                        l.push(c);
                    }
                }
            },
            ENTREE_SOURIS => {
                let (px, py) = (x.x, x.y);
                if x.boutons & 1 == 0 {
                    self.dernier = None;
                    return;
                }
                // Craies et éponge, en bas.
                if py >= BAS + 4 {
                    let k = (px - 8) / 24;
                    if (0..CRAIES.len() as i32).contains(&k) {
                        self.craie = k as usize;
                    } else if px >= L as i32 - 70 {
                        self.dessin.fill(FOND);
                        println!("ardoise effacee");
                    }
                    return;
                }
                let p = (px, py.clamp(HAUT, BAS - 1));
                let debut = self.dernier.unwrap_or(p);
                let c = CRAIES[self.craie];
                // Le trait va dans le dessin : on dessine dans l'image puis on la recopie.
                let mut e = Ecran2 { pixels: &mut self.dessin };
                e.trait_(debut, p, c);
                if self.dernier.is_none() {
                    self.traits += 1;
                    if self.traits == 1 {
                        println!("premier trait en {} {}", p.0, p.1);
                    }
                }
                self.dernier = Some(p);
            }
            _ => {}
        }
    }

    fn dessiner(&mut self) {
        let e = &mut self.e;
        e.pixels().copy_from_slice(&self.dessin);
        // Cadre de bois.
        e.rectangle(0, 0, L as i32, 4, CADRE);
        e.rectangle(0, H as i32 - 4, L as i32, 4, CADRE);
        e.rectangle(0, 0, 4, H as i32, CADRE);
        e.rectangle(L as i32 - 4, 0, 4, H as i32, CADRE);
        // Titre et heure.
        e.texte(10, 9, "Ardoise", 2, 0xF2F2EA);
        let d = temps::date();
        if d > 0 {
            let j = d % 86400;
            let h = format!("{:02}:{:02}:{:02}", j / 3600, j / 60 % 60, j % 60);
            e.texte(L as i32 - 10 - 6 * 8, 12, &h, 1, 0xC8D8C8);
        }
        e.rectangle(8, 27, L as i32 - 16, 1, 0x5A7A66);
        // Lignes écrites.
        let n = self.lignes.len();
        let premiere = n.saturating_sub(3);
        for (k, l) in self.lignes[premiere..].iter().enumerate() {
            let y = 32 + k as i32 * 9;
            let w = e.texte(10, y, l, 1, 0xF2F2EA);
            if premiere + k == n - 1 && (temps::ns() / 500_000_000) % 2 == 0 {
                e.rectangle(10 + w, y, 5, 7, 0xF2F2EA);
            }
        }
        e.rectangle(8, HAUT - 3, L as i32 - 16, 1, 0x5A7A66);
        // Craies et éponge.
        for (k, &c) in CRAIES.iter().enumerate() {
            let x = 8 + k as i32 * 24;
            if k == self.craie {
                e.rectangle(x - 2, BAS + 4, 22, 14, 0xFFFFFF);
            }
            e.rectangle(x, BAS + 6, 18, 10, c);
        }
        e.rectangle(L as i32 - 70, BAS + 5, 60, 12, 0xC9B27A);
        e.texte(L as i32 - 64, BAS + 8, "Eponge", 1, 0x3A2A14);
        e.montrer();
    }
}

/// Le dessin, vu comme une image pour y tracer.
struct Ecran2<'a> {
    pixels: &'a mut [u32],
}

impl Ecran2<'_> {
    fn trait_(&mut self, (mut x0, mut y0): (i32, i32), (x1, y1): (i32, i32), c: u32) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let mut err = dx + dy;
        loop {
            for oy in -1..=1 {
                for ox in -1..=1 {
                    let (x, y) = (x0 + ox, y0 + oy);
                    if x >= 4 && y >= HAUT && (x as usize) < L - 4 && y < BAS {
                        self.pixels[y as usize * L + x as usize] = c;
                    }
                }
            }
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }
}
