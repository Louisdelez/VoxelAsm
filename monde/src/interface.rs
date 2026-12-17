//! L'interface par-dessus le monde : réticule, barre (les 9 premières cases du sac), jauges (vie, satiété, air),
//! avancement du bloc qu'on casse, messages ; et les écrans : sac et recettes (catalogue en création), coffre,
//! pause, chute. Tout est dessiné dans l'image calculée (le curseur aussi).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use monde::blocs::{self, FACES};
use monde::ciel;
use monde::creatures::Espece;
use monde::dessin::Image;
use monde::inventaire::{self, Pile, Recette};
use monde::objets::{self, Objet};
use monde::rendu::Textures;
use monde::survie::{self, Mode};
use monde::textures::FOND_TORCHE;

use crate::bureau;
use crate::equipe;
use crate::jeu::{Ecran, Etat};
use monde::documents::{self, Genre};
use crate::journal;
use crate::systeme::s;

const FOND: u32 = 0x161C26;
const BORD: u32 = 0x505A66;
const GRIS: u32 = 0x76808C;
const BLANC: u32 = 0xF0F0F0;
const OMBRE: u32 = 0x202020;

/// Une ligne de la liste de droite.
#[derive(Clone, Copy)]
enum Ligne {
    Recette(&'static Recette),
    Objet(Objet),
    /// Index : un document trouvé.
    Trouve(usize),
    /// Incinérateur : y déposer ce qu'on tient ; un document gardé.
    Bruler,
    Jete(usize),
    /// Quai : y déposer un document (copie sur la clé) ; remonter ; un fichier ou un dossier de la clé.
    Deposer,
    Remonter,
    Fichier(usize),
    /// Écran : un programme à lancer ; arrêter celui qui tourne.
    Programme(usize),
    Arreter,
}

/// Ce qu'il y a sous le curseur.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lieu {
    Sac(usize),
    Coffre(usize),
    Ligne(usize),
    /// Le nom du coffre (clic : le changer).
    Titre,
}

/// Place des éléments des écrans de sac et de coffre.
struct Dispo {
    t: i32,
    pas: i32,
    case: i32,
    x0: i32,
    /// Haut des trois rangées du sac (cases 9 à 35), et de la barre (0 à 8).
    sac_y: i32,
    barre_y: i32,
    /// Coffre au-dessus : haut des cases et nombre de cases.
    coffre: Option<(i32, usize)>,
    /// Liste (x, y, largeur, hauteur), hauteur d'une ligne.
    liste: (i32, i32, i32, i32),
    ligne: i32,
}

fn dispo(e: &Etat, l: usize, h: usize) -> Dispo {
    let (l, h) = (l as i32, h as i32);
    let t = (h / 360).max(1);
    let (pas, case) = (20 * t, 18 * t);
    let gauche = 9 * pas;
    let droite = if matches!(e.ecran, Ecran::Coffre(_)) { 0 } else { 200 * t };
    let total = gauche + if droite > 0 { 12 * t + droite } else { 0 };
    let x0 = ((l - total) / 2).max(2 * t);
    let n_coffre = match e.ecran {
        Ecran::Coffre(p) => e.coffres.get(&p).map_or(inventaire::COFFRE_CASES, |c| c.cases.len()),
        _ => 0,
    };
    let rangs_coffre = n_coffre.div_ceil(9) as i32;
    let hauteur = if n_coffre > 0 { 10 * t + rangs_coffre * pas + 6 * t } else { 0 } + 10 * t + 3 * pas + 4 * t + pas;
    // La liste montre au moins 12 lignes : le sac est alors calé en bas de la liste.
    let liste = if droite > 0 { (16 + 12 * 12) * t } else { 0 };
    let y0 = ((h - hauteur.max(liste)) / 2).max(2 * t);
    let y_liste = y0;
    let y0 = y0 + (liste - hauteur).max(0);
    let coffre = (n_coffre > 0).then_some((y0 + 10 * t, n_coffre));
    let sac_titre = if n_coffre > 0 { y0 + 10 * t + rangs_coffre * pas + 6 * t } else { y0 };
    let sac_y = sac_titre + 10 * t;
    let barre_y = sac_y + 3 * pas + 4 * t;
    Dispo {
        t,
        pas,
        case,
        x0,
        sac_y,
        barre_y,
        coffre,
        liste: (x0 + gauche + 12 * t, y_liste, droite, barre_y + pas - y_liste),
        ligne: 12 * t,
    }
}

