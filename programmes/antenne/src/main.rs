//! L'antenne : la machine qui relie le monde aux autres. Elle ouvre le monde aux visites d'amis (avec un code),
//! en visite d'autres, garde une boîte aux lettres (lettres et documents chiffrés, rangés dans le coffre
//! voisin), télécharge, et applique les mises à jour signées du système et des machines.

#![no_std]
#![no_main]

use chiffre::maj;
use voxel::antenne::{self, Lien, PORT_BOITE, PORT_VISITES};
use voxel::contrat::Entree;
use voxel::documents::{self, Fiche};
use voxel::ecran::{self, ENTREE_TOUCHE, Ecran, touches};
use voxel::reseau::{self, Ecouteur, Ip};
use voxel::{String, ToString, Vec, fichier, format, println, temps};

voxel::principal!(principal);

const L: usize = 384;
const H: usize = 240;
const FOND: u32 = 0x0E1418;
const TEXTE: u32 = 0xC8E4F0;
const INVITE: u32 = 0x7AD0E8;
const ERREUR: u32 = 0xF08A7A;
const BON: u32 = 0x9CE07A;
const COLONNES: usize = (L - 8) / 6;
/// Lignes du journal (sous l'état).
const LIGNES: usize = 13;
/// La clé publique des mises à jour (`tools/maj.py`, clé privée dans `cles/`).
const CLE_MAJ: &[u8; 32] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/maj.pub"));
/// Le code de la boîte aux lettres est gardé dans ce carnet du coffre.
const CARNET_BOITE: &str = "boite.txt";
/// Morceaux d'un document envoyé (le canal prend au plus 1 Mio par message).
const MORCEAU: usize = 256 * 1024;
const ENVOI_MAX: u64 = 64 << 20;

struct Antenne {
    e: Ecran,
    lignes: Vec<(String, u32)>,
    saisie: String,
    historique: Vec<String>,
    rappel: Option<usize>,
    /// L'état du monde (texte de l'antenne du monde) et ses voisins.
    etat: String,
    voisins: Vec<(Ip, u16, String)>,
    boite: Option<(Ecouteur, String)>,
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
    let mut a = Antenne {
        e,
        lignes: Vec::new(),
        saisie: String::new(),
        historique: Vec::new(),
        rappel: None,
        etat: String::new(),
        voisins: Vec::new(),
        boite: None,
        fiches: Vec::new(),
    };
    a.dire("Antenne. Tapez AIDE.", TEXTE);
    a.actualiser();
    // La boîte aux lettres se rouvre avec le code gardé dans le coffre.
    if let Some(code) = a.code_garde() {
        a.ouvrir_boite(&code, false);
    }
    println!("antenne prete : {}", a.etat.lines().next().unwrap_or(""));
    a.dessiner();
    let mut tic = 0u64;
    loop {
        if let Some(x) = ecran::entree(200) {
            a.entree(x);
            while let Some(x) = ecran::entree(0) {
                a.entree(x);
            }
            a.dessiner();
        }
        a.relever();
        let t = temps::ns() / 2_000_000_000;
        if t != tic {
            tic = t;
            a.actualiser();
            a.dessiner();
        }
    }
}

fn texte_ip(ip: Ip) -> String {
    reseau::texte_ip(ip)
}

fn lire_ip(t: &str) -> Option<Ip> {
    let mut r = [0u8; 4];
    let mut p = t.split('.');
    for o in &mut r {
        *o = p.next()?.parse().ok()?;
    }
    p.next().is_none().then_some(r)
}

fn taille(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{} o", n),
        n if n < 1 << 20 => format!("{} Kio", n >> 10),
        n => format!("{} Mio", n >> 20),
    }
}

fn texte16(d: &mut Vec<u8>, t: &str) {
    let t = &t.as_bytes()[..t.len().min(255)];
    d.extend_from_slice(&(t.len() as u16).to_le_bytes());
    d.extend_from_slice(t);
}

fn lire16(d: &[u8], i: &mut usize) -> Option<String> {
    let n = usize::from(u16::from_le_bytes(d.get(*i..*i + 2)?.try_into().ok()?));
    let t = String::from_utf8_lossy(d.get(*i + 2..*i + 2 + n)?).into_owned();
    *i += 2 + n;
    Some(t)
}

