//! Un terminal texte, des deux côtés : l'**émulateur** ([`Terminal`] : cases de caractères, curseur, couleurs) qui
//! comprend ce qu'écrit un autre système, une coquille ou un éditeur plein écran (les séquences ANSI de xterm les
//! plus courantes), se dessine sur un écran et traduit les touches ; et le **lien** ([`ouvrir`], [`Maitre`]) avec le
//! terminal du système qu'on donne à un programme (écho, Ctrl-C, mode brut : réglés par ce programme).

use alloc::string::String;
use alloc::vec::Vec;

use appels::{ENVOYER, Entree, FERMER, RECEVOIR, TERMINAL, terminal};

use crate::Resultat;
use crate::appel::{appel1, appel3, appel4, resultat};
use crate::ecran::{self, Ecran, touches};

// --- Le terminal du système ------------------------------------------------------------------------------------

/// Le bout d'un terminal tenu par le programme qui l'affiche.
#[derive(Clone, Copy, Debug)]
pub struct Maitre(pub u32);

/// Un terminal : le maître, et l'objet à donner à un programme (entrée, sortie et erreurs), à fermer ensuite.
pub fn ouvrir(colonnes: usize, lignes: usize) -> Resultat<(Maitre, u32)> {
    let r = resultat(appel3(TERMINAL, terminal::OUVRIR, colonnes as u64, lignes as u64))?;
    Ok((Maitre(r as u32), (r >> 32) as u32))
}

impl Maitre {
    /// Ce que le programme a écrit (`EVIDE` dans le délai, `EFERME` quand plus personne ne tient l'autre bout).
    pub fn lire(&self, tampon: &mut [u8], delai_ms: u64) -> Resultat<usize> {
        resultat(appel4(RECEVOIR, u64::from(self.0), tampon.as_mut_ptr() as u64, tampon.len() as u64, delai_ms)).map(|n| n as usize)
    }

    /// Des touches (octets, séquences).
    pub fn taper(&self, d: &[u8]) -> Resultat<()> {
        resultat(appel3(ENVOYER, u64::from(self.0), d.as_ptr() as u64, d.len() as u64)).map(|_| ())
    }

    /// Sa taille a changé (le programme reçoit SIGWINCH).
    pub fn regler(&self, colonnes: usize, lignes: usize) -> Resultat<()> {
        resultat(appel4(TERMINAL, terminal::REGLER, u64::from(self.0), colonnes as u64, lignes as u64)).map(|_| ())
    }

    /// La version de l'historique de la coquille : elle avance quand la coquille l'écrit.
    pub fn version_histoire(&self) -> u32 {
        resultat(appel4(TERMINAL, terminal::HISTOIRE_LIRE, u64::from(self.0), self as *const _ as u64, 0)).map_or(0, |r| (r >> 32) as u32)
    }

    /// L'historique de la coquille (son fichier `/dev/histoire`, une commande par ligne) et sa version.
    pub fn histoire(&self) -> Resultat<(u32, Vec<u8>)> {
        let mut d = alloc::vec![0u8; terminal::HISTOIRE_MAX];
        let r = resultat(appel4(TERMINAL, terminal::HISTOIRE_LIRE, u64::from(self.0), d.as_mut_ptr() as u64, d.len() as u64))?;
        d.truncate((r & 0xFFFF_FFFF) as usize);
        Ok(((r >> 32) as u32, d))
    }

    /// L'historique que la coquille trouvera (à donner avant de la lancer).
    pub fn poser_histoire(&self, d: &[u8]) -> Resultat<()> {
        resultat(appel4(TERMINAL, terminal::HISTOIRE_POSER, u64::from(self.0), d.as_ptr() as u64, d.len() as u64)).map(|_| ())
    }

    pub fn fermer(self) {
        fermer(self.0);
    }
}

/// Ferme l'objet donné au programme (il en a sa copie).
pub fn fermer(objet: u32) {
    appel1(FERMER, u64::from(objet));
}

