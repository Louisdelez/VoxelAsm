//! Le monde devient le bureau (phase H) : documents en objets, coffres-dossiers étiquetés et reliés, index,
//! incinérateur, quai d'échange (clé USB ↔ coffre) et écrans où tournent les programmes.
//!
//! Tout l'état est dans [`Bureau`] (champ `b` de l'état du jeu) ; les fonctions d'ici le changent à la demande
//! de la boucle du jeu et de l'interface, et préparent ce qui doit aller dans le magasin.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use monde::blocs::{COFFRE, ECRAN};
use monde::dessin::Image;
use monde::documents::{self, Doc, Etiquette, Genre, Jete, Position};
use monde::inventaire::{Inventaire, Pile};
use monde::math::{V3, v3};
use monde::objets;
use monde::rendu::{self, Panneau, Scene};
use monde::sauvegarde::Transaction;
use services::{Entree, ImageProgramme, PROGRAMME_FINI, PROGRAMME_INCONNU};

use crate::jeu::{Ecran, Etat, ascii, changer};
use crate::journal;
use crate::lecture;
use crate::systeme::{ns, s};
use crate::travaux::{self, Fini, Travail};

/// Dossier des programmes qu'un écran peut lancer.
pub const PROGRAMMES: &str = "/SYSTEME/PROGRAMMES";
/// Plus loin que ça, l'image d'un écran n'est plus reprise.
const VUE_ECRAN: f64 = 48.0;
pub const PREFIXE_ECRANS: &[u8] = b"monde/ecrans/";

/// Un écran posé : le programme qui y tourne et son image.
pub struct Machine {
    /// Programme (`/SYSTEME/PROGRAMMES/NOM.ELF`), vide si aucun n'a été choisi.
    pub chemin: String,
    /// Face qui montre l'image : 0 +x, 1 −x, 2 +z, 3 −z.
    pub face: u8,
    pub pid: Option<u64>,
    pub image: Vec<u32>,
    pub l: usize,
    pub h: usize,
    pub numero: u64,
    pub tuiles: Vec<[u32; 256]>,
    /// Ce qu'on dit de lui (arrêté, code…).
    pub etat: String,
}

/// Le quai d'échange ouvert : la clé et le dossier qu'on y regarde.
#[derive(Default)]
pub struct Quai {
    pub volume: Option<String>,
    pub dossier: String,
    pub entrees: Vec<(String, bool, u64)>,
    pub attente: bool,
}

/// Ce que trouve l'index.
pub struct Trouve {
    pub doc: u32,
    pub lieu: String,
    pub coffre: Option<Position>,
}

#[derive(Default)]
pub struct Bureau {
    pub docs: BTreeMap<u32, Doc>,
    /// Texte des carnets (pour les lire et l'index).
    pub textes: BTreeMap<u32, String>,
    prochain: u32,
    docs_changes: BTreeSet<u32>,
    docs_brules: Vec<Doc>,
    pub etiquettes: BTreeMap<Position, Etiquette>,
    etiquettes_changees: BTreeSet<Position>,
    pub corbeille: Vec<Jete>,
    pub corbeille_changee: bool,
    pub machines: BTreeMap<Position, Machine>,
    machines_changees: BTreeSet<Position>,
    /// Essai du caisson : l'écran à prendre en main dès qu'il montre une image.
    pub essai_ecran: Option<Position>,
    /// Coffre que l'index montre (chemin affiché).
    pub guide: Option<(Position, String)>,
    /// Coffre où une ficelle est attachée.
    pub lien: Option<Position>,
    /// Texte en cours de frappe (carnet, nom de coffre, recherche).
    pub saisie: String,
    /// Le nom du coffre ouvert est en cours de frappe.
    pub edition: bool,
    pub quai: Quai,
    pub programmes: Vec<String>,
    pub trouves: Vec<Trouve>,
    /// Écran pris en main : position du curseur sur l'image du programme, boutons.
    pub curseur: (f32, f32),
    pub boutons: u32,
    veille: Vec<[u32; 256]>,
    verifie: u64,
    pub essai: Option<Essai>,
}

// --- Reprise et enregistrement ----------------------------------------------------------------------------------

/// Ce que le magasin rend du bureau.
#[derive(Default)]
pub struct RepriseBureau {
    pub docs: Vec<Doc>,
    pub textes: Vec<(u32, String)>,
    pub etiquettes: Vec<(Position, Etiquette)>,
    pub corbeille: Vec<Jete>,
    pub ecrans: Vec<(Position, u8, String)>,
}

pub fn coder_ecran(face: u8, chemin: &str) -> Vec<u8> {
    let mut d = vec![face];
    d.extend_from_slice(chemin.as_bytes());
    d
}

pub fn decoder_ecran(d: &[u8]) -> Option<(u8, String)> {
    let (&face, reste) = d.split_first()?;
    let chemin = String::from(core::str::from_utf8(reste).ok()?);
    (face < 4).then_some((face, chemin))
}

pub fn cle_ecran(p: Position) -> String {
    format!("monde/ecrans/{},{},{}", p.0, p.1, p.2)
}

impl Bureau {
    pub fn reprendre(&mut self, r: RepriseBureau) {
        for d in r.docs {
            self.prochain = self.prochain.max(d.id);
            self.docs.insert(d.id, d);
        }
        self.textes = r.textes.into_iter().collect();
        self.etiquettes = r.etiquettes.into_iter().collect();
        self.corbeille = r.corbeille;
        for (p, face, chemin) in r.ecrans {
            self.machines.insert(p, Machine::new(face, chemin));
        }
    }

    /// Ce qui a changé, dans la transaction de l'enregistreur.
    pub fn enregistrer(&mut self, t: &mut Transaction) {
        for id in core::mem::take(&mut self.docs_changes) {
            let Some(d) = self.docs.get(&id) else { continue };
            if let Some(texte) = self.textes.get(&id) {
                t.poser(documents::cle_morceau(id, 0).as_bytes(), texte.as_bytes());
            }
            t.poser(documents::cle_doc(id).as_bytes(), &d.coder());
        }
        for d in core::mem::take(&mut self.docs_brules) {
            t.supprimer(documents::cle_doc(d.id).as_bytes());
            for k in 0..d.morceaux().max(1) {
                t.supprimer(documents::cle_morceau(d.id, k).as_bytes());
            }
        }
        for p in core::mem::take(&mut self.etiquettes_changees) {
            let cle = documents::cle_etiquette(p);
            match self.etiquettes.get(&p) {
                Some(e) => t.poser(cle.as_bytes(), &e.coder()),
                None => t.supprimer(cle.as_bytes()),
            }
        }
        if core::mem::take(&mut self.corbeille_changee) {
            t.poser(documents::CLE_CORBEILLE, &documents::coder_corbeille(&self.corbeille));
        }
        for p in core::mem::take(&mut self.machines_changees) {
            let cle = cle_ecran(p);
            match self.machines.get(&p) {
                Some(m) => t.poser(cle.as_bytes(), &coder_ecran(m.face, &m.chemin)),
                None => t.supprimer(cle.as_bytes()),
            }
        }
    }
}

/// Date de la machine (secondes depuis 1970), 0 si l'horloge est inconnue.
pub fn date() -> i64 {
    (s().date)().max(0)
}

/// Un nouveau numéro de document.
pub fn nouveau(e: &mut Etat) -> u32 {
    let mut n = e.b.prochain + 1;
    // Les numéros déjà portés par des objets (un document entré mais pas encore relu) sont sautés.
    let pris: BTreeSet<u32> = e.sac.documents().chain(e.coffres.values().flat_map(|c| c.documents().collect::<Vec<_>>())).collect();
    while e.b.docs.contains_key(&n) || pris.contains(&n) {
        n += 1;
    }
    e.b.prochain = n;
    n
}

