//! Les circuits dans le monde : les blocs de circuit posés, leur plan (`monde::circuits`), joué dix fois par
//! seconde (compilé en code machine quand il est gros), et ce qu'il fait : lampes, vérins, portes, machines
//! allumées, instantanés du magasin. Les sources lisent le monde : levier, bouton, présence sur une dalle, jour
//! sur une cellule, heure du cadran, horloge, programme d'une machine, clé branchée au quai.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use monde::blocs::{self, *};
use monde::circuits::{self, PERIODES, Plan, Position, RETARDS};
use monde::math::plancher64;

use crate::bureau;
use crate::jeu::{self, Etat, changer};
use crate::journal;
use crate::systeme::{ns, s};

/// Durée d'un pas, en secondes.
const PAS: f64 = 1.0 / circuits::PAS_PAR_SECONDE as f64;
/// Un bouton reste enfoncé tant de pas.
const BOUTON_PAS: u64 = 10;
/// Clé de leurs réglages dans le magasin.
pub const CLE: &[u8] = b"circuits";

#[derive(Default)]
pub struct Courant {
    /// Les blocs de circuit du monde (chargés ou non).
    composants: BTreeSet<Position>,
    /// Réglages : retard d'un relais, période d'une horloge (indices).
    pub reglages: BTreeMap<Position, u8>,
    pub reglages_changes: bool,
    /// Le plan est à refaire (un bloc posé ou cassé, une colonne chargée).
    sale: bool,
    charges: usize,
    plan: Plan,
    etat: Vec<u8>,
    /// Le plan compilé : adresse et taille du code.
    code: Option<(*const u8, usize)>,
    pas: u64,
    reste: f64,
    /// Boutons enfoncés : pas où ils remontent.
    boutons: BTreeMap<Position, u64>,
    /// Sorties des programmes des machines, et ce que les machines reçoivent.
    pub sorties: BTreeMap<Position, bool>,
    pub entrees: BTreeMap<Position, bool>,
    /// Portes : ouvertes par le circuit au pas d'avant (bloc du bas).
    portes: BTreeMap<Position, bool>,
    /// Clé branchée (vue toutes les secondes).
    cle: bool,
    cle_vue: u64,
    /// Pour les essais : l'interprète rejoue chaque pas compilé et compare.
    pub verifier: bool,
    pub pas_verifies: u64,
    pub ecarts: u64,
    pub instantanes: u32,
    essai: Option<Essai>,
    essai_fait: bool,
}

/// À appeler pour chaque bloc changé dans le monde.
pub fn noter(e: &mut Etat, p: Position, avant: u8, apres: u8) {
    if circuits::famille(avant) == circuits::famille(apres) {
        return;
    }
    if blocs::circuit(apres) {
        e.k.composants.insert(p);
    } else {
        e.k.composants.remove(&p);
    }
    e.k.sale = true;
    // Un vérin sorti qu'on casse (ou qu'un autre pousse) laisse sa tige : elle part avec lui.
    if blocs::base(avant) == VERIN
        && blocs::actif(avant)
        && blocs::base(apres) != VERIN
        && let Some(f) = circuits::devant(p, avant)
        && e.carte.bloc(f.0, f.1, f.2) == TIGE
    {
        changer(e, f.0, f.1, f.2, AIR);
    }
}

/// Au démarrage : les blocs de circuit sont parmi les blocs changés ; leurs réglages dans le magasin.
pub fn charger(e: &mut Etat) {
    let liste: Vec<Position> = e.carte.blocs_changes().filter(|x| blocs::circuit(x.1)).map(|x| x.0).collect();
    e.k.composants.extend(liste);
    let mut t = alloc::vec![0u8; 64 * 1024];
    let n = (s().magasin_lire)(CLE.as_ptr(), CLE.len(), t.as_mut_ptr(), t.len());
    if n > 0 && (n as usize) <= t.len() {
        for x in t[..n as usize].chunks_exact(13) {
            let v = |k: usize| i32::from_le_bytes([x[k], x[k + 1], x[k + 2], x[k + 3]]);
            e.k.reglages.insert((v(0), v(4), v(8)), x[12]);
        }
    }
    e.k.sale = true;
    e.k.verifier = s().option("test-circuits");
    // L'essai pose son banc dans un monde qui n'a pas encore de circuits (pas à la reprise).
    e.k.essai_fait = !e.k.composants.is_empty();
    if !e.k.composants.is_empty() {
        journal!("Circuits : {} blocs, {} reglages\n", e.k.composants.len(), e.k.reglages.len());
    }
}

