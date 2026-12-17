//! Le pupitre d'écriture : un éditeur de texte pour les carnets du coffre posé contre lui. TAB passe au carnet
//! suivant, F1 en commence un nouveau, F2 l'enregistre (un nouveau carnet entre dans le coffre).

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::documents::{self, Fiche};
use voxel::ecran::{self, ENTREE_SOURIS, ENTREE_TOUCHE, Ecran, touches};
use voxel::{String, Vec, format, println, temps, vec};

voxel::principal!(principal);

const L: usize = 384;
const H: usize = 240;
const PAPIER: u32 = 0xF4EEDC;
const ENCRE: u32 = 0x2A2418;
const MARGE: u32 = 0xE0A0A0;
const BOIS: u32 = 0x6E4A28;
const COLONNES: usize = (L - 22) / 6;
const LIGNES: usize = (H - 30) / 9;

struct Pupitre {
    e: Ecran,
    carnets: Vec<Fiche>,
    /// Le carnet ouvert (`None` : nouveau, pas encore enregistré).
    ouvert: Option<Fiche>,
    lignes: Vec<Vec<char>>,
    /// Curseur : ligne, colonne.
    cl: usize,
    cc: usize,
    /// Première ligne montrée.
    haut: usize,
    modifie: bool,
    message: String,
}

fn principal() -> i32 {
    let e = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("pas d'écran : {}", x);
            return 1;
        }
    };
    let mut p = Pupitre { e, carnets: Vec::new(), ouvert: None, lignes: vec![Vec::new()], cl: 0, cc: 0, haut: 0, modifie: false, message: String::new() };
    p.relister();
    println!("pupitre pret, {} carnet(s)", p.carnets.len());
    if let Some(f) = p.carnets.first().cloned() {
        p.ouvrir(f);
    }
    p.dessiner();
    let mut demi = u64::MAX;
    loop {
        if let Some(x) = ecran::entree(250) {
            p.entree(x);
            while let Some(x) = ecran::entree(0) {
                p.entree(x);
            }
            p.dessiner();
        }
        let s = temps::ns() / 500_000_000;
        if s != demi {
            demi = s;
            p.dessiner();
        }
    }
}

impl Pupitre {
    fn relister(&mut self) {
        match documents::liste() {
            Ok(v) => self.carnets = v.into_iter().filter(|f| f.genre == documents::CARNET).collect(),
            Err(x) => self.message = format!("Coffre : {}", x),
        }
    }

    fn texte(&self) -> String {
        let t: Vec<String> = self.lignes.iter().map(|l| l.iter().collect()).collect();
        t.join("\n")
    }

    fn ouvrir(&mut self, f: Fiche) {
        match documents::lire_tout(f.id, f.taille) {
            Ok(d) => {
                let t = String::from_utf8_lossy(&d);
                self.lignes = t.split('\n').map(|l| l.trim_end_matches('\r').chars().collect()).collect();
                println!("pupitre : ouvert {} ({} lignes)", f.nom, self.lignes.len());
                self.message = format!("{} ouvert", f.nom);
                self.ouvert = Some(f);
                (self.cl, self.cc, self.haut, self.modifie) = (0, 0, 0, false);
            }
            Err(x) => self.message = format!("Illisible : {}", x),
        }
    }

    fn nouveau(&mut self) {
        self.ouvert = None;
        self.lignes = vec![Vec::new()];
        (self.cl, self.cc, self.haut, self.modifie) = (0, 0, 0, false);
        self.message = String::from("Nouveau carnet : la premiere ligne sera son nom");
    }

    fn enregistrer(&mut self) {
        let texte = self.texte();
        let (id, nom) = match &self.ouvert {
            Some(f) => (f.id, String::new()),
            None => {
                let premiere: String = texte.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Carnet").chars().take(40).collect();
                (0, format!("{}.txt", premiere))
            }
        };
        match documents::ecrire(id, &nom, texte.as_bytes()) {
            Ok(n) => {
                println!("pupitre : enregistre document {} ({} octets)", n, texte.len());
                self.modifie = false;
                self.relister();
                self.ouvert = self.carnets.iter().find(|f| f.id == n).cloned();
                self.message = String::from("Enregistre dans le coffre");
            }
            Err(x) => self.message = format!("Pas enregistre : {}", x),
        }
    }

