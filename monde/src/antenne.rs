//! L'antenne du monde : visites entre amis (ouvrir son monde, visiter celui d'un autre), annonces sur le réseau
//! local. Le réseau passe par des tâches à part (le service `reseau` du noyau bloque) ; la boucle du jeu ne fait
//! que lire leurs événements et leur confier des messages.
//!
//! Le visiteur garde son propre monde de côté pendant la visite (rien de la visite n'est enregistré chez lui) et
//! le retrouve en partant. L'hôte applique les blocs changés par ses visiteurs (sauf coffres et machines) et les
//! relaie à tous.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use chiffre::canal::Canal;
use monde::blocs;
use monde::carte::Carte;
use monde::creatures::Faune;
use monde::joueur::Joueur;
use monde::rendu::Boite;
use monde::visite::{self, Message};
use services::reseau as r;

use crate::jeu::{Etat, ascii};
use crate::journal;
use crate::systeme::{ns, s};
use crate::travaux::Verrou;

// --- Service réseau du noyau ----------------------------------------------------------------------------------

fn reseau(op: u32, a: &mut [u64; 4], t: &mut [u8]) -> i64 {
    (s().reseau)(op, a, t.as_mut_ptr(), t.len())
}

fn ip_texte(ip: u64) -> String {
    alloc::format!("{}.{}.{}.{}", (ip >> 24) & 255, (ip >> 16) & 255, (ip >> 8) & 255, ip & 255)
}

pub fn lire_ip(s: &str) -> Option<u64> {
    let mut v = 0u64;
    let mut p = s.split('.');
    for _ in 0..4 {
        v = (v << 8) | u64::from(p.next()?.parse::<u8>().ok()?);
    }
    p.next().is_none().then_some(v)
}

/// Notre adresse (0 si on n'en a pas).
fn notre_ip() -> u64 {
    let mut e = services::appels::reseau::EtatReseau::default();
    let t = unsafe { core::slice::from_raw_parts_mut((&raw mut e).cast::<u8>(), size_of_val(&e)) };
    if reseau(r::ETAT, &mut [0; 4], t) < 0 || e.origine == 0 {
        return 0;
    }
    services::appels::reseau::ip_vers_nombre(e.ip)
}

fn hasard48() -> [u8; 48] {
    let mut h = [0u8; 48];
    for c in h.chunks_mut(8) {
        c.copy_from_slice(&(s().aleatoire)().to_le_bytes());
    }
    h
}

// --- Entre les tâches et la boucle du jeu -----------------------------------------------------------------------

enum Evt {
    Recu(u32, Message),
    Coupe(u32, String),
}

static EVTS: Verrou<VecDeque<Evt>> = Verrou::new(VecDeque::new());
/// Messages à envoyer, par lien ; un lien retiré d'ici est fermé par sa tâche.
static SORTIES: Verrou<BTreeMap<u32, VecDeque<Vec<u8>>>> = Verrou::new(BTreeMap::new());
/// Mondes voisins annoncés : adresse, port, nom, dernière annonce (ns).
static VOISINS: Verrou<Vec<(u64, u16, String, u64)>> = Verrou::new(Vec::new());
static LIENS: AtomicU32 = AtomicU32::new(1);
/// Change à chaque fermeture de l'hôte : la tâche d'écoute s'arrête.
static GENERATION_HOTE: AtomicU32 = AtomicU32::new(0);
static OUVERT: AtomicBool = AtomicBool::new(false);
static ANNONCES: AtomicBool = AtomicBool::new(false);
static NOM: Verrou<String> = Verrou::new(String::new());

fn envoyer(lien: u32, m: &Message) {
    let d = m.coder();
    SORTIES.avec(|s| {
        if let Some(f) = s.get_mut(&lien) {
            f.push_back(d);
        }
    });
}

