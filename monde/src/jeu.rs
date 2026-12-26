//! La boucle du jeu : commandes, joueur, survie (vie, faim, créatures, sac, coffres), mise à jour du monde
//! autour de lui (génération et maillage sur tous les cœurs), image (tramage sur tous les cœurs), interface,
//! copie à l'écran.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

use monde::blocs::{self, AIR, EAU, TORCHE};
use monde::carte::Carte;
use monde::ciel;
use monde::creatures::{Espece, Fait, Faune};
use monde::dessin::Image;
use monde::inventaire::{COFFRE_CASES, Inventaire, Pile, SAC};
use monde::joueur::{Commandes, Joueur};
use monde::lumiere::Region;
use monde::maillage::{Troncon, mailler};
use monde::math::{plancher, plancher64, racine64, v3};
use monde::objets::{self, Objet};
use monde::rendu::{self, Camera, Lignes, Scene, Textures, Trame};
use monde::sauvegarde::{self, EtatJoueur, Partie, Transaction};
use monde::survie::{Cause, Mode, Vital};
use monde::{generation, textures};
use services::{Evenement, SOURIS, TOUCHE};

use crate::journal;
use crate::systeme::{ns, s};
use crate::bureau::{self, Bureau};
use crate::audio;
use monde::sons::{self, Bruit};
use crate::{enregistreur, equipe, interface};

/// Hauteurs possibles de l'image calculée (sa largeur suit la forme de l'écran) ; 0 = celle de l'écran.
pub const HAUTEURS: [usize; 7] = [240, 300, 360, 450, 540, 720, 0];
const HAUTEUR_DEPART: usize = 2;
/// La hauteur de l'image de l'écran d'accueil.
pub const HAUTEUR_ACCUEIL: usize = 2;
const DISTANCE_DEPART: i32 = 6;
/// La barre de la création : chaque case vide de la barre en reçoit un bloc, en passant en création.
const BARRE_CREATION: [u8; 9] = [
    blocs::HERBE,
    blocs::TERRE,
    blocs::PIERRE,
    blocs::PAVES,
    blocs::PLANCHES,
    blocs::BRIQUES,
    blocs::TRONC,
    blocs::SABLE,
    TORCHE,
];
/// Temps de mise à jour du monde par image (µs), une fois le monde autour du joueur prêt.
const BUDGET: u64 = 4000;
/// Portée pour frapper une créature (blocs).
const PORTEE_COUP: f64 = 3.5;

// Touches (usage USB, c'est-à-dire la place de la touche : ZQSD sur un clavier français, WASD ailleurs).
const T_AVANT: u32 = 0x1A;
const T_GAUCHE: u32 = 0x04;
const T_ARRIERE: u32 = 0x16;
const T_DROITE: u32 = 0x07;
const T_POSER: u32 = 0x08;
const T_CASSER: u32 = 0x1B;
const T_DESCENDRE: u32 = 0x06;
const T_VOL: u32 = 0x19;
const T_HEURE: u32 = 0x17;
/// R, en pause pendant une visite : rentrer chez soi.
const T_RENTRER: u32 = 0x15;
const T_HABITANTS: u32 = 0x0B;
const T_REGLAGES: u32 = 0x0A;
const T_INSTALLER: u32 = 0x0C;
const T_ESPACE: u32 = 0x2C;
const T_ECHAP: u32 = 0x29;
const T_TAB: u32 = 0x2B;
const T_F3: u32 = 0x3C;
const T_F4: u32 = 0x3D;
const T_F5: u32 = 0x3E;
const T_F6: u32 = 0x3F;
const T_DROITE_F: u32 = 0x4F;
const T_GAUCHE_F: u32 = 0x50;
const T_BAS_F: u32 = 0x51;
const T_HAUT_F: u32 = 0x52;
const T_UN: u32 = 0x1E;
const T_MOINS: u32 = 0x2D;
const T_PLUS: u32 = 0x2E;
const T_MOINS_PAVE: u32 = 0x56;
const T_PLUS_PAVE: u32 = 0x57;
const T_MAJ: u32 = 0xE1;
const T_ENTREE: u32 = 0x28;
const T_EFFACER: u32 = 0x2A;
const T_ENTREE_PAVE: u32 = 0x58;

/// Cases de travail partagées par l'équipe : chaque participant n'écrit que la sienne.
struct Cases<T>(Vec<UnsafeCell<T>>);

unsafe impl<T: Send> Sync for Cases<T> {}

impl<T> Cases<T> {
    #[allow(clippy::mut_from_ref)]
    unsafe fn case(&self, i: usize) -> &mut T {
        unsafe { &mut *self.0[i].get() }
    }
}

/// Ce que montre l'écran par-dessus le monde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ecran {
    Jeu,
    Pause,
    /// Le sac et les recettes (le catalogue en création).
    Sac,
    /// Un coffre ou une sacoche, et le sac.
    Coffre((i32, i32, i32)),
    /// À terre : en attendant de revenir.
    Mort(Cause),
    /// Un carnet du sac (sa case), ouvert pour l'écrire.
    Carnet(usize),
    /// L'index (recherche), l'incinérateur, le quai d'échange, et le sac.
    Index,
    Incinerateur,
    Quai,
    /// Choix du programme d'un écran.
    Programmes((i32, i32, i32)),
    /// Un écran pris en main : clavier et souris vont à son programme.
    Machine((i32, i32, i32)),
    /// Une toile ou une bobine montrée en grand (`lecture`).
    Media,
    /// Les habitants et la sécurité (depuis la pause).
    Habitants,
    /// Un formulaire : qui joue, accueillir un habitant, changer son mot de passe.
    Formulaire,
    /// Le journal de sécurité.
    Journal,
    /// À qui est un coffre ou une machine, ses droits.
    Reglages((i32, i32, i32)),
    /// Installer le système sur un disque (depuis la pause).
    Installation,
}

impl Ecran {
    /// Le sac est montré, avec la souris (sac, coffre, index, incinérateur, quai, programmes).
    pub fn sac_ouvert(self) -> bool {
        matches!(self, Ecran::Sac | Ecran::Coffre(_) | Ecran::Index | Ecran::Incinerateur | Ecran::Quai | Ecran::Programmes(_))
    }

    /// Le joueur est arrêté (pause, habitants : personne ne le dirige).
    pub fn fige(self) -> bool {
        matches!(self, Ecran::Pause | Ecran::Habitants | Ecran::Formulaire | Ecran::Journal | Ecran::Installation)
    }

    /// Les écrans des habitants, qui prennent le clavier.
    fn habitants(self) -> bool {
        matches!(self, Ecran::Habitants | Ecran::Formulaire | Ecran::Journal | Ecran::Reglages(_) | Ecran::Installation)
    }
}

pub struct Etat {
    pub carte: Carte,
    pub textures: Box<Textures>,
    pub joueur: Joueur,
    pub temps: f32,
    pub distance: i32,
    pub hauteur: usize,
    pub infos: bool,
    pub ecran: Ecran,
    /// Case choisie dans la barre (0 à 8).
    pub choix: usize,
    touches: [bool; 256],
    boutons: u32,
    repetition: f32,
    /// Décalages des colonnes autour du joueur, des plus proches aux plus lointaines (rayon 14).
    autour: Vec<(i32, i32)>,
    regions: Cases<Region>,
    sorties: Cases<Option<[Troncon; 4]>>,
    // Survie.
    pub mode: Mode,
    pub vital: Vital,
    pub sac: Inventaire,
    pub coffres: BTreeMap<(i32, i32, i32), Inventaire>,
    coffres_changes: BTreeSet<(i32, i32, i32)>,
    pub lit: Option<(i32, i32, i32)>,
    pub faune: Faune,
    /// Postes à portée quand le sac est ouvert : (établi, fourneau).
    pub postes: (bool, bool),
    /// Écrans du sac : curseur (pixels de l'image), pile tenue, défilement de la liste.
    pub curseur: (f32, f32),
    pub main: Option<Pile>,
    pub defilement: usize,
    /// Bloc qu'on casse et avancement (0 à 1).
    pub casse: Option<((i32, i32, i32), f32)>,
    /// Message en bas de l'écran, et le temps qu'il reste affiché.
    pub message: Option<(String, f32)>,
    recharge: f32,
    hasard: u64,
    naissances: [u32; 2],
    // Enregistrement.
    pub partie_ecrite: Vec<u8>,
    pub joueur_ecrit: Vec<u8>,
    enregistre: u64,
    /// Le bureau : documents, coffres-dossiers, écrans.
    pub b: Bureau,
    /// Son : distance marchée depuis le dernier pas, écrans dont on entend le programme.
    pas: f64,
    ecrans_sonores: Vec<(u64, sons::Position)>,
    dans_eau: bool,
    cris: f32,
    /// Les circuits.
    pub k: crate::courant::Courant,
    /// L'antenne : visites entre amis.
    pub a: crate::antenne::Antenne,
    /// Les habitants : qui joue, à qui sont coffres et machines, journal de sécurité.
    pub h: crate::habitants::Habitants,
    pub inst: crate::installer::Installateur,
}