fn lignes(e: &Etat) -> Vec<Ligne> {
    match e.ecran {
        Ecran::Index => (0..e.b.trouves.len()).map(Ligne::Trouve).collect(),
        Ecran::Incinerateur => {
            core::iter::once(Ligne::Bruler).chain((0..e.b.corbeille.len()).filter(|&k| e.b.corbeille[k].a(&e.h.nom)).map(Ligne::Jete)).collect()
        }
        Ecran::Quai if e.b.quai.volume.is_none() => Vec::new(),
        Ecran::Quai => {
            let haut = (e.b.quai.dossier != "/").then_some(Ligne::Remonter);
            [Ligne::Deposer].into_iter().chain(haut).chain((0..e.b.quai.entrees.len()).map(Ligne::Fichier)).collect()
        }
        Ecran::Programmes(p) => {
            let marche = e.b.machines.get(&p).is_some_and(|m| m.pid.is_some()).then_some(Ligne::Arreter);
            marche.into_iter().chain((0..e.b.programmes.len()).map(Ligne::Programme)).collect()
        }
        _ if e.mode == Mode::Creation => {
            let blocs = (1..blocs::NOMBRE as Objet).filter(|&o| objets::bloc_pose(o).is_some());
            let autres = (objets::BATON..=objets::PORTE).chain([objets::CARNET, objets::FICELLE]).chain(objets::OUTILS..objets::OUTILS + 16);
            blocs.chain(autres).map(Ligne::Objet).collect()
        }
        _ => inventaire::recettes().map(Ligne::Recette).collect(),
    }
}

/// Lignes visibles de la liste.
fn visibles(d: &Dispo) -> usize {
    ((d.liste.3 - 14 * d.t) / d.ligne).max(1) as usize
}

fn lieu(e: &Etat, d: &Dispo, x: i32, y: i32) -> Option<Lieu> {
    let dans = |x0: i32, y0: i32| x >= x0 && x < x0 + d.case && y >= y0 && y < y0 + d.case;
    for i in 0..inventaire::SAC {
        let (cx, cy) = if i < 9 {
            (d.x0 + i as i32 * d.pas, d.barre_y)
        } else {
            (d.x0 + ((i - 9) % 9) as i32 * d.pas, d.sac_y + ((i - 9) / 9) as i32 * d.pas)
        };
        if dans(cx, cy) {
            return Some(Lieu::Sac(i));
        }
    }
    if let Some((cy0, n)) = d.coffre {
        if x >= d.x0 && x < d.x0 + 9 * d.pas && y >= cy0 - 10 * d.t && y < cy0 - d.t {
            return Some(Lieu::Titre);
        }
        for i in 0..n {
            if dans(d.x0 + (i % 9) as i32 * d.pas, cy0 + (i / 9) as i32 * d.pas) {
                return Some(Lieu::Coffre(i));
            }
        }
    }
    let (lx, ly, ll, _) = d.liste;
    if ll > 0 && x >= lx && x < lx + ll && y >= ly + 14 * d.t {
        let k = ((y - ly - 14 * d.t) / d.ligne) as usize;
        if k < visibles(d) {
            return Some(Lieu::Ligne(e.defilement + k));
        }
    }
    None
}

fn sous_curseur(e: &Etat, l: usize, h: usize) -> Option<Lieu> {
    let d = dispo(e, l, h);
    lieu(e, &d, e.curseur.0 as i32, e.curseur.1 as i32)
}

/// La case de l'inventaire touchée (sac ou coffre ouvert).
fn case_de(e: &mut Etat, lieu: Lieu) -> Option<&mut Option<Pile>> {
    match lieu {
        Lieu::Sac(i) => e.sac.cases.get_mut(i),
        Lieu::Coffre(i) => match e.ecran {
            Ecran::Coffre(p) => e.coffres.get_mut(&p)?.cases.get_mut(i),
            _ => None,
        },
        Lieu::Ligne(_) | Lieu::Titre => None,
    }
}

