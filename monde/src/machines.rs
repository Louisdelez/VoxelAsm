//! Les demandes des programmes au monde (appel `MONDE`) : les documents du coffre posé contre leur machine, et
//! le circuit qui la touche.
//! Lister se fait tout de suite ; lire et écrire passent par la tâche des travaux (le magasin), qui répond.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use monde::blocs::COFFRE;
use monde::documents::{Doc, Genre, Jete, Position};
use monde::inventaire::Pile;
use services::appels::monde as m;
use services::appels::{EDROIT, EINTROUVABLE, EINVALIDE, EPLEIN, EPRIS, ETROP};

use crate::bureau;
use crate::jeu::{Etat, ascii};
use crate::journal;
use crate::systeme::s;
use crate::travaux::{self, Travail};

/// Au plus tant de demandes traitées par machine et par image.
const PAR_IMAGE: usize = 16;

/// Le coffre posé contre la machine `p` (côtés, puis dessous, puis dessus).
pub fn coffre_voisin(e: &Etat, p: Position) -> Option<Position> {
    [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0), (0, 1, 0)]
        .into_iter()
        .map(|(dx, dy, dz)| (p.0 + dx, p.1 + dy, p.2 + dz))
        .find(|q| e.carte.bloc(q.0, q.1, q.2) == COFFRE)
}

pub fn repondre(pid: u64, id: u64, r: Result<&[u8], i64>) {
    match r {
        Ok(o) => (s().programme_repondre)(pid, id, 0, o.as_ptr(), o.len()),
        Err(x) => (s().programme_repondre)(pid, id, -x.abs(), core::ptr::null(), 0),
    };
}

/// Prend les demandes des programmes des machines.
pub fn demandes(e: &mut Etat) {
    let liste: Vec<(Position, u64)> = e.b.machines.iter().filter_map(|(&p, x)| x.pid.map(|pid| (p, pid))).collect();
    let mut tampon = vec![0u8; 4096];
    for (p, pid) in liste {
        for _ in 0..PAR_IMAGE {
            let mut id = 0u64;
            let n = (s().programme_demande)(pid, tampon.as_mut_ptr(), tampon.len(), &mut id);
            if n < 0 {
                break;
            }
            if n as usize > tampon.len() {
                tampon.resize(n as usize, 0);
                continue;
            }
            let d = tampon[..n as usize].to_vec();
            traiter(e, p, pid, id, &d);
        }
    }
}

/// Les documents du coffre, dans l'ordre de ses cases.
fn documents(e: &Etat, c: Position) -> Vec<Doc> {
    let Some(inv) = e.coffres.get(&c) else { return Vec::new() };
    inv.cases.iter().flatten().filter_map(|p| e.b.docs.get(&p.doc)).cloned().collect()
}

fn u32_(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
}