impl Antenne {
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
        let trop = self.lignes.len().saturating_sub(300);
        self.lignes.drain(..trop);
    }

    /// L'état de l'antenne du monde, et la liste des mondes voisins.
    fn actualiser(&mut self) {
        match antenne::etat() {
            Ok(t) => {
                self.voisins = t
                    .lines()
                    .filter_map(|l| {
                        let (ou, nom) = l.strip_prefix("voisin ")?.split_once(' ')?;
                        let (ip, port) = ou.split_once(':')?;
                        Some((lire_ip(ip)?, port.parse().ok()?, String::from(nom)))
                    })
                    .collect();
                self.etat = t;
            }
            Err(x) => self.etat = format!("monde : {}", x),
        }
    }

    fn mot(&self, cle: &str) -> String {
        self.etat.lines().find_map(|l| l.strip_prefix(cle)).unwrap_or("?").trim().to_string()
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

    /// Un ami : un numéro de la liste des voisins, ou une adresse.
    fn ami(&self, qui: &str) -> Option<(Ip, u16)> {
        if let Some(ip) = lire_ip(qui) {
            return Some((ip, PORT_VISITES));
        }
        let (ip, port) = qui.split_once(':')?;
        if let (Some(ip), Ok(port)) = (lire_ip(ip), port.parse()) {
            return Some((ip, port));
        }
        None
    }

    fn voisin(&self, qui: &str) -> Option<(Ip, u16)> {
        match qui.parse::<usize>() {
            Ok(k) if k >= 1 && k <= self.voisins.len() && !qui.contains('.') => Some((self.voisins[k - 1].0, self.voisins[k - 1].1)),
            _ => self.ami(qui),
        }
    }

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
        let mots: Vec<&str> = reste.split_ascii_whitespace().collect();
        println!("antenne : {}", ligne);
        match cmd.as_str() {
            "aide" | "?" => self.dire(
                "OUVRIR code : monde ouvert aux visites ; FERMER\n\
                 VOISINS ; VISITER n|adresse code ; RENTRER ; DIRE texte\n\
                 BOITE code : boite aux lettres ; LETTRE adresse code texte\n\
                 ENVOYER doc adresse code : un document du coffre\n\
                 TELECHARGER url ; MISEAJOUR url : mise a jour signee",
                TEXTE,
            ),
            "etat" => {
                self.actualiser();
                let t = self.etat.clone();
                self.dire(&t, TEXTE);
            }
            "ouvrir" => match antenne::ouvrir(reste) {
                Ok(()) => self.dire(&format!("Monde ouvert aux visites (code {}).", reste), BON),
                Err(x) => self.dire(&format!("Pas ouvert : {} (code de 3 lettres ou plus)", x), ERREUR),
            },
            "fermer" => {
                let _ = antenne::fermer();
                self.dire("Monde ferme aux visites.", TEXTE);
            }
            "voisins" => {
                self.actualiser();
                if self.voisins.is_empty() {
                    self.dire("Aucun monde ouvert sur le reseau local.", TEXTE);
                }
                let v: Vec<String> = self.voisins.iter().enumerate().map(|(k, (ip, port, nom))| format!("{} {} ({}:{})", k + 1, nom, texte_ip(*ip), port)).collect();
                for l in v {
                    println!("antenne : voisin {}", l);
                    self.dire(&l, TEXTE);
                }
            }
            "visiter" => match (mots.first().and_then(|q| self.voisin(q)), mots.get(1)) {
                (Some((ip, port)), Some(code)) => match antenne::visiter(ip, port, code) {
                    Ok(()) => {
                        println!("antenne : visite de {}:{}", texte_ip(ip), port);
                        self.dire(&format!("En route vers {}...", texte_ip(ip)), BON);
                    }
                    Err(x) => self.dire(&format!("Pas de visite : {}", x), ERREUR),
                },
                _ => self.dire("VISITER n code (n : VOISINS) ou VISITER adresse code", ERREUR),
            },
            "rentrer" => {
                let _ = antenne::rentrer();
            }
            "dire" => match antenne::dire(reste) {
                Ok(()) => self.dire(&format!("Dit : {}", reste), TEXTE),
                Err(x) => self.dire(&format!("{}", x), ERREUR),
            },
            "boite" => {
                if reste.is_empty() {
                    let t = match &self.boite {
                        Some((_, c)) => format!("Boite ouverte (port {}, code {}).", PORT_BOITE, c),
                        None => String::from("Boite fermee. BOITE code pour l'ouvrir."),
                    };
                    self.dire(&t, TEXTE);
                } else {
                    let code = String::from(reste);
                    self.ouvrir_boite(&code, true);
                }
            }
            "lettre" => match (mots.first().and_then(|q| self.ami(q)), mots.get(1)) {
                (Some((ip, _)), Some(code)) if mots.len() > 2 => {
                    let texte = mots[2..].join(" ");
                    let nom = format!("lettre de {}.txt", self.mot("nom "));
                    self.poster(ip, code, &nom, texte.as_bytes());
                }
                _ => self.dire("LETTRE adresse code texte", ERREUR),
            },
            "envoyer" => match (mots.first().and_then(|q| self.designer(q)), mots.get(1).and_then(|q| self.ami(q)), mots.get(2)) {
                (Some(f), Some((ip, _)), Some(code)) if f.taille <= ENVOI_MAX => match documents::lire_tout(f.id, f.taille) {
                    Ok(d) => self.poster(ip, code, &f.nom, &d),
                    Err(x) => self.dire(&format!("Illisible : {}", x), ERREUR),
                },
                (Some(f), Some(_), Some(_)) => self.dire(&format!("{} est trop gros ({}).", f.nom, taille(f.taille)), ERREUR),
                _ => self.dire("ENVOYER doc adresse code (doc : numero ou nom)", ERREUR),
            },
            "telecharger" | "wget" => self.telecharger(reste),
            "miseajour" | "maj" => self.mettre_a_jour(reste),
            "effacer" | "clear" => self.lignes.clear(),
            _ => self.dire(&format!("Commande inconnue : {} (AIDE)", cmd), ERREUR),
        }
    }

    /// Le code de la boîte, gardé dans un carnet du coffre.
    fn code_garde(&mut self) -> Option<String> {
        let f = documents::liste().ok()?.into_iter().find(|f| f.nom == CARNET_BOITE)?;
        let d = documents::lire_tout(f.id, f.taille).ok()?;
        let c = String::from_utf8_lossy(&d).trim().to_string();
        (c.len() >= 3).then_some(c)
    }

    fn ouvrir_boite(&mut self, code: &str, garder: bool) {
        if code.len() < 3 {
            self.dire("Code trop court (3 lettres ou plus).", ERREUR);
            return;
        }
        if self.boite.is_none() {
            match Ecouteur::ouvrir(PORT_BOITE) {
                Ok(e) => self.boite = Some((e, String::new())),
                Err(x) => {
                    self.dire(&format!("Boite : port {} : {}", PORT_BOITE, x), ERREUR);
                    return;
                }
            }
        }
        if let Some(b) = &mut self.boite {
            b.1 = String::from(code);
        }
        if garder {
            let id = documents::liste().ok().and_then(|v| v.into_iter().find(|f| f.nom == CARNET_BOITE)).map_or(0, |f| f.id);
            let _ = documents::ecrire(id, CARNET_BOITE, code.as_bytes());
        }
        println!("antenne : boite ouverte (port {})", PORT_BOITE);
        self.dire(&format!("Boite aux lettres ouverte, code {}.", code), BON);
    }

    /// Une lettre arrivée dans la boîte ?
    fn relever(&mut self) {
        let Some((e, code)) = &self.boite else { return };
        let Ok(tcp) = e.accepter(0) else { return };
        let code = code.clone();
        let r = (|| -> Result<(String, String, usize), String> {
            // Un mauvais code se voit au premier message, qui peut arriver avec le bonjour.
            let dire = |x: voxel::Erreur| if x.0 == -voxel::contrat::EDROIT { String::from("mauvais code") } else { format!("{}", x) };
            let mut l = Lien::accueillir(tcp, &code, 5000).map_err(dire)?;
            let entete = l.recevoir(5000).map_err(dire)?;
            let mut i = 1;
            let (Some(1), Some(de), Some(nom)) = (entete.first().copied(), lire16(&entete, &mut i), lire16(&entete, &mut i)) else {
                return Err(String::from("lettre illisible"));
            };
            let n = entete.get(i..i + 8).map_or(u64::MAX, |x| u64::from_le_bytes(x.try_into().unwrap()));
            if n > ENVOI_MAX {
                let _ = l.envoyer(b"\x01trop gros");
                return Err(String::from("trop gros"));
            }
            let mut d = Vec::with_capacity(n as usize);
            while (d.len() as u64) < n {
                let m = l.recevoir(10_000).map_err(|x| format!("{}", x))?;
                match m.first() {
                    Some(2) => d.extend_from_slice(&m[1..]),
                    _ => return Err(String::from("lettre coupee")),
                }
            }
            if d.len() as u64 != n {
                return Err(String::from("lettre coupee"));
            }
            let nom: String = nom.chars().filter(|c| !c.is_control() && *c != '/' && *c != '\\').take(80).collect();
            let nom = if nom.is_empty() { String::from("lettre.txt") } else { nom };
            match documents::ecrire(0, &nom, &d) {
                Ok(_) => {
                    let _ = l.envoyer(b"\x00");
                    Ok((de, nom, d.len()))
                }
                Err(x) => {
                    let _ = l.envoyer(format!("\x01coffre : {}", x).as_bytes());
                    Err(format!("coffre : {}", x))
                }
            }
        })();
        match r {
            Ok((de, nom, n)) => {
                println!("antenne : recu {} de {} ({} octets)", nom, de, n);
                self.dire(&format!("Recu de {} : {} ({}), dans le coffre.", de, nom, taille(n as u64)), BON);
            }
            Err(x) => {
                println!("antenne : lettre refusee ({})", x);
                self.dire(&format!("Lettre refusee : {}", x), ERREUR);
            }
        }
        self.dessiner();
    }

    /// Envoie un document à la boîte d'un ami.
    fn poster(&mut self, ip: Ip, code: &str, nom: &str, d: &[u8]) {
        self.dire(&format!("Envoi de {} a {}...", nom, texte_ip(ip)), TEXTE);
        self.dessiner();
        let de = self.mot("nom ");
        let r = (|| -> Result<(), String> {
            let mut l = Lien::connecter(ip, PORT_BOITE, code, 5000).map_err(|x| format!("{}", x))?;
            let mut entete = voxel::vec![1u8];
            texte16(&mut entete, &de);
            texte16(&mut entete, nom);
            entete.extend_from_slice(&(d.len() as u64).to_le_bytes());
            l.envoyer(&entete).map_err(|x| format!("{}", x))?;
            for m in d.chunks(MORCEAU) {
                let mut p = voxel::vec![2u8];
                p.extend_from_slice(m);
                l.envoyer(&p).map_err(|x| format!("{}", x))?;
            }
            match l.recevoir(15_000) {
                Ok(r) if r.first() == Some(&0) => Ok(()),
                Ok(r) => Err(String::from_utf8_lossy(&r[1.min(r.len())..]).into_owned()),
                // L'autre ferme sans répondre : il n'a pas pu ouvrir notre message.
                Err(x) if x.0 == -voxel::contrat::EDROIT || x.0 == -voxel::contrat::EFERME => Err(String::from("mauvais code")),
                Err(x) => Err(format!("{}", x)),
            }
        })();
        match r {
            Ok(()) => {
                println!("antenne : envoye {} a {} ({} octets)", nom, texte_ip(ip), d.len());
                self.dire(&format!("{} remis ({}).", nom, taille(d.len() as u64)), BON);
            }
            Err(x) => {
                println!("antenne : envoi refuse ({})", x);
                self.dire(&format!("Pas remis : {}", x), ERREUR);
            }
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
            Ok(_) => {
                println!("antenne : telecharge {} ({} octets)", nom, r.corps.len());
                self.dire(&format!("{} range dans le coffre ({}).", nom, taille(r.corps.len() as u64)), BON);
            }
            Err(x) => self.dire(&format!("Pas range : {}", x), ERREUR),
        }
    }

    /// Une mise à jour : le manifeste et sa signature, puis chaque fichier (vérifié), puis tout est écrit.
    fn mettre_a_jour(&mut self, base: &str) {
        if base.is_empty() {
            self.dire("MISEAJOUR url (le dossier qui contient MANIFESTE.TXT)", ERREUR);
            return;
        }
        let base = if base.ends_with('/') { String::from(base) } else { format!("{}/", base) };
        self.dire("Mise a jour : manifeste...", TEXTE);
        self.dessiner();
        let obtenir = |chemin: &str| -> Result<Vec<u8>, String> {
            match voxel::http::obtenir(&format!("{}{}", base, chemin)) {
                Ok(r) if r.code == 200 => Ok(r.corps),
                Ok(r) => Err(format!("{} : le serveur repond {}", chemin, r.code)),
                Err(x) => Err(format!("{} : {}", chemin, x)),
            }
        };
        let r = (|| -> Result<(String, usize, u64), String> {
            let texte = obtenir("MANIFESTE.TXT")?;
            let sig = obtenir("MANIFESTE.SIG")?;
            let m = maj::lire(&texte, &sig, CLE_MAJ).map_err(|x| match x {
                maj::ErreurMaj::Signature => String::from("signature refusee : pas de la bonne source"),
                x => format!("manifeste refuse ({:?})", x),
            })?;
            println!("antenne : mise a jour {}, {} fichier(s), signature bonne", m.version, m.fichiers.len());
            let mut recus = Vec::new();
            for f in &m.fichiers {
                let d = obtenir(&f.chemin)?;
                f.verifier(&d).map_err(|_| format!("{} : empreinte fausse", f.chemin))?;
                recus.push(d);
            }
            // Tout est là et vérifié. Le système qui tourne n'est pas touché : la mise à jour s'écrit dans l'autre
            // emplacement (la relève), copie du système complétée de ses fichiers, qui sera essayée au prochain
            // démarrage (et abandonnée si elle ne démarre pas).
            let copie = voxel::systeme::preparer_releve()?;
            println!("antenne : releve preparee ({} octets copies)", copie);
            let mut total = 0;
            for (f, d) in m.fichiers.iter().zip(&recus) {
                let mut dossier = String::from("/RELEVE");
                let morceaux: Vec<&str> = f.chemin.split('/').collect();
                for m in &morceaux[..morceaux.len() - 1] {
                    dossier = format!("{}/{}", dossier, m);
                    let _ = fichier::creer_dossier(&dossier);
                }
                let chemin = format!("/RELEVE/{}", f.chemin);
                fichier::ecrire(&chemin, d).map_err(|x| format!("{} : {}", f.chemin, x))?;
                // Relu, pour être sûr de ce qui est sur le disque.
                let relu = fichier::lire(&chemin).map_err(|x| format!("{} : {}", f.chemin, x))?;
                f.verifier(&relu).map_err(|_| format!("{} : mal ecrit", f.chemin))?;
                println!("antenne : ecrit et relu {} ({} octets)", chemin, d.len());
                total += d.len() as u64;
            }
            voxel::systeme::essayer().map_err(|x| format!("essai : {}", x))?;
            Ok((m.version, m.fichiers.len(), total))
        })();
        match r {
            Ok((v, n, t)) => {
                println!("antenne : mise a jour {} prete, essayee au prochain demarrage", v);
                self.dire(
                    &format!("Mise a jour {} : {} fichier(s), {}.\nRedemarrez pour l'essayer (retour a la version\nd'avant si elle ne demarre pas).", v, n, taille(t)),
                    BON,
                );
            }
            Err(x) => {
                println!("antenne : mise a jour refusee ({})", x);
                self.dire(&format!("Mise a jour refusee : {}", x), ERREUR);
            }
        }
    }

    fn dessiner(&mut self) {
        let haut = 16;
        let etat = self.etat.clone();
        let voisins = self.voisins.len();
        let boite = self.boite.as_ref().map(|b| b.1.clone());
        let e = &mut self.e;
        e.cadre("ANTENNE", "AIDE : commandes   ECHAP : lacher", FOND, 0x24343C);
        // L'état, en tête.
        let lire = |cle: &str| etat.lines().find_map(|l| l.strip_prefix(cle)).unwrap_or("").trim().to_string();
        let ligne1 = format!("{}  {}", lire("nom "), lire("adresse "));
        let monde = etat
            .lines()
            .find(|l| l.starts_with("ouvert") || l.starts_with("visite") || *l == "ferme")
            .map_or(String::from("?"), |l| match l {
                "ferme" => String::from("monde ferme aux visites"),
                l if l.starts_with("ouvert code ") => format!("monde ouvert, code {}", &l[12..]),
                l => String::from(l),
            });
        let presents = etat.lines().filter(|l| l.starts_with("present ")).count();
        let ligne2 = format!("{} ; {} present(s) ; {} voisin(s)", monde, presents, voisins);
        let ligne3 = match boite {
            Some(c) => format!("boite ouverte (code {})", c),
            None => String::from("boite fermee"),
        };
        e.texte(4, haut, &ligne1, 1, BON);
        e.texte(4, haut + 9, &ligne2, 1, TEXTE);
        e.texte(4, haut + 18, &ligne3, 1, TEXTE);
        e.rectangle(4, haut + 29, (L - 8) as i32, 1, 0x24343C);
        let y0 = haut + 34;
        let debut = self.lignes.len().saturating_sub(LIGNES);
        for (k, (l, c)) in self.lignes[debut..].iter().enumerate() {
            e.texte(4, y0 + k as i32 * 9, l, 1, *c);
        }
        let y = y0 + (self.lignes.len() - debut) as i32 * 9;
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
