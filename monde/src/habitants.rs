//! Les habitants dans le moteur (phase M) : l'écran d'accueil (entrer, ou accueillir le premier habitant), la
//! session (qui joue), les comptes (accueillir un habitant, changer son mot de passe, changer d'habitant), les
//! accès des coffres et des machines (et ce qu'ils permettent), les droits des programmes et le journal de
//! sécurité. La forme des données et la cryptographie sont dans `monde::comptes` ; le chiffrement du magasin
//! dans `surete`.
//!
//! Dans le magasin : `comptes/NOM` (en clair), `habitants/NOM/partie` et `habitants/NOM/joueur` (où il est, son
//! sac…), `monde/acces/X,Y,Z` (à qui est un coffre ou une machine), `securite/journal`, `securite/attente`
//! (tentatives manquées avant qu'un habitant entre, en clair).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use monde::blocs;
use monde::comptes::{self, Acces, Compte, Evenement, Mode, Role};
use monde::dessin::Image;
use monde::documents::Position;
use monde::inventaire::{Inventaire, SAC};
use monde::rendu::Trame;
use monde::sauvegarde::{self, EtatJoueur, Partie, Transaction};
use monde::survie::{Mode as ModeJeu, Vital};
use services::{Evenement as Entree, TOUCHE};

use crate::jeu::{Ecran, Etat, ascii};
use crate::journal;
use crate::surete;
use crate::systeme::{ns, s};
use crate::travaux::Verrou;

// Touches (usage USB).
const T_ENTREE: u32 = 0x28;
const T_ENTREE_PAVE: u32 = 0x58;
const T_ECHAP: u32 = 0x29;
const T_EFFACER: u32 = 0x2A;
const T_TAB: u32 = 0x2B;
const T_HAUT: u32 = 0x52;
const T_BAS: u32 = 0x51;
const T_PGHAUT: u32 = 0x4B;
const T_PGBAS: u32 = 0x4E;
const T_C: u32 = 0x06;
const T_I: u32 = 0x0C;
const T_J: u32 = 0x0D;
const T_M: u32 = 0x33;
const T_N: u32 = 0x11;
const T_P: u32 = 0x13;
const T_UN: u32 = 0x1E;

const FOND: u32 = 0x0B1220;
const BLANC: u32 = 0xF0F0F0;
const GRIS: u32 = 0xA8B4C0;
const ROUGE: u32 = 0xF08080;
const VERT: u32 = 0x90E090;
const OMBRE: u32 = 0x202020;

/// Alertes venues d'autres tâches (le magasin refuse une valeur…), pour le journal de sécurité.
static ALERTES: Verrou<Vec<String>> = Verrou::new(Vec::new());

pub fn alerte(texte: String) {
    ALERTES.avec(|a| {
        if a.len() < 32 {
            a.push(texte);
        }
    });
}

// --- Formulaires ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum But {
    /// Entrer (nom, mot de passe).
    Entrer,
    /// Le premier habitant, qui sera le gardien.
    Premier,
    /// Le gardien accueille un habitant.
    Accueillir,
    /// Changer son mot de passe.
    Changer,
}

pub struct Champ {
    pub nom: &'static str,
    pub valeur: String,
    pub cache: bool,
}

pub struct Formulaire {
    pub but: But,
    pub champs: Vec<Champ>,
    pub actif: usize,
    pub message: String,
    pub erreur: bool,
    /// Saisie refusée jusqu'à cet instant (ns), après des tentatives manquées.
    pub bloque: u64,
}

impl Formulaire {
    pub fn new(but: But) -> Formulaire {
        let c = |nom, cache| Champ { nom, valeur: String::new(), cache };
        let champs = match but {
            But::Entrer => vec![c("Nom", false), c("Mot de passe", true)],
            But::Premier | But::Accueillir => vec![c("Nom", false), c("Mot de passe", true), c("Encore une fois", true)],
            But::Changer => vec![c("Mot de passe actuel", true), c("Nouveau mot de passe", true), c("Encore une fois", true)],
        };
        Formulaire { but, champs, actif: 0, message: String::new(), erreur: false, bloque: 0 }
    }

    fn dire(&mut self, m: &str, erreur: bool) {
        self.message = String::from(m);
        self.erreur = erreur;
    }

    /// Une touche ; vrai : le formulaire est à valider (Entrée sur le dernier champ).
    pub fn touche(&mut self, usage: u32, caractere: u32) -> bool {
        if ns() < self.bloque {
            return false;
        }
        let n = self.champs.len();
        match usage {
            T_TAB | T_BAS => self.actif = (self.actif + 1) % n,
            T_HAUT => self.actif = (self.actif + n - 1) % n,
            T_ENTREE | T_ENTREE_PAVE => {
                if self.actif + 1 < n && self.champs[self.actif + 1].valeur.is_empty() {
                    self.actif += 1;
                } else {
                    return true;
                }
            }
            T_EFFACER => {
                self.champs[self.actif].valeur.pop();
            }
            _ => {
                let Some(c) = char::from_u32(caractere).filter(|c| !c.is_control()) else { return false };
                let ch = &mut self.champs[self.actif];
                let max = if ch.cache { comptes::MDP_MAX } else { comptes::NOM_MAX };
                if ch.valeur.chars().count() < max {
                    if ch.cache {
                        ch.valeur.push(c);
                    } else {
                        ch.valeur.extend(c.to_lowercase());
                    }
                }
            }
        }
        false
    }

    fn valeur(&self, i: usize) -> &str {
        self.champs[i].valeur.trim_end()
    }

    fn effacer_mdp(&mut self) {
        for c in self.champs.iter_mut().filter(|c| c.cache) {
            c.valeur.clear();
        }
        self.actif = self.champs.iter().position(|c| c.cache).unwrap_or(0);
    }
}

/// Dessine un formulaire au milieu de l'image : titre, lignes d'explication, champs, message.
pub fn dessiner_formulaire(im: &mut Image, f: &Formulaire, titre: &str, lignes: &[String]) {
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    let largeur = (300 * t).min(l - 8 * t);
    let x0 = (l - largeur) / 2;
    let mut y = h / 2 - (40 + 10 * lignes.len() as i32 + 22 * f.champs.len() as i32 / 2) * t;
    let centre = |im: &mut Image, y: i32, texte: &str, tt: i32, c: u32| {
        im.texte((l - Image::largeur_texte(texte, tt)) / 2, y, texte, tt, c, Some(OMBRE));
    };
    centre(im, y, titre, 2 * t, BLANC);
    y += 24 * t;
    for ligne in lignes {
        centre(im, y, ligne, t, GRIS);
        y += 10 * t;
    }
    y += 6 * t;
    for (i, c) in f.champs.iter().enumerate() {
        im.texte(x0, y, c.nom, t, GRIS, None);
        let (bx, by, bl, bh) = (x0, y + 9 * t, largeur, 11 * t);
        im.rectangle(bx, by, bl, bh, 0x101A2A);
        im.cadre(bx, by, bl, bh, t.max(1), if i == f.actif { 0x7FB0E0 } else { 0x405060 });
        let v: String = if c.cache { c.valeur.chars().map(|_| '*').collect() } else { c.valeur.clone() };
        im.texte(bx + 3 * t, by + 2 * t, &v, t, BLANC, None);
        if i == f.actif && ns() / 500_000_000 % 2 == 0 {
            im.rectangle(bx + 3 * t + Image::largeur_texte(&v, t) + t, by + 2 * t, t.max(1), 7 * t, BLANC);
        }
        y += 24 * t;
    }
    if ns() < f.bloque {
        let reste = (f.bloque - ns()).div_ceil(1_000_000_000);
        centre(im, y + 2 * t, &format!("{} (encore {} s)", f.message, reste), t, ROUGE);
    } else if !f.message.is_empty() {
        centre(im, y + 2 * t, &f.message, t, if f.erreur { ROUGE } else { VERT });
    }
    centre(im, y + 16 * t, "Entrée : valider   Tab, flèches : champ suivant", t, GRIS);
}

