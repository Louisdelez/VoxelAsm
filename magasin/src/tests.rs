//! Essais du magasin sur un disque simulé qui peut « perdre le courant » à n'importe quel bloc : les écritures
//! pas encore vidées sont alors gardées ou perdues au hasard, et parfois à moitié écrites (secteurs de 512 octets).
//! Chaque essai compare le magasin à un modèle simple après chaque coupure.

use super::*;
use alloc::collections::BTreeMap;
use std::vec::Vec;

struct Hasard(u64);

impl Hasard {
    fn suivant(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn sous(&mut self, n: u64) -> u64 {
        self.suivant() % n.max(1)
    }
}

/// Disque simulé : ce qui est sûr (vidé), ce que voient les lectures, les écritures en attente.
struct Disque {
    sur: Vec<[u8; BLOC]>,
    vue: Vec<[u8; BLOC]>,
    attente: Vec<(u64, [u8; BLOC])>,
    /// Blocs qu'on peut encore écrire avant la coupure.
    reste: Option<u64>,
    coupe: bool,
    ecrits: u64,
    lectures: u64,
    /// Bloc illisible.
    abime: Option<u64>,
}

impl Disque {
    fn new(blocs: usize) -> Disque {
        Disque { sur: vec![[0; BLOC]; blocs], vue: vec![[0; BLOC]; blocs], attente: Vec::new(), reste: None, coupe: false, ecrits: 0, lectures: 0, abime: None }
    }

