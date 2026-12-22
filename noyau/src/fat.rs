//! Volumes FAT32 en lecture et écriture : fichiers et dossiers, noms longs (VFAT), dates.
//!
//! Ordre d'écriture prudent contre une coupure de courant (repris de la version 1) : les nouvelles données vont
//! dans des clusters libres, puis la table FAT (toutes ses copies), puis l'entrée du dossier qui bascule vers les
//! nouvelles données ; l'ancienne chaîne n'est libérée qu'ensuite. Une coupure laisse l'ancien fichier ou le
//! nouveau, au pire des clusters perdus. Le cache du disque est vidé entre ces étapes.
//!
//! Chemins : « /DOSSIER/fichier.txt » (ou avec des « \ »), sans tenir compte des majuscules.
//!
//! Un volume sur un vrai disque garde en mémoire les dossiers et les fichiers lus (les programmes et leurs
//! bibliothèques, relus à chaque lancement) ; toute écriture sur le volume l'oublie.

extern crate alloc;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use crate::disques::{self, Disque};
use crate::rtc;
use crate::taches::Exclusif;
use crate::verrou::Verrou;

const LIBRE: u8 = 0xE5;
const ATTR_CACHE: u8 = 0x02;
const ATTR_SYSTEME: u8 = 0x04;
const ATTR_VOLUME: u8 = 0x08;
const ATTR_DOSSIER: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_NOM_LONG: u8 = 0x0F;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erreur {
    Introuvable,
    Existe,
    PasUnDossier,
    EstUnDossier,
    NomInvalide,
    Plein,
    DossierNonVide,
    Abime,
    Disque(disques::Erreur),
}

impl From<disques::Erreur> for Erreur {
    fn from(e: disques::Erreur) -> Erreur {
        Erreur::Disque(e)
    }
}

type R<T> = Result<T, Erreur>;

/// Une entrée de dossier.
#[derive(Clone, Debug)]
pub struct Entree {
    pub nom: String,
    pub dossier: bool,
    pub taille: u32,
    pub cluster: u32,
    pub attributs: u8,
    /// Dernière écriture, au format FAT (date, heure).
    pub modifie: (u16, u16),
    /// Emplacements (secteur, décalage) de l'entrée : noms longs puis entrée courte (la dernière).
    places: Vec<(u64, usize)>,
    court: [u8; 11],
}

#[derive(Clone, Copy)]
struct Geometrie {
    ts: u64,
    spc: u64,
    debut_fat: u64,
    secteurs_fat: u64,
    nb_fats: u64,
    debut_donnees: u64,
    racine: u32,
    /// Dernier numéro de cluster valide.
    max: u32,
    fsinfo: u64,
}

struct Etat {
    fat: BTreeMap<u64, Vec<u8>>,
    sales: BTreeSet<u64>,
    libres: u32,
    prochain: u32,
    fsinfo_valide: bool,
}

pub struct Volume {
    pub disque: Arc<Disque>,
    pub nom: String,
    g: Geometrie,
    etat: Exclusif<Etat>,
    /// Pris seulement sous `etat` (lectures et écritures du volume s'y suivent une à une).
    cache: Exclusif<Cache>,
}

/// Ce qui a été lu sur le volume : dossiers (par leur premier cluster) et fichiers entiers (de même, avec leur
/// taille), les moins récemment lus oubliés d'abord.
struct Cache {
    actif: bool,
    dossiers: BTreeMap<u32, Arc<Vec<Entree>>>,
    fichiers: BTreeMap<u32, Fichier>,
    octets: usize,
    max: usize,
    horloge: u64,
}

struct Fichier {
    donnees: Vec<u8>,
    vu: u64,
}

/// Dossiers gardés au plus (au-delà, tout est oublié).
const DOSSIERS_MAX: usize = 512;

impl Cache {
    fn oublier(&mut self) {
        self.dossiers.clear();
        self.fichiers.clear();
        self.octets = 0;
    }

    fn fichier(&mut self, cluster: u32, taille: usize) -> Option<Vec<u8>> {
        self.horloge += 1;
        let h = self.horloge;
        let f = self.fichiers.get_mut(&cluster).filter(|f| f.donnees.len() == taille)?;
        f.vu = h;
        Some(f.donnees.clone())
    }

    fn garder(&mut self, cluster: u32, donnees: &[u8]) {
        if !self.actif || donnees.len() > self.max / 4 {
            return;
        }
        if let Some(ancien) = self.fichiers.remove(&cluster) {
            self.octets -= ancien.donnees.len();
        }
        while self.octets + donnees.len() > self.max {
            let Some((&c, _)) = self.fichiers.iter().min_by_key(|(_, f)| f.vu) else { break };
            self.octets -= self.fichiers.remove(&c).unwrap().donnees.len();
        }
        self.horloge += 1;
        self.octets += donnees.len();
        self.fichiers.insert(cluster, Fichier { donnees: donnees.to_vec(), vu: self.horloge });
    }
}

static VOLUMES: Verrou<Vec<Arc<Volume>>> = Verrou::new(Vec::new());

/// Oublie les volumes d'un disque parti (ou de ses partitions).
pub fn oublier(disque: u32) {
    VOLUMES.prendre().retain(|v| !(v.disque.numero == disque || v.disque.partition.is_some_and(|p| p.0 == disque)));
}

