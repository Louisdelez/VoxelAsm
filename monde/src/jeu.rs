//! La boucle du jeu : commandes, joueur, mise à jour du monde autour de lui (génération et maillage sur tous
//! les cœurs), image (tramage sur tous les cœurs), interface, copie à l'écran.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

use monde::blocs::{self, AIR, EAU, TORCHE};
use monde::carte::Carte;
use monde::dessin::Image;
use monde::joueur::{Commandes, Joueur};
use monde::lumiere::Region;
use monde::maillage::{Troncon, mailler};
use monde::math::v3;
use monde::rendu::{self, Camera, Lignes, Scene, Textures, Trame};
use monde::sauvegarde::{self, Partie, Transaction};
use monde::{ciel, generation, textures};
use services::{Evenement, SOURIS, TOUCHE};

use crate::{enregistreur, equipe};
use crate::journal;
use crate::systeme::{ns, s};

/// Hauteurs possibles de l'image calculée (sa largeur suit la forme de l'écran) ; 0 = celle de l'écran.
const HAUTEURS: [usize; 7] = [240, 300, 360, 450, 540, 720, 0];
const HAUTEUR_DEPART: usize = 2;
const DISTANCE_DEPART: i32 = 6;
const BARRE: [u8; 9] = [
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
const T_ESPACE: u32 = 0x2C;
const T_ECHAP: u32 = 0x29;
const T_F3: u32 = 0x3C;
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

/// Cases de travail partagées par l'équipe : chaque participant n'écrit que la sienne.
struct Cases<T>(Vec<UnsafeCell<T>>);

unsafe impl<T: Send> Sync for Cases<T> {}

impl<T> Cases<T> {
    #[allow(clippy::mut_from_ref)]
    unsafe fn case(&self, i: usize) -> &mut T {
        unsafe { &mut *self.0[i].get() }
    }
}

struct Etat {
    carte: Carte,
    textures: Box<Textures>,
    joueur: Joueur,
    temps: f32,
    distance: i32,
    hauteur: usize,
    infos: bool,
    pause: bool,
    choix: usize,
    touches: [bool; 256],
    boutons: u32,
    repetition: f32,
    /// Décalages des colonnes autour du joueur, des plus proches aux plus lointaines (rayon 14).
    autour: Vec<(i32, i32)>,
    regions: Cases<Region>,
    sorties: Cases<Option<[Troncon; 4]>>,
    /// La partie telle qu'elle est enregistrée (pour n'écrire le joueur que s'il a changé).
    partie_ecrite: Vec<u8>,
    enregistre: u64,
}

/// Enregistrement continu : au plus une transaction par seconde.
const ENREGISTREMENT: u64 = 1_000_000_000;

pub fn jouer() -> ! {
    let reprise = enregistreur::reprendre(|| {
        let graine = (s().aleatoire)() as u32;
        let j = Joueur::new(generation::apparition(graine));
        (graine, Partie::de(&j, 0.0, 0, DISTANCE_DEPART, HAUTEUR_DEPART))
    });
    let graine = reprise.as_ref().map_or_else(|| (s().aleatoire)() as u32, |r| r.graine);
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
        pause: false,
        choix: 0,
        touches: [false; 256],
        boutons: 0,
        repetition: 0.0,
        autour: rendu::anneau(14),
        regions: Cases((0..participants).map(|_| UnsafeCell::new(Region::new())).collect()),
        sorties: Cases((0..participants).map(|_| UnsafeCell::new(None)).collect()),
        partie_ecrite: Vec::new(),
        enregistre: 0,
    };
    if let Some(r) = reprise {
        for (c, m) in r.colonnes {
            e.carte.reprendre(c.0, c.1, m);
        }
        if let Some(p) = r.partie {
            p.appliquer(&mut e.joueur);
            e.temps = p.temps;
            e.choix = usize::from(p.choix).min(BARRE.len() - 1);
            e.distance = i32::from(p.distance).clamp(2, 12);
            e.hauteur = usize::from(p.hauteur).min(HAUTEURS.len() - 1);
            e.partie_ecrite = p.coder();
        }
        enregistreur::lancer();
    }
    // Le monde autour du point d'apparition, avant la première image.
    let debut = ns();
    let mut trame = Trame::new(1, 1);
    let mut colonnes: Vec<u16> = Vec::new();
    loop {
        let (generees, maillees) = mettre_a_jour(&mut e, 50_000);
        if generees == 0 && maillees == 0 {
            break;
        }
        afficher_attente(&e, &mut trame, &mut colonnes);
    }
    journal!("Monde : pret en {} ms\n", (ns() - debut) / 1_000_000);

    let mut avant = ns();
    let mut bilan = (avant, 0u32, 0u64, 0u64);
    let mut secondes = 0u32;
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
            commande(&mut e, &ev, &mut actions);
        }
        if actions.quitter_pause {
            e.pause = !e.pause;
        }
        if !e.pause {
            jouer_image(&mut e, &actions, dt);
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

/// Confie à l'enregistreur ce qui a changé (colonnes, joueur), au plus une fois par seconde.
fn enregistrer(e: &mut Etat, maintenant: u64) {
    if !enregistreur::present() || maintenant - e.enregistre < ENREGISTREMENT || !enregistreur::libre() {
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
    let p = Partie::de(&e.joueur, e.temps, e.choix, e.distance, e.hauteur).coder();
    // Le joueur et l'heure : seulement s'il a bougé (l'heure seule ne compte pas, elle avance toujours).
    let bouge = e.partie_ecrite.len() != p.len() || e.partie_ecrite[1..33] != p[1..33] || e.partie_ecrite[37..] != p[37..];
    if bouge || !t.vide() {
        t.poser(sauvegarde::CLE_PARTIE, &p);
        e.partie_ecrite = p;
    }
    if !t.vide() {
        enregistreur::confier(t);
    }
}

#[derive(Default)]
struct Actions {
    casser: bool,
    poser: bool,
    quitter_pause: bool,
}

fn commande(e: &mut Etat, ev: &Evenement, a: &mut Actions) {
    if ev.genre == SOURIS {
        if !e.pause {
            e.joueur.tourner(-(ev.dx as f32) * 0.0024, -(ev.dy as f32) * 0.0024);
            if ev.molette != 0 {
                e.choix = (e.choix as i32 + ev.molette.signum()).rem_euclid(9) as usize;
            }
        }
        let nouveaux = ev.boutons & !e.boutons;
        a.casser |= nouveaux & 1 != 0;
        a.poser |= nouveaux & 2 != 0;
        if nouveaux != 0 {
            e.repetition = 0.25;
        }
        e.boutons = ev.boutons;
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
    match u {
        T_ECHAP => a.quitter_pause = true,
        _ if e.pause => {}
        T_CASSER => {
            a.casser = true;
            e.repetition = 0.25;
        }
        T_POSER => {
            a.poser = true;
            e.repetition = 0.25;
        }
        T_VOL => {
            e.joueur.vol = !e.joueur.vol;
            e.joueur.vy = 0.0;
        }
        T_HEURE => e.temps += ciel::JOUR / 24.0,
        T_F3 => e.infos = !e.infos,
        T_F5 => e.hauteur = e.hauteur.saturating_sub(1),
        T_F6 => e.hauteur = (e.hauteur + 1).min(HAUTEURS.len() - 1),
        T_MOINS | T_MOINS_PAVE => e.distance = (e.distance - 1).max(2),
        T_PLUS | T_PLUS_PAVE => e.distance = (e.distance + 1).min(12),
        _ if (T_UN..T_UN + 9).contains(&u) => e.choix = (u - T_UN) as usize,
        _ => {}
    }
}

fn jouer_image(e: &mut Etat, a: &Actions, dt: f64) {
    let t = &e.touches;
    let tourner = 1.8 * dt as f32;
    let (mut dl, mut dt_) = (0.0, 0.0);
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
    e.joueur.tourner(dl, dt_);
    let c = Commandes {
        avant: t[T_AVANT as usize],
        arriere: t[T_ARRIERE as usize],
        gauche: t[T_GAUCHE as usize],
        droite: t[T_DROITE as usize],
        saut: t[T_ESPACE as usize],
        descendre: t[T_DESCENDRE as usize] || t[T_MAJ as usize],
    };
    e.joueur.avancer(&e.carte, &c, dt);
    e.temps += dt as f32;
    // Casser et poser (en gardant le bouton ou la touche : toutes les 0,25 s).
    let (mut casser, mut poser) = (a.casser, a.poser);
    let garde_casser = e.boutons & 1 != 0 || t[T_CASSER as usize];
    let garde_poser = e.boutons & 2 != 0 || t[T_POSER as usize];
    if garde_casser || garde_poser {
        e.repetition -= dt as f32;
        if e.repetition <= 0.0 {
            e.repetition = 0.25;
            casser |= garde_casser;
            poser |= garde_poser;
        }
    }
    if !(casser || poser) {
        return;
    }
    let Some(v) = e.joueur.viser(&e.carte) else {
        journal!("Monde : rien a portee ({:.2} {:.2})\n", e.joueur.lacet, e.joueur.tangage);
        return;
    };
    if casser {
        let (x, y, z) = v.bloc;
        changer(e, x, y, z, AIR);
    } else if poser {
        let b = BARRE[e.choix];
        let (x, y, z) = v.devant;
        let place = e.carte.bloc(x, y, z);
        if (place == AIR || place == EAU) && (b == TORCHE || !e.joueur.occupe(x, y, z)) {
            changer(e, x, y, z, b);
        }
    }
}

fn changer(e: &mut Etat, x: i32, y: i32, z: i32, b: u8) {
    let avant = e.carte.bloc(x, y, z);
    if e.carte.poser(x, y, z, b) {
        e.carte.a_remailler(x >> 4, z >> 4);
        journal!("Monde : bloc {} {} {} : {} -> {}\n", x, y, z, blocs::NOMS[avant as usize], blocs::NOMS[b as usize]);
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
fn dimensions(choix: usize) -> (usize, usize) {
    let ecran = s().ecran;
    let (le, he) = (ecran.largeur as usize, ecran.hauteur as usize);
    let h = match HAUTEURS[choix] {
        0 => he,
        h => h.min(he),
    };
    ((le * h / he).max(1), h)
}

/// Prépare la trame et la table des colonnes pour la taille voulue.
fn preparer_trame(trame: &mut Trame, colonnes: &mut Vec<u16>, l: usize, h: usize) {
    if trame.l != l || trame.h != h {
        *trame = Trame::new(l, h);
        let le = s().ecran.largeur as usize;
        *colonnes = (0..le).map(|x| (x * l / le) as u16).collect();
    }
}

/// Copie la trame à l'écran (sur tous les cœurs).
fn montrer(trame: &Trame, colonnes: &[u16]) {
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

/// Dessine une image : le monde, puis l'interface ; la copie à l'écran. Rend le nombre de faces dessinées.
fn dessiner(e: &mut Etat, trame: &mut Trame, colonnes: &mut Vec<u16>, fps: u32, temps_image: f32) -> usize {
    let (l, h) = dimensions(e.hauteur);
    preparer_trame(trame, colonnes, l, h);
    let (x, y, z) = e.joueur.yeux();
    let cam = Camera { x, y, z, lacet: e.joueur.lacet, tangage: e.joueur.tangage };
    let scene = Scene::preparer(&e.carte, &e.textures, &cam, l, h, e.distance, e.temps);
    let lignes = Lignes::de(trame);
    let bandes = (equipe::participants() * 2).clamp(1, 32).min(h);
    equipe::executer(bandes, &|i, _| scene.bande(lignes, i * h / bandes, (i + 1) * h / bandes));
    let faces = scene.faces.load(core::sync::atomic::Ordering::Relaxed);
    let visee = e.joueur.viser(&e.carte);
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
    interface(e, &mut im, fps, faces, temps_image);
    montrer(trame, colonnes);
    faces
}

fn interface(e: &Etat, im: &mut Image, fps: u32, faces: usize, temps_image: f32) {
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    let (cx, cy) = (l / 2, h / 2);
    // Réticule.
    im.rectangle(cx - 4 * t, cy - t / 2, 9 * t, t.max(1), 0xF0F0F0);
    im.rectangle(cx - t / 2, cy - 4 * t, t.max(1), 9 * t, 0xF0F0F0);
    // Barre des blocs.
    let (case, pas) = (20 * t, 22 * t);
    let x0 = cx - (9 * pas - 2 * t) / 2;
    let y0 = h - 46 * t;
    for (i, &b) in BARRE.iter().enumerate() {
        let x = x0 + i as i32 * pas;
        im.rectangle(x, y0, case, case, textures::FOND_TORCHE);
        let tex = &e.textures[blocs::texture(b, 0) as usize];
        for ty in 0..16 * t {
            for tx in 0..16 * t {
                let c = tex[(ty / t * 16 + tx / t) as usize];
                im.point(x + 2 * t + tx, y0 + 2 * t + ty, c);
            }
        }
        if i == e.choix {
            im.cadre(x - t, y0 - t, case + 2 * t, case + 2 * t, t, 0xFFFFFF);
        } else {
            im.cadre(x, y0, case, case, t, 0x505A66);
        }
    }
    let nom = blocs::NOMS[BARRE[e.choix] as usize];
    im.texte(cx - Image::largeur_texte(nom, t) / 2, y0 - 12 * t, nom, t, 0xFFFFFF, Some(0x202020));
    if e.infos {
        let (x, y, z) = e.joueur.yeux();
        let a = ciel::ambiance(e.temps);
        let lignes = [
            format!("VoxelAsm - {fps} images/s, image {temps_image:.1} ms"),
            format!("Position {x:.1} {y:.1} {z:.1}"),
            format!("Heure {:02}:{:02}  Distance {}", a.heure.0, a.heure.1, e.distance),
            format!(
                "Rendu {}x{} sur {}x{}, {} coeurs",
                im.largeur,
                im.hauteur,
                s().ecran.largeur,
                s().ecran.hauteur,
                equipe::participants()
            ),
            format!("{faces} faces, {} blocs changes", e.carte.nombre_modifications()),
            format!("Graine {:08x}{}", e.carte.graine, if e.joueur.vol { "  Vol" } else { "" }),
            if enregistreur::present() {
                let (u, t, n, i, us) = enregistreur::etat();
                let taille = |o: u64| if o < 1 << 20 { format!("{} Kio", o >> 10) } else { format!("{} Mio", o >> 20) };
                let duree = if us > 0 { format!(", ecrit en {:.1} ms", us as f32 / 1000.0) } else { String::new() };
                format!("Magasin {} sur {}, transaction {n}, {i} instantanes{duree}", taille(u), taille(t))
            } else {
                String::from("Pas de magasin : rien n'est enregistre")
            },
        ];
        for (i, ligne) in lignes.iter().enumerate() {
            im.texte(4 * t, (4 + i as i32 * 10) * t, ligne, t, 0xFFFFFF, Some(0x202020));
        }
    }
    if e.pause {
        im.assombrir();
        let aide = [
            "Pause",
            "",
            "ZQSD ou fleches : marcher, tourner",
            "Souris : regarder",
            "Espace : sauter, nager   V : voler",
            "Clic gauche ou X : casser",
            "Clic droit ou E : poser",
            "1 a 9, molette : bloc",
            "+ et - : distance   F5 F6 : resolution",
            "T : une heure de plus   F3 : infos",
            "",
            "Echap : reprendre",
        ];
        for (i, ligne) in aide.iter().enumerate() {
            let tt = if i == 0 { 2 * t } else { t };
            let y = h / 2 - 70 * t + i as i32 * 12 * t;
            im.texte(cx - Image::largeur_texte(ligne, tt) / 2, y, ligne, tt, 0xFFFFFF, Some(0x202020));
        }
    }
}