pub fn nom_doc(e: &Etat, p: &Pile) -> String {
    match e.b.docs.get(&p.doc) {
        Some(d) => d.nom.clone(),
        None if p.objet == objets::CARNET && p.doc == 0 => String::from("Carnet vierge"),
        None => String::from(objets::nom(p.objet)),
    }
}

/// Description d'une pile (bulle de l'interface).
pub fn decrire(e: &Etat, p: &Pile) -> String {
    match e.b.docs.get(&p.doc) {
        Some(d) => format!("{} - {} ({})", d.nom, objets::nom(p.objet), taille(d.taille)),
        None => String::new(),
    }
}

pub fn taille(o: u64) -> String {
    if o < 1024 {
        format!("{o} octets")
    } else if o < 1 << 20 {
        format!("{} Kio", o >> 10)
    } else {
        format!("{:.1} Mio", o as f32 / 1048576.0)
    }
}

// --- Médias : toiles, cristaux sonores, bobines ----------------------------------------------------------------

/// Ouvre le document `id` : une toile ou une bobine en grand, un cristal sonore joue (ou s'arrête).
pub fn ouvrir_media(e: &mut Etat, id: u32) {
    let Some(d) = e.b.docs.get(&id).cloned() else {
        e.dire(String::from("Document pas encore entré"));
        return;
    };
    match d.genre {
        Genre::Cristal if lecture::en_cours() == Some(id) => {
            lecture::arreter();
            e.dire(format!("{} : arrêt", d.nom));
        }
        Genre::Cristal => {
            e.dire(format!("Joue : {}", d.nom));
            lecture::ouvrir(d);
        }
        Genre::Toile | Genre::Bobine => {
            lecture::ouvrir(d);
            e.ecran = Ecran::Media;
        }
        _ => {}
    }
}

/// Le document nommé `nom` (sans tenir compte des majuscules).
fn doc_nomme(e: &Etat, nom: &str) -> Option<u32> {
    e.b.docs.values().find(|d| d.nom.eq_ignore_ascii_case(nom)).map(|d| d.id)
}

// --- Carnets ----------------------------------------------------------------------------------------------------

/// Ouvre le carnet de la case `i` du sac (pour l'écrire ou le lire).
pub fn ouvrir_carnet(e: &mut Etat, i: usize) {
    let Some(p) = e.sac.cases[i] else { return };
    e.b.saisie = e.b.textes.get(&p.doc).cloned().unwrap_or_default();
    e.ecran = Ecran::Carnet(i);
}

/// Le carnet ne s'écrit pas ici (trop long, ou pas du texte) : on le lit seulement.
pub fn lecture_seule(e: &Etat, p: &Pile) -> bool {
    e.b.docs.get(&p.doc).is_some_and(|d| d.taille as usize > documents::CARNET_MAX || !e.b.textes.contains_key(&d.id))
}

/// Nom d'un carnet : sa première ligne.
fn nom_carnet(texte: &str) -> String {
    let l = texte.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Carnet");
    l.chars().take(40).collect()
}

/// Écrit `texte` dans le carnet de la case `i` (un carnet vierge devient un document) ; rend son numéro.
pub fn ecrire_carnet(e: &mut Etat, i: usize, texte: &str) -> Option<u32> {
    let p = e.sac.cases[i]?;
    if p.objet != objets::CARNET || lecture_seule(e, &p) {
        return None;
    }
    let texte: String = texte.trim_end().chars().take(documents::CARNET_MAX).collect();
    if p.doc == 0 && texte.is_empty() {
        return None;
    }
    let maintenant = date();
    let id = if p.doc != 0 {
        p.doc
    } else {
        let id = nouveau(e);
        // Un carnet vierge de la pile devient ce document.
        let nouveau = Pile::document(objets::CARNET, id);
        if p.nombre == 1 {
            e.sac.cases[i] = Some(nouveau);
        } else {
            e.sac.cases[i] = Some(Pile { nombre: p.nombre - 1, ..p });
            if let Some(reste) = e.sac.ajouter_pile(nouveau) {
                e.main = Some(reste);
            }
        }
        id
    };
    let cree = e.b.docs.get(&id).map_or(maintenant, |d| d.cree);
    let doc = Doc { id, genre: Genre::Carnet, nom: nom_carnet(&texte), taille: texte.len() as u64, cree, modifie: maintenant };
    journal!("Monde : carnet ecrit ({}, document {}, {} octets)\n", ascii(&doc.nom), id, doc.taille);
    e.b.docs.insert(id, doc);
    e.b.textes.insert(id, texte);
    e.b.docs_changes.insert(id);
    Some(id)
}

pub fn fermer_carnet(e: &mut Etat, i: usize) {
    let texte = core::mem::take(&mut e.b.saisie);
    if let Some(p) = e.sac.cases[i]
        && e.b.textes.get(&p.doc).is_none_or(|t| *t != texte.trim_end())
    {
        ecrire_carnet(e, i, &texte);
    }
    e.ecran = Ecran::Jeu;
}

// --- Coffres-dossiers -------------------------------------------------------------------------------------------

pub fn nom_coffre(e: &Etat, p: Position) -> String {
    documents::nom_coffre(p, &e.b.etiquettes)
}

pub fn chemin(e: &Etat, p: Position) -> String {
    documents::chemin(p, &e.b.etiquettes)
}

pub fn nommer_coffre(e: &mut Etat, p: Position, nom: &str) {
    let nom: String = nom.trim().chars().take(32).collect();
    let et = e.b.etiquettes.entry(p).or_default();
    et.nom = nom;
    e.b.etiquettes_changees.insert(p);
    journal!("Monde : coffre nomme {}\n", ascii(&chemin(e, p)));
}

/// Clic droit sur un coffre avec une ficelle : la première fois, la ficelle s'y attache ; sur un autre coffre,
/// le premier y est rangé (il devient un de ses dossiers) ; sur le même, il est détaché.
pub fn ficelle(e: &mut Etat, p: Position) {
    match e.b.lien.take() {
        None => {
            e.b.lien = Some(p);
            e.dire(format!("Ficelle attachée à {} : clic droit sur le coffre qui le contiendra", nom_coffre(e, p)));
        }
        Some(q) if q == p => {
            if let Some(et) = e.b.etiquettes.get_mut(&p) {
                et.parent = None;
                e.b.etiquettes_changees.insert(p);
            }
            e.dire(format!("{} n'est plus rangé dans un autre coffre", nom_coffre(e, p)));
        }
        Some(enfant) => {
            if !documents::relier_possible(enfant, p, &e.b.etiquettes) {
                e.dire(String::from("Impossible : ce serait une boucle"));
                return;
            }
            e.b.etiquettes.entry(enfant).or_default().parent = Some(p);
            e.b.etiquettes_changees.insert(enfant);
            if e.mode != monde::survie::Mode::Creation {
                e.sac.prendre_un(e.choix);
            }
            let c = chemin(e, enfant);
            e.dire(format!("Rangé : {c}"));
            journal!("Monde : coffre relie, chemin {}\n", ascii(&c));
        }
    }
}

/// Un coffre cassé : son étiquette part, ses dossiers ne sont plus rangés nulle part.
pub fn coffre_casse(e: &mut Etat, p: Position) {
    if e.b.etiquettes.remove(&p).is_some() {
        e.b.etiquettes_changees.insert(p);
    }
    for q in documents::enfants(p, &e.b.etiquettes) {
        e.b.etiquettes.get_mut(&q).unwrap().parent = None;
        e.b.etiquettes_changees.insert(q);
    }
    if e.b.guide.as_ref().is_some_and(|g| g.0 == p) {
        e.b.guide = None;
    }
}

// --- Index ------------------------------------------------------------------------------------------------------