fn traiter(e: &mut Etat, p: Position, pid: u64, id: u64, d: &[u8]) {
    // Le circuit : pas besoin de coffre.
    match d[0] {
        m::CIRCUIT_LIRE => {
            let r = [u8::from(e.k.entrees.get(&p).copied().unwrap_or(false)), u8::from(e.k.sorties.get(&p).copied().unwrap_or(false))];
            repondre(pid, id, Ok(&r));
            return;
        }
        m::CIRCUIT_ECRIRE => {
            let Some(&v) = d.get(1) else {
                repondre(pid, id, Err(EINVALIDE));
                return;
            };
            if e.k.sorties.insert(p, v != 0).unwrap_or(false) != (v != 0) {
                journal!("Circuits : machine {},{},{} : sortie {}\n", p.0, p.1, p.2, u8::from(v != 0));
            }
            repondre(pid, id, Ok(&[]));
            return;
        }
        // Le disque du caisson : attaché à la machine, sans coffre.
        m::DISQUE_LIRE | m::DISQUE_ECRIRE => {
            let Some(decalage) = d.get(1..9).map(|x| u64::from_le_bytes(x.try_into().unwrap())) else {
                repondre(pid, id, Err(EINVALIDE));
                return;
            };
            if e.carte.bloc(p.0, p.1, p.2) != monde::blocs::CAISSON {
                repondre(pid, id, Err(EDROIT));
                return;
            }
            if d[0] == m::DISQUE_LIRE {
                let Some(longueur) = u32_(d, 9).filter(|&n| n <= m::LIRE_MAX) else {
                    repondre(pid, id, Err(EINVALIDE));
                    return;
                };
                if decalage.saturating_add(u64::from(longueur)) > m::DISQUE_OCTETS {
                    repondre(pid, id, Err(EINVALIDE));
                    return;
                }
                travaux::confier(Travail::DisqueLire { pid, req: id, machine: p, decalage, longueur });
            } else {
                let donnees = d[9..].to_vec();
                if decalage.saturating_add(donnees.len() as u64) > m::DISQUE_OCTETS || donnees.len() > m::LIRE_MAX as usize {
                    repondre(pid, id, Err(EINVALIDE));
                    return;
                }
                travaux::confier(Travail::DisqueEcrire { pid, req: id, machine: p, decalage, donnees });
            }
            return;
        }
        // Ce que le programme garde dans sa machine, sous son nom.
        m::MEMOIRE_LIRE | m::MEMOIRE_ECRIRE => {
            let Some(nom) = e.b.machines.get(&p).map(|x| String::from(x.nom())).filter(|n| !n.is_empty()) else {
                repondre(pid, id, Err(EINVALIDE));
                return;
            };
            if d[0] == m::MEMOIRE_LIRE {
                travaux::confier(Travail::MemoireLire { pid, req: id, machine: p, nom });
            } else if d.len() - 1 > m::MEMOIRE_MAX {
                repondre(pid, id, Err(ETROP));
            } else {
                travaux::confier(Travail::MemoireEcrire { pid, req: id, machine: p, nom, donnees: d[1..].to_vec() });
            }
            return;
        }
        m::ANTENNE => {
            let texte = d.get(2..).and_then(|x| core::str::from_utf8(x).ok()).unwrap_or("").trim();
            let r = match d.get(1).copied() {
                Some(m::ANTENNE_ETAT) => {
                    repondre(pid, id, Ok(crate::antenne::etat_texte(e).as_bytes()));
                    return;
                }
                Some(m::ANTENNE_OUVRIR) => crate::antenne::ouvrir(e, texte).map_err(|_| EINVALIDE),
                Some(m::ANTENNE_FERMER) => {
                    crate::antenne::fermer(e);
                    Ok(())
                }
                Some(m::ANTENNE_VISITER) => {
                    let (ou, code) = texte.split_once(' ').unwrap_or((texte, ""));
                    let (ip, port) = ou.split_once(':').map_or((ou, Some(monde::visite::PORT)), |(a, b)| (a, b.parse().ok()));
                    match (crate::antenne::lire_ip(ip), port) {
                        (Some(ip), Some(port)) if code.trim().len() >= 3 => {
                            journal!("Antenne : la machine {},{},{} demande la visite de {}\n", p.0, p.1, p.2, ou);
                            crate::antenne::visiter(e, ip, port, code.trim()).map_err(|_| EPRIS)
                        }
                        _ => Err(EINVALIDE),
                    }
                }
                Some(m::ANTENNE_RENTRER) => {
                    crate::antenne::quitter(e);
                    Ok(())
                }
                Some(m::ANTENNE_DIRE) => {
                    crate::antenne::parler(e, texte);
                    Ok(())
                }
                _ => Err(EINVALIDE),
            };
            repondre(pid, id, r.map(|_| &[][..]));
            return;
        }
        _ => {}
    }
    let Some(c) = coffre_voisin(e, p) else {
        repondre(pid, id, Err(EINTROUVABLE));
        return;
    };
    // Le coffre doit être ouvert à tous ceux qui se servent de la machine.
    if !crate::habitants::coffre_permis(e, p, c) {
        repondre(pid, id, Err(EDROIT));
        return;
    }
    match d[0] {
        m::DOC_LISTE => {
            let docs = documents(e, c);
            let mut r = Vec::new();
            r.extend_from_slice(&(docs.len() as u32).to_le_bytes());
            for x in &docs {
                r.extend_from_slice(&x.id.to_le_bytes());
                r.push(x.genre.code());
                r.extend_from_slice(&x.taille.to_le_bytes());
                r.extend_from_slice(&x.modifie.to_le_bytes());
                let nom = &x.nom.as_bytes()[..x.nom.len().min(1024)];
                r.extend_from_slice(&(nom.len() as u16).to_le_bytes());
                r.extend_from_slice(nom);
            }
            repondre(pid, id, Ok(&r));
        }
        m::DOC_LIRE => {
            let (Some(doc), Some(decalage), Some(longueur)) =
                (u32_(d, 1), d.get(5..13).map(|x| u64::from_le_bytes(x.try_into().unwrap())), u32_(d, 13))
            else {
                repondre(pid, id, Err(EINVALIDE));
                return;
            };
            match documents(e, c).into_iter().find(|x| x.id == doc) {
                // Un carnet est lu dans le monde (il peut y avoir été écrit et pas encore enregistré).
                Some(doc) if e.b.textes.contains_key(&doc.id) => {
                    let t = e.b.textes[&doc.id].as_bytes();
                    let debut = (decalage as usize).min(t.len());
                    let fin = debut.saturating_add(longueur.min(m::LIRE_MAX) as usize).min(t.len());
                    repondre(pid, id, Ok(&t[debut..fin]));
                }
                Some(doc) => travaux::confier(Travail::Lire { pid, req: id, doc, decalage, longueur: longueur.min(m::LIRE_MAX) }),
                None => repondre(pid, id, Err(EINTROUVABLE)),
            }
        }
        m::DOC_ECRIRE => {
            let (Some(doc), Some(n)) = (u32_(d, 1), d.get(5..7).map(|x| usize::from(u16::from_le_bytes([x[0], x[1]])))) else {
                repondre(pid, id, Err(EINVALIDE));
                return;
            };
            let Some(nom) = d.get(7..7 + n).and_then(|x| core::str::from_utf8(x).ok()) else {
                repondre(pid, id, Err(EINVALIDE));
                return;
            };
            let nom: String = nom.trim().chars().filter(|c| !c.is_control() && *c != '/').take(80).collect();
            let contenu = d[7 + n..].to_vec();
            if contenu.len() as u64 > monde::documents::TAILLE_MAX {
                repondre(pid, id, Err(ETROP));
                return;
            }
            let maintenant = bureau::date();
            let doc = if doc == 0 {
                if nom.is_empty() {
                    repondre(pid, id, Err(EINVALIDE));
                    return;
                }
                // Un coffre jamais ouvert n'a pas encore d'inventaire : il est vide.
                if !e.coffres.get(&c).is_none_or(|inv| inv.cases.iter().any(Option::is_none)) {
                    repondre(pid, id, Err(EPLEIN));
                    return;
                }
                let n = bureau::nouveau(e);
                Doc { id: n, genre: Genre::de_nom(&nom), nom, taille: contenu.len() as u64, cree: maintenant, modifie: maintenant }
            } else {
                // Seul un carnet du coffre se réécrit : les autres documents ne sont jamais écrasés.
                let Some(mut x) = documents(e, c).into_iter().find(|x| x.id == doc) else {
                    repondre(pid, id, Err(EINTROUVABLE));
                    return;
                };
                if x.genre != Genre::Carnet {
                    repondre(pid, id, Err(EDROIT));
                    return;
                }
                if !nom.is_empty() {
                    x.nom = nom;
                }
                x.taille = contenu.len() as u64;
                x.modifie = maintenant;
                x
            };
            travaux::confier(Travail::Ecrire { pid, req: id, coffre: c, doc, contenu });
        }
        _ => repondre(pid, id, Err(EINVALIDE)),
    }
}