// --- L'émulateur -----------------------------------------------------------------------------------------------

#[derive(PartialEq)]
enum Echappement {
    Non,
    Esc,
    Csi,
    /// Une commande du système (titre…) : oubliée jusqu'à sa fin (BEL, ou ESC \).
    Osc,
    /// Choix d'un jeu de caractères : un octet suit (`true` : c'est G0).
    Jeu(bool),
}

/// La couleur du terminal (texte ou fond selon la place).
const DEFAUT: u32 = u32::MAX;
const GRAS: u8 = 1;
const INVERSE: u8 = 2;
const SOULIGNE: u8 = 4;

/// Une case : son caractère, sa couleur, son fond (`0x00RRVVBB`, ou celle du terminal), son style.
#[derive(Clone, Copy, PartialEq)]
pub struct Case {
    pub c: char,
    texte: u32,
    fond: u32,
    style: u8,
}

const VIDE: Case = Case { c: ' ', texte: DEFAUT, fond: DEFAUT, style: 0 };

/// Les seize couleurs.
const COULEURS: [u32; 16] = [
    0x1B1F23, 0xC8504A, 0x5FAF5F, 0xC8A24A, 0x5A86C8, 0xA86CB8, 0x4FA8A8, 0xC8CCC8, 0x6A7278, 0xF07A70, 0x8FDC84, 0xF0D070, 0x86B4F0,
    0xD498E4, 0x7CDCD8, 0xFFFFFF,
];

/// Une couleur de la palette de 256 (16, puis un cube 6 × 6 × 6, puis des gris).
fn palette(n: usize) -> u32 {
    match n {
        0..=15 => COULEURS[n],
        16..=231 => {
            let n = n - 16;
            let v = |k: usize| if k == 0 { 0 } else { 55 + 40 * k as u32 };
            v(n / 36) << 16 | v(n / 6 % 6) << 8 | v(n % 6)
        }
        _ => (8 + 10 * (n.min(255) as u32 - 232)) * 0x01_01_01,
    }
}

/// Un terminal : `colonnes` × `lignes` cases.
pub struct Terminal {
    pub colonnes: usize,
    pub lignes: usize,
    pub cases: Vec<Case>,
    pub x: usize,
    pub y: usize,
    /// Style des prochains caractères (son `c` ne sert pas).
    style: Case,
    /// La zone qui défile : première et dernière ligne.
    zone: (usize, usize),
    garde: (usize, usize, Case),
    /// L'écran ordinaire, gardé pendant qu'un programme plein écran se sert de l'autre.
    ordinaire: Option<(Vec<Case>, usize, usize)>,
    pub curseur: bool,
    fleches_application: bool,
    retour_ligne: bool,
    /// Jeux G0 et G1 de traits (`ESC ( 0`), et lequel sert.
    traits: [bool; 2],
    jeu: usize,
    echappement: Echappement,
    prive: bool,
    parametres: String,
    utf8: Vec<u8>,
    /// Le dernier caractère posé (répété par `CSI b`).
    dernier: char,
    /// Ce que le terminal répond au programme (position du curseur, identité) : à lui envoyer comme des touches.
    pub reponses: Vec<u8>,
    /// La ligne en cours, telle qu'écrite (pour les essais : invite et réponses).
    pub ligne: String,
    /// Les lignes finies depuis la dernière fois qu'on les a prises (au plus 1000).
    pub finies: Vec<String>,
}

impl Terminal {
    pub fn new(colonnes: usize, lignes: usize) -> Terminal {
        Terminal {
            colonnes,
            lignes,
            cases: crate::vec![VIDE; colonnes * lignes],
            x: 0,
            y: 0,
            style: VIDE,
            zone: (0, lignes - 1),
            garde: (0, 0, VIDE),
            ordinaire: None,
            curseur: true,
            fleches_application: false,
            retour_ligne: true,
            traits: [false; 2],
            jeu: 0,
            echappement: Echappement::Non,
            prive: false,
            parametres: String::new(),
            utf8: Vec::new(),
            dernier: ' ',
            reponses: Vec::new(),
            ligne: String::new(),
            finies: Vec::new(),
        }
    }