/// Où est le document `id` : (lieu affiché, coffre).
pub fn lieu_doc(e: &Etat, id: u32) -> (String, Option<Position>) {
    if e.sac.documents().any(|d| d == id) || e.main.is_some_and(|p| p.doc == id) {
        return (String::from("dans votre sac"), None);
    }
    for (&p, c) in &e.coffres {
        if c.documents().any(|d| d == id) {
            return if e.carte.bloc(p.0, p.1, p.2) == COFFRE { (chemin(e, p), Some(p)) } else { (String::from("dans une sacoche"), Some(p)) };
        }
    }
    if e.b.corbeille.iter().any(|j| j.pile.doc == id) {
        return (String::from("dans l'incinérateur"), None);
    }
    (String::from("nulle part"), None)
}

pub fn chercher(e: &mut Etat) {
    let requete = e.b.saisie.clone();
    let mut trouves = Vec::new();
    for d in e.b.docs.values() {
        if documents::correspond(d, e.b.textes.get(&d.id).map(String::as_str), &requete) {
            let (lieu, coffre) = lieu_doc(e, d.id);
            // L'index ne montre que ce que l'habitant pourrait prendre : son sac, les coffres qu'il ouvre, ce
            // qu'il a jeté.
            let visible = match coffre {
                Some(c) => crate::habitants::peut(e, c),
                None if lieu == "dans l'incinérateur" => e.b.corbeille.iter().any(|j| j.pile.doc == d.id && j.a(&e.h.nom)),
                None => lieu == "dans votre sac" || !e.h.actif,
            };
            if visible {
                trouves.push(Trouve { doc: d.id, lieu, coffre });
            }
        }
    }
    e.b.trouves = trouves;
}

/// Choisit un document trouvé : l'index montre son coffre.
pub fn montrer_trouve(e: &mut Etat, k: usize) {
    let Some(t) = e.b.trouves.get(k) else { return };
    match t.coffre {
        Some(p) => {
            let c = t.lieu.clone();
            e.dire(format!("L'index montre {c}"));
            journal!("Monde : index montre {}\n", ascii(&c));
            e.b.guide = Some((p, c));
            e.ecran = Ecran::Jeu;
        }
        None => {
            let l = t.lieu.clone();
            e.dire(format!("Ce document est {l}"));
        }
    }
}

// --- Incinérateur -----------------------------------------------------------------------------------------------

/// Jette ce qu'on tient : un document est gardé 30 jours, le reste brûle.
pub fn jeter(e: &mut Etat, p: Pile) {
    crate::audio::jouer(monde::sons::Bruit::Brule, None, 0.8);
    if p.doc != 0 {
        e.b.corbeille.push(Jete::new(p, date(), &e.h.nom));
        e.b.corbeille_changee = true;
        e.dire(format!("{} : gardé 30 jours dans l'incinérateur", nom_doc(e, &p)));
        journal!("Monde : jete {} (garde 30 jours)\n", ascii(&nom_doc(e, &p)));
    } else {
        e.dire(format!("{} x{} brûlé", objets::nom(p.objet), p.nombre));
        journal!("Monde : brule {} x{}\n", ascii(objets::nom(p.objet)), p.nombre);
    }
}

/// Reprend le document `k` de l'incinérateur (dans la main).
pub fn reprendre_jete(e: &mut Etat, k: usize) {
    if k < e.b.corbeille.len() && e.main.is_none() && e.b.corbeille[k].a(&e.h.nom) {
        let j = e.b.corbeille.remove(k);
        e.b.corbeille_changee = true;
        e.main = Some(j.pile);
        journal!("Monde : repris de l'incinerateur\n");
    }
}

/// Brûle ce qui est gardé depuis plus de 30 jours (documents effacés du magasin).
pub fn bruler_vieux(e: &mut Etat) {
    let maintenant = date();
    if maintenant == 0 {
        return;
    }
    for j in documents::bruler(&mut e.b.corbeille, maintenant) {
        e.b.corbeille_changee = true;
        if let Some(d) = e.b.docs.remove(&j.pile.doc) {
            journal!("Monde : {} brule apres 30 jours\n", ascii(&d.nom));
            e.b.textes.remove(&d.id);
            e.b.docs_brules.push(d);
        }
    }
}

// --- Quai d'échange ---------------------------------------------------------------------------------------------

/// Les volumes : (nom, volume de démarrage).
pub fn volumes() -> Vec<(String, bool)> {
    let mut t = vec![0u8; 2048];
    let n = (s().volumes)(t.as_mut_ptr(), t.len());
    t.truncate(n.clamp(0, 2048) as usize);
    String::from_utf8_lossy(&t)
        .lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            let nom = c.next()?;
            c.next()?;
            Some((String::from(nom), c.next()? == "1"))
        })
        .collect()
}

/// Ouvre le quai : la première clé branchée (pas le volume de démarrage).
pub fn ouvrir_quai(e: &mut Etat) {
    let cle = volumes().into_iter().find(|v| !v.1).map(|v| v.0);
    if cle != e.b.quai.volume {
        e.b.quai = Quai { volume: cle, dossier: String::from("/"), ..Quai::default() };
    }
    lister_quai(e);
    e.ecran = Ecran::Quai;
    journal!("Monde : quai ouvert ({})\n", e.b.quai.volume.as_deref().unwrap_or("aucune cle"));
}

fn chemin_quai(e: &Etat, nom: &str) -> Option<String> {
    let v = e.b.quai.volume.as_ref()?;
    let d = e.b.quai.dossier.trim_end_matches('/');
    Some(format!("{v}:{d}/{nom}"))
}

pub fn lister_quai(e: &mut Etat) {
    if let Some(v) = &e.b.quai.volume {
        let chemin = format!("{}:{}", v, e.b.quai.dossier);
        e.b.quai.attente = true;
        travaux::confier(Travail::Lister { chemin });
    } else {
        e.b.quai.entrees.clear();
    }
}

/// Une ligne du quai choisie : entrer dans un dossier, ou faire entrer un fichier dans le monde.
pub fn choisir_quai(e: &mut Etat, k: usize) {
    if k == 0 {
        if e.b.quai.dossier != "/" {
            let d = e.b.quai.dossier.trim_end_matches('/');
            e.b.quai.dossier = match d.rsplit_once('/') {
                Some(("", _)) | None => String::from("/"),
                Some((p, _)) => String::from(p),
            };
            lister_quai(e);
        }
        return;
    }
    let Some((nom, dossier, taille)) = e.b.quai.entrees.get(k - 1).cloned() else { return };
    if dossier {
        e.b.quai.dossier = format!("{}/{}", e.b.quai.dossier.trim_end_matches('/'), nom);
        lister_quai(e);
        return;
    }
    if taille > documents::TAILLE_MAX {
        e.dire(format!("{nom} : trop gros pour le monde ({})", self::taille(taille)));
        return;
    }
    let Some(chemin) = chemin_quai(e, &nom) else { return };
    let id = nouveau(e);
    e.dire(format!("{nom} entre dans le monde…"));
    travaux::confier(Travail::Importer { chemin, nom, id, date: date() });
}

/// Dépose un document sur la clé (une copie : le document reste dans le monde).
pub fn deposer_quai(e: &mut Etat, p: Pile) -> bool {
    let Some(d) = e.b.docs.get(&p.doc).cloned() else { return false };
    let mut nom = documents::nom_fichier(&d.nom);
    if d.genre == Genre::Carnet && !nom.contains('.') {
        nom.push_str(".txt");
    }
    let Some(chemin) = chemin_quai(e, &nom) else {
        e.dire(String::from("Aucune clé branchée"));
        return false;
    };
    // Un carnet de ce monde : son texte part tel qu'il est.
    if let Some(t) = e.b.textes.get(&d.id)
        && d.morceaux() == 0
        && !t.is_empty()
    {
        e.dire(String::from("Carnet pas encore enregistré, réessayez"));
        return false;
    }
    e.dire(format!("{} part sur la clé…", d.nom));
    travaux::confier(Travail::Exporter { doc: d, chemin });
    true
}