/// Les annonces : diffuse la nôtre toutes les deux secondes (si le monde est ouvert) et écoute celles des autres.
extern "sysv64" fn tache_annonces(_: usize) {
    let mut t = alloc::vec![0u8; 512];
    let u = loop {
        let u = reseau(r::UDP_OUVRIR, &mut [u64::from(visite::PORT_ANNONCES), 0, 0, 0], &mut []);
        if u > 0 {
            break u as u64;
        }
        (s().dormir)(2_000_000);
    };
    let mut derniere = 0u64;
    loop {
        let maintenant = ns();
        if OUVERT.load(Ordering::Acquire) && maintenant - derniere > 2_000_000_000 {
            derniere = maintenant;
            let mut a = visite::annonce(&NOM.avec(|n| n.clone()), visite::PORT);
            reseau(r::UDP_ENVOYER, &mut [u, 0xFFFF_FFFF, u64::from(visite::PORT_ANNONCES), 0], &mut a);
        }
        let mut args = [u, 500, 0, 0];
        let n = reseau(r::UDP_RECEVOIR, &mut args, &mut t);
        if n > 0 {
            let (ip, nous) = (args[3] >> 16, notre_ip());
            if let Some((port, nom)) = visite::lire_annonce(&t[..n as usize])
                && ip != nous
            {
                VOISINS.avec(|v| {
                    v.retain(|x| x.0 != ip && ns() - x.3 < 10_000_000_000);
                    v.push((ip, port, nom, ns()));
                });
            }
        }
    }
}

/// L'écoute de l'hôte : chaque visiteur a sa tâche.
extern "sysv64" fn tache_hote(arg: usize) {
    let (code, generation) = *unsafe { Box::from_raw(arg as *mut (String, u32)) };
    let e = reseau(r::ECOUTER, &mut [u64::from(visite::PORT), 0, 0, 0], &mut []);
    if e < 0 {
        journal!("Antenne : port {} : erreur {}\n", visite::PORT, e);
        return;
    }
    while GENERATION_HOTE.load(Ordering::Acquire) == generation {
        let c = reseau(r::ACCEPTER, &mut [e as u64, 500, 0, 0], &mut []);
        if c > 0 {
            let lien = LIENS.fetch_add(1, Ordering::AcqRel);
            SORTIES.avec(|s| s.insert(lien, VecDeque::new()));
            let arg = Box::into_raw(Box::new((c as u64, lien, code.clone(), true, None::<Message>)));
            (s().lancer)(tache_lien, arg as usize);
        }
    }
    reseau(r::FERMER, &mut [e as u64, 0, 0, 0], &mut []);
}

/// Une connexion (chez l'hôte : un visiteur ; chez le visiteur : l'hôte).
extern "sysv64" fn tache_lien(arg: usize) {
    let (c, lien, code, hote, premier) = *unsafe { Box::from_raw(arg as *mut (u64, u32, String, bool, Option<Message>)) };
    let raison = lien_vivre(c, lien, &code, hote, premier);
    reseau(r::FERMER, &mut [c, 0, 0, 0], &mut []);
    SORTIES.avec(|s| s.remove(&lien));
    EVTS.avec(|e| e.push_back(Evt::Coupe(lien, raison)));
}

fn lien_vivre(c: u64, lien: u32, code: &str, hote: bool, premier: Option<Message>) -> String {
    let mut canal = Canal::new(code.as_bytes(), &hasard48(), hote);
    let mut b = canal.bonjour();
    if reseau(r::ECRIRE, &mut [c, 0, 0, 0], &mut b) < 0 {
        return "coupé".into();
    }
    let mut premier = premier;
    let mut t = alloc::vec![0u8; 32768];
    let debut = ns();
    loop {
        // À envoyer.
        if canal.pret() {
            if let Some(m) = premier.take() {
                let mut d = canal.sceller(&m.coder());
                reseau(r::ECRIRE, &mut [c, 0, 0, 0], &mut d);
            }
            let Some(lot) = SORTIES.avec(|s| s.get_mut(&lien).map(|f| f.drain(..).collect::<Vec<_>>())) else {
                return "fermé".into();
            };
            for m in lot {
                let mut d = canal.sceller(&m);
                if reseau(r::ECRIRE, &mut [c, 0, 0, 0], &mut d) < 0 {
                    return "coupé".into();
                }
            }
        } else if ns() - debut > 10_000_000_000 {
            return "pas de réponse".into();
        }
        // Reçu.
        let n = reseau(r::LIRE, &mut [c, 20, 0, 0], &mut t);
        if n == 0 {
            return "l'autre a fermé".into();
        }
        if n == -services::appels::EVIDE {
            continue;
        }
        if n < 0 {
            return "coupé".into();
        }
        match canal.recevoir(&t[..n as usize]) {
            Ok(ms) => {
                for m in ms {
                    match Message::decoder(&m) {
                        Some(m) => EVTS.avec(|e| e.push_back(Evt::Recu(lien, m))),
                        None => return "message illisible".into(),
                    }
                }
            }
            Err(chiffre::canal::ErreurCanal::MauvaisCode) => return "mauvais code".into(),
            Err(x) => return alloc::format!("{:?}", x),
        }
    }
}