/// Un clic dans un écran de sac ou de coffre (`droit` : clic droit).
pub fn clic(e: &mut Etat, l: usize, h: usize, droit: bool) {
    let Some(lieu) = sous_curseur(e, l, h) else { return };
    if let Ecran::Coffre(p) = e.ecran {
        e.coffre_change(p);
    }
    if lieu == Lieu::Titre {
        if let Ecran::Coffre(p) = e.ecran
            && e.carte.bloc(p.0, p.1, p.2) == blocs::COFFRE
        {
            e.b.saisie = e.b.etiquettes.get(&p).map(|x| x.nom.clone()).unwrap_or_default();
            e.b.edition = true;
        }
        return;
    }
    if let Lieu::Ligne(k) = lieu {
        let Some(ligne) = lignes(e).get(k).copied() else { return };
        match ligne {
            Ligne::Trouve(k) => bureau::montrer_trouve(e, k),
            Ligne::Bruler => match e.main.take() {
                Some(p) => bureau::jeter(e, p),
                None => e.dire(String::from("Prenez d'abord ce que vous voulez y mettre")),
            },
            Ligne::Jete(k) => bureau::reprendre_jete(e, k),
            Ligne::Deposer => match e.main {
                Some(p) if p.doc != 0 => {
                    bureau::deposer_quai(e, p);
                }
                _ => e.dire(String::from("Prenez d'abord un document")),
            },
            Ligne::Remonter => bureau::choisir_quai(e, 0),
            Ligne::Fichier(k) => bureau::choisir_quai(e, k + 1),
            Ligne::Programme(k) => {
                if let (Ecran::Programmes(p), Some(nom)) = (e.ecran, e.b.programmes.get(k).cloned()) {
                    bureau::lancer(e, p, &nom);
                }
            }
            Ligne::Arreter => {
                if let Ecran::Programmes(p) = e.ecran
                    && let Some(pid) = e.b.machines.get(&p).and_then(|m| m.pid)
                {
                    (s().programme_arreter)(pid);
                    journal!("Monde : programme arrete (processus {})\n", pid);
                }
            }
            Ligne::Objet(o) => {
                // Création : une pile entière dans la main (ou une de plus).
                match &mut e.main {
                    Some(m) if m.objet == o && m.doc == 0 => m.nombre = (m.nombre + 1).min(objets::pile_max(o)),
                    _ => e.main = Some(Pile::new(o, if droit { 1 } else { objets::pile_max(o) })),
                }
            }
            Ligne::Recette(r) => {
                let postes = e.postes;
                if r.faire(&mut e.sac, postes) {
                    crate::audio::jouer(monde::sons::Bruit::Fabrique, None, 0.7);
                    e.dire(format!("{} : +{}", objets::nom(r.resultat), r.nombre));
                    journal!("Monde : fabrique {} x{}\n", crate::jeu::ascii(objets::nom(r.resultat)), r.nombre);
                } else if r.possible(&e.sac, postes) {
                    e.dire(String::from("Sac plein"));
                } else if !inventaire::poste_present(r.poste, postes) {
                    e.dire(String::from(match r.poste {
                        inventaire::Poste::Fourneau => "Il faut un fourneau à côté",
                        _ => "Il faut un établi à côté",
                    }));
                } else {
                    e.dire(String::from("Il manque des ingrédients"));
                }
            }
        }
        return;
    }
    crate::audio::jouer(monde::sons::Bruit::Clic, None, 0.3);
    let mut main = e.main.take();
    let Some(case) = case_de(e, lieu) else {
        e.main = main;
        return;
    };
    match (main.as_mut(), case.as_mut()) {
        (None, Some(c)) => {
            if droit && c.nombre > 1 {
                let moitie = c.nombre.div_ceil(2);
                c.nombre -= moitie;
                main = Some(Pile { nombre: moitie, ..*c });
            } else {
                main = case.take();
            }
        }
        (Some(m), None) => {
            if droit && m.nombre > 1 {
                *case = Some(Pile { nombre: 1, ..*m });
                m.nombre -= 1;
            } else {
                *case = main.take();
            }
        }
        (Some(m), Some(c)) if m.objet == c.objet && m.usure == 0 && c.usure == 0 && m.doc == 0 && c.doc == 0 => {
            let max = objets::pile_max(c.objet);
            let k = if droit { 1.min(max - c.nombre) } else { m.nombre.min(max - c.nombre) };
            c.nombre += k;
            m.nombre -= k;
            if m.nombre == 0 {
                main = None;
            }
        }
        (Some(_), Some(_)) => core::mem::swap(&mut main, case),
        (None, None) => {}
    }
    e.main = main;
}