/// Les travaux finis (imports, exports, listes).
pub fn recevoir_travaux(e: &mut Etat) {
    while let Some(f) = travaux::prendre() {
        match f {
            Fini::Liste(chemin, r) => {
                e.b.quai.attente = false;
                if chemin.starts_with(PROGRAMMES) {
                    e.b.programmes = r
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|x| !x.1 && x.0.to_ascii_uppercase().ends_with(".ELF"))
                        .map(|x| x.0)
                        .collect();
                    continue;
                }
                match r {
                    Ok(v) => e.b.quai.entrees = v,
                    Err(x) => {
                        e.b.quai.entrees.clear();
                        e.dire(format!("Clé illisible : {x}"));
                    }
                }
            }
            Fini::Importe(Ok(d)) => {
                let texte = if d.genre == Genre::Carnet && d.taille <= 64 * 1024 {
                    travaux::contenu(&d).ok().and_then(|c| String::from_utf8(c).ok())
                } else {
                    None
                };
                if let Some(t) = texte {
                    e.b.textes.insert(d.id, t);
                }
                journal!("Monde : importe {} ({}, {} octets, document {})\n", ascii(&d.nom), ascii(objets::nom(d.genre.objet())), d.taille, d.id);
                let p = Pile::document(d.genre.objet(), d.id);
                e.dire(format!("{} est entré dans le monde", d.nom));
                e.b.docs.insert(d.id, d);
                if let Some(reste) = e.sac.ajouter_pile(p) {
                    // Sac plein : dans la main, ou dans le quai… le document est déjà dans le magasin.
                    if e.main.is_none() {
                        e.main = Some(reste);
                    } else {
                        e.dire(String::from("Sac plein : le document attend dans l'incinérateur (30 jours)"));
                        e.b.corbeille.push(Jete::new(reste, date(), &e.h.nom));
                        e.b.corbeille_changee = true;
                    }
                }
            }
            Fini::Importe(Err(x)) => {
                journal!("Monde : import refuse ({})\n", ascii(&x));
                e.dire(format!("Pas entré : {x}"));
            }
            Fini::Exporte(Ok(chemin)) => {
                journal!("Monde : exporte vers {}\n", ascii(&chemin));
                e.dire(format!("Copié sur la clé : {chemin}"));
                lister_quai(e);
            }
            Fini::Rien => {}
            Fini::Ecrit { pid, req, coffre, doc, texte, r } => crate::machines::ecrit(e, pid, req, coffre, doc, texte, r),
            Fini::Exporte(Err(x)) => {
                journal!("Monde : export refuse ({})\n", ascii(&x));
                e.dire(format!("Pas copié : {x}"));
            }
        }
    }
}

// --- Écrans -----------------------------------------------------------------------------------------------------

impl Machine {
    fn new(face: u8, chemin: String) -> Machine {
        Machine { chemin, face, pid: None, image: Vec::new(), l: 0, h: 0, numero: 0, tuiles: Vec::new(), etat: String::new() }
    }

    pub fn nom(&self) -> &str {
        let n = self.chemin.rsplit('/').next().unwrap_or("");
        n.split('.').next().unwrap_or(n)
    }
}

/// Face d'un écran posé, tournée vers celui qui le pose.
fn face_vers(regard: (f64, f64, f64)) -> u8 {
    if regard.0.abs() > regard.2.abs() {
        if regard.0 > 0.0 { 1 } else { 0 }
    } else if regard.2 > 0.0 {
        3
    } else {
        2
    }
}

pub fn ecran_pose(e: &mut Etat, p: Position) {
    let face = face_vers(e.joueur.regard());
    e.b.machines.insert(p, Machine::new(face, String::new()));
    e.b.machines_changees.insert(p);
    // Une machine allume son programme ; un écran propose les programmes.
    match monde::blocs::programme(e.carte.bloc(p.0, p.1, p.2)) {
        Some(nom) => lancer(e, p, nom),
        None => ouvrir_programmes(e, p),
    }
}

pub fn ecran_casse(e: &mut Etat, p: Position) {
    if let Some(m) = e.b.machines.remove(&p) {
        if let Some(pid) = m.pid {
            (s().programme_arreter)(pid);
            journal!("Monde : ecran casse, {} arrete\n", m.nom().to_lowercase());
        }
        e.b.machines_changees.insert(p);
        // Le disque d'un caisson part avec lui (après l'arrêt de son programme : les travaux se font dans
        // l'ordre ; sans disque, rien à effacer).
        travaux::confier(Travail::DisqueEffacer { machine: p });
    }
}

pub fn ouvrir_programmes(e: &mut Etat, p: Position) {
    travaux::confier(Travail::Lister { chemin: String::from(PROGRAMMES) });
    e.ecran = Ecran::Programmes(p);
}

/// Lance le programme `nom` sur l'écran `p`.
pub fn lancer(e: &mut Etat, p: Position, nom: &str) {
    lancer_avec(e, p, nom, "");
}

/// Lance le programme `nom` sur l'écran `p`, avec des arguments.
pub fn lancer_avec(e: &mut Etat, p: Position, nom: &str, arguments: &str) {
    let chemin = format!("{PROGRAMMES}/{nom}");
    // Les droits que son propriétaire a donnés à la machine.
    let droits = crate::habitants::droits_programme(e, p);
    let maison = if e.h.actif && crate::enregistreur::present() { monde::comptes::maison(e.h.acces.get(&p)).unwrap_or("") } else { "" };
    let Some(m) = e.b.machines.get_mut(&p) else { return };
    if let Some(pid) = m.pid.take() {
        (s().programme_arreter)(pid);
    }
    let r = (s().programme_lancer)(chemin.as_ptr(), chemin.len(), arguments.as_ptr(), arguments.len(), droits, maison.as_ptr(), maison.len());
    m.chemin = chemin;
    m.numero = 0;
    m.tuiles.clear();
    if r < 0 {
        m.etat = format!("ne démarre pas : {}", services::appels::nom_erreur(r));
        journal!("Monde : ecran : {} ne demarre pas\n", nom);
    } else {
        m.pid = Some(r as u64);
        m.etat = String::from("en marche");
        journal!("Monde : ecran {},{},{} : {} lance (processus {})\n", p.0, p.1, p.2, m.nom().to_lowercase(), r);
    }
    e.b.machines_changees.insert(p);
    e.ecran = Ecran::Jeu;
}

/// Clic droit sur un écran : le prendre en main s'il tourne, sinon choisir un programme.
pub fn utiliser_ecran(e: &mut Etat, p: Position, l: usize, h: usize) {
    let Some(m) = e.b.machines.get(&p) else {
        // Un écran sans fiche (posé avant) : il en reçoit une.
        ecran_pose(e, p);
        return;
    };
    if m.pid.is_some() && m.l > 0 {
        e.b.curseur = (m.l as f32 / 2.0, m.h as f32 / 2.0);
        e.b.boutons = 0;
        e.ecran = Ecran::Machine(p);
        let _ = (l, h);
        journal!("Monde : ecran pris en main ({})\n", m.nom().to_lowercase());
    } else if let Some(nom) = monde::blocs::programme(e.carte.bloc(p.0, p.1, p.2)) {
        // Une machine arrêtée repart.
        lancer(e, p, nom);
    } else {
        ouvrir_programmes(e, p);
    }
}

/// Les écrans au démarrage : leurs programmes repartent.
pub fn rallumer(e: &mut Etat) {
    let liste: Vec<(Position, String)> = e.b.machines.iter().filter(|(_, m)| !m.chemin.is_empty()).map(|(&p, m)| (p, String::from(m.chemin.rsplit('/').next().unwrap_or("")))).collect();
    for (p, nom) in liste {
        lancer(e, p, &nom);
    }
}

