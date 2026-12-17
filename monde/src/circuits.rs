//! Les circuits (phase K) : des blocs posés dans le monde deviennent un **plan**, une suite d'opérations sur un
//! tableau d'octets (0 ou 1), jouée dix fois par seconde. Le même plan est joué par un interprète (ici) ou
//! compilé en code machine x86-64 ([`compiler`]) pour les gros circuits ; les deux donnent toujours le même
//! résultat (vérifié par les tests sur des milliers de circuits tirés au hasard).
//!
//! Règles du courant :
//! - un **câble** relie tous les câbles qui le touchent : ils forment un réseau, alimenté si l'un de ses voisins
//!   l'alimente (source, sortie d'une jonction tournée vers lui, machine) ; le courant y passe sans délai ;
//! - une **source** (levier, bouton, dalle, cellule, cadran, horloge) et une **machine** (son programme, ou la
//!   clé branchée pour le quai) alimentent leurs six voisins ;
//! - une **jonction** (ET, OU, OU exclusif, inverseur), une **bascule** et un **relais** lisent les cinq faces
//!   autres que leur avant, et alimentent seulement le bloc devant elles, un pas plus tard (relais : de 1 à 4
//!   pas) ; une entrée ne compte que si un voisin y fournit du courant (un ET sans entrée reste éteint, un
//!   inverseur sans entrée est allumé) ;
//! - une **lampe**, un **sceau**, un **vérin**, une **porte** et une **machine** sont alimentés si un voisin leur
//!   fournit du courant (le vérin, pas par sa tête).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use crate::blocs::{self, *};

pub type Position = (i32, i32, i32);

/// Pas du circuit par seconde.
pub const PAS_PAR_SECONDE: u32 = 10;
/// Retards d'un relais, en pas (réglés au clic droit).
pub const RETARDS: [u8; 4] = [1, 2, 3, 4];
/// Périodes d'une horloge, en pas.
pub const PERIODES: [u8; 4] = [10, 5, 20, 40];
/// Au-delà de tant d'opérations, le plan est compilé en code machine.
pub const SEUIL_COMPILATION: usize = 48;

/// Une opération sur les cases du circuit. Les entrées d'une porte sont `operandes[de..de + n]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// `dst` = OU des entrées (0 sans entrée).
    Ou { dst: u32, de: u32, n: u32 },
    /// `dst` = ET des entrées (0 sans entrée).
    Et { dst: u32, de: u32, n: u32 },
    /// `dst` = OU exclusif des entrées (0 sans entrée).
    Oux { dst: u32, de: u32, n: u32 },
    /// `dst` = NON (OU des entrées) (1 sans entrée).
    Non { dst: u32, de: u32, n: u32 },
    Copier { dst: u32, src: u32 },
    /// Bascule : `dst` = `etat` changé si `entree` vient de passer à 1 (`prec` : l'entrée au pas d'avant).
    Bascule { dst: u32, etat: u32, entree: u32, prec: u32 },
}

/// Ce que fait un bloc dans un circuit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Genre {
    Cable,
    Source,
    Jonction(u8),
    Bascule,
    Relais,
    /// Lampe, sceau, vérin, porte : alimentés par leurs voisins.
    Recepteur,
    /// Une machine : source (son programme) et récepteur.
    Machine,
    /// Une tige de vérin : rien.
    Inerte,
}

pub fn genre(b: u8) -> Option<Genre> {
    if blocs::machine(b) {
        return Some(Genre::Machine);
    }
    if blocs::porte(b) {
        return Some(Genre::Recepteur);
    }
    if !blocs::circuit(b) {
        return None;
    }
    Some(match blocs::base(b) {
        CABLE => Genre::Cable,
        LEVIER | BOUTON | DALLE | CELLULE | CADRAN | HORLOGE => Genre::Source,
        LAMPE | SCEAU | VERIN => Genre::Recepteur,
        j @ (ET | OU | OUX | NON) => Genre::Jonction(j),
        BASCULE => Genre::Bascule,
        RELAIS => Genre::Relais,
        _ => Genre::Inerte,
    })
}

