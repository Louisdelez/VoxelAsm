//! Essais sur le Mac : des piles reliées par un concentrateur simulé qui perd, double et retarde les trames
//! (donc les mélange), un routeur d'essai (une pile aussi) qui répond au DHCP, au DNS et au NTP.

use std::collections::BTreeMap;
use std::vec;
use std::vec::Vec;

use crate::tcp::Etat;
use crate::*;

struct Hasard(u64);
impl Hasard {
    fn suivant(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn chance(&mut self, pour_mille: u64) -> bool {
        self.suivant() % 1000 < pour_mille
    }
}

const ROUTEUR: Ip = [10, 0, 0, 1];
const NOMS: [(&str, Ip); 2] = [("monde.essai", [10, 0, 0, 1]), ("ami.essai", [10, 0, 0, 77])];

struct Reseau {
    piles: Vec<Pile>,
    /// Trames en route : (arrivée, destinataire, trame).
    en_route: Vec<(u64, usize, Vec<u8>)>,
    t: u64,
    h: Hasard,
    perte: u64,
    double: u64,
    retard_max: u64,
    /// Le routeur est la pile 0 (s'il y en a un) : ses prises DHCP, DNS, NTP.
    routeur: Option<[Id; 3]>,
    baux: BTreeMap<Mac, Ip>,
}

impl Reseau {
    fn new(clients: usize, routeur: bool, graine: u64) -> Reseau {
        let mut piles = Vec::new();
        let mut r = None;
        if routeur {
            let mut p = Pile::new([2, 0, 0, 0, 0, 1], graine ^ 7);
            p.configurer(Adresses { ip: ROUTEUR, masque: [255, 255, 255, 0], passerelle: [0; 4], dns: [0; 4] });
            r = Some([p.udp_ouvrir(67).unwrap(), p.udp_ouvrir(53).unwrap(), p.udp_ouvrir(123).unwrap()]);
            piles.push(p);
        }
        for k in 0..clients {
            piles.push(Pile::new([2, 0, 0, 0, 1, 10 + k as u8], graine.wrapping_mul(31).wrapping_add(k as u64)));
        }
        Reseau { piles, en_route: Vec::new(), t: 1000, h: Hasard(graine | 1), perte: 0, double: 0, retard_max: 0, routeur: r, baux: BTreeMap::new() }
    }

    fn client(&mut self, k: usize) -> &mut Pile {
        let i = k + usize::from(self.routeur.is_some());
        &mut self.piles[i]
    }

    /// Avance de `ms` millisecondes, par pas d'une milliseconde.
    fn avancer(&mut self, ms: u64) {
        for _ in 0..ms {
            self.t += 1;
            let t = self.t;
            // Livraisons.
            let mut k = 0;
            while k < self.en_route.len() {
                if self.en_route[k].0 <= t {
                    let (_, dst, trame) = self.en_route.swap_remove(k);
                    self.piles[dst].recevoir(&trame, t);
                } else {
                    k += 1;
                }
            }
            for i in 0..self.piles.len() {
                self.piles[i].minuter(t);
                while let Some(trame) = self.piles[i].trame_a_envoyer() {
                    assert!(trame.len() <= TRAME_MAX && trame.len() >= 60);
                    for j in 0..self.piles.len() {
                        if j == i || self.h.chance(self.perte) {
                            continue;
                        }
                        let copies = if self.h.chance(self.double) { 2 } else { 1 };
                        for _ in 0..copies {
                            let retard = if self.retard_max > 0 { self.h.suivant() % self.retard_max } else { 0 };
                            self.en_route.push((t + 1 + retard, j, trame.clone()));
                        }
                    }
                }
            }
            self.servir();
        }
    }

    /// Le routeur répond.
    fn servir(&mut self) {
        let Some([dhcp, dns, ntp]) = self.routeur else { return };
        let t = self.t;
        let r = &mut self.piles[0];
        while let Ok(Some((_, _, d))) = r.udp_recevoir(dhcp) {
            let mac: Mac = d[28..34].try_into().unwrap();
            let n = self.baux.len() as u8;
            let ip = *self.baux.entry(mac).or_insert([10, 0, 0, 100 + n]);
            if let Some(rep) = dhcp::repondre(&d, ip, ROUTEUR, ROUTEUR) {
                r.udp_envoyer(dhcp, DIFFUSION, 68, &rep).unwrap();
            }
        }
        while let Ok(Some((ip, port, d))) = r.udp_recevoir(dns) {
            if let Some(rep) = dns::repondre(&d, &NOMS) {
                r.udp_envoyer(dns, ip, port, &rep).unwrap();
            }
        }
        while let Ok(Some((ip, port, _))) = r.udp_recevoir(ntp) {
            r.udp_envoyer(ntp, ip, port, &ntp::reponse(1_800_000_000_123 + t)).unwrap();
        }
    }