/// Les réglages, pour l'enregistreur.
pub fn coder_reglages(k: &Courant) -> Vec<u8> {
    let mut d = Vec::with_capacity(k.reglages.len() * 13);
    for (p, &v) in &k.reglages {
        for c in [p.0, p.1, p.2] {
            d.extend_from_slice(&c.to_le_bytes());
        }
        d.push(v);
    }
    d
}

/// Le temps passe : les pas du circuit qui tombent dans `dt`.
pub fn avancer(e: &mut Etat, dt: f64) {
    if e.k.composants.is_empty() && e.k.plan.blocs == 0 {
        return;
    }
    e.k.reste = (e.k.reste + dt).min(5.0 * PAS);
    while e.k.reste >= PAS {
        e.k.reste -= PAS;
        pas(e);
    }
}

fn colonne_chargee(e: &Etat, p: Position) -> bool {
    e.carte.generee(p.0 >> 4, p.2 >> 4)
}

fn reconstruire(e: &mut Etat) {
    let debut = ns();
    let charges: Vec<Position> = e.k.composants.iter().copied().filter(|&p| colonne_chargee(e, p)).collect();
    e.k.charges = charges.len();
    let carte = &e.carte;
    let reglages = &e.k.reglages;
    let plan = circuits::construire(&charges, &|p| carte.bloc(p.0, p.1, p.2), &|p| reglages.get(&p).copied().unwrap_or(0));
    let mut etat = plan.etat_initial();
    // Le circuit se met en place sans que les bascules ne voient d'impulsion.
    e.k.plan = plan;
    ecrire_sources(e, &mut etat);
    for _ in 0..24 {
        e.k.plan.jouer(&mut etat, true);
    }
    e.k.etat = etat;
    e.k.sale = false;
    if let Some((c, n)) = e.k.code.take() {
        (s().code_retirer)(c, n);
    }
    let mut compile = String::new();
    if e.k.plan.ops.len() >= circuits::SEUIL_COMPILATION {
        let octets = circuits::compiler(&e.k.plan.ops, &e.k.plan.operandes);
        let c = (s().code_installer)(octets.as_ptr(), octets.len());
        if !c.is_null() {
            e.k.code = Some((c, octets.len()));
            compile = format!(", compile en {} octets de code machine", octets.len());
        }
    }
    journal!(
        "Circuits : plan refait ({} blocs, {} cases, {} operations{}) en {} us\n",
        e.k.plan.blocs,
        e.k.plan.cases,
        e.k.plan.ops.len(),
        compile,
        (ns() - debut) / 1000
    );
}

/// Quelqu'un (le joueur, une créature) se tient sur la dalle `p`.
fn presence(e: &Etat, p: Position) -> bool {
    let sur = |x: f64, y: f64, z: f64| plancher64(x) as i32 == p.0 && plancher64(z) as i32 == p.2 && plancher64(y - 0.05) as i32 == p.1;
    let j = &e.joueur;
    sur(j.x, j.y, j.z) || e.faune.liste.iter().any(|c| sur(c.corps.x, c.corps.y, c.corps.z))
}

/// Le jour touche la cellule : il fait jour et rien d'opaque au-dessus d'elle.
fn eclairee(e: &Etat, p: Position) -> bool {
    !e.nuit() && (p.1 + 1..monde::carte::HAUTEUR).all(|y| !blocs::opaque(e.carte.bloc(p.0, y, p.2)))
}