// --- Comptes sur le disque --------------------------------------------------------------------------------------

/// Les comptes du magasin ; `Err` sans magasin.
pub fn lire_comptes() -> Result<Vec<Compte>, i64> {
    let liste = surete::cles(comptes::PREFIXE_COMPTES)?;
    let mut r = Vec::new();
    for cle in sauvegarde::lire_cles(&liste) {
        let Some(nom) = comptes::decoder_cle_compte(cle) else { continue };
        let Some(c) = surete::lire(cle).ok().flatten().and_then(|v| Compte::decoder(&v)) else {
            journal!("Accueil : compte {} illisible\n", nom);
            continue;
        };
        if c.nom == nom {
            r.push(c);
        }
    }
    Ok(r)
}

fn lire_attente() -> Vec<Evenement> {
    surete::lire(comptes::CLE_ATTENTE).ok().flatten().map(|v| comptes::decoder_journal(&v)).unwrap_or_default()
}

fn date() -> i64 {
    (s().date)().max(0)
}

/// Une option `test-compte=NOM:MOT` : entrer (ou accueillir le premier habitant) sans clavier. Pour les essais.
fn compte_essai() -> Option<(String, String)> {
    let o = s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix("test-compte="))?;
    let (n, m) = o.split_once(':')?;
    Some((String::from(n), String::from(m)))
}

/// La session ouverte par l'écran d'accueil.
pub struct Session {
    pub nom: String,
    pub role: Role,
    pub maitre: [u8; 32],
    pub comptes: Vec<Compte>,
    /// À noter au journal (chiffré) maintenant que la clé est ouverte.
    pub evenements: Vec<Evenement>,
}

fn evenement(qui: &str, texte: String) -> Evenement {
    journal!("Securite : {} : {}\n", if qui.is_empty() { "systeme" } else { qui }, ascii(&texte));
    Evenement { date: date(), qui: String::from(qui), texte }
}

/// Un mot de passe manqué : noté en clair dans `securite/attente` (le journal ne peut être scellé sans clé).
fn noter_manque(qui: &str, texte: &str) -> u32 {
    let mut a = lire_attente();
    comptes::noter(&mut a, evenement(qui, String::from(texte)), comptes::ATTENTE_MAX);
    let mut t = Transaction::default();
    t.poser(comptes::CLE_ATTENTE, &comptes::coder_journal(&a));
    surete::ecrire(&t.octets);
    a.len() as u32
}

/// Vérifie un nom et un mot de passe ; la clé maîtresse s'ils sont justes. Long (PBKDF2).
fn verifier(comptes_: &[Compte], nom: &str, mdp: &str) -> Option<([u8; 32], Role)> {
    let c = comptes_.iter().find(|c| c.nom == nom)?;
    c.ouvrir(mdp).map(|m| (m, c.role))
}

/// Contrôle le formulaire d'un nouvel habitant ; `Err` : ce qui ne va pas.
fn controler_nouveau(f: &Formulaire, comptes_: &[Compte]) -> Result<(String, String), &'static str> {
    let (nom, mdp) = (f.valeur(0), &f.champs[1].valeur);
    if !comptes::nom_valide(nom) {
        return Err("Nom : 1 à 16 lettres (a à z), chiffres, - ou _, une lettre d'abord");
    }
    if comptes_.iter().any(|c| c.nom == nom) {
        return Err("Cet habitant existe déjà");
    }
    if comptes_.len() >= comptes::HABITANTS_MAX {
        return Err("Le monde a déjà tous ses habitants");
    }
    if !comptes::mdp_valide(mdp) {
        return Err("Mot de passe : au moins 4 caractères");
    }
    if !comptes::memes(mdp, &f.champs[2].valeur) {
        return Err("Les deux mots de passe ne sont pas les mêmes");
    }
    Ok((String::from(nom), mdp.clone()))
}

fn nouveau_compte(nom: &str, role: Role, mdp: &str, maitre: &[u8; 32]) -> Compte {
    Compte::creer(nom, role, date(), mdp, maitre, surete::hasard(), surete::nonce(), comptes::ITERATIONS)
}

// --- L'écran d'accueil (avant le monde) -------------------------------------------------------------------------

/// La marque d'un monde d'essai écrit en clair (option `test-ancien-monde`).
const CLE_MARQUE: &[u8] = b"monde/essai-clair";
const MARQUE_ESSAI: &[u8] = b"MARQUE-EN-CLAIR-1234";

/// Montre un écran d'accueil et attend qu'un habitant entre (ou que le premier soit accueilli). `None` : pas de
/// magasin (rien n'est enregistré, personne n'a à entrer) ou monde d'essai sans habitants (`test-ancien-monde`).
pub fn accueillir(trame: &mut Trame, colonnes: &mut Vec<u16>) -> Option<Session> {
    let mut comptes_ = match lire_comptes() {
        Ok(c) => c,
        Err(_) => {
            journal!("Accueil : pas de magasin, pas d'habitants\n");
            return None;
        }
    };
    if comptes_.is_empty() && s().option("test-ancien-monde") {
        // Un monde comme avant les habitants : tout en clair, avec une marque qu'on doit retrouver chiffrée.
        let mut t = Transaction::default();
        t.poser(CLE_MARQUE, MARQUE_ESSAI);
        surete::ecrire(&t.octets);
        journal!("Accueil : monde d'essai sans habitants (en clair)\n");
        return None;
    }
    let ancien = comptes_.is_empty() && surete::ancien_monde();
    let mut f = Formulaire::new(if comptes_.is_empty() { But::Premier } else { But::Entrer });
    // Les tentatives manquées depuis la dernière entrée comptent encore (même après un redémarrage).
    let mut manques = lire_attente().len() as u32;
    let mut auto = compte_essai();
    journal!("Accueil : {} habitant(s), {}\n", comptes_.len(), if comptes_.is_empty() { "premier habitant a accueillir" } else { "en attente d'un nom et d'un mot de passe" });
    let mut dessine = 0u64;
    loop {
        let mut valider = false;
        if let Some((n, m)) = auto.take() {
            f.champs[0].valeur = n;
            for c in f.champs.iter_mut().skip(1) {
                c.valeur = m.clone();
            }
            valider = true;
        }
        let mut ev = Entree::default();
        while (s().evenement)(&mut ev) {
            if ev.genre == TOUCHE && ev.appuyee && f.touche(ev.usage, ev.caractere) {
                valider = true;
            }
        }
        if valider {
            if f.but == But::Entrer {
                f.dire("Vérification…", false);
            }
            dessiner_accueil(&f, &comptes_, ancien, trame, colonnes);
            let r = match f.but {
                But::Premier => premier(&mut f, &comptes_, ancien),
                _ => entrer(&mut f, &comptes_, &mut manques),
            };
            if let Some(mut session) = r {
                if session.comptes.is_empty() {
                    session.comptes = core::mem::take(&mut comptes_);
                }
                return Some(session);
            }
            if f.but == But::Premier {
                comptes_ = lire_comptes().unwrap_or_default();
            }
            dessine = 0;
        }
        if ns() - dessine > 100_000_000 {
            dessiner_accueil(&f, &comptes_, ancien, trame, colonnes);
            dessine = ns();
        }
        (s().dormir)(10_000);
    }
}