/// Touche 1 à 9 sur une case : elle s'échange avec cette case de la barre.
pub fn vers_barre(e: &mut Etat, l: usize, h: usize, k: usize) {
    let Some(lieu) = sous_curseur(e, l, h) else { return };
    if lieu == Lieu::Sac(k) {
        return;
    }
    let Some(a) = case_de(e, lieu).map(|c| c.take()) else { return };
    let b = e.sac.cases[k].take();
    e.sac.cases[k] = a;
    if let Some(c) = case_de(e, lieu) {
        *c = b;
    }
    if let Ecran::Coffre(p) = e.ecran {
        e.coffre_change(p);
    }
}

pub fn molette(e: &mut Etat, d: i32) {
    let n = lignes(e).len();
    e.defilement = (e.defilement as i32 + 3 * d).clamp(0, n.saturating_sub(1) as i32) as usize;
}

// --- Dessin -------------------------------------------------------------------------------------------------------

/// L'icône d'un objet, `taille` pixels de côté.
fn objet(im: &mut Image, tex: &Textures, x: i32, y: i32, taille: i32, o: Objet) {
    let icone = objets::icone(o);
    let face = if o == Objet::from(blocs::ETABLI) { 0 } else { 1 };
    let texture = (o < blocs::NOMBRE as Objet).then(|| &tex[FACES[o as usize][face] as usize]);
    for ty in 0..taille {
        for tx in 0..taille {
            let k = ((ty * 16 / taille) * 16 + tx * 16 / taille) as usize;
            let c = match (&icone, texture) {
                (Some(i), _) => i[k],
                (None, Some(t)) => t[k],
                _ => 0,
            };
            if c != 0 {
                im.point(x + tx, y + ty, c);
            }
        }
    }
}

/// Une case et sa pile.
fn case(im: &mut Image, tex: &Textures, x: i32, y: i32, c: i32, t: i32, p: Option<Pile>, choisie: bool) {
    im.rectangle(x, y, c, c, FOND_TORCHE);
    if choisie {
        im.cadre(x - t, y - t, c + 2 * t, c + 2 * t, t, 0xFFFFFF);
    } else {
        im.cadre(x, y, c, c, t, BORD);
    }
    if let Some(p) = p {
        pile(im, tex, x + t, y + t, c - 2 * t, t, p);
    }
}

fn pile(im: &mut Image, tex: &Textures, x: i32, y: i32, taille: i32, t: i32, p: Pile) {
    objet(im, tex, x, y, taille, p.objet);
    if p.nombre > 1 {
        let n = format!("{}", p.nombre);
        let lt = Image::largeur_texte(&n, t);
        im.texte(x + taille - lt, y + taille - 7 * t, &n, t, BLANC, Some(OMBRE));
    }
    let max = objets::usure_max(p.objet);
    if max > 0 && p.usure > 0 {
        let reste = (max - p.usure.min(max)) as i32;
        let l = taille * reste / max as i32;
        let c = if reste * 3 > max as i32 { 0x62C850 } else { 0xD84A3A };
        im.rectangle(x, y + taille - 2 * t, taille, 2 * t, 0x101010);
        im.rectangle(x, y + taille - 2 * t, l, 2 * t, c);
    }
}

/// Une jauge en dix segments (`valeur` sur `max`).
fn jauge(im: &mut Image, x: i32, y: i32, l: i32, t: i32, valeur: f32, max: f32, plein: u32, vide: u32) {
    let n = 10;
    let pas = l / n;
    let par = max / n as f32;
    for k in 0..n {
        let rempli = ((valeur - k as f32 * par) / par).clamp(0.0, 1.0);
        let (sx, sl) = (x + k * pas, pas - t);
        im.rectangle(sx, y, sl, 5 * t, OMBRE);
        im.rectangle(sx + t / 2, y + t / 2, sl - t, 4 * t, vide);
        im.rectangle(sx + t / 2, y + t / 2, ((sl - t) as f32 * rempli) as i32, 4 * t, plein);
    }
}

fn centre(im: &mut Image, y: i32, texte: &str, t: i32, c: u32) {
    let x = (im.largeur as i32 - Image::largeur_texte(texte, t)) / 2;
    im.texte(x, y, texte, t, c, Some(OMBRE));
}