/// Une visite : se connecter à l'hôte.
extern "sysv64" fn tache_visite(arg: usize) {
    let (ip, port, code, lien, nom) = *unsafe { Box::from_raw(arg as *mut (u64, u16, String, u32, String)) };
    let c = reseau(r::CONNECTER, &mut [ip, u64::from(port), 5000, 0], &mut []);
    if c < 0 {
        SORTIES.avec(|s| s.remove(&lien));
        EVTS.avec(|e| e.push_back(Evt::Coupe(lien, alloc::format!("{} injoignable ({})", ip_texte(ip), services::appels::nom_erreur(c)))));
        return;
    }
    let bonjour = Message::Bonjour { version: visite::VERSION, nom };
    let arg = Box::into_raw(Box::new((c as u64, lien, code, false, Some(bonjour))));
    tache_lien(arg as usize);
}

// --- L'état de l'antenne dans le monde --------------------------------------------------------------------------

/// Un autre joueur présent : chez l'hôte, un visiteur ; chez le visiteur, l'hôte (0) et les autres visiteurs.
pub struct Autre {
    pub lien: u32,
    pub nom: String,
    pub pos: (f32, f32, f32),
    pub lacet: f32,
    pub pas: f32,
}

/// Le monde du visiteur, gardé de côté pendant la visite.
pub struct Sejour {
    carte: Carte,
    coffres: BTreeMap<(i32, i32, i32), monde::inventaire::Inventaire>,
    faune: Faune,
    b: crate::bureau::Bureau,
    k: crate::courant::Courant,
    joueur: Joueur,
    temps: f32,
}

#[derive(Default)]
pub struct Antenne {
    /// Monde ouvert aux visites, avec ce code.
    pub code_hote: Option<String>,
    pub autres: BTreeMap<u8, Autre>,
    /// Visite en cours : le lien vers l'hôte, et le monde reçu jusqu'ici.
    pub lien_hote: Option<u32>,
    recu: Option<(u32, f32, (f32, f32, f32), f32, Vec<((i32, i32), Vec<(u16, u8)>)>)>,
    pub sejour: Option<Box<Sejour>>,
    pub hote_nom: String,
    applique: bool,
    envoi: u64,
    derniere: (f32, f32, f32, f32),
    lance: bool,
    /// Essai automatique (option test-visite=CODE) : étape et instant.
    essai: Option<(u8, u64, String)>,
    /// Essai de la machine (option test-antenne=…) : où elle est, les commandes qui restent, prochaine frappe.
    essai_machine: Option<((i32, i32, i32), VecDeque<String>, u64)>,
}

pub fn nom() -> String {
    NOM.avec(|n| n.clone())
}

/// Un autre habitant joue : c'est son nom que les voisins voient (sauf nom fixé par l'option `nom=`).
pub fn renommer(nom: &str) {
    if !s().options().split_ascii_whitespace().any(|o| o.starts_with("nom=")) {
        NOM.avec(|n| *n = String::from(nom));
    }
}

/// Au démarrage du monde : le nom du joueur et la tâche des annonces.
pub fn preparer(e: &mut Etat) {
    let nom = s()
        .options()
        .split_ascii_whitespace()
        .find_map(|o| o.strip_prefix("nom="))
        .map(String::from)
        .or_else(|| e.h.actif.then(|| e.h.nom.clone()))
        .unwrap_or_else(|| alloc::format!("Voxelien-{:04X}", (s().aleatoire)() as u16));
    NOM.avec(|n| *n = nom);
    if !ANNONCES.swap(true, Ordering::AcqRel) {
        (s().lancer)(tache_annonces, 0);
    }
    if let Some(code) = s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix("antenne-hote=")) {
        let _ = ouvrir(e, code);
    }
    if let Some(code) = s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix("test-visite=")) {
        e.a.essai = Some((0, ns(), String::from(code)));
    }
    if let Some(c) = s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix("test-antenne=")) {
        poser_machine_essai(e, c);
    }
    e.a.lance = true;
}