/// Enregistrement continu : au plus une transaction par seconde.
const ENREGISTREMENT: u64 = 1_000_000_000;

/// Un texte sans accents (pour le journal).
pub fn ascii(t: &str) -> String {
    let mut s = String::new();
    for c in t.chars() {
        let (a, b) = monde::police::ramener(c);
        s.push(a.to_ascii_lowercase());
        if let Some(b) = b {
            s.push(b.to_ascii_lowercase());
        }
    }
    s
}

impl Etat {
    fn hasard(&mut self) -> u32 {
        let mut x = self.hasard;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.hasard = x;
        (x >> 32) as u32
    }

    pub fn dire(&mut self, m: String) {
        self.message = Some((m, 2.5));
    }

    /// L'objet dans la main (case choisie de la barre).
    pub fn en_main(&self) -> Option<Objet> {
        self.sac.cases[self.choix].map(|p| p.objet)
    }

    pub fn nuit(&self) -> bool {
        ciel::ambiance(self.temps).niveau < 120
    }

    /// Met des objets dans le sac ; dit ce qui est ramassé (ou perdu, sac plein).
    pub fn ramasser(&mut self, o: Objet, n: u8) {
        let reste = self.sac.ajouter(o, n);
        if reste < n {
            audio::jouer(Bruit::Ramasse, None, 0.35);
            self.dire(format!("+{} {}", n - reste, objets::nom(o)));
            journal!("Monde : +{} {}\n", n - reste, ascii(objets::nom(o)));
        }
        if reste > 0 {
            self.dire(String::from("Sac plein"));
        }
    }

    /// Change de mode.
    pub fn changer_mode(&mut self, m: Mode) {
        self.mode = m;
        if m != Mode::Creation {
            self.joueur.vol = false;
        } else {
            for (i, &b) in BARRE_CREATION.iter().enumerate() {
                if self.sac.cases[i].is_none() {
                    self.sac.cases[i] = Some(Pile::new(Objet::from(b), 64));
                }
            }
        }
        self.casse = None;
        self.dire(format!("Mode {}", m.nom()));
        journal!("Monde : mode {}\n", ascii(m.nom()));
    }

    /// Le contenu d'un coffre (créé vide à la première ouverture).
    pub fn coffre(&mut self, p: (i32, i32, i32)) -> &mut Inventaire {
        let n = if self.carte.bloc(p.0, p.1, p.2) == blocs::SACOCHE { SAC } else { COFFRE_CASES };
        self.coffres.entry(p).or_insert_with(|| Inventaire::new(n))
    }

    pub fn coffre_change(&mut self, p: (i32, i32, i32)) {
        self.coffres_changes.insert(p);
    }

    /// Ferme l'écran du sac ou du coffre : la pile tenue retourne dans le sac (ou le coffre). Faux s'il n'y a
    /// pas la place (l'écran reste ouvert).
    pub fn fermer(&mut self) -> bool {
        if let Some(p) = self.main.take() {
            let mut reste = self.sac.ajouter_pile(p);
            if let (Some(r), Ecran::Coffre(c)) = (reste, self.ecran) {
                reste = self.coffre(c).ajouter_pile(r);
                self.coffre_change(c);
            }
            if reste.is_some() {
                self.main = reste;
                self.dire(String::from("Pas de place pour ce que vous tenez"));
                return false;
            }
        }
        // Une sacoche vidée s'en va.
        if let Ecran::Coffre(c) = self.ecran
            && self.carte.bloc(c.0, c.1, c.2) == blocs::SACOCHE
            && self.coffres.get(&c).is_none_or(Inventaire::vide)
        {
            self.coffres.remove(&c);
            self.coffre_change(c);
            changer(self, c.0, c.1, c.2, AIR);
        }
        self.b.edition = false;
        self.ecran = Ecran::Jeu;
        true
    }

    /// Ouvre le sac : les postes à moins de 4 blocs comptent.
    pub fn ouvrir_sac(&mut self) {
        let (x, y, z) = self.joueur.yeux();
        let (x, y, z) = (plancher64(x) as i32, plancher64(y) as i32, plancher64(z) as i32);
        let mut postes = (false, false);
        for dy in -4..=4 {
            for dz in -4..=4 {
                for dx in -4..=4 {
                    match self.carte.bloc(x + dx, y + dy, z + dz) {
                        blocs::ETABLI => postes.0 = true,
                        blocs::FOURNEAU => postes.1 = true,
                        _ => {}
                    }
                }
            }
        }
        self.postes = postes;
        self.defilement = 0;
        self.ecran = Ecran::Sac;
    }
}

/// La graine d'un nouveau monde : tirée au hasard, ou imposée par l'option d'essai `graine=N` (décimal).
fn nouvelle_graine() -> u32 {
    let imposee = s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix("graine=")?.parse().ok());
    imposee.unwrap_or_else(|| (s().aleatoire)() as u32)
}