fn ecrire_sources(e: &mut Etat, etat: &mut [u8]) {
    if ns() - e.k.cle_vue > 1_000_000_000 {
        e.k.cle_vue = ns();
        e.k.cle = bureau::volumes().iter().any(|v| !v.1);
    }
    let sources = core::mem::take(&mut e.k.plan.sources);
    for &(p, c) in &sources {
        let b = e.carte.bloc(p.0, p.1, p.2);
        let v = match blocs::base(b) {
            LEVIER | BOUTON => blocs::actif(b),
            DALLE => presence(e, p),
            CELLULE => eclairee(e, p),
            CADRAN => !e.nuit(),
            HORLOGE => {
                let periode = u64::from(PERIODES[usize::from(e.k.reglages.get(&p).copied().unwrap_or(0) & 3)]);
                e.k.pas % periode < periode / 2
            }
            QUAI => e.k.cle,
            _ => e.k.sorties.get(&p).copied().unwrap_or(false),
        };
        etat[c as usize] = u8::from(v);
        // Les sources montrent leur état.
        if matches!(blocs::base(b), DALLE | CELLULE | CADRAN | HORLOGE) && blocs::actif(b) != v {
            changer_etat(e, p, blocs::avec_actif(b, v));
        }
    }
    e.k.plan.sources = sources;
}

/// Change l'état d'un bloc (même famille : le plan reste bon).
fn changer_etat(e: &mut Etat, p: Position, b: u8) {
    jeu::changer_etat(e, p.0, p.1, p.2, b);
}

fn pas(e: &mut Etat) {
    e.k.pas += 1;
    let charges = e.k.composants.iter().filter(|&&p| colonne_chargee(e, p)).count();
    if e.k.sale || charges != e.k.charges {
        reconstruire(e);
    }
    // Boutons qui remontent.
    let pas_ = e.k.pas;
    let remontent: Vec<Position> = e.k.boutons.iter().filter(|x| *x.1 <= pas_).map(|x| *x.0).collect();
    for p in remontent {
        e.k.boutons.remove(&p);
        if e.carte.bloc(p.0, p.1, p.2) == BOUTON_ACTIF {
            changer_etat(e, p, BOUTON);
        }
    }
    let mut etat = core::mem::take(&mut e.k.etat);
    ecrire_sources(e, &mut etat);
    match e.k.code {
        Some((c, _)) => {
            let temoin = e.k.verifier.then(|| {
                let mut t = etat.clone();
                e.k.plan.jouer(&mut t, false);
                t
            });
            let f: extern "sysv64" fn(*mut u8) = unsafe { core::mem::transmute(c) };
            f(etat.as_mut_ptr());
            if let Some(t) = temoin {
                e.k.pas_verifies += 1;
                if t != etat {
                    e.k.ecarts += 1;
                }
            }
        }
        None => e.k.plan.jouer(&mut etat, false),
    }
    appliquer(e, &etat);
    e.k.etat = etat;
}

fn appliquer(e: &mut Etat, etat: &[u8]) {
    let lectures = core::mem::take(&mut e.k.plan.lectures);
    let mut portes: BTreeMap<Position, bool> = BTreeMap::new();
    let mut allumer = Vec::new();
    for &(p, c) in &lectures {
        let v = etat[c as usize] != 0;
        let b = e.carte.bloc(p.0, p.1, p.2);
        if blocs::porte(b) {
            let bas = if blocs::porte_haut(b) { (p.0, p.1 - 1, p.2) } else { p };
            *portes.entry(bas).or_default() |= v;
            continue;
        }
        if blocs::machine(b) {
            let avant = e.k.entrees.insert(p, v).unwrap_or(false);
            if v && !avant {
                allumer.push(p);
            }
            continue;
        }
        match blocs::base(b) {
            CABLE | LAMPE | BASCULE | RELAIS if blocs::actif(b) != v => changer_etat(e, p, blocs::avec_actif(b, v)),
            SCEAU if blocs::actif(b) != v => {
                changer_etat(e, p, blocs::avec_actif(b, v));
                if v {
                    sceller(e, p);
                }
            }
            VERIN if blocs::actif(b) != v => verin(e, p, b, v),
            _ => {}
        }
    }
    e.k.plan.lectures = lectures;
    // Une porte suit le circuit quand il change (on peut toujours l'ouvrir à la main).
    for (p, v) in portes {
        let avant = e.k.portes.insert(p, v).unwrap_or(v);
        let b = e.carte.bloc(p.0, p.1, p.2);
        if v != avant && blocs::porte(b) && blocs::porte_ouverte(b) != v {
            changer(e, p.0, p.1, p.2, blocs::basculer_porte(b));
            let h = e.carte.bloc(p.0, p.1 + 1, p.2);
            if blocs::porte(h) {
                changer(e, p.0, p.1 + 1, p.2, blocs::basculer_porte(h));
            }
            journal!("Circuits : porte {},{},{} {}\n", p.0, p.1, p.2, if v { "ouverte" } else { "fermee" });
        }
    }
    for p in allumer {
        if bureau::relancer(e, p) {
            journal!("Circuits : machine {},{},{} allumee par le circuit\n", p.0, p.1, p.2);
        }
    }
}

