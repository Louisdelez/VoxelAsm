//! La console : un interpréteur de commandes sur une machine du monde. Elle travaille sur les documents du
//! coffre posé contre elle (liste, lecture, écriture), calcule, donne l'heure, liste et lance les programmes.

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::documents::{self, Fiche};
use voxel::ecran::{self, ENTREE_TOUCHE, Ecran, touches};
use voxel::{String, ToString, Vec, calcul, fichier, format, println, processus, temps};

voxel::principal!(principal);

const L: usize = 384;
const H: usize = 240;
const FOND: u32 = 0x10161A;
const TEXTE: u32 = 0xC8F0C8;
const INVITE: u32 = 0x7CF07C;
const ERREUR: u32 = 0xF08A7A;
const COLONNES: usize = (L - 8) / 6;
const LIGNES: usize = (H - 24) / 9;
const PROGRAMMES: &str = "\\VOXELASM\\PROGRAMMES";

struct Console {
    e: Ecran,
    /// Lignes affichées (texte, couleur).
    lignes: Vec<(String, u32)>,
    saisie: String,
    historique: Vec<String>,
    /// Place dans l'historique pendant qu'on le remonte.
    rappel: Option<usize>,
    /// La dernière liste du coffre (pour désigner un document par son numéro).
    fiches: Vec<Fiche>,
}

fn principal() -> i32 {
    let e = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("pas d'écran : {}", x);
            return 1;
        }
    };
    let mut c = Console { e, lignes: Vec::new(), saisie: String::new(), historique: Vec::new(), rappel: None, fiches: Vec::new() };
    c.dire("Console du monde. Tapez AIDE.", TEXTE);
    match documents::liste() {
        Ok(v) => {
            println!("console prete, {} document(s) dans le coffre", v.len());
            c.dire(&format!("{} document(s) dans le coffre voisin.", v.len()), TEXTE);
            c.fiches = v;
        }
        Err(x) => {
            println!("console prete, coffre : {}", x);
            c.dire(&format!("Coffre : {}", x), ERREUR);
        }
    }
    c.dessiner();
    let mut seconde = u64::MAX;
    loop {
        if let Some(x) = ecran::entree(250) {
            c.entree(x);
            while let Some(x) = ecran::entree(0) {
                c.entree(x);
            }
            c.dessiner();
        }
        let s = temps::ns() / 500_000_000;
        if s != seconde {
            seconde = s;
            c.dessiner();
        }
    }
}

impl Console {
    /// Ajoute du texte (coupé à la largeur).
    fn dire(&mut self, texte: &str, couleur: u32) {
        for l in texte.split('\n') {
            let mut reste: Vec<char> = l.chars().collect();
            loop {
                let n = reste.len().min(COLONNES);
                self.lignes.push((reste[..n].iter().collect(), couleur));
                reste.drain(..n);
                if reste.is_empty() {
                    break;
                }
            }
        }
        let trop = self.lignes.len().saturating_sub(500);
        self.lignes.drain(..trop);
    }

    fn entree(&mut self, x: Entree) {
        if x.genre != ENTREE_TOUCHE || x.appuyee == 0 {
            return;
        }
        match x.usage {
            touches::ENTREE | touches::ENTREE_PAVE => {
                let ligne = core::mem::take(&mut self.saisie);
                self.dire(&format!("> {}", ligne), INVITE);
                if !ligne.trim().is_empty() {
                    if self.historique.last() != Some(&ligne) {
                        self.historique.push(ligne.clone());
                    }
                    self.executer(ligne.trim());
                }
                self.rappel = None;
            }
            touches::EFFACER => {
                self.saisie.pop();
            }
            touches::HAUT | touches::BAS => {
                if self.historique.is_empty() {
                    return;
                }
                let n = self.historique.len();
                let k = match (self.rappel, x.usage == touches::HAUT) {
                    (None, true) => Some(n - 1),
                    (None, false) => None,
                    (Some(k), true) => Some(k.saturating_sub(1)),
                    (Some(k), false) => (k + 1 < n).then_some(k + 1),
                };
                self.rappel = k;
                self.saisie = k.map(|k| self.historique[k].clone()).unwrap_or_default();
            }
            _ => {
                if let Some(c) = char::from_u32(x.caractere).filter(|c| !c.is_control())
                    && self.saisie.chars().count() < 200
                {
                    self.saisie.push(c);
                }
            }
        }
    }