pub fn jouer() -> ! {
    // Qui joue : rien du monde ne se lit avant (le magasin est chiffré avec la clé de ses habitants).
    let mut trame = Trame::new(1, 1);
    let mut colonnes: Vec<u16> = Vec::new();
    let session = crate::habitants::accueillir(&mut trame, &mut colonnes);
    let habitant = session.as_ref().map(|s| s.nom.clone());
    let reprise = enregistreur::reprendre(habitant.as_deref(), || {
        let graine = nouvelle_graine();
        let j = Joueur::new(generation::apparition(graine));
        (graine, Partie::de(&j, 0.0, 0, DISTANCE_DEPART, HAUTEUR_DEPART))
    });
    let graine = reprise.as_ref().map_or_else(nouvelle_graine, |r| r.graine);
    let participants = equipe::participants();
    let ecran = s().ecran;
    journal!(
        "Monde : graine {:#010x}, {} coeurs, ecran {}x{}\n",
        graine,
        participants,
        ecran.largeur,
        ecran.hauteur
    );
    let mut e = Etat {
        carte: Carte::new(graine),
        textures: textures::creer(),
        joueur: Joueur::new(generation::apparition(graine)),
        temps: 0.0,
        distance: DISTANCE_DEPART,
        hauteur: HAUTEUR_DEPART,
        infos: false,
        ecran: Ecran::Jeu,
        choix: 0,
        touches: [false; 256],
        boutons: 0,
        repetition: 0.0,
        autour: rendu::anneau(14),
        regions: Cases((0..participants).map(|_| UnsafeCell::new(Region::new())).collect()),
        sorties: Cases((0..participants).map(|_| UnsafeCell::new(None)).collect()),
        mode: Mode::Survie,
        vital: Vital::default(),
        sac: Inventaire::new(SAC),
        coffres: BTreeMap::new(),
        coffres_changes: BTreeSet::new(),
        lit: None,
        faune: Faune::new((s().aleatoire)()),
        postes: (false, false),
        curseur: (0.0, 0.0),
        main: None,
        defilement: 0,
        casse: None,
        message: None,
        recharge: 0.0,
        hasard: (s().aleatoire)() | 1,
        naissances: [0; 2],
        partie_ecrite: Vec::new(),
        joueur_ecrit: Vec::new(),
        enregistre: 0,
        b: Bureau::default(),
        pas: 0.0,
        ecrans_sonores: Vec::new(),
        dans_eau: false,
        cris: 0.0,
        k: Default::default(),
        a: Default::default(),
        h: Default::default(),
        inst: Default::default(),
    };
    if let Some(r) = reprise {
        for (c, m) in r.colonnes {
            e.carte.reprendre(c.0, c.1, m);
        }
        if let Some(t) = r.temps {
            e.temps = t;
        }
        if let Some(p) = r.partie {
            p.appliquer(&mut e.joueur);
            e.choix = usize::from(p.choix).min(8);
            e.distance = i32::from(p.distance).clamp(2, 12);
            e.hauteur = usize::from(p.hauteur).min(HAUTEURS.len() - 1);
            e.partie_ecrite = p.coder();
        }
        if let Some(j) = r.joueur {
            e.joueur_ecrit = j.coder();
            (e.mode, e.lit, e.vital, e.sac) = (j.mode, j.lit, j.vital, j.sac);
        }
        e.coffres = r.coffres.into_iter().collect();
        e.b.reprendre(r.bureau);
        enregistreur::lancer();
    }
    if e.mode != Mode::Creation {
        e.joueur.vol = false;
    }
    journal!("Monde : mode {}, vie {}, satiete {}\n", ascii(e.mode.nom()), e.vital.vie, e.vital.satiete);
    crate::habitants::ouvrir(&mut e, session);
    // Le monde autour du point d'apparition, avant la première image.
    let debut = ns();
    loop {
        let (generees, maillees) = mettre_a_jour(&mut e, 50_000);
        if generees == 0 && maillees == 0 {
            break;
        }
        afficher_attente(&e, &mut trame, &mut colonnes);
    }
    journal!("Monde : pret en {} ms\n", (ns() - debut) / 1_000_000);
    // Arrêté à terre : on revient.
    if e.vital.vie <= 0.0 {
        revenir(&mut e);
    }
    // Le bureau : ce qui a passé 30 jours dans un incinérateur brûle ; les écrans se rallument.
    if audio::lancer() {
        audio::oreille(e.joueur.yeux(), e.joueur.lacet);
        audio::jouer(Bruit::Carillon, None, 0.8);
    }
    if e.h.actif && enregistreur::present() {
        crate::maisons::lancer();
    }
    if !enregistreur::present() {
        e.message = Some((String::from("Attention : aucun disque pour ce monde, rien ne sera enregistré"), 15.0));
    }
    bureau::preparer(&mut e);
    crate::courant::charger(&mut e);
    bureau::bruler_vieux(&mut e);
    bureau::rallumer(&mut e);
    journal!("Monde : bureau, {} documents, {} coffres nommes, {} ecrans\n", e.b.docs.len(), e.b.etiquettes.len(), e.b.machines.len());
    if s().option("test-bureau") && e.b.docs.is_empty() {
        bureau::essai_commencer(&mut e);
    }
    if s().option("test-caisson-monde") && e.b.machines.is_empty() {
        bureau::essai_caisson(&mut e);
    }
    if s().option("test-terminal") {
        bureau::essai_terminal(&mut e);
    }
    crate::antenne::preparer(&mut e);

    let mut avant = ns();
    let mut bilan = (avant, 0u32, 0u64, 0u64);
    let mut secondes = 0u32;
    let mut repli_dit = false;
    let mut fps = 0;
    let mut temps_image = 0.0;
    loop {
        let maintenant = ns();
        let dt = ((maintenant - avant) as f64 / 1e9).min(0.1);
        avant = maintenant;
        // Commandes.
        let mut actions = Actions::default();
        let mut ev = Evenement::default();
        while (s().evenement)(&mut ev) {
            commande(&mut e, &ev, &mut actions, trame.l, trame.h);
        }
        bureau::recevoir_travaux(&mut e);
        for m in crate::lecture::messages() {
            e.dire(m);
        }
        if e.b.essai.is_some() {
            bureau::essai_avancer(&mut e);
        }
        bureau::essai_ecran_suivre(&mut e);
        crate::courant::essai(&mut e);
        crate::habitants::avancer(&mut e);
        crate::installer::avancer(&mut e);
        if !e.ecran.fige() {
            jouer_image(&mut e, &actions, dt);
            crate::courant::avancer(&mut e, dt);
        }
        bureau::mettre_a_jour_ecrans(&mut e);
        crate::machines::demandes(&mut e);
        crate::antenne::avancer(&mut e, dt as f32);
        bureau::guide_atteint(&mut e);
        audio::oreille(e.joueur.yeux(), e.joueur.lacet);
        let ecrans: Vec<(u64, sons::Position)> =
            e.b.machines.iter().filter_map(|(p, m)| m.pid.map(|pid| (pid, (p.0 as f32 + 0.5, p.1 as f32 + 0.5, p.2 as f32 + 0.5)))).collect();
        if ecrans != e.ecrans_sonores {
            audio::ecrans(ecrans.clone());
            e.ecrans_sonores = ecrans;
        }
        if let Some((_, t)) = &mut e.message {
            *t -= dt as f32;
            if *t <= 0.0 {
                e.message = None;
            }
        }
        enregistrer(&mut e, maintenant);
        // Monde autour du joueur.
        let t0 = ns();
        mettre_a_jour(&mut e, BUDGET);
        let t1 = ns();
        // Image.
        let faces = dessiner(&mut e, &mut trame, &mut colonnes, fps, temps_image);
        let t2 = ns();
        temps_image = (t2 - t1) as f32 / 1e6;
        bilan.1 += 1;
        bilan.2 += t1 - t0;
        bilan.3 += t2 - t1;
        if t2 - bilan.0 >= 1_000_000_000 {
            fps = bilan.1;
            secondes += 1;
            if secondes == 5 {
                // Le monde tourne depuis 5 s : un système à l'essai (une mise à jour) se confirme.
                (s().systeme)(services::systeme::CONFIRMER);
            }
            // Une mise à jour n'a pas démarré : le système d'avant a repris, on le dit une fois dans le monde.
            if !repli_dit && e.ecran == Ecran::Jeu {
                repli_dit = true;
                let r = ((s().systeme)(services::systeme::ETAT) >> 24) as u8;
                if r != 0 {
                    e.message = Some((String::from("La mise à jour n'a pas démarré : retour à la version d'avant"), 8.0));
                    journal!("Monde : la mise a jour en {} n'a pas demarre, la version d'avant tourne\n", r as char);
                }
            }
            if secondes % 10 == 2 {
                journal!(
                    "Monde : {} images/s (dessin {} ms, monde {} ms), {}x{}, {} faces\n",
                    bilan.1,
                    bilan.3 / u64::from(bilan.1.max(1)) / 1_000_000,
                    bilan.2 / u64::from(bilan.1.max(1)) / 1_000_000,
                    trame.l,
                    trame.h,
                    faces
                );
                journal!(
                    "Monde : {} trotteurs, {} rodeurs, mode {}, vie {}, satiete {}\n",
                    e.faune.compter(Espece::Trotteur),
                    e.faune.compter(Espece::Rodeur),
                    ascii(e.mode.nom()),
                    e.vital.vie,
                    e.vital.satiete
                );
                if audio::trames() > 0 {
                    journal!("Monde : son, {} trames melangees\n", audio::trames());
                }
            }
            bilan = (t2, 0, 0, 0);
        }
        // Pas plus de 60 images par seconde.
        let fin = maintenant + 16_666_666;
        let t = ns();
        if t < fin {
            (s().dormir)((fin - t) / 1000);
        }
    }
}

/// Enregistre tout de suite ce qui a changé, et attend que ce soit écrit.
pub(crate) fn enregistrer_maintenant(e: &mut Etat) {
    e.enregistre = 0;
    enregistrer(e, ns().max(ENREGISTREMENT));
    while enregistreur::present() && !enregistreur::libre() {
        (s().dormir)(10_000);
    }
}

