//! Les médias du monde : une toile (image) montrée en grand, un cristal sonore qui joue, une bobine (vidéo) avec
//! son son. Un seul à la fois ; une tâche à part lit le document dans le magasin, le décode (bibliothèque
//! `medias`) et le fait avancer à l'heure, la boucle du jeu montre ce qu'elle trouve.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use medias::{Image as Toile, Lecteur, Reechantillonneur};
use monde::dessin::Image;
use monde::documents::{Doc, Genre};

use crate::jeu::ascii;
use crate::journal;
use crate::systeme::s;
use crate::travaux::{self, Verrou};

/// Ce que la boucle du jeu montre.
pub struct Vue {
    pub doc: u32,
    pub nom: String,
    pub genre: Genre,
    pub image: Option<Arc<Toile>>,
    /// Temps écoulé et durée, en millisecondes (0 : inconnue).
    pub temps: u64,
    pub duree: u64,
    pub erreur: Option<String>,
    pub fini: bool,
}

static VUE: Verrou<Option<Vue>> = Verrou::new(None);
/// Change à chaque nouveau média ou arrêt : la tâche d'un média remplacé s'arrête.
static GENERATION: AtomicU32 = AtomicU32::new(0);
/// Messages pour le joueur (erreurs d'un cristal qui ne joue pas…).
static MESSAGES: Verrou<Vec<String>> = Verrou::new(Vec::new());

/// Au plus 256 Mio lus en mémoire.
const TAILLE_MAX: u64 = 256 << 20;
/// Le son est donné au mélangeur avec cette avance.
const AVANCE_NS: u64 = 150_000_000;

/// Ouvre un document : toile, cristal sonore ou bobine.
pub fn ouvrir(doc: Doc) {
    let g = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    audio_fin(g - 1);
    VUE.avec(|v| *v = Some(Vue { doc: doc.id, nom: doc.nom.clone(), genre: doc.genre, image: None, temps: 0, duree: 0, erreur: None, fini: false }));
    let depart = Box::into_raw(Box::new((g, doc)));
    (s().lancer)(tache, depart as usize);
}

/// Arrête le média en cours.
pub fn arreter() {
    let g = GENERATION.fetch_add(1, Ordering::AcqRel);
    audio_fin(g);
    VUE.avec(|v| *v = None);
}

/// Le document en cours (lu ou montré), s'il y en a un qui n'est pas fini.
pub fn en_cours() -> Option<u32> {
    VUE.avec(|v| v.as_ref().filter(|v| !v.fini).map(|v| v.doc))
}

/// Le média montre déjà quelque chose (ou a fini).
pub fn pret() -> bool {
    VUE.avec(|v| v.as_ref().is_some_and(|v| v.image.is_some() || v.fini))
}

pub fn messages() -> Vec<String> {
    MESSAGES.avec(core::mem::take)
}

fn audio_fin(g: u32) {
    crate::audio::fin_media(id_son(g));
}

/// Les flux du mélangeur des médias ne se mêlent pas à ceux des programmes (numéros de processus).
fn id_son(g: u32) -> u64 {
    (1 << 40) | u64::from(g)
}

fn vivant(g: u32) -> bool {
    GENERATION.load(Ordering::Acquire) == g
}

fn changer(g: u32, f: impl FnOnce(&mut Vue)) {
    VUE.avec(|v| {
        if vivant(g) {
            if let Some(v) = v {
                f(v);
            }
        }
    });
}

extern "sysv64" fn tache(depart: usize) {
    let (g, doc) = *unsafe { Box::from_raw(depart as *mut (u32, Doc)) };
    let r = lire(g, &doc);
    audio_fin(g);
    match r {
        Ok(()) => changer(g, |v| v.fini = true),
        Err(m) => {
            journal!("Monde : {} illisible : {}\n", ascii(&doc.nom), ascii(&m));
            if vivant(g) {
                MESSAGES.avec(|v| v.push(format!("{} : {}", doc.nom, m)));
            }
            changer(g, |v| {
                v.erreur = Some(m);
                v.fini = true;
            });
        }
    }
}