fn dessiner_accueil(f: &Formulaire, comptes_: &[Compte], ancien: bool, trame: &mut Trame, colonnes: &mut Vec<u16>) {
    let (l, h) = crate::jeu::dimensions(crate::jeu::HAUTEUR_ACCUEIL);
    crate::jeu::preparer_trame(trame, colonnes, l, h);
    let mut im = Image { pixels: &mut trame.couleur, largeur: l, hauteur: h };
    im.rectangle(0, 0, l as i32, h as i32, FOND);
    let lignes: Vec<String> = if f.but == But::Premier {
        let mut v = vec![String::from("Ce monde n'a pas encore d'habitant : choisissez votre nom et un mot de passe.")];
        v.push(String::from("Vous serez son gardien : vous accueillerez les autres habitants."));
        v.push(String::from(if ancien {
            "Le monde déjà là sera chiffré avec votre mot de passe (ne le perdez pas : rien ne le remplace)."
        } else {
            "Tout ce que le monde garde sera chiffré avec votre mot de passe (ne le perdez pas)."
        }));
        v
    } else {
        let noms: Vec<&str> = comptes_.iter().map(|c| c.nom.as_str()).collect();
        vec![format!("Habitants : {}", noms.join(", "))]
    };
    dessiner_formulaire(&mut im, f, if f.but == But::Premier { "Bienvenue" } else { "VoxelAsm" }, &lignes);
    crate::jeu::montrer(trame, colonnes);
}

fn entrer(f: &mut Formulaire, comptes_: &[Compte], manques: &mut u32) -> Option<Session> {
    let nom = String::from(f.valeur(0));
    let mdp = f.champs[1].valeur.clone();
    let debut = ns();
    match verifier(comptes_, &nom, &mdp) {
        Some((maitre, role)) => {
            journal!("Accueil : mot de passe verifie en {} ms\n", (ns() - debut) / 1_000_000);
            surete::installer(&maitre);
            let mut evenements: Vec<Evenement> = lire_attente();
            if !evenements.is_empty() {
                journal!("Accueil : {} tentative(s) manquee(s) depuis la derniere entree\n", evenements.len());
            }
            if surete::migration_en_cours() {
                evenements.extend(chiffrer_ancien(&nom));
            }
            evenements.push(evenement(&nom, String::from("entrée")));
            Some(Session { nom, role, maitre, comptes: Vec::new(), evenements })
        }
        None => {
            let connu = comptes::nom_valide(&nom) && comptes_.iter().any(|c| c.nom == nom);
            let texte = if connu { "connexion refusée (mot de passe faux)" } else { "connexion refusée (nom inconnu)" };
            *manques = noter_manque(if comptes::nom_valide(&nom) { &nom } else { "?" }, texte).max(*manques + 1);
            f.dire("Nom ou mot de passe faux", true);
            f.bloque = ns() + comptes::attente_apres(*manques) * 1_000_000_000;
            f.effacer_mdp();
            None
        }
    }
}

/// Un monde d'avant les habitants : ses valeurs sont scellées, puis son passé est effacé du disque.
fn chiffrer_ancien(qui: &str) -> Vec<Evenement> {
    surete::marquer_migration();
    let debut = ns();
    let mut v = Vec::new();
    match surete::migrer() {
        Ok(n) => {
            let efface = (s().magasin_effacer)();
            v.push(evenement(qui, format!("monde chiffré : {} valeurs scellées, {} blocs du passé effacés ({} ms)", n, efface.max(0), (ns() - debut) / 1_000_000)));
        }
        Err(e) => v.push(evenement(qui, format!("chiffrement du monde interrompu ({e}), repris à la prochaine entrée"))),
    }
    v
}

fn premier(f: &mut Formulaire, comptes_: &[Compte], ancien: bool) -> Option<Session> {
    let (nom, mdp) = match controler_nouveau(f, comptes_) {
        Ok(x) => x,
        Err(m) => {
            f.dire(m, true);
            return None;
        }
    };
    f.dire("Préparation de la clé du monde…", false);
    let maitre: [u8; 32] = surete::hasard();
    let c = nouveau_compte(&nom, Role::Gardien, &mdp, &maitre);
    let mut t = Transaction::default();
    t.poser(comptes::cle_compte(&nom).as_bytes(), &c.coder());
    if ancien {
        t.poser(comptes::CLE_MIGRATION, &[1]);
    }
    // Pas encore de sceau : le compte (en clair par nature) et la marque partent tels quels.
    let r = surete::ecrire(&t.octets);
    if r < 0 {
        f.dire("Le magasin refuse d'écrire : rien n'a changé", true);
        return None;
    }
    surete::installer(&maitre);
    let mut evenements = vec![evenement(&nom, String::from("premier habitant accueilli (gardien)"))];
    if ancien {
        evenements.extend(chiffrer_ancien(&nom));
    }
    evenements.push(evenement(&nom, String::from("entrée")));
    Some(Session { nom, role: Role::Gardien, maitre, comptes: vec![c], evenements })
}

// --- L'état des habitants dans le monde ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Habitants {
    /// Une session est ouverte (sans magasin, ou monde d'essai sans habitants : non).
    pub actif: bool,
    pub nom: String,
    pub role: Option<Role>,
    maitre: [u8; 32],
    pub comptes: Vec<Compte>,
    pub acces: BTreeMap<Position, Acces>,
    acces_changes: BTreeSet<Position>,
    pub journal: Vec<Evenement>,
    journal_change: bool,
    /// Formulaire ouvert (écran `Formulaire`).
    pub form: Option<Formulaire>,
    /// Saisie des invités d'un coffre ou d'une machine (écran `Reglages`).
    pub invites: Option<String>,
    pub defilement: usize,
    /// Refus déjà notés (machine, coffre) : une fois chacun.
    refus_vus: BTreeSet<(Position, Position)>,
    /// Essai automatique (option `test-comptes`) : étape, instant, positions.
    essai: Option<Essai>,
}