    /// La coupure : un disque neuf avec ce qui est sûr, plus une partie de ce qui attendait.
    fn couper(self, h: &mut Hasard) -> Disque {
        let mut sur = self.sur;
        for (b, d) in self.attente {
            match h.sous(4) {
                0 | 1 => sur[b as usize] = d,
                2 => {
                    // À moitié : quelques secteurs seulement.
                    for s in 0..BLOC / 512 {
                        if h.sous(2) == 0 {
                            sur[b as usize][s * 512..(s + 1) * 512].copy_from_slice(&d[s * 512..(s + 1) * 512]);
                        }
                    }
                }
                _ => {}
            }
        }
        Disque { vue: sur.clone(), sur, attente: Vec::new(), reste: None, coupe: false, ecrits: self.ecrits, lectures: 0, abime: None }
    }
}

impl Support for Disque {
    fn blocs(&self) -> u64 {
        self.sur.len() as u64
    }
    fn lire(&mut self, bloc: u64, t: &mut [u8]) -> bool {
        self.lectures += 1;
        if self.abime.is_some_and(|b| (bloc..bloc + (t.len() / BLOC) as u64).contains(&b)) {
            return false;
        }
        for (k, morceau) in t.chunks_mut(BLOC).enumerate() {
            morceau.copy_from_slice(&self.vue[bloc as usize + k]);
        }
        true
    }
    fn ecrire(&mut self, bloc: u64, d: &[u8]) -> bool {
        assert!(bloc as usize + d.len() / BLOC <= self.sur.len());
        for (k, morceau) in d.chunks(BLOC).enumerate() {
            if self.coupe {
                return false;
            }
            if let Some(r) = &mut self.reste {
                if *r == 0 {
                    self.coupe = true;
                    return false;
                }
                *r -= 1;
            }
            let b: [u8; BLOC] = morceau.try_into().unwrap();
            self.vue[bloc as usize + k] = b;
            self.attente.push((bloc + k as u64, b));
            self.ecrits += 1;
        }
        true
    }
    fn vider(&mut self) -> bool {
        if self.coupe {
            return false;
        }
        for (b, d) in self.attente.drain(..) {
            self.sur[b as usize] = d;
        }
        true
    }
}

type Etats = BTreeMap<Vec<u8>, Vec<u8>>;

#[derive(Clone, PartialEq, Debug)]
struct Modele {
    cles: Etats,
    instantanes: BTreeMap<u64, Etats>,
}

fn verifier(m: &mut Magasin<Disque>, modele: &Modele) {
    let cles = m.cles(b"");
    assert_eq!(cles, modele.cles.keys().cloned().collect::<Vec<_>>(), "clés");
    for (c, v) in &modele.cles {
        assert_eq!(m.lire(c).unwrap().as_ref(), Some(v), "valeur de {c:?}");
    }
    let numeros: Vec<u64> = m.instantanes().iter().map(|i| i.numero).collect();
    assert_eq!(numeros, modele.instantanes.keys().copied().collect::<Vec<_>>(), "instantanés");
    for (&n, etat) in &modele.instantanes {
        for c in modele.cles.keys().chain(etat.keys()) {
            assert_eq!(m.lire_instantane(c, n).unwrap().as_ref(), etat.get(c), "instantané {n}, clé {c:?}");
        }
    }
}

/// Ce que voit le magasin : comparé au modèle d'avant ou d'après une opération interrompue.
fn etat_du_magasin(m: &mut Magasin<Disque>, cles_possibles: &[Vec<u8>]) -> Modele {
    let mut cles = Etats::new();
    for c in m.cles(b"") {
        let v = m.lire(&c).unwrap().unwrap();
        cles.insert(c, v);
    }
    let mut instantanes = BTreeMap::new();
    for i in m.instantanes().to_vec() {
        let mut e = Etats::new();
        for c in cles_possibles {
            if let Some(v) = m.lire_instantane(c, i.numero).unwrap() {
                e.insert(c.clone(), v);
            }
        }
        instantanes.insert(i.numero, e);
    }
    Modele { cles, instantanes }
}

fn valeur(h: &mut Hasard, cle: usize, n: u64) -> Vec<u8> {
    let taille = match h.sous(10) {
        0 => 0,
        1 => h.sous(20_000) as usize,
        _ => h.sous(1500) as usize,
    };
    (0..taille).map(|i| (i as u64 * 31 + cle as u64 * 7 + n) as u8).collect()
}

#[test]
fn crc_connu() {
    assert_eq!(crc32c(0, b"123456789"), 0xE306_9283);
    assert_eq!(crc32c(crc32c(0, b"1234"), b"56789"), 0xE306_9283);
}

#[test]
fn bases() {
    let mut m = Magasin::formater(Disque::new(256), [7; 16], 1).unwrap();
    assert_eq!(m.lire(b"a").unwrap(), None);
    m.ecrire(&[Op::Poser(b"a", b"un"), Op::Poser(b"b", b"deux")], 2).unwrap();
    m.ecrire(&[Op::Supprimer(b"a"), Op::Poser(b"c", &[9; 9000])], 3).unwrap();
    assert_eq!(m.lire(b"a").unwrap(), None);
    assert_eq!(m.lire(b"b").unwrap().as_deref(), Some(&b"deux"[..]));
    assert_eq!(m.cles(b""), vec![b"b".to_vec(), b"c".to_vec()]);
    assert_eq!(m.ecrire(&[Op::Poser(b"\0x", b"")], 4), Err(Erreur::CleInvalide));
    let s = m.instantane("avant", 5).unwrap();
    m.ecrire(&[Op::Poser(b"b", b"trois")], 6).unwrap();
    assert_eq!(m.lire_instantane(b"b", s).unwrap().as_deref(), Some(&b"deux"[..]));
    // Rouvert : tout est là.
    let d = m.fermer();
    let mut m = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
    assert_eq!(m.lire(b"b").unwrap().as_deref(), Some(&b"trois"[..]));
    assert_eq!(m.lire(b"c").unwrap().as_deref(), Some(&[9u8; 9000][..]));
    assert_eq!(m.lire_instantane(b"b", s).unwrap().as_deref(), Some(&b"deux"[..]));
    m.revenir(s, 7).unwrap();
    assert_eq!(m.lire(b"b").unwrap().as_deref(), Some(&b"deux"[..]));
    assert_eq!(m.instantanes()[0].nom, "avant");
}

/// Le motif `m` est quelque part sur le disque (ce qui est sûr).
fn sur_le_disque(d: &Disque, m: &[u8]) -> bool {
    d.sur.iter().any(|b| b.windows(m.len()).any(|w| w == m))
}

#[test]
fn effacer_le_passe() {
    let secret = |i: u32| std::format!("SECRET-EN-CLAIR-{i:04}").into_bytes();
    for tours in [0u32, 300] {
        let mut m = Magasin::formater(Disque::new(160), [5; 16], 0).unwrap();
        // Un journal qui a peut-être fait le tour, des valeurs en clair, un instantané qui les garde.
        for i in 0..tours {
            m.ecrire(&[Op::Poser(std::format!("bruit/{}", i % 7).as_bytes(), &[i as u8; 700])], 0).unwrap();
        }
        for i in 0..40 {
            m.ecrire(&[Op::Poser(std::format!("cle/{i}").as_bytes(), &secret(i))], 0).unwrap();
        }
        m.instantane("vieux", 1).unwrap();
        for i in 0..40 {
            let v = if i % 5 == 0 { None } else { Some(std::format!("scelle-{i}").into_bytes()) };
            match v {
                Some(v) => m.ecrire(&[Op::Poser(std::format!("cle/{i}").as_bytes(), &v)], 2).unwrap(),
                None => m.ecrire(&[Op::Supprimer(std::format!("cle/{i}").as_bytes())], 2).unwrap(),
            };
        }
        m.ecrire(&[Op::Poser(b"gros", &[0x5A; 20_000])], 3).unwrap();
        let d = m.fermer();
        assert!(sur_le_disque(&d, &secret(1)));
        let mut m = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
        let n = m.effacer_passe(4).unwrap();
        assert!(n > 0);
        assert!(m.instantanes().is_empty());
        let d = m.fermer();
        for i in 0..40 {
            assert!(!sur_le_disque(&d, &secret(i)), "valeur {i} encore en clair ({tours} tours)");
        }
        let mut m = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
        for i in 0..40 {
            let attendu = (i % 5 != 0).then(|| std::format!("scelle-{i}").into_bytes());
            assert_eq!(m.lire(std::format!("cle/{i}").as_bytes()).unwrap(), attendu);
        }
        assert_eq!(m.lire(b"gros").unwrap().as_deref(), Some(&[0x5A; 20_000][..]));
        // Et le magasin sert encore.
        for i in 0..200u32 {
            m.ecrire(&[Op::Poser(b"apres", &i.to_le_bytes())], 5).unwrap();
        }
        assert_eq!(m.lire(b"apres").unwrap().as_deref(), Some(&199u32.to_le_bytes()[..]));
    }
    // Une coupure pendant l'effacement ne perd rien de vivant.
    let mut h = Hasard(77);
    for _ in 0..40 {
        let mut m = Magasin::formater(Disque::new(160), [6; 16], 0).unwrap();
        for i in 0..60u32 {
            m.ecrire(&[Op::Poser(std::format!("k/{}", i % 13).as_bytes(), &[i as u8; 900])], 0).unwrap();
        }
        let mut d = m.fermer();
        d.reste = Some(h.sous(200));
        let mut m = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
        let _ = m.effacer_passe(1);
        let d = m.fermer().couper(&mut h);
        let mut m = Magasin::ouvrir(d).unwrap();
        for k in 0..13u32 {
            let dernier = (0..60u32).filter(|i| i % 13 == k).max().unwrap();
            assert_eq!(m.lire(std::format!("k/{k}").as_bytes()).unwrap().as_deref(), Some(&[dernier as u8; 900][..]));
        }
    }
}

/// Un magasin copié tel quel sur un disque plus grand (une installation) s'ouvre, garde sa taille et continue ;
/// sur un plus petit, il est refusé.
#[test]
fn copie_sur_un_plus_grand() {
    let mut m = Magasin::formater(Disque::new(128), [3; 16], 1).unwrap();
    // Assez d'écritures pour faire tourner le journal.
    for i in 0..400u32 {
        m.ecrire(&[Op::Poser(std::format!("k{}", i % 7).as_bytes(), &[i as u8; 3000])], u64::from(i)).unwrap();
    }
    let d = m.fermer();
    let mut grand = Disque::new(512);
    for (k, b) in d.sur.iter().enumerate() {
        grand.sur[k] = *b;
        grand.vue[k] = *b;
    }
    let mut m = Magasin::ouvrir(grand).unwrap();
    assert_eq!(m.etat().blocs, 128);
    assert_eq!(m.lire(b"k3").unwrap().as_deref(), Some(&[(395 % 256) as u8; 3000][..]));
    for i in 400..800u32 {
        m.ecrire(&[Op::Poser(std::format!("k{}", i % 7).as_bytes(), &[i as u8; 3000])], u64::from(i)).unwrap();
    }
    let d = m.fermer();
    let mut m = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
    assert_eq!(m.lire(b"k0").unwrap().as_deref(), Some(&[(798 % 256) as u8; 3000][..]));
    // Sur un disque plus petit : refusé.
    let m = Magasin::formater(Disque::new(128), [3; 16], 1).unwrap();
    let d = m.fermer();
    let mut petit = Disque::new(64);
    for k in 0..64 {
        petit.sur[k] = d.sur[k];
        petit.vue[k] = d.sur[k];
    }
    assert_eq!(Magasin::ouvrir(petit).err(), Some(Erreur::Corrompu));
}

#[test]
fn pas_un_magasin_ni_abime() {
    let mut d = Disque::new(128);
    d.vue[0][0] = 1;
    assert_eq!(Magasin::ouvrir(d).err(), Some(Erreur::PasUnMagasin));
    let m = Magasin::formater(Disque::new(128), [1; 16], 0).unwrap();
    let mut d = m.fermer();
    d.vue[0][100] ^= 1;
    d.vue[1][100] ^= 1;
    assert_eq!(Magasin::ouvrir(d).err(), Some(Erreur::Corrompu));
    // Un seul entête abîmé : l'autre suffit.
    let m = Magasin::formater(Disque::new(128), [1; 16], 0).unwrap();
    let mut d = m.fermer();
    d.vue[1][100] ^= 1;
    assert!(Magasin::ouvrir(d).is_ok());
    assert_eq!(Magasin::formater(Disque::new(10), [1; 16], 0).err(), Some(Erreur::TropPetit));
}

#[test]
fn ancien_magasin_ignore() {
    // Un nouveau magasin formaté par-dessus un ancien ne voit rien de l'ancien.
    let mut m = Magasin::formater(Disque::new(128), [1; 16], 0).unwrap();
    for i in 0..20u8 {
        m.ecrire(&[Op::Poser(&[b'k', i], &[i; 100])], 0).unwrap();
    }
    let d = m.fermer();
    let m = Magasin::formater(Disque { vue: d.sur.clone(), ..d }, [2; 16], 0).unwrap();
    let d = m.fermer();
    let m = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
    assert!(m.cles(b"").is_empty());
}

#[test]
fn nettoyage_longue_duree() {
    let mut m = Magasin::formater(Disque::new(160), [3; 16], 0).unwrap();
    let mut h = Hasard(99);
    let mut modele = Etats::new();
    for n in 0..5000u64 {
        let k = h.sous(30) as usize;
        let c = std::format!("cle{k}").into_bytes();
        if h.sous(6) == 0 {
            m.ecrire(&[Op::Supprimer(&c)], n).unwrap();
            modele.remove(&c);
        } else {
            let v = (0..h.sous(800)).map(|i| (i + n) as u8).collect::<Vec<_>>();
            m.ecrire(&[Op::Poser(&c, &v)], n).unwrap();
            modele.insert(c, v);
        }
        assert!(m.etat().utilises <= 158);
    }
    let e = m.etat();
    assert!(e.nettoyages > 50, "{e:?}");
    let modele = Modele { cles: modele, instantanes: BTreeMap::new() };
    verifier(&mut m, &modele);
    let d = m.fermer();
    let mut m = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
    verifier(&mut m, &modele);
    // L'index ne garde pas les clés supprimées depuis longtemps.
    assert!(m.index.len() <= 31, "{}", m.index.len());
}

/// Le grand essai : opérations au hasard, coupures au hasard (au milieu des écritures, des nettoyages, des
/// entêtes), le magasin rouvert doit toujours être le modèle d'avant ou d'après l'opération coupée.
///
/// `reglage` : plancher et pas du nettoyage (petits : il se fait par morceaux, bien avant que la place manque).
fn coupures(graine: u64, blocs: usize, tours: usize, reglage: Option<(u64, u64)>) {
    let regler = |mut m: Magasin<Disque>| {
        if let Some((plancher, pas)) = reglage {
            (m.plancher, m.pas) = (plancher, pas);
        }
        m
    };
    let mut h = Hasard(graine);
    let mut m = regler(Magasin::formater(Disque::new(blocs), [5; 16], 0).unwrap());
    let mut nettoyages = 0;
    let mut modele = Modele { cles: Etats::new(), instantanes: BTreeMap::new() };
    let toutes: Vec<Vec<u8>> = (0..40).map(|k| std::format!("cle{k}").into_bytes()).collect();
    let mut coupures = 0;
    for n in 0..tours as u64 {
        // Parfois, la coupure arrivera pendant cette opération.
        let coupe = h.sous(8) == 0;
        if coupe {
            m.s.reste = Some(h.sous(30));
        }
        let avant = modele.clone();
        let mut apres = modele.clone();
        let choix = h.sous(100);
        let r = if choix < 80 {
            let k = 1 + h.sous(5) as usize;
            let mut ops_c: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
            for _ in 0..k {
                let i = h.sous(40) as usize;
                let v = if h.sous(5) == 0 { None } else { Some(valeur(&mut h, i, n)) };
                ops_c.push((toutes[i].clone(), v));
            }
            for (c, v) in &ops_c {
                match v {
                    Some(v) => apres.cles.insert(c.clone(), v.clone()),
                    None => apres.cles.remove(c),
                };
            }
            let ops: Vec<Op> = ops_c.iter().map(|(c, v)| match v {
                Some(v) => Op::Poser(c, v),
                None => Op::Supprimer(c),
            }).collect();
            m.ecrire(&ops, n).map(|_| ())
        } else if choix < 88 {
            let numero = m.etat().numero;
            apres.instantanes.insert(numero, modele.cles.clone());
            m.instantane("essai", n).map(|_| ())
        } else if choix < 96 {
            match modele.instantanes.keys().nth(h.sous(modele.instantanes.len() as u64) as usize).copied() {
                Some(s) => {
                    apres.instantanes.remove(&s);
                    m.supprimer_instantane(s, n)
                }
                None => Ok(()),
            }
        } else {
            match modele.instantanes.keys().nth(h.sous(modele.instantanes.len() as u64) as usize).copied() {
                Some(s) => {
                    apres.cles = modele.instantanes[&s].clone();
                    m.revenir(s, n).map(|_| ())
                }
                None => Ok(()),
            }
        };
        match r {
            Ok(()) => {
                modele = apres;
                if coupe {
                    // Pas de coupure finalement (l'opération a tenu dans les blocs restants) : on la fait quand même.
                    nettoyages += m.etat().nettoyages;
                    let d = m.fermer().couper(&mut h);
                    m = regler(Magasin::ouvrir(d).unwrap());
                    coupures += 1;
                    verifier(&mut m, &modele);
                }
            }
            Err(Erreur::Support) => {
                assert!(coupe);
                nettoyages += m.etat().nettoyages;
                let d = m.fermer().couper(&mut h);
                m = regler(Magasin::ouvrir(d).expect("le magasin doit s'ouvrir après une coupure"));
                coupures += 1;
                let vu = etat_du_magasin(&mut m, &toutes);
                if vu == apres {
                    modele = apres;
                } else {
                    assert_eq!(vu, avant, "ni avant ni après l'opération coupée (tour {n})");
                }
                verifier(&mut m, &modele);
            }
            Err(Erreur::TropGros) => m.s.reste = None,
            Err(Erreur::Plein) => {
                // Trop d'instantanés : on en retire (sans coupure).
                m.s.reste = None;
                if let Some(&s) = modele.instantanes.keys().next() {
                    m.supprimer_instantane(s, n).unwrap();
                    modele.instantanes.remove(&s);
                }
            }
            Err(e) => panic!("{e:?} au tour {n}"),
        }
    }
    assert!(coupures > tours / 60, "{coupures} coupures");
    // Le journal a fait plusieurs fois le tour, ou n'a pas eu besoin de grossir.
    match reglage {
        None => assert!(m.debut > 3 * m.l, "début {} pour {} blocs", m.debut, m.l),
        Some(_) => assert!(nettoyages > tours as u64 / 30, "{nettoyages} nettoyages"),
    }
}

#[test]
fn coupures_petit_disque() {
    for graine in 1..=6 {
        coupures(graine * 7919, 96, 1500, None);
    }
}

#[test]
fn coupures_grand_disque() {
    coupures(424242, 400, 3000, None);
}

/// Le nettoyage par petits pas, sur un disque où la place ne manque pas (et sur un où elle manque).
#[test]
fn coupures_par_petits_pas() {
    for (graine, blocs, plancher, pas) in [(1, 3000, 30, 1), (2, 3000, 60, 4), (3, 3000, 10, 20), (4, 120, 20, 2), (5, 200, 40, 3)] {
        coupures(graine * 6151, blocs, 1500, Some((plancher, pas)));
    }
}

/// Sur un grand disque, le journal reste à la mesure de ce qui est vivant, et chaque écriture reste courte.
#[test]
fn journal_court_sur_un_grand_disque() {
    let mut m = Magasin::formater(Disque::new(20_000), [3; 16], 0).unwrap();
    (m.plancher, m.pas) = (100, 8);
    let mut h = Hasard(5);
    let mut modele = Etats::new();
    // De quoi garder environ 300 blocs vivants, dont beaucoup de petites valeurs jamais réécrites.
    for k in 0..2000u32 {
        let (c, v) = (std::format!("fixe{k}").into_bytes(), std::vec![k as u8; 200]);
        m.ecrire(&[Op::Poser(&c, &v)], 0).unwrap();
        modele.insert(c, v);
    }
    let mut plus_long = 0;
    let mut plus_gros_pas = 0;
    for n in 0..12_000u64 {
        let c = std::format!("mobile{}", h.sous(60)).into_bytes();
        let v = std::vec![n as u8; h.sous(9000) as usize];
        let avant = m.s.ecrits;
        m.ecrire(&[Op::Poser(&c, &v)], n).unwrap();
        plus_gros_pas = plus_gros_pas.max(m.s.ecrits - avant);
        modele.insert(c, v);
        if n > 3000 {
            plus_long = plus_long.max(m.etat().utilises);
        }
    }
    let vivant = m.vivant();
    assert!(vivant > 150 && plus_long < 3 * vivant, "journal {plus_long} pour {vivant} vivants");
    assert!(plus_gros_pas < 40, "{plus_gros_pas} blocs en une écriture");
    let modele = Modele { cles: modele, instantanes: BTreeMap::new() };
    verifier(&mut m, &modele);
    let d = m.fermer();
    verifier(&mut Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap(), &modele);
}

/// Un magasin plein le dit (sans tourner en rond), et redevient utilisable quand on supprime.
#[test]
fn plein_puis_vide() {
    for pas in [2, 1024] {
        let mut m = Magasin::formater(Disque::new(130), [3; 16], 0).unwrap();
        m.pas = pas;
        let mut n = 0u32;
        while m.ecrire(&[Op::Poser(std::format!("k{n}").as_bytes(), &[n as u8; 4000])], 0).is_ok() {
            n += 1;
            assert!(n < 130);
        }
        assert!(n > 100, "{n}");
        assert_eq!(m.ecrire(&[Op::Poser(b"x", &[1; 4000])], 0), Err(Erreur::Plein));
        m.supprimer_beaucoup(n / 2);
        for i in 0..200u32 {
            m.ecrire(&[Op::Poser(b"encore", &[i as u8; 4000])], 0).unwrap();
        }
        assert_eq!(m.lire(std::format!("k{}", n - 1).as_bytes()).unwrap().as_deref(), Some(&[(n - 1) as u8; 4000][..]));
    }
}

impl Magasin<Disque> {
    fn supprimer_beaucoup(&mut self, n: u32) {
        let cles: Vec<Vec<u8>> = (0..n).map(|k| std::format!("k{k}").into_bytes()).collect();
        let ops: Vec<Op> = cles.iter().map(|c| Op::Supprimer(c)).collect();
        // Plein : la place gardée sert à supprimer.
        self.ecrire_ops(&ops, 0, true).unwrap();
    }
}

/// La copie d'une installation : tout y est (instantanés compris), sur un disque plus grand, pareil ou plus petit.
#[test]
fn copier_en_changeant_de_taille() {
    let mut h = Hasard(31);
    let mut m = Magasin::formater(Disque::new(300), [8; 16], 77).unwrap();
    let mut modele = Modele { cles: Etats::new(), instantanes: BTreeMap::new() };
    for n in 0..900u64 {
        let k = h.sous(25) as usize;
        let (c, v) = (std::format!("cle{k}").into_bytes(), valeur(&mut h, k, n));
        m.ecrire(&[Op::Poser(&c, &v)], n).unwrap();
        modele.cles.insert(c, v);
        if n == 850 || n == 880 {
            modele.instantanes.insert(m.instantane("garde", n).unwrap(), modele.cles.clone());
        }
    }
    verifier(&mut m, &modele);
    for blocs in [5000, 300, 290] {
        let mut d = Disque::new(blocs);
        let ecrits = m.copier(&mut d, [9; 16]).unwrap();
        assert!(ecrits <= m.etat().utilises + 2);
        let mut c = Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap();
        assert_eq!((c.etat().blocs, c.etat().numero, c.date_creation(), c.identifiant()), (blocs as u64, m.etat().numero, 77, [9; 16]));
        verifier(&mut c, &modele);
        // La copie vit sa vie.
        let mut suite = modele.clone();
        for n in 0..600u64 {
            let k = h.sous(25) as usize;
            let (cle, v) = (std::format!("cle{k}").into_bytes(), valeur(&mut h, k, n));
            match c.ecrire(&[Op::Poser(&cle, &v)], n) {
                Ok(_) => drop(suite.cles.insert(cle, v)),
                Err(e) => assert_eq!((e, blocs < 1000), (Erreur::Plein, true)),
            }
        }
        verifier(&mut c, &suite);
        let d = c.fermer();
        verifier(&mut Magasin::ouvrir(Disque { vue: d.sur.clone(), ..d }).unwrap(), &suite);
    }
    // L'original n'a pas bougé ; trop petit : refusé avant d'écrire.
    verifier(&mut m, &modele);
    let mut d = Disque::new(70);
    assert_eq!((m.copier(&mut d, [9; 16]), d.ecrits), (Err(Erreur::TropPetit), 0));
}

/// Une liste de clés lue d'un coup donne les mêmes valeurs qu'une par une, en bien moins de lectures ; un bloc
/// illisible ne fait perdre que les valeurs qui y sont.
#[test]
fn lire_une_liste() {
    let mut h = Hasard(8);
    let mut m = Magasin::formater(Disque::new(700), [8; 16], 0).unwrap();
    let mut modele = Etats::new();
    // Assez pour que le journal fasse le tour.
    for n in 0..2500u64 {
        let k = h.sous(300) as usize;
        let c = std::format!("cle{k}").into_bytes();
        if h.sous(9) == 0 {
            m.ecrire(&[Op::Supprimer(&c)], n).unwrap();
            modele.remove(&c);
        } else {
            let v = valeur(&mut h, k, n);
            m.ecrire(&[Op::Poser(&c, &v)], n).unwrap();
            modele.insert(c, v);
        }
    }
    assert!(m.fin > m.l, "le journal n'a pas fait le tour");
    let toutes: Vec<Vec<u8>> = (0..310).map(|k| std::format!("cle{k}").into_bytes()).collect();
    let mut lire = |m: &mut Magasin<Disque>| {
        let mut vu = Etats::new();
        let n = m.lire_liste(toutes.iter().map(Vec::as_slice), &mut |c, v| assert!(vu.insert(c.to_vec(), v.to_vec()).is_none()));
        assert_eq!(n, vu.len());
        vu
    };
    m.s.lectures = 0;
    assert_eq!(lire(&mut m), modele);
    assert!(m.s.lectures * 10 < modele.len() as u64, "{} lectures", m.s.lectures);
    // Le bloc d'une valeur abîmé.
    let lieu = m.index[modele.iter().find(|(_, v)| v.len() > 10).unwrap().0].versions.last().unwrap().lieu;
    m.s.abime = Some(m.reel(lieu.v + u64::from(lieu.octet) / BLOC as u64));
    let vu = lire(&mut m);
    assert!(vu.len() < modele.len() && vu.len() > modele.len() - 30, "{} sur {}", vu.len(), modele.len());
    assert!(vu.iter().all(|(c, v)| modele[c] == *v));
}

/// Une nouvelle copie du même monde par-dessus une ancienne, plus avancée : rien de l'ancienne ne revient.
#[test]
fn recopier_par_dessus_une_ancienne_copie() {
    let mut m = Magasin::formater(Disque::new(128), [8; 16], 0).unwrap();
    m.ecrire(&[Op::Poser(b"a", b"cle USB")], 0).unwrap();
    let mut d = Disque::new(1000);
    m.copier(&mut d, [1; 16]).unwrap();
    let mut c = Magasin::ouvrir(d).unwrap();
    for i in 0..50u8 {
        c.ecrire(&[Op::Poser(b"a", &[i])], 0).unwrap();
    }
    let mut d = c.fermer();
    m.copier(&mut d, [2; 16]).unwrap();
    let mut c = Magasin::ouvrir(d).unwrap();
    assert_eq!((c.lire(b"a").unwrap().as_deref(), c.etat().numero), (Some(&b"cle USB"[..]), 1));
}

/// Une copie coupée n'importe où : pas un magasin, ou la copie entière.
#[test]
fn copie_coupee() {
    let mut h = Hasard(12);
    let mut m = Magasin::formater(Disque::new(200), [8; 16], 0).unwrap();
    for i in 0..60u32 {
        m.ecrire(&[Op::Poser(std::format!("k{}", i % 20).as_bytes(), &[i as u8; 5000])], 0).unwrap();
    }
    let total = m.etat().utilises + 6;
    let (mut entieres, mut rien) = (0, 0);
    for reste in 0..total {
        // Sur un disque où une ancienne copie traîne.
        let mut d = Disque::new(400);
        m.copier(&mut d, [1; 16]).unwrap();
        d.reste = Some(reste);
        let fini = m.copier(&mut d, [2; 16]).is_ok();
        match Magasin::ouvrir(d.couper(&mut h)) {
            Ok(mut c) => {
                assert_eq!(c.cles(b"").len(), 20);
                assert_eq!(c.lire(b"k19").unwrap().as_deref(), Some(&[59u8; 5000][..]));
                entieres += 1;
            }
            Err(e) => {
                assert!(!fini && matches!(e, Erreur::PasUnMagasin | Erreur::Corrompu), "{e:?}");
                rien += 1;
            }
        }
    }
    assert!(entieres > 0 && rien > total as u32 / 2, "{entieres} {rien}");
}

/// Effacer le passé ne parcourt pas un disque immense où le journal n'est jamais allé.
#[test]
fn effacer_sur_un_grand_disque() {
    let blocs = TRAINE as usize + 20_000;
    let mut m = Magasin::formater(Disque::new(blocs), [8; 16], 0).unwrap();
    m.ecrire(&[Op::Poser(b"a", b"SECRET-EN-CLAIR")], 0).unwrap();
    m.ecrire(&[Op::Poser(b"a", b"scelle")], 0).unwrap();
    let n = m.effacer_passe(0).unwrap();
    assert!(n > TRAINE && n < TRAINE + 100, "{n}");
    let d = m.fermer();
    assert!(!d.sur[..100].iter().any(|b| b.windows(15).any(|w| w == b"SECRET-EN-CLAIR")));
}

/// Essaie toutes les graines, sur six cœurs.
fn toutes_les_graines(n: u64, essai: impl Fn(u64) + Sync) {
    let suivante = std::sync::atomic::AtomicU64::new(1);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                loop {
                    let graine = suivante.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if graine > n {
                        break;
                    }
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| essai(graine))).is_err() {
                        panic!("graine {graine}");
                    }
                }
            });
        }
    });
}

/// Longue chasse aux cas rares (`cargo test -- --ignored`).
#[test]
#[ignore]
fn coupures_nombreuses() {
    toutes_les_graines(300, |graine| coupures(graine * 104729 + 17, 64 + (graine as usize % 5) * 60, 1500, None));
}

#[test]
#[ignore]
fn coupures_nombreuses_par_petits_pas() {
    toutes_les_graines(300, |graine| {
        let blocs = [100, 180, 400, 2000][graine as usize % 4];
        coupures(graine * 86969 + 5, blocs, 1500, Some((10 + graine % 90, 1 + graine % 13)));
    });
}