fn lire(g: u32, doc: &Doc) -> Result<(), String> {
    if doc.taille > TAILLE_MAX {
        return Err(String::from("trop gros pour être lu (plus de 256 Mio)"));
    }
    let debut = (s().ns)();
    let d = travaux::contenu(doc)?;
    let texte = |e: medias::Erreur| format!("{e}");
    match doc.genre {
        Genre::Toile => {
            let im = medias::image(&d).map_err(texte)?;
            let (l, h) = (im.largeur, im.hauteur);
            let im = if l > 1280 || h > 800 { im.reduite(1280, 800) } else { im };
            journal!("Monde : toile {} ouverte ({}x{}, {} ms)\n", ascii(&doc.nom), l, h, ((s().ns)() - debut) / 1_000_000);
            changer(g, |v| v.image = Some(Arc::new(im)));
            Ok(())
        }
        Genre::Cristal => {
            let mut son = medias::son(&d).map_err(texte)?;
            let f = son.frequence();
            journal!("Monde : cristal {} joue ({} Hz, {} trames)\n", ascii(&doc.nom), f, son.trames().unwrap_or(0));
            let n = jouer(g, Some(&mut *son), None)?.0;
            journal!("Monde : cristal {} fini ({} trames jouees)\n", ascii(&doc.nom), n);
            Ok(())
        }
        Genre::Bobine => {
            let avi = medias::avi::Avi::ouvrir(&d).map_err(texte)?;
            journal!(
                "Monde : bobine {} : {} images {}x{}, {} ms par image{}\n",
                ascii(&doc.nom),
                avi.images(),
                avi.largeur,
                avi.hauteur,
                avi.duree_image / 1000,
                if avi.son().is_some() { ", avec son" } else { "" }
            );
            let mut son = avi.son();
            let (n, images) = jouer(g, son.as_mut().map(|s| s as &mut dyn Lecteur), Some(&avi))?;
            journal!("Monde : bobine {} finie ({} images montrees, {} trames de son)\n", ascii(&doc.nom), images, n);
            Ok(())
        }
        _ => Err(String::from("ce n'est pas un média")),
    }
}

/// Fait avancer un son et des images à l'heure ; rend les trames de son données et les images montrées.
fn jouer(g: u32, mut son: Option<&mut dyn Lecteur>, video: Option<&medias::avi::Avi>) -> Result<(u64, usize), String> {
    let texte = |e: medias::Erreur| format!("{e}");
    let debut = (s().ns)();
    let mut r = son.as_ref().map(|l| Reechantillonneur::new(l.frequence(), services::appels::SON_FREQUENCE));
    let duree_son = son.as_ref().and_then(|l| l.trames().map(|n| n * 1000 / u64::from(l.frequence().max(1))));
    let duree_video = video.map(|v| v.images() as u64 * v.duree_image / 1000);
    let duree = duree_son.unwrap_or(0).max(duree_video.unwrap_or(0));
    changer(g, |v| v.duree = duree);
    let mut attente: VecDeque<[i16; 2]> = VecDeque::new();
    let (mut lu, mut morceau, mut envoi) = (Vec::new(), Vec::new(), Vec::new());
    let mut son_fini = son.is_none();
    let mut donnees = 0u64;
    let mut montree = usize::MAX;
    let mut images = 0;
    loop {
        if !vivant(g) {
            return Ok((donnees, images));
        }
        let t = (s().ns)() - debut;
        // Le son, un peu en avance sur l'heure, par petits morceaux (le mélangeur n'en garde qu'une demi-seconde).
        while donnees * 1_000_000_000 / u64::from(services::appels::SON_FREQUENCE) < t + AVANCE_NS {
            if attente.is_empty() {
                let Some(l) = son.as_deref_mut().filter(|_| !son_fini) else { break };
                lu.clear();
                son_fini = !l.suite(&mut lu).map_err(texte)?;
                morceau.clear();
                r.as_mut().unwrap().pousser(&lu, &mut morceau);
                attente.extend(morceau.iter().copied());
                continue;
            }
            let n = attente.len().min(2048);
            envoi.clear();
            envoi.extend(attente.drain(..n));
            donnees += n as u64;
            crate::audio::media(id_son(g), envoi.clone());
        }
        // L'image de l'heure (les images en retard sont sautées).
        let mut video_finie = true;
        if let Some(v) = video {
            let k = (t / 1000 / v.duree_image.max(1)) as usize;
            if k < v.images() {
                video_finie = false;
                if k != montree {
                    montree = k;
                    // Une image abîmée garde la précédente à l'écran.
                    if let Ok(im) = v.image(k) {
                        images += 1;
                        let im = if im.largeur > 1280 || im.hauteur > 800 { im.reduite(1280, 800) } else { im };
                        changer(g, |x| x.image = Some(Arc::new(im)));
                    }
                }
            }
        }
        changer(g, |v| v.temps = t / 1_000_000);
        let son_entendu = son_fini && attente.is_empty() && t >= donnees * 1_000_000_000 / u64::from(services::appels::SON_FREQUENCE);
        if son_entendu && video_finie {
            return Ok((donnees, images));
        }
        (s().dormir)(4_000);
    }
}

