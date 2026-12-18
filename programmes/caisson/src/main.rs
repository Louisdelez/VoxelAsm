//! Le caisson : une machine du monde où tourne un autre système. Linux démarre dans une machine virtuelle ; sa
//! console s'affiche sur l'écran du caisson (un terminal de 80 colonnes sur 25 lignes) et reçoit ce qu'on tape.
//! Ses fichiers passent par le coffre voisin : dans Linux, `coffre` liste les documents, `prendre N` en copie
//! un, `deposer FICHIER` en range un nouveau ; ici, on répond à ces demandes (boîte d'échange).
//!
//! Avec l'argument `essai`, le programme tape lui-même une suite de commandes et en note les réponses.

#![no_std]
#![no_main]

use voxel::caisson::Caisson;
use voxel::contrat::{EFERME, Entree};
use voxel::documents;
use voxel::ecran::{self, ENTREE_TOUCHE, Ecran, touches};
use voxel::{Erreur, String, ToString, Vec, format, println, temps};

voxel::principal!(principal);

const COLONNES: usize = 80;
const LIGNES: usize = 25;
const L: usize = COLONNES * 6 + 8;
const H: usize = 16 + LIGNES * 9 + 12;
const FOND: u32 = 0x0C1014;
const TEXTE: u32 = 0xD8E0D0;
const BANDEAU: u32 = 0x4A3A22;
/// Mémoire de la machine virtuelle.
const MEMOIRE_MIO: u64 = 256;
/// Le disque de Linux (rangé dans le magasin du monde : seul ce qui est écrit y prend de la place).
const DISQUE_MIO: u64 = 1024;
/// Au plus tant de demandes du disque servies par tour de boucle (la console ne doit pas attendre).
const DISQUE_PAR_TOUR: usize = 16;
const INVITE: &str = "caisson$ ";

/// Les commandes de l'essai, tapées l'une après l'autre quand l'invite revient (dont deux logiciels d'Alpine) ;
/// avec un serveur web (`essai
/// URL [URL_TLS]`), le réseau aussi : une page lue, un fichier téléchargé dans le coffre ; avec un serveur TLS
/// (certificat d'une racine d'essai que sert le serveur web), un refus puis un fichier par HTTPS.
fn commandes_essai(web: &str, tls: &str, plus: &str) -> Vec<String> {
    let mut c: Vec<String> = [
        "coffre",
        "prendre 1 /tmp/lettre.txt",
        "cat /tmp/lettre.txt",
        "ecrire /tmp/reponse.txt Bonjour du caisson, ici Linux",
        "deposer /tmp/reponse.txt",
    ]
    .iter()
    .map(|s| String::from(*s))
    .collect();
    // Le disque : un fichier écrit avant un redémarrage de Linux est relu après.
    c.push(String::from("disque"));
    c.push(String::from("alpine echo garde_sur_le_disque > /root/garde.txt"));
    c.push(String::from("redemarrer"));
    c.push(String::from("alpine cat /root/garde.txt"));
    c.push(String::from("alpine cat /etc/alpine-release"));
    c.push(String::from("alpine apk --version"));
    if !web.is_empty() {
        c.push(format!("alpine wget -q -O - {web}/essai/1234 | wc -c"));
        c.push(String::from("reseau"));
        c.push(format!("web {web}/bonjour"));
        c.push(format!("telecharger {web}/essai/100000 essai.bin"));
    }
    if !web.is_empty() && !tls.is_empty() {
        c.push(format!("web {tls}/gros.bin"));
        c.push(format!("web {web}/fichier/racine.der /tmp/racine.der"));
        c.push(String::from("confiance /tmp/racine.der"));
        c.push(format!("web {tls}/gros.bin /tmp/gros.bin"));
    }
    // Les commandes de plus (option caisson-plus du monde : « ; » entre elles, « _ » pour les espaces).
    c.extend(plus.split(';').filter(|x| !x.is_empty()).map(|x| x.replace('_', " ")));
    c.push(String::from("uname"));
    c.push(String::from("eteindre"));
    c
}

#[derive(PartialEq)]
enum Echappement {
    Non,
    Esc,
    Csi,
}

/// Un terminal simple : texte, retours, effacements, et les séquences ANSI les plus courantes.
struct Terminal {
    cases: Vec<char>,
    x: usize,
    y: usize,
    echappement: Echappement,
    parametres: String,
    utf8: Vec<u8>,
    /// La ligne en cours, telle qu'écrite (pour l'essai : invite et réponses).
    ligne: String,
    finies: Vec<String>,
}

impl Terminal {
    fn new() -> Terminal {
        Terminal {
            cases: voxel::vec![' '; COLONNES * LIGNES],
            x: 0,
            y: 0,
            echappement: Echappement::Non,
            parametres: String::new(),
            utf8: Vec::new(),
            ligne: String::new(),
            finies: Vec::new(),
        }
    }