/// Le magasin prend un instantané (les 8 derniers restent).
fn sceller(e: &mut Etat, p: Position) {
    let r = (s().magasin_instantane)(b"sceau".as_ptr(), 5, 8);
    e.k.instantanes += 1;
    journal!("Circuits : sceau {},{},{} : instantane {}\n", p.0, p.1, p.2, r);
}

/// Un bloc qu'un vérin peut pousser : ni l'air, ni ce qui garde quelque chose (coffre, machine, porte…).
fn poussable(b: u8) -> bool {
    !matches!(b, AIR | EAU | COFFRE | SACOCHE | COUCHETTE | TIGE)
        && !blocs::machine(b)
        && !blocs::porte(b)
        && !(blocs::base(b) == VERIN && blocs::actif(b))
        && monde::objets::durete(b).is_finite()
}

fn verin(e: &mut Etat, p: Position, b: u8, sortir: bool) {
    let Some(f) = circuits::devant(p, b) else { return };
    let d = DIRECTIONS[blocs::direction(b).unwrap_or(0) as usize];
    let apres = (f.0 + d.0, f.1 + d.1, f.2 + d.2);
    let bf = e.carte.bloc(f.0, f.1, f.2);
    if sortir {
        let libre = |b: u8| b == AIR || b == EAU;
        if !libre(bf) {
            // Le bloc devant avance d'une case, s'il a la place.
            if !poussable(bf) || !libre(e.carte.bloc(apres.0, apres.1, apres.2)) || e.joueur.occupe(apres.0, apres.1, apres.2) {
                return;
            }
            changer(e, apres.0, apres.1, apres.2, bf);
        }
        if e.joueur.occupe(f.0, f.1, f.2) {
            return;
        }
        changer(e, f.0, f.1, f.2, TIGE);
        changer(e, p.0, p.1, p.2, blocs::avec_actif(b, true));
        crate::audio::jouer_bloc(monde::sons::Bruit::Porte, p, 0.7);
        journal!("Circuits : verin {},{},{} sorti\n", p.0, p.1, p.2);
    } else {
        if bf == TIGE {
            changer(e, f.0, f.1, f.2, AIR);
        }
        changer(e, p.0, p.1, p.2, blocs::avec_actif(b, false));
        crate::audio::jouer_bloc(monde::sons::Bruit::Porte, p, 0.5);
    }
}

// --- Clic droit ---------------------------------------------------------------------------------------------------