impl Habitants {
    pub fn gardien(&self) -> bool {
        self.role == Some(Role::Gardien)
    }
}

/// Au démarrage du monde : la session, les accès des coffres et des machines, le journal de sécurité.
pub fn ouvrir(e: &mut Etat, session: Option<Session>) {
    let liste = surete::cles(comptes::PREFIXE_ACCES).unwrap_or_default();
    for cle in sauvegarde::lire_cles(&liste) {
        let Some(p) = monde::documents::decoder_position(cle, comptes::PREFIXE_ACCES) else { continue };
        if let Some(a) = surete::lire(cle).ok().flatten().and_then(|v| Acces::decoder(&v)) {
            e.h.acces.insert(p, a);
        }
    }
    let Some(session) = session else { return };
    e.h.journal = surete::lire(comptes::CLE_JOURNAL).ok().flatten().map(|v| comptes::decoder_journal(&v)).unwrap_or_default();
    for ev in session.evenements {
        comptes::noter(&mut e.h.journal, ev, comptes::JOURNAL_MAX);
    }
    e.h.actif = true;
    e.h.nom = session.nom;
    e.h.role = Some(session.role);
    e.h.maitre = session.maitre;
    e.h.comptes = session.comptes;
    // Le journal (scellé) prend les tentatives manquées ; elles quittent la liste en clair.
    let mut t = Transaction::default();
    t.poser(comptes::CLE_JOURNAL, &comptes::coder_journal(&e.h.journal));
    t.supprimer(comptes::CLE_ATTENTE);
    surete::ecrire(&t.octets);
    journal!(
        "Habitants : {} entre ({}), {} habitant(s), {} acces, journal de securite : {} evenements, magasin chiffre (empreinte {:02x}{:02x}{:02x}{:02x})\n",
        e.h.nom,
        e.h.role.map_or("?", Role::nom),
        e.h.comptes.len(),
        e.h.acces.len(),
        e.h.journal.len(),
        surete::empreinte()[0],
        surete::empreinte()[1],
        surete::empreinte()[2],
        surete::empreinte()[3]
    );
    if let Ok(Some(m)) = surete::lire(CLE_MARQUE) {
        journal!("Surete : marque d'essai relue apres chiffrement : {}\n", ascii(&String::from_utf8_lossy(&m)));
    }
    if s().option("test-comptes") {
        e.h.essai = Some(Essai { etape: 0, quand: ns() + 3_000_000_000, ..Essai::default() });
    }
}

/// Note un événement au journal de sécurité (au nom de l'habitant qui joue).
pub fn noter(e: &mut Etat, texte: String) {
    let qui = e.h.nom.clone();
    noter_pour(e, &qui, texte);
}

pub fn noter_pour(e: &mut Etat, qui: &str, texte: String) {
    let ev = evenement(qui, texte);
    comptes::noter(&mut e.h.journal, ev, comptes::JOURNAL_MAX);
    e.h.journal_change = true;
}

/// Ce qui a changé, dans la transaction de l'enregistreur.
pub fn enregistrer(e: &mut Etat, t: &mut Transaction) {
    for p in core::mem::take(&mut e.h.acces_changes) {
        let cle = comptes::cle_acces(p);
        match e.h.acces.get(&p) {
            Some(a) => t.poser(cle.as_bytes(), &a.coder()),
            None => t.supprimer(cle.as_bytes()),
        }
    }
    if core::mem::take(&mut e.h.journal_change) && e.h.actif {
        t.poser(comptes::CLE_JOURNAL, &comptes::coder_journal(&e.h.journal));
    }
}

/// Les clés de l'habitant qui joue (ou celles d'avant les habitants).
pub fn cle_partie(e: &Etat) -> String {
    if e.h.actif { comptes::cle_habitant(&e.h.nom, "partie") } else { String::from_utf8_lossy(sauvegarde::CLE_PARTIE).into_owned() }
}

pub fn cle_joueur(e: &Etat) -> String {
    if e.h.actif { comptes::cle_habitant(&e.h.nom, "joueur") } else { String::from_utf8_lossy(sauvegarde::CLE_JOUEUR).into_owned() }
}

/// À chaque image : alertes des autres tâches, droits refusés par le noyau, essai.
pub fn avancer(e: &mut Etat) {
    for a in ALERTES.avec(core::mem::take) {
        noter_pour(e, "", a);
    }
    let mut r = services::Refus::default();
    while (s().refus)(&mut r) {
        let droit = comptes::nom_droit_noyau(r.droit);
        let machine = e.b.machines.iter().find(|(_, m)| m.pid == Some(r.pid)).map(|(&p, m)| (p, m.nom().to_lowercase()));
        match machine {
            Some((p, nom)) => {
                let qui = e.h.acces.get(&p).map_or(String::new(), |a| a.proprietaire.clone());
                noter_pour(e, &qui, format!("programme {nom} (machine {},{},{}) : {droit} refusé", p.0, p.1, p.2));
            }
            None => {
                let n = r.nom.iter().position(|&c| c == 0).unwrap_or(16);
                let nom = String::from_utf8_lossy(&r.nom[..n]).into_owned();
                noter_pour(e, "", format!("programme {nom} (processus {}) : {droit} refusé", r.pid));
            }
        }
    }
    if e.h.essai.is_some() {
        essai_avancer(e);
    }
}

// --- Accès ------------------------------------------------------------------------------------------------------

/// Un bloc qui a un propriétaire : coffre, sacoche, machine, écran.
pub fn a_proprietaire(b: u8) -> bool {
    b == blocs::COFFRE || blocs::machine(b)
}

/// Le bloc `b` est posé en `p` (par le joueur, un essai…) : il est à l'habitant qui joue, privé.
pub fn pose(e: &mut Etat, p: Position, b: u8) {
    if !e.h.actif || !a_proprietaire(b) || e.h.acces.contains_key(&p) || crate::antenne::en_visite(e) {
        return;
    }
    e.h.acces.insert(p, Acces::new(&e.h.nom, Mode::Prive, comptes::droits_par_defaut(b)));
    e.h.acces_changes.insert(p);
}

/// Le bloc de `p` n'est plus un coffre ni une machine.
pub fn retire(e: &mut Etat, p: Position) {
    if e.h.acces.remove(&p).is_some() {
        e.h.acces_changes.insert(p);
    }
}

/// L'habitant qui joue peut ouvrir ce coffre, se servir de cette machine (en visite chez un ami : rien de ce
/// qui est à lui).
pub fn peut(e: &Etat, p: Position) -> bool {
    if crate::antenne::en_visite(e) {
        return false;
    }
    !e.h.actif || comptes::peut(e.h.acces.get(&p), &e.h.nom)
}