fn u16_(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Monte le volume FAT32 d'une partition (ou d'un disque sans table), s'il y en a un.
pub fn monter(disque: &Arc<Disque>) -> Option<Arc<Volume>> {
    let v = monter_seul(disque)?;
    VOLUMES.prendre().push(v.clone());
    Some(v)
}

/// De même, sans l'inscrire parmi les volumes du système : il disparaît avec celui qui le tient.
pub fn monter_seul(disque: &Arc<Disque>) -> Option<Arc<Volume>> {
    let ts = disque.taille_secteur as usize;
    let mut s = vec![0u8; ts];
    disque.lire(0, &mut s).ok()?;
    if s[510] != 0x55 || s[511] != 0xAA || u16_(&s, 11) as usize != ts {
        return None;
    }
    let spc = u64::from(s[13]);
    let reserves = u64::from(u16_(&s, 14));
    let nb_fats = u64::from(s[16]);
    let secteurs_fat = u64::from(u32_(&s, 36));
    let total = if u16_(&s, 19) != 0 { u64::from(u16_(&s, 19)) } else { u64::from(u32_(&s, 32)) };
    if !spc.is_power_of_two() || reserves == 0 || !(1..=4).contains(&nb_fats) || u16_(&s, 17) != 0 || u16_(&s, 22) != 0 || secteurs_fat == 0 {
        return None;
    }
    let debut_donnees = reserves + nb_fats * secteurs_fat;
    if total <= debut_donnees || total > disque.secteurs {
        return None;
    }
    let clusters = (total - debut_donnees) / spc;
    let max_table = secteurs_fat * ts as u64 / 4;
    let max = (clusters + 1).min(max_table - 1).min(0x0FFF_FFF6) as u32;
    let racine = u32_(&s, 44);
    if racine < 2 || racine > max {
        return None;
    }
    let g = Geometrie {
        ts: ts as u64,
        spc,
        debut_fat: reserves,
        secteurs_fat,
        nb_fats,
        debut_donnees,
        racine,
        max,
        fsinfo: u64::from(u16_(&s, 48)),
    };
    let etiquette = nom_court(&s[71..82]);
    // FSInfo : clusters libres et prochain libre, s'il est valide.
    let mut etat = Etat { fat: BTreeMap::new(), sales: BTreeSet::new(), libres: u32::MAX, prochain: 2, fsinfo_valide: false };
    if g.fsinfo != 0 && g.fsinfo < reserves {
        let mut f = vec![0u8; ts];
        if disque.lire(g.fsinfo, &mut f).is_ok() && u32_(&f, 0) == 0x4161_5252 && u32_(&f, 484) == 0x6141_7272 {
            etat.fsinfo_valide = true;
            let libres = u32_(&f, 488);
            if libres <= max {
                etat.libres = libres;
            }
            let prochain = u32_(&f, 492);
            if (2..=max).contains(&prochain) {
                etat.prochain = prochain;
            }
        }
    }
    // Un disque en mémoire n'a pas besoin d'être gardé une deuxième fois.
    let (_, total) = crate::memoire::bilan();
    let cache = Cache {
        actif: disque.genre != "mémoire",
        dossiers: BTreeMap::new(),
        fichiers: BTreeMap::new(),
        octets: 0,
        max: ((total * crate::memoire::PAGE / 32) as usize).min(32 << 20),
        horloge: 0,
    };
    let mut v = Volume { disque: disque.clone(), nom: String::new(), g, etat: Exclusif::new(etat), cache: Exclusif::new(cache) };
    // Étiquette : celle de la racine (à jour), sinon celle du secteur de démarrage.
    let nom = v.etiquette_racine().unwrap_or(etiquette);
    v.nom = if nom.is_empty() || nom == "NO NAME" { String::from("SANS NOM") } else { nom };
    Some(Arc::new(v))
}

/// Nom d'une entrée courte (8 + 3), avec les indications de minuscules de Windows NT (octet 12).
fn nom_court(b: &[u8]) -> String {
    nom_court_casse(b, 0)
}

fn nom_court_casse(b: &[u8], casse: u8) -> String {
    let mut s = String::new();
    let morceau = |s: &mut String, octets: &[u8], minuscules: bool| {
        let fin = octets.iter().rposition(|&o| o != b' ').map_or(0, |p| p + 1);
        for &o in &octets[..fin] {
            // Octets au-delà de l'ASCII : page de code inconnue, latin-1 par défaut.
            let c = o as char;
            s.push(if minuscules { c.to_ascii_lowercase() } else { c });
        }
    };
    let mut base = [0u8; 8];
    base.copy_from_slice(&b[..8]);
    if base[0] == 0x05 {
        base[0] = 0xE5;
    }
    morceau(&mut s, &base, casse & 0x08 != 0);
    if b.len() >= 11 && b[8..11].iter().any(|&o| o != b' ') {
        s.push('.');
        morceau(&mut s, &b[8..11], casse & 0x10 != 0);
    }
    s
}

fn somme_courte(court: &[u8]) -> u8 {
    court.iter().fold(0u8, |s, &o| ((s & 1) << 7).wrapping_add(s >> 1).wrapping_add(o))
}

fn egaux(a: &str, b: &str) -> bool {
    let mut x = a.chars().flat_map(char::to_lowercase);
    let mut y = b.chars().flat_map(char::to_lowercase);
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) if p == q => {}
            _ => return false,
        }
    }
}