/// Clic droit sur un bloc de circuit : vrai s'il a fait quelque chose (levier, bouton, réglage).
pub fn utiliser(e: &mut Etat, p: Position, b: u8) -> bool {
    match blocs::base(b) {
        LEVIER => {
            changer(e, p.0, p.1, p.2, blocs::avec_actif(b, !blocs::actif(b)));
            crate::audio::jouer_bloc(monde::sons::Bruit::Clic, p, 0.8);
            journal!("Circuits : levier {},{},{} {}\n", p.0, p.1, p.2, if blocs::actif(b) { "baisse" } else { "leve" });
        }
        BOUTON => {
            changer(e, p.0, p.1, p.2, BOUTON_ACTIF);
            e.k.boutons.insert(p, e.k.pas + BOUTON_PAS);
            crate::audio::jouer_bloc(monde::sons::Bruit::Clic, p, 0.8);
        }
        HORLOGE | RELAIS => {
            let r = (e.k.reglages.get(&p).copied().unwrap_or(0) + 1) & 3;
            e.k.reglages.insert(p, r);
            e.k.reglages_changes = true;
            e.k.sale = true;
            let t = if blocs::base(b) == HORLOGE {
                format!("Horloge : un battement toutes les {} s", f32::from(PERIODES[usize::from(r)]) / 10.0)
            } else {
                format!("Relais : retard de {} pas ({} s)", RETARDS[usize::from(r)], f32::from(RETARDS[usize::from(r)]) / 10.0)
            };
            e.dire(t);
            crate::audio::jouer_bloc(monde::sons::Bruit::Clic, p, 0.6);
        }
        _ => return false,
    }
    true
}

/// Ce qu'on voit d'un circuit (pour les infos et le journal).
pub fn bilan(e: &Etat) -> String {
    format!(
        "{} blocs, {} operations{}, pas {}",
        e.k.plan.blocs,
        e.k.plan.ops.len(),
        if e.k.code.is_some() { " (compile)" } else { "" },
        e.k.pas
    )
}

// --- Essai automatique (option `test-circuits`, après l'essai du bureau) -----------------------------------------

pub struct Essai {
    etape: u32,
    attente: u32,
    /// Coin du banc d'essai (au sol).
    o: Position,
    ecarts: u64,
}

/// La console du banc, la lampe qu'elle allume, son levier.
fn console(o: Position) -> (Position, Position, Position) {
    ((o.0 + 2, o.1, o.2 + 21), (o.0 + 3, o.1, o.2 + 21), (o.0, o.1, o.2 + 21))
}

fn verifier(nom: &str, ok: bool) {
    journal!("Circuits : essai : {} : {}\n", nom, if ok { "ok" } else { "ECHEC" });
}

fn bloc(e: &Etat, p: Position) -> u8 {
    e.carte.bloc(p.0, p.1, p.2)
}

/// Lève ou baisse le levier `p` (comme un clic droit).
fn levier(e: &mut Etat, p: Position, v: bool) {
    let b = bloc(e, p);
    if blocs::actif(b) != v {
        utiliser(e, p, b);
    }
}

fn pas_n(e: &mut Etat, n: u32) {
    for _ in 0..n {
        pas(e);
    }
}