    /// Un document désigné par son numéro dans la dernière liste, ou par le début de son nom.
    fn designer(&mut self, qui: &str) -> Option<Fiche> {
        if let Ok(v) = documents::liste() {
            self.fiches = v;
        }
        if let Ok(k) = qui.parse::<usize>() {
            return self.fiches.get(k.wrapping_sub(1)).cloned();
        }
        let q = qui.to_lowercase();
        self.fiches.iter().find(|f| f.nom.to_lowercase() == q).or_else(|| self.fiches.iter().find(|f| f.nom.to_lowercase().starts_with(&q))).cloned()
    }

    fn executer(&mut self, ligne: &str) {
        let (cmd, reste) = ligne.split_once(' ').map_or((ligne, ""), |(a, b)| (a, b.trim()));
        let cmd = cmd.to_lowercase();
        println!("commande : {}", ligne);
        match cmd.as_str() {
            "aide" | "?" => self.dire(
                "LISTE : documents du coffre\nLIRE n : montre un carnet\nECRIRE nom texte : nouveau carnet\n\
                 AJOUTER n texte : ajoute une ligne\nCALC 1+2*3 : calcule\nHEURE, PROGRAMMES, LANCER nom\n\
                 COURANT : le circuit ; COURANT 1 / 0 : alimente les voisins\n\
                 RESEAU : la carte ; NOM machine.exemple : son adresse ; PING adresse\n\
                 TELECHARGER url : range la page dans le coffre\nEFFACER : vide l'ecran",
                TEXTE,
            ),
            "liste" | "ls" => match documents::liste() {
                Ok(v) => {
                    if v.is_empty() {
                        self.dire("Le coffre est vide.", TEXTE);
                    }
                    for (k, f) in v.iter().enumerate() {
                        let t = format!("{:>2} {:<28} {:<8} {}", k + 1, f.nom, documents::nom_genre(f.genre), taille(f.taille));
                        self.dire(&t, TEXTE);
                    }
                    println!("liste : {} document(s)", v.len());
                    self.fiches = v;
                }
                Err(x) => self.dire(&format!("Coffre : {}", x), ERREUR),
            },
            "lire" | "cat" => match self.designer(reste) {
                Some(f) if f.genre == documents::CARNET => match documents::lire_tout(f.id, f.taille) {
                    Ok(d) => {
                        let t = String::from_utf8_lossy(&d).into_owned();
                        println!("lire : {} ({} octets)", f.nom, d.len());
                        self.dire(&t, TEXTE);
                    }
                    Err(x) => self.dire(&format!("Illisible : {}", x), ERREUR),
                },
                Some(f) => self.dire(&format!("{} est un(e) {} : pas du texte.", f.nom, documents::nom_genre(f.genre)), ERREUR),
                None => self.dire("Quel document ? (LISTE donne les numeros)", ERREUR),
            },
            "ecrire" => {
                let (nom, texte) = reste.split_once(' ').unwrap_or((reste, ""));
                if nom.is_empty() {
                    self.dire("ECRIRE nom texte", ERREUR);
                    return;
                }
                let nom = if nom.contains('.') { nom.to_string() } else { format!("{}.txt", nom) };
                match documents::ecrire(0, &nom, texte.as_bytes()) {
                    Ok(id) => {
                        println!("ecrire : {} (document {})", nom, id);
                        self.dire(&format!("{} range dans le coffre.", nom), TEXTE);
                    }
                    Err(x) => self.dire(&format!("Pas ecrit : {}", x), ERREUR),
                }
            }
            "ajouter" => {
                let (qui, texte) = reste.split_once(' ').unwrap_or((reste, ""));
                match self.designer(qui) {
                    Some(f) if f.genre == documents::CARNET => {
                        let mut d = documents::lire_tout(f.id, f.taille).unwrap_or_default();
                        if !d.is_empty() && d.last() != Some(&b'\n') {
                            d.push(b'\n');
                        }
                        d.extend_from_slice(texte.as_bytes());
                        match documents::ecrire(f.id, "", &d) {
                            Ok(_) => self.dire(&format!("Ajoute a {}.", f.nom), TEXTE),
                            Err(x) => self.dire(&format!("Pas ecrit : {}", x), ERREUR),
                        }
                    }
                    _ => self.dire("Quel carnet ?", ERREUR),
                }
            }
            "calc" | "=" => self.calculer(reste),
            "heure" | "date" => {
                let d = temps::date();
                if d <= 0 {
                    self.dire("Heure inconnue.", ERREUR);
                } else {
                    let (a, m, j) = jour(d / 86400);
                    let s = d % 86400;
                    self.dire(&format!("{:02}/{:02}/{} {:02}:{:02}:{:02}", j, m, a, s / 3600, s / 60 % 60, s % 60), TEXTE);
                }
            }
            "programmes" => match fichier::dossier(PROGRAMMES) {
                Ok(v) => {
                    let noms: Vec<String> = v.into_iter().map(|l| l.split('\t').next().unwrap_or("").to_string()).collect();
                    self.dire(&noms.join("  "), TEXTE);
                }
                Err(x) => self.dire(&format!("Programmes : {}", x), ERREUR),
            },
            "lancer" => {
                let mut nom = reste.to_uppercase();
                if !nom.ends_with(".ELF") {
                    nom.push_str(".ELF");
                }
                let chemin = format!("{}\\{}", PROGRAMMES, nom);
                match processus::lancer(&chemin, "", voxel::contrat::DROIT_LIRE, &[]) {
                    Ok(pid) => self.dire(&format!("{} lance (processus {}).", nom, pid), TEXTE),
                    Err(x) => self.dire(&format!("Pas lance : {}", x), ERREUR),
                }
            }
            "courant" => {
                let r = match reste {
                    "" => voxel::circuit::etat().map(|(a, b)| format!("Circuit : entree {}, sortie {}.", u8::from(a), u8::from(b))),
                    "1" | "0" => voxel::circuit::sortie(reste == "1").map(|_| format!("Sortie : {}.", reste)),
                    _ => {
                        self.dire("COURANT, COURANT 1 ou COURANT 0", ERREUR);
                        return;
                    }
                };
                match r {
                    Ok(t) => self.dire(&t, TEXTE),
                    Err(x) => self.dire(&format!("Circuit : {}", x), ERREUR),
                }
            }
            "reseau" => match voxel::reseau::etat() {
                Ok(e) => {
                    let t = format!(
                        "Adresse {} ({}), passerelle {}, noms {}\nTrames : {} recues, {} emises, lien {}",
                        texte_ip(e.ip),
                        ["aucune", "DHCP", "lien local", "fixe"][usize::from(e.origine.min(3))],
                        texte_ip(e.passerelle),
                        texte_ip(e.dns),
                        e.recues,
                        e.emises,
                        if e.lien != 0 { "etabli" } else { "absent" }
                    );
                    println!("reseau : {}", t.replace('\n', " ; "));
                    self.dire(&t, TEXTE);
                }
                Err(x) => self.dire(&format!("Reseau : {}", x), ERREUR),
            },
            "nom" | "resoudre" => match voxel::reseau::resoudre(reste, 5000) {
                Ok(ip) => {
                    println!("nom : {} -> {}", reste, texte_ip(ip));
                    self.dire(&format!("{} : {}", reste, texte_ip(ip)), TEXTE);
                }
                Err(x) => self.dire(&format!("{} : {}", reste, x), ERREUR),
            },
            "ping" => match voxel::reseau::resoudre(reste, 5000).and_then(|ip| voxel::reseau::echo(ip, 2000).map(|ms| (ip, ms))) {
                Ok((ip, ms)) => {
                    println!("ping : {} en {} ms", texte_ip(ip), ms);
                    self.dire(&format!("Reponse de {} en {} ms.", texte_ip(ip), ms), TEXTE);
                }
                Err(x) => self.dire(&format!("{} : {}", reste, x), ERREUR),
            },
            "telecharger" | "wget" => self.telecharger(reste),
            "effacer" | "clear" => self.lignes.clear(),
            "echo" => self.dire(reste, TEXTE),
            _ if ligne.starts_with(|c: char| c.is_ascii_digit() || c == '(' || c == '-') => self.calculer(ligne),
            _ => self.dire(&format!("Commande inconnue : {} (AIDE)", cmd), ERREUR),
        }
    }