/// Confie à l'enregistreur ce qui a changé (colonnes, coffres, joueur), au plus une fois par seconde.
fn enregistrer(e: &mut Etat, maintenant: u64) {
    // En visite chez un ami : rien de ce monde-là n'est enregistré ici.
    if crate::antenne::en_visite(e) || !enregistreur::present() || maintenant - e.enregistre < ENREGISTREMENT || !enregistreur::libre() {
        return;
    }
    e.enregistre = maintenant;
    let mut t = Transaction::default();
    for ((cx, cz), m) in e.carte.prendre_changees() {
        let cle = sauvegarde::cle_colonne(cx, cz);
        if m.is_empty() {
            t.supprimer(cle.as_bytes());
        } else {
            t.poser(cle.as_bytes(), &sauvegarde::coder_colonne(m));
        }
    }
    for p in core::mem::take(&mut e.coffres_changes) {
        let cle = sauvegarde::cle_coffre(p.0, p.1, p.2);
        match e.coffres.get(&p) {
            Some(inv) => t.poser(cle.as_bytes(), &inv.coder()),
            None => t.supprimer(cle.as_bytes()),
        }
    }
    e.b.enregistrer(&mut t);
    crate::habitants::enregistrer(e, &mut t);
    if core::mem::take(&mut e.k.reglages_changes) {
        t.poser(crate::courant::CLE, &crate::courant::coder_reglages(&e.k));
    }
    let p = Partie::de(&e.joueur, e.temps, e.choix, e.distance, e.hauteur).coder();
    // Le joueur et l'heure : seulement s'il a bougé (l'heure seule ne compte pas, elle avance toujours).
    let bouge = e.partie_ecrite.len() != p.len() || e.partie_ecrite[1..33] != p[1..33] || e.partie_ecrite[37..] != p[37..];
    if bouge || !t.vide() {
        // L'heure du monde, et la place de l'habitant qui joue.
        t.poser(sauvegarde::CLE_PARTIE, &p);
        if e.h.actif {
            t.poser(crate::habitants::cle_partie(e).as_bytes(), &p);
        }
        e.partie_ecrite = p;
    }
    let j = EtatJoueur { mode: e.mode, lit: e.lit, vital: e.vital, sac: e.sac.clone() }.coder();
    if j != e.joueur_ecrit {
        t.poser(crate::habitants::cle_joueur(e).as_bytes(), &j);
        e.joueur_ecrit = j;
    }
    if !t.vide() {
        enregistreur::confier(t);
    }
}

#[derive(Default)]
struct Actions {
    casser: bool,
    poser: bool,
}

fn commande(e: &mut Etat, ev: &Evenement, a: &mut Actions, l: usize, h: usize) {
    // Un écran pris en main : tout va à son programme, sauf Échap qui le lâche (Ctrl + Échap : Échap pour le
    // programme, dont les éditeurs ont besoin).
    if let Ecran::Machine(p) = e.ecran {
        if ev.genre == SOURIS {
            e.boutons = ev.boutons;
            let k = l as f32 / s().ecran.largeur.max(1) as f32;
            let echelle = e.b.machines.get(&p).map_or(1.0, |m| {
                let (_, _, ml, _) = bureau::cadre_machine(m, l, h);
                k * m.l as f32 / ml.max(1) as f32
            });
            bureau::souris_machine(e, p, ev.dx, ev.dy, ev.molette, ev.boutons, echelle);
        } else if ev.genre == TOUCHE && ev.usage <= 255 {
            let deja = e.touches[ev.usage as usize];
            e.touches[ev.usage as usize] = ev.appuyee;
            let ctrl = e.touches[0xE0] || e.touches[0xE4];
            if ev.usage == T_ECHAP && !ctrl {
                if ev.appuyee && !deja {
                    e.ecran = Ecran::Jeu;
                    journal!("Monde : ecran lache\n");
                }
            } else {
                bureau::touche_machine(e, p, ev.usage, ev.appuyee, ev.caractere);
            }
        }
        return;
    }
    // Les écrans des habitants : tout le clavier va à eux (la souris ne fait rien).
    if e.ecran.habitants() {
        if ev.genre == TOUCHE && ev.usage <= 255 {
            e.touches[ev.usage as usize] = ev.appuyee;
            if ev.appuyee {
                match e.ecran {
                    Ecran::Formulaire => crate::habitants::touche_formulaire(e, ev.usage, ev.caractere),
                    Ecran::Reglages(p) => crate::habitants::touche_reglages(e, p, ev.usage, ev.caractere),
                    Ecran::Habitants => crate::habitants::touche_habitants(e, ev.usage),
                    Ecran::Installation => crate::installer::touche(e, ev.usage),
                    _ => crate::habitants::touche_journal(e, ev.usage),
                }
            }
        } else if ev.genre == SOURIS {
            e.boutons = ev.boutons;
        }
        return;
    }
    // Du texte : carnet, recherche de l'index, nom d'un coffre.
    let saisie = matches!(e.ecran, Ecran::Carnet(_) | Ecran::Index) || (matches!(e.ecran, Ecran::Coffre(_)) && e.b.edition);
    if saisie && ev.genre == TOUCHE && ev.appuyee && ev.usage <= 255 {
        e.touches[ev.usage as usize] = true;
        texte(e, ev.usage, ev.caractere);
        return;
    }
    let sac_ouvert = e.ecran.sac_ouvert();
    if ev.genre == SOURIS {
        let nouveaux = ev.boutons & !e.boutons;
        e.boutons = ev.boutons;
        if sac_ouvert {
            let k = l as f32 / s().ecran.largeur.max(1) as f32;
            e.curseur.0 = (e.curseur.0 + ev.dx as f32 * k).clamp(0.0, l as f32 - 1.0);
            e.curseur.1 = (e.curseur.1 + ev.dy as f32 * k).clamp(0.0, h as f32 - 1.0);
            if ev.molette != 0 {
                interface::molette(e, -ev.molette);
            }
            if nouveaux & 1 != 0 {
                interface::clic(e, l, h, false);
            }
            if nouveaux & 2 != 0 {
                interface::clic(e, l, h, true);
            }
            return;
        }
        if e.ecran == Ecran::Jeu {
            e.joueur.tourner(-(ev.dx as f32) * 0.0024, -(ev.dy as f32) * 0.0024);
            if ev.molette != 0 {
                e.choix = (e.choix as i32 + ev.molette.signum()).rem_euclid(9) as usize;
            }
            a.casser |= nouveaux & 1 != 0;
            a.poser |= nouveaux & 2 != 0;
            if nouveaux != 0 {
                e.repetition = 0.25;
            }
        }
        return;
    }
    if ev.genre != TOUCHE || ev.usage > 255 {
        return;
    }
    let u = ev.usage;
    let deja = e.touches[u as usize];
    e.touches[u as usize] = ev.appuyee;
    if !ev.appuyee || deja {
        return;
    }
    if let Ecran::Mort(_) = e.ecran {
        if u == T_ESPACE {
            revenir(e);
        }
        return;
    }
    match u {
        T_ECHAP if e.ecran == Ecran::Media => {
            crate::lecture::arreter();
            e.ecran = Ecran::Jeu;
        }
        T_ECHAP if sac_ouvert => {
            e.fermer();
        }
        _ if matches!(e.ecran, Ecran::Carnet(_) | Ecran::Machine(_)) => {}
        T_ECHAP => e.ecran = if e.ecran == Ecran::Pause { Ecran::Jeu } else { Ecran::Pause },
        T_HABITANTS if e.ecran == Ecran::Pause => crate::habitants::ouvrir_habitants(e),
        T_INSTALLER if e.ecran == Ecran::Pause => crate::installer::ouvrir(e),
        T_REGLAGES if e.ecran == Ecran::Jeu => crate::habitants::ouvrir_reglages(e),
        T_RENTRER if e.ecran == Ecran::Pause && crate::antenne::en_visite(e) => {
            crate::antenne::quitter(e);
            e.ecran = Ecran::Jeu;
        }
        T_TAB if sac_ouvert => {
            e.fermer();
        }
        T_TAB if e.ecran == Ecran::Jeu => {
            e.ouvrir_sac();
            e.curseur = (l as f32 / 2.0, h as f32 / 2.0);
            journal!("Monde : sac ouvert\n");
        }
        T_F4 => {
            let m = e.mode.suivant();
            e.changer_mode(m);
        }
        T_F3 => e.infos = !e.infos,
        _ if e.ecran != Ecran::Jeu => {
            if sac_ouvert && (T_UN..T_UN + 9).contains(&u) {
                interface::vers_barre(e, l, h, (u - T_UN) as usize);
            }
        }
        T_CASSER => {
            a.casser = true;
            e.repetition = 0.25;
        }
        T_POSER => {
            a.poser = true;
            e.repetition = 0.25;
        }
        T_VOL if e.mode == Mode::Creation => {
            e.joueur.vol = !e.joueur.vol;
            e.joueur.vy = 0.0;
        }
        T_HEURE => e.temps += ciel::JOUR / 24.0,
        T_F5 => e.hauteur = e.hauteur.saturating_sub(1),
        T_F6 => e.hauteur = (e.hauteur + 1).min(HAUTEURS.len() - 1),
        T_MOINS | T_MOINS_PAVE => e.distance = (e.distance - 1).max(2),
        T_PLUS | T_PLUS_PAVE => e.distance = (e.distance + 1).min(12),
        _ if (T_UN..T_UN + 9).contains(&u) => e.choix = (u - T_UN) as usize,
        _ => {}
    }
}