pub fn dessiner(e: &Etat, im: &mut Image, fps: u32, faces: usize, temps_image: f32) {
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    let (cx, cy) = (l / 2, h / 2);
    let tex = &*e.textures;
    let jeu = e.ecran == Ecran::Jeu;
    // Réticule, et l'avancement du bloc qu'on casse.
    if jeu {
        im.rectangle(cx - 4 * t, cy - t / 2, 9 * t, t.max(1), 0xF0F0F0);
        im.rectangle(cx - t / 2, cy - 4 * t, t.max(1), 9 * t, 0xF0F0F0);
        if let Some((_, f)) = e.casse {
            im.rectangle(cx - 12 * t, cy + 8 * t, 24 * t, 3 * t, OMBRE);
            im.rectangle(cx - 12 * t, cy + 8 * t, (24.0 * t as f32 * f) as i32, 3 * t, 0xE8E0C0);
        }
    }
    // Barre : les 9 premières cases du sac.
    let (c, pas) = (20 * t, 22 * t);
    let x0 = cx - (9 * pas - 2 * t) / 2;
    let y0 = h - 30 * t;
    for i in 0..9 {
        case(im, tex, x0 + i as i32 * pas, y0, c, t, e.sac.cases[i], i == e.choix);
    }
    if let Some(p) = e.sac.cases[e.choix]
        && jeu
    {
        let nom = if p.doc != 0 { bureau::nom_doc(e, &p) } else { String::from(objets::nom(p.objet)) };
        centre(im, y0 - 10 * t, &nom, t, BLANC);
    }
    // Jauges.
    if e.mode != Mode::Creation {
        let lj = (9 * pas - 2 * t) / 2 - 4 * t;
        let yj = y0 - 22 * t;
        jauge(im, x0, yj, lj, t, e.vital.vie, survie::VIE, 0xD84A4A, 0x4A2626);
        jauge(im, x0 + 9 * pas - 2 * t - lj, yj, lj, t, e.vital.satiete, survie::SATIETE, 0xE0A048, 0x4A3A20);
        if e.vital.air < survie::AIR {
            jauge(im, x0 + 9 * pas - 2 * t - lj, yj - 7 * t, lj, t, e.vital.air, survie::AIR, 0x58A8E8, 0x203448);
        }
    }
    // Un coup reçu : bord rouge.
    if e.vital.coup > 0.0 {
        let k = 4 * t;
        for (x, y, ll, hh) in [(0, 0, l, k), (0, h - k, l, k), (0, 0, k, h), (l - k, 0, k, h)] {
            im.rectangle(x, y, ll, hh, 0xC02020);
        }
    }
    if let Some((m, _)) = &e.message {
        centre(im, y0 - if e.mode != Mode::Creation { 36 * t } else { 22 * t }, m, t, 0xFFF0B0);
    }
    if e.infos {
        infos(e, im, fps, faces, temps_image, t);
    }
    match e.ecran {
        Ecran::Jeu => {}
        Ecran::Pause => pause(e, im, t),
        Ecran::Mort(cause) => {
            im.assombrir();
            im.assombrir();
            centre(im, cy - 40 * t, "À terre", 3 * t, 0xF07070);
            centre(im, cy - 10 * t, cause.texte(), t, BLANC);
            centre(im, cy + 6 * t, "Vos affaires vous attendent dans une sacoche, là où vous êtes tombé", t, GRIS);
            centre(im, cy + 16 * t, "Vos documents, eux, sont restés dans votre sac", t, GRIS);
            centre(im, cy + 30 * t, "Espace : revenir", t, BLANC);
        }
        Ecran::Carnet(i) => bureau::dessiner_carnet(e, i, im),
        Ecran::Machine(p) => bureau::dessiner_machine(e, p, im),
        Ecran::Media => crate::lecture::dessiner(im),
        Ecran::Habitants => crate::habitants::dessiner_habitants(e, im),
        Ecran::Formulaire => crate::habitants::dessiner_formulaire_monde(e, im),
        Ecran::Journal => crate::habitants::dessiner_journal(e, im),
        Ecran::Reglages(p) => crate::habitants::dessiner_reglages(e, p, im),
        Ecran::Installation => crate::installer::dessiner(e, im),
        Ecran::Sac | Ecran::Coffre(_) | Ecran::Index | Ecran::Incinerateur | Ecran::Quai | Ecran::Programmes(_) => sac(e, im),
    }
}