    /// Le texte d'une ligne de l'écran, sans les espaces de la fin.
    pub fn texte_ligne(&self, y: usize) -> String {
        let l: String = self.cases[y * self.colonnes..(y + 1) * self.colonnes].iter().map(|c| c.c).collect();
        String::from(l.trim_end())
    }

    /// Une case effacée garde le fond courant.
    fn blanc(&self) -> Case {
        Case { fond: self.style.fond, ..VIDE }
    }

    fn effacer(&mut self, de: usize, a: usize) {
        let n = self.cases.len();
        let b = self.blanc();
        self.cases[de.min(n)..a.min(n)].fill(b);
    }

    /// Fait monter de `n` les lignes `haut..=bas` (des lignes vides entrent en bas).
    fn monter(&mut self, haut: usize, bas: usize, n: usize) {
        let c = self.colonnes;
        let n = n.min(bas + 1 - haut);
        self.cases.copy_within((haut + n) * c..(bas + 1) * c, haut * c);
        self.effacer((bas + 1 - n) * c, (bas + 1) * c);
    }

    /// Fait descendre de `n` les lignes `haut..=bas` (des lignes vides entrent en haut).
    fn baisser(&mut self, haut: usize, bas: usize, n: usize) {
        let c = self.colonnes;
        let n = n.min(bas + 1 - haut);
        self.cases.copy_within(haut * c..(bas + 1 - n) * c, (haut + n) * c);
        self.effacer(haut * c, (haut + n) * c);
    }

    fn descendre(&mut self) {
        if self.y == self.zone.1 {
            self.monter(self.zone.0, self.zone.1, 1);
        } else if self.y + 1 < self.lignes {
            self.y += 1;
        }
    }

    fn poser(&mut self, c: char) {
        if self.x >= self.colonnes {
            if self.retour_ligne {
                self.x = 0;
                self.descendre();
            } else {
                self.x = self.colonnes - 1;
            }
        }
        let c = if self.traits[self.jeu] { trait_dec(c) } else { c };
        self.cases[self.y * self.colonnes + self.x] = Case { c, ..self.style };
        self.x += 1;
        self.dernier = c;
        if self.ligne.len() < 400 {
            self.ligne.push(c);
        }
    }

    /// Couleurs et styles (`CSI … m`).
    fn styler(&mut self, p: &[usize]) {
        let mut i = 0;
        while i < p.len() {
            let etendue = |i: &mut usize| match (p.get(*i + 1), p.get(*i + 2)) {
                (Some(5), Some(&n)) => {
                    *i += 2;
                    palette(n.min(255))
                }
                (Some(2), _) if *i + 4 < p.len() => {
                    let v = |k: usize| p[*i + k].min(255) as u32;
                    let c = v(2) << 16 | v(3) << 8 | v(4);
                    *i += 4;
                    c
                }
                _ => DEFAUT,
            };
            match p[i] {
                0 => self.style = VIDE,
                1 => self.style.style |= GRAS,
                4 => self.style.style |= SOULIGNE,
                7 => self.style.style |= INVERSE,
                22 => self.style.style &= !GRAS,
                24 => self.style.style &= !SOULIGNE,
                27 => self.style.style &= !INVERSE,
                n @ 30..=37 => self.style.texte = COULEURS[n - 30],
                38 => self.style.texte = etendue(&mut i),
                39 => self.style.texte = DEFAUT,
                n @ 40..=47 => self.style.fond = COULEURS[n - 40],
                48 => self.style.fond = etendue(&mut i),
                49 => self.style.fond = DEFAUT,
                n @ 90..=97 => self.style.texte = COULEURS[n - 82],
                n @ 100..=107 => self.style.fond = COULEURS[n - 92],
                _ => {}
            }
            i += 1;
        }
    }