/// Ouvre le monde aux visites.
pub fn ouvrir(e: &mut Etat, code: &str) -> Result<(), &'static str> {
    if e.a.sejour.is_some() || e.a.lien_hote.is_some() {
        return Err("en visite");
    }
    if code.len() < 3 {
        return Err("code trop court");
    }
    fermer(e);
    let g = GENERATION_HOTE.load(Ordering::Acquire);
    (s().lancer)(tache_hote, Box::into_raw(Box::new((String::from(code), g))) as usize);
    e.a.code_hote = Some(String::from(code));
    OUVERT.store(true, Ordering::Release);
    journal!("Antenne : monde ouvert aux visites (port {}), nom {}\n", visite::PORT, ascii(&nom()));
    e.dire(alloc::format!("Monde ouvert aux visites, code {}", code));
    Ok(())
}

/// Ferme le monde aux visites ; les visiteurs partent.
pub fn fermer(e: &mut Etat) {
    if e.a.code_hote.take().is_some() {
        GENERATION_HOTE.fetch_add(1, Ordering::AcqRel);
        OUVERT.store(false, Ordering::Release);
        for a in e.a.autres.values() {
            envoyer(a.lien, &Message::AuRevoir);
        }
        let liens: Vec<u32> = e.a.autres.values().map(|a| a.lien).collect();
        e.a.autres.clear();
        // Les tâches ferment leurs liens une fois leurs derniers messages partis.
        (s().dormir)(50_000);
        SORTIES.avec(|s| {
            for l in liens {
                s.remove(&l);
            }
        });
        journal!("Antenne : monde ferme aux visites\n");
    }
}

/// Visite le monde de `ip:port`.
pub fn visiter(e: &mut Etat, ip: u64, port: u16, code: &str) -> Result<(), &'static str> {
    if e.a.lien_hote.is_some() {
        return Err("déjà en visite");
    }
    fermer(e);
    let lien = LIENS.fetch_add(1, Ordering::AcqRel);
    SORTIES.avec(|s| s.insert(lien, VecDeque::new()));
    e.a.lien_hote = Some(lien);
    e.a.recu = None;
    journal!("Antenne : visite de {}:{}\n", ip_texte(ip), port);
    let arg = Box::into_raw(Box::new((ip, port, String::from(code), lien, nom())));
    (s().lancer)(tache_visite, arg as usize);
    Ok(())
}

/// Quitte la visite en cours.
pub fn quitter(e: &mut Etat) {
    if let Some(l) = e.a.lien_hote.take() {
        envoyer(l, &Message::AuRevoir);
        (s().dormir)(50_000);
        SORTIES.avec(|s| s.remove(&l));
        finir_sejour(e, "vous êtes rentré");
    }
}

/// Les mondes voisins annoncés : (adresse, port, nom).
pub fn voisins() -> Vec<(u64, u16, String)> {
    VOISINS.avec(|v| v.iter().filter(|x| ns() - x.3 < 10_000_000_000).map(|x| (x.0, x.1, x.2.clone())).collect())
}

/// L'état, en texte (pour la machine antenne).
pub fn etat_texte(e: &Etat) -> String {
    let mut t = String::new();
    let ip = notre_ip();
    t += &alloc::format!("nom {}\nadresse {}\n", nom(), if ip == 0 { String::from("aucune") } else { ip_texte(ip) });
    match (&e.a.code_hote, e.a.lien_hote) {
        (Some(c), _) => t += &alloc::format!("ouvert code {}\n", c),
        (_, Some(_)) if e.a.sejour.is_some() => t += &alloc::format!("visite {}\n", e.a.hote_nom),
        (_, Some(_)) => t += "visite en route\n",
        _ => t += "ferme\n",
    }
    for (id, a) in &e.a.autres {
        t += &alloc::format!("present {} {}\n", id, a.nom);
    }
    for (ip, port, nom) in voisins() {
        t += &alloc::format!("voisin {}:{} {}\n", ip_texte(ip), port, nom);
    }
    t
}