fn infos(e: &Etat, im: &mut Image, fps: u32, faces: usize, temps_image: f32, t: i32) {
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
        format!(
            "Mode {}, vie {:.0}, satiete {:.0}, {} trotteurs, {} rodeurs",
            e.mode.nom(),
            e.vital.vie,
            e.vital.satiete,
            e.faune.compter(Espece::Trotteur),
            e.faune.compter(Espece::Rodeur)
        ),
        if crate::enregistreur::present() {
            let (u, tt, n, i, us) = crate::enregistreur::etat();
            let taille = |o: u64| if o < 1 << 20 { format!("{} Kio", o >> 10) } else { format!("{} Mio", o >> 20) };
            let duree = if us > 0 { format!(", ecrit en {:.1} ms", us as f32 / 1000.0) } else { String::new() };
            format!("Magasin {} sur {}, transaction {n}, {i} instantanes{duree}", taille(u), taille(tt))
        } else {
            String::from("Pas de magasin : rien n'est enregistre")
        },
    ];
    for (i, ligne) in lignes.iter().enumerate() {
        im.texte(4 * t, (4 + i as i32 * 10) * t, ligne, t, 0xFFFFFF, Some(OMBRE));
    }
}

fn pause(e: &Etat, im: &mut Image, t: i32) {
    im.assombrir();
    let mode = format!("F4 : mode (maintenant : {})", e.mode.nom());
    let aide = [
        "Pause",
        "",
        "ZQSD ou flèches : marcher, tourner   Espace : sauter, nager",
        "Souris : regarder   1 à 9, molette : case de la barre",
        "Clic gauche ou X : casser (garder appuyé), frapper",
        "Clic droit ou E : poser, manger, ouvrir, se coucher",
        "Tab : sac et recettes (établi et fourneau à côté)",
        "Clic droit sur un carnet en main : l'écrire ; ficelle sur un coffre : le ranger",
        &mode,
        "V : voler (création)   T : une heure de plus",
        "G : à qui est ce coffre, cette machine   H : habitants et sécurité",
        "I : installer VoxelAsm sur un disque de la machine",
        "+ et - : distance   F5 F6 : résolution   F3 : infos",
        "",
        if crate::antenne::en_visite(e) { "R : rentrer chez soi   Échap : reprendre" } else { "Échap : reprendre" },
    ];
    let (cx, h) = (im.largeur as i32 / 2, im.hauteur as i32);
    for (i, ligne) in aide.iter().enumerate() {
        let tt = if i == 0 { 2 * t } else { t };
        let y = h / 2 - 70 * t + i as i32 * 12 * t;
        im.texte(cx - Image::largeur_texte(ligne, tt) / 2, y, ligne, tt, 0xFFFFFF, Some(OMBRE));
    }
}