/// Une touche dans un écran où l'on écrit.
fn texte(e: &mut Etat, u: u32, caractere: u32) {
    let max = match e.ecran {
        Ecran::Carnet(_) => monde::documents::CARNET_MAX,
        Ecran::Index => 40,
        _ => 32,
    };
    match (u, e.ecran) {
        (T_ECHAP, Ecran::Carnet(i)) => bureau::fermer_carnet(e, i),
        (T_ECHAP, Ecran::Coffre(_)) => e.b.edition = false,
        (T_ECHAP | T_TAB, Ecran::Index) => {
            e.fermer();
        }
        (T_ENTREE | T_ENTREE_PAVE, Ecran::Carnet(_)) if e.b.saisie.len() < max => e.b.saisie.push('\n'),
        (T_ENTREE | T_ENTREE_PAVE, Ecran::Coffre(p)) => {
            let nom = core::mem::take(&mut e.b.saisie);
            bureau::nommer_coffre(e, p, &nom);
            e.b.edition = false;
        }
        (T_ENTREE | T_ENTREE_PAVE, Ecran::Index) => bureau::montrer_trouve(e, 0),
        (T_EFFACER, _) => {
            e.b.saisie.pop();
            if e.ecran == Ecran::Index {
                bureau::chercher(e);
            }
        }
        _ => {
            let Some(c) = char::from_u32(caractere).filter(|c| !c.is_control()) else { return };
            if e.b.saisie.len() + c.len_utf8() <= max {
                e.b.saisie.push(c);
                if e.ecran == Ecran::Index {
                    bureau::chercher(e);
                }
            }
        }
    }
}

fn jouer_image(e: &mut Etat, a: &Actions, dt: f64) {
    let actif = e.ecran == Ecran::Jeu;
    let t = e.touches;
    let tourner = 1.8 * dt as f32;
    let (mut dl, mut dt_) = (0.0, 0.0);
    if actif {
        if t[T_GAUCHE_F as usize] {
            dl += tourner;
        }
        if t[T_DROITE_F as usize] {
            dl -= tourner;
        }
        if t[T_HAUT_F as usize] {
            dt_ += tourner;
        }
        if t[T_BAS_F as usize] {
            dt_ -= tourner;
        }
    }
    e.joueur.tourner(dl, dt_);
    let c = if actif {
        Commandes {
            avant: t[T_AVANT as usize],
            arriere: t[T_ARRIERE as usize],
            gauche: t[T_GAUCHE as usize],
            droite: t[T_DROITE as usize],
            saut: t[T_ESPACE as usize],
            descendre: t[T_DESCENDRE as usize] || t[T_MAJ as usize],
        }
    } else {
        Commandes::default()
    };
    let mort = matches!(e.ecran, Ecran::Mort(_));
    let (x0, z0, au_sol) = (e.joueur.x, e.joueur.z, e.joueur.au_sol);
    if !mort {
        e.joueur.avancer(&e.carte, &c, dt);
    }
    bruits_du_joueur(e, x0, z0, au_sol);
    bruits_des_creatures(e, dt as f32);
    e.temps += dt as f32;
    // Survie : effort, chute, air, faim ; créatures.
    if !mort {
        let (fx, fz) = (e.joueur.x - x0, e.joueur.z - z0);
        let fait = racine64(fx * fx + fz * fz) as f32;
        let mode = e.mode;
        e.vital.effort(fait * 0.01 + if c.saut && au_sol { 0.1 } else { 0.0 }, mode);
        let mut cause = e.vital.chute(e.joueur.chute, mode);
        let sous_l_eau = e.joueur.tete_dans_eau(&e.carte);
        cause = cause.or(e.vital.avancer(dt as f32, mode, sous_l_eau));
        if let Some(c) = cause {
            mourir(e, c);
        }
    }
    let (nuit, hostiles) = (e.nuit(), e.mode == Mode::Survie);
    for f in e.faune.avancer(&e.carte, &e.joueur, dt as f32, nuit, hostiles) {
        match f {
            Fait::Coup(d, px, pz) => {
                if !matches!(e.ecran, Ecran::Mort(_)) {
                    audio::jouer(Bruit::Blesse, None, 0.9);
                    e.joueur.pousse = (px, pz);
                    e.joueur.vy = e.joueur.vy.max(4.0);
                    if let Some(c) = e.vital.blesser(d, e.mode, Cause::Creature) {
                        mourir(e, c);
                    }
                }
            }
            Fait::Apparue(esp) => {
                let k = if esp == Espece::Trotteur { 0 } else { 1 };
                e.naissances[k] += 1;
                if e.naissances[k] <= 3 {
                    journal!("Monde : un {} apparait\n", esp.nom());
                }
            }
            Fait::Dissipee(_) => {}
        }
    }
    e.recharge = (e.recharge - dt as f32).max(0.0);
    if !actif {
        e.casse = None;
        return;
    }
    // Casser (en gardant le bouton ou la touche) et poser, utiliser (toutes les 0,25 s en gardant).
    let garde_casser = e.boutons & 1 != 0 || t[T_CASSER as usize];
    let garde_poser = e.boutons & 2 != 0 || t[T_POSER as usize];
    let (mut casser_coup, mut poser) = (a.casser, a.poser);
    if garde_casser || garde_poser {
        e.repetition -= dt as f32;
        if e.repetition <= 0.0 {
            e.repetition = 0.25;
            casser_coup |= garde_casser;
            poser |= garde_poser;
        }
    }
    // Une créature visée, plus près qu'un bloc ?
    let visee = e.joueur.viser(&e.carte);
    let (ox, oy, oz) = e.joueur.yeux();
    let regard = e.joueur.regard();
    let creature = e.faune.viser((ox, oy, oz), regard, PORTEE_COUP).filter(|&(_, d)| {
        visee.is_none_or(|v| {
            let (bx, by, bz) = v.bloc;
            let (dx, dy, dz) = (f64::from(bx) + 0.5 - ox, f64::from(by) + 0.5 - oy, f64::from(bz) + 0.5 - oz);
            let db = racine64(dx * dx + dy * dy + dz * dz);
            d < db - 0.3
        })
    });
    if let Some((i, _)) = creature {
        e.casse = None;
        if (a.casser || (casser_coup && garde_casser)) && e.recharge <= 0.0 {
            e.recharge = 0.4;
            frapper(e, i, regard);
        }
    } else if garde_casser || a.casser {
        match visee {
            Some(v) if e.mode == Mode::Creation => {
                if casser_coup {
                    let (x, y, z) = v.bloc;
                    casser(e, x, y, z);
                }
            }
            Some(v) => {
                let temps = objets::temps_casser(e.carte.bloc(v.bloc.0, v.bloc.1, v.bloc.2), e.en_main());
                let avance = match e.casse {
                    Some((p, f)) if p == v.bloc => f,
                    _ => 0.0,
                };
                let f = avance + dt as f32 / temps.max(0.001);
                // Un coup toutes les 0,25 s pendant qu'on casse.
                if f < 1.0 && plancher(f * temps / 0.25) != plancher(avance * temps / 0.25) {
                    let b = e.carte.bloc(v.bloc.0, v.bloc.1, v.bloc.2);
                    audio::jouer_bloc(Bruit::Coup(sons::matiere(b)), v.bloc, 0.7);
                }
                if f >= 1.0 {
                    e.casse = None;
                    let (x, y, z) = v.bloc;
                    casser(e, x, y, z);
                } else {
                    e.casse = Some((v.bloc, f));
                }
            }
            None => e.casse = None,
        }
    } else {
        e.casse = None;
    }
    if poser {
        utiliser(e, visee, a.poser);
    }
}

/// Pas (selon le sol), chute, plongeon.
fn bruits_du_joueur(e: &mut Etat, x0: f64, z0: f64, au_sol: bool) {
    let (dx, dz) = (e.joueur.x - x0, e.joueur.z - z0);
    let pieds = (plancher64(e.joueur.x) as i32, plancher64(e.joueur.y - 0.05) as i32, plancher64(e.joueur.z) as i32);
    let sol = e.carte.bloc(pieds.0, pieds.1, pieds.2);
    let position = (e.joueur.x as f32, e.joueur.y as f32, e.joueur.z as f32);
    if e.joueur.au_sol && !e.joueur.vol {
        e.pas += racine64(dx * dx + dz * dz);
        if e.pas > 1.7 {
            e.pas = 0.0;
            if sol != AIR && sol != EAU {
                audio::jouer(Bruit::Pas(sons::matiere(sol)), Some(position), 0.45);
            }
        }
        if !au_sol && e.joueur.chute > 2.0 {
            audio::jouer(Bruit::Chute, Some(position), (e.joueur.chute as f32 / 8.0).clamp(0.3, 1.0));
        }
    }
    let eau = e.carte.bloc(pieds.0, plancher64(e.joueur.y + 0.2) as i32, pieds.2) == EAU;
    if eau && !e.dans_eau {
        audio::jouer(Bruit::Eclabousse, Some(position), 0.8);
    }
    e.dans_eau = eau;
}