fn commencer_sejour(e: &mut Etat, graine: u32, temps: f32, ap: (f32, f32, f32), colonnes: Vec<((i32, i32), Vec<(u16, u8)>)>) {
    let mut carte = Carte::new(graine);
    let n = colonnes.len();
    for (c, m) in colonnes {
        carte.reprendre(c.0, c.1, m);
    }
    let joueur = Joueur::new((f64::from(ap.0), f64::from(ap.1) + monde::joueur::YEUX, f64::from(ap.2)));
    let sejour = Sejour {
        carte: core::mem::replace(&mut e.carte, carte),
        coffres: core::mem::take(&mut e.coffres),
        faune: core::mem::replace(&mut e.faune, Faune::new((s().aleatoire)())),
        b: core::mem::take(&mut e.b),
        k: core::mem::take(&mut e.k),
        joueur: core::mem::replace(&mut e.joueur, joueur),
        temps: e.temps,
    };
    e.joueur.vol = sejour.joueur.vol;
    e.temps = temps;
    e.a.sejour = Some(Box::new(sejour));
    journal!("Antenne : visite commencee chez {} (graine {:#010x}, {} colonnes changees)\n", ascii(&e.a.hote_nom), graine, n);
    e.dire(alloc::format!("Bienvenue chez {}", e.a.hote_nom));
}

fn finir_sejour(e: &mut Etat, raison: &str) {
    e.a.autres.clear();
    e.a.recu = None;
    if let Some(sj) = e.a.sejour.take() {
        let sj = *sj;
        e.carte = sj.carte;
        e.coffres = sj.coffres;
        e.faune = sj.faune;
        e.b = sj.b;
        e.k = sj.k;
        e.joueur = sj.joueur;
        e.temps = sj.temps;
        journal!("Antenne : visite finie ({})\n", ascii(raison));
        e.dire(alloc::format!("Retour chez vous : {}", raison));
    } else {
        journal!("Antenne : visite impossible ({})\n", ascii(raison));
        e.dire(alloc::format!("Visite impossible : {}", raison));
    }
}

/// Un bloc a changé dans le monde (appelé par `jeu::changer`) : les autres le voient.
pub fn bloc_change(e: &mut Etat, x: i32, y: i32, z: i32, b: u8) {
    if e.a.applique {
        return;
    }
    let m = Message::Bloc { x, y, z, b };
    if e.a.code_hote.is_some() {
        for a in e.a.autres.values() {
            envoyer(a.lien, &m);
        }
    } else if let (Some(l), Some(_)) = (e.a.lien_hote, &e.a.sejour) {
        envoyer(l, &m);
    }
}

/// Un bloc changé par un autre : chez l'hôte, comme s'il l'avait changé lui-même (ses circuits réagissent) ;
/// chez le visiteur, seulement posé (les circuits tournent chez l'hôte).
fn appliquer(e: &mut Etat, x: i32, y: i32, z: i32, b: u8) {
    if e.a.sejour.is_some() {
        if e.carte.poser(x, y, z, b) {
            e.carte.a_remailler(x >> 4, z >> 4);
        }
        return;
    }
    e.a.applique = true;
    crate::jeu::changer(e, x, y, z, b);
    e.a.applique = false;
}

/// Un bloc qu'un visiteur n'a pas le droit de changer chez l'hôte.
fn protege(b: u8) -> bool {
    blocs::contenant(b) || blocs::machine(b) || b == blocs::TIGE
}

/// À chaque image : les événements du réseau, et notre position aux autres.
pub fn avancer(e: &mut Etat, dt: f32) {
    if !e.a.lance {
        return;
    }
    let evts: Vec<Evt> = EVTS.avec(|q| q.drain(..).collect());
    for ev in evts {
        if e.a.code_hote.is_some() {
            evt_hote(e, ev);
        } else {
            evt_visiteur(e, ev);
        }
    }
    for a in e.a.autres.values_mut() {
        a.pas += dt * 6.0;
    }
    // Notre position, dix fois par seconde (si elle a changé, ou chaque seconde).
    let t = ns();
    let p = (e.joueur.x as f32, e.joueur.y as f32, e.joueur.z as f32, e.joueur.lacet);
    if (t - e.a.envoi > 100_000_000 && p != e.a.derniere) || t - e.a.envoi > 1_000_000_000 {
        let m = Message::Position { id: 0, x: p.0, y: p.1, z: p.2, lacet: p.3 };
        if e.a.code_hote.is_some() {
            for a in e.a.autres.values() {
                envoyer(a.lien, &m);
            }
        } else if let (Some(l), Some(_)) = (e.a.lien_hote, &e.a.sejour) {
            envoyer(l, &m);
        }
        e.a.envoi = t;
        e.a.derniere = p;
    }
    essai(e);
    essai_machine(e);
}