fn composants(chemin: &str) -> impl Iterator<Item = &str> {
    chemin.split(['/', '\\']).filter(|c| !c.is_empty())
}

/// Date et heure au format FAT (date, heure).
pub fn maintenant_fat() -> (u16, u16) {
    match rtc::maintenant() {
        Some(d) if d.annee >= 1980 => (
            (((d.annee - 1980) << 9) | (d.mois << 5) | d.jour) as u16,
            ((d.heure << 11) | (d.minute << 5) | (d.seconde / 2)) as u16,
        ),
        _ => ((((2026 - 1980) << 9) | (1 << 5) | 1) as u16, 0),
    }
}

impl Volume {
    // --- Secteurs et clusters ---

    fn lba(&self, cluster: u32) -> u64 {
        self.g.debut_donnees + u64::from(cluster - 2) * self.g.spc
    }

    pub fn octets_cluster(&self) -> usize {
        (self.g.ts * self.g.spc) as usize
    }

    fn lire_cluster(&self, c: u32, b: &mut [u8]) -> R<()> {
        self.disque.lire(self.lba(c), b)?;
        Ok(())
    }

    fn ecrire_cluster(&self, c: u32, b: &[u8]) -> R<()> {
        self.ecrire_disque(self.lba(c), b)
    }

    /// Toute écriture sur le volume passe par ici : ce qui en était gardé est oublié.
    fn ecrire_disque(&self, lba: u64, b: &[u8]) -> R<()> {
        self.cache.prendre().oublier();
        self.disque.ecrire(lba, b)?;
        Ok(())
    }

    // --- Table FAT ---