/// Il peut le casser ou changer ses réglages : c'est le sien (ou un public, ou un d'avant les habitants).
pub fn peut_changer(e: &Etat, p: Position) -> bool {
    !e.h.actif || e.h.acces.get(&p).is_none_or(|a| a.proprietaire == e.h.nom)
}

pub fn peut_casser(e: &Etat, p: Position) -> bool {
    if crate::antenne::en_visite(e) {
        return false;
    }
    peut_changer(e, p) || e.h.acces.get(&p).is_some_and(|a| a.mode == Mode::Public)
}

/// Refuse (message et journal) : `quoi` est « ouverture », « casse »…
pub fn refuser(e: &mut Etat, p: Position, quoi: &str) {
    let b = e.carte.bloc(p.0, p.1, p.2);
    let a = e.h.acces.get(&p).map_or(String::from("?"), |a| a.decrire());
    e.dire(format!("{} {} : {}", blocs::NOMS[b as usize], a, if quoi == "casse" { "vous ne pouvez pas le casser" } else { "il ne vous est pas ouvert" }));
    noter(e, format!("{} {},{},{} ({a}) : {quoi} refusée", blocs::NOMS[b as usize].to_lowercase(), p.0, p.1, p.2));
}

/// Les droits du noyau pour le programme de la machine `p`.
pub fn droits_programme(e: &Etat, p: Position) -> u32 {
    let b = e.carte.bloc(p.0, p.1, p.2);
    let d = e.h.acces.get(&p).map_or_else(|| comptes::droits_par_defaut(b), |a| a.droits);
    comptes::droits_programme(d)
}

/// Le programme de la machine `machine` peut ouvrir le coffre `coffre` : la machine a le droit « coffre »
/// et tous ceux qui s'en servent peuvent ouvrir ce coffre. Un refus est noté (une fois).
pub fn coffre_permis(e: &mut Etat, machine: Position, coffre: Position) -> bool {
    if !e.h.actif {
        return true;
    }
    let (am, ac) = (e.h.acces.get(&machine), e.h.acces.get(&coffre));
    if comptes::inclus(am, ac) {
        return true;
    }
    if e.h.refus_vus.insert((machine, coffre)) {
        let qui = am.map_or(String::new(), |a| a.proprietaire.clone());
        let (dm, dc) = (am.map_or(String::from("public"), Acces::decrire), ac.map_or(String::from("public"), Acces::decrire));
        let nom = e.b.machines.get(&machine).map_or(String::from("?"), |m| m.nom().to_lowercase());
        noter_pour(
            e,
            &qui,
            format!(
                "programme {nom} (machine {},{},{}, {dm}) : coffre {},{},{} ({dc}) refusé, pas ouvert à tous ceux qui se servent de la machine",
                machine.0, machine.1, machine.2, coffre.0, coffre.1, coffre.2
            ),
        );
    }
    false
}

// --- Réglages d'un coffre ou d'une machine (écran Reglages) -------------------------------------------------------

/// G : les réglages du coffre ou de la machine visée.
pub fn ouvrir_reglages(e: &mut Etat) {
    if !e.h.actif {
        e.dire(String::from("Pas d'habitants dans ce monde : tout est à tout le monde"));
        return;
    }
    let Some(v) = e.joueur.viser(&e.carte) else { return };
    let b = e.carte.bloc(v.bloc.0, v.bloc.1, v.bloc.2);
    if !a_proprietaire(b) {
        e.dire(String::from("Visez un coffre ou une machine"));
        return;
    }
    e.h.invites = None;
    e.ecran = Ecran::Reglages(v.bloc);
}

fn changer_acces(e: &mut Etat, p: Position, f: impl FnOnce(&mut Acces)) {
    let b = e.carte.bloc(p.0, p.1, p.2);
    let nom = e.h.nom.clone();
    let a = e.h.acces.entry(p).or_insert_with(|| Acces::new(&nom, Mode::Public, comptes::droits_par_defaut(b)));
    let avant = (a.decrire(), a.droits);
    f(a);
    let apres = (a.decrire(), a.droits);
    e.h.acces_changes.insert(p);
    let quoi = blocs::NOMS[b as usize].to_lowercase();
    if avant.0 != apres.0 {
        noter(e, format!("{quoi} {},{},{} : accès {} -> {}", p.0, p.1, p.2, avant.0, apres.0));
    }
    if avant.1 != apres.1 {
        noter(e, format!("{quoi} {},{},{} : droits {} -> {}", p.0, p.1, p.2, comptes::decrire_droits(avant.1), comptes::decrire_droits(apres.1)));
    }
    // Les droits ou l'accès d'une machine ont changé : son programme repart avec les nouveaux.
    if blocs::machine(b) && avant != apres {
        if let Some(m) = e.b.machines.get(&p)
            && m.pid.is_some()
            && !m.chemin.is_empty()
        {
            let nom = String::from(m.chemin.rsplit('/').next().unwrap_or(""));
            crate::bureau::lancer(e, p, &nom);
            e.ecran = Ecran::Reglages(p);
        }
        e.h.refus_vus.retain(|r| r.0 != p);
    }
}

/// Une touche dans les réglages.
pub fn touche_reglages(e: &mut Etat, p: Position, usage: u32, caractere: u32) {
    if let Some(saisie) = &mut e.h.invites {
        match usage {
            T_ECHAP => e.h.invites = None,
            T_EFFACER => {
                saisie.pop();
            }
            T_ENTREE | T_ENTREE_PAVE => {
                let texte = e.h.invites.take().unwrap_or_default();
                let noms: Vec<String> = texte.split([' ', ',']).filter(|n| !n.is_empty()).map(String::from).collect();
                let inconnus: Vec<&String> = noms.iter().filter(|n| !e.h.comptes.iter().any(|c| &c.nom == *n)).collect();
                if !inconnus.is_empty() {
                    let l: Vec<&str> = inconnus.iter().map(|s| s.as_str()).collect();
                    e.dire(format!("Habitant inconnu : {}", l.join(", ")));
                    return;
                }
                let mut noms = noms;
                noms.dedup();
                noms.truncate(comptes::INVITES_MAX);
                changer_acces(e, p, |a| {
                    a.invites = noms.into_iter().filter(|n| *n != a.proprietaire).collect();
                    if !a.invites.is_empty() && a.mode == Mode::Prive {
                        a.mode = Mode::Partage;
                    }
                });
            }
            _ => {
                if let Some(c) = char::from_u32(caractere).filter(|c| !c.is_control())
                    && saisie.len() < 120
                {
                    saisie.extend(c.to_lowercase());
                }
            }
        }
        return;
    }
    if usage == T_ECHAP {
        e.ecran = Ecran::Jeu;
        return;
    }
    if !peut_changer(e, p) {
        if matches!(usage, T_P | T_I) || (T_UN..T_UN + comptes::NOMS_DROITS.len() as u32).contains(&usage) {
            e.dire(String::from("Seul son propriétaire change ces réglages"));
        }
        return;
    }
    let b = e.carte.bloc(p.0, p.1, p.2);
    match usage {
        T_P => changer_acces(e, p, |a| a.mode = a.mode.suivant()),
        T_I => {
            let actuels = e.h.acces.get(&p).map(|a| a.invites.join(" ")).unwrap_or_default();
            e.h.invites = Some(actuels);
        }
        u if (T_UN..T_UN + comptes::NOMS_DROITS.len() as u32).contains(&u) && blocs::machine(b) => {
            let bit = comptes::NOMS_DROITS[(u - T_UN) as usize].0;
            changer_acces(e, p, |a| a.droits ^= bit);
        }
        _ => {}
    }
}

