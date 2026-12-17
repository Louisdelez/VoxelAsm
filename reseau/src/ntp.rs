//! L'heure par le réseau (NTP, mode client) : la demande à envoyer en UDP (port 123), et la lecture de la
//! réponse.

/// Secondes entre 1900 (origine de NTP) et 1970.
const DECALAGE_1970: u64 = 2_208_988_800;

/// La demande (48 octets) : version 4, mode client.
pub fn demande() -> [u8; 48] {
    let mut d = [0u8; 48];
    d[0] = (4 << 3) | 3;
    d
}

/// L'heure donnée par une réponse : millisecondes depuis le 1er janvier 1970 (heure universelle).
pub fn lire(d: &[u8]) -> Option<u64> {
    if d.len() < 48 || d[0] & 7 != 4 || d[1] == 0 || d[1] > 15 {
        return None;
    }
    let s = u64::from(u32::from_be_bytes(d[40..44].try_into().ok()?));
    let f = u64::from(u32::from_be_bytes(d[44..48].try_into().ok()?));
    let s = s.checked_sub(DECALAGE_1970)?;
    Some(s * 1000 + (f * 1000 >> 32))
}

/// Une réponse (pour les essais) : l'heure `ms` depuis 1970.
#[cfg(test)]
pub(crate) fn reponse(ms: u64) -> [u8; 48] {
    let mut d = [0u8; 48];
    d[0] = (4 << 3) | 4;
    d[1] = 2;
    let s = (ms / 1000 + DECALAGE_1970) as u32;
    let f = (((ms % 1000) << 32) / 1000) as u32;
    d[40..44].copy_from_slice(&s.to_be_bytes());
    d[44..48].copy_from_slice(&f.to_be_bytes());
    d
}
