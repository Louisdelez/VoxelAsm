//! Le chiffrement du système : empreintes (SHA-2), codes d'authentification (HMAC, HKDF), chiffres
//! authentifiés (AES-GCM, ChaCha20-Poly1305), échanges de clés (X25519, P-256), signatures (Ed25519, ECDSA P-256
//! et P-384, RSA PKCS #1 et PSS), certificats X.509 et client TLS 1.3. Sans entrées-sorties : le réseau et le
//! hasard sont donnés par l'appelant. Testé sur le Mac (`make chiffre-test`).

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod aead;
pub mod c25519;
pub mod canal;
pub mod courbes;
pub mod maj;
pub mod nombre;
pub mod rsa;
pub mod sha2;
pub mod tls;
pub mod x509;

#[cfg(test)]
mod tests;