/// Les écrans du sac et du coffre.
fn sac(e: &Etat, im: &mut Image) {
    let d = dispo(e, im.largeur, im.hauteur);
    let (t, pas, c) = (d.t, d.pas, d.case);
    let tex = &*e.textures;
    im.assombrir();
    let sous = lieu(e, &d, e.curseur.0 as i32, e.curseur.1 as i32);
    // Coffre.
    if let (Some((y0, n)), Ecran::Coffre(p)) = (d.coffre, e.ecran) {
        let b = e.carte.bloc(p.0, p.1, p.2);
        let titre = if e.b.edition {
            format!("Nom : {}_", e.b.saisie)
        } else if b == blocs::COFFRE {
            format!("{}   (clic : le nommer)", bureau::chemin(e, p))
        } else {
            String::from(blocs::NOMS[b as usize])
        };
        im.texte(d.x0, y0 - 9 * t, &titre, t, if e.b.edition { 0xFFF0B0 } else { BLANC }, Some(OMBRE));
        let inv = e.coffres.get(&p);
        for i in 0..n {
            let pile = inv.and_then(|c| c.cases.get(i).copied().flatten());
            case(im, tex, d.x0 + (i % 9) as i32 * pas, y0 + (i / 9) as i32 * pas, c, t, pile, sous == Some(Lieu::Coffre(i)));
        }
    }
    // Sac.
    im.texte(d.x0, d.sac_y - 9 * t, "Sac", t, BLANC, Some(OMBRE));
    for i in 0..inventaire::SAC {
        let (x, y) = if i < 9 {
            (d.x0 + i as i32 * pas, d.barre_y)
        } else {
            (d.x0 + ((i - 9) % 9) as i32 * pas, d.sac_y + ((i - 9) / 9) as i32 * pas)
        };
        case(im, tex, x, y, c, t, e.sac.cases[i], sous == Some(Lieu::Sac(i)));
    }
    // Recettes ou catalogue.
    let mut bulle = String::new();
    let (lx, ly, ll, lh) = d.liste;
    if ll > 0 {
        im.rectangle(lx, ly, ll, lh, FOND);
        im.cadre(lx, ly, ll, lh, t, BORD);
        let titre = match e.ecran {
            Ecran::Index => format!("Index : {}_", e.b.saisie),
            Ecran::Incinerateur => String::from("Incinérateur (documents gardés 30 jours)"),
            Ecran::Quai => match &e.b.quai.volume {
                Some(v) => format!("Quai : {}{}{}", v, e.b.quai.dossier, if e.b.quai.attente { "  ..." } else { "" }),
                None => String::from("Quai : branchez une clé"),
            },
            Ecran::Programmes(_) => String::from("Écran : programmes"),
            _ => String::new(),
        };
        let titre = if !titre.is_empty() {
            titre
        } else if e.mode == Mode::Creation {
            String::from("Catalogue (création)")
        } else {
            let mut t = String::from("Recettes");
            if e.postes.0 {
                t.push_str(" - établi");
            }
            if e.postes.1 {
                t.push_str(" - fourneau");
            }
            t
        };
        im.texte(lx + 4 * t, ly + 4 * t, &titre, t, BLANC, None);
        let toutes = lignes(e);
        for (k, ligne) in toutes.iter().skip(e.defilement).take(visibles(&d)).enumerate() {
            let y = ly + 14 * t + k as i32 * d.ligne;
            let survol = sous == Some(Lieu::Ligne(e.defilement + k));
            if survol {
                im.rectangle(lx + t, y - t, ll - 2 * t, d.ligne, 0x2A3648);
            }
            let (o, nom, couleur) = ligne_texte(e, *ligne);
            objet(im, tex, lx + 4 * t, y, 10 * t, o);
            // Coupé à la largeur de la liste.
            let place = ((ll - 21 * t) / (6 * t)).max(1) as usize;
            let nom: String = if nom.chars().count() > place { nom.chars().take(place - 1).chain(['.']).collect() } else { nom };
            im.texte(lx + 17 * t, y + 2 * t, &nom, t, couleur, None);
            if survol {
                bulle = match *ligne {
                    Ligne::Trouve(k) => {
                        let tr = &e.b.trouves[k];
                        format!("{} : {} - clic : le montrer", bureau::nom_doc(e, &Pile::document(0, tr.doc)), tr.lieu)
                    }
                    Ligne::Bruler => String::from("Clic : y mettre ce que vous tenez (un document est gardé 30 jours)"),
                    Ligne::Jete(k) => {
                        let j = e.b.corbeille[k];
                        format!("{} : brûlé dans {} jours - clic : le reprendre", bureau::nom_doc(e, &j.pile), documents::jours_restants(&j, bureau::date()))
                    }
                    Ligne::Deposer => String::from("Clic avec un document en main : une copie part sur la clé"),
                    Ligne::Remonter => String::from("Clic : dossier parent"),
                    Ligne::Fichier(k) => {
                        let (n, dossier, taille) = &e.b.quai.entrees[k];
                        if *dossier { format!("{n} : clic pour l'ouvrir") } else { format!("{n} ({}) : clic, une copie entre dans le monde", bureau::taille(*taille)) }
                    }
                    Ligne::Programme(k) => format!("{} : clic pour le lancer sur cet écran", e.b.programmes[k]),
                    Ligne::Arreter => String::from("Clic : arrêter le programme de cet écran"),
                    Ligne::Objet(o) => format!("{} : clic gauche, une pile ; clic droit, un seul", objets::nom(o)),
                    Ligne::Recette(r) => {
                        let mut b = String::new();
                        for (i, &(io, n)) in r.ingredients.iter().enumerate() {
                            if i > 0 {
                                b.push_str(", ");
                            }
                            b.push_str(&format!("{} {} ({})", n, objets::nom(io), e.sac.compter(io)));
                        }
                        match r.poste {
                            inventaire::Poste::Etabli => b.push_str(" - à l'établi"),
                            inventaire::Poste::Fourneau => b.push_str(" - au fourneau"),
                            inventaire::Poste::Aucun => {}
                        }
                        b
                    }
                };
            }
        }
        if toutes.len() > visibles(&d) {
            let n = toutes.len() as i32;
            let hb = (lh - 16 * t) * visibles(&d) as i32 / n;
            let yb = ly + 14 * t + (lh - 16 * t - hb) * e.defilement as i32 / (n - visibles(&d) as i32).max(1);
            im.rectangle(lx + ll - 4 * t, yb, 2 * t, hb.max(2 * t), BORD);
        }
    }
    // Ce que montre la case survolée.
    if let Some(Lieu::Sac(_) | Lieu::Coffre(_)) = sous {
        let p = match sous {
            Some(Lieu::Sac(i)) => e.sac.cases[i],
            Some(Lieu::Coffre(i)) => match e.ecran {
                Ecran::Coffre(p) => e.coffres.get(&p).and_then(|c| c.cases.get(i).copied().flatten()),
                _ => None,
            },
            _ => None,
        };
        if let Some(p) = p {
            let max = objets::usure_max(p.objet);
            bulle = if p.doc != 0 {
                let d = bureau::decrire(e, &p);
                if p.objet == objets::CARNET { format!("{d} - clic droit en main : l'ouvrir") } else { d }
            } else if p.objet == objets::CARNET {
                String::from("Carnet vierge : clic droit en main pour écrire")
            } else if max > 0 {
                format!("{} - usure {} sur {}", objets::nom(p.objet), p.usure, max)
            } else {
                format!("{} x{}", objets::nom(p.objet), p.nombre)
            };
        }
    }
    let h = im.hauteur as i32;
    if !bulle.is_empty() {
        centre(im, h - 10 * t, &bulle, t, 0xFFF0B0);
    } else {
        centre(im, h - 10 * t, "Clic : prendre, poser   Clic droit : moitié, un seul   1 à 9 : vers la barre   Tab : fermer", t, GRIS);
    }
    // La pile tenue, et le curseur.
    let (mx, my) = (e.curseur.0 as i32, e.curseur.1 as i32);
    if let Some(p) = e.main {
        pile(im, tex, mx - 6 * t, my - 6 * t, 16 * t, t, p);
    }
    for k in 0..6 * t {
        im.rectangle(mx, my + k, (6 * t - k).max(1), 1, OMBRE);
        im.rectangle(mx, my + k, ((6 * t - k) / 2).max(1), 1, BLANC);
    }
}