/// Rallume la machine `p` si son programme est arrêté (un circuit l'allume) ; vrai si elle repart.
pub fn relancer(e: &mut Etat, p: Position) -> bool {
    let b = e.carte.bloc(p.0, p.1, p.2);
    let Some(m) = e.b.machines.get(&p) else { return false };
    if m.pid.is_some() {
        return false;
    }
    let nom = match monde::blocs::programme(b) {
        Some(n) => String::from(n),
        None if !m.chemin.is_empty() => String::from(m.chemin.rsplit('/').next().unwrap_or("")),
        None => return false,
    };
    lancer(e, p, &nom);
    true
}

/// Reprend les images des programmes (écrans proches), et voit ceux qui ont fini.
pub fn mettre_a_jour_ecrans(e: &mut Etat) {
    let (x, y, z) = e.joueur.yeux();
    let verifier = ns() - e.b.verifie > 1_000_000_000;
    if verifier {
        e.b.verifie = ns();
    }
    for (p, m) in e.b.machines.iter_mut() {
        let Some(pid) = m.pid else { continue };
        if verifier {
            let mut code = 0i64;
            match (s().programme_etat)(pid, &mut code) {
                PROGRAMME_FINI | PROGRAMME_INCONNU => {
                    m.pid = None;
                    m.etat = format!("arrêté (code {code})");
                    journal!("Monde : ecran {},{},{} : {} fini, code {}\n", p.0, p.1, p.2, m.nom().to_lowercase(), code);
                    continue;
                }
                _ => {}
            }
        }
        let (dx, dy, dz) = (f64::from(p.0) + 0.5 - x, f64::from(p.1) + 0.5 - y, f64::from(p.2) + 0.5 - z);
        if dx * dx + dy * dy + dz * dz > VUE_ECRAN * VUE_ECRAN && e.ecran != Ecran::Machine(*p) {
            continue;
        }
        let mut info = ImageProgramme::default();
        if !(s().programme_image)(pid, m.numero, core::ptr::null_mut(), 0, &mut info) || info.numero == m.numero {
            continue;
        }
        let n = info.largeur as usize * info.hauteur as usize;
        m.image.resize(n, 0);
        if (s().programme_image)(pid, m.numero, m.image.as_mut_ptr(), n, &mut info) {
            if m.numero == 0 {
                journal!("Monde : ecran : image {}x{} recue de {}\n", info.largeur, info.hauteur, m.nom().to_lowercase());
            }
            m.l = info.largeur as usize;
            m.h = info.hauteur as usize;
            m.numero = info.numero;
            rendu::tuiles(&m.image, m.l, m.h, &mut m.tuiles);
        }
    }
}

/// L'image d'un écran éteint.
fn veille(e: &mut Etat) {
    if !e.b.veille.is_empty() {
        return;
    }
    let (l, h) = (160, 100);
    let mut px = vec![0x0E151Cu32; l * h];
    let mut im = Image { pixels: &mut px, largeur: l, hauteur: h };
    im.cadre(0, 0, l as i32, h as i32, 2, 0x2C3038);
    im.texte(30, 36, "ÉCRAN", 2, 0x6E7C88, None);
    im.texte(14, 62, "Clic droit : un programme", 1, 0x4E5A66, None);
    rendu::tuiles(&px, l, h, &mut e.b.veille);
}

/// Les coins de l'image d'un écran (par rapport à la caméra).
fn coins(p: Position, face: u8, l: usize, h: usize, cam: (f64, f64, f64)) -> [V3; 4] {
    let n = [v3(1.0, 0.0, 0.0), v3(-1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), v3(0.0, 0.0, -1.0)][face as usize];
    let haut = v3(0.0, 1.0, 0.0);
    let droite = (n * -1.0).croix(haut);
    let c = v3((f64::from(p.0) + 0.5 - cam.0) as f32, (f64::from(p.1) + 0.5 - cam.1) as f32, (f64::from(p.2) + 0.5 - cam.2) as f32) + n * 0.505;
    let largeur = 0.875;
    let hauteur = (largeur * h as f32 / l.max(1) as f32).min(0.875);
    let (dl, dh) = (droite * (largeur / 2.0), haut * (hauteur / 2.0));
    [c - dl + dh, c + dl + dh, c + dl - dh, c - dl - dh]
}

/// Ajoute l'image des écrans proches à la scène.
pub fn panneaux<'a>(b: &'a Bureau, scene: &mut Scene<'a>, cam: (f64, f64, f64)) {
    for (&p, m) in &b.machines {
        let (dx, dy, dz) = (f64::from(p.0) + 0.5 - cam.0, f64::from(p.1) + 0.5 - cam.1, f64::from(p.2) + 0.5 - cam.2);
        if dx * dx + dy * dy + dz * dz > VUE_ECRAN * VUE_ECRAN {
            continue;
        }
        let (tuiles, l, h) = if m.pid.is_some() && !m.tuiles.is_empty() { (&m.tuiles[..], m.l, m.h) } else { (&b.veille[..], 160, 100) };
        if tuiles.is_empty() {
            continue;
        }
        scene.ajouter_panneau(Panneau { coins: coins(p, m.face, l, h, cam), tuiles, l, h });
    }
}

pub fn preparer(e: &mut Etat) {
    veille(e);
}

/// Écran pris en main : la souris bouge le curseur sur l'image ; clavier et souris vont au programme.
pub fn souris_machine(e: &mut Etat, p: Position, dx: i32, dy: i32, molette: i32, boutons: u32, echelle: f32) {
    let Some(m) = e.b.machines.get(&p) else { return };
    let Some(pid) = m.pid else { return };
    let (l, h) = (m.l as f32, m.h as f32);
    e.b.curseur.0 = (e.b.curseur.0 + dx as f32 * echelle).clamp(0.0, l - 1.0);
    e.b.curseur.1 = (e.b.curseur.1 + dy as f32 * echelle).clamp(0.0, h - 1.0);
    e.b.boutons = boutons;
    let x = Entree { genre: services::appels::ENTREE_SOURIS, x: e.b.curseur.0 as i32, y: e.b.curseur.1 as i32, boutons, molette, ..Entree::default() };
    (s().programme_entree)(pid, &x);
}

pub fn touche_machine(e: &mut Etat, p: Position, usage: u32, appuyee: bool, caractere: u32) {
    let Some(pid) = e.b.machines.get(&p).and_then(|m| m.pid) else { return };
    let x = Entree { genre: services::appels::ENTREE_TOUCHE, usage, appuyee: u32::from(appuyee), caractere, ..Entree::default() };
    (s().programme_entree)(pid, &x);
}

/// Où l'image d'un écran pris en main est montrée (x, y, largeur, hauteur dans l'image du monde).
pub fn cadre_machine(m: &Machine, l: usize, h: usize) -> (i32, i32, i32, i32) {
    let k = ((l as f32 * 0.86) / m.l as f32).min((h as f32 * 0.78) / m.h as f32);
    let (ml, mh) = ((m.l as f32 * k) as i32, (m.h as f32 * k) as i32);
    ((l as i32 - ml) / 2, (h as i32 - mh) / 2 - (h as i32 / 40), ml, mh)
}