/// De temps en temps, une créature proche se fait entendre.
fn bruits_des_creatures(e: &mut Etat, dt: f32) {
    e.cris -= dt;
    if e.cris > 0.0 {
        return;
    }
    e.cris = 2.0 + (e.hasard() % 4000) as f32 / 1000.0;
    let (x, y, z) = e.joueur.yeux();
    let proches: Vec<(Espece, sons::Position)> = e
        .faune
        .liste
        .iter()
        .map(|c| (c.espece, (c.corps.x as f32, c.corps.y as f32 + 0.6, c.corps.z as f32)))
        .filter(|(_, p)| {
            let (dx, dy, dz) = (f64::from(p.0) - x, f64::from(p.1) - y, f64::from(p.2) - z);
            dx * dx + dy * dy + dz * dz < 20.0 * 20.0
        })
        .collect();
    if proches.is_empty() {
        return;
    }
    let (espece, p) = proches[e.hasard() as usize % proches.len()];
    let b = if espece == Espece::Trotteur { Bruit::Trotteur } else { Bruit::Rodeur };
    audio::jouer(b, Some(p), 0.8);
}

/// Frappe la créature `i` avec ce qu'on a en main.
fn frapper(e: &mut Etat, i: usize, regard: (f64, f64, f64)) {
    let main = e.en_main();
    let degats = if e.mode == Mode::Creation { 100.0 } else { objets::degats(main) };
    let n = racine64(regard.0 * regard.0 + regard.2 * regard.2).max(1e-6);
    let hasard = e.hasard();
    let espece = e.faune.liste[i].espece;
    if main.and_then(objets::est_outil).is_some() && e.mode != Mode::Creation && e.sac.user(e.choix) {
        e.dire(String::from("Votre outil s'est brisé"));
    }
    e.vital.effort(0.1, e.mode);
    if let Some(butin) = e.faune.frapper(i, degats, regard.0 / n, regard.2 / n, hasard) {
        journal!("Monde : {} vaincu\n", espece.nom());
        if e.mode != Mode::Creation {
            for (o, k) in butin {
                e.ramasser(o, k);
            }
        }
    }
}

/// Casse le bloc (x, y, z) : ce qu'il donne va dans le sac (survie, paisible).
fn casser(e: &mut Etat, x: i32, y: i32, z: i32) {
    let b = e.carte.bloc(x, y, z);
    if b == AIR || b == EAU {
        return;
    }
    // Un coffre ou une machine d'un autre habitant ne se casse pas.
    if crate::habitants::a_proprietaire(b) && !crate::habitants::peut_casser(e, (x, y, z)) {
        crate::habitants::refuser(e, (x, y, z), "casse");
        return;
    }
    // Les données d'abord : un coffre ne se casse que vide.
    if blocs::contenant(b) && e.coffres.get(&(x, y, z)).is_some_and(|c| !c.vide()) {
        e.dire(String::from("Videz-le d'abord"));
        return;
    }
    let main = e.en_main();
    if blocs::porte(b) {
        let autre = if blocs::porte_haut(b) { y - 1 } else { y + 1 };
        if blocs::porte(e.carte.bloc(x, autre, z)) {
            changer(e, x, autre, z, AIR);
        }
    }
    changer(e, x, y, z, AIR);
    audio::jouer_bloc(Bruit::Casse(sons::matiere(b)), (x, y, z), 1.0);
    if blocs::contenant(b) {
        e.coffres.remove(&(x, y, z));
        e.coffre_change((x, y, z));
        bureau::coffre_casse(e, (x, y, z));
    }
    if blocs::a_ecran(b) {
        bureau::ecran_casse(e, (x, y, z));
    }
    if e.mode == Mode::Creation {
        return;
    }
    e.vital.effort(0.025, e.mode);
    if main.and_then(objets::est_outil).is_some() && e.sac.user(e.choix) {
        e.dire(String::from("Votre outil s'est brisé"));
    }
    if objets::recolte(b, main) {
        let hasard = e.hasard();
        if let Some((o, n)) = objets::butin(b, hasard) {
            e.ramasser(o, n);
        }
    }
}

/// Clic droit : ouvrir, se coucher, basculer une porte, manger (seulement à un nouvel appui, `nouveau`), ou
/// poser ce qu'on a en main (aussi en gardant appuyé).
fn utiliser(e: &mut Etat, visee: Option<monde::joueur::Visee>, nouveau: bool) {
    if let Some(v) = visee {
        let (x, y, z) = v.bloc;
        let b = e.carte.bloc(x, y, z);
        let meuble = blocs::contenant(b) || blocs::porte(b) || blocs::machine(b) || matches!(b, blocs::ETABLI | blocs::FOURNEAU | blocs::COUCHETTE);
        if meuble && !nouveau {
            return;
        }
    }
    if let Some(v) = visee {
        let (x, y, z) = v.bloc;
        let b = e.carte.bloc(x, y, z);
        // Une ficelle relie un coffre à celui qui le contient (dossiers).
        if b == blocs::COFFRE && e.en_main() == Some(objets::FICELLE) {
            bureau::ficelle(e, (x, y, z));
            return;
        }
        if (blocs::machine(b) || blocs::contenant(b)) && !crate::habitants::peut(e, (x, y, z)) {
            crate::habitants::refuser(e, (x, y, z), "ouverture");
            return;
        }
        if blocs::machine(b) {
            let (l, h) = dimensions(e.hauteur);
            e.curseur = (l as f32 / 2.0, h as f32 / 2.0);
            e.defilement = 0;
            match b {
                _ if blocs::a_ecran(b) => bureau::utiliser_ecran(e, (x, y, z), l, h),
                blocs::INDEX => {
                    e.b.saisie.clear();
                    bureau::chercher(e);
                    e.ecran = Ecran::Index;
                    journal!("Monde : index ouvert ({} documents)\n", e.b.docs.len());
                }
                blocs::INCINERATEUR => {
                    bureau::bruler_vieux(e);
                    e.ecran = Ecran::Incinerateur;
                    journal!("Monde : incinerateur ouvert ({} gardes)\n", e.b.corbeille.len());
                }
                _ => bureau::ouvrir_quai(e),
            }
            return;
        }
        if blocs::contenant(b) {
            e.b.edition = false;
            audio::jouer_bloc(Bruit::Coffre, (x, y, z), 0.8);
            e.coffre((x, y, z));
            e.ecran = Ecran::Coffre((x, y, z));
            let (l, h) = dimensions(e.hauteur);
            e.curseur = (l as f32 / 2.0, h as f32 / 2.0);
            journal!("Monde : {} ouvert\n", ascii(blocs::NOMS[b as usize]));
            return;
        }
        if b == blocs::ETABLI || b == blocs::FOURNEAU {
            e.ouvrir_sac();
            let (l, h) = dimensions(e.hauteur);
            e.curseur = (l as f32 / 2.0, h as f32 / 2.0);
            return;
        }
        if b == blocs::COUCHETTE {
            dormir(e, (x, y, z));
            return;
        }
        if blocs::circuit(b) && crate::courant::utiliser(e, (x, y, z), b) {
            return;
        }
        if blocs::porte(b) {
            let autre = if blocs::porte_haut(b) { y - 1 } else { y + 1 };
            changer(e, x, y, z, blocs::basculer_porte(b));
            audio::jouer_bloc(Bruit::Porte, (x, y, z), 0.9);
            let b2 = e.carte.bloc(x, autre, z);
            if blocs::porte(b2) {
                changer(e, x, autre, z, blocs::basculer_porte(b2));
            }
            return;
        }
    }
    let Some(o) = e.en_main() else { return };
    // Un document : un carnet s'ouvre, les autres disent ce qu'ils sont.
    if objets::document(o) {
        if nouveau {
            if o == objets::CARNET {
                bureau::ouvrir_carnet(e, e.choix);
            } else if let Some(p) = e.sac.cases[e.choix].filter(|p| [objets::TOILE, objets::CRISTAL_SONORE, objets::BOBINE].contains(&p.objet)) {
                bureau::ouvrir_media(e, p.doc);
            } else if let Some(p) = e.sac.cases[e.choix] {
                let d = bureau::decrire(e, &p);
                e.dire(if d.is_empty() { String::from(objets::nom(o)) } else { d });
            }
        }
        return;
    }
    // Manger.
    if let Some(valeur) = objets::nourriture(o) {
        if nouveau && e.mode != Mode::Creation && e.vital.manger(valeur) {
            e.sac.prendre_un(e.choix);
            audio::jouer(Bruit::Mange, None, 0.8);
            e.dire(format!("Miam : {}", objets::nom(o)));
            journal!("Monde : mange {}\n", ascii(objets::nom(o)));
        }
        return;
    }
    let Some(v) = visee else { return };
    let (x, y, z) = v.devant;
    let libre = |b: u8| b == AIR || b == EAU;
    if o == objets::PORTE {
        if !libre(e.carte.bloc(x, y, z)) || !libre(e.carte.bloc(x, y + 1, z)) || e.joueur.occupe(x, y, z) || e.joueur.occupe(x, y + 1, z) {
            return;
        }
        let (rx, _, rz) = e.joueur.regard();
        let (bas, haut) = if rz.abs() > rx.abs() { (blocs::PORTE_X, blocs::PORTE_X_HAUT) } else { (blocs::PORTE_Z, blocs::PORTE_Z_HAUT) };
        changer(e, x, y, z, bas);
        changer(e, x, y + 1, z, haut);
        audio::jouer_bloc(Bruit::Pose(sons::Matiere::Bois), (x, y, z), 0.9);
    } else if let Some(b) = objets::bloc_pose(o) {
        if !libre(e.carte.bloc(x, y, z)) || (b != TORCHE && e.joueur.occupe(x, y, z)) {
            return;
        }
        // Une jonction, une bascule, un relais, un vérin : tournés comme le regard.
        let b = if blocs::oriente(b) {
            let (rx, _, rz) = e.joueur.regard();
            blocs::orienter(b, blocs::direction_du_regard(rx, rz))
        } else {
            b
        };
        changer(e, x, y, z, b);
        audio::jouer_bloc(Bruit::Pose(sons::matiere(b)), (x, y, z), 0.9);
        if blocs::a_ecran(b) {
            bureau::ecran_pose(e, (x, y, z));
            let (l, h) = dimensions(e.hauteur);
            e.curseur = (l as f32 / 2.0, h as f32 / 2.0);
        }
    } else {
        return;
    }
    if e.mode != Mode::Creation {
        e.sac.prendre_un(e.choix);
    }
}

