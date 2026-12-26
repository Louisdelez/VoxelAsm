//! `/tmp` des programmes Linux : un volume en mémoire (`vif.rs`), vide au départ. Chaque programme lancé par le
//! système a le sien, partagé avec ses descendants (une « famille ») : les programmes des autres machines du
//! monde ne le voient pas. Il disparaît avec le dernier.

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use appels::EMEMOIRE;

use super::linux::locales::Locale;
use super::{Exclusif, Verrou};
use super::vif::{self, Memoire};
use crate::fat::Volume;

/// Ce que partagent un programme Linux lancé par le système et ses descendants.
pub struct Famille {
    tmp: Exclusif<Option<(Arc<Volume>, Arc<Memoire>)>>,
    /// Les prises locales aux noms abstraits (voir `linux/locales.rs`).
    pub(super) abstraites: Verrou<BTreeMap<Vec<u8>, Weak<Locale>>>,
}

impl Famille {
    pub fn new() -> Famille {
        Famille { tmp: Exclusif::new(None), abstraites: Verrou::new(BTreeMap::new()) }
    }

    /// Son `/tmp`, préparé la première fois.
    pub fn tmp(&self) -> Result<Arc<Volume>, i64> {
        self.avec(|v, _| v.clone())
    }

    /// Sa taille et sa place libre (octets).
    pub fn place(&self) -> Result<(u64, u64), i64> {
        self.avec(|_, m| m.place())
    }

    fn avec<T>(&self, f: impl Fn(&Arc<Volume>, &Memoire) -> T) -> Result<T, i64> {
        let mut t = self.tmp.prendre();
        if t.is_none() {
            let m = Memoire::new(false);
            let v = vif::monter(&m, true, "TMP", "/tmp").ok_or(-EMEMOIRE)?;
            *t = Some((v, m));
        }
        let (v, m) = t.as_ref().unwrap();
        Ok(f(v, m))
    }
}