pub fn dessiner_machine(e: &Etat, p: Position, im: &mut Image) {
    let Some(m) = e.b.machines.get(&p) else { return };
    if m.l == 0 {
        return;
    }
    let (l, h) = (im.largeur, im.hauteur);
    let t = (h as i32 / 360).max(1);
    im.assombrir();
    let (x0, y0, ml, mh) = cadre_machine(m, l, h);
    im.rectangle(x0 - 4 * t, y0 - 4 * t, ml + 8 * t, mh + 8 * t, 0x2C3038);
    for y in 0..mh {
        let sy = (y as usize * m.h) / mh as usize;
        for x in 0..ml {
            let sx = (x as usize * m.l) / ml as usize;
            im.point(x0 + x, y0 + y, m.image[sy * m.l + sx] & 0xFFFFFF);
        }
    }
    // Curseur.
    let cx = x0 + (e.b.curseur.0 / m.l as f32 * ml as f32) as i32;
    let cy = y0 + (e.b.curseur.1 / m.h as f32 * mh as f32) as i32;
    for k in 0..6 * t {
        im.rectangle(cx, cy + k, (6 * t - k).max(1), 1, 0x202020);
        im.rectangle(cx, cy + k, ((6 * t - k) / 2).max(1), 1, 0xF0F0F0);
    }
    let titre = format!("{} - Échap : lâcher l'écran", m.nom());
    let lt = Image::largeur_texte(&titre, t);
    im.texte((l as i32 - lt) / 2, y0 + mh + 8 * t, &titre, t, 0xD0D8E0, Some(0x202020));
}

// --- Carnet (dessin) --------------------------------------------------------------------------------------------

pub fn dessiner_carnet(e: &Etat, i: usize, im: &mut Image) {
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    im.assombrir();
    let (pl, ph) = (300 * t, 300 * t);
    let (x0, y0) = ((l - pl) / 2, (h - ph) / 2);
    im.rectangle(x0 - 3 * t, y0 - 3 * t, pl + 6 * t, ph + 6 * t, 0x6A4226);
    im.rectangle(x0, y0, pl, ph, 0xEFE6CC);
    let p = e.sac.cases[i];
    let seule = p.is_some_and(|p| lecture_seule(e, &p));
    let titre = match p.and_then(|p| e.b.docs.get(&p.doc)) {
        Some(d) => format!("{} - {}", d.nom, taille(d.taille)),
        None => String::from("Carnet vierge"),
    };
    im.texte(x0 + 8 * t, y0 + 6 * t, &titre, t, 0x5A3F24, None);
    im.rectangle(x0 + 8 * t, y0 + 16 * t, pl - 16 * t, t, 0xC9B27A);
    // Le texte, coupé à la largeur, les dernières lignes visibles.
    let par_ligne = ((pl - 16 * t) / (6 * t)) as usize;
    let mut lignes: Vec<String> = Vec::new();
    let texte = if seule { e.b.textes.get(&p.unwrap().doc).cloned().unwrap_or_else(|| String::from("(pas du texte : lisible par un programme)")) } else { e.b.saisie.clone() };
    for l in texte.split('\n') {
        let cars: Vec<char> = l.chars().collect();
        if cars.is_empty() {
            lignes.push(String::new());
        }
        for morceau in cars.chunks(par_ligne.max(1)) {
            lignes.push(morceau.iter().collect());
        }
    }
    let visibles = ((ph - 42 * t) / (10 * t)) as usize;
    let debut = lignes.len().saturating_sub(visibles);
    for (k, l) in lignes[debut..].iter().enumerate() {
        im.texte(x0 + 8 * t, y0 + 22 * t + k as i32 * 10 * t, l, t, 0x2A2A30, None);
    }
    if !seule && (ns() / 500_000_000) % 2 == 0 {
        let k = (lignes.len() - debut).saturating_sub(1) as i32;
        let w = Image::largeur_texte(lignes.last().map_or("", String::as_str), t);
        im.rectangle(x0 + 8 * t + w, y0 + 22 * t + k * 10 * t, t.max(1), 7 * t, 0x2A2A30);
    }
    let aide = if seule { "Lecture seule - Échap : fermer" } else { "Écrivez - Entrée : ligne - Échap : fermer (enregistré)" };
    let la = Image::largeur_texte(aide, t);
    im.rectangle(x0 + 8 * t, y0 + ph - 16 * t, pl - 16 * t, t, 0xC9B27A);
    im.texte((l - la) / 2, y0 + ph - 11 * t, aide, t, 0x8A6A44, None);
}

/// Le guide de l'index : un cadre autour du coffre montré (à travers les murs) et sa direction.
pub fn dessiner_guide(e: &Etat, scene: &Scene, im: &mut Image) {
    let Some((p, ref nom)) = e.b.guide else { return };
    let (x, y, z) = e.joueur.yeux();
    let o = v3((f64::from(p.0) - x) as f32, (f64::from(p.1) - y) as f32, (f64::from(p.2) - z) as f32);
    let coin = |k: usize| o + v3(if k & 1 != 0 { 1.0 } else { 0.0 }, if k & 2 != 0 { 1.0 } else { 0.0 }, if k & 4 != 0 { 1.0 } else { 0.0 });
    for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
        if let Some((a, b)) = scene.segment(coin(a), coin(b)) {
            im.ligne(a.0 as i32, a.1 as i32, b.0 as i32, b.1 as i32, 0x7CE0C8);
        }
    }
    let d = monde::math::racine64(f64::from(o.x * o.x + o.y * o.y + o.z * o.z));
    let t = (im.hauteur as i32 / 360).max(1);
    let texte = format!("Index : {nom}, à {} blocs", d as i32);
    im.texte(4 * t, im.hauteur as i32 - 44 * t, &texte, t, 0x7CE0C8, Some(0x202020));
}

/// Le guide s'efface une fois le coffre atteint.
pub fn guide_atteint(e: &mut Etat) {
    if let Some((p, _)) = e.b.guide {
        let (x, y, z) = e.joueur.yeux();
        let (dx, dy, dz) = (f64::from(p.0) + 0.5 - x, f64::from(p.1) + 0.5 - y, f64::from(p.2) + 0.5 - z);
        if dx * dx + dy * dy + dz * dz < 4.0 {
            e.b.guide = None;
        }
    }
}

// --- À terre : les documents restent ----------------------------------------------------------------------------

/// Retire du sac ce qui part dans la sacoche (tout sauf les documents).
pub fn hors_documents(sac: &mut Inventaire) -> Vec<Pile> {
    let mut v = Vec::new();
    for c in sac.cases.iter_mut() {
        if c.is_some_and(|p| p.doc == 0) {
            v.push(c.take().unwrap());
        }
    }
    v
}

// --- Essai automatique (option `test-bureau`) -------------------------------------------------------------------

/// Les étapes de l'essai du bureau, une par image (certaines attendent un travail ou un programme).
pub struct Essai {
    etape: u32,
    attente: u32,
    ecran: Position,
    projets: Position,
    notes: Position,
}

const ARDOISE: &str = "ARDOISE.ELF";

pub fn essai_commencer(e: &mut Etat) {
    // Le joueur regarde vers −z : l'écran devant lui, les coffres de part et d'autre.
    e.joueur.lacet = 0.0;
    e.joueur.tangage = -0.15;
    let (x, y, z) = e.joueur.yeux();
    let (x, y, z) = (monde::math::plancher64(x) as i32, monde::math::plancher64(y) as i32, monde::math::plancher64(z) as i32);
    e.b.essai = Some(Essai { etape: 0, attente: 0, ecran: (x, y, z - 3), projets: (x - 2, y - 1, z - 3), notes: (x + 2, y - 1, z - 3) });
    journal!("Monde : essai du bureau\n");
}

/// Les machines de l'essai, de gauche à droite, et le document posé dans le coffre de chacune.
const MACHINES: [(u8, Option<&str>); 7] = [
    (monde::blocs::CONSOLE, None),
    (monde::blocs::PUPITRE, None),
    (monde::blocs::CALCULATEUR, None),
    (monde::blocs::CHEVALET, None),
    (monde::blocs::VISIONNEUSE, Some("vue.jpg")),
    (monde::blocs::PHONOGRAPHE, Some("chant.flac")),
    (monde::blocs::PROJECTEUR, Some("film.avi")),
];