fn minutes(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

/// La visionneuse (toile, bobine) par-dessus le monde.
pub fn dessiner(im: &mut Image) {
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    im.assombrir();
    im.assombrir();
    let vue = VUE.avec(|v| v.as_ref().map(|v| (v.nom.clone(), v.genre, v.image.clone(), v.temps, v.duree, v.erreur.clone(), v.fini)));
    let Some((nom, genre, image, temps, duree, erreur, fini)) = vue else { return };
    // La place de l'image : tout l'écran moins les marges et les lignes de texte, proportions gardées.
    let (zl, zh) = (l - 24 * t, h - 48 * t);
    if let Some(p) = image.as_deref() {
        let (pl, ph) = (p.largeur as i64, p.hauteur as i64);
        let k = (i64::from(zl) * 1024 / pl).min(i64::from(zh) * 1024 / ph);
        let (dl, dh) = (((pl * k) >> 10).max(1) as i32, ((ph * k) >> 10).max(1) as i32);
        let (x0, y0) = ((l - dl) / 2, 18 * t + (zh - dh) / 2);
        im.rectangle(x0 - 2 * t, y0 - 2 * t, dl + 4 * t, dh + 4 * t, 0x6A4226);
        for y in 0..dh {
            let sy = (i64::from(y) * ph / i64::from(dh)) as usize;
            for x in 0..dl {
                let sx = (i64::from(x) * pl / i64::from(dl)) as usize;
                let c = p.pixels[sy * p.largeur + sx];
                let a = c >> 24;
                let c = if a == 255 {
                    c & 0xFF_FFFF
                } else {
                    // Transparence : sur un damier.
                    let fond = if ((x / (6 * t)) + (y / (6 * t))) % 2 == 0 { 0x9098A0 } else { 0x707880 };
                    let m = |s: u32| ((((c >> s) & 0xFF) * a + ((fond >> s) & 0xFF) * (255 - a)) / 255) << s;
                    m(16) | m(8) | m(0)
                };
                im.point(x0 + x, y0 + y, c);
            }
        }
    }
    let titre = match genre {
        Genre::Toile => nom.clone(),
        _ => format!("{nom} - {} / {}", minutes(temps), minutes(duree)),
    };
    let lt = Image::largeur_texte(&titre, t);
    im.texte((l - lt) / 2, 6 * t, &titre, t, 0xF0E8D0, Some(0x202020));
    let bas = match (&erreur, &image, fini) {
        (Some(e), _, _) => format!("Illisible : {e}"),
        (None, None, false) => String::from("Lecture..."),
        (_, _, true) if genre == Genre::Bobine => String::from("Fin - Échap : fermer"),
        _ => String::from("Échap : fermer"),
    };
    let lb = Image::largeur_texte(&bas, t);
    im.texte((l - lb) / 2, h - 14 * t, &bas, t, if erreur.is_some() { 0xF07070 } else { 0xC0C8D0 }, Some(0x202020));
    if genre == Genre::Bobine && duree > 0 {
        let bl = l / 3;
        im.rectangle((l - bl) / 2, h - 22 * t, bl, 2 * t, 0x404850);
        im.rectangle((l - bl) / 2, h - 22 * t, (i64::from(bl) * temps.min(duree) as i64 / duree as i64) as i32, 2 * t, 0xE0B050);
    }
}