    /// Un mode privé (`CSI ? n h` et `l`).
    fn regler(&mut self, mode: usize, oui: bool) {
        match mode {
            1 => self.fleches_application = oui,
            7 => self.retour_ligne = oui,
            25 => self.curseur = oui,
            47 | 1047 | 1049 => {
                if oui && self.ordinaire.is_none() {
                    let vide = crate::vec![VIDE; self.colonnes * self.lignes];
                    self.ordinaire = Some((core::mem::replace(&mut self.cases, vide), self.x, self.y));
                } else if !oui && let Some((cases, x, y)) = self.ordinaire.take() {
                    (self.cases, self.x, self.y) = (cases, x, y);
                    self.zone = (0, self.lignes - 1);
                }
            }
            _ => {}
        }
    }

    fn sequence(&mut self, fin: char) {
        let p: Vec<usize> = self.parametres.split([';', ':']).map(|x| x.parse().unwrap_or(0)).collect();
        let premier = p[0];
        let n = premier.max(1);
        let (c, dernier_x) = (self.colonnes, self.colonnes - 1);
        if self.prive {
            if matches!(fin, 'h' | 'l') {
                for &m in &p {
                    self.regler(m, fin == 'h');
                }
            }
            return;
        }
        // Le curseur « au-delà » de la dernière colonne y est, pour toute séquence.
        let x = self.x.min(dernier_x);
        let debut = self.y * c;
        let ici = debut + x;
        if !matches!(fin, 'm' | 'n' | 'c') {
            self.x = x;
        }
        match fin {
            'A' => self.y = self.y.saturating_sub(n),
            'B' | 'e' => self.y = (self.y + n).min(self.lignes - 1),
            'C' | 'a' => self.x = (x + n).min(dernier_x),
            'D' => self.x = x.saturating_sub(n),
            'E' => (self.x, self.y) = (0, (self.y + n).min(self.lignes - 1)),
            'F' => (self.x, self.y) = (0, self.y.saturating_sub(n)),
            'G' | '`' => self.x = (n - 1).min(dernier_x),
            'd' => self.y = (n - 1).min(self.lignes - 1),
            'H' | 'f' => {
                self.y = (n - 1).min(self.lignes - 1);
                self.x = (p.get(1).copied().unwrap_or(1).max(1) - 1).min(dernier_x);
            }
            'J' => match premier {
                0 => self.effacer(ici, c * self.lignes),
                1 => self.effacer(0, ici + 1),
                _ => self.effacer(0, c * self.lignes),
            },
            'K' => match premier {
                0 => self.effacer(ici, debut + c),
                1 => self.effacer(debut, ici + 1),
                _ => self.effacer(debut, debut + c),
            },
            'X' => self.effacer(ici, (ici + n).min(debut + c)),
            '@' => {
                let n = n.min(c - x);
                self.cases.copy_within(ici..debut + c - n, ici + n);
                self.effacer(ici, ici + n);
            }
            'P' => {
                let n = n.min(c - x);
                self.cases.copy_within(ici + n..debut + c, ici);
                self.effacer(debut + c - n, debut + c);
            }
            'L' | 'M' if (self.zone.0..=self.zone.1).contains(&self.y) => {
                if fin == 'L' { self.baisser(self.y, self.zone.1, n) } else { self.monter(self.y, self.zone.1, n) }
                self.x = 0;
            }
            'S' => self.monter(self.zone.0, self.zone.1, n),
            'T' => self.baisser(self.zone.0, self.zone.1, n),
            'b' => {
                for _ in 0..n.min(c * self.lignes) {
                    let d = self.dernier;
                    self.poser(d);
                }
            }
            'm' => self.styler(&p),
            'r' => {
                let bas = p.get(1).copied().filter(|&b| b > 0).unwrap_or(self.lignes).min(self.lignes) - 1;
                if n - 1 < bas {
                    self.zone = (n - 1, bas);
                    (self.x, self.y) = (0, 0);
                }
            }
            's' => self.garde = (self.x, self.y, self.style),
            'u' => (self.x, self.y, self.style) = self.garde,
            'n' if premier == 6 => {
                let r = alloc::format!("\x1B[{};{}R", self.y + 1, x + 1);
                self.reponses.extend(r.as_bytes());
            }
            'n' if premier == 5 => self.reponses.extend(b"\x1B[0n"),
            'c' => self.reponses.extend(b"\x1B[?1;2c"),
            _ => {}
        }
    }