    /// Avance jusqu'à ce que `f` soit vraie (au plus `max` ms) ; rend le temps passé.
    fn jusqua(&mut self, max: u64, mut f: impl FnMut(&mut Reseau) -> bool) -> u64 {
        let debut = self.t;
        while !f(self) {
            assert!(self.t - debut < max, "délai dépassé");
            self.avancer(1);
        }
        self.t - debut
    }
}

fn adresse(r: &mut Reseau, k: usize) -> Ip {
    r.jusqua(30_000, |r| r.client(k).adresses.is_some_and(|a| a.ip[0] != 169));
    r.client(k).adresses.unwrap().ip
}

#[test]
fn dhcp_dns_ntp_ping() {
    let mut r = Reseau::new(2, true, 1);
    r.perte = 50;
    r.client(0).dhcp_commencer();
    r.client(1).dhcp_commencer();
    let ip = adresse(&mut r, 0);
    let ip2 = adresse(&mut r, 1);
    assert_ne!(ip, ip2);
    assert_eq!(r.client(0).origine, Origine::Dhcp);
    assert_eq!(r.client(0).adresses.unwrap().dns, ROUTEUR);
    assert!(r.client(0).evenements.iter().any(|e| e.contains("DHCP")));
    // DNS : un nom connu, un nom inconnu, une adresse écrite, puis la réponse gardée.
    for (nom, attendu) in [("monde.essai", Ok(ROUTEUR)), ("Ami.Essai.", Ok([10, 0, 0, 77])), ("nulle.part", Err(Erreur::Introuvable)), ("10.0.0.9", Ok([10, 0, 0, 9]))] {
        let id = r.client(0).resoudre(nom).unwrap();
        let mut rep = None;
        r.jusqua(10_000, |r| {
            rep = r.client(0).resolution(id);
            rep.is_some()
        });
        assert_eq!(rep.unwrap(), attendu, "{nom}");
    }
    let id = r.client(0).resoudre("monde.essai").unwrap();
    assert_eq!(r.client(0).resolution(id), Some(Ok(ROUTEUR)), "réponse gardée");
    // NTP.
    let u = r.client(0).udp_ouvrir(0).unwrap();
    r.client(0).udp_envoyer(u, ROUTEUR, 123, &ntp::demande()).unwrap();
    let mut heure = None;
    r.jusqua(5000, |r| {
        if let Ok(Some((_, _, d))) = r.client(0).udp_recevoir(u) {
            heure = ntp::lire(&d);
        }
        heure.is_some()
    });
    assert!(heure.unwrap() > 1_800_000_000_123);
    // Écho : vers le routeur, et vers l'autre client.
    r.perte = 0;
    for cible in [ROUTEUR, ip2] {
        let e = r.client(0).echo(cible).unwrap();
        let mut rtt = None;
        r.jusqua(5000, |r| {
            rtt = r.client(0).echo_resultat(e);
            rtt.is_some()
        });
    }
}

#[test]
fn lien_local() {
    // Deux machines reliées directement, sans serveur : adresses 169.254.x.y, et TCP entre elles.
    let mut r = Reseau::new(2, false, 3);
    r.client(0).dhcp_commencer();
    r.client(1).dhcp_commencer();
    r.jusqua(20_000, |r| r.client(0).adresses.is_some() && r.client(1).adresses.is_some());
    assert_eq!(r.client(0).origine, Origine::LienLocal);
    let b = r.client(1).adresses.unwrap().ip;
    assert_eq!(b[..2], [169, 254]);
    let e = r.client(1).tcp_ecouter(4000).unwrap();
    let c = r.client(0).tcp_connecter(b, 4000).unwrap();
    r.jusqua(5000, |r| r.client(0).tcp_etat(c) == Some(Etat::Etabli) && r.client(1).tcp_peut_accepter(e));
}

/// Envoie `n` octets dans chaque sens entre deux clients, ferme, vérifie tout.
fn transfert(r: &mut Reseau, n: usize, lecteur_lent: bool) -> u64 {
    let debut = r.t;
    r.client(0).dhcp_commencer();
    r.client(1).dhcp_commencer();
    adresse(r, 0);
    let b = adresse(r, 1);
    let e = r.client(1).tcp_ecouter(7000).unwrap();
    assert_eq!(r.client(1).tcp_ecouter(7000), Err(Erreur::PortPris));
    let c = r.client(0).tcp_connecter(b, 7000).unwrap();
    let mut s = None;
    r.jusqua(30_000, |r| {
        s = r.client(1).tcp_accepter(e).unwrap();
        s.is_some()
    });
    let s = s.unwrap();
    assert_eq!(r.client(1).tcp_distant(s).unwrap().0, r.client(0).adresses.unwrap().ip);
    let donnees: [Vec<u8>; 2] = core::array::from_fn(|k| (0..n).map(|i| (i * 7 + k * 13 + i / 251) as u8).collect());
    let ids = [c, s];
    let mut envoyes = [0usize; 2];
    let mut recus: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
    let mut fermes = [false; 2];
    let mut tampon = vec![0u8; 3000];
    let mut tour = 0u64;
    r.jusqua(600_000, |r| {
        tour += 1;
        for k in 0..2 {
            let id = ids[k];
            if envoyes[k] < n {
                let pris = r.client(k).tcp_envoyer(id, &donnees[k][envoyes[k]..(envoyes[k] + 5000).min(n)]).unwrap();
                envoyes[k] += pris;
            } else if !fermes[k] {
                r.client(k).tcp_fermer(id);
                fermes[k] = true;
            }
            // Un lecteur lent : la fenêtre se ferme parfois tout à fait.
            if !lecteur_lent || k == 0 || tour % 40 == 0 {
                loop {
                    let l = r.client(k).tcp_lire(id, &mut tampon).unwrap();
                    if l == 0 {
                        break;
                    }
                    recus[k].extend_from_slice(&tampon[..l]);
                }
            }
        }
        r.client(0).tcp_fin(c) && r.client(1).tcp_fin(s) && fermes == [true, true]
    });
    assert!(recus[0] == donnees[1], "reçu par 0 : {} octets sur {n}", recus[0].len());
    assert!(recus[1] == donnees[0], "reçu par 1 : {} octets sur {n}", recus[1].len());
    // Les deux côtés finissent fermés.
    r.jusqua(30_000, |r| r.client(0).tcp_etat(c) == Some(Etat::Ferme) && r.client(1).tcp_etat(s) == Some(Etat::Ferme));
    assert_eq!(r.client(0).tcp_erreur(c), None);
    r.client(0).tcp_liberer(c);
    r.client(1).tcp_liberer(s);
    r.client(1).tcp_liberer(e);
    r.avancer(100);
    assert_eq!(r.client(0).tcp.nombre() + r.client(1).tcp.nombre(), 0);
    r.t - debut
}

#[test]
fn tcp_sans_perte() {
    let mut r = Reseau::new(2, true, 5);
    let ms = transfert(&mut r, 2_000_000, false);
    std::println!("sans perte : {ms} ms simulées");
    assert!(ms < 20_000, "{ms} ms");
}

#[test]
fn tcp_avec_pertes() {
    // 5 % de pertes, 2 % de doublons, jusqu'à 15 ms de retard (trames mélangées) : tout arrive, dans l'ordre.
    for graine in 0..6 {
        let mut r = Reseau::new(2, true, 100 + graine);
        r.perte = 50;
        r.double = 20;
        r.retard_max = 15;
        let ms = transfert(&mut r, 200_000, graine % 2 == 1);
        std::println!("pertes, graine {graine} : {ms} ms simulées, trames {:?} {:?}", r.piles[1].compteurs, r.piles[2].compteurs);
    }
}

#[test]
fn tcp_fenetre_nulle() {
    let mut r = Reseau::new(2, true, 9);
    transfert(&mut r, 300_000, true);
}

#[test]
fn tcp_refus_et_delai() {
    let mut r = Reseau::new(2, true, 11);
    r.client(0).dhcp_commencer();
    r.client(1).dhcp_commencer();
    adresse(&mut r, 0);
    let b = adresse(&mut r, 1);
    // Rien n'écoute : refusée.
    let c = r.client(0).tcp_connecter(b, 9).unwrap();
    r.jusqua(5000, |r| r.client(0).tcp_etat(c) == Some(Etat::Ferme));
    assert_eq!(r.client(0).tcp_erreur(c), Some(Erreur::Refusee));
    assert_eq!(r.client(0).tcp_envoyer(c, b"x"), Err(Erreur::Refusee));
    // Personne à cette adresse : délai dépassé.
    let c = r.client(0).tcp_connecter([10, 0, 0, 250], 80).unwrap();
    r.jusqua(200_000, |r| r.client(0).tcp_etat(c) == Some(Etat::Ferme));
    assert_eq!(r.client(0).tcp_erreur(c), Some(Erreur::Delai));
    // L'autre coupe net : le lecteur l'apprend.
    let e = r.client(1).tcp_ecouter(80).unwrap();
    let c = r.client(0).tcp_connecter(b, 80).unwrap();
    let mut s = None;
    r.jusqua(5000, |r| {
        s = r.client(1).tcp_accepter(e).unwrap();
        s.is_some()
    });
    r.client(1).tcp_annuler(s.unwrap());
    r.jusqua(5000, |r| r.client(0).tcp_etat(c) == Some(Etat::Ferme));
    assert_eq!(r.client(0).tcp_lire(c, &mut [0; 4]), Err(Erreur::Reinitialisee));
}

#[test]
fn trames_abimees() {
    // Des trames au hasard, ou des trames vraies abîmées : jamais de panique.
    let mut r = Reseau::new(2, true, 13);
    r.client(0).dhcp_commencer();
    r.client(1).dhcp_commencer();
    adresse(&mut r, 0);
    adresse(&mut r, 1);
    let mut h = Hasard(77);
    let mut vraies = Vec::new();
    let b = r.client(1).adresses.unwrap().ip;
    let _ = r.client(1).tcp_ecouter(1234);
    let _ = r.client(0).tcp_connecter(b, 1234);
    let t = r.t;
    r.client(0).minuter(t);
    while let Some(t) = r.client(0).trame_a_envoyer() {
        vraies.push(t);
    }
    let mac = r.client(1).mac;
    for k in 0..200_000 {
        let mut t: Vec<u8> = if k % 2 == 0 && !vraies.is_empty() {
            vraies[k % vraies.len()].clone()
        } else {
            let n = (h.suivant() % 1514) as usize;
            let mut t: Vec<u8> = (0..n).map(|_| h.suivant() as u8).collect();
            if n >= 14 {
                t[..6].copy_from_slice(&mac);
                t[12] = 8;
                t[13] = if k % 3 == 0 { 6 } else { 0 };
            }
            t
        };
        for _ in 0..1 + h.suivant() % 4 {
            if !t.is_empty() {
                let i = (h.suivant() as usize) % t.len();
                t[i] ^= 1 << (h.suivant() % 8);
            }
        }
        if h.chance(100) {
            t.truncate((h.suivant() as usize) % (t.len() + 1));
        }
        let maintenant = r.t;
        r.client(1).recevoir(&t, maintenant);
    }
    while r.client(1).trame_a_envoyer().is_some() {}
}

/// La boucle locale : TCP, UDP et échos vers soi-même, sans carte ni adresse ; rien n'en sort.
#[test]
fn boucle_locale() {
    let mut p = Pile::new([2, 0, 0, 0, 9, 9], 77);
    p.minuter(1000);
    // TCP : personne n'écoute, puis un port écouté.
    let refus = p.tcp_connecter(LOCALE, 80).unwrap();
    p.boucler();
    assert_eq!(p.tcp_erreur(refus), Some(Erreur::Refusee));
    let e = p.tcp_ecouter_sur(LOCALE, 80).unwrap();
    assert!(p.tcp_ecouter(80).is_err());
    let c = p.tcp_connecter_depuis(4321, LOCALE, 80).unwrap();
    assert!(p.boucler());
    let s = p.tcp_accepter(e).unwrap().unwrap();
    assert_eq!(p.tcp_local(c), Some((LOCALE, 4321)));
    assert_eq!(p.tcp_local(s), Some((LOCALE, 80)));
    // Beaucoup d'octets, dans les deux sens.
    let donnees: Vec<u8> = (0..300_000u32).map(|i| (i * 13 + i / 251) as u8).collect();
    let (mut envoye, mut recu, mut t) = (0, Vec::new(), 1000);
    let mut b = [0u8; 5000];
    while recu.len() < donnees.len() {
        if envoye < donnees.len() {
            envoye += p.tcp_envoyer(c, &donnees[envoye..]).unwrap();
        }
        p.boucler();
        let vus = p.tcp_regarder(s, &mut b);
        let vu = b[..vus].to_vec();
        let n = p.tcp_lire(s, &mut b).unwrap();
        assert_eq!(vu, b[..n]);
        recu.extend_from_slice(&b[..n]);
        t += 1;
        p.minuter(t);
        assert!(t < 60_000, "bloqué à {}", recu.len());
    }
    assert!(recu == donnees);
    p.tcp_fermer(c);
    p.boucler();
    assert!(p.tcp_fin(s));
    // UDP, avec un correspondant choisi.
    let a = p.udp_ouvrir_sur(LOCALE, 500).unwrap();
    let b1 = p.udp_ouvrir(0).unwrap();
    let b2 = p.udp_ouvrir(0).unwrap();
    p.udp_envoyer(b1, LOCALE, 500, b"un").unwrap();
    p.udp_envoyer(b2, [127, 1, 2, 3], 500, b"ailleurs").unwrap();
    p.udp_envoyer(b2, LOCALE, 500, b"deux").unwrap();
    p.boucler();
    p.udp_lier(a, Some((LOCALE, p.udp_port(b2).unwrap())));
    assert_eq!(p.udp_regarder(a).unwrap().unwrap().2, b"deux");
    assert_eq!(p.udp_recevoir(a).unwrap().unwrap().2, b"deux");
    assert!(p.udp_recevoir(a).unwrap().is_none());
    // Échos.
    let i = p.icmp_ouvrir();
    p.icmp_envoyer(i, LOCALE, &[8, 0, 0, 0, 0, 0, 0, 7, 1, 2, 3, 4]).unwrap();
    assert!(p.icmp_envoyer(i, LOCALE, &[5, 0, 0, 0, 0, 0, 0, 7]).is_err());
    p.boucler();
    let (de, m) = p.icmp_recevoir(i).unwrap().unwrap();
    assert_eq!((de, m[0], &m[6..]), (LOCALE, 0, &[0u8, 7, 1, 2, 3, 4][..]));
    // Vers l'extérieur : pas d'adresse.
    assert_eq!(p.udp_envoyer(b1, [10, 0, 0, 1], 1, b"x"), Err(Erreur::PasDAdresse));
}

/// Un paquet qui se dit de la boucle locale, mais vient de la carte, est jeté.
#[test]
fn boucle_locale_fermee() {
    let mut r = Reseau::new(2, false, 5);
    for (k, ip) in [[10, 0, 0, 1], [10, 0, 0, 2]].into_iter().enumerate() {
        r.client(k).configurer(Adresses { ip, masque: [255, 255, 255, 0], passerelle: [0; 4], dns: [0; 4] });
    }
    let u = r.client(1).udp_ouvrir(9).unwrap();
    let v = r.client(0).udp_ouvrir(0).unwrap();
    r.client(0).udp_envoyer(v, [10, 0, 0, 2], 9, b"bon").unwrap();
    r.avancer(50);
    assert!(r.client(1).udp_recevoir(u).unwrap().is_some());
    // Le même, l'adresse d'arrivée changée en 127.0.0.1 (sommes refaites).
    r.client(0).udp_envoyer(v, [10, 0, 0, 2], 9, b"faux").unwrap();
    let mut trame = r.client(0).trame_a_envoyer().unwrap();
    trame[30..34].copy_from_slice(&LOCALE);
    trame[24..26].copy_from_slice(&[0, 0]);
    let s = finir_somme(somme(0, &trame[14..34]));
    trame[24..26].copy_from_slice(&s.to_be_bytes());
    trame[40..42].copy_from_slice(&[0, 0]);
    let t = r.t;
    r.client(1).recevoir(&trame, t);
    assert!(!r.client(1).udp_attend(u));
}