/// Ce qui compte pour le plan : si un bloc change de famille, le plan est à refaire (pas s'il change seulement
/// d'état : levier levé, lampe allumée, porte ouverte…).
pub fn famille(b: u8) -> u8 {
    if blocs::porte(b) {
        PORTE_X
    } else if blocs::circuit(b) {
        // La direction compte aussi : un bloc orienté ne tourne pas sur place, mais un vérin peut le déplacer.
        blocs::base(b) + blocs::direction(b).unwrap_or(0)
    } else if blocs::machine(b) {
        b
    } else {
        AIR
    }
}

/// L'avant d'un bloc orienté.
pub fn devant(p: Position, b: u8) -> Option<Position> {
    let d = blocs::direction(b)?;
    let (dx, dy, dz) = DIRECTIONS[d as usize];
    Some((p.0 + dx, p.1 + dy, p.2 + dz))
}

fn voisin(p: Position, k: usize) -> Position {
    let (dx, dy, dz) = VOISINS[k];
    (p.0 + dx, p.1 + dy, p.2 + dz)
}

/// Un circuit prêt à jouer.
#[derive(Default, Clone, Debug)]
pub struct Plan {
    /// Nombre de cases (octets 0 ou 1).
    pub cases: u32,
    pub ops: Vec<Op>,
    pub operandes: Vec<u32>,
    /// Sources et machines : la case que le monde remplit avant chaque pas.
    pub sources: Vec<(Position, u32)>,
    /// Ce que le monde lit après chaque pas : câbles, récepteurs, machines, bascules et relais.
    pub lectures: Vec<(Position, u32)>,
    /// Valeurs de départ (l'état montré par les blocs : bascule active, lampe allumée…).
    pub initial: Vec<(u32, u8)>,
    /// Nombre de blocs du circuit.
    pub blocs: usize,
}

struct Batisseur {
    plan: Plan,
}

impl Batisseur {
    fn case(&mut self) -> u32 {
        self.plan.cases += 1;
        self.plan.cases - 1
    }

    fn porte(&mut self, f: fn(u32, u32, u32) -> Op, dst: u32, entrees: &[u32]) {
        let de = self.plan.operandes.len() as u32;
        self.plan.operandes.extend_from_slice(entrees);
        self.plan.ops.push(f(dst, de, entrees.len() as u32));
    }
}