pub fn dessiner_reglages(e: &Etat, p: Position, im: &mut Image) {
    im.assombrir();
    let b = e.carte.bloc(p.0, p.1, p.2);
    let a = e.h.acces.get(&p);
    let mut lignes = vec![
        format!("{} ({}, {}, {})", blocs::NOMS[b as usize], p.0, p.1, p.2),
        String::new(),
        match a {
            Some(a) => format!("À : {}", a.proprietaire),
            None => String::from("Posé avant les habitants : à tout le monde"),
        },
        format!("Accès : {}", a.map_or(String::from("public"), Acces::decrire)),
    ];
    if blocs::machine(b) {
        let d = a.map_or_else(|| comptes::droits_par_defaut(b), |a| a.droits);
        lignes.push(String::new());
        lignes.push(String::from("Droits de son programme :"));
        for (i, (bit, nom)) in comptes::NOMS_DROITS.iter().enumerate() {
            lignes.push(format!("{} : {} {}", i + 1, if d & bit != 0 { "[x]" } else { "[ ]" }, nom));
        }
    }
    lignes.push(String::new());
    if let Some(s) = &e.h.invites {
        lignes.push(format!("Invités (noms séparés par des espaces) : {s}|"));
        lignes.push(String::from("Entrée : valider   Échap : laisser"));
    } else if peut_changer(e, p) {
        lignes.push(String::from("P : privé, partagé, public   I : invités"));
        lignes.push(String::from(if blocs::machine(b) { "1 à 5 : droits   Échap : fermer" } else { "Échap : fermer" }));
    } else {
        lignes.push(String::from("Seul son propriétaire change ces réglages   Échap : fermer"));
    }
    texte_centre(im, &lignes);
}

fn texte_centre(im: &mut Image, lignes: &[String]) {
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    let y0 = h / 2 - lignes.len() as i32 * 6 * t;
    for (i, ligne) in lignes.iter().enumerate() {
        let tt = if i == 0 { 2 * t } else { t };
        let y = y0 + i as i32 * 12 * t + if i == 0 { -6 * t } else { 0 };
        im.texte((l - Image::largeur_texte(ligne, tt)) / 2, y, ligne, tt, BLANC, Some(OMBRE));
    }
}

// --- Habitants, journal, formulaires dans le monde ----------------------------------------------------------------

/// H dans la pause : les habitants et la sécurité.
pub fn ouvrir_habitants(e: &mut Etat) {
    if !e.h.actif {
        e.dire(String::from("Pas d'habitants : ce monde n'a pas de magasin chiffré"));
        return;
    }
    e.ecran = Ecran::Habitants;
}

pub fn dessiner_habitants(e: &Etat, im: &mut Image) {
    im.assombrir();
    let mut lignes = vec![String::from("Habitants"), String::new(), format!("Vous êtes {} ({})", e.h.nom, e.h.role.map_or("?", Role::nom)), String::new()];
    for c in &e.h.comptes {
        lignes.push(format!("{} - {}", c.nom, c.role.nom()));
    }
    lignes.push(String::new());
    if e.h.gardien() {
        lignes.push(String::from("N : accueillir un habitant"));
    }
    lignes.push(String::from("M : changer mon mot de passe   J : journal de sécurité"));
    lignes.push(String::from("C : changer d'habitant (fermer la session)   Échap : retour"));
    texte_centre(im, &lignes);
}

pub fn touche_habitants(e: &mut Etat, usage: u32) {
    match usage {
        T_ECHAP => e.ecran = Ecran::Pause,
        T_N if e.h.gardien() => ouvrir_formulaire(e, But::Accueillir),
        T_M => ouvrir_formulaire(e, But::Changer),
        T_J => {
            e.h.defilement = 0;
            e.ecran = Ecran::Journal;
        }
        T_C => fermer_session(e),
        _ => {}
    }
}

fn ouvrir_formulaire(e: &mut Etat, but: But) {
    e.h.form = Some(Formulaire::new(but));
    e.ecran = Ecran::Formulaire;
}

/// Les événements du journal que l'habitant voit (le gardien voit tout).
fn visibles(e: &Etat) -> Vec<&Evenement> {
    e.h.journal.iter().rev().filter(|ev| e.h.gardien() || ev.qui == e.h.nom).collect()
}

pub fn dessiner_journal(e: &Etat, im: &mut Image) {
    im.assombrir();
    im.assombrir();
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    let titre = if e.h.gardien() { "Journal de sécurité (tout le monde)" } else { "Journal de sécurité (vous)" };
    im.texte((l - Image::largeur_texte(titre, 2 * t)) / 2, 10 * t, titre, 2 * t, BLANC, Some(OMBRE));
    let v = visibles(e);
    let place = ((h - 50 * t) / (10 * t)).max(1) as usize;
    let largeur = l - 16 * t;
    let mut rang = 0;
    'evenements: for ev in v.iter().skip(e.h.defilement) {
        let j = ev.date.rem_euclid(86400);
        let ligne = format!("{} {:02}:{:02}  {}  {}", jour(ev.date), j / 3600, j / 60 % 60, if ev.qui.is_empty() { "système" } else { &ev.qui }, ev.texte);
        let c = if ev.texte.contains("refus") { ROUGE } else { GRIS };
        // Une ligne trop longue continue en dessous, en retrait.
        let mut reste = ligne.as_str();
        let mut x = 8 * t;
        while !reste.is_empty() {
            if rang >= place {
                break 'evenements;
            }
            let mut fin = reste.len();
            while Image::largeur_texte(&reste[..fin], t) > largeur - (x - 8 * t) {
                fin = reste[..fin].char_indices().last().map_or(0, |(k, _)| k);
                if let Some(k) = reste[..fin].rfind(' ').filter(|&k| k > 0) {
                    fin = k;
                }
            }
            if fin == 0 {
                fin = reste.chars().next().map_or(reste.len(), char::len_utf8);
            }
            im.texte(x, 34 * t + rang as i32 * 10 * t, &reste[..fin], t, c, None);
            reste = reste[fin..].trim_start();
            x = 8 * t + Image::largeur_texte("2026-12-17 20:59  ", t);
            rang += 1;
        }
    }
    let bas = format!("{} événements   Flèches, pages : défiler   Échap : retour", v.len());
    im.texte((l - Image::largeur_texte(&bas, t)) / 2, h - 12 * t, &bas, t, BLANC, Some(OMBRE));
}