/// Pose le banc : huit rangées de circuits côte à côte, à l'est du joueur.
fn poser_banc(e: &mut Etat, o: Position) {
    let (x0, y, z0) = o;
    // Le sol dallé, le ciel dégagé au-dessus (et là où le joueur se tiendra pour le regarder).
    for x in x0 - 9..=x0 + 18 {
        for z in z0 - 2..=z0 + 23 {
            if x >= x0 - 1 {
                changer(e, x, y - 1, z, PIERRE);
            }
            for dy in 0..=14 {
                if bloc(e, (x, y + dy, z)) != AIR {
                    changer(e, x, y + dy, z, AIR);
                }
            }
        }
    }
    let mut p = |dx: i32, dz: i32, b: u8| changer(e, x0 + dx, y, z0 + dz, b);
    // 1. Levier, trois câbles, lampe.
    p(0, 0, LEVIER);
    for dx in 1..=3 {
        p(dx, 0, CABLE);
    }
    p(4, 0, LAMPE);
    // 2. Une jonction ET entre deux leviers, une lampe devant elle.
    p(1, 2, LEVIER);
    p(1, 3, orienter(ET, 0));
    p(1, 4, LEVIER);
    p(2, 3, LAMPE);
    // 3. Horloge, bascule, lampe.
    p(0, 6, HORLOGE);
    p(1, 6, orienter(BASCULE, 0));
    p(2, 6, LAMPE);
    // 4. Levier, vérin, pierre à pousser.
    p(0, 9, LEVIER);
    p(1, 9, orienter(VERIN, 0));
    p(2, 9, PAVES);
    // 5. Levier, câble, porte.
    p(0, 12, LEVIER);
    p(1, 12, CABLE);
    p(2, 12, PORTE_Z);
    changer(e, x0 + 2, y + 1, z0 + 12, PORTE_Z_HAUT);
    // 6. Bouton, sceau.
    let mut p = |dx: i32, dz: i32, b: u8| changer(e, x0 + dx, y, z0 + dz, b);
    p(0, 15, BOUTON);
    p(1, 15, SCEAU);
    // 7. Un compteur de 8 bits : horloge rapide, 8 bascules (leur face montre le bit) reliées par des inverseurs.
    p(0, 18, HORLOGE);
    for k in 0..8 {
        p(1 + 2 * k, 18, orienter(BASCULE, 0));
        p(2 + 2 * k, 18, orienter(NON, 0));
    }
    e.k.reglages.insert((x0, y, z0 + 18), 1);
    // 8. Levier, câble, console ; la lampe qu'elle allume.
    let (c, lampe, l) = console(o);
    changer(e, l.0, l.1, l.2, LEVIER);
    changer(e, x0 + 1, y, z0 + 21, CABLE);
    changer(e, c.0, c.1, c.2, CONSOLE);
    changer(e, lampe.0, lampe.1, lampe.2, LAMPE);
    bureau::ecran_pose(e, c);
    e.k.reglages_changes = true;
}

/// Les essais qui se jouent d'un coup (pas forcés).
fn essais_immediats(e: &mut Etat, o: Position) {
    let q = |dx: i32, dz: i32| (o.0 + dx, o.1, o.2 + dz);
    pas_n(e, 2);
    verifier("plan compile en code machine", e.k.code.is_some());
    // 1.
    levier(e, q(0, 0), true);
    pas_n(e, 1);
    let allumee = bloc(e, q(4, 0)) == LAMPE_ALLUMEE && bloc(e, q(2, 0)) == CABLE_ACTIF;
    levier(e, q(0, 0), false);
    pas_n(e, 1);
    verifier("levier, cable, lampe", allumee && bloc(e, q(4, 0)) == LAMPE);
    // 2.
    let mut table = [false; 4];
    for (k, t) in table.iter_mut().enumerate() {
        levier(e, q(1, 2), k & 1 != 0);
        levier(e, q(1, 4), k & 2 != 0);
        pas_n(e, 2);
        *t = bloc(e, q(2, 3)) == LAMPE_ALLUMEE;
    }
    verifier("jonction et", table == [false, false, false, true]);
    // 3. Horloge d'une seconde : la bascule change à chaque battement.
    let mut changements = 0;
    let mut avant = bloc(e, q(2, 6));
    for _ in 0..60 {
        pas(e);
        let b = bloc(e, q(2, 6));
        changements += u32::from(b != avant);
        avant = b;
    }
    verifier("horloge et bascule", (5..=7).contains(&changements));
    // 4.
    levier(e, q(0, 9), true);
    pas_n(e, 3);
    let sorti = bloc(e, q(2, 9)) == TIGE && bloc(e, q(3, 9)) == PAVES && blocs::actif(bloc(e, q(1, 9)));
    levier(e, q(0, 9), false);
    pas_n(e, 3);
    verifier("verin", sorti && bloc(e, q(2, 9)) == AIR && !blocs::actif(bloc(e, q(1, 9))));
    // 5.
    levier(e, q(0, 12), true);
    pas_n(e, 2);
    let ouverte = blocs::porte_ouverte(bloc(e, q(2, 12))) && blocs::porte_ouverte(bloc(e, (o.0 + 2, o.1 + 1, o.2 + 12)));
    levier(e, q(0, 12), false);
    pas_n(e, 2);
    verifier("porte", ouverte && !blocs::porte_ouverte(bloc(e, q(2, 12))));
    // 6.
    let avant = e.k.instantanes;
    utiliser(e, q(0, 15), BOUTON);
    pas_n(e, 2);
    verifier("sceau", e.k.instantanes == avant + 1);
    // 7. Le compteur : il compte (sa valeur change à chaque battement), sans écart avec l'interprète.
    let valeur = |e: &Etat| (0..8).map(|k| u32::from(blocs::actif(bloc(e, q(1 + 2 * k, 18)))) << k).sum::<u32>();
    let mut vues = BTreeSet::new();
    for _ in 0..400 {
        pas(e);
        vues.insert(valeur(e));
    }
    verifier("compteur", vues.len() >= 70);
    verifier("code machine identique a l'interprete", e.k.pas_verifies >= 400 && e.k.ecarts == 0);
    journal!("Circuits : essai : {}, {} pas compares, {} valeurs du compteur\n", bilan(e), e.k.pas_verifies, vues.len());
}