/// La `k`-ième machine : une rangée derrière le joueur (il se retourne pour la voir).
fn machine_essai(s_: &Essai, k: usize) -> Position {
    (s_.ecran.0 - 3 + k as i32, s_.ecran.1, s_.ecran.2 + 9)
}

/// Pose les machines, chacune sur un coffre (les médias de la clé dans ceux qui les montrent).
fn essai_machines(e: &mut Etat, s_: &Essai) {
    e.joueur.lacet = core::f32::consts::PI;
    e.joueur.tangage = -0.1;
    let (x0, y, z) = machine_essai(s_, 0);
    // Le passage dégagé entre le joueur et la rangée.
    for x in x0 - 1..=x0 + 7 {
        for dz in 1..=6 {
            for dy in 0..=1 {
                if e.carte.bloc(x, y + dy, z - dz) != monde::blocs::AIR {
                    changer(e, x, y + dy, z - dz, monde::blocs::AIR);
                }
            }
        }
    }
    for (k, (b, doc)) in MACHINES.iter().enumerate() {
        let p = machine_essai(s_, k);
        changer(e, p.0, p.1 - 1, p.2, COFFRE);
        let c = (p.0, p.1 - 1, p.2);
        let _ = e.coffre(c);
        if let Some(id) = doc.and_then(|n| doc_nomme(e, n))
            && let Some(i) = e.sac.cases.iter().position(|x| x.is_some_and(|x| x.doc == id))
        {
            let pile = e.sac.cases[i].take();
            e.coffre(c).cases[0] = pile;
        }
        e.coffre_change(c);
        changer(e, p.0, p.1, p.2, *b);
        ecran_pose(e, p);
    }
    // Au bout de la rangée, un écran : le registre, l'exemple écrit en C.
    let p = machine_essai(s_, MACHINES.len());
    changer(e, p.0, p.1 - 1, p.2, COFFRE);
    changer(e, p.0, p.1, p.2, ECRAN);
    e.b.machines.insert(p, Machine::new(face_vers(e.joueur.regard()), String::new()));
    lancer(e, p, "REGISTRE.ELF");
    journal!("Monde : essai : {} machines posees\n", MACHINES.len() + 1);
}

/// Pour un essai : en création, la vue vers −z dégagée ; rend la place devant le joueur.
fn place_devant(e: &mut Etat) -> Position {
    e.changer_mode(monde::survie::Mode::Creation);
    e.joueur.lacet = 0.0;
    e.joueur.tangage = -0.1;
    let (x, y, z) = e.joueur.yeux();
    let (x, y, z) = (monde::math::plancher64(x) as i32, monde::math::plancher64(y) as i32, monde::math::plancher64(z) as i32);
    for dx in -1..=1 {
        for dy in -1..=1 {
            for dz in 1..=3 {
                if e.carte.bloc(x + dx, y + dy, z - dz) != monde::blocs::AIR {
                    changer(e, x + dx, y + dy, z - dz, monde::blocs::AIR);
                }
            }
        }
    }
    (x, y, z - 3)
}

/// Essai du terminal (option `test-terminal`) : un écran devant le joueur, le terminal dessus, pris en main dès sa
/// première image ; les touches viennent du clavier. Au démarrage suivant, le même écran (son historique est
/// gardé) ; avec l'option `terminal-casse`, il est d'abord cassé puis reposé au même endroit (historique effacé).
/// L'option `terminal-tape=COMMANDE` (`_` pour les espaces) la lui fait taper à la première invite.
pub fn essai_terminal(e: &mut Etat) {
    let tape = s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix("terminal-tape=")).unwrap_or("");
    let arguments = format!("journal {}", tape.replace('_', " "));
    let ancien = e.b.machines.keys().copied().find(|p| e.carte.bloc(p.0, p.1, p.2) == ECRAN);
    if let Some(p) = ancien {
        if s().option("terminal-casse") {
            changer(e, p.0, p.1, p.2, monde::blocs::AIR);
            ecran_casse(e, p);
        } else {
            lancer_avec(e, p, "TERMINAL.ELF", &arguments);
            e.b.essai_ecran = Some(p);
            return;
        }
    }
    let p = ancien.unwrap_or_else(|| place_devant(e));
    changer(e, p.0, p.1, p.2, ECRAN);
    e.b.machines.insert(p, Machine::new(face_vers(e.joueur.regard()), String::new()));
    e.b.machines_changees.insert(p);
    lancer_avec(e, p, "TERMINAL.ELF", &arguments);
    e.b.essai_ecran = Some(p);
}

/// Essai du caisson (option `test-caisson-monde`) : un caisson posé sur un coffre où attend un carnet. Son
/// programme, lancé avec l'argument `essai`, tape lui-même ses commandes dans Linux (prendre le carnet, en
/// déposer un autre ; avec l'option `caisson-web=URL[,URL_TLS]`, lire une page et télécharger un fichier de ce
/// serveur, et par HTTPS ; avec `caisson-plus=…`, des commandes de plus)
/// puis l'éteint.
pub fn essai_caisson(e: &mut Etat) {
    let p = place_devant(e);
    let c = (p.0, p.1 - 1, p.2);
    changer(e, c.0, c.1, c.2, COFFRE);
    let _ = e.coffre(c);
    e.sac.cases[20] = Some(Pile::new(objets::CARNET, 1));
    let id = ecrire_carnet(e, 20, "Lettre au caisson\nBonjour de la part du monde des blocs").unwrap_or(0);
    if let Some(i) = e.sac.cases.iter().position(|x| x.is_some_and(|x| x.doc == id)) {
        let pile = e.sac.cases[i].take();
        e.coffre(c).cases[0] = pile;
    }
    e.coffre_change(c);
    changer(e, p.0, p.1, p.2, monde::blocs::CAISSON);
    e.b.machines.insert(p, Machine::new(face_vers(e.joueur.regard()), String::new()));
    e.b.machines_changees.insert(p);
    // caisson-web=URL[,URL_TLS] ; caisson-plus=CMD;CMD… (« _ » pour les espaces) : commandes en plus.
    let option = |nom: &str| s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix(nom)).map(String::from);
    let web = option("caisson-web=").unwrap_or_default();
    let (http, tls) = web.split_once(',').unwrap_or((&web, ""));
    let vide = |x: &str| if x.is_empty() { String::from("-") } else { String::from(x) };
    let plus = option("caisson-plus=").unwrap_or_default();
    lancer_avec(e, p, "CAISSON.ELF", &format!("essai {} {} {}", vide(http), vide(tls), vide(&plus)));
    e.b.essai_ecran = Some(p);
    journal!("Monde : essai du caisson, carnet {} dans le coffre\n", id);
}

/// Essais du caisson et du terminal : l'écran pris en main dès sa première image.
pub fn essai_ecran_suivre(e: &mut Etat) {
    let Some(p) = e.b.essai_ecran else { return };
    if e.ecran == Ecran::Jeu && e.b.machines.get(&p).is_some_and(|m| m.l > 0) {
        e.b.essai_ecran = None;
        utiliser_ecran(e, p, 0, 0);
    }
}

/// Tape un texte sur une machine (`\n` : la touche Entrée).
pub fn taper(e: &mut Etat, p: Position, texte: &str) {
    for c in texte.chars() {
        let (u, c) = if c == '\n' { (0x28, '\r') } else { (0x04, c) };
        touche_machine(e, p, u, true, c as u32);
        touche_machine(e, p, u, false, 0);
    }
}