/// La date d'un instant : « 2026-12-17 ».
fn jour(t: i64) -> String {
    // Jours depuis 1970 → date du calendrier (algorithme civil de H. Hinnant).
    let z = t.div_euclid(86400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn touche_journal(e: &mut Etat, usage: u32) {
    let n = visibles(e).len();
    match usage {
        T_ECHAP => e.ecran = Ecran::Habitants,
        T_BAS => e.h.defilement = (e.h.defilement + 1).min(n.saturating_sub(1)),
        T_HAUT => e.h.defilement = e.h.defilement.saturating_sub(1),
        T_PGBAS => e.h.defilement = (e.h.defilement + 20).min(n.saturating_sub(1)),
        T_PGHAUT => e.h.defilement = e.h.defilement.saturating_sub(20),
        _ => {}
    }
}

pub fn dessiner_formulaire_monde(e: &Etat, im: &mut Image) {
    im.assombrir();
    im.assombrir();
    let Some(f) = &e.h.form else { return };
    let (titre, lignes): (&str, Vec<String>) = match f.but {
        But::Entrer => {
            let noms: Vec<&str> = e.h.comptes.iter().map(|c| c.nom.as_str()).collect();
            ("Qui joue ?", vec![format!("Habitants : {}", noms.join(", "))])
        }
        But::Accueillir => ("Accueillir un habitant", vec![String::from("Il aura son sac, sa place, ses coffres. Échap : retour")]),
        But::Changer => ("Changer de mot de passe", vec![String::from("Échap : retour")]),
        But::Premier => ("", Vec::new()),
    };
    dessiner_formulaire(im, f, titre, &lignes);
}

/// Une touche dans un formulaire du monde.
pub fn touche_formulaire(e: &mut Etat, usage: u32, caractere: u32) {
    let Some(f) = &mut e.h.form else { return };
    // Personne ne quitte l'écran « qui joue ? » sans entrer.
    if usage == T_ECHAP && f.but != But::Entrer {
        e.h.form = None;
        e.ecran = Ecran::Habitants;
        return;
    }
    if f.touche(usage, caractere) {
        valider_monde(e);
    }
}

fn valider_monde(e: &mut Etat) {
    let Some(mut f) = e.h.form.take() else { return };
    let fini = match f.but {
        But::Accueillir => accueillir_habitant(e, &mut f),
        But::Changer => changer_mdp(e, &mut f),
        But::Entrer => {
            let nom = String::from(f.valeur(0));
            let mdp = f.champs[1].valeur.clone();
            entrer_monde(e, &mut f, &nom, &mdp)
        }
        But::Premier => true,
    };
    if fini {
        if f.but != But::Entrer {
            e.ecran = Ecran::Habitants;
        }
    } else {
        e.h.form = Some(f);
    }
}

/// Le gardien accueille un habitant : le même monde, la même clé, enveloppée sous son mot de passe à lui.
fn accueillir_habitant(e: &mut Etat, f: &mut Formulaire) -> bool {
    match controler_nouveau(f, &e.h.comptes) {
        Err(m) => {
            f.dire(m, true);
            false
        }
        Ok((nom, mdp)) => {
            let c = nouveau_compte(&nom, Role::Habitant, &mdp, &e.h.maitre);
            let mut t = Transaction::default();
            t.poser(comptes::cle_compte(&nom).as_bytes(), &c.coder());
            if surete::ecrire(&t.octets) < 0 {
                f.dire("Le magasin refuse d'écrire", true);
                return false;
            }
            e.h.comptes.push(c);
            noter(e, format!("habitant accueilli : {nom}"));
            e.dire(format!("{nom} habite maintenant ce monde"));
            true
        }
    }
}

fn changer_mdp(e: &mut Etat, f: &mut Formulaire) -> bool {
    let nom = e.h.nom.clone();
    let Some(i) = e.h.comptes.iter().position(|c| c.nom == nom) else { return true };
    if e.h.comptes[i].ouvrir(&f.champs[0].valeur).is_none() {
        noter(e, String::from("changement de mot de passe refusé (mot de passe actuel faux)"));
        f.dire("Mot de passe actuel faux", true);
        f.effacer_mdp();
        return false;
    }
    let (nouveau, encore) = (&f.champs[1].valeur, &f.champs[2].valeur);
    if !comptes::mdp_valide(nouveau) || !comptes::memes(nouveau, encore) {
        f.dire(if comptes::memes(nouveau, encore) { "Mot de passe : au moins 4 caractères" } else { "Les deux mots de passe ne sont pas les mêmes" }, true);
        return false;
    }
    let c = nouveau_compte(&nom, e.h.comptes[i].role, nouveau, &e.h.maitre);
    let mut t = Transaction::default();
    t.poser(comptes::cle_compte(&nom).as_bytes(), &c.coder());
    if surete::ecrire(&t.octets) < 0 {
        f.dire("Le magasin refuse d'écrire", true);
        return false;
    }
    e.h.comptes[i] = c;
    noter(e, String::from("mot de passe changé"));
    e.dire(String::from("Mot de passe changé"));
    true
}

/// C : l'habitant s'en va ; sa place et son sac sont enregistrés, l'écran demande qui joue.
pub fn fermer_session(e: &mut Etat) {
    enregistrer_joueur(e);
    noter(e, String::from("session fermée"));
    e.h.form = Some(Formulaire::new(But::Entrer));
    e.ecran = Ecran::Formulaire;
}

/// Écrit tout de suite la place et le sac de l'habitant qui joue.
fn enregistrer_joueur(e: &mut Etat) {
    // Ce qu'il tient retourne dans son sac.
    e.fermer();
    let mut t = Transaction::default();
    let p = Partie::de(&e.joueur, e.temps, e.choix, e.distance, e.hauteur).coder();
    t.poser(cle_partie(e).as_bytes(), &p);
    t.poser(sauvegarde::CLE_PARTIE, &p);
    let j = EtatJoueur { mode: e.mode, lit: e.lit, vital: e.vital, sac: e.sac.clone() }.coder();
    t.poser(cle_joueur(e).as_bytes(), &j);
    enregistrer(e, &mut t);
    // L'enregistreur peut être en train d'écrire : on attend qu'il ait fini (l'ordre des écritures compte).
    while !crate::enregistreur::libre() {
        (s().dormir)(2000);
    }
    surete::ecrire(&t.octets);
    e.partie_ecrite = p;
    e.joueur_ecrit = j;
}

fn entrer_monde(e: &mut Etat, f: &mut Formulaire, nom: &str, mdp: &str) -> bool {
    match verifier(&e.h.comptes, nom, mdp) {
        Some((maitre, role)) if maitre == e.h.maitre => {
            let ancien = core::mem::replace(&mut e.h.nom, String::from(nom));
            e.h.role = Some(role);
            noter(e, String::from("entrée"));
            if ancien != nom {
                reprendre_joueur(e);
            }
            crate::antenne::renommer(nom);
            e.ecran = Ecran::Jeu;
            e.dire(format!("Bienvenue, {nom}"));
            true
        }
        _ => {
            let connu = e.h.comptes.iter().any(|c| c.nom == nom);
            let qui = if comptes::nom_valide(nom) { String::from(nom) } else { String::from("?") };
            noter_pour(e, &qui, String::from(if connu { "connexion refusée (mot de passe faux)" } else { "connexion refusée (nom inconnu)" }));
            let manques = e.h.journal.iter().rev().take_while(|ev| ev.texte.starts_with("connexion refusée")).count() as u32;
            f.dire("Nom ou mot de passe faux", true);
            f.bloque = ns() + comptes::attente_apres(manques) * 1_000_000_000;
            f.effacer_mdp();
            false
        }
    }
}

/// Un autre habitant entre : sa place, son sac, sa vie (ou un nouveau venu au point d'apparition).
fn reprendre_joueur(e: &mut Etat) {
    let partie = surete::lire(cle_partie(e).as_bytes()).ok().flatten().as_deref().and_then(Partie::decoder);
    let joueur = surete::lire(cle_joueur(e).as_bytes()).ok().flatten().as_deref().and_then(EtatJoueur::decoder);
    match partie {
        Some(p) => {
            p.appliquer(&mut e.joueur);
            e.choix = usize::from(p.choix).min(8);
        }
        None => {
            let (x, y, z) = monde::generation::apparition(e.carte.graine);
            e.joueur.teleporter(x, y, z);
            e.choix = 0;
        }
    }
    match joueur {
        Some(j) => (e.mode, e.lit, e.vital, e.sac) = (j.mode, j.lit, j.vital, j.sac),
        None => (e.mode, e.lit, e.vital, e.sac) = (ModeJeu::Survie, None, Vital::default(), Inventaire::new(SAC)),
    }
    e.joueur.vol = e.joueur.vol && e.mode == ModeJeu::Creation;
    e.partie_ecrite.clear();
    e.joueur_ecrit.clear();
    journal!("Habitants : {} reprend sa place ({:.1}, {:.1}, {:.1}), mode {}\n", e.h.nom, e.joueur.x, e.joueur.y, e.joueur.z, ascii(e.mode.nom()));
}

// --- Essai automatique (option test-comptes) ----------------------------------------------------------------------

#[derive(Default)]
struct Essai {
    etape: u32,
    quand: u64,
    coffre: Position,
    visionneuse: Position,
    ecran: Position,
}

const MDP_BOB: &str = "mdp-de-bob-7";

/// Le gardien accueille bob, pose un coffre privé (au nom secret) sous une visionneuse, la rend publique (son
/// programme ne doit plus ouvrir le coffre), retire le son à un écran où tourne l'ardoise, puis laisse la place
/// à bob, qui ne peut ni ouvrir ni casser le coffre ; un mauvais mot de passe est refusé ; le gardien revient.
fn essai_avancer(e: &mut Etat) {
    let Some(mut x) = e.h.essai.take() else { return };
    if ns() < x.quand {
        e.h.essai = Some(x);
        return;
    }
    let mut attendre = 2_000_000_000;
    match x.etape {
        0 => {
            let mut f = Formulaire::new(But::Accueillir);
            f.champs[0].valeur = String::from("bob");
            f.champs[1].valeur = String::from(MDP_BOB);
            f.champs[2].valeur = String::from(MDP_BOB);
            accueillir_habitant(e, &mut f);
            // Un coffre et une visionneuse dessus, un écran à côté, devant le joueur.
            let f = |v: f64| monde::math::plancher64(v) as i32;
            let (px, py, pz) = (f(e.joueur.x), f(e.joueur.y), f(e.joueur.z));
            x.coffre = (px + 3, py, pz);
            x.visionneuse = (px + 3, py + 1, pz);
            x.ecran = (px + 3, py, pz + 2);
            for (p, b) in [(x.coffre, blocs::COFFRE), (x.visionneuse, blocs::VISIONNEUSE), (x.ecran, blocs::ECRAN)] {
                crate::jeu::changer(e, p.0, p.1, p.2, b);
                pose(e, p, b);
            }
            crate::bureau::nommer_coffre(e, x.coffre, "COFFRE-SECRET-ADA");
            crate::bureau::ecran_pose(e, x.ecran);
            crate::bureau::ecran_pose(e, x.visionneuse);
            crate::bureau::lancer(e, x.ecran, "ARDOISE.ELF");
            journal!("Comptes : essai, coffre {:?}, visionneuse {:?}, ecran {:?}\n", x.coffre, x.visionneuse, x.ecran);
            attendre = 4_000_000_000;
        }
        1 => {
            // La visionneuse devient publique : son programme repart et ne doit plus voir le coffre privé.
            changer_acces(e, x.visionneuse, |a| a.mode = Mode::Public);
            // L'écran perd le droit au son ; l'ardoise repart, puis on lui tape une ligne (elle sonne).
            changer_acces(e, x.ecran, |a| a.droits &= !comptes::D_SON);
            attendre = 4_000_000_000;
        }
        2 => {
            for (u, c) in [(0x17, 't'), (0x08, 'e'), (0x28, '\0')] {
                crate::bureau::touche_machine(e, x.ecran, u, true, c as u32);
                crate::bureau::touche_machine(e, x.ecran, u, false, 0);
            }
        }
        3 => {
            fermer_session(e);
            let mut f = Formulaire::new(But::Entrer);
            entrer_monde(e, &mut f, "bob", MDP_BOB);
            e.h.form = None;
        }
        4 => {
            // bob : le coffre d'ada lui est fermé.
            if peut(e, x.coffre) {
                journal!("Comptes : ERREUR, bob ouvre le coffre prive d'ada\n");
            } else {
                refuser(e, x.coffre, "ouverture");
            }
            if peut_casser(e, x.coffre) {
                journal!("Comptes : ERREUR, bob peut casser le coffre d'ada\n");
            } else {
                refuser(e, x.coffre, "casse");
            }
            if peut_changer(e, x.visionneuse) {
                journal!("Comptes : ERREUR, bob change les reglages de la visionneuse d'ada\n");
            }
            journal!("Comptes : bob a {} objet(s) dans son sac\n", e.sac.cases.iter().flatten().count());
        }
        5 => {
            fermer_session(e);
            let mut f = Formulaire::new(But::Entrer);
            entrer_monde(e, &mut f, "ada", "pas-le-bon");
            let ok = entrer_monde(e, &mut f, "ada", &compte_essai().map(|c| c.1).unwrap_or_default());
            e.h.form = None;
            journal!("Comptes : ada revient ({})\n", if ok { "entree" } else { "REFUSEE" });
        }
        _ => {
            let refus = e.h.journal.iter().filter(|ev| ev.texte.contains("refus")).count();
            journal!("Comptes : essai fini, {} evenements au journal dont {} refus, {} habitants\n", e.h.journal.len(), refus, e.h.comptes.len());
            // Le journal de sécurité, pour la capture.
            e.h.defilement = 0;
            e.ecran = Ecran::Journal;
            return;
        }
    }
    x.etape += 1;
    x.quand = ns() + attendre;
    e.h.essai = Some(x);
}