    fn descendre(&mut self) {
        if self.y + 1 < LIGNES {
            self.y += 1;
        } else {
            self.cases.copy_within(COLONNES.., 0);
            let n = self.cases.len();
            self.cases[n - COLONNES..].fill(' ');
        }
    }

    fn poser(&mut self, c: char) {
        if self.x >= COLONNES {
            self.x = 0;
            self.descendre();
        }
        self.cases[self.y * COLONNES + self.x] = c;
        self.x += 1;
        if self.ligne.len() < 400 {
            self.ligne.push(c);
        }
    }

    fn effacer(&mut self, de: usize, a: usize) {
        self.cases[de.min(COLONNES * LIGNES)..a.min(COLONNES * LIGNES)].fill(' ');
    }

    fn sequence(&mut self, fin: char) {
        let p: Vec<usize> = self.parametres.split(';').map(|x| x.parse().unwrap_or(0)).collect();
        let n = p.first().copied().unwrap_or(0).max(1);
        let ici = self.y * COLONNES + self.x.min(COLONNES - 1);
        match fin {
            'A' => self.y = self.y.saturating_sub(n),
            'B' => self.y = (self.y + n).min(LIGNES - 1),
            'C' => self.x = (self.x + n).min(COLONNES - 1),
            'D' => self.x = self.x.saturating_sub(n),
            'H' | 'f' => {
                self.y = (p.first().copied().unwrap_or(1).max(1) - 1).min(LIGNES - 1);
                self.x = (p.get(1).copied().unwrap_or(1).max(1) - 1).min(COLONNES - 1);
            }
            'J' => match p.first().copied().unwrap_or(0) {
                0 => self.effacer(ici, COLONNES * LIGNES),
                1 => self.effacer(0, ici + 1),
                _ => self.effacer(0, COLONNES * LIGNES),
            },
            'K' => {
                let debut = self.y * COLONNES;
                match p.first().copied().unwrap_or(0) {
                    0 => self.effacer(ici, debut + COLONNES),
                    1 => self.effacer(debut, ici + 1),
                    _ => self.effacer(debut, debut + COLONNES),
                }
            }
            _ => {} // couleurs, modes : ignorés
        }
    }

    fn caractere(&mut self, c: char) {
        match self.echappement {
            Echappement::Esc => {
                self.echappement = if c == '[' { Echappement::Csi } else { Echappement::Non };
                self.parametres.clear();
                return;
            }
            Echappement::Csi => {
                if c.is_ascii_digit() || c == ';' || c == '?' {
                    if self.parametres.len() < 32 && c != '?' {
                        self.parametres.push(c);
                    }
                } else {
                    self.echappement = Echappement::Non;
                    self.sequence(c);
                }
                return;
            }
            Echappement::Non => {}
        }
        match c {
            '\x1B' => self.echappement = Echappement::Esc,
            '\r' => self.x = 0,
            '\n' => {
                self.descendre();
                self.finies.push(core::mem::take(&mut self.ligne));
            }
            '\x08' => {
                self.x = self.x.saturating_sub(1);
                self.ligne.pop();
            }
            '\t' => {
                for _ in 0..8 - self.x % 8 {
                    self.poser(' ');
                }
            }
            c if (c as u32) < 32 || c == '\x7F' => {}
            c => self.poser(c),
        }
    }

    fn recevoir(&mut self, d: &[u8]) {
        for &b in d {
            if b < 0x80 && self.utf8.is_empty() {
                self.caractere(b as char);
                continue;
            }
            self.utf8.push(b);
            let attendu = match self.utf8[0] {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 1,
            };
            if self.utf8.len() >= attendu {
                let c = core::str::from_utf8(&self.utf8).ok().and_then(|s| s.chars().next()).unwrap_or('?');
                self.utf8.clear();
                self.caractere(c);
            }
        }
    }

    fn ecrire(&mut self, s: &str) {
        self.recevoir(s.as_bytes());
    }
}

struct Machine {
    ecran: Ecran,
    t: Terminal,
    linux: Option<Caisson>,
    essai: bool,
    /// Les commandes de l'essai, et la prochaine.
    commandes: Vec<String>,
    etape: usize,
}