/// Icône, texte et couleur d'une ligne de la liste.
fn ligne_texte(e: &Etat, ligne: Ligne) -> (Objet, String, u32) {
    let nom_x = |o: Objet, n: u8| if n > 1 { format!("{} x{}", objets::nom(o), n) } else { String::from(objets::nom(o)) };
    match ligne {
        Ligne::Objet(o) => (o, nom_x(o, 1), BLANC),
        Ligne::Recette(r) => (r.resultat, nom_x(r.resultat, r.nombre), if r.possible(&e.sac, e.postes) { BLANC } else { GRIS }),
        Ligne::Trouve(k) => {
            let id = e.b.trouves[k].doc;
            let o = e.b.docs.get(&id).map_or(objets::BOITE, |d| d.genre.objet());
            (o, format!("{} - {}", bureau::nom_doc(e, &Pile::document(o, id)), e.b.trouves[k].lieu), BLANC)
        }
        Ligne::Bruler => (Objet::from(blocs::INCINERATEUR), String::from("Y mettre ce que vous tenez"), 0xF0B070),
        Ligne::Jete(k) => {
            let j = e.b.corbeille[k];
            (j.pile.objet, format!("{} ({} j)", bureau::nom_doc(e, &j.pile), documents::jours_restants(&j, bureau::date())), BLANC)
        }
        Ligne::Deposer => (Objet::from(blocs::QUAI), String::from("Copier un document sur la clé"), 0x9AD0F0),
        Ligne::Remonter => (Objet::from(blocs::COFFRE), String::from(".. (dossier parent)"), GRIS),
        Ligne::Fichier(k) => {
            let (n, dossier, taille) = &e.b.quai.entrees[k];
            if *dossier {
                (Objet::from(blocs::COFFRE), format!("{n}/"), BLANC)
            } else {
                (Genre::de_nom(n).objet(), format!("{n}  {}", bureau::taille(*taille)), BLANC)
            }
        }
        Ligne::Programme(k) => (Objet::from(blocs::ECRAN), String::from(e.b.programmes[k].split('.').next().unwrap_or("")), BLANC),
        Ligne::Arreter => (Objet::from(blocs::INCINERATEUR), String::from("Arrêter le programme"), 0xF0B070),
    }
}