/// Un document écrit par un programme : il entre dans le monde (dans le coffre, ou à défaut le sac).
pub fn ecrit(e: &mut Etat, pid: u64, req: u64, coffre: Position, doc: Doc, texte: Option<String>, r: Result<(), String>) {
    if let Err(x) = r {
        journal!("Monde : ecriture d'un programme refusee ({})\n", ascii(&x));
        repondre(pid, req, Err(EPLEIN));
        return;
    }
    let nouveau = !e.b.docs.contains_key(&doc.id);
    journal!(
        "Monde : programme {} : {} {} ({} octets, document {})\n",
        pid,
        if nouveau { "cree" } else { "reecrit" },
        ascii(&doc.nom),
        doc.taille,
        doc.id
    );
    match texte {
        Some(t) => e.b.textes.insert(doc.id, t),
        None => e.b.textes.remove(&doc.id),
    };
    let id = doc.id;
    let pile = Pile::document(doc.genre.objet(), id);
    e.b.docs.insert(id, doc);
    if nouveau {
        let reste = if e.carte.bloc(coffre.0, coffre.1, coffre.2) == COFFRE { e.coffre(coffre).ajouter_pile(pile) } else { Some(pile) };
        if reste.is_none() {
            e.coffre_change(coffre);
        } else if let Some(reste) = reste.and_then(|p| e.sac.ajouter_pile(p)) {
            let qui = e.h.acces.get(&coffre).map_or(String::new(), |a| a.proprietaire.clone());
            e.b.corbeille.push(Jete::new(reste, bureau::date(), &qui));
            e.b.corbeille_changee = true;
        }
    }
    repondre(pid, req, Ok(&id.to_le_bytes()));
}