/// Se coucher : la couchette devient le point de retour ; la nuit passe.
fn dormir(e: &mut Etat, p: (i32, i32, i32)) {
    e.lit = Some(p);
    if e.nuit() {
        // Prochain matin, 6 h 30 : f = fract(temps / JOUR + 0,08) = 0,02.
        let jour = ciel::JOUR;
        let f = e.temps / jour + 0.08;
        let entier = plancher(f) as f32;
        let lendemain = entier + if f - entier > 0.02 { 1.0 } else { 0.0 };
        e.temps = (lendemain + 0.02 - 0.08) * jour;
        e.dire(String::from("Bonne nuit... Le jour se lève"));
        journal!("Monde : nuit passee dans la couchette\n");
    } else {
        e.dire(String::from("Couchette : vous reviendrez ici"));
        journal!("Monde : point de retour {} {} {}\n", p.0, p.1, p.2);
    }
}

/// À terre : tout ce qu'on porte reste sur place, dans une sacoche.
fn mourir(e: &mut Etat, cause: Cause) {
    journal!("Monde : a terre ({})\n", ascii(cause.texte()));
    e.casse = None;
    // Les données d'abord : les documents restent dans le sac ; le reste va dans la sacoche.
    let mut laisses = bureau::hors_documents(&mut e.sac);
    if let Some(p) = e.main.take() {
        if let Some(r) = if p.doc != 0 { e.sac.ajouter_pile(p) } else { Some(p) } {
            laisses.push(r);
        }
    }
    if !laisses.is_empty() {
        let (x, y, z) = (plancher64(e.joueur.x) as i32, plancher64(e.joueur.y) as i32, plancher64(e.joueur.z) as i32);
        let place = (0..8).map(|k| (x, (y + k).clamp(0, 63), z)).find(|&(x, y, z)| matches!(e.carte.bloc(x, y, z), AIR | EAU));
        if let Some(p) = place {
            let mut sacoche = Inventaire::new(SAC);
            for pile in laisses {
                sacoche.ajouter_pile(pile);
            }
            changer(e, p.0, p.1, p.2, blocs::SACOCHE);
            e.coffres.insert(p, sacoche);
            e.coffre_change(p);
            journal!("Monde : sacoche laissee en {} {} {}\n", p.0, p.1, p.2);
        }
    }
    e.ecran = Ecran::Mort(cause);
}

/// Revenir : à sa couchette si elle est encore là, sinon au point d'apparition du monde.
fn revenir(e: &mut Etat) {
    let lit = e.lit.filter(|&(x, y, z)| e.carte.bloc(x, y, z) == blocs::COUCHETTE);
    let (x, y, z) = match lit {
        Some((x, y, z)) => (f64::from(x) + 0.5, f64::from(y) + 1.0, f64::from(z) + 0.5),
        None => {
            let (x, y, z) = generation::apparition(e.carte.graine);
            (x, y - monde::joueur::YEUX, z)
        }
    };
    e.joueur.teleporter(x, y, z);
    e.vital = Vital::default();
    e.ecran = Ecran::Jeu;
    journal!("Monde : de retour ({})\n", if lit.is_some() { "couchette" } else { "apparition" });
}

pub fn changer(e: &mut Etat, x: i32, y: i32, z: i32, b: u8) {
    let avant = e.carte.bloc(x, y, z);
    if e.carte.poser(x, y, z, b) {
        // À qui est un coffre ou une machine : à qui le pose ; il n'est plus à personne quand il part.
        if crate::habitants::a_proprietaire(avant) && !crate::habitants::a_proprietaire(b) {
            crate::habitants::retire(e, (x, y, z));
        }
        if crate::habitants::a_proprietaire(b) {
            crate::habitants::pose(e, (x, y, z), b);
        }
        e.carte.a_remailler(x >> 4, z >> 4);
        journal!("Monde : bloc {} {} {} : {} -> {}\n", x, y, z, blocs::NOMS[avant as usize], blocs::NOMS[b as usize]);
        crate::courant::noter(e, (x, y, z), avant, b);
        crate::antenne::bloc_change(e, x, y, z, b);
    }
}

/// Change l'état d'un bloc de circuit (câble alimenté, lampe allumée…) : sans bruit dans le journal, et seule
/// sa colonne est remaillée si ni sa lumière ni son opacité ne changent ; seuls les états retenus sont enregistrés.
pub fn changer_etat(e: &mut Etat, x: i32, y: i32, z: i32, b: u8) {
    let avant = e.carte.bloc(x, y, z);
    // Une bascule et un relais retiennent quelque chose : enregistrés ; le reste se recalcule.
    let retenu = matches!(blocs::base(b), blocs::BASCULE | blocs::RELAIS);
    if if retenu { e.carte.poser(x, y, z, b) } else { e.carte.poser_etat(x, y, z, b) } {
        if blocs::lumiere(avant) != blocs::lumiere(b) || blocs::opaque(avant) != blocs::opaque(b) {
            e.carte.a_remailler(x >> 4, z >> 4);
        } else {
            e.carte.a_remailler_seule(x >> 4, z >> 4);
        }
        crate::courant::noter(e, (x, y, z), avant, b);
        crate::antenne::bloc_change(e, x, y, z, b);
    }
}