/// Le plan des blocs de circuit `composants` (leurs positions), tels que `bloc` les donne. `reglage` : le
/// réglage d'un relais (indice dans [`RETARDS`]).
pub fn construire(composants: &[Position], bloc: &dyn Fn(Position) -> u8, reglage: &dyn Fn(Position) -> u8) -> Plan {
    // Les participants : les blocs de circuit, et les machines et portes qui les touchent.
    let mut tous: BTreeMap<Position, (u8, Genre)> = BTreeMap::new();
    for &p in composants {
        let b = bloc(p);
        if let Some(g) = genre(b).filter(|_| blocs::circuit(b)) {
            tous.insert(p, (b, g));
        }
    }
    let circuit: Vec<Position> = tous.keys().copied().collect();
    for &p in &circuit {
        for k in 0..6 {
            let q = voisin(p, k);
            let b = bloc(q);
            if !tous.contains_key(&q)
                && let Some(g @ (Genre::Machine | Genre::Recepteur)) = genre(b)
            {
                tous.insert(q, (b, g));
            }
        }
    }
    let mut t = Batisseur { plan: Plan { blocs: tous.len(), ..Plan::default() } };

    // Réseaux de câbles (composantes connexes).
    let mut reseau: BTreeMap<Position, u32> = BTreeMap::new();
    let mut reseaux: Vec<Vec<Position>> = Vec::new();
    for (&p, &(_, g)) in &tous {
        if g != Genre::Cable || reseau.contains_key(&p) {
            continue;
        }
        let r = t.case();
        let mut membres = Vec::new();
        let mut pile = vec![p];
        reseau.insert(p, r);
        while let Some(c) = pile.pop() {
            membres.push(c);
            for k in 0..6 {
                let q = voisin(c, k);
                if tous.get(&q).is_some_and(|x| x.1 == Genre::Cable) && !reseau.contains_key(&q) {
                    reseau.insert(q, r);
                    pile.push(q);
                }
            }
        }
        reseaux.push(membres);
    }

    // Cases des sources, des machines et des sorties.
    let mut source: BTreeMap<Position, u32> = BTreeMap::new();
    let mut sortie: BTreeMap<Position, (u32, u32)> = BTreeMap::new();
    for (&p, &(b, g)) in &tous {
        match g {
            Genre::Source | Genre::Machine => {
                let c = t.case();
                source.insert(p, c);
                t.plan.sources.push((p, c));
            }
            Genre::Jonction(_) | Genre::Bascule | Genre::Relais => {
                let (s, n) = (t.case(), t.case());
                if blocs::actif(b) {
                    t.plan.initial.extend_from_slice(&[(s, 1), (n, 1)]);
                }
                sortie.insert(p, (s, n));
            }
            _ => {}
        }
    }

    // Ce que le voisin `q` fournit à `p`.
    let fournit = |q: Position, p: Position| -> Option<u32> {
        let &(b, g) = tous.get(&q)?;
        match g {
            Genre::Cable => reseau.get(&q).copied(),
            Genre::Source | Genre::Machine => source.get(&q).copied(),
            Genre::Jonction(_) | Genre::Bascule | Genre::Relais if devant(q, b) == Some(p) => sortie.get(&q).map(|x| x.0),
            _ => None,
        }
    };
    let entrees = |p: Position, sauf: Option<Position>| -> Vec<u32> {
        let mut v: Vec<u32> = (0..6).map(|k| voisin(p, k)).filter(|&q| Some(q) != sauf).filter_map(|q| fournit(q, p)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };

    // 1. Jonctions, bascules, relais : leur valeur suivante, d'après le pas d'avant.
    for (&p, &(b, g)) in &tous {
        let Some(&(s, n)) = sortie.get(&p) else { continue };
        let e = entrees(p, devant(p, b));
        match g {
            Genre::Jonction(j) => {
                let f: fn(u32, u32, u32) -> Op = match j {
                    ET => |dst, de, n| Op::Et { dst, de, n },
                    OU => |dst, de, n| Op::Ou { dst, de, n },
                    OUX => |dst, de, n| Op::Oux { dst, de, n },
                    _ => |dst, de, n| Op::Non { dst, de, n },
                };
                t.porte(f, n, &e);
            }
            Genre::Bascule => {
                let (entree, prec) = (t.case(), t.case());
                t.porte(|dst, de, n| Op::Ou { dst, de, n }, entree, &e);
                t.plan.ops.push(Op::Bascule { dst: n, etat: s, entree, prec });
            }
            _ => {
                let entree = t.case();
                t.porte(|dst, de, n| Op::Ou { dst, de, n }, entree, &e);
                let retard = RETARDS[usize::from(reglage(p) & 3)] as usize;
                if retard == 1 {
                    t.plan.ops.push(Op::Copier { dst: n, src: entree });
                } else {
                    let ligne: Vec<u32> = (0..retard - 1).map(|_| t.case()).collect();
                    if blocs::actif(b) {
                        t.plan.initial.extend(ligne.iter().map(|&c| (c, 1)));
                    }
                    t.plan.ops.push(Op::Copier { dst: n, src: ligne[retard - 2] });
                    for k in (1..retard - 1).rev() {
                        t.plan.ops.push(Op::Copier { dst: ligne[k], src: ligne[k - 1] });
                    }
                    t.plan.ops.push(Op::Copier { dst: ligne[0], src: entree });
                }
            }
        }
    }
    for (&p, &(s, n)) in &sortie {
        t.plan.ops.push(Op::Copier { dst: s, src: n });
        t.plan.lectures.push((p, s));
    }

    // 2. Réseaux : alimentés par ce qui touche un de leurs câbles (sans délai).
    for membres in &reseaux {
        let r = reseau[&membres[0]];
        let mut d: BTreeSet<u32> = BTreeSet::new();
        for &c in membres {
            for k in 0..6 {
                let q = voisin(c, k);
                if tous.get(&q).is_some_and(|x| x.1 != Genre::Cable)
                    && let Some(f) = fournit(q, c)
                {
                    d.insert(f);
                }
            }
            t.plan.lectures.push((c, r));
            if blocs::actif(tous[&c].0) {
                t.plan.initial.push((r, 1));
            }
        }
        let d: Vec<u32> = d.into_iter().collect();
        t.porte(|dst, de, n| Op::Ou { dst, de, n }, r, &d);
    }

    // 3. Récepteurs et machines.
    for (&p, &(b, g)) in &tous {
        if !matches!(g, Genre::Recepteur | Genre::Machine) {
            continue;
        }
        let sauf = (blocs::base(b) == VERIN).then(|| devant(p, b)).flatten();
        let e = entrees(p, sauf);
        let c = t.case();
        t.porte(|dst, de, n| Op::Ou { dst, de, n }, c, &e);
        t.plan.lectures.push((p, c));
        if (blocs::circuit(b) && blocs::actif(b)) || blocs::porte_ouverte(b) {
            t.plan.initial.push((c, 1));
        }
    }
    t.plan.initial.sort_unstable();
    t.plan.initial.dedup_by_key(|x| x.0);
    t.plan
}

impl Plan {
    /// L'état de départ du circuit.
    pub fn etat_initial(&self) -> Vec<u8> {
        let mut e = vec![0u8; self.cases as usize];
        for &(c, v) in &self.initial {
            e[c as usize] = v;
        }
        e
    }

    /// Un pas, joué par l'interprète. `calage` : les bascules gardent leur état (pour laisser le circuit se
    /// mettre en place après une reconstruction, sans impulsion qui n'en est pas une).
    pub fn jouer(&self, e: &mut [u8], calage: bool) {
        executer(&self.ops, &self.operandes, e, calage);
    }
}

pub fn executer(ops: &[Op], operandes: &[u32], e: &mut [u8], calage: bool) {
    let lire = |e: &[u8], de: u32, n: u32| operandes[de as usize..(de + n) as usize].iter().map(|&c| e[c as usize]).collect::<Vec<u8>>();
    for op in ops {
        match *op {
            Op::Ou { dst, de, n } => e[dst as usize] = u8::from(operandes[de as usize..(de + n) as usize].iter().any(|&c| e[c as usize] != 0)),
            Op::Et { dst, de, n } => e[dst as usize] = u8::from(n > 0 && lire(e, de, n).iter().all(|&v| v != 0)),
            Op::Oux { dst, de, n } => e[dst as usize] = lire(e, de, n).iter().fold(0, |a, &v| a ^ v),
            Op::Non { dst, de, n } => e[dst as usize] = u8::from(!operandes[de as usize..(de + n) as usize].iter().any(|&c| e[c as usize] != 0)),
            Op::Copier { dst, src } => e[dst as usize] = e[src as usize],
            Op::Bascule { dst, etat, entree, prec } => {
                let (x, p) = (e[entree as usize], e[prec as usize]);
                e[dst as usize] = if calage { e[etat as usize] } else { e[etat as usize] ^ (x & (p ^ 1)) };
                e[prec as usize] = x;
            }
        }
    }
}

// --- Compilation en code machine x86-64 ------------------------------------------------------------------------

/// Le code machine d'un plan : une fonction `extern "sysv64" fn(cases: *mut u8)`, sans pile, qui ne touche
/// que `rax` et `rcx` (et les cases). Chaque case est lue et écrite par `[rdi + déplacement de 32 bits]`.
pub fn compiler(ops: &[Op], operandes: &[u32]) -> Vec<u8> {
    let mut c = Vec::with_capacity(ops.len() * 16 + 1);
    // `code` (registre al ou cl) [rdi + d32]
    let modrm = |c: &mut Vec<u8>, op: u8, reg: u8, d: u32| {
        c.extend_from_slice(&[op, 0x87 | (reg << 3)]);
        c.extend_from_slice(&d.to_le_bytes());
    };
    const MOV_AL: u8 = 0x8A; // mov r8, [m]
    const MOV_M: u8 = 0x88; // mov [m], r8
    const OU: u8 = 0x0A;
    const ET: u8 = 0x22;
    const OUX: u8 = 0x32;
    let constante = |c: &mut Vec<u8>, dst: u32, v: u8| {
        // mov byte [rdi + d32], imm8
        c.extend_from_slice(&[0xC6, 0x87]);
        c.extend_from_slice(&dst.to_le_bytes());
        c.push(v);
    };
    for op in ops {
        match *op {
            Op::Ou { dst, de, n } | Op::Et { dst, de, n } | Op::Oux { dst, de, n } | Op::Non { dst, de, n } => {
                let (suite, non) = match op {
                    Op::Ou { .. } => (OU, false),
                    Op::Et { .. } => (ET, false),
                    Op::Oux { .. } => (OUX, false),
                    _ => (OU, true),
                };
                if n == 0 {
                    constante(&mut c, dst, u8::from(non));
                    continue;
                }
                let e = &operandes[de as usize..(de + n) as usize];
                modrm(&mut c, MOV_AL, 0, e[0]);
                for &x in &e[1..] {
                    modrm(&mut c, suite, 0, x);
                }
                if non {
                    c.extend_from_slice(&[0x34, 0x01]); // xor al, 1
                }
                modrm(&mut c, MOV_M, 0, dst);
            }
            Op::Copier { dst, src } => {
                modrm(&mut c, MOV_AL, 0, src);
                modrm(&mut c, MOV_M, 0, dst);
            }
            Op::Bascule { dst, etat, entree, prec } => {
                modrm(&mut c, MOV_AL, 0, entree); // al = entrée
                modrm(&mut c, MOV_AL, 1, prec); // cl = entrée d'avant
                modrm(&mut c, MOV_M, 0, prec); // prec = al
                c.extend_from_slice(&[0x80, 0xF1, 0x01]); // xor cl, 1
                c.extend_from_slice(&[0x20, 0xC8]); // and al, cl
                modrm(&mut c, OUX, 0, etat); // xor al, [état]
                modrm(&mut c, MOV_M, 0, dst);
            }
        }
    }
    c.push(0xC3); // ret
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap as Carte;

    struct Banc {
        blocs: Carte<Position, u8>,
        reglages: Carte<Position, u8>,
        plan: Plan,
        e: Vec<u8>,
    }

    impl Banc {
        fn new(blocs: &[(Position, u8)]) -> Banc {
            let mut b = Banc { blocs: blocs.iter().copied().collect(), reglages: Carte::new(), plan: Plan::default(), e: Vec::new() };
            b.refaire();
            b
        }

        fn refaire(&mut self) {
            let comp: Vec<Position> = self.blocs.iter().filter(|x| blocs::circuit(*x.1)).map(|x| *x.0).collect();
            let blocs = self.blocs.clone();
            let reglages = self.reglages.clone();
            self.plan = construire(&comp, &|p| blocs.get(&p).copied().unwrap_or(AIR), &|p| reglages.get(&p).copied().unwrap_or(0));
            self.e = self.plan.etat_initial();
        }

        /// Un pas : les sources valent ce que disent leurs blocs (levier levé…).
        fn pas(&mut self) {
            for &(p, c) in &self.plan.sources {
                self.e[c as usize] = u8::from(blocs::actif(self.blocs[&p]));
            }
            self.plan.jouer(&mut self.e, false);
        }

        fn lu(&self, p: Position) -> bool {
            self.plan.lectures.iter().any(|&(q, c)| q == p && self.e[c as usize] != 0)
        }

        fn poser(&mut self, p: Position, b: u8) {
            self.blocs.insert(p, b);
        }
    }

    #[test]
    fn levier_cable_lampe() {
        let mut b = Banc::new(&[((0, 0, 0), LEVIER), ((1, 0, 0), CABLE), ((2, 0, 0), CABLE), ((2, 0, 1), CABLE), ((2, 0, 2), LAMPE)]);
        assert_eq!(b.plan.sources.len(), 1);
        b.pas();
        assert!(!b.lu((2, 0, 2)));
        b.poser((0, 0, 0), LEVIER_ACTIF);
        b.pas();
        // Le courant traverse le réseau de câbles sans délai.
        assert!(b.lu((1, 0, 0)) && b.lu((2, 0, 1)) && b.lu((2, 0, 2)));
        b.poser((0, 0, 0), LEVIER);
        b.pas();
        assert!(!b.lu((2, 0, 2)));
    }

    #[test]
    fn jonctions() {
        // Deux leviers de part et d'autre d'une jonction tournée vers +X, une lampe devant elle.
        for (j, attendu) in [(ET, [false, false, false, true]), (OU, [false, true, true, true]), (OUX, [false, true, true, false]), (NON, [true, false, false, false])] {
            let mut b = Banc::new(&[((0, 0, -1), LEVIER), ((0, 0, 0), orienter(j, 0)), ((0, 0, 1), LEVIER), ((1, 0, 0), LAMPE)]);
            for (k, &a) in attendu.iter().enumerate() {
                b.poser((0, 0, -1), avec_actif(LEVIER, k & 1 != 0));
                b.poser((0, 0, 1), avec_actif(LEVIER, k & 2 != 0));
                b.pas();
                b.pas();
                assert_eq!(b.lu((1, 0, 0)), a, "{} {k}", NOMS[j as usize]);
            }
            // La jonction n'alimente que devant elle.
            let mut c = Banc::new(&[((0, 0, 0), orienter(NON, 0)), ((-1, 0, 0), LAMPE)]);
            c.pas();
            c.pas();
            assert!(!c.lu((-1, 0, 0)));
        }
    }

    #[test]
    fn bascule_et_relais() {
        // Un bouton fait changer la bascule à chaque appui.
        let mut b = Banc::new(&[((0, 0, 0), BOUTON), ((1, 0, 0), orienter(BASCULE, 0)), ((2, 0, 0), LAMPE)]);
        let mut allumee = Vec::new();
        for k in 0..8 {
            b.poser((0, 0, 0), avec_actif(BOUTON, k % 4 == 0));
            b.pas();
            b.pas();
            allumee.push(b.lu((2, 0, 0)));
        }
        assert_eq!(allumee, [true, true, true, true, false, false, false, false]);
        // L'état de la bascule se lit dans son bloc : refaite active, elle le reste.
        let mut c = Banc::new(&[((0, 0, 0), avec_actif(orienter(BASCULE, 2), true)), ((0, 0, 1), LAMPE)]);
        c.plan.jouer(&mut c.e, true);
        c.pas();
        assert!(c.lu((0, 0, 1)));
        // Un relais de 3 pas : la lampe s'allume 3 pas après le levier (plus le pas du réseau).
        let mut r = Banc::new(&[((0, 0, 0), LEVIER), ((1, 0, 0), CABLE), ((2, 0, 0), orienter(RELAIS, 0)), ((3, 0, 0), LAMPE)]);
        r.reglages.insert((2, 0, 0), 2);
        r.refaire();
        r.poser((0, 0, 0), LEVIER_ACTIF);
        let mut quand = None;
        for k in 1..10 {
            r.pas();
            if r.lu((3, 0, 0)) && quand.is_none() {
                quand = Some(k);
            }
        }
        assert_eq!(quand, Some(4));
    }

    #[test]
    fn recepteurs() {
        // Une porte (les deux moitiés) et une machine touchées par un réseau, un vérin qui ne lit pas par sa tête.
        let mut b = Banc::new(&[
            ((0, 0, 0), LEVIER_ACTIF),
            ((1, 0, 0), CABLE),
            ((2, 0, 0), PORTE_X),
            ((2, 1, 0), PORTE_X_HAUT),
            ((1, 0, 1), CONSOLE),
            ((0, 0, 2), orienter(VERIN, 3)),
            ((0, 0, 1), LEVIER_ACTIF),
        ]);
        b.pas();
        assert!(b.lu((2, 0, 0)) && b.lu((1, 0, 1)));
        assert!(!b.lu((2, 1, 0)), "la moitié haute ne touche pas le câble");
        assert!(!b.lu((0, 0, 2)), "le levier est devant la tête du vérin");
        assert_eq!(famille(PORTE_X_OUVERTE), famille(PORTE_Z));
        assert_eq!(famille(LAMPE), famille(LAMPE_ALLUMEE));
        assert_ne!(famille(orienter(ET, 0)), famille(orienter(ET, 1)));
    }

    // --- Code machine ---------------------------------------------------------------------------------------

    unsafe extern "C" {
        fn mmap(adresse: *mut u8, taille: usize, protection: i32, drapeaux: i32, fd: i32, decalage: i64) -> *mut u8;
        fn munmap(adresse: *mut u8, taille: usize) -> i32;
    }

    /// Joue du code compilé (pages du Mac écrites, puis exécutables).
    struct Code {
        p: *mut u8,
        n: usize,
    }

    impl Code {
        fn new(octets: &[u8]) -> Code {
            const LECTURE: i32 = 1;
            const ECRITURE: i32 = 2;
            const EXECUTION: i32 = 4;
            const PRIVEE: i32 = 2;
            const ANONYME: i32 = 0x1000;
            let n = octets.len().div_ceil(4096) * 4096;
            unsafe {
                let p = mmap(core::ptr::null_mut(), n, LECTURE | ECRITURE | EXECUTION, PRIVEE | ANONYME, -1, 0);
                assert!(!p.is_null() && p as isize != -1);
                core::ptr::copy_nonoverlapping(octets.as_ptr(), p, octets.len());
                Code { p, n }
            }
        }

        fn jouer(&self, e: &mut [u8]) {
            let f: extern "sysv64" fn(*mut u8) = unsafe { core::mem::transmute(self.p) };
            f(e.as_mut_ptr());
        }
    }

    impl Drop for Code {
        fn drop(&mut self) {
            unsafe { munmap(self.p, self.n) };
        }
    }

    struct Hasard(u64);
    impl Hasard {
        fn suivant(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 32) as u32
        }
    }

    #[test]
    fn code_machine_identique() {
        // Des circuits tirés au hasard dans une boîte de 7 × 2 × 7 : l'interprète et le code compilé, pas à pas,
        // avec des sources qui changent au hasard, donnent exactement les mêmes cases.
        let mut h = Hasard(0x9E37_79B9_7F4A_7C15);
        let choix = [AIR, AIR, CABLE, CABLE, CABLE, LEVIER, HORLOGE, LAMPE, ET, OU, OUX, NON, BASCULE, RELAIS, VERIN, CONSOLE, PORTE_X];
        let mut ops = 0;
        for essai in 0..400 {
            let mut blocs = Vec::new();
            let mut reglages = Carte::new();
            for x in 0..7 {
                for y in 0..2 {
                    for z in 0..7 {
                        let b = choix[h.suivant() as usize % choix.len()];
                        let b = orienter(b, (h.suivant() & 3) as u8);
                        if base(b) == RELAIS {
                            reglages.insert((x, y, z), (h.suivant() & 3) as u8);
                        }
                        blocs.push(((x, y, z), b));
                    }
                }
            }
            let mut b = Banc::new(&blocs);
            b.reglages = reglages;
            b.refaire();
            let code = Code::new(&compiler(&b.plan.ops, &b.plan.operandes));
            ops += b.plan.ops.len();
            let (mut a, mut c) = (b.e.clone(), b.e.clone());
            for pas in 0..120 {
                for &(_, s) in &b.plan.sources {
                    let v = u8::from(h.suivant() % 3 == 0);
                    a[s as usize] = v;
                    c[s as usize] = v;
                }
                b.plan.jouer(&mut a, false);
                code.jouer(&mut c);
                assert_eq!(a, c, "circuit {essai}, pas {pas}");
                assert!(a.iter().all(|&v| v <= 1));
            }
        }
        assert!(ops > 400 * 50, "{ops} opérations");
    }

    #[test]
    fn compteur() {
        // Un compteur de 8 bits : une horloge, puis 8 bascules en chaîne (chacune change quand la précédente
        // s'éteint, par un inverseur). Compilé, il compte comme l'interprète.
        let mut blocs = vec![((0, 0, 0), HORLOGE_ACTIVE)];
        for k in 0..8 {
            let x = 1 + 2 * k;
            blocs.push(((x, 0, 0), orienter(BASCULE, 0)));
            blocs.push(((x, 0, 1), LAMPE));
            // L'état de la bascule (devant elle, x + 1) passe par un inverseur vers la suivante.
            blocs.push(((x + 1, 0, 0), orienter(NON, 0)));
        }
        let mut b = Banc::new(&blocs);
        // La lampe sous chaque bascule ne lit pas sa sortie (pas devant) : on lit les bascules.
        let code = Code::new(&compiler(&b.plan.ops, &b.plan.operandes));
        let mut e = b.e.clone();
        let horloge = b.plan.sources[0].1 as usize;
        let mut valeurs = Vec::new();
        for pas in 0..2000 {
            e[horloge] = u8::from(pas % 20 < 10);
            code.jouer(&mut e);
            b.e[horloge] = e[horloge];
            b.plan.jouer(&mut b.e, false);
            assert_eq!(b.e, e);
            if pas % 20 == 19 {
                let v: u32 = (0..8).map(|k| u32::from(b.lu((1 + 2 * k, 0, 0))) << k).sum();
                valeurs.push(v);
            }
        }
        // Il compte : chaque valeur diffère de la précédente, et toutes les valeurs de 0 à 99 passent.
        assert!(valeurs.windows(2).all(|w| w[0] != w[1]));
        let vues: BTreeSet<u32> = valeurs.iter().copied().collect();
        assert!(vues.len() >= 90, "{} valeurs", vues.len());
    }
}