    /// La suite d'un ESC.
    fn echapper(&mut self, c: char) {
        self.echappement = Echappement::Non;
        match c {
            '[' => {
                self.echappement = Echappement::Csi;
                self.parametres.clear();
                self.prive = false;
            }
            ']' | 'P' | '_' | '^' => self.echappement = Echappement::Osc,
            '(' | ')' => self.echappement = Echappement::Jeu(c == '('),
            '7' => self.garde = (self.x, self.y, self.style),
            '8' => (self.x, self.y, self.style) = self.garde,
            'D' => self.descendre(),
            'E' => {
                self.x = 0;
                self.descendre();
            }
            'M' => {
                if self.y == self.zone.0 {
                    self.baisser(self.zone.0, self.zone.1, 1);
                } else {
                    self.y = self.y.saturating_sub(1);
                }
            }
            'c' => *self = Terminal { finies: core::mem::take(&mut self.finies), ..Terminal::new(self.colonnes, self.lignes) },
            _ => {}
        }
    }

    fn caractere(&mut self, c: char) {
        match self.echappement {
            Echappement::Esc => return self.echapper(c),
            Echappement::Csi if c as u32 >= 32 => {
                if c.is_ascii_digit() || c == ';' || c == ':' {
                    if self.parametres.len() < 64 {
                        self.parametres.push(c);
                    }
                } else if matches!(c, '?' | '>' | '=' | '<') {
                    self.prive = true;
                } else if c >= '@' {
                    self.echappement = Echappement::Non;
                    self.sequence(c);
                }
                return;
            }
            Echappement::Osc => {
                match c {
                    '\x07' => self.echappement = Echappement::Non,
                    '\x1B' => self.echappement = Echappement::Esc,
                    _ => {}
                }
                return;
            }
            Echappement::Jeu(g0) => {
                self.traits[usize::from(!g0)] = c == '0';
                self.echappement = Echappement::Non;
                return;
            }
            _ => {}
        }
        match c {
            '\x1B' => self.echappement = Echappement::Esc,
            '\r' => self.x = 0,
            '\n' | '\x0B' | '\x0C' => {
                self.descendre();
                if self.finies.len() < 1000 {
                    self.finies.push(core::mem::take(&mut self.ligne));
                }
                self.ligne.clear();
            }
            '\x08' => {
                self.x = self.x.min(self.colonnes).saturating_sub(1);
                self.ligne.pop();
            }
            '\t' => {
                let x = (self.x / 8 * 8 + 8).min(self.colonnes - 1);
                for _ in self.x..x {
                    self.ligne.push(' ');
                }
                self.x = x.max(self.x);
            }
            '\x0E' => self.jeu = 1,
            '\x0F' => self.jeu = 0,
            c if (c as u32) < 32 || c == '\x7F' => {}
            c => self.poser(c),
        }
    }