fn principal() -> i32 {
    let ecran = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("caisson : pas d'ecran : {}", x);
            return 1;
        }
    };
    let arguments = voxel::arguments();
    let mut mots = arguments.split_whitespace();
    let essai = mots.next() == Some("essai");
    let mut suivant = || mots.next().filter(|m| *m != "-").unwrap_or("");
    let commandes = if essai { commandes_essai(suivant(), suivant(), suivant()) } else { Vec::new() };
    let mut m = Machine { ecran, t: Terminal::new(), linux: None, essai, commandes, etape: 0 };
    m.demarrer();
    let mut tampon = voxel::vec![0u8; 16384];
    let mut change = true;
    let mut dessine = 0u64;
    loop {
        let mut arrete = false;
        if let Some(c) = &m.linux {
            match c.lire(&mut tampon, 20) {
                Ok(0) => {}
                Ok(n) => {
                    m.t.recevoir(&tampon[..n]);
                    change = true;
                }
                Err(Erreur(e)) if e == -EFERME => arrete = true,
                Err(x) => {
                    println!("caisson : console : {}", x);
                    arrete = true;
                }
            }
            while let Ok(Some(d)) = c.demande() {
                let r = echange(&d);
                let _ = c.repondre(&r);
            }
            for _ in 0..DISQUE_PAR_TOUR {
                let Ok(Some((op, id, decalage, longueur, octets))) = c.disque_demande() else { break };
                disque(c, op, id, decalage, longueur, &octets);
            }
        } else if let Some(x) = ecran::entree(100) {
            m.touche(x);
        }
        if arrete {
            m.linux = None;
            println!("caisson : linux s'est arrete");
            m.t.ecrire("\r\n[ Linux s'est arrete. Entree : le redemarrer ]\r\n");
            change = true;
            // L'essai continue après un redémarrage demandé (`redemarrer`).
            if m.essai {
                if m.etape < m.commandes.len() {
                    m.t = Terminal::new();
                    m.demarrer();
                } else {
                    println!("caisson : essai fini");
                }
            }
        }
        while let Some(x) = ecran::entree(0) {
            m.touche(x);
            change = true;
        }
        if m.essai {
            m.suivre_essai();
        }
        let maintenant = temps::ns();
        // L'image : après un changement (au plus 25 fois par seconde), et pour le clignotement du curseur.
        if (change && maintenant - dessine > 40_000_000) || maintenant / 500_000_000 != dessine / 500_000_000 {
            m.dessiner();
            dessine = maintenant;
            change = false;
        }
    }
}

impl Machine {
    fn demarrer(&mut self) {
        self.t.ecrire("Caisson : demarrage de Linux...\r\n");
        self.dessiner();
        match Caisson::demarrer_avec_disque(MEMOIRE_MIO, "", DISQUE_MIO) {
            Ok(c) => {
                println!("caisson : linux demarre ({} Mio)", MEMOIRE_MIO);
                self.linux = Some(c);
            }
            Err(x) => {
                println!("caisson : linux ne demarre pas : {}", x);
                let pourquoi = match x.0.unsigned_abs() as i64 {
                    voxel::contrat::EVIRTUALISATION => "ce processeur ne permet pas la virtualisation (AMD-V ou VT-x)",
                    voxel::contrat::EINTROUVABLE => "pas de Linux dans /SYSTEME/CAISSON",
                    voxel::contrat::EDROIT => "le caisson n'a pas le droit de lire les fichiers",
                    _ => "erreur",
                };
                self.t.ecrire(&format!("Linux ne demarre pas : {} ({}).\r\n", pourquoi, x));
            }
        }
    }

    fn touche(&mut self, x: Entree) {
        if x.genre != ENTREE_TOUCHE || x.appuyee == 0 {
            return;
        }
        let Some(c) = &self.linux else {
            if x.usage == touches::ENTREE || x.usage == touches::ENTREE_PAVE {
                self.t = Terminal::new();
                self.demarrer();
            }
            return;
        };
        let mut b = [0u8; 4];
        let d: &[u8] = match x.usage {
            touches::ENTREE | touches::ENTREE_PAVE => b"\r",
            touches::EFFACER => b"\x7F",
            touches::TAB => b"\t",
            touches::HAUT => b"\x1B[A",
            touches::BAS => b"\x1B[B",
            touches::DROITE => b"\x1B[C",
            touches::GAUCHE => b"\x1B[D",
            _ => match char::from_u32(x.caractere) {
                Some(ch) if x.caractere != 0 => ch.encode_utf8(&mut b).as_bytes(),
                _ => return,
            },
        };
        let _ = c.taper(d);
    }

    /// L'essai : chaque ligne reçue va au journal ; l'invite revenue, la commande suivante est tapée.
    fn suivre_essai(&mut self) {
        for l in core::mem::take(&mut self.t.finies) {
            let l = l.trim_end();
            if !l.is_empty() {
                println!("caisson : | {}", l);
            }
        }
        if self.t.ligne.ends_with(INVITE)
            && let Some(c) = &self.linux
            && self.etape < self.commandes.len()
        {
            let commande = self.commandes[self.etape].clone();
            self.etape += 1;
            println!("caisson : essai : {}", commande);
            let _ = c.taper(commande.as_bytes());
            let _ = c.taper(b"\r");
            self.t.ligne.clear();
        }
    }