    fn entree(&mut self, x: Entree) {
        if x.genre == ENTREE_SOURIS {
            // Un clic place le curseur ; la molette fait défiler.
            if x.molette != 0 {
                self.haut = (self.haut as i32 + x.molette * 3).clamp(0, self.lignes.len().saturating_sub(1) as i32) as usize;
            }
            if x.boutons & 1 != 0 && x.y >= 16 && x.y < H as i32 - 12 {
                self.cl = (self.haut + ((x.y - 16) / 9) as usize).min(self.lignes.len() - 1);
                self.cc = (((x.x - 18).max(0) + 3) / 6) as usize;
                self.cc = self.cc.min(self.lignes[self.cl].len());
            }
            return;
        }
        if x.genre != ENTREE_TOUCHE || x.appuyee == 0 {
            return;
        }
        let n = self.lignes.len();
        match x.usage {
            touches::F1 => self.nouveau(),
            touches::F2 => self.enregistrer(),
            touches::TAB => {
                self.relister();
                if self.carnets.is_empty() {
                    self.message = String::from("Pas de carnet dans le coffre");
                    return;
                }
                let k = self.ouvert.as_ref().and_then(|o| self.carnets.iter().position(|f| f.id == o.id)).map_or(0, |k| (k + 1) % self.carnets.len());
                let f = self.carnets[k].clone();
                self.ouvrir(f);
            }
            touches::ENTREE | touches::ENTREE_PAVE => {
                let reste = self.lignes[self.cl].split_off(self.cc);
                self.lignes.insert(self.cl + 1, reste);
                (self.cl, self.cc, self.modifie) = (self.cl + 1, 0, true);
            }
            touches::EFFACER => {
                if self.cc > 0 {
                    self.cc -= 1;
                    self.lignes[self.cl].remove(self.cc);
                } else if self.cl > 0 {
                    let l = self.lignes.remove(self.cl);
                    self.cl -= 1;
                    self.cc = self.lignes[self.cl].len();
                    self.lignes[self.cl].extend(l);
                }
                self.modifie = true;
            }
            touches::SUPPRIMER => {
                if self.cc < self.lignes[self.cl].len() {
                    self.lignes[self.cl].remove(self.cc);
                } else if self.cl + 1 < n {
                    let l = self.lignes.remove(self.cl + 1);
                    self.lignes[self.cl].extend(l);
                }
                self.modifie = true;
            }
            touches::GAUCHE => {
                if self.cc > 0 {
                    self.cc -= 1;
                } else if self.cl > 0 {
                    self.cl -= 1;
                    self.cc = self.lignes[self.cl].len();
                }
            }
            touches::DROITE => {
                if self.cc < self.lignes[self.cl].len() {
                    self.cc += 1;
                } else if self.cl + 1 < n {
                    (self.cl, self.cc) = (self.cl + 1, 0);
                }
            }
            touches::HAUT => {
                self.cl = self.cl.saturating_sub(1);
                self.cc = self.cc.min(self.lignes[self.cl].len());
            }
            touches::BAS => {
                self.cl = (self.cl + 1).min(n - 1);
                self.cc = self.cc.min(self.lignes[self.cl].len());
            }
            touches::DEBUT => self.cc = 0,
            touches::FIN => self.cc = self.lignes[self.cl].len(),
            _ => {
                if let Some(c) = char::from_u32(x.caractere).filter(|c| !c.is_control()) {
                    self.lignes[self.cl].insert(self.cc, c);
                    self.cc += 1;
                    self.modifie = true;
                }
            }
        }
        // Le curseur reste visible.
        if self.cl < self.haut {
            self.haut = self.cl;
        } else if self.cl >= self.haut + LIGNES {
            self.haut = self.cl + 1 - LIGNES;
        }
    }

    fn dessiner(&mut self) {
        let nom = self.ouvert.as_ref().map_or(String::from("(nouveau carnet)"), |f| f.nom.clone());
        let titre = format!("PUPITRE  {}{}", nom, if self.modifie { " *" } else { "" });
        let e = &mut self.e;
        e.cadre(&titre, "F1 nouveau  F2 enregistrer  TAB carnet suivant", PAPIER, BOIS);
        e.rectangle(14, 13, 1, H as i32 - 24, MARGE);
        // Lignes du cahier.
        for k in 0..LIGNES as i32 {
            e.rectangle(16, 16 + k * 9 + 8, L as i32 - 20, 1, 0xDCD4BC);
        }
        // Le curseur peut être hors de l'écran à droite : la ligne courante défile.
        let decalage = self.cc.saturating_sub(COLONNES - 1);
        for k in 0..LIGNES {
            let i = self.haut + k;
            let Some(l) = self.lignes.get(i) else { break };
            let debut = if i == self.cl { decalage } else { 0 };
            let t: String = l.iter().skip(debut).take(COLONNES).collect();
            e.texte(18, 16 + k as i32 * 9, &t, 1, ENCRE);
        }
        if (temps::ns() / 500_000_000) % 2 == 0 && self.cl >= self.haut {
            let y = 16 + (self.cl - self.haut) as i32 * 9;
            e.rectangle(18 + (self.cc - decalage) as i32 * 6 - 1, y - 1, 1, 9, 0xC03020);
        }
        if !self.message.is_empty() {
            let w = self.message.chars().count() as i32 * 6;
            e.rectangle(L as i32 - w - 8, 1, w + 6, 11, 0x8A6238);
            e.texte(L as i32 - w - 5, 3, &self.message, 1, 0xFFF4D8);
        }
        e.montrer();
    }
}