    /// Reçoit des octets (UTF-8, séquences ANSI).
    pub fn recevoir(&mut self, d: &[u8]) {
        for &b in d {
            if b < 0x80 {
                if !self.utf8.is_empty() {
                    self.utf8.clear();
                    self.caractere('?');
                }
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

    pub fn ecrire(&mut self, s: &str) {
        self.recevoir(s.as_bytes());
    }

    /// Les octets qu'envoie une touche (`None` : rien), comme le clavier de xterm.
    pub fn octets_touche(&self, x: &Entree) -> Option<Vec<u8>> {
        if x.genre != ecran::ENTREE_TOUCHE || x.appuyee == 0 {
            return None;
        }
        let fleche = |c: u8| Vec::from([0x1B, if self.fleches_application { b'O' } else { b'[' }, c]);
        Some(match x.usage {
            touches::ENTREE | touches::ENTREE_PAVE => Vec::from(*b"\r"),
            touches::EFFACER => Vec::from(*b"\x7F"),
            touches::TAB => Vec::from(*b"\t"),
            touches::ECHAP => Vec::from(*b"\x1B"),
            touches::HAUT => fleche(b'A'),
            touches::BAS => fleche(b'B'),
            touches::DROITE => fleche(b'C'),
            touches::GAUCHE => fleche(b'D'),
            touches::DEBUT => fleche(b'H'),
            touches::FIN => fleche(b'F'),
            touches::INSERER => Vec::from(*b"\x1B[2~"),
            touches::SUPPRIMER => Vec::from(*b"\x1B[3~"),
            touches::PAGE_HAUT => Vec::from(*b"\x1B[5~"),
            touches::PAGE_BAS => Vec::from(*b"\x1B[6~"),
            u @ 0x3A..=0x3D => Vec::from([0x1B, b'O', b'P' + (u - 0x3A) as u8]),
            u @ 0x3E..=0x45 => {
                let n = [15, 17, 18, 19, 20, 21, 23, 24][(u - 0x3E) as usize];
                alloc::format!("\x1B[{n}~").into_bytes()
            }
            _ => {
                let c = char::from_u32(x.caractere).filter(|&c| c != '\0')?;
                let mut b = [0u8; 4];
                Vec::from(c.encode_utf8(&mut b).as_bytes())
            }
        })
    }

    /// Dessine les cases à partir de (x, y) (6 × 9 points par case), `couleur` pour le texte ordinaire ; le
    /// curseur (un pavé) s'il est demandé et que le programme ne l'a pas caché.
    pub fn dessiner(&self, e: &mut Ecran, x0: i32, y0: i32, couleur: u32, curseur: bool) {
        let coin = y0.max(0) as usize * e.largeur + x0.max(0) as usize;
        let fond_ecran = e.pixels()[coin];
        for y in 0..self.lignes {
            for x in 0..self.colonnes {
                let k = self.cases[y * self.colonnes + x];
                let mut texte = if k.texte == DEFAUT { couleur } else { k.texte };
                let mut fond = if k.fond == DEFAUT { fond_ecran } else { k.fond };
                if k.style & GRAS != 0
                    && let Some(i) = COULEURS[..8].iter().position(|&c| c == k.texte)
                {
                    texte = COULEURS[i + 8];
                }
                let ici = curseur && self.curseur && y == self.y && x == self.x.min(self.colonnes - 1);
                if (k.style & INVERSE != 0) != ici {
                    (texte, fond) = (fond, texte);
                }
                let (px, py) = (x0 + x as i32 * 6, y0 + y as i32 * 9);
                if fond != fond_ecran {
                    e.rectangle(px, py - 1, 6, 9, fond);
                }
                if k.c != ' ' {
                    dessiner_case(e, px, py, k.c, texte);
                }
                if k.style & SOULIGNE != 0 {
                    e.rectangle(px, py + 7, 6, 1, texte);
                }
            }
        }
    }
}

/// Un caractère du jeu de traits des terminaux DEC (`ESC ( 0`).
fn trait_dec(c: char) -> char {
    match c {
        'j' => '┘',
        'k' => '┐',
        'l' => '┌',
        'm' => '└',
        'n' => '┼',
        'q' => '─',
        't' => '├',
        'u' => '┤',
        'v' => '┴',
        'w' => '┬',
        'x' => '│',
        'a' => '▒',
        '`' => '◆',
        '~' => '·',
        c => c,
    }
}

// --- La police du terminal ---------------------------------------------------------------------------------------
// Celle du système n'a que des capitales, et pas tous les signes : un terminal a besoin des deux casses. Ces
// glyphes de 5 × 8 ont été dessinés pour le projet (la huitième ligne : jambages).

const fn g(lignes: [&str; 8]) -> [u8; 8] {
    let mut r = [0u8; 8];
    let mut i = 0;
    while i < 8 {
        let l = lignes[i].as_bytes();
        assert!(l.len() == 5);
        let mut j = 0;
        while j < 5 {
            if l[j] == b'#' {
                r[i] |= 1 << (4 - j);
            }
            j += 1;
        }
        i += 1;
    }
    r
}

/// De « [ » (91) à « ~ » (126).
static GLYPHES: [[u8; 8]; 36] = [
    g([".###.", ".#...", ".#...", ".#...", ".#...", ".#...", ".###.", "....."]), // [
    g(["#....", "#....", ".#...", "..#..", "...#.", "....#", "....#", "....."]), // \
    g([".###.", "...#.", "...#.", "...#.", "...#.", "...#.", ".###.", "....."]), // ]
    g(["..#..", ".#.#.", "#...#", ".....", ".....", ".....", ".....", "....."]), // ^
    g([".....", ".....", ".....", ".....", ".....", ".....", ".....", "#####"]), // _
    g([".#...", "..#..", ".....", ".....", ".....", ".....", ".....", "....."]), // `
    g([".....", ".....", ".###.", "....#", ".####", "#...#", ".####", "....."]), // a
    g(["#....", "#....", "####.", "#...#", "#...#", "#...#", "####.", "....."]), // b
    g([".....", ".....", ".####", "#....", "#....", "#....", ".####", "....."]), // c
    g(["....#", "....#", ".####", "#...#", "#...#", "#...#", ".####", "....."]), // d
    g([".....", ".....", ".###.", "#...#", "#####", "#....", ".###.", "....."]), // e
    g(["..##.", ".#...", "####.", ".#...", ".#...", ".#...", ".#...", "....."]), // f
    g([".....", ".....", ".####", "#...#", "#...#", ".####", "....#", ".###."]), // g
    g(["#....", "#....", "####.", "#...#", "#...#", "#...#", "#...#", "....."]), // h
    g(["..#..", ".....", ".##..", "..#..", "..#..", "..#..", ".###.", "....."]), // i
    g(["...#.", ".....", "..##.", "...#.", "...#.", "...#.", "#..#.", ".##.."]), // j
    g(["#....", "#....", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "....."]), // k
    g([".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.", "....."]), // l
    g([".....", ".....", "##.#.", "#.#.#", "#.#.#", "#.#.#", "#.#.#", "....."]), // m
    g([".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#", "....."]), // n
    g([".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###.", "....."]), // o
    g([".....", ".....", "####.", "#...#", "#...#", "####.", "#....", "#...."]), // p
    g([".....", ".....", ".####", "#...#", "#...#", ".####", "....#", "....#"]), // q
    g([".....", ".....", "#.##.", "##...", "#....", "#....", "#....", "....."]), // r
    g([".....", ".....", ".####", "#....", ".###.", "....#", "####.", "....."]), // s
    g([".#...", ".#...", "####.", ".#...", ".#...", ".#...", "..##.", "....."]), // t
    g([".....", ".....", "#...#", "#...#", "#...#", "#...#", ".####", "....."]), // u
    g([".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#..", "....."]), // v
    g([".....", ".....", "#...#", "#.#.#", "#.#.#", "#.#.#", ".#.#.", "....."]), // w
    g([".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "....."]), // x
    g([".....", ".....", "#...#", "#...#", "#...#", ".####", "....#", ".###."]), // y
    g([".....", ".....", "#####", "...#.", "..#..", ".#...", "#####", "....."]), // z
    g(["...##", "..#..", "..#..", ".#...", "..#..", "..#..", "...##", "....."]), // {
    g(["..#..", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."]), // |
    g(["##...", "..#..", "..#..", "...#.", "..#..", "..#..", "##...", "....."]), // }
    g([".....", ".....", ".#..#", "#.##.", ".....", ".....", ".....", "....."]), // ~
];

/// Une minuscule accentuée : sa lettre et l'accent (les deux premières lignes), ou la cédille.
fn accentuee(c: char) -> Option<(char, [u8; 2])> {
    const AIGU: [u8; 2] = [0b00010, 0b00100];
    const GRAVE: [u8; 2] = [0b01000, 0b00100];
    const CIRCONFLEXE: [u8; 2] = [0b00100, 0b01010];
    const TREMA: [u8; 2] = [0b01010, 0];
    Some(match c {
        'á' => ('a', AIGU),
        'é' => ('e', AIGU),
        'í' => ('i', AIGU),
        'ó' => ('o', AIGU),
        'ú' => ('u', AIGU),
        'à' => ('a', GRAVE),
        'è' => ('e', GRAVE),
        'ù' => ('u', GRAVE),
        'â' => ('a', CIRCONFLEXE),
        'ê' => ('e', CIRCONFLEXE),
        'î' => ('i', CIRCONFLEXE),
        'ô' => ('o', CIRCONFLEXE),
        'û' => ('u', CIRCONFLEXE),
        'ä' => ('a', TREMA),
        'ë' => ('e', TREMA),
        'ï' => ('i', TREMA),
        'ö' => ('o', TREMA),
        'ü' => ('u', TREMA),
        _ => return None,
    })
}

/// Les quatre branches (haut, droite, bas, gauche) d'un caractère de cadre.
fn branches(c: char) -> Option<[bool; 4]> {
    let b = match c {
        '─' | '━' | '═' => 0b0101,
        '│' | '┃' | '║' => 0b1010,
        '┌' | '╭' | '╔' => 0b0110,
        '┐' | '╮' | '╗' => 0b0011,
        '└' | '╰' | '╚' => 0b1100,
        '┘' | '╯' | '╝' => 0b1001,
        '├' | '╠' => 0b1110,
        '┤' | '╣' => 0b1011,
        '┬' | '╦' => 0b0111,
        '┴' | '╩' => 0b1101,
        '┼' | '╬' => 0b1111,
        _ => return None,
    };
    Some([b & 8 != 0, b & 4 != 0, b & 2 != 0, b & 1 != 0])
}

/// Un caractère dans sa case de 6 × 9 (la première ligne de la case est au-dessus de `y`).
fn dessiner_case(e: &mut Ecran, x: i32, y: i32, c: char, couleur: u32) {
    if let Some([haut, droite, bas, gauche]) = branches(c) {
        let mut t = |oui: bool, dx, dy, l, h| {
            if oui {
                e.rectangle(x + dx, y + dy, l, h, couleur);
            }
        };
        t(haut, 2, -1, 1, 5);
        t(droite, 2, 3, 4, 1);
        t(bas, 2, 3, 1, 5);
        t(gauche, 0, 3, 3, 1);
        return;
    }
    let trame = match c {
        '█' => 1,
        '▓' | '▒' | '░' => 2,
        _ => 0,
    };
    if trame != 0 {
        for dy in -1..8 {
            for dx in 0..6 {
                if trame == 1 || (dx + dy) & 1 == 0 {
                    e.point(x + dx, y + dy, couleur);
                }
            }
        }
        return;
    }
    let petit = |c: char| GLYPHES[c as usize - 91];
    let dessin = match c {
        '['..='~' => petit(c),
        '·' => [0, 0, 0, 0b00100, 0, 0, 0, 0],
        '…' => [0, 0, 0, 0, 0, 0, 0b10101, 0],
        'ç' => {
            let mut d = petit('c');
            d[7] = 0b00100;
            d
        }
        _ => match accentuee(c) {
            Some((l, accent)) => {
                let mut d = petit(l);
                d[0] = accent[0];
                d[1] = accent[1];
                d
            }
            None => {
                let mut b = [0u8; 4];
                e.texte(x, y, c.encode_utf8(&mut b), 1, couleur);
                return;
            }
        },
    };
    for (ligne, bits) in dessin.iter().enumerate() {
        for col in 0..5 {
            if bits & (1 << (4 - col)) != 0 {
                e.point(x + col, y + ligne as i32, couleur);
            }
        }
    }
}
