//! The key of an encrypted history, and what is derived from it.
//!
//! There is one random key. The recovery key is the same key in a form that
//! can be written down, so the two can never disagree.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// Start of an encrypted blob file; the nonce and the sealed data follow.
const MAGIC: &[u8; 8] = b"qlipenc1";
const NONCE: usize = 24;
/// Without I, L, O and U (Crockford's base32).
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Clone)]
pub struct Key(Zeroizing<[u8; 32]>);

/// Never shows the key, in case something logs it.
impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(…)")
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    getrandom::fill(&mut b).map_err(|e| Error::Io(std::io::Error::other(e.to_string())))?;
    Ok(b)
}

/// A random name part for a new history directory.
pub(crate) fn random_id() -> Result<String> {
    Ok(random::<8>()?.iter().map(|b| format!("{b:02x}")).collect())
}

impl Key {
    pub fn generate() -> Result<Self> {
        Ok(Self(Zeroizing::new(random()?)))
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        Some(Self(Zeroizing::new(b.try_into().ok()?)))
    }

    /// For the keyring. Do not log it.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// 14 groups of 4 characters: the key and a checksum of 3 bytes.
    pub fn recovery(&self) -> Zeroizing<String> {
        let mut data = Zeroizing::new([0u8; 35]);
        data[..32].copy_from_slice(&*self.0);
        data[32..].copy_from_slice(&checksum(&self.0));
        let mut out = Zeroizing::new(String::with_capacity(70));
        for i in 0..56 {
            if i > 0 && i % 4 == 0 {
                out.push('-');
            }
            let v = (0..5).fold(0, |v, b| v << 1 | (data[(i * 5 + b) / 8] >> (7 - (i * 5 + b) % 8) & 1));
            out.push(ALPHABET[v as usize] as char);
        }
        out
    }

    /// Read a recovery key as typed: case, spaces and dashes do not matter,
    /// and O, I and L are taken for the digits they look like.
    pub fn from_recovery(text: &str) -> Result<Self> {
        let mut data = Zeroizing::new([0u8; 35]);
        let mut n = 0;
        for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-') {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            let Some(v) = ALPHABET.iter().position(|a| *a as char == c).filter(|_| n < 56) else {
                return Err(Error::BadRecoveryKey);
            };
            for b in 0..5 {
                data[(n * 5 + b) / 8] |= ((v >> (4 - b) & 1) as u8) << (7 - (n * 5 + b) % 8);
            }
            n += 1;
        }
        let key = Self::from_bytes(&data[..32]).expect("32 bytes");
        if n != 56 || data[32..] != checksum(&key.0) {
            return Err(Error::BadRecoveryKey);
        }
        Ok(key)
    }

    /// Tells a wrong key from a damaged file. Says nothing about the key.
    pub fn check(&self) -> String {
        blake3::derive_key("qlip 2026-12 key check", &*self.0)[..16].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// SQLCipher's form of a key that needs no stretching.
    pub(crate) fn sql(&self) -> Zeroizing<String> {
        let k = Zeroizing::new(blake3::derive_key("qlip 2026-12 database", &*self.0));
        let mut s = Zeroizing::new(String::with_capacity(67));
        s.push_str("x'");
        for b in k.iter() {
            s.push(char::from_digit((b >> 4) as u32, 16).expect("a digit"));
            s.push(char::from_digit((b & 15) as u32, 16).expect("a digit"));
        }
        s.push('\'');
        s
    }

    /// A blob's name: unlike a plain hash, it does not reveal whether you
    /// have a file somebody else knows.
    pub(crate) fn blob_name(&self, data: &[u8]) -> String {
        let k = Zeroizing::new(blake3::derive_key("qlip 2026-12 blob names", &*self.0));
        blake3::keyed_hash(&k, data).to_hex().to_string()
    }

    fn blob_cipher(&self) -> XChaCha20Poly1305 {
        let k = Zeroizing::new(blake3::derive_key("qlip 2026-12 blobs", &*self.0));
        XChaCha20Poly1305::new_from_slice(&*k).expect("32 bytes")
    }

    /// The name is authenticated too, so files cannot be swapped.
    pub(crate) fn seal(&self, name: &str, data: &[u8]) -> Result<Vec<u8>> {
        let nonce = random::<NONCE>()?;
        let sealed = self
            .blob_cipher()
            .encrypt(&XNonce::from(nonce), Payload { msg: data, aad: name.as_bytes() })
            .map_err(|_| Error::Damaged(format!("cannot encrypt {name}")))?;
        Ok([&MAGIC[..], &nonce, &sealed].concat())
    }

    pub(crate) fn open(&self, name: &str, file: &[u8]) -> Result<Vec<u8>> {
        let damaged = || Error::Damaged(format!("the stored file {name} is damaged"));
        let rest = file.strip_prefix(&MAGIC[..]).filter(|r| r.len() >= NONCE).ok_or_else(damaged)?;
        let (nonce, sealed) = rest.split_at(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into().expect("checked above");
        self.blob_cipher().decrypt(&XNonce::from(nonce), Payload { msg: sealed, aad: name.as_bytes() }).map_err(|_| damaged())
    }
}

fn checksum(key: &[u8; 32]) -> [u8; 3] {
    let h = blake3::derive_key("qlip 2026-12 recovery checksum", key);
    [h[0], h[1], h[2]]
}