    fn dessiner(&mut self) {
        let e = &mut self.ecran;
        let etat = if self.linux.is_some() { "LINUX" } else { "ARRETE" };
        e.cadre(&format!("CAISSON - {etat}"), "ECHAP : lacher l'ecran", FOND, BANDEAU);
        let mut b = [0u8; 4];
        for y in 0..LIGNES {
            for x in 0..COLONNES {
                let c = self.t.cases[y * COLONNES + x];
                if c != ' ' {
                    e.texte(4 + x as i32 * 6, 16 + y as i32 * 9, c.encode_utf8(&mut b), 1, TEXTE);
                }
            }
        }
        if self.linux.is_some() && (temps::ns() / 500_000_000) % 2 == 0 {
            let (x, y) = (self.t.x.min(COLONNES - 1), self.t.y);
            e.rectangle(4 + x as i32 * 6, 16 + y as i32 * 9 + 7, 5, 1, TEXTE);
        }
        e.montrer();
    }
}

// --- La boîte d'échange ----------------------------------------------------------------------------------------
//
// Demandes de Linux (le programme `init` du caisson) : `L` liste le coffre ; `R` + numéro (u32) lit le N-ième
// document ; `W` + longueur du nom (u16) + nom + contenu en range un nouveau. Réponse : 0 puis les données, ou
// 1 puis un message d'erreur.

/// Une demande du disque de Linux, faite par le monde (le disque est rangé dans son magasin).
fn disque(c: &Caisson, op: u8, id: u32, decalage: u64, longueur: u32, octets: &[u8]) {
    let r = match op {
        voxel::contrat::caisson::DISQUE_LIRE => documents::disque_lire(decalage, longueur),
        voxel::contrat::caisson::DISQUE_ECRIRE => documents::disque_ecrire(decalage, octets).map(|_| Vec::new()),
        _ => Err(Erreur(-voxel::contrat::EINVALIDE)),
    };
    match r {
        Ok(lu) => {
            let _ = c.disque_finir(id, true, &lu);
        }
        Err(x) => {
            println!("caisson : disque : {} de {} octets a {} : {}", if op == 0 { "lecture" } else { "ecriture" }, longueur, decalage, x);
            let _ = c.disque_finir(id, false, &[]);
        }
    }
}

fn echange(d: &[u8]) -> Vec<u8> {
    match traiter(d) {
        Ok(mut r) => {
            r.insert(0, 0);
            r
        }
        Err(message) => {
            println!("caisson : echange refuse : {}", message);
            let mut r = Vec::from([1u8]);
            r.extend_from_slice(message.as_bytes());
            r
        }
    }
}

fn traiter(d: &[u8]) -> Result<Vec<u8>, String> {
    let erreur = |x: Erreur| format!("coffre : {}", x);
    match d.first() {
        Some(b'L') => {
            let liste = documents::liste().map_err(erreur)?;
            let mut r = String::new();
            for (k, f) in liste.iter().enumerate() {
                r += &format!("{}\t{}\t{}\t{}\n", k + 1, documents::nom_genre(f.genre), f.taille, f.nom);
            }
            println!("caisson : linux regarde le coffre ({} document(s))", liste.len());
            Ok(r.into_bytes())
        }
        Some(b'R') if d.len() >= 5 => {
            let k = u32::from_le_bytes(d[1..5].try_into().unwrap()) as usize;
            let liste = documents::liste().map_err(erreur)?;
            let f = k.checked_sub(1).and_then(|i| liste.get(i)).ok_or_else(|| format!("pas de document {k}"))?;
            let contenu = documents::lire_tout(f.id, f.taille).map_err(erreur)?;
            println!("caisson : linux prend le document {} ({}, {} octets)", k, f.nom, contenu.len());
            let nom = f.nom.as_bytes();
            let mut r = Vec::with_capacity(2 + nom.len() + contenu.len());
            r.extend_from_slice(&(nom.len() as u16).to_le_bytes());
            r.extend_from_slice(nom);
            r.extend_from_slice(&contenu);
            Ok(r)
        }
        Some(b'W') if d.len() >= 3 => {
            let n = usize::from(u16::from_le_bytes([d[1], d[2]]));
            let nom = d.get(3..3 + n).and_then(|x| core::str::from_utf8(x).ok()).ok_or("nom invalide")?;
            let contenu = &d[3 + n..];
            let id = documents::ecrire(0, nom, contenu).map_err(erreur)?;
            println!("caisson : linux depose {} dans le coffre (document {}, {} octets)", nom, id, contenu.len());
            Ok(id.to_le_bytes().to_vec())
        }
        _ => Err("demande inconnue".to_string()),
    }
}