/// Génère puis maille les colonnes qui manquent autour du joueur (les plus proches d'abord), par lots d'une
/// colonne par cœur, tant que le budget (µs) le permet ; libère les maillages trop loin. Rend le nombre de
/// colonnes générées et maillées.
fn mettre_a_jour(e: &mut Etat, budget: u64) -> (usize, usize) {
    let debut = ns();
    let (px, _, pz) = e.joueur.yeux();
    let (ccx, ccz) = ((px as i32) >> 4, (pz as i32) >> 4);
    let v = e.distance;
    let n = equipe::participants();
    let (mut generees, mut maillees) = (0, 0);
    loop {
        // Colonnes à générer.
        let mut lot: Vec<(i32, i32)> = Vec::new();
        for &(dx, dz) in &e.autour {
            let d2 = dx * dx + dz * dz;
            if d2 > (v + 2) * (v + 2) {
                continue;
            }
            if !e.carte.generee(ccx + dx, ccz + dz) {
                lot.push((ccx + dx, ccz + dz));
                if lot.len() == n {
                    break;
                }
            }
        }
        if !lot.is_empty() {
            let carte = &e.carte;
            equipe::executer(lot.len(), &|i, _| {
                // Chaque colonne du lot a sa propre case (le lot tient dans la fenêtre).
                unsafe { carte.generer(lot[i].0, lot[i].1) };
            });
            generees += lot.len();
        } else {
            // Colonnes à mailler : toutes leurs voisines sont générées.
            for &(dx, dz) in &e.autour {
                let d2 = dx * dx + dz * dz;
                if d2 > v * v + v {
                    continue;
                }
                let (cx, cz) = (ccx + dx, ccz + dz);
                if e.carte.maillee(cx, cz) {
                    continue;
                }
                let pret = (-1..=1).all(|a| (-1..=1).all(|b| e.carte.generee(cx + a, cz + b)));
                if pret {
                    lot.push((cx, cz));
                    if lot.len() == n {
                        break;
                    }
                }
            }
            if lot.is_empty() {
                break;
            }
            let (carte, regions, sorties) = (&e.carte, &e.regions, &e.sorties);
            equipe::executer(lot.len(), &|i, p| {
                // Le participant `p` n'utilise que sa région et sa sortie ; la carte est seulement lue.
                let region = unsafe { regions.case(p) };
                let t = mailler(carte, region, lot[i].0, lot[i].1);
                let sortie = unsafe { sorties.case(i) };
                *sortie = Some(t);
            });
            for (i, &(cx, cz)) in lot.iter().enumerate() {
                let t = unsafe { e.sorties.case(i) }.take();
                let c = unsafe { e.carte.case_mut(cx, cz) };
                if let Some(t) = t {
                    c.troncons = t;
                }
                c.maillee = true;
            }
            maillees += lot.len();
        }
        if ns() - debut >= budget.saturating_mul(1000) {
            break;
        }
    }
    // Maillages trop loin : libérés.
    let loin = (v + 2) * (v + 2) + v + 2;
    for cz in 0..32 {
        for cx in 0..32 {
            let c = unsafe { e.carte.case_mut(cx, cz) };
            let (dx, dz) = (c.cx - ccx, c.cz - ccz);
            if c.generee && c.maillee && dx * dx + dz * dz > loin {
                c.maillee = false;
                c.troncons = Default::default();
            }
        }
    }
    (generees, maillees)
}

/// Dimensions de l'image calculée pour la hauteur choisie.
pub(crate) fn dimensions(choix: usize) -> (usize, usize) {
    let ecran = s().ecran;
    let (le, he) = (ecran.largeur as usize, ecran.hauteur as usize);
    let h = match HAUTEURS[choix] {
        0 => he,
        h => h.min(he),
    };
    ((le * h / he).max(1), h)
}

/// Prépare la trame et la table des colonnes pour la taille voulue.
pub(crate) fn preparer_trame(trame: &mut Trame, colonnes: &mut Vec<u16>, l: usize, h: usize) {
    if trame.l != l || trame.h != h {
        *trame = Trame::new(l, h);
        let le = s().ecran.largeur as usize;
        *colonnes = (0..le).map(|x| (x * l / le) as u16).collect();
    }
}

/// Copie la trame à l'écran (sur tous les cœurs).
pub(crate) fn montrer(trame: &Trame, colonnes: &[u16]) {
    let ecran = s().ecran;
    let he = ecran.hauteur as usize;
    let morceaux = (equipe::participants() * 2).min(he);
    let base = ecran.base as usize;
    equipe::executer(morceaux, &|i, _| unsafe {
        rendu::agrandir(
            &trame.couleur,
            trame.l,
            trame.h,
            base as *mut u32,
            ecran.pas as usize,
            he,
            colonnes,
            ecran.bvr,
            i * he / morceaux,
            (i + 1) * he / morceaux,
        );
    });
}

fn afficher_attente(e: &Etat, trame: &mut Trame, colonnes: &mut Vec<u16>) {
    let (l, h) = dimensions(e.hauteur);
    preparer_trame(trame, colonnes, l, h);
    let (vues, total) = {
        let (px, _, pz) = e.joueur.yeux();
        let (ccx, ccz) = ((px as i32) >> 4, (pz as i32) >> 4);
        let v = e.distance;
        let zone: Vec<_> = e.autour.iter().filter(|&&(dx, dz)| dx * dx + dz * dz <= v * v + v).collect();
        (zone.iter().filter(|&&&(dx, dz)| e.carte.maillee(ccx + dx, ccz + dz)).count(), zone.len())
    };
    let mut im = Image { pixels: &mut trame.couleur, largeur: l, hauteur: h };
    im.rectangle(0, 0, l as i32, h as i32, 0x0B1220);
    let t = (h / 180).max(1) as i32;
    let titre = "VoxelAsm";
    im.texte((l as i32 - Image::largeur_texte(titre, 2 * t)) / 2, h as i32 / 2 - 30 * t, titre, 2 * t, 0xE8EEF5, None);
    let m = "Creation du monde";
    im.texte((l as i32 - Image::largeur_texte(m, t)) / 2, h as i32 / 2 - 4 * t, m, t, 0x9FB3C8, None);
    let (bl, bh) = (120 * t, 6 * t);
    let (bx, by) = ((l as i32 - bl) / 2, h as i32 / 2 + 10 * t);
    im.cadre(bx - t, by - t, bl + 2 * t, bh + 2 * t, t, 0x505A66);
    im.rectangle(bx, by, bl * vues as i32 / total.max(1) as i32, bh, 0x62AB47);
    montrer(trame, colonnes);
}


/// Dessine une image : le monde et les créatures, puis l'interface ; la copie à l'écran. Rend le nombre de faces
/// dessinées.
fn dessiner(e: &mut Etat, trame: &mut Trame, colonnes: &mut Vec<u16>, fps: u32, temps_image: f32) -> usize {
    let (l, h) = dimensions(e.hauteur);
    preparer_trame(trame, colonnes, l, h);
    let (x, y, z) = e.joueur.yeux();
    let cam = Camera { x, y, z, lacet: e.joueur.lacet, tangage: e.joueur.tangage };
    let mut scene = Scene::preparer(&e.carte, &e.textures, &cam, l, h, e.distance, e.temps);
    let mut boites = Vec::new();
    e.faune.boites(&e.carte, (x, y, z), &mut boites);
    crate::antenne::boites(e, (x, y, z), &mut boites);
    for b in boites {
        scene.ajouter(b);
    }
    bureau::panneaux(&e.b, &mut scene, (x, y, z));
    let lignes = Lignes::de(trame);
    let bandes = (equipe::participants() * 2).clamp(1, 32).min(h);
    equipe::executer(bandes, &|i, _| scene.bande(lignes, i * h / bandes, (i + 1) * h / bandes));
    let faces = scene.faces.load(core::sync::atomic::Ordering::Relaxed);
    let visee = if e.ecran == Ecran::Jeu { e.joueur.viser(&e.carte) } else { None };
    let mut im = Image { pixels: &mut trame.couleur, largeur: l, hauteur: h };
    // Contour du bloc visé.
    if let Some(v) = visee {
        let o = v3((v.bloc.0 as f64 - x) as f32, (v.bloc.1 as f64 - y) as f32, (v.bloc.2 as f64 - z) as f32);
        let (a, b) = (-0.002, 1.002);
        let coin = |k: usize| o + v3(if k & 1 != 0 { b } else { a }, if k & 2 != 0 { b } else { a }, if k & 4 != 0 { b } else { a });
        for (p, q) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
            if let Some((p, q)) = scene.segment(coin(p), coin(q)) {
                im.ligne(p.0 as i32, p.1 as i32, q.0 as i32, q.1 as i32, 0x0E1116);
            }
        }
    }
    if e.ecran == Ecran::Jeu {
        bureau::dessiner_guide(e, &scene, &mut im);
    }
    interface::dessiner(e, &mut im, fps, faces, temps_image);
    montrer(trame, colonnes);
    faces
}