    fn telecharger(&mut self, url: &str) {
        self.dire(&format!("Telechargement de {}...", url), TEXTE);
        self.dessiner();
        let r = match voxel::http::obtenir(url) {
            Ok(r) if r.code == 200 => r,
            Ok(r) => return self.dire(&format!("Le serveur repond {}.", r.code), ERREUR),
            Err(x) => return self.dire(&x, ERREUR),
        };
        let nom = url.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty() && !n.contains(':')).unwrap_or("page.html");
        let nom = if nom.contains('.') { String::from(nom) } else { format!("{}.html", nom) };
        match documents::ecrire(0, &nom, &r.corps) {
            Ok(id) => {
                println!("telecharger : {} ({} octets, document {})", nom, r.corps.len(), id);
                self.dire(&format!("{} range dans le coffre ({}).", nom, taille(r.corps.len() as u64)), TEXTE);
            }
            Err(x) => self.dire(&format!("Pas range : {}", x), ERREUR),
        }
    }

    fn calculer(&mut self, expr: &str) {
        match calcul::evaluer(expr) {
            Ok(v) => {
                let r = calcul::ecrire(v);
                println!("calcul : {} = {}", expr, r);
                self.dire(&format!("= {}", r), INVITE);
            }
            Err(x) => self.dire(x, ERREUR),
        }
    }

    fn dessiner(&mut self) {
        let e = &mut self.e;
        e.cadre("CONSOLE", "AIDE : commandes   ECHAP : lacher", FOND, 0x2A3A30);
        let haut = 16;
        let visibles = LIGNES - 1;
        let debut = self.lignes.len().saturating_sub(visibles);
        for (k, (l, c)) in self.lignes[debut..].iter().enumerate() {
            e.texte(4, haut + k as i32 * 9, l, 1, *c);
        }
        let y = haut + (self.lignes.len() - debut) as i32 * 9;
        let saisie: String = {
            let n = self.saisie.chars().count();
            self.saisie.chars().skip(n.saturating_sub(COLONNES - 3)).collect()
        };
        let w = e.texte(4, y, &format!("> {}", saisie), 1, INVITE);
        if (temps::ns() / 500_000_000) % 2 == 0 {
            e.rectangle(4 + w, y, 5, 7, INVITE);
        }
        e.montrer();
    }
}

fn texte_ip(ip: [u8; 4]) -> String {
    voxel::reseau::texte_ip(ip)
}

fn taille(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{} o", n),
        n if n < 1 << 20 => format!("{} Kio", n >> 10),
        n => format!("{} Mio", n >> 20),
    }
}

/// Année, mois, jour d'un nombre de jours depuis 1970 (calendrier grégorien).
fn jour(j: i64) -> (i64, i64, i64) {
    let z = j + 719_468;
    let ere = z.div_euclid(146_097);
    let doe = z - ere * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + ere * 400 + i64::from(m <= 2), m, d)
}