/// Pose une antenne sur un coffre, devant le joueur à gauche, et y tapera les commandes (`;` entre deux, `_`
/// pour une espace, `~N` : attendre N secondes, `!voir` : prendre son écran en main).
fn poser_machine_essai(e: &mut Etat, commandes: &str) {
    e.joueur.lacet = 0.0;
    e.joueur.tangage = -0.1;
    let (x, y, z) = e.joueur.yeux();
    let (x, y, z) = (monde::math::plancher64(x) as i32 - 2, monde::math::plancher64(y) as i32, monde::math::plancher64(z) as i32 - 3);
    crate::jeu::changer(e, x, y - 1, z, blocs::COFFRE);
    let _ = e.coffre((x, y - 1, z));
    e.coffre_change((x, y - 1, z));
    crate::jeu::changer(e, x, y, z, blocs::ANTENNE);
    crate::bureau::ecran_pose(e, (x, y, z));
    let liste = commandes.split(';').filter(|c| !c.is_empty()).map(|c| c.replace('_', " ")).collect();
    journal!("Antenne : essai de la machine en {} {} {}\n", x, y, z);
    e.a.essai_machine = Some(((x, y, z), liste, ns() + 4_000_000_000));
}

fn essai_machine(e: &mut Etat) {
    let Some((p, liste, quand)) = &mut e.a.essai_machine else { return };
    if ns() < *quand || e.a.sejour.is_some() {
        return;
    }
    let p = *p;
    let Some(c) = liste.pop_front() else {
        e.a.essai_machine = None;
        return;
    };
    if let Some(n) = c.strip_prefix('~').and_then(|n| n.parse::<u64>().ok()) {
        *quand = ns() + n * 1_000_000_000;
        return;
    }
    if c == "!voir" {
        // Prend l'écran en main (pour la capture).
        *quand = ns() + 1_000_000_000;
        e.ecran = crate::jeu::Ecran::Machine(p);
        return;
    }
    *quand = ns() + 3_000_000_000;
    journal!("Antenne : essai, tape {}\n", ascii(&c));
    crate::bureau::taper(e, p, &alloc::format!("{}\n", c));
}