    fn secteur_fat<'a>(&self, e: &'a mut Etat, n: u64) -> R<&'a mut Vec<u8>> {
        if !e.fat.contains_key(&n) {
            if e.fat.len() >= 256 && e.sales.is_empty() {
                e.fat.clear();
            }
            let mut s = vec![0u8; self.g.ts as usize];
            self.disque.lire(self.g.debut_fat + n, &mut s)?;
            e.fat.insert(n, s);
        }
        Ok(e.fat.get_mut(&n).unwrap())
    }

    fn fat(&self, e: &mut Etat, c: u32) -> R<u32> {
        let o = u64::from(c) * 4;
        let s = self.secteur_fat(e, o / self.g.ts)?;
        Ok(u32_(s, (o % self.g.ts) as usize) & 0x0FFF_FFFF)
    }

    fn poser_fat(&self, e: &mut Etat, c: u32, v: u32) -> R<()> {
        let o = u64::from(c) * 4;
        let n = o / self.g.ts;
        let s = self.secteur_fat(e, n)?;
        let i = (o % self.g.ts) as usize;
        let ancien = u32_(s, i);
        s[i..i + 4].copy_from_slice(&((ancien & 0xF000_0000) | (v & 0x0FFF_FFFF)).to_le_bytes());
        e.sales.insert(n);
        Ok(())
    }

    /// Écrit les secteurs modifiés de la table dans chacune de ses copies, puis FSInfo.
    fn vider_fat(&self, e: &mut Etat) -> R<()> {
        for n in core::mem::take(&mut e.sales) {
            let s = &e.fat[&n];
            for k in 0..self.g.nb_fats {
                self.ecrire_disque(self.g.debut_fat + k * self.g.secteurs_fat + n, s)?;
            }
        }
        if e.fsinfo_valide {
            let mut f = vec![0u8; self.g.ts as usize];
            self.disque.lire(self.g.fsinfo, &mut f)?;
            f[488..492].copy_from_slice(&e.libres.to_le_bytes());
            f[492..496].copy_from_slice(&e.prochain.to_le_bytes());
            self.ecrire_disque(self.g.fsinfo, &f)?;
        }
        self.disque.vider()?;
        Ok(())
    }

    fn chaine(&self, e: &mut Etat, premier: u32) -> R<Vec<u32>> {
        let mut v = Vec::new();
        let mut c = premier;
        while (2..=self.g.max).contains(&c) {
            if v.len() as u32 > self.g.max {
                return Err(Erreur::Abime); // boucle dans la table
            }
            v.push(c);
            c = self.fat(e, c)?;
        }
        Ok(v)
    }

    /// Un cluster libre, marqué fin de chaîne.
    fn allouer(&self, e: &mut Etat) -> R<u32> {
        let debut = e.prochain.clamp(2, self.g.max);
        let mut c = debut;
        loop {
            if self.fat(e, c)? == 0 {
                self.poser_fat(e, c, 0x0FFF_FFFF)?;
                e.prochain = if c >= self.g.max { 2 } else { c + 1 };
                if e.libres != u32::MAX {
                    e.libres = e.libres.saturating_sub(1);
                }
                return Ok(c);
            }
            c = if c >= self.g.max { 2 } else { c + 1 };
            if c == debut {
                return Err(Erreur::Plein);
            }
        }
    }

    fn liberer_chaine(&self, e: &mut Etat, premier: u32) -> R<()> {
        for c in self.chaine(e, premier)? {
            self.poser_fat(e, c, 0)?;
            self.cache.prendre().oublier();
            self.disque.oublier(self.lba(c), self.g.spc);
            if e.libres != u32::MAX {
                e.libres += 1;
            }
        }
        Ok(())
    }

    /// Une chaîne de `n` clusters (au moins un), contenant `donnees` (le reste à zéro). Les clusters qui se
    /// suivent sur le disque sont écrits d'un coup.
    fn ecrire_chaine(&self, e: &mut Etat, donnees: &[u8], n: usize) -> R<u32> {
        let cs = self.octets_cluster();
        let mut chaine: Vec<u32> = Vec::with_capacity(n.max(1));
        for _ in 0..n.max(1) {
            match self.allouer(e) {
                Ok(c) => {
                    if let Some(&p) = chaine.last() {
                        self.poser_fat(e, p, c)?;
                    }
                    chaine.push(c);
                }
                Err(err) => {
                    if let Some(&premier) = chaine.first() {
                        self.liberer_chaine(e, premier)?;
                    }
                    return Err(err);
                }
            }
        }
        let premier = chaine[0];
        let mut i = 0;
        let mut tampon = Vec::new();
        while i < chaine.len() {
            let mut k = 1;
            while i + k < chaine.len() && chaine[i + k] == chaine[i + k - 1] + 1 && k < 64 {
                k += 1;
            }
            let debut = (i * cs).min(donnees.len());
            let fin = ((i + k) * cs).min(donnees.len());
            tampon.clear();
            tampon.extend_from_slice(&donnees[debut..fin]);
            tampon.resize(k * cs, 0);
            if let Err(err) = self.ecrire_disque(self.lba(chaine[i]), &tampon) {
                self.liberer_chaine(e, premier)?;
                return Err(err.into());
            }
            i += k;
        }
        Ok(premier)
    }

    // --- Dossiers ---

    /// Toutes les entrées d'un dossier (y compris « . » et « .. », sans l'étiquette du volume).
    fn entrees(&self, e: &mut Etat, cluster: u32) -> R<Arc<Vec<Entree>>> {
        if !self.disque.retire()
            && let Some(l) = self.cache.prendre().dossiers.get(&cluster)
        {
            return Ok(l.clone());
        }
        let l = Arc::new(self.entrees_du_disque(e, cluster)?);
        let mut c = self.cache.prendre();
        if c.actif {
            if c.dossiers.len() >= DOSSIERS_MAX {
                c.dossiers.clear();
            }
            c.dossiers.insert(cluster, l.clone());
        }
        Ok(l)
    }

    fn entrees_du_disque(&self, e: &mut Etat, cluster: u32) -> R<Vec<Entree>> {
        let cs = self.octets_cluster();
        let mut tampon = vec![0u8; cs];
        let mut liste = Vec::new();
        let mut long: Vec<u16> = Vec::new();
        let mut places: Vec<(u64, usize)> = Vec::new();
        let mut somme = 0u8;
        let mut attendu = 0u8;
        for c in self.chaine(e, cluster)? {
            self.lire_cluster(c, &mut tampon)?;
            for k in 0..cs / 32 {
                let d = &tampon[k * 32..(k + 1) * 32];
                let place = (self.lba(c) + (k * 32) as u64 / self.g.ts, (k * 32) % self.g.ts as usize);
                if d[0] == 0 {
                    return Ok(liste);
                }
                if d[0] == LIBRE {
                    long.clear();
                    places.clear();
                    continue;
                }
                if d[11] & 0x3F == ATTR_NOM_LONG {
                    let ordre = d[0] & 0x3F;
                    if d[0] & 0x40 != 0 {
                        long = vec![0xFFFF; 13 * usize::from(ordre)];
                        places.clear();
                        somme = d[13];
                        attendu = ordre;
                    }
                    if ordre == 0 || ordre != attendu || d[13] != somme || long.is_empty() {
                        long.clear();
                        places.clear();
                        continue;
                    }
                    let base = 13 * usize::from(ordre - 1);
                    for (i, o) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() {
                        long[base + i] = u16_(d, *o);
                    }
                    attendu -= 1;
                    places.push(place);
                    continue;
                }
                if d[11] & ATTR_VOLUME != 0 {
                    long.clear();
                    places.clear();
                    continue;
                }
                let court: [u8; 11] = d[..11].try_into().unwrap();
                let nom = if !long.is_empty() && attendu == 0 && somme_courte(&court) == somme {
                    let fin = long.iter().position(|&u| u == 0 || u == 0xFFFF).unwrap_or(long.len());
                    String::from_utf16_lossy(&long[..fin])
                } else {
                    places.clear();
                    nom_court_casse(&court, d[12])
                };
                places.push(place);
                liste.push(Entree {
                    nom,
                    dossier: d[11] & ATTR_DOSSIER != 0,
                    taille: u32_(d, 28),
                    cluster: (u32::from(u16_(d, 20)) << 16) | u32::from(u16_(d, 26)),
                    attributs: d[11],
                    modifie: (u16_(d, 24), u16_(d, 22)),
                    places: core::mem::take(&mut places),
                    court,
                });
                long.clear();
            }
        }
        Ok(liste)
    }

    fn etiquette_racine(&self) -> Option<String> {
        let mut e = self.etat.prendre();
        let cs = self.octets_cluster();
        let mut t = vec![0u8; cs];
        let premier = self.chaine(&mut e, self.g.racine).ok()?.first().copied()?;
        self.lire_cluster(premier, &mut t).ok()?;
        for k in 0..cs / 32 {
            let d = &t[k * 32..(k + 1) * 32];
            if d[0] == 0 {
                break;
            }
            if d[0] != LIBRE && d[11] & 0x3F != ATTR_NOM_LONG && d[11] & ATTR_VOLUME != 0 {
                return Some(nom_court(&d[..11]));
            }
        }
        None
    }

    /// Cluster du dossier désigné par `chemin` (la racine pour « / »).
    fn dossier(&self, e: &mut Etat, chemin: &str) -> R<u32> {
        let mut c = self.g.racine;
        for nom in composants(chemin) {
            let entree = self.entrees(e, c)?.iter().find(|x| egaux(&x.nom, nom)).cloned().ok_or(Erreur::Introuvable)?;
            if !entree.dossier {
                return Err(Erreur::PasUnDossier);
            }
            c = if entree.cluster == 0 { self.g.racine } else { entree.cluster };
        }
        Ok(c)
    }

    /// (dossier parent, nom du dernier composant).
    fn parent<'a>(&self, e: &mut Etat, chemin: &'a str) -> R<(u32, &'a str)> {
        let nom = composants(chemin).last().ok_or(Erreur::NomInvalide)?;
        let fin = chemin.rfind(nom).unwrap_or(0);
        Ok((self.dossier(e, &chemin[..fin])?, nom))
    }

    fn chercher(&self, e: &mut Etat, dossier: u32, nom: &str) -> R<Option<Entree>> {
        Ok(self.entrees(e, dossier)?.iter().find(|x| x.nom != "." && x.nom != ".." && (egaux(&x.nom, nom) || egaux(&nom_court(&x.court), nom))).cloned())
    }

    fn ecrire_place(&self, place: (u64, usize), donnees: &[u8; 32]) -> R<()> {
        let mut s = vec![0u8; self.g.ts as usize];
        self.disque.lire(place.0, &mut s)?;
        s[place.1..place.1 + 32].copy_from_slice(donnees);
        self.ecrire_disque(place.0, &s)
    }

    fn lire_place(&self, place: (u64, usize)) -> R<[u8; 32]> {
        let mut s = vec![0u8; self.g.ts as usize];
        self.disque.lire(place.0, &mut s)?;
        Ok(s[place.1..place.1 + 32].try_into().unwrap())
    }

    /// `n` emplacements libres qui se suivent dans le dossier (qui grandit d'un cluster s'il le faut).
    fn places_libres(&self, e: &mut Etat, dossier: u32, n: usize) -> R<Vec<(u64, usize)>> {
        let cs = self.octets_cluster();
        let mut t = vec![0u8; cs];
        let mut suite: Vec<(u64, usize)> = Vec::new();
        let chaine = self.chaine(e, dossier)?;
        for &c in &chaine {
            self.lire_cluster(c, &mut t)?;
            for k in 0..cs / 32 {
                let place = (self.lba(c) + (k * 32) as u64 / self.g.ts, (k * 32) % self.g.ts as usize);
                if t[k * 32] == 0 || t[k * 32] == LIBRE {
                    suite.push(place);
                    if suite.len() == n {
                        return Ok(suite);
                    }
                } else {
                    suite.clear();
                }
            }
        }
        // Le dossier grandit : de nouveaux clusters vides au bout de la chaîne.
        let mut dernier = *chaine.last().ok_or(Erreur::Abime)?;
        while suite.len() < n {
            let c = self.allouer(e)?;
            t.fill(0);
            self.ecrire_cluster(c, &t)?;
            self.poser_fat(e, dernier, c)?;
            dernier = c;
            for k in 0..cs / 32 {
                suite.push((self.lba(c) + (k * 32) as u64 / self.g.ts, (k * 32) % self.g.ts as usize));
                if suite.len() == n {
                    break;
                }
            }
        }
        self.vider_fat(e)?;
        Ok(suite)
    }

    /// Crée l'entrée `nom` dans `dossier` (noms longs au besoin).
    fn creer_entree(&self, e: &mut Etat, dossier: u32, nom: &str, attributs: u8, cluster: u32, taille: u32) -> R<()> {
        let (court, casse, long) = self.nom_pour(e, dossier, nom)?;
        let utf16: Vec<u16> = nom.encode_utf16().collect();
        let nb_longs = if long { utf16.len().div_ceil(13) } else { 0 };
        let places = self.places_libres(e, dossier, nb_longs + 1)?;
        let somme = somme_courte(&court);
        for i in 0..nb_longs {
            let ordre = (nb_longs - i) as u8;
            let mut d = [0u8; 32];
            d[0] = ordre | if i == 0 { 0x40 } else { 0 };
            d[11] = ATTR_NOM_LONG;
            d[13] = somme;
            let base = 13 * usize::from(ordre - 1);
            for (k, o) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() {
                let u = match base + k {
                    j if j < utf16.len() => utf16[j],
                    j if j == utf16.len() => 0,
                    _ => 0xFFFF,
                };
                d[*o..*o + 2].copy_from_slice(&u.to_le_bytes());
            }
            self.ecrire_place(places[i], &d)?;
        }
        let (date, heure) = maintenant_fat();
        let mut d = [0u8; 32];
        d[..11].copy_from_slice(&court);
        d[11] = attributs;
        d[12] = casse;
        d[14..16].copy_from_slice(&heure.to_le_bytes());
        d[16..18].copy_from_slice(&date.to_le_bytes());
        d[18..20].copy_from_slice(&date.to_le_bytes());
        d[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        d[22..24].copy_from_slice(&heure.to_le_bytes());
        d[24..26].copy_from_slice(&date.to_le_bytes());
        d[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        d[28..32].copy_from_slice(&taille.to_le_bytes());
        self.ecrire_place(places[nb_longs], &d)?;
        self.disque.vider()?;
        Ok(())
    }

    /// Nom court (8 + 3) pour `nom`, octet de casse, et s'il faut des entrées de nom long.
    fn nom_pour(&self, e: &mut Etat, dossier: u32, nom: &str) -> R<([u8; 11], u8, bool)> {
        valider(nom)?;
        let permis = |c: char| c.is_ascii_alphanumeric() || "$%'-_@~`!(){}^#&".contains(c);
        let (base, ext) = match nom.rfind('.') {
            Some(p) if p > 0 => (&nom[..p], &nom[p + 1..]),
            _ => (nom, ""),
        };
        let casse_unie = |s: &str| s.chars().all(|c| !c.is_ascii_lowercase()) || s.chars().all(|c| !c.is_ascii_uppercase());
        let exact = !base.is_empty()
            && base.len() <= 8
            && ext.len() <= 3
            && base.chars().all(permis)
            && ext.chars().all(permis)
            && casse_unie(base)
            && casse_unie(ext);
        let mut court = [b' '; 11];
        if exact {
            for (i, c) in base.chars().enumerate() {
                court[i] = c.to_ascii_uppercase() as u8;
            }
            for (i, c) in ext.chars().enumerate() {
                court[8 + i] = c.to_ascii_uppercase() as u8;
            }
            let casse = if base.chars().any(|c| c.is_ascii_lowercase()) { 0x08 } else { 0 }
                | if ext.chars().any(|c| c.is_ascii_lowercase()) { 0x10 } else { 0 };
            if self.chercher_court(e, dossier, &court)? {
                return Err(Erreur::Existe);
            }
            return Ok((court, casse, false));
        }
        // Alias « NOMBRE~N.EXT ».
        let propre = |s: &str, n: usize| -> Vec<u8> {
            s.chars()
                .filter(|&c| c != ' ' && c != '.')
                .map(|c| if permis(c) { c.to_ascii_uppercase() as u8 } else { b'_' })
                .take(n)
                .collect()
        };
        let b = propre(base, 8);
        let x = propre(ext, 3);
        for (i, o) in x.iter().enumerate() {
            court[8 + i] = *o;
        }
        for n in 1..1_000_000u32 {
            let suffixe = alloc::format!("~{}", n);
            let garde = (8 - suffixe.len()).min(b.len());
            court[..8].fill(b' ');
            court[..garde].copy_from_slice(&b[..garde]);
            court[garde..garde + suffixe.len()].copy_from_slice(suffixe.as_bytes());
            if !self.chercher_court(e, dossier, &court)? {
                return Ok((court, 0, true));
            }
        }
        Err(Erreur::Plein)
    }

    fn chercher_court(&self, e: &mut Etat, dossier: u32, court: &[u8; 11]) -> R<bool> {
        Ok(self.entrees(e, dossier)?.iter().any(|x| &x.court == court))
    }

    // --- Ce que voient les programmes ---

    /// Contenu d'un dossier (sans « . » ni « .. »).
    pub fn lister(&self, chemin: &str) -> R<Vec<Entree>> {
        let mut e = self.etat.prendre();
        let c = self.dossier(&mut e, chemin)?;
        Ok(self.entrees(&mut e, c)?.iter().filter(|x| x.nom != "." && x.nom != "..").cloned().collect())
    }

    /// L'entrée d'un fichier ou d'un dossier (taille, dossier ?) sans le lire.
    pub fn decrire(&self, chemin: &str) -> R<Entree> {
        let mut e = self.etat.prendre();
        let (d, nom) = self.parent(&mut e, chemin)?;
        self.chercher(&mut e, d, nom)?.ok_or(Erreur::Introuvable)
    }

    pub fn lire(&self, chemin: &str) -> R<Vec<u8>> {
        let mut e = self.etat.prendre();
        let (d, nom) = self.parent(&mut e, chemin)?;
        let x = self.chercher(&mut e, d, nom)?.ok_or(Erreur::Introuvable)?;
        if x.dossier {
            return Err(Erreur::EstUnDossier);
        }
        let taille = x.taille as usize;
        if taille > 0
            && !self.disque.retire()
            && let Some(v) = self.cache.prendre().fichier(x.cluster, taille)
        {
            return Ok(v);
        }
        let cs = self.octets_cluster();
        let mut v = vec![0u8; taille.div_ceil(cs) * cs];
        let chaine = if taille == 0 { Vec::new() } else { self.chaine(&mut e, x.cluster)? };
        if chaine.len() * cs < taille {
            return Err(Erreur::Abime);
        }
        // Clusters qui se suivent lus d'un coup.
        let mut i = 0;
        while i * cs < taille {
            let mut n = 1;
            while (i + n) * cs < taille && chaine[i + n] == chaine[i + n - 1] + 1 && n < 128 {
                n += 1;
            }
            self.disque.lire(self.lba(chaine[i]), &mut v[i * cs..(i + n) * cs])?;
            i += n;
        }
        v.truncate(taille);
        if taille > 0 {
            self.cache.prendre().garder(x.cluster, &v);
        }
        Ok(v)
    }

    /// Fait `f` pendant qu'aucune opération n'est en cours sur ce volume.
    pub fn arrete<T>(&self, f: impl FnOnce() -> T) -> T {
        let _e = self.etat.prendre();
        f()
    }

    /// Un disque en mémoire peut être plein avant ses clusters : on le voit avant de commencer (avec de la marge
    /// pour les tables et les dossiers), jamais au milieu.
    pub fn assez(&self, octets: usize) -> R<()> {
        match self.disque.place() {
            Some(p) if p < (octets as u64).div_ceil(self.g.ts) + 512 => Err(Erreur::Plein),
            _ => Ok(()),
        }
    }

    /// Crée ou remplace un fichier entier.
    pub fn ecrire(&self, chemin: &str, donnees: &[u8]) -> R<()> {
        if donnees.len() > u32::MAX as usize {
            return Err(Erreur::Plein);
        }
        self.assez(donnees.len())?;
        let mut e = self.etat.prendre();
        let (d, nom) = self.parent(&mut e, chemin)?;
        let ancien = self.chercher(&mut e, d, nom)?;
        if ancien.as_ref().is_some_and(|x| x.dossier) {
            return Err(Erreur::EstUnDossier);
        }
        if ancien.is_none() {
            valider(nom)?;
        }
        let cs = self.octets_cluster();
        let premier = if donnees.is_empty() { 0 } else { self.ecrire_chaine(&mut e, donnees, donnees.len().div_ceil(cs))? };
        self.disque.vider()?;
        self.vider_fat(&mut e)?;
        match ancien {
            Some(x) => {
                let place = *x.places.last().unwrap();
                let mut entree = self.lire_place(place)?;
                let (date, heure) = maintenant_fat();
                entree[11] |= ATTR_ARCHIVE;
                entree[18..20].copy_from_slice(&date.to_le_bytes());
                entree[20..22].copy_from_slice(&((premier >> 16) as u16).to_le_bytes());
                entree[22..24].copy_from_slice(&heure.to_le_bytes());
                entree[24..26].copy_from_slice(&date.to_le_bytes());
                entree[26..28].copy_from_slice(&(premier as u16).to_le_bytes());
                entree[28..32].copy_from_slice(&(donnees.len() as u32).to_le_bytes());
                self.ecrire_place(place, &entree)?;
                self.disque.vider()?;
                if x.cluster >= 2 {
                    self.liberer_chaine(&mut e, x.cluster)?;
                }
            }
            None => {
                if let Err(err) = self.creer_entree(&mut e, d, nom, ATTR_ARCHIVE, premier, donnees.len() as u32) {
                    if premier != 0 {
                        self.liberer_chaine(&mut e, premier)?;
                    }
                    self.vider_fat(&mut e)?;
                    return Err(err);
                }
            }
        }
        self.vider_fat(&mut e)
    }

    pub fn creer_dossier(&self, chemin: &str) -> R<()> {
        self.assez(0)?;
        let mut e = self.etat.prendre();
        let (d, nom) = self.parent(&mut e, chemin)?;
        if self.chercher(&mut e, d, nom)?.is_some() {
            return Err(Erreur::Existe);
        }
        valider(nom)?;
        let cs = self.octets_cluster();
        let mut t = vec![0u8; cs];
        let c = self.allouer(&mut e)?;
        let (date, heure) = maintenant_fat();
        for (k, (n, cl)) in [(".", c), ("..", if d == self.g.racine { 0 } else { d })].iter().enumerate() {
            let x = &mut t[k * 32..(k + 1) * 32];
            x[..11].fill(b' ');
            x[..n.len()].copy_from_slice(n.as_bytes());
            x[11] = ATTR_DOSSIER;
            x[14..16].copy_from_slice(&heure.to_le_bytes());
            x[16..18].copy_from_slice(&date.to_le_bytes());
            x[20..22].copy_from_slice(&((*cl >> 16) as u16).to_le_bytes());
            x[22..24].copy_from_slice(&heure.to_le_bytes());
            x[24..26].copy_from_slice(&date.to_le_bytes());
            x[26..28].copy_from_slice(&(*cl as u16).to_le_bytes());
        }
        self.ecrire_cluster(c, &t)?;
        self.vider_fat(&mut e)?;
        if let Err(err) = self.creer_entree(&mut e, d, nom, ATTR_DOSSIER, c, 0) {
            self.liberer_chaine(&mut e, c)?;
            self.vider_fat(&mut e)?;
            return Err(err);
        }
        Ok(())
    }

    /// Supprime un fichier ou un dossier vide.
    pub fn supprimer(&self, chemin: &str) -> R<()> {
        let mut e = self.etat.prendre();
        let (d, nom) = self.parent(&mut e, chemin)?;
        let x = self.chercher(&mut e, d, nom)?.ok_or(Erreur::Introuvable)?;
        if x.dossier && self.entrees(&mut e, x.cluster)?.iter().any(|y| y.nom != "." && y.nom != "..") {
            return Err(Erreur::DossierNonVide);
        }
        self.retirer_entree(&x)?;
        if x.cluster >= 2 {
            self.liberer_chaine(&mut e, x.cluster)?;
        }
        self.vider_fat(&mut e)
    }

    /// Renomme ou déplace un fichier ou un dossier dans ce volume ; un fichier déjà là est remplacé (comme un
    /// dossier vide par un dossier). À tout moment, l'ancien nom ou le nouveau mène au contenu.
    pub fn renommer(&self, de: &str, vers: &str) -> R<()> {
        let mut e = self.etat.prendre();
        let (d1, nom1) = self.parent(&mut e, de)?;
        let x = self.chercher(&mut e, d1, nom1)?.ok_or(Erreur::Introuvable)?;
        // Un dossier ne va pas dans lui-même.
        let mut dedans = composants(vers);
        if x.dossier && composants(de).all(|a| dedans.next().is_some_and(|b| egaux(a, b))) && dedans.next().is_some() {
            return Err(Erreur::NomInvalide);
        }
        let (d2, nom2) = self.parent(&mut e, vers)?;
        valider(nom2)?;
        let cible = self.chercher(&mut e, d2, nom2)?;
        let meme = cible.as_ref().is_some_and(|y| y.places == x.places);
        if let Some(y) = cible.filter(|_| !meme) {
            if y.dossier != x.dossier {
                return Err(if y.dossier { Erreur::EstUnDossier } else { Erreur::PasUnDossier });
            }
            if y.dossier {
                if self.entrees(&mut e, y.cluster)?.iter().any(|z| z.nom != "." && z.nom != "..") {
                    return Err(Erreur::DossierNonVide);
                }
                self.retirer_entree(&y)?;
            } else {
                // L'entrée qui porte déjà ce nom prend le contenu ; l'ancien nom s'en va ensuite.
                let place = *y.places.last().unwrap();
                let (mut neuve, ancienne) = (self.lire_place(place)?, self.lire_place(*x.places.last().unwrap())?);
                neuve[20..32].copy_from_slice(&ancienne[20..32]);
                self.ecrire_place(place, &neuve)?;
                self.retirer_entree(&x)?;
            }
            if y.cluster >= 2 {
                self.liberer_chaine(&mut e, y.cluster)?;
            }
            if !y.dossier {
                return self.vider_fat(&mut e);
            }
        }
        if meme {
            if x.nom == nom2 {
                return Ok(());
            }
            // Seule la casse change : les deux noms ne peuvent pas être là ensemble.
            self.retirer_entree(&x)?;
        }
        self.creer_entree(&mut e, d2, nom2, x.attributs, x.cluster, x.taille)?;
        if !meme {
            self.retirer_entree(&x)?;
        }
        // Un dossier déplacé : son « .. » mène à son nouveau parent.
        if x.dossier && d1 != d2 {
            let mut t = vec![0u8; self.octets_cluster()];
            self.lire_cluster(x.cluster, &mut t)?;
            if t[32..].starts_with(b"..") {
                let parent = if d2 == self.g.racine { 0 } else { d2 };
                t[32 + 20..32 + 22].copy_from_slice(&((parent >> 16) as u16).to_le_bytes());
                t[32 + 26..32 + 28].copy_from_slice(&(parent as u16).to_le_bytes());
                self.ecrire_cluster(x.cluster, &t)?;
            }
        }
        self.vider_fat(&mut e)
    }

    /// Les emplacements d'une entrée redeviennent libres (pas son contenu).
    fn retirer_entree(&self, x: &Entree) -> R<()> {
        for &place in &x.places {
            let mut entree = self.lire_place(place)?;
            entree[0] = LIBRE;
            self.ecrire_place(place, &entree)?;
        }
        self.disque.vider()?;
        Ok(())
    }

    /// Change la date de dernière écriture d'un fichier ou d'un dossier (date, heure au format FAT).
    pub fn dater(&self, chemin: &str, (date, heure): (u16, u16)) -> R<()> {
        let mut e = self.etat.prendre();
        let (d, nom) = self.parent(&mut e, chemin)?;
        let x = self.chercher(&mut e, d, nom)?.ok_or(Erreur::Introuvable)?;
        let place = *x.places.last().unwrap();
        let mut entree = self.lire_place(place)?;
        entree[22..24].copy_from_slice(&heure.to_le_bytes());
        entree[24..26].copy_from_slice(&date.to_le_bytes());
        self.ecrire_place(place, &entree)?;
        self.disque.vider()?;
        Ok(())
    }

    /// Octets libres, si le volume les tient à jour (FSInfo).
    pub fn libre(&self) -> Option<u64> {
        let e = self.etat.prendre();
        (e.libres != u32::MAX).then(|| u64::from(e.libres) * self.octets_cluster() as u64)
    }

    pub fn taille(&self) -> u64 {
        u64::from(self.g.max - 1) * self.octets_cluster() as u64
    }
}

fn valider(nom: &str) -> R<()> {
    let n16 = nom.encode_utf16().count();
    if n16 == 0
        || n16 > 255
        || nom == "."
        || nom == ".."
        || nom.ends_with(['.', ' '])
        || nom.chars().any(|c| (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c))
    {
        return Err(Erreur::NomInvalide);
    }
    Ok(())
}

impl Entree {
    pub fn cache(&self) -> bool {
        self.attributs & (ATTR_CACHE | ATTR_SYSTEME) != 0
    }
}