/// Une étape de l'essai.
pub fn essai_avancer(e: &mut Etat) {
    let Some(mut s_) = e.b.essai.take() else { return };
    s_.attente += 1;
    let suite = match s_.etape {
        0 => {
            // Un carnet écrit, rangé dans un coffre « Notes » relié à « Projets ».
            e.changer_mode(monde::survie::Mode::Creation);
            e.sac.cases[20] = Some(Pile::new(objets::CARNET, 3));
            let id = ecrire_carnet(e, 20, "Essai du bureau\nBonjour du monde des blocs").unwrap_or(0);
            for (p, nom) in [(s_.projets, "Projets"), (s_.notes, "Notes")] {
                changer(e, p.0, p.1, p.2, COFFRE);
                nommer_coffre(e, p, nom);
            }
            e.b.lien = Some(s_.notes);
            e.sac.cases[21] = Some(Pile::new(objets::FICELLE, 1));
            ficelle(e, s_.projets);
            let carnet = e.sac.cases.iter().position(|c| c.is_some_and(|p| p.doc == id)).unwrap_or(20);
            let pile = e.sac.cases[carnet].take();
            e.coffre(s_.notes).cases[0] = pile;
            e.coffre_change(s_.notes);
            journal!("Monde : carnet range dans {}\n", ascii(&chemin(e, s_.notes)));
            true
        }
        1 => {
            // L'index le retrouve.
            e.b.saisie = String::from("bonjour");
            chercher(e);
            let n = e.b.trouves.len();
            let lieu = e.b.trouves.first().map(|t| t.lieu.clone()).unwrap_or_default();
            journal!("Monde : index : {} resultat(s) pour bonjour, {}\n", n, ascii(&lieu));
            montrer_trouve(e, 0);
            e.b.saisie.clear();
            true
        }
        2 => {
            // L'incinérateur garde un document jeté, et le rend.
            let id = {
                e.sac.cases[22] = Some(Pile::new(objets::CARNET, 1));
                ecrire_carnet(e, 22, "Brouillon a jeter").unwrap_or(0)
            };
            let p = e.sac.cases[22].take().unwrap();
            jeter(e, p);
            let k = e.b.corbeille.iter().position(|j| j.pile.doc == id).unwrap_or(usize::MAX);
            reprendre_jete(e, k);
            if let Some(p) = e.main.take() {
                e.sac.ajouter_pile(p);
                journal!("Monde : incinerateur : document {} repris\n", id);
            }
            true
        }
        3 => {
            // Le quai : la clé branchée, ses fichiers entrent dans le monde.
            ouvrir_quai(e);
            true
        }
        4 => {
            if e.b.quai.attente {
                false
            } else {
                let fichiers: Vec<usize> = e.b.quai.entrees.iter().enumerate().filter(|(_, x)| !x.1).map(|(k, _)| k + 1).collect();
                for k in fichiers {
                    choisir_quai(e, k);
                }
                true
            }
        }
        5 => {
            if travaux::occupe() && s_.attente < 600 {
                false
            } else {
                // Le carnet écrit part sur la clé.
                let carnet = e.coffres.get(&s_.notes).and_then(|c| c.cases[0]);
                if let (Some(p), Some(_)) = (carnet, &e.b.quai.volume) {
                    deposer_quai(e, p);
                }
                true
            }
        }
        6 => {
            if travaux::occupe() && s_.attente < 600 {
                false
            } else {
                // Les médias de la clé : une toile en grand…
                match doc_nomme(e, "vue.jpg") {
                    Some(id) => ouvrir_media(e, id),
                    None => journal!("Monde : essai : pas de vue.jpg\n"),
                }
                true
            }
        }
        7 => {
            if !lecture::pret() && s_.attente < 900 {
                false
            } else {
                journal!("Monde : essai : toile montree\n");
                true
            }
        }
        8 => {
            // Le temps d'une capture, puis une bobine avec son son…
            if s_.attente < 300 {
                false
            } else {
                if let Some(id) = doc_nomme(e, "film.avi") {
                    ouvrir_media(e, id);
                }
                true
            }
        }
        9 => {
            if lecture::en_cours().is_some() && s_.attente < 1800 {
                false
            } else {
                // … et un cristal sonore.
                lecture::arreter();
                e.ecran = Ecran::Jeu;
                if let Some(id) = doc_nomme(e, "chant.flac") {
                    ouvrir_media(e, id);
                }
                true
            }
        }
        10 => lecture::en_cours().is_none() || s_.attente > 1800,
        11 => {
            if travaux::occupe() && s_.attente < 600 {
                false
            } else {
                e.ecran = Ecran::Jeu;
                // Un écran, l'ardoise dessus.
                let p = s_.ecran;
                changer(e, p.0, p.1, p.2, ECRAN);
                // Sous lui, de gauche à droite : l'index, le quai, l'incinérateur.
                for (dx, b) in [(-1, monde::blocs::INDEX), (0, monde::blocs::QUAI), (1, monde::blocs::INCINERATEUR)] {
                    changer(e, p.0 + dx, p.1 - 1, p.2, b);
                }
                e.b.machines.insert(p, Machine::new(2, String::new()));
                e.b.machines_changees.insert(p);
                lancer(e, p, ARDOISE);
                true
            }
        }
        12 => {
            // On attend son image, puis on la prend en main : du texte et un trait.
            let m = &e.b.machines[&s_.ecran];
            if m.l == 0 && s_.attente < 600 {
                false
            } else {
                let p = s_.ecran;
                e.ecran = Ecran::Machine(p);
                for (u, c) in [(0x0B, 'h'), (0x12, 'o'), (0x0F, 'l'), (0x04, 'a'), (0x28, '\r')] {
                    touche_machine(e, p, u, true, c as u32);
                    touche_machine(e, p, u, false, 0);
                }
                e.b.curseur = (60.0, 100.0);
                souris_machine(e, p, 0, 0, 0, 1, 1.0);
                for _ in 0..20 {
                    souris_machine(e, p, 8, 2, 0, 1, 1.0);
                }
                souris_machine(e, p, 0, 0, 0, 0, 1.0);
                true
            }
        }
        13 => {
            if s_.attente < 90 {
                false
            } else {
                e.ecran = Ecran::Jeu;
                essai_machines(e, &s_);
                true
            }
        }
        14 => {
            // Les sept machines allumées (leur image reçue), on s'en sert.
            let allumees = (0..=MACHINES.len()).filter(|&k| e.b.machines.get(&machine_essai(&s_, k)).is_some_and(|m| m.l > 0)).count();
            if allumees <= MACHINES.len() && s_.attente < 1200 {
                false
            } else {
                journal!("Monde : essai : {} machines allumees\n", allumees);
                let p = machine_essai(&s_, 0);
                taper(e, p, "ecrire essai Bonjour des machines\nliste\ncalc 6*7\nlire essai\n");
                let p = machine_essai(&s_, 1);
                taper(e, p, "Journal de bord\nPremiere page");
                touche_machine(e, p, 0x3B, true, 0);
                touche_machine(e, p, 0x3B, false, 0);
                taper(e, machine_essai(&s_, 2), "12*(3+4)\n");
                // Le chevalet : un trait de pinceau, puis la toile rangée dans le coffre.
                let p = machine_essai(&s_, 3);
                e.b.curseur = (40.0, 60.0);
                souris_machine(e, p, 0, 0, 0, 1, 1.0);
                for _ in 0..30 {
                    souris_machine(e, p, 6, 3, 0, 1, 1.0);
                }
                souris_machine(e, p, 0, 0, 0, 0, 1.0);
                touche_machine(e, p, 0x3B, true, 0);
                touche_machine(e, p, 0x3B, false, 0);
                taper(e, machine_essai(&s_, MACHINES.len()), "\n");
                true
            }
        }
        15 => {
            if s_.attente < 300 {
                false
            } else {
                journal!("Monde : essai : machines montrees\n");
                true
            }
        }
        16 => {
            if s_.attente < 120 {
                false
            } else {
                journal!("Monde : essai du bureau fini ({} documents)\n", e.b.docs.len());
                return;
            }
        }
        _ => return,
    };
    if suite {
        s_.etape += 1;
        s_.attente = 0;
    }
    e.b.essai = Some(s_);
}