fn evt_hote(e: &mut Etat, ev: Evt) {
    let lien = match &ev {
        Evt::Recu(l, _) | Evt::Coupe(l, _) => *l,
    };
    let id = e.a.autres.iter().find(|(_, a)| a.lien == lien).map(|(i, _)| *i);
    match (ev, id) {
        (Evt::Recu(_, Message::Bonjour { version, nom }), None) => {
            if version != visite::VERSION {
                envoyer(lien, &Message::AuRevoir);
                return;
            }
            let Some(id) = (1..=250u8).find(|i| !e.a.autres.contains_key(i)) else { return };
            journal!("Antenne : {} arrive (visiteur {})\n", ascii(&nom), id);
            e.dire(alloc::format!("{} visite votre monde", nom));
            // Il apparaît à trois pas devant l'hôte, tourné vers lui.
            let l = e.joueur.lacet;
            let (ax, az) = (e.joueur.x - 3.0 * f64::from(monde::math::sin(l)), e.joueur.z - 3.0 * f64::from(monde::math::cos(l)));
            let (bx, bz) = (monde::math::plancher64(ax) as i32, monde::math::plancher64(az) as i32);
            let mut y = 62;
            while y > 1 && !blocs::solide(e.carte.bloc(bx, y, bz)) {
                y -= 1;
            }
            let ap = (ax as f32, (y + 1) as f32, az as f32);
            envoyer(lien, &Message::Arrivee { id: 0, nom: nom_() });
            let colonnes: Vec<_> = e.carte.modifications().map(|(c, m)| (c, m.to_vec())).collect();
            let tour = 2.0 * core::f32::consts::PI;
            for m in visite::monde_en_messages(e.carte.graine, e.temps, ap, (l + tour / 2.0) % tour, colonnes.into_iter()) {
                envoyer(lien, &m);
            }
            for (i, a) in &e.a.autres {
                envoyer(lien, &Message::Arrivee { id: *i, nom: a.nom.clone() });
                envoyer(lien, &Message::Position { id: *i, x: a.pos.0, y: a.pos.1, z: a.pos.2, lacet: a.lacet });
                envoyer(a.lien, &Message::Arrivee { id, nom: nom.clone() });
            }
            e.a.autres.insert(id, Autre { lien, nom, pos: ap, lacet: 0.0, pas: 0.0 });
            e.a.envoi = 0;
        }
        (Evt::Recu(_, Message::Position { x, y, z, lacet, .. }), Some(id)) => {
            if let Some(a) = e.a.autres.get_mut(&id) {
                a.pos = (x, y, z);
                a.lacet = lacet;
            }
            for (i, a) in &e.a.autres {
                if *i != id {
                    envoyer(a.lien, &Message::Position { id, x, y, z, lacet });
                }
            }
        }
        (Evt::Recu(_, Message::Bloc { x, y, z, b }), Some(id)) => {
            let avant = e.carte.bloc(x, y, z);
            let permis = (b as usize) < blocs::NOMBRE && (0..64).contains(&y) && !protege(avant) && !protege(b);
            if permis {
                journal!("Antenne : {} change le bloc {} {} {} en {}\n", ascii(&e.a.autres[&id].nom), x, y, z, ascii(blocs::NOMS[b as usize]));
                // Appliqué ici sans écho vers lui, puis relayé aux autres.
                appliquer(e, x, y, z, b);
                for (i, a) in &e.a.autres {
                    if *i != id {
                        envoyer(a.lien, &Message::Bloc { x, y, z, b });
                    }
                }
            } else {
                envoyer(lien, &Message::Bloc { x, y, z, b: avant });
            }
        }
        (Evt::Recu(_, Message::Parole { texte, .. }), Some(id)) => {
            let nom = e.a.autres[&id].nom.clone();
            journal!("Antenne : {} dit {}\n", ascii(&nom), ascii(&texte));
            e.dire(alloc::format!("{} : {}", nom, texte));
            for (i, a) in &e.a.autres {
                if *i != id {
                    envoyer(a.lien, &Message::Parole { id, texte: texte.clone() });
                }
            }
        }
        (Evt::Recu(_, Message::AuRevoir), Some(id)) | (Evt::Coupe(_, _), Some(id)) => {
            let a = e.a.autres.remove(&id).unwrap();
            journal!("Antenne : {} part\n", ascii(&a.nom));
            e.dire(alloc::format!("{} est parti", a.nom));
            SORTIES.avec(|s| s.remove(&a.lien));
            for o in e.a.autres.values() {
                envoyer(o.lien, &Message::Parti { id });
            }
        }
        // Un lien qui n'a jamais dit bonjour (mauvais code, autre programme), ou déjà parti.
        (Evt::Coupe(_, raison), None) if raison != "fermé" => journal!("Antenne : lien refuse ({})\n", ascii(&raison)),
        _ => {}
    }
}

fn nom_() -> String {
    nom()
}

fn evt_visiteur(e: &mut Etat, ev: Evt) {
    match ev {
        Evt::Recu(l, m) if Some(l) == e.a.lien_hote => match m {
            Message::Monde { graine, temps, apparition, lacet } => e.a.recu = Some((graine, temps, apparition, lacet, Vec::new())),
            Message::Colonnes(c) => {
                if let Some(r) = &mut e.a.recu {
                    r.4.extend(c);
                }
            }
            Message::Pret => {
                if let Some((g, t, ap, lacet, c)) = e.a.recu.take() {
                    commencer_sejour(e, g, t, ap, c);
                    e.joueur.lacet = lacet;
                }
            }
            Message::Arrivee { id, nom } => {
                if id == 0 {
                    e.a.hote_nom = nom.clone();
                }
                e.a.autres.insert(id, Autre { lien: l, nom, pos: (0.0, -100.0, 0.0), lacet: 0.0, pas: 0.0 });
            }
            Message::Position { id, x, y, z, lacet } => {
                if let Some(a) = e.a.autres.get_mut(&id) {
                    a.pos = (x, y, z);
                    a.lacet = lacet;
                }
            }
            Message::Bloc { x, y, z, b } if e.a.sejour.is_some() && (b as usize) < blocs::NOMBRE => appliquer(e, x, y, z, b),
            Message::Parole { id, texte } => {
                let nom = e.a.autres.get(&id).map_or(String::from("?"), |a| a.nom.clone());
                journal!("Antenne : {} dit {}\n", ascii(&nom), ascii(&texte));
                e.dire(alloc::format!("{} : {}", nom, texte));
            }
            Message::Parti { id } => {
                if let Some(a) = e.a.autres.remove(&id) {
                    e.dire(alloc::format!("{} est parti", a.nom));
                }
            }
            Message::AuRevoir => {
                e.a.lien_hote = None;
                SORTIES.avec(|s| s.remove(&l));
                finir_sejour(e, "l'hôte a fermé son monde");
            }
            _ => {}
        },
        Evt::Coupe(l, raison) if Some(l) == e.a.lien_hote => {
            e.a.lien_hote = None;
            finir_sejour(e, &raison);
        }
        _ => {}
    }
}