/// Une étape de l'essai, à chaque image.
pub fn essai(e: &mut Etat) {
    if !e.k.verifier || e.b.essai.is_some() {
        return;
    }
    let Some(mut s_) = e.k.essai.take() else {
        if e.k.essai_fait {
            return;
        }
        e.k.essai_fait = true;
        let (x, y, z) = (plancher64(e.joueur.x) as i32, plancher64(e.joueur.y) as i32, plancher64(e.joueur.z) as i32);
        e.changer_mode(monde::survie::Mode::Creation);
        // À l'est, loin de ce que l'essai du bureau a posé (jusqu'à 4 blocs à l'est du joueur).
        let o = (x + 16, y, z - 10);
        journal!("Circuits : essai en {},{},{}\n", o.0, o.1, o.2);
        poser_banc(e, o);
        e.k.essai = Some(Essai { etape: 0, attente: 0, o, ecarts: 0 });
        return;
    };
    s_.attente += 1;
    let (c, lampe, l) = console(s_.o);
    let suite = match s_.etape {
        0 => {
            essais_immediats(e, s_.o);
            s_.ecarts = e.k.ecarts;
            true
        }
        // La console s'allume ; on l'arrête.
        1 => match e.b.machines.get(&c).and_then(|m| m.pid) {
            Some(pid) if e.b.machines[&c].l > 0 => {
                (s().programme_arreter)(pid);
                true
            }
            _ => s_.attente > 1200,
        },
        // Arrêtée, le circuit la rallume.
        2 => {
            if e.b.machines.get(&c).is_some_and(|m| m.pid.is_none()) || s_.attente > 600 {
                levier(e, l, true);
                true
            } else {
                false
            }
        }
        3 => {
            let rallumee = e.b.machines.get(&c).is_some_and(|m| m.pid.is_some() && m.l > 0);
            if (rallumee && s_.attente > 120) || s_.attente > 1200 {
                verifier("machine allumee par le circuit", rallumee);
                bureau::taper(e, c, "courant\ncourant 1\n");
                true
            } else {
                false
            }
        }
        // Son programme alimente la lampe voisine.
        4 => {
            let allumee = bloc(e, lampe) == LAMPE_ALLUMEE;
            if allumee || s_.attente > 900 {
                verifier("programme qui alimente le circuit", allumee && e.k.entrees.get(&c) == Some(&true));
                // Pour la capture : le joueur regarde le banc.
                let o = s_.o;
                e.joueur.teleporter(f64::from(o.0) - 6.5, f64::from(o.1) + 9.0, f64::from(o.2) + 10.5);
                e.joueur.vol = true;
                e.joueur.lacet = -core::f32::consts::FRAC_PI_2;
                e.joueur.tangage = -0.72;
                true
            } else {
                false
            }
        }
        5 => {
            if s_.attente < 240 {
                false
            } else {
                verifier("pas d'ecart pendant le jeu", e.k.ecarts == s_.ecarts);
                journal!("Circuits : essai fini ({})\n", bilan(e));
                return;
            }
        }
        _ => return,
    };
    if suite {
        s_.etape += 1;
        s_.attente = 0;
    }
    e.k.essai = Some(s_);
}