/// Dit quelque chose aux autres.
pub fn parler(e: &mut Etat, texte: &str) {
    let m = Message::Parole { id: 0, texte: String::from(texte) };
    if e.a.code_hote.is_some() {
        for a in e.a.autres.values() {
            envoyer(a.lien, &m);
        }
    } else if let Some(l) = e.a.lien_hote {
        envoyer(l, &m);
    }
}

/// En visite : rien n'est enregistré chez le visiteur.
pub fn en_visite(e: &Etat) -> bool {
    e.a.sejour.is_some() || e.a.lien_hote.is_some()
}

/// Les autres joueurs, à dessiner.
pub fn boites(e: &Etat, cam: (f64, f64, f64), sortie: &mut Vec<Boite>) {
    for (id, a) in &e.a.autres {
        if a.pos.1 > -50.0 {
            visite::boites_visiteur(&e.carte, *id, a.pos, a.lacet, a.pas, cam, sortie);
        }
    }
}

/// Essai automatique du visiteur (option test-visite=CODE) : trouve un monde voisin, le visite, pose un bloc,
/// parle, puis rentre.
fn essai(e: &mut Etat) {
    let Some((etape, depuis, code)) = e.a.essai.clone() else { return };
    let t = ns();
    let attendre = |ms: u64| t - depuis > ms * 1_000_000;
    let suivant = |e: &mut Etat, k: u8| e.a.essai = Some((k, ns(), code.clone()));
    match etape {
        0 => {
            if e.a.lien_hote.is_some() {
                // Visite demandée par la machine antenne.
                suivant(e, 1);
            } else if code == "-" {
            } else if let Some((ip, port, nom)) = voisins().into_iter().next() {
                journal!("Antenne : essai, monde voisin {} a {}:{}\n", ascii(&nom), ip_texte(ip), port);
                let _ = visiter(e, ip, port, &code);
                suivant(e, 1);
            } else if attendre(60_000) {
                journal!("Antenne : essai, aucun monde voisin\n");
                e.a.essai = None;
            }
        }
        1 if e.a.sejour.is_some() && attendre(3000) => {
            // Une colonne de briques devant soi, à hauteur du sol.
            let (x, z) = (e.joueur.x as i32 + 2, e.joueur.z as i32);
            let mut y = 63;
            while y > 1 && e.carte.bloc(x, y, z) == blocs::AIR {
                y -= 1;
            }
            journal!("Antenne : essai, briques posees en {} {} {}\n", x, y + 1, z);
            crate::jeu::changer(e, x, y + 1, z, blocs::BRIQUES);
            crate::jeu::changer(e, x, y + 2, z, blocs::BRIQUES);
            parler(e, "Bonjour de la visite !");
            suivant(e, 2);
        }
        1 if attendre(30_000) => {
            journal!("Antenne : essai, visite pas commencee\n");
            e.a.essai = None;
        }
        2 if attendre(15_000) => {
            journal!("Antenne : essai, {} joueurs vus, retour\n", e.a.autres.len());
            quitter(e);
            suivant(e, 3);
        }
        3 if attendre(1000) => {
            journal!("Antenne : essai fini, de retour chez soi (graine {:#010x})\n", e.carte.graine);
            e.a.essai = None;
        }
        _ => {}
    }
}
